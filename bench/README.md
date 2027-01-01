# DEFLATE engine benchmark

Compares twelve DEFLATE engines from Rust on 120 public files.

```
python3 bench.py
```

You need Python 3.9, Rust 1.95, git, curl, a C compiler and CMake. The first run downloads about 260 MB of files and checks each one against its SHA-256. Five rounds are the default; `--rounds 15` gives steadier numbers. If you stop a run, continue it with `--resume results/NAME`.

## Trailer replay

This is a separate benchmark from `bench.py`. To recalculate the [trailer table](../EVIDENCE-0.2.3.md#five-engine-replay) from [the recording](five-engine.json) without downloading or building anything, run this from the repository root (bash or zsh, Python 3.9 or newer):

```sh
python3 bench/replay.py --recorded
```

To run all five engines yourself on Linux or macOS, install Git, curl, a C compiler and Rust with Cargo (the recording used Rust 1.99.0). Close other programs, then run:

```sh
python3 bench/replay.py
```

This downloads only the Silesia corpus, the pinned flate2 revisions and the locked crates. It uses the published ferroflate 0.2.3 crate with the proposed adapter, not your checkout of the library. No patch is applied to your checkout. On Linux, set `BENCH_CPU` to an available CPU number to pin the timed processes with `taskset`.

Each engine gets one turn in each position across five rounds. Each process compresses all twelve files twice in memory at level 6 using raw DEFLATE. Only the second pass counts. The runner checks that Python's zlib decodes every timed stream to the original bytes with no trailing data, then compares sizes and SHA-256 hashes with the recording. A different output stops the comparison, even if it decodes correctly.

The table reports the median of five whole-pass times per engine, not the sum of per-file medians. Raw timings, checksums and build details go under `bench/results/`. The original run used CPU 7 on a Ryzen 5 3600 under WSL2 with idle and load checks. The portable runner records the load but does not enforce those machine-specific conditions. Expect times and possibly rankings to differ.

### Similar output sizes

Add `--matched-size` to either command to compare ferroflate levels 6 and 7 with libdeflate levels 4, 5, 6 and 8:

```sh
python3 bench/replay.py --matched-size --recorded
python3 bench/replay.py --matched-size
```

This uses six rounds instead of five and applies [a patch](level.patch) to a temporary copy of the harness so it can read the level from the environment. Everything else works as described above. See [the results](../EVIDENCE-0.2.3.md#libdeflate-at-similar-output-sizes) and [the recording](matched-size.json).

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
