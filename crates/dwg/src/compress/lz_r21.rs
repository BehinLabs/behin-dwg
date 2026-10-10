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

/// Compress `data` with back-references (greedy hash-chain matching). The
/// result is never longer than the literal-only stream.
///
/// The stream is a literal run of at least 8 bytes, then matches. A match is
/// 2–4 bytes of instruction whose last byte also carries the number (0–7) of
/// literals that follow it directly; longer runs follow a literal-length
/// opcode, as does the very first run.
pub fn compress(data: &[u8]) -> Vec<u8> {
    let literal_only = compress_literals(data);
    if data.len() < 32 {
        return literal_only;
    }
    let packed = compress_matches(data);
    if packed.len() < literal_only.len() {
        packed
    } else {
        literal_only
    }
}

const MAX_OFFSET: usize = 0xFFFF;
const MAX_MATCH: usize = 255;
const HASH_BITS: u32 = 15;
const CHAIN_DEPTH: usize = 32;

fn compress_matches(data: &[u8]) -> Vec<u8> {
    let n = data.len();
    let hash = |p: usize| -> usize {
        let v = data[p] as u32 | (data[p + 1] as u32) << 8 | (data[p + 2] as u32) << 16;
        (v.wrapping_mul(0x9E37_79B1) >> (32 - HASH_BITS)) as usize
    };
    let mut head = vec![u32::MAX; 1 << HASH_BITS];
    let mut prev = vec![u32::MAX; n];
    let insert = |head: &mut Vec<u32>, prev: &mut Vec<u32>, p: usize| {
        if p + 3 <= n {
            let h = hash(p);
            prev[p] = head[h];
            head[h] = p as u32;
        }
    };
    // (position, length, offset) of every match, found left to right.
    let mut matches: Vec<(usize, usize, usize)> = Vec::new();
    let mut pos = 0;
    // The first literal run has at least 8 bytes.
    while pos < 8.min(n) {
        insert(&mut head, &mut prev, pos);
        pos += 1;
    }
    while pos + 3 <= n {
        let mut best: Option<(usize, usize)> = None;
        let mut cand = head[hash(pos)];
        let mut depth = 0;
        while cand != u32::MAX && depth < CHAIN_DEPTH {
            let c = cand as usize;
            let dist = pos - c;
            if dist > MAX_OFFSET {
                break;
            }
            let len = data[c..]
                .iter()
                .zip(&data[pos..])
                .take(MAX_MATCH)
                .take_while(|(a, b)| a == b)
                .count();
            // Three bytes only pay off at short distances.
            let min = if dist <= 512 { 3 } else { 4 };
            if len >= min && best.is_none_or(|(l, _)| len > l) {
                best = Some((len, dist));
            }
            cand = prev[c];
            depth += 1;
        }
        match best {
            Some((len, dist)) => {
                matches.push((pos, len, dist));
                for p in pos..pos + len {
                    insert(&mut head, &mut prev, p);
                }
                pos += len;
            }
            None => {
                insert(&mut head, &mut prev, pos);
                pos += 1;
            }
        }
    }

    let mut out = Vec::with_capacity(n / 2 + 16);
    let literal_opcode = |out: &mut Vec<u8>, len: usize| {
        debug_assert!(len >= 8);
        if len < 0x17 {
            out.push((len - 8) as u8);
        } else {
            out.push(0x0F);
            let mut rem = len - 0x17;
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
        }
    };
    let first = matches.first().map_or(n, |m| m.0);
    literal_opcode(&mut out, first);
    out.extend_from_slice(&unshuffle(&data[..first]));
    for (k, &(at, len, dist)) in matches.iter().enumerate() {
        let lits_end = matches.get(k + 1).map_or(n, |m| m.0);
        let lits = &data[at + len..lits_end];
        // Literals directly after the instruction: 1–7; more need an opcode.
        let t = if lits.len() <= 7 { lits.len() } else { 0 };
        write_match(&mut out, len, dist, t as u8);
        if t > 0 {
            out.extend_from_slice(&unshuffle(lits));
        } else if lits.len() >= 8 {
            literal_opcode(&mut out, lits.len());
            out.extend_from_slice(&unshuffle(lits));
        }
    }
    out
}

/// One back-reference of `len` bytes from `dist` back, followed directly by
/// `t` (0–7) literals. The instruction's last byte doubles as the next opcode.
fn write_match(out: &mut Vec<u8>, len: usize, dist: usize, t: u8) {
    debug_assert!((3..=MAX_MATCH).contains(&len) && (1..=MAX_OFFSET).contains(&dist));
    let o = dist - 1;
    if (3..=14).contains(&len) && o < 512 {
        // Form 3: length in the high nibble, 4 offset bits in the low one,
        // 5 more in the following byte.
        out.push(((len << 4) | (o & 0xF)) as u8);
        out.push((((o >> 4) << 3) as u8) | t);
    } else if (3..=18).contains(&len) && o < 8192 {
        // Form 1.
        out.push(0x10 | (len - 3) as u8);
        out.push((o & 0xFF) as u8);
        out.push((((o >> 8) << 3) as u8) | t);
    } else {
        // Form 2: 16-bit offset (stored as is), the length split over the
        // opcode and the following byte.
        out.push(0x20 | (len & 7) as u8);
        out.extend_from_slice(&(dist as u16).to_le_bytes());
        out.push((len & 0xF8) as u8 | t);
    }
}

/// Compress as a single literal run. The R21 format has no terminator; the
/// compressed length is stored alongside the data.
fn compress_literals(data: &[u8]) -> Vec<u8> {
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
    fn matches_roundtrip() {
        // Structured data (repeats at many distances), noise, and short inputs.
        let mut x = 7u32;
        let mut noise = |n: usize| -> Vec<u8> {
            (0..n)
                .map(|_| {
                    x = x.wrapping_mul(1_103_515_245).wrapping_add(12345);
                    (x >> 16) as u8
                })
                .collect()
        };
        let mut cases: Vec<Vec<u8>> = Vec::new();
        cases.push(b"abcabcabcabcabcabcabcabcabcabcabcabcabcabc".repeat(5));
        cases.push(vec![0; 5000]);
        cases.push((0..4000u32).map(|i| (i / 3) as u8).collect());
        let block = noise(700);
        let mut big = Vec::new();
        for i in 0..40 {
            big.extend_from_slice(&block);
            big.extend(noise(i * 13 % 50));
        }
        cases.push(big);
        cases.push(noise(3000));
        // Repeats at distances around the limits of each instruction form.
        for dist in [1usize, 15, 16, 511, 512, 513, 8191, 8192, 8193, 40_000] {
            let mut d = noise(dist);
            let tail: Vec<u8> = d[..9.min(dist)].to_vec();
            d.extend_from_slice(&tail);
            d.extend(noise(20));
            cases.push(d);
        }
        for n in [0usize, 1, 7, 8, 31, 32, 33, 100] {
            cases.push(noise(n));
        }
        for (i, data) in cases.iter().enumerate() {
            let packed = compress(data);
            assert_eq!(
                decompress(&packed, data.len()).unwrap(),
                *data,
                "case {i} ({} bytes)",
                data.len()
            );
            assert!(packed.len() <= compress_literals(data).len(), "case {i}");
        }
        // Repetitive data really shrinks.
        assert!(compress(&cases[1]).len() < 100);
    }

    #[test]
    fn literal_only_roundtrip() {
        for n in [
            1usize, 5, 7, 8, 9, 0x16, 0x17, 0x18, 0x115, 0x116, 0x10114, 0x10115, 70_000,
        ] {
            let data: Vec<u8> = (0..n).map(|i| (i * 13 % 253) as u8).collect();
            assert_eq!(
                decompress(&compress_literals(&data), n).unwrap(),
                data,
                "n = {n}"
            );
        }
    }
}
