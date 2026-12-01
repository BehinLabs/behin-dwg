//! A C interface to the reader: a drawing opened as a flat list of features
//! (well-known binary geometry plus the attributes OGR shows), for the GDAL
//! driver in `gdal-plugin/`. Reading first: the geometry is the drawing seen from
//! above, as the viewer draws it: blocks expanded, hatches as polygons,
//! text as a point. Lines and points carry their heights (hatches, fills
//! and text sit at 0). `write` is the other direction: features in, a DXF or
//! DWG file out.

#![allow(unsafe_code)]

pub mod write;

use behin_dwg_render::export::background_pool;
use behin_dwg_render::scene::{Document, P, Shape};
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
    /// The EPSG code of the drawing's GEODATA, 0 for none.
    epsg: u32,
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
    Ok(features_of(&Document::open(path, &[], None)?))
}

/// [`read`] for a file in memory.
fn read_bytes(data: &[u8]) -> Result<DwgDs, String> {
    Ok(features_of(&Document::open_bytes(data, &[], None)?))
}

fn features_of(doc: &Document) -> DwgDs {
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
            color: if p.color == behin_dwg_render::scene::FOREGROUND {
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
    // The coordinate system of the drawing, if it has GEODATA with an EPSG
    // alias.
    let epsg = doc
        .drawing
        .objects
        .iter()
        .find_map(|o| match &o.data {
            behin_dwg::objects::ObjectData::GeoData(g) => {
                Some(write::epsg_of(&g.coordinate_system))
            }
            _ => None,
        })
        .unwrap_or(0);
    DwgDs { features, epsg }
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
    opened(
        std::panic::catch_unwind(|| read(Path::new(&p))),
        err,
        err_len,
    )
}

/// Opens a DWG or DXF file held in memory (`len` bytes at `data`), so the
/// driver can read through GDAL's virtual file systems. The bytes are not
/// kept. Null on failure, with the reason in `err`.
///
/// # Safety
/// `data` has `len` readable bytes; `err` is null or has room for `err_len`
/// bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn dwg_ds_open_mem(
    data: *const u8,
    len: usize,
    err: *mut c_char,
    err_len: usize,
) -> *mut DwgDs {
    if data.is_null() {
        set_error(err, err_len, "no data");
        return std::ptr::null_mut();
    }
    // SAFETY: see above.
    let bytes = unsafe { std::slice::from_raw_parts(data, len) };
    opened(std::panic::catch_unwind(|| read_bytes(bytes)), err, err_len)
}

/// The dataset handle for C, or null with the reason (or the panic) in `err`.
fn opened(
    r: std::thread::Result<Result<DwgDs, String>>,
    err: *mut c_char,
    err_len: usize,
) -> *mut DwgDs {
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

/// The EPSG code of the drawing's coordinate system (its GEODATA), 0 when it
/// has none or none that EPSG names.
///
/// # Safety
/// `ds` comes from [`dwg_ds_open`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn dwg_ds_epsg(ds: *const DwgDs) -> u32 {
    // SAFETY: see above.
    unsafe { ds.as_ref() }.map_or(0, |d| d.epsg)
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

/// Features collected for writing; saved by [`dwg_wr_finish`].
pub struct DwgWr {
    features: Vec<write::WFeature>,
    crs: Option<write::Crs>,
}

#[unsafe(no_mangle)]
pub extern "C" fn dwg_wr_new() -> *mut DwgWr {
    Box::into_raw(Box::new(DwgWr {
        features: Vec::new(),
        crs: None,
    }))
}

/// # Safety
/// `wr` comes from [`dwg_wr_new`] and is not used again.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn dwg_wr_free(wr: *mut DwgWr) {
    if !wr.is_null() {
        // SAFETY: see above.
        drop(unsafe { Box::from_raw(wr) });
    }
}

/// Adds a feature: `layer` (NULL: "0"), `color` 0xRRGGBB or `u32::MAX` for
/// the layer's, `text` (NULL unless text), its `height` and `rotation`
/// (degrees), and the geometry as well-known binary. 1 on success, else 0
/// with the reason in `err`.
///
/// # Safety
/// `wr` comes from [`dwg_wr_new`]; the strings are NUL-terminated or null;
/// `wkb` has `wkb_len` bytes; `err` is null or has room for `err_len` bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn dwg_wr_add(
    wr: *mut DwgWr,
    layer: *const c_char,
    color: u32,
    text: *const c_char,
    height: f64,
    rotation: f64,
    wkb: *const u8,
    wkb_len: usize,
    err: *mut c_char,
    err_len: usize,
) -> i32 {
    // SAFETY: see above.
    let (Some(w), false) = (unsafe { wr.as_mut() }, wkb.is_null()) else {
        set_error(err, err_len, "no geometry");
        return 0;
    };
    let string = |p: *const c_char| {
        // SAFETY: a NUL-terminated string or null.
        (!p.is_null()).then(|| unsafe { CStr::from_ptr(p) }.to_string_lossy().into_owned())
    };
    // SAFETY: `wkb` has `wkb_len` bytes.
    let bytes = unsafe { std::slice::from_raw_parts(wkb, wkb_len) };
    match write::parse_wkb(bytes) {
        Ok(geoms) => {
            w.features.push(write::WFeature {
                layer: string(layer).unwrap_or_default(),
                color: (color != u32::MAX).then_some(color & 0xFF_FFFF),
                text: string(text).filter(|s| !s.is_empty()),
                height: if height.is_finite() { height } else { 0.0 },
                rotation: if rotation.is_finite() { rotation } else { 0.0 },
                geoms,
            });
            1
        }
        Err(e) => {
            set_error(err, err_len, &e);
            0
        }
    }
}

/// Sets the coordinate system stored in the file (GEODATA, R2010 and later):
/// an EPSG code, its `name`, whether it is geographic (else projected) and
/// the AutoCAD unit code of its units (6 metres, 2 feet, 0 none).
///
/// # Safety
/// `wr` comes from [`dwg_wr_new`]; `name` is NUL-terminated or null.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn dwg_wr_set_crs(
    wr: *mut DwgWr,
    epsg: u32,
    name: *const c_char,
    geographic: i32,
    units: i32,
) {
    // SAFETY: see above.
    let Some(w) = (unsafe { wr.as_mut() }) else {
        return;
    };
    let name = if name.is_null() {
        format!("EPSG:{epsg}")
    } else {
        // SAFETY: NUL-terminated.
        unsafe { CStr::from_ptr(name) }
            .to_string_lossy()
            .into_owned()
    };
    w.crs = (epsg != 0).then_some(write::Crs {
        epsg,
        name,
        geographic: geographic != 0,
        units,
    });
}

/// Writes the file: DXF when `path` ends in `.dxf`, else DWG, in `version`
/// (for example "R2018"; NULL: R2000, or R2010 when there is a coordinate
/// system). 1 on success; 2 on success but the coordinate system could not be
/// stored (the version is older than R2010); else 0 with the reason in `err`.
///
/// # Safety
/// `wr` comes from [`dwg_wr_new`]; `path` is NUL-terminated, `version` is
/// NUL-terminated or null; `err` is null or has room for `err_len` bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn dwg_wr_finish(
    wr: *const DwgWr,
    path: *const c_char,
    version: *const c_char,
    err: *mut c_char,
    err_len: usize,
) -> i32 {
    // SAFETY: see above.
    let (Some(w), false) = (unsafe { wr.as_ref() }, path.is_null()) else {
        set_error(err, err_len, "nothing to write");
        return 0;
    };
    // SAFETY: NUL-terminated.
    let p = unsafe { CStr::from_ptr(path) }
        .to_string_lossy()
        .into_owned();
    let dxf = Path::new(&p)
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("dxf"));
    // SAFETY: NUL-terminated or null.
    let version = unsafe { opt_string(version) };
    let result = finish(w, dxf, version.as_deref()).and_then(|(bytes, code)| {
        std::fs::write(&p, bytes).map_err(|e| format!("{p}: {e}"))?;
        Ok(code)
    });
    match result {
        Ok(n) => n,
        Err(e) => {
            set_error(err, err_len, &e);
            0
        }
    }
}

/// [`dwg_wr_finish`] into memory, for the driver to write through GDAL's
/// virtual file systems: DXF when `dxf` is non-zero, else DWG, in `version`
/// (as for `dwg_wr_finish`). On success `*out` and `*out_len` hold the file,
/// to be released with [`dwg_buf_free`], and the result is 1, or 2 when the
/// coordinate system could not be stored. Else 0, `*out` null, the reason in
/// `err`.
///
/// # Safety
/// `wr` comes from [`dwg_wr_new`]; `version` is NUL-terminated or null;
/// `out` and `out_len` are writable; `err` is null or has room for `err_len`
/// bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn dwg_wr_finish_mem(
    wr: *const DwgWr,
    dxf: i32,
    version: *const c_char,
    out: *mut *mut u8,
    out_len: *mut usize,
    err: *mut c_char,
    err_len: usize,
) -> i32 {
    if out.is_null() || out_len.is_null() {
        set_error(err, err_len, "no output buffer");
        return 0;
    }
    // SAFETY: `out` and `out_len` are writable.
    unsafe {
        *out = std::ptr::null_mut();
        *out_len = 0;
    }
    // SAFETY: see above.
    let Some(w) = (unsafe { wr.as_ref() }) else {
        set_error(err, err_len, "nothing to write");
        return 0;
    };
    // SAFETY: NUL-terminated or null.
    let version = unsafe { opt_string(version) };
    match finish(w, dxf != 0, version.as_deref()) {
        Ok((bytes, code)) => {
            let bytes = bytes.into_boxed_slice();
            let len = bytes.len();
            // SAFETY: `out` and `out_len` are writable.
            unsafe {
                *out = Box::into_raw(bytes).cast::<u8>();
                *out_len = len;
            }
            code
        }
        Err(e) => {
            set_error(err, err_len, &e);
            0
        }
    }
}

/// Releases a buffer from [`dwg_wr_finish_mem`].
///
/// # Safety
/// `buf` and `len` are what `dwg_wr_finish_mem` returned (or `buf` is null),
/// and `buf` is not used again.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn dwg_buf_free(buf: *mut u8, len: usize) {
    if !buf.is_null() {
        // SAFETY: a boxed slice of `len` bytes made by `dwg_wr_finish_mem`.
        drop(unsafe { Box::from_raw(std::ptr::slice_from_raw_parts_mut(buf, len)) });
    }
}

/// # Safety
/// `p` is NUL-terminated or null.
unsafe fn opt_string(p: *const c_char) -> Option<String> {
    // SAFETY: see above.
    (!p.is_null()).then(|| unsafe { CStr::from_ptr(p) }.to_string_lossy().into_owned())
}

/// The file's bytes (DXF or DWG) in `version` (None: R2000, or R2010 with a
/// coordinate system), and the C result code: 1, or 2 when the coordinate
/// system cannot be stored in that version.
fn finish(w: &DwgWr, dxf: bool, version: Option<&str>) -> Result<(Vec<u8>, i32), String> {
    let v = match version {
        None if w.crs.is_some() => behin_dwg::Version::R2010,
        None => behin_dwg::Version::R2000,
        Some(name) => {
            behin_dwg::Version::parse(name).ok_or_else(|| format!("unknown version {name:?}"))?
        }
    };
    let format = if dxf {
        write::Format::Dxf
    } else {
        write::Format::Dwg
    };
    let bytes = std::panic::catch_unwind(|| write::build(&w.features, format, v, w.crs.as_ref()))
        .map_err(|_| "the writer failed on these features".to_string())??;
    let code = if w.crs.is_some() && v < behin_dwg::Version::R2010 {
        2
    } else {
        1
    };
    Ok((bytes, code))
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

    /// A directory of its own for each call: tests run in parallel.
    fn scratch(tag: &str) -> std::path::PathBuf {
        static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("dwg-gdal-{}-{n}-{tag}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn sample() -> Vec<write::WFeature> {
        use write::{Geom::*, WFeature};
        let f = |layer: &str, geoms| WFeature {
            layer: layer.into(),
            geoms,
            ..Default::default()
        };
        vec![
            f(
                "roads",
                vec![Line(vec![
                    [0.0, 0.0, 0.0],
                    [10.0, 0.0, 0.0],
                    [10.0, 5.0, 0.0],
                ])],
            ),
            f(
                "contours",
                vec![Line(vec![[0.0, 0.0, 3.0], [4.0, 4.0, 5.0]])],
            ),
            f(
                "lots",
                vec![Polygon(vec![
                    vec![
                        [0.0, 0.0, 0.0],
                        [20.0, 0.0, 0.0],
                        [20.0, 20.0, 0.0],
                        [0.0, 20.0, 0.0],
                        [0.0, 0.0, 0.0],
                    ],
                    vec![
                        [5.0, 5.0, 0.0],
                        [5.0, 10.0, 0.0],
                        [10.0, 10.0, 0.0],
                        [10.0, 5.0, 0.0],
                        [5.0, 5.0, 0.0],
                    ],
                ])],
            ),
            f("pts", vec![Point([7.0, 8.0, 9.0])]),
            write::WFeature {
                layer: "labels".into(),
                text: Some("Hello".into()),
                height: 2.5,
                rotation: 30.0,
                color: Some(0xFF8000),
                geoms: vec![Point([1.0, 2.0, 0.0])],
            },
        ]
    }

    fn round_trip(ext: &str, version: behin_dwg::Version) -> DwgDs {
        let dir =
            std::env::temp_dir().join(format!("dwg-gdal-{}-{ext}-{version:?}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(format!("out.{ext}"));
        let format = if ext == "dxf" {
            write::Format::Dxf
        } else {
            write::Format::Dwg
        };
        std::fs::write(
            &path,
            write::build(&sample(), format, version, None).unwrap(),
        )
        .unwrap();
        let ds = read(&path).unwrap();
        std::fs::remove_dir_all(&dir).ok();
        ds
    }

    fn check(ds: &DwgDs, version: behin_dwg::Version) {
        let kinds: Vec<(String, u32)> = ds
            .features
            .iter()
            .map(|f| {
                (
                    f.layer.to_string_lossy().into_owned(),
                    u32::from_le_bytes(f.wkb[1..5].try_into().unwrap()),
                )
            })
            .collect();
        let has = |l: &str, k: u32| kinds.contains(&(l.to_string(), k));
        assert!(has("roads", 1002), "{kinds:?}");
        assert!(has("contours", 1002), "{kinds:?}");
        assert!(has("lots", 1003), "{kinds:?}");
        assert!(has("pts", 1001), "{kinds:?}");
        let text = ds
            .features
            .iter()
            .find(|f| f.layer.to_str() == Ok("labels"))
            .expect("text");
        assert_eq!(
            text.text.as_ref().and_then(|t| t.to_str().ok()),
            Some("Hello")
        );
        assert_eq!(text.height, 2.5);
        if version >= behin_dwg::Version::R2004 {
            assert_eq!(text.color, 0xFF8000);
        } else {
            // No true colour before R2004: the nearest index (orange, 30).
            assert_eq!(
                text.color,
                behin_dwg::dxf::aci::rgb(write::nearest_aci(0xFF8000))
            );
        }
        // The 3D line keeps its heights.
        let c = ds
            .features
            .iter()
            .find(|f| f.layer.to_str() == Ok("contours"))
            .unwrap();
        let z = f64::from_le_bytes(c.wkb[9 + 16..9 + 24].try_into().unwrap());
        assert_eq!(z, 3.0);
    }

    #[test]
    fn written_dxf_reads_back() {
        check(
            &round_trip("dxf", behin_dwg::Version::R2000),
            behin_dwg::Version::R2000,
        );
        check(
            &round_trip("dxf", behin_dwg::Version::R2018),
            behin_dwg::Version::R2018,
        );
    }

    #[test]
    fn written_dwg_reads_back_in_every_version() {
        for v in [
            behin_dwg::Version::R2000,
            behin_dwg::Version::R2004,
            behin_dwg::Version::R2007,
            behin_dwg::Version::R2010,
            behin_dwg::Version::R2018,
        ] {
            check(&round_trip("dwg", v), v);
        }
    }

    fn utm39() -> write::Crs {
        write::Crs {
            epsg: 32639,
            name: "WGS 84 / UTM zone 39N".into(),
            geographic: false,
            units: 6,
        }
    }

    fn with_crs(ext: &str, version: behin_dwg::Version, crs: Option<&write::Crs>) -> DwgDs {
        let dir = scratch(ext);
        let path = dir.join(format!("out.{ext}"));
        let format = if ext == "dxf" {
            write::Format::Dxf
        } else {
            write::Format::Dwg
        };
        std::fs::write(
            &path,
            write::build(&sample(), format, version, crs).unwrap(),
        )
        .unwrap();
        let ds = read(&path).unwrap();
        std::fs::remove_dir_all(&dir).ok();
        ds
    }

    #[test]
    fn the_crs_survives_a_dwg_and_a_dxf() {
        let c = utm39();
        for v in [
            behin_dwg::Version::R2010,
            behin_dwg::Version::R2013,
            behin_dwg::Version::R2018,
        ] {
            for ext in ["dwg", "dxf"] {
                let ds = with_crs(ext, v, Some(&c));
                assert_eq!(ds.epsg, 32639, "{ext} {v:?}");
                // The drawing is still all there.
                check(&ds, v);
            }
        }
    }

    #[test]
    fn no_crs_reads_as_none_and_old_versions_drop_it() {
        assert_eq!(with_crs("dwg", behin_dwg::Version::R2018, None).epsg, 0);
        // GEODATA starts with R2010: the file is written, without it.
        assert_eq!(
            with_crs("dwg", behin_dwg::Version::R2007, Some(&utm39())).epsg,
            0
        );
    }

    #[test]
    fn a_long_crs_name_is_split_in_pieces_and_joined_again() {
        let c = write::Crs {
            name: "N".repeat(700),
            ..utm39()
        };
        assert_eq!(
            with_crs("dwg", behin_dwg::Version::R2018, Some(&c)).epsg,
            32639
        );
        assert_eq!(
            with_crs("dxf", behin_dwg::Version::R2018, Some(&c)).epsg,
            32639
        );
    }

    #[test]
    fn the_crs_survives_dwg_to_dxf_to_dwg_through_the_library() {
        let bytes = write::build(
            &sample(),
            write::Format::Dwg,
            behin_dwg::Version::R2018,
            Some(&utm39()),
        )
        .unwrap();
        let drawing = behin_dwg::Drawing::from_bytes(&bytes).unwrap();
        let (dxf, report) = behin_dwg::dxf::write::write(&drawing, &Default::default()).unwrap();
        assert!(
            report.skipped.iter().all(|(n, _)| n != "GEODATA"),
            "{:?}",
            report.skipped
        );
        let dir = scratch("conv");
        let path = dir.join("out.dxf");
        std::fs::write(&path, dxf).unwrap();
        assert_eq!(read(&path).unwrap().epsg, 32639);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn nan_points_are_dropped() {
        assert!(wkb_of(&Shape::Point([f64::NAN, 0.0]), None).is_none());
    }

    /// The writer as C drives it, with `sample()`'s features.
    fn sample_writer(crs: Option<write::Crs>) -> DwgWr {
        DwgWr {
            features: sample(),
            crs,
        }
    }

    /// `dwg_wr_finish_mem` into a Vec, releasing the buffer as C would.
    fn finish_mem(w: &DwgWr, dxf: bool, version: Option<&str>) -> (i32, Vec<u8>, String) {
        let version = version.map(|v| CString::new(v).unwrap());
        let mut out: *mut u8 = std::ptr::null_mut();
        let mut len = usize::MAX;
        let mut err = [0 as c_char; 256];
        // SAFETY: valid writer, out-pointers and error buffer.
        let code = unsafe {
            dwg_wr_finish_mem(
                w,
                i32::from(dxf),
                version.as_ref().map_or(std::ptr::null(), |v| v.as_ptr()),
                &mut out,
                &mut len,
                err.as_mut_ptr(),
                err.len(),
            )
        };
        let bytes = if out.is_null() {
            Vec::new()
        } else {
            // SAFETY: `len` bytes at `out`, from dwg_wr_finish_mem.
            let v = unsafe { std::slice::from_raw_parts(out, len) }.to_vec();
            // SAFETY: released once, with the length it was made with.
            unsafe { dwg_buf_free(out, len) };
            v
        };
        // SAFETY: set_error NUL-terminates within the buffer.
        let msg = unsafe { CStr::from_ptr(err.as_ptr()) }
            .to_string_lossy()
            .into_owned();
        (code, bytes, msg)
    }

    /// `dwg_ds_open_mem` on `bytes`: the dataset, or the error text.
    fn open_mem(bytes: &[u8]) -> Result<Box<DwgDs>, String> {
        let mut err = [0 as c_char; 256];
        // SAFETY: `bytes` is readable for its length; valid error buffer.
        let ds =
            unsafe { dwg_ds_open_mem(bytes.as_ptr(), bytes.len(), err.as_mut_ptr(), err.len()) };
        if ds.is_null() {
            // SAFETY: set_error NUL-terminates within the buffer.
            Err(unsafe { CStr::from_ptr(err.as_ptr()) }
                .to_string_lossy()
                .into_owned())
        } else {
            // SAFETY: a dataset from dwg_ds_open_mem, owned here from now on.
            Ok(unsafe { Box::from_raw(ds) })
        }
    }

    #[test]
    fn a_dwg_in_memory_reads_like_the_same_file_on_disk() {
        let v = behin_dwg::Version::R2018;
        let bytes = write::build(&sample(), write::Format::Dwg, v, None).unwrap();
        let dir = scratch("mem");
        let path = dir.join("out.dwg");
        std::fs::write(&path, &bytes).unwrap();
        let from_disk = read(&path).unwrap();
        std::fs::remove_dir_all(&dir).ok();

        let from_mem = open_mem(&bytes).unwrap();
        check(&from_mem, v);
        let summary = |d: &DwgDs| -> Vec<(u64, Vec<u8>)> {
            d.features
                .iter()
                .map(|f| (f.handle, f.wkb.clone()))
                .collect()
        };
        assert_eq!(summary(&from_mem), summary(&from_disk));
    }

    #[test]
    fn a_dxf_in_memory_reads_back() {
        let v = behin_dwg::Version::R2000;
        let bytes = write::build(&sample(), write::Format::Dxf, v, None).unwrap();
        check(&open_mem(&bytes).unwrap(), v);
    }

    #[test]
    fn opening_bytes_that_are_no_drawing_fails_with_a_reason() {
        let e = open_mem(b"this is not a drawing at all")
            .err()
            .expect("an error");
        assert!(!e.is_empty());
        let e = open_mem(b"").err().expect("an error for no bytes");
        assert!(!e.is_empty());
        // A DWG signature over garbage: the reader fails, it does not panic out.
        let mut fake = b"AC1032".to_vec();
        fake.extend(std::iter::repeat_n(0xA5, 4096));
        assert!(open_mem(&fake).is_err());
    }

    #[test]
    fn a_null_buffer_is_refused() {
        let mut err = [0 as c_char; 64];
        // SAFETY: null data is the case under test; valid error buffer.
        let ds = unsafe { dwg_ds_open_mem(std::ptr::null(), 10, err.as_mut_ptr(), err.len()) };
        assert!(ds.is_null());
        // SAFETY: as above.
        assert_eq!(
            unsafe { CStr::from_ptr(err.as_ptr()) }.to_str(),
            Ok("no data")
        );
    }

    #[test]
    fn finishing_into_memory_gives_the_file_dwg_or_dxf() {
        let w = sample_writer(None);
        for (dxf, version, v) in [
            (false, Some("R2018"), behin_dwg::Version::R2018),
            (false, None, behin_dwg::Version::R2000),
            (true, Some("R2010"), behin_dwg::Version::R2010),
        ] {
            let (code, bytes, msg) = finish_mem(&w, dxf, version);
            assert_eq!(code, 1, "{msg}");
            if dxf {
                assert!(behin_dwg::dxf::read::is_dxf(&bytes));
            } else {
                assert!(bytes.starts_with(b"AC10"));
            }
            check(&open_mem(&bytes).unwrap(), v);
        }
    }

    #[test]
    fn finishing_into_memory_matches_finishing_to_a_file() {
        let w = sample_writer(Some(utm39()));
        let (code, bytes, msg) = finish_mem(&w, false, Some("R2018"));
        assert_eq!(code, 1, "{msg}");
        let dir = scratch("same");
        let path = CString::new(dir.join("out.dwg").to_str().unwrap()).unwrap();
        let version = CString::new("R2018").unwrap();
        let mut err = [0 as c_char; 256];
        // SAFETY: valid writer, strings and error buffer.
        let r = unsafe {
            dwg_wr_finish(
                &w,
                path.as_ptr(),
                version.as_ptr(),
                err.as_mut_ptr(),
                err.len(),
            )
        };
        assert_eq!(r, 1);
        let on_disk = std::fs::read(dir.join("out.dwg")).unwrap();
        std::fs::remove_dir_all(&dir).ok();
        assert_eq!(bytes, on_disk);
        assert_eq!(open_mem(&bytes).unwrap().epsg, 32639);
    }

    #[test]
    fn finishing_into_memory_reports_a_crs_it_cannot_store_and_bad_versions() {
        let w = sample_writer(Some(utm39()));
        // No GEODATA before R2010: written, with result 2.
        let (code, bytes, _) = finish_mem(&w, false, Some("R2000"));
        assert_eq!(code, 2);
        assert!(bytes.starts_with(b"AC1015"));
        // An unknown version: nothing written, no buffer, a reason.
        let (code, bytes, msg) = finish_mem(&w, false, Some("R1999"));
        assert_eq!(code, 0);
        assert!(bytes.is_empty());
        assert!(msg.contains("R1999"), "{msg}");
    }

    #[test]
    fn finishing_into_memory_refuses_missing_pointers() {
        let w = sample_writer(None);
        let mut len = 0usize;
        let mut err = [0 as c_char; 64];
        // SAFETY: a null `out` is the case under test.
        let r = unsafe {
            dwg_wr_finish_mem(
                &w,
                0,
                std::ptr::null(),
                std::ptr::null_mut(),
                &mut len,
                err.as_mut_ptr(),
                err.len(),
            )
        };
        assert_eq!(r, 0);
        let mut out: *mut u8 = std::ptr::dangling_mut();
        // SAFETY: a null writer is the case under test; `out` is reset to null.
        let r = unsafe {
            dwg_wr_finish_mem(
                std::ptr::null(),
                0,
                std::ptr::null(),
                &mut out,
                &mut len,
                err.as_mut_ptr(),
                err.len(),
            )
        };
        assert_eq!(r, 0);
        assert!(out.is_null());
        // SAFETY: null is allowed.
        unsafe { dwg_buf_free(std::ptr::null_mut(), 0) };
    }
}
