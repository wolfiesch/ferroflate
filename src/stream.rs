use alloc::vec::Vec;

use crate::{common::BitWriter, gzip, huff, Deflater};
use crc32fast::Hasher;
use simd_adler32::Adler32;

/// Most new input to buffer.
const CHUNK: usize = 512 * 1024;
/// Most input to encode directly at once, except on a first `Finish`.
const DIRECT: usize = 2 * 1024 * 1024;

/// What to do after the last byte of the supplied input.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Flush {
    /// Buffer input until the next chunk is ready.
    None,
    /// Make the input decodable with an empty fixed block, without byte alignment.
    Partial,
    /// Make the input decodable and end on a byte boundary.
    Sync,
    /// Like Sync, and allow a fresh raw decoder to start at the following byte.
    Full,
    /// End the stream and write the zlib or gzip trailer when applicable.
    Finish,
}

/// Advance the caller's slices by these counts before calling again.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[must_use]
pub struct Progress {
    /// Input bytes accepted, including bytes buffered for a later block.
    pub consumed: usize,
    /// Output bytes delivered to this call's buffer.
    pub written: usize,
    /// The complete stream, including any trailer, has been delivered.
    pub done: bool,
}

/// What goes around the DEFLATE stream, with the state of its trailer.
enum Wrapper {
    None,
    Zlib(Adler32),
    /// The checksum, and the length modulo 2^32.
    Gzip(Hasher, u32),
}

// ZIP writers often construct a new encoder for each member. Move the buffers
// out of the slot while in use, so nested streams never share mutable state.
// Off by default: idle buffers hold memory that later allocations, such as the
// output of a ZIP reader, would otherwise reuse without new page faults.
#[cfg(feature = "std")]
type Buffers = (Deflater, Vec<u8>, Vec<u8>);

#[cfg(feature = "std")]
struct Cache {
    enabled: core::cell::Cell<bool>,
    buffers: core::cell::Cell<Option<Buffers>>,
}

#[cfg(feature = "std")]
std::thread_local! {
    static IDLE: Cache = const { Cache {
        enabled: core::cell::Cell::new(false),
        buffers: core::cell::Cell::new(None),
    } };
}

#[cfg(all(test, feature = "std"))]
#[test]
fn idle_capacity_is_local_bounded_and_releasable() {
    fn finish(n: usize) {
        let mut encoder = Encoder::new(false, 0);
        let mut out = alloc::vec![0; n + 1024];
        assert!(
            encoder
                .compress(&alloc::vec![1; n], &mut out, Flush::Finish)
                .done
        );
    }

    finish(4096);
    assert_eq!(Encoder::new(false, 0).pending.capacity(), 0);
    assert!(!Encoder::set_cache_enabled(true));
    finish(4096);
    std::thread::spawn(|| assert_eq!(Encoder::new(false, 0).pending.capacity(), 0))
        .join()
        .unwrap();
    let held = Encoder::new(false, 0);
    assert!(held.pending.capacity() >= 4096);
    assert_eq!(Encoder::new(false, 0).pending.capacity(), 0);
    finish(4096);
    assert!(Encoder::set_cache_enabled(false));
    assert!(!Encoder::set_cache_enabled(true));
    assert_eq!(Encoder::new(false, 0).pending.capacity(), 0);
    finish(2 * 1024 * 1024);
    assert_eq!(Encoder::new(false, 0).pending.capacity(), 0);
}

/// A streaming encoder. It buffers up to 512 KiB of new input, and encodes longer
/// slices in place, up to 2 MiB at a time. Each chunk and non-final flush retains
/// the most recent 32 KiB for matches, except for [`Flush::Full`]. Chunk sizes, and
/// so the exact output, depend on how the input and output are split into calls.
///
/// A first [`Flush::Finish`] with nonempty output space takes the whole input and
/// buffers the one-shot result. Drain it with empty input until [`Progress::done`].
/// To bound buffering, feed smaller pieces with [`Flush::None`] before finishing.
///
/// With `std`, a thread can keep the buffers of a finished encoder for the next
/// one. This is off by default. See `Encoder::set_cache_enabled`.
pub struct Encoder {
    deflater: Deflater,
    wrapper: Wrapper,
    level: u8,
    started: bool,
    last: Flush,
    bits: BitWriter,
    staged: Vec<u8>,
    pending: Vec<u8>,
    sent: usize,
}

#[cfg(feature = "std")]
impl Drop for Encoder {
    fn drop(&mut self) {
        if self.last != Flush::Finish || self.has_pending_output() || std::thread::panicking() {
            return;
        }
        let bytes = self.deflater.scratch.capacity_bytes()
            + self.staged.capacity()
            + self.pending.capacity();
        if bytes > 2 * 1024 * 1024 {
            return;
        }
        // Retain the planner's dirty range with its window. No history or
        // adaptive settings belong to the next stream.
        self.deflater.scratch.prefix = 0;
        self.deflater.scratch.learned = None;
        self.staged.clear();
        self.pending.clear();
        let _ = IDLE.try_with(|slot| {
            if slot.enabled.get() {
                slot.buffers.set(Some((
                    core::mem::take(&mut self.deflater),
                    core::mem::take(&mut self.staged),
                    core::mem::take(&mut self.pending),
                )));
            }
        });
    }
}

impl Encoder {
    /// Select raw DEFLATE (`false`) or zlib (`true`) and a level from 0 to 10.
    pub fn new(zlib: bool, level: u8) -> Self {
        Self::wrapped(
            match zlib {
                true => Wrapper::Zlib(Adler32::new()),
                false => Wrapper::None,
            },
            level,
        )
    }

    /// Select gzip, with a header without a name or time, and a level from 0 to 10.
    pub fn gzip(level: u8) -> Self {
        Self::wrapped(Wrapper::Gzip(Hasher::new(), 0), level)
    }

    /// Enable or disable buffer reuse between encoders on this thread and
    /// return the previous setting. Disabled by default. When enabled, dropping
    /// a finished encoder can keep up to 2 MiB of its buffers for the next one.
    ///
    /// Enable it on threads that mostly compress. Idle buffers hold memory that
    /// other allocations could reuse, so reading archives on the same thread can
    /// become slower. Disabling frees any idle buffers immediately. Live encoders
    /// are unaffected. Buffers can contain earlier input and are not wiped on
    /// release.
    #[cfg(feature = "std")]
    pub fn set_cache_enabled(enabled: bool) -> bool {
        IDLE.try_with(|slot| {
            let previous = slot.enabled.replace(enabled);
            if !enabled {
                slot.buffers.set(None);
            }
            previous
        })
        .unwrap_or(false)
    }

    fn wrapped(wrapper: Wrapper, level: u8) -> Self {
        #[cfg(feature = "std")]
        let (deflater, staged, pending) = IDLE
            .try_with(|slot| slot.buffers.take())
            .unwrap_or(None)
            .unwrap_or_default();
        #[cfg(not(feature = "std"))]
        let (deflater, staged, pending) = Default::default();
        Self {
            deflater,
            wrapper,
            level: level.min(10),
            started: false,
            last: Flush::None,
            bits: BitWriter::default(),
            staged,
            pending,
            sent: 0,
        }
    }

    /// Start another stream with the same format and level, retaining allocations.
    pub fn reset(&mut self) {
        self.started = false;
        self.last = Flush::None;
        match &mut self.wrapper {
            Wrapper::None => {}
            Wrapper::Zlib(adler) => adler.reset(),
            Wrapper::Gzip(crc, len) => {
                crc.reset();
                *len = 0;
            }
        }
        self.bits = BitWriter::default();
        self.staged.clear();
        self.deflater.scratch.prefix = 0;
        // A short first flush can establish a prefix without learning a new key length.
        self.deflater.scratch.learned = None;
        self.pending.clear();
        self.sent = 0;
    }

    /// Change the level for input not yet encoded, including buffered input.
    pub fn set_level(&mut self, level: u8) {
        self.level = level.min(10);
        self.deflater.scratch.learned = None;
    }

    /// Whether encoded bytes can be drained without any more input.
    pub fn has_pending_output(&self) -> bool {
        self.sent < self.pending.len()
    }

    /// Consume input and deliver output. On a full output buffer, pass the
    /// unconsumed suffix and the same flush again. Repeating a completed flush
    /// with empty input does not append a second marker, unless a call with
    /// `None` came in between, as in zlib. A zero-length output buffer leaves
    /// the stream unchanged. After `Finish`, call until `done`.
    pub fn compress(&mut self, input: &[u8], output: &mut [u8], flush: Flush) -> Progress {
        let mut p = Progress::default();
        if flush == Flush::None
            && input.is_empty()
            && !output.is_empty()
            && self.last != Flush::Finish
        {
            self.last = Flush::None;
        }
        while p.written < output.len() {
            if self.has_pending_output() {
                let n = (self.pending.len() - self.sent).min(output.len() - p.written);
                output[p.written..p.written + n]
                    .copy_from_slice(&self.pending[self.sent..self.sent + n]);
                self.sent += n;
                p.written += n;
                if self.has_pending_output() {
                    break;
                }
                self.pending.clear();
                self.sent = 0;
                continue;
            }
            let rest = &input[p.consumed..];
            if self.last == Flush::Finish
                || (rest.is_empty() && (flush == Flush::None || self.last == flush))
            {
                break;
            }
            let direct_finish = !self.started && flush == Flush::Finish;
            if !self.started {
                match self.wrapper {
                    Wrapper::None => {}
                    Wrapper::Zlib(_) => self
                        .pending
                        .extend_from_slice(&Deflater::header(self.level)),
                    Wrapper::Gzip(..) => self.pending.extend_from_slice(&gzip::header(self.level)),
                }
                self.started = true;
            }
            let prefix = self.deflater.scratch.prefix;
            // The history is the last `prefix` bytes consumed. Once this call has consumed that
            // many, a long input can be encoded where it is, without copying it.
            let from = p.consumed;
            let direct = self.staged.len() == prefix
                && from >= prefix
                && (rest.len() >= CHUNK || flush != Flush::None);
            let take = if direct_finish {
                rest.len()
            } else if direct {
                rest.len().min(DIRECT)
            } else {
                rest.len().min(CHUNK - (self.staged.len() - prefix))
            };
            p.consumed += take;
            self.last = if take == rest.len() {
                flush
            } else {
                Flush::None
            };
            if direct {
                let bytes = &input[from - prefix..p.consumed];
                self.encode(bytes);
                let keep = self.keep(bytes.len());
                self.staged.clear();
                self.staged.extend_from_slice(&bytes[bytes.len() - keep..]);
                self.deflater.scratch.prefix = keep;
            } else {
                self.staged.extend_from_slice(&rest[..take]);
                if self.staged.len() == prefix + CHUNK || self.last != Flush::None {
                    let mut staged = core::mem::take(&mut self.staged);
                    self.encode(&staged);
                    let keep = self.keep(staged.len());
                    let start = staged.len() - keep;
                    staged.copy_within(start.., 0);
                    staged.truncate(keep);
                    self.staged = staged;
                    self.deflater.scratch.prefix = keep;
                }
            }
        }
        p.done = self.last == Flush::Finish && !self.has_pending_output();
        p
    }

    fn keep(&self, len: usize) -> usize {
        match self.last {
            Flush::Finish | Flush::Full => 0,
            _ => len.min(crate::common::WINDOW),
        }
    }

    fn encode(&mut self, bytes: &[u8]) {
        let w = &mut self.bits;
        let out = &mut self.pending;
        w.more = self.last != Flush::Finish;
        let start = self.deflater.scratch.prefix;
        match &mut self.wrapper {
            Wrapper::None => {}
            Wrapper::Zlib(adler) => adler.write(&bytes[start..]),
            Wrapper::Gzip(crc, len) => {
                crc.update(&bytes[start..]);
                *len = len.wrapping_add((bytes.len() - start) as u32);
            }
        }
        if bytes.len() > start || !w.more {
            self.deflater.blocks(w, bytes, self.level, out);
        }
        match self.last {
            Flush::None => {}
            // BFINAL=0, BTYPE=01, then the seven-bit fixed end-of-block code.
            Flush::Partial => w.put(out, 2, 10),
            Flush::Sync | Flush::Full => huff::emit_stored_multi(w, out, &[], 0, 0, false),
            Flush::Finish => {
                w.flush(out);
                match &self.wrapper {
                    Wrapper::None => {}
                    Wrapper::Zlib(adler) => out.extend_from_slice(&adler.finish().to_be_bytes()),
                    Wrapper::Gzip(crc, len) => {
                        out.extend_from_slice(&gzip::trailer(crc.clone().finalize(), *len));
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::common::WINDOW;

    #[test]
    fn feeding_before_finish_keeps_buffers_bounded() {
        // Noise, so the output is as long as the input.
        let mut state = 7u32;
        let input: Vec<u8> = (0..4 * DIRECT + 1000)
            .map(|_| {
                state = state.wrapping_mul(1664525).wrapping_add(1013904223);
                (state >> 24) as u8
            })
            .collect();
        for level in [0, 1, 3, 6, 9] {
            let mut encoder = Encoder::gzip(level);
            let mut rest = &input[..];
            loop {
                let flush = if rest.is_empty() {
                    Flush::Finish
                } else {
                    Flush::None
                };
                let p = encoder.compress(rest, &mut [0; 65_536], flush);
                rest = &rest[p.consumed..];
                // A `Vec` can double its capacity when it grows.
                assert!(encoder.pending.capacity() <= 2 * (DIRECT + DIRECT / 1000));
                assert!(encoder.staged.capacity() <= DIRECT + WINDOW);
                if p.done {
                    break;
                }
            }
            assert!(rest.is_empty());
        }
    }
}
