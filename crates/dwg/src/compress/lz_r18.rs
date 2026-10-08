//! R2004-family LZ77 (§4.7).
//!
//! The stream is a literal run, then repeated "copy from earlier output, then a
//! literal run" opcodes, ending with opcode 0x11. Back-references may overlap the
//! bytes they produce (length > offset).

use crate::error::{Error, Result};

struct Input<'a> {
    data: &'a [u8],
    pos: usize,
}

impl Input<'_> {
    fn byte(&mut self) -> Result<u8> {
        let b = *self
            .data
            .get(self.pos)
            .ok_or_else(|| Error::invalid("R18 compressed data", "unexpected end of input"))?;
        self.pos += 1;
        Ok(b)
    }

    /// Literal Length. Returns (length, opcode) where a non-zero opcode means the
    /// byte was actually the next opcode and the length is 0.
    fn literal_length(&mut self) -> Result<(usize, u8)> {
        let b = self.byte()?;
        Ok(match b {
            0x01..=0x0F => (b as usize + 3, 0),
            0x00 => {
                let mut total = 0x0Fusize;
                loop {
                    match self.byte()? {
                        0 => total += 0xFF,
                        n => return Ok((total + n as usize + 3, 0)),
                    }
                }
            }
            _ => (0, b),
        })
    }

    /// Long Compression Offset.
    fn long_offset(&mut self) -> Result<usize> {
        let b = self.byte()?;
        if b != 0 {
            return Ok(b as usize);
        }
        let mut total = 0xFFusize;
        loop {
            match self.byte()? {
                0 => total += 0xFF,
                n => return Ok(total + n as usize),
            }
        }
    }

    /// Two Byte Offset: (offset, literal count 0–3).
    fn two_byte_offset(&mut self) -> Result<(usize, usize)> {
        let first = self.byte()?;
        let second = self.byte()?;
        Ok((
            (first as usize >> 2) | ((second as usize) << 6),
            (first & 3) as usize,
        ))
    }
}

/// Decompress `src`; `expected_len` bounds the output (it is the page's
/// decompressed size from its header).
pub fn decompress(src: &[u8], expected_len: usize) -> Result<Vec<u8>> {
    let mut out = Vec::with_capacity(expected_len.min(src.len().saturating_mul(16)).min(1 << 24));
    let mut inp = Input { data: src, pos: 0 };
    let copy_literals = |inp: &mut Input, out: &mut Vec<u8>, n: usize| -> Result<()> {
        let lits = inp.data.get(inp.pos..inp.pos + n).ok_or_else(|| {
            Error::invalid("R18 compressed data", "literal run past end of input")
        })?;
        out.extend_from_slice(lits);
        inp.pos += n;
        Ok(())
    };

    let (n, mut pending) = inp.literal_length()?;
    copy_literals(&mut inp, &mut out, n)?;
    loop {
        let op = if pending != 0 {
            std::mem::take(&mut pending)
        } else {
            inp.byte()?
        };
        let (count, offset, mut lits) = match op {
            0x11 => break,
            0x10 => {
                let count = inp.long_offset()? + 9;
                let (off, lits) = inp.two_byte_offset()?;
                (count, off + 0x3FFF, lits)
            }
            0x12..=0x1F => {
                let (off, lits) = inp.two_byte_offset()?;
                ((op & 0x0F) as usize + 2, off + 0x3FFF, lits)
            }
            0x20 => {
                let count = inp.long_offset()? + 0x21;
                let (off, lits) = inp.two_byte_offset()?;
                (count, off, lits)
            }
            0x21..=0x3F => {
                let (off, lits) = inp.two_byte_offset()?;
                (op as usize - 0x1E, off, lits)
            }
            0x40..=0xFF => {
                let op2 = inp.byte()?;
                let off = ((op2 as usize) << 2) | ((op as usize & 0x0C) >> 2);
                ((op as usize >> 4) - 1, off, (op & 3) as usize)
            }
            _ => {
                return Err(Error::invalid(
                    "R18 compressed data",
                    format!("invalid opcode {op:#04x}"),
                ));
            }
        };
        if lits == 0 {
            (lits, pending) = inp.literal_length()?;
        }
        // Copy `count` bytes from `offset + 1` back, byte by byte (may overlap).
        let start = out
            .len()
            .checked_sub(offset + 1)
            .ok_or_else(|| Error::invalid("R18 compressed data", "back-reference before start"))?;
        if out.len() + count > expected_len {
            return Err(Error::invalid(
                "R18 compressed data",
                "output larger than declared",
            ));
        }
        for i in 0..count {
            out.push(out[start + i]);
        }
        copy_literals(&mut inp, &mut out, lits)?;
    }
    Ok(out)
}

/// Compress `data` (currently as one literal run, which is valid output; a real
/// matcher is a later optimisation). Inputs of 1–3 bytes cannot be encoded, since
/// a leading literal run is at least 4 bytes; pages are never that small.
pub fn compress(data: &[u8]) -> Result<Vec<u8>> {
    let mut out = Vec::with_capacity(data.len() + data.len() / 255 + 8);
    match data.len() {
        0 => {}
        1..=3 => {
            return Err(Error::invalid(
                "R18 compression",
                format!("{} bytes is too short to encode", data.len()),
            ));
        }
        n => {
            write_literal_length(&mut out, n);
            out.extend_from_slice(data);
        }
    }
    out.push(0x11);
    Ok(out)
}

fn write_literal_length(out: &mut Vec<u8>, n: usize) {
    debug_assert!(n >= 4);
    if n <= 0x12 {
        out.push((n - 3) as u8);
        return;
    }
    out.push(0x00);
    let mut rem = n - 3 - 0x0F;
    while rem > 0xFF {
        out.push(0x00);
        rem -= 0xFF;
    }
    out.push(rem as u8);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spec_literal_length_examples() {
        // "0x05 : 0x08" and "0x00 0x02 : 0x14".
        assert_eq!(
            Input {
                data: &[0x05],
                pos: 0
            }
            .literal_length()
            .unwrap(),
            (8, 0)
        );
        assert_eq!(
            Input {
                data: &[0x00, 0x02],
                pos: 0
            }
            .literal_length()
            .unwrap(),
            (0x14, 0)
        );
        // "0xDD : 0xDD" and "0x00 0x00 0x34 : 0x232".
        assert_eq!(
            Input {
                data: &[0xDD],
                pos: 0
            }
            .long_offset()
            .unwrap(),
            0xDD
        );
        assert_eq!(
            Input {
                data: &[0, 0, 0x34],
                pos: 0
            }
            .long_offset()
            .unwrap(),
            0x232
        );
    }

    #[test]
    fn literal_only_roundtrip() {
        for n in [4usize, 5, 0x12, 0x13, 0x111, 0x112, 0x113, 0x7400] {
            let data: Vec<u8> = (0..n).map(|i| (i * 31 % 251) as u8).collect();
            assert_eq!(
                decompress(&compress(&data).unwrap(), n).unwrap(),
                data,
                "n = {n}"
            );
        }
    }

    #[test]
    fn back_references_overlap() {
        // 4 literals "abcd", then opcode 0x40-form copying 3 bytes from offset 3 back
        // (comp_offset 3 → start = len - 4) with 1 literal "e", then end.
        // op = 0x40 | (offset&3)<<2 | lits: count = (0x4 - 1) = 3, offset = 3 → op2 = 0, low bits 3.
        let src = [
            0x01,
            b'a',
            b'b',
            b'c',
            b'd',
            0x40 | (3 << 2) | 1,
            0x00,
            b'e',
            0x11,
        ];
        assert_eq!(decompress(&src, 64).unwrap(), b"abcdabce");
        // Overlapping: offset 0 repeats the last byte.
        let src = [0x01, b'a', b'b', b'c', b'd', 0x50 | 1, 0x00, b'e', 0x11];
        assert_eq!(decompress(&src, 64).unwrap(), b"abcddddde");
    }
}
