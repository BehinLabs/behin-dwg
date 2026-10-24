//! A view's primitives as shapes a retained GPU drawing holds (continuous
//! polylines and solid fills), for a viewer that has no other way to draw
//! the rest (the Android app). Dashed lines become their dashes, text its
//! glyph outlines, pattern hatches their lines, points small crosses and
//! rays long lines, all in drawing units, so nothing is rebuilt as the view
//! zooms. The desktop viewer draws those each frame instead, sized to the
//! screen.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use rayon::prelude::*;

use crate::pdf::{Fonts, Glyph, text_glyphs};
use crate::scene::{FontSpec, HatchData, P, Prim, Shape, pattern_segments};
use crate::svg::dash_lengths;

/// Past this many repeats of its pattern a dashed line is drawn continuous:
/// that dense, it reads as one wherever it fits on the screen.
const MAX_REPEATS: f64 = 4000.0;
/// Pattern lines of a hatch, at most (more: a tint, as the raster does).
const MAX_HATCH_LINES: usize = 3000;

/// A glyph's area as triangles, in em units.
type GlyphTris = Arc<Vec<[[f32; 2]; 3]>>;

/// `prims` with the ones a GPU drawing cannot hold replaced by ones it can,
/// in the same order; the second value is where the surfaces (from
/// `tri_start` on) now begin. The colours come out as screen colours,
/// mapped by `color(rgb, fill)` (lines and text as lines, areas as fills),
/// so build the GPU buffers with an identity colour map. `background` is the
/// screen's colour, for the tint of a hatch too dense to draw.
pub fn lower(
    prims: &[Prim],
    tri_start: usize,
    fonts: &[FontSpec],
    color: &(dyn Fn(u32, bool) -> u32 + Sync),
    background: u32,
) -> (Vec<Prim>, usize) {
    let n = tri_start.min(prims.len());
    let mut b = [f64::MAX, f64::MAX, f64::MIN, f64::MIN];
    for p in prims {
        if !matches!(p.shape, Shape::Ray { .. }) && p.bbox.iter().all(|v| v.is_finite()) {
            b = [
                b[0].min(p.bbox[0]),
                b[1].min(p.bbox[1]),
                b[2].max(p.bbox[2]),
                b[3].max(p.bbox[3]),
            ];
        }
    }
    let extent = if b[0] <= b[2] {
        (b[2] - b[0]).hypot(b[3] - b[1]).max(1e-9)
    } else {
        1.0
    };
    let cx = Cx {
        extent,
        specs: fonts,
        color,
        background,
        fonts: Mutex::new(Fonts::new()),
        glyphs: Mutex::new(HashMap::new()),
    };
    let parts: Vec<Vec<Prim>> = prims[..n].par_iter().map(|p| cx.lower_one(p)).collect();
    let mut out: Vec<Prim> = parts.into_iter().flatten().collect();
    let start = out.len();
    out.extend(prims[n..].iter().map(|p| cx.recolor(p, true)));
    (out, start)
}

struct Cx<'a> {
    extent: f64,
    specs: &'a [FontSpec],
    color: &'a (dyn Fn(u32, bool) -> u32 + Sync),
    background: u32,
    /// One for all the threads, so each glyph is looked up once...
    fonts: Mutex<Fonts>,
    /// ... and cut into triangles once (by the address of its outlines,
    /// which `fonts` keeps).
    glyphs: Mutex<HashMap<usize, GlyphTris>>,
}

impl Cx<'_> {
    /// A primitive like `p` with another shape, in screen colour.
    fn with(&self, p: &Prim, shape: Shape, fill: bool) -> Prim {
        Prim {
            shape,
            layer: p.layer,
            color: (self.color)(p.color, fill),
            entity: p.entity,
            source: p.source,
            bbox: p.bbox,
            dashing: None,
            alpha: p.alpha,
        }
    }

    /// A line from `pts`, with its own box.
    fn line(&self, p: &Prim, pts: Vec<P>) -> Prim {
        let mut q = self.with(p, Shape::Poly { pts, closed: false }, false);
        if let Shape::Poly { pts, .. } = &q.shape {
            q.bbox = bbox(pts);
        }
        q
    }

    fn recolor(&self, p: &Prim, fill: bool) -> Prim {
        let mut q = p.clone();
        q.color = (self.color)(p.color, fill);
        if let Shape::Hatch(h) = &p.shape
            && let Some((c1, c2, a)) = h.gradient
        {
            let mut h = (**h).clone();
            h.gradient = Some(((self.color)(c1, true), (self.color)(c2, true), a));
            q.shape = Shape::Hatch(Arc::new(h));
        }
        q
    }

    fn lower_one(&self, p: &Prim) -> Vec<Prim> {
        match &p.shape {
            Shape::Poly { pts, closed } => {
                let mut path = pts.clone();
                if *closed && pts.len() > 2 {
                    path.push(pts[0]);
                }
                let dashes = p
                    .dashing
                    .as_ref()
                    .and_then(|(pat, k)| dash_lengths(&pat.dashes, *k))
                    .filter(|d| length(&path) / d.iter().sum::<f64>() <= MAX_REPEATS);
                match dashes {
                    Some(d) => dash(&path, &d, 0.0)
                        .into_iter()
                        .map(|piece| self.line(p, piece))
                        .collect(),
                    None => {
                        let mut q = self.recolor(p, false);
                        q.dashing = None;
                        vec![q]
                    }
                }
            }
            Shape::Point(c) => {
                let r = self.extent * 1e-3;
                vec![
                    self.line(p, vec![[c[0] - r, c[1]], [c[0] + r, c[1]]]),
                    self.line(p, vec![[c[0], c[1] - r], [c[0], c[1] + r]]),
                ]
            }
            Shape::Ray { origin, dir, both } => {
                let reach = self.extent * 2.0;
                let a = if *both {
                    [origin[0] - dir[0] * reach, origin[1] - dir[1] * reach]
                } else {
                    *origin
                };
                let b = [origin[0] + dir[0] * reach, origin[1] + dir[1] * reach];
                vec![self.line(p, vec![a, b])]
            }
            Shape::Text(t) => {
                let placed = {
                    let mut f = self.fonts.lock().unwrap_or_else(|e| e.into_inner());
                    text_glyphs(t, self.specs, &mut f)
                };
                let mut tris = Vec::new();
                for (g, m) in placed {
                    let at = |[u, v]: [f32; 2]| {
                        let (u, v) = (u as f64, v as f64);
                        [m[0] * u + m[1] * v + m[2], m[3] * u + m[4] * v + m[5]]
                    };
                    tris.extend(self.glyph_tris(&g).iter().map(|t| t.map(at)));
                }
                if tris.is_empty() {
                    return Vec::new();
                }
                // The text's box is a guess around its position; the glyphs'
                // is exact.
                let corners: Vec<P> = tris.iter().flatten().copied().collect();
                let b = bbox(&corners);
                let h = HatchData {
                    polys: Vec::new(),
                    tris,
                    solid: true,
                    lines: Vec::new(),
                    gradient: None,
                    source: 0,
                    clip: None,
                };
                let mut q = self.with(p, Shape::Hatch(Arc::new(h)), false);
                q.bbox = b;
                vec![q]
            }
            Shape::Hatch(h) if !h.solid && h.gradient.is_none() => self.pattern(p, h),
            Shape::Fill(_) | Shape::Hatch(_) => vec![self.recolor(p, true)],
        }
    }

    fn glyph_tris(&self, g: &Glyph) -> GlyphTris {
        let key = Arc::as_ptr(g) as usize;
        if let Some(t) = self.glyphs.lock().unwrap_or_else(|e| e.into_inner()).get(&key) {
            return t.clone();
        }
        let t = Arc::new(glyph_triangles(g));
        self.glyphs
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(key, t.clone());
        t
    }

    /// A pattern hatch as its lines, or a light tint where there are too
    /// many of them (as the raster draws it).
    fn pattern(&self, p: &Prim, h: &HatchData) -> Vec<Prim> {
        let win = h.bounds().unwrap_or(p.bbox);
        let mut out = Vec::new();
        let mut dense = h.lines.is_empty();
        for fam in &h.lines {
            let Some(segs) = pattern_segments(h, fam, win, MAX_HATCH_LINES) else {
                dense = true;
                continue;
            };
            let dashes = dash_lengths(&fam.dashes, 1.0);
            for (seg, phase) in segs {
                match &dashes {
                    Some(d) => {
                        for piece in dash(&seg, d, phase) {
                            out.push(self.line(p, piece));
                        }
                    }
                    None => out.push(self.line(p, seg.to_vec())),
                }
            }
        }
        if dense {
            let mut solid = (*h).clone();
            solid.solid = true;
            solid.lines.clear();
            let mut q = self.with(p, Shape::Hatch(Arc::new(solid)), true);
            let (c, bg) = (q.color, self.background);
            let mix = |k: u32| ((c >> k & 0xFF) * 4 + (bg >> k & 0xFF) * 6) / 10;
            q.color = mix(16) << 16 | mix(8) << 8 | mix(0);
            out.push(q);
        }
        out
    }
}

/// A glyph's contours filled by the nonzero winding rule (TrueType's: a
/// variable font's letters are often contours that overlap), as triangles.
/// Earcut makes the fewest, but only sees outlines and holes; where its area
/// is not that of the winding fill (overlapping contours), the slab fill
/// below is used.
fn glyph_triangles(contours: &[Vec<[f32; 2]>]) -> Vec<[[f32; 2]; 3]> {
    let rings: Vec<Vec<P>> = contours
        .iter()
        .filter(|c| c.len() >= 3)
        .map(|c| c.iter().map(|&[u, v]| [u as f64, v as f64]).collect())
        .collect();
    let filled = nonzero_fill(&rings);
    let want = tris_area(&filled);
    let tris = match earcut_glyph(&rings) {
        Some(t) if (tris_area(&t) - want).abs() <= want * 1e-4 => t,
        _ => filled,
    };
    tris.iter()
        .map(|t| t.map(|q| [q[0] as f32, q[1] as f32]))
        .collect()
}

fn tris_area(tris: &[[P; 3]]) -> f64 {
    tris.iter()
        .map(|[a, b, c]| ((b[0] - a[0]) * (c[1] - a[1]) - (c[0] - a[0]) * (b[1] - a[1])).abs() / 2.0)
        .sum()
}

/// Earcut of each outline with its holes: a contour inside an odd number of
/// others is a hole of the smallest outline around it. `None` if a cut fails.
fn earcut_glyph(rings: &[Vec<P>]) -> Option<Vec<[P; 3]>> {
    let inside = |q: P, r: &[P]| {
        let mut odd = false;
        for i in 0..r.len() {
            let (a, b) = (r[i], r[(i + 1) % r.len()]);
            if (a[1] > q[1]) != (b[1] > q[1])
                && q[0] < a[0] + (q[1] - a[1]) / (b[1] - a[1]) * (b[0] - a[0])
            {
                odd = !odd;
            }
        }
        odd
    };
    let area = |r: &[P]| {
        (0..r.len())
            .map(|i| {
                let (a, b) = (r[i], r[(i + 1) % r.len()]);
                a[0] * b[1] - b[0] * a[1]
            })
            .sum::<f64>()
            .abs()
    };
    let around: Vec<Vec<usize>> = (0..rings.len())
        .map(|i| {
            (0..rings.len())
                .filter(|&j| j != i && inside(rings[i][0], &rings[j]))
                .collect()
        })
        .collect();
    let mut holes: Vec<Vec<usize>> = vec![Vec::new(); rings.len()];
    for (i, a) in around.iter().enumerate() {
        if a.len() % 2 == 1 {
            let parent = a
                .iter()
                .filter(|&&j| around[j].len() == a.len() - 1)
                .min_by(|&&x, &&y| area(&rings[x]).total_cmp(&area(&rings[y])))?;
            holes[*parent].push(i);
        }
    }
    let mut out = Vec::new();
    for (i, a) in around.iter().enumerate() {
        if a.len() % 2 == 1 {
            continue;
        }
        let mut verts: Vec<P> = rings[i].clone();
        let mut starts = Vec::new();
        for &h in &holes[i] {
            starts.push(verts.len());
            verts.extend(rings[h].iter().copied());
        }
        let data: Vec<f64> = verts.iter().flat_map(|v| [v[0], v[1]]).collect();
        let idx = earcutr::earcut(&data, &starts, 2).ok()?;
        for t in idx.as_chunks::<3>().0 {
            out.push(t.map(|k| verts[k]));
        }
    }
    Some(out)
}

/// The rings filled by the nonzero winding rule, as a trapezoid (two
/// triangles) per filled span of each slab between vertex heights.
fn nonzero_fill(rings: &[Vec<P>]) -> Vec<[P; 3]> {
    // (x low, y low, x high, y high, +1 going up / -1 going down)
    let mut edges: Vec<[f64; 5]> = Vec::new();
    for r in rings {
        for i in 0..r.len() {
            let (a, b) = (r[i], r[(i + 1) % r.len()]);
            if a[1] < b[1] {
                edges.push([a[0], a[1], b[0], b[1], 1.0]);
            } else if a[1] > b[1] {
                edges.push([b[0], b[1], a[0], a[1], -1.0]);
            }
        }
    }
    let mut ys: Vec<f64> = edges.iter().flat_map(|e| [e[1], e[3]]).collect();
    let at = |e: &[f64; 5], y: f64| e[0] + (e[2] - e[0]) * (y - e[1]) / (e[3] - e[1]);
    // Overlapping contours cross between vertex heights (the strokes of a
    // "W"): a slab is cut there too, so its spans keep their edges.
    for (i, e) in edges.iter().enumerate() {
        for f in &edges[i + 1..] {
            let (lo, hi) = (e[1].max(f[1]), e[3].min(f[3]));
            if lo >= hi {
                continue;
            }
            let (d0, d1) = (at(e, lo) - at(f, lo), at(e, hi) - at(f, hi));
            if d0 * d1 < 0.0 {
                ys.push(lo + (hi - lo) * d0 / (d0 - d1));
            }
        }
    }
    ys.sort_by(f64::total_cmp);
    ys.dedup();
    let mut out = Vec::new();
    let mut cross: Vec<(f64, f64, usize)> = Vec::new();
    for w in ys.windows(2) {
        let (ya, yb) = (w[0], w[1]);
        let ym = (ya + yb) / 2.0;
        cross.clear();
        for (i, e) in edges.iter().enumerate() {
            if e[1] <= ym && ym < e[3] {
                cross.push((at(e, ym), e[4], i));
            }
        }
        cross.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut wind = 0.0;
        let mut start = None;
        for &(_, d, i) in &cross {
            let was = wind;
            wind += d;
            if was == 0.0 && wind != 0.0 {
                start = Some(i);
            } else if was != 0.0 && wind == 0.0
                && let Some(s) = start.take()
            {
                let (e1, e2) = (&edges[s], &edges[i]);
                let (a0, b0) = ([at(e1, ya), ya], [at(e2, ya), ya]);
                let (a1, b1) = ([at(e1, yb), yb], [at(e2, yb), yb]);
                out.push([a0, b0, b1]);
                out.push([a0, b1, a1]);
            }
        }
    }
    out
}

fn bbox(pts: &[P]) -> [f64; 4] {
    let mut b = [f64::MAX, f64::MAX, f64::MIN, f64::MIN];
    for q in pts.iter().filter(|q| q[0].is_finite() && q[1].is_finite()) {
        b = [b[0].min(q[0]), b[1].min(q[1]), b[2].max(q[0]), b[3].max(q[1])];
    }
    b
}

fn length(path: &[P]) -> f64 {
    path.windows(2)
        .map(|w| (w[1][0] - w[0][0]).hypot(w[1][1] - w[0][1]))
        .filter(|l| l.is_finite())
        .sum()
}

/// The dashes of `path` under the pattern `d` (dash, gap, ... lengths, as
/// [`dash_lengths`] makes them), starting `phase` into it. A dash runs on
/// round the corners it meets.
fn dash(path: &[P], d: &[f64], phase: f64) -> Vec<Vec<P>> {
    let total: f64 = d.iter().sum();
    let mut out = Vec::new();
    let mut piece: Vec<P> = Vec::new();
    // Where in the pattern the path starts.
    let mut i = 0;
    let mut left = d[0];
    let mut skip = phase.rem_euclid(total);
    while skip > left {
        skip -= left;
        i = (i + 1) % d.len();
        left = d[i];
    }
    left -= skip;
    for w in path.windows(2) {
        let (a, b) = (w[0], w[1]);
        let l = (b[0] - a[0]).hypot(b[1] - a[1]);
        if !l.is_finite() {
            continue;
        }
        let at = |t: f64| [a[0] + (b[0] - a[0]) * t / l, a[1] + (b[1] - a[1]) * t / l];
        let mut t = 0.0;
        loop {
            let on = i % 2 == 0;
            if on && piece.is_empty() {
                piece.push(at(t));
            }
            if t + left > l {
                left -= l - t;
                if on {
                    piece.push(b);
                }
                break;
            }
            t += left;
            if on {
                piece.push(at(t));
                out.push(std::mem::take(&mut piece));
            }
            i = (i + 1) % d.len();
            left = d[i];
        }
    }
    if piece.len() > 1 {
        out.push(piece);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_is_cut_into_its_dashes() {
        let d = dash(&[[0.0, 0.0], [10.0, 0.0]], &[2.0, 1.0], 0.0);
        let starts: Vec<f64> = d.iter().map(|p| p[0][0]).collect();
        assert_eq!(starts, vec![0.0, 3.0, 6.0, 9.0]);
        assert_eq!(d[3], vec![[9.0, 0.0], [10.0, 0.0]]);
    }

    #[test]
    fn a_dash_runs_round_a_corner() {
        let d = dash(&[[0.0, 0.0], [1.0, 0.0], [1.0, 5.0]], &[2.0, 10.0], 0.0);
        assert_eq!(d, vec![vec![[0.0, 0.0], [1.0, 0.0], [1.0, 1.0]]]);
    }

    #[test]
    fn the_phase_shifts_the_dashes() {
        let d = dash(&[[0.0, 0.0], [10.0, 0.0]], &[2.0, 2.0], 1.0);
        assert_eq!(d[0], vec![[0.0, 0.0], [1.0, 0.0]]);
        assert_eq!(d[1][0], [3.0, 0.0]);
    }

    #[test]
    fn a_glyph_keeps_its_counter_open() {
        // An "o": a square with a square hole (wound the other way, as
        // TrueType's are), and a dot inside the hole.
        let sq = |x: f32, s: f32| vec![[x, x], [x + s, x], [x + s, x + s], [x, x + s]];
        let mut hole = sq(2.0, 6.0);
        hole.reverse();
        let tris = glyph_triangles(&[sq(0.0, 10.0), hole, sq(4.0, 2.0)]);
        let area: f32 = tris
            .iter()
            .map(|[a, b, c]| ((b[0] - a[0]) * (c[1] - a[1]) - (c[0] - a[0]) * (b[1] - a[1])).abs() / 2.0)
            .sum();
        assert!((area - (100.0 - 36.0 + 4.0)).abs() < 1e-3, "{area}");
    }

    #[test]
    fn overlapping_contours_fill_their_union() {
        // A stem and an arch that overlap (as in a variable font's "n").
        let stem = vec![[0.0, 0.0], [2.0, 0.0], [2.0, 10.0], [0.0, 10.0]];
        let arch = vec![[1.0, 6.0], [8.0, 6.0], [8.0, 0.0], [10.0, 0.0], [10.0, 8.0], [1.0, 8.0]];
        let tris = glyph_triangles(&[stem, arch]);
        let area: f32 = tris
            .iter()
            .map(|[a, b, c]| ((b[0] - a[0]) * (c[1] - a[1]) - (c[0] - a[0]) * (b[1] - a[1])).abs() / 2.0)
            .sum();
        assert!((area - (20.0 + 14.0 + 16.0 - 2.0)).abs() < 1e-3, "{area}");
    }
}


#[cfg(test)]
mod glyph_check {
    use super::*;

    fn wind(q: [f32; 2], cs: &[Vec<[f32; 2]>]) -> i32 {
        let mut w = 0;
        for c in cs {
            for i in 0..c.len() {
                let (a, b) = (c[i], c[(i + 1) % c.len()]);
                if (a[1] <= q[1]) != (b[1] <= q[1]) {
                    let x = a[0] + (q[1] - a[1]) / (b[1] - a[1]) * (b[0] - a[0]);
                    if q[0] < x {
                        w += if b[1] > a[1] { 1 } else { -1 };
                    }
                }
            }
        }
        w
    }

    fn in_tri(q: [f32; 2], t: &[[f32; 2]; 3]) -> bool {
        let s = |a: [f32; 2], b: [f32; 2]| (b[0] - a[0]) * (q[1] - a[1]) - (b[1] - a[1]) * (q[0] - a[0]);
        let (d1, d2, d3) = (s(t[0], t[1]), s(t[1], t[2]), s(t[2], t[0]));
        !((d1 < 0.0 || d2 < 0.0 || d3 < 0.0) && (d1 > 0.0 || d2 > 0.0 || d3 > 0.0))
    }

    #[test]
    #[ignore]
    fn fonts_in_env_fill_like_nonzero() {
        let dir = std::env::var("GLYPH_FONTS").unwrap();
        let mut bad = 0;
        for ent in std::fs::read_dir(dir).unwrap() {
            let path = ent.unwrap().path();
            let data = std::fs::read(&path).unwrap();
            let Ok(face) = ttf_parser::Face::parse(&data, 0) else { continue };
            for ch in (0x21u8..0x7F).map(char::from) {
                let Some((cs, _)) = crate::label::glyph_contours(&face, ch) else { continue };
                let tris = glyph_triangles(&cs);
                let n = 60;
                let mut miss = 0;
                let mut extra = 0;
                for i in 0..n {
                    for j in 0..n {
                        let q = [-0.1 + 1.2 * (i as f32 + 0.37) / n as f32, -0.3 + 1.4 * (j as f32 + 0.53) / n as f32];
                        let want = wind(q, &cs) != 0;
                        let got = tris.iter().any(|t| in_tri(q, t));
                        if want && !got { miss += 1 }
                        if got && !want { extra += 1 }
                    }
                }
                if miss + extra > 3 {
                    bad += 1;
                    println!("{} {ch:?}: {} contours, missing {miss}, extra {extra}", path.display(), cs.len());
                }
            }
        }
        assert_eq!(bad, 0);
    }
}
