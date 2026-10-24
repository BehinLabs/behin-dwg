//! Records the git commit and the build time for the About window.

use std::process::Command;

fn git(args: &[&str]) -> Option<String> {
    let out = Command::new("git").args(args).output().ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
}

/// `YYYY-MM-DD HH:MM UTC` for a Unix time (days since the epoch converted
/// with the usual civil-calendar algorithm; no date crate needed).
fn utc(secs: u64) -> String {
    let (days, rem) = ((secs / 86_400) as i64, secs % 86_400);
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!(
        "{y:04}-{m:02}-{d:02} {:02}:{:02} UTC",
        rem / 3600,
        rem % 3600 / 60
    )
}

/// Export `NvOptimusEnablement` and `AmdPowerXpressRequestHighPerformance`
/// (defined in `dgpu.rs`) from the Windows executable: the GPU drivers look
/// them up there, and Rust does not export an executable's symbols itself.
fn export_gpu_preference() {
    const SYMBOLS: [&str; 2] = [
        "NvOptimusEnablement",
        "AmdPowerXpressRequestHighPerformance",
    ];
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        for s in SYMBOLS {
            println!("cargo:rustc-link-arg-bins=/EXPORT:{s},DATA");
        }
    } else {
        // MinGW (GNU ld or LLD): a module definition file.
        let Ok(out) = std::env::var("OUT_DIR") else {
            return;
        };
        let def = std::path::Path::new(&out).join("gpu-preference.def");
        let body: String = SYMBOLS.iter().map(|s| format!("    {s} DATA\n")).collect();
        if std::fs::write(&def, format!("EXPORTS\n{body}")).is_ok() {
            println!("cargo:rustc-link-arg-bins={}", def.display());
        }
    }
}

fn main() {
    let dir = std::env::var("CARGO_MANIFEST_DIR").unwrap_or_default();
    let commit = git(&["-C", &dir, "rev-parse", "--short=10", "HEAD"]);
    let dirty = git(&["-C", &dir, "status", "--porcelain", "--untracked-files=no"])
        .is_some_and(|s| !s.is_empty());
    let id = match commit {
        Some(c) if dirty => format!("{c}+modified"),
        Some(c) => c,
        None => "unknown".to_string(),
    };
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    export_gpu_preference();
    println!("cargo:rustc-env=DWGVIEW_BUILD_ID={id}");
    println!("cargo:rustc-env=DWGVIEW_BUILD_TIME={}", utc(now));
    println!("cargo:rerun-if-changed=src");
    println!("cargo:rerun-if-changed=../../.git/HEAD");
}
