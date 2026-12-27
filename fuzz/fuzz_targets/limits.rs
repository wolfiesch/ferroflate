#![no_main]
//! Decode whole files with limits on the output, in one call and in pieces. The bytes, the verdict
//! and the end of each gzip member must be those of zlib.
use ferroflate::{
    gunzip, gunzip_into, undeflate, undeflate_into, unzlib, unzlib_into, DecompressError,
    LimitedGzipDecoder, LimitedInflater,
};
use ferroflate_fuzz::wire::{paced, starts_member, Case, Choices, End, Format, Reference};
use libfuzzer_sys::fuzz_target;

#[derive(Debug)]
enum Decoder {
    Single(LimitedInflater),
    Gzip(LimitedGzipDecoder),
}

macro_rules! each {
    ($self:ident, $decoder:ident => $result:expr) => {
        match $self {
            Decoder::Single($decoder) => $result,
            Decoder::Gzip($decoder) => $result,
        }
    };
}

impl Decoder {
    fn new(format: Format, compatible: bool, limit: u64) -> Self {
        let zlib = format == Format::Zlib;
        match format {
            Format::Gzip => Self::Gzip(LimitedGzipDecoder::new(limit)),
            _ if compatible => Self::Single(LimitedInflater::new_compatible(zlib, limit)),
            _ => Self::Single(LimitedInflater::new(zlib, limit)),
        }
    }

    fn reset(&mut self, format: Format, limit: u64) {
        match self {
            Self::Single(decoder) => decoder.reset(format == Format::Zlib, limit),
            Self::Gzip(decoder) => decoder.reset(limit),
        }
    }

    fn totals(&self) -> (usize, usize) {
        each!(self, decoder => (decoder.total_in() as usize, decoder.total_out() as usize))
    }

    fn ready(&self) -> bool {
        each!(self, decoder => decoder.can_read_without_input())
    }

    fn decompress(&mut self, input: &[u8], output: &mut [u8]) -> Result<bool, DecompressError> {
        each!(self, decoder => decoder.decompress(input, output))
    }

    fn next_member(&mut self) {
        if let Self::Gzip(decoder) = self {
            decoder.next_member();
        }
    }
}

/// Decode `file` in pieces, to the result that the one-call functions should have.
fn stream(
    decoder: &mut Decoder,
    file: &[u8],
    zlib: &Reference,
    limit: u64,
    (takes, rooms): ([usize; 4], [usize; 4]),
) -> (Result<(), DecompressError>, Vec<u8>) {
    let (mut out, mut ends) = (Vec::new(), 0);
    let mut buffer = vec![0; rooms.into_iter().max().unwrap()];
    let most = 16 * (file.len() + zlib.out.len() + 2);
    for call in 0.. {
        assert!(call <= most, "no end in sight");
        let (read, written) = decoder.totals();
        let rest = &file[read..];
        let input = &rest[..rest.len().min(takes[call % 4])];
        let output = &mut buffer[..rooms[call / 4 % 4]];
        let (room, ready) = (output.len(), decoder.ready());
        let result = decoder.decompress(input, output);
        let (now_read, now_written) = decoder.totals();
        let (took, wrote) = (now_read - read, now_written - written);
        assert!(took <= input.len() && wrote <= room);
        assert!(now_written as u64 <= limit);
        out.extend_from_slice(&buffer[..wrote]);
        if input.is_empty() && room > 0 {
            // Otherwise a caller waits for input that is not needed, or never gets any.
            let went_on = wrote > 0 || result == Ok(true);
            assert_eq!(ready, went_on, "{result:?}");
        }

        match result {
            Ok(false) => {
                if took == 0 && wrote == 0 && room > 0 {
                    assert!(input.is_empty(), "ignores input");
                    if rest.is_empty() {
                        return (Err(DecompressError::Truncated), out);
                    }
                }
                if call % 5 == 0 {
                    // This only does something at the end of a member.
                    decoder.next_member();
                    assert_eq!(decoder.totals(), (now_read, now_written));
                }
            }
            // Errors and the end stay as they are.
            Err(_) => {
                decoder.next_member();
                assert_eq!(decoder.decompress(&file[now_read..], &mut buffer), result);
                assert_eq!(decoder.totals(), (now_read, now_written));
                assert!(!decoder.ready());
                return (result.map(|_| ()), out);
            }
            Ok(true) => {
                let rest = &file[now_read..];
                assert_eq!(decoder.decompress(rest, &mut buffer), result);
                assert_eq!(decoder.totals(), (now_read, now_written));
                assert_eq!(zlib.ends.get(ends), Some(&(now_read, now_written)));
                ends += 1;
                if rest.is_empty() {
                    return (Ok(()), out);
                }
                if !matches!(decoder, Decoder::Gzip(_)) || !starts_member(rest) {
                    return (Err(DecompressError::TrailingData), out);
                }
                decoder.next_member();
                assert_eq!(decoder.totals(), (now_read, now_written));
            }
        }
    }
    unreachable!()
}

fuzz_target!(|input: &[u8]| {
    let mut c = Choices::new(input);
    let (flags, chosen, at) = (c.byte(), c.byte(), c.below(usize::MAX));
    let (takes, rooms) = (c.sizes(), c.sizes());
    let case = Case::new(&mut c);
    let (format, file) = (case.format, &case.file[..]);
    let zlib = case.reference();

    // What is right without a limit is unknown if zlib had to stop.
    let len = zlib.out.len();
    let (_, member) = zlib.ends.get(at % 4).copied().unwrap_or_default();
    let mut limits = vec![len, at % (len + 1), len + 1, usize::MAX];
    limits.extend([len.saturating_sub(1), member, member + 1, 0, 1]);
    limits.extend(member.checked_sub(1));
    limits.retain(|&limit| zlib.end != End::Over || limit < len);
    let limit = limits[usize::from(chosen) % limits.len()];
    limits.sort_unstable();
    limits.dedup();

    let whole = match format {
        Format::Raw => undeflate,
        Format::Zlib => unzlib,
        Format::Gzip => gunzip,
    };
    // zlib accepts matches from before the window in the header.
    let allows = |limit, result| {
        let malformed = DecompressError::Invalid(ferroflate::inflate::Error::Malformed);
        zlib.allows(limit, result) || case.small_window() && result == Err(malformed)
    };
    let mut expected = None;
    for limit_now in limits {
        let result = whole(file, limit_now);
        let verdict = result.as_ref().map(|_| ()).map_err(|&error| error);
        assert!(allows(limit_now, verdict), "{verdict:?} for {limit_now}");
        if let Ok(out) = result {
            assert!(out == zlib.out);
            // Only actual output makes the buffer grow, whatever the limit.
            assert!(out.capacity() <= (2 * len).max(1 << 16));
        }
        if limit_now == limit {
            expected = Some(verdict);
        }
    }

    // All finite choices apart from usize::MAX are bounded by the reference output plus one.
    if limit != usize::MAX {
        let mut buffer = vec![0xa5; limit];
        let result = match format {
            Format::Raw => undeflate_into(file, &mut buffer),
            Format::Zlib => unzlib_into(file, &mut buffer),
            Format::Gzip => gunzip_into(file, &mut buffer),
        };
        assert_eq!(Some(result.map(|_| ())), expected);
        match result {
            Ok(n) => assert!(buffer[..n] == zlib.out),
            Err(DecompressError::OutputLimit) => assert!(zlib.out.starts_with(&buffer)),
            Err(_) => {}
        }
    }

    let compatible = flags & 1 != 0;
    let total = file.len().max(len);
    let pieces = (paced(takes, total), paced(rooms, total));
    let mut decoder = Decoder::new(format, compatible, 9);
    if flags & 2 != 0 {
        // Nothing of an earlier file may be left after a reset.
        let _ = decoder.decompress(&file[at % (file.len() + 1)..], &mut [0; 9]);
        let _ = decoder.decompress(file, &mut [0; 3]);
    }
    decoder.reset(format, limit as u64);
    let (result, out) = stream(&mut decoder, file, &zlib, limit as u64, pieces);
    assert!(zlib.out.starts_with(&out));
    if compatible || !case.small_window() {
        assert!(zlib.allows(limit, result), "{result:?} for {limit}");
        assert_eq!(out.len(), len.min(limit));
    }
    if !compatible || !case.small_window() {
        assert_eq!(Some(result), expected);
    }
});
