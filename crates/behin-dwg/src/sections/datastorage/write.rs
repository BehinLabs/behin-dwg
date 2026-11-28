//! Writing §24 AcDb:AcDsPrototype_1b in the layout AutoCAD and the ODA give a
//! freshly saved file (110 of the 129 R2013+ sections in the sample set):
//!
//! ```text
//! 0 (unused)  1 segidx  2 datidx  3 _data_  4 schidx  5 schdat
//! 6.. further _data_ and blob01 segments, in the order they fill   last: search
//! ```
//!
//! Every segment is a 48-byte header, its body and 0x70 padding to a multiple
//! of 0x80 bytes. Records of up to [`INLINE_MAX`] bytes are stored in a data
//! segment; larger ones in blob01 pages of up to [`PAGE_MAX`] bytes, referenced
//! from the data segment. The schemas are the two AutoCAD writes (layout
//! thumbnails and ASM data) with their four attribute schemas.

use super::{BLOB_REFERENCE, SEGMENT_HEADER_LEN};
use crate::error::{Error, Result};

/// The file header's signature, "jard".
const SIGNATURE: u32 = 0x6472_616A;
const FILE_HEADER_LEN: usize = 0x80;
const REVISION: i32 = 1;
/// The largest record stored inline (§24.2.2.3; 253,159 is the largest seen
/// inline and 264,666 the smallest seen as a blob).
pub const INLINE_MAX: usize = 0x40000;
/// The largest blob page (§24.2.2.3: 0xFFFB0, the page size of every
/// two-page blob in the samples).
pub const PAGE_MAX: usize = 0xF_FFB0;
/// A data segment takes no further record once its data reaches this size
/// (the samples split at 2.1–2.8 MB).
const DATA_SEGMENT_TARGET: usize = 0x20_0000;

const SEG_DATA_INDEX: u32 = 2;
const SEG_FIRST_DATA: u32 = 3;
const SEG_SCHEMA_INDEX: u32 = 4;
const SEG_SCHEMA_DATA: u32 = 5;
const SEG_FIRST_FREE: u32 = 6;

/// Schema indices (§24.3; the order AutoCAD writes them).
pub const SCHEMA_THUMBNAIL: u32 = 0;
/// Schema index of the ACIS (ASM) data of 3DSOLID, REGION and similar bodies.
pub const SCHEMA_ASM: u32 = 1;
const SCHEMAS: [&str; 6] = [
    "AcDb_Thumbnail_Schema",
    "AcDb3DSolid_ASM_Data",
    "AcDbDs::TreatedAsObjectDataSchema",
    "AcDbDs::LegacySchema",
    "AcDbDs::IndexedPropertySchema",
    "AcDbDs::HandleAttributeSchema",
];
const ATTR_TREATED_AS_OBJECT_DATA: u32 = 2;
const ATTR_LEGACY: u32 = 3;
const ATTR_INDEXABLE: u32 = 4;
const ATTR_HANDLE: u32 = 5;

/// The schema a record belongs to: PNG data is a layout thumbnail, anything
/// else ASM (ACIS) data.
pub fn schema_of(data: &[u8]) -> u32 {
    if data.starts_with(b"\x89PNG\r\n\x1a\n") {
        SCHEMA_THUMBNAIL
    } else {
        SCHEMA_ASM
    }
}

#[derive(Default)]
struct Bytes(Vec<u8>);

impl Bytes {
    fn u16(&mut self, v: u16) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }
    fn u32(&mut self, v: u32) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }
    fn u64(&mut self, v: u64) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }
    fn cstr(&mut self, s: &str) {
        self.0.extend_from_slice(s.as_bytes());
        self.0.push(0);
    }
    /// Pads with `fill` to a multiple of 16 bytes counted from the segment
    /// start, and returns that position in 16-byte units (an alignment
    /// offset of the segment header).
    fn align16(&mut self, fill: u8) -> Result<i32> {
        let at = (SEGMENT_HEADER_LEN + self.0.len()).next_multiple_of(16);
        self.0.resize(at - SEGMENT_HEADER_LEN, fill);
        i32::try_from(at >> 4).map_err(|_| too_large())
    }
}

fn too_large() -> Error {
    Error::invalid("data storage writer", "section larger than 4 GB")
}

fn u32_of(n: usize) -> Result<u32> {
    u32::try_from(n).map_err(|_| too_large())
}

/// A file segment before it is placed in the stream.
struct Segment {
    name: &'static [u8; 6],
    /// Unknown 1 of the header: 1 in blob01 segments.
    unknown1: i32,
    body: Vec<u8>,
    system_alignment: i32,
    object_alignment: i32,
}

impl Segment {
    fn new(name: &'static [u8; 6], body: Vec<u8>) -> Segment {
        Segment {
            name,
            unknown1: 0,
            body,
            system_alignment: 0,
            object_alignment: 0,
        }
    }

    fn size(&self) -> usize {
        (SEGMENT_HEADER_LEN + self.body.len()).next_multiple_of(0x80)
    }

    fn write(&self, index: u32, out: &mut Vec<u8>) -> Result<()> {
        let size = self.size();
        let mut h = Bytes::default();
        h.u16(0xD5AC);
        h.0.extend_from_slice(self.name);
        h.u32(index);
        h.u32(self.unknown1 as u32);
        // A blob01 header gives the header's own size, not the segment's.
        h.u32(if self.unknown1 == 1 {
            SEGMENT_HEADER_LEN as u32
        } else {
            u32_of(size)?
        });
        h.u32(0);
        h.u32(REVISION as u32);
        h.u32(0);
        h.u32(self.system_alignment as u32);
        h.u32(self.object_alignment as u32);
        h.0.extend_from_slice(&[0x55; 8]);
        debug_assert_eq!(h.0.len(), SEGMENT_HEADER_LEN);
        out.extend_from_slice(&h.0);
        out.extend_from_slice(&self.body);
        out.resize(
            out.len() + size - SEGMENT_HEADER_LEN - self.body.len(),
            0x70,
        );
        Ok(())
    }
}

/// A record placed in a data segment: (data index entry, handle, schema).
struct Placed {
    segment: u32,
    local: u32,
    handle: u64,
    schema: u32,
}

/// Data segments and blob pages being filled, with their segment indices.
struct Layout {
    /// Segments from index [`SEG_FIRST_FREE`] on.
    extra: Vec<Segment>,
    first_data: Option<Segment>,
    placed: Vec<Placed>,
}

/// Record headers and record bytes of one data segment.
#[derive(Default)]
struct DataSegment {
    index: u32,
    headers: Vec<(u64, u32)>,
    data: Bytes,
}

impl DataSegment {
    fn finish(self) -> Result<Segment> {
        let mut body = Bytes::default();
        for &(handle, offset) in &self.headers {
            body.u32(20);
            body.u32(1);
            body.u64(handle);
            body.u32(offset);
        }
        let align = body.align16(0x62)?;
        body.0.extend_from_slice(&self.data.0);
        let mut s = Segment::new(b"_data_", body.0);
        s.object_alignment = align;
        Ok(s)
    }
}

impl Layout {
    /// Stores a finished data segment in its slot.
    fn put(&mut self, seg: DataSegment) -> Result<()> {
        let index = seg.index;
        let s = seg.finish()?;
        match index.checked_sub(SEG_FIRST_FREE) {
            Some(i) => self.extra[i as usize] = s,
            None => self.first_data = Some(s),
        }
        Ok(())
    }

    /// Lays out the records in data segments and blob pages.
    fn build(records: &[(u64, &[u8])]) -> Result<Layout> {
        let mut l = Layout {
            extra: Vec::new(),
            first_data: None,
            placed: Vec::with_capacity(records.len()),
        };
        let mut seg = DataSegment {
            index: SEG_FIRST_DATA,
            ..Default::default()
        };
        for &(handle, data) in records {
            if seg.data.0.len() >= DATA_SEGMENT_TARGET {
                l.put(std::mem::take(&mut seg))?;
                // The index is taken when the segment opens: blob pages
                // filled while it is open number after it.
                seg.index = SEG_FIRST_FREE + l.extra.len() as u32;
                l.extra.push(Segment::new(b"_data_", Vec::new()));
            }
            let local = u32_of(seg.headers.len() * 20)?;
            let offset = u32_of(seg.data.0.len())?;
            seg.headers.push((handle, offset));
            if data.len() <= INLINE_MAX {
                seg.data.u32(u32_of(data.len())?);
                seg.data.0.extend_from_slice(data);
            } else {
                l.blob(&mut seg.data, data)?;
            }
            l.placed.push(Placed {
                segment: seg.index,
                local,
                handle,
                schema: schema_of(data),
            });
        }
        l.put(seg)?;
        Ok(l)
    }

    /// A blob reference record (§24.2.2.3.1) into `r` and one blob01 page
    /// segment (§24.2.2.4) per [`PAGE_MAX`] bytes of `data`.
    fn blob(&mut self, r: &mut Bytes, data: &[u8]) -> Result<()> {
        let pages: Vec<&[u8]> = data.chunks(PAGE_MAX).collect();
        let n = u32_of(pages.len())?;
        r.u32(BLOB_REFERENCE);
        r.u64(data.len() as u64);
        r.u32(n);
        r.u32(32 + 8 * n);
        r.u32(u32_of(pages[0].len())?);
        r.u32(u32_of(pages[pages.len() - 1].len())?);
        r.u32(0);
        r.u32(0);
        for (k, page) in pages.iter().enumerate() {
            r.u32(SEG_FIRST_FREE + self.extra.len() as u32);
            r.u32(u32_of(page.len())?);
            let mut b = Bytes::default();
            b.u64(data.len() as u64);
            b.u64((k * PAGE_MAX) as u64);
            b.u32(k as u32);
            b.u32(n);
            b.u64(page.len() as u64);
            b.0.extend_from_slice(page);
            let mut s = Segment::new(b"blob01", b.0);
            s.unknown1 = 1;
            self.extra.push(s);
        }
        Ok(())
    }
}

/// The attribute instances of the schema data segment: the attribute schema
/// of each, in the order AutoCAD stores them. Each schema uses four: two on
/// the schema itself, two on its `AcDbDs::ID` property.
const ATTRIBUTES: [u32; 8] = [
    ATTR_TREATED_AS_OBJECT_DATA,
    ATTR_LEGACY,
    ATTR_INDEXABLE,
    ATTR_HANDLE,
    ATTR_TREATED_AS_OBJECT_DATA,
    ATTR_LEGACY,
    ATTR_INDEXABLE,
    ATTR_HANDLE,
];

/// The schema index (§24.2.2.5) and schema data (§24.2.2.6) segments.
fn schema_segments() -> Result<(Segment, Segment)> {
    // Schema data: the attribute instances (data size, flags), the schemas,
    // then the property names.
    let mut dat = Bytes::default();
    for &a in &ATTRIBUTES {
        dat.u32(8);
        dat.u32(u32::from(a != ATTR_HANDLE));
    }
    let mut names: Vec<&str> = Vec::new();
    let mut schema_at = Vec::new();
    // (schema attributes, ID property attributes, data property name) of the
    // thumbnail and ASM schemas; ASM uses the first four instances.
    for (attrs, id_attrs, data_name) in [
        ([4u64, 5], [6u64, 7], "Thumbnail_Data"),
        ([0, 1], [2, 3], "ASM_Data"),
    ] {
        schema_at.push(u32_of(dat.0.len())?);
        dat.u16(2);
        attrs.iter().for_each(|&a| dat.u64(a));
        dat.u16(2);
        // AcDbDs::ID: type 10 (8 bytes), its two attributes as values.
        dat.u32(0);
        dat.u32(u32_of(names.len())?);
        names.push("AcDbDs::ID");
        dat.u32(10);
        dat.u16(2);
        id_attrs.iter().for_each(|&a| dat.u64(a));
        // The data: type 15 (no fixed size), no values.
        dat.u32(0);
        dat.u32(u32_of(names.len())?);
        names.push(data_name);
        dat.u32(15);
        dat.u16(0);
    }
    // The attribute schemas: one property each, a boolean (type 1) or, for
    // the handle attribute, a byte (type 7) with property flags 8 and its
    // "unknown 2" of 1, holding one value 0.
    for (prop, kind) in [
        ("AcDbDs::TreatedAsObjectData", 1u32),
        ("AcDbDs::Legacy", 1),
        ("AcDs:Indexable", 1),
        ("AcDbDs::HandleAttribute", 7),
    ] {
        let handle = kind == 7;
        schema_at.push(u32_of(dat.0.len())?);
        dat.u16(0);
        dat.u16(1);
        dat.u32(if handle { 8 } else { 0 });
        dat.u32(u32_of(names.len())?);
        names.push(prop);
        dat.u32(kind);
        if handle {
            dat.u32(1);
            dat.u16(1);
            dat.0.push(0);
        } else {
            dat.u16(0);
        }
    }
    let dat_names = dat.align16(0x73)?;
    dat.u32(u32_of(names.len())?);
    names.iter().for_each(|n| dat.cstr(n));

    let mut idx = Bytes::default();
    idx.u32(u32_of(SCHEMAS.len())?);
    idx.u32(0);
    for (i, &at) in schema_at.iter().enumerate() {
        idx.u32(i as u32);
        idx.u32(SEG_SCHEMA_DATA);
        idx.u32(at);
    }
    idx.u64(0x000A_F10C);
    idx.u32(u32_of(ATTRIBUTES.len())?);
    idx.u32(0);
    for (i, &a) in ATTRIBUTES.iter().enumerate() {
        idx.u32(SEG_SCHEMA_DATA);
        idx.u32(u32_of(i * 8)?);
        idx.u32(a);
    }
    let idx_names = idx.align16(0x73)?;
    idx.u32(u32_of(SCHEMAS.len())?);
    SCHEMAS.iter().for_each(|n| idx.cstr(n));

    let mut i = Segment::new(b"schidx", idx.0);
    i.system_alignment = idx_names;
    let mut d = Segment::new(b"schdat", dat.0);
    d.system_alignment = dat_names;
    Ok((i, d))
}

/// The search segment (§24.2.2.7): per schema that has records, its data
/// index entries in order and its (handle, entry) pairs by handle.
fn search_segment(placed: &[Placed]) -> Segment {
    let mut b = Bytes::default();
    let used: Vec<u32> = [SCHEMA_THUMBNAIL, SCHEMA_ASM]
        .into_iter()
        .filter(|&s| placed.iter().any(|p| p.schema == s))
        .collect();
    b.u32(used.len() as u32);
    for schema in used {
        let mut entries: Vec<(u64, u64)> = placed
            .iter()
            .enumerate()
            .filter(|(_, p)| p.schema == schema)
            .map(|(i, p)| (p.handle, i as u64))
            .collect();
        b.u32(schema);
        b.u64(entries.len() as u64);
        entries.iter().for_each(|e| b.u64(e.1));
        entries.sort_unstable();
        b.u32(1);
        b.u32(0);
        b.u32(entries.len() as u32);
        for (handle, i) in entries {
            b.u64(handle);
            b.u64(1);
            b.u64(i);
        }
    }
    Segment::new(b"search", b.0)
}

/// The section for `records` (object handle, bytes). A handle given twice
/// keeps its last bytes.
pub fn write<B: AsRef<[u8]>>(records: &[(u64, B)]) -> Result<Vec<u8>> {
    let mut seen = std::collections::HashMap::with_capacity(records.len());
    for (i, (h, _)) in records.iter().enumerate() {
        seen.insert(*h, i);
    }
    let unique: Vec<(u64, &[u8])> = records
        .iter()
        .enumerate()
        .filter(|(i, (h, _))| seen.get(h) == Some(i))
        .map(|(_, (h, d))| (*h, d.as_ref()))
        .collect();

    let layout = Layout::build(&unique)?;
    let mut di = Bytes::default();
    di.u32(u32_of(layout.placed.len())?);
    di.u32(0);
    for p in &layout.placed {
        di.u32(p.segment);
        di.u32(p.local);
        di.u32(p.schema);
    }
    let (schema_index, schema_data) = schema_segments()?;
    let search = search_segment(&layout.placed);

    // Segments by index; index 0 is unused, 1 is the segment index itself.
    let mut segs: Vec<Option<Segment>> = vec![
        None,
        None,
        Some(Segment::new(b"datidx", di.0)),
        layout.first_data,
        Some(schema_index),
        Some(schema_data),
    ];
    segs.extend(layout.extra.into_iter().map(Some));
    segs.push(Some(search));
    let count = segs.len();
    let index_segment_size = Segment::new(b"segidx", vec![0; count * 12]).size();

    // Offsets in index order, the segment index first after the file header.
    let mut offsets = vec![(0u64, 0u32); count];
    let mut at = (FILE_HEADER_LEN + index_segment_size) as u64;
    offsets[1] = (FILE_HEADER_LEN as u64, u32_of(index_segment_size)?);
    for (i, s) in segs.iter().enumerate().skip(2) {
        let s = s
            .as_ref()
            .ok_or_else(|| Error::invalid("data storage writer", "missing segment"))?;
        let size = s.size();
        offsets[i] = (at, u32_of(size)?);
        at += size as u64;
    }
    let mut idx = Bytes::default();
    for &(o, s) in &offsets {
        idx.u64(o);
        idx.u32(s);
    }
    segs[1] = Some(Segment::new(b"segidx", idx.0));

    let total = u32_of(at as usize)?;
    let mut out = Vec::with_capacity(total as usize);
    let mut h = Bytes::default();
    for v in [
        SIGNATURE,
        FILE_HEADER_LEN as u32,
        8,
        2,
        0,
        REVISION as u32,
        FILE_HEADER_LEN as u32,
        0,
        u32_of(count)?,
        SEG_SCHEMA_INDEX,
        SEG_DATA_INDEX,
        u32_of(count - 1)?,
        0,
        total,
    ] {
        h.u32(v);
    }
    h.0.resize(FILE_HEADER_LEN, 0);
    out.extend_from_slice(&h.0);
    for (i, s) in segs.iter().enumerate().skip(1) {
        if let Some(s) = s {
            s.write(i as u32, &mut out)?;
        }
    }
    debug_assert_eq!(out.len(), total as usize);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::super::DataStorage;
    use super::*;

    /// A sample from `tests/fetch-corpus.sh`; `None` (the test is skipped)
    /// where it was not fetched, as in a packaged crate.
    fn corpus(name: &str) -> Option<crate::Drawing> {
        let p = format!(
            "{}/../../corpus/libredwg/{name}",
            env!("CARGO_MANIFEST_DIR")
        );
        if !std::path::Path::new(&p).exists() {
            eprintln!("skipped: {p} not fetched");
            return None;
        }
        Some(crate::Drawing::open(p).expect("corpus drawing"))
    }

    fn segment<'a>(section: &'a [u8], ds: &DataStorage, i: usize) -> &'a [u8] {
        let (o, size) = ds.segments[i];
        &section[o as usize..o as usize + size as usize]
    }

    fn names(section: &[u8], ds: &DataStorage) -> Vec<String> {
        ds.segments
            .iter()
            .map(|&(o, size)| match size {
                0 => "-".into(),
                _ => String::from_utf8_lossy(&section[o as usize + 2..o as usize + 8]).into(),
            })
            .collect()
    }

    /// The schema segments are AutoCAD's, byte for byte (AutoCAD 2018's
    /// R2013 sample, which has both schemas).
    #[test]
    fn schema_segments_are_autocads() {
        let Some(d) = corpus("example_2013.dwg") else {
            return;
        };
        let section = d.section("AcDb:AcDsPrototype_1b").unwrap();
        let ds = DataStorage::read(section).unwrap();
        let (idx, dat) = schema_segments().unwrap();
        for (seg, i) in [(idx, 4), (dat, 5)] {
            let mut ours = Vec::new();
            seg.write(i as u32, &mut ours).unwrap();
            assert_eq!(ours, segment(section, &ds, i), "segment {i}");
        }
    }

    fn sab(n: usize, seed: u8) -> Vec<u8> {
        let mut v = b"ACIS BinaryFile".to_vec();
        v.extend((0..n).map(|i| (i as u8).wrapping_mul(31).wrapping_add(seed)));
        v
    }

    /// Small and large records, a thumbnail, several data segments and a
    /// blob of three pages read back as written, and land where AutoCAD puts
    /// them.
    #[test]
    fn records_read_back() {
        let png = b"\x89PNG\r\n\x1a\n-thumbnail-".to_vec();
        let mut records = vec![(0x22, png), (0x176, sab(1_700, 1))];
        // 12 records of 200 kB: the first data segment fills past 2 MB.
        records.extend((0..12).map(|i| (0x400 + i, sab(200_000, i as u8))));
        records.push((0x300, sab(INLINE_MAX + 1, 7))); // the smallest blob
        records.push((0x301, sab(2 * PAGE_MAX + 5, 9))); // three pages
        records.push((0x177, sab(10, 3)));
        let bytes = DataStorage::write(&records).unwrap();
        let ds = DataStorage::read(&bytes).unwrap();
        let mut want = records.clone();
        let mut got = ds.records.clone();
        want.sort();
        got.sort();
        assert_eq!(got, want);

        assert_eq!(ds.header.file_size as usize, bytes.len());
        assert_eq!(
            (ds.header.schema_index_segment, ds.header.data_index_segment),
            (4, 2)
        );
        let n = names(&bytes, &ds);
        assert_eq!(
            &n[..6],
            ["-", "segidx", "datidx", "_data_", "schidx", "schdat"]
        );
        assert_eq!(n.last().unwrap(), "search");
        assert_eq!(ds.header.search_segment as usize, n.len() - 1);
        assert_eq!(n.iter().filter(|x| *x == "blob01").count(), 4);
        assert_eq!(n.iter().filter(|x| *x == "_data_").count(), 2);
        // Every segment is a multiple of 0x80 bytes, back to back.
        let mut at = 0x80;
        for &(o, size) in ds.segments.iter().skip(1) {
            assert_eq!((o, size % 0x80), (at, 0));
            at += size as u64;
        }
    }

    /// The search segment lists each schema's data index entries and its
    /// handles in ascending order, as in AutoCAD's file.
    #[test]
    fn search_segment_matches_autocads() {
        let Some(d) = corpus("example_2013.dwg") else {
            return;
        };
        let section = d.section("AcDb:AcDsPrototype_1b").unwrap();
        let ds = DataStorage::read(section).unwrap();
        // AutoCAD's data index starts with an unused entry; ours does not,
        // so compare with the entries renumbered.
        let bytes = DataStorage::write(&ds.records).unwrap();
        let ours = DataStorage::read(&bytes).unwrap();
        assert_eq!(ours.records, ds.records);
        let search = |s: &[u8], d: &DataStorage| {
            let seg = segment(s, d, d.header.search_segment as usize).to_vec();
            seg[SEGMENT_HEADER_LEN..].to_vec()
        };
        let theirs = search(section, &ds);
        let mine = search(&bytes, &ours);
        // Entry numbers are off by one (AutoCAD's stub entry 0).
        let mut renumbered = mine.clone();
        let u64_at = |b: &[u8], at: usize| u64::from_le_bytes(b[at..at + 8].try_into().unwrap());
        let mut at = 4;
        for _ in 0..2 {
            at += 4;
            let n = u64_at(&mine, at) as usize;
            at += 8;
            for k in 0..n {
                let v = u64_at(&mine, at + 8 * k) + 1;
                renumbered[at + 8 * k..at + 8 * k + 8].copy_from_slice(&v.to_le_bytes());
            }
            at += 8 * n + 12;
            for _ in 0..n {
                let v = u64_at(&mine, at + 16) + 1;
                renumbered[at + 16..at + 24].copy_from_slice(&v.to_le_bytes());
                at += 24;
            }
        }
        let used = at;
        assert_eq!(&renumbered[..used], &theirs[..used]);
    }

    #[test]
    fn empty_section_reads_back() {
        let bytes = DataStorage::write::<Vec<u8>>(&[]).unwrap();
        let ds = DataStorage::read(&bytes).unwrap();
        assert!(ds.records.is_empty());
    }

    #[test]
    fn a_repeated_handle_keeps_its_last_bytes() {
        let bytes = DataStorage::write(&[(5, sab(4, 0)), (6, sab(4, 1)), (5, sab(8, 2))]).unwrap();
        let ds = DataStorage::read(&bytes).unwrap();
        assert_eq!(ds.records, vec![(6, sab(4, 1)), (5, sab(8, 2))]);
    }
}
