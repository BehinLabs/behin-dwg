//! R2007 LZ77 variant (§5.10).
//!
//! The stream alternates literal runs and back-references. Literal bytes are not
//! copied in order: runs are copied in 32-byte blocks (second half first) and the
//! remainder (1–31 bytes) is shuffled according to the table in §5.10.1.

use crate::error::{Error, Result};

fn err(detail: &str) -> Error {
    Error::invalid("R21 compressed data", detail.to_string())
}

/// §5.10.1 table: for each remainder length, the (block size, source index) pairs
/// in destination order. Blocks of 1–4, 8 and 16 bytes have their own orderings.
const REMAINDER: [&[(usize, usize)]; 32] = [
    &[],
    &[(1, 0)],
    &[(1, 1), (1, 0)],
    &[(1, 2), (1, 1), (1, 0)],
    &[(4, 0)],
    &[(1, 4), (4, 0)],
    &[(1, 5), (4, 1), (1, 0)],
    &[(2, 5), (4, 1), (1, 0)],
    &[(8, 0)],
    &[(1, 8), (8, 0)],
    &[(1, 9), (8, 1), (1, 0)],
    &[(2, 9), (8, 1), (1, 0)],
    &[(4, 8), (8, 0)],
    &[(1, 12), (4, 8), (8, 0)],
    &[(1, 13), (4, 9), (8, 1), (1, 0)],
    &[(2, 13), (4, 9), (8, 1), (1, 0)],
    &[(16, 0)],
    &[(8, 9), (1, 8), (8, 0)],
    &[(1, 17), (16, 1), (1, 0)],
    &[(3, 16), (16, 0)],
    &[(4, 16), (16, 0)],
    &[(1, 20), (4, 16), (16, 0)],
    &[(2, 20), (4, 16), (16, 0)],
    &[(3, 20), (4, 16), (16, 0)],
    &[(8, 16), (16, 0)],
    &[(8, 17), (1, 16), (16, 0)],
    &[(1, 25), (8, 17), (1, 16), (16, 0)],
    &[(2, 25), (8, 17), (1, 16), (16, 0)],
    &[(4, 24), (8, 16), (16, 0)],
    &[(1, 28), (4, 24), (8, 16), (16, 0)],
    &[(2, 28), (4, 24), (8, 16), (16, 0)],
    &[(1, 30), (4, 26), (8, 18), (16, 2), (2, 0)],
];

/// Append `src` to `out` in the literal-run order: 32-byte blocks with their
/// second half first, then the remainder per [`REMAINDER`]. Each table entry is a
/// block whose own order depends on its size.
fn shuffle<T: Copy>(out: &mut Vec<T>, src: &[T]) {
    fn block<T: Copy>(out: &mut Vec<T>, src: &[T], n: usize) {
        match n {
            1 => out.push(src[0]),
            2 => out.extend_from_slice(&[src[1], src[0]]),
            3 => out.extend_from_slice(&[src[2], src[1], src[0]]),
            4 | 8 => out.extend_from_slice(&src[..n]),
            16 => {
                out.extend_from_slice(&src[8..16]);
                out.extend_from_slice(&src[..8]);
            }
            _ => unreachable!("no block copy of {n} bytes"),
        }
    }
    let mut blocks = src.chunks_exact(32);
    for b in &mut blocks {
        block(out, &b[16..], 16);
        block(out, &b[..16], 16);
    }
    let rem = blocks.remainder();
    for &(n, at) in REMAINDER[rem.len()] {
        block(out, &rem[at..], n);
    }
}

/// The inverse of [`shuffle`]: the literal bytes that decompress to `dst`.
fn unshuffle(dst: &[u8]) -> Vec<u8> {
    let indices: Vec<usize> = (0..dst.len()).collect();
    let mut perm = Vec::with_capacity(dst.len());
    shuffle(&mut perm, &indices);
    let mut src = vec![0u8; dst.len()];
    for (d, &s) in perm.iter().enumerate() {
        src[s] = dst[d];
    }
    src
}

struct Input<'a> {
    data: &'a [u8],
    pos: usize,
}

impl Input<'_> {
    fn byte(&mut self) -> Result<u8> {
        let b = *self
            .data
            .get(self.pos)
            .ok_or_else(|| err("unexpected end of input"))?;
        self.pos += 1;
        Ok(b)
    }

    fn done(&self) -> bool {
        self.pos >= self.data.len()
    }

    /// `ReadLiteralLength`: from an opcode whose high nibble is 0.
    fn literal_length(&mut self, op: u8) -> Result<usize> {
        let mut len = op as usize + 8;
        if len == 0x17 {
            let n = self.byte()? as usize;
            len += n;
            if n == 0xFF {
                loop {
                    let n = self.byte()? as usize | (self.byte()? as usize) << 8;
                    len += n;
                    if n != 0xFFFF {
                        break;
                    }
                }
            }
        }
        Ok(len)
    }

    /// `ReadInstructions`: returns (offset, length) and updates `op`.
    fn instructions(&mut self, op: &mut u8) -> Result<(usize, usize)> {
        let o = *op as usize;
        Ok(match o >> 4 {
            0 => {
                let mut length = (o & 0xF) + 0x13;
                let mut offset = self.byte()? as usize;
                *op = self.byte()?;
                length += (*op as usize >> 3) & 0x10;
                offset += ((*op as usize & 0x78) << 5) + 1;
                (offset, length)
            }
            1 => {
                let length = (o & 0xF) + 3;
                let mut offset = self.byte()? as usize;
                *op = self.byte()?;
                offset += ((*op as usize & 0xF8) << 5) + 1;
                (offset, length)
            }
            2 => {
                let mut offset = self.byte()? as usize;
                offset |= (self.byte()? as usize) << 8;
                let mut length = o & 7;
                if o & 8 == 0 {
                    *op = self.byte()?;
                    length += *op as usize & 0xF8;
                } else {
                    offset += 1;
                    length += (self.byte()? as usize) << 3;
                    *op = self.byte()?;
                    length += ((*op as usize & 0xF8) << 8) + 0x100;
                }
                (offset, length)
            }
            _ => {
                let length = o >> 4;
                let mut offset = o & 0xF;
                *op = self.byte()?;
                offset += ((*op as usize & 0xF8) << 1) + 1;
                (offset, length)
            }
        })
    }
}

/// Decompress `src` into exactly `out_len` bytes.
pub fn decompress(src: &[u8], out_len: usize) -> Result<Vec<u8>> {
    if src.is_empty() && out_len == 0 {
        return Ok(Vec::new());
    }
    let mut out = Vec::with_capacity(out_len.min(src.len().saturating_mul(64)));
    let mut inp = Input { data: src, pos: 0 };
    let mut op = inp.byte()?;
    let mut length = 0;
    if op & 0xF0 == 0x20 {
        inp.pos += 2;
        length = (inp.byte()? & 7) as usize;
    }
    loop {
        if length == 0 {
            length = inp.literal_length(op)?;
        }
        let lits = inp
            .data
            .get(inp.pos..inp.pos + length)
            .ok_or_else(|| err("literal run past end of input"))?;
        if out.len() + length > out_len {
            return Err(err("output larger than declared"));
        }
        shuffle(&mut out, lits);
        inp.pos += length;
        if inp.done() {
            break;
        }
        op = inp.byte()?;
        let (mut offset, mut count) = inp.instructions(&mut op)?;
        loop {
            let start = out
                .len()
                .checked_sub(offset)
                .filter(|_| offset > 0)
                .ok_or_else(|| err("back-reference outside the output"))?;
            if out.len() + count > out_len {
                return Err(err("output larger than declared"));
            }
            for i in 0..count {
                out.push(out[start + i]);
            }
            length = (op & 7) as usize;
            if length != 0 || inp.done() {
                break;
            }
            op = inp.byte()?;
            if op >> 4 == 0 {
                break;
            }
            if op >> 4 == 0xF {
                op &= 0xF;
            }
            (offset, count) = inp.instructions(&mut op)?;
        }
        if length == 0 && inp.done() {
            break;
        }
    }
    out.resize(out_len, 0);
    Ok(out)
}

/// Compress as a single literal run. The R21 format has no terminator; the
/// compressed length is stored alongside the data.
pub fn compress(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len() + 8);
    let n = data.len();
    if n == 0 {
        return out;
    }
    // Literal length: an opcode 0x00–0x0E gives 8–0x16; 0x0F starts an extended count.
    if (8..0x17).contains(&n) {
        out.push((n - 8) as u8);
    } else if n >= 0x17 {
        out.push(0x0F);
        let mut rem = n - 0x17;
        if rem < 0xFF {
            out.push(rem as u8);
        } else {
            out.push(0xFF);
            rem -= 0xFF;
            loop {
                let chunk = rem.min(0xFFFF);
                out.extend_from_slice(&(chunk as u16).to_le_bytes());
                rem -= chunk;
                if chunk != 0xFFFF {
                    break;
                }
            }
        }
    } else {
        // Fewer than 8 bytes cannot start a stream as a literal run.
        out.push(0x20);
        out.extend_from_slice(&[0, 0, n as u8]);
    }
    out.extend_from_slice(&unshuffle(data));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remainder_table_is_a_permutation() {
        for (len, entry) in REMAINDER.iter().enumerate() {
            let src: Vec<usize> = (0..len).collect();
            let mut out = Vec::new();
            shuffle(&mut out, &src);
            let mut sorted = out.clone();
            sorted.sort();
            assert_eq!(sorted, src, "length {len}: {entry:?}");
        }
    }

    #[test]
    fn literal_only_roundtrip() {
        for n in [
            1usize, 5, 7, 8, 9, 0x16, 0x17, 0x18, 0x115, 0x116, 0x10114, 0x10115, 70_000,
        ] {
            let data: Vec<u8> = (0..n).map(|i| (i * 13 % 253) as u8).collect();
            assert_eq!(decompress(&compress(&data), n).unwrap(), data, "n = {n}");
        }
    }
}
