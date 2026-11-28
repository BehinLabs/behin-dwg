use crate::bits::{BitIo, HandleRef, Point3};
use crate::error::Result;
use crate::objects::Body;
use crate::objects::fields;
use crate::version::Version;

/// §20.4.39 ELLIPSE (35).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Ellipse {
    /// Centre point (WCS, DXF group 10).
    pub center: Point3,
    /// Endpoint of the major axis relative to the centre (DXF group 11).
    pub major_axis: Point3,
    /// Extrusion direction, the normal of the ellipse's plane (DXF group 210).
    pub extrusion: Point3,
    /// Ratio of the minor axis length to the major axis length (DXF group 40).
    pub axis_ratio: f64,
    /// Start parameter in radians (DXF group 41); 0 for a full ellipse.
    pub start_angle: f64,
    /// End parameter in radians (DXF group 42); 2 pi for a full ellipse.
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
    /// Start point of a RAY, or the point an XLINE passes through (DXF group 10).
    pub point: Point3,
    /// Direction vector, a unit vector in DXF (DXF group 11).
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
    /// Control point location (DXF group 10).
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
    /// Degree of the curve (DXF group 71).
    pub degree: i32,
    /// Fit tolerance (DXF group 44); present when the layout stores fit points.
    pub fit_tolerance: f64,
    /// Tangent direction at the start of the curve (DXF group 12); present with fit points.
    pub start_tangent: Point3,
    /// Tangent direction at the end of the curve (DXF group 13); present with fit points.
    pub end_tangent: Point3,
    /// The curve is rational (DXF spline flag 4).
    pub rational: bool,
    /// The curve is closed (DXF spline flag 1).
    pub closed: bool,
    /// The curve is periodic (DXF spline flag 2).
    pub periodic: bool,
    /// Knot tolerance (DXF group 42).
    pub knot_tolerance: f64,
    /// Control point tolerance (DXF group 43).
    pub control_tolerance: f64,
    /// Control points carry weights.
    pub weighted: bool,
    /// Knot vector (DXF group 40).
    pub knots: Vec<f64>,
    /// Control points with optional weights (DXF groups 10 and 41).
    pub control_points: Vec<ControlPoint>,
    /// Fit points the curve passes through (DXF group 11).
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
    /// Vertex position (WCS, DXF group 11).
    pub point: Point3,
    /// Direction of the segment starting at this vertex (DXF group 12).
    pub direction: Point3,
    /// Direction of the miter at this vertex (DXF group 13).
    pub miter: Point3,
    /// Per line in the style: (segment parameters, area-fill parameters).
    pub lines: Vec<(Vec<f64>, Vec<f64>)>,
}

/// §20.4.50 MLINE (47).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Mline {
    /// Scale factor applied to the style's element offsets (DXF group 40).
    pub scale: f64,
    /// Justification (DXF group 70): 0 top, 1 zero, 2 bottom.
    pub justification: u8,
    /// Start point (WCS, DXF group 10).
    pub base_point: Point3,
    /// Extrusion direction (the plane's normal, DXF group 210).
    pub extrusion: Point3,
    /// Open/closed flag as stored: 1 open, 3 closed.
    pub open_closed: i16,
    /// Number of elements (lines) in the MLINE style; sizes the per-vertex line data.
    pub lines_in_style: u8,
    /// The vertices of the multiline.
    pub vertices: Vec<MlineVertex>,
    /// Handle of the MLINESTYLE object (DXF group 340).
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
