//! A reader for ACIS / ASM modeller data (the body of REGION, 3DSOLID and
//! BODY): the binary `SAB` form (R2007+ files, and the AcDs section of
//! R2013+) and the `SAT` text form (older files), as far as the edges of the
//! boundary representation go. [`wires`] returns them as 3D polylines, which
//! is what a wireframe view needs.
//!
//! Only what that takes is interpreted: records are kept as a name and a
//! list of [`Tok`]s, and the few record kinds the wires depend on (edge,
//! vertex, point, transform, the curve kinds) are picked apart by position.

use crate::error::{Error, Result};

/// One value of a record.
#[derive(Debug, Clone, PartialEq)]
pub enum Tok {
    /// Integer.
    Int(i64),
    /// Floating-point number.
    Real(f64),
    /// String.
    Str(String),
    /// Boolean.
    Bool(bool),
    /// A reference to another record by index (-1: none).
    Ptr(i64),
    /// A position or direction (SAB keeps these together).
    Vec3([f64; 3]),
    /// Start of a nested sub-type block (SAB).
    SubStart,
    /// End of a nested sub-type block (SAB).
    SubEnd,
}

/// One record of the model: a name and its values.
#[derive(Debug, Clone, PartialEq)]
pub struct Rec {
    /// For example `edge`, `ellipse-curve`.
    pub name: String,
    /// The record's values in file order.
    pub toks: Vec<Tok>,
}

impl Rec {
    fn ptrs(&self) -> Vec<i64> {
        self.toks
            .iter()
            .filter_map(|t| match t {
                Tok::Ptr(p) => Some(*p),
                _ => None,
            })
            .collect()
    }

    /// The numbers after the record's id (its first integer), vectors
    /// flattened. A SAT file writes whole-valued reals without a decimal
    /// point, so integers count too.
    fn reals(&self) -> Vec<f64> {
        let mut out = Vec::new();
        let mut skipped_id = false;
        for t in &self.toks {
            match t {
                Tok::Int(i) => {
                    if skipped_id {
                        out.push(*i as f64);
                    }
                    skipped_id = true;
                }
                Tok::Real(r) => out.push(*r),
                Tok::Vec3(v) => out.extend_from_slice(v),
                _ => {}
            }
        }
        out
    }
}

/// Object types whose geometry is a boundary representation in ACIS data.
pub fn is_modeller_type(name: &str) -> bool {
    matches!(
        name,
        "3DSOLID"
            | "REGION"
            | "BODY"
            | "SURFACE"
            | "EXTRUDEDSURFACE"
            | "LOFTEDSURFACE"
            | "REVOLVEDSURFACE"
            | "SWEPTSURFACE"
            | "PLANESURFACE"
            | "NURBSURFACE"
    )
}

/// Parse a SAB or SAT stream into its records (the index of a record is the
/// position in the result).
pub fn parse(data: &[u8]) -> Result<Vec<Rec>> {
    if data.starts_with(b"ACIS BinaryFile") || data.starts_with(b"ASM BinaryFile") {
        parse_sab(data)
    } else {
        parse_sat(data)
    }
}

fn bad(detail: impl Into<String>) -> Error {
    Error::invalid("ACIS data", detail.into())
}

struct Cur<'a> {
    d: &'a [u8],
    p: usize,
}

impl Cur<'_> {
    fn take(&mut self, n: usize) -> Result<&[u8]> {
        let s = self
            .d
            .get(self.p..self.p + n)
            .ok_or_else(|| bad("unexpected end of data"))?;
        self.p += n;
        Ok(s)
    }
    fn u8(&mut self) -> Result<u8> {
        Ok(self.take(1)?[0])
    }
    fn i32(&mut self) -> Result<i32> {
        Ok(i32::from_le_bytes(self.take(4)?.try_into().expect("4")))
    }
    fn f64(&mut self) -> Result<f64> {
        Ok(f64::from_le_bytes(self.take(8)?.try_into().expect("8")))
    }
    fn str(&mut self, n: usize) -> Result<String> {
        Ok(String::from_utf8_lossy(self.take(n)?).into_owned())
    }
    fn vec3(&mut self) -> Result<[f64; 3]> {
        Ok([self.f64()?, self.f64()?, self.f64()?])
    }
}

fn parse_sab(data: &[u8]) -> Result<Vec<Rec>> {
    let mut c = Cur { d: data, p: 15 };
    // version, record count, entity count, flags.
    for _ in 0..4 {
        c.i32()?;
    }
    let mut recs: Vec<Rec> = Vec::new();
    // `None` between records.
    let mut cur: Option<Rec> = None;
    let mut name_parts: Vec<String> = Vec::new();
    while c.p < data.len() {
        let tag = c.u8()?;
        match tag {
            // Entity type names: pieces of a record's name ("plane",
            // "surface"), or a name used as a value inside a record.
            0x0D | 0x0E => {
                let n = c.u8()? as usize;
                let s = c.str(n)?;
                match &mut cur {
                    Some(r) => r.toks.push(Tok::Str(s)),
                    None => {
                        if tag == 0x0D {
                            name_parts.push(s);
                            cur = Some(Rec {
                                name: name_parts.join("-"),
                                toks: Vec::new(),
                            });
                            name_parts.clear();
                        } else {
                            name_parts.push(s);
                        }
                    }
                }
            }
            0x11 => {
                if let Some(r) = cur.take() {
                    recs.push(r);
                }
            }
            _ => {
                let tok = match tag {
                    0x01 | 0x02 => Tok::Int(c.u8()? as i64),
                    0x03 => Tok::Int(i16::from_le_bytes(c.take(2)?.try_into().expect("2")) as i64),
                    0x04 | 0x15 | 0x16 => Tok::Int(c.i32()? as i64),
                    // A 64-bit integer (newer modellers).
                    0x17 => Tok::Int(i64::from_le_bytes(c.take(8)?.try_into().expect("8"))),
                    0x05 => Tok::Real(f32::from_le_bytes(c.take(4)?.try_into().expect("4")) as f64),
                    0x06 => Tok::Real(c.f64()?),
                    0x07 => {
                        let n = c.u8()? as usize;
                        Tok::Str(c.str(n)?)
                    }
                    0x08 => {
                        let n = u16::from_le_bytes(c.take(2)?.try_into().expect("2")) as usize;
                        Tok::Str(c.str(n)?)
                    }
                    0x09 | 0x12 => {
                        let n = c.i32()?.max(0) as usize;
                        Tok::Str(c.str(n)?)
                    }
                    0x0A => Tok::Bool(true),
                    0x0B => Tok::Bool(false),
                    0x0C => Tok::Ptr(c.i32()? as i64),
                    0x0F => Tok::SubStart,
                    0x10 => Tok::SubEnd,
                    0x13 | 0x14 => Tok::Vec3(c.vec3()?),
                    t => return Err(bad(format!("unknown SAB tag {t:#x} at {}", c.p - 1))),
                };
                // Header values before the first record are dropped.
                if let Some(r) = &mut cur {
                    r.toks.push(tok);
                }
            }
        }
    }
    Ok(recs)
}

/// The SAT text, as read from a DWG: version 1 blocks hold it with every
/// character above space mirrored (`159 - c`).
pub fn decode_sat_blocks(blocks: &[Vec<u8>]) -> Vec<u8> {
    let mut out = Vec::new();
    for b in blocks {
        out.extend(
            b.iter()
                .map(|&c| if c > 32 { 159u8.wrapping_sub(c) } else { c }),
        );
    }
    out
}

fn parse_sat(data: &[u8]) -> Result<Vec<Rec>> {
    let text = String::from_utf8_lossy(data);
    let mut it = text.split_whitespace().peekable();
    // Header: version, record count, entity count, flags; then three
    // length-prefixed strings; then two reals ("units", tolerances).
    let version = it
        .next()
        .and_then(|t| t.parse::<i64>().ok())
        .ok_or_else(|| bad("not an ACIS file"))?;
    let old = version < 700;
    for _ in 0..3 {
        it.next();
    }
    for _ in 0..3 {
        // `@16 Autodesk AutoCAD`: the length counts characters, which can
        // span several whitespace-separated words.
        let Some(t) = it.next() else {
            return Err(bad("truncated header"));
        };
        // ACIS 4 writes the length without the `@`.
        let n: usize = t
            .strip_prefix('@')
            .unwrap_or(t)
            .parse()
            .ok()
            .ok_or_else(|| bad("bad header string"))?;
        let mut got = 0usize;
        while got < n {
            match it.next() {
                Some(w) => got += w.len() + usize::from(got > 0),
                None => break,
            }
        }
    }
    // The reals of units and resolutions (two or three), and the first
    // record's index: all numbers, up to the first record name.
    while it.peek().is_some_and(|t| t.parse::<f64>().is_ok()) {
        it.next();
    }
    let mut recs = Vec::new();
    let mut cur: Option<Rec> = None;
    while let Some(t) = it.next() {
        if t == "#" {
            if let Some(r) = cur.take() {
                recs.push(r);
            }
            continue;
        }
        if t == "End-of-ACIS-data" || t == "End-of-ASM-data" {
            break;
        }
        match &mut cur {
            None => {
                // A record starts with an optional `-n` index, then its name.
                if t.starts_with('-') && t[1..].chars().all(|c| c.is_ascii_digit()) {
                    continue;
                }
                cur = Some(Rec {
                    name: t.to_string(),
                    toks: Vec::new(),
                });
            }
            Some(r) => {
                let tok = if let Some(p) = t.strip_prefix('$') {
                    Tok::Ptr(p.parse().unwrap_or(-1))
                } else if t == "{" {
                    Tok::SubStart
                } else if t == "}" {
                    Tok::SubEnd
                } else if let Some(n) = t.strip_prefix('@').and_then(|n| n.parse::<usize>().ok()) {
                    // `@7 unknown`
                    let s = it.next().unwrap_or("").to_string();
                    let _ = n;
                    Tok::Str(s)
                } else if let Ok(i) = t.parse::<i64>() {
                    Tok::Int(i)
                } else if let Ok(f) = t.parse::<f64>() {
                    Tok::Real(f)
                } else {
                    Tok::Str(t.to_string())
                };
                r.toks.push(tok);
            }
        }
    }
    // ACIS 4 geometry has no id integer after its attribute pointer, which
    // `Rec::reals` skips: put one in.
    if old {
        for r in &mut recs {
            if (r.name.ends_with("-surface") || r.name.ends_with("-curve") || r.name == "point")
                && matches!(r.toks.first(), Some(Tok::Ptr(_)))
            {
                r.toks.insert(1, Tok::Int(-1));
            }
        }
    }
    Ok(recs)
}

// ---------------------------------------------------------------------------
// Wires

/// A point or vector.
pub type V3 = [f64; 3];

fn cross(a: V3, b: V3) -> V3 {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

/// The body's transform: rows of the rotation, translation, scale.
#[derive(Clone, Copy)]
struct Xf {
    r: [V3; 3],
    t: V3,
    s: f64,
}

impl Xf {
    /// A direction (or a vector): turned and scaled, not moved.
    fn apply_dir(&self, d: V3) -> V3 {
        std::array::from_fn(|k| {
            (d[0] * self.r[0][k] + d[1] * self.r[1][k] + d[2] * self.r[2][k]) * self.s
        })
    }

    fn apply(&self, p: V3) -> V3 {
        let mut o = [0.0; 3];
        for (k, ok) in o.iter_mut().enumerate() {
            *ok = (p[0] * self.r[0][k] + p[1] * self.r[1][k] + p[2] * self.r[2][k]) * self.s
                + self.t[k];
        }
        o
    }
}

fn rec_at(recs: &[Rec], i: i64) -> Option<&Rec> {
    usize::try_from(i).ok().and_then(|i| recs.get(i))
}

fn point_of(recs: &[Rec], vertex: i64) -> Option<V3> {
    let v = rec_at(recs, vertex)?;
    if !matches!(v.name.as_str(), "vertex" | "tvertex-vertex") {
        return None;
    }
    // The point is the last pointer of a vertex.
    let p = rec_at(recs, *v.ptrs().last()?)?;
    if p.name != "point" {
        return None;
    }
    let r = p.reals();
    (r.len() >= 3).then(|| [r[0], r[1], r[2]])
}

/// A NURBS curve found in an `intcurve-curve` record.
struct Nurbs {
    degree: usize,
    knots: Vec<f64>,
    ctrl: Vec<[f64; 4]>,
}

fn find_nurbs(r: &Rec) -> Option<Nurbs> {
    // `nubs|nurbs <degree> <closure> <distinct knots>`, then that many
    // (value, multiplicity) pairs, then the control points: three reals
    // each, four (with the weight) for `nurbs`. ACIS leaves one repeat off
    // each end of the knot vector.
    let toks = &r.toks;
    // The surface's own spline, not one of a curve nested in its definition
    // (a `cyl_spl_sur` holds its profile curve's `nubs` before its own): the
    // one at the shallowest level of braces, the first of those.
    let mut depth = 0i32;
    let mut best: Option<(i32, usize)> = None;
    for (i, t) in toks.iter().enumerate() {
        match t {
            Tok::SubStart => depth += 1,
            Tok::SubEnd => depth -= 1,
            Tok::Str(s) if (s == "nurbs" || s == "nubs") && best.is_none_or(|(d, _)| depth < d) => {
                best = Some((depth, i));
            }
            _ => {}
        }
    }
    let at = best?.1;
    let rational = matches!(&toks[at], Tok::Str(s) if s == "nurbs");
    let mut it = toks[at + 1..].iter();
    let int = |t: Option<&Tok>| -> Option<i64> {
        match t? {
            Tok::Int(i) => Some(*i),
            _ => None,
        }
    };
    let num = |t: Option<&Tok>| -> Option<f64> {
        match t? {
            Tok::Int(i) => Some(*i as f64),
            Tok::Real(r) => Some(*r),
            _ => None,
        }
    };
    let degree = int(it.next())? as usize;
    match it.next()? {
        Tok::Str(_) | Tok::Int(_) => {}
        _ => return None,
    }
    let n_distinct = int(it.next())? as usize;
    if degree == 0 || degree > 25 || !(2..=1_000_000).contains(&n_distinct) {
        return None;
    }
    let mut knots = Vec::new();
    for _ in 0..n_distinct {
        let v = num(it.next())?;
        let m = int(it.next())? as usize;
        if m == 0 || m > 64 {
            return None;
        }
        knots.extend(std::iter::repeat_n(v, m));
    }
    let (first, last) = (*knots.first()?, *knots.last()?);
    knots.insert(0, first);
    knots.push(last);
    let mut rest: Vec<f64> = Vec::new();
    for t in it {
        match t {
            Tok::Vec3(v) => rest.extend_from_slice(v),
            Tok::Real(r) => rest.push(*r),
            _ => break,
        }
    }
    let stride = if rational { 4 } else { 3 };
    let n_ctrl = knots.len().checked_sub(degree + 1)?;
    if n_ctrl < degree + 1 || rest.len() < n_ctrl * stride {
        return None;
    }
    let ctrl = (0..n_ctrl)
        .map(|k| {
            let o = k * stride;
            [
                rest[o],
                rest[o + 1],
                rest[o + 2],
                if rational { rest[o + 3] } else { 1.0 },
            ]
        })
        .collect();
    Some(Nurbs {
        degree,
        knots,
        ctrl,
    })
}

/// A NURBS surface: the approximating surface of a `spline-surface` record
/// (a loft, a blend, a sweep ...), in world coordinates. The control grid
/// runs along u first.
#[derive(Debug, Clone, PartialEq)]
pub struct NurbsSurface {
    degree: [usize; 2],
    knots: [Vec<f64>; 2],
    n: [usize; 2],
    ctrl: Vec<[f64; 4]>,
    /// Whether the surface closes on itself along u or v.
    pub periodic: [bool; 2],
}

/// A `sweep_spl_sur`: an elliptical profile swept along a path curve (a
/// pipe). The profile is carried along the path by the smallest turn that
/// keeps it facing along the path, and the surface is built as a NURBS: the
/// profile's nine control points of its rational quadratic form, placed at
/// each control point of the path in the frame there.
fn find_sweep_surface(r: &Rec) -> Option<NurbsSurface> {
    let toks = &r.toks;
    let at = toks
        .iter()
        .position(|t| matches!(t, Tok::Str(s) if s == "ellipse"))?;
    let vec3 = |t: &Tok| match t {
        Tok::Vec3(v) => Some(*v),
        _ => None,
    };
    let centre = vec3(toks.get(at + 1)?)?;
    let normal = unit(vec3(toks.get(at + 2)?)?);
    let major = vec3(toks.get(at + 3)?)?;
    let ratio = match toks.get(at + 4)? {
        Tok::Real(x) => *x,
        Tok::Int(i) => *i as f64,
        _ => return None,
    };
    let path = find_nurbs(r)?;
    let (pv, n) = (path.degree, path.ctrl.len());
    if n < pv + 1 || path.knots.len() != n + pv + 1 {
        return None;
    }
    let minor = [
        (normal[1] * major[2] - normal[2] * major[1]) * ratio,
        (normal[2] * major[0] - normal[0] * major[2]) * ratio,
        (normal[0] * major[1] - normal[1] * major[0]) * ratio,
    ];
    // Tangents at the Greville abscissae of the path's control points.
    let (lo, hi) = path.range();
    let h = (hi - lo) * 1e-5;
    let tangent = |t: f64| -> V3 {
        let a = path.eval((t - h).max(lo));
        let b = path.eval((t + h).min(hi));
        unit([b[0] - a[0], b[1] - a[1], b[2] - a[2]])
    };
    let greville = |k: usize| -> f64 { path.knots[k + 1..=k + pv].iter().sum::<f64>() / pv as f64 };
    // The turn that takes unit `a` to unit `b`, applied to `v`.
    let turn = |a: V3, b: V3, v: V3| -> V3 {
        let ax = cross(a, b);
        let s = (ax[0] * ax[0] + ax[1] * ax[1] + ax[2] * ax[2]).sqrt();
        let c = a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
        if s < 1e-12 {
            return v;
        }
        let k = [ax[0] / s, ax[1] / s, ax[2] / s];
        let kv = cross(k, v);
        let kd = k[0] * v[0] + k[1] * v[1] + k[2] * v[2];
        std::array::from_fn(|i| v[i] * c + kv[i] * s + k[i] * kd * (1.0 - c))
    };
    let p0 = path.ctrl[0];
    let mut frame = (
        major,
        minor,
        [centre[0] - p0[0], centre[1] - p0[1], centre[2] - p0[2]],
    );
    let mut prev = tangent(greville(0));
    let w = std::f64::consts::FRAC_1_SQRT_2;
    let ring: [(f64, f64, f64); 9] = [
        (1.0, 0.0, 1.0),
        (1.0, 1.0, w),
        (0.0, 1.0, 1.0),
        (-1.0, 1.0, w),
        (-1.0, 0.0, 1.0),
        (-1.0, -1.0, w),
        (0.0, -1.0, 1.0),
        (1.0, -1.0, w),
        (1.0, 0.0, 1.0),
    ];
    let mut ctrl: Vec<[f64; 4]> = Vec::with_capacity(9 * n);
    for (k, &pk) in path.ctrl.iter().enumerate().take(n) {
        let t = tangent(greville(k));
        if k > 0 {
            frame = (
                turn(prev, t, frame.0),
                turn(prev, t, frame.1),
                turn(prev, t, frame.2),
            );
            prev = t;
        }
        for &(a, b, wr) in &ring {
            ctrl.push([
                pk[0] + frame.2[0] + a * frame.0[0] + b * frame.1[0],
                pk[1] + frame.2[1] + a * frame.0[1] + b * frame.1[1],
                pk[2] + frame.2[2] + a * frame.0[2] + b * frame.1[2],
                pk[3] * wr,
            ]);
        }
    }
    Some(NurbsSurface {
        degree: [2, pv],
        knots: [
            vec![0.0, 0.0, 0.0, 1.0, 1.0, 2.0, 2.0, 3.0, 3.0, 4.0, 4.0, 4.0],
            path.knots.clone(),
        ],
        n: [9, n],
        ctrl,
        periodic: [true, false],
    })
}

/// A `cyl_spl_sur`: its profile curve (a `nubs` of the `intcurve` it holds)
/// extruded along a direction. The surface has no stored approximation, so
/// it is built as a NURBS of the curve's control points at the two ends of
/// the extent `loops` span along the direction (the file's own range is in
/// units of the direction vector, which also scales it). The record is in the
/// body's coordinates: `place` and `dir` take a point and a direction to the
/// world, where `loops` are.
fn find_cyl_surface(
    r: &Rec,
    loops: &[Vec<V3>],
    place: &dyn Fn(V3) -> V3,
    dir: &dyn Fn(V3) -> V3,
) -> Option<NurbsSurface> {
    let toks = &r.toks;
    let at = toks
        .iter()
        .position(|t| matches!(t, Tok::Str(s) if s.ends_with("_spl_sur")))?;
    if !matches!(&toks[at], Tok::Str(s) if s == "cyl_spl_sur") {
        return None;
    }
    // The direction: the first vector at the level of the surface's own
    // fields, after its curve.
    let mut depth = 0i32;
    let mut d = None;
    for t in &toks[at..] {
        match t {
            Tok::SubStart => depth += 1,
            Tok::SubEnd => depth -= 1,
            Tok::Vec3(v) if depth == 0 => {
                d = Some(*v);
                break;
            }
            _ => {}
        }
    }
    let d = dir(d?);
    let dd = d[0] * d[0] + d[1] * d[1] + d[2] * d[2];
    if dd <= 0.0 {
        return None;
    }
    let curve = find_nurbs(&Rec {
        toks: toks[at..].to_vec(),
        ..r.clone()
    })?;
    let curve = Nurbs {
        ctrl: curve
            .ctrl
            .iter()
            .map(|c| {
                let q = place([c[0], c[1], c[2]]);
                [q[0], q[1], q[2], c[3]]
            })
            .collect(),
        ..curve
    };
    let p0 = curve.ctrl[0];
    let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
    for p in loops.iter().flatten() {
        let v = ((p[0] - p0[0]) * d[0] + (p[1] - p0[1]) * d[1] + (p[2] - p0[2]) * d[2]) / dd;
        lo = lo.min(v);
        hi = hi.max(v);
    }
    if !lo.is_finite() || hi - lo < 1e-12 {
        return None;
    }
    let pad = (hi - lo) * 0.01;
    let (lo, hi) = (lo - pad, hi + pad);
    let n = curve.ctrl.len();
    let mut ctrl = Vec::with_capacity(2 * n);
    for v in [lo, hi] {
        for c in &curve.ctrl {
            ctrl.push([c[0] + v * d[0], c[1] + v * d[1], c[2] + v * d[2], c[3]]);
        }
    }
    Some(NurbsSurface {
        degree: [curve.degree, 1],
        knots: [curve.knots.clone(), vec![0.0, 0.0, 1.0, 1.0]],
        n: [n, 2],
        ctrl,
        periodic: [false, false],
    })
}

/// A `rot_spl_sur`: its profile curve (the `nubs` of the `intcurve` it holds)
/// turned about an axis, built exactly as a NURBS: each control point of the
/// profile becomes the nine control points of its rational circle. The
/// surface also carries an approximation over part of the profile only
/// (`find_spline_surface` reads that one), and a face beyond it would be
/// clamped. In the body's coordinates; `place` and `dir` take a point and a
/// direction to the world, which the surface is built in.
fn find_rot_surface(
    r: &Rec,
    place: &dyn Fn(V3) -> V3,
    dir: &dyn Fn(V3) -> V3,
) -> Option<NurbsSurface> {
    let toks = &r.toks;
    let at = toks
        .iter()
        .position(|t| matches!(t, Tok::Str(s) if s.ends_with("_spl_sur")))?;
    if !matches!(&toks[at], Tok::Str(s) if s == "rot_spl_sur") {
        return None;
    }
    // The root and the axis: the first two vectors at the level of the
    // surface's own fields, which end its curve's part of the record.
    let mut depth = 0i32;
    let (mut vecs, mut end) = (Vec::new(), None);
    for (i, t) in toks[at..].iter().enumerate() {
        match t {
            Tok::SubStart => depth += 1,
            Tok::SubEnd => depth -= 1,
            Tok::Vec3(v) if depth == 0 => {
                end.get_or_insert(at + i);
                vecs.push(*v);
                if vecs.len() == 2 {
                    break;
                }
            }
            _ => {}
        }
    }
    let [origin, axis] = vecs[..] else {
        return None;
    };
    let profile = find_nurbs(&Rec {
        toks: toks[at..end?].to_vec(),
        ..r.clone()
    })?;
    let (o, a) = (place(origin), unit(dir(axis)));
    let rel = |c: &[f64; 4]| {
        let q = place([c[0], c[1], c[2]]);
        [q[0] - o[0], q[1] - o[1], q[2] - o[2]]
    };
    let radial = |v: V3| {
        let h = v[0] * a[0] + v[1] * a[1] + v[2] * a[2];
        [v[0] - h * a[0], v[1] - h * a[1], v[2] - h * a[2]]
    };
    // The direction the profile lies in from the axis (it is planar there).
    let far = profile.ctrl.iter().map(|c| radial(rel(c))).max_by(|x, y| {
        (x[0] * x[0] + x[1] * x[1] + x[2] * x[2])
            .total_cmp(&(y[0] * y[0] + y[1] * y[1] + y[2] * y[2]))
    })?;
    let e1 = unit(far);
    if e1.iter().all(|x| *x == 0.0) {
        return None;
    }
    let e2 = cross(a, e1);
    let w = std::f64::consts::FRAC_1_SQRT_2;
    let ring: [(f64, f64, f64); 9] = [
        (1.0, 0.0, 1.0),
        (1.0, 1.0, w),
        (0.0, 1.0, 1.0),
        (-1.0, 1.0, w),
        (-1.0, 0.0, 1.0),
        (-1.0, -1.0, w),
        (0.0, -1.0, 1.0),
        (1.0, -1.0, w),
        (1.0, 0.0, 1.0),
    ];
    // The profile along u and the turn along v, as the file's own surface
    // has them.
    let n = profile.ctrl.len();
    let mut ctrl = vec![[0.0; 4]; 9 * n];
    for (i, c) in profile.ctrl.iter().enumerate() {
        let v = rel(c);
        let h = v[0] * a[0] + v[1] * a[1] + v[2] * a[2];
        let rad = v[0] * e1[0] + v[1] * e1[1] + v[2] * e1[2];
        for (j, &(x, y, wr)) in ring.iter().enumerate() {
            ctrl[j * n + i] = [
                o[0] + h * a[0] + rad * (x * e1[0] + y * e2[0]),
                o[1] + h * a[1] + rad * (x * e1[1] + y * e2[1]),
                o[2] + h * a[2] + rad * (x * e1[2] + y * e2[2]),
                c[3] * wr,
            ];
        }
    }
    Some(NurbsSurface {
        degree: [profile.degree, 2],
        knots: [
            profile.knots.clone(),
            vec![0.0, 0.0, 0.0, 1.0, 1.0, 2.0, 2.0, 3.0, 3.0, 4.0, 4.0, 4.0],
        ],
        n: [n, 9],
        ctrl,
        periodic: [false, true],
    })
}

/// A support surface of a rolling-ball blend: where a point nearest to it
/// touches it.
enum Support {
    Plane {
        origin: V3,
        normal: V3,
    },
    /// `slope` is the change of radius per unit along the axis.
    Cone {
        center: V3,
        axis: V3,
        radius: f64,
        slope: f64,
    },
}

impl Support {
    fn nearest(&self, c: V3) -> V3 {
        let sub = |a: V3, b: V3| [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
        let dot = |a: V3, b: V3| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
        match *self {
            Support::Plane { origin, normal } => {
                let d = dot(sub(c, origin), normal);
                [
                    c[0] - d * normal[0],
                    c[1] - d * normal[1],
                    c[2] - d * normal[2],
                ]
            }
            Support::Cone {
                center,
                axis,
                radius,
                slope,
            } => {
                let rel = sub(c, center);
                let h = dot(rel, axis);
                let rad = sub(rel, [h * axis[0], h * axis[1], h * axis[2]]);
                let rl = dot(rad, rad).sqrt();
                let e = if rl > 1e-12 {
                    [rad[0] / rl, rad[1] / rl, rad[2] / rl]
                } else {
                    return c;
                };
                // The meridian line radius = radius + slope * h, and the
                // point (h, rl) projected on it.
                let n2 = 1.0 + slope * slope;
                let t = (h + slope * (rl - radius)) / n2;
                let r = radius + slope * t;
                [
                    center[0] + t * axis[0] + r * e[0],
                    center[1] + t * axis[1] + r * e[1],
                    center[2] + t * axis[2] + r * e[2],
                ]
            }
        }
    }
}

/// An `rb_blend_spl_sur`: a ball rolling between two support surfaces. The
/// record holds the supports and the curve of the ball's centre; the surface
/// is the arc of the ball's circle between its two contact points, along that
/// curve. Built as a NURBS: piecewise linear along the curve, sampled finely,
/// with each section a rational quadratic arc. Only a plane or a cone (a
/// cylinder) is read as a support. In the body's coordinates; `place` and
/// `dir` take a point and a direction to the world, which the surface is
/// built in.
fn find_blend_surface(
    r: &Rec,
    place: &dyn Fn(V3) -> V3,
    dir: &dyn Fn(V3) -> V3,
) -> Option<NurbsSurface> {
    let toks = &r.toks;
    let at = toks
        .iter()
        .position(|t| matches!(t, Tok::Str(s) if s.ends_with("_spl_sur")))?;
    if !matches!(&toks[at], Tok::Str(s) if s == "rb_blend_spl_sur") {
        return None;
    }
    // The supports, in the order the record gives them.
    let mut supports = Vec::new();
    for (i, t) in toks[at..].iter().enumerate() {
        if !matches!(t, Tok::Str(s) if s == "blend_support_surface") {
            continue;
        }
        let rest = &toks[at + i + 2..];
        let vecs: Vec<V3> = rest
            .iter()
            .take(12)
            .map_while(|t| match t {
                Tok::Vec3(v) => Some(*v),
                _ => None,
            })
            .collect();
        let reals: Vec<f64> = rest
            .iter()
            .skip(vecs.len())
            .take(8)
            .filter_map(|t| match t {
                Tok::Real(x) => Some(*x),
                _ => None,
            })
            .collect();
        match toks.get(at + i + 1) {
            Some(Tok::Str(s)) if s == "plane" && vecs.len() >= 2 => supports.push(Support::Plane {
                origin: place(vecs[0]),
                normal: unit(dir(vecs[1])),
            }),
            // The reals: the ratio, then sin and cos of the half angle.
            Some(Tok::Str(s)) if s == "cone" && vecs.len() >= 3 && reals.len() >= 3 => {
                let (ratio, sin, cos) = (reals[0], reals[1], reals[2]);
                if (ratio - 1.0).abs() > 1e-9 || cos.abs() < 1e-9 {
                    return None;
                }
                let major = dir(vecs[2]);
                supports.push(Support::Cone {
                    center: place(vecs[0]),
                    axis: unit(dir(vecs[1])),
                    radius: (major[0] * major[0] + major[1] * major[1] + major[2] * major[2])
                        .sqrt(),
                    slope: sin / cos,
                });
            }
            _ => return None,
        }
        if supports.len() == 2 {
            break;
        }
    }
    if supports.len() != 2 {
        return None;
    }
    // The centre curve: the `nubs` of the `off_int_cur` that follows, up to
    // the end of that curve.
    let from = at
        + toks[at..]
            .iter()
            .position(|t| matches!(t, Tok::Str(s) if s == "off_int_cur"))?;
    let mut depth = 0i32;
    let mut to = toks.len();
    for (i, t) in toks[from..].iter().enumerate() {
        match t {
            Tok::SubStart => depth += 1,
            Tok::SubEnd => {
                depth -= 1;
                if depth < 0 {
                    to = from + i;
                    break;
                }
            }
            _ => {}
        }
    }
    let spine = find_nurbs(&Rec {
        toks: toks[from..to].to_vec(),
        ..r.clone()
    })?;
    let n = spine.ctrl.len();
    let curve = NurbsSurface {
        degree: [spine.degree, 1],
        knots: [spine.knots.clone(), vec![0.0, 0.0, 1.0, 1.0]],
        n: [n, 2],
        ctrl: spine
            .ctrl
            .iter()
            .chain(spine.ctrl.iter())
            .map(|c| {
                let q = place([c[0], c[1], c[2]]);
                [q[0], q[1], q[2], c[3]]
            })
            .collect(),
        periodic: [false, false],
    };
    let (t0, t1) = curve.range(0);
    if t1 <= t0 {
        return None;
    }
    let spans = curve.spans(0);
    let steps = (spans * 8).clamp(64, 1024);
    let sub = |a: V3, b: V3| [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
    let len = |a: V3| (a[0] * a[0] + a[1] * a[1] + a[2] * a[2]).sqrt();
    let mut ctrl = vec![[0.0; 4]; 3 * (steps + 1)];
    for i in 0..=steps {
        let c = curve.eval(t0 + (t1 - t0) * i as f64 / steps as f64, 0.0);
        let (p1, p2) = (supports[0].nearest(c), supports[1].nearest(c));
        let (a, b) = (sub(p1, c), sub(p2, c));
        let (ra, rb) = (len(a), len(b));
        if ra < 1e-12 || rb < 1e-12 {
            return None;
        }
        let r = 0.5 * (ra + rb);
        let m = [
            a[0] / ra + b[0] / rb,
            a[1] / ra + b[1] / rb,
            a[2] / ra + b[2] / rb,
        ];
        let ml = len(m);
        // Half the angle between the contact points; a ball that touches
        // on opposite sides has no short arc to take.
        let cos_half = ml / 2.0;
        if cos_half < 0.05 {
            return None;
        }
        let k = r / cos_half / ml;
        let mid = [c[0] + m[0] * k, c[1] + m[1] * k, c[2] + m[2] * k];
        let w = cos_half;
        for (j, (q, wt)) in [(p1, 1.0), (mid, w), (p2, 1.0)].into_iter().enumerate() {
            ctrl[j * (steps + 1) + i] = [q[0], q[1], q[2], wt];
        }
    }
    let mut ku = vec![0.0];
    ku.extend((0..=steps).map(|i| i as f64 / steps as f64));
    ku.push(1.0);
    Some(NurbsSurface {
        degree: [1, 2],
        knots: [ku, vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0]],
        n: [steps + 1, 3],
        ctrl,
        periodic: [false, false],
    })
}

/// A fast hasher for keys of a few words (rounded points): SipHash, the
/// standard one, was a twentieth of a heavy model's tessellation. Keys come
/// from the model's own points, not from anyone choosing collisions.
#[derive(Default, Clone, Copy)]
struct Fx(u64);

impl std::hash::Hasher for Fx {
    fn finish(&self) -> u64 {
        self.0
    }
    // An array of integers comes here as its bytes: taken a word at a time,
    // a `[i64; 3]` key is three rounds instead of twenty-four.
    fn write(&mut self, bytes: &[u8]) {
        let (words, rest) = bytes.as_chunks::<8>();
        for w in words {
            self.write_u64(u64::from_ne_bytes(*w));
        }
        for b in rest {
            self.write_u64(u64::from(*b));
        }
    }
    fn write_usize(&mut self, x: usize) {
        self.write_u64(x as u64);
    }
    fn write_u64(&mut self, x: u64) {
        self.0 = (self.0.rotate_left(5) ^ x).wrapping_mul(0x517c_c1b7_2722_0a95);
    }
}

type FxBuild = std::hash::BuildHasherDefault<Fx>;

/// A face that crosses the seam of a surface of revolution has the seam as
/// an edge, walked once out and once back, which joins loops that are apart
/// (a hole across the seam, a hub, the outline) into one. The walk is cut
/// where it comes back to a point it has been at: the cycles are the loops,
/// and an edge walked out and back is a cycle with no area and drops out.
/// A walk that is left with one loop is kept whole: that loop is a circle
/// round the surface (the cap of a flare above its rim), and only the seam
/// walked out and back tells the fill which side of it the face is on. That
/// is for a spline surface (`keep_single`); the gores of an analytic sphere,
/// cone or torus (GLOBO AEROSTATICO.dwg) fill wrongly with their out-and-back
/// edges kept, so they keep only the cycle.
fn split_at_doubled_edges(pts: Vec<V3>, keep_single: bool) -> Vec<Vec<V3>> {
    let key = |p: &V3| p.map(|x| (x * 1e6).round() as i64);
    let mut stack: Vec<V3> = Vec::new();
    let mut at: std::collections::HashMap<[i64; 3], usize, FxBuild> = Default::default();
    let mut loops = Vec::new();
    let first = pts[0];
    for q in pts.iter().chain(std::iter::once(&first)) {
        let k = key(q);
        match at.get(&k) {
            Some(&i) => {
                let mut cycle = vec![stack[i]];
                for p in stack.drain(i + 1..) {
                    at.remove(&key(&p));
                    cycle.push(p);
                }
                if cycle.len() >= 3 && !is_flat_line(&cycle) {
                    loops.push(cycle);
                }
            }
            None => {
                at.insert(k, stack.len());
                stack.push(*q);
            }
        }
    }
    if keep_single && loops.len() < 2 {
        return vec![pts];
    }
    loops
}

/// Whether the points lie on one line (a walk out and back).
fn is_flat_line(pts: &[V3]) -> bool {
    let sub = |a: V3, b: V3| [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
    let d = sub(pts[1], pts[0]);
    let far = pts
        .iter()
        .map(|p| sub(*p, pts[0]))
        .fold(d, |m, v| if dot3(v, v) > dot3(m, m) { v } else { m });
    let n2 = dot3(far, far);
    n2 <= 0.0
        || pts.iter().all(|p| {
            let v = sub(*p, pts[0]);
            let c = cross(far, v);
            dot3(c, c) <= 1e-12 * n2 * n2
        })
}

fn dot3(a: V3, b: V3) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn find_nurbs_surface(r: &Rec) -> Option<NurbsSurface> {
    if r.toks
        .iter()
        .any(|t| matches!(t, Tok::Str(s) if s == "sweep_spl_sur"))
    {
        // The surface's own approximation when it was stored, else build it
        // from the profile and the path.
        return find_spline_surface(r).or_else(|| find_sweep_surface(r));
    }
    find_spline_surface(r)
}

fn find_spline_surface(r: &Rec) -> Option<NurbsSurface> {
    // `nubs|nurbs <deg u> <deg v> <form u> <form v> <sing u> <sing v>
    // <distinct u> <distinct v>`, the knots of u then v as (value,
    // multiplicity) pairs, then the control points (u fastest): three reals
    // each, four for `nurbs`. As for curves, ACIS leaves one repeat off each
    // end of the knot vectors.
    let toks = &r.toks;
    // The surface's own spline, not one of a curve nested in its definition
    // (a `cyl_spl_sur` holds its profile curve's `nubs` before its own): the
    // one at the shallowest level of braces, the first of those.
    let mut depth = 0i32;
    let mut best: Option<(i32, usize)> = None;
    for (i, t) in toks.iter().enumerate() {
        match t {
            Tok::SubStart => depth += 1,
            Tok::SubEnd => depth -= 1,
            Tok::Str(s) if (s == "nurbs" || s == "nubs") && best.is_none_or(|(d, _)| depth < d) => {
                best = Some((depth, i));
            }
            _ => {}
        }
    }
    let at = best?.1;
    let rational = matches!(&toks[at], Tok::Str(s) if s == "nurbs");
    let mut it = toks[at + 1..].iter();
    let int = |t: Option<&Tok>| -> Option<i64> {
        match t? {
            Tok::Int(i) => Some(*i),
            _ => None,
        }
    };
    let num = |t: Option<&Tok>| -> Option<f64> {
        match t? {
            Tok::Int(i) => Some(*i as f64),
            Tok::Real(r) => Some(*r),
            _ => None,
        }
    };
    let degree = [int(it.next())? as usize, int(it.next())? as usize];
    // A `nurbs` names which directions are rational first.
    if rational {
        let mut peek = it.clone();
        if matches!(peek.next(), Some(Tok::Str(s)) if matches!(s.as_str(), "both" | "u" | "v" | "none"))
        {
            it.next();
        }
    }
    let mut form = [false; 2];
    for (k, f) in form.iter_mut().enumerate() {
        match it.next()? {
            Tok::Int(i) => *f = *i == 2,
            Tok::Str(s) => *f = s == "periodic",
            _ => return None,
        }
        let _ = k;
    }
    // The singularity flags.
    for _ in 0..2 {
        match it.next()? {
            Tok::Int(_) | Tok::Str(_) => {}
            _ => return None,
        }
    }
    let distinct = [int(it.next())? as usize, int(it.next())? as usize];
    if degree.iter().any(|&d| d == 0 || d > 25)
        || distinct.iter().any(|&d| !(2..=100_000).contains(&d))
    {
        return None;
    }
    let mut knots: [Vec<f64>; 2] = [Vec::new(), Vec::new()];
    for k in 0..2 {
        for _ in 0..distinct[k] {
            let v = num(it.next())?;
            let m = int(it.next())? as usize;
            if m == 0 || m > 64 {
                return None;
            }
            knots[k].extend(std::iter::repeat_n(v, m));
        }
        let (first, last) = (*knots[k].first()?, *knots[k].last()?);
        knots[k].insert(0, first);
        knots[k].push(last);
    }
    let n = [
        knots[0].len().checked_sub(degree[0] + 1)?,
        knots[1].len().checked_sub(degree[1] + 1)?,
    ];
    if n[0] < degree[0] + 1 || n[1] < degree[1] + 1 {
        return None;
    }
    let stride = if rational { 4 } else { 3 };
    let want = n[0] * n[1] * stride;
    let mut rest: Vec<f64> = Vec::with_capacity(want);
    for t in it {
        match t {
            Tok::Vec3(v) => rest.extend_from_slice(v),
            Tok::Real(r) => rest.push(*r),
            // A whole-valued real written without a decimal point.
            Tok::Int(i) => rest.push(*i as f64),
            _ => break,
        }
        if rest.len() >= want {
            break;
        }
    }
    if rest.len() < want {
        return None;
    }
    let ctrl = (0..n[0] * n[1])
        .map(|k| {
            let o = k * stride;
            [
                rest[o],
                rest[o + 1],
                rest[o + 2],
                if rational { rest[o + 3] } else { 1.0 },
            ]
        })
        .collect();
    Some(NurbsSurface {
        degree,
        knots,
        n,
        ctrl,
        periodic: form,
    })
}

impl NurbsSurface {
    /// A surface from its parts: the degrees, the knot vectors, the number of
    /// control points along each axis, the control points (u first, each as
    /// `[x, y, z, weight]`, unweighted coordinates) and what closes on itself.
    pub fn new(
        degree: [usize; 2],
        knots: [Vec<f64>; 2],
        n: [usize; 2],
        ctrl: Vec<[f64; 4]>,
        periodic: [bool; 2],
    ) -> NurbsSurface {
        NurbsSurface {
            degree,
            knots,
            n,
            ctrl,
            periodic,
        }
    }

    /// The bilinear patch through four corners: `c[0]` at (u, v) = (0, 0),
    /// `c[1]` at (1, 0), `c[2]` at (0, 1) and `c[3]` at (1, 1).
    pub fn bilinear(c: [V3; 4]) -> NurbsSurface {
        NurbsSurface {
            degree: [1, 1],
            knots: [vec![0.0, 0.0, 1.0, 1.0], vec![0.0, 0.0, 1.0, 1.0]],
            n: [2, 2],
            ctrl: c.iter().map(|p| [p[0], p[1], p[2], 1.0]).collect(),
            periodic: [false, false],
        }
    }

    /// The parameter range along u (`axis` 0) or v (1).
    pub fn range(&self, axis: usize) -> (f64, f64) {
        (
            self.knots[axis][self.degree[axis]],
            self.knots[axis][self.n[axis]],
        )
    }

    /// The number of knot spans along u or v (distinct knots less one).
    pub fn spans(&self, axis: usize) -> usize {
        let mut n = 0;
        for w in self.knots[axis].windows(2) {
            if w[1] > w[0] {
                n += 1;
            }
        }
        n.max(1)
    }

    /// The B-spline basis functions of one axis at `t`: the first index and
    /// the `degree + 1` values (the rest of the array is unused; `N` is more
    /// than the degree, which is at most 25 when the surface is read).
    fn basis<const N: usize>(&self, axis: usize, t: f64) -> (usize, [f64; N]) {
        let (iu, out, _) = self.basis_to::<N>(axis, t, self.degree[axis]);
        (iu, out)
    }

    /// The basis functions of degree `p` (at most the surface's) at `t`: the
    /// first index (for the surface's degree), the values, and the span.
    fn basis_to<const N: usize>(&self, axis: usize, t: f64, p: usize) -> (usize, [f64; N], usize) {
        let (n, k) = (self.n[axis], &self.knots[axis]);
        let full = self.degree[axis];
        let t = t.clamp(k[full], k[n]);
        // The span: the last knot not above `t`, within [full, n - 1].
        let span = (k.partition_point(|&x| x <= t).max(1) - 1).clamp(full, n - 1);
        let mut out = [0.0f64; N];
        out[0] = 1.0;
        let mut left = [0.0f64; N];
        let mut right = [0.0f64; N];
        for j in 1..=p {
            left[j] = t - k[span + 1 - j];
            right[j] = k[span + j] - t;
            let mut saved = 0.0;
            for r in 0..j {
                let den = right[r + 1] + left[j - r];
                let temp = if den.abs() < 1e-300 {
                    0.0
                } else {
                    out[r] / den
                };
                out[r] = saved + right[r + 1] * temp;
                saved = left[j - r] * temp;
            }
            out[j] = saved;
        }
        (span - full, out, span)
    }

    /// The surface normal at (u, v), not unit: the cross product of the two
    /// partial derivatives, from the derivatives of the basis functions.
    pub fn normal(&self, u: f64, v: f64) -> V3 {
        if self.degree[0] < 8 && self.degree[1] < 8 {
            self.normal_n::<8>(u, v)
        } else {
            self.normal_n::<26>(u, v)
        }
    }

    /// Values and derivatives of the degree `p` basis at `t` along an axis,
    /// for the control points from the returned index on.
    fn basis_d<const N: usize>(&self, axis: usize, t: f64) -> (usize, [f64; N], [f64; N]) {
        let p = self.degree[axis];
        let (i0, b, span) = self.basis_to::<N>(axis, t, p);
        let mut d = [0.0f64; N];
        if p > 0 {
            let k = &self.knots[axis];
            let t = t.clamp(k[p], k[self.n[axis]]);
            let (_, lower, _) = self.basis_to::<N>(axis, t, p - 1);
            for j in 0..=p {
                let i = span - p + j;
                let a = if j >= 1 {
                    let den = k[i + p] - k[i];
                    if den.abs() < 1e-300 {
                        0.0
                    } else {
                        lower[j - 1] / den
                    }
                } else {
                    0.0
                };
                let c = if j < p {
                    let den = k[i + p + 1] - k[i + 1];
                    if den.abs() < 1e-300 {
                        0.0
                    } else {
                        lower[j] / den
                    }
                } else {
                    0.0
                };
                d[j] = p as f64 * (a - c);
            }
        }
        (i0, b, d)
    }

    fn normal_n<const N: usize>(&self, u: f64, v: f64) -> V3 {
        let (_, su, sv) = self.derivs_n::<N>(u, v);
        cross(su, sv)
    }

    /// The point at (u, v) and the two partial derivatives there (along u,
    /// then v), from one pass over the control points: what a search for the
    /// parameters of a point needs, for the price of about two [`Self::eval`]s.
    /// All zero where the weights cancel.
    pub fn derivs(&self, u: f64, v: f64) -> (V3, V3, V3) {
        if self.degree[0] < 8 && self.degree[1] < 8 {
            self.derivs_n::<8>(u, v)
        } else {
            self.derivs_n::<26>(u, v)
        }
    }

    fn derivs_n<const N: usize>(&self, u: f64, v: f64) -> (V3, V3, V3) {
        let (iu, bu, du) = self.basis_d::<N>(0, u);
        let (iv, bv, dv) = self.basis_d::<N>(1, v);
        let (pu, pv) = (self.degree[0], self.degree[1]);
        // A = sum N M w P, W = sum N M w and their derivatives.
        let (mut a, mut au, mut av) = ([0.0f64; 3], [0.0f64; 3], [0.0f64; 3]);
        let (mut w, mut wu, mut wv) = (0.0, 0.0, 0.0);
        for b in 0..=pv {
            for x in 0..=pu {
                let c = self.ctrl[(iv + b) * self.n[0] + iu + x];
                let (f, fu, fv) = (
                    bu[x] * bv[b] * c[3],
                    du[x] * bv[b] * c[3],
                    bu[x] * dv[b] * c[3],
                );
                for k in 0..3 {
                    a[k] += f * c[k];
                    au[k] += fu * c[k];
                    av[k] += fv * c[k];
                }
                w += f;
                wu += fu;
                wv += fv;
            }
        }
        if w.abs() < 1e-300 {
            return ([0.0; 3], [0.0; 3], [0.0; 3]);
        }
        let s = [a[0] / w, a[1] / w, a[2] / w];
        let su: V3 = std::array::from_fn(|k| (au[k] - wu * s[k]) / w);
        let sv: V3 = std::array::from_fn(|k| (av[k] - wv * s[k]) / w);
        (s, su, sv)
    }

    /// The point on the surface at parameters (`u`, `v`).
    pub fn eval(&self, u: f64, v: f64) -> V3 {
        // The usual degrees (up to 7) use small arrays.
        if self.degree[0] < 8 && self.degree[1] < 8 {
            self.eval_n::<8>(u, v)
        } else {
            self.eval_n::<26>(u, v)
        }
    }

    fn eval_n<const N: usize>(&self, u: f64, v: f64) -> V3 {
        let (iu, bu) = self.basis::<N>(0, u);
        let (iv, bv) = self.basis::<N>(1, v);
        let (pu, pv) = (self.degree[0], self.degree[1]);
        let mut acc = [0.0f64; 4];
        for (b, nv) in bv[..=pv].iter().enumerate() {
            for (a, nu) in bu[..=pu].iter().enumerate() {
                let c = self.ctrl[(iv + b) * self.n[0] + iu + a];
                let w = nu * nv * c[3];
                acc[0] += w * c[0];
                acc[1] += w * c[1];
                acc[2] += w * c[2];
                acc[3] += w;
            }
        }
        if acc[3].abs() < 1e-300 {
            [acc[0], acc[1], acc[2]]
        } else {
            [acc[0] / acc[3], acc[1] / acc[3], acc[2] / acc[3]]
        }
    }
}

impl Nurbs {
    fn eval(&self, u: f64) -> V3 {
        let p = self.degree;
        let n = self.ctrl.len();
        let u = u.clamp(self.knots[p], self.knots[n]);
        // The knot span: the last of `p..n` whose knot is at or below `u`
        // (the knots do not decrease).
        let span = p + self.knots[p + 1..n].partition_point(|&k| k <= u);
        // The weighted control points of the span, on the stack for any
        // usual degree (this runs for every point of every edge).
        const ON_STACK: usize = 16;
        let mut stack = [[0.0; 4]; ON_STACK];
        let mut heap = Vec::new();
        let d: &mut [[f64; 4]] = if p < ON_STACK {
            &mut stack[..=p]
        } else {
            heap.resize(p + 1, [0.0; 4]);
            &mut heap
        };
        for (j, x) in d.iter_mut().enumerate() {
            let c = self.ctrl[span - p + j];
            *x = [c[0] * c[3], c[1] * c[3], c[2] * c[3], c[3]];
        }
        for r in 1..=p {
            for j in (r..=p).rev() {
                let i = span - p + j;
                let den = self.knots[i + p - r + 1] - self.knots[i];
                let a = if den.abs() < 1e-300 {
                    0.0
                } else {
                    (u - self.knots[i]) / den
                };
                let prev = d[j - 1];
                for (x, p) in d[j].iter_mut().zip(prev) {
                    *x = (1.0 - a) * p + a * *x;
                }
            }
        }
        let w = d[p][3];
        if w.abs() < 1e-300 {
            [d[p][0], d[p][1], d[p][2]]
        } else {
            [d[p][0] / w, d[p][1] / w, d[p][2] / w]
        }
    }

    fn range(&self) -> (f64, f64) {
        (self.knots[self.degree], self.knots[self.ctrl.len()])
    }

    /// Points along `[u0, u1]`, refined until the chord between neighbouring
    /// points is within a small fraction of the control polygon's size (a
    /// flat curve needs few points, a tight one many), and capped per curve.
    fn sample(&self, u0: f64, u1: f64) -> Vec<V3> {
        const MAX_POINTS: usize = 2048;
        const MAX_DEPTH: u32 = 12;
        let at = |u: f64| {
            let p = self.eval(u);
            [p[0], p[1], p[2]]
        };
        let (mut lo, mut hi) = ([f64::MAX; 3], [f64::MIN; 3]);
        for c in &self.ctrl {
            for k in 0..3 {
                lo[k] = lo[k].min(c[k]);
                hi[k] = hi[k].max(c[k]);
            }
        }
        let size =
            ((hi[0] - lo[0]).powi(2) + (hi[1] - lo[1]).powi(2) + (hi[2] - lo[2]).powi(2)).sqrt();
        let tol = 1e-4 * size;
        // Start with the control-point density, then bisect where the curve
        // strays from the chord at the middle of a span. Each point carries
        // whether the span it starts is settled: one that was not split keeps
        // its ends, so it would not be split in a later pass either (the cap
        // on points only tightens), and its middle is not evaluated again.
        let steps = 8 * (self.ctrl.len() - 1).clamp(2, 64);
        let mut out: Vec<(f64, V3, bool)> = (0..=steps)
            .map(|i| {
                let u = u0 + (u1 - u0) * i as f64 / steps as f64;
                (u, at(u), false)
            })
            .collect();
        let mut depth = 0;
        while depth < MAX_DEPTH && out.len() < MAX_POINTS {
            let mut next: Vec<(f64, V3, bool)> = Vec::with_capacity(out.len() * 2);
            let mut split = false;
            for w in out.windows(2) {
                let (a, b) = (w[0], w[1]);
                next.push(a);
                if a.2 {
                    continue;
                }
                let um = 0.5 * (a.0 + b.0);
                let m = at(um);
                let chord = [
                    (a.1[0] + b.1[0]) / 2.0,
                    (a.1[1] + b.1[1]) / 2.0,
                    (a.1[2] + b.1[2]) / 2.0,
                ];
                let dev = ((m[0] - chord[0]).powi(2)
                    + (m[1] - chord[1]).powi(2)
                    + (m[2] - chord[2]).powi(2))
                .sqrt();
                if dev > tol && next.len() + out.len() < MAX_POINTS {
                    next.push((um, m, false));
                    split = true;
                } else if let Some(last) = next.last_mut() {
                    last.2 = true;
                }
            }
            next.push(*out.last().unwrap_or(&(u1, at(u1), false)));
            out = next;
            if !split {
                break;
            }
            depth += 1;
        }
        out.into_iter().map(|(_, p, _)| p).collect()
    }
}

fn body_transform(recs: &[Rec]) -> Option<Xf> {
    // The body's transform: its last pointer.
    recs.iter()
        .find(|r| r.name == "body")
        .and_then(|b| rec_at(recs, *b.ptrs().last()?))
        .filter(|t| t.name == "transform")
        .and_then(|t| {
            let r = t.reals();
            (r.len() >= 13).then(|| Xf {
                r: [[r[0], r[1], r[2]], [r[3], r[4], r[5]], [r[6], r[7], r[8]]],
                t: [r[9], r[10], r[11]],
                s: r[12],
            })
        })
}

/// The points of an `edge` record, from its start vertex to its end vertex,
/// in the body's own coordinates.
/// The parameter range of an edge from its end points, for a curve that is
/// an ellipse (or circle) or a spline; `reversed` swaps the ends (the edge
/// runs against its curve).
fn params_from_vertices(c: &Rec, a: V3, b: V3, closed: bool, reversed: bool) -> (f64, f64) {
    let tau = std::f64::consts::TAU;
    let (pa, pb) = if reversed { (b, a) } else { (a, b) };
    match c.name.as_str() {
        "ellipse-curve" => {
            let r = c.reals();
            if r.len() < 10 {
                return (0.0, tau);
            }
            let (ctr, n, maj, ratio) = (
                [r[0], r[1], r[2]],
                [r[3], r[4], r[5]],
                [r[6], r[7], r[8]],
                r[9],
            );
            let min = cross(n, maj);
            let dot = |x: V3, y: V3| x[0] * y[0] + x[1] * y[1] + x[2] * y[2];
            let ml = dot(maj, maj).max(1e-300);
            let nl = dot(min, min).max(1e-300);
            let ang = |p: V3| {
                let d = [p[0] - ctr[0], p[1] - ctr[1], p[2] - ctr[2]];
                (dot(d, min) / (nl * ratio)).atan2(dot(d, maj) / ml)
            };
            let t0 = ang(pa);
            if closed {
                return (t0, t0 + tau);
            }
            (t0, t0 + (ang(pb) - t0).rem_euclid(tau))
        }
        "intcurve-curve" => {
            let Some(nb) = find_nurbs(c) else {
                return (0.0, 1.0);
            };
            let (lo, hi) = nb.range();
            let near = |p: V3| {
                let mut best = (f64::MAX, lo);
                for i in 0..=1024 {
                    let u = lo + (hi - lo) * i as f64 / 1024.0;
                    let q = nb.eval(u);
                    let d = (0..3).map(|k| (q[k] - p[k]).powi(2)).sum::<f64>();
                    if d < best.0 {
                        best = (d, u);
                    }
                }
                best.1
            };
            if closed {
                return (lo, hi);
            }
            let (x, y) = (near(pa), near(pb));
            if x <= y { (x, y) } else { (y, x) }
        }
        _ => (0.0, 1.0),
    }
}

fn edge_points(recs: &[Rec], e: &Rec) -> Option<Vec<V3>> {
    let ptrs = e.ptrs();
    // attrib, [history,] start vertex, end vertex, coedge, curve.
    if ptrs.len() < 5 {
        return None;
    }
    let k = ptrs.len() - 5;
    let (sv, ev, curve) = (ptrs[k + 1], ptrs[k + 2], ptrs[k + 4]);
    let reals = e.reals();
    let (a, b) = (point_of(recs, sv)?, point_of(recs, ev)?);
    let (t0, t1) = match reals[..] {
        [a, b, ..] => (a, b),
        // ACIS 4 edges carry no parameters: they follow from the vertices.
        _ => rec_at(recs, curve).map_or((0.0, 1.0), |c| {
            params_from_vertices(c, a, b, sv == ev, sense_of(e))
        }),
    };
    let mut pts: Vec<V3> = vec![a, b];
    // Set when the edge's parameters, negated, already run it backwards.
    let mut run_back = false;
    if let Some(c) = rec_at(recs, curve) {
        match c.name.as_str() {
            "ellipse-curve" => {
                let r = c.reals();
                if r.len() >= 10 {
                    let (ctr, n, maj, ratio) = (
                        [r[0], r[1], r[2]],
                        [r[3], r[4], r[5]],
                        [r[6], r[7], r[8]],
                        r[9],
                    );
                    let min = cross(n, maj);
                    let at = |t: f64| -> V3 {
                        let (s, co) = t.sin_cos();
                        std::array::from_fn(|k| ctr[k] + maj[k] * co + min[k] * ratio * s)
                    };
                    let d2 = |p: V3, q: V3| (0..3).map(|k| (p[k] - q[k]).powi(2)).sum::<f64>();
                    // Some edges carry the parameters of the curve negated
                    // (the curve is bounded by the negated range, or the
                    // vertices are where the negated parameters put them).
                    let (mut t0, mut t1) = (t0, t1);
                    let (pa, pb) = (at(t0), at(t1));
                    let (qa, qb) = (at(-t0), at(-t1));
                    let err = |x: V3, y: V3| d2(x, a).min(d2(x, b)) + d2(y, a).min(d2(y, b));
                    let inside = |lo: f64, hi: f64, x: f64, y: f64| {
                        let (x, y) = (x.min(y), x.max(y));
                        x >= lo - 1e-9 && y <= hi + 1e-9
                    };
                    let bounded = r.len() >= 12;
                    // The curve's own bounds say first: the edge's range is
                    // inside them, or its negation is.
                    let by_bounds = if bounded {
                        let (lo, hi) = (r[10].min(r[11]), r[10].max(r[11]));
                        if inside(lo, hi, t0, t1) {
                            Some(false)
                        } else if inside(lo, hi, -t1, -t0) {
                            Some(true)
                        } else {
                            None
                        }
                    } else {
                        None
                    };
                    let neg = match by_bounds {
                        Some(n) => n,
                        // Else the vertices: a half circle fits both ways
                        // (its ends are the same points), so only a clear
                        // difference counts.
                        None if sv != ev => {
                            let tol = 1e-12 * (1.0 + d2(a, b));
                            err(pa, pb) > tol && err(qa, qb) < err(pa, pb) * 0.25
                        }
                        None => false,
                    };
                    if neg {
                        (t0, t1) = (-t0, -t1);
                    }
                    let mut span = t1 - t0;
                    if span.abs() < 1e-12 {
                        span = std::f64::consts::TAU;
                    }
                    let steps = ((span.abs() / std::f64::consts::TAU) * 64.0)
                        .ceil()
                        .max(2.0) as usize;
                    pts = (0..=steps)
                        .map(|i| at(t0 + span * i as f64 / steps as f64))
                        .collect();
                }
            }
            "intcurve-curve" => {
                if let Some(nb) = find_nurbs(c) {
                    let (lo, hi) = nb.range();
                    // The edge's parameters when they lie inside the
                    // curve's range, else all of it.
                    // Some edges carry the curve's parameters negated (their
                    // range is the curve's, reversed): then the negated range.
                    let inside = |a: f64, b: f64| a >= lo - 1e-9 && b <= hi + 1e-9 && b > a;
                    let (u0, u1) = if inside(t0, t1) {
                        (t0, t1)
                    } else if inside(-t1, -t0) {
                        (-t1, -t0)
                    } else {
                        (lo, hi)
                    };
                    pts = nb.sample(u0, u1);
                    // A closed curve (a period of its parameter) whose edge
                    // starts mid-way: the range runs past the curve's end.
                    // The edge starts at its vertex: that parameter, or the
                    // negated one when the edge carries the curve's
                    // parameters negated (then it runs the other way).
                    let period = hi - lo;
                    if period > 0.0 && !inside(t0, t1) && !inside(-t1, -t0) && t1 > t0 {
                        let span = t1 - t0;
                        if span <= period * (1.0 + 1e-6) {
                            let wrap = |x: f64| lo + (x - lo).rem_euclid(period);
                            let near = |x: f64| {
                                let p = nb.eval(x);
                                (p[0] - a[0]).powi(2)
                                    + (p[1] - a[1]).powi(2)
                                    + (p[2] - a[2]).powi(2)
                            };
                            let (s0, s1) = (wrap(t0), wrap(-t1));
                            let negated = near(s1) < near(s0);
                            let start = if negated { s1 } else { s0 };
                            let mut wrapped = nb.sample(start, hi);
                            wrapped.extend(nb.sample(lo, start).into_iter().skip(1));
                            if negated {
                                wrapped.reverse();
                            }
                            if wrapped.len() > 1 {
                                pts = wrapped;
                                run_back = negated;
                            }
                        }
                    }
                }
            }
            _ => {}
        }
    }
    // Make it run from the start vertex to the end vertex.
    let d = |p: V3, q: V3| (p[0] - q[0]).powi(2) + (p[1] - q[1]).powi(2) + (p[2] - q[2]).powi(2);
    if let (Some(&first), Some(&last)) = (pts.first(), pts.last())
        && pts.len() > 2
    {
        if sv == ev {
            // A closed edge (a full circle): both ends are the one vertex, so
            // the ends cannot say which way it runs. The edge's own sense
            // says whether it runs with its curve or against it.
            if sense_of(e) && !run_back {
                pts.reverse();
            }
        } else if d(first, a) > d(last, a) {
            pts.reverse();
        }
    }
    Some(pts)
}

/// The edges of the body as polylines in world coordinates, each with the
/// colour the model gives it (an AutoCAD colour index).
pub fn wires(recs: &[Rec]) -> Vec<(Vec<V3>, Option<u32>)> {
    let recs = &*resolve_refs(recs);
    let xf = body_transform(recs);
    let place = |p: V3| xf.map_or(p, |x| x.apply(p));
    let colors = entity_colors(recs);
    let mut out: Vec<(Vec<V3>, Option<u32>)> = recs
        .iter()
        .enumerate()
        .filter(|(_, r)| matches!(r.name.as_str(), "edge" | "tedge-edge"))
        .filter_map(|(i, e)| {
            let pts = edge_points(recs, e)?;
            Some((
                pts.into_iter().map(place).collect(),
                colors.get(&(i as i64)).copied(),
            ))
        })
        .collect();
    if out.is_empty() {
        // A face with no boundary (a whole torus or sphere) has no edges:
        // show it the way AutoCAD does, by isolines.
        out.extend(
            isolines(recs)
                .into_iter()
                .map(|l| (l.into_iter().map(place).collect(), None)),
        );
    }
    out
}

/// The geometry a face lies on, in world coordinates.
#[derive(Debug, Clone, PartialEq)]
pub enum Surface {
    /// A plane.
    Plane {
        /// A point on the plane.
        origin: V3,
        /// Unit normal.
        normal: V3,
    },
    /// A cylinder (`sin` 0) or a cone: `major` runs from the axis to the
    /// surface at u = 0 (its length is the radius); `ratio` is the ellipse
    /// ratio of the section.
    Cone {
        /// A point on the axis.
        center: V3,
        /// Unit direction of the axis.
        axis: V3,
        /// Vector from the axis to the surface at u = 0.
        major: V3,
        /// Ellipse ratio of the section.
        ratio: f64,
        /// Sine of the half angle of the cone (0 for a cylinder).
        sin: f64,
        /// Cosine of the half angle of the cone.
        cos: f64,
    },
    /// A sphere.
    Sphere {
        /// Center of the sphere.
        center: V3,
        /// Radius.
        radius: f64,
        /// Unit direction at u = 0, perpendicular to the pole direction.
        uvec: V3,
        /// Unit direction of the pole.
        pole: V3,
    },
    /// A torus.
    Torus {
        /// Center of the torus.
        center: V3,
        /// Unit direction of the axis.
        axis: V3,
        /// Major radius (signed; negative for the lemon form when the tube is wider than the ring).
        major: f64,
        /// Minor (tube) radius; negative when the tube angle is shifted by a half turn.
        minor: f64,
        /// Unit direction at u = 0, perpendicular to the axis.
        uvec: V3,
    },
    /// A spline surface (a loft, a blend, ...): its approximating NURBS.
    Spline(std::sync::Arc<NurbsSurface>),
    /// Anything else: known only by its boundary.
    Other,
}

/// A face: its boundary loops (closed polylines of 3D points, the first and
/// last point not repeated), the surface, whether the face's normal is the
/// surface's reversed, and the colour the model gives the face.
#[derive(Debug, Clone, PartialEq)]
pub struct Face {
    /// Boundary loops: closed polylines of world-coordinate points, the first point not repeated.
    pub loops: Vec<Vec<V3>>,
    /// The surface the face lies on.
    pub surface: Surface,
    /// Whether the face normal is the reverse of the surface normal.
    pub reversed: bool,
    /// The face's own colour: an ACIS colour index (0 to 255, 256 for
    /// "by layer", 257 for "by block"), or a true colour (see
    /// [`RGB_FLAG`]), when the model has one.
    pub color: Option<u32>,
    /// The handle of the MATERIAL the model gives the face, when it does.
    pub material: Option<u64>,
}

/// `true` for a SAB `true` or a SAT `reversed` (the first sense token).
fn sense_of(r: &Rec) -> bool {
    for t in &r.toks {
        match t {
            Tok::Bool(b) => return *b,
            Tok::Str(s) if s == "reversed" => return true,
            Tok::Str(s) if s == "forward" => return false,
            _ => {}
        }
    }
    false
}

/// ACIS writes a curve or surface that several records share once, in full,
/// and refers to it elsewhere as `{ ref N }`: the Nth full definition of the
/// file in the order they appear, those nested in another one counted when
/// they open. Replace each reference with a copy of its definition, so a
/// record always holds its own.
fn resolve_refs(recs: &[Rec]) -> std::borrow::Cow<'_, [Rec]> {
    // Where each full definition is: (record, first token, last token).
    let mut defs: Vec<(usize, usize, usize)> = Vec::new();
    // Where each reference is: (record, first token, last token, definition).
    let mut refs: Vec<(usize, usize, usize, usize)> = Vec::new();
    for (ri, r) in recs.iter().enumerate() {
        // Open blocks: Some(definition index) or None for a reference.
        let mut stack: Vec<(Option<usize>, usize)> = Vec::new();
        for (k, t) in r.toks.iter().enumerate() {
            match t {
                Tok::SubStart => {
                    let is_ref = matches!(r.toks.get(k + 1), Some(Tok::Str(s)) if s == "ref");
                    if is_ref {
                        stack.push((None, k));
                    } else {
                        defs.push((ri, k, k));
                        stack.push((Some(defs.len() - 1), k));
                    }
                }
                Tok::SubEnd => {
                    if let Some((d, start)) = stack.pop() {
                        match d {
                            Some(d) => defs[d].2 = k,
                            None => {
                                if let Some(Tok::Int(n)) = r.toks.get(start + 2)
                                    && stack.is_empty()
                                {
                                    refs.push((ri, start, k, *n as usize));
                                }
                            }
                        }
                    }
                }
                _ => {}
            }
        }
    }
    if refs.is_empty() {
        return std::borrow::Cow::Borrowed(recs);
    }
    let mut out = recs.to_vec();
    // Later references first, so earlier token positions stay valid.
    for &(ri, start, end, n) in refs.iter().rev() {
        let Some(&(dr, ds, de)) = defs.get(n) else {
            continue;
        };
        if de <= ds {
            continue;
        }
        let def: Vec<Tok> = recs[dr].toks[ds..=de].to_vec();
        out[ri].toks.splice(start..=end, def);
    }
    std::borrow::Cow::Owned(out)
}

/// The faces of the body, with their boundaries, in world coordinates.
pub fn faces(recs: &[Rec]) -> Vec<Face> {
    faces_described(recs).into_iter().map(|(f, _)| f).collect()
}

/// What a face's surface is called in the file: the record's name
/// (`plane-surface`, ...), and for a spline the type of its definition
/// (`rb_blend_spl_sur`, `exact_spl_sur`, ...; `unnamed` when it has none).
fn surface_name(s: &Rec) -> String {
    if s.name != "spline-surface" {
        return s.name.clone();
    }
    let kind = s.toks.iter().find_map(|t| match t {
        Tok::Str(n) if n.ends_with("_spl_sur") => Some(n.as_str()),
        _ => None,
    });
    format!("spline-surface/{}", kind.unwrap_or("unnamed"))
}

/// Set in a colour of [`Face::color`] (and of [`wires`]) that is a true
/// colour: the low 24 bits are 0xRRGGBB. Without it the colour is an
/// AutoCAD colour index.
pub const RGB_FLAG: u32 = 1 << 24;

/// The colour the model gives each of its entities. A record names the
/// entity it belongs to (its last pointer) and carries the colour:
/// `color-adesk-attrib` an AutoCAD colour index (1 to 255; 256 is "by layer"
/// and 257 "by block"), `truecolor-adesk-attrib` a colour word (0xC2RRGGBB
/// for a true colour) and `rgb_color-st-attrib` three components from 0 to 1.
/// The true colours carry [`RGB_FLAG`].
fn entity_colors(recs: &[Rec]) -> std::collections::HashMap<i64, u32> {
    let mut out = std::collections::HashMap::new();
    for r in recs {
        let colour = match r.name.as_str() {
            "truecolor-adesk-attrib" => r.toks.iter().rev().find_map(|t| match t {
                Tok::Int(i) if (*i as u32) >> 24 == 0xC2 => {
                    Some(RGB_FLAG | (*i as u32 & 0xFF_FFFF))
                }
                _ => None,
            }),
            "rgb_color-st-attrib" => {
                let c: Vec<f64> = r
                    .toks
                    .iter()
                    .filter_map(|t| match t {
                        Tok::Real(x) => Some(*x),
                        _ => None,
                    })
                    .collect();
                let byte = |x: f64| (x.clamp(0.0, 1.0) * 255.0).round() as u32;
                (c.len() >= 3).then(|| RGB_FLAG | byte(c[0]) << 16 | byte(c[1]) << 8 | byte(c[2]))
            }
            n if n.starts_with("color-") && n.ends_with("-attrib") => {
                r.toks.iter().rev().find_map(|t| match t {
                    Tok::Int(i) if *i >= 0 => Some(*i as u32),
                    _ => None,
                })
            }
            _ => continue,
        };
        let owner = r.toks.iter().rev().find_map(|t| match t {
            Tok::Ptr(p) => Some(*p),
            _ => None,
        });
        if let (Some(o), Some(c)) = (owner, colour) {
            out.insert(o, c);
        }
    }
    out
}

/// The material the model gives each of its entities: a
/// `material-adesk-attrib` record names the entity (its last pointer) and
/// carries the handle of a MATERIAL object (the number after the pointer).
fn entity_materials(recs: &[Rec]) -> std::collections::HashMap<i64, u64> {
    let mut out = std::collections::HashMap::new();
    for r in recs.iter().filter(|r| r.name == "material-adesk-attrib") {
        let Some(at) = r.toks.iter().rposition(|t| matches!(t, Tok::Ptr(_))) else {
            continue;
        };
        if let (Tok::Ptr(owner), Some(Tok::Int(h))) = (&r.toks[at], r.toks.get(at + 1))
            && *h > 0
        {
            out.insert(*owner, *h as u64);
        }
    }
    out
}

/// [`faces`], each with the name of its surface in the file (see
/// `surface_name`), `none` for a face that has no surface record.
pub fn faces_described(recs: &[Rec]) -> Vec<(Face, String)> {
    let recs = &*resolve_refs(recs);
    let xf = body_transform(recs);
    let place = |p: V3| xf.map_or(p, |x| x.apply(p));
    // Directions turn and scale with the transform, but do not move.
    let dir = |d: V3| xf.map_or(d, |x| x.apply_dir(d));
    let scale = xf.map_or(1.0, |x| x.s);
    let colors = entity_colors(recs);
    let materials = entity_materials(recs);
    // An edge between two faces is walked by both (a coedge each): its
    // points are worked out at the first and kept for the second, which
    // takes them (an edge of more faces is worked out again).
    let mut edges: std::collections::HashMap<i64, Option<Vec<V3>>> =
        std::collections::HashMap::new();
    let mut points_of = |edge: i64, er: &Rec| match edges.remove(&edge) {
        Some(kept) => kept,
        None => {
            let pts = edge_points(recs, er);
            edges.insert(edge, pts.clone());
            pts
        }
    };
    let mut out = Vec::new();
    for (fi, f) in recs.iter().enumerate().filter(|(_, r)| r.name == "face") {
        let p = f.ptrs();
        if p.len() < 4 {
            continue;
        }
        let (surf, first_loop) = (p[p.len() - 1], p[p.len() - 4]);
        let mut loops: Vec<Vec<V3>> = Vec::new();
        let mut l = first_loop;
        let mut guard = 0;
        while let Some(lr) = rec_at(recs, l)
            && lr.name == "loop"
            && guard < 1000
        {
            guard += 1;
            let lp = lr.ptrs();
            if lp.len() < 3 {
                break;
            }
            let (next_loop, first_coedge) = (lp[lp.len() - 3], lp[lp.len() - 2]);
            let mut pts: Vec<V3> = Vec::new();
            let mut c = first_coedge;
            let mut steps = 0;
            while let Some(cr) = rec_at(recs, c)
                && steps < 100_000
            {
                steps += 1;
                let cp = cr.ptrs();
                // A coedge ends with its edge, loop and pcurve; a tolerant
                // one (tcoedge-coedge) goes on with its own curve, so its
                // links are counted from the start.
                let (next, edge) = match cr.name.as_str() {
                    "coedge" if cp.len() >= 6 => (cp[cp.len() - 6], cp[cp.len() - 3]),
                    "tcoedge-coedge" if cp.len() >= 6 => (cp[2], cp[5]),
                    _ => break,
                };
                if let Some(er) = rec_at(recs, edge)
                    && matches!(er.name.as_str(), "edge" | "tedge-edge")
                    && let Some(mut e) = points_of(edge, er)
                {
                    if sense_of(cr) {
                        e.reverse();
                    }
                    for q in e {
                        if pts.last() != Some(&q) {
                            pts.push(q);
                        }
                    }
                }
                c = next;
                if c == first_coedge {
                    break;
                }
            }
            if pts.len() > 1 && pts.first() == pts.last() {
                pts.pop();
            }
            if pts.len() >= 3 {
                let spline = rec_at(recs, surf).is_some_and(|s| s.name == "spline-surface");
                loops.extend(split_at_doubled_edges(
                    pts.into_iter().map(place).collect(),
                    spline,
                ));
            }
            if next_loop == l {
                break;
            }
            l = next_loop;
        }
        let surface = match rec_at(recs, surf) {
            Some(s) => {
                let r = s.reals();
                let v3 = |i: usize| [r[i], r[i + 1], r[i + 2]];
                match s.name.as_str() {
                    "plane-surface" if r.len() >= 6 => Surface::Plane {
                        origin: place(v3(0)),
                        normal: unit(dir(v3(3))),
                    },
                    "cone-surface" if r.len() >= 12 => Surface::Cone {
                        center: place(v3(0)),
                        axis: unit(dir(v3(3))),
                        major: dir(v3(6)),
                        ratio: r[9],
                        // Stored with a negative cosine, the normal points
                        // the other way than the (u, v) orientation: the
                        // same cone with both negated has its sense turned
                        // (below).
                        sin: if r[11] < 0.0 && r[10].abs() > r[11].abs() {
                            -r[10]
                        } else {
                            r[10]
                        },
                        cos: if r[10].abs() > r[11].abs() {
                            r[11].abs()
                        } else {
                            r[11]
                        },
                    },
                    "sphere-surface" if r.len() >= 10 => Surface::Sphere {
                        center: place(v3(0)),
                        radius: r[3].abs() * scale,
                        uvec: unit(dir(v3(4))),
                        pole: unit(dir(v3(7))),
                    },
                    "torus-surface" if r.len() >= 8 => Surface::Torus {
                        center: place(v3(0)),
                        axis: unit(dir(v3(3))),
                        // Signed when the tube is wider than the ring: a
                        // negative major radius there is the lemon (the
                        // tube's inner arc, a pointed body), where the
                        // positive one is the apple. A ring far thinner than
                        // the tube (a twentieth of it) is a sphere either
                        // way: the dome of a tank, whose lemon would bulge
                        // into the body.
                        major: if r[6] < 0.0
                            && r[7].abs() > r[6].abs()
                            && r[6].abs() > 0.05 * r[7].abs()
                        {
                            r[6] * scale
                        } else {
                            r[6].abs() * scale
                        },
                        // Signed: a negative minor radius is the same surface
                        // with the tube angle shifted by a half turn.
                        minor: r[7] * scale,
                        uvec: if r.len() >= 11 {
                            unit(dir(v3(8)))
                        } else {
                            perpendicular(unit(dir(v3(3))))
                        },
                    },
                    "spline-surface" if find_rot_surface(s, &place, &dir).is_some() => {
                        // Built in the world already.
                        find_rot_surface(s, &place, &dir).map_or(Surface::Other, |nb| {
                            Surface::Spline(std::sync::Arc::new(nb))
                        })
                    }
                    "spline-surface" if find_blend_surface(s, &place, &dir).is_some() => {
                        // Built in the world already.
                        find_blend_surface(s, &place, &dir).map_or(Surface::Other, |nb| {
                            Surface::Spline(std::sync::Arc::new(nb))
                        })
                    }
                    "spline-surface" => match find_nurbs_surface(s) {
                        Some(mut nb) => {
                            if let Some(x) = xf {
                                for c in &mut nb.ctrl {
                                    let q = x.apply([c[0], c[1], c[2]]);
                                    *c = [q[0], q[1], q[2], c[3]];
                                }
                            }
                            Surface::Spline(std::sync::Arc::new(nb))
                        }
                        // Built in the world already.
                        None => match find_cyl_surface(s, &loops, &place, &dir) {
                            Some(nb) => Surface::Spline(std::sync::Arc::new(nb)),
                            None => Surface::Other,
                        },
                    },
                    _ => Surface::Other,
                }
            }
            None => Surface::Other,
        };
        // A face with no boundary is a whole sphere or torus; any other
        // surface without a loop has nothing to draw.
        if loops.is_empty() && !matches!(surface, Surface::Sphere { .. } | Surface::Torus { .. }) {
            continue;
        }
        let inward = rec_at(recs, surf).is_some_and(|s| {
            s.name == "sphere-surface" && s.reals().get(3).is_some_and(|r| *r < 0.0)
        });
        let turned = rec_at(recs, surf).is_some_and(|s| {
            s.name == "cone-surface"
                && s.reals()
                    .get(11)
                    .is_some_and(|c| *c < 0.0 && s.reals()[10].abs() > c.abs())
        });
        let name = rec_at(recs, surf).map_or("none".to_string(), surface_name);
        // The colour the model gives this face, if it gives one.
        let color = colors.get(&(fi as i64)).copied();
        out.push((
            Face {
                loops,
                surface,
                // A sphere with a negative radius has its normal turned in.
                reversed: sense_of(f) ^ inward ^ turned,
                color,
                material: materials.get(&(fi as i64)).copied(),
            },
            name,
        ));
    }
    out
}

fn unit(v: V3) -> V3 {
    let l = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    if l > 0.0 {
        [v[0] / l, v[1] / l, v[2] / l]
    } else {
        v
    }
}

/// Any unit vector perpendicular to `n`.
fn perpendicular(n: V3) -> V3 {
    let a = if n[0].abs() < 0.9 {
        [1.0, 0.0, 0.0]
    } else {
        [0.0, 1.0, 0.0]
    };
    unit(cross(n, a))
}

/// Isolines of the whole-torus and whole-sphere faces of a body.
fn isolines(recs: &[Rec]) -> Vec<Vec<V3>> {
    const N: usize = 64;
    let mut out = Vec::new();
    for r in recs {
        let v = r.reals();
        match r.name.as_str() {
            // center, normal, major radius, minor radius, [reference direction]
            "torus-surface" if v.len() >= 8 => {
                let c = [v[0], v[1], v[2]];
                let n = unit([v[3], v[4], v[5]]);
                let (big, small) = (v[6], v[7].abs());
                let e1 = if v.len() >= 11 {
                    unit([v[8], v[9], v[10]])
                } else {
                    perpendicular(n)
                };
                let e2 = cross(n, e1);
                let at = |u: f64, w: f64| -> V3 {
                    let (su, cu) = u.sin_cos();
                    let (sw, cw) = w.sin_cos();
                    let rad = big + small * cw;
                    std::array::from_fn(|k| {
                        c[k] + rad * (cu * e1[k] + su * e2[k]) + small * sw * n[k]
                    })
                };
                let q = std::f64::consts::FRAC_PI_2;
                for i in 0..4 {
                    // Around the ring at a fixed angle of the tube, and the
                    // tube's circle at a fixed place around the ring.
                    out.push(
                        (0..=N)
                            .map(|k| at(std::f64::consts::TAU * k as f64 / N as f64, q * i as f64))
                            .collect(),
                    );
                    out.push(
                        (0..=N)
                            .map(|k| at(q * i as f64, std::f64::consts::TAU * k as f64 / N as f64))
                            .collect(),
                    );
                }
            }
            // center, radius, [reference direction, pole direction]
            "sphere-surface" if v.len() >= 4 => {
                let c = [v[0], v[1], v[2]];
                let rad = v[3].abs();
                let pole = if v.len() >= 10 {
                    unit([v[7], v[8], v[9]])
                } else {
                    [0.0, 0.0, 1.0]
                };
                let e1 = if v.len() >= 7 {
                    let u = unit([v[4], v[5], v[6]]);
                    // Make it perpendicular to the pole.
                    let d = u[0] * pole[0] + u[1] * pole[1] + u[2] * pole[2];
                    unit([u[0] - d * pole[0], u[1] - d * pole[1], u[2] - d * pole[2]])
                } else {
                    perpendicular(pole)
                };
                let e1 = if e1.iter().all(|x| x.is_finite()) && e1 != [0.0; 3] {
                    e1
                } else {
                    perpendicular(pole)
                };
                let e2 = cross(pole, e1);
                let tau = std::f64::consts::TAU;
                // Meridians (great circles through the poles).
                for i in 0..2 {
                    let a = std::f64::consts::FRAC_PI_2 * i as f64;
                    let dir: V3 = std::array::from_fn(|k| a.cos() * e1[k] + a.sin() * e2[k]);
                    out.push(
                        (0..=N)
                            .map(|k| {
                                let t = tau * k as f64 / N as f64;
                                std::array::from_fn(|j| {
                                    c[j] + rad * (t.cos() * dir[j] + t.sin() * pole[j])
                                })
                            })
                            .collect(),
                    );
                }
                // Parallels.
                for deg in [-60.0f64, -30.0, 0.0, 30.0, 60.0] {
                    let (sl, cl) = deg.to_radians().sin_cos();
                    out.push(
                        (0..=N)
                            .map(|k| {
                                let t = tau * k as f64 / N as f64;
                                std::array::from_fn(|j| {
                                    c[j] + rad
                                        * (cl * (t.cos() * e1[j] + t.sin() * e2[j]) + sl * pole[j])
                                })
                            })
                            .collect(),
                    );
                }
            }
            _ => {}
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ring(r: f64, z: f64, n: usize) -> Vec<V3> {
        (0..n)
            .map(|i| {
                let a = std::f64::consts::TAU * i as f64 / n as f64;
                [r * a.cos(), r * a.sin(), z]
            })
            .collect()
    }

    /// The walk of a band between two rings: down the seam, round the lower
    /// ring, back up the seam, round the upper ring.
    fn band(lower: f64, upper: f64) -> Vec<V3> {
        let seam = |t: f64| [1.0, 0.0, upper + (lower - upper) * t];
        let down: Vec<V3> = (0..=4).map(|i| seam(i as f64 / 4.0)).collect();
        let mut walk = down.clone();
        walk.extend(ring(1.0, lower, 16).into_iter().skip(1));
        walk.extend(down.iter().rev().skip(1).cloned());
        walk.extend(ring(1.0, upper, 16).into_iter().skip(1));
        walk
    }

    /// A rounded point is hashed as its length and three words, and keys that
    /// differ in one coordinate (or by sign) hash apart.
    #[test]
    fn fx_hashes_a_rounded_point_a_word_at_a_time() {
        use std::hash::{BuildHasher, Hash, Hasher};
        let key: [i64; 3] = [1_500_000, -2_250_000, i64::MIN + 7];
        let mut h = Fx::default();
        key.hash(&mut h);
        let mut want = Fx::default();
        want.write_u64(3);
        for w in key {
            want.write_u64(w as u64);
        }
        assert_eq!(h.finish(), want.finish());
        let b = FxBuild::default();
        let hashes: std::collections::HashSet<u64> = [
            key,
            [1_500_001, -2_250_000, i64::MIN + 7],
            [1_500_000, 2_250_000, i64::MIN + 7],
            [1_500_000, -2_250_000, i64::MIN + 8],
            [-2_250_000, 1_500_000, i64::MIN + 7],
        ]
        .iter()
        .map(|k| b.hash_one(k))
        .collect();
        assert_eq!(hashes.len(), 5);
    }

    #[test]
    fn a_band_between_two_rings_splits_into_the_rings() {
        let loops = split_at_doubled_edges(band(0.0, 1.0), true);
        assert_eq!(
            loops.len(),
            2,
            "{:?}",
            loops.iter().map(Vec::len).collect::<Vec<_>>()
        );
    }

    #[test]
    fn one_ring_and_its_seam_stay_whole() {
        // The cap above a rim: only the seam, walked out and back, says
        // which side of the ring the face is on (fuente.dwg's water flare).
        let mut walk: Vec<V3> = (0..=4).map(|i| [1.0, 0.0, i as f64 / 4.0]).collect();
        walk.extend(ring(1.0, 1.0, 16).into_iter().skip(1));
        walk.extend((0..4).rev().map(|i| [1.0, 0.0, i as f64 / 4.0]));
        let n = walk.len();
        let loops = split_at_doubled_edges(walk.clone(), true);
        assert_eq!(loops.len(), 1);
        assert_eq!(loops[0].len(), n);
        // An analytic surface keeps only the cycle, not the seam walked out
        // and back.
        let loops = split_at_doubled_edges(walk, false);
        assert_eq!(loops.len(), 1);
        assert!(loops[0].len() < n);
    }

    #[test]
    fn analytic_normal_matches_finite_differences() {
        let k = vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0];
        let mut ctrl = Vec::new();
        for j in 0..3 {
            for i in 0..3 {
                let (x, y) = (i as f64, j as f64);
                ctrl.push([
                    x,
                    y,
                    (x * 1.7 + y * 0.9).sin() + 0.3 * x * y,
                    1.0 + 0.4 * ((i + 2 * j) % 3) as f64,
                ]);
            }
        }
        let nb = NurbsSurface {
            degree: [2, 2],
            knots: [k.clone(), k],
            n: [3, 3],
            ctrl,
            periodic: [false, false],
        };
        for &(u, v) in &[
            (0.2f64, 0.3f64),
            (0.5, 0.5),
            (0.9, 0.1),
            (0.0, 0.0),
            (1.0, 1.0),
        ] {
            let (uu, vv) = (u.clamp(1e-4, 1.0 - 1e-4), v.clamp(1e-4, 1.0 - 1e-4));
            let h = 1e-6;
            let diff = |a: V3, b: V3| -> V3 { std::array::from_fn(|k| a[k] - b[k]) };
            let du = diff(nb.eval(uu + h, vv), nb.eval(uu - h, vv));
            let dv = diff(nb.eval(uu, vv + h), nb.eval(uu, vv - h));
            let want = unit(cross(du, dv));
            let got = unit(nb.normal(u, v));
            let dot = want[0] * got[0] + want[1] * got[1] + want[2] * got[2];
            assert!(dot > 1.0 - 1e-5, "({u}, {v}): {got:?} against {want:?}");
        }
    }

    #[test]
    fn derivatives_are_the_point_and_its_slopes() {
        // A rational degree 3 x 2 patch with an inner knot along u.
        let ku = vec![0.0, 0.0, 0.0, 0.0, 0.4, 1.0, 1.0, 1.0, 1.0];
        let kv = vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0];
        let mut ctrl = Vec::new();
        for j in 0..3 {
            for i in 0..5 {
                let (x, y) = (i as f64, j as f64);
                ctrl.push([
                    x + 0.2 * y,
                    y - 0.1 * x * x,
                    (x * 1.3 - y * 0.7).cos() + 0.25 * x * y,
                    0.7 + 0.3 * ((i + j) % 3) as f64,
                ]);
            }
        }
        let nb = NurbsSurface::new([3, 2], [ku, kv], [5, 3], ctrl, [false, false]);
        let near = |a: V3, b: V3, tol: f64| (0..3).all(|k| (a[k] - b[k]).abs() <= tol);
        for &(u, v) in &[(0.13, 0.27), (0.4, 0.5), (0.41, 0.9), (0.77, 0.05)] {
            let (s, su, sv) = nb.derivs(u, v);
            assert!(near(s, nb.eval(u, v), 1e-12), "({u}, {v}): {s:?}");
            assert_eq!(cross(su, sv), nb.normal(u, v));
            let h = 1e-6;
            let fd = |a: V3, b: V3| -> V3 { std::array::from_fn(|k| (a[k] - b[k]) / (2.0 * h)) };
            let fu = fd(nb.eval(u + h, v), nb.eval(u - h, v));
            let fv = fd(nb.eval(u, v + h), nb.eval(u, v - h));
            assert!(near(su, fu, 1e-6), "({u}, {v}): {su:?} against {fu:?}");
            assert!(near(sv, fv, 1e-6), "({u}, {v}): {sv:?} against {fv:?}");
        }
    }

    #[test]
    fn a_circle_swept_along_a_line_is_a_cylinder() {
        let toks = vec![
            Tok::Ptr(-1),
            Tok::Int(-1),
            Tok::Ptr(-1),
            Tok::Bool(false),
            Tok::SubStart,
            Tok::Str("sweep_spl_sur".into()),
            Tok::Int(20900),
            Tok::Bool(true),
            Tok::Str("ellipse".into()),
            Tok::Vec3([0.0, 0.0, 0.0]),
            Tok::Vec3([0.0, 0.0, 1.0]),
            Tok::Vec3([2.0, 0.0, 0.0]),
            Tok::Real(1.0),
            Tok::Bool(false),
            Tok::Bool(false),
            Tok::Str("intcurve".into()),
            Tok::Bool(false),
            Tok::SubStart,
            Tok::Str("exact_int_cur".into()),
            Tok::Int(20900),
            Tok::Int(0),
            Tok::Str("nubs".into()),
            Tok::Int(1),
            Tok::Int(0),
            Tok::Int(2),
            Tok::Real(0.0),
            Tok::Int(1),
            Tok::Real(1.0),
            Tok::Int(1),
            Tok::Real(0.0),
            Tok::Real(0.0),
            Tok::Real(0.0),
            Tok::Real(0.0),
            Tok::Real(0.0),
            Tok::Real(10.0),
            Tok::SubEnd,
            Tok::SubEnd,
        ];
        let r = Rec {
            name: "spline-surface".into(),
            toks,
        };
        let s = find_nurbs_surface(&r).expect("a swept surface");
        let (u0, u1) = s.range(0);
        let (v0, v1) = s.range(1);
        for i in 0..8 {
            for j in 0..=4 {
                let u = u0 + (u1 - u0) * i as f64 / 8.0;
                let v = v0 + (v1 - v0) * j as f64 / 4.0;
                let p = s.eval(u, v);
                let radius = (p[0] * p[0] + p[1] * p[1]).sqrt();
                assert!((radius - 2.0).abs() < 1e-9, "{p:?}");
                assert!((p[2] - 10.0 * j as f64 / 4.0).abs() < 1e-9, "{p:?}");
            }
        }
    }

    #[test]
    fn a_reference_to_a_shared_definition_is_replaced_by_it() {
        let rec = |toks: Vec<Tok>| Rec {
            name: "spline-surface".into(),
            toks,
        };
        let def = vec![
            Tok::SubStart,
            Tok::Str("exact_spl_sur".into()),
            Tok::Str("nubs".into()),
            Tok::Int(3),
            Tok::SubEnd,
        ];
        let first = rec(def.clone());
        // Nested definitions count when they open: the second full
        // definition is number 2 here, the one inside the first is number 1.
        let nested = rec(vec![
            Tok::SubStart,
            Tok::Str("par_int_cur".into()),
            Tok::SubStart,
            Tok::Str("exact_spl_sur".into()),
            Tok::Str("nubs".into()),
            Tok::Int(7),
            Tok::SubEnd,
            Tok::SubEnd,
        ]);
        let by_ref = |n: i64| {
            rec(vec![
                Tok::Bool(false),
                Tok::SubStart,
                Tok::Str("ref".into()),
                Tok::Int(n),
                Tok::SubEnd,
                Tok::Bool(true),
            ])
        };
        let recs = vec![first, nested, by_ref(0), by_ref(2)];
        let out = resolve_refs(&recs);
        let text = |r: &Rec| format!("{:?}", r.toks);
        let mut want0 = vec![Tok::Bool(false)];
        want0.extend(def);
        want0.push(Tok::Bool(true));
        assert_eq!(text(&out[2]), format!("{:?}", want0));
        assert!(text(&out[3]).contains("Int(7)"), "{}", text(&out[3]));
        assert!(!text(&out[3]).contains("ref"));
    }

    /// A unit square edge pair and a full circle, as SAT text.
    const SAT: &str = "700 0 1 0\n@8 Acme CAD @8 ACIS 7.0 @24 Mon Jan 01 00:00:00 2024\n\
        1 9.9999999999999995e-07 1e-10\n\
        -0 body $-1 -1 $-1 $-1 $-1 $-1 #\n\
        -1 edge $-1 -1 $-1 $2 0 $3 1 $-1 $6 forward @7 unknown #\n\
        -2 vertex $-1 -1 $-1 $1 $4 #\n\
        -3 vertex $-1 -1 $-1 $1 $5 #\n\
        -4 point $-1 -1 $-1 1 2 3 #\n\
        -5 point $-1 -1 $-1 4 6 3 #\n\
        -6 straight-curve $-1 -1 $-1 1 2 3 0.6 0.8 0 I I #\n\
        End-of-ACIS-data\n";

    #[test]
    fn sat_text_edges() {
        let recs = parse(SAT.as_bytes()).unwrap();
        assert_eq!(recs.iter().filter(|r| r.name == "edge").count(), 1);
        let w = wires(&recs);
        assert_eq!(w, vec![(vec![[1.0, 2.0, 3.0], [4.0, 6.0, 3.0]], None)]);
    }

    #[test]
    fn sab_tokens() {
        let mut d = b"ACIS BinaryFile".to_vec();
        d.extend_from_slice(&[0; 16]);
        // point $-1 -1 $-1 (1, 2, 3) #
        d.extend_from_slice(&[0x0D, 5]);
        d.extend_from_slice(b"point");
        d.extend_from_slice(&[0x0C, 0xFF, 0xFF, 0xFF, 0xFF, 0x04, 0xFF, 0xFF, 0xFF, 0xFF]);
        d.push(0x13);
        for v in [1.0f64, 2.0, 3.0] {
            d.extend_from_slice(&v.to_le_bytes());
        }
        d.push(0x11);
        // plane-surface (two name pieces)
        d.extend_from_slice(&[0x0E, 5]);
        d.extend_from_slice(b"plane");
        d.extend_from_slice(&[0x0D, 7]);
        d.extend_from_slice(b"surface");
        d.push(0x11);
        let recs = parse(&d).unwrap();
        assert_eq!(recs[0].name, "point");
        assert_eq!(recs[0].reals(), vec![1.0, 2.0, 3.0]);
        assert_eq!(recs[1].name, "plane-surface");
    }

    #[test]
    fn nurbs_line_is_evaluated() {
        // Degree 1, knots 0 0 1 1 (ACIS leaves one repeat off each end).
        let r = Rec {
            name: "intcurve-curve".into(),
            toks: vec![
                Tok::Str("nubs".into()),
                Tok::Int(1),
                Tok::Int(0),
                Tok::Int(2),
                Tok::Real(0.0),
                Tok::Int(1),
                Tok::Real(1.0),
                Tok::Int(1),
                Tok::Real(0.0),
                Tok::Real(0.0),
                Tok::Real(0.0),
                Tok::Real(2.0),
                Tok::Real(4.0),
                Tok::Real(6.0),
            ],
        };
        let n = find_nurbs(&r).unwrap();
        assert_eq!(n.range(), (0.0, 1.0));
        let p = n.eval(0.5);
        assert!(
            (p[0] - 1.0).abs() < 1e-12 && (p[1] - 2.0).abs() < 1e-12 && (p[2] - 3.0).abs() < 1e-12
        );
    }

    /// `Nurbs::eval` as it was: the span by a linear scan, the points in a
    /// `Vec`. The faster one must give the very same bits.
    fn eval_by_scan(nb: &Nurbs, u: f64) -> V3 {
        let p = nb.degree;
        let n = nb.ctrl.len();
        let u = u.clamp(nb.knots[p], nb.knots[n]);
        let mut span = p;
        while span + 1 < n && nb.knots[span + 1] <= u {
            span += 1;
        }
        let mut d: Vec<[f64; 4]> = (0..=p)
            .map(|j| {
                let c = nb.ctrl[span - p + j];
                [c[0] * c[3], c[1] * c[3], c[2] * c[3], c[3]]
            })
            .collect();
        for r in 1..=p {
            for j in (r..=p).rev() {
                let i = span - p + j;
                let den = nb.knots[i + p - r + 1] - nb.knots[i];
                let a = if den.abs() < 1e-300 {
                    0.0
                } else {
                    (u - nb.knots[i]) / den
                };
                let prev = d[j - 1];
                for (x, p) in d[j].iter_mut().zip(prev) {
                    *x = (1.0 - a) * p + a * *x;
                }
            }
        }
        let w = d[p][3];
        if w.abs() < 1e-300 {
            [d[p][0], d[p][1], d[p][2]]
        } else {
            [d[p][0] / w, d[p][1] / w, d[p][2] / w]
        }
    }

    #[test]
    fn curve_points_match_the_linear_span_search_bit_for_bit() {
        // Clamped knot vectors with inner knots repeated, rational weights,
        // and a degree above what fits on the stack.
        for (degree, inner) in [
            (1usize, vec![0.25, 0.5, 0.5, 0.75]),
            (2, vec![0.1, 0.4, 0.4, 0.9]),
            (3, vec![0.2, 0.2, 0.2, 0.5, 0.6, 0.6, 0.8]),
            (3, vec![]),
            (17, vec![0.3, 0.7]),
        ] {
            let mut knots = vec![0.0; degree + 1];
            knots.extend(&inner);
            knots.extend(vec![1.0; degree + 1]);
            let n = knots.len() - degree - 1;
            let ctrl: Vec<[f64; 4]> = (0..n)
                .map(|i| {
                    let t = i as f64;
                    [
                        t.sin() * 3.0,
                        t.cos() * 2.0 + t,
                        t * 0.5,
                        0.5 + (i % 3) as f64 * 0.25,
                    ]
                })
                .collect();
            let nb = Nurbs {
                degree,
                knots: knots.clone(),
                ctrl,
            };
            let mut us: Vec<f64> = (0..=1000).map(|i| i as f64 / 1000.0).collect();
            us.extend(&knots);
            us.extend([-0.5, 1.5, -0.0, f64::MIN_POSITIVE]);
            for u in us {
                let (a, b) = (nb.eval(u), eval_by_scan(&nb, u));
                assert_eq!(
                    a.map(f64::to_bits),
                    b.map(f64::to_bits),
                    "degree {degree} u {u}"
                );
            }
        }
    }

    /// `Nurbs::sample` as it was: every span's middle evaluated in every pass.
    fn sample_every_pass(nb: &Nurbs, u0: f64, u1: f64) -> Vec<V3> {
        const MAX_POINTS: usize = 2048;
        const MAX_DEPTH: u32 = 12;
        let (mut lo, mut hi) = ([f64::MAX; 3], [f64::MIN; 3]);
        for c in &nb.ctrl {
            for k in 0..3 {
                lo[k] = lo[k].min(c[k]);
                hi[k] = hi[k].max(c[k]);
            }
        }
        let size =
            ((hi[0] - lo[0]).powi(2) + (hi[1] - lo[1]).powi(2) + (hi[2] - lo[2]).powi(2)).sqrt();
        let tol = 1e-4 * size;
        let steps = 8 * (nb.ctrl.len() - 1).clamp(2, 64);
        let mut out: Vec<(f64, V3)> = (0..=steps)
            .map(|i| {
                let u = u0 + (u1 - u0) * i as f64 / steps as f64;
                (u, nb.eval(u))
            })
            .collect();
        let mut depth = 0;
        while depth < MAX_DEPTH && out.len() < MAX_POINTS {
            let mut next = Vec::with_capacity(out.len() * 2);
            let mut split = false;
            for w in out.windows(2) {
                next.push(w[0]);
                let (a, b) = (w[0], w[1]);
                let um = 0.5 * (a.0 + b.0);
                let m = nb.eval(um);
                let chord: V3 = std::array::from_fn(|k| (a.1[k] + b.1[k]) / 2.0);
                let dev = ((m[0] - chord[0]).powi(2)
                    + (m[1] - chord[1]).powi(2)
                    + (m[2] - chord[2]).powi(2))
                .sqrt();
                if dev > tol && next.len() + out.len() < MAX_POINTS {
                    next.push((um, m));
                    split = true;
                }
            }
            next.push(*out.last().unwrap_or(&(u1, nb.eval(u1))));
            out = next;
            if !split {
                break;
            }
            depth += 1;
        }
        out.into_iter().map(|(_, p)| p).collect()
    }

    #[test]
    fn settled_spans_are_not_refined_again_and_the_points_are_the_same() {
        // A gentle curve (few passes), a tight one (many), and a long
        // zigzag that reaches the cap on points.
        let curve = |degree: usize, n: usize, f: &dyn Fn(f64) -> [f64; 4]| {
            let inner = n - degree - 1;
            let mut knots = vec![0.0; degree + 1];
            knots.extend((1..=inner).map(|i| i as f64 / (inner + 1) as f64));
            knots.extend(vec![1.0; degree + 1]);
            Nurbs {
                degree,
                knots,
                ctrl: (0..n).map(|i| f(i as f64)).collect(),
            }
        };
        let gentle = curve(3, 6, &|t| [t, (t * 0.3).sin(), 0.0, 1.0]);
        let tight = curve(3, 12, &|t| {
            [
                t.cos() * (1.0 + t),
                t.sin() * (1.0 + t),
                t * 0.1,
                1.0 + (t * 0.7).sin() * 0.4,
            ]
        });
        let zigzag = curve(2, 400, &|t| {
            [
                t,
                if (t as usize).is_multiple_of(2) {
                    0.0
                } else {
                    50.0
                },
                (t * 0.01).sin(),
                1.0,
            ]
        });
        for (name, nb) in [("gentle", gentle), ("tight", tight), ("zigzag", zigzag)] {
            for (u0, u1) in [(0.0, 1.0), (0.2, 0.7), (0.9, 0.95)] {
                let (a, b) = (nb.sample(u0, u1), sample_every_pass(&nb, u0, u1));
                assert_eq!(a.len(), b.len(), "{name} {u0}..{u1}");
                for (p, q) in a.iter().zip(&b) {
                    assert_eq!(
                        p.map(f64::to_bits),
                        q.map(f64::to_bits),
                        "{name} {u0}..{u1}"
                    );
                }
            }
        }
        let zz = curve(2, 400, &|t| {
            [
                t,
                if (t as usize).is_multiple_of(2) {
                    0.0
                } else {
                    50.0
                },
                0.0,
                1.0,
            ]
        });
        // The cap counts the points of the pass before as well, so a pass
        // stops short of 2048; 400 peaks would need several thousand.
        let n = zz.sample(0.0, 1.0).len();
        assert!((1900..2048).contains(&n), "the zigzag reaches the cap: {n}");
    }

    #[test]
    fn mirrored_characters_decode() {
        // "body" mirrored: 159 - c.
        let enc: Vec<u8> = b"body".iter().map(|&c| 159 - c).collect();
        assert_eq!(decode_sat_blocks(&[enc]), b"body");
    }

    #[test]
    fn a_closed_edge_runs_with_or_against_its_curve_by_its_sense() {
        let sat = |sense: &str| {
            format!(
                "700 0 1 0\n@8 Acme CAD @8 ACIS 7.0 @24 Mon Jan 01 00:00:00 2024\n\
                1 9.9999999999999995e-07 1e-10\n\
                -0 body $-1 -1 $-1 $-1 $-1 $-1 #\n\
                -1 edge $-1 -1 $-1 $2 0 $2 6.283185307179586 $-1 $4 {sense} @7 unknown #\n\
                -2 vertex $-1 -1 $-1 $1 $3 #\n\
                -3 point $-1 -1 $-1 1 0 0 #\n\
                -4 ellipse-curve $-1 -1 $-1 0 0 0 0 0 1 1 0 0 1 I I #\n\
                End-of-ACIS-data\n"
            )
        };
        let run = |sense: &str| -> f64 {
            let recs = parse(sat(sense).as_bytes()).unwrap();
            let e = recs.iter().find(|r| r.name == "edge").unwrap();
            let p = edge_points(&recs, e).unwrap();
            // The turn of the first step about the z axis.
            p[0][0] * p[1][1] - p[0][1] * p[1][0]
        };
        assert!(run("forward") > 0.0);
        assert!(run("reversed") < 0.0);
    }

    #[test]
    fn an_arc_with_negated_parameters_ends_at_its_vertex() {
        // Parameters 0 to a quarter turn, but the vertices are where the
        // negated parameters put them: (1, 0, 0) and (0, -1, 0).
        let sat = "700 0 1 0\n@8 Acme CAD @8 ACIS 7.0 @24 Mon Jan 01 00:00:00 2024\n\
            1 9.9999999999999995e-07 1e-10\n\
            -0 body $-1 -1 $-1 $-1 $-1 $-1 #\n\
            -1 edge $-1 -1 $-1 $2 0 $3 1.5707963267948966 $-1 $6 forward @7 unknown #\n\
            -2 vertex $-1 -1 $-1 $1 $4 #\n\
            -3 vertex $-1 -1 $-1 $1 $5 #\n\
            -4 point $-1 -1 $-1 1 0 0 #\n\
            -5 point $-1 -1 $-1 0 -1 0 #\n\
            -6 ellipse-curve $-1 -1 $-1 0 0 0 0 0 1 1 0 0 1 I I #\n\
            End-of-ACIS-data\n";
        let recs = parse(sat.as_bytes()).unwrap();
        let e = recs.iter().find(|r| r.name == "edge").unwrap();
        let p = edge_points(&recs, e).unwrap();
        let last = p[p.len() - 1];
        assert!(
            last[0].abs() < 1e-9 && (last[1] + 1.0).abs() < 1e-9,
            "{last:?}"
        );
    }

    #[test]
    fn a_nurbs_surface_is_read_and_evaluated() {
        // A bilinear patch over the unit square, lifted at one corner.
        let mut toks = vec![Tok::Str("nubs".into())];
        for v in [1, 1, 0, 0, 0, 0, 2, 2] {
            toks.push(Tok::Int(v));
        }
        // Distinct knots 0 and 1 with multiplicity 1 (ACIS drops one repeat
        // from each end), for u then v.
        for _ in 0..2 {
            for k in [0.0, 1.0] {
                toks.push(Tok::Real(k));
                toks.push(Tok::Int(1));
            }
        }
        for p in [
            [0.0, 0.0, 0.0],
            [1.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            [1.0, 1.0, 2.0],
        ] {
            toks.push(Tok::Vec3(p));
        }
        let r = Rec {
            name: "spline-surface".into(),
            toks,
        };
        let s = find_nurbs_surface(&r).expect("a surface");
        assert_eq!(s.range(0), (0.0, 1.0));
        let p = s.eval(0.5, 0.5);
        assert!(
            (p[0] - 0.5).abs() < 1e-12 && (p[1] - 0.5).abs() < 1e-12 && (p[2] - 0.5).abs() < 1e-12
        );
        let c = s.eval(1.0, 1.0);
        assert!((c[2] - 2.0).abs() < 1e-12);
    }

    #[test]
    fn an_edge_of_a_closed_curve_starts_at_its_vertex() {
        // A square as a periodic degree 1 curve with parameters 0 to 4. The
        // edge starts at its vertex (1, 1), parameter 2, and goes a period
        // on: to 6, past the end of the curve.
        let sat = "700 0 1 0\n@8 Acme CAD @8 ACIS 7.0 @24 Mon Jan 01 00:00:00 2024\n\
            1 9.9999999999999995e-07 1e-10\n\
            -0 body $-1 -1 $-1 $-1 $-1 $-1 #\n\
            -1 edge $-1 -1 $-1 $2 2 $2 6 $-1 $4 forward @7 unknown #\n\
            -2 vertex $-1 -1 $-1 $1 $3 #\n\
            -3 point $-1 -1 $-1 1 1 0 #\n\
            -4 intcurve-curve $-1 -1 $-1 forward { exactcur full nubs 1 periodic 5 0.0 1 1.0 1 2.0 1 3.0 1 4.0 1 0.0 0.0 0.0 1.0 0.0 0.0 1.0 1.0 0.0 0.0 1.0 0.0 0.0 0.0 0.0 0.0 null_surface null_surface nullbs nullbs I I 0 0 0 } I I #\n\
            End-of-ACIS-data\n";
        let recs = parse(sat.as_bytes()).unwrap();
        let e = recs.iter().find(|r| r.name == "edge").unwrap();
        let p = edge_points(&recs, e).unwrap();
        let near = |a: V3, b: V3| (0..3).all(|k| (a[k] - b[k]).abs() < 1e-9);
        assert!(near(p[0], [1.0, 1.0, 0.0]), "{:?}", p[0]);
        assert!(
            near(p[p.len() - 1], [1.0, 1.0, 0.0]),
            "{:?}",
            p[p.len() - 1]
        );
        // All four corners are on the way.
        for c in [[0.0, 1.0, 0.0], [0.0, 0.0, 0.0], [1.0, 0.0, 0.0]] {
            assert!(p.iter().any(|&q| near(q, c)), "{c:?} missing in {p:?}");
        }
    }

    #[test]
    fn a_loop_of_tolerant_coedges_is_followed() {
        // A triangle whose coedges, edges and vertices are the tolerant
        // kinds of newer modellers (tcoedge-coedge, tedge-edge, tvertex-vertex).
        let tc = |next: i32, prev: i32, edge: i32| {
            format!(
                "tcoedge-coedge $-1 -1 $-1 ${next} ${prev} $-1 ${edge} forward $4 0 $-1 0 1 $-1 0 null_curve #\n"
            )
        };
        let te = |sv: i32, ev: i32, coedge: i32, curve: i32| {
            format!(
                "tedge-edge $-1 -1 $-1 ${sv} 0 ${ev} 1 ${coedge} ${curve} forward @7 unknown 0 0 #\n"
            )
        };
        let tv =
            |edge: i32, point: i32| format!("tvertex-vertex $-1 -1 $-1 ${edge} 0 ${point} 0.0 #\n");
        let mut sat = String::from(
            "700 0 1 0\n@8 Acme CAD @8 ACIS 7.0 @24 Mon Jan 01 00:00:00 2024\n1 9.9999999999999995e-07 1e-10\n",
        );
        sat += "body $-1 -1 $-1 $1 $-1 $-1 #\n";
        sat += "lump $-1 -1 $-1 $-1 $-1 $2 #\n";
        sat += "shell $-1 -1 $-1 $-1 $-1 $3 $-1 $1 #\n";
        sat += "face $-1 -1 $-1 $-1 $4 $2 $-1 $17 forward single #\n";
        sat += "loop $-1 -1 $-1 $-1 $5 $3 #\n";
        sat += &tc(6, 7, 8);
        sat += &tc(7, 5, 9);
        sat += &tc(5, 6, 10);
        sat += &te(11, 12, 5, 18);
        sat += &te(12, 13, 6, 19);
        sat += &te(13, 11, 7, 20);
        sat += &tv(8, 14);
        sat += &tv(9, 15);
        sat += &tv(10, 16);
        sat += "point $-1 -1 $-1 0 0 0 #\npoint $-1 -1 $-1 4 0 0 #\npoint $-1 -1 $-1 0 3 0 #\n";
        sat += "plane-surface $-1 -1 $-1 0 0 0 0 0 1 1 0 0 forward_v I I I I #\n";
        sat += "straight-curve $-1 -1 $-1 0 0 0 1 0 0 I I #\n";
        sat += "straight-curve $-1 -1 $-1 4 0 0 -0.8 0.6 0 I I #\n";
        sat += "straight-curve $-1 -1 $-1 0 3 0 0 -1 0 I I #\n";
        sat += "End-of-ACIS-data\n";
        let recs = parse(sat.as_bytes()).unwrap();
        let faces = faces(&recs);
        assert_eq!(faces.len(), 1);
        assert_eq!(faces[0].loops.len(), 1);
        assert_eq!(faces[0].loops[0].len(), 3, "{:?}", faces[0].loops);
    }

    #[test]
    fn a_sphere_with_a_negative_radius_turns_its_face_round() {
        // The knob of a ship's wheel: the face lies on a sphere whose stored
        // radius is negative (its normal points inward), which is the same
        // surface as the positive radius with the face's sense flipped.
        let reversed = |radius: &str| {
            let sat = format!(
                "700 0 1 0\n@4 Acme @8 ACIS 7.0 @24 Mon Jan 01 00:00:00 2024\n\
                1 9.9999999999999995e-07 1e-10\n\
                body $-1 -1 $-1 $1 $-1 $-1 #\n\
                lump $-1 -1 $-1 $-1 $-1 $2 #\n\
                shell $-1 -1 $-1 $-1 $-1 $3 $-1 $1 #\n\
                face $-1 -1 $-1 $-1 $-1 $2 $-1 $4 forward single #\n\
                sphere-surface $-1 -1 $-1 0 0 0 {radius} 1 0 0 0 0 1 forward_v I I I I #\n\
                End-of-ACIS-data\n"
            );
            let f = faces(&parse(sat.as_bytes()).unwrap());
            assert_eq!(f.len(), 1);
            match f[0].surface {
                Surface::Sphere { radius, .. } => assert_eq!(radius, 5.0),
                ref s => panic!("{s:?}"),
            }
            f[0].reversed
        };
        assert_ne!(reversed("5"), reversed("-5"));
    }

    #[test]
    fn a_whole_torus_is_shown_by_isolines() {
        let sat = "700 0 1 0\n@4 Acme @8 ACIS 7.0 @24 Mon Jan 01 00:00:00 2024\n\
            1 9.9999999999999995e-07 1e-10\n\
            -0 body $-1 -1 $-1 $-1 $-1 $-1 #\n\
            -1 torus-surface $-1 -1 $-1 0 0 0 0 0 1 10 2 1 0 0 forward_v I I I I #\n\
            End-of-ACIS-data\n";
        let w = wires(&parse(sat.as_bytes()).unwrap());
        assert_eq!(w.len(), 8);
        // Every isoline point lies on the torus: (sqrt(x²+y²) − 10)² + z² = 4.
        for (pts, _) in w.iter() {
            for p in pts {
                let d = ((p[0] * p[0] + p[1] * p[1]).sqrt() - 10.0).powi(2) + p[2] * p[2];
                assert!((d - 4.0).abs() < 1e-9, "{p:?}");
            }
        }
    }

    #[test]
    fn modeller_types() {
        assert!(is_modeller_type("EXTRUDEDSURFACE"));
        assert!(is_modeller_type("LOFTEDSURFACE"));
        assert!(is_modeller_type("3DSOLID"));
        assert!(!is_modeller_type("LINE"));
    }

    /// A face's colour comes from the `color-adesk-attrib` record that names
    /// it: the record's last pointer is the face, its last number the colour.
    #[test]
    fn a_face_takes_the_colour_the_model_gives_it() {
        // A body with one triangular face (as in the fixture above), plus the
        // colour the model gives that face: a `color-adesk-attrib` record
        // names the face (its last pointer) and gives the colour (its last
        // number).
        let tc = |next: i32, prev: i32, edge: i32| {
            format!(
                "tcoedge-coedge $-1 -1 $-1 ${next} ${prev} $-1 ${edge} forward $4 0 $-1 0 1 $-1 0 null_curve #\n"
            )
        };
        let te = |sv: i32, ev: i32, coedge: i32, curve: i32| {
            format!(
                "tedge-edge $-1 -1 $-1 ${sv} 0 ${ev} 1 ${coedge} ${curve} forward @7 unknown 0 0 #\n"
            )
        };
        let tv =
            |edge: i32, point: i32| format!("tvertex-vertex $-1 -1 $-1 ${edge} 0 ${point} 0.0 #\n");
        let mut sat = String::from(
            "700 0 1 0\n@8 Acme CAD @8 ACIS 7.0 @24 Mon Jan 01 00:00:00 2024\n1 9.9999999999999995e-07 1e-10\n",
        );
        sat += "body $-1 -1 $-1 $1 $-1 $-1 #\n";
        sat += "lump $-1 -1 $-1 $-1 $-1 $2 #\n";
        sat += "shell $-1 -1 $-1 $-1 $-1 $3 $-1 $1 #\n";
        sat += "face $-1 -1 $-1 $-1 $4 $2 $-1 $17 forward single #\n";
        sat += "loop $-1 -1 $-1 $-1 $5 $3 #\n";
        sat += &tc(6, 7, 8);
        sat += &tc(7, 5, 9);
        sat += &tc(5, 6, 10);
        sat += &te(11, 12, 5, 18);
        sat += &te(12, 13, 6, 19);
        sat += &te(13, 11, 7, 20);
        sat += &tv(8, 14);
        sat += &tv(9, 15);
        sat += &tv(10, 16);
        sat += "point $-1 -1 $-1 0 0 0 #\npoint $-1 -1 $-1 4 0 0 #\npoint $-1 -1 $-1 0 3 0 #\n";
        sat += "plane-surface $-1 -1 $-1 0 0 0 0 0 1 1 0 0 forward_v I I I I #\n";
        sat += "straight-curve $-1 -1 $-1 0 0 0 1 0 0 I I #\n";
        sat += "straight-curve $-1 -1 $-1 4 0 0 -0.8 0.6 0 I I #\n";
        sat += "straight-curve $-1 -1 $-1 0 3 0 0 -1 0 I I #\n";
        // The colour the model gives the face (the fourth record).
        sat += "color-adesk-attrib $-1 -1 $-1 $-1 $3 2 #\n";
        sat += "End-of-ACIS-data\n";
        let recs = parse(sat.as_bytes()).unwrap();
        let coloured = faces(&recs);
        assert_eq!(coloured.len(), 1);
        assert_eq!(coloured[0].color, Some(2));
        // The same body without the colour: the face has none of its own.
        let plain = sat.replace("color-adesk-attrib $-1 -1 $-1 $-1 $3 2 #\n", "");
        let plain = faces(&parse(plain.as_bytes()).unwrap());
        assert_eq!(plain.len(), 1);
        assert_eq!(plain[0].color, None);
    }

    #[test]
    fn a_surface_takes_its_own_spline_not_its_profile_curves() {
        use Tok::*;
        let r = |x: f64| Real(x);
        let toks = vec![
            SubStart,
            Str("cyl_spl_sur".into()),
            // The profile curve, with a `nubs` of its own (a line, 2 points).
            SubStart,
            Str("exact_int_cur".into()),
            Str("nubs".into()),
            Int(1),
            Int(0),
            Int(2),
            r(0.0),
            Int(1),
            r(1.0),
            Int(1),
            r(7.0),
            r(7.0),
            r(7.0),
            r(8.0),
            r(8.0),
            r(8.0),
            SubEnd,
            // The surface: bilinear, degree 1 by 1, over the unit square.
            Str("nubs".into()),
            Int(1),
            Int(1),
            Int(0),
            Int(0),
            Int(0),
            Int(0),
            Int(2),
            Int(2),
            r(0.0),
            Int(1),
            r(1.0),
            Int(1),
            r(0.0),
            Int(1),
            r(1.0),
            Int(1),
            r(0.0),
            r(0.0),
            r(0.0),
            r(2.0),
            r(0.0),
            r(0.0),
            r(0.0),
            r(2.0),
            r(0.0),
            r(2.0),
            r(2.0),
            r(0.0),
            SubEnd,
        ];
        let rec = Rec {
            name: "spline-surface".into(),
            toks,
        };
        let s = find_nurbs_surface(&rec).expect("the surface's own spline");
        let p = s.eval(0.5, 0.5);
        assert!(
            (p[0] - 1.0).abs() < 1e-9 && (p[1] - 1.0).abs() < 1e-9 && p[2].abs() < 1e-9,
            "{p:?}"
        );
    }

    #[test]
    fn true_colours_of_the_attribute_records() {
        let rec = |name: &str, tail: Vec<Tok>| {
            let mut toks = vec![
                Tok::Ptr(-1),
                Tok::Int(-1),
                Tok::Ptr(-1),
                Tok::Ptr(-1),
                Tok::Ptr(7),
            ];
            toks.extend(tail);
            Rec {
                name: name.into(),
                toks,
            }
        };
        let c = |recs: &[Rec]| entity_colors(recs).get(&7).copied();
        let word = 0xC212_3456u32 as i32 as i64;
        assert_eq!(
            c(&[rec("truecolor-adesk-attrib", vec![Tok::Int(word)])]),
            Some(RGB_FLAG | 0x12_3456)
        );
        let reals = vec![Tok::Real(1.0), Tok::Real(0.0), Tok::Real(0.5)];
        assert_eq!(
            c(&[rec("rgb_color-st-attrib", reals)]),
            Some(RGB_FLAG | 0xFF_0080)
        );
        assert_eq!(c(&[rec("color-adesk-attrib", vec![Tok::Int(5)])]), Some(5));
    }
}
