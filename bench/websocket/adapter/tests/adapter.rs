//! flate2's `Compress` and `Decompress` on ferroflate, against zlib.

use flate2::{Compress, Compression, Decompress, FlushCompress, FlushDecompress, Status};
use websocket_interop::{tests, Codec, Compressor, Decompressor, Flush};

struct Adapter;
struct Deflate(Compress);
struct Inflate(Decompress);

impl Codec for Adapter {
    type Compressor = Deflate;
    type Decompressor = Inflate;

    fn compressor(level: u8) -> Deflate {
        Deflate(Compress::new(Compression::new(level.into()), false))
    }

    fn decompressor() -> Inflate {
        Inflate(Decompress::new(false))
    }
}

impl Compressor for Deflate {
    fn write(&mut self, mut input: &[u8], flush: Flush, width: usize, wire: &mut Vec<u8>) {
        let flush = match flush {
            Flush::None => FlushCompress::None,
            Flush::Sync => FlushCompress::Sync,
            Flush::Full => FlushCompress::Full,
        };
        let mut buf = vec![0; width];
        loop {
            let before = (self.0.total_in(), self.0.total_out());
            let status = self.0.compress(input, &mut buf, flush).unwrap();
            assert_ne!(status, Status::StreamEnd);
            let wrote = (self.0.total_out() - before.1) as usize;
            input = &input[(self.0.total_in() - before.0) as usize..];
            wire.extend_from_slice(&buf[..wrote]);
            if wrote < width {
                assert!(input.is_empty());
                return;
            }
        }
    }

    fn reset(&mut self) {
        self.0.reset();
    }
}

impl Decompressor for Inflate {
    fn read(&mut self, mut input: &[u8], width: usize, out: &mut Vec<u8>) -> Result<(), String> {
        let mut buf = vec![0; width];
        loop {
            let before = (self.0.total_in(), self.0.total_out());
            let status = self
                .0
                .decompress(input, &mut buf, FlushDecompress::Sync)
                .map_err(|error| error.to_string())?;
            let wrote = (self.0.total_out() - before.1) as usize;
            input = &input[(self.0.total_in() - before.0) as usize..];
            out.extend_from_slice(&buf[..wrote]);
            match status {
                Status::StreamEnd => {
                    self.0.reset(false);
                    if input.is_empty() {
                        return Ok(());
                    }
                }
                Status::BufError => {
                    assert!(input.is_empty(), "the decoder is stuck");
                    return Ok(());
                }
                Status::Ok if input.is_empty() && wrote < width => return Ok(()),
                Status::Ok => {}
            }
        }
    }

    fn reset(&mut self) {
        self.0.reset(false);
    }
}

tests!(Adapter);
