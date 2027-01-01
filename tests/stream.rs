//! Streaming encoder interoperability and progress under backpressure.
use std::io::Read;

use ferroflate::{deflate, gzip, zlib, Encoder, Flush, Progress};
use flate2::{read::GzDecoder, Decompress, FlushDecompress, Status};

/// Ordinary streaming calls encode up to this much input at once.
const CAP: usize = 2 * 1024 * 1024;

fn push(e: &mut Encoder, mut data: &[u8], mode: Flush, width: usize, wire: &mut Vec<u8>) {
    let mut buf = vec![0; width];
    loop {
        let p = e.compress(data, &mut buf, mode);
        data = &data[p.consumed..];
        wire.extend_from_slice(&buf[..p.written]);
        assert_eq!(
            p.done,
            mode == Flush::Finish && data.is_empty() && !e.has_pending_output()
        );
        if data.is_empty() && !e.has_pending_output() {
            break;
        }
        assert!(p.consumed + p.written > 0);
    }
    assert_eq!(
        e.compress(&[], &mut buf, mode),
        Progress {
            done: mode == Flush::Finish,
            ..Progress::default()
        }
    );
}

/// yawc 0.6.1 relies on this to send an empty WebSocket message after another one.
#[test]
fn an_empty_none_call_lets_a_flush_repeat_its_marker() {
    for level in 0..=10 {
        for mode in [Flush::Partial, Flush::Sync, Flush::Full] {
            let mut e = Encoder::new(false, level);
            let mut wire = Vec::new();
            // Leave output pending, then drain it with calls that each fill their buffer.
            let mut byte = [0];
            let p = e.compress(b"x", &mut byte, mode);
            assert_eq!((p.consumed, p.written), (1, 1));
            wire.push(byte[0]);
            while e.has_pending_output() {
                assert_eq!(e.compress(&[], &mut byte, Flush::None).written, 1);
                wire.push(byte[0]);
            }
            for _ in 0..2 {
                let before = wire.len();
                push(&mut e, &[], mode, 64, &mut wire);
                if mode == Flush::Partial {
                    assert!(wire.len() > before, "level {level}");
                } else {
                    assert_eq!(
                        wire[before..],
                        [0, 0, 0, 255, 255],
                        "level {level} {mode:?}"
                    );
                }
                push(&mut e, &[], Flush::None, 64, &mut wire);
            }
            push(&mut e, b"y", Flush::Finish, 64, &mut wire);
            // A finished stream stays finished.
            assert!(e.compress(&[], &mut [0; 8], Flush::None).done);
            let mut text = Vec::new();
            flate2::read::DeflateDecoder::new(&wire[..])
                .read_to_end(&mut text)
                .unwrap();
            assert_eq!(text, b"xy", "level {level} {mode:?}");
        }
    }
}

/// Runs, text-like repeats and noise, so key settings change between chunks.
fn mixed(len: usize) -> Vec<u8> {
    let mut state = 7u32;
    (0..len)
        .map(|i| {
            state = state.wrapping_mul(1664525).wrapping_add(1013904223);
            match i >> 18 & 3 {
                0 => 7,
                1 => (i % 977 / 7) as u8,
                2 => (state >> 24) as u8,
                _ => b"etaoin shrdlu"[(state >> 24) as usize % 13],
            }
        })
        .collect()
}

/// Encodes with a first `Finish` and one byte of output room per call, so every call shows
/// how much input was accepted and how much output was still waiting.
fn finish_by_byte(e: &mut Encoder, data: &[u8]) -> Vec<u8> {
    let mut byte = [0];
    let mut p = e.compress(data, &mut byte, Flush::Finish);
    assert_eq!((p.consumed, p.written), (data.len(), 1));
    let mut wire = vec![byte[0]];
    while !p.done {
        assert!(e.has_pending_output());
        p = e.compress(&[], &mut byte, Flush::Finish);
        assert_eq!((p.consumed, p.written), (0, 1));
        wire.push(byte[0]);
    }
    wire
}

#[cfg(feature = "std")]
#[test]
fn nested_encoders_and_abandoned_streams_do_not_share_history() {
    Encoder::set_cache_enabled(false);
    Encoder::set_cache_enabled(true);
    let data = b"a long prefix for only the outer stream".repeat(2200);
    let mut outer = Encoder::new(true, 6);
    let mut wire = Vec::new();
    push(&mut outer, &data, Flush::Sync, 7, &mut wire);
    for level in [9, 1, 6, 10, 0, 3] {
        let mut abandoned = Encoder::new(false, level);
        let progress = abandoned.compress(&data, &mut [0; 1], Flush::Finish);
        assert!(!progress.done);
        drop(abandoned);
        let mut inner = Encoder::new(false, level);
        let bytes = &data[..8193 + usize::from(level)];
        let mut raw = Vec::new();
        push(&mut inner, bytes, Flush::Finish, 3, &mut raw);
        assert_eq!(raw, deflate(bytes, level));
        drop(inner);
    }
    Encoder::set_cache_enabled(false);
    Encoder::set_cache_enabled(true);
    push(&mut outer, &data, Flush::Finish, 11, &mut wire);
    let back = miniz_oxide::inflate::decompress_to_vec_zlib(&wire).unwrap();
    assert_eq!(back, data.repeat(2));
}

#[test]
fn first_finish_matches_one_shot_even_with_one_byte_output() {
    let input = b"abcabcdabcdef012345".repeat(16000);
    for wrap in [false, true] {
        let mut e = Encoder::new(wrap, 0);
        for level in 0..=10 {
            e.reset();
            e.set_level(level);
            for bytes in [&input[..], &[], b"a", b"abc", b"abcd"] {
                e.reset();
                assert_eq!(
                    e.compress(bytes, &mut [], Flush::Finish),
                    Progress::default()
                );
                let mut wire = Vec::new();
                push(&mut e, bytes, Flush::Finish, 1, &mut wire);
                let expected = if wrap {
                    zlib(bytes, level)
                } else {
                    deflate(bytes, level)
                };
                assert!(
                    wire == expected,
                    "wrap={wrap} level={level} n={}",
                    bytes.len()
                );
            }
        }
    }
}

#[test]
fn decoder_can_read_each_flush_and_restart_after_full() {
    for wrap in [false, true] {
        for level in 0..=10 {
            let mut encoder = Encoder::new(wrap, level);
            let mut decoder = Decompress::new(wrap);
            let mut wire = Vec::new();
            let mut expected = Vec::new();
            let mut decoded = Vec::with_capacity(1 << 20);
            let mut restart = (0, 0);
            for (bytes, mode) in [
                (vec![], Flush::Sync),
                (b"abc".to_vec(), Flush::Partial),
                (b"test".repeat(90), Flush::Partial),
                (b"repeated!".repeat(5000), Flush::Sync),
                (vec![1; 70001], Flush::Full),
                (b"repeated!".repeat(1000), Flush::Finish),
            ] {
                expected.extend_from_slice(&bytes);
                push(&mut encoder, &bytes, mode, 1, &mut wire);
                let status = decoder
                    .decompress_vec(
                        &wire[decoder.total_in() as usize..],
                        &mut decoded,
                        FlushDecompress::None,
                    )
                    .unwrap();
                assert_eq!(status == Status::StreamEnd, mode == Flush::Finish);
                assert!(decoded == expected, "{mode:?}, level {level}, wrap {wrap}");
                if matches!(mode, Flush::Sync | Flush::Full) {
                    assert!(wire.ends_with(&[0, 0, 255, 255]));
                }
                if mode == Flush::Full {
                    restart = (wire.len(), expected.len());
                }
            }
            let suffix = miniz_oxide::inflate::decompress_to_vec(&wire[restart.0..]).unwrap();
            assert_eq!(suffix, expected[restart.1..]);
        }
    }
}

#[test]
fn partial_and_sync_reuse_history_but_full_forgets() {
    let bytes: Vec<_> = (0..=255).collect();
    for level in 1..=10 {
        for mode in [Flush::Partial, Flush::Sync, Flush::Full] {
            let mut encoder = Encoder::new(false, level);
            let mut wire = Vec::new();
            push(&mut encoder, &bytes, mode, 11, &mut wire);
            push(&mut encoder, &bytes, Flush::Finish, 1, &mut wire);
            assert_eq!(
                miniz_oxide::inflate::decompress_to_vec(&wire).unwrap(),
                bytes.repeat(2)
            );
            if mode == Flush::Full {
                assert_eq!(wire.len(), 527);
            } else {
                assert!(wire.len() < 300);
            }
            if mode == Flush::Partial {
                assert_eq!((wire[261], wire[262] & 7), (2, 4));
            }
        }
    }
}

#[test]
fn small_block_ignores_a_longer_match_just_outside_the_window() {
    // The leading '?' moves position zero one byte beyond the 32 KiB window.
    // Its seven-byte match must not displace the nearby six-byte match.
    let tail = b"?abcdefgY!";
    let encode = |first| {
        let mut history = vec![b'.'; 32_768];
        history[..8].copy_from_slice(b"abcdefgZ");
        history[0] = first;
        history[32_760..].copy_from_slice(b"abcdefz!");
        let mut encoder = Encoder::new(false, 9);
        let mut wire = Vec::new();
        push(&mut encoder, &history, Flush::Sync, 29, &mut wire);
        let start = wire.len();
        push(&mut encoder, tail, Flush::Finish, 1, &mut wire);
        history.extend_from_slice(tail);
        assert_eq!(
            miniz_oxide::inflate::decompress_to_vec(&wire).unwrap(),
            history
        );
        wire.split_off(start)
    };
    assert_eq!(encode(b'a'), encode(b'x'));
}

#[test]
fn matches_across_unaligned_and_automatic_boundaries() {
    let mut state = 1234567u32;
    // One automatic chunk, so the tail must match across its boundary.
    const CHUNK: usize = 512 * 1024;
    let random: Vec<_> = (0..CHUNK)
        .map(|_| {
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            state as u8
        })
        .collect();
    for level in 1..=10 {
        for n in [4095, 4096, 4097, 32767, 32768, 32769, CHUNK] {
            let mut encoder = Encoder::new(true, level);
            let mut wire = Vec::new();
            let mode = if n == CHUNK { Flush::None } else { Flush::Sync };
            push(&mut encoder, &random[..n], mode, 29, &mut wire);
            let before = wire.len();
            let offset = n.saturating_sub(32768);
            let mut tail = vec![37, 12, 9];
            tail.extend_from_slice(&random[offset + 3..offset + 3003]);
            push(&mut encoder, &tail, Flush::Finish, 7, &mut wire);
            let back = miniz_oxide::inflate::decompress_to_vec_zlib(&wire).unwrap();
            assert!(back[..n] == random[..n] && back[n..] == tail);
            assert!(wire.len() - before < 1000, "level {level}, n {n}");
        }
    }
}

#[cfg(feature = "std")]
#[test]
fn cached_tables_forget_the_previous_stream_after_a_tiny_flush() {
    let data = mixed((3 << 18) + 16_384);
    let (before, body) = data.split_at(3 << 18);
    for level in 1..=3 {
        let encode = || {
            let mut encoder = Encoder::new(false, level);
            let mut wire = Vec::new();
            push(&mut encoder, b"x", Flush::Sync, 13, &mut wire);
            push(&mut encoder, body, Flush::Finish, 4096, &mut wire);
            wire
        };
        Encoder::set_cache_enabled(false);
        let expected = encode();
        Encoder::set_cache_enabled(true);
        // Adapt the hash key on noise, then change wrappers and start the
        // new stream with a block too short to select a key of its own.
        let mut prior = Encoder::gzip(level);
        push(
            &mut prior,
            &before[2 << 18..],
            Flush::Finish,
            4096,
            &mut Vec::new(),
        );
        drop(prior);
        assert!(encode() == expected, "level {level}");
    }
}

#[test]
fn long_slices_continue_earlier_input_and_each_other() {
    let input = mixed(5_600_000);
    for level in 0..=10 {
        // The output buffer holds everything, or fills up between chunks.
        for width in [6_000_000, 40_000] {
            let mut encoder = Encoder::new(true, level);
            let mut wire = Vec::new();
            let mut at = 0;
            for (n, mode) in [
                (100, Flush::None),
                (3_000_000, Flush::None),
                (600_000, Flush::Sync),
                (10, Flush::Partial),
                (524_288, Flush::None),
                (900_000, Flush::Full),
                (33_000, Flush::None),
                (input.len() - 5_057_398, Flush::Finish),
            ] {
                push(&mut encoder, &input[at..at + n], mode, width, &mut wire);
                at += n;
            }
            assert_eq!(at, input.len());
            let back = miniz_oxide::inflate::decompress_to_vec_zlib(&wire).unwrap();
            assert!(back == input, "level {level}, width {width}");
        }
    }
}

#[test]
fn long_first_finish_accepts_every_byte_before_draining() {
    let input = mixed(2 * CAP + 300_000);
    let mut encoders = [
        Encoder::new(false, 0),
        Encoder::new(true, 0),
        Encoder::gzip(0),
    ];
    let mut check = |wrap: usize, level: u8, n: usize| {
        let name = format!("wrap={wrap} level={level} n={n}");
        let input = &input[..n];
        let encoder = &mut encoders[wrap];
        encoder.set_level(level);
        encoder.reset();
        let wire = finish_by_byte(encoder, input);
        for width in [40_000, 2 * n] {
            encoder.reset();
            let mut other = Vec::new();
            push(encoder, input, Flush::Finish, width, &mut other);
            assert!(wire == other, "{name} width={width}");
        }
        let one_shot = [deflate, zlib, gzip][wrap](input, level);
        assert!(wire == one_shot, "{name} differs from one-shot");
        let mut back = Vec::new();
        if wrap == 2 {
            GzDecoder::new(&wire[..]).read_to_end(&mut back).unwrap();
        } else {
            back.reserve(n + 1);
            let mut decoder = Decompress::new(wrap == 1);
            let status = decoder.decompress_vec(&wire, &mut back, FlushDecompress::Finish);
            assert_eq!(status.unwrap(), Status::StreamEnd, "{name}");
            assert_eq!(decoder.total_in(), wire.len() as u64, "{name}");
        }
        assert!(back == input, "{name} decoded wrongly");
    };
    for wrap in 0..3 {
        for n in [CAP - 1, CAP, CAP + 1, 2 * CAP, 2 * CAP + 1] {
            check(wrap, 1, n);
        }
    }
    for (i, level) in [0, 2, 3, 6, 8, 9, 10].into_iter().enumerate() {
        check(i % 3, level, input.len());
    }
}

#[test]
fn reset_forgets_match_settings_even_after_a_short_first_flush() {
    let data = mixed((3 << 18) + 16_384);
    let (before, body) = data.split_at(3 << 18);
    let noise = &before[2 << 18..];
    let encode = |e: &mut Encoder| {
        let mut wire = Vec::new();
        push(e, b"x", Flush::Sync, 13, &mut wire);
        push(e, body, Flush::Finish, 4096, &mut wire);
        wire
    };
    for level in 1..=3 {
        let mut encoder = Encoder::new(false, level);
        push(&mut encoder, noise, Flush::Finish, 4096, &mut Vec::new());
        encoder.reset();
        assert!(
            encode(&mut encoder) == encode(&mut Encoder::new(false, level)),
            "level {level}"
        );
    }
}

#[test]
fn reset_during_a_long_first_finish_forgets_it() {
    let input = mixed(CAP + 1_200_000);
    for level in [0, 1, 3, 6, 9] {
        let mut encoder = Encoder::new(true, level);
        let p = encoder.compress(&input, &mut [0; 4093], Flush::Finish);
        assert_eq!(p.consumed, input.len());
        assert!(encoder.has_pending_output());
        encoder.reset();
        // Later input of an ordinary stream is still buffered in chunks of 512 KiB.
        let mut fresh = Encoder::new(true, level);
        let (mut wire, mut expected) = (Vec::new(), Vec::new());
        for (bytes, mode) in [
            (&input[..100], Flush::None),
            (&input[100..1_200_000], Flush::Finish),
        ] {
            push(&mut encoder, bytes, mode, 4093, &mut wire);
            push(&mut fresh, bytes, mode, 4093, &mut expected);
        }
        assert!(wire == expected, "level {level}");
        encoder.reset();
        wire.clear();
        push(&mut encoder, &input[..5000], Flush::Finish, 7, &mut wire);
        assert!(wire == zlib(&input[..5000], level), "level {level}");
    }
}

#[test]
fn level_change_with_pending_output_applies_to_later_input() {
    let first = mixed(512 * 1024);
    let tail = vec![b'x'; 128 * 1024];
    let encode = |change: bool| {
        let mut encoder = Encoder::new(true, 0);
        let mut wire = vec![0; 1];
        let p = encoder.compress(&first, &mut wire, Flush::None);
        assert_eq!((p.consumed, p.written), (first.len(), 1));
        assert!(encoder.has_pending_output());
        if change {
            encoder.set_level(6);
        }
        push(&mut encoder, &[], Flush::None, 4096, &mut wire);
        let boundary = wire.len();
        push(&mut encoder, &tail, Flush::Finish, 4096, &mut wire);
        let back = miniz_oxide::inflate::decompress_to_vec_zlib(&wire).unwrap();
        assert!(back[..first.len()] == first && back[first.len()..] == tail);
        (wire, boundary)
    };
    let (stored, before) = encode(false);
    let (changed, after) = encode(true);
    assert_eq!(before, after);
    assert!(stored[..before] == changed[..after]);
    assert!(stored.len() - before >= tail.len());
    assert!(changed.len() - after < tail.len() / 10);
}

#[test]
fn chunked_stream_level_change_and_reset_with_pending_output() {
    let input: Vec<_> = (0..820000u32)
        .map(|i| (i.wrapping_mul(312357953) >> 19) as u8)
        .collect();
    for wrap in [false, true] {
        for level in 0..=10 {
            let mut e = Encoder::new(wrap, level);
            let p = e.compress(&input[..5000], &mut [0; 1], Flush::Finish);
            assert!(!p.done && e.has_pending_output());
            e.reset();
            let mut wire = Vec::new();
            push(&mut e, &input[..7], Flush::None, 3, &mut wire);
            push(&mut e, &input[7..550000], Flush::None, 19, &mut wire);
            assert!(wire.len() > 2);
            e.set_level(0);
            push(&mut e, &input[550000..], Flush::Finish, 41, &mut wire);
            let mut back = vec![0; input.len() + 1];
            let mut d = Decompress::new(wrap);
            assert_eq!(
                d.decompress(&wire, &mut back, FlushDecompress::Finish)
                    .unwrap(),
                Status::StreamEnd
            );
            assert_eq!(d.total_in(), wire.len() as u64);
            assert!(input == back[..d.total_out() as usize]);
        }
    }
}
