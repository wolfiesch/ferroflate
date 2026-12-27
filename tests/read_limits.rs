//! Output limits of the `read` decoders, with sources that stop and fail.
#![cfg(feature = "std")]
use ferroflate::{
    deflate, gzip,
    inflate::Error,
    read::{DeflateDecoder, GzDecoder, MultiGzDecoder, ZlibDecoder},
    zlib, DecompressError,
};
use std::io::{self, ErrorKind, Read};

fn sample(len: usize) -> Vec<u8> {
    let mut x = 1u32;
    (0..len)
        .map(|i| {
            x = x.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            b"etaoin shrdlu"[(x >> 28) as usize % 13] ^ u8::from(i % 97 == 0)
        })
        .collect()
}

/// Returns at most `step` bytes per call, and fails before each call that returns any.
struct Rough<'a> {
    rest: &'a [u8],
    step: usize,
    calls: usize,
}

impl<'a> Rough<'a> {
    fn new(rest: &'a [u8], step: usize) -> Self {
        Self {
            rest,
            step,
            calls: 0,
        }
    }
}

impl Read for Rough<'_> {
    fn read(&mut self, output: &mut [u8]) -> io::Result<usize> {
        self.calls += 1;
        match self.calls % 4 {
            1 => return Err(ErrorKind::WouldBlock.into()),
            3 => return Err(ErrorKind::Interrupted.into()),
            _ => {}
        }
        let room = output.len().min(self.step);
        self.rest.read(&mut output[..room])
    }
}

/// Reads to the end or an error of the decoder, `room` bytes at a time.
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

fn reason<E: std::error::Error + 'static>(error: &io::Error) -> Option<&E> {
    assert_eq!(error.kind(), ErrorKind::InvalidData);
    error.get_ref()?.downcast_ref()
}

#[track_caller]
fn assert_over_limit(error: io::Error) {
    assert_eq!(reason(&error), Some(&DecompressError::OutputLimit));
}

#[track_caller]
fn assert_invalid(error: io::Error, expected: Error) {
    assert_eq!(reason(&error), Some(&expected));
}

/// Runs a test for each decoder, given the one-shot function for its format.
macro_rules! decoders {
    ($test:ident) => {
        $test!(gzip, GzDecoder);
        $test!(gzip, MultiGzDecoder);
        $test!(zlib, ZlibDecoder);
        $test!(deflate, DeflateDecoder);
    };
}

#[test]
fn limits_are_exact_however_input_and_output_are_cut() {
    macro_rules! test {
        ($whole:ident, $decoder:ident) => {
            for len in [0, 1, 70_000] {
                let data = sample(len);
                let file = $whole(&data, 6);
                for limit in [0, 1, len.saturating_sub(1), len, len + 1, usize::MAX] {
                    for (step, room) in [(1, 1_000), (999, 1), (7, 70_000), (usize::MAX, 100_000)] {
                        let case = format!("{len} bytes, limit {limit}, {step} in, {room} out");
                        let source = Rough::new(&file, step);
                        let mut decoder = $decoder::with_limit(source, limit as u64);
                        let (back, result) = drain(&mut decoder, room);
                        assert!(back == data[..len.min(limit)], "{case}");
                        assert_eq!(result.is_ok(), len <= limit, "{case}");
                        if let Err(error) = result {
                            assert_over_limit(error);
                            // It stays that way, whatever the source would do next.
                            let calls = decoder.get_ref().calls;
                            assert_over_limit(decoder.read(&mut [0; 9]).unwrap_err());
                            assert_eq!(decoder.get_ref().calls, calls, "{case}");
                        }
                    }
                }
            }
        };
    }
    decoders!(test);
}

#[test]
fn members_share_one_limit() {
    let parts = [0, 70_000, 0, 900, 0].map(sample);
    let (data, total) = (parts.concat(), 70_900);
    let file: Vec<u8> = parts.iter().flat_map(|part| gzip(part, 6)).collect();
    for (step, room) in [(1, 1_000), (999, 1), (usize::MAX, 100_000)] {
        for limit in [0, 69_999, 70_000, 70_001, total - 1, total, total + 1] {
            let mut decoder = MultiGzDecoder::with_limit(Rough::new(&file, step), limit as u64);
            let (back, result) = drain(&mut decoder, room);
            assert!(back == data[..total.min(limit)], "limit {limit}");
            if limit < total {
                assert_over_limit(result.unwrap_err());
            } else {
                result.unwrap();
                let (source, unused) = decoder.into_parts();
                assert!(source.rest.is_empty() && unused.is_empty());
            }
        }
    }

    let empty = gzip(b"", 6).repeat(3);
    let (back, result) = drain(&mut MultiGzDecoder::with_limit(&empty[..], 0), 9);
    result.unwrap();
    assert!(back.is_empty());
}

#[test]
fn what_follows_a_member_is_checked_at_the_limit() {
    let member = gzip(b"member", 6);
    let decode = |after: &[u8]| {
        let file = [&member[..], after].concat();
        let (back, result) = drain(&mut MultiGzDecoder::with_limit(&file[..], 6), 100);
        assert_eq!(back, b"member");
        result.unwrap_err()
    };
    assert_invalid(decode(&[0; 8]), Error::Malformed);
    assert_eq!(decode(&member[..1]).kind(), ErrorKind::UnexpectedEof);
    assert_over_limit(decode(&member));
}

#[test]
fn split_checksums_are_checked_at_the_limit() {
    macro_rules! test {
        ($whole:ident, $decoder:ident) => {
            let data = sample(1_000);
            let file = $whole(&data, 6);
            let mut damaged = file.clone();
            *damaged.last_mut().unwrap() ^= 1;
            for cut in file.len() - 9..file.len() {
                let decode = |file: &[u8], limit| {
                    let source = file[..cut].chain(&file[cut..]);
                    let (back, result) = drain(&mut $decoder::with_limit(source, limit), 1_000);
                    assert!(back == data[..limit as usize]);
                    result
                };
                decode(&file, 1_000).unwrap();
                assert_invalid(
                    decode(&damaged, 1_000).unwrap_err(),
                    Error::ChecksumMismatch,
                );
                assert_over_limit(decode(&damaged, 999).unwrap_err());
            }
        };
    }
    test!(gzip, GzDecoder);
    test!(gzip, MultiGzDecoder);
    test!(zlib, ZlibDecoder);
}

#[test]
fn damage_within_the_limit_is_reported_as_such() {
    // A valid stored block, then one of the reserved type.
    let file = b"\0\x03\0\xfc\xffabc\x07";
    for room in [1, 100] {
        for limit in [3, 4] {
            let mut decoder = DeflateDecoder::with_limit(&file[..], limit);
            let (back, result) = drain(&mut decoder, room);
            assert_eq!(back, b"abc");
            assert_invalid(result.unwrap_err(), Error::Malformed);
            assert_invalid(decoder.read(&mut [0]).unwrap_err(), Error::Malformed);
        }
        let (back, result) = drain(&mut DeflateDecoder::with_limit(&file[..], 2), room);
        assert_eq!(back, b"ab");
        assert_over_limit(result.unwrap_err());
    }
}

#[test]
fn truncated_streams_at_the_limit_are_not_over_it() {
    macro_rules! test {
        ($whole:ident, $decoder:ident) => {
            let data = sample(600);
            let file = $whole(&data, 6);
            for end in 0..file.len() {
                let mut decoder = $decoder::with_limit(&file[..end], 600);
                let (back, result) = drain(&mut decoder, 100);
                assert_eq!(result.unwrap_err().kind(), ErrorKind::UnexpectedEof);
                assert!(data.starts_with(&back));
            }
        };
    }
    decoders!(test);
}

#[test]
fn unused_input_is_returned_at_the_end_and_over_the_limit() {
    macro_rules! test {
        ($whole:ident, $decoder:ident) => {
            let data = sample(70_000);
            let mut file = $whole(&data, 6);
            let end = file.len();
            file.extend_from_slice(&sample(100_000));
            for step in [1, end - 1, end + 1, usize::MAX] {
                for limit in [10, 70_000] {
                    let mut decoder = $decoder::with_limit(Rough::new(&file, step), limit);
                    let (back, result) = drain(&mut decoder, 1_000);
                    assert!(back == data[..limit as usize]);
                    let (source, mut rest) = decoder.into_parts();
                    rest.extend_from_slice(source.rest);
                    if limit == 70_000 {
                        result.unwrap();
                        assert!(rest == file[end..], "steps of {step}");
                    } else {
                        // Where the decoder stops is up to it, but that is within the stream.
                        assert_over_limit(result.unwrap_err());
                        assert!(rest.len() > file.len() - end, "steps of {step}");
                        assert!(file.ends_with(&rest), "steps of {step}");
                    }
                }
            }
        };
    }
    test!(gzip, GzDecoder);
    test!(zlib, ZlibDecoder);
    test!(deflate, DeflateDecoder);
}
