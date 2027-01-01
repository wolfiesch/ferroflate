//! Compressed files for the targets that decode, and what zlib makes of them.
use crate::expand;
use ferroflate::DecompressError;
use flate2::{
    Compress, Compression, Decompress, FlushCompress, FlushDecompress, GzBuilder, Status,
};
use std::io::Write;

/// Most output to check, apart from one byte to tell whether there is more.
pub const CEILING: usize = 2 << 20;

/// Takes decisions off the front of a fuzz input. After the end they go on at random, but always
/// the same for an input, so that even the shortest inputs run whole cases of all kinds.
pub struct Choices<'a> {
    input: &'a [u8],
    random: u32,
}

impl<'a> Choices<'a> {
    pub fn new(input: &'a [u8]) -> Self {
        let random = input.iter().fold(0x811c_9dc5_u32, |x, &byte| {
            (x ^ u32::from(byte)).wrapping_mul(0x0100_0193)
        });
        Self {
            input,
            random: random | 1,
        }
    }

    pub fn byte(&mut self) -> u8 {
        if let Some((&byte, rest)) = self.input.split_first() {
            self.input = rest;
            return byte;
        }
        self.random ^= self.random << 13;
        self.random ^= self.random >> 17;
        self.random ^= self.random << 5;
        (self.random >> 11) as u8
    }

    pub fn below(&mut self, end: usize) -> usize {
        let at = u32::from_le_bytes([self.byte(), self.byte(), self.byte(), 0]);
        at as usize % end.max(1)
    }

    pub fn pick<T: Copy>(&mut self, from: &[T]) -> T {
        from[usize::from(self.byte()) % from.len()]
    }

    /// Four sizes to repeat, for slices of input or output.
    pub fn sizes(&mut self) -> [usize; 4] {
        const SIZES: [usize; 12] = [
            1, 0, 2, 7, 64, 300, 4_096, 40_000, 65_535, 65_536, 65_537, 200_000,
        ];
        [(); 4].map(|()| self.pick(&SIZES))
    }

    pub fn rest(&mut self) -> &'a [u8] {
        std::mem::take(&mut self.input)
    }
}

/// Makes sure that repeating `sizes` gets through `total` bytes, in a reasonable time.
pub fn paced(mut sizes: [usize; 4], total: usize) -> [usize; 4] {
    sizes[3] = sizes[3].max(if total > 1 << 15 { 4_096 } else { 1 });
    sizes
}

/// Up to 1 MiB of data. Too little input for a program is made longer.
pub fn data(c: &mut Choices) -> Vec<u8> {
    let cap = c.pick(&[5_000, 0, 1, 257, 70_000, 140_000, 300_000, 1 << 20]);
    if c.input.len() < 16 {
        let program = [(); 32].map(|()| c.byte());
        return expand(&program, cap);
    }
    expand(c.rest(), cap)
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Format {
    Raw,
    Zlib,
    Gzip,
}

fn by_zlib(format: Format, data: &[u8], level: u32, window: u8, every: usize) -> Vec<u8> {
    let level = Compression::new(level.min(9));
    let mut encoder = match format {
        Format::Raw => Compress::new_with_window_bits(level, false, window),
        Format::Zlib => Compress::new_with_window_bits(level, true, window),
        Format::Gzip => Compress::new_gzip(level, window),
    };
    let mut file = Vec::with_capacity(data.len() * 2 + 1_000);
    for part in data.chunks(every) {
        encoder
            .compress_vec(part, &mut file, FlushCompress::Sync)
            .unwrap();
    }
    let end = encoder.compress_vec(&[], &mut file, FlushCompress::Finish);
    assert!(matches!(end, Ok(Status::StreamEnd)));
    assert_eq!(encoder.total_in(), data.len() as u64);
    file
}

fn compress(c: &mut Choices, format: Format, data: &[u8]) -> Vec<u8> {
    let (kind, level) = (c.byte(), (c.byte() % 11 + 6) % 11);
    let every = c.pick(&[usize::MAX, 300, 5_000, 66_000]);
    match (kind % 4, format) {
        (0 | 1, Format::Raw) => ferroflate::deflate(data, level),
        (0 | 1, Format::Zlib) => ferroflate::zlib(data, level),
        (0 | 1, Format::Gzip) => ferroflate::gzip(data, level),
        (2, Format::Gzip) => {
            let field = vec![kind | 1; usize::from(level) * 9];
            let mut encoder = GzBuilder::new()
                .filename(&field[..])
                .comment(&field[..])
                .extra(field)
                .mtime(every as u32)
                .write(Vec::new(), Compression::new(1));
            encoder.write_all(data).unwrap();
            encoder.finish().unwrap()
        }
        _ => by_zlib(format, data, level.into(), 9 + kind / 4 % 7, every),
    }
}

/// A file of one stream, or of several gzip members. It can be damaged, cut off, go on after the
/// end or hold arbitrary bytes.
pub struct Case {
    pub format: Format,
    pub file: Vec<u8>,
    /// Nothing in the file is wrong, but its end can be missing.
    sound: bool,
}

impl Case {
    pub fn new(c: &mut Choices) -> Self {
        let format = c.pick(&[Format::Gzip, Format::Zlib, Format::Raw]);
        let (change, at) = (c.byte() % 11, c.below(usize::MAX));
        if change == 10 {
            let file = c.rest().to_vec();
            return Self {
                format,
                file,
                sound: false,
            };
        }
        let members = match format {
            Format::Gzip => c.pick(&[2, 1, 3, 5]),
            _ => 1,
        };
        let encoders = [(); 9].map(|()| c.byte());
        let mut encoders = Choices::new(&encoders);
        let cuts = [(); 4].map(|()| c.byte());
        let data = data(c);
        let (mut file, mut start) = (Vec::new(), 0);
        for member in 0..members {
            let end = match member + 1 == members {
                true => data.len(),
                false => start + (data.len() - start) * usize::from(cuts[member] ^ 0x55) / 255,
            };
            file.extend(compress(&mut encoders, format, &data[start..end]));
            start = end;
        }
        let len = file.len();
        match change {
            0..=2 => {
                let zlib = Reference::new(format, &file);
                assert_eq!(zlib.end, End::Done);
                assert_eq!(zlib.ends.len(), members);
                assert_eq!(zlib.ends.last(), Some(&(len, data.len())));
                assert!(zlib.out == data);
            }
            3 => file.truncate(at % len),
            4 => file.truncate(len - 1 - at % len.min(12)),
            5 => file[at % len] ^= 1 << (at >> 21),
            6 => file[len - 1 - at % len.min(12)] ^= 1 << (at >> 21),
            7 => file.extend_from_slice(&[0x1f, 0x8b, 8, 0, 0][..1 + at % 5]),
            8 => file.extend_from_slice(
                [
                    &[0][..],
                    &[0x1f],
                    &[0x8b],
                    &[0x1f, 0],
                    &[0, 0x1f],
                    &[0x8b, 0x1f],
                ][at % 6],
            ),
            // More than a reader takes at once.
            _ => file.extend(std::iter::repeat_n((at >> 16) as u8, at % 100_000 + 1)),
        }
        let sound = match change {
            0..=4 | 7 => true,
            8 => at % 6 == 1,
            _ => false,
        };
        Self {
            format,
            file,
            sound,
        }
    }

    pub fn reference(&self) -> Reference {
        let mut zlib = Reference::new(self.format, &self.file);
        if let End::Cut { doomed, .. } = &mut zlib.end {
            *doomed &= !self.sound;
        }
        zlib
    }

    /// Whether decoders that keep to the window in the zlib header can reject what zlib accepts.
    pub fn small_window(&self) -> bool {
        self.format == Format::Zlib && self.file.first().is_some_and(|byte| byte >> 4 != 7)
    }
}

/// Whether `input` can be the start of a gzip member.
pub fn starts_member(input: &[u8]) -> bool {
    matches!(input, [0x1f] | [0x1f, 0x8b, ..])
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum End {
    Done,
    /// The input goes on after the only stream, or after a gzip member but not with another one.
    Trailing,
    Cut {
        /// The file ends within the bytes of a stored block.
        stored: bool,
        /// Maybe no bytes can complete the file. zlib only checks some fields once it has all of them.
        doomed: bool,
    },
    Bad,
    /// There is more output than the ceiling.
    Over,
}

/// What zlib makes of a whole file.
pub struct Reference {
    pub out: Vec<u8>,
    /// Input and output up to the end of each stream.
    pub ends: Vec<(usize, usize)>,
    pub end: End,
}

impl Reference {
    pub fn new(format: Format, file: &[u8]) -> Self {
        let (mut out, mut ends, mut start) = (Vec::new(), Vec::new(), 0);
        let end = loop {
            let mut zlib = decoder(format);
            match inflate(&mut zlib, &file[start..], &mut out) {
                End::Done => start += zlib.total_in() as usize,
                _ if start > 0 && !starts_member(&file[start..]) => break End::Trailing,
                End::Cut { .. } => break cut(zlib),
                end => break end,
            }
            ends.push((start, out.len()));
            if start == file.len() {
                break End::Done;
            }
            if format != Format::Gzip {
                break End::Trailing;
            }
        };
        Self { out, ends, end }
    }

    /// Whether this is the right result for the whole file with a limit on the output.
    pub fn allows(&self, limit: usize, result: Result<(), DecompressError>) -> bool {
        if self.out.len() > limit {
            return result == Err(DecompressError::OutputLimit);
        }
        match (self.end, result) {
            (End::Done, Ok(())) => true,
            (End::Trailing, Err(DecompressError::TrailingData)) => true,
            (End::Bad, Err(DecompressError::Invalid(_))) => true,
            (End::Cut { .. }, Err(DecompressError::Truncated)) => true,
            (End::Cut { doomed, .. }, Err(DecompressError::Invalid(_))) => doomed,
            // The header of the block already codes more output than the limit.
            (End::Cut { stored, .. }, Err(DecompressError::OutputLimit)) => {
                stored && self.out.len() == limit
            }
            _ => false,
        }
    }
}

pub fn decoder(format: Format) -> Decompress {
    match format {
        Format::Raw => Decompress::new(false),
        Format::Zlib => Decompress::new(true),
        Format::Gzip => Decompress::new_gzip(15),
    }
}

/// Add the output of `input` to `out`, until the stream ends, fails or wants more input.
pub fn inflate(zlib: &mut Decompress, input: &[u8], out: &mut Vec<u8>) -> End {
    if out.len() > CEILING {
        return End::Over;
    }
    let start = zlib.total_in();
    loop {
        if out.capacity() < CEILING {
            out.reserve(1 << 15);
        } else {
            out.reserve_exact(1);
        }
        let before = (zlib.total_in(), out.len());
        let rest = &input[(before.0 - start) as usize..];
        // decompress_vec can fill all spare capacity, even if the Vec grew past the ceiling.
        let result = if out.capacity() <= CEILING + 1 {
            zlib.decompress_vec(rest, out, FlushDecompress::None)
        } else {
            let written = zlib.total_out();
            out.resize((before.1 + (1 << 15)).min(CEILING + 1), 0);
            let result = zlib.decompress(rest, &mut out[before.1..], FlushDecompress::None);
            out.truncate(before.1 + (zlib.total_out() - written) as usize);
            result
        };
        if out.len() > CEILING {
            return End::Over;
        }
        match result {
            Ok(Status::StreamEnd) => return End::Done,
            Ok(_) if before == (zlib.total_in(), out.len()) => {
                assert!(rest.is_empty());
                return End::Cut {
                    stored: false,
                    doomed: false,
                };
            }
            Ok(_) => {}
            Err(_) => return End::Bad,
        }
    }
}

/// Find out where in a stream the input stopped, by going on with other bytes.
fn cut(mut zlib: Decompress) -> End {
    let mut out = Vec::with_capacity(1 << 10);
    let first = zlib.decompress_vec(&[0xa5], &mut out, FlushDecompress::None);
    let stored = out == [0xa5];
    let failed = first.is_err()
        || zlib
            .decompress_vec(&[0; 512], &mut out, FlushDecompress::None)
            .is_err();
    End::Cut {
        stored,
        doomed: failed && out.is_empty(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ferroflate::read::GzDecoder;
    use std::io::Read;

    #[test]
    fn output_ceiling_keeps_one_byte_of_excess_even_at_stream_end() {
        let data = vec![0x5a; 3 << 20];
        for len in [CEILING, CEILING + 1, data.len()] {
            let file = by_zlib(Format::Gzip, &data[..len], 1, 15, usize::MAX);
            let reference = Reference::new(Format::Gzip, &file);
            assert!(reference.out == data[..len.min(CEILING + 1)]);
            if len == CEILING {
                assert_eq!(reference.end, End::Done);
                assert_eq!(reference.ends, [(file.len(), len)]);
            } else {
                assert_eq!(reference.end, End::Over);
                assert!(reference.ends.is_empty());
            }

            // Don't rely on the Vec's growth strategy to give zlib just enough room.
            let mut out = Vec::with_capacity(data.len() + 1);
            let mut zlib = decoder(Format::Gzip);
            assert_eq!(inflate(&mut zlib, &file, &mut out), reference.end);
            assert_eq!(zlib.total_out(), reference.out.len() as u64);
            assert!(out == reference.out);

            out.clear();
            let mut reader = GzDecoder::with_limit(&file[..], CEILING as u64);
            let result = reader.read_to_end(&mut out);
            assert!(out == reference.out[..CEILING]);
            if len == CEILING {
                assert_eq!(result.unwrap(), len);
            } else {
                let error = result.unwrap_err();
                assert_eq!(
                    error.get_ref().unwrap().downcast_ref(),
                    Some(&DecompressError::OutputLimit)
                );
            }
        }
    }

    #[test]
    fn gzip_members_share_the_output_ceiling() {
        let member = by_zlib(Format::Gzip, &vec![7; 1 << 20], 1, 15, usize::MAX);
        let reference = Reference::new(Format::Gzip, &member.repeat(3));
        assert_eq!(reference.end, End::Over);
        assert_eq!(reference.out.len(), CEILING + 1);
        assert_eq!(
            reference.ends,
            [(member.len(), 1 << 20), (2 * member.len(), CEILING)]
        );
    }
}
