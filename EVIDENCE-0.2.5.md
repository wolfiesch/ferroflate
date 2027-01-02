# Measurements for 0.2.5

The [0.2.4 page](EVIDENCE-0.2.4.md#libdeflate-at-similar-output-sizes) compares ferroflate with libdeflate 1.27 on 12 files and one CPU. This run repeats the two main comparisons with ferroflate 0.2.5 on four CPUs and 136 files. It measures compression on one thread.

We fixed the files, levels and rule before timing anything. A comparison holds if ferroflate takes less total time and its total output is at most 1% larger. **It held in 87 of 88 cases.** Ferroflate level 7 was 6.3% slower than libdeflate level 6 on the JSON files on the Ryzen 5 3600, with 4.6% smaller output.

We did not test an Intel CPU.

## Ferroflate level 6 against libdeflate level 4

Negative numbers mean ferroflate took less time or wrote fewer bytes. Output sizes were the same on all four CPUs.

| Files | Size | Ryzen 5 3600 | Ryzen 9 9950X3D | Apple M1 | Apple M4 Pro |
| --- | ---: | ---: | ---: | ---: | ---: |
| Silesia | −1.3% | −18.4% | −30.6% | −28.4% | −33.7% |
| PNG image data | −2.0% | −42.0% | −37.5% | −36.4% | −43.4% |
| Office files and Python wheels | −1.3% | −10.5% | −30.9% | −20.9% | −38.0% |
| Rust packages | −2.3% | −14.3% | −31.0% | −26.6% | −32.9% |
| Snappy's test files | −1.4% | −21.0% | −37.0% | −32.4% | −40.0% |
| JSON | −1.0% | −26.6% | −34.3% | −31.0% | −35.8% |
| GitHub user records | −2.3% | −49.1% | −49.7% | −59.7% | −69.0% |
| enwik8 | −1.5% | −18.6% | −33.5% | −30.8% | −34.7% |
| Office files and Python wheels, reused compressor | −1.3% | −8.8% | −30.1% | −26.9% | −37.4% |
| Rust packages, reused compressor | −0.1% | −4.2% | −21.1% | −28.0% | −30.9% |
| GitHub user records, reused compressor | −2.3% | −30.5% | −29.2% | −42.0% | −58.4% |

## Ferroflate level 7 against libdeflate level 6

| Files | Size | Ryzen 5 3600 | Ryzen 9 9950X3D | Apple M1 | Apple M4 Pro |
| --- | ---: | ---: | ---: | ---: | ---: |
| Silesia | −1.1% | −12.2% | −27.7% | −24.1% | −33.5% |
| PNG image data | −1.5% | −41.9% | −36.4% | −42.6% | −49.5% |
| Office files and Python wheels | −0.6% | −1.9% | −23.1% | −9.2% | −26.8% |
| Rust packages | −0.6% | −12.6% | −27.3% | −21.4% | −31.3% |
| Snappy's test files | −1.3% | −14.0% | −34.9% | −28.3% | −38.6% |
| JSON | −4.6% | **+6.3%** | −16.0% | −12.6% | −25.6% |
| GitHub user records | −1.6% | −51.3% | −51.7% | −61.0% | −70.2% |
| enwik8 | −0.8% | −11.3% | −32.4% | −27.9% | −38.9% |
| Office files and Python wheels, reused compressor | −0.6% | −2.0% | −23.1% | −17.8% | −27.7% |
| Rust packages, reused compressor | −0.03% | −44.3% | −54.9% | −58.8% | −56.3% |
| GitHub user records, reused compressor | −1.6% | −34.6% | −33.3% | −44.7% | −61.0% |

## Where ferroflate loses

The tables add up whole groups, and large files count for more. Some individual files do worse:

- **`twitter.json`** came out 17.3% larger at level 6 and 13.3% larger at level 7. At level 7 it was also slower on every CPU except the M4 Pro.
- **Small `.crate` files**, which are already compressed, were slower at level 6 on both Ryzen CPUs. The worst took 41.5% more time, for the same output size.
- **Two screenshots from the Godot documentation** took 82.5% and 41.7% more time at level 7 on the Ryzen 5.
- **Office files and Python wheels at level 7 on the Ryzen 5** were close to a tie in total, and only 7 of the 24 files were faster.
- On Silesia, level 7 took 8.3% more time on `nci` and 7.3% more on `xml` on the Ryzen 5. In the 0.2.4 run, `xml` was about even.

## Compared with 0.2.4

Version 0.2.5 writes the same number of bytes as 0.2.4 on every file here. At level 6, its total time on Silesia was within 0.5% on all four CPUs.

Version 0.2.5 no longer keeps buffers between compressors by default, so creating one for every small stream can cost more. Office files and Python wheels took 12.2% more time than with 0.2.4 on the M1, and 1.2% to 2.3% more on the other CPUs. With one reused compressor the difference was at most 0.2%.

<details>
<summary>Files, method and raw timings</summary>

| Group | Files | Streams | Bytes |
| --- | ---: | ---: | ---: |
| Silesia | 12 | 12 | 211,938,580 |
| PNG image data | 36 | 36 | 65,396,248 |
| Office files and Python wheels | 24 | 1,367 | 21,549,693 |
| Rust packages | 48 | 48 | 40,865,277 |
| Snappy's test files | 11 | 11 | 2,928,371 |
| JSON | 3 | 3 | 4,609,769 |
| GitHub user records | 1 | 9,114 | 7,484,607 |
| enwik8 | 1 | 1 | 100,000,000 |

- The first four groups come from [ferroflate's earlier benchmarks](bench/files.json) and were used while it was developed. Other projects chose the last four, which were not in those benchmarks: [Snappy's test data](https://github.com/google/snappy/tree/946606459314e55d029c85f9a8c46f8809467f0f/testdata), [nativejson-benchmark](https://github.com/miloyip/nativejson-benchmark), the [zstd project's GitHub sample](https://github.com/facebook/zstd/releases/tag/v1.1.3) and [enwik8](https://mattmahoney.net/dc/textdata.html).
- PNG files were decompressed to their filtered rows first. Each member of a ZIP file is its own stream. Rust packages appear both as `.crate` and as unpacked `.tar` files.
- Every stream got a new compressor. Groups with files whose streams average under 64 KiB were also timed with one reused compressor per file, on those files only. That makes 11 rows per table, and 88 cases across two tables and four CPUs.
- Seven configurations ran once in each position across seven rounds: ferroflate 0.2.5 at levels 6 and 7, libdeflate at levels 4, 5, 6 and 8, and ferroflate 0.2.4 at level 6. Inputs under 4 MiB were repeated until they reached 4 MiB. Each process warmed up once per file before the timed pass, with data in memory. Group times add up the median time of each file.
- Each run waited for an idle machine: at least 95% idle on the pinned CPU on Linux, at least 85% idle overall on macOS, and a load average of at most 4. The macOS runs were not pinned to a core. The Ryzen 5 ran under WSL2, where this does not measure Windows activity.
- Rust 1.99.0, except 1.96.1 on the M1. These were release builds from locked dependencies. ferroflate ran through the [proposed flate2 adapter](EVIDENCE-0.2.3.md#sirocco-043), which is not part of stock flate2. libdeflate ran directly through libdeflater 1.27.1.
- Python's zlib decoded every stream from the first round to the original bytes on each CPU. Later rounds had to produce identical output.
- This is the only full run on each CPU. A one-round trial on a Mac checked the harness first and is not included.
- [Timings for every file and round, output sizes, input hashes, run order and build identities](bench/four-cpus-0.2.5.json), including libdeflate levels 5 and 8. The harness for this run is not in the repository. [`bench/replay.py`](bench/README.md#similar-output-sizes) reruns the Silesia comparison with 0.2.4.

</details>
