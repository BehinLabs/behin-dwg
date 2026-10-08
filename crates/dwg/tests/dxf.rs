//! DXF tests over the sample files in `corpus/libredwg/*.dxf`.

use std::path::PathBuf;

use dwg::dxf::tags;

fn samples() -> Vec<(String, Vec<u8>)> {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../corpus/libredwg");
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut v: Vec<_> = entries
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|e| e == "dxf"))
        .map(|p| {
            (
                p.file_name().unwrap().to_string_lossy().into_owned(),
                std::fs::read(&p).unwrap(),
            )
        })
        .collect();
    v.sort();
    v
}

/// Every sample parses, and re-encoding as ASCII or binary DXF reads back the
/// same tags.
#[test]
fn tags_roundtrip() {
    let mut n = 0;
    for (name, data) in samples() {
        let (t, enc) = tags::read(&data).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert!(t.last().is_some_and(|t| t.is(0, "EOF")), "{name}: no EOF");
        let (a, _) = tags::read(&tags::write_ascii(&t, enc)).unwrap();
        assert_eq!(a, t, "{name}: ASCII");
        let (b, _) = tags::read(&tags::write_binary(&t, enc)).unwrap();
        assert_eq!(b, t, "{name}: binary");
        n += t.len();
    }
    eprintln!("{n} tags");
}

fn dwg_samples() -> Vec<(String, dwg::Drawing)> {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../corpus/libredwg");
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut v: Vec<_> = entries
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|e| e == "dwg"))
        .map(|p| {
            (
                p.file_name().unwrap().to_string_lossy().into_owned(),
                dwg::Drawing::open(&p).unwrap(),
            )
        })
        .collect();
    v.sort_by(|a, b| a.0.cmp(&b.0));
    v
}

/// DWG → DXF: the output parses, has every section, unique handles and a
/// handle seed above every handle.
#[test]
fn dwg_to_dxf_structure() {
    for (name, d) in dwg_samples() {
        let (bytes, report) = dwg::dxf::write::write(&d, &Default::default()).unwrap();
        let (t, _) = tags::read(&bytes).unwrap_or_else(|e| panic!("{name}: {e}"));
        let sections: Vec<&str> = t
            .windows(2)
            .filter(|w| w[0].is(0, "SECTION"))
            .filter_map(|w| w[1].value.as_str())
            .collect();
        assert_eq!(
            sections,
            [
                "HEADER", "CLASSES", "TABLES", "BLOCKS", "ENTITIES", "OBJECTS"
            ],
            "{name}"
        );
        let seed = t
            .windows(2)
            .find(|w| w[0].is(9, "$HANDSEED"))
            .and_then(|w| w[1].value.as_handle())
            .unwrap_or_else(|| panic!("{name}: no $HANDSEED"));
        let mut seen = std::collections::HashSet::new();
        let mut in_header = true;
        for (i, tag) in t.iter().enumerate() {
            if tag.is(0, "ENDSEC") {
                in_header = false;
            }
            if !in_header && (tag.code == 5 || tag.code == 105) && i > 0 && t[i - 1].code == 0 {
                let h = tag.value.as_handle().unwrap();
                assert!(seen.insert(h), "{name}: handle {h:X} twice");
                assert!(h < seed, "{name}: handle {h:X} not below the seed {seed:X}");
            }
        }
        eprintln!(
            "{name}: {} objects, skipped {:?}",
            seen.len(),
            report.skipped.iter().map(|s| s.1).sum::<usize>()
        );
    }
}
