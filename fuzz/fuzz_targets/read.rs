#![no_main]
//! Read files through the adapters, from sources that are slow, fail and lie. The bytes and the
//! verdict must be those of zlib, and no input may be lost, before an error or after the end.
use ferroflate::{
    bufread,
    inflate::Error,
    read::{DeflateDecoder, GzDecoder, MultiGzDecoder, ZlibDecoder},
    DecompressError,
};
use ferroflate_fuzz::{
    rough::Rough,
    wire::{paced, Case, Choices, End, Format, CEILING},
};
use libfuzzer_sys::fuzz_target;
use std::io::{self, ErrorKind, Read};

type Source<'a> = Rough<&'a [u8]>;

trait Decoder<'a>: Read {
    fn source(&self) -> &Source<'a>;
    fn parts(self) -> (Source<'a>, Vec<u8>);
}

macro_rules! decoders {
    ($($name:ident)*) => {$(
        impl<'a> Decoder<'a> for $name<Source<'a>> {
            fn source(&self) -> &Source<'a> {
                self.get_ref()
            }

            fn parts(self) -> (Source<'a>, Vec<u8>) {
                self.into_parts()
            }
        }
    )*};
}

decoders!(DeflateDecoder GzDecoder MultiGzDecoder ZlibDecoder);

fn left(source: &Source) -> usize {
    source.kept.len() + source.inner.len()
}

/// Read until the end, an error of the stream, `stop_at` bytes or `most` calls.
fn drain<'a>(
    decoder: &mut impl Decoder<'a>,
    rooms: [usize; 4],
    most: usize,
    stop_at: usize,
) -> (Vec<u8>, io::Result<()>) {
    let (mut out, mut idle) = (Vec::new(), 0);
    let mut buffer = vec![0; rooms.into_iter().max().unwrap().min(stop_at)];
    for call in 0..most {
        let output = &mut buffer[..rooms[call % 4].min(stop_at - out.len())];
        let (room, calls, before) = (output.len(), decoder.source().calls, left(decoder.source()));
        match decoder.read(output) {
            Ok(0) if room == 0 => assert_eq!(decoder.source().calls, calls),
            Ok(0) => return (out, Ok(())),
            Ok(n) => {
                assert!(n <= room);
                out.extend_from_slice(&buffer[..n]);
                idle = 0;
            }
            Err(error) if decoder.source().caused(&error) => {
                assert!(room > 0 && decoder.source().calls > calls);
            }
            Err(error) => return (out, Err(error)),
        }
        if left(decoder.source()) < before {
            idle = 0;
        }
        idle += 1;
        assert!(idle < decoder.source().patience(), "no progress");
        if out.len() == stop_at {
            break;
        }
    }
    (out, Ok(()))
}

fn reason(error: &io::Error) -> Option<&Error> {
    error.get_ref()?.downcast_ref()
}

/// Whether `error` is right for a stream that ends as `end`. Reading again must repeat it.
fn check_error<'a>(decoder: &mut impl Decoder<'a>, error: &io::Error, end: End, lenient: bool) {
    let right = match error.kind() {
        ErrorKind::UnexpectedEof => matches!(end, End::Cut { .. }),
        ErrorKind::InvalidData => {
            assert!(reason(error).is_some());
            matches!(
                end,
                End::Bad | End::Trailing | End::Cut { doomed: true, .. }
            ) || lenient && reason(error) == Some(&Error::Malformed)
        }
        _ => false,
    };
    assert!(right, "{error:?} for {end:?}");
    let (out, again) = drain(decoder, [9; 4], usize::MAX, 9);
    let again = again.unwrap_err();
    assert!(out.is_empty());
    assert_eq!(again.kind(), error.kind());
    assert_eq!(reason(&again), reason(error));
}

/// Read one stream, and return the source with the input after it.
fn one<'a>(
    mut decoder: impl Decoder<'a>,
    rooms: [usize; 4],
    expected: &[u8],
    ends: Option<&[u8]>,
    end: End,
    lenient: bool,
) -> Option<Source<'a>> {
    // For the last member of an oversized file, expected already includes the extra byte.
    let over = ends.is_none() && end == End::Over;
    let stop_at = if over { expected.len() } else { CEILING + 1 };
    let (out, result) = drain(&mut decoder, rooms, usize::MAX, stop_at);
    if let Err(error) = result {
        assert!(expected.starts_with(&out));
        assert!(lenient || out.len() == expected.len());
        assert!(lenient || ends.is_none(), "{error:?} in a whole stream");
        check_error(&mut decoder, &error, end, lenient);
        return None;
    }
    assert!(out == expected);
    let Some(after) = ends else {
        assert!(over);
        return None;
    };
    // The end stays the end.
    let (more, again) = drain(&mut decoder, [9; 4], usize::MAX, 9);
    assert!(more.is_empty() && again.is_ok());
    let (mut source, unused) = decoder.parts();
    source.kept.splice(..0, unused);
    assert!(source.kept.len() <= after.len());
    let (kept, inner) = after.split_at(source.kept.len());
    assert!(source.kept == kept && source.inner == inner);
    Some(source)
}

fuzz_target!(|input: &[u8]| {
    let mut c = Choices::new(input);
    let (multi, stop) = (c.byte() & 1 == 0, usize::from(c.byte()));
    let (rooms, script) = (c.sizes(), [(); 13].map(|()| c.byte()));
    let case = Case::new(&mut c);
    let (format, file) = (case.format, &case.file[..]);
    let zlib = case.reference();
    let rooms = paced(rooms, zlib.out.len());
    let source = || Rough::new(file, &mut Choices::new(&script), file.len());

    // Stop early. The source and the unused input are the rest of the file, whatever was read.
    macro_rules! early {
        ($decoder:expr) => {{
            let mut decoder = $decoder;
            let (out, _) = drain(&mut decoder, rooms, stop, CEILING + 1);
            assert!(zlib.out.starts_with(&out));
            let (source, mut rest) = decoder.parts();
            rest.extend_from_slice(source.inner);
            assert!(file.ends_with(&rest));
        }};
    }
    match format {
        Format::Raw => early!(DeflateDecoder::new(source())),
        Format::Zlib => early!(ZlibDecoder::new(source())),
        Format::Gzip if multi => early!(MultiGzDecoder::new(source())),
        Format::Gzip => early!(GzDecoder::new(source())),
    }

    let lenient = case.small_window();
    // For a complete stream, zlib gives us both the exact input boundary and the output up
    // to any limit. For multiple members, check a single budget across the entire file.
    let all = format == Format::Gzip && multi;
    let complete = if all {
        (zlib.end == End::Done).then_some((file.len(), zlib.out.len()))
    } else {
        zlib.ends.first().copied()
    };
    if !lenient && (complete.is_some() || zlib.end == End::Over) {
        let written = complete.map_or(zlib.out.len(), |(_, n)| n);
        let limit = match stop % 4 {
            0 => 0,
            // When zlib stopped early, only limits below the known prefix are decidable.
            _ if complete.is_none() => CEILING,
            1 => written.saturating_sub(1),
            2 => written,
            _ => written + 1,
        };
        macro_rules! bounded {
            ($name:ident) => {{
                let mut buffered = bufread::$name::with_limit(file, limit as u64);
                let mut out = Vec::new();
                let result = buffered.read_to_end(&mut out);
                let mut plain = $name::with_limit(source(), limit as u64);
                let (fragmented, verdict) = drain(&mut plain, rooms, usize::MAX, CEILING + 1);
                assert!(out == zlib.out[..written.min(limit)] && out == fragmented);
                if written > limit {
                    for error in [result.unwrap_err(), verdict.unwrap_err()] {
                        assert_eq!(error.kind(), ErrorKind::InvalidData);
                        assert_eq!(
                            error.get_ref().unwrap().downcast_ref(),
                            Some(&DecompressError::OutputLimit)
                        );
                    }
                } else {
                    assert_eq!(result.unwrap(), written);
                    verdict.unwrap();
                    let (read, _) = complete.unwrap();
                    assert_eq!(buffered.into_inner(), &file[read..]);
                }
            }};
        }
        match format {
            Format::Raw => bounded!(DeflateDecoder),
            Format::Zlib => bounded!(ZlibDecoder),
            Format::Gzip if multi => bounded!(MultiGzDecoder),
            Format::Gzip => bounded!(GzDecoder),
        }
    }
    if all {
        let after = (zlib.end == End::Done).then_some(&[][..]);
        let decoder = MultiGzDecoder::new(source());
        one(decoder, rooms, &zlib.out, after, zlib.end, false);
        return;
    }
    // Go on with the next stream where the last one ended, with the input that was read ahead.
    let (mut source, mut written) = (source(), 0);
    for at in 0.. {
        let end = zlib.ends.get(at).copied();
        let expected = &zlib.out[written..end.map_or(zlib.out.len(), |(_, end)| end)];
        let after = end.map(|(read, _)| &file[read..]);
        macro_rules! one {
            ($decoder:ident) => {
                one(
                    $decoder::new(source),
                    rooms,
                    expected,
                    after,
                    zlib.end,
                    lenient,
                )
            };
        }
        let next = match format {
            Format::Raw => one!(DeflateDecoder),
            Format::Zlib => one!(ZlibDecoder),
            Format::Gzip => one!(GzDecoder),
        };
        match next {
            Some(next) if format == Format::Gzip && left(&next) > 0 => source = next,
            _ => break,
        }
        written += expected.len();
    }
});
