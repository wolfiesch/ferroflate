//! Decompression with a limit on the total output, for untrusted input.
use alloc::vec::Vec;
use core::fmt;

use crate::gzip::Decoder;
use crate::inflate::{Error, Inflater};

/// Why decompression with an output limit failed.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub enum DecompressError {
    /// The stream is invalid.
    Invalid(Error),
    /// The stream holds more output than the limit allows, or than fits the output slice of
    /// [`undeflate_into`], [`unzlib_into`] or [`gunzip_into`].
    OutputLimit,
    /// The input ends before the stream does. Only the one-call functions return this.
    Truncated,
    /// The input goes on after the stream. Only the one-call functions return this.
    TrailingData,
    /// The one-call function could not reserve space for its output vector.
    AllocationFailed,
}

impl DecompressError {
    /// A short description of the failure.
    pub fn message(&self) -> &'static str {
        match self {
            Self::Invalid(error) => error.message(),
            Self::OutputLimit => "decompressed data exceeds the output limit",
            Self::Truncated => "compressed data ends too early",
            Self::TrailingData => "unexpected data after the compressed stream",
            Self::AllocationFailed => "cannot allocate space for decompressed data",
        }
    }
}

impl From<Error> for DecompressError {
    fn from(error: Error) -> Self {
        Self::Invalid(error)
    }
}

impl fmt::Display for DecompressError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.message())
    }
}

#[cfg(feature = "std")]
impl std::error::Error for DecompressError {}

/// An [`Inflater`] with a limit on the output of the whole stream, however many calls it takes.
///
/// A stream of exactly `max_output` bytes decodes as usual, including its end and checksum. If a
/// stream codes more, the first `max_output` bytes are written, and then
/// [`DecompressError::OutputLimit`] is returned until [`reset`](Self::reset). Nothing beyond the
/// limit is decoded, not even ahead of a small output buffer.
///
/// ```
/// use ferroflate::{zlib, DecompressError, LimitedInflater};
///
/// let stream = zlib(&[0; 1_000_000], 6);
/// let mut decoder = LimitedInflater::new(true, 5_000);
/// let mut buffer = [0; 4_096];
/// assert_eq!(decoder.decompress(&stream, &mut buffer), Ok(false));
/// let rest = &stream[decoder.total_in() as usize..];
/// assert_eq!(decoder.decompress(rest, &mut buffer), Err(DecompressError::OutputLimit));
/// assert_eq!(decoder.total_out(), 5_000);
/// ```
#[derive(Debug)]
pub struct LimitedInflater {
    inner: Inflater,
}

impl LimitedInflater {
    /// Decode a zlib stream when `zlib` is true, otherwise raw DEFLATE, to at most `max_output`
    /// bytes.
    pub fn new(zlib: bool, max_output: u64) -> Self {
        Self::with_limit(Inflater::new(zlib), max_output)
    }

    /// Like [`new`](Self::new), but accept the streams that [`Inflater::new_compatible`] does.
    pub fn new_compatible(zlib: bool, max_output: u64) -> Self {
        Self::with_limit(Inflater::new_compatible(zlib), max_output)
    }

    fn with_limit(mut inner: Inflater, max_output: u64) -> Self {
        inner.limit = max_output;
        Self { inner }
    }

    /// Start another stream with its own limit, retaining allocations. For one limit on several
    /// streams, pass what the earlier ones left of it.
    pub fn reset(&mut self, zlib: bool, max_output: u64) {
        self.inner.reset(zlib);
        self.inner.limit = max_output;
    }

    /// Bytes consumed since construction or reset.
    pub fn total_in(&self) -> u64 {
        self.inner.total_in()
    }

    /// Bytes written since construction or reset, at most the limit.
    pub fn total_out(&self) -> u64 {
        self.inner.total_out()
    }

    /// As [`Inflater::can_read_without_input`].
    pub fn can_read_without_input(&self) -> bool {
        self.inner.can_read_without_input() && !self.inner.over_limit()
    }

    /// As [`Inflater::decompress`], within the limit. Errors come after all output before them, so
    /// advance the caller's slices even then. Input after the end of the stream is left unread.
    pub fn decompress(&mut self, input: &[u8], output: &mut [u8]) -> Result<bool, DecompressError> {
        let ended = self.inner.decompress(input, output)?;
        if self.inner.over_limit() {
            return Err(DecompressError::OutputLimit);
        }
        Ok(ended)
    }
}

/// A gzip [`Decoder`] with a limit on the output of a whole file, however many members and calls it
/// takes.
///
/// The limit works as for [`LimitedInflater`]. [`next_member`](Self::next_member) goes on with what
/// is left of it, while [`reset`](Self::reset) starts another file.
///
/// ```
/// use ferroflate::{gzip, DecompressError, LimitedGzipDecoder};
///
/// let member = gzip(b"four", 6);
/// let mut decoder = LimitedGzipDecoder::new(7);
/// let mut out = [0; 16];
/// assert_eq!(decoder.decompress(&member, &mut out), Ok(true));
/// decoder.next_member();
/// assert_eq!(decoder.decompress(&member, &mut out[4..]), Err(DecompressError::OutputLimit));
/// assert_eq!(&out[..decoder.total_out() as usize], b"fourfou");
/// ```
#[derive(Debug)]
pub struct LimitedGzipDecoder {
    inner: Decoder,
    /// Totals of the members before this one.
    read: u64,
    written: u64,
}

impl LimitedGzipDecoder {
    /// A decoder at the start of a file of at most `max_output` decompressed bytes.
    pub fn new(max_output: u64) -> Self {
        let mut inner = Decoder::new();
        inner.body.limit = max_output;
        Self {
            inner,
            read: 0,
            written: 0,
        }
    }

    /// Start another file with its own limit, retaining allocations.
    pub fn reset(&mut self, max_output: u64) {
        self.inner.reset();
        self.inner.body.limit = max_output;
        (self.read, self.written) = (0, 0);
    }

    /// Go on with the next member of the same file, within what is left of the limit. This does
    /// nothing unless the current member has ended, so it never clears an error.
    pub fn next_member(&mut self) {
        if self.inner.ended() {
            self.read += self.inner.total_in();
            self.written += self.inner.total_out();
            self.inner.body.limit -= self.inner.total_out();
            self.inner.reset();
        }
    }

    /// Bytes consumed since construction or reset, in all members.
    pub fn total_in(&self) -> u64 {
        self.read + self.inner.total_in()
    }

    /// Bytes written since construction or reset, in all members. At most the limit.
    pub fn total_out(&self) -> u64 {
        self.written + self.inner.total_out()
    }

    /// As [`Decoder::can_read_without_input`].
    pub fn can_read_without_input(&self) -> bool {
        self.inner.can_read_without_input() && !self.inner.body.over_limit()
    }

    /// The file name of the current member. See [`Decoder::name`].
    pub fn name(&self) -> Option<&[u8]> {
        self.inner.name()
    }

    /// The modification time of the current member. See [`Decoder::modified`].
    pub fn modified(&self) -> u32 {
        self.inner.modified()
    }

    /// As [`Decoder::decompress`], within the limit: return true at the end of each member. Errors
    /// come after all output before them, so advance the caller's slices even then.
    pub fn decompress(&mut self, input: &[u8], output: &mut [u8]) -> Result<bool, DecompressError> {
        let ended = self.inner.decompress(input, output)?;
        if self.inner.body.over_limit() {
            return Err(DecompressError::OutputLimit);
        }
        Ok(ended)
    }
}

/// Decompresses a raw DEFLATE stream of at most `max_output` decompressed bytes. The stream has to
/// be the whole input.
///
/// Memory grows with the actual output, so a high limit costs nothing by itself.
///
/// ```
/// use ferroflate::{deflate, undeflate, DecompressError};
///
/// let stream = deflate(b"hello", 6);
/// assert_eq!(undeflate(&stream, 5).unwrap(), b"hello");
/// assert_eq!(undeflate(&stream, 4), Err(DecompressError::OutputLimit));
/// ```
pub fn undeflate(input: &[u8], max_output: usize) -> Result<Vec<u8>, DecompressError> {
    inflate(input, false, max_output)
}

/// Decompresses a raw DEFLATE stream straight into `output` and returns the decompressed length.
/// The stream has to be the whole input.
///
/// This accepts and rejects the same input as [`undeflate`] with `output.len()` as the limit, so
/// `output` may be larger than needed. Use only as much of it as the returned length: the bytes
/// after that are unspecified, as decoding may overwrite some of them.
///
/// After [`DecompressError::OutputLimit`], `output` is full and holds the start of the data, but no
/// checksum has confirmed it. After any other error, its contents are unspecified.
///
/// ```
/// use ferroflate::{deflate, undeflate_into, DecompressError};
///
/// let stream = deflate(b"hello", 6);
/// let mut buffer = [0; 64];
/// let len = undeflate_into(&stream, &mut buffer).unwrap();
/// assert_eq!(&buffer[..len], b"hello");
///
/// let mut small = [0; 4];
/// assert_eq!(undeflate_into(&stream, &mut small), Err(DecompressError::OutputLimit));
/// assert_eq!(&small, b"hell");
/// ```
pub fn undeflate_into(input: &[u8], output: &mut [u8]) -> Result<usize, DecompressError> {
    inflate_into(input, false, output)
}

/// Decompresses a zlib stream of at most `max_output` decompressed bytes and verifies its checksum.
/// The stream has to be the whole input. Memory grows with the actual output.
///
/// ```
/// use ferroflate::{unzlib, zlib};
///
/// assert_eq!(unzlib(&zlib(b"hello", 6), 1_000).unwrap(), b"hello");
/// ```
pub fn unzlib(input: &[u8], max_output: usize) -> Result<Vec<u8>, DecompressError> {
    inflate(input, true, max_output)
}

/// Decompresses a zlib stream straight into `output`, verifies its checksum and returns the
/// decompressed length. The stream has to be the whole input.
///
/// This accepts and rejects the same input as [`unzlib`] with `output.len()` as the limit. What
/// `output` holds after the returned length, or after an error, is as for [`undeflate_into`].
///
/// ```
/// use ferroflate::{unzlib_into, zlib};
///
/// let mut buffer = [0; 5];
/// assert_eq!(unzlib_into(&zlib(b"hello", 6), &mut buffer), Ok(5));
/// assert_eq!(&buffer, b"hello");
/// ```
pub fn unzlib_into(input: &[u8], output: &mut [u8]) -> Result<usize, DecompressError> {
    inflate_into(input, true, output)
}

/// Decompresses a gzip file of at most `max_output` decompressed bytes and verifies its checksums.
/// The output of all members is joined, and the limit is on their sum. Anything else after a member
/// is an error, even zeros. Memory grows with the actual output.
///
/// ```
/// use ferroflate::{gunzip, gzip};
///
/// let file = [gzip(b"hello ", 6), gzip(b"world", 6)].concat();
/// assert_eq!(gunzip(&file, 1_000).unwrap(), b"hello world");
/// ```
pub fn gunzip(input: &[u8], max_output: usize) -> Result<Vec<u8>, DecompressError> {
    let mut decoder = LimitedGzipDecoder::new(max_output as u64);
    collect(input, max_output, |all, out| {
        gunzip_step(&mut decoder, all, out)
    })
}

/// Decompresses a gzip file straight into `output`, verifies its checksums and returns the
/// decompressed length of all members together. They are joined in `output`. Anything else after a
/// member is an error, even zeros.
///
/// This accepts and rejects the same input as [`gunzip`] with `output.len()` as the limit. What
/// `output` holds after the returned length, or after an error, is as for [`undeflate_into`].
///
/// ```
/// use ferroflate::{gunzip_into, gzip};
///
/// let file = [gzip(b"hello ", 6), gzip(b"world", 6)].concat();
/// let mut buffer = [0; 64];
/// let len = gunzip_into(&file, &mut buffer).unwrap();
/// assert_eq!(&buffer[..len], b"hello world");
/// ```
pub fn gunzip_into(input: &[u8], output: &mut [u8]) -> Result<usize, DecompressError> {
    let mut decoder = LimitedGzipDecoder::new(output.len() as u64);
    finish(input, gunzip_step(&mut decoder, input, output)?)
}

/// Whether the stream has ended, and the totals read and written.
type Step = (bool, usize, usize);

/// Go on where `decoder` stopped in `all` and `out`, through as many members as there are.
fn gunzip_step(
    decoder: &mut LimitedGzipDecoder,
    all: &[u8],
    out: &mut [u8],
) -> Result<Step, DecompressError> {
    loop {
        let (read, written) = (decoder.total_in() as usize, decoder.total_out() as usize);
        let ended = decoder.decompress(&all[read..], &mut out[written..])?;
        let read = decoder.total_in() as usize;
        if !ended || !starts_member(&all[read..]) {
            return Ok((ended, read, decoder.total_out() as usize));
        }
        decoder.next_member();
    }
}

/// Whether `input` can be the start of a gzip member, of which it may hold a single byte.
fn starts_member(input: &[u8]) -> bool {
    !input.is_empty() && [0x1f, 0x8b].starts_with(&input[..input.len().min(2)])
}

fn inflate(input: &[u8], zlib: bool, max_output: usize) -> Result<Vec<u8>, DecompressError> {
    let mut decoder = LimitedInflater::new(zlib, max_output as u64);
    collect(input, max_output, |all, out| {
        inflate_step(&mut decoder, all, out)
    })
}

fn inflate_into(input: &[u8], zlib: bool, output: &mut [u8]) -> Result<usize, DecompressError> {
    let mut decoder = LimitedInflater::new(zlib, output.len() as u64);
    finish(input, inflate_step(&mut decoder, input, output)?)
}

/// Go on where `decoder` stopped in `all` and `out`.
fn inflate_step(
    decoder: &mut LimitedInflater,
    all: &[u8],
    out: &mut [u8],
) -> Result<Step, DecompressError> {
    let (read, written) = (decoder.total_in() as usize, decoder.total_out() as usize);
    let ended = decoder.decompress(&all[read..], &mut out[written..])?;
    Ok((
        ended,
        decoder.total_in() as usize,
        decoder.total_out() as usize,
    ))
}

/// The length written by a step that had all input and all the room there will be. A full output
/// that is too small has already failed, so only more input could end the stream.
fn finish(input: &[u8], (ended, read, written): Step) -> Result<usize, DecompressError> {
    if !ended {
        Err(DecompressError::Truncated)
    } else if read < input.len() {
        Err(DecompressError::TrailingData)
    } else {
        Ok(written)
    }
}

/// Call `decode` with all input and a growing output until the stream ends. It goes on where it
/// stopped.
fn collect(
    input: &[u8],
    max_output: usize,
    mut decode: impl FnMut(&[u8], &mut [u8]) -> Result<Step, DecompressError>,
) -> Result<Vec<u8>, DecompressError> {
    // Enough for most small streams. Long input may still be invalid or code next to nothing, so
    // from here on only actual output makes the buffer grow.
    let mut grow = input.len().saturating_mul(4).clamp(256, 1 << 16);
    let mut out = Vec::new();
    loop {
        // `resize` alone may double the capacity past the limit, even past isize::MAX on
        // 32-bit machines. Reserve just what we intend to use and report an allocation failure.
        let extra = grow.min(max_output - out.len());
        out.try_reserve_exact(extra)
            .map_err(|_| DecompressError::AllocationFailed)?;
        out.resize(out.len() + extra, 0);
        let (ended, read, written) = decode(input, &mut out)?;
        if ended {
            if read < input.len() {
                return Err(DecompressError::TrailingData);
            }
            out.truncate(written);
            return Ok(out);
        }
        // With room left, or none needed, only more input could help.
        if written < out.len() || written == max_output {
            return Err(DecompressError::Truncated);
        }
        // Double while there is plenty of address space. On 32-bit targets, limit each
        // increment to 256 MiB so a stream just over 1 GiB need not allocate 2 GiB.
        let largest = isize::MAX as usize;
        grow = written.min(largest / 8 + 1).min(largest - written);
        if grow == 0 {
            return Err(DecompressError::AllocationFailed);
        }
    }
}
