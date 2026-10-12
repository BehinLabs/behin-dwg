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
    Int(i64),
    Real(f64),
    Str(String),
    Bool(bool),
    /// A reference to another record by index (-1: none).
    Ptr(i64),
    /// A position or direction (SAB keeps these together).
    Vec3([f64; 3]),
    SubStart,
    SubEnd,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Rec {
    /// For example `edge`, `ellipse-curve`.
    pub name: String,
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
        out.extend(b.iter().map(|&c| if c > 32 { 159u8.wrapping_sub(c) } else { c }));
    }
    out
}

fn parse_sat(data: &[u8]) -> Result<Vec<Rec>> {
    let text = String::from_utf8_lossy(data);
    let mut it = text.split_whitespace().peekable();
    // Header: version, record count, entity count, flags; then three
    // length-prefixed strings; then two reals ("units", tolerances).
    it.next()
        .and_then(|t| t.parse::<i64>().ok())
        .ok_or_else(|| bad("not an ACIS file"))?;
    for _ in 0..3 {
        it.next();
    }
    for _ in 0..3 {
        // `@16 Autodesk AutoCAD`: the length counts characters, which can
        // span several whitespace-separated words.
        let Some(t) = it.next() else {
            return Err(bad("truncated header"));
        };
        let n: usize = t
            .strip_prefix('@')
            .and_then(|n| n.parse().ok())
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
    Ok(recs)
}

// ---------------------------------------------------------------------------
// Wires

type V3 = [f64; 3];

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
    if v.name != "vertex" {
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
    let at = toks
        .iter()
        .position(|t| matches!(t, Tok::Str(s) if s == "nurbs" || s == "nubs"))?;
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

impl Nurbs {
    fn eval(&self, u: f64) -> V3 {
        let p = self.degree;
        let n = self.ctrl.len();
        let u = u.clamp(self.knots[p], self.knots[n]);
        // The knot span.
        let mut span = p;
        while span + 1 < n && self.knots[span + 1] <= u {
            span += 1;
        }
        let mut d: Vec<[f64; 4]> = (0..=p)
            .map(|j| {
                let c = self.ctrl[span - p + j];
                [c[0] * c[3], c[1] * c[3], c[2] * c[3], c[3]]
            })
            .collect();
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
}

/// The edges of the body as polylines in world coordinates.
pub fn wires(recs: &[Rec]) -> Vec<Vec<V3>> {
    // The body's transform: its last pointer.
    let xf = recs
        .iter()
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
        });
    let place = |p: V3| xf.map_or(p, |x| x.apply(p));

    let mut out = Vec::new();
    for e in recs.iter().filter(|r| r.name == "edge") {
        let ptrs = e.ptrs();
        // attrib, [history,] start vertex, end vertex, coedge, curve.
        if ptrs.len() < 5 {
            continue;
        }
        let k = ptrs.len() - 5;
        let (sv, ev, curve) = (ptrs[k + 1], ptrs[k + 2], ptrs[k + 4]);
        let reals = e.reals();
        let (t0, t1) = match reals[..] {
            [a, b, ..] => (a, b),
            _ => (0.0, 1.0),
        };
        let (Some(a), Some(b)) = (point_of(recs, sv), point_of(recs, ev)) else {
            continue;
        };
        let mut pts: Vec<V3> = vec![a, b];
        if let Some(c) = rec_at(recs, curve) {
            match c.name.as_str() {
                "ellipse-curve" => {
                    let r = c.reals();
                    if r.len() >= 10 {
                        let (ctr, n, maj, ratio) =
                            ([r[0], r[1], r[2]], [r[3], r[4], r[5]], [r[6], r[7], r[8]], r[9]);
                        let min = cross(n, maj);
                        let mut span = t1 - t0;
                        if span.abs() < 1e-12 {
                            span = std::f64::consts::TAU;
                        }
                        let steps = ((span.abs() / std::f64::consts::TAU) * 64.0).ceil().max(2.0)
                            as usize;
                        pts = (0..=steps)
                            .map(|i| {
                                let t = t0 + span * i as f64 / steps as f64;
                                let (s, co) = t.sin_cos();
                                [
                                    ctr[0] + maj[0] * co + min[0] * ratio * s,
                                    ctr[1] + maj[1] * co + min[1] * ratio * s,
                                    ctr[2] + maj[2] * co + min[2] * ratio * s,
                                ]
                            })
                            .collect();
                    }
                }
                "intcurve-curve" => {
                    if let Some(nb) = find_nurbs(c) {
                        let (lo, hi) = nb.range();
                        // The edge's parameters when they lie inside the
                        // curve's range, else all of it.
                        let (u0, u1) = if t0 >= lo - 1e-9 && t1 <= hi + 1e-9 && t1 > t0 {
                            (t0, t1)
                        } else {
                            (lo, hi)
                        };
                        let steps = 8 * (nb.ctrl.len() - 1).clamp(2, 64);
                        pts = (0..=steps)
                            .map(|i| nb.eval(u0 + (u1 - u0) * i as f64 / steps as f64))
                            .collect();
                    }
                }
                _ => {}
            }
        }
        out.push(pts.into_iter().map(place).collect());
    }
    if out.is_empty() {
        // A face with no boundary (a whole torus or sphere) has no edges:
        // show it the way AutoCAD does, by isolines.
        out.extend(isolines(recs).into_iter().map(|l| l.into_iter().map(place).collect()));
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
    let a = if n[0].abs() < 0.9 { [1.0, 0.0, 0.0] } else { [0.0, 1.0, 0.0] };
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
                    out.push((0..=N).map(|k| at(std::f64::consts::TAU * k as f64 / N as f64, q * i as f64)).collect());
                    out.push((0..=N).map(|k| at(q * i as f64, std::f64::consts::TAU * k as f64 / N as f64)).collect());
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
                                    c[j] + rad * (cl * (t.cos() * e1[j] + t.sin() * e2[j]) + sl * pole[j])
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
        assert_eq!(w, vec![vec![[1.0, 2.0, 3.0], [4.0, 6.0, 3.0]]]);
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
        assert!((p[0] - 1.0).abs() < 1e-12 && (p[1] - 2.0).abs() < 1e-12 && (p[2] - 3.0).abs() < 1e-12);
    }

    #[test]
    fn mirrored_characters_decode() {
        // "body" mirrored: 159 - c.
        let enc: Vec<u8> = b"body".iter().map(|&c| 159 - c).collect();
        assert_eq!(decode_sat_blocks(&[enc]), b"body");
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
        for p in w.iter().flatten() {
            let d = ((p[0] * p[0] + p[1] * p[1]).sqrt() - 10.0).powi(2) + p[2] * p[2];
            assert!((d - 4.0).abs() < 1e-9, "{p:?}");
        }
    }

    #[test]
    fn modeller_types() {
        assert!(is_modeller_type("EXTRUDEDSURFACE"));
        assert!(is_modeller_type("LOFTEDSURFACE"));
        assert!(is_modeller_type("3DSOLID"));
        assert!(!is_modeller_type("LINE"));
    }
}
