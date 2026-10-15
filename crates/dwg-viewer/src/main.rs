//! `dwgview` — a desktop viewer for .dwg and .dxf files.
//!
//! ```sh
//! cargo run --release -p dwg-viewer -- drawing.dwg
//! ```

// No console window when started from Explorer (the viewer prints nothing).
#![cfg_attr(windows, windows_subsystem = "windows")]

mod app;
mod command;
mod fonts;
mod geojson;
mod kml;
mod gpu;
mod label;
mod scene;
mod shade;
mod shaping;
mod pdf;
mod svg;
mod shx;

fn main() -> eframe::Result {
    fonts::warm_up();
    let path = std::env::args_os().nth(1).map(std::path::PathBuf::from);
    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_inner_size([1280.0, 800.0])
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
    eframe::run_native(
        "DWG viewer",
        options,
        Box::new(|cc| Ok(Box::new(app::App::new(cc, path)))),
    )
}
