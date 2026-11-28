//! §29 Proxy entity graphics: the graphics blob some entities carry (proxies,
//! and entities whose class AutoCAD may not know, such as WIPEOUT or TABLE).
//!
//! The blob is `RL total size, RL chunk count`, then chunks of `RL size` (which
//! includes this 8-byte chunk header), `RL type` and type-specific data, little
//! endian and padded to 4 bytes. A chunk decodes into a [`Primitive`] only when
//! encoding it gives back the same bytes; anything else stays
//! [`Primitive::Raw`], so [`encode`] always reproduces the input.

use crate::bits::Point3;
use crate::error::{Error, Result};
use crate::text::Codepage;

/// Per-edge/face/vertex attributes (MESH, SHELL). Only the arrays whose flag
/// bit is set are stored.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Traits {
    /// Attribute flag bits as stored; the low 16 bits say which of the arrays below are present.
    pub flags: u32,
    /// Color per element.
    pub colors: Vec<u32>,
    /// Layer per element.
    pub layers: Vec<u32>,
    /// Linetype per element.
    pub linetypes: Vec<u32>,
    /// Selection marker per element.
    pub markers: Vec<u32>,
    /// Normal per element.
    pub normals: Vec<Point3>,
    /// Visibility per element.
    pub visibilities: Vec<u32>,
    /// Orientation word, when present.
    pub orientation: Option<u32>,
}

/// A simple text chunk (type 10, or 36 for Unicode).
#[derive(Debug, Clone, PartialEq)]
pub struct Text {
    /// Text position.
    pub start: Point3,
    /// Normal of the text plane.
    pub normal: Point3,
    /// Direction of the text baseline.
    pub direction: Point3,
    /// Text height.
    pub height: f64,
    /// Width factor.
    pub width_factor: f64,
    /// Oblique angle.
    pub oblique: f64,
    /// The text.
    pub text: String,
    /// The string's padding bytes, which AutoCAD does not always zero.
    pub padding: Vec<Vec<u8>>,
}

/// A text chunk with style details (type 11, or 38 for Unicode).
#[derive(Debug, Clone, PartialEq)]
pub struct Text2 {
    /// Text position.
    pub start: Point3,
    /// Normal of the text plane.
    pub normal: Point3,
    /// Direction of the text baseline.
    pub direction: Point3,
    /// The text.
    pub text: String,
    /// The length field as stored.
    pub length: i32,
    /// The raw field as stored.
    pub raw: i32,
    /// Text height.
    pub height: f64,
    /// Width factor.
    pub width_factor: f64,
    /// Oblique angle.
    pub oblique: f64,
    /// Tracking (character spacing) factor.
    pub tracking: f64,
    /// Backwards, upside down, vertical, underlined, overlined.
    pub flags: [u32; 5],
    /// Unicode form only: bold, italic, charset, pitch and family, type face.
    pub true_type: Option<([u32; 4], String)>,
    /// Font file name.
    pub font: String,
    /// Big font file name.
    pub big_font: String,
    /// Each string's padding bytes, in order, which AutoCAD does not always zero.
    pub padding: Vec<Vec<u8>>,
}

/// A clip boundary pushed by a type 27 chunk.
#[derive(Debug, Clone, PartialEq)]
pub struct Clip {
    /// Extrusion (normal) of the boundary.
    pub extrusion: Point3,
    /// Origin of the boundary.
    pub origin: Point3,
    /// 2D points of the boundary.
    pub points: Vec<[f64; 2]>,
    /// Transformation matrix, 16 values as stored.
    pub transform: [f64; 16],
    /// Inverse block transformation matrix, 16 values as stored.
    pub inverse_block_transform: [f64; 16],
    /// Non-zero when the front clip plane is on.
    pub front_on: u32,
    /// Non-zero when the back clip plane is on.
    pub back_on: u32,
    /// Front clip distance.
    pub front: f64,
    /// Back clip distance.
    pub back: f64,
    /// Non-zero when the boundary is drawn.
    pub draw_boundary: u32,
}

/// One decoded graphics chunk. Variants name the chunk type they come from.
#[derive(Debug, Clone, PartialEq)]
pub enum Primitive {
    /// Chunk type 1: extents, the two corner points.
    Extents(Point3, Point3),
    /// Chunk type 2: a circle.
    Circle {
        /// Center.
        center: Point3,
        /// Radius.
        radius: f64,
        /// Normal of the circle's plane.
        normal: Point3,
    },
    /// Chunk type 3: a circle through three points.
    Circle3Pt([Point3; 3]),
    /// Chunk type 4: an arc.
    Arc {
        /// Center.
        center: Point3,
        /// Radius.
        radius: f64,
        /// Normal of the arc's plane.
        normal: Point3,
        /// Start point or direction, as stored.
        start: Point3,
        /// Sweep angle.
        sweep: f64,
        /// Arc type code as stored.
        arc_type: u32,
    },
    /// Chunk type 5: an arc through three points.
    Arc3Pt {
        /// The three points.
        points: [Point3; 3],
        /// Arc type code as stored.
        arc_type: u32,
    },
    /// Chunk type 6: an open polyline.
    Polyline(Vec<Point3>),
    /// Chunk type 7: a filled polygon.
    Polygon(Vec<Point3>),
    /// Chunk type 8: a mesh of `rows` by `cols` vertices.
    Mesh {
        /// Number of vertex rows.
        rows: u32,
        /// Number of vertex columns.
        cols: u32,
        /// The `rows * cols` vertices, row by row.
        vertices: Vec<Point3>,
        /// Attributes of the edges.
        edges: Traits,
        /// Attributes of the faces.
        faces: Traits,
        /// Attributes of the vertices.
        vertex: Traits,
    },
    /// Chunk type 9: a shell of faces over shared vertices.
    Shell {
        /// The vertices.
        vertices: Vec<Point3>,
        /// Face list: for each face its vertex count, then that many vertex indices.
        faces: Vec<i32>,
        /// Attributes of the edges.
        edges: Traits,
        /// Attributes of the faces.
        face: Traits,
        /// Attributes of the vertices.
        vertex: Traits,
    },
    /// 10, or 36 (unicode).
    Text {
        /// True for the Unicode form (type 36).
        unicode: bool,
        /// The text.
        text: Text,
    },
    /// 11, or 38 (unicode).
    Text2 {
        /// True for the Unicode form (type 38).
        unicode: bool,
        /// The text.
        text: Box<Text2>,
    },
    /// Chunk type 12: an infinite line, as two points on it.
    Xline(Point3, Point3),
    /// Chunk type 13: a ray, as its start and a point on it.
    Ray(Point3, Point3),
    /// Chunk type 14: color index for the primitives that follow.
    Color(u32),
    /// Chunk type 16: layer for the primitives that follow, as stored.
    Layer(u32),
    /// Chunk type 18: linetype for the primitives that follow, as stored.
    Linetype(u32),
    /// Chunk type 19: selection marker for the primitives that follow.
    Marker(u32),
    /// Chunk type 20: fill on or off for the primitives that follow.
    FillOn(u32),
    /// Chunk type 22: true color, four bytes as stored.
    TrueColor([u8; 4]),
    /// Chunk type 23: lineweight for the primitives that follow.
    LineWeight(u32),
    /// Chunk type 24: linetype scale for the primitives that follow.
    LtScale(f64),
    /// Chunk type 25: thickness for the primitives that follow.
    Thickness(f64),
    /// Chunk type 26: plot style for the primitives that follow.
    PlotStyle {
        /// Plot style kind as stored.
        kind: u32,
        /// Plot style index as stored.
        index: u32,
    },
    /// Chunk type 27: starts a clip boundary.
    PushClip(Box<Clip>),
    /// Chunk type 28: ends the innermost clip boundary.
    PopClip,
    /// Chunk type 29: starts a model transformation (16 values as stored).
    PushModelTransform([f64; 16]),
    /// Chunk type 31: ends the innermost model transformation.
    PopModelTransform,
    /// Chunk type 32: a polyline with its normal.
    PolylineNormal(Vec<Point3>, Point3),
    /// The LWPOLYLINE body bits and the three trailing bytes.
    LwPolyline(Vec<u8>, [u8; 3]),
    /// A chunk of any other type, or one that did not re-encode identically, kept as its raw data.
    Raw(Vec<u8>),
}

/// One chunk of the graphics blob: its type code and what it decoded to.
#[derive(Debug, Clone, PartialEq)]
pub struct Chunk {
    /// The chunk type code as stored.
    pub kind: u32,
    /// The decoded chunk data.
    pub primitive: Primitive,
}

/// The graphics blob of an entity: a list of chunks plus any trailing bytes.
#[derive(Debug, Clone, PartialEq)]
pub struct ProxyGraphics {
    /// The chunks in file order.
    pub chunks: Vec<Chunk>,
    /// Bytes after the last chunk.
    pub tail: Vec<u8>,
}

struct Rd<'a> {
    b: &'a [u8],
    at: usize,
    cp: Codepage,
    /// Padding of the strings read so far.
    pads: Vec<Vec<u8>>,
}

impl Rd<'_> {
    fn take(&mut self, n: usize) -> Result<&[u8]> {
        let end = self.at.checked_add(n).filter(|&e| e <= self.b.len());
        let end = end.ok_or_else(|| Error::invalid("proxy graphics", "chunk truncated"))?;
        let s = &self.b[self.at..end];
        self.at = end;
        Ok(s)
    }
    fn rl(&mut self) -> Result<u32> {
        Ok(u32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }
    fn rd(&mut self) -> Result<f64> {
        Ok(f64::from_le_bytes(self.take(8)?.try_into().unwrap()))
    }
    fn pt(&mut self) -> Result<Point3> {
        Ok(Point3 {
            x: self.rd()?,
            y: self.rd()?,
            z: self.rd()?,
        })
    }
    fn count(&mut self, elem: usize) -> Result<usize> {
        let n = self.rl()? as usize;
        if n.saturating_mul(elem) > self.b.len() - self.at {
            return Err(Error::invalid("proxy graphics", "count exceeds chunk"));
        }
        Ok(n)
    }
    fn pts(&mut self, n: usize) -> Result<Vec<Point3>> {
        (0..n).map(|_| self.pt()).collect()
    }
    fn rls(&mut self, n: usize) -> Result<Vec<u32>> {
        if n.saturating_mul(4) > self.b.len() - self.at {
            return Err(Error::invalid("proxy graphics", "array exceeds chunk"));
        }
        (0..n).map(|_| self.rl()).collect()
    }
    fn matrix(&mut self) -> Result<[f64; 16]> {
        let mut m = [0.0; 16];
        for x in &mut m {
            *x = self.rd()?;
        }
        Ok(m)
    }
    /// PS: NUL-terminated, padded to 4 bytes.
    fn ps(&mut self) -> Result<String> {
        let rest = &self.b[self.at..];
        let n = rest
            .iter()
            .position(|&c| c == 0)
            .ok_or_else(|| Error::invalid("proxy graphics", "unterminated string"))?;
        let s = self.cp.decode(&rest[..n]);
        let pad = self.take((n + 1).div_ceil(4) * 4)?[n + 1..].to_vec();
        self.pads.push(pad);
        Ok(s)
    }
    /// PUS: UTF-16LE, NUL-terminated, padded to 4 bytes.
    fn pus(&mut self) -> Result<String> {
        let rest = &self.b[self.at..];
        let units: Vec<u16> = rest
            .chunks_exact(2)
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .collect();
        let n = units
            .iter()
            .position(|&u| u == 0)
            .ok_or_else(|| Error::invalid("proxy graphics", "unterminated string"))?;
        let s = String::from_utf16_lossy(&units[..n]);
        let pad = self.take(((n + 1) * 2).div_ceil(4) * 4)?[(n + 1) * 2..].to_vec();
        self.pads.push(pad);
        Ok(s)
    }
    fn traits(&mut self, edge: usize, allowed: u32) -> Result<Traits> {
        let flags = self.rl()?;
        let mut t = Traits {
            flags,
            ..Default::default()
        };
        if flags & 0xFFFF == 0 {
            return Ok(t);
        }
        let has = |bit: u32| flags & bit & allowed != 0;
        if has(0x01) {
            t.colors = self.rls(edge)?;
        }
        if has(0x02) {
            t.layers = self.rls(edge)?;
        }
        if has(0x04) {
            t.linetypes = self.rls(edge)?;
        }
        if has(0x20) {
            t.markers = self.rls(edge)?;
        }
        if has(0x80) {
            if edge.saturating_mul(24) > self.b.len() - self.at {
                return Err(Error::invalid("proxy graphics", "array exceeds chunk"));
            }
            t.normals = self.pts(edge)?;
        }
        if has(0x40) {
            t.visibilities = self.rls(edge)?;
        }
        if has(0x400) {
            t.orientation = Some(self.rl()?);
        }
        Ok(t)
    }
}

// Which trait arrays each kind of element can have.
const EDGE: u32 = 0x01 | 0x02 | 0x04 | 0x20 | 0x40;
const FACE: u32 = 0x01 | 0x02 | 0x20 | 0x80 | 0x40;
const VERTEX: u32 = 0x80 | 0x400;

struct Wr<'a> {
    b: Vec<u8>,
    /// Padding to reuse for the strings written, in order.
    pads: &'a [Vec<u8>],
}

impl Wr<'_> {
    fn rl(&mut self, v: u32) {
        self.b.extend_from_slice(&v.to_le_bytes());
    }
    fn rd(&mut self, v: f64) {
        self.b.extend_from_slice(&v.to_le_bytes());
    }
    fn pt(&mut self, p: &Point3) {
        self.rd(p.x);
        self.rd(p.y);
        self.rd(p.z);
    }
    fn pts(&mut self, ps: &[Point3]) {
        ps.iter().for_each(|p| self.pt(p));
    }
    fn rls(&mut self, vs: &[u32]) {
        vs.iter().for_each(|&v| self.rl(v));
    }
    fn matrix(&mut self, m: &[f64; 16]) {
        m.iter().for_each(|&x| self.rd(x));
    }
    fn pad(&mut self, start: usize) {
        let need = (4 - (self.b.len() - start) % 4) % 4;
        if let Some((p, rest)) = self.pads.split_first() {
            self.pads = rest;
            if p.len() == need {
                self.b.extend_from_slice(p);
                return;
            }
        }
        self.b.resize(self.b.len() + need, 0);
    }
    fn ps(&mut self, s: &str, cp: Codepage) {
        let start = self.b.len();
        self.b.extend(cp.encode(s));
        self.b.push(0);
        self.pad(start);
    }
    fn pus(&mut self, s: &str) {
        let start = self.b.len();
        for u in s.encode_utf16().chain([0]) {
            self.b.extend_from_slice(&u.to_le_bytes());
        }
        self.pad(start);
    }
    fn traits(&mut self, t: &Traits) {
        self.rl(t.flags);
        self.rls(&t.colors);
        self.rls(&t.layers);
        self.rls(&t.linetypes);
        self.rls(&t.markers);
        self.pts(&t.normals);
        self.rls(&t.visibilities);
        if let Some(o) = t.orientation {
            self.rl(o);
        }
    }
}

fn decode_text2(r: &mut Rd, unicode: bool) -> Result<Text2> {
    let (start, normal, direction) = (r.pt()?, r.pt()?, r.pt()?);
    let text = if unicode { r.pus()? } else { r.ps()? };
    let (length, raw) = (r.rl()? as i32, r.rl()? as i32);
    let (height, width_factor, oblique, tracking) = (r.rd()?, r.rd()?, r.rd()?, r.rd()?);
    let mut flags = [0; 5];
    for f in &mut flags {
        *f = r.rl()?;
    }
    let true_type = if unicode {
        let tt = [r.rl()?, r.rl()?, r.rl()?, r.rl()?];
        Some((tt, r.pus()?))
    } else {
        None
    };
    let font = if unicode { r.pus()? } else { r.ps()? };
    let big_font = if unicode { r.pus()? } else { r.ps()? };
    Ok(Text2 {
        start,
        normal,
        direction,
        text,
        length,
        raw,
        height,
        width_factor,
        oblique,
        tracking,
        flags,
        true_type,
        font,
        big_font,
        padding: std::mem::take(&mut r.pads),
    })
}

fn decode_primitive(kind: u32, data: &[u8], cp: Codepage) -> Result<Primitive> {
    let mut r = Rd {
        b: data,
        at: 0,
        cp,
        pads: Vec::new(),
    };
    let p = match kind {
        1 => Primitive::Extents(r.pt()?, r.pt()?),
        2 => Primitive::Circle {
            center: r.pt()?,
            radius: r.rd()?,
            normal: r.pt()?,
        },
        3 => Primitive::Circle3Pt([r.pt()?, r.pt()?, r.pt()?]),
        4 => Primitive::Arc {
            center: r.pt()?,
            radius: r.rd()?,
            normal: r.pt()?,
            start: r.pt()?,
            sweep: r.rd()?,
            arc_type: r.rl()?,
        },
        5 => Primitive::Arc3Pt {
            points: [r.pt()?, r.pt()?, r.pt()?],
            arc_type: r.rl()?,
        },
        6 | 7 => {
            let n = r.count(24)?;
            let pts = r.pts(n)?;
            if kind == 6 {
                Primitive::Polyline(pts)
            } else {
                Primitive::Polygon(pts)
            }
        }
        8 => {
            let (rows, cols) = (r.rl()?, r.rl()?);
            let n = (rows as usize).saturating_mul(cols as usize);
            if n.saturating_mul(24) > data.len() {
                return Err(Error::invalid("proxy graphics", "mesh exceeds chunk"));
            }
            let vertices = r.pts(n)?;
            let (ru, cu) = (rows as usize, cols as usize);
            let n_edges = ru.saturating_sub(1) * cu + cu.saturating_sub(1) * ru;
            let n_faces = ru.saturating_sub(1) * cu.saturating_sub(1);
            let edges = r.traits(n_edges, EDGE)?;
            let faces = r.traits(n_faces, FACE)?;
            let vertex = r.traits(n, VERTEX)?;
            Primitive::Mesh {
                rows,
                cols,
                vertices,
                edges,
                faces,
                vertex,
            }
        }
        9 => {
            let n = r.count(24)?;
            let vertices = r.pts(n)?;
            let m = r.count(4)?;
            let faces: Vec<i32> = r.rls(m)?.into_iter().map(|v| v as i32).collect();
            let (mut n_faces, mut n_edges, mut i) = (0usize, 0usize, 0usize);
            while i < faces.len() {
                let k = faces[i].unsigned_abs() as usize;
                n_faces += 1;
                n_edges += k;
                i += 1 + k;
            }
            let edges = r.traits(n_edges, EDGE)?;
            let face = r.traits(n_faces, FACE)?;
            let vertex = r.traits(n, VERTEX)?;
            Primitive::Shell {
                vertices,
                faces,
                edges,
                face,
                vertex,
            }
        }
        10 | 36 => {
            let (start, normal, direction) = (r.pt()?, r.pt()?, r.pt()?);
            let (height, width_factor, oblique) = (r.rd()?, r.rd()?, r.rd()?);
            let text = if kind == 36 { r.pus()? } else { r.ps()? };
            let padding = std::mem::take(&mut r.pads);
            Primitive::Text {
                unicode: kind == 36,
                text: Text {
                    start,
                    normal,
                    direction,
                    height,
                    width_factor,
                    oblique,
                    text,
                    padding,
                },
            }
        }
        11 | 38 => Primitive::Text2 {
            unicode: kind == 38,
            text: Box::new(decode_text2(&mut r, kind == 38)?),
        },
        12 => Primitive::Xline(r.pt()?, r.pt()?),
        13 => Primitive::Ray(r.pt()?, r.pt()?),
        14 => Primitive::Color(r.rl()?),
        16 => Primitive::Layer(r.rl()?),
        18 => Primitive::Linetype(r.rl()?),
        19 => Primitive::Marker(r.rl()?),
        20 => Primitive::FillOn(r.rl()?),
        22 => Primitive::TrueColor(r.take(4)?.try_into().unwrap()),
        23 => Primitive::LineWeight(r.rl()?),
        24 => Primitive::LtScale(r.rd()?),
        25 => Primitive::Thickness(r.rd()?),
        26 => Primitive::PlotStyle {
            kind: r.rl()?,
            index: r.rl()?,
        },
        27 => {
            let (extrusion, origin) = (r.pt()?, r.pt()?);
            let n = r.count(16)?;
            let points = (0..n)
                .map(|_| Ok([r.rd()?, r.rd()?]))
                .collect::<Result<_>>()?;
            Primitive::PushClip(Box::new(Clip {
                extrusion,
                origin,
                points,
                transform: r.matrix()?,
                inverse_block_transform: r.matrix()?,
                front_on: r.rl()?,
                back_on: r.rl()?,
                front: r.rd()?,
                back: r.rd()?,
                draw_boundary: r.rl()?,
            }))
        }
        28 => Primitive::PopClip,
        29 => Primitive::PushModelTransform(r.matrix()?),
        31 => Primitive::PopModelTransform,
        32 => {
            let n = r.count(24)?;
            let pts = r.pts(n)?;
            Primitive::PolylineNormal(pts, r.pt()?)
        }
        33 => {
            let n = r.count(1)?;
            let body = r.take(n)?.to_vec();
            Primitive::LwPolyline(body, r.take(3)?.try_into().unwrap())
        }
        _ => return Ok(Primitive::Raw(data.to_vec())),
    };
    if r.at != data.len() {
        return Err(Error::invalid("proxy graphics", "chunk has trailing bytes"));
    }
    Ok(p)
}

fn encode_primitive(p: &Primitive, cp: Codepage) -> Vec<u8> {
    let pads: &[Vec<u8>] = match p {
        Primitive::Text { text, .. } => &text.padding,
        Primitive::Text2 { text, .. } => &text.padding,
        _ => &[],
    };
    let mut w = Wr {
        b: Vec::new(),
        pads,
    };
    match p {
        Primitive::Extents(a, b) | Primitive::Xline(a, b) | Primitive::Ray(a, b) => {
            w.pt(a);
            w.pt(b);
        }
        Primitive::Circle {
            center,
            radius,
            normal,
        } => {
            w.pt(center);
            w.rd(*radius);
            w.pt(normal);
        }
        Primitive::Circle3Pt(ps) => w.pts(ps),
        Primitive::Arc {
            center,
            radius,
            normal,
            start,
            sweep,
            arc_type,
        } => {
            w.pt(center);
            w.rd(*radius);
            w.pt(normal);
            w.pt(start);
            w.rd(*sweep);
            w.rl(*arc_type);
        }
        Primitive::Arc3Pt { points, arc_type } => {
            w.pts(points);
            w.rl(*arc_type);
        }
        Primitive::Polyline(ps) | Primitive::Polygon(ps) => {
            w.rl(ps.len() as u32);
            w.pts(ps);
        }
        Primitive::Mesh {
            rows,
            cols,
            vertices,
            edges,
            faces,
            vertex,
        } => {
            w.rl(*rows);
            w.rl(*cols);
            w.pts(vertices);
            w.traits(edges);
            w.traits(faces);
            w.traits(vertex);
        }
        Primitive::Shell {
            vertices,
            faces,
            edges,
            face,
            vertex,
        } => {
            w.rl(vertices.len() as u32);
            w.pts(vertices);
            w.rl(faces.len() as u32);
            faces.iter().for_each(|&f| w.rl(f as u32));
            w.traits(edges);
            w.traits(face);
            w.traits(vertex);
        }
        Primitive::Text { unicode, text: t } => {
            w.pts(&[t.start, t.normal, t.direction]);
            w.rd(t.height);
            w.rd(t.width_factor);
            w.rd(t.oblique);
            if *unicode {
                w.pus(&t.text)
            } else {
                w.ps(&t.text, cp)
            }
        }
        Primitive::Text2 { unicode, text: t } => {
            let s = |w: &mut Wr, s: &str| if *unicode { w.pus(s) } else { w.ps(s, cp) };
            w.pts(&[t.start, t.normal, t.direction]);
            s(&mut w, &t.text);
            w.rl(t.length as u32);
            w.rl(t.raw as u32);
            for x in [t.height, t.width_factor, t.oblique, t.tracking] {
                w.rd(x);
            }
            w.rls(&t.flags);
            if let Some((tt, face)) = &t.true_type {
                w.rls(tt);
                w.pus(face);
            }
            s(&mut w, &t.font);
            s(&mut w, &t.big_font);
        }
        Primitive::Color(v)
        | Primitive::Layer(v)
        | Primitive::Linetype(v)
        | Primitive::Marker(v)
        | Primitive::FillOn(v)
        | Primitive::LineWeight(v) => w.rl(*v),
        Primitive::TrueColor(b) => w.b.extend_from_slice(b),
        Primitive::LtScale(x) | Primitive::Thickness(x) => w.rd(*x),
        Primitive::PlotStyle { kind, index } => {
            w.rl(*kind);
            w.rl(*index);
        }
        Primitive::PushClip(c) => {
            w.pt(&c.extrusion);
            w.pt(&c.origin);
            w.rl(c.points.len() as u32);
            c.points.iter().for_each(|p| {
                w.rd(p[0]);
                w.rd(p[1]);
            });
            w.matrix(&c.transform);
            w.matrix(&c.inverse_block_transform);
            w.rl(c.front_on);
            w.rl(c.back_on);
            w.rd(c.front);
            w.rd(c.back);
            w.rl(c.draw_boundary);
        }
        Primitive::PopClip | Primitive::PopModelTransform => {}
        Primitive::PushModelTransform(m) => w.matrix(m),
        Primitive::PolylineNormal(ps, n) => {
            w.rl(ps.len() as u32);
            w.pts(ps);
            w.pt(n);
        }
        Primitive::LwPolyline(body, tail) => {
            w.rl(body.len() as u32);
            w.b.extend_from_slice(body);
            w.b.extend_from_slice(tail);
        }
        Primitive::Raw(b) => w.b.extend_from_slice(b),
    }
    w.b
}

/// Decode a graphics blob. `codepage` decodes PS strings.
pub fn decode(data: &[u8], codepage: Codepage) -> Result<ProxyGraphics> {
    let bad = |m: &str| Error::invalid("proxy graphics", m.to_string());
    let le = |at: usize| -> Result<u32> {
        data.get(at..at + 4)
            .map(|b| u32::from_le_bytes(b.try_into().unwrap()))
            .ok_or_else(|| bad("truncated"))
    };
    let total = le(0)? as usize;
    if total != data.len() {
        return Err(bad("total size does not match"));
    }
    let count = le(4)?;
    let mut at = 8;
    let mut chunks = Vec::new();
    for _ in 0..count {
        let size = le(at)? as usize;
        let kind = le(at + 4)?;
        let end = at
            .checked_add(size)
            .filter(|&e| size >= 8 && e <= data.len())
            .ok_or_else(|| bad("chunk outside blob"))?;
        let body = &data[at + 8..end];
        let primitive = match decode_primitive(kind, body, codepage) {
            Ok(p) if encode_primitive(&p, codepage) == body => p,
            _ => Primitive::Raw(body.to_vec()),
        };
        chunks.push(Chunk { kind, primitive });
        at = end;
    }
    Ok(ProxyGraphics {
        chunks,
        tail: data[at..].to_vec(),
    })
}

/// Encode a graphics blob.
pub fn encode(g: &ProxyGraphics, codepage: Codepage) -> Vec<u8> {
    let mut out = vec![0; 8];
    out[4..8].copy_from_slice(&(g.chunks.len() as u32).to_le_bytes());
    for c in &g.chunks {
        let body = encode_primitive(&c.primitive, codepage);
        out.extend_from_slice(&(body.len() as u32 + 8).to_le_bytes());
        out.extend_from_slice(&c.kind.to_le_bytes());
        out.extend(body);
    }
    out.extend_from_slice(&g.tail);
    let total = out.len() as u32;
    out[..4].copy_from_slice(&total.to_le_bytes());
    out
}
