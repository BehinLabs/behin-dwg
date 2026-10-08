//! Tests against the sample drawings fetched by `tests/fetch-corpus.sh`.
//! Files that are missing are skipped, so these pass in a fresh checkout.

use std::path::PathBuf;

fn corpus(name: &str) -> Option<Vec<u8>> {
    let p = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../corpus/libredwg")
        .join(name);
    std::fs::read(p).ok()
}

#[test]
fn r13_family_headers() {
    for name in [
        "example_r13.dwg",
        "example_r14.dwg",
        "example_2000.dwg",
        "sample_2000.dwg",
    ] {
        let Some(file) = corpus(name) else { continue };
        let s = dwg::container::read(&file).unwrap_or_else(|e| panic!("{name}: {e}"));
        let h = dwg::sections::Header::read(&s.header, s.version, &s.info)
            .unwrap_or_else(|e| panic!("{name}: {e}"));
        eprintln!(
            "{name}: {} vars, HANDSEED={:?} CLAYER={:?} DIMSCALE={:?} LTSCALE={:?} BLOCK_RECORD_MODEL_SPACE={:?} EXTMAX={:?}",
            h.vars.len(),
            h.handle("HANDSEED"),
            h.handle("CLAYER"),
            h.f64("DIMSCALE"),
            h.f64("LTSCALE"),
            h.handle("BLOCK_RECORD_MODEL_SPACE"),
            h.get("EXTMAX")
        );
    }
}

#[test]
fn r13_family_header_roundtrip() {
    for name in [
        "example_r13.dwg",
        "example_r14.dwg",
        "example_2000.dwg",
        "sample_2000.dwg",
    ] {
        let Some(file) = corpus(name) else { continue };
        let s = dwg::container::read(&file).unwrap();
        let h = dwg::sections::Header::read(&s.header, s.version, &s.info).unwrap();
        eprintln!("{name}: {} trailing bits", h.trailing.bit_len());
        let out = h.write(s.version, &s.info).unwrap();
        if out != s.header {
            let first = out.iter().zip(&s.header).position(|(a, b)| a != b);
            panic!(
                "{name}: header differs (ours {} bytes, file {} bytes, first diff at {first:?})",
                out.len(),
                s.header.len()
            );
        }
    }
}
