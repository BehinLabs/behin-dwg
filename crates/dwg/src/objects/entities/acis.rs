//! §20.4.41 REGION (37), 3DSOLID (38), BODY (39): ACIS modeller data.
//!
//! The SAT/SAB data is kept as opaque bytes. Version 1 stores it in counted
//! blocks; version 2 stores an ACIS file with no length, which ends at the
//! "End-of-ACIS-data" marker (binary SAB form, or text SAT form).

use crate::bits::{BitIo, HandleRef, Point3};
use crate::error::{Error, Result};
use crate::objects::Body;
use crate::objects::fields;
use crate::version::Version;

const SAB_END: &[u8] = b"End\x0E\x02of\x0E\x04ACIS\x0D\x04data";
const SAT_END: &[u8] = b"End-of-ACIS-data";
// ASM data (the modeller of newer AutoCAD) ends with its own name.
const SAB_END_ASM: &[u8] = b"End\x0E\x02of\x0E\x03ASM\x0D\x04data";
const SAT_END_ASM: &[u8] = b"End-of-ASM-data";

/// The modeller data in one of its two encodings.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct AcisData {
    pub unknown: bool,
    /// 1: counted blocks; 2: an ACIS file.
    pub version: i16,
    /// Version 1: the blocks as stored (each byte of SAT text is obfuscated, see
    /// the spec). Version 2: the single ACIS file.
    pub blocks: Vec<Vec<u8>>,
}

impl AcisData {
    /// The modeller data at the start of the unparsed body of an object of a
    /// type without a decoder (the surface types, before R2013), if present.
    pub fn from_rest(rest: &crate::bits::Rest, ctx: crate::bits::Ctx) -> Option<AcisData> {
        let bits = rest.data.bit_len();
        if bits < 8 {
            return None;
        }
        let r = crate::bits::BitReader::with_end(rest.data.as_bytes(), bits);
        let mut dec = crate::bits::Decoder::new(r, ctx);
        let mut d = None;
        io_opt_acis(&mut dec, &mut d).ok()?;
        d
    }

    fn io<S: BitIo>(&mut self, s: &mut S) -> Result<()> {
        s.b(&mut self.unknown)?;
        s.bs(&mut self.version)?;
        match self.version {
            1 => {
                if s.is_reading() {
                    self.blocks.clear();
                    loop {
                        let mut n = 0;
                        s.bl(&mut n)?;
                        if n <= 0 {
                            break;
                        }
                        let mut b = Vec::new();
                        s.bytes(&mut b, n as usize)?;
                        self.blocks.push(b);
                    }
                } else {
                    for b in &mut self.blocks {
                        let mut n = b.len() as i32;
                        s.bl(&mut n)?;
                        let len = b.len();
                        s.bytes(b, len)?;
                    }
                    s.bl(&mut 0)?;
                }
                Ok(())
            }
            2 => {
                if s.is_reading() {
                    let mut data = Vec::new();
                    loop {
                        let mut b = 0;
                        s.rc(&mut b)?;
                        data.push(b);
                        if [SAB_END, SAT_END, SAB_END_ASM, SAT_END_ASM]
                            .iter()
                            .any(|m| data.ends_with(m))
                        {
                            break;
                        }
                    }
                    self.blocks = vec![data];
                } else if let Some(data) = self.blocks.first_mut() {
                    let len = data.len();
                    s.bytes(data, len)?;
                }
                Ok(())
            }
            v => Err(Error::invalid("ACIS data", format!("unknown version {v}"))),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Transform {
    pub x_axis: Point3,
    pub y_axis: Point3,
    pub z_axis: Point3,
    pub translation: Point3,
    pub scale: f64,
    pub has_rotation: bool,
    pub has_reflection: bool,
    pub has_shear: bool,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Wire {
    pub wire_type: u8,
    pub selection_marker: i32,
    pub color: i16,
    pub acis_index: i32,
    pub points: Vec<Point3>,
    pub transform: Option<Transform>,
}

impl Wire {
    fn io<S: BitIo>(&mut self, s: &mut S) -> Result<()> {
        s.rc(&mut self.wire_type)?;
        s.bl(&mut self.selection_marker)?;
        s.bs(&mut self.color)?;
        s.bl(&mut self.acis_index)?;
        let n = fields::count_bl(s, self.points.len())?;
        fields::vec(s, n, &mut self.points, |s, p| s.bd3(p))?;
        let mut present = self.transform.is_some();
        s.b(&mut present)?;
        if present {
            let t = self.transform.get_or_insert_with(Default::default);
            s.bd3(&mut t.x_axis)?;
            s.bd3(&mut t.y_axis)?;
            s.bd3(&mut t.z_axis)?;
            s.bd3(&mut t.translation)?;
            s.bd(&mut t.scale)?;
            s.b(&mut t.has_rotation)?;
            s.b(&mut t.has_reflection)?;
            s.b(&mut t.has_shear)?;
        } else {
            self.transform = None;
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Silhouette {
    pub viewport_id: i32,
    pub target: Point3,
    pub direction: Point3,
    pub up: Point3,
    pub perspective: bool,
    pub wires: Vec<Wire>,
}

/// Wireframe data that accompanies the modeller data.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Wireframe {
    pub point: Option<Point3>,
    pub num_isolines: i32,
    pub isolines_present: bool,
    pub wires: Vec<Wire>,
    pub silhouettes: Vec<Silhouette>,
}

impl Wireframe {
    fn io<S: BitIo>(&mut self, s: &mut S) -> Result<()> {
        let mut has_point = self.point.is_some();
        s.b(&mut has_point)?;
        if has_point {
            s.bd3(self.point.get_or_insert_with(Default::default))?;
        } else {
            self.point = None;
        }
        s.bl(&mut self.num_isolines)?;
        s.b(&mut self.isolines_present)?;
        if self.isolines_present {
            let n = fields::count_bl(s, self.wires.len())?;
            fields::vec(s, n, &mut self.wires, |s, w| w.io(s))?;
        }
        // The silhouettes are stored even without isolines (R13 samples).
        {
            let n = fields::count_bl(s, self.silhouettes.len())?;
            fields::vec(s, n, &mut self.silhouettes, |s, sil| {
                s.bl(&mut sil.viewport_id)?;
                s.bd3(&mut sil.target)?;
                s.bd3(&mut sil.direction)?;
                s.bd3(&mut sil.up)?;
                s.b(&mut sil.perspective)?;
                let n = fields::count_bl(s, sil.wires.len())?;
                fields::vec(s, n, &mut sil.wires, |s, w| w.io(s))
            })?;
        }
        Ok(())
    }
}

/// REGION, 3DSOLID and BODY.
///
/// From R2013 the modeller data lives in the AcDsPrototype_1b section and the
/// in-stream layout is not described by the spec, so R2013+ bodies are kept
/// opaque in `r2013_data` / `r2013_handles`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Acis {
    pub r2013_data: crate::bits::BitWriter,
    pub r2013_handles: Vec<HandleRef>,
    /// `None` when the "ACIS empty" bit is set (e.g. data moved to the
    /// AcDsPrototype_1b section in R2013+).
    pub data: Option<AcisData>,
    pub wireframe: Option<Wireframe>,
    /// A second block of modeller data (normally absent).
    pub data2: Option<AcisData>,
    /// R2007+.
    pub unknown: i32,
    /// R2007+: `unknown` handles before the history (MATERIALs).
    pub extra_handles: Vec<HandleRef>,
    /// R2007+, 3DSOLID and BODY only (REGION has none, despite the spec).
    pub history: Option<HandleRef>,
    is_region: bool,
}

impl Acis {
    pub fn region() -> Self {
        Acis {
            is_region: true,
            ..Default::default()
        }
    }
}

fn io_opt_acis<S: BitIo>(s: &mut S, d: &mut Option<AcisData>) -> Result<()> {
    let mut empty = d.is_none();
    s.b(&mut empty)?;
    if empty {
        *d = None;
        Ok(())
    } else {
        d.get_or_insert_with(Default::default).io(s)
    }
}

impl Acis {
    pub fn is_region(&self) -> bool {
        self.is_region
    }
}

impl Body for Acis {
    fn io<S: BitIo>(&mut self, s: &mut S) -> Result<()> {
        if s.version() >= Version::R2013 {
            s.opaque_data(&mut self.r2013_data)?;
            return fields::handles_to_end(s, &mut self.r2013_handles);
        }
        io_opt_acis(s, &mut self.data)?;
        let mut wire = self.wireframe.is_some();
        s.b(&mut wire)?;
        if wire {
            self.wireframe.get_or_insert_with(Default::default).io(s)?;
        } else {
            self.wireframe = None;
        }
        io_opt_acis(s, &mut self.data2)?;
        if s.version() >= Version::R2007 {
            // The BL counts handles (materials of faces, seen in AutoCAD 2010
            // files) that come before the history handle.
            s.bl(&mut self.unknown)?;
            crate::objects::common::io_handles(
                s,
                self.unknown.clamp(0, 1 << 16),
                &mut self.extra_handles,
            )?;
            crate::objects::common::io_opt_handle(s, !self.is_region, &mut self.history)?;
        }
        Ok(())
    }
}
