//! Whole-file parsing, plus everything a parsed drawing can decode or write.
#![no_main]
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    if let Ok(d) = behin_dwg::Drawing::from_bytes(data) {
        let _ = d.preview();
        let _ = d.data_storage();
        if let Ok(out) = d.to_bytes() {
            // What we write must read back.
            behin_dwg::Drawing::from_bytes(&out).expect("written file does not parse");
        }
    }
});
