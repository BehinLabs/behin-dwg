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
            // 0x10 and 0x18: a long length (+ 9); bit 3 is the 0x4000 offset bit.
            0x10 | 0x18 => {
                let count = inp.long_offset()? + 9;
                let (off, lits) = inp.two_byte_offset()?;
                (
                    count,
                    off + 0x3FFF + (((op & 0x08) as usize) << 11),
                    lits,
                )
            }
            0x12..=0x17 | 0x19..=0x1F => {
                // Bit 3 is an offset bit (0x4000), as the ODA and LibreDWG
                // decoders read it; the length is the low three bits + 2.
                let (off, lits) = inp.two_byte_offset()?;
                (
                    (op & 0x07) as usize + 2,
                    off + 0x3FFF + (((op & 0x08) as usize) << 11),
                    lits,
                )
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

/// Largest back-reference distance (comp_offset 0x3FFF + 0x3FFF, plus one),
/// leaving the 0x4000 offset bit of opcodes 0x18–0x1F unused.
const MAX_DISTANCE: usize = 0x7FFF;
/// Candidates examined per position.
const CHAIN_DEPTH: usize = 48;
const HASH_BITS: u32 = 15;

struct Matcher<'a> {
    data: &'a [u8],
    head: Vec<u32>,
    prev: Vec<u32>,
}

const NONE: u32 = u32::MAX;

impl<'a> Matcher<'a> {
    fn new(data: &'a [u8]) -> Self {
        Matcher {
            data,
            head: vec![NONE; 1 << HASH_BITS],
            prev: vec![NONE; data.len()],
        }
    }

    fn hash(&self, pos: usize) -> usize {
        let d = self.data;
        let v = (d[pos] as u32) | (d[pos + 1] as u32) << 8 | (d[pos + 2] as u32) << 16;
        (v.wrapping_mul(0x9E37_79B1) >> (32 - HASH_BITS)) as usize
    }

    fn insert(&mut self, pos: usize) {
        if pos + 3 <= self.data.len() {
            let h = self.hash(pos);
            self.prev[pos] = self.head[h];
            self.head[h] = pos as u32;
        }
    }

    /// The longest worthwhile match at `pos`: (length, distance).
    fn find(&self, pos: usize) -> Option<(usize, usize)> {
        let d = self.data;
        if pos + 3 > d.len() {
            return None;
        }
        let mut best: Option<(usize, usize)> = None;
        let mut cand = self.head[self.hash(pos)];
        for _ in 0..CHAIN_DEPTH {
            if cand == NONE {
                break;
            }
            let c = cand as usize;
            let dist = pos - c;
            if dist > MAX_DISTANCE {
                break;
            }
            let len = d[c..]
                .iter()
                .zip(&d[pos..])
                .take_while(|(a, b)| a == b)
                .count();
            // A 3-byte match only saves space in the short (0x40) form.
            let min = if dist <= 0x400 { 3 } else { 4 };
            if len >= min && best.is_none_or(|(l, _)| len > l) {
                best = Some((len, dist));
                if pos + len == d.len() {
                    break;
                }
            }
            cand = self.prev[c];
        }
        best
    }
}

/// Compress `data` with greedy (one-step lazy) hash-chain matching. Inputs of
/// 1–3 bytes cannot be encoded, since a leading literal run is at least 4
/// bytes; pages are never that small.
pub fn compress(data: &[u8]) -> Result<Vec<u8>> {
    if (1..=3).contains(&data.len()) {
        return Err(Error::invalid(
            "R18 compression",
            format!("{} bytes is too short to encode", data.len()),
        ));
    }
    // (literal start, match position, length, distance)
    let mut m = Matcher::new(data);
    let mut matches: Vec<(usize, usize, usize)> = Vec::new();
    let mut pos = 0;
    // The leading literal run cannot be 1–3 bytes long, so matches start at 4.
    while pos < 4.min(data.len()) {
        m.insert(pos);
        pos += 1;
    }
    while pos < data.len() {
        let Some((mut len, mut dist)) = m.find(pos) else {
            m.insert(pos);
            pos += 1;
            continue;
        };
        m.insert(pos);
        // Lazy step: prefer a longer match starting one byte later.
        if let Some((l2, d2)) = m.find(pos + 1)
            && l2 > len + 1
        {
            pos += 1;
            m.insert(pos);
            (len, dist) = (l2, d2);
        }
        matches.push((pos, len, dist));
        for p in pos + 1..pos + len {
            m.insert(p);
        }
        pos += len;
    }

    let mut out = Vec::with_capacity(data.len() / 2 + 16);
    let first = matches.first().map_or(data.len(), |m| m.0);
    if first > 0 {
        write_literal_length(&mut out, first);
        out.extend_from_slice(&data[..first]);
    }
    for (k, &(at, len, dist)) in matches.iter().enumerate() {
        let lits_end = matches.get(k + 1).map_or(data.len(), |m| m.0);
        let lits = lits_end - (at + len);
        let short = if (1..=3).contains(&lits) {
            lits as u8
        } else {
            0
        };
        write_match(&mut out, len, dist - 1, short);
        if lits >= 4 {
            write_literal_length(&mut out, lits);
        }
        out.extend_from_slice(&data[at + len..lits_end]);
    }
    out.push(0x11);
    Ok(out)
}

/// One back-reference: `count` bytes from `offset + 1` back, followed by
/// `lits` (0–3) literals announced in the low bits.
fn write_match(out: &mut Vec<u8>, count: usize, offset: usize, lits: u8) {
    let two_byte = |out: &mut Vec<u8>, off: usize| {
        out.push(((off & 0x3F) << 2) as u8 | lits);
        out.push((off >> 6) as u8);
    };
    if offset <= 0x3FF && (3..=14).contains(&count) {
        out.push((((count + 1) << 4) | ((offset & 3) << 2)) as u8 | lits);
        out.push((offset >> 2) as u8);
    } else if offset <= 0x3FFF {
        if count <= 0x21 {
            out.push((count + 0x1E) as u8);
        } else {
            out.push(0x20);
            write_long(out, count - 0x21);
        }
        two_byte(out, offset);
    } else {
        let off = offset - 0x3FFF;
        // Bit 3 of the opcode is an offset bit, so only lengths 3–9 fit.
        if count <= 9 {
            out.push(0x10 | (count - 2) as u8);
        } else {
            out.push(0x10);
            write_long(out, count - 9);
        }
        two_byte(out, off);
    }
}

/// Long Compression Offset (a value of at least 1).
fn write_long(out: &mut Vec<u8>, v: usize) {
    debug_assert!(v >= 1);
    if v <= 0xFF {
        out.push(v as u8);
        return;
    }
    out.push(0);
    let mut rem = v - 0xFF;
    while rem > 0xFF {
        out.push(0);
        rem -= 0xFF;
    }
    out.push(rem as u8);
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
    fn compress_roundtrip() {
        let mut inputs: Vec<Vec<u8>> = vec![
            vec![0; 0x7400],
            b"abcdabcdabcdabcd".repeat(100),
            (0..0x7400).map(|i| (i * 31 % 251) as u8).collect(),
        ];
        // Pseudo-random text with long repeats at every distance class.
        let mut x = 12345u32;
        let mut v = Vec::new();
        while v.len() < 0x7400 {
            x = x.wrapping_mul(1_103_515_245).wrapping_add(12345);
            if x >> 28 < 4 && v.len() > 64 {
                let dist = 1 + (x as usize >> 8) % v.len().min(0x7FFF);
                let len = 3 + (x as usize >> 4) % 300;
                for _ in 0..len {
                    v.push(v[v.len() - dist]);
                }
            } else {
                v.push(b'a' + (x >> 24) as u8 % 6);
            }
        }
        v.truncate(0x7400);
        inputs.push(v);
        for n in [4usize, 5, 7, 0x12, 0x13, 0x111] {
            inputs.push((0..n).map(|i| (i % 3) as u8).collect());
        }
        for data in inputs {
            let c = compress(&data).unwrap();
            assert_eq!(
                decompress(&c, data.len()).unwrap(),
                data,
                "len {}",
                data.len()
            );
        }
        assert!(compress(&vec![0; 0x7400]).unwrap().len() < 200);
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

    /// A 12-byte repeat 20 000 bytes back needs the 0x10 opcode forms; the
    /// ODA's decoder reads bit 3 of that opcode as an offset bit, so lengths
    /// above 9 must use the long form (found by comparing with the ODA).
    /// Opcode 0x18 is 0x10 (long length + 9) with the 0x4000 offset bit set;
    /// found in the section map of an R2018 file from AutoCAD.
    #[test]
    fn opcode_0x18_is_the_long_form_with_the_offset_bit() {
        let lits: Vec<u8> = (0..32_768u32).map(|i| (i * 7 + 3) as u8).collect();
        // Literal run: 0x00, 128 zero bytes (+255 each), then 110: 15 + 32640 + 110 + 3.
        let mut src = vec![0x00];
        src.extend(std::iter::repeat(0u8).take(128));
        src.push(110);
        src.extend_from_slice(&lits);
        // Copy 1 + 9 bytes from 0x8000 back; no literals follow; then terminate.
        src.extend_from_slice(&[0x18, 0x01, 0x00, 0x00, 0x11]);
        let mut want = lits.clone();
        want.extend_from_slice(&lits[..10]);
        assert_eq!(decompress(&src, want.len()).unwrap(), want);
    }

    #[test]
    fn far_matches_avoid_the_offset_bit() {
        let mut data = Vec::new();
        let mut x = 12345u32;
        for _ in 0..20_000 {
            x = x.wrapping_mul(1_103_515_245).wrapping_add(12345);
            data.push((x >> 16) as u8);
        }
        let pattern: Vec<u8> = (0..12).map(|i| 200 + i).collect();
        data[100..112].copy_from_slice(&pattern);
        data.extend_from_slice(&pattern);
        data.extend_from_slice(b"tail bytes");
        let c = compress(&data).unwrap();
        // No opcode of the 0x18–0x1F range appears as an opcode.
        assert_eq!(decompress(&c, data.len()).unwrap(), data);
        let lo = decompress_ops(&c);
        assert!(lo.iter().all(|&op| !(0x18..=0x1F).contains(&op)), "{lo:?}");
    }

    /// The opcode bytes of a stream (for the test above).
    fn decompress_ops(src: &[u8]) -> Vec<u8> {
        let mut inp = Input { data: src, pos: 0 };
        let mut ops = Vec::new();
        let (n, mut pending) = inp.literal_length().unwrap();
        inp.pos += n;
        loop {
            let op = if pending != 0 {
                std::mem::take(&mut pending)
            } else {
                inp.byte().unwrap()
            };
            ops.push(op);
            let (_, lits) = match op {
                0x11 => break,
                0x10 => {
                    inp.long_offset().unwrap();
                    inp.two_byte_offset().unwrap()
                }
                0x12..=0x1F | 0x21..=0x3F => inp.two_byte_offset().unwrap(),
                0x20 => {
                    inp.long_offset().unwrap();
                    inp.two_byte_offset().unwrap()
                }
                _ => {
                    inp.byte().unwrap();
                    (0, (op & 3) as usize)
                }
            };
            let n = if lits == 0 {
                let (n, p) = inp.literal_length().unwrap();
                pending = p;
                n
            } else {
                lits
            };
            inp.pos += n;
        }
        ops
    }
}
