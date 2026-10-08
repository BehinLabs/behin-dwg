//! Simple geometric entities.

use crate::bits::{BitIo, Point3};
use crate::error::Result;
use crate::objects::Body;
use crate::version::Version;

/// §20.4.21 LINE (19).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Line {
    pub start: Point3,
    pub end: Point3,
    pub thickness: f64,
    pub extrusion: Point3,
}

impl Body for Line {
    fn io<S: BitIo>(&mut self, s: &mut S) -> Result<()> {
        if s.version() <= Version::R14 {
            s.bd3(&mut self.start)?;
            s.bd3(&mut self.end)?;
        } else {
            let zero = |z: f64| z.to_bits() == 0.0f64.to_bits();
            let mut z_zero = !s.is_reading() && zero(self.start.z) && zero(self.end.z);
            s.b(&mut z_zero)?;
            s.rd(&mut self.start.x)?;
            s.dd(&mut self.end.x, self.start.x)?;
            s.rd(&mut self.start.y)?;
            s.dd(&mut self.end.y, self.start.y)?;
            if z_zero {
                self.start.z = 0.0;
                self.end.z = 0.0;
            } else {
                s.rd(&mut self.start.z)?;
                s.dd(&mut self.end.z, self.start.z)?;
            }
        }
        s.bt(&mut self.thickness)?;
        s.be(&mut self.extrusion)
    }
}

/// §20.4.20 CIRCLE (18).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Circle {
    pub center: Point3,
    pub radius: f64,
    pub thickness: f64,
    pub extrusion: Point3,
}

impl Body for Circle {
    fn io<S: BitIo>(&mut self, s: &mut S) -> Result<()> {
        s.bd3(&mut self.center)?;
        s.bd(&mut self.radius)?;
        s.bt(&mut self.thickness)?;
        s.be(&mut self.extrusion)
    }
}

/// §20.4.18 ARC (17).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Arc {
    pub center: Point3,
    pub radius: f64,
    pub thickness: f64,
    pub extrusion: Point3,
    pub start_angle: f64,
    pub end_angle: f64,
}

impl Body for Arc {
    fn io<S: BitIo>(&mut self, s: &mut S) -> Result<()> {
        s.bd3(&mut self.center)?;
        s.bd(&mut self.radius)?;
        s.bt(&mut self.thickness)?;
        s.be(&mut self.extrusion)?;
        s.bd(&mut self.start_angle)?;
        s.bd(&mut self.end_angle)
    }
}

/// §20.4.31 POINT (27).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Point {
    pub position: Point3,
    pub thickness: f64,
    pub extrusion: Point3,
    pub x_axis_angle: f64,
}

impl Body for Point {
    fn io<S: BitIo>(&mut self, s: &mut S) -> Result<()> {
        s.bd3(&mut self.position)?;
        s.bt(&mut self.thickness)?;
        s.be(&mut self.extrusion)?;
        s.bd(&mut self.x_axis_angle)
    }
}

/// §20.4.32 3DFACE (28).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Face3d {
    pub corners: [Point3; 4],
    pub invisible_edges: i16,
    /// R2000+: how the face was stored (kept for round trips).
    pub has_no_flags: bool,
    pub z_is_zero: bool,
}

impl Body for Face3d {
    fn io<S: BitIo>(&mut self, s: &mut S) -> Result<()> {
        if s.version() <= Version::R14 {
            for c in &mut self.corners {
                s.bd3(c)?;
            }
            return s.bs(&mut self.invisible_edges);
        }
        if !s.is_reading() {
            self.has_no_flags &= self.invisible_edges == 0;
            self.z_is_zero &= self.corners[0].z.to_bits() == 0.0f64.to_bits();
        }
        s.b(&mut self.has_no_flags)?;
        s.b(&mut self.z_is_zero)?;
        let c = &mut self.corners;
        s.rd(&mut c[0].x)?;
        s.rd(&mut c[0].y)?;
        if self.z_is_zero {
            c[0].z = 0.0;
        } else {
            s.rd(&mut c[0].z)?;
        }
        for i in 1..4 {
            let default = c[i - 1];
            s.dd3(&mut c[i], default)?;
        }
        if self.has_no_flags {
            self.invisible_edges = 0;
            Ok(())
        } else {
            s.bs(&mut self.invisible_edges)
        }
    }
}

/// §20.4.35 SOLID (31) and §20.4.36 TRACE (32).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Solid {
    pub thickness: f64,
    pub elevation: f64,
    pub corners: [crate::bits::Point2; 4],
    pub extrusion: Point3,
}

impl Body for Solid {
    fn io<S: BitIo>(&mut self, s: &mut S) -> Result<()> {
        s.bt(&mut self.thickness)?;
        s.bd(&mut self.elevation)?;
        for c in &mut self.corners {
            s.rd2(c)?;
        }
        s.be(&mut self.extrusion)
    }
}

/// §20.4.37 SHAPE (33).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Shape {
    pub insertion: Point3,
    pub scale: f64,
    pub rotation: f64,
    pub width_factor: f64,
    pub oblique: f64,
    pub thickness: f64,
    pub shape_number: i16,
    pub extrusion: Point3,
    pub shapefile: crate::bits::HandleRef,
}

impl Body for Shape {
    fn io<S: BitIo>(&mut self, s: &mut S) -> Result<()> {
        s.bd3(&mut self.insertion)?;
        s.bd(&mut self.scale)?;
        s.bd(&mut self.rotation)?;
        s.bd(&mut self.width_factor)?;
        s.bd(&mut self.oblique)?;
        s.bd(&mut self.thickness)?;
        s.bs(&mut self.shape_number)?;
        s.bd3(&mut self.extrusion)?;
        s.handle(&mut self.shapefile)
    }
}
