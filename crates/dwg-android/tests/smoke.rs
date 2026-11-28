//! Opens a drawing and draws it through the exported API (on the host).
//! `DWG_ANDROID_SAMPLE=path cargo test -p dwg-android`; skipped without it.

use dwg_android::{Drawing, ScreenView};

#[test]
fn open_and_render() {
    let Ok(path) = std::env::var("DWG_ANDROID_SAMPLE") else {
        return;
    };
    let d = Drawing::open(path).unwrap();
    assert!(!d.layouts().is_empty());
    // The layout it opens on exists, and draws.
    let start = d.default_layout();
    assert!((start as usize) < d.layouts().len());
    let w = d.initial_window(0).unwrap();
    let f = d.render(0, w, 800, false).unwrap();
    assert_eq!(f.width, 800);
    assert_eq!(f.rgba.len(), (f.width * f.height * 4) as usize);
    // Something besides the white background was drawn.
    assert!(
        f.rgba
            .as_chunks::<4>()
            .0
            .iter()
            .any(|p| p[..3] != [255, 255, 255])
    );
    // The GPU buffers build without a GL context.
    let t = std::time::Instant::now();
    d.gpu_scene(0, false, 0.0, 90.0).unwrap();
    eprintln!("gpu scene: {:?}", t.elapsed());
}

/// Every format writes something that starts as its format should, and a DWG
/// written at another version reads back.
#[test]
fn export_formats() {
    let Ok(path) = std::env::var("DWG_ANDROID_SAMPLE") else {
        return;
    };
    let d = Drawing::open(path).unwrap();
    assert!(d.versions().iter().any(|v| v.key == "R2018"));
    assert!(d.papers().iter().any(|p| p == "A4"));
    let a = d.initial_angle(0);
    let out = |format: &str, version: Option<&str>, paper: Option<&str>| {
        d.export(
            0,
            format.to_string(),
            version.map(str::to_string),
            false,
            paper.map(str::to_string),
            512,
            a,
            "EPSG:3857".to_string(),
            "drawing".to_string(),
            None,
        )
    };
    assert!(out("svg", None, None).unwrap().starts_with(b"<"));
    assert!(out("pdf", None, Some("A4")).unwrap().starts_with(b"%PDF"));
    assert!(out("png", None, None).unwrap().starts_with(b"\x89PNG"));
    assert!(out("dxf", Some("R2000"), None).unwrap().len() > 100);
    assert!(
        out("dxf binary", Some("R2000"), None)
            .unwrap()
            .starts_with(b"AutoCAD Binary DXF")
    );
    let dwg = out("dwg", Some("R2000"), None).unwrap();
    assert!(dwg.starts_with(b"AC1015"));
    let f = std::env::temp_dir().join("dwg-android-export-test.dwg");
    std::fs::write(&f, &dwg).unwrap();
    assert!(Drawing::open(f.to_string_lossy().into_owned()).is_ok());
    assert!(out("bogus", None, None).is_err());
}

/// Exporting a picked entity writes less than the whole drawing, in every
/// format that can hold a selection.
#[test]
fn export_selection() {
    let Ok(path) = std::env::var("DWG_ANDROID_SAMPLE") else {
        return;
    };
    let d = Drawing::open(path).unwrap();
    let a = d.initial_angle(0);
    let w = d.initial_window(0).unwrap();
    let view = ScreenView {
        center_x: (w.min_x + w.max_x) / 2.0,
        center_y: (w.min_y + w.max_y) / 2.0,
        units_per_pixel: ((w.max_x - w.min_x) / 1000.0).max(1e-9),
        rotation: 0.0,
    };
    let Some(h) = (0..20)
        .flat_map(|i| (0..20).map(move |j| (i, j)))
        .find_map(|(i, j)| {
            d.pick_at(
                0,
                a,
                view,
                25.0 + 50.0 * i as f64,
                25.0 + 50.0 * j as f64,
                1000.0,
                1000.0,
            )
        })
    else {
        return;
    };
    let export = |format: &str, selection| {
        d.export(
            0,
            format.to_string(),
            Some("R2000".to_string()),
            false,
            None,
            512,
            a,
            "EPSG:3857".to_string(),
            "drawing".to_string(),
            selection,
        )
        .unwrap()
    };
    for format in ["dxf", "svg"] {
        let (all, one) = (export(format, None), export(format, Some(h)));
        assert!(
            !one.is_empty() && one.len() < all.len(),
            "{format}: {} vs {}",
            one.len(),
            all.len()
        );
    }
    assert!(export("dwg", Some(h)).starts_with(b"AC1015"));
}

/// A drawing with embedded pictures (`DWG_ANDROID_PICTURES=path`, e.g. one
/// with OLE2FRAME photos) draws them on the CPU: the frame is not what the
/// shapes alone make.
#[test]
fn pictures_are_drawn() {
    let Ok(path) = std::env::var("DWG_ANDROID_PICTURES") else {
        return;
    };
    let d = Drawing::open(path).unwrap();
    let start = d.default_layout();
    let w = d.initial_window(start).unwrap();
    let a = d.initial_angle(start);
    let f = d.render_at(start, a, w, 600, false, None).unwrap();
    // Photos are not flat colour: many distinct pixels.
    let distinct: std::collections::HashSet<[u8; 4]> = f
        .rgba
        .as_chunks::<4>()
        .0
        .iter()
        .map(|p| [p[0], p[1], p[2], p[3]])
        .collect();
    assert!(distinct.len() > 500, "{} colours", distinct.len());
}
