//! `Encoder` and `Inflater` against zlib.

use websocket_interop::{tests, zlib, Native};

tests!(Native);

#[test]
fn the_peer_is_the_bundled_zlib() {
    let version = zlib::version();
    assert!(
        version.starts_with("1.") && !version.contains('-'),
        "{version}"
    );
}

/// RFC 7692 allows 8 bits, but zlib refuses to compress a raw stream with them. It can read one.
#[test]
fn zlib_cannot_compress_with_eight_bits() {
    assert_eq!(zlib::Deflate::new(6, 8).err(), Some(-2));
    assert!(zlib::Inflate::new(8).is_ok());
}
