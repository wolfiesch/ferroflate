//! First `Finish` calls with more than the 2 MiB that are encoded at once.
use std::io::Read;

use ferroflate::{Encoder, Flush, Progress};
use flate2::bufread::{DeflateDecoder, GzDecoder, ZlibDecoder};

/// Most input a first `Finish` accepts before its output is delivered.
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
fn a_call_can_end_just_before_at_or_after_a_chunk() {
    let input = letters(2 * CHUNK + 40_000);
    for (format, level) in [(0, 1), (1, 6), (2, 0)] {
        let mut e = encoder(format, level);
        // Find where the output of the first chunk ends: only there is no output waiting.
        let mut near = 0;
        let mut data = &input[..];
        let mut buffer = vec![0; 4096];
        loop {
            let p = e.compress(data, &mut buffer, Flush::Finish);
            data = &data[p.consumed..];
            if data.len() < input.len() - CHUNK {
                break;
            }
            near += p.written;
        }
        e.reset();
        let mut buffer = vec![0; near + 4096];
        let p = e.compress(&input, &mut buffer[..near], Flush::Finish);
        assert_eq!((p.consumed, p.written), (CHUNK, near));
        let mut end = near;
        while e.has_pending_output() {
            let p = e.compress(&input[CHUNK..], &mut buffer[..1], Flush::Finish);
            assert_eq!((p.consumed, p.written, p.done), (0, 1, false));
            end += 1;
        }

        e.reset();
        let wire = finish(&mut e, &input, &[2 * input.len()]);
        check(format, &wire, &input);
        for (first, accepted) in [(end - 1, CHUNK), (end, CHUNK), (end + 1, 2 * CHUNK)] {
            e.reset();
            let p = e.compress(&input, &mut buffer[..first], Flush::Finish);
            assert_eq!((p.consumed, p.written, p.done), (accepted, first, false));
            assert_eq!(e.has_pending_output(), first != end);
            e.reset();
            let rooms = [first, 0, 1, 0, 7, 65_536, 3, 0, 4096];
            assert!(
                finish(&mut e, &input, &rooms) == wire,
                "format {format} level {level} first {first} of {end}"
            );
        }
    }
}

#[test]
fn matches_reach_into_the_chunk_before() {
    let mut input = noise(CHUNK);
    input.extend_from_within(CHUNK - 32_768 + 3..CHUNK - 2_000);
    for level in 1..=10 {
        let mut e = Encoder::new(true, level);
        // The second chunk starts in the same call as the first, or in a later one.
        let wire = finish(&mut e, &input, &[2 * input.len()]);
        // Noise only grows, by less than 1 in 1000.
        assert!(wire.len() < CHUNK + CHUNK / 1000 + 1000, "level {level}");
        e.reset();
        assert!(finish(&mut e, &input, &[4096]) == wire, "level {level}");
        check(1, &wire, &input);
    }
}

#[test]
fn level_changes_apply_to_the_next_chunk() {
    let input = letters(CHUNK + 500_000);
    for (old, new) in [(0, 9), (6, 0)] {
        let encode = |new: u8, room: usize| {
            let mut e = Encoder::gzip(old);
            let mut buffer = vec![0; room];
            let p = e.compress(&input, &mut buffer, Flush::Finish);
            assert_eq!((p.consumed, p.written), (CHUNK, room));
            // The first chunk is encoded already, and its output is waiting.
            assert!(e.has_pending_output());
            e.set_level(new);
            buffer.extend(finish(&mut e, &input[CHUNK..], &[room]));
            buffer
        };
        let wire = encode(new, 1);
        assert!(wire == encode(new, 4093), "levels {old} and {new}");
        check(2, &wire, &input);
        let unchanged = encode(old, 4093);
        let same = wire.iter().zip(&unchanged).take_while(|(a, b)| a == b);
        // The letters take at least 3 bits each at any level.
        assert!(same.count() > CHUNK * 3 / 8, "levels {old} and {new}");
        assert_eq!(wire.len() < unchanged.len(), new > old);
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
