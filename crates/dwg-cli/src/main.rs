use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let result = match args.as_slice() {
        [cmd, path] if cmd == "info" => info(path),
        [cmd, path] if cmd == "header" => header(path),
        [cmd, path] if cmd == "objects" => objects(path),
        [cmd, path, handle] if cmd == "trace" => trace(path, handle),
        _ => {
            eprintln!(
                "usage: dwgdump <info|header|objects> <file.dwg> | trace <file.dwg> <handle-hex>"
            );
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

fn info(path: &str) -> dwg::Result<()> {
    let data = std::fs::read(path)?;
    let version = dwg::Version::detect(&data)?;
    println!(
        "version:   {version:?} ({})",
        String::from_utf8_lossy(version.magic())
    );
    println!("container: {:?}", version.container());
    println!("size:      {} bytes", data.len());
    Ok(())
}

fn header(path: &str) -> dwg::Result<()> {
    let data = std::fs::read(path)?;
    let s = dwg::container::read(&data)?;
    let h = dwg::sections::Header::read(&s.header, s.version, &s.info)?;
    for (name, value) in &h.vars {
        println!("{name}\t{value:?}");
    }
    Ok(())
}

fn objects(path: &str) -> dwg::Result<()> {
    let d = dwg::Drawing::open(path)?;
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
fn trace(path: &str, handle: &str) -> dwg::Result<()> {
    use dwg::bits::{Ctx, Handle};
    let d = dwg::Drawing::open(path)?;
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
        .with_codepage(dwg::text::Codepage(d.info.codepage))
        .with_t_nul(d.header.t_nul);
    let (result, log) =
        dwg::objects::Object::decode_traced(&d.sections.objects[loc..], ctx, &d.classes);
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
