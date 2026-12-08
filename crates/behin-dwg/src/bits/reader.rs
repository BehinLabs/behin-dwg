//! Bit-level reader for the compressed data forms of spec §2.
//!
//! Bits are consumed most-significant-bit first within each byte; multi-byte raw
//! values are little-endian unless stated otherwise.

use super::types::{HandleRef, Point2, Point3};
use crate::error::{Error, Result};
use crate::version::Version;

/// Reads bit-coded values from a byte slice, most-significant bit first, within an optional bit limit.
#[derive(Debug, Clone)]
pub struct BitReader<'a> {
    data: &'a [u8],
    /// Current position, in bits from the start of `data`.
    pos: u64,
    /// Exclusive upper bound for reads, in bits.
    end: u64,
}

impl<'a> BitReader<'a> {
    /// A reader over all of `data`, positioned at bit 0.
    pub fn new(data: &'a [u8]) -> Self {
        BitReader {
            data,
            pos: 0,
            end: data.len() as u64 * 8,
        }
    }

    /// A reader over `data` that refuses to read at or past bit `end`.
    pub fn with_end(data: &'a [u8], end: u64) -> Self {
        let end = end.min(data.len() as u64 * 8);
        BitReader { data, pos: 0, end }
    }

    /// The underlying bytes (not limited by the read limit).
    pub fn data(&self) -> &'a [u8] {
        self.data
    }

    /// Current position in bits from the start of the data.
    pub fn position(&self) -> u64 {
        self.pos
    }

    /// The exclusive read limit in bits.
    pub fn end(&self) -> u64 {
        self.end
    }

    /// Moves to `bit`; [`Error::Eof`] if that is past the read limit.
    pub fn set_position(&mut self, bit: u64) -> Result<()> {
        if bit > self.end {
            return Err(Error::Eof { bit, needed: 0 });
        }
        self.pos = bit;
        Ok(())
    }

    /// Lower the read limit (never raises it).
    pub fn set_end(&mut self, end: u64) {
        self.end = self.end.min(end);
    }

    /// Bits left before the read limit.
    pub fn remaining_bits(&self) -> u64 {
        self.end.saturating_sub(self.pos)
    }

    /// Whole bytes left before the read limit.
    pub fn remaining_bytes(&self) -> u64 {
        self.remaining_bits() / 8
    }

    /// True when the position is on a byte boundary.
    pub fn is_byte_aligned(&self) -> bool {
        self.pos.is_multiple_of(8)
    }

    /// Skips forward to the next byte boundary (no-op when already aligned).
    pub fn align_to_byte(&mut self) {
        self.pos = self.pos.div_ceil(8) * 8;
    }

    fn need(&self, bits: u64) -> Result<()> {
        if self.remaining_bits() < bits {
            Err(Error::Eof {
                bit: self.pos,
                needed: bits - self.remaining_bits(),
            })
        } else {
            Ok(())
        }
    }

    /// Ensure at least `bytes` bytes remain; use before allocating from file-supplied sizes.
    pub fn check_bytes(&self, bytes: u64) -> Result<()> {
        self.need(bytes.saturating_mul(8))
    }

    // ---- primitives ----------------------------------------------------------

    /// `B`: a single bit.
    pub fn b(&mut self) -> Result<bool> {
        self.need(1)?;
        let byte = self.data[(self.pos / 8) as usize];
        let bit = (byte >> (7 - (self.pos % 8))) & 1;
        self.pos += 1;
        Ok(bit == 1)
    }

    /// Read `n` (≤ 64) bits as an unsigned integer, MSB first.
    pub fn bits(&mut self, n: u32) -> Result<u64> {
        debug_assert!(n <= 64);
        self.need(n as u64)?;
        if n == 0 {
            return Ok(0);
        }
        let byte = (self.pos / 8) as usize;
        let off = (self.pos % 8) as u32;
        // Eight bytes from the current one hold any `n` up to 57 whole: one
        // load and two shifts instead of a step per byte.
        if n + off <= 64
            && let Some(word) = self.data.get(byte..byte + 8)
        {
            let mut w = [0u8; 8];
            w.copy_from_slice(word);
            let v = (u64::from_be_bytes(w) << off) >> (64 - n);
            self.pos += n as u64;
            return Ok(v);
        }
        let mut v = 0u64;
        let mut left = n;
        while left > 0 {
            let byte = self.data[(self.pos / 8) as usize];
            let off = (self.pos % 8) as u32;
            let take = (8 - off).min(left);
            let chunk = (byte >> (8 - off - take)) & ((1u16 << take) - 1) as u8;
            v = (v << take) | chunk as u64;
            self.pos += take as u64;
            left -= take;
        }
        Ok(v)
    }

    /// `BB`: two bits.
    pub fn bb(&mut self) -> Result<u8> {
        Ok(self.bits(2)? as u8)
    }

    /// `3B` (§2.1): 1–3 bits, stopping after the first zero bit; yields 0, 2, 6 or 7.
    pub fn b3(&mut self) -> Result<u8> {
        let mut v = 0u8;
        for _ in 0..3 {
            let bit = self.b()?;
            v = (v << 1) | bit as u8;
            if !bit {
                break;
            }
        }
        Ok(v)
    }

    /// `RC`: raw byte.
    pub fn rc(&mut self) -> Result<u8> {
        self.need(8)?;
        let byte = (self.pos / 8) as usize;
        let off = (self.pos % 8) as u32;
        let v = if off == 0 {
            self.data[byte]
        } else {
            // Within the limit, so the next byte exists: the high bits of one
            // byte and the low bits of the next.
            (self.data[byte] << off) | (self.data[byte + 1] >> (8 - off))
        };
        self.pos += 8;
        Ok(v)
    }

    /// Read `N` raw bytes.
    pub fn array<const N: usize>(&mut self) -> Result<[u8; N]> {
        self.need(N as u64 * 8)?;
        let mut out = [0u8; N];
        if self.pos.is_multiple_of(8) {
            let start = (self.pos / 8) as usize;
            out.copy_from_slice(&self.data[start..start + N]);
            self.pos += N as u64 * 8;
        } else {
            for b in &mut out {
                *b = self.rc()?;
            }
        }
        Ok(out)
    }

    /// Copy the next `n` bits verbatim (for preserving unknown data).
    pub fn take_bits(&mut self, n: u64) -> Result<super::BitWriter> {
        self.need(n)?;
        let mut w = super::BitWriter::new();
        let mut left = n;
        while left >= 8 {
            w.rc(self.rc()?);
            left -= 8;
        }
        w.bits(self.bits(left as u32)?, left as u32);
        Ok(w)
    }

    /// Read `n` raw bytes.
    pub fn bytes(&mut self, n: usize) -> Result<Vec<u8>> {
        self.check_bytes(n as u64)?;
        if self.pos.is_multiple_of(8) {
            let start = (self.pos / 8) as usize;
            self.pos += n as u64 * 8;
            Ok(self.data[start..start + n].to_vec())
        } else {
            (0..n).map(|_| self.rc()).collect()
        }
    }

    /// `RS`: raw little-endian i16.
    pub fn rs(&mut self) -> Result<i16> {
        Ok(i16::from_le_bytes(self.array()?))
    }

    /// `RL`: raw little-endian i32.
    pub fn rl(&mut self) -> Result<i32> {
        Ok(i32::from_le_bytes(self.array()?))
    }

    /// Raw little-endian u64.
    pub fn rll(&mut self) -> Result<u64> {
        Ok(u64::from_le_bytes(self.array()?))
    }

    /// `RD`: raw little-endian IEEE double.
    pub fn rd(&mut self) -> Result<f64> {
        Ok(f64::from_le_bytes(self.array()?))
    }

    /// `2RD`: two raw little-endian doubles.
    pub fn rd2(&mut self) -> Result<Point2> {
        Ok(Point2 {
            x: self.rd()?,
            y: self.rd()?,
        })
    }

    /// `3RD`: three raw little-endian doubles.
    pub fn rd3(&mut self) -> Result<Point3> {
        Ok(Point3 {
            x: self.rd()?,
            y: self.rd()?,
            z: self.rd()?,
        })
    }

    // ---- compressed forms ----------------------------------------------------

    /// `BS` (§2.2).
    pub fn bs(&mut self) -> Result<i16> {
        Ok(match self.bb()? {
            0 => self.rs()?,
            1 => self.rc()? as i16,
            2 => 0,
            _ => 256,
        })
    }

    /// `BL` (§2.3).
    pub fn bl(&mut self) -> Result<i32> {
        match self.bb()? {
            0 => self.rl(),
            1 => Ok(self.rc()? as i32),
            2 => Ok(0),
            _ => Err(Error::invalid(
                "bitlong",
                format!("unused code 11 at bit {}", self.pos - 2),
            )),
        }
    }

    /// `BLL` (§2.4): a `3B` byte count followed by that many little-endian bytes.
    pub fn bll(&mut self) -> Result<u64> {
        let len = self.bits(3)? as u8;
        let mut v = 0u64;
        for i in 0..len {
            v |= (self.rc()? as u64) << (8 * i);
        }
        Ok(v)
    }

    /// `BD` (§2.5).
    pub fn bd(&mut self) -> Result<f64> {
        match self.bb()? {
            0 => self.rd(),
            1 => Ok(1.0),
            2 => Ok(0.0),
            _ => Err(Error::invalid(
                "bitdouble",
                format!("unused code 11 at bit {}", self.pos - 2),
            )),
        }
    }

    /// `2BD`: two bit doubles.
    pub fn bd2(&mut self) -> Result<Point2> {
        Ok(Point2 {
            x: self.bd()?,
            y: self.bd()?,
        })
    }

    /// `3BD`: three bit doubles.
    pub fn bd3(&mut self) -> Result<Point3> {
        Ok(Point3 {
            x: self.bd()?,
            y: self.bd()?,
            z: self.bd()?,
        })
    }

    /// `DD` (§2.9): bitdouble with default.
    pub fn dd(&mut self, default: f64) -> Result<f64> {
        let mut b = default.to_le_bytes();
        match self.bb()? {
            0 => {}
            1 => b[..4].copy_from_slice(&self.array::<4>()?),
            2 => {
                let d = self.array::<6>()?;
                b[4..6].copy_from_slice(&d[..2]);
                b[..4].copy_from_slice(&d[2..]);
            }
            _ => return self.rd(),
        }
        Ok(f64::from_le_bytes(b))
    }

    /// `BT` (§2.10): thickness.
    pub fn bt(&mut self, v: Version) -> Result<f64> {
        if v >= Version::R2000 && self.b()? {
            Ok(0.0)
        } else {
            self.bd()
        }
    }

    /// `BE` (§2.8): extrusion.
    pub fn be(&mut self, v: Version) -> Result<Point3> {
        if v >= Version::R2000 && self.b()? {
            Ok(Point3::Z_AXIS)
        } else {
            self.bd3()
        }
    }

    /// `MC` (§2.6), signed: the 0x40 bit of the final byte negates the value.
    pub fn mc(&mut self) -> Result<i64> {
        let mut v = 0u64;
        for i in 0..10u32 {
            let byte = self.rc()?;
            if byte & 0x80 == 0 {
                let mag = v | (((byte & 0x3F) as u64) << (7 * i));
                let mag = mag as i64;
                return Ok(if byte & 0x40 != 0 {
                    mag.wrapping_neg()
                } else {
                    mag
                });
            }
            v |= ((byte & 0x7F) as u64) << (7 * i);
        }
        Err(Error::invalid("modular char", "longer than 10 bytes"))
    }

    /// `MC`, unsigned (object-map handle deltas, R2010+ handle-stream size).
    pub fn umc(&mut self) -> Result<u64> {
        let mut v = 0u64;
        for i in 0..10u32 {
            let byte = self.rc()?;
            v |= ((byte & 0x7F) as u64) << (7 * i);
            if byte & 0x80 == 0 {
                return Ok(v);
            }
        }
        Err(Error::invalid("modular char", "longer than 10 bytes"))
    }

    /// `MS` (§2.7): modular short (unsigned; used for object sizes).
    pub fn ms(&mut self) -> Result<u32> {
        let mut v = 0u64;
        for i in 0..3u32 {
            let word = self.rs()? as u16;
            v |= ((word & 0x7FFF) as u64) << (15 * i);
            if word & 0x8000 == 0 {
                return u32::try_from(v).map_err(|_| Error::invalid("modular short", "overflow"));
            }
        }
        Err(Error::invalid("modular short", "longer than 3 words"))
    }

    /// `H` (§2.13).
    pub fn handle(&mut self) -> Result<HandleRef> {
        let first = self.rc()?;
        let code = first >> 4;
        let counter = first & 0x0F;
        if counter > 8 {
            return Err(Error::invalid("handle", format!("counter {counter} > 8")));
        }
        let mut value = 0u64;
        for _ in 0..counter {
            value = (value << 8) | self.rc()? as u64;
        }
        Ok(HandleRef { code, value })
    }

    /// `T` as raw bytes: BS length followed by that many bytes (codepage-encoded).
    pub fn t_bytes(&mut self) -> Result<Vec<u8>> {
        let len = self.bs()? as u16 as usize;
        self.bytes(len)
    }

    /// `TU`: BS character count followed by UTF-16LE code units. Trailing NULs are dropped.
    pub fn tu(&mut self) -> Result<String> {
        let mut units = self.tu_units()?;
        while units.last() == Some(&0) {
            units.pop();
        }
        Ok(String::from_utf16_lossy(&units))
    }

    /// `TU` as raw UTF-16 code units, including any terminator.
    pub fn tu_units(&mut self) -> Result<Vec<u16>> {
        let len = self.bs()? as u16 as usize;
        self.check_bytes(len as u64 * 2)?;
        (0..len).map(|_| Ok(self.rs()? as u16)).collect()
    }

    /// `OT` (§2.12): object type.
    pub fn ot(&mut self, v: Version) -> Result<u16> {
        if v < Version::R2010 {
            return Ok(self.bs()? as u16);
        }
        Ok(match self.bb()? {
            0 => self.rc()? as u16,
            1 => self.rc()? as u16 + 0x1F0,
            _ => self.rs()? as u16,
        })
    }

    /// `SN`: check a 16-byte sentinel.
    pub fn sentinel(&mut self, expected: &[u8; 16], what: &'static str) -> Result<()> {
        let at = self.pos;
        let got = self.array::<16>()?;
        if &got != expected {
            return Err(Error::invalid(
                what,
                format!("bad sentinel at bit {at}: {got:02X?}"),
            ));
        }
        Ok(())
    }
}
