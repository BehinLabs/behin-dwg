//! §24 AcDb:AcDsPrototype_1b (DataStorage), R2013+: binary data attached to
//! objects (ACIS SAB streams of REGION/3DSOLID), keyed by handle.
//!
//! This is a byte stream of file segments, each found through the segment
//! index. Reading resolves the data index into (handle, bytes) records,
//! reassembling records that were split into blob pages. A drawing that was
//! read keeps its section unchanged; [`DataStorage::write`] builds a new one
//! from records (see [`write`]).

mod write;

pub use write::{INLINE_MAX, PAGE_MAX, SCHEMA_ASM, SCHEMA_THUMBNAIL, schema_of};

use crate::bits::BitReader;

/// Whether R2013+ ACIS bodies that have no place in the file yet (bodies
/// read from DXF) are written, with a DataStorage section built for them.
/// On unless the environment sets `DWG_NO_DATASTORAGE_WRITE`, which restores
/// the earlier behaviour: such bodies are left out of a DWG.
pub fn write_enabled() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("DWG_NO_DATASTORAGE_WRITE").is_none())
}
use crate::error::{Error, Result};

const BLOB_REFERENCE: u32 = 0xBB10_6BB1;

/// §24.1.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DsHeader {
    /// Signature of the file header (first 4 bytes of the section).
    pub signature: u32,
    /// Size of the file header.
    pub header_size: i32,
    /// Not explained by the spec.
    pub unknown1: i32,
    /// Format version.
    pub version: i32,
    /// Not explained by the spec.
    pub unknown2: i32,
    /// Revision number of the file.
    pub revision: i32,
    /// Offset of the segment index segment.
    pub segment_index_offset: i32,
    /// Not explained by the spec.
    pub segment_index_unknown: i32,
    /// Number of entries in the segment index.
    pub segment_index_count: i32,
    /// Index of the schema index segment.
    pub schema_index_segment: i32,
    /// Index of the data index segment.
    pub data_index_segment: i32,
    /// Index of the search segment.
    pub search_segment: i32,
    /// Index of the previous save.
    pub previous_save_index: i32,
    /// Size of the file as stored.
    pub file_size: i32,
}

/// §24.2.1 a file segment header.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SegmentHeader {
    /// Segment signature.
    pub signature: i16,
    /// Six-byte segment type name.
    pub name: [u8; 6],
    /// Index of the segment.
    pub index: i32,
    /// Not explained by the spec.
    pub unknown1: i32,
    /// Size of the segment.
    pub size: i32,
    /// Not explained by the spec.
    pub unknown2: i32,
    /// Revision number of the segment.
    pub revision: i32,
    /// Not explained by the spec.
    pub unknown3: i32,
    /// Alignment of system data.
    pub system_data_alignment: i32,
    /// Alignment of object data.
    pub object_data_alignment: i32,
}

const SEGMENT_HEADER_LEN: usize = 2 + 6 + 4 * 8 + 8;

/// The decoded `AcDb:AcDsPrototype_1b` section: its header, segment table and the data records keyed by object handle.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DataStorage {
    /// The file header.
    pub header: DsHeader,
    /// (offset, size) per segment.
    pub segments: Vec<(u64, u32)>,
    /// The data records: (object handle, bytes).
    pub records: Vec<(u64, Vec<u8>)>,
}

fn reader_at(data: &[u8], at: u64) -> Result<BitReader<'_>> {
    let mut r = BitReader::new(data);
    r.set_position(
        at.checked_mul(8)
            .ok_or_else(|| Error::invalid("data storage", "offset overflow"))?,
    )?;
    Ok(r)
}

fn u32le(r: &mut BitReader) -> Result<u32> {
    Ok(r.rl()? as u32)
}

impl DataStorage {
    /// Parses the section: resolves the segment and data indexes into `(handle, bytes)` records.
    pub fn read(data: &[u8]) -> Result<DataStorage> {
        let mut r = BitReader::new(data);
        let mut h = DsHeader {
            signature: u32le(&mut r)?,
            ..Default::default()
        };
        for f in [
            &mut h.header_size,
            &mut h.unknown1,
            &mut h.version,
            &mut h.unknown2,
            &mut h.revision,
            &mut h.segment_index_offset,
            &mut h.segment_index_unknown,
            &mut h.segment_index_count,
            &mut h.schema_index_segment,
            &mut h.data_index_segment,
            &mut h.search_segment,
            &mut h.previous_save_index,
            &mut h.file_size,
        ] {
            *f = r.rl()?;
        }
        let mut ds = DataStorage {
            header: h.clone(),
            ..Default::default()
        };

        // Segment index (§24.2.2.1): after its own segment header.
        let at = (h.segment_index_offset as u32 as u64).saturating_add(SEGMENT_HEADER_LEN as u64);
        let mut r = reader_at(data, at)?;
        for _ in 0..h.segment_index_count.max(0) {
            ds.segments.push((r.rll()?, u32le(&mut r)?));
        }
        let segment = |i: i32| -> Result<(u64, SegmentHeader)> {
            let (off, _) = *ds
                .segments
                .get(
                    usize::try_from(i)
                        .map_err(|_| Error::invalid("data storage", "negative segment index"))?,
                )
                .ok_or_else(|| {
                    Error::invalid("data storage", format!("segment {i} not in index"))
                })?;
            let mut r = reader_at(data, off)?;
            let sh = SegmentHeader {
                signature: r.rs()?,
                name: r.array()?,
                index: r.rl()?,
                unknown1: r.rl()?,
                size: r.rl()?,
                unknown2: r.rl()?,
                revision: r.rl()?,
                unknown3: r.rl()?,
                system_data_alignment: r.rl()?,
                object_data_alignment: r.rl()?,
            };
            Ok((off, sh))
        };

        // Data index (§24.2.2.2).
        let (di_off, _) = segment(h.data_index_segment)?;
        let mut r = reader_at(data, di_off.saturating_add(SEGMENT_HEADER_LEN as u64))?;
        let count = r.rl()?.max(0);
        let _unknown = r.rl()?;
        let mut entries = Vec::new();
        for _ in 0..count {
            let seg = u32le(&mut r)?;
            let local = u32le(&mut r)?;
            let _schema = u32le(&mut r)?;
            if seg != 0 {
                entries.push((seg, local));
            }
        }

        // Data segments (§24.2.2.3): headers at the local offsets, then records.
        let mut by_segment: Vec<u32> = entries.iter().map(|e| e.0).collect();
        by_segment.sort();
        by_segment.dedup();
        for seg in by_segment {
            let (seg_off, sh) = segment(seg as i32)?;
            let locals: Vec<u32> = entries.iter().filter(|e| e.0 == seg).map(|e| e.1).collect();
            // Local offsets count from the end of the segment header, and the
            // records start at the object data alignment (see ERRATA.md).
            let body = seg_off.saturating_add(SEGMENT_HEADER_LEN as u64);
            let mut headers = Vec::new();
            for &local in &locals {
                let mut r = reader_at(data, body.saturating_add(local as u64))?;
                let _entry_size = u32le(&mut r)?;
                let _unknown = u32le(&mut r)?;
                let handle = r.rll()?;
                let offset = u32le(&mut r)?;
                headers.push((handle, offset));
            }
            let data_start = seg_off.saturating_add((sh.object_data_alignment.max(0) as u64) << 4);
            let seg_end = seg_off.saturating_add(sh.size.max(0) as u64);
            let mut starts: Vec<u64> = headers
                .iter()
                .map(|h| data_start.saturating_add(h.1 as u64))
                .collect();
            starts.sort();
            for &(handle, offset) in &headers {
                let start = data_start.saturating_add(offset as u64);
                let next = starts
                    .iter()
                    .copied()
                    .find(|&s| s > start)
                    .unwrap_or(seg_end.max(start));
                let max_size = next.saturating_sub(start);
                let mut r = reader_at(data, start)?;
                let size = u32le(&mut r)?;
                let bytes = if size as u64 + 4 <= max_size {
                    r.bytes(size as usize)?
                } else if size == BLOB_REFERENCE {
                    ds.read_blob(data, &mut r, &segment)?
                } else {
                    return Err(Error::invalid(
                        "data storage",
                        format!("record of {size} bytes in {max_size}"),
                    ));
                };
                ds.records.push((handle, bytes));
            }
        }
        Ok(ds)
    }

    /// §24.2.2.3.1 and §24.2.2.4: gather a record split into blob pages.
    fn read_blob(
        &self,
        data: &[u8],
        r: &mut BitReader,
        segment: &impl Fn(i32) -> Result<(u64, SegmentHeader)>,
    ) -> Result<Vec<u8>> {
        let total = r.rll()?;
        let pages = u32le(r)?;
        let _record_size = u32le(r)?;
        let _page_size = u32le(r)?;
        let _last_page_size = u32le(r)?;
        let _u1 = u32le(r)?;
        let _u2 = u32le(r)?;
        if total > data.len() as u64 * 4 {
            return Err(Error::invalid("data storage", "implausible blob size"));
        }
        let mut out = Vec::with_capacity(total as usize);
        for _ in 0..pages {
            let seg = u32le(r)?;
            let _size = u32le(r)?;
            let (off, _) = segment(seg as i32)?;
            let mut b = reader_at(data, off.saturating_add(SEGMENT_HEADER_LEN as u64))?;
            let _total = b.rll()?;
            let _start = b.rll()?;
            let _index = b.rl()?;
            let _count = b.rl()?;
            let n = b.rll()?;
            out.extend(b.bytes(n as usize)?);
        }
        Ok(out)
    }

    /// A new section holding `records` (object handle, bytes), in the layout
    /// of a freshly saved file. PNG records go under the thumbnail schema, the
    /// rest under ASM data; a handle given twice keeps its last bytes.
    pub fn write<B: AsRef<[u8]>>(records: &[(u64, B)]) -> Result<Vec<u8>> {
        write::write(records)
    }

    /// The record attached to an object handle.
    pub fn record(&self, handle: u64) -> Option<&[u8]> {
        self.records
            .iter()
            .find(|r| r.0 == handle)
            .map(|r| &r.1[..])
    }
}
