//! Checks of one codec against zlib, in both directions.

use crate::{zlib, Codec, Compressor, Decompressor, Flush, Receiver, Sender, TAIL};

/// Make each check a test of the given [`Codec`].
#[macro_export]
macro_rules! tests {
    ($codec:ty: $($check:ident)*) => {
        $(
            #[test]
            fn $check() {
                $crate::checks::$check::<$codec>();
            }
        )*
    };
    ($codec:ty) => {
        $crate::tests! { $codec:
            context_takeover
            no_context_takeover
            missing_history_is_an_error
            fragments_and_tiny_buffers
            flushed_frames
            empty_messages
            repeated_sync_writes_nothing
            tail_must_be_restored
            rfc_examples
            final_block_forgets_the_window
            reads_every_zlib_window
            reaches_the_whole_window_across_messages
            native_window_is_too_large_for_a_smaller_one
            full_flushes_fit_every_window
        }
    };
}

fn deflate(level: u8, bits: u8) -> zlib::Deflate {
    zlib::Deflate::new(level, bits).unwrap()
}

fn inflate(bits: u8) -> zlib::Inflate {
    zlib::Inflate::new(bits).unwrap()
}

/// Bytes without repeats, so that only a copy of them compresses.
fn noise(seed: u64, len: usize) -> Vec<u8> {
    let mut state = seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1;
    (0..len)
        .map(|_| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            (state >> 32) as u8
        })
        .collect()
}

fn records(count: usize) -> Vec<u8> {
    (0..count)
        .map(|i| {
            format!(
                "{{\"id\":{i},\"user\":\"user{}\",\"price\":{}}}\n",
                i * 7 % 13,
                i * i
            )
        })
        .collect::<String>()
        .into_bytes()
}

/// Short messages, with empty ones at the start, after data, and in a row.
fn short_messages() -> Vec<Vec<u8>> {
    vec![
        Vec::new(),
        b"Hello".to_vec(),
        Vec::new(),
        Vec::new(),
        records(12),
        noise(1, 300),
        b"x".to_vec(),
        noise(1, 300),
        vec![b'a'; 700],
        records(12),
        Vec::new(),
    ]
}

/// Also messages longer than the window.
fn messages() -> Vec<Vec<u8>> {
    let mut all = short_messages();
    all.extend([records(3000), noise(2, 40_000), Vec::new(), records(3000)]);
    all
}

/// How data is cut up: the parts given to the compressor, the pieces of payload given to the
/// decompressor, and the output buffers of both.
#[derive(Clone, Copy, Debug)]
struct Cuts {
    part: usize,
    step: usize,
    width: usize,
}

const WHOLE: Cuts = Cuts {
    part: usize::MAX,
    step: usize::MAX,
    width: 65_536,
};

/// Send every message over a connection, and return the payload lengths.
fn exchange<C: Compressor, D: Decompressor>(
    mut sender: Sender<C>,
    mut receiver: Receiver<D>,
    messages: &[Vec<u8>],
    cuts: Cuts,
) -> Vec<usize> {
    let mut lengths = Vec::new();
    for (i, message) in messages.iter().enumerate() {
        let parts: Vec<&[u8]> = message.chunks(cuts.part).collect();
        let payload = sender.message(&parts, cuts.width);
        let back = receiver.message(&[&payload], cuts.step, cuts.width);
        assert!(back.as_ref() == Ok(message), "message {i}, {cuts:?}");
        lengths.push(payload.len());
    }
    lengths
}

pub fn context_takeover<T: Codec>() {
    for level in 0..=10 {
        for cuts in [
            WHOLE,
            Cuts {
                part: 1000,
                step: 1400,
                width: 512,
            },
        ] {
            exchange(
                Sender::new(T::compressor(level), true),
                Receiver::new(inflate(15), true),
                &messages(),
                cuts,
            );
            exchange(
                Sender::new(deflate(level, 15), true),
                Receiver::new(T::decompressor(), true),
                &messages(),
                cuts,
            );
        }
    }
}

/// The receiver may keep its window all the same.
pub fn no_context_takeover<T: Codec>() {
    let mut messages = messages();
    messages.extend(vec![noise(3, 2000); 3]);
    for level in 0..=10 {
        for keep in [false, true] {
            let ours = exchange(
                Sender::new(T::compressor(level), false),
                Receiver::new(inflate(15), keep),
                &messages,
                WHOLE,
            );
            let theirs = exchange(
                Sender::new(deflate(level, 15), false),
                Receiver::new(T::decompressor(), keep),
                &messages,
                WHOLE,
            );
            for lengths in [ours, theirs] {
                // Nothing carries over, so each copy costs the same.
                let copies = &lengths[lengths.len() - 3..];
                assert!(copies.iter().all(|&len| len == copies[0] && len >= 2000));
            }
        }
    }
}

/// A takeover sender does use old messages, so a receiver that forgets them has to fail.
pub fn missing_history_is_an_error<T: Codec>() {
    fn check<C: Compressor, D: Decompressor>(compressor: C, new: impl Fn() -> D) {
        let body = noise(4, 2000);
        let mut sender = Sender::new(compressor, true);
        let first = sender.message(&[&body], 4096);
        let second = sender.message(&[&body], 4096);
        assert!(second.len() * 4 < first.len());
        let mut keeps = Receiver::new(new(), true);
        let mut forgets = Receiver::new(new(), false);
        for receiver in [&mut keeps, &mut forgets] {
            assert!(receiver.message(&[&first], 4096, 4096).as_ref() == Ok(&body));
        }
        assert!(keeps.message(&[&second], 4096, 4096).as_ref() == Ok(&body));
        assert!(forgets.message(&[&second], 4096, 4096).is_err());
    }
    for level in 1..=10 {
        check(T::compressor(level), || inflate(15));
        check(deflate(level, 15), T::decompressor);
    }
}

pub fn fragments_and_tiny_buffers<T: Codec>() {
    let messages = short_messages();
    for level in [0, 1, 6, 9] {
        for part in [1, 7, 256] {
            for step in [1, 2, 5, 64] {
                for width in [1, 2, 3, 13, 258] {
                    let cuts = Cuts { part, step, width };
                    exchange(
                        Sender::new(T::compressor(level), true),
                        Receiver::new(inflate(15), true),
                        &messages,
                        cuts,
                    );
                    exchange(
                        Sender::new(deflate(level, 15), true),
                        Receiver::new(T::decompressor(), true),
                        &messages,
                        cuts,
                    );
                }
            }
        }
    }
}

/// Frames that each end with a sync flush, for data of unknown length. Only the last one lacks
/// the tail, and it has no data.
pub fn flushed_frames<T: Codec>() {
    fn check<C: Compressor, D: Decompressor>(compressor: C, decompressor: D, takeover: bool) {
        let mut sender = Sender::new(compressor, takeover);
        let mut receiver = Receiver::new(decompressor, takeover);
        let (text, random) = (records(40), noise(5, 500));
        let messages: [&[&[u8]]; 6] = [
            &[&text, &random, &text],
            &[],
            &[&[]],
            &[&[], &[], b"after"],
            &[b"before", &[], &[]],
            &[&random, &text],
        ];
        for parts in messages {
            let frames = sender.frames(parts, 100);
            assert_eq!(frames.last().unwrap(), &[0]);
            for (part, frame) in parts.iter().zip(&frames) {
                assert!(part.is_empty() || frame.ends_with(&TAIL));
            }
            assert!(receiver.message(&frames, 33, 100) == Ok(parts.concat()));
        }
    }
    for level in [0, 1, 6, 9] {
        for takeover in [true, false] {
            check(T::compressor(level), inflate(15), takeover);
            check(deflate(level, 15), T::decompressor(), takeover);
        }
    }
}

/// Every empty message is the one byte of section 7.2.3.6, wherever it comes.
pub fn empty_messages<T: Codec>() {
    fn check<C: Compressor, D: Decompressor>(compressor: C, decompressor: D, takeover: bool) {
        let mut sender = Sender::new(compressor, takeover);
        let mut receiver = Receiver::new(decompressor, takeover);
        let text = records(5);
        for message in [&[][..], &[], &text, &[], &[], &[], &text, &[]] {
            let payload = sender.message(&[message], 64);
            assert_eq!(payload == [0], message.is_empty());
            assert!(receiver.message(&[&payload], 1, 64).unwrap() == message);
        }
    }
    for level in 0..=10 {
        for takeover in [true, false] {
            check(T::compressor(level), inflate(15), takeover);
            check(deflate(level, 15), T::decompressor(), takeover);
        }
    }
}

/// The reason why [`Sender`] has to add that byte: both codecs leave out a repeated flush.
pub fn repeated_sync_writes_nothing<T: Codec>() {
    fn check<C: Compressor, D: Decompressor>(mut compressor: C, mut decompressor: D) {
        let mut wire = Vec::new();
        // On a new stream there is nothing to repeat.
        compressor.write(&[], Flush::Sync, 64, &mut wire);
        assert_eq!(wire, [0, 0, 0, 0xff, 0xff]);
        for data in [b"first", b"again"] {
            compressor.write(data, Flush::Sync, 64, &mut wire);
            assert!(wire.ends_with(&TAIL));
            let len = wire.len();
            for _ in 0..3 {
                compressor.write(&[], Flush::Sync, 64, &mut wire);
                assert_eq!(wire.len(), len);
            }
        }
        let mut out = Vec::new();
        decompressor.read(&wire, 64, &mut out).unwrap();
        assert_eq!(out, b"firstagain");
    }
    for level in 0..=10 {
        check(T::compressor(level), inflate(15));
        check(deflate(level, 15), T::decompressor());
    }
}

/// Without the tail, or with an empty payload for an empty message, the next message is misread.
pub fn tail_must_be_restored<T: Codec>() {
    fn check<C: Compressor, D: Decompressor>(compressor: C, new: impl Fn() -> D) {
        let mut sender = Sender::new(compressor, true);
        let text = records(20);
        let first = sender.message(&[&text], 4096);
        let second = sender.message(&[b"something else"], 4096);
        assert_ne!(second[0], 0);
        let mut out = Vec::new();

        let mut codec = new();
        codec.read(&first, 4096, &mut out).unwrap();
        assert!(out == text);
        assert!(codec.read(&second, 4096, &mut out).is_err());

        let mut receiver = Receiver::new(new(), true);
        assert!(receiver.message(&[&first], 4096, 4096).as_ref() == Ok(&text));
        assert_eq!(receiver.message(&[&[]], 4096, 4096), Ok(Vec::new()));
        assert!(receiver.message(&[&second], 4096, 4096).is_err());
    }
    for level in [1, 6, 9] {
        check(T::compressor(level), || inflate(15));
        check(deflate(level, 15), T::decompressor);
    }
}

const HELLO: [u8; 7] = [0xf2, 0x48, 0xcd, 0xc9, 0xc9, 0x07, 0x00];
/// "Hello" from the window.
const HELLO_AGAIN: [u8; 5] = [0xf2, 0x00, 0x11, 0x00, 0x00];
/// "Hello" in a final block, then an empty stored block.
const FINAL_HELLO: [u8; 8] = [0xf3, 0x48, 0xcd, 0xc9, 0xc9, 0x07, 0x00, 0x00];

/// The payloads in section 7.2.3.
pub fn rfc_examples<T: Codec>() {
    fn check<D: Decompressor>(new: impl Fn() -> D) {
        let connections: [&[&[&[u8]]]; 6] = [
            &[&[&HELLO]],
            &[&[&HELLO[..3], &HELLO[3..]]],
            &[&[&HELLO], &[&HELLO_AGAIN]],
            &[&[&[0, 5, 0, 0xfa, 0xff, 0x48, 0x65, 0x6c, 0x6c, 0x6f, 0]]],
            &[&[&FINAL_HELLO], &[&FINAL_HELLO], &[&HELLO]],
            &[&[&[
                0xf2, 0x48, 0x05, 0, 0, 0, 0xff, 0xff, 0xca, 0xc9, 0xc9, 0x07, 0,
            ]]],
        ];
        for messages in connections {
            for step in [1, 100] {
                for width in [1, 5, 100] {
                    let mut receiver = Receiver::new(new(), true);
                    for frames in messages {
                        let back = receiver.message(frames, step, width);
                        assert_eq!(back.unwrap(), b"Hello");
                        let empty = receiver.message(&[&[0]], step, width);
                        assert_eq!(empty.unwrap(), b"");
                    }
                }
            }
        }
    }
    check(T::decompressor);
    check(|| inflate(15));
}

/// Going on after a final block takes a reset, which loses the history. A peer that ends
/// messages with final blocks can only be read without context takeover.
pub fn final_block_forgets_the_window<T: Codec>() {
    fn check<D: Decompressor>(decompressor: D) {
        let mut receiver = Receiver::new(decompressor, true);
        let back = receiver.message(&[&FINAL_HELLO], 100, 100);
        assert_eq!(back.unwrap(), b"Hello");
        assert!(receiver.message(&[&HELLO_AGAIN], 100, 100).is_err());
    }
    check(T::decompressor());
    check(inflate(15));
}

pub fn reads_every_zlib_window<T: Codec>() {
    for bits in 9..=15 {
        // zlib uses distances up to 262 bytes less than its window.
        let period = noise(6, (1 << bits) - 300);
        let messages = [period.repeat(3), Vec::new(), period.repeat(2)];
        let total: usize = messages.iter().map(Vec::len).sum();
        for level in [1, 6, 9] {
            for width in [1, 4096] {
                let lengths = exchange(
                    Sender::new(deflate(level, bits), true),
                    Receiver::new(T::decompressor(), true),
                    &messages,
                    Cuts { width, ..WHOLE },
                );
                // Level 1 leaves most of a long match out of its hash table, so it misses
                // later copies.
                let sent: usize = lengths.iter().sum();
                assert!(level == 1 || sent * 2 < total, "{bits} bits, level {level}");
            }
        }
        for takeover in [true, false] {
            exchange(
                Sender::new(deflate(6, bits), takeover),
                Receiver::new(T::decompressor(), takeover),
                &self::messages(),
                WHOLE,
            );
        }
    }
}

/// A copy exactly 32 KiB back, in the message before. With one byte of room at a time, zlib only
/// has its window to copy from.
pub fn reaches_the_whole_window_across_messages<T: Codec>() {
    let messages = vec![noise(7, 32_768); 2];
    for level in [1, 6, 9] {
        let lengths = exchange(
            Sender::new(T::compressor(level), true),
            Receiver::new(inflate(15), true),
            &messages,
            Cuts { width: 1, ..WHOLE },
        );
        assert!(lengths[1] < 1000, "level {level}: {lengths:?}");
    }
}

/// The compressor has no window setting, so its output needs a window of 15 bits. The
/// decompressor has none either, and reads what a smaller window would not.
pub fn native_window_is_too_large_for_a_smaller_one<T: Codec>() {
    for bits in 8..=14 {
        // Further back than the window and the output buffer together.
        let message = noise(8, (1 << bits) + 1024).repeat(2);
        let payload = Sender::new(T::compressor(6), true).message(&[&message], 4096);
        let small = Receiver::new(inflate(bits), true).message(&[&payload], 4096, 256);
        assert_eq!(small, Err("invalid distance too far back".to_string()));
        for back in [
            Receiver::new(inflate(15), true).message(&[&payload], 4096, 256),
            Receiver::new(T::decompressor(), true).message(&[&payload], 4096, 256),
        ] {
            assert!(back.as_ref() == Ok(&message));
        }
    }
}

/// Full flushes keep the distances small enough for any window. zlib needs them only for
/// 8 bits.
pub fn full_flushes_fit_every_window<T: Codec>() {
    for bits in 8..=15 {
        let mut messages = messages();
        // Just a window, and one byte more.
        for len in [1 << bits, (1 << bits) + 1] {
            messages.extend([noise(9, len), noise(9, len)]);
        }
        for takeover in [true, false] {
            for level in [0, 1, 6, 9] {
                for (part, width) in [(usize::MAX, 4096), (1000, 1)] {
                    let cuts = Cuts {
                        part,
                        step: 1400,
                        width,
                    };
                    exchange(
                        Sender::limited(T::compressor(level), takeover, bits),
                        Receiver::new(inflate(bits), takeover),
                        &messages,
                        cuts,
                    );
                }
            }
        }
        // Later messages still use earlier ones.
        let lengths = exchange(
            Sender::limited(T::compressor(6), true, bits),
            Receiver::new(inflate(bits), true),
            &vec![noise(10, 100); 2],
            WHOLE,
        );
        assert!(lengths[1] * 2 < lengths[0]);
    }
    exchange(
        Sender::limited(deflate(6, 9), true, 8),
        Receiver::new(T::decompressor(), true),
        &messages(),
        WHOLE,
    );
}
