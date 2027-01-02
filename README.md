# ![ferroflate](https://raw.githubusercontent.com/wolfiesch/ferroflate/main/art/ferroflate.png)

Fast DEFLATE, zlib and gzip compression and decompression in safe Rust.

[![crates.io](https://img.shields.io/crates/v/ferroflate.svg)](https://crates.io/crates/ferroflate) [![docs.rs](https://img.shields.io/docsrs/ferroflate)](https://docs.rs/ferroflate) [![License: MIT AND BSD-3-Clause](https://img.shields.io/crates/l/ferroflate.svg)](#license)

- **Fast.** On 84 files, ferroflate decompresses 2.8 to 3.0 times as fast as miniz_oxide, flate2's default engine. At level 6 it compresses 3.7 to 4.3 times as fast and writes 0.1% more bytes in total.
- **Safe.** The library forbids `unsafe` code. Its three dependencies use some: `simd-adler32` and `crc32fast` for the zlib and gzip checksums, and `bytemuck` to store match links faster on ARM.
- **Portable.** Builds with Rust 1.67 and without `std`. It needs no C compiler and no special CPU features.
- **Streaming.** Input and output can come in pieces of any size.

This crate is new, and the API may still change. [Try a round trip](#use) or see the [proposed opt-in flate2 backend](https://github.com/rust-lang/flate2-rs/pull/602). The backend is not part of flate2 1.2.0.

## Speed

[Replay the five-engine comparison](https://github.com/wolfiesch/ferroflate/blob/main/bench/README.md#trailer-replay) or [inspect the recorded results](https://github.com/wolfiesch/ferroflate/blob/main/EVIDENCE-0.2.4.md#five-engine-replay) for 0.2.4. The trailer uses whole Silesia files at level 6. The 84-file figures below come from the [original release benchmark](https://github.com/wolfiesch/ferroflate/blob/main/EVIDENCE-0.2.3.md).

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

### Rebuilding and pushing container images

After a source change, how much time can faster gzip save from the start of `go build` until the registry accepts the image? We compared BuildKit's default gzip writer with an experimental parallel writer using [ferroflate 0.2.3](https://crates.io/crates/ferroflate/0.2.3) at level 7. The results measure the whole integration, including parallelism. Stock BuildKit doesn't ship this writer.

Each cell shows the median percentage of time saved across four paired runs. Negative means slower. The controlled link ran at 100 Mb/s with a 60 ms round trip. On the local and controlled links, the experimental writer won all four pairs in every row.

| Host | Application | Local | Controlled | Remote | Remote wins |
|---|---|---:|---:|---:|---:|
| Apple M4 Pro (ARM64) | GoAWK | 28.3% | 8.5% | 17.1% | 3/4 |
| | vmauth | 31.2% | 13.7% | 17.9% | 4/4 |
| | esbuild | 7.6% | 6.7% | −2.4% | 1/4 |
| AMD Ryzen 9 9950X3D (AMD64) | GoAWK | 27.3% | 9.7% | 17.7% | 4/4 |
| | vmauth | 33.1% | 14.2% | 32.1% | 3/4 |
| | esbuild | 9.5% | 6.8% | 9.7% | 4/4 |

The changed layers were 1.2% to 2.4% smaller. Remote upload times varied enough to outweigh compression savings. For esbuild on the M4 Pro, the gzip writer saved 212 ms but the upload took 228 ms longer, both paired medians.

On January 1, 2027, we ran Go 1.27.1 and BuildKit `7cbc3e44` in Linux guests with four virtual CPUs and pushed to Distribution 3.1.5. Each writer started with fresh caches in each pair. We timed a cold build, an unchanged rebuild and then the source change shown above. Cold builds saved much less time, and unchanged rebuilds showed no consistent benefit.

## Use

```toml
[dependencies]
ferroflate = "0.2"
```

```rust
use ferroflate::{unzlib, zlib};

let original = b"the quick brown fox ".repeat(100);
let compressed = zlib(&original, 6);
let decoded = unzlib(&compressed, 16 * 1024 * 1024).unwrap();
assert_eq!(decoded, original);
```

The second argument to `unzlib` is the most output to allow, in bytes. You don't need to know the original size. If it exceeds the limit, you get `DecompressError::OutputLimit`. At exactly the limit the decoder still checks the end of the stream and its checksum.

| Format | Compress | Decode to a `Vec` | Decode into a slice |
|---|---|---|---|
| Raw DEFLATE, as in ZIP entries | `deflate` | `undeflate` | `undeflate_into` |
| zlib, as in PNG and PDF files | `zlib` | `unzlib` | `unzlib_into` |
| gzip | `gzip` | `gunzip` | `gunzip_into` |

Pass a complete stream. Both gzip functions decode all members under one limit. These decoders reject truncated input and trailing data, including padding. For a stream embedded in a larger input, use the streaming decoders below.

If you already have an output buffer, its length sets the limit. Use only the returned number of bytes. The decoder may also write into the unused part of the slice.

```rust
use ferroflate::{unzlib_into, zlib};

let compressed = zlib(b"hello", 6);
let mut buffer = [0; 1024];
let len = unzlib_into(&compressed, &mut buffer).unwrap();
assert_eq!(&buffer[..len], b"hello");
```

On `DecompressError::OutputLimit` the buffer holds the start of the data. Don't rely on a checksum until decoding succeeds.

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

With `std`, a thread can save one set of buffers from a finished encoder for the next one. Call `Encoder::set_cache_enabled(true)` on each thread that writes many streams, such as the members of a ZIP file. The cache is off by default, because the saved memory can slow down reading archives on the same thread. It holds at most 2 MiB of idle buffer capacity per thread (up to 32 MiB for 16 workers). Buffers can retain earlier input and are not wiped. `Encoder::set_cache_enabled(false)` releases them. `no_std` builds have no thread cache.

Version 0.2.4 had this cache on by default, and 0.2.5 turned it off. Measured with 24 ZIP files through flate2 and the zip crate:

| | Writing ZIP files with the cache off (0.2.5 vs 0.2.4) | Slowest unzip with the cache on (0.2.4 vs 0.2.3) |
|---|---|---|
| Ryzen 9 9950X3D, Linux with glibc | 2% to 4% slower, one file 13% | 33% slower |
| Ryzen 9 9950X3D, Linux with musl | 41% to 55% slower, one file takes 2.3 times as long | 12% slower |
| Apple M1, macOS 15 | 5% to 6% slower, one file 15% | 13% slower |
| Apple M4 Pro, macOS 26 | 2% to 6% slower, one file 16% | 6% slower |

With the cache off, unzipping the 24 files was 1% to 3% faster than with 0.2.3 in all four setups. With musl, one file took 7% to 8% longer when it was unzipped a second time, and writing was about as fast as with 0.2.3. The musl programs were static builds with Rust's bundled musl and its default allocator. With musl, `Encoder::set_cache_enabled(true)` cuts writing time by 29% to 36%, which matches 0.2.4. Six of the 24 files then take longer to unzip on the same thread than with 0.2.3, up to 14%.

Programs built for musl with mimalloc or jemalloc wrote the same ZIP files in 39% to 52% less time than with musl's own allocator, and unzipped them in 43% to 49% less. With either one, writing is 2% to 4% slower than with 0.2.4 by default. With mimalloc, one short unzip took 12% longer than with 0.2.3, because its output reached into a new block of memory. Whether that happens depends on the program's memory layout. With jemalloc, three files take up to 28% longer to unzip, but only with the cache on. Other allocators were not measured. See the [0.2.5 release notes](https://github.com/wolfiesch/ferroflate/releases/tag/v0.2.5).

**Decompress** with `inflate::Inflater::new(zlib)` or `gzip::Decoder::new()`. After each call to `decompress`, advance the slices by the changes in `total_in()` and `total_out()`. The stream is complete only when the call returns `Ok(true)`. With a small output slice, a call may read up to 64 KiB of output ahead, so check `can_read_without_input()` before you wait for more input.

`gzip::Decoder` stops after one member. Call `reset` to read another. To bound output even when the decoder reads ahead, use `LimitedInflater::new(zlib, max_output)` or `LimitedGzipDecoder::new(max_output)`. Call `next_member` on the limited gzip decoder to keep the same cumulative limit and byte counts across members.

### Rust I/O

With the default `std` feature, use `Read` and `Write` with files, sockets or in-memory buffers:

```rust
use ferroflate::{read::GzDecoder, write::GzEncoder};
use std::io::{self, Write};

fn main() -> io::Result<()> {
    let mut writer = GzEncoder::new(Vec::new(), 6);
    writer.write_all(b"hello")?;
    let compressed = writer.finish()?;

    let mut reader = GzDecoder::with_limit(&compressed[..], 1024);
    let mut decoded = Vec::new();
    io::copy(&mut reader, &mut decoded)?;
    assert_eq!(decoded, b"hello");
    Ok(())
}
```

Use `ZlibDecoder` and `ZlibEncoder` for zlib, or `DeflateDecoder` and `DeflateEncoder` for raw DEFLATE. Call `finish` to write the last block and trailer and recover the writer. Dropping the encoder won't finish it. Flush the underlying writer separately if needed.

Read to EOF to check the trailer. `GzDecoder` reads one member; `MultiGzDecoder` reads them all. All four decoders take an optional output limit in bytes. Use `new` for no limit or `with_limit` for a cap across the whole output, including all gzip members. If there's more, you get the allowed bytes, then an `InvalidData` error containing `DecompressError::OutputLimit`.

For a stream followed by other data, use `bufread` with a `BufRead` source such as a `BufReader` or a byte slice. The single-stream decoders leave the next byte in that source. With `read` instead, call `into_parts` and use the returned buffered bytes before reading from the underlying reader.

To reuse an encoder, call `reset` with the next sink. It finishes the current stream and returns the old sink. Each stream starts with an empty history at the same compression level. If finishing fails, the encoder keeps the old sink. Retry with `writer.reset(error.sink)` to use the same replacement.

```rust
use ferroflate::{bufread::GzDecoder, write::GzEncoder};
use std::io::{self, Read, Write};

fn main() -> io::Result<()> {
    let mut writer = GzEncoder::new(Vec::new(), 6);
    writer.write_all(b"first")?;
    let mut file = writer.reset(Vec::new())?;
    writer.write_all(b"second")?;
    file.extend(writer.finish()?);

    let mut source = file.as_slice();
    let mut text = String::new();
    GzDecoder::with_limit(&mut source, 5).read_to_string(&mut text)?;
    assert_eq!(text, "first");
    GzDecoder::new(&mut source).read_to_string(&mut text)?;
    assert_eq!(text, "firstsecond");
    Ok(())
}
```

### Several threads

To compress files from the command line on every core, use [wolf-zip](https://github.com/wolfiesch/ferroflate/tree/main/cli), which takes gzip's options.

`Deflater::deflate_part` compresses one part of an input, with what comes before it as history. Compress the parts on any threads in any order, and join the outputs in order to get one DEFLATE stream.

### Limits

- One-shot compression needs the whole input in memory. A first `Flush::Finish` with room for output takes all the input and may buffer the whole compressed result. Drain it with empty input until `done`. To bound buffering, feed smaller pieces with `Flush::None` before finishing.
- Preset dictionaries are not supported. A zlib stream that needs one gives `Error::NeedDict` with its ID.
- For untrusted input, use the one-shot functions, the limited streaming decoders or `with_limit` on the `read` and `bufread` adapters. Stopping after a fixed number of bytes with `Read::take` alone won't tell you if there's more output or a bad trailer.
- `undeflate`, `unzlib` and `gunzip` return `DecompressError::AllocationFailed` if they can't reserve space for the output `Vec`. For large files, especially on 32-bit systems, use a limited streaming decoder with a reusable buffer.
- Some old files state a smaller zlib window than they use. `Inflater::new_compatible` accepts them.

## Testing

- **Decompression** is fuzzed against C zlib. Both must return the same bytes and agree on whether the input is valid, whether it arrives whole or in pieces.
- **Compression** is fuzzed at every level. libdeflate and miniz_oxide must both unpack the result to the original data.
- **Determinism** is checked within a build. Reusing an encoder, resetting a stream or compressing parts independently must give the same bytes for the same input, settings and sequence of calls.
- **Compatibility** means existing decoders can read new streams. The default encoder may choose different bytes across releases. `Deflater::matching_blood()` preserves Blood's bytes. For identifiers derived from miniz_oxide 0.8.9 level 9 streams, enable `miniz-compat` and use `MinizEncoder` without intermediate flushes. This native encoder is opt-in and does not change the default output.
- **Streaming** is fuzzed by compressing in random steps and decompressing again. The `large` target starts with `Flush::Finish` on inputs around and above 2 MiB, varies output space and resets encoders with pending output.
- **gzip** files with random headers, parts and damage are fuzzed against C zlib in the same way.
- **Output limits** are checked against C zlib, including limits reached between gzip members or exactly at a checksum.
- **Rust I/O** is fuzzed with short reads and writes, interruptions and retries. The tests check unused input, flushed output and the final stream.
- **The test suite** covers one-byte buffers, input cut off at every point, damaged streams and wrong checksums.

Compare compressed sizes and speed separately on the same benchmark inputs. See [fuzzing results through 0.2.3](https://github.com/wolfiesch/ferroflate/blob/main/EVIDENCE.md#fuzzing).

To fuzz it yourself, install `cargo-fuzz` and run `cargo +nightly fuzz run decode`. For a different target, replace `decode` with `limits`, `read`, `write`, `reuse`, `gzip`, `stream`, `large`, `bytes`, `shapes`, `six` or `same`.

## Where it comes from

The compressor and decompressor started as a port from the standard library of the [Blood](https://github.com/anomalyco/blood) language, which in turn builds on [libdeflate](https://github.com/ebiggers/libdeflate) and [Zstandard](https://github.com/facebook/zstd). Both have changed since, to be faster and to compress charts and small files better.

`Deflater::matching_blood()` still writes the same bytes as Blood v0.0.22. Blood numbers its levels differently: its levels 0 to 9 are 0, 2, 1, 3, 4, 6, 7, 8, 9 and 10 here. To check this against Blood itself, build the program in `parity/` and run `bash parity/run.sh PATH_TO_BINARY`.

This project is independent of Blood and its authors.

## License

MIT for the port and for the Blood and libdeflate work it derives from, and BSD-3-Clause for the parts that follow Zstandard. [THIRD-PARTY-NOTICES.md](THIRD-PARTY-NOTICES.md) has the full texts. Keep it with binary distributions.
