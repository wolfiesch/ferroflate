//! Decoders that wrap a [`Read`] source and implement [`Read`].
//!
//! ```
//! use ferroflate::read::GzDecoder;
//!
//! let data = b"to be, or not to be, that is the question".repeat(100);
//! let file = ferroflate::gzip(&data, 6);
//!
//! let mut back = Vec::new();
//! std::io::copy(&mut GzDecoder::new(&file[..]), &mut back)?;
//! assert_eq!(back, data);
//! # Ok::<(), std::io::Error>(())
//! ```
//!
//! For a source that is a [`BufRead`] already, the decoders in [`bufread`] need no buffer of their
//! own.
//!
//! # Untrusted input
//!
//! A small file can decompress to a very large one. `with_limit` bounds the total output:
//!
//! ```
//! use ferroflate::{read::GzDecoder, DecompressError};
//!
//! let file = ferroflate::gzip(&[0; 1_000_000], 6);
//! let mut back = Vec::new();
//! let mut decoder = GzDecoder::with_limit(&file[..], 5_000);
//! let error = std::io::copy(&mut decoder, &mut back).unwrap_err();
//! let reason = error.get_ref().and_then(|reason| reason.downcast_ref::<DecompressError>());
//! assert_eq!(reason, Some(&DecompressError::OutputLimit));
//! assert_eq!(back.len(), 5_000);
//! ```
//!
//! # The end of a stream
//!
//! Read until a decoder returns 0 bytes. Only then has it checked the end of the stream, with any
//! checksum. [`Read::read_to_end`] and [`std::io::copy`] do so, but [`Read::read_exact`] does not.
//!
//! The decoders read up to 64 KiB at a time, and so past the end of a stream. `into_parts` returns
//! those bytes with the source, to go on with whatever follows:
//!
//! ```
//! use ferroflate::read::ZlibDecoder;
//! use std::io::Read;
//!
//! let file = [&ferroflate::zlib(b"packed", 6)[..], b"plain"].concat();
//! let mut decoder = ZlibDecoder::new(&file[..]);
//! let mut text = String::new();
//! decoder.read_to_string(&mut text)?;
//!
//! let (source, unused) = decoder.into_parts();
//! unused.chain(source).read_to_string(&mut text)?;
//! assert_eq!(text, "packedplain");
//! # Ok::<(), std::io::Error>(())
//! ```
//!
//! # Errors
//!
//! All output before an error is returned first.
//!
//! - Damaged data gives [`InvalidData`](ErrorKind::InvalidData) with an
//!   [`Error`](crate::inflate::Error) inside, on this and every later call.
//! - More output than `with_limit` allows gives [`InvalidData`](ErrorKind::InvalidData) with
//!   [`DecompressError::OutputLimit`](crate::DecompressError::OutputLimit) inside, on this and
//!   every later call.
//! - A source that ends before the stream does, or that is empty, gives
//!   [`UnexpectedEof`](ErrorKind::UnexpectedEof).
//! - Errors of the source are passed on. The decoder loses nothing, so you can read again after
//!   [`Interrupted`](ErrorKind::Interrupted) or [`WouldBlock`](ErrorKind::WouldBlock).

use alloc::{vec, vec::Vec};
use core::ops::Range;
use std::io::{self, BufRead, ErrorKind, Read};

use crate::bufread;

/// Most input to read at once.
const BUFFER: usize = 64 * 1024;

/// Like [`BufReader`](io::BufReader), but it can return its unused bytes without a copy to a new
/// vector, and a source that returns an impossible length is an error instead of a panic.
struct Buffered<R> {
    source: R,
    buffer: Vec<u8>,
    /// The part of `buffer` that the decoder has not taken.
    unused: Range<usize>,
}

impl<R> Buffered<R> {
    fn new(source: R) -> Self {
        Self {
            source,
            buffer: vec![0; BUFFER],
            unused: 0..0,
        }
    }

    fn into_parts(mut self) -> (R, Vec<u8>) {
        self.buffer.truncate(self.unused.end);
        self.buffer.drain(..self.unused.start);
        (self.source, self.buffer)
    }
}

impl<R: Read> BufRead for Buffered<R> {
    fn fill_buf(&mut self) -> io::Result<&[u8]> {
        if self.unused.is_empty() {
            let n = self.source.read(&mut self.buffer)?;
            if n > self.buffer.len() {
                return Err(io::Error::new(
                    ErrorKind::Other,
                    "the source returned an invalid length",
                ));
            }
            self.unused = 0..n;
        }
        Ok(&self.buffer[self.unused.clone()])
    }

    fn consume(&mut self, count: usize) {
        self.unused.start += count;
    }
}

/// [`BufRead`] requires this. The decoders do not use it.
impl<R: Read> Read for Buffered<R> {
    fn read(&mut self, output: &mut [u8]) -> io::Result<usize> {
        let n = self.fill_buf()?.read(output)?;
        self.consume(n);
        Ok(n)
    }
}

macro_rules! decoders {
    ($($(#[$doc:meta])* $name:ident;)*) => {$(
        $(#[$doc])*
        pub struct $name<R>(bufread::$name<Buffered<R>>);

        impl<R: Read> $name<R> {
            /// A decoder at the start of a stream. It has its own buffer, so `source` needs none.
            /// Pass `&mut source` to keep the source.
            pub fn new(source: R) -> Self {
                Self(bufread::$name::new(Buffered::new(source)))
            }

            /// Like [`new`](Self::new), but return at most `max_output` bytes in total, however
            /// many reads that takes. Exactly that many are fine, and the end is checked as usual.
            /// If there are more, reading fails after the first `max_output` bytes with
            /// [`DecompressError::OutputLimit`](crate::DecompressError::OutputLimit) inside the
            /// error.
            pub fn with_limit(source: R, max_output: u64) -> Self {
                Self(bufread::$name::with_limit(Buffered::new(source), max_output))
            }

            /// The source. It is usually further along than the decoder.
            pub fn get_ref(&self) -> &R {
                &self.0.get_ref().source
            }

            /// The source, and the bytes read from it that the decoder has not used. Once a read
            /// has returned 0 bytes, these are the first bytes after the end of the stream. Before
            /// that, the decoder can have used input for output that it has not returned yet.
            pub fn into_parts(self) -> (R, Vec<u8>) {
                self.0.into_inner().into_parts()
            }
        }

        impl<R: Read> Read for $name<R> {
            fn read(&mut self, output: &mut [u8]) -> io::Result<usize> {
                self.0.read(output)
            }
        }
    )*};
}

decoders! {
    /// Decodes one gzip member and stops after it. Use [`MultiGzDecoder`] for files that can hold
    /// several, such as joined files or those of `bgzip`.
    GzDecoder;

    /// Decodes one zlib stream and stops after it.
    ZlibDecoder;

    /// Decodes one raw DEFLATE stream and stops after it. The format has no checksum.
    DeflateDecoder;

    /// Decodes all gzip members up to the end of the source, as one output. A limit is on the
    /// output of all members together.
    ///
    /// The source must hold at least one member and nothing else. Anything after a member that is
    /// not another one is an error, including padding with zeros. To accept it, use [`GzDecoder`]
    /// for each member. Once a read has returned 0 bytes, no input is left unused.
    ///
    /// ```
    /// use ferroflate::{gzip, read::MultiGzDecoder};
    /// use std::io::Read;
    ///
    /// let file = [gzip(b"one, ", 6), gzip(b"two", 6)].concat();
    /// let mut text = String::new();
    /// MultiGzDecoder::with_limit(&file[..], 1_000).read_to_string(&mut text)?;
    /// assert_eq!(text, "one, two");
    /// # Ok::<(), std::io::Error>(())
    /// ```
    MultiGzDecoder;
}
