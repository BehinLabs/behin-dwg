//! §26 SECOND FILE HEADER (R13–R15), worked out against real files.
//!
//! It is a bit stream between two sentinels:
//!
//! ```text
//! RL   size: offset of the end sentinel from the start of this field
//! BL   address of the start sentinel
//! RC×6 version string, RC×5 zero, RC maintenance version
//! B×4  zero
//! RC…  unknown bytes ending in 0x01, version code (AutoCAD writes six:
//!      10 84 74 78 01 06; another R2000 writer five: 14 64 78 01 06 and
//!      the nextgis samples 10 7d a4 74 01 06)
//! (RC record number, BL address, BL size) × number of file-header locators
//! BS   number of handle records (14)
//! (RC length, RC index, RC×length handle bytes) × that number
//! padding to a byte boundary
//! RS   CRC-8 (seed 0xC0C1) over everything from the size field to here
//! RC×8 junk (R14+)
//! ```

use crate::bits::{BitReader, BitWriter};
use crate::checksum::crc8;
use crate::error::{Error, Result};
use crate::version::Version;

/// Sentinel that starts the second file header.
pub const START_SENTINEL: [u8; 16] = [
    0xD4, 0x7B, 0x21, 0xCE, 0x28, 0x93, 0x9F, 0xBF, 0x53, 0x24, 0x40, 0x09, 0x12, 0x3C, 0xAA, 0x01,
];
/// Sentinel that ends the second file header.
pub const END_SENTINEL: [u8; 16] = [
    0x2B, 0x84, 0xDE, 0x31, 0xD7, 0x6C, 0x60, 0x40, 0xAC, 0xDB, 0xBF, 0xF6, 0xED, 0xC3, 0x55, 0xFE,
];

/// The second file header of an R13 to R2000 file: a copy of the file header locators and the key table handles, between two sentinels.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SecondHeader {
    /// Address of the start sentinel in the file (`BL`).
    pub address: u32,
    /// Version string, for example `AC1015`.
    pub version: [u8; 6],
    /// Five bytes the spec calls zero.
    pub zeros: [u8; 5],
    /// Maintenance release version byte.
    pub maint_version: u8,
    /// The four bits the spec calls zero (kept in case they are not).
    pub bits4: u8,
    /// The undocumented bytes that end in 0x01 followed by a version code.
    pub unknown: Vec<u8>,
    /// (number, address, size) per section locator.
    pub records: Vec<(u8, u32, u32)>,
    /// (index, handle bytes, most significant first): 0 HANDSEED, 1 BLOCK control,
    /// 2 LAYER, 3 STYLE, 4 LTYPE, 5 VIEW, 6 UCS, 7 VPORT, 8 APPID, 9 DIMSTYLE,
    /// 10 VX, 11 named objects dictionary, 12 default MLINESTYLE, 13 group dictionary.
    pub handles: Vec<(u8, Vec<u8>)>,
    /// The padding bits before the CRC (not always zero), and their count.
    pub pad: (u8, u32),
    /// R14+.
    pub junk: [u8; 8],
}

impl SecondHeader {
    /// Parse the second header that starts (with its sentinel) at `bytes[0]`.
    /// `num_records` is the number of section locators in the file header.
    pub fn read(bytes: &[u8], version: Version, num_records: usize) -> Result<SecondHeader> {
        let what = "second file header";
        let mut r = BitReader::new(bytes);
        r.sentinel(&START_SENTINEL, what)?;
        let size = r.rl()? as u32 as usize;
        let mut h = SecondHeader {
            address: r.bl()? as u32,
            ..Default::default()
        };
        h.version = r.array()?;
        h.zeros = r.array()?;
        h.maint_version = r.rc()?;
        h.bits4 = r.bits(4)? as u8;
        loop {
            h.unknown.push(r.rc()?);
            let n = h.unknown.len();
            // The block ends with 0x01 and the version code. Before that
            // AutoCAD writes 0x78 (…74 78 01 06) and another R2000 writer
            // 0x74 (…a4 74 01 06), so the 0x01 is the marker.
            if n >= 3 && h.unknown[n - 2] == 0x01 {
                break;
            }
            if n >= 12 {
                return Err(Error::invalid(what, "no 0x01 marker before the records"));
            }
        }
        for _ in 0..num_records {
            h.records.push((r.rc()?, r.bl()? as u32, r.bl()? as u32));
        }
        let n = r.bs()? as u16;
        for _ in 0..n {
            let len = r.rc()? as usize;
            let index = r.rc()?;
            h.handles.push((index, r.bytes(len)?));
        }
        let pad_bits = ((8 - r.position() % 8) % 8) as u32;
        h.pad = (r.bits(pad_bits)? as u8, pad_bits);
        let crc_at = (r.position() / 8) as usize;
        let stored = r.rs()? as u16;
        let computed = crc8(0xC0C1, &bytes[16..crc_at]);
        if stored != computed {
            return Err(Error::Checksum {
                what,
                expected: stored as u64,
                computed: computed as u64,
            });
        }
        if version >= Version::R14 {
            h.junk = r.array()?;
        }
        let end = 16 + size;
        if bytes.get(end..end + 16) != Some(&END_SENTINEL[..]) {
            return Err(Error::invalid(what, "end sentinel not where the size says"));
        }
        Ok(h)
    }

    /// Serialises the second header for `version`, from the start sentinel through the end sentinel; the inverse of [`SecondHeader::read`].
    pub fn write(&self, version: Version) -> Vec<u8> {
        let mut w = BitWriter::new();
        w.rl(0); // size, patched below
        w.bl(self.address as i32);
        w.bytes(&self.version);
        w.bytes(&self.zeros);
        w.rc(self.maint_version);
        w.bits(self.bits4 as u64, 4);
        w.bytes(&self.unknown);
        for &(n, a, s) in &self.records {
            w.rc(n);
            w.bl(a as i32);
            w.bl(s as i32);
        }
        w.bs(self.handles.len() as i16);
        for (index, bytes) in &self.handles {
            w.rc(bytes.len() as u8);
            w.rc(*index);
            w.bytes(bytes);
        }
        let pad_bits = ((8 - w.bit_len() % 8) % 8) as u32;
        let pad = if self.pad.1 == pad_bits {
            self.pad.0
        } else {
            0
        };
        w.bits(pad as u64, pad_bits);
        // The size (to the end sentinel) is covered by the CRC, so set it first.
        let junk = if version >= Version::R14 { 8 } else { 0 };
        let size = (w.as_bytes().len() + 2 + junk) as i32;
        w.patch_rl(0, size);
        let crc = crc8(0xC0C1, w.as_bytes());
        w.rs(crc as i16);
        if version >= Version::R14 {
            w.bytes(&self.junk);
        }
        let mut out = START_SENTINEL.to_vec();
        out.extend_from_slice(w.as_bytes());
        out.extend_from_slice(&END_SENTINEL);
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The unknown block of the nextgis samples (`10 7d a4 74 01 06`) ends in
    /// 0x74 0x01, not AutoCAD's 0x78 0x01.
    #[test]
    fn unknown_block_variants_roundtrip() {
        for unknown in [
            vec![0x10, 0x84, 0x74, 0x78, 0x01, 0x06],
            vec![0x14, 0x64, 0x78, 0x01, 0x06],
            vec![0x10, 0x7d, 0xa4, 0x74, 0x01, 0x06],
        ] {
            let h = SecondHeader {
                address: 1234,
                version: *b"AC1015",
                maint_version: 15,
                unknown: unknown.clone(),
                records: vec![(0, 1, 2), (1, 3, 4)],
                handles: vec![(0, vec![1, 2]), (1, vec![5])],
                ..Default::default()
            };
            let bytes = h.write(Version::R2000);
            let mut file = bytes.clone();
            file.extend_from_slice(&END_SENTINEL);
            let back = SecondHeader::read(&file, Version::R2000, 2).unwrap();
            assert_eq!(back.unknown, unknown);
            assert_eq!(back.records, h.records);
        }
    }
}
