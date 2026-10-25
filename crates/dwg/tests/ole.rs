//! The pictures embedded as OLE2FRAME objects, read from a real drawing.

use dwg::objects::ObjectData;
use dwg::objects::entities::{ImageFormat, OlePicture};

/// Each signature gives its format; bytes that match none give None, so a
/// frame with an unknown picture has no picture rather than a wrong one.
#[test]
fn the_format_comes_from_the_magic_bytes() {
    assert_eq!(ImageFormat::detect(b"BM\x36\x00"), Some(ImageFormat::Bmp));
    assert_eq!(
        ImageFormat::detect(b"\x89PNG\r\n\x1a\nrest"),
        Some(ImageFormat::Png)
    );
    assert_eq!(
        ImageFormat::detect(&[0xFF, 0xD8, 0xFF, 0xE0]),
        Some(ImageFormat::Jpeg)
    );
    assert_eq!(ImageFormat::detect(b"GIF89a...."), Some(ImageFormat::Gif));
    let mut emf = vec![0x01, 0x00, 0x00, 0x00];
    emf.resize(40, 0);
    emf.extend_from_slice(b" EMF");
    assert_eq!(ImageFormat::detect(&emf), Some(ImageFormat::Emf));
    assert_eq!(
        ImageFormat::detect(&[0xD7, 0xCD, 0xC6, 0x9A, 0x00]),
        Some(ImageFormat::Wmf)
    );
    assert_eq!(ImageFormat::detect(b"TIFF II*\x00"), None);
    assert_eq!(ImageFormat::detect(b""), None);
}

fn path() -> Option<std::path::PathBuf> {
    [
        std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../../../Downloads/DWG_Files/flores de kathia.dwg"),
        std::path::PathBuf::from("~/Downloads/DWG_Files/flores de kathia.dwg"),
    ]
    .into_iter()
    .find(|p| p.exists())
}

/// `flores de kathia.dwg` has eleven photos, each an OLE2FRAME whose data is
/// a compound file with a BMP. Each frame's corners give the picture's aspect
/// ratio, which must match the BMP's own width and height.
#[test]
fn the_photos_of_a_drawing_decode_with_their_frames() {
    let Some(path) = path() else {
        return;
    };
    let d = dwg::Drawing::open(path).unwrap();
    let pictures: Vec<OlePicture> = d
        .entities()
        .filter_map(|o| match &o.data {
            ObjectData::Ole2Frame(f) => f.picture().unwrap(),
            _ => None,
        })
        .collect();
    assert_eq!(pictures.len(), 11);
    for p in &pictures {
        assert_eq!(p.format, ImageFormat::Bmp, "every photo here is a BMP");
        let w = i32::from_le_bytes(p.bytes[18..22].try_into().unwrap()).abs() as f64;
        let h = i32::from_le_bytes(p.bytes[22..26].try_into().unwrap()).abs() as f64;
        let [ul, ur, _, ll] = p.corners;
        let frame_w = (ur.x - ul.x).abs();
        let frame_h = (ul.y - ll.y).abs();
        let ratio = (frame_w / frame_h) / (w / h);
        assert!(
            (ratio - 1.0).abs() < 0.005,
            "frame {frame_w:.3} x {frame_h:.3} for a {w} x {h} picture"
        );
    }
}
