# ferroflate 0.2.3: measurements

The [benchmark](bench/README.md) compares five engines through flate2 on real files and twelve engines on Silesia. See [what changed](EVIDENCE.md#changes-in-023) and [the fuzzing results](EVIDENCE.md#fuzzing).

The original release tables use **sirocco 0.4.2**. Two separate comparisons use **0.4.3**: [level 6 compression on all 12 Silesia files](#five-engine-replay) and [compression and decompression on excerpts](#sirocco-043).

For the original tables we timed `ead6e8bdc0b5db57175024ef16b85eab5a30c515`. The release has the same dependency versions, and its library source differs only by a fix in `Encoder::reset`. The benchmarks call it only at level 6, which does not use the setting that the fix clears. The results are for one thread with data in memory, not for command-line startup or disk throughput.

The tables come from these runs:

- AMD Ryzen 9 9950X3D: commit `ead6e8bdc`, rustc 1.100.0, 10 rounds, timed processes pinned to CPU 11.
- Apple M1: commit `ead6e8bdc`, rustc 1.100.0, 8 rounds.

Run `python3 bench/bench.py --rounds 10 --max-load 4` with `BENCH_CPU=11` on Linux, or use `--rounds 8` without pinning on the M1. Each host built fresh release binaries with the benchmark lockfiles and checked the 120 input files against their hashes. All processes started at a one-minute load average of 4 or less. On the Ryzen, no rounds were discarded. On the M1, we repeated four of the eight rounds, and one of the five rounds of flate2's own suite, for all engines, because macOS background services had been using the CPU. Process logs alone decided which rounds to repeat, not the timings. Each timed process in this suite had a 30-minute limit, with four hours for the entire run on each machine, including flate2's own suite.

For the file tests and Silesia pieces, the first call warms up and the second counts. For each whole Silesia file, compression runs once and decompression takes the best of three calls. Each file contributes its median over the rounds. `samples.tsv` records the timings, `builds.jsonl` the versions and binary hashes, and `environment.json` the source hashes in each run's results directory.

The ZIP rows ("Unzip wheels and Office files" and "Make ZIP files") use version 9.0.5 of the `zip` crate. The measurements of 0.1.0 and 0.1.1 used 7.4.0. The change moves the times of these rows a little, and not equally for every engine, so they can't be compared exactly with those of the earlier versions.

## Real files and Silesia

Each cell is the speed of ferroflate relative to that engine, as geometric mean over the files / total time. Above 1.00, ferroflate is faster. For compression, the percentage is the size of its output against that engine's; minus means smaller.

Each piece gets a new compressor or decompressor.

flate2 can't use deflate-turbo, zune-inflate, zenflate, zflate, giong-flate, fdeflate and libdeflate, so they are called directly and don't appear in the tables for real files. zune-inflate always returns a new buffer, so its times include allocating one. zenflate runs at its libdeflate levels, because its own scale goes from 0 to 200. fdeflate has a single fast level.

### AMD Ryzen 9 9950X3D, 10 rounds

**Real files, decompression**

| Task | ferroflate MB/s | miniz_oxide | zlib-rs | sirocco | zlib-ng (C) |
|---|---|---|---|---|---|
| Unpack .crate files | 2971 | 3.62 / 2.85 | 2.06 / 1.73 | 1.58 / 1.40 | 2.08 / 1.70 |
| Unpack .crate files, 8 KiB reads | 3503 | 3.80 / 3.14 | 2.84 / 2.30 | 1.58 / 1.44 | 2.97 / 2.48 |
| Unzip wheels and Office files | 2027 | 2.54 / 2.52 | 1.57 / 1.60 | 1.21 / 1.23 | 1.60 / 1.64 |
| Decompress PNG data | 3347 | 2.59 / 2.83 | 1.78 / 2.04 | 1.36 / 1.48 | 1.68 / 1.93 |

**Real files, compression**

| Task | Level | ferroflate MB/s | miniz_oxide | zlib-rs | sirocco | zlib-ng (C) |
|---|---|---|---|---|---|---|
| Make .crate files | 1 | 1021 | 2.24 / 2.17, -15.1% | 1.21 / 1.19, -19.8% | 1.53 / 1.51, +0.3% | 1.35 / 1.37, -19.8% |
| Make .crate files | 6 | 445 | 4.61 / 5.15, +0.3% | 2.24 / 2.28, -0.8% | 1.57 / 1.51, -0.4% | 2.25 / 2.29, -0.8% |
| Make .crate files | 9 | 265 | 4.93 / 5.72, -2.6% | 2.96 / 2.89, -2.6% | 1.32 / 1.27, -2.4% | 3.40 / 3.27, -2.6% |
| Make ZIP files | 1 | 802 | 1.99 / 2.08, -8.5% | 1.23 / 1.53, -16.2% | 1.50 / 1.49, +0.3% | 1.25 / 1.59, -16.2% |
| Make ZIP files | 6 | 352 | 3.26 / 3.53, +0.1% | 1.99 / 2.14, -0.3% | 1.45 / 1.53, -0.0% | 1.98 / 2.11, -0.3% |
| Make ZIP files | 9 | 243 | 3.39 / 3.85, -1.4% | 2.32 / 2.57, -1.4% | 1.23 / 1.30, -1.1% | 2.64 / 2.91, -1.4% |
| Write PNG files | 1 | 1017 | 1.71 / 1.81, -8.8% | 1.24 / 1.38, -27.7% | 1.41 / 1.46, -1.8% | 1.26 / 1.37, -27.7% |
| Write PNG files | 6 | 518 | 5.04 / 6.49, +0.0% | 1.99 / 2.31, -0.1% | 1.45 / 1.64, -0.4% | 1.91 / 2.22, -0.1% |
| Write PNG files | 9 | 356 | 8.14 / 9.17, -1.9% | 7.83 / 8.25, -0.6% | 1.30 / 1.49, -2.2% | 8.54 / 8.95, -0.6% |

**Silesia, whole and in pieces, engines of flate2, decompression**

| Task | ferroflate MB/s | miniz_oxide | zlib-rs | sirocco | zlib-ng (C) |
|---|---|---|---|---|---|
| Decompress Silesia | 2636 | 3.40 / 3.35 | 2.00 / 1.98 | 1.69 / 1.67 | 2.09 / 2.05 |
| Decompress pieces of 256 bytes | 251 | 3.22 / 2.75 | 2.13 / 1.95 | 1.19 / 1.08 | 1.72 / 1.74 |
| Decompress pieces of 1024 bytes | 437 | 2.21 / 2.17 | 1.56 / 1.56 | 1.02 / 1.01 | 1.41 / 1.40 |
| Decompress pieces of 4096 bytes | 794 | 2.13 / 2.11 | 1.43 / 1.44 | 1.06 / 1.06 | 1.38 / 1.39 |
| Decompress pieces of 65536 bytes | 2353 | 3.25 / 3.25 | 1.95 / 1.93 | 1.61 / 1.60 | 2.01 / 1.99 |

**Silesia, whole and in pieces, engines of flate2, compression**

| Task | Level | ferroflate MB/s | miniz_oxide | zlib-rs | sirocco | zlib-ng (C) |
|---|---|---|---|---|---|---|
| Compress Silesia | 1 | 677 | 2.19 / 2.23, -13.7% | 1.51 / 1.51, -19.7% | 1.44 / 1.45, -1.9% | 1.55 / 1.54, -19.7% |
| Compress Silesia | 6 | 324 | 6.66 / 6.76, +0.7% | 2.68 / 2.63, -0.5% | 1.79 / 1.76, -0.4% | 2.60 / 2.58, -0.5% |
| Compress Silesia | 9 | 196 | 6.45 / 7.18, -2.8% | 3.39 / 3.65, -2.5% | 1.45 / 1.43, -3.4% | 3.81 / 4.08, -2.5% |
| Compress pieces of 256 bytes | 6 | 102 | 2.48 / 2.49, -2.3% | 3.02 / 3.05, -1.1% | 1.91 / 1.92, -1.0% | 2.77 / 2.85, -1.1% |
| Compress pieces of 1024 bytes | 6 | 163 | 2.00 / 2.01, +0.0% | 2.18 / 2.23, -1.5% | 1.42 / 1.43, -1.3% | 2.31 / 2.43, -1.5% |
| Compress pieces of 4096 bytes | 6 | 266 | 2.73 / 2.73, +1.0% | 2.05 / 2.06, -1.3% | 1.52 / 1.53, -0.9% | 2.21 / 2.24, -1.3% |
| Compress pieces of 65536 bytes | 6 | 295 | 4.74 / 4.79, +0.5% | 2.21 / 2.20, -1.0% | 1.57 / 1.56, -0.6% | 2.18 / 2.18, -1.0% |

**Silesia, whole and in pieces, engines called directly, decompression**

| Task | ferroflate MB/s | deflate-turbo | zune-inflate | zenflate | zflate | giong-flate | fdeflate | libdeflate (C) |
|---|---|---|---|---|---|---|---|---|
| Decompress Silesia | 2636 | 1.83 / 1.79 | 2.70 / 2.77 | 1.73 / 1.77 | 1.13 / 1.12 | 1.54 / 1.56 | 2.28 / 2.23 | 1.53 / 1.57 |
| Decompress pieces of 256 bytes | 251 | 2.02 / 1.99 | 1.56 / 1.43 | 1.31 / 1.28 | 2.34 / 1.96 | 2.19 / 2.05 | 2.35 / 2.26 | 1.17 / 1.08 |
| Decompress pieces of 1024 bytes | 437 | 1.53 / 1.51 | 1.25 / 1.23 | 1.16 / 1.15 | 1.30 / 1.28 | 1.53 / 1.51 | 1.61 / 1.57 | 1.02 / 1.01 |
| Decompress pieces of 4096 bytes | 794 | 1.33 / 1.32 | 1.38 / 1.36 | 1.19 / 1.20 | 0.99 / 0.99 | 1.30 / 1.30 | 1.46 / 1.44 | 1.08 / 1.08 |
| Decompress pieces of 65536 bytes | 2353 | 1.78 / 1.76 | 2.37 / 2.37 | 1.70 / 1.72 | 1.10 / 1.09 | 1.51 / 1.53 | 2.16 / 2.14 | 1.45 / 1.49 |

**Silesia, whole and in pieces, engines called directly, compression**

| Task | Level | ferroflate MB/s | deflate-turbo | zune-inflate | zenflate | zflate | giong-flate | fdeflate | libdeflate (C) |
|---|---|---|---|---|---|---|---|---|---|
| Compress Silesia | 1 | 677 | 1.62 / 1.65, +2.9% | 1.81 / 1.93, -3.3% | 2.17 / 2.17, +2.9% | 1.96 / 1.94, +2.9% | 1.90 / 1.92, -4.2% | 0.40 / 0.42, -71.6% | 1.82 / 1.81, +2.9% |
| Compress Silesia | 6 | 324 | 1.86 / 1.82, +1.6% | 2.78 / 2.74, +1.6% | 1.95 / 1.92, +1.6% | 2.11 / 2.06, +1.6% | 2.59 / 2.53, +1.5% |  | 1.75 / 1.72, +1.6% |
| Compress Silesia | 9 | 196 | 2.00 / 2.14, -1.2% | 3.59 / 4.09, -1.2% | 2.07 / 2.23, -1.2% | 2.92 / 3.38, -1.2% | 3.34 / 3.72, -1.3% |  | 1.97 / 2.15, -1.2% |
| Compress pieces of 256 bytes | 6 | 102 | 4.08 / 4.06, +0.0% | 2.90 / 2.89, +0.0% | 2.43 / 2.42, -0.1% | 6.36 / 6.31, -0.9% | 2.74 / 2.74, +0.0% |  | 2.27 / 2.26, -0.1% |
| Compress pieces of 1024 bytes | 6 | 163 | 2.30 / 2.30, +0.1% | 2.02 / 2.02, +0.1% | 1.60 / 1.61, +0.1% | 3.00 / 2.99, -1.2% | 2.00 / 2.02, +0.2% |  | 1.49 / 1.48, +0.1% |
| Compress pieces of 4096 bytes | 6 | 266 | 1.95 / 1.93, +1.3% | 2.19 / 2.18, +1.3% | 1.69 / 1.68, +1.3% | 2.13 / 2.09, -0.8% | 2.16 / 2.17, +1.3% |  | 1.60 / 1.59, +1.3% |
| Compress pieces of 65536 bytes | 6 | 295 | 1.65 / 1.63, +1.4% | 2.39 / 2.37, +1.3% | 2.01 / 2.00, +1.3% | 1.86 / 1.84, +1.3% | 2.25 / 2.22, +1.3% |  | 1.55 / 1.54, +1.3% |

On the Ryzen, the largest spread in total time for a row was 1.07 times from fastest to slowest round, for zlib-rs unpacking .crate files in 8 KiB reads. ferroflate's largest was 1.04 times.

### Apple M1, 8 rounds

**Real files, decompression**

| Task | ferroflate MB/s | miniz_oxide | zlib-rs | sirocco | zlib-ng (C) |
|---|---|---|---|---|---|
| Unpack .crate files | 2448 | 4.31 / 4.00 | 2.30 / 2.12 | 1.44 / 1.37 | 2.66 / 2.41 |
| Unpack .crate files, 8 KiB reads | 2374 | 4.34 / 3.90 | 2.90 / 2.71 | 1.44 / 1.36 | 3.29 / 3.00 |
| Unzip wheels and Office files | 1230 | 2.83 / 2.81 | 1.63 / 1.64 | 1.15 / 1.15 | 1.81 / 1.86 |
| Decompress PNG data | 2070 | 2.53 / 2.73 | 1.88 / 2.13 | 1.22 / 1.31 | 2.72 / 2.76 |

**Real files, compression**

| Task | Level | ferroflate MB/s | miniz_oxide | zlib-rs | sirocco | zlib-ng (C) |
|---|---|---|---|---|---|---|
| Make .crate files | 1 | 657 | 1.95 / 1.89, -15.1% | 1.31 / 1.35, -19.8% | 1.38 / 1.36, +0.3% | 1.38 / 1.41, -19.8% |
| Make .crate files | 6 | 314 | 3.90 / 4.28, +0.3% | 2.18 / 2.21, -0.8% | 1.39 / 1.36, -0.4% | 1.88 / 1.93, -0.8% |
| Make .crate files | 9 | 174 | 4.16 / 4.54, -2.6% | 2.67 / 2.52, -2.6% | 1.16 / 1.10, -2.4% | 2.71 / 2.54, -2.6% |
| Make ZIP files | 1 | 519 | 1.87 / 1.96, -8.5% | 1.32 / 1.62, -16.2% | 1.47 / 1.47, +0.3% | 1.27 / 1.61, -16.2% |
| Make ZIP files | 6 | 244 | 2.95 / 3.19, +0.1% | 1.96 / 2.12, -0.3% | 1.36 / 1.39, -0.0% | 1.70 / 1.87, -0.3% |
| Make ZIP files | 9 | 163 | 3.02 / 3.48, -1.4% | 2.11 / 2.36, -1.4% | 1.14 / 1.17, -1.1% | 2.10 / 2.38, -1.4% |
| Write PNG files | 1 | 628 | 1.57 / 1.67, -8.8% | 1.30 / 1.41, -27.7% | 1.35 / 1.40, -1.8% | 1.57 / 1.64, -27.7% |
| Write PNG files | 6 | 350 | 4.20 / 5.10, +0.0% | 1.98 / 2.24, -0.1% | 1.33 / 1.47, -0.4% | 1.89 / 2.06, -0.1% |
| Write PNG files | 9 | 234 | 7.08 / 7.64, -1.9% | 7.14 / 7.46, -0.6% | 1.19 / 1.31, -2.2% | 7.42 / 7.77, -0.6% |

**Silesia, whole and in pieces, engines of flate2, decompression**

| Task | ferroflate MB/s | miniz_oxide | zlib-rs | sirocco | zlib-ng (C) |
|---|---|---|---|---|---|
| Decompress Silesia | 1656 | 3.67 / 3.58 | 2.21 / 2.16 | 1.47 / 1.45 | 3.06 / 2.95 |
| Decompress pieces of 256 bytes | 158 | 3.65 / 3.07 | 2.03 / 1.80 | 1.32 / 1.13 | 1.79 / 1.72 |
| Decompress pieces of 1024 bytes | 292 | 2.42 / 2.36 | 1.54 / 1.55 | 1.07 / 1.05 | 1.61 / 1.60 |
| Decompress pieces of 4096 bytes | 527 | 2.26 / 2.19 | 1.51 / 1.51 | 1.03 / 1.03 | 1.76 / 1.73 |
| Decompress pieces of 65536 bytes | 1462 | 3.42 / 3.40 | 2.10 / 2.08 | 1.40 / 1.39 | 2.82 / 2.77 |

**Silesia, whole and in pieces, engines of flate2, compression**

| Task | Level | ferroflate MB/s | miniz_oxide | zlib-rs | sirocco | zlib-ng (C) |
|---|---|---|---|---|---|---|
| Compress Silesia | 1 | 490 | 2.11 / 2.14, -13.7% | 1.70 / 1.68, -19.7% | 1.46 / 1.44, -1.9% | 1.92 / 1.89, -19.7% |
| Compress Silesia | 6 | 234 | 5.34 / 5.51, +0.7% | 2.62 / 2.60, -0.5% | 1.61 / 1.58, -0.4% | 2.36 / 2.33, -0.5% |
| Compress Silesia | 9 | 135 | 4.92 / 5.77, -2.8% | 2.99 / 3.29, -2.5% | 1.27 / 1.27, -3.4% | 3.11 / 3.40, -2.5% |
| Compress pieces of 256 bytes | 6 | 75 | 12.32 / 16.00, -2.3% | 3.71 / 3.73, -1.1% | 1.96 / 1.97, -1.0% | 2.91 / 2.99, -1.1% |
| Compress pieces of 1024 bytes | 6 | 121 | 6.41 / 7.40, +0.0% | 2.57 / 2.61, -1.5% | 1.44 / 1.45, -1.3% | 2.34 / 2.46, -1.5% |
| Compress pieces of 4096 bytes | 6 | 192 | 4.74 / 4.83, +1.0% | 2.29 / 2.30, -1.3% | 1.48 / 1.48, -0.9% | 2.12 / 2.15, -1.3% |
| Compress pieces of 65536 bytes | 6 | 193 | 3.61 / 3.78, +0.5% | 1.96 / 2.00, -1.0% | 1.26 / 1.28, -0.6% | 1.75 / 1.78, -1.0% |

**Silesia, whole and in pieces, engines called directly, decompression**

| Task | ferroflate MB/s | deflate-turbo | zune-inflate | zenflate | zflate | giong-flate | fdeflate | libdeflate (C) |
|---|---|---|---|---|---|---|---|---|
| Decompress Silesia | 1656 | 1.60 / 1.56 | 2.60 / 2.51 | 1.48 / 1.50 | 1.50 / 1.48 | 1.51 / 1.49 | 1.97 / 1.93 | 1.25 / 1.27 |
| Decompress pieces of 256 bytes | 158 | 2.31 / 2.20 | 1.97 / 1.79 | 1.47 / 1.36 | 1.79 / 1.48 | 2.49 / 2.24 | 2.76 / 2.52 | 1.20 / 1.04 |
| Decompress pieces of 1024 bytes | 292 | 1.61 / 1.58 | 1.55 / 1.52 | 1.21 / 1.19 | 1.15 / 1.13 | 1.67 / 1.64 | 1.80 / 1.75 | 0.98 / 0.97 |
| Decompress pieces of 4096 bytes | 527 | 1.30 / 1.28 | 1.54 / 1.50 | 1.16 / 1.16 | 1.08 / 1.07 | 1.37 / 1.35 | 1.49 / 1.45 | 1.01 / 1.01 |
| Decompress pieces of 65536 bytes | 1462 | 1.54 / 1.52 | 2.41 / 2.56 | 1.45 / 1.47 | 1.42 / 1.41 | 1.47 / 1.46 | 1.87 / 1.85 | 1.21 / 1.23 |

**Silesia, whole and in pieces, engines called directly, compression**

| Task | Level | ferroflate MB/s | deflate-turbo | zune-inflate | zenflate | zflate | giong-flate | fdeflate | libdeflate (C) |
|---|---|---|---|---|---|---|---|---|---|
| Compress Silesia | 1 | 490 | 1.65 / 1.68, +2.9% | 1.94 / 1.99, -3.3% | 2.15 / 2.12, +2.9% | 1.99 / 1.95, +2.9% | 1.92 / 1.93, -4.2% | 0.40 / 0.41, -71.6% | 1.77 / 1.75, +2.9% |
| Compress Silesia | 6 | 234 | 1.89 / 1.86, +1.6% | 2.80 / 2.76, +1.6% | 1.99 / 1.95, +1.6% | 2.04 / 2.00, +1.6% | 2.50 / 2.46, +1.5% |  | 1.74 / 1.72, +1.6% |
| Compress Silesia | 9 | 135 | 1.97 / 2.10, -1.2% | 3.34 / 3.80, -1.2% | 2.19 / 2.49, -1.2% | 2.76 / 3.30, -1.2% | 2.91 / 3.28, -1.3% |  | 1.99 / 2.29, -1.2% |
| Compress pieces of 256 bytes | 6 | 75 | 5.64 / 6.28, +0.0% | 9.73 / 10.71, +0.0% | 3.23 / 3.22, -0.1% | 5.05 / 5.02, -0.0% | 9.16 / 11.96, +0.0% |  | 3.09 / 3.07, -0.1% |
| Compress pieces of 1024 bytes | 6 | 121 | 2.87 / 2.87, +0.1% | 4.95 / 5.25, +0.1% | 1.92 / 1.92, +0.1% | 2.60 / 2.59, +0.1% | 4.92 / 5.74, +0.2% |  | 1.79 / 1.78, +0.1% |
| Compress pieces of 4096 bytes | 6 | 192 | 2.65 / 2.75, +1.3% | 3.40 / 3.41, +1.3% | 1.79 / 1.78, +1.3% | 1.99 / 1.97, +1.3% | 3.54 / 3.65, +1.3% |  | 1.63 / 1.62, +1.3% |
| Compress pieces of 65536 bytes | 6 | 193 | 1.52 / 1.54, +1.4% | 2.27 / 2.27, +1.3% | 1.70 / 1.68, +1.3% | 1.57 / 1.60, +1.3% | 1.91 / 1.94, +1.3% |  | 1.35 / 1.38, +1.3% |

On the M1, times for compressing 256-byte pieces varied by a factor of 2.03 for miniz_oxide, 1.71 for deflate-turbo, 1.60 for giong-flate and 1.43 for zune-inflate. Treat comparisons on small pieces with care. ferroflate's largest spread was 1.27 times, for writing PNG files at level 9. For zflate, compressed sizes differed between machines in 32 of the 48 file and piece-size combinations. Each machine's table uses its own sizes, which stayed constant over all rounds.

## flate2's own benchmark

We used `benches/backends.rs` unmodified from [flate2 at 5ee4f4c](https://github.com/rust-lang/flate2-rs/tree/5ee4f4c533cc22071f7e4284400adf6083c43dd3), with the [backend patch](bench/flate2.patch). Each run takes the best of three attempts for whole files and the best of five for small streams. We report the median of five runs on Silesia, reversing engine order each round. Output sizes are in parentheses, summed over all files or all small streams of that size.

**AMD Ryzen 9 9950X3D, whole files, MB/s (higher is better)**

| Case | miniz_oxide | zlib-rs | sirocco | ferroflate |
|---|---|---|---|---|
| compress level 1, Compress | 308 (87.6 MB) | 467 (94.1 MB) | 471 (77.1 MB) | 709 (75.6 MB) |
| compress level 6, Compress | 48 (68.1 MB) | 122 (68.9 MB) | 182 (68.9 MB) | 333 (68.6 MB) |
| compress level 9, Compress | 27 (67.8 MB) | 54 (67.6 MB) | 135 (68.2 MB) | 195 (65.9 MB) |
| compress level 6, write::DeflateEncoder, 64 KiB | 48 (68.1 MB) | 122 (68.9 MB) | 182 (68.9 MB) | 328 (68.6 MB) |
| decompress, one decompress_vec | 782 | 1385 | 1531 | 2512 |
| decompress, read::DeflateDecoder, 64 KiB | 726 | 1204 | 1560 | 2595 |

**AMD Ryzen 9 9950X3D, small streams, ns per stream (lower is better)**

| Case | Bytes | miniz_oxide | zlib-rs | sirocco | ferroflate |
|---|---|---|---|---|---|
| compress, fresh | 64 | 3676 (15947 KB) | 4130 (14638 KB) | 2646 (14630 KB) | 1088 (14329 KB) |
| compress, reset | 64 | 3158 (15947 KB) | 3161 (14638 KB) | 1538 (14630 KB) | 1074 (14329 KB) |
| decompress, fresh | 64 | 1273 | 563 | 347 | 262 |
| decompress, reset | 64 | 758 | 378 | 234 | 212 |
| compress, fresh | 256 | 5948 (11639 KB) | 7222 (11487 KB) | 4544 (11474 KB) | 2492 (11351 KB) |
| compress, reset | 256 | 5314 (11639 KB) | 6173 (11487 KB) | 3360 (11474 KB) | 2438 (11351 KB) |
| decompress, fresh | 256 | 2782 | 1941 | 1098 | 1027 |
| decompress, reset | 256 | 2254 | 1735 | 987 | 936 |
| compress, fresh | 1024 | 12433 (9233 KB) | 13947 (9383 KB) | 8903 (9359 KB) | 6266 (9236 KB) |
| compress, reset | 1024 | 11739 (9233 KB) | 12609 (9383 KB) | 7590 (9359 KB) | 6195 (9236 KB) |
| decompress, fresh | 1024 | 5016 | 3592 | 2370 | 2352 |
| decompress, reset | 1024 | 4519 | 3369 | 2261 | 2235 |
| compress, fresh | 4096 | 41805 (7892 KB) | 31826 (8073 KB) | 23536 (8039 KB) | 15869 (7972 KB) |
| compress, reset | 4096 | 40838 (7892 KB) | 30492 (8073 KB) | 22195 (8039 KB) | 15536 (7972 KB) |
| decompress, fresh | 4096 | 10735 | 7288 | 5484 | 5105 |
| decompress, reset | 4096 | 10188 | 7035 | 5360 | 4743 |
| compress, fresh | 16384 | 196609 (7023 KB) | 109109 (7184 KB) | 90049 (7163 KB) | 57254 (7105 KB) |
| compress, reset | 16384 | 195185 (7023 KB) | 107624 (7184 KB) | 88669 (7163 KB) | 56709 (7105 KB) |
| decompress, fresh | 16384 | 29923 | 19101 | 15576 | 10867 |
| decompress, reset | 16384 | 29411 | 18865 | 15415 | 10429 |
| compress, fresh | 65536 | 1179859 (6409 KB) | 542063 (6522 KB) | 381116 (6517 KB) | 229794 (6461 KB) |
| compress, reset | 65536 | 1175714 (6409 KB) | 540970 (6522 KB) | 377168 (6517 KB) | 226829 (6461 KB) |
| decompress, fresh | 65536 | 97035 | 59136 | 50075 | 29906 |
| decompress, reset | 65536 | 96635 | 59026 | 49965 | 29327 |

**Apple M1, whole files, MB/s (higher is better)**

| Case | miniz_oxide | zlib-rs | sirocco | ferroflate |
|---|---|---|---|---|
| compress level 1, Compress | 230 (87.6 MB) | 296 (94.1 MB) | 343 (77.1 MB) | 502 (75.6 MB) |
| compress level 6, Compress | 42 (68.1 MB) | 90 (68.9 MB) | 149 (68.9 MB) | 236 (68.6 MB) |
| compress level 9, Compress | 23 (67.8 MB) | 41 (67.6 MB) | 107 (68.2 MB) | 136 (65.9 MB) |
| compress level 6, write::DeflateEncoder, 64 KiB | 42 (68.1 MB) | 90 (68.9 MB) | 147 (68.9 MB) | 232 (68.6 MB) |
| decompress, one decompress_vec | 461 | 783 | 1145 | 1702 |
| decompress, read::DeflateDecoder, 64 KiB | 424 | 718 | 1130 | 1596 |

**Apple M1, small streams, ns per stream (lower is better)**

| Case | Bytes | miniz_oxide | zlib-rs | sirocco | ferroflate |
|---|---|---|---|---|---|
| compress, fresh | 64 | 33429 (15947 KB) | 9804 (14638 KB) | 5243 (14630 KB) | 1513 (14329 KB) |
| compress, reset | 64 | 6741 (15947 KB) | 6073 (14638 KB) | 2235 (14630 KB) | 1484 (14329 KB) |
| decompress, fresh | 64 | 2694 | 1169 | 722 | 449 |
| decompress, reset | 64 | 1662 | 532 | 341 | 305 |
| compress, fresh | 256 | 22604 (11639 KB) | 13352 (11487 KB) | 7383 (11474 KB) | 3390 (11351 KB) |
| compress, reset | 256 | 9306 (11639 KB) | 10092 (11487 KB) | 4503 (11474 KB) | 3340 (11351 KB) |
| decompress, fresh | 256 | 5225 | 2972 | 1865 | 1644 |
| decompress, reset | 256 | 4130 | 2469 | 1487 | 1338 |
| compress, fresh | 1024 | 60872 (9233 KB) | 22461 (9383 KB) | 12703 (9359 KB) | 8514 (9236 KB) |
| compress, reset | 1024 | 18221 (9233 KB) | 19518 (9383 KB) | 10059 (9359 KB) | 8441 (9236 KB) |
| decompress, fresh | 1024 | 8509 | 5465 | 3694 | 3488 |
| decompress, reset | 1024 | 7493 | 5016 | 3311 | 3161 |
| compress, fresh | 4096 | 70504 (7892 KB) | 49128 (8073 KB) | 31711 (8039 KB) | 21256 (7972 KB) |
| compress, reset | 4096 | 59439 (7892 KB) | 46209 (8073 KB) | 28900 (8039 KB) | 20725 (7972 KB) |
| decompress, fresh | 4096 | 17007 | 11621 | 7913 | 7669 |
| decompress, reset | 4096 | 16162 | 11203 | 7533 | 7074 |
| compress, fresh | 16384 | 301602 (7023 KB) | 160026 (7184 KB) | 111862 (7163 KB) | 77821 (7105 KB) |
| compress, reset | 16384 | 274627 (7023 KB) | 157521 (7184 KB) | 108955 (7163 KB) | 76757 (7105 KB) |
| decompress, fresh | 16384 | 48142 | 32090 | 21784 | 17104 |
| decompress, reset | 16384 | 47344 | 31731 | 21417 | 16277 |
| compress, fresh | 65536 | 1616053 (6409 KB) | 738658 (6522 KB) | 527745 (6517 KB) | 351351 (6461 KB) |
| compress, reset | 65536 | 1396142 (6409 KB) | 736535 (6522 KB) | 463762 (6517 KB) | 318321 (6461 KB) |
| decompress, fresh | 65536 | 162984 | 103016 | 69555 | 48309 |
| decompress, reset | 65536 | 161357 | 102623 | 69135 | 47141 |

On the M1, miniz_oxide's times with a fresh compressor varied by up to 4.93 times between runs for 64 to 4096 bytes. ferroflate's largest spread was 1.30 times. The tables keep fresh and reset measurements separate.

## Where ferroflate loses

These lists use unrounded ratios. They include a row when either speed ratio is below 0.995 or total output is more than 0.05% larger. Close results can change order between builds.

**Larger output**

- AMD Ryzen 9 9950X3D: Make .crate files, level 1, against sirocco: +0.3%
- AMD Ryzen 9 9950X3D: Make .crate files, level 6, against miniz_oxide: +0.3%
- AMD Ryzen 9 9950X3D: Make ZIP files, level 1, against sirocco: +0.3%
- AMD Ryzen 9 9950X3D: Make ZIP files, level 6, against miniz_oxide: +0.1%
- AMD Ryzen 9 9950X3D: Compress Silesia, level 6, against miniz_oxide: +0.7%
- AMD Ryzen 9 9950X3D: Compress pieces of 4096 bytes, level 6, against miniz_oxide: +1.0%
- AMD Ryzen 9 9950X3D: Compress pieces of 65536 bytes, level 6, against miniz_oxide: +0.5%
- AMD Ryzen 9 9950X3D: Compress Silesia, level 1, against deflate-turbo: +2.9%
- AMD Ryzen 9 9950X3D: Compress Silesia, level 1, against zenflate: +2.9%
- AMD Ryzen 9 9950X3D: Compress Silesia, level 1, against zflate: +2.9%
- AMD Ryzen 9 9950X3D: Compress Silesia, level 1, against libdeflate (C): +2.9%
- AMD Ryzen 9 9950X3D: Compress Silesia, level 6, against deflate-turbo: +1.6%
- AMD Ryzen 9 9950X3D: Compress Silesia, level 6, against zune-inflate: +1.6%
- AMD Ryzen 9 9950X3D: Compress Silesia, level 6, against zenflate: +1.6%
- AMD Ryzen 9 9950X3D: Compress Silesia, level 6, against zflate: +1.6%
- AMD Ryzen 9 9950X3D: Compress Silesia, level 6, against giong-flate: +1.5%
- AMD Ryzen 9 9950X3D: Compress Silesia, level 6, against libdeflate (C): +1.6%
- AMD Ryzen 9 9950X3D: Compress pieces of 1024 bytes, level 6, against deflate-turbo: +0.1%
- AMD Ryzen 9 9950X3D: Compress pieces of 1024 bytes, level 6, against zune-inflate: +0.1%
- AMD Ryzen 9 9950X3D: Compress pieces of 1024 bytes, level 6, against zenflate: +0.1%
- AMD Ryzen 9 9950X3D: Compress pieces of 1024 bytes, level 6, against giong-flate: +0.2%
- AMD Ryzen 9 9950X3D: Compress pieces of 1024 bytes, level 6, against libdeflate (C): +0.1%
- AMD Ryzen 9 9950X3D: Compress pieces of 4096 bytes, level 6, against deflate-turbo: +1.3%
- AMD Ryzen 9 9950X3D: Compress pieces of 4096 bytes, level 6, against zune-inflate: +1.3%
- AMD Ryzen 9 9950X3D: Compress pieces of 4096 bytes, level 6, against zenflate: +1.3%
- AMD Ryzen 9 9950X3D: Compress pieces of 4096 bytes, level 6, against giong-flate: +1.3%
- AMD Ryzen 9 9950X3D: Compress pieces of 4096 bytes, level 6, against libdeflate (C): +1.3%
- AMD Ryzen 9 9950X3D: Compress pieces of 65536 bytes, level 6, against deflate-turbo: +1.4%
- AMD Ryzen 9 9950X3D: Compress pieces of 65536 bytes, level 6, against zune-inflate: +1.3%
- AMD Ryzen 9 9950X3D: Compress pieces of 65536 bytes, level 6, against zenflate: +1.3%
- AMD Ryzen 9 9950X3D: Compress pieces of 65536 bytes, level 6, against zflate: +1.3%
- AMD Ryzen 9 9950X3D: Compress pieces of 65536 bytes, level 6, against giong-flate: +1.3%
- AMD Ryzen 9 9950X3D: Compress pieces of 65536 bytes, level 6, against libdeflate (C): +1.3%
- AMD Ryzen 9 9950X3D, flate2's benchmark: compress level 6, Compress, against miniz_oxide: +0.7%
- AMD Ryzen 9 9950X3D, flate2's benchmark: compress level 6, write::DeflateEncoder, 64 KiB, against miniz_oxide: +0.7%
- AMD Ryzen 9 9950X3D, flate2's benchmark: compress, fresh, 4096 bytes, against miniz_oxide: +1.0%
- AMD Ryzen 9 9950X3D, flate2's benchmark: compress, reset, 4096 bytes, against miniz_oxide: +1.0%
- AMD Ryzen 9 9950X3D, flate2's benchmark: compress, fresh, 16384 bytes, against miniz_oxide: +1.2%
- AMD Ryzen 9 9950X3D, flate2's benchmark: compress, reset, 16384 bytes, against miniz_oxide: +1.2%
- AMD Ryzen 9 9950X3D, flate2's benchmark: compress, fresh, 65536 bytes, against miniz_oxide: +0.8%
- AMD Ryzen 9 9950X3D, flate2's benchmark: compress, reset, 65536 bytes, against miniz_oxide: +0.8%
- Apple M1: Make .crate files, level 1, against sirocco: +0.3%
- Apple M1: Make .crate files, level 6, against miniz_oxide: +0.3%
- Apple M1: Make ZIP files, level 1, against sirocco: +0.3%
- Apple M1: Make ZIP files, level 6, against miniz_oxide: +0.1%
- Apple M1: Compress Silesia, level 6, against miniz_oxide: +0.7%
- Apple M1: Compress pieces of 4096 bytes, level 6, against miniz_oxide: +1.0%
- Apple M1: Compress pieces of 65536 bytes, level 6, against miniz_oxide: +0.5%
- Apple M1: Compress Silesia, level 1, against deflate-turbo: +2.9%
- Apple M1: Compress Silesia, level 1, against zenflate: +2.9%
- Apple M1: Compress Silesia, level 1, against zflate: +2.9%
- Apple M1: Compress Silesia, level 1, against libdeflate (C): +2.9%
- Apple M1: Compress Silesia, level 6, against deflate-turbo: +1.6%
- Apple M1: Compress Silesia, level 6, against zune-inflate: +1.6%
- Apple M1: Compress Silesia, level 6, against zenflate: +1.6%
- Apple M1: Compress Silesia, level 6, against zflate: +1.6%
- Apple M1: Compress Silesia, level 6, against giong-flate: +1.5%
- Apple M1: Compress Silesia, level 6, against libdeflate (C): +1.6%
- Apple M1: Compress pieces of 1024 bytes, level 6, against deflate-turbo: +0.1%
- Apple M1: Compress pieces of 1024 bytes, level 6, against zune-inflate: +0.1%
- Apple M1: Compress pieces of 1024 bytes, level 6, against zenflate: +0.1%
- Apple M1: Compress pieces of 1024 bytes, level 6, against zflate: +0.1%
- Apple M1: Compress pieces of 1024 bytes, level 6, against giong-flate: +0.2%
- Apple M1: Compress pieces of 1024 bytes, level 6, against libdeflate (C): +0.1%
- Apple M1: Compress pieces of 4096 bytes, level 6, against deflate-turbo: +1.3%
- Apple M1: Compress pieces of 4096 bytes, level 6, against zune-inflate: +1.3%
- Apple M1: Compress pieces of 4096 bytes, level 6, against zenflate: +1.3%
- Apple M1: Compress pieces of 4096 bytes, level 6, against zflate: +1.3%
- Apple M1: Compress pieces of 4096 bytes, level 6, against giong-flate: +1.3%
- Apple M1: Compress pieces of 4096 bytes, level 6, against libdeflate (C): +1.3%
- Apple M1: Compress pieces of 65536 bytes, level 6, against deflate-turbo: +1.4%
- Apple M1: Compress pieces of 65536 bytes, level 6, against zune-inflate: +1.3%
- Apple M1: Compress pieces of 65536 bytes, level 6, against zenflate: +1.3%
- Apple M1: Compress pieces of 65536 bytes, level 6, against zflate: +1.3%
- Apple M1: Compress pieces of 65536 bytes, level 6, against giong-flate: +1.3%
- Apple M1: Compress pieces of 65536 bytes, level 6, against libdeflate (C): +1.3%
- Apple M1, flate2's benchmark: compress level 6, Compress, against miniz_oxide: +0.7%
- Apple M1, flate2's benchmark: compress level 6, write::DeflateEncoder, 64 KiB, against miniz_oxide: +0.7%
- Apple M1, flate2's benchmark: compress, fresh, 4096 bytes, against miniz_oxide: +1.0%
- Apple M1, flate2's benchmark: compress, reset, 4096 bytes, against miniz_oxide: +1.0%
- Apple M1, flate2's benchmark: compress, fresh, 16384 bytes, against miniz_oxide: +1.2%
- Apple M1, flate2's benchmark: compress, reset, 16384 bytes, against miniz_oxide: +1.2%
- Apple M1, flate2's benchmark: compress, fresh, 65536 bytes, against miniz_oxide: +0.8%
- Apple M1, flate2's benchmark: compress, reset, 65536 bytes, against miniz_oxide: +0.8%

**Slower**

- AMD Ryzen 9 9950X3D: Decompress pieces of 4096 bytes, against zflate: 0.99 / 0.99
- AMD Ryzen 9 9950X3D: Compress Silesia, level 1, against fdeflate: 0.40 / 0.42
- Apple M1: Decompress pieces of 1024 bytes, against libdeflate (C): 0.98 / 0.97
- Apple M1: Compress Silesia, level 1, against fdeflate: 0.40 / 0.41

## Five-engine replay

These are the 0.2.3 timings. [The 0.2.4 page](EVIDENCE-0.2.4.md#five-engine-replay) has a newer run. [Run the comparison or score the recorded timings](bench/README.md#trailer-replay) with `--version 0.2.3`. The public runner replaces the original machine-specific setup. It uses the same Rust harness, lockfile, adapter revisions and file order. The `runner` hash in the recording identifies the original orchestration script, not the portable one.

Each engine compressed the [same 12 whole Silesia files](bench/files.json), 211,938,580 bytes in all, at level 6 using raw DEFLATE. Levels are settings within each engine, not a guarantee of equal output sizes. [Another run compares ferroflate and libdeflate at similar sizes](#libdeflate-at-similar-output-sizes). This measures compression on one CPU, not decompression, disk throughput or application startup.

| Engine | Median time, seconds | Output, bytes |
| --- | ---: | ---: |
| ferroflate 0.2.3 | 1.552 | 68,579,804 |
| libdeflate 1.27 | 2.190 | 67,509,984 |
| sirocco 0.4.3 | 2.214 | 68,862,820 |
| zlib-rs 0.6.10 | 3.271 | 68,894,630 |
| miniz_oxide 0.9.1 | 8.635 | 68,098,695 |

Ferroflate took the least time in all five rounds. Libdeflate made the smallest output, 1,069,820 bytes smaller than ferroflate's. Miniz_oxide also produced a smaller output. Libdeflate and sirocco changed places in the last two rounds.

The four Rust engines used `flate2::Compress`. We tested the [published ferroflate 0.2.3 crate](https://crates.io/crates/ferroflate/0.2.3) through the [proposed adapter described below](#sirocco-043), which is not part of stock flate2. We called the C library libdeflate directly through libdeflater 1.27.1.

<details>
<summary>How to read the replay and the raw timings</summary>

- [Per-file times, input and output hashes, engine order and build identities](bench/five-engine.json). The time arrays follow the alphabetical input file order. Sum each run’s 12 `ns` entries and take the middle of the five totals. The animation uses that actual run per engine and interpolates progress by bytes within each file. The engines ran separately.
- AMD Ryzen 5 3600 under WSL2, one thread pinned to Linux virtual CPU 7. Each engine ran once in each position across five rounds. Before each process, that virtual CPU was at least 95% idle over half a second and the Linux one-minute load average was at most 4. This does not measure Windows host activity.
- Rust 1.99.0, fresh locked offline release builds sharing dependencies. Each process warmed up once on all files, then timed one pass in the same order. We kept inputs and output buffers in memory. The clock covered creating and dropping a fresh compressor per file and finishing the stream, excluding I/O and verification. Limits: 45 seconds per process, 480 seconds for the job.
- The output size sums all 12 streams in bytes. The video uses decimal MB. Each engine produced identical compressed bytes across its five timed passes.

</details>

### What the tests cover

- **Published 0.2.3, this benchmark:** Python’s zlib decoded all 60 timed ferroflate streams (12 files × 5 runs) to the original bytes. We required the end of each stream with no trailing data. The same check covered all 300 timed streams across the five engines. These are repeated encodes of 12 inputs, not 300 distinct files or a test of ferroflate’s decoder.
- **Earlier source:** The [fuzzing table](EVIDENCE.md#fuzzing) for `ead6e8bdc` totals 49,169,465 libFuzzer executions across eight targets, not unique inputs. Checks included comparing decode results with C zlib and having libdeflate and miniz_oxide read compressed data. Fuzzing missed an `Encoder::reset` bug fixed before 0.2.3 shipped.

The original runner made these stream checks. The recording retains one output size and hash per engine and file. A fresh replay repeats the checks on each timed pass.

## Libdeflate at similar output sizes

The replay above compares both engines at level 6, where libdeflate writes less. This run compares levels whose total output sizes are close, using the same 12 files, CPU, adapter and locked dependencies. [Run it or score the recorded timings](bench/README.md#similar-output-sizes) with `--version 0.2.3`.

| Engine | Level | Median time, seconds | Output, bytes |
| --- | ---: | ---: | ---: |
| ferroflate 0.2.3 | 6 | 1.525 | 68,579,804 |
| libdeflate 1.27 | 4 | 1.730 | 69,472,516 |
| ferroflate 0.2.3 | 7 | 1.891 | 66,789,547 |
| libdeflate 1.27 | 5 | 1.953 | 68,168,916 |
| libdeflate 1.27 | 6 | 2.195 | 67,509,984 |
| libdeflate 1.27 | 8 | 3.768 | 66,764,294 |

- Ferroflate level 6 took 12% less time than libdeflate level 4 and wrote 1.3% fewer bytes. It took 22% less time than libdeflate level 5 but wrote 0.6% more.
- Ferroflate level 7 took 14% less time than libdeflate level 6 and wrote 1.1% fewer bytes. It took about half the time of libdeflate level 8 and wrote 0.04% more.

Ferroflate was faster in all six rounds of each of these comparisons, but not on every file. On `nci`, libdeflate level 5 was faster than ferroflate level 6, and level 4 was about even. On `xml`, libdeflate level 6 was slightly faster than ferroflate level 7. Some individual files also came out larger with ferroflate, including `sao` in all four comparisons.

<details>
<summary>How we chose the levels and ran the test</summary>

- We chose the levels from their output sizes, before reading any timings. We had decided in advance to treat libdeflate level 4 as the main test for ferroflate level 6, and to compare ferroflate level 7 with libdeflate level 8. Ferroflate level 7 against libdeflate level 6 was not part of that plan. We added it to the scoring before this run’s results came in. This run does not include libdeflate level 7.
- This is one CPU, an AMD Ryzen 5 3600 under WSL2, with one thread pinned to Linux virtual CPU 7. Each configuration ran once in each position across six rounds, with the same idle and load checks as the replay. Data stayed in memory, and each process warmed up once before its timed pass.
- Python’s zlib decoded all 432 timed streams (12 files × 6 configurations × 6 rounds) to the original bytes. Each configuration produced identical compressed bytes in every round.
- [Per-file times, output hashes, run order and build identities](bench/matched-size.json). The `runner` hash identifies the original orchestration script, not the portable one.

</details>

## Sirocco 0.4.3

On 12 fixed 128 KiB excerpts, ferroflate 0.2.3 compressed faster at level 6, and sirocco 0.4.3 decompressed faster. Each number is the median of six paired throughput ratios, ferroflate divided by sirocco. Compare within each column only.

| Raw DEFLATE through flate2 | Apple M4 Pro | Ryzen 5 3600 (WSL2) |
|---|---:|---:|
| `Compress`, level 6 | 1.63× | 1.57× |
| `decompress_vec` | 0.87× | 0.81× |

The 1,572,864 input bytes compressed to 608,109 bytes with ferroflate and 612,771 with sirocco on both machines. Each excerpt started a new stream. Both decoders read the **same** streams made by miniz_oxide 0.9.1 at level 6. These are in-memory rates, not whole-file results, application timings or a rerun of the 84 files above.

<details>
<summary>Raw rates, input offsets and reproduction details</summary>

We applied the [proposed adapter](https://github.com/rust-lang/flate2-rs/compare/5ee4f4c533cc22071f7e4284400adf6083c43dd3...3279ec599451744f4662954b7983af0ae7a51f9e) to [flate2 3ba1d3d](https://github.com/rust-lang/flate2-rs/tree/3ba1d3d360334104c4066dd228df3d2e052bfaa3) after the sirocco upgrade. Neither stock flate2 nor the unmodified PR head contains that combination.

Take 131,072 bytes starting at each zero-based offset from the [Silesia files with these hashes](bench/files.json). Keep the original names in a directory containing only the excerpts.

```text
dickens    4980736    mozilla   25559040    mr         4980736
nci       16646144    ooffice    3014656    osdb       4980736
reymont    3276800    samba     10747904    sao        3538944
webster   20709376    x-ray      4194304    xml        2621440
```

Build the unchanged [backends benchmark](https://github.com/rust-lang/flate2-rs/blob/3ba1d3d360334104c4066dd228df3d2e052bfaa3/benches/backends.rs) in release mode twice, without default features, once with `ferroflate,runtime_detection` and once with `sirocco,runtime_detection`. Run each binary with the excerpt directory followed by `--bench`. Use the `compress level 6, Compress` and `decompress, one decompress_vec` rows. Each process reports the best of three passes per row, with no discarded warm-up. The two other compression levels and the streaming and small-piece cases are outside this comparison.

Each pair used fresh processes, reusing the locked offline builds and shared dependency cache. There was no filesystem cache flush. Timeouts were 45 seconds per process and 480 seconds per worker job. The Apple binaries were built on M1 with rustc 1.96.1 and run on M4 Pro with OS scheduling. We restarted the full Apple series after correcting a reset mismatch in the validation harness, excluding the partial run. The Ryzen used rustc 1.99.0 and guest CPU 7. Guest idle checks cannot establish Windows host idleness.

Reported MB/s (decimal), in execution order by pair. F = ferroflate, S = sirocco. The first two rounds also ran controls (Z = zlib-rs, M = miniz_oxide, N = zlib-ng), which are not scored here.

```text
                 M4 Pro                 Ryzen 5 3600 (WSL2)
           compress      decode         compress       decode
order       F     S      F      S        F     S       F      S
FSZMN    286.3 197.4  2066.2 2430.2    138.7  88.3  1138.2 1409.1
NMZSF    317.0 191.4  2014.6 2315.3    136.3  88.0  1142.4 1395.8
SF       310.1 190.1  2105.7 2294.2    138.2  88.0  1137.9 1410.4
FS       311.9 190.4  2053.7 2286.0    137.3  87.8  1131.9 1399.1
FS       309.0 190.3  2007.1 2306.7    138.6  87.1  1127.8 1344.4
SF       299.9 174.4  2050.8 2424.6    139.6  88.3  1121.7 1396.0
```

SHA-256 identifiers:

```text
Cargo.lock   07a815cac8b7056d996e5408b6f7bf2c6ee89bffd1fde5840004b6fe641e09b8
backends.rs  24f449d4727ce9487ef6d7eceed12a3233f94e8b9d654577dd826b0220b4b82e
Apple F      e96874e21dbe44ff5a1d138e27346219d88022717ca7f31fff116531bc85bbcb
Apple S      45baeed0de2c520b5384e846bee9b447f99d02e438b0b42bb774bbd05ae35dde
Ryzen F      9faf58c4195610f027caa074e58baec5b062632d28ad99d9a599390eea4a8f59
Ryzen S      3d32b1bc94f99e82c45d8c44e08856178fd141b8d35dd6a1eef9fedde140faf3
```

</details>
