//! The `BufRead` adapters: what they take from the source and when, and what they return first.
#![cfg(feature = "std")]
use ferroflate::{
    bufread::{DeflateDecoder, GzDecoder, MultiGzDecoder, ZlibDecoder},
    deflate, gzip,
    inflate::Error,
    zlib, DecompressError,
};
use std::collections::VecDeque;
use std::io::{self, BufRead, BufReader, ErrorKind, Read};
use DecompressError::{Invalid, OutputLimit};

fn sample(len: usize) -> Vec<u8> {
    let mut x = 1u32;
    (0..len)
        .map(|i| {
            x = x.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            b"etaoin shrdlu"[(x >> 28) as usize % 13] ^ u8::from(i % 97 == 0)
        })
        .collect()
}

type Piece<'a> = Result<&'a [u8], ErrorKind>;

/// Has one piece at a time in its buffer, and fails where there is an error between them.
struct Source<'a> {
    buffer: &'a [u8],
    pieces: VecDeque<Piece<'a>>,
    /// How often the buffer was empty when asked for input.
    reads: usize,
}

const ERRORS: &[ErrorKind] = &[ErrorKind::Interrupted, ErrorKind::WouldBlock];

impl<'a> Source<'a> {
    fn new(pieces: impl Into<VecDeque<Piece<'a>>>) -> Self {
        Self {
            buffer: &[],
            pieces: pieces.into(),
            reads: 0,
        }
    }

    /// Pieces of `step` bytes, with one of `ERRORS` before each.
    fn rough(data: &'a [u8], step: usize) -> Self {
        let errors = ERRORS.iter().cycle();
        let pieces: VecDeque<_> = data
            .chunks(step)
            .zip(errors)
            .flat_map(|(piece, &error)| [Err(error), Ok(piece)])
            .collect();
        Self::new(pieces)
    }

    /// All that was not consumed.
    fn rest(&self) -> Vec<u8> {
        let pieces = self.pieces.iter().filter_map(|piece| piece.ok());
        let mut rest = self.buffer.to_vec();
        pieces.for_each(|piece| rest.extend_from_slice(piece));
        rest
    }
}

impl Read for Source<'_> {
    fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
        unreachable!("the decoders use the buffer")
    }
}

impl BufRead for Source<'_> {
    fn fill_buf(&mut self) -> io::Result<&[u8]> {
        if self.buffer.is_empty() {
            self.reads += 1;
            if let Some(piece) = self.pieces.pop_front() {
                self.buffer = piece?;
            }
        }
        Ok(self.buffer)
    }

    fn consume(&mut self, count: usize) {
        self.buffer = &self.buffer[count..];
    }
}

/// Reads to the end or any error. Returns the output in either case.
fn read_on(decoder: &mut impl Read, buffer: &mut [u8]) -> (Vec<u8>, io::Result<()>) {
    let mut out = Vec::new();
    loop {
        match decoder.read(buffer) {
            Ok(0) => return (out, Ok(())),
            Ok(n) => out.extend_from_slice(&buffer[..n]),
            Err(error) => return (out, Err(error)),
        }
    }
}

/// Reads to the end or an error that is not one of `ERRORS`, `room` bytes at a time.
fn drain(decoder: &mut impl Read, room: usize) -> (Vec<u8>, io::Result<()>) {
    let (mut out, mut buffer) = (Vec::new(), vec![0; room]);
    loop {
        let (part, result) = read_on(decoder, &mut buffer);
        out.extend_from_slice(&part);
        match result {
            Err(error) if ERRORS.contains(&error.kind()) => {}
            result => return (out, result),
        }
    }
}

/// Why the data is invalid. An `inflate::Error` has to be there as such.
fn reason(error: &io::Error) -> DecompressError {
    assert_eq!(error.kind(), ErrorKind::InvalidData);
    let inner = error.get_ref().unwrap();
    match inner.downcast_ref::<Error>() {
        Some(&error) => Invalid(error),
        None => {
            assert_eq!(inner.downcast_ref::<DecompressError>(), Some(&OutputLimit));
            OutputLimit
        }
    }
}

/// Checks that a decoder returns this output and then the error, again and without more input.
macro_rules! fails {
    ($decoder:expr, $room:expr, $output:expr, $reason:expr) => {{
        let mut decoder = $decoder;
        let (back, result) = drain(&mut decoder, $room);
        assert!(back == $output, "{} bytes, room for {}", back.len(), $room);
        let reads = decoder.get_ref().reads;
        assert_eq!(decoder.read(&mut []).unwrap(), 0);
        let again = decoder.read(&mut [0; 5]).unwrap_err();
        assert_eq!(reason(&result.unwrap_err()), $reason);
        assert_eq!(reason(&again), $reason);
        assert_eq!(decoder.get_ref().reads, reads);
    }};
}

/// Runs a test for each format, given its one-shot function and decoder.
macro_rules! formats {
    ($test:ident) => {
        $test!(gzip, GzDecoder);
        $test!(zlib, ZlibDecoder);
        $test!(deflate, DeflateDecoder);
    };
}

#[test]
fn nothing_past_the_end_is_taken() {
    macro_rules! test {
        ($whole:ident, $decoder:ident) => {
            for data in [sample(0), sample(1), sample(20_000), vec![7; 30_000]] {
                let mut file = $whole(&data, 6);
                let end = file.len();
                file.extend_from_slice(b"\x1f\x8bnext");
                for step in [1, 1_000, end, usize::MAX] {
                    for room in [1, 999, data.len().max(1), 200_000] {
                        let mut decoder = $decoder::new(Source::rough(&file, step));
                        let (back, result) = drain(&mut decoder, room);
                        result.unwrap();
                        assert!(back == data, "steps of {step}, room for {room}");
                        // The end stays the end.
                        assert_eq!(decoder.read(&mut [0; 9]).unwrap(), 0);
                        let source = decoder.into_inner();
                        assert_eq!(source.rest(), &file[end..]);
                        // An error and a piece each, up to the one with the last byte.
                        assert_eq!(source.reads, 2 * ((end - 1) / step + 1));
                    }
                }
            }
        };
    }
    formats!(test);
}

#[test]
fn different_streams_follow_each_other() {
    let parts = [sample(3_000), sample(0), sample(500)];
    let file = [
        &zlib(&parts[0], 6)[..],
        &gzip(&parts[1], 6),
        &deflate(&parts[2], 6),
        b"plain",
    ]
    .concat();
    for capacity in [1, 5, 10_000] {
        let mut source = BufReader::with_capacity(capacity, &file[..]);
        let mut back = Vec::new();
        let mut decoder = ZlibDecoder::new(&mut source);
        decoder.read_to_end(&mut back).unwrap();
        assert!(back == parts[0]);
        let mut decoder = GzDecoder::new(decoder.into_inner());
        assert_eq!(decoder.read_to_end(&mut back).unwrap(), 0);
        let mut decoder = DeflateDecoder::new(decoder.into_inner());
        decoder.read_to_end(&mut back).unwrap();
        assert!(back == parts.concat());
        let mut text = String::new();
        source.read_to_string(&mut text).unwrap();
        assert_eq!(text, "plain");
    }
}

#[test]
fn output_comes_before_more_input() {
    macro_rules! test {
        ($whole:ident, $decoder:ident) => {
            // The run at the end makes the decoder hold a lot for a little input.
            let data = [sample(150), vec![7; 700]].concat();
            let file = $whole(&data, 6);
            for cut in 1..file.len() {
                let (first, second) = file.split_at(cut);
                // All that the first piece codes, as nothing is held with this much room.
                let (all, _) = drain(&mut $decoder::new(first), 10_000);
                for room in [1, 2, 300, 10_000] {
                    let mut decoder = $decoder::new(Source::new([
                        Ok(first),
                        Err(ErrorKind::Other),
                        Ok(second),
                        Err(ErrorKind::Other),
                    ]));
                    let mut buffer = vec![0; room];
                    let (mut back, result) = read_on(&mut decoder, &mut buffer);
                    assert_eq!(result.unwrap_err().kind(), ErrorKind::Other);
                    assert!(back == all, "cut at {cut}, room for {room}");
                    // Any error can be tried again. The last one is out of reach.
                    let (rest, result) = read_on(&mut decoder, &mut buffer);
                    result.unwrap();
                    back.extend_from_slice(&rest);
                    assert!(back == data, "cut at {cut}, room for {room}");
                    assert_eq!(decoder.get_ref().reads, 3);
                }
            }
        };
    }
    formats!(test);
}

#[test]
fn reads_are_full_while_the_buffer_has_input() {
    macro_rules! test {
        ($whole:ident, $decoder:ident) => {
            let data = sample(150_000);
            for level in [0, 1, 6] {
                let file = $whole(&data, level);
                for room in [10, 1_000, 70_000] {
                    let mut decoder = $decoder::new(&file[..]);
                    let mut buffer = vec![0; room];
                    for part in data.chunks(room) {
                        let n = decoder.read(&mut buffer).unwrap();
                        assert_eq!(n, part.len(), "level {level}, room for {room}");
                        assert!(buffer[..n] == *part);
                    }
                    assert_eq!(decoder.read(&mut buffer).unwrap(), 0);
                }
            }
        };
    }
    formats!(test);
}

#[test]
fn damage_is_reported_after_the_output_before_it_and_again() {
    let data = sample(20_000);
    let mut bad_gzip = gzip(&data, 6);
    let at = bad_gzip.len() - 8;
    bad_gzip[at] ^= 1;
    let mut bad_zlib = zlib(&data, 6);
    *bad_zlib.last_mut().unwrap() ^= 1;
    // A valid stored block, then one of the reserved type.
    let bad_block = b"\0\x03\0\xfc\xffabc\x07more";
    let mismatch = Invalid(Error::ChecksumMismatch);
    let malformed = Invalid(Error::Malformed);
    for step in [1, 500, usize::MAX] {
        for room in [1, 1_000, 200_000] {
            let bad = || Source::rough(&bad_gzip, step);
            fails!(GzDecoder::new(bad()), room, data, mismatch);
            fails!(MultiGzDecoder::new(bad()), room, data, mismatch);
            let bad = Source::rough(&bad_zlib, step);
            fails!(ZlibDecoder::new(bad), room, data, mismatch);
            let bad = Source::rough(bad_block, step);
            fails!(DeflateDecoder::new(bad), room, b"abc", malformed);
            let plain = Source::rough(b"plain", step);
            fails!(GzDecoder::new(plain), room, b"", malformed);
        }
    }
}

#[test]
fn truncated_streams_are_errors_after_their_output() {
    macro_rules! test {
        ($whole:ident, $decoder:ident) => {
            let data = sample(600);
            let file = $whole(&data, 6);
            for end in 0..file.len() {
                for room in [1, 1_000] {
                    let mut decoder = $decoder::new(Source::rough(&file[..end], 50));
                    let (back, result) = drain(&mut decoder, room);
                    assert_eq!(result.unwrap_err().kind(), ErrorKind::UnexpectedEof);
                    assert!(data.starts_with(&back));
                    let again = decoder.read(&mut [0]).unwrap_err();
                    assert_eq!(again.kind(), ErrorKind::UnexpectedEof);
                }
            }
        };
    }
    formats!(test);
    test!(gzip, MultiGzDecoder);
}

#[test]
fn limits_are_exact() {
    macro_rules! test {
        ($whole:ident, $decoder:ident) => {
            let data = sample(10_000);
            for level in [0, 6] {
                let file = $whole(&data, level);
                for step in [100, usize::MAX] {
                    for room in [1, 1_000, 200_000] {
                        let source = || Source::rough(&file, step);
                        for limit in [0, 1, 999, 1_000, 9_999] {
                            let decoder = $decoder::with_limit(source(), limit as u64);
                            fails!(decoder, room, data[..limit], OutputLimit);
                        }
                        for limit in [10_000, 10_001, u64::MAX] {
                            let mut decoder = $decoder::with_limit(source(), limit);
                            let (back, result) = drain(&mut decoder, room);
                            result.unwrap();
                            assert!(back == data, "limit {limit}, room for {room}");
                        }
                    }
                }
            }
        };
    }
    formats!(test);
    test!(gzip, MultiGzDecoder);
}

#[test]
fn members_decode_as_one_within_one_limit() {
    let parts = [sample(0), sample(20_000), sample(0), sample(9), sample(0)];
    let data = parts.concat();
    let files = parts.each_ref().map(|part| gzip(part, 6));
    let file = files.concat();
    // The first member and the first piece can end together.
    for step in [1, files[0].len() - 1, files[0].len(), 5_000, usize::MAX] {
        for room in [1, 20_000, 200_000] {
            let source = || Source::rough(&file, step);
            for limit in [20_009, 20_010, u64::MAX] {
                let mut decoder = MultiGzDecoder::with_limit(source(), limit);
                let (back, result) = drain(&mut decoder, room);
                result.unwrap();
                assert!(back == data, "steps of {step}, room for {room}");
                // A source that has ended is not asked again.
                let reads = decoder.get_ref().reads;
                assert_eq!(decoder.read(&mut [0; 9]).unwrap(), 0);
                let source = decoder.into_inner();
                assert_eq!(source.reads, reads);
                assert!(source.rest().is_empty());
            }
            for limit in [0, 19_999, 20_000, 20_008] {
                let decoder = MultiGzDecoder::with_limit(source(), limit as u64);
                fails!(decoder, room, data[..limit], OutputLimit);
            }
        }
    }
}

#[test]
fn a_member_is_returned_before_looking_for_another() {
    let (one, two) = (gzip(b"one", 6), gzip(b"two", 6));
    for room in [1, 3, 100] {
        let other = || Err(ErrorKind::Other);
        let source = Source::new([Ok(&one[..]), other(), other(), Ok(&two[..])]);
        let mut decoder = MultiGzDecoder::new(source);
        let mut buffer = vec![0; room];
        for expected in [&b"one"[..], b""] {
            let (back, result) = read_on(&mut decoder, &mut buffer);
            assert_eq!(back, expected);
            assert_eq!(result.unwrap_err().kind(), ErrorKind::Other);
        }
        let (back, result) = read_on(&mut decoder, &mut buffer);
        result.unwrap();
        assert_eq!(back, b"two");
    }
}

#[test]
fn many_empty_members_fit_any_limit() {
    let file = gzip(b"", 6).repeat(50_000);
    let mut decoder = MultiGzDecoder::with_limit(&file[..], 0);
    assert_eq!(decoder.read(&mut [0]).unwrap(), 0);
    assert!(decoder.into_inner().is_empty());
}

#[test]
fn what_follows_a_member_must_be_another() {
    let member = gzip(b"member", 6);
    for step in [1, member.len(), usize::MAX] {
        for after in [&b"\0\0\0\0"[..], b"text", b"\x1f\0"] {
            let file = [&member[..], after].concat();
            let decoder = MultiGzDecoder::new(Source::rough(&file, step));
            fails!(decoder, 100, b"member", Invalid(Error::Malformed));
        }
        for end in 1..member.len() {
            let file = [&member[..], &member[..end]].concat();
            let mut decoder = MultiGzDecoder::new(Source::rough(&file, step));
            let (back, result) = drain(&mut decoder, 100);
            assert!(back.starts_with(b"member"));
            assert_eq!(result.unwrap_err().kind(), ErrorKind::UnexpectedEof);
        }
    }
}

#[test]
fn calls_without_room_do_nothing() {
    macro_rules! test {
        ($whole:ident, $decoder:ident) => {
            let file = $whole(b"data", 6);
            let mut decoder = $decoder::new(Source::new([Ok::<_, ErrorKind>(&file[..])]));
            assert_eq!(decoder.read(&mut []).unwrap(), 0);
            assert_eq!(decoder.get_ref().reads, 0);
            // With output held, this is not the end.
            assert_eq!(decoder.read(&mut [0]).unwrap(), 1);
            assert_eq!(decoder.read(&mut []).unwrap(), 0);
            assert_eq!(drain(&mut decoder, 9).0, b"ata");
            assert_eq!(decoder.read(&mut []).unwrap(), 0);
        };
    }
    formats!(test);
    test!(gzip, MultiGzDecoder);
}
