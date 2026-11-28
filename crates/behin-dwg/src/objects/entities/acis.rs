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
    /// A bit of unknown meaning, kept for round trips.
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

/// A 3D transform stored with a wire: three axis vectors, a translation and a uniform scale.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Transform {
    /// Image of the X axis (first column of the rotation part).
    pub x_axis: Point3,
    /// Image of the Y axis.
    pub y_axis: Point3,
    /// Image of the Z axis.
    pub z_axis: Point3,
    /// Translation applied after the rotation and scale.
    pub translation: Point3,
    /// Uniform scale factor.
    pub scale: f64,
    /// The transform includes a rotation.
    pub has_rotation: bool,
    /// The transform includes a reflection.
    pub has_reflection: bool,
    /// The transform includes a shear.
    pub has_shear: bool,
}

/// One wireframe polyline of a body (an isoline or a silhouette edge).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Wire {
    /// Wire type byte as stored.
    pub wire_type: u8,
    /// Selection marker of the wire, tying it to a face or edge of the body.
    pub selection_marker: i32,
    /// Colour index of the wire.
    pub color: i16,
    /// Index of the wire's source in the modeller data.
    pub acis_index: i32,
    /// Vertices of the wire polyline.
    pub points: Vec<Point3>,
    /// Transform of the wire, when stored.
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

/// The silhouette wires of a body as seen from one viewport.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Silhouette {
    /// Identifier of the viewport the silhouette belongs to.
    pub viewport_id: i32,
    /// Target point of the view.
    pub target: Point3,
    /// View direction.
    pub direction: Point3,
    /// Up vector of the view.
    pub up: Point3,
    /// The view is a perspective projection.
    pub perspective: bool,
    /// Silhouette wires.
    pub wires: Vec<Wire>,
}

/// Wireframe data that accompanies the modeller data.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Wireframe {
    /// Reference point of the wireframe, when stored.
    pub point: Option<Point3>,
    /// Number of isolines (the ISOLINES setting at creation).
    pub num_isolines: i32,
    /// The isoline wires are stored in `wires`.
    pub isolines_present: bool,
    /// Isoline wires of the body.
    pub wires: Vec<Wire>,
    /// Per-viewport silhouette wires.
    pub silhouettes: Vec<Silhouette>,
}

impl Wireframe {
    /// The R2013+ form: as before R2013, but each silhouette starts with a
    /// bit (0 in the samples) and has a bit for whether wires follow. Some
    /// bodies have a silhouette that starts otherwise (3 bits before the
    /// target, no viewport id); those do not decode.
    fn io_r2013<S: BitIo>(&mut self, s: &mut S) -> Result<()> {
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
        let n = fields::count_bl(s, self.silhouettes.len())?;
        fields::vec(s, n, &mut self.silhouettes, |s, sil| {
            let mut lead = false;
            s.b(&mut lead)?;
            if lead {
                return Err(Error::invalid("silhouette", "leading bit set"));
            }
            s.bl(&mut sil.viewport_id)?;
            s.bd3(&mut sil.target)?;
            s.bd3(&mut sil.direction)?;
            s.bd3(&mut sil.up)?;
            s.b(&mut sil.perspective)?;
            let mut has_wires = !sil.wires.is_empty();
            s.b(&mut has_wires)?;
            if has_wires {
                let n = fields::count_bl(s, sil.wires.len())?;
                fields::vec(s, n, &mut sil.wires, |s, w| w.io(s))?;
            } else {
                sil.wires.clear();
            }
            Ok(())
        })
    }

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

/// The R2013+ revision GUID of a body (RL, RS, RS and 8 bytes, stored as BL,
/// BS, BS and raw bytes after a flag). With the flag clear it is stored as
/// zeros.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct RevisionGuid {
    /// First 32 bits of the GUID.
    pub data1: i32,
    /// Next 16 bits of the GUID.
    pub data2: i16,
    /// Next 16 bits of the GUID.
    pub data3: i16,
    /// Last 8 bytes of the GUID.
    pub data4: [u8; 8],
}

/// REGION, 3DSOLID and BODY.
///
/// From R2013 the modeller data lives in the AcDsPrototype_1b section and the
/// in-stream layout is not described by the spec. R2013+ bodies are kept in
/// `r2013_data` / `r2013_handles`, which are what is written; on reading they
/// are also decoded into the fields below (see [`Acis::decode_r2013`]).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Acis {
    /// R2013+: the raw in-stream data, written back as it was when set.
    pub r2013_data: crate::bits::BitWriter,
    /// R2013+: the raw in-stream handles (face materials, then the history), written back as they
    /// were when set.
    pub r2013_handles: Vec<HandleRef>,
    /// `None` when the "ACIS empty" bit is set (e.g. data moved to the
    /// AcDsPrototype_1b section in R2013+).
    pub data: Option<AcisData>,
    /// Wireframe (isolines and silhouettes) stored with the body; `None` when absent.
    pub wireframe: Option<Wireframe>,
    /// A second block of modeller data (normally absent).
    pub data2: Option<AcisData>,
    /// R2007+.
    pub unknown: i32,
    /// R2007+: `unknown` handles before the history (MATERIALs).
    pub extra_handles: Vec<HandleRef>,
    /// R2007+, 3DSOLID and BODY only (REGION has none, despite the spec).
    pub history: Option<HandleRef>,
    /// R2013+: two numbers per face material (the first is the material's
    /// handle value; the handles are in `r2013_handles`).
    pub materials: Vec<(i32, i32)>,
    /// R2013+.
    pub revision_flag: bool,
    /// R2013+: the body's revision GUID (zeros when `revision_flag` is clear).
    pub revision: RevisionGuid,
    /// R2013+: a BL after the revision GUID (0 in every sample).
    pub r2013_end: i32,
    is_region: bool,
    /// The body of a surface type, which has no history handle.
    is_surface: bool,
    /// A BODY, which has no history handle from R2013 (none of the 66
    /// R2013+ BODYs in the samples has one).
    is_body: bool,
}

impl Acis {
    /// An empty REGION body.
    pub fn region() -> Self {
        Acis {
            is_region: true,
            ..Default::default()
        }
    }

    /// The body of a 3DSOLID or a BODY (by DWG/DXF type name).
    pub fn for_type(type_name: &str) -> Self {
        Acis {
            is_body: type_name == "BODY",
            ..Default::default()
        }
    }

    /// Whether the R2013+ in-stream handles end with a history handle: only
    /// a 3DSOLID's do.
    fn has_r2013_history(&self) -> bool {
        !self.is_region && !self.is_surface && !self.is_body
    }
}

pub(super) fn io_opt_acis<S: BitIo>(s: &mut S, d: &mut Option<AcisData>) -> Result<()> {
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
    /// Whether this body is a REGION (which has no history handle).
    pub fn is_region(&self) -> bool {
        self.is_region
    }

    /// Decodes the R2013+ in-stream data into the fields: modeller data
    /// (normally empty), wireframe (no presence bit, unlike before R2013), a
    /// second modeller block, the face materials, the revision GUID and a
    /// BL. Returns how many bits follow (the data of a surface type), or
    /// `None` when the data does not have this layout, or bits follow and
    /// `exact` is set; the fields are then left as they were.
    pub fn decode_r2013(&mut self, version: Version, exact: bool) -> Option<u64> {
        let bits = self.r2013_data.bit_len();
        let r = crate::bits::BitReader::with_end(self.r2013_data.as_bytes(), bits);
        let mut s = crate::bits::Decoder::new(r, crate::bits::Ctx::new(version));
        let mut d = Acis {
            is_region: self.is_region,
            is_surface: self.is_surface,
            ..Default::default()
        };
        let mut wire = Wireframe::default();
        (|| -> Result<()> {
            io_opt_acis(&mut s, &mut d.data)?;
            wire.io_r2013(&mut s)?;
            io_opt_acis(&mut s, &mut d.data2)?;
            let n = fields::count_bl(&mut s, 0)?;
            for _ in 0..n {
                let (mut a, mut b) = (0, 0);
                s.bl(&mut a)?;
                s.bl(&mut b)?;
                d.materials.push((a, b));
            }
            s.b(&mut d.revision_flag)?;
            let g = &mut d.revision;
            s.bl(&mut g.data1)?;
            s.bs(&mut g.data2)?;
            s.bs(&mut g.data3)?;
            let mut b = Vec::new();
            s.bytes(&mut b, 8)?;
            g.data4.copy_from_slice(&b);
            s.bl(&mut d.r2013_end)
        })()
        .ok()?;
        let left = s.data.remaining_bits();
        if exact && left != 0 {
            return None;
        }
        self.data = d.data;
        self.wireframe = Some(wire);
        self.data2 = d.data2;
        self.materials = d.materials;
        self.revision_flag = d.revision_flag;
        self.revision = d.revision;
        self.r2013_end = d.r2013_end;
        Some(left)
    }
}

impl Acis {
    /// Whether the R2013+ in-stream data is written from the fields: a body
    /// with no stream of its own (one made from DXF), whose modeller data
    /// goes to the DataStorage section.
    fn writes_r2013_fields<S: BitIo>(&self, s: &S) -> bool {
        !s.is_reading() && self.r2013_data.bit_len() == 0
    }

    /// The R2013+ in-stream data from the fields (the layout
    /// [`Acis::decode_r2013`] reads). The modeller data is written empty: the
    /// SAB is in the DataStorage section. The second block is written as it
    /// is (some surfaces carry an inline SAB there). A body without a
    /// wireframe gets AutoCAD's default of 4 isolines.
    fn write_r2013_fields<S: BitIo>(&mut self, s: &mut S) -> Result<()> {
        let mut empty = true;
        s.b(&mut empty)?;
        self.wireframe
            .get_or_insert_with(|| Wireframe {
                num_isolines: 4,
                ..Default::default()
            })
            .io_r2013(s)?;
        io_opt_acis(s, &mut self.data2)?;
        let mut n = i32::try_from(self.materials.len())
            .map_err(|_| Error::invalid("ACIS materials", "too many"))?;
        s.bl(&mut n)?;
        for (a, b) in &mut self.materials {
            s.bl(a)?;
            s.bl(b)?;
        }
        s.b(&mut self.revision_flag)?;
        let g = &mut self.revision;
        s.bl(&mut g.data1)?;
        s.bs(&mut g.data2)?;
        s.bs(&mut g.data3)?;
        let mut b = g.data4.to_vec();
        s.bytes(&mut b, 8)?;
        s.bl(&mut self.r2013_end)
    }

    /// After [`Acis::decode_r2013`] on reading: makes the decoded fields the
    /// body's source when they hold everything the stream had, so edits to
    /// them are written. That is when the modeller data is not in the stream
    /// (it is in the DataStorage section) and the handles are the ones the
    /// layout has: the face materials, then the history of a 3DSOLID.
    /// The raw stream and handles are then dropped; otherwise they are kept
    /// and written as they were. Returns whether the fields were adopted.
    fn adopt_r2013_fields(&mut self) -> bool {
        let materials = self.materials.len();
        let has_history = self.has_r2013_history();
        if self.data.is_some() || self.r2013_handles.len() != materials + usize::from(has_history) {
            return false;
        }
        let mut handles = std::mem::take(&mut self.r2013_handles);
        self.history = has_history.then(|| handles.pop()).flatten();
        self.extra_handles = handles;
        self.r2013_data = crate::bits::BitWriter::new();
        true
    }

    /// The R2013+ handles written from the fields: the face materials
    /// (`extra_handles`), then the history of a 3DSOLID (null when there is
    /// none).
    fn write_r2013_handles<S: BitIo>(&mut self, s: &mut S) -> Result<()> {
        let n = i32::try_from(self.extra_handles.len())
            .map_err(|_| Error::invalid("ACIS material handles", "too many"))?;
        crate::objects::common::io_handles(s, n, &mut self.extra_handles)?;
        let mut history = self.history;
        crate::objects::common::io_opt_handle(s, self.has_r2013_history(), &mut history)
    }
}

impl Body for Acis {
    fn io<S: BitIo>(&mut self, s: &mut S) -> Result<()> {
        if s.version() >= Version::R2013 {
            if self.writes_r2013_fields(s) {
                self.write_r2013_fields(s)?;
                return self.write_r2013_handles(s);
            }
            s.opaque_data(&mut self.r2013_data)?;
            let decoded = s.is_reading() && self.decode_r2013(s.version(), true).is_some();
            fields::handles_to_end(s, &mut self.r2013_handles)?;
            if decoded {
                self.adopt_r2013_fields();
            }
            return Ok(());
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
            crate::objects::common::io_opt_handle(
                s,
                !self.is_region && !self.is_surface,
                &mut self.history,
            )?;
        }
        Ok(())
    }
}

/// SURFACE and the procedural surface types (EXTRUDEDSURFACE, LOFTEDSURFACE,
/// REVOLVEDSURFACE, SWEPTSURFACE, PLANESURFACE, NURBSURFACE), which the spec
/// does not describe: a body laid out as for 3DSOLID but without a history
/// handle, then the AcDbSurface isolines. A procedural type's own data (its
/// profile and the extrusion, revolution, ... parameters) follows and is kept
/// undecoded in `extra`.
///
/// From R2013 the whole stream is read into `body.r2013_data`; the isolines
/// and `extra` are decoded from it.
///
/// EXTRUDEDSURFACE and REVOLVEDSURFACE data is decoded into `procedural`
/// (and `extra` is then empty); other types, and data that does not have
/// the known layout, stay in `extra`.
#[derive(Debug, Clone, PartialEq)]
pub struct Surface {
    /// The modeller body, laid out as for 3DSOLID but without a history handle.
    pub body: Acis,
    /// Number of isolines in the U direction.
    pub u_isolines: i16,
    /// Number of isolines in the V direction.
    pub v_isolines: i16,
    /// The undecoded rest of a procedural surface's data.
    pub extra: crate::bits::BitWriter,
    /// The decoded procedural data of an extruded or revolved surface.
    pub procedural: Option<super::Procedural>,
    kind: super::ProceduralKind,
}

impl Default for Surface {
    fn default() -> Self {
        Surface {
            body: Acis {
                is_surface: true,
                ..Default::default()
            },
            u_isolines: 0,
            v_isolines: 0,
            extra: Default::default(),
            procedural: None,
            kind: Default::default(),
        }
    }
}

impl Surface {
    /// A surface of a DWG/DXF type name (SURFACE, EXTRUDEDSURFACE, ...).
    pub fn for_type(type_name: &str) -> Self {
        Surface {
            kind: super::ProceduralKind::of(type_name),
            ..Default::default()
        }
    }

    /// After reading `extra`: decodes it into `procedural` when this type has
    /// a decoder and the bits have its layout.
    fn decode_procedural(&mut self, version: Version) {
        if let Some(p) = super::Procedural::decode(self.kind, &self.extra, version) {
            self.procedural = Some(p);
            self.extra = crate::bits::BitWriter::new();
        }
    }

    /// The data after the isolines: the decoded procedural data, or `extra`.
    fn io_tail<S: BitIo>(&mut self, s: &mut S) -> Result<()> {
        if s.is_reading() {
            s.opaque_data(&mut self.extra)?;
            self.decode_procedural(s.version());
            return Ok(());
        }
        match &mut self.procedural {
            Some(p) => p.write(s),
            None => s.opaque_data(&mut self.extra),
        }
    }

    /// The isolines and `extra` from the R2013+ stream, after the body.
    fn decode_r2013(&mut self, version: Version) -> Option<()> {
        let left = self.body.decode_r2013(version, false)?;
        let data = &self.body.r2013_data;
        let mut r = crate::bits::BitReader::with_end(data.as_bytes(), data.bit_len());
        r.take_bits(data.bit_len() - left).ok()?;
        let mut s = crate::bits::Decoder::new(r, crate::bits::Ctx::new(version));
        s.bs(&mut self.u_isolines).ok()?;
        s.bs(&mut self.v_isolines).ok()?;
        s.opaque_data(&mut self.extra).ok()
    }
}

impl Body for Surface {
    fn io<S: BitIo>(&mut self, s: &mut S) -> Result<()> {
        if s.version() >= Version::R2013 && self.body.writes_r2013_fields(s) {
            self.body.write_r2013_fields(s)?;
            s.bs(&mut self.u_isolines)?;
            s.bs(&mut self.v_isolines)?;
            self.io_tail(s)?;
            return self.body.write_r2013_handles(s);
        }
        self.body.io(s)?;
        if s.version() >= Version::R2013 {
            if s.is_reading() && self.decode_r2013(s.version()).is_some() {
                self.decode_procedural(s.version());
                self.body.adopt_r2013_fields();
            }
            return Ok(());
        }
        s.bs(&mut self.u_isolines)?;
        s.bs(&mut self.v_isolines)?;
        self.io_tail(s)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bits::{BitReader, BitWriter};

    // The in-stream data after the common entity data, from an R2018 drawing
    // of a truck: a REGION and a SURFACE (a tyre, wireframe of 8 wires).
    const REGION: (&[u8], u64) = (
        include_bytes!("../../../tests/data/r2018_region_body.bin"),
        355,
    );
    const SURFACE: (&[u8], u64) = (
        include_bytes!("../../../tests/data/r2018_surface_body.bin"),
        5911,
    );

    fn bits((bytes, n): (&[u8], u64)) -> BitWriter {
        BitReader::with_end(bytes, n).take_bits(n).unwrap()
    }

    #[test]
    fn r2013_region_body_decodes_to_the_end() {
        let mut a = Acis::region();
        a.r2013_data = bits(REGION);
        assert_eq!(a.decode_r2013(Version::R2018, true), Some(0));
        assert!(a.data.is_none() && a.data2.is_none());
        let w = a.wireframe.as_ref().unwrap();
        let p = w.point.unwrap();
        assert!((p.x - 963.6125).abs() < 1e-6 && (p.z - 528.6375).abs() < 1e-6);
        assert_eq!(w.num_isolines, 4);
        assert!(w.wires.is_empty() && w.silhouettes.is_empty());
        assert!(a.materials.is_empty());
        assert!(a.revision_flag);
        assert_eq!(a.r2013_end, 0);
    }

    /// A body with no stream of its own (one made from DXF) is written from
    /// its fields: the fields decoded from AutoCAD's streams give the same
    /// bits back, handles apart.
    #[test]
    fn r2013_fields_encode_to_the_stream_they_came_from() {
        use crate::bits::{Ctx, Encoder};
        let ctx = Ctx::new(Version::R2018);

        let mut a = Acis::region();
        a.r2013_data = bits(REGION);
        a.decode_r2013(Version::R2018, true).unwrap();
        a.r2013_data = BitWriter::new();
        let mut enc = Encoder::split(ctx);
        a.io(&mut enc).unwrap();
        assert_eq!(enc.data, bits(REGION));
        // A REGION has no history handle.
        assert_eq!(enc.handles.unwrap().bit_len(), 0);

        let mut s = Surface::default();
        s.body.r2013_data = bits(SURFACE);
        s.decode_r2013(Version::R2018).unwrap();
        s.body.r2013_data = BitWriter::new();
        let mut enc = Encoder::split(ctx);
        s.io(&mut enc).unwrap();
        assert_eq!(enc.data, bits(SURFACE));
    }

    /// A 3DSOLID from DXF: no wireframe, no materials; it reads back with
    /// AutoCAD's default of 4 isolines and a null history handle.
    #[test]
    fn r2013_solid_from_dxf_reads_back() {
        use crate::bits::{Ctx, Decoder, Encoder};
        let ctx = Ctx::new(Version::R2018);
        let mut a = Acis {
            data: Some(AcisData {
                unknown: false,
                version: 2,
                blocks: vec![b"ACIS BinaryFile".to_vec()],
            }),
            ..Default::default()
        };
        let mut enc = Encoder::split(ctx);
        a.io(&mut enc).unwrap();
        let mut back = Acis {
            r2013_data: enc.data,
            ..Default::default()
        };
        assert_eq!(back.decode_r2013(Version::R2018, true), Some(0));
        assert!(back.data.is_none() && back.data2.is_none());
        let w = back.wireframe.unwrap();
        assert_eq!((w.num_isolines, w.point), (4, None));
        assert!(w.wires.is_empty() && w.silhouettes.is_empty());
        let handles = enc.handles.unwrap();
        let r = BitReader::with_end(handles.as_bytes(), handles.bit_len());
        let mut dec = Decoder::new(r, ctx);
        let mut h = crate::bits::HandleRef::default();
        crate::bits::BitIo::handle(&mut dec, &mut h).unwrap();
        assert_eq!(h.value, 0);
    }

    /// Some R2013+ surfaces keep an inline SAB in the second block (121
    /// SURFACEs of one sample drawing); written from the fields, it stays.
    #[test]
    fn r2013_second_block_is_written_from_the_fields() {
        use crate::bits::{Ctx, Encoder};
        let ctx = Ctx::new(Version::R2018);
        let block = AcisData {
            unknown: false,
            version: 2,
            blocks: vec![[&b"ACIS BinaryFile second block"[..], SAB_END_ASM].concat()],
        };
        let mut s = Surface {
            u_isolines: 2,
            v_isolines: 3,
            ..Default::default()
        };
        s.body.data2 = Some(block.clone());
        let mut enc = Encoder::split(ctx);
        s.io(&mut enc).unwrap();
        let mut back = Surface::default();
        back.body.r2013_data = enc.data;
        back.decode_r2013(Version::R2018).unwrap();
        assert_eq!(back.body.data2, Some(block));
        assert_eq!((back.u_isolines, back.v_isolines), (2, 3));
    }

    /// Writes `a` at R2018 (data and handle streams) and reads it back as
    /// a body of `type_name`.
    fn reread(mut a: Acis, type_name: &str) -> Acis {
        use crate::bits::{Ctx, Decoder, Encoder};
        let ctx = Ctx::new(Version::R2018);
        let mut enc = Encoder::split(ctx);
        a.io(&mut enc).unwrap();
        let handles = enc.handles.unwrap();
        let data = BitReader::with_end(enc.data.as_bytes(), enc.data.bit_len());
        let h = BitReader::with_end(handles.as_bytes(), handles.bit_len());
        let mut dec = Decoder::split(data, None, Some(h), ctx);
        let mut back = match type_name {
            "REGION" => Acis::region(),
            t => Acis::for_type(t),
        };
        back.io(&mut dec).unwrap();
        back
    }

    /// An R2013+ body read from a DWG takes its decoded fields as its source
    /// (no raw stream kept), with its history handle; written again, it gives
    /// the same body.
    #[test]
    fn a_decoded_r2013_solid_keeps_its_fields_and_history() {
        let history = HandleRef::new(HandleRef::HARD_POINTER, 0x2A);
        let a = Acis {
            wireframe: Some(Wireframe {
                num_isolines: 4,
                ..Default::default()
            }),
            history: Some(history),
            revision_flag: true,
            ..Default::default()
        };
        let back = reread(a.clone(), "3DSOLID");
        assert_eq!(back.r2013_data.bit_len(), 0, "the fields are the source");
        assert!(back.r2013_handles.is_empty());
        assert_eq!(back.history, Some(history));
        assert!(back.revision_flag);
        assert_eq!(reread(back.clone(), "3DSOLID"), back);
    }

    /// An R2013+ BODY has no history handle (none of the 66 in the samples).
    #[test]
    fn an_r2013_body_has_no_history_handle() {
        let a = Acis::for_type("BODY");
        let back = reread(a, "BODY");
        assert_eq!(back.r2013_data.bit_len(), 0);
        assert!(back.history.is_none() && back.r2013_handles.is_empty());
    }

    /// A stream that does not decode to its last bit stays raw and is
    /// written as it was.
    #[test]
    fn an_undecoded_r2013_stream_stays_raw() {
        let mut raw = bits(REGION);
        raw.b(true);
        let a = Acis {
            r2013_data: raw.clone(),
            ..Acis::region()
        };
        let mut back = Acis::region();
        back.r2013_data = raw.clone();
        assert_eq!(back.decode_r2013(Version::R2018, true), None);
        let back = reread(a, "REGION");
        assert_eq!(back.r2013_data, raw);
    }

    #[test]
    fn r2013_surface_has_isolines_after_the_body() {
        let mut s = Surface::default();
        s.body.r2013_data = bits(SURFACE);
        // The body alone leaves the AcDbSurface data.
        assert_eq!(s.body.clone().decode_r2013(Version::R2018, true), None);
        s.decode_r2013(Version::R2018).unwrap();
        assert_eq!((s.u_isolines, s.v_isolines), (6, 6));
        assert_eq!(s.extra.bit_len(), 0);
        let w = s.body.wireframe.as_ref().unwrap();
        assert_eq!(w.num_isolines, 12);
        assert_eq!(w.wires.len(), 8);
        assert!(w.wires.iter().all(|x| x.points.len() == 3 && x.color == 7));
    }
}
