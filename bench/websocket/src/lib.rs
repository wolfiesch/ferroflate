//! Interoperability of ferroflate and zlib under RFC 7692, `permessage-deflate`.
//!
//! ```text
//! cargo test --release --manifest-path bench/websocket/Cargo.toml
//! ```
//!
//! The same checks run on the flate2 backend. They need the patched checkout that `bench.py`
//! leaves in `bench/flate2`. To make only that, use its `FLATE2_COMMIT`:
//!
//! ```text
//! git clone https://github.com/rust-lang/flate2-rs bench/flate2
//! git -C bench/flate2 checkout 5ee4f4c533cc22071f7e4284400adf6083c43dd3
//! git -C bench/flate2 apply ../flate2.patch
//! cargo test --release --manifest-path bench/websocket/adapter/Cargo.toml
//! ```
//!
//! What a WebSocket library has to do around the codecs:
//!
//! - An empty message right after another message gets no bytes from a sync flush, because
//!   ferroflate and zlib do not repeat a completed flush. Its payload must be the byte 0,
//!   as in section 7.2.3.6. [`Sender`] adds it.
//! - `Encoder` has no window setting, and uses distances up to 32 KiB. Do not agree to a
//!   smaller window for the direction it compresses, unless [`Flush::Full`] ends each run of
//!   that many bytes, as [`Sender::limited`] does. That also works for 8 bits, which zlib
//!   cannot compress raw streams for.
//! - `Inflater` always keeps 32 KiB. It reads what a peer with any smaller window sends, but
//!   saves no memory, and does not report a peer that exceeds the agreed window.
//! - A block with the final bit ends the stream for `Inflater`. The reset needed to go on also
//!   forgets the window, as it does in zlib.
//! - The flate2 backend is the same in all of this. flate2 offers its constructors with a window
//!   size only for zlib backends, so with ferroflate no caller can ask for one.

pub mod checks;
pub mod zlib;

use ferroflate::inflate::Inflater;
use ferroflate::Encoder;

/// The end of a sync flush, which is not sent.
pub const TAIL: [u8; 4] = [0, 0, 0xff, 0xff];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Flush {
    None,
    Sync,
    Full,
}

/// A raw DEFLATE compressor.
pub trait Compressor {
    /// Take all of `input` and complete `flush`, with output buffers of `width` bytes.
    fn write(&mut self, input: &[u8], flush: Flush, width: usize, wire: &mut Vec<u8>);
    fn reset(&mut self);
}

/// A raw DEFLATE decompressor.
pub trait Decompressor {
    /// Take all of `input` and deliver all it decodes to, with output buffers of `width` bytes.
    /// Go on after a final block as a new stream.
    fn read(&mut self, input: &[u8], width: usize, out: &mut Vec<u8>) -> Result<(), String>;
    fn reset(&mut self);
}

/// The implementation to check against zlib.
pub trait Codec {
    type Compressor: Compressor;
    type Decompressor: Decompressor;
    fn compressor(level: u8) -> Self::Compressor;
    fn decompressor() -> Self::Decompressor;
}

/// `Encoder` and `Inflater`.
pub struct Native;

impl Codec for Native {
    type Compressor = Encoder;
    type Decompressor = Inflater;

    fn compressor(level: u8) -> Encoder {
        Encoder::new(false, level)
    }

    fn decompressor() -> Inflater {
        Inflater::new(false)
    }
}

impl Compressor for Encoder {
    fn write(&mut self, mut input: &[u8], flush: Flush, width: usize, wire: &mut Vec<u8>) {
        let flush = match flush {
            Flush::None => ferroflate::Flush::None,
            Flush::Sync => ferroflate::Flush::Sync,
            Flush::Full => ferroflate::Flush::Full,
        };
        let mut buf = vec![0; width];
        loop {
            let p = self.compress(input, &mut buf, flush);
            input = &input[p.consumed..];
            wire.extend_from_slice(&buf[..p.written]);
            if p.written < width {
                assert!(input.is_empty() && !self.has_pending_output());
                return;
            }
        }
    }

    fn reset(&mut self) {
        Encoder::reset(self);
    }
}

impl Decompressor for Inflater {
    fn read(&mut self, mut input: &[u8], width: usize, out: &mut Vec<u8>) -> Result<(), String> {
        let mut buf = vec![0; width];
        while !input.is_empty() || self.can_read_without_input() {
            let before = (self.total_in(), self.total_out());
            let done = self
                .decompress(input, &mut buf)
                .map_err(|error| error.message().to_string())?;
            let took = (self.total_in() - before.0) as usize;
            let wrote = (self.total_out() - before.1) as usize;
            input = &input[took..];
            out.extend_from_slice(&buf[..wrote]);
            if done {
                Inflater::reset(self, false);
            } else {
                assert!(took + wrote > 0, "the decoder is stuck");
            }
        }
        Ok(())
    }

    fn reset(&mut self) {
        Inflater::reset(self, false);
    }
}

/// The sending half of a connection.
pub struct Sender<C> {
    codec: C,
    takeover: bool,
    /// The most bytes between full flushes.
    window: Option<usize>,
    /// The bytes since the last full flush, counted only with `window`.
    run: usize,
}

impl<C: Compressor> Sender<C> {
    pub fn new(codec: C, takeover: bool) -> Self {
        Self {
            codec,
            takeover,
            window: None,
            run: 0,
        }
    }

    /// Keep all distances below `1 << bits`, whatever window the codec has.
    pub fn limited(codec: C, takeover: bool, bits: u8) -> Self {
        Self {
            window: Some(1 << bits),
            ..Self::new(codec, takeover)
        }
    }

    fn write(&mut self, mut part: &[u8], flush: Flush, width: usize, wire: &mut Vec<u8>) {
        if let Some(window) = self.window {
            while part.len() > window - self.run {
                let (now, later) = part.split_at(window - self.run);
                self.codec.write(now, Flush::Full, width, wire);
                self.run = 0;
                part = later;
            }
            self.run += part.len();
        }
        self.codec.write(part, flush, width, wire);
    }

    /// The payload of a message whose data arrives in `parts`.
    pub fn message(&mut self, parts: &[&[u8]], width: usize) -> Vec<u8> {
        let mut wire = Vec::new();
        let (last, parts) = match parts.split_last() {
            Some((last, parts)) => (*last, parts),
            None => (&[][..], parts),
        };
        for part in parts {
            self.write(part, Flush::None, width, &mut wire);
        }
        self.write(last, Flush::Sync, width, &mut wire);
        self.end(wire)
    }

    /// The payloads of a message with a flushed frame for each part. Its end is only known
    /// after the last part, so a frame without data follows.
    pub fn frames(&mut self, parts: &[&[u8]], width: usize) -> Vec<Vec<u8>> {
        let mut frames = Vec::new();
        for part in parts {
            let mut wire = Vec::new();
            self.write(part, Flush::Sync, width, &mut wire);
            frames.push(wire);
        }
        let mut wire = Vec::new();
        self.write(&[], Flush::Sync, width, &mut wire);
        frames.push(self.end(wire));
        frames
    }

    /// Turn the last output of a message into the payload of its last frame.
    fn end(&mut self, mut wire: Vec<u8>) -> Vec<u8> {
        if !self.takeover {
            self.codec.reset();
            self.run = 0;
        }
        if wire.is_empty() {
            // The codec had already flushed everything. Send a stored block without its lengths.
            return vec![0];
        }
        assert!(wire.ends_with(&TAIL), "no sync flush at the end");
        wire.truncate(wire.len() - TAIL.len());
        assert!(!wire.is_empty(), "the header of the last block is missing");
        wire
    }
}

/// The receiving half of a connection.
pub struct Receiver<D> {
    codec: D,
    takeover: bool,
}

impl<D: Decompressor> Receiver<D> {
    pub fn new(codec: D, takeover: bool) -> Self {
        Self { codec, takeover }
    }

    /// Decode the payloads of a message's frames, `step` bytes at a time.
    pub fn message<F: AsRef<[u8]>>(
        &mut self,
        frames: &[F],
        step: usize,
        width: usize,
    ) -> Result<Vec<u8>, String> {
        let mut out = Vec::new();
        for frame in frames.iter().map(AsRef::as_ref).chain([&TAIL[..]]) {
            for piece in frame.chunks(step) {
                self.codec.read(piece, width, &mut out)?;
            }
        }
        if !self.takeover {
            self.codec.reset();
        }
        Ok(out)
    }
}
