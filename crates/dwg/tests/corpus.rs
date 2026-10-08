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

const R13_FAMILY: [&str; 4] = [
    "example_r13.dwg",
    "example_r14.dwg",
    "example_2000.dwg",
    "sample_2000.dwg",
];

#[test]
fn r13_family_classes() {
    for name in R13_FAMILY {
        let Some(file) = corpus(name) else { continue };
        let s = dwg::container::read(&file).unwrap();
        let c = dwg::sections::Classes::read(&s.classes, s.version, &s.info)
            .unwrap_or_else(|e| panic!("{name}: {e}"));
        eprintln!(
            "{name}: {} classes, trailing {} bits; first {:?}; last {:?}",
            c.classes.len(),
            c.trailing.bit_len(),
            c.classes.first().map(|c| &c.dxf_name),
            c.classes.last().map(|c| (&c.dxf_name, c.number))
        );
        assert_eq!(
            c.write(s.version, &s.info).unwrap(),
            s.classes,
            "{name}: classes round trip"
        );
    }
}

#[test]
fn r13_family_object_map() {
    use dwg::bits::BitReader;
    for name in R13_FAMILY {
        let Some(file) = corpus(name) else { continue };
        let s = dwg::container::read(&file).unwrap();
        let map =
            dwg::sections::ObjectMap::read(&s.handles).unwrap_or_else(|e| panic!("{name}: {e}"));
        let out = map.write();
        if out != s.handles {
            let first = out.iter().zip(&s.handles).position(|(a, b)| a != b);
            panic!(
                "{name}: object map differs: ours {} bytes, file {} bytes, first diff {first:?}; ours {:02x?} file {:02x?}",
                out.len(),
                s.handles.len(),
                &out[first.unwrap_or(0).saturating_sub(4)..][..12],
                &s.handles[first.unwrap_or(0).saturating_sub(4)..][..12]
            );
        }
        // Each location must hold an object whose own handle is the key.
        let mut bad = 0;
        for &(h, loc) in &map.entries {
            let mut r = BitReader::new(&s.objects);
            r.set_position(loc * 8).unwrap();
            let _size = r.ms().unwrap();
            let start = r.position();
            let _ty = r.bs().unwrap();
            if s.version >= dwg::Version::R2000 {
                let _bits = r.rl().unwrap();
            }
            let own = r.handle().unwrap();
            if own.value != h.0 {
                bad += 1;
                if bad < 5 {
                    eprintln!(
                        "{name}: map says {h:?} at {loc}, object has {own:?} (start bit {start})"
                    );
                }
            }
        }
        eprintln!(
            "{name}: {} objects in map, {bad} mismatched, tail {} bytes",
            map.entries.len(),
            map.tail.len()
        );
        assert_eq!(bad, 0);
    }
}
