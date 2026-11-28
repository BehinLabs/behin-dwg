//! R18 LZ77: decompression never panics, compression round-trips.
#![no_main]
use behin_dwg::compress::lz_r18;
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let _ = lz_r18::decompress(data, 0x7400);
    if data.len() >= 4 {
        let c = lz_r18::compress(data).unwrap();
        assert_eq!(lz_r18::decompress(&c, data.len()).unwrap(), data);
    }
});
