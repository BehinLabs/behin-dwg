//! R13–R15 container (§3): a flat file whose sections are found through the
//! section-locator records at 0x15.

use super::{FileInfo, Sections};
use crate::bits::BitReader;
use crate::checksum::crc8;
use crate::error::{Error, Result};
use crate::version::Version;

/// Follows the file-header CRC (§3.2.6).
pub const FILE_HEADER_END_SENTINEL: [u8; 16] = [
    0x95, 0xA0, 0x4E, 0x28, 0x99, 0x82, 0x1A, 0xE5, 0x5E, 0x41, 0xE0, 0x5F, 0x9D, 0x3A, 0x4D, 0x00,
];

/// One section-locator record: `recno | seeker | size`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Locator {
    pub number: u8,
    pub seeker: u32,
    pub size: u32,
}

impl Locator {
    pub const HEADER: u8 = 0;
    pub const CLASSES: u8 = 1;
    pub const OBJECT_MAP: u8 = 2;
    pub const UNKNOWN_3: u8 = 3;
    pub const MEASUREMENT: u8 = 4;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileHeader {
    pub info: FileInfo,
    /// Bytes 0x06..0x0B (normally zero).
    pub reserved: [u8; 5],
    /// Image seeker (0x0D).
    pub image_seeker: u32,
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

pub fn read(file: &[u8], version: Version) -> Result<Sections> {
    let fh = read_file_header(file)?;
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
    })
}
