use std::process::Command;

fn run(flag: &str) -> String {
    let out = Command::new(env!("CARGO_BIN_EXE_behin-dwg"))
        .arg(flag)
        .output()
        .expect("run behin-dwg");
    assert!(out.status.success(), "{flag} failed: {out:?}");
    String::from_utf8(out.stdout).expect("utf-8 output")
}

#[test]
fn version_flags_print_the_package_version() {
    let expected = format!("behin-dwg {}\n", env!("CARGO_PKG_VERSION"));
    for flag in ["--version", "-V", "version"] {
        assert_eq!(run(flag), expected, "{flag}");
    }
}
