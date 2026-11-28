//! The drawing as a PDF: one page, the primitives as path operators, text as
//! glyph outlines (so no font has to be embedded or installed to read it).

use crate::fonts;
use crate::scene::{FOREGROUND, FontSpec, P, Prim, Shape, TextShape};
use std::collections::HashMap;
use std::fmt::Write;

/// What to write: page, colours, layer filter and fonts.
pub struct PdfOptions {
    /// The page in points (width, height); `None`: sized to the drawing.
    pub page: Option<(f64, f64)>,
    /// Margin in points.
    pub margin: f64,
    /// Colours for a dark background (otherwise light, for print).
    pub dark: bool,
    /// Paint the background.
    pub background: bool,
    /// Layer visibility by layer index (missing: shown).
    pub layer_visible: Vec<bool>,
    /// The drawing's fonts, indexed by [`crate::scene::TextStyle::font`].
    pub fonts: Vec<FontSpec>,
    /// Maps a drawing colour (`0xRRGGBB`, `FOREGROUND`, ...) to `0xRRGGBB`.
    pub color: fn(dark: bool, rgb: u32, fill: bool) -> u32,
    /// The pictures drawn over the primitives (already selected).
    pub pictures: Vec<crate::picture::Picture>,
}

/// An object whose stream is `data`, deflated, with `dict` as its dictionary
/// (without the closing `>>`).
fn stream_obj(dict: &str, data: &[u8]) -> Vec<u8> {
    let z = miniz_oxide::deflate::compress_to_vec_zlib(data, 6);
    let mut out = format!(
        "{dict} /Filter /FlateDecode /Length {} >>\nstream\n",
        z.len()
    )
    .into_bytes();
    out.extend_from_slice(&z);
    out.extend_from_slice(b"\nendstream");
    out
}

/// The paper sizes of the export dialog, in points (portrait).
pub fn paper(name: &str) -> Option<(f64, f64)> {
    let mm = 72.0 / 25.4;
    Some(match name {
        "A4" => (210.0 * mm, 297.0 * mm),
        "A3" => (297.0 * mm, 420.0 * mm),
        "A2" => (420.0 * mm, 594.0 * mm),
        "A1" => (594.0 * mm, 841.0 * mm),
        "A0" => (841.0 * mm, 1189.0 * mm),
        "Letter" => (612.0, 792.0),
        _ => return None,
    })
}

struct Frame {
    min: [f64; 2],
    s: f64,
    ox: f64,
    oy: f64,
}

impl Frame {
    fn x(&self, p: P) -> f64 {
        self.ox + (p[0] - self.min[0]) * self.s
    }
    fn y(&self, p: P) -> f64 {
        self.oy + (p[1] - self.min[1]) * self.s
    }
}

fn rgb(c: u32) -> String {
    format!(
        "{:.3} {:.3} {:.3}",
        ((c >> 16) & 0xFF) as f64 / 255.0,
        ((c >> 8) & 0xFF) as f64 / 255.0,
        (c & 0xFF) as f64 / 255.0
    )
}

/// Path operators of a run of points (non-finite ones are skipped).
fn path(out: &mut String, f: &Frame, pts: &[P], closed: bool) -> bool {
    let mut n = 0;
    for q in pts {
        if !(q[0].is_finite() && q[1].is_finite()) {
            continue;
        }
        let _ = writeln!(
            out,
            "{:.2} {:.2} {}",
            f.x(*q),
            f.y(*q),
            if n == 0 { "m" } else { "l" }
        );
        n += 1;
    }
    if n < 2 {
        return false;
    }
    if closed {
        out.push_str("h\n");
    }
    true
}

struct Shadings {
    list: Vec<String>,
}

/// A loaded font: its data (parsed again per use, which is cheap).
type Face = Option<std::sync::Arc<(Vec<u8>, u32)>>;

/// A glyph's contours in em units, from its origin on the baseline.
pub(crate) type Glyph = std::sync::Arc<Vec<Vec<[f32; 2]>>>;

pub(crate) struct Fonts {
    by_spec: HashMap<u16, Face>,
    by_script: HashMap<fonts::Script, Face>,
    fallback_sans: Option<Face>,
    /// By face (its address) and character: the glyph and its advance.
    glyphs: HashMap<(usize, char), Option<(Glyph, f32)>>,
    /// The SHX fonts whose texts are stroked when drawn (see
    /// [`crate::scene::Document::set_lazy_shx`]); empty: none.
    pub(crate) shx: crate::shx_text::ShxFonts,
}

impl Fonts {
    pub(crate) fn new() -> Fonts {
        Fonts {
            by_spec: HashMap::new(),
            by_script: HashMap::new(),
            fallback_sans: None,
            glyphs: HashMap::new(),
            shx: Default::default(),
        }
    }

    /// A character's glyph in a face (the same `Arc` each time).
    fn glyph(&mut self, face: &Face, ch: char) -> Option<(Glyph, f32)> {
        let d = face.as_ref()?;
        let key = (std::sync::Arc::as_ptr(d) as usize, ch);
        self.glyphs
            .entry(key)
            .or_insert_with(|| {
                let f = ttf_parser::Face::parse(&d.0, d.1).ok()?;
                let (cs, adv) = crate::label::glyph_contours(&f, ch)?;
                Some((std::sync::Arc::new(cs), adv))
            })
            .clone()
    }

    fn spec_face(&mut self, specs: &[FontSpec], font: u16) -> Face {
        if let Some(f) = self.by_spec.get(&font) {
            return f.clone();
        }
        let found = specs.get(font as usize).and_then(fonts::resolve);
        let face = found.map(|f| std::sync::Arc::new((f.data, f.index)));
        let face = face.or_else(|| {
            self.fallback_sans
                .get_or_insert_with(|| {
                    ["Liberation Sans", "Arial", "DejaVu Sans", "Noto Sans"]
                        .iter()
                        .find_map(|n| {
                            fonts::resolve(&FontSpec {
                                name: n.to_string(),
                                bold: false,
                                italic: false,
                            })
                            .map(|f| std::sync::Arc::new((f.data, f.index)))
                        })
                })
                .clone()
        });
        self.by_spec.insert(font, face.clone());
        face
    }

    fn script_face(&mut self, s: fonts::Script) -> Face {
        if let Some(f) = self.by_script.get(&s) {
            return f.clone();
        }
        // The search runs on a thread of its own: wait for it.
        let face = loop {
            match fonts::fallback(s) {
                fonts::Lookup::Ready(f) => break f.map(|f| std::sync::Arc::new((f.data, f.index))),
                fonts::Lookup::Pending => std::thread::sleep(std::time::Duration::from_millis(30)),
            }
        };
        self.by_script.insert(s, face.clone());
        face
    }
}

/// One string as glyphs, each with its offset (em) from the left of the run,
/// and the run's advance (em).
fn run_glyphs(
    fonts_: &mut Fonts,
    specs: &[FontSpec],
    font: u16,
    text: &str,
) -> (Vec<(Glyph, f32)>, f32) {
    let primary = fonts_.spec_face(specs, font);
    let mut glyphs = Vec::new();
    let mut x = 0.0f32;
    for ch in text.chars() {
        if ch.is_whitespace() && ch != '\u{a0}' {
            // A space: the primary font's advance, or half an em.
            x += fonts_.glyph(&primary, ' ').map_or(0.5, |g| g.1);
            continue;
        }
        let mut glyph = fonts_.glyph(&primary, ch);
        if glyph.is_none()
            && let Some(script) = fonts::Script::of(ch)
        {
            let face = fonts_.script_face(script);
            glyph = fonts_.glyph(&face, ch);
        }
        match glyph {
            Some((g, adv)) => {
                glyphs.push((g, x));
                x += adv;
            }
            None => x += 0.5,
        }
    }
    (glyphs, x)
}

/// The glyphs of a text, each with the map from its em units to drawing
/// coordinates: `x = m[0] u + m[1] v + m[2]`, `y = m[3] u + m[4] v + m[5]`
/// (the style's font, laid out, turned and moved to the text's position).
pub(crate) fn text_glyphs(
    t: &TextShape,
    specs: &[FontSpec],
    fonts_: &mut Fonts,
) -> Vec<(Glyph, [f64; 6])> {
    let mut out = Vec::new();
    if !(t.pos[0].is_finite() && t.pos[1].is_finite()) || t.height <= 0.0 {
        return out;
    }
    let (sin, cos) = t.rotation.sin_cos();
    // Lines of the text (each run may hold several), the runs of a line on one baseline.
    struct Run {
        glyphs: Vec<(Glyph, f32)>,
        adv: f32,
        em: f64,
        wf: f64,
    }
    let all = std::iter::once((&t.text, t.height, t.style))
        .chain(t.extra.iter().map(|r| (&r.text, r.height, r.style)));
    let mut lines: Vec<Vec<Run>> = vec![Vec::new()];
    for (text, height, style) in all {
        let visual = crate::shaping::to_visual(text);
        let parts: Vec<&str> = visual.split('\n').collect();
        for (i, part) in parts.iter().enumerate() {
            if i > 0 {
                lines.push(Vec::new());
            }
            let (glyphs, adv) = run_glyphs(fonts_, specs, style.font, part);
            // Capital height `height` sets the em (a capital is ~0.72 em).
            lines.last_mut().unwrap().push(Run {
                glyphs,
                adv,
                em: height / 0.72,
                wf: style.width,
            });
        }
    }
    let oblique = t.style.oblique.tan();
    for (li, line) in lines.iter().enumerate() {
        let width: f64 = line.iter().map(|r| r.adv as f64 * r.em * r.wf).sum();
        let fx = [0.0, 0.5, 1.0][t.h.min(2) as usize];
        // Baseline of this line, in the text's own frame (x along, y up).
        let first_em = line.first().map_or(t.height / 0.72, |r| r.em);
        let dy = match t.v {
            1 => -0.5 * t.height,
            2 => -t.height,
            3 => 0.25 * first_em,
            _ => 0.0,
        } - li as f64 * first_em * 1.25;
        let mut x = -fx * width;
        for run in line {
            // In the text's frame: lx = x + (u + gx) a + v b, ly = dy + v c.
            let a = run.em * run.wf * if t.style.backward { -1.0 } else { 1.0 };
            let b = run.em * oblique;
            let c = run.em * if t.style.upside_down { -1.0 } else { 1.0 };
            for (g, gx) in &run.glyphs {
                let lx = x + *gx as f64 * a;
                out.push((
                    g.clone(),
                    [
                        a * cos,
                        b * cos - c * sin,
                        t.pos[0] + lx * cos - dy * sin,
                        a * sin,
                        b * sin + c * cos,
                        t.pos[1] + lx * sin + dy * cos,
                    ],
                ));
            }
            x += run.adv as f64 * run.em * run.wf;
        }
    }
    out
}

/// A text as filled outlines in drawing coordinates (glyph contours of the
/// style's font, laid out, turned and moved to the text's position).
pub(crate) fn text_polygons(t: &TextShape, specs: &[FontSpec], fonts_: &mut Fonts) -> Vec<Vec<P>> {
    let mut out = Vec::new();
    for (g, m) in text_glyphs(t, specs, fonts_) {
        for c in g.iter().filter(|c| c.len() >= 3) {
            out.push(
                c.iter()
                    .map(|&[u, v]| {
                        let (u, v) = (u as f64, v as f64);
                        [m[0] * u + m[1] * v + m[2], m[3] * u + m[4] * v + m[5]]
                    })
                    .collect(),
            );
        }
    }
    out
}

fn text(
    out: &mut String,
    f: &Frame,
    t: &TextShape,
    color: &str,
    specs: &[FontSpec],
    fonts_: &mut Fonts,
) {
    let polys = text_polygons(t, specs, fonts_);
    if polys.is_empty() {
        return;
    }
    let _ = writeln!(out, "{color} rg");
    for c in &polys {
        for (k, w) in c.iter().enumerate() {
            let _ = writeln!(
                out,
                "{:.2} {:.2} {}",
                f.x(*w),
                f.y(*w),
                if k == 0 { "m" } else { "l" }
            );
        }
        out.push_str("h\n");
    }
    // Nonzero winding, as TrueType fills glyphs (a variable font's contours
    // overlap).
    out.push_str("f\n");
}

/// Writes the primitives, whose union box is `bounds`, as a PDF file.
pub fn write(prims: &[Prim], bounds: [f64; 4], o: &PdfOptions) -> Vec<u8> {
    let w = (bounds[2] - bounds[0]).max(1e-9);
    let h = (bounds[3] - bounds[1]).max(1e-9);
    let (pw, ph) = match o.page {
        Some((a, b)) => {
            // Landscape for a wide drawing.
            if (w >= h) == (a >= b) { (a, b) } else { (b, a) }
        }
        None => {
            let width = 842.0;
            (width, (width - 2.0 * o.margin) * h / w + 2.0 * o.margin)
        }
    };
    let s = ((pw - 2.0 * o.margin) / w).min((ph - 2.0 * o.margin) / h);
    let f = Frame {
        min: [bounds[0], bounds[1]],
        s,
        ox: (pw - w * s) / 2.0,
        oy: (ph - h * s) / 2.0,
    };
    let mut c = String::new();
    if o.background {
        let bg = if o.dark { 0x14161a } else { 0xffffff };
        let _ = writeln!(c, "{} rg\n0 0 {pw:.2} {ph:.2} re f", rgb(bg));
    }
    let _ = writeln!(c, "0.5 w 1 J 1 j");
    let mut fonts_ = Fonts::new();
    let mut shadings = Shadings { list: Vec::new() };
    let mut alpha_used = false;
    let mut glass: std::collections::BTreeSet<u8> = std::collections::BTreeSet::new();
    for p in prims {
        if !o
            .layer_visible
            .get(p.layer as usize)
            .copied()
            .unwrap_or(true)
        {
            continue;
        }
        let stroke = (o.color)(
            o.dark,
            if p.color == FOREGROUND {
                FOREGROUND
            } else {
                p.color
            },
            false,
        );
        let fill = (o.color)(o.dark, p.color, true);
        match &p.shape {
            Shape::Poly { pts, closed } => {
                let mut d = String::new();
                if !path(&mut d, &f, pts, *closed) {
                    continue;
                }
                let dash = p
                    .dashing
                    .as_ref()
                    .and_then(|(pat, k)| crate::svg::dash_lengths(&pat.dashes, k * f.s));
                let _ = writeln!(c, "q {} RG", rgb(stroke));
                if let Some(v) = dash {
                    let _ = writeln!(
                        c,
                        "[{}] 0 d",
                        v.iter()
                            .map(|x| format!("{x:.2}"))
                            .collect::<Vec<_>>()
                            .join(" ")
                    );
                }
                c.push_str(&d);
                c.push_str("S\nQ\n");
            }
            Shape::Fill(pts) => {
                let mut d = String::new();
                if path(&mut d, &f, pts, true) {
                    if p.alpha < 255 {
                        glass.insert(p.alpha);
                        let _ = write!(c, "q /GsA{} gs {} rg\n{d}f*\nQ\n", p.alpha, rgb(fill));
                    } else {
                        let _ = write!(c, "{} rg\n{d}f*\n", rgb(fill));
                    }
                }
            }
            Shape::Point(q) => {
                let (x, y) = (f.x(*q), f.y(*q));
                let _ = writeln!(
                    c,
                    "{} RG {:.2} {:.2} m {:.2} {:.2} l {:.2} {:.2} m {:.2} {:.2} l S",
                    rgb(stroke),
                    x - 2.0,
                    y,
                    x + 2.0,
                    y,
                    x,
                    y - 2.0,
                    x,
                    y + 2.0
                );
            }
            Shape::Ray { origin, dir, both } => {
                let reach = w.hypot(h) * 2.0;
                let a = if *both {
                    [origin[0] - dir[0] * reach, origin[1] - dir[1] * reach]
                } else {
                    *origin
                };
                let b = [origin[0] + dir[0] * reach, origin[1] + dir[1] * reach];
                let _ = writeln!(
                    c,
                    "{} RG {:.2} {:.2} m {:.2} {:.2} l S",
                    rgb(stroke),
                    f.x(a),
                    f.y(a),
                    f.x(b),
                    f.y(b)
                );
            }
            Shape::Hatch(hd) => {
                c.push_str("q\n");
                if let Some(cl) = hd.clip {
                    let _ = writeln!(
                        c,
                        "{:.2} {:.2} {:.2} {:.2} re W n",
                        f.x([cl[0], cl[1]]),
                        f.y([cl[0], cl[1]]),
                        (cl[2] - cl[0]) * f.s,
                        (cl[3] - cl[1]) * f.s
                    );
                }
                let mut rings = String::new();
                for poly in &hd.polys {
                    for ring in std::iter::once(&poly.outer).chain(poly.holes.iter()) {
                        for piece in ring.split(|q| q[0].is_nan() || q[1].is_nan()) {
                            path(&mut rings, &f, piece, true);
                        }
                    }
                }
                if let Some((c1, c2, ang)) = hd.gradient {
                    let b = hd.bounds().unwrap_or([0.0, 0.0, 1.0, 1.0]);
                    let (cx, cy) = ((b[0] + b[2]) / 2.0, (b[1] + b[3]) / 2.0);
                    let half =
                        ((b[2] - b[0]) * ang.cos().abs() + (b[3] - b[1]) * ang.sin().abs()) / 2.0;
                    let (dx, dy) = (ang.cos() * half, ang.sin() * half);
                    let name = format!("Sh{}", shadings.list.len());
                    let col = |v: u32| rgb((o.color)(o.dark, v, true));
                    shadings.list.push(format!(
                        "/{name} << /ShadingType 2 /ColorSpace /DeviceRGB /Coords [{:.2} {:.2} {:.2} {:.2}] /Extend [true true] /Function << /FunctionType 2 /Domain [0 1] /C0 [{}] /C1 [{}] /N 1 >> >>",
                        f.x([cx - dx, cy - dy]),
                        f.y([cx - dx, cy - dy]),
                        f.x([cx + dx, cy + dy]),
                        f.y([cx + dx, cy + dy]),
                        col(c1),
                        col(c2)
                    ));
                    let _ = write!(c, "{rings}W* n\n/{name} sh\n");
                } else if hd.solid {
                    let _ = write!(c, "{} rg\n{rings}f*\n", rgb(fill));
                } else {
                    let win = hd.bounds().unwrap_or(p.bbox);
                    let mut lines = String::new();
                    let mut dense = hd.lines.is_empty();
                    for fam in &hd.lines {
                        match crate::scene::pattern_segments(hd, fam, win, 3000) {
                            Some(segs) => {
                                let dashed = (!fam.dashes.is_empty())
                                    .then(|| crate::svg::dash_lengths(&fam.dashes, f.s))
                                    .flatten();
                                for (seg, phase) in segs {
                                    if let Some(v) = &dashed {
                                        let _ = writeln!(
                                            lines,
                                            "[{}] {:.2} d",
                                            v.iter()
                                                .map(|x| format!("{x:.2}"))
                                                .collect::<Vec<_>>()
                                                .join(" "),
                                            phase * f.s
                                        );
                                    } else {
                                        lines.push_str("[] 0 d\n");
                                    }
                                    let _ = writeln!(
                                        lines,
                                        "{:.2} {:.2} m {:.2} {:.2} l S",
                                        f.x(seg[0]),
                                        f.y(seg[0]),
                                        f.x(seg[1]),
                                        f.y(seg[1])
                                    );
                                }
                            }
                            None => dense = true,
                        }
                    }
                    if dense {
                        alpha_used = true;
                        let _ = write!(c, "/Gs1 gs {} rg\n{rings}f*\n", rgb(fill));
                    } else {
                        let _ = write!(c, "{rings}W* n\n{} RG\n{lines}", rgb(stroke));
                    }
                }
                c.push_str("Q\n");
            }
            Shape::Text(t) => {
                let mut tx = String::new();
                text(&mut tx, &f, t, &rgb(stroke), &o.fonts, &mut fonts_);
                c.push_str(&tx);
            }
        }
    }
    // The pictures, over the primitives: an image XObject each (with a soft
    // mask when some pixel is see-through). The objects follow the stream, so
    // the first one is object 5.
    let mut pic_objs: Vec<Vec<u8>> = Vec::new();
    let mut pic_refs = String::new();
    for (k, pic) in o.pictures.iter().enumerate() {
        let shown = o
            .layer_visible
            .get(pic.layer as usize)
            .copied()
            .unwrap_or(true);
        if !shown {
            continue;
        }
        let r = &pic.raster;
        // The image's unit square maps onto the quad: its origin at the lower
        // left corner, its x along the bottom edge, its y up the left edge.
        let [ul, _, lr, ll] = pic.corners.map(|q| [f.x(q), f.y(q)]);
        let (xa, ya) = (
            [lr[0] - ll[0], lr[1] - ll[1]],
            [ul[0] - ll[0], ul[1] - ll[1]],
        );
        let image_no = 5 + pic_objs.len();
        let rgb: Vec<u8> = r
            .rgba
            .as_chunks::<4>()
            .0
            .iter()
            .flat_map(|p| [p[0], p[1], p[2]])
            .collect();
        let dims = format!(
            "/Width {} /Height {} /BitsPerComponent 8",
            r.width, r.height
        );
        if r.has_alpha() {
            let alpha: Vec<u8> = r.rgba.as_chunks::<4>().0.iter().map(|p| p[3]).collect();
            let smask = format!("/SMask {} 0 R", image_no + 1);
            pic_objs.push(stream_obj(
                &format!("<< /Type /XObject /Subtype /Image {dims} /ColorSpace /DeviceRGB {smask}"),
                &rgb,
            ));
            pic_objs.push(stream_obj(
                &format!("<< /Type /XObject /Subtype /Image {dims} /ColorSpace /DeviceGray"),
                &alpha,
            ));
        } else {
            pic_objs.push(stream_obj(
                &format!("<< /Type /XObject /Subtype /Image {dims} /ColorSpace /DeviceRGB"),
                &rgb,
            ));
        }
        let _ = write!(pic_refs, "/Im{k} {image_no} 0 R ");
        let _ = writeln!(
            c,
            "q {:.4} {:.4} {:.4} {:.4} {:.2} {:.2} cm /Im{k} Do Q",
            xa[0], xa[1], ya[0], ya[1], ll[0], ll[1]
        );
    }
    // The file: catalog, pages, page, contents, extgstate, shadings.
    let content = miniz_oxide::deflate::compress_to_vec_zlib(c.as_bytes(), 6);
    let mut objs: Vec<Vec<u8>> = Vec::new();
    objs.push(b"<< /Type /Catalog /Pages 2 0 R >>".to_vec());
    objs.push(b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec());
    let mut res = String::from("<< ");
    if alpha_used || !glass.is_empty() {
        res.push_str("/ExtGState << ");
        if alpha_used {
            res.push_str("/Gs1 << /ca 0.4 >> ");
        }
        for a in &glass {
            res.push_str(&format!("/GsA{a} << /ca {:.3} >> ", *a as f64 / 255.0));
        }
        res.push_str(">> ");
    }
    if !pic_refs.is_empty() {
        res.push_str(&format!("/XObject << {pic_refs}>> "));
    }
    if !shadings.list.is_empty() {
        res.push_str("/Shading << ");
        for s in &shadings.list {
            res.push_str(s);
            res.push(' ');
        }
        res.push_str(">> ");
    }
    res.push_str(">>");
    objs.push(
        format!(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {pw:.2} {ph:.2}] /Contents 4 0 R /Resources {res} >>"
        )
        .into_bytes(),
    );
    let mut stream = format!(
        "<< /Length {} /Filter /FlateDecode >>\nstream\n",
        content.len()
    )
    .into_bytes();
    stream.extend_from_slice(&content);
    stream.extend_from_slice(b"\nendstream");
    objs.push(stream);
    objs.extend(pic_objs);
    let mut out: Vec<u8> = b"%PDF-1.5\n%\xE2\xE3\xCF\xD3\n".to_vec();
    let mut offsets = Vec::new();
    for (i, body) in objs.iter().enumerate() {
        offsets.push(out.len());
        out.extend_from_slice(format!("{} 0 obj\n", i + 1).as_bytes());
        out.extend_from_slice(body);
        out.extend_from_slice(b"\nendobj\n");
    }
    let xref = out.len();
    out.extend_from_slice(format!("xref\n0 {}\n0000000000 65535 f \n", objs.len() + 1).as_bytes());
    for off in offsets {
        out.extend_from_slice(format!("{off:010} 00000 n \n").as_bytes());
    }
    out.extend_from_slice(
        format!(
            "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n",
            objs.len() + 1
        )
        .as_bytes(),
    );
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_page_of_one_line_is_a_pdf() {
        let prims = vec![Prim {
            shape: Shape::Poly {
                pts: vec![[0.0, 0.0], [10.0, 5.0]],
                closed: false,
            },
            layer: 0,
            color: 0xFF0000,
            entity: 1,
            source: 1,
            bbox: [0.0, 0.0, 10.0, 5.0],
            dashing: None,
            alpha: 255,
        }];
        let o = PdfOptions {
            page: paper("A4"),
            margin: 28.0,
            dark: false,
            background: true,
            layer_visible: vec![],
            fonts: vec![],
            color: |_, rgb, _| rgb,
            pictures: Vec::new(),
        };
        let b = write(&prims, [0.0, 0.0, 10.0, 5.0], &o);
        assert!(b.starts_with(b"%PDF-1.5"));
        assert!(b.ends_with(b"%%EOF\n"));
        let s = String::from_utf8_lossy(&b);
        assert!(
            s.contains("/MediaBox [0 0 841.89 595.28]"),
            "landscape A4 for a wide drawing"
        );
        assert!(s.contains("startxref"));
    }

    /// A picture is an image XObject (object 5 on), named in the page's
    /// resources, and a see-through one has a soft mask too.
    #[test]
    fn a_picture_is_an_image_object_named_in_the_page() {
        use crate::picture::tests::test_picture;
        let opts = |pictures| PdfOptions {
            page: None,
            margin: 0.0,
            dark: false,
            background: false,
            layer_visible: vec![],
            fonts: vec![],
            color: |_, rgb, _| rgb,
            pictures,
        };
        let opaque = write(
            &[],
            [0.0, 0.0, 10.0, 10.0],
            &opts(vec![test_picture(2, 2, vec![255; 16])]),
        );
        let s = String::from_utf8_lossy(&opaque);
        assert!(s.contains("/XObject << /Im0 5 0 R >>"), "{s}");
        assert!(s.contains(
            "/Subtype /Image /Width 2 /Height 2 /BitsPerComponent 8 /ColorSpace /DeviceRGB"
        ));
        assert!(!s.contains("/SMask"));
        let mut rgba = vec![255; 16];
        rgba[3] = 0;
        let glass = write(
            &[],
            [0.0, 0.0, 10.0, 10.0],
            &opts(vec![test_picture(2, 2, rgba)]),
        );
        let s = String::from_utf8_lossy(&glass);
        assert!(s.contains("/SMask 6 0 R"), "{s}");
        assert!(s.contains("/ColorSpace /DeviceGray"));
    }
}
