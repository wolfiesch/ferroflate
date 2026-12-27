//! Encoders that wrap a [`Write`] sink and implement [`Write`].
//!
//! ```
//! use ferroflate::write::GzEncoder;
//!
//! let data = b"to be, or not to be, that is the question".repeat(100);
//! let mut encoder = GzEncoder::new(Vec::new(), 6);
//! std::io::copy(&mut &data[..], &mut encoder)?;
//! let file = encoder.finish()?;
//! assert!(file.len() < data.len() / 20);
//! # Ok::<(), std::io::Error>(())
//! ```
//!
//! # Finishing
//!
//! Always call `finish`, `try_finish` or `reset`. The encoders buffer input, and **dropping one
//! leaves the stream cut off**: there would be no way to report an error of the sink. Decoders
//! notice this.
//!
//! Finishing does not flush the sink, which may be an encoder itself. If it is a
//! [`BufWriter`](std::io::BufWriter), flush it afterwards.
//!
//! # Many streams
//!
//! `reset` finishes the stream and starts another on a new sink, with the same level. It returns
//! the old sink and keeps the memory of the encoder. The output is the same as from a new encoder.
//!
//! ```
//! use ferroflate::{read::GzDecoder, write::GzEncoder};
//! use std::io::Write;
//!
//! let mut encoder = GzEncoder::new(Vec::new(), 6);
//! let mut files = Vec::new();
//! for text in ["one", "two"] {
//!     encoder.write_all(text.as_bytes())?;
//!     files.push(encoder.reset(Vec::new())?);
//! }
//! assert_eq!(std::io::read_to_string(GzDecoder::new(&files[1][..]))?, "two");
//! # Ok::<(), std::io::Error>(())
//! ```
//!
//! # Flushing
//!
//! [`Write::flush`] makes everything written so far decodable, as with [`Flush::Sync`], and then
//! flushes the sink. Doing so often makes the stream longer.
//!
//! # Errors
//!
//! Errors of the sink are passed on, except that writes are repeated after
//! [`Interrupted`](ErrorKind::Interrupted). A sink that takes no bytes gives
//! [`WriteZero`](ErrorKind::WriteZero). The encoder keeps output the sink has not taken. An error
//! can come from data written earlier.
//!
//! With a nonblocking sink, loop over [`Write::write`] and advance by each successful count.
//! After [`WouldBlock`](ErrorKind::WouldBlock), wait for the sink and retry the remaining input.
//! Retrying [`Write::write_all`] can duplicate a prefix it already accepted.
//!
//! If `flush` or `try_finish` would block, retry that operation when the sink is ready.
//! For `reset`, retry with the sink returned in [`ResetError`].

use alloc::{vec, vec::Vec};
use core::{fmt, mem, ops::Range};
use std::io::{self, ErrorKind, Write};

use crate::{Encoder, Flush};

/// Most output to pass on at once.
const BUFFER: usize = 64 * 1024;

/// The old stream could not be finished, so `reset` did not start another.
///
/// The encoder still has the old sink and all that the sink has not taken. Call `reset` again,
/// with this `sink` or another, to go on where it stopped. `?` converts this to an [`io::Error`],
/// which drops `sink`.
pub struct ResetError<W> {
    /// The error of the old sink.
    pub error: io::Error,
    /// The new sink, unused.
    pub sink: W,
}

impl<W> fmt::Debug for ResetError<W> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ResetError")
            .field("error", &self.error)
            .finish_non_exhaustive()
    }
}

impl<W> fmt::Display for ResetError<W> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(&self.error, f)
    }
}

impl<W> std::error::Error for ResetError<W> {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        std::error::Error::source(&self.error)
    }
}

impl<W> From<ResetError<W>> for io::Error {
    fn from(failed: ResetError<W>) -> Self {
        failed.error
    }
}

struct Writer<W> {
    sink: W,
    encoder: Encoder,
    buffer: Vec<u8>,
    /// The part of `buffer` that the sink has not taken.
    unsent: Range<usize>,
    finishing: bool,
}

impl<W: Write> Writer<W> {
    fn new(sink: W, encoder: Encoder) -> Self {
        Self {
            sink,
            encoder,
            buffer: vec![0; BUFFER],
            unsent: 0..0,
            finishing: false,
        }
    }

    /// Pass on the whole buffer. `write_all` would not tell how much it wrote before an error.
    fn send(&mut self) -> io::Result<()> {
        while !self.unsent.is_empty() {
            match self.sink.write(&self.buffer[self.unsent.clone()]) {
                Ok(0) => {
                    return Err(io::Error::new(
                        ErrorKind::WriteZero,
                        "the sink took no compressed data",
                    ))
                }
                Ok(n) if n <= self.unsent.len() => self.unsent.start += n,
                Ok(_) => {
                    return Err(io::Error::new(
                        ErrorKind::Other,
                        "the sink returned an invalid length",
                    ))
                }
                Err(error) if error.kind() == ErrorKind::Interrupted => {}
                Err(error) => return Err(error),
            }
        }
        Ok(())
    }

    fn write(&mut self, input: &[u8]) -> io::Result<usize> {
        if input.is_empty() {
            return Ok(0);
        }
        if self.finishing {
            return Err(io::Error::new(
                ErrorKind::InvalidInput,
                "write after the end of the compressed stream",
            ));
        }
        loop {
            self.send()?;
            let p = self.encoder.compress(input, &mut self.buffer, Flush::None);
            self.unsent = 0..p.written;
            if p.consumed > 0 {
                // Leave the output to the next call: an error now would hide that input was taken.
                return Ok(p.consumed);
            }
        }
    }

    /// Encode and pass on everything. Once that is complete, repeating it does nothing.
    fn complete(&mut self, flush: Flush) -> io::Result<()> {
        loop {
            self.send()?;
            let p = self.encoder.compress(&[], &mut self.buffer, flush);
            if p.written == 0 {
                return Ok(());
            }
            self.unsent = 0..p.written;
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        self.complete(Flush::Sync)?;
        self.sink.flush()
    }

    fn try_finish(&mut self) -> io::Result<()> {
        self.finishing = true;
        self.complete(Flush::Finish)
    }

    fn reset(&mut self, sink: W) -> Result<W, ResetError<W>> {
        if let Err(error) = self.try_finish() {
            return Err(ResetError { error, sink });
        }
        self.encoder.reset();
        self.finishing = false;
        Ok(mem::replace(&mut self.sink, sink))
    }
}

macro_rules! encoders {
    ($($(#[$doc:meta])* $name:ident = $new:expr;)*) => {$(
        $(#[$doc])*
        pub struct $name<W>(Writer<W>);

        impl<W: Write> $name<W> {
            /// An encoder with a level from 0 to 10. It passes on up to 64 KiB at a time, so `sink`
            /// needs no buffer. Pass `&mut sink` to keep the sink whatever happens.
            pub fn new(sink: W, level: u8) -> Self {
                Self(Writer::new(sink, $new(level)))
            }

            /// The sink. It usually does not have everything written so far.
            pub fn get_ref(&self) -> &W {
                &self.0.sink
            }

            /// End the stream and pass on all that is left of it. After an error, call this again
            /// to go on where it stopped. Once it succeeds, further calls do nothing. Writing more
            /// input after the first call is an error, until [`reset`](Self::reset) succeeds.
            pub fn try_finish(&mut self) -> io::Result<()> {
                self.0.try_finish()
            }

            /// End the stream, pass on all that is left of it and return the sink. An error drops
            /// both. To keep them, call [`try_finish`](Self::try_finish) first.
            pub fn finish(mut self) -> io::Result<W> {
                self.try_finish()?;
                Ok(self.0.sink)
            }

            /// End the stream as with [`try_finish`](Self::try_finish), start another on `sink`
            /// with the same level, and return the old sink. This keeps the encoder's memory. It
            /// does not flush the old sink.
            ///
            /// A stream without input is still a stream: the old sink gets an empty one, unless it
            /// was finished before.
            ///
            /// # Errors
            ///
            /// If the old sink fails, the encoder keeps it, and the error returns the new one. Call
            /// this again to go on where it stopped. Until that succeeds, writing more input is an
            /// error.
            pub fn reset(&mut self, sink: W) -> Result<W, ResetError<W>> {
                self.0.reset(sink)
            }
        }

        impl<W: Write> Write for $name<W> {
            fn write(&mut self, input: &[u8]) -> io::Result<usize> {
                self.0.write(input)
            }

            fn flush(&mut self) -> io::Result<()> {
                self.0.flush()
            }
        }
    )*};
}

encoders! {
    /// Writes a gzip file, with a header without a name or time.
    GzEncoder = Encoder::gzip;

    /// Writes a zlib stream.
    ZlibEncoder = |level| Encoder::new(true, level);

    /// Writes a raw DEFLATE stream, without a header or checksum.
    DeflateEncoder = |level| Encoder::new(false, level);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reset_keeps_the_output_buffer() {
        let mut encoder = GzEncoder::new(Vec::new(), 6);
        let buffer = encoder.0.buffer.as_ptr();
        for _ in 0..3 {
            encoder.write_all(b"some text").unwrap();
            encoder.reset(Vec::new()).unwrap();
            assert_eq!(encoder.0.buffer.as_ptr(), buffer);
        }
    }
}
