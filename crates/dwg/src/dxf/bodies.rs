//! The type-specific DXF tags of each object type, described once for both
//! directions through [`DxfIo`].
//!
//! Field order follows AutoCAD's DXF output. Values the DWG stores in a
//! different form (radians, presence flags, 2D points plus elevation) are
//! converted here; DWG-only fields keep their defaults when reading.

use super::io::{DxfIo, NameTable};
use crate::bits::{HandleRef, Point2, Point3};
use crate::error::Result;
use crate::objects::entities::*;
use crate::objects::nonentities::*;
use crate::version::Version;

/// What a body needs to know beyond its own fields.
pub struct BodyCtx<'a> {
    /// The DWG type name (e.g. `VERTEX_2D`, `DIMENSION_LINEAR`).
    pub type_name: &'a str,
}

pub trait DxfBody {
    fn dxf<S: DxfIo>(&mut self, s: &mut S, cx: &BodyCtx) -> Result<()>;
}

// ---------------------------------------------------------------------------
// Table records.

/// Group 70 of a table record: type-specific `flags` plus the xref bits.
fn entry_flags<S: DxfIo>(s: &mut S, e: &mut TableEntry, flags: &mut i16) -> Result<()> {
    let mut f = *flags | if e.xref_dependent { 16 } else { 0 } | if e.flag64 { 64 } else { 0 };
    s.num(70, &mut f)?;
    if s.is_reading() {
        e.xref_dependent = f & 16 != 0;
        e.flag64 = f & 64 != 0;
        *flags = f & !(16 | 64);
    }
    Ok(())
}

fn record<S: DxfIo>(s: &mut S, class: &str, e: &mut TableEntry) -> Result<()> {
    s.subclass("AcDbSymbolTableRecord")?;
    s.subclass(class)?;
    s.str(2, &mut e.name)
}

impl DxfBody for Layer {
    fn dxf<S: DxfIo>(&mut self, s: &mut S, _: &BodyCtx) -> Result<()> {
        let v = s.version();
        record(s, "AcDbLayerTableRecord", &mut self.entry)?;
        // DWG R2000+: frozen 1, off 2, frozen in new 4, locked 8, plotting 16,
        // lineweight index in 0x03E0. DXF 70: frozen 1, frozen in new 2, locked 4;
        // "off" is a negative colour.
        let (frozen, on, frozen_new, locked) = if v >= Version::R2000 {
            let f = self.values;
            (f & 1 != 0, f & 2 == 0, f & 4 != 0, f & 8 != 0)
        } else {
            let f = self.r13_flags;
            (f[0], f[1], f[2], f[3])
        };
        let mut flags = frozen as i16 | (frozen_new as i16) << 1 | (locked as i16) << 2;
        entry_flags(s, &mut self.entry, &mut flags)?;
        let index = super::header::cmc_index(&self.color).abs();
        let mut color = index * if on { 1 } else { -1 };
        s.num(62, &mut color)?;
        let mut rgb = (v >= Version::R2004 && self.color.rgb >> 24 == 0xC2)
            .then_some(self.color.rgb & 0xFF_FFFF);
        if v >= Version::R2004 {
            if s.is_reading() {
                if s.exists(420, false) {
                    let mut x = 0i32;
                    s.num(420, &mut x)?;
                    rgb = Some(x as u32);
                }
            } else if let Some(x) = rgb {
                let mut x = x as i32;
                s.num(420, &mut x)?;
            }
        }
        s.name_ref(6, &mut self.linetype, NameTable::Ltype)?;
        let mut plotting = v < Version::R2000 || self.values & 16 != 0;
        let mut lw =
            super::header::lineweight_from_index(((self.values as u16 & 0x03E0) >> 5) as u8);
        if v >= Version::R2000 {
            if s.is_reading() {
                plotting = true;
            }
            if !plotting || s.is_reading() {
                s.num(290, &mut plotting)?;
            }
            s.num(370, &mut lw)?;
            s.handle(390, &mut self.plotstyle)?;
        }
        if v >= Version::R2007 {
            s.handle(347, &mut self.material)?;
        }
        if v >= Version::R2013 {
            s.handle(348, &mut self.unknown_handle)?;
        }
        if s.is_reading() {
            let on = color >= 0;
            self.color = super::header::cmc_from_index(color.abs(), rgb, v);
            if v >= Version::R2000 {
                let lwi = super::header::lineweight_to_index(lw) as i16;
                self.values = flags & 1
                    | (!on as i16) << 1
                    | (flags & 2) << 1
                    | (flags & 4) << 1
                    | (plotting as i16) << 4
                    | lwi << 5;
            } else {
                self.r13_flags = [flags & 1 != 0, on, flags & 2 != 0, flags & 4 != 0];
            }
        }
        Ok(())
    }
}

impl DxfBody for Style {
    fn dxf<S: DxfIo>(&mut self, s: &mut S, _: &BodyCtx) -> Result<()> {
        record(s, "AcDbTextStyleTableRecord", &mut self.entry)?;
        let mut flags = self.is_shape_file as i16 | (self.vertical as i16) << 2;
        entry_flags(s, &mut self.entry, &mut flags)?;
        s.num(40, &mut self.fixed_height)?;
        s.num(41, &mut self.width_factor)?;
        s.angle(50, &mut self.oblique_angle)?;
        s.num(71, &mut self.generation)?;
        s.num(42, &mut self.last_height)?;
        s.str(3, &mut self.font_name)?;
        s.str(4, &mut self.bigfont_name)?;
        if s.is_reading() {
            self.is_shape_file = flags & 1 != 0;
            self.vertical = flags & 4 != 0;
        }
        Ok(())
    }
}

impl DxfBody for Ltype {
    fn dxf<S: DxfIo>(&mut self, s: &mut S, _: &BodyCtx) -> Result<()> {
        let v = s.version();
        record(s, "AcDbLinetypeTableRecord", &mut self.entry)?;
        let mut flags = 0;
        entry_flags(s, &mut self.entry, &mut flags)?;
        s.str(3, &mut self.description)?;
        s.num(72, &mut self.alignment)?;
        let mut n = self.dashes.len() as i16;
        s.num(73, &mut n)?;
        s.num(40, &mut self.pattern_length)?;
        if s.is_reading() {
            self.dashes = vec![Dash::default(); n.clamp(0, 1024) as usize];
        }
        let wide = v >= Version::R2007;
        for d in &mut self.dashes {
            s.num(49, &mut d.length)?;
            s.num(74, &mut d.shape_flag)?;
            if d.shape_flag != 0 || s.is_reading() {
                if d.shape_flag & 2 == 0 || s.is_reading() {
                    s.num(75, &mut d.shape_code)?;
                }
                if d.shape_flag & 2 != 0 && !s.is_reading() {
                    let mut zero = 0i16;
                    s.num(75, &mut zero)?;
                }
                s.handle_opt(340, &mut d.shapefile)?;
                s.num_or(46, &mut d.scale, 1.0)?;
                s.angle(50, &mut d.rotation)?;
                s.num(44, &mut d.offset.x)?;
                s.num(45, &mut d.offset.y)?;
                if d.shape_flag & 2 != 0 || s.is_reading() {
                    // Text dashes: the text lives in the strings area at the
                    // offset held in the shape code.
                    let mut text = if s.is_reading() {
                        String::new()
                    } else {
                        ltype_text(&self.strings_area, d.shape_code, wide)
                    };
                    s.str_opt(9, &mut text)?;
                    if s.is_reading() && !text.is_empty() {
                        d.shape_flag |= 2;
                        d.shape_code = ltype_put_text(&mut self.strings_area, &text, wide, v);
                    }
                }
            }
        }
        if s.is_reading() {
            let size = if v <= Version::R2004 {
                256
            } else if self.dashes.iter().any(|d| d.shape_flag & 2 != 0) {
                512
            } else {
                0
            };
            self.strings_area
                .resize(size.max(self.strings_area.len()), 0);
        }
        Ok(())
    }
}

fn ltype_text(area: &[u8], at: i16, wide: bool) -> String {
    let at = at.max(0) as usize;
    let Some(rest) = area.get(at..) else {
        return String::new();
    };
    if wide {
        let units: Vec<u16> = rest
            .chunks_exact(2)
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .take_while(|&u| u != 0)
            .collect();
        String::from_utf16_lossy(&units)
    } else {
        let end = rest.iter().position(|&b| b == 0).unwrap_or(rest.len());
        String::from_utf8_lossy(&rest[..end]).into_owned()
    }
}

/// Append a text to the LTYPE strings area; returns its offset.
fn ltype_put_text(area: &mut Vec<u8>, text: &str, wide: bool, v: Version) -> i16 {
    let size = if v <= Version::R2004 { 256 } else { 512 };
    area.resize(size.max(area.len()), 0);
    // The first free position after the last used byte.
    let used = area
        .iter()
        .rposition(|&b| b != 0)
        .map_or(0, |i| i + if wide { 3 } else { 2 });
    let at = if wide { used.next_multiple_of(2) } else { used };
    let bytes: Vec<u8> = if wide {
        text.encode_utf16().flat_map(u16::to_le_bytes).collect()
    } else {
        text.as_bytes().to_vec()
    };
    for (i, b) in bytes.iter().enumerate() {
        if let Some(x) = area.get_mut(at + i) {
            *x = *b;
        }
    }
    at as i16
}

impl DxfBody for Appid {
    fn dxf<S: DxfIo>(&mut self, s: &mut S, _: &BodyCtx) -> Result<()> {
        record(s, "AcDbRegAppTableRecord", &mut self.entry)?;
        let mut flags = 0;
        entry_flags(s, &mut self.entry, &mut flags)
    }
}

fn ucs_data<S: DxfIo>(s: &mut S, u: &mut UcsData) -> Result<()> {
    s.point(110, &mut u.origin)?;
    s.point(111, &mut u.x_axis)?;
    s.point(112, &mut u.y_axis)?;
    s.num(79, &mut u.ortho_view_type)?;
    s.num(146, &mut u.elevation)
}

fn lighting<S: DxfIo>(s: &mut S, l: &mut Lighting) -> Result<()> {
    s.num(292, &mut l.use_default_lights)?;
    s.num(282, &mut l.default_lighting_type)?;
    s.num(141, &mut l.brightness)?;
    s.num(142, &mut l.contrast)?;
    s.cm_color(63, 421, &mut l.ambient_color)
}

impl DxfBody for Vport {
    fn dxf<S: DxfIo>(&mut self, s: &mut S, _: &BodyCtx) -> Result<()> {
        let v = s.version();
        record(s, "AcDbViewportTableRecord", &mut self.entry)?;
        let mut flags = 0;
        entry_flags(s, &mut self.entry, &mut flags)?;
        s.point2(10, &mut self.lower_left)?;
        s.point2(11, &mut self.upper_right)?;
        s.point2(12, &mut self.view_center)?;
        s.point2(13, &mut self.snap_base)?;
        s.point2(14, &mut self.snap_spacing)?;
        s.point2(15, &mut self.grid_spacing)?;
        s.point(16, &mut self.view_direction)?;
        s.point(17, &mut self.view_target)?;
        s.num(40, &mut self.view_height)?;
        let mut aspect = if self.view_height != 0.0 {
            self.aspect_ratio_times_height / self.view_height
        } else {
            0.0
        };
        s.num(41, &mut aspect)?;
        s.num(42, &mut self.lens_length)?;
        s.num(43, &mut self.front_clip)?;
        s.num(44, &mut self.back_clip)?;
        s.angle(50, &mut self.snap_rotation)?;
        s.angle(51, &mut self.twist_angle)?;
        s.num(71, &mut self.view_mode)?;
        s.num(72, &mut self.circle_zoom)?;
        s.num(73, &mut self.fast_zoom)?;
        s.num(74, &mut self.ucs_icon)?;
        s.num(75, &mut self.snap_on)?;
        s.num(76, &mut self.grid_on)?;
        s.num(77, &mut self.snap_style)?;
        s.num(78, &mut self.snap_isopair)?;
        if v >= Version::R2000 {
            s.num(281, &mut self.render_mode)?;
            s.num(65, &mut self.ucs_per_viewport)?;
            ucs_data(s, &mut self.ucs)?;
            s.handle_opt(345, &mut self.named_ucs)?;
            s.handle_opt(346, &mut self.base_ucs)?;
        }
        if v >= Version::R2007 {
            s.handle_opt(332, &mut self.background)?;
            s.handle(348, &mut self.visual_style)?;
            s.num(60, &mut self.grid_flags)?;
            s.num(61, &mut self.grid_major)?;
            lighting(s, &mut self.lighting)?;
            s.handle_opt(361, &mut self.sun)?;
        }
        if s.is_reading() {
            self.aspect_ratio_times_height = aspect * self.view_height;
        }
        Ok(())
    }
}

impl DxfBody for View {
    fn dxf<S: DxfIo>(&mut self, s: &mut S, _: &BodyCtx) -> Result<()> {
        let v = s.version();
        record(s, "AcDbViewTableRecord", &mut self.entry)?;
        let mut flags = self.paper_space as i16;
        entry_flags(s, &mut self.entry, &mut flags)?;
        s.num(40, &mut self.height)?;
        s.point2(10, &mut self.center)?;
        s.num(41, &mut self.width)?;
        s.point(11, &mut self.direction)?;
        s.point(12, &mut self.target)?;
        s.num(42, &mut self.lens_length)?;
        s.num(43, &mut self.front_clip)?;
        s.num(44, &mut self.back_clip)?;
        s.angle(50, &mut self.twist_angle)?;
        s.num(71, &mut self.view_mode)?;
        if v >= Version::R2000 {
            s.num(281, &mut self.render_mode)?;
            s.num(72, &mut self.associated_ucs)?;
        }
        if v >= Version::R2007 {
            s.num(73, &mut self.camera_plottable)?;
            s.handle_opt(332, &mut self.background)?;
            s.handle_opt(334, &mut self.live_section)?;
            s.handle_opt(348, &mut self.visual_style)?;
            s.handle_opt(361, &mut self.sun)?;
        }
        if v >= Version::R2000 && self.associated_ucs {
            ucs_data(s, &mut self.ucs)?;
            s.handle_option(345, &mut self.named_ucs)?;
            s.handle_option(346, &mut self.base_ucs)?;
        }
        if s.is_reading() {
            self.paper_space = flags & 1 != 0;
        }
        Ok(())
    }
}

impl DxfBody for Ucs {
    fn dxf<S: DxfIo>(&mut self, s: &mut S, _: &BodyCtx) -> Result<()> {
        let v = s.version();
        record(s, "AcDbUCSTableRecord", &mut self.entry)?;
        let mut flags = 0;
        entry_flags(s, &mut self.entry, &mut flags)?;
        s.point(10, &mut self.origin)?;
        s.point(11, &mut self.x_axis)?;
        s.point(12, &mut self.y_axis)?;
        if v >= Version::R2000 {
            s.num(79, &mut self.ortho_view_type)?;
            s.num(146, &mut self.elevation)?;
            s.handle_opt(346, &mut self.base_ucs)?;
            s.num(71, &mut self.ortho_type)?;
        }
        Ok(())
    }
}

/// DIMSTYLE variable codes (R2000+ names; R13/R14 DIMBLK* are strings 5–7).
pub const DIMSTYLE_CODES: &[(&str, i16)] = &[
    ("DIMPOST", 3),
    ("DIMAPOST", 4),
    ("DIMBLK", 5),
    ("DIMBLK1", 6),
    ("DIMBLK2", 7),
    ("DIMSCALE", 40),
    ("DIMASZ", 41),
    ("DIMEXO", 42),
    ("DIMDLI", 43),
    ("DIMEXE", 44),
    ("DIMRND", 45),
    ("DIMDLE", 46),
    ("DIMTP", 47),
    ("DIMTM", 48),
    ("DIMFXL", 49),
    ("DIMJOGANG", 50),
    ("DIMTFILL", 69),
    ("DIMTFILLCLR", 70),
    ("DIMTOL", 71),
    ("DIMLIM", 72),
    ("DIMTIH", 73),
    ("DIMTOH", 74),
    ("DIMSE1", 75),
    ("DIMSE2", 76),
    ("DIMTAD", 77),
    ("DIMZIN", 78),
    ("DIMAZIN", 79),
    ("DIMARCSYM", 90),
    ("DIMTXT", 140),
    ("DIMCEN", 141),
    ("DIMTSZ", 142),
    ("DIMALTF", 143),
    ("DIMLFAC", 144),
    ("DIMTVP", 145),
    ("DIMTFAC", 146),
    ("DIMGAP", 147),
    ("DIMALTRND", 148),
    ("DIMALT", 170),
    ("DIMALTD", 171),
    ("DIMTOFL", 172),
    ("DIMSAH", 173),
    ("DIMTIX", 174),
    ("DIMSOXD", 175),
    ("DIMCLRD", 176),
    ("DIMCLRE", 177),
    ("DIMCLRT", 178),
    ("DIMADEC", 179),
    ("DIMUNIT", 270),
    ("DIMDEC", 271),
    ("DIMTDEC", 272),
    ("DIMALTU", 273),
    ("DIMALTTD", 274),
    ("DIMAUNIT", 275),
    ("DIMFRAC", 276),
    ("DIMLUNIT", 277),
    ("DIMDSEP", 278),
    ("DIMTMOVE", 279),
    ("DIMJUST", 280),
    ("DIMSD1", 281),
    ("DIMSD2", 282),
    ("DIMTOLJ", 283),
    ("DIMTZIN", 284),
    ("DIMALTZ", 285),
    ("DIMALTTZ", 286),
    ("DIMFIT", 287),
    ("DIMUPT", 288),
    ("DIMATFIT", 289),
    ("DIMFXLON", 290),
    ("DIMTXTDIRECTION", 295),
    ("DIMALTMZF", 1),
    ("DIMALTMZS", 1),
    ("DIMMZF", 1),
    ("DIMMZS", 1),
    ("DIMLWD", 371),
    ("DIMLWE", 372),
];

impl DxfBody for DimStyle {
    fn dxf<S: DxfIo>(&mut self, s: &mut S, _: &BodyCtx) -> Result<()> {
        use crate::sections::Value;
        let v = s.version();
        record(s, "AcDbDimStyleTableRecord", &mut self.entry)?;
        let mut flags = 0;
        entry_flags(s, &mut self.entry, &mut flags)?;
        for var in DIMSTYLE_VARS.iter().filter(|x| x.present_in(v)) {
            // From R2000 the DWG "DIMFIT" slot holds DIMATFIT.
            let name = if var.name == "DIMFIT" && v >= Version::R2000 {
                "DIMATFIT"
            } else {
                var.name
            };
            let Some(&(_, code)) = DIMSTYLE_CODES.iter().find(|c| c.0 == name) else {
                continue;
            };
            if code == 1 {
                continue; // R2010 mzf/mzs: no DXF code in AutoCAD's output.
            }
            let mut val = self.vars.get(var.name).cloned().unwrap_or(Value::Short(0));
            match &mut val {
                Value::Text(t) => s.str(code, t)?,
                Value::Double(x) => s.num(code, x)?,
                Value::Color(c) => s.num(code, &mut c.index)?,
                Value::Bool(b) => s.num(code, b)?,
                Value::Byte(b) => s.num(code, b)?,
                Value::Short(x) => s.num(code, x)?,
                Value::Long(x) => s.num(code, x)?,
                _ => continue,
            }
            if s.is_reading() {
                self.vars.insert(var.name, val);
            }
        }
        s.handle(340, &mut self.dimtxsty)?;
        if v >= Version::R2000 {
            for (code, h) in [
                (341, &mut self.dimldrblk),
                (342, &mut self.dimblk),
                (343, &mut self.dimblk1),
                (344, &mut self.dimblk2),
            ] {
                s.handle_opt(code, h)?;
            }
        }
        if v >= Version::R2007 {
            for (code, h) in [
                (345, &mut self.dimltype),
                (346, &mut self.dimltex1),
                (347, &mut self.dimltex2),
            ] {
                s.handle_opt(code, h)?;
            }
        }
        Ok(())
    }
}

impl DxfBody for BlockHeader {
    fn dxf<S: DxfIo>(&mut self, s: &mut S, _: &BodyCtx) -> Result<()> {
        let v = s.version();
        record(s, "AcDbBlockTableRecord", &mut self.entry)?;
        if v >= Version::R2000 {
            s.handle(340, &mut self.layout)?;
        }
        if v >= Version::R2000 {
            s.binary(310, &mut self.preview)?;
            // The INSERTs of this block.
            if s.is_reading() {
                if s.exists(331, false) {
                    let mut open = String::new();
                    s.str(102, &mut open)?;
                    s.repeated(331, &mut self.inserts, |s, h| s.handle(331, h))?;
                    s.str(102, &mut open)?;
                }
            } else if !self.inserts.is_empty() {
                s.str(102, &mut "{BLKREFS".to_string())?;
                for h in &mut self.inserts {
                    s.handle(331, h)?;
                }
                s.str(102, &mut "}".to_string())?;
            }
        }
        if v >= Version::R2007 {
            s.num(70, &mut self.insert_units)?;
            s.num(280, &mut self.explodable)?;
            s.num(281, &mut self.block_scaling)?;
        }
        Ok(())
    }
}

impl DxfBody for VxTableRecord {
    fn dxf<S: DxfIo>(&mut self, _: &mut S, _: &BodyCtx) -> Result<()> {
        Ok(())
    }
}

impl DxfBody for Control {
    fn dxf<S: DxfIo>(&mut self, _: &mut S, _: &BodyCtx) -> Result<()> {
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// Entities.

impl DxfBody for Marker {
    fn dxf<S: DxfIo>(&mut self, s: &mut S, cx: &BodyCtx) -> Result<()> {
        if cx.type_name == "ENDBLK" {
            s.subclass("AcDbBlockEnd")?;
        }
        Ok(())
    }
}

impl DxfBody for Line {
    fn dxf<S: DxfIo>(&mut self, s: &mut S, _: &BodyCtx) -> Result<()> {
        s.subclass("AcDbLine")?;
        s.num_or(39, &mut self.thickness, 0.0)?;
        s.point(10, &mut self.start)?;
        s.point(11, &mut self.end)?;
        s.extrusion(&mut self.extrusion)
    }
}

impl DxfBody for Circle {
    fn dxf<S: DxfIo>(&mut self, s: &mut S, _: &BodyCtx) -> Result<()> {
        s.subclass("AcDbCircle")?;
        s.num_or(39, &mut self.thickness, 0.0)?;
        s.point(10, &mut self.center)?;
        s.num(40, &mut self.radius)?;
        s.extrusion(&mut self.extrusion)
    }
}

impl DxfBody for Arc {
    fn dxf<S: DxfIo>(&mut self, s: &mut S, _: &BodyCtx) -> Result<()> {
        s.subclass("AcDbCircle")?;
        s.num_or(39, &mut self.thickness, 0.0)?;
        s.point(10, &mut self.center)?;
        s.num(40, &mut self.radius)?;
        s.extrusion(&mut self.extrusion)?;
        s.subclass("AcDbArc")?;
        s.angle(50, &mut self.start_angle)?;
        s.angle(51, &mut self.end_angle)
    }
}

impl DxfBody for Point {
    fn dxf<S: DxfIo>(&mut self, s: &mut S, _: &BodyCtx) -> Result<()> {
        s.subclass("AcDbPoint")?;
        s.point(10, &mut self.position)?;
        s.num_or(39, &mut self.thickness, 0.0)?;
        s.extrusion(&mut self.extrusion)?;
        s.angle_or0(50, &mut self.x_axis_angle)
    }
}

impl DxfBody for Face3d {
    fn dxf<S: DxfIo>(&mut self, s: &mut S, _: &BodyCtx) -> Result<()> {
        s.subclass("AcDbFace")?;
        for (i, c) in self.corners.iter_mut().enumerate() {
            s.point(10 + i as i16, c)?;
        }
        s.num_or(70, &mut self.invisible_edges, 0)?;
        if s.is_reading() {
            self.has_no_flags = self.invisible_edges == 0;
            self.z_is_zero = self.corners.iter().all(|c| c.z == 0.0);
        }
        Ok(())
    }
}

impl DxfBody for Solid {
    fn dxf<S: DxfIo>(&mut self, s: &mut S, _: &BodyCtx) -> Result<()> {
        s.subclass("AcDbTrace")?;
        for (i, c) in self.corners.iter_mut().enumerate() {
            s.point_elev(10 + i as i16, c, &mut self.elevation)?;
        }
        s.num_or(39, &mut self.thickness, 0.0)?;
        s.extrusion(&mut self.extrusion)
    }
}

impl DxfBody for Shape {
    fn dxf<S: DxfIo>(&mut self, s: &mut S, _: &BodyCtx) -> Result<()> {
        s.subclass("AcDbShape")?;
        s.num_or(39, &mut self.thickness, 0.0)?;
        s.point(10, &mut self.insertion)?;
        s.num(40, &mut self.scale)?;
        // DXF stores the shape name, which DWG does not have; keep the number.
        let mut name = self.shape_number.to_string();
        s.str(2, &mut name)?;
        if s.is_reading() {
            self.shape_number = name.trim().parse().unwrap_or(0);
        }
        s.angle_or0(50, &mut self.rotation)?;
        s.num_or(41, &mut self.width_factor, 1.0)?;
        s.angle_or0(51, &mut self.oblique)?;
        s.extrusion(&mut self.extrusion)
    }
}

/// The AcDbText part shared by TEXT, ATTRIB and ATTDEF. `valign_here` is false
/// for ATTRIB/ATTDEF, whose vertical alignment is in their own subclass.
fn text_common<S: DxfIo>(s: &mut S, t: &mut Text, valign_here: bool) -> Result<()> {
    s.subclass("AcDbText")?;
    s.num_or(39, &mut t.thickness, 0.0)?;
    s.point_elev(10, &mut t.insertion, &mut t.elevation)?;
    s.num(40, &mut t.height)?;
    s.str(1, &mut t.value)?;
    s.angle_or0(50, &mut t.rotation)?;
    s.num_or(41, &mut t.width_factor, 1.0)?;
    s.angle_or0(51, &mut t.oblique_angle)?;
    s.name_ref_or(7, &mut t.style, NameTable::Style, "Standard")?;
    s.num_or(71, &mut t.generation, 0)?;
    s.num_or(72, &mut t.horizontal_alignment, 0)?;
    let aligned = t.horizontal_alignment != 0 || t.vertical_alignment != 0;
    if aligned || s.is_reading() {
        let mut z = t.elevation;
        s.point_elev(11, &mut t.alignment, &mut z)?;
    }
    s.extrusion(&mut t.extrusion)?;
    if valign_here {
        s.subclass("AcDbText")?;
        s.num_or(73, &mut t.vertical_alignment, 0)?;
    }
    if s.is_reading() && t.width_factor == 0.0 {
        t.width_factor = 1.0;
    }
    Ok(())
}

impl DxfBody for Text {
    fn dxf<S: DxfIo>(&mut self, s: &mut S, _: &BodyCtx) -> Result<()> {
        text_common(s, self, true)
    }
}

fn attrib_tail<S: DxfIo>(s: &mut S, a: &mut Attrib, prompt: Option<&mut String>) -> Result<()> {
    let v = s.version();
    if v >= Version::R2010 {
        s.num(280, &mut a.version)?;
    }
    if let Some(p) = prompt {
        s.str(3, p)?;
    }
    s.str(2, &mut a.tag)?;
    s.num(70, &mut a.flags)?;
    s.num_or(73, &mut a.field_length, 0)?;
    s.num_or(74, &mut a.text.vertical_alignment, 0)?;
    if v >= Version::R2010 {
        s.num(280, &mut a.lock_position)?;
    }
    Ok(())
}

impl DxfBody for Attrib {
    fn dxf<S: DxfIo>(&mut self, s: &mut S, _: &BodyCtx) -> Result<()> {
        text_common(s, &mut self.text, false)?;
        s.subclass("AcDbAttribute")?;
        attrib_tail(s, self, None)
    }
}

impl DxfBody for Attdef {
    fn dxf<S: DxfIo>(&mut self, s: &mut S, _: &BodyCtx) -> Result<()> {
        text_common(s, &mut self.attrib.text, false)?;
        s.subclass("AcDbAttributeDefinition")?;
        let mut prompt = std::mem::take(&mut self.prompt);
        attrib_tail(s, &mut self.attrib, Some(&mut prompt))?;
        self.prompt = prompt;
        if s.is_reading() {
            self.version = self.attrib.version;
        }
        Ok(())
    }
}

impl DxfBody for Block {
    fn dxf<S: DxfIo>(&mut self, _: &mut S, _: &BodyCtx) -> Result<()> {
        // Written from the BLOCK_HEADER by the section writer.
        Ok(())
    }
}

impl DxfBody for Insert {
    fn dxf<S: DxfIo>(&mut self, s: &mut S, cx: &BodyCtx) -> Result<()> {
        let minsert = cx.type_name == "MINSERT";
        s.subclass(if minsert {
            "AcDbMInsertBlock"
        } else {
            "AcDbBlockReference"
        })?;
        if self.has_attribs || s.is_reading() {
            let mut a = self.has_attribs as i16;
            s.num_or(66, &mut a, 0)?;
            self.has_attribs = a != 0;
        }
        s.name_ref(2, &mut self.block_header, NameTable::Block)?;
        s.point(10, &mut self.insertion)?;
        if s.is_reading() {
            self.scale = Point3::new(1.0, 1.0, 1.0);
        }
        s.num_or(41, &mut self.scale.x, 1.0)?;
        s.num_or(42, &mut self.scale.y, 1.0)?;
        s.num_or(43, &mut self.scale.z, 1.0)?;
        s.angle_or0(50, &mut self.rotation)?;
        if minsert {
            let (mut c, mut r, mut cs, mut rs) = self.grid.unwrap_or((1, 1, 0.0, 0.0));
            s.num(70, &mut c)?;
            s.num(71, &mut r)?;
            s.num(44, &mut cs)?;
            s.num(45, &mut rs)?;
            self.grid = Some((c, r, cs, rs));
        }
        s.extrusion(&mut self.extrusion)
    }
}

impl DxfBody for Polyline2d {
    fn dxf<S: DxfIo>(&mut self, s: &mut S, _: &BodyCtx) -> Result<()> {
        s.subclass("AcDb2dPolyline")?;
        let mut follow = 1i16;
        s.num(66, &mut follow)?;
        let mut origin = Point2::default();
        s.point_elev(10, &mut origin, &mut self.elevation)?;
        s.num_or(39, &mut self.thickness, 0.0)?;
        s.num(70, &mut self.flags)?;
        s.num_or(40, &mut self.start_width, 0.0)?;
        s.num_or(41, &mut self.end_width, 0.0)?;
        s.num_or(75, &mut self.curve_type, 0)?;
        s.extrusion(&mut self.extrusion)
    }
}

impl DxfBody for Polyline3d {
    fn dxf<S: DxfIo>(&mut self, s: &mut S, _: &BodyCtx) -> Result<()> {
        s.subclass("AcDb3dPolyline")?;
        let mut follow = 1i16;
        s.num(66, &mut follow)?;
        let mut origin = Point3::default();
        s.point(10, &mut origin)?;
        // DWG: spline flags (1 = quadratic, 2 = cubic) and closed flags (1).
        let mut flags =
            8 | (self.closed_flags as i16 & 1) | if self.spline_flags != 0 { 4 } else { 0 };
        s.num(70, &mut flags)?;
        let mut curve = match self.spline_flags {
            1 => 5,
            2 => 6,
            _ => 0,
        };
        s.num_or(75, &mut curve, 0)?;
        if s.is_reading() {
            self.closed_flags = (flags & 1) as u8;
            self.spline_flags = match curve {
                5 => 1,
                6 => 2,
                _ if flags & 4 != 0 => 2,
                _ => 0,
            };
        }
        Ok(())
    }
}

impl DxfBody for PolylinePface {
    fn dxf<S: DxfIo>(&mut self, s: &mut S, _: &BodyCtx) -> Result<()> {
        s.subclass("AcDbPolyFaceMesh")?;
        let mut follow = 1i16;
        s.num(66, &mut follow)?;
        let mut origin = Point3::default();
        s.point(10, &mut origin)?;
        let mut flags = 64i16;
        s.num(70, &mut flags)?;
        s.num(71, &mut self.num_vertices)?;
        s.num(72, &mut self.num_faces)
    }
}

impl DxfBody for PolylineMesh {
    fn dxf<S: DxfIo>(&mut self, s: &mut S, _: &BodyCtx) -> Result<()> {
        s.subclass("AcDbPolygonMesh")?;
        let mut follow = 1i16;
        s.num(66, &mut follow)?;
        let mut origin = Point3::default();
        s.point(10, &mut origin)?;
        let mut flags = self.flags | 16;
        s.num(70, &mut flags)?;
        s.num(71, &mut self.m_count)?;
        s.num(72, &mut self.n_count)?;
        s.num_or(73, &mut self.m_density, 0)?;
        s.num_or(74, &mut self.n_density, 0)?;
        s.num_or(75, &mut self.curve_type, 0)?;
        if s.is_reading() {
            self.flags = flags & !16;
        }
        Ok(())
    }
}

impl DxfBody for Vertex2d {
    fn dxf<S: DxfIo>(&mut self, s: &mut S, _: &BodyCtx) -> Result<()> {
        s.subclass("AcDbVertex")?;
        s.subclass("AcDb2dVertex")?;
        s.point(10, &mut self.point)?;
        if !self.widths_combined || s.is_reading() {
            s.num_or(40, &mut self.start_width, 0.0)?;
            s.num_or(41, &mut self.end_width, 0.0)?;
        } else {
            let mut w = self.start_width;
            s.num_or(40, &mut w, 0.0)?;
            s.num_or(41, &mut w, 0.0)?;
        }
        s.num_or(42, &mut self.bulge, 0.0)?;
        if s.version() >= Version::R2010 {
            s.num_or(91, &mut self.vertex_id, 0)?;
        }
        s.num(70, &mut self.flags)?;
        s.angle_or0(50, &mut self.tangent_dir)
    }
}

impl DxfBody for Vertex3d {
    fn dxf<S: DxfIo>(&mut self, s: &mut S, cx: &BodyCtx) -> Result<()> {
        s.subclass("AcDbVertex")?;
        let (class, bits) = match cx.type_name {
            "VERTEX_MESH" => ("AcDbPolygonMeshVertex", 64),
            "VERTEX_PFACE" => ("AcDbPolyFaceMeshVertex", 64 | 128),
            _ => ("AcDb3dPolylineVertex", 32),
        };
        s.subclass(class)?;
        s.point(10, &mut self.point)?;
        let mut flags = self.flags as i16 | bits;
        s.num(70, &mut flags)?;
        if s.is_reading() {
            self.flags = flags as u8;
        }
        Ok(())
    }
}

impl DxfBody for VertexPfaceFace {
    fn dxf<S: DxfIo>(&mut self, s: &mut S, _: &BodyCtx) -> Result<()> {
        s.subclass("AcDbFaceRecord")?;
        let mut origin = Point3::default();
        s.point(10, &mut origin)?;
        let mut flags = 128i16;
        s.num(70, &mut flags)?;
        for (i, x) in self.indices.iter_mut().enumerate() {
            s.num_or(71 + i as i16, x, 0)?;
        }
        Ok(())
    }
}

impl DxfBody for LwPolyline {
    fn dxf<S: DxfIo>(&mut self, s: &mut S, _: &BodyCtx) -> Result<()> {
        s.subclass("AcDbPolyline")?;
        let mut n = self.points.len() as i32;
        s.num(90, &mut n)?;
        // DXF: closed 1, plinegen 128. DWG: closed 512, plinegen 256, the rest
        // say which optional fields are stored.
        let mut flags =
            (self.flags & 512 != 0) as i16 | if self.flags & 256 != 0 { 128 } else { 0 };
        s.num(70, &mut flags)?;
        s.num(43, &mut self.const_width)?;
        s.num_or(38, &mut self.elevation, 0.0)?;
        s.num_or(39, &mut self.thickness, 0.0)?;
        let n = if s.is_reading() {
            n.clamp(0, 1 << 24) as usize
        } else {
            self.points.len()
        };
        if s.is_reading() {
            self.points = vec![Point2::default(); n];
            self.bulges.clear();
            self.widths.clear();
            self.vertex_ids.clear();
        }
        let has_widths = !self.widths.is_empty();
        let has_bulges = !self.bulges.is_empty();
        let has_ids = !self.vertex_ids.is_empty();
        let (mut bulges, mut widths, mut ids) = (Vec::new(), Vec::new(), Vec::new());
        for i in 0..n {
            s.point2(10, &mut self.points[i])?;
            let mut w = self.widths.get(i).copied().unwrap_or_default();
            let mut b = self.bulges.get(i).copied().unwrap_or(0.0);
            let mut id = self.vertex_ids.get(i).copied().unwrap_or(0);
            if s.is_reading() {
                s.num(40, &mut w.x)?;
                s.num(41, &mut w.y)?;
                s.num(42, &mut b)?;
                s.num(91, &mut id)?;
            } else {
                if has_widths {
                    s.num(40, &mut w.x)?;
                    s.num(41, &mut w.y)?;
                }
                if has_bulges {
                    s.num_or(42, &mut b, 0.0)?;
                }
                if has_ids && s.version() >= Version::R2010 {
                    s.num(91, &mut id)?;
                }
            }
            widths.push(w);
            bulges.push(b);
            ids.push(id);
        }
        s.extrusion(&mut self.extrusion)?;
        if s.is_reading() {
            if widths.iter().any(|w| *w != Point2::default()) {
                self.widths = widths;
            }
            if bulges.iter().any(|&b| b != 0.0) {
                self.bulges = bulges;
            }
            if ids.iter().any(|&i| i != 0) {
                self.vertex_ids = ids;
            }
            self.flags = lwpolyline_flags(self, flags);
        }
        Ok(())
    }
}

/// The DWG flag word for an LWPOLYLINE's data.
pub fn lwpolyline_flags(l: &LwPolyline, dxf_flags: i16) -> i16 {
    let mut f = 0;
    if dxf_flags & 1 != 0 {
        f |= 512;
    }
    if dxf_flags & 128 != 0 {
        f |= 256;
    }
    if l.const_width != 0.0 {
        f |= 4;
    }
    if l.elevation != 0.0 {
        f |= 8;
    }
    if l.thickness != 0.0 {
        f |= 2;
    }
    if l.extrusion != Point3::Z_AXIS {
        f |= 1;
    }
    if !l.bulges.is_empty() {
        f |= 16;
    }
    if !l.widths.is_empty() {
        f |= 32;
    }
    if !l.vertex_ids.is_empty() {
        f |= 1024;
    }
    f
}

impl DxfBody for Ellipse {
    fn dxf<S: DxfIo>(&mut self, s: &mut S, _: &BodyCtx) -> Result<()> {
        s.subclass("AcDbEllipse")?;
        s.point(10, &mut self.center)?;
        s.point(11, &mut self.major_axis)?;
        s.extrusion(&mut self.extrusion)?;
        s.num(40, &mut self.axis_ratio)?;
        s.num(41, &mut self.start_angle)?;
        s.num(42, &mut self.end_angle)
    }
}

impl DxfBody for Ray {
    fn dxf<S: DxfIo>(&mut self, s: &mut S, cx: &BodyCtx) -> Result<()> {
        s.subclass(if cx.type_name == "XLINE" {
            "AcDbXline"
        } else {
            "AcDbRay"
        })?;
        s.point(10, &mut self.point)?;
        s.point(11, &mut self.vector)
    }
}

impl DxfBody for Spline {
    fn dxf<S: DxfIo>(&mut self, s: &mut S, _: &BodyCtx) -> Result<()> {
        s.subclass("AcDbSpline")?;
        let planar = self
            .control_points
            .iter()
            .map(|c| c.point.z)
            .chain(self.fit_points.iter().map(|p| p.z))
            .all(|z| z == 0.0);
        let mut flags = self.closed as i16
            | (self.periodic as i16) << 1
            | (self.rational as i16) << 2
            | (planar as i16) << 3;
        s.num(70, &mut flags)?;
        s.num(71, &mut self.degree)?;
        let mut nk = self.knots.len() as i32;
        let mut nc = self.control_points.len() as i32;
        let mut nf = self.fit_points.len() as i32;
        s.num(72, &mut nk)?;
        s.num(73, &mut nc)?;
        s.num(74, &mut nf)?;
        s.num_or(42, &mut self.knot_tolerance, 0.0)?;
        s.num_or(43, &mut self.control_tolerance, 0.0)?;
        s.num_or(44, &mut self.fit_tolerance, 0.0)?;
        if !self.fit_points.is_empty() || s.is_reading() {
            s.point_or(12, &mut self.start_tangent, Point3::default())?;
            s.point_or(13, &mut self.end_tangent, Point3::default())?;
        }
        s.repeated(40, &mut self.knots, |s, k| s.num(40, k))?;
        let weighted = self.rational;
        if s.is_reading() {
            self.weighted = false;
            self.control_points.clear();
            while s.exists(10, false) {
                let mut c = ControlPoint {
                    weight: 1.0,
                    ..Default::default()
                };
                s.point(10, &mut c.point)?;
                self.control_points.push(c);
            }
            let mut weights = Vec::new();
            s.repeated(41, &mut weights, |s, w: &mut f64| s.num(41, w))?;
            for (c, w) in self.control_points.iter_mut().zip(&weights) {
                c.weight = *w;
            }
            self.weighted = !weights.is_empty();
        } else {
            for c in &mut self.control_points {
                s.point(10, &mut c.point)?;
            }
            if weighted {
                for c in &mut self.control_points {
                    s.num(41, &mut c.weight)?;
                }
            }
        }
        s.repeated(11, &mut self.fit_points, |s, p| s.point(11, p))?;
        if s.is_reading() {
            self.closed = flags & 1 != 0;
            self.periodic = flags & 2 != 0;
            self.rational = flags & 4 != 0;
            let fit_only = self.control_points.is_empty() && !self.fit_points.is_empty();
            self.scenario = if fit_only { 2 } else { 1 };
            if s.version() >= Version::R2013 {
                // Method: 1 fit points, 2 control points; 4 closed; 8 planar.
                self.spline_flags = if fit_only { 1 } else { 2 }
                    | if self.closed { 4 } else { 0 }
                    | (flags as i32 & 8);
                self.scenario = 1;
            }
        }
        Ok(())
    }
}

impl DxfBody for Mtext {
    fn dxf<S: DxfIo>(&mut self, s: &mut S, _: &BodyCtx) -> Result<()> {
        let v = s.version();
        s.subclass("AcDbMText")?;
        s.point(10, &mut self.insertion)?;
        s.num(40, &mut self.text_height)?;
        s.num(41, &mut self.rect_width)?;
        if v >= Version::R2007 {
            s.num(46, &mut self.rect_height)?;
        }
        s.num(71, &mut self.attachment)?;
        s.num(72, &mut self.drawing_direction)?;
        long_text(s, &mut self.text)?;
        s.name_ref_or(7, &mut self.style, NameTable::Style, "Standard")?;
        s.extrusion(&mut self.extrusion)?;
        if s.is_reading() {
            self.x_axis = Point3::new(1.0, 0.0, 0.0);
        }
        s.point_or(11, &mut self.x_axis, Point3::new(1.0, 0.0, 0.0))?;
        s.num(42, &mut self.extents_width)?;
        s.num(43, &mut self.extents_height)?;
        if v >= Version::R2000 {
            s.num(73, &mut self.linespacing_style)?;
            s.num(44, &mut self.linespacing_factor)?;
        }
        if v >= Version::R2004 && (self.background_flags != 0 || s.is_reading()) {
            s.num_or(90, &mut self.background_flags, 0)?;
            if self.background_flags != 0 || s.exists(63, false) {
                s.cm_color(63, 421, &mut self.background_color)?;
                s.num(45, &mut self.background_scale)?;
                s.num(441, &mut self.background_transparency)?;
            }
        }
        Ok(())
    }
}

/// A long string as `3` chunks of 250 characters followed by a final `1`.
pub fn long_text<S: DxfIo>(s: &mut S, text: &mut String) -> Result<()> {
    if s.is_reading() {
        let mut parts = Vec::new();
        s.repeated(3, &mut parts, |s, p: &mut String| s.str(3, p))?;
        let mut last = String::new();
        s.str(1, &mut last)?;
        *text = parts.concat() + &last;
        return Ok(());
    }
    let chars: Vec<char> = text.chars().collect();
    let mut chunks: Vec<String> = chars.chunks(250).map(|c| c.iter().collect()).collect();
    let mut last = chunks.pop().unwrap_or_default();
    for c in &mut chunks {
        s.str(3, c)?;
    }
    s.str(1, &mut last)
}

// ---------------------------------------------------------------------------
// Non-entity objects.

impl DxfBody for Dictionary {
    fn dxf<S: DxfIo>(&mut self, s: &mut S, cx: &BodyCtx) -> Result<()> {
        let v = s.version();
        s.subclass("AcDbDictionary")?;
        if v >= Version::R2000 {
            s.num_or(280, &mut self.hard_owner, 0)?;
        }
        s.num(281, &mut self.cloning_flag)?;
        let code = if self.hard_owner != 0 { 360 } else { 350 };
        if s.is_reading() {
            self.entries.clear();
            while s.exists(3, false) {
                let mut name = String::new();
                s.str(3, &mut name)?;
                let mut h = HandleRef::default();
                let c = if s.has(360, false) { 360 } else { 350 };
                s.handle(c, &mut h)?;
                if c == 360 {
                    self.hard_owner = 1;
                }
                self.entries.push((name, h));
            }
        } else {
            for (name, h) in &mut self.entries {
                s.str(3, name)?;
                s.handle(code, h)?;
            }
        }
        if cx.type_name.contains("WDFLT") {
            s.subclass("AcDbDictionaryWithDefault")?;
            s.handle_option(340, &mut self.default_entry)?;
        }
        Ok(())
    }
}

impl DxfBody for DictionaryVar {
    fn dxf<S: DxfIo>(&mut self, s: &mut S, _: &BodyCtx) -> Result<()> {
        s.subclass("DictionaryVariables")?;
        s.num(280, &mut self.int_value)?;
        s.str(1, &mut self.value)
    }
}

impl DxfBody for Group {
    fn dxf<S: DxfIo>(&mut self, s: &mut S, _: &BodyCtx) -> Result<()> {
        s.subclass("AcDbGroup")?;
        s.str(300, &mut self.name)?;
        s.num(70, &mut self.unnamed)?;
        s.num(71, &mut self.selectable)?;
        s.repeated(340, &mut self.entities, |s, h| s.handle(340, h))
    }
}

impl DxfBody for MlineStyle {
    fn dxf<S: DxfIo>(&mut self, s: &mut S, _: &BodyCtx) -> Result<()> {
        s.subclass("AcDbMlineStyle")?;
        s.str(2, &mut self.name)?;
        s.num(70, &mut self.flags)?;
        s.str(3, &mut self.description)?;
        s.cm_color(62, 420, &mut self.fill_color)?;
        s.angle(51, &mut self.start_angle)?;
        s.angle(52, &mut self.end_angle)?;
        s.list(71, &mut self.elements, |s, e| {
            s.num(49, &mut e.offset)?;
            s.cm_color(62, 420, &mut e.color)?;
            s.name_ref(6, &mut e.ltype, NameTable::Ltype)
        })
    }
}

impl DxfBody for Scale {
    fn dxf<S: DxfIo>(&mut self, s: &mut S, _: &BodyCtx) -> Result<()> {
        s.subclass("AcDbScale")?;
        s.num(70, &mut self.unknown)?;
        s.str(300, &mut self.name)?;
        s.num(140, &mut self.paper_units)?;
        s.num(141, &mut self.drawing_units)?;
        s.num(290, &mut self.has_unit_scale)
    }
}

impl DxfBody for Placeholder {
    fn dxf<S: DxfIo>(&mut self, _: &mut S, _: &BodyCtx) -> Result<()> {
        Ok(())
    }
}

fn plot_settings<S: DxfIo>(s: &mut S, p: &mut PlotSettings) -> Result<()> {
    let v = s.version();
    s.subclass("AcDbPlotSettings")?;
    s.str(1, &mut p.page_setup_name)?;
    s.str(2, &mut p.printer_config)?;
    s.str(4, &mut p.paper_size)?;
    s.str(6, &mut p.plot_view_name)?;
    for (i, m) in p.margins.iter_mut().enumerate() {
        s.num(40 + i as i16, m)?;
    }
    s.num(44, &mut p.paper_width)?;
    s.num(45, &mut p.paper_height)?;
    s.num(46, &mut p.plot_origin.x)?;
    s.num(47, &mut p.plot_origin.y)?;
    s.num(48, &mut p.window_min.x)?;
    s.num(49, &mut p.window_min.y)?;
    s.num(140, &mut p.window_max.x)?;
    s.num(141, &mut p.window_max.y)?;
    s.num(142, &mut p.real_world_units)?;
    s.num(143, &mut p.drawing_units)?;
    s.num(70, &mut p.plot_layout_flags)?;
    s.num(72, &mut p.paper_units)?;
    s.num(73, &mut p.plot_rotation)?;
    s.num(74, &mut p.plot_type)?;
    s.str(7, &mut p.style_sheet)?;
    s.num(75, &mut p.scale_type)?;
    s.num(147, &mut p.scale_factor)?;
    s.num(148, &mut p.paper_image_origin.x)?;
    s.num(149, &mut p.paper_image_origin.y)?;
    if v >= Version::R2004 {
        s.num(76, &mut p.shade_plot_mode)?;
        s.num(77, &mut p.shade_plot_res_level)?;
        s.num(78, &mut p.shade_plot_custom_dpi)?;
    }
    Ok(())
}

impl DxfBody for Layout {
    fn dxf<S: DxfIo>(&mut self, s: &mut S, _: &BodyCtx) -> Result<()> {
        let v = s.version();
        plot_settings(s, &mut self.plot)?;
        s.subclass("AcDbLayout")?;
        s.str(1, &mut self.name)?;
        s.num(70, &mut self.flags)?;
        s.num(71, &mut self.tab_order)?;
        s.point2(10, &mut self.limits_min)?;
        s.point2(11, &mut self.limits_max)?;
        s.point(12, &mut self.insertion_base)?;
        s.point(14, &mut self.extents_min)?;
        s.point(15, &mut self.extents_max)?;
        s.num(146, &mut self.elevation)?;
        s.point(13, &mut self.ucs_origin)?;
        s.point(16, &mut self.ucs_x_axis)?;
        s.point(17, &mut self.ucs_y_axis)?;
        s.num(76, &mut self.ortho_view_type)?;
        s.handle(330, &mut self.paper_space_block)?;
        s.handle_opt(331, &mut self.last_active_viewport)?;
        s.handle_opt(345, &mut self.named_ucs)?;
        s.handle_opt(346, &mut self.base_ucs)?;
        if v >= Version::R2004 {
            s.handle_opt(333, &mut self.plot_view)?;
        }
        if v >= Version::R2007 {
            s.handle_opt(348, &mut self.visual_style)?;
        }
        Ok(())
    }
}
