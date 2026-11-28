//! §14 AcDb:Preview (R13C3+): the thumbnail images.
//!
//! The entry addresses are absolute file positions. In every version they count
//! from the file header's image seeker (offset 0x0D), which points at the start
//! sentinel.

use crate::error::{Error, Result};

/// Sentinel that starts the preview section.
pub const START_SENTINEL: [u8; 16] = [
    0x1F, 0x25, 0x6D, 0x07, 0xD4, 0x36, 0x28, 0x28, 0x9D, 0x57, 0xCA, 0x3F, 0x9D, 0x44, 0x10, 0x2B,
];
/// Sentinel that ends the preview section.
pub const END_SENTINEL: [u8; 16] = [
    0xE0, 0xDA, 0x92, 0xF8, 0x2B, 0xC9, 0xD7, 0xD7, 0x62, 0xA8, 0x35, 0xC0, 0x62, 0xBB, 0xEF, 0xD4,
];

/// Kind of a preview image, from the code stored in the section.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImageKind {
    /// 1: header data.
    Header,
    /// 2: a BMP without the file header (DIB).
    Bmp,
    /// 3: a WMF.
    Wmf,
    /// 6: a PNG (R2013+; not in the spec).
    Png,
    /// Any other code, kept as stored.
    Other(u8),
}

impl ImageKind {
    fn from_code(c: u8) -> Self {
        match c {
            1 => ImageKind::Header,
            2 => ImageKind::Bmp,
            3 => ImageKind::Wmf,
            6 => ImageKind::Png,
            c => ImageKind::Other(c),
        }
    }
}

/// One image of the preview section.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreviewImage {
    /// What the image bytes are.
    pub kind: ImageKind,
    /// The image bytes as stored.
    pub data: Vec<u8>,
}

/// The images of a preview section. `base` is the file address of its start
/// sentinel (the image seeker).
pub fn read(data: &[u8], base: u32) -> Result<Vec<PreviewImage>> {
    let bad = |m: String| Error::invalid("preview", m);
    if data.len() < 21 || data[..16] != START_SENTINEL {
        return Err(bad("missing start sentinel".into()));
    }
    let count = data[20] as usize;
    let mut out = Vec::with_capacity(count);
    for i in 0..count {
        let e = data
            .get(21 + i * 9..30 + i * 9)
            .ok_or_else(|| bad(format!("entry {i} truncated")))?;
        let start = u32::from_le_bytes([e[1], e[2], e[3], e[4]]);
        let size = u32::from_le_bytes([e[5], e[6], e[7], e[8]]) as usize;
        let at = start
            .checked_sub(base)
            .ok_or_else(|| bad(format!("entry {i} before the section")))? as usize;
        let bytes = data.get(at..at.saturating_add(size)).ok_or_else(|| {
            bad(format!(
                "entry {i} ({size} bytes at {at}) outside the section"
            ))
        })?;
        out.push(PreviewImage {
            kind: ImageKind::from_code(e[0]),
            data: bytes.to_vec(),
        });
    }
    Ok(out)
}

/// The image seeker a preview was written for, worked out from its first entry
/// (which directly follows the entry table).
pub fn base_of(data: &[u8]) -> Option<u32> {
    let count = *data.get(20)? as usize;
    let e = data.get(21..30)?;
    let start = u32::from_le_bytes([e[1], e[2], e[3], e[4]]);
    start.checked_sub((21 + 9 * count) as u32)
}

/// Add `delta` to the absolute addresses of a preview.
pub fn relocate(data: &mut [u8], delta: i64) {
    if data.len() < 21 {
        return;
    }
    let count = data[20] as usize;
    for i in 0..count {
        let at = 21 + i * 9 + 1;
        if let Some(b) = data.get_mut(at..at + 4) {
            let v = u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as i64 + delta;
            b.copy_from_slice(&(v as u32).to_le_bytes());
        }
    }
}
