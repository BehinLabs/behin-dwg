//! `behin-dwg export`: a drawing's view as SVG, PDF, PNG, GeoJSON, KML or KMZ,
//! with the options of the viewer's Export dialog.

use std::collections::HashSet;
use std::path::Path;
use std::sync::Arc;

use behin_dwg_render::export::{geojson_text, kml_text, png_export, vector_export};
use behin_dwg_render::geojson::GeoOptions;
use behin_dwg_render::scene::Document;

pub const HELP: &str = include_str!("export_help.txt");

#[derive(Default)]
struct Opts {
    layout: Option<String>,
    angle: Option<(f64, f64)>,
    dark: bool,
    paper: Option<String>,
    layers: Option<Vec<String>>,
    select: Option<HashSet<u64>>,
    crs: String,
    to_crs: Option<String>,
    keep_crs: bool,
    scale: Option<f64>,
    no_polygons: bool,
    width: Option<usize>,
    wireframe: bool,
    all: bool,
}

pub fn run(args: &[String]) -> Result<(), String> {
    let mut o = Opts::default();
    let mut paths: Vec<&String> = Vec::new();
    let mut it = args.iter();
    while let Some(a) = it.next() {
        let mut value = |name: &str| it.next().cloned().ok_or(format!("{name} needs a value"));
        match a.as_str() {
            "--layout" => o.layout = Some(value("--layout")?),
            "--angle" => {
                let v = value("--angle")?;
                let n: Vec<f64> = v.split(',').filter_map(|t| t.trim().parse().ok()).collect();
                let [az, el] = n[..] else {
                    return Err(format!("--angle wants AZ,EL in degrees, not {v:?}"));
                };
                o.angle = Some((az, el));
            }
            "--dark" => o.dark = true,
            "--paper" => o.paper = Some(value("--paper")?),
            "--layers" => {
                o.layers = Some(
                    value("--layers")?
                        .split(',')
                        .map(|s| s.trim().to_string())
                        .collect(),
                )
            }
            "--select" => {
                let v = value("--select")?;
                let mut set = HashSet::new();
                for h in v.split(',') {
                    let h = h.trim().trim_start_matches("0x");
                    set.insert(
                        u64::from_str_radix(h, 16).map_err(|_| format!("bad handle {h:?}"))?,
                    );
                }
                o.select = Some(set);
            }
            "--crs" => o.crs = value("--crs")?,
            "--to-crs" => o.to_crs = Some(value("--to-crs")?),
            "--keep-crs" => o.keep_crs = true,
            "--scale" => {
                let v = value("--scale")?;
                o.scale = Some(v.parse().map_err(|_| format!("bad --scale {v:?}"))?);
            }
            "--no-polygons" => o.no_polygons = true,
            "--width" => {
                let v = value("--width")?;
                o.width = Some(v.parse().map_err(|_| format!("bad --width {v:?}"))?);
            }
            "--wireframe" => o.wireframe = true,
            "--view" => match value("--view")?.as_str() {
                "all" => o.all = true,
                "saved" => o.all = false,
                v => return Err(format!("--view is saved or all, not {v:?}")),
            },
            s if s.starts_with("--") => return Err(format!("unknown option {s}\n{HELP}")),
            _ => paths.push(a),
        }
    }
    let [input, output] = paths[..] else {
        return Err(format!("export wants an input and an output file\n{HELP}"));
    };
    let ext = Path::new(output)
        .extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    if matches!(ext.as_str(), "dwg" | "dxf") {
        return Err(format!(
            "{output}: DWG and DXF files are written by `behin-dwg convert`"
        ));
    }
    let geo = matches!(ext.as_str(), "geojson" | "json" | "kml" | "kmz");
    if !geo && !matches!(ext.as_str(), "svg" | "pdf" | "png") {
        return Err(format!(
            "{output}: cannot write {ext:?} (svg, pdf, png, geojson, kml, kmz)"
        ));
    }
    if matches!(ext.as_str(), "pdf" | "png") {
        // Text is drawn as glyph outlines, so the installed fonts are needed.
        behin_dwg_render::fonts::load_now();
    }
    let doc = Arc::new(Document::open(Path::new(input), &[], None)?);
    let visible: Vec<bool> = doc
        .layers
        .iter()
        .map(|l| match &o.layers {
            Some(names) => names.iter().any(|n| n.eq_ignore_ascii_case(&l.name)),
            None => l.on && !l.frozen,
        })
        .collect();
    if let Some(names) = &o.layers {
        for n in names {
            if !doc.layers.iter().any(|l| l.name.eq_ignore_ascii_case(n)) {
                return Err(format!("no layer named {n:?}"));
            }
        }
    }
    let layout = match &o.layout {
        None => 0,
        Some(s) => match s.parse::<usize>() {
            Ok(n) if n < doc.layouts.len() => n,
            _ => doc
                .layouts
                .iter()
                .position(|l| l.name.eq_ignore_ascii_case(s))
                .ok_or_else(|| {
                    let names: Vec<String> = doc.layouts.iter().map(|l| l.name.clone()).collect();
                    format!("no layout {s:?}; the drawing has: {}", names.join(", "))
                })?,
        },
    };
    let group = o.select.as_ref();
    // What the drawing shows when opened (its saved plan view), unless asked
    // for everything, a selection or another angle.
    let plan = o.angle.is_none_or(|a| a == (0.0, 90.0)) || layout != 0;
    let window = if o.all || group.is_some() || !plan || layout != 0 {
        None
    } else {
        doc.saved_window()
    };
    let (bytes, n, what) = match ext.as_str() {
        "png" => {
            let angle = if layout == 0 {
                o.angle.unwrap_or((0.0, 90.0))
            } else {
                (0.0, 90.0)
            };
            let b = png_export(
                &doc,
                layout,
                angle,
                group,
                o.dark,
                visible,
                doc.font_specs(),
                o.width.unwrap_or(1600),
                !o.wireframe,
                window,
            )
            .ok_or("nothing to draw")?;
            (b, 1, "image")
        }
        "svg" | "pdf" => {
            let pdf = ext == "pdf";
            let angle = if layout == 0 {
                o.angle.unwrap_or((0.0, 90.0))
            } else {
                (0.0, 90.0)
            };
            let paper = pdf.then(|| o.paper.as_deref().unwrap_or("A3"));
            if let Some(p) = paper
                && !["fit", "a4", "a3", "a2", "a1", "a0", "letter"]
                    .contains(&p.to_ascii_lowercase().as_str())
            {
                return Err(format!(
                    "unknown paper {p:?}: A4, A3, A2, A1, A0, Letter or Fit"
                ));
            }
            let (b, n) = vector_export(
                &doc,
                layout,
                angle,
                group,
                o.dark,
                visible,
                doc.font_specs(),
                paper,
                window,
            )
            .ok_or("nothing to draw")?;
            (b, n, "shapes")
        }
        _ => {
            let d2 = doc.clone();
            let opts = GeoOptions {
                source: o.crs.clone(),
                target: (!o.keep_crs)
                    .then(|| o.to_crs.clone().unwrap_or_else(|| "EPSG:4326".into())),
                scale: o.scale.unwrap_or(1.0),
                polygons: !o.no_polygons,
                layer_names: doc.layers.iter().map(|l| l.name.clone()).collect(),
                layer_visible: visible,
                type_of: Box::new(move |h| {
                    d2.object(h).map_or(String::new(), |x| x.type_name.clone())
                }),
            };
            if opts.source.trim().is_empty() {
                return Err(
                    "GeoJSON/KML need the drawing's coordinate system: --crs EPSG:32639".into(),
                );
            }
            let kml = matches!(ext.as_str(), "kml" | "kmz");
            let name = Path::new(input)
                .file_stem()
                .map_or("drawing".into(), |s| s.to_string_lossy().into_owned());
            if kml {
                let (t, n) = kml_text(&doc, group, &opts, &name)?;
                let b = if ext == "kmz" {
                    behin_dwg_render::kml::kmz(t.as_bytes())
                } else {
                    t.into_bytes()
                };
                (b, n, "placemarks")
            } else {
                let (t, n) = geojson_text(&doc, group, &opts)?;
                (t.into_bytes(), n, "features")
            }
        }
    };
    std::fs::write(output, &bytes).map_err(|e| format!("{output}: {e}"))?;
    eprintln!("{output}: {n} {what}, {} bytes", bytes.len());
    Ok(())
}

/// `render <input> [output.png] [options]`: `export` to a PNG; the output
/// defaults to the input's name with `.png`.
pub fn render(args: &[String]) -> Result<(), String> {
    // The positional arguments are the ones that are not options or their values.
    let takes_value = [
        "--layout", "--angle", "--paper", "--layers", "--select", "--crs", "--to-crs", "--scale",
        "--view", "--width",
    ];
    let mut positional = Vec::new();
    let mut skip = false;
    for a in args {
        if skip {
            skip = false;
        } else if takes_value.contains(&a.as_str()) {
            skip = true;
        } else if !a.starts_with("--") {
            positional.push(a.clone());
        }
    }
    let mut args = args.to_vec();
    match positional.as_slice() {
        [input] => {
            let out = Path::new(input).with_extension("png");
            args.push(out.to_string_lossy().into_owned());
        }
        [_, out] if out.to_ascii_lowercase().ends_with(".png") => {}
        _ => {
            return Err(
                "render wants an input file and optionally an output ending in .png".into(),
            );
        }
    }
    run(&args)
}
