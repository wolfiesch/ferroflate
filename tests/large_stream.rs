//! First `Finish` calls with more input than an ordinary streaming chunk.
use std::io::Read;

use ferroflate::{Encoder, Flush, Progress};
use flate2::bufread::{DeflateDecoder, GzDecoder, ZlibDecoder};

/// Most input an ordinary streaming call encodes at once.
const CHUNK: usize = 2 * 1024 * 1024;

fn noise(len: usize) -> Vec<u8> {
    let mut state = 1234567u32;
    (0..len)
        .map(|_| {
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            state as u8
        })
        .collect()
}

/// Letters with skewed frequencies.
fn letters(len: usize) -> Vec<u8> {
    let mut bytes = noise(len);
    for b in &mut bytes {
        *b = b"eeeettaoinshrdlu"[usize::from(*b >> 4)];
    }
    bytes
}

fn encoder(format: usize, level: u8) -> Encoder {
    match format {
        2 => Encoder::gzip(level),
        _ => Encoder::new(format == 1, level),
    }
}

/// Finishes `data` with one buffer size after another, repeating the last one.
fn finish(e: &mut Encoder, mut data: &[u8], rooms: &[usize]) -> Vec<u8> {
    let mut buffer = vec![0; *rooms.iter().max().unwrap()];
    let mut wire = Vec::new();
    for call in 0.. {
        let room = rooms[call.min(rooms.len() - 1)];
        let waiting = e.has_pending_output();
        let p = e.compress(data, &mut buffer[..room], Flush::Finish);
        if room == 0 {
            assert_eq!(p, Progress::default());
            assert_eq!(e.has_pending_output(), waiting);
        } else {
            assert_eq!(p.consumed, data.len());
        }
        data = &data[p.consumed..];
        wire.extend_from_slice(&buffer[..p.written]);
        if p.done {
            break;
        }
        assert_eq!(p.written, room);
    }
    assert!(data.is_empty());
    wire
}

fn check(format: usize, wire: &[u8], data: &[u8]) {
    let mut back = Vec::new();
    let mut rest = wire;
    match format {
        0 => DeflateDecoder::new(&mut rest).read_to_end(&mut back),
        1 => ZlibDecoder::new(&mut rest).read_to_end(&mut back),
        _ => GzDecoder::new(&mut rest).read_to_end(&mut back),
    }
    .unwrap();
    assert!(back == data, "format {format} decoded wrongly");
    assert!(rest.is_empty(), "format {format} has bytes after the end");
}

#[test]
fn a_call_can_end_just_before_at_or_after_the_last_byte() {
    let input = letters(2 * CHUNK + 40_000);
    for (format, level) in [(0, 1), (1, 6), (2, 0)] {
        let mut e = encoder(format, level);
        let wire = finish(&mut e, &input, &[4096]);
        check(format, &wire, &input);
        let end = wire.len();
        for first in [end - 1, end, end + 1] {
            e.reset();
            let mut buffer = vec![0; first];
            let p = e.compress(&input, &mut buffer, Flush::Finish);
            assert_eq!(p.consumed, input.len());
            assert_eq!(p.done, first >= end);
            assert_eq!(e.has_pending_output(), first < end);
            assert!(buffer[..p.written] == wire[..first.min(end)]);
            e.reset();
            assert!(finish(&mut e, &input, &[0, first, 0, 1, 4096]) == wire);
        }
    }
}

#[test]
fn matches_reach_across_the_streaming_chunk_size() {
    let mut input = noise(CHUNK);
    input.extend_from_within(CHUNK - 32_768 + 3..CHUNK - 2_000);
    for level in 1..=10 {
        let mut e = Encoder::new(true, level);
        // Force a real streaming boundary. A first Finish would use the one-shot parser.
        let mut wire = vec![0; 2 * input.len()];
        let p = e.compress(&input[..CHUNK], &mut wire, Flush::None);
        assert_eq!(p.consumed, CHUNK);
        assert!(!e.has_pending_output());
        wire.truncate(p.written);
        let tail = finish(&mut e, &input[CHUNK..], &[4096]);
        assert!(tail.len() < 1000, "level {level}");
        wire.extend(tail);
        check(1, &wire, &input);
    }
}

#[test]
fn level_changes_do_not_alter_pending_output() {
    let input = letters(CHUNK + 500_000);
    for (old, new) in [(0, 9), (6, 0)] {
        let mut e = Encoder::gzip(old);
        let mut wire = vec![0; 1];
        let p = e.compress(&input, &mut wire, Flush::Finish);
        assert_eq!((p.consumed, p.written), (input.len(), 1));
        assert!(e.has_pending_output());
        e.set_level(new);
        wire.extend(finish(&mut e, &[], &[4093]));
        assert!(wire == ferroflate::gzip(&input, old));
        check(2, &wire, &input);
        e.reset();
        assert!(finish(&mut e, &input, &[4093]) == ferroflate::gzip(&input, new));
    }
}

#[test]
fn a_finished_long_stream_leaves_nothing_behind() {
    let long = letters(CHUNK + 100_000);
    let other = noise(CHUNK + 1);
    for (format, level) in [(0, 1), (1, 3), (2, 6), (1, 9)] {
        let mut reused = encoder(format, level);
        finish(&mut reused, &long, &[65_536]);
        for data in [&other[..], b"", b"abc", &long] {
            reused.reset();
            let wire = finish(&mut reused, data, &[5, 70_000]);
            let fresh = finish(&mut encoder(format, level), data, &[5, 70_000]);
            assert!(wire == fresh, "format {format} level {level}");
            check(format, &wire, data);
        }
    }
}
