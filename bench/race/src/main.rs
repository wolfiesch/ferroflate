use std::{fs, hint::black_box, time::Instant};

#[cfg(not(feature = "libdeflate"))]
fn encode(input: &[u8], out: &mut [u8]) -> usize {
    use flate2::{Compress, Compression, FlushCompress, Status};
    let mut codec = Compress::new(Compression::new(6), false);
    let status = codec.compress(input, out, FlushCompress::Finish).unwrap();
    assert_eq!(status, Status::StreamEnd);
    assert_eq!(codec.total_in(), input.len() as u64);
    codec.total_out() as usize
}

#[cfg(feature = "libdeflate")]
fn encode(input: &[u8], out: &mut [u8]) -> usize {
    use libdeflater::{CompressionLvl, Compressor};
    let mut codec = Compressor::new(CompressionLvl::new(6).unwrap());
    codec.deflate_compress(input, out).unwrap()
}

fn main() {
    let names: Vec<_> = std::env::args().skip(1).collect();
    assert_eq!(names.len(), 12);
    let inputs: Vec<_> = names.iter().map(|name| fs::read(name).unwrap()).collect();
    let mut outputs: Vec<_> = inputs.iter().map(|x| vec![0u8; x.len() + x.len()/8 + 65536]).collect();
    let mut sizes = [0; 12];
    let mut timings = [[0u128; 12]; 2];
    for (pass, times) in timings.iter_mut().enumerate() {
        for (i, (input, out)) in inputs.iter().zip(&mut outputs).enumerate() {
            let start = Instant::now();
            let n = encode(black_box(input), black_box(out));
            times[i] = start.elapsed().as_nanos();
            if pass == 0 { sizes[i] = n; } else { assert_eq!(sizes[i], n); }
            black_box(&out[..n]);
        }
    }
    for (i, out) in outputs.iter().enumerate() {
        fs::write(format!("out/{i}"), &out[..sizes[i]]).unwrap();
    }
    println!("{:?}", timings);
}
