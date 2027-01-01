//! One-call decompression into a caller's slice: what fits, what the slice holds after success and
//! after an error, and the same verdicts as the functions that return a `Vec`.
use ferroflate::inflate::Error;
use ferroflate::{
    deflate, gunzip, gunzip_into, gzip, undeflate, undeflate_into, unzlib, unzlib_into, zlib,
    DecompressError,
};
use DecompressError::{Invalid, OutputLimit, TrailingData, Truncated};

type Whole = fn(&[u8], usize) -> Result<Vec<u8>, DecompressError>;
type ToSlice = fn(&[u8], &mut [u8]) -> Result<usize, DecompressError>;

/// What buffers hold before a call, so that stale bytes cannot pass for output.
const STALE: u8 = 0xa5;

/// Raw DEFLATE for a match of length 3 and distance 1 with nothing before it.
const TOO_FAR: [u8; 3] = [3, 2, 0];

/// Literals, short and long matches, and runs.
fn sample(len: usize) -> Vec<u8> {
    let mut x = 1u32;
    let mut data = Vec::with_capacity(len + 600);
    while data.len() < len {
        x = x.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        let (kind, size) = (x >> 29, (x >> 20) as usize % 300);
        match kind {
            0 => data.resize(data.len() + size, x as u8),
            1..=3 if data.len() > 600 => {
                let from = data.len() - 300 - (x >> 9) as usize % 300;
                data.extend_from_within(from..from + size);
            }
            _ => data.extend_from_slice(&x.to_le_bytes()),
        }
    }
    data.truncate(len);
    data
}

fn formats(data: &[u8], level: u8) -> [(&'static str, Vec<u8>, ToSlice, Whole); 3] {
    [
        ("raw", deflate(data, level), undeflate_into, undeflate),
        ("zlib", zlib(data, level), unzlib_into, unzlib),
        ("gzip", gzip(data, level), gunzip_into, gunzip),
    ]
}

#[test]
fn exact_and_larger_outputs_start_with_the_data() {
    // Around the 32 KiB window and the 64 KiB from which the decoder writes directly.
    for len in [0, 1, 300, 32_768, 65_536, 200_000] {
        let data = sample(len);
        for level in [0, 1, 6, 9] {
            for (name, stream, decode, _) in formats(&data, level) {
                for spare in [0, 1, 39, 600, 70_000] {
                    let mut out = vec![STALE; len + spare];
                    let case = format!("{name}, level {level}, length {len}, spare {spare}");
                    assert_eq!(decode(&stream, &mut out), Ok(len), "{case}");
                    assert!(out[..len] == data, "{case}");
                }
            }
        }
    }
}

#[test]
fn too_small_outputs_are_filled_with_the_start_of_the_data() {
    let data = sample(200_000);
    for level in [0, 1, 6, 9] {
        for (name, stream, decode, _) in formats(&data, level) {
            for room in [0, 1, 7, 541, 32_768, 65_535, 65_536, 199_999] {
                let mut out = vec![STALE; room];
                let case = format!("{name}, level {level}, room {room}");
                assert_eq!(decode(&stream, &mut out), Err(OutputLimit), "{case}");
                assert!(out == data[..room], "{case}");
            }
        }
    }
}

#[test]
fn empty_streams_need_no_room_but_empty_input_is_truncated() {
    for level in [0, 6] {
        for (name, stream, decode, _) in formats(&[], level) {
            assert_eq!(decode(&stream, &mut []), Ok(0), "{name}");
            assert_eq!(decode(&[], &mut []), Err(Truncated), "{name}");
            assert_eq!(decode(&[], &mut [0; 8]), Err(Truncated), "{name}");
        }
    }
}

#[test]
fn checksums_are_verified_even_when_the_output_is_full() {
    let data = sample(5_000);
    let cases: [(Vec<u8>, usize, ToSlice); 2] = [
        (zlib(&data, 6), 4, unzlib_into),
        (gzip(&data, 6), 8, gunzip_into),
    ];
    for (stream, trailer, decode) in cases {
        for back in 1..=trailer {
            let mut stream = stream.clone();
            let at = stream.len() - back;
            stream[at] ^= 1;
            for room in [data.len(), data.len() + 100] {
                let result = decode(&stream, &mut vec![STALE; room]);
                assert_eq!(result, Err(Invalid(Error::ChecksumMismatch)), "{back}");
            }
            // The data does not fit, so the checksum is never reached.
            let result = decode(&stream, &mut vec![STALE; data.len() - 1]);
            assert_eq!(result, Err(OutputLimit), "{back}");
        }
    }
}

#[test]
fn the_stream_has_to_be_the_whole_input() {
    let data = sample(900);
    for level in [0, 6] {
        for (name, stream, decode, _) in formats(&data, level) {
            for room in [data.len(), data.len() + 100] {
                let mut out = vec![STALE; room];
                for cut in 0..stream.len() {
                    let result = decode(&stream[..cut], &mut out);
                    assert_eq!(result, Err(Truncated), "{name}, cut {cut}");
                }
                for tail in [&b"\0"[..], b"\x1e", b"junk", &[0; 512]] {
                    let longer = [&stream[..], tail].concat();
                    let result = decode(&longer, &mut out);
                    assert_eq!(result, Err(TrailingData), "{name}, tail {tail:?}");
                }
            }
        }
    }
    // Only gzip has members. Its magic number starts another, however short.
    let mut out = [0; 2_000];
    let twice = zlib(&data, 6).repeat(2);
    assert_eq!(unzlib_into(&twice, &mut out), Err(TrailingData));
    let twice = deflate(&data, 6).repeat(2);
    assert_eq!(undeflate_into(&twice, &mut out), Err(TrailingData));
    let started = [&gzip(&data, 6)[..], b"\x1f"].concat();
    assert_eq!(gunzip_into(&started, &mut out), Err(Truncated));
}

#[test]
fn verdicts_match_the_functions_that_return_a_vec() {
    let check = |name: &str, input: &[u8], room: usize, decode: ToSlice, whole: Whole| {
        let mut out = vec![STALE; room];
        let result = decode(input, &mut out).map(|len| out[..len].to_vec());
        assert_eq!(result, whole(input, room), "{name}, room {room}");
    };
    // Every cut with every room, where both can run out at once.
    let data = sample(60);
    for level in [0, 6] {
        for (name, stream, decode, whole) in formats(&data, level) {
            for cut in 0..=stream.len() {
                for room in 0..=data.len() + 1 {
                    check(name, &stream[..cut], room, decode, whole);
                }
            }
        }
    }
    // Damage in every byte.
    let data = sample(900);
    for level in [0, 6] {
        for (name, stream, decode, whole) in formats(&data, level) {
            for at in 0..stream.len() {
                let mut stream = stream.clone();
                stream[at] ^= 1 << (at % 8);
                for room in [0, 100, 899, 900, 901, 5_000] {
                    check(name, &stream, room, decode, whole);
                }
            }
        }
    }
}

#[test]
fn members_are_joined_and_share_the_output() {
    let parts = [sample(70_000), Vec::new(), sample(900), Vec::new()];
    let data = parts.concat();
    let members: Vec<_> = parts.iter().map(|part| gzip(part, 6)).collect();
    let file = members.concat();
    for spare in [0, 1, 1_000] {
        let mut out = vec![STALE; data.len() + spare];
        assert_eq!(gunzip_into(&file, &mut out), Ok(data.len()));
        assert!(out[..data.len()] == data);
    }
    // Including full after the first member, with an empty one still to come.
    for room in [0, 69_999, 70_000, 70_899] {
        let mut out = vec![STALE; room];
        assert_eq!(gunzip_into(&file, &mut out), Err(OutputLimit), "{room}");
        assert!(out == data[..room], "{room}");
    }

    let mut out = vec![STALE; data.len()];
    let padded = [&file[..], &[0; 8]].concat();
    assert_eq!(gunzip_into(&padded, &mut out), Err(TrailingData));
    let cut = &file[..file.len() - 1];
    assert_eq!(gunzip_into(cut, &mut out), Err(Truncated));
    // A later member does not make up for an earlier one with a bad checksum.
    let mut damaged = file.clone();
    damaged[members[0].len() - 8] ^= 1;
    let result = gunzip_into(&damaged, &mut out);
    assert_eq!(result, Err(Invalid(Error::ChecksumMismatch)));
}

#[test]
fn matches_never_reach_what_the_slice_held_before() {
    let malformed = Err(Invalid(Error::Malformed));
    let mut out = [STALE; 1_000];
    assert_eq!(undeflate_into(&TOO_FAR, &mut out), malformed);
    // Nor the output of an earlier member. The header of an empty member is 10 bytes.
    let file = [&gzip(b"before", 6)[..], &gzip(b"", 6)[..10], &TOO_FAR].concat();
    assert_eq!(gunzip_into(&file, &mut out), malformed);
}
