#![no_main]
//! Check determinism and decoding for every level, including streams and independent parts.
//! Only Blood mode must also match the reference release byte for byte.
use ferroflate::{Deflater, Encoder, Flush};
use ferroflate_fuzz::{check, expand};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|input: &[u8]| {
    let [flags, levels, split, room, program @ ..] = input else {
        return;
    };
    let data = match flags & 1 {
        0 => expand(
            program,
            [1 << 10, 1 << 13, 1 << 16, 1 << 19][usize::from(flags >> 1 & 3)],
        ),
        _ => program.to_vec(),
    };
    let (one, two) = data.split_at(data.len() * usize::from(*split) / 256);
    let levels = [levels % 11, levels / 11 % 11];
    if flags & 8 != 0 {
        let flush =
            [Flush::None, Flush::Partial, Flush::Sync, Flush::Full][usize::from(flags >> 5 & 3)];
        let wrap = (flags >> 4 & 1) | (flags >> 6 & 2);
        let mut encoder = match wrap {
            0 | 1 => Encoder::new(wrap == 1, levels[0]),
            _ => Encoder::gzip(levels[0]),
        };
        let mut buf = vec![0; 1 + usize::from(*room) * 13];
        let mut encode = |encoder: &mut Encoder| {
            let mut wire = Vec::new();
            for (mut part, level, mode) in
                [(one, levels[0], flush), (two, levels[1], Flush::Finish)]
            {
                encoder.set_level(level);
                loop {
                    let p = encoder.compress(part, &mut buf, mode);
                    part = &part[p.consumed..];
                    wire.extend_from_slice(&buf[..p.written]);
                    if part.is_empty() && !encoder.has_pending_output() {
                        assert_eq!(p.done, mode == Flush::Finish);
                        break;
                    }
                    assert!(p.consumed + p.written > 0);
                }
            }
            wire
        };
        let wire = encode(&mut encoder);
        encoder.reset();
        assert!(wire == encode(&mut encoder), "reset changed the stream");

        let mut decoder = libdeflater::Decompressor::new();
        let mut back = vec![0; data.len()];
        let n = match wrap {
            0 => decoder.deflate_decompress(&wire, &mut back),
            1 => decoder.zlib_decompress(&wire, &mut back),
            _ => decoder.gzip_decompress(&wire, &mut back),
        };
        assert!(
            n == Ok(data.len()) && back == data,
            "stream decoded wrongly"
        );
        return;
    }
    if flags & 32 != 0 {
        let (mut wire, mut independent) = (Vec::new(), Vec::new());
        let mut encoder = Deflater::new();
        for (input, start, level, last) in [
            (one, 0, levels[0], false),
            (&data[..], one.len(), levels[1], true),
        ] {
            encoder.deflate_part(input, start, level, last, &mut wire);
            Deflater::new().deflate_part(input, start, level, last, &mut independent);
            assert!(wire == independent, "reuse changed a part");
        }
        let back = miniz_oxide::inflate::decompress_to_vec(&wire).expect("bad parts");
        assert!(back == data, "parts decode wrongly");
        return;
    }
    let parts = [(one, levels[0]), (two, levels[1]), (one, levels[0])];
    if flags & 16 != 0 {
        let mut encoder = Deflater::matching_blood();
        for (part, level) in parts {
            let (mut wire, mut reference) = (Vec::new(), Vec::new());
            encoder.deflate(part, level, &mut wire);
            released::Deflater::matching_blood().deflate(part, level, &mut reference);
            assert!(wire == reference, "Blood output changed");
            let back = miniz_oxide::inflate::decompress_to_vec(&wire).expect("bad Blood stream");
            assert!(back == part);
        }
    } else {
        let mut encoder = Deflater::new();
        for (part, level) in parts {
            check(&mut encoder, part, level);
        }
    }
});
