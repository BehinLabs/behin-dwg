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

/// Codeword length of the RS(255, k) code, in bytes.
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

/// GF(2^8) arithmetic and a systematic RS(255, k) encoder (§5.13).
pub struct Code {
    k: usize,
    exp: [u8; 512],
    log: [u8; 256],
    /// Generator polynomial coefficients, lowest degree first (`n - k + 1` of them).
    generator: Vec<u8>,
}

impl Code {
    /// `poly` is the primitive polynomial including x^8 (0x11D for data pages,
    /// 0x169 for system pages); the generator's roots are α^1 … α^(n-k).
    pub fn new(k: usize, poly: u16) -> Code {
        let mut exp = [0u8; 512];
        let mut log = [0u8; 256];
        let mut x: u16 = 1;
        for (i, e) in exp.iter_mut().enumerate().take(255) {
            *e = x as u8;
            log[x as usize] = i as u8;
            x <<= 1;
            if x & 0x100 != 0 {
                x ^= poly;
            }
        }
        exp.copy_within(..257, 255);
        let mut code = Code {
            k,
            exp,
            log,
            generator: vec![1],
        };
        for i in 1..=(CODEWORD - k) {
            // generator *= (x - α^i)
            let root = code.exp[i];
            let mut next = vec![0u8; code.generator.len() + 1];
            for (j, &g) in code.generator.iter().enumerate() {
                next[j + 1] ^= g;
                next[j] ^= code.mul(g, root);
            }
            code.generator = next;
        }
        code
    }

    /// Code for data pages: k = 251 data bytes per codeword, field polynomial 0x11D.
    pub fn data_pages() -> Code {
        Code::new(K_DATA, 0x11D)
    }

    /// Code for system pages and the file header: k = 239 data bytes per codeword, field polynomial 0x169.
    pub fn system_pages() -> Code {
        Code::new(K_SYSTEM, 0x169)
    }

    fn mul(&self, a: u8, b: u8) -> u8 {
        if a == 0 || b == 0 {
            0
        } else {
            self.exp[self.log[a as usize] as usize + self.log[b as usize] as usize]
        }
    }

    /// Parity bytes for one block of `k` data bytes.
    pub fn parity(&self, data: &[u8]) -> Vec<u8> {
        let np = CODEWORD - self.k;
        let mut rem = vec![0u8; np];
        // Divide data(x) * x^np by the generator. DWG treats data[0] as the
        // lowest-degree coefficient (so it is fed last) and stores the parity
        // lowest degree first; checked against R2007 files.
        for &d in data.iter().rev() {
            let feedback = d ^ rem[np - 1];
            for j in (1..np).rev() {
                rem[j] = rem[j - 1] ^ self.mul(feedback, self.generator[j]);
            }
            rem[0] = self.mul(feedback, self.generator[0]);
        }
        rem
    }
}
