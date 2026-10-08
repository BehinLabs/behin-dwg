//! Reed-Solomon framing used by R2007 (§5.13).
//!
//! R2007 pages are RS(255, k) encoded: k = 239 for system pages and the file
//! header, k = 251 for data pages. The code is systematic, so the first k bytes
//! of each 255-byte codeword are the data. With `blocks` codewords interleaved,
//! byte j of codeword i is stored at `i + j * blocks`.
//!
//! Reading takes the data bytes without correcting errors; corruption is caught
//! by the CRCs and checksums that cover every page.

use crate::error::{Error, Result};

pub const CODEWORD: usize = 255;
/// Data bytes per codeword for system pages and the file header.
pub const K_SYSTEM: usize = 239;
/// Data bytes per codeword for data pages.
pub const K_DATA: usize = 251;

/// Extract the data bytes of `blocks` interleaved codewords.
pub fn deinterleave(src: &[u8], blocks: usize, k: usize) -> Result<Vec<u8>> {
    if src.len() < blocks * CODEWORD {
        return Err(Error::invalid(
            "Reed-Solomon data",
            format!("{} bytes is too short for {blocks} codewords", src.len()),
        ));
    }
    let mut out = Vec::with_capacity(blocks * k);
    for i in 0..blocks {
        out.extend((0..k).map(|j| src[i + j * blocks]));
    }
    Ok(out)
}

/// Extract the data bytes of `blocks` non-interleaved codewords: all data blocks
/// come first, followed by all parity blocks (§5.13.1).
pub fn data_prefix(src: &[u8], blocks: usize, k: usize) -> Result<Vec<u8>> {
    src.get(..blocks * k).map(<[u8]>::to_vec).ok_or_else(|| {
        Error::invalid(
            "Reed-Solomon data",
            format!("{} bytes is too short", src.len()),
        )
    })
}
