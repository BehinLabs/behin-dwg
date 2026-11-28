//! The own data of the procedural surfaces EXTRUDEDSURFACE and
//! REVOLVEDSURFACE, which the spec does not describe. It follows the
//! AcDbSurface isolines (see [`super::Surface`]); the layouts were matched
//! against the DXF the ODA writes for the same objects (ERRATA.md,
//! "Procedural surfaces").
//!
//! The surface keeps the entity it was made from (its profile) in that
//! entity's own form: the type code, then either the entity's data stream
//! (an arc, a circle, a line, ...) or, for a polyline, a modeller body.

use crate::bits::{BitIo, BitWriter, Point3};
use crate::error::{Error, Result};

/// A 4×4 matrix, row by row.
pub type Matrix = [f64; 16];

/// The entity a procedural surface was made from.
#[derive(Debug, Clone, PartialEq)]
pub struct Profile {
    /// The entity's DWG type code (17 ARC, 16 POLYLINE_3D, 77 LWPOLYLINE, ...).
    pub type_code: i32,
    /// The profile's data in the form its `type_code` calls for.
    pub data: ProfileData,
}

/// The data of a procedural surface profile in one of its two stored forms.
#[derive(Debug, Clone, PartialEq)]
pub enum ProfileData {
    /// The entity's data stream as DWG stores it (DXF: `90` bit count, `310`).
    Entity(BitWriter),
    /// A modeller body, for profiles made of several entities (polylines).
    Acis(super::AcisData),
}

/// AcDbExtrudedSurface (DXF group codes in brackets).
#[derive(Debug, Clone, PartialEq)]
pub struct ExtrudedSurface {
    /// Draft angle in radians (DXF group 42).
    pub draft_angle: f64, // 42
    /// Draft start distance (DXF group 43).
    pub draft_start_distance: f64, // 43
    /// Draft end distance (DXF group 44).
    pub draft_end_distance: f64, // 44
    /// Twist angle in radians (DXF group 45).
    pub twist_angle: f64, // 45
    /// Scale factor along the sweep (DXF group 48).
    pub scale_factor: f64, // 48
    /// Alignment angle in radians (DXF group 49).
    pub align_angle: f64, // 49
    /// The result is a solid (DXF group 290).
    pub solid: bool, // 290
    /// Sweep alignment option (DXF group 70).
    pub sweep_alignment: i16, // 70
    /// DXF 71; not in the DXF reference (1 in every sample).
    pub unknown_71: i16,
    /// Align the profile at the start of the path (DXF group 292).
    pub align_start: bool, // 292
    /// Bank the profile along a 3D path (DXF group 293).
    pub bank: bool, // 293
    /// A base point has been set (DXF group 294).
    pub base_point_set: bool, // 294
    /// The sweep entity transform has been computed (DXF group 295).
    pub sweep_transform_computed: bool, // 295
    /// The path entity transform has been computed (DXF group 296).
    pub path_transform_computed: bool, // 296
    /// Reference vector for controlling twist (DXF group 11).
    pub reference_vector: Point3, // 11
    /// Transform of the sweep entity, 4x4 row by row (DXF group 46).
    pub sweep_entity_transform: Matrix, // 46
    /// Transform of the path entity, 4x4 row by row (DXF group 47).
    pub path_entity_transform: Matrix, // 47
    /// Sweep (extrusion) vector (DXF group 10).
    pub sweep_vector: Point3, // 10
    /// Transform of the surface, 4x4 row by row (DXF group 40).
    pub transform: Matrix, // 40
    /// The entity that was extruded.
    pub profile: Profile,
}

/// AcDbRevolvedSurface (DXF group codes in brackets). The draft and twist
/// values and the two flags are 0 in every sample, so their order among
/// themselves follows the DXF.
#[derive(Debug, Clone, PartialEq)]
pub struct RevolvedSurface {
    /// Draft angle in radians (DXF group 43).
    pub draft_angle: f64, // 43
    /// Draft start distance (DXF group 44).
    pub draft_start_distance: f64, // 44
    /// Draft end distance (DXF group 45).
    pub draft_end_distance: f64, // 45
    /// Twist angle in radians (DXF group 46).
    pub twist_angle: f64, // 46
    /// The result is a solid (DXF group 290).
    pub solid: bool, // 290
    /// The profile is closed to the axis (DXF group 291).
    pub close_to_axis: bool, // 291
    /// A point on the revolution axis (DXF group 10).
    pub axis_point: Point3, // 10
    /// Direction of the revolution axis (DXF group 11).
    pub axis_vector: Point3, // 11
    /// Angle swept, in radians (DXF group 40); a full turn by default.
    pub revolve_angle: f64, // 40
    /// Angle at which the revolution starts, in radians (DXF group 41).
    pub start_angle: f64, // 41
    /// Transform of the surface, 4x4 row by row (DXF group 42).
    pub transform: Matrix, // 42
    /// The entity that was revolved.
    pub profile: Profile,
}

/// A procedural surface's own data.
#[derive(Debug, Clone, PartialEq)]
pub enum Procedural {
    /// An extruded surface.
    Extruded(Box<ExtrudedSurface>),
    /// A revolved surface.
    Revolved(Box<RevolvedSurface>),
}

/// The procedural types with a decoder.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ProceduralKind {
    /// A type without a decoder here.
    #[default]
    None,
    /// EXTRUDEDSURFACE.
    Extruded,
    /// REVOLVEDSURFACE.
    Revolved,
}

impl ProceduralKind {
    /// The kind for a DWG/DXF type name; `None` for types without a decoder.
    pub fn of(type_name: &str) -> ProceduralKind {
        match type_name {
            "EXTRUDEDSURFACE" => ProceduralKind::Extruded,
            "REVOLVEDSURFACE" => ProceduralKind::Revolved,
            _ => ProceduralKind::None,
        }
    }
}

fn matrix<S: BitIo>(s: &mut S, m: &mut Matrix) -> Result<()> {
    m.iter_mut().try_for_each(|v| s.bd(v))
}

/// `n` raw bits: whole bytes, then single bits.
fn raw_bits<S: BitIo>(s: &mut S, n: u64, v: &mut BitWriter) -> Result<()> {
    let whole = usize::try_from(n / 8).map_err(|_| Error::invalid("profile", "too large"))?;
    let tail = (n % 8) as u32;
    if s.is_reading() {
        let mut bytes = Vec::new();
        s.bytes(&mut bytes, whole)?;
        let mut w = BitWriter::new();
        bytes.iter().for_each(|&b| w.rc(b));
        for _ in 0..tail {
            let mut b = false;
            s.b(&mut b)?;
            w.b(b);
        }
        *v = w;
        return Ok(());
    }
    if v.bit_len() != n {
        return Err(Error::invalid("profile", "bit count differs from the data"));
    }
    let mut bytes = v.as_bytes()[..whole].to_vec();
    s.bytes(&mut bytes, whole)?;
    let last = v.as_bytes().get(whole).copied().unwrap_or(0);
    for i in 0..tail {
        let mut b = last & (0x80 >> i) != 0;
        s.b(&mut b)?;
    }
    Ok(())
}

/// Whether a profile of this type is stored as a modeller body: polylines,
/// whose vertices are entities of their own.
fn profile_is_acis(type_code: i32) -> bool {
    matches!(type_code, 15 | 16)
}

impl Profile {
    fn io<S: BitIo>(&mut self, s: &mut S) -> Result<()> {
        s.bl(&mut self.type_code)?;
        if s.is_reading() {
            self.data = if profile_is_acis(self.type_code) {
                ProfileData::Acis(Default::default())
            } else {
                ProfileData::Entity(BitWriter::new())
            };
        }
        match &mut self.data {
            ProfileData::Entity(bits) => {
                let mut n = i32::try_from(bits.bit_len())
                    .map_err(|_| Error::invalid("profile", "too large"))?;
                s.bl(&mut n)?;
                let n = u64::try_from(n).map_err(|_| Error::invalid("profile", "negative size"))?;
                raw_bits(s, n, bits)
            }
            ProfileData::Acis(a) => {
                let mut d = Some(std::mem::take(a));
                super::acis::io_opt_acis(s, &mut d)?;
                *a = d.ok_or_else(|| Error::invalid("profile", "empty modeller body"))?;
                Ok(())
            }
        }
    }
}

impl Default for Profile {
    fn default() -> Self {
        Profile {
            type_code: 0,
            data: ProfileData::Entity(BitWriter::new()),
        }
    }
}

impl ExtrudedSurface {
    fn io<S: BitIo>(&mut self, s: &mut S) -> Result<()> {
        s.bd(&mut self.draft_angle)?;
        s.bd(&mut self.draft_start_distance)?;
        s.bd(&mut self.draft_end_distance)?;
        s.bd(&mut self.twist_angle)?;
        s.bd(&mut self.scale_factor)?;
        s.bd(&mut self.align_angle)?;
        s.b(&mut self.solid)?;
        s.bs(&mut self.sweep_alignment)?;
        s.bs(&mut self.unknown_71)?;
        s.b(&mut self.align_start)?;
        s.b(&mut self.bank)?;
        s.b(&mut self.base_point_set)?;
        s.b(&mut self.sweep_transform_computed)?;
        s.b(&mut self.path_transform_computed)?;
        s.bd3(&mut self.reference_vector)?;
        matrix(s, &mut self.sweep_entity_transform)?;
        matrix(s, &mut self.path_entity_transform)?;
        s.bd3(&mut self.sweep_vector)?;
        matrix(s, &mut self.transform)?;
        self.profile.io(s)
    }
}

impl RevolvedSurface {
    fn io<S: BitIo>(&mut self, s: &mut S) -> Result<()> {
        s.bd(&mut self.draft_angle)?;
        s.bd(&mut self.draft_start_distance)?;
        s.bd(&mut self.draft_end_distance)?;
        s.bd(&mut self.twist_angle)?;
        s.b(&mut self.solid)?;
        s.b(&mut self.close_to_axis)?;
        s.bd3(&mut self.axis_point)?;
        s.bd3(&mut self.axis_vector)?;
        s.bd(&mut self.revolve_angle)?;
        s.bd(&mut self.start_angle)?;
        matrix(s, &mut self.transform)?;
        self.profile.io(s)
    }
}

impl Procedural {
    /// Writes the data (the bits after the AcDbSurface isolines).
    pub fn write<S: BitIo>(&mut self, s: &mut S) -> Result<()> {
        match self {
            Procedural::Extruded(e) => e.io(s),
            Procedural::Revolved(r) => r.io(s),
        }
    }

    /// Decodes the data of a `kind` surface from its undecoded bits; `None`
    /// when they do not have the layout or bits are left over.
    pub fn decode(
        kind: ProceduralKind,
        bits: &BitWriter,
        version: crate::version::Version,
    ) -> Option<Procedural> {
        let r = crate::bits::BitReader::with_end(bits.as_bytes(), bits.bit_len());
        let mut s = crate::bits::Decoder::new(r, crate::bits::Ctx::new(version));
        let p = match kind {
            ProceduralKind::None => return None,
            ProceduralKind::Extruded => {
                let mut e = ExtrudedSurface::default();
                e.io(&mut s).ok()?;
                Procedural::Extruded(Box::new(e))
            }
            ProceduralKind::Revolved => {
                let mut r = RevolvedSurface::default();
                r.io(&mut s).ok()?;
                Procedural::Revolved(Box::new(r))
            }
        };
        (s.data.remaining_bits() == 0).then_some(p)
    }
}

impl Default for ExtrudedSurface {
    fn default() -> Self {
        ExtrudedSurface {
            draft_angle: 0.0,
            draft_start_distance: 0.0,
            draft_end_distance: 0.0,
            twist_angle: 0.0,
            scale_factor: 1.0,
            align_angle: 0.0,
            solid: false,
            sweep_alignment: 0,
            unknown_71: 1,
            align_start: true,
            bank: true,
            base_point_set: false,
            sweep_transform_computed: true,
            path_transform_computed: false,
            reference_vector: Point3::default(),
            sweep_entity_transform: IDENTITY,
            path_entity_transform: IDENTITY,
            sweep_vector: Point3::default(),
            transform: IDENTITY,
            profile: Profile::default(),
        }
    }
}

impl Default for RevolvedSurface {
    fn default() -> Self {
        RevolvedSurface {
            draft_angle: 0.0,
            draft_start_distance: 0.0,
            draft_end_distance: 0.0,
            twist_angle: 0.0,
            solid: false,
            close_to_axis: false,
            axis_point: Point3::default(),
            axis_vector: Point3::default(),
            revolve_angle: std::f64::consts::TAU,
            start_angle: 0.0,
            transform: IDENTITY,
            profile: Profile::default(),
        }
    }
}

/// The identity matrix.
pub const IDENTITY: Matrix = [
    1.0, 0.0, 0.0, 0.0, //
    0.0, 1.0, 0.0, 0.0, //
    0.0, 0.0, 1.0, 0.0, //
    0.0, 0.0, 0.0, 1.0,
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bits::{BitReader, Ctx, Encoder};
    use crate::version::Version;

    // The bits after the AcDbSurface isolines of three AutoCAD surfaces,
    // checked against the DXF the ODA writes for them: a revolved
    // LWPOLYLINE (R2018), an extruded ARC (R2007) and an extruded 3D
    // polyline, whose profile is a modeller body (R2018).
    const REVOLVED: (&[u8], u64) = (
        include_bytes!("../../../tests/data/r2018_revolved_surface_tail.bin"),
        2374,
    );
    const EXTRUDED: (&[u8], u64) = (
        include_bytes!("../../../tests/data/r2007_extruded_surface_tail.bin"),
        1622,
    );
    const POLYLINE: (&[u8], u64) = (
        include_bytes!("../../../tests/data/r2018_extruded_polyline_tail.bin"),
        14064,
    );

    fn bits((bytes, n): (&[u8], u64)) -> BitWriter {
        BitReader::with_end(bytes, n).take_bits(n).unwrap()
    }

    fn encoded(p: &Procedural, v: Version) -> BitWriter {
        let mut e = Encoder::new(Ctx::new(v));
        p.clone().write(&mut e).unwrap();
        e.data
    }

    fn near(a: f64, b: f64) -> bool {
        (a - b).abs() <= 1e-12 * a.abs().max(1.0)
    }

    #[test]
    fn revolved_surface_matches_the_odas_dxf() {
        let p =
            Procedural::decode(ProceduralKind::Revolved, &bits(REVOLVED), Version::R2018).unwrap();
        let Procedural::Revolved(r) = &p else {
            panic!("not revolved")
        };
        assert!(near(r.axis_point.x, 570.2989446946955) && near(r.axis_point.y, 118.7459051453082));
        assert!(near(r.axis_vector.y, -1.0));
        assert!(near(r.revolve_angle, std::f64::consts::TAU) && r.start_angle == 0.0);
        assert!(
            near(r.transform[3], 969.9315253843434) && near(r.transform[7], -15.08583577560746)
        );
        assert!(near(r.transform[11], 23.86974938976681) && r.transform[15] == 1.0);
        assert!(!r.solid && !r.close_to_axis);
        assert_eq!(r.profile.type_code, 77);
        let ProfileData::Entity(b) = &r.profile.data else {
            panic!("entity profile")
        };
        assert_eq!(b.bit_len(), 1184);
        assert_eq!(encoded(&p, Version::R2018), bits(REVOLVED));
    }

    #[test]
    fn extruded_surface_matches_the_odas_dxf() {
        let p =
            Procedural::decode(ProceduralKind::Extruded, &bits(EXTRUDED), Version::R2007).unwrap();
        let Procedural::Extruded(e) = &p else {
            panic!("not extruded")
        };
        assert!(near(e.sweep_vector.z, 99.99999999999999));
        assert!(
            near(e.transform[3], -3592.872313162366) && near(e.transform[7], -397.1768255416746)
        );
        assert!(near(e.sweep_entity_transform[3], 159.1231020107139));
        assert!(near(e.sweep_entity_transform[7], -400.1057228359444));
        assert_eq!(e.path_entity_transform, IDENTITY);
        assert_eq!(
            (e.scale_factor, e.draft_angle, e.twist_angle),
            (1.0, 0.0, 0.0)
        );
        assert_eq!((e.solid, e.sweep_alignment, e.unknown_71), (false, 0, 1));
        assert_eq!(
            [
                e.align_start,
                e.bank,
                e.base_point_set,
                e.sweep_transform_computed,
                e.path_transform_computed
            ],
            [true, true, false, true, false]
        );
        assert_eq!(e.profile.type_code, 17);
        let ProfileData::Entity(b) = &e.profile.data else {
            panic!("entity profile")
        };
        assert_eq!(b.bit_len(), 416);
        assert_eq!(encoded(&p, Version::R2007), bits(EXTRUDED));
    }

    /// A 3D polyline profile is a wire body in SAB form.
    #[test]
    fn a_polyline_profile_is_a_modeller_body() {
        let p =
            Procedural::decode(ProceduralKind::Extruded, &bits(POLYLINE), Version::R2018).unwrap();
        let Procedural::Extruded(e) = &p else {
            panic!("not extruded")
        };
        assert_eq!(e.profile.type_code, 16);
        let ProfileData::Acis(a) = &e.profile.data else {
            panic!("body profile")
        };
        assert_eq!(a.version, 2);
        assert!(a.blocks[0].starts_with(b"ASM BinaryFile4"));
        assert_eq!(encoded(&p, Version::R2018), bits(POLYLINE));
    }

    /// Bits that do not have the layout, or that are left over, are not
    /// decoded (the surface keeps them as they are).
    #[test]
    fn other_bits_are_not_decoded() {
        let mut more = bits(REVOLVED);
        more.b(true);
        assert!(Procedural::decode(ProceduralKind::Revolved, &more, Version::R2018).is_none());
        assert!(
            Procedural::decode(ProceduralKind::Extruded, &bits(REVOLVED), Version::R2018).is_none()
        );
        assert!(
            Procedural::decode(ProceduralKind::None, &bits(REVOLVED), Version::R2018).is_none()
        );
    }
}
