# DEFLATE engine benchmark

Compares twelve DEFLATE engines from Rust on 120 public files.

```
python3 bench.py
```

You need Python 3.9, Rust 1.95, git, curl, a C compiler and CMake. The first run downloads about 260 MB of files and checks each one against its SHA-256. Five rounds are the default; `--rounds 15` gives steadier numbers. If you stop a run, continue it with `--resume results/NAME`.

## Check compatibility without running benchmarks

From `bench/`, run `downstream/check.sh` to compare ferroflate and miniz_oxide using the same patched flate2. It prepares `flate2/` if needed. Pass `zlib-rs` or `sirocco` to check those engines too.

- **maybenot 2.2.2:** `Machine::name()` depends on the compressed bytes. Run `downstream/check.sh ferroflate-miniz-zlib9` to check historical names against the native `miniz-compat` encoder. The patched flate2 routes only level 9 zlib writes to it. Other levels, raw DEFLATE and gzip keep the usual encoder.
- **yawc:** use ferroflate 0.2.4 or later with yawc 0.6.1. Earlier ferroflate versions return an error there when an empty message follows another message with context takeover. yawc 0.5.0 never returns in that case, with any engine that, like zlib, writes no second marker for a repeated sync flush. Update yawc, or send a single zero byte for an empty message at a byte boundary, as the test shows.

For WebSocket `permessage-deflate`, run `cargo test --locked --release --manifest-path websocket/Cargo.toml` against C zlib. After preparing `flate2/`, repeat with `websocket/adapter/Cargo.toml` for the adapter. These checks cover both directions, with and without context takeover. The encoder can use the full 32 KiB window. Don't negotiate a smaller outgoing window unless you also limit the history.

## Compare two ferroflate checkouts

From `bench/` in a POSIX shell, point the last argument at a directory of input files:

```sh
python3 compare.py ../../baseline .. corpus/silesia --level 6 --rounds 6 --reps 3
```

Replace `../../baseline` with the other checkout. The driver snapshots both trees including
uncommitted library edits, uses the same locked benchmark dependencies and builds each in a
fresh release target directory. It reads regular files directly in the input directory,
skipping symlinks. Use trusted local trees and a quiet machine. On Linux `BENCH_CPU` pins
each probe to one CPU.

`results/compare-*/comparison.tsv` has one row per file and mode. `summary.txt` lists the
largest changes. Positive deltas mean more bytes, time or memory. `--fail-on-regression`
exits 1 for any increase in compressed size, allocation count, peak or retained heap, or
a slowdown outside the control band. A failed measurement exits 2. Use `--out` to name a
new results directory. Keep the raw samples, environment, binaries and completion record
together. Incomplete runs are not scored.

- The probe times in-memory zlib compression, including checksums. Fresh calls replace the
  encoder and output vector. Reused calls repeat the same input with a cleared vector
  and the same encoder. Each mode starts with one warmup, recorded separately
  and excluded from scoring.
  These are warm-process measurements, not application startup times.
- Each six rounds use all orders of the baseline, candidate and another invocation of
  the **same baseline binary**. Time change is the median paired log ratio converted to
  a percentage. A direction must beat both baseline runs by more than the largest
  absolute control log ratio in a majority of rounds. `unclear` is not proof of parity.
- Separate instrumented binaries count allocations and peak live heap bytes for one call.
  Peak includes previously retained encoder and output capacity. Retained bytes are live
  after the call, excluding the input, stack and process overhead. The allocator counts
  a reallocation as a new allocation with both buffers briefly live. Python zlib checks
  the output, and the timed binaries must agree on length and fingerprint with
  the memory probe.

### Decoding

Add `--decode` to compare `inflate::Inflater` on the same original, uncompressed files:

```sh
python3 compare.py ../../baseline .. corpus/silesia --decode
python3 compare.py ../../baseline .. small-files --decode --raw --input-size 16 --output-size 4096 --reps 20000
```

`--output-size N` gives every call room for exactly N bytes, even when less output is left.
The default, 0, offers room for exactly the whole output at once. `--input-size N` feeds the
stream in pieces of N bytes: each call gets what is left of the current piece, and the next
piece only once that is consumed. The default, 0, offers all remaining input on every call.

- Before any build, Python zlib compresses each file once at `--level` (0 to 9), as zlib or
  with `--raw` as raw DEFLATE, and checks that it can restore the file. Both checkouts decode
  those bytes. `environment.json` has the zlib version, level, format and the size and
  SHA-256 of every stream.
- Fresh calls time a new inflater, decoding and dropping the previous inflater. Reused calls
  time `reset` and decoding with the same inflater. Files run one after another in one
  process, with `--reps` passes each over buffers loaded beforehand. The calling loop and its
  checks are timed too, which matters most with sizes of a few bytes.
- `shortest_sample_ns` is the shortest timing of a file and mode in any round, over all its
  reps. The summary counts those under 1 ms. Run small files separately with more reps.
- The caller's output buffer is allocated once per file, outside the timed and counted
  parts. It holds the whole output plus N spare bytes, and calls write to successive places
  in it. `caller_buffer_bytes` and `call_output_bytes` give both sizes. `input_bytes` is the
  stream's size and `output_bytes` the original's. The allocation, peak
  and retained columns cover only the inflater's heap, and `inline` is the size of the
  `Inflater` value itself. An increase in any of them counts as a regression.
- Python compares the decoded files with the originals byte for byte. The buffer is spoiled
  between checked passes, so stale output cannot pass. Every pass must consume the whole
  stream, write the exact length and make progress on each call. The allocation probe also
  makes an untimed pass that offers no input while `can_read_without_input` is true, withholds
  the last byte, and puts unrelated bytes after the stream, which must be left unread. A
  failed check or a process over 120 seconds ends the run with exit code 2.

## Trailer replay

This is a separate benchmark from `bench.py`. To recalculate the [trailer table](../EVIDENCE-0.2.4.md#five-engine-replay) from [the recording](five-engine-0.2.4.json) without downloading or building anything, run this from the repository root (bash or zsh, Python 3.9 or newer):

```sh
python3 bench/replay.py --recorded
```

To run all five engines yourself on Linux or macOS, install Git, curl, a C compiler and Rust with Cargo (the recording used Rust 1.99.0). Close other programs, then run:

```sh
python3 bench/replay.py
```

This downloads only the Silesia corpus, the pinned flate2 revisions and the locked crates. It uses the published ferroflate 0.2.4 crate with the proposed adapter, not your checkout of the library. Add `--version 0.2.3` to any replay command to use the [0.2.3 recording](five-engine.json) and crate instead. No patch is applied to your checkout. On Linux, set `BENCH_CPU` to an available CPU number to pin the timed processes with `taskset`.

Each engine gets one turn in each position across five rounds. Each process compresses all twelve files twice in memory at level 6 using raw DEFLATE. Only the second pass counts. The runner checks that Python's zlib decodes every timed stream to the original bytes with no trailing data, then compares sizes and SHA-256 hashes with the recording. A different output stops the comparison, even if it decodes correctly.

The table reports the median of five whole-pass times per engine, not the sum of per-file medians. Raw timings, checksums and build details go under `bench/results/`. The original run used CPU 7 on a Ryzen 5 3600 under WSL2 with idle and load checks. The portable runner records the load but does not enforce those machine-specific conditions. Expect times and possibly rankings to differ.

### Similar output sizes

Add `--matched-size` to either command to compare ferroflate levels 6 and 7 with libdeflate levels 4, 5, 6 and 8:

```sh
python3 bench/replay.py --matched-size --recorded
python3 bench/replay.py --matched-size
```

This uses six rounds instead of five and applies [a patch](level.patch) to a temporary copy of the harness so it can read the level from the environment. Everything else works as described above. See [the results](../EVIDENCE-0.2.4.md#libdeflate-at-similar-output-sizes) and [the recording](matched-size-0.2.4.json).

## Original benchmark

### Engines

| Engine | Language | Through flate2 |
|---|---|---|
| miniz_oxide | Rust | yes, its default |
| ferroflate | Rust | yes, with `flate2.patch` |
| sirocco | Rust | yes |
| zlib-rs | Rust | yes |
| zlib-ng | C | yes |
| deflate-turbo | Rust | no |
| zune-inflate | Rust | no. Needs the whole input to compress, and always returns a new buffer, so its times include allocating one |
| zenflate | Rust | no. Runs at its libdeflate levels, because its own scale goes from 0 to 200 |
| zflate | Rust | no. Needs the whole input and the whole output in memory |
| giong-flate | Rust | no |
| fdeflate | Rust | no. Compresses at one fast level made for PNG data |
| libdeflate | C | no. Needs the whole input and the whole output in memory |

### Tests

`apps` runs the `png`, `zip` and `tar` crates on flate2, with one engine per build. The files are PNG images, Python wheels, Office documents and packages from crates.io.

`engines` compresses and decompresses the Silesia files in memory, both whole and cut into pieces of 256 bytes to 64 KiB. Each piece gets a new compressor or decompressor. It uses flate2's `Compress` and `Decompress`, and calls the engines that flate2 cannot use directly. Those are not in `apps`.

### How it measures

- Each process times one engine. The order of the engines rotates every round.
- Every result is the median over the rounds. The tables give the geometric mean over the files and the total time, because one large file can dominate a total.
- In the first round, Python checks that packages, deflated ZIP members and whole Silesia files round-trip. For PNGs it compares hashes of the decompressed filtered rows across engines. The Rust harness checks compressed Silesia pieces with miniz_oxide in every round.
- `samples.tsv` holds every timing, `builds.jsonl` the exact crate versions and `environment.json` the machine and the hash of every source file.

Close other programs first. On Linux, `BENCH_CPU=3 python3 bench.py` keeps the timed processes on one CPU. Results within about 2% of each other can change order with the next compiler version.
