//! `AcDb:Handles`, the object map (§23): handle → location of each object.
//!
//! The map is a series of chunks. Each one is a big-endian `RS` size (counting the
//! size bytes themselves), then pairs of (unsigned `MC` handle delta, signed `MC`
//! location delta), then a big-endian CRC-8 over the size and pairs. Deltas restart
//! from zero in each chunk. A chunk of size 2 (no pairs) ends the map.
//!
//! The spec says chunks are cut off at 2032 bytes. In practice the cut-off differs
//! slightly between writers (R13–R15 AutoCAD closes a chunk once its pairs exceed
//! 2030 bytes; an R2004 file closes at exactly 2030). The reader therefore records
//! how many entries each chunk held, and the writer reuses that layout while the
//! entries are unchanged.

use crate::bits::{BitReader, BitWriter, Handle};
use crate::checksum::crc8;
use crate::error::{Error, Result};

const CRC_SEED: u16 = 0xC0C1;
/// A chunk is closed once its pairs exceed this many bytes.
pub const MAX_CHUNK: usize = 2030;

/// The `AcDb:Handles` section: for each object handle, where the object is stored.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ObjectMap {
    /// Handles and locations, in file order (handles ascending within each chunk).
    /// For R13–R15 locations are absolute file offsets; for R2004+ they are offsets
    /// into the `AcDb:AcDbObjects` section.
    pub entries: Vec<(Handle, u64)>,
    /// Number of entries in each chunk, as read. Ignored by the writer if it no
    /// longer adds up to `entries.len()`.
    pub chunk_lens: Vec<usize>,
    /// Bytes after the terminating chunk.
    pub tail: Vec<u8>,
}

impl ObjectMap {
    /// Parses the chunked object map, checking each chunk's CRC.
    pub fn read(data: &[u8]) -> Result<ObjectMap> {
        let mut entries = Vec::new();
        let mut chunk_lens = Vec::new();
        let mut pos = 0usize;
        loop {
            let size = data
                .get(pos..pos + 2)
                .map(|b| u16::from_be_bytes([b[0], b[1]]) as usize)
                .ok_or_else(|| Error::invalid("object map", "missing chunk size"))?;
            let end = pos + size;
            let crc_bytes = data
                .get(end..end + 2)
                .filter(|_| size >= 2)
                .ok_or_else(|| {
                    Error::invalid(
                        "object map",
                        format!("chunk of {size} bytes at {pos} overruns"),
                    )
                })?;
            let stored = u16::from_be_bytes([crc_bytes[0], crc_bytes[1]]);
            let computed = crc8(CRC_SEED, &data[pos..end]);
            if stored != computed {
                return Err(Error::Checksum {
                    what: "object map chunk",
                    expected: stored as u64,
                    computed: computed as u64,
                });
            }
            if size == 2 {
                return Ok(ObjectMap {
                    entries,
                    chunk_lens,
                    tail: data[end + 2..].to_vec(),
                });
            }
            let before = entries.len();
            let mut r = BitReader::new(&data[pos + 2..end]);
            let (mut handle, mut loc) = (0u64, 0i64);
            while r.remaining_bytes() > 0 {
                handle = handle.wrapping_add(r.umc()?);
                loc = loc.wrapping_add(r.mc()?);
                let loc = u64::try_from(loc).map_err(|_| {
                    Error::invalid("object map", format!("negative location {loc}"))
                })?;
                entries.push((Handle(handle), loc));
            }
            chunk_lens.push(entries.len() - before);
            pos = end + 2;
        }
    }

    /// Serialises the object map, reusing the recorded chunk layout when it still matches the entries.
    pub fn write(&self) -> Vec<u8> {
        let mut out = Vec::new();
        let mut chunk = BitWriter::new();
        let (mut last_h, mut last_loc) = (0u64, 0i64);
        let flush = |chunk: &mut BitWriter, out: &mut Vec<u8>| {
            let body = std::mem::take(chunk).into_bytes();
            let start = out.len();
            out.extend_from_slice(&((body.len() + 2) as u16).to_be_bytes());
            out.extend_from_slice(&body);
            let crc = crc8(CRC_SEED, &out[start..]);
            out.extend_from_slice(&crc.to_be_bytes());
        };
        let keep_layout = self.chunk_lens.iter().sum::<usize>() == self.entries.len();
        let mut lens = self.chunk_lens.iter().copied();
        let mut left = if keep_layout {
            lens.next().unwrap_or(0)
        } else {
            usize::MAX
        };
        for &(Handle(h), loc) in &self.entries {
            chunk.umc(h.wrapping_sub(last_h));
            chunk.mc((loc as i64).wrapping_sub(last_loc));
            (last_h, last_loc) = (h, loc as i64);
            left = left.saturating_sub(1);
            let full = if keep_layout {
                left == 0
            } else {
                chunk.as_bytes().len() > MAX_CHUNK
            };
            if full {
                flush(&mut chunk, &mut out);
                (last_h, last_loc) = (0, 0);
                if keep_layout {
                    left = lens.next().unwrap_or(0);
                }
            }
        }
        if chunk.bit_len() > 0 {
            flush(&mut chunk, &mut out);
        }
        flush(&mut chunk, &mut out); // empty terminator
        out.extend_from_slice(&self.tail);
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_with_chunking() {
        let entries: Vec<_> = (1..3000u64)
            .map(|i| (Handle(i * 3), 100 + i * 57 % 9000))
            .collect();
        let map = ObjectMap {
            entries,
            ..Default::default()
        };
        let bytes = map.write();
        let back = ObjectMap::read(&bytes).unwrap();
        assert_eq!(back.entries, map.entries);
        assert!(back.chunk_lens.len() > 1);
        assert_eq!(back.write(), bytes);
    }
}
