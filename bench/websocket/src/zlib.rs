//! Raw DEFLATE with the C zlib, for any window size.

use std::ffi::{c_int, c_uint, CStr};
use std::mem::{size_of, MaybeUninit};

use libz_sys as z;

use crate::{Compressor, Decompressor, Flush};

pub fn version() -> &'static str {
    // SAFETY: zlib returns a static string.
    unsafe { CStr::from_ptr(z::zlibVersion()) }
        .to_str()
        .unwrap()
}

/// zlib's state points back to the stream, so it stays where it is.
struct Stream(*mut z::z_stream);

impl Stream {
    fn new(init: impl FnOnce(*mut z::z_stream) -> c_int) -> Result<Self, c_int> {
        // Zeros ask for the default allocators. The function pointers are only valid once
        // `init` has filled them in, so there is no `z_stream` value before that.
        let stream = Box::into_raw(Box::new(MaybeUninit::<z::z_stream>::zeroed()));
        match init(stream.cast()) {
            z::Z_OK => Ok(Self(stream.cast())),
            code => {
                // SAFETY: it came from a box, and zlib keeps nothing after a failure.
                drop(unsafe { Box::from_raw(stream) });
                Err(code)
            }
        }
    }

    /// Run `step` with `input` and an empty `buf`. Return its result and how much it wrote.
    fn step(
        &mut self,
        input: &mut &[u8],
        buf: &mut [u8],
        flush: c_int,
        step: unsafe extern "C" fn(*mut z::z_stream, c_int) -> c_int,
    ) -> (c_int, usize) {
        // SAFETY: the stream is initialized, and the pointers and lengths are from live slices.
        // zlib does not write to its input.
        let (code, left, room) = unsafe {
            let stream = self.0;
            (*stream).next_in = input.as_ptr().cast_mut();
            (*stream).avail_in = c_uint::try_from(input.len()).unwrap();
            (*stream).next_out = buf.as_mut_ptr();
            (*stream).avail_out = c_uint::try_from(buf.len()).unwrap();
            let code = step(stream, flush);
            (code, (*stream).avail_in, (*stream).avail_out)
        };
        *input = &input[input.len() - left as usize..];
        (code, buf.len() - room as usize)
    }
}

impl Drop for Stream {
    fn drop(&mut self) {
        // SAFETY: it came from a box, and the owner has ended the zlib stream.
        drop(unsafe { Box::from_raw(self.0) });
    }
}

pub struct Deflate(Stream);

impl Deflate {
    /// A compressor with a window of `1 << bits` bytes, or zlib's error code.
    pub fn new(level: u8, bits: u8) -> Result<Self, c_int> {
        // SAFETY: the stream is zeroed, and the version and size are those of the library.
        Stream::new(|stream| unsafe {
            z::deflateInit2_(
                stream,
                c_int::from(level.min(9)),
                z::Z_DEFLATED,
                -c_int::from(bits),
                8,
                z::Z_DEFAULT_STRATEGY,
                z::zlibVersion(),
                size_of::<z::z_stream>() as c_int,
            )
        })
        .map(Self)
    }
}

impl Compressor for Deflate {
    fn write(&mut self, mut input: &[u8], flush: Flush, width: usize, wire: &mut Vec<u8>) {
        let flush = match flush {
            Flush::None => z::Z_NO_FLUSH,
            Flush::Sync => z::Z_SYNC_FLUSH,
            Flush::Full => z::Z_FULL_FLUSH,
        };
        // zlib writes another marker when one ends exactly at the end of the buffer. It asks
        // for more than six bytes, or that would go on forever.
        let mut buf = vec![0; width.max(7)];
        loop {
            let (code, wrote) = self.0.step(&mut input, &mut buf, flush, z::deflate);
            // Z_BUF_ERROR only means that there was nothing to do.
            assert!(matches!(code, z::Z_OK | z::Z_BUF_ERROR), "deflate: {code}");
            wire.extend_from_slice(&buf[..wrote]);
            if wrote < buf.len() {
                assert!(input.is_empty());
                return;
            }
        }
    }

    fn reset(&mut self) {
        // SAFETY: the stream is initialized.
        assert_eq!(unsafe { z::deflateReset(self.0 .0) }, z::Z_OK);
    }
}

impl Drop for Deflate {
    fn drop(&mut self) {
        // SAFETY: the stream is initialized, and not used after this.
        unsafe { z::deflateEnd(self.0 .0) };
    }
}

pub struct Inflate(Stream);

impl Inflate {
    /// A decompressor with a window of `1 << bits` bytes, or zlib's error code.
    pub fn new(bits: u8) -> Result<Self, c_int> {
        // SAFETY: the stream is zeroed, and the version and size are those of the library.
        Stream::new(|stream| unsafe {
            z::inflateInit2_(
                stream,
                -c_int::from(bits),
                z::zlibVersion(),
                size_of::<z::z_stream>() as c_int,
            )
        })
        .map(Self)
    }
}

impl Decompressor for Inflate {
    fn read(&mut self, mut input: &[u8], width: usize, out: &mut Vec<u8>) -> Result<(), String> {
        let mut buf = vec![0; width];
        loop {
            let (code, wrote) = self
                .0
                .step(&mut input, &mut buf, z::Z_SYNC_FLUSH, z::inflate);
            out.extend_from_slice(&buf[..wrote]);
            match code {
                z::Z_OK => {}
                // Nothing to do, after output that filled the buffer.
                z::Z_BUF_ERROR => assert!(input.is_empty() && wrote == 0),
                z::Z_STREAM_END => {
                    self.reset();
                    if input.is_empty() {
                        return Ok(());
                    }
                    continue;
                }
                _ => {
                    // SAFETY: the stream is initialized, and messages are static strings.
                    let message = unsafe {
                        let message = (*self.0 .0).msg;
                        assert!(!message.is_null(), "inflate: {code}");
                        CStr::from_ptr(message)
                    };
                    return Err(message.to_string_lossy().into_owned());
                }
            }
            if input.is_empty() && wrote < width {
                return Ok(());
            }
        }
    }

    fn reset(&mut self) {
        // SAFETY: the stream is initialized.
        assert_eq!(unsafe { z::inflateReset(self.0 .0) }, z::Z_OK);
    }
}

impl Drop for Inflate {
    fn drop(&mut self) {
        // SAFETY: the stream is initialized, and not used after this.
        unsafe { z::inflateEnd(self.0 .0) };
    }
}
