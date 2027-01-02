#![cfg(feature = "miniz-compat")]

use ferroflate::{Flush, MinizEncoder, Progress};
use miniz_reference::deflate::{compress_to_vec, compress_to_vec_zlib};

fn compare(actual: &[u8], expected: &[u8], n: usize, alphabet: u8) {
    if actual != expected {
        let at = actual
            .iter()
            .zip(expected)
            .take_while(|(a, b)| a == b)
            .count();
        panic!(
            "input {n}, alphabet mask {alphabet}: byte {at}, lengths {} vs {}; {:02x?} vs {:02x?}",
            actual.len(),
            expected.len(),
            &actual[at..actual.len().min(at + 12)],
            &expected[at..expected.len().min(at + 12)]
        );
    }
}

fn random(seed: &mut u32) -> u32 {
    *seed ^= *seed << 13;
    *seed ^= *seed >> 17;
    *seed ^= *seed << 5;
    *seed
}

#[test]
fn historical_block_and_window_boundaries() {
    let mut encoder = MinizEncoder::new(false);
    let mut out = Vec::new();
    let mut seed = 0x84f3_17c5;
    // Stored fallback starts at 33, dynamic trees at 48. Include the 31 KiB
    // block test, the ring boundary and the 16-bit link wrap.
    for n in [
        0, 1, 2, 3, 4, 31, 32, 33, 35, 47, 48, 49, 127, 128, 257, 258, 259, 1024, 8192, 31744,
        31745, 31746, 32510, 32767, 32768, 32769, 65535, 65536, 65537, 150000,
    ] {
        for mask in [0, 7, 127, 255] {
            let input: Vec<_> = (0..n).map(|_| random(&mut seed) as u8 & mask).collect();
            out.clear();
            out.push(42);
            encoder.reset();
            push(&mut encoder, &input, Flush::Finish, 1024, &mut out);
            assert_eq!(out[0], 42);
            compare(&out[1..], &compress_to_vec(&input, 9), n, mask);
        }
    }
}

fn push(
    encoder: &mut MinizEncoder,
    mut input: &[u8],
    flush: Flush,
    room: usize,
    out: &mut Vec<u8>,
) {
    let mut buf = [0; 1024];
    loop {
        let p = encoder.compress(input, &mut buf[..room], flush);
        input = &input[p.consumed..];
        out.extend_from_slice(&buf[..p.written]);
        if p.done || (flush != Flush::Finish && input.is_empty() && p.written < room) {
            assert!(input.is_empty() && !encoder.has_pending_output());
            break;
        }
        assert_ne!(p, Progress::default());
    }
}

#[test]
fn streaming_matches_whole_despite_chunking_and_reset() {
    let mut seed = 0x4b34_7961;
    let mut encoder = MinizEncoder::new(true);
    let mut actual = Vec::new();
    for case in 0..64 {
        let n = random(&mut seed) as usize % 100000;
        let mask = random(&mut seed) as u8;
        let mut input = Vec::with_capacity(n);
        for i in 0..n {
            let x = random(&mut seed);
            input.push(if i >= 521 && i % 977 < 300 {
                input[i - 521]
            } else {
                x as u8 & mask
            });
        }
        let expected = compress_to_vec_zlib(&input, 9);
        encoder.reset();
        assert_eq!(
            encoder.compress(&input, &mut [], Flush::Finish),
            Progress::default()
        );
        actual.clear();
        let room = [1, 2, 13, 1024][case % 4];
        if case % 3 == 0 {
            push(&mut encoder, &input, Flush::Finish, room, &mut actual);
        } else {
            let chunk = [1, 257, 258, 999, 32768][case % 5];
            for part in input.chunks(chunk) {
                push(&mut encoder, part, Flush::None, room, &mut actual);
            }
            push(&mut encoder, &[], Flush::Finish, room, &mut actual);
        }
        compare(&actual, &expected, n, mask);
    }
}

#[test]
fn flush_history_and_pending_reset() {
    use miniz_reference::deflate::{core::CompressorOxide, stream::deflate};
    use miniz_reference::{DataFormat, MZFlush};

    let mut encoder = MinizEncoder::new(false);
    let mut reference = Box::<CompressorOxide>::default();
    reference.set_format_and_level(DataFormat::Raw, 9);
    let input = b"abcdabcd abcdefghijklmnopqrstuvwxyz".repeat(1025);
    let mut byte = [0];
    assert!(!encoder.compress(&input, &mut byte, Flush::Finish).done);
    encoder.reset();
    let mut actual = Vec::new();
    let mut expected = vec![0; input.len()];
    let mut used = 0;
    for (flush, mode) in [
        (Flush::Sync, MZFlush::Sync),
        (Flush::Partial, MZFlush::Partial),
        (Flush::Full, MZFlush::Full),
        (Flush::Finish, MZFlush::Finish),
    ] {
        let p = deflate(&mut reference, &input, &mut expected[used..], mode);
        p.status.unwrap();
        assert_eq!(p.bytes_consumed, input.len());
        used += p.bytes_written;
        push(&mut encoder, &input, flush, 1, &mut actual);
        compare(&actual, &expected[..used], input.len(), 0);
    }
}
