//! `behin-dwg face`: the faces of ACIS solids, by surface type, and which of
//! them the viewer can only draw as a flat patch.

use std::collections::BTreeMap;
use std::path::PathBuf;

use behin_dwg::acis::Surface;

pub const HELP: &str = include_str!("face_help.txt");

/// What the viewer does with a surface.
fn status(s: &Surface) -> &'static str {
    match s {
        Surface::Other => "flat patch (no surface geometry)",
        Surface::Spline(_) => "nurbs",
        _ => "analytic",
    }
}

fn dwg_files(arg: &str, out: &mut Vec<PathBuf>) -> Result<(), String> {
    let p = PathBuf::from(arg);
    if p.is_dir() {
        let mut found: Vec<PathBuf> = Vec::new();
        let mut stack = vec![p];
        while let Some(d) = stack.pop() {
            for e in std::fs::read_dir(&d)
                .map_err(|e| format!("{}: {e}", d.display()))?
                .flatten()
            {
                let path = e.path();
                if path.is_dir() {
                    stack.push(path);
                } else if path
                    .extension()
                    .is_some_and(|x| x.eq_ignore_ascii_case("dwg"))
                {
                    found.push(path);
                }
            }
        }
        found.sort();
        out.extend(found);
    } else {
        out.push(p);
    }
    Ok(())
}

/// One solid's faces: (object handle, type, faces with their surface names).
type SolidFaces = (u64, String, Vec<(behin_dwg::acis::Face, String)>);

fn solids(d: &behin_dwg::Drawing) -> Vec<SolidFaces> {
    let ds = d.data_storage().and_then(|r| r.ok());
    let mut out = Vec::new();
    for o in &d.objects {
        let Some(bytes) = d.modeller_data(o, ds.as_ref()) else {
            continue;
        };
        let Ok(recs) = behin_dwg::acis::parse(&bytes) else {
            continue;
        };
        out.push((
            o.handle.value,
            o.type_name.clone(),
            behin_dwg::acis::faces_described(&recs),
        ));
    }
    out
}

pub fn run(args: &[String]) -> Result<(), String> {
    let mut paths = Vec::new();
    let (mut handle, mut unsupported, mut dump) = (None, false, false);
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--handle" => {
                let h = it.next().ok_or("--handle needs a value")?;
                handle = Some(
                    u64::from_str_radix(h.trim_start_matches("0x"), 16)
                        .map_err(|_| format!("bad handle {h:?}"))?,
                );
            }
            "--unsupported" => unsupported = true,
            "--dump" => dump = true,
            s if s.starts_with("--") => return Err(format!("unknown option {s}\n{HELP}")),
            p => dwg_files(p, &mut paths)?,
        }
    }
    if paths.is_empty() {
        return Err(format!("face wants a file or folder\n{HELP}"));
    }
    // Surface name -> (faces, faces drawn as a flat patch, files).
    let mut total: BTreeMap<String, (usize, usize, usize)> = BTreeMap::new();
    let many = paths.len() > 1;
    for path in &paths {
        let d = match behin_dwg::Drawing::open(path) {
            Ok(d) => d,
            Err(e) => {
                eprintln!("{}: {e}", path.display());
                continue;
            }
        };
        let list = solids(&d);
        let mut here: BTreeMap<String, (usize, usize)> = BTreeMap::new();
        for (h, ty, faces) in &list {
            if handle.is_some_and(|w| w != *h) {
                continue;
            }
            if handle.is_some() {
                println!("{h:X} {ty}: {} faces", faces.len());
                for (i, (f, name)) in faces.iter().enumerate() {
                    if unsupported && !matches!(f.surface, Surface::Other) {
                        continue;
                    }
                    let loops: Vec<String> = f.loops.iter().map(|l| l.len().to_string()).collect();
                    println!(
                        "  {i:4}  {name:34} {}{}  loops [{}]",
                        status(&f.surface),
                        if f.reversed { ", reversed" } else { "" },
                        loops.join(", ")
                    );
                }
            }
            for (f, name) in faces {
                let e = here.entry(name.clone()).or_default();
                e.0 += 1;
                e.1 += matches!(f.surface, Surface::Other) as usize;
            }
        }
        if here.is_empty() {
            continue;
        }
        for (name, &(n, flat)) in &here {
            let t = total.entry(name.clone()).or_default();
            t.0 += n;
            t.1 += flat;
            t.2 += 1;
        }
        if handle.is_none() {
            let solids = list.len();
            let faces: usize = here.values().map(|v| v.0).sum();
            let flat: usize = here.values().map(|v| v.1).sum();
            println!(
                "{}: {solids} solids, {faces} faces, {flat} flat patches",
                path.display()
            );
            for (name, &(n, f)) in &here {
                if !unsupported || f > 0 {
                    println!(
                        "    {name:34} {n:6} faces{}",
                        if f > 0 {
                            format!(", {f} flat")
                        } else {
                            String::new()
                        }
                    );
                }
            }
        }
    }
    if dump {
        let h = handle.ok_or("--dump needs --handle")?;
        for path in &paths {
            let d = behin_dwg::Drawing::open(path).map_err(|e| e.to_string())?;
            let ds = d.data_storage().and_then(|r| r.ok());
            for o in d.objects.iter().filter(|o| o.handle.value == h) {
                let Some(bytes) = d.modeller_data(o, ds.as_ref()) else {
                    continue;
                };
                let recs = behin_dwg::acis::parse(&bytes).map_err(|e| e.to_string())?;
                for (i, r) in recs.iter().enumerate() {
                    if r.name.contains("surface")
                        || r.name.contains("curve")
                        || std::env::var_os("DWGDUMP_ALL").is_some()
                        || r.name.contains("attrib")
                    {
                        println!("{i:5} {} {:?}", r.name, r.toks);
                    }
                }
            }
        }
    }
    if many || handle.is_none() {
        println!("\ntotal over {} files:", paths.len());
        println!(
            "  {:34} {:>7} {:>7} {:>6}",
            "surface", "faces", "flat", "files"
        );
        let mut rows: Vec<_> = total.iter().collect();
        rows.sort_by_key(|(_, v)| std::cmp::Reverse(v.1));
        for (name, (n, flat, files)) in rows {
            if !unsupported || *flat > 0 {
                println!("  {name:34} {n:7} {flat:7} {files:6}");
            }
        }
    }
    Ok(())
}
