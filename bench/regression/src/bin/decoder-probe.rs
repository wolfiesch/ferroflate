//! Decoder driver for compare.py. Time and count allocations in separate release binaries.
#![forbid(unsafe_code)]

use ferroflate::inflate::Inflater;
use std::hash::{DefaultHasher, Hasher};
use std::hint::black_box;
use std::path::Path;

/// A stream and the caller's output buffer. The probe knows the original's length but not
/// its content, which compare.py checks.
struct Case {
    zlib: bool,
    wire: Vec<u8>,
    len: usize,
    /// The input arrives in pieces of this many bytes, or all at once if 0. A call is offered
    /// what is left of the current piece.
    feed: usize,
    /// The most output room per call, or 0 to offer exactly `len` bytes at once.
    step: usize,
    /// Never counted as decoder memory. Has `step` spare bytes, so every call gets full room.
    output: Vec<u8>,
}

impl Case {
    fn new(id: usize, zlib: bool, feed: usize, step: usize) -> Self {
        let name = id.to_string();
        let wire = std::fs::read(Path::new("../streams").join(&name)).unwrap();
        let len = std::fs::metadata(Path::new("../inputs").join(&name)).unwrap();
        let len = usize::try_from(len.len()).unwrap();
        let output = vec![0; len + step];
        Self {
            zlib,
            wire,
            len,
            feed,
            step,
            output,
        }
    }

    /// The end of the piece that follows `until`.
    #[inline(always)]
    fn refill(&self, until: usize, limit: usize) -> usize {
        if self.feed == 0 {
            limit
        } else {
            limit.min(until.saturating_add(self.feed))
        }
    }

    /// One call, checked against the totals before it. Return the new totals and completion.
    #[inline(always)]
    fn call(
        &mut self,
        inflater: &mut Inflater,
        input: &[u8],
        (taken, at): (usize, usize),
    ) -> ((usize, usize), bool) {
        let end = if self.step == 0 {
            self.len
        } else {
            at + self.step
        };
        let done = inflater
            .decompress(input, &mut self.output[at..end])
            .unwrap();
        let totals = (inflater.total_in() as usize, inflater.total_out() as usize);
        assert!(
            (taken..=taken + input.len()).contains(&totals.0)
                && (at..=end.min(self.len)).contains(&totals.1),
            "totals went from {taken}, {at} to {totals:?}"
        );
        (totals, done)
    }

    /// Decode the whole stream. Stop at the first call without progress.
    fn decode(&mut self, inflater: &mut Inflater) {
        let wire = std::mem::take(&mut self.wire);
        let input = black_box(&wire[..]);
        let (mut until, mut totals) = (0, (0, 0));
        loop {
            if totals.0 == until {
                until = self.refill(until, input.len());
            }
            let (next, done) = self.call(inflater, &input[totals.0..until], totals);
            if done {
                assert_eq!(next, (wire.len(), self.len), "stopped early");
                break;
            }
            assert_ne!(next, totals, "no progress");
            totals = next;
        }
        black_box(&self.output);
        self.wire = wire;
    }

    fn fingerprint(&self) -> u64 {
        let mut hash = DefaultHasher::new();
        hash.write(&self.output[..self.len]);
        hash.finish()
    }

    /// Make every byte wrong, so that output left from an earlier pass cannot match.
    fn spoil(&mut self) {
        for byte in &mut self.output {
            *byte = !*byte;
        }
    }
}

#[cfg(not(feature = "allocation-counter"))]
fn probe(mut case: Case, reps: usize, id: usize) {
    use std::time::Instant;

    for mode in ["fresh", "reuse"] {
        case.spoil();
        let start = Instant::now();
        let mut inflater = Inflater::new(case.zlib);
        case.decode(&mut inflater);
        let warmup = start.elapsed().as_nanos();
        let hash = case.fingerprint();
        case.spoil();
        let start = Instant::now();
        for _ in 0..reps {
            if mode == "fresh" {
                inflater = Inflater::new(case.zlib);
            } else {
                inflater.reset(case.zlib);
            }
            case.decode(&mut inflater);
        }
        let elapsed = start.elapsed().as_nanos();
        assert_eq!(case.fingerprint(), hash);
        println!("{id}\t{mode}\t{}\t{hash}\t{warmup}\t{elapsed}", case.len);
    }
}

#[cfg(feature = "allocation-counter")]
impl Case {
    /// Read as from a socket: ask for input only when the decoder has nothing left to give,
    /// withhold the last byte until then, and follow the stream with unrelated bytes.
    fn audit(&mut self, inflater: &mut Inflater) {
        let mut wire = self.wire.clone();
        wire.extend([0x78; 8]);
        let mut limit = self.wire.len() - 1;
        let (mut until, mut totals) = (0, (0, 0));
        loop {
            let ready = inflater.can_read_without_input();
            if !ready && totals.0 == until {
                until = self.refill(until, limit);
            }
            let end = if ready { totals.0 } else { until };
            let starved = !ready && end == totals.0;
            let (next, done) = self.call(inflater, &wire[totals.0..end], totals);
            // A reader would have waited for input here, or given up at the end of a file.
            assert!(!starved || (next, done) == (totals, false), "hid output");
            if done {
                assert_eq!(next, (self.wire.len(), self.len), "stopped early");
                break;
            }
            assert!(starved || next != totals, "no progress");
            assert!(
                next.0 < self.wire.len() || inflater.can_read_without_input(),
                "wants input past the end"
            );
            if starved {
                // Only the checksum is missing from zlib. Raw streams may lack output too.
                assert!(!self.zlib || next.1 == self.len, "output held back");
                limit = wire.len();
            }
            totals = next;
        }
        let end = (self.wire.len(), self.len);
        assert!(inflater.can_read_without_input());
        assert_eq!(self.call(inflater, &wire[end.0..], end), (end, true));
    }
}

#[cfg(feature = "allocation-counter")]
fn probe(mut case: Case, _: usize, id: usize) {
    use allocation_counter::measure;

    // The second call starts with the scratch the first call left in the inflater.
    let mut fresh = None;
    case.spoil();
    let first = measure(|| {
        let mut inflater = Inflater::new(case.zlib);
        case.decode(&mut inflater);
        fresh = Some(inflater);
    });
    let mut inflater = fresh.unwrap();
    let hash = case.fingerprint();
    case.spoil();
    let second = measure(|| {
        inflater.reset(case.zlib);
        case.decode(&mut inflater);
    });
    assert_eq!(case.fingerprint(), hash);
    std::fs::write(id.to_string(), &case.output[..case.len]).unwrap();
    for mut inflater in [Inflater::new(case.zlib), inflater] {
        inflater.reset(case.zlib);
        case.spoil();
        case.audit(&mut inflater);
        assert_eq!(case.fingerprint(), hash);
    }
    let inline = std::mem::size_of::<Inflater>();
    for (mode, start, info) in [("fresh", 0, first), ("reuse", first.bytes_current, second)] {
        let count = info.count_total;
        let peak = u64::try_from(start).unwrap() + info.bytes_max;
        let retained = start + info.bytes_current;
        let bytes = case.len;
        println!("{id}\t{mode}\t{bytes}\t{hash}\t{count}\t{peak}\t{retained}\t{inline}");
    }
}

fn main() {
    let mut args = std::env::args().skip(1);
    let zlib = args.next().unwrap() == "zlib";
    let feed = args.next().unwrap().parse().unwrap();
    let step = args.next().unwrap().parse().unwrap();
    let reps = args.next().unwrap().parse().unwrap();
    let files = args.next().unwrap().parse().unwrap();
    for id in 0..files {
        probe(Case::new(id, zlib, feed, step), reps, id);
    }
}
