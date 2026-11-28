//! Physical file containers. Each one turns a file into a [`Sections`]: the raw
//! bytes of each logical section, which the parsers in `crate::sections` and
//! `crate::objects` then interpret the same way for every version.

pub mod new;
pub mod r13;
pub mod r2004;
pub mod r2007;
pub mod second_header;

use crate::error::Result;
use crate::version::{Container, Version};

/// Fields of the fixed file header that matter beyond the container itself.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct FileInfo {
    /// Maintenance release version (byte 0x0B).
    pub maint_version: u8,
    /// Byte 0x0C (0, 1 or 3).
    pub zero_one_or_three: u8,
    /// Version of the application that wrote the file (byte 0x11).
    pub app_version: u8,
    /// Maintenance version of the application that wrote the file (byte 0x12).
    pub app_maint_version: u8,
    /// `DWGCODEPAGE` (0x13).
    pub codepage: u16,
}

/// The logical sections of a drawing, decoded from whichever container held them.
#[derive(Debug, Clone)]
pub struct Sections {
    /// Version of the file the sections came from.
    pub version: Version,
    /// The fixed file header fields kept for writing.
    pub info: FileInfo,
    /// `AcDb:Header`, starting at its sentinel.
    pub header: Vec<u8>,
    /// `AcDb:Classes`, starting at its sentinel.
    pub classes: Vec<u8>,
    /// `AcDb:Handles` (the object map).
    pub handles: Vec<u8>,
    /// The buffer that object-map locations index into. For R13–R15 this is the
    /// whole file, since locations are absolute file offsets.
    pub objects: Vec<u8>,
    /// Container-specific data needed to write the file back.
    pub layout: Layout,
}

/// Container-specific layout, kept for writing.
#[derive(Debug, Clone)]
pub enum Layout {
    /// Section-locator layout of R13 to R2000 files.
    R13(Box<r13::Layout>),
    /// Page and section-map layout of R2004, R2010, R2013 and R2018 files.
    R2004(Box<r2004::Container>),
    /// Page and section-map layout of R2007 files.
    R2007(Box<r2007::Container>),
}

/// Split a file into its logical sections.
pub fn read(file: &[u8]) -> Result<Sections> {
    let version = Version::detect(file)?;
    match version.container() {
        Container::R13 => r13::read(file, version),
        Container::R2004 => r2004::read(file, version),
        Container::R2007 => r2007::read(file, version),
    }
}
