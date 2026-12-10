//! Text in an SHX stroke font, as the lines that draw it.
//!
//! A view built with [`crate::scene::Document::set_lazy_shx`] keeps such a
//! text as one [`Shape::Text`] and carries the fonts in [`Geometry::shx`]; the
//! strokes are made only when the text is drawn ([`ShxFonts::strokes`]). A
//! drawing with tens of thousands of labels in a stroke font otherwise holds
//! millions of stroke primitives, gigabytes, whether they are in view or not.

use std::sync::Arc;

use crate::scene::{Geometry, P, Prim, Shape, TextShape, TextStyle};
use crate::shx::ShxFont;

/// The SHX fonts of a view, by font id ([`TextStyle::font`]); `None` for a
/// font that is not an SHX font (or was not found). Cheap to clone.
#[derive(Clone, Default)]
pub struct ShxFonts(Arc<Vec<Option<Arc<ShxFont>>>>);

impl ShxFonts {
    /// Wraps the fonts, indexed by font id (`None`: not an SHX font).
    pub fn new(by_id: Vec<Option<Arc<ShxFont>>>) -> ShxFonts {
        ShxFonts(Arc::new(by_id))
    }

    /// Whether no font id has an SHX font.
    pub fn is_empty(&self) -> bool {
        self.0.iter().all(Option::is_none)
    }

    /// The SHX font of a font id, or `None` when it has none.
    pub fn get(&self, font: u16) -> Option<&Arc<ShxFont>> {
        self.0.get(font as usize).and_then(Option::as_ref)
    }

    /// The strokes of `t` in drawing units, if every run of it is in an SHX
    /// font of this table (the rule the eager build follows: a text with
    /// any run in another font is drawn as text).
    pub fn strokes(&self, t: &TextShape) -> Option<Vec<Vec<P>>> {
        let runs: Vec<(&str, f64, TextStyle)> =
            std::iter::once((t.text.as_str(), t.height, t.style))
                .chain(t.extra.iter().map(|r| (r.text.as_str(), r.height, r.style)))
                .collect();
        let fonts = runs
            .iter()
            .map(|(_, _, st)| self.get(st.font).map(Arc::as_ref))
            .collect::<Option<Vec<&ShxFont>>>()?;
        Some(strokes(
            &runs,
            &fonts,
            t.pos,
            t.height,
            t.rotation,
            (t.h, t.v),
            t.style,
        ))
    }
}

/// The strokes of the runs (`text`, height, style) in `fonts` (one per run),
/// the first starting at `pos` and turned by `rot`; `height` is the first
/// run's, `align` horizontal (0 left, 1 centre, 2 right) and vertical (see
/// [`TextShape::v`]), `style` the first run's (its mirroring applies to the
/// whole text).
pub(crate) fn strokes(
    runs: &[(&str, f64, TextStyle)],
    fonts: &[&ShxFont],
    pos: P,
    height: f64,
    rot: f64,
    align: (u8, u8),
    style: TextStyle,
) -> Vec<Vec<P>> {
    let Some(first) = fonts.first() else {
        return Vec::new();
    };
    // Local coordinates: x along the text from its start, y up from the
    // baseline, in drawing units.
    let mut local: Vec<Vec<P>> = Vec::new();
    let mut x = 0.0;
    for ((text, h, st), font) in runs.iter().zip(fonts) {
        let sc = h / font.above;
        let wf = if st.width > 0.0 { st.width } else { 1.0 };
        let shear = st.oblique.tan();
        let shear = if shear.is_finite() { shear } else { 0.0 };
        for ch in text.chars() {
            let Some(code) = shx_code(font, ch) else {
                continue;
            };
            let Some(g) = font.glyph_shared(code) else {
                continue;
            };
            for s in &g.strokes {
                local.push(
                    s.iter()
                        .map(|p| {
                            let y = p[1] * sc;
                            [x + p[0] * sc * wf + y * shear, y]
                        })
                        .collect(),
                );
            }
            x += g.end[0] * sc * wf;
        }
    }
    let width = x;
    let cap = height;
    let below = first.below / first.above * cap;
    let fx = [0.0, 0.5, 1.0][align.0.min(2) as usize];
    // Backward text runs the other way: its start is at the insertion
    // point and it extends to the left of it (mirrored glyphs, last
    // character leftmost), so "right" means the far end, to the left.
    let backward = style.backward;
    let dx = if backward { fx * width } else { -fx * width };
    let dy = match align.1 {
        0 => 0.0,
        1 => -cap / 2.0,
        2 => -cap,
        _ => below,
    };
    let upside = style.upside_down;
    let (sn, cs) = rot.sin_cos();
    local
        .into_iter()
        .map(|s| {
            s.into_iter()
                .map(|[px, py]| {
                    let px = if backward { -px } else { px };
                    let py = if upside { cap - py } else { py };
                    let (lx, ly) = (px + dx, py + dy);
                    [pos[0] + lx * cs - ly * sn, pos[1] + lx * sn + ly * cs]
                })
                .collect()
        })
        .filter(|s: &Vec<P>| s.len() >= 2)
        .collect()
}

/// The code of `ch` in an SHX font: its Unicode value in a Unicode font,
/// else its byte in the Windows code page that has it.
pub(crate) fn shx_code(font: &ShxFont, ch: char) -> Option<u16> {
    let u = ch as u32;
    if font.is_unicode() {
        return u16::try_from(u).ok();
    }
    if u < 0x80 {
        return Some(u as u16);
    }
    let s = ch.to_string();
    for enc in [encoding_rs::WINDOWS_1252, encoding_rs::WINDOWS_1256] {
        let (b, _, bad) = enc.encode(&s);
        if !bad && b.len() == 1 {
            return Some(u16::from(b[0]));
        }
    }
    None
}

/// The box of a set of strokes; `None` if there are no points.
pub(crate) fn strokes_bbox(strokes: &[Vec<P>]) -> Option<[f64; 4]> {
    let mut pts = strokes.iter().flatten();
    let first = pts.next()?;
    Some(pts.fold([first[0], first[1], first[0], first[1]], |b, p| {
        [
            b[0].min(p[0]),
            b[1].min(p[1]),
            b[2].max(p[0]),
            b[3].max(p[1]),
        ]
    }))
}

impl Geometry {
    /// This view with every text that [`Geometry::shx`] draws as strokes
    /// made into those strokes (one open polyline each, in the text's
    /// colour, layer and entity), as a view built without
    /// [`crate::scene::Document::set_lazy_shx`] has them: for writers that
    /// cannot draw SHX text themselves (SVG, PDF, GeoJSON, KML). A view
    /// without lazy SHX text is returned as it is.
    pub fn expand_shx(mut self) -> Geometry {
        if self.shx.is_empty() {
            return self;
        }
        let shx = std::mem::take(&mut self.shx);
        let tail = self.prims.split_off(self.tri_start.min(self.prims.len()));
        let flat = std::mem::take(&mut self.prims);
        let mut prims = Vec::with_capacity(flat.len() + tail.len());
        // Where each primitive went (the heights are kept by index).
        let mut moved = Vec::with_capacity(flat.len() + tail.len());
        for p in flat {
            moved.push(prims.len());
            let strokes = match &p.shape {
                Shape::Text(t) => shx.strokes(t),
                _ => None,
            };
            let Some(strokes) = strokes else {
                prims.push(p);
                continue;
            };
            for pts in strokes {
                let bbox = strokes_bbox(std::slice::from_ref(&pts)).unwrap_or(p.bbox);
                prims.push(Prim {
                    shape: Shape::Poly { pts, closed: false },
                    layer: p.layer,
                    color: p.color,
                    entity: p.entity,
                    source: p.source,
                    bbox,
                    dashing: p.dashing.clone(),
                    alpha: p.alpha,
                });
            }
        }
        self.tri_start = prims.len();
        for p in tail {
            moved.push(prims.len());
            prims.push(p);
        }
        self.prims = prims;
        for (i, _) in &mut self.heights {
            if let Some(&to) = moved.get(*i) {
                *i = to;
            }
        }
        // The recording is of the primitives as they were.
        self.turn = None;
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::raster::{OverlayFonts, RasterOptions, render, render_overlay_selected};
    use crate::scene::{Affine, Document};

    /// A shapes-1.0 SHX file with "A" (an L-shaped stroke) and "B" (a
    /// three-sided hook), 10 units above the baseline and 4 below.
    fn font_file() -> Vec<u8> {
        let shapes: [(u16, &str, Vec<u8>); 2] = [
            (65, "A", vec![0x30, 0x24, 2, 0x10]),
            (66, "B", vec![0x20, 0x24, 0x28, 2, 0x30]),
        ];
        let mut out = b"AutoCAD-86 shapes 1.0\r\n\x1a".to_vec();
        let mut all: Vec<(u16, Vec<u8>)> = vec![(0, {
            let mut v = b"font\0".to_vec();
            v.extend([10, 4, 0, 0]);
            v
        })];
        for (n, name, cmds) in shapes {
            let mut v = name.as_bytes().to_vec();
            v.push(0);
            v.extend(cmds);
            v.push(0);
            all.push((n, v));
        }
        out.extend(0u16.to_le_bytes());
        out.extend(255u16.to_le_bytes());
        out.extend((all.len() as u16).to_le_bytes());
        for (n, v) in &all {
            out.extend(n.to_le_bytes());
            out.extend((v.len() as u16).to_le_bytes());
        }
        for (_, v) in &all {
            out.extend(v);
        }
        out
    }

    fn text(handle: &str, owner: &str, x: f64, y: f64, h: f64, deg: f64, s: &str) -> String {
        format!(
            "0\nTEXT\n5\n{handle}\n330\n{owner}\n100\nAcDbEntity\n8\n0\n100\nAcDbText\n\
             10\n{x}\n20\n{y}\n30\n0\n40\n{h}\n1\n{s}\n50\n{deg}\n7\nTST\n100\nAcDbText\n"
        )
    }

    /// Two texts in the SHX font in model space, and the same text in a
    /// block inserted mirrored (x scale -1).
    fn drawing(lazy: bool) -> Fixture {
        static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "behin-dwg-render-shx-{}-{n}-{}",
            std::process::id(),
            lazy as u8
        ));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("tst.shx"), font_file()).unwrap();
        let model = format!(
            "{}{}0\nINSERT\n5\nA5\n330\n81\n100\nAcDbEntity\n8\n0\n100\nAcDbBlockReference\n\
             2\nMB\n10\n50\n20\n50\n30\n0\n41\n-1\n42\n1\n43\n1\n",
            text("A0", "81", 0.0, 0.0, 2.5, 0.0, "ABBA"),
            text("A1", "81", 20.0, 5.0, 4.0, 30.0, "BAB"),
        );
        let dxf = format!(
            "0\nSECTION\n2\nHEADER\n9\n$ACADVER\n1\nAC1015\n0\nENDSEC\n\
             0\nSECTION\n2\nTABLES\n\
             0\nTABLE\n2\nSTYLE\n5\n3\n100\nAcDbSymbolTable\n70\n1\n\
             0\nSTYLE\n5\n30\n100\nAcDbSymbolTableRecord\n100\nAcDbTextStyleTableRecord\n\
             2\nTST\n70\n0\n40\n0\n41\n1\n50\n0\n71\n0\n42\n2.5\n3\ntst.shx\n4\n\n\
             0\nENDTAB\n\
             0\nTABLE\n2\nBLOCK_RECORD\n5\n1\n100\nAcDbSymbolTable\n70\n2\n\
             0\nBLOCK_RECORD\n5\n81\n100\nAcDbSymbolTableRecord\n100\nAcDbBlockTableRecord\n2\n*Model_Space\n\
             0\nBLOCK_RECORD\n5\n82\n100\nAcDbSymbolTableRecord\n100\nAcDbBlockTableRecord\n2\nMB\n\
             0\nENDTAB\n0\nENDSEC\n\
             0\nSECTION\n2\nBLOCKS\n\
             0\nBLOCK\n5\n92\n330\n82\n8\n0\n2\nMB\n70\n0\n10\n0\n20\n0\n30\n0\n\
             {}0\nENDBLK\n5\n94\n330\n82\n8\n0\n0\nENDSEC\n\
             0\nSECTION\n2\nENTITIES\n{model}0\nENDSEC\n0\nEOF\n",
            text("93", "82", 0.0, 0.0, 3.0, 0.0, "AB"),
        );
        let path = dir.join("shx.dxf");
        std::fs::write(&path, dxf).unwrap();
        let d = Document::open(&path, std::slice::from_ref(&dir), None).unwrap();
        d.set_lazy_shx(lazy);
        Fixture { doc: d, dir }
    }

    /// A drawing and its folder, removed with it (the font is read from
    /// there on first use).
    struct Fixture {
        doc: Document,
        dir: std::path::PathBuf,
    }

    impl std::ops::Deref for Fixture {
        type Target = Document;
        fn deref(&self) -> &Document {
            &self.doc
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    fn plan(d: &Document) -> Geometry {
        d.build_view(0, &Affine::view(0.0, 90.0), false, false, false)
    }

    fn texts(g: &Geometry) -> usize {
        g.prims
            .iter()
            .filter(|p| matches!(p.shape, Shape::Text(_)))
            .count()
    }

    fn options() -> RasterOptions {
        RasterOptions {
            width: 300,
            margin: 0,
            dark: true,
            layer_visible: Vec::new(),
            fonts: Vec::new(),
            color: crate::export::screen_rgb,
            pictures: Vec::new(),
            underlay: Vec::new(),
            underlay_alpha: 255,
        }
    }

    const BOUNDS: [f64; 4] = [-40.0, -20.0, 60.0, 80.0];

    #[test]
    fn eager_views_stroke_every_text_and_carry_no_fonts() {
        let g = plan(&drawing(false));
        assert!(g.shx.is_empty());
        assert_eq!(texts(&g), 0, "the SHX texts are strokes");
        // ABBA, BAB and the mirrored AB: a stroke a letter.
        assert_eq!(g.prims.len(), 9);
    }

    #[test]
    fn lazy_views_keep_moved_texts_whole_and_stroke_mirrored_ones() {
        let (eager, lazy) = (plan(&drawing(false)), plan(&drawing(true)));
        assert!(!lazy.shx.is_empty());
        assert_eq!(texts(&lazy), 2, "the two model texts, not the mirrored one");
        let mirrored = |g: &Geometry| {
            g.prims
                .iter()
                .filter(|p| p.entity == 0xA5 && matches!(p.shape, Shape::Poly { .. }))
                .count()
        };
        assert!(mirrored(&lazy) > 0);
        assert_eq!(mirrored(&lazy), mirrored(&eager));
        assert!(lazy.prims.len() < eager.prims.len());
        // The box of a whole text is that of its strokes.
        for h in [0xA0u64, 0xA1] {
            let eb = eager.bounds_matching(|p| p.entity == h).unwrap();
            let lb = lazy.bounds_matching(|p| p.entity == h).unwrap();
            for k in 0..4 {
                assert!((eb[k] - lb[k]).abs() < 1e-9, "{h:X}: {eb:?} {lb:?}");
            }
        }
        assert_eq!(
            lazy.bounds.map(|b| b.map(|v| (v * 1e6).round())),
            eager.bounds.map(|b| b.map(|v| (v * 1e6).round()))
        );
    }

    #[test]
    fn expanding_a_lazy_view_gives_the_eager_strokes() {
        let (eager, lazy) = (plan(&drawing(false)), plan(&drawing(true)).expand_shx());
        assert!(lazy.shx.is_empty());
        assert_eq!(lazy.prims.len(), eager.prims.len());
        assert_eq!(lazy.tri_start, eager.tri_start);
        for (a, b) in lazy.prims.iter().zip(&eager.prims) {
            assert_eq!(
                (a.entity, a.source, a.layer, a.color),
                (b.entity, b.source, b.layer, b.color)
            );
            let (
                Shape::Poly {
                    pts: pa,
                    closed: ca,
                },
                Shape::Poly {
                    pts: pb,
                    closed: cb,
                },
            ) = (&a.shape, &b.shape)
            else {
                panic!("not both polylines: {:?} {:?}", a.shape, b.shape);
            };
            assert_eq!((pa.len(), ca), (pb.len(), cb));
            for (p, q) in pa.iter().zip(pb) {
                assert!(
                    (p[0] - q[0]).abs() < 1e-9 && (p[1] - q[1]).abs() < 1e-9,
                    "{p:?} {q:?}"
                );
            }
        }
    }

    /// The GPU's build of the model goes through a recording made from
    /// oblique views (`turn`): its texts are kept whole all the same, with
    /// the boxes and strokes of the eager build.
    #[test]
    fn the_gpu_build_keeps_texts_whole_too() {
        let gpu = |d: &Document| d.build_view(0, &Affine::view(0.0, 90.0), false, false, true);
        let (eager, lazy) = (gpu(&drawing(false)), gpu(&drawing(true)));
        assert!(eager.turn.is_some(), "built from the recording");
        assert_eq!(texts(&eager), 0);
        assert_eq!(texts(&lazy), 2);
        let round = |b: Option<[f64; 4]>| b.map(|b| b.map(|v| (v * 1e6).round()));
        assert_eq!(round(lazy.bounds), round(eager.bounds));
        for h in [0xA0u64, 0xA1] {
            assert_eq!(
                round(lazy.bounds_matching(|p| p.entity == h)),
                round(eager.bounds_matching(|p| p.entity == h)),
                "{h:X}"
            );
        }
        let lazy = lazy.expand_shx();
        assert_eq!(lazy.prims.len(), eager.prims.len());
        for (a, b) in lazy.prims.iter().zip(&eager.prims) {
            let (Shape::Poly { pts: pa, .. }, Shape::Poly { pts: pb, .. }) = (&a.shape, &b.shape)
            else {
                panic!("not both polylines");
            };
            for (p, q) in pa.iter().zip(pb) {
                assert!(
                    (p[0] - q[0]).abs() < 1e-6 && (p[1] - q[1]).abs() < 1e-6,
                    "{p:?} {q:?}"
                );
            }
        }
    }

    #[test]
    fn expanding_a_view_without_lazy_text_changes_nothing() {
        let eager = plan(&drawing(false));
        let n = eager.prims.len();
        assert_eq!(eager.expand_shx().prims.len(), n);
    }

    #[test]
    fn a_lazy_view_draws_the_same_picture() {
        let (eager, lazy) = (plan(&drawing(false)), plan(&drawing(true)));
        let a = render(&eager, BOUNDS, &options(), &|_| true);
        let b = render(&lazy, BOUNDS, &options(), &|_| true);
        assert_eq!((a.width, a.height), (b.width, b.height));
        assert!(a.rgb.iter().any(|&c| c > 100), "something is drawn");
        assert!(a.rgb == b.rgb, "the pictures differ");
    }

    #[test]
    fn the_overlay_strokes_lazy_text_given_its_fonts() {
        let (eager, lazy) = (plan(&drawing(false)), plan(&drawing(true)));
        let overlay = |g: &Geometry, fonts: &mut OverlayFonts| {
            let ids: Vec<u32> = (0..g.prims.len() as u32).collect();
            render_overlay_selected(
                &g.prims,
                &ids,
                [10.0, 30.0],
                0.25,
                0.0,
                400,
                400,
                &options(),
                1.0,
                fonts,
                None,
            )
        };
        let a = overlay(&eager, &mut OverlayFonts::new());
        let mut fonts = OverlayFonts::new();
        fonts.set_shx(lazy.shx.clone());
        let b = overlay(&lazy, &mut fonts);
        assert!(a.rgba.iter().any(|&c| c > 0), "something is drawn");
        assert!(a.rgba == b.rgba, "the overlays differ");
    }

    #[test]
    fn writers_get_the_strokes_of_a_lazy_view() {
        let export = |d: &Document| {
            crate::export::vector_export(
                d,
                0,
                (0.0, 90.0),
                None,
                true,
                Vec::new(),
                d.font_specs(),
                None,
                None,
            )
            .expect("written")
        };
        let (eager, lazy) = (export(&drawing(false)), export(&drawing(true)));
        assert_eq!(eager.1, lazy.1, "shape counts");
        assert!(eager.0 == lazy.0, "the SVGs differ");
    }
}
