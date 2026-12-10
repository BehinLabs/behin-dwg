//! Writing a drawing's view as SVG, PDF, GeoJSON or KML: the same code the
//! viewer's Export dialog and `behin-dwg export` run.

use crate::picture::Picture;
use crate::scene::{Affine, BACKGROUND, Document, FOREGROUND, FontSpec, Geometry, Prim};
use std::collections::HashSet;

/// The threads for builds that run while a window is in use (a view being
/// rebuilt, the CPU copy of it): half of the cores, so the UI thread and the
/// graphics driver are never starved by them.
pub fn background_pool() -> &'static rayon::ThreadPool {
    static POOL: std::sync::OnceLock<rayon::ThreadPool> = std::sync::OnceLock::new();
    POOL.get_or_init(|| {
        let n = (std::thread::available_parallelism().map_or(2, |n| n.get()) / 2).max(1);
        rayon::ThreadPoolBuilder::new()
            .num_threads(n)
            .thread_name(|i| format!("background-{i}"))
            .build()
            .expect("thread pool")
    })
}

/// The colour (0xRRGGBB) a drawing colour is shown in, on a dark or light
/// background; `fill` for areas, which are treated differently from lines.
pub fn screen_rgb(dark: bool, rgb: u32, fill: bool) -> u32 {
    let (r, g, b) = ((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8);
    let pack = |r: u8, g: u8, b: u8| ((r as u32) << 16) | ((g as u32) << 8) | b as u32;
    if rgb == FOREGROUND {
        return if dark { 0xFFFFFF } else { 0x000000 };
    }
    if rgb == BACKGROUND {
        return if dark {
            pack(20, 22, 26)
        } else {
            pack(250, 250, 248)
        };
    }
    // A dark area (a black tyre, a dark material) would vanish into the dark
    // background: lift it toward grey, the more the darker it is.
    if dark && fill {
        let luma = 0.299 * r as f32 + 0.587 * g as f32 + 0.114 * b as f32;
        if luma < 64.0 {
            let t = (64.0 - luma) / 64.0;
            let lift = |c: u8| (c as f32 * (1.0 - t) + 128.0 * t) as u8;
            return pack(lift(r), lift(g), lift(b));
        }
    }
    if !dark && !fill {
        let luma = 0.299 * r as f32 + 0.587 * g as f32 + 0.114 * b as f32;
        if luma > 190.0 {
            let k = 0.55;
            return pack(
                (r as f32 * k) as u8,
                (g as f32 * k) as u8,
                (b as f32 * k) as u8,
            );
        }
    }
    pack(r, g, b)
}

/// A layout seen from `angle` as lines and fills (no GPU surfaces), written
/// as an SVG, or as a PDF on `paper`; with the number of shapes. `None` if
/// nothing is drawn. With `group`, only those entities; `window` is the
/// part of the drawing to show (default: everything drawn).
#[allow(clippy::too_many_arguments)]
pub fn vector_export(
    doc: &Document,
    layout: usize,
    angle: (f64, f64),
    group: Option<&HashSet<u64>>,
    dark: bool,
    layer_visible: Vec<bool>,
    fonts: Vec<FontSpec>,
    paper: Option<&str>,
    window: Option<[f64; 4]>,
) -> Option<(Vec<u8>, usize)> {
    // The writers draw SHX text from its strokes.
    let g = background_pool()
        .install(|| doc.build_view(layout, &Affine::view(angle.0, angle.1), false, false, false))
        .expand_shx();
    let pictures = selected_pictures(&g, group);
    // The geometry is ours: its prims are kept by moving them, not copied.
    let prims: Vec<Prim> = g
        .prims
        .into_iter()
        .filter(|p| group.is_none_or(|gr| gr.contains(&p.entity) || gr.contains(&p.source)))
        .collect();
    let bounds = window.or_else(|| {
        prims
            .iter()
            .map(|p| p.bbox)
            .chain(pictures.iter().map(picture_box))
            .filter(|b| b.iter().all(|v| v.is_finite()))
            .reduce(|a, b| {
                [
                    a[0].min(b[0]),
                    a[1].min(b[1]),
                    a[2].max(b[2]),
                    a[3].max(b[3]),
                ]
            })
    })?;
    let n = prims.len();
    let bytes = match paper {
        None => crate::svg::write(
            &prims,
            bounds,
            &crate::svg::SvgOptions {
                width: 1600.0,
                dark,
                background: true,
                layer_visible,
                fonts,
                color: screen_rgb,
                pictures,
            },
        )
        .into_bytes(),
        Some(name) => crate::pdf::write(
            &prims,
            bounds,
            &crate::pdf::PdfOptions {
                page: crate::pdf::paper(name),
                margin: 28.0,
                dark,
                background: true,
                layer_visible,
                fonts,
                color: screen_rgb,
                pictures,
            },
        ),
    };
    Some((bytes, n))
}

/// The model of a document, seen from above, as GeoJSON text and its number
/// of features; with `group`, only those entities.
pub fn geojson_text(
    doc: &Document,
    group: Option<&HashSet<u64>>,
    opts: &crate::geojson::GeoOptions,
) -> Result<(String, usize), String> {
    let g = background_pool()
        .install(|| doc.build_view(0, &Affine::view(0.0, 90.0), false, false, false))
        .expand_shx();
    let prims: Vec<&Prim> = g
        .prims
        .iter()
        .filter(|p| group.is_none_or(|gr| gr.contains(&p.entity) || gr.contains(&p.source)))
        .collect();
    crate::geojson::write(&prims, opts)
}

/// The model of a document, seen from above, as KML text and its number of
/// placemarks; with `group`, only those entities.
pub fn kml_text(
    doc: &Document,
    group: Option<&HashSet<u64>>,
    opts: &crate::geojson::GeoOptions,
    name: &str,
) -> Result<(String, usize), String> {
    let g = background_pool()
        .install(|| doc.build_view(0, &Affine::view(0.0, 90.0), false, false, false))
        .expand_shx();
    let prims: Vec<&Prim> = g
        .prims
        .iter()
        .filter(|p| group.is_none_or(|gr| gr.contains(&p.entity) || gr.contains(&p.source)))
        .collect();
    crate::kml::write(&prims, opts, name)
}

/// A layout seen from `angle` as a PNG of `width` pixels, drawn by the
/// software renderer ([`crate::raster`]); `shaded` for lit surfaces. `None`
/// if nothing is drawn. With `group`, only those entities.
#[allow(clippy::too_many_arguments)]
pub fn png_export(
    doc: &Document,
    layout: usize,
    angle: (f64, f64),
    group: Option<&HashSet<u64>>,
    dark: bool,
    layer_visible: Vec<bool>,
    fonts: Vec<FontSpec>,
    width: usize,
    shaded: bool,
    window: Option<[f64; 4]>,
) -> Option<Vec<u8>> {
    let g = background_pool().install(|| {
        doc.build_view(
            layout,
            &Affine::view(angle.0, angle.1),
            shaded,
            false,
            false,
        )
    });
    let keep = |p: &Prim| group.is_none_or(|gr| gr.contains(&p.entity) || gr.contains(&p.source));
    let pictures = selected_pictures(&g, group);
    let bounds = window.or_else(|| {
        g.prims
            .iter()
            .filter(|p| keep(p))
            .map(|p| p.bbox)
            .chain(pictures.iter().map(picture_box))
            .filter(|b| b.iter().all(|v| v.is_finite()))
            .reduce(|a, b| {
                [
                    a[0].min(b[0]),
                    a[1].min(b[1]),
                    a[2].max(b[2]),
                    a[3].max(b[3]),
                ]
            })
    })?;
    let img = crate::raster::render(
        &g,
        bounds,
        &crate::raster::RasterOptions {
            width,
            margin: 12,
            dark,
            layer_visible,
            fonts,
            color: screen_rgb,
            pictures,
            underlay: Vec::new(),
            underlay_alpha: 255,
        },
        &keep,
    );
    crate::raster::png(&img).ok()
}

/// The pictures of a built view that a group (or all, with none) keeps.
fn selected_pictures(g: &Geometry, group: Option<&HashSet<u64>>) -> Vec<Picture> {
    g.pictures
        .iter()
        .filter(|p| group.is_none_or(|gr| gr.contains(&p.entity) || gr.contains(&p.source)))
        .cloned()
        .collect()
}

/// The box of a picture's corners.
fn picture_box(p: &Picture) -> [f64; 4] {
    p.corners
        .iter()
        .fold([f64::MAX, f64::MAX, f64::MIN, f64::MIN], |b, c| {
            [
                b[0].min(c[0]),
                b[1].min(c[1]),
                b[2].max(c[0]),
                b[3].max(c[1]),
            ]
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A vector export writes exactly the view's shapes of the group, as the
    /// writer gives them from a copy of those shapes.
    #[test]
    fn a_vector_export_writes_the_group_it_is_given() {
        let path =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/balloon_gores.dwg");
        let doc = Document::open(&path, &[], None).unwrap();
        let g = doc
            .build_view(0, &Affine::view(0.0, 90.0), false, false, false)
            .expand_shx();
        // The entity of the first shape; the drawing has others.
        let one = g.prims[0].entity;
        let group: HashSet<u64> = [one].into();
        let kept: Vec<Prim> = g
            .prims
            .iter()
            .filter(|p| p.entity == one || p.source == one)
            .cloned()
            .collect();
        assert!(
            !kept.is_empty() && kept.len() < g.prims.len(),
            "a proper part: {} of {}",
            kept.len(),
            g.prims.len()
        );
        let (svg, n) = vector_export(
            &doc,
            0,
            (0.0, 90.0),
            Some(&group),
            true,
            Vec::new(),
            doc.font_specs(),
            None,
            None,
        )
        .expect("written");
        assert_eq!(n, kept.len());
        let bounds = kept
            .iter()
            .map(|p| p.bbox)
            .reduce(|a, b| {
                [
                    a[0].min(b[0]),
                    a[1].min(b[1]),
                    a[2].max(b[2]),
                    a[3].max(b[3]),
                ]
            })
            .unwrap();
        let want = crate::svg::write(
            &kept,
            bounds,
            &crate::svg::SvgOptions {
                width: 1600.0,
                dark: true,
                background: true,
                layer_visible: Vec::new(),
                fonts: doc.font_specs(),
                color: screen_rgb,
                pictures: selected_pictures(&g, Some(&group)),
            },
        );
        assert!(svg == want.into_bytes(), "the SVGs differ");
        let (_, all) = vector_export(
            &doc,
            0,
            (0.0, 90.0),
            None,
            true,
            Vec::new(),
            doc.font_specs(),
            None,
            None,
        )
        .expect("written");
        assert_eq!(all, g.prims.len());
    }
}
