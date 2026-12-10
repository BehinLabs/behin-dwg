//! R2007 container (§5).
//!
//! Layout: 0x80 bytes of metadata (like R2004's plain header), a 0x400-byte file
//! header at 0x80 (Reed-Solomon (255,239) ×3, R21-compressed), then pages from
//! 0x480. The page map lists (size, id) pairs giving each page's position; the
//! section map lists each section's pages. All pages are Reed-Solomon encoded
//! and optionally compressed with the R21 LZ77 variant.

use std::collections::HashMap;

use rayon::prelude::*;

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
    /// Maintenance versions, application version and codepage from the first 0x80 bytes.
    pub info: FileInfo,
    /// The plain first 0x80 bytes.
    pub meta: Vec<u8>,
    /// The decompressed header fields.
    pub raw: Vec<u8>,
}

macro_rules! fields {
    ($($name:ident = $off:literal),* $(,)?) => {
        impl FileHeader {
            $(
                #[doc = concat!("Header field `", stringify!($name), "`: the u64 at offset ", stringify!($off), " of the decoded header.")]
                pub fn $name(&self) -> u64 { u64_at(&self.raw, $off) }
            )*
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

/// Reads and decodes the Reed-Solomon encoded file header at 0x80.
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

/// One page of the page map (§5.4): its id, size and position in the file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Page {
    /// Page id, as referenced by [`PageRef::id`].
    pub id: i64,
    /// Page size in bytes.
    pub size: u64,
    /// File offset.
    pub offset: u64,
}

/// One page of a section, from the section map (§5.5).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PageRef {
    /// Offset of the page's data within the decompressed section.
    pub data_offset: u64,
    /// Size of the page in the file.
    pub size: u64,
    /// Page id, to look up in the page map.
    pub id: i64,
    /// Decompressed size.
    pub uncompressed_size: u64,
    /// Compressed size.
    pub compressed_size: u64,
    /// Checksum as stored.
    pub checksum: u64,
    /// CRC as stored.
    pub crc: u64,
}

/// A data section description (§5.5).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SectionDesc {
    /// Decompressed size of the section in bytes.
    pub data_size: u64,
    /// Largest page size of the section.
    pub max_size: u64,
    /// Encryption flag as stored (1 means encrypted).
    pub encryption: u64,
    /// Hash code as stored.
    pub hashcode: u64,
    /// A field the spec does not explain.
    pub unknown: u64,
    /// 1 = not interleaved, 4 = interleaved.
    pub encoding: u64,
    /// Section name, for example `AcDb:Header`.
    pub name: String,
    /// The section's pages.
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

/// One page of a data section, decoded (Reed-Solomon) and decompressed.
fn read_page(file: &[u8], pages: &[Page], desc: &SectionDesc, pr: &PageRef) -> Result<Vec<u8>> {
    const WHAT: &str = "data section";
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
    if comp < pr.uncompressed_size {
        lz_r21::decompress(&data[..comp as usize], pr.uncompressed_size as usize)
    } else {
        Ok(data[..pr.uncompressed_size as usize].to_vec())
    }
}

fn read_section(file: &[u8], pages: &[Page], desc: &SectionDesc) -> Result<Vec<u8>> {
    read_section_batched(file, pages, desc, rayon::current_num_threads().max(1) * 4)
}

/// [`read_section`], decoding `batch` pages at a time in parallel.
fn read_section_batched(
    file: &[u8],
    pages: &[Page],
    desc: &SectionDesc,
    batch: usize,
) -> Result<Vec<u8>> {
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
    // The pages are independent: decoded in parallel a batch at a time (the
    // extra memory is one batch of pages, not the section), then copied in
    // order, so a later page still overwrites an earlier one and the first
    // bad page is the error reported.
    for prs in desc.pages.chunks(batch.max(1)) {
        let decoded: Vec<Result<Vec<u8>>> = prs
            .par_iter()
            .map(|pr| read_page(file, pages, desc, pr))
            .collect();
        for (pr, page_data) in prs.iter().zip(decoded) {
            let page_data = page_data?;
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
    }
    Ok(out)
}

/// Everything read from an R2007 container.
#[derive(Debug, Clone)]
pub struct Container {
    /// The decoded file header.
    pub header: FileHeader,
    /// The page map.
    pub pages: Vec<Page>,
    /// The section descriptions.
    pub sections: Vec<SectionDesc>,
    /// Decoded section contents by name.
    pub data: Vec<(String, Vec<u8>)>,
}

/// Reads the file header, page map and section map and decodes every data section.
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

/// Splits an R2007 `file` into its logical sections.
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

// ---- writing ---------------------------------------------------------------------
//
// Data that does not shrink under compression may be stored uncompressed
// (§5.3, §5.4); the writer always stores pages uncompressed.

use crate::checksum::{
    RandomEncoder, crc64_mirrored, crc64_normal, page_checksum_r21, update_seed1, update_seed2,
};
use crate::rs::Code;

const CRC_SEED: u64 = 0;

/// §5.3.1 GetSystemPageSize.
fn system_page_size(data_size: u64) -> u64 {
    let aligned = data_size.div_ceil(8) * 8;
    let size = (aligned * 2).div_ceil(K_SYSTEM as u64) * rs::CODEWORD as u64;
    if size < 0x400 {
        0x400
    } else {
        size.div_ceil(0x20) * 0x20
    }
}

/// RS-encode `blocks` codewords of `k` data bytes each from `buf`.
fn rs_encode(code: &Code, buf: &[u8], blocks: usize, k: usize, interleaved: bool) -> Vec<u8> {
    let parities: Vec<Vec<u8>> = (0..blocks)
        .map(|i| code.parity(&buf[i * k..(i + 1) * k]))
        .collect();
    let mut out = vec![0u8; blocks * rs::CODEWORD];
    if interleaved {
        for i in 0..blocks {
            for j in 0..k {
                out[i + j * blocks] = buf[i * k + j];
            }
            for (j, &p) in parities[i].iter().enumerate() {
                out[i + (k + j) * blocks] = p;
            }
        }
    } else {
        out[..blocks * k].copy_from_slice(&buf[..blocks * k]);
        let np = rs::CODEWORD - k;
        for (i, p) in parities.iter().enumerate() {
            out[blocks * k + i * np..blocks * k + (i + 1) * np].copy_from_slice(p);
        }
    }
    out
}

struct SystemPage {
    bytes: Vec<u8>,
    crc_uncompressed: u64,
    crc_compressed: u64,
    repeat: u64,
    /// The uncompressed size.
    size: u64,
    /// The size of the stored data (compressed, when that is shorter).
    stored: u64,
}

/// §5.3: a system page: the data, compressed when that is shorter, repeated to
/// fill the page.
fn system_page(data: &[u8], rng: &mut RandomEncoder) -> SystemPage {
    let code = Code::system_pages();
    let page_size = system_page_size(data.len() as u64);
    let crc = crc64_mirrored(update_seed1(CRC_SEED, data.len() as u32), data);
    let packed = lz_r21::compress(data);
    let stored: &[u8] = if packed.len() < data.len() {
        &packed
    } else {
        data
    };
    let crc_stored = crc64_mirrored(update_seed1(CRC_SEED, stored.len() as u32), stored);
    let mut padded = stored.to_vec();
    padded.resize(stored.len().div_ceil(8) * 8, 0);
    let max_pre = (page_size / rs::CODEWORD as u64) * K_SYSTEM as u64;
    let repeat = (max_pre / padded.len().max(1) as u64).max(1);
    let mut buf = Vec::new();
    for _ in 0..repeat {
        buf.extend_from_slice(&padded);
    }
    let blocks = buf.len().div_ceil(K_SYSTEM);
    let fill = blocks * K_SYSTEM - buf.len();
    buf.extend(rng.padding(fill));
    let mut bytes = rs_encode(&code, &buf, blocks, K_SYSTEM, true);
    let fill = page_size as usize - bytes.len();
    bytes.extend(rng.padding(fill));
    SystemPage {
        bytes,
        crc_uncompressed: crc,
        crc_compressed: crc_stored,
        repeat,
        size: data.len() as u64,
        stored: stored.len() as u64,
    }
}

/// A written data page: its bytes, the checksum of the data, the CRC and size
/// of what is stored.
struct DataPage {
    bytes: Vec<u8>,
    checksum: u64,
    crc: u64,
    stored: usize,
}

/// A data page's stored bytes before RS encoding: compressed when `compress`
/// is set and that is shorter, padded to 8; with the checksum of the data and
/// the CRC and size of what is stored. Pages pack independently of each
/// other, so in parallel.
struct Packed {
    buf: Vec<u8>,
    checksum: u64,
    crc: u64,
    stored: usize,
}

/// §5.4: packs one page's `data`.
fn pack_page(data: &[u8], compress: bool) -> Packed {
    // The checksum covers the page's data, the CRC what is stored.
    let checksum = page_checksum_r21(CRC_SEED, data) as u64;
    let packed = if compress {
        lz_r21::compress(data)
    } else {
        Vec::new()
    };
    let stored: &[u8] = if compress && packed.len() < data.len() {
        &packed
    } else {
        data
    };
    let crc = crc64_mirrored(update_seed1(CRC_SEED, stored.len() as u32), stored);
    let mut buf = stored.to_vec();
    buf.resize(stored.len().div_ceil(8) * 8, 0);
    Packed {
        buf,
        checksum,
        crc,
        stored: stored.len(),
    }
}

/// Fills a packed page up to whole RS blocks from `rng`, unless it is
/// `shortened`. The padding depends on the pages before it, so pages are
/// padded one after another, in file order.
fn pad_page(p: &mut Packed, shortened: bool, rng: &mut RandomEncoder) {
    if !shortened {
        let blocks = p.buf.len().div_ceil(K_DATA).max(1);
        let fill = blocks * K_DATA - p.buf.len();
        p.buf.extend(rng.padding(fill));
    }
}

/// §5.4: a padded page RS encoded and padded to 0x20 with zeros.
fn encode_page(p: Packed, interleaved: bool, shortened: bool) -> DataPage {
    let code = Code::data_pages();
    let mut bytes;
    if !shortened {
        let blocks = p.buf.len().div_ceil(K_DATA).max(1);
        bytes = rs_encode(&code, &p.buf, blocks, K_DATA, interleaved);
    } else {
        // Not interleaved: the data as it is (padded to 8), then the parity of
        // each 251-byte block, the last one covering what is left. Padding the
        // data to whole blocks, as for interleaved pages, puts the parity where
        // the ODA does not look for it.
        bytes = p.buf.clone();
        for chunk in p.buf.chunks(K_DATA) {
            bytes.extend_from_slice(&code.parity(chunk));
        }
    }
    bytes.resize(bytes.len().div_ceil(0x20) * 0x20, 0);
    DataPage {
        bytes,
        checksum: p.checksum,
        crc: p.crc,
        stored: p.stored,
    }
}

fn section_map_bytes(sections: &[SectionDesc]) -> Vec<u8> {
    let mut out = Vec::new();
    for s in sections {
        let name: Vec<u8> = if s.name.is_empty() {
            Vec::new()
        } else {
            s.name
                .encode_utf16()
                .chain([0])
                .flat_map(u16::to_le_bytes)
                .collect()
        };
        for v in [
            s.data_size,
            s.max_size,
            s.encryption,
            s.hashcode,
            name.len() as u64,
            s.unknown,
            s.encoding,
            s.pages.len() as u64,
        ] {
            out.extend_from_slice(&v.to_le_bytes());
        }
        out.extend_from_slice(&name);
        for p in &s.pages {
            for v in [
                p.data_offset,
                p.size,
                p.id as u64,
                p.uncompressed_size,
                p.compressed_size,
                p.checksum,
                p.crc,
            ] {
                out.extend_from_slice(&v.to_le_bytes());
            }
        }
    }
    out
}

fn rotate(value: u64, control: u64) -> u64 {
    match (control & 0x1F) as u32 {
        0 => value,
        s => value.rotate_left(s),
    }
}

fn words(w: &[u64]) -> Vec<u8> {
    w.iter().flat_map(|v| v.to_le_bytes()).collect()
}

/// §5.2.1: the 0x400-byte file header page.
fn header_page(raw: &[u8], rng: &mut RandomEncoder) -> Vec<u8> {
    let code = Code::system_pages();
    // Check data (§5.2.1.1.5).
    let r1 = rng.next_u64();
    let r2 = rng.next_u64();
    let encoded_seed = rng.encode(CRC_SEED as u32);
    let mut b = [0u64; 8];
    b[0] = rotate(r1, r2);
    b[1] = rotate(b[0], b[0]);
    b[2] = rotate(r2, b[1]);
    b[3] = rotate(b[2], b[2]);
    b[4] = rotate(r1, b[3]);
    b[5] = rotate(b[4], b[4]);
    b[6] = rotate(b[5], b[5]);
    b[7] = rotate(b[6], b[6]);
    let normal = crc64_normal(!r2, &words(&b));
    let mut m = [0u64; 8];
    m[0] = rotate(r1, r2);
    m[1] = rotate(normal, m[0]);
    m[2] = rotate(r2, m[1]);
    m[3] = rotate(normal, m[2]);
    m[4] = rotate(r1, m[3]);
    m[5] = rotate(normal, m[4]);
    m[6] = rotate(r2, m[5]);
    m[7] = rotate(m[6], m[6]);
    let mirrored = crc64_mirrored(!r1, &words(&m));

    // The data is written as a (literal-only) compressed stream, as AutoCAD
    // and the ODA do; the ODA's loader does not take the negative length of
    // §5.2 (stored uncompressed).
    let packed = lz_r21::compress(raw);
    let data_crc = crc64_normal(update_seed2(0, packed.len() as u32), &packed);
    let key = rng.next_u64();
    let seq = words(&[key, rotate(key, key)]);
    let seq_crc = crc64_normal(update_seed1(0, 16), &seq);
    let mut block = Vec::new();
    block.extend_from_slice(&seq_crc.to_le_bytes());
    block.extend_from_slice(&key.to_le_bytes());
    block.extend_from_slice(&data_crc.to_le_bytes());
    block.extend_from_slice(&(packed.len() as i32).to_le_bytes());
    block.extend_from_slice(&0i32.to_le_bytes());
    block.extend_from_slice(&packed);
    let fill = block.len().div_ceil(8) * 8 - block.len();
    block.extend(rng.padding(fill));
    let mut buf = Vec::with_capacity(3 * K_SYSTEM);
    while buf.len() + block.len() <= 3 * K_SYSTEM {
        buf.extend_from_slice(&block);
    }
    let fill = 3 * K_SYSTEM - buf.len();
    buf.extend(rng.padding(fill));
    let mut page = rs_encode(&code, &buf, 3, K_SYSTEM, true);
    let fill = 0x3D8 - page.len();
    page.extend(rng.padding(fill));
    page.extend_from_slice(&words(&[normal, mirrored, r1, r2, encoded_seed]));
    page
}

/// Write an R2007 file. `replace` gives new contents for named sections.
///
/// The preview holds absolute addresses, so when its page
/// moves it is relocated and the file written again; page sizes do not depend
/// on content, so the second pass puts it at the same address.
pub fn write(c: &Container, version: Version, replace: &[(&str, Vec<u8>)]) -> Result<Vec<u8>> {
    let out = write_pass(c, version, replace)?;
    let preview = replace
        .iter()
        .find(|(n, _)| *n == "AcDb:Preview")
        .map(|(_, d)| &d[..])
        .or_else(|| {
            c.data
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

fn write_pass(c: &Container, _version: Version, replace: &[(&str, Vec<u8>)]) -> Result<Vec<u8>> {
    let mut rng = RandomEncoder::new(c.header.random_seed());
    let mut sections = c.sections.clone();
    let mut pages_bytes: Vec<(i64, Vec<u8>)> = Vec::new();
    // Ids 1 and 2 are never used in AutoCAD's or the ODA's files.
    let mut next_id = 3i64;
    let mut first_page_of: HashMap<String, usize> = HashMap::new();
    // Pages go into the file in the spec's stream order (§5.1), not in the
    // section map's order, with ids following the file order.
    const STREAM_ORDER: [&str; 15] = [
        "AcDb:SummaryInfo",
        "AcDb:Preview",
        "AcDb:VBAProject",
        "AcDb:AppInfo",
        "AcDb:AppInfoHistory",
        "AcDb:FileDepList",
        "AcDb:RevHistory",
        "AcDb:Security",
        "AcDb:AcDbObjects",
        "AcDb:ObjFreeSpace",
        "AcDb:Template",
        "AcDb:Handles",
        "AcDb:Classes",
        "AcDb:AuxHeader",
        "AcDb:Header",
    ];
    let rank = |name: &str| {
        STREAM_ORDER
            .iter()
            .position(|n| *n == name)
            .unwrap_or(STREAM_ORDER.len())
    };
    let mut order: Vec<usize> = (0..sections.len()).collect();
    order.sort_by_key(|&i| rank(&sections[i].name));
    for i in order {
        let s = &mut sections[i];
        if s.name.is_empty() {
            continue;
        }
        if s.encryption == 1 {
            return Err(Error::Encrypted);
        }
        let data: &[u8] = match replace.iter().find(|(n, _)| *n == s.name) {
            Some((_, d)) => d,
            None => c
                .data
                .iter()
                .find(|(n, _)| *n == s.name)
                .map_or(&[][..], |(_, d)| d),
        };
        s.data_size = data.len() as u64;
        s.pages.clear();
        let max = s.max_size.max(1) as usize;
        // Encoding 4: compressed, interleaved full codewords; encoding 1:
        // the data as it is followed by its parity (§5.4).
        let (compress, shortened) = (s.encoding == 4, s.encoding != 4);
        // Pages are packed and RS encoded in parallel, a batch at a time;
        // the padding between, one page after another (see `pad_page`).
        let batch = max * rayon::current_num_threads().max(1) * 4;
        let mut k = 0usize;
        for group in data.chunks(batch) {
            let mut packed: Vec<Packed> = group
                .par_chunks(max)
                .map(|chunk| pack_page(chunk, compress))
                .collect();
            for p in &mut packed {
                pad_page(p, shortened, &mut rng);
            }
            let encoded: Vec<DataPage> = packed
                .into_par_iter()
                .map(|p| encode_page(p, compress, shortened))
                .collect();
            for (chunk, page) in group.chunks(max).zip(encoded) {
                first_page_of
                    .entry(s.name.clone())
                    .or_insert(pages_bytes.len());
                s.pages.push(PageRef {
                    data_offset: (k * max) as u64,
                    // The page size: the section's page size (as the ODA writes it).
                    size: (max as u64).max(chunk.len() as u64),
                    id: next_id,
                    uncompressed_size: chunk.len() as u64,
                    compressed_size: page.stored as u64,
                    checksum: page.checksum,
                    crc: page.crc,
                });
                pages_bytes.push((next_id, page.bytes));
                next_id += 1;
                k += 1;
            }
        }
    }
    let smap = system_page(&section_map_bytes(&sections), &mut rng);
    // Two ids stay unused between the section maps and the page maps.
    let (sm_id, sm2_id) = (next_id, next_id + 1);
    let (pm_id, pm2_id) = (next_id + 4, next_id + 5);

    // File order: page map, its copy, data pages, section map, its copy.
    let n_entries = 2 + pages_bytes.len() + 2;
    let pm_size = system_page_size(n_entries as u64 * 16);
    let mut entries: Vec<(u64, i64)> = vec![(pm_size, pm_id), (pm_size, pm2_id)];
    entries.extend(pages_bytes.iter().map(|(id, b)| (b.len() as u64, *id)));
    entries.push((smap.bytes.len() as u64, sm_id));
    entries.push((smap.bytes.len() as u64, sm2_id));
    let mut pm_data = Vec::new();
    for &(size, id) in &entries {
        pm_data.extend_from_slice(&size.to_le_bytes());
        pm_data.extend_from_slice(&id.to_le_bytes());
    }
    let pmap = system_page(&pm_data, &mut rng);
    debug_assert_eq!(pmap.bytes.len() as u64, pm_size);

    let mut body = Vec::new();
    body.extend_from_slice(&pmap.bytes);
    let pm2_offset = body.len() as u64;
    body.extend_from_slice(&pmap.bytes);
    let mut page_offsets = Vec::new();
    for (_, b) in &pages_bytes {
        page_offsets.push(body.len() as u64);
        body.extend_from_slice(b);
    }
    body.extend_from_slice(&smap.bytes);
    body.extend_from_slice(&smap.bytes);
    let header2_offset = body.len() as u64;
    let file_size = PAGES_BASE + body.len() as u64 + 0x400;

    let mut raw = c.header.raw.clone();
    let mut set = |at: usize, v: u64| raw[at..at + 8].copy_from_slice(&v.to_le_bytes());
    set(0x00, 0x70);
    set(0x08, file_size);
    set(0x10, pmap.crc_compressed);
    set(0x18, pmap.repeat);
    set(0x20, rng.encode(CRC_SEED as u32));
    set(0x28, pm2_offset);
    set(0x30, pm2_id as u64);
    set(0x38, 0);
    set(0x40, pm_id as u64);
    set(0x48, header2_offset);
    set(0x50, pmap.stored);
    set(0x58, pmap.size);
    set(0x60, entries.len() as u64);
    set(0x68, pm2_id as u64);
    set(0x80, pmap.crc_uncompressed);
    set(0xA0, sections.len() as u64);
    set(0xA8, smap.crc_uncompressed);
    set(0xB0, smap.stored);
    set(0xB8, sm2_id as u64);
    set(0xC0, sm_id as u64);
    set(0xC8, smap.size);
    set(0xD0, smap.crc_compressed);
    set(0xD8, smap.repeat);
    set(0xE0, rng.encode(CRC_SEED as u32));
    set(0xF0, CRC_SEED);
    set(0xF8, rng.encode(CRC_SEED as u32));
    set(0x100, c.header.random_seed());
    set(0x108, 0);
    let crc = crc64_normal(update_seed2(0, raw.len() as u32), &raw);
    raw[0x108..0x110].copy_from_slice(&crc.to_le_bytes());
    let page = header_page(&raw, &mut rng);

    let mut meta = c.header.meta.clone();
    let addr = |name: &str| -> u32 {
        first_page_of
            .get(name)
            .map_or(0, |&i| (PAGES_BASE + page_offsets[i]) as u32)
    };
    meta[0x0D..0x11].copy_from_slice(&addr("AcDb:Preview").to_le_bytes());
    meta[0x20..0x24].copy_from_slice(&addr("AcDb:SummaryInfo").to_le_bytes());
    meta[0x24..0x28].copy_from_slice(&addr("AcDb:VBAProject").to_le_bytes());
    meta[0x2C..0x30].copy_from_slice(&addr("AcDb:AppInfo").to_le_bytes());
    // The address of the app info history page (not in the spec's table).
    meta[0x30..0x34].copy_from_slice(&addr("AcDb:AppInfoHistory").to_le_bytes());

    let mut out = meta;
    out.extend_from_slice(&page);
    out.extend_from_slice(&body);
    out.extend_from_slice(&page);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A section reads the same whatever the number of pages decoded at
    /// once: one, a few (pages split across batches), or the default.
    #[test]
    fn sections_read_the_same_in_any_batch_size() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../corpus/libredwg");
        let mut multi_page = 0;
        for name in ["example_2007.dwg"] {
            let Ok(file) = std::fs::read(dir.join(name)) else {
                continue;
            };
            let c = read_container(&file).expect(name);
            for desc in &c.sections {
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
}
