use crate::bits::{BitIo, HandleRef, Point3};
use crate::error::Result;
use crate::objects::Body;
use crate::objects::fields;
use crate::version::Version;

/// §20.4.39 ELLIPSE (35).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Ellipse {
    pub center: Point3,
    pub major_axis: Point3,
    pub extrusion: Point3,
    pub axis_ratio: f64,
    pub start_angle: f64,
    pub end_angle: f64,
}

impl Body for Ellipse {
    fn io<S: BitIo>(&mut self, s: &mut S) -> Result<()> {
        s.bd3(&mut self.center)?;
        s.bd3(&mut self.major_axis)?;
        s.bd3(&mut self.extrusion)?;
        s.bd(&mut self.axis_ratio)?;
        s.bd(&mut self.start_angle)?;
        s.bd(&mut self.end_angle)
    }
}

/// §20.4.42 RAY (40) and §20.4.43 XLINE (41).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Ray {
    pub point: Point3,
    pub vector: Point3,
}

impl Body for Ray {
    fn io<S: BitIo>(&mut self, s: &mut S) -> Result<()> {
        s.bd3(&mut self.point)?;
        s.bd3(&mut self.vector)
    }
}

/// A SPLINE control point.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ControlPoint {
    pub point: Point3,
    /// Present only for weighted splines.
    pub weight: f64,
}

/// §20.4.40 SPLINE (36).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Spline {
    /// As stored. 1: control points and knots; 2: fit points only. From R2013 the
    /// layout follows [`Spline::effective_scenario`] instead.
    pub scenario: i32,
    /// R2013+.
    pub spline_flags: i32,
    /// R2013+.
    pub knot_parameter: i32,
    pub degree: i32,
    pub fit_tolerance: f64,
    pub start_tangent: Point3,
    pub end_tangent: Point3,
    pub rational: bool,
    pub closed: bool,
    pub periodic: bool,
    pub knot_tolerance: f64,
    pub control_tolerance: f64,
    pub weighted: bool,
    pub knots: Vec<f64>,
    pub control_points: Vec<ControlPoint>,
    pub fit_points: Vec<Point3>,
}

impl Spline {
    /// The scenario that decides the layout. From R2013 it is derived from the
    /// spline flags (bit 0: fit-point method → 2) and the knot parameter
    /// (15 = custom → 1), regardless of the stored value.
    pub fn effective_scenario(&self, v: Version) -> i32 {
        let mut scenario = self.scenario;
        if v >= Version::R2013 {
            if self.spline_flags & 1 != 0 {
                scenario = 2;
            }
            if self.knot_parameter == 15 {
                scenario = 1;
            }
        }
        scenario
    }
}

impl Body for Spline {
    fn io<S: BitIo>(&mut self, s: &mut S) -> Result<()> {
        s.bl(&mut self.scenario)?;
        if s.version() >= Version::R2013 {
            s.bl(&mut self.spline_flags)?;
            s.bl(&mut self.knot_parameter)?;
        }
        s.bl(&mut self.degree)?;
        let scenario = self.effective_scenario(s.version());
        let (mut nknots, mut nctrl, mut nfit) = (0, 0, 0);
        if scenario & 2 != 0 {
            s.bd(&mut self.fit_tolerance)?;
            s.bd3(&mut self.start_tangent)?;
            s.bd3(&mut self.end_tangent)?;
            nfit = fields::count_bl(s, self.fit_points.len())?;
        }
        if scenario & 1 != 0 {
            s.b(&mut self.rational)?;
            s.b(&mut self.closed)?;
            s.b(&mut self.periodic)?;
            s.bd(&mut self.knot_tolerance)?;
            s.bd(&mut self.control_tolerance)?;
            nknots = fields::count_bl(s, self.knots.len())?;
            nctrl = fields::count_bl(s, self.control_points.len())?;
            s.b(&mut self.weighted)?;
        }
        fields::vec(s, nknots, &mut self.knots, |s, k| s.bd(k))?;
        let weighted = self.weighted;
        fields::vec(s, nctrl, &mut self.control_points, |s, c| {
            s.bd3(&mut c.point)?;
            if weighted {
                s.bd(&mut c.weight)?;
            }
            Ok(())
        })?;
        fields::vec(s, nfit, &mut self.fit_points, |s, p| s.bd3(p))
    }
}

/// One MLINE vertex.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct MlineVertex {
    pub point: Point3,
    pub direction: Point3,
    pub miter: Point3,
    /// Per line in the style: (segment parameters, area-fill parameters).
    pub lines: Vec<(Vec<f64>, Vec<f64>)>,
}

/// §20.4.50 MLINE (47).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Mline {
    pub scale: f64,
    pub justification: u8,
    pub base_point: Point3,
    pub extrusion: Point3,
    pub open_closed: i16,
    pub lines_in_style: u8,
    pub vertices: Vec<MlineVertex>,
    pub style: HandleRef,
}

impl Body for Mline {
    fn io<S: BitIo>(&mut self, s: &mut S) -> Result<()> {
        s.bd(&mut self.scale)?;
        s.rc(&mut self.justification)?;
        s.bd3(&mut self.base_point)?;
        s.bd3(&mut self.extrusion)?;
        s.bs(&mut self.open_closed)?;
        s.rc(&mut self.lines_in_style)?;
        let n = fields::count_bs(s, self.vertices.len())?;
        let lines = self.lines_in_style as usize;
        fields::vec(s, n, &mut self.vertices, |s, v| {
            s.bd3(&mut v.point)?;
            s.bd3(&mut v.direction)?;
            s.bd3(&mut v.miter)?;
            fields::vec(s, lines, &mut v.lines, |s, (seg, fill)| {
                let n = fields::count_bs(s, seg.len())?;
                fields::vec(s, n, seg, |s, p| s.bd(p))?;
                let n = fields::count_bs(s, fill.len())?;
                fields::vec(s, n, fill, |s, p| s.bd(p))
            })
        })?;
        s.handle(&mut self.style)
    }
}
