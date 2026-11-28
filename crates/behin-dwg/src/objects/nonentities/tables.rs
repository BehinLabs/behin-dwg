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
    /// Handles of the table records.
    pub entries: Vec<HandleRef>,
    /// BLOCK_CONTROL: *MODEL_SPACE, *PAPER_SPACE. LTYPE_CONTROL: BYBLOCK, BYLAYER.
    pub special: Vec<HandleRef>,
    /// DIMSTYLE_CONTROL, R2000+: an `RC` count and that many extra handles (not in
    /// the spec; see ERRATA.md).
    pub more: Vec<HandleRef>,
    num_special: usize,
    has_more: bool,
}

impl Control {
    /// A control object followed by `n` special record handles (2 for BLOCK_CONTROL and LTYPE_CONTROL).
    pub fn with_special(n: usize) -> Self {
        Control {
            num_special: n,
            ..Default::default()
        }
    }

    /// A DIMSTYLE_CONTROL: from R2000 it carries the extra counted handle list in `more`.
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
    /// Record name (DXF 2).
    pub name: String,
    /// The 64-bit of DXF group 70.
    pub flag64: bool,
    /// The stored value: the xref index plus one (0 = not from an xref).
    pub xref_index_plus_one: i16,
    /// Whether the record is xref-dependent (R13-R2004 only; later versions derive it from the xref index).
    pub xref_dependent: bool,
    /// Handle of the xref block the record comes from; null when not from an xref.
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
    /// Common table record data: name, xref flags and the xref block handle.
    pub entry: TableEntry,
    /// The block is anonymous (DXF 70 bit 1).
    pub anonymous: bool,
    /// The block has attribute definitions (DXF 70 bit 2).
    pub has_attdefs: bool,
    /// The block is an external reference (DXF 70 bit 4).
    pub is_xref: bool,
    /// The block is an xref overlay (DXF 70 bit 8).
    pub is_overlaid: bool,
    /// R2000+.
    pub loaded: bool,
    /// Block base point (DXF 10).
    pub base_point: Point3,
    /// Xref file path (DXF 1).
    pub xref_path: String,
    /// R2000+.
    pub description: String,
    /// Preview image bytes (DXF 310).
    pub preview: Vec<u8>,
    /// R2007+.
    pub insert_units: i16,
    /// Whether the block can be exploded (DXF 280).
    pub explodable: bool,
    /// Block scaling mode (DXF 281): 0 any, 1 uniform.
    pub block_scaling: u8,

    /// Handle of the BLOCK entity that starts the block.
    pub block_entity: HandleRef,
    /// R13–R2000 (not for xrefs).
    pub first_entity: Option<HandleRef>,
    /// Handle of the last entity of the block (see `first_entity`).
    pub last_entity: Option<HandleRef>,
    /// R2004+.
    pub entities: Vec<HandleRef>,
    /// Handle of the ENDBLK entity that ends the block.
    pub endblk_entity: HandleRef,
    /// R2000+.
    pub inserts: Vec<HandleRef>,
    /// Handle of the block's LAYOUT object (DXF 340).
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
    /// Common table record data: name, xref flags and the xref block handle.
    pub entry: TableEntry,
    /// R13–R14: frozen, on, frozen in new viewports, locked.
    pub r13_flags: [bool; 4],
    /// R2000+: frozen (1), on (2), frozen in new (4), locked (8), plotting (16),
    /// lineweight (mask 0x03E0).
    pub values: i16,
    /// Layer colour (DXF 62).
    pub color: CmColor,
    /// R2000+.
    pub plotstyle: HandleRef,
    /// R2007+.
    pub material: HandleRef,
    /// Handle of the layer linetype (DXF 6).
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
    /// Common table record data: name, xref flags and the xref block handle.
    pub entry: TableEntry,
    /// Text is vertical (DXF 70 bit 4).
    pub vertical: bool,
    /// The style is a shape file rather than a font (DXF 70 bit 1).
    pub is_shape_file: bool,
    /// Fixed text height (DXF 40); 0 means not fixed.
    pub fixed_height: f64,
    /// Width factor (DXF 41).
    pub width_factor: f64,
    /// Oblique angle in radians (DXF 50 is in degrees).
    pub oblique_angle: f64,
    /// Text generation flags (DXF 71): 2 backward, 4 upside down.
    pub generation: u8,
    /// Last height used (DXF 42).
    pub last_height: f64,
    /// Font file name (DXF 3).
    pub font_name: String,
    /// Big font file name (DXF 4).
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
    /// Dash length (DXF 49); negative is a gap, zero a dot.
    pub length: f64,
    /// Shape number for a complex dash (DXF 75).
    pub shape_code: i16,
    /// Offset of the shape or text from the dash end (DXF 44, 45).
    pub offset: Point2,
    /// Scale of the shape or text (DXF 46).
    pub scale: f64,
    /// Rotation of the shape or text, in radians.
    pub rotation: f64,
    /// Complex dash flags (DXF 74); bit 2 means the dash holds text.
    pub shape_flag: i16,
    /// Handle of the shape file style the dash uses (DXF 340).
    pub shapefile: HandleRef,
}

/// §20.4.58 LTYPE (57).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Ltype {
    /// Common table record data: name, xref flags and the xref block handle.
    pub entry: TableEntry,
    /// Linetype description (DXF 3).
    pub description: String,
    /// Total pattern length (DXF 40).
    pub pattern_length: f64,
    /// Alignment code (DXF 72), normally 65 (`A`).
    pub alignment: u8,
    /// Dash elements of the pattern.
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
    /// UCS origin.
    pub origin: Point3,
    /// UCS X axis direction.
    pub x_axis: Point3,
    /// UCS Y axis direction.
    pub y_axis: Point3,
    /// UCS elevation.
    pub elevation: f64,
    /// Orthographic view type of the UCS (as stored).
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
    /// Whether default lighting is used.
    pub use_default_lights: bool,
    /// Default lighting type code.
    pub default_lighting_type: u8,
    /// Lighting brightness.
    pub brightness: f64,
    /// Lighting contrast.
    pub contrast: f64,
    /// Ambient light colour.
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
    /// Common table record data: name, xref flags and the xref block handle.
    pub entry: TableEntry,
    /// View height (DXF 40).
    pub height: f64,
    /// View width (DXF 41).
    pub width: f64,
    /// View centre (DXF 10, 20).
    pub center: Point2,
    /// View target point (DXF 12).
    pub target: Point3,
    /// View direction from the target (DXF 11).
    pub direction: Point3,
    /// View twist angle in radians.
    pub twist_angle: f64,
    /// Lens length (DXF 42).
    pub lens_length: f64,
    /// Front clipping plane offset (DXF 43).
    pub front_clip: f64,
    /// Back clipping plane offset (DXF 44).
    pub back_clip: f64,
    /// 4 bits (§20.4.60).
    pub view_mode: u8,
    /// R2000+.
    pub render_mode: u8,
    /// R2007+.
    pub lighting: Lighting,
    /// View is a paper space view (DXF 70 bit 1).
    pub paper_space: bool,
    /// R2000+.
    pub associated_ucs: bool,
    /// Associated UCS, stored when `associated_ucs` is set.
    pub ucs: UcsData,
    /// R2007+.
    pub camera_plottable: bool,
    /// Handle of the background object.
    pub background: HandleRef,
    /// Handle of the visual style.
    pub visual_style: HandleRef,
    /// Handle of the sun object.
    pub sun: HandleRef,
    /// R2000+ when `associated_ucs`.
    pub base_ucs: Option<HandleRef>,
    /// Handle of the named UCS (stored only with `associated_ucs`).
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
    /// Common table record data: name, xref flags and the xref block handle.
    pub entry: TableEntry,
    /// UCS origin.
    pub origin: Point3,
    /// UCS X axis direction.
    pub x_axis: Point3,
    /// UCS Y axis direction.
    pub y_axis: Point3,
    /// R2000+.
    pub elevation: f64,
    /// Orthographic view type of the UCS (as stored).
    pub ortho_view_type: i16,
    /// Orthographic type code of the UCS (as stored).
    pub ortho_type: i16,
    /// Handle of the base UCS.
    pub base_ucs: HandleRef,
    /// Handle of the named UCS.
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
    /// Common table record data: name, xref flags and the xref block handle.
    pub entry: TableEntry,
    /// View height (DXF 40).
    pub view_height: f64,
    /// The aspect ratio times the view height (§20.4.64).
    pub aspect_ratio_times_height: f64,
    /// View centre (DXF 12, 22).
    pub view_center: Point2,
    /// View target point (DXF 17).
    pub view_target: Point3,
    /// View direction from the target (DXF 16).
    pub view_direction: Point3,
    /// View twist angle in radians.
    pub twist_angle: f64,
    /// Lens length (DXF 42).
    pub lens_length: f64,
    /// Front clipping plane offset (DXF 43).
    pub front_clip: f64,
    /// Back clipping plane offset (DXF 44).
    pub back_clip: f64,
    /// View mode bits (4 bits; DXF 71).
    pub view_mode: u8,
    /// R2000+.
    pub render_mode: u8,
    /// R2007+.
    pub lighting: Lighting,
    /// Lower-left corner of the viewport in normalised coordinates (DXF 10, 20).
    pub lower_left: Point2,
    /// Upper-right corner of the viewport in normalised coordinates (DXF 11, 21).
    pub upper_right: Point2,
    /// UCS follow mode is on.
    pub ucs_follow: bool,
    /// Circle zoom percent (DXF 72).
    pub circle_zoom: i16,
    /// Fast zoom is on (DXF 73).
    pub fast_zoom: bool,
    /// 2 bits.
    pub ucs_icon: u8,
    /// Grid is on (DXF 76).
    pub grid_on: bool,
    /// Grid spacing (DXF 15, 25).
    pub grid_spacing: Point2,
    /// Snap is on (DXF 75).
    pub snap_on: bool,
    /// Snap style (DXF 77): false rectangular, true isometric.
    pub snap_style: bool,
    /// Isometric snap pair (DXF 78).
    pub snap_isopair: i16,
    /// Snap rotation angle in radians.
    pub snap_rotation: f64,
    /// Snap base point (DXF 13, 23).
    pub snap_base: Point2,
    /// Snap spacing (DXF 14, 24).
    pub snap_spacing: Point2,
    /// R2000+.
    pub unknown_bit: bool,
    /// The UCS is saved with the viewport.
    pub ucs_per_viewport: bool,
    /// The viewport's UCS.
    pub ucs: UcsData,
    /// R2007+.
    pub grid_flags: i16,
    /// Major grid line frequency (as stored).
    pub grid_major: i16,
    /// Handle of the background object.
    pub background: HandleRef,
    /// Handle of the visual style.
    pub visual_style: HandleRef,
    /// Handle of the sun object.
    pub sun: HandleRef,
    /// R2000+.
    pub named_ucs: HandleRef,
    /// Handle of the base UCS.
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
    /// Common table record data: name, xref flags and the xref block handle.
    pub entry: TableEntry,
    /// Undocumented `RC`, kept for round trip.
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
    /// Common table record data: name, xref flags and the xref block handle.
    pub entry: TableEntry,
    /// Undocumented flag bit, kept for round trip.
    pub flag1: bool,
    /// Handle of the VIEWPORT entity.
    pub viewport: HandleRef,
    /// Handle of the previous record (as stored).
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
