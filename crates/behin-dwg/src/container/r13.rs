//! R13–R15 container (§3): a flat file whose sections are found through the
//! section-locator records at 0x15.

use std::collections::HashMap;

use super::second_header::{self, SecondHeader};
use super::{FileInfo, Sections};
use crate::bits::{BitReader, BitWriter, Handle};
use crate::checksum::crc8;
use crate::error::{Error, Result};
use crate::sections::ObjectMap;
use crate::version::Version;

/// Follows the file-header CRC (§3.2.6).
pub const FILE_HEADER_END_SENTINEL: [u8; 16] = [
    0x95, 0xA0, 0x4E, 0x28, 0x99, 0x82, 0x1A, 0xE5, 0x5E, 0x41, 0xE0, 0x5F, 0x9D, 0x3A, 0x4D, 0x00,
];

/// One section-locator record: `recno | seeker | size`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Locator {
    /// Section number (see the `Locator` constants; 5 is the AuxHeader).
    pub number: u8,
    /// File offset of the section's first byte.
    pub seeker: u32,
    /// Section length in bytes.
    pub size: u32,
}

impl Locator {
    /// Locator number of the header variables section.
    pub const HEADER: u8 = 0;
    /// Locator number of the class section.
    pub const CLASSES: u8 = 1;
    /// Locator number of the object map.
    pub const OBJECT_MAP: u8 = 2;
    /// Locator number of a section the spec leaves unknown.
    pub const UNKNOWN_3: u8 = 3;
    /// Locator number of the measurement section.
    pub const MEASUREMENT: u8 = 4;
}

/// The fixed R13 to R2000 file header (§3.2): version fields, preview image seeker and the section locators, ending in a CRC-8 and a sentinel.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileHeader {
    /// Maintenance versions, application version and codepage.
    pub info: FileInfo,
    /// Bytes 0x06..0x0B (normally zero).
    pub reserved: [u8; 5],
    /// Image seeker (0x0D).
    pub image_seeker: u32,
    /// Section locator records in file order.
    pub locators: Vec<Locator>,
}

/// The XOR applied to the file-header CRC, keyed by the number of locator records.
fn crc_magic(count: usize) -> Option<u16> {
    Some(match count {
        3 => 0xA598,
        4 => 0x8101,
        5 => 0x3CC4,
        6 => 0x8461,
        _ => return None,
    })
}

/// Parses and CRC-checks the file header at the start of `file`.
pub fn read_file_header(file: &[u8]) -> Result<FileHeader> {
    let mut r = BitReader::new(file);
    r.set_position(6 * 8)?;
    let reserved = r.array::<5>()?;
    let maint_version = r.rc()?;
    let zero_one_or_three = r.rc()?;
    let image_seeker = r.rl()? as u32;
    let app_version = r.rc()?;
    let app_maint_version = r.rc()?;
    let codepage = r.rs()? as u16;
    let count = r.rl()?;
    if !(0..=16).contains(&count) {
        return Err(Error::invalid("section locators", format!("count {count}")));
    }
    let mut locators = Vec::with_capacity(count as usize);
    for _ in 0..count {
        locators.push(Locator {
            number: r.rc()?,
            seeker: r.rl()? as u32,
            size: r.rl()? as u32,
        });
    }
    let crc_end = (r.position() / 8) as usize;
    let stored = r.rs()? as u16;
    if let Some(magic) = crc_magic(locators.len()) {
        let computed = crc8(0, &file[..crc_end]) ^ magic;
        if computed != stored {
            return Err(Error::Checksum {
                what: "file header",
                expected: stored as u64,
                computed: computed as u64,
            });
        }
    }
    r.sentinel(&FILE_HEADER_END_SENTINEL, "file header")?;
    Ok(FileHeader {
        info: FileInfo {
            maint_version,
            zero_one_or_three,
            app_version,
            app_maint_version,
            codepage,
        },
        reserved,
        image_seeker,
        locators,
    })
}

fn slice<'a>(file: &'a [u8], loc: &Locator, what: &'static str) -> Result<&'a [u8]> {
    let start = loc.seeker as usize;
    let end = start.checked_add(loc.size as usize);
    end.and_then(|end| file.get(start..end)).ok_or_else(|| {
        Error::invalid(
            what,
            format!("locator {loc:?} outside file of {} bytes", file.len()),
        )
    })
}

/// One piece of the file, in file order.
#[derive(Debug, Clone, PartialEq)]
pub enum Region {
    /// The fixed file header.
    FileHeader,
    /// The section of this locator number.
    Locator(u8),
    /// The preview image (R13C3+), at the file header's image seeker.
    Image,
    /// All objects, back to back.
    Objects,
    /// The second file header (R13 to R2000 copy of the locators).
    SecondHeader,
    /// Bytes between regions (e.g. the `RL 0x0DCA` before the objects, padding).
    Gap(Vec<u8>),
}

/// Everything needed to write an R13–R15 file back with the same layout.
#[derive(Debug, Clone, PartialEq)]
pub struct Layout {
    /// The parsed fixed file header.
    pub file_header: FileHeader,
    /// The pieces of the file in file order.
    pub regions: Vec<Region>,
    /// Content of locators other than header (0), classes (1) and object map (2):
    /// 3 = unknown section, 4 = measurement, 5 = AuxHeader.
    pub raw_locators: Vec<(u8, Vec<u8>)>,
    /// Preview image bytes (empty when the file has none).
    pub image: Vec<u8>,
    /// The second file header, when the file has one.
    pub second_header: Option<SecondHeader>,
}

fn file_header_len(locators: usize) -> usize {
    0x19 + 9 * locators + 2 + 16
}

/// Work out the file's regions from the locators, the object map and the
/// sentinels.
fn read_layout(file: &[u8], version: Version, fh: &FileHeader) -> Result<Layout> {
    let mut spans: Vec<(usize, usize, Region)> =
        vec![(0, file_header_len(fh.locators.len()), Region::FileHeader)];
    let mut raw_locators = Vec::new();
    for l in fh.locators.iter().filter(|l| l.size > 0) {
        let data = slice(file, l, "section")?;
        spans.push((
            l.seeker as usize,
            (l.seeker + l.size) as usize,
            Region::Locator(l.number),
        ));
        if l.number > Locator::OBJECT_MAP {
            raw_locators.push((l.number, data.to_vec()));
        }
    }
    // Objects: from the first object to the end of the last one.
    let map_loc = fh.locators.iter().find(|l| l.number == Locator::OBJECT_MAP);
    if let Some(l) = map_loc {
        let map = ObjectMap::read(slice(file, l, "object map")?)?;
        let mut start = usize::MAX;
        let mut end = 0;
        for &(_, loc) in &map.entries {
            let loc = loc as usize;
            let mut r = BitReader::new(file.get(loc..).unwrap_or(&[]));
            let size = r.ms()? as usize;
            start = start.min(loc);
            end = end.max(loc + (r.position() / 8) as usize + size + 2);
        }
        if start < end {
            spans.push((start, end, Region::Objects));
        }
    }
    let second_header = match file
        .windows(16)
        .rposition(|w| w == second_header::START_SENTINEL)
    {
        Some(p) => {
            let h = SecondHeader::read(&file[p..], version, fh.locators.len())?;
            let len = h.write(version).len();
            spans.push((p, p + len, Region::SecondHeader));
            Some(h)
        }
        None => None,
    };
    spans.sort_by_key(|s| s.0);
    // The image runs from its seeker to the next region.
    let mut image = Vec::new();
    let img = fh.image_seeker as usize;
    if img > 0 && img < file.len() && !spans.iter().any(|s| s.0 == img) {
        let next = spans
            .iter()
            .map(|s| s.0)
            .filter(|&a| a > img)
            .min()
            .unwrap_or(file.len());
        image = file[img..next].to_vec();
        spans.push((img, next, Region::Image));
        spans.sort_by_key(|s| s.0);
    }
    let mut regions = Vec::new();
    let mut at = 0;
    for (start, end, region) in spans {
        if start < at {
            return Err(Error::invalid(
                "file layout",
                format!("regions overlap at {start:#x}"),
            ));
        }
        if start > at {
            regions.push(Region::Gap(file[at..start].to_vec()));
        }
        regions.push(region);
        at = end;
    }
    if at < file.len() {
        regions.push(Region::Gap(file[at..].to_vec()));
    }
    Ok(Layout {
        file_header: fh.clone(),
        regions,
        raw_locators,
        image,
        second_header,
    })
}

fn write_file_header(out: &mut [u8], version: Version, fh: &FileHeader) {
    let mut w = BitWriter::new();
    w.bytes(version.magic());
    w.bytes(&fh.reserved);
    w.rc(fh.info.maint_version);
    w.rc(fh.info.zero_one_or_three);
    w.rl(fh.image_seeker as i32);
    w.rc(fh.info.app_version);
    w.rc(fh.info.app_maint_version);
    w.rs(fh.info.codepage as i16);
    w.rl(fh.locators.len() as i32);
    for l in &fh.locators {
        w.rc(l.number);
        w.rl(l.seeker as i32);
        w.rl(l.size as i32);
    }
    let crc = crc8(0, w.as_bytes()) ^ crc_magic(fh.locators.len()).unwrap_or(0);
    w.rs(crc as i16);
    w.bytes(&FILE_HEADER_END_SENTINEL);
    out[..w.as_bytes().len()].copy_from_slice(w.as_bytes());
}

/// Write an R13–R15 file with the given layout and section contents. `objects`
/// are encoded objects in file order; `map` supplies the object-map entry order
/// and chunking (its locations are replaced).
pub fn write(
    layout: &Layout,
    version: Version,
    header: &[u8],
    classes: &[u8],
    objects: &[(Handle, Vec<u8>)],
    map: &ObjectMap,
) -> Result<Vec<u8>> {
    let mut fh = layout.file_header.clone();
    let mut addresses: HashMap<u64, u64> = HashMap::new();
    let mut previous: Option<(Vec<Locator>, u32, Option<u32>)> = None;
    for _ in 0..4 {
        let mut out = Vec::new();
        let mut locs: HashMap<u8, (u32, u32)> = HashMap::new();
        let mut image_at = fh.image_seeker;
        let mut second_at = None;
        for region in &layout.regions {
            let start = out.len() as u32;
            match region {
                Region::FileHeader => out.resize(out.len() + file_header_len(fh.locators.len()), 0),
                Region::Locator(n) => {
                    match *n {
                        Locator::HEADER => out.extend_from_slice(header),
                        Locator::CLASSES => out.extend_from_slice(classes),
                        Locator::OBJECT_MAP => {
                            let mut m = map.clone();
                            for e in &mut m.entries {
                                e.1 = addresses.get(&e.0.0).copied().unwrap_or(e.1);
                            }
                            out.extend_from_slice(&m.write());
                        }
                        n => {
                            let raw = layout.raw_locators.iter().find(|r| r.0 == n);
                            out.extend_from_slice(raw.map_or(&[][..], |r| &r.1));
                        }
                    }
                    locs.insert(*n, (start, out.len() as u32 - start));
                }
                Region::Image => {
                    let mut img = layout.image.clone();
                    crate::sections::preview::relocate(
                        &mut img,
                        start as i64 - layout.file_header.image_seeker as i64,
                    );
                    image_at = start;
                    out.extend_from_slice(&img);
                }
                Region::Objects => {
                    for (h, bytes) in objects {
                        addresses.insert(h.0, out.len() as u64);
                        out.extend_from_slice(bytes);
                    }
                }
                Region::SecondHeader => {
                    if let Some(sh) = &layout.second_header {
                        let mut sh = sh.clone();
                        sh.address = start;
                        let old = &layout.file_header.locators;
                        for rec in &mut sh.records {
                            let orig = old.iter().find(|l| l.number == rec.0);
                            // Only records that mirrored a locator follow it.
                            if let (Some(o), Some(new)) =
                                (orig, fh.locators.iter().find(|l| l.number == rec.0))
                                && o.seeker == rec.1
                                && o.size == rec.2
                            {
                                rec.1 = new.seeker;
                                rec.2 = new.size;
                            }
                        }
                        second_at = Some(start);
                        out.extend_from_slice(&sh.write(version));
                    }
                }
                Region::Gap(bytes) => out.extend_from_slice(bytes),
            }
        }
        for l in &mut fh.locators {
            if let Some(&(a, s)) = locs.get(&l.number) {
                (l.seeker, l.size) = (a, s);
            }
        }
        fh.image_seeker = image_at;
        let state = (fh.locators.clone(), fh.image_seeker, second_at);
        if previous.as_ref() == Some(&state) {
            write_file_header(&mut out, version, &fh);
            return Ok(out);
        }
        previous = Some(state);
    }
    Err(Error::invalid("file layout", "addresses did not settle"))
}

/// Splits an R13 to R2000 `file` of the given `version` into its logical sections.
pub fn read(file: &[u8], version: Version) -> Result<Sections> {
    let fh = read_file_header(file)?;
    let layout = read_layout(file, version, &fh)?;
    let find = |n: u8, what: &'static str| {
        fh.locators
            .iter()
            .find(|l| l.number == n)
            .ok_or_else(|| Error::invalid(what, "missing section locator"))
            .and_then(|l| slice(file, l, what))
    };
    Ok(Sections {
        version,
        header: find(Locator::HEADER, "header section")?.to_vec(),
        classes: find(Locator::CLASSES, "classes section")?.to_vec(),
        handles: find(Locator::OBJECT_MAP, "object map")?.to_vec(),
        objects: file.to_vec(),
        info: fh.info,
        layout: super::Layout::R13(Box::new(layout)),
    })
}
