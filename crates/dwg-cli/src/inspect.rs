//! `dwgdump find`, `refs` and `hatch`: looking up objects by what they are,
//! what they point to, and how a hatch is built.

use std::collections::HashMap;

use dwg::Drawing;
use dwg::objects::{Common, Object, ObjectData};

pub const HELP: &str = include_str!("inspect_help.txt");

fn parse_handle(h: &str) -> Result<u64, String> {
    u64::from_str_radix(h.trim_start_matches("0x"), 16).map_err(|_| format!("bad handle {h:?}"))
}

/// Layer names by handle.
fn layer_names(d: &Drawing) -> HashMap<u64, String> {
    d.objects
        .iter()
        .filter_map(|o| match &o.data {
            ObjectData::Layer(l) => Some((o.handle.value, l.entry.name.clone())),
            _ => None,
        })
        .collect()
}

fn layer_of(o: &Object) -> Option<u64> {
    match &o.common {
        Common::Entity(e) => Some(e.layer.value),
        _ => None,
    }
}

/// A one-line label for an object: handle, type and its name when it has one.
fn label(d: &Drawing, h: u64) -> String {
    match d.object(dwg::bits::Handle(h)) {
        Some(o) => {
            let name = match &o.data {
                ObjectData::Layer(l) => format!(" \"{}\"", l.entry.name),
                _ => String::new(),
            };
            format!("{h:X} {}{name}", o.type_name)
        }
        None => format!("{h:X} (no such object)"),
    }
}

/// The handles an object refers to, with what each is for.
fn pointers(o: &Object) -> Vec<(&'static str, u64)> {
    let mut v = Vec::new();
    match &o.common {
        Common::Entity(e) => {
            if let Some(h) = e.owner {
                v.push(("owner", h.value));
            }
            v.extend(e.reactors.iter().map(|h| ("reactor", h.value)));
            if let Some(h) = e.xdictionary {
                v.push(("xdictionary", h.value));
            }
            v.push(("layer", e.layer.value));
            if let Some(h) = e.ltype {
                v.push(("linetype", h.value));
            }
            if let Some(h) = e.material {
                v.push(("material", h.value));
            }
            if let Some(h) = e.plotstyle {
                v.push(("plotstyle", h.value));
            }
            if let Some(h) = e.color_book {
                v.push(("colour book", h.value));
            }
        }
        Common::Object(c) => {
            v.push(("owner", c.owner.value));
            v.extend(c.reactors.iter().map(|h| ("reactor", h.value)));
            if let Some(h) = c.xdictionary {
                v.push(("xdictionary", h.value));
            }
        }
        Common::Unresolved => {}
    }
    v.retain(|&(_, h)| h != 0);
    v
}

/// `refs <file> <handle>`: what the object points to and what points to it.
pub fn refs(args: &[String]) -> Result<(), String> {
    let [path, handle] = args else {
        return Err(format!("refs wants a file and a handle\n{HELP}"));
    };
    let want = parse_handle(handle)?;
    let d = Drawing::open(path).map_err(|e| format!("{path}: {e}"))?;
    let o = d
        .object(dwg::bits::Handle(want))
        .ok_or_else(|| format!("no object {want:X}"))?;
    println!("{}", label(&d, want));
    let apps: Vec<String> = o.eed.iter().map(|e| label(&d, e.app.value)).collect();
    println!("points to:");
    for (what, h) in pointers(o) {
        println!("  {what:12} {}", label(&d, h));
    }
    if !apps.is_empty() {
        println!("extended data from:");
        for a in apps {
            println!("  {a}");
        }
    }
    // The chain of owners up to the top.
    let mut chain = vec![want];
    let mut at = o;
    while let Some(h) = at.common.owner().map(|h| h.value) {
        if h == 0 || chain.contains(&h) || chain.len() > 16 {
            break;
        }
        chain.push(h);
        match d.object(dwg::bits::Handle(h)) {
            Some(n) => at = n,
            None => break,
        }
    }
    if chain.len() > 1 {
        let names: Vec<String> = chain[1..].iter().map(|&h| label(&d, h)).collect();
        println!("owned by: {}", names.join(" <- "));
    }
    println!("pointed to by:");
    let mut n = 0;
    for x in &d.objects {
        for (what, h) in pointers(x) {
            if h == want && x.handle.value != want {
                println!("  {what:12} {}", label(&d, x.handle.value));
                n += 1;
            }
        }
        if let ObjectData::Hatch(hh) = &x.data
            && hh.boundary_handles.iter().any(|b| b.value == want)
        {
            println!("  {:12} {}", "boundary", label(&d, x.handle.value));
            n += 1;
        }
    }
    if n == 0 {
        println!("  (nothing)");
    }
    Ok(())
}

/// `find <file> [--type T] [--layer L] [--text S] [--near x,y,r]`.
pub fn find(args: &[String]) -> Result<(), String> {
    let (mut path, mut ty, mut layer, mut text, mut near) = (None, None, None, None, None);
    let mut it = args.iter();
    while let Some(a) = it.next() {
        let mut value = |n: &str| it.next().cloned().ok_or(format!("{n} needs a value"));
        match a.as_str() {
            "--type" => ty = Some(value("--type")?.to_ascii_uppercase()),
            "--layer" => layer = Some(value("--layer")?),
            "--text" => text = Some(value("--text")?.to_lowercase()),
            "--near" => {
                let v = value("--near")?;
                let n: Vec<f64> = v.split(',').filter_map(|t| t.trim().parse().ok()).collect();
                let [x, y, r] = n[..] else {
                    return Err(format!("--near wants X,Y,RADIUS, not {v:?}"));
                };
                near = Some((x, y, r));
            }
            s if s.starts_with("--") => return Err(format!("unknown option {s}\n{HELP}")),
            p => path = Some(p.to_string()),
        }
    }
    let path = path.ok_or_else(|| format!("find wants a file\n{HELP}"))?;
    let d = Drawing::open(&path).map_err(|e| format!("{path}: {e}"))?;
    let names = layer_names(&d);
    if let Some(l) = &layer
        && !names.values().any(|n| n.eq_ignore_ascii_case(l))
    {
        return Err(format!("no layer named {l:?}"));
    }
    // Entities near a point: their boxes in the plan view of the model.
    let near_set: Option<std::collections::HashSet<u64>> = match near {
        None => None,
        Some((x, y, r)) => {
            let doc = dwg_render::scene::Document::open(std::path::Path::new(&path), &[], None)?;
            let g = doc.build_view(
                0,
                &dwg_render::scene::Affine::view(0.0, 90.0),
                false,
                false,
                false,
            );
            Some(
                g.prims
                    .iter()
                    .filter(|p| {
                        let b = p.bbox;
                        b.iter().all(|v| v.is_finite())
                            && b[0] - r <= x
                            && x <= b[2] + r
                            && b[1] - r <= y
                            && y <= b[3] + r
                    })
                    .flat_map(|p| [p.entity, p.source])
                    .collect(),
            )
        }
    };
    let mut n = 0;
    for o in &d.objects {
        if ty
            .as_ref()
            .is_some_and(|t| !o.type_name.eq_ignore_ascii_case(t))
        {
            continue;
        }
        if let Some(l) = &layer {
            let ok = layer_of(o)
                .and_then(|h| names.get(&h))
                .is_some_and(|n| n.eq_ignore_ascii_case(l));
            if !ok {
                continue;
            }
        }
        if let Some(s) = &text
            && !format!("{:?}", o.data).to_lowercase().contains(s.as_str())
        {
            continue;
        }
        if let Some(set) = &near_set
            && !set.contains(&o.handle.value)
        {
            continue;
        }
        let lname = layer_of(o)
            .and_then(|h| names.get(&h))
            .map_or("", |s| s.as_str());
        println!("{:X}\t{}\t{lname}", o.handle.value, o.type_name);
        n += 1;
    }
    eprintln!("{n} objects");
    Ok(())
}

fn shoelace(pts: &[(f64, f64)]) -> f64 {
    let mut a = 0.0;
    for k in 0..pts.len() {
        let (p, q) = (pts[k], pts[(k + 1) % pts.len()]);
        a += p.0 * q.1 - q.0 * p.1;
    }
    a / 2.0
}

/// `hatch <file> <handle>`: a hatch's fill, pattern and boundary paths.
pub fn hatch(args: &[String]) -> Result<(), String> {
    use dwg::objects::entities::Segment;
    let [path, handle] = args else {
        return Err(format!("hatch wants a file and a handle\n{HELP}"));
    };
    let want = parse_handle(handle)?;
    let d = Drawing::open(path).map_err(|e| format!("{path}: {e}"))?;
    let o = d
        .object(dwg::bits::Handle(want))
        .ok_or_else(|| format!("no object {want:X}"))?;
    let ObjectData::Hatch(h) = &o.data else {
        return Err(format!("{want:X} is a {}, not a HATCH", o.type_name));
    };
    let style = match h.style {
        0 => "normal (even-odd over all loops)",
        1 => "outer (outermost loop and its islands)",
        2 => "ignore (outermost loop only)",
        _ => "unknown",
    };
    println!(
        "HATCH {want:X}  pattern \"{}\"  {}",
        h.name,
        if h.solid_fill { "solid" } else { "pattern" }
    );
    println!(
        "  style {} {style}; pattern type {}; associative {}",
        h.style, h.pattern_type, h.associative
    );
    println!(
        "  elevation {}, extrusion ({}, {}, {})",
        h.elevation, h.extrusion.x, h.extrusion.y, h.extrusion.z
    );
    if h.gradient.is_gradient != 0 {
        println!(
            "  gradient \"{}\" angle {:.1}° shift {} tint {} colours {}",
            h.gradient.name,
            h.gradient.angle.to_degrees(),
            h.gradient.shift,
            h.gradient.tint,
            h.gradient.colors.len()
        );
    }
    if !h.solid_fill {
        println!(
            "  pattern angle {:.1}° scale {} double {} lines {}",
            h.angle.to_degrees(),
            h.scale_or_spacing,
            h.double_hatch,
            h.pattern_lines.len()
        );
    }
    println!(
        "  seed points {}, boundary objects {}",
        h.seed_points.len(),
        h.boundary_handles.len()
    );
    if h.truncated {
        println!("  (an unknown boundary segment type stopped decoding)");
    }
    for (i, p) in h.paths.iter().enumerate() {
        let kinds: String;
        let mut verts: Vec<(f64, f64)> = Vec::new();
        if p.flags & 2 != 0 {
            kinds = format!(
                "polyline, {} vertices{}",
                p.polyline.len(),
                if p.has_bulges { ", bulges" } else { "" }
            );
            verts = p.polyline.iter().map(|(q, _)| (q.x, q.y)).collect();
        } else {
            let mut count: std::collections::BTreeMap<&str, usize> = Default::default();
            for s in &p.segments {
                let (name, ends) = match s {
                    Segment::Line { start, end } => {
                        ("line", Some(((start.x, start.y), (end.x, end.y))))
                    }
                    Segment::Arc { .. } => ("arc", None),
                    Segment::Ellipse { .. } => ("ellipse", None),
                    Segment::Spline { .. } => ("spline", None),
                    Segment::Unknown(_) => ("unknown", None),
                };
                *count.entry(name).or_default() += 1;
                if let Some((a, _)) = ends {
                    verts.push(a);
                }
            }
            kinds = count
                .iter()
                .map(|(k, v)| format!("{v} {k}"))
                .collect::<Vec<_>>()
                .join(", ");
            if count.len() > 1 || count.keys().next() != Some(&"line") {
                verts.clear(); // the area from line starts alone would be wrong
            }
        }
        let area = (verts.len() >= 3).then(|| shoelace(&verts));
        println!(
            "  path {i}: flags {:#x}{}{}  {kinds}{}",
            p.flags,
            if p.flags & 1 != 0 { " external" } else { "" },
            if p.flags & 0x10 != 0 {
                " outermost"
            } else {
                ""
            },
            area.map_or(String::new(), |a| format!(
                "  area {:.4} ({})",
                a.abs(),
                if a >= 0.0 { "ccw" } else { "cw" }
            ))
        );
    }
    Ok(())
}
