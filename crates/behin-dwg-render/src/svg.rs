//! The drawing as an SVG: its primitives as paths, fills and text, in the
//! view they were built for (plan, or a turned wireframe).

use crate::scene::{FOREGROUND, FontSpec, P, Prim, Shape, TextShape};
use std::fmt::Write;

/// What to write.
pub struct SvgOptions {
    /// Width of the picture in pixels (the height follows).
    pub width: f64,
    /// Colours for a dark background (otherwise light, for print).
    pub dark: bool,
    /// Paint the background.
    pub background: bool,
    /// Layer visibility by layer index (missing: shown).
    pub layer_visible: Vec<bool>,
    /// The drawing's fonts, indexed by [`crate::scene::TextStyle::font`].
    pub fonts: Vec<FontSpec>,
    /// Maps a drawing colour (`0xRRGGBB`, FOREGROUND, ...) to `0xRRGGBB`.
    pub color: fn(dark: bool, rgb: u32, fill: bool) -> u32,
    /// The pictures drawn over the primitives (already selected).
    pub pictures: Vec<crate::picture::Picture>,
}

struct Frame {
    min: [f64; 2],
    max_y: f64,
    s: f64,
    margin: f64,
}

impl Frame {
    fn x(&self, p: P) -> f64 {
        (p[0] - self.min[0]) * self.s + self.margin
    }
    fn y(&self, p: P) -> f64 {
        (self.max_y - p[1]) * self.s + self.margin
    }
}

fn hex(c: u32) -> String {
    format!("#{:06x}", c & 0xFF_FFFF)
}

fn esc(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// Writes the primitives, whose union box is `bounds`, as an SVG document.
pub fn write(prims: &[Prim], bounds: [f64; 4], o: &SvgOptions) -> String {
    let w = (bounds[2] - bounds[0]).max(1e-9);
    let h = (bounds[3] - bounds[1]).max(1e-9);
    let margin = o.width * 0.02;
    let s = (o.width - 2.0 * margin) / w;
    let (pw, ph) = (o.width, h * s + 2.0 * margin);
    let f = Frame {
        min: [bounds[0], bounds[1]],
        max_y: bounds[3],
        s,
        margin,
    };
    let mut out = String::new();
    let _ = writeln!(out, r#"<?xml version="1.0" encoding="UTF-8"?>"#);
    let _ = writeln!(
        out,
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{pw:.1}" height="{ph:.1}" viewBox="0 0 {pw:.1} {ph:.1}">"#
    );
    if o.background {
        let bg = if o.dark { 0x14161a } else { 0xffffff };
        let _ = writeln!(
            out,
            r#"<rect width="100%" height="100%" fill="{}"/>"#,
            hex(bg)
        );
    }
    let _ = writeln!(
        out,
        r#"<g fill="none" stroke-width="0.7" stroke-linecap="round" stroke-linejoin="round">"#
    );
    let mut defs = String::new();
    let mut body = String::new();
    let mut ids = 0usize;
    for p in prims {
        let shown = o
            .layer_visible
            .get(p.layer as usize)
            .copied()
            .unwrap_or(true);
        if !shown {
            continue;
        }
        let stroke = hex(if p.color == FOREGROUND {
            (o.color)(o.dark, FOREGROUND, false)
        } else {
            (o.color)(o.dark, p.color, false)
        });
        let fill = hex((o.color)(o.dark, p.color, true));
        match &p.shape {
            Shape::Poly { pts, closed } => {
                let d = path(&f, pts, *closed);
                if d.is_empty() {
                    continue;
                }
                let dash = p
                    .dashing
                    .as_ref()
                    .map(|(pat, k)| dash_array(&pat.dashes, k * f.s));
                let _ = write!(body, r#"<path d="{d}" stroke="{stroke}""#);
                if let Some(Some(a)) = dash {
                    let _ = write!(body, r#" stroke-dasharray="{a}""#);
                }
                body.push_str("/>\n");
            }
            Shape::Fill(pts) => {
                let d = path(&f, pts, true);
                if !d.is_empty() {
                    if p.alpha < 255 {
                        let _ = writeln!(
                            body,
                            r#"<path d="{d}" fill="{fill}" fill-opacity="{:.3}" stroke="none"/>"#,
                            p.alpha as f64 / 255.0
                        );
                    } else {
                        let _ = writeln!(body, r#"<path d="{d}" fill="{fill}" stroke="none"/>"#);
                    }
                }
            }
            Shape::Point(q) => {
                let (x, y) = (f.x(*q), f.y(*q));
                let _ = writeln!(
                    body,
                    r#"<path d="M{:.2} {:.2}h4M{:.2} {:.2}v4" stroke="{stroke}"/>"#,
                    x - 2.0,
                    y,
                    x,
                    y - 2.0
                );
            }
            Shape::Ray { origin, dir, both } => {
                let reach = (w.hypot(h)) * 2.0;
                let a = if *both {
                    [origin[0] - dir[0] * reach, origin[1] - dir[1] * reach]
                } else {
                    *origin
                };
                let b = [origin[0] + dir[0] * reach, origin[1] + dir[1] * reach];
                let _ = writeln!(
                    body,
                    r#"<path d="M{:.2} {:.2}L{:.2} {:.2}" stroke="{stroke}"/>"#,
                    f.x(a),
                    f.y(a),
                    f.x(b),
                    f.y(b)
                );
            }
            Shape::Hatch(hd) => {
                let clip = hd.clip.map(|c| {
                    ids += 1;
                    let id = format!("c{ids}");
                    let _ = writeln!(
                        defs,
                        r#"<clipPath id="{id}"><rect x="{:.2}" y="{:.2}" width="{:.2}" height="{:.2}"/></clipPath>"#,
                        f.x([c[0], c[3]]),
                        f.y([c[0], c[3]]),
                        (c[2] - c[0]) * f.s,
                        (c[3] - c[1]) * f.s
                    );
                    id
                });
                let open = match &clip {
                    Some(id) => format!(r#"<g clip-path="url(#{id})">"#),
                    None => String::new(),
                };
                body.push_str(&open);
                let mut ring_path = String::new();
                for poly in &hd.polys {
                    for ring in std::iter::once(&poly.outer).chain(poly.holes.iter()) {
                        for piece in ring.split(|q| q[0].is_nan() || q[1].is_nan()) {
                            ring_path.push_str(&path(&f, piece, true));
                        }
                    }
                }
                let tint = |c: &str, op: f64| format!(r#" fill="{c}" fill-opacity="{op}""#);
                if hd.solid || hd.gradient.is_some() {
                    let paint = match hd.gradient {
                        Some((c1, c2, ang)) => {
                            ids += 1;
                            let id = format!("g{ids}");
                            let b = hd.bounds().unwrap_or([0.0, 0.0, 1.0, 1.0]);
                            let (cx, cy) = ((b[0] + b[2]) / 2.0, (b[1] + b[3]) / 2.0);
                            let half = ((b[2] - b[0]) * ang.cos().abs()
                                + (b[3] - b[1]) * ang.sin().abs())
                                / 2.0;
                            let (dx, dy) = (ang.cos() * half, ang.sin() * half);
                            let _ = writeln!(
                                defs,
                                r#"<linearGradient id="{id}" gradientUnits="userSpaceOnUse" x1="{:.2}" y1="{:.2}" x2="{:.2}" y2="{:.2}"><stop offset="0" stop-color="{}"/><stop offset="1" stop-color="{}"/></linearGradient>"#,
                                f.x([cx - dx, cy - dy]),
                                f.y([cx - dx, cy - dy]),
                                f.x([cx + dx, cy + dy]),
                                f.y([cx + dx, cy + dy]),
                                hex((o.color)(o.dark, c1, true)),
                                hex((o.color)(o.dark, c2, true)),
                            );
                            format!(r#" fill="url(#{id})""#)
                        }
                        None => format!(r#" fill="{fill}""#),
                    };
                    let _ = writeln!(
                        body,
                        r#"<path d="{ring_path}" fill-rule="evenodd"{paint} stroke="none"/>"#
                    );
                } else {
                    // Pattern lines, clipped to the area; too many: a tint.
                    let win = hd.bounds().unwrap_or(p.bbox);
                    let mut lines = String::new();
                    let mut dense = hd.lines.is_empty();
                    for fam in &hd.lines {
                        match crate::scene::pattern_segments(hd, fam, win, 3000) {
                            Some(segs) => {
                                let dashed = (!fam.dashes.is_empty())
                                    .then(|| dash_array(&fam.dashes, f.s))
                                    .flatten();
                                for (seg, phase) in segs {
                                    let _ = write!(
                                        lines,
                                        r#"<path d="M{:.2} {:.2}L{:.2} {:.2}""#,
                                        f.x(seg[0]),
                                        f.y(seg[0]),
                                        f.x(seg[1]),
                                        f.y(seg[1])
                                    );
                                    if let Some(a) = &dashed {
                                        let _ = write!(
                                            lines,
                                            r#" stroke-dasharray="{a}" stroke-dashoffset="{:.2}""#,
                                            -phase * f.s
                                        );
                                    }
                                    lines.push_str("/>");
                                }
                            }
                            None => dense = true,
                        }
                    }
                    if dense {
                        let _ = writeln!(
                            body,
                            r#"<path d="{ring_path}" fill-rule="evenodd"{} stroke="none"/>"#,
                            tint(&fill, 0.4)
                        );
                    } else {
                        let _ = writeln!(body, r#"<g stroke="{stroke}">{lines}</g>"#);
                    }
                }
                if clip.is_some() {
                    body.push_str("</g>\n");
                }
            }
            Shape::Text(t) => text(&mut body, &f, t, &stroke, &o.fonts),
        }
    }
    // The pictures, over the primitives. Each is a PNG in a data URI, placed
    // by a matrix that maps its pixels onto its corners.
    for pic in &o.pictures {
        let shown = o
            .layer_visible
            .get(pic.layer as usize)
            .copied()
            .unwrap_or(true);
        if !shown {
            continue;
        }
        let r = &pic.raster;
        let [ul, ur, _, ll] = pic.corners.map(|c| [f.x(c), f.y(c)]);
        let (w, h) = (r.width as f64, r.height as f64);
        let m = [
            (ur[0] - ul[0]) / w,
            (ur[1] - ul[1]) / w,
            (ll[0] - ul[0]) / h,
            (ll[1] - ul[1]) / h,
            ul[0],
            ul[1],
        ];
        let _ = writeln!(
            body,
            r#"<image width="{}" height="{}" transform="matrix({:.6} {:.6} {:.6} {:.6} {:.3} {:.3})" preserveAspectRatio="none" href="data:image/png;base64,{}"/>"#,
            r.width,
            r.height,
            m[0],
            m[1],
            m[2],
            m[3],
            m[4],
            m[5],
            crate::picture::base64(&crate::picture::png(r)),
        );
    }
    if !defs.is_empty() {
        let _ = writeln!(out, "<defs>\n{defs}</defs>");
    }
    out.push_str(&body);
    out.push_str("</g>\n</svg>\n");
    out
}

/// `M x y L … [Z]` of a run of points (non-finite ones end a piece).
fn path(f: &Frame, pts: &[P], closed: bool) -> String {
    let mut d = String::new();
    let mut n = 0;
    for q in pts {
        if !(q[0].is_finite() && q[1].is_finite()) {
            continue;
        }
        let _ = write!(
            d,
            "{}{:.2} {:.2}",
            if n == 0 { "M" } else { "L" },
            f.x(*q),
            f.y(*q)
        );
        n += 1;
    }
    if n < 2 {
        return String::new();
    }
    if closed {
        d.push('Z');
    }
    d
}

/// A linetype's lengths (dash, gap; zero is a dot) as `stroke-dasharray`
/// (`k` turns them into pixels).
fn dash_array(dashes: &[f64], k: f64) -> Option<String> {
    dash_lengths(dashes, k).map(|v| {
        v.iter()
            .map(|x| format!("{x:.2}"))
            .collect::<Vec<_>>()
            .join(" ")
    })
}

/// The alternating dash and gap lengths of a pattern, scaled by `k`.
pub(crate) fn dash_lengths(dashes: &[f64], k: f64) -> Option<Vec<f64>> {
    if dashes.is_empty() || !k.is_finite() {
        return None;
    }
    let mut v: Vec<f64> = Vec::new();
    let mut want_dash = true;
    for &d in dashes {
        let is_dash = d >= 0.0;
        if is_dash != want_dash {
            // Two gaps (or dashes) in a row: a zero in between.
            v.push(0.0);
        }
        v.push((d.abs() * k).max(if d == 0.0 { 0.01 } else { 0.0 }));
        want_dash = !is_dash;
    }
    if v.len() % 2 == 1 {
        v.push(0.0);
    }
    if v.iter().sum::<f64>() < 1e-6 {
        return None;
    }
    Some(v)
}

fn text(out: &mut String, f: &Frame, t: &TextShape, color: &str, fonts: &[FontSpec]) {
    let (x, y) = (f.x(t.pos), f.y(t.pos));
    if !(x.is_finite() && y.is_finite()) || t.height <= 0.0 {
        return;
    }
    let em = t.height * f.s / 0.72;
    let anchor = ["start", "middle", "end"][t.h.min(2) as usize];
    // Baseline 0, middle of the capitals, top of the capitals, bottom of the descenders.
    let dy = match t.v {
        1 => 0.5 * t.height * f.s,
        2 => t.height * f.s,
        3 => -0.25 * em,
        _ => 0.0,
    };
    let style_of = |font: u16| -> String {
        let spec = fonts.get(font as usize);
        let family = spec
            .map(|s| {
                let n = s.name.trim();
                let n = n
                    .rsplit_once('.')
                    .filter(|(_, e)| e.len() <= 4)
                    .map_or(n, |(a, _)| a);
                if n.is_empty() {
                    "sans-serif".to_string()
                } else {
                    format!("'{}', sans-serif", esc(n))
                }
            })
            .unwrap_or_else(|| "sans-serif".into());
        let mut s = format!("font-family:{family};");
        if spec.is_some_and(|s| s.bold) {
            s.push_str("font-weight:bold;");
        }
        s
    };
    let rot = -t.rotation.to_degrees();
    let _ = write!(
        out,
        r#"<text transform="translate({x:.2} {y:.2}) rotate({rot:.3}) scale({:.3} 1)" y="{dy:.2}" font-size="{em:.2}" text-anchor="{anchor}" fill="{color}" stroke="none" style="{}{}">"#,
        if t.style.backward {
            -t.style.width
        } else {
            t.style.width
        },
        style_of(t.style.font),
        if t.style.oblique.abs() > 0.01 {
            "font-style:italic;"
        } else {
            ""
        },
    );
    let mut first = true;
    let runs = std::iter::once((&t.text, t.height, t.style.font))
        .chain(t.extra.iter().map(|r| (&r.text, r.height, r.style.font)));
    for (text, height, font) in runs {
        for (i, line) in text.split('\n').enumerate() {
            let line_em = height * f.s / 0.72;
            let attrs = if i > 0 {
                format!(r#" x="0" dy="{:.2}""#, line_em * 1.25)
            } else if first {
                r#" x="0""#.to_string()
            } else {
                String::new()
            };
            let _ = write!(
                out,
                r#"<tspan{attrs} font-size="{line_em:.2}" style="{}">{}</tspan>"#,
                style_of(font),
                esc(line)
            );
        }
        first = false;
    }
    out.push_str("</text>\n");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dashes_become_a_dasharray_in_pixels() {
        assert_eq!(dash_array(&[2.0, -1.0], 10.0).unwrap(), "20.00 10.00");
        // A dot (zero) is a tiny dash; two gaps in a row get a zero between.
        assert!(dash_array(&[0.0, -1.0], 10.0).unwrap().starts_with("0.01"));
        assert!(dash_array(&[], 10.0).is_none());
    }

    #[test]
    fn a_polyline_is_written_with_the_y_axis_flipped() {
        let f = Frame {
            min: [0.0, 0.0],
            max_y: 10.0,
            s: 2.0,
            margin: 0.0,
        };
        assert_eq!(
            path(&f, &[[0.0, 0.0], [5.0, 10.0]], false),
            "M0.00 20.00L10.00 0.00"
        );
        assert_eq!(path(&f, &[[0.0, 0.0]], false), "");
    }

    /// A picture is an embedded PNG placed by a matrix, and a picture on a
    /// hidden layer is left out.
    #[test]
    fn a_picture_is_an_embedded_png_on_its_corners() {
        use crate::picture::tests::test_picture;
        let pic = test_picture(2, 2, vec![255; 16]);
        let opts = |pictures: Vec<_>, layer_visible: Vec<bool>| SvgOptions {
            width: 100.0,
            dark: false,
            background: false,
            layer_visible,
            fonts: Vec::new(),
            color: |_, c, _| c,
            pictures,
        };
        let s = write(
            &[],
            [0.0, 0.0, 10.0, 10.0],
            &opts(vec![pic.clone()], vec![]),
        );
        assert!(s.contains("<image width=\"2\" height=\"2\""), "{s}");
        assert!(
            s.contains("href=\"data:image/png;base64,iVBOR"),
            "a PNG: {s}"
        );
        // The upper-left corner is at the top left of the sheet: the matrix's
        // origin is that corner, and the x scale is positive.
        assert!(
            s.contains("transform=\"matrix(") && !s.contains("matrix(-"),
            "{s}"
        );
        let hidden = write(&[], [0.0, 0.0, 10.0, 10.0], &opts(vec![pic], vec![false]));
        assert!(!hidden.contains("<image"), "{hidden}");
    }
}
