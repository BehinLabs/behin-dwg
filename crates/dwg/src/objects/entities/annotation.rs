use crate::bits::{BitIo, CmColor, HandleRef, Point3};
use crate::error::Result;
use crate::objects::Body;
use crate::objects::fields;
use crate::version::Version;

/// R2018+ MTEXT column and redundant-field block.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct MtextColumns {
    pub version: i16,
    pub default_flag: bool,
    pub app: HandleRef,
    pub attachment: i32,
    pub x_axis: Point3,
    pub insertion: Point3,
    pub rect_width: f64,
    pub rect_height: f64,
    pub extents_width: f64,
    pub extents_height: f64,
    /// 0 none, 1 static, 2 dynamic.
    pub column_type: i16,
    pub column_width: f64,
    pub gutter: f64,
    pub auto_height: bool,
    pub flow_reversed: bool,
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
    pub insertion: Point3,
    pub extrusion: Point3,
    pub x_axis: Point3,
    pub rect_width: f64,
    /// R2007+.
    pub rect_height: f64,
    pub text_height: f64,
    pub attachment: i16,
    pub drawing_direction: i16,
    pub extents_height: f64,
    pub extents_width: f64,
    pub text: String,
    pub style: HandleRef,
    /// R2000+.
    pub linespacing_style: i16,
    pub linespacing_factor: f64,
    pub unknown_bit: bool,
    /// R2004+: 0 none, 1 fill, 2 fill with drawing colour, 0x10 text frame (R2018+).
    pub background_flags: i32,
    pub background_scale: f64,
    pub background_color: CmColor,
    pub background_transparency: i32,
    /// R2018+: the stored annotative bit.
    pub annotative_bit: bool,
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
    pub unknown_bit: bool,
    /// 0 MTEXT, 1 TOLERANCE, 2 INSERT, 3 none.
    pub annotation_type: i16,
    pub path_type: i16,
    pub points: Vec<Point3>,
    pub origin: Point3,
    pub extrusion: Point3,
    pub x_direction: Point3,
    pub block_offset: Point3,
    /// R14+.
    pub end_point_projection: Point3,
    /// R13–R14.
    pub dimgap: f64,
    pub box_height: f64,
    pub box_width: f64,
    pub hookline_on_x_dir: bool,
    pub arrowhead_on: bool,
    /// R13–R14: arrowhead type, DIMASZ, and unknowns.
    pub r13_arrowhead_type: i16,
    pub r13_dimasz: f64,
    pub r13_unknown: (bool, bool, i16, i16, bool, bool),
    /// R2000+ unknowns.
    pub unknown: (i16, bool, bool),
    pub annotation: HandleRef,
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
    pub r13_height: f64,
    pub r13_dimgap: f64,
    pub insertion: Point3,
    pub x_direction: Point3,
    pub extrusion: Point3,
    pub text: String,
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
