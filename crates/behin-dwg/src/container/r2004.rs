//! R2004-family container (§4), used by R2004, R2010, R2013 and R2018.
//!
//! Layout: a 0x100-byte file header (the part at 0x80 is XOR-encrypted), then
//! pages, each starting on a 0x20 boundary. Two system pages, the page map and the
//! section map, say where every data page is and which section it belongs to.
//! Data pages have a masked 32-byte header and usually LZ77-compressed data.

use std::collections::HashMap;

use rayon::prelude::*;

use super::{FileInfo, Sections};
use crate::checksum::{crc32, page_checksum};
use crate::compress::lz_r18;
use crate::error::{Error, Result};
use crate::version::Version;

/// File ID text at the start of the decrypted file header data (`"AcFssFcAJMB"` and a NUL).
pub const FILE_ID: &[u8; 12] = b"AcFssFcAJMB\0";
/// System page type of the page map.
pub const PAGE_MAP_TYPE: u32 = 0x4163_0E3B;
/// System page type of the section map.
pub const SECTION_MAP_TYPE: u32 = 0x4163_003B;
/// Page type of a data page.
pub const DATA_PAGE_TYPE: u32 = 0x4163_043B;
const DATA_PAGE_MASK: u32 = 0x4164_536B;
/// The sections without which there is no drawing.
const REQUIRED_SECTIONS: [&str; 4] = [
    "AcDb:Header",
    "AcDb:Classes",
    "AcDb:Handles",
    "AcDb:AcDbObjects",
];

/// The pseudo-random sequence used to encrypt the file header and to fill gaps
/// between pages (§4.1).
pub fn magic_sequence(len: usize) -> Vec<u8> {
    let mut seed: u32 = 1;
    (0..len)
        .map(|_| {
            seed = seed.wrapping_mul(0x343FD).wrapping_add(0x269EC3);
            (seed >> 16) as u8
        })
        .collect()
}

fn u32_at(b: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(b[at..at + 4].try_into().expect("4 bytes"))
}

fn u64_at(b: &[u8], at: usize) -> u64 {
    u64::from_le_bytes(b[at..at + 8].try_into().expect("8 bytes"))
}

fn get<'a>(file: &'a [u8], at: u64, len: usize, what: &'static str) -> Result<&'a [u8]> {
    usize::try_from(at)
        .ok()
        .and_then(|at| file.get(at..at.checked_add(len)?))
        .ok_or_else(|| Error::invalid(what, format!("{len} bytes at {at:#x} outside file")))
}

/// The decrypted file header data (§4.1), in file order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HeaderData {
    /// The 0x6C decrypted bytes from file offset 0x80.
    pub raw: [u8; 0x6C],
}

impl HeaderData {
    /// Page id of the last section page (u32 at 0x28).
    pub fn last_section_page_id(&self) -> u32 {
        u32_at(&self.raw, 0x28)
    }
    /// Address of the second file header (u64 at 0x34).
    pub fn second_header_address(&self) -> u64 {
        u64_at(&self.raw, 0x34)
    }
    /// Page id of the section page map (u32 at 0x50).
    pub fn section_page_map_id(&self) -> u32 {
        u32_at(&self.raw, 0x50)
    }
    /// File address of the page map (the stored value plus 0x100).
    pub fn section_page_map_address(&self) -> u64 {
        u64_at(&self.raw, 0x54) + 0x100
    }
    /// Page id of the section map (u32 at 0x5C).
    pub fn section_map_id(&self) -> u32 {
        u32_at(&self.raw, 0x5C)
    }
}

/// The 0x100-byte file header: the plain first 0x80 bytes and the decrypted data after them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileHeader {
    /// Maintenance versions, application version and codepage from the plain part.
    pub info: FileInfo,
    /// The plain first 0x80 bytes.
    pub plain: [u8; 0x80],
    /// The decrypted header data.
    pub data: HeaderData,
}

impl FileHeader {
    /// Security flags (u32 at 0x18 of the plain part); bits 0 and 1 mean the file is encrypted.
    pub fn security_flags(&self) -> u32 {
        u32_at(&self.plain, 0x18)
    }
}

/// Reads, decrypts and CRC-checks the file header at the start of `file`.
pub fn read_file_header(file: &[u8]) -> Result<FileHeader> {
    let head = get(file, 0, 0x100, "file header")?;
    let plain: [u8; 0x80] = head[..0x80].try_into().expect("0x80 bytes");
    let mut raw = [0u8; 0x6C];
    for ((r, &b), m) in raw
        .iter_mut()
        .zip(&head[0x80..0xEC])
        .zip(magic_sequence(0x6C))
    {
        *r = b ^ m;
    }
    if &raw[..12] != FILE_ID {
        return Err(Error::invalid(
            "file header",
            "bad file ID after decryption",
        ));
    }
    let stored = u32_at(&raw, 0x68);
    let mut zeroed = raw;
    zeroed[0x68..].fill(0);
    let computed = crc32(0, &zeroed);
    if stored != computed {
        return Err(Error::Checksum {
            what: "file header",
            expected: stored as u64,
            computed: computed as u64,
        });
    }
    let info = FileInfo {
        maint_version: plain[0x0B],
        zero_one_or_three: plain[0x0C],
        app_version: plain[0x11],
        app_maint_version: plain[0x12],
        codepage: u16::from_le_bytes([plain[0x13], plain[0x14]]),
    };
    Ok(FileHeader {
        info,
        plain,
        data: HeaderData { raw },
    })
}

/// Read a system page (§4.3) and return its decompressed data.
fn read_system_page(file: &[u8], address: u64, page_type: u32) -> Result<Vec<u8>> {
    let h = get(file, address, 0x14, "system page")?;
    let ty = u32_at(h, 0);
    if ty != page_type {
        return Err(Error::invalid(
            "system page",
            format!("type {ty:#x}, expected {page_type:#x}"),
        ));
    }
    let decompressed = u32_at(h, 4) as usize;
    let compressed = u32_at(h, 8) as usize;
    let compression = u32_at(h, 12);
    let stored = u32_at(h, 16);
    let data = get(file, address + 0x14, compressed, "system page data")?;
    let mut hdr = h.to_vec();
    hdr[16..20].fill(0);
    let computed = page_checksum(page_checksum(0, &hdr), data);
    if stored != computed {
        return Err(Error::Checksum {
            what: "system page",
            expected: stored as u64,
            computed: computed as u64,
        });
    }
    match compression {
        2 => lz_r18::decompress(data, decompressed),
        _ => Ok(data.to_vec()),
    }
}

/// One entry of the page map (§4.4).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PageEntry {
    /// Page number; negative for a gap.
    pub number: i32,
    /// Page size in bytes.
    pub size: u32,
    /// File address of the page (the first page sits at 0x100).
    pub address: u64,
    /// For gaps: parent, left, right, 0.
    pub gap: Option<[i32; 4]>,
}

fn parse_page_map(data: &[u8]) -> Result<Vec<PageEntry>> {
    let mut pages = Vec::new();
    let mut at = 0;
    let mut address = 0x100u64;
    while at + 8 <= data.len() {
        let number = u32_at(data, at) as i32;
        let size = u32_at(data, at + 4);
        at += 8;
        let gap = if number < 0 {
            let g = data
                .get(at..at + 16)
                .ok_or_else(|| Error::invalid("page map", "truncated gap entry"))?;
            at += 16;
            Some([0, 4, 8, 12].map(|o| u32_at(g, o) as i32))
        } else {
            None
        };
        pages.push(PageEntry {
            number,
            size,
            address,
            gap,
        });
        address += size as u64;
    }
    Ok(pages)
}

/// One page reference in a section description (§4.5).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PageRef {
    /// Page number.
    pub number: u32,
    /// Number of section data bytes on the page.
    pub data_size: u32,
    /// Offset of the page's data within the decompressed section.
    pub start_offset: u64,
}

/// A data section description (§4.5).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SectionDesc {
    /// Decompressed size of the section in bytes.
    pub size: u64,
    /// Number of pages of the section.
    pub page_count: u32,
    /// Largest decompressed page size of the section.
    pub max_page_size: u32,
    /// A field the spec does not explain.
    pub unknown: u32,
    /// 1 = not compressed, 2 = compressed.
    pub compressed: u32,
    /// Section id.
    pub id: u32,
    /// Encryption flag as stored.
    pub encrypted: u32,
    /// Section name, for example `AcDb:Header`.
    pub name: String,
    /// The section's pages.
    pub pages: Vec<PageRef>,
}

/// The section map (§4.5): a five-word prefix and a description of every data section.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SectionMap {
    /// The 0x14-byte prefix: count, 0x02, 0x7400, 0x00, unknown.
    pub prefix: [u32; 5],
    /// Descriptions of the data sections, in file order.
    pub sections: Vec<SectionDesc>,
}

fn parse_section_map(data: &[u8]) -> Result<SectionMap> {
    let trunc = || Error::invalid("section map", "truncated");
    let prefix_bytes = data.get(..0x14).ok_or_else(trunc)?;
    let prefix = [0, 4, 8, 12, 16].map(|o| u32_at(prefix_bytes, o));
    let mut at = 0x14;
    let mut sections = Vec::new();
    for _ in 0..prefix[0] {
        let d = data.get(at..at + 0x60).ok_or_else(trunc)?;
        let name_bytes = &d[0x20..0x60];
        let name_len = name_bytes.iter().position(|&b| b == 0).unwrap_or(64);
        let mut desc = SectionDesc {
            size: u64_at(d, 0),
            page_count: u32_at(d, 8),
            max_page_size: u32_at(d, 0x0C),
            unknown: u32_at(d, 0x10),
            compressed: u32_at(d, 0x14),
            id: u32_at(d, 0x18),
            encrypted: u32_at(d, 0x1C),
            name: String::from_utf8_lossy(&name_bytes[..name_len]).into_owned(),
            pages: Vec::new(),
        };
        at += 0x60;
        for _ in 0..desc.page_count {
            let p = data.get(at..at + 16).ok_or_else(trunc)?;
            desc.pages.push(PageRef {
                number: u32_at(p, 0),
                data_size: u32_at(p, 4),
                start_offset: u64_at(p, 8),
            });
            at += 16;
        }
        sections.push(desc);
    }
    Ok(SectionMap { prefix, sections })
}

/// The decoded 32-byte header of a data page (§4.6).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct DataPageHeader {
    page_type: u32,
    section: u32,
    data_size: u32,
    page_size: u32,
    start_offset: u64,
    header_checksum: u32,
    data_checksum: u32,
}

/// The descriptors at the start of a section map that can be trusted: parsing
/// stops at the first one that is cut off or has a name that is not one of a
/// section's. Some AutoCAD files with very long page lists have a section map
/// whose tail does not decode (the page lists after the first few thousand
/// entries are fine, the descriptors that follow them are not).
fn parse_section_map_lenient(data: &[u8]) -> Vec<SectionDesc> {
    let mut sections = Vec::new();
    let Some(prefix) = data.get(..0x14) else {
        return sections;
    };
    let count = u32_at(prefix, 0);
    let mut at = 0x14;
    for _ in 0..count {
        let Some(d) = data.get(at..at + 0x60) else {
            break;
        };
        let name_bytes = &d[0x20..0x60];
        let name_len = name_bytes.iter().position(|&b| b == 0).unwrap_or(64);
        let name = &name_bytes[..name_len];
        let named = name.is_empty() || name.starts_with(b"AcDb:");
        let printable = name.iter().all(|b| (0x20..0x7F).contains(b));
        let page_count = u32_at(d, 8) as usize;
        if !named || !printable || at + 0x60 + page_count.saturating_mul(16) > data.len() {
            break;
        }
        let mut desc = SectionDesc {
            size: u64_at(d, 0),
            page_count: page_count as u32,
            max_page_size: u32_at(d, 0x0C),
            unknown: u32_at(d, 0x10),
            compressed: u32_at(d, 0x14),
            id: u32_at(d, 0x18),
            encrypted: u32_at(d, 0x1C),
            name: String::from_utf8_lossy(name).into_owned(),
            pages: Vec::new(),
        };
        at += 0x60;
        for _ in 0..page_count {
            let p = &data[at..at + 16];
            desc.pages.push(PageRef {
                number: u32_at(p, 0),
                data_size: u32_at(p, 4),
                start_offset: u64_at(p, 8),
            });
            at += 16;
        }
        sections.push(desc);
    }
    sections
}

/// Whether a parsed section map describes the sections a drawing needs, with
/// pages that exist.
fn section_map_is_sane(map: &SectionMap, pages: &[PageEntry]) -> bool {
    let known = |n: &str| map.sections.iter().any(|d| d.name == n && d.size > 0);
    REQUIRED_SECTIONS.iter().all(|n| known(n))
        && map.sections.iter().all(|d| {
            (d.name.is_empty() || d.name.starts_with("AcDb:"))
                && d.pages
                    .iter()
                    .all(|p| pages.iter().any(|e| e.number == p.number as i32))
        })
}

/// The standard section name of a section number, as AutoCAD numbers them.
fn standard_section_name(id: u32) -> Option<&'static str> {
    Some(match id {
        1 => "AcDb:Header",
        2 => "AcDb:AuxHeader",
        3 => "AcDb:Classes",
        4 => "AcDb:Handles",
        5 => "AcDb:Template",
        6 => "AcDb:ObjFreeSpace",
        7 => "AcDb:AcDbObjects",
        8 => "AcDb:RevHistory",
        9 => "AcDb:SummaryInfo",
        10 => "AcDb:Preview",
        11 => "AcDb:AppInfo",
        12 => "AcDb:AppInfoHistory",
        _ => return None,
    })
}

/// Build a section map from the data pages themselves: every data page says
/// which section it belongs to and where in it it starts. `trusted` are the
/// descriptors that did decode; they supply names and flags.
fn rebuild_section_map(file: &[u8], pages: &[PageEntry], trusted: &[SectionDesc]) -> SectionMap {
    use std::collections::BTreeMap;
    let mut by_section: BTreeMap<u32, Vec<(PageRef, DataPageHeader)>> = BTreeMap::new();
    for e in pages {
        if e.number <= 0 || e.gap.is_some() {
            continue;
        }
        let Ok(h) = read_data_page_header(file, e.address) else {
            continue;
        };
        if h.page_type != DATA_PAGE_TYPE || h.section == 0 {
            continue;
        }
        by_section.entry(h.section).or_default().push((
            PageRef {
                number: e.number as u32,
                data_size: h.data_size,
                start_offset: h.start_offset,
            },
            h,
        ));
    }
    let mut sections = Vec::new();
    for (id, mut list) in by_section {
        list.sort_by_key(|(p, _)| p.start_offset);
        let known = trusted.iter().find(|d| d.id == id);
        let name = match known {
            Some(d) if !d.name.is_empty() => d.name.clone(),
            _ => match standard_section_name(id) {
                Some(n) => n.to_owned(),
                None => continue,
            },
        };
        let compressed = known.map_or(if (9..=12).contains(&id) { 1 } else { 2 }, |d| d.compressed);
        let max_page_size = known.map_or(0x7400, |d| d.max_page_size);
        // The size: where the last page starts plus what it holds.
        let size = match list.last() {
            Some((p, h)) => {
                let tail = pages
                    .iter()
                    .find(|e| e.number == p.number as i32)
                    .and_then(|e| get(file, e.address + 32, h.data_size as usize, "data page").ok())
                    .map(|data| {
                        if compressed == 2 {
                            lz_r18::decompress(data, max_page_size as usize)
                                .map_or(max_page_size as usize, |v| v.len())
                        } else {
                            data.len()
                        }
                    })
                    .unwrap_or(max_page_size as usize);
                p.start_offset + tail as u64
            }
            None => 0,
        };
        sections.push(SectionDesc {
            size,
            page_count: list.len() as u32,
            max_page_size,
            unknown: 1,
            compressed,
            id,
            encrypted: 0,
            name,
            pages: list.into_iter().map(|(p, _)| p).collect(),
        });
    }
    // Names in the order AutoCAD writes them: descending section number.
    sections.sort_by_key(|d| std::cmp::Reverse(d.id));
    SectionMap {
        prefix: [sections.len() as u32, 2, 0x7400, 0, sections.len() as u32],
        sections,
    }
}

fn read_data_page_header(file: &[u8], address: u64) -> Result<DataPageHeader> {
    let raw = get(file, address, 32, "data page header")?;
    let mask = DATA_PAGE_MASK ^ address as u32;
    let mut h = [0u8; 32];
    for (i, w) in raw.chunks_exact(4).enumerate() {
        let v = u32::from_le_bytes(w.try_into().expect("4 bytes")) ^ mask;
        h[i * 4..i * 4 + 4].copy_from_slice(&v.to_le_bytes());
    }
    Ok(DataPageHeader {
        page_type: u32_at(&h, 0),
        section: u32_at(&h, 4),
        data_size: u32_at(&h, 8),
        page_size: u32_at(&h, 12),
        start_offset: u64_at(&h, 16),
        header_checksum: u32_at(&h, 24),
        data_checksum: u32_at(&h, 28),
    })
}

/// One page of a data section: checked against its header and checksum, and
/// decompressed.
fn read_section_page(
    file: &[u8],
    pages: &[PageEntry],
    desc: &SectionDesc,
    pr: &PageRef,
    page_size: u64,
) -> Result<Vec<u8>> {
    const WHAT: &str = "data section";
    let entry = pages
        .iter()
        .find(|p| p.number == pr.number as i32)
        .ok_or_else(|| {
            Error::invalid(
                WHAT,
                format!("{}: page {} not in page map", desc.name, pr.number),
            )
        })?;
    let hdr = read_data_page_header(file, entry.address)?;
    if hdr.page_type != DATA_PAGE_TYPE {
        return Err(Error::invalid(
            WHAT,
            format!("{}: bad data page type {:#x}", desc.name, hdr.page_type),
        ));
    }
    let data = get(
        file,
        entry.address + 32,
        hdr.data_size as usize,
        "data page",
    )?;
    let computed = page_checksum(0, data);
    if computed != hdr.data_checksum {
        return Err(Error::Checksum {
            what: "data page",
            expected: hdr.data_checksum as u64,
            computed: computed as u64,
        });
    }
    if desc.compressed == 2 {
        lz_r18::decompress(data, page_size as usize)
    } else {
        Ok(data.to_vec())
    }
}

/// Assemble a data section from its pages (§4.5–4.6).
fn read_section(file: &[u8], pages: &[PageEntry], desc: &SectionDesc) -> Result<Vec<u8>> {
    read_section_batched(file, pages, desc, rayon::current_num_threads().max(1) * 4)
}

/// [`read_section`], decoding `batch` pages at a time in parallel.
fn read_section_batched(
    file: &[u8],
    pages: &[PageEntry],
    desc: &SectionDesc,
    batch: usize,
) -> Result<Vec<u8>> {
    if desc.encrypted == 1 {
        return Err(Error::Encrypted);
    }
    const WHAT: &str = "data section";
    let page_size = desc.max_page_size as u64;
    let size = desc.size;
    // Sizes come from the file: bound them by what this file could plausibly
    // decompress to before allocating.
    if size > (file.len() as u64).saturating_mul(64) + (16 << 20) || page_size == 0 {
        return Err(Error::invalid(
            WHAT,
            format!("{}: implausible size {size}", desc.name),
        ));
    }
    let mut out = Vec::with_capacity(size as usize);
    // The pages are independent: decoded in parallel a batch at a time (the
    // extra memory is one batch of pages, not the section), then laid out in
    // order with the same checks, so the first bad page is the error reported.
    for prs in desc.pages.chunks(batch.max(1)) {
        let decoded: Vec<Result<Vec<u8>>> = prs
            .par_iter()
            .map(|pr| read_section_page(file, pages, desc, pr, page_size))
            .collect();
        for (pr, page) in prs.iter().zip(decoded) {
            if pr.start_offset >= size {
                return Err(Error::invalid(
                    WHAT,
                    format!("{}: page starts past section end", desc.name),
                ));
            }
            // Omitted all-zero pages precede a page whose start offset is ahead of us.
            while (out.len() as u64) < pr.start_offset {
                out.resize(out.len() + page_size as usize, 0);
            }
            if out.len() as u64 != pr.start_offset {
                return Err(Error::invalid(
                    WHAT,
                    format!("{}: page start offset mismatch", desc.name),
                ));
            }
            let page = page?;
            let logical = page_size.min(size.saturating_sub(pr.start_offset)) as usize;
            out.extend_from_slice(&page[..logical.min(page.len())]);
            out.resize(pr.start_offset as usize + logical, 0);
        }
    }
    out.resize(size as usize, 0);
    Ok(out)
}

/// Everything read from an R2004-family container.
#[derive(Debug, Clone)]
pub struct Container {
    /// The decoded file header.
    pub header: FileHeader,
    /// Page map entries in file order.
    pub pages: Vec<PageEntry>,
    /// The section map.
    pub map: SectionMap,
    /// Decoded sections, by name, in section-map order.
    pub sections: Vec<(String, Vec<u8>)>,
}

/// Reads the file header, the page map and the section map and decodes every data section.
pub fn read_container(file: &[u8]) -> Result<Container> {
    let header = read_file_header(file)?;
    if header.security_flags() & 0x3 != 0 {
        return Err(Error::Encrypted);
    }
    let page_map = read_system_page(file, header.data.section_page_map_address(), PAGE_MAP_TYPE)?;
    let pages = parse_page_map(&page_map)?;
    let map_id = header.data.section_map_id() as i32;
    let map_page = pages
        .iter()
        .find(|p| p.number == map_id)
        .ok_or_else(|| Error::invalid("section map", "not in page map"))?;
    let map_data = read_system_page(file, map_page.address, SECTION_MAP_TYPE)?;
    let map = match parse_section_map(&map_data) {
        Ok(m) if section_map_is_sane(&m, &pages) => m,
        // A section map whose tail does not decode (seen in AutoCAD files
        // with thousands of data pages): the data pages know their sections.
        _ => {
            let trusted = parse_section_map_lenient(&map_data);
            let rebuilt = rebuild_section_map(file, &pages, &trusted);
            if !section_map_is_sane(&rebuilt, &pages) {
                return Err(Error::invalid("section map", "damaged and not recoverable"));
            }
            rebuilt
        }
    };
    let mut sections = Vec::new();
    for desc in &map.sections {
        match read_section(file, &pages, desc) {
            Ok(data) => sections.push((desc.name.clone(), data)),
            // Sections a drawing does not need (the ACIS/ACDS data, the
            // preview...) may be unreadable without losing the drawing.
            Err(_) if !REQUIRED_SECTIONS.contains(&desc.name.as_str()) => {}
            Err(e) => return Err(e),
        }
    }
    Ok(Container {
        header,
        pages,
        map,
        sections,
    })
}

/// Splits an R2004-family `file` of the given `version` into its logical sections.
pub fn read(file: &[u8], version: Version) -> Result<Sections> {
    let c = read_container(file)?;
    let take = |name: &str| -> Result<Vec<u8>> {
        c.sections
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, d)| d.clone())
            .ok_or_else(|| Error::invalid("container", format!("missing section {name}")))
    };
    Ok(Sections {
        version,
        info: c.header.info.clone(),
        header: take("AcDb:Header")?,
        classes: take("AcDb:Classes")?,
        handles: take("AcDb:Handles")?,
        objects: take("AcDb:AcDbObjects")?,
        layout: super::Layout::R2004(Box::new(c)),
    })
}

// ---- writing ---------------------------------------------------------------------

/// Encode one data page (§4.6): masked 32-byte header, data, magic-sequence padding
/// to a 0x20 boundary.
fn data_page(address: u64, section_id: u32, start_offset: u64, data: &[u8]) -> Vec<u8> {
    let page_size = (32 + data.len()).div_ceil(0x20) * 0x20;
    let data_checksum = page_checksum(0, data);
    let mut h = [0u8; 32];
    let put = |h: &mut [u8; 32], at: usize, v: u32| h[at..at + 4].copy_from_slice(&v.to_le_bytes());
    put(&mut h, 0, DATA_PAGE_TYPE);
    put(&mut h, 4, section_id);
    put(&mut h, 8, data.len() as u32);
    put(&mut h, 12, page_size as u32);
    h[16..24].copy_from_slice(&start_offset.to_le_bytes());
    put(&mut h, 28, data_checksum);
    let header_checksum = page_checksum(data_checksum, &h);
    put(&mut h, 24, header_checksum);
    let mask = DATA_PAGE_MASK ^ address as u32;
    let mut out = Vec::with_capacity(page_size);
    for w in h.chunks_exact(4) {
        let v = u32::from_le_bytes(w.try_into().expect("4 bytes")) ^ mask;
        out.extend_from_slice(&v.to_le_bytes());
    }
    out.extend_from_slice(data);
    let pad = page_size - out.len();
    out.extend_from_slice(&magic_sequence(pad));
    out
}

/// Encode a system page (§4.3).
fn system_page(page_type: u32, data: &[u8]) -> Result<Vec<u8>> {
    let compressed = lz_r18::compress(data)?;
    let mut h = Vec::with_capacity(0x14);
    for v in [page_type, data.len() as u32, compressed.len() as u32, 2, 0] {
        h.extend_from_slice(&v.to_le_bytes());
    }
    let checksum = page_checksum(page_checksum(0, &h), &compressed);
    h[16..20].copy_from_slice(&checksum.to_le_bytes());
    h.extend_from_slice(&compressed);
    let padded = h.len().div_ceil(0x20) * 0x20;
    let pad = padded - h.len();
    h.extend_from_slice(&magic_sequence(pad));
    Ok(h)
}

fn section_map_bytes(map: &SectionMap) -> Vec<u8> {
    let mut out = Vec::new();
    let mut prefix = map.prefix;
    prefix[0] = map.sections.len() as u32;
    prefix[4] = map.sections.len() as u32;
    for v in prefix {
        out.extend_from_slice(&v.to_le_bytes());
    }
    for d in &map.sections {
        out.extend_from_slice(&d.size.to_le_bytes());
        for v in [
            d.pages.len() as u32,
            d.max_page_size,
            d.unknown,
            d.compressed,
            d.id,
            d.encrypted,
        ] {
            out.extend_from_slice(&v.to_le_bytes());
        }
        let mut name = [0u8; 64];
        let n = d.name.len().min(63);
        name[..n].copy_from_slice(&d.name.as_bytes()[..n]);
        out.extend_from_slice(&name);
        for p in &d.pages {
            out.extend_from_slice(&p.number.to_le_bytes());
            out.extend_from_slice(&p.data_size.to_le_bytes());
            out.extend_from_slice(&p.start_offset.to_le_bytes());
        }
    }
    out
}

/// Write an R2004-family file. `replace` gives new contents for named sections
/// (header, classes, handles, objects); all other sections are copied.
///
/// The preview holds absolute addresses, so when its page
/// moves it is relocated and the file written again. Relocating changes only
/// the preview's own pages, not those before it, so the second pass puts it at
/// the same address.
pub fn write(c: &Container, version: Version, replace: &[(&str, Vec<u8>)]) -> Result<Vec<u8>> {
    let out = write_pass(c, version, replace)?;
    let preview = replace
        .iter()
        .find(|(n, _)| *n == "AcDb:Preview")
        .map(|(_, d)| &d[..])
        .or_else(|| {
            c.sections
                .iter()
                .find(|(n, _)| n == "AcDb:Preview")
                .map(|(_, d)| &d[..])
        });
    let Some(old) = preview.and_then(crate::sections::preview::base_of) else {
        return Ok(out);
    };
    let new = u32::from_le_bytes([out[0x0D], out[0x0E], out[0x0F], out[0x10]]);
    if new == old {
        return Ok(out);
    }
    let mut data = preview.unwrap_or_default().to_vec();
    crate::sections::preview::relocate(&mut data, new as i64 - old as i64);
    let mut replace: Vec<(&str, Vec<u8>)> = replace
        .iter()
        .filter(|(n, _)| *n != "AcDb:Preview")
        .cloned()
        .collect();
    replace.push(("AcDb:Preview", data));
    let out = write_pass(c, version, &replace)?;
    debug_assert_eq!(&out[0x0D..0x11], &new.to_le_bytes());
    Ok(out)
}

/// (name, id, max page size, compressed) of sections a file may lack and a
/// write may add: R2013+ DataStorage, as AutoCAD describes it.
const OPTIONAL_SECTIONS: &[(&str, u32, u32, u32)] = &[("AcDb:AcDsPrototype_1b", 13, 0x7400, 2)];

/// Descriptors for the replaced sections the map does not list yet, placed
/// first after the unnamed one as AutoCAD orders them (by falling id).
fn add_new_sections(map: &mut SectionMap, replace: &[(&str, Vec<u8>)]) {
    for (name, _) in replace {
        if map.sections.iter().any(|d| d.name == *name) {
            continue;
        }
        let Some(&(_, id, max, compressed)) = OPTIONAL_SECTIONS.iter().find(|o| o.0 == *name)
        else {
            continue;
        };
        let at = map
            .sections
            .iter()
            .position(|d| !d.name.is_empty())
            .unwrap_or(map.sections.len());
        map.sections.insert(
            at,
            SectionDesc {
                size: 0,
                page_count: 0,
                max_page_size: max,
                unknown: 1,
                compressed,
                id,
                encrypted: 0,
                name: name.to_string(),
                pages: Vec::new(),
            },
        );
    }
}

fn write_pass(c: &Container, version: Version, replace: &[(&str, Vec<u8>)]) -> Result<Vec<u8>> {
    // Sections in their original stream order (by first page number); new or
    // empty sections keep their section-map position.
    let mut map = c.map.clone();
    add_new_sections(&mut map, replace);
    let first_page = |d: &SectionDesc| d.pages.first().map_or(u32::MAX, |p| p.number);
    let mut order: Vec<usize> = (0..map.sections.len()).collect();
    order.sort_by_key(|&i| first_page(&map.sections[i]));

    let mut file = vec![0u8; 0x100];
    let mut pages: Vec<(u32, u32)> = Vec::new(); // (number, size) in address order
    let mut first_page_addr: HashMap<String, u64> = HashMap::new();
    let mut next_page = 1u32;
    for &i in &order {
        let desc = &mut map.sections[i];
        if desc.name.is_empty() {
            continue;
        }
        let data: &[u8] = match replace.iter().find(|(n, _)| *n == desc.name) {
            Some((_, d)) => d,
            None => c
                .sections
                .iter()
                .find(|(n, _)| *n == desc.name)
                .map_or(&[][..], |(_, d)| d),
        };
        if desc.encrypted == 1 {
            return Err(Error::Encrypted);
        }
        desc.size = data.len() as u64;
        desc.pages.clear();
        let page_len = desc.max_page_size.max(1) as usize;
        // Pages compress independently of each other, so in parallel, a
        // batch at a time (only a batch is held compressed); they are then
        // laid out one after another, in order.
        let compressed = desc.compressed == 2;
        let batch = page_len * rayon::current_num_threads().max(1) * 4;
        let mut k = 0usize;
        for group in data.chunks(batch) {
            let stored: Vec<Vec<u8>> = group
                .par_chunks(page_len)
                .map(|chunk| {
                    let mut page = chunk.to_vec();
                    page.resize(page_len, 0); // pages are stored whole (§4.5)
                    if compressed {
                        lz_r18::compress(&page)
                    } else {
                        Ok(page)
                    }
                })
                .collect::<Vec<_>>()
                .into_iter()
                .collect::<Result<_>>()?;
            for stored in stored {
                let address = file.len() as u64;
                let bytes = data_page(address, desc.id, (k * page_len) as u64, &stored);
                first_page_addr.entry(desc.name.clone()).or_insert(address);
                desc.pages.push(PageRef {
                    number: next_page,
                    data_size: stored.len() as u32,
                    start_offset: (k * page_len) as u64,
                });
                pages.push((next_page, bytes.len() as u32));
                next_page += 1;
                k += 1;
                file.extend_from_slice(&bytes);
            }
        }
    }
    let data_pages = next_page - 1;
    let section_map_id = data_pages + 3;
    let page_map_id = data_pages + 4;

    let smap = system_page(SECTION_MAP_TYPE, &section_map_bytes(&map))?;
    pages.push((section_map_id, smap.len() as u32));
    file.extend_from_slice(&smap);

    // The page map lists every page, itself included. It is compressed, so its
    // size depends on its own entry: iterate to a fixed point.
    let page_map_addr = file.len() as u64;
    let mut entries = pages.clone();
    entries.push((page_map_id, 0));
    let encode_map = |entries: &[(u32, u32)]| {
        let mut out = Vec::new();
        for &(n, s) in entries {
            out.extend_from_slice(&n.to_le_bytes());
            out.extend_from_slice(&s.to_le_bytes());
        }
        out
    };
    let mut pmap = system_page(PAGE_MAP_TYPE, &encode_map(&entries))?;
    for _ in 0..16 {
        if entries.last().expect("page map entry").1 == pmap.len() as u32 {
            break;
        }
        entries.last_mut().expect("page map entry").1 = pmap.len() as u32;
        pmap = system_page(PAGE_MAP_TYPE, &encode_map(&entries))?;
    }
    if entries.last().expect("page map entry").1 != pmap.len() as u32 {
        return Err(Error::invalid(
            "R2004 writer",
            "page map size does not converge",
        ));
    }
    file.extend_from_slice(&pmap);

    // Header data (§4.1), encrypted at 0x80 and repeated at the end of the file.
    let mut raw = c.header.data.raw;
    let put32 =
        |raw: &mut [u8; 0x6C], at: usize, v: u32| raw[at..at + 4].copy_from_slice(&v.to_le_bytes());
    let put64 =
        |raw: &mut [u8; 0x6C], at: usize, v: u64| raw[at..at + 8].copy_from_slice(&v.to_le_bytes());
    let second_header_addr = file.len() as u64;
    put32(&mut raw, 0x28, page_map_id);
    put64(&mut raw, 0x2C, page_map_addr + pmap.len() as u64 - 0x100);
    put64(&mut raw, 0x34, second_header_addr);
    put32(&mut raw, 0x3C, 0);
    put32(&mut raw, 0x40, entries.len() as u32);
    put32(&mut raw, 0x50, page_map_id);
    put64(&mut raw, 0x54, page_map_addr - 0x100);
    put32(&mut raw, 0x5C, section_map_id);
    put32(&mut raw, 0x60, page_map_id);
    put32(&mut raw, 0x64, 0);
    put32(&mut raw, 0x68, 0);
    let crc = crc32(0, &raw);
    put32(&mut raw, 0x68, crc);
    let magic = magic_sequence(0x100);
    let encrypted: Vec<u8> = raw.iter().zip(&magic).map(|(b, m)| b ^ m).collect();
    file.extend_from_slice(&encrypted);

    let mut plain = c.header.plain;
    plain[..6].copy_from_slice(version.magic());
    let addr_of = |name: &str| first_page_addr.get(name).map_or(0, |&a| a as u32 + 0x20);
    plain[0x0D..0x11].copy_from_slice(&addr_of("AcDb:Preview").to_le_bytes());
    plain[0x20..0x24].copy_from_slice(&addr_of("AcDb:SummaryInfo").to_le_bytes());
    plain[0x24..0x28].copy_from_slice(&addr_of("AcDb:VBAProject").to_le_bytes());
    file[..0x80].copy_from_slice(&plain);
    file[0x80..0xEC].copy_from_slice(&encrypted);
    file[0xEC..0x100].copy_from_slice(&magic[0xEC..0x100]);
    Ok(file)
}

#[cfg(test)]
mod tests {
    /// A section map whose tail is cut or garbled yields the descriptors in
    /// front of the damage, not an error.
    #[test]
    fn lenient_section_map_stops_at_the_first_bad_descriptor() {
        let mut m = vec![0u8; 0x14];
        m[0] = 3; // three descriptors announced
        let mut desc = |name: &[u8], pages: u32| {
            let mut d = vec![0u8; 0x60];
            d[8..12].copy_from_slice(&pages.to_le_bytes());
            d[0x20..0x20 + name.len()].copy_from_slice(name);
            m.extend_from_slice(&d);
            m.extend(std::iter::repeat_n(0u8, 16 * pages as usize));
        };
        desc(b"AcDb:Header", 1);
        desc(b"AcDb:Handles", 2);
        desc(b"eeSpac\x03", 1); // garbled name
        let got = parse_section_map_lenient(&m);
        let names: Vec<_> = got.iter().map(|d| d.name.as_str()).collect();
        assert_eq!(names, ["AcDb:Header", "AcDb:Handles"]);
        assert_eq!(got[1].pages.len(), 2);
        assert_eq!(standard_section_name(4), Some("AcDb:Handles"));
    }

    use super::*;

    /// A section reads the same whatever the number of pages decoded at
    /// once: one, a few (pages split across batches), or the default.
    #[test]
    fn sections_read_the_same_in_any_batch_size() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../corpus/libredwg");
        let mut multi_page = 0;
        for name in [
            "example_2004.dwg",
            "example_2010.dwg",
            "example_2013.dwg",
            "example_2018.dwg",
            "sample_2018.dwg",
        ] {
            let Ok(file) = std::fs::read(dir.join(name)) else {
                continue;
            };
            let c = read_container(&file).expect(name);
            for desc in &c.map.sections {
                let whole = read_section(&file, &c.pages, desc).map_err(|e| e.to_string());
                for batch in [1, 3] {
                    let got = read_section_batched(&file, &c.pages, desc, batch)
                        .map_err(|e| e.to_string());
                    assert_eq!(got, whole, "{name}: {} in batches of {batch}", desc.name);
                }
                multi_page += usize::from(desc.pages.len() > 3);
            }
        }
        // Without the corpus (tests/fetch-corpus.sh) there is nothing to compare.
        if dir.exists() {
            assert!(
                multi_page > 0,
                "no section of more than three pages was read"
            );
        }
    }

    #[test]
    fn magic_matches_spec() {
        // The table printed in §4.1 stops after 0x5C of the 0x6C bytes.
        let m = magic_sequence(0x6C);
        assert_eq!(&m[..8], &[0x29, 0x23, 0xBE, 0x84, 0xE1, 0x6C, 0xD6, 0xAE]);
        assert_eq!(&m[0x58..0x5C], &[0x6B, 0xC4, 0x30, 0xB7]);
    }
}
