//! A software renderer for a built view: lines, fills, hatches, text outlines
//! and depth-tested surfaces, as an RGB image. No window or GPU, so it runs
//! in a terminal (`behin-dwg render`). The look is plainer than the viewer's:
//! no metallic shading, hairline weights, and surfaces take the colour the
//! view builder lit them with.

use crate::pdf::{Fonts, text_polygons};
use crate::scene::{FOREGROUND, FontSpec, Geometry, P, Prim, Shape};

/// Drawing oversampled this much in each direction, then averaged down.
const SS: usize = 2;

/// The colour of the selection (`0xRRGGBB`), as the viewers draw it.
const SELECTION_RGB: u32 = 0xFF_A0_00;

/// What to render: image size, margin, colours, layer filter, fonts and pictures.
pub struct RasterOptions {
    /// Image width in pixels; the height follows the drawing.
    pub width: usize,
    /// Blank border round the drawing, in pixels (0: `bounds` fill the image).
    pub margin: usize,
    /// Colours for a dark background (otherwise light).
    pub dark: bool,
    /// Layer visibility by layer index (missing: shown).
    pub layer_visible: Vec<bool>,
    /// The drawing's fonts, indexed by [`crate::scene::TextStyle::font`].
    pub fonts: Vec<FontSpec>,
    /// Maps a drawing colour (`0xRRGGBB`, `FOREGROUND`, ...) to `0xRRGGBB`.
    pub color: fn(dark: bool, rgb: u32, fill: bool) -> u32,
    /// The pictures drawn over the primitives (already selected).
    pub pictures: Vec<crate::picture::Picture>,
    /// Pictures drawn on the background, under everything (a map), and how
    /// opaque they are (0..=255).
    pub underlay: Vec<crate::picture::Picture>,
    /// Opacity of `underlay`, 0 (invisible) to 255 (opaque).
    pub underlay_alpha: u8,
}

/// A rendered picture: three bytes a pixel, rows from the top.
pub struct Image {
    /// Width in pixels.
    pub width: usize,
    /// Height in pixels.
    pub height: usize,
    /// Row-major, three bytes a pixel.
    pub rgb: Vec<u8>,
}

struct Canvas {
    w: usize,
    h: usize,
    px: Vec<[u8; 3]>,
    depth: Vec<f32>,
    /// The opacity a fill is blended with (255: it replaces).
    alpha: u8,
    /// For an overlay: 255 where something was drawn (empty: not kept).
    cover: Vec<u8>,
}

fn unpack(c: u32) -> [u8; 3] {
    [(c >> 16) as u8, (c >> 8) as u8, c as u8]
}

impl Canvas {
    fn new(w: usize, h: usize, bg: [u8; 3]) -> Canvas {
        Canvas {
            w,
            h,
            px: vec![bg; w * h],
            depth: vec![f32::INFINITY; w * h],
            alpha: 255,
            cover: Vec::new(),
        }
    }

    /// Fills a polygon (all rings together, even-odd) with a colour.
    fn fill(&mut self, rings: &[Vec<[f64; 2]>], c: [u8; 3]) {
        self.fill_by(rings, c, false);
    }

    /// Fills glyph outlines: all rings together by the nonzero winding rule
    /// (TrueType's), so a letter's counters stay open and contours that
    /// overlap (as a variable font's do) stay filled.
    fn fill_nonzero(&mut self, rings: &[Vec<[f64; 2]>], c: [u8; 3]) {
        self.fill_by(rings, c, true);
    }

    fn fill_by(&mut self, rings: &[Vec<[f64; 2]>], c: [u8; 3], nonzero: bool) {
        let (mut lo, mut hi) = (f64::MAX, f64::MIN);
        for r in rings {
            for p in r {
                if p[1].is_finite() {
                    lo = lo.min(p[1]);
                    hi = hi.max(p[1]);
                }
            }
        }
        if lo > hi {
            return;
        }
        let y0 = (lo.floor().max(0.0)) as usize;
        let y1 = (hi.ceil().min(self.h as f64 - 1.0)).max(0.0) as usize;
        // Crossings of the row (x, +1 for an edge going down the image, -1 up).
        let mut xs: Vec<(f64, i32)> = Vec::new();
        let mut spans: Vec<(f64, f64)> = Vec::new();
        for y in y0..=y1 {
            let sy = y as f64 + 0.5;
            xs.clear();
            for r in rings {
                let n = r.len();
                for i in 0..n {
                    let (a, b) = (r[i], r[(i + 1) % n]);
                    if !(a[0].is_finite()
                        && a[1].is_finite()
                        && b[0].is_finite()
                        && b[1].is_finite())
                    {
                        continue;
                    }
                    if (a[1] <= sy) != (b[1] <= sy) {
                        xs.push((
                            a[0] + (sy - a[1]) / (b[1] - a[1]) * (b[0] - a[0]),
                            if b[1] > a[1] { 1 } else { -1 },
                        ));
                    }
                }
            }
            xs.sort_by(|a, b| a.0.total_cmp(&b.0));
            spans.clear();
            if nonzero {
                let (mut wind, mut start) = (0, 0.0);
                for &(x, d) in &xs {
                    if wind == 0 {
                        start = x;
                    }
                    wind += d;
                    if wind == 0 {
                        spans.push((start, x));
                    }
                }
            } else {
                spans.extend(xs.as_chunks::<2>().0.iter().map(|p| (p[0].0, p[1].0)));
            }
            for &(sx0, sx1) in &spans {
                let x0 = (sx0 - 0.5).ceil().max(0.0) as usize;
                let x1 = ((sx1 - 0.5).floor().min(self.w as f64 - 1.0)).max(-1.0);
                if x1 < 0.0 {
                    continue;
                }
                for x in x0..=(x1 as usize) {
                    if !self.cover.is_empty() {
                        self.cover[y * self.w + x] = 255;
                    }
                    let q = &mut self.px[y * self.w + x];
                    if self.alpha == 255 {
                        *q = c;
                    } else {
                        let a = self.alpha as u32;
                        for k in 0..3 {
                            q[k] = ((c[k] as u32 * a + q[k] as u32 * (255 - a) + 127) / 255) as u8;
                        }
                    }
                }
            }
        }
    }

    /// A line of `width` pixels, optionally dashed (`dash`: on/off lengths in
    /// pixels, `phase` the distance already along the pattern).
    fn line(
        &mut self,
        a: [f64; 2],
        b: [f64; 2],
        width: f64,
        c: [u8; 3],
        dash: Option<&[f64]>,
        phase: f64,
    ) {
        let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
        let len = dx.hypot(dy);
        if !len.is_finite() || len > 1e7 {
            return;
        }
        let stroke = |me: &mut Canvas, t0: f64, t1: f64| {
            let (p, q) = (
                [a[0] + dx * t0, a[1] + dy * t0],
                [a[0] + dx * t1, a[1] + dy * t1],
            );
            let l = ((q[0] - p[0]).hypot(q[1] - p[1])).max(1e-9);
            let (nx, ny) = (
                -(q[1] - p[1]) / l * width / 2.0,
                (q[0] - p[0]) / l * width / 2.0,
            );
            me.fill(
                &[vec![
                    [p[0] + nx, p[1] + ny],
                    [q[0] + nx, q[1] + ny],
                    [q[0] - nx, q[1] - ny],
                    [p[0] - nx, p[1] - ny],
                ]],
                c,
            );
        };
        if len < 1e-9 {
            return;
        }
        match dash {
            None => stroke(self, 0.0, 1.0),
            Some(pat) => {
                let total: f64 = pat.iter().sum();
                if total < 0.5 {
                    return stroke(self, 0.0, 1.0);
                }
                let mut pos = -(phase.rem_euclid(total));
                let mut i = 0;
                let mut guard = 0;
                while pos < len && guard < 200_000 {
                    let seg = pat[i % pat.len()].max(0.0);
                    if i % 2 == 0 {
                        let (s, e) = (pos.max(0.0), (pos + seg).min(len));
                        if e > s || seg == 0.0 {
                            stroke(self, s / len, (e.max(s + 0.5)).min(len) / len);
                        }
                    }
                    pos += seg;
                    i += 1;
                    guard += 1;
                }
            }
        }
    }

    /// A triangle with depths at its corners, drawn where it is nearer than
    /// what is there.
    /// A triangle with its depth; one with `alpha` under 255 is blended over
    /// what is there and leaves the depth alone.
    fn tri(&mut self, p: [[f64; 2]; 3], z: [f32; 3], c: [u8; 3], alpha: u8) {
        let area =
            (p[1][0] - p[0][0]) * (p[2][1] - p[0][1]) - (p[2][0] - p[0][0]) * (p[1][1] - p[0][1]);
        if area.abs() < 1e-12 || !area.is_finite() {
            return;
        }
        let lo_x = p
            .iter()
            .map(|q| q[0])
            .fold(f64::MAX, f64::min)
            .floor()
            .max(0.0) as usize;
        let hi_x = p
            .iter()
            .map(|q| q[0])
            .fold(f64::MIN, f64::max)
            .ceil()
            .min(self.w as f64 - 1.0);
        let lo_y = p
            .iter()
            .map(|q| q[1])
            .fold(f64::MAX, f64::min)
            .floor()
            .max(0.0) as usize;
        let hi_y = p
            .iter()
            .map(|q| q[1])
            .fold(f64::MIN, f64::max)
            .ceil()
            .min(self.h as f64 - 1.0);
        if hi_x < 0.0 || hi_y < 0.0 {
            return;
        }
        for y in lo_y..=(hi_y as usize) {
            for x in lo_x..=(hi_x as usize) {
                let (sx, sy) = (x as f64 + 0.5, y as f64 + 0.5);
                let w0 = ((p[1][0] - sx) * (p[2][1] - sy) - (p[2][0] - sx) * (p[1][1] - sy)) / area;
                let w1 = ((p[2][0] - sx) * (p[0][1] - sy) - (p[0][0] - sx) * (p[2][1] - sy)) / area;
                let w2 = 1.0 - w0 - w1;
                let eps = -1e-6;
                if w0 < eps || w1 < eps || w2 < eps {
                    continue;
                }
                let d = (w0 * z[0] as f64 + w1 * z[1] as f64 + w2 * z[2] as f64) as f32;
                let i = y * self.w + x;
                if d <= self.depth[i] {
                    if alpha == 255 {
                        self.depth[i] = d;
                        self.px[i] = c;
                    } else {
                        let a = alpha as u32;
                        for k in 0..3 {
                            self.px[i][k] =
                                ((c[k] as u32 * a + self.px[i][k] as u32 * (255 - a) + 127) / 255)
                                    as u8;
                        }
                    }
                }
            }
        }
    }
}

/// Draws a picture over the canvas: each canvas pixel inside its quad takes
/// the picture's pixel at the same place in the quad (nearest), blended by
/// the pixel's alpha. `pt` maps drawing points to canvas pixels.
fn draw_picture(
    cv: &mut Canvas,
    pic: &crate::picture::Picture,
    pt: &dyn Fn(P) -> [f64; 2],
    opacity: u8,
) {
    let r = &*pic.raster;
    let c = pic.corners.map(pt);
    // The quad as an affine map of the picture's unit square: the origin at
    // the upper-left corner, `u` along the top edge, `v` down the left edge.
    let (ux, uy) = (c[1][0] - c[0][0], c[1][1] - c[0][1]);
    let (vx, vy) = (c[3][0] - c[0][0], c[3][1] - c[0][1]);
    let det = ux * vy - uy * vx;
    if !det.is_finite() || det.abs() < 1e-12 {
        return;
    }
    let lo_x = c
        .iter()
        .map(|q| q[0])
        .fold(f64::MAX, f64::min)
        .floor()
        .max(0.0);
    let hi_x = c
        .iter()
        .map(|q| q[0])
        .fold(f64::MIN, f64::max)
        .ceil()
        .min(cv.w as f64 - 1.0);
    let lo_y = c
        .iter()
        .map(|q| q[1])
        .fold(f64::MAX, f64::min)
        .floor()
        .max(0.0);
    let hi_y = c
        .iter()
        .map(|q| q[1])
        .fold(f64::MIN, f64::max)
        .ceil()
        .min(cv.h as f64 - 1.0);
    if hi_x < lo_x || hi_y < lo_y {
        return;
    }
    for y in lo_y as usize..=hi_y as usize {
        for x in lo_x as usize..=hi_x as usize {
            let (sx, sy) = (x as f64 + 0.5 - c[0][0], y as f64 + 0.5 - c[0][1]);
            let u = (sx * vy - sy * vx) / det;
            let v = (ux * sy - uy * sx) / det;
            if !(0.0..1.0).contains(&u) || !(0.0..1.0).contains(&v) {
                continue;
            }
            // Within the part of the raster this picture shows.
            let [u0, v0, u1, v1] = pic.uv.map(f64::from);
            let (u, v) = (u0 + u * (u1 - u0), v0 + v * (v1 - v0));
            let (px, py) = (
                ((u * r.width as f64) as usize).min(r.width as usize - 1),
                ((v * r.height as f64) as usize).min(r.height as usize - 1),
            );
            let t = (py * r.width as usize + px) * 4;
            let a = (r.rgba[t + 3] as u32 * opacity as u32 + 127) / 255;
            if a == 0 {
                continue;
            }
            let i = y * cv.w + x;
            for k in 0..3 {
                cv.px[i][k] =
                    ((r.rgba[t + k] as u32 * a + cv.px[i][k] as u32 * (255 - a) + 127) / 255) as u8;
            }
        }
    }
}

/// Renders the primitives of a built view (see [`Geometry`]) into an image
/// that fits their union box `bounds`. `keep` tells which primitives to draw
/// (a selection, layers).
pub fn render(
    g: &Geometry,
    bounds: [f64; 4],
    o: &RasterOptions,
    keep: &dyn Fn(&Prim) -> bool,
) -> Image {
    let (bw, bh) = (
        (bounds[2] - bounds[0]).max(1e-9),
        (bounds[3] - bounds[1]).max(1e-9),
    );
    let margin = (o.margin * SS) as f64;
    let (w, h) = (
        o.width.max(16) * SS,
        ((o.width.max(16) as f64 * bh / bw)
            .ceil()
            .clamp(16.0, 16000.0) as usize)
            * SS,
    );
    let s = ((w as f64 - 2.0 * margin) / bw).min((h as f64 - 2.0 * margin) / bh);
    let (ox, oy) = ((w as f64 - bw * s) / 2.0, (h as f64 - bh * s) / 2.0);
    let pt = |p: P| {
        [
            ox + (p[0] - bounds[0]) * s,
            h as f64 - (oy + (p[1] - bounds[1]) * s),
        ]
    };
    let bg = if o.dark { 0x14161a } else { 0xffffff };
    let mut cv = Canvas::new(w, h, unpack(bg));
    for pic in &o.underlay {
        draw_picture(&mut cv, pic, &pt, o.underlay_alpha);
    }
    let hair = SS as f64 * 1.0;
    let n = g.tri_start.min(g.prims.len());
    // Surfaces first, depth tested; everything else over them.
    // Glass (blended, not written to the depth buffer) after the solid ones.
    for glass in [false, true] {
        for (k, p) in g.prims[n..].iter().enumerate() {
            if (p.alpha < 255) != glass
                || !o
                    .layer_visible
                    .get(p.layer as usize)
                    .copied()
                    .unwrap_or(true)
                || !keep(p)
            {
                continue;
            }
            if let Shape::Fill(pts) = &p.shape
                && pts.len() == 3
                && let Some(z) = g.tri_z.get(k * 3..k * 3 + 3)
            {
                let c = unpack((o.color)(o.dark, p.color, true));
                cv.tri(
                    [pt(pts[0]), pt(pts[1]), pt(pts[2])],
                    [z[0], z[1], z[2]],
                    c,
                    p.alpha,
                );
            }
        }
    }
    let mut fonts = Fonts::new();
    fonts.shx = g.shx.clone();
    let reach = (bw.hypot(bh)) * 2.0;
    for p in &g.prims[..n] {
        if !o
            .layer_visible
            .get(p.layer as usize)
            .copied()
            .unwrap_or(true)
            || !keep(p)
        {
            continue;
        }
        draw_prim(
            &mut cv,
            p,
            o,
            &mut fonts,
            &pt,
            s,
            hair,
            reach,
            hair * 2.5,
            bg,
        );
    }
    for pic in &o.pictures {
        let visible = o
            .layer_visible
            .get(pic.layer as usize)
            .copied()
            .unwrap_or(true);
        if visible {
            draw_picture(&mut cv, pic, &pt, 255);
        }
    }
    // Average each SS x SS block.
    let (ow, oh) = (w / SS, h / SS);
    let mut rgb = Vec::with_capacity(ow * oh * 3);
    for y in 0..oh {
        for x in 0..ow {
            let mut acc = [0u32; 3];
            for dy in 0..SS {
                for dx in 0..SS {
                    let p = cv.px[(y * SS + dy) * w + x * SS + dx];
                    for k in 0..3 {
                        acc[k] += p[k] as u32;
                    }
                }
            }
            for a in acc {
                rgb.push((a / (SS * SS) as u32) as u8);
            }
        }
    }
    Image {
        width: ow,
        height: oh,
        rgb,
    }
}

/// One primitive of the flat part of a view onto a canvas. `pt` maps drawing
/// points to canvas pixels at `s` pixels a unit; `hair` is a stroke's width
/// in canvas pixels, `cross` half the size of a point's cross.
#[allow(clippy::too_many_arguments)]
fn draw_prim(
    cv: &mut Canvas,
    p: &Prim,
    o: &RasterOptions,
    fonts: &mut Fonts,
    pt: &dyn Fn(P) -> [f64; 2],
    s: f64,
    hair: f64,
    reach: f64,
    cross: f64,
    bg: u32,
) {
    let stroke = unpack((o.color)(
        o.dark,
        if p.color == FOREGROUND {
            FOREGROUND
        } else {
            p.color
        },
        false,
    ));
    let fill = unpack((o.color)(o.dark, p.color, true));
    match &p.shape {
        Shape::Poly { pts, closed } => {
            let dash = p
                .dashing
                .as_ref()
                .and_then(|(pat, k)| crate::svg::dash_lengths(&pat.dashes, k * s));
            let m = pts.len();
            let mut phase = 0.0;
            for i in 0..m.saturating_sub(1) + (*closed && m > 2) as usize {
                let (a, b) = (pts[i], pts[(i + 1) % m]);
                if !(a[0].is_finite() && a[1].is_finite() && b[0].is_finite() && b[1].is_finite()) {
                    continue;
                }
                let (pa, pb) = (pt(a), pt(b));
                cv.line(pa, pb, hair, stroke, dash.as_deref(), phase);
                phase += (pb[0] - pa[0]).hypot(pb[1] - pa[1]);
            }
        }
        Shape::Fill(pts) => {
            cv.alpha = p.alpha;
            cv.fill(&[pts.iter().map(|&q| pt(q)).collect()], fill);
            cv.alpha = 255;
        }
        Shape::Point(q) => {
            let c = pt(*q);
            let r = cross;
            cv.line([c[0] - r, c[1]], [c[0] + r, c[1]], hair, stroke, None, 0.0);
            cv.line([c[0], c[1] - r], [c[0], c[1] + r], hair, stroke, None, 0.0);
        }
        Shape::Ray { origin, dir, both } => {
            let a = if *both {
                [origin[0] - dir[0] * reach, origin[1] - dir[1] * reach]
            } else {
                *origin
            };
            let b = [origin[0] + dir[0] * reach, origin[1] + dir[1] * reach];
            cv.line(pt(a), pt(b), hair, stroke, None, 0.0);
        }
        Shape::Text(t) => {
            // `if let` guards need Rust 1.95+; the MSRV is 1.88.
            let shx = if fonts.shx.is_empty() {
                None
            } else {
                fonts.shx.strokes(t)
            };
            if let Some(strokes) = shx {
                // An SHX text kept whole: its strokes, drawn as the polylines
                // an eagerly built view has for it.
                let dash = p
                    .dashing
                    .as_ref()
                    .and_then(|(pat, k)| crate::svg::dash_lengths(&pat.dashes, k * s));
                for pts in &strokes {
                    let mut phase = 0.0;
                    for w in pts.windows(2) {
                        let (pa, pb) = (pt(w[0]), pt(w[1]));
                        cv.line(pa, pb, hair, stroke, dash.as_deref(), phase);
                        phase += (pb[0] - pa[0]).hypot(pb[1] - pa[1]);
                    }
                }
            } else {
                let polys: Vec<Vec<[f64; 2]>> = text_polygons(t, &o.fonts, fonts)
                    .iter()
                    .map(|poly| poly.iter().map(|&q| pt(q)).collect())
                    .collect();
                cv.fill_nonzero(&polys, stroke);
            }
        }
        Shape::Hatch(hd) => {
            let rings: Vec<Vec<[f64; 2]>> = hd
                .polys
                .iter()
                .flat_map(|poly| std::iter::once(&poly.outer).chain(poly.holes.iter()))
                .flat_map(|r| {
                    r.split(|q| q[0].is_nan() || q[1].is_nan())
                        .map(|piece| piece.iter().map(|&q| pt(q)).collect::<Vec<_>>())
                        .collect::<Vec<_>>()
                })
                .collect();
            if hd.solid || hd.gradient.is_some() {
                let c = match hd.gradient {
                    Some((c1, c2, _)) => {
                        // The middle of the two colours: no ramp here.
                        let (a, b) = (
                            unpack((o.color)(o.dark, c1, true)),
                            unpack((o.color)(o.dark, c2, true)),
                        );
                        [
                            ((a[0] as u16 + b[0] as u16) / 2) as u8,
                            ((a[1] as u16 + b[1] as u16) / 2) as u8,
                            ((a[2] as u16 + b[2] as u16) / 2) as u8,
                        ]
                    }
                    None => fill,
                };
                cv.fill(&rings, c);
            } else {
                let win = hd.bounds().unwrap_or(p.bbox);
                let mut dense = hd.lines.is_empty();
                for fam in &hd.lines {
                    match crate::scene::pattern_segments(hd, fam, win, 3000) {
                        Some(segs) => {
                            let dashed = (!fam.dashes.is_empty())
                                .then(|| crate::svg::dash_lengths(&fam.dashes, s))
                                .flatten();
                            for (seg, phase) in segs {
                                cv.line(
                                    pt(seg[0]),
                                    pt(seg[1]),
                                    hair,
                                    stroke,
                                    dashed.as_deref(),
                                    phase * s,
                                );
                            }
                        }
                        None => dense = true,
                    }
                }
                if dense {
                    // Too many lines to draw: a light tint of the colour.
                    let bgc = unpack(bg);
                    let mix = |a: u8, b: u8| ((a as u16 * 4 + b as u16 * 6) / 10) as u8;
                    cv.fill(
                        &rings,
                        [
                            mix(fill[0], bgc[0]),
                            mix(fill[1], bgc[1]),
                            mix(fill[2], bgc[2]),
                        ],
                    );
                }
            }
        }
    }
}

/// The image as PNG bytes.
pub fn png(img: &Image) -> Result<Vec<u8>, String> {
    use image::ImageEncoder;
    let mut out = Vec::new();
    image::codecs::png::PngEncoder::new(&mut out)
        .write_image(
            &img.rgb,
            img.width as u32,
            img.height as u32,
            image::ExtendedColorType::Rgb8,
        )
        .map_err(|e| e.to_string())?;
    Ok(out)
}

/// Glyph outlines kept between overlays.
pub struct OverlayFonts(Fonts);

impl OverlayFonts {
    /// An empty cache of glyph outlines, with no SHX fonts.
    pub fn new() -> OverlayFonts {
        OverlayFonts(Fonts::new())
    }

    /// The SHX fonts of the view the overlay draws ([`Geometry::shx`]):
    /// its texts in them are drawn as their strokes.
    pub fn set_shx(&mut self, shx: crate::shx_text::ShxFonts) {
        self.0.shx = shx;
    }
}

impl Default for OverlayFonts {
    fn default() -> Self {
        Self::new()
    }
}

/// What was drawn over nothing: premultiplied RGBA, row-major.
pub struct Overlay {
    /// Width in pixels.
    pub width: usize,
    /// Height in pixels.
    pub height: usize,
    /// Premultiplied RGBA, `width * height * 4` bytes, rows from the top.
    pub rgba: Vec<u8>,
}

/// Draws the primitives `ids` of `prims` that are in view into an image
/// `width` x `height` pixels, transparent where nothing is drawn. The view:
/// `center` of the image in the drawing, `units_per_pixel`, and `spin` (the
/// view turned counter-clockwise by this many radians). Primitives are
/// looked for in `window`, the box of the view (`[min x, min y, max x, max
/// y]`, y up). What is drawn: what a GPU drawing cannot hold (text, dashed
/// lines, pattern hatches, points, rays), laid over it. `line_px` is a
/// stroke's width in pixels. Text under a pixel high is left out.
#[allow(clippy::too_many_arguments)]
pub fn render_overlay(
    prims: &[Prim],
    ids: &[u32],
    center: [f64; 2],
    units_per_pixel: f64,
    spin: f64,
    width: usize,
    height: usize,
    o: &RasterOptions,
    line_px: f64,
    fonts: &mut OverlayFonts,
) -> Overlay {
    render_overlay_selected(
        prims,
        ids,
        center,
        units_per_pixel,
        spin,
        width,
        height,
        o,
        line_px,
        fonts,
        None,
    )
}

/// [`render_overlay`] with the entity `selected` (its handle) drawn in the
/// selection's colour: its pattern hatches, text and dashes too.
#[allow(clippy::too_many_arguments)]
pub fn render_overlay_selected(
    prims: &[Prim],
    ids: &[u32],
    center: [f64; 2],
    units_per_pixel: f64,
    spin: f64,
    width: usize,
    height: usize,
    o: &RasterOptions,
    line_px: f64,
    fonts: &mut OverlayFonts,
    selected: Option<u64>,
) -> Overlay {
    let picked = selected.map(|_| RasterOptions {
        width: o.width,
        margin: o.margin,
        dark: o.dark,
        layer_visible: o.layer_visible.clone(),
        fonts: o.fonts.clone(),
        color: |_, _, _| SELECTION_RGB,
        pictures: Vec::new(),
        underlay: Vec::new(),
        underlay_alpha: 255,
    });
    let (w, h) = (width.max(1) * SS, height.max(1) * SS);
    let s = SS as f64 / units_per_pixel.max(1e-300);
    let (sn, cs) = spin.sin_cos();
    let (hw, hh) = (
        units_per_pixel * width as f64 / 2.0,
        units_per_pixel * height as f64 / 2.0,
    );
    let (ex, ey) = (cs.abs() * hw + sn.abs() * hh, sn.abs() * hw + cs.abs() * hh);
    let window = [
        center[0] - ex,
        center[1] - ey,
        center[0] + ex,
        center[1] + ey,
    ];
    let pt = |p: P| {
        let (dx, dy) = (p[0] - center[0], p[1] - center[1]);
        let (x, y) = (cs * dx - sn * dy, sn * dx + cs * dy);
        [w as f64 / 2.0 + x * s, h as f64 / 2.0 - y * s]
    };
    let bg = if o.dark { 0x14161a } else { 0xffffff };
    let mut cv = Canvas::new(w, h, unpack(bg));
    cv.cover = vec![0; w * h];
    cv.depth = Vec::new();
    let hair = SS as f64 * line_px;
    let reach = (window[2] - window[0]).hypot(window[3] - window[1]) * 2.0;
    let min_text = units_per_pixel;
    for &i in ids {
        let p = &prims[i as usize];
        let b = p.bbox;
        let finite = b.iter().all(|v| v.is_finite());
        if finite && (b[2] < window[0] || b[0] > window[2] || b[3] < window[1] || b[1] > window[3])
        {
            continue;
        }
        if !o
            .layer_visible
            .get(p.layer as usize)
            .copied()
            .unwrap_or(true)
        {
            continue;
        }
        if let Shape::Text(t) = &p.shape
            && t.height < min_text
        {
            continue;
        }
        let o = match (&picked, selected) {
            (Some(sel), Some(h)) if p.entity == h || p.source == h => sel,
            _ => o,
        };
        draw_prim(
            &mut cv,
            p,
            o,
            &mut fonts.0,
            &pt,
            s,
            hair,
            reach,
            hair * 2.5,
            bg,
        );
    }
    let mut rgba = Vec::with_capacity(width * height * 4);
    let n = (SS * SS) as u32;
    for y in 0..height {
        for x in 0..width {
            let (mut acc, mut cov) = ([0u32; 3], 0u32);
            for dy in 0..SS {
                for dx in 0..SS {
                    let k = (y * SS + dy) * w + x * SS + dx;
                    if cv.cover[k] != 0 {
                        cov += 1;
                        for c in 0..3 {
                            acc[c] += cv.px[k][c] as u32;
                        }
                    }
                }
            }
            if cov == 0 {
                rgba.extend_from_slice(&[0, 0, 0, 0]);
            } else {
                // Premultiplied: the colour's mean over the covered samples,
                // times the covered share.
                let a = cov * 255 / n;
                for c in acc {
                    rgba.push((c / n) as u8);
                }
                rgba.push(a as u8);
            }
        }
    }
    Overlay {
        width,
        height,
        rgba,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::{HatchData, HatchLines, HatchPoly};

    /// A pattern hatch (which only the overlay draws) turns to the
    /// selection's colour when its entity is selected.
    #[test]
    fn a_selected_pattern_hatch_is_drawn_in_the_selection_colour() {
        let ring = vec![[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]];
        let prims = vec![Prim {
            shape: Shape::Hatch(std::sync::Arc::new(HatchData {
                polys: vec![HatchPoly {
                    outer: ring,
                    holes: Vec::new(),
                }],
                tris: Vec::new(),
                solid: false,
                lines: vec![HatchLines {
                    origin: [0.0, 0.0],
                    dir: [1.0, 0.0],
                    step: [0.0, 1.0],
                    dashes: Vec::new(),
                }],
                gradient: None,
                source: 7,
                clip: None,
            })),
            layer: 0,
            color: 0x0000ff,
            entity: 7,
            source: 7,
            bbox: [0.0, 0.0, 10.0, 10.0],
            dashing: None,
            alpha: 255,
        }];
        let o = RasterOptions {
            width: 40,
            margin: 0,
            dark: false,
            layer_visible: vec![true],
            fonts: Vec::new(),
            color: |_, rgb, _| rgb,
            pictures: Vec::new(),
            underlay: Vec::new(),
            underlay_alpha: 255,
        };
        let draw = |selected| {
            render_overlay_selected(
                &prims,
                &[0],
                [5.0, 5.0],
                0.25,
                0.0,
                40,
                40,
                &o,
                1.0,
                &mut OverlayFonts::new(),
                selected,
            )
        };
        // Premultiplied and anti-aliased: judged by the dominant channel.
        let blue = |img: &Overlay| {
            img.rgba
                .as_chunks::<4>()
                .0
                .iter()
                .any(|p| p[3] > 0 && p[2] > p[0])
        };
        let orange = |img: &Overlay| {
            img.rgba
                .as_chunks::<4>()
                .0
                .iter()
                .any(|p| p[3] > 0 && p[0] > p[2])
        };
        let (plain, sel, other) = (draw(None), draw(Some(7)), draw(Some(8)));
        assert!(
            blue(&plain) && !orange(&plain),
            "the hatch is drawn in its colour"
        );
        assert!(
            orange(&sel) && !blue(&sel),
            "selected: in the selection colour"
        );
        assert!(
            blue(&other) && !orange(&other),
            "another entity selected: unchanged"
        );
    }

    #[test]
    fn a_line_and_a_filled_square_are_drawn() {
        let g = Geometry {
            heights: Vec::new(),
            z_range: None,
            pictures: Vec::new(),
            prims: vec![
                Prim {
                    shape: Shape::Poly {
                        pts: vec![[0.0, 0.0], [10.0, 10.0]],
                        closed: false,
                    },
                    layer: 0,
                    color: 0xff0000,
                    entity: 1,
                    source: 1,
                    bbox: [0.0, 0.0, 10.0, 10.0],
                    dashing: None,
                    alpha: 255,
                },
                Prim {
                    shape: Shape::Fill(vec![[0.0, 8.0], [2.0, 8.0], [2.0, 10.0], [0.0, 10.0]]),
                    layer: 0,
                    color: 0x0000ff,
                    entity: 2,
                    source: 2,
                    bbox: [0.0, 8.0, 2.0, 10.0],
                    dashing: None,
                    alpha: 255,
                },
            ],
            bounds: Some([0.0, 0.0, 10.0, 10.0]),
            depth: None,
            tri_start: 2,
            tri_z: Vec::new(),
            world: None,
            turn: None,
            layer_counts: Vec::new(),
            diagnostics: Vec::new(),
            shx: Default::default(),
        };
        let o = RasterOptions {
            width: 100,
            margin: 12,
            dark: false,
            layer_visible: vec![true],
            fonts: Vec::new(),
            color: |_, c, _| c,
            pictures: Vec::new(),
            underlay: Vec::new(),
            underlay_alpha: 255,
        };
        let img = render(&g, [0.0, 0.0, 10.0, 10.0], &o, &|_| true);
        assert_eq!((img.width, img.height), (100, 100));
        let at = |x: usize, y: usize| &img.rgb[(y * img.width + x) * 3..][..3];
        // The white background, the red diagonal's middle, the blue corner (top left).
        assert_eq!(at(90, 10), [255, 255, 255]);
        // A hairline is partly covering the pixels it crosses: the reddest
        // of the ones around the middle of the diagonal.
        let reddest = (49..=51)
            .flat_map(|y| (49..=51).map(move |x| (x, y)))
            .map(|(x, y)| at(x, y)[1])
            .min()
            .unwrap();
        assert!(reddest < 150, "{reddest}");
        assert_eq!(at(18, 18), [0, 0, 255]);
    }

    /// A 2 x 2 picture (red, green on top; blue, white below) over the square
    /// of the drawing is drawn with its top row at the top and its left
    /// column at the left: each quarter of the image shows its own colour.
    #[test]
    fn a_picture_keeps_its_rows_and_columns() {
        use crate::picture::tests::test_picture;
        let rgba = vec![
            255, 0, 0, 255, 0, 255, 0, 255, // red, green
            0, 0, 255, 255, 255, 255, 255, 255, // blue, white
        ];
        let o = RasterOptions {
            width: 100,
            margin: 12,
            dark: false,
            layer_visible: vec![],
            fonts: Vec::new(),
            color: |_, c, _| c,
            pictures: vec![test_picture(2, 2, rgba)],
            underlay: Vec::new(),
            underlay_alpha: 255,
        };
        let g = Geometry::default();
        let img = render(&g, [0.0, 0.0, 10.0, 10.0], &o, &|_| true);
        let at = |x: usize, y: usize| &img.rgb[(y * img.width + x) * 3..][..3];
        assert_eq!(at(25, 25), [255, 0, 0]);
        assert_eq!(at(75, 25), [0, 255, 0]);
        assert_eq!(at(25, 75), [0, 0, 255]);
        assert_eq!(at(75, 75), [255, 255, 255]);
    }

    /// A picture that shows part of its raster (a cell of a map tile) fills its
    /// corners with that part alone.
    #[test]
    fn a_picture_shows_only_its_part_of_the_raster() {
        use crate::picture::tests::test_picture;
        let rgba = vec![
            255, 0, 0, 255, 0, 255, 0, 255, // red, green
            0, 0, 255, 255, 255, 255, 255, 255, // blue, white
        ];
        let mut pic = test_picture(2, 2, rgba);
        // The right column only: green over white.
        pic.uv = [0.5, 0.0, 1.0, 1.0];
        let o = RasterOptions {
            width: 100,
            margin: 12,
            dark: false,
            layer_visible: vec![],
            fonts: Vec::new(),
            color: |_, c, _| c,
            pictures: vec![pic],
            underlay: Vec::new(),
            underlay_alpha: 255,
        };
        let img = render(&Geometry::default(), [0.0, 0.0, 10.0, 10.0], &o, &|_| true);
        let at = |x: usize, y: usize| &img.rgb[(y * img.width + x) * 3..][..3];
        assert_eq!(at(25, 25), [0, 255, 0]);
        assert_eq!(at(75, 25), [0, 255, 0]);
        assert_eq!(at(25, 75), [255, 255, 255]);
        assert_eq!(at(75, 75), [255, 255, 255]);
    }

    #[test]
    fn a_see_through_fill_is_blended_with_what_is_under_it() {
        let mut cv = Canvas::new(4, 4, [0, 0, 0]);
        cv.alpha = 128;
        cv.fill(
            &[vec![[0.0, 0.0], [4.0, 0.0], [4.0, 4.0], [0.0, 4.0]]],
            [255, 255, 255],
        );
        let p = cv.px[5];
        assert!(
            (126..=130).contains(&p[0]) && p[0] == p[1] && p[1] == p[2],
            "{p:?}"
        );
    }

    #[test]
    fn glyphs_fill_by_nonzero_winding() {
        let sq = |x: f64, y: f64, s: f64| vec![[x, y], [x + s, y], [x + s, y + s], [x, y + s]];
        let mut cv = Canvas::new(40, 20, [255; 3]);
        // An "o" (its counter wound the other way) and two squares that
        // overlap, wound the same way (a variable font's stem and arch).
        let mut counter = sq(4.0, 4.0, 8.0);
        counter.reverse();
        cv.fill_nonzero(
            &[
                sq(0.0, 0.0, 16.0),
                counter,
                sq(20.0, 2.0, 10.0),
                sq(25.0, 2.0, 10.0),
            ],
            [0; 3],
        );
        let at = |x: usize, y: usize| cv.px[y * cv.w + x];
        assert_eq!(at(2, 8), [0; 3]);
        assert_eq!(at(8, 8), [255; 3], "the counter stays open");
        assert_eq!(at(27, 8), [0; 3], "the overlap stays filled");
    }
}
