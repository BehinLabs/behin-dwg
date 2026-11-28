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
//! - the face overrides: `BL count`, then per record `BL marker, BL property
//!   count`, and per property `BL type` and the value. The marker is
//!   `8 × face + 1`. The types: `0` colour, `1` material, `2` transparency,
//!   `3` material mapper. Material and mapper values are handles, which are
//!   read from the handle stream (so they are not in the data stream).
//!   Colour and transparency values are not decoded yet; reading stops there.
//!
//! [`ObjectData`]: crate::objects::ObjectData

use crate::bits::{BitIo, BitReader, BitWriter, Ctx, Decoder, HandleRef, Point3, Rest};

/// A subdivision mesh: its cage (vertices, faces and edges), its crease
/// values and the per-face data that follows them.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Mesh {
    /// Mesh data version as stored (0 to 10 are accepted).
    pub version: i16,
    /// Whether creases are blended across subdivision levels.
    pub blend_crease: bool,
    /// Subdivision level of the mesh (0 to 100).
    pub subdivision_level: i32,
    /// Vertices of the cage (WCS).
    pub vertices: Vec<Point3>,
    /// Each face: its vertex indices.
    pub faces: Vec<Vec<u32>>,
    /// Each edge: its two vertex indices.
    pub edges: Vec<[u32; 2]>,
    /// One crease value per edge.
    pub creases: Vec<f64>,
    /// The per-face overrides (see the module docs), in record order.
    pub overrides: Vec<FaceOverride>,
    /// Whether all of the body was read (no override type was left unread).
    pub complete: bool,
    /// Bits left over after the last value (0 when the body is used up).
    pub unread_bits: u64,
}

/// What one face's record overrides.
#[derive(Debug, Clone, PartialEq)]
pub struct FaceOverride {
    /// The face (its marker is `8 × face + 1`).
    pub face: u32,
    /// The record's marker as stored (`8 x face + 1`).
    pub marker: u32,
    /// The properties this record overrides for the face.
    pub props: Vec<OverrideProp>,
}

/// One property of a face override.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OverrideProp {
    /// A material (a handle to a MATERIAL object).
    Material(HandleRef),
    /// A material mapper (a handle).
    MaterialMapper(HandleRef),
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
        let hbits = rest.handles.bit_len();
        let handles = (hbits > 0).then(|| BitReader::with_end(rest.handles.as_bytes(), hbits));
        let mut d = Decoder::split(r, None, handles, ctx);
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
        mesh.complete = read_rest(&mut d, &mut mesh).is_some();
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
    let mut n = 0i32;
    d.bl(&mut n).ok()?;
    if !(0..=MAX_LIST).contains(&n) {
        return None;
    }
    for _ in 0..n {
        let (mut marker, mut count) = (0i32, 0i32);
        d.bl(&mut marker).ok()?;
        d.bl(&mut count).ok()?;
        if !(0..=64).contains(&count) || marker < 1 {
            return None;
        }
        let mut props = Vec::with_capacity(count as usize);
        for _ in 0..count {
            let mut kind = 0i32;
            d.bl(&mut kind).ok()?;
            let mut h = HandleRef::default();
            match kind {
                1 => {
                    d.handle(&mut h).ok()?;
                    props.push(OverrideProp::Material(h));
                }
                3 => {
                    d.handle(&mut h).ok()?;
                    props.push(OverrideProp::MaterialMapper(h));
                }
                // Colour and transparency: their values are not decoded yet.
                _ => return None,
            }
        }
        m.overrides.push(FaceOverride {
            face: ((marker - 1) / 8) as u32,
            marker: marker as u32,
            props,
        });
    }
    Some(())
}

impl Mesh {
    /// The mesh body as DWG data: the inverse of [`Mesh::from_rest`]. Material
    /// and mapper handles go to the handle stream.
    pub fn to_rest(&self) -> Rest {
        let mut w = BitWriter::new();
        let mut h = BitWriter::new();
        w.bs(self.version);
        w.b(self.blend_crease);
        w.bl(self.subdivision_level);
        w.bl(self.vertices.len() as i32);
        for &v in &self.vertices {
            w.bd3(v);
        }
        let list: usize = self.faces.iter().map(|f| f.len() + 1).sum();
        w.bl(list as i32);
        for f in &self.faces {
            w.bl(f.len() as i32);
            for &i in f {
                w.bl(i as i32);
            }
        }
        w.bl(self.edges.len() as i32);
        for e in &self.edges {
            w.bl(e[0] as i32);
            w.bl(e[1] as i32);
        }
        w.bl(self.creases.len() as i32);
        for &c in &self.creases {
            w.bd(c);
        }
        w.bl(self.overrides.len() as i32);
        for ov in &self.overrides {
            w.bl(ov.marker as i32);
            w.bl(ov.props.len() as i32);
            for p in &ov.props {
                match *p {
                    OverrideProp::Material(hr) => {
                        w.bl(1);
                        h.handle(hr);
                    }
                    OverrideProp::MaterialMapper(hr) => {
                        w.bl(3);
                        h.handle(hr);
                    }
                }
            }
        }
        Rest {
            data: w,
            handles: h,
            ..Rest::default()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::version::Version;

    /// A quad with one material override on its face 0, encoded and decoded
    /// again: the same mesh.
    #[test]
    fn a_mesh_survives_encoding_and_decoding() {
        let m = Mesh {
            version: 2,
            blend_crease: true,
            subdivision_level: 1,
            vertices: vec![
                Point3 {
                    x: 0.0,
                    y: 0.0,
                    z: 0.0,
                },
                Point3 {
                    x: 1.0,
                    y: 0.0,
                    z: 0.5,
                },
                Point3 {
                    x: 1.0,
                    y: 1.0,
                    z: 0.0,
                },
                Point3 {
                    x: 0.0,
                    y: 1.0,
                    z: 0.25,
                },
            ],
            faces: vec![vec![0, 1, 2, 3]],
            edges: vec![[0, 1], [1, 2], [2, 3], [3, 0]],
            creases: vec![0.0, 1.5, 0.0, 0.0],
            overrides: vec![FaceOverride {
                face: 0,
                marker: 1,
                props: vec![OverrideProp::Material(HandleRef::new(5, 0x7F9))],
            }],
            complete: true,
            unread_bits: 0,
        };
        let back = Mesh::from_rest(&m.to_rest(), Ctx::new(Version::R2018)).unwrap();
        assert_eq!(back.vertices, m.vertices);
        assert_eq!(back.faces, m.faces);
        assert_eq!(back.edges, m.edges);
        assert_eq!(back.creases, m.creases);
        assert_eq!(back.overrides, m.overrides);
        assert!(back.complete);
        assert_eq!(back.unread_bits, 0);
    }
}
