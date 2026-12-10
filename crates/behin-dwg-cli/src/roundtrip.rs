//! `behin-dwg roundtrip`: write a drawing out in each version (and as DXF),
//! read it back and report what changed.

use std::collections::BTreeMap;

use std::collections::HashMap;

use behin_dwg::compare::{Diff, Entry, open_drawing};
use behin_dwg::dxf;

pub const HELP: &str = include_str!("roundtrip_help.txt");

type Record = Vec<dxf::tags::Tag>;

/// The records of a tag stream (each starts at a group 0), by type and
/// handle (groups 5 or 105; a record with none is numbered in its type).
fn records(tags: &[dxf::tags::Tag]) -> HashMap<(String, String), Record> {
    let mut out = HashMap::new();
    let mut seen: HashMap<String, usize> = HashMap::new();
    let mut start = 0;
    let mut flush = |slice: &[dxf::tags::Tag]| {
        let Some(first) = slice.first() else { return };
        let ty = first.value.as_str().unwrap_or("").to_string();
        let handle = slice
            .iter()
            .find(|t| t.code == 5 || t.code == 105)
            .map(|t| format!("{:?}", t.value))
            .or_else(|| {
                slice
                    .iter()
                    .skip(1)
                    .find(|t| t.code == 2 || t.code == 1)
                    .map(|t| format!("{:?}", t.value))
            })
            .unwrap_or_else(|| {
                let n = seen.entry(ty.clone()).or_default();
                *n += 1;
                format!("#{n}")
            });
        out.insert((ty, handle), slice.to_vec());
    };
    for i in 1..tags.len() {
        if tags[i].code == 0 {
            flush(&tags[start..i]);
            start = i;
        }
    }
    flush(&tags[start..]);
    out
}

type ChangedPairs = HashMap<(String, String), (Record, Record)>;

/// What differs between two tag streams of the same version: records added,
/// removed or changed, as (type, handle).
fn diff_tags(a: &[dxf::tags::Tag], b: &[dxf::tags::Tag]) -> (Diff, ChangedPairs) {
    let (ra, rb) = (records(a), records(b));
    let entry = |k: &(String, String)| Entry {
        handle: k
            .1
            .trim_start_matches("Handle(")
            .trim_end_matches(')')
            .parse::<u64>()
            .unwrap_or(0),
        type_name: k.0.clone(),
    };
    let mut d = Diff::default();
    let mut pairs = HashMap::new();
    for (k, v) in &rb {
        match ra.get(k) {
            None => d.added.push(entry(k)),
            Some(old) if old != v => {
                d.changed.push(entry(k));
                pairs.insert(k.clone(), (old.clone(), v.clone()));
            }
            Some(_) => {}
        }
    }
    for k in ra.keys() {
        if !rb.contains_key(k) {
            d.removed.push(entry(k));
        }
    }
    (d, pairs)
}

fn by_type(list: &[Entry]) -> String {
    let mut m: BTreeMap<&str, usize> = BTreeMap::new();
    for e in list {
        *m.entry(e.type_name.as_str()).or_default() += 1;
    }
    let mut v: Vec<_> = m.into_iter().collect();
    v.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(b.0)));
    let mut out = v
        .iter()
        .take(8)
        .map(|(t, n)| format!("{t} {n}"))
        .collect::<Vec<_>>()
        .join(", ");
    if v.len() > 8 {
        out += &format!(", and {} more types", v.len() - 8);
    }
    out
}

/// The drawing written as `version` through the DXF model, and read back.
fn through(
    d: &behin_dwg::Drawing,
    version: behin_dwg::Version,
    as_dwg: bool,
) -> Result<behin_dwg::Drawing, String> {
    let e = |e: behin_dwg::Error| e.to_string();
    let (tags, _) = dxf::write::write_tags_as(d, version).map_err(e)?;
    if as_dwg {
        let (d2, _) = dxf::read::read_tags_owned(
            tags,
            &dxf::read::ReadOptions {
                version: Some(version),
                dwg_out: true,
            },
        )
        .map_err(e)?;
        behin_dwg::Drawing::from_bytes(&d2.to_bytes().map_err(e)?).map_err(e)
    } else {
        let enc = if version >= behin_dwg::Version::R2007 {
            dxf::tags::TextEncoding::Utf8
        } else {
            dxf::tags::TextEncoding::Codepage(behin_dwg::text::Codepage(d.info.codepage))
        };
        let bytes = dxf::tags::write_ascii(&tags, enc);
        dxf::read::read(&bytes, &dxf::read::ReadOptions::default())
            .map(|(d, _)| d)
            .map_err(e)
    }
}

pub fn run(args: &[String]) -> Result<(), String> {
    let (mut path, mut only, mut list, mut show) = (None, None, false, None);
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--version" => {
                let v = it.next().ok_or("--version needs a value")?;
                only = Some(
                    behin_dwg::Version::parse(v).ok_or_else(|| format!("unknown version {v:?}"))?,
                );
            }
            "--list" => list = true,
            "--show" => {
                let h = it.next().ok_or("--show needs a handle")?;
                show = Some(
                    u64::from_str_radix(h.trim_start_matches("0x"), 16)
                        .map_err(|_| format!("bad handle {h:?}"))?,
                );
            }
            s if s.starts_with("--") => return Err(format!("unknown option {s}\n{HELP}")),
            p => path = Some(p),
        }
    }
    let path = path.ok_or_else(|| format!("roundtrip wants a file\n{HELP}"))?;
    let d = open_drawing(std::path::Path::new(path)).map_err(|e| format!("{path}: {e}"))?;
    println!("{path}: {:?}, {} objects", d.version, d.objects.len());
    let versions: Vec<behin_dwg::Version> = match only {
        Some(v) => vec![v],
        None => behin_dwg::Version::ALL.to_vec(),
    };
    let mut bad = 0;
    let mut legs: Vec<(String, behin_dwg::Version, bool)> = versions
        .iter()
        .map(|&v| (format!("DWG {v:?}"), v, true))
        .collect();
    legs.push(("DXF text".to_string(), only.unwrap_or(d.version), false));
    for (name, v, as_dwg) in legs {
        let t = std::time::Instant::now();
        let before = match dxf::write::write_tags_as(&d, v) {
            Ok((t, _)) => t,
            Err(e) => {
                bad += 1;
                println!("  {name:<12} FAILED writing: {e}");
                continue;
            }
        };
        match through(&d, v, as_dwg).and_then(|back| {
            dxf::write::write_tags_as(&back, v)
                .map(|(t, _)| (back, t))
                .map_err(|e| e.to_string())
        }) {
            Err(e) => {
                bad += 1;
                println!("  {name:<12} FAILED: {e}");
            }
            Ok((back, after)) => {
                let (df, pairs) = diff_tags(&before, &after);
                let same = df.added.is_empty() && df.removed.is_empty() && df.changed.is_empty();
                bad += !same as usize;
                println!(
                    "  {name:<12} {:>3} added, {:>3} removed, {:>3} changed   {} objects   {:.2?}",
                    df.added.len(),
                    df.removed.len(),
                    df.changed.len(),
                    back.objects.len(),
                    t.elapsed()
                );
                if let Some(h) = show {
                    let key = format!("Handle({h})");
                    match pairs.iter().find(|(k, _)| k.1 == key) {
                        Some((k, (x, y))) => {
                            println!("      {} {h:X}: groups that differ (before | after)", k.0);
                            for i in 0..x.len().max(y.len()) {
                                if x.get(i) != y.get(i) {
                                    let f = |t: Option<&dxf::tags::Tag>| {
                                        t.map_or("-".into(), |t| {
                                            format!("{} {:?}", t.code, t.value)
                                        })
                                    };
                                    println!("        {:<40} | {}", f(x.get(i)), f(y.get(i)));
                                }
                            }
                        }
                        None => println!("      {h:X}: not among the changed objects"),
                    }
                }
                if !same && list {
                    for (what, l) in [
                        ("added", &df.added),
                        ("removed", &df.removed),
                        ("changed", &df.changed),
                    ] {
                        if !l.is_empty() {
                            println!("      {what}: {}", by_type(l));
                        }
                    }
                }
            }
        }
    }
    if bad > 0 {
        println!(
            "{bad} of the round trips differ (an older version has no form for some objects, so some differences are expected)"
        );
    }
    Ok(())
}
