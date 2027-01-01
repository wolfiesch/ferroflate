//! `reset` of the `Write` adapters: every stream is as from a new encoder, and a failing sink
//! loses, repeats and mixes up nothing.
#![cfg(feature = "std")]
use ferroflate::{
    read::{DeflateDecoder, GzDecoder, ZlibDecoder},
    write::{DeflateEncoder, GzEncoder, ResetError, ZlibEncoder},
};
use std::io::{self, ErrorKind, Read, Write};

fn text(len: usize) -> Vec<u8> {
    let mut x = 1u32;
    (0..len)
        .map(|i| {
            x = x.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            b"etaoin shrdlu"[(x >> 28) as usize % 13] ^ u8::from(i % 97 == 0)
        })
        .collect()
}

/// Bytes that do not compress, so that output comes before the end.
fn noise(len: usize) -> Vec<u8> {
    let mut x = 7u32;
    (0..len)
        .map(|_| {
            x = x.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (x >> 24) as u8
        })
        .collect()
}

/// Fails once at each of the lengths in `stops`, which descend. It is not `Debug`, as many sinks.
struct Sink {
    id: usize,
    out: Vec<u8>,
    stops: Vec<usize>,
    kind: ErrorKind,
    writes: usize,
    flushes: usize,
}

impl Sink {
    fn new(id: usize) -> Self {
        Self::failing(id, ErrorKind::Other, &[])
    }

    fn failing(id: usize, kind: ErrorKind, stops: &[usize]) -> Self {
        Self {
            id,
            out: Vec::new(),
            stops: stops.to_vec(),
            kind,
            writes: 0,
            flushes: 0,
        }
    }
}

impl Write for Sink {
    fn write(&mut self, input: &[u8]) -> io::Result<usize> {
        self.writes += 1;
        let mut n = input.len();
        if let Some(&stop) = self.stops.last() {
            if stop == self.out.len() {
                self.stops.pop();
                return match self.kind {
                    ErrorKind::WriteZero => Ok(0),
                    kind => Err(kind.into()),
                };
            }
            n = n.min(stop - self.out.len());
        }
        self.out.extend_from_slice(&input[..n]);
        Ok(n)
    }

    /// Always fails, though everything has arrived.
    fn flush(&mut self) -> io::Result<()> {
        self.flushes += 1;
        Err(ErrorKind::WouldBlock.into())
    }
}

/// Writes in parts, each followed by a flush if `flush` is set.
fn feed(encoder: &mut impl Write, data: &[u8], flush: bool) {
    for part in data.chunks(150_001) {
        encoder.write_all(part).unwrap();
        if flush {
            encoder.flush().unwrap();
        }
    }
}

/// Runs a test for each format, given its encoder and decoder.
macro_rules! formats {
    ($test:ident) => {
        $test!(GzEncoder, GzDecoder);
        $test!(ZlibEncoder, ZlibDecoder);
        $test!(DeflateEncoder, DeflateDecoder);
    };
}

#[test]
fn every_stream_is_as_from_a_new_encoder() {
    // Long and short, repetitive and not, so that state left behind would show.
    let inputs = [
        text(0),
        text(300),
        noise(600_000),
        text(300),
        text(0),
        text(200_000),
        noise(1),
        text(200_000),
    ];
    macro_rules! test {
        ($encoder:ident, $decoder:ident) => {
            for level in [0, 1, 3, 4, 6, 7, 10] {
                let mut encoder = $encoder::new(Vec::new(), level);
                for (i, data) in inputs.iter().enumerate() {
                    let flush = i % 3 == 1;
                    feed(&mut encoder, data, flush);
                    let file = encoder.reset(Vec::new()).unwrap();

                    let mut fresh = $encoder::new(Vec::new(), level);
                    feed(&mut fresh, data, flush);
                    assert!(file == fresh.finish().unwrap(), "level {level}, input {i}");

                    let mut back = Vec::new();
                    $decoder::new(&file[..]).read_to_end(&mut back).unwrap();
                    assert!(back == *data, "level {level}, input {i}");
                }
                // Nothing is written ahead of input.
                assert!(encoder.get_ref().is_empty());
            }
        };
    }
    formats!(test);
}

#[test]
fn a_finished_stream_is_not_finished_again() {
    macro_rules! test {
        ($encoder:ident, $decoder:ident) => {
            for data in [text(0), text(3_000)] {
                let mut fresh = $encoder::new(Vec::new(), 6);
                fresh.write_all(&data).unwrap();
                let file = fresh.finish().unwrap();

                let mut encoder = $encoder::new(Sink::new(0), 6);
                for id in 0..3 {
                    encoder.write_all(&data).unwrap();
                    encoder.try_finish().unwrap();
                    let writes = encoder.get_ref().writes;
                    let sink = encoder.reset(Sink::new(id + 1)).unwrap();
                    assert_eq!((sink.id, sink.writes, sink.flushes), (id, writes, 0));
                    assert!(sink.out == file);
                }
                // The last reset also allows input again after `try_finish`.
                encoder.write_all(&data).unwrap();
                assert!(encoder.finish().unwrap().out == file);
            }
        };
    }
    formats!(test);
}

#[test]
fn a_failed_reset_goes_on_where_it_stopped() {
    let (data, other) = (text(400), text(900));
    macro_rules! test {
        ($encoder:ident, $decoder:ident) => {
            let whole = |data: &[u8]| {
                let mut encoder = $encoder::new(Vec::new(), 6);
                encoder.write_all(data).unwrap();
                encoder.finish().unwrap()
            };
            let (file, other_file) = (whole(&data), whole(&other));
            for kind in [
                ErrorKind::WouldBlock,
                ErrorKind::WriteZero,
                ErrorKind::BrokenPipe,
            ] {
                for stop in 0..file.len() {
                    for finish_first in [false, true] {
                        let mut encoder = $encoder::new(Sink::failing(0, kind, &[stop]), 6);
                        encoder.write_all(&data).unwrap();
                        let failed = encoder.reset(Sink::new(1)).err().unwrap();
                        assert_eq!(failed.error.kind(), kind);
                        assert_eq!((failed.sink.id, failed.sink.writes), (1, 0));
                        assert_eq!(encoder.get_ref().id, 0);
                        assert!(encoder.get_ref().out == file[..stop]);
                        // The old stream has ended, so this must not reach either one.
                        let error = encoder.write(b"more").unwrap_err();
                        assert_eq!(error.kind(), ErrorKind::InvalidInput);

                        if finish_first {
                            encoder.try_finish().unwrap();
                        }
                        let old = encoder.reset(failed.sink).unwrap();
                        assert_eq!((old.id, old.flushes), (0, 0));
                        assert!(old.out == file, "{kind:?} at {stop}");

                        encoder.write_all(&other).unwrap();
                        let new = encoder.finish().unwrap();
                        assert_eq!(new.id, 1);
                        assert!(new.out == other_file, "{kind:?} at {stop}");
                    }
                }
            }
        };
    }
    formats!(test);
}

#[test]
fn interrupted_writes_are_repeated() {
    macro_rules! test {
        ($encoder:ident, $decoder:ident) => {
            let mut fresh = $encoder::new(Vec::new(), 6);
            fresh.write_all(b"some text").unwrap();
            let file = fresh.finish().unwrap();
            // Twice in a row at the start, then before every byte.
            let mut stops: Vec<usize> = (0..file.len()).rev().collect();
            stops.push(0);
            let sink = Sink::failing(0, ErrorKind::Interrupted, &stops);
            let mut encoder = $encoder::new(sink, 6);
            encoder.write_all(b"some text").unwrap();
            let sink = encoder.reset(Sink::new(1)).unwrap();
            assert!(sink.out == file && sink.stops.is_empty());
        };
    }
    formats!(test);
}

#[test]
fn long_streams_survive_many_failures() {
    let data = noise(700_000);
    macro_rules! test {
        ($encoder:ident, $decoder:ident) => {
            let mut fresh = $encoder::new(Vec::new(), 6);
            feed(&mut fresh, &data, false);
            let file = fresh.finish().unwrap();
            let end = file.len();
            // Around the edges of the output buffer, both while writing and in `reset`.
            let stops = [
                end - 1,
                end - 9,
                600_000,
                540_000,
                300_000,
                65_537,
                65_536,
                65_535,
                1,
                0,
            ];
            let sink = Sink::failing(0, ErrorKind::WouldBlock, &stops);
            let mut encoder = $encoder::new(sink, 6);
            for part in data.chunks(150_001) {
                let mut rest = part;
                while !rest.is_empty() {
                    match encoder.write(rest) {
                        Ok(n) => rest = &rest[n..],
                        Err(error) => assert_eq!(error.kind(), ErrorKind::WouldBlock),
                    }
                }
            }
            let (mut next, mut failures) = (Sink::new(1), 0);
            let old = loop {
                match encoder.reset(next) {
                    Ok(old) => break old,
                    Err(ResetError { error, sink }) => {
                        assert_eq!(error.kind(), ErrorKind::WouldBlock);
                        assert_eq!((sink.id, sink.writes), (1, 0));
                        next = sink;
                        failures += 1;
                    }
                }
            };
            assert!(failures >= 2 && old.stops.is_empty());
            assert!(old.out == file);
        };
    }
    formats!(test);
}

#[test]
fn reset_completes_a_failed_flush_once() {
    let data = text(400);
    macro_rules! test {
        ($encoder:ident, $decoder:ident) => {
            // The second write sends the wrapper header, but none of this short block yet.
            let mut fresh = $encoder::new(Vec::new(), 6);
            fresh.write_all(&data[..1]).unwrap();
            fresh.write_all(&data[1..]).unwrap();
            let header = fresh.get_ref().len();
            let unflushed = fresh.finish().unwrap();
            let mut fresh = $encoder::new(Vec::new(), 6);
            fresh.write_all(&data).unwrap();
            fresh.flush().unwrap();
            let flushed = fresh.get_ref().len();
            let file = fresh.finish().unwrap();
            // At `flushed` all has arrived, and only flushing the sink itself fails.
            for stop in 0..=flushed {
                for tries in [1, 3] {
                    let sink = Sink::failing(0, ErrorKind::WouldBlock, &[stop]);
                    let mut encoder = $encoder::new(sink, 6);
                    encoder.write_all(&data).unwrap();
                    for _ in 0..tries {
                        let error = encoder.flush().unwrap_err();
                        assert_eq!(error.kind(), ErrorKind::WouldBlock);
                    }
                    let flushes = encoder.get_ref().flushes;
                    let mut next = Sink::new(1);
                    if stop == flushed {
                        let failed = encoder.reset(next).err().unwrap();
                        assert_eq!(failed.error.kind(), ErrorKind::WouldBlock);
                        next = failed.sink;
                    }
                    let old = encoder.reset(next).unwrap();
                    // A failure sending the header precedes the sync marker. Unless flush was
                    // retried, reset finishes that block directly.
                    let expected = if tries == 1 && stop < header {
                        &unflushed
                    } else {
                        &file
                    };
                    assert!(&old.out == expected, "stopped at {stop}, {tries} tries");
                    assert_eq!(old.flushes, flushes);
                }
            }
        };
    }
    formats!(test);
}

#[test]
fn reset_errors_convert_to_the_error_of_the_sink() {
    /// Its error has a payload, which must survive.
    struct Full;

    impl Write for Full {
        fn write(&mut self, _: &[u8]) -> io::Result<usize> {
            Err(io::Error::new(ErrorKind::Other, "disk full"))
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    fn as_io() -> io::Result<()> {
        GzEncoder::new(Full, 6).reset(Full)?;
        Ok(())
    }

    fn boxed() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
        GzEncoder::new(Full, 6).reset(Full)?;
        Ok(())
    }

    let error = as_io().unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Other);
    assert_eq!(error.get_ref().unwrap().to_string(), "disk full");
    assert_eq!(boxed().unwrap_err().to_string(), "disk full");
}
