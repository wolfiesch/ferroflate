# Measurements for 0.2.4

Two compression runs on whole Silesia files. They cover one CPU and one corpus. The [0.2.5 page](EVIDENCE-0.2.5.md) compares ferroflate with libdeflate on four CPUs and more kinds of files. The [0.2.3 page](EVIDENCE-0.2.3.md) has the wider release benchmark, which we have not rerun for 0.2.4.

The [0.2.3 versions of these runs](EVIDENCE-0.2.3.md#five-engine-replay) took place on a different day. Comparing the two pages does not measure how much faster 0.2.4 is.

## Five-engine replay

[Run the comparison or score the recorded timings](bench/README.md#trailer-replay).

Each engine compressed the [same 12 whole Silesia files](bench/files.json), 211,938,580 bytes in all, at level 6 using raw DEFLATE. Levels are settings within each engine, not a guarantee of equal output sizes. [Another run compares ferroflate and libdeflate at similar sizes](#libdeflate-at-similar-output-sizes). This measures compression, not decompression, disk throughput or application startup.

| Engine | Median time, seconds | Output, bytes |
| --- | ---: | ---: |
| ferroflate 0.2.4 | 1.388 | 68,579,804 |
| libdeflate 1.27 | 2.196 | 67,509,984 |
| sirocco 0.4.3 | 2.220 | 68,862,820 |
| zlib-rs 0.6.10 | 3.273 | 68,894,630 |
| miniz_oxide 0.9.1 | 8.647 | 68,098,695 |

Ferroflate took the least time in all five rounds. Libdeflate made the smallest output, 1,069,820 bytes smaller than ferroflate's. Miniz_oxide also produced a smaller output. Sirocco was faster than libdeflate in the first two rounds and slower in the other three.

The four Rust engines used `flate2::Compress`. We tested the [published ferroflate 0.2.4 crate](https://crates.io/crates/ferroflate/0.2.4) through the [proposed adapter](EVIDENCE-0.2.3.md#sirocco-043), which is not part of stock flate2. We called the C library libdeflate directly through libdeflater 1.27.1.

<details>
<summary>How to read the replay and the raw timings</summary>

- [Per-file times, input and output hashes, engine order and build identities](bench/five-engine-0.2.4.json). The time arrays follow the alphabetical input file order. Sum each run's 12 `ns` entries and take the middle of the five totals. The animation uses that actual run per engine and interpolates progress by bytes within each file. The engines ran separately.
- AMD Ryzen 5 3600 under WSL2, one thread pinned to Linux virtual CPU 7. Each engine ran once in each position across five rounds. Before each process, that virtual CPU was at least 95% idle over half a second and the Linux one-minute load average was at most 4. This does not measure Windows host activity.
- Rust 1.99.0, fresh locked offline release builds sharing dependencies. Each process warmed up once on all files, then timed one pass in the same order. We kept inputs and output buffers in memory. The clock covered creating and dropping a fresh compressor per file and finishing the stream, excluding I/O and verification. Limits: 45 seconds per process, 480 seconds for the job.
- The output size sums all 12 streams in bytes. The video uses decimal MB. Each engine produced identical compressed bytes across its five timed passes.
- Python's zlib decoded all 300 timed streams (12 files × 5 engines × 5 rounds) to the original bytes. We required the end of each stream with no trailing data. These are repeated encodes of 12 inputs, not 300 distinct files or a test of ferroflate's decoder.
- The first attempt at each run on this page stopped at a free disk space check before timing anything. These are the only timed attempts.
- The `runner` hash in each recording identifies the original orchestration script, not the portable one.

</details>

## Libdeflate at similar output sizes

The replay above compares both engines at level 6, where libdeflate writes less. This run compares levels whose total output sizes are close, using the same 12 files, CPU, adapter and locked dependencies. [Run it or score the recorded timings](bench/README.md#similar-output-sizes).

| Engine | Level | Median time, seconds | Output, bytes |
| --- | ---: | ---: | ---: |
| ferroflate 0.2.4 | 6 | 1.386 | 68,579,804 |
| libdeflate 1.27 | 4 | 1.724 | 69,472,516 |
| ferroflate 0.2.4 | 7 | 1.908 | 66,789,547 |
| libdeflate 1.27 | 5 | 1.974 | 68,168,916 |
| libdeflate 1.27 | 6 | 2.177 | 67,509,984 |
| libdeflate 1.27 | 8 | 3.828 | 66,764,294 |

- Ferroflate level 6 took 20% less time than libdeflate level 4 and wrote 1.3% fewer bytes. It took 30% less time than libdeflate level 5 but wrote 0.6% more.
- Ferroflate level 7 took 12% less time than libdeflate level 6 and wrote 1.1% fewer bytes. It took about half the time of libdeflate level 8 and wrote 0.04% more.

Ferroflate was faster in all six rounds of each of these comparisons. Level 6 was faster than libdeflate levels 4 and 5 on all 12 files, and level 7 was faster than level 8 on all 12. Against libdeflate level 6, ferroflate level 7 took 6% more time on `nci` and about the same time on `osdb` and `xml`. Some individual files also came out larger with ferroflate, including `sao` in all four comparisons.

<details>
<summary>How we chose the levels and ran the test</summary>

- We kept the levels and comparisons from the [0.2.3 run](EVIDENCE-0.2.3.md#libdeflate-at-similar-output-sizes), which explains how we chose them. This run does not include libdeflate level 7.
- Each configuration ran once in each position across six rounds, with the same CPU pinning and the same idle and load checks as the replay. Data stayed in memory, and each process warmed up once before its timed pass.
- Python's zlib decoded all 432 timed streams (12 files × 6 configurations × 6 rounds) to the original bytes. Each configuration produced identical compressed bytes in every round.
- [Per-file times, output hashes, run order and build identities](bench/matched-size-0.2.4.json).

</details>
