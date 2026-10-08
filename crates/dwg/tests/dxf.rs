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
