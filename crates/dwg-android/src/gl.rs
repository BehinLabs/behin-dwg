//! Drawing on the GPU (OpenGL ES 3.0, from a `GLSurfaceView`): a drawing's
//! lines, fills and 3D surfaces are uploaded once, so panning and zooming
//! only draw them again. What the GPU buffers cannot hold (text, dashed
//! lines, pattern hatches, points, rays) is drawn by the software renderer
//! into an overlay of the screen's size, for what is in view only, as the
//! desktop viewer draws it each frame; the overlay is a texture laid over
//! the frame, and is stretched while the view moves until the next one.
//!
//! [`Drawing::gpu_scene`] builds the buffers on any thread; a
//! [`GlRenderer`] lives on the GL thread and is called from the surface's
//! `Renderer` callbacks.

// Loading the GL functions and the GL calls of the frame set-up are unsafe.
#![allow(unsafe_code)]

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::ops::Range;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use behin_dwg_gl::glow::{self, HasContext as _};
use behin_dwg_gl::{
    GlShared, GpuData, GpuIndex, GpuSelection, Pass, ViewParams, Viewport, WorldDraw, WorldGpu,
    build_selection,
};
use behin_dwg_render::export::screen_rgb;
use behin_dwg_render::raster::{RasterOptions, render_overlay_selected};
use behin_dwg_render::scene::{Affine, Geometry, WorldScene, WorldView};

use crate::{
    Drawing, DwgError, Point, Window, background, background_pool, nearest_vertex, screen_point,
};

/// See [`GpuScene::snap_parts`].
pub(crate) struct SnapParts<'a> {
    pub drawing: &'a Arc<Drawing>,
    pub geometry: &'a Arc<Geometry>,
    pub world: Option<&'a Arc<WorldScene>>,
    pub built: (f64, f64),
    pub model: bool,
}

/// A layout's view in GPU buffers, ready to hand to a [`GlRenderer`].
#[derive(uniffi::Object)]
pub struct GpuScene {
    drawing: Arc<Drawing>,
    index: GpuIndex,
    /// Uploaded by the first frame that shows the scene.
    data: Mutex<Option<GpuData>>,
    /// The surfaces are the primitives `surfaces.start..surfaces.end`.
    surfaces: Range<usize>,
    dark: bool,
    /// This scene was built with surfaces or with wireframe edges.
    shaded: bool,
    /// The built view: its text and the like are drawn on the CPU.
    geometry: Arc<Geometry>,
    /// The primitives of the overlay, ascending.
    overlay_ids: Vec<u32>,
    /// The 3D surfaces and lines, drawn with the depth buffer at any angle.
    world: Option<WorldPart>,
    /// The angle the 2D shapes were built for (see `Affine::view`).
    azimuth: f64,
    elevation: f64,
    /// Where the model's centre lands in that view: the shapes' offset.
    built_k: [f64; 2],
    /// What shows all of it, relative to `built_k`.
    fit: Option<[f64; 4]>,
    is_3d: bool,
    has_surfaces: bool,
    /// The layout is the model (its entities' own snap points apply).
    model: bool,
}

/// A scene with more surfaces than this is not kept in memory beside its GPU
/// buffers (200 bytes a triangle: a big model's is gigabytes).
const LEAN_TRIS: usize = 2_000_000;

/// How much more than the screen an overlay shows on each side, as a share of
/// the screen's size.
const OVERLAY_MARGIN: f64 = 0.25;

/// What the software renderer drew for a view: the pixels, and the window
/// (in the built view's space) they show.
#[derive(uniffi::Object)]
pub struct OverlayImage {
    id: u64,
    /// The scene's buffers' version: an overlay only goes with its scene.
    version: u64,
    /// The view it was drawn for: centre (in the built view's space), units
    /// a pixel, and the turn in radians.
    center: [f64; 2],
    units_per_pixel: f64,
    spin: f64,
    width: u32,
    height: u32,
    rgba: Vec<u8>,
}

struct WorldPart {
    scene: Arc<WorldScene>,
    data: Mutex<Option<WorldGpu>>,
    version: u64,
}

/// Whether the surfaces rise off the plane (flat fills, hatches, are surfaces
/// too): the 5th to the 95th percentile of the heights, so that a few tall
/// faces do not make a plan a model.
pub(crate) fn surfaces_rise(scene: &WorldScene) -> bool {
    let mut z: Vec<f32> = scene
        .tris
        .iter()
        .map(|t| {
            let z = (f64::from(t.p[0][2]) + f64::from(t.p[1][2]) + f64::from(t.p[2][2])) / 3.0;
            (scene.origin[2] + z) as f32
        })
        .collect();
    if z.is_empty() {
        return false;
    }
    let n = z.len();
    let lo = *z.select_nth_unstable_by(n / 20, f32::total_cmp).1;
    let hi = *z.select_nth_unstable_by(n - 1 - n / 20, f32::total_cmp).1;
    let b = scene.bbox;
    f64::from(hi - lo) > 0.01 * (b[3] - b[0]).max(b[4] - b[1]).max(1e-9)
}

impl GpuScene {
    /// What [`crate::snaps`] needs of the scene: the drawing, the built view
    /// and its angle, the 3D part, and whether the layout is the model.
    pub(crate) fn snap_parts(&self) -> SnapParts<'_> {
        SnapParts {
            drawing: &self.drawing,
            geometry: &self.geometry,
            world: self.world.as_ref().map(|w| &w.scene),
            built: (self.azimuth, self.elevation),
            model: self.model,
        }
    }

    /// Where the model's centre lands in the view at this angle (see
    /// [`GpuScene::offset_at`]); `built_k` without a 3D part.
    pub(crate) fn live_k(&self, azimuth: f64, elevation: f64) -> [f64; 2] {
        match self.world.as_ref() {
            Some(w) => {
                let k = Affine::view(azimuth, elevation).apply3(w.scene.centre());
                [k[0], k[1]]
            }
            None => self.built_k,
        }
    }
}

#[uniffi::export]
impl GpuScene {
    /// Whether the drawing has depth (it can be turned).
    pub fn is_3d(&self) -> bool {
        self.is_3d
    }

    /// Whether it has surfaces with height (a solid model, not a plan with a
    /// few tall lines): one that opens as a plan is better turned to show its depth.
    pub fn has_surfaces(&self) -> bool {
        self.has_surfaces
    }

    /// The window that shows all of it, relative to the model's centre in the
    /// view (what [`ScreenView`] holds).
    pub fn fit_window(&self) -> Option<Window> {
        self.fit.map(Window::from)
    }

    /// Draws what the GPU does not (text and so on) for the part of the
    /// drawing in `view` on a screen `width` x `height` pixels, and a margin
    /// round it for the view to move into before the next one is ready (slow
    /// for a busy view: off the GL thread).
    pub fn render_overlay(
        &self,
        view: ScreenView,
        width: u32,
        height: u32,
        density: f32,
        selected: Option<u64>,
    ) -> Arc<OverlayImage> {
        static ID: AtomicU64 = AtomicU64::new(1);
        let d = &self.drawing;
        let center = [
            view.center_x + self.built_k[0],
            view.center_y + self.built_k[1],
        ];
        let (width, height) = (
            (width as f64 * (1.0 + 2.0 * OVERLAY_MARGIN)).ceil() as u32,
            (height as f64 * (1.0 + 2.0 * OVERLAY_MARGIN)).ceil() as u32,
        );
        let layer_visible = d
            .layer_visible
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        let mut fonts = d.overlay_fonts.lock().unwrap_or_else(|e| e.into_inner());
        fonts.set_shx(self.geometry.shx.clone());
        let img = render_overlay_selected(
            &self.geometry.prims,
            &self.overlay_ids,
            center,
            view.units_per_pixel,
            view.rotation,
            width as usize,
            height as usize,
            &RasterOptions {
                width: width as usize,
                margin: 0,
                dark: self.dark,
                layer_visible,
                fonts: d.doc.font_specs(),
                color: screen_rgb,
                pictures: Vec::new(),
                underlay: Vec::new(),
                underlay_alpha: 255,
            },
            density as f64,
            &mut fonts,
            selected,
        );
        Arc::new(OverlayImage {
            id: ID.fetch_add(1, Ordering::Relaxed),
            version: self.index.version,
            center,
            units_per_pixel: view.units_per_pixel,
            spin: view.rotation,
            width: img.width as u32,
            height: img.height as u32,
            rgba: img.rgba,
        })
    }

    /// The scene's centre, which the navigated view is relative to: it moves
    /// when what is shown changes (isolate, hide), so a view kept across
    /// scenes is moved by the difference.
    pub fn offset(&self) -> Point {
        Point {
            x: self.built_k[0],
            y: self.built_k[1],
        }
    }

    /// [`offset`](Self::offset) at the angle the model is shown at now: the
    /// renderer places the 3D part at the live angle's centre (`WorldView::k`),
    /// so while it is turned away from the built angle a point of the
    /// navigated view lies at this offset, not the built one. The same as
    /// `offset` at the built angle, or without a 3D part.
    pub fn offset_at(&self, azimuth: f64, elevation: f64) -> Point {
        let [x, y] = self.live_k(azimuth, elevation);
        Point { x, y }
    }

    pub fn azimuth(&self) -> f64 {
        self.azimuth
    }

    pub fn elevation(&self) -> f64 {
        self.elevation
    }

    /// The extents of the 3D part of the drawing (the range of a section
    /// plane's slider): the smallest and largest point on each axis.
    pub fn bbox(&self) -> Option<Bbox> {
        let b = self.world.as_ref()?.scene.bbox;
        Some(Bbox {
            min_x: b[0],
            min_y: b[1],
            min_z: b[2],
            max_x: b[3],
            max_y: b[4],
            max_z: b[5],
        })
    }

    /// The top-level entity under a tap at screen pixel (`x`, `y`) (y down)
    /// of a `width` x `height` view at the angle the scene is drawn: the
    /// nearest surface or 3D line, else the nearest flat shape (text and the
    /// like). An INSERT's parts give the INSERT. Off the GL thread.
    #[allow(clippy::too_many_arguments)] // exported to Kotlin: the arguments are the app's calling convention
    pub fn pick(
        &self,
        view: ScreenView,
        x: f64,
        y: f64,
        width: f64,
        height: f64,
        azimuth: f64,
        elevation: f64,
    ) -> Option<u64> {
        // The screen's offset from the centre, in drawing units, turned with
        // the plan; the flat shapes live in the built view's space, which is
        // the navigated one moved by the world view's offset (see
        // `render_overlay`).
        let (sn, cs) = view.rotation.sin_cos();
        let dx = (x - width / 2.0) * view.units_per_pixel;
        let dy = (height / 2.0 - y) * view.units_per_pixel;
        let p = [
            view.center_x + self.built_k[0] + cs * dx + sn * dy,
            view.center_y + self.built_k[1] - sn * dx + cs * dy,
        ];
        // A finger is wider than a mouse pointer.
        let tol = 12.0 * view.units_per_pixel;
        let visible = |layer: u32| self.drawing.layer_shown(layer);
        // What the GPU draws first (the surfaces and 3D lines at this angle)
        // is what is picked, as on the desktop's shaded view.
        let world = self.world.as_ref().and_then(|w| {
            let wv = WorldView::new(w.scene.clone(), &Affine::view(azimuth, elevation));
            wv.pick_world(p, tol * 1.5, visible, None)
        });
        world
            .or_else(|| self.geometry.pick_both(p, tol, visible))
            .map(|(entity, _)| entity)
    }

    /// The vertex or end of a shape nearest a tap (for the measure tool), as
    /// a point of the navigated view. Off the GL thread.
    ///
    /// Deprecated: use [`snap_vertex`](Self::snap_vertex), which also gives
    /// a 3D end's own coordinates.
    #[allow(clippy::too_many_arguments)] // exported to Kotlin: the arguments are the app's calling convention
    pub fn snap(
        &self,
        view: ScreenView,
        x: f64,
        y: f64,
        width: f64,
        height: f64,
        azimuth: f64,
        elevation: f64,
    ) -> Option<Point> {
        self.snap_vertex(view, x, y, width, height, azimuth, elevation)
            .map(|s| Point { x: s.x, y: s.y })
    }

    /// The vertex or end of a shape nearest a tap, as a point of the
    /// navigated view, with the drawing point it is when known: the ends of
    /// the 3D lines at the angle shown (their own XYZ), and, at the angle
    /// the scene was built for, the flat shapes' vertices (no depth: `world`
    /// is `None`). Off the GL thread.
    #[allow(clippy::too_many_arguments)] // exported to Kotlin: the arguments are the app's calling convention
    pub fn snap_vertex(
        &self,
        view: ScreenView,
        x: f64,
        y: f64,
        width: f64,
        height: f64,
        azimuth: f64,
        elevation: f64,
    ) -> Option<SnapVertex> {
        // Everything below is in the view's space at the live angle, the
        // navigated view moved by that angle's offset (see `offset_at`).
        let k = self.live_k(azimuth, elevation);
        let mut p = screen_point(view, x, y, width, height);
        p[0] += k[0];
        p[1] += k[1];
        let reach = 16.0 * view.units_per_pixel;
        let visible = |layer: u32| self.drawing.layer_shown(layer);
        // The flat shapes are built for one angle and drawn only at it.
        let same =
            (azimuth - self.azimuth).abs() < 1e-6 && (elevation - self.elevation).abs() < 1e-6;
        let mut best: Option<([f64; 2], f64, Option<[f64; 3]>)> = if same {
            nearest_vertex(&self.geometry, p, reach, &visible).map(|(q, d)| (q, d, None))
        } else {
            None
        };
        if let Some(w) = self.world.as_ref() {
            let wv = WorldView::new(w.scene.clone(), &Affine::view(azimuth, elevation));
            for l in wv.lines_near(p, reach).filter(|l| visible(l.layer)) {
                for end in [l.a, l.b] {
                    let q = wv.project(end);
                    let d = (q[0] - p[0]).hypot(q[1] - p[1]);
                    if d <= reach && best.is_none_or(|(_, b, _)| d < b) {
                        best = Some((q, d, Some(end)));
                    }
                }
            }
        }
        best.map(|(q, _, world)| SnapVertex {
            x: q[0] - k[0],
            y: q[1] - k[1],
            world: world.map(|[x, y, z]| Point3 { x, y, z }),
        })
    }

    /// The rectangle holding an entity, in the view the app navigates (the
    /// built view's space less its offset): a selection's box on screen.
    /// The 3D part is projected at the angle given. Off the GL thread.
    pub fn entity_window(&self, handle: u64, azimuth: f64, elevation: f64) -> Option<Window> {
        fn grow(b: &mut Option<[f64; 4]>, q: [f64; 2]) {
            match b {
                Some(o) => {
                    o[0] = o[0].min(q[0]);
                    o[1] = o[1].min(q[1]);
                    o[2] = o[2].max(q[0]);
                    o[3] = o[3].max(q[1]);
                }
                None => *b = Some([q[0], q[1], q[0], q[1]]),
            }
        }
        // Both parts in the navigated view's space (less the model's offset
        // at the angle they are drawn at).
        let mut b: Option<[f64; 4]> = None;
        // The flat shapes are built for one angle: turned away from it only
        // the 3D part, which is projected live, has a box.
        let same =
            (azimuth - self.azimuth).abs() < 1e-6 && (elevation - self.elevation).abs() < 1e-6;
        if same && let Some(f) = self.geometry.bounds_matching(|pr| pr.entity == handle) {
            grow(&mut b, [f[0] - self.built_k[0], f[1] - self.built_k[1]]);
            grow(&mut b, [f[2] - self.built_k[0], f[3] - self.built_k[1]]);
        }
        if let Some(w) = self.world.as_ref()
            && w.scene.tops.contains(&handle)
        {
            let wv = WorldView::new(w.scene.clone(), &Affine::view(azimuth, elevation));
            // The world is drawn with the model's centre at the screen's: the
            // view's own offset `k` is not part of where it lands.
            let at = |q: [f64; 3]| {
                let p = wv.project(q);
                [p[0] - wv.k[0], p[1] - wv.k[1]]
            };
            for t in &w.scene.tris {
                if w.scene.top_of(t) == handle {
                    for q in w.scene.corners(t) {
                        grow(&mut b, at(q));
                    }
                }
            }
            for l in &w.scene.lines {
                if l.top == handle {
                    grow(&mut b, at(l.a));
                    grow(&mut b, at(l.b));
                }
            }
        }
        let b = b?;
        Some(Window {
            min_x: b[0],
            min_y: b[1],
            max_x: b[2],
            max_y: b[3],
        })
    }
}

#[uniffi::export]
impl Drawing {
    /// Builds a layout's GPU buffers (slow for a large drawing: off the main
    /// thread). The colours are those of a dark or light background.
    pub fn gpu_scene(
        self: Arc<Self>,
        layout: u32,
        dark: bool,
        azimuth: f64,
        elevation: f64,
    ) -> Result<Arc<GpuScene>, DwgError> {
        static VERSION: AtomicU64 = AtomicU64::new(1);
        if layout as usize >= self.doc.layouts.len() {
            return Err(DwgError::NoLayout(layout));
        }
        // Built for this angle and not kept (a large drawing's takes as much
        // memory as its buffers): the surfaces are left to the depth buffer.
        {
            let mut views = self.views.lock().unwrap_or_else(|e| e.into_inner());
            views.remove(&(layout, true));
            views.remove(&(layout, false));
        }
        let shaded = self.is_shaded();
        let mut g = background_pool().install(|| {
            self.doc.build_view(
                layout as usize,
                &Affine::view(azimuth, elevation),
                shaded,
                false,
                true,
            )
        });
        let is_3d = g.is_3d();
        let built_k = g.world.as_ref().map_or([0.0; 2], |w| [w.k[0], w.k[1]]);
        // A plan opens at the view saved with the drawing, if any.
        let saved = (layout == 0 && (elevation - 90.0).abs() < 1e-6)
            .then(|| self.saved_window())
            .flatten();
        let fit = saved.or(g.bounds).map(|b| {
            [
                b[0] - built_k[0],
                b[1] - built_k[1],
                b[2] - built_k[0],
                b[3] - built_k[1],
            ]
        });
        let version = VERSION.fetch_add(1, Ordering::Relaxed);
        // The surfaces go to the GPU buffers; the view keeps no copy.
        let world_view = g.world.take();
        // Wire scenes contain edges rather than triangles; navigation and
        // the opening angle must still recognise the underlying solid.
        let mut has_surfaces = if shaded { false } else { self.is_3d(layout) };
        let mut lean = false;
        let world = world_view.as_ref().map(|w| {
            if shaded {
                has_surfaces = surfaces_rise(&w.scene);
                self.solid
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .insert(layout, has_surfaces);
            }
            lean = w.scene.tris.len() > LEAN_TRIS;
            let data = behin_dwg_gl::build_world(
                &w.scene,
                self.doc.layers.len(),
                version * 2 + dark as u64,
                &|rgb, fill| {
                    let c = screen_rgb(dark, rgb, fill);
                    [(c >> 16) as u8, (c >> 8) as u8, c as u8, 255]
                },
            );
            WorldPart {
                scene: if lean {
                    Arc::new(w.scene.without_items())
                } else {
                    w.scene.clone()
                },
                data: Mutex::new(Some(data)),
                version: version * 2 + dark as u64,
            }
        });
        drop(world_view);
        if lean {
            self.doc.forget_worlds();
        }
        let g = Arc::new(g);
        let start = g.tri_start.min(g.prims.len());
        let extent = g.bounds.map(|b| (b[2] - b[0]).max(b[3] - b[1]));
        let (index, data) = behin_dwg_gl::build_with(
            &g.prims,
            self.doc.layers.len(),
            version,
            extent,
            (start, &g.tri_z),
            None,
            &|c, fill| {
                let c = screen_rgb(dark, c, fill);
                [(c >> 16) as u8, (c >> 8) as u8, c as u8, 255]
            },
            true,
        );
        let surfaces = if g.tri_z.is_empty() {
            start..start
        } else {
            start..g.prims.len()
        };
        let mut overlay_ids: Vec<u32> = index
            .exceptions
            .iter()
            .chain(&index.text)
            .copied()
            .collect();
        overlay_ids.sort_unstable();
        overlay_ids.dedup();
        let model = self.doc.layouts[layout as usize].sheet.is_none();
        Ok(Arc::new(GpuScene {
            drawing: self,
            index,
            data: Mutex::new(Some(data)),
            surfaces,
            dark,
            shaded,
            geometry: g,
            overlay_ids,
            world,
            azimuth,
            elevation,
            built_k,
            fit,
            is_3d,
            has_surfaces,
            model,
        }))
    }
}

/// The part of the drawing on screen: the drawing point at its centre and
/// drawing units per pixel.
#[derive(Clone, Copy, uniffi::Record)]
pub struct ScreenView {
    pub center_x: f64,
    pub center_y: f64,
    pub units_per_pixel: f64,
    /// A plan turned on the screen, counter-clockwise (radians).
    pub rotation: f64,
}

/// A point of the drawing (drawing units).
#[derive(Clone, Copy, Debug, PartialEq, uniffi::Record)]
pub struct Point3 {
    pub x: f64,
    pub y: f64,
    pub z: f64,
}

/// A snapped vertex: where it is in the navigated view, and the drawing
/// point it is when that is known (a 3D line's end; a flat shape's vertex
/// has lost its depth in the built view).
#[derive(Clone, Copy, Debug, uniffi::Record)]
pub struct SnapVertex {
    pub x: f64,
    pub y: f64,
    pub world: Option<Point3>,
}

/// A drawing's extents: the smallest and largest point on each axis.
#[derive(Clone, Copy, uniffi::Record)]
pub struct Bbox {
    pub min_x: f64,
    pub min_y: f64,
    pub min_z: f64,
    pub max_x: f64,
    pub max_y: f64,
    pub max_z: f64,
}

struct Gl {
    gl: glow::Context,
    shared: Arc<GlShared>,
    overlay: Option<OverlayGl>,
}

/// The program and texture that lay an [`OverlayImage`] over the frame.
struct OverlayGl {
    program: glow::Program,
    texture: glow::Texture,
    uploaded: u64,
}

#[derive(Default)]
struct State {
    gl: Option<Gl>,
    scene: Option<Arc<GpuScene>>,
    overlay: Option<Arc<OverlayImage>>,
    /// The scene's buffers went to a GL context that is gone.
    lost: bool,
    /// What to clear with before a scene is shown (`GlDrawingView`'s).
    dark: bool,
    /// The section plane: the axis (0 X, 1 Y, 2 Z), its position along it,
    /// and whether the other side is kept.
    section: Option<(u32, f64, bool)>,
    /// The picked entity, drawn in [`SELECTION`] colour.
    selected: Option<u64>,
    /// What `sel` was built for: the scene's buffers and the entity.
    sel_for: Option<(u64, Option<u64>)>,
    sel: Option<GpuSelection>,
    sel_version: u64,
    /// The map drawn under the scene, and what the GL side has of it:
    /// (the map's version, whether it is on).
    basemap: Option<Arc<crate::basemap::Basemap>>,
    basemap_sent: Option<(u64, u64)>,
    /// [`GlRenderer::clear`] was called: the next frame (on the GL thread)
    /// empties the GPU buffers of the scene that was shown.
    release: bool,
}

/// The colour of the selection (as the desktop viewer's).
const SELECTION: [u8; 4] = [255, 160, 0, 255];

/// Draws [`GpuScene`]s into the current GL context. Call everything but
/// [`GlRenderer::show`] on the GL thread.
#[derive(Default, uniffi::Object)]
pub struct GlRenderer {
    state: Mutex<State>,
}

#[uniffi::export]
impl GlRenderer {
    #[uniffi::constructor]
    pub fn new() -> Arc<GlRenderer> {
        Arc::new(GlRenderer::default())
    }

    /// The surface has a new GL context (`onSurfaceCreated`). `false` if it
    /// cannot draw (before ES 3.0, or the shaders do not compile). When a
    /// scene was showing, its buffers are gone with the old context:
    /// [`GlRenderer::needs_scene`] says so.
    pub fn surface_created(&self) -> bool {
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        st.gl = None;
        let Some(gl) = load() else {
            return false;
        };
        let Some(shared) = GlShared::new(&gl) else {
            return false;
        };
        st.lost = st.scene.is_some();
        st.sel_for = None;
        // The old context's buffers are gone with it.
        st.release = false;
        st.gl = Some(Gl {
            gl,
            shared,
            overlay: None,
        });
        true
    }

    /// The scene must be built again (with [`Drawing::gpu_scene`]) and shown.
    pub fn needs_scene(&self) -> bool {
        self.state.lock().unwrap_or_else(|e| e.into_inner()).lost
    }

    /// What to clear with until a scene is shown (any thread); a scene's own
    /// dark decides from [`GlRenderer::show`] on.
    pub fn set_dark(&self, dark: bool) {
        self.state.lock().unwrap_or_else(|e| e.into_inner()).dark = dark;
    }

    /// A section plane: an axis (0 X, 1 Y, 2 Z), its position along it, and
    /// whether the other side is kept (any thread). What lies beyond the
    /// plane is cut away from the next frame on.
    pub fn set_section(&self, axis: u32, at: f64, flip: bool) {
        self.state.lock().unwrap_or_else(|e| e.into_inner()).section = Some((axis, at, flip));
    }

    /// No section plane (any thread).
    pub fn clear_section(&self) {
        self.state.lock().unwrap_or_else(|e| e.into_inner()).section = None;
    }

    /// The picked entity (its handle), or none: drawn in the selection's
    /// colour from the next frame on (any thread).
    pub fn set_selected(&self, handle: Option<u64>) {
        self.state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .selected = handle;
    }

    /// The map drawn under the drawing, or none (any thread): shown from the
    /// next frame on, and again whenever the map's tiles change.
    pub fn set_basemap(&self, basemap: Option<Arc<crate::basemap::Basemap>>) {
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        st.basemap = basemap;
        st.basemap_sent = None;
    }

    /// The text and the like, drawn for the view it was made for (any
    /// thread): laid over the frame, stretched to the view until the next.
    pub fn set_overlay(&self, overlay: Arc<OverlayImage>) {
        self.state.lock().unwrap_or_else(|e| e.into_inner()).overlay = Some(overlay);
    }

    /// What to draw from the next frame on (any thread).
    pub fn show(&self, scene: Arc<GpuScene>) {
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        st.scene = Some(scene);
        st.overlay = None;
        st.lost = false;
    }

    /// Nothing to draw any more (any thread): the drawing was closed. The
    /// scene, its overlay and selection are let go here, so the drawing's
    /// memory is freed once the app lets go of its own handles too, and the
    /// next frame (call [`GlRenderer::draw`]) empties the GPU buffers.
    /// Without it they would live until the next scene is shown, beside the
    /// next drawing as it is opened.
    pub fn clear(&self) {
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        st.scene = None;
        st.overlay = None;
        st.sel = None;
        st.sel_for = None;
        st.selected = None;
        st.section = None;
        st.lost = false;
        st.basemap_sent = None;
        st.release = st.gl.is_some();
    }

    /// Whether a scene is shown (for tests and the app's checks).
    pub fn has_scene(&self) -> bool {
        self.state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .scene
            .is_some()
    }

    /// Draws a frame `width` x `height` pixels (`onDrawFrame`). `density`:
    /// pixels per point, which lines are wide.
    pub fn draw(
        &self,
        width: u32,
        height: u32,
        view: ScreenView,
        density: f32,
        azimuth: f64,
        elevation: f64,
    ) {
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let st = &mut *st;
        let Some(Gl {
            gl,
            shared,
            overlay: overlay_gl,
        }) = &mut st.gl
        else {
            return;
        };
        if std::mem::take(&mut st.release) && !shared.release_buffers(gl) {
            eprintln!("GPU buffers of the closed drawing not released");
        }
        let (w, h) = (width as i32, height as i32);
        let dark = st.scene.as_ref().map(|s| s.dark).unwrap_or(st.dark);
        let bg = background(dark);
        unsafe {
            gl.viewport(0, 0, w, h);
            gl.clear_color(
                (bg >> 16 & 0xFF) as f32 / 255.0,
                (bg >> 8 & 0xFF) as f32 / 255.0,
                (bg & 0xFF) as f32 / 255.0,
                1.0,
            );
            gl.depth_mask(true);
            gl.clear(glow::COLOR_BUFFER_BIT | glow::DEPTH_BUFFER_BIT);
            // The colours are premultiplied (as egui draws them).
            gl.enable(glow::BLEND);
            gl.blend_equation_separate(glow::FUNC_ADD, glow::FUNC_ADD);
            gl.blend_func_separate(
                glow::ONE,
                glow::ONE_MINUS_SRC_ALPHA,
                glow::ONE_MINUS_DST_ALPHA,
                glow::ONE,
            );
            gl.disable(glow::DEPTH_TEST);
        }
        let Some(scene) = &st.scene else {
            return;
        };
        if st.lost || view.units_per_pixel <= 0.0 || w <= 0 || h <= 0 {
            return;
        }
        let fresh = scene.data.lock().unwrap_or_else(|e| e.into_inner()).take();
        let fresh = fresh.map(|data| shared.set_data(data)).is_some();
        let (visible, hash) = layer_texels(&scene.drawing);
        shared.set_layers(Arc::new(visible), hash);

        let ix = &scene.index;
        if fresh {
            // The pictures of the OLE frames, textures made by the next paint.
            shared.set_pictures(
                Arc::new(scene.geometry.pictures.clone()),
                ix.origin,
                scene.drawing.doc.layers.len(),
            );
        }
        // The selection is made again for a new scene or entity.
        let key = (ix.version, st.selected);
        if st.sel_for != Some(key) {
            st.sel_for = Some(key);
            st.sel_version += 1;
            let ids: Vec<u32> = match st.selected {
                Some(h) => scene
                    .geometry
                    .prims
                    .iter()
                    .enumerate()
                    .filter(|(_, p)| p.entity != 0 && (p.entity == h || p.source == h))
                    .map(|(i, _)| i as u32)
                    .collect(),
                None => Vec::new(),
            };
            st.sel = if ids.is_empty() {
                None
            } else {
                let (sel, data) = build_selection(
                    &scene.geometry.prims,
                    &ids,
                    ix,
                    scene.drawing.doc.layers.len(),
                    st.sel_version,
                    SELECTION,
                    None,
                );
                shared.set_selection_lines(data);
                Some(sel)
            };
            if let Some(world) = &scene.world {
                let flags: Vec<u8> = world
                    .scene
                    .ids
                    .iter()
                    .map(|&id| if st.selected == Some(id) { 255 } else { 0 })
                    .collect();
                shared.set_selection(Arc::new(flags), st.sel_version);
            }
        }
        let upp = view.units_per_pixel;
        let scale = 1.0 / (upp * density as f64);
        let vp = Viewport {
            left: 0,
            bottom: 0,
            width: w,
            height: h,
        };
        // The map first: under everything (the 3D part's lines too), on the
        // cleared background, in the plan's own view.
        let map_key = st.basemap.as_ref().map(|b| (b.version(), ix.version));
        if map_key != st.basemap_sent {
            match &st.basemap {
                Some(b) => {
                    let (pictures, alpha) = b.pictures();
                    shared.set_underlay(
                        Some(pictures),
                        alpha,
                        ix.origin,
                        scene.drawing.doc.layers.len(),
                    );
                }
                None => shared.set_underlay(None, 1.0, ix.origin, 0),
            }
            st.basemap_sent = map_key;
        }
        let plan =
            (azimuth - scene.azimuth).abs() < 1e-6 && (elevation - scene.elevation).abs() < 1e-6;
        if st.basemap.is_some() && azimuth == 0.0 && elevation == 90.0 && plan {
            let map_view = ViewParams {
                center: [
                    (view.center_x + scene.built_k[0] - ix.origin[0]) as f32,
                    (view.center_y + scene.built_k[1] - ix.origin[1]) as f32,
                ],
                scale: scale as f32,
                lift: None,
                spin: view.rotation as f32,
            };
            shared.paint_underlay(gl, &map_view, vp, density);
            // Its pass changed the blending the others draw with (premultiplied,
            // as set at the start of the frame).
            unsafe {
                gl.enable(glow::BLEND);
                gl.blend_equation_separate(glow::FUNC_ADD, glow::FUNC_ADD);
                gl.blend_func_separate(
                    glow::ONE,
                    glow::ONE_MINUS_SRC_ALPHA,
                    glow::ONE_MINUS_DST_ALPHA,
                    glow::ONE,
                );
            }
        }
        if let Some(world) = &scene.world {
            if let Some(data) = world.data.lock().unwrap_or_else(|e| e.into_inner()).take() {
                shared.set_world(data);
            }
            // Turned live: the surfaces do not depend on the angle, the
            // model's centre stays where it is on the screen.
            let wv = WorldView::new(world.scene.clone(), &Affine::view(azimuth, elevation));
            // A plan turned on the screen: about the screen's centre.
            let (sn, cs) = view.rotation.sin_cos();
            let turn = |r: [f64; 3]| [cs * r[0] - sn * r[1], sn * r[0] + cs * r[1], r[2]];
            let mut m = wv.rot;
            for c in 0..3 {
                let col = turn([m[0][c], m[1][c], m[2][c]]);
                (m[0][c], m[1][c], m[2][c]) = (col[0], col[1], col[2]);
            }
            let rot: [f32; 9] = std::array::from_fn(|i| m[i % 3][i / 3] as f32);
            let off = turn(wv.offset([view.center_x + wv.k[0], view.center_y + wv.k[1]]));
            let (lo, hi) = (wv.depth[0], wv.depth[1]);
            // What lies beyond the section plane (`n·p > d`, kept: `<=`) is
            // cut away. The vertices are relative to the scene's centre (see
            // `build_world`), so the plane is as the desktop viewer's: the
            // normal and the offset from the centre.
            let clip = match st.section {
                Some((axis, at, flip)) => {
                    let c = world.scene.centre();
                    let mut n = [0.0f64; 3];
                    n[axis as usize % 3] = if flip { -1.0 } else { 1.0 };
                    let d = if flip { -at } else { at };
                    let d = d - (n[0] * c[0] + n[1] * c[1] + n[2] * c[2]);
                    [n[0] as f32, n[1] as f32, n[2] as f32, d as f32]
                }
                None => [0.0, 0.0, 0.0, 1e30],
            };
            shared.paint_world(
                gl,
                &WorldDraw {
                    version: world.version,
                    clear: true,
                    surfaces: scene.shaded,
                    rot,
                    off: [off[0] as f32, off[1] as f32, off[2] as f32],
                    depth: [lo as f32, (hi - lo).max(1e-9) as f32],
                    scale: scale as f32,
                    clip,
                    metal: false,
                },
                vp,
                density,
            );
            // Its pass changed the blending.
            unsafe {
                gl.enable(glow::BLEND);
                gl.blend_func_separate(
                    glow::ONE,
                    glow::ONE_MINUS_SRC_ALPHA,
                    glow::ONE_MINUS_DST_ALPHA,
                    glow::ONE,
                );
            }
            // The flat shapes were built for one angle: only drawn there.
            let same = (azimuth - scene.azimuth).abs() < 1e-6
                && (elevation - scene.elevation).abs() < 1e-6;
            if !same {
                return;
            }
        }
        let view = ScreenView {
            center_x: view.center_x + scene.built_k[0],
            center_y: view.center_y + scene.built_k[1],
            units_per_pixel: view.units_per_pixel,
            rotation: view.rotation,
        };
        let (hw, hh) = (upp * w as f64 / 2.0, upp * h as f64 / 2.0);
        // Within two points of the screen: a line's width. Turned, the box
        // of the screen.
        let m = 2.0 / scale;
        let (sn, cs) = view.rotation.sin_cos();
        let (ex, ey) = (cs.abs() * hw + sn.abs() * hh, sn.abs() * hw + cs.abs() * hh);
        let window = [
            view.center_x - ex - m,
            view.center_y - ey - m,
            view.center_x + ex + m,
            view.center_y + ey + m,
        ];
        let params = ViewParams {
            center: [
                (view.center_x - ix.origin[0]) as f32,
                (view.center_y - ix.origin[1]) as f32,
            ],
            scale: scale as f32,
            lift: None,
            spin: view.rotation as f32,
        };
        let (blocks, tiles) = ix.boxes(None);
        let fills = |from: usize, to: usize| -> Vec<Range<u32>> {
            ix.visible_runs(from, to, window, &blocks)
                .iter()
                .map(|r| ix.fill_off[r.start]..ix.fill_off[r.end])
                .collect()
        };
        let mut passes = Vec::new();
        // The surfaces first, under everything else; the depth buffer is
        // already clear.
        let s = &scene.surfaces;
        if scene.shaded && s.start < s.end {
            passes.push(Pass::Surface(fills(s.start, s.end), false));
        }
        passes.push(Pass::Fill(fills(0, s.start)));
        let level = ix.level_for(scale, 0.6);
        passes.push(Pass::Line(
            level,
            ix.line_ranges(level, 0, s.start, window, &tiles),
        ));
        if let Some(sel) = &st.sel {
            // Selected polygons opaque, solid hatches half covering.
            let c = [1.0, 160.0 / 255.0, 0.0, 1.0];
            let half = [0.5, 80.0 / 255.0, 0.0, 0.5];
            for (ranges, color) in [(&sel.fills, c), (&sel.hatches, half)] {
                if !ranges.is_empty() {
                    passes.push(Pass::Tint(ranges.clone(), color));
                }
            }
            passes.push(Pass::Selection(level, st.sel_version));
        }
        for pass in &passes {
            shared.paint(gl, ix.version, pass, &params, vp, density);
        }
        if !scene.geometry.pictures.is_empty() {
            shared.paint_pictures(gl, &params, vp, density);
        }
        if let Some(img) = st.overlay.as_ref().filter(|o| o.version == ix.version) {
            // Where the overlay's corners lie in this view, in clip space.
            let (so, co) = img.spin.sin_cos();
            let (ohw, ohh) = (
                img.width as f64 / 2.0 * img.units_per_pixel,
                img.height as f64 / 2.0 * img.units_per_pixel,
            );
            let mut rect = [0f32; 8];
            for id in 0..4 {
                let (sx, sy) = (
                    if id & 1 == 0 { -ohw } else { ohw },
                    if id >> 1 == 0 { ohh } else { -ohh },
                );
                // To the drawing (undoing the overlay's turn), then to the
                // screen now.
                let p = [
                    img.center[0] + co * sx + so * sy - view.center_x,
                    img.center[1] - so * sx + co * sy - view.center_y,
                ];
                let (x, y) = (cs * p[0] - sn * p[1], sn * p[0] + cs * p[1]);
                rect[id * 2] = (x / hw) as f32;
                rect[id * 2 + 1] = (y / hh) as f32;
            }
            draw_overlay(gl, overlay_gl, img, rect);
        }
    }
}

/// The layer texture: one byte a layer (255 shown), then the "always" texel.
fn layer_texels(d: &Drawing) -> (Vec<u8>, u64) {
    let shown = d.layer_visible.lock().unwrap_or_else(|e| e.into_inner());
    let mut v: Vec<u8> = shown.iter().map(|&on| if on { 255 } else { 0 }).collect();
    v.push(255);
    let mut hasher = DefaultHasher::new();
    v.hash(&mut hasher);
    (v, hasher.finish())
}

/// The GL functions of the current context: from the GLES library, which
/// exports every ES 3 function. Only without it are they asked of
/// `eglGetProcAddress`, which makes a stub for any name it does not know
/// (glow asks for the desktop ones too) until its slots run out.
#[cfg(unix)]
fn load() -> Option<glow::Context> {
    use std::ffi::{CStr, c_char, c_void};
    type GetProc = unsafe extern "C" fn(*const c_char) -> *const c_void;
    unsafe {
        let gles = libc::dlopen(c"libGLESv3.so".as_ptr(), libc::RTLD_NOW | libc::RTLD_LOCAL);
        if !gles.is_null() {
            return Some(glow::Context::from_loader_function_cstr(|name: &CStr| {
                libc::dlsym(gles, name.as_ptr()) as *const c_void
            }));
        }
        let egl = libc::dlopen(c"libEGL.so".as_ptr(), libc::RTLD_NOW | libc::RTLD_LOCAL);
        if egl.is_null() {
            return None;
        }
        let get_proc = libc::dlsym(egl, c"eglGetProcAddress".as_ptr());
        if get_proc.is_null() {
            return None;
        }
        let get_proc: GetProc = std::mem::transmute(get_proc);
        Some(glow::Context::from_loader_function_cstr(|name: &CStr| {
            get_proc(name.as_ptr())
        }))
    }
}

#[cfg(not(unix))]
fn load() -> Option<glow::Context> {
    None
}

const OVERLAY_VS: &str = "#version 300 es
precision highp float;
uniform vec2 u_c[4];
out vec2 v_uv;
void main() {
    v_uv = vec2(float(gl_VertexID & 1), float(gl_VertexID >> 1));
    gl_Position = vec4(u_c[gl_VertexID], 0.0, 1.0);
}
";

const OVERLAY_FS: &str = "#version 300 es
precision mediump float;
uniform sampler2D u_tex;
in vec2 v_uv;
out vec4 f_color;
void main() {
    f_color = texture(u_tex, v_uv);
}
";

/// Lays `img` over the frame at `rect`, the clip coordinates of its top left,
/// top right, bottom left and bottom right corners; its pixels are
/// premultiplied.
fn draw_overlay(
    gl: &glow::Context,
    state: &mut Option<OverlayGl>,
    img: &OverlayImage,
    rect: [f32; 8],
) {
    unsafe {
        if state.is_none() {
            let Ok(program) = overlay_program(gl) else {
                return;
            };
            let Ok(texture) = gl.create_texture() else {
                return;
            };
            *state = Some(OverlayGl {
                program,
                texture,
                uploaded: 0,
            });
        }
        let Some(o) = state else {
            return;
        };
        gl.active_texture(glow::TEXTURE0);
        gl.bind_texture(glow::TEXTURE_2D, Some(o.texture));
        if o.uploaded != img.id {
            gl.pixel_store_i32(glow::UNPACK_ALIGNMENT, 1);
            gl.tex_image_2d(
                glow::TEXTURE_2D,
                0,
                glow::RGBA8 as i32,
                img.width as i32,
                img.height as i32,
                0,
                glow::RGBA,
                glow::UNSIGNED_BYTE,
                glow::PixelUnpackData::Slice(Some(&img.rgba)),
            );
            for (p, v) in [
                (glow::TEXTURE_MIN_FILTER, glow::LINEAR),
                (glow::TEXTURE_MAG_FILTER, glow::LINEAR),
                (glow::TEXTURE_WRAP_S, glow::CLAMP_TO_EDGE),
                (glow::TEXTURE_WRAP_T, glow::CLAMP_TO_EDGE),
            ] {
                gl.tex_parameter_i32(glow::TEXTURE_2D, p, v as i32);
            }
            o.uploaded = img.id;
        }
        gl.disable(glow::DEPTH_TEST);
        gl.enable(glow::BLEND);
        gl.blend_func(glow::ONE, glow::ONE_MINUS_SRC_ALPHA);
        gl.use_program(Some(o.program));
        gl.uniform_2_f32_slice(gl.get_uniform_location(o.program, "u_c[0]").as_ref(), &rect);
        gl.uniform_1_i32(gl.get_uniform_location(o.program, "u_tex").as_ref(), 0);
        gl.draw_arrays(glow::TRIANGLE_STRIP, 0, 4);
        gl.use_program(None);
        gl.bind_texture(glow::TEXTURE_2D, None);
    }
}

unsafe fn overlay_program(gl: &glow::Context) -> Result<glow::Program, String> {
    unsafe {
        let program = gl.create_program()?;
        let mut shaders = Vec::new();
        for (kind, src) in [
            (glow::VERTEX_SHADER, OVERLAY_VS),
            (glow::FRAGMENT_SHADER, OVERLAY_FS),
        ] {
            let sh = gl.create_shader(kind)?;
            gl.shader_source(sh, src);
            gl.compile_shader(sh);
            if !gl.get_shader_compile_status(sh) {
                return Err(gl.get_shader_info_log(sh));
            }
            gl.attach_shader(program, sh);
            shaders.push(sh);
        }
        gl.link_program(program);
        for sh in shaders {
            gl.detach_shader(program, sh);
            gl.delete_shader(sh);
        }
        if !gl.get_program_link_status(program) {
            return Err(gl.get_program_info_log(program));
        }
        Ok(program)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wireframe_scene_retains_depth_and_edges_without_surfaces() {
        let d = crate::tests::wireframe_cube();
        let shaded = d.clone().gpu_scene(0, true, 45.0, 35.264).unwrap();
        assert!(shaded.shaded);
        assert!(shaded.has_surfaces());
        assert!(!shaded.world.as_ref().unwrap().scene.tris.is_empty());
        d.set_shaded(false);
        let wire = d.clone().gpu_scene(0, true, 45.0, 35.264).unwrap();
        assert!(!wire.shaded);
        assert!(wire.is_3d());
        assert!(wire.has_surfaces(), "wireframe must keep solid navigation");
        let world = &wire.world.as_ref().unwrap().scene;
        assert!(world.tris.is_empty());
        assert!(world.lines.len() >= 12, "all cube edges remain visible");
        d.set_shaded(true);
        let restored = d.gpu_scene(0, true, 45.0, 35.264).unwrap();
        assert!(restored.shaded);
        assert_eq!(
            restored.world.as_ref().unwrap().scene.tris.len(),
            shaded.world.as_ref().unwrap().scene.tris.len()
        );
    }

    /// Closing a drawing must free it: the renderer held the shown scene
    /// (and through it the whole drawing) until the next one replaced it, so
    /// a big drawing lived on beside the next one being opened.
    #[test]
    fn clearing_the_renderer_lets_the_drawing_go() {
        let d = crate::tests::wireframe_cube();
        let weak = Arc::downgrade(&d);
        let scene = d.clone().gpu_scene(0, true, 45.0, 35.264).unwrap();
        let r = GlRenderer::new();
        r.set_selected(Some(1));
        r.set_section(2, 0.0, false);
        r.show(scene);
        assert!(r.has_scene());
        // The app's own handles go (its scene and drawing are closed).
        drop(d);
        assert!(
            weak.upgrade().is_some(),
            "the shown scene keeps the drawing"
        );
        r.clear();
        assert!(!r.has_scene());
        assert!(weak.upgrade().is_none(), "the drawing is freed");
        let st = r.state.lock().unwrap();
        assert!(st.overlay.is_none() && st.sel.is_none() && st.selected.is_none());
        assert!(st.section.is_none());
        // No GL context in a test: nothing waits to be released on it.
        assert!(!st.release && !st.lost);
    }

    /// A cleared renderer shows a new scene as one that never had another.
    #[test]
    fn a_cleared_renderer_shows_the_next_scene() {
        let r = GlRenderer::new();
        r.show(
            crate::tests::wireframe_cube()
                .gpu_scene(0, true, 45.0, 35.264)
                .unwrap(),
        );
        r.clear();
        r.show(
            crate::tests::cube_and_line()
                .gpu_scene(0, false, 0.0, 90.0)
                .unwrap(),
        );
        assert!(r.has_scene());
        assert!(!r.needs_scene());
    }

    /// A view of `width` x `height` pixels centred on where the drawing
    /// point `q` is shown at this angle (in the navigated view's space).
    fn centred_on(scene: &GpuScene, q: [f64; 3], azimuth: f64, elevation: f64) -> ScreenView {
        let p = Affine::view(azimuth, elevation).apply3(q);
        let k = scene.offset_at(azimuth, elevation);
        ScreenView {
            center_x: p[0] - k.x,
            center_y: p[1] - k.y,
            units_per_pixel: 0.5,
            rotation: 0.3,
        }
    }

    #[test]
    fn live_offset_is_the_built_one_at_the_built_angle() {
        let d = crate::tests::wireframe_cube();
        let scene = d.gpu_scene(0, true, 45.0, 35.264).unwrap();
        let (built, live) = (scene.offset(), scene.offset_at(45.0, 35.264));
        assert!((built.x - live.x).abs() < 1e-9 && (built.y - live.y).abs() < 1e-9);
        let turned = scene.offset_at(10.0, 60.0);
        assert!((built.x - turned.x).abs() + (built.y - turned.y).abs() > 1.0);
    }

    /// The ID Point read a snapped 3D corner as the point under it on Z=0.
    #[test]
    fn a_snapped_3d_end_gives_its_own_coordinates() {
        let d = crate::tests::wireframe_cube();
        d.set_shaded(false);
        let scene = d.gpu_scene(0, true, 45.0, 35.264).unwrap();
        let corner = [0.0, 0.0, 100.0];
        let view = centred_on(&scene, corner, 45.0, 35.264);
        // A few pixels off the corner: within a finger's reach.
        let s = scene
            .snap_vertex(view, 403.0, 298.0, 800.0, 600.0, 45.0, 35.264)
            .unwrap();
        assert_eq!(
            s.world,
            Some(Point3 {
                x: 0.0,
                y: 0.0,
                z: 100.0
            })
        );
        assert!((s.x - view.center_x).abs() < 1e-9 && (s.y - view.center_y).abs() < 1e-9);
    }

    /// Turned away from the built angle the 3D part is drawn at the live
    /// angle's offset: a snap there found the corner shown, not one off by
    /// the difference between the two angles' offsets.
    #[test]
    fn snapping_while_turned_uses_the_live_angle() {
        let d = crate::tests::wireframe_cube();
        d.set_shaded(false);
        let scene = d.gpu_scene(0, true, 45.0, 35.264).unwrap();
        let (az, el) = (10.0, 60.0);
        let corner = [100.0, 100.0, 100.0];
        let view = centred_on(&scene, corner, az, el);
        let s = scene
            .snap_vertex(view, 400.0, 300.0, 800.0, 600.0, az, el)
            .unwrap();
        assert_eq!(
            s.world,
            Some(Point3 {
                x: 100.0,
                y: 100.0,
                z: 100.0
            })
        );
        assert!((s.x - view.center_x).abs() < 1e-9 && (s.y - view.center_y).abs() < 1e-9);
        // The deprecated form agrees.
        let old = scene
            .snap(view, 400.0, 300.0, 800.0, 600.0, az, el)
            .unwrap();
        assert!((old.x - s.x).abs() < 1e-12 && (old.y - s.y).abs() < 1e-12);
    }

    use behin_dwg_render::scene::Shape;

    /// Isolating a text: the scene fits the text (not the origin as well),
    /// and its overlay (text is drawn there, not by the GPU buffers) has
    /// pixels. `DWG_ANDROID_SAMPLE=path` (a drawing with text).
    #[test]
    fn isolated_text_is_fitted_and_drawn() {
        let Ok(path) = std::env::var("DWG_ANDROID_SAMPLE") else {
            return;
        };
        let d = Drawing::open(path).unwrap();
        let all = d.clone().gpu_scene(0, false, 0.0, 90.0).unwrap();
        let mut handles: Vec<u64> = all
            .geometry
            .prims
            .iter()
            .filter(|p| matches!(p.shape, Shape::Text(_)))
            .map(|p| p.entity)
            .collect();
        handles.sort_unstable();
        handles.dedup();
        let mut failed = Vec::new();
        for handle in handles {
            d.isolate(handle);
            let one = d.clone().gpu_scene(0, false, 0.0, 90.0).unwrap();
            let Some(w) = one.fit_window() else {
                failed.push((handle, "no fit window"));
                continue;
            };
            // Only what the isolated entity drew is in the fit.
            let own = one.geometry.bounds_matching(|p| p.entity == handle);
            let empty_world = one
                .world
                .as_ref()
                .is_none_or(|w| w.scene.tris.is_empty() && w.scene.lines.is_empty());
            if let (Some(b), true) = (own, empty_world) {
                let pairs = [
                    (w.min_x, b[0]),
                    (w.min_y, b[1]),
                    (w.max_x, b[2]),
                    (w.max_y, b[3]),
                ];
                if !pairs
                    .iter()
                    .all(|(a, b)| (a - b).abs() <= 1e-6 * (1.0 + b.abs()))
                {
                    failed.push((handle, "fit is not the entity's box"));
                }
            }
            let upp = ((w.max_x - w.min_x) / 400.0).max((w.max_y - w.min_y) / 400.0);
            let img = one.render_overlay(
                ScreenView {
                    center_x: (w.min_x + w.max_x) / 2.0,
                    center_y: (w.min_y + w.max_y) / 2.0,
                    units_per_pixel: upp,
                    rotation: 0.0,
                },
                400,
                400,
                1.0,
                None,
            );
            if !img.rgba.as_chunks::<4>().0.iter().any(|p| p[3] != 0) {
                failed.push((handle, "empty overlay"));
            }
        }
        d.show_all();
        assert!(failed.is_empty(), "isolated texts: {failed:?}");
    }
}
