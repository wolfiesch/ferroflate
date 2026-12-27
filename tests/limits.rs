//! Output limits: exact bounds however a stream is cut up, checks at the limit, and what counts as
//! a whole stream for the one-call functions.
use ferroflate::inflate::{Error, Inflater};
use ferroflate::{
    deflate, gunzip, gzip, undeflate, unzlib, zlib, DecompressError, Deflater, LimitedGzipDecoder,
    LimitedInflater,
};
use DecompressError::{Invalid, OutputLimit, TrailingData, Truncated};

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

/// Decodes with input and output in pieces. Returns the output, and `None` at the end of input.
fn pieces(
    decoder: &mut LimitedInflater,
    stream: &[u8],
    take: usize,
    room: usize,
) -> (Vec<u8>, Option<Result<(), DecompressError>>) {
    let (mut out, mut buffer) = (Vec::new(), vec![0; room]);
    loop {
        let (read, written) = (decoder.total_in() as usize, decoder.total_out());
        let end = stream.len().min(read + take);
        let result = decoder.decompress(&stream[read..end], &mut buffer);
        let count = (decoder.total_out() - written) as usize;
        out.extend_from_slice(&buffer[..count]);
        match result {
            Ok(true) => return (out, Some(Ok(()))),
            Err(error) => return (out, Some(Err(error))),
            Ok(false) if count == 0 && decoder.total_in() as usize == read => return (out, None),
            Ok(false) => {}
        }
    }
}

#[test]
fn limits_are_exact_for_all_piece_sizes() {
    let data = sample(180_000);
    for level in [0, 1, 6, 9] {
        for (is_zlib, stream) in [(false, deflate(&data, level)), (true, zlib(&data, level))] {
            let mut decoder = LimitedInflater::new(is_zlib, 0);
            for limit in [
                0, 1, 2, 300, 541, 32_767, 32_768, 33_000, 65_535, 65_536, 98_304, 179_999,
                180_000, 180_001,
            ] {
                for (take, room) in [
                    (usize::MAX, 200_000),
                    (usize::MAX, 70_000),
                    (usize::MAX, 1_000),
                    (usize::MAX, 7),
                    (5_000, 65_536),
                    (100, 300),
                    (1, 200_000),
                ] {
                    let take = take.min(stream.len());
                    decoder.reset(is_zlib, limit as u64);
                    let (out, end) = pieces(&mut decoder, &stream, take, room);
                    let case = format!("level {level}, limit {limit}, take {take}, room {room}");
                    let fits = data.len() <= limit;
                    let expected = if fits { Ok(()) } else { Err(OutputLimit) };
                    assert_eq!(end, Some(expected), "{case}");
                    assert!(out == data[..limit.min(data.len())], "{case}");
                    if !fits {
                        // More calls change nothing.
                        let totals = (decoder.total_in(), decoder.total_out());
                        let rest = &stream[totals.0 as usize..];
                        assert!(!decoder.can_read_without_input());
                        for input in [rest, &[]] {
                            let again = decoder.decompress(input, &mut [0; 600]);
                            assert_eq!(again, Err(OutputLimit), "{case}");
                        }
                        assert_eq!((decoder.total_in(), decoder.total_out()), totals);
                    }
                }
            }
        }
    }
}

#[test]
fn matches_do_not_write_past_the_limit() {
    let data = sample(200_000);
    for level in [1, 6, 9] {
        let stream = deflate(&data, level);
        for limit in (1..700).chain(32_700..32_800).chain(70_000..70_300) {
            let mut decoder = LimitedInflater::new(false, limit as u64);
            let mut out = vec![0xa5; data.len()];
            let (first, _) = out.split_at_mut(limit / 2);
            let first = decoder.decompress(&stream, first);
            assert_eq!(first, Ok(false));
            let (read, written) = (decoder.total_in() as usize, decoder.total_out() as usize);
            let result = decoder.decompress(&stream[read..], &mut out[written..]);
            assert_eq!(result, Err(OutputLimit), "limit {limit}");
            assert!(out[..limit] == data[..limit], "limit {limit}");
            assert!(out[limit..].iter().all(|&b| b == 0xa5), "limit {limit}");
        }
    }
}

#[test]
fn small_buffers_do_not_decode_ahead_of_the_limit() {
    let data = sample(60_000);
    let stream = deflate(&data, 0);
    let mut out = vec![0; data.len()];
    // After this much output, the buffer to decode ahead in is large.
    let (start, limit) = (40_000, 41_000);

    let mut free = Inflater::new(false);
    assert_eq!(free.decompress(&stream, &mut out[..start]), Ok(false));
    let rest = &stream[free.total_in() as usize..];
    assert_eq!(free.decompress(rest, &mut out[..1]), Ok(false));
    assert!(
        free.total_in() > 50_000,
        "this stream no longer tests reading ahead"
    );

    let mut decoder = LimitedInflater::new(false, limit as u64);
    assert_eq!(decoder.decompress(&stream, &mut out[..start]), Ok(false));
    let rest = &stream[decoder.total_in() as usize..];
    assert_eq!(decoder.decompress(rest, &mut out[start..][..1]), Ok(false));
    // The bytes and the header of a stored block.
    assert_eq!(decoder.total_in() as usize, limit + 5);
    assert!(decoder.can_read_without_input());
    // The error waits for what was decoded ahead.
    let rest = &stream[limit + 5..];
    let result = decoder.decompress(rest, &mut out[start + 1..limit - 1]);
    assert_eq!(result, Ok(false));
    let result = decoder.decompress(&[], &mut out[limit - 1..]);
    assert_eq!(result, Err(OutputLimit));
    assert_eq!(decoder.total_out() as usize, limit);
    assert!(out[..limit] == data[..limit]);
}

#[test]
fn the_end_is_checked_at_the_exact_limit() {
    for len in [0, 1, 1_000, 100_000] {
        let data = sample(len);
        for level in [0, 6] {
            let mut stream = zlib(&data, level);
            assert_eq!(unzlib(&stream, len).as_ref(), Ok(&data));
            *stream.last_mut().unwrap() ^= 1;
            let mut file = gzip(&data, level);
            assert_eq!(gunzip(&file, len).as_ref(), Ok(&data));
            *file.last_mut().unwrap() ^= 1;
            let mismatch = Invalid(Error::ChecksumMismatch);
            assert_eq!(unzlib(&stream, len), Err(mismatch));
            assert_eq!(gunzip(&file, len), Err(mismatch));
            for (take, room) in [(stream.len(), 1), (1, 64)] {
                let mut decoder = LimitedInflater::new(true, len as u64);
                let (out, end) = pieces(&mut decoder, &stream, take, room);
                assert_eq!(end, Some(Err(mismatch)));
                assert!(out == data);
            }
            if len > 0 {
                assert_eq!(unzlib(&stream, len - 1), Err(OutputLimit));
                assert_eq!(gunzip(&file, len - 1), Err(OutputLimit));
            }
        }
    }
}

#[test]
fn blocks_without_output_are_fine_at_the_limit() {
    let data = sample(5_000);
    let mut stream = Vec::new();
    let mut deflater = Deflater::new();
    deflater.deflate_part(&data, 0, 6, false, &mut stream);
    for _ in 0..3 {
        // An empty stored block, not the last one.
        stream.extend_from_slice(&[0, 0, 0, 0xff, 0xff]);
    }
    deflater.deflate_part(&data, data.len(), 6, true, &mut stream);
    assert_eq!(undeflate(&stream, data.len()).as_ref(), Ok(&data));
    assert_eq!(undeflate(&stream, data.len() - 1), Err(OutputLimit));
}

#[test]
fn one_call_takes_exactly_one_whole_stream() {
    let data = sample(3_000);
    type Decode = fn(&[u8], usize) -> Result<Vec<u8>, DecompressError>;
    let cases: [(Vec<u8>, Decode); 6] = [
        (deflate(&data, 6), undeflate),
        (deflate(&data, 0), undeflate),
        (zlib(&data, 6), unzlib),
        (zlib(&data, 0), unzlib),
        (gzip(&data, 6), gunzip),
        (gzip(&data, 0), gunzip),
    ];
    for (stream, decode) in &cases {
        for limit in [data.len(), data.len() + 1, usize::MAX] {
            assert_eq!(decode(stream, limit).as_ref(), Ok(&data));
            for cut in 0..stream.len() {
                assert_eq!(decode(&stream[..cut], limit), Err(Truncated), "cut {cut}");
            }
            for tail in [&b"\0"[..], b"\x1e", b"junk", &[0; 512]] {
                let longer = [stream, tail].concat();
                assert_eq!(decode(&longer, limit), Err(TrailingData));
            }
        }
        assert_eq!(decode(stream, data.len() - 1), Err(OutputLimit));
        assert_eq!(decode(stream, 0), Err(OutputLimit));
    }
    assert_eq!(undeflate(&[7], 100), Err(Invalid(Error::Malformed)));
    assert_eq!(unzlib(b"junk", 100), Err(Invalid(Error::Malformed)));
    assert_eq!(gunzip(b"junk", 100), Err(Invalid(Error::Malformed)));
    let raw = [zlib(&data, 6), zlib(&data, 6)].concat();
    assert_eq!(unzlib(&raw, usize::MAX), Err(TrailingData));
}

#[test]
fn output_much_larger_than_the_input_grows_to_fit() {
    let data = vec![7; 3_000_000];
    type Decode = fn(&[u8], usize) -> Result<Vec<u8>, DecompressError>;
    let cases: [(Vec<u8>, Decode); 3] = [
        (deflate(&data, 6), undeflate),
        (zlib(&data, 6), unzlib),
        (gzip(&data, 6), gunzip),
    ];
    for (stream, decode) in cases {
        for limit in [data.len(), data.len() + 1, usize::MAX] {
            let out = decode(&stream, limit).unwrap();
            assert!(out == data);
            assert!(out.capacity() <= limit, "{} > {limit}", out.capacity());
        }
        assert_eq!(decode(&stream, data.len() - 1), Err(OutputLimit));
    }
}

#[test]
fn long_input_without_output_takes_little_memory() {
    // Empty stored blocks, the last one final.
    let mut stream = [0, 0, 0, 0xff, 0xff].repeat(200_000);
    let last = stream.len() - 5;
    stream[last] = 1;
    let out = undeflate(&stream, usize::MAX).unwrap();
    assert!(out.is_empty());
    assert!(out.capacity() <= 1 << 16, "{} bytes", out.capacity());
}

#[test]
fn members_share_one_limit() {
    let parts = [sample(70_000), Vec::new(), sample(900), Vec::new()];
    let (data, total) = (parts.concat(), 70_900);
    let files = parts.each_ref().map(|part| gzip(part, 6));
    let file = files.concat();
    for limit in [total, total + 1, usize::MAX] {
        assert!(gunzip(&file, limit).unwrap() == data);
    }
    for limit in [0, 69_999, 70_000, 70_899] {
        assert_eq!(gunzip(&file, limit), Err(OutputLimit));
    }
    // The last member codes nothing, so it is only missed by its input.
    assert_eq!(gunzip(&file[..file.len() - 1], total), Err(Truncated));
    let next = |tail: &[u8]| gunzip(&[&file, tail].concat(), total);
    assert_eq!(next(&[0x1f]), Err(Truncated));
    assert_eq!(next(&[0x1f, 0x8b]), Err(Truncated));
    assert_eq!(next(&[0x1f, 0x8b, 9]), Err(Invalid(Error::Malformed)));
    assert_eq!(next(&[0x1f, 0]), Err(TrailingData));
    assert_eq!(next(&[0; 8]), Err(TrailingData));
}

#[test]
fn streamed_members_share_one_limit() {
    let (first, second) = (gzip(&sample(1_000), 6), gzip(&sample(500), 6));
    for room in [1, 64, 2_000] {
        for (limit, expected) in [(1_500, Ok(true)), (1_499, Err(OutputLimit))] {
            let mut decoder = LimitedGzipDecoder::new(9);
            decoder.reset(limit);
            let mut buffer = vec![0; room];
            let mut finish = |decoder: &mut LimitedGzipDecoder, member: &[u8], start: usize| loop {
                let read = decoder.total_in() as usize - start;
                match decoder.decompress(&member[read..], &mut buffer) {
                    Ok(false) => {
                        // Not a way to a new limit, nor to skip a member.
                        let totals = (decoder.total_in(), decoder.total_out());
                        decoder.next_member();
                        assert_eq!((decoder.total_in(), decoder.total_out()), totals);
                    }
                    ended => return ended,
                }
            };
            assert_eq!(finish(&mut decoder, &first, 0), Ok(true));
            decoder.next_member();
            assert_eq!(decoder.total_out(), 1_000);
            assert_eq!(finish(&mut decoder, &second, first.len()), expected);
            assert_eq!(decoder.total_out(), limit);
            if expected.is_err() {
                assert!(!decoder.can_read_without_input());
                decoder.next_member();
                let again = decoder.decompress(&second, &mut [0; 600]);
                assert_eq!(again, Err(OutputLimit));
                assert_eq!(decoder.total_out(), limit);
            }
            decoder.reset(1_000);
            assert_eq!(decoder.total_out(), 0);
            assert_eq!(decoder.decompress(&first, &mut [0; 1_000]), Ok(true));
        }
    }
}

#[test]
fn compatible_decoders_have_limits_too() {
    // The header claims a 256-byte window, but the match reaches back 1,000 bytes.
    let unique: Vec<u8> = (0..1_000u32)
        .map(|i| (i.wrapping_mul(2_654_435_761) >> 24) as u8)
        .collect();
    let data = [&unique[..], &unique[..]].concat();
    let mut stream = zlib(&data, 6);
    stream[..2].copy_from_slice(&[0x08, 0x1d]);
    let mut out = [0; 3_000];
    let mut strict = LimitedInflater::new(true, 2_000);
    let result = strict.decompress(&stream, &mut out);
    assert_eq!(result, Err(Invalid(Error::Malformed)));
    let mut decoder = LimitedInflater::new_compatible(true, 2_000);
    assert_eq!(decoder.decompress(&stream, &mut out), Ok(true));
    assert_eq!(out[..2_000], data);
    decoder.reset(true, 1_999);
    let result = decoder.decompress(&stream, &mut out);
    assert_eq!(result, Err(OutputLimit));
}
