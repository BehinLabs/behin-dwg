//! The egui application: canvas, layer list, details and diagnostics panels.

use behin_dwg_render::export::{background_pool, geojson_text, kml_text, vector_export};
use std::ops::Range;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};

use eframe::egui::{
    self, Align2, Color32, FontId, Key, PointerButton, Pos2, Rect, Sense, Shape as EShape, Stroke,
    Vec2,
};

use crate::scene::{
    Diagnostic, Document, FontSpec, Geometry, HatchData, LoadProgress, LoadStep, NO_LAYER, P,
    Severity, Shape, TextShape, pattern_segments, ring_edges,
};

/// The selection flags of the shaded view, and what they were made for.
type WorldSel = (Option<u64>, Option<u64>, u64, u64, u64);

/// The isolation a shown set was made for: the selected block and the
/// (entity, count) keys of the view.
type ShownKey = (Option<u64>, Vec<(u64, u64)>);

/// Cached bounds per handle: a generation and the box, if any.
type BoundsCache = std::cell::RefCell<std::collections::HashMap<u64, (u64, Option<[f64; 4]>)>>;

/// A cube turn in progress: from, to (both angle pairs) and its start time.
type CubeAnim = ((f64, f64), (f64, f64), std::time::Instant);

/// The view before an isolate: layout, centre, pan and scale.
type PreIsolate = (usize, (f64, f64), [f64; 2], f64);

/// A cube label: its text and the triangles.
type CubeGlyph = (&'static str, crate::label::Label);

/// A file as the worker hands it over.
struct Loaded {
    doc: Document,
    /// The first layout, built.
    geom: Geometry,
    /// Set when `geom` is already the shaded view from the file's angle (a
    /// 3D drawing): that angle, so the UI thread has nothing left to build.
    shaded_at: Option<(f64, f64)>,
    /// The GPU buffers of `geom`, built by the same worker.
    gpu: Option<Box<Prebuilt>>,
}

/// The axis a Shift-drag is held to: across (horizontal) or up and down.
/// Where the view is: the layout, the angle, and the centre and scale on it.
#[derive(Clone, Copy, PartialEq, Debug)]
struct ViewState {
    layout: usize,
    angle: (f64, f64),
    center: P,
    scale: f64,
}

/// How long a view must stay as it is before the change is recorded for undo.
const VIEW_SETTLE: std::time::Duration = std::time::Duration::from_millis(400);

/// A comparison of the open drawing with another file.
struct CompareView {
    name: String,
    diff: behin_dwg::compare::Diff,
}

/// A section plane: the axis (0 X, 1 Y, 2 Z), its offset along it, and whether
/// the other side is kept.
#[derive(Clone, Copy, PartialEq)]
struct Section {
    axis: usize,
    at: f64,
    flip: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum DragLock {
    Horizontal,
    Vertical,
}

enum Msg {
    Loaded(PathBuf, Box<Result<Loaded, String>>),
    /// A message for the status bar (a screenshot saved, or why not).
    Note(String),
    /// A comparison with another file: its name, and the differences (or why not).
    Compared(Box<Result<(String, behin_dwg::compare::Diff), String>>),
    /// The extents of the layouts other than the first (for the statistics).
    Extents(Vec<Option<[f64; 4]>>),
    /// A view built on a worker: its generation, geometry, GPU buffers (on
    /// the GPU path) and build time.
    Built(u64, Box<Geometry>, Option<Box<Prebuilt>>, f64),
    /// The CPU copy of a view (for picking, snapping and fitting) built on a worker.
    CpuBuilt(CpuKey, Box<Geometry>),
}

/// World ↔ screen mapping: `scale` pixels per drawing unit, `center` the
/// world point at the middle of the canvas.
#[derive(Clone, Copy)]
struct View {
    center: P,
    scale: f64,
}

impl View {
    fn to_screen(self, rect: Rect, p: P) -> Pos2 {
        let c = rect.center();
        Pos2::new(
            c.x + ((p[0] - self.center[0]) * self.scale) as f32,
            c.y - ((p[1] - self.center[1]) * self.scale) as f32,
        )
    }

    fn to_world(self, rect: Rect, s: Pos2) -> P {
        let c = rect.center();
        [
            self.center[0] + (s.x - c.x) as f64 / self.scale,
            self.center[1] - (s.y - c.y) as f64 / self.scale,
        ]
    }

    fn fit(rect: Rect, b: [f64; 4]) -> View {
        let (w, h) = ((b[2] - b[0]).max(0.0), (b[3] - b[1]).max(0.0));
        let (rw, rh) = (rect.width() as f64 * 0.92, rect.height() as f64 * 0.92);
        let scale = match (w > 1e-12, h > 1e-12) {
            (true, true) => (rw / w).min(rh / h),
            (true, false) => rw / w,
            (false, true) => rh / h,
            (false, false) => 1.0,
        };
        View {
            center: [(b[0] + b[2]) / 2.0, (b[1] + b[3]) / 2.0],
            scale: if scale.is_finite() && scale > 0.0 {
                scale
            } else {
                1.0
            },
        }
    }
}

/// Where the view is heading; the view eases toward it every frame.
/// How long the view must rest before the full-detail drawing is built.
const SETTLE: std::time::Duration = std::time::Duration::from_millis(150);
/// Detail scale while the view moves.
const MOVING_LOD: f64 = 3.0;

/// Retained GPU drawing of plain polylines, fills and solid hatches
/// (see `gpu.rs`); `None` when the GL context cannot do it.
/// A small button that collapses a pane.
/// The plan view: from above.
const PLAN_VIEW: (f64, f64) = (0.0, 90.0);

/// Named viewing directions (azimuth, elevation).
const VIEW_PRESETS: &[(&str, (f64, f64))] = &[
    ("Top", PLAN_VIEW),
    ("Bottom", (0.0, -90.0)),
    ("Front", (0.0, 0.0)),
    ("Back", (180.0, 0.0)),
    ("Right", (90.0, 0.0)),
    ("Left", (270.0, 0.0)),
    ("SW isometric", (315.0, 35.264)),
    ("SE isometric", (45.0, 35.264)),
    ("NE isometric", (135.0, 35.264)),
    ("NW isometric", (225.0, 35.264)),
];

/// The find box's syntax, in short.
const FIND_HELP: [&str; 2] = [
    "Find: text, or key:value terms",
    "type:LINE  layer:0  material:gold  color:#ff0000 | 7 | bylayer",
];

/// The find hint as styled text: its prose in `text`, and each filter term in
/// `filter` (blue), so the terms stand out from the words around them.
fn find_hint_job(text: egui::Color32, filter: egui::Color32) -> egui::text::LayoutJob {
    use egui::text::{LayoutJob, TextFormat};
    let font = egui::FontId::proportional(12.5);
    let mut job = LayoutJob::default();
    let plain = TextFormat::simple(font.clone(), text);
    let blue = TextFormat::simple(font, filter);
    job.append("Find: text, or key:value filters\n", 0.0, plain.clone());
    let mut terms = FIND_TERMS.iter().peekable();
    while let Some(term) = terms.next() {
        // Only the key (before the colon) is blue; the value stays plain.
        match term.split_once(':') {
            Some((key, value)) => {
                job.append(key, 0.0, blue.clone());
                job.append(&format!(":{value}"), 0.0, plain.clone());
            }
            None => job.append(term, 0.0, plain.clone()),
        }
        if terms.peek().is_some() {
            job.append("  ", 0.0, plain.clone());
        }
    }
    job
}

/// The icons of the tools strip, drawn with lines (no icon font needed).
#[derive(Clone, Copy)]
enum ToolIcon {
    /// A frame around a dot: one thing alone.
    Isolate,
    /// A frame with a dot crossed out: everything but one thing.
    HideSelection,
    /// A line between two ticks.
    Measure,
    /// A box cut by a plane.
    Section,
    /// A frame around a smaller solid square: a part inside a group.
    Inside,
    /// Four corner brackets round a square: zoom to the extents.
    Fit,
    /// A bookmark: the view the file was saved with.
    SavedView,
    /// A cube with a shaded face: surfaces drawn filled.
    Shaded,
}

/// A toolbar button with an icon and a label. `on` shows it pressed; `enabled`
/// false greys it out. `flat` (the Modern theme) rests as bare icon and text —
/// no frame until the pointer is over it, like a Windows 11 command bar.
fn tool_button(
    ui: &mut egui::Ui,
    icon: ToolIcon,
    text: &str,
    on: bool,
    enabled: bool,
    flat: bool,
) -> egui::Response {
    let font = egui::FontId::proportional(13.0);
    let text_width = ui
        .painter()
        .layout_no_wrap(text.to_owned(), font.clone(), Color32::PLACEHOLDER)
        .size()
        .x;
    let size = egui::vec2(6.0 + 16.0 + 6.0 + text_width + 8.0, 22.0);
    let sense = if enabled {
        egui::Sense::click()
    } else {
        egui::Sense::hover()
    };
    let (rect, resp) = ui.allocate_exact_size(size, sense);
    let visuals = ui.visuals().clone();
    // Off buttons are outlined too (unless flat), so they read as buttons,
    // not labels.
    let idle = &visuals.widgets.inactive;
    let (fill, ink, outline) = if !enabled {
        (
            Color32::TRANSPARENT,
            visuals.weak_text_color(),
            if flat {
                egui::Stroke::NONE
            } else {
                visuals.widgets.noninteractive.bg_stroke
            },
        )
    } else if on {
        (
            visuals.selection.bg_fill,
            Color32::WHITE,
            egui::Stroke::NONE,
        )
    } else if resp.hovered() {
        (
            visuals.widgets.hovered.weak_bg_fill,
            visuals.text_color(),
            if flat {
                egui::Stroke::NONE
            } else {
                visuals.widgets.hovered.bg_stroke
            },
        )
    } else if flat {
        (
            Color32::TRANSPARENT,
            visuals.text_color(),
            egui::Stroke::NONE,
        )
    } else {
        (idle.weak_bg_fill, visuals.text_color(), idle.bg_stroke)
    };
    let painter = ui.painter();
    painter.rect(rect, 4.0, fill, outline, egui::StrokeKind::Inside);
    let icon_rect = egui::Rect::from_min_size(
        rect.left_center() + egui::vec2(6.0, -8.0),
        egui::vec2(16.0, 16.0),
    );
    draw_tool_icon(painter, icon_rect, icon, ink);
    painter.text(
        rect.left_center() + egui::vec2(28.0, 0.0),
        egui::Align2::LEFT_CENTER,
        text,
        font,
        ink,
    );
    resp
}

/// The frame of a docked panel: the panel's fill and a margin that keeps the
/// buttons off the panel's edges. (egui's own panel frame has 8 across but
/// only 2 up and down, which leaves them stuck to the top and bottom.)
fn panel_frame(ctx: &egui::Context, left: i8, right: i8, top: i8, bottom: i8) -> egui::Frame {
    egui::Frame::new()
        .inner_margin(egui::Margin {
            left,
            right,
            top,
            bottom,
        })
        .fill(ctx.style().visuals.panel_fill)
}

/// A menu in the top bar. `flat` (the Modern theme) draws the Office ribbon's
/// signature: the tab is plain text, and while its menu is open an accent bar
/// runs along its underside.
fn menu_tab<R>(
    ui: &mut egui::Ui,
    flat: bool,
    label: &'static str,
    add_contents: impl FnOnce(&mut egui::Ui) -> R,
) {
    let resp = ui.menu_button(label, add_contents);
    if flat && egui::Popup::is_id_open(ui.ctx(), resp.response.id.with("popup")) {
        let rect = resp.response.rect;
        let bar = egui::Rect::from_min_max(
            egui::pos2(rect.left(), rect.bottom() - 2.5),
            egui::pos2(rect.right(), rect.bottom() - 0.5),
        );
        ui.painter()
            .rect_filled(bar, 2.0, ui.visuals().hyperlink_color);
    }
}

/// Draws one tool icon in `r` (16 by 16) with `ink`.
fn draw_tool_icon(painter: &egui::Painter, r: egui::Rect, icon: ToolIcon, ink: Color32) {
    let stroke = egui::Stroke::new(1.4_f32, ink);
    let (l, t, rr, b) = (r.left(), r.top(), r.right(), r.bottom());
    let c = r.center();
    match icon {
        ToolIcon::Isolate => {
            painter.rect_stroke(r.shrink(1.0), 2.0, stroke, egui::StrokeKind::Middle);
            painter.circle_filled(c, 2.6, ink);
        }
        ToolIcon::HideSelection => {
            painter.rect_stroke(r.shrink(1.0), 2.0, stroke, egui::StrokeKind::Middle);
            painter.circle_stroke(c, 2.6, stroke);
            painter.line_segment(
                [egui::pos2(l + 3.0, b - 3.0), egui::pos2(rr - 3.0, t + 3.0)],
                stroke,
            );
        }
        ToolIcon::Measure => {
            let (a, z) = (egui::pos2(l + 1.0, b - 1.0), egui::pos2(rr - 1.0, t + 1.0));
            painter.line_segment([a, z], stroke);
            // Ticks at the ends, across the line.
            let d = egui::vec2(0.7, 0.7) * 3.0;
            for p in [a, z] {
                painter.line_segment([p - d, p + d], stroke);
            }
        }
        ToolIcon::Section => {
            painter.rect_stroke(r.shrink(1.0), 2.0, stroke, egui::StrokeKind::Middle);
            // The cutting plane: a dashed line across the middle.
            let y = c.y;
            for k in 0..4 {
                let x0 = l + 3.0 + k as f32 * 2.9;
                painter.line_segment([egui::pos2(x0, y), egui::pos2(x0 + 1.8, y)], stroke);
            }
        }
        ToolIcon::Inside => {
            painter.rect_stroke(r.shrink(1.0), 2.0, stroke, egui::StrokeKind::Middle);
            painter.rect_filled(
                egui::Rect::from_center_size(c, egui::vec2(6.0, 6.0)),
                1.0,
                ink,
            );
        }
        ToolIcon::Fit => {
            // Corner brackets.
            let k = 4.5;
            for (sx, sy) in [(1.0, 1.0), (-1.0, 1.0), (1.0, -1.0), (-1.0, -1.0)] {
                let corner = egui::pos2(c.x + sx * 7.0, c.y + sy * 7.0);
                painter.line_segment([corner, corner - egui::vec2(sx * k, 0.0)], stroke);
                painter.line_segment([corner, corner - egui::vec2(0.0, sy * k)], stroke);
            }
            painter.rect_filled(
                egui::Rect::from_center_size(c, egui::vec2(4.0, 4.0)),
                0.5,
                ink,
            );
        }
        ToolIcon::SavedView => {
            // A bookmark ribbon with a notch at the foot.
            let (x0, x1) = (c.x - 4.0, c.x + 4.0);
            let (y0, y1) = (t + 1.0, b - 1.0);
            let pts = vec![
                egui::pos2(x0, y0),
                egui::pos2(x1, y0),
                egui::pos2(x1, y1),
                egui::pos2(c.x, y1 - 3.5),
                egui::pos2(x0, y1),
            ];
            painter.add(egui::Shape::closed_line(pts, stroke));
        }
        ToolIcon::Shaded => {
            // A cube seen from a corner: hexagon outline, the top face filled.
            let h = 7.0;
            let top = egui::pos2(c.x, c.y - h);
            let ur = egui::pos2(c.x + h * 0.87, c.y - h * 0.5);
            let lr = egui::pos2(c.x + h * 0.87, c.y + h * 0.5);
            let bot = egui::pos2(c.x, c.y + h);
            let ll = egui::pos2(c.x - h * 0.87, c.y + h * 0.5);
            let ul = egui::pos2(c.x - h * 0.87, c.y - h * 0.5);
            painter.add(egui::Shape::convex_polygon(
                vec![top, ur, c, ul],
                ink.gamma_multiply(0.55),
                egui::Stroke::NONE,
            ));
            painter.add(egui::Shape::closed_line(
                vec![top, ur, lr, bot, ll, ul],
                stroke,
            ));
            painter.line_segment([c, bot], stroke);
            painter.line_segment([c, ul], stroke);
            painter.line_segment([c, ur], stroke);
        }
    }
}

/// The filter terms shown in the find hint.
const FIND_TERMS: [&str; 8] = [
    "type:LINE",
    "layer:0",
    "material:gold",
    "color:#ff0000",
    "color:7",
    "color:bylayer",
    "color:byblock",
    "...",
];

/// Splits a find query into its `key:value` property terms (for the keys the
/// tree knows) and the rest, as text.
fn split_query(query: &str) -> (Vec<(String, String)>, String) {
    const KEYS: [&str; 4] = ["type", "layer", "color", "material"];
    let mut props = Vec::new();
    let mut text = Vec::new();
    for word in query.split_whitespace() {
        match word.split_once(':') {
            Some((k, v)) if KEYS.contains(&k) && !v.is_empty() => {
                props.push((k.to_string(), v.to_string()))
            }
            _ => text.push(word),
        }
    }
    (props, text.join(" "))
}

/// The point of `points` nearest `p`, if it is within `reach`.
fn nearest_within(points: impl IntoIterator<Item = P>, p: P, reach: f64) -> Option<P> {
    points
        .into_iter()
        .map(|q| ((q[0] - p[0]).hypot(q[1] - p[1]), q))
        .filter(|(d, _)| *d <= reach)
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .map(|(_, q)| q)
}

/// A visible cube face: its corners, its centre, its name, its brightness
/// and the view it goes to.
struct CubeFace {
    quad: [egui::Pos2; 4],
    mid: egui::Pos2,
    name: &'static str,
    /// Its index in `CUBE_FACES`.
    index: usize,
    /// How much it faces the viewer (0 edge-on, 1 head-on).
    facing: f64,
    lit: f32,
    view: (f64, f64),
}

/// The directions a face's text runs in (right, and up): seen from outside
/// the cube, the text reads normally, so right × up is the face's normal.
fn face_text_axes(name: &str) -> ([f64; 3], [f64; 3]) {
    match name {
        "Top" => ([1.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
        "Bottom" => ([1.0, 0.0, 0.0], [0.0, -1.0, 0.0]),
        "Front" => ([1.0, 0.0, 0.0], [0.0, 0.0, 1.0]),
        "Back" => ([-1.0, 0.0, 0.0], [0.0, 0.0, 1.0]),
        "Right" => ([0.0, 1.0, 0.0], [0.0, 0.0, 1.0]),
        _ => ([0.0, -1.0, 0.0], [0.0, 0.0, 1.0]),
    }
}

/// Draws a label flat on a face: its triangles placed on the face (at the
/// face's distance of 1 from the centre) and projected like the cube.
fn draw_face_label(
    painter: &egui::Painter,
    lab: &crate::label::Label,
    n: [f64; 3],
    r: [f64; 3],
    u: [f64; 3],
    color: Color32,
    project: &dyn Fn([f64; 3]) -> egui::Pos2,
) {
    if lab.height <= 0.0 || lab.width <= 0.0 {
        return;
    }
    // Centred, and as large as fits the face (about a third of its height,
    // and not wider than most of it).
    let (cx, cy) = (lab.width / 2.0, lab.height / 2.0);
    let k = (0.36 / lab.height).min(1.5 / lab.width) as f64;
    let mut mesh = egui::Mesh::default();
    for t in &lab.tris {
        let base = mesh.vertices.len() as u32;
        for p in t {
            let x = (p[0] - cx) as f64 * k;
            let y = (p[1] - cy) as f64 * k;
            let q = [
                n[0] + x * r[0] + y * u[0],
                n[1] + x * r[1] + y * u[1],
                n[2] + x * r[2] + y * u[2],
            ];
            mesh.colored_vertex(project(q), color);
        }
        mesh.add_triangle(base, base + 1, base + 2);
    }
    painter.add(egui::Shape::mesh(mesh));
}

/// A face as a rounded, slightly shrunk tile: each corner is replaced by a
/// curve of `round` (a fraction of the edges) and the tile is `shrink` of its size.
fn rounded_face(quad: &[egui::Pos2; 4], shrink: f32, round: f32) -> Vec<egui::Pos2> {
    let g = egui::pos2(
        quad.iter().map(|p| p.x).sum::<f32>() / 4.0,
        quad.iter().map(|p| p.y).sum::<f32>() / 4.0,
    );
    let q: Vec<egui::Pos2> = quad.iter().map(|p| g + (*p - g) * shrink).collect();
    let mut out = Vec::with_capacity(4 * 5);
    for k in 0..4 {
        let (prev, c, next) = (q[(k + 3) % 4], q[k], q[(k + 1) % 4]);
        let a = c + (prev - c) * round;
        let b = c + (next - c) * round;
        for s in 0..=4 {
            let t = s as f32 / 4.0;
            let m = 1.0 - t;
            out.push(egui::pos2(
                m * m * a.x + 2.0 * m * t * c.x + t * t * b.x,
                m * m * a.y + 2.0 * m * t * c.y + t * t * b.y,
            ));
        }
    }
    out
}

fn scale_colour(c: Color32, f: f32) -> Color32 {
    let s = |v: u8, f: f32| (v as f32 * f).clamp(0.0, 255.0) as u8;
    Color32::from_rgb(s(c.r(), f), s(c.g(), f), s(c.b(), f))
}

fn mix_colour(a: Color32, b: Color32, t: f32) -> Color32 {
    let m = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t) as u8;
    Color32::from_rgb(m(a.r(), b.r()), m(a.g(), b.g()), m(a.b(), b.b()))
}

/// Where the cube's faces point (their normal) and the view each one shows.
/// The top and bottom views carry an azimuth of `f64::MAX`: the current one.
const CUBE_FACES: [([f64; 3], &str, (f64, f64)); 6] = [
    ([0.0, 0.0, 1.0], "Top", (f64::MAX, 90.0)),
    ([0.0, 0.0, -1.0], "Bottom", (f64::MAX, -90.0)),
    ([0.0, -1.0, 0.0], "Front", (0.0, 0.0)),
    ([0.0, 1.0, 0.0], "Back", (180.0, 0.0)),
    ([1.0, 0.0, 0.0], "Right", (90.0, 0.0)),
    ([-1.0, 0.0, 0.0], "Left", (270.0, 0.0)),
];

/// The screen right, screen up and toward-the-viewer axes of a view (the
/// same as the drawing's projection, `scene::Affine::view`).
fn view_axes(az: f64, el: f64) -> ([f64; 3], [f64; 3], [f64; 3]) {
    let (sa, ca) = az.to_radians().sin_cos();
    let (se, ce) = el.to_radians().sin_cos();
    let r = [ca, sa, 0.0];
    let d = [sa * ce, -ca * ce, se];
    let u = [
        d[1] * r[2] - d[2] * r[1],
        d[2] * r[0] - d[0] * r[2],
        d[0] * r[1] - d[1] * r[0],
    ];
    (r, u, d)
}

fn dot3(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

/// The view after a drag of `(dx, dy)` pixels: the canvas orbit's rule.
fn orbit_step(angle: (f64, f64), dx: f64, dy: f64) -> (f64, f64) {
    // Turntable orbit, as in other CAD programs: the elevation stops at the
    // poles (the view never turns upside down), so a drag to the right always
    // turns the drawing the same way.
    (
        (angle.0 - dx * 0.4).rem_euclid(360.0),
        (angle.1 + dy * 0.4).clamp(-90.0, 90.0),
    )
}

/// An elevation brought into -180..180 (a typed angle may go over the pole).
fn wrap_elevation(el: f64) -> f64 {
    (el + 180.0).rem_euclid(360.0) - 180.0
}

/// Moves `value` by the mouse wheel while `hovered` (over a slider or its
/// field): a notch is `step`, a tenth of it with Shift. Returns whether it moved.
fn wheel_nudge(
    ui: &egui::Ui,
    hovered: bool,
    value: &mut f64,
    step: f64,
    range: std::ops::RangeInclusive<f64>,
) -> bool {
    let (scroll, shift) = ui.input(|i| (i.raw_scroll_delta, i.modifiers.shift));
    // A sideways wheel (or Shift + wheel on some systems) comes in as x.
    let raw = if scroll.x.abs() > scroll.y.abs() {
        scroll.x
    } else {
        scroll.y
    };
    let notches = f64::from(raw) / 40.0;
    if !hovered || notches == 0.0 {
        return false;
    }
    let step = if shift { step / 10.0 } else { step };
    let before = *value;
    *value = (*value + notches * step).clamp(*range.start(), *range.end());
    *value != before
}

/// The decimals a value over a range of `span` is shown with: down to a
/// ten-thousandth of the span, so a slider's figure is as precise as its track.
fn decimals_for(span: f64) -> usize {
    if span > 0.0 {
        (-(span / 10_000.0).log10()).ceil().clamp(0.0, 8.0) as usize
    } else {
        0
    }
}

/// Whether `p` is inside a convex quadrilateral (either winding).
fn in_quad(p: egui::Pos2, q: &[egui::Pos2; 4]) -> bool {
    let mut signs = [false; 2];
    for k in 0..4 {
        let (a, b) = (q[k], q[(k + 1) % 4]);
        let cross = (b.x - a.x) * (p.y - a.y) - (b.y - a.y) * (p.x - a.x);
        signs[usize::from(cross < 0.0)] = true;
    }
    !(signs[0] && signs[1])
}

fn view_name(angle: (f64, f64)) -> &'static str {
    VIEW_PRESETS
        .iter()
        .find(|(_, a)| (a.0 - angle.0).abs() < 0.01 && (a.1 - angle.1).abs() < 0.01)
        .map_or("Custom", |(n, _)| n)
}

/// One layout tab: the current one is raised, in the window colour, under a
/// line in the accent colour; the others are plain text that lights on hover.
fn layout_tab(ui: &mut egui::Ui, name: &str, current: bool) -> egui::Response {
    let font = egui::FontId::proportional(13.0);
    let ink = if current {
        ui.visuals().text_color()
    } else {
        ui.visuals().weak_text_color()
    };
    let galley = ui.painter().layout_no_wrap(name.to_owned(), font, ink);
    let size = egui::vec2(galley.size().x + 28.0, ui.available_height());
    let (rect, resp) = ui.allocate_exact_size(size, egui::Sense::click());
    let painter = ui.painter();
    let v = ui.visuals();
    if current {
        painter.rect_filled(
            rect,
            egui::CornerRadius {
                nw: 0,
                ne: 0,
                sw: 0,
                se: 0,
            },
            v.window_fill,
        );
        let top = egui::Rect::from_min_size(rect.left_top(), egui::vec2(rect.width(), 2.0));
        painter.rect_filled(top, 0.0, v.hyperlink_color);
    } else if resp.hovered() {
        painter.rect_filled(rect, 0.0, v.widgets.hovered.weak_bg_fill);
    }
    let ink = if current || resp.hovered() {
        v.text_color()
    } else {
        v.weak_text_color()
    };
    painter.galley(
        egui::pos2(
            rect.center().x - galley.size().x / 2.0,
            rect.center().y - galley.size().y / 2.0 + 1.0,
        ),
        galley,
        ink,
    );
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// A toggle button: bordered whether it is on or off (egui's own selectable
/// button has no frame when off).
fn toggle_button<'a>(
    ui: &mut egui::Ui,
    on: bool,
    text: impl egui::IntoAtoms<'a>,
) -> egui::Response {
    ui.add(egui::Button::selectable(on, text).frame_when_inactive(true))
}

/// [`toggle_button`] for one choice among several: selected when `*current`
/// is `value`.
fn choice_button<'a, V: PartialEq>(
    ui: &mut egui::Ui,
    current: &mut V,
    value: V,
    text: impl egui::IntoAtoms<'a>,
) -> egui::Response {
    let mut r = toggle_button(ui, *current == value, text);
    if r.clicked() && *current != value {
        *current = value;
        r.mark_changed();
    }
    r
}

/// A window's title: smaller than a heading, so the title bar of a small
/// window is slim.
fn window_title(text: &str) -> egui::RichText {
    egui::RichText::new(text).size(13.0).strong()
}

/// A filter toggle in the colour of what it filters: on, a tint of the colour
/// with an outline of it; off, the plain bordered button. (The selected look
/// of a toggle is a solid accent, which coloured text does not read on.)
fn severity_chip(ui: &mut egui::Ui, on: &mut bool, text: String, color: egui::Color32) {
    let label = egui::RichText::new(text).color(color);
    let button = if *on {
        egui::Button::new(label)
            .fill(color.gamma_multiply(0.16))
            .stroke(egui::Stroke::new(1.0_f32, color.gamma_multiply(0.7)))
    } else {
        egui::Button::new(label)
    };
    if ui.add(button).clicked() {
        *on = !*on;
    }
}

fn minimize_button(ui: &mut egui::Ui, hover: &str) -> bool {
    ui.small_button("–").on_hover_text(hover).clicked()
}

/// The button of a collapsed pane's strip that brings it back.
fn restore_button(ui: &mut egui::Ui, hover: &str, glyph: &str) -> bool {
    ui.small_button(glyph).on_hover_text(hover).clicked()
}

/// What a list of selected primitives was found for: the selection, the users
/// of a selected block, the geometry version.
type SelKey = (Option<u64>, (Option<u64>, u64), u64, u64);

/// What the CPU build of the view was made for: layout, view angle, shading.
type CpuKey = (usize, (f64, f64), bool);

struct GpuState {
    shared: Arc<crate::gpu::GlShared>,
    index: Option<Arc<crate::gpu::GpuIndex>>,
    /// What the buffers were built for: geometry version and dark mode.
    built_for: Option<(u64, bool)>,
    version: u64,
    layers_hash: u64,
    /// The selected primitives (indices), for the key they were found with.
    sel: Option<(SelKey, Vec<u32>)>,
    /// How the GPU draws `sel`, and the version of its outline buffers.
    sel_gpu: Option<crate::gpu::GpuSelection>,
    sel_version: u64,
    /// The shaded view's buffers: what they were built for (scene and dark mode).
    world_for: Option<(u64, bool)>,
    /// The selection flags of the shaded view, and what they were made for.
    world_sel: Option<WorldSel>,
    world_sel_gen: u64,
}

#[derive(Default)]
struct Prof {
    /// The view angle a spin starts from (`DWGVIEW_SPIN`).
    spin: Option<(f64, f64)>,
    frame: u32,
    last: Option<std::time::Instant>,
    frame_ms: Vec<f64>,
    build_ms: Vec<f64>,
    update_ms: Vec<f64>,
    extend_ms: Vec<f64>,
    verts: Vec<f64>,
    base: Option<(P, f64)>,
}

impl Prof {
    fn report(&self, what: &str, v: &[f64]) {
        if v.is_empty() {
            return;
        }
        let mut s = v.to_vec();
        s.sort_by(|a, b| a.total_cmp(b));
        let mean = s.iter().sum::<f64>() / s.len() as f64;
        eprintln!(
            "{what}: n={} mean={mean:.1}ms p50={:.1} p95={:.1} max={:.1}",
            s.len(),
            s[s.len() / 2],
            s[s.len() * 95 / 100],
            s[s.len() - 1]
        );
    }
}

#[derive(Clone, Copy)]
struct Goal {
    scale: f64,
    center: P,
    /// While zooming about a point: the screen position and the world point
    /// that must stay under it.
    anchor: Option<(Pos2, P)>,
}

/// How fast the view closes on its goal (1/s). About 90% in 0.09 s.
const EASE_RATE: f64 = 25.0;
/// Zoom factor of one mouse-wheel notch (about 50 points of scroll): ×1.4.
const WHEEL_ZOOM_PER_POINT: f64 = 0.0068;
const MIN_SCALE: f64 = 1e-9;
const MAX_SCALE: f64 = 1e12;

#[derive(Clone, Copy, PartialEq, Eq)]
enum LeftTab {
    Layers,
    Objects,
}

/// A Tab cycle: the matches, the one now in the box, and the first match the
/// hint row shows.
#[derive(Clone)]
struct CmdCycle {
    names: Vec<&'static str>,
    at: usize,
    first: usize,
}

/// A line of the command output: free text, which wraps, or a table row
/// (HELP's command and what it does).
#[derive(Clone)]
enum LogLine {
    Text(String),
    Row(String, String),
}

/// A table row as text, `cols` characters wide: the usage in a column of 34,
/// the help wrapped in the rest, with the lines of either side padded to
/// meet the other.
fn table_row(usage: &str, help: &str, cols: usize) -> String {
    const USAGE: usize = 34;
    let right = cols.saturating_sub(USAGE + 1).max(10);
    let left = wrap_words(usage, USAGE - 1);
    let text = wrap_words(help, right);
    let n = left.len().max(text.len());
    let mut out = Vec::with_capacity(n);
    for i in 0..n {
        let u = left.get(i).map_or("", String::as_str);
        let h = text.get(i).map_or("", String::as_str);
        out.push(format!("{u:<USAGE$} {h}").trim_end().to_string());
    }
    out.join("\n")
}

#[cfg(test)]
mod table_tests {
    use super::{table_row, wrap_words};

    #[test]
    fn help_wraps_under_its_column() {
        let rows = table_row(
            "LAYOUT [number | name]",
            "Go to a layout (0 is model space); with no argument, list them",
            80,
        );
        let lines: Vec<&str> = rows.lines().collect();
        assert_eq!(
            lines[0],
            format!(
                "{:<34} Go to a layout (0 is model space); with no",
                "LAYOUT [number | name]"
            )
        );
        assert!(lines.len() > 1);
        for l in &lines[1..] {
            assert!(l.starts_with(&" ".repeat(35)), "{l:?}");
        }
        assert!(lines.iter().all(|l| l.chars().count() <= 80), "{lines:?}");
    }

    #[test]
    fn a_long_word_is_cut_and_the_rest_packs() {
        assert_eq!(wrap_words("abcdefghij k", 4), vec!["abcd", "efgh", "ij k"]);
    }
}

/// `text` split into lines of at most `width` characters at its spaces; a
/// word longer than a line is cut.
fn wrap_words(text: &str, width: usize) -> Vec<String> {
    let mut lines = Vec::new();
    let mut line = String::new();
    for word in text.split_whitespace() {
        let mut word = word.to_string();
        while word.chars().count() > width {
            if !line.is_empty() {
                lines.push(std::mem::take(&mut line));
            }
            let head: String = word.chars().take(width).collect();
            word = word.chars().skip(width).collect();
            lines.push(head);
        }
        let grown = if line.is_empty() {
            word.chars().count()
        } else {
            line.chars().count() + 1 + word.chars().count()
        };
        if grown > width && !line.is_empty() {
            lines.push(std::mem::take(&mut line));
        }
        if !line.is_empty() {
            line.push(' ');
        }
        line.push_str(&word);
    }
    if !line.is_empty() {
        lines.push(line);
    }
    lines
}

pub struct App {
    tx: Sender<Msg>,
    /// The egui context, to wake the UI from a worker (set on the first frame).
    repaint: Option<egui::Context>,
    rx: Receiver<Msg>,
    loading: Option<String>,
    /// What the load in progress is doing (for the progress bar).
    progress: Option<Arc<LoadProgress>>,
    load_error: Option<String>,

    path: Option<PathBuf>,
    doc: Option<Arc<Document>>,
    geom: Geometry,
    layout: usize,
    layer_visible: Vec<bool>,
    layer_filter: String,
    left_tab: LeftTab,
    /// Where the context menu was opened, in drawing coordinates.
    menu_world: Option<P>,
    /// A screenshot of the canvas has been asked for: frames to wait (so the
    /// menu has closed), and the canvas rectangle to keep.
    shot_wait: u8,
    shot_rect: Option<Rect>,
    /// The canvas as of the last frame (what an image export captures).
    canvas_rect: Option<Rect>,
    /// The export dialog: open, what to write, which version, selection only.
    export_open: bool,
    export_format: ExportFormat,
    export_version: behin_dwg::Version,
    export_selection: bool,
    export_light: bool,
    layer_sort: LayerSort,
    /// The command line: what is typed, what was said, what was run (for
    /// the arrow keys), and where the arrow keys are in that, focus requested.
    cmd_input: String,
    cmd_log: Vec<LogLine>,
    /// Bumped whenever the log changes, for `cmd_text`.
    cmd_log_rev: u64,
    /// The log as the popup's text: the log's revision and the column count it
    /// was wrapped to, and the text.
    cmd_text: (u64, usize, String),
    cmd_recall: Vec<String>,
    cmd_at: Option<usize>,
    /// The Tab cycle through the matches of the text it began from.
    cmd_cycle: Option<CmdCycle>,
    cmd_focus: bool,
    cmd_select_pending: bool,
    export_paper: usize,
    /// GeoJSON: the drawing's coordinate system (EPSG code or PROJ string),
    /// whether to reproject to WGS 84, the units factor, closed polylines as
    /// polygons, and the UTM zone helper.
    export_crs: String,
    export_geo_wgs84: bool,
    export_geo_out: String,
    export_geo_scale: f64,
    export_geo_polys: bool,
    export_utm_zone: u32,
    export_utm_south: bool,
    /// A short message for the status bar.
    note: Option<(String, std::time::Instant)>,
    /// Bounds of the drawing in each layout, by layout index.
    layout_extents: Vec<Option<[f64; 4]>>,
    /// Focus the tree's search box on the next frame.
    focus_find: bool,
    /// The tree was built before the fonts were scanned: rebuild it once.
    tree_fonts_ready: bool,
    show_help: bool,
    fullscreen: bool,
    /// What the current view draws: its top-level entities, and what they
    /// were made from (entities in block definitions, and the blocks
    /// themselves). These can be highlighted and zoomed to.
    top_entities: std::collections::HashSet<u64>,
    /// The scene and the (entity, source) of every shape `top_entities`,
    /// `shown` and the scripts were worked out from: a turn of the view
    /// makes the same shapes again, and those are not worked out again.
    shown_key: Option<ShownKey>,
    shown: std::collections::HashSet<u64>,
    /// For a selected block: the top-level entities that draw it. Kept for
    /// one selection and view.
    sel_users: std::collections::HashSet<u64>,
    sel_users_key: (Option<u64>, u64),
    /// The rest of a selection of several objects (`selected` is the last
    /// one chosen, the one the Details show), and the `selected` it goes
    /// with: a different `selected` drops it.
    also: std::collections::HashSet<u64>,
    also_of: Option<u64>,
    also_ver: u64,
    /// The CPU build of the current view (for picking and fitting), when the
    /// drawing's surfaces are on the GPU. Keyed by layout, view and shading.
    cpu_cache: std::cell::RefCell<Option<(CpuKey, Arc<Geometry>)>>,
    /// The key of the CPU build running on a worker, if any.
    cpu_building: std::cell::Cell<Option<CpuKey>>,
    /// The decoded fields shown for the selected object (handle, text).
    decoded_text: std::cell::RefCell<Option<(u64, Arc<String>)>>,
    /// Where each object was last found to be drawn: handle to (the
    /// geometry's version, bounds). Asked for every frame (the buttons, the
    /// details), and a pass over every triangle of a heavy drawing is not
    /// something to repeat.
    bounds_cache: BoundsCache,
    /// A click waiting for the CPU build: where, and whether it picks inside.
    pick_waiting: Option<([f64; 2], bool)>,
    /// The object tree (built when first shown), which rows are open, and
    /// the search text.
    tree: Option<Arc<crate::scene::Tree>>,
    tree_open: std::collections::HashSet<usize>,
    tree_filter: String,
    /// The find syntax is shown (toggled by the "?" button).
    find_help: bool,

    view: View,
    goal: Goal,
    paint_cache: Option<(PaintKey, Vec<EShape>)>,
    gpu: Option<GpuState>,
    /// The GPU's state while the CPU draws (View > GPU drawing): kept, as
    /// its GL resources are made once; `None` without a GL context.
    gpu_parked: Option<GpuState>,
    /// A finished load waiting for one frame with the full bar.
    finishing: Option<(PathBuf, Result<Loaded, String>)>,
    finishing_frames: u8,
    /// `DWGVIEW_SHOT=file.png`: save the window after the drawing is up.
    auto_shot: Option<(PathBuf, u32)>,
    geom_version: u64,
    /// Bumped only when the primitives change (not when fonts go live),
    /// which is all the GPU buffers depend on.
    scene_version: u64,
    /// GPU buffers a worker built with the geometry shown, for `sync_gpu`
    /// (see [`Prebuilt`]).
    prebuilt: Option<Box<Prebuilt>>,
    last_view: ([f64; 2], f64),
    view_moved: std::time::Instant,
    /// The last frame drawn, kept on the GPU (see `paint`).
    snapshot: Option<Snap>,
    /// View > Fast zoom: zooming in shows that frame, scaled (for very
    /// large drawings). Saved with the settings.
    fast_zoom: bool,
    /// `DWGVIEW_PROFILE=1`: a scripted pan and zoom with timings on stderr.
    prof: Option<Prof>,
    /// Fonts handed to egui so far, and what each drawing font resolved to
    /// (`None`: not installed, use the default).
    font_defs: egui::FontDefinitions,
    font_known: std::collections::HashMap<FontSpec, Option<FontSlot>>,
    /// The slots by font id, as live in egui.
    font_slots: Vec<Option<FontSlot>>,
    /// Slots whose fonts egui picks up next frame.
    font_pending: Option<Vec<Option<FontSlot>>>,
    fonts_dirty: bool,
    /// Folders searched for SHX stroke fonts (kept between runs).
    shx_dirs: Vec<std::path::PathBuf>,
    /// Scripts the open drawing's text uses beyond what the default fonts
    /// cover, and the ones whose fallback font is already in egui.
    scripts_needed: std::collections::HashSet<crate::fonts::Script>,
    scripts_done: std::collections::HashSet<crate::fonts::Script>,
    /// What was found for the fonts of the open drawing.
    font_notes: Vec<Diagnostic>,
    font_notes_by_spec: std::collections::HashMap<FontSpec, Diagnostic>,
    /// Apply the next fit at once instead of gliding (a new drawing).
    snap: bool,
    fit_pending: Option<[f64; 4]>,
    /// The opening animation: waiting for the first fit, then running from
    /// (start time, the fitted scale).
    intro_pending: bool,
    intro: Option<(std::time::Instant, f64)>,
    fit_all: bool,
    selected: Option<u64>,
    /// The object under the pointer in the shaded view (highlighted), and the
    /// pointer and view it was picked for (a pick only when either changes).
    hovered: Option<u64>,
    hover_pick: Option<(Pos2, [f64; 5])>,
    cursor: Option<P>,

    dark: bool,
    /// Which look (see `theme::ThemeKind`), on top of the dark or light
    /// background.
    theme: crate::theme::ThemeKind,
    show_layers: bool,
    show_details: bool,
    show_diagnostics: bool,
    /// A plain click selects what is inside an INSERT (its part) rather than
    /// the INSERT; Alt+click does the other.
    select_inside: bool,
    /// Isolating the selection: only it (and what goes with it) is drawn.
    isolated: bool,
    /// The view history: the views to go back to, and to go forward to again.
    view_back: Vec<ViewState>,
    view_forward: Vec<ViewState>,
    /// The view as it last settled (what undo returns to), and the view last
    /// seen with when it changed.
    view_committed: Option<ViewState>,
    view_seen: Option<(ViewState, std::time::Instant)>,
    /// The last comparison with another file, and its window.
    compare: Option<CompareView>,
    show_compare: bool,
    /// The measure tool: on, and its points (two make a measurement).
    measuring: bool,
    measure: Vec<P>,
    /// The cube face a drag began on: it stays lit while the drag lasts.
    cube_drag_face: Option<&'static str>,
    /// A click on a cube face: the cube turns from the first angle to the
    /// second over a moment (the drawing itself goes to the view at once).
    cube_anim: Option<CubeAnim>,
    /// The cube's labels as triangles (empty until the font is known, or if
    /// there is none: the labels are then drawn as text).
    cube_glyphs: Vec<CubeGlyph>,
    cube_glyphs_done: bool,
    /// Panes collapsed to a thin strip with a restore button.
    min_layers: bool,
    min_details: bool,
    min_diagnostics: bool,
    show_about: bool,
    /// The section plane (axis, offset, flipped), if one is set, and its window.
    section: Option<Section>,
    show_section: bool,
    /// Where the drawing is looked at from: azimuth and elevation in
    /// degrees (see `Affine::view`). The default is the plan view.
    view_angle: (f64, f64),
    /// The View angle pane under the details.
    show_view: bool,
    /// Surfaces drawn filled and shaded instead of as edges.
    shaded: bool,
    /// Light the surfaces as metal (the GPU view).
    metallic: bool,
    /// The view saved in the file: the point looked at, the view centre
    /// relative to it, and the height; and the angle it was saved with.
    saved_view: Option<([f64; 3], [f64; 2], f64)>,
    saved_angle: (f64, f64),
    /// Go to the saved view on the next frame (when the canvas size is known).
    want_saved: bool,
    /// A view is being built on a worker (heavy drawings): the geometry
    /// shown is the previous one until it arrives.
    building: bool,
    /// The height the View angle pane took when it was last shown.
    view_pane_height: f32,
    /// Which theme (kind, and dark or not) the style was last set for.
    themed: Option<(crate::theme::ThemeKind, bool)>,
    /// The view (layout, angle, centre, scale) before an isolate or hide:
    /// showing everything again returns to it.
    pre_isolate: Option<PreIsolate>,
    /// Where the view centre goes once the build of a turned view arrives:
    /// until then the old angle is still drawn, and moving the centre now
    /// would make it jump.
    turn_center: Option<[f64; 2]>,
    /// The point an orbit drag turns the drawing about, fixed when the drag
    /// starts so that it cannot wander while the angle changes.
    orbit_pivot: Option<[f64; 3]>,
    orbiting: bool,
    /// The group of layers with nothing in the layout is unfolded.
    empty_layers_open: bool,
    build_gen: u64,
    /// How long the last view took to build, in ms: a heavy one is built
    /// off the UI thread next time.
    last_build_ms: f64,
    min_view: bool,
    /// Whether model space has depth (None: not built yet).
    model_3d: Option<bool>,
    /// An orbit in progress: the angle to build next, and when one was last built.
    orbit_pending: Option<(f64, f64)>,
    orbit_built: std::time::Instant,
    /// When the view was last turned on the GPU (see `turn_on_gpu`): the
    /// shapes are built in full once it has rested a moment.
    turn_settle: Option<std::time::Instant>,
    /// The drag so far (while Shift is held), and the axis it is locked to.
    drag_travel: egui::Vec2,
    drag_lock: Option<DragLock>,
    /// The sliders' value while one is being dragged.
    angle_draft: Option<(f64, f64)>,
    sev_filter: [bool; 3],
}

/// The narrowest a side panel is kept, in points.
const PANEL_MIN_W: f32 = 120.0;
/// The widest a side panel is allowed, in points.
const PANEL_MAX_W: f32 = 650.0;
/// The command bar's Tab highlight: horizontal padding, and corner radius.
const HINT_PILL_PAD: f32 = 7.0;
const HINT_PILL_RADIUS: u8 = 6;
/// The narrowest the view (the canvas between the panels) is kept.
const CANVAS_MIN_W: f32 = 150.0;

/// The widest a side panel can be: the screen less the other side panel
/// (`others`, its width last frame) and the view's minimum width.
fn side_panel_max(ctx: &egui::Context, others: &[&str]) -> f32 {
    let other = others
        .iter()
        .filter_map(|n| egui::containers::panel::PanelState::load(ctx, egui::Id::new(*n)))
        .map(|st| st.rect.width())
        .fold(0.0, f32::max);
    (ctx.content_rect().width() - other - CANVAS_MIN_W).clamp(PANEL_MIN_W, PANEL_MAX_W)
}

impl App {
    pub fn new(_cc: &eframe::CreationContext<'_>, path: Option<PathBuf>) -> Self {
        // The window's decorations are drawn by winit, which picks light or dark
        // at creation with a 100 ms query that can miss; set them from the
        // desktop's own preference once the window exists.
        if let Some(dark) = crate::theme::system_prefers_dark() {
            use eframe::egui::{SystemTheme, ViewportCommand};
            let theme = if dark {
                SystemTheme::Dark
            } else {
                SystemTheme::Light
            };
            _cc.egui_ctx
                .send_viewport_cmd(ViewportCommand::SetTheme(theme));
        }
        let (tx, rx) = channel();
        let mut app = App {
            tx,
            rx,
            loading: None,
            progress: None,
            load_error: None,
            path: None,
            doc: None,
            geom: Geometry::default(),
            layout: 0,
            layer_visible: Vec::new(),
            layer_filter: String::new(),
            left_tab: LeftTab::Layers,
            menu_world: None,
            shot_wait: 0,
            shot_rect: None,
            canvas_rect: None,
            export_open: false,
            export_format: ExportFormat::Dwg,
            export_version: behin_dwg::Version::R2018,
            export_selection: false,
            export_light: true,
            layer_sort: match std::env::var("DWGVIEW_LAYERSORT").as_deref() {
                Ok("name") => LayerSort::Name,
                Ok("count") => LayerSort::Count,
                _ => LayerSort::File,
            },
            cmd_input: String::new(),
            cmd_log: Vec::new(),
            cmd_log_rev: 0,
            cmd_text: (u64::MAX, 0, String::new()),
            cmd_recall: Vec::new(),
            cmd_at: None,
            cmd_cycle: None,
            cmd_focus: false,
            cmd_select_pending: false,
            export_paper: 0,
            export_crs: String::new(),
            export_geo_wgs84: true,
            export_geo_out: "EPSG:4326".to_string(),
            export_geo_scale: 1.0,
            export_geo_polys: true,
            export_utm_zone: 39,
            export_utm_south: false,
            note: None,
            layout_extents: Vec::new(),
            focus_find: false,
            tree_fonts_ready: false,
            show_help: false,
            fullscreen: false,
            top_entities: std::collections::HashSet::new(),
            shown_key: None,
            shown: std::collections::HashSet::new(),
            sel_users: std::collections::HashSet::new(),
            sel_users_key: (None, u64::MAX),
            also: std::collections::HashSet::new(),
            also_of: None,
            also_ver: 0,
            cpu_cache: std::cell::RefCell::new(None),
            cpu_building: std::cell::Cell::new(None),
            decoded_text: Default::default(),
            bounds_cache: Default::default(),
            pick_waiting: None,
            tree: None,
            tree_open: std::collections::HashSet::new(),
            tree_filter: String::new(),
            find_help: false,
            view: View {
                center: [0.0, 0.0],
                scale: 1.0,
            },
            paint_cache: None,
            auto_shot: std::env::var_os("DWGVIEW_SHOT").map(|p| (PathBuf::from(p), 0)),
            finishing: None,
            finishing_frames: 0,
            gpu_parked: None,
            gpu: _cc
                .gl
                .as_ref()
                .and_then(|gl| crate::gpu::GlShared::new(gl))
                .map(|shared| GpuState {
                    shared,
                    index: None,
                    built_for: None,
                    version: 0,
                    layers_hash: u64::MAX,
                    sel: None,
                    sel_gpu: None,
                    sel_version: 0,
                    world_for: None,
                    world_sel: None,
                    world_sel_gen: 0,
                }),
            geom_version: 0,
            scene_version: 0,
            prebuilt: None,
            last_view: ([0.0; 2], 1.0),
            view_moved: std::time::Instant::now() - SETTLE,
            snapshot: None,
            fast_zoom: std::env::var_os("DWGVIEW_FASTZOOM").is_some(),
            prof: std::env::var_os("DWGVIEW_PROFILE").map(|_| Prof::default()),
            font_defs: egui::FontDefinitions::default(),
            font_known: std::collections::HashMap::new(),
            font_slots: Vec::new(),
            font_pending: None,
            fonts_dirty: false,
            shx_dirs: Vec::new(),
            scripts_needed: std::collections::HashSet::new(),
            scripts_done: std::collections::HashSet::new(),
            font_notes: Vec::new(),
            font_notes_by_spec: std::collections::HashMap::new(),
            goal: Goal {
                scale: 1.0,
                center: [0.0, 0.0],
                anchor: None,
            },
            snap: false,
            fit_pending: None,
            intro_pending: false,
            intro: None,
            fit_all: false,
            selected: None,
            hovered: None,
            hover_pick: None,
            cursor: None,
            dark: true,
            theme: crate::theme::ThemeKind::Classic,
            show_layers: true,
            show_details: true,
            show_diagnostics: true,
            select_inside: false,
            isolated: false,
            measuring: false,
            compare: None,
            view_back: Vec::new(),
            view_forward: Vec::new(),
            view_committed: None,
            view_seen: None,
            show_compare: false,
            measure: Vec::new(),
            cube_drag_face: None,
            cube_anim: None,
            cube_glyphs: Vec::new(),
            cube_glyphs_done: false,
            min_layers: false,
            min_details: false,
            min_diagnostics: false,
            show_about: false,
            section: None,
            show_section: false,
            view_angle: PLAN_VIEW,
            show_view: true,
            shaded: false,
            metallic: std::env::var_os("DWGVIEW_FLAT").is_none(),
            saved_view: None,
            saved_angle: PLAN_VIEW,
            want_saved: false,
            building: false,
            view_pane_height: 330.0,
            themed: None,
            pre_isolate: None,
            turn_center: None,
            orbit_pivot: None,
            orbiting: false,
            empty_layers_open: false,
            repaint: None,
            build_gen: 0,
            last_build_ms: 0.0,
            min_view: false,
            model_3d: None,
            orbit_pending: None,
            orbit_built: std::time::Instant::now(),
            turn_settle: None,
            drag_travel: egui::Vec2::ZERO,
            drag_lock: None,
            angle_draft: None,
            sev_filter: [true; 3],
        };
        if _cc
            .storage
            .and_then(|s| s.get_string("fast_zoom"))
            .as_deref()
            == Some("1")
        {
            app.fast_zoom = true;
        }
        if let Some(saved) = _cc.storage.and_then(|s| s.get_string("shx_dirs")) {
            app.shx_dirs = saved
                .lines()
                .filter(|l| !l.is_empty())
                .map(std::path::PathBuf::from)
                .collect();
        }
        if let Some(kind) = _cc
            .storage
            .and_then(|s| s.get_string("theme"))
            .as_deref()
            .and_then(crate::theme::ThemeKind::parse)
        {
            app.theme = kind;
        }
        // Debug: start with panes minimised / the About window open.
        if let Ok(ui) = std::env::var("DWGVIEW_UI") {
            app.min_layers = ui.contains("min-left");
            app.min_details = ui.contains("min-right");
            app.min_diagnostics = ui.contains("min-bottom");
            app.show_about = ui.contains("about");
            if ui.contains("findhelp") {
                app.left_tab = LeftTab::Objects;
                app.find_help = true;
            }
            app.cmd_focus = ui.contains("cmdfocus");
            if ui.contains("light") {
                app.dark = false;
            }
            if ui.contains("modern") {
                app.theme = crate::theme::ThemeKind::Modern;
            }
            app.shaded = ui.contains("shaded");
        }
        // `DWGVIEW_NOGPU=1`: start with the CPU drawing.
        if std::env::var_os("DWGVIEW_NOGPU").is_some() {
            app.gpu_parked = app.gpu.take();
        }
        if let Some(p) = path {
            app.load(&_cc.egui_ctx, p);
        }
        app
    }

    /// Whether this machine can draw on the GPU at all (a GL context).
    fn gpu_available(&self) -> bool {
        self.gpu.is_some() || self.gpu_parked.is_some()
    }

    /// Draws on the GPU or on the CPU (egui's shapes) from now on, at any
    /// time: the drawing is built again, as the two build it differently
    /// (the GPU leaves surfaces to its depth buffer).
    fn set_gpu(&mut self, on: bool) {
        if on == self.gpu.is_some() {
            return;
        }
        if on {
            let Some(mut g) = self.gpu_parked.take() else {
                return;
            };
            // Whatever was built before is out of date: made again.
            g.index = None;
            g.built_for = None;
            g.layers_hash = u64::MAX;
            g.sel = None;
            g.sel_gpu = None;
            g.world_for = None;
            g.world_sel = None;
            self.gpu = Some(g);
        } else {
            self.gpu_parked = self.gpu.take();
        }
        self.paint_cache = None;
        self.snapshot = None;
        self.rebuild();
    }

    /// Scripted view changes for `DWGVIEW_PROFILE`: 60 frames of panning,
    /// 60 zooming in and 60 out, then the timings and exit.
    fn profile_step(&mut self, ctx: &egui::Context) {
        if let Some((path, frame)) = self.auto_shot.take() {
            ctx.request_repaint();
            let ready = self.has_geometry() && self.progress.is_none();
            let mut frame = frame;
            if ready {
                frame += 1;
                // DWGVIEW_ZOOM at frame 40; DWGVIEW_MOVESHOT just before
                // the shot, so it is of a frame that moves (the snapshot).
                let zoom = match frame {
                    40 => std::env::var("DWGVIEW_ZOOM").ok(),
                    149 => std::env::var("DWGVIEW_MOVESHOT").ok(),
                    _ => None,
                };
                if let Some(z) = zoom {
                    // "factor,dx,dy": zoom about the fitted centre, offset
                    // by fractions of the fitted view's width.
                    let v: Vec<f64> = z.split(',').filter_map(|t| t.parse().ok()).collect();
                    if let [k, dx, dy] = v[..] {
                        let w = 800.0 / self.view.scale;
                        self.view.center[0] += w * dx;
                        self.view.center[1] += w * dy;
                        self.view.scale *= k;
                        self.goal.center = self.view.center;
                        self.goal.scale = self.view.scale;
                        self.goal.anchor = None;
                        self.fit_pending = None;
                    }
                }
                if frame == 41
                    && let Ok(at) = std::env::var("DWGVIEW_CLICK")
                {
                    // "x,y": select what is there (in the view), and say what it is.
                    let v: Vec<f64> = at.split(',').filter_map(|t| t.parse().ok()).collect();
                    if let [x, y] = v[..] {
                        for inside in [false, true] {
                            self.select_at([x, y], inside);
                            let info = self.selected.and_then(|h| {
                                self.doc
                                    .as_ref()
                                    .and_then(|d| d.object(h).map(|o| o.type_name.clone()))
                            });
                            eprintln!(
                                "CLICK inside={inside} selected {:X?} {:?}",
                                self.selected, info
                            );
                        }
                    }
                }
                if frame == 42
                    && let Ok(m) = std::env::var("DWGVIEW_MEASURE")
                {
                    // "x1,y1,x2,y2": measure between two points (in the view).
                    let v: Vec<f64> = m.split(',').filter_map(|t| t.parse().ok()).collect();
                    if let [x1, y1, x2, y2] = v[..] {
                        self.measuring = true;
                        self.measure = vec![[x1, y1], [x2, y2]];
                    }
                }
                if frame == 80
                    && let Ok(s) = std::env::var("DWGVIEW_SECTION")
                {
                    // "axis,fraction,flip": 0/1/2 for X/Y/Z, the offset as a fraction of the extent.
                    let v: Vec<f64> = s.split(',').filter_map(|t| t.parse().ok()).collect();
                    if let [k, f, flip] = v[..]
                        && let Some(wv) = &self.geom.world
                    {
                        let k = k as usize;
                        let b = wv.scene.bbox;
                        self.section = Some(Section {
                            axis: k,
                            at: b[k] + f * (b[k + 3] - b[k]),
                            flip: flip != 0.0,
                        });
                    }
                }
                if frame == 42 && std::env::var_os("DWGVIEW_ISOLATE").is_some() {
                    self.toggle_isolate();
                }
                // `DWGVIEW_GPU=off` / `on`: switch the drawing at frame 20 (as the View menu does).
                if frame == 20
                    && let Ok(v) = std::env::var("DWGVIEW_GPU")
                {
                    self.set_gpu(v == "on");
                }
                if frame == 40 && std::env::var_os("DWGVIEW_SHADE").is_some() {
                    // Through the Shaded button's path (which rebuilds the drawing).
                    self.set_shaded(true);
                }
                if frame == 30
                    && let Ok(path) = std::env::var("DWGVIEW_SVG")
                    && let Some(doc) = self.doc.clone()
                {
                    let angle = if self.layout == 0 {
                        self.view_angle
                    } else {
                        PLAN_VIEW
                    };
                    let pdf = path.ends_with(".pdf");
                    let r = vector_export(
                        &doc,
                        self.layout,
                        angle,
                        None,
                        false,
                        self.layer_visible.clone(),
                        doc.font_specs(),
                        pdf.then_some("A3"),
                        None,
                    );
                    if let Some((t, n)) = r {
                        let _ = std::fs::write(&path, t);
                        eprintln!("SVG {n} shapes -> {path}");
                    }
                }
                if frame == 30
                    && let Ok(cmds) = std::env::var("DWGVIEW_CMD")
                {
                    // "cmd;cmd": run command lines as if typed.
                    for line in cmds.split(';') {
                        self.say(&format!("Command: {}", line.trim()));
                        self.run_command(ctx, line.trim());
                    }
                }
                if frame == 30
                    && let Ok(path) = std::env::var("DWGVIEW_GEOJSON")
                    && let Some(doc) = self.doc.clone()
                {
                    // DWGVIEW_GEOJSON=out.geojson DWGVIEW_CRS=EPSG:32639
                    let d2 = doc.clone();
                    let opts = crate::geojson::GeoOptions {
                        source: std::env::var("DWGVIEW_CRS").unwrap_or_default(),
                        target: std::env::var_os("DWGVIEW_KEEPCRS").is_none().then(|| {
                            std::env::var("DWGVIEW_OUT").unwrap_or_else(|_| "EPSG:4326".to_string())
                        }),
                        scale: 1.0,
                        polygons: true,
                        layer_names: doc.layers.iter().map(|l| l.name.clone()).collect(),
                        layer_visible: self.layer_visible.clone(),
                        type_of: Box::new(move |h| {
                            d2.object(h).map_or(String::new(), |o| o.type_name.clone())
                        }),
                    };
                    let kml = path.ends_with(".kml") || path.ends_with(".kmz");
                    let r = if kml {
                        kml_text(&doc, None, &opts, "drawing").map(|(t, n)| {
                            (
                                if path.ends_with(".kmz") {
                                    crate::kml::kmz(t.as_bytes())
                                } else {
                                    t.into_bytes()
                                },
                                n,
                            )
                        })
                    } else {
                        geojson_text(&doc, None, &opts).map(|(t, n)| (t.into_bytes(), n))
                    };
                    match r {
                        Ok((t, n)) => {
                            let _ = std::fs::write(&path, t);
                            eprintln!("GEOJSON {n} features -> {path}");
                        }
                        Err(e) => eprintln!("GEOJSON error: {e}"),
                    }
                }
                if frame == 40 && std::env::var_os("DWGVIEW_FIT").is_some() {
                    self.intro = None;
                    self.fit_all = true;
                    self.snap = true;
                }
                static ZOOMED: std::sync::atomic::AtomicBool =
                    std::sync::atomic::AtomicBool::new(false);
                if frame >= 40
                    && !self.want_saved
                    && !self.fit_all
                    && std::env::var_os("DWGVIEW_ZOOMSEL").is_some()
                    && !ZOOMED.swap(true, std::sync::atomic::Ordering::Relaxed)
                {
                    let b = self.selected.and_then(|h| self.bounds_of(h));
                    self.zoom_to(b);
                    self.snap = true;
                    if std::env::var("DWGVIEW_ZOOMSEL").is_ok_and(|v| v == "2") {
                        self.selected = None;
                    }
                }
                if frame == 40
                    && let Ok(at) = std::env::var("DWGVIEW_AT")
                {
                    // "x,y,scale": centre on a drawing point at that many pixels a unit.
                    let v: Vec<f64> = at.split(',').filter_map(|t| t.parse().ok()).collect();
                    if let [x, y, s] = v[..] {
                        self.intro = None;
                        self.view.center = [x, y];
                        self.view.scale = s;
                        self.goal.center = self.view.center;
                        self.goal.scale = self.view.scale;
                        self.goal.anchor = None;
                        self.fit_pending = None;
                    }
                }
                if frame == 150 {
                    if std::env::var_os("DWGVIEW_FITDBG").is_some() {
                        eprintln!(
                            "view {:?} scale {} geom.bounds {:?} sel {:?} bounds_of {:?} angle {:?} world.k {:?}",
                            self.view.center,
                            self.view.scale,
                            self.geom.bounds,
                            self.selected,
                            self.selected.and_then(|h| self.bounds_of(h)),
                            self.view_angle,
                            self.geom.world.as_ref().map(|w| w.offset([0.0, 0.0]))
                        );
                    }
                    ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(
                        egui::UserData::default(),
                    ));
                }
            }
            let images: Vec<Arc<egui::ColorImage>> = ctx.input(|i| {
                i.events
                    .iter()
                    .filter_map(|e| match e {
                        egui::Event::Screenshot { image, .. } => Some(image.clone()),
                        _ => None,
                    })
                    .collect()
            });
            if let Some(img) = images.first() {
                let rgba: Vec<u8> = img.pixels.iter().flat_map(|c| c.to_array()).collect();
                let _ = image::save_buffer(
                    &path,
                    &rgba,
                    img.size[0] as u32,
                    img.size[1] as u32,
                    image::ColorType::Rgba8,
                );
                std::process::exit(0);
            }
            self.auto_shot = Some((path, frame));
            return;
        }
        let Some(mut p) = self.prof.take() else {
            return;
        };
        ctx.request_repaint();
        // DWGVIEW_SPIN turns model space: a file saved in a paper layout is
        // switched to it first, and the frames count from when it is built
        // and fitted (the fit waits for a CPU copy of one angle).
        if std::env::var_os("DWGVIEW_SPIN").is_some()
            && p.spin.is_none()
            && (self.layout != 0 || self.building || self.fit_all || self.want_saved)
        {
            if self.layout != 0 && self.progress.is_none() {
                self.switch_layout(0);
            }
            p.frame = 0;
            p.last = None;
            p.frame_ms.clear();
        }
        let ready = self.has_geometry() && self.progress.is_none();
        if ready {
            let now = std::time::Instant::now();
            if let Some(l) = p.last {
                p.frame_ms.push(now.duration_since(l).as_secs_f64() * 1e3);
            }
            p.last = Some(now);
            p.frame += 1;
            // DWGVIEW_CLICK=x,y with DWGVIEW_PROFILE: select there early on,
            // so the frames timed are those of a drawing with a selection.
            if p.frame == 8
                && let Ok(at) = std::env::var("DWGVIEW_CLICK")
            {
                let v: Vec<f64> = at.split(',').filter_map(|t| t.parse().ok()).collect();
                if let [x, y] = v[..] {
                    self.select_at([x, y], true);
                    eprintln!("PROFILE selected {:X?}", self.selected);
                }
            }
            // Let the fit glide finish first.
            if p.frame > 40 && std::env::var_os("DWGVIEW_SPIN").is_some() {
                // DWGVIEW_SPIN: turn the view 2 degrees a frame for 120 frames.
                let k = p.frame - 40;
                if k <= 120 {
                    let (az, el) = *p.spin.get_or_insert(self.view_angle);
                    self.turn_to((az + 2.0 * k as f64, el));
                    p.update_ms.push(0.0);
                } else {
                    p.report("frame (spin)", &p.frame_ms[40..]);
                    p.report("update()", &p.update_ms);
                    std::process::exit(0);
                }
            } else if p.frame > 40 {
                let (c0, s0) = *p.base.get_or_insert((self.view.center, self.view.scale));
                let k = p.frame - 40;
                let w = 800.0 / s0;
                let (c, s) = match k {
                    0..60 => ([c0[0] + w * 0.005 * k as f64, c0[1]], s0 * 4.0),
                    60..120 => (c0, s0 * 1.05f64.powi(k as i32 - 60)),
                    120..180 => (c0, s0 * 1.05f64.powi(180 - k as i32)),
                    _ => {
                        p.report("frame", &p.frame_ms[40..]);
                        p.report("build_shapes", &p.build_ms);
                        p.report("update()", &p.update_ms);
                        p.report("painter.extend", &p.extend_ms);
                        let vs: Vec<f64> = p.verts.iter().step_by(2).copied().collect();
                        let is: Vec<f64> = p.verts.iter().skip(1).step_by(2).copied().collect();
                        p.report("kvertices", &vs);
                        p.report("kindices", &is);
                        {
                            let mut c = std::collections::BTreeMap::<String, (usize, usize)>::new();
                            for pr in &self.geom.prims {
                                let (k, n) = match &pr.shape {
                                    Shape::Poly { pts, .. } => (
                                        if pr.dashing.is_some() {
                                            "poly-dashed"
                                        } else {
                                            "poly"
                                        }
                                        .to_string(),
                                        pts.len(),
                                    ),
                                    Shape::Fill(p) => ("fill".into(), p.len()),
                                    Shape::Hatch(h) => (
                                        format!(
                                            "hatch-{}{}",
                                            if h.solid { "solid" } else { "pattern" },
                                            if h.gradient.is_some() { "-grad" } else { "" }
                                        ),
                                        h.tris.len() * 3,
                                    ),
                                    Shape::Text(_) => ("text".into(), 0),
                                    Shape::Point(_) => ("point".into(), 1),
                                    Shape::Ray { .. } => ("ray".into(), 2),
                                };
                                let e = c.entry(k).or_default();
                                e.0 += 1;
                                e.1 += n;
                            }
                            for (k, (n, v)) in c {
                                eprintln!("  {k}: {n} prims, {v} points");
                            }
                        }
                        eprintln!(
                            "prims={} shapes_in_last_frame={} callbacks={}",
                            self.geom.prims.len(),
                            self.paint_cache.as_ref().map_or(0, |c| c.1.len()),
                            self.paint_cache.as_ref().map_or(0, |c| c
                                .1
                                .iter()
                                .filter(|s| matches!(s, egui::Shape::Callback(_)))
                                .count()),
                        );
                        std::process::exit(0);
                    }
                };
                self.view.center = c;
                self.view.scale = s;
                self.goal.center = c;
                self.goal.scale = s;
                self.goal.anchor = None;
                self.fit_pending = None;
            }
        }
        self.prof = Some(p);
    }

    /// Decode a file, and build its first layout, on a worker thread.
    fn load(&mut self, ctx: &egui::Context, path: PathBuf) {
        self.loading = Some(path.display().to_string());
        let progress = Arc::new(LoadProgress::default());
        self.progress = Some(progress.clone());
        let (tx, ctx) = (self.tx.clone(), ctx.clone());
        let dirs = self.shx_dirs.clone();
        let (gpu, dark) = (self.gpu.is_some(), self.dark);
        std::thread::spawn(move || {
            let r = load_file(&path, &dirs, &progress, gpu, dark);
            let _ = tx.send(Msg::Loaded(path, Box::new(r)));
            ctx.request_repaint();
        });
    }

    fn pick_file(&mut self, ctx: &egui::Context) {
        // The dialog blocks, so it runs off the UI thread too.
        let (tx, ctx2) = (self.tx.clone(), ctx.clone());
        let dirs = self.shx_dirs.clone();
        let (gpu, dark) = (self.gpu.is_some(), self.dark);
        self.loading = Some("…".into());
        let progress = Arc::new(LoadProgress::default());
        self.progress = Some(progress.clone());
        std::thread::spawn(move || {
            let picked = rfd::FileDialog::new()
                .add_filter("CAD drawings", &["dwg", "dxf", "DWG", "DXF"])
                .add_filter("All files", &["*"])
                .pick_file();
            match picked {
                Some(path) => {
                    let r = load_file(&path, &dirs, &progress, gpu, dark);
                    let _ = tx.send(Msg::Loaded(path, Box::new(r)));
                }
                None => {
                    let _ = tx.send(Msg::Loaded(PathBuf::new(), Box::new(Err(String::new()))));
                }
            }
            ctx2.request_repaint();
        });
    }

    /// The extents of the other layouts (for the statistics), built on worker
    /// threads after the drawing is shown: a layout's model is built again for
    /// each paper layout, so this is the slow part of opening a file.
    fn extents_in_background(&self, ctx: &egui::Context, doc: &Arc<Document>, start: usize) {
        let (doc, tx, ctx) = (doc.clone(), self.tx.clone(), ctx.clone());
        std::thread::spawn(move || {
            use rayon::prelude::*;
            // Not a file with dozens of layouts: those are built when shown.
            let extents: Vec<Option<[f64; 4]>> = (0..doc.layouts.len().min(8))
                .into_par_iter()
                .map(|i| {
                    if i == start {
                        None
                    } else {
                        doc.build(i).bounds
                    }
                })
                .collect();
            let _ = tx.send(Msg::Extents(extents));
            ctx.request_repaint();
        });
    }

    fn install(&mut self, ctx: &egui::Context, path: PathBuf, r: Result<Loaded, String>) {
        self.loading = None;
        self.progress = None;
        match r {
            Err(e) if e.is_empty() => {} // dialog cancelled
            Err(e) => {
                self.load_error = Some(format!("{}: {e}", path.display()));
            }
            Ok(Loaded {
                doc,
                geom,
                shaded_at,
                gpu,
            }) => {
                self.load_error = None;
                self.layout_extents = Vec::new();
                self.layer_visible = doc.layers.iter().map(|l| l.on && !l.frozen).collect();
                let saved = doc.default_view_angle();
                let start = doc.default_layout();
                let doc = Arc::new(doc);
                self.extents_in_background(ctx, &doc, start);
                self.isolated = false;
                self.section = None;
                self.view_back.clear();
                self.view_forward.clear();
                self.view_committed = None;
                self.view_seen = None;
                self.doc = Some(doc);
                self.tree = None;
                self.tree_open.clear();
                self.layout = start;
                self.model_3d = (start == 0).then(|| geom.is_3d());
                self.selected = None;
                self.view_angle = PLAN_VIEW;
                self.angle_draft = None;
                self.building = false;
                self.build_gen += 1;
                let is_3d = geom.is_3d();
                if let Some(angle) = shaded_at {
                    self.shaded = true;
                    self.view_angle = angle;
                }
                self.set_geometry_with(geom, gpu);
                // A 3D drawing opens shaded (surfaces are what it is made of).
                // (DWGVIEW_WIREFRAME=1, for testing, keeps a 3D file as wireframe.)
                if is_3d
                    && !self.shaded
                    && shaded_at.is_none()
                    && std::env::var_os("DWGVIEW_WIREFRAME").is_none()
                {
                    self.shaded = true;
                    self.rebuild();
                }
                // The view the file was saved with (model space only).
                if let Some(angle) = saved.filter(|_| shaded_at.is_none()) {
                    self.set_view_angle(angle);
                }
                self.saved_view = self.doc.as_ref().and_then(|d| d.saved_view());
                self.saved_angle = saved.unwrap_or(PLAN_VIEW);
                // Open at the saved view (the extents if it shows nothing). The
                // saved view is of model space: a paper layout fits its sheet.
                self.fit_all = false;
                self.want_saved = start == 0;
                // Debug: DWGVIEW_SELECT=handle (hex) selects that object.
                if let Ok(v) = std::env::var("DWGVIEW_SELECT") {
                    let m: Vec<u64> = v
                        .split(',')
                        .filter_map(|t| u64::from_str_radix(t.trim(), 16).ok())
                        .collect();
                    self.set_selection(m);
                }
                // Debug: DWGVIEW_ANGLE=azimuth,elevation starts at that angle.
                if let Ok(v) = std::env::var("DWGVIEW_ANGLE") {
                    let n: Vec<f64> = v.split(',').filter_map(|t| t.parse().ok()).collect();
                    if let [az, el] = n[..] {
                        self.set_view_angle((az, el));
                    }
                }
                self.fit_all = true;
                self.snap = true;
                self.intro_pending = true;
                // A 3D model is made ready to turn on the GPU (its shapes
                // recorded, see `turn_on_gpu`) before the first drag, which
                // would otherwise wait for it. Quietly: what is shown is the
                // same view.
                if is_3d
                    && self.layout == 0
                    && self.gpu.is_some()
                    && self.geom.turn.is_none()
                    && !self.building
                {
                    self.build_gen += 1;
                    self.build_on_worker();
                }
                let name = path.file_name().map(|n| n.to_string_lossy().into_owned());
                ctx.send_viewport_cmd(egui::ViewportCommand::Title(format!(
                    "{} — DWG viewer",
                    name.unwrap_or_default()
                )));
                self.path = Some(path);
            }
        }
    }

    /// Build the view again. A drawing that took long to build last time is
    /// built on a worker thread, so the window keeps responding: the old
    /// geometry stays shown until the new one arrives (see `Msg::Built`).
    fn rebuild(&mut self) {
        let t0 = std::time::Instant::now();
        let Some(doc) = self.doc.clone() else {
            self.set_geometry(Geometry::default());
            return;
        };
        self.turn_settle = None;
        // Paper space is flat: the angle is for model space.
        let (az, el) = if self.layout == 0 {
            self.view_angle
        } else {
            PLAN_VIEW
        };
        let (layout, shaded, fast, gpu) = (
            self.layout,
            self.shaded,
            self.orbit_pending.is_some(),
            self.gpu.is_some(),
        );
        self.build_gen += 1;
        // While orbiting, a slow build is made on a worker too when the GPU
        // draws: it is the one that records the drawing for turning on the
        // GPU (see `turn_on_gpu`), after which the orbit costs nothing.
        if self.last_build_ms > 120.0 && (!fast || gpu) {
            self.building = true;
            self.build_on_worker();
            return;
        }
        self.building = false;
        self.turn_center = None;
        let geom = doc.build_view(
            layout,
            &crate::scene::Affine::view(az, el),
            shaded,
            fast,
            gpu,
        );
        let t1 = t0.elapsed();
        self.last_build_ms = t1.as_secs_f64() * 1e3;
        self.set_geometry(geom);
        if std::env::var_os("DWGVIEW_PROFILE").is_some() {
            eprintln!(
                "rebuild: build {:.0} ms, set_geometry {:.0} ms ({} prims)",
                t1.as_secs_f64() * 1e3,
                (t0.elapsed() - t1).as_secs_f64() * 1e3,
                self.geom.prims.len()
            );
        }
    }

    /// Build the view (as it is now) on a worker thread, the generation
    /// `build_gen`: it replaces the geometry when it arrives, unless another
    /// build was started meanwhile (see `Msg::Built`).
    fn build_on_worker(&mut self) {
        let Some(doc) = self.doc.clone() else {
            return;
        };
        let (az, el) = if self.layout == 0 {
            self.view_angle
        } else {
            PLAN_VIEW
        };
        let (layout, shaded, fast, gpu) = (
            self.layout,
            self.shaded,
            self.orbit_pending.is_some(),
            self.gpu.is_some(),
        );
        // The ink of the layout built (a new layout starts a new build).
        let (ink, n_layers) = (self.ink_dark(), self.layer_visible.len());
        let gen_ = self.build_gen;
        let (tx, ctx) = (self.tx.clone(), self.repaint.clone());
        std::thread::spawn(move || {
            let t = std::time::Instant::now();
            let g = background_pool().install(|| {
                doc.build_view(
                    layout,
                    &crate::scene::Affine::view(az, el),
                    shaded,
                    fast,
                    gpu,
                )
            });
            let pre = gpu.then(|| Box::new(Prebuilt::new(&g, n_layers, ink)));
            let _ = tx.send(Msg::Built(
                gen_,
                Box::new(g),
                pre,
                t.elapsed().as_secs_f64() * 1e3,
            ));
            if let Some(c) = ctx {
                c.request_repaint();
            }
        });
    }

    /// Draw surfaces filled and shaded, or as edges. The drawing is built
    /// again; the zoom stays.
    fn set_shaded(&mut self, shaded: bool) {
        if self.shaded != shaded {
            self.shaded = shaded;
            self.rebuild();
        }
    }

    /// Go back to the view the file was saved with: its angle and its extent.
    fn restore_saved_view(&mut self) {
        let mut changed = false;
        if self.layout != 0 {
            self.layout = 0;
            changed = true;
            // Another layout holds other objects.
            self.selected = None;
        }
        if self.view_angle != self.saved_angle {
            self.view_angle = self.saved_angle;
            self.measure.clear();
            changed = true;
        }
        if changed {
            // A turn alone keeps the selection: it is an object, not a place
            // on the screen.
            self.rebuild();
        }
        self.angle_draft = None;
        self.fit_all = false;
        self.want_saved = true;
    }

    /// Look from another direction: the drawing is built again through the
    /// projection, turned about the centre of the screen.
    fn set_view_angle(&mut self, angle: (f64, f64)) {
        if self.view_angle == angle {
            return;
        }
        // The selection stays: it is an entity, not a place on the screen.
        self.turn_to(angle);
    }

    /// Look from `angle`, turning the drawing about what is at the centre of
    /// the screen (at the middle depth of the drawing): the zoom stays and
    /// that point stays where it is.
    fn turn_to(&mut self, angle: (f64, f64)) {
        use crate::scene::Affine;
        let old = Affine::view(self.view_angle.0, self.view_angle.1);
        let mid = self.geom.depth.map_or(0.0, |d| (d[0] + d[1]) / 2.0);
        // The pivot is where the line of sight through the screen centre
        // meets the drawing, at its middle height: a flat drawing far from
        // the origin, seen tilted, is not at the middle of the depth range
        // (that point is off the sheet and the drawing would swing round it).
        // Without a height range the drawing is flat at Z = 0.
        let (zlo, zhi) = match (&self.geom.world, self.geom.z_range) {
            (Some(w), r) => {
                let b = w.scene.bbox;
                let (lo, hi) = r.map_or((b[2], b[5]), |r| (r[0].min(b[2]), r[1].max(b[5])));
                (lo, hi)
            }
            (None, Some(r)) => (r[0], r[1]),
            (None, None) => (0.0, 0.0),
        };
        // A turn still being built has its centre waiting: that is where
        // the view is going, and in the angle asked for last.
        let centre = self.turn_center.unwrap_or(self.view.center);
        let world = match self.orbit_pivot {
            Some(p) => p,
            // Zoomed in on part of the drawing: turn about what is shown
            // there, at the depth of the geometry near the screen centre.
            // (A `match` guard with `if let` needs Rust 1.95+; the MSRV is 1.88.)
            None => {
                let near = if self.orbiting {
                    self.depth_near(&old, centre)
                } else {
                    None
                };
                if let Some(d) = near {
                    old.unproject(centre, d)
                } else if old.k.abs() > 0.2 {
                    // Looking along the plane the line of sight never meets it
                    // (or meets it far away): use the middle depth of the
                    // drawing instead.
                    old.unproject_at_height(centre, 0.5 * (zlo + zhi))
                        .unwrap_or_else(|| old.unproject(centre, mid))
                } else {
                    let depth = match &self.geom.world {
                        Some(w) => {
                            let b = w.scene.bbox;
                            old.apply3([
                                (b[0] + b[3]) / 2.0,
                                (b[1] + b[4]) / 2.0,
                                0.5 * (zlo + zhi),
                            ])[2]
                        }
                        None => mid,
                    };
                    old.unproject(centre, depth)
                }
            }
        };
        if self.orbiting {
            self.orbit_pivot = Some(world);
        }
        // A measurement is of the view it was made in.
        if angle != self.view_angle {
            self.measure.clear();
        }
        self.view_angle = angle;
        self.angle_draft = None;
        let view = Affine::view(angle.0, angle.1);
        if self.layout == 0 && self.turn_on_gpu(&view) {
            // Nothing built: the GPU turns the drawing.
        } else if self.orbiting && self.building {
            // A build is on its way (the one that lets the GPU turn the
            // drawing): the orbit carries on from it when it arrives.
            self.turn_settle = Some(std::time::Instant::now());
        } else if self.layout == 0
            && self.gpu.is_some()
            && self.geom.turn.is_none()
            && self.last_build_ms >= 8.0
        {
            // The first turn records the drawing (several walks of it): on
            // a worker, so the window does not stop meanwhile.
            self.turn_settle = None;
            self.build_gen += 1;
            self.building = true;
            self.build_on_worker();
        } else {
            self.rebuild();
        }
        if self.layout == 0 {
            let p = Affine::view(angle.0, angle.1).apply3(world);
            let c = [p[0], p[1]];
            if self.building {
                // Built on a worker: the old angle stays drawn until then.
                self.turn_center = Some(c);
            } else {
                self.apply_center(c);
            }
        }
    }

    /// Whether the view can be turned on the GPU (see `turn_on_gpu`).
    fn can_turn_on_gpu(&self) -> bool {
        let key = (self.gpu_scene_key(), self.ink_dark());
        self.layout == 0
            && self.lifted_template().is_some()
            && self.gpu.as_ref().is_some_and(|g| {
                g.built_for == Some(key) && g.index.as_ref().is_some_and(|i| i.lifted)
            })
    }

    /// Look through `view` without building the drawing again, when the GPU
    /// draws it lifted (see `gpu::Lifted`): the surfaces and the flat shapes
    /// the GPU draws only need the new matrix, and the few the egui path
    /// draws (text, dashed lines, points, pattern hatches) are moved here.
    /// The other shapes in `geom.prims` (what picking and the stacking read)
    /// stay as they were until the view rests (`turn_settle`).
    fn turn_on_gpu(&mut self, view: &crate::scene::Affine) -> bool {
        if !self.can_turn_on_gpu() {
            return false;
        }
        let (Some(t), Some(wv), Some(index)) = (
            self.lifted_template().cloned(),
            self.geom.world.as_ref(),
            self.gpu.as_ref().and_then(|g| g.index.clone()),
        ) else {
            return false;
        };
        let wv = crate::scene::WorldView::new(wv.scene.clone(), view);
        let mut ids: Vec<u32> = index
            .exceptions
            .iter()
            .chain(&index.text)
            .copied()
            .collect();
        ids.sort_unstable();
        for (&i, p) in ids.iter().zip(t.turn_some(&ids, view)) {
            if let Some(slot) = self.geom.prims.get_mut(i as usize) {
                *slot = p;
            }
        }
        let has_3d = !wv.scene.tris.is_empty() || !wv.scene.lines.is_empty();
        let bounds = [has_3d.then_some(wv.bounds), t.bounds_in(view)]
            .into_iter()
            .flatten()
            .reduce(|a, b| {
                [
                    a[0].min(b[0]),
                    a[1].min(b[1]),
                    a[2].max(b[2]),
                    a[3].max(b[3]),
                ]
            });
        self.geom.depth = Some(wv.depth);
        self.geom.bounds = bounds.or(self.geom.bounds);
        self.geom.world = Some(wv);
        self.geom_version += 1;
        // A build in flight is of an older angle.
        self.build_gen += 1;
        self.building = false;
        self.turn_center = None;
        self.turn_settle = Some(std::time::Instant::now());
        true
    }

    /// The depth, in the view `old`, of the surface under the screen position
    /// `centre`; else the median of the surface and line points within about
    /// 120 pixels of it.
    fn depth_near(&self, old: &crate::scene::Affine, centre: [f64; 2]) -> Option<f64> {
        let w = self.geom.world.as_ref()?;
        // What is exactly under the screen centre, when there is something.
        if let Some(d) = w.depth_at(centre, 6.0 / self.view.scale) {
            return Some(d);
        }
        let r = 120.0 / self.view.scale;
        let mut depths = Vec::new();
        let mut take = |p: [f64; 3]| {
            let q = old.apply3(p);
            if (q[0] - centre[0]).abs() <= r && (q[1] - centre[1]).abs() <= r {
                depths.push(q[2]);
            }
        };
        for t in &w.scene.tris {
            w.scene.corners(t).into_iter().for_each(&mut take);
        }
        for l in &w.scene.lines {
            take(l.a);
            take(l.b);
        }
        if depths.is_empty() {
            return None;
        }
        let mid = depths.len() / 2;
        Some(*depths.select_nth_unstable_by(mid, f64::total_cmp).1)
    }

    fn apply_center(&mut self, c: [f64; 2]) {
        self.view.center = c;
        self.goal = Goal {
            scale: self.view.scale,
            center: c,
            anchor: None,
        };
    }

    /// Take a built layout: the canvas's shapes, what can be selected, and
    /// the fonts and scripts the text needs.
    fn set_geometry(&mut self, geom: Geometry) {
        self.set_geometry_with(geom, None);
    }

    /// [`Self::set_geometry`], with the GPU buffers a worker built for it.
    fn set_geometry_with(&mut self, geom: Geometry, gpu: Option<Box<Prebuilt>>) {
        self.geom_version += 1;
        self.scene_version += 1;
        // Before anything here builds again (and shows another geometry).
        self.prebuilt = gpu.map(|p| p.shown_as(self.scene_version));
        let key = (
            geom.world.as_ref().map(|w| w.scene.id),
            geom.prims
                .iter()
                .map(|p| (p.entity, p.source))
                .collect::<Vec<_>>(),
        );
        let same_shapes = self.shown_key.as_ref() == Some(&key);
        if !same_shapes {
            self.fonts_dirty = true;
        }
        if self.layout_extents.len() <= self.layout {
            self.layout_extents.resize(self.layout + 1, None);
        }
        self.layout_extents[self.layout] = geom.bounds;
        // A 3D model space reached from a paper layout (the file opened on
        // one) is shaded when first shown, as one opened on it is.
        let first_3d_model = self.layout == 0 && self.model_3d.is_none() && geom.is_3d();
        if self.layout == 0 {
            self.model_3d = Some(geom.is_3d());
        }
        self.geom = geom;
        *self.cpu_cache.borrow_mut() = None;
        if first_3d_model && !self.shaded && std::env::var_os("DWGVIEW_WIREFRAME").is_none() {
            self.shaded = true;
            self.rebuild();
            return;
        }
        if same_shapes {
            return;
        }
        self.shown_key = Some(key);
        self.top_entities = self.geom.prims.iter().map(|p| p.entity).collect();
        if let Some(w) = &self.geom.world {
            self.top_entities.extend(w.scene.tops.iter().copied());
        }
        self.shown = self.top_entities.clone();
        self.shown.extend(self.geom.prims.iter().map(|p| p.source));
        if let Some(doc) = &self.doc {
            self.shown.extend(doc.blocks_used(&self.top_entities));
        }
        self.sel_users_key = (None, u64::MAX);
        self.scripts_needed.clear();
        for p in &self.geom.prims {
            if let Shape::Text(t) = &p.shape {
                crate::fonts::scripts_in(&t.text, &mut self.scripts_needed);
                for r in &t.extra {
                    crate::fonts::scripts_in(&r.text, &mut self.scripts_needed);
                }
            }
        }
    }

    /// Make the fonts the geometry refers to available in egui. A family
    /// handed to `set_fonts` exists from the next frame on, and drawing with
    /// an unknown family panics, so slots go live one frame later.
    fn sync_fonts(&mut self, ctx: &egui::Context) {
        if let Some(slots) = self.font_pending.take() {
            self.font_slots = slots;
            self.geom_version += 1;
        }
        if !self.fonts_dirty {
            return;
        }
        let Some(doc) = self.doc.clone() else {
            self.fonts_dirty = false;
            return;
        };
        if !crate::fonts::ready() {
            // Still scanning the installed fonts: keep the default for now.
            ctx.request_repaint_after(std::time::Duration::from_millis(150));
            return;
        }
        self.fonts_dirty = false;
        let specs = doc.font_specs();
        let mut changed = false;
        for spec in specs.iter().skip(1) {
            if self.font_known.contains_key(spec) {
                continue;
            }
            // An SHX stroke font that was found is drawn as lines by the
            // scene; it needs no font from the system.
            if let Some(path) = doc.shx_path(&spec.name) {
                self.font_notes_by_spec.insert(
                    spec.clone(),
                    Diagnostic {
                        severity: Severity::Info,
                        message: format!(
                            "font \"{}\" is the SHX font {}",
                            spec.name,
                            path.display()
                        ),
                        handle: None,
                    },
                );
                self.font_known.insert(spec.clone(), None);
                continue;
            }
            let resolved = crate::fonts::resolve(spec);
            let note = match &resolved {
                Some(f) if f.exact => None,
                Some(f) => Some(Diagnostic {
                    severity: Severity::Info,
                    message: format!(
                        "font \"{}\" is not installed; drawn with {}",
                        spec.name, f.family
                    ),
                    handle: None,
                }),
                None => Some(Diagnostic {
                    severity: Severity::Warning,
                    message: format!(
                        "font \"{}\" is not installed and no substitute was found; using the default",
                        spec.name
                    ),
                    handle: None,
                }),
            };
            if let Some(n) = note {
                self.font_notes_by_spec.insert(spec.clone(), n);
            }
            let slot = resolved.map(|f| {
                let key = format!("cad:{}|{}|{}", spec.name, spec.bold, spec.italic);
                let mut data = egui::FontData::from_owned(f.data);
                data.index = f.index;
                self.font_defs
                    .font_data
                    .insert(key.clone(), std::sync::Arc::new(data));
                // The glyphs the face lacks come from the default fonts.
                let mut chain = vec![key.clone()];
                if let Some(d) = self.font_defs.families.get(&egui::FontFamily::Proportional) {
                    chain.extend(d.iter().cloned());
                }
                let family = egui::FontFamily::Name(key.as_str().into());
                self.font_defs.families.insert(family.clone(), chain);
                changed = true;
                FontSlot {
                    family,
                    synth_italic: f.synth_italic,
                }
            });
            self.font_known.insert(spec.clone(), slot);
        }
        // Fonts for scripts the defaults lack (Arabic, Hebrew, CJK, ...). They
        // go at the end of every family, so Latin stays in the chosen face.
        let mut waiting = false;
        let needed: Vec<_> = self.scripts_needed.iter().copied().collect();
        for script in needed {
            if self.scripts_done.contains(&script) {
                continue;
            }
            match crate::fonts::fallback(script) {
                crate::fonts::Lookup::Pending => waiting = true,
                crate::fonts::Lookup::Ready(found) => {
                    self.scripts_done.insert(script);
                    match found {
                        Some(f) => {
                            let key = format!("cad-fallback:{script:?}");
                            let mut data = egui::FontData::from_owned(f.data);
                            data.index = f.index;
                            self.font_defs
                                .font_data
                                .insert(key.clone(), std::sync::Arc::new(data));
                            for chain in self.font_defs.families.values_mut() {
                                if !chain.contains(&key) {
                                    chain.push(key.clone());
                                }
                            }
                            changed = true;
                            self.font_notes_by_spec.insert(
                                FontSpec {
                                    name: format!("{script:?} text"),
                                    bold: false,
                                    italic: false,
                                },
                                Diagnostic {
                                    severity: Severity::Info,
                                    message: format!("{script:?} text is drawn with {}", f.family),
                                    handle: None,
                                },
                            );
                        }
                        None => {
                            self.font_notes_by_spec.insert(
                                FontSpec {
                                    name: format!("{script:?} text"),
                                    bold: false,
                                    italic: false,
                                },
                                Diagnostic {
                                    severity: Severity::Warning,
                                    message: format!(
                                        "no installed font covers {script:?} text; it is drawn as boxes"
                                    ),
                                    handle: None,
                                },
                            );
                        }
                    }
                }
            }
        }
        if waiting {
            // The search runs in the background.
            self.fonts_dirty = true;
            ctx.request_repaint_after(std::time::Duration::from_millis(200));
        }
        let script_keys: Vec<FontSpec> = self
            .scripts_needed
            .iter()
            .map(|s| FontSpec {
                name: format!("{s:?} text"),
                bold: false,
                italic: false,
            })
            .collect();
        self.font_notes = specs
            .iter()
            .chain(&script_keys)
            .filter_map(|s| self.font_notes_by_spec.get(s).cloned())
            .collect();
        let slots: Vec<Option<FontSlot>> = specs
            .iter()
            .map(|s| self.font_known.get(s).cloned().flatten())
            .collect();
        if changed {
            ctx.set_fonts(self.font_defs.clone());
            self.font_pending = Some(slots);
            ctx.request_repaint();
        } else if slots.iter().zip(&self.font_slots).any(|(a, b)| a != b)
            || slots.len() != self.font_slots.len()
        {
            self.font_slots = slots;
            self.geom_version += 1;
        }
    }

    fn layer_shown(&self, layer: u32) -> bool {
        layer == NO_LAYER
            || self
                .layer_visible
                .get(layer as usize)
                .copied()
                .unwrap_or(true)
    }

    fn all_diagnostics(&self) -> Vec<&Diagnostic> {
        let mut v: Vec<&Diagnostic> = Vec::new();
        if let Some(d) = &self.doc {
            v.extend(d.diagnostics.iter());
        }
        v.extend(self.geom.diagnostics.iter());
        v
    }

    /// Where the selection is on the canvas, if it is drawn there.
    fn selection_bounds(&self) -> Option<[f64; 4]> {
        self.selection_members()
            .into_iter()
            .filter_map(|s| self.bounds_of(s))
            .reduce(|a, b| {
                [
                    a[0].min(b[0]),
                    a[1].min(b[1]),
                    a[2].max(b[2]),
                    a[3].max(b[3]),
                ]
            })
    }

    /// Whether an object is a block definition record.
    fn is_block(&self, h: u64) -> bool {
        self.doc.as_ref().is_some_and(|d| {
            d.object(h)
                .is_some_and(|o| matches!(o.data, behin_dwg::objects::ObjectData::BlockHeader(_)))
        })
    }

    /// Whether anything is built to draw (surfaces on the GPU count).
    fn has_geometry(&self) -> bool {
        !self.geom.prims.is_empty() || self.geom.world.is_some()
    }

    /// The geometry as the CPU draws it for the current view, handed to `f`.
    /// With the shaded surfaces on the GPU that copy is built (once per
    /// view) on a worker thread: `None` until it is there, when the UI is
    /// woken (see `Msg::CpuBuilt`).
    fn with_cpu_geom<R>(&self, f: impl FnOnce(&Geometry) -> R) -> Option<R> {
        if self.geom.world.is_none() {
            return Some(f(&self.geom));
        }
        let key = (self.layout, self.view_angle, self.shaded);
        if let Some((k, g)) = self.cpu_cache.borrow().as_ref()
            && *k == key
        {
            return Some(f(g));
        }
        if self.cpu_building.get() != Some(key)
            && let Some(doc) = self.doc.clone()
        {
            self.cpu_building.set(Some(key));
            let (az, el) = if self.layout == 0 {
                self.view_angle
            } else {
                PLAN_VIEW
            };
            let (layout, shaded) = (self.layout, self.shaded);
            let (tx, ctx) = (self.tx.clone(), self.repaint.clone());
            std::thread::spawn(move || {
                let g = background_pool().install(|| {
                    doc.build_view(
                        layout,
                        &crate::scene::Affine::view(az, el),
                        shaded,
                        false,
                        false,
                    )
                });
                let _ = tx.send(Msg::CpuBuilt(key, Box::new(g)));
                if let Some(c) = ctx {
                    c.request_repaint();
                }
            });
        }
        None
    }

    /// Whether the CPU copy of the view is there (started if not).
    fn cpu_ready(&self) -> bool {
        self.with_cpu_geom(|_| ()).is_some()
    }

    /// Where an object is drawn in this view: the entity itself, what was
    /// made from it (all the instances of an entity in a block definition),
    /// or every INSERT of a block.
    fn bounds_of(&self, h: u64) -> Option<[f64; 4]> {
        if let Some((v, b)) = self.bounds_cache.borrow().get(&h)
            && *v == self.geom_version
        {
            return *b;
        }
        let b = self.bounds_of_uncached(h);
        self.bounds_cache
            .borrow_mut()
            .insert(h, (self.geom_version, b));
        b
    }

    fn bounds_of_uncached(&self, h: u64) -> Option<[f64; 4]> {
        let users = match &self.doc {
            Some(d) if self.is_block(h) => d.block_users(h, &self.top_entities),
            _ => std::collections::HashSet::new(),
        };
        // The prims as drawn now, and the world's surfaces and lines projected
        // through this view: no CPU build of the whole drawing.
        let prims = self
            .geom
            .bounds_matching(|p| p.entity == h || p.source == h || users.contains(&p.entity));
        let world = self
            .geom
            .world
            .as_ref()
            .and_then(|w| w.bounds_matching(|id| id == h || users.contains(&id)));
        match (prims, world) {
            (Some(a), Some(b)) => Some([
                a[0].min(b[0]),
                a[1].min(b[1]),
                a[2].max(b[2]),
                a[3].max(b[3]),
            ]),
            (a, b) => a.or(b),
        }
    }

    /// Picks a second file and compares it with the open drawing, on a worker
    /// thread. The result opens the Compare window.
    fn pick_compare(&mut self, ctx: &egui::Context, open: Arc<behin_dwg::Drawing>) {
        let (tx, ctx) = (self.tx.clone(), ctx.clone());
        self.loading = Some("…".into());
        std::thread::spawn(move || {
            let picked = rfd::FileDialog::new()
                .add_filter("CAD drawings", &["dwg", "dxf", "DWG", "DXF"])
                .pick_file();
            if let Some(path) = picked {
                let name = path
                    .file_name()
                    .map_or(String::new(), |n| n.to_string_lossy().into_owned());
                let result = behin_dwg::compare::open_drawing(&path)
                    .map_err(|e| e.to_string())
                    .map(|other| (name, behin_dwg::compare::diff(&open, &other)));
                let _ = tx.send(Msg::Compared(Box::new(result)));
            }
            ctx.request_repaint();
        });
    }

    /// The Compare window: the objects added, removed and changed between the
    /// open drawing and the other file. Removed and changed ones can be clicked
    /// to select them in the open drawing.
    fn compare_window(&mut self, ctx: &egui::Context) {
        if !self.show_compare {
            return;
        }
        let Some(view) = self.compare.as_ref() else {
            return;
        };
        let mut open = true;
        let mut pick: Option<u64> = None;
        egui::Window::new(window_title("Compare"))
            .open(&mut open)
            .default_width(360.0)
            .show(ctx, |ui| {
                ui.label(format!(
                    "Open drawing against {}",
                    view.name
                ));
                ui.label(format!(
                    "Added {}   Removed {}   Changed {}",
                    view.diff.added.len(),
                    view.diff.removed.len(),
                    view.diff.changed.len()
                ));
                ui.weak("Added objects are only in the other file. Click a removed or changed one to select it.");
                egui::ScrollArea::vertical().max_height(360.0).show(ui, |ui| {
                    let sections = [
                        ("Added", &view.diff.added, false),
                        ("Removed", &view.diff.removed, true),
                        ("Changed", &view.diff.changed, true),
                    ];
                    for (title, list, clickable) in sections {
                        egui::CollapsingHeader::new(format!("{title} ({})", list.len()))
                            .default_open(!list.is_empty() && list.len() <= 200)
                            .show(ui, |ui| {
                                for e in list.iter().take(2000) {
                                    let text = format!("{}  {:X}", e.type_name, e.handle);
                                    if clickable {
                                        if ui.selectable_label(false, text).clicked() {
                                            pick = Some(e.handle);
                                        }
                                    } else {
                                        ui.weak(text);
                                    }
                                }
                                if list.len() > 2000 {
                                    ui.weak(format!("… and {} more", list.len() - 2000));
                                }
                            });
                    }
                });
            });
        self.show_compare = open;
        if let Some(h) = pick {
            self.selected = Some(h);
            let b = self.selection_bounds();
            self.zoom_to(b);
        }
    }

    /// The export dialog: the format, the version for DWG and DXF, and
    /// whether to write all of the drawing or the selected object only.
    fn export_window(&mut self, ctx: &egui::Context) {
        if !self.export_open {
            return;
        }
        let Some(doc) = self.doc.clone() else {
            self.export_open = false;
            return;
        };
        let mut open = true;
        let mut go = false;
        egui::Window::new(window_title(if self.export_selection { "Export selection" } else { "Export" }))
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.label("Format");
                    egui::ComboBox::from_id_salt("export_format")
                        .selected_text(self.export_format.label())
                        .show_ui(ui, |ui| {
                            for f in ExportFormat::ALL {
                                // An image is of the view; a selection is a drawing.
                                if f.is_image() && self.export_selection {
                                    continue;
                                }
                                choice_button(ui, &mut self.export_format, f, f.label());
                            }
                        });
                });
                if self.export_selection && self.export_format.is_image() {
                    self.export_format = ExportFormat::Dwg;
                }
                let geo = matches!(self.export_format, ExportFormat::GeoJson | ExportFormat::Kml | ExportFormat::Kmz);
                if geo {
                    ui.label("The coordinate system the drawing is in:");
                    ui.horizontal(|ui| {
                        ui.add(
                            egui::TextEdit::singleline(&mut self.export_crs)
                                .hint_text("EPSG:32639, or a PROJ string")
                                .desired_width(200.0),
                        );
                    });
                    ui.horizontal(|ui| {
                        ui.label("UTM zone");
                        ui.add(egui::DragValue::new(&mut self.export_utm_zone).range(1..=60));
                        choice_button(ui, &mut self.export_utm_south, false, "N");
                        choice_button(ui, &mut self.export_utm_south, true, "S");
                        if ui.small_button("Use").on_hover_text("WGS 84 / UTM: EPSG:326xx north, 327xx south").clicked() {
                            self.export_crs = format!(
                                "EPSG:{}{:02}",
                                if self.export_utm_south { 327 } else { 326 },
                                self.export_utm_zone
                            );
                        }
                    });
                    match crate::geojson::parse_crs(&self.export_crs) {
                        Ok(p) => {
                            ui.weak(format!("✔ {}", crate::geojson::describe_crs(&p)));
                        }
                        Err(e) => {
                            ui.colored_label(ui.visuals().warn_fg_color, e);
                        }
                    }
                    if self.export_format != ExportFormat::GeoJson {
                        ui.weak("Written as WGS 84 longitude / latitude, as KML requires.");
                    }
                    if self.export_format == ExportFormat::GeoJson {
                    ui.radio_value(&mut self.export_geo_wgs84, true, "Reproject to:");
                    ui.indent("geo_out", |ui| {
                        ui.add_enabled_ui(self.export_geo_wgs84, |ui| {
                            ui.horizontal(|ui| {
                                ui.add(
                                    egui::TextEdit::singleline(&mut self.export_geo_out)
                                        .hint_text("EPSG:4326, or a PROJ string")
                                        .desired_width(200.0),
                                );
                                egui::ComboBox::from_id_salt("geo_out_presets")
                                    .selected_text("Common")
                                    .show_ui(ui, |ui| {
                                        for (code, name) in [
                                            ("EPSG:4326", "WGS 84 longitude / latitude"),
                                            ("EPSG:3857", "Web Mercator"),
                                            ("EPSG:32633", "WGS 84 / UTM 33N"),
                                            ("EPSG:32636", "WGS 84 / UTM 36N"),
                                            ("EPSG:32638", "WGS 84 / UTM 38N"),
                                            ("EPSG:32639", "WGS 84 / UTM 39N"),
                                            ("EPSG:32640", "WGS 84 / UTM 40N"),
                                            ("EPSG:32641", "WGS 84 / UTM 41N"),
                                            ("EPSG:4258", "ETRS89 longitude / latitude"),
                                        ] {
                                            if ui.selectable_label(false, format!("{code}  {name}")).clicked() {
                                                self.export_geo_out = code.to_string();
                                            }
                                        }
                                    });
                            });
                            match crate::geojson::parse_crs(&self.export_geo_out) {
                                Ok(p) => {
                                    ui.weak(format!(
                                        "✔ {}{}",
                                        crate::geojson::describe_crs(&p),
                                        if crate::geojson::is_wgs84(&self.export_geo_out) {
                                            " — standard GeoJSON"
                                        } else {
                                            " — names the system in a crs member"
                                        }
                                    ));
                                }
                                Err(e) => {
                                    ui.colored_label(ui.visuals().warn_fg_color, e);
                                }
                            }
                        });
                    });
                    ui.radio_value(&mut self.export_geo_wgs84, false, "Keep the drawing's coordinates (names the system)");
                    }
                    ui.horizontal(|ui| {
                        ui.label("Drawing unit =");
                        ui.add(egui::DragValue::new(&mut self.export_geo_scale).speed(0.01).range(1e-9..=1e9));
                        ui.label("system units");
                    });
                    ui.checkbox(&mut self.export_geo_polys, "Closed polylines as polygons");
                    let has_sel = self.selected.is_some();
                    ui.add_enabled_ui(has_sel, |ui| {
                        ui.checkbox(&mut self.export_selection, "Selected objects only");
                    });
                    if !has_sel {
                        self.export_selection = false;
                    }
                    ui.weak("Model space, from above. Lines, polygons, hatches, points and text positions; datum shifts are not applied (UTM and similar WGS 84 / ETRS89 systems are exact).");
                } else if matches!(self.export_format, ExportFormat::Svg | ExportFormat::Pdf) {
                    ui.checkbox(&mut self.export_light, "Light background (for print)");
                    let has_sel = self.selected.is_some();
                    ui.add_enabled_ui(has_sel, |ui| {
                        ui.checkbox(&mut self.export_selection, "Selected objects only");
                    });
                    if !has_sel {
                        self.export_selection = false;
                    }
                    if self.export_format == ExportFormat::Pdf {
                        ui.horizontal(|ui| {
                            ui.label("Paper");
                            egui::ComboBox::from_id_salt("export_paper")
                                .selected_text(PAPERS[self.export_paper])
                                .show_ui(ui, |ui| {
                                    for (i, n) in PAPERS.iter().enumerate() {
                                        ui.selectable_value(&mut self.export_paper, i, *n);
                                    }
                                });
                        });
                    }
                    ui.weak("The drawing as lines, fills and text in the current view angle. Surfaces of solids are written as their edges.");
                } else if !self.export_format.is_image() {
                    ui.horizontal(|ui| {
                        ui.label("AutoCAD version");
                        egui::ComboBox::from_id_salt("export_version")
                            .selected_text(version_label(self.export_version))
                            .show_ui(ui, |ui| {
                                for v in behin_dwg::Version::ALL.into_iter().rev() {
                                    ui.selectable_value(&mut self.export_version, v, version_label(v));
                                }
                            });
                    });
                    let has_sel = self.selected.is_some();
                    ui.add_enabled_ui(has_sel, |ui| {
                        ui.checkbox(&mut self.export_selection, "Selected object only");
                    });
                    if !has_sel {
                        self.export_selection = false;
                    }
                } else {
                    ui.label("The drawing as shown in the window.");
                }
                ui.add_space(6.0);
                // GeoJSON needs a coordinate system it knows, in and out.
                let mut why_not: Option<String> = None;
                if geo {
                    if let Err(e) = crate::geojson::parse_crs(&self.export_crs) {
                        why_not = Some(format!("The drawing's coordinate system: {e}"));
                    } else if self.export_format == ExportFormat::GeoJson
                        && self.export_geo_wgs84
                        && let Err(e) = crate::geojson::parse_crs(&self.export_geo_out)
                    {
                        why_not = Some(format!("The output coordinate system: {e}"));
                    }
                }
                ui.horizontal(|ui| {
                    let b = ui.add_enabled(why_not.is_none(), egui::Button::new("Export…"));
                    if let Some(w) = &why_not {
                        b.on_disabled_hover_text(w);
                    } else if b.clicked() {
                        go = true;
                    }
                });
            });
        if go {
            open = false;
            self.run_export(ctx, &doc);
        }
        self.export_open = open;
    }

    /// Writes the drawing as an SVG: the view is built again as flat lines
    /// (no GPU surfaces) on a worker, then written where the dialog says.
    fn export_svg(&mut self, ctx: &egui::Context, doc: &Document) {
        let mut stem = self
            .path
            .as_ref()
            .and_then(|p| p.file_stem())
            .map_or("drawing".to_string(), |s| s.to_string_lossy().into_owned());
        let group = match (self.export_selection, self.selected) {
            (true, Some(sel)) => {
                stem.push_str("-selection");
                Some(self.selection_group(sel))
            }
            _ => None,
        };
        let (layout, angle) = (
            self.layout,
            if self.layout == 0 {
                self.view_angle
            } else {
                PLAN_VIEW
            },
        );
        let dark = !self.export_light && self.dark;
        let pdf = self.export_format == ExportFormat::Pdf;
        let paper = PAPERS[self.export_paper];
        let layer_visible = self.layer_visible.clone();
        let fonts = doc.font_specs();
        let doc = self.doc.clone();
        let (tx, ctx) = (self.tx.clone(), ctx.clone());
        std::thread::spawn(move || {
            let Some(path) = rfd::FileDialog::new()
                .set_file_name(format!("{stem}.{}", if pdf { "pdf" } else { "svg" }))
                .add_filter(
                    if pdf { "PDF" } else { "SVG" },
                    &[if pdf { "pdf" } else { "svg" }],
                )
                .save_file()
            else {
                return;
            };
            let Some(doc) = doc else {
                return;
            };
            let _ = tx.send(Msg::Note(format!("Exporting {}…", path.display())));
            ctx.request_repaint();
            let note = match vector_export(
                &doc,
                layout,
                angle,
                group.as_ref(),
                dark,
                layer_visible,
                fonts,
                pdf.then_some(paper),
                None,
            ) {
                None => "Nothing to export".to_string(),
                Some((bytes, n)) => match std::fs::write(&path, bytes) {
                    Ok(()) => format!("Saved {} ({n} shapes)", path.display()),
                    Err(e) => format!("Could not save {}: {e}", path.display()),
                },
            };
            let _ = tx.send(Msg::Note(note));
            ctx.request_repaint();
        });
    }

    /// Writes the model as GeoJSON (see [`crate::geojson`]), on a worker.
    fn export_geojson(&mut self, ctx: &egui::Context, doc: &Document) {
        if let Err(e) = crate::geojson::parse_crs(&self.export_crs) {
            self.note = Some((format!("Coordinate system: {e}"), std::time::Instant::now()));
            self.export_open = true;
            return;
        }
        let format = self.export_format;
        if format == ExportFormat::GeoJson
            && self.export_geo_wgs84
            && let Err(e) = crate::geojson::parse_crs(&self.export_geo_out)
        {
            self.note = Some((format!("Output system: {e}"), std::time::Instant::now()));
            self.export_open = true;
            return;
        }
        let mut stem = self
            .path
            .as_ref()
            .and_then(|p| p.file_stem())
            .map_or("drawing".to_string(), |s| s.to_string_lossy().into_owned());
        let group = match (self.export_selection, self.selected) {
            (true, Some(sel)) => {
                stem.push_str("-selection");
                Some(self.selection_group(sel))
            }
            _ => None,
        };
        let layer_names: Vec<String> = doc.layers.iter().map(|l| l.name.clone()).collect();
        let (source, target, scale, polygons) = (
            self.export_crs.clone(),
            self.export_geo_wgs84.then(|| self.export_geo_out.clone()),
            self.export_geo_scale,
            self.export_geo_polys,
        );
        let layer_visible = self.layer_visible.clone();
        let Some(doc) = self.doc.clone() else {
            return;
        };
        let (tx, ctx) = (self.tx.clone(), ctx.clone());
        std::thread::spawn(move || {
            let (ext, label) = match format {
                ExportFormat::Kml => ("kml", "KML"),
                ExportFormat::Kmz => ("kmz", "KMZ"),
                _ => ("geojson", "GeoJSON"),
            };
            let Some(path) = rfd::FileDialog::new()
                .set_file_name(format!("{stem}.{ext}"))
                .add_filter(label, &[ext])
                .save_file()
            else {
                return;
            };
            let _ = tx.send(Msg::Note(format!("Exporting {}…", path.display())));
            ctx.request_repaint();
            let d2 = doc.clone();
            let opts = crate::geojson::GeoOptions {
                source,
                target,
                scale,
                polygons,
                layer_names,
                layer_visible,
                type_of: Box::new(move |h| {
                    d2.object(h).map_or(String::new(), |o| o.type_name.clone())
                }),
            };
            let result = match format {
                ExportFormat::GeoJson => {
                    geojson_text(&doc, group.as_ref(), &opts).map(|(t, n)| (t.into_bytes(), n))
                }
                _ => kml_text(&doc, group.as_ref(), &opts, &stem).map(|(t, n)| {
                    let bytes = if format == ExportFormat::Kmz {
                        crate::kml::kmz(t.as_bytes())
                    } else {
                        t.into_bytes()
                    };
                    (bytes, n)
                }),
            };
            let note = match result {
                Ok((text, n)) => match std::fs::write(&path, text) {
                    Ok(()) => format!("Saved {} ({n} features)", path.display()),
                    Err(e) => format!("Could not save {}: {e}", path.display()),
                },
                Err(e) => format!("Could not export: {e}"),
            };
            let _ = tx.send(Msg::Note(note));
            ctx.request_repaint();
        });
    }

    fn run_export(&mut self, ctx: &egui::Context, doc: &Document) {
        let format = self.export_format;
        if format.is_image() {
            self.shot_rect = self.canvas_rect;
            // Two frames: the dialog is gone before the capture.
            self.shot_wait = 2;
            return;
        }
        if matches!(
            format,
            ExportFormat::GeoJson | ExportFormat::Kml | ExportFormat::Kmz
        ) {
            self.export_geojson(ctx, doc);
            return;
        }
        if matches!(format, ExportFormat::Svg | ExportFormat::Pdf) {
            self.export_svg(ctx, doc);
            return;
        }
        let stem = self
            .path
            .as_ref()
            .and_then(|p| p.file_stem())
            .map_or("drawing".to_string(), |s| s.to_string_lossy().into_owned());
        let stem = if self.export_selection {
            format!("{stem}-selection")
        } else {
            stem
        };
        let drawing = doc.drawing.clone();
        let version = self.export_version;
        let only: Option<std::collections::HashSet<u64>> = self
            .export_selection
            .then(|| self.selection_members().into_iter().collect());
        let (tx, ctx) = (self.tx.clone(), ctx.clone());
        std::thread::spawn(move || {
            let ext = format.extension();
            let Some(path) = rfd::FileDialog::new()
                .set_file_name(format!("{stem}.{ext}"))
                .add_filter(format.label(), &[ext])
                .save_file()
            else {
                return;
            };
            let _ = tx.send(Msg::Note(format!("Exporting {}…", path.display())));
            ctx.request_repaint();
            let bytes = export_bytes(&drawing, format, version, only);
            let note = match bytes.and_then(|b| std::fs::write(&path, b).map_err(|e| e.to_string()))
            {
                Ok(()) => format!("Saved {}", path.display()),
                Err(e) => format!("Could not save {}: {e}", path.display()),
            };
            let _ = tx.send(Msg::Note(note));
            ctx.request_repaint();
        });
    }

    /// A drag's movement this frame. With Shift held it is locked to the axis
    /// it moves along first (once it has gone a few pixels): a pan then goes
    /// only across or only up and down, and an orbit turns only the azimuth or
    /// only the elevation. Without Shift the drag is as it is.
    fn locked_drag(&mut self, resp: &egui::Response, shift: bool) -> egui::Vec2 {
        if resp.drag_started() {
            self.drag_travel = egui::Vec2::ZERO;
            self.drag_lock = None;
        }
        let d = resp.drag_delta();
        if !shift {
            self.drag_lock = None;
            return d;
        }
        self.drag_travel += d;
        if self.drag_lock.is_none() && self.drag_travel.length() >= 4.0 {
            self.drag_lock = Some(if self.drag_travel.x.abs() >= self.drag_travel.y.abs() {
                DragLock::Horizontal
            } else {
                DragLock::Vertical
            });
        }
        match self.drag_lock {
            Some(DragLock::Horizontal) => egui::vec2(d.x, 0.0),
            Some(DragLock::Vertical) => egui::vec2(0.0, d.y),
            None => egui::Vec2::ZERO,
        }
    }

    /// The section plane in drawing coordinates: its normal and offset (what
    /// lies beyond, `normal · p > offset`, is cut away).
    /// The view as it is now.
    fn view_state(&self) -> ViewState {
        ViewState {
            layout: self.layout,
            angle: self.view_angle,
            center: self.view.center,
            scale: self.view.scale,
        }
    }

    /// Records a view change for undo once the view has settled (and not while
    /// the drawing eases in or a file is loading).
    fn record_view(&mut self, ctx: &egui::Context) {
        // Not while a file loads, eases in, or is still being fitted to its
        // extents: that first view is the starting point, not a change.
        if self.doc.is_none()
            || self.progress.is_some()
            || self.intro.is_some()
            || self.fit_all
            || self.fit_pending.is_some()
        {
            return;
        }
        let now = std::time::Instant::now();
        let cur = self.view_state();
        match self.view_seen {
            Some((seen, _)) if seen == cur => {}
            _ => self.view_seen = Some((cur, now)),
        }
        let Some(committed) = self.view_committed else {
            // The first view of the file is the starting point, not a change.
            self.view_committed = Some(cur);
            return;
        };
        let (seen, since) = self.view_seen.unwrap();
        if seen != committed && now.duration_since(since) >= VIEW_SETTLE {
            self.view_back.push(committed);
            if self.view_back.len() > 100 {
                self.view_back.remove(0);
            }
            self.view_forward.clear();
            self.view_committed = Some(seen);
        } else {
            ctx.request_repaint_after(VIEW_SETTLE);
        }
    }

    /// Goes back to the previous view.
    fn view_undo(&mut self) {
        if let Some(to) = self.view_back.pop() {
            if let Some(now) = self.view_committed {
                self.view_forward.push(now);
            }
            self.view_restore(to);
        }
    }

    /// Goes forward again, after an undo.
    fn view_redo(&mut self) {
        if let Some(to) = self.view_forward.pop() {
            if let Some(now) = self.view_committed {
                self.view_back.push(now);
            }
            self.view_restore(to);
        }
    }

    /// Shows a recorded view: its layout, angle, centre and scale.
    fn view_restore(&mut self, to: ViewState) {
        if to.layout != self.layout {
            self.layout = to.layout;
            self.selected = None;
            self.rebuild();
        }
        if to.angle != self.view_angle {
            self.set_view_angle(to.angle);
        }
        self.view.center = to.center;
        self.view.scale = to.scale;
        self.goal = Goal {
            scale: to.scale,
            center: to.center,
            anchor: None,
        };
        self.fit_pending = None;
        self.fit_all = false;
        self.view_committed = Some(to);
        self.view_seen = Some((to, std::time::Instant::now()));
    }

    /// When a file opens, the drawing eases in: from a little zoomed out to the
    /// fitted view, over 0.3 s. Any press or scroll ends it early.
    fn opening_animation(&mut self, ctx: &egui::Context) {
        if self.intro_pending
            && !self.fit_all
            && self.fit_pending.is_none()
            && self.has_geometry()
            && self.progress.is_none()
        {
            self.intro_pending = false;
            if std::env::var_os("DWGVIEW_NOINTRO").is_none() {
                self.intro = Some((std::time::Instant::now(), self.goal.scale));
            }
        }
        let Some((t0, target)) = self.intro else {
            return;
        };
        let interrupted =
            ctx.input(|i| i.pointer.any_pressed() || i.raw_scroll_delta != egui::Vec2::ZERO);
        let t = (t0.elapsed().as_secs_f64() / 0.3).min(1.0);
        if interrupted || t >= 1.0 {
            self.intro = None;
            self.view.scale = target;
        } else {
            // Ease out (fast at first, then settling).
            let e = 1.0 - (1.0 - t).powi(3);
            self.view.scale = target * (0.92 + 0.08 * e);
            ctx.request_repaint();
        }
        self.goal.scale = self.view.scale;
        self.goal.anchor = None;
    }

    fn section_plane(&self) -> Option<([f64; 3], f64)> {
        let s = self.section?;
        let mut n = [0.0; 3];
        n[s.axis] = 1.0;
        let d = s.at;
        Some(if s.flip {
            ([-n[0], -n[1], -n[2]], -d)
        } else {
            (n, d)
        })
    }

    /// The section plane as the shader takes it: the normal, and the offset
    /// from the scene's centre (the vertices are relative to it).
    fn section_clip(&self, wv: &crate::scene::WorldView) -> [f32; 4] {
        match self.section_plane() {
            Some((n, d)) => {
                let c = wv.scene.centre();
                let off = d - (n[0] * c[0] + n[1] * c[1] + n[2] * c[2]);
                [n[0] as f32, n[1] as f32, n[2] as f32, off as f32]
            }
            None => [0.0, 0.0, 0.0, 1e30],
        }
    }

    /// The section window: an axis, a position along it, and which side to keep.
    fn section_window(&mut self, ctx: &egui::Context) {
        if !self.show_section || !self.geom.is_3d() {
            return;
        }
        // The range of the drawing along each axis.
        let b = self
            .geom
            .world
            .as_ref()
            .map(|wv| wv.scene.bbox)
            .unwrap_or([0.0, 0.0, 0.0, 1.0, 1.0, 1.0]);
        let mut open = true;
        egui::Window::new(window_title("Section"))
            .open(&mut open)
            .resizable(false)
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    for (k, name) in ["X", "Y", "Z"].into_iter().enumerate() {
                        let on = self.section.is_some_and(|s| s.axis == k);
                        if toggle_button(ui, on, name).clicked() {
                            let at = (b[k] + b[k + 3]) / 2.0;
                            let flip = self.section.is_some_and(|s| s.flip);
                            self.section = Some(Section { axis: k, at, flip });
                        }
                    }
                    if ui.button("Off").clicked() {
                        self.section = None;
                    }
                });
                if let Some(mut s) = self.section {
                    let before = s;
                    let (lo, hi) = (b[s.axis], b[s.axis + 3]);
                    let r = ui.add(
                        egui::Slider::new(&mut s.at, lo..=hi)
                            .text(["X", "Y", "Z"][s.axis])
                            .fixed_decimals(decimals_for(hi - lo)),
                    );
                    // A notch is a two-hundredth of the drawing's extent.
                    wheel_nudge(ui, r.hovered(), &mut s.at, (hi - lo) / 200.0, lo..=hi);
                    ui.checkbox(&mut s.flip, "Keep the other side");
                    if s != before {
                        self.section = Some(s);
                    }
                }
                if self.section.is_none() {
                    ui.label("Pick an axis to start.");
                }
                ui.weak("Cuts the shaded and wire 3D drawing beyond the plane.");
            });
        self.show_section = open;
    }

    /// The nearest vertex or endpoint within 10 pixels of `p` (in the view):
    /// the 2D shapes' vertices, and the ends of the 3D lines in the shaded view.
    fn snap_point(&self, p: P) -> Option<P> {
        let reach = 10.0 / self.view.scale;
        let mut points: Vec<P> = Vec::new();
        self.with_cpu_geom(|g| {
            for pr in &g.prims {
                if !self.layer_shown(pr.layer) {
                    continue;
                }
                match &pr.shape {
                    Shape::Poly { pts, .. } => points.extend_from_slice(pts),
                    Shape::Point(q) => points.push(*q),
                    _ => {}
                }
            }
        });
        if let Some(wv) = &self.geom.world {
            for l in wv.lines_near(p, reach) {
                if self.layer_shown(l.layer) {
                    points.push(wv.project(l.a));
                    points.push(wv.project(l.b));
                }
            }
        }
        nearest_within(points, p, reach)
    }

    /// The measure tool's points, the line between them, and what it measures:
    /// the distance, the change across and up, and the angle (degrees from
    /// across). The points are on the screen's plane, so a true distance is
    /// read from the Top view.
    fn measure_overlay(&self, painter: &egui::Painter, rect: Rect, hover: Option<Pos2>) {
        if self.measure.is_empty() && !self.measuring {
            return;
        }
        if self.measuring {
            let prompt = match self.measure.len() {
                0 => "Measure: click the first point (Esc clears, M ends)",
                1 => "Measure: click the second point (Esc clears, M ends)",
                _ => "Measure: click a new first point (M ends)",
            };
            painter.text(
                rect.left_top() + egui::vec2(12.0, 10.0),
                egui::Align2::LEFT_TOP,
                prompt,
                egui::FontId::proportional(12.0),
                Color32::from_white_alpha(200),
            );
        }
        let accent = Color32::from_rgb(255, 160, 0);
        let at = |p: P| self.view.to_screen(rect, p);
        let stroke = egui::Stroke::new(1.5_f32, accent);
        for p in &self.measure {
            painter.circle_stroke(at(*p), 4.0, stroke);
        }
        // The snap under the pointer, marked while it is measuring.
        // (Only worked out while measuring: it walks every vertex of the view.)
        let snap = if self.measuring {
            hover.and_then(|h| self.snap_point(self.view.to_world(rect, h)))
        } else {
            None
        };
        if let (Some(s), true) = (snap, self.measuring) {
            let r = egui::Rect::from_center_size(at(s), egui::vec2(9.0, 9.0));
            painter.rect_stroke(
                r,
                0.0,
                egui::Stroke::new(1.5_f32, Color32::WHITE),
                egui::StrokeKind::Middle,
            );
        }
        // Still choosing the second point: a line to the pointer (or its snap).
        let end = match (self.measure.len(), hover) {
            (2, _) => Some(self.measure[1]),
            (1, Some(h)) => Some(snap.unwrap_or_else(|| self.view.to_world(rect, h))),
            _ => None,
        };
        let (Some(end), Some(&start)) = (end, self.measure.first()) else {
            return;
        };
        painter.line_segment([at(start), at(end)], stroke);
        if self.measure.len() == 2 {
            let (dx, dy) = (end[0] - start[0], end[1] - start[1]);
            let d = dx.hypot(dy);
            let angle = dy.atan2(dx).to_degrees();
            let mid = at([(start[0] + end[0]) / 2.0, (start[1] + end[1]) / 2.0]);
            let text = format!("{d:.3}   Δx {dx:.3}   Δy {dy:.3}   {angle:.1}°");
            let font = egui::FontId::proportional(12.0);
            let galley = painter.layout_no_wrap(text, font, Color32::WHITE);
            let bg = galley
                .rect
                .translate(mid.to_vec2() - galley.rect.center().to_vec2())
                .expand(4.0);
            painter.rect_filled(bg, 4.0, Color32::from_black_alpha(190));
            painter.galley(bg.min + egui::vec2(4.0, 4.0), galley, Color32::WHITE);
        }
    }

    /// Select what is under `w` (in the view). Shaded, a 3D line in front of
    /// the surfaces is picked from the GPU's scene (its own depth, which is
    /// what is seen); the rest as before. `inside` picks the part of an INSERT
    /// rather than the INSERT.
    /// The object under the pointer, highlighted in the shaded view. Picked only
    /// when the pointer has moved (2 pixels) or the view has changed, by the
    /// rule a click uses; nothing is picked while dragging or measuring.
    fn update_hover(
        &mut self,
        ctx: &egui::Context,
        rect: Rect,
        hover: Option<Pos2>,
        dragging: bool,
    ) {
        let before = self.hovered;
        let over = hover
            .filter(|_| self.shaded && !dragging && !self.measuring && self.geom.world.is_some());
        match over {
            Some(h) => {
                let stamp = [
                    self.view.center[0],
                    self.view.center[1],
                    self.view.scale,
                    self.view_angle.0,
                    self.view_angle.1,
                ];
                let stale = self
                    .hover_pick
                    .is_none_or(|(p, v)| p.distance(h) >= 2.0 || v != stamp);
                if stale {
                    let w = self.view.to_world(rect, h);
                    let tol = 6.0 / self.view.scale;
                    let inside = self.select_inside != ctx.input(|i| i.modifiers.alt);
                    let section = self.section_plane();
                    let picked = self.geom.world.as_ref().and_then(|wv| {
                        wv.pick_world(w, tol * 1.5, |l| self.layer_shown(l), section)
                    });
                    self.hovered = picked.map(|(entity, source)| {
                        if inside && source != 0 {
                            source
                        } else {
                            entity
                        }
                    });
                    self.hover_pick = Some((h, stamp));
                }
            }
            None => {
                self.hovered = None;
                self.hover_pick = None;
            }
        }
        if self.hovered != before {
            ctx.request_repaint();
        }
    }

    fn select_at(&mut self, w: [f64; 2], inside: bool) {
        let tol = 6.0 / self.view.scale;
        let wire = if self.shaded {
            // Wires are a pixel wide: they are picked from a wider reach than surfaces.
            // What the GPU shows first is what is picked (a surface is judged by its
            // depth there, not by the CPU's).
            let section = self.section_plane();
            self.geom
                .world
                .as_ref()
                .and_then(|wv| wv.pick_world(w, tol * 1.5, |l| self.layer_shown(l), section))
        } else {
            None
        };
        let picked = wire.or_else(|| {
            match self.with_cpu_geom(|g| g.pick_both(w, tol, |l| self.layer_shown(l))) {
                Some(p) => p,
                // The copy of the view is being built (silently): meanwhile
                // pick from what the view holds itself, rather than wait.
                None => self.geom.pick_both(w, tol, |l| self.layer_shown(l)),
            }
        });
        self.selected = picked.map(|(entity, source)| {
            if inside && source != 0 {
                source
            } else {
                entity
            }
        });
    }

    /// Whether a primitive belongs to the selection.
    /// What goes with the selected thing: the selection itself, the INSERTs
    /// whose parts it is, and the users of a block.
    fn selection_group(&mut self, sel: u64) -> std::collections::HashSet<u64> {
        self.refresh_selection();
        let mut members: std::collections::HashSet<u64> = self.also.clone();
        members.insert(sel);
        let mut group: std::collections::HashSet<u64> = self.sel_users.clone();
        if let Some(d) = self.doc.clone() {
            for &m in &self.also {
                if self.is_block(m) {
                    group.extend(d.block_users(m, &self.top_entities));
                }
            }
        }
        group.extend(members.iter().copied());
        for p in &self.geom.prims {
            if members.contains(&p.source) || members.contains(&p.entity) {
                group.insert(p.entity);
            }
        }
        if let Some(wv) = &self.geom.world {
            for t in &wv.scene.tris {
                let (top, source) = (wv.scene.top_of(t), wv.scene.source_of(t));
                if members.contains(&source) || members.contains(&top) {
                    group.insert(top);
                }
            }
            for l in &wv.scene.lines {
                if members.contains(&l.source) || members.contains(&l.top) {
                    group.insert(l.top);
                }
            }
        }
        group
    }

    /// Hide everything but the selection (and the parts that go with it), or
    /// show everything again. Temporary: the drawing is built again each time.
    fn toggle_isolate(&mut self) {
        self.isolate_with(false);
    }

    /// The opposite: hide the selection (and the parts that go with it) and
    /// keep everything else, or show everything again.
    fn toggle_hide_selection(&mut self) {
        self.isolate_with(true);
    }

    fn isolate_with(&mut self, except: bool) {
        let Some(doc) = self.doc.clone() else {
            return;
        };
        if self.isolated {
            doc.set_only(None);
            self.isolated = false;
            // Back to exactly where it was, when it can be: the same layout
            // and angle (the drawing is built for them).
            if let Some((layout, angle, center, scale)) = self.pre_isolate.take()
                && layout == self.layout
                && angle == self.view_angle
            {
                self.rebuild();
                self.view.center = center;
                self.view.scale = scale;
                self.goal = Goal {
                    scale,
                    center,
                    anchor: None,
                };
                self.fit_pending = None;
                self.turn_center = None;
                return;
            }
        } else {
            let Some(sel) = self.selected else {
                let what = if except { "hide" } else { "isolate" };
                self.note = Some((
                    format!("Select something first, then {what} it"),
                    std::time::Instant::now(),
                ));
                return;
            };
            let group = self.selection_group(sel);
            // What is selected: top-level entities (whole), and parts inside
            // INSERTs. A part is isolated or hidden alone, not with the
            // rest of its INSERT: the INSERT is still walked (to place the
            // part) but its other entities are left out, or kept.
            let tops = doc.layout_entities(self.layout);
            let members: std::collections::HashSet<u64> =
                self.selection_members().into_iter().collect();
            let whole: std::collections::HashSet<u64> = members
                .iter()
                .copied()
                .filter(|h| tops.contains(h))
                .collect();
            let parts: std::collections::HashSet<u64> =
                members.difference(&whole).copied().collect();
            let keep: std::collections::HashSet<u64> = if except {
                // Everything of the layout, so what a layer switched on
                // later holds is there too.
                let mut all = doc.layout_entities(self.layout);
                all.extend(self.top_entities.iter().copied());
                if parts.is_empty() {
                    all.difference(&group).copied().collect()
                } else {
                    all.difference(&whole).copied().collect()
                }
            } else {
                group.clone()
            };
            if keep.is_empty() {
                self.note = Some((
                    "That is everything drawn: nothing would be left".into(),
                    std::time::Instant::now(),
                ));
                return;
            }
            doc.set_only(Some(keep));
            if !parts.is_empty() {
                if except {
                    let scope: std::collections::HashSet<u64> = group
                        .iter()
                        .copied()
                        .filter(|h| tops.contains(h) && !whole.contains(h))
                        .collect();
                    doc.set_hidden_parts(parts, scope);
                } else {
                    doc.set_only_parts(parts, whole);
                }
            }
            self.isolated = true;
            // The goal: where the view is heading when a zoom is still animating.
            self.pre_isolate = Some((
                self.layout,
                self.view_angle,
                self.goal.center,
                self.goal.scale,
            ));
        }
        self.rebuild();
        self.fit_all = true;
    }

    /// Every selected object: the rest of the selection, then the main one.
    fn selection_members(&self) -> Vec<u64> {
        let mut v: Vec<u64> = self.also.iter().copied().collect();
        v.sort_unstable();
        v.extend(self.selected);
        v
    }

    /// Select these objects (the last is the main one).
    fn set_selection(&mut self, mut members: Vec<u64>) {
        let mut seen = std::collections::HashSet::new();
        members.retain(|h| seen.insert(*h));
        self.selected = members.pop();
        self.also = members.into_iter().collect();
        self.also_of = self.selected;
        self.also_ver += 1;
    }

    /// Drops the rest of a selection once the main one is something else.
    fn sync_selection(&mut self) {
        if !self.also.is_empty() && self.selected != self.also_of {
            self.also.clear();
            self.also_ver += 1;
        }
    }

    /// Whether a drawn object is one of the selection's other members.
    fn in_also(&self, h: u64) -> bool {
        !self.also.is_empty() && self.also.contains(&h)
    }

    fn refresh_selection(&mut self) {
        let key = (self.selected, self.geom_version);
        if self.sel_users_key == key {
            return;
        }
        self.sel_users_key = key;
        self.sel_users = match (&self.doc, self.selected) {
            (Some(d), Some(h)) if self.is_block(h) => d.block_users(h, &self.top_entities),
            _ => std::collections::HashSet::new(),
        };
    }

    fn zoom_to(&mut self, b: Option<[f64; 4]>) {
        if let Some(b) = b {
            self.fit_pending = Some(b);
        }
    }

    /// What "fit" shows: the bounds of the visible drawing, without stray
    /// objects far from the rest (a point left at the origin, a text moved
    /// away): the box holding the middle 99% of the primitives, widened by
    /// half its size, decides which primitives are near enough to count.
    fn visible_bounds(&self) -> Option<[f64; 4]> {
        self.with_cpu_geom(|g| self.visible_bounds_of(g)).flatten()
    }

    fn visible_bounds_of(&self, geom: &Geometry) -> Option<[f64; 4]> {
        let shown: Vec<&crate::scene::Prim> = geom
            .prims
            .iter()
            .filter(|p| self.layer_shown(p.layer))
            .collect();
        let union = |it: &mut dyn Iterator<Item = &&crate::scene::Prim>| {
            it.fold(None, |out: Option<[f64; 4]>, p| {
                Some(match out {
                    None => p.bbox,
                    Some(b) => [
                        b[0].min(p.bbox[0]),
                        b[1].min(p.bbox[1]),
                        b[2].max(p.bbox[2]),
                        b[3].max(p.bbox[3]),
                    ],
                })
            })
        };
        let all = union(&mut shown.iter());
        if shown.len() < 50 {
            return all;
        }
        // The 0.5th and 99.5th percentile of the centres, per axis.
        let spread = |axis: usize| -> (f64, f64) {
            let mut v: Vec<f64> = shown
                .iter()
                .map(|p| (p.bbox[axis] + p.bbox[axis + 2]) / 2.0)
                .filter(|c| c.is_finite())
                .collect();
            if v.is_empty() {
                return (0.0, 0.0);
            }
            let n = v.len();
            let lo = ((n - 1) as f64 * 0.005) as usize;
            let hi = ((n - 1) as f64 * 0.995).ceil() as usize;
            let (_, &mut a, _) = v.select_nth_unstable_by(lo, f64::total_cmp);
            let (_, &mut b, _) = v.select_nth_unstable_by(hi, f64::total_cmp);
            (a, b)
        };
        let (x0, x1) = spread(0);
        let (y0, y1) = spread(1);
        let (px, py) = ((x1 - x0) * 0.5, (y1 - y0) * 0.5);
        let core = [x0 - px, y0 - py, x1 + px, y1 + py];
        let near = union(&mut shown.iter().filter(|p| {
            p.bbox[2] >= core[0]
                && p.bbox[0] <= core[2]
                && p.bbox[3] >= core[1]
                && p.bbox[1] <= core[3]
        }));
        near.or(all)
    }

    // ---- panels -----------------------------------------------------------

    fn top_bar(&mut self, ctx: &egui::Context) {
        egui::TopBottomPanel::top("top")
            .frame(panel_frame(ctx, 12, 12, 4, 4))
            .show(ctx, |ui| {
                let flat = self.theme == crate::theme::ThemeKind::Modern;
                egui::MenuBar::new().ui(ui, |ui| {
                    menu_tab(ui, flat, "File", |ui| {
                        if ui.button("Open…  Ctrl+O").clicked() {
                            ui.close();
                            self.pick_file(ctx);
                        }
                        if let Some(doc) = self.doc.clone()
                            && ui.button("Compare with…").clicked()
                        {
                            ui.close();
                            self.pick_compare(ctx, doc.drawing.clone());
                        }
                        if self.doc.is_some() {
                            if ui.button("Export…").clicked() {
                                ui.close();
                                self.export_selection = false;
                                self.export_open = true;
                            }
                            if ui
                                .add_enabled(
                                    self.selected.is_some(),
                                    egui::Button::new("Export selection…"),
                                )
                                .clicked()
                            {
                                ui.close();
                                self.export_selection = true;
                                self.export_open = true;
                            }
                        }
                        if ui
                            .add_enabled(self.path.is_some(), egui::Button::new("Reload  Ctrl+R"))
                            .clicked()
                        {
                            ui.close();
                            if let Some(p) = self.path.clone() {
                                self.load(ctx, p);
                            }
                        }
                        if ui
                        .button("Add SHX font folder…")
                        .on_hover_text(
                            "Folder with .shx stroke fonts the drawing uses (kept between runs)",
                        )
                        .clicked()
                    {
                        ui.close();
                        if let Some(dir) = rfd::FileDialog::new().pick_folder() {
                            if !self.shx_dirs.contains(&dir) {
                                self.shx_dirs.push(dir);
                            }
                            // Reopen so the fonts are looked up again.
                            if let Some(p) = self.path.clone() {
                                self.load(ctx, p);
                            }
                        }
                    }
                        if ui.button("Quit").clicked() {
                            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                        }
                    });
                    menu_tab(ui, flat, "View", |ui| {
                        if ui.button("Zoom extents  F").clicked() {
                            self.fit_all = true;
                            ui.close();
                        }
                        if ui
                            .add_enabled(self.saved_view.is_some(), egui::Button::new("Saved view"))
                            .clicked()
                        {
                            self.restore_saved_view();
                            ui.close();
                        }
                        if ui
                            .add_enabled(
                                self.selection_bounds().is_some(),
                                egui::Button::new("Zoom to selection  Z"),
                            )
                            .on_disabled_hover_text("The selection is not drawn in this view")
                            .clicked()
                        {
                            let b = self.selection_bounds();
                            self.zoom_to(b);
                            ui.close();
                        }
                        let mut shaded = self.shaded;
                        if ui.checkbox(&mut shaded, "Shaded surfaces").changed() {
                            self.set_shaded(shaded);
                            ui.close();
                        }
                        let mut gpu = self.gpu.is_some();
                        if ui
                            .add_enabled(
                                self.gpu_available(),
                                egui::Checkbox::new(&mut gpu, "GPU drawing"),
                            )
                            .on_hover_text(
                                "Off: the CPU draws the drawing (slower on large ones). \
                         Surfaces are then shaded by the CPU.",
                            )
                            .on_disabled_hover_text("No OpenGL context: the CPU draws")
                            .changed()
                        {
                            self.set_gpu(gpu);
                            ui.close();
                        }
                        ui.checkbox(&mut self.fast_zoom, "Fast zoom").on_hover_text(
                            "While zooming in, show the last frame enlarged and draw the \
                         drawing again once the view stops. For very large drawings.",
                        );
                        ui.menu_button("View angle", |ui| {
                            for (name, angle) in VIEW_PRESETS {
                                if ui
                                    .selectable_label(self.view_angle == *angle, *name)
                                    .clicked()
                                {
                                    self.set_view_angle(*angle);
                                    ui.close();
                                }
                            }
                            ui.separator();
                            if ui.button("Custom angle…").clicked() {
                                self.show_view = true;
                                self.min_view = false;
                                ui.close();
                            }
                        });
                        ui.separator();
                        ui.checkbox(&mut self.show_layers, "Left panel  Ctrl+B");
                        ui.checkbox(&mut self.show_details, "Details panel  Ctrl+I");
                        ui.checkbox(&mut self.show_view, "View angle panel");
                        ui.checkbox(&mut self.show_diagnostics, "Diagnostics panel  Ctrl+J");
                        ui.separator();
                        ui.checkbox(&mut self.dark, "Dark background  Ctrl+T");
                        ui.menu_button("Theme", |ui| {
                            ui.set_min_width(120.0);
                            for kind in crate::theme::ThemeKind::ALL {
                                if ui
                                    .selectable_label(self.theme == kind, kind.label())
                                    .on_hover_text(match kind {
                                        crate::theme::ThemeKind::Classic => {
                                            "The original look: slate, hairline borders"
                                        }
                                        crate::theme::ThemeKind::Modern => {
                                            "Flat, like Office: underline menu tabs, a bare \
                                         toolbar, Windows 11 greys and a blue accent"
                                        }
                                    })
                                    .clicked()
                                {
                                    self.theme = kind;
                                    ui.close();
                                }
                            }
                        });
                        ui.separator();
                        if ui.button("Full screen  F11").clicked() {
                            self.fullscreen = !self.fullscreen;
                            ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(
                                self.fullscreen,
                            ));
                            ui.close();
                        }
                    });
                    menu_tab(ui, flat, "Help", |ui| {
                        if ui.button("Keyboard shortcuts  F1").clicked() {
                            self.show_help = true;
                            ui.close();
                        }
                        if ui.button("About DWG viewer").clicked() {
                            self.show_about = true;
                            ui.close();
                        }
                    });
                    ui.separator();
                    if ui.button("Open").clicked() {
                        self.pick_file(ctx);
                    }
                    if self.doc.is_some() {
                        let mut pick: Option<(f64, f64)> = None;
                        // Paper space is flat; the angle is for model space.
                        ui.add_enabled_ui(self.layout == 0, |ui| {
                            egui::ComboBox::from_id_salt("view_angle")
                                .selected_text(format!("View: {}", view_name(self.view_angle)))
                                .show_ui(ui, |ui| {
                                    for (name, angle) in VIEW_PRESETS {
                                        if ui
                                            .selectable_label(self.view_angle == *angle, *name)
                                            .clicked()
                                        {
                                            pick = Some(*angle);
                                        }
                                    }
                                    ui.separator();
                                    if ui.button("Custom angle…").clicked() {
                                        self.show_view = true;
                                        self.min_view = false;
                                        ui.close();
                                    }
                                })
                                .response
                                .on_hover_text("Viewing direction");
                        });
                        if let Some(angle) = pick {
                            self.set_view_angle(angle);
                        }
                    }
                    if let Some(name) = &self.loading {
                        ui.spinner();
                        ui.label(format!("Loading {name}"));
                    } else if self.building {
                        ui.spinner();
                        ui.label("Building the view…");
                    }
                });
            });
        // The tools: their own strip under the menus.
        if self.doc.is_some() {
            let flat = self.theme == crate::theme::ThemeKind::Modern;
            egui::TopBottomPanel::top("tools")
                .frame(panel_frame(ctx, 12, 12, 5, 5))
                .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    if ui
                        .add_enabled(!self.view_back.is_empty(), egui::Button::new("Back"))
                        .on_hover_text("Back to the previous view (Ctrl+Z)")
                        .clicked()
                    {
                        self.view_undo();
                    }
                    if ui
                        .add_enabled(!self.view_forward.is_empty(), egui::Button::new("Forward"))
                        .on_hover_text("Forward again (Ctrl+Shift+Z or Ctrl+Y)")
                        .clicked()
                    {
                        self.view_redo();
                    }
                    ui.separator();
                    if tool_button(ui, ToolIcon::Fit, "Fit", false, true, flat)
                        .on_hover_text("Zoom extents (F / Home)")
                        .clicked()
                    {
                        self.fit_all = true;
                    }
                    let has_saved = self.saved_view.is_some();
                    let mut saved = tool_button(
                        ui,
                        ToolIcon::SavedView,
                        "Saved view",
                        false,
                        has_saved,
                        flat,
                    );
                    saved = if has_saved {
                        saved.on_hover_text("Go back to the view the file was saved with (angle and extent)")
                    } else {
                        saved.on_hover_text("The file has no saved view")
                    };
                    if has_saved && saved.clicked() {
                        self.restore_saved_view();
                    }
                    if tool_button(ui, ToolIcon::Shaded, "Shaded", self.shaded, true, flat)
                        .on_hover_text("Draw surfaces (solids, regions, 3D faces) filled and shaded instead of as edges")
                        .clicked()
                    {
                        self.set_shaded(!self.shaded);
                    }
                    ui.separator();
                    let can_isolate = self.selected.is_some() || self.isolated;
                    let label = if self.isolated { "Show all" } else { "Isolate" };
                    if tool_button(ui, ToolIcon::Isolate, label, self.isolated, can_isolate, flat)
                        .on_hover_text("Hides everything except the selection and the INSERT it belongs to. Temporary: press I (or click again) to show everything.")
                        .clicked()
                    {
                        self.toggle_isolate();
                    }
                    if tool_button(
                        ui,
                        ToolIcon::HideSelection,
                        "Hide",
                        false,
                        self.selected.is_some() && !self.isolated,
                        flat,
                    )
                    .on_hover_text("The opposite: hides the selection (and the INSERT it belongs to) and keeps everything else. Temporary: press H, or I, or Show all to bring everything back.")
                    .clicked()
                    {
                        self.toggle_hide_selection();
                    }
                    if tool_button(ui, ToolIcon::Measure, "Measure", self.measuring, true, flat)
                        .on_hover_text("Click two points: the distance, the change across and up, and the angle. Measured on the screen's plane: use the Top view for true distances. Shortcut: M.")
                        .clicked()
                    {
                        self.measuring = !self.measuring;
                        self.measure.clear();
                    }
                    // A plane cuts depth, so it is for 3D drawings only.
                    let has_3d = self.geom.is_3d();
                    let section_hint = if has_3d {
                        "Cut away what lies beyond a plane (X, Y or Z)"
                    } else {
                        "Only for 3D drawings: this one has no depth to cut"
                    };
                    if tool_button(
                        ui,
                        ToolIcon::Section,
                        "Section",
                        self.show_section && has_3d,
                        has_3d,
                        flat,
                    )
                    .on_hover_text(section_hint)
                    .clicked()
                    {
                        self.show_section = !self.show_section;
                    }
                    if tool_button(
                        ui,
                        ToolIcon::Inside,
                        "Select inside",
                        self.select_inside,
                        true,
                        flat,
                    )
                    .on_hover_text("Off: a click selects the whole INSERT. On: it selects the part under the pointer. Alt+click does the other.")
                    .clicked()
                    {
                        self.select_inside = !self.select_inside;
                    }
                });
            });
        }
    }

    /// Adds a line to what the command line says.
    fn say(&mut self, line: &str) {
        for l in line.lines() {
            self.cmd_log.push(LogLine::Text(l.to_string()));
        }
        self.trim_log();
    }

    /// A command and what it does, as a table row: the usage in a column of
    /// its own, the help wrapping beside it.
    fn say_row(&mut self, usage: &str, help: &str) {
        self.cmd_log
            .push(LogLine::Row(usage.to_string(), help.to_string()));
        self.trim_log();
    }

    fn trim_log(&mut self) {
        self.cmd_log_rev += 1;
        let n = self.cmd_log.len();
        if n > 200 {
            self.cmd_log.drain(..n - 200);
        }
    }

    /// The command bar's nominal width, in points.
    const BAR_NOMINAL_W: f32 = 420.0;

    /// The command bar, floating over the view near its bottom: a rounded
    /// prompt. Typing a name (or its short form) and Enter runs it; Enter on
    /// an empty line repeats the last one; Up and Down recall; Tab completes.
    /// While the prompt is focused, the output opens as a popup above it.
    fn command_bar(&mut self, ctx: &egui::Context) {
        use egui::{CornerRadius, LayerId, Margin, Order, RectAlign, ScrollArea};

        const GAP: f32 = 12.0; // between the bar and the docked panels below
        let screen = ctx.content_rect();

        // The drawing ends where the lowest dock at the bottom begins; the
        // bar floats just above it, centred in what is left between the
        // side panels. Panels known by the end of the previous frame.
        let mut floor = screen.bottom();
        let mut left = screen.left();
        let mut right = screen.right();
        enum Edge {
            Bottom,
            Left,
            Right,
        }
        for (name, edge) in [
            ("status", Edge::Bottom),
            ("layout_tabs", Edge::Bottom),
            ("diagnostics", Edge::Bottom),
            ("diagnostics_min", Edge::Bottom),
            ("layers", Edge::Left),
            ("layers_min", Edge::Left),
            ("details", Edge::Right),
            ("details_min", Edge::Right),
        ] {
            let Some(st) = egui::containers::panel::PanelState::load(ctx, egui::Id::new(name))
            else {
                continue;
            };
            match edge {
                Edge::Bottom => floor = floor.min(st.rect.top()),
                Edge::Left => left = left.max(st.rect.right()),
                Edge::Right => right = right.min(st.rect.left()),
            }
        }
        // Most of the canvas, but never less than the nominal 420 points, and
        // never more than the canvas itself less a margin each side: the bar
        // shrinks with the canvas and stays clear of the panels.
        let canvas_w = (right - left).max(0.0);
        let bar_w = (canvas_w * 0.72)
            .max(Self::BAR_NOMINAL_W)
            .min((canvas_w - 16.0).max(0.0));
        let stack = screen.bottom() - floor;

        let v = &ctx.style().visuals;
        let tint = |c: Color32, a: u8| Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), a);
        let fill = tint(v.window_fill, if self.dark { 230 } else { 244 });
        let out_fill = tint(v.window_fill, if self.dark { 245 } else { 252 });
        let shadow = egui::Shadow {
            offset: [0, 6],
            blur: 20,
            spread: 0,
            color: Color32::from_black_alpha(if self.dark { 120 } else { 45 }),
        };
        let stroke = Stroke::new(
            1.0_f32,
            v.widgets
                .noninteractive
                .bg_stroke
                .color
                .gamma_multiply(if self.dark { 0.75 } else { 1.0 }),
        );

        let id = egui::Id::new("command_input");
        let out_id = egui::Id::new("command_output");
        let rect_id = out_id.with("rect");
        let engage_id = out_id.with("engage");
        let open_id = out_id.with("open");
        let focused = ctx.memory(|m| m.has_focus(id));
        // The popup is out while the input has focus, and while the user is
        // pressing in it: a press there (a selection, a scrollbar) takes the
        // focus from the input, so a plain "while focused" would slam the
        // popup shut mid-drag. After a release it stays out briefly; a press
        // anywhere else ends it at once.
        let prev_rect: Option<Rect> = ctx.memory(|m| m.data.get_temp(rect_id));
        let now = ctx.input(|i| i.time);
        let pressing = ctx.input(|i| i.pointer.press_origin());
        let press_in_popup = matches!((&prev_rect, &pressing),
            (Some(r), Some(o)) if r.contains(*o));
        if press_in_popup {
            ctx.memory_mut(|m| m.data.insert_temp(engage_id, now + 3.0));
        } else if let Some(o) = pressing {
            // A press elsewhere returns the keyboard to the drawing: egui's
            // own "surrender on click" only reaches widgets that get the
            // click, which a press on empty canvas does not. The focused
            // input re-opens the popup on the next click into it anyway.
            let bar_rect =
                egui::AreaState::load(ctx, egui::Id::new("command_bar")).map(|s| s.rect());
            if !bar_rect.is_some_and(|r| r.contains(o)) {
                ctx.memory_mut(|m| m.surrender_focus(id));
                ctx.memory_mut(|m| m.data.insert_temp::<f64>(engage_id, f64::NEG_INFINITY));
            }
        }
        if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            ctx.memory_mut(|m| m.data.insert_temp::<f64>(engage_id, f64::NEG_INFINITY));
        }
        let engaged = ctx
            .memory(|m| m.data.get_temp::<f64>(engage_id))
            .is_some_and(|until| now < until);
        let open = focused || press_in_popup || engaged;
        // The popup's rect is kept from the last frame it was out. Once it is
        // shut, that rect is gone from the screen: a press where it was must
        // not count as a press in the popup and open it again.
        if !open {
            ctx.memory_mut(|m| m.data.remove::<Rect>(rect_id));
        }
        // For handle_shortcuts, which runs before this: while the popup is
        // out, plain keys mean command typing, not shortcuts.
        ctx.memory_mut(|m| m.data.insert_temp(open_id, open));

        // The input, in its pill.
        let mut run: Option<String> = None;
        let bar = egui::Area::new(egui::Id::new("command_bar"))
            .order(Order::Middle)
            .anchor(
                Align2::CENTER_BOTTOM,
                Vec2::new((left + right) * 0.5 - screen.center().x, -(stack + GAP)),
            )
            .show(ctx, |ui| {
                egui::Frame::new()
                    .corner_radius(CornerRadius::same(9))
                    .inner_margin(Margin::symmetric(7, 6))
                    .fill(fill)
                    .stroke(stroke)
                    .shadow(shadow)
                    .show(ui, |ui| {
                        // The pill is `bar_w` wide, inside its 7-point margins.
                        ui.set_width((bar_w - 14.0).max(0.0));
                        ui.horizontal(|ui| {
                            ui.label(
                                egui::RichText::new(">_")
                                    .monospace()
                                    .strong()
                                    .color(v.hyperlink_color),
                            );
                            // Hints for what else starts like this; a fully
                            // typed name needs no completing and drops out.
                            // A typed alias stays: there is still a name to
                            // complete it to.
                            let typed = self.cmd_input.trim().to_ascii_uppercase();
                            let hint: Vec<&'static str> =
                                crate::command::suggestions(&self.cmd_input)
                                    .into_iter()
                                    .filter(|c| c.name != typed)
                                    .map(|c| c.name)
                                    .collect();
                            // Tab completes (the box locks focus, so Tab stays in it).
                            let focused = ui.memory(|m| m.has_focus(id));
                            let tab = focused && ui.input(|i| i.key_pressed(Key::Tab));
                            // A constant width for the input, with a fixed
                            // slot for the hints after it: showing or clearing
                            // them while typing never moves anything.
                            let w = bar_w * 0.55;
                            let r = ui.add(
                                egui::TextEdit::singleline(&mut self.cmd_input)
                                    .id(id)
                                    .font(egui::TextStyle::Monospace)
                                    .frame(false)
                                    .hint_text("type a command (HELP lists them)")
                                    .lock_focus(true)
                                    .desired_width(w),
                            );
                            // Recall: up/down walk the past commands. This must run
                            // after the widget: it reprocesses the changed text and
                            // would leave the caret at the start, so the pin to the
                            // end has to happen afterwards.
                            if r.has_focus() {
                                let up = ui.input(|i| i.key_pressed(Key::ArrowUp));
                                let down = ui.input(|i| i.key_pressed(Key::ArrowDown));
                                if (up || down) && !self.cmd_recall.is_empty() {
                                    let last = self.cmd_recall.len() - 1;
                                    self.cmd_at = match (self.cmd_at, up) {
                                        (None, true) => Some(last),
                                        (Some(i), true) => Some(i.saturating_sub(1)),
                                        (Some(i), false) if i < last => Some(i + 1),
                                        _ => None,
                                    };
                                    self.cmd_input = self
                                        .cmd_at
                                        .map_or(String::new(), |i| self.cmd_recall[i].clone());
                                    // The caret follows to the end of the line.
                                    if let Some(mut st) = egui::TextEdit::load_state(ui.ctx(), id) {
                                        let end = egui::text::CCursor::new(
                                            self.cmd_input.chars().count(),
                                        );
                                        st.cursor.set_char_range(Some(
                                            egui::text::CCursorRange::one(end),
                                        ));
                                        st.store(ui.ctx(), id);
                                    }
                                }
                            }
                            if tab {
                                // The Tab went in as a character: take it out, complete,
                                // and put the caret at the end.
                                self.cmd_input.retain(|c| c != '\t');
                                // Tab again, with the completion still in the
                                // box, moves to the next match; anything else
                                // starts a new cycle from what is typed.
                                let again = self.cmd_cycle.as_ref().is_some_and(|c| {
                                    c.names.get(c.at).is_some_and(|n| {
                                        n.eq_ignore_ascii_case(self.cmd_input.trim())
                                    })
                                });
                                // Shift+Tab goes the other way, and from the start of a
                                // new cycle it begins at the last match.
                                let back = ui.input(|i| i.modifiers.shift);
                                if again {
                                    if let Some(c) = self.cmd_cycle.as_mut() {
                                        let n = c.names.len();
                                        c.at = if back {
                                            (c.at + n - 1) % n
                                        } else {
                                            (c.at + 1) % n
                                        };
                                    }
                                } else {
                                    let names: Vec<&'static str> =
                                        crate::command::suggestions(&self.cmd_input)
                                            .into_iter()
                                            .map(|c| c.name)
                                            .collect();
                                    let at = if back {
                                        names.len().saturating_sub(1)
                                    } else {
                                        0
                                    };
                                    self.cmd_cycle = (!names.is_empty()).then_some(CmdCycle {
                                        names,
                                        at,
                                        first: 0,
                                    });
                                }
                                if let Some(c) = &self.cmd_cycle {
                                    self.cmd_input = format!("{} ", c.names[c.at]);
                                }
                                if let Some(mut st) = egui::TextEdit::load_state(ui.ctx(), id) {
                                    let end =
                                        egui::text::CCursor::new(self.cmd_input.chars().count());
                                    st.cursor
                                        .set_char_range(Some(egui::text::CCursorRange::one(end)));
                                    st.store(ui.ctx(), id);
                                }
                                r.request_focus();
                            }
                            if std::mem::take(&mut self.cmd_focus) {
                                r.request_focus();
                            }
                            if r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                                let line = self.cmd_input.trim().to_string();
                                let line = if line.is_empty() {
                                    self.cmd_recall.last().cloned().unwrap_or_default()
                                } else {
                                    line
                                };
                                if !line.is_empty() {
                                    run = Some(line);
                                }
                                self.cmd_input.clear();
                                self.cmd_at = None;
                                r.request_focus();
                            } else if r.has_focus() && ui.input(|i| i.key_pressed(Key::Escape)) {
                                self.cmd_input.clear();
                                self.cmd_at = None;
                                r.surrender_focus();
                            }
                            // The hints, right-aligned in the rest of the pill: as
                            // many whole names as fit, then how many are left. Tab
                            // cycles through them and the one chosen is highlighted;
                            // the window moves on to keep it in view.
                            let rest = ui.available_width().max(0.0);
                            let font = egui::TextStyle::Monospace.resolve(ui.style());
                            let color = v.weak_text_color();
                            let cycling = self.cmd_cycle.as_ref().filter(|c| {
                                c.names
                                    .get(c.at)
                                    .is_some_and(|n| n.eq_ignore_ascii_case(self.cmd_input.trim()))
                            });
                            let (names, pick, first): (Vec<&'static str>, Option<usize>, usize) =
                                match cycling {
                                    Some(c) => (c.names.clone(), Some(c.at), c.first),
                                    None => (hint.clone(), None, 0),
                                };
                            let n = names.len();
                            // The width of names start..end with the counts either side.
                            // The font is monospace: the width is the number of
                            // characters times one character's, so no text is
                            // built or laid out per candidate window.
                            let char_w = ui
                                .painter()
                                .layout_no_wrap("x".to_string(), font.clone(), color)
                                .size()
                                .x;
                            let digits = |n: usize| n.to_string().len();
                            let lens: Vec<usize> =
                                names.iter().map(|n| n.chars().count()).collect();
                            // The chosen name sits in a pill with padding either side.
                            let pad = if pick.is_some() {
                                2.0 * HINT_PILL_PAD
                            } else {
                                0.0
                            };
                            let width = |start: usize, end: usize| {
                                let mut chars = lens[start..end].iter().sum::<usize>()
                                    + 2 * (end - start).saturating_sub(1);
                                if start > 0 {
                                    chars += digits(start) + 3;
                                }
                                if end < n {
                                    chars += digits(n - end) + 3;
                                }
                                chars as f32 * char_w + pad
                            };
                            let mut start = first.min(n);
                            if let Some(p) = pick.filter(|&p| p < start) {
                                start = p;
                            }
                            let mut end = start;
                            if n > 0 {
                                while end < n && width(start, end + 1) <= rest {
                                    end += 1;
                                }
                                if let Some(p) = pick.filter(|&p| p >= end) {
                                    // The chosen one is off the end: the window
                                    // moves to end on it.
                                    start = p;
                                    end = p + 1;
                                    while end < n && width(start, end + 1) <= rest {
                                        end += 1;
                                    }
                                }
                                let live = cycling.is_some();
                                if let Some(c) = self.cmd_cycle.as_mut().filter(|_| live) {
                                    c.first = start;
                                }
                            }
                            // Painted by hand, so the chosen name can have a
                            // rounded pill with a border.
                            // The pill has 2 points of padding above and below the text.
                            let text_h = ui.text_style_height(&egui::TextStyle::Monospace);
                            let row_h = text_h + 8.0;
                            let (area, _) = ui
                                .allocate_exact_size(egui::vec2(rest, row_h), egui::Sense::hover());
                            if n > 0 {
                                let painter = ui.painter_at(area);
                                // The pieces, left to right, then laid against the right edge.
                                // A count (+N) is smaller and dimmer than the names.
                                let small = egui::FontId::new(font.size - 2.0, font.family.clone());
                                let dim = color.gamma_multiply(0.6);
                                // (text, chosen, count)
                                let mut pieces: Vec<(String, bool, bool)> = Vec::new();
                                if start > 0 {
                                    pieces.push((format!("+{start}"), false, true));
                                    pieces.push(("  ".to_string(), false, false));
                                }
                                for (i, name) in names.iter().enumerate().take(end).skip(start) {
                                    if i > start {
                                        pieces.push(("  ".to_string(), false, false));
                                    }
                                    pieces.push((name.to_string(), pick == Some(i), false));
                                }
                                if end < n {
                                    pieces.push(("  ".to_string(), false, false));
                                    pieces.push((format!("+{}", n - end), false, true));
                                }
                                let sized: Vec<(String, bool, bool, f32)> = pieces
                                    .into_iter()
                                    .map(|(t, on, count)| {
                                        let f = if count { small.clone() } else { font.clone() };
                                        let w =
                                            painter.layout_no_wrap(t.clone(), f, color).size().x;
                                        let w = if on { w + pad } else { w };
                                        (t, on, count, w)
                                    })
                                    .collect();
                                let total: f32 = sized.iter().map(|p| p.3).sum();
                                let mut x = area.right() - total;
                                let mid = area.center().y;
                                for (t, on, count, w) in sized {
                                    if count {
                                        painter.text(
                                            egui::pos2(x + w * 0.5, mid),
                                            egui::Align2::CENTER_CENTER,
                                            t,
                                            small.clone(),
                                            dim,
                                        );
                                    } else if on {
                                        let pill = egui::Rect::from_center_size(
                                            egui::pos2(x + w * 0.5, mid),
                                            egui::vec2(w, text_h + 4.0),
                                        );
                                        painter.rect(
                                            pill,
                                            egui::CornerRadius::same(HINT_PILL_RADIUS),
                                            v.hyperlink_color.gamma_multiply(0.28),
                                            egui::Stroke::new(1.0_f32, v.hyperlink_color),
                                            egui::StrokeKind::Inside,
                                        );
                                        painter.text(
                                            egui::pos2(x + HINT_PILL_PAD, mid),
                                            egui::Align2::LEFT_CENTER,
                                            t,
                                            font.clone(),
                                            v.strong_text_color(),
                                        );
                                    } else {
                                        painter.text(
                                            egui::pos2(x, mid),
                                            egui::Align2::LEFT_CENTER,
                                            t,
                                            font.clone(),
                                            color,
                                        );
                                    }
                                    x += w;
                                }
                            }
                        });
                    })
            });

        if let Some(line) = run {
            self.say(&format!("Command: {line}"));
            if self.cmd_recall.last() != Some(&line) {
                self.cmd_recall.push(line.clone());
            }
            self.run_command(ctx, &line);
        }

        // The output: a popup over the bar, out while the bar is focused.
        if open {
            // A text selection dragged past the top or bottom of the log
            // scrolls it that way, up to 30 points a frame. egui only scrolls
            // to a cursor it can see, and the one past the edge is clipped.
            // The scroll is set here, not by `scroll_with_delta`, which the
            // log's stick-to-bottom undoes. Last frame's rect and offset.
            let off_id = out_id.with("offset");
            let prev_off: Option<f32> = ctx.memory(|m| m.data.get_temp(off_id));
            let (down, pos) = ctx.input(|i| (i.pointer.primary_down(), i.pointer.latest_pos()));
            let past = match (&prev_rect, pos) {
                (Some(r), Some(p)) if down => {
                    if p.y > r.bottom() {
                        p.y - r.bottom()
                    } else if p.y < r.top() {
                        p.y - r.top()
                    } else {
                        0.0
                    }
                }
                _ => 0.0,
            };
            let drag_to = match prev_off {
                Some(o) if past != 0.0 => {
                    ctx.request_repaint();
                    Some((o + past.clamp(-30.0, 30.0)).max(0.0))
                }
                _ => None,
            };
            egui::Popup::new(
                out_id,
                ctx.clone(),
                bar.response.rect,
                LayerId::new(Order::Foreground, out_id),
            )
            .align(RectAlign::TOP_START)
            .gap(8.0)
            .width(bar.response.rect.width() + 2.0)
            .layout(egui::Layout::top_down(egui::Align::Min))
            .frame(
                egui::Frame::new()
                    .corner_radius(CornerRadius::same(9))
                    .inner_margin(Margin::symmetric(8, 7))
                    .fill(out_fill)
                    .stroke(stroke)
                    .shadow(shadow),
            )
            .show(|ui| {
                let view_h = (screen.height() - stack).max(200.0) * 0.45;
                // The popup's width is the bar's, every frame: an Area keeps the
                // size it had on first open, and would not follow the bar.
                // Its frame has 8 points either side, and the popup is two
                // points wider than the bar.
                ui.set_width((bar.response.rect.width() - 14.0).max(0.0));
                // The popup's height follows the log, capped at the viewport.
                // Claim it here at the top: set_min_height expands the ui
                // down from the cursor, so after the scroll area it would
                // push the content up and leave blank space below it. This
                // raises the popup area's size next frame; the scroll area
                // then fills it.
                let h = ctx
                    .memory(|m| m.data.get_temp::<f32>(out_id.with("h")))
                    .unwrap_or(3.0 * ui.spacing().interact_size.y)
                    .min(view_h.max(3.0 * ui.spacing().interact_size.y));
                ui.set_min_height(h);
                // A line too wide to fit does not wrap: it scrolls
                // (HELP's columns would break).
                let mut area = ScrollArea::vertical()
                    .auto_shrink([false, true])
                    .max_height(view_h.max(3.0 * ui.spacing().interact_size.y))
                    .stick_to_bottom(drag_to.is_none());
                if let Some(o) = drag_to {
                    area = area.vertical_scroll_offset(o);
                }
                let log = area.show(ui, |ui| {
                    if self.cmd_log.is_empty() {
                        ui.label(
                            egui::RichText::new("The commands print here. Type HELP.")
                                .monospace()
                                .weak(),
                        );
                    } else {
                        // The whole log is one label. egui drops a text
                        // selection whose ends it did not see this frame,
                        // and a label scrolled out of view is not seen, so
                        // separate labels lose the selection on a long
                        // scroll. One label keeps both ends in one widget.
                        // Rows are wrapped by hand to the popup's columns,
                        // with continuation lines under the help column.
                        let font = egui::TextStyle::Monospace.resolve(ui.style());
                        let color = ui.visuals().text_color();
                        let char_w = ui
                            .painter()
                            .layout_no_wrap("x".to_string(), font, color)
                            .size()
                            .x;
                        let cols = (ui.available_width() / char_w).floor().max(40.0) as usize;
                        // Wrapped again only when the log or the width changes.
                        if self.cmd_text.0 != self.cmd_log_rev || self.cmd_text.1 != cols {
                            let text: Vec<String> = self
                                .cmd_log
                                .iter()
                                .map(|l| match l {
                                    LogLine::Text(t) => t.clone(),
                                    LogLine::Row(usage, help) => table_row(usage, help, cols),
                                })
                                .collect();
                            self.cmd_text = (self.cmd_log_rev, cols, text.join("\n"));
                        }
                        ui.add(
                            egui::Label::new(
                                egui::RichText::new(self.cmd_text.2.as_str())
                                    .monospace()
                                    .weak(),
                            )
                            .wrap(),
                        );
                    }
                });
                // For the press-inside test next frame, and for the popup's
                // height next frame (capped above).
                ctx.memory_mut(|m| {
                    m.data.insert_temp(rect_id, log.inner_rect);
                    m.data.insert_temp(out_id.with("h"), log.content_size.y);
                    m.data.insert_temp(off_id, log.state.offset.y);
                });
            });
        }
    }

    /// Runs one command line.
    fn run_command(&mut self, ctx: &egui::Context, line: &str) {
        use crate::command::{angles, factor, resolve, split};
        let (word, args) = split(line);
        let Some(cmd) = resolve(word) else {
            self.say(&format!(
                "Unknown command \"{word}\". HELP lists the commands."
            ));
            return;
        };
        let arg = args.to_ascii_uppercase();
        match cmd.name {
            "HELP" => {
                for c in crate::command::COMMANDS {
                    self.say_row(c.usage, c.help);
                }
            }
            "ZOOM" => match arg.as_str() {
                "" | "E" | "EXTENTS" | "A" | "ALL" => self.fit_all = true,
                "S" | "SELECTION" | "O" | "OBJECT" => match self.selection_bounds() {
                    Some(b) => self.zoom_to(Some(b)),
                    None => self.say("Nothing is selected"),
                },
                "P" | "PREVIOUS" => self.view_undo(),
                _ => match factor(&arg) {
                    Some(k) => {
                        self.goal = Goal {
                            scale: self.view.scale * k,
                            center: self.view.center,
                            anchor: None,
                        };
                    }
                    None => self.say("ZOOM [E | S | P | factor]"),
                },
            },
            "EXTENTS" => self.fit_all = true,
            "VIEW" => {
                let norm = |s: &str| -> String {
                    s.chars()
                        .filter(|c| c.is_alphanumeric())
                        .collect::<String>()
                        .to_ascii_uppercase()
                };
                let want = norm(args);
                let found = (!want.is_empty())
                    .then(|| {
                        VIEW_PRESETS
                            .iter()
                            .find(|(n, _)| norm(n) == want)
                            .or_else(|| {
                                VIEW_PRESETS
                                    .iter()
                                    .find(|(n, _)| norm(n).starts_with(&want))
                            })
                    })
                    .flatten();
                match found {
                    Some((name, angle)) => {
                        self.set_view_angle(*angle);
                        self.say(&format!("View: {name}"));
                    }
                    None => self.say("VIEW TOP | BOTTOM | FRONT | BACK | LEFT | RIGHT | SWISO | SEISO | NEISO | NWISO"),
                }
            }
            "VPOINT" => match angles(args) {
                Some((az, el)) => self.set_view_angle((az.rem_euclid(360.0), wrap_elevation(el))),
                None => self.say("VPOINT azimuth elevation (degrees), for example VPOINT 135 35"),
            },
            "SELECT" => {
                if args.is_empty() {
                    self.say("SELECT text | type:LINE layer:0 color:7 ...");
                } else {
                    self.tree_filter = args.to_string();
                    self.left_tab = LeftTab::Objects;
                    self.show_layers = true;
                    self.cmd_select_pending = true;
                }
            }
            "HANDLE" => {
                let Some(doc) = self.doc.clone() else {
                    return;
                };
                let mut found = Vec::new();
                for t in args
                    .split(|c: char| c.is_whitespace() || c == ',')
                    .filter(|t| !t.is_empty())
                {
                    let digits = t
                        .trim_start_matches('#')
                        .trim_start_matches("0x")
                        .trim_start_matches("0X");
                    match u64::from_str_radix(digits, 16) {
                        Ok(h) if doc.describe(h).is_some() => found.push(h),
                        Ok(h) => self.say(&format!("No object with handle {h:X}")),
                        Err(_) => self.say(&format!("{t} is not a hexadecimal handle")),
                    }
                }
                if args.trim().is_empty() {
                    let mut all: Vec<u64> = self.also.iter().copied().collect();
                    all.sort_unstable();
                    all.extend(self.selected);
                    if all.is_empty() {
                        self.say("Nothing is selected. HANDLE hex [hex ...] selects by handle");
                    } else {
                        let list: Vec<String> = all.iter().map(|h| format!("{h:X}")).collect();
                        self.say(&format!("Handle: {}", list.join(" ")));
                    }
                } else if !found.is_empty() {
                    self.say(&format!("{} selected", found.len()));
                    self.set_selection(found);
                    if let Some(b) = self.selection_bounds() {
                        self.zoom_to(Some(b));
                    }
                }
            }
            "SELECTALL" => {
                let mut all: Vec<u64> = self
                    .top_entities
                    .iter()
                    .copied()
                    .filter(|&h| h != 0)
                    .collect();
                all.sort_unstable();
                self.say(&format!("{} selected", all.len()));
                self.set_selection(all);
            }
            "DESELECT" => {
                self.selected = None;
            }
            "ISOLATE" => {
                if self.isolated {
                    self.say("Already isolated: UNISOLATE shows everything");
                } else {
                    self.toggle_isolate();
                }
            }
            "HIDE" => {
                if self.isolated {
                    self.say("Already isolated: UNISOLATE shows everything");
                } else {
                    self.toggle_hide_selection();
                }
            }
            "UNISOLATE" => {
                if self.isolated {
                    self.toggle_isolate();
                }
            }
            "LAYER" => {
                let Some(doc) = self.doc.clone() else {
                    return;
                };
                let (sub, name) = split(args);
                let sub = sub.to_ascii_uppercase();
                let index = |n: &str| {
                    doc.layers
                        .iter()
                        .position(|l| l.name.eq_ignore_ascii_case(n.trim()))
                };
                self.layer_visible.resize(doc.layers.len(), true);
                match (sub.as_str(), name) {
                    ("", _) => {
                        let lines: Vec<String> = doc
                            .layers
                            .iter()
                            .enumerate()
                            .map(|(i, l)| {
                                format!(
                                    "{} {}",
                                    if self.layer_visible[i] { "on " } else { "off" },
                                    l.name
                                )
                            })
                            .collect();
                        self.say(&lines.join("\n"));
                    }
                    ("ALL", _) | ("ON", "") => {
                        self.layer_visible.iter_mut().for_each(|v| *v = true)
                    }
                    ("ON" | "OFF", n) => match index(n) {
                        Some(i) => self.layer_visible[i] = sub == "ON",
                        None => self.say(&format!("No layer \"{n}\"")),
                    },
                    ("ISOLATE" | "ISO", n) => match index(n) {
                        Some(i) => {
                            for (k, v) in self.layer_visible.iter_mut().enumerate() {
                                *v = k == i;
                            }
                        }
                        None => self.say(&format!("No layer \"{n}\"")),
                    },
                    _ => self.say("LAYER ON|OFF|ISOLATE name, LAYER ALL, or LAYER to list them"),
                }
            }
            "LIST" => {
                let (Some(doc), Some(h)) = (self.doc.clone(), self.selected) else {
                    self.say("Nothing is selected");
                    return;
                };
                let n = self.also.len() + 1;
                if n > 1 {
                    self.say(&format!("{n} objects selected; the last one:"));
                }
                match doc.describe(h) {
                    Some(rows) => {
                        let text: String =
                            rows.iter().map(|(k, v)| format!("  {k}: {v}\n")).collect();
                        self.say(text.trim_end());
                    }
                    None => self.say(&format!("Object {h:X} not found")),
                }
            }
            "DIST" => {
                self.measuring = true;
                self.measure.clear();
                self.say("Click two points");
            }
            "SHADE" => match arg.as_str() {
                "2D" | "WIREFRAME" | "W" | "WIRE" | "OFF" => self.set_shaded(false),
                "" | "SHADED" | "S" | "ON" => self.set_shaded(true),
                _ => self.say("SHADE 2D | SHADED"),
            },
            "METAL" => match arg.as_str() {
                "ON" | "" => self.metallic = true,
                "OFF" => self.metallic = false,
                _ => self.say("METAL ON | OFF"),
            },
            "THEME" => match arg.as_str() {
                "DARK" => self.dark = true,
                "LIGHT" => self.dark = false,
                other => match crate::theme::ThemeKind::parse(other) {
                    Some(kind) => self.theme = kind,
                    None => self.say("THEME DARK | LIGHT | CLASSIC | MODERN"),
                },
            },
            "SECTION" => self.show_section = true,
            "LAYOUT" => {
                let Some(doc) = self.doc.clone() else {
                    return;
                };
                let target = if args.is_empty() {
                    None
                } else {
                    args.parse::<usize>()
                        .ok()
                        .filter(|&i| i < doc.layouts.len())
                        .or_else(|| {
                            doc.layouts
                                .iter()
                                .position(|l| l.name.eq_ignore_ascii_case(args))
                        })
                };
                match target {
                    Some(l) => self.switch_layout(l),
                    None => {
                        let lines: Vec<String> = doc
                            .layouts
                            .iter()
                            .enumerate()
                            .map(|(i, l)| {
                                format!(
                                    "{i}  {}{}",
                                    l.name,
                                    if i == self.layout { "  (current)" } else { "" }
                                )
                            })
                            .collect();
                        self.say(&lines.join("\n"));
                    }
                }
            }
            "REGEN" => {
                self.rebuild();
                self.fit_all = false;
            }
            "EXPORT" => {
                let f = match arg.as_str() {
                    "DWG" => Some(ExportFormat::Dwg),
                    "DXF" => Some(ExportFormat::Dxf),
                    "DXFB" | "BINARY" => Some(ExportFormat::DxfBinary),
                    "SVG" => Some(ExportFormat::Svg),
                    "PDF" => Some(ExportFormat::Pdf),
                    "PNG" => Some(ExportFormat::Png),
                    "GEOJSON" | "JSON" => Some(ExportFormat::GeoJson),
                    "KML" => Some(ExportFormat::Kml),
                    "KMZ" => Some(ExportFormat::Kmz),
                    _ => None,
                };
                if let Some(f) = f {
                    self.export_format = f;
                }
                self.export_selection = false;
                self.export_open = self.doc.is_some();
            }
            "OPEN" => self.pick_file(ctx),
            "QUIT" => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
            _ => {}
        }
    }

    fn status_bar(&mut self, ctx: &egui::Context) {
        egui::TopBottomPanel::bottom("status")
            .frame(panel_frame(ctx, 12, 12, 3, 4))
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    match self.cursor {
                        Some(p) => ui.monospace(format!("X {:>14.4}  Y {:>14.4}", p[0], p[1])),
                        None => ui.monospace(format!("{:>34}", "")),
                    };
                    ui.separator();
                    if let Some((text, at)) = &self.note
                        && at.elapsed().as_secs() < 8
                    {
                        ui.label(text);
                        ui.separator();
                    }
                    ui.label(format!("{} primitives", self.geom.primitive_count()));
                    ui.separator();
                    ui.label(format!("scale {:.4} px/unit", self.view.scale));
                    if let Some(p) = &self.path {
                        ui.separator();
                        ui.label(p.display().to_string());
                    }
                });
            });
    }

    /// Go to layout `i` (0 is model space), fitted.
    fn switch_layout(&mut self, i: usize) {
        if i == self.layout {
            return;
        }
        self.layout = i;
        self.selected = None;
        self.rebuild();
        self.fit_all = true;
        self.snap = true;
    }

    /// Tabs under the drawing, as in AutoCAD: Model and the paper space
    /// layouts, the current one raised.
    fn layout_tabs(&mut self, ctx: &egui::Context) {
        let Some(doc) = self.doc.clone() else {
            return;
        };
        if doc.layouts.len() < 2 {
            return;
        }
        let mut go = None;
        egui::TopBottomPanel::bottom("layout_tabs")
            .exact_height(26.0)
            .frame(egui::Frame::NONE.fill(ctx.style().visuals.panel_fill))
            .show(ctx, |ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                // In a narrow panel the tabs scroll sideways rather than run
                // out of the panel.
                egui::ScrollArea::horizontal()
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        ui.horizontal_centered(|ui| {
                            ui.add_space(6.0);
                            for (i, l) in doc.layouts.iter().enumerate() {
                                if layout_tab(ui, &l.name, i == self.layout).clicked() {
                                    go = Some(i);
                                }
                            }
                        });
                    });
            });
        if let Some(i) = go {
            self.switch_layout(i);
        }
    }

    fn diagnostics_panel(&mut self, ctx: &egui::Context) {
        if !self.show_diagnostics {
            return;
        }
        let mut errors: Vec<Diagnostic> = Vec::new();
        if let Some(e) = &self.load_error {
            errors.push(Diagnostic {
                severity: Severity::Error,
                message: e.clone(),
                handle: None,
            });
        }
        let all: Vec<Diagnostic> = errors
            .into_iter()
            .chain(self.all_diagnostics().into_iter().cloned())
            .chain(self.font_notes.iter().cloned())
            .collect();
        let count = |s: Severity| all.iter().filter(|d| d.severity == s).count();
        let (ne, nw, ni) = (
            count(Severity::Error),
            count(Severity::Warning),
            count(Severity::Info),
        );
        let mut clicked: Option<u64> = None;

        if self.min_diagnostics {
            let mut restore = false;
            egui::TopBottomPanel::bottom("diagnostics_min")
                .resizable(false)
                .frame(panel_frame(ctx, 12, 12, 4, 4))
                .show(ctx, |ui| {
                    ui.horizontal(|ui| {
                        restore = restore_button(ui, "Restore the Diagnostics panel", "+");
                        ui.strong("Diagnostics");
                        ui.label(format!("{ne} errors, {nw} warnings, {ni} info"));
                    });
                });
            self.min_diagnostics = !restore;
            return;
        }
        egui::TopBottomPanel::bottom("diagnostics")
            .resizable(true)
            .default_height(150.0)
            .min_height(60.0)
            .frame(panel_frame(ctx, 12, 12, 5, 5))
            .show(ctx, |ui| {
                // Wraps: at a narrow width the chips go onto a second line
                // instead of running under the panels beside it.
                ui.horizontal_wrapped(|ui| {
                    if minimize_button(ui, "Minimize the Diagnostics panel") {
                        self.min_diagnostics = true;
                    }
                    ui.strong("Diagnostics");
                    ui.separator();
                    let sev_color = |s| severity_color(s, self.dark);
                    severity_chip(
                        ui,
                        &mut self.sev_filter[2],
                        format!("{ne} errors"),
                        sev_color(Severity::Error),
                    );
                    severity_chip(
                        ui,
                        &mut self.sev_filter[1],
                        format!("{nw} warnings"),
                        sev_color(Severity::Warning),
                    );
                    severity_chip(
                        ui,
                        &mut self.sev_filter[0],
                        format!("{ni} info"),
                        sev_color(Severity::Info),
                    );
                    if ne == 0 && nw == 0 && self.doc.is_some() {
                        ui.label("— no problems found");
                    }
                });
                ui.separator();
                egui::ScrollArea::both()
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        for d in &all {
                            let idx = match d.severity {
                                Severity::Info => 0,
                                Severity::Warning => 1,
                                Severity::Error => 2,
                            };
                            if !self.sev_filter[idx] {
                                continue;
                            }
                            ui.horizontal(|ui| {
                                ui.label(
                                    egui::RichText::new(match d.severity {
                                        Severity::Error => "ERROR",
                                        Severity::Warning => "WARN ",
                                        Severity::Info => "INFO ",
                                    })
                                    .monospace()
                                    .color(severity_color(d.severity, self.dark)),
                                );
                                match d.handle {
                                    Some(h) => {
                                        let r = ui.add(egui::Button::new(&d.message).frame(false));
                                        if r.on_hover_text("Select this object").clicked() {
                                            clicked = Some(h);
                                        }
                                    }
                                    None => {
                                        ui.label(&d.message);
                                    }
                                }
                            });
                        }
                    });
            });
        if let Some(h) = clicked {
            self.selected = Some(h);
            let b = self.bounds_of(h);
            self.zoom_to(b);
        }
    }

    /// The object tree: layouts with their entities by type, blocks, tables
    /// and the other objects. Rows are virtualised, so a file with tens of
    /// thousands of objects stays fast.
    fn objects_tab(&mut self, ui: &mut egui::Ui, doc: &Arc<Document>) {
        // Built before the installed fonts were scanned: its font rows say
        // "checking": build it again now.
        if self.tree.is_some() && !self.tree_fonts_ready && crate::fonts::ready() {
            self.tree = None;
        }
        let tree = match &self.tree {
            Some(t) => t.clone(),
            None => {
                let status = |name: &str| -> String {
                    if let Some(p) = doc.shx_path(name) {
                        return format!("SHX font {}", p.display());
                    }
                    let spec = FontSpec {
                        name: name.to_string(),
                        bold: false,
                        italic: false,
                    };
                    match crate::fonts::describe(&spec) {
                        Some((family, true)) => format!("installed: {family}"),
                        Some((family, false)) => format!("not installed; drawn with {family}"),
                        None if crate::fonts::ready() => "not installed, no substitute".to_string(),
                        None => "checking installed fonts...".to_string(),
                    }
                };
                let t = Arc::new(doc.tree(&status, &self.layout_extents));
                self.tree_fonts_ready = crate::fonts::ready();
                // The layouts start open.
                if self.tree_open.is_empty()
                    && let Some(&l) = t
                        .roots
                        .iter()
                        .find(|&&r| t.nodes[r].label.starts_with("Layouts"))
                {
                    self.tree_open.insert(l);
                }
                self.tree = Some(t.clone());
                t
            }
        };
        let mut find_has_focus = false;
        // The buttons take their own width from the right; the box fills what
        // is left (a fixed allowance for the buttons overflowed once their
        // padding changed, and the panel grew to fit).
        let row = egui::vec2(ui.available_width(), ui.spacing().interact_size.y);
        ui.allocate_ui_with_layout(
            row,
            egui::Layout::right_to_left(egui::Align::Center),
            |ui| {
                if ui.small_button("Collapse").clicked() {
                    self.tree_open.clear();
                }
                if ui
                    .small_button("?")
                    .on_hover_text(FIND_HELP.join("\n"))
                    .clicked()
                {
                    self.find_help = !self.find_help;
                }
                let find = ui.add(
                    egui::TextEdit::singleline(&mut self.tree_filter)
                        .id_salt("tree_find")
                        .hint_text("find…")
                        .desired_width(ui.available_width().max(40.0)),
                );
                find_has_focus = find.has_focus();
                if std::mem::take(&mut self.focus_find) {
                    find.request_focus();
                }
            },
        );
        // The syntax, while the box is in use (or opened with "?").
        // The syntax, under the find row, opening (and fading in) while the box
        // is in use (or opened with "?"). Its filters are in blue. It is
        // wrapped to the panel's width, which it is bounded by, so the panel
        // does not grow with it. The room it takes grows with the fade, so
        // what is below slides instead of jumping.
        let show = find_has_focus || self.find_help;
        let fade = ui.ctx().animate_bool_with_time_and_easing(
            egui::Id::new("find_hint"),
            show,
            0.22,
            egui::emath::easing::cubic_out,
        );
        if fade > 0.0 {
            let height_id = egui::Id::new("find_hint_height");
            // The full height, as laid out last time (a guess the first time).
            let full: f32 = ui.ctx().data(|d| d.get_temp(height_id)).unwrap_or(48.0);
            let width = ui.available_width();
            let (rect, _) =
                ui.allocate_exact_size(egui::vec2(width, full * fade), egui::Sense::hover());
            let mut hint = ui.new_child(egui::UiBuilder::new().max_rect(
                egui::Rect::from_min_size(rect.min, egui::vec2(width, 600.0)),
            ));
            hint.set_clip_rect(rect.intersect(ui.clip_rect()));
            hint.set_width(width);
            let text = hint.visuals().strong_text_color().linear_multiply(fade);
            let filter = egui::Color32::from_rgb(90, 160, 255).linear_multiply(fade);
            let laid = hint.add(egui::Label::new(find_hint_job(text, filter)).wrap());
            let measured = laid.rect.height();
            if (measured - full).abs() > 0.5 {
                ui.ctx().data_mut(|d| d.insert_temp(height_id, measured));
                ui.ctx().request_repaint();
            }
        }
        // The rows to show: the open part of the tree, or, while searching,
        // every matching object.
        let filter = self.tree_filter.trim().to_lowercase();
        let mut rows: Vec<(usize, usize)> = Vec::new();
        let mut select_all: Vec<u64> = Vec::new();
        let mut truncated = false;
        if filter.is_empty() {
            let mut stack: Vec<(usize, usize)> = tree.roots.iter().rev().map(|&r| (r, 0)).collect();
            while let Some((n, depth)) = stack.pop() {
                rows.push((n, depth));
                if self.tree_open.contains(&n) {
                    stack.extend(tree.nodes[n].children.iter().rev().map(|&c| (c, depth + 1)));
                }
            }
        } else {
            // `key:value` words test an object's properties; the rest is text.
            let (props, text) = split_query(&filter);
            for (i, n) in tree.nodes.iter().enumerate() {
                if (n.handle.is_some() || n.children.is_empty())
                    && n.label.to_lowercase().contains(&text)
                    && props.iter().all(|(k, v)| {
                        n.handle
                            .is_some_and(|h| doc.has_property(h, k, v) == Some(true))
                    })
                {
                    if rows.len() >= 5000 {
                        truncated = true;
                        break;
                    }
                    rows.push((i, 0));
                }
            }
            ui.horizontal(|ui| {
                ui.weak(format!(
                    "{} match{}{}",
                    rows.len(),
                    if rows.len() == 1 { "" } else { "es" },
                    if truncated { " (first 5000)" } else { "" }
                ));
                if rows.len() > 1
                    && ui
                        .small_button("Select all")
                        .on_hover_text("Select every match: Isolate, Hide and Export selection then act on all of them")
                        .clicked()
                {
                    select_all = rows.iter().filter_map(|&(n, _)| tree.nodes[n].handle).collect();
                }
            });
        }
        ui.separator();

        // `show_rows` adds the item spacing itself.
        let row_h = ui
            .text_style_height(&egui::TextStyle::Body)
            .max(ui.spacing().interact_size.y);
        let mut toggle: Option<usize> = None;
        let mut pick: Option<usize> = None;
        let mut zoom: Option<usize> = None;
        egui::ScrollArea::both()
            .auto_shrink([false, false])
            .show_rows(ui, row_h, rows.len(), |ui, range| {
                for &(n, depth) in &rows[range] {
                    let node = &tree.nodes[n];
                    ui.horizontal(|ui| {
                        ui.add_space(depth as f32 * 12.0);
                        if node.children.is_empty() {
                            ui.add_space(16.0);
                        } else {
                            let open = self.tree_open.contains(&n);
                            let (rect, resp) =
                                ui.allocate_exact_size(Vec2::splat(14.0), Sense::click());
                            egui::collapsing_header::paint_default_icon(
                                ui,
                                if open { 1.0 } else { 0.0 },
                                &resp.clone().with_new_rect(rect),
                            );
                            if resp.clicked() {
                                toggle = Some(n);
                            }
                        }
                        let selected = node.handle.is_some()
                            && (node.handle == self.selected
                                || node.handle.is_some_and(|h| self.in_also(h)));
                        // An object that is not drawn in this view cannot be
                        // highlighted or zoomed to: shown dimmed.
                        let drawn = node.handle.is_some_and(|h| self.shown.contains(&h));
                        let text = if node.handle.is_some() && !drawn {
                            egui::RichText::new(&node.label).weak()
                        } else {
                            egui::RichText::new(&node.label)
                        };
                        let mut r = ui.selectable_label(selected, text);
                        if node.handle.is_some() && !drawn {
                            r = r.on_hover_text(
                                "Not drawn in the current layout: click to see its details",
                            );
                        }
                        if r.double_clicked() {
                            if node.handle.is_some() {
                                zoom = Some(n);
                            } else if !node.children.is_empty() {
                                toggle = Some(n);
                            }
                        } else if r.clicked() {
                            pick = Some(n);
                        }
                    });
                }
            });

        if let Some(n) = toggle
            && !self.tree_open.remove(&n)
        {
            self.tree_open.insert(n);
        }
        if std::mem::take(&mut self.cmd_select_pending) {
            // A SELECT from the command line: every match of the find box.
            let all: Vec<u64> = rows
                .iter()
                .filter_map(|&(n, _)| tree.nodes[n].handle)
                .collect();
            if filter.is_empty() || all.is_empty() {
                self.say("Nothing matches");
            } else {
                self.say(&format!("{} selected", all.len()));
                select_all = all;
            }
        }
        if !select_all.is_empty() {
            self.set_selection(select_all);
            self.refresh_selection();
        }
        // A row: show what it belongs to (a layout, or a block definition),
        // select its object, and on double click go to it.
        if let Some(n) = pick.or(zoom) {
            let node = &tree.nodes[n];
            // A row in a layout shows that layout; everything else is
            // selected where it is drawn in the current view.
            if let Some(l) = node.layout
                && l != self.layout
            {
                self.layout = l;
                self.selected = None;
                self.rebuild();
                self.fit_all = true;
                self.snap = true;
            }
            if let Some(h) = node.handle {
                // Selecting is shown in the drawing as it is; a double click
                // also goes there.
                if ui.input(|i| i.modifiers.command) && zoom.is_none() {
                    // Ctrl+click: add to the selection, or take out.
                    let mut m = self.selection_members();
                    if let Some(i) = m.iter().position(|&x| x == h) {
                        m.remove(i);
                    } else {
                        m.push(h);
                    }
                    self.set_selection(m);
                } else {
                    self.selected = Some(h);
                    if zoom.is_none() {
                        self.also.clear();
                        self.also_ver += 1;
                    }
                }
                if zoom.is_some() {
                    self.refresh_selection();
                    let b = self.bounds_of(h);
                    self.zoom_to(b);
                }
            } else if pick.is_some() && !node.children.is_empty() && filter.is_empty() {
                // A group row: a click also opens it.
                if !self.tree_open.remove(&n) {
                    self.tree_open.insert(n);
                }
            }
        }
    }

    fn layers_panel(&mut self, ctx: &egui::Context) {
        if !self.show_layers {
            return;
        }
        if self.min_layers {
            let mut restore = false;
            // The strip's button must fit within it: the frame's default 8 px
            // side margins would leave 12 px for a button that needs some
            // 20 px wide, and the overflow drew a dark band to the right of
            // the strip (`details_min` mirrored it off screen). No side
            // margins; the button is centred in the full 28 px.
            egui::SidePanel::left("layers_min")
                .resizable(false)
                .exact_width(28.0)
                .frame(
                    egui::Frame::side_top_panel(&ctx.style()).inner_margin(egui::Margin {
                        left: 0,
                        right: 0,
                        top: 4,
                        bottom: 4,
                    }),
                )
                .show(ctx, |ui| {
                    restore = ui
                        .vertical_centered(|ui| restore_button(ui, "Restore the Layers panel", "+"))
                        .inner;
                });
            self.min_layers = !restore;
            return;
        }
        egui::SidePanel::left("layers")
            .resizable(true)
            .default_width(230.0)
            .width_range(PANEL_MIN_W..=side_panel_max(ctx, &["details", "details_min"]))
            .frame(panel_frame(ctx, 10, 10, 6, 6))
            .show(ctx, |ui| {
                // The Objects tab scrolls as a whole, so a long object never
                // runs into the pane below; the layer list scrolls by itself
                // and takes all the height (a scroll area inside another
                // leaves a gap under it).
                let scroll_all = self.left_tab == LeftTab::Objects;
                let mut body = |ui: &mut egui::Ui| {
                    let Some(doc) = self.doc.clone() else {
                        ui.horizontal(|ui| {
                            ui.heading("Layers");
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    if minimize_button(ui, "Minimize the Layers panel") {
                                        self.min_layers = true;
                                    }
                                },
                            );
                        });
                        ui.label("Open a DWG or DXF file.");
                        return;
                    };
                    ui.horizontal(|ui| {
                        choice_button(ui, &mut self.left_tab, LeftTab::Layers, "Layers");
                        choice_button(ui, &mut self.left_tab, LeftTab::Objects, "Objects");
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if minimize_button(ui, "Minimize the Layers panel") {
                                self.min_layers = true;
                            }
                        });
                    });
                    ui.separator();
                    if self.left_tab == LeftTab::Objects {
                        self.objects_tab(ui, &doc);
                        return;
                    }
                    ui.horizontal(|ui| {
                        ui.heading(format!("Layers ({})", doc.layers.len()));
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            egui::ComboBox::from_id_salt("layer_sort")
                                .selected_text(self.layer_sort.label())
                                .width(80.0)
                                .show_ui(ui, |ui| {
                                    for k in LayerSort::ALL {
                                        ui.selectable_value(&mut self.layer_sort, k, k.label());
                                    }
                                })
                                .response
                                .on_hover_text("Order of the list");
                        });
                    });
                    ui.horizontal(|ui| {
                        if ui.small_button("All").clicked() {
                            self.layer_visible.iter_mut().for_each(|v| *v = true);
                        }
                        if ui.small_button("None").clicked() {
                            self.layer_visible.iter_mut().for_each(|v| *v = false);
                        }
                        if ui.small_button("Invert").clicked() {
                            self.layer_visible.iter_mut().for_each(|v| *v = !*v);
                        }
                        let w = ui.available_width();
                        ui.add(
                            egui::TextEdit::singleline(&mut self.layer_filter)
                                .hint_text("filter")
                                .desired_width(w),
                        );
                    });
                    ui.separator();
                    let filter = self.layer_filter.to_lowercase();
                    let mut isolate = None;
                    // Layers with nothing in this layout go last, in a group
                    // that starts closed. Only the rows in view are laid out:
                    // a drawing can have thousands of layers.
                    let shown: Vec<usize> = (0..doc.layers.len())
                        .filter(|&i| {
                            filter.is_empty() || doc.layers[i].name.to_lowercase().contains(&filter)
                        })
                        .collect();
                    let used = |i: &usize| self.geom.layer_counts.get(*i).copied().unwrap_or(0) > 0;
                    let (mut full, mut empty): (Vec<usize>, Vec<usize>) =
                        shown.into_iter().partition(used);
                    match self.layer_sort {
                        LayerSort::File => {}
                        LayerSort::Name => {
                            let key = |i: &usize| doc.layers[*i].name.to_lowercase();
                            full.sort_by_key(key);
                            empty.sort_by_key(key);
                        }
                        LayerSort::Count => {
                            let n =
                                |i: &usize| self.geom.layer_counts.get(*i).copied().unwrap_or(0);
                            // Most objects first; equal counts by name.
                            full.sort_by(|a, b| {
                                n(b).cmp(&n(a)).then_with(|| {
                                    doc.layers[*a]
                                        .name
                                        .to_lowercase()
                                        .cmp(&doc.layers[*b].name.to_lowercase())
                                })
                            });
                            empty.sort_by_key(|i| doc.layers[*i].name.to_lowercase());
                        }
                    }
                    // `None` is the group's header.
                    let mut rows: Vec<Option<usize>> = full.into_iter().map(Some).collect();
                    let n_empty = empty.len();
                    if n_empty > 0 {
                        rows.push(None);
                        if self.empty_layers_open || !filter.is_empty() {
                            rows.extend(empty.into_iter().map(Some));
                        }
                    }
                    // (`show_rows` adds the item spacing itself.)
                    let row_h = ui.spacing().interact_size.y;
                    egui::ScrollArea::vertical()
                        .auto_shrink([false, false])
                        .show_rows(ui, row_h, rows.len(), |ui, range| {
                            for row in &rows[range] {
                                match *row {
                                    Some(i) => {
                                        if self.layer_row(ui, &doc, i) {
                                            isolate = Some(i);
                                        }
                                    }
                                    None => {
                                        let open = self.empty_layers_open || !filter.is_empty();
                                        // The arrow is painted (the triangle glyphs are not in
                                        // the proportional font).
                                        let clicked = ui
                                            .horizontal(|ui| {
                                                let (rect, arrow) = ui.allocate_exact_size(
                                                    egui::vec2(16.0, 16.0),
                                                    egui::Sense::click(),
                                                );
                                                let _ = rect;
                                                egui::collapsing_header::paint_default_icon(
                                                    ui,
                                                    if open { 1.0 } else { 0.0 },
                                                    &arrow,
                                                );
                                                let label = ui.selectable_label(
                                                    false,
                                                    format!("Empty layers ({n_empty})"),
                                                );
                                                arrow.clicked() || label.clicked()
                                            })
                                            .inner;
                                        if clicked {
                                            self.empty_layers_open = !self.empty_layers_open;
                                        }
                                    }
                                }
                            }
                        });
                    if let Some(i) = isolate {
                        for (j, v) in self.layer_visible.iter_mut().enumerate() {
                            *v = j == i;
                        }
                    }
                };
                if scroll_all {
                    egui::ScrollArea::both()
                        .auto_shrink([false, false])
                        .show(ui, |ui| body(ui));
                } else {
                    body(ui);
                }
            });
    }

    /// One row of the layer list; `true` when its context menu asked to
    /// isolate the layer.
    fn layer_row(&mut self, ui: &mut egui::Ui, doc: &Document, i: usize) -> bool {
        let l = &doc.layers[i];
        let mut isolate = false;
        ui.horizontal(|ui| {
            ui.checkbox(&mut self.layer_visible[i], "");
            let (r, _) = ui.allocate_exact_size(Vec2::splat(12.0), Sense::hover());
            ui.painter()
                .rect_filled(r, 2.0, self.screen_color(l.color, true));
            ui.painter().rect_stroke(
                r,
                2.0,
                Stroke::new(1.0f32, ui.visuals().weak_text_color()),
                egui::StrokeKind::Inside,
            );
            let mut text = egui::RichText::new(&l.name);
            if !l.on || l.frozen {
                text = text.weak().strikethrough();
            }
            let resp = ui.label(text);
            let mut tags = String::new();
            if l.frozen {
                tags.push_str(" frozen");
            } else if !l.on {
                tags.push_str(" off");
            }
            if l.locked {
                tags.push_str(" locked");
            }
            let n = self.geom.layer_counts.get(i).copied().unwrap_or(0);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.weak(n.to_string());
            });
            resp.on_hover_text(format!(
                "{}\nlinetype: {}{}\n{} objects in this layout\nright-click: isolate",
                l.name,
                if l.linetype.is_empty() {
                    "?"
                } else {
                    &l.linetype
                },
                if tags.is_empty() {
                    String::new()
                } else {
                    format!("\n{}", tags.trim())
                },
                n
            ))
            .context_menu(|ui| {
                if ui.button("Isolate").clicked() {
                    isolate = true;
                    ui.close();
                }
            });
        });
        isolate
    }

    fn details_panel(&mut self, ctx: &egui::Context) {
        let show_view = self.show_view && self.doc.is_some();
        if !self.show_details && !show_view {
            return;
        }
        if self.show_details && self.min_details {
            let mut restore = false;
            // See the comment in `layers_panel`: the button overflows a
            // 28 px strip with the default side margins. No side margins;
            // the button is centred.
            egui::SidePanel::right("details_min")
                .resizable(false)
                .exact_width(28.0)
                .frame(
                    egui::Frame::side_top_panel(&ctx.style()).inner_margin(egui::Margin {
                        left: 0,
                        right: 0,
                        top: 4,
                        bottom: 4,
                    }),
                )
                .show(ctx, |ui| {
                    restore = ui
                        .vertical_centered(|ui| {
                            restore_button(ui, "Restore the Details panel", "+")
                        })
                        .inner;
                });
            self.min_details = !restore;
            return;
        }
        egui::SidePanel::right("details")
            .resizable(true)
            .default_width(300.0)
            .width_range(PANEL_MIN_W..=side_panel_max(ctx, &["layers", "layers_min"]))
            .frame(panel_frame(ctx, 10, 10, 6, 6))
            .show(ctx, |ui| {
                // The pane under the details claims its space first.
                if show_view {
                    // The pane is never scrolled: when the window is too short
                    // for it (it would take more than three quarters of the
                    // panel, which the details above need) it is not shown. Its
                    // height is what it measured last time.
                    let most = ui.available_height() * 0.75;
                    if self.view_pane_height <= most {
                        let shown = egui::TopBottomPanel::bottom("view_pane")
                            .resizable(false)
                            // No side margins: the details panel's own margin
                            // insets it, and the heading lines up under
                            // "Details".
                            .frame(panel_frame(ui.ctx(), 0, 0, 5, 6))
                            .show_inside(ui, |ui| self.view_pane(ui));
                        self.view_pane_height = shown.response.rect.height();
                    }
                }
                if !self.show_details {
                    return;
                }
                // Scrolls, so what is long never runs over the pane below.
                egui::ScrollArea::vertical()
                    .id_salt("details_scroll")
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.heading("Details");
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if minimize_button(ui, "Minimize the Details panel") {
                            self.min_details = true;
                        }
                    });
                });
                ui.separator();
                let Some(doc) = self.doc.clone() else {
                    return;
                };
                let Some(handle) = self.selected else {
                    egui::Grid::new("file").num_columns(2).striped(true).show(ui, |ui| {
                        ui.label("Format");
                        ui.label(format!("{} {:?}", doc.format, doc.drawing.version));
                        ui.end_row();
                        ui.label("Objects");
                        ui.label(doc.drawing.objects.len().to_string());
                        ui.end_row();
                        ui.label("Dimensions");
                        ui.label(if self.geom.is_3d() { "3D" } else { "2D" })
                            .on_hover_text("3D when the drawing has depth (solids, meshes, tilted blocks), otherwise 2D.");
                        ui.end_row();
                        ui.label("Layers");
                        ui.label(doc.layers.len().to_string());
                        ui.end_row();
                        ui.label("Drawn");
                        ui.label(format!(
                            "{} entities, {} primitives",
                            self.top_entities.len(),
                            self.geom.primitive_count()
                        ));
                        ui.end_row();
                        if let Some(b) = self.geom.bounds {
                            ui.label("Extents");
                            ui.add(
                                egui::Label::new(format!(
                                    "({:.3}, {:.3}) – ({:.3}, {:.3})",
                                    b[0], b[1], b[2], b[3]
                                ))
                                .wrap(),
                            );
                            ui.end_row();
                            ui.label("Size");
                            ui.add(
                                egui::Label::new(format!(
                                    "{:.3} × {:.3}",
                                    b[2] - b[0],
                                    b[3] - b[1]
                                ))
                                .wrap(),
                            );
                            ui.end_row();
                        }
                    });
                    ui.add_space(8.0);
                    ui.weak("Click an object in the drawing to see its properties.");
                    // The other way of picking, for a part inside an INSERT.
                    ui.weak("Alt+click picks the part inside an INSERT; Ctrl+click adds to the selection.");
                    ui.weak("I isolates the selection, H hides it. M measures between two clicks.");
                    ui.weak("Shift + drag locks a pan or orbit to one axis.");
                    return;
                };
                if !self.also.is_empty() {
                    let members = self.selection_members();
                    let mut counts: std::collections::BTreeMap<String, usize> = Default::default();
                    for &m in &members {
                        let t = doc.object(m).map_or("?".to_string(), |o| o.type_name.clone());
                        *counts.entry(t).or_default() += 1;
                    }
                    let kinds = counts
                        .iter()
                        .map(|(t, n)| format!("{n} {t}"))
                        .collect::<Vec<_>>()
                        .join(", ");
                    ui.add(egui::Label::new(egui::RichText::new(format!("{} objects selected", members.len())).strong()).truncate())
                        .on_hover_text(format!(
                            "{kinds}\n\nIsolate, Hide and Export selection act on all of them. The details below are of the last one chosen."
                        ));
                    ui.separator();
                }
                match doc.describe(handle) {
                    None => {
                        ui.label(format!("Object {handle:X} not found"));
                    }
                    Some(rows) => {
                        egui::Grid::new("props")
                            .num_columns(2)
                            .striped(true)
                            .show(ui, |ui| {
                                for (k, v) in rows {
                                    ui.label(k);
                                    ui.add(egui::Label::new(v).wrap());
                                    ui.end_row();
                                }
                                if let Some(b) = self.bounds_of(handle) {
                                    // Wrapping labels: the numbers get long
                                    // (map coordinates) in a narrow panel.
                                    ui.label("Extents");
                                    ui.add(
                                        egui::Label::new(format!(
                                            "({:.3}, {:.3}) – ({:.3}, {:.3})",
                                            b[0], b[1], b[2], b[3]
                                        ))
                                        .wrap(),
                                    );
                                    ui.end_row();
                                    ui.label("Size");
                                    ui.add(
                                        egui::Label::new(format!(
                                            "{:.3} × {:.3}",
                                            b[2] - b[0],
                                            b[3] - b[1]
                                        ))
                                        .wrap(),
                                    );
                                    ui.end_row();
                                }
                            });
                    }
                }
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    let b = self.bounds_of(handle);
                    if ui
                        .add_enabled(b.is_some(), egui::Button::new("Zoom to"))
                        .on_disabled_hover_text("This object is not drawn in the current view")
                        .clicked()
                    {
                        self.zoom_to(b);
                    }
                    if ui.button("Deselect").clicked() {
                        self.selected = None;
                    }
                });
                if let Some(o) = doc.object(handle) {
                    ui.add_space(6.0);
                    egui::CollapsingHeader::new("All decoded fields")
                        .default_open(true)
                        .show(ui, |ui| {
                            egui::ScrollArea::both()
                                .max_height(240.0)
                                .auto_shrink([false, true])
                                .show(ui, |ui| {
                                    // Formatted once per object, and cut: a solid
                                    // holds megabytes of modeller data, which
                                    // would be laid out again every frame.
                                    let text = {
                                        let mut c = self.decoded_text.borrow_mut();
                                        if c.as_ref().is_none_or(|(h, _)| *h != handle) {
                                            const LINES: usize = 400;
                                            let full = format!("{:#?}", o.data);
                                            let mut it = full.lines();
                                            let mut cut: String =
                                                it.by_ref().take(LINES).collect::<Vec<_>>().join("\n");
                                            let more = it.count();
                                            if more > 0 {
                                                cut.push_str(&format!("\n… {more} more lines"));
                                            }
                                            *c = Some((handle, Arc::new(cut)));
                                        }
                                        c.as_ref().map(|(_, t)| t.clone()).unwrap_or_default()
                                    };
                                    ui.add(
                                        egui::Label::new(
                                            egui::RichText::new(text.as_str()).monospace().small(),
                                        )
                                        .extend(),
                                    );
                                });
                        });
                }
                    });
            });
    }

    // ---- canvas -----------------------------------------------------------

    /// Whether drawing colours are mapped for a dark background. A paper
    /// layout is drawn on white paper whatever the theme, as in AutoCAD.
    fn ink_dark(&self) -> bool {
        self.dark && self.sheet().is_none()
    }

    /// The current paper layout's sheet, in paper-space units. A sheet the
    /// file does not place is centred on the drawing.
    fn sheet(&self) -> Option<behin_dwg_render::scene::Sheet> {
        if self.layout == 0 {
            return None;
        }
        let mut s = self.doc.as_ref()?.layouts.get(self.layout)?.sheet?;
        if !s.placed {
            let b = self.geom.bounds?;
            let d = [
                (b[0] + b[2] - s.paper[0] - s.paper[2]) / 2.0,
                (b[1] + b[3] - s.paper[1] - s.paper[3]) / 2.0,
            ];
            for r in [&mut s.paper, &mut s.printable] {
                *r = [r[0] + d[0], r[1] + d[1], r[2] + d[0], r[3] + d[1]];
            }
        }
        Some(s)
    }

    /// The canvas's background: on a paper layout, AutoCAD's look of a white
    /// sheet with a shadow on a grey surround and the printable area dashed.
    fn paint_background(&self, painter: &egui::Painter, rect: Rect) {
        let Some(sheet) = self.sheet() else {
            painter.rect_filled(
                rect,
                0.0,
                if self.dark {
                    Color32::from_rgb(20, 22, 26)
                } else {
                    Color32::from_rgb(250, 250, 248)
                },
            );
            return;
        };
        let (surround, shadow, dash) = if self.dark {
            (
                Color32::from_rgb(59, 64, 71),
                Color32::from_rgb(30, 33, 37),
                Color32::from_rgb(110, 110, 110),
            )
        } else {
            (
                Color32::from_rgb(172, 175, 180),
                Color32::from_rgb(110, 113, 118),
                Color32::from_rgb(110, 110, 110),
            )
        };
        painter.rect_filled(rect, 0.0, surround);
        let screen = |r: [f64; 4]| {
            Rect::from_two_pos(
                self.view.to_screen(rect, [r[0], r[1]]),
                self.view.to_screen(rect, [r[2], r[3]]),
            )
        };
        let paper = screen(sheet.paper);
        painter.rect_filled(paper.translate(Vec2::new(5.0, 5.0)), 0.0, shadow);
        painter.rect_filled(paper, 0.0, Color32::WHITE);
        let p = screen(sheet.printable);
        if sheet.printable != sheet.paper && p.width() > 8.0 && p.height() > 8.0 {
            let corners = [
                p.left_top(),
                p.right_top(),
                p.right_bottom(),
                p.left_bottom(),
                p.left_top(),
            ];
            painter.extend(egui::Shape::dashed_line(
                &corners,
                egui::Stroke::new(1.0_f32, dash),
                6.0,
                4.0,
            ));
        }
    }

    /// Map a drawing colour to the on-screen colour for the current background.
    ///
    /// `fill`: a filled area keeps its true colour on a light background (the
    /// darkening that keeps thin yellow lines readable would distort it).
    fn screen_color(&self, rgb: u32, fill: bool) -> Color32 {
        screen_color_for(self.ink_dark(), rgb, fill)
    }

    /// Take a screenshot of the canvas: ask for one once the menu is gone,
    /// and when the window's image comes back, crop it and offer to save it.
    fn screenshot_step(&mut self, ctx: &egui::Context) {
        if self.shot_wait > 0 {
            self.shot_wait -= 1;
            ctx.request_repaint();
            if self.shot_wait == 0 {
                ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(egui::UserData::default()));
            }
        }
        let images: Vec<Arc<egui::ColorImage>> = ctx.input(|i| {
            i.events
                .iter()
                .filter_map(|e| match e {
                    egui::Event::Screenshot { image, .. } => Some(image.clone()),
                    _ => None,
                })
                .collect()
        });
        for img in images {
            let Some(r) = self.shot_rect.take() else {
                continue;
            };
            let Some((rgba, w, h)) = crop_rgba(&img, r, ctx.pixels_per_point()) else {
                self.note = Some(("Nothing to capture".into(), std::time::Instant::now()));
                continue;
            };
            let name = self
                .path
                .as_ref()
                .and_then(|p| p.file_stem())
                .map(|s| format!("{}.png", s.to_string_lossy()))
                .unwrap_or_else(|| "screenshot.png".to_string());
            let dir = self
                .path
                .as_ref()
                .and_then(|p| p.parent().map(PathBuf::from));
            let (tx, ctx2) = (self.tx.clone(), ctx.clone());
            // The dialog blocks: ask on a worker thread.
            std::thread::spawn(move || {
                let mut dialog = rfd::FileDialog::new()
                    .add_filter("PNG image", &["png"])
                    .set_file_name(name);
                if let Some(d) = dir {
                    dialog = dialog.set_directory(d);
                }
                let Some(path) = dialog.save_file() else {
                    return;
                };
                let path = if path.extension().is_none() {
                    path.with_extension("png")
                } else {
                    path
                };
                let note = match image::save_buffer(&path, &rgba, w, h, image::ColorType::Rgba8) {
                    Ok(()) => format!("Saved {} ({w} × {h})", path.display()),
                    Err(e) => format!("Could not save {}: {e}", path.display()),
                };
                let _ = tx.send(Msg::Note(note));
                ctx2.request_repaint();
            });
        }
    }

    /// Keyboard shortcuts. Combinations with Ctrl work while typing in a box
    /// (except those a text box uses itself); plain keys only when not typing,
    /// and none while the command popup is out: its keys mean typing.
    fn handle_shortcuts(&mut self, ctx: &egui::Context) {
        let typing = ctx.wants_keyboard_input()
            || ctx.memory(|m| {
                m.data
                    .get_temp::<bool>(egui::Id::new("command_output").with("open"))
            }) == Some(true);
        // Each key press with the modifiers it was made with: a quick
        // Ctrl+key tap is down and up within one frame, so the modifier
        // state at the end of the frame would say "no Ctrl".
        let presses: Vec<(Key, bool, bool, bool)> = ctx.input(|i| {
            i.events
                .iter()
                .filter_map(|e| match e {
                    egui::Event::Key {
                        key,
                        pressed: true,
                        modifiers,
                        ..
                    } => Some((*key, modifiers.command, modifiers.shift, modifiers.alt)),
                    _ => None,
                })
                .collect()
        });
        for (k, ctrl, shift, alt) in presses {
            // Undo and redo of view changes.
            match (k, ctrl, shift) {
                (Key::Z, true, false) => {
                    self.view_undo();
                    continue;
                }
                (Key::Z, true, true) | (Key::Y, true, _) => {
                    self.view_redo();
                    continue;
                }
                _ => {}
            }
            match (k, ctrl, alt) {
                // File.
                (Key::O, true, _) => self.pick_file(ctx),
                (Key::R, true, _) => {
                    if let Some(p) = self.path.clone() {
                        self.load(ctx, p);
                    }
                }
                (Key::Q, true, _) => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
                // Find, tabs, panels.
                (Key::F, true, _) => {
                    self.left_tab = LeftTab::Objects;
                    self.show_layers = true;
                    self.focus_find = true;
                }
                (Key::Num1, true, _) => {
                    self.left_tab = LeftTab::Layers;
                    self.show_layers = true;
                }
                (Key::Num2, true, _) => {
                    self.left_tab = LeftTab::Objects;
                    self.show_layers = true;
                }
                (Key::B, true, _) => self.show_layers = !self.show_layers,
                (Key::I, true, _) => self.show_details = !self.show_details,
                (Key::I, false, false) if !typing => self.toggle_isolate(),
                (Key::H, false, false) if !typing => self.toggle_hide_selection(),
                (Key::M, false, false) if !typing => {
                    self.measuring = !self.measuring;
                    self.measure.clear();
                }
                (Key::Escape, false, false) if self.measuring => self.measure.clear(),
                (Key::J, true, _) => self.show_diagnostics = !self.show_diagnostics,
                (Key::K, true, _) => self.cmd_focus = true,
                (Key::Enter, false, false) if !typing => self.cmd_focus = true,
                (Key::T, true, _) => self.dark = !self.dark,
                // View.
                (Key::Num0, true, _) => self.fit_all = true,
                (Key::F | Key::Home, false, _) if !typing => self.fit_all = true,
                (Key::Z, false, _) if !typing => {
                    let b = self.selection_bounds();
                    self.zoom_to(b);
                }
                (Key::F11, _, _) => {
                    self.fullscreen = !self.fullscreen;
                    ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(self.fullscreen));
                }
                (Key::PageDown | Key::PageUp, false, _) if !typing => {
                    if let Some(doc) = self.doc.clone()
                        && doc.layouts.len() > 1
                    {
                        let n = doc.layouts.len();
                        self.layout = if k == Key::PageDown {
                            (self.layout + 1) % n
                        } else {
                            (self.layout + n - 1) % n
                        };
                        self.selected = None;
                        self.rebuild();
                        self.fit_all = true;
                        self.snap = true;
                    }
                }
                (Key::ArrowLeft | Key::ArrowRight | Key::ArrowUp | Key::ArrowDown, false, _)
                    if !typing =>
                {
                    // Pan by a fraction of the screen (more with Shift).
                    let step = if shift { 240.0 } else { 60.0 } / self.view.scale;
                    match k {
                        Key::ArrowLeft => self.view.center[0] -= step,
                        Key::ArrowRight => self.view.center[0] += step,
                        Key::ArrowUp => self.view.center[1] += step,
                        _ => self.view.center[1] -= step,
                    }
                    self.goal = Goal {
                        scale: self.view.scale,
                        center: self.view.center,
                        anchor: None,
                    };
                }
                // Selection.
                (Key::Escape, _, _) => self.selected = None,
                (Key::C, true, _) if !typing => {
                    if let (Some(doc), Some(h)) = (&self.doc, self.selected)
                        && let Some(rows) = doc.describe(h)
                    {
                        let mut text: String =
                            rows.iter().map(|(k, v)| format!("{k}: {v}\n")).collect();
                        if let Some(b) = self.bounds_of(h) {
                            text.push_str(&format!(
                                "Extents: ({:.4}, {:.4}) - ({:.4}, {:.4})\n",
                                b[0], b[1], b[2], b[3]
                            ));
                        }
                        ctx.copy_text(text);
                    }
                }
                // Help.
                (Key::F1, _, _) => self.show_help = !self.show_help,
                (Key::Questionmark, _, _) if !typing => self.show_help = !self.show_help,
                _ => {}
            }
        }
    }

    /// The list of shortcuts (F1).
    /// The View angle pane (under the Details): presets, and the azimuth and
    /// elevation as sliders. The angle can also be dragged in the drawing
    /// with the middle or right button.
    /// The view cube: the view as a cube; drag to turn it, click a visible
    /// face to go to that view.
    fn cube(
        &mut self,
        ui: &mut egui::Ui,
        angle: &mut (f64, f64),
        live: &mut bool,
        apply: &mut bool,
    ) {
        // The labels, once the font is known: they are laid flat on the faces.
        if !self.cube_glyphs_done && crate::fonts::ready() {
            self.cube_glyphs_done = true;
            let spec = crate::scene::FontSpec {
                name: "Arial".into(),
                bold: false,
                italic: false,
            };
            if let Some(found) = crate::fonts::resolve(&spec)
                && let Ok(face) = ttf_parser::Face::parse(&found.data, found.index)
            {
                self.cube_glyphs = CUBE_FACES
                    .iter()
                    .map(|(_, name, _)| (*name, crate::label::label(&face, &name.to_uppercase())))
                    .collect();
            }
        }
        // The view cube: it shows the current view. Drag to turn it (as the
        // canvas orbit does); click a visible face to go to that view.
        let side = ui.available_width().clamp(100.0, 130.0);
        let (rect, mut cresp) =
            ui.allocate_exact_size(egui::vec2(side, side), egui::Sense::click_and_drag());
        let visuals = ui.visuals().clone();
        let painter = ui.painter_at(rect);
        let center = rect.center();
        let half = side * 0.5 / 1.85;
        // The angle the cube is drawn at: part way to a clicked face while it
        // turns. Anything else changing the angle ends the turn.
        const TURN: f64 = 0.3;
        let shown = match self.cube_anim {
            Some((from, to, t0)) if *angle == to && !cresp.dragged() => {
                let k = (t0.elapsed().as_secs_f64() / TURN).min(1.0);
                if k >= 1.0 {
                    self.cube_anim = None;
                    *angle
                } else {
                    ui.ctx().request_repaint();
                    let e = 1.0 - (1.0 - k).powi(3);
                    let da = (to.0 - from.0 + 540.0).rem_euclid(360.0) - 180.0;
                    (from.0 + da * e, from.1 + (to.1 - from.1) * e)
                }
            }
            _ => {
                self.cube_anim = None;
                *angle
            }
        };
        let (r, u, d) = view_axes(shown.0, shown.1);
        let project = |p: [f64; 3]| {
            let x = dot3(r, p) as f32;
            let y = dot3(u, p) as f32;
            egui::pos2(center.x + half * x, center.y - half * y)
        };
        // The visible faces (facing the viewer): corners, centre, shade, name, view.
        let mut faces: Vec<CubeFace> = Vec::new();
        for (n, name, view) in CUBE_FACES {
            let facing = dot3(n, d);
            // Edge-on faces are slivers: drawn, they only leave lines behind.
            if facing <= 0.05 {
                continue;
            }
            let k = (0..3).find(|&k| n[k] != 0.0).unwrap_or(0);
            let (i, j) = ((k + 1) % 3, (k + 2) % 3);
            let corner = |a: f64, b: f64| {
                let mut p = [0.0; 3];
                p[k] = n[k];
                p[i] = a;
                p[j] = b;
                project(p)
            };
            let quad = [
                corner(-1.0, -1.0),
                corner(1.0, -1.0),
                corner(1.0, 1.0),
                corner(-1.0, 1.0),
            ];
            // Faces that look straight at the viewer are the brightest; the top
            // is lit a little more than the sides.
            let lit = (0.55 + 0.45 * facing as f32) * if name == "Top" { 1.12 } else { 1.0 };
            let view = if view.0 == f64::MAX {
                (angle.0, view.1)
            } else {
                view
            };
            faces.push(CubeFace {
                quad,
                mid: project(n),
                name,
                index: CUBE_FACES
                    .iter()
                    .position(|(_, nm, _)| *nm == name)
                    .unwrap_or(0),
                facing,
                lit,
                view,
            });
        }
        let under =
            |p: Option<egui::Pos2>| p.and_then(|p| faces.iter().position(|f| in_quad(p, &f.quad)));
        let hovered = under(cresp.hover_pos());
        // The face a drag began on stays lit for the whole drag, even when the
        // pointer moves over another face.
        if cresp.drag_started() {
            self.cube_drag_face = under(cresp.interact_pointer_pos()).map(|i| faces[i].name);
        }
        if cresp.drag_stopped() {
            self.cube_drag_face = None;
        }
        let lit = if cresp.dragged() {
            self.cube_drag_face
                .and_then(|n| faces.iter().position(|f| f.name == n))
        } else {
            hovered
        };
        cresp = if hovered.is_some() {
            cresp.on_hover_cursor(egui::CursorIcon::PointingHand)
        } else {
            cresp.on_hover_cursor(egui::CursorIcon::Grab)
        };
        let cresp = cresp.on_hover_text("Drag to turn the view. Click a face to go to that view.");
        // A soft backdrop and shadow under the cube.
        let dark = visuals.dark_mode;
        painter.rect_filled(
            rect,
            10.0,
            // Dark: a lighter tile than the panel (black on near-black is
            // not seen), so the shadow on it shows.
            if dark {
                Color32::from_white_alpha(12)
            } else {
                Color32::from_black_alpha(14)
            },
        );
        painter.add(egui::Shape::ellipse_filled(
            egui::pos2(center.x, center.y + half * 1.45),
            egui::vec2(half * 0.95, half * 0.18),
            Color32::from_black_alpha(if dark { 190 } else { 35 }),
        ));
        let base = if dark {
            Color32::from_rgb(78, 88, 108)
        } else {
            Color32::from_rgb(196, 204, 218)
        };
        let accent = visuals.selection.bg_fill;
        let edge = if dark {
            Color32::from_white_alpha(38)
        } else {
            Color32::from_black_alpha(34)
        };
        for (idx, f) in faces.iter().enumerate() {
            let mut fill = scale_colour(base, f.lit);
            if lit == Some(idx) {
                fill = mix_colour(fill, accent, 0.55);
            }
            let points = rounded_face(&f.quad, 0.92, 0.2);
            // The outline is drawn as separate segments: a stroked polygon's
            // corners (miters) spike on the tight curves of a rounded tile.
            painter.add(egui::Shape::convex_polygon(
                points.clone(),
                fill,
                egui::Stroke::NONE,
            ));
            let outline = if lit == Some(idx) { accent } else { edge };
            for k in 0..points.len() {
                painter.line_segment(
                    [points[k], points[(k + 1) % points.len()]],
                    egui::Stroke::new(1.0_f32, outline),
                );
            }
            let text = if lit == Some(idx) {
                Color32::WHITE
            } else if dark {
                Color32::from_rgb(226, 232, 242)
            } else {
                Color32::from_rgb(40, 46, 60)
            };
            // A face turned too far from the viewer shows its label squeezed
            // past reading, so it is left unlabelled.
            if f.facing >= 0.3 {
                match self.cube_glyphs.iter().find(|(n, _)| *n == f.name) {
                    Some((_, lab)) => {
                        let (r, u) = face_text_axes(f.name);
                        let n = CUBE_FACES[f.index].0;
                        draw_face_label(&painter, lab, n, r, u, text, &project);
                    }
                    None => {
                        painter.text(
                            f.mid,
                            egui::Align2::CENTER_CENTER,
                            f.name.to_uppercase(),
                            egui::FontId::proportional(10.5),
                            text,
                        );
                    }
                }
            }
        }
        if cresp.dragged() {
            let dd = cresp.drag_delta();
            *angle = orbit_step(*angle, dd.x as f64, dd.y as f64);
            *live = true;
            ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
        } else if cresp.clicked()
            && let Some(idx) = hovered
        {
            let to = faces[idx].view;
            if to != *angle {
                self.cube_anim = Some((shown, to, std::time::Instant::now()));
            }
            *angle = to;
            *apply = true;
        }
        *apply |= cresp.drag_stopped();
    }

    fn view_pane(&mut self, ui: &mut egui::Ui) {
        let mut angle = self.angle_draft.unwrap_or(self.view_angle);
        let mut apply = false;
        ui.horizontal(|ui| {
            ui.heading("View angle");
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let (glyph, hover) = if self.min_view {
                    ("+", "Show the View angle pane")
                } else {
                    ("–", "Minimize the View angle pane")
                };
                if ui.small_button(glyph).on_hover_text(hover).clicked() {
                    self.min_view = !self.min_view;
                }
                if self.min_view {
                    ui.label(view_name(self.view_angle));
                }
            });
        });
        // A line under the heading, as under "Details".
        ui.separator();
        if self.layout != 0 {
            ui.label("Paper space is flat: the angle is for model space.");
            if self.model_3d != Some(false)
                && ui
                    .button("Switch to model space")
                    .on_hover_text(
                        "The drawing has 3D objects; the view angle works in model space",
                    )
                    .clicked()
            {
                self.switch_layout(0);
            }
            return;
        }
        if self.min_view {
            return;
        }
        // The drawing turns as a slider moves; the final angle is applied
        // when it is let go (and a click on a slider's track applies at once).
        let mut live = false;
        egui::Grid::new("angle").num_columns(2).show(ui, |ui| {
            // The value is typed in its own field, of a fixed width, so the
            // slider does not move as the digits change.
            let field =
                |ui: &mut egui::Ui, value: &mut f64, range: std::ops::RangeInclusive<f64>| {
                    ui.add_sized(
                        [64.0, 20.0],
                        egui::DragValue::new(value)
                            .range(range)
                            .speed(0.1)
                            .suffix("°")
                            .fixed_decimals(1),
                    )
                };
            // The wheel over a slider or its field turns it a degree a notch
            // (a tenth of a degree with Shift), and applies at once.
            ui.label("Azimuth");
            let r = ui.add(egui::Slider::new(&mut angle.0, 0.0..=360.0).show_value(false));
            live |= r.changed();
            apply |= r.drag_stopped() || (r.changed() && !r.dragged());
            let v = field(ui, &mut angle.0, 0.0..=360.0);
            live |= v.changed();
            apply |= v.lost_focus() || v.drag_stopped() || (v.changed() && !v.dragged());
            let hover = r.hovered() || v.hovered();
            if wheel_nudge(ui, hover, &mut angle.0, 1.0, 0.0..=360.0) {
                live = true;
                apply = true;
            }
            ui.end_row();
            ui.label("Elevation");
            let r = ui.add(egui::Slider::new(&mut angle.1, -180.0..=180.0).show_value(false));
            live |= r.changed();
            apply |= r.drag_stopped() || (r.changed() && !r.dragged());
            let v = field(ui, &mut angle.1, -180.0..=180.0);
            live |= v.changed();
            apply |= v.lost_focus() || v.drag_stopped() || (v.changed() && !v.dragged());
            let hover = r.hovered() || v.hovered();
            if wheel_nudge(ui, hover, &mut angle.1, 1.0, -180.0..=180.0) {
                live = true;
                apply = true;
            }
            ui.end_row();
        });
        // A little air between the sliders and the cube.
        ui.add_space(8.0);
        ui.horizontal_top(|ui| {
            self.cube(ui, &mut angle, &mut live, &mut apply);
            // The presets wrap in the space beside the cube.
            ui.vertical(|ui| {
                ui.horizontal_wrapped(|ui| {
                    for (name, a) in VIEW_PRESETS {
                        if toggle_button(ui, self.view_angle == *a, *name).clicked() {
                            angle = *a;
                            apply = true;
                        }
                    }
                });
            });
        });
        let mut shaded = self.shaded;
        if ui.checkbox(&mut shaded, "Shaded surfaces").changed() {
            self.set_shaded(shaded);
        }
        ui.add_enabled(
            self.shaded,
            egui::Checkbox::new(&mut self.metallic, "Metallic shading"),
        );
        ui.weak("Drag with the middle or right button to orbit. Shift + drag locks to one axis.");
        if live && !apply {
            self.turn_live(angle);
        }
        if apply {
            self.angle_draft = None;
            self.set_view_angle(angle);
        } else {
            self.angle_draft = (angle != self.view_angle).then_some(angle);
        }
    }

    /// Look from `angle` while a slider moves. When the GPU turns the
    /// drawing (or it builds quickly) the turn happens at once; otherwise at
    /// most every 60 ms, and the latest angle is shown meanwhile
    /// (`angle_draft`).
    fn turn_live(&mut self, angle: (f64, f64)) {
        let cheap = self.can_turn_on_gpu() || self.last_build_ms < 8.0;
        if cheap || self.orbit_built.elapsed() >= std::time::Duration::from_millis(60) {
            self.orbit_built = std::time::Instant::now();
            self.set_view_angle(angle);
        } else {
            self.angle_draft = (angle != self.view_angle).then_some(angle);
        }
    }

    /// Look from `angle` while orbiting: build the drawing again, keeping
    /// the zoom and the selection, and centre on it.
    fn orbit_to(&mut self, angle: (f64, f64)) {
        self.turn_to(angle);
        self.orbit_built = std::time::Instant::now();
    }

    fn about_window(&mut self, ctx: &egui::Context) {
        if !self.show_about {
            return;
        }
        let mut open = true;
        egui::Window::new(window_title("About DWG viewer"))
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
            .show(ctx, |ui| {
                ui.heading("DWG viewer");
                ui.label("Desktop viewer for .dwg and .dxf files");
                ui.add_space(6.0);
                egui::Grid::new("about").num_columns(2).show(ui, |ui| {
                    ui.label("Version");
                    ui.label(env!("CARGO_PKG_VERSION"));
                    ui.end_row();
                    ui.label("Build");
                    ui.label(env!("DWGVIEW_BUILD_ID"));
                    ui.end_row();
                    ui.label("Built");
                    ui.label(env!("DWGVIEW_BUILD_TIME"));
                    ui.end_row();
                });
            });
        self.show_about = open;
    }

    fn help_window(&mut self, ctx: &egui::Context) {
        if !self.show_help {
            return;
        }
        let rows: &[(&str, &str)] = &[
            ("Ctrl+O", "Open a file"),
            ("Ctrl+R", "Reload the file"),
            ("Ctrl+Q", "Quit"),
            ("F / Home / Ctrl+0", "Zoom extents"),
            ("Z", "Zoom to the selection"),
            ("Mouse wheel, + / -", "Zoom about the cursor"),
            ("Arrow keys (Shift: faster)", "Pan"),
            ("Drag", "Pan"),
            (
                "Shift + drag",
                "Lock the pan (or the orbit) to across or up and down",
            ),
            (
                "Middle or right drag",
                "Orbit: change the viewing angle (model space)",
            ),
            ("Right click", "Menu: copy coordinates, save screenshot"),
            ("Click", "Select an object (an INSERT as a whole)"),
            (
                "Alt+click",
                "Select the part under the pointer, inside an INSERT",
            ),
            ("Ctrl+click", "Add to / remove from the selection"),
            ("Double-click", "Zoom to the object"),
            ("PageUp / PageDown", "Previous / next layout"),
            ("Ctrl+F", "Find in the object tree"),
            ("Ctrl+1 / Ctrl+2", "Layers / Objects tab"),
            ("Ctrl+B", "Show or hide the left panel"),
            ("I", "Isolate the selection, or show everything again"),
            (
                "H",
                "Hide the selection and keep the rest, or show everything again",
            ),
            ("M", "Measure: click two points"),
            ("Ctrl+I", "Show or hide the Details panel"),
            ("Ctrl+J", "Show or hide the Diagnostics panel"),
            ("Ctrl+T", "Dark / light background"),
            ("Ctrl+C", "Copy the selection's properties"),
            ("Esc", "Deselect"),
            ("F11", "Full screen"),
            ("F1 / ?", "This list"),
        ];
        let mut open = true;
        egui::Window::new(window_title("Keyboard shortcuts"))
            .open(&mut open)
            .resizable(false)
            .collapsible(false)
            .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
            .show(ctx, |ui| {
                egui::Grid::new("shortcuts")
                    .num_columns(2)
                    .spacing([24.0, 4.0])
                    .striped(true)
                    .show(ui, |ui| {
                        for (k, what) in rows {
                            ui.monospace(*k);
                            ui.label(*what);
                            ui.end_row();
                        }
                    });
            });
        if !open {
            self.show_help = false;
        }
    }

    /// Zoom by `factor` about a screen point; the view eases there.
    fn zoom_about(&mut self, at: Pos2, rect: Rect, factor: f64) {
        let world = self.view.to_world(rect, at);
        self.goal.scale = (self.goal.scale * factor).clamp(MIN_SCALE, MAX_SCALE);
        self.goal.anchor = Some((at, world));
    }

    /// Head for `v`: at once for a new drawing, otherwise by gliding.
    fn go_to(&mut self, v: View) {
        self.goal = Goal {
            scale: v.scale,
            center: v.center,
            anchor: None,
        };
        if std::mem::take(&mut self.snap) {
            self.view = v;
        }
    }

    /// One animation step of the view toward its goal.
    fn ease(&mut self, ctx: &egui::Context, rect: Rect) {
        let g = self.goal;
        let ratio = g.scale / self.view.scale;
        let dt = ctx.input(|i| i.stable_dt).min(0.05) as f64;
        let t = 1.0 - (-dt * EASE_RATE).exp();
        let center_off = match g.anchor {
            Some(_) => 0.0,
            None => {
                let (dx, dy) = (
                    g.center[0] - self.view.center[0],
                    g.center[1] - self.view.center[1],
                );
                (dx.hypot(dy)) * self.view.scale
            }
        };
        if (ratio - 1.0).abs() < 1e-4 && center_off < 0.05 {
            // Arrived: land exactly, and forget the anchor.
            if (ratio - 1.0).abs() > 0.0 || center_off > 0.0 {
                self.view.scale = g.scale;
                if g.anchor.is_none() {
                    self.view.center = g.center;
                }
            }
            if let Some((screen, world)) = g.anchor {
                self.keep_under(rect, screen, world);
            }
            self.goal.anchor = None;
            self.goal.center = self.view.center;
            return;
        }
        self.view.scale = (self.view.scale * ratio.powf(t)).clamp(MIN_SCALE, MAX_SCALE);
        match g.anchor {
            Some((screen, world)) => self.keep_under(rect, screen, world),
            None => {
                self.view.center[0] += (g.center[0] - self.view.center[0]) * t;
                self.view.center[1] += (g.center[1] - self.view.center[1]) * t;
            }
        }
        ctx.request_repaint();
    }

    /// Set the centre so that `world` sits at `screen`.
    fn keep_under(&mut self, rect: Rect, screen: Pos2, world: P) {
        let c = rect.center();
        self.view.center = [
            world[0] - (screen.x - c.x) as f64 / self.view.scale,
            world[1] + (screen.y - c.y) as f64 / self.view.scale,
        ];
    }

    fn canvas(&mut self, ctx: &egui::Context) {
        // Selections made by the panels earlier in this frame count now, so
        // the cached shapes are never built for a stale selection.
        self.refresh_selection();
        egui::CentralPanel::default()
            .frame(egui::Frame::NONE)
            .show(ctx, |ui| {
                let rect = ui.available_rect_before_wrap();
                let resp = ui.allocate_rect(rect, Sense::click_and_drag());
                // Right click (without dragging, which pans) opens the menu.
                if resp.secondary_clicked()
                    && let Some(h) = resp.hover_pos()
                {
                    self.menu_world = Some(self.view.to_world(rect, h));
                }
                let at = self.menu_world;
                resp.context_menu(|ui| {
                    let w = at.unwrap_or([0.0, 0.0]);
                    ui.add(egui::Label::new(
                        egui::RichText::new(format!("X {:.4}   Y {:.4}", w[0], w[1]))
                            .monospace()
                            .weak(),
                    ));
                    if ui.button("Copy coordinates").clicked() {
                        ui.ctx().copy_text(format!("{:.4}, {:.4}", w[0], w[1]));
                        ui.close();
                    }
                    ui.separator();
                    if ui.button("Save screenshot…").clicked() {
                        self.shot_rect = Some(rect);
                        // Two frames: the menu is gone before the capture.
                        self.shot_wait = 2;
                        ui.close();
                    }
                    ui.separator();
                    if ui.button("Zoom extents").clicked() {
                        self.fit_all = true;
                        ui.close();
                    }
                    if let (Some(doc), Some(h)) = (self.doc.clone(), self.selected) {
                        let ty = doc.object(h).map(|o| o.type_name.clone());
                        let layer = doc.describe(h).and_then(|r| {
                            r.into_iter().find(|(k, _)| *k == "Layer").map(|(_, v)| v)
                        });
                        let similar = |key: &str, value: &str| -> Vec<u64> {
                            let mut v: Vec<u64> = self
                                .top_entities
                                .iter()
                                .copied()
                                .filter(|&e| doc.has_property(e, key, value) == Some(true))
                                .collect();
                            v.sort_unstable();
                            v
                        };
                        let mut chosen: Option<Vec<u64>> = None;
                        if let Some(t) = &ty
                            && ui.button(format!("Select all {t}")).clicked()
                        {
                            chosen = Some(similar("type", t));
                            ui.close();
                        }
                        if let Some(l) = &layer
                            && ui.button(format!("Select all on layer {l}")).clicked()
                        {
                            chosen = Some(similar("layer", l));
                            ui.close();
                        }
                        if let Some(mut m) = chosen
                            && !m.is_empty()
                        {
                            // The clicked one stays the main one.
                            m.retain(|&x| x != h);
                            m.push(h);
                            self.set_selection(m);
                        }
                        ui.separator();
                    }
                    let sel = self.selection_bounds();
                    if ui
                        .add_enabled(sel.is_some(), egui::Button::new("Zoom to selection"))
                        .clicked()
                    {
                        self.zoom_to(sel);
                        ui.close();
                    }
                });
                self.canvas_rect = Some(rect);
                let painter = ui.painter_at(rect);
                self.paint_background(&painter, rect);

                // Pending zoom requests need the canvas size.
                if self.want_saved
                    && !self.building
                    && (self.geom.world.is_none() || self.cpu_ready())
                {
                    self.want_saved = false;
                    self.fit_all = false;
                    // The view saved in the file, if it shows some of the
                    // drawing; otherwise the extents.
                    let (az, el) = self.view_angle;
                    let saved = self.saved_view.and_then(|(t, c, h)| {
                        let p = crate::scene::Affine::view(az, el).apply3(t);
                        let c = [p[0] + c[0], p[1] + c[1]];
                        let w = h * rect.width() as f64 / rect.height().max(1.0) as f64;
                        self.geom
                            .bounds
                            .is_some_and(|b| {
                                b[0] <= c[0] + w / 2.0
                                    && b[2] >= c[0] - w / 2.0
                                    && b[1] <= c[1] + h / 2.0
                                    && b[3] >= c[1] - h / 2.0
                            })
                            .then_some((c, h))
                    });
                    if let Some((c, h)) = saved {
                        self.go_to(View {
                            center: c,
                            scale: rect.height() as f64 / h,
                        });
                    } else if let Some(b) = self.visible_bounds().or(self.geom.bounds) {
                        self.go_to(View::fit(rect, b));
                    }
                }
                if self.fit_all && !self.building && (self.geom.world.is_none() || self.cpu_ready())
                {
                    self.fit_all = false;
                    // A paper layout shows its whole sheet, with a little of
                    // the surround, as AutoCAD opens it.
                    let b = self.visible_bounds().or(self.geom.bounds);
                    let b = match (self.sheet(), b) {
                        (Some(s), b) => {
                            let p = s.paper;
                            let b = b.map_or(p, |b| {
                                [
                                    b[0].min(p[0]),
                                    b[1].min(p[1]),
                                    b[2].max(p[2]),
                                    b[3].max(p[3]),
                                ]
                            });
                            let pad = (b[2] - b[0]).max(b[3] - b[1]) * 0.03;
                            Some([b[0] - pad, b[1] - pad, b[2] + pad, b[3] + pad])
                        }
                        (None, b) => b,
                    };
                    if let Some(b) = b {
                        if std::env::var_os("DWGVIEW_FITDBG").is_some() {
                            eprintln!(
                                "fit {:?} vis {:?} geom {:?} rect {:?}",
                                b,
                                self.visible_bounds(),
                                self.geom.bounds,
                                rect
                            );
                        }
                        self.go_to(View::fit(rect, b));
                    }
                }
                if let Some(b) = self.fit_pending.take() {
                    // A single point or a thin entity: keep some context.
                    let pad = ((b[2] - b[0]).max(b[3] - b[1]) * 0.15).max(1e-6);
                    let b = [b[0] - pad, b[1] - pad, b[2] + pad, b[3] + pad];
                    self.go_to(View::fit(rect, b));
                }

                // Input.
                let hover = resp.hover_pos();
                self.cursor = hover.map(|p| self.view.to_world(rect, p));
                // Shift held during a drag locks it to the axis it starts along.
                let shift = ctx.input(|i| i.modifiers.shift);
                let drag = self.locked_drag(&resp, shift);
                // Middle or right drag: orbit (model space), built at most
                // every 60 ms and once more when the button is let go.
                if self.layout == 0
                    && (resp.dragged_by(PointerButton::Middle)
                        || resp.dragged_by(PointerButton::Secondary))
                {
                    let d = drag;
                    self.orbiting = true;
                    let (az, el) = self.orbit_pending.unwrap_or(self.view_angle);
                    self.orbit_pending = Some(orbit_step((az, el), d.x as f64, d.y as f64));
                    ctx.request_repaint();
                }
                if let Some(angle) = self.orbit_pending {
                    let released = resp.drag_stopped();
                    if released {
                        // The last build is the accurate one.
                        self.orbit_pending = None;
                    }
                    // A turn that costs nothing (on the GPU, or a quick build)
                    // follows the pointer every frame.
                    let cheap = self.can_turn_on_gpu() || self.last_build_ms < 8.0;
                    if (released
                        || cheap
                        || self.orbit_built.elapsed() >= std::time::Duration::from_millis(60))
                        && angle != self.view_angle
                    {
                        self.orbit_to(angle);
                    }
                    if released {
                        self.orbiting = false;
                        self.orbit_pivot = None;
                    }
                    if !released {
                        ctx.request_repaint();
                    }
                }
                // A view turned on the GPU is built in full once it rests:
                // picking, the stacking and the extents read the shapes.
                if let Some(t) = self.turn_settle
                    && self.orbit_pending.is_none()
                {
                    let rest = std::time::Duration::from_millis(150);
                    if t.elapsed() >= rest {
                        self.rebuild();
                    } else {
                        ctx.request_repaint_after(rest - t.elapsed());
                    }
                }
                if resp.dragged_by(PointerButton::Primary) {
                    // Panning takes over from any zoom in flight.
                    let d = drag;
                    self.view.center[0] -= d.x as f64 / self.view.scale;
                    self.view.center[1] += d.y as f64 / self.view.scale;
                    self.goal = Goal {
                        scale: self.view.scale,
                        center: self.view.center,
                        anchor: None,
                    };
                }
                if let Some(h) = hover {
                    // Raw (unsmoothed) scroll: the easing below does the smoothing.
                    let (scroll, pinch) = ctx.input(|i| (i.raw_scroll_delta.y, i.zoom_delta()));
                    let factor = (scroll as f64 * WHEEL_ZOOM_PER_POINT).exp() * pinch as f64;
                    if (factor - 1.0).abs() > 1e-9 {
                        self.zoom_about(h, rect, factor);
                    }
                }
                // (Not inside `ctx.input`: asking the context again from within
                // that closure would deadlock.)
                let typing = ctx.wants_keyboard_input();
                let key_zoom = ctx.input(|i| {
                    if typing {
                        1.0
                    } else if i.key_pressed(Key::Plus) || i.key_pressed(Key::Equals) {
                        1.5
                    } else if i.key_pressed(Key::Minus) {
                        1.0 / 1.5
                    } else {
                        1.0
                    }
                });
                if key_zoom != 1.0 {
                    self.zoom_about(hover.unwrap_or(rect.center()), rect, key_zoom);
                }
                self.ease(ctx, rect);
                self.cursor = hover.map(|p| self.view.to_world(rect, p));
                if resp.double_clicked_by(PointerButton::Middle) {
                    self.fit_all = true;
                }
                // Measuring: a click sets a point (two make a measurement).
                if self.measuring
                    && resp.clicked_by(PointerButton::Primary)
                    && let Some(h) = hover
                {
                    let raw = self.view.to_world(rect, h);
                    let p = self.snap_point(raw).unwrap_or(raw);
                    if self.measure.len() == 2 {
                        self.measure.clear();
                    }
                    self.measure.push(p);
                } else if (resp.clicked_by(PointerButton::Primary)
                    || resp.double_clicked_by(PointerButton::Primary))
                    && let Some(h) = hover
                {
                    let w = self.view.to_world(rect, h);
                    let inside = self.select_inside != ctx.input(|i| i.modifiers.alt);
                    let ctrl = ctx.input(|i| i.modifiers.command);
                    let before = self.selection_members();
                    self.select_at(w, inside);
                    if ctrl {
                        // Ctrl+click: add to the selection, or take out.
                        match self.selected {
                            Some(h) => {
                                let mut m = before;
                                if let Some(i) = m.iter().position(|&x| x == h) {
                                    m.remove(i);
                                } else {
                                    m.push(h);
                                }
                                self.set_selection(m);
                            }
                            None => self.set_selection(before),
                        }
                    } else if !self.also.is_empty() {
                        self.also.clear();
                        self.also_ver += 1;
                    }
                    // Double click: go to what is there (nothing: stay).
                    if resp.double_clicked_by(PointerButton::Primary) {
                        let b = self.selection_bounds();
                        self.zoom_to(b);
                    }
                }
                self.update_hover(ctx, rect, hover, resp.dragged());

                if self.doc.is_none() {
                    let msg = match (&self.loading, &self.load_error) {
                        (Some(_), _) => "Loading…".to_string(),
                        (None, Some(e)) => format!("Could not open the file:\n{e}"),
                        _ => {
                            "Open a .dwg or .dxf file (File > Open, Ctrl+O, or drop it here)".into()
                        }
                    };
                    // Wrapped and centred in a box the width of the canvas (less a
                    // margin), so a long error stays in view.
                    let wrap = (rect.width() - 48.0).clamp(120.0, 640.0);
                    let area = egui::Rect::from_min_size(
                        egui::pos2(rect.center().x - wrap / 2.0, rect.center().y - 60.0),
                        Vec2::new(wrap, 200.0),
                    );
                    ui.scope_builder(egui::UiBuilder::new().max_rect(area), |ui| {
                        ui.vertical_centered(|ui| {
                            ui.add(
                                egui::Label::new(
                                    egui::RichText::new(msg)
                                        .size(16.0)
                                        .color(ui.visuals().weak_text_color()),
                                )
                                .wrap(),
                            );
                        });
                    });
                    self.progress_overlay(ui, rect);
                    return;
                }
                // A file that has just opened is not drawn until the view is
                // built and fitted: the bar stays, instead of showing the
                // drawing at the wrong place and then jumping.
                if self.progress.is_none() && (self.fit_all || self.want_saved) {
                    let bar = Rect::from_center_size(rect.center(), Vec2::new(380.0, 22.0));
                    ui.painter().rect_filled(
                        bar.expand(14.0),
                        6.0,
                        Color32::from_black_alpha(if self.dark { 170 } else { 90 }),
                    );
                    ui.put(
                        bar,
                        egui::ProgressBar::new(1.0)
                            .text("Building the view…")
                            .animate(true)
                            .desired_width(380.0),
                    );
                    ui.ctx().request_repaint();
                    return;
                }
                self.paint(&painter, rect);
                self.progress_overlay(ui, rect);
            });
    }

    /// The loading progress bar, over the middle of the canvas.
    fn progress_overlay(&self, ui: &mut egui::Ui, rect: Rect) {
        let Some(p) = &self.progress else {
            return;
        };
        let (label, fraction, counts) = p.snapshot();
        let text = match counts {
            Some((done, total)) => format!("{label}: {done} / {total}"),
            None => label.to_string(),
        };
        let bar = Rect::from_center_size(rect.center(), Vec2::new(380.0, 22.0));
        ui.painter().rect_filled(
            bar.expand(14.0),
            6.0,
            Color32::from_black_alpha(if self.dark { 170 } else { 90 }),
        );
        ui.put(
            bar,
            egui::ProgressBar::new(fraction)
                .text(text)
                .animate(true)
                .desired_width(380.0),
        );
    }

    /// Draw the drawing. The shapes are rebuilt only when something that
    /// affects them changed; hovering a menu repaints the frame, not the model.
    fn paint(&mut self, painter: &egui::Painter, rect: Rect) {
        // While the view changes (and for a moment after) a simplified
        // drawing is built; once it has settled, the full one.
        let now = std::time::Instant::now();
        let at = ([self.view.center[0], self.view.center[1]], self.view.scale);
        if self.last_view != at {
            self.last_view = at;
            self.view_moved = now;
        }
        let moving = std::env::var_os("DWGVIEW_FINE").is_none()
            && now.duration_since(self.view_moved) < SETTLE;
        if moving {
            painter.ctx().request_repaint_after(SETTLE);
        }
        // A click on the canvas this frame came after `canvas` refreshed
        // what goes with the selection: refreshed again, so the GPU
        // selection is built once, for this selection.
        self.refresh_selection();
        self.sync_gpu();
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        std::hash::Hash::hash(&self.layer_visible, &mut hasher);
        let key = PaintKey {
            metallic: self.metallic,
            view: [
                self.view.center[0].to_bits(),
                self.view.center[1].to_bits(),
                self.view.scale.to_bits(),
            ],
            rect: [
                rect.min.x.to_bits(),
                rect.min.y.to_bits(),
                rect.max.x.to_bits(),
                rect.max.y.to_bits(),
            ],
            dark: self.ink_dark(),
            moving,
            selected: self.selected,
            also_ver: self.also_ver,
            sel_gpu: self.gpu.as_ref().map_or(0, |g| g.sel_version),
            layers: std::hash::Hasher::finish(&hasher),
            geom: self.geom_version,
            atlas: painter.ctx().fonts(|f| f.font_image_size()),
            section: self.section.map(|s| (s.axis, s.at.to_bits(), s.flip)),
        };
        // While the view moves, the last frame drawn stands in for the
        // drawing, scaled and moved to the view: as fast as zooming a picture,
        // whatever the size of the drawing. Only while it covers the whole
        // canvas (zooming in, mostly: zoomed out or panned, its edges would
        // be empty) and is not magnified past twice: otherwise the drawing
        // is drawn again and copied. Once the view settles, drawn in full.
        let still = PaintKey {
            view: [0; 3],
            moving: false,
            ..key.clone()
        };
        if moving
            && self.fast_zoom
            && let Some(g) = &self.gpu
            && let Some(snap) = &self.snapshot
            && snap.key == still
        {
            let k = self.view.scale / snap.scale;
            let half = rect.size() / 2.0;
            let d = [
                (snap.center[0] - self.view.center[0]) * self.view.scale / half.x as f64,
                (snap.center[1] - self.view.center[1]) * self.view.scale / half.y as f64,
            ];
            if k <= 2.0 && d[0].abs() <= k - 1.0 && d[1].abs() <= k - 1.0 {
                painter.add(crate::gpu::snapshot_draw(
                    g.shared.clone(),
                    snap.id,
                    k as f32,
                    [d[0] as f32, d[1] as f32],
                    rect,
                ));
                let hover = painter
                    .ctx()
                    .input(|i| i.pointer.hover_pos())
                    .filter(|p| rect.contains(*p));
                self.measure_overlay(painter, rect, hover);
                return;
            }
        }
        let shapes = match self.paint_cache.take() {
            Some((k, shapes)) if k == key => shapes,
            _ => {
                let t = std::time::Instant::now();
                let r = self.build_shapes(painter, rect, if moving { MOVING_LOD } else { 1.0 });
                if let Some(p) = self.prof.as_mut() {
                    p.build_ms.push(t.elapsed().as_secs_f64() * 1e3);
                }
                r
            }
        };
        let t = std::time::Instant::now();
        painter.extend(shapes.iter().cloned());
        // A copy of what was just drawn, for the next frames that move.
        if self.fast_zoom
            && let Some(g) = &self.gpu
            && self.snapshot.as_ref().is_none_or(|s| {
                s.key != still || s.center != self.view.center || s.scale != self.view.scale
            })
        {
            let id = self.snapshot.as_ref().map_or(1, |s| s.id + 1);
            painter.add(crate::gpu::snapshot_capture(g.shared.clone(), id, rect));
            self.snapshot = Some(Snap {
                id,
                key: still,
                center: self.view.center,
                scale: self.view.scale,
            });
        }
        // The measure tool is drawn over the drawing.
        let hover = painter
            .ctx()
            .input(|i| i.pointer.hover_pos())
            .filter(|p| rect.contains(*p));
        self.measure_overlay(painter, rect, hover);
        if let Some(p) = self.prof.as_mut() {
            p.extend_ms.push(t.elapsed().as_secs_f64() * 1e3);
            let mut v = 0usize;
            let mut idx = 0usize;
            for sh in &shapes {
                if let EShape::Mesh(m) = sh {
                    v += m.vertices.len();
                    idx += m.indices.len();
                }
            }
            p.verts.push(v as f64 * 1e-3);
            p.verts.push(idx as f64 * 1e-3);
        }
        self.paint_cache = Some((key, shapes));
    }

    /// The recording the shapes were turned from, when the GPU draws them
    /// lifted from it (see `gpu::Lifted`): a view of a 3D scene.
    fn lifted_template(&self) -> Option<&Arc<behin_dwg_render::turn::Template>> {
        lifted_of(&self.geom)
    }

    /// What the GPU's flat buffers hold: the geometry (its version), or the
    /// recording, whatever the angle it is seen from.
    fn gpu_scene_key(&self) -> u64 {
        match self.lifted_template() {
            Some(t) => t.id() | 1 << 63,
            None => self.scene_version,
        }
    }

    /// Build (or rebuild) the GPU buffers when the geometry or the colours
    /// changed, and hand over the layer visibility and the selection.
    fn sync_gpu(&mut self) {
        let scene_key = self.gpu_scene_key();
        let ink_dark = self.ink_dark();
        let n_layers = self.layer_visible.len();
        let lifted = lifted_of(&self.geom)
            .zip(self.geom.world.as_ref())
            .map(|(t, w)| crate::gpu::Lifted {
                template: t,
                centre: w.scene.centre(),
            });
        // Lifted, the buffers hold the recorded shapes (in the same order).
        let prims: &[crate::scene::Prim] = match &lifted {
            Some(l) => l.template.prims(),
            None => &self.geom.prims,
        };
        // Buffers a worker built for the geometry shown, in this ink.
        let mut pre = self
            .prebuilt
            .take()
            .filter(|p| p.fits(self.scene_version, ink_dark, n_layers));
        let Some(g) = self.gpu.as_mut() else {
            return;
        };
        // The shaded view's surfaces: built once per scene and colour mode,
        // whatever the view.
        if let Some(wv) = &self.geom.world {
            let want = (wv.scene.id, ink_dark);
            if g.world_for != Some(want) {
                let data = match pre.as_mut().and_then(|p| p.world.take()) {
                    Some(data) => data,
                    None => world_buffers(&wv.scene, n_layers, ink_dark),
                };
                g.shared.set_world(data);
                g.world_for = Some(want);
                g.world_sel = None;
            }
            let key = (
                self.selected,
                self.hovered,
                self.geom_version,
                wv.scene.id,
                self.also_ver,
            );
            if g.world_sel != Some(key) {
                // Selected: 255 (orange); hovered: 128 (a lighter tint).
                let flags: Vec<u8> = wv
                    .scene
                    .ids
                    .iter()
                    .map(|&h| {
                        if self.selected == Some(h)
                            || self.sel_users.contains(&h)
                            || self.also.contains(&h)
                        {
                            255
                        } else if self.hovered == Some(h) {
                            128
                        } else {
                            0
                        }
                    })
                    .collect();
                g.world_sel_gen += 1;
                g.shared.set_selection(Arc::new(flags), g.world_sel_gen);
                g.world_sel = Some(key);
            }
        }
        let want = (scene_key, ink_dark);
        if g.built_for != Some(want) {
            let t = std::time::Instant::now();
            let (index, data) = match pre.and_then(|p| p.flat) {
                Some(built) => built,
                None => flat_buffers(&self.geom, n_layers, next_gpu_version(), ink_dark),
            };
            g.version = index.version;
            g.shared.set_data(data);
            g.shared
                .set_pictures(Arc::new(self.geom.pictures.clone()), index.origin, n_layers);
            g.index = Some(Arc::new(index));
            g.built_for = Some(want);
            g.sel = None;
            g.layers_hash = u64::MAX;
            if self.prof.is_some() {
                let index = g.index.as_ref().map(|i| (i.lifted, i.stretch));
                eprintln!(
                    "gpu scene built in {:.0} ms (lifted, stretch: {index:?})",
                    t.elapsed().as_secs_f64() * 1e3
                );
            }
        }
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        std::hash::Hash::hash(&self.layer_visible, &mut hasher);
        let hash = std::hash::Hasher::finish(&hasher);
        if g.layers_hash != hash {
            let mut v: Vec<u8> = self
                .layer_visible
                .iter()
                .map(|&on| if on { 255 } else { 0 })
                .collect();
            v.push(255);
            g.shared.set_layers(Arc::new(v), hash);
            g.layers_hash = hash;
        }
        let key = (self.selected, self.sel_users_key, scene_key, self.also_ver);
        if g.sel.as_ref().map(|s| s.0) != Some(key) {
            let list: Vec<u32> = match self.selected {
                Some(s) => self
                    .geom
                    .prims
                    .iter()
                    .enumerate()
                    .filter(|(_, p)| {
                        p.entity != 0
                            && (p.entity == s
                                || p.source == s
                                || self.sel_users.contains(&p.entity)
                                || self.also.contains(&p.entity)
                                || self.also.contains(&p.source))
                    })
                    .map(|(i, _)| i as u32)
                    .collect(),
                None => Vec::new(),
            };
            g.sel_gpu = g.index.clone().filter(|_| !list.is_empty()).map(|index| {
                g.sel_version += 1;
                let (sel, data) = crate::gpu::build_selection(
                    prims,
                    &list,
                    &index,
                    self.layer_visible.len(),
                    g.sel_version,
                    SEL_COLOR.to_array(),
                    lifted.as_ref(),
                );
                g.shared.set_selection_lines(data);
                sel
            });
            g.sel = Some((key, list));
        }
    }

    fn build_shapes(&self, painter: &egui::Painter, rect: Rect, lod: f64) -> Vec<EShape> {
        use rayon::prelude::*;
        let v = self.view;
        let min = v.to_world(rect, rect.left_bottom());
        let max = v.to_world(rect, rect.right_top());
        let sel_color = SEL_COLOR;
        let cx = BuildCx {
            view: v,
            rect,
            min,
            max,
            dark: self.ink_dark(),
            selected: self.selected,
            sel_users: &self.sel_users,
            also: &self.also,
            layer_visible: &self.layer_visible,
            lod,
        };
        if let Some(g) = &self.gpu
            && let Some(index) = &g.index
        {
            return self.build_shapes_gpu(painter, rect, &cx, g, index);
        }
        // The drawing is cut into stacking segments (see `z_segments`).
        // Inside one, fills are under lines are under text; a later segment
        // is over everything of the earlier ones.
        let starts = self.z_segments(&cx);
        let end_of = |k: usize| starts.get(k + 1).copied().unwrap_or(self.geom.prims.len());
        // Everything but text is built in parallel, in runs of primitives;
        // the runs are joined in their original order, so the stacking does
        // not change.
        const RUN: usize = 2048;
        let mut work: Vec<(usize, &[crate::scene::Prim])> = Vec::new();
        for (k, &from) in starts.iter().enumerate() {
            for c in self.geom.prims[from..end_of(k)].chunks(RUN) {
                work.push((k, c));
            }
        }
        let chunks: Vec<(usize, ChunkOut)> = work
            .par_iter()
            .map(|&(k, c)| (k, build_chunk(&cx, c.iter())))
            .collect();
        // Glyph meshes, with atlas (texel) coordinates until the end.
        let mut text_sel = MeshSet::default();
        let mut seg_text: Vec<(MeshSet, MeshSet)> = Vec::new();
        for (k, &from) in starts.iter().enumerate() {
            let mut laid: Vec<(bool, LaidText)> = Vec::new();
            for p in &self.geom.prims[from..end_of(k)] {
                let Shape::Text(t) = &p.shape else {
                    continue;
                };
                if p.bbox[2] < min[0]
                    || p.bbox[0] > max[0]
                    || p.bbox[3] < min[1]
                    || p.bbox[1] > max[1]
                    || !cx.layer_shown(p.layer)
                {
                    continue;
                }
                let is_sel = cx.is_selected(p);
                let color = if is_sel {
                    sel_color
                } else {
                    cx.screen_color(p.color, false)
                };
                if let Some(l) = self.text_layout(painter, rect, t, color) {
                    laid.push((is_sel, l));
                }
            }
            let (text, sel, text_lines) = Self::place_texts(&laid);
            text_sel.append(sel);
            seg_text.push((text, text_lines));
        }
        let mut all = Vec::new();
        // The atlas may have grown while laying out text: normalise the
        // glyph coordinates by its size now.
        let atlas = painter.ctx().fonts(|f| f.font_image_size());
        let norm = Vec2::new(1.0 / atlas[0] as f32, 1.0 / atlas[1] as f32);
        let mut selected = Vec::new();
        let mut chunks = chunks.into_iter().peekable();
        for (k, (text, text_lines)) in seg_text.into_iter().enumerate() {
            let mut line_runs = Vec::new();
            while let Some((_, c)) = chunks.next_if(|(seg, _)| *seg == k) {
                all.extend(c.fills);
                line_runs.push(c.lines);
                selected.extend(c.selected);
            }
            all.extend(line_runs.into_iter().flatten());
            all.extend(text_lines.finish());
            all.extend(text.finish_textured(norm));
        }
        all.extend(selected);
        all.extend(text_sel.finish_textured(norm));
        all
    }

    /// `build_shapes` with the bulk of the drawing on the GPU: per stacking
    /// segment, a fill callback, the fills the egui path adds, a line
    /// callback, then the rest (dashed lines, text, the selection).
    fn build_shapes_gpu(
        &self,
        painter: &egui::Painter,
        rect: Rect,
        cx: &BuildCx,
        g: &GpuState,
        index: &Arc<crate::gpu::GpuIndex>,
    ) -> Vec<EShape> {
        use crate::gpu::{Pass, ViewParams, callback};
        use rayon::prelude::*;
        // Surfaces (depth tested) are the last primitives: drawn first, under
        // everything else.
        let n = self.geom.tri_start.min(self.geom.prims.len());
        let starts = self.z_segments(cx);
        let end_of = |k: usize| starts.get(k + 1).copied().unwrap_or(n);
        let slice = |list: &[u32], from: usize, to: usize| -> Vec<u32> {
            let a = list.partition_point(|&i| (i as usize) < from);
            let b = list.partition_point(|&i| (i as usize) < to);
            list[a..b].to_vec()
        };
        // The selection is drawn by the GPU too (see `build_selection`), but
        // for what only the egui path draws (exceptions).
        let work: Vec<Vec<&crate::scene::Prim>> = starts
            .iter()
            .enumerate()
            .map(|(k, &from)| {
                slice(&index.exceptions, from, end_of(k))
                    .into_iter()
                    .map(|i| &self.geom.prims[i as usize])
                    .collect()
            })
            .collect();
        let chunks: Vec<ChunkOut> = work
            .par_iter()
            .map(|prims| build_chunk(cx, prims.iter().copied()))
            .collect();

        let sel_color = SEL_COLOR;
        // Lifted buffers are turned by the view's matrix, and culled by their
        // 3D boxes seen through it.
        let world = self.geom.world.as_ref().filter(|_| index.lifted);
        let view = ViewParams {
            center: [
                (cx.view.center[0] - index.origin[0]) as f32,
                (cx.view.center[1] - index.origin[1]) as f32,
            ],
            scale: cx.view.scale as f32,
            lift: world.map(|wv| {
                let off = wv.offset(cx.view.center);
                (
                    std::array::from_fn(|i| wv.rot[i % 3][i / 3] as f32),
                    off.map(|v| v as f32),
                )
            }),
            spin: 0.0,
        };
        let (blocks, tiles) = index.boxes(world.map(|wv| (&wv.rot, wv.k)));
        // The simplified copy of the polylines whose error is under a pixel
        // (a few while the view moves).
        let level = index.level_for(cx.view.scale, 0.6 * cx.lod);
        // Glyphs carry atlas texel coordinates until the atlas size is known.
        let mut text_sel = MeshSet::default();
        let mut seg_text: Vec<(MeshSet, MeshSet)> = Vec::new();
        for (k, &from) in starts.iter().enumerate() {
            let mut laid: Vec<(bool, LaidText)> = Vec::new();
            for i in slice(&index.text, from, end_of(k)) {
                let p = &self.geom.prims[i as usize];
                let Shape::Text(t) = &p.shape else {
                    continue;
                };
                if p.bbox[2] < cx.min[0]
                    || p.bbox[0] > cx.max[0]
                    || p.bbox[3] < cx.min[1]
                    || p.bbox[1] > cx.max[1]
                    || !cx.layer_shown(p.layer)
                {
                    continue;
                }
                let is_sel = cx.is_selected(p);
                let color = if is_sel {
                    sel_color
                } else {
                    cx.screen_color(p.color, false)
                };
                if let Some(l) = self.text_layout(painter, rect, t, color) {
                    laid.push((is_sel, l));
                }
            }
            let (text, sel, text_lines) = Self::place_texts(&laid);
            text_sel.append(sel);
            seg_text.push((text, text_lines));
        }
        let atlas = painter.ctx().fonts(|f| f.font_image_size());
        let norm = Vec2::new(1.0 / atlas[0] as f32, 1.0 / atlas[1] as f32);
        let mut all = Vec::new();
        if let Some(wv) = &self.geom.world {
            let rot = wv.rot;
            // Column-major, as GLSL reads a mat3.
            let rot: [f32; 9] = std::array::from_fn(|i| rot[i % 3][i / 3] as f32);
            let off = wv.offset(cx.view.center);
            let (lo, hi) = (wv.depth[0], wv.depth[1]);
            all.push(crate::gpu::world_callback(
                g.shared.clone(),
                crate::gpu::WorldDraw {
                    version: wv.scene.id * 2 + self.ink_dark() as u64,
                    clear: true,
                    surfaces: self.shaded,
                    rot,
                    off: [off[0] as f32, off[1] as f32, off[2] as f32],
                    depth: [lo as f32, (hi - lo).max(1e-9) as f32],
                    scale: cx.view.scale as f32,
                    clip: self.section_clip(wv),
                    metal: self.metallic,
                },
                rect,
            ));
        }
        if !self.geom.tri_z.is_empty() {
            let m = 2.0 / cx.view.scale;
            let runs = index.visible_runs(
                n,
                self.geom.prims.len(),
                [cx.min[0] - m, cx.min[1] - m, cx.max[0] + m, cx.max[1] + m],
                &blocks,
            );
            // The depth buffer is cleared once, with the first range.
            let fills: Vec<Range<u32>> = runs
                .iter()
                .map(|r| index.fill_off[r.start]..index.fill_off[r.end])
                .collect();
            if !fills.is_empty() {
                all.push(callback(
                    g.shared.clone(),
                    index.version,
                    Pass::Surface(fills, true),
                    view,
                    rect,
                ));
            }
        }
        let mut selected = Vec::new();
        for (k, ((text, text_lines), c)) in seg_text.into_iter().zip(chunks).enumerate() {
            let (from, to) = (starts[k], end_of(k));
            // Only the blocks of primitives that can be on screen (a line's
            // width and a dot's size are within two pixels).
            let m = 2.0 / cx.view.scale;
            let runs = index.visible_runs(
                from,
                to,
                [cx.min[0] - m, cx.min[1] - m, cx.max[0] + m, cx.max[1] + m],
                &blocks,
            );
            let fills: Vec<Range<u32>> = runs
                .iter()
                .map(|r| index.fill_off[r.start]..index.fill_off[r.end])
                .collect();
            if !fills.is_empty() {
                all.push(callback(
                    g.shared.clone(),
                    index.version,
                    Pass::Fill(fills),
                    view,
                    rect,
                ));
            }
            all.extend(c.fills);
            let view_box = [cx.min[0] - m, cx.min[1] - m, cx.max[0] + m, cx.max[1] + m];
            let lines = index.line_ranges(level, from, to, view_box, &tiles);
            if !lines.is_empty() {
                all.push(callback(
                    g.shared.clone(),
                    index.version,
                    Pass::Line(level, lines),
                    view,
                    rect,
                ));
            }
            all.extend(c.lines);
            selected.extend(c.selected);
            all.extend(text_lines.finish());
            all.extend(text.finish_textured(norm));
        }
        if !self.geom.pictures.is_empty() {
            all.push(crate::gpu::pictures_callback(g.shared.clone(), view, rect));
        }
        if let Some(sel) = &g.sel_gpu {
            let c = SEL_COLOR.to_normalized_gamma_f32();
            let half = SEL_COLOR.gamma_multiply(0.5).to_normalized_gamma_f32();
            for (ranges, color) in [(&sel.fills, c), (&sel.hatches, half)] {
                if !ranges.is_empty() {
                    all.push(callback(
                        g.shared.clone(),
                        index.version,
                        Pass::Tint(ranges.clone(), color),
                        view,
                        rect,
                    ));
                }
            }
            all.push(callback(
                g.shared.clone(),
                index.version,
                Pass::Selection(level, g.sel_version),
                view,
                rect,
            ));
        }
        all.extend(selected);
        all.extend(text_sel.finish_textured(norm));
        all
    }

    /// Where the stacking segments start (indices into the primitives; the
    /// first is 0).
    ///
    /// Fills are normally drawn under all lines and text, which is right for
    /// almost every drawing and lets them be batched. A solid fill that comes
    /// *after* things it covers (a legend's opaque background, a wipeout
    /// panel) must hide them, so it starts a new segment, drawn over the
    /// earlier ones. Only visible primitives count, and the number of segments
    /// is capped (and fills of a few pixels do not count) so a drawing with
    /// thousands of overlapping fills keeps its batching.
    fn z_segments(&self, cx: &BuildCx) -> Vec<usize> {
        const MAX_SEGMENTS: usize = 1024;
        let mut starts = vec![0];
        let mut seen: Option<[f64; 4]> = None;
        let scale = cx.view.scale;
        let n = self.geom.tri_start.min(self.geom.prims.len());
        for (i, p) in self.geom.prims[..n].iter().enumerate() {
            let on_ray = matches!(p.shape, Shape::Ray { .. });
            if !on_ray
                && (p.bbox[2] < cx.min[0]
                    || p.bbox[0] > cx.max[0]
                    || p.bbox[3] < cx.min[1]
                    || p.bbox[1] > cx.max[1])
                || !cx.layer_shown(p.layer)
            {
                continue;
            }
            // Too small to hide anything worth the extra batch.
            let big =
                (p.bbox[2] - p.bbox[0]) * scale >= 3.0 && (p.bbox[3] - p.bbox[1]) * scale >= 3.0;
            let covers = match &p.shape {
                Shape::Fill(_) => big,
                Shape::Hatch(h) => h.solid && big,
                _ => false,
            };
            if covers {
                if let Some(s) = seen
                    && starts.len() < MAX_SEGMENTS
                    && p.bbox[0] <= s[2]
                    && p.bbox[2] >= s[0]
                    && p.bbox[1] <= s[3]
                    && p.bbox[3] >= s[1]
                {
                    starts.push(i);
                    seen = None;
                }
                continue;
            }
            // Something a later fill could cover.
            let b = if on_ray {
                [f64::MIN, f64::MIN, f64::MAX, f64::MAX]
            } else {
                p.bbox
            };
            seen = Some(match seen {
                Some(s) => [
                    s[0].min(b[0]),
                    s[1].min(b[1]),
                    s[2].max(b[2]),
                    s[3].max(b[3]),
                ],
                None => b,
            });
        }
        starts
    }

    /// Text laid out for glyph meshes, scaled by the exact ratio between the
    /// wanted size and the integer size it was laid out at. egui rasterises
    /// glyphs at whole-pixel sizes, so asking for a continuously changing
    /// size makes the text hop while zooming; this keeps it smooth. `None`
    /// when nothing of it is drawn.
    ///
    /// A text is one or more runs (a font or height change starts a new one)
    /// placed one after another on the baseline. Laying out needs the
    /// painter's fonts, one text after another; placing the glyphs
    /// ([`place_text`]) does not, and is most of the work.
    fn text_layout(
        &self,
        painter: &egui::Painter,
        rect: Rect,
        t: &TextShape,
        color: Color32,
    ) -> Option<LaidText> {
        // Capital height in pixels, and the em size that gives it.
        let cap = (t.height * self.view.scale) as f32;
        let em = cap / 0.72;
        let anchor = self.view.to_screen(rect, t.pos);
        if !(em.is_finite() && anchor.x.is_finite() && anchor.y.is_finite()) {
            return None;
        }
        if em > 1500.0 || !rect.expand(em * 60.0).contains(anchor) {
            return None;
        }
        let phi = -t.rotation as f32;
        let (sn, cs) = phi.sin_cos();
        let rot = |v: Vec2| Vec2::new(v.x * cs - v.y * sn, v.x * sn + v.y * cs);
        let fx = [0.0, 0.5, 1.0][t.h.min(2) as usize];

        if em < 5.0 {
            // Too small to read: a faint bar of about the text's length, which
            // fades in as it grows rather than switching between two looks.
            let chars = |s: &str| s.lines().map(|l| l.chars().count()).max().unwrap_or(1);
            let n = chars(&t.text) + t.extra.iter().map(|r| chars(&r.text)).sum::<usize>();
            let w = n as f32 * em * 0.5;
            let a = anchor - rot(Vec2::new(fx * w, 0.0));
            let b = a + rot(Vec2::new(w, 0.0));
            return Some(LaidText::Bar([a, b], color.gamma_multiply(0.55)));
        }

        // Lay out every run first: the total width places the block.
        let mut runs: Vec<LaidRun> = Vec::with_capacity(1 + t.extra.len());
        let parts = std::iter::once((&t.text, t.height, t.style))
            .chain(t.extra.iter().map(|r| (&r.text, r.height, r.style)));
        for (text, height, style) in parts {
            let cap_i = (height * self.view.scale) as f32;
            let em_i = (cap_i / 0.72).max(1.0);
            let q = em_i.round().clamp(8.0, 400.0);
            let r = em_i / q;
            let slot = self.font_slots.get(style.font as usize).cloned().flatten();
            let (family, synth) = match slot {
                Some(s) => (s.family, s.synth_italic),
                None => (egui::FontFamily::Proportional, false),
            };
            let galley = painter.layout_no_wrap(text.clone(), FontId::new(q, family), color);
            let size = galley.size();
            // Distance from the galley's top to the first baseline.
            let baseline = galley
                .rows
                .first()
                .and_then(|row| row.glyphs.first().map(|g| row.pos.y + g.pos.y))
                .unwrap_or(size.y * 0.8);
            let wf = if style.width > 0.0 {
                style.width as f32
            } else {
                1.0
            };
            // Shear (x per unit above the baseline): the oblique angle, or an
            // upright face standing in for an italic.
            let shear = style.oblique.tan() as f32 + if synth { 0.21 } else { 0.0 };
            runs.push(LaidRun {
                galley,
                r,
                wf,
                shear,
                baseline,
                cap: cap_i,
            });
        }
        let total: f32 = runs.iter().map(|l| l.galley.size().x * l.r * l.wf).sum();
        Some(LaidText::Runs {
            runs,
            anchor,
            sn,
            cs,
            cursor: -fx * total,
            v: t.v,
            color,
        })
    }

    /// The glyph meshes of laid-out texts, in their order: `(glyphs,
    /// selected glyphs, bars)` from `(selected, text)` pairs. Texts are
    /// placed in parallel, in runs whose meshes are then joined in order.
    fn place_texts(items: &[(bool, LaidText)]) -> (MeshSet, MeshSet, MeshSet) {
        use rayon::prelude::*;
        const RUN: usize = 256;
        let parts: Vec<(MeshSet, MeshSet, MeshSet)> = items
            .par_chunks(RUN)
            .map(|run| {
                let (mut text, mut sel, mut lines) = Default::default();
                for (is_sel, l) in run {
                    let set = if *is_sel { &mut sel } else { &mut text };
                    place_text(l, set, &mut lines);
                }
                (text, sel, lines)
            })
            .collect();
        let (mut text, mut sel, mut lines) =
            (MeshSet::default(), MeshSet::default(), MeshSet::default());
        for (t, s, l) in parts {
            text.append(t);
            sel.append(s);
            lines.append(l);
        }
        (text, sel, lines)
    }
}

/// One run of a text, laid out ([`App::text_layout`]).
struct LaidRun {
    galley: std::sync::Arc<egui::Galley>,
    /// The wanted size over the size laid out at.
    r: f32,
    wf: f32,
    shear: f32,
    baseline: f32,
    cap: f32,
}

/// A text laid out for the screen: what placing its glyphs needs.
enum LaidText {
    /// Too small to read: a faint bar, and its colour.
    Bar([Pos2; 2], Color32),
    Runs {
        runs: Vec<LaidRun>,
        anchor: Pos2,
        /// Sine and cosine of the on-screen rotation.
        sn: f32,
        cs: f32,
        /// Where the first run starts along the baseline.
        cursor: f32,
        /// The vertical alignment.
        v: u8,
        color: Color32,
    },
}

/// The glyphs of a laid-out text into `glyphs`, or its bar into `lines`.
fn place_text(l: &LaidText, glyphs: &mut MeshSet, lines: &mut MeshSet) {
    let (runs, anchor, sn, cs, mut cursor, v, color) = match l {
        LaidText::Bar(ab, color) => {
            add_polyline(lines, ab, 0.5, *color);
            return;
        }
        LaidText::Runs {
            runs,
            anchor,
            sn,
            cs,
            cursor,
            v,
            color,
        } => (runs, *anchor, *sn, *cs, *cursor, *v, *color),
    };
    let rot = |v: Vec2| Vec2::new(v.x * cs - v.y * sn, v.x * sn + v.y * cs);
    for l in runs {
        let size = l.galley.size();
        let ref_y = match v {
            0 => l.baseline * l.r,
            1 => l.baseline * l.r - l.cap / 2.0,
            2 => l.baseline * l.r - l.cap,
            _ => size.y * l.r,
        };
        // Top-left of this run's galley on screen.
        let origin = anchor + rot(Vec2::new(cursor, -ref_y));
        cursor += size.x * l.r * l.wf;
        for row in &l.galley.rows {
            let mesh = &row.row.visuals.mesh;
            if mesh.is_empty() {
                continue;
            }
            let m = glyphs.cur();
            let base = m.vertices.len() as u32;
            for v in &mesh.vertices {
                let g = row.pos.to_vec2() + v.pos.to_vec2();
                let local = Vec2::new((g.x + (l.baseline - g.y) * l.shear) * l.r * l.wf, g.y * l.r);
                let c = if v.color == Color32::PLACEHOLDER {
                    color
                } else {
                    v.color
                };
                m.vertices.push(egui::epaint::Vertex {
                    pos: origin + rot(local),
                    uv: v.uv,
                    color: c,
                });
            }
            m.indices.extend(mesh.indices.iter().map(|i| i + base));
        }
    }
}

/// The recording a geometry's flat shapes are drawn from, lifted to the
/// drawing on the GPU, when it has one (and a shaded scene to turn with).
fn lifted_of(geom: &Geometry) -> Option<&Arc<behin_dwg_render::turn::Template>> {
    // DWGVIEW_NOLIFT (testing): turn by building again, as before.
    if std::env::var_os("DWGVIEW_NOLIFT").is_some() {
        return None;
    }
    geom.turn.as_ref().filter(|_| geom.world.is_some())
}

/// A new version for GPU buffers, from the UI thread or a worker.
fn next_gpu_version() -> u64 {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

/// The flat GPU buffers of `geom` in `dark` ink: of its recording, lifted,
/// when it has one (see [`lifted_of`]).
fn flat_buffers(
    geom: &Geometry,
    n_layers: usize,
    version: u64,
    dark: bool,
) -> (crate::gpu::GpuIndex, crate::gpu::GpuData) {
    let color = move |rgb, fill| screen_color_for(dark, rgb, fill).to_array();
    let lifted = lifted_of(geom)
        .zip(geom.world.as_ref())
        .map(|(t, w)| crate::gpu::Lifted {
            template: t,
            centre: w.scene.centre(),
        });
    match &lifted {
        // Lifted, the buffers hold the recorded shapes (in the same order).
        Some(l) => {
            let prims = l.template.prims();
            crate::gpu::build(
                prims,
                n_layers,
                version,
                None,
                (prims.len(), &[]),
                Some(l),
                &color,
            )
        }
        None => crate::gpu::build(
            &geom.prims,
            n_layers,
            version,
            geom.bounds.map(|b| (b[2] - b[0]).max(b[3] - b[1])),
            (geom.tri_start, &geom.tri_z),
            None,
            &color,
        ),
    }
}

/// The GPU buffers of a shaded scene's surfaces in `dark` ink.
fn world_buffers(
    scene: &behin_dwg_render::scene::WorldScene,
    n_layers: usize,
    dark: bool,
) -> crate::gpu::WorldGpu {
    crate::gpu::build_world(scene, n_layers, scene.id * 2 + dark as u64, &|rgb, fill| {
        screen_color_for(dark, rgb, fill).to_array()
    })
}

/// GPU buffers built by the worker that built a geometry, so the UI thread
/// does not stop to build them when it shows it. `sync_gpu` takes them when
/// they are for the geometry shown, in its ink, with its layers; else it
/// builds them itself, as for a change of colours.
struct Prebuilt {
    /// The `scene_version` of the geometry they are for, once shown.
    scene_version: u64,
    dark: bool,
    n_layers: usize,
    flat: Option<(crate::gpu::GpuIndex, crate::gpu::GpuData)>,
    world: Option<crate::gpu::WorldGpu>,
}

impl Prebuilt {
    fn new(geom: &Geometry, n_layers: usize, dark: bool) -> Prebuilt {
        let (flat, world) = rayon::join(
            || flat_buffers(geom, n_layers, next_gpu_version(), dark),
            || {
                geom.world
                    .as_ref()
                    .map(|w| world_buffers(&w.scene, n_layers, dark))
            },
        );
        Prebuilt {
            scene_version: 0,
            dark,
            n_layers,
            flat: Some(flat),
            world,
        }
    }

    /// Whether they are for the geometry shown as `scene_version`, drawn in
    /// `dark` ink with `n_layers` layers.
    fn fits(&self, scene_version: u64, dark: bool, n_layers: usize) -> bool {
        self.scene_version == scene_version && self.dark == dark && self.n_layers == n_layers
    }

    /// For the geometry shown as `scene_version`.
    fn shown_as(mut self: Box<Self>, scene_version: u64) -> Box<Self> {
        self.scene_version = scene_version;
        self
    }
}

/// An installed font a drawing font resolved to.
#[derive(Clone, PartialEq)]
struct FontSlot {
    family: egui::FontFamily,
    /// Italic was asked for and the face is upright: shear it.
    synth_italic: bool,
}

fn screen_color_for(dark: bool, rgb: u32, fill: bool) -> Color32 {
    let c = behin_dwg_render::export::screen_rgb(dark, rgb, fill);
    Color32::from_rgb((c >> 16) as u8, (c >> 8) as u8, c as u8)
}

/// What building the shapes of a primitive needs, shareable between threads.
struct BuildCx<'a> {
    view: View,
    rect: Rect,
    min: P,
    max: P,
    dark: bool,
    selected: Option<u64>,
    sel_users: &'a std::collections::HashSet<u64>,
    also: &'a std::collections::HashSet<u64>,
    layer_visible: &'a [bool],
    /// Detail scale: 1 for a still view; larger while the view moves, so
    /// features under that many times the usual size are simplified.
    lod: f64,
}

impl BuildCx<'_> {
    fn layer_shown(&self, layer: u32) -> bool {
        layer == NO_LAYER
            || self
                .layer_visible
                .get(layer as usize)
                .copied()
                .unwrap_or(true)
    }

    fn is_selected(&self, p: &crate::scene::Prim) -> bool {
        match self.selected {
            Some(s) => {
                p.entity != 0
                    && (p.entity == s
                        || p.source == s
                        || self.sel_users.contains(&p.entity)
                        || self.also.contains(&p.entity)
                        || self.also.contains(&p.source))
            }
            None => false,
        }
    }

    fn screen_color(&self, rgb: u32, fill: bool) -> Color32 {
        screen_color_for(self.dark, rgb, fill)
    }
}

/// The meshes and selection shapes of a run of primitives.
struct ChunkOut {
    fills: Vec<EShape>,
    lines: Vec<EShape>,
    selected: Vec<EShape>,
}

/// Build everything but text for `prims`: fills, lines and dots go into a few
/// big meshes, the selection stays individual shapes.
/// The colour of the selection.
const SEL_COLOR: Color32 = Color32::from_rgb(255, 160, 0);

fn build_chunk<'a>(cx: &BuildCx, prims: impl Iterator<Item = &'a crate::scene::Prim>) -> ChunkOut {
    let (v, rect, min, max) = (cx.view, cx.rect, cx.min, cx.max);
    let lod = cx.lod;
    let sel_color = SEL_COLOR;
    let mut fills = MeshSet::default();
    let mut lines = MeshSet::default();
    let mut selected: Vec<EShape> = Vec::new();
    for p in prims {
        if (!matches!(p.shape, Shape::Ray { .. })
            && (p.bbox[2] < min[0]
                || p.bbox[0] > max[0]
                || p.bbox[3] < min[1]
                || p.bbox[1] > max[1]))
            || !cx.layer_shown(p.layer)
        {
            continue;
        }
        let is_sel = cx.is_selected(p);
        let color = if is_sel {
            sel_color
        } else {
            cx.screen_color(p.color, false)
        };
        let stroke = Stroke::new(if is_sel { 2.5f32 } else { 1.0f32 }, color);
        let px_w = (p.bbox[2] - p.bbox[0]) * v.scale;
        let px_h = (p.bbox[3] - p.bbox[1]) * v.scale;
        match &p.shape {
            Shape::Poly { pts, closed } => {
                if px_w < 0.5 * lod && px_h < 0.5 * lod && !is_sel {
                    add_dot(fills.cur(), v.to_screen(rect, pts[0]), color);
                    continue;
                }
                let mut s: Vec<Pos2> = Vec::with_capacity(pts.len().min(256) + 1);
                if px_w < 3.0 * lod && px_h < 3.0 * lod && !is_sel && p.dashing.is_none() {
                    // Too small to show a shape: first point to the one
                    // farthest from it.
                    let a = v.to_screen(rect, pts[0]);
                    let mut far = a;
                    for &q in pts.iter().skip(1) {
                        let q = v.to_screen(rect, q);
                        if (q - a).length_sq() > (far - a).length_sq() {
                            far = q;
                        }
                    }
                    add_polyline(&mut lines, &[a, far], 0.5, color);
                    continue;
                }
                // Points less than half a pixel apart add nothing but
                // quads: dense contours and survey lines have many.
                for &q in pts.iter() {
                    let q = v.to_screen(rect, q);
                    if s.last()
                        .is_none_or(|l| (q - *l).length_sq() >= (0.25 * lod * lod) as f32)
                    {
                        s.push(q);
                    }
                }
                if pts.len() > 1 && s.len() > 1 {
                    let end = v.to_screen(rect, pts[pts.len() - 1]);
                    if let Some(l) = s.last_mut() {
                        *l = end;
                    }
                }
                if *closed && s.len() > 2 {
                    s.push(s[0]);
                }
                if is_sel {
                    stroke_path(&mut selected, s, stroke);
                } else if let Some((pat, k)) = &p.dashing {
                    add_dashed(&mut lines, &s, &pat.dashes, k * v.scale, 0.0, color);
                } else {
                    add_polyline(&mut lines, &s, 0.5, color);
                }
            }
            Shape::Fill(pts) => {
                let s: Vec<Pos2> = pts.iter().map(|&q| v.to_screen(rect, q)).collect();
                // Triangles, not egui's feathered convex polygon: a
                // degenerate or bow-tie quad would spike.
                // Opaque, and one colour for fill and outline: a
                // translucent fill shows the background through, and
                // which thin quads get an outline depends on the zoom.
                let color = if is_sel {
                    color
                } else {
                    cx.screen_color(p.color, true)
                };
                let fill = color;
                let m = fills.cur();
                let base = m.vertices.len() as u32;
                for &q in &s {
                    m.colored_vertex(q, fill);
                }
                for k in 1..s.len().saturating_sub(1) as u32 {
                    m.add_triangle(base, base + k, base + k + 1);
                }
                // An outline where the fill is too thin to see, or when
                // selected.
                if is_sel || px_w.min(px_h) < 1.5 {
                    let mut o = s;
                    if let Some(&first) = o.first() {
                        o.push(first);
                    }
                    if is_sel {
                        stroke_path(&mut selected, o, stroke);
                    } else {
                        add_polyline(&mut lines, &o, 0.5, color);
                    }
                }
            }
            Shape::Hatch(_) if px_w < lod && px_h < lod && !is_sel => {
                let c = v.to_screen(
                    rect,
                    [(p.bbox[0] + p.bbox[2]) / 2.0, (p.bbox[1] + p.bbox[3]) / 2.0],
                );
                add_dot(fills.cur(), c, cx.screen_color(p.color, true));
            }
            Shape::Hatch(h)
                if px_w < 3.0 * lod && px_h < 3.0 * lod && !is_sel && h.gradient.is_none() =>
            {
                // Too small to show its outline: its bounds, filled.
                let a = v.to_screen(rect, [p.bbox[0], p.bbox[1]]);
                let b = v.to_screen(rect, [p.bbox[2], p.bbox[3]]);
                let c = cx.screen_color(p.color, true);
                let c = if h.solid { c } else { c.gamma_multiply(0.4) };
                let m = fills.cur();
                let base = m.vertices.len() as u32;
                for q in [a, Pos2::new(b.x, a.y), b, Pos2::new(a.x, b.y)] {
                    m.colored_vertex(q, c);
                }
                m.add_triangle(base, base + 1, base + 2);
                m.add_triangle(base, base + 2, base + 3);
            }
            Shape::Hatch(h) => {
                // The visible part of the hatch (and of its viewport window).
                let mut window = [
                    min[0].max(p.bbox[0]),
                    min[1].max(p.bbox[1]),
                    max[0].min(p.bbox[2]),
                    max[1].min(p.bbox[3]),
                ];
                if let Some(c) = h.clip {
                    window = [
                        window[0].max(c[0]),
                        window[1].max(c[1]),
                        window[2].min(c[2]),
                        window[3].min(c[3]),
                    ];
                }
                if is_sel {
                    // The boundaries, on top.
                    for poly in &h.polys {
                        for ring in std::iter::once(&poly.outer).chain(poly.holes.iter()) {
                            for [a, b] in ring_edges(ring) {
                                selected.push(EShape::line_segment(
                                    [v.to_screen(rect, a), v.to_screen(rect, b)],
                                    stroke,
                                ));
                            }
                        }
                    }
                }
                let fill_color = if is_sel {
                    color.gamma_multiply(0.5)
                } else {
                    cx.screen_color(p.color, true)
                };
                if h.solid {
                    add_hatch_fill(fills.cur(), h, v, rect, fill_color, |c| {
                        cx.screen_color(c, true)
                    });
                    continue;
                }
                // Pattern lines. A pattern finer than a few pixels cannot
                // be told apart from a tint, so it is drawn as one.
                let dense = h.lines.is_empty()
                    || h.lines.iter().any(|f| {
                        let n = [-f.dir[1], f.dir[0]];
                        let sp = (n[0] * f.step[0] + n[1] * f.step[1]).abs() * v.scale;
                        sp < 3.0
                    });
                let mut segs = Vec::new();
                let mut too_many = false;
                if !dense && window[0] < window[2] && window[1] < window[3] {
                    for f in &h.lines {
                        match pattern_segments(h, f, window, 4000) {
                            Some(s) => segs.push((f, s)),
                            None => {
                                too_many = true;
                                break;
                            }
                        }
                    }
                }
                if dense || too_many {
                    add_hatch_fill(
                        fills.cur(),
                        h,
                        v,
                        rect,
                        fill_color.gamma_multiply(0.4),
                        |c| cx.screen_color(c, true).gamma_multiply(0.4),
                    );
                } else {
                    for (f, list) in segs {
                        for (seg, phase) in list {
                            let a = v.to_screen(rect, seg[0]);
                            let b = v.to_screen(rect, seg[1]);
                            if f.dashes.is_empty() {
                                add_polyline(&mut lines, &[a, b], 0.5, color);
                            } else {
                                add_dashed(
                                    &mut lines,
                                    &[a, b],
                                    &f.dashes,
                                    v.scale,
                                    (phase * v.scale) as f32,
                                    color,
                                );
                            }
                        }
                    }
                }
            }
            Shape::Point(q) => {
                let c = v.to_screen(rect, *q);
                let cross = [
                    [c - Vec2::new(3.0, 0.0), c + Vec2::new(3.0, 0.0)],
                    [c - Vec2::new(0.0, 3.0), c + Vec2::new(0.0, 3.0)],
                ];
                for l in cross {
                    if is_sel {
                        selected.push(EShape::line_segment(l, stroke));
                    } else {
                        add_polyline(&mut lines, &l, 0.5, color);
                    }
                }
            }
            // Text goes through egui's font system: laid out serially.
            Shape::Text(_) => {}
            Shape::Ray { origin, dir, both } => {
                // Long enough to leave the canvas in any direction.
                let reach = (rect.width().hypot(rect.height()) as f64 / v.scale) * 2.0;
                let from = if *both {
                    [origin[0] - dir[0] * reach, origin[1] - dir[1] * reach]
                } else {
                    *origin
                };
                let to = [origin[0] + dir[0] * reach, origin[1] + dir[1] * reach];
                let l = [v.to_screen(rect, from), v.to_screen(rect, to)];
                if is_sel {
                    selected.push(EShape::line_segment(l, stroke));
                } else {
                    add_polyline(&mut lines, &l, 0.5, color);
                }
            }
        }
    }
    ChunkOut {
        fills: fills.finish(),
        lines: lines.finish(),
        selected,
    }
}

/// A copy of the drawing as last drawn: what it was drawn for (the key with
/// the view left out), and the view.
struct Snap {
    id: u64,
    key: PaintKey,
    center: [f64; 2],
    scale: f64,
}

/// What the cached shapes were built for.
#[derive(Clone, PartialEq)]
struct PaintKey {
    metallic: bool,
    view: [u64; 3],
    rect: [u32; 4],
    dark: bool,
    moving: bool,
    selected: Option<u64>,
    also_ver: u64,
    /// The GPU selection the shapes' selection pass draws (by version).
    sel_gpu: u64,
    layers: u64,
    geom: u64,
    /// Text meshes carry atlas coordinates, valid for one atlas size.
    atlas: [usize; 2],
    /// The section plane: the drawing's callback carries it.
    section: Option<(usize, u64, bool)>,
}

/// Meshes that roll over before their vertex count gets large.
#[derive(Default)]
struct MeshSet {
    done: Vec<egui::Mesh>,
    cur: egui::Mesh,
}

impl MeshSet {
    const MAX_VERTICES: usize = 60_000;

    /// `other`'s meshes after these.
    fn append(&mut self, mut other: MeshSet) {
        if !self.cur.is_empty() {
            self.done.push(std::mem::take(&mut self.cur));
        }
        self.done.append(&mut other.done);
        self.cur = other.cur;
    }

    fn cur(&mut self) -> &mut egui::Mesh {
        if self.cur.vertices.len() > Self::MAX_VERTICES {
            self.done.push(std::mem::take(&mut self.cur));
        }
        &mut self.cur
    }

    /// Like [`Self::finish`], for glyph meshes whose coordinates are in atlas
    /// texels: scale them to 0..1.
    fn finish_textured(mut self, norm: Vec2) -> Vec<EShape> {
        self.done.push(self.cur);
        self.done
            .into_iter()
            .filter(|m| !m.is_empty())
            .map(|mut m| {
                for v in &mut m.vertices {
                    v.uv = Pos2::new(v.uv.x * norm.x, v.uv.y * norm.y);
                }
                EShape::mesh(m)
            })
            .collect()
    }

    fn finish(mut self) -> Vec<EShape> {
        self.done.push(self.cur);
        self.done
            .into_iter()
            .filter(|m| !m.is_empty())
            .map(EShape::mesh)
            .collect()
    }
}

/// A polyline as antialiased quads (one per segment, no joins). The core is
/// `2 * half_width` wide; it fades out over one more pixel on each side.
/// Joins are what make egui's strokes spike where a path doubles back, so
/// not having them also makes this robust against degenerate CAD data.
fn add_polyline(set: &mut MeshSet, pts: &[Pos2], half_width: f32, color: Color32) {
    let clear = Color32::TRANSPARENT;
    let outer = half_width + 0.5;
    let inner = (half_width - 0.5).max(0.0);
    let mut prev: Option<Pos2> = None;
    for &p in pts {
        if !(p.x.is_finite() && p.y.is_finite()) {
            continue;
        }
        let Some(a) = prev else {
            prev = Some(p);
            continue;
        };
        let d = p - a;
        let len = d.length();
        // Repeated points: wait for a point that is really somewhere else.
        if len < 0.05 {
            continue;
        }
        prev = Some(p);
        let n = Vec2::new(-d.y, d.x) / len;
        let m = set.cur();
        let base = m.vertices.len() as u32;
        if inner == 0.0 {
            // A hairline: the two core vertices would coincide, so the
            // cross-section is feather, core, feather (6 vertices a segment,
            // not 8).
            for end in [a, p] {
                m.colored_vertex(end + n * outer, clear);
                m.colored_vertex(end, color);
                m.colored_vertex(end - n * outer, clear);
            }
            for k in 0..2 {
                m.add_triangle(base + k, base + k + 1, base + k + 4);
                m.add_triangle(base + k, base + k + 4, base + k + 3);
            }
            continue;
        }
        for end in [a, p] {
            m.colored_vertex(end + n * outer, clear);
            m.colored_vertex(end + n * inner, color);
            m.colored_vertex(end - n * inner, color);
            m.colored_vertex(end - n * outer, clear);
        }
        for k in 0..3 {
            m.add_triangle(base + k, base + k + 1, base + k + 5);
            m.add_triangle(base + k, base + k + 5, base + k + 4);
        }
    }
}

/// A polyline with a dash pattern, walked in screen space. `px_per_unit`
/// turns the pattern's lengths into pixels. A pattern too fine to resolve is
/// drawn solid (as CAD programs do when zoomed out), and so is one that would
/// make an unreasonable number of dashes.
fn add_dashed(
    set: &mut MeshSet,
    pts: &[Pos2],
    dashes: &[f64],
    px_per_unit: f64,
    phase: f32,
    color: Color32,
) {
    let lens: Vec<f32> = dashes.iter().map(|d| (d * px_per_unit) as f32).collect();
    let total: f32 = lens.iter().map(|l| l.abs()).sum();
    let path: f32 = pts.windows(2).map(|w| w[0].distance(w[1])).sum();
    if !(total.is_finite() && total >= 4.0 && path.is_finite())
        || path / total * lens.len() as f32 > 20_000.0
    {
        add_polyline(set, pts, 0.5, color);
        return;
    }
    let mut idx = 0usize;
    let mut left = lens[0].abs();
    // Start `phase` pixels into the pattern.
    if phase.is_finite() && phase != 0.0 {
        let mut ph = phase.rem_euclid(total);
        loop {
            let l = lens[idx].abs();
            if ph < l {
                left = l - ph;
                break;
            }
            ph -= l;
            idx = (idx + 1) % lens.len();
            left = lens[idx].abs();
            if ph <= 0.0 && left > 0.0 {
                break;
            }
        }
    }
    let mut on = lens[idx] >= 0.0;
    let mut cur: Vec<Pos2> = Vec::new();
    // A zero-length dash is a dot: one pixel along the path.
    let dot = |set: &mut MeshSet, at: Pos2, along: Vec2| {
        let d = along.normalized() * 0.5;
        add_polyline(set, &[at - d, at + d], 0.5, color);
    };
    for w in pts.windows(2) {
        let (a, b) = (w[0], w[1]);
        let seg = b - a;
        let len = seg.length();
        if !(len > 0.0 && len.is_finite()) {
            continue;
        }
        let dir = seg / len;
        let mut pos = 0.0f32;
        if on && cur.is_empty() {
            cur.push(a);
        }
        while pos < len {
            if lens[idx] == 0.0 {
                dot(set, a + dir * pos, dir);
                idx = (idx + 1) % lens.len();
                left = lens[idx].abs();
                on = lens[idx] >= 0.0;
                if on && lens[idx] != 0.0 {
                    cur.clear();
                    cur.push(a + dir * pos);
                }
                continue;
            }
            let take = left.min(len - pos);
            pos += take;
            left -= take;
            if left <= 1e-4 {
                if on {
                    cur.push(a + dir * pos);
                    add_polyline(set, &cur, 0.5, color);
                    cur.clear();
                }
                idx = (idx + 1) % lens.len();
                left = lens[idx].abs();
                on = lens[idx] >= 0.0;
                if on && pos < len {
                    cur.push(a + dir * pos);
                }
            }
        }
        // The dash goes on around the vertex.
        if on && !cur.is_empty() && *cur.last().unwrap_or(&b) != b {
            cur.push(b);
        }
    }
    if on && cur.len() >= 2 {
        add_polyline(set, &cur, 0.5, color);
    }
}

/// A hatch's filled area into the batched mesh. A gradient takes its colour
/// per vertex: it is linear in position, so interpolating between vertices
/// is exact.
fn add_hatch_fill(
    mesh: &mut egui::Mesh,
    h: &HatchData,
    v: View,
    rect: Rect,
    color: Color32,
    map: impl Fn(u32) -> Color32,
) {
    let grad = h.gradient.and_then(|(c1, c2, a)| {
        let b = h.bounds()?;
        let d = [a.cos(), a.sin()];
        let proj = |p: P| p[0] * d[0] + p[1] * d[1];
        let corners = [[b[0], b[1]], [b[2], b[1]], [b[2], b[3]], [b[0], b[3]]];
        let lo = corners.iter().map(|&c| proj(c)).fold(f64::MAX, f64::min);
        let hi = corners.iter().map(|&c| proj(c)).fold(f64::MIN, f64::max);
        Some((c1, c2, d, lo, hi))
    });
    for t in &h.tris {
        let base = mesh.vertices.len() as u32;
        for &p in t {
            let col = match grad {
                Some((c1, c2, d, lo, hi)) if hi > lo => {
                    let f = (((p[0] * d[0] + p[1] * d[1]) - lo) / (hi - lo)).clamp(0.0, 1.0);
                    let mix = |s: u32, e: u32, sh: u32| {
                        let (s, e) = (((s >> sh) & 0xFF) as f64, ((e >> sh) & 0xFF) as f64);
                        (s + (e - s) * f).round() as u32
                    };
                    let rgb = (mix(c1, c2, 16) << 16) | (mix(c1, c2, 8) << 8) | mix(c1, c2, 0);
                    map(rgb)
                }
                _ => color,
            };
            mesh.colored_vertex(v.to_screen(rect, p), col);
        }
        mesh.add_triangle(base, base + 1, base + 2);
    }
}

/// A 1.4 px square, as two triangles of the batched mesh.
fn add_dot(mesh: &mut egui::Mesh, c: Pos2, color: Color32) {
    if !(c.x.is_finite() && c.y.is_finite()) {
        return;
    }
    let h = 0.7;
    let base = mesh.vertices.len() as u32;
    for d in [(-h, -h), (h, -h), (h, h), (-h, h)] {
        mesh.colored_vertex(Pos2::new(c.x + d.0, c.y + d.1), color);
    }
    mesh.add_triangle(base, base + 1, base + 2);
    mesh.add_triangle(base, base + 2, base + 3);
}

/// Stroke a polyline without egui's miter spikes.
///
/// egui joins segments with miters, which grow without bound where the path
/// reverses on itself (and are NaN for zero-length segments). CAD data has
/// both, and shapes shrinking at low zoom make it worse. So: drop repeated
/// points, and draw a path that turns sharply as separate segments.
fn stroke_path(out: &mut Vec<EShape>, pts: Vec<Pos2>, stroke: Stroke) {
    let mut s: Vec<Pos2> = Vec::with_capacity(pts.len());
    for p in pts {
        if !(p.x.is_finite() && p.y.is_finite()) {
            continue;
        }
        if s.last().is_none_or(|l| l.distance(p) > 0.05) {
            s.push(p);
        }
    }
    match s.len() {
        0 => {}
        1 => {
            out.push(EShape::circle_filled(
                s[0],
                stroke.width.max(1.0) * 0.5,
                stroke.color,
            ));
        }
        2 => {
            out.push(EShape::line_segment([s[0], s[1]], stroke));
        }
        _ => {
            // cos of the turn between consecutive segments; below -0.3 the
            // path bends back by more than about 107 degrees.
            let sharp = s.windows(3).any(|w| {
                let (u, v) = (w[1] - w[0], w[2] - w[1]);
                let d = u.length() * v.length();
                d > 0.0 && u.dot(v) / d < -0.3
            });
            if sharp {
                for w in s.windows(2) {
                    out.push(EShape::line_segment([w[0], w[1]], stroke));
                }
            } else {
                out.push(EShape::line(s, stroke));
            }
        }
    }
}

fn severity_color(s: Severity, dark: bool) -> Color32 {
    match (s, dark) {
        (Severity::Error, _) => Color32::from_rgb(235, 80, 80),
        (Severity::Warning, true) => Color32::from_rgb(235, 190, 70),
        (Severity::Warning, false) => Color32::from_rgb(170, 110, 0),
        (Severity::Info, true) => Color32::from_rgb(130, 170, 220),
        (Severity::Info, false) => Color32::from_rgb(40, 90, 160),
    }
}

/// The part of a screenshot (in physical pixels) that covers `rect` (in
/// points) as RGBA bytes with its width and height; `None` if nothing of it
/// is inside the image.
fn crop_rgba(img: &egui::ColorImage, rect: Rect, ppp: f32) -> Option<(Vec<u8>, u32, u32)> {
    let x = ((rect.min.x * ppp).round().max(0.0) as usize).min(img.width());
    let y = ((rect.min.y * ppp).round().max(0.0) as usize).min(img.height());
    let w = ((rect.width() * ppp).round().max(0.0) as usize).min(img.width() - x);
    let h = ((rect.height() * ppp).round().max(0.0) as usize).min(img.height() - y);
    if w == 0 || h == 0 {
        return None;
    }
    let crop = img.region_by_pixels([x, y], [w, h]);
    let rgba = crop
        .pixels
        .iter()
        .flat_map(|c| [c.r(), c.g(), c.b(), c.a()])
        .collect();
    Some((rgba, w as u32, h as u32))
}

/// Open a file and build its first layout, reporting to `progress`.
fn load_file(
    path: &std::path::Path,
    dirs: &[PathBuf],
    progress: &LoadProgress,
    gpu: bool,
    dark: bool,
) -> Result<Loaded, String> {
    let t0 = std::time::Instant::now();
    let doc = Document::open(path, dirs, Some(progress))?;
    let t_open = t0.elapsed();
    progress.set(LoadStep::Geometry, 0, 1);
    let start = doc.default_layout();
    let t1 = std::time::Instant::now();
    let mut geom = doc.build_with_progress(start, progress);
    let t_geom = t1.elapsed();
    // A 3D drawing opens shaded, from the angle it was saved with: built
    // here, since tessellating the surfaces is what takes the time and the
    // window must not wait for it.
    let mut shaded_at = None;
    if geom.is_3d() && start == 0 && std::env::var_os("DWGVIEW_WIREFRAME").is_none() {
        let angle = doc.default_view_angle().unwrap_or(PLAN_VIEW);
        progress.set(LoadStep::Shading, 0, 1);
        geom = doc.build_view(
            start,
            &crate::scene::Affine::view(angle.0, angle.1),
            true,
            false,
            gpu,
        );
        shaded_at = Some(angle);
    }
    if std::env::var_os("DWGVIEW_PROFILE").is_some() {
        eprintln!(
            "load: open {t_open:?} geometry {t_geom:?} shaded {:?}",
            t1.elapsed() - t_geom
        );
    }
    // Model space is drawn in the theme's ink (see `App::ink_dark`).
    let gpu = (gpu && start == 0).then(|| Box::new(Prebuilt::new(&geom, doc.layers.len(), dark)));
    progress.set(LoadStep::Done, 1, 1);
    Ok(Loaded {
        doc,
        geom,
        shaded_at,
        gpu,
    })
}

impl eframe::App for App {
    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        let dirs: Vec<String> = self
            .shx_dirs
            .iter()
            .map(|d| d.display().to_string())
            .collect();
        storage.set_string("shx_dirs", dirs.join("\n"));
        storage.set_string("fast_zoom", if self.fast_zoom { "1" } else { "0" }.into());
        storage.set_string("theme", self.theme.key().into());
    }

    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.sync_selection();
        let t_update = std::time::Instant::now();
        self.repaint.get_or_insert_with(|| ctx.clone());
        while let Ok(msg) = self.rx.try_recv() {
            match msg {
                // Show the bar full for a frame before the (blocking)
                // install and first draw.
                Msg::Loaded(path, r) => {
                    if let Some(p) = &self.progress {
                        p.set(LoadStep::Done, 1, 1);
                    }
                    self.finishing = Some((path, *r));
                    ctx.request_repaint();
                }
                Msg::Built(gen_, g, pre, ms) => {
                    if std::env::var_os("DWGVIEW_PROFILE").is_some() {
                        eprintln!("built on a worker: {ms:.0} ms");
                    }
                    if gen_ == self.build_gen {
                        self.last_build_ms = ms;
                        self.building = false;
                        self.set_geometry_with(*g, pre);
                        if let Some(c) = self.turn_center.take() {
                            self.apply_center(c);
                        }
                    }
                }
                Msg::CpuBuilt(key, g) => {
                    if self.cpu_building.get() == Some(key) {
                        self.cpu_building.set(None);
                    }
                    if key == (self.layout, self.view_angle, self.shaded) {
                        *self.cpu_cache.borrow_mut() = Some((key, Arc::new(*g)));
                        if let Some((w, inside)) = self.pick_waiting.take() {
                            self.select_at(w, inside);
                        }
                    }
                }
                Msg::Note(text) => self.note = Some((text, std::time::Instant::now())),
                Msg::Compared(r) => match *r {
                    Ok((name, diff)) => {
                        self.compare = Some(CompareView { name, diff });
                        self.show_compare = true;
                    }
                    Err(e) => self.note = Some((e, std::time::Instant::now())),
                },
                Msg::Extents(extents) => {
                    // The current layout's own extents are already known.
                    if self.layout_extents.len() < extents.len() {
                        self.layout_extents.resize(extents.len(), None);
                    }
                    for (i, e) in extents.into_iter().enumerate() {
                        if self.layout_extents[i].is_none() && i != self.layout {
                            self.layout_extents[i] = e;
                        }
                    }
                    self.tree = None;
                    // Those layouts' fonts are known now: their notes too.
                    self.fonts_dirty = true;
                }
            }
        }
        if let Some((path, r)) = self.finishing.take() {
            if self.finishing_frames == 0 {
                self.finishing_frames = 1;
                self.finishing = Some((path, r));
                ctx.request_repaint();
            } else {
                self.finishing_frames = 0;
                self.install(ctx, path, r);
            }
        }
        self.screenshot_step(ctx);
        self.opening_animation(ctx);
        self.record_view(ctx);
        let dropped = ctx.input(|i| i.raw.dropped_files.clone());
        if let Some(p) = dropped.into_iter().find_map(|f| f.path) {
            self.load(ctx, p);
        }
        self.handle_shortcuts(ctx);
        // Keep the progress bar moving while a file loads.
        if self.progress.is_some() {
            ctx.request_repaint_after(std::time::Duration::from_millis(50));
        }
        if self.themed != Some((self.theme, self.dark)) {
            ctx.set_style(crate::theme::style(self.theme, self.dark));
            self.themed = Some((self.theme, self.dark));
        }

        self.profile_step(ctx);
        self.refresh_selection();
        self.sync_fonts(ctx);
        self.top_bar(ctx);
        // The details panel is laid out before the status bar, so it runs
        // down to the bottom of the window (and the bar is as wide as what
        // is left); the left panel is laid out before the diagnostics bar,
        // so it reaches down to it. The command bar floats over the view,
        // above the docks.
        self.details_panel(ctx);
        self.status_bar(ctx);
        self.command_bar(ctx);
        self.layers_panel(ctx);
        self.diagnostics_panel(ctx);
        self.layout_tabs(ctx);
        self.canvas(ctx);
        self.help_window(ctx);
        self.about_window(ctx);
        self.section_window(ctx);
        self.compare_window(ctx);
        self.export_window(ctx);
        if let Some(p) = self.prof.as_mut()
            && p.frame > 40
        {
            p.update_ms.push(t_update.elapsed().as_secs_f64() * 1e3);
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn dark_areas_are_lifted_on_a_dark_background() {
        // Black stays distinguishable from the background; others are kept.
        let c = screen_color_for(true, 0x222222, true);
        assert!(c.r() > 0x40, "{c:?}");
        assert_eq!(
            screen_color_for(true, 0xDD4132, true),
            Color32::from_rgb(0xDD, 0x41, 0x32)
        );
        // Not on a light background, and not for lines.
        assert_eq!(
            screen_color_for(false, 0x222222, true),
            Color32::from_rgb(0x22, 0x22, 0x22)
        );
        assert_eq!(
            screen_color_for(true, 0x222222, false),
            Color32::from_rgb(0x22, 0x22, 0x22)
        );
    }

    use super::*;

    fn image(w: usize, h: usize) -> egui::ColorImage {
        let mut img = egui::ColorImage::filled([w, h], Color32::BLACK);
        // A red pixel at (3, 2) and a blue one at (9, 7).
        img.pixels[2 * w + 3] = Color32::RED;
        img.pixels[7 * w + 9] = Color32::BLUE;
        img
    }

    #[test]
    fn screenshot_is_cropped_to_the_canvas_in_physical_pixels() {
        let img = image(20, 10);
        // At 1x: columns 2..12, rows 1..9.
        let r = Rect::from_min_max(Pos2::new(2.0, 1.0), Pos2::new(12.0, 9.0));
        let (rgba, w, h) = crop_rgba(&img, r, 1.0).unwrap();
        assert_eq!((w, h), (10, 8));
        assert_eq!(rgba.len(), 10 * 8 * 4);
        // The red pixel moved to (1, 1) of the crop.
        let at = |x: usize, y: usize| &rgba[(y * 10 + x) * 4..(y * 10 + x) * 4 + 4];
        assert_eq!(at(1, 1), &[255, 0, 0, 255]);
        assert_eq!(at(7, 6), &[0, 0, 255, 255]);
        // At 2x the same points cover twice the pixels, clamped to the image:
        // columns 4..24 of 20 and rows 2..18 of 10.
        let (_, w2, h2) = crop_rgba(&img, r, 2.0).unwrap();
        assert_eq!((w2, h2), (16, 8));
        // Outside the image: nothing.
        let out = Rect::from_min_max(Pos2::new(50.0, 50.0), Pos2::new(60.0, 60.0));
        assert!(crop_rgba(&img, out, 1.0).is_none());
    }

    #[test]
    fn screenshot_round_trips_through_png() {
        let img = image(20, 10);
        let r = Rect::from_min_max(Pos2::new(0.0, 0.0), Pos2::new(20.0, 10.0));
        let (rgba, w, h) = crop_rgba(&img, r, 1.0).unwrap();
        let path =
            std::env::temp_dir().join(format!("behin-dwg-view-shot-{}.png", std::process::id()));
        image::save_buffer(&path, &rgba, w, h, image::ColorType::Rgba8).unwrap();
        let back = image::open(&path).unwrap().to_rgba8();
        let _ = std::fs::remove_file(&path);
        assert_eq!(back.dimensions(), (20, 10));
        assert_eq!(back.get_pixel(3, 2).0, [255, 0, 0, 255]);
    }
}

#[cfg(test)]
mod cube_tests {
    use super::*;

    #[test]
    fn each_cube_face_shows_the_view_that_looks_at_it() {
        for (n, name, (az, el)) in CUBE_FACES {
            let az = if az == f64::MAX { 37.0 } else { az };
            let (_, _, d) = view_axes(az, el);
            for k in 0..3 {
                assert!((d[k] - n[k]).abs() < 1e-9, "{name}: {d:?} vs {n:?}");
            }
        }
    }

    #[test]
    fn a_point_is_in_a_quad_in_either_winding() {
        let square = [
            egui::pos2(0.0, 0.0),
            egui::pos2(10.0, 0.0),
            egui::pos2(10.0, 10.0),
            egui::pos2(0.0, 10.0),
        ];
        assert!(in_quad(egui::pos2(5.0, 5.0), &square));
        assert!(!in_quad(egui::pos2(12.0, 5.0), &square));
        let mut back = square;
        back.reverse();
        assert!(in_quad(egui::pos2(5.0, 5.0), &back));
        assert!(!in_quad(egui::pos2(-1.0, 5.0), &back));
    }
}

#[cfg(test)]
mod snap_tests {
    use super::*;

    #[test]
    fn the_nearest_point_within_reach_is_the_snap() {
        let pts = [[0.0, 0.0], [10.0, 0.0], [10.0, 10.0]];
        assert_eq!(nearest_within(pts, [9.5, 0.4], 1.0), Some([10.0, 0.0]));
        assert_eq!(nearest_within(pts, [5.0, 5.0], 1.0), None);
        assert_eq!(nearest_within(Vec::new(), [0.0, 0.0], 1.0), None);
    }
}

#[cfg(test)]
mod query_tests {
    use super::*;

    #[test]
    fn property_words_are_split_from_the_text() {
        let (props, text) = split_query("layer:0 wheel type:line");
        assert_eq!(
            props,
            vec![("layer".into(), "0".into()), ("type".into(), "line".into())]
        );
        assert_eq!(text, "wheel");
        // A word with a colon that is no known key is text.
        let (props, text) = split_query("note:x");
        assert!(props.is_empty());
        assert_eq!(text, "note:x");
    }
}

/// What the export dialog can write.
#[derive(Clone, Copy, PartialEq, Eq)]
enum ExportFormat {
    Dwg,
    Dxf,
    DxfBinary,
    Png,
    Svg,
    Pdf,
    GeoJson,
    Kml,
    Kmz,
}

impl ExportFormat {
    const ALL: [ExportFormat; 9] = [
        ExportFormat::Dwg,
        ExportFormat::Dxf,
        ExportFormat::DxfBinary,
        ExportFormat::Svg,
        ExportFormat::Pdf,
        ExportFormat::GeoJson,
        ExportFormat::Kml,
        ExportFormat::Kmz,
        ExportFormat::Png,
    ];

    fn label(self) -> &'static str {
        match self {
            ExportFormat::Dwg => "DWG drawing",
            ExportFormat::Dxf => "DXF (text)",
            ExportFormat::DxfBinary => "DXF (binary)",
            ExportFormat::Png => "PNG image",
            ExportFormat::Svg => "SVG (vector drawing)",
            ExportFormat::Pdf => "PDF (vector drawing)",
            ExportFormat::GeoJson => "GeoJSON (map data)",
            ExportFormat::Kml => "KML (Google Earth)",
            ExportFormat::Kmz => "KMZ (zipped KML)",
        }
    }

    fn extension(self) -> &'static str {
        match self {
            ExportFormat::Dwg => "dwg",
            ExportFormat::Dxf | ExportFormat::DxfBinary => "dxf",
            ExportFormat::Png => "png",
            ExportFormat::Svg => "svg",
            ExportFormat::Pdf => "pdf",
            ExportFormat::GeoJson => "geojson",
            ExportFormat::Kml => "kml",
            ExportFormat::Kmz => "kmz",
        }
    }

    fn is_image(self) -> bool {
        self == ExportFormat::Png
    }
}

fn version_label(v: behin_dwg::Version) -> &'static str {
    match v {
        behin_dwg::Version::R13 => "R13 (AC1012)",
        behin_dwg::Version::R14 => "R14 (AC1014)",
        behin_dwg::Version::R2000 => "2000 (AC1015)",
        behin_dwg::Version::R2004 => "2004 (AC1018)",
        behin_dwg::Version::R2007 => "2007 (AC1021)",
        behin_dwg::Version::R2010 => "2010 (AC1024)",
        behin_dwg::Version::R2013 => "2013 (AC1027)",
        behin_dwg::Version::R2018 => "2018 (AC1032)",
    }
}

/// The file bytes of a drawing (or of one object of it) in `format` at
/// `version`. Goes through the DXF model whenever the version changes or only
/// an object is kept.
fn export_bytes(
    drawing: &behin_dwg::Drawing,
    format: ExportFormat,
    version: behin_dwg::Version,
    only: Option<std::collections::HashSet<u64>>,
) -> Result<Vec<u8>, String> {
    use behin_dwg::dxf;
    let e = |e: behin_dwg::Error| e.to_string();
    if format == ExportFormat::Dwg
        && only.is_none()
        && version == drawing.version
        && !drawing.has_unwritable_acis()
    {
        return drawing.to_bytes().map_err(e);
    }
    let (mut tags, _) = dxf::write::write_tags_as(drawing, version).map_err(e)?;
    if let Some(h) = only {
        tags = dxf::subset::keep_entities(&tags, &h);
    }
    match format {
        ExportFormat::Dwg => {
            let (d, _) = dxf::read::read_tags_owned(
                tags,
                &dxf::read::ReadOptions {
                    version: Some(version),
                    dwg_out: true,
                },
            )
            .map_err(e)?;
            d.to_bytes().map_err(e)
        }
        _ => {
            let enc = if version >= behin_dwg::Version::R2007 {
                dxf::tags::TextEncoding::Utf8
            } else {
                dxf::tags::TextEncoding::Codepage(behin_dwg::text::Codepage(drawing.info.codepage))
            };
            Ok(if format == ExportFormat::DxfBinary {
                dxf::tags::write_binary(&tags, enc)
            } else {
                dxf::tags::write_ascii(&tags, enc)
            })
        }
    }
}

/// The paper sizes of the PDF export.
const PAPERS: [&str; 7] = ["Fit to drawing", "A4", "A3", "A2", "A1", "A0", "Letter"];

/// The order of the layer list.
#[derive(Clone, Copy, PartialEq, Eq)]
enum LayerSort {
    /// As the drawing lists them.
    File,
    Name,
    /// Most objects first.
    Count,
}

impl LayerSort {
    const ALL: [LayerSort; 3] = [LayerSort::File, LayerSort::Name, LayerSort::Count];

    fn label(self) -> &'static str {
        match self {
            LayerSort::File => "File order",
            LayerSort::Name => "By name",
            LayerSort::Count => "By count",
        }
    }
}

#[cfg(test)]
mod place_text_tests {
    use super::*;

    /// Every vertex of a set's meshes, with indices into the whole list.
    fn flat(set: MeshSet) -> (Vec<egui::epaint::Vertex>, Vec<u32>) {
        let (mut vs, mut is) = (Vec::new(), Vec::new());
        for s in set.finish() {
            let EShape::Mesh(m) = s else {
                panic!("a mesh");
            };
            let base = vs.len() as u32;
            vs.extend_from_slice(&m.vertices);
            is.extend(m.indices.iter().map(|i| i + base));
        }
        (vs, is)
    }

    /// Texts placed in parallel give the glyphs, bars and selection that
    /// placing them one after another gives, in the same order.
    #[test]
    fn texts_placed_in_parallel_are_placed_in_order() {
        let ctx = egui::Context::default();
        let mut items: Vec<(bool, LaidText)> = Vec::new();
        let _ = ctx.run(egui::RawInput::default(), |ctx| {
            let painter = ctx.layer_painter(egui::LayerId::background());
            for i in 0..1500 {
                let k = i as f32;
                let l = if i % 7 == 0 {
                    LaidText::Bar([Pos2::new(k, 1.0), Pos2::new(k + 9.0, 4.0)], Color32::GRAY)
                } else {
                    let galley = painter.layout_no_wrap(
                        format!("T{i} ÄBC"),
                        FontId::proportional(8.0 + (i % 30) as f32),
                        Color32::PLACEHOLDER,
                    );
                    LaidText::Runs {
                        runs: vec![LaidRun {
                            galley,
                            r: 1.0 + k * 1e-4,
                            wf: 0.9,
                            shear: 0.1,
                            baseline: 10.0,
                            cap: 7.0,
                        }],
                        anchor: Pos2::new(k, -k),
                        sn: (k * 0.01).sin(),
                        cs: (k * 0.01).cos(),
                        cursor: -k * 0.5,
                        v: (i % 4) as u8,
                        color: Color32::from_rgb(i as u8, 2, 3),
                    }
                };
                items.push((i % 5 == 0, l));
            }
        });
        let (mut text, mut sel, mut lines) =
            (MeshSet::default(), MeshSet::default(), MeshSet::default());
        for (is_sel, l) in &items {
            place_text(l, if *is_sel { &mut sel } else { &mut text }, &mut lines);
        }
        let (pt, ps, pl) = App::place_texts(&items);
        for (name, one, par) in [
            ("text", text, pt),
            ("selected", sel, ps),
            ("bars", lines, pl),
        ] {
            let (a, b) = (flat(one), flat(par));
            assert!(!a.0.is_empty(), "{name}: something placed");
            assert!(a == b, "{name}: placed differently");
        }
    }
}

#[cfg(test)]
mod prebuilt_tests {
    use super::*;

    /// Buffers a worker built are taken only for the geometry, ink and
    /// layers they were built for; each build has its own version.
    #[test]
    fn prebuilt_buffers_fit_only_what_they_were_built_for() {
        let g = Geometry::default();
        let a = Box::new(Prebuilt::new(&g, 3, true)).shown_as(7);
        assert!(a.fits(7, true, 3));
        assert!(!a.fits(8, true, 3), "another geometry");
        assert!(!a.fits(7, false, 3), "another ink");
        assert!(!a.fits(7, true, 4), "other layers");
        assert!(a.world.is_none(), "no shaded scene");
        let b = Prebuilt::new(&g, 3, true);
        let version = |p: &Prebuilt| p.flat.as_ref().map(|f| f.0.version);
        assert!(version(&a).is_some() && version(&a) != version(&b));
    }
}
