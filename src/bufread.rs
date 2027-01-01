//! Decoders that wrap a [`BufRead`] source and implement [`Read`].
//!
//! They decode straight from the buffer of the source, and take nothing from it past the end of the
//! stream. So once a decoder is done, go on with the source for whatever follows:
//!
//! ```
//! use ferroflate::bufread::ZlibDecoder;
//! use std::io::Read;
//!
//! let file = [&ferroflate::zlib(b"packed", 6)[..], b"plain"].concat();
//! let mut source = &file[..];
//! let mut text = String::new();
//! ZlibDecoder::new(&mut source).read_to_string(&mut text)?;
//! assert_eq!(text, "packed");
//! assert_eq!(source, b"plain");
//! # Ok::<(), std::io::Error>(())
//! ```
//!
//! # The end of a stream
//!
//! Read until a decoder returns 0 bytes. Only then has it checked the end of the stream, with any
//! checksum, and is the source right after it. [`read_to_end`](std::io::Read::read_to_end) and
//! [`std::io::copy`] do so, but [`read_exact`](std::io::Read::read_exact) does not. Further reads
//! return 0 bytes and leave the source alone.
//!
//! # Untrusted input
//!
//! A small stream can hold a huge output. `with_limit` sets the most bytes to return:
//!
//! ```
//! use ferroflate::{bufread::GzDecoder, DecompressError};
//! use std::io::Read;
//!
//! let file = ferroflate::gzip(&[0; 1_000_000], 6);
//! let mut data = Vec::new();
//! let error = GzDecoder::with_limit(&file[..], 5_000).read_to_end(&mut data).unwrap_err();
//! assert_eq!(data.len(), 5_000);
//! let reason = error.get_ref().unwrap().downcast_ref::<DecompressError>();
//! assert_eq!(reason, Some(&DecompressError::OutputLimit));
//! ```
//!
//! # Errors
//!
//! All output before an error is returned first, and before asking the source for more input.
//!
//! - Damaged data gives [`InvalidData`](ErrorKind::InvalidData) with an
//!   [`inflate::Error`](crate::inflate::Error) inside, on this and every later call.
//! - More output than the limit gives [`InvalidData`](ErrorKind::InvalidData) with
//!   [`DecompressError::OutputLimit`] inside, on this and every later call.
//! - A source that ends before the stream does, or that is empty, gives
//!   [`UnexpectedEof`](ErrorKind::UnexpectedEof).
//! - Errors of the source are passed on. The decoder loses nothing, so you can read again after
//!   [`Interrupted`](ErrorKind::Interrupted) or [`WouldBlock`](ErrorKind::WouldBlock).

use std::io::{self, BufRead, ErrorKind, Read};

use crate::{DecompressError, LimitedGzipDecoder, LimitedInflater};

/// What the slice decoders have in common.
trait Decode {
    fn totals(&self) -> (u64, u64);
    fn can_read_without_input(&self) -> bool;
    fn decompress(&mut self, input: &[u8], output: &mut [u8]) -> Result<bool, DecompressError>;

    /// Decompress, and return how much of `input` and `output` that took as well.
    fn step(
        &mut self,
        input: &[u8],
        output: &mut [u8],
    ) -> (usize, usize, Result<bool, DecompressError>) {
        let (read, written) = self.totals();
        let result = self.decompress(input, output);
        let (now_read, now_written) = self.totals();
        (
            (now_read - read) as usize,
            (now_written - written) as usize,
            result,
        )
    }
}

macro_rules! decode {
    ($($decoder:ty)*) => {$(
        impl Decode for $decoder {
            fn totals(&self) -> (u64, u64) {
                (self.total_in(), self.total_out())
            }

            fn can_read_without_input(&self) -> bool {
                self.can_read_without_input()
            }

            fn decompress(
                &mut self,
                input: &[u8],
                output: &mut [u8],
            ) -> Result<bool, DecompressError> {
                self.decompress(input, output)
            }
        }
    )*};
}

decode!(LimitedGzipDecoder LimitedInflater);

struct Reader<R, D> {
    source: R,
    decoder: D,
    /// What the decoder returned last. All but `Ok(false)` is final.
    result: Result<bool, DecompressError>,
    /// Whether the source has input left in its buffer, so that it need not wait for any.
    more: bool,
}

impl<R: BufRead, D: Decode> Reader<R, D> {
    fn new(source: R, decoder: D) -> Self {
        Self {
            source,
            decoder,
            result: Ok(false),
            more: false,
        }
    }

    /// Return 0 only at the end of the stream, or without room for output.
    fn read(&mut self, output: &mut [u8]) -> io::Result<usize> {
        if output.is_empty() {
            return Ok(0);
        }
        while self.result == Ok(false) {
            // Drain pending output before a refill can block. If the source still has bytes,
            // let the decoder use them in the same call to fill the output slice.
            let written = if !self.more && self.decoder.can_read_without_input() {
                let (_, written, result) = self.decoder.step(&[], output);
                self.result = result;
                written
            } else {
                let input = self.source.fill_buf()?;
                if input.is_empty() {
                    return Err(io::Error::new(
                        ErrorKind::UnexpectedEof,
                        "the compressed data ends too early",
                    ));
                }
                let (used, written, result) = self.decoder.step(input, output);
                self.more = used < input.len();
                self.source.consume(used);
                self.result = result;
                written
            };
            if written > 0 {
                // The next call reports the end or an error.
                return Ok(written);
            }
        }
        match self.result {
            Ok(_) => Ok(0),
            Err(DecompressError::Invalid(error)) => {
                Err(io::Error::new(ErrorKind::InvalidData, error))
            }
            Err(error) => Err(io::Error::new(ErrorKind::InvalidData, error)),
        }
    }
}

macro_rules! decoders {
    ($($(#[$doc:meta])* $name:ident = $decoder:ident::new($($zlib:literal)?);)*) => {$(
        $(#[$doc])*
        pub struct $name<R>(Reader<R, $decoder>);

        impl<R: BufRead> $name<R> {
            /// A decoder at the start of a stream, without a limit on its output. Pass
            /// `&mut source` to keep the source.
            pub fn new(source: R) -> Self {
                Self::with_limit(source, u64::MAX)
            }

            /// Like [`new`](Self::new), but return at most `max_output` bytes. If the stream holds
            /// more, an error follows them.
            pub fn with_limit(source: R, max_output: u64) -> Self {
                Self(Reader::new(source, $decoder::new($($zlib,)? max_output)))
            }

            /// The source.
            pub fn get_ref(&self) -> &R {
                &self.0.source
            }

            /// The source. Once a read has returned 0 bytes, it is right after the end of the
            /// stream. Before that, the decoder can have used input for output that it has not
            /// returned yet, which is lost.
            pub fn into_inner(self) -> R {
                self.0.source
            }
        }

        impl<R: BufRead> Read for $name<R> {
            fn read(&mut self, output: &mut [u8]) -> io::Result<usize> {
                self.0.read(output)
            }
        }
    )*};
}

decoders! {
    /// Decodes one gzip member and stops after it. Use [`MultiGzDecoder`] for files that can hold
    /// several, such as joined files or those of `bgzip`.
    GzDecoder = LimitedGzipDecoder::new();

    /// Decodes one zlib stream and stops after it.
    ZlibDecoder = LimitedInflater::new(true);

    /// Decodes one raw DEFLATE stream and stops after it. The format has no checksum.
    DeflateDecoder = LimitedInflater::new(false);
}

/// Decodes all gzip members up to the end of the source, as one output.
///
/// The source must hold at least one member and nothing else. Anything after a member that is not
/// another one is an error, including padding with zeros. To accept it, use [`GzDecoder`] for each
/// member.
///
/// ```
/// use ferroflate::{bufread::MultiGzDecoder, gzip};
/// use std::io::Read;
///
/// let file = [gzip(b"one, ", 6), gzip(b"two", 6)].concat();
/// let mut text = String::new();
/// MultiGzDecoder::new(&file[..]).read_to_string(&mut text)?;
/// assert_eq!(text, "one, two");
/// # Ok::<(), std::io::Error>(())
/// ```
pub struct MultiGzDecoder<R> {
    reader: Reader<R, LimitedGzipDecoder>,
    /// Whether the source has ended after a member.
    finished: bool,
}

impl<R: BufRead> MultiGzDecoder<R> {
    /// A decoder at the start of the first member, without a limit on the output. Pass
    /// `&mut source` to keep the source.
    pub fn new(source: R) -> Self {
        Self::with_limit(source, u64::MAX)
    }

    /// Like [`new`](Self::new), but return at most `max_output` bytes from all members together. If
    /// they hold more, an error follows.
    pub fn with_limit(source: R, max_output: u64) -> Self {
        Self {
            reader: Reader::new(source, LimitedGzipDecoder::new(max_output)),
            finished: false,
        }
    }

    /// The source.
    pub fn get_ref(&self) -> &R {
        &self.reader.source
    }

    /// The source. It has ended once a read has returned 0 bytes. Before that, the decoder can have
    /// used input for output that it has not returned yet, which is lost.
    pub fn into_inner(self) -> R {
        self.reader.source
    }
}

impl<R: BufRead> Read for MultiGzDecoder<R> {
    fn read(&mut self, output: &mut [u8]) -> io::Result<usize> {
        while !self.finished {
            let n = self.reader.read(output)?;
            if n > 0 || output.is_empty() {
                return Ok(n);
            }
            // A member has ended. If the source fails here, the next call gets here again.
            if self.reader.source.fill_buf()?.is_empty() {
                self.finished = true;
            } else {
                self.reader.decoder.next_member();
                self.reader.result = Ok(false);
            }
        }
        Ok(0)
    }
}
