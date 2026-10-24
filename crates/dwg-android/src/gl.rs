//! Drawing on the GPU (OpenGL ES 3.0, from a `GLSurfaceView`): a drawing's
//! view is lowered to lines and fills (`dwg_render::lower`) and uploaded
//! once, so panning and zooming only draw it again.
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

use dwg_gl::glow::{self, HasContext as _};
use dwg_gl::{GlShared, GpuData, GpuIndex, Pass, ViewParams, Viewport};
use dwg_render::export::screen_rgb;

use crate::{Drawing, DwgError, background};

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
}

#[uniffi::export]
impl Drawing {
    /// Builds a layout's GPU buffers (slow for a large drawing: off the main
    /// thread). The colours are those of a dark or light background.
    pub fn gpu_scene(self: Arc<Self>, layout: u32, dark: bool) -> Result<Arc<GpuScene>, DwgError> {
        static VERSION: AtomicU64 = AtomicU64::new(1);
        let g = self.view(layout)?;
        let (prims, start) = dwg_render::lower::lower(
            &g.prims,
            g.tri_start,
            &self.doc.font_specs(),
            &|rgb, fill| screen_rgb(dark, rgb, fill),
            background(dark),
        );
        let extent = g.bounds.map(|b| (b[2] - b[0]).max(b[3] - b[1]));
        let (index, data) = dwg_gl::build(
            &prims,
            self.doc.layers.len(),
            VERSION.fetch_add(1, Ordering::Relaxed),
            extent,
            (start, &g.tri_z),
            None,
            &|c, _| [(c >> 16) as u8, (c >> 8) as u8, c as u8, 255],
        );
        let surfaces = if g.tri_z.is_empty() {
            start..start
        } else {
            start..prims.len()
        };
        Ok(Arc::new(GpuScene {
            drawing: self,
            index,
            data: Mutex::new(Some(data)),
            surfaces,
            dark,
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
}

struct Gl {
    gl: glow::Context,
    shared: Arc<GlShared>,
}

#[derive(Default)]
struct State {
    gl: Option<Gl>,
    scene: Option<Arc<GpuScene>>,
    /// The scene's buffers went to a GL context that is gone.
    lost: bool,
}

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
        st.gl = Some(Gl { gl, shared });
        true
    }

    /// The scene must be built again (with [`Drawing::gpu_scene`]) and shown.
    pub fn needs_scene(&self) -> bool {
        self.state.lock().unwrap_or_else(|e| e.into_inner()).lost
    }

    /// What to draw from the next frame on (any thread).
    pub fn show(&self, scene: Arc<GpuScene>) {
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        st.scene = Some(scene);
        st.lost = false;
    }

    /// Draws a frame `width` x `height` pixels (`onDrawFrame`). `density`:
    /// pixels per point, which lines are wide.
    pub fn draw(&self, width: u32, height: u32, view: ScreenView, density: f32) {
        let st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let Some(Gl { gl, shared }) = &st.gl else {
            return;
        };
        let (w, h) = (width as i32, height as i32);
        let dark = st.scene.as_ref().is_some_and(|s| s.dark);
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
        if let Some(data) = scene.data.lock().unwrap_or_else(|e| e.into_inner()).take() {
            shared.set_data(data);
        }
        let (visible, hash) = layer_texels(&scene.drawing);
        shared.set_layers(Arc::new(visible), hash);

        let ix = &scene.index;
        let upp = view.units_per_pixel;
        // Points per drawing unit.
        let scale = 1.0 / (upp * density as f64);
        let (hw, hh) = (upp * w as f64 / 2.0, upp * h as f64 / 2.0);
        // Within two points of the screen: a line's width.
        let m = 2.0 / scale;
        let window = [
            view.center_x - hw - m,
            view.center_y - hh - m,
            view.center_x + hw + m,
            view.center_y + hh + m,
        ];
        let params = ViewParams {
            center: [
                (view.center_x - ix.origin[0]) as f32,
                (view.center_y - ix.origin[1]) as f32,
            ],
            scale: scale as f32,
            lift: None,
        };
        let vp = Viewport {
            left: 0,
            bottom: 0,
            width: w,
            height: h,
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
        if s.start < s.end {
            passes.push(Pass::Surface(fills(s.start, s.end), false));
        }
        passes.push(Pass::Fill(fills(0, s.start)));
        let level = ix.level_for(scale, 0.6);
        passes.push(Pass::Line(level, ix.line_ranges(level, 0, s.start, window, &tiles)));
        for pass in &passes {
            shared.paint(gl, ix.version, pass, &params, vp, density);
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
