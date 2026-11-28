use crate::bits::{BitIo, Point2, Point3};
use crate::error::Result;
use crate::objects::Body;
use crate::objects::fields;
use crate::version::Version;

/// §20.4.85 LWPLINE.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct LwPolyline {
    /// 1 extrusion, 2 thickness, 4 constant width, 8 elevation, 16 bulges,
    /// 32 widths, 512 closed, 1024 vertex ids (R2010+).
    pub flags: i16,
    /// Constant width of every segment (DXF group 43); stored only when flag 4 is set.
    pub const_width: f64,
    /// OCS Z of the polyline (DXF group 38); stored only when flag 8 is set.
    pub elevation: f64,
    /// Extrusion thickness (DXF group 39); stored only when flag 2 is set.
    pub thickness: f64,
    /// Extrusion direction (the OCS normal, DXF group 210); the Z axis when not stored.
    pub extrusion: Point3,
    /// Vertices in the OCS (DXF group 10).
    pub points: Vec<Point2>,
    /// Per-vertex bulge, the tangent of a quarter of the arc's included angle (DXF group 42);
    /// stored only when flag 16 is set.
    pub bulges: Vec<f64>,
    /// R2010+.
    pub vertex_ids: Vec<i32>,
    /// Per-vertex (start width, end width) pairs (DXF groups 40 and 41); stored only when flag 32
    /// is set.
    pub widths: Vec<Point2>,
}

impl Body for LwPolyline {
    fn io<S: BitIo>(&mut self, s: &mut S) -> Result<()> {
        let v = s.version();
        s.bs(&mut self.flags)?;
        let f = self.flags;
        if f & 4 != 0 {
            s.bd(&mut self.const_width)?;
        }
        if f & 8 != 0 {
            s.bd(&mut self.elevation)?;
        }
        if f & 2 != 0 {
            s.bd(&mut self.thickness)?;
        }
        if f & 1 != 0 {
            s.bd3(&mut self.extrusion)?;
        } else if s.is_reading() {
            // Not stored: the Z axis.
            self.extrusion = Point3 {
                x: 0.0,
                y: 0.0,
                z: 1.0,
            };
        }
        let np = fields::count_bl(s, self.points.len())?;
        let nb = if f & 16 != 0 {
            fields::count_bl(s, self.bulges.len())?
        } else {
            0
        };
        let nid = if v >= Version::R2010 && f & 1024 != 0 {
            fields::count_bl(s, self.vertex_ids.len())?
        } else {
            0
        };
        let nw = if f & 32 != 0 {
            fields::count_bl(s, self.widths.len())?
        } else {
            0
        };
        if v <= Version::R14 {
            fields::vec(s, np, &mut self.points, |s, p| s.rd2(p))?;
        } else {
            let mut prev: Option<Point2> = None;
            fields::vec(s, np, &mut self.points, |s, p| {
                match prev {
                    None => s.rd2(p)?,
                    Some(d) => s.dd2(p, d)?,
                }
                prev = Some(*p);
                Ok(())
            })?;
        }
        fields::vec(s, nb, &mut self.bulges, |s, b| s.bd(b))?;
        fields::vec(s, nid, &mut self.vertex_ids, |s, id| s.bl(id))?;
        fields::vec(s, nw, &mut self.widths, |s, w| s.bd2(w))
    }
}
