//! Prefer the discrete GPU on laptops that have two: a big drawing turns
//! several times faster on it (the integrated one is the default).
//!
//! - Windows: the NVIDIA and AMD drivers read two exported symbols of the
//!   executable (defined here, exported by `build.rs`).
//! - macOS: a pixel format that does not allow offline renderers, kept for
//!   the life of the process, makes the system switch to the discrete GPU
//!   (the window's own context allows them, and follows the switch).
//! - Linux: what `prime-run` does, the render offload variables of the
//!   NVIDIA driver or Mesa's `DRI_PRIME`, set before any GL is loaded, and
//!   only on a machine with a second GPU besides the one driving the display.
//!
//! `DWGVIEW_IGPU=1` keeps the default GPU.
//!
//! With `gpu`, the only module with `unsafe` (the symbols, the environment
//! and the CGL call).
#![allow(unsafe_code)]

// The NVIDIA and AMD drivers run an executable that exports these (non-zero)
// on the discrete GPU. Rust does not export an executable's symbols:
// `build.rs` does.
#[cfg(windows)]
#[unsafe(no_mangle)]
#[used]
pub static NvOptimusEnablement: u32 = 1;
#[cfg(windows)]
#[unsafe(no_mangle)]
#[used]
pub static AmdPowerXpressRequestHighPerformance: u32 = 1;

/// The variables [`prefer`] may set on Linux, so a retry can drop them.
pub const LINUX_VARS: [&str; 4] = [
    "__NV_PRIME_RENDER_OFFLOAD",
    "__GLX_VENDOR_LIBRARY_NAME",
    "__VK_LAYER_NV_optimus",
    "DRI_PRIME",
];

/// Ask for the discrete GPU, before the window is made. `true` if something
/// was changed (so a failure to make the window can be retried without).
pub fn prefer() -> bool {
    if std::env::var_os("DWGVIEW_IGPU").is_some() {
        return false;
    }
    platform()
}

#[cfg(target_os = "linux")]
fn platform() -> bool {
    // Already chosen by whoever started us (prime-run, DRI_PRIME=0, ...).
    if LINUX_VARS.iter().any(|v| std::env::var_os(v).is_some()) {
        return false;
    }
    // The GPUs: the one the firmware set up for the display (`boot_vga`),
    // and another one, with its kernel driver.
    let mut boot = false;
    let mut other: Option<String> = None;
    let Ok(rd) = std::fs::read_dir("/sys/class/drm") else {
        return false;
    };
    for e in rd.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        if !name
            .strip_prefix("card")
            .is_some_and(|n| n.bytes().all(|b| b.is_ascii_digit()))
        {
            continue;
        }
        let dev = e.path().join("device");
        let is_boot = std::fs::read_to_string(dev.join("boot_vga")).is_ok_and(|s| s.trim() == "1");
        let driver = std::fs::read_link(dev.join("driver"))
            .ok()
            .and_then(|p| Some(p.file_name()?.to_string_lossy().into_owned()));
        if is_boot {
            boot = true;
        } else if other.is_none() {
            other = driver;
        }
    }
    if !boot {
        return false;
    }
    let set = |k: &str, v: &str| {
        // Before any thread is started (see `main`).
        unsafe { std::env::set_var(k, v) }
    };
    match other.as_deref() {
        Some("nvidia") if std::path::Path::new("/proc/driver/nvidia/version").exists() => {
            set("__NV_PRIME_RENDER_OFFLOAD", "1");
            set("__GLX_VENDOR_LIBRARY_NAME", "nvidia");
            set("__VK_LAYER_NV_optimus", "NVIDIA_only");
            true
        }
        // Mesa's drivers: the GPU that is not the default one.
        Some("amdgpu" | "radeon" | "nouveau" | "i915" | "xe") => {
            set("DRI_PRIME", "1");
            true
        }
        _ => false,
    }
}

#[cfg(target_os = "macos")]
fn platform() -> bool {
    use std::ffi::c_void;
    #[link(name = "OpenGL", kind = "framework")]
    unsafe extern "C" {
        fn CGLChoosePixelFormat(attribs: *const i32, pix: *mut *mut c_void, npix: *mut i32) -> i32;
    }
    // kCGLPFAAccelerated, kCGLPFAOpenGLProfile = kCGLOGLPVersion_3_2_Core;
    // no kCGLPFAAllowOfflineRenderers: this format needs the discrete GPU.
    let attrs: [i32; 4] = [73, 99, 0x3200, 0];
    let mut pix = std::ptr::null_mut();
    let mut n = 0;
    let err = unsafe { CGLChoosePixelFormat(attrs.as_ptr(), &mut pix, &mut n) };
    // Never released: the system goes back to the integrated GPU when it is.
    err == 0 && !pix.is_null()
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn platform() -> bool {
    // Windows: the exported symbols do it.
    false
}
