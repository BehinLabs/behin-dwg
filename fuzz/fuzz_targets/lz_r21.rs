//! R21 LZ77: decompression never panics, compression round-trips.
#![no_main]
use behin_dwg::compress::lz_r21;
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let _ = lz_r21::decompress(data, 0x7400);
    let c = lz_r21::compress(data);
    assert_eq!(lz_r21::decompress(&c, data.len()).unwrap(), data);
});
