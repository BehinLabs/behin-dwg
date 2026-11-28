//! `AcDb:Classes` (§10, §5.8): the custom classes that object types ≥ 500 refer to.

use super::framed::{self, Frame, Sentinels};
use crate::bits::{BitIo, Ctx, Rest};
use crate::container::FileInfo;
use crate::error::Result;
use crate::text::Codepage;
use crate::version::Version;

const SENTINELS: Sentinels = Sentinels {
    start: [
        0x8D, 0xA1, 0xC4, 0xB8, 0xC4, 0xA9, 0xF8, 0xC5, 0xC0, 0xDC, 0xF4, 0x5F, 0xE7, 0xCF, 0xB6,
        0x8A,
    ],
    end: [
        0x72, 0x5E, 0x3B, 0x47, 0x3B, 0x56, 0x07, 0x3A, 0x3F, 0x23, 0x0B, 0xA0, 0x18, 0x30, 0x49,
        0x75,
    ],
    what: "classes section",
};

/// One class definition.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Class {
    /// Class number (≥ 500); objects of this class have this type code.
    pub number: i16,
    /// R13: version; R14+: proxy capability flags.
    pub proxy_flags: i16,
    /// Application that defined the class (`APPNAME`).
    pub app_name: String,
    /// C++ class name (`CPLUSPLUSCLASSNAME`).
    pub cpp_class_name: String,
    /// Name of the DXF record for the class (`DXFRECORDNAME`).
    pub dxf_name: String,
    /// Zombie flag: true if the class was loaded without its defining application (DXF 280 is its negation).
    pub was_zombie: bool,
    /// 0x1F2 for entity classes, 0x1F3 for object classes.
    pub item_class_id: i16,
    /// R2004+: number of objects of this class in the drawing (DXF 91).
    pub instance_count: i32,
    /// R2004+. A bit long: a value over 255 (the maintenance version of
    /// `ACDB_MLEADERSTYLE_CLASS` in some AutoCAD files is 427) takes the
    /// 32-bit form, which a bit short would misread.
    pub dwg_version: i32,
    /// R2004+, a bit long like [`Class::dwg_version`].
    pub maint_version: i32,
    /// R2004+: two unknown longs (normally 0).
    pub unknown: [i32; 2],
}

impl Class {
    /// `item_class_id` of an entity class.
    pub const ENTITY: i16 = 0x1F2;
    /// `item_class_id` of a non-entity object class.
    pub const OBJECT: i16 = 0x1F3;

    /// True when `item_class_id` marks an entity class.
    pub fn is_entity(&self) -> bool {
        self.item_class_id == Self::ENTITY
    }

    fn io<S: BitIo>(&mut self, s: &mut S) -> Result<()> {
        s.bs(&mut self.number)?;
        s.bs(&mut self.proxy_flags)?;
        s.tv(&mut self.app_name)?;
        s.tv(&mut self.cpp_class_name)?;
        s.tv(&mut self.dxf_name)?;
        s.b(&mut self.was_zombie)?;
        s.bs(&mut self.item_class_id)?;
        if s.version() >= Version::R2004 {
            s.bl(&mut self.instance_count)?;
            s.bl(&mut self.dwg_version)?;
            s.bl(&mut self.maint_version)?;
            s.bl(&mut self.unknown[0])?;
            s.bl(&mut self.unknown[1])?;
        }
        Ok(())
    }
}

/// The `AcDb:Classes` section (§10): the custom classes referred to by object types of 500 and above.
#[derive(Debug, Clone, PartialEq)]
pub struct Classes {
    /// The class definitions in file order.
    pub classes: Vec<Class>,
    /// R2004+: maximum class number.
    pub max_class_number: i16,
    /// R2004+: two bytes (0x00) and a bit (true) after the maximum class number.
    pub r2004_marker: (u8, u8, bool),
    /// Framing values kept for writing the section back.
    pub frame: Frame,
    /// Bits left in each stream after the last class (padding), kept verbatim.
    pub rest: Rest,
    /// Whether `T` strings were NUL-terminated (see [`Ctx::t_nul`]).
    pub t_nul: bool,
}

impl Default for Classes {
    fn default() -> Self {
        Classes {
            classes: Vec::new(),
            max_class_number: 0,
            r2004_marker: (0, 0, true),
            frame: Frame::default(),
            rest: Rest::default(),
            t_nul: true,
        }
    }
}

impl Classes {
    /// The class for an object type code ≥ 500.
    pub fn by_type(&self, object_type: u16) -> Option<&Class> {
        self.classes.iter().find(|c| c.number as u16 == object_type)
    }

    fn io_prefix<S: BitIo>(&mut self, s: &mut S) -> Result<()> {
        if s.version() >= Version::R2004 {
            s.bs(&mut self.max_class_number)?;
            s.rc(&mut self.r2004_marker.0)?;
            s.rc(&mut self.r2004_marker.1)?;
            s.b(&mut self.r2004_marker.2)?;
        }
        Ok(())
    }

    /// Parses the class section (starting at its sentinel) of a file of `version`.
    pub fn read(section: &[u8], version: Version, info: &FileInfo) -> Result<Classes> {
        let ctx = Ctx::new(version).with_codepage(Codepage(info.codepage));
        let (mut dec, frame) = framed::open(section, &SENTINELS, ctx, info)?;
        let mut out = Classes {
            frame,
            ..Classes::default()
        };
        out.io_prefix(&mut dec)?;
        // "We read sets of these until we exhaust the data": anything shorter than a
        // byte is padding.
        while dec.data.remaining_bits() >= 8 {
            let mut c = Class::default();
            c.io(&mut dec)?;
            out.classes.push(c);
        }
        dec.rest(&mut out.rest)?;
        out.t_nul = dec.t_nul_seen.unwrap_or(true);
        Ok(out)
    }

    /// Serialises the class section, sentinels and CRC included; the inverse of [`Classes::read`].
    pub fn write(&self, version: Version, info: &FileInfo) -> Result<Vec<u8>> {
        let ctx = Ctx::new(version)
            .with_codepage(Codepage(info.codepage))
            .with_t_nul(self.t_nul);
        let mut enc = framed::encoder(ctx);
        let mut this = self.clone();
        this.io_prefix(&mut enc)?;
        for c in &mut this.classes {
            c.io(&mut enc)?;
        }
        enc.rest(&mut this.rest)?;
        Ok(framed::finish(enc, &SENTINELS, info, &self.frame))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// AutoCAD writes `ACDB_MLEADERSTYLE_CLASS` with a maintenance version of
    /// 427: the 32-bit bit-long form, which must not be read as a bit short.
    #[test]
    fn versions_over_255_round_trip() {
        let info = FileInfo::default();
        for version in [Version::R2004, Version::R2010, Version::R2018] {
            let mut c = Classes::default();
            for (n, maint) in [(500i16, 0), (505, 427), (506, 70_000)] {
                c.classes.push(Class {
                    number: n,
                    proxy_flags: 4095,
                    app_name: "ACDB_MLEADERSTYLE_CLASS".into(),
                    cpp_class_name: "AcDbMLeaderStyle".into(),
                    dxf_name: "MLEADERSTYLE".into(),
                    item_class_id: Class::OBJECT,
                    instance_count: 1,
                    dwg_version: 33,
                    maint_version: maint,
                    ..Class::default()
                });
            }
            let bytes = c.write(version, &info).unwrap();
            let back = Classes::read(&bytes, version, &info).unwrap();
            assert_eq!(back.classes, c.classes, "{version:?}");
        }
    }
}
