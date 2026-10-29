//! DXF form of the procedural surfaces' own data (AcDbExtrudedSurface,
//! AcDbRevolvedSurface), in the group order the ODA writes. The profile is
//! `90` type, then either `90` bit count and `310` data (an entity's data
//! stream) or `70` 1 and SAT text lines (a modeller body).
//!
//! The profile's data stream is in the layout of the drawing's DWG version
//! (the ODA re-encodes it for the version of the DXF it writes), so the data
//! is only carried between a DWG and a DXF of the same version; otherwise the
//! surface is a plain SURFACE.

use super::bodies::{BodyCtx, decode_sat_lines, read_sat_lines, write_sat_lines};
use super::io::DxfIo;
use crate::bits::BitWriter;
use crate::error::Result;
use crate::objects::entities::{
    AcisData, ExtrudedSurface, Matrix, Procedural, ProceduralKind, Profile, ProfileData,
    RevolvedSurface, Surface,
};

/// The SAT lines of a body profile, encoded for DXF; `None` when the SAB
/// does not convert.
fn sat_of(a: &AcisData) -> Option<Vec<Vec<u8>>> {
    let lines = super::sab::to_sat(a.blocks.first()?)?;
    Some(lines.iter().map(|l| super::sab::encode_line(l)).collect())
}

/// Whether the surface is written to DXF as its procedural type: the DXF
/// has the drawing's version (`same_version`), the data is decoded and its
/// profile is an entity's data stream. A body profile is not written: the
/// ODA drops the whole surface when it holds our SAT (it writes numbered
/// ACIS 4.00 text itself), so such a surface stays a plain SURFACE.
pub fn writes_procedural(srf: &Surface, same_version: bool) -> bool {
    if !same_version {
        return false;
    }
    let profile = match &srf.procedural {
        Some(Procedural::Extruded(e)) => &e.profile,
        Some(Procedural::Revolved(r)) => &r.profile,
        None => return false,
    };
    matches!(profile.data, ProfileData::Entity(_))
}

fn matrix<S: DxfIo>(s: &mut S, code: i16, m: &mut Matrix) -> Result<()> {
    m.iter_mut().try_for_each(|v| s.num(code, v))
}

/// The profile; reading gives `None` when it has no form we can store.
fn profile<S: DxfIo>(s: &mut S, p: &mut Profile) -> Result<Option<()>> {
    s.num(90, &mut p.type_code)?;
    if s.is_reading() {
        if s.has(70, false) {
            let mut one = 1i16;
            s.num(70, &mut one)?;
            let plain = decode_sat_lines(&read_sat_lines(s)?);
            let Some(sab) = super::sab::from_sat(&plain) else {
                return Ok(None);
            };
            p.data = ProfileData::Acis(AcisData {
                unknown: false,
                version: 2,
                blocks: vec![sab],
            });
        } else {
            let mut bits = 0i32;
            s.num(90, &mut bits)?;
            let mut bytes = Vec::new();
            s.binary(310, &mut bytes)?;
            let Ok(n) = u64::try_from(bits) else {
                return Ok(None);
            };
            if n > bytes.len() as u64 * 8 {
                return Ok(None);
            }
            let mut w = BitWriter::new();
            let whole = (n / 8) as usize;
            bytes[..whole].iter().for_each(|&b| w.rc(b));
            if n % 8 != 0 {
                let tail = (n % 8) as u32;
                w.bits(u64::from(bytes[whole] >> (8 - tail)), tail);
            }
            p.data = ProfileData::Entity(w);
        }
        return Ok(Some(()));
    }
    match &mut p.data {
        ProfileData::Entity(bits) => {
            let mut n = bits.bit_len() as i32;
            s.num(90, &mut n)?;
            let mut bytes = bits.as_bytes()[..bits.bit_len().div_ceil(8) as usize].to_vec();
            s.binary(310, &mut bytes)?;
        }
        ProfileData::Acis(a) => {
            let Some(lines) = sat_of(a) else {
                return Ok(None);
            };
            let mut one = 1i16;
            s.num(70, &mut one)?;
            write_sat_lines(s, &lines)?;
        }
    }
    Ok(Some(()))
}

fn extruded<S: DxfIo>(s: &mut S, e: &mut ExtrudedSurface) -> Result<Option<()>> {
    s.subclass("AcDbExtrudedSurface")?;
    if profile(s, &mut e.profile)?.is_none() {
        return Ok(None);
    }
    s.point(10, &mut e.sweep_vector)?;
    matrix(s, 40, &mut e.transform)?;
    s.num(42, &mut e.draft_angle)?;
    s.num(43, &mut e.draft_start_distance)?;
    s.num(44, &mut e.draft_end_distance)?;
    s.num(45, &mut e.twist_angle)?;
    s.num(48, &mut e.scale_factor)?;
    s.num(49, &mut e.align_angle)?;
    matrix(s, 46, &mut e.sweep_entity_transform)?;
    matrix(s, 47, &mut e.path_entity_transform)?;
    s.num(290, &mut e.solid)?;
    s.num(70, &mut e.sweep_alignment)?;
    s.num(71, &mut e.unknown_71)?;
    s.num(292, &mut e.align_start)?;
    s.num(293, &mut e.bank)?;
    s.num(294, &mut e.base_point_set)?;
    s.num(295, &mut e.sweep_transform_computed)?;
    s.num(296, &mut e.path_transform_computed)?;
    s.point(11, &mut e.reference_vector)?;
    Ok(Some(()))
}

fn revolved<S: DxfIo>(s: &mut S, r: &mut RevolvedSurface) -> Result<Option<()>> {
    s.subclass("AcDbRevolvedSurface")?;
    if profile(s, &mut r.profile)?.is_none() {
        return Ok(None);
    }
    s.point(10, &mut r.axis_point)?;
    s.point(11, &mut r.axis_vector)?;
    s.num(40, &mut r.revolve_angle)?;
    s.num(41, &mut r.start_angle)?;
    matrix(s, 42, &mut r.transform)?;
    s.num(43, &mut r.draft_angle)?;
    s.num(44, &mut r.draft_start_distance)?;
    s.num(45, &mut r.draft_end_distance)?;
    s.num(46, &mut r.twist_angle)?;
    s.num(290, &mut r.solid)?;
    s.num(291, &mut r.close_to_axis)?;
    Ok(Some(()))
}

/// The procedural data after AcDbSurface. Writing: only when
/// [`writes_procedural`]. Reading: for an EXTRUDEDSURFACE or
/// REVOLVEDSURFACE; `procedural` stays `None` when the data does not read
/// (the reader also drops it when the DWG version differs from the DXF's).
pub(super) fn surface_dxf<S: DxfIo>(srf: &mut Surface, s: &mut S, cx: &BodyCtx) -> Result<()> {
    if s.is_reading() {
        srf.procedural = match ProceduralKind::of(cx.type_name) {
            ProceduralKind::None => None,
            ProceduralKind::Extruded => {
                let mut e = ExtrudedSurface::default();
                extruded(s, &mut e)?.map(|()| Procedural::Extruded(Box::new(e)))
            }
            ProceduralKind::Revolved => {
                let mut r = RevolvedSurface::default();
                revolved(s, &mut r)?.map(|()| Procedural::Revolved(Box::new(r)))
            }
        };
        return Ok(());
    }
    if !writes_procedural(srf, s.version() == cx.data_version) {
        return Ok(());
    }
    match &mut srf.procedural {
        Some(Procedural::Extruded(e)) => extruded(s, e).map(drop),
        Some(Procedural::Revolved(r)) => revolved(s, r).map(drop),
        None => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bits::BitReader;
    use crate::dxf::bodies::DxfBody;
    use crate::dxf::io::{DxfReader, DxfWriter, NoNames};
    use crate::dxf::tags::Tag;
    use crate::version::Version;

    const REVOLVED: &[u8] = include_bytes!("../../tests/data/r2018_revolved_surface_tail.bin");
    const EXTRUDED: &[u8] = include_bytes!("../../tests/data/r2007_extruded_surface_tail.bin");
    const POLYLINE: &[u8] = include_bytes!("../../tests/data/r2018_extruded_polyline_tail.bin");

    fn surface(name: &str, tail: &[u8], n: u64, v: Version) -> Surface {
        let bits = BitReader::with_end(tail, n).take_bits(n).unwrap();
        let mut s = Surface::for_type(name);
        s.procedural = Procedural::decode(ProceduralKind::of(name), &bits, v);
        assert!(s.procedural.is_some(), "{name} decodes");
        s
    }

    fn cx(name: &str, v: Version) -> BodyCtx<'_> {
        BodyCtx {
            type_name: name,
            codepage: crate::text::Codepage(1252),
            data_version: v,
            acis_sab: None,
            handle: None,
        }
    }

    fn write(s: &mut Surface, name: &str, dxf: Version, data: Version) -> Vec<Tag> {
        let names = NoNames;
        let mut w = DxfWriter::new(dxf, &names);
        s.dxf(&mut w, &cx(name, data)).unwrap();
        w.tags
    }

    fn read(tags: &[Tag], name: &str, v: Version) -> Surface {
        let names = NoNames;
        let mut r = DxfReader::new(tags, v, &names);
        let mut s = Surface::for_type(name);
        s.dxf(&mut r, &cx(name, v)).unwrap();
        s
    }

    /// Surfaces with an entity profile go to DXF and back unchanged.
    #[test]
    fn procedural_surfaces_round_trip_through_dxf() {
        let samples = [
            (
                "REVOLVEDSURFACE",
                REVOLVED,
                2374,
                Version::R2018,
                "AcDbRevolvedSurface",
            ),
            (
                "EXTRUDEDSURFACE",
                EXTRUDED,
                1622,
                Version::R2007,
                "AcDbExtrudedSurface",
            ),
        ];
        for (name, tail, n, v, subclass) in samples {
            let mut s = surface(name, tail, n, v);
            assert!(writes_procedural(&s, true));
            let tags = write(&mut s, name, v, v);
            assert!(
                tags.iter().any(|t| t.is(100, subclass)),
                "{name}: {subclass}"
            );
            let back = read(&tags, name, v);
            assert_eq!(back.procedural, s.procedural, "{name} {v:?}");
        }
    }

    /// The profile's type, bit count and data, as the ODA writes them.
    #[test]
    fn the_profile_has_the_odas_groups() {
        let mut s = surface("REVOLVEDSURFACE", REVOLVED, 2374, Version::R2018);
        let tags = write(&mut s, "REVOLVEDSURFACE", Version::R2018, Version::R2018);
        let at = tags
            .iter()
            .position(|t| t.is(100, "AcDbRevolvedSurface"))
            .unwrap();
        let ints: Vec<i64> = tags[at + 1..at + 3]
            .iter()
            .filter_map(|t| t.value.as_i64())
            .collect();
        assert_eq!(ints, [77, 1184]);
        assert_eq!(tags[at + 3].code, 310);
    }

    /// The profile is in the layout of the drawing's version: a DXF of
    /// another version gets a plain surface.
    #[test]
    fn another_version_gets_a_plain_surface() {
        let mut s = surface("EXTRUDEDSURFACE", EXTRUDED, 1622, Version::R2007);
        assert!(!writes_procedural(&s, false));
        let tags = write(&mut s, "EXTRUDEDSURFACE", Version::R2018, Version::R2007);
        assert!(!tags.iter().any(|t| t.is(100, "AcDbExtrudedSurface")));
    }

    /// A body profile (a 3D polyline's) is not written: the surface is a
    /// plain SURFACE, which the ODA keeps.
    #[test]
    fn a_body_profile_gets_a_plain_surface() {
        let mut s = surface("EXTRUDEDSURFACE", POLYLINE, 14064, Version::R2018);
        assert!(!writes_procedural(&s, true));
        let tags = write(&mut s, "EXTRUDEDSURFACE", Version::R2018, Version::R2018);
        assert!(!tags.iter().any(|t| t.is(100, "AcDbExtrudedSurface")));
    }

    /// A body profile as SAT text (`70` 1) is read back to the same body.
    #[test]
    fn a_body_profile_in_sat_is_read() {
        let s = surface("EXTRUDEDSURFACE", POLYLINE, 14064, Version::R2018);
        let Some(Procedural::Extruded(e)) = &s.procedural else {
            panic!("extruded")
        };
        let ProfileData::Acis(a) = &e.profile.data else {
            panic!("body profile")
        };
        let lines = sat_of(a).expect("the wire body converts to SAT");
        let names = NoNames;
        let mut w = DxfWriter::new(Version::R2018, &names);
        let mut ty = e.profile.type_code;
        w.num(90, &mut ty).unwrap();
        let mut one = 1i16;
        w.num(70, &mut one).unwrap();
        write_sat_lines(&mut w, &lines).unwrap();
        let mut r = DxfReader::new(&w.tags, Version::R2018, &names);
        let mut p = Profile::default();
        assert_eq!(profile(&mut r, &mut p).unwrap(), Some(()));
        assert_eq!(p, e.profile);
    }
}
