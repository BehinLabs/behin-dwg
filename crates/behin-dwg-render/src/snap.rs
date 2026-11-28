//! Object snaps, as a surveyor uses them: ends, midpoints, centres, nodes,
//! insertion points, intersections, the foot of a perpendicular, and the
//! nearest point on a line.
//!
//! The drawn geometry is tessellated (an arc is a run of short chords), so
//! ends, midpoints and centres come from the entity's own data where its
//! transform into the view is known (a model-space entity; see
//! [`SnapQuery::model`]), with its true 3D point. Elsewhere (inside a block,
//! on a paper layout) they come from the drawn shapes: their ends and sharp
//! corners, and the midpoints of the straight runs between corners.
//! Intersections, perpendiculars and nearest points are found on the drawn
//! segments, which are what the user sees.

use std::collections::HashSet;

use behin_dwg::bits::Point3;
use behin_dwg::objects::ObjectData;

use crate::scene::{Affine, Document, Geometry, P, Shape, is_z_axis, ocs_axes};

/// Snap modes: a bit set of [`SnapKind::bit`]s.
pub mod modes {
    /// Snap to ends.
    pub const END: u32 = 1;
    /// Snap to midpoints.
    pub const MID: u32 = 1 << 1;
    /// Snap to centres.
    pub const CENTER: u32 = 1 << 2;
    /// Snap to nodes (POINT entities).
    pub const NODE: u32 = 1 << 3;
    /// Snap to insertion points.
    pub const INSERT: u32 = 1 << 4;
    /// Snap to intersections.
    pub const INTERSECTION: u32 = 1 << 5;
    /// Snap to the foot of a perpendicular.
    pub const PERPENDICULAR: u32 = 1 << 6;
    /// Snap to the nearest point on a line.
    pub const NEAREST: u32 = 1 << 7;
    /// What a surveyor wants on by default (the point-like snaps).
    pub const DEFAULT: u32 = END | MID | CENTER | NODE | INSERT | INTERSECTION;
    /// Every mode.
    pub const ALL: u32 = DEFAULT | PERPENDICULAR | NEAREST;
}

/// What a snap landed on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SnapKind {
    /// The end of a line, arc or polyline.
    End,
    /// The midpoint of a segment.
    Mid,
    /// The centre of a circle or arc.
    Center,
    /// A POINT entity.
    Node,
    /// The insertion point of a block.
    Insert,
    /// The crossing of two drawn segments.
    Intersection,
    /// The foot of the perpendicular from the query's `from` point.
    Perpendicular,
    /// The nearest point on a drawn line.
    Nearest,
}

impl SnapKind {
    /// This kind's bit in a [`modes`] set.
    pub fn bit(self) -> u32 {
        match self {
            SnapKind::End => modes::END,
            SnapKind::Mid => modes::MID,
            SnapKind::Center => modes::CENTER,
            SnapKind::Node => modes::NODE,
            SnapKind::Insert => modes::INSERT,
            SnapKind::Intersection => modes::INTERSECTION,
            SnapKind::Perpendicular => modes::PERPENDICULAR,
            SnapKind::Nearest => modes::NEAREST,
        }
    }

    /// Ranks of the choice: a point of the drawing (0) wins over the foot of
    /// a perpendicular (1), which wins over the nearest point on a line (2).
    fn rank(self) -> u8 {
        match self {
            SnapKind::Perpendicular => 1,
            SnapKind::Nearest => 2,
            _ => 0,
        }
    }
}

/// A snapped point: in the geometry's space, with the drawing point it is
/// when the entity said so (its own XYZ).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SnapHit {
    /// What the snap landed on.
    pub kind: SnapKind,
    /// The snapped point, in the geometry's space.
    pub p: P,
    /// The point's drawing coordinates, when the entity gave its own XYZ.
    pub world: Option<[f64; 3]>,
}

/// Where to snap.
pub struct SnapQuery<'a> {
    /// The tap, in the geometry's space.
    pub p: P,
    /// How far a snap may be from the tap (geometry units).
    pub reach: f64,
    /// [`modes`] bits.
    pub modes: u32,
    /// The point measured from, for [`SnapKind::Perpendicular`].
    pub from: Option<P>,
    /// Whether the layer with this index is visible (hidden layers are not snapped to).
    pub visible: &'a dyn Fn(u32) -> bool,
    /// For [`snap`]: the transform taking model-space drawing coordinates
    /// into the geometry's space (the view's [`Affine`]), when the geometry
    /// is of the model; `None` on a paper layout. [`snap_pieces`] takes its
    /// projection instead.
    pub model: Option<&'a Affine>,
}

/// More segments than this near a tap: intersections are not looked for
/// (a pairwise search), only the other snaps.
const MAX_INTERSECTION_SEGMENTS: usize = 3000;

/// A turn sharper than this (radians) is a corner of the drawn line, not a
/// step of a tessellated curve (arcs turn 3.6° a step; see `steps_for`).
const CORNER_TURN: f64 = 0.17;

struct Best {
    hit: Option<(SnapHit, u8, f64)>,
}

impl Best {
    fn offer(&mut self, hit: SnapHit, d: f64) {
        let r = hit.kind.rank();
        let better = match &self.hit {
            None => true,
            Some((_, br, bd)) => r < *br || (r == *br && d < *bd),
        };
        if better {
            self.hit = Some((hit, r, d));
        }
    }
}

fn dist(a: P, b: P) -> f64 {
    (a[0] - b[0]).hypot(a[1] - b[1])
}

/// The point of segment `a`–`b` nearest `p`, and where along it (0..1).
fn closest_on_segment(p: P, a: P, b: P) -> (P, f64) {
    let d = [b[0] - a[0], b[1] - a[1]];
    let len2 = d[0] * d[0] + d[1] * d[1];
    if len2 == 0.0 {
        return (a, 0.0);
    }
    let t = (((p[0] - a[0]) * d[0] + (p[1] - a[1]) * d[1]) / len2).clamp(0.0, 1.0);
    ([a[0] + t * d[0], a[1] + t * d[1]], t)
}

/// The foot of the perpendicular from `p` to the line through `a`–`b`, if it
/// falls on the segment.
fn foot_on_segment(p: P, a: P, b: P) -> Option<P> {
    let d = [b[0] - a[0], b[1] - a[1]];
    let len2 = d[0] * d[0] + d[1] * d[1];
    if len2 == 0.0 {
        return None;
    }
    let t = ((p[0] - a[0]) * d[0] + (p[1] - a[1]) * d[1]) / len2;
    (-1e-12..=1.0 + 1e-12)
        .contains(&t)
        .then(|| [a[0] + t * d[0], a[1] + t * d[1]])
}

/// Where segments `a`–`b` and `c`–`d` cross, if they do.
fn segment_intersection(a: P, b: P, c: P, d: P) -> Option<P> {
    let r = [b[0] - a[0], b[1] - a[1]];
    let s = [d[0] - c[0], d[1] - c[1]];
    let den = r[0] * s[1] - r[1] * s[0];
    let scale = (r[0].abs() + r[1].abs()) * (s[0].abs() + s[1].abs());
    if den.abs() <= 1e-12 * scale || scale == 0.0 {
        return None; // parallel
    }
    let q = [c[0] - a[0], c[1] - a[1]];
    let t = (q[0] * s[1] - q[1] * s[0]) / den;
    let u = (q[0] * r[1] - q[1] * r[0]) / den;
    let e = 1e-9;
    let at_end = |v: f64| v.abs() <= e || (v - 1.0).abs() <= e;
    // Segments that only touch end to end (a polyline's joints, a curve's
    // steps) do not cross; an end on another's middle (a T) does.
    let inside = (-e..=1.0 + e).contains(&t) && (-e..=1.0 + e).contains(&u);
    (inside && !(at_end(t) && at_end(u))).then(|| [a[0] + t * r[0], a[1] + t * r[1]])
}

/// An OCS point (with elevation `z`) in WCS.
fn ocs_to_wcs(x: f64, y: f64, z: f64, ext: Point3) -> [f64; 3] {
    if is_z_axis(ext) {
        return [x, y, z];
    }
    let (ax, ay) = ocs_axes(ext);
    let l = (ext.x * ext.x + ext.y * ext.y + ext.z * ext.z).sqrt();
    let n = if l > 0.0 {
        [ext.x / l, ext.y / l, ext.z / l]
    } else {
        [0.0, 0.0, 1.0]
    };
    [
        ax[0] * x + ay[0] * y + n[0] * z,
        ax[1] * x + ay[1] * y + n[1] * z,
        ax[2] * x + ay[2] * y + n[2] * z,
    ]
}

/// The centre of a bulged segment `a`–`b` and the point halfway along its arc.
pub(crate) fn bulge_arc(a: P, b: P, bulge: f64) -> Option<(P, P)> {
    let chord = [b[0] - a[0], b[1] - a[1]];
    let len = chord[0].hypot(chord[1]);
    if len == 0.0 || bulge == 0.0 || !bulge.is_finite() {
        return None;
    }
    let mid = [(a[0] + b[0]) / 2.0, (a[1] + b[1]) / 2.0];
    // Left of a→b for a positive (counter-clockwise) bulge.
    let left = [-chord[1] / len, chord[0] / len];
    // The sagitta is bulge × half the chord, on the side the arc bows to:
    // right of a→b for a counter-clockwise arc.
    let s = bulge * len / 2.0;
    let arc_mid = [mid[0] - left[0] * s, mid[1] - left[1] * s];
    let theta = 4.0 * bulge.atan();
    let r = len / (2.0 * (theta / 2.0).sin().abs());
    let d = r * (theta / 2.0).cos() * bulge.signum();
    let centre = [mid[0] + left[0] * d, mid[1] + left[1] * d];
    Some((centre, arc_mid))
}

/// The snap points an entity gives by its own data, in WCS.
fn entity_features(data: &ObjectData, out: &mut Vec<(SnapKind, [f64; 3])>) {
    match data {
        ObjectData::Line(l) => {
            let (a, b) = (
                [l.start.x, l.start.y, l.start.z],
                [l.end.x, l.end.y, l.end.z],
            );
            out.push((SnapKind::End, a));
            out.push((SnapKind::End, b));
            out.push((
                SnapKind::Mid,
                [
                    (a[0] + b[0]) / 2.0,
                    (a[1] + b[1]) / 2.0,
                    (a[2] + b[2]) / 2.0,
                ],
            ));
        }
        ObjectData::Circle(c) => {
            out.push((
                SnapKind::Center,
                ocs_to_wcs(c.center.x, c.center.y, c.center.z, c.extrusion),
            ));
        }
        ObjectData::Arc(a) => {
            let at = |t: f64| {
                ocs_to_wcs(
                    a.center.x + a.radius * t.cos(),
                    a.center.y + a.radius * t.sin(),
                    a.center.z,
                    a.extrusion,
                )
            };
            let mut end = a.end_angle;
            if end <= a.start_angle {
                end += std::f64::consts::TAU;
            }
            out.push((SnapKind::End, at(a.start_angle)));
            out.push((SnapKind::End, at(end)));
            out.push((SnapKind::Mid, at((a.start_angle + end) / 2.0)));
            out.push((
                SnapKind::Center,
                ocs_to_wcs(a.center.x, a.center.y, a.center.z, a.extrusion),
            ));
        }
        ObjectData::Ellipse(e) => {
            out.push((SnapKind::Center, [e.center.x, e.center.y, e.center.z]));
        }
        ObjectData::Point(p) => {
            out.push((SnapKind::Node, [p.position.x, p.position.y, p.position.z]));
        }
        ObjectData::LwPolyline(p) => {
            let n = p.points.len();
            let closed = p.flags & 512 != 0;
            let z = p.elevation;
            let w = |q: P| ocs_to_wcs(q[0], q[1], z, p.extrusion);
            let pts: Vec<P> = p.points.iter().map(|q| [q.x, q.y]).collect();
            for &q in &pts {
                out.push((SnapKind::End, w(q)));
            }
            let segs = if closed { n } else { n.saturating_sub(1) };
            for i in 0..segs {
                let (a, b) = (pts[i], pts[(i + 1) % n]);
                let bulge = p.bulges.get(i).copied().unwrap_or(0.0);
                match bulge_arc(a, b, bulge) {
                    Some((centre, arc_mid)) => {
                        out.push((SnapKind::Mid, w(arc_mid)));
                        out.push((SnapKind::Center, w(centre)));
                    }
                    None => {
                        out.push((SnapKind::Mid, w([(a[0] + b[0]) / 2.0, (a[1] + b[1]) / 2.0])))
                    }
                }
            }
        }
        _ => {}
    }
}

/// Whether the entity's own data gives its ends and midpoints (else the
/// drawn shape's corners stand in).
fn has_features(data: &ObjectData) -> bool {
    matches!(
        data,
        ObjectData::Line(_)
            | ObjectData::Circle(_)
            | ObjectData::Arc(_)
            | ObjectData::Ellipse(_)
            | ObjectData::Point(_)
            | ObjectData::LwPolyline(_)
    )
}

/// The drawn shape's ends, sharp corners and the midpoints of the straight
/// runs between them: snaps for what has no data of its own here.
fn shape_features(pts: &[P], closed: bool, out: &mut Vec<(SnapKind, P)>) {
    let n = pts.len();
    if n == 0 {
        return;
    }
    let corner = |i: usize| -> bool {
        let (prev, next) = match (i, closed) {
            (0, false) => return true,
            (i, false) if i + 1 == n => return true,
            (i, _) => (pts[(i + n - 1) % n], pts[(i + 1) % n]),
        };
        let a = [pts[i][0] - prev[0], pts[i][1] - prev[1]];
        let b = [next[0] - pts[i][0], next[1] - pts[i][1]];
        let turn = (a[0] * b[1] - a[1] * b[0])
            .atan2(a[0] * b[0] + a[1] * b[1])
            .abs();
        turn > CORNER_TURN
    };
    let corners: Vec<bool> = (0..n).map(corner).collect();
    for i in 0..n {
        if corners[i] {
            out.push((SnapKind::End, pts[i]));
        }
    }
    let segs = if closed { n } else { n - 1 };
    for i in 0..segs {
        let j = (i + 1) % n;
        if corners[i] && corners[j] {
            out.push((
                SnapKind::Mid,
                [(pts[i][0] + pts[j][0]) / 2.0, (pts[i][1] + pts[j][1]) / 2.0],
            ));
        }
    }
}

/// What is drawn of an entity, as the snaps see it.
pub enum PieceShape<'a> {
    /// A drawn line (closed: a ring).
    Poly(&'a [P], bool),
    /// One segment of a 3D line, projected.
    Segment([P; 2]),
    /// A point.
    Point(P),
}

/// A drawn piece of an entity, in the tap's space.
pub struct Piece<'a> {
    /// Layer index, as `Prim::layer`.
    pub layer: u32,
    /// The top-level entity (an INSERT for what its block draws).
    pub entity: u64,
    /// The object it is drawn from.
    pub source: u64,
    /// The drawn shape.
    pub shape: PieceShape<'a>,
}

/// The best snap near the tap among a built view's shapes, or `None`.
pub fn snap(doc: &Document, g: &Geometry, q: &SnapQuery) -> Option<SnapHit> {
    let project = q.model.map(|xf| {
        move |w: [f64; 3]| {
            let v = xf.apply3(w);
            [v[0], v[1]]
        }
    });
    snap_pieces(
        doc,
        geometry_pieces(g, q),
        project.as_ref().map(|f| f as &dyn Fn([f64; 3]) -> P),
        q,
    )
}

/// The shapes of `g` whose box is within the query's reach of the tap.
pub fn geometry_pieces<'a>(
    g: &'a Geometry,
    q: &'a SnapQuery,
) -> impl Iterator<Item = Piece<'a>> + 'a {
    let (p, reach) = (q.p, q.reach);
    let end = g.tri_start.min(g.prims.len());
    g.prims[..end].iter().filter_map(move |pr| {
        let b = pr.bbox;
        let near = p[0] >= b[0] - reach
            && p[0] <= b[2] + reach
            && p[1] >= b[1] - reach
            && p[1] <= b[3] + reach;
        if !near {
            return None;
        }
        let shape = match &pr.shape {
            Shape::Poly { pts, closed } => PieceShape::Poly(pts, *closed),
            Shape::Point(at) => PieceShape::Point(*at),
            _ => return None,
        };
        Some(Piece {
            layer: pr.layer,
            entity: pr.entity,
            source: pr.source,
            shape,
        })
    })
}

/// The best snap near the tap among `pieces`. `project` takes a model-space
/// drawing point into the tap's space; with it, entities give their own
/// snap points (`None`: a paper layout, only the drawn shapes count).
pub fn snap_pieces<'a>(
    doc: &Document,
    pieces: impl Iterator<Item = Piece<'a>>,
    project: Option<&dyn Fn([f64; 3]) -> P>,
    q: &SnapQuery,
) -> Option<SnapHit> {
    let (p, reach) = (q.p, q.reach);
    if reach.is_nan() || reach <= 0.0 || q.modes == 0 {
        return None;
    }
    let on = |k: SnapKind| q.modes & k.bit() != 0;
    let near_box = |b: [f64; 4]| {
        p[0] >= b[0] - reach && p[0] <= b[2] + reach && p[1] >= b[1] - reach && p[1] <= b[3] + reach
    };
    let mut best = Best { hit: None };
    let mut offer = |kind: SnapKind, at: P, world: Option<[f64; 3]>, d: f64| {
        if on(kind) && d <= reach {
            best.offer(SnapHit { kind, p: at, world }, d);
        }
    };
    // The drawn segments near the tap.
    let mut segs: Vec<(P, P)> = Vec::new();
    // Entities whose own snap points were offered, and block references
    // whose insertion point was.
    let mut done: HashSet<u64> = HashSet::new();
    let mut features: Vec<(SnapKind, [f64; 3])> = Vec::new();
    let mut flat: Vec<(SnapKind, P)> = Vec::new();
    // Centres away from the tap, offered once the tap is known to be on
    // their curve (an entity is drawn in pieces; any may be under it).
    let mut centres: Vec<(u64, P, [f64; 3])> = Vec::new();
    let mut on_curve: HashSet<u64> = HashSet::new();
    for pc in pieces {
        if !(q.visible)(pc.layer) {
            continue;
        }
        // The entity's own snap points apply (its transform is known).
        let own = project.and_then(|f| {
            let o = doc.object(pc.source)?;
            (pc.source == pc.entity && has_features(&o.data)).then_some((f, o))
        });
        let seg;
        let (pts, closed): (&[P], bool) = match &pc.shape {
            PieceShape::Poly(pts, closed) => (pts, *closed),
            PieceShape::Segment(s) => {
                seg = *s;
                (&seg[..], false)
            }
            PieceShape::Point(at) => {
                if own.is_none() {
                    offer(SnapKind::Node, *at, None, dist(*at, p));
                }
                (std::slice::from_ref(at), false)
            }
        };
        let n = pts.len();
        let count = if closed && n > 2 {
            n
        } else {
            n.saturating_sub(1)
        };
        for k in 0..count {
            let (a, b) = (pts[k], pts[(k + 1) % n]);
            if near_box([
                a[0].min(b[0]),
                a[1].min(b[1]),
                a[0].max(b[0]),
                a[1].max(b[1]),
            ]) {
                segs.push((a, b));
                if dist(closest_on_segment(p, a, b).0, p) <= reach {
                    on_curve.insert(pc.source);
                }
            }
        }
        match own {
            Some((f, o)) => {
                if done.insert(pc.source) {
                    features.clear();
                    entity_features(&o.data, &mut features);
                    for &(kind, w) in &features {
                        let at = f(w);
                        let d = dist(at, p);
                        if kind == SnapKind::Center && d > reach {
                            centres.push((pc.source, at, w));
                        } else {
                            offer(kind, at, Some(w), d);
                        }
                    }
                }
            }
            None => match &pc.shape {
                PieceShape::Point(_) => {}
                // A lone segment's ends (the drawn line is in pieces: its
                // corners cannot be told from here).
                PieceShape::Segment([a, b]) => {
                    offer(SnapKind::End, *a, None, dist(*a, p));
                    offer(SnapKind::End, *b, None, dist(*b, p));
                }
                PieceShape::Poly(..) => {
                    flat.clear();
                    shape_features(pts, closed, &mut flat);
                    for &(kind, at) in &flat {
                        offer(kind, at, None, dist(at, p));
                    }
                }
            },
        }
        // A block reference's insertion point.
        if on(SnapKind::Insert)
            && pc.entity != pc.source
            && let Some(f) = project
            && done.insert(pc.entity)
            && let Some(o) = doc.object(pc.entity)
            && let ObjectData::Insert(ins) | ObjectData::Minsert(ins) = &o.data
        {
            let w = ocs_to_wcs(
                ins.insertion.x,
                ins.insertion.y,
                ins.insertion.z,
                ins.extrusion,
            );
            let at = f(w);
            offer(SnapKind::Insert, at, Some(w), dist(at, p));
        }
    }
    // A tap on the curve snaps to its centre too (as AutoCAD's), ranked
    // after the snaps closer to it.
    for &(source, at, w) in &centres {
        if on_curve.contains(&source) {
            offer(SnapKind::Center, at, Some(w), reach);
        }
    }
    if on(SnapKind::Intersection) && segs.len() <= MAX_INTERSECTION_SEGMENTS {
        for (x, s) in segs.iter().enumerate() {
            for t in &segs[x + 1..] {
                if let Some(at) = segment_intersection(s.0, s.1, t.0, t.1) {
                    offer(SnapKind::Intersection, at, None, dist(at, p));
                }
            }
        }
    }
    for &(a, b) in &segs {
        if let Some(from) = q.from
            && let Some(f) = foot_on_segment(from, a, b)
        {
            offer(SnapKind::Perpendicular, f, None, dist(f, p));
        }
        let (c, _) = closest_on_segment(p, a, b);
        offer(SnapKind::Nearest, c, None, dist(c, p));
    }
    best.hit.map(|(h, _, _)| h)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn doc(entities: &str) -> Document {
        let text = format!(
            "0\nSECTION\n2\nHEADER\n9\n$ACADVER\n1\nAC1015\n0\nENDSEC\n\
             0\nSECTION\n2\nENTITIES\n{entities}0\nENDSEC\n0\nEOF\n"
        );
        let path = std::env::temp_dir().join(format!(
            "behin-dwg-render-snap-{}-{:x}.dxf",
            std::process::id(),
            text.len() ^ (entities.as_ptr() as usize)
        ));
        std::fs::write(&path, text).unwrap();
        let d = Document::open(&path, &[], None).unwrap();
        let _ = std::fs::remove_file(&path);
        d
    }

    fn line(h: u32, a: (f64, f64, f64), b: (f64, f64, f64)) -> String {
        format!(
            "0\nLINE\n5\n{h:X}\n8\n0\n10\n{}\n20\n{}\n30\n{}\n11\n{}\n21\n{}\n31\n{}\n",
            a.0, a.1, a.2, b.0, b.1, b.2
        )
    }

    fn query(doc: &Document, at: P, modes: u32, from: Option<P>) -> Option<SnapHit> {
        let plan = Affine::view(0.0, 90.0);
        let g = doc.build_view(0, &plan, true, false, false);
        snap(
            doc,
            &g,
            &SnapQuery {
                p: at,
                reach: 2.0,
                modes,
                from,
                visible: &|_| true,
                model: Some(&plan),
            },
        )
    }

    #[test]
    fn ends_and_midpoints_of_a_line_with_its_height() {
        let d = doc(&line(0x100, (0.0, 0.0, 5.0), (100.0, 0.0, 7.0)));
        let h = query(&d, [99.0, 1.0], modes::DEFAULT, None).unwrap();
        assert_eq!(h.kind, SnapKind::End);
        assert!(dist(h.p, [100.0, 0.0]) < 1e-9);
        assert_eq!(h.world, Some([100.0, 0.0, 7.0]));
        let m = query(&d, [50.5, -1.0], modes::DEFAULT, None).unwrap();
        assert_eq!(m.kind, SnapKind::Mid);
        assert!(dist(m.p, [50.0, 0.0]) < 1e-9);
        assert_eq!(m.world, Some([50.0, 0.0, 6.0]));
        // Off: no midpoint snap.
        assert_eq!(query(&d, [50.5, -1.0], modes::END, None), None);
    }

    #[test]
    fn crossing_lines_intersect() {
        // Their midpoints, (10, 10) and (6, 4), are not where they cross.
        let d = doc(&(line(0x100, (0.0, 0.0, 0.0), (20.0, 20.0, 0.0))
            + &line(0x101, (0.0, 10.0, 0.0), (12.0, -2.0, 0.0))));
        let h = query(&d, [5.5, 4.8], modes::DEFAULT, None).unwrap();
        assert_eq!(h.kind, SnapKind::Intersection);
        assert!(dist(h.p, [5.0, 5.0]) < 1e-9);
    }

    #[test]
    fn the_centre_of_an_arc_from_its_curve_and_an_arcs_ends() {
        let arc = "0\nARC\n5\n200\n8\n0\n10\n50\n20\n50\n30\n0\n40\n20\n50\n0\n51\n90\n";
        let d = doc(arc);
        // Tapped on the curve, away from its ends and middle: its centre.
        let h = query(
            &d,
            [50.0 + 20.0 * 0.3f64.cos(), 50.0 + 20.0 * 0.3f64.sin()],
            modes::CENTER,
            None,
        )
        .unwrap();
        assert_eq!(h.kind, SnapKind::Center);
        assert_eq!(h.p, [50.0, 50.0]);
        let e = query(&d, [70.5, 50.5], modes::DEFAULT, None).unwrap();
        assert_eq!(e.kind, SnapKind::End);
        assert!(dist(e.p, [70.0, 50.0]) < 1e-9);
        // The arc's middle (45°), not a tessellation step.
        let m = query(&d, [64.0, 64.5], modes::MID, None).unwrap();
        assert!(
            dist(
                m.p,
                [50.0 + 20.0 * 0.5f64.sqrt(), 50.0 + 20.0 * 0.5f64.sqrt()]
            ) < 1e-9
        );
    }

    #[test]
    fn a_polylines_vertices_bulge_centres_and_mids() {
        // (0,0) → (10,0) bulging by a half circle (bulge 1) → (10,10)…
        let pl = "0\nLWPOLYLINE\n5\n300\n8\n0\n90\n3\n70\n0\n38\n4\n\
                  10\n0\n20\n0\n42\n0\n10\n10\n20\n0\n42\n1\n10\n10\n20\n10\n";
        let d = doc(pl);
        let v = query(&d, [9.0, 0.5], modes::END, None).unwrap();
        assert!(dist(v.p, [10.0, 0.0]) < 1e-9);
        assert_eq!(v.world, Some([10.0, 0.0, 4.0]));
        // Tapped on the arc: its centre.
        let on_arc = [10.0 + 5.0 * (-0.5f64).cos(), 5.0 + 5.0 * (-0.5f64).sin()];
        let c = query(&d, on_arc, modes::CENTER, None).unwrap();
        assert!(dist(c.p, [10.0, 5.0]) < 1e-9, "{c:?}");
        // A counter-clockwise half circle from (10,0) to (10,10) bows to +X.
        let m = query(&d, [14.0, 5.0], modes::MID, None).unwrap();
        assert!(dist(m.p, [15.0, 5.0]) < 1e-9, "{m:?}");
    }

    #[test]
    fn points_are_nodes() {
        let d = doc("0\nPOINT\n5\n400\n8\n0\n10\n3\n20\n4\n30\n120.5\n");
        let h = query(&d, [3.5, 4.5], modes::NODE, None).unwrap();
        assert_eq!((h.kind, h.world), (SnapKind::Node, Some([3.0, 4.0, 120.5])));
    }

    #[test]
    fn perpendicular_and_nearest_rank_after_points() {
        let d = doc(&line(0x100, (0.0, 0.0, 0.0), (100.0, 0.0, 0.0)));
        let f = query(
            &d,
            [30.5, 1.0],
            modes::PERPENDICULAR | modes::NEAREST,
            Some([30.0, 40.0]),
        )
        .unwrap();
        assert_eq!((f.kind, f.p), (SnapKind::Perpendicular, [30.0, 0.0]));
        let n = query(&d, [30.5, 1.0], modes::NEAREST, None).unwrap();
        assert_eq!((n.kind, n.p), (SnapKind::Nearest, [30.5, 0.0]));
        // Near an end, the end wins over the nearest point.
        let e = query(&d, [1.0, 1.0], modes::ALL, None).unwrap();
        assert_eq!(e.kind, SnapKind::End);
    }

    #[test]
    fn nothing_in_reach() {
        let d = doc(&line(0x100, (0.0, 0.0, 0.0), (100.0, 0.0, 0.0)));
        assert_eq!(query(&d, [50.0, 30.0], modes::ALL, None), None);
        assert_eq!(query(&d, [0.0, 0.0], 0, None), None);
    }

    #[test]
    fn without_the_model_transform_the_drawn_corners_stand_in() {
        let pl = "0\nLWPOLYLINE\n5\n300\n8\n0\n90\n3\n70\n0\n10\n0\n20\n0\n10\n10\n20\n0\n10\n10\n20\n10\n";
        let d = doc(pl);
        let g = d.build_view(0, &Affine::view(0.0, 90.0), true, false, false);
        let q = |at: P, m: u32| {
            snap(
                &d,
                &g,
                &SnapQuery {
                    p: at,
                    reach: 2.0,
                    modes: m,
                    from: None,
                    visible: &|_| true,
                    model: None,
                },
            )
        };
        let v = q([9.5, 0.5], modes::END).unwrap();
        assert_eq!((v.p, v.world), ([10.0, 0.0], None));
        let m = q([5.0, 0.5], modes::MID).unwrap();
        assert_eq!(m.p, [5.0, 0.0]);
    }

    #[test]
    fn tessellated_steps_are_not_corners() {
        let mut out = Vec::new();
        let arc: Vec<P> = (0..=25)
            .map(|i| {
                let t = i as f64 * std::f64::consts::TAU / 100.0;
                [t.cos(), t.sin()]
            })
            .collect();
        shape_features(&arc, false, &mut out);
        assert_eq!(out.iter().filter(|(k, _)| *k == SnapKind::End).count(), 2);
        assert!(out.iter().all(|(k, _)| *k != SnapKind::Mid));
    }

    #[test]
    fn joints_are_not_intersections_but_a_t_is() {
        assert_eq!(
            segment_intersection([0.0, 0.0], [1.0, 0.0], [1.0, 0.0], [2.0, 1.0]),
            None
        );
        let t = segment_intersection([0.0, 0.0], [2.0, 0.0], [1.0, 0.0], [1.0, 1.0]).unwrap();
        assert!(dist(t, [1.0, 0.0]) < 1e-12);
        assert_eq!(
            segment_intersection([0.0, 0.0], [1.0, 0.0], [0.0, 1.0], [1.0, 1.0]),
            None
        );
    }

    #[test]
    fn bulge_geometry() {
        let (c, m) = bulge_arc([0.0, 0.0], [2.0, 0.0], 1.0).unwrap();
        assert!(dist(c, [1.0, 0.0]) < 1e-12);
        assert!(dist(m, [1.0, -1.0]) < 1e-12);
        let (c, m) = bulge_arc([0.0, 0.0], [2.0, 0.0], -1.0).unwrap();
        assert!(dist(c, [1.0, 0.0]) < 1e-12);
        assert!(dist(m, [1.0, 1.0]) < 1e-12);
        assert_eq!(bulge_arc([0.0, 0.0], [2.0, 0.0], 0.0), None);
    }
}
