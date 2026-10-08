//! Symbol tables: control objects (§20.4.51, 53, 55, 57, 59, 61, 63, 65, 67, 69)
//! and their records (§20.4.52–70).

use crate::bits::{BitIo, CmColor, HandleRef, Point2, Point3};
use crate::error::Result;
use crate::objects::Body;
use crate::objects::common::io_opt_handle;
use crate::objects::fields;
use crate::version::Version;

/// A table control object: the list of records, plus (for BLOCK and LTYPE
/// controls) the two special records stored after them.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Control {
    pub entries: Vec<HandleRef>,
    /// BLOCK_CONTROL: *MODEL_SPACE, *PAPER_SPACE. LTYPE_CONTROL: BYLAYER, BYBLOCK.
    pub special: Vec<HandleRef>,
    /// DIMSTYLE_CONTROL, R2000+: an `RC` count and that many extra handles (not in
    /// the spec; see ERRATA.md).
    pub more: Vec<HandleRef>,
    num_special: usize,
    has_more: bool,
}

impl Control {
    pub fn with_special(n: usize) -> Self {
        Control {
            num_special: n,
            ..Default::default()
        }
    }

    pub fn dimstyle() -> Self {
        Control {
            has_more: true,
            ..Default::default()
        }
    }
}

impl Body for Control {
    fn io<S: BitIo>(&mut self, s: &mut S) -> Result<()> {
        let n = fields::count_bl(s, self.entries.len())?;
        let mut more = self.more.len() as u8;
        let has_more = self.has_more && s.version() >= Version::R2000;
        if has_more {
            s.rc(&mut more)?;
        }
        fields::handles(s, n, &mut self.entries)?;
        fields::handles(s, self.num_special, &mut self.special)?;
        if has_more {
            fields::handles(s, more as usize, &mut self.more)?;
        }
        Ok(())
    }
}

/// Data shared by every table record.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct TableEntry {
    pub name: String,
    /// The 64-bit of DXF group 70.
    pub flag64: bool,
    /// The stored value: the xref index plus one (0 = not from an xref).
    pub xref_index_plus_one: i16,
    pub xref_dependent: bool,
    pub xref_block: HandleRef,
}

impl TableEntry {
    pub(crate) fn io<S: BitIo>(&mut self, s: &mut S) -> Result<()> {
        s.tv(&mut self.name)?;
        // R2007+ files store only the xref index (see ERRATA.md).
        let old = s.version() < Version::R2007;
        if old {
            s.b(&mut self.flag64)?;
        }
        s.bs(&mut self.xref_index_plus_one)?;
        if old {
            s.b(&mut self.xref_dependent)?;
        }
        Ok(())
    }

    /// The xref block handle, which comes first in the record's handle stream
    /// (except for BLOCK_HEADER, see there).
    fn io_handle<S: BitIo>(&mut self, s: &mut S) -> Result<()> {
        s.handle(&mut self.xref_block)
    }
}

/// §20.4.52 BLOCK HEADER (49).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct BlockHeader {
    pub entry: TableEntry,
    pub anonymous: bool,
    pub has_attdefs: bool,
    pub is_xref: bool,
    pub is_overlaid: bool,
    /// R2000+.
    pub loaded: bool,
    pub base_point: Point3,
    pub xref_path: String,
    /// R2000+.
    pub description: String,
    pub preview: Vec<u8>,
    /// R2007+.
    pub insert_units: i16,
    pub explodable: bool,
    pub block_scaling: u8,

    pub block_entity: HandleRef,
    /// R13–R2000 (not for xrefs).
    pub first_entity: Option<HandleRef>,
    pub last_entity: Option<HandleRef>,
    /// R2004+.
    pub entities: Vec<HandleRef>,
    pub endblk_entity: HandleRef,
    /// R2000+.
    pub inserts: Vec<HandleRef>,
    pub layout: HandleRef,
    /// R2000+: the non-zero bytes of the insert count (one per insert handle).
    pub insert_count_bytes: Vec<u8>,
}

impl Body for BlockHeader {
    fn io<S: BitIo>(&mut self, s: &mut S) -> Result<()> {
        let v = s.version();
        self.entry.io(s)?;
        s.b(&mut self.anonymous)?;
        s.b(&mut self.has_attdefs)?;
        s.b(&mut self.is_xref)?;
        s.b(&mut self.is_overlaid)?;
        if v >= Version::R2000 {
            s.b(&mut self.loaded)?;
        }
        let mut owned = 0;
        if v >= Version::R2004 {
            owned = fields::count_bl(s, self.entities.len())?;
        }
        s.bd3(&mut self.base_point)?;
        s.tv(&mut self.xref_path)?;
        if v >= Version::R2000 {
            // A run of non-zero bytes, one per insert handle, ended by a zero.
            if s.is_reading() {
                self.insert_count_bytes.clear();
                loop {
                    let mut b = 0;
                    s.rc(&mut b)?;
                    if b == 0 {
                        break;
                    }
                    self.insert_count_bytes.push(b);
                }
            } else {
                self.insert_count_bytes.resize(self.inserts.len(), 1);
                for b in &mut self.insert_count_bytes {
                    s.rc(b)?;
                }
                s.rc(&mut 0)?;
            }
            s.tv(&mut self.description)?;
            let n = fields::count_bl(s, self.preview.len())?;
            s.bytes(&mut self.preview, n)?;
        }
        if v >= Version::R2007 {
            s.bs(&mut self.insert_units)?;
            s.b(&mut self.explodable)?;
            s.rc(&mut self.block_scaling)?;
        }

        self.entry.io_handle(s)?;
        s.handle(&mut self.block_entity)?;
        if v <= Version::R2000 {
            let listed = !self.is_xref && !self.is_overlaid;
            io_opt_handle(s, listed, &mut self.first_entity)?;
            io_opt_handle(s, listed, &mut self.last_entity)?;
        } else {
            fields::handles(s, owned, &mut self.entities)?;
        }
        s.handle(&mut self.endblk_entity)?;
        if v >= Version::R2000 {
            let n = self.insert_count_bytes.len();
            fields::handles(s, n, &mut self.inserts)?;
            s.handle(&mut self.layout)?;
        }
        Ok(())
    }
}

/// §20.4.54 LAYER (51).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Layer {
    pub entry: TableEntry,
    /// R13–R14: frozen, on, frozen in new viewports, locked.
    pub r13_flags: [bool; 4],
    /// R2000+: frozen (1), on (2), frozen in new (4), locked (8), plotting (16),
    /// lineweight (mask 0x03E0).
    pub values: i16,
    pub color: CmColor,
    /// R2000+.
    pub plotstyle: HandleRef,
    /// R2007+.
    pub material: HandleRef,
    pub linetype: HandleRef,
    /// R2013+: an unknown handle (always null).
    pub unknown_handle: HandleRef,
}

impl Body for Layer {
    fn io<S: BitIo>(&mut self, s: &mut S) -> Result<()> {
        let v = s.version();
        self.entry.io(s)?;
        if v <= Version::R14 {
            for f in &mut self.r13_flags {
                s.b(f)?;
            }
        } else {
            s.bs(&mut self.values)?;
        }
        s.cmc(&mut self.color)?;
        self.entry.io_handle(s)?;
        if v >= Version::R2000 {
            s.handle(&mut self.plotstyle)?;
        }
        if v >= Version::R2007 {
            s.handle(&mut self.material)?;
        }
        s.handle(&mut self.linetype)?;
        if v >= Version::R2013 {
            s.handle(&mut self.unknown_handle)?;
        }
        Ok(())
    }
}

/// §20.4.56 SHAPEFILE (53), i.e. a text STYLE.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Style {
    pub entry: TableEntry,
    pub vertical: bool,
    pub is_shape_file: bool,
    pub fixed_height: f64,
    pub width_factor: f64,
    pub oblique_angle: f64,
    pub generation: u8,
    pub last_height: f64,
    pub font_name: String,
    pub bigfont_name: String,
}

impl Body for Style {
    fn io<S: BitIo>(&mut self, s: &mut S) -> Result<()> {
        self.entry.io(s)?;
        s.b(&mut self.vertical)?;
        s.b(&mut self.is_shape_file)?;
        s.bd(&mut self.fixed_height)?;
        s.bd(&mut self.width_factor)?;
        s.bd(&mut self.oblique_angle)?;
        s.rc(&mut self.generation)?;
        s.bd(&mut self.last_height)?;
        s.tv(&mut self.font_name)?;
        s.tv(&mut self.bigfont_name)?;
        self.entry.io_handle(s)
    }
}

/// One LTYPE dash.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Dash {
    pub length: f64,
    pub shape_code: i16,
    pub offset: Point2,
    pub scale: f64,
    pub rotation: f64,
    pub shape_flag: i16,
    pub shapefile: HandleRef,
}

/// §20.4.58 LTYPE (57).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Ltype {
    pub entry: TableEntry,
    pub description: String,
    pub pattern_length: f64,
    pub alignment: u8,
    pub dashes: Vec<Dash>,
    /// The text area: 256 bytes up to R2004; from R2007, 512 bytes when any dash
    /// has text (shape flag 0x02), else empty.
    pub strings_area: Vec<u8>,
}

impl Body for Ltype {
    fn io<S: BitIo>(&mut self, s: &mut S) -> Result<()> {
        let v = s.version();
        self.entry.io(s)?;
        s.tv(&mut self.description)?;
        s.bd(&mut self.pattern_length)?;
        s.rc(&mut self.alignment)?;
        let mut n = self.dashes.len() as u8;
        s.rc(&mut n)?;
        fields::vec(s, n as usize, &mut self.dashes, |s, d| {
            s.bd(&mut d.length)?;
            s.bs(&mut d.shape_code)?;
            s.rd(&mut d.offset.x)?;
            s.rd(&mut d.offset.y)?;
            s.bd(&mut d.scale)?;
            s.bd(&mut d.rotation)?;
            s.bs(&mut d.shape_flag)
        })?;
        let area = if v <= Version::R2004 {
            256
        } else if self.dashes.iter().any(|d| d.shape_flag & 2 != 0) {
            512
        } else {
            0
        };
        s.bytes(&mut self.strings_area, area)?;
        self.entry.io_handle(s)?;
        for d in &mut self.dashes {
            s.handle(&mut d.shapefile)?;
        }
        Ok(())
    }
}

/// A UCS embedded in VIEW / VPORT / VIEWPORT.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct UcsData {
    pub origin: Point3,
    pub x_axis: Point3,
    pub y_axis: Point3,
    pub elevation: f64,
    pub ortho_view_type: i16,
}

impl UcsData {
    fn io<S: BitIo>(&mut self, s: &mut S) -> Result<()> {
        s.bd3(&mut self.origin)?;
        s.bd3(&mut self.x_axis)?;
        s.bd3(&mut self.y_axis)?;
        s.bd(&mut self.elevation)?;
        s.bs(&mut self.ortho_view_type)
    }
}

/// R2007+ lighting fields of VIEW and VPORT.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Lighting {
    pub use_default_lights: bool,
    pub default_lighting_type: u8,
    pub brightness: f64,
    pub contrast: f64,
    pub ambient_color: CmColor,
}

impl Lighting {
    fn io<S: BitIo>(&mut self, s: &mut S) -> Result<()> {
        s.b(&mut self.use_default_lights)?;
        s.rc(&mut self.default_lighting_type)?;
        s.bd(&mut self.brightness)?;
        s.bd(&mut self.contrast)?;
        s.cmc(&mut self.ambient_color)
    }
}

/// Four single bits ("view mode", §20.4.60/64).
fn io_bits<S: BitIo>(s: &mut S, v: &mut u8, n: u32) -> Result<()> {
    for i in (0..n).rev() {
        let mut b = *v >> i & 1 == 1;
        s.b(&mut b)?;
        *v = (*v & !(1 << i)) | ((b as u8) << i);
    }
    Ok(())
}

/// §20.4.60 VIEW (61).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct View {
    pub entry: TableEntry,
    pub height: f64,
    pub width: f64,
    pub center: Point2,
    pub target: Point3,
    pub direction: Point3,
    pub twist_angle: f64,
    pub lens_length: f64,
    pub front_clip: f64,
    pub back_clip: f64,
    /// 4 bits (§20.4.60).
    pub view_mode: u8,
    /// R2000+.
    pub render_mode: u8,
    /// R2007+.
    pub lighting: Lighting,
    pub paper_space: bool,
    /// R2000+.
    pub associated_ucs: bool,
    pub ucs: UcsData,
    /// R2007+.
    pub camera_plottable: bool,
    pub background: HandleRef,
    pub visual_style: HandleRef,
    pub sun: HandleRef,
    /// R2000+ when `associated_ucs`.
    pub base_ucs: Option<HandleRef>,
    pub named_ucs: Option<HandleRef>,
    /// R2007+.
    pub live_section: HandleRef,
}

impl Body for View {
    fn io<S: BitIo>(&mut self, s: &mut S) -> Result<()> {
        let v = s.version();
        self.entry.io(s)?;
        s.bd(&mut self.height)?;
        s.bd(&mut self.width)?;
        s.rd2(&mut self.center)?;
        s.bd3(&mut self.target)?;
        s.bd3(&mut self.direction)?;
        s.bd(&mut self.twist_angle)?;
        s.bd(&mut self.lens_length)?;
        s.bd(&mut self.front_clip)?;
        s.bd(&mut self.back_clip)?;
        io_bits(s, &mut self.view_mode, 4)?;
        if v >= Version::R2000 {
            s.rc(&mut self.render_mode)?;
        }
        if v >= Version::R2007 {
            self.lighting.io(s)?;
        }
        s.b(&mut self.paper_space)?;
        if v >= Version::R2000 {
            s.b(&mut self.associated_ucs)?;
            if self.associated_ucs {
                self.ucs.io(s)?;
            }
        }
        if v >= Version::R2007 {
            s.b(&mut self.camera_plottable)?;
        }
        self.entry.io_handle(s)?;
        if v >= Version::R2007 {
            s.handle(&mut self.background)?;
            s.handle(&mut self.visual_style)?;
            s.handle(&mut self.sun)?;
        }
        if v >= Version::R2000 {
            io_opt_handle(s, self.associated_ucs, &mut self.base_ucs)?;
            io_opt_handle(s, self.associated_ucs, &mut self.named_ucs)?;
        }
        if v >= Version::R2007 {
            s.handle(&mut self.live_section)?;
        }
        Ok(())
    }
}

/// §20.4.62 UCS (63).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Ucs {
    pub entry: TableEntry,
    pub origin: Point3,
    pub x_axis: Point3,
    pub y_axis: Point3,
    /// R2000+.
    pub elevation: f64,
    pub ortho_view_type: i16,
    pub ortho_type: i16,
    pub base_ucs: HandleRef,
    pub named_ucs: HandleRef,
}

impl Body for Ucs {
    fn io<S: BitIo>(&mut self, s: &mut S) -> Result<()> {
        let v = s.version();
        self.entry.io(s)?;
        s.bd3(&mut self.origin)?;
        s.bd3(&mut self.x_axis)?;
        s.bd3(&mut self.y_axis)?;
        if v >= Version::R2000 {
            s.bd(&mut self.elevation)?;
            s.bs(&mut self.ortho_view_type)?;
            s.bs(&mut self.ortho_type)?;
        }
        self.entry.io_handle(s)?;
        if v >= Version::R2000 {
            s.handle(&mut self.base_ucs)?;
            s.handle(&mut self.named_ucs)?;
        }
        Ok(())
    }
}

/// §20.4.64 VPORT (65).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Vport {
    pub entry: TableEntry,
    pub view_height: f64,
    /// The aspect ratio times the view height (§20.4.64).
    pub aspect_ratio_times_height: f64,
    pub view_center: Point2,
    pub view_target: Point3,
    pub view_direction: Point3,
    pub twist_angle: f64,
    pub lens_length: f64,
    pub front_clip: f64,
    pub back_clip: f64,
    pub view_mode: u8,
    /// R2000+.
    pub render_mode: u8,
    /// R2007+.
    pub lighting: Lighting,
    pub lower_left: Point2,
    pub upper_right: Point2,
    pub ucs_follow: bool,
    pub circle_zoom: i16,
    pub fast_zoom: bool,
    /// 2 bits.
    pub ucs_icon: u8,
    pub grid_on: bool,
    pub grid_spacing: Point2,
    pub snap_on: bool,
    pub snap_style: bool,
    pub snap_isopair: i16,
    pub snap_rotation: f64,
    pub snap_base: Point2,
    pub snap_spacing: Point2,
    /// R2000+.
    pub unknown_bit: bool,
    pub ucs_per_viewport: bool,
    pub ucs: UcsData,
    /// R2007+.
    pub grid_flags: i16,
    pub grid_major: i16,
    pub background: HandleRef,
    pub visual_style: HandleRef,
    pub sun: HandleRef,
    /// R2000+.
    pub named_ucs: HandleRef,
    pub base_ucs: HandleRef,
}

impl Body for Vport {
    fn io<S: BitIo>(&mut self, s: &mut S) -> Result<()> {
        let v = s.version();
        self.entry.io(s)?;
        s.bd(&mut self.view_height)?;
        s.bd(&mut self.aspect_ratio_times_height)?;
        s.rd2(&mut self.view_center)?;
        s.bd3(&mut self.view_target)?;
        s.bd3(&mut self.view_direction)?;
        s.bd(&mut self.twist_angle)?;
        s.bd(&mut self.lens_length)?;
        s.bd(&mut self.front_clip)?;
        s.bd(&mut self.back_clip)?;
        io_bits(s, &mut self.view_mode, 4)?;
        if v >= Version::R2000 {
            s.rc(&mut self.render_mode)?;
        }
        if v >= Version::R2007 {
            self.lighting.io(s)?;
        }
        s.rd2(&mut self.lower_left)?;
        s.rd2(&mut self.upper_right)?;
        s.b(&mut self.ucs_follow)?;
        s.bs(&mut self.circle_zoom)?;
        s.b(&mut self.fast_zoom)?;
        io_bits(s, &mut self.ucs_icon, 2)?;
        s.b(&mut self.grid_on)?;
        s.rd2(&mut self.grid_spacing)?;
        s.b(&mut self.snap_on)?;
        s.b(&mut self.snap_style)?;
        s.bs(&mut self.snap_isopair)?;
        s.bd(&mut self.snap_rotation)?;
        s.rd2(&mut self.snap_base)?;
        s.rd2(&mut self.snap_spacing)?;
        if v >= Version::R2000 {
            s.b(&mut self.unknown_bit)?;
            s.b(&mut self.ucs_per_viewport)?;
            self.ucs.io(s)?;
        }
        if v >= Version::R2007 {
            s.bs(&mut self.grid_flags)?;
            s.bs(&mut self.grid_major)?;
        }
        self.entry.io_handle(s)?;
        if v >= Version::R2007 {
            s.handle(&mut self.background)?;
            s.handle(&mut self.visual_style)?;
            s.handle(&mut self.sun)?;
        }
        if v >= Version::R2000 {
            s.handle(&mut self.named_ucs)?;
            s.handle(&mut self.base_ucs)?;
        }
        Ok(())
    }
}

/// §20.4.66 APPID (67).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Appid {
    pub entry: TableEntry,
    pub unknown: u8,
}

impl Body for Appid {
    fn io<S: BitIo>(&mut self, s: &mut S) -> Result<()> {
        self.entry.io(s)?;
        s.rc(&mut self.unknown)?;
        self.entry.io_handle(s)
    }
}

/// §20.4.70 VIEWPORT ENTITY HEADER (71).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct VxTableRecord {
    pub entry: TableEntry,
    pub flag1: bool,
    pub viewport: HandleRef,
    pub previous: HandleRef,
}

impl Body for VxTableRecord {
    fn io<S: BitIo>(&mut self, s: &mut S) -> Result<()> {
        self.entry.io(s)?;
        s.b(&mut self.flag1)?;
        self.entry.io_handle(s)?;
        s.handle(&mut self.viewport)?;
        s.handle(&mut self.previous)
    }
}
