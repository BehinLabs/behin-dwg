//! A C interface to the reader: a drawing opened as a flat list of features
//! (well-known binary geometry plus the attributes OGR shows), for the GDAL
//! driver in `gdal-plugin/`. Read only. The geometry is the drawing seen from
//! above, as the viewer draws it: blocks expanded, hatches as polygons,
//! text as a point. Lines and points carry their heights (hatches, fills
//! and text sit at 0).

#![allow(unsafe_code)]

use dwg_render::export::background_pool;
use dwg_render::scene::{Document, P, Shape};
use std::ffi::{CStr, CString, c_char};
use std::path::Path;

/// One feature as C sees it. The pointers stay valid until the dataset is
/// closed.
#[repr(C)]
pub struct DwgFeature {
    pub handle: u64,
    /// 0xRRGGBB, or `u32::MAX` for the layer's colour.
    pub color: u32,
    pub layer: *const c_char,
    pub type_name: *const c_char,
    /// Null unless the feature is text.
    pub text: *const c_char,
    pub height: f64,
    /// Degrees.
    pub rotation: f64,
    pub wkb: *const u8,
    pub wkb_len: usize,
}

struct Feature {
    handle: u64,
    color: u32,
    layer: CString,
    type_name: CString,
    text: Option<CString>,
    height: f64,
    rotation: f64,
    wkb: Vec<u8>,
}

pub struct DwgDs {
    features: Vec<Feature>,
}

fn cstring(s: &str) -> CString {
    CString::new(s.replace('\0', "")).unwrap_or_default()
}

// Well-known binary, little endian.
/// ISO well-known binary with Z: the type plus 1000.
fn head(w: &mut Vec<u8>, kind: u32) {
    w.push(1);
    w.extend_from_slice(&(kind + 1000).to_le_bytes());
}

fn point(w: &mut Vec<u8>, p: P, z: f64) {
    w.extend_from_slice(&p[0].to_le_bytes());
    w.extend_from_slice(&p[1].to_le_bytes());
    w.extend_from_slice(&z.to_le_bytes());
}

/// The height of point `i`: 0 when unknown.
fn height(z: Option<&[f64]>, i: usize) -> f64 {
    z.and_then(|z| z.get(i))
        .copied()
        .filter(|v| v.is_finite())
        .unwrap_or(0.0)
}

fn line(w: &mut Vec<u8>, pts: &[P], z: Option<&[f64]>) {
    w.extend_from_slice(&(pts.len() as u32).to_le_bytes());
    for (i, &p) in pts.iter().enumerate() {
        // A closing point repeats the first.
        let k = if i >= z.map_or(0, |z| z.len()) { 0 } else { i };
        point(w, p, height(z, k));
    }
}

/// A ring closed on its first point.
fn ring(pts: &[P]) -> Option<Vec<P>> {
    if pts.len() < 3 || pts.iter().any(|q| !q[0].is_finite() || !q[1].is_finite()) {
        return None;
    }
    let mut v = pts.to_vec();
    if v.first() != v.last() {
        v.push(v[0]);
    }
    Some(v)
}

fn polygon(w: &mut Vec<u8>, rings: &[Vec<P>]) {
    head(w, 3);
    w.extend_from_slice(&(rings.len() as u32).to_le_bytes());
    for r in rings {
        line(w, r, None);
    }
}

fn wkb_of(shape: &Shape, z: Option<&[f64]>) -> Option<Vec<u8>> {
    let mut w = Vec::new();
    match shape {
        Shape::Poly { pts, closed } => {
            if pts.len() < 2 || pts.iter().any(|q| !q[0].is_finite() || !q[1].is_finite()) {
                return None;
            }
            let mut v = pts.clone();
            if *closed && v.first() != v.last() {
                v.push(v[0]);
            }
            head(&mut w, 2);
            line(&mut w, &v, z);
        }
        Shape::Fill(pts) => polygon(&mut w, &[ring(pts)?]),
        Shape::Point(q) => {
            if !q[0].is_finite() || !q[1].is_finite() {
                return None;
            }
            head(&mut w, 1);
            point(&mut w, *q, height(z, 0));
        }
        Shape::Text(t) => {
            head(&mut w, 1);
            point(&mut w, t.pos, 0.0);
        }
        Shape::Hatch(h) => {
            let polys: Vec<Vec<Vec<P>>> = h
                .polys
                .iter()
                .filter(|p| !p.outer.iter().any(|q| q[0].is_nan()))
                .filter_map(|p| {
                    let mut rings = vec![ring(&p.outer)?];
                    rings.extend(p.holes.iter().filter_map(|r| ring(r)));
                    Some(rings)
                })
                .collect();
            match polys.len() {
                0 => return None,
                1 => polygon(&mut w, &polys[0]),
                n => {
                    head(&mut w, 6);
                    w.extend_from_slice(&(n as u32).to_le_bytes());
                    for p in &polys {
                        polygon(&mut w, p);
                    }
                }
            }
        }
        Shape::Ray { .. } => return None,
    }
    Some(w)
}

fn read(path: &Path) -> Result<DwgDs, String> {
    let doc = Document::open(path, &[], None)?;
    let g = background_pool().install(|| doc.build_heights(0));
    let shown: Vec<bool> = doc.layers.iter().map(|l| l.on && !l.frozen).collect();
    let heights: std::collections::HashMap<usize, &Vec<f64>> =
        g.heights.iter().map(|(i, z)| (*i, z)).collect();
    let mut features = Vec::new();
    for (index, p) in g.prims.iter().enumerate() {
        if !shown.get(p.layer as usize).copied().unwrap_or(true) {
            continue;
        }
        let Some(wkb) = wkb_of(&p.shape, heights.get(&index).map(|z| z.as_slice())) else {
            continue;
        };
        let handle = if p.source != 0 { p.source } else { p.entity };
        let (text, height, rotation) = match &p.shape {
            Shape::Text(t) => (Some(cstring(&t.text)), t.height, t.rotation.to_degrees()),
            _ => (None, 0.0, 0.0),
        };
        features.push(Feature {
            handle,
            color: if p.color == dwg_render::scene::FOREGROUND {
                u32::MAX
            } else {
                p.color & 0xFF_FFFF
            },
            layer: cstring(
                doc.layers
                    .get(p.layer as usize)
                    .map_or("", |l| l.name.as_str()),
            ),
            type_name: cstring(
                &doc.object(handle)
                    .map_or(String::new(), |o| o.type_name.clone()),
            ),
            text,
            height,
            rotation,
            wkb,
        });
    }
    Ok(DwgDs { features })
}

fn set_error(err: *mut c_char, len: usize, msg: &str) {
    if err.is_null() || len == 0 {
        return;
    }
    let bytes = msg.as_bytes();
    let n = bytes.len().min(len - 1);
    // SAFETY: the caller gave a writable buffer of `len` bytes.
    unsafe {
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), err as *mut u8, n);
        *err.add(n) = 0;
    }
}

/// Opens a DWG or DXF file. Null on failure, with the reason in `err`.
///
/// # Safety
/// `path` is a NUL-terminated string; `err` is null or has room for `err_len`
/// bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn dwg_ds_open(
    path: *const c_char,
    err: *mut c_char,
    err_len: usize,
) -> *mut DwgDs {
    if path.is_null() {
        return std::ptr::null_mut();
    }
    // SAFETY: see above.
    let p = unsafe { CStr::from_ptr(path) }
        .to_string_lossy()
        .into_owned();
    let r = std::panic::catch_unwind(|| read(Path::new(&p)));
    match r {
        Ok(Ok(ds)) => Box::into_raw(Box::new(ds)),
        Ok(Err(e)) => {
            set_error(err, err_len, &e);
            std::ptr::null_mut()
        }
        Err(_) => {
            set_error(err, err_len, "the reader failed on this file");
            std::ptr::null_mut()
        }
    }
}

/// # Safety
/// `ds` comes from [`dwg_ds_open`] and is not used again.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn dwg_ds_close(ds: *mut DwgDs) {
    if !ds.is_null() {
        // SAFETY: see above.
        drop(unsafe { Box::from_raw(ds) });
    }
}

/// The number of features.
///
/// # Safety
/// `ds` comes from [`dwg_ds_open`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn dwg_ds_count(ds: *const DwgDs) -> usize {
    // SAFETY: see above.
    unsafe { ds.as_ref() }.map_or(0, |d| d.features.len())
}

/// Fills `out` with feature `i`; 0 when there is none.
///
/// # Safety
/// `ds` comes from [`dwg_ds_open`]; `out` is writable.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn dwg_ds_feature(ds: *const DwgDs, i: usize, out: *mut DwgFeature) -> i32 {
    // SAFETY: see above.
    let (Some(d), false) = (unsafe { ds.as_ref() }, out.is_null()) else {
        return 0;
    };
    let Some(f) = d.features.get(i) else { return 0 };
    // SAFETY: `out` is writable.
    unsafe {
        *out = DwgFeature {
            handle: f.handle,
            color: f.color,
            layer: f.layer.as_ptr(),
            type_name: f.type_name.as_ptr(),
            text: f.text.as_ref().map_or(std::ptr::null(), |t| t.as_ptr()),
            height: f.height,
            rotation: f.rotation,
            wkb: f.wkb.as_ptr(),
            wkb_len: f.wkb.len(),
        };
    }
    1
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_closed_polyline_is_a_closed_line_string() {
        let w = wkb_of(
            &Shape::Poly {
                pts: vec![[0.0, 0.0], [1.0, 0.0], [1.0, 1.0]],
                closed: true,
            },
            Some(&[5.0, 6.0, 7.0]),
        )
        .unwrap();
        assert_eq!(u32::from_le_bytes(w[1..5].try_into().unwrap()), 1002);
        assert_eq!(u32::from_le_bytes(w[5..9].try_into().unwrap()), 4);
        assert_eq!(w.len(), 9 + 4 * 24);
        // The closing point repeats the first, height included.
        let z =
            |i: usize| f64::from_le_bytes(w[9 + i * 24 + 16..9 + i * 24 + 24].try_into().unwrap());
        assert_eq!((z(0), z(1), z(2), z(3)), (5.0, 6.0, 7.0, 5.0));
    }

    #[test]
    fn nan_points_are_dropped() {
        assert!(wkb_of(&Shape::Point([f64::NAN, 0.0]), None).is_none());
    }
}
