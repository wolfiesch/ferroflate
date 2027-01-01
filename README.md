# ![ferroflate](https://raw.githubusercontent.com/wolfiesch/ferroflate/main/art/ferroflate.png)

Fast DEFLATE, zlib and gzip compression and decompression in safe Rust.

[![crates.io](https://img.shields.io/crates/v/ferroflate.svg)](https://crates.io/crates/ferroflate) [![docs.rs](https://img.shields.io/docsrs/ferroflate)](https://docs.rs/ferroflate) [![License: MIT AND BSD-3-Clause](https://img.shields.io/crates/l/ferroflate.svg)](#license)

- **Fast.** On 84 files, ferroflate decompresses 2.8 to 3.0 times as fast as miniz_oxide, flate2's default engine. At level 6 it compresses 3.7 to 4.3 times as fast and writes 0.1% more bytes in total.
- **Safe.** The library forbids `unsafe` code. Its two dependencies, `simd-adler32` and `crc32fast`, use some for the zlib and gzip checksums.
- **Portable.** Builds with Rust 1.67 and without `std`. It needs no C compiler and no special CPU features.
- **Streaming.** Input and output can come in pieces of any size.

This crate is new, and the API may still change. [Try a round trip](#use) or see the [proposed opt-in flate2 backend](https://github.com/rust-lang/flate2-rs/pull/602). The backend is not part of flate2 1.2.0.

## Speed

[Replay the five-engine comparison](https://github.com/wolfiesch/ferroflate/blob/main/bench/README.md#trailer-replay) or [inspect the recorded results](https://github.com/wolfiesch/ferroflate/blob/main/EVIDENCE-0.2.3.md#five-engine-replay). The trailer uses whole Silesia files at level 6. The 84-file figures below come from the [original release benchmark](https://github.com/wolfiesch/ferroflate/blob/main/EVIDENCE-0.2.3.md).

**Which version of sirocco?** The release charts and tables below use **0.4.2**. In a [separate comparison with 0.4.3](https://github.com/wolfiesch/ferroflate/blob/main/EVIDENCE-0.2.3.md#sirocco-043), ferroflate compressed 12 Silesia excerpts at 1.57 to 1.63 times the speed at level 6 and wrote 0.76% fewer bytes. **Sirocco decoded faster** on both machines. The excerpts, hardware and adapter differ from the release benchmarks.

![Speed relative to miniz_oxide on 84 files. Of the four Rust engines shown, ferroflate is fastest on average at decompression and at levels 1, 6 and 9 on both machines.](https://raw.githubusercontent.com/wolfiesch/ferroflate/main/charts/speed.svg)

How many times as fast ferroflate 0.2.3 is as three other Rust engines through [flate2](https://github.com/rust-lang/flate2-rs). Each speed is a geometric mean over 24 packages, 24 ZIP files and 36 PNG images. The percentages compare total output sizes.

| | | miniz_oxide (flate2's default) | zlib-rs | sirocco 0.4.2 |
|---|---|---|---|---|
| AMD Ryzen 9 9950X3D | Decompress | 2.83x | 1.79x | 1.37x |
|  | Compress, level 1 | 1.93x (10.5% smaller) | 1.23x (23.3% smaller) | 1.47x (0.8% smaller) |
|  | Compress, level 6 | 4.34x (0.1% larger) | 2.06x (0.4% smaller) | 1.48x (0.3% smaller) |
|  | Compress, level 9 | 5.49x (1.9% smaller) | 4.19x (1.3% smaller) | 1.28x (2.0% smaller) |
| Apple M1 | Decompress | 3.04x | 1.91x | 1.26x |
|  | Compress, level 1 | 1.76x (10.5% smaller) | 1.31x (23.3% smaller) | 1.39x (0.8% smaller) |
|  | Compress, level 6 | 3.72x (0.1% larger) | 2.03x (0.4% smaller) | 1.36x (0.3% smaller) |
|  | Compress, level 9 | 4.77x (1.9% smaller) | 3.80x (1.3% smaller) | 1.17x (2.0% smaller) |

At level 9, sirocco compresses 13 of the 36 PNGs and 3 of the 24 ZIP files faster on the Ryzen. On the M1 it wins on 13 PNGs and 6 ZIP files. One spreadsheet lifts ferroflate's ZIP average from 1.16x to 1.23x on the Ryzen and from 1.08x to 1.14x on the M1.

### Compression speed and size

![Speed and space saved on 84 files by ferroflate, sirocco, zlib-rs, miniz_oxide and zlib-ng on Ryzen and M1.](https://raw.githubusercontent.com/wolfiesch/ferroflate/main/charts/tradeoff.svg)

Each point is one engine at one compression level. A ring marks a setting on the Pareto frontier: no other tested setting on that machine is faster without making the output larger, or smaller without taking longer. The plots use the geometric mean of per-file speeds and the percentage of uncompressed input bytes saved overall.

### All twelve engines

![Speed relative to miniz_oxide on Silesia. On whole files, ferroflate leads at decompression and at compression levels 6 and 9. For 4 KiB pieces, zflate and ferroflate decompress at about the same speed on the Ryzen, and ferroflate is fastest on the M1.](https://raw.githubusercontent.com/wolfiesch/ferroflate/main/charts/engines.svg)

![Compression speed and space saved by all twelve engines on whole Silesia files. The single fdeflate setting expands the data and appears on a separate row.](https://raw.githubusercontent.com/wolfiesch/ferroflate/main/charts/silesia.svg)

These charts use the 12 Silesia files, so their numbers differ from the ones above. ferroflate, sirocco, zlib-rs, miniz_oxide and zlib-ng run through flate2. The benchmark calls deflate-turbo, zune-inflate, zenflate, zflate, giong-flate, fdeflate and libdeflate directly. zune-inflate's times include allocating a new buffer on each call.

- **Whole files.** Across both machines, ferroflate decompresses 1.13 to 3.67 times as fast as the other eleven engines. Against the ten with levels 6 and 9, it compresses 1.61 to 6.66 times as fast at level 6 and 1.27 to 6.45 times as fast at level 9.
- **Level 1.** fdeflate has one fast level designed for PNG data. On Silesia, it runs about 2.5 times as fast as ferroflate but writes 3.5 times as many bytes. The same level can mean a different amount of work in each engine.
- **Output size.** At level 6, ferroflate writes about 1.6% more bytes than libdeflate, deflate-turbo, zune-inflate, zenflate, zflate and giong-flate. At level 9, it writes the fewest bytes in total.
- **Short streams.** With a fresh decoder for each 4 KiB piece, ferroflate runs at 0.99 times zflate's speed on the Ryzen. For 1 KiB pieces, it runs at 0.98 times libdeflate's speed on the M1. Differences of about 2% can change with the compiler.

See [the full results and limitations](https://github.com/wolfiesch/ferroflate/blob/main/EVIDENCE-0.2.3.md). To repeat the measurements, run `python3 bench/bench.py`.

## Use

```toml
[dependencies]
ferroflate = "0.2"
```

```rust
use ferroflate::{inflate::Inflater, zlib};

let original = b"the quick brown fox ".repeat(100);
let compressed = zlib(&original, 6);

let mut decoder = Inflater::new(true); // expect a zlib header and checksum
let mut decoded = vec![0; original.len()];
assert!(decoder.decompress(&compressed, &mut decoded).unwrap());
assert_eq!(decoded, original);
```

The zlib format is the one inside PNG and PDF files. For raw DEFLATE, as used inside ZIP files, call `deflate` and `Inflater::new(false)`. For `.gz` files, call `gzip` and `gzip::Decoder`:

```rust
use ferroflate::{gzip, gzip::Decoder};

let original = b"the quick brown fox ".repeat(100);
let file = gzip(&original, 6);

let mut decoder = Decoder::new();
let mut decoded = vec![0; original.len()];
assert!(decoder.decompress(&file, &mut decoded).unwrap());
assert_eq!(decoded, original);
```

A gzip file can hold several streams, one after another. The decoder stops after each one: call `reset` and go on with the rest of the input.

To compress many separate inputs, reuse a `Deflater` and an output `Vec<u8>`. Each call appends a complete stream, so clear the `Vec` in between if you want one stream at a time.

### Levels

| Level | Good for |
|---|---|
| 0 | Storing without compression |
| 1, 2 | Speed |
| 3 to 5 | Fast with a better ratio |
| 6 | A good default |
| 7 to 9 | Favoring size over speed |
| 10 | The smallest output |

### Streaming

**Compress** with `Encoder::new(zlib, level)` or `Encoder::gzip(level)`. Each call to `compress` takes new input and output slices. Advance them by `Progress::consumed` and `Progress::written`, and pass `Flush::Finish` at the end until `done` is true. `Flush::Sync` lets a reader decode everything so far. `Flush::Full` also lets it start reading from that point.

**Decompress** with `inflate::Inflater::new(zlib)` or `gzip::Decoder::new()`. After each call to `decompress`, advance the slices by the changes in `total_in()` and `total_out()`. The stream is complete only when the call returns `Ok(true)`. With a small output slice, a call may read up to 64 KiB of output ahead, so check `can_read_without_input()` before you wait for more input.

### Several threads

To compress files from the command line on every core, use [wolf-zip](https://github.com/wolfiesch/ferroflate/tree/main/cli), which takes gzip's options.

`Deflater::deflate_part` compresses one part of an input, with what comes before it as history. Compress the parts on any threads in any order, and join the outputs in order to get one DEFLATE stream.

### Limits

- One-shot compression needs the whole input in memory. The streaming encoder buffers up to 512 KiB of input. If you pass everything in one first `Finish` call, it may buffer the whole result.
- Preset dictionaries are not supported. A zlib stream that needs one gives `Error::NeedDict` with its ID.
- For untrusted input, limit the total output yourself. An output slice limits only one call.
- Some old files state a smaller zlib window than they use. `Inflater::new_compatible` accepts them.

## Testing

- **Decompression** is fuzzed against C zlib. Both must return the same bytes and agree on whether the input is valid, whether it arrives whole or in pieces.
- **Compression** is fuzzed at every level. libdeflate and miniz_oxide must both unpack the result to the original data.
- **Determinism** is checked within a build. Reusing an encoder, resetting a stream or compressing parts independently must give the same bytes for the same input, settings and sequence of calls.
- **Compatibility** means existing decoders can read new streams. The default encoder may choose different bytes across releases. Only `Deflater::matching_blood()` must keep matching Blood byte for byte.
- **Streaming** is fuzzed by compressing in random steps and decompressing again.
- **gzip** files with random headers, parts and damage are fuzzed against C zlib in the same way.
- **The test suite** covers one-byte buffers, input cut off at every point, damaged streams and wrong checksums.

Compare compressed sizes and speed separately on the same benchmark inputs. [EVIDENCE.md](https://github.com/wolfiesch/ferroflate/blob/main/EVIDENCE.md#fuzzing) lists the fuzzing done for each version.

To fuzz it yourself, install `cargo-fuzz` and run `cargo +nightly fuzz run decode`, `reuse`, `gzip`, `stream`, `bytes`, `shapes`, `six` or `same`.

## Where it comes from

The compressor and decompressor started as a port from the standard library of the [Blood](https://github.com/anomalyco/blood) language, which in turn builds on [libdeflate](https://github.com/ebiggers/libdeflate) and [Zstandard](https://github.com/facebook/zstd). Both have changed since, to be faster and to compress charts and small files better.

`Deflater::matching_blood()` still writes the same bytes as Blood v0.0.22. Blood numbers its levels differently: its levels 0 to 9 are 0, 2, 1, 3, 4, 6, 7, 8, 9 and 10 here. To check this against Blood itself, build the program in `parity/` and run `bash parity/run.sh PATH_TO_BINARY`.

This project is independent of Blood and its authors.

## License

MIT for the port and for the Blood and libdeflate work it derives from, and BSD-3-Clause for the parts that follow Zstandard. [THIRD-PARTY-NOTICES.md](THIRD-PARTY-NOTICES.md) has the full texts. Keep it with binary distributions.
