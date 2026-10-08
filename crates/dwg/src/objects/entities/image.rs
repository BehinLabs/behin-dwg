use crate::bits::{BitIo, BitWriter, HandleRef, Point2, Point3};
use crate::error::Result;
use crate::objects::Body;
use crate::objects::fields;
use crate::version::Version;

/// §20.4.80 IMAGE (also WIPEOUT, which shares the layout).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Image {
    pub class_version: i32,
    pub insertion: Point3,
    pub u_vector: Point3,
    pub v_vector: Point3,
    pub size: Point2,
    pub display_props: i16,
    pub clipping: bool,
    pub brightness: u8,
    pub contrast: u8,
    pub fade: u8,
    /// R2010+.
    pub clip_mode_inside: bool,
    /// 1 rectangle (two corners), 2 polygon.
    pub clip_boundary_type: i16,
    pub clip_boundary: Vec<Point2>,
    pub imagedef: HandleRef,
    pub imagedef_reactor: HandleRef,
}

impl Body for Image {
    fn io<S: BitIo>(&mut self, s: &mut S) -> Result<()> {
        s.bl(&mut self.class_version)?;
        s.bd3(&mut self.insertion)?;
        s.bd3(&mut self.u_vector)?;
        s.bd3(&mut self.v_vector)?;
        s.rd2(&mut self.size)?;
        s.bs(&mut self.display_props)?;
        s.b(&mut self.clipping)?;
        s.rc(&mut self.brightness)?;
        s.rc(&mut self.contrast)?;
        s.rc(&mut self.fade)?;
        if s.version() >= Version::R2010 {
            s.b(&mut self.clip_mode_inside)?;
        }
        s.bs(&mut self.clip_boundary_type)?;
        let n = if self.clip_boundary_type == 1 {
            2
        } else {
            fields::count_bl(s, self.clip_boundary.len())?
        };
        fields::vec(s, n, &mut self.clip_boundary, |s, p| s.rd2(p))?;
        s.handle(&mut self.imagedef)?;
        s.handle(&mut self.imagedef_reactor)
    }
}

/// §20.4.88 OLE2FRAME.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Ole2Frame {
    pub flags: i16,
    pub mode: i16,
    pub data: Vec<u8>,
    pub unknown: u8,
}

impl Body for Ole2Frame {
    fn io<S: BitIo>(&mut self, s: &mut S) -> Result<()> {
        s.bs(&mut self.flags)?;
        s.bs(&mut self.mode)?;
        let n = fields::count_bl(s, self.data.len())?;
        s.bytes(&mut self.data, n)?;
        s.rc(&mut self.unknown)
    }
}

/// §20.4.90 PROXY (entity or object).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Proxy {
    pub class_id: i32,
    /// Before R2018: version | (maintenance version << 16).
    pub drawing_format: i32,
    /// R2018+.
    pub version: i32,
    pub maint_version: i32,
    /// 0 DWG, 1 DXF.
    pub original_dxf: bool,
    /// The proxy's own data, up to the handles.
    pub data: BitWriter,
    pub objects: Vec<HandleRef>,
}

impl Body for Proxy {
    fn io<S: BitIo>(&mut self, s: &mut S) -> Result<()> {
        s.bl(&mut self.class_id)?;
        if s.version() >= Version::R2018 {
            s.bl(&mut self.version)?;
            s.bl(&mut self.maint_version)?;
        } else {
            s.bl(&mut self.drawing_format)?;
        }
        s.b(&mut self.original_dxf)?;
        s.opaque_data(&mut self.data)?;
        fields::handles_to_end(s, &mut self.objects)
    }
}
