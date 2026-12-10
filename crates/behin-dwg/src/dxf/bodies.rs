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
    /// The drawing codepage (pre-R2007 strings in binary data).
    pub codepage: crate::text::Codepage,
    /// The version the body's raw data (XRECORD data, LTYPE text area) is
    /// stored in: the source drawing's when writing DXF, the target's when
    /// reading (which may differ from the DXF version being written/read).
    pub data_version: Version,
    /// REGION/3DSOLID/BODY: the SAB data, when it is kept outside the object
    /// (R2013+ DataStorage; DXF R2013+ ACDSDATA) or in binary form.
    pub acis_sab: Option<&'a [u8]>,
    /// The object's handle.
    pub handle: Option<u64>,
}

/// An object body whose DXF tags are described once, for both writing and reading, through [`DxfIo`].
pub trait DxfBody {
    /// Writes the body's type-specific tags to `s`, or reads them from it.
    fn dxf<S: DxfIo>(&mut self, s: &mut S, cx: &BodyCtx) -> Result<()>;
}

// ---------------------------------------------------------------------------
// Table records.

/// Group 70 of a table record: type-specific `flags` plus the xref bits.
/// The DWG "64-flag" is set on almost every record, but AutoCAD does not
/// write it to DXF; reading sets it again (it is only stored before R2007).
fn entry_flags<S: DxfIo>(s: &mut S, e: &mut TableEntry, flags: &mut i16) -> Result<()> {
    let mut f = *flags | if e.xref_dependent { 16 } else { 0 };
    s.num(70, &mut f)?;
    if s.is_reading() {
        e.xref_dependent = f & 16 != 0;
        e.flag64 = true;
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
            // The second flag is "off" (the spec calls it "on").
            let f = self.r13_flags;
            (f[0], !f[1], f[2], f[3])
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
                self.r13_flags = [flags & 1 != 0, !on, flags & 2 != 0, flags & 4 != 0];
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
    fn dxf<S: DxfIo>(&mut self, s: &mut S, cx: &BodyCtx) -> Result<()> {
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
        let wide = cx.data_version >= Version::R2007;
        for d in &mut self.dashes {
            s.num(49, &mut d.length)?;
            s.num(74, &mut d.shape_flag)?;
            if s.is_reading() {
                // A simple dash has none of these: take them only while the
                // next unread tag is one, in any order. Searching the record
                // would take a later dash's.
                d.scale = 1.0;
                let mut text = String::new();
                loop {
                    if s.has(75, false) {
                        s.num(75, &mut d.shape_code)?;
                    } else if s.has(340, false) {
                        s.handle(340, &mut d.shapefile)?;
                    } else if s.has(46, false) {
                        s.num(46, &mut d.scale)?;
                    } else if s.has(50, false) {
                        s.angle(50, &mut d.rotation)?;
                    } else if s.has(44, false) {
                        s.num(44, &mut d.offset.x)?;
                    } else if s.has(45, false) {
                        s.num(45, &mut d.offset.y)?;
                    } else if s.has(9, false) {
                        s.str(9, &mut text)?;
                    } else {
                        break;
                    }
                }
                // Text dashes: the text lives in the strings area at the
                // offset held in the shape code.
                if !text.is_empty() {
                    d.shape_flag |= 2;
                    d.shape_code = ltype_put_text(&mut self.strings_area, &text, wide, v);
                }
            } else if d.shape_flag != 0 {
                let mut code = if d.shape_flag & 2 == 0 {
                    d.shape_code
                } else {
                    0
                };
                s.num(75, &mut code)?;
                s.handle_opt(340, &mut d.shapefile)?;
                s.num_or(46, &mut d.scale, 1.0)?;
                s.angle(50, &mut d.rotation)?;
                s.num(44, &mut d.offset.x)?;
                s.num(45, &mut d.offset.y)?;
                if d.shape_flag & 2 != 0 {
                    let mut text = ltype_text(&self.strings_area, d.shape_code, wide);
                    s.str_opt(9, &mut text)?;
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

/// DXF 71 (perspective 1, front clip 2, back clip 4, front clip not at eye
/// 16) ⇄ the four DWG view-mode bits (stored first-read in bit 3; the last is
/// "front clip at eye").
fn view_mode<S: DxfIo>(s: &mut S, vm: &mut u8) -> Result<()> {
    let m = *vm as i16;
    let mut dxf =
        (m >> 3 & 1) | (m >> 2 & 1) << 1 | (m >> 1 & 1) << 2 | if m & 1 == 0 { 16 } else { 0 };
    s.num(71, &mut dxf)?;
    if s.is_reading() {
        *vm = ((dxf & 1) << 3 | (dxf >> 1 & 1) << 2 | (dxf >> 2 & 1) << 1 | (dxf & 16 == 0) as i16)
            as u8;
    }
    Ok(())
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
        view_mode(s, &mut self.view_mode)?;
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
        view_mode(s, &mut self.view_mode)?;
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
            let mut val = match self.vars.get(var.name) {
                Some(v) if !s.is_reading() => v.clone(),
                _ => Value::default_for(var.ty),
            };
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
    if let Some(p) = prompt {
        s.str(3, p)?;
    }
    s.str(2, &mut a.tag)?;
    s.num(70, &mut a.flags)?;
    s.num_or(73, &mut a.field_length, 0)?;
    s.num_or(74, &mut a.text.vertical_alignment, 0)?;
    if v >= Version::R2007 {
        s.num(280, &mut a.lock_position)?;
    }
    if v >= Version::R2018 {
        // 1 single line, 2 multiline, 4 multiline attribute definition.
        let mut t = a.attribute_type.max(1);
        s.num(71, &mut t)?;
        a.attribute_type = t;
        let mut zero = 0i16;
        s.num(72, &mut zero)?;
        let mut z = a.text.elevation;
        let mut p = a.text.alignment;
        s.point_elev(11, &mut p, &mut z)?;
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
                // Each is optional and belongs to the point before it: take
                // them only while the next unread tag is one, in any order.
                // Searching the subclass instead would take a later vertex's
                // value, and scan the whole list for every absent one.
                loop {
                    if s.has(40, false) {
                        s.num(40, &mut w.x)?;
                    } else if s.has(41, false) {
                        s.num(41, &mut w.y)?;
                    } else if s.has(42, false) {
                        s.num(42, &mut b)?;
                    } else if s.has(91, false) {
                        s.num(91, &mut id)?;
                    } else {
                        break;
                    }
                }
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
        // A fit-point spline gets the control points DXF readers expect.
        let mut fitted = false;
        if !s.is_reading()
            && self.control_points.is_empty()
            && !self.fit_points.is_empty()
            && let Some((knots, ctrl)) = super::spline_fit::interpolate(
                &self.fit_points,
                self.start_tangent,
                self.end_tangent,
                self.knot_parameter,
            )
        {
            self.knots = knots;
            self.control_points = ctrl
                .into_iter()
                .map(|point| ControlPoint { point, weight: 1.0 })
                .collect();
            if self.knot_tolerance == 0.0 {
                self.knot_tolerance = 1e-10;
            }
            if self.control_tolerance == 0.0 {
                self.control_tolerance = 1e-10;
            }
            fitted = true;
        }
        let planar = self
            .control_points
            .iter()
            .map(|c| c.point.z)
            .chain(self.fit_points.iter().map(|p| p.z))
            .all(|z| z == 0.0);
        let mut flags = self.closed as i16
            | (self.periodic as i16) << 1
            | (self.rational as i16) << 2
            | (planar as i16) << 3
            // As AutoCAD and the ODA write fit-point splines.
            | if fitted { 1024 | 32 } else { 0 };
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
            // DWG keeps either the fit data or the control data. A fit-point
            // spline (the control points are derived) keeps its fit data.
            let fit = !self.fit_points.is_empty();
            if fit {
                self.control_points.clear();
                self.knots.clear();
                self.weighted = false;
                self.knot_tolerance = 0.0;
                self.control_tolerance = 0.0;
            }
            let fit_only = fit;
            self.scenario = if fit_only { 2 } else { 1 };
            if s.version() >= Version::R2013 {
                // §20.4.40: 1 method fit points, 2 show CV frame, 4 closed,
                // 8 use knot parameter. A spline with fit data uses the knot
                // parameter (chord by default, as the ODA writes it); one
                // without has a custom knot vector.
                self.spline_flags =
                    if fit_only { 1 | 8 } else { 0 } | if self.closed { 4 } else { 0 };
                self.knot_parameter = if fit_only { 0 } else { 15 };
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
        // R14 stores the hard-owner flag in its "unknown" byte (see ERRATA.md).
        let hard = if v >= Version::R2000 {
            self.hard_owner
        } else {
            self.r14_unknown
        };
        if v >= Version::R2000 {
            s.num_or(280, &mut self.hard_owner, 0)?;
            s.num(281, &mut self.cloning_flag)?;
        }
        let code = if hard != 0 { 360 } else { 350 };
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
                    if v == Version::R14 {
                        self.r14_unknown = 1;
                    }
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
            if s.version() >= Version::R2018 {
                return s.name_ref(6, &mut e.ltype, NameTable::Ltype);
            }
            // Before R2018 the linetype is an index (32767 BYLAYER, 32766 BYBLOCK).
            let mut name = match e.ltype_index {
                32767 | -1 => "BYLAYER".to_string(),
                32766 | -2 => "BYBLOCK".to_string(),
                i => s
                    .names()
                    .nth(NameTable::Ltype, i.max(0) as usize)
                    .and_then(|h| s.names().name_of(h))
                    .unwrap_or_else(|| "BYLAYER".into()),
            };
            s.str(6, &mut name)?;
            if s.is_reading() {
                e.ltype_index = match name.to_uppercase().as_str() {
                    "BYLAYER" | "" => 32767,
                    "BYBLOCK" => 32766,
                    _ => s
                        .names()
                        .handle_of(NameTable::Ltype, &name)
                        .and_then(|h| s.names().index_of(NameTable::Ltype, h))
                        .map_or(32767, |i| i as i16),
                };
            }
            Ok(())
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

// ---------------------------------------------------------------------------
// Batch 2: dimensions, viewports, hatches, xrecords and the rest.

impl DxfBody for Dimension {
    fn dxf<S: DxfIo>(&mut self, s: &mut S, _: &BodyCtx) -> Result<()> {
        let v = s.version();
        let c = &mut self.common;
        s.subclass("AcDbDimension")?;
        if v >= Version::R2010 {
            s.num(280, &mut c.version)?;
        }
        s.name_ref(2, &mut self.block, NameTable::Block)?;
        // The definition point (10) is stored with each kind in DWG.
        let mut def_point = match &self.kind {
            DimKind::Ordinate { pt10, .. }
            | DimKind::Linear { pt10, .. }
            | DimKind::Aligned { pt10, .. }
            | DimKind::Angular3Pt { pt10, .. }
            | DimKind::Angular2Line { pt10, .. }
            | DimKind::Radius { pt10, .. }
            | DimKind::Diameter { pt10, .. }
            | DimKind::Arc { pt10, .. }
            | DimKind::LargeRadial { pt10, .. } => *pt10,
        };
        s.point(10, &mut def_point)?;
        s.point_elev(11, &mut c.text_midpoint, &mut c.elevation)?;
        let (kind_code, flags2) = match &self.kind {
            DimKind::Linear { .. } => (0, 0),
            DimKind::Aligned { .. } => (1, 0),
            DimKind::Angular2Line { .. } => (2, 0),
            DimKind::Diameter { .. } => (3, 0),
            DimKind::Radius { .. } => (4, 0),
            DimKind::Angular3Pt { .. } => (5, 0),
            DimKind::Ordinate { flags2, .. } => (6, *flags2),
            DimKind::Arc { .. } => (8, 0),
            DimKind::LargeRadial { .. } => (9, 0),
        };
        let mut flags = kind_code
            | if c.flags1 & 2 != 0 { 32 } else { 0 }
            | if c.flags1 & 1 == 0 { 128 } else { 0 }
            | if flags2 & 1 != 0 { 64 } else { 0 };
        s.num(70, &mut flags)?;
        if v >= Version::R2000 {
            s.num(71, &mut c.attachment_point)?;
            s.num_or(72, &mut c.linespacing_style, 1)?;
            s.num_or(41, &mut c.linespacing_factor, 1.0)?;
            s.num(42, &mut c.actual_measurement)?;
        }
        if v >= Version::R2007 {
            s.num(73, &mut c.unknown)?;
            s.num(74, &mut c.flip_arrow1)?;
            s.num(75, &mut c.flip_arrow2)?;
        }
        s.str_opt(1, &mut c.user_text)?;
        s.angle_or0(53, &mut c.text_rotation)?;
        s.angle_or0(51, &mut c.horizontal_direction)?;
        s.extrusion(&mut c.extrusion)?;
        s.name_ref(3, &mut self.dimstyle, NameTable::DimStyle)?;
        if s.is_reading() {
            c.flags1 = (flags & 128 == 0) as u8 | if flags & 32 != 0 { 2 } else { 0 };
            if c.linespacing_factor == 0.0 {
                c.linespacing_factor = 1.0;
                c.linespacing_style = 1;
            }
            c.insert_scale = Point3::new(1.0, 1.0, 1.0);
        }
        let read = s.is_reading();
        match &mut self.kind {
            DimKind::Linear {
                pt13,
                pt14,
                ext_line_rotation,
                dim_rotation,
                ..
            } => {
                s.subclass("AcDbAlignedDimension")?;
                let mut p12 = Point3::new(c.pt12.x, c.pt12.y, 0.0);
                s.point_or(12, &mut p12, Point3::default())?;
                c.pt12 = Point2 { x: p12.x, y: p12.y };
                s.point(13, pt13)?;
                s.point(14, pt14)?;
                s.angle_or0(50, dim_rotation)?;
                s.angle_or0(52, ext_line_rotation)?;
                s.subclass("AcDbRotatedDimension")?;
            }
            DimKind::Aligned {
                pt13,
                pt14,
                ext_line_rotation,
                ..
            } => {
                s.subclass("AcDbAlignedDimension")?;
                let mut p12 = Point3::new(c.pt12.x, c.pt12.y, 0.0);
                s.point_or(12, &mut p12, Point3::default())?;
                c.pt12 = Point2 { x: p12.x, y: p12.y };
                s.point(13, pt13)?;
                s.point(14, pt14)?;
                s.angle_or0(52, ext_line_rotation)?;
            }
            DimKind::Angular3Pt {
                pt13, pt14, pt15, ..
            } => {
                s.subclass("AcDb3PointAngularDimension")?;
                s.point(13, pt13)?;
                s.point(14, pt14)?;
                s.point(15, pt15)?;
            }
            DimKind::Angular2Line {
                pt16,
                pt13,
                pt14,
                pt15,
                ..
            } => {
                s.subclass("AcDb2LineAngularDimension")?;
                s.point(13, pt13)?;
                s.point(14, pt14)?;
                s.point(15, pt15)?;
                s.point2z(16, pt16)?;
            }
            DimKind::Radius {
                pt15,
                leader_length,
                ..
            } => {
                s.subclass("AcDbRadialDimension")?;
                s.point(15, pt15)?;
                s.num(40, leader_length)?;
            }
            DimKind::Diameter {
                pt15,
                leader_length,
                ..
            } => {
                s.subclass("AcDbDiametricDimension")?;
                s.point(15, pt15)?;
                s.num(40, leader_length)?;
            }
            DimKind::Ordinate {
                pt13, pt14, flags2, ..
            } => {
                s.subclass("AcDbOrdinateDimension")?;
                s.point(13, pt13)?;
                s.point(14, pt14)?;
                if read {
                    *flags2 = (flags & 64 != 0) as u8;
                }
            }
            DimKind::Arc {
                pt13,
                pt14,
                pt15,
                is_partial,
                start_angle,
                end_angle,
                has_leader,
                pt16,
                pt17,
                ..
            } => {
                s.subclass("AcDbArcDimension")?;
                s.point(13, pt13)?;
                s.point(14, pt14)?;
                s.point(15, pt15)?;
                s.num(70, is_partial)?;
                s.num(40, start_angle)?;
                s.num(41, end_angle)?;
                s.num(71, has_leader)?;
                s.point(16, pt16)?;
                s.point(17, pt17)?;
            }
            DimKind::LargeRadial {
                pt13,
                unknown,
                pt14,
                pt15,
                ..
            } => {
                s.subclass("AcDbRadialDimensionLarge")?;
                s.point(13, pt13)?;
                s.point(14, pt14)?;
                s.point(15, pt15)?;
                s.num(40, unknown)?;
            }
        }
        if read {
            match &mut self.kind {
                DimKind::Ordinate { pt10, .. }
                | DimKind::Linear { pt10, .. }
                | DimKind::Aligned { pt10, .. }
                | DimKind::Angular3Pt { pt10, .. }
                | DimKind::Angular2Line { pt10, .. }
                | DimKind::Radius { pt10, .. }
                | DimKind::Diameter { pt10, .. }
                | DimKind::Arc { pt10, .. }
                | DimKind::LargeRadial { pt10, .. } => *pt10 = def_point,
            }
        }
        Ok(())
    }
}

/// An extrusion that AutoCAD writes even when it is the Z axis.
fn extrusion_always<S: DxfIo>(s: &mut S, v: &mut Point3) -> Result<()> {
    if s.is_reading() {
        return s.extrusion(v);
    }
    let mut p = if *v == Point3::default() {
        Point3::Z_AXIS
    } else {
        *v
    };
    s.point(210, &mut p)
}

/// The DIMENSION type for a DXF group 70 (reading): the DWG type name.
pub fn dimension_type_name(dxf_type: &str, flags: i16) -> &'static str {
    match dxf_type {
        "ARC_DIMENSION" => "ARC_DIMENSION",
        "LARGE_RADIAL_DIMENSION" => "LARGE_RADIAL_DIMENSION",
        _ => match flags & 15 {
            0 => "DIMENSION_LINEAR",
            1 => "DIMENSION_ALIGNED",
            2 => "DIMENSION_ANG2LN",
            3 => "DIMENSION_DIAMETER",
            4 => "DIMENSION_RADIUS",
            5 => "DIMENSION_ANG3PT",
            6 => "DIMENSION_ORDINATE",
            _ => "DIMENSION_LINEAR",
        },
    }
}

impl DxfBody for Viewport {
    fn dxf<S: DxfIo>(&mut self, s: &mut S, _: &BodyCtx) -> Result<()> {
        let v = s.version();
        s.subclass("AcDbViewport")?;
        s.point(10, &mut self.center)?;
        s.num(40, &mut self.width)?;
        s.num(41, &mut self.height)?;
        // Status and id are assigned by AutoCAD when the drawing is opened.
        let (mut status, mut id) = (1i16, 2i16);
        s.num(68, &mut status)?;
        s.num(69, &mut id)?;
        if v >= Version::R2000 {
            s.point2(12, &mut self.view_center)?;
            s.point2(13, &mut self.snap_base)?;
            s.point2(14, &mut self.snap_spacing)?;
            s.point2(15, &mut self.grid_spacing)?;
            s.point(16, &mut self.view_direction)?;
            s.point(17, &mut self.view_target)?;
            s.num(42, &mut self.lens_length)?;
            s.num(43, &mut self.front_clip)?;
            s.num(44, &mut self.back_clip)?;
            s.num(45, &mut self.view_height)?;
            s.angle(50, &mut self.snap_angle)?;
            s.angle(51, &mut self.twist_angle)?;
            s.num(72, &mut self.circle_zoom)?;
            s.repeated(331, &mut self.frozen_layers, |s, h| s.handle(331, h))?;
            s.num(90, &mut self.status_flags)?;
            s.handle_opt(340, &mut self.clip_boundary)?;
            s.str(1, &mut self.style_sheet)?;
            s.num(281, &mut self.render_mode)?;
            s.num(71, &mut self.ucs_per_viewport)?;
            s.num(74, &mut self.ucs_at_origin)?;
            s.point(110, &mut self.ucs_origin)?;
            s.point(111, &mut self.ucs_x_axis)?;
            s.point(112, &mut self.ucs_y_axis)?;
            s.handle_opt(345, &mut self.named_ucs)?;
            s.handle_opt(346, &mut self.base_ucs)?;
            s.num(79, &mut self.ucs_ortho_view_type)?;
            s.num(146, &mut self.ucs_elevation)?;
        }
        if v >= Version::R2004 {
            s.num(170, &mut self.shade_plot_mode)?;
        }
        if v >= Version::R2007 {
            s.num(61, &mut self.grid_major)?;
            s.handle_opt(332, &mut self.background)?;
            s.handle_opt(333, &mut self.shade_plot)?;
            s.handle(348, &mut self.visual_style)?;
            s.num(292, &mut self.use_default_lights)?;
            s.num(282, &mut self.default_lighting_type)?;
            s.num(141, &mut self.brightness)?;
            s.num(142, &mut self.contrast)?;
            s.cm_color(63, 421, &mut self.ambient_color)?;
            s.handle_opt(361, &mut self.sun)?;
        }
        Ok(())
    }
}

fn hatch_segment<S: DxfIo>(s: &mut S, seg: &mut Segment) -> Result<()> {
    let mut kind: i16 = match seg {
        Segment::Line { .. } => 1,
        Segment::Arc { .. } => 2,
        Segment::Ellipse { .. } => 3,
        Segment::Spline { .. } => 4,
        Segment::Unknown(k) => *k as i16,
    };
    s.num(72, &mut kind)?;
    if s.is_reading() {
        *seg = match kind {
            1 => Segment::Line {
                start: Point2::default(),
                end: Point2::default(),
            },
            2 => Segment::Arc {
                center: Point2::default(),
                radius: 0.0,
                start_angle: 0.0,
                end_angle: 0.0,
                ccw: true,
            },
            3 => Segment::Ellipse {
                center: Point2::default(),
                major_end: Point2::default(),
                ratio: 0.0,
                start_angle: 0.0,
                end_angle: 0.0,
                ccw: true,
            },
            4 => Segment::Spline {
                degree: 3,
                rational: false,
                periodic: false,
                knots: Vec::new(),
                control_points: Vec::new(),
                fit_points: Vec::new(),
                start_tangent: Point2::default(),
                end_tangent: Point2::default(),
            },
            k => Segment::Unknown(k as u8),
        };
    }
    match seg {
        Segment::Line { start, end } => {
            s.point2(10, start)?;
            s.point2(11, end)?;
        }
        Segment::Arc {
            center,
            radius,
            start_angle,
            end_angle,
            ccw,
        } => {
            s.point2(10, center)?;
            s.num(40, radius)?;
            s.angle(50, start_angle)?;
            s.angle(51, end_angle)?;
            s.num(73, ccw)?;
        }
        Segment::Ellipse {
            center,
            major_end,
            ratio,
            start_angle,
            end_angle,
            ccw,
        } => {
            s.point2(10, center)?;
            s.point2(11, major_end)?;
            s.num(40, ratio)?;
            s.angle(50, start_angle)?;
            s.angle(51, end_angle)?;
            s.num(73, ccw)?;
        }
        Segment::Spline {
            degree,
            rational,
            periodic,
            knots,
            control_points,
            fit_points,
            start_tangent,
            end_tangent,
        } => {
            s.num(94, degree)?;
            s.num(73, rational)?;
            s.num(74, periodic)?;
            let mut nk = knots.len() as i32;
            let mut nc = control_points.len() as i32;
            s.num(95, &mut nk)?;
            s.num(96, &mut nc)?;
            if s.is_reading() {
                knots.clear();
                for _ in 0..nk.clamp(0, 1 << 20) {
                    let mut k = 0.0;
                    s.num(40, &mut k)?;
                    knots.push(k);
                }
                control_points.clear();
                for _ in 0..nc.clamp(0, 1 << 20) {
                    let mut p = (Point2::default(), 1.0);
                    s.point2(10, &mut p.0)?;
                    // A weight may be left out (1): read only the point's own.
                    if *rational && s.has(42, false) {
                        s.num(42, &mut p.1)?;
                    }
                    control_points.push(p);
                }
            } else {
                for k in knots.iter_mut() {
                    s.num(40, k)?;
                }
                for (p, w) in control_points.iter_mut() {
                    s.point2(10, p)?;
                    if *rational {
                        s.num(42, w)?;
                    }
                }
            }
            if s.version() >= Version::R2010 {
                // Reading: the fit data and tangents only if they follow the
                // edge. Otherwise a 97 would be the path's count of boundary
                // objects, and 12/13 the tangents of a later edge.
                let reading = s.is_reading();
                if !reading || s.has(97, false) {
                    s.list(97, fit_points, |s, p| s.point2(11, p))?;
                }
                if !reading && !fit_points.is_empty() {
                    s.point2(12, start_tangent)?;
                    s.point2(13, end_tangent)?;
                }
                if reading && s.has(12, false) {
                    s.point2(12, start_tangent)?;
                }
                if reading && s.has(13, false) {
                    s.point2(13, end_tangent)?;
                }
            }
        }
        Segment::Unknown(_) => {}
    }
    Ok(())
}

impl DxfBody for Hatch {
    fn dxf<S: DxfIo>(&mut self, s: &mut S, _: &BodyCtx) -> Result<()> {
        let v = s.version();
        s.subclass("AcDbHatch")?;
        let mut origin = Point2::default();
        s.point_elev(10, &mut origin, &mut self.elevation)?;
        extrusion_always(s, &mut self.extrusion)?;
        s.str(2, &mut self.name)?;
        s.num(70, &mut self.solid_fill)?;
        s.num(71, &mut self.associative)?;
        let mut np = self.paths.len() as i32;
        s.num(91, &mut np)?;
        let read = s.is_reading();
        if read {
            self.paths = vec![BoundaryPath::default(); np.clamp(0, 1 << 16) as usize];
            self.boundary_handles.clear();
        }
        let mut handle_at = 0usize;
        for p in &mut self.paths {
            s.num(92, &mut p.flags)?;
            if p.flags & 2 != 0 {
                s.num(72, &mut p.has_bulges)?;
                s.num(73, &mut p.closed)?;
                let mut n = p.polyline.len() as i32;
                s.num(93, &mut n)?;
                if read {
                    p.polyline = vec![(Point2::default(), 0.0); n.clamp(0, 1 << 20) as usize];
                }
                for (pt, b) in &mut p.polyline {
                    s.point2(10, pt)?;
                    // A bulge may be left out (0): read only the vertex's own.
                    if p.has_bulges && (!read || s.has(42, false)) {
                        s.num(42, b)?;
                    }
                }
            } else {
                let mut n = p.segments.len() as i32;
                s.num(93, &mut n)?;
                if read {
                    p.segments = vec![Segment::Unknown(0); n.clamp(0, 1 << 20) as usize];
                }
                for seg in &mut p.segments {
                    hatch_segment(s, seg)?;
                }
            }
            let mut nh = p.num_boundary_handles as i32;
            s.num(97, &mut nh)?;
            if read {
                p.num_boundary_handles = nh.clamp(0, 1 << 20) as usize;
                for _ in 0..p.num_boundary_handles {
                    let mut h = HandleRef::default();
                    s.handle(330, &mut h)?;
                    self.boundary_handles.push(h);
                }
            } else {
                let end = (handle_at + p.num_boundary_handles).min(self.boundary_handles.len());
                for h in &mut self.boundary_handles[handle_at..end] {
                    s.handle(330, h)?;
                }
                handle_at = end;
            }
        }
        s.num(75, &mut self.style)?;
        s.num(76, &mut self.pattern_type)?;
        if !self.solid_fill || read {
            s.angle(52, &mut self.angle)?;
            s.num(41, &mut self.scale_or_spacing)?;
            s.num(77, &mut self.double_hatch)?;
            s.list(78, &mut self.pattern_lines, |s, l| {
                s.angle(53, &mut l.angle)?;
                s.num(43, &mut l.base.x)?;
                s.num(44, &mut l.base.y)?;
                s.num(45, &mut l.offset.x)?;
                s.num(46, &mut l.offset.y)?;
                s.list(79, &mut l.dashes, |s, d| s.num(49, d))
            })?;
        }
        if self.associative || read {
            s.num_or(47, &mut self.pixel_size, 0.0)?;
        }
        s.list(98, &mut self.seed_points, |s, p| s.point2(10, p))?;
        if v >= Version::R2004 {
            let g = &mut self.gradient;
            if g.is_gradient != 0 || read {
                s.num(450, &mut g.is_gradient)?;
                s.num(451, &mut g.reserved)?;
                s.angle(460, &mut g.angle)?;
                s.num(461, &mut g.shift)?;
                s.num(452, &mut g.single_color)?;
                s.num(462, &mut g.tint)?;
                s.list(453, &mut g.colors, |s, c| {
                    s.num(463, &mut c.value)?;
                    s.num(63, &mut c.unknown)?;
                    s.num(421, &mut c.rgb)
                })?;
                s.str(470, &mut g.name)?;
            }
        }
        Ok(())
    }
}

/// XRECORD data (pairs of an `RS` group code and a value) ⇄ tags.
pub fn xrecord_tags(data: &[u8], v: Version, cp: crate::text::Codepage) -> Vec<super::tags::Tag> {
    use super::tags::{Kind, Tag, Value, kind};
    let mut out = Vec::new();
    let mut at = 0usize;
    let take = |at: &mut usize, n: usize| -> Option<&[u8]> {
        let s = data.get(*at..*at + n)?;
        *at += n;
        Some(s)
    };
    let le = |b: &[u8]| -> u64 { b.iter().rev().fold(0u64, |a, &x| (a << 8) | x as u64) };
    while at + 2 <= data.len() {
        let Some(c) = take(&mut at, 2) else { break };
        let code = i16::from_le_bytes([c[0], c[1]]);
        let point = matches!(code, 10..=18 | 110..=112 | 210..=219 | 1010..=1013);
        let value = match kind(code) {
            Kind::Str => {
                if v.has_string_stream() {
                    let Some(n) = take(&mut at, 2) else { break };
                    let n = u16::from_le_bytes([n[0], n[1]]) as usize;
                    let Some(b) = take(&mut at, n * 2) else { break };
                    let units: Vec<u16> = b
                        .chunks_exact(2)
                        .map(|c| u16::from_le_bytes([c[0], c[1]]))
                        .collect();
                    Value::Str(String::from_utf16_lossy(&units))
                } else {
                    let Some(n) = take(&mut at, 2) else { break };
                    let n = u16::from_le_bytes([n[0], n[1]]) as usize;
                    let Some(_cp) = take(&mut at, 1) else { break };
                    let Some(b) = take(&mut at, n) else { break };
                    Value::Str(cp.decode(b))
                }
            }
            Kind::Real if point => {
                let Some(b) = take(&mut at, 24) else { break };
                for k in 0..3 {
                    let x = f64::from_le_bytes(b[k * 8..k * 8 + 8].try_into().unwrap());
                    out.push(Tag::new(code + 10 * k as i16, Value::Real(x)));
                }
                continue;
            }
            Kind::Real => {
                let Some(b) = take(&mut at, 8) else { break };
                let x = f64::from_le_bytes(b.try_into().unwrap());
                // Angles are radians in DWG, degrees in DXF.
                Value::Real(if (50..=58).contains(&code) {
                    x.to_degrees()
                } else {
                    x
                })
            }
            Kind::Short if (280..=289).contains(&code) => {
                let Some(b) = take(&mut at, 1) else { break };
                Value::Short(b[0] as i8 as i16)
            }
            Kind::Short => {
                let Some(b) = take(&mut at, 2) else { break };
                Value::Short(i16::from_le_bytes([b[0], b[1]]))
            }
            Kind::Bool => {
                let Some(b) = take(&mut at, 1) else { break };
                Value::Bool(b[0] != 0)
            }
            Kind::Long => {
                let Some(b) = take(&mut at, 4) else { break };
                Value::Long(le(b) as u32 as i32)
            }
            Kind::LongLong => {
                let Some(b) = take(&mut at, 8) else { break };
                Value::LongLong(le(b) as i64)
            }
            Kind::Handle => {
                let Some(b) = take(&mut at, 8) else { break };
                Value::Handle(le(b))
            }
            Kind::Binary => {
                let Some(n) = take(&mut at, 1) else { break };
                let n = n[0] as usize;
                let Some(b) = take(&mut at, n) else { break };
                Value::Binary(b.to_vec())
            }
        };
        out.push(Tag::new(code, value));
    }
    out
}

/// Encodes XRECORD DXF tags as XRECORD binary data for version `v`: per tag the group code (little-endian 16-bit) then the value in the form that code calls for, with strings in UTF-16 from R2007 and in codepage `cp` before.
pub fn xrecord_data(tags: &[super::tags::Tag], v: Version, cp: crate::text::Codepage) -> Vec<u8> {
    use super::tags::Value;
    let mut out = Vec::new();
    let mut i = 0;
    while i < tags.len() {
        let t = &tags[i];
        let code = t.code;
        let point = matches!(code, 10..=18 | 110..=112 | 210..=219 | 1010..=1013);
        out.extend_from_slice(&code.to_le_bytes());
        match &t.value {
            Value::Str(s) => {
                if v.has_string_stream() {
                    let units: Vec<u16> = s.encode_utf16().collect();
                    out.extend_from_slice(&(units.len() as u16).to_le_bytes());
                    for u in units {
                        out.extend_from_slice(&u.to_le_bytes());
                    }
                } else {
                    let b = cp.encode(s);
                    out.extend_from_slice(&(b.len() as u16).to_le_bytes());
                    out.push(cp.0 as u8);
                    out.extend(b);
                }
            }
            Value::Real(x) if point => {
                let y = tags
                    .get(i + 1)
                    .filter(|t| t.code == code + 10)
                    .and_then(|t| t.value.as_f64());
                let z = tags
                    .get(i + 2)
                    .filter(|t| t.code == code + 20)
                    .and_then(|t| t.value.as_f64());
                out.extend_from_slice(&x.to_le_bytes());
                out.extend_from_slice(&y.unwrap_or(0.0).to_le_bytes());
                out.extend_from_slice(&z.unwrap_or(0.0).to_le_bytes());
                i += 1 + y.is_some() as usize + z.is_some() as usize;
                continue;
            }
            Value::Real(x) => {
                let x = if (50..=58).contains(&code) {
                    x.to_radians()
                } else {
                    *x
                };
                out.extend_from_slice(&x.to_le_bytes())
            }
            Value::Short(x) if (280..=289).contains(&code) => out.push(*x as u8),
            Value::Short(x) => out.extend_from_slice(&x.to_le_bytes()),
            Value::Bool(b) => out.push(*b as u8),
            Value::Long(x) => out.extend_from_slice(&x.to_le_bytes()),
            Value::LongLong(x) => out.extend_from_slice(&x.to_le_bytes()),
            Value::Handle(h) => out.extend_from_slice(&h.to_le_bytes()),
            Value::Binary(b) => {
                out.push(b.len().min(255) as u8);
                out.extend_from_slice(&b[..b.len().min(255)]);
            }
        }
        i += 1;
    }
    out
}

impl DxfBody for Leader {
    fn dxf<S: DxfIo>(&mut self, s: &mut S, _: &BodyCtx) -> Result<()> {
        s.subclass("AcDbLeader")?;
        s.name_ref(3, &mut self.dimstyle, NameTable::DimStyle)?;
        // The ODA leaves out groups that have their default value (arrowhead
        // and hookline direction on, no annotation), AutoCAD writes them all.
        if s.is_reading() {
            s.num_or(71, &mut self.arrowhead_on, true)?;
            s.num_or(72, &mut self.path_type, 0)?;
            s.num_or(73, &mut self.annotation_type, 3)?;
            s.num_or(74, &mut self.hookline_on_x_dir, true)?;
        } else {
            s.num(71, &mut self.arrowhead_on)?;
            s.num(72, &mut self.path_type)?;
            s.num(73, &mut self.annotation_type)?;
            s.num(74, &mut self.hookline_on_x_dir)?;
        }
        let mut hookline = (self.annotation_type != 3) as i16;
        if s.is_reading() {
            // Not kept: derived from the annotation type.
            s.num_or(75, &mut hookline, 0)?;
        } else {
            s.num(75, &mut hookline)?;
        }
        s.num_or(40, &mut self.box_height, 0.0)?;
        s.num_or(41, &mut self.box_width, 0.0)?;
        s.list(76, &mut self.points, |s, p| s.point(10, p))?;
        if s.is_reading() {
            // The DWG's origin is the first vertex.
            if let Some(p) = self.points.first() {
                self.origin = *p;
            }
        }
        s.handle_opt(340, &mut self.annotation)?;
        s.extrusion(&mut self.extrusion)?;
        s.point(211, &mut self.x_direction)?;
        s.point(212, &mut self.block_offset)?;
        s.point(213, &mut self.end_point_projection)
    }
}

impl DxfBody for Tolerance {
    fn dxf<S: DxfIo>(&mut self, s: &mut S, _: &BodyCtx) -> Result<()> {
        s.subclass("AcDbFcf")?;
        s.name_ref(3, &mut self.dimstyle, NameTable::DimStyle)?;
        s.point(10, &mut self.insertion)?;
        s.str(1, &mut self.text)?;
        s.extrusion(&mut self.extrusion)?;
        s.point_or(11, &mut self.x_direction, Point3::new(1.0, 0.0, 0.0))
    }
}

impl DxfBody for Mline {
    fn dxf<S: DxfIo>(&mut self, s: &mut S, _: &BodyCtx) -> Result<()> {
        s.subclass("AcDbMline")?;
        s.name_ref(2, &mut self.style, NameTable::MlineStyle)?;
        s.handle(340, &mut self.style)?;
        s.num(40, &mut self.scale)?;
        s.num(70, &mut self.justification)?;
        s.num(71, &mut self.open_closed)?;
        let mut n = self.vertices.len() as i16;
        s.num(72, &mut n)?;
        s.num(73, &mut self.lines_in_style)?;
        s.point(10, &mut self.base_point)?;
        extrusion_always(s, &mut self.extrusion)?;
        if s.is_reading() {
            self.vertices = vec![MlineVertex::default(); n.clamp(0, 1 << 14) as usize];
        }
        let lines = self.lines_in_style as usize;
        for vx in &mut self.vertices {
            s.point(11, &mut vx.point)?;
            s.point(12, &mut vx.direction)?;
            s.point(13, &mut vx.miter)?;
            if s.is_reading() {
                vx.lines = vec![(Vec::new(), Vec::new()); lines];
            }
            for (seg, fill) in &mut vx.lines {
                s.list(74, seg, |s, x| s.num(41, x))?;
                s.list(75, fill, |s, x| s.num(42, x))?;
            }
        }
        Ok(())
    }
}

impl DxfBody for Image {
    fn dxf<S: DxfIo>(&mut self, s: &mut S, cx: &BodyCtx) -> Result<()> {
        let v = s.version();
        s.subclass(if cx.type_name == "WIPEOUT" {
            "AcDbWipeout"
        } else {
            "AcDbRasterImage"
        })?;
        s.num(90, &mut self.class_version)?;
        s.point(10, &mut self.insertion)?;
        s.point(11, &mut self.u_vector)?;
        s.point(12, &mut self.v_vector)?;
        s.point2(13, &mut self.size)?;
        s.handle(340, &mut self.imagedef)?;
        s.num(70, &mut self.display_props)?;
        s.num(280, &mut self.clipping)?;
        s.num(281, &mut self.brightness)?;
        s.num(282, &mut self.contrast)?;
        s.num(283, &mut self.fade)?;
        if v >= Version::R2010 {
            s.num(290, &mut self.clip_mode_inside)?;
        }
        s.handle(360, &mut self.imagedef_reactor)?;
        s.num(71, &mut self.clip_boundary_type)?;
        // DXF repeats the first vertex of a polygonal boundary at the end.
        let polygon = self.clip_boundary_type == 2;
        let mut pts = self.clip_boundary.clone();
        if !s.is_reading() && polygon && pts.len() > 2 && pts.first() != pts.last() {
            pts.push(pts[0]);
        }
        s.list(91, &mut pts, |s, p| s.point2(14, p))?;
        if s.is_reading() {
            if polygon && pts.len() > 3 && pts.first() == pts.last() {
                pts.pop();
            }
            self.clip_boundary = pts;
        }
        Ok(())
    }
}

impl DxfBody for ImageDef {
    fn dxf<S: DxfIo>(&mut self, s: &mut S, _: &BodyCtx) -> Result<()> {
        s.subclass("AcDbRasterImageDef")?;
        s.num(90, &mut self.class_version)?;
        s.str(1, &mut self.file_path)?;
        s.point2(10, &mut self.image_size)?;
        s.point2(11, &mut self.pixel_size)?;
        s.num(280, &mut self.is_loaded)?;
        s.num(281, &mut self.resolution_units)
    }
}

impl DxfBody for ImageDefReactor {
    fn dxf<S: DxfIo>(&mut self, s: &mut S, _: &BodyCtx) -> Result<()> {
        s.subclass("AcDbRasterImageDefReactor")?;
        s.num(90, &mut self.class_version)
    }
}

impl DxfBody for RasterVariables {
    fn dxf<S: DxfIo>(&mut self, s: &mut S, _: &BodyCtx) -> Result<()> {
        s.subclass("AcDbRasterVariables")?;
        s.num(90, &mut self.class_version)?;
        s.num(70, &mut self.display_frame)?;
        s.num(71, &mut self.display_quality)?;
        s.num(72, &mut self.units)
    }
}

impl DxfBody for SortEntsTable {
    fn dxf<S: DxfIo>(&mut self, s: &mut S, _: &BodyCtx) -> Result<()> {
        s.subclass("AcDbSortentsTable")?;
        s.handle(330, &mut self.owner_block)?;
        if s.is_reading() {
            self.entries.clear();
            while s.exists(331, false) {
                let (mut sort, mut ent) = (HandleRef::default(), HandleRef::default());
                s.handle(331, &mut ent)?;
                s.handle(5, &mut sort)?;
                self.entries.push((HandleRef::new(0, sort.value), ent));
            }
        } else {
            for (sort, ent) in &mut self.entries {
                s.handle(331, ent)?;
                s.handle(5, sort)?;
            }
        }
        Ok(())
    }
}

impl DxfBody for SpatialFilter {
    fn dxf<S: DxfIo>(&mut self, s: &mut S, _: &BodyCtx) -> Result<()> {
        s.subclass("AcDbFilter")?;
        s.subclass("AcDbSpatialFilter")?;
        s.list(70, &mut self.points, |s, p| s.point2(10, p))?;
        s.point(210, &mut self.extrusion)?;
        s.point(11, &mut self.origin)?;
        s.num(71, &mut self.display_boundary)?;
        s.num(72, &mut self.front_clip_on)?;
        if self.front_clip_on != 0 || s.is_reading() {
            s.num(40, &mut self.front_distance)?;
        }
        s.num(73, &mut self.back_clip_on)?;
        if self.back_clip_on != 0 || s.is_reading() {
            s.num(41, &mut self.back_distance)?;
        }
        for x in self
            .inverse_block_transform
            .iter_mut()
            .chain(self.clip_bound_transform.iter_mut())
        {
            s.num(40, x)?;
        }
        Ok(())
    }
}

impl DxfBody for LayerIndex {
    fn dxf<S: DxfIo>(&mut self, s: &mut S, _: &BodyCtx) -> Result<()> {
        s.subclass("AcDbIndex")?;
        let mut t = self.timestamp.0 as f64 + self.timestamp.1 as f64 / 86_400_000.0;
        s.num(40, &mut t)?;
        s.subclass("AcDbLayerIndex")?;
        if s.is_reading() {
            self.timestamp = (
                t.floor() as i32,
                ((t - t.floor()) * 86_400_000.0).round() as i32,
            );
        }
        s.repeated(8, &mut self.entries, |s, (count, name, h)| {
            s.str(8, name)?;
            s.handle(360, h)?;
            s.num(90, count)
        })
    }
}

impl DxfBody for IdBuffer {
    fn dxf<S: DxfIo>(&mut self, s: &mut S, _: &BodyCtx) -> Result<()> {
        s.subclass("AcDbIdBuffer")?;
        s.repeated(330, &mut self.objects, |s, h| s.handle(330, h))
    }
}

impl DxfBody for FieldList {
    fn dxf<S: DxfIo>(&mut self, s: &mut S, _: &BodyCtx) -> Result<()> {
        s.subclass("AcDbIdSet")?;
        s.list(90, &mut self.fields, |s, h| s.handle(330, h))?;
        s.subclass("AcDbFieldList")
    }
}

impl DxfBody for Ole2Frame {
    fn dxf<S: DxfIo>(&mut self, s: &mut S, _: &BodyCtx) -> Result<()> {
        s.subclass("AcDbOle2Frame")?;
        let mut version = 2i16;
        s.num(70, &mut version)?;
        s.num(71, &mut self.flags)?;
        s.num(72, &mut self.mode)?;
        let mut n = self.data.len() as i32;
        s.num(90, &mut n)?;
        s.binary(310, &mut self.data)?;
        let mut end = "OLE".to_string();
        s.str(1, &mut end)
    }
}

impl DxfBody for Xrecord {
    fn dxf<S: DxfIo>(&mut self, s: &mut S, cx: &BodyCtx) -> Result<()> {
        let v = s.version();
        s.subclass("AcDbXrecord")?;
        if v >= Version::R2000 {
            s.num(280, &mut self.cloning_flag)?;
        }
        let mut tags = xrecord_tags(&self.data, cx.data_version, cx.codepage);
        s.raw_tags(&mut tags)?;
        if s.is_reading() {
            self.data = xrecord_data(&tags, cx.data_version, cx.codepage);
        }
        Ok(())
    }
}

impl DxfBody for GeoData {
    fn dxf<S: DxfIo>(&mut self, s: &mut S, _: &BodyCtx) -> Result<()> {
        s.subclass("AcDbGeoData")?;
        s.num(90, &mut self.object_version)?;
        s.handle(330, &mut self.host_block)?;
        s.num(70, &mut self.coordinate_type)?;
        s.point(10, &mut self.design_point)?;
        s.point(11, &mut self.reference_point)?;
        s.num_or(40, &mut self.horizontal_unit_scale, 1.0)?;
        s.num(91, &mut self.horizontal_units)?;
        s.num_or(41, &mut self.vertical_unit_scale, 1.0)?;
        s.num(92, &mut self.vertical_units)?;
        s.point_or(210, &mut self.up_direction, Point3::Z_AXIS)?;
        let mut north = Point2 {
            x: self.north_direction.x,
            y: self.north_direction.y,
        };
        s.point2(12, &mut north)?;
        self.north_direction = Point3::new(north.x, north.y, 0.0);
        s.num(95, &mut self.scale_estimation)?;
        s.num_or(141, &mut self.user_scale_factor, 1.0)?;
        s.num(294, &mut self.sea_level_correction)?;
        s.num(142, &mut self.sea_level_elevation)?;
        s.num(143, &mut self.projection_radius)?;
        // The coordinate system (XML): newlines as `^J`, in pieces of 255
        // characters; every piece but the last is group 303, the last 301.
        if s.is_reading() {
            let mut text = String::new();
            while s.exists(303, false) {
                let mut part = String::new();
                s.str(303, &mut part)?;
                text.push_str(&part);
            }
            let mut last = String::new();
            s.str(301, &mut last)?;
            text.push_str(&last);
            self.coordinate_system = text.replace("^J", "\n");
        } else {
            let text = self.coordinate_system.replace('\n', "^J");
            let chars: Vec<char> = text.chars().collect();
            let mut pieces: Vec<String> = chars.chunks(255).map(|c| c.iter().collect()).collect();
            if pieces.is_empty() {
                pieces.push(String::new());
            }
            let last = pieces.pop().unwrap_or_default();
            for mut piece in pieces {
                s.str(303, &mut piece)?;
            }
            let mut last = last;
            s.str(301, &mut last)?;
        }
        s.str_opt(302, &mut self.geo_rss_tag)?;
        s.str_opt(305, &mut self.observation_tags.0)?;
        s.str_opt(306, &mut self.observation_tags.1)?;
        s.str_opt(307, &mut self.observation_tags.2)?;
        s.list(93, &mut self.mesh_points, |s, (a, b)| {
            s.point2(13, a)?;
            s.point2(14, b)
        })?;
        s.list(96, &mut self.mesh_faces, |s, f| {
            s.num(97, &mut f[0])?;
            s.num(98, &mut f[1])?;
            s.num(99, &mut f[2])
        })?;
        Ok(())
    }
}

impl DxfBody for MLeaderStyle {
    fn dxf<S: DxfIo>(&mut self, s: &mut S, cx: &BodyCtx) -> Result<()> {
        let v = s.version();
        // Written for a newer version than the data comes from: the fields
        // that version added get AutoCAD's defaults.
        if !s.is_reading() {
            if v >= Version::R2010 && cx.data_version < Version::R2010 {
                self.version = 2;
                self.top_attachment = 9;
                self.bottom_attachment = 9;
            }
            if v >= Version::R2013 && cx.data_version < Version::R2013 {
                self.text_extended = true;
            }
        }
        s.subclass("AcDbMLeaderStyle")?;
        // R2010+ fields are missing from DXF of older versions (and the ODA
        // leaves out values equal to its defaults): read them as AutoCAD's
        // defaults, as the DWG of the target version needs them.
        if v >= Version::R2010 {
            if s.is_reading() {
                s.num_or(179, &mut self.version, 2)?;
            } else {
                s.num(179, &mut self.version)?;
            }
        }
        s.num(170, &mut self.content_type)?;
        s.num(171, &mut self.draw_mleader_order)?;
        s.num(172, &mut self.draw_leader_order)?;
        s.num(90, &mut self.max_leader_points)?;
        s.num(40, &mut self.first_segment_angle)?;
        s.num(41, &mut self.second_segment_angle)?;
        s.num(173, &mut self.leader_type)?;
        s.color_word(91, &mut self.leader_color)?;
        s.handle(340, &mut self.leader_ltype)?;
        s.num(92, &mut self.leader_lineweight)?;
        s.num(290, &mut self.landing_enabled)?;
        s.num(42, &mut self.landing_gap)?;
        s.num(291, &mut self.dogleg_enabled)?;
        s.num(43, &mut self.landing_distance)?;
        s.str(3, &mut self.description)?;
        s.handle(341, &mut self.arrow_head)?;
        s.num(44, &mut self.arrow_size)?;
        s.str(300, &mut self.default_text)?;
        s.handle(342, &mut self.text_style)?;
        s.num(174, &mut self.left_attachment)?;
        s.num(178, &mut self.right_attachment)?;
        s.num(175, &mut self.text_angle_type)?;
        s.num(176, &mut self.text_alignment)?;
        s.color_word(93, &mut self.text_color)?;
        s.num(45, &mut self.text_height)?;
        s.num(292, &mut self.text_frame)?;
        s.num(297, &mut self.always_align_left)?;
        s.num(46, &mut self.align_space)?;
        s.handle(343, &mut self.block)?;
        s.color_word(94, &mut self.block_color)?;
        s.num(47, &mut self.block_scale.x)?;
        s.num(49, &mut self.block_scale.y)?;
        s.num(140, &mut self.block_scale.z)?;
        s.num(293, &mut self.block_scale_enabled)?;
        s.num(141, &mut self.block_rotation)?;
        s.num(294, &mut self.block_rotation_enabled)?;
        s.num(177, &mut self.block_connection)?;
        s.num(142, &mut self.scale_factor)?;
        s.num(295, &mut self.property_changed)?;
        s.num(296, &mut self.annotative)?;
        s.num(143, &mut self.break_size)?;
        if v >= Version::R2010 {
            if s.is_reading() {
                s.num_or(271, &mut self.attachment_direction, 0)?;
                s.num_or(272, &mut self.bottom_attachment, 9)?;
                s.num_or(273, &mut self.top_attachment, 9)?;
            } else {
                s.num(271, &mut self.attachment_direction)?;
                s.num(272, &mut self.bottom_attachment)?;
                s.num(273, &mut self.top_attachment)?;
            }
        }
        if v >= Version::R2013 {
            if s.is_reading() {
                s.num_or(298, &mut self.text_extended, true)?;
            } else {
                s.num(298, &mut self.text_extended)?;
            }
        }
        Ok(())
    }
}

/// A brace marker (`300 CONTEXT_DATA{`, `302 LEADER{`, …): written as is,
/// consumed when reading.
fn marker<S: DxfIo>(s: &mut S, code: i16, text: &str) -> Result<()> {
    let mut t = text.to_string();
    if s.is_reading() && !s.has(code, false) {
        return Ok(());
    }
    s.str(code, &mut t)
}

fn mleader_line<S: DxfIo>(s: &mut S, l: &mut LeaderLine) -> Result<()> {
    marker(s, 304, "LEADER_LINE{")?;
    s.repeated(10, &mut l.points, |s, p| s.point(10, p))?;
    s.repeated(90, &mut l.breaks, |s, b| {
        s.num(90, &mut b.segment_index)?;
        s.repeated(11, &mut b.pairs, |s, (a, z)| {
            s.point(11, a)?;
            s.point(12, z)
        })
    })?;
    s.num(91, &mut l.index)?;
    if s.version() >= Version::R2010 {
        s.color_word(92, &mut l.color)?;
    }
    marker(s, 305, "}")
}

fn mleader_root<S: DxfIo>(s: &mut S, r: &mut LeaderRoot) -> Result<()> {
    marker(s, 302, "LEADER{")?;
    s.num(290, &mut r.content_valid)?;
    s.num(291, &mut r.unknown)?;
    s.point(10, &mut r.connection)?;
    s.point(11, &mut r.direction)?;
    s.repeated(12, &mut r.breaks, |s, (a, z)| {
        s.point(12, a)?;
        s.point(13, z)
    })?;
    s.num(90, &mut r.index)?;
    s.num(40, &mut r.landing_distance)?;
    s.repeated(304, &mut r.lines, mleader_line)?;
    if s.version() >= Version::R2010 {
        s.num(271, &mut r.attachment_direction)?;
    }
    marker(s, 303, "}")
}

/// The CONTEXT_DATA block of MULTILEADER (and of the MLEADER context object).
pub fn mleader_context<S: DxfIo>(s: &mut S, c: &mut MLeaderContext) -> Result<()> {
    let v = s.version();
    marker(s, 300, "CONTEXT_DATA{")?;
    s.num(40, &mut c.overall_scale)?;
    s.point(10, &mut c.content_base)?;
    s.num(41, &mut c.text_height)?;
    s.num(140, &mut c.arrow_size)?;
    s.num(145, &mut c.landing_gap)?;
    s.num(174, &mut c.left_attachment)?;
    s.num(175, &mut c.right_attachment)?;
    s.num(176, &mut c.text_align)?;
    s.num(177, &mut c.attachment_type)?;
    let mut has_text = c.text.is_some();
    s.num(290, &mut has_text)?;
    if has_text {
        let t = c.text.get_or_insert_with(Default::default);
        s.str(304, &mut t.label)?;
        s.point(11, &mut t.normal)?;
        s.handle(340, &mut t.style)?;
        s.point(12, &mut t.location)?;
        s.point(13, &mut t.direction)?;
        s.num(42, &mut t.rotation)?;
        s.num(43, &mut t.boundary_width)?;
        s.num(44, &mut t.boundary_height)?;
        s.num(45, &mut t.line_spacing_factor)?;
        s.num(170, &mut t.line_spacing_style)?;
        s.color_word(90, &mut t.color)?;
        s.num(171, &mut t.alignment)?;
        s.num(172, &mut t.flow_direction)?;
        s.color_word(91, &mut t.background_color)?;
        s.num(141, &mut t.background_scale)?;
        s.num(92, &mut t.background_transparency)?;
        s.num(291, &mut t.background_fill)?;
        s.num(292, &mut t.background_mask_fill)?;
        s.num(173, &mut t.column_type)?;
        s.num(293, &mut t.auto_height)?;
        s.num(142, &mut t.column_width)?;
        s.num(143, &mut t.column_gutter)?;
        s.num(294, &mut t.column_flow_reversed)?;
        s.repeated(144, &mut t.column_sizes, |s, x| s.num(144, x))?;
        s.num(295, &mut t.word_break)?;
    } else if s.is_reading() {
        c.text = None;
    }
    let mut has_block = c.block.is_some();
    s.num(296, &mut has_block)?;
    if has_block {
        let b = c.block.get_or_insert_with(Default::default);
        s.handle(341, &mut b.block)?;
        s.point(14, &mut b.normal)?;
        s.point(15, &mut b.location)?;
        s.point(16, &mut b.scale)?;
        s.num(46, &mut b.rotation)?;
        s.color_word(93, &mut b.color)?;
        for x in &mut b.transform {
            s.num(47, x)?;
        }
    } else if s.is_reading() {
        c.block = None;
    }
    s.point(110, &mut c.base_point)?;
    s.point(111, &mut c.base_direction)?;
    s.point(112, &mut c.base_vertical)?;
    s.num(297, &mut c.normal_reversed)?;
    s.repeated(302, &mut c.roots, mleader_root)?;
    if v >= Version::R2010 {
        s.num(272, &mut c.bottom_attachment)?;
        s.num(273, &mut c.top_attachment)?;
    }
    marker(s, 301, "}")
}

impl DxfBody for MLeader {
    fn dxf<S: DxfIo>(&mut self, s: &mut S, _: &BodyCtx) -> Result<()> {
        let v = s.version();
        s.subclass("AcDbMLeader")?;
        if v >= Version::R2010 {
            s.num(270, &mut self.version)?;
        }
        mleader_context(s, &mut self.context)?;
        s.handle(340, &mut self.style)?;
        s.num(90, &mut self.override_flags)?;
        s.num(170, &mut self.leader_type)?;
        s.color_word(91, &mut self.leader_color)?;
        s.handle(341, &mut self.leader_ltype)?;
        s.num(171, &mut self.leader_lineweight)?;
        s.num(290, &mut self.landing_enabled)?;
        s.num(291, &mut self.dogleg_enabled)?;
        s.num(41, &mut self.landing_distance)?;
        s.num(42, &mut self.arrow_size)?;
        s.num(172, &mut self.content_type)?;
        s.handle(343, &mut self.text_style)?;
        s.num(173, &mut self.left_attachment)?;
        s.num(95, &mut self.right_attachment)?;
        s.num(174, &mut self.text_angle_type)?;
        s.num(175, &mut self.unknown)?;
        s.color_word(92, &mut self.text_color)?;
        s.num(292, &mut self.text_frame)?;
        s.handle_opt(344, &mut self.block_style)?;
        s.color_word(93, &mut self.block_color)?;
        s.point(10, &mut self.block_scale)?;
        s.num(43, &mut self.block_rotation)?;
        s.num(176, &mut self.block_attachment_type)?;
        s.num(293, &mut self.annotative)?;
        s.repeated(94, &mut self.arrow_heads, |s, (default, h)| {
            s.num(94, default)?;
            s.handle(345, h)
        })?;
        s.repeated(330, &mut self.block_labels, |s, l| {
            s.handle(330, &mut l.attdef)?;
            s.str(302, &mut l.text)?;
            s.num(177, &mut l.ui_index)?;
            s.num(44, &mut l.width)
        })?;
        s.num(294, &mut self.text_direction_negative)?;
        s.num(178, &mut self.ipe_align)?;
        s.num(179, &mut self.justification)?;
        s.num(45, &mut self.scale_factor)?;
        if v >= Version::R2010 {
            s.num(271, &mut self.attachment_direction)?;
            s.num(272, &mut self.bottom_attachment)?;
            s.num(273, &mut self.top_attachment)?;
        }
        if v >= Version::R2013 {
            s.num(295, &mut self.leader_extended_to_text)?;
        }
        Ok(())
    }
}

impl DxfBody for MLeaderObjectContext {
    fn dxf<S: DxfIo>(&mut self, s: &mut S, _: &BodyCtx) -> Result<()> {
        s.subclass("AcDbObjectContextData")?;
        s.num(70, &mut self.prefix.version)?;
        s.num(290, &mut self.prefix.default_flag)?;
        s.subclass("AcDbAnnotScaleObjectContextData")?;
        s.handle(340, &mut self.prefix.scale)?;
        mleader_context(s, &mut self.context)
    }
}

/// SAT text lines for DXF before R2013: converted from `sab` (the solid's
/// binary data, wherever the file keeps it: R2013+ DWG files hold it in the
/// data storage section) when there is one, else the object's own text.
pub fn sat_lines_for(a: &Acis, sab: Option<&[u8]>) -> Option<Vec<Vec<u8>>> {
    match sab {
        Some(b) => {
            let lines = super::sab::to_sat(b)?;
            Some(lines.iter().map(|l| super::sab::encode_line(l)).collect())
        }
        None => sat_lines(a),
    }
}

/// SAT text lines of version-1 ACIS data (still in the DWG/DXF character
/// encoding, see §20.4.41).
pub fn sat_lines(a: &Acis) -> Option<Vec<Vec<u8>>> {
    let d = a.data.as_ref()?;
    if d.version == 2 {
        // Binary ACIS (R2007+ DWG): converted to text for DXF before R2013.
        let lines = super::sab::to_sat(d.blocks.first()?)?;
        return Some(lines.iter().map(|l| super::sab::encode_line(l)).collect());
    }
    if d.version != 1 {
        return None;
    }
    let text: Vec<u8> = d.blocks.concat();
    let mut lines: Vec<Vec<u8>> = text
        .split(|&b| b == b'\n')
        .map(|l| l.strip_suffix(b"\r").unwrap_or(l).to_vec())
        .collect();
    while lines.last().is_some_and(|l| l.iter().all(|&b| b == b' ')) {
        lines.pop();
    }
    Some(lines)
}

/// SAT text lines (group 1, continued in 3s) as stored: each character is
/// a byte of the encoded text (§20.4.41).
pub(super) fn read_sat_lines<S: DxfIo>(s: &mut S) -> Result<Vec<String>> {
    let mut lines: Vec<String> = Vec::new();
    s.repeated(1, &mut lines, |s, l| {
        s.str(1, l)?;
        let mut more = Vec::new();
        s.repeated(3, &mut more, |s, m: &mut String| s.str(3, m))?;
        l.push_str(&more.concat());
        // A caret is written as "^ " (the DXF control-character escape),
        // and an encoded 'A' is a caret.
        if l.contains("^ ") {
            *l = l.replace("^ ", "^");
        }
        Ok(())
    })?;
    Ok(lines)
}

/// The plain SAT text of lines read by [`read_sat_lines`].
pub(super) fn decode_sat_lines(lines: &[String]) -> Vec<String> {
    lines
        .iter()
        .map(|l| {
            l.chars()
                .map(|c| {
                    if c == ' ' {
                        c
                    } else {
                        (159u8.wrapping_sub(c as u32 as u8)) as char
                    }
                })
                .collect()
        })
        .collect()
}

/// Encoded SAT lines (see [`super::sab::encode_line`]) as group 1, long
/// lines continued in 3s.
pub(super) fn write_sat_lines<S: DxfIo>(s: &mut S, lines: &[Vec<u8>]) -> Result<()> {
    for l in lines {
        // Characters are bytes of the encoded text.
        let chars: Vec<char> = l
            .iter()
            .flat_map(|&b| {
                if b == b'^' {
                    vec!['^', ' ']
                } else {
                    vec![b as char]
                }
            })
            .collect();
        let mut chunks = chars.chunks(255);
        let mut first: String = chunks
            .next()
            .map(|c| c.iter().collect())
            .unwrap_or_default();
        s.str(1, &mut first)?;
        for c in chunks {
            let mut t: String = c.iter().collect();
            s.str(3, &mut t)?;
        }
    }
    Ok(())
}

/// A stable GUID-shaped id for an object's ACDSDATA record.
fn acds_guid(handle_text: &str) -> String {
    let h = u64::from_str_radix(handle_text, 16).unwrap_or(0);
    format!("{{{:08x}-0000-0000-0000-{:012x}}}", 0x41434953u32, h)
}

impl DxfBody for Surface {
    fn dxf<S: DxfIo>(&mut self, s: &mut S, cx: &BodyCtx) -> Result<()> {
        self.body.dxf(s, cx)?;
        s.subclass("AcDbSurface")?;
        s.num(71, &mut self.u_isolines)?;
        s.num(72, &mut self.v_isolines)?;
        super::procedural::surface_dxf(self, s, cx)
    }
}

impl DxfBody for Acis {
    fn dxf<S: DxfIo>(&mut self, s: &mut S, cx: &BodyCtx) -> Result<()> {
        let v = s.version();
        s.subclass("AcDbModelerGeometry")?;
        if s.is_reading() {
            let mut version = 1i16;
            s.num(70, &mut version)?;
            let lines = read_sat_lines(s)?;
            let mut text: Vec<u8> = Vec::new();
            for l in &lines {
                text.extend(l.chars().map(|c| c as u32 as u8));
                text.push(b'\n');
            }
            if !lines.is_empty() {
                // DWG from R2004 holds binary ACIS (and R2000 text); both with
                // an empty wireframe and a closing empty block, as AutoCAD and
                // the ODA write them.
                let plain = decode_sat_lines(&lines);
                if v >= Version::R2004 {
                    self.data = super::sab::from_sat(&plain).map(|sab| {
                        self.data2 = super::sab::empty_like(&sab).map(|e| AcisData {
                            unknown: false,
                            version: 2,
                            blocks: vec![e],
                        });
                        AcisData {
                            unknown: false,
                            version: 2,
                            blocks: vec![sab],
                        }
                    });
                } else {
                    self.data = Some(AcisData {
                        unknown: true,
                        version: 1,
                        blocks: vec![text],
                    });
                    let end = "400 0 1 0 \r\n33 Open Design Alliance ACIS Builder 12 ACIS 4.00 NT 24 Sat Jan  1 00:00:00 2000 \r\n1 9.9999999999999995e-007 1e-010 \r\nEnd-of-ACIS-data \r\n";
                    self.data2 = Some(AcisData {
                        unknown: true,
                        version: 1,
                        blocks: vec![
                            end.bytes()
                                .map(|c| if c <= b' ' { c } else { 159 - c })
                                .collect(),
                        ],
                    });
                }
                self.wireframe = Some(Default::default());
            } else if let Some(sab) = cx.acis_sab.filter(|_| v >= Version::R2010) {
                // ASM data of R2013+ files is read by the ODA from R2010 on.
                self.data = Some(AcisData {
                    unknown: false,
                    version: 2,
                    blocks: vec![sab.to_vec()],
                });
                self.wireframe = Some(Default::default());
                // R2010 closes the body with an empty SAB block; from R2013
                // the second block is empty (its bit only).
                self.data2 = super::sab::empty_like(sab)
                    .filter(|_| v < Version::R2013)
                    .map(|e| AcisData {
                        unknown: false,
                        version: 2,
                        blocks: vec![e],
                    });
            }
        } else if v >= Version::R2013 && cx.acis_sab.is_some() {
            let mut one = true;
            s.num(290, &mut one)?;
            let mut guid = acds_guid(&format!("{:X}", 0));
            if let Some(h) = cx.handle {
                guid = acds_guid(&format!("{h:X}"));
            }
            s.str(2, &mut guid)?;
        } else if let Some(lines) = sat_lines_for(self, cx.acis_sab) {
            let mut one = 1i16;
            s.num(70, &mut one)?;
            write_sat_lines(s, &lines)?;
        }
        if !self.is_region() && cx.type_name == "3DSOLID" {
            s.subclass("AcDb3dSolid")?;
            if v >= Version::R2007 {
                let mut h = self.history.or_else(|| self.r2013_handles.first().copied());
                s.handle_option(350, &mut h)?;
                if s.is_reading() || self.history.is_some() {
                    self.history = h;
                }
            }
        }
        Ok(())
    }
}
