//! Simple geometric entities.

use crate::bits::{BitIo, Point3};
use crate::error::Result;
use crate::objects::Body;
use crate::version::Version;

/// §20.4.21 LINE (19).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Line {
    /// Start point (WCS, DXF group 10).
    pub start: Point3,
    /// End point (WCS, DXF group 11).
    pub end: Point3,
    /// Extrusion thickness along the extrusion direction (DXF group 39); 0 for none.
    pub thickness: f64,
    /// Extrusion direction (the entity's normal, DXF group 210); `Z_AXIS` unless stored otherwise.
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
    /// Centre point in the entity's OCS (DXF group 10).
    pub center: Point3,
    /// Radius in drawing units (DXF group 40).
    pub radius: f64,
    /// Extrusion thickness along the extrusion direction (DXF group 39); 0 for none.
    pub thickness: f64,
    /// Extrusion direction (the OCS normal, DXF group 210).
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
    /// Centre point in the entity's OCS (DXF group 10).
    pub center: Point3,
    /// Radius in drawing units (DXF group 40).
    pub radius: f64,
    /// Extrusion thickness along the extrusion direction (DXF group 39); 0 for none.
    pub thickness: f64,
    /// Extrusion direction (the OCS normal, DXF group 210).
    pub extrusion: Point3,
    /// Start angle in radians, counter-clockwise from the OCS X axis (DXF 50 holds degrees).
    pub start_angle: f64,
    /// End angle in radians; the arc runs counter-clockwise from the start angle to it.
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
    /// Point location (WCS, DXF group 10).
    pub position: Point3,
    /// Extrusion thickness along the extrusion direction (DXF group 39); 0 for none.
    pub thickness: f64,
    /// Extrusion direction (the OCS normal, DXF group 210).
    pub extrusion: Point3,
    /// Angle in radians of the UCS X axis when the point was created (DXF group 50); orients the
    /// point marker.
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
    /// The four corner points in order (DXF groups 10 to 13); a triangle repeats the third corner.
    pub corners: [Point3; 4],
    /// Bit mask of hidden edges (DXF group 70): 1, 2, 4 and 8 hide the first to fourth edge.
    pub invisible_edges: i16,
    /// R2000+: how the face was stored (kept for round trips).
    pub has_no_flags: bool,
    /// R2000+: the first corner's Z was omitted because it is 0.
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
    /// Extrusion thickness along the extrusion direction (DXF group 39); 0 for none.
    pub thickness: f64,
    /// OCS Z value shared by all four corners (DXF group 30).
    pub elevation: f64,
    /// The four corners in the OCS (DXF groups 10 to 13), in DXF "bow-tie" order: the third and
    /// fourth are swapped relative to the outline.
    pub corners: [crate::bits::Point2; 4],
    /// Extrusion direction (the OCS normal, DXF group 210).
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
    /// Insertion point (WCS, DXF group 10).
    pub insertion: Point3,
    /// Shape size, a scale factor on the shape definition (DXF group 40).
    pub scale: f64,
    /// Rotation in radians (DXF group 50 holds degrees).
    pub rotation: f64,
    /// Relative X scale factor (DXF group 41).
    pub width_factor: f64,
    /// Oblique angle in radians (DXF group 51 holds degrees).
    pub oblique: f64,
    /// Extrusion thickness along the extrusion direction (DXF group 39); 0 for none.
    pub thickness: f64,
    /// Index of the shape within the shape file (DXF group 2 holds its name).
    pub shape_number: i16,
    /// Extrusion direction (the OCS normal, DXF group 210).
    pub extrusion: Point3,
    /// Handle of the text style (STYLE table entry) that names the shape file.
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
