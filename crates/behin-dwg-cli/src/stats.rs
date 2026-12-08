//! `behin-dwg stats`: how long each stage of showing a drawing takes, and what
//! it is made of.

use std::collections::BTreeMap;
use std::path::Path;
use std::time::Instant;

use behin_dwg_render::scene::{Affine, Document};

pub const HELP: &str = include_str!("stats_help.txt");

pub fn run(args: &[String]) -> Result<(), String> {
    let mut path = None;
    let mut top = 10usize;
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--top" => {
                let v = it.next().ok_or("--top needs a value")?;
                top = v.parse().map_err(|_| format!("bad --top {v:?}"))?;
            }
            s if s.starts_with("--") => return Err(format!("unknown option {s}\n{HELP}")),
            p => path = Some(p),
        }
    }
    let path = path.ok_or_else(|| format!("stats wants a file\n{HELP}"))?;
    let t = Instant::now();
    let doc = Document::open(Path::new(path), &[], None)?;
    let t_open = t.elapsed();
    println!("open (decode + tables + fonts)  {t_open:>10.2?}");
    let by_type = {
        let mut m: BTreeMap<&str, usize> = BTreeMap::new();
        for o in &doc.drawing.objects {
            *m.entry(o.type_name.as_str()).or_default() += 1;
        }
        let mut v: Vec<_> = m.into_iter().collect();
        v.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(b.0)));
        v
    };
    println!(
        "{} objects, {} layers, {} layouts, version {:?}",
        doc.drawing.objects.len(),
        doc.layers.len(),
        doc.layouts.len(),
        doc.drawing.version
    );
    let start = doc.default_layout();
    let t = Instant::now();
    let geom = doc.build(start);
    let t_build = t.elapsed();
    println!(
        "build layout {:<14}        {t_build:>10.2?}   {} primitives",
        format!(
            "\"{}\"",
            doc.layouts.get(start).map_or("?", |l| l.name.as_str())
        ),
        geom.primitive_count()
    );
    if geom.is_3d() && start == 0 {
        let angle = doc.default_view_angle().unwrap_or((0.0, 90.0));
        let t = Instant::now();
        let g = doc.build_view(start, &Affine::view(angle.0, angle.1), true, false, true);
        let t_shaded = t.elapsed();
        let (tris, lines) = g
            .world
            .as_ref()
            .map_or((0, 0), |w| (w.scene.tris.len(), w.scene.lines.len()));
        println!(
            "build shaded (GPU path)         {t_shaded:>10.2?}   {tris} triangles, {lines} lines, {} other primitives",
            g.prims.len()
        );
        let unprobed =
            behin_dwg_render::shade::UNPROBED_FACES.load(std::sync::atomic::Ordering::Relaxed);
        if unprobed > 0 {
            println!(
                "faces whose fill polarity could not be probed: {unprobed} (drawn by the even-odd rule)"
            );
        }
        // Turning the view: the surfaces are cached, the rest is walked again.
        let t = Instant::now();
        let g2 = doc.build_view(
            start,
            &Affine::view(angle.0 + 20.0, (angle.1 - 15.0).max(5.0)),
            true,
            false,
            true,
        );
        println!(
            "build shaded, another angle     {:>10.2?}   {} other primitives",
            t.elapsed(),
            g2.prims.len()
        );
        // The heaviest solids.
        let mut heavy: Vec<(usize, u64, String)> = Vec::new();
        for o in &doc.drawing.objects {
            if behin_dwg::acis::is_modeller_type(&o.type_name) {
                // The count the build kept: the triangles themselves may be
                // past the cache's cap, and making them again doubled the
                // run on a big model.
                heavy.push((doc.solid_tri_count(o), o.handle.value, o.type_name.clone()));
            }
        }
        heavy.retain(|h| h.0 > 0);
        heavy.sort_by_key(|h| std::cmp::Reverse(h.0));
        if !heavy.is_empty() {
            println!("\nheaviest solids (triangles, cached after the build above):");
            for (n, h, ty) in heavy.iter().take(top) {
                println!("  {h:>8X}  {ty:<10} {n:>9}");
            }
        }
    } else {
        println!("(2D: no shaded build)");
    }
    println!("\nobjects by type:");
    for (ty, n) in by_type.iter().take(top.max(10)) {
        println!("  {ty:<28} {n}");
    }
    let (mut e, mut w, mut i) = (0, 0, 0);
    for d in &geom.diagnostics {
        use behin_dwg_render::scene::Severity;
        match d.severity {
            Severity::Error => e += 1,
            Severity::Warning => w += 1,
            _ => i += 1,
        }
    }
    println!("\ndiagnostics: {e} errors, {w} warnings, {i} info");
    Ok(())
}
