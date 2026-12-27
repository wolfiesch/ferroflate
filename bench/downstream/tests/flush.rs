//! yawc 0.5.0 ends each WebSocket message by repeating `Sync` until its output ends
//! with the marker. An empty message has nothing to compress, so it only repeats the
//! `Sync` that ended the message before. miniz_oxide writes another marker for that.
//! zlib and ferroflate write nothing, because that flush is already complete, and
//! yawc never returns. The fix belongs in the caller.

use flate2::{Compress, Compression, Decompress, FlushCompress, FlushDecompress};

const MARKER: [u8; 4] = [0, 0, 255, 255];

#[derive(Debug, PartialEq)]
struct NoProgress;

/// yawc's `Deflate`, with two changes that make every call return.
struct Messages {
    compress: Compress,
    room: usize,
    /// The stream is new, or its last message ended with the marker.
    aligned: bool,
}

impl Messages {
    fn new(level: u32, room: usize) -> Self {
        Self {
            compress: Compress::new(Compression::new(level), false),
            room,
            aligned: true,
        }
    }

    fn reset(&mut self) {
        self.compress.reset();
        self.aligned = true;
    }

    /// One compressor call. Making no progress is an error, not a reason to try again.
    fn step(
        &mut self,
        input: &[u8],
        out: &mut Vec<u8>,
        flush: FlushCompress,
    ) -> Result<usize, NoProgress> {
        let mut buf = vec![0; self.room];
        let before = (self.compress.total_in(), self.compress.total_out());
        self.compress.compress(input, &mut buf, flush).unwrap();
        let read = (self.compress.total_in() - before.0) as usize;
        let written = (self.compress.total_out() - before.1) as usize;
        out.extend_from_slice(&buf[..written]);
        if read == 0 && written == 0 {
            return Err(NoProgress);
        }
        Ok(read)
    }

    /// yawc's loop as it is, except that `step` can fail.
    fn stock(&mut self, mut input: &[u8], last: bool) -> Result<Vec<u8>, NoProgress> {
        let mut out = Vec::new();
        while !input.is_empty() {
            self.aligned = false;
            let read = self.step(input, &mut out, FlushCompress::Partial)?;
            input = &input[read..];
        }
        if last {
            // Always flush once, because compressed data can end like the marker.
            loop {
                self.step(&[], &mut out, FlushCompress::Sync)?;
                if out.ends_with(&MARKER) {
                    break;
                }
            }
            out.truncate(out.len() - MARKER.len());
            self.aligned = true;
        }
        Ok(out)
    }

    /// With the fix. RFC 7692 section 7.2.3.6 lets an empty message be a single zero
    /// byte: the receiver adds the marker, which completes an empty stored block. That
    /// needs a byte boundary, so not after a fragment that only used `Partial`.
    fn message(&mut self, input: &[u8], last: bool) -> Result<Vec<u8>, NoProgress> {
        if input.is_empty() && last && self.aligned {
            return Ok(vec![0]);
        }
        self.stock(input, last)
    }
}

/// Decodes one message as a receiver does, after adding the marker back.
fn receive(d: &mut Decompress, payload: &[u8]) -> Vec<u8> {
    let input = [payload, &MARKER].concat();
    let mut out = Vec::with_capacity(8192);
    let before = d.total_in();
    d.decompress_vec(&input, &mut out, FlushDecompress::Sync)
        .unwrap();
    assert_eq!((d.total_in() - before) as usize, input.len());
    out
}

/// Bytes that do not compress on their own.
fn noise(len: usize) -> Vec<u8> {
    let mut x = 0x5eed_beef_u32;
    let mut next = || {
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        (x >> 24) as u8
    };
    (0..len).map(|_| next()).collect()
}

#[test]
fn fixed_caller_sends_empty_messages_on_every_engine() {
    let long = noise(1800);
    // Each message is a list of fragments.
    let messages: [&[&[u8]]; 8] = [
        &[b""],
        &[&long],
        &[b""],
        &[b""],
        &[b"y"],
        &[b"frag", b"ment", b""],
        &[b"", b""],
        &[&long],
    ];
    for level in 0..=9 {
        for room in [16, 1024] {
            let mut c = Messages::new(level, room);
            let mut d = Decompress::new(false);
            for round in 0..2 {
                for (i, fragments) in messages.iter().enumerate() {
                    let case = format!("level {level} room {room} round {round} message {i}");
                    let mut payload = Vec::new();
                    for (j, text) in fragments.iter().enumerate() {
                        let last = j + 1 == fragments.len();
                        payload.extend(c.message(text, last).expect(&case));
                    }
                    assert!(receive(&mut d, &payload) == fragments.concat(), "{case}");
                    // Empty messages must not cost the history.
                    if i == 7 && level > 0 {
                        assert!(payload.len() < 200, "{case}: {} bytes", payload.len());
                    }
                }
                c.reset();
                d.reset(false);
            }
        }
    }
}

/// The smallest input that makes yawc 0.5.0 spin: "x", then an empty message.
/// Compressing something else or resetting in between avoids it on every engine.
#[test]
fn stock_caller_stalls_unless_the_engine_repeats_the_marker() {
    let mut c = Messages::new(5, 1024);
    c.stock(b"x", true).unwrap();
    c.stock(b"y", true).unwrap();
    c.reset();
    c.stock(b"", true).unwrap();
    c.reset();
    c.stock(b"x", true).unwrap();
    let empty = c.stock(b"", true);
    println!("stock empty message: {empty:02x?}");
    // A completed flush writes nothing more, so a loop that drains a flush can stop.
    #[cfg(feature = "ferroflate")]
    assert_eq!(empty, Err(NoProgress));
}
