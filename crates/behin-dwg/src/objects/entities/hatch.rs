use crate::bits::{BitIo, HandleRef, Point2, Point3};
use crate::error::Result;
use crate::objects::Body;
use crate::objects::fields;
use crate::version::Version;

/// One gradient colour (R2004+).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct GradientColor {
    /// Position of the colour along the gradient, 0 to 1 (DXF group 463).
    pub value: f64,
    /// A short of unknown meaning, kept for round trips.
    pub unknown: i16,
    /// Colour as stored (DXF group 421, packed RGB).
    pub rgb: i32,
    /// Byte read and written unchanged.
    pub ignored: u8,
}

/// R2004+ gradient fill data.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Gradient {
    /// Non-zero when the hatch is a gradient fill (DXF group 450).
    pub is_gradient: i32,
    /// Reserved value (DXF group 451).
    pub reserved: i32,
    /// Gradient angle in radians (DXF group 460 holds degrees).
    pub angle: f64,
    /// Gradient shift (DXF group 461).
    pub shift: f64,
    /// Non-zero for a one-colour gradient (DXF group 452).
    pub single_color: i32,
    /// Tint of a one-colour gradient (DXF group 462).
    pub tint: f64,
    /// Colour stops of the gradient.
    pub colors: Vec<GradientColor>,
    /// Gradient name, e.g. `LINEAR` (DXF group 470).
    pub name: String,
}

/// A boundary path segment.
#[derive(Debug, Clone, PartialEq)]
pub enum Segment {
    /// A straight edge.
    Line {
        /// Start point in the hatch's OCS (DXF group 10).
        start: Point2,
        /// End point in the hatch's OCS (DXF group 11).
        end: Point2,
    },
    /// A circular arc edge.
    Arc {
        /// Centre point (DXF group 10).
        center: Point2,
        /// Radius (DXF group 40).
        radius: f64,
        /// Start angle in radians (DXF group 50 holds degrees).
        start_angle: f64,
        /// End angle in radians (DXF group 51 holds degrees).
        end_angle: f64,
        /// The arc runs counter-clockwise (DXF group 73).
        ccw: bool,
    },
    /// An elliptical arc edge.
    Ellipse {
        /// Centre point (DXF group 10).
        center: Point2,
        /// Endpoint of the major axis relative to the centre (DXF group 11).
        major_end: Point2,
        /// Ratio of the minor axis length to the major axis length (DXF group 40).
        ratio: f64,
        /// Start angle in radians (DXF group 50 holds degrees).
        start_angle: f64,
        /// End angle in radians (DXF group 51 holds degrees).
        end_angle: f64,
        /// The arc runs counter-clockwise (DXF group 73).
        ccw: bool,
    },
    /// A spline edge.
    Spline {
        /// Degree of the spline (DXF group 94).
        degree: i32,
        /// The spline is rational, so control points carry weights (DXF group 73).
        rational: bool,
        /// The spline is periodic (DXF group 74).
        periodic: bool,
        /// Knot vector (DXF group 40).
        knots: Vec<f64>,
        /// Control points with their weights (DXF groups 10 and 42).
        control_points: Vec<(Point2, f64)>,
        /// R2010+.
        fit_points: Vec<Point2>,
        /// Tangent at the start, stored only with fit points (DXF group 12).
        start_tangent: Point2,
        /// Tangent at the end, stored only with fit points (DXF group 13).
        end_tangent: Point2,
    },
    /// An unknown segment type code; the rest of the hatch is not decoded.
    Unknown(u8),
}

impl Segment {
    fn type_code(&self) -> u8 {
        match self {
            Segment::Line { .. } => 1,
            Segment::Arc { .. } => 2,
            Segment::Ellipse { .. } => 3,
            Segment::Spline { .. } => 4,
            Segment::Unknown(c) => *c,
        }
    }

    fn empty(code: u8) -> Segment {
        let p = Point2::default();
        match code {
            1 => Segment::Line { start: p, end: p },
            2 => Segment::Arc {
                center: p,
                radius: 0.0,
                start_angle: 0.0,
                end_angle: 0.0,
                ccw: false,
            },
            3 => Segment::Ellipse {
                center: p,
                major_end: p,
                ratio: 0.0,
                start_angle: 0.0,
                end_angle: 0.0,
                ccw: false,
            },
            4 => Segment::Spline {
                degree: 0,
                rational: false,
                periodic: false,
                knots: Vec::new(),
                control_points: Vec::new(),
                fit_points: Vec::new(),
                start_tangent: p,
                end_tangent: p,
            },
            c => Segment::Unknown(c),
        }
    }

    fn io<S: BitIo>(&mut self, s: &mut S) -> Result<()> {
        let v = s.version();
        match self {
            Segment::Line { start, end } => {
                s.rd2(start)?;
                s.rd2(end)
            }
            Segment::Arc {
                center,
                radius,
                start_angle,
                end_angle,
                ccw,
            } => {
                s.rd2(center)?;
                s.bd(radius)?;
                s.bd(start_angle)?;
                s.bd(end_angle)?;
                s.b(ccw)
            }
            Segment::Ellipse {
                center,
                major_end,
                ratio,
                start_angle,
                end_angle,
                ccw,
            } => {
                s.rd2(center)?;
                s.rd2(major_end)?;
                s.bd(ratio)?;
                s.bd(start_angle)?;
                s.bd(end_angle)?;
                s.b(ccw)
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
                s.bl(degree)?;
                s.b(rational)?;
                s.b(periodic)?;
                let nk = fields::count_bl(s, knots.len())?;
                let nc = fields::count_bl(s, control_points.len())?;
                fields::vec(s, nk, knots, |s, k| s.bd(k))?;
                let rational = *rational;
                fields::vec(s, nc, control_points, |s, (p, w)| {
                    s.rd2(p)?;
                    if rational {
                        s.bd(w)?;
                    }
                    Ok(())
                })?;
                if v >= Version::R2010 {
                    let nf = fields::count_bl(s, fit_points.len())?;
                    fields::vec(s, nf, fit_points, |s, p| s.rd2(p))?;
                    if nf > 0 {
                        s.rd2(start_tangent)?;
                        s.rd2(end_tangent)?;
                    }
                }
                Ok(())
            }
            Segment::Unknown(_) => Ok(()),
        }
    }
}

/// A boundary path.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct BoundaryPath {
    /// Boundary path type flags (DXF group 92): 1 external, 2 polyline, 4 derived, 8 textbox, 16
    /// outermost.
    pub flags: i32,
    /// Edge paths (flag bit 2 clear).
    pub segments: Vec<Segment>,
    /// Polyline paths (flag bit 2 set): (point, bulge).
    pub has_bulges: bool,
    /// Polyline paths: the polyline is closed (DXF group 73).
    pub closed: bool,
    /// Polyline paths: (vertex, bulge) pairs (DXF groups 10 and 42); the bulge is stored only when
    /// `has_bulges` is set.
    pub polyline: Vec<(Point2, f64)>,
    /// Number of source boundary objects this path references (DXF group 97).
    pub num_boundary_handles: usize,
}

impl BoundaryPath {
    fn is_polyline(&self) -> bool {
        self.flags & 2 != 0
    }

    /// Returns false if an unknown segment type stops decoding.
    fn io<S: BitIo>(&mut self, s: &mut S) -> Result<bool> {
        s.bl(&mut self.flags)?;
        if !self.is_polyline() {
            let n = fields::count_bl(s, self.segments.len())?;
            if s.is_reading() {
                self.segments.clear();
            }
            for i in 0..n {
                let mut code = self.segments.get(i).map_or(0, Segment::type_code);
                s.rc(&mut code)?;
                if s.is_reading() {
                    self.segments.push(Segment::empty(code));
                }
                let seg = &mut self.segments[i];
                if let Segment::Unknown(_) = seg {
                    return Ok(false);
                }
                seg.io(s)?;
            }
        } else {
            s.b(&mut self.has_bulges)?;
            s.b(&mut self.closed)?;
            let n = fields::count_bl(s, self.polyline.len())?;
            let bulges = self.has_bulges;
            fields::vec(s, n, &mut self.polyline, |s, (p, b)| {
                s.rd2(p)?;
                if bulges {
                    s.bd(b)?;
                }
                Ok(())
            })?;
        }
        self.num_boundary_handles = fields::count_bl(s, self.num_boundary_handles)?;
        Ok(true)
    }
}

/// A pattern definition line.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PatternLine {
    /// Line angle in radians (DXF group 53 holds degrees).
    pub angle: f64,
    /// Base point of the line (DXF groups 43 and 44).
    pub base: Point2,
    /// Offset between successive lines (DXF groups 45 and 46).
    pub offset: Point2,
    /// Dash lengths: positive dash, negative gap, zero dot (DXF group 49).
    pub dashes: Vec<f64>,
}

/// §20.4.75 HATCH.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Hatch {
    /// R2004+.
    pub gradient: Gradient,
    /// OCS Z of the hatch (DXF group 30).
    pub elevation: f64,
    /// Extrusion direction (the hatch plane's normal, DXF group 210).
    pub extrusion: Point3,
    /// Hatch pattern name (DXF group 2), e.g. `SOLID`.
    pub name: String,
    /// Solid fill rather than a pattern (DXF group 70).
    pub solid_fill: bool,
    /// The hatch is associative with its boundary (DXF group 71).
    pub associative: bool,
    /// Boundary paths.
    pub paths: Vec<BoundaryPath>,
    /// Hatch style (DXF group 75): 0 normal, 1 outer, 2 ignore.
    pub style: i16,
    /// Pattern type (DXF group 76): 0 user-defined, 1 predefined, 2 custom.
    pub pattern_type: i16,
    /// Pattern angle in radians (DXF group 52 holds degrees); stored for pattern fills only.
    pub angle: f64,
    /// Pattern scale, or line spacing for a user-defined pattern (DXF group 41).
    pub scale_or_spacing: f64,
    /// User-defined pattern: a second set of lines at 90 degrees (DXF group 77).
    pub double_hatch: bool,
    /// Pattern definition lines (DXF group 78 counts them).
    pub pattern_lines: Vec<PatternLine>,
    /// Pixel size used for associative hatches (DXF group 47); stored when a path has flag 4.
    pub pixel_size: f64,
    /// Seed points in the OCS (DXF group 10 after group 98).
    pub seed_points: Vec<Point2>,
    /// Handles of the source boundary objects of all paths, in path order (DXF group 330).
    pub boundary_handles: Vec<HandleRef>,
    /// An unknown boundary segment type was found; the rest is in `rest`.
    pub truncated: bool,
}

impl Body for Hatch {
    fn io<S: BitIo>(&mut self, s: &mut S) -> Result<()> {
        if s.version() >= Version::R2004 {
            let g = &mut self.gradient;
            s.bl(&mut g.is_gradient)?;
            s.bl(&mut g.reserved)?;
            s.bd(&mut g.angle)?;
            s.bd(&mut g.shift)?;
            s.bl(&mut g.single_color)?;
            s.bd(&mut g.tint)?;
            let n = fields::count_bl(s, g.colors.len())?;
            fields::vec(s, n, &mut g.colors, |s, c| {
                s.bd(&mut c.value)?;
                s.bs(&mut c.unknown)?;
                s.bl(&mut c.rgb)?;
                s.rc(&mut c.ignored)
            })?;
            s.tv(&mut g.name)?;
        }
        s.bd(&mut self.elevation)?;
        s.bd3(&mut self.extrusion)?;
        s.tv(&mut self.name)?;
        s.b(&mut self.solid_fill)?;
        s.b(&mut self.associative)?;
        let n = fields::count_bl(s, self.paths.len())?;
        if s.is_reading() {
            self.paths.clear();
        }
        for i in 0..n {
            if s.is_reading() {
                self.paths.push(BoundaryPath::default());
            }
            if !self.paths[i].io(s)? {
                self.truncated = true;
                return Ok(());
            }
        }
        s.bs(&mut self.style)?;
        s.bs(&mut self.pattern_type)?;
        if !self.solid_fill {
            s.bd(&mut self.angle)?;
            s.bd(&mut self.scale_or_spacing)?;
            s.b(&mut self.double_hatch)?;
            let n = fields::count_bs(s, self.pattern_lines.len())?;
            fields::vec(s, n, &mut self.pattern_lines, |s, l| {
                s.bd(&mut l.angle)?;
                s.bd2(&mut l.base)?;
                s.bd2(&mut l.offset)?;
                let n = fields::count_bs(s, l.dashes.len())?;
                fields::vec(s, n, &mut l.dashes, |s, d| s.bd(d))
            })?;
        }
        if self.paths.iter().any(|p| p.flags & 4 != 0) {
            s.bd(&mut self.pixel_size)?;
        }
        let n = fields::count_bl(s, self.seed_points.len())?;
        fields::vec(s, n, &mut self.seed_points, |s, p| s.rd2(p))?;
        let total = self.paths.iter().map(|p| p.num_boundary_handles).sum();
        fields::handles(s, total, &mut self.boundary_handles)
    }
}
