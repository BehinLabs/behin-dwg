//! The GPU drawing of `dwg_gl`, as egui paint callbacks: each one paints
//! with egui's GL context into the callback's viewport.

use std::sync::Arc;

use eframe::egui;
use eframe::egui_glow;

pub use behin_dwg_gl::*;

fn viewport(info: &egui::PaintCallbackInfo) -> Viewport {
    let vp = info.viewport_in_pixels();
    Viewport {
        left: vp.left_px,
        bottom: vp.from_bottom_px,
        width: vp.width_px,
        height: vp.height_px,
    }
}

fn shape(rect: egui::Rect, cb: egui_glow::CallbackFn) -> egui::Shape {
    egui::Shape::Callback(egui::PaintCallback {
        rect,
        callback: Arc::new(cb),
    })
}

/// The shaded view's surfaces and 3D lines, depth tested in one callback.
pub fn world_callback(shared: Arc<GlShared>, draw: WorldDraw, rect: egui::Rect) -> egui::Shape {
    shape(
        rect,
        egui_glow::CallbackFn::new(move |info, painter| {
            shared.paint_world(painter.gl(), &draw, viewport(&info), info.pixels_per_point);
        }),
    )
}

/// The pictures of the OLE frames, drawn over the drawing (see
/// [`GlShared::paint_pictures`]).
pub fn pictures_callback(shared: Arc<GlShared>, view: ViewParams, rect: egui::Rect) -> egui::Shape {
    shape(
        rect,
        egui_glow::CallbackFn::new(move |info, painter| {
            shared.paint_pictures(painter.gl(), &view, viewport(&info), info.pixels_per_point);
        }),
    )
}

pub fn callback(
    shared: Arc<GlShared>,
    version: u64,
    pass: Pass,
    view: ViewParams,
    rect: egui::Rect,
) -> egui::Shape {
    shape(
        rect,
        egui_glow::CallbackFn::new(move |info, painter| {
            shared.paint(
                painter.gl(),
                version,
                &pass,
                &view,
                viewport(&info),
                info.pixels_per_point,
            );
        }),
    )
}

/// Copy what has been drawn in `rect` so far into the snapshot texture, as
/// snapshot `id` (not 0).
pub fn snapshot_capture(shared: Arc<GlShared>, id: u64, rect: egui::Rect) -> egui::Shape {
    shape(
        rect,
        egui_glow::CallbackFn::new(move |info, painter| {
            shared.capture_snapshot(painter.gl(), id, viewport(&info));
        }),
    )
}

/// Draw snapshot `id` over `rect` (the rect it was taken of): see
/// [`GlShared::paint_snapshot`].
pub fn snapshot_draw(
    shared: Arc<GlShared>,
    id: u64,
    k: f32,
    d: [f32; 2],
    rect: egui::Rect,
) -> egui::Shape {
    shape(
        rect,
        egui_glow::CallbackFn::new(move |_info, painter| {
            shared.paint_snapshot(painter.gl(), id, k, d);
        }),
    )
}
