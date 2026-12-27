//! Driver for compare.py. Time and count allocations in separate release binaries.
#![forbid(unsafe_code)]

use ferroflate::Deflater;
use std::hash::{DefaultHasher, Hasher};
use std::hint::black_box;
use std::path::Path;

#[derive(Default)]
struct State {
    encoder: Deflater,
    output: Vec<u8>,
}

impl State {
    fn encode(&mut self, data: &[u8], level: u8) {
        self.output.clear();
        self.encoder.zlib(black_box(data), level, &mut self.output);
        black_box(&self.output);
    }
}

fn fingerprint(wire: &[u8]) -> u64 {
    let mut hash = DefaultHasher::new();
    hash.write(wire);
    hash.finish()
}

#[cfg(not(feature = "allocation-counter"))]
fn probe(data: &[u8], level: u8, reps: usize, id: usize) {
    use std::time::Instant;

    for mode in ["fresh", "reuse"] {
        let mut state = State::default();
        let start = Instant::now();
        state.encode(data, level);
        let warmup = start.elapsed().as_nanos();
        let bytes = state.output.len();
        let hash = fingerprint(&state.output);
        let start = Instant::now();
        for _ in 0..reps {
            if mode == "fresh" {
                state = State::default();
            }
            state.encode(data, level);
        }
        let elapsed = start.elapsed().as_nanos();
        assert_eq!(fingerprint(&state.output), hash);
        println!("{id}\t{mode}\t{bytes}\t{hash}\t{warmup}\t{elapsed}");
    }
}

#[cfg(feature = "allocation-counter")]
fn probe(data: &[u8], level: u8, _: usize, id: usize) {
    use allocation_counter::measure;

    // The second call starts with the first call's retained tables and output capacity.
    let mut fresh = None;
    let first = measure(|| {
        let mut state = State::default();
        state.encode(data, level);
        fresh = Some(state);
    });
    let mut state = fresh.unwrap();
    let hash = fingerprint(&state.output);
    let second = measure(|| state.encode(data, level));
    assert_eq!(fingerprint(&state.output), hash);
    std::fs::write(id.to_string(), &state.output).unwrap();
    for (mode, start, info) in [("fresh", 0, first), ("reuse", first.bytes_current, second)] {
        let count = info.count_total;
        let peak = u64::try_from(start).unwrap() + info.bytes_max;
        let retained = start + info.bytes_current;
        let bytes = state.output.len();
        println!("{id}\t{mode}\t{bytes}\t{hash}\t{count}\t{peak}\t{retained}");
    }
}

fn main() {
    let mut args = std::env::args().skip(1);
    let level = args.next().unwrap().parse().unwrap();
    let reps = args.next().unwrap().parse().unwrap();
    let files = args.next().unwrap().parse().unwrap();
    for id in 0..files {
        let data = std::fs::read(Path::new("../inputs").join(id.to_string())).unwrap();
        probe(&data, level, reps, id);
    }
}
