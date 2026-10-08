use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.as_slice() {
        [cmd, path] if cmd == "info" => match info(path) {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => {
                eprintln!("{path}: {e}");
                ExitCode::FAILURE
            }
        },
        _ => {
            eprintln!("usage: dwgdump info <file.dwg>");
            ExitCode::from(2)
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
