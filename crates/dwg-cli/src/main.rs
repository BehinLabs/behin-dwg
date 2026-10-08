use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let result = match args.as_slice() {
        [cmd, path] if cmd == "info" => info(path),
        [cmd, path] if cmd == "header" => header(path),
        [cmd, path] if cmd == "objects" => objects(path),
        _ => {
            eprintln!("usage: dwgdump <info|header|objects> <file.dwg>");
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
