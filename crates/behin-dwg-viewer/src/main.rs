//! `behin-dwg-view` — a desktop viewer for .dwg and .dxf files.
//!
//! ```sh
//! cargo run --release -p behin-dwg-viewer -- drawing.dwg
//! ```

// No console window when started from Explorer (the viewer prints nothing).
#![cfg_attr(windows, windows_subsystem = "windows")]

use behin_dwg_render::{fonts, geojson, kml, label, scene};

mod app;
mod command;
mod dgpu;
mod gpu;
mod theme;

fn main() -> eframe::Result {
    // First, before any thread starts or any GL is loaded.
    let discrete = dgpu::prefer();
    fonts::warm_up();
    let path = std::env::args_os().nth(1).map(std::path::PathBuf::from);
    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_inner_size([1280.0, 800.0])
            // The panels and the view need this much room to show anything.
            .with_min_inner_size([640.0, 480.0])
            .with_title("DWG viewer")
            .with_drag_and_drop(true),
        // The shaded view's surfaces are depth tested.
        depth_buffer: 24,
        // Without vsync, frames are not held to the display's refresh. On an
        // NVIDIA GPU offloaded to the desktop (prime-run) waiting for vblank
        // made every frame take four refreshes; DWGVIEW_VSYNC=1 restores it.
        vsync: std::env::var_os("DWGVIEW_VSYNC").is_some(),
        ..Default::default()
    };
    let r = eframe::run_native(
        "DWG viewer",
        options,
        Box::new(|cc| Ok(Box::new(app::App::new(cc, path)))),
    );
    // No window on the discrete GPU (a driver that cannot offload, say): try
    // again on the default one.
    if r.is_err() && discrete {
        let mut cmd = std::process::Command::new(std::env::current_exe().unwrap_or_default());
        cmd.args(std::env::args_os().skip(1))
            .env("DWGVIEW_IGPU", "1");
        for v in dgpu::LINUX_VARS {
            cmd.env_remove(v);
        }
        if let Ok(status) = cmd.status() {
            std::process::exit(status.code().unwrap_or(1));
        }
    }
    r
}
