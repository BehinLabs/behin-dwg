//! MESH (R2010+, class `AcDbSubDMesh`): a subdivision mesh given by its
//! vertices and face list. It has no decoder of its own in [`ObjectData`];
//! this reads the geometry from the object's unparsed body.
//!
//! [`ObjectData`]: crate::objects::ObjectData

use crate::bits::{BitIo, BitReader, Ctx, Decoder, Point3, Rest};

/// The cage of a mesh: its vertices and faces (each a list of vertex
/// indices).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Mesh {
    pub subdivision_level: i32,
    pub vertices: Vec<Point3>,
    pub faces: Vec<Vec<u32>>,
}

impl Mesh {
    /// Read the mesh from the start of an object's unparsed data stream:
    /// `BS version, B blend crease, BL subdivision level, BL vertex count,
    /// 3BD vertices, BL face list length, BL face list` (each face a count
    /// followed by that many indices). `None` if it does not read as one.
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
        if !(0..=5_000_000).contains(&nv) || !(0..=100).contains(&level) {
            return None;
        }
        let mut vertices = Vec::with_capacity(nv as usize);
        for _ in 0..nv {
            let mut p = Point3::default();
            d.bd3(&mut p).ok()?;
            vertices.push(p);
        }
        let mut n = 0i32;
        d.bl(&mut n).ok()?;
        if !(0..=20_000_000).contains(&n) {
            return None;
        }
        let mut list = Vec::with_capacity(n as usize);
        for _ in 0..n {
            let mut v = 0i32;
            d.bl(&mut v).ok()?;
            list.push(v);
        }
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
        Some(Mesh {
            subdivision_level: level,
            vertices,
            faces,
        })
    }
}
