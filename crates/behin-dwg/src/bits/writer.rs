//! Bit-level writer, the inverse of [`BitReader`](super::BitReader).
//!
//! Where a value has several valid encodings the writer picks the most compact
//! one, which is what AutoCAD does. Doubles are compared bitwise so `-0.0` and
//! NaN payloads survive a round trip.

use super::types::{HandleRef, Point2, Point3};
use crate::error::{Error, Result};
use crate::version::Version;

/// Writes bit-coded values most-significant bit first into a growing byte buffer; the inverse of [`BitReader`](super::BitReader).
#[derive(Debug, Clone, Default)]
pub struct BitWriter {
    buf: Vec<u8>,
    /// Number of bits written.
    len: u64,
}

impl BitWriter {
    /// An empty writer.
    pub fn new() -> Self {
        Self::default()
    }

    /// Number of bits written so far.
    pub fn bit_len(&self) -> u64 {
        self.len
    }

    /// True when the number of bits written is a multiple of 8.
    pub fn is_byte_aligned(&self) -> bool {
        self.len.is_multiple_of(8)
    }

    /// Bytes written so far; a partial final byte is zero-padded.
    pub fn as_bytes(&self) -> &[u8] {
        &self.buf
    }

    /// Consumes the writer and returns the bytes written (a partial final byte is zero-padded).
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

    /// `B`: a single bit.
    pub fn b(&mut self, v: bool) {
        if self.len.is_multiple_of(8) {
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
        debug_assert!(n <= 64);
        // As many bits at a time as the current byte has room for. The bits
        // of the last byte past the length are always zero, so OR is enough.
        let mut left = n;
        while left > 0 {
            let off = (self.len % 8) as u32;
            if off == 0 {
                self.buf.push(0);
            }
            let room = 8 - off;
            let take = room.min(left);
            let chunk = ((v >> (left - take)) & ((1u64 << take) - 1)) as u8;
            if let Some(last) = self.buf.last_mut() {
                *last |= chunk << (room - take);
            }
            self.len += take as u64;
            left -= take;
        }
    }

    /// `BB`: the low two bits of `v`.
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

    /// `RC`: a raw byte.
    pub fn rc(&mut self, v: u8) {
        let off = (self.len % 8) as u32;
        if off == 0 {
            self.buf.push(v);
        } else {
            // The high bits finish the current byte, the low bits start the next.
            if let Some(last) = self.buf.last_mut() {
                *last |= v >> off;
            }
            self.buf.push(v << (8 - off));
        }
        self.len += 8;
    }

    /// Raw bytes, written bit-aligned to the current position.
    pub fn bytes(&mut self, data: &[u8]) {
        if self.len.is_multiple_of(8) {
            self.buf.extend_from_slice(data);
            self.len += data.len() as u64 * 8;
        } else {
            for &b in data {
                self.rc(b);
            }
        }
    }

    /// `RS`: raw little-endian 16-bit integer.
    pub fn rs(&mut self, v: i16) {
        self.bytes(&v.to_le_bytes());
    }

    /// `RL`: raw little-endian 32-bit integer.
    pub fn rl(&mut self, v: i32) {
        self.bytes(&v.to_le_bytes());
    }

    /// Raw little-endian 64-bit integer.
    pub fn rll(&mut self, v: u64) {
        self.bytes(&v.to_le_bytes());
    }

    /// `RD`: raw little-endian IEEE double.
    pub fn rd(&mut self, v: f64) {
        self.bytes(&v.to_le_bytes());
    }

    /// `2RD`: two raw doubles.
    pub fn rd2(&mut self, p: Point2) {
        self.rd(p.x);
        self.rd(p.y);
    }

    /// `3RD`: three raw doubles.
    pub fn rd3(&mut self, p: Point3) {
        self.rd(p.x);
        self.rd(p.y);
        self.rd(p.z);
    }

    // ---- compressed forms ----------------------------------------------------

    /// `BS`: 0 and 256 as a 2-bit code, 1 to 255 as a code plus one byte, anything else as a code plus a raw 16-bit value.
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

    /// `BL`: 0 as a 2-bit code, 1 to 255 as a code plus one byte, anything else as a code plus a raw 32-bit value.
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
        let len = (64 - v.leading_zeros()).div_ceil(8);
        if len > 7 {
            return Err(Error::invalid("BLL", format!("{v:#x} needs 8 bytes")));
        }
        self.bits(len as u64, 3);
        for i in 0..len {
            self.rc((v >> (8 * i)) as u8);
        }
        Ok(())
    }

    /// `BD`: 1.0 and 0.0 get the short codes, anything else a raw double.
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

    /// `2BD`: two bit doubles.
    pub fn bd2(&mut self, p: Point2) {
        self.bd(p.x);
        self.bd(p.y);
    }

    /// `3BD`: three bit doubles.
    pub fn bd3(&mut self, p: Point3) {
        self.bd(p.x);
        self.bd(p.y);
        self.bd(p.z);
    }

    /// `DD`: bit double with default, using the shortest form that reproduces `v` exactly.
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

    /// `BT` (§2.10): from R2000 a leading zero flag bit, then `BD` unless the value is 0.0.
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

    /// `BE` (§2.8): from R2000 a flag bit for the default extrusion (0, 0, 1), else `3BD`.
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

    /// `MS`: modular short, 15 data bits per 16-bit word, high bit means another word follows.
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

    /// A handle reference (§2.13): code and byte count nibbles, then the value's bytes, most significant first.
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

    /// `TU`; with `nul`, a terminating NUL is added and counted in the length.
    pub fn tu(&mut self, s: &str, nul: bool) -> Result<()> {
        let mut units: Vec<u16> = s.encode_utf16().collect();
        if nul {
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

    /// `OT`: object type; a `BS` before R2010, otherwise the R2010+ compact form.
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
