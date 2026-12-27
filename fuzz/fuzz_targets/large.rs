#![no_main]
//! Finish a stream of 2 to 5 MB in the first call, which the encoder compresses in chunks of 2 MiB.
//! The output room of the calls, and what the encoder did before a reset, must not change the bytes.
//! Every input makes a long stream. Short ones are extended with bytes derived from them, because a
//! short run without a corpus only tries inputs of a few bytes.
use ferroflate::{gzip::Decoder, inflate::Inflater, Encoder, Flush, Progress};
use ferroflate_fuzz::expand;
use flate2::{Decompress, FlushDecompress, Status};
use libfuzzer_sys::fuzz_target;

/// Most input a first `Finish` accepts before its output is delivered.
const CHUNK: usize = 2 * 1024 * 1024;
/// Calls per stream that may have less than 4 KiB of room, so that no input takes long.
const SMALL_CALLS: usize = 10_000;

/// The input, extended to at least 38 bytes: six settings, eight buffer sizes and a program.
fn extend(input: &[u8]) -> Vec<u8> {
    let mut bytes = input.to_vec();
    let mut state = input.iter().fold(input.len() as u32 + 1, |state, &byte| {
        (state ^ u32::from(byte)).wrapping_mul(0x0100_0193)
    }) | 1;
    while bytes.len() < 38 {
        state ^= state << 13;
        state ^= state >> 17;
        state ^= state << 5;
        bytes.push((state >> 24) as u8);
    }
    bytes
}

/// `len` bytes from a short program. One part of it makes data that repeats up to `len`, and the
/// other the bytes around each chunk boundary.
fn fill(program: &[u8], split: u8, lead: u8, len: usize) -> Vec<u8> {
    let (body, edge) = program.split_at(program.len() * usize::from(split) / 256);
    let mut data = expand(body, 1 << 19);
    if data.is_empty() {
        data.push(lead);
    }
    while data.len() < len {
        data.extend_from_within(..data.len().min(len - data.len()));
    }
    data.truncate(len);
    let edge = expand(edge, 1 << 17);
    for boundary in (CHUNK..=len).step_by(CHUNK) {
        let start = boundary - edge.len() * usize::from(lead) / 255;
        let end = len.min(start + edge.len());
        data[start..end].copy_from_slice(&edge[..end - start]);
    }
    data
}

/// Buffer sizes for successive calls, from none to 64 KiB.
struct Rooms<'a> {
    bytes: &'a [u8],
    calls: usize,
}

impl Rooms<'_> {
    fn next(&mut self) -> usize {
        let byte = self.bytes[self.calls % self.bytes.len()];
        self.calls += 1;
        let room = match byte & 3 {
            0 => usize::from(byte >> 2),
            1 => 1,
            2 => usize::from(byte) * 13,
            _ => (usize::from(byte) + 1) * 256,
        };
        match self.calls > SMALL_CALLS {
            true => room.max(4096),
            false => room,
        }
    }
}

fn encoder(format: usize, level: u8) -> Encoder {
    match format {
        2 => Encoder::gzip(level),
        _ => Encoder::new(format == 1, level),
    }
}

/// Finish `data`, asking `room` for the size of each buffer, given the length of the output so far.
/// Also return that length for each call that accepted input.
fn encode(
    encoder: &mut Encoder,
    data: &[u8],
    buffer: &mut [u8],
    mut room: impl FnMut(usize) -> usize,
) -> (Vec<u8>, Vec<usize>) {
    let (mut wire, mut accepted, mut at) = (Vec::new(), Vec::new(), 0);
    loop {
        let room = room(wire.len());
        let waiting = encoder.has_pending_output();
        let p = encoder.compress(&data[at..], &mut buffer[..room], Flush::Finish);
        if room == 0 {
            assert_eq!(p, Progress::default());
            assert_eq!(encoder.has_pending_output(), waiting);
            continue;
        }
        // Without output to deliver, the next chunk must be accepted.
        assert!(waiting || p.consumed > 0);
        // Only the end leaves room unused.
        assert!(p.written == room || p.done);
        if p.consumed > 0 {
            accepted.push(wire.len());
        }
        at += p.consumed;
        assert!(at.is_multiple_of(CHUNK) || at == data.len());
        wire.extend_from_slice(&buffer[..p.written]);
        assert_eq!(p.done, at == data.len() && !encoder.has_pending_output());
        if p.done {
            for room in [0, 100] {
                let again = encoder.compress(&[], &mut buffer[..room], Flush::Finish);
                let expected = Progress {
                    done: true,
                    ..Progress::default()
                };
                assert_eq!(again, expected);
            }
            return (wire, accepted);
        }
    }
}

/// Decode with buffers of varying sizes. `step` returns whether the stream ended, and the total
/// input and output.
fn read(
    mut step: impl FnMut(&[u8], &mut [u8]) -> (bool, u64, u64),
    wire: &[u8],
    data: &[u8],
    rooms: &mut Rooms,
    buffer: &mut [u8],
) {
    let (mut i, mut j) = (0, 0);
    loop {
        let (take, room) = (rooms.next(), rooms.next());
        let end = wire.len().min(i + take);
        let (done, consumed, written) = step(&wire[i..end], &mut buffer[..room]);
        let (consumed, written) = (consumed as usize, written as usize);
        assert!(consumed <= end && written <= data.len() && written - j <= room);
        assert!(buffer[..written - j] == data[j..written]);
        assert!(done || take == 0 || room == 0 || consumed > i || written > j);
        (i, j) = (consumed, written);
        if done {
            assert_eq!((i, j), (wire.len(), data.len()));
            return;
        }
    }
}

fuzz_target!(|input: &[u8]| {
    let input = extend(input);
    let [mode, size, split, lead, width, before, rest @ ..] = &input[..] else {
        unreachable!();
    };
    let (rooms, program) = rest.split_at(8);
    let rooms = || Rooms {
        bytes: rooms,
        calls: 0,
    };
    let (level, format) = (mode % 11, usize::from(mode >> 4) % 3);
    // Around one or two chunks. The slow levels get at most one and a part.
    let chunks = if level > 6 {
        1
    } else {
        1 + usize::from(size & 1)
    };
    let len = match size >> 1 & 3 {
        0 => chunks * CHUNK - 1,
        1 => chunks * CHUNK,
        2 => chunks * CHUNK + 1,
        _ => chunks * CHUNK + 2 + usize::from(size >> 3) * 16_411,
    };
    let data = fill(program, *split, *lead, len);

    // Buffers of one size, much shorter than a chunk's output unless it compresses very well.
    let width_one = 64 + usize::from(width & 63) * 64;
    let mut buffer = vec![0; len + len / 1000 + 5000];
    let mut first = encoder(format, level);
    let (wire, accepted) = encode(&mut first, &data, &mut buffer, |_| width_one);

    // An encoder that was reset with output waiting, or after the end if the room was enough. The
    // most room is just enough for a chunk of noise, so that the next chunk is accepted too.
    let old_level = before % 11;
    let mut second = encoder(format, old_level);
    let room = 1 + usize::from(before >> 4) * 140_000;
    let p = second.compress(&data[len / 3..], &mut buffer[..room], Flush::Finish);
    assert!(p.done || p.written == room);
    second.reset();
    if old_level != level {
        second.set_level(level);
    }
    let mut varied = rooms();
    let mut calls = 0;
    let (other, _) = encode(&mut second, &data, &mut buffer, |at| {
        calls += 1;
        match width >> 6 {
            // All in one call.
            0 => len + len / 1000 + 5000,
            // One byte at a time where the output of a chunk ends, so that a call ends there too.
            1 => {
                let near = |start: &&usize| (**start..=**start + width_one).contains(&at);
                let next = accepted.iter().find(|&&start| start > at);
                match accepted[1..].iter().find(near) {
                    Some(_) => 1,
                    None => varied.next().min(next.map_or(usize::MAX, |next| next - at)),
                }
            }
            // Past the end of the first chunk's output in one call, then any size.
            2 if calls == 1 => accepted.get(1).map_or(1, |start| start + width_one),
            _ => varied.next(),
        }
    });
    assert!(
        wire == other,
        "the output room or a reset changed the output"
    );
    if len <= CHUNK {
        let one_shot = [ferroflate::deflate, ferroflate::zlib, ferroflate::gzip][format];
        assert!(wire == one_shot(&data, level), "not the one-shot output");
    }

    // Reset after a completed long stream.
    let short = &data[len - 1 - usize::from(*lead) * 257..];
    first.reset();
    let mut varied = rooms();
    let (again, _) = encode(&mut first, short, &mut buffer, |_| varied.next());
    let one_shot = [ferroflate::deflate, ferroflate::zlib, ferroflate::gzip][format];
    assert!(again == one_shot(short, level), "reset kept something");

    // Two unrelated decoders. Both check the trailer, and zlib also tells where the stream ends.
    let mut back = vec![0; len];
    let mut independent = libdeflater::Decompressor::new();
    let n = match format {
        0 => independent.deflate_decompress(&wire, &mut back),
        1 => independent.zlib_decompress(&wire, &mut back),
        _ => independent.gzip_decompress(&wire, &mut back),
    };
    assert!(n == Ok(len) && back == data);
    back.fill(0);
    let mut zlib = match format {
        2 => Decompress::new_gzip(15),
        _ => Decompress::new(format == 1),
    };
    let status = zlib.decompress(&wire, &mut back, FlushDecompress::Finish);
    assert_eq!(status.unwrap(), Status::StreamEnd);
    assert_eq!(
        (zlib.total_in(), zlib.total_out()),
        (wire.len() as u64, len as u64)
    );
    assert!(back == data);

    if format == 2 {
        let mut decoder = Decoder::new();
        let step = |input: &[u8], output: &mut [u8]| {
            let done = decoder.decompress(input, output).unwrap();
            (done, decoder.total_in(), decoder.total_out())
        };
        read(step, &wire, &data, &mut rooms(), &mut buffer);
    } else {
        let mut decoder = Inflater::new(format == 1);
        let step = |input: &[u8], output: &mut [u8]| {
            let done = decoder.decompress(input, output).unwrap();
            (done, decoder.total_in(), decoder.total_out())
        };
        read(step, &wire, &data, &mut rooms(), &mut buffer);
    }
});
