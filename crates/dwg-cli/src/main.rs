use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let result = match args.as_slice() {
        [cmd, path] if cmd == "info" => info(path),
        [cmd, path] if cmd == "header" => header(path),
        _ => {
            eprintln!("usage: dwgdump <info|header> <file.dwg>");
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
