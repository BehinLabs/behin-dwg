//! Text as triangles, so it can lie flat on a turned face: egui draws text only
//! upright and unskewed.

use ttf_parser::{Face, OutlineBuilder};

/// A string as triangles, in em units (the font's units per em is 1), with its
/// size: the width of its advances, and the capital height.
pub struct Label {
    /// Triangles of the glyph outlines, in em units.
    pub tris: Vec<[[f32; 2]; 3]>,
    /// Sum of the glyph advances, in em units.
    pub width: f32,
    /// Capital height, in em units (0.7 when the font does not give one).
    pub height: f32,
}

/// Lays out `text` in `face` and triangulates its glyph outlines.
pub fn label(face: &Face, text: &str) -> Label {
    let upem = face.units_per_em().max(1) as f32;
    let mut contours: Vec<Vec<[f32; 2]>> = Vec::new();
    let mut x_off = 0.0_f32;
    for ch in text.chars() {
        let Some(g) = face.glyph_index(ch) else {
            x_off += upem * 0.5;
            continue;
        };
        let mut o = Outline::default();
        face.outline_glyph(g, &mut o);
        o.finish();
        for c in o.contours {
            contours.push(
                c.iter()
                    .map(|p| [(p[0] + x_off) / upem, p[1] / upem])
                    .collect(),
            );
        }
        x_off += face.glyph_hor_advance(g).unwrap_or(0) as f32;
    }
    let height = face.capital_height().unwrap_or((upem * 0.7) as i16) as f32 / upem;
    Label {
        tris: even_odd(&contours),
        width: x_off / upem,
        height,
    }
}

/// The contours of one character in em units (the font's units per em is 1)
/// and its advance, or `None` if the face has no glyph for it.
pub fn glyph_contours(face: &Face, ch: char) -> Option<(Vec<Vec<[f32; 2]>>, f32)> {
    let upem = face.units_per_em().max(1) as f32;
    let g = face.glyph_index(ch)?;
    let mut o = Outline::default();
    face.outline_glyph(g, &mut o);
    o.finish();
    let adv = face.glyph_hor_advance(g).unwrap_or(0) as f32 / upem;
    let contours = o
        .contours
        .into_iter()
        .map(|c| c.iter().map(|p| [p[0] / upem, p[1] / upem]).collect())
        .collect();
    Some((contours, adv))
}

/// Collects a glyph's contours, flattening its curves.
#[derive(Default)]
struct Outline {
    contours: Vec<Vec<[f32; 2]>>,
    cur: Vec<[f32; 2]>,
    pen: [f32; 2],
}

impl Outline {
    fn finish(&mut self) {
        if self.cur.len() >= 3 {
            self.contours.push(std::mem::take(&mut self.cur));
        }
        self.cur.clear();
    }
}

const STEPS: usize = 8;

impl OutlineBuilder for Outline {
    fn move_to(&mut self, x: f32, y: f32) {
        self.finish();
        self.cur.push([x, y]);
        self.pen = [x, y];
    }

    fn line_to(&mut self, x: f32, y: f32) {
        self.cur.push([x, y]);
        self.pen = [x, y];
    }

    fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
        let p0 = self.pen;
        for s in 1..=STEPS {
            let t = s as f32 / STEPS as f32;
            let m = 1.0 - t;
            self.cur.push([
                m * m * p0[0] + 2.0 * m * t * x1 + t * t * x,
                m * m * p0[1] + 2.0 * m * t * y1 + t * t * y,
            ]);
        }
        self.pen = [x, y];
    }

    fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        let p0 = self.pen;
        for s in 1..=STEPS {
            let t = s as f32 / STEPS as f32;
            let m = 1.0 - t;
            let (a, b, c, d) = (m * m * m, 3.0 * m * m * t, 3.0 * m * t * t, t * t * t);
            self.cur.push([
                a * p0[0] + b * x1 + c * x2 + d * x,
                a * p0[1] + b * y1 + c * y2 + d * y,
            ]);
        }
        self.pen = [x, y];
    }

    fn close(&mut self) {
        self.finish();
    }
}

/// The even-odd fill of all the contours: a glyph's counters are holes, and
/// its separate parts (the dot of an i) are filled on their own.
fn even_odd(contours: &[Vec<[f32; 2]>]) -> Vec<[[f32; 2]; 3]> {
    // Each edge as (x, y) of its lower end and its upper end.
    let mut edges: Vec<[f32; 4]> = Vec::new();
    for c in contours {
        let n = c.len();
        for k in 0..n {
            let (a, b) = (c[k], c[(k + 1) % n]);
            if a[1] == b[1] {
                continue;
            }
            edges.push(if a[1] < b[1] {
                [a[0], a[1], b[0], b[1]]
            } else {
                [b[0], b[1], a[0], a[1]]
            });
        }
    }
    let mut ys: Vec<f32> = edges.iter().flat_map(|e| [e[1], e[3]]).collect();
    ys.sort_by(|a, b| a.total_cmp(b));
    ys.dedup();
    let at = |e: &[f32; 4], y: f32| e[0] + (e[2] - e[0]) * (y - e[1]) / (e[3] - e[1]);
    let mut out = Vec::new();
    for w in ys.windows(2) {
        let (ya, yb) = (w[0], w[1]);
        let ym = (ya + yb) / 2.0;
        let mut cross: Vec<(f32, usize)> = edges
            .iter()
            .enumerate()
            .filter(|(_, e)| e[1] <= ym && ym < e[3])
            .map(|(i, e)| (at(e, ym), i))
            .collect();
        cross.sort_by(|a, b| a.0.total_cmp(&b.0));
        for pair in cross.as_chunks::<2>().0 {
            let (e1, e2) = (&edges[pair[0].1], &edges[pair[1].1]);
            let (a0, b0) = ([at(e1, ya), ya], [at(e2, ya), ya]);
            let (a1, b1) = ([at(e1, yb), yb], [at(e2, yb), yb]);
            out.push([a0, b0, b1]);
            out.push([a0, b1, a1]);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn area(tris: &[[[f32; 2]; 3]]) -> f32 {
        tris.iter()
            .map(|t| {
                ((t[1][0] - t[0][0]) * (t[2][1] - t[0][1])
                    - (t[2][0] - t[0][0]) * (t[1][1] - t[0][1]))
                    .abs()
                    / 2.0
            })
            .sum()
    }

    #[test]
    fn a_square_with_a_square_hole_is_a_frame() {
        let outer = vec![[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]];
        let hole = vec![[3.0, 3.0], [7.0, 3.0], [7.0, 7.0], [3.0, 7.0]];
        let tris = even_odd(&[outer, hole]);
        assert!(
            (area(&tris) - (100.0 - 16.0)).abs() < 1e-3,
            "{}",
            area(&tris)
        );
    }

    #[test]
    fn separate_parts_are_both_filled() {
        let a = vec![[0.0, 0.0], [2.0, 0.0], [2.0, 2.0], [0.0, 2.0]];
        let b = vec![[5.0, 0.0], [7.0, 0.0], [7.0, 2.0], [5.0, 2.0]];
        assert!((area(&even_odd(&[a, b])) - 8.0).abs() < 1e-3);
    }
}
