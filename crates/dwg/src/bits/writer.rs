//! Bit-level writer, the inverse of [`BitReader`](super::BitReader).
//!
//! Where a value has several valid encodings the writer picks the most compact
//! one, which is what AutoCAD does. Doubles are compared bitwise so `-0.0` and
//! NaN payloads survive a round trip.

use super::types::{HandleRef, Point2, Point3};
use crate::error::{Error, Result};
use crate::version::Version;

#[derive(Debug, Clone, Default)]
pub struct BitWriter {
    buf: Vec<u8>,
    /// Number of bits written.
    len: u64,
}

impl BitWriter {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn bit_len(&self) -> u64 {
        self.len
    }

    pub fn is_byte_aligned(&self) -> bool {
        self.len % 8 == 0
    }

    /// Bytes written so far; a partial final byte is zero-padded.
    pub fn as_bytes(&self) -> &[u8] {
        &self.buf
    }

    pub fn into_bytes(self) -> Vec<u8> {
        self.buf
    }

    /// Pad with zero bits up to the next byte boundary.
    pub fn align_to_byte(&mut self) {
        self.len = self.buf.len() as u64 * 8;
    }

    /// Overwrite previously written bits at `bit` (used to patch sizes/CRCs).
    pub fn patch_bits(&mut self, bit: u64, value: u64, n: u32) {
        assert!(bit + n as u64 <= self.len, "patch past end of written data");
        for i in 0..n as u64 {
            let b = (value >> (n as u64 - 1 - i)) & 1;
            let p = bit + i;
            let idx = (p / 8) as usize;
            let mask = 0x80u8 >> (p % 8);
            if b == 1 {
                self.buf[idx] |= mask;
            } else {
                self.buf[idx] &= !mask;
            }
        }
    }

    /// Overwrite a previously written `RL` (little-endian, any bit alignment).
    pub fn patch_rl(&mut self, bit: u64, value: i32) {
        for (i, b) in value.to_le_bytes().into_iter().enumerate() {
            self.patch_bits(bit + 8 * i as u64, b as u64, 8);
        }
    }

    /// Append all bits of another writer.
    pub fn append(&mut self, other: &BitWriter) {
        if self.is_byte_aligned() {
            self.buf.extend_from_slice(&other.buf);
            self.len += other.len;
            return;
        }
        let full = other.len / 8;
        for &byte in &other.buf[..full as usize] {
            self.rc(byte);
        }
        let rest = (other.len % 8) as u32;
        if rest > 0 {
            self.bits((other.buf[full as usize] >> (8 - rest)) as u64, rest);
        }
    }

    // ---- primitives ----------------------------------------------------------

    pub fn b(&mut self, v: bool) {
        if self.len % 8 == 0 {
            self.buf.push(0);
        }
        if v {
            let last = self.buf.len() - 1;
            self.buf[last] |= 0x80 >> (self.len % 8);
        }
        self.len += 1;
    }

    /// Write the low `n` (≤ 64) bits of `v`, MSB first.
    pub fn bits(&mut self, v: u64, n: u32) {
        for i in (0..n).rev() {
            self.b((v >> i) & 1 == 1);
        }
    }

    pub fn bb(&mut self, v: u8) {
        self.bits(v as u64 & 3, 2);
    }

    /// `3B`: only 0, 2, 6 and 7 are representable.
    pub fn b3(&mut self, v: u8) -> Result<()> {
        match v {
            0 => self.bits(0b0, 1),
            2 => self.bits(0b10, 2),
            6 => self.bits(0b110, 3),
            7 => self.bits(0b111, 3),
            _ => {
                return Err(Error::invalid(
                    "3B",
                    format!("value {v} is not representable"),
                ));
            }
        }
        Ok(())
    }

    pub fn rc(&mut self, v: u8) {
        if self.len % 8 == 0 {
            self.buf.push(v);
            self.len += 8;
        } else {
            self.bits(v as u64, 8);
        }
    }

    pub fn bytes(&mut self, data: &[u8]) {
        if self.len % 8 == 0 {
            self.buf.extend_from_slice(data);
            self.len += data.len() as u64 * 8;
        } else {
            for &b in data {
                self.rc(b);
            }
        }
    }

    pub fn rs(&mut self, v: i16) {
        self.bytes(&v.to_le_bytes());
    }

    pub fn rl(&mut self, v: i32) {
        self.bytes(&v.to_le_bytes());
    }

    pub fn rll(&mut self, v: u64) {
        self.bytes(&v.to_le_bytes());
    }

    pub fn rd(&mut self, v: f64) {
        self.bytes(&v.to_le_bytes());
    }

    pub fn rd2(&mut self, p: Point2) {
        self.rd(p.x);
        self.rd(p.y);
    }

    pub fn rd3(&mut self, p: Point3) {
        self.rd(p.x);
        self.rd(p.y);
        self.rd(p.z);
    }

    // ---- compressed forms ----------------------------------------------------

    pub fn bs(&mut self, v: i16) {
        match v {
            0 => self.bb(2),
            256 => self.bb(3),
            1..=255 => {
                self.bb(1);
                self.rc(v as u8);
            }
            _ => {
                self.bb(0);
                self.rs(v);
            }
        }
    }

    pub fn bl(&mut self, v: i32) {
        match v {
            0 => self.bb(2),
            1..=255 => {
                self.bb(1);
                self.rc(v as u8);
            }
            _ => {
                self.bb(0);
                self.rl(v);
            }
        }
    }

    /// `BLL`; the byte count must be one of the `3B` values 0, 2, 6, 7.
    pub fn bll(&mut self, v: u64) -> Result<()> {
        let needed = (64 - v.leading_zeros()).div_ceil(8) as u8;
        let len = match needed {
            0 => 0,
            1..=2 => 2,
            3..=6 => 6,
            7 => 7,
            _ => return Err(Error::invalid("BLL", format!("{v:#x} needs 8 bytes"))),
        };
        self.b3(len)?;
        for i in 0..len {
            self.rc((v >> (8 * i)) as u8);
        }
        Ok(())
    }

    pub fn bd(&mut self, v: f64) {
        if v.to_bits() == 1.0f64.to_bits() {
            self.bb(1);
        } else if v.to_bits() == 0.0f64.to_bits() {
            self.bb(2);
        } else {
            self.bb(0);
            self.rd(v);
        }
    }

    pub fn bd2(&mut self, p: Point2) {
        self.bd(p.x);
        self.bd(p.y);
    }

    pub fn bd3(&mut self, p: Point3) {
        self.bd(p.x);
        self.bd(p.y);
        self.bd(p.z);
    }

    pub fn dd(&mut self, v: f64, default: f64) {
        let b = v.to_le_bytes();
        let d = default.to_le_bytes();
        if b == d {
            self.bb(0);
        } else if b[4..] == d[4..] {
            self.bb(1);
            self.bytes(&b[..4]);
        } else if b[6..] == d[6..] {
            self.bb(2);
            self.bytes(&b[4..6]);
            self.bytes(&b[..4]);
        } else {
            self.bb(3);
            self.rd(v);
        }
    }

    pub fn bt(&mut self, v: f64, ver: Version) {
        if ver >= Version::R2000 {
            let zero = v.to_bits() == 0.0f64.to_bits();
            self.b(zero);
            if zero {
                return;
            }
        }
        self.bd(v);
    }

    pub fn be(&mut self, p: Point3, ver: Version) {
        if ver >= Version::R2000 {
            let z = p.bits_eq(&Point3::Z_AXIS);
            self.b(z);
            if z {
                return;
            }
        }
        self.bd3(p);
    }

    /// Signed `MC`.
    pub fn mc(&mut self, v: i64) {
        let neg = v < 0;
        let mut mag = v.unsigned_abs();
        loop {
            if mag < 0x40 {
                self.rc(mag as u8 | if neg { 0x40 } else { 0 });
                return;
            }
            self.rc((mag & 0x7F) as u8 | 0x80);
            mag >>= 7;
        }
    }

    /// Unsigned `MC`.
    pub fn umc(&mut self, mut v: u64) {
        loop {
            if v < 0x80 {
                self.rc(v as u8);
                return;
            }
            self.rc((v & 0x7F) as u8 | 0x80);
            v >>= 7;
        }
    }

    pub fn ms(&mut self, mut v: u32) {
        loop {
            if v < 0x8000 {
                self.rs(v as u16 as i16);
                return;
            }
            self.rs(((v & 0x7FFF) as u16 | 0x8000) as i16);
            v >>= 15;
        }
    }

    pub fn handle(&mut self, h: HandleRef) {
        let counter = if matches!(h.code, 0x6 | 0x8) {
            0
        } else {
            (64 - h.value.leading_zeros()).div_ceil(8)
        };
        self.rc((h.code << 4) | counter as u8);
        for i in (0..counter).rev() {
            self.rc((h.value >> (8 * i)) as u8);
        }
    }

    /// `T` from already-encoded bytes.
    pub fn t_bytes(&mut self, data: &[u8]) -> Result<()> {
        let len = u16::try_from(data.len())
            .map_err(|_| Error::invalid("text", format!("{} bytes is too long", data.len())))?;
        self.bs(len as i16);
        self.bytes(data);
        Ok(())
    }

    /// `TU`: written with a terminating NUL (counted in the length) unless empty.
    pub fn tu(&mut self, s: &str) -> Result<()> {
        let mut units: Vec<u16> = s.encode_utf16().collect();
        if !units.is_empty() {
            units.push(0);
        }
        let len = u16::try_from(units.len()).map_err(|_| {
            Error::invalid("text", format!("{} UTF-16 units is too long", units.len()))
        })?;
        self.bs(len as i16);
        for u in units {
            self.rs(u as i16);
        }
        Ok(())
    }

    pub fn ot(&mut self, t: u16, ver: Version) {
        if ver < Version::R2010 {
            self.bs(t as i16);
        } else if t < 0x100 {
            self.bb(0);
            self.rc(t as u8);
        } else if (0x1F0..0x1F0 + 0x100).contains(&t) {
            self.bb(1);
            self.rc((t - 0x1F0) as u8);
        } else {
            self.bb(2);
            self.rs(t as i16);
        }
    }
}

impl PartialEq for BitWriter {
    fn eq(&self, other: &Self) -> bool {
        self.len == other.len && self.buf == other.buf
    }
}
