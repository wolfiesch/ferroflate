//! Independent small messages, not fragments of one long stream.
#[path = "messages/mod.rs"]
mod messages;

use ferroflate::{deflate, inflate::Inflater, zlib, Deflater, Encoder, Flush};
use miniz_oxide::deflate::{compress_to_vec, compress_to_vec_zlib};
use miniz_oxide::inflate::stream::{inflate, InflateState};
use miniz_oxide::{DataFormat, MZFlush, MZStatus};

fn check_miniz(name: &str, data: &[u8], wire: &[u8], wrap: bool) {
    let format = if wrap {
        DataFormat::Zlib
    } else {
        DataFormat::Raw
    };
    let mut state = InflateState::new(format);
    let mut out = vec![0; data.len() + 1];
    let result = inflate(&mut state, wire, &mut out, MZFlush::Finish);
    assert_eq!(result.status, Ok(MZStatus::StreamEnd), "{name}");
    assert_eq!(result.bytes_consumed, wire.len(), "{name}");
    assert_eq!(result.bytes_written, data.len(), "{name}");
    assert_eq!(&out[..result.bytes_written], data, "{name}");
}

#[test]
fn reused_encoders_keep_messages_independent() {
    let cases = messages::cases();
    let mut deflater = Deflater::new();
    let mut wire = Vec::new();
    for wrap in [false, true] {
        let mut encoder = Encoder::new(wrap, 0);
        for level in 0..=10 {
            for (name, data) in &cases {
                wire.clear();
                if wrap {
                    deflater.zlib(data, level, &mut wire);
                    assert_eq!(wire, zlib(data, level), "{name} level {level}");
                } else {
                    deflater.deflate(data, level, &mut wire);
                    assert_eq!(wire, deflate(data, level), "{name} level {level}");
                }
                check_miniz(name, data, &wire, wrap);

                // Flush a prefix, then allow matches against it until reset.
                encoder.reset();
                encoder.set_level(level);
                wire.clear();
                let (first, last) = data.split_at(data.len() / 2);
                for (mut part, mode) in [(first, Flush::Sync), (last, Flush::Finish)] {
                    let mut buf = [0; 13];
                    loop {
                        let p = encoder.compress(part, &mut buf, mode);
                        part = &part[p.consumed..];
                        wire.extend_from_slice(&buf[..p.written]);
                        if part.is_empty() && !encoder.has_pending_output() {
                            assert_eq!(p.done, mode == Flush::Finish, "{name}");
                            break;
                        }
                        assert!(p.written + p.consumed > 0, "stalled: {name}");
                    }
                }
                check_miniz(name, data, &wire, wrap);
            }
        }
    }
}

#[test]
fn fresh_and_reset_decoders_stop_at_the_message_boundary() {
    let mut reused = Inflater::new(false);
    for (name, data) in messages::cases() {
        for level in [6, 0, 1, 9] {
            for wrap in [false, true] {
                let mut wire = if wrap {
                    compress_to_vec_zlib(&data, level)
                } else {
                    compress_to_vec(&data, level)
                };
                let len = wire.len();
                wire.extend_from_slice(b"next message");
                let mut out = vec![0; data.len()];
                let mut fresh = Inflater::new(wrap);
                assert_eq!(fresh.decompress(&wire, &mut out), Ok(true), "{name}");
                assert_eq!(fresh.total_in() as usize, len, "{name}");
                assert_eq!(fresh.total_out() as usize, data.len(), "{name}");
                assert_eq!(out, data, "{name}");

                reused.reset(wrap);
                assert_eq!((reused.total_in(), reused.total_out()), (0, 0));
                out.fill(0);
                let (mut i, mut j) = (0usize, 0usize);
                for (read, room) in [(1, 1), (9, 5), (61, 37)].into_iter().cycle() {
                    // The last byte always arrives with bytes of the next message.
                    let end = if i < len - 1 {
                        (i + read).min(len - 1)
                    } else {
                        wire.len()
                    };
                    let limit = (j + room).min(data.len());
                    let done = reused
                        .decompress(&wire[i..end], &mut out[j..limit])
                        .unwrap();
                    let consumed = reused.total_in() as usize;
                    let written = reused.total_out() as usize;
                    assert!((i..=end.min(len)).contains(&consumed), "{name}");
                    assert!((j..=limit).contains(&written), "{name}");
                    if done {
                        assert_eq!((consumed, written), (len, data.len()), "{name}");
                        assert_eq!(out, data, "{name}");
                        break;
                    }
                    assert!(consumed > i || written > j, "stalled: {name} {reused:?}");
                    (i, j) = (consumed, written);
                }
                // Also switch from zlib to raw with output still outstanding.
                if wrap {
                    reused.reset(true);
                    assert_eq!(reused.decompress(&wire, &mut [0]), Ok(false), "{name}");
                }
            }
        }
    }
}
