//! Turning the view of a 3D drawing without walking its entities again.
//!
//! The surfaces and 3D lines of a drawing the GPU draws are kept in drawing
//! coordinates ([`WorldScene`]), so a new view angle is only a matrix for
//! them. The flat shapes (text, hatches, 2D polylines, points) used to be
//! made again by walking every entity. Here they are recorded once, from a
//! fixed angle, together with the transform each was made with, and any other
//! angle is made from that recording.
//!
//! A flat shape is a 2D drawing in its entity's plane, placed by an affine
//! transform `xf` (entity to view): its points are `A·p + t` for the entity's
//! own coordinates `p`. Seen from another angle the same shape is `A'·p + t'`,
//! so its points move by one 2D affine map `T = A'·A⁻¹` (per shape). That needs
//! `A` to be invertible: the plane must not be edge-on in the recorded view
//! (a wall seen along its face), so the capture angles are tried in turn until
//! none is. Text keeps its size and direction as functions of `xf`
//! ([`Affine::y_scale`], [`Affine::rotation`]), which are recomputed.
//!
//! The same recording also gives each point of a flat shape back in drawing
//! coordinates ([`Lift`]): the viewer uploads the shapes once that way, and
//! the GPU turns them with the view's matrix, as it does the surfaces.

use crate::scene::*;
use rayon::prelude::*;
use std::sync::Arc;

/// The angles (azimuth, elevation in degrees) the flat shapes are recorded
/// from: oblique, so that few planes are edge-on; the first one that leaves
/// none edge-on is used.
pub const CAPTURE_VIEWS: [(f64, f64); 4] =
    [(35.0, 50.0), (215.0, 30.0), (120.0, 70.0), (300.0, -40.0)];

/// A plane is edge-on when its projected area falls below this share of the
/// area its own axes span.
const EDGE_ON: f64 = 0.05;

pub struct Template {
    /// Identifies this recording (for the GPU's buffers).
    id: u64,
    /// The inverse of the recorded view (a rotation: its transpose).
    view_inv: Affine,
    /// The recorded layout, without its shapes (see `prims`).
    geom: Geometry,
    /// The shapes, in the recorded view.
    prims: Vec<Prim>,
    /// The distinct transforms the shapes were made with.
    xfs: Vec<Affine>,
    /// Per shape, the index into `xfs`.
    xf_of: Vec<u32>,
    /// Per transform, from the recorded view back to drawing coordinates.
    lifts: Vec<Lift>,
    /// The box (min xyz, max xyz) of the shapes in drawing coordinates.
    flat_box: Option<[f64; 6]>,
}

/// Where a point of a flat shape, as recorded, is in drawing coordinates:
/// `m · p + t`. The shape's plane is not edge-on in the recorded view, so the
/// point the view flattened is found again.
#[derive(Clone, Copy, Debug)]
pub struct Lift {
    /// Columns: what one unit along the recorded x and y moves in the drawing.
    pub m: [[f64; 2]; 3],
    pub t: [f64; 3],
}

impl Lift {
    pub fn at(&self, p: P) -> [f64; 3] {
        std::array::from_fn(|r| self.m[r][0] * p[0] + self.m[r][1] * p[1] + self.t[r])
    }

    /// How much longer a length of the recorded view can get in another
    /// view (at most; the Frobenius norm of `m`).
    pub fn stretch(&self) -> f64 {
        self.m
            .iter()
            .map(|r| r[0] * r[0] + r[1] * r[1])
            .sum::<f64>()
            .sqrt()
    }
}

static NEXT_ID: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

/// One shape's map from the recorded view to another.
struct Tx {
    m: [[f64; 2]; 2],
    t: [f64; 2],
    /// Rotation and vertical scale of the transform of the recorded view and
    /// of the new one (text direction and size follow them).
    rot0: f64,
    ys0: f64,
    rot1: f64,
    ys1: f64,
}

impl Tx {
    fn pt(&self, p: P) -> P {
        [
            self.m[0][0] * p[0] + self.m[0][1] * p[1] + self.t[0],
            self.m[1][0] * p[0] + self.m[1][1] * p[1] + self.t[1],
        ]
    }

    fn vec(&self, v: P) -> P {
        [
            self.m[0][0] * v[0] + self.m[0][1] * v[1],
            self.m[1][0] * v[0] + self.m[1][1] * v[1],
        ]
    }
}

impl Template {
    /// The recording of `geom`, built in `view0`, whose shapes were made with
    /// the transforms `rec`. `None` when a shape cannot be turned.
    pub(crate) fn new(mut geom: Geometry, rec: Vec<Affine>, view0: &Affine) -> Option<Template> {
        let note = |why: &str| {
            if std::env::var_os("DWGVIEW_PROFILE").is_some() {
                eprintln!("turn: not recorded from {view0:?}: {why}");
            }
        };
        if rec.len() != geom.prims.len() || geom.world.is_none() {
            note(&format!(
                "{} transforms for {} shapes",
                rec.len(),
                geom.prims.len()
            ));
            return None;
        }
        // The recording's own copy of the surfaces is not kept: `project` is
        // given the scene, and a big model's is gigabytes.
        geom.world = None;
        let view_inv = inverse_of_rotation(view0);
        let mut xfs: Vec<Affine> = Vec::new();
        let mut xf_of = Vec::with_capacity(rec.len());
        let mut index: std::collections::HashMap<[u64; 12], u32> = Default::default();
        for xf in &rec {
            let key = bits(xf);
            let i = *index.entry(key).or_insert_with(|| {
                xfs.push(*xf);
                (xfs.len() - 1) as u32
            });
            xf_of.push(i);
        }
        let bad = xfs.iter().filter(|xf| !turnable(xf, &view_inv)).count();
        if bad > 0 {
            note(&format!(
                "{bad} of {} transforms are edge-on or collapsed",
                xfs.len()
            ));
            return None;
        }
        let lifts: Vec<Lift> = xfs.iter().map(|xf| lift(xf, &view_inv)).collect();
        let prims = std::mem::take(&mut geom.prims);
        let mut flat_box: Option<[f64; 6]> = None;
        for (p, &i) in prims.iter().zip(&xf_of) {
            if !p.bbox.iter().all(|v| v.is_finite()) {
                continue;
            }
            let b = p.bbox;
            for q in [[b[0], b[1]], [b[2], b[1]], [b[0], b[3]], [b[2], b[3]]] {
                let w = lifts[i as usize].at(q);
                let fb = flat_box.get_or_insert([w[0], w[1], w[2], w[0], w[1], w[2]]);
                for k in 0..3 {
                    fb[k] = fb[k].min(w[k]);
                    fb[k + 3] = fb[k + 3].max(w[k]);
                }
            }
        }
        Some(Template {
            id: NEXT_ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
            view_inv,
            geom,
            prims,
            xfs,
            xf_of,
            lifts,
            flat_box,
        })
    }

    pub fn id(&self) -> u64 {
        self.id
    }

    /// The shapes as recorded (in the order of every [`Template::project`]).
    pub fn prims(&self) -> &[Prim] {
        &self.prims
    }

    /// The lift of shape `i` (see [`Lift`]).
    pub fn lift_of(&self, i: usize) -> Option<&Lift> {
        self.lifts.get(*self.xf_of.get(i)? as usize)
    }

    /// The most any length of the recorded shapes stretches in another view.
    pub fn stretch(&self) -> f64 {
        self.lifts.iter().map(Lift::stretch).fold(1.0, f64::max)
    }

    /// The bounds of the shapes seen through `view` (a box around them: the
    /// view of their box in drawing coordinates).
    pub fn bounds_in(&self, view: &Affine) -> Option<[f64; 4]> {
        let b = self.flat_box?;
        let mut r = [f64::MAX, f64::MAX, f64::MIN, f64::MIN];
        for c in 0..8usize {
            let p = std::array::from_fn(|k| if c >> k & 1 == 0 { b[k] } else { b[k + 3] });
            let q = view.apply3(p);
            r = [
                r[0].min(q[0]),
                r[1].min(q[1]),
                r[2].max(q[0]),
                r[3].max(q[1]),
            ];
        }
        Some(r)
    }

    /// Shapes `ids` (indices, as in [`Template::prims`]) seen through `view`.
    pub fn turn_some(&self, ids: &[u32], view: &Affine) -> Vec<Prim> {
        let mut maps: std::collections::HashMap<u32, Tx> = Default::default();
        ids.iter()
            .filter_map(|&i| {
                let p = self.prims.get(i as usize)?;
                let x = self.xf_of[i as usize];
                let t = maps
                    .entry(x)
                    .or_insert_with(|| self.map(&self.xfs[x as usize], view));
                Some(turned(p, t))
            })
            .collect()
    }

    /// The map of the shapes made with `xf0` from the recorded view to `view`.
    fn map(&self, xf0: &Affine, view: &Affine) -> Tx {
        let world = xf0.then(&self.view_inv);
        let xf1 = world.then(view);
        let det = xf0.a * xf0.d - xf0.b * xf0.c;
        // A⁻¹ = 1/det · [[d, -c], [-b, a]]
        let inv = [[xf0.d / det, -xf0.c / det], [-xf0.b / det, xf0.a / det]];
        let a1 = [[xf1.a, xf1.c], [xf1.b, xf1.d]];
        let m = [
            [
                a1[0][0] * inv[0][0] + a1[0][1] * inv[1][0],
                a1[0][0] * inv[0][1] + a1[0][1] * inv[1][1],
            ],
            [
                a1[1][0] * inv[0][0] + a1[1][1] * inv[1][0],
                a1[1][0] * inv[0][1] + a1[1][1] * inv[1][1],
            ],
        ];
        let t = [
            xf1.e - (m[0][0] * xf0.e + m[0][1] * xf0.f),
            xf1.f - (m[1][0] * xf0.e + m[1][1] * xf0.f),
        ];
        Tx {
            m,
            t,
            rot0: xf0.rotation(),
            ys0: xf0.y_scale(),
            rot1: xf1.rotation(),
            ys1: xf1.y_scale(),
        }
    }

    /// The layout seen through `view`: the recorded shapes moved, the 3D
    /// scene turned.
    pub(crate) fn project(self: &Arc<Self>, scene: Arc<WorldScene>, view: &Affine) -> Geometry {
        let t0 = std::time::Instant::now();
        // One map per distinct transform.
        let maps: Vec<Tx> = self.xfs.par_iter().map(|xf0| self.map(xf0, view)).collect();
        let prims: Vec<Prim> = self
            .prims
            .par_iter()
            .zip(self.xf_of.par_iter())
            .map(|(p, &i)| turned(p, &maps[i as usize]))
            .collect();
        let mut bounds: Option<[f64; 4]> = None;
        for p in &prims {
            bounds = Some(match bounds {
                None => p.bbox,
                Some(b) => [
                    b[0].min(p.bbox[0]),
                    b[1].min(p.bbox[1]),
                    b[2].max(p.bbox[2]),
                    b[3].max(p.bbox[3]),
                ],
            });
        }
        let t1 = t0.elapsed();
        let mut g = self.geom.clone();
        g.tri_start = prims.len();
        g.prims = prims;
        // The 3D scene is drawn by the GPU through the view's matrix.
        let wv = WorldView::new(scene, view);
        g.depth = Some(wv.depth);
        g.bounds = Some(match bounds {
            None => wv.bounds,
            Some(b) => [
                b[0].min(wv.bounds[0]),
                b[1].min(wv.bounds[1]),
                b[2].max(wv.bounds[2]),
                b[3].max(wv.bounds[3]),
            ],
        });
        g.world = Some(wv);
        g.turn = Some(self.clone());
        if std::env::var_os("DWGVIEW_PROFILE").is_some() {
            eprintln!(
                "turn: {} shapes moved in {t1:?}, assembled in {:?}",
                g.prims.len(),
                t0.elapsed() - t1
            );
        }
        g
    }
}

fn bits(xf: &Affine) -> [u64; 12] {
    [
        xf.a, xf.b, xf.c, xf.d, xf.e, xf.f, xf.g, xf.h, xf.i, xf.j, xf.k, xf.l,
    ]
    .map(f64::to_bits)
}

/// The lift of the shapes made with `xf0` (see [`Lift`]): a recorded point
/// `p` is `A·l + t0` for the shape's own point `l` (on its plane, z = 0),
/// which lies at `W·l + w` in the drawing.
fn lift(xf0: &Affine, view_inv: &Affine) -> Lift {
    let w = xf0.then(view_inv);
    let det = xf0.a * xf0.d - xf0.b * xf0.c;
    let inv = [[xf0.d / det, -xf0.c / det], [-xf0.b / det, xf0.a / det]];
    let cols = [[w.a, w.b, w.i], [w.c, w.d, w.j]];
    let m: [[f64; 2]; 3] = std::array::from_fn(|r| {
        std::array::from_fn(|c| cols[0][r] * inv[0][c] + cols[1][r] * inv[1][c])
    });
    let t0 = [xf0.e, xf0.f];
    let t = std::array::from_fn(|r| [w.e, w.f, w.l][r] - (m[r][0] * t0[0] + m[r][1] * t0[1]));
    Lift { m, t }
}

/// The inverse of a rotation-only view (no offset): the transpose.
fn inverse_of_rotation(v: &Affine) -> Affine {
    let r = v.rows();
    Affine::from_rows([
        [r[0][0], r[1][0], r[2][0], 0.0],
        [r[0][1], r[1][1], r[2][1], 0.0],
        [r[0][2], r[1][2], r[2][2], 0.0],
    ])
}

/// Whether a shape made with `xf0` can be moved to another view: its plane is
/// not edge-on in the recorded view and its own axes are not collapsed.
fn turnable(xf0: &Affine, view_inv: &Affine) -> bool {
    let w = xf0.then(view_inv);
    let wx = [w.a, w.b, w.i];
    let wy = [w.c, w.d, w.j];
    let len = |v: [f64; 3]| (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    let span = len(wx) * len(wy);
    let det = xf0.a * xf0.d - xf0.b * xf0.c;
    span > 0.0 && span.is_finite() && det.abs() > EDGE_ON * span
}

fn bbox_of(pts: &[P]) -> [f64; 4] {
    let mut bb = [
        f64::INFINITY,
        f64::INFINITY,
        f64::NEG_INFINITY,
        f64::NEG_INFINITY,
    ];
    for p in pts {
        bb = [
            bb[0].min(p[0]),
            bb[1].min(p[1]),
            bb[2].max(p[0]),
            bb[3].max(p[1]),
        ];
    }
    bb
}

/// `p` moved by `t`; its bounding box follows.
fn turned(p: &Prim, t: &Tx) -> Prim {
    let (shape, bbox) = match &p.shape {
        Shape::Poly { pts, closed } => {
            let q: Vec<P> = pts.iter().map(|&a| t.pt(a)).collect();
            let bb = bbox_of(&q);
            (
                Shape::Poly {
                    pts: q,
                    closed: *closed,
                },
                bb,
            )
        }
        Shape::Fill(pts) => {
            let q: Vec<P> = pts.iter().map(|&a| t.pt(a)).collect();
            let bb = bbox_of(&q);
            (Shape::Fill(q), bb)
        }
        Shape::Point(a) => {
            let q = t.pt(*a);
            (Shape::Point(q), [q[0], q[1], q[0], q[1]])
        }
        Shape::Ray { origin, dir, both } => {
            let o = t.pt(*origin);
            let d = t.vec(*dir);
            let n = d[0].hypot(d[1]);
            let d = if n > 0.0 && n.is_finite() {
                [d[0] / n, d[1] / n]
            } else {
                *dir
            };
            (
                Shape::Ray {
                    origin: o,
                    dir: d,
                    both: *both,
                },
                [o[0], o[1], o[0], o[1]],
            )
        }
        Shape::Text(s) => {
            let pos = t.pt(s.pos);
            let r = if t.ys0 > 0.0 && t.ys0.is_finite() {
                t.ys1 / t.ys0
            } else {
                1.0
            };
            let height = s.height * r;
            let w =
                height * 0.6 * s.text.lines().map(|l| l.chars().count()).max().unwrap_or(1) as f64;
            let hh = height * 1.2 * s.text.lines().count().max(1) as f64;
            let shape = Shape::Text(TextShape {
                pos,
                height,
                rotation: s.rotation - t.rot0 + t.rot1,
                text: s.text.clone(),
                h: s.h,
                v: s.v,
                style: s.style,
                extra: s
                    .extra
                    .iter()
                    .map(|e| TextRun {
                        height: e.height * r,
                        ..e.clone()
                    })
                    .collect(),
            });
            (shape, [pos[0] - w, pos[1] - hh, pos[0] + w, pos[1] + hh])
        }
        Shape::Hatch(h) => {
            let data = turned_hatch(h, t);
            let bb = data.bounds().unwrap_or(p.bbox);
            (Shape::Hatch(Arc::new(data)), bb)
        }
    };
    Prim {
        shape,
        layer: p.layer,
        color: p.color,
        entity: p.entity,
        source: p.source,
        bbox,
        dashing: p.dashing.clone(),
        alpha: p.alpha,
    }
}

fn turned_hatch(h: &HatchData, t: &Tx) -> HatchData {
    let ring = |r: &[P]| -> Vec<P> { r.iter().map(|&a| t.pt(a)).collect() };
    let lines = h
        .lines
        .iter()
        .filter_map(|f| {
            let d = t.vec(f.dir);
            let k = d[0].hypot(d[1]);
            (k > 0.0).then(|| HatchLines {
                origin: t.pt(f.origin),
                dir: [d[0] / k, d[1] / k],
                step: t.vec(f.step),
                dashes: f.dashes.iter().map(|x| x * k).collect(),
            })
        })
        .collect();
    HatchData {
        polys: h
            .polys
            .iter()
            .map(|p| HatchPoly {
                outer: ring(&p.outer),
                holes: p.holes.iter().map(|r| ring(r)).collect(),
            })
            .collect(),
        tris: h
            .tris
            .iter()
            .map(|tri| [t.pt(tri[0]), t.pt(tri[1]), t.pt(tri[2])])
            .collect(),
        solid: h.solid,
        lines,
        gradient: h.gradient.map(|(c1, c2, a)| {
            let v = t.vec([a.cos(), a.sin()]);
            (c1, c2, v[1].atan2(v[0]))
        }),
        source: h.source,
        clip: h.clip,
    }
}
