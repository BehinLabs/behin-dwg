//! §20.4.48 MLEADER, §20.4.86 MLeaderAnnotContext, §20.4.87 MLEADERSTYLE.

use crate::bits::{BitIo, CmColor, HandleRef, Point3};
use crate::error::Result;
use crate::objects::Body;
use crate::objects::fields;
use crate::version::Version;

/// A leader-line break: the gaps drawn in one segment of a leader line.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct BreakInfo {
    /// Index of the leader line segment the breaks apply to.
    pub segment_index: i32,
    /// Break (start point, end point) pairs along the segment.
    pub pairs: Vec<(Point3, Point3)>,
}

/// One leader line of a root: its vertices, breaks and per-line overrides.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct LeaderLine {
    /// Vertices of the line, from the arrowhead end towards the landing (DXF group 10).
    pub points: Vec<Point3>,
    /// Breaks in the line's segments.
    pub breaks: Vec<BreakInfo>,
    /// Index of the line within its root (DXF group 91 in the DXF layout).
    pub index: i32,
    /// R2010+.
    pub leader_type: i16,
    /// Line colour override (DXF group 92).
    pub color: CmColor,
    /// Handle of the line's linetype override (DXF group 340).
    pub ltype: HandleRef,
    /// Lineweight override in DWG lineweight units (DXF group 171).
    pub lineweight: i32,
    /// Arrowhead size override (DXF group 40).
    pub arrow_size: f64,
    /// Handle of the arrowhead block override (DXF group 341).
    pub arrow: HandleRef,
    /// Bit mask of the properties this line overrides (DXF group 93).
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

/// A leader root: the connection to the content and the leader lines that start there.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct LeaderRoot {
    /// The root's content is valid (DXF group 290).
    pub content_valid: bool,
    /// A bit of unknown meaning, kept for round trips.
    pub unknown: bool,
    /// Connection point where the leader meets the content (DXF group 10).
    pub connection: Point3,
    /// Direction of the landing from the connection point (DXF group 11).
    pub direction: Point3,
    /// Break (start point, end point) pairs on the landing (DXF groups 12 and 13).
    pub breaks: Vec<(Point3, Point3)>,
    /// Index of the root within the context (DXF group 90).
    pub index: i32,
    /// Length of the landing (dogleg) line (DXF group 40).
    pub landing_distance: f64,
    /// The leader lines attached to this root.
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

/// The text content of a multileader context.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct MLeaderText {
    /// The text, with MTEXT formatting codes (DXF group 304).
    pub label: String,
    /// Normal of the text plane (DXF group 11).
    pub normal: Point3,
    /// Handle of the text style (DXF group 340).
    pub style: HandleRef,
    /// Text location (DXF group 12).
    pub location: Point3,
    /// Direction of the text baseline (DXF group 13).
    pub direction: Point3,
    /// Text rotation in radians (DXF group 42).
    pub rotation: f64,
    /// Width of the text's bounding box (DXF group 43).
    pub boundary_width: f64,
    /// Height of the text's bounding box (DXF group 44).
    pub boundary_height: f64,
    /// Line spacing factor (DXF group 45).
    pub line_spacing_factor: f64,
    /// Line spacing style (DXF group 170).
    pub line_spacing_style: i16,
    /// Text colour (DXF group 90).
    pub color: CmColor,
    /// Text alignment (DXF group 171).
    pub alignment: i16,
    /// Text flow direction (DXF group 172).
    pub flow_direction: i16,
    /// Background fill colour (DXF group 91).
    pub background_color: CmColor,
    /// Background fill scale factor (DXF group 141).
    pub background_scale: f64,
    /// Background transparency word as stored (DXF group 92).
    pub background_transparency: i32,
    /// The background fill is on (DXF group 291).
    pub background_fill: bool,
    /// The background mask fill is on (DXF group 292).
    pub background_mask_fill: bool,
    /// Column type (DXF group 173): 0 none, 1 static, 2 dynamic.
    pub column_type: i16,
    /// Column height is computed (DXF group 293).
    pub auto_height: bool,
    /// Width of each column (DXF group 142).
    pub column_width: f64,
    /// Gap between columns (DXF group 143).
    pub column_gutter: f64,
    /// Columns flow in reverse order (DXF group 294).
    pub column_flow_reversed: bool,
    /// Individual column sizes (DXF group 144).
    pub column_sizes: Vec<f64>,
    /// Words are broken at the box edge (DXF group 295).
    pub word_break: bool,
    /// A bit of unknown meaning, kept for round trips.
    pub unknown: bool,
}

/// The block content of a multileader context.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct MLeaderBlock {
    /// Handle of the block record used as content (DXF group 341).
    pub block: HandleRef,
    /// Normal of the block's plane (DXF group 14).
    pub normal: Point3,
    /// Block location (DXF group 15).
    pub location: Point3,
    /// Block scale factors (DXF group 16).
    pub scale: Point3,
    /// Block rotation in radians (DXF group 46).
    pub rotation: f64,
    /// Block colour (DXF group 93).
    pub color: CmColor,
    /// The block's 4x4 transformation matrix, 16 values in stored order (DXF group 47).
    pub transform: [f64; 16],
}

/// §20.4.86: the content and leaders of a multileader.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct MLeaderContext {
    /// The leader roots.
    pub roots: Vec<LeaderRoot>,
    /// Overall content scale (DXF group 40).
    pub overall_scale: f64,
    /// Content base point (DXF group 10).
    pub content_base: Point3,
    /// Text height (DXF group 41).
    pub text_height: f64,
    /// Arrowhead size (DXF group 140).
    pub arrow_size: f64,
    /// Gap between landing and text (DXF group 145).
    pub landing_gap: f64,
    /// Text attachment on the left side (DXF group 174).
    pub left_attachment: i16,
    /// Text attachment on the right side (DXF group 175).
    pub right_attachment: i16,
    /// Text alignment type (DXF group 176).
    pub text_align: i16,
    /// Block attachment type (DXF group 177).
    pub attachment_type: i16,
    /// Text content; `None` when the content is a block or absent.
    pub text: Option<MLeaderText>,
    /// Block content, stored only when there is no text content.
    pub block: Option<MLeaderBlock>,
    /// Base point of the leader (DXF group 110).
    pub base_point: Point3,
    /// Direction at the base point (DXF group 111).
    pub base_direction: Point3,
    /// Vertical direction at the base point (DXF group 112).
    pub base_vertical: Point3,
    /// The normal is reversed (DXF group 297).
    pub normal_reversed: bool,
    /// R2010+.
    pub top_attachment: i16,
    /// Text attachment at the bottom (DXF group 272).
    pub bottom_attachment: i16,
}

impl MLeaderContext {
    /// Reads or writes the context in the layout shared by MLEADER and the standalone context
    /// object.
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

/// The attribute text assigned to one ATTDEF of a block content.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct BlockLabel {
    /// Handle of the block's ATTDEF (DXF group 330).
    pub attdef: HandleRef,
    /// Attribute text (DXF group 302).
    pub text: String,
    /// Index of the attribute in the user interface (DXF group 177).
    pub ui_index: i16,
    /// Width of the attribute text (DXF group 44).
    pub width: f64,
}

/// §20.4.48 MLEADER (DXF name MULTILEADER).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct MLeader {
    /// R2010+ (expected 2).
    pub version: i16,
    /// The content and leader roots (the annotation context data).
    pub context: MLeaderContext,
    /// Handle of the MLEADERSTYLE (DXF group 340).
    pub style: HandleRef,
    /// Bit mask of the style properties this multileader overrides (DXF group 90).
    pub override_flags: i32,
    /// Leader line type (DXF group 170): 0 invisible, 1 straight, 2 spline.
    pub leader_type: i16,
    /// Leader line colour (DXF group 91).
    pub leader_color: CmColor,
    /// Handle of the leader line linetype (DXF group 341).
    pub leader_ltype: HandleRef,
    /// Leader line lineweight in DWG lineweight units (DXF group 171).
    pub leader_lineweight: i32,
    /// The landing is enabled (DXF group 290).
    pub landing_enabled: bool,
    /// The dogleg is enabled (DXF group 291).
    pub dogleg_enabled: bool,
    /// Landing (dogleg) length (DXF group 41).
    pub landing_distance: f64,
    /// Handle of the arrowhead block (DXF group 342).
    pub arrow_head: HandleRef,
    /// Arrowhead size (DXF group 42).
    pub arrow_size: f64,
    /// Content type (DXF group 172): 0 none, 1 block, 2 MTEXT, 3 tolerance.
    pub content_type: i16,
    /// Handle of the text style (DXF group 343).
    pub text_style: HandleRef,
    /// Text attachment on the left side (DXF group 173).
    pub left_attachment: i16,
    /// Text attachment on the right side (DXF group 95).
    pub right_attachment: i16,
    /// Text angle type (DXF group 174).
    pub text_angle_type: i16,
    /// A value of unknown meaning, kept for round trips.
    pub unknown: i16,
    /// Text colour (DXF group 92).
    pub text_color: CmColor,
    /// The text has a frame (DXF group 292).
    pub text_frame: bool,
    /// Handle of the content block record (DXF group 344).
    pub block_style: HandleRef,
    /// Block content colour (DXF group 93).
    pub block_color: CmColor,
    /// Block content scale factors (DXF group 10).
    pub block_scale: Point3,
    /// Block content rotation in radians (DXF group 43).
    pub block_rotation: f64,
    /// Block connection type (DXF group 176).
    pub block_attachment_type: i16,
    /// The multileader is annotative (DXF group 293).
    pub annotative: bool,
    /// Up to R2007.
    pub arrow_heads: Vec<(bool, HandleRef)>,
    /// Attribute texts for the content block's ATTDEFs.
    pub block_labels: Vec<BlockLabel>,
    /// The text direction is negative (DXF group 294).
    pub text_direction_negative: bool,
    /// In-place-editor text alignment (DXF group 178).
    pub ipe_align: i16,
    /// Text attachment point as justification (DXF group 179).
    pub justification: i16,
    /// Scale factor of the multileader (DXF group 45).
    pub scale_factor: f64,
    /// R2010+.
    pub attachment_direction: i16,
    /// Text attachment at the top (DXF group 273).
    pub top_attachment: i16,
    /// Text attachment at the bottom (DXF group 272).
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
    /// Content type (DXF group 170): 0 none, 1 block, 2 MTEXT, 3 tolerance.
    pub content_type: i16,
    /// Order in which the content and leaders are drawn (DXF group 171).
    pub draw_mleader_order: i16,
    /// Order in which the leader line parts are drawn (DXF group 172).
    pub draw_leader_order: i16,
    /// Maximum number of points per leader line (DXF group 90).
    pub max_leader_points: i32,
    /// Angle constraint of the first segment, in radians (DXF group 40).
    pub first_segment_angle: f64,
    /// Angle constraint of the second segment, in radians (DXF group 41).
    pub second_segment_angle: f64,
    /// Leader line type (DXF group 173): 0 invisible, 1 straight, 2 spline.
    pub leader_type: i16,
    /// Leader line colour (DXF group 91).
    pub leader_color: CmColor,
    /// Handle of the leader line linetype (DXF group 340).
    pub leader_ltype: HandleRef,
    /// Leader line lineweight in DWG lineweight units (DXF group 92).
    pub leader_lineweight: i32,
    /// The landing is enabled (DXF group 290).
    pub landing_enabled: bool,
    /// Gap between landing and text (DXF group 42).
    pub landing_gap: f64,
    /// The dogleg is enabled (DXF group 291).
    pub dogleg_enabled: bool,
    /// Landing (dogleg) length (DXF group 43).
    pub landing_distance: f64,
    /// Style description (DXF group 3).
    pub description: String,
    /// Handle of the arrowhead block (DXF group 341).
    pub arrow_head: HandleRef,
    /// Arrowhead size (DXF group 44).
    pub arrow_size: f64,
    /// Default MTEXT contents (DXF group 300).
    pub default_text: String,
    /// Handle of the text style (DXF group 342).
    pub text_style: HandleRef,
    /// Text attachment on the left side (DXF group 174).
    pub left_attachment: i16,
    /// Text attachment on the right side (DXF group 178).
    pub right_attachment: i16,
    /// New format only.
    pub text_angle_type: i16,
    /// Text alignment (DXF group 176).
    pub text_alignment: i16,
    /// Text colour (DXF group 93).
    pub text_color: CmColor,
    /// Text height (DXF group 45).
    pub text_height: f64,
    /// The text has a frame (DXF group 292).
    pub text_frame: bool,
    /// New format only.
    pub always_align_left: bool,
    /// Space used when aligning multileaders (DXF group 46).
    pub align_space: f64,
    /// Handle of the content block record (DXF group 343).
    pub block: HandleRef,
    /// Block content colour (DXF group 94).
    pub block_color: CmColor,
    /// Block content scale factors (DXF groups 47, 49 and 140).
    pub block_scale: Point3,
    /// Block scaling is enabled (DXF group 293).
    pub block_scale_enabled: bool,
    /// Block content rotation in radians (DXF group 141).
    pub block_rotation: f64,
    /// Block rotation is enabled (DXF group 294).
    pub block_rotation_enabled: bool,
    /// Block connection type (DXF group 177).
    pub block_connection: i16,
    /// Scale factor of the style (DXF group 142).
    pub scale_factor: f64,
    /// A property of the style was changed since it was last updated (DXF group 295).
    pub property_changed: bool,
    /// The style is annotative (DXF group 296).
    pub annotative: bool,
    /// Size of leader line breaks (DXF group 143).
    pub break_size: f64,
    /// R2010+.
    pub attachment_direction: i16,
    /// Text attachment at the top (DXF group 273).
    pub top_attachment: i16,
    /// Text attachment at the bottom (DXF group 272).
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
    /// R2010+: the object has a "file to extension dictionary" flag set (stored unchanged).
    pub has_file_to_extension_dictionary: bool,
    /// R2010+: whether this is the default context (DXF group 290).
    pub default_flag: bool,
    /// The AcDbScale object.
    pub scale: HandleRef,
}

impl AnnotScaleContext {
    /// Reads or writes the context prefix; only the scale handle is stored before R2010.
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
    /// The annotation-scale context prefix.
    pub prefix: AnnotScaleContext,
    /// The multileader content and leaders for this scale.
    pub context: MLeaderContext,
}

impl Body for MLeaderObjectContext {
    fn io<S: BitIo>(&mut self, s: &mut S) -> Result<()> {
        self.prefix.io(s)?;
        self.context.io(s)
    }
}
