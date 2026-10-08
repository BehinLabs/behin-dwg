//! §20.4.48 MLEADER, §20.4.86 MLeaderAnnotContext, §20.4.87 MLEADERSTYLE.

use crate::bits::{BitIo, CmColor, HandleRef, Point3};
use crate::error::Result;
use crate::objects::Body;
use crate::objects::fields;
use crate::version::Version;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct BreakInfo {
    pub segment_index: i32,
    pub pairs: Vec<(Point3, Point3)>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct LeaderLine {
    pub points: Vec<Point3>,
    pub breaks: Vec<BreakInfo>,
    pub index: i32,
    /// R2010+.
    pub leader_type: i16,
    pub color: CmColor,
    pub ltype: HandleRef,
    pub lineweight: i32,
    pub arrow_size: f64,
    pub arrow: HandleRef,
    pub override_flags: i32,
}

impl LeaderLine {
    fn io<S: BitIo>(&mut self, s: &mut S) -> Result<()> {
        let n = fields::count_bl(s, self.points.len())?;
        fields::vec(s, n, &mut self.points, |s, p| s.bd3(p))?;
        let n = fields::count_bl(s, self.breaks.len())?;
        fields::vec(s, n, &mut self.breaks, |s, b| {
            s.bl(&mut b.segment_index)?;
            let n = fields::count_bl(s, b.pairs.len())?;
            fields::vec(s, n, &mut b.pairs, |s, (a, e)| {
                s.bd3(a)?;
                s.bd3(e)
            })
        })?;
        s.bl(&mut self.index)?;
        if s.version() >= Version::R2010 {
            s.bs(&mut self.leader_type)?;
            s.cmc(&mut self.color)?;
            s.handle(&mut self.ltype)?;
            s.bl(&mut self.lineweight)?;
            s.bd(&mut self.arrow_size)?;
            s.handle(&mut self.arrow)?;
            s.bl(&mut self.override_flags)?;
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct LeaderRoot {
    pub content_valid: bool,
    pub unknown: bool,
    pub connection: Point3,
    pub direction: Point3,
    pub breaks: Vec<(Point3, Point3)>,
    pub index: i32,
    pub landing_distance: f64,
    pub lines: Vec<LeaderLine>,
    /// R2010+.
    pub attachment_direction: i16,
}

impl LeaderRoot {
    fn io<S: BitIo>(&mut self, s: &mut S) -> Result<()> {
        s.b(&mut self.content_valid)?;
        s.b(&mut self.unknown)?;
        s.bd3(&mut self.connection)?;
        s.bd3(&mut self.direction)?;
        let n = fields::count_bl(s, self.breaks.len())?;
        fields::vec(s, n, &mut self.breaks, |s, (a, b)| {
            s.bd3(a)?;
            s.bd3(b)
        })?;
        s.bl(&mut self.index)?;
        s.bd(&mut self.landing_distance)?;
        let n = fields::count_bl(s, self.lines.len())?;
        fields::vec(s, n, &mut self.lines, |s, l| l.io(s))?;
        if s.version() >= Version::R2010 {
            s.bs(&mut self.attachment_direction)?;
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct MLeaderText {
    pub label: String,
    pub normal: Point3,
    pub style: HandleRef,
    pub location: Point3,
    pub direction: Point3,
    pub rotation: f64,
    pub boundary_width: f64,
    pub boundary_height: f64,
    pub line_spacing_factor: f64,
    pub line_spacing_style: i16,
    pub color: CmColor,
    pub alignment: i16,
    pub flow_direction: i16,
    pub background_color: CmColor,
    pub background_scale: f64,
    pub background_transparency: i32,
    pub background_fill: bool,
    pub background_mask_fill: bool,
    pub column_type: i16,
    pub auto_height: bool,
    pub column_width: f64,
    pub column_gutter: f64,
    pub column_flow_reversed: bool,
    pub column_sizes: Vec<f64>,
    pub word_break: bool,
    pub unknown: bool,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct MLeaderBlock {
    pub block: HandleRef,
    pub normal: Point3,
    pub location: Point3,
    pub scale: Point3,
    pub rotation: f64,
    pub color: CmColor,
    pub transform: [f64; 16],
}

/// §20.4.86: the content and leaders of a multileader.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct MLeaderContext {
    pub roots: Vec<LeaderRoot>,
    pub overall_scale: f64,
    pub content_base: Point3,
    pub text_height: f64,
    pub arrow_size: f64,
    pub landing_gap: f64,
    pub left_attachment: i16,
    pub right_attachment: i16,
    pub text_align: i16,
    pub attachment_type: i16,
    pub text: Option<MLeaderText>,
    pub block: Option<MLeaderBlock>,
    pub base_point: Point3,
    pub base_direction: Point3,
    pub base_vertical: Point3,
    pub normal_reversed: bool,
    /// R2010+.
    pub top_attachment: i16,
    pub bottom_attachment: i16,
}

impl MLeaderContext {
    pub fn io<S: BitIo>(&mut self, s: &mut S) -> Result<()> {
        let n = fields::count_bl(s, self.roots.len())?;
        fields::vec(s, n, &mut self.roots, |s, r| r.io(s))?;
        s.bd(&mut self.overall_scale)?;
        s.bd3(&mut self.content_base)?;
        s.bd(&mut self.text_height)?;
        s.bd(&mut self.arrow_size)?;
        s.bd(&mut self.landing_gap)?;
        s.bs(&mut self.left_attachment)?;
        s.bs(&mut self.right_attachment)?;
        s.bs(&mut self.text_align)?;
        s.bs(&mut self.attachment_type)?;
        let mut has_text = self.text.is_some();
        s.b(&mut has_text)?;
        if has_text {
            let t = self.text.get_or_insert_with(Default::default);
            s.tv(&mut t.label)?;
            s.bd3(&mut t.normal)?;
            s.handle(&mut t.style)?;
            s.bd3(&mut t.location)?;
            s.bd3(&mut t.direction)?;
            s.bd(&mut t.rotation)?;
            s.bd(&mut t.boundary_width)?;
            s.bd(&mut t.boundary_height)?;
            s.bd(&mut t.line_spacing_factor)?;
            s.bs(&mut t.line_spacing_style)?;
            s.cmc(&mut t.color)?;
            s.bs(&mut t.alignment)?;
            s.bs(&mut t.flow_direction)?;
            s.cmc(&mut t.background_color)?;
            s.bd(&mut t.background_scale)?;
            s.bl(&mut t.background_transparency)?;
            s.b(&mut t.background_fill)?;
            s.b(&mut t.background_mask_fill)?;
            s.bs(&mut t.column_type)?;
            s.b(&mut t.auto_height)?;
            s.bd(&mut t.column_width)?;
            s.bd(&mut t.column_gutter)?;
            s.b(&mut t.column_flow_reversed)?;
            let n = fields::count_bl(s, t.column_sizes.len())?;
            fields::vec(s, n, &mut t.column_sizes, |s, c| s.bd(c))?;
            s.b(&mut t.word_break)?;
            s.b(&mut t.unknown)?;
        } else {
            self.text = None;
            let mut has_block = self.block.is_some();
            s.b(&mut has_block)?;
            if has_block {
                let b = self.block.get_or_insert_with(Default::default);
                s.handle(&mut b.block)?;
                s.bd3(&mut b.normal)?;
                s.bd3(&mut b.location)?;
                s.bd3(&mut b.scale)?;
                s.bd(&mut b.rotation)?;
                s.cmc(&mut b.color)?;
                for x in &mut b.transform {
                    s.bd(x)?;
                }
            } else {
                self.block = None;
            }
        }
        s.bd3(&mut self.base_point)?;
        s.bd3(&mut self.base_direction)?;
        s.bd3(&mut self.base_vertical)?;
        s.b(&mut self.normal_reversed)?;
        if s.version() >= Version::R2010 {
            s.bs(&mut self.top_attachment)?;
            s.bs(&mut self.bottom_attachment)?;
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct BlockLabel {
    pub attdef: HandleRef,
    pub text: String,
    pub ui_index: i16,
    pub width: f64,
}

/// §20.4.48 MLEADER (DXF name MULTILEADER).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct MLeader {
    /// R2010+ (expected 2).
    pub version: i16,
    pub context: MLeaderContext,
    pub style: HandleRef,
    pub override_flags: i32,
    pub leader_type: i16,
    pub leader_color: CmColor,
    pub leader_ltype: HandleRef,
    pub leader_lineweight: i32,
    pub landing_enabled: bool,
    pub dogleg_enabled: bool,
    pub landing_distance: f64,
    pub arrow_head: HandleRef,
    pub arrow_size: f64,
    pub content_type: i16,
    pub text_style: HandleRef,
    pub left_attachment: i16,
    pub right_attachment: i16,
    pub text_angle_type: i16,
    pub unknown: i16,
    pub text_color: CmColor,
    pub text_frame: bool,
    pub block_style: HandleRef,
    pub block_color: CmColor,
    pub block_scale: Point3,
    pub block_rotation: f64,
    pub block_attachment_type: i16,
    pub annotative: bool,
    /// Up to R2007.
    pub arrow_heads: Vec<(bool, HandleRef)>,
    pub block_labels: Vec<BlockLabel>,
    pub text_direction_negative: bool,
    pub ipe_align: i16,
    pub justification: i16,
    pub scale_factor: f64,
    /// R2010+.
    pub attachment_direction: i16,
    pub top_attachment: i16,
    pub bottom_attachment: i16,
    /// R2013+.
    pub leader_extended_to_text: bool,
}

impl Body for MLeader {
    fn io<S: BitIo>(&mut self, s: &mut S) -> Result<()> {
        let v = s.version();
        if v >= Version::R2010 {
            s.bs(&mut self.version)?;
        }
        self.context.io(s)?;
        s.handle(&mut self.style)?;
        s.bl(&mut self.override_flags)?;
        s.bs(&mut self.leader_type)?;
        s.cmc(&mut self.leader_color)?;
        s.handle(&mut self.leader_ltype)?;
        s.bl(&mut self.leader_lineweight)?;
        s.b(&mut self.landing_enabled)?;
        s.b(&mut self.dogleg_enabled)?;
        s.bd(&mut self.landing_distance)?;
        s.handle(&mut self.arrow_head)?;
        s.bd(&mut self.arrow_size)?;
        s.bs(&mut self.content_type)?;
        s.handle(&mut self.text_style)?;
        s.bs(&mut self.left_attachment)?;
        s.bs(&mut self.right_attachment)?;
        s.bs(&mut self.text_angle_type)?;
        s.bs(&mut self.unknown)?;
        s.cmc(&mut self.text_color)?;
        s.b(&mut self.text_frame)?;
        s.handle(&mut self.block_style)?;
        s.cmc(&mut self.block_color)?;
        s.bd3(&mut self.block_scale)?;
        s.bd(&mut self.block_rotation)?;
        s.bs(&mut self.block_attachment_type)?;
        s.b(&mut self.annotative)?;
        // Up to R2007 there is a list of arrow heads; from R2010 arrow heads live in
        // each leader line instead (see ERRATA.md).
        if v <= Version::R2007 {
            let n = fields::count_bl(s, self.arrow_heads.len())?;
            fields::vec(s, n, &mut self.arrow_heads, |s, (d, h)| {
                s.b(d)?;
                s.handle(h)
            })?;
        }
        let n = fields::count_bl(s, self.block_labels.len())?;
        fields::vec(s, n, &mut self.block_labels, |s, l| {
            s.handle(&mut l.attdef)?;
            s.tv(&mut l.text)?;
            s.bs(&mut l.ui_index)?;
            s.bd(&mut l.width)
        })?;
        s.b(&mut self.text_direction_negative)?;
        s.bs(&mut self.ipe_align)?;
        s.bs(&mut self.justification)?;
        s.bd(&mut self.scale_factor)?;
        if v >= Version::R2010 {
            s.bs(&mut self.attachment_direction)?;
            s.bs(&mut self.top_attachment)?;
            s.bs(&mut self.bottom_attachment)?;
        }
        if v >= Version::R2013 {
            s.b(&mut self.leader_extended_to_text)?;
        }
        Ok(())
    }
}

/// §20.4.87 MLEADERSTYLE.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct MLeaderStyle {
    /// R2010+ (expected 2).
    pub version: i16,
    pub content_type: i16,
    pub draw_mleader_order: i16,
    pub draw_leader_order: i16,
    pub max_leader_points: i32,
    pub first_segment_angle: f64,
    pub second_segment_angle: f64,
    pub leader_type: i16,
    pub leader_color: CmColor,
    pub leader_ltype: HandleRef,
    pub leader_lineweight: i32,
    pub landing_enabled: bool,
    pub landing_gap: f64,
    pub dogleg_enabled: bool,
    pub landing_distance: f64,
    pub description: String,
    pub arrow_head: HandleRef,
    pub arrow_size: f64,
    pub default_text: String,
    pub text_style: HandleRef,
    pub left_attachment: i16,
    pub right_attachment: i16,
    /// New format only.
    pub text_angle_type: i16,
    pub text_alignment: i16,
    pub text_color: CmColor,
    pub text_height: f64,
    pub text_frame: bool,
    /// New format only.
    pub always_align_left: bool,
    pub align_space: f64,
    pub block: HandleRef,
    pub block_color: CmColor,
    pub block_scale: Point3,
    pub block_scale_enabled: bool,
    pub block_rotation: f64,
    pub block_rotation_enabled: bool,
    pub block_connection: i16,
    pub scale_factor: f64,
    pub property_changed: bool,
    pub annotative: bool,
    pub break_size: f64,
    /// R2010+.
    pub attachment_direction: i16,
    pub top_attachment: i16,
    pub bottom_attachment: i16,
    /// R2013+.
    pub text_extended: bool,
    /// Pre-R2010 files written by newer AutoCAD mark the newer layout with
    /// `ACAD_MLEADERVER` extended data (see [`Body::prepare`]).
    pub has_version_eed: bool,
}

impl Body for MLeaderStyle {
    /// The `ACAD_MLEADERVER` entry is a single 1070 integer: code byte 70 and an `RS`.
    fn prepare(&mut self, eed: &[crate::objects::Eed]) {
        self.has_version_eed = eed.iter().any(|e| e.data.len() == 3 && e.data[0] == 70);
    }

    fn io<S: BitIo>(&mut self, s: &mut S) -> Result<()> {
        let v = s.version();
        // §20.4.87: "IsNewFormat" is R2010+, or ACAD_MLEADERVER extended data.
        let new_format = v >= Version::R2010 || self.has_version_eed;
        if v >= Version::R2010 {
            s.bs(&mut self.version)?;
        }
        s.bs(&mut self.content_type)?;
        s.bs(&mut self.draw_mleader_order)?;
        s.bs(&mut self.draw_leader_order)?;
        s.bl(&mut self.max_leader_points)?;
        s.bd(&mut self.first_segment_angle)?;
        s.bd(&mut self.second_segment_angle)?;
        s.bs(&mut self.leader_type)?;
        s.cmc(&mut self.leader_color)?;
        s.handle(&mut self.leader_ltype)?;
        s.bl(&mut self.leader_lineweight)?;
        s.b(&mut self.landing_enabled)?;
        s.bd(&mut self.landing_gap)?;
        s.b(&mut self.dogleg_enabled)?;
        s.bd(&mut self.landing_distance)?;
        s.tv(&mut self.description)?;
        s.handle(&mut self.arrow_head)?;
        s.bd(&mut self.arrow_size)?;
        s.tv(&mut self.default_text)?;
        s.handle(&mut self.text_style)?;
        s.bs(&mut self.left_attachment)?;
        s.bs(&mut self.right_attachment)?;
        if new_format {
            s.bs(&mut self.text_angle_type)?;
        }
        s.bs(&mut self.text_alignment)?;
        s.cmc(&mut self.text_color)?;
        s.bd(&mut self.text_height)?;
        s.b(&mut self.text_frame)?;
        if new_format {
            s.b(&mut self.always_align_left)?;
        }
        s.bd(&mut self.align_space)?;
        s.handle(&mut self.block)?;
        s.cmc(&mut self.block_color)?;
        s.bd3(&mut self.block_scale)?;
        s.b(&mut self.block_scale_enabled)?;
        s.bd(&mut self.block_rotation)?;
        s.b(&mut self.block_rotation_enabled)?;
        s.bs(&mut self.block_connection)?;
        s.bd(&mut self.scale_factor)?;
        s.b(&mut self.property_changed)?;
        s.b(&mut self.annotative)?;
        s.bd(&mut self.break_size)?;
        if v >= Version::R2010 {
            s.bs(&mut self.attachment_direction)?;
            s.bs(&mut self.top_attachment)?;
            s.bs(&mut self.bottom_attachment)?;
        }
        if v >= Version::R2013 {
            s.b(&mut self.text_extended)?;
        }
        Ok(())
    }
}

/// §20.4.89 AcDbObjectContextData and §20.4.71 AcDbAnnotScaleObjectContextData:
/// the prefix of every annotation-scale context object.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct AnnotScaleContext {
    /// R2010+ (default 3).
    pub version: i16,
    pub has_file_to_extension_dictionary: bool,
    pub default_flag: bool,
    /// The AcDbScale object.
    pub scale: HandleRef,
}

impl AnnotScaleContext {
    pub fn io<S: BitIo>(&mut self, s: &mut S) -> Result<()> {
        if s.version() >= Version::R2010 {
            s.bs(&mut self.version)?;
            s.b(&mut self.has_file_to_extension_dictionary)?;
            s.b(&mut self.default_flag)?;
        }
        s.handle(&mut self.scale)
    }
}

/// §20.4.86 as a standalone object (ACDB_MLEADEROBJECTCONTEXTDATA_CLASS).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct MLeaderObjectContext {
    pub prefix: AnnotScaleContext,
    pub context: MLeaderContext,
}

impl Body for MLeaderObjectContext {
    fn io<S: BitIo>(&mut self, s: &mut S) -> Result<()> {
        self.prefix.io(s)?;
        self.context.io(s)
    }
}
