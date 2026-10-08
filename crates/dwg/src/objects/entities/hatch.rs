use crate::bits::{BitIo, HandleRef, Point2, Point3};
use crate::error::Result;
use crate::objects::Body;
use crate::objects::fields;
use crate::version::Version;

/// One gradient colour (R2004+).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct GradientColor {
    pub value: f64,
    pub unknown: i16,
    pub rgb: i32,
    pub ignored: u8,
}

/// R2004+ gradient fill data.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Gradient {
    pub is_gradient: i32,
    pub reserved: i32,
    pub angle: f64,
    pub shift: f64,
    pub single_color: i32,
    pub tint: f64,
    pub colors: Vec<GradientColor>,
    pub name: String,
}

/// A boundary path segment.
#[derive(Debug, Clone, PartialEq)]
pub enum Segment {
    Line {
        start: Point2,
        end: Point2,
    },
    Arc {
        center: Point2,
        radius: f64,
        start_angle: f64,
        end_angle: f64,
        ccw: bool,
    },
    Ellipse {
        center: Point2,
        major_end: Point2,
        ratio: f64,
        start_angle: f64,
        end_angle: f64,
        ccw: bool,
    },
    Spline {
        degree: i32,
        rational: bool,
        periodic: bool,
        knots: Vec<f64>,
        control_points: Vec<(Point2, f64)>,
        /// R2010+.
        fit_points: Vec<Point2>,
        start_tangent: Point2,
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
    pub flags: i32,
    /// Edge paths (flag bit 2 clear).
    pub segments: Vec<Segment>,
    /// Polyline paths (flag bit 2 set): (point, bulge).
    pub has_bulges: bool,
    pub closed: bool,
    pub polyline: Vec<(Point2, f64)>,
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
    pub angle: f64,
    pub base: Point2,
    pub offset: Point2,
    pub dashes: Vec<f64>,
}

/// §20.4.75 HATCH.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Hatch {
    /// R2004+.
    pub gradient: Gradient,
    pub elevation: f64,
    pub extrusion: Point3,
    pub name: String,
    pub solid_fill: bool,
    pub associative: bool,
    pub paths: Vec<BoundaryPath>,
    pub style: i16,
    pub pattern_type: i16,
    pub angle: f64,
    pub scale_or_spacing: f64,
    pub double_hatch: bool,
    pub pattern_lines: Vec<PatternLine>,
    pub pixel_size: f64,
    pub seed_points: Vec<Point2>,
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
