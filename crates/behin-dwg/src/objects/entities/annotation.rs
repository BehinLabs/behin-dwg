use crate::bits::{BitIo, CmColor, HandleRef, Point3};
use crate::error::Result;
use crate::objects::Body;
use crate::objects::fields;
use crate::version::Version;

/// R2018+ MTEXT column and redundant-field block.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct MtextColumns {
    /// Version number of the column block as stored.
    pub version: i16,
    /// Flag stored at the start of the block (read and written unchanged).
    pub default_flag: bool,
    /// Handle read from the block's start (stored as an opaque handle reference).
    pub app: HandleRef,
    /// Attachment point (DXF group 71 values 1 to 9: top-left to bottom-right).
    pub attachment: i32,
    /// X axis direction of the text (repeats the MTEXT's `x_axis`).
    pub x_axis: Point3,
    /// Insertion point (repeats the MTEXT's `insertion`).
    pub insertion: Point3,
    /// Reference rectangle width (repeats the MTEXT's `rect_width`).
    pub rect_width: f64,
    /// Reference rectangle height (repeats the MTEXT's `rect_height`).
    pub rect_height: f64,
    /// Width of the formatted text (repeats the MTEXT's `extents_width`).
    pub extents_width: f64,
    /// Height of the formatted text (repeats the MTEXT's `extents_height`).
    pub extents_height: f64,
    /// 0 none, 1 static, 2 dynamic.
    pub column_type: i16,
    /// Width of each column (DXF group 44); present when `column_type` is not 0.
    pub column_width: f64,
    /// Gap between columns (DXF group 45); present when `column_type` is not 0.
    pub gutter: f64,
    /// Column heights are computed rather than stored.
    pub auto_height: bool,
    /// Columns flow in reverse order.
    pub flow_reversed: bool,
    /// Individual column heights; stored only for dynamic columns without auto height.
    pub column_heights: Vec<f64>,
    column_count: usize,
}

impl MtextColumns {
    fn io<S: BitIo>(&mut self, s: &mut S) -> Result<()> {
        s.bs(&mut self.version)?;
        s.b(&mut self.default_flag)?;
        s.handle(&mut self.app)?;
        s.bl(&mut self.attachment)?;
        s.bd3(&mut self.x_axis)?;
        s.bd3(&mut self.insertion)?;
        s.bd(&mut self.rect_width)?;
        s.bd(&mut self.rect_height)?;
        s.bd(&mut self.extents_width)?;
        s.bd(&mut self.extents_height)?;
        s.bs(&mut self.column_type)?;
        if self.column_type != 0 {
            let len = self.column_heights.len().max(self.column_count);
            self.column_count = fields::count_bl(s, len)?;
            s.bd(&mut self.column_width)?;
            s.bd(&mut self.gutter)?;
            s.b(&mut self.auto_height)?;
            s.b(&mut self.flow_reversed)?;
            if !self.auto_height && self.column_type == 2 {
                fields::vec(s, self.column_count, &mut self.column_heights, |s, h| {
                    s.bd(h)
                })?;
            }
        }
        Ok(())
    }
}

/// §20.4.46 MTEXT (44).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Mtext {
    /// Insertion point (WCS, DXF group 10).
    pub insertion: Point3,
    /// Extrusion direction (the text plane's normal, DXF group 210).
    pub extrusion: Point3,
    /// Direction of the text's X axis (DXF group 11); gives the rotation.
    pub x_axis: Point3,
    /// Reference rectangle width, where text wraps (DXF group 41).
    pub rect_width: f64,
    /// R2007+.
    pub rect_height: f64,
    /// Initial text height (DXF group 40).
    pub text_height: f64,
    /// Attachment point (DXF group 71): 1 top-left, 2 top-centre, 3 top-right, 4 to 6 middle, 7 to
    /// 9 bottom.
    pub attachment: i16,
    /// Drawing direction (DXF group 72): 1 left to right, 3 top to bottom, 5 by style.
    pub drawing_direction: i16,
    /// Height of the formatted text (DXF group 43).
    pub extents_height: f64,
    /// Width of the longest line of formatted text (DXF group 42).
    pub extents_width: f64,
    /// The text with MTEXT formatting codes (DXF groups 1 and 3).
    pub text: String,
    /// Handle of the text style (STYLE table entry, DXF group 7).
    pub style: HandleRef,
    /// R2000+.
    pub linespacing_style: i16,
    /// Line spacing factor (DXF group 44).
    pub linespacing_factor: f64,
    /// A bit of unknown meaning, kept for round trips.
    pub unknown_bit: bool,
    /// R2004+: 0 none, 1 fill, 2 fill with drawing colour, 0x10 text frame (R2018+).
    pub background_flags: i32,
    /// Background fill scale factor (DXF group 45); present when a fill or frame is set.
    pub background_scale: f64,
    /// Background fill colour (DXF groups 63, 421 and 431).
    pub background_color: CmColor,
    /// Background transparency word as stored (DXF group 441).
    pub background_transparency: i32,
    /// R2018+: the stored annotative bit.
    pub annotative_bit: bool,
    /// Column data, present from R2018 when `annotative_bit` is set.
    pub columns: Option<MtextColumns>,
}

impl Body for Mtext {
    fn io<S: BitIo>(&mut self, s: &mut S) -> Result<()> {
        let v = s.version();
        s.bd3(&mut self.insertion)?;
        s.bd3(&mut self.extrusion)?;
        s.bd3(&mut self.x_axis)?;
        s.bd(&mut self.rect_width)?;
        if v >= Version::R2007 {
            s.bd(&mut self.rect_height)?;
        }
        s.bd(&mut self.text_height)?;
        s.bs(&mut self.attachment)?;
        s.bs(&mut self.drawing_direction)?;
        s.bd(&mut self.extents_height)?;
        s.bd(&mut self.extents_width)?;
        s.tv(&mut self.text)?;
        s.handle(&mut self.style)?;
        if v >= Version::R2000 {
            s.bs(&mut self.linespacing_style)?;
            s.bd(&mut self.linespacing_factor)?;
            s.b(&mut self.unknown_bit)?;
        }
        if v >= Version::R2004 {
            s.bl(&mut self.background_flags)?;
            let frame = v >= Version::R2018 && self.background_flags & 0x10 != 0;
            if self.background_flags & 1 != 0 || frame {
                s.bd(&mut self.background_scale)?;
                s.cmc(&mut self.background_color)?;
                s.bl(&mut self.background_transparency)?;
            }
        }
        if v >= Version::R2018 {
            s.b(&mut self.annotative_bit)?;
            if self.annotative_bit {
                self.columns.get_or_insert_with(Default::default).io(s)?;
            } else if s.is_reading() {
                self.columns = None;
            }
        }
        Ok(())
    }
}

/// §20.4.47 LEADER (45).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Leader {
    /// A bit of unknown meaning, kept for round trips.
    pub unknown_bit: bool,
    /// 0 MTEXT, 1 TOLERANCE, 2 INSERT, 3 none.
    pub annotation_type: i16,
    /// Leader path type (DXF group 72): 0 straight line segments, 1 spline.
    pub path_type: i16,
    /// Leader vertices (WCS, DXF group 10).
    pub points: Vec<Point3>,
    /// Origin point as stored (WCS).
    pub origin: Point3,
    /// Extrusion direction (the leader plane's normal, DXF group 210).
    pub extrusion: Point3,
    /// Horizontal direction of the leader (DXF group 211).
    pub x_direction: Point3,
    /// Offset of the last vertex from the annotation block's insertion point (DXF group 212).
    pub block_offset: Point3,
    /// R14+.
    pub end_point_projection: Point3,
    /// R13–R14.
    pub dimgap: f64,
    /// Height of the annotation's bounding box (0 when not stored).
    pub box_height: f64,
    /// Width of the annotation's bounding box (0 when not stored).
    pub box_width: f64,
    /// The hook line follows the X direction (DXF group 75).
    pub hookline_on_x_dir: bool,
    /// An arrowhead is drawn (DXF group 71).
    pub arrowhead_on: bool,
    /// R13–R14: arrowhead type, DIMASZ, and unknowns.
    pub r13_arrowhead_type: i16,
    /// DIMASZ, the arrowhead size (R13 to R14 only).
    pub r13_dimasz: f64,
    /// Values of unknown meaning in R13 to R14 files, kept for round trips.
    pub r13_unknown: (bool, bool, i16, i16, bool, bool),
    /// R2000+ unknowns.
    pub unknown: (i16, bool, bool),
    /// Handle of the annotation entity (MTEXT, TOLERANCE or INSERT; DXF group 340).
    pub annotation: HandleRef,
    /// Handle of the dimension style the leader uses (DXF group 3 holds its name).
    pub dimstyle: HandleRef,
}

impl Body for Leader {
    fn io<S: BitIo>(&mut self, s: &mut S) -> Result<()> {
        let v = s.version();
        s.b(&mut self.unknown_bit)?;
        s.bs(&mut self.annotation_type)?;
        s.bs(&mut self.path_type)?;
        let n = fields::count_bl(s, self.points.len())?;
        fields::vec(s, n, &mut self.points, |s, p| s.bd3(p))?;
        s.bd3(&mut self.origin)?;
        s.bd3(&mut self.extrusion)?;
        s.bd3(&mut self.x_direction)?;
        s.bd3(&mut self.block_offset)?;
        if v >= Version::R14 {
            s.bd3(&mut self.end_point_projection)?;
        }
        if v <= Version::R14 {
            s.bd(&mut self.dimgap)?;
        }
        // From R2010 the MTEXT box is stored only with an annotation (found
        // in the ODA's R2018 files; the spec lists it unconditionally).
        if v < Version::R2010 || self.annotation_type != 3 {
            s.bd(&mut self.box_height)?;
            s.bd(&mut self.box_width)?;
        } else if s.is_reading() {
            self.box_height = 0.0;
            self.box_width = 0.0;
        }
        s.b(&mut self.hookline_on_x_dir)?;
        s.b(&mut self.arrowhead_on)?;
        if v <= Version::R14 {
            s.bs(&mut self.r13_arrowhead_type)?;
            s.bd(&mut self.r13_dimasz)?;
            let u = &mut self.r13_unknown;
            s.b(&mut u.0)?;
            s.b(&mut u.1)?;
            s.bs(&mut u.2)?;
            s.bs(&mut u.3)?;
            s.b(&mut u.4)?;
            s.b(&mut u.5)?;
        } else {
            let u = &mut self.unknown;
            s.bs(&mut u.0)?;
            s.b(&mut u.1)?;
            s.b(&mut u.2)?;
        }
        s.handle(&mut self.annotation)?;
        s.handle(&mut self.dimstyle)
    }
}

/// §20.4.49 TOLERANCE (46).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Tolerance {
    /// R13–R14.
    pub r13_unknown: i16,
    /// Text height (R13 to R14 only).
    pub r13_height: f64,
    /// DIMGAP, the gap between text and frame (R13 to R14 only).
    pub r13_dimgap: f64,
    /// Insertion point (WCS, DXF group 10).
    pub insertion: Point3,
    /// Direction of the text's X axis (DXF group 11).
    pub x_direction: Point3,
    /// Extrusion direction (the text plane's normal, DXF group 210).
    pub extrusion: Point3,
    /// Tolerance string with its frame and symbol codes (DXF group 1).
    pub text: String,
    /// Handle of the dimension style (DXF group 3 holds its name).
    pub dimstyle: HandleRef,
}

impl Body for Tolerance {
    fn io<S: BitIo>(&mut self, s: &mut S) -> Result<()> {
        if s.version() <= Version::R14 {
            s.bs(&mut self.r13_unknown)?;
            s.bd(&mut self.r13_height)?;
            s.bd(&mut self.r13_dimgap)?;
        }
        s.bd3(&mut self.insertion)?;
        s.bd3(&mut self.x_direction)?;
        s.bd3(&mut self.extrusion)?;
        s.tv(&mut self.text)?;
        s.handle(&mut self.dimstyle)
    }
}
