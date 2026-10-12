//! `dwgview` — a desktop viewer for .dwg and .dxf files.
//!
//! ```sh
//! cargo run --release -p dwg-viewer -- drawing.dwg
//! ```

// No console window when started from Explorer (the viewer prints nothing).
#![cfg_attr(windows, windows_subsystem = "windows")]

mod app;
mod fonts;
mod gpu;
mod scene;
mod shade;
mod shaping;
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
        ..Default::default()
    };
    eframe::run_native(
        "DWG viewer",
        options,
        Box::new(|cc| Ok(Box::new(app::App::new(cc, path)))),
    )
}
