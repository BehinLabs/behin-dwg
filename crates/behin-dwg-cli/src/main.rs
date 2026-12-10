//! `behin-dwg`: a command-line tool to inspect, convert, render and export DWG and DXF drawings.

use std::process::ExitCode;

mod export;
mod face;
mod inspect;
mod progress;
mod roundtrip;
mod stats;

const USAGE: &str = concat!(
    "usage: behin-dwg <command> ...

Everyday commands
  behin-dwg info <file.dwg>
      The file's version, container and size.
  behin-dwg convert <input.dwg|dxf> <output.dwg|dxf> [--version V] [--binary]
      DWG ⇄ DXF (and DWG/DXF version changes). V: R13, R14, R2000, R2004,
      R2007, R2010, R2013, R2018 (or AC10xx); default: the input's version.
      --binary writes binary DXF.
  behin-dwg batch <files or folders...> --to dxf|dwg --out <folder> [--version V] [--binary]
      Converts many files (a folder's .dwg files to DXF, or its .dxf files to
      DWG) into the folder, one by one, with a progress bar on a terminal.
  behin-dwg --version
      The version of this tool.
",
    include_str!("export_help.txt"),
    "
Debugging commands (for finding out why a drawing decodes, draws or converts wrongly)
  behin-dwg <header|objects|errors> <file.dwg>
      The header variables, the object list, the decoding errors.
  behin-dwg trace <file.dwg> <handle-hex>
      How one object is decoded, field by field.
  behin-dwg bits <file.dwg> <handle-hex>
      An object's unparsed data, string and handle streams, as bits.
",
    include_str!("inspect_help.txt"),
    "  behin-dwg mesh <file.dwg> [handle-hex]
      MESH objects: the cage, edges, creases and per-face overrides (all
      MESHes when no handle is given; a summary per mesh).
  behin-dwg materials <file.dwg>
      MATERIAL objects: handle, name, diffuse and ambient colour.
  behin-dwg compare <a.dwg|dxf> <b.dwg|dxf> [--list]
      The objects added, removed and changed from a to b, matched by handle.
      Counts by type; --list prints each object's type and handle.
      A DWG and its DXF export differ in encoding, so compare like with like.
",
    include_str!("face_help.txt"),
    include_str!("stats_help.txt"),
    include_str!("roundtrip_help.txt")
);

/// A subcommand entry point taking the arguments after its name.
type InspectFn = fn(&[String]) -> Result<(), String>;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args
        .first()
        .is_some_and(|a| matches!(a.as_str(), "--version" | "-V" | "version"))
    {
        println!("behin-dwg {}", env!("CARGO_PKG_VERSION"));
        return ExitCode::SUCCESS;
    }
    if args.first().is_some_and(|a| a == "batch") {
        return match batch(&args[1..]) {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => {
                eprintln!("batch: {e}");
                ExitCode::FAILURE
            }
        };
    }
    if args.first().is_some_and(|a| a == "export") {
        return match export::run(&args[1..]) {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => {
                eprintln!("export: {e}");
                ExitCode::FAILURE
            }
        };
    }
    if args.first().is_some_and(|a| a == "face") {
        return match face::run(&args[1..]) {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => {
                eprintln!("face: {e}");
                ExitCode::FAILURE
            }
        };
    }
    let inspect: Option<InspectFn> = match args.first().map(|s| s.as_str()) {
        Some("find") => Some(inspect::find),
        Some("refs") => Some(inspect::refs),
        Some("hatch") => Some(inspect::hatch),
        Some("stats") => Some(stats::run),
        Some("render") => Some(export::render),
        Some("roundtrip") => Some(roundtrip::run),
        _ => None,
    };
    if let Some(f) = inspect {
        return match f(&args[1..]) {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => {
                eprintln!("{}: {e}", args[0]);
                ExitCode::FAILURE
            }
        };
    }
    if args.first().is_some_and(|a| a == "convert") {
        return match convert(&args[1..]) {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => {
                eprintln!("convert: {e}");
                ExitCode::FAILURE
            }
        };
    }
    let result = match args.as_slice() {
        [cmd, path] if cmd == "info" => info(path),
        [cmd, path] if cmd == "header" => header(path),
        [cmd, path] if cmd == "objects" => objects(path),
        [cmd, path, handle] if cmd == "trace" => trace(path, handle),
        [cmd, path] if cmd == "mesh" => mesh(path, None),
        [cmd, path] if cmd == "materials" => materials(path),
        [cmd, path, handle] if cmd == "bits" => bits(path, handle),
        [cmd, a, b, rest @ ..] if cmd == "compare" => {
            compare(a, b, rest.iter().any(|r| r == "--list"))
        }
        [cmd, path, handle] if cmd == "mesh" => mesh(path, Some(handle)),
        [cmd, path] if cmd == "errors" => errors(path),
        _ => {
            eprintln!("{USAGE}");
            return ExitCode::from(2);
        }
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{}: {e}", args[1]);
            ExitCode::FAILURE
        }
    }
}

/// `convert <in> <out> [--version V] [--binary]`.
#[derive(Clone, Copy)]
struct ConvertOpts {
    binary: bool,
    version: Option<behin_dwg::Version>,
}

/// Parses `convert`'s options (`--version V`, `--binary`) from `args`.
fn convert_opts(args: &[String]) -> Result<(ConvertOpts, Vec<String>), String> {
    let mut opts = ConvertOpts {
        binary: false,
        version: None,
    };
    let mut paths = Vec::new();
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--binary" => opts.binary = true,
            "--version" => {
                let v = it.next().ok_or("--version needs a value")?;
                opts.version = Some(
                    behin_dwg::Version::parse(v).ok_or_else(|| format!("unknown version {v:?}"))?,
                );
            }
            s if s.starts_with("--") => return Err(format!("unknown option {s}\n{USAGE}")),
            p => paths.push(p.to_string()),
        }
    }
    Ok((opts, paths))
}

fn convert(args: &[String]) -> Result<(), String> {
    let (opts, paths) = convert_opts(args)?;
    let [input, output] = paths.as_slice() else {
        return Err(USAGE.into());
    };
    let mut bar = progress::Bar::new();
    let summary = convert_file(input, output, opts, &mut bar, 0.0, 1.0)?;
    bar.finish();
    eprintln!("{summary}");
    Ok(())
}

/// Converts one file, showing its progress as `base` plus `span` times its own
/// fraction on `bar`. Returns a one-line summary.
fn convert_file(
    input: &str,
    output: &str,
    opts: ConvertOpts,
    bar: &mut progress::Bar,
    base: f64,
    span: f64,
) -> Result<String, String> {
    let at = |local: f64| base + span * local;
    // The progress line shows file names, not whole paths.
    let short = |p: &str| {
        std::path::Path::new(p)
            .file_name()
            .map_or(p.to_string(), |n| n.to_string_lossy().into_owned())
    };
    let (name_in, name_out) = (short(input), short(output));
    let fail = |e: behin_dwg::Error| format!("{input}: {e}");
    bar.set(at(0.0), &format!("reading {name_in}"));
    let data = std::fs::read(input).map_err(|e| format!("{input}: {e}"))?;
    let in_dwg = data.starts_with(b"AC10");
    if !in_dwg && !behin_dwg::dxf::read::is_dxf(&data) {
        return Err(format!(
            "{input}: {}",
            behin_dwg::dxf::read::not_a_drawing(&data)
        ));
    }
    let out_dxf = std::path::Path::new(output)
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("dxf"));
    let source = if in_dwg {
        behin_dwg::Version::detect(&data).ok()
    } else {
        None
    };
    let drawing = if in_dwg {
        // The decoding is the long part: it reports its objects as they go.
        let mut report = |stage: behin_dwg::LoadStage, done: usize, total: usize| {
            let local = match stage {
                behin_dwg::LoadStage::Container => 0.02,
                behin_dwg::LoadStage::Sections => 0.08,
                behin_dwg::LoadStage::Objects => 0.10 + 0.78 * done as f64 / total.max(1) as f64,
                // A stage added later: report the end of decoding.
                _ => 0.88,
            };
            bar.set(at(local), &format!("decoding {name_in}"));
        };
        behin_dwg::Drawing::from_bytes_with_progress(&data, &mut report).map_err(fail)?
    } else {
        bar.set(at(0.05), &format!("parsing {name_in}"));
        let read_opts = behin_dwg::dxf::read::ReadOptions {
            version: if out_dxf { None } else { opts.version },
            dwg_out: !out_dxf,
        };
        let (d, report) = behin_dwg::dxf::read::read(&data, &read_opts).map_err(fail)?;
        bar.clear();
        report_read(&report);
        d
    };
    // A DWG written at another version goes through the DXF model.
    let drawing = if in_dwg && !out_dxf && opts.version.is_some_and(|v| v != drawing.version) {
        let v = opts.version.unwrap();
        bar.set(at(0.6), &format!("converting {name_in}"));
        let (tags, report) = behin_dwg::dxf::write::write_tags_as(&drawing, v).map_err(fail)?;
        bar.clear();
        report_write(&report);
        let (d, report) = behin_dwg::dxf::read::read_tags_owned(
            tags,
            &behin_dwg::dxf::read::ReadOptions {
                version: Some(v),
                dwg_out: true,
            },
        )
        .map_err(fail)?;
        bar.clear();
        report_read(&report);
        d
    } else {
        drawing
    };
    bar.set(at(0.9), &format!("writing {name_out}"));
    let bytes = if out_dxf {
        let wopts = behin_dwg::dxf::write::WriteOptions {
            binary: opts.binary,
            version: opts.version,
        };
        let (bytes, report) = behin_dwg::dxf::write::write(&drawing, &wopts).map_err(fail)?;
        bar.clear();
        report_write(&report);
        bytes
    } else {
        drawing.to_bytes().map_err(fail)?
    };
    std::fs::write(output, &bytes).map_err(|e| format!("{output}: {e}"))?;
    bar.set(at(1.0), &format!("wrote {name_out}"));
    Ok(format!(
        "{input} ({}) -> {output} ({}, {} bytes, {} objects)",
        match source {
            Some(v) => format!("DWG {v:?}"),
            None => "DXF".into(),
        },
        if out_dxf {
            format!("DXF {:?}", opts.version.unwrap_or(drawing.version))
        } else {
            format!("DWG {:?}", drawing.version)
        },
        bytes.len(),
        drawing.objects.len()
    ))
}

/// Converts many files to one format, into a folder. Inputs are files or
/// folders (their .dwg or .dxf files, not subfolders).
fn batch(args: &[String]) -> Result<(), String> {
    let mut out: Option<String> = None;
    let mut to: Option<String> = None;
    let mut rest: Vec<String> = Vec::new();
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--out" => out = Some(it.next().ok_or("--out needs a folder")?.clone()),
            "--to" => to = Some(it.next().ok_or("--to needs dxf or dwg")?.to_lowercase()),
            _ => rest.push(a.clone()),
        }
    }
    let out = out.ok_or("batch needs --out <folder>")?;
    let to = match to.as_deref() {
        Some(t @ ("dxf" | "dwg")) => t.to_string(),
        _ => return Err("batch needs --to dxf or --to dwg".into()),
    };
    let (opts, inputs) = convert_opts(&rest)?;
    if inputs.is_empty() {
        return Err("batch needs files or folders to convert".into());
    }
    // The files to convert: from the inputs and folders, of the other format.
    let from = if to == "dxf" { "dwg" } else { "dxf" };
    let has_ext =
        |p: &std::path::Path, ext: &str| p.extension().is_some_and(|e| e.eq_ignore_ascii_case(ext));
    let mut files: Vec<std::path::PathBuf> = Vec::new();
    for input in &inputs {
        let path = std::path::Path::new(input);
        if path.is_dir() {
            let mut found: Vec<_> = std::fs::read_dir(path)
                .map_err(|e| format!("{input}: {e}"))?
                .filter_map(|e| e.ok().map(|e| e.path()))
                .filter(|p| p.is_file() && has_ext(p, from))
                .collect();
            found.sort();
            files.extend(found);
        } else {
            files.push(path.to_path_buf());
        }
    }
    if files.is_empty() {
        return Err(format!("no .{from} files to convert"));
    }
    std::fs::create_dir_all(&out).map_err(|e| format!("{out}: {e}"))?;
    let n = files.len();
    let mut bar = progress::Bar::new();
    let mut failed = 0usize;
    for (i, file) in files.iter().enumerate() {
        let stem = file
            .file_stem()
            .map_or("out".into(), |s| s.to_string_lossy().into_owned());
        let output = std::path::Path::new(&out).join(format!("{stem}.{to}"));
        let input = file.to_string_lossy().into_owned();
        let base = i as f64 / n as f64;
        match convert_file(
            &input,
            &output.to_string_lossy(),
            opts,
            &mut bar,
            base,
            1.0 / n as f64,
        ) {
            Ok(summary) => {
                bar.clear();
                eprintln!("[{}/{n}] {summary}", i + 1);
            }
            Err(e) => {
                bar.clear();
                eprintln!("[{}/{n}] failed: {e}", i + 1);
                failed += 1;
            }
        }
    }
    bar.set(1.0, "done");
    bar.finish();
    eprintln!("converted {} of {n} to {to} in {out}", n - failed);
    if failed > 0 {
        return Err(format!("{failed} failed"));
    }
    Ok(())
}

fn report_write(r: &behin_dwg::dxf::write::WriteReport) {
    if !r.skipped.is_empty() {
        let n: usize = r.skipped.iter().map(|s| s.1).sum();
        let list: Vec<String> = r
            .skipped
            .iter()
            .map(|(t, n)| format!("{t} ({n})"))
            .collect();
        eprintln!(
            "warning: {n} objects have no DXF form yet and were left out: {}",
            list.join(", ")
        );
    }
}

fn report_read(r: &behin_dwg::dxf::read::ReadReport) {
    if !r.skipped.is_empty() {
        let n: usize = r.skipped.iter().map(|s| s.1).sum();
        let list: Vec<String> = r
            .skipped
            .iter()
            .map(|(t, n)| format!("{t} ({n})"))
            .collect();
        eprintln!(
            "warning: {n} objects have no DWG form yet and were left out: {}",
            list.join(", ")
        );
    }
    for w in &r.warnings {
        eprintln!("warning: {w}");
    }
}

fn info(path: &str) -> behin_dwg::Result<()> {
    let data = std::fs::read(path)?;
    let version = behin_dwg::Version::detect(&data)?;
    println!(
        "version:   {version:?} ({})",
        String::from_utf8_lossy(version.magic())
    );
    println!("container: {:?}", version.container());
    println!("size:      {} bytes", data.len());
    Ok(())
}

fn header(path: &str) -> behin_dwg::Result<()> {
    let data = std::fs::read(path)?;
    let s = behin_dwg::container::read(&data)?;
    let h = behin_dwg::sections::Header::read(&s.header, s.version, &s.info)?;
    for (name, value) in &h.vars {
        println!("{name}\t{value:?}");
    }
    Ok(())
}

fn objects(path: &str) -> behin_dwg::Result<()> {
    let d = behin_dwg::Drawing::open(path)?;
    for o in &d.objects {
        let owner = o
            .common
            .owner()
            .map(|h| format!("{:X}", h.value))
            .unwrap_or_default();
        println!(
            "{:X}\t{}\towner={owner}\t{:?}",
            o.handle.value, o.type_name, o.data
        );
    }
    for (h, e) in &d.errors {
        println!("{:X}\tERROR\t{e}", h.0);
    }
    eprintln!("{} objects, {} errors", d.objects.len(), d.errors.len());
    Ok(())
}

/// Decode one object and print every field read, with stream positions.
fn trace(path: &str, handle: &str) -> behin_dwg::Result<()> {
    use behin_dwg::bits::{Ctx, Handle};
    let d = behin_dwg::Drawing::open(path)?;
    let want = u64::from_str_radix(handle.trim_start_matches("0x"), 16)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidInput, e))?;
    let loc = d
        .object_map
        .entries
        .iter()
        .find(|(h, _)| *h == Handle(want))
        .map(|&(_, l)| l as usize)
        .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::NotFound, "no such handle"))?;
    let ctx = Ctx::new(d.version)
        .with_codepage(behin_dwg::text::Codepage(d.info.codepage))
        .with_t_nul(d.header.t_nul);
    let (result, log) =
        behin_dwg::objects::Object::decode_traced(&d.sections.objects[loc..], ctx, &d.classes);
    println!("  data handle kind value");
    for line in log {
        println!("{line}");
    }
    match result {
        Ok(o) => println!(
            "=> {} decoded; rest: data {} bits, strings {} bits, handles {} bits",
            o.type_name,
            o.rest.data.bit_len(),
            o.rest.strings.bit_len(),
            o.rest.handles.bit_len()
        ),
        Err(e) => println!("=> error: {e}"),
    }
    Ok(())
}

/// The name and diffuse colour of a MATERIAL, for printing by handle.
fn material_label(d: &behin_dwg::Drawing, ctx: behin_dwg::bits::Ctx, handle: u64) -> String {
    use behin_dwg::bits::Handle;
    use behin_dwg::objects::entities::Material;
    match d
        .object(Handle(handle))
        .and_then(|o| Material::from_rest(&o.rest, ctx))
    {
        Some(m) => match m.diffuse {
            Some(rgb) => format!("{:?} #{rgb:06X}", m.name),
            None => format!("{:?}", m.name),
        },
        None => "(not a material)".into(),
    }
}

/// Print the decoded MESH objects: all of them (a summary each), or one in
/// full with its face overrides resolved to their materials.
fn mesh(path: &str, handle: Option<&String>) -> behin_dwg::Result<()> {
    use behin_dwg::bits::Ctx;
    use behin_dwg::objects::entities::{Mesh, OverrideProp};
    let d = behin_dwg::Drawing::open(path)?;
    let ctx = Ctx::new(d.version)
        .with_codepage(behin_dwg::text::Codepage(d.info.codepage))
        .with_t_nul(d.header.t_nul);
    let want = match handle {
        Some(h) => Some(
            u64::from_str_radix(h.trim_start_matches("0x"), 16)
                .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidInput, e))?,
        ),
        None => None,
    };
    let mut found = 0;
    for o in d.objects.iter().filter(|o| o.type_name == "MESH") {
        if want.is_some_and(|w| w != o.handle.value) {
            continue;
        }
        found += 1;
        let Some(m) = Mesh::from_rest(&o.rest, ctx) else {
            println!("{:X}\tMESH\tnot read as a mesh", o.handle.value);
            continue;
        };
        if want.is_none() {
            println!(
                "{:X}\tMESH\tlevel {} vertices {} faces {} edges {} creases {} overrides {}{} unread bits {}",
                o.handle.value,
                m.subdivision_level,
                m.vertices.len(),
                m.faces.len(),
                m.edges.len(),
                m.creases.len(),
                m.overrides.len(),
                if m.complete { "" } else { " (incomplete)" },
                m.unread_bits
            );
            continue;
        }
        println!("MESH {:X}", o.handle.value);
        println!(
            "version {} blend crease {} subdivision level {}",
            m.version, m.blend_crease, m.subdivision_level
        );
        println!("vertices ({}):", m.vertices.len());
        for (i, v) in m.vertices.iter().enumerate() {
            println!("  {i}: {} {} {}", v.x, v.y, v.z);
        }
        println!("faces ({}):", m.faces.len());
        for (i, f) in m.faces.iter().enumerate() {
            println!("  {i}: {f:?}");
        }
        println!("edges ({}):", m.edges.len());
        for (i, e) in m.edges.iter().enumerate() {
            let crease = m
                .creases
                .get(i)
                .map_or(String::new(), |c| format!(" crease {c}"));
            println!("  {i}: {} {}{crease}", e[0], e[1]);
        }
        println!(
            "overrides ({}){}:",
            m.overrides.len(),
            if m.complete {
                ""
            } else {
                " (reading stopped early)"
            }
        );
        for ov in &m.overrides {
            for p in &ov.props {
                match p {
                    OverrideProp::Material(h) => println!(
                        "  face {} (marker {}): material {:X} {}",
                        ov.face,
                        ov.marker,
                        h.value,
                        material_label(&d, ctx, h.value)
                    ),
                    OverrideProp::MaterialMapper(h) => println!(
                        "  face {} (marker {}): material mapper {:X}",
                        ov.face, ov.marker, h.value
                    ),
                }
            }
        }
        println!("unread bits: {}", m.unread_bits);
    }
    if found == 0 {
        println!(
            "no MESH objects{}",
            if want.is_some() {
                " with that handle"
            } else {
                ""
            }
        );
    }
    Ok(())
}

/// List the MATERIAL objects: handle, name, diffuse and ambient colour.
fn compare(a: &str, b: &str, list: bool) -> behin_dwg::Result<()> {
    use behin_dwg::compare::{Diff, Entry, diff, open_drawing};
    use std::collections::BTreeMap;
    let (da, db) = (open_drawing(a.as_ref())?, open_drawing(b.as_ref())?);
    println!("a: {a} ({} objects)", da.objects.len());
    println!("b: {b} ({} objects)", db.objects.len());
    let d: Diff = diff(&da, &db);
    // Counts by type, most first, for one section.
    let section = |title: &str, list_of: &[Entry]| {
        println!("{title}: {}", list_of.len());
        let mut by_type: BTreeMap<&str, usize> = BTreeMap::new();
        for e in list_of {
            *by_type.entry(e.type_name.as_str()).or_default() += 1;
        }
        let mut rows: Vec<(&str, usize)> = by_type.into_iter().collect();
        rows.sort_by(|x, y| y.1.cmp(&x.1).then(x.0.cmp(y.0)));
        for (t, n) in rows {
            println!("  {t:<28} {n}");
        }
        if list {
            for e in list_of {
                println!("    {} {:X}", e.type_name, e.handle);
            }
        }
    };
    section("added", &d.added);
    section("removed", &d.removed);
    section("changed", &d.changed);
    Ok(())
}

fn materials(path: &str) -> behin_dwg::Result<()> {
    use behin_dwg::bits::Ctx;
    use behin_dwg::objects::entities::Material;
    let d = behin_dwg::Drawing::open(path)?;
    let ctx = Ctx::new(d.version)
        .with_codepage(behin_dwg::text::Codepage(d.info.codepage))
        .with_t_nul(d.header.t_nul);
    for o in d.objects.iter().filter(|o| o.type_name == "MATERIAL") {
        match Material::from_rest(&o.rest, ctx) {
            Some(m) => println!(
                "{:X}\t{:?}\tdiffuse {} factor {}\tambient {} factor {}",
                o.handle.value,
                m.name,
                m.diffuse.map_or("-".into(), |v| format!("#{v:06X}")),
                m.factors[1],
                m.ambient.map_or("-".into(), |v| format!("#{v:06X}")),
                m.factors[0]
            ),
            None => println!("{:X}\tMATERIAL\tnot read", o.handle.value),
        }
    }
    Ok(())
}

/// List objects that failed to decode or left unparsed bits, with their types.
fn errors(path: &str) -> behin_dwg::Result<()> {
    use behin_dwg::bits::BitReader;
    use behin_dwg::objects::ObjectData;
    let d = behin_dwg::Drawing::open(path)?;
    for (h, e) in &d.errors {
        let loc = d
            .object_map
            .entries
            .iter()
            .find(|x| x.0 == *h)
            .map_or(0, |x| x.1) as usize;
        let mut r = BitReader::new(&d.sections.objects[loc..]);
        let mut name = String::from("?");
        if r.ms().is_ok()
            && (d.version < behin_dwg::Version::R2010 || r.umc().is_ok())
            && let Ok(t) = r.ot(d.version)
        {
            name = behin_dwg::objects::types::fixed_name(t)
                .map(String::from)
                .or_else(|| d.classes.by_type(t).map(|c| c.dxf_name.clone()))
                .unwrap_or_else(|| format!("type {t}"));
        }
        println!("{:X}\t{name}\terror: {e}", h.0);
    }
    let ctx = behin_dwg::bits::Ctx::new(d.version)
        .with_codepage(behin_dwg::text::Codepage(d.info.codepage))
        .with_t_nul(d.header.t_nul);
    for &(h, loc) in &d.object_map.entries {
        let Some(o) = d.object(h) else { continue };
        let file = &d.sections.objects[loc as usize..];
        let out = o.encode(ctx)?;
        if !file.starts_with(&out) {
            let first = out
                .iter()
                .zip(file)
                .position(|(a, b)| a != b)
                .unwrap_or(out.len());
            let bit =
                first * 8 + (out[first.min(out.len() - 1)] ^ file[first]).leading_zeros() as usize;
            println!(
                "{:X}\t{}\tround trip differs at bit {bit} (byte {first})",
                h.0, o.type_name
            );
        }
    }
    for o in &d.objects {
        let r = &o.rest;
        let leftover = r.data.bit_len() > 0 || r.strings.bit_len() > 0 || r.handles.bit_len() >= 8;
        if !matches!(o.data, ObjectData::Unknown) && leftover {
            println!(
                "{:X}\t{}\tleftover: data {} strings {} handles {}",
                o.handle.value,
                o.type_name,
                r.data.bit_len(),
                r.strings.bit_len(),
                r.handles.bit_len()
            );
        }
    }
    Ok(())
}

/// Print an object's unparsed streams as bit strings (data, strings, handles),
/// grouped by bytes.
fn bits(path: &str, handle: &str) -> behin_dwg::Result<()> {
    use behin_dwg::bits::Handle;
    let d = behin_dwg::Drawing::open(path)?;
    let want = u64::from_str_radix(handle.trim_start_matches("0x"), 16)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidInput, e))?;
    let o = d
        .object(Handle(want))
        .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::NotFound, "no such handle"))?;
    let show = |name: &str, w: &behin_dwg::bits::BitWriter| {
        let n = w.bit_len();
        println!("{name}: {n} bits");
        let bytes = w.as_bytes();
        let mut s = String::new();
        for i in 0..n {
            let b = (bytes[(i / 8) as usize] >> (7 - (i % 8))) & 1;
            s.push(if b == 1 { '1' } else { '0' });
            if (i + 1) % 8 == 0 {
                s.push(' ');
            }
        }
        println!("{s}");
    };
    show("data", &o.rest.data);
    show("strings", &o.rest.strings);
    show("handles", &o.rest.handles);
    Ok(())
}
