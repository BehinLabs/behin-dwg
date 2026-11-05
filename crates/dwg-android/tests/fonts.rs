//! The SHX and TrueType fonts the app ships are used for a drawing that
//! names them.

use std::path::{Path, PathBuf};

use dwg_android::Drawing;

/// A shapes-1.0 SHX font whose only letter, "A", is a closed 8×8 box: drawn
/// unlike any TrueType "A".
fn box_font() -> Vec<u8> {
    let mut out = b"AutoCAD-86 shapes 1.0\r\n\x1a".to_vec();
    // Header shape: name, then above, below, modes, end.
    let head = b"boxfont\0\x08\x02\x00\x00".to_vec();
    // 8 north, 8 east, 8 south, 8 west, end.
    let a = b"A\0\x84\x80\x8c\x88\x00".to_vec();
    let shapes = [(0u16, head), (65u16, a)];
    out.extend(0u16.to_le_bytes());
    out.extend(255u16.to_le_bytes());
    out.extend((shapes.len() as u16).to_le_bytes());
    for (n, body) in &shapes {
        out.extend(n.to_le_bytes());
        out.extend((body.len() as u16).to_le_bytes());
    }
    for (_, body) in &shapes {
        out.extend(body);
    }
    out
}

/// A minimal R2000 DXF with one text in a style whose font is `BOXFONT.SHX`, and a
/// line so the window does not depend on how wide the text is measured.
const DXF: &str = "0\nSECTION\n2\nHEADER\n9\n$ACADVER\n1\nAC1015\n0\nENDSEC\n\
0\nSECTION\n2\nTABLES\n0\nTABLE\n2\nSTYLE\n70\n1\n\
0\nSTYLE\n2\nBOXED\n70\n0\n40\n0\n41\n1\n50\n0\n71\n0\n42\n10\n3\nBOXFONT.SHX\n4\n\n\
0\nENDTAB\n0\nENDSEC\n\
0\nSECTION\n2\nENTITIES\n\
0\nLINE\n8\n0\n10\n0\n20\n0\n30\n0\n11\n100\n21\n100\n31\n0\n\
0\nTEXT\n8\n0\n10\n10\n20\n40\n30\n0\n40\n40\n1\nAAA\n7\nBOXED\n\
0\nENDSEC\n0\nEOF\n";

fn scratch(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("dwg-android-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn frame(drawing: &Path, font_dirs: Vec<String>) -> Vec<u8> {
    let d = Drawing::open_with_fonts(drawing.to_string_lossy().into_owned(), font_dirs).unwrap();
    let w = d.initial_window(0).unwrap();
    d.render(0, w, 400, false).unwrap().rgba
}

#[test]
fn shipped_shx_fonts_are_used() {
    // The drawing's folder holds no fonts; the "shipped" folder does, one
    // level down (the app's copy is `files/shx/`).
    let drawings = scratch("drawing");
    let shipped = scratch("shipped");
    std::fs::create_dir_all(shipped.join("shx")).unwrap();
    std::fs::write(shipped.join("shx/BOXFONT.SHX"), box_font()).unwrap();
    let path = drawings.join("boxed.dxf");
    std::fs::write(&path, DXF).unwrap();

    let without = frame(&path, Vec::new());
    let with = frame(&path, vec![shipped.to_string_lossy().into_owned()]);
    // The font's strokes (and the extents they give) differ from the
    // fallback's; a folder without the font changes nothing.
    assert_ne!(without, with, "the shipped SHX font changed nothing");
    let empty = scratch("empty");
    assert_eq!(
        frame(&path, vec![empty.to_string_lossy().into_owned()]),
        without
    );
    std::fs::remove_dir_all(empty).unwrap();
    // `open` is `open_with_fonts` without folders.
    let plain = Drawing::open(path.to_string_lossy().into_owned()).unwrap();
    let w = plain.initial_window(0).unwrap();
    assert_eq!(plain.render(0, w, 400, false).unwrap().rgba, without);

    std::fs::remove_dir_all(drawings).unwrap();
    std::fs::remove_dir_all(shipped).unwrap();
}

/// A drawing whose style names `ZzShipped.ttf`, a font only in the folder
/// passed: its text is drawn in that font, not the look-alike.
#[test]
fn shipped_truetype_fonts_are_used() {
    let drawings = scratch("ttf-drawing");
    let shipped = scratch("ttf-shipped");
    let free = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../android/app/fonts-free");
    // A script-like serif, unlike the sans look-alike the name would get.
    std::fs::copy(
        free.join("Caladea-BoldItalic.ttf"),
        shipped.join("ZzShipped.ttf"),
    )
    .unwrap();
    let path = drawings.join("ttf.dxf");
    std::fs::write(&path, DXF.replace("BOXFONT.SHX", "ZzShipped.ttf")).unwrap();

    // Without the folder first: the fonts it adds stay for the process.
    let without = frame(&path, Vec::new());
    let with = frame(&path, vec![shipped.to_string_lossy().into_owned()]);
    assert_ne!(without, with, "the shipped TrueType font changed nothing");
    // Loaded once: a second open draws the same.
    assert_eq!(
        frame(&path, vec![shipped.to_string_lossy().into_owned()]),
        with
    );

    std::fs::remove_dir_all(drawings).unwrap();
    std::fs::remove_dir_all(shipped).unwrap();
}
