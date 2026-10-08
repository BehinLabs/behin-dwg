use crate::bits::{BitIo, HandleRef, Point3};
use crate::error::Result;
use crate::objects::Body;
use crate::objects::common::io_opt_handle;
use crate::objects::fields;
use crate::version::Version;

/// The vertex list of a polyline: R13–R2000 store first/last handles, R2004+
/// store each owned vertex. Both end with the SEQEND.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Owned {
    pub first: Option<HandleRef>,
    pub last: Option<HandleRef>,
    pub items: Vec<HandleRef>,
    pub seqend: HandleRef,
    count: usize,
}

impl Owned {
    /// The R2004+ owned-object count (data stream).
    pub fn io_count<S: BitIo>(&mut self, s: &mut S) -> Result<()> {
        if s.version() >= Version::R2004 {
            self.count = fields::count_bl(s, self.items.len())?;
        }
        Ok(())
    }

    /// The vertex and SEQEND handles (handle stream).
    pub fn io_handles<S: BitIo>(&mut self, s: &mut S) -> Result<()> {
        if s.version() <= Version::R2000 {
            io_opt_handle(s, true, &mut self.first)?;
            io_opt_handle(s, true, &mut self.last)?;
        } else {
            fields::handles(s, self.count, &mut self.items)?;
        }
        s.handle(&mut self.seqend)
    }
}

/// §20.4.11 VERTEX (2D) (10).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Vertex2d {
    pub flags: u8,
    pub point: Point3,
    pub start_width: f64,
    pub end_width: f64,
    /// The widths were stored as one negative value (start = end).
    pub widths_combined: bool,
    pub bulge: f64,
    /// R2010+.
    pub vertex_id: i32,
    pub tangent_dir: f64,
}

impl Body for Vertex2d {
    fn io<S: BitIo>(&mut self, s: &mut S) -> Result<()> {
        s.rc(&mut self.flags)?;
        s.bd3(&mut self.point)?;
        let combine = !s.is_reading()
            && self.widths_combined
            && self.start_width.to_bits() == self.end_width.to_bits()
            && self.start_width > 0.0;
        let mut start = if combine {
            -self.start_width
        } else {
            self.start_width
        };
        s.bd(&mut start)?;
        if s.is_reading() {
            self.widths_combined = start < 0.0;
        }
        if start < 0.0 {
            self.start_width = -start;
            self.end_width = -start;
        } else {
            self.start_width = start;
            s.bd(&mut self.end_width)?;
        }
        s.bd(&mut self.bulge)?;
        if s.version() >= Version::R2010 {
            s.bl(&mut self.vertex_id)?;
        }
        s.bd(&mut self.tangent_dir)
    }
}

/// §20.4.12–14 VERTEX (3D), VERTEX (MESH) and VERTEX (PFACE) (11, 12, 13).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Vertex3d {
    pub flags: u8,
    pub point: Point3,
}

impl Body for Vertex3d {
    fn io<S: BitIo>(&mut self, s: &mut S) -> Result<()> {
        s.rc(&mut self.flags)?;
        s.bd3(&mut self.point)
    }
}

/// §20.4.15 VERTEX (PFACE FACE) (14).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct VertexPfaceFace {
    /// 1-based vertex indices (negative: invisible edge).
    pub indices: [i16; 4],
}

impl Body for VertexPfaceFace {
    fn io<S: BitIo>(&mut self, s: &mut S) -> Result<()> {
        for i in &mut self.indices {
            s.bs(i)?;
        }
        Ok(())
    }
}

/// §20.4.16 2D POLYLINE (15).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Polyline2d {
    pub flags: i16,
    pub curve_type: i16,
    pub start_width: f64,
    pub end_width: f64,
    pub thickness: f64,
    pub elevation: f64,
    pub extrusion: Point3,
    pub vertices: Owned,
}

impl Body for Polyline2d {
    fn io<S: BitIo>(&mut self, s: &mut S) -> Result<()> {
        s.bs(&mut self.flags)?;
        s.bs(&mut self.curve_type)?;
        s.bd(&mut self.start_width)?;
        s.bd(&mut self.end_width)?;
        s.bt(&mut self.thickness)?;
        s.bd(&mut self.elevation)?;
        s.be(&mut self.extrusion)?;
        self.vertices.io_count(s)?;
        self.vertices.io_handles(s)
    }
}

/// §20.4.17 3D POLYLINE (16).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Polyline3d {
    /// Bit 0: splined (75 = 5); bit 1: splined (75 = 6).
    pub spline_flags: u8,
    /// Bit 0: closed.
    pub closed_flags: u8,
    pub vertices: Owned,
}

impl Body for Polyline3d {
    fn io<S: BitIo>(&mut self, s: &mut S) -> Result<()> {
        s.rc(&mut self.spline_flags)?;
        s.rc(&mut self.closed_flags)?;
        self.vertices.io_count(s)?;
        self.vertices.io_handles(s)
    }
}

/// §20.4.33 POLYLINE (PFACE) (29).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PolylinePface {
    pub num_vertices: i16,
    pub num_faces: i16,
    pub vertices: Owned,
}

impl Body for PolylinePface {
    fn io<S: BitIo>(&mut self, s: &mut S) -> Result<()> {
        s.bs(&mut self.num_vertices)?;
        s.bs(&mut self.num_faces)?;
        self.vertices.io_count(s)?;
        self.vertices.io_handles(s)
    }
}

/// §20.4.34 POLYLINE (MESH) (30).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PolylineMesh {
    pub flags: i16,
    pub curve_type: i16,
    pub m_count: i16,
    pub n_count: i16,
    pub m_density: i16,
    pub n_density: i16,
    pub vertices: Owned,
}

impl Body for PolylineMesh {
    fn io<S: BitIo>(&mut self, s: &mut S) -> Result<()> {
        s.bs(&mut self.flags)?;
        s.bs(&mut self.curve_type)?;
        s.bs(&mut self.m_count)?;
        s.bs(&mut self.n_count)?;
        s.bs(&mut self.m_density)?;
        s.bs(&mut self.n_density)?;
        self.vertices.io_count(s)?;
        self.vertices.io_handles(s)
    }
}
