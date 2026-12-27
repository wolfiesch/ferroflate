# wolf-zip

Compress and decompress `.gz` files on every core, with gzip's options. Written in safe Rust on top of [ferroflate](https://github.com/wolfiesch/ferroflate).

```console
cargo install wolf-zip
```

## Use

```console
wolf-zip big.log              # replaces big.log with big.log.gz
wolf-zip -d big.log.gz        # and back
tar c folder | wolf-zip -9 > folder.tar.gz
wolf-zip -p 4 -k big.log      # 4 threads, keep big.log
wolf-zip -d --max-output 1000000000 upload.gz   # fail if it holds more than 1 GB
```

Any gzip reader can read the files. The same input, level and block size give the same bytes on any number of threads.

To use it in place of gzip, link it under the names `gzip`, `gunzip` and `zcat` in a folder that comes first in your `PATH`.

### Limit the output of untrusted files

`--max-output N` works with `-d`, `-t` and `-l`. `N` is a number of bytes, without a unit, and can be 0. Each input file has its own limit, which covers all gzip members in it. Without the option there is no limit.

A file of exactly `N` bytes is fine. One with more is an error, and the exit code is 1. The compressed file and any existing output file then stay as they were, and wolf-zip goes on with the next file. At standard output, up to `N` bytes of the file may already have been written, so check the exit code before you use them. Input that `-cdf` passes on because it is not compressed has the same limit.

## Differences from GNU gzip

- **More levels.** `-0` stores without compressing, and `--level 10` gives the smallest files, slowly. `-6`, the default, and `-7` are the same: both use level 7 of ferroflate.
- **Decompression** decodes on one thread and writes on another. More threads do not help.
- **Not supported:** `.Z` and `.zip` files, `--rsyncable`, `--ascii`, and the date and checksum columns of `-lv`.

## License

The same as ferroflate: MIT and BSD-3-Clause. THIRD-PARTY-NOTICES.md has the full texts. Keep it with binary distributions.
