//! `behin-dwg-thumbnailer -s SIZE INPUT OUTPUT.png`: a freedesktop thumbnailer for
//! DWG files. It takes the thumbnail AutoCAD stored in the file (the AcDb:Preview
//! section), so it never decodes the drawing. Files without one are drawn in
//! software, showing the saved plan view, with no text. The result is scaled to
//! fit SIZE pixels.

use behin_dwg::sections::preview::{ImageKind, PreviewImage};
use behin_dwg_render::export::png_export;
use behin_dwg_render::scene::Document;
use image::ImageFormat;
use std::path::Path;
use std::process::ExitCode;
use std::sync::Arc;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match run(&args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("behin-dwg-thumbnailer: {e}");
            ExitCode::FAILURE
        }
    }
}

fn run(args: &[String]) -> Result<(), String> {
    let usage = "usage: behin-dwg-thumbnailer -s SIZE INPUT OUTPUT.png";
    let (size, input, output) = match args {
        [flag, size, input, output] if flag == "-s" || flag == "--size" => (size, input, output),
        _ => return Err(usage.into()),
    };
    let size: u32 = size.parse().map_err(|_| format!("bad size {size:?}"))?;
    let file = std::fs::read(input).map_err(|e| format!("{input}: {e}"))?;
    let images = behin_dwg::drawing::preview_images(&file).map_err(|e| format!("{input}: {e}"))?;
    let picture = match images.iter().find_map(decode) {
        Some(picture) => picture,
        None => drawn(input, size)?,
    };
    picture
        .thumbnail(size, size)
        .save_with_format(output, ImageFormat::Png)
        .map_err(|e| format!("{output}: {e}"))
}

/// The drawing itself, drawn in plan (the view it opens with) at `size` pixels
/// wide. Fonts are not loaded: no text is drawn, which is not legible at this size.
fn drawn(input: &str, size: u32) -> Result<image::DynamicImage, String> {
    let doc =
        Arc::new(Document::open(Path::new(input), &[], None).map_err(|e| format!("{input}: {e}"))?);
    let visible = doc.layers.iter().map(|l| l.on && !l.frozen).collect();
    let bytes = png_export(
        &doc,
        0,
        (0.0, 90.0),
        None,
        false,
        visible,
        doc.font_specs(),
        size as usize,
        true,
        doc.saved_window(),
    )
    .ok_or_else(|| format!("{input}: nothing to draw"))?;
    image::load_from_memory_with_format(&bytes, ImageFormat::Png)
        .map_err(|e| format!("{input}: {e}"))
}

/// Decodes one stored preview, or None for the kinds we cannot draw (header
/// data, WMF, and anything unknown).
fn decode(preview: &PreviewImage) -> Option<image::DynamicImage> {
    match preview.kind {
        ImageKind::Png => image::load_from_memory_with_format(&preview.data, ImageFormat::Png).ok(),
        ImageKind::Bmp => {
            image::load_from_memory_with_format(&bmp_file(&preview.data)?, ImageFormat::Bmp).ok()
        }
        _ => None,
    }
}

/// A DIB (a BMP without its 14-byte file header) with that header put back.
fn bmp_file(dib: &[u8]) -> Option<Vec<u8>> {
    let u32_at = |at: usize| -> Option<u32> {
        Some(u32::from_le_bytes(dib.get(at..at + 4)?.try_into().ok()?))
    };
    let header_size = u32_at(0)? as usize;
    let bit_count = u16::from_le_bytes(dib.get(14..16)?.try_into().ok()?) as u32;
    let mut colors = u32_at(32)? as usize; // biClrUsed
    if colors == 0 && bit_count <= 8 {
        colors = 1 << bit_count;
    }
    let offset = 14 + header_size + colors * 4;
    let mut file = Vec::with_capacity(14 + dib.len());
    file.extend_from_slice(b"BM");
    file.extend_from_slice(&((14 + dib.len()) as u32).to_le_bytes());
    file.extend_from_slice(&[0; 4]);
    file.extend_from_slice(&(offset as u32).to_le_bytes());
    file.extend_from_slice(dib);
    Some(file)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A 2×2 24-bit DIB (bottom-up, rows padded to 4 bytes) decodes once its
    /// file header is put back.
    #[test]
    fn a_dib_gets_its_file_header_back() {
        let mut dib = Vec::new();
        dib.extend_from_slice(&40u32.to_le_bytes()); // biSize
        dib.extend_from_slice(&2i32.to_le_bytes()); // biWidth
        dib.extend_from_slice(&2i32.to_le_bytes()); // biHeight
        dib.extend_from_slice(&1u16.to_le_bytes()); // biPlanes
        dib.extend_from_slice(&24u16.to_le_bytes()); // biBitCount
        dib.extend_from_slice(&[0; 24]); // the rest of the header
        dib.extend_from_slice(&[255; 16]); // two rows of pixels
        let picture = decode(&PreviewImage {
            kind: ImageKind::Bmp,
            data: dib,
        })
        .unwrap();
        assert_eq!((picture.width(), picture.height()), (2, 2));
    }
}
