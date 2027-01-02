//! The level 9 wire format used by miniz_oxide 0.8.9. In particular, the
//! choice to store a block depends on the parser's live history and bit offset.

mod chain;
mod trees;

use alloc::{boxed::Box, vec::Vec};
use simd_adler32::Adler32;

use crate::common::{
    distance_index, pack_match, BitWriter, Histogram, LEN_SYM, MAX_MATCH, SYM_DIST, SYM_STRIDE,
    WINDOW,
};
use crate::{huff, Deflater, Flush, Progress};
use chain::Chain;

struct Block {
    tokens: Vec<u32>,
    counts: Histogram,
    bytes: usize,
    // Historical LZ buffer: one flag byte per eight tokens, one byte per
    // literal and three per match. We only need its size, not its layout.
    cost: usize,
}

impl Default for Block {
    fn default() -> Self {
        Self {
            tokens: Vec::new(),
            counts: [0; SYM_STRIDE],
            bytes: 0,
            cost: 1,
        }
    }
}

impl Block {
    fn clear(&mut self) {
        self.tokens.clear();
        self.counts.fill(0);
        self.bytes = 0;
        self.cost = 1;
    }

    fn literal(&mut self, byte: u8) {
        self.tokens.push(u32::from(byte));
        self.counts[usize::from(byte)] += 1;
        self.bytes += 1;
        self.cost += 1;
    }

    fn copy(&mut self, len: usize, distance: usize) {
        let symbol = distance_index(distance);
        self.tokens.push(pack_match(len, symbol, distance));
        self.counts[257 + usize::from(LEN_SYM[len])] += 1;
        self.counts[SYM_DIST + symbol] += 1;
        self.bytes += len;
        self.cost += 3;
    }

    fn full(&self) -> bool {
        let used = self.cost + self.tokens.len() / 8;
        used > 65536 - 8 || (self.bytes > 31 * 1024 && (used * 115) >> 7 >= self.bytes)
    }
}

#[derive(Default)]
struct Parser {
    chain: Chain,
    ahead: usize,
    // A short match reserves its first byte until we know if the next
    // position offers a strictly longer match. It can span a block boundary.
    saved: Option<(usize, usize)>,
    block: Block,
    bits: BitWriter,
}

impl Parser {
    fn reset(&mut self) {
        self.chain.reset();
        self.ahead = 0;
        self.saved = None;
        self.block.clear();
        self.bits = BitWriter::default();
    }

    fn step(&mut self) {
        let best = self.saved.map_or(2, |(len, _)| len);
        let (len, distance) = self.chain.find(self.ahead, best);
        if let Some((prev, back)) = self.saved.take() {
            if len == 0 {
                self.block.copy(prev, back);
                self.ahead -= prev - 1;
                return;
            }
            self.block.literal(self.chain.byte(self.ahead + 1));
        }
        if len >= 128 {
            self.block.copy(len, distance);
            self.ahead -= len;
        } else {
            if len == 0 {
                self.block.literal(self.chain.byte(self.ahead));
            } else {
                self.saved = Some((len, distance));
            }
            self.ahead -= 1;
        }
    }

    fn emit(&mut self, out: &mut Vec<u8>, last: bool) {
        let block = &mut self.block;
        self.bits.put(out, u64::from(last), 1);
        let before = (self.bits, out.len());
        block.counts[256] = 1;
        trees::emit(
            &mut self.bits,
            out,
            &block.tokens,
            &block.counts,
            block.bytes < 48,
        );
        // Compare complete bytes *after* BFINAL, ignoring the pending bits.
        // A stored block is possible only while the original bytes are live.
        let back = block.bytes + self.ahead + usize::from(self.saved.is_some());
        if block.bytes > 32 && out.len() - before.1 + 1 >= block.bytes && back <= WINDOW {
            self.bits = before.0;
            out.truncate(before.1);
            self.bits.put(out, 0, 2);
            self.bits.flush(out);
            let n = block.bytes as u16;
            out.extend_from_slice(&n.to_le_bytes());
            out.extend_from_slice(&(!n).to_le_bytes());
            self.chain.copy(out, back, block.bytes);
        }
        block.clear();
    }

    // Stop at the first automatic block cut so a streaming caller can drain
    // output before accepting more input. A cut never implies a final block.
    fn feed(&mut self, input: &[u8], flush: Flush, out: &mut Vec<u8>) -> (usize, bool) {
        let mut consumed = 0;
        while consumed < input.len() || (flush != Flush::None && self.ahead != 0) {
            let n = (MAX_MATCH - self.ahead).min(input.len() - consumed);
            self.chain.push(&input[consumed..consumed + n]);
            consumed += n;
            self.ahead += n;
            if self.ahead < MAX_MATCH && flush == Flush::None {
                break;
            }
            self.step();
            if self.block.full() {
                self.emit(out, false);
                return (consumed, true);
            }
        }
        if flush != Flush::None {
            self.emit(out, flush == Flush::Finish);
            if flush == Flush::Finish {
                self.bits.flush(out);
            } else {
                huff::emit_stored_multi(&mut self.bits, out, &[], 0, 0, false);
                if flush == Flush::Full {
                    self.chain.clear_history();
                }
            }
        }
        (consumed, false)
    }
}

/// A native streaming encoder for data whose identity depends on the level 9
/// bytes of miniz_oxide 0.8.9. With no intermediate flushes, input and output
/// chunk sizes do not affect the bytes. Buffers at most one encoded block.
pub struct MinizEncoder {
    parser: Box<Parser>,
    adler: Option<Adler32>,
    pending: Vec<u8>,
    sent: usize,
    started: bool,
    last: Flush,
}

impl MinizEncoder {
    /// Select raw DEFLATE (`false`) or zlib (`true`).
    pub fn new(zlib: bool) -> Self {
        let mut parser = Box::<Parser>::default();
        parser.reset();
        Self {
            parser,
            adler: zlib.then(Adler32::new),
            pending: Vec::new(),
            sent: 0,
            started: false,
            last: Flush::None,
        }
    }

    /// Start a new stream of the same format, discarding any pending output.
    pub fn reset(&mut self) {
        self.parser.reset();
        if let Some(adler) = &mut self.adler {
            adler.reset();
        }
        self.pending.clear();
        self.sent = 0;
        self.started = false;
        self.last = Flush::None;
    }

    /// Whether encoded bytes can be drained without more input.
    pub fn has_pending_output(&self) -> bool {
        self.sent < self.pending.len()
    }

    /// Advance by the returned counts and retry with the same flush when the
    /// output fills. As with [`crate::Encoder`], repeating a completed flush
    /// with empty input is a no-op. Like the 0.8.9 stream API, this encoder
    /// treats [`Flush::Partial`] as [`Flush::None`]. Use [`Flush::Sync`] to
    /// make all input decodable immediately.
    pub fn compress(&mut self, input: &[u8], output: &mut [u8], flush: Flush) -> Progress {
        let flush = match flush {
            Flush::Partial => Flush::None,
            other => other,
        };
        let mut p = Progress::default();
        while p.written < output.len() {
            if self.has_pending_output() {
                let n = (self.pending.len() - self.sent).min(output.len() - p.written);
                output[p.written..p.written + n]
                    .copy_from_slice(&self.pending[self.sent..self.sent + n]);
                self.sent += n;
                p.written += n;
                if !self.has_pending_output() {
                    self.pending.clear();
                    self.sent = 0;
                }
                continue;
            }
            let rest = &input[p.consumed..];
            if self.last == Flush::Finish
                || (rest.is_empty() && (flush == Flush::None || self.last == flush))
            {
                break;
            }
            if !self.started {
                if self.adler.is_some() {
                    self.pending.extend_from_slice(&Deflater::header(9));
                }
                self.started = true;
            }
            let (n, cut) = self.parser.feed(rest, flush, &mut self.pending);
            p.consumed += n;
            self.last = if cut { Flush::None } else { flush };
            if let Some(adler) = &mut self.adler {
                adler.write(&rest[..n]);
                if self.last == Flush::Finish {
                    self.pending
                        .extend_from_slice(&adler.finish().to_be_bytes());
                }
            }
        }
        p.done = self.last == Flush::Finish && !self.has_pending_output();
        p
    }
}
