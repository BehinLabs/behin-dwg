//! Faces of a boundary representation as triangles with normals, for the
//! shaded view.
//!
//! Planar faces are triangulated in their plane (holes included). Cylinders,
//! cones, spheres and tori are triangulated in the surface's own (u, v)
//! parameters: a patch that fills its parameter rectangle (or a band around
//! a full turn) becomes a grid of points on the surface, anything else is
//! triangulated from its boundary points. Other surfaces (splines) are
//! treated as flat, which is only right for gentle ones.

use dwg::acis::{Face, Surface, V3};
use rayon::prelude::*;

/// Which of `tris` (each three view-space points: x, y and depth toward the
/// viewer) can be seen: the triangles are rasterised into a depth buffer and
/// the ones that own no pixel are hidden. Triangles too small to own a pixel
/// are kept when their middle is not behind what is there. The buffer has at
/// most about `budget` pixels, so very fine detail under a pixel of it is
/// judged by its middle only.
pub fn visible(tris: &[[[f64; 3]; 3]], budget: usize) -> (Vec<bool>, Depth) {
    let n = tris.len();
    if n == 0 {
        return (Vec::new(), Depth::default());
    }
    let (mut lo, mut hi) = ([f64::MAX; 3], [f64::MIN; 3]);
    for t in tris {
        for p in t {
            for k in 0..3 {
                lo[k] = lo[k].min(p[k]);
                hi[k] = hi[k].max(p[k]);
            }
        }
    }
    let (w, h) = ((hi[0] - lo[0]).max(1e-9), (hi[1] - lo[1]).max(1e-9));
    // Pixels per unit.
    let s = ((budget as f64) / (w * h)).sqrt().min(4096.0 / w.max(h));
    let (nx, ny) = (
        ((w * s).ceil() as usize).clamp(1, 4096) + 1,
        ((h * s).ceil() as usize).clamp(1, 4096) + 1,
    );
    let mut zbuf = vec![f32::MIN; nx * ny];
    let mut ids = vec![u32::MAX; nx * ny];
    let to_px = |p: &[f64; 3]| [(p[0] - lo[0]) * s, (p[1] - lo[1]) * s];
    // Per triangle: its pixel box and the steps of its barycentric weights
    // and depth, all linear in the pixel.
    struct Setup {
        id: u32,
        x0: usize,
        x1: usize,
        y0: usize,
        y1: usize,
        // Values at pixel (x0, y0): weights l0, l1 and depth z.
        start: [f64; 3],
        // Steps in x then in y: l0, l1, z.
        dx: [f64; 3],
        dy: [f64; 3],
    }
    let setups: Vec<Setup> = tris
        .par_iter()
        .enumerate()
        .filter_map(|(id, t)| {
            let (a, b, c) = (to_px(&t[0]), to_px(&t[1]), to_px(&t[2]));
            let den = (b[1] - c[1]) * (a[0] - c[0]) + (c[0] - b[0]) * (a[1] - c[1]);
            if den.abs() < 1e-12 {
                return None;
            }
            let x0 = a[0].min(b[0]).min(c[0]).floor().max(0.0) as usize;
            let x1 = (a[0].max(b[0]).max(c[0]).ceil() as usize).min(nx - 1);
            let y0 = a[1].min(b[1]).min(c[1]).floor().max(0.0) as usize;
            let y1 = (a[1].max(b[1]).max(c[1]).ceil() as usize).min(ny - 1);
            if x0 > x1 || y0 > y1 {
                return None;
            }
            let inv = 1.0 / den;
            let (d0x, d0y) = ((b[1] - c[1]) * inv, (c[0] - b[0]) * inv);
            let (d1x, d1y) = ((c[1] - a[1]) * inv, (a[0] - c[0]) * inv);
            let (z0, z1, z2) = (t[0][2], t[1][2], t[2][2]);
            let dzx = d0x * (z0 - z2) + d1x * (z1 - z2);
            let dzy = d0y * (z0 - z2) + d1y * (z1 - z2);
            let (px, py) = (x0 as f64 + 0.5 - c[0], y0 as f64 + 0.5 - c[1]);
            let (l0, l1) = (d0x * px + d0y * py, d1x * px + d1y * py);
            let z = l0 * z0 + l1 * z1 + (1.0 - l0 - l1) * z2;
            Some(Setup {
                id: id as u32,
                x0,
                x1,
                y0,
                y1,
                start: [l0, l1, z],
                dx: [d0x, d1x, dzx],
                dy: [d0y, d1y, dzy],
            })
        })
        .collect();
    // Bands of rows, one per task: each owns its part of the buffers.
    const BAND: usize = 16;
    let mut buckets: Vec<Vec<u32>> = vec![Vec::new(); ny.div_ceil(BAND)];
    for (k, sp) in setups.iter().enumerate() {
        for b in &mut buckets[sp.y0 / BAND..=sp.y1 / BAND] {
            b.push(k as u32);
        }
    }
    {
        zbuf.par_chunks_mut(BAND * nx)
            .zip(ids.par_chunks_mut(BAND * nx))
            .enumerate()
            .for_each(|(bi, (zb, ib))| {
                let (band_y0, band_y1) = (bi * BAND, bi * BAND + zb.len() / nx - 1);
                for &k in &buckets[bi] {
                    let sp = &setups[k as usize];
                    let ys = sp.y0.max(band_y0);
                    let k = (ys - sp.y0) as f64;
                    let mut l0r = sp.start[0] + sp.dy[0] * k;
                    let mut l1r = sp.start[1] + sp.dy[1] * k;
                    let mut zr = sp.start[2] + sp.dy[2] * k;
                    for y in ys..=sp.y1.min(band_y1) {
                        let (mut l0, mut l1, mut z) = (l0r, l1r, zr);
                        let row = (y - band_y0) * nx;
                        for x in sp.x0..=sp.x1 {
                            let l2 = 1.0 - l0 - l1;
                            if l0 >= -1e-9 && l1 >= -1e-9 && l2 >= -1e-9 {
                                let i = row + x;
                                let zf = z as f32;
                                if zf > zb[i] {
                                    zb[i] = zf;
                                    ib[i] = sp.id;
                                }
                            }
                            l0 += sp.dx[0];
                            l1 += sp.dx[1];
                            z += sp.dx[2];
                        }
                        l0r += sp.dy[0];
                        l1r += sp.dy[1];
                        zr += sp.dy[2];
                    }
                }
            });
    }
    let mut seen = vec![false; n];
    for &i in &ids {
        if (i as usize) < n {
            seen[i as usize] = true;
        }
    }
    // Triangles that own no pixel: kept when their middle is in front of (or
    // within a hair of) what the buffer holds there. Read-only on the buffer,
    // so the triangles are judged in parallel.
    let eps = ((hi[2] - lo[2]) * 1e-4).max(1e-9) as f32;
    let seen: Vec<bool> = tris
        .par_iter()
        .enumerate()
        .map(|(id, t)| {
            if seen[id] {
                return true;
            }
            // Not owning a pixel does not make it hidden (a long sliver owns
            // none at this resolution): it is hidden when points across it
            // are all behind what the buffer holds.
            let m = [
                (t[0][0] + t[1][0] + t[2][0]) / 3.0,
                (t[0][1] + t[1][1] + t[2][1]) / 3.0,
                (t[0][2] + t[1][2] + t[2][2]) / 3.0,
            ];
            let mut samples: Vec<[f64; 3]> = vec![m];
            for k in 0..3 {
                for w in [0.85, 0.5] {
                    samples.push(std::array::from_fn(|j| m[j] * (1.0 - w) + t[k][j] * w));
                }
                let nk = (k + 1) % 3;
                samples.push(std::array::from_fn(|j| {
                    (t[k][j] + t[nk][j]) / 2.0 * 0.8 + m[j] * 0.2
                }));
            }
            samples.iter().any(|s: &[f64; 3]| {
                let p = to_px(s);
                let (x, y) = (
                    (p[0].floor().max(0.0) as usize).min(nx - 1),
                    (p[1].floor().max(0.0) as usize).min(ny - 1),
                );
                s[2] as f32 >= zbuf[y * nx + x] - eps
            })
        })
        .collect();
    let depth = Depth {
        lo: [lo[0], lo[1]],
        s,
        nx,
        ny,
        eps: ((hi[2] - lo[2]) * 2e-3).max(1e-9) as f32,
        zbuf,
    };
    (seen, depth)
}

/// The depth buffer of [`visible`]: what is in front at each pixel.
#[derive(Default)]
pub struct Depth {
    lo: [f64; 2],
    s: f64,
    nx: usize,
    ny: usize,
    eps: f32,
    zbuf: Vec<f32>,
}

impl Depth {
    /// Pixels per view unit.
    pub fn scale(&self) -> f64 {
        self.s
    }

    /// Whether a point (view x, y and depth) is behind a surface. A point
    /// next to a pixel with nothing nearer is never hidden, so edges lying
    /// on a surface or on its outline stay.
    pub fn hidden(&self, p: [f64; 3]) -> bool {
        if self.zbuf.is_empty() {
            return false;
        }
        let x = ((p[0] - self.lo[0]) * self.s).floor();
        let y = ((p[1] - self.lo[1]) * self.s).floor();
        if x < 0.0 || y < 0.0 || x >= self.nx as f64 || y >= self.ny as f64 {
            return false;
        }
        let (x, y) = (x as usize, y as usize);
        let z = p[2] as f32 + self.eps;
        for yy in y.saturating_sub(1)..=(y + 1).min(self.ny - 1) {
            for xx in x.saturating_sub(1)..=(x + 1).min(self.nx - 1) {
                if self.zbuf[yy * self.nx + xx] <= z {
                    return false;
                }
            }
        }
        true
    }
}

/// A triangle and the unit normal of the surface at its middle.
#[derive(Debug, Clone, Copy)]
pub struct Tri {
    pub p: [V3; 3],
    pub n: V3,
}

const TAU: f64 = std::f64::consts::TAU;

fn sub(a: V3, b: V3) -> V3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn add(a: V3, b: V3) -> V3 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}
fn mul(a: V3, k: f64) -> V3 {
    [a[0] * k, a[1] * k, a[2] * k]
}
fn dot(a: V3, b: V3) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn cross(a: V3, b: V3) -> V3 {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}
fn unit(a: V3) -> V3 {
    let l = dot(a, a).sqrt();
    if l > 1e-300 { mul(a, 1.0 / l) } else { a }
}

/// A unit vector perpendicular to `n`.
fn perpendicular(n: V3) -> V3 {
    let a = if n[0].abs() < 0.9 {
        [1.0, 0.0, 0.0]
    } else {
        [0.0, 1.0, 0.0]
    };
    unit(cross(n, a))
}

/// The normal of a polygon (Newell's method), not normalised.
fn newell(pts: &[V3]) -> V3 {
    let mut n = [0.0; 3];
    for i in 0..pts.len() {
        let (a, b) = (pts[i], pts[(i + 1) % pts.len()]);
        n[0] += (a[1] - b[1]) * (a[2] + b[2]);
        n[1] += (a[2] - b[2]) * (a[0] + b[0]);
        n[2] += (a[0] - b[0]) * (a[1] + b[1]);
    }
    n
}

fn area2(p: &[[f64; 2]]) -> f64 {
    let mut s = 0.0;
    for i in 0..p.len() {
        let (a, b) = (p[i], p[(i + 1) % p.len()]);
        s += a[0] * b[1] - a[1] * b[0];
    }
    s / 2.0
}

/// Triangulate `rings` (an outer ring and holes, as 2D points) with their 3D
/// points alongside; the triangles are pushed with the normal `n`.
fn earcut_rings(rings2: &[Vec<[f64; 2]>], rings3: &[Vec<V3>], n: V3, out: &mut Vec<Tri>) {
    // The ring with the largest area is the outer one, first.
    let Some(outer) = (0..rings2.len())
        .max_by(|&a, &b| area2(&rings2[a]).abs().total_cmp(&area2(&rings2[b]).abs()))
    else {
        return;
    };
    let mut order = vec![outer];
    order.extend((0..rings2.len()).filter(|&i| i != outer));
    let mut data: Vec<f64> = Vec::new();
    let mut pts3: Vec<V3> = Vec::new();
    let mut holes: Vec<usize> = Vec::new();
    for (k, &i) in order.iter().enumerate() {
        if k > 0 {
            holes.push(pts3.len());
        }
        for (p2, p3) in rings2[i].iter().zip(&rings3[i]) {
            data.extend_from_slice(p2);
            pts3.push(*p3);
        }
    }
    if pts3.len() < 3 || pts3.len() > 100_000 {
        return;
    }
    if let Ok(idx) = earcutr::earcut(&data, &holes, 2) {
        for t in idx.as_chunks::<3>().0 {
            out.push(Tri {
                p: [pts3[t[0]], pts3[t[1]], pts3[t[2]]],
                n,
            });
        }
    }
}

fn planar(face: &Face, normal: V3, out: &mut Vec<Tri>) {
    let n = unit(normal);
    if dot(n, n) < 0.5 {
        return;
    }
    let e1 = perpendicular(n);
    let e2 = cross(n, e1);
    let o = face.loops[0][0];
    let rings2: Vec<Vec<[f64; 2]>> = face
        .loops
        .iter()
        .map(|l| {
            l.iter()
                .map(|&p| {
                    let d = sub(p, o);
                    [dot(d, e1), dot(d, e2)]
                })
                .collect()
        })
        .collect();
    earcut_rings(&rings2, &face.loops, n, out);
}

/// How a curved surface maps points to parameters and back.
struct Param {
    uv: Box<dyn Fn(V3) -> [f64; 2]>,
    eval: Box<dyn Fn(f64, f64) -> V3>,
    normal: Box<dyn Fn(V3) -> V3>,
    periodic_v: bool,
    /// Grid steps per radian of v (0: one step across).
    v_steps_per_turn: f64,
}

fn param_of(face: &Face) -> Option<Param> {
    match face.surface {
        Surface::Cone {
            center,
            axis,
            major,
            ratio,
            ..
        } => {
            let r0 = dot(major, major).sqrt();
            if r0 <= 0.0 {
                return None;
            }
            let e1 = mul(major, 1.0 / r0);
            let e2 = cross(axis, e1);
            let ratio = if ratio.is_finite() && ratio > 1e-9 {
                ratio
            } else {
                1.0
            };
            // The radius along the axis, fitted to the boundary: a cylinder
            // is constant, a cone is linear.
            let (mut n, mut sh, mut sr, mut shh, mut shr) = (0.0, 0.0, 0.0, 0.0, 0.0);
            for p in face.loops.iter().flatten() {
                let rel = sub(*p, center);
                let h = dot(rel, axis);
                let r = dot(sub(rel, mul(axis, h)), sub(rel, mul(axis, h))).sqrt();
                n += 1.0;
                sh += h;
                sr += r;
                shh += h * h;
                shr += h * r;
            }
            let den = n * shh - sh * sh;
            let (k, r_at0) = if den.abs() > 1e-9 * (1.0 + shh.abs()) {
                let k = (n * shr - sh * sr) / den;
                (k, (sr - k * sh) / n)
            } else {
                (0.0, sr / n)
            };
            Some(Param {
                uv: Box::new(move |p| {
                    let rel = sub(p, center);
                    let h = dot(rel, axis);
                    let rad = sub(rel, mul(axis, h));
                    [dot(rad, e2).atan2(dot(rad, e1) * ratio), h]
                }),
                eval: Box::new(move |u, h| {
                    let r = r_at0 + k * h;
                    let (s, c) = u.sin_cos();
                    add(
                        add(center, mul(axis, h)),
                        add(mul(e1, r * c), mul(e2, r * s * ratio)),
                    )
                }),
                normal: Box::new(move |p| {
                    let rel = sub(p, center);
                    let h = dot(rel, axis);
                    unit(sub(rel, mul(axis, h)))
                }),
                periodic_v: false,
                v_steps_per_turn: 0.0,
            })
        }
        Surface::Sphere {
            center,
            radius,
            uvec,
            pole,
        } => {
            if radius <= 0.0 {
                return None;
            }
            // A dome (a trimmed cap) is parametrised about its own crown, so
            // its outline does not run across the poles or the seam: the
            // crown is the direction from the centre to the rim's centre.
            // The dome is parametrised about its axis: the loop farthest from
            // the centre (the rim, or a hole at the crown) gives it.
            let mut pole = pole;
            let mut uvec = uvec;
            let far = face
                .loops
                .iter()
                .filter(|l| !l.is_empty())
                .map(|l| {
                    let n = l.len() as f64;
                    let m = l.iter().fold([0.0; 3], |a, p| add(a, *p));
                    sub(mul(m, 1.0 / n), center)
                })
                .max_by(|a, b| dot(*a, *a).total_cmp(&dot(*b, *b)));
            if let Some(off) = far.filter(|o| dot(*o, *o) > 1e-18) {
                let crown = unit(off);
                if dot(crown, pole).abs() < 0.5 {
                    pole = crown;
                    uvec = perpendicular(crown);
                }
            }
            let e1 = unit(sub(uvec, mul(pole, dot(uvec, pole))));
            let e1 = if dot(e1, e1) > 0.5 {
                e1
            } else {
                perpendicular(pole)
            };
            let e2 = cross(pole, e1);
            Some(Param {
                uv: Box::new(move |p| {
                    let rel = sub(p, center);
                    let lat = (dot(rel, pole) / radius).clamp(-1.0, 1.0).asin();
                    [dot(rel, e2).atan2(dot(rel, e1)), lat]
                }),
                eval: Box::new(move |lon, lat| {
                    let (sl, cl) = lat.sin_cos();
                    let (so, co) = lon.sin_cos();
                    add(
                        center,
                        mul(
                            add(mul(add(mul(e1, co), mul(e2, so)), cl), mul(pole, sl)),
                            radius,
                        ),
                    )
                }),
                normal: Box::new(move |p| unit(sub(p, center))),
                periodic_v: false,
                v_steps_per_turn: 48.0 / TAU,
            })
        }
        Surface::Torus {
            center,
            axis,
            major,
            minor,
            uvec,
        } => {
            if minor == 0.0 {
                return None;
            }
            let e1 = unit(sub(uvec, mul(axis, dot(uvec, axis))));
            let e1 = if dot(e1, e1) > 0.5 {
                e1
            } else {
                perpendicular(axis)
            };
            let e2 = cross(axis, e1);
            Some(Param {
                uv: Box::new(move |p| {
                    let rel = sub(p, center);
                    let lon = dot(rel, e2).atan2(dot(rel, e1));
                    let (so, co) = lon.sin_cos();
                    let dir = add(mul(e1, co), mul(e2, so));
                    let w = sub(rel, mul(dir, major));
                    // Divided by the minor radius, so a negative one maps back.
                    [lon, (dot(w, axis) / minor).atan2(dot(w, dir) / minor)]
                }),
                eval: Box::new(move |lon, lat| {
                    let (so, co) = lon.sin_cos();
                    let dir = add(mul(e1, co), mul(e2, so));
                    let (sl, cl) = lat.sin_cos();
                    add(
                        center,
                        add(mul(dir, major + minor * cl), mul(axis, minor * sl)),
                    )
                }),
                normal: Box::new(move |p| {
                    let rel = sub(p, center);
                    let lon = dot(rel, e2).atan2(dot(rel, e1));
                    let (so, co) = lon.sin_cos();
                    mul(
                        unit(sub(rel, mul(add(mul(e1, co), mul(e2, so)), major))),
                        minor.signum(),
                    )
                }),
                periodic_v: true,
                v_steps_per_turn: 48.0 / TAU,
            })
        }
        _ => None,
    }
}

/// Make a loop of angles continuous (no jumps of a turn).
fn unwrap_loop(uv: &mut [[f64; 2]], dim: usize) {
    for i in 1..uv.len() {
        let d = uv[i][dim] - uv[i - 1][dim];
        uv[i][dim] -= TAU * (d / TAU).round();
    }
}

/// A band between two loops that each wind once around the parameter's
/// pole (a dome cut by a hole, or a cap with its rim): the columns of the
/// longitude, each filled from the lower loop's latitude to the upper's.
/// Returns false when the loops are not such curves.
fn band_between(loops: &[Vec<[f64; 2]>], prm: &Param, sphere: bool, out: &mut Vec<Tri>) -> bool {
    const TWO_PI: f64 = std::f64::consts::TAU;
    // Each loop as (longitude in [0, 2π), latitude) sorted by longitude.
    let mut curves: Vec<Vec<[f64; 2]>> = Vec::new();
    for l in loops {
        let mut c: Vec<[f64; 2]> = l.iter().map(|p| [p[0].rem_euclid(TWO_PI), p[1]]).collect();
        c.sort_by(|a, b| a[0].total_cmp(&b[0]));
        if c.len() < 3 {
            return false;
        }
        // It must go all the way round (no gap in longitude).
        let mut gap = c[0][0] + TWO_PI - c[c.len() - 1][0];
        for w in c.windows(2) {
            gap = gap.max(w[1][0] - w[0][0]);
        }
        if gap > 0.5 {
            return false;
        }
        curves.push(c);
    }
    let lat_at = |c: &[[f64; 2]], t: f64| -> f64 {
        let k = c.partition_point(|p| p[0] <= t);
        // Before the first point or after the last, the span wraps.
        let (a, b) = if k == 0 || k == c.len() {
            (c[c.len() - 1], c[0])
        } else {
            (c[k - 1], c[k])
        };
        let span = if b[0] >= a[0] {
            b[0] - a[0]
        } else {
            b[0] + TWO_PI - a[0]
        };
        if span <= 1e-12 {
            return a[1];
        }
        let f = ((t - a[0]).rem_euclid(TWO_PI) / span).clamp(0.0, 1.0);
        a[1] + (b[1] - a[1]) * f
    };
    let mean = |c: &[[f64; 2]]| c.iter().map(|p| p[1]).sum::<f64>() / c.len() as f64;
    let (m0, m1) = (mean(&curves[0]), mean(&curves[1]));
    let (lower, upper) = if m0 <= m1 {
        (&curves[0], &curves[1])
    } else {
        (&curves[1], &curves[0])
    };
    // The grid follows the loops: their longitude samples and their latitude
    // span (a small rung gets a few cells, a dome gets many).
    let points = curves.iter().map(|c| c.len()).max().unwrap_or(0);
    let (vlo, vhi) = curves
        .iter()
        .flatten()
        .fold((f64::MAX, f64::MIN), |m, p| (m.0.min(p[1]), m.1.max(p[1])));
    let (nu, nv) = if sphere {
        (
            (points / 4).clamp(8, 128),
            ((vhi - vlo) * 12.0).ceil().clamp(2.0, 24.0) as usize,
        )
    } else {
        (
            (points / 8).clamp(8, 48),
            ((vhi - vlo) * 4.0).ceil().clamp(2.0, 8.0) as usize,
        )
    };
    let grid = |i: usize, j: usize| -> ([f64; 3], [f64; 3]) {
        let t = TWO_PI * i as f64 / nu as f64;
        let (lo, hi) = (lat_at(lower, t), lat_at(upper, t));
        let v = lo + (hi - lo) * j as f64 / nv as f64;
        ((prm.eval)(t, v), [0.0; 3])
    };
    let mut any = false;
    for i in 0..nu {
        for j in 0..nv {
            let (a, _) = grid(i, j);
            let (b, _) = grid(i + 1, j);
            let (c, _) = grid(i + 1, j + 1);
            let (d, _) = grid(i, j + 1);
            if (a[0] - b[0]).abs() + (a[1] - b[1]).abs() + (a[2] - b[2]).abs() < 1e-12
                && (c[0] - d[0]).abs() + (c[1] - d[1]).abs() + (c[2] - d[2]).abs() < 1e-12
            {
                continue;
            }
            for p in [[a, b, c], [a, c, d]] {
                let mid = mul(add(add(p[0], p[1]), p[2]), 1.0 / 3.0);
                out.push(Tri {
                    p,
                    n: (prm.normal)(mid),
                });
                any = true;
            }
        }
    }
    any
}

fn curved(face: &Face, prm: &Param, out: &mut Vec<Tri>) {
    let mut loops_uv: Vec<Vec<[f64; 2]>> = face
        .loops
        .iter()
        .map(|l| l.iter().map(|&p| (prm.uv)(p)).collect())
        .collect();
    for l in &mut loops_uv {
        unwrap_loop(l, 0);
        if prm.periodic_v {
            unwrap_loop(l, 1);
        }
    }
    // Put the loops one turn apart at most.
    let anchor = loops_uv[0][0];
    for l in loops_uv.iter_mut().skip(1) {
        let shift = TAU * ((anchor[0] - l[0][0]) / TAU).round();
        for p in l.iter_mut() {
            p[0] += shift;
        }
    }
    let (mut lo, mut hi) = ([f64::MAX; 2], [f64::MIN; 2]);
    for p in loops_uv.iter().flatten() {
        for k in 0..2 {
            lo[k] = lo[k].min(p[k]);
            hi[k] = hi[k].max(p[k]);
        }
    }
    let (mut du, dv) = (hi[0] - lo[0], hi[1] - lo[1]);
    let areas: Vec<f64> = loops_uv.iter().map(|l| area2(l).abs()).collect();
    let outer_area = areas.iter().cloned().fold(0.0, f64::max);
    // Circles around a full turn at constant v bound a band; a single loop
    // that fills its parameter rectangle is a patch.
    let band = loops_uv.len() >= 2
        && du >= 0.98 * TAU
        && loops_uv.iter().all(|l| {
            let (a, b) = l
                .iter()
                .fold((f64::MAX, f64::MIN), |m, p| (m.0.min(p[1]), m.1.max(p[1])));
            b - a < 1e-6 * (1.0 + dv.abs())
        });
    if band {
        // The loops do not repeat their first point: close the turn.
        du = TAU;
    }
    let patch = loops_uv.len() == 1 && du > 1e-9 && dv > 1e-12 && outer_area >= 0.9 * du * dv;
    // A torus's two rings bound the arc of the tube that holds the tread
    // (the outer equator, at half a turn for a negative minor radius).
    let (lo, dv) = match face.surface {
        Surface::Torus { minor, .. } if band && loops_uv.len() == 2 => {
            let vout = if minor >= 0.0 {
                0.0
            } else {
                std::f64::consts::PI
            };
            let (vl, vh) = (lo[1], hi[1]);
            if vl <= vout && vout <= vh {
                (lo, dv)
            } else {
                ([lo[0], vh], vl + TAU - vh)
            }
        }
        _ => (lo, dv),
    };
    if (band || patch) && du > 1e-9 {
        let nu = ((du / TAU * 48.0).ceil() as usize).clamp(1, 256);
        let nv = ((dv * prm.v_steps_per_turn).ceil() as usize).clamp(1, 128);
        let pt = |i: usize, j: usize| {
            (prm.eval)(
                lo[0] + du * i as f64 / nu as f64,
                lo[1] + dv * j as f64 / nv as f64,
            )
        };
        for i in 0..nu {
            for j in 0..nv {
                let (a, b, c, d) = (pt(i, j), pt(i + 1, j), pt(i + 1, j + 1), pt(i, j + 1));
                for p in [[a, b, c], [a, c, d]] {
                    let mid = mul(add(add(p[0], p[1]), p[2]), 1.0 / 3.0);
                    out.push(Tri {
                        p,
                        n: (prm.normal)(mid),
                    });
                }
            }
        }
        return;
    }
    // Two loops that each go round the pole: a band between them.
    if loops_uv.len() == 2
        && band_between(
            &loops_uv,
            prm,
            matches!(face.surface, Surface::Sphere { .. }),
            out,
        )
    {
        return;
    }
    // A trimmed patch: the parameter grid's cells whose centres lie inside
    // the boundary (an ear-clip of a long, thin boundary makes slivers).
    let mut tris = Vec::new();
    trimmed_grid(&RingIndex::new(&loops_uv), prm, lo, [du, dv], &mut tris);
    if tris.is_empty() {
        earcut_rings(&loops_uv, &face.loops, [0.0, 0.0, 1.0], &mut tris);
    }
    for mut t in tris {
        let mid = mul(add(add(t.p[0], t.p[1]), t.p[2]), 1.0 / 3.0);
        t.n = (prm.normal)(mid);
        out.push(t);
    }
}

/// The edges of a set of rings, binned by their v range: the even-odd test
/// of a point only reads the edges whose bin holds its v.
struct RingIndex {
    lo_v: f64,
    hi_v: f64,
    bin_h: f64,
    bins: Vec<Vec<[f64; 4]>>,
}

impl RingIndex {
    const BINS: usize = 256;

    fn new(rings: &[Vec<[f64; 2]>]) -> RingIndex {
        let (mut lo_v, mut hi_v) = (f64::MAX, f64::MIN);
        for r in rings {
            for p in r {
                lo_v = lo_v.min(p[1]);
                hi_v = hi_v.max(p[1]);
            }
        }
        if lo_v > hi_v {
            return RingIndex {
                lo_v: 0.0,
                hi_v: 0.0,
                bin_h: 1.0,
                bins: vec![Vec::new(); Self::BINS],
            };
        }
        let bin_h = ((hi_v - lo_v) / Self::BINS as f64).max(1e-12);
        let mut bins = vec![Vec::new(); Self::BINS];
        let bin_of = |v: f64| (((v - lo_v) / bin_h) as usize).min(Self::BINS - 1);
        for r in rings {
            let n = r.len();
            for i in 0..n {
                let (a, b) = (r[i], r[(i + 1) % n]);
                if a[1] == b[1] {
                    continue;
                }
                let e = [a[0], a[1], b[0], b[1]];
                for bin in &mut bins[bin_of(a[1].min(b[1]))..=bin_of(a[1].max(b[1]))] {
                    bin.push(e);
                }
            }
        }
        RingIndex {
            lo_v,
            hi_v,
            bin_h,
            bins,
        }
    }

    /// Whether `p` is inside the rings, by the even-odd rule (holes count).
    fn inside(&self, p: [f64; 2]) -> bool {
        if p[1] < self.lo_v || p[1] > self.hi_v {
            return false;
        }
        let bin = (((p[1] - self.lo_v) / self.bin_h) as usize).min(Self::BINS - 1);
        let mut inside = false;
        for &[ax, ay, bx, by] in &self.bins[bin] {
            if (ay > p[1]) != (by > p[1]) && p[0] < ax + (p[1] - ay) * (bx - ax) / (by - ay) {
                inside = !inside;
            }
        }
        inside
    }
}

/// Triangles on a grid over the parameter rectangle `[lo, lo + size]`, kept
/// where the cell's centre is inside the trimmed outline.
fn trimmed_grid(
    rings: &RingIndex,
    prm: &Param,
    lo: [f64; 2],
    size: [f64; 2],
    out: &mut Vec<Tri>,
) {
    let (du, dv) = (size[0], size[1]);
    if du <= 1e-9 || dv <= 1e-12 {
        return;
    }
    let nu = ((du / TAU * 96.0).ceil() as usize).clamp(8, 256);
    let nv = 32;
    for i in 0..nu {
        for j in 0..nv {
            let cell = [
                lo[0] + du * i as f64 / nu as f64,
                lo[1] + dv * j as f64 / nv as f64,
            ];
            refine_cell(rings, prm, cell, [du / nu as f64, dv / nv as f64], 4, out);
        }
    }
}

/// One grid cell at `cell` (its low corner) and `size`. A cell whose corners
/// and centre are all in or all out is kept or dropped whole. A cell on the
/// boundary is split in four, down to `depth` levels, so the boundary
/// follows the loops to a fraction of a cell rather than in whole-cell steps.
fn refine_cell(
    rings: &RingIndex,
    prm: &Param,
    cell: [f64; 2],
    size: [f64; 2],
    depth: u32,
    out: &mut Vec<Tri>,
) {
    let (u0, v0) = (cell[0], cell[1]);
    let (u1, v1) = (u0 + size[0], v0 + size[1]);
    let corners = [[u0, v0], [u1, v0], [u1, v1], [u0, v1]];
    let centre = [(u0 + u1) / 2.0, (v0 + v1) / 2.0];
    let inside_c = rings.inside(centre);
    let mixed = corners.iter().any(|&p| rings.inside(p) != inside_c);
    if mixed && depth > 0 {
        let (hu, hv) = (size[0] / 2.0, size[1] / 2.0);
        for k in 0..4 {
            let sub = [u0 + hu * (k % 2) as f64, v0 + hv * (k / 2) as f64];
            refine_cell(rings, prm, sub, [hu, hv], depth - 1, out);
        }
        return;
    }
    if !inside_c {
        return;
    }
    let (a, b, cc, d) = (
        (prm.eval)(u0, v0),
        (prm.eval)(u1, v0),
        (prm.eval)(u1, v1),
        (prm.eval)(u0, v1),
    );
    for p in [[a, b, cc], [a, cc, d]] {
        let mid = mul(add(add(p[0], p[1]), p[2]), 1.0 / 3.0);
        out.push(Tri {
            p,
            n: (prm.normal)(mid),
        });
    }
}

/// Triangles for a single planar polygon (concave ones included).
pub fn polygon(pts: &[V3], out: &mut Vec<Tri>) {
    match pts.len() {
        0..=2 => {}
        3 => out.push(Tri {
            p: [pts[0], pts[1], pts[2]],
            n: unit(newell(pts)),
        }),
        _ => {
            let face = Face {
                loops: vec![pts.to_vec()],
                surface: Surface::Other,
                reversed: false,
            };
            planar(&face, newell(pts), out);
        }
    }
}

/// Triangles for a face.
pub fn tessellate(face: &Face, out: &mut Vec<Tri>) {
    if face.loops.is_empty() || face.loops[0].len() < 3 {
        return;
    }
    match &face.surface {
        Surface::Plane { normal, .. } => planar(face, *normal, out),
        Surface::Other => {
            // Flat, along the boundary's own plane.
            let outer = face
                .loops
                .iter()
                .max_by_key(|l| l.len())
                .map(|l| newell(l))
                .unwrap_or([0.0, 0.0, 1.0]);
            planar(face, outer, out);
        }
        _ => match param_of(face) {
            Some(prm) => curved(face, &prm, out),
            None => {
                let n = newell(&face.loops[0]);
                planar(face, n, out);
            }
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn square(z: f64) -> Face {
        Face {
            loops: vec![vec![
                [0.0, 0.0, z],
                [4.0, 0.0, z],
                [4.0, 4.0, z],
                [0.0, 4.0, z],
            ]],
            surface: Surface::Plane {
                origin: [0.0, 0.0, z],
                normal: [0.0, 0.0, 1.0],
            },
            reversed: false,
        }
    }

    fn area(t: &[Tri]) -> f64 {
        t.iter()
            .map(|t| {
                let c = cross(sub(t.p[1], t.p[0]), sub(t.p[2], t.p[0]));
                dot(c, c).sqrt() / 2.0
            })
            .sum()
    }

    #[test]
    fn a_square_is_two_triangles() {
        let mut out = Vec::new();
        tessellate(&square(1.0), &mut out);
        assert_eq!(out.len(), 2);
        assert!((area(&out) - 16.0).abs() < 1e-9);
        assert!((out[0].n[2].abs() - 1.0).abs() < 1e-9);
    }

    #[test]
    fn a_hole_is_left_out() {
        let mut f = square(0.0);
        f.loops.push(vec![
            [1.0, 1.0, 0.0],
            [3.0, 1.0, 0.0],
            [3.0, 3.0, 0.0],
            [1.0, 3.0, 0.0],
        ]);
        let mut out = Vec::new();
        tessellate(&f, &mut out);
        assert!((area(&out) - 12.0).abs() < 1e-9);
    }

    #[test]
    fn a_cylinder_side_between_two_circles() {
        // Radius 2, height 5, axis z; the loops are the end circles.
        let circle = |z: f64| -> Vec<V3> {
            (0..64)
                .map(|i| {
                    let t = TAU * i as f64 / 64.0;
                    [2.0 * t.cos(), 2.0 * t.sin(), z]
                })
                .collect()
        };
        let f = Face {
            loops: vec![circle(0.0), circle(5.0)],
            surface: Surface::Cone {
                center: [0.0, 0.0, 0.0],
                axis: [0.0, 0.0, 1.0],
                major: [2.0, 0.0, 0.0],
                ratio: 1.0,
                sin: 0.0,
                cos: 1.0,
            },
            reversed: false,
        };
        let mut out = Vec::new();
        tessellate(&f, &mut out);
        // The lateral area 2πrh, within the polygon's error.
        let want = TAU * 2.0 * 5.0;
        assert!((area(&out) - want).abs() / want < 0.01, "{}", area(&out));
        // Every normal points radially.
        for t in &out {
            assert!(t.n[2].abs() < 1e-9);
        }
    }

    #[test]
    fn a_concave_polygon_keeps_its_area() {
        // An L: 3x3 with a 2x2 notch cut from a corner, area 5.
        let l = [
            [0.0, 0.0, 0.0],
            [3.0, 0.0, 0.0],
            [3.0, 1.0, 0.0],
            [1.0, 1.0, 0.0],
            [1.0, 3.0, 0.0],
            [0.0, 3.0, 0.0],
        ];
        let mut out = Vec::new();
        polygon(&l, &mut out);
        assert!((area(&out) - 5.0).abs() < 1e-9, "{}", area(&out));
    }

    #[test]
    fn a_hidden_triangle_is_dropped() {
        // Two parallel squares of two triangles: the far one is covered.
        let sq = |z: f64, s: f64| -> Vec<[[f64; 3]; 3]> {
            vec![
                [[0.0, 0.0, z], [s, 0.0, z], [s, s, z]],
                [[0.0, 0.0, z], [s, s, z], [0.0, s, z]],
            ]
        };
        let mut t = sq(0.0, 2.0);
        t.extend(sq(1.0, 4.0));
        let v = visible(&t, 100_000).0;
        assert_eq!(v, vec![false, false, true, true]);
        // Side by side: both seen.
        let mut u = sq(0.0, 2.0);
        u.extend(
            sq(0.0, 2.0)
                .into_iter()
                .map(|t| t.map(|p| [p[0] + 3.0, p[1], p[2]])),
        );
        assert!(visible(&u, 100_000).0.iter().all(|&b| b));
    }
}
