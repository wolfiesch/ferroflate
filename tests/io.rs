//! The `Read` and `Write` adapters, with sources and sinks that stop, fail and lie.
#![cfg(feature = "std")]
use ferroflate::{
    deflate, gzip,
    inflate::Error,
    read::{DeflateDecoder, GzDecoder, MultiGzDecoder, ZlibDecoder},
    write::{DeflateEncoder, GzEncoder, ZlibEncoder},
    zlib,
};
use std::io::{self, copy, ErrorKind, Read, Write};

fn sample(len: usize) -> Vec<u8> {
    let mut x = 1u32;
    (0..len)
        .map(|i| {
            x = x.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            b"etaoin shrdlu"[(x >> 28) as usize % 13] ^ u8::from(i % 97 == 0)
        })
        .collect()
}

/// Bytes that do not compress, so that output comes early and often.
fn noise(len: usize) -> Vec<u8> {
    let mut x = 7u32;
    (0..len)
        .map(|_| {
            x = x.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (x >> 24) as u8
        })
        .collect()
}

/// Moves at most `step` bytes per call, and fails with each of `errors` in turn between the calls
/// that move any.
struct Rough<T> {
    inner: T,
    step: usize,
    errors: &'static [ErrorKind],
    calls: usize,
}

impl<T> Rough<T> {
    fn new(inner: T, step: usize, errors: &'static [ErrorKind]) -> Self {
        Self {
            inner,
            step,
            errors,
            calls: 0,
        }
    }

    fn turn(&mut self) -> io::Result<()> {
        self.calls += 1;
        match self.errors {
            [] => Ok(()),
            _ if self.calls % 2 == 0 => Ok(()),
            errors => Err(errors[self.calls / 2 % errors.len()].into()),
        }
    }
}

impl<R: Read> Read for Rough<R> {
    fn read(&mut self, output: &mut [u8]) -> io::Result<usize> {
        self.turn()?;
        let room = output.len().min(self.step);
        self.inner.read(&mut output[..room])
    }
}

impl<W: Write> Write for Rough<W> {
    fn write(&mut self, input: &[u8]) -> io::Result<usize> {
        self.turn()?;
        self.inner.write(&input[..input.len().min(self.step)])
    }

    fn flush(&mut self) -> io::Result<()> {
        self.turn()?;
        self.inner.flush()
    }
}

/// Repeats a call as long as it would block.
fn retry<T>(mut call: impl FnMut() -> io::Result<T>) -> io::Result<T> {
    loop {
        match call() {
            Err(error) if error.kind() == ErrorKind::WouldBlock => {}
            result => return result,
        }
    }
}

/// Reads to the end or an error, `room` bytes at a time. Returns the output in either case.
fn drain(decoder: &mut impl Read, room: usize) -> (Vec<u8>, io::Result<()>) {
    let (mut out, mut buffer) = (Vec::new(), vec![0; room]);
    loop {
        match decoder.read(&mut buffer) {
            Ok(0) => return (out, Ok(())),
            Ok(n) => out.extend_from_slice(&buffer[..n]),
            Err(error) => match error.kind() {
                ErrorKind::WouldBlock | ErrorKind::Interrupted => {}
                _ => return (out, Err(error)),
            },
        }
    }
}

fn reason(error: &io::Error) -> Option<&Error> {
    error.get_ref()?.downcast_ref()
}

/// Runs a test for each format, given its one-shot function, encoder and decoder.
macro_rules! formats {
    ($test:ident) => {
        $test!(gzip, GzEncoder, GzDecoder);
        $test!(zlib, ZlibEncoder, ZlibDecoder);
        $test!(deflate, DeflateEncoder, DeflateDecoder);
    };
}

#[test]
fn copying_there_and_back() {
    macro_rules! test {
        ($whole:ident, $encoder:ident, $decoder:ident) => {
            for data in [sample(0), sample(1), sample(600_000), noise(600_000)] {
                for level in [0, 1, 6, 10] {
                    let mut encoder = $encoder::new(Vec::new(), level);
                    assert_eq!(
                        copy(&mut &data[..], &mut encoder).unwrap(),
                        data.len() as u64
                    );
                    let file = encoder.finish().unwrap();
                    let mut back = Vec::new();
                    copy(&mut $decoder::new(&file[..]), &mut back).unwrap();
                    assert!(back == data, "level {level}, {} bytes", data.len());

                    let mut back = Vec::new();
                    let file = $whole(&data, level);
                    $decoder::new(&file[..]).read_to_end(&mut back).unwrap();
                    assert!(back == data, "level {level}, {} bytes", data.len());
                }
            }
        };
    }
    formats!(test);
}

#[test]
fn other_implementations_agree() {
    let data = sample(200_000);
    let mut encoder = GzEncoder::new(Vec::new(), 6);
    encoder.write_all(&data).unwrap();
    let file = encoder.finish().unwrap();
    let mut back = Vec::new();
    flate2::read::GzDecoder::new(&file[..])
        .read_to_end(&mut back)
        .unwrap();
    assert_eq!(back, data);

    let mut encoder = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
    encoder.write_all(&data).unwrap();
    let file = encoder.finish().unwrap();
    assert_eq!(drain(&mut ZlibDecoder::new(&file[..]), 999).0, data);
}

#[test]
fn short_and_failing_calls_lose_nothing() {
    const ERRORS: &[ErrorKind] = &[ErrorKind::Interrupted, ErrorKind::WouldBlock];
    macro_rules! test {
        ($whole:ident, $encoder:ident, $decoder:ident) => {
            for data in [sample(3_000), noise(3_000), noise(600_000)] {
                let step = 1 + data.len() / 5_000;
                let sink = Rough::new(Vec::new(), step, ERRORS);
                let mut encoder = $encoder::new(sink, 6);
                let mut rest = &data[..];
                while !rest.is_empty() {
                    let part = &rest[..rest.len().min(data.len() / 3 + 7)];
                    let n = retry(|| encoder.write(part)).unwrap();
                    assert!(n > 0);
                    rest = &rest[n..];
                }
                // Finishing goes on where it stopped, and then does nothing more.
                retry(|| encoder.try_finish()).unwrap();
                let len = encoder.get_ref().inner.len();
                encoder.try_finish().unwrap();
                let file = encoder.finish().unwrap().inner;
                assert_eq!(file.len(), len);

                for room in [1 + data.len() / 5_000, 100_000] {
                    let mut decoder = $decoder::new(Rough::new(&file[..], step, ERRORS));
                    let (back, result) = drain(&mut decoder, room);
                    result.unwrap();
                    assert!(back == data, "{} bytes, room for {room}", data.len());
                }
            }
        };
    }
    formats!(test);
}

#[test]
fn input_after_the_stream_is_kept() {
    macro_rules! test {
        ($whole:ident, $encoder:ident, $decoder:ident) => {
            for data in [sample(0), sample(100_000)] {
                let mut file = $whole(&data, 6);
                let end = file.len();
                file.extend_from_slice(&noise(100_000));
                for step in [1, 7, end, end + 1, usize::MAX] {
                    for room in [1_000, data.len().max(1), data.len() + 1] {
                        let source = Rough::new(&file[..], step, &[]);
                        let mut decoder = $decoder::new(source);
                        let (back, result) = drain(&mut decoder, room);
                        result.unwrap();
                        assert!(back == data);
                        // The end stays the end, and takes no more input.
                        let calls = decoder.get_ref().calls;
                        assert_eq!(decoder.read(&mut [0; 9]).unwrap(), 0);
                        assert_eq!(decoder.get_ref().calls, calls);
                        let (source, mut rest) = decoder.into_parts();
                        rest.extend_from_slice(source.inner);
                        assert!(rest == file[end..], "steps of {step}");
                    }
                }
            }
        };
    }
    formats!(test);
}

#[test]
fn truncated_streams_are_errors_after_their_output() {
    macro_rules! test {
        ($whole:ident, $encoder:ident, $decoder:ident) => {
            let data = sample(600);
            let file = $whole(&data, 6);
            for end in 0..file.len() {
                for room in [1, 1_000] {
                    let mut decoder = $decoder::new(&file[..end]);
                    let (back, result) = drain(&mut decoder, room);
                    assert_eq!(result.unwrap_err().kind(), ErrorKind::UnexpectedEof);
                    assert!(data.starts_with(&back));
                    assert_eq!(
                        decoder.read(&mut [0]).unwrap_err().kind(),
                        ErrorKind::UnexpectedEof
                    );
                }
            }
        };
    }
    formats!(test);
}

#[test]
fn an_encoder_dropped_early_leaves_a_truncated_stream() {
    let mut file = Vec::new();
    let mut encoder = GzEncoder::new(&mut file, 6);
    encoder.write_all(&noise(700_000)).unwrap();
    drop(encoder);
    let error = copy(&mut GzDecoder::new(&file[..]), &mut io::sink()).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::UnexpectedEof);
}

#[test]
fn damage_is_reported_after_the_output_before_it_and_again() {
    let data = sample(100_000);
    let mut bad_gzip = gzip(&data, 6);
    let at = bad_gzip.len() - 8;
    bad_gzip[at] ^= 1;
    let mut bad_zlib = zlib(&data, 6);
    *bad_zlib.last_mut().unwrap() ^= 1;
    // A valid stored block, then one of the reserved type.
    let bad_block = b"\0\x03\0\xfc\xffabc\x07";

    for room in [1, 1_000, 200_000] {
        let check = |decoder: &mut dyn Read, expected: &[u8], error: Error| {
            let (back, result) = drain(&mut &mut *decoder, room);
            assert!(back == expected);
            for failed in [result.unwrap_err(), decoder.read(&mut [0; 5]).unwrap_err()] {
                assert_eq!(failed.kind(), ErrorKind::InvalidData);
                assert_eq!(reason(&failed), Some(&error));
            }
        };
        let mismatch = Error::ChecksumMismatch;
        check(&mut GzDecoder::new(&bad_gzip[..]), &data, mismatch);
        check(&mut MultiGzDecoder::new(&bad_gzip[..]), &data, mismatch);
        check(&mut ZlibDecoder::new(&bad_zlib[..]), &data, mismatch);
        let mut decoder = DeflateDecoder::new(&bad_block[..]);
        check(&mut decoder, b"abc", Error::Malformed);
        check(&mut GzDecoder::new(&b"plain"[..]), b"", Error::Malformed);
    }
}

#[test]
fn gzip_members_decode_as_one_or_one_by_one() {
    let parts = [sample(0), sample(70_000), sample(0), sample(1), sample(0)];
    let file: Vec<u8> = parts.iter().flat_map(|part| gzip(part, 6)).collect();
    for step in [1, 18, 19, 5_000, usize::MAX] {
        for room in [1, 69_999, 70_000, 200_000] {
            let source = Rough::new(&file[..], step, &[ErrorKind::WouldBlock]);
            let mut decoder = MultiGzDecoder::new(source);
            let (back, result) = drain(&mut decoder, room);
            result.unwrap();
            assert!(back == parts.concat(), "steps of {step}, room for {room}");
            assert!(decoder.into_parts().1.is_empty());
        }
    }

    let mut rest = file.clone();
    for part in &parts {
        let mut decoder = GzDecoder::new(&rest[..]);
        let (back, result) = drain(&mut decoder, 1_000);
        result.unwrap();
        assert!(back == *part);
        let (source, mut unused) = decoder.into_parts();
        unused.extend_from_slice(source);
        rest = unused;
    }
    assert!(rest.is_empty());
}

#[test]
fn what_follows_a_gzip_member_must_be_another() {
    let member = gzip(b"member", 6);
    for (after, kind) in [
        (&b"\0\0\0\0"[..], ErrorKind::InvalidData),
        (b"text", ErrorKind::InvalidData),
        (&member[..1], ErrorKind::UnexpectedEof),
        (&member[..member.len() - 1], ErrorKind::UnexpectedEof),
    ] {
        let file = [&member[..], after].concat();
        let (back, result) = drain(&mut MultiGzDecoder::new(&file[..]), 100);
        assert!(back.starts_with(b"member"));
        assert_eq!(result.unwrap_err().kind(), kind);
    }
    let error = MultiGzDecoder::new(io::empty()).read(&mut [0]).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::UnexpectedEof);
}

#[test]
fn calls_without_bytes_do_nothing() {
    let file = gzip(b"data", 6);
    let mut decoder = MultiGzDecoder::new(Rough::new(&file[..], 9, &[]));
    assert_eq!(decoder.read(&mut []).unwrap(), 0);
    assert_eq!(decoder.get_ref().calls, 0);
    assert_eq!(drain(&mut decoder, 9).0, b"data");
    assert_eq!(decoder.read(&mut []).unwrap(), 0);

    let mut encoder = GzEncoder::new(Vec::new(), 6);
    assert_eq!(encoder.write(&[]).unwrap(), 0);
    let file = encoder.finish().unwrap();
    let (back, result) = drain(&mut GzDecoder::new(&file[..]), 9);
    result.unwrap();
    assert!(back.is_empty());
}

#[test]
fn flushed_input_can_be_read_at_once() {
    macro_rules! test {
        ($whole:ident, $encoder:ident, $decoder:ident) => {
            let mut encoder = $encoder::new(Rough::new(Vec::new(), 3, &[]), 6);
            let mut expected = Vec::new();
            for data in [sample(10), sample(100_000)] {
                encoder.write_all(&data).unwrap();
                encoder.flush().unwrap();
                expected.extend_from_slice(&data);
                // Without the end, a decoder returns everything and then asks for more.
                let sent = &encoder.get_ref().inner;
                let (back, result) = drain(&mut $decoder::new(&sent[..]), 1_000);
                assert_eq!(result.unwrap_err().kind(), ErrorKind::UnexpectedEof);
                assert!(back == expected);
                let len = sent.len();
                encoder.flush().unwrap();
                assert_eq!(encoder.get_ref().inner.len(), len);
            }
            encoder.try_finish().unwrap();
            encoder.flush().unwrap();
            let file = encoder.finish().unwrap().inner;
            let (back, result) = drain(&mut $decoder::new(&file[..]), 1_000);
            result.unwrap();
            assert!(back == expected);
        };
    }
    formats!(test);
}

#[test]
fn a_failed_flush_can_be_repeated() {
    let data = noise(200_000);
    let sink = Rough::new(Vec::new(), 1_000, &[ErrorKind::WouldBlock]);
    let mut encoder = ZlibEncoder::new(sink, 6);
    retry(|| encoder.write_all(&data[..100_000])).unwrap();
    assert_eq!(encoder.flush().unwrap_err().kind(), ErrorKind::WouldBlock);
    // Input can also follow at once: what was flushed goes first.
    retry(|| encoder.write_all(&data[100_000..])).unwrap();
    retry(|| encoder.flush()).unwrap();
    let sent = &encoder.get_ref().inner;
    assert!(drain(&mut ZlibDecoder::new(&sent[..]), 1_000).0 == data);
}

#[test]
fn a_full_sink_is_an_error() {
    let data = noise(700_000);
    let mut room = [0; 1_000];
    let mut encoder = GzEncoder::new(&mut room[..], 6);
    let error = encoder.write_all(&data).and_then(|()| encoder.flush());
    assert_eq!(error.unwrap_err().kind(), ErrorKind::WriteZero);
    assert!(encoder.get_ref().is_empty());
    assert_eq!(encoder.finish().unwrap_err().kind(), ErrorKind::WriteZero);
    assert_eq!(room[..], {
        let mut whole = GzEncoder::new(Vec::new(), 6);
        whole.write_all(&data).unwrap();
        whole.flush().unwrap();
        whole.finish().unwrap()[..1_000].to_vec()
    });
}

#[test]
fn writing_after_the_end_is_an_error() {
    let mut encoder = DeflateEncoder::new(Vec::new(), 6);
    encoder.write_all(b"data").unwrap();
    encoder.try_finish().unwrap();
    let error = encoder.write_all(b"more").unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidInput);
    let file = encoder.finish().unwrap();
    assert_eq!(drain(&mut DeflateDecoder::new(&file[..]), 9).0, b"data");
}

/// Claims to have moved more bytes than there is room for.
struct Liar;

impl Read for Liar {
    fn read(&mut self, output: &mut [u8]) -> io::Result<usize> {
        Ok(output.len() + 1)
    }
}

impl Write for Liar {
    fn write(&mut self, input: &[u8]) -> io::Result<usize> {
        Ok(input.len() + 1)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[test]
fn impossible_lengths_are_errors() {
    let error = GzDecoder::new(Liar).read(&mut [0]).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Other);
    let error = GzEncoder::new(Liar, 6).try_finish().unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Other);
}
