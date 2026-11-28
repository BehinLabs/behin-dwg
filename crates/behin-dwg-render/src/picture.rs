//! The pictures of OLE2FRAME objects, decoded to pixels. A picture is drawn
//! as a rectangle of its own: the drawing has the corners, the file has the
//! pixels. Vector pictures (EMF, WMF) are not decoded here.

use std::sync::Arc;

use behin_dwg::objects::entities::ImageFormat;

/// The longest side a picture keeps. A bigger one is scaled down: the
/// viewer holds every picture in memory as RGBA, and a graphics card may not
/// take a texture bigger than this.
pub const MAX_SIDE: u32 = 2048;

/// A picture's pixels: RGBA, 4 bytes a pixel, rows from the top.
#[derive(Debug, PartialEq)]
pub struct Raster {
    /// Width in pixels.
    pub width: u32,
    /// Height in pixels.
    pub height: u32,
    /// The pixels, row-major from the top row: `width * height * 4` bytes.
    pub rgba: Vec<u8>,
}

/// A picture in the drawing: where its corners are, and its pixels.
#[derive(Debug, Clone)]
pub struct Picture {
    /// The corners in drawing coordinates: upper-left, upper-right,
    /// lower-right, lower-left. The first row of the pixels is at the top.
    pub corners: [[f64; 2]; 4],
    /// The layer the frame is on (as the entity has it: see `Look::layer`).
    pub layer: u32,
    /// The top-level entity and the source entity (as for a `Prim`), so a
    /// selection can keep or leave out the picture.
    pub entity: u64,
    /// The object the picture is drawn from (as for `Prim::source`).
    pub source: u64,
    /// The pixels; shared, since a map tile's cells point into one raster.
    pub raster: Arc<Raster>,
    /// The part of the raster the corners show: (u0, v0, u1, v1), each 0..=1,
    /// v down from the top row. [`FULL_UV`] for the whole picture; a map tile
    /// is shown in cells, each its own part of one raster.
    pub uv: [f32; 4],
}

/// The whole raster.
pub const FULL_UV: [f32; 4] = [0.0, 0.0, 1.0, 1.0];

impl Raster {
    /// Whether any pixel is see-through.
    pub fn has_alpha(&self) -> bool {
        self.rgba.as_chunks::<4>().0.iter().any(|p| p[3] != 255)
    }
}

/// The picture as a PNG file (RGBA), for a vector file to embed.
pub fn png(r: &Raster) -> Vec<u8> {
    use image::ImageEncoder;
    let mut out = Vec::new();
    image::codecs::png::PngEncoder::new(&mut out)
        .write_image(&r.rgba, r.width, r.height, image::ExtendedColorType::Rgba8)
        .expect("encoding a PNG into memory cannot fail");
    out
}

/// Standard base64 (with padding), as a data URI needs.
pub fn base64(bytes: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for c in bytes.chunks(3) {
        let n = (c[0] as u32) << 16
            | (*c.get(1).unwrap_or(&0) as u32) << 8
            | *c.get(2).unwrap_or(&0) as u32;
        for k in 0..4 {
            if k <= c.len() {
                out.push(T[(n >> (18 - 6 * k) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

/// The pixels of a picture in `format`, or None for a format that is not a
/// pixel image or does not decode.
pub fn decode(format: ImageFormat, bytes: &[u8]) -> Option<Raster> {
    let format = match format {
        ImageFormat::Bmp => image::ImageFormat::Bmp,
        ImageFormat::Png => image::ImageFormat::Png,
        ImageFormat::Jpeg => image::ImageFormat::Jpeg,
        ImageFormat::Gif => image::ImageFormat::Gif,
        ImageFormat::Emf | ImageFormat::Wmf => return None,
    };
    let mut img = image::load_from_memory_with_format(bytes, format).ok()?;
    if img.width().max(img.height()) > MAX_SIDE {
        img = img.resize(MAX_SIDE, MAX_SIDE, image::imageops::FilterType::Triangle);
    }
    let rgba = img.to_rgba8();
    Some(Raster {
        width: rgba.width(),
        height: rgba.height(),
        rgba: rgba.into_raw(),
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A picture of `width` x `height` pixels over the square of drawing
    /// units (0, 0) to (10, 10), its first row at the top.
    pub(crate) fn test_picture(width: u32, height: u32, rgba: Vec<u8>) -> Picture {
        Picture {
            corners: [[0.0, 10.0], [10.0, 10.0], [10.0, 0.0], [0.0, 0.0]],
            layer: 0,
            entity: 1,
            source: 1,
            raster: Arc::new(Raster {
                width,
                height,
                rgba,
            }),
            uv: FULL_UV,
        }
    }

    #[test]
    fn base64_pads_like_rfc_4648() {
        assert_eq!(base64(b""), "");
        assert_eq!(base64(b"M"), "TQ==");
        assert_eq!(base64(b"Ma"), "TWE=");
        assert_eq!(base64(b"Man"), "TWFu");
    }

    #[test]
    fn a_picture_is_see_through_only_if_a_pixel_is() {
        assert!(!test_picture(1, 1, vec![1, 2, 3, 255]).raster.has_alpha());
        assert!(test_picture(1, 1, vec![1, 2, 3, 0]).raster.has_alpha());
    }

    /// A 2 x 1 BMP (24-bit, one red and one blue pixel), written by hand.
    fn bmp_2x1() -> Vec<u8> {
        let row = [0x00, 0x00, 0xFF, 0xFF, 0x00, 0x00, 0x00, 0x00]; // BGR, padded to 4 bytes
        let mut f = Vec::new();
        f.extend_from_slice(b"BM");
        f.extend_from_slice(&(54u32 + row.len() as u32).to_le_bytes());
        f.extend_from_slice(&[0; 4]);
        f.extend_from_slice(&54u32.to_le_bytes());
        f.extend_from_slice(&40u32.to_le_bytes());
        f.extend_from_slice(&2i32.to_le_bytes());
        f.extend_from_slice(&1i32.to_le_bytes());
        f.extend_from_slice(&1u16.to_le_bytes());
        f.extend_from_slice(&24u16.to_le_bytes());
        f.extend_from_slice(&[0; 24]);
        f.extend_from_slice(&row);
        f
    }

    #[test]
    fn a_bmp_decodes_to_rgba_rows_from_the_top() {
        let r = decode(ImageFormat::Bmp, &bmp_2x1()).unwrap();
        assert_eq!((r.width, r.height), (2, 1));
        // Red then blue (the BMP stores BGR), opaque.
        assert_eq!(r.rgba, vec![255, 0, 0, 255, 0, 0, 255, 255]);
    }

    #[test]
    fn a_vector_format_has_no_pixels() {
        assert!(decode(ImageFormat::Emf, &bmp_2x1()).is_none());
        assert!(decode(ImageFormat::Wmf, &bmp_2x1()).is_none());
    }

    #[test]
    fn bytes_that_do_not_decode_have_no_pixels() {
        assert!(decode(ImageFormat::Png, b"not a png").is_none());
    }
}
