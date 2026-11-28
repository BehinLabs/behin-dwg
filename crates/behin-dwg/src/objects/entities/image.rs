use crate::bits::{BitIo, BitWriter, HandleRef, Point2, Point3};
use crate::error::Result;
use crate::objects::Body;
use crate::objects::fields;
use crate::version::Version;

/// §20.4.80 IMAGE (also WIPEOUT, which shares the layout).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Image {
    /// Class version of the image entity (DXF group 90).
    pub class_version: i32,
    /// Insertion point of the image's lower-left corner (WCS, DXF group 10).
    pub insertion: Point3,
    /// Vector along one pixel width in drawing units (DXF group 11).
    pub u_vector: Point3,
    /// Vector along one pixel height in drawing units (DXF group 12).
    pub v_vector: Point3,
    /// Image size in pixels (DXF group 13).
    pub size: Point2,
    /// Display flags (DXF group 70): 1 show image, 2 show when not aligned with the screen, 4 use
    /// clipping boundary, 8 transparency on.
    pub display_props: i16,
    /// Clipping is enabled (DXF group 280).
    pub clipping: bool,
    /// Brightness, 0 to 100 (DXF group 281).
    pub brightness: u8,
    /// Contrast, 0 to 100 (DXF group 282).
    pub contrast: u8,
    /// Fade, 0 to 100 (DXF group 283).
    pub fade: u8,
    /// R2010+.
    pub clip_mode_inside: bool,
    /// 1 rectangle (two corners), 2 polygon.
    pub clip_boundary_type: i16,
    /// Clip boundary vertices in image pixel space (DXF group 14); two corners for a rectangle.
    pub clip_boundary: Vec<Point2>,
    /// Handle of the IMAGEDEF object that names the picture file (DXF group 340).
    pub imagedef: HandleRef,
    /// Handle of the IMAGEDEF_REACTOR object (DXF group 360).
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
    /// OLE frame flags word as stored.
    pub flags: i16,
    /// OLE frame mode word as stored.
    pub mode: i16,
    /// The raw OLE data: a 128-byte wrapper followed by an OLE compound file.
    pub data: Vec<u8>,
    /// A trailing byte of unknown meaning, kept for round trips.
    pub unknown: u8,
}

/// The file format of an embedded picture, from its first bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImageFormat {
    /// Windows bitmap.
    Bmp,
    /// PNG.
    Png,
    /// JPEG.
    Jpeg,
    /// GIF (87a or 89a).
    Gif,
    /// Enhanced metafile: vector, not pixels.
    Emf,
    /// Windows metafile (placeable or standard): vector, not pixels.
    Wmf,
}

impl ImageFormat {
    /// The format named by the magic bytes at the start of `data`, or None
    /// when no known signature matches.
    pub fn detect(data: &[u8]) -> Option<Self> {
        let starts = |sig: &[u8]| data.starts_with(sig);
        if starts(b"BM") {
            Some(ImageFormat::Bmp)
        } else if starts(b"\x89PNG\r\n\x1a\n") {
            Some(ImageFormat::Png)
        } else if starts(&[0xFF, 0xD8, 0xFF]) {
            Some(ImageFormat::Jpeg)
        } else if starts(b"GIF87a") || starts(b"GIF89a") {
            Some(ImageFormat::Gif)
        } else if starts(&[0x01, 0x00, 0x00, 0x00]) && data.get(40..44) == Some(b" EMF") {
            Some(ImageFormat::Emf)
        } else if starts(&[0xD7, 0xCD, 0xC6, 0x9A]) || starts(&[0x01, 0x00, 0x09, 0x00]) {
            Some(ImageFormat::Wmf)
        } else {
            None
        }
    }
}

/// The picture an OLE2FRAME embeds, and where it is drawn.
#[derive(Debug, Clone, PartialEq)]
pub struct OlePicture {
    /// The frame's corners in drawing units, in the order the data stores
    /// them: upper-left, upper-right, lower-right, lower-left. The picture's
    /// first row is at the upper edge.
    pub corners: [Point2; 4],
    /// The picture's file format, detected from its first bytes.
    pub format: ImageFormat,
    /// The picture's file, as stored (the `CONTENTS` stream).
    pub bytes: Vec<u8>,
}

/// The data's first 128 bytes are a wrapper that holds the frame's corners;
/// the OLE compound file follows it.
const OLE_WRAPPER: usize = 128;
/// Where the four corners' x and y doubles start in the wrapper.
const OLE_CORNERS: [usize; 4] = [2, 26, 50, 74];

impl Ole2Frame {
    /// The picture in the data. None when the data holds no compound file
    /// with a `CONTENTS` stream (an embedded object that is not a picture),
    /// or when the stream's bytes match no format `ImageFormat` knows.
    pub fn picture(&self) -> Result<Option<OlePicture>> {
        if self.data.len() < OLE_WRAPPER {
            return Ok(None);
        }
        let Some(bytes) = crate::ole::stream(&self.data[OLE_WRAPPER..], "CONTENTS")? else {
            return Ok(None);
        };
        let Some(format) = ImageFormat::detect(&bytes) else {
            return Ok(None);
        };
        let corner = |at: usize| Point2 {
            x: f64_at(&self.data, at),
            y: f64_at(&self.data, at + 8),
        };
        let corners = OLE_CORNERS.map(corner);
        if corners.iter().any(|p| !p.x.is_finite() || !p.y.is_finite()) {
            return Ok(None);
        }
        Ok(Some(OlePicture {
            corners,
            format,
            bytes,
        }))
    }
}

fn f64_at(b: &[u8], at: usize) -> f64 {
    let mut raw = [0u8; 8];
    raw.copy_from_slice(&b[at..at + 8]);
    f64::from_le_bytes(raw)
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
    /// Class number of the proxy's class as stored.
    pub class_id: i32,
    /// Before R2018: version | (maintenance version << 16).
    pub drawing_format: i32,
    /// R2018+.
    pub version: i32,
    /// Maintenance version of the drawing format (R2018+).
    pub maint_version: i32,
    /// 0 DWG, 1 DXF.
    pub original_dxf: bool,
    /// The proxy's own data, up to the handles.
    pub data: BitWriter,
    /// Handles of the objects the proxy references.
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
