//! R2007 container (§5).
//!
//! Layout: 0x80 bytes of metadata (like R2004's plain header), a 0x400-byte file
//! header at 0x80 (Reed-Solomon (255,239) ×3, R21-compressed), then pages from
//! 0x480. The page map lists (size, id) pairs giving each page's position; the
//! section map lists each section's pages. All pages are Reed-Solomon encoded
//! and optionally compressed with the R21 LZ77 variant.

use super::{FileInfo, Sections};
use crate::compress::lz_r21;
use crate::error::{Error, Result};
use crate::rs::{self, K_DATA, K_SYSTEM};
use crate::version::Version;

const PAGES_BASE: u64 = 0x480;

fn u64_at(b: &[u8], at: usize) -> u64 {
    u64::from_le_bytes(b[at..at + 8].try_into().expect("8 bytes"))
}

fn get<'a>(file: &'a [u8], at: u64, len: u64, what: &'static str) -> Result<&'a [u8]> {
    usize::try_from(at)
        .ok()
        .zip(usize::try_from(len).ok())
        .and_then(|(at, len)| file.get(at..at.checked_add(len)?))
        .ok_or_else(|| Error::invalid(what, format!("{len} bytes at {at:#x} outside file")))
}

/// The decoded R21 file header (§5.2), 0x110 bytes of u64 fields.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileHeader {
    pub info: FileInfo,
    /// The plain first 0x80 bytes.
    pub meta: Vec<u8>,
    /// The decompressed header fields.
    pub raw: Vec<u8>,
}

macro_rules! fields {
    ($($name:ident = $off:literal),* $(,)?) => {
        impl FileHeader {
            $(pub fn $name(&self) -> u64 { u64_at(&self.raw, $off) })*
        }
    };
}

fields! {
    header_size = 0x00,
    file_size = 0x08,
    pages_map_crc_compressed = 0x10,
    pages_map_correction_factor = 0x18,
    pages_map_crc_seed = 0x20,
    pages_map2_offset = 0x28,
    pages_map2_id = 0x30,
    pages_map_offset = 0x38,
    pages_map_id = 0x40,
    header2_offset = 0x48,
    pages_map_size_compressed = 0x50,
    pages_map_size_uncompressed = 0x58,
    pages_amount = 0x60,
    pages_max_id = 0x68,
    pages_map_crc_uncompressed = 0x80,
    sections_amount = 0xA0,
    sections_map_crc_uncompressed = 0xA8,
    sections_map_size_compressed = 0xB0,
    sections_map2_id = 0xB8,
    sections_map_id = 0xC0,
    sections_map_size_uncompressed = 0xC8,
    sections_map_crc_compressed = 0xD0,
    sections_map_correction_factor = 0xD8,
    sections_map_crc_seed = 0xE0,
    stream_version = 0xE8,
    crc_seed = 0xF0,
    crc_seed_encoded = 0xF8,
    random_seed = 0x100,
    header_crc64 = 0x108,
}

pub fn read_file_header(file: &[u8]) -> Result<FileHeader> {
    let meta = get(file, 0, 0x80, "file metadata")?.to_vec();
    let encoded = get(file, 0x80, 0x3D8, "file header")?;
    let decoded = rs::deinterleave(encoded, 3, K_SYSTEM)?;
    let compr_len = i32::from_le_bytes(decoded[0x18..0x1C].try_into().expect("4 bytes"));
    let data = &decoded[0x20..];
    let raw = if compr_len < 0 {
        data.get(..compr_len.unsigned_abs() as usize)
            .ok_or_else(|| Error::invalid("file header", "uncompressed length too large"))?
            .to_vec()
    } else {
        let src = data
            .get(..compr_len as usize)
            .ok_or_else(|| Error::invalid("file header", "compressed length too large"))?;
        lz_r21::decompress(src, 0x110)?
    };
    if raw.len() < 0x110 {
        return Err(Error::invalid("file header", "too short"));
    }
    let info = FileInfo {
        maint_version: meta[0x0B],
        zero_one_or_three: meta[0x0C],
        app_version: meta[0x11],
        app_maint_version: meta[0x12],
        codepage: u16::from_le_bytes([meta[0x13], meta[0x14]]),
    };
    Ok(FileHeader { info, meta, raw })
}

/// Read a system page (§5.3): `repeat` copies of the (padded) data were RS
/// (255,239) encoded interleaved; the first copy is used.
fn read_system_page(file: &[u8], at: u64, comp: u64, uncomp: u64, repeat: u64) -> Result<Vec<u8>> {
    let what = "system page";
    if comp > file.len() as u64 || uncomp > (file.len() as u64).saturating_mul(64) {
        return Err(Error::invalid(what, "implausible size"));
    }
    let pre_encoded = comp.div_ceil(8) * 8 * repeat.max(1);
    let blocks = pre_encoded.div_ceil(K_SYSTEM as u64);
    let encoded = get(file, at, blocks * rs::CODEWORD as u64, what)?;
    let data = rs::deinterleave(encoded, blocks as usize, K_SYSTEM)?;
    if comp < uncomp {
        lz_r21::decompress(&data[..comp as usize], uncomp as usize)
    } else {
        Ok(data[..uncomp as usize].to_vec())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Page {
    pub id: i64,
    pub size: u64,
    /// File offset.
    pub offset: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PageRef {
    pub data_offset: u64,
    pub size: u64,
    pub id: i64,
    pub uncompressed_size: u64,
    pub compressed_size: u64,
    pub checksum: u64,
    pub crc: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SectionDesc {
    pub data_size: u64,
    pub max_size: u64,
    pub encryption: u64,
    pub hashcode: u64,
    pub unknown: u64,
    /// 1 = not interleaved, 4 = interleaved.
    pub encoding: u64,
    pub name: String,
    pub pages: Vec<PageRef>,
}

fn parse_section_map(data: &[u8]) -> Result<Vec<SectionDesc>> {
    let trunc = || Error::invalid("section map", "truncated");
    let mut out = Vec::new();
    let mut at = 0;
    while at + 0x40 <= data.len() {
        let d = &data[at..at + 0x40];
        let name_len = u64_at(d, 0x20) as usize;
        let num_pages = u64_at(d, 0x38);
        at += 0x40;
        let name_bytes = data.get(at..at + name_len).ok_or_else(trunc)?;
        let units: Vec<u16> = name_bytes
            .chunks_exact(2)
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .take_while(|&u| u != 0)
            .collect();
        at += name_len;
        let mut desc = SectionDesc {
            data_size: u64_at(d, 0),
            max_size: u64_at(d, 8),
            encryption: u64_at(d, 0x10),
            hashcode: u64_at(d, 0x18),
            unknown: u64_at(d, 0x28),
            encoding: u64_at(d, 0x30),
            name: String::from_utf16_lossy(&units),
            pages: Vec::new(),
        };
        if num_pages > (data.len() - at) as u64 / 56 {
            return Err(trunc());
        }
        for _ in 0..num_pages {
            let p = &data[at..at + 56];
            desc.pages.push(PageRef {
                data_offset: u64_at(p, 0),
                size: u64_at(p, 8),
                id: u64_at(p, 16) as i64,
                uncompressed_size: u64_at(p, 24),
                compressed_size: u64_at(p, 32),
                checksum: u64_at(p, 40),
                crc: u64_at(p, 48),
            });
            at += 56;
        }
        out.push(desc);
    }
    Ok(out)
}

fn read_section(file: &[u8], pages: &[Page], desc: &SectionDesc) -> Result<Vec<u8>> {
    const WHAT: &str = "data section";
    if desc.encryption == 1 {
        return Err(Error::Encrypted);
    }
    if desc.data_size > (file.len() as u64).saturating_mul(64) + (16 << 20) {
        return Err(Error::invalid(
            WHAT,
            format!("{}: implausible size", desc.name),
        ));
    }
    let mut out = vec![0u8; desc.data_size as usize];
    for pr in &desc.pages {
        let page = pages.iter().find(|p| p.id == pr.id).ok_or_else(|| {
            Error::invalid(
                WHAT,
                format!("{}: page {} not in page map", desc.name, pr.id),
            )
        })?;
        let comp = pr.compressed_size;
        let blocks = comp.div_ceil(8) * 8;
        let blocks = blocks.div_ceil(K_DATA as u64);
        let encoded = get(file, page.offset, blocks * rs::CODEWORD as u64, WHAT)?;
        let data = if desc.encoding == 4 {
            rs::deinterleave(encoded, blocks as usize, K_DATA)?
        } else {
            rs::data_prefix(encoded, blocks as usize, K_DATA)?
        };
        let page_data = if comp < pr.uncompressed_size {
            lz_r21::decompress(&data[..comp as usize], pr.uncompressed_size as usize)?
        } else {
            data[..pr.uncompressed_size as usize].to_vec()
        };
        let start = pr.data_offset as usize;
        let end = (start + page_data.len()).min(out.len());
        if start > out.len() {
            return Err(Error::invalid(
                WHAT,
                format!("{}: page offset past end", desc.name),
            ));
        }
        out[start..end].copy_from_slice(&page_data[..end - start]);
    }
    Ok(out)
}

#[derive(Debug, Clone)]
pub struct Container {
    pub header: FileHeader,
    pub pages: Vec<Page>,
    pub sections: Vec<SectionDesc>,
    pub data: Vec<(String, Vec<u8>)>,
}

pub fn read_container(file: &[u8]) -> Result<Container> {
    let header = read_file_header(file)?;
    let page_map = read_system_page(
        file,
        PAGES_BASE + header.pages_map_offset(),
        header.pages_map_size_compressed(),
        header.pages_map_size_uncompressed(),
        header.pages_map_correction_factor(),
    )?;
    let mut pages = Vec::new();
    let mut offset = 0u64;
    for pair in page_map.chunks_exact(16) {
        let size = u64_at(pair, 0);
        let id = u64_at(pair, 8) as i64;
        pages.push(Page {
            id: id.abs(),
            size,
            offset: PAGES_BASE + offset,
        });
        offset = offset.saturating_add(size);
    }
    let map_page = pages
        .iter()
        .find(|p| p.id == header.sections_map_id() as i64)
        .ok_or_else(|| Error::invalid("section map", "not in page map"))?;
    let section_map = read_system_page(
        file,
        map_page.offset,
        header.sections_map_size_compressed(),
        header.sections_map_size_uncompressed(),
        header.sections_map_correction_factor(),
    )?;
    let sections = parse_section_map(&section_map)?;
    let mut data = Vec::new();
    for desc in &sections {
        if desc.name.is_empty() {
            continue;
        }
        data.push((desc.name.clone(), read_section(file, &pages, desc)?));
    }
    Ok(Container {
        header,
        pages,
        sections,
        data,
    })
}

pub fn read(file: &[u8], version: Version) -> Result<Sections> {
    let c = read_container(file)?;
    let take = |name: &str| -> Result<Vec<u8>> {
        c.data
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
        layout: super::Layout::R2007(Box::new(c)),
    })
}
