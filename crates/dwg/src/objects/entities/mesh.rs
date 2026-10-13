//! MESH (R2010+, class `AcDbSubDMesh`): a subdivision mesh. It has no decoder
//! of its own in [`ObjectData`]; this reads the mesh from the object's
//! unparsed body.
//!
//! The body, as far as it is understood (every count is a `BL`):
//!
//! - `BS version`, `B blend crease`, `BL subdivision level`
//! - the vertices: `BL count`, then `3BD` each
//! - the faces: `BL length`, then the face list (each face a count followed by
//!   that many vertex indices)
//! - the edges: `BL count`, then `BL start, BL end` each (the edges form the
//!   cage's outline; the two ends are vertex indices)
//! - the creases: `BL count`, then one `BD` a crease (one per edge)
//! - face data: `BL count`, then one `BL` per face. Most are 1; the others
//!   step by 8 (`1, 9, 17, …` in the faces' order)
//! - what follows is kept as raw `BL` values in [`Mesh::extra`]: each face
//!   seems to have two more of them (`1, 1`), which is not yet decoded.
//!
//! [`ObjectData`]: crate::objects::ObjectData

use crate::bits::{BitIo, BitReader, Ctx, Decoder, Point3, Rest};

/// A subdivision mesh: its cage (vertices, faces and edges), its crease
/// values and the per-face data that follows them.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Mesh {
    pub version: i16,
    pub blend_crease: bool,
    pub subdivision_level: i32,
    pub vertices: Vec<Point3>,
    /// Each face: its vertex indices.
    pub faces: Vec<Vec<u32>>,
    /// Each edge: its two vertex indices.
    pub edges: Vec<[u32; 2]>,
    /// One crease value per edge.
    pub creases: Vec<f64>,
    /// One value per face (see the module docs).
    pub face_data: Vec<u32>,
    /// The `BL` values after the face data, undecoded.
    pub extra: Vec<u32>,
    /// Bits left over after the last value (0 when the body is used up).
    pub unread_bits: u64,
}

/// Sanity limits on the counts of a mesh body.
const MAX_VERTICES: i32 = 5_000_000;
const MAX_LIST: i32 = 20_000_000;

impl Mesh {
    /// Read the mesh from the start of an object's unparsed data stream.
    /// `None` if the cage does not read as one (the parts after the faces are
    /// best effort: whatever could not be read is left out, see
    /// [`Mesh::unread_bits`]).
    pub fn from_rest(rest: &Rest, ctx: Ctx) -> Option<Mesh> {
        let bits = rest.data.bit_len();
        if bits < 64 {
            return None;
        }
        let r = BitReader::with_end(rest.data.as_bytes(), bits);
        let mut d = Decoder::new(r, ctx);
        let mut version = 0i16;
        d.bs(&mut version).ok()?;
        if !(0..=10).contains(&version) {
            return None;
        }
        let mut blend = false;
        d.b(&mut blend).ok()?;
        let (mut level, mut nv) = (0i32, 0i32);
        d.bl(&mut level).ok()?;
        d.bl(&mut nv).ok()?;
        if !(0..=MAX_VERTICES).contains(&nv) || !(0..=100).contains(&level) {
            return None;
        }
        let mut vertices = Vec::with_capacity(nv as usize);
        for _ in 0..nv {
            let mut p = Point3::default();
            d.bd3(&mut p).ok()?;
            vertices.push(p);
        }
        let list = read_bl_list(&mut d, MAX_LIST)?;
        let mut faces = Vec::new();
        let mut i = 0;
        while i < list.len() {
            let c = usize::try_from(list[i]).ok()?;
            let idx = list.get(i + 1..i + 1 + c)?;
            let mut f = Vec::with_capacity(c);
            for &k in idx {
                let k = u32::try_from(k).ok()?;
                if k as i64 >= nv as i64 {
                    return None;
                }
                f.push(k);
            }
            faces.push(f);
            i += 1 + c;
        }
        let mut mesh = Mesh {
            version,
            blend_crease: blend,
            subdivision_level: level,
            vertices,
            faces,
            ..Mesh::default()
        };
        // The rest is best effort: stop at the first thing that does not read.
        let _ = read_rest(&mut d, &mut mesh);
        mesh.unread_bits = d.data.remaining_bits();
        Some(mesh)
    }
}

/// `BL count`, then that many `BL`s.
fn read_bl_list(d: &mut Decoder, max: i32) -> Option<Vec<i32>> {
    let mut n = 0i32;
    d.bl(&mut n).ok()?;
    if !(0..=max).contains(&n) {
        return None;
    }
    let mut list = Vec::with_capacity(n as usize);
    for _ in 0..n {
        let mut v = 0i32;
        d.bl(&mut v).ok()?;
        list.push(v);
    }
    Some(list)
}

/// The edges, creases, face data and trailing values after the faces.
fn read_rest(d: &mut Decoder, m: &mut Mesh) -> Option<()> {
    let mut ne = 0i32;
    d.bl(&mut ne).ok()?;
    if !(0..=MAX_LIST).contains(&ne) {
        return None;
    }
    let mut edges = Vec::with_capacity(ne as usize);
    for _ in 0..ne {
        let (mut a, mut b) = (0i32, 0i32);
        d.bl(&mut a).ok()?;
        d.bl(&mut b).ok()?;
        edges.push([u32::try_from(a).ok()?, u32::try_from(b).ok()?]);
    }
    m.edges = edges;
    let mut nc = 0i32;
    d.bl(&mut nc).ok()?;
    if !(0..=MAX_LIST).contains(&nc) {
        return None;
    }
    let mut creases = Vec::with_capacity(nc as usize);
    for _ in 0..nc {
        let mut c = 0f64;
        d.bd(&mut c).ok()?;
        creases.push(c);
    }
    m.creases = creases;
    let face_data = read_bl_list(d, MAX_LIST)?;
    m.face_data = face_data.iter().map(|&v| v as u32).collect();
    while d.data.remaining_bits() >= 2 {
        let mut v = 0i32;
        d.bl(&mut v).ok()?;
        m.extra.push(v as u32);
    }
    Some(())
}
