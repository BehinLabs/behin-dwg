//! Entity bodies (§20.4). Each `io` follows its spec table line by line.
//!
//! Common entity data and handles are handled by [`super::EntityCommon`]; these
//! contain only the type-specific fields.

use super::Body;
use crate::bits::{BitIo, Point3};
use crate::error::Result;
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
