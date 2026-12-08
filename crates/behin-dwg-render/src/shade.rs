//! Faces of a boundary representation as triangles with normals, for the
//! shaded view.
//!
//! Planar faces are triangulated in their plane (holes included). Cylinders,
//! cones, spheres and tori are triangulated in the surface's own (u, v)
//! parameters: a patch that fills its parameter rectangle (or a band around
//! a full turn) becomes a grid of points on the surface, anything else is
//! triangulated from its boundary points. Other surfaces (splines) are
//! treated as flat, which is only right for gentle ones.

use behin_dwg::acis::{Face, Surface, V3};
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
    /// The corners, in drawing coordinates.
    pub p: [V3; 3],
    /// The unit normal at the middle of the triangle.
    pub n: V3,
    /// The surface normal at each corner, for smooth shading (`None`: flat).
    pub vn: Option<[V3; 3]>,
    /// The colour the model gives the face this triangle came from: an AutoCAD
    /// colour index (1 to 255), 256 for "by layer" and 257 for "by block".
    /// `None` when the model gives the face no colour of its own.
    pub color: Option<u32>,
    /// The material (MATERIAL handle) the model gives that face.
    pub material: Option<u64>,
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
                vn: None,
                color: None,
                material: None,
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
    /// Whether u is an angle that closes after a turn (not for a spline
    /// that does not close in u: its parameters never wrap).
    periodic_u: bool,
    periodic_v: bool,
    /// Grid steps per radian of v (0: one step across).
    v_steps_per_turn: f64,
    /// The v values where the surface closes to a point (a cone's apex, a
    /// sphere's two poles).
    poles: Vec<f64>,
    /// Columns of the fill per turn of u (the grid the boundary refines).
    u_cols: usize,
}

fn param_of(face: &Face) -> Option<Param> {
    if let Surface::Spline(nb) = &face.surface {
        return spline_param(nb);
    }
    match face.surface {
        Surface::Cone {
            center,
            axis,
            major,
            ratio,
            sin,
            cos,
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
            let (mut k, mut r_at0) = if den.abs() > 1e-9 * (1.0 + shh.abs()) {
                let k = (n * shr - sh * sr) / den;
                (k, (sr - k * sh) / n)
            } else {
                (0.0, sr / n)
            };
            // The record gives the radius at the centre (the major axis)
            // and the slope (sin / cos of the half angle): used when the
            // boundary agrees, which a single ring cannot fix by itself.
            let mut apex = None;
            if cos.abs() > 1e-9 && (ratio - 1.0).abs() < 1e-9 {
                let kr = sin / cos;
                let mut err = 0.0;
                for p in face.loops.iter().flatten() {
                    let rel = sub(*p, center);
                    let h = dot(rel, axis);
                    let r = dot(sub(rel, mul(axis, h)), sub(rel, mul(axis, h))).sqrt();
                    err += (r - (r0 + kr * h)).abs();
                }
                if n > 0.0 && err / n <= 0.01 * (sr / n).max(1e-12) {
                    k = kr;
                    r_at0 = r0;
                    if kr.abs() > 1e-9 {
                        apex = Some(-r0 / kr);
                    }
                }
            }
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
                // The gradient of r - r0 - k h: radial, tilted by the slope.
                normal: Box::new(move |p| {
                    let rel = sub(p, center);
                    let h = dot(rel, axis);
                    let radial = unit(sub(rel, mul(axis, h)));
                    unit(sub(radial, mul(axis, k)))
                }),
                periodic_u: true,
                periodic_v: false,
                v_steps_per_turn: 0.0,
                poles: apex.into_iter().collect(),
                u_cols: 96,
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
                periodic_u: true,
                periodic_v: false,
                v_steps_per_turn: 48.0 / TAU,
                poles: vec![-TAU / 4.0, TAU / 4.0],
                u_cols: 96,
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
                    let (x, y, z) = (dot(rel, e1), dot(rel, e2), dot(rel, axis));
                    let phi = y.atan2(x);
                    let rad = x.hypot(y);
                    // Divided by the minor radius, so a negative one maps
                    // back. A tube wider than the ring passes through the
                    // axis: there the point is a half turn round from where
                    // its radius says, and the tube angle follows the other
                    // sign. Whichever of the two lands on the surface.
                    let s = z / minor;
                    let c1 = (rad - major) / minor;
                    let c2 = (-rad - major) / minor;
                    let (r1, r2) = ((c1 * c1 + s * s - 1.0).abs(), (c2 * c2 + s * s - 1.0).abs());
                    if r2 < r1 {
                        [phi + std::f64::consts::PI, s.atan2(c2)]
                    } else {
                        [phi, s.atan2(c1)]
                    }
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
                    // The direction of the point round the axis, from its
                    // own coordinates (no angle and back: the normal is asked
                    // for at every corner). On the axis: along e1, as the
                    // angle of (0, 0) is 0.
                    let (x, y) = (dot(rel, e1), dot(rel, e2));
                    let r = x.hypot(y);
                    let dir = if r > 0.0 {
                        add(mul(e1, x / r), mul(e2, y / r))
                    } else {
                        e1
                    };
                    mul(unit(sub(rel, mul(dir, major))), minor.signum())
                }),
                periodic_u: true,
                periodic_v: true,
                v_steps_per_turn: 48.0 / TAU,
                poles: Vec::new(),
                u_cols: 96,
            })
        }
        _ => None,
    }
}

/// A spline surface in parameters scaled to a turn along u (half a turn
/// when u does not close, so the seam of the periodic u is never crossed)
/// and to one turn along v. A point's parameters are found by the nearest
/// of a sampled grid, polished by a few steps of Gauss-Newton.
/// A fast hasher for keys that are a few words (the points a grid made).
#[derive(Default, Clone, Copy)]
struct Fx(u64);

impl std::hash::Hasher for Fx {
    fn finish(&self) -> u64 {
        self.0
    }
    // A slice of integers (the `[u64; 3]` keys) comes here as its bytes:
    // taken a word at a time, a key is three rounds instead of twenty-four.
    fn write(&mut self, bytes: &[u8]) {
        let (words, rest) = bytes.as_chunks::<8>();
        for w in words {
            self.write_u64(u64::from_ne_bytes(*w));
        }
        for b in rest {
            self.write_u64(*b as u64);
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

fn spline_param(nb: &std::sync::Arc<behin_dwg::acis::NurbsSurface>) -> Option<Param> {
    use std::cell::RefCell;
    let (u0, u1) = nb.range(0);
    let (v0, v1) = nb.range(1);
    if !(u1 > u0 && v1 > v0) {
        return None;
    }
    let su = if nb.periodic[0] { TAU } else { TAU / 2.0 };
    let (ku, kv) = ((u1 - u0) / su, (v1 - v0) / TAU);
    let at = {
        let nb = nb.clone();
        let periodic = nb.periodic;
        move |u: f64, v: f64| {
            // A surface that closes on itself is entered again past its end.
            let u = if periodic[0] { u.rem_euclid(su) } else { u };
            let v = if periodic[1] { v.rem_euclid(TAU) } else { v };
            nb.eval(u0 + u * ku, v0 + v * kv)
        }
    };
    // The point and its two slopes (along the surface's own parameters, not
    // the scaled ones) from one pass over the control points.
    let at_d = {
        let nb = nb.clone();
        let periodic = nb.periodic;
        move |u: f64, v: f64| -> (V3, V3, V3) {
            let u = if periodic[0] { u.rem_euclid(su) } else { u };
            let v = if periodic[1] { v.rem_euclid(TAU) } else { v };
            nb.derivs(u0 + u * ku, v0 + v * kv)
        }
    };
    // Sample grid (in the scaled parameters).
    let (nu, nv) = (4 * nb.spans(0) + 1, 4 * nb.spans(1) + 1);
    let mut grid: Vec<([f64; 2], V3)> = Vec::with_capacity(nu * nv);
    for j in 0..nv {
        for i in 0..nu {
            let (u, v) = (
                su * i as f64 / (nu - 1) as f64,
                TAU * j as f64 / (nv - 1) as f64,
            );
            grid.push(([u, v], at(u, v)));
        }
    }
    let grid = std::sync::Arc::new(grid);
    let closest = {
        let (grid, at) = (grid.clone(), at.clone());
        let at_near = at.clone();
        let periodic = nb.periodic;
        // Gauss-Newton on |S(u, v) - p| from `uv`. The slopes are differences
        // across a hundredth of a grid step, not the surface's own: near a
        // pole, a kink or the seam those lead the search to another point
        // (the water flare of fuente.dwg lost its spread).
        let refine = move |p: V3, mut uv: [f64; 2]| -> [f64; 2] {
            let (hu, hv) = (su / (nu - 1) as f64 * 0.01, TAU / (nv - 1) as f64 * 0.01);
            for _ in 0..6 {
                let s = at(uv[0], uv[1]);
                let su_ = mul(sub(at(uv[0] + hu, uv[1]), at(uv[0] - hu, uv[1])), 0.5 / hu);
                let sv_ = mul(sub(at(uv[0], uv[1] + hv), at(uv[0], uv[1] - hv)), 0.5 / hv);
                let r = sub(p, s);
                let (a, b, c) = (dot(su_, su_), dot(su_, sv_), dot(sv_, sv_));
                let det = a * c - b * b;
                if det.abs() < 1e-30 {
                    break;
                }
                let (e, f) = (dot(su_, r), dot(sv_, r));
                let du = (c * e - b * f) / det;
                let dv = (a * f - b * e) / det;
                // The angle goes round the seam; the other parameter stops at
                // its ends even when it is periodic (wrapping it cut the water
                // flare of fuente.dwg short).
                uv[0] = (uv[0] + du).clamp(0.0, su);
                uv[1] = if periodic[1] {
                    (uv[1] + dv).rem_euclid(TAU)
                } else {
                    (uv[1] + dv).clamp(0.0, TAU)
                };
                if du.abs() < 1e-9 * su && dv.abs() < 1e-9 * TAU {
                    break;
                }
            }
            uv
        };
        // The last answer seeds the next: the points of a boundary come in
        // order, and the search over the whole grid is the slow part.
        let last: std::cell::Cell<Option<[f64; 2]>> = std::cell::Cell::new(None);
        let near = move |p: V3, uv: [f64; 2]| {
            let d = sub(at_near(uv[0], uv[1]), p);
            dot(d, d)
        };
        move |p: V3| -> [f64; 2] {
            let scale = 1.0 + dot(p, p);
            if let Some(seed) = last.get() {
                let uv = refine(p, seed);
                if near(p, uv) < 1e-14 * scale {
                    last.set(Some(uv));
                    return uv;
                }
            }
            let mut best = (f64::MAX, [0.0, 0.0]);
            for (uv, q) in grid.iter() {
                let d = sub(*q, p);
                let d2 = dot(d, d);
                if d2 < best.0 {
                    best = (d2, *uv);
                }
            }
            let uv = refine(p, best.1);
            last.set(Some(uv));
            uv
        }
    };
    let normal_at = {
        let (at, nb) = (at.clone(), nb.clone());
        let periodic = nb.periodic;
        move |uv: [f64; 2]| -> V3 {
            let (hu, hv) = (su * 1e-4, TAU * 1e-4);
            // A periodic parameter is wrapped before it is kept off the seam:
            // a point reached one turn back (u - TAU) must not clamp to u = 0.
            let wu = if periodic[0] {
                uv[0].rem_euclid(su)
            } else {
                uv[0]
            };
            let wv = if periodic[1] {
                uv[1].rem_euclid(TAU)
            } else {
                uv[1]
            };
            let (u, v) = (wu.clamp(hu, su - hu), wv.clamp(hv, TAU - hv));
            // From the derivatives of the surface; where they vanish (a
            // pole of the parametrisation) from a small step around.
            let n = nb.normal(u0 + u * ku, v0 + v * kv);
            let len = dot(n, n).sqrt();
            if len.is_finite() && len > 1e-18 {
                return mul(n, 1.0 / len);
            }
            let du = sub(at(u + hu, v), at(u - hu, v));
            let dv = sub(at(u, v + hv), at(u, v - hv));
            unit(cross(du, dv))
        }
    };
    // Points the grid made keep their parameters, so a corner's normal
    // does not need the search.
    let made: std::rc::Rc<RefCell<MadePoints>> = Default::default();
    let key = |p: V3| [p[0].to_bits(), p[1].to_bits(), p[2].to_bits()];
    Some(Param {
        uv: Box::new(closest.clone()),
        eval: {
            let (at, made) = (at.clone(), made.clone());
            let periodic = nb.periodic;
            Box::new(move |u, v| {
                use std::collections::hash_map::Entry;
                // The point and, from the same pass, the normal `normal_at`
                // would give it: every point made here becomes a corner whose
                // normal is asked. Where `normal_at` would move the parameters
                // off an end, or fall back to steps around, it is left to it.
                let (hu, hv) = (su * 1e-4, TAU * 1e-4);
                let wu = if periodic[0] { u.rem_euclid(su) } else { u };
                let wv = if periodic[1] { v.rem_euclid(TAU) } else { v };
                let (p, n) = if (hu..=su - hu).contains(&wu) && (hv..=TAU - hv).contains(&wv) {
                    let (s, du, dv) = at_d(u, v);
                    if s == [0.0; 3] && du == [0.0; 3] && dv == [0.0; 3] {
                        // The weights cancel: `eval` has its own answer.
                        (at(u, v), None)
                    } else {
                        let n = cross(du, dv);
                        let len = dot(n, n).sqrt();
                        (
                            s,
                            (len.is_finite() && len > 1e-18).then(|| mul(n, 1.0 / len)),
                        )
                    }
                } else {
                    (at(u, v), None)
                };
                // A point made again at the same parameters keeps the normal
                // it has (writing it afresh made every corner's normal again,
                // fourteen million of them on SCANIA S H.dwg); one reached at
                // other parameters (a pole, the seam) takes the new ones.
                match made.borrow_mut().entry(key(p)) {
                    Entry::Occupied(mut e) => {
                        if e.get().0 != [u, v] {
                            e.insert(([u, v], n));
                        } else if e.get().1.is_none() {
                            e.get_mut().1 = n;
                        }
                    }
                    Entry::Vacant(e) => {
                        e.insert(([u, v], n));
                    }
                }
                p
            })
        },
        normal: {
            let made = made.clone();
            Box::new(move |p| {
                // Each corner is asked for many times (by every triangle
                // that meets there): the normal is made once.
                let known = made.borrow().get(&key(p)).copied();
                match known {
                    Some((_, Some(n))) => n,
                    Some((uv, None)) => {
                        let n = normal_at(uv);
                        made.borrow_mut().insert(key(p), (uv, Some(n)));
                        n
                    }
                    None => normal_at(closest(p)),
                }
            })
        },
        periodic_u: nb.periodic[0],
        // A surface of revolution closes in v: a face across the seam has its
        // boundary at v = 0 on one side and 2 pi on the other, and unless the
        // loops are unwrapped the fill covers the whole turn.
        periodic_v: nb.periodic[1],
        // A one-span arc (a bent pipe) still needs a round outline, and a
        // surface of revolution as round as the circles it meets: a polygon
        // of 32 sides leaves cracks against them.
        v_steps_per_turn: (4 * nb.spans(1)).max(if nb.periodic[1] { 256 } else { 32 }) as f64 / TAU,
        poles: Vec::new(),
        u_cols: (8 * nb.spans(0)).max(96),
    })
}

/// Make a loop of angles continuous (no jumps of a turn).
fn unwrap_loop(uv: &mut [[f64; 2]], dim: usize) {
    for i in 1..uv.len() {
        let d = uv[i][dim] - uv[i - 1][dim];
        uv[i][dim] -= TAU * (d / TAU).round();
    }
}

/// Grid points already made, by coordinate bits: parameters and normal.
type MadePoints = std::collections::HashMap<[u64; 3], ([f64; 2], Option<V3>), FxBuild>;

/// A grid of `nu` x `nv` cells over `[u0, u0 + du] x [v0, v0 + dv]` (the
/// extents may be negative), cells collapsed to a point left out.
#[allow(clippy::too_many_arguments)] // a grid's origin, extents and counts read best flat
fn grid_patch(
    prm: &Param,
    u0: f64,
    du: f64,
    v0: f64,
    dv: f64,
    nu: usize,
    nv: usize,
    out: &mut Vec<Tri>,
) {
    let pt = |i: usize, j: usize| {
        (prm.eval)(
            u0 + du * i as f64 / nu as f64,
            v0 + dv * j as f64 / nv as f64,
        )
    };
    for i in 0..nu {
        for j in 0..nv {
            let (a, b, c, d) = (pt(i, j), pt(i + 1, j), pt(i + 1, j + 1), pt(i, j + 1));
            for p in [[a, b, c], [a, c, d]] {
                let e = |x: V3, y: V3| (0..3).map(|k| (x[k] - y[k]).abs()).sum::<f64>();
                if e(p[0], p[1]) + e(p[1], p[2]) + e(p[2], p[0]) < 1e-12 {
                    continue;
                }
                let mid = mul(add(add(p[0], p[1]), p[2]), 1.0 / 3.0);
                out.push(Tri {
                    p,
                    n: (prm.normal)(mid),
                    vn: None,
                    color: None,
                    material: None,
                });
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Trimmed regions by crossing parity

/// The region a face covers in its surface's (u, v) parameters, known by
/// its boundary loops alone. u is periodic (a turn), v is too for a torus.
///
/// Whether a point is inside is the parity of the loop edges crossed on
/// any path from a point known to be inside, so there are no rays to
/// infinity and no special cases for rings round a pole or tube. The point
/// known to be inside is found from the neighbouring plane (see
/// [`Face::rim_out`]) or from the loops' orientation.
struct Domain {
    /// The loops' edges, lifted: (u0, v0, u1, v1). A loop that goes round
    /// the surface ends a turn from where it began.
    segs: Vec<[f64; 4]>,
    /// The edges that cover each bin of u (mod a turn).
    bins: Vec<Vec<u32>>,
    periodic_v: bool,
    /// The v range of the strip: the lowest and highest v of the loops, or
    /// of the poles beyond them. Periodic v: `floor` to `floor` + a turn.
    floor: f64,
    ceil: f64,
    /// The u (in [0, turn)) where the line at `floor` crosses an edge.
    base: Vec<f64>,
    /// Whether the line at `floor` is inside at u = 0.
    s0: bool,
}

const UBINS: usize = 256;

fn wrap_turn(x: f64) -> f64 {
    x - TAU * (x / TAU).round()
}

impl Domain {
    fn new(
        loops: &[Vec<[f64; 2]>],
        periodic_u: bool,
        periodic_v: bool,
        floor: f64,
        ceil: f64,
    ) -> Domain {
        let mut segs = Vec::new();
        for l in loops {
            let n = l.len();
            for i in 0..n {
                let (a, b) = (l[i], l[(i + 1) % n]);
                let du = if periodic_u {
                    wrap_turn(b[0] - a[0])
                } else {
                    b[0] - a[0]
                };
                let dv = if periodic_v {
                    wrap_turn(b[1] - a[1])
                } else {
                    b[1] - a[1]
                };
                // Within a loop the points are continuous already; only the
                // closing edge can be a turn away.
                let (du, dv) = if i + 1 < n {
                    (b[0] - a[0], b[1] - a[1])
                } else {
                    (du, dv)
                };
                segs.push([a[0], a[1], a[0] + du, a[1] + dv]);
            }
        }
        let mut bins = vec![Vec::new(); UBINS];
        for (k, g) in segs.iter().enumerate() {
            let (lo, hi) = (g[0].min(g[2]), g[0].max(g[2]));
            if hi - lo >= TAU {
                for b in &mut bins {
                    b.push(k as u32);
                }
                continue;
            }
            // The bins the span covers, going round the turn if need be.
            let to_bin =
                |u: f64| ((u.rem_euclid(TAU) / TAU * UBINS as f64) as usize).min(UBINS - 1);
            let (b0, b1) = (to_bin(lo), to_bin(hi));
            if b0 <= b1 && (hi - lo) < TAU / 2.0 {
                for b in &mut bins[b0..=b1] {
                    b.push(k as u32);
                }
            } else {
                let mut b = b0;
                loop {
                    bins[b].push(k as u32);
                    if b == b1 {
                        break;
                    }
                    b = (b + 1) % UBINS;
                }
            }
        }
        let mut d = Domain {
            segs,
            bins,
            periodic_v,
            floor,
            ceil,
            base: Vec::new(),
            s0: false,
        };
        d.base = d.base_crossings();
        d
    }

    /// Where the line at `floor` crosses the edges (u mod a turn, sorted).
    fn base_crossings(&self) -> Vec<f64> {
        let mut out = Vec::new();
        for g in &self.segs {
            if g[1] == g[3] {
                continue;
            }
            let (lo, hi) = (g[1].min(g[3]), g[1].max(g[3]));
            let (k0, k1) = if self.periodic_v {
                (
                    ((lo - self.floor) / TAU).floor() as i64,
                    ((hi - self.floor) / TAU).ceil() as i64,
                )
            } else {
                (0, 0)
            };
            for k in k0..=k1 {
                let v = self.floor + TAU * k as f64;
                if (g[1] > v) != (g[3] > v) {
                    let t = (v - g[1]) / (g[3] - g[1]);
                    out.push((g[0] + t * (g[2] - g[0])).rem_euclid(TAU));
                }
            }
        }
        out.sort_by(|a, b| a.total_cmp(b));
        out
    }

    /// The v of every edge crossing the column at `u`, sorted, in
    /// `[floor, ceil]`.
    fn column(&self, u: f64) -> Vec<f64> {
        // A column that falls exactly on a vertex (the seam, a grid line)
        // would count a vertex and its copy a turn away differently by
        // rounding: nudged off, they are on the same side.
        let um = (u + 1.2345678e-9).rem_euclid(TAU);
        let bin = ((um / TAU * UBINS as f64) as usize).min(UBINS - 1);
        let mut out = Vec::new();
        for &k in &self.bins[bin] {
            let g = &self.segs[k as usize];
            if g[0] == g[2] {
                continue;
            }
            let (lo, hi) = (g[0].min(g[2]), g[0].max(g[2]));
            let (k0, k1) = (
                ((lo - um) / TAU).floor() as i64,
                ((hi - um) / TAU).ceil() as i64,
            );
            for j in k0..=k1 {
                let x = um + TAU * j as f64;
                if (g[0] > x) != (g[2] > x) {
                    let t = (x - g[0]) / (g[2] - g[0]);
                    let v = g[1] + t * (g[3] - g[1]);
                    out.push(if self.periodic_v {
                        self.floor + (v - self.floor).rem_euclid(TAU)
                    } else {
                        v
                    });
                }
            }
        }
        out.sort_by(|a, b| a.total_cmp(b));
        out
    }

    /// Whether the line at `floor` is inside at `u`.
    fn state_base(&self, u: f64) -> bool {
        let um = (u + 1.2345678e-9).rem_euclid(TAU);
        let n = self.base.partition_point(|&x| x <= um);
        self.s0 ^ (n % 2 == 1)
    }

    fn inside(&self, u: f64, v: f64) -> bool {
        let v = if self.periodic_v {
            self.floor + (v - self.floor).rem_euclid(TAU)
        } else {
            v
        };
        let n = self.column(u).partition_point(|&c| c < v);
        self.state_base(u) ^ (n % 2 == 1)
    }

    /// Fix the polarity so that (u, v) is inside.
    fn set_inside(&mut self, u: f64, v: f64) {
        self.s0 = false;
        if !self.inside(u, v) {
            self.s0 = true;
        }
    }

    /// The v intervals inside the face on the column at `u`.
    fn intervals(&self, u: f64) -> Vec<[f64; 2]> {
        let cuts = self.column(u);
        let top = if self.periodic_v {
            self.floor + TAU
        } else {
            self.ceil
        };
        let mut state = self.state_base(u);
        let mut at = self.floor;
        let mut out = Vec::new();
        for c in cuts.into_iter().chain(std::iter::once(top)) {
            let c = c.clamp(self.floor, top);
            if state && c > at {
                out.push([at, c]);
            }
            at = at.max(c);
            state = !state;
        }
        out
    }
}

/// How many faces had neither side of their longest edge inside them, so the
/// fill kept the even-odd polarity of the loop (see `domain_fill`). Reported
/// by `behin-dwg stats`: a face drawn wrongly may be one of them.
pub static UNPROBED_FACES: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// Whether the point is inside the loop, in (u, v): the even-odd rule.
fn inside_loop(loop_uv: &[[f64; 2]], p: [f64; 2]) -> bool {
    let mut inside = false;
    let n = loop_uv.len();
    for i in 0..n {
        let a = loop_uv[i];
        let b = loop_uv[(i + 1) % n];
        if (a[1] > p[1]) != (b[1] > p[1]) {
            let t = (p[1] - a[1]) / (b[1] - a[1]);
            if a[0] + t * (b[0] - a[0]) > p[0] {
                inside = !inside;
            }
        }
    }
    inside
}

/// The midpoint of an edge and its left normal, in (u, v).
fn edge_frame(g: [f64; 4]) -> ([f64; 2], [f64; 2]) {
    let m = [(g[0] + g[2]) / 2.0, (g[1] + g[3]) / 2.0];
    let (du, dv) = (g[2] - g[0], g[3] - g[1]);
    let l = (du * du + dv * dv).sqrt().max(1e-300);
    (m, [-dv / l, du / l])
}

/// Fill the face from its loops in (u, v): see [`Domain`]. `false` when the
/// loops give nothing to fill.
fn domain_fill(face: &Face, prm: &Param, loops_uv: &[Vec<[f64; 2]>], out: &mut Vec<Tri>) -> bool {
    if loops_uv.is_empty() || loops_uv.iter().any(|l| l.len() < 3) {
        return false;
    }
    let (mut lo, mut hi) = ([f64::MAX; 2], [f64::MIN; 2]);
    for p in loops_uv.iter().flatten() {
        for k in 0..2 {
            lo[k] = lo[k].min(p[k]);
            hi[k] = hi[k].max(p[k]);
        }
    }
    if !(lo.iter().chain(hi.iter()).all(|x| x.is_finite())) {
        return false;
    }
    let vscale = 1.0 + lo[1].abs().max(hi[1].abs());
    let (floor, ceil) = if prm.periodic_v {
        (lo[1] - 1e-7 * vscale, hi[1])
    } else {
        let below = prm
            .poles
            .iter()
            .cloned()
            .filter(|&p| p <= lo[1])
            .fold(lo[1], f64::min);
        let above = prm
            .poles
            .iter()
            .cloned()
            .filter(|&p| p >= hi[1])
            .fold(hi[1], f64::max);
        (
            if below < lo[1] {
                below
            } else {
                lo[1] - 1e-7 * vscale
            },
            if above > hi[1] {
                above
            } else {
                hi[1] + 1e-7 * vscale
            },
        )
    };
    let mut dom = Domain::new(loops_uv, prm.periodic_u, prm.periodic_v, floor, ceil);
    // The turn of each loop, to know whether the whole period is needed.
    let mut winds = false;
    let mut at = 0;
    for l in loops_uv {
        let (mut su, mut sv) = (0.0, 0.0);
        for g in &dom.segs[at..at + l.len()] {
            su += g[2] - g[0];
            sv += g[3] - g[1];
        }
        at += l.len();
        if (prm.periodic_u && su.abs() > TAU / 2.0) || sv.abs() > TAU / 2.0 {
            winds = true;
        }
    }
    // The longest edge of the loop that encloses the face calibrates the
    // polarity.
    let seg_at = |i: usize| -> usize { loops_uv.iter().take(i).map(|l| l.len()).sum() };
    let longest = |i: usize| -> Option<[f64; 4]> {
        let at = seg_at(i);
        dom.segs[at..at + loops_uv[i].len()]
            .iter()
            .max_by(|a, b| {
                let len = |g: &[f64; 4]| (g[2] - g[0]).abs() + (g[3] - g[1]).abs();
                len(a).total_cmp(&len(b))
            })
            .copied()
    };
    // The loop that encloses the face: the one with the largest area. The
    // others are holes in it.
    let outer = loops_uv
        .iter()
        .enumerate()
        .max_by(|(_, a), (_, b)| area2(a).abs().total_cmp(&area2(b).abs()))
        .map(|(i, _)| i)
        .unwrap_or(0);
    let Some(g) = longest(if winds { 0 } else { outer }) else {
        return false;
    };
    let span_u = if winds {
        TAU
    } else {
        (hi[0] - lo[0]).max(1e-9)
    };
    let (m, nl) = edge_frame(g);
    // The side of the loops the face is on. A loop that goes round the
    // surface (or a tube) is oriented by the face's sense: the face is on
    // its left unless the face is reversed. Loops that do not go round
    // enclose the face (holes the other way): the outer one's own turn
    // says which side is inside.
    // Turns of each loop (u, v), in turns.
    let mut turns: Vec<(i64, i64)> = Vec::new();
    {
        let mut at = 0;
        for l in loops_uv {
            let (mut su, mut sv) = (0.0, 0.0);
            for g in &dom.segs[at..at + l.len()] {
                su += g[2] - g[0];
                sv += g[3] - g[1];
            }
            at += l.len();
            turns.push(((su / TAU).round() as i64, (sv / TAU).round() as i64));
        }
    }
    let rings = turns.iter().filter(|t| t.0 != 0).count();
    let mut between = None;
    if rings == 2 && !prm.periodic_v && turns.iter().all(|t| t.1 == 0) && loops_uv.len() == 2 {
        // Two rings round the surface bound the band between them.
        let col = dom.column(0.5 * (lo[0] + hi[0]));
        if col.len() == 2 {
            between = Some(0.5 * (col[0] + col[1]));
        }
    }
    let left = if winds {
        // The parameters turn the other way for a negative minor radius,
        // and where the ring's radius (major + minor cos v) is negative: a
        // tube wider than the ring goes through the axis.
        let flipped = match face.surface {
            Surface::Torus { major, minor, .. } => {
                let v = loops_uv[0][0][1];
                (minor < 0.0) ^ (major + minor * v.cos() < 0.0)
            }
            _ => false,
        };
        !face.reversed ^ flipped
    } else {
        area2(&loops_uv[outer]) > 0.0
    };
    let side = if left { 1.0 } else { -1.0 };
    // The point that fixes the polarity: just inside the face, next to its
    // longest edge. The offset is a small part of the face's own size in
    // each direction: a narrow face (a sliver along a curve) has to be
    // reached by a small step, or the point lands outside the face and the
    // fill covers everything but the face.
    let eps_u = 1e-4 * span_u.max(1e-12);
    // A loop of constant v (the rim of a sphere cap) has no extent in v: the
    // step then follows the u span, or the point stays on the edge.
    let eps_v = 1e-4 * (hi[1] - lo[1]).max(1e-2 * span_u).max(1e-12);
    let near = |s: f64| -> [f64; 2] { [m[0] + s * eps_u * nl[0], m[1] + s * eps_v * nl[1]] };
    // Whether the point is in the face: inside the loop that encloses it
    // and outside the holes in it.
    let in_face = |p: [f64; 2]| {
        inside_loop(&loops_uv[outer], p)
            && !loops_uv
                .iter()
                .enumerate()
                .any(|(i, l)| i != outer && inside_loop(l, p))
    };
    match between {
        Some(v) => dom.set_inside(0.5 * (lo[0] + hi[0]), v),
        None if winds => {
            let p = near(side);
            dom.set_inside(p[0], p[1]);
        }
        None => {
            // The point has to be inside the face. If it is not, the
            // polarity is left as it is: the even-odd rule of the loop,
            // which is what a face that does not go round the surface is.
            let p = near(side);
            if in_face(p) {
                dom.set_inside(p[0], p[1]);
            } else {
                let p = near(-side);
                if in_face(p) {
                    dom.set_inside(p[0], p[1]);
                } else {
                    UNPROBED_FACES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                }
            }
        }
    }

    // The first and last columns sit on the loop's extreme u, where its
    // seam edges lie along the column: the crossing there is a sliver, and
    // joining it to the full band fans it across the face. Start a hair in.
    let (u_lo, u_hi) = if winds {
        (0.0, TAU)
    } else {
        (
            lo[0] + 1e-6 * (hi[0] - lo[0]),
            hi[0] - 1e-6 * (hi[0] - lo[0]),
        )
    };
    let du = u_hi - u_lo;
    if du <= 1e-9 {
        return false;
    }
    let nu = ((du / TAU * prm.u_cols as f64).ceil() as usize).clamp(2, 512);
    // How far a boundary may bulge between columns, in v.
    let tol = 0.0004
        * if prm.periodic_v {
            TAU
        } else {
            (ceil - floor).max(1e-9)
        };
    let before = out.len();
    let mut shared = Shared::default();
    let mut ia = dom.intervals(u_lo);
    for i in 0..nu {
        let a = u_lo + du * i as f64 / nu as f64;
        let b = u_lo + du * (i + 1) as f64 / nu as f64;
        let ib = dom.intervals(b);
        strip(&dom, prm, [a, b], [&ia, &ib], tol, 11, &mut shared, out);
        ia = ib;
    }
    out.len() > before
}

/// The points (with their normals) of the right side of the cells the last
/// [`strip`] filled, by interval: the next strip's left column is the same
/// column, cut the same way, so its points are not made again.
#[derive(Default)]
struct Shared {
    u: f64,
    sides: Vec<([f64; 2], Side)>,
}

/// The points of one side of a cell, each with its normal.
type Side = Vec<(V3, V3)>;

/// The face between the columns at `u[0]` and `u[1]` (whose intervals are
/// `iv`): the intervals of one are joined to the intervals of the other, in
/// order. A cell where the number of intervals changes (an edge ends in it,
/// or turns back) is split. Strips are filled left to right, and `shared`
/// carries the points of each one's right column to the next.
#[allow(clippy::too_many_arguments)] // a recursion's state, passed down as it is
fn strip(
    dom: &Domain,
    prm: &Param,
    u: [f64; 2],
    iv: [&[[f64; 2]]; 2],
    tol: f64,
    depth: u32,
    shared: &mut Shared,
    out: &mut Vec<Tri>,
) {
    let ([ua, ub], [a, b]) = (u, iv);
    let mid = 0.5 * (ua + ub);
    let c = dom.intervals(mid);
    if a.is_empty() && b.is_empty() && c.is_empty() {
        return;
    }
    // Split where the count changes, or the boundary bulges out of the
    // straight line between the columns.
    let bulges = a.len() == b.len()
        && c.len() == a.len()
        && a.iter().zip(b).zip(&c).any(|((x, y), m)| {
            (m[0] - 0.5 * (x[0] + y[0])).abs() > tol || (m[1] - 0.5 * (x[1] + y[1])).abs() > tol
        });
    if (a.len() != b.len() || c.len() != a.len() || bulges) && depth > 0 {
        strip(dom, prm, [ua, mid], [a, &c], tol, depth - 1, shared, out);
        strip(dom, prm, [mid, ub], [&c, b], tol, depth - 1, shared, out);
        return;
    }
    let mut next = Vec::new();
    for (ia, ib) in a.iter().zip(b) {
        let rise = (ia[1] - ia[0]).max(ib[1] - ib[0]);
        // A cell too narrow to split further where the count still changes
        // (a hole or an edge begins in it): the intervals do not belong
        // together, and joining them would draw slivers across the face.
        if (a.len() != b.len() || c.len() != a.len())
            && ((ia[0] - ib[0]).abs() > 0.25 * rise || (ia[1] - ib[1]).abs() > 0.25 * rise)
        {
            continue;
        }
        // The cell's two sides are cut at the multiples of one step of v, so
        // a column that two cells share is cut alike from both, and the
        // surface has no cracks between them.
        let dv = 1.0 / prm.v_steps_per_turn;
        let cuts = |iv: &[f64; 2]| -> Vec<f64> {
            let mut v = vec![iv[0]];
            let first = (iv[0] / dv).floor() as i64 + 1;
            let last = ((iv[1] - iv[0]) / dv).ceil() as i64 + first;
            for k in first..=last {
                let x = k as f64 * dv;
                if x > iv[0] + 1e-9 * dv && x < iv[1] - 1e-9 * dv && v.len() < 400 {
                    v.push(x);
                }
            }
            v.push(iv[1]);
            v
        };
        let (la, lb) = (cuts(ia), cuts(ib));
        // Each point of the two sides once, with its normal: the walk below
        // takes three corners a triangle but adds one new point, and every
        // corner's normal is wanted twice (the triangle's, and its own).
        let side = |u: f64, l: &[f64]| -> Vec<(V3, V3)> {
            l.iter()
                .map(|&v| {
                    let p = (prm.eval)(u, v);
                    (p, (prm.normal)(p))
                })
                .collect()
        };
        let known = shared
            .sides
            .iter()
            .position(|(iv, _)| shared.u == ua && iv == ia);
        let sa = match known {
            Some(k) => shared.sides.swap_remove(k).1,
            None => side(ua, &la),
        };
        let sb = side(ub, &lb);
        let (mut i, mut j) = (0, 0);
        while i + 1 < la.len() || j + 1 < lb.len() {
            // Walk both sides up, the one that is behind first.
            let up_a = if i + 1 >= la.len() {
                false
            } else if j + 1 >= lb.len() {
                true
            } else {
                (la[i + 1] - ia[0]) / (ia[1] - ia[0]).max(1e-300)
                    <= (lb[j + 1] - ib[0]) / (ib[1] - ib[0]).max(1e-300)
            };
            let corners = if up_a {
                i += 1;
                [sa[i - 1], sb[j], sa[i]]
            } else {
                j += 1;
                [sa[i], sb[j - 1], sb[j]]
            };
            let p = corners.map(|c| c.0);
            let e = |x: V3, y: V3| (0..3).map(|k| (x[k] - y[k]).abs()).sum::<f64>();
            if e(p[0], p[1]) + e(p[1], p[2]) + e(p[2], p[0]) < 1e-12 {
                continue;
            }
            // The normal from the corners', which a surface found by a
            // search (a spline) already has; the middle is a new point.
            let mut n = [0.0; 3];
            for c in corners {
                if c.1.iter().all(|x| x.is_finite()) {
                    n = add(n, c.1);
                }
            }
            if dot(n, n) < 0.25 {
                n = (prm.normal)(mul(add(add(p[0], p[1]), p[2]), 1.0 / 3.0));
            }
            // The corners' normals, as `smooth` would give them.
            let flat = unit(n);
            let vn = corners.map(|c| {
                if c.1.iter().all(|x| x.is_finite()) && dot(c.1, c.1) > 0.25 {
                    c.1
                } else {
                    flat
                }
            });
            out.push(Tri {
                p,
                n,
                vn: Some(vn),
                color: None,
                material: None,
            });
        }
        next.push((*ib, sb));
    }
    *shared = Shared { u: ub, sides: next };
}

/// A face with no boundary: the whole sphere or torus.
fn whole(face: &Face, out: &mut Vec<Tri>) {
    let Some(prm) = param_of(face) else { return };
    let dv = match face.surface {
        Surface::Sphere { .. } => TAU / 2.0,
        _ => TAU,
    };
    let v0 = if matches!(face.surface, Surface::Sphere { .. }) {
        -TAU / 4.0
    } else {
        0.0
    };
    let from = out.len();
    grid_patch(&prm, 0.0, TAU, v0, dv, 96, 48, out);
    smooth(&prm, &mut out[from..]);
}

/// Give the triangles from `from` on the surface's normal at each corner,
/// so the shading is smooth across them. A corner where the surface has no
/// normal (a cone's apex) takes the triangle's own.
///
/// A triangle that has them already (the fill's, see [`strip`]) is kept.
fn smooth(prm: &Param, out: &mut [Tri]) {
    for t in out.iter_mut().filter(|t| t.vn.is_none()) {
        let flat = unit(t.n);
        t.vn = Some(t.p.map(|p| {
            let n = (prm.normal)(p);
            if n.iter().all(|x| x.is_finite()) && dot(n, n) > 0.25 {
                n
            } else {
                flat
            }
        }));
    }
}

/// A torus whose tube is wider than its ring goes through its own axis, at
/// two points where the ring's radius is nil. A face that is only a small
/// loop round such a point is the cap there: a fan from the point to the
/// loop. (Its (u, v) region is a band that ends where the ring closes, which
/// the fill does not know.) `false` when the face is anything else.
fn axis_cap(face: &Face, prm: &Param, loops_uv: &[Vec<[f64; 2]>], out: &mut Vec<Tri>) -> bool {
    let (
        Surface::Torus {
            center,
            axis,
            major,
            minor,
            ..
        },
        [l],
        [uv],
    ) = (&face.surface, face.loops.as_slice(), loops_uv)
    else {
        return false;
    };
    if major.abs() >= minor.abs() || l.len() < 3 {
        return false;
    }
    if *major < 0.0 {
        return lemon_body(face, prm, uv, (*major, *minor), out);
    }
    let turn = uv.iter().map(|p| p[0]).fold(f64::MIN, f64::max)
        - uv.iter().map(|p| p[0]).fold(f64::MAX, f64::min);
    let (mut lo, mut hi) = ([f64::MAX; 3], [f64::MIN; 3]);
    for p in l {
        for k in 0..3 {
            lo[k] = lo[k].min(p[k]);
            hi[k] = hi[k].max(p[k]);
        }
    }
    let d = sub(hi, lo);
    let n = l.len() as f64;
    let mid = mul(l.iter().fold([0.0; 3], |a, q| add(a, *q)), 1.0 / n);
    // Goes round the axis, centred on it, and lies in the cap's half of the
    // torus, not far from the apex: a loop wide of the apex (a dome of a
    // lens-shaped torus) is still the cap, the rest of the surface is not.
    let rel = sub(mid, *center);
    let up = dot(rel, *axis);
    let off = sub(rel, mul(*axis, up));
    let reach = major.abs() + minor.abs();
    let half = (minor * minor - major * major).sqrt();
    let size = d[0].max(d[1]).max(d[2]);
    if turn < 0.9 * TAU
        || size > 1.2 * reach
        || dot(off, off).sqrt() > 0.1 * size.max(0.1 * reach)
        || up.abs() < 0.5 * half
    {
        return false;
    }
    let apex = add(*center, mul(*axis, half.copysign(up)));
    let flip = if face.reversed { -1.0 } else { 1.0 };
    for i in 0..l.len() {
        let p = [apex, l[i], l[(i + 1) % l.len()]];
        let mid = mul(add(add(p[0], p[1]), p[2]), 1.0 / 3.0);
        out.push(Tri {
            p,
            n: mul((prm.normal)(mid), flip),
            vn: None,
            color: None,
            material: None,
        });
    }
    true
}

/// A lemon (a torus of negative major radius whose tube is wider than the
/// ring): the face is the tube's arc between its one loop and the apex on
/// the axis, the longer way round, through the bulge. Its (u, v) region ends
/// where the ring closes, which the fill does not know, and drawn as the
/// rest of the surface it is an apple. `false` when the loop does not go
/// round the axis or lies off the lemon.
fn lemon_body(
    face: &Face,
    prm: &Param,
    uv: &[[f64; 2]],
    (major, minor): (f64, f64),
    out: &mut Vec<Tri>,
) -> bool {
    use std::f64::consts::PI;
    let loop_ = &face.loops[0];
    let turn = uv.iter().map(|p| p[0]).fold(f64::MIN, f64::max)
        - uv.iter().map(|p| p[0]).fold(f64::MAX, f64::min);
    if turn < 0.9 * TAU {
        return false;
    }
    // The arc of the tube where the ring's radius has the sign opposite to
    // the major radius: round v = 0 for a positive minor radius, v = pi for
    // a negative one.
    let half = (major / minor).abs().acos();
    let centre = if minor > 0.0 { 0.0 } else { PI };
    let wrap = |v: f64| (v - centre + PI).rem_euclid(TAU) - PI;
    let v_loop = wrap(uv.iter().map(|p| p[1]).sum::<f64>() / uv.len() as f64);
    if v_loop.abs() >= half {
        return false;
    }
    // To the apex on the far side of the middle of the arc.
    let end = if v_loop >= 0.0 { -half } else { half };
    let steps = ((end - v_loop).abs() / 0.05).ceil().max(2.0) as usize;
    let ring = |k: usize| -> Vec<V3> {
        if k == 0 {
            return loop_.clone();
        }
        let v = centre + v_loop + (end - v_loop) * k as f64 / steps as f64;
        uv.iter().map(|p| (prm.eval)(p[0], v)).collect()
    };
    let flip = if face.reversed { -1.0 } else { 1.0 };
    let n = loop_.len();
    let mut prev = ring(0);
    for k in 1..=steps {
        let next = ring(k);
        for i in 0..n {
            let j = (i + 1) % n;
            for p in [[prev[i], prev[j], next[j]], [prev[i], next[j], next[i]]] {
                let mid = mul(add(add(p[0], p[1]), p[2]), 1.0 / 3.0);
                if dot(sub(p[1], p[0]), sub(p[1], p[0])) + dot(sub(p[2], p[0]), sub(p[2], p[0]))
                    < 1e-24
                {
                    continue;
                }
                out.push(Tri {
                    p,
                    n: mul((prm.normal)(mid), flip),
                    vn: None,
                    color: None,
                    material: None,
                });
            }
        }
        prev = next;
    }
    true
}

/// The loop of a cone face in (u, v), with the edges that are only a few
/// points long followed along their 3D line. The fill joins loop points
/// straight in (u, v), which is a spiral on a nearly flat cone (the disc of
/// a wheel: radius changes 28 times faster than height): a straight spoke
/// edge stored as two points bulges into the window. Where the 3D midpoint
/// of an edge does not lie on the chord's image, the midpoint is added, set
/// on its ruling of the cone (linear in v) as near as the 3D point.
fn cone_loop_uv(prm: &Param, l: &[V3]) -> Vec<[f64; 2]> {
    // Each point's parameters once: every point ends one edge and starts
    // the next.
    let uv: Vec<[f64; 2]> = l.iter().map(|&p| (prm.uv)(p)).collect();
    let mut out = Vec::with_capacity(l.len());
    for i in 0..l.len() {
        let j = (i + 1) % l.len();
        out.push(uv[i]);
        cone_edge_uv(prm, l[i], l[j], uv[i], uv[j], 0, &mut out);
    }
    out
}

fn cone_edge_uv(
    prm: &Param,
    p: V3,
    q: V3,
    a: [f64; 2],
    b: [f64; 2],
    depth: u32,
    out: &mut Vec<[f64; 2]>,
) {
    let pq = sub(q, p);
    let len = dot(pq, pq).sqrt();
    if depth >= 8 || len < 1e-9 {
        return;
    }
    // The chord in (u, v), the short way round in u.
    let bu = a[0] + (b[0] - a[0] + TAU / 2.0).rem_euclid(TAU) - TAU / 2.0;
    let chord = [0.5 * (a[0] + bu), 0.5 * (a[1] + b[1])];
    let m = mul(add(p, q), 0.5);
    let at = (prm.eval)(chord[0], chord[1]);
    if dot(sub(at, m), sub(at, m)).sqrt() <= 2e-3 * len {
        return;
    }
    // The ruling at the middle's angle, and the point of it nearest the middle.
    let um = (prm.uv)(m)[0];
    let u = um + TAU * ((chord[0] - um) / TAU).round();
    let r0 = (prm.eval)(u, 0.0);
    let dir = sub((prm.eval)(u, 1.0), r0);
    let d2 = dot(dir, dir);
    if d2 <= 1e-24 {
        return;
    }
    let v = dot(sub(m, r0), dir) / d2;
    // An edge along a parallel (the same height at both ends) is a piece of
    // a circle stored as a polygon: its chord sags toward the axis by a
    // hundredth of its length, and moving the middle there only turns the
    // ring into a spiral that never settles (the 64-point circle of a wheel
    // face became 16384 points drifting in v, and its fill came out inside
    // out). Only an edge that climbs the cone is followed.
    if (b[1] - a[1]).abs() * d2.sqrt() <= 1e-3 * len {
        return;
    }
    // The edge is followed on the surface: what the chord in (u, v) has to
    // match is the 3D middle carried onto its ruling, not the 3D middle
    // itself. A curve stored as a polygon (a circle cut by a slanted plane)
    // has chords that leave the surface by their sag, which halving does not
    // shrink against the halved length: measured against the 3D middle, every
    // such edge was split to the depth limit (256 points an edge; 681
    // thousand loop points became 48 million on SCANIA S H.dwg). Carried
    // onto the surface, the chord's middle is where the chord in (u, v)
    // already lands, and the edge is left as it is.
    let on = add(r0, mul(dir, v));
    if dot(sub(at, on), sub(at, on)).sqrt() <= 2e-3 * len {
        return;
    }
    let mid = [u, v];
    cone_edge_uv(prm, p, m, a, mid, depth + 1, out);
    out.push(mid);
    cone_edge_uv(prm, m, q, mid, b, depth + 1, out);
}

fn curved(face: &Face, prm: &Param, out: &mut Vec<Tri>) {
    let from = out.len();
    curved_flat(face, prm, out);
    smooth(prm, &mut out[from..]);
}

fn curved_flat(face: &Face, prm: &Param, out: &mut Vec<Tri>) {
    let cone = matches!(face.surface, Surface::Cone { .. });
    let mut loops_uv: Vec<Vec<[f64; 2]>> = face
        .loops
        .iter()
        .map(|l| {
            if cone {
                cone_loop_uv(prm, l)
            } else {
                l.iter().map(|&p| (prm.uv)(p)).collect()
            }
        })
        .collect();
    for l in &mut loops_uv {
        if prm.periodic_u {
            unwrap_loop(l, 0);
        }
        if prm.periodic_v {
            unwrap_loop(l, 1);
        }
    }
    // Put the loops one turn apart at most.
    let anchor = loops_uv[0][0];
    for l in loops_uv.iter_mut().skip(1).filter(|_| prm.periodic_u) {
        let shift = TAU * ((anchor[0] - l[0][0]) / TAU).round();
        for p in l.iter_mut() {
            p[0] += shift;
        }
    }
    let mark = out.len();
    if axis_cap(face, prm, &loops_uv, out) {
        return;
    }
    if domain_fill(face, prm, &loops_uv, out) {
        return;
    }
    out.truncate(mark);
    // The boundary alone, flat.
    earcut_rings(&loops_uv, &face.loops, [0.0, 0.0, 1.0], out);
    for t in &mut out[mark..] {
        let mid = mul(add(add(t.p[0], t.p[1]), t.p[2]), 1.0 / 3.0);
        t.n = (prm.normal)(mid);
    }
}

/// Triangles for a polygon mesh: `pts` is an `m` by `n` grid (row by row),
/// closed in either direction when asked. Two triangles a cell, each corner
/// with the average of the normals of the cells that meet there.
pub fn grid(pts: &[V3], m: usize, n: usize, m_closed: bool, n_closed: bool, out: &mut Vec<Tri>) {
    if m < 2 || n < 2 || pts.len() != m * n {
        return;
    }
    let at = |r: usize, c: usize| pts[(r % m) * n + (c % n)];
    let rows = if m_closed { m } else { m - 1 };
    let cols = if n_closed { n } else { n - 1 };
    // The normal of each cell (not unit: its length is its area).
    let mut cell = vec![[0.0f64; 3]; rows * cols];
    for r in 0..rows {
        for c in 0..cols {
            cell[r * cols + c] = cross(
                sub(at(r + 1, c + 1), at(r, c)),
                sub(at(r, c + 1), at(r + 1, c)),
            );
        }
    }
    let unit_or = |v: V3| (dot(v, v) > 1e-300).then(|| unit(v));
    let dir: Vec<Option<V3>> = cell.iter().map(|&v| unit_or(v)).collect();
    // The cells around a grid point (those that exist) that bend less than
    // about 70 degrees from `own`, summed: a box folded into a grid keeps its
    // edges hard (and coincident faces of two boxes light alike), while a
    // coarse surface of revolution (60 degree steps) stays smooth.
    let corner = |r: usize, c: usize, own: Option<V3>| -> V3 {
        let around = |i: usize, size: usize, closed: bool, cells: usize| -> Vec<usize> {
            if closed {
                vec![(i + size - 1) % size, i % size]
            } else {
                [i.checked_sub(1), (i < cells).then_some(i)]
                    .into_iter()
                    .flatten()
                    .collect()
            }
        };
        let mut acc = [0.0; 3];
        for rr in around(r, m, m_closed, rows) {
            for cc in around(c, n, n_closed, cols) {
                let k = rr * cols + cc;
                if let (Some(a), Some(b)) = (own, dir[k])
                    && dot(a, b) < 0.3
                {
                    continue;
                }
                acc = add(acc, cell[k]);
            }
        }
        acc
    };
    for r in 0..rows {
        for c in 0..cols {
            let flat = dir[r * cols + c];
            let idx = [(r, c), (r, c + 1), (r + 1, c + 1), (r + 1, c)];
            let p: Vec<V3> = idx.iter().map(|&(a, b)| at(a, b)).collect();
            let nn: Vec<V3> = idx
                .iter()
                .map(|&(a, b)| {
                    unit_or(corner(a, b, flat))
                        .or(flat)
                        .unwrap_or([0.0, 0.0, 1.0])
                })
                .collect();
            for t in [[0, 1, 2], [0, 2, 3]] {
                let q = [p[t[0]], p[t[1]], p[t[2]]];
                // Two corners on one point (a pole): nothing to light.
                if q[0] == q[1] || q[1] == q[2] || q[0] == q[2] {
                    continue;
                }
                out.push(Tri {
                    p: q,
                    n: flat.unwrap_or(nn[t[0]]),
                    vn: Some([nn[t[0]], nn[t[1]], nn[t[2]]]),
                    color: None,
                    material: None,
                });
            }
        }
    }
}

/// Triangles for a single planar polygon (concave ones included).
pub fn polygon(pts: &[V3], out: &mut Vec<Tri>) {
    match pts.len() {
        0..=2 => {}
        3 => out.push(Tri {
            p: [pts[0], pts[1], pts[2]],
            n: unit(newell(pts)),
            vn: None,
            color: None,
            material: None,
        }),
        _ => {
            let face = Face {
                loops: vec![pts.to_vec()],
                surface: Surface::Other,
                reversed: false,
                color: None,
                material: None,
            };
            planar(&face, newell(pts), out);
        }
    }
}

/// A closed loop with the points that lie within `rel_tol` of the loop's
/// size of the line between their neighbours removed (Douglas-Peucker, from
/// the point farthest from the first).
fn thin_loop(l: &[V3], rel_tol: f64) -> Vec<V3> {
    if l.len() <= 64 {
        return l.to_vec();
    }
    let (mut lo, mut hi) = ([f64::MAX; 3], [f64::MIN; 3]);
    for p in l {
        for k in 0..3 {
            lo[k] = lo[k].min(p[k]);
            hi[k] = hi[k].max(p[k]);
        }
    }
    let size = sub(hi, lo);
    let tol = rel_tol * dot(size, size).sqrt();
    let far = (1..l.len())
        .max_by(|&a, &b| {
            let (da, db) = (sub(l[a], l[0]), sub(l[b], l[0]));
            dot(da, da).total_cmp(&dot(db, db))
        })
        .unwrap_or(l.len() / 2);
    let mut keep = vec![false; l.len()];
    keep[0] = true;
    keep[far] = true;
    // Iterative Douglas-Peucker over the two halves of the ring.
    let mut stack: Vec<(usize, usize)> = vec![(0, far), (far, l.len())];
    while let Some((i, j)) = stack.pop() {
        let (a, b) = (l[i], l[j % l.len()]);
        let ab = sub(b, a);
        let len2 = dot(ab, ab);
        let mut worst = (0.0, i);
        for (k, &lk) in l.iter().enumerate().take(j).skip(i + 1) {
            let ap = sub(lk, a);
            let t = if len2 > 0.0 {
                (dot(ap, ab) / len2).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let d = sub(ap, mul(ab, t));
            let d2 = dot(d, d);
            if d2 > worst.0 {
                worst = (d2, k);
            }
        }
        if worst.0.sqrt() > tol && worst.1 > i {
            keep[worst.1] = true;
            stack.push((i, worst.1));
            stack.push((worst.1, j));
        }
    }
    l.iter()
        .zip(&keep)
        .filter(|(_, k)| **k)
        .map(|(p, _)| *p)
        .collect()
}

/// Triangles for a face.
pub fn tessellate(face: &Face, out: &mut Vec<Tri>) {
    let from = out.len();
    tessellate_face(face, out);
    // The model's own colour for the face belongs to its triangles.
    for t in &mut out[from..] {
        t.color = face.color;
        t.material = face.material;
    }
}

fn tessellate_face(face: &Face, out: &mut Vec<Tri>) {
    if face.loops.is_empty() {
        if matches!(face.surface, Surface::Sphere { .. } | Surface::Torus { .. }) {
            whole(face, out);
        }
        return;
    }
    if face.loops[0].len() < 3 {
        return;
    }
    // A boundary sampled finely (thousands of points on a long edge) costs
    // time everywhere after (each point is a search on the surface): the
    // points that lie on the line between their neighbours, to a ten
    // thousandth of the loop's size, go first.
    if face.loops.iter().any(|l| l.len() > 256) {
        let thin = Face {
            loops: face.loops.iter().map(|l| thin_loop(l, 1e-4)).collect(),
            surface: face.surface.clone(),
            reversed: face.reversed,
            color: face.color,
            material: face.material,
        };
        return tessellate_thinned(&thin, out);
    }
    tessellate_thinned(face, out)
}

/// A long thin face with one loop (a blend along an edge), filled as a strip
/// between its two long sides, so it follows the loop in space and meets the
/// faces beside it. The sides run between the loop's two far ends; each is
/// walked by arc length, and a triangle joins the next point of whichever
/// side is behind. False when the loop is not thin.
fn ladder(l: &[V3], out: &mut Vec<Tri>) -> bool {
    let n = l.len();
    if n < 4 {
        return false;
    }
    let d2 = |a: V3, b: V3| {
        let d = sub(a, b);
        dot(d, d)
    };
    let far = |from: usize| {
        (0..n)
            .max_by(|&a, &b| d2(l[a], l[from]).total_cmp(&d2(l[b], l[from])))
            .unwrap_or(0)
    };
    let a = far(far(0));
    let b = far(a);
    if a == b {
        return false;
    }
    let chain = |from: usize, to: usize| -> Vec<V3> {
        let mut v = vec![l[from]];
        let mut i = from;
        while i != to {
            i = (i + 1) % n;
            v.push(l[i]);
        }
        v
    };
    let (c1, mut c2) = (chain(a, b), chain(b, a));
    c2.reverse();
    let arc = |c: &[V3]| -> Vec<f64> {
        let mut t = vec![0.0];
        for w in c.windows(2) {
            let last = *t.last().unwrap_or(&0.0);
            t.push(last + d2(w[0], w[1]).sqrt());
        }
        t
    };
    let (t1, t2) = (arc(&c1), arc(&c2));
    let (len1, len2) = (t1[t1.len() - 1], t2[t2.len() - 1]);
    if len1 <= 0.0 || len2 <= 0.0 || c1.len() < 2 || c2.len() < 2 {
        return false;
    }
    // Thin: the sides stay close compared with their length.
    let span = d2(l[a], l[b]).sqrt();
    let mut width: f64 = 0.0;
    for (k, &p) in c1.iter().enumerate() {
        let f = t1[k] / len1;
        let at = f * len2;
        let j = t2.partition_point(|&x| x < at).min(c2.len() - 1);
        width = width.max(d2(p, c2[j]).sqrt());
    }
    if width > 0.35 * span {
        return false;
    }
    let normal = newell(l);
    let mut tri = |p: [V3; 3]| {
        let mut nrm = unit(cross(sub(p[1], p[0]), sub(p[2], p[0])));
        if dot(nrm, normal) < 0.0 {
            nrm = mul(nrm, -1.0);
        }
        if dot(nrm, nrm) > 0.5 {
            out.push(Tri {
                p,
                n: nrm,
                vn: None,
                color: None,
                material: None,
            });
        }
    };
    let (mut i, mut j) = (0, 0);
    while i + 1 < c1.len() || j + 1 < c2.len() {
        let advance1 = if i + 1 >= c1.len() {
            false
        } else if j + 1 >= c2.len() {
            true
        } else {
            t1[i + 1] / len1 <= t2[j + 1] / len2
        };
        if advance1 {
            tri([c1[i], c1[i + 1], c2[j]]);
            i += 1;
        } else {
            tri([c1[i], c2[j + 1], c2[j]]);
            j += 1;
        }
    }
    true
}

fn tessellate_thinned(face: &Face, out: &mut Vec<Tri>) {
    match &face.surface {
        Surface::Plane { normal, .. } => planar(face, *normal, out),
        Surface::Other => {
            // Flat, along the boundary's own plane. The boundary of such a
            // face (a blend) has hundreds of points on a smooth curve:
            // thinned to what the eye can tell, which also keeps the
            // triangulation of a twisted loop quick.
            let thin = Face {
                loops: face.loops.iter().map(|l| thin_loop(l, 1e-3)).collect(),
                surface: Surface::Other,
                reversed: face.reversed,
                color: face.color,
                material: face.material,
            };
            let face = &thin;
            if face.loops.len() == 1 && ladder(&face.loops[0], out) {
                return;
            }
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
    use std::f64::consts::PI;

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
            color: None,
            material: None,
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
            color: None,
            material: None,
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
    fn a_whole_sphere_and_torus_are_filled() {
        let sphere = Face {
            loops: vec![],
            surface: Surface::Sphere {
                center: [0.0; 3],
                radius: 2.0,
                uvec: [1.0, 0.0, 0.0],
                pole: [0.0, 0.0, 1.0],
            },
            reversed: false,
            color: None,
            material: None,
        };
        let mut out = Vec::new();
        tessellate(&sphere, &mut out);
        let want = 4.0 * TAU / 2.0 * 4.0;
        assert!((area(&out) - want).abs() / want < 0.01, "{}", area(&out));
        let torus = Face {
            loops: vec![],
            surface: Surface::Torus {
                center: [0.0; 3],
                axis: [0.0, 0.0, 1.0],
                major: 5.0,
                minor: 1.0,
                uvec: [1.0, 0.0, 0.0],
            },
            reversed: false,
            color: None,
            material: None,
        };
        let mut out = Vec::new();
        tessellate(&torus, &mut out);
        let want = TAU * 5.0 * TAU * 1.0;
        assert!((area(&out) - want).abs() / want < 0.02, "{}", area(&out));
    }

    #[test]
    fn a_small_ring_round_the_axis_of_a_wide_tube_is_a_cap() {
        // A tube of radius 3 on a ring of radius 0.15 goes through its axis
        // at z = -sqrt(9 - 0.0225). A loop of radius 0.1 round that point
        // bounds a cap, not the rest of the surface.
        let (major, minor): (f64, f64) = (0.15, 3.0);
        let apex = -(minor * minor - major * major).sqrt();
        let ring: Vec<V3> = (0..32)
            .map(|i| {
                let t = TAU * i as f64 / 32.0;
                [0.1 * t.cos(), 0.1 * t.sin(), apex + 0.002]
            })
            .collect();
        let f = Face {
            loops: vec![ring],
            surface: Surface::Torus {
                center: [0.0; 3],
                axis: [0.0, 0.0, 1.0],
                major,
                minor,
                uvec: [1.0, 0.0, 0.0],
            },
            reversed: false,
            color: None,
            material: None,
        };
        let mut out = Vec::new();
        tessellate(&f, &mut out);
        assert!(!out.is_empty());
        let want = std::f64::consts::PI * 0.1 * 0.1;
        assert!((area(&out) - want).abs() / want < 0.1, "{}", area(&out));
    }

    #[test]
    fn a_wide_dome_of_a_lens_shaped_torus_is_a_cap() {
        // A tube of radius 12 on a ring of radius 0.1 is nearly a sphere,
        // the roof of a boat's cabin a shallow dome of it: a loop of radius 6
        // round the top (not a tiny ring at the apex) bounds the dome, not
        // the rest of the sphere.
        let (major, minor): (f64, f64) = (0.1, 12.0);
        let z = (minor * minor - 36.0 - 0.0).sqrt();
        let ring: Vec<V3> = (0..64)
            .map(|i| {
                let t = TAU * i as f64 / 64.0;
                [6.0 * t.cos(), 6.0 * t.sin(), z]
            })
            .collect();
        let f = Face {
            loops: vec![ring],
            surface: Surface::Torus {
                center: [0.0; 3],
                axis: [0.0, 0.0, 1.0],
                major,
                minor,
                uvec: [1.0, 0.0, 0.0],
            },
            reversed: false,
            color: None,
            material: None,
        };
        let mut out = Vec::new();
        tessellate(&f, &mut out);
        assert!(!out.is_empty());
        // Nothing reaches below the rim: the rest of the sphere is not drawn.
        let low = out
            .iter()
            .flat_map(|t| t.p)
            .map(|p| p[2])
            .fold(f64::MAX, f64::min);
        assert!(low > z - 1e-6, "{low}");
    }

    #[test]
    fn a_lemon_is_the_pointed_arc_of_the_tube_not_the_apple() {
        // A tube of radius 3 on a ring of radius -2 (negative: the lemon):
        // the body is at most 1 wide (3 - 2) and ends in points on the axis
        // at z = +-sqrt(5). The face is the arc from a loop at z = -1 to the
        // top point, not the apple that is 5 wide.
        let (major, minor): (f64, f64) = (-2.0, 3.0);
        let v0 = -(1.0f64 / 3.0).asin();
        let ring: Vec<V3> = (0..64)
            .map(|i| {
                let t = TAU * i as f64 / 64.0;
                let r = major + minor * v0.cos();
                [r * t.cos(), r * t.sin(), minor * v0.sin()]
            })
            .collect();
        let f = Face {
            loops: vec![ring],
            surface: Surface::Torus {
                center: [0.0; 3],
                axis: [0.0, 0.0, 1.0],
                major,
                minor,
                uvec: [1.0, 0.0, 0.0],
            },
            reversed: false,
            color: None,
            material: None,
        };
        let mut out = Vec::new();
        tessellate(&f, &mut out);
        assert!(!out.is_empty());
        let wide = out
            .iter()
            .flat_map(|t| t.p)
            .map(|p| p[0].hypot(p[1]))
            .fold(0.0, f64::max);
        assert!((wide - 1.0).abs() < 0.01, "{wide}");
        let top = out
            .iter()
            .flat_map(|t| t.p)
            .map(|p| p[2])
            .fold(f64::MIN, f64::max);
        assert!((top - 5.0f64.sqrt()).abs() < 0.01, "{top}");
    }

    #[test]
    fn a_cone_with_one_ring_reaches_its_apex() {
        // Base radius 3 at z = 0, half angle with tan 3/4: apex at z = 4.
        let ring: Vec<V3> = (0..64)
            .map(|i| {
                let t = TAU * i as f64 / 64.0;
                [3.0 * t.cos(), 3.0 * t.sin(), 0.0]
            })
            .collect();
        let hyp = 5.0;
        let f = Face {
            loops: vec![ring],
            surface: Surface::Cone {
                center: [0.0; 3],
                axis: [0.0, 0.0, 1.0],
                major: [3.0, 0.0, 0.0],
                ratio: 1.0,
                sin: -3.0 / hyp,
                cos: 4.0 / hyp,
            },
            reversed: false,
            color: None,
            material: None,
        };
        let mut out = Vec::new();
        tessellate(&f, &mut out);
        let want = TAU / 2.0 * 3.0 * hyp;
        assert!((area(&out) - want).abs() / want < 0.01, "{}", area(&out));
        let top = out
            .iter()
            .flat_map(|t| t.p)
            .map(|p| p[2])
            .fold(0.0, f64::max);
        assert!((top - 4.0).abs() < 1e-9);
    }

    #[test]
    fn a_torus_bend_is_the_sweep_between_its_rings() {
        // A quarter turn of a tube (minor 1, major 5) about z, from u = 0
        // to u = 90 degrees, closed by a plane at u = 0 facing -y.
        let ring = |u: f64| -> Vec<V3> {
            (0..48)
                .map(|i| {
                    let v = TAU * i as f64 / 48.0;
                    let r = 5.0 + v.cos();
                    [r * u.cos(), r * u.sin(), v.sin()]
                })
                .collect()
        };
        let mk = |reversed| Face {
            // The rings run opposite ways, as a face's loops do: the
            // first with the face on its left (toward +u).
            loops: vec![ring(0.0).into_iter().rev().collect(), ring(TAU / 4.0)],
            surface: Surface::Torus {
                center: [0.0; 3],
                axis: [0.0, 0.0, 1.0],
                major: 5.0,
                minor: 1.0,
                uvec: [1.0, 0.0, 0.0],
            },
            reversed,
            color: None,
            material: None,
        };
        let want = TAU * 1.0 * 5.0 * (TAU / 4.0);
        let mut out = Vec::new();
        tessellate(&mk(false), &mut out);
        assert!((area(&out) - want).abs() / want < 0.02, "{}", area(&out));
        // The same loops on a reversed face enclose the rest of the tube.
        let mut out = Vec::new();
        tessellate(&mk(true), &mut out);
        let long = want * 3.0;
        assert!((area(&out) - long).abs() / long < 0.02, "{}", area(&out));
    }

    #[test]
    fn curved_faces_carry_a_normal_per_corner() {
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
                center: [0.0; 3],
                axis: [0.0, 0.0, 1.0],
                major: [2.0, 0.0, 0.0],
                ratio: 1.0,
                sin: 0.0,
                cos: 1.0,
            },
            reversed: false,
            color: None,
            material: None,
        };
        let mut out = Vec::new();
        tessellate(&f, &mut out);
        for t in &out {
            let vn = t.vn.expect("a corner normal");
            for (p, n) in t.p.iter().zip(vn) {
                // Radial, unit, and exactly the surface's own at the corner.
                let r = (p[0] * p[0] + p[1] * p[1]).sqrt();
                assert!((n[0] - p[0] / r).abs() < 1e-9 && (n[1] - p[1] / r).abs() < 1e-9);
                assert!(n[2].abs() < 1e-9);
            }
        }
        // A plane stays flat.
        let mut out = Vec::new();
        tessellate(&square(0.0), &mut out);
        assert!(out.iter().all(|t| t.vn.is_none()));
    }

    #[test]
    fn a_cylinder_with_a_hole_keeps_its_area() {
        // Radius 2, height 5 between two circles, and a hole 1 rad wide and
        // 2 high (a rectangle in the parameters, reversed as holes are).
        let circle = |z: f64| -> Vec<V3> {
            (0..64)
                .map(|i| {
                    let t = TAU * i as f64 / 64.0;
                    [2.0 * t.cos(), 2.0 * t.sin(), z]
                })
                .collect()
        };
        let hole: Vec<V3> = [(1.0, 1.5), (1.0, 3.5), (2.0, 3.5), (2.0, 1.5)]
            .iter()
            .map(|&(u, z): &(f64, f64)| [2.0 * u.cos(), 2.0 * u.sin(), z])
            .collect();
        let f = Face {
            loops: vec![circle(0.0), circle(5.0), hole],
            surface: Surface::Cone {
                center: [0.0; 3],
                axis: [0.0, 0.0, 1.0],
                major: [2.0, 0.0, 0.0],
                ratio: 1.0,
                sin: 0.0,
                cos: 1.0,
            },
            reversed: false,
            color: None,
            material: None,
        };
        let mut out = Vec::new();
        tessellate(&f, &mut out);
        let want = 2.0 * (TAU * 5.0 - 1.0 * 2.0);
        assert!(
            (area(&out) - want).abs() / want < 0.01,
            "{} vs {want}",
            area(&out)
        );
    }

    #[test]
    fn a_tube_wider_than_its_ring_is_the_band_between_its_rings() {
        // A torus whose tube (5) is wider than its ring (3) goes through
        // the axis. Two rings near the inside bound a thin neck; the face
        // is that neck, not the rest of the lemon.
        let center = [0.0; 3];
        let (major, minor) = (3.0, 5.0);
        let ring = |v: f64, rev: bool| -> Vec<V3> {
            let mut pts: Vec<V3> = (0..48)
                .map(|i| {
                    let u = TAU * i as f64 / 48.0;
                    let r = major + minor * v.cos();
                    [r * u.cos(), r * u.sin(), minor * v.sin()]
                })
                .collect();
            if rev {
                pts.reverse();
            }
            pts
        };
        // Rings at v = 2.4 and 2.6, where the radius is negative.
        assert!(major + minor * 2.4f64.cos() < 0.0);
        let f = Face {
            loops: vec![ring(2.4, true), ring(2.6, false)],
            surface: Surface::Torus {
                center,
                axis: [0.0, 0.0, 1.0],
                major,
                minor,
                uvec: [1.0, 0.0, 0.0],
            },
            reversed: false,
            color: None,
            material: None,
        };
        let mut out = Vec::new();
        tessellate(&f, &mut out);
        let whole = 2.0 * TAU * TAU / 2.0 * major * minor;
        assert!(!out.is_empty());
        assert!(area(&out) < 0.2 * whole, "{} of {whole}", area(&out));
    }

    #[test]
    fn a_sphere_cap_bounded_by_a_circle_of_latitude_is_not_the_whole_sphere() {
        // The rim has a constant v, so the loop has no extent in v: the probe
        // that settles the fill's polarity must still step off the rim.
        let (r, z) = (2.0_f64, 1.98_f64);
        let rim = (r * r - z * z).sqrt();
        let ring = |dir: f64| -> Vec<V3> {
            (0..64)
                .map(|i| {
                    let a = dir * TAU * i as f64 / 64.0;
                    [rim * a.cos(), rim * a.sin(), z]
                })
                .collect()
        };
        let sphere = |pts: Vec<V3>, reversed| Face {
            loops: vec![pts],
            surface: Surface::Sphere {
                center: [0.0; 3],
                radius: r,
                uvec: [1.0, 0.0, 0.0],
                pole: [0.0, 0.0, 1.0],
            },
            reversed,
            color: None,
            material: None,
        };
        // The cap above the rim and the rest of the sphere below it.
        let cap = TAU * r * (r - z);
        let rest = 4.0 * std::f64::consts::PI * r * r - cap;
        for (dir, reversed, want) in [
            (1.0, false, cap),
            (1.0, true, rest),
            // The loop's winding decides which side of it the face is on.
            (-1.0, false, rest),
            (-1.0, true, cap),
        ] {
            let mut out = Vec::new();
            tessellate(&sphere(ring(dir), reversed), &mut out);
            assert!(
                (area(&out) - want).abs() / want < 0.1,
                "dir {dir} reversed {reversed}: {} of {want}",
                area(&out)
            );
        }
    }

    #[test]
    fn a_cone_ring_between_two_circles_keeps_its_area() {
        // A cone frustum's side: two loops of constant v.
        let circle = |r: f64, z: f64| -> Vec<V3> {
            (0..64)
                .map(|i| {
                    let a = TAU * i as f64 / 64.0;
                    [r * a.cos(), r * a.sin(), z]
                })
                .collect()
        };
        let f = Face {
            loops: vec![circle(4.0, 0.0), circle(2.0, 2.0)],
            surface: Surface::Cone {
                center: [0.0; 3],
                axis: [0.0, 0.0, 1.0],
                major: [4.0, 0.0, 0.0],
                ratio: 1.0,
                sin: 1.0 / 5.0_f64.sqrt(),
                cos: 2.0 / 5.0_f64.sqrt(),
            },
            reversed: false,
            color: None,
            material: None,
        };
        let mut out = Vec::new();
        tessellate(&f, &mut out);
        // The slant area: pi (r1 + r2) * slant length.
        let want = std::f64::consts::PI * 6.0 * 8.0_f64.sqrt();
        assert!(!out.is_empty());
        assert!(
            (area(&out) - want).abs() / want < 0.1,
            "{} of {want}",
            area(&out)
        );
    }

    /// A cone about +z through the origin: radius `r0 + k h` at height `h`.
    pub(super) fn cone_face(r0: f64, k: f64, loops: Vec<Vec<V3>>) -> Face {
        let n = (1.0 + k * k).sqrt();
        Face {
            loops,
            surface: Surface::Cone {
                center: [0.0; 3],
                axis: [0.0, 0.0, 1.0],
                major: [r0, 0.0, 0.0],
                ratio: 1.0,
                sin: k / n,
                cos: 1.0 / n,
            },
            reversed: false,
            color: None,
            material: None,
        }
    }

    #[test]
    fn a_polygon_circle_on_a_cone_is_not_refined() {
        // The 64-point circle of a wheel face: each chord sags toward the axis
        // by a hundredth of its length. Following that sag in 3D moved every
        // middle off the circle, again at every level down to the limit
        // (16384 points drifting in v), and the fill came out inside out.
        let (r0, k) = (232.6875, 1.1538);
        let h = -39.5;
        let r = r0 + k * h;
        let circle: Vec<V3> = (0..64)
            .map(|i| {
                let a = TAU * i as f64 / 64.0;
                [r * a.cos(), r * a.sin(), h]
            })
            .collect();
        let f = cone_face(r0, k, vec![circle.clone()]);
        let prm = param_of(&f).unwrap();
        let uv = cone_loop_uv(&prm, &circle);
        assert_eq!(uv.len(), 64);
        for p in &uv {
            assert!((p[1] - h).abs() < 1e-9, "{p:?}");
        }
    }

    #[test]
    fn a_steep_cone_ring_with_holes_is_a_ring() {
        // AD14 of SCANIA S H.dwg, a wheel face: a ring between circles of
        // radius 280.5 and 187.1 (a cone of slope 1.15) with two oval holes,
        // all stored as 64-point polygons. It was filled as the disc inside
        // the inner circle and the two holes.
        let (r0, k) = (232.6875, 1.1538);
        let (h_out, h_in) = (41.4, -39.5);
        let at = |u: f64, h: f64| [(r0 + k * h) * u.cos(), (r0 + k * h) * u.sin(), h];
        let ring = |h: f64| -> Vec<V3> { (0..64).map(|i| at(TAU * i as f64 / 64.0, h)).collect() };
        let hole = |u0: f64| -> Vec<V3> {
            (0..64)
                .map(|i| {
                    let a = TAU * i as f64 / 64.0;
                    at(u0 + 0.12 * a.cos(), 0.0 + 14.0 * a.sin())
                })
                .collect()
        };
        // The loops in the order the file stores them: a hole, the two
        // circles, the other hole; the hole and the inner circle run the
        // other way round than the outer circle.
        let rev = |mut l: Vec<V3>| {
            l.reverse();
            l
        };
        let loops = vec![
            rev(hole(PI / 2.0)),
            ring(h_out),
            rev(ring(h_in)),
            rev(hole(-PI / 2.0)),
        ];
        let f = cone_face(r0, k, loops);
        let mut out = Vec::new();
        tessellate(&f, &mut out);
        assert!(!out.is_empty());
        // Every corner lies on the ring, none inside the inner circle (the
        // apex, at the middle of the wrong fill, is at radius 0).
        let r_in = r0 + k * h_in;
        for t in &out {
            for p in t.p {
                let rad = (p[0] * p[0] + p[1] * p[1]).sqrt();
                assert!(rad > r_in - 1.0, "a corner at radius {rad}");
            }
        }
        // The slant area of the ring less the two holes (an oval of
        // 0.12 rad by 14 on a cone of radius 232 and slant 1.53).
        let slant = (1.0 + k * k).sqrt();
        let ring_area = PI * (r0 + k * h_out + r_in) * (h_out - h_in) * slant;
        let holes = 2.0 * PI * (0.12 * 232.0) * (14.0 * slant);
        let want = ring_area - holes;
        assert!(
            (area(&out) - want).abs() / want < 0.05,
            "{} of {want}",
            area(&out)
        );
    }

    #[test]
    fn a_straight_edge_on_a_flat_cone_follows_its_3d_line() {
        // The disc of LLANTA.dwg is a cone whose radius changes 28 times
        // faster than its height. A spoke edge stored as two points is a
        // straight line in space, which joined straight in (angle, height) is
        // a spiral that bulges into the window: the middle is added, on its
        // ruling, near the 3D middle.
        let (r0, k) = (100.0, 28.0);
        let at = |u: f64, r: f64| [r * u.cos(), r * u.sin(), (r - r0) / k];
        let loop3 = vec![
            at(0.3, 150.0),
            at(0.9, 300.0),
            at(1.0, 310.0),
            at(0.2, 140.0),
        ];
        let f = cone_face(r0, k, vec![loop3.clone()]);
        let prm = param_of(&f).unwrap();
        let uv = cone_loop_uv(&prm, &loop3);
        assert!(uv.len() > 4, "no point was added: {}", uv.len());
        // The point added on the first edge is near that edge's 3D middle.
        let (p, q) = (loop3[0], loop3[1]);
        let m = mul(add(p, q), 0.5);
        let len = dot(sub(q, p), sub(q, p)).sqrt();
        let near = uv[1..]
            .iter()
            .take_while(|c| (c[0] - 0.3).abs() < 0.7 && c[1] < 20.0)
            .map(|c| {
                let e = (prm.eval)(c[0], c[1]);
                dot(sub(e, m), sub(e, m)).sqrt()
            })
            .fold(f64::MAX, f64::min);
        assert!(near < 0.05 * len, "{near} of {len}");
    }

    #[test]
    fn a_narrow_face_on_a_cylinder_keeps_its_area() {
        // A sliver along a cylinder: long in the axis, narrow in the angle.
        // The probe that settles the fill's polarity has to land inside it,
        // or the fill covers everything but the face.
        let r = 10.0;
        let at = |u: f64, v: f64| [r * u.cos(), r * u.sin(), v];
        let mut pts: Vec<V3> = Vec::new();
        for i in 0..=32 {
            let t = i as f64 / 32.0;
            pts.push(at(0.05 * t, 100.0 * t));
        }
        for i in (0..=32).rev() {
            let t = i as f64 / 32.0;
            pts.push(at(0.05 * t - 0.001, 100.0 * t));
        }
        let f = Face {
            loops: vec![pts],
            surface: Surface::Cone {
                center: [0.0; 3],
                axis: [0.0, 0.0, 1.0],
                major: [r, 0.0, 0.0],
                ratio: 1.0,
                sin: 0.0,
                cos: 1.0,
            },
            reversed: false,
            color: None,
            material: None,
        };
        let mut out = Vec::new();
        tessellate(&f, &mut out);
        // The sliver's own area on the cylinder: the radius times the area
        // of the sliver in the parameters. The grid of the fill is coarse
        // over a curved surface, so a little less is expected.
        let want = r * 0.001 * 100.0;
        assert!(!out.is_empty());
        assert!(
            (area(&out) - want).abs() / want < 0.25,
            "{} of {want}",
            area(&out)
        );
    }

    #[test]
    fn a_polygon_mesh_is_a_grid_of_cells() {
        // A flat 3 x 4 grid of unit cells: 2 x 3 cells, 12 triangles, area 6.
        let pts: Vec<V3> = (0..3)
            .flat_map(|r| (0..4).map(move |c| [c as f64, r as f64, 0.0]))
            .collect();
        let mut out = Vec::new();
        grid(&pts, 3, 4, false, false, &mut out);
        assert_eq!(out.len(), 12);
        assert!((area(&out) - 6.0).abs() < 1e-9);
        assert!(out.iter().all(|t| (t.n[2].abs() - 1.0).abs() < 1e-9));
        // Closed in n: a ring of 8 around the z axis, 2 rows high: 16 cells
        // of the side of a cylinder (an octagon of side 2 sin(pi/8)).
        let ring: Vec<V3> = (0..2)
            .flat_map(|r| {
                (0..8).map(move |c| {
                    let a = TAU * c as f64 / 8.0;
                    [a.cos(), a.sin(), r as f64]
                })
            })
            .collect();
        let mut out = Vec::new();
        grid(&ring, 2, 8, false, true, &mut out);
        assert_eq!(out.len(), 16);
        let side = 2.0 * (TAU / 16.0).sin();
        assert!((area(&out) - 8.0 * side).abs() < 1e-9, "{}", area(&out));
        // The corner normals are radial.
        for t in &out {
            for (p, n) in t.p.iter().zip(t.vn.unwrap()) {
                // Radial, in or out (the side is the grid's own).
                let along = n[0] * p[0] + n[1] * p[1];
                assert!(
                    (along.abs() - 1.0).abs() < 1e-9 && n[2].abs() < 1e-9,
                    "{n:?} at {p:?}"
                );
            }
        }
    }

    #[test]
    fn a_box_folded_into_a_grid_keeps_hard_edges() {
        // A unit square tube along x, as a 5 x 2 grid (the fifth row closes
        // the ring): every corner normal is its own face's, not the average
        // with the face across the 90 degree edge.
        let ring = [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0], [0.0, 0.0]];
        let pts: Vec<V3> = ring
            .iter()
            .flat_map(|&[y, z]| [[0.0, y, z], [1.0, y, z]])
            .collect();
        let mut out = Vec::new();
        grid(&pts, 5, 2, false, false, &mut out);
        assert_eq!(out.len(), 8);
        for t in &out {
            for n in t.vn.unwrap() {
                assert!(dot(n, t.n) > 1.0 - 1e-9, "{n:?} on a face of {:?}", t.n);
            }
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

    /// A face that spans the whole parameter range of a spline that does not
    /// close in u is not a face that goes round it: it is filled once.
    #[test]
    fn a_face_across_a_whole_open_spline_is_filled_once() {
        let nb = behin_dwg::acis::NurbsSurface::bilinear([
            [0.0, 0.0, 0.0],
            [10.0, 0.0, 0.0],
            [0.0, 10.0, 0.0],
            [10.0, 10.0, 0.0],
        ]);
        let face = Face {
            // A triangle from one side of the patch to the other.
            loops: vec![vec![[0.0, 0.0, 0.0], [10.0, 0.0, 0.0], [10.0, 10.0, 0.0]]],
            surface: Surface::Spline(std::sync::Arc::new(nb)),
            reversed: false,
            color: None,
            material: None,
        };
        let mut t = Vec::new();
        tessellate(&face, &mut t);
        assert!((area(&t) - 50.0).abs() < 0.5, "area {}", area(&t));
        assert!(t.iter().all(|t| t.p.iter().all(|p| p[2].abs() < 1e-9)));
    }

    #[test]
    fn a_loop_keeps_its_corners_and_loses_collinear_points() {
        // A 10 x 10 square with 100 points along each side.
        let mut l: Vec<V3> = Vec::new();
        for k in 0..100 {
            l.push([k as f64 / 10.0, 0.0, 0.0]);
        }
        for k in 0..100 {
            l.push([10.0, k as f64 / 10.0, 0.0]);
        }
        for k in 0..100 {
            l.push([10.0 - k as f64 / 10.0, 10.0, 0.0]);
        }
        for k in 0..100 {
            l.push([0.0, 10.0 - k as f64 / 10.0, 0.0]);
        }
        let t = thin_loop(&l, 1e-3);
        assert!(t.len() <= 6, "{} points", t.len());
        for c in [[0.0, 0.0, 0.0], [10.0, 0.0, 0.0]] {
            assert!(t.contains(&c), "{c:?} lost");
        }
    }
}

#[cfg(test)]
mod periodic_normal_tests {
    use super::*;
    use behin_dwg::acis::NurbsSurface;

    /// A unit cylinder along z: a rational circle in u (periodic), a line in v.
    fn tube() -> std::sync::Arc<NurbsSurface> {
        let s = std::f64::consts::FRAC_1_SQRT_2;
        let ring = [
            ([1.0, 0.0], 1.0),
            ([1.0, 1.0], s),
            ([0.0, 1.0], 1.0),
            ([-1.0, 1.0], s),
            ([-1.0, 0.0], 1.0),
            ([-1.0, -1.0], s),
            ([0.0, -1.0], 1.0),
            ([1.0, -1.0], s),
            ([1.0, 0.0], 1.0),
        ];
        let mut ctrl = Vec::new();
        for z in [0.0, 1.0] {
            for (p, w) in ring {
                ctrl.push([p[0], p[1], z, w]);
            }
        }
        std::sync::Arc::new(NurbsSurface::new(
            [2, 1],
            [
                vec![
                    0.0, 0.0, 0.0, 0.25, 0.25, 0.5, 0.5, 0.75, 0.75, 1.0, 1.0, 1.0,
                ],
                vec![0.0, 0.0, 1.0, 1.0],
            ],
            [9, 2],
            ctrl,
            [true, false],
        ))
    }

    /// A parameter one turn back is the same point, so it must have the same
    /// normal: the normal is read at the wrapped parameter, not clamped to the seam.
    #[test]
    fn a_parameter_one_turn_back_has_the_same_normal() {
        let want = {
            let prm = spline_param(&tube()).expect("a surface");
            (prm.normal)((prm.eval)(TAU - 1.0, 0.5))
        };
        let got = {
            let prm = spline_param(&tube()).expect("a surface");
            (prm.normal)((prm.eval)(-1.0, 0.5))
        };
        let (a, b) = (unit(want), unit(got));
        assert!(dot(a, b) > 0.999, "{got:?} against {want:?}");
        // The cylinder's normal is horizontal and points out from the axis.
        assert!(b[2].abs() < 1e-6, "{got:?}");
    }

    /// A unit cylinder along z with the circle in v (closed) and the line in
    /// u: what a surface of revolution about the z axis is.
    fn revolved() -> std::sync::Arc<NurbsSurface> {
        let s = std::f64::consts::FRAC_1_SQRT_2;
        let ring = [
            ([1.0, 0.0], 1.0),
            ([1.0, 1.0], s),
            ([0.0, 1.0], 1.0),
            ([-1.0, 1.0], s),
            ([-1.0, 0.0], 1.0),
            ([-1.0, -1.0], s),
            ([0.0, -1.0], 1.0),
            ([1.0, -1.0], s),
            ([1.0, 0.0], 1.0),
        ];
        let mut ctrl = Vec::new();
        for (p, w) in ring {
            for z in [0.0, 1.0] {
                ctrl.push([p[0], p[1], z, w]);
            }
        }
        std::sync::Arc::new(NurbsSurface::new(
            [1, 2],
            [
                vec![0.0, 0.0, 1.0, 1.0],
                vec![
                    0.0, 0.0, 0.0, 0.25, 0.25, 0.5, 0.5, 0.75, 0.75, 1.0, 1.0, 1.0,
                ],
            ],
            [2, 9],
            ctrl,
            [false, true],
        ))
    }

    /// A face of a surface closed in v that lies across the seam has its
    /// boundary at v = 0 on one side and 2 pi on the other. Its fill must be
    /// the patch the loop bounds, not the turn the loop does not go round.
    #[test]
    fn a_face_across_the_seam_of_a_surface_closed_in_v_is_only_the_patch() {
        // 0.8 rad either side of the seam, z from 0.2 to 0.8.
        let at = |a: f64, z: f64| [a.cos(), a.sin(), z];
        let mut loop_: Vec<V3> = Vec::new();
        for i in 0..=16 {
            loop_.push(at(-0.4 + 0.8 * i as f64 / 16.0, 0.2));
        }
        for i in 0..=8 {
            loop_.push(at(0.4, 0.2 + 0.6 * i as f64 / 8.0));
        }
        for i in (0..=16).rev() {
            loop_.push(at(-0.4 + 0.8 * i as f64 / 16.0, 0.8));
        }
        for i in (0..=8).rev() {
            loop_.push(at(-0.4, 0.2 + 0.6 * i as f64 / 8.0));
        }
        loop_.dedup();
        loop_.pop();
        let face = Face {
            loops: vec![loop_],
            surface: Surface::Spline(revolved()),
            reversed: false,
            color: None,
            material: None,
        };
        let mut out = Vec::new();
        tessellate(&face, &mut out);
        let area: f64 = out
            .iter()
            .map(|t| {
                let c = cross(sub(t.p[1], t.p[0]), sub(t.p[2], t.p[0]));
                dot(c, c).sqrt() / 2.0
            })
            .sum();
        let want = 0.8 * 0.6;
        assert!(!out.is_empty());
        assert!((area - want).abs() / want < 0.15, "{area} of {want}");
    }

    #[test]
    fn a_slanted_polygon_ring_on_a_cone_is_not_split_to_the_limit() {
        // A cylinder cut by a slanted plane (the end of a mitred pipe): the
        // rim climbs the cylinder and is stored as a 64-point polygon, whose
        // chords leave the surface by their sag. Measured against the 3D
        // middle of each chord, every edge was split to the depth limit
        // (256 points an edge); against the middle carried onto the surface,
        // none is.
        for (r0, k) in [(10.0, 0.0), (232.6875, 1.1538)] {
            let ring: Vec<V3> = (0..64)
                .map(|i| {
                    let a = TAU * i as f64 / 64.0;
                    let h = 5.0 * a.cos();
                    let r = r0 + k * h;
                    [r * a.cos(), r * a.sin(), h]
                })
                .collect();
            let f = super::tests::cone_face(r0, k, vec![ring.clone()]);
            let prm = param_of(&f).unwrap();
            let uv = cone_loop_uv(&prm, &ring);
            // A cylinder's chords already land on the surface's own chord;
            // a cone's need a few halvings. Before, each edge took 256.
            let most = if k == 0.0 {
                ring.len()
            } else {
                16 * ring.len()
            };
            assert!(uv.len() <= most, "r0 {r0}, k {k}: {} points", uv.len());
            // And the face is still filled.
            if k == 0.0 {
                let mut out = Vec::new();
                tessellate(&f, &mut out);
                assert!(!out.is_empty());
            }
        }
    }

    #[test]
    fn fx_hashes_a_key_a_word_at_a_time() {
        use std::hash::{Hash, Hasher};
        let key: [u64; 3] = [1.5f64.to_bits(), (-2.25f64).to_bits(), 1e300f64.to_bits()];
        let mut h = Fx::default();
        key.hash(&mut h);
        // The length, then each word: four rounds.
        let mut want = Fx::default();
        want.write_u64(3);
        for w in key {
            want.write_u64(w);
        }
        assert_eq!(h.finish(), want.finish());
        // Bytes that are not whole words still count, one round each.
        let mut a = Fx::default();
        a.write(&[1, 2, 3, 4, 5, 6, 7, 8, 9]);
        let mut b = Fx::default();
        b.write(&[1, 2, 3, 4, 5, 6, 7, 8, 10]);
        assert_ne!(a.finish(), b.finish());
    }

    #[test]
    fn a_torus_normal_is_that_of_its_angles() {
        // The normal is found from the point's direction round the axis, not
        // from its angle and back: the same, to rounding, for a ring, a
        // negative minor radius, and a tube wider than the ring.
        for (major, minor) in [(5.0, 1.5), (5.0, -1.5), (1.0, 3.0)] {
            let (center, axis, e1) = ([1.0, -2.0, 0.5], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
            let e2 = cross(axis, e1);
            let f = Face {
                loops: Vec::new(),
                surface: Surface::Torus {
                    center,
                    axis,
                    major,
                    minor,
                    uvec: e1,
                },
                reversed: false,
                color: None,
                material: None,
            };
            let prm = param_of(&f).unwrap();
            for i in 0..24 {
                for j in 0..12 {
                    let (lon, lat) = (TAU * i as f64 / 24.0 + 0.01, TAU * j as f64 / 12.0 + 0.02);
                    let p = (prm.eval)(lon, lat);
                    let rel = sub(p, center);
                    let a = dot(rel, e2).atan2(dot(rel, e1));
                    let dir = add(mul(e1, a.cos()), mul(e2, a.sin()));
                    let want = mul(unit(sub(rel, mul(dir, major))), minor.signum());
                    let got = (prm.normal)(p);
                    let d = sub(got, want);
                    assert!(
                        dot(d, d).sqrt() < 1e-12,
                        "{major} {minor} at {lon} {lat}: {got:?} {want:?}"
                    );
                }
            }
            // A point on the axis takes e1, as the angle of (0, 0) is 0.
            let on_axis = add(center, mul(axis, 0.25));
            let want = mul(unit(sub([0.0, 0.0, 0.25], mul(e1, major))), minor.signum());
            let got = (prm.normal)(on_axis);
            let d = sub(got, want);
            assert!(dot(d, d).sqrt() < 1e-12, "{got:?} {want:?}");
        }
    }

    /// The search for a point's parameters lands back on points of the
    /// surface, in order along a boundary (seeded by the last) and alone
    /// (from the grid).
    #[test]
    fn a_spline_point_is_found_again_from_its_place() {
        for nb in [revolved(), tube()] {
            let prm = spline_param(&nb).expect("a surface");
            let su = if nb.periodic[0] { TAU } else { TAU / 2.0 };
            for k in 0..200 {
                let t = k as f64 / 200.0;
                let (u, v) = (
                    su * (0.05 + 0.9 * t),
                    TAU * (0.03 + 0.9 * (t * 7.0).fract()),
                );
                let p = (prm.eval)(u, v);
                let uv = (prm.uv)(p);
                let q = (prm.eval)(uv[0], uv[1]);
                let d = dot(sub(p, q), sub(p, q)).sqrt();
                assert!(d < 1e-9, "({u}, {v}) came back as {uv:?}, {d:e} off");
            }
        }
    }

    /// A spline's points come with their normals from one pass over the
    /// control points: the very point `NurbsSurface::eval` gives, and the
    /// very normal `NurbsSurface::normal` gives (at the same parameters).
    #[test]
    fn a_spline_point_and_its_normal_are_those_of_the_surface() {
        for nb in [revolved(), tube()] {
            let prm = spline_param(&nb).expect("a surface");
            let ((u0, u1), (v0, v1)) = (nb.range(0), nb.range(1));
            let su = if nb.periodic[0] { TAU } else { TAU / 2.0 };
            let (ku, kv) = ((u1 - u0) / su, (v1 - v0) / TAU);
            for i in 1..40 {
                for j in 1..40 {
                    let (u, v) = (su * i as f64 / 40.0, TAU * (j as f64 / 40.0 + 0.003));
                    let p = (prm.eval)(u, v);
                    let (pu, pv) = (u0 + u * ku, v0 + v * kv);
                    assert_eq!(p, nb.eval(pu, pv), "({u}, {v})");
                    let m = nb.normal(pu, pv);
                    let want = mul(m, 1.0 / dot(m, m).sqrt());
                    assert_eq!((prm.normal)(p), want, "({u}, {v})");
                }
            }
        }
    }

    /// Two strips side by side share a column: its points are made once
    /// (they were made by each, twice over on every spline face).
    #[test]
    fn a_fill_makes_each_point_once() {
        let at = |a: f64, z: f64| [a.cos(), a.sin(), z];
        let mut patch: Vec<V3> = Vec::new();
        for i in 0..16 {
            patch.push(at(0.3 + 1.2 * i as f64 / 16.0, 0.2));
        }
        for i in 0..8 {
            patch.push(at(1.5, 0.2 + 0.6 * i as f64 / 8.0));
        }
        for i in 0..16 {
            patch.push(at(1.5 - 1.2 * i as f64 / 16.0, 0.8));
        }
        for i in 0..8 {
            patch.push(at(0.3, 0.8 - 0.6 * i as f64 / 8.0));
        }
        let face = Face {
            loops: vec![patch],
            surface: Surface::Spline(revolved()),
            reversed: false,
            color: None,
            material: None,
        };
        let mut prm = param_of(&face).expect("a surface");
        let seen: std::rc::Rc<std::cell::RefCell<std::collections::HashMap<[u64; 2], usize>>> =
            Default::default();
        let inner = std::mem::replace(&mut prm.eval, Box::new(|_, _| [0.0; 3]));
        prm.eval = {
            let seen = seen.clone();
            Box::new(move |u, v| {
                *seen
                    .borrow_mut()
                    .entry([u.to_bits(), v.to_bits()])
                    .or_default() += 1;
                inner(u, v)
            })
        };
        let mut out = Vec::new();
        curved_flat(&face, &prm, &mut out);
        assert!(out.len() > 100, "{} triangles", out.len());
        let seen = seen.borrow();
        let twice = seen.values().filter(|&&n| n > 1).count();
        assert_eq!(
            twice,
            0,
            "{twice} of {} points made more than once",
            seen.len()
        );
    }

    /// The fill gives each corner the surface's normal there, as `smooth`
    /// did for it: the points of a cell's sides are made once, with their
    /// normals, instead of at every triangle.
    #[test]
    fn a_filled_face_has_the_surface_normal_at_every_corner() {
        let circle = |r: f64, z: f64| -> Vec<V3> {
            (0..64)
                .map(|i| {
                    let a = TAU * i as f64 / 64.0;
                    [r * a.cos(), r * a.sin(), z]
                })
                .collect()
        };
        let cone = Face {
            loops: vec![circle(4.0, 0.0), circle(2.0, 2.0)],
            surface: Surface::Cone {
                center: [0.0; 3],
                axis: [0.0, 0.0, 1.0],
                major: [4.0, 0.0, 0.0],
                ratio: 1.0,
                sin: 1.0 / 5.0_f64.sqrt(),
                cos: 2.0 / 5.0_f64.sqrt(),
            },
            reversed: false,
            color: None,
            material: None,
        };
        let at = |a: f64, z: f64| [a.cos(), a.sin(), z];
        let mut patch: Vec<V3> = Vec::new();
        for i in 0..16 {
            patch.push(at(0.3 + 1.2 * i as f64 / 16.0, 0.2));
        }
        for i in 0..8 {
            patch.push(at(1.5, 0.2 + 0.6 * i as f64 / 8.0));
        }
        for i in 0..16 {
            patch.push(at(1.5 - 1.2 * i as f64 / 16.0, 0.8));
        }
        for i in 0..8 {
            patch.push(at(0.3, 0.8 - 0.6 * i as f64 / 8.0));
        }
        let spline = Face {
            loops: vec![patch],
            surface: Surface::Spline(revolved()),
            reversed: false,
            color: None,
            material: None,
        };
        for f in [cone, spline] {
            let mut out = Vec::new();
            tessellate(&f, &mut out);
            assert!(!out.is_empty());
            // A fresh parametrisation: its normals are found anew.
            let prm = param_of(&f).unwrap();
            for t in &out {
                let vn = t.vn.expect("every corner has a normal");
                for k in 0..3 {
                    let want = (prm.normal)(t.p[k]);
                    if !(want.iter().all(|x| x.is_finite()) && dot(want, want) > 0.25) {
                        continue;
                    }
                    let d = sub(vn[k], want);
                    assert!(
                        dot(d, d).sqrt() < 1e-6,
                        "{:?}: {:?} {want:?}",
                        t.p[k],
                        vn[k]
                    );
                }
            }
        }
    }
}
