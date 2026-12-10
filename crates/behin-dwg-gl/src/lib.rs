//! Retained GPU drawing of the bulk of a drawing, on OpenGL 3.3 or OpenGL
//! ES 3.0, through `glow`. It knows no window system or UI: the caller hands
//! it a GL context and the viewport for each paint (the desktop viewer from
//! egui's paint callbacks, an Android app from its GL surface).
//!
//! Plain polylines, filled polygons and solid hatches (nearly everything in a
//! survey or a map) are turned into vertex buffers once, in world
//! coordinates, and uploaded to the GPU. Panning and zooming then only
//! changes a few uniforms. What depends on the view (dashed lines, pattern
//! hatches, text) is left to the caller (the viewer's egui path). The selection is drawn
//! over it from the same fill buffer in one colour, and from a line buffer of
//! its outlines made when it changes (see [`build_selection`]).
//!
//! The buffers are laid out in primitive order, so any run of primitives (a
//! stacking segment, see `App::z_segments`) is one contiguous range to draw.
//! Layer visibility is a small texture the vertex shaders look up, so hiding
//! a layer does not rebuild anything.
//!
//! Polylines are also stored simplified (Douglas-Peucker) at a few
//! tolerances; the one whose error is under a pixel at the current zoom is
//! drawn, so zoomed out only a fraction of the segments is processed.
//!
//! The flat shapes of a turned 3D view are uploaded lifted to the drawing
//! (see `turn::Lift`), with their height in `Vtx::z`: the shaders turn them
//! with the view's matrix, as they turn the surfaces, so a new view angle
//! rebuilds nothing.
//!
//! While the view moves, a copy of the last frame drawn (a snapshot) can be
//! scaled and shifted instead of drawing the drawing again: see
//! [`GlShared::capture_snapshot`] and [`GlShared::paint_snapshot`].
//!
//! The GL calls are `unsafe`; nothing else here is.

#![warn(missing_docs)]
#![allow(unsafe_code)]

use std::collections::HashMap;
use std::ops::Range;
use std::sync::{Arc, Mutex};

pub use glow;
use glow::HasContext as _;
use rayon::prelude::*;

use behin_dwg_render::picture::{self, Picture};
use behin_dwg_render::scene::{NO_LAYER, Prim, Shape, WorldLine, WorldScene};
use behin_dwg_render::turn::{Lift, Template};

/// A list of block or tile boxes, borrowed or computed.
type BoxList<'a> = std::borrow::Cow<'a, [[f64; 4]]>;

/// A vertex of the fill pass, and a point of a polyline in the line pass.
/// 20 bytes: position relative to the scene origin, premultiplied colour,
/// layer, the corner offset (in dot half-sizes) of a dot quad, and the clip
/// depth (used by the surfaces of the shaded view). Lifted (see
/// [`Lifted`]): the position is relative to the 3D scene's centre, and `z`
/// is the height.
#[repr(C)]
#[derive(Clone, Copy, Debug, bytemuck::Pod, bytemuck::Zeroable)]
pub struct Vtx {
    pos: [f32; 2],
    color: [u8; 4],
    layer: u16,
    corner: [i8; 2],
    z: f32,
}

/// Line detail levels: 0 is the drawing's own polylines, level k is
/// simplified with a tolerance of `tolerance``(k)`.
pub const LEVELS: usize = 8;

/// The simplification tolerance of level `k` (>= 1), in drawing units, for a
/// drawing `extent` units across: 4x the previous level's.
fn tolerance(extent: f64, k: usize) -> f64 {
    extent * 2e-6 * 4f64.powi(k as i32 - 1)
}

/// The layer of the separator between two polylines.
const SEPARATOR: u16 = 0xFFFF;
/// The largest layer id (the one after it is "always visible").
const MAX_LAYER: u16 = 0xFFFE;

/// The CPU side of a built scene: where each primitive's geometry is.
pub struct GpuIndex {
    /// Identifies the buffers this goes with.
    pub version: u64,
    /// The drawing point the buffers' coordinates are relative to.
    pub origin: [f64; 2],
    /// Per primitive (and one more): start in the fill index buffer.
    pub fill_off: Vec<u32>,
    /// The line buffers are in tile order: primitives sorted by (tile, index).
    pub order: Vec<u32>,
    /// Tile `t` is `order[tile_start[t]..tile_start[t + 1]]`.
    pub tile_start: Vec<u32>,
    /// Bounds of the primitives of each tile.
    pub tile_bbox: Vec<[f64; 4]>,
    /// Per level, per position in `order` (and one more): start in that
    /// level's line point buffer.
    pub line_pos: Vec<Vec<u32>>,
    /// Tolerance of each level (index 0 unused), in drawing units.
    pub tols: [f64; LEVELS],
    /// Bounds of each run of [`BLOCK`] primitives that the GPU draws (empty
    /// ones are inverted), for culling whole runs.
    pub block_bbox: Vec<[f64; 4]>,
    /// Primitives the GPU does not draw (dashed lines, pattern hatches,
    /// points, rays), ascending.
    pub exceptions: Vec<u32>,
    /// Text primitives, ascending.
    pub text: Vec<u32>,
    /// The points are lifted to the drawing (see [`Lifted`]): the boxes to
    /// cull by are `block_box3` and `tile_box3` seen through the view.
    pub lifted: bool,
    /// Lifted: the 3D boxes (min xyz, max xyz, relative to the scene's
    /// centre) of the blocks and the tiles.
    pub block_box3: Vec<[f64; 6]>,
    /// The 3D boxes (min xyz, max xyz, relative to the scene's centre) of each tile.
    pub tile_box3: Vec<[f64; 6]>,
    /// How much longer than in the buffers a length can be on screen (the
    /// lifted shapes were simplified in the recorded view), for the level.
    pub stretch: f64,
    /// Which detail levels have buffers: a lean build leaves out a level that
    /// is hardly smaller than the one before it.
    pub built: [bool; LEVELS],
}

/// Flat shapes to upload lifted to the drawing: those of `template`, around
/// the 3D scene's `centre`.
pub struct Lifted<'a> {
    /// The recorded flat shapes.
    pub template: &'a Template,
    /// The 3D scene's centre, in drawing coordinates.
    pub centre: [f64; 3],
}

/// Where a primitive's points go in the buffers: relative to the origin, or
/// lifted to the drawing relative to the scene's centre.
#[derive(Clone, Copy)]
struct Place {
    origin: [f64; 2],
    lift: Option<(Lift, [f64; 3])>,
}

impl Place {
    fn new(origin: [f64; 2], lifted: Option<&Lifted>, i: usize) -> Place {
        Place {
            origin,
            lift: lifted.and_then(|l| Some((*l.template.lift_of(i)?, l.centre))),
        }
    }

    /// The position and `z` of point `q`.
    fn at(&self, q: [f64; 2]) -> ([f32; 2], f32) {
        match &self.lift {
            Some((l, c)) => {
                let w = l.at(q);
                (
                    [(w[0] - c[0]) as f32, (w[1] - c[1]) as f32],
                    (w[2] - c[2]) as f32,
                )
            }
            None => (rel(q, self.origin), 0.0),
        }
    }

    /// The 3D box of a 2D box (relative to the centre), lifted.
    fn box3(&self, b: [f64; 4]) -> Option<[f64; 6]> {
        let (l, c) = self.lift.as_ref()?;
        let mut r = [f64::MAX, f64::MAX, f64::MAX, f64::MIN, f64::MIN, f64::MIN];
        for q in [[b[0], b[1]], [b[2], b[1]], [b[0], b[3]], [b[2], b[3]]] {
            let w = l.at(q);
            for k in 0..3 {
                r[k] = r[k].min(w[k] - c[k]);
                r[k + 3] = r[k + 3].max(w[k] - c[k]);
            }
        }
        Some(r)
    }
}

/// A 3D box (relative to the centre) seen through the view `rot`, the centre
/// landing at `k`. Unbounded: everything; empty (inverted): nothing.
fn view_box(b: &[f64; 6], rot: &[[f64; 3]; 3], k: [f64; 3]) -> [f64; 4] {
    if !b.iter().all(|v| v.is_finite()) || b[0] <= f64::MIN || b[3] >= f64::MAX {
        return [f64::MIN, f64::MIN, f64::MAX, f64::MAX];
    }
    if b[0] > b[3] {
        return [f64::MAX, f64::MAX, f64::MIN, f64::MIN];
    }
    let mut r = [f64::MAX, f64::MAX, f64::MIN, f64::MIN];
    for c in 0..8usize {
        let p: [f64; 3] = std::array::from_fn(|i| if c >> i & 1 == 0 { b[i] } else { b[i + 3] });
        let x = (0..3).map(|i| rot[0][i] * p[i]).sum::<f64>() + k[0];
        let y = (0..3).map(|i| rot[1][i] * p[i]).sum::<f64>() + k[1];
        r = [r[0].min(x), r[1].min(y), r[2].max(x), r[3].max(y)];
    }
    r
}

const EMPTY3: [f64; 6] = [f64::MAX, f64::MAX, f64::MAX, f64::MIN, f64::MIN, f64::MIN];

fn grow3(a: &mut [f64; 6], b: &[f64; 6]) {
    for k in 0..3 {
        a[k] = a[k].min(b[k]);
        a[k + 3] = a[k + 3].max(b[k + 3]);
    }
}

/// The buffers, until they are uploaded.
pub struct GpuData {
    version: u64,
    fill_verts: Vec<Vtx>,
    fill_idx: Vec<u32>,
    line_pts: Vec<Vec<Vtx>>,
}

/// Primitives per culling block.
pub const BLOCK: usize = 1024;

impl GpuIndex {
    /// The line points of primitives `from..to` in the tiles that touch
    /// `view`, as ranges of level `level`'s buffer (adjacent ones joined).
    /// `tiles` are the tiles' boxes in the view (see [`GpuIndex::boxes`]).
    pub fn line_ranges(
        &self,
        level: usize,
        from: usize,
        to: usize,
        view: [f64; 4],
        tiles: &[[f64; 4]],
    ) -> Vec<Range<u32>> {
        let pos = &self.line_pos[level];
        let mut out: Vec<Range<u32>> = Vec::new();
        for (t, &bb) in tiles.iter().enumerate() {
            if bb[2] < view[0] || bb[0] > view[2] || bb[3] < view[1] || bb[1] > view[3] {
                continue;
            }
            let (ts, te) = (self.tile_start[t] as usize, self.tile_start[t + 1] as usize);
            let ids = &self.order[ts..te];
            let a = ts + ids.partition_point(|&i| (i as usize) < from);
            let b = ts + ids.partition_point(|&i| (i as usize) < to);
            if a >= b || pos[a] >= pos[b] {
                continue;
            }
            let r = pos[a]..pos[b];
            match out.last_mut() {
                Some(last) if last.end == r.start => last.end = r.end,
                _ => out.push(r),
            }
        }
        out
    }

    /// The parts of primitives `from..to` whose blocks touch `view`
    /// (`[min_x, min_y, max_x, max_y]`), as primitive ranges, adjacent ones
    /// joined. At most a few dozen: past that the gaps are drawn too.
    /// `blocks` are the blocks' boxes in the view (see [`GpuIndex::boxes`]).
    pub fn visible_runs(
        &self,
        from: usize,
        to: usize,
        view: [f64; 4],
        blocks: &[[f64; 4]],
    ) -> Vec<Range<usize>> {
        let mut runs: Vec<Range<usize>> = Vec::new();
        if from >= to {
            return runs;
        }
        let last = (to - 1) / BLOCK;
        for (b, bb) in blocks.iter().enumerate().take(last + 1).skip(from / BLOCK) {
            if bb[2] < view[0] || bb[0] > view[2] || bb[3] < view[1] || bb[1] > view[3] {
                continue;
            }
            let r = (b * BLOCK).max(from)..((b + 1) * BLOCK).min(to);
            match runs.last_mut() {
                Some(last) if last.end == r.start => last.end = r.end,
                _ => runs.push(r),
            }
        }
        if runs.len() > 48 {
            let (a, z) = (runs[0].start, runs[runs.len() - 1].end);
            runs.clear();
            runs.push(a..z);
        }
        runs
    }

    /// The coarsest level whose error is under `px` pixels at `scale`.
    pub fn level_for(&self, scale: f64, px: f64) -> usize {
        (1..LEVELS)
            .rev()
            .find(|&k| self.built[k] && self.tols[k] * self.stretch * scale <= px)
            .unwrap_or(0)
    }

    /// The boxes of the blocks and of the tiles in the view: lifted, the 3D
    /// ones seen through `rot` with the scene's centre at `k` (see
    /// `WorldView`); otherwise as they are.
    pub fn boxes(&self, view: Option<(&[[f64; 3]; 3], [f64; 3])>) -> (BoxList<'_>, BoxList<'_>) {
        use std::borrow::Cow;
        match view {
            Some((rot, k)) if self.lifted => (
                Cow::Owned(
                    self.block_box3
                        .iter()
                        .map(|b| view_box(b, rot, k))
                        .collect(),
                ),
                Cow::Owned(self.tile_box3.iter().map(|b| view_box(b, rot, k)).collect()),
            ),
            _ => (
                Cow::Borrowed(&self.block_bbox[..]),
                Cow::Borrowed(&self.tile_bbox[..]),
            ),
        }
    }
}

#[derive(Default)]
struct Chunk {
    fv: Vec<Vtx>,
    fi: Vec<u32>,
    lp: [Vec<Vtx>; LEVELS],
    /// Levels not to make (see `build_with`).
    skip: [bool; LEVELS],
    fill_counts: Vec<u32>,
    line_counts: Vec<[u32; LEVELS]>,
    exceptions: Vec<u32>,
    text: Vec<u32>,
}

/// Build the buffers for `prims`. `color(rgb, fill)` maps a drawing colour to
/// the screen colour; `version` identifies the result. With `lifted`, `prims`
/// are its template's, and are uploaded lifted to the drawing.
pub fn build(
    prims: &[Prim],
    n_layers: usize,
    version: u64,
    extent_hint: Option<f64>,
    tris: (usize, &[f32]),
    lifted: Option<&Lifted>,
    color: &(dyn Fn(u32, bool) -> [u8; 4] + Sync),
) -> (GpuIndex, GpuData) {
    build_with(
        prims,
        n_layers,
        version,
        extent_hint,
        tris,
        lifted,
        color,
        false,
    )
}

/// [`build`] for a device with little memory: the chunks are merged as they
/// are made, not all at once, and a detail level that keeps over 90% of the
/// points of the last one kept is left out (decided from the first
/// batch), as a drawing of short segments has nothing to simplify.
#[allow(clippy::too_many_arguments)]
pub fn build_with(
    prims: &[Prim],
    n_layers: usize,
    version: u64,
    extent_hint: Option<f64>,
    tris: (usize, &[f32]),
    lifted: Option<&Lifted>,
    color: &(dyn Fn(u32, bool) -> [u8; 4] + Sync),
    lean: bool,
) -> (GpuIndex, GpuData) {
    let (tri_start, tri_z) = tris;
    // The origin: the middle of everything that is not unbounded.
    let mut b = [f64::MAX, f64::MAX, f64::MIN, f64::MIN];
    for p in prims {
        if matches!(p.shape, Shape::Ray { .. } | Shape::Text(_)) {
            continue;
        }
        if p.bbox.iter().all(|v| v.is_finite()) {
            b[0] = b[0].min(p.bbox[0]);
            b[1] = b[1].min(p.bbox[1]);
            b[2] = b[2].max(p.bbox[2]);
            b[3] = b[3].max(p.bbox[3]);
        }
    }
    let origin = if b[0] <= b[2] {
        [(b[0] + b[2]) / 2.0, (b[1] + b[3]) / 2.0]
    } else {
        [0.0, 0.0]
    };
    let extent = extent_hint
        .filter(|e| e.is_finite() && *e > 0.0)
        .unwrap_or((b[2] - b[0]).max(b[3] - b[1]))
        .max(1e-9);
    let mut tols = [0.0; LEVELS];
    for (k, t) in tols.iter_mut().enumerate().skip(1) {
        *t = tolerance(extent, k);
    }
    let layer_id = |l: u32| layer_id(l, n_layers);

    const RUN: usize = 4096;
    // Chunks made at once: with `lean`, only these wait to be merged.
    const BATCH: usize = 48;
    let make = |ci: usize, run: &[Prim], skip: [bool; LEVELS]| -> Chunk {
        let mut c = Chunk {
            skip,
            ..Chunk::default()
        };
        for (k, p) in run.iter().enumerate() {
            let f0 = c.fi.len();
            let l0: [usize; LEVELS] = std::array::from_fn(|i| c.lp[i].len());
            add_prim(
                &mut c,
                (ci * RUN + k) as u32,
                p,
                Place::new(origin, lifted, ci * RUN + k),
                layer_id(p.layer),
                &tols,
                (ci * RUN + k)
                    .checked_sub(tri_start)
                    .and_then(|t| tri_z.get(t * 3..t * 3 + 3)),
                color,
            );
            c.fill_counts.push((c.fi.len() - f0) as u32);
            c.line_counts
                .push(std::array::from_fn(|i| (c.lp[i].len() - l0[i]) as u32));
        }
        c
    };
    let mut data = GpuData {
        version,
        fill_verts: Vec::new(),
        fill_idx: Vec::new(),
        line_pts: (0..LEVELS).map(|_| Vec::new()).collect(),
    };
    let mut index = GpuIndex {
        version,
        origin,
        fill_off: Vec::with_capacity(prims.len() + 1),
        order: Vec::new(),
        tile_start: Vec::new(),
        tile_bbox: Vec::new(),
        line_pos: Vec::new(),
        tols,
        block_bbox: Vec::new(),
        exceptions: Vec::new(),
        text: Vec::new(),
        lifted: lifted.is_some(),
        block_box3: Vec::new(),
        tile_box3: Vec::new(),
        stretch: lifted.map_or(1.0, |l| l.template.stretch()),
        built: [true; LEVELS],
    };
    let mut prim_line_off: Vec<Vec<u32>> = (0..LEVELS)
        .map(|_| Vec::with_capacity(prims.len() + 1))
        .collect();
    // Which levels to make: those that cut the points of the last one made
    // by a tenth, judged on a sample of runs spread over the primitives (the
    // sample's own chunks are made again below).
    let mut skip = [false; LEVELS];
    if lean {
        let runs = prims.len().div_ceil(RUN);
        let step = (runs / 8).max(1);
        let mut nl = [0usize; LEVELS];
        for ci in (0..runs).step_by(step) {
            let c = make(
                ci,
                &prims[ci * RUN..((ci + 1) * RUN).min(prims.len())],
                skip,
            );
            for k in 0..LEVELS {
                nl[k] += c.lp[k].len();
            }
        }
        let mut last = nl[0];
        for k in 1..LEVELS {
            if nl[k] as f64 * 10.0 < last as f64 * 9.0 {
                last = nl[k];
            } else {
                skip[k] = true;
            }
        }
        for k in 0..LEVELS {
            index.built[k] = !skip[k];
        }
    }
    let batch_len = if lean {
        RUN * BATCH
    } else {
        prims.len().max(1)
    };
    for (bi, batch) in prims.chunks(batch_len).enumerate() {
        let chunks: Vec<Chunk> = batch
            .par_chunks(RUN)
            .enumerate()
            .map(|(ci, run)| make(bi * (batch_len / RUN) + ci, run, skip))
            .collect();
        let nv: usize = chunks.iter().map(|c| c.fv.len()).sum();
        let ni: usize = chunks.iter().map(|c| c.fi.len()).sum();
        let nl: [usize; LEVELS] =
            std::array::from_fn(|i| chunks.iter().map(|c| c.lp[i].len()).sum());
        if bi == 0 {
            // Room for all the batches, judged by the first.
            let more = prims.len().div_ceil(batch.len().max(1)).max(1);
            let room = |n: usize| if more > 1 { n * more + n / 8 } else { n };
            data.fill_verts.reserve_exact(room(nv));
            data.fill_idx.reserve_exact(room(ni));
            for k in 0..LEVELS {
                if index.built[k] {
                    data.line_pts[k].reserve_exact(room(nl[k]));
                }
            }
        }
        for c in chunks {
            let base = data.fill_verts.len() as u32;
            let mut f = data.fill_idx.len() as u32;
            let mut l: Vec<u32> = data.line_pts.iter().map(|v| v.len() as u32).collect();
            for (&fc, lc) in c.fill_counts.iter().zip(&c.line_counts) {
                index.fill_off.push(f);
                f += fc;
                for k in 0..LEVELS {
                    if index.built[k] {
                        prim_line_off[k].push(l[k]);
                        l[k] += lc[k];
                    }
                }
            }
            data.fill_verts.extend_from_slice(&c.fv);
            data.fill_idx.extend(c.fi.iter().map(|i| i + base));
            for (k, (dst, src)) in data.line_pts.iter_mut().zip(&c.lp).enumerate() {
                if index.built[k] {
                    dst.extend_from_slice(src);
                }
            }
            index.exceptions.extend_from_slice(&c.exceptions);
            index.text.extend_from_slice(&c.text);
        }
    }
    index.block_bbox = prims
        .chunks(BLOCK)
        .map(|run| {
            let mut b = [f64::MAX, f64::MAX, f64::MIN, f64::MIN];
            for p in run.iter().filter(|p| on_gpu(p)) {
                if p.bbox.iter().all(|v| v.is_finite()) {
                    b[0] = b[0].min(p.bbox[0]);
                    b[1] = b[1].min(p.bbox[1]);
                    b[2] = b[2].max(p.bbox[2]);
                    b[3] = b[3].max(p.bbox[3]);
                }
            }
            b
        })
        .collect();
    // Lifted: each primitive's box in the drawing, for culling in any view.
    let box3: Vec<[f64; 6]> = match lifted {
        Some(_) => prims
            .par_iter()
            .enumerate()
            .map(|(i, p)| {
                if !p.bbox.iter().all(|v| v.is_finite()) {
                    return [f64::MIN, f64::MIN, f64::MIN, f64::MAX, f64::MAX, f64::MAX];
                }
                Place::new(origin, lifted, i).box3(p.bbox).unwrap_or(EMPTY3)
            })
            .collect(),
        None => Vec::new(),
    };
    if !box3.is_empty() {
        index.block_box3 = prims
            .chunks(BLOCK)
            .enumerate()
            .map(|(bi, run)| {
                let mut b = EMPTY3;
                for (k, p) in run.iter().enumerate() {
                    let i = bi * BLOCK + k;
                    if on_gpu(p) && p.bbox.iter().all(|v| v.is_finite()) {
                        grow3(&mut b, &box3[i]);
                    }
                }
                b
            })
            .collect();
    }
    index.fill_off.push(data.fill_idx.len() as u32);
    for (k, (off, pts)) in prim_line_off.iter_mut().zip(&data.line_pts).enumerate() {
        if index.built[k] {
            off.push(pts.len() as u32);
        }
    }
    tile_lines(prims, &box3, &mut index, &mut data, &prim_line_off);
    (index, data)
}

/// A vertex of the shaded view's surfaces, or one line segment of its 3D
/// lines (`pos` to `aux`), in drawing coordinates relative to the scene's
/// centre. 40 bytes.
#[repr(C)]
#[derive(Clone, Copy, Debug, bytemuck::Pod, bytemuck::Zeroable)]
pub struct WVtx {
    /// A surface vertex, or the start of a segment.
    pos: [f32; 3],
    /// The surface normal, or the end of a segment.
    aux: [f32; 3],
    /// The drawing colour (before the light) or the line's colour.
    color: [u8; 4],
    layer: u32,
    /// Indices of the entity (top-level, and the source) in the selection table.
    ent: [u32; 2],
}

/// The buffers of a [`WorldScene`], ready to upload.
pub struct WorldGpu {
    /// Identifies what the buffers hold (scene and colour mode).
    pub version: u64,
    /// Triangles, three vertices each, ordered along a space-filling curve
    /// so that each [`CHUNK`] of them lies in a small box.
    tris: Vec<WVtx>,
    /// Whether any triangle is see-through (it needs a second pass).
    has_glass: bool,
    /// The box (min, max, scene-relative) of each chunk of `tris`.
    chunks: Vec<([f32; 3], [f32; 3])>,
    lines: Vec<WVtx>,
}

/// Triangles per culling chunk.
const CHUNK: usize = 1024;

/// The layer id the shaders look up (see [`build`]): hidden layers and
/// entities without one map to the "always visible" id.
pub fn layer_index(l: u32, n_layers: usize) -> u32 {
    if l == NO_LAYER || l as usize >= n_layers || l >= MAX_LAYER as u32 {
        n_layers.min(MAX_LAYER as usize) as u32
    } else {
        l
    }
}

/// The buffers of a scene's surfaces and lines. `color(rgb, fill)` maps a
/// drawing colour to the screen colour, as for [`build`].
pub fn build_world(
    scene: &WorldScene,
    n_layers: usize,
    version: u64,
    color: &(dyn Fn(u32, bool) -> [u8; 4] + Sync),
) -> WorldGpu {
    let o = scene.centre();
    let rel = move |p: [f64; 3]| -> [f32; 3] { std::array::from_fn(|k| (p[k] - o[k]) as f32) };
    // The triangles' corners are relative to the scene's origin, not to the
    // centre the GPU works from: moved by the difference (`None`: the same).
    let shift: Option<[f64; 3]> = {
        let d: [f64; 3] = std::array::from_fn(|k| scene.origin[k] - o[k]);
        (d != [0.0; 3]).then_some(d)
    };
    let tri_rel = move |p: [f32; 3]| -> [f32; 3] {
        match shift {
            Some(d) => std::array::from_fn(|k| (f64::from(p[k]) + d[k]) as f32),
            None => p,
        }
    };
    // The scene's triangles are already in Morton order of their centres
    // (see `WorldScene`): a chunk of them is a compact box that can be
    // skipped when it is off screen.
    // Inside a chunk the triangles are interleaved (a stride coprime with the
    // chunk size), so that any prefix of the chunk is an even sample of all
    // of it. Nothing draws a prefix today (a sample leaves holes that show,
    // so a chunk is only worth drawing whole); the order is kept so a true
    // LOD that replaces triangles, not one that skips them, can pick an even
    // subset cheaply.
    let n_tris = scene.tris.len();
    let order: Vec<u32> = (0..n_tris.div_ceil(CHUNK))
        .flat_map(|c| {
            let base = c * CHUNK;
            let len = (n_tris - base).min(CHUNK);
            (0..CHUNK)
                .map(|j| (j * 389) % CHUNK)
                .filter(move |&i| i < len)
                .map(move |i| (base + i) as u32)
        })
        .collect();
    // Filled in place: collecting from a flat_map holds the pieces and the
    // joined list at once, which for a big model is gigabytes twice.
    let mut tris: Vec<WVtx> = vec![bytemuck::Zeroable::zeroed(); order.len() * 3];
    tris.par_chunks_mut(3)
        .zip(order.par_iter())
        .for_each(|(out, &i)| {
            let t = &scene.tris[i as usize];
            let mut col = color(t.rgb(), true);
            col[3] = t.alpha();
            let layer = layer_index(t.layer, n_layers);
            let normals = t.normals();
            for (k, v) in out.iter_mut().enumerate() {
                *v = WVtx {
                    pos: tri_rel(t.p[k]),
                    aux: normals[k],
                    color: col,
                    layer,
                    ent: t.ent,
                };
            }
        });
    let chunks: Vec<([f32; 3], [f32; 3])> = tris
        .par_chunks(CHUNK * 3)
        .map(|c| {
            let (mut mn, mut mx) = ([f32::MAX; 3], [f32::MIN; 3]);
            for v in c {
                for k in 0..3 {
                    mn[k] = mn[k].min(v.pos[k]);
                    mx[k] = mx[k].max(v.pos[k]);
                }
            }
            (mn, mx)
        })
        .collect();
    let lines: Vec<WVtx> = scene
        .lines
        .par_iter()
        .flat_map_iter(|l| {
            let mk = |(a, b): ([f64; 3], [f64; 3])| WVtx {
                pos: rel(a),
                aux: rel(b),
                color: color(l.color, false),
                layer: layer_index(l.layer, n_layers),
                ent: l.ent,
            };
            match dash_segments(l) {
                Some(segs) => segs.into_iter().map(mk).collect::<Vec<_>>(),
                None => vec![mk((l.a, l.b))],
            }
        })
        .collect();
    let has_glass = scene.tris.iter().any(|t| t.alpha() < 255);
    WorldGpu {
        version,
        has_glass,
        tris,
        chunks,
        lines,
    }
}

/// Dash segments per world line, before drawing a line solid instead.
const MAX_DASH_SEGMENTS: usize = 8192;

/// A dashed world line as the dash sub-segments the GPU draws in its place:
/// the pattern's dashes and gaps, scaled into drawing units and laid along
/// the line from `phase` (where the polyline's earlier segments left it). A
/// gap contributes nothing. `None` to draw the whole line solid: the pattern
/// is so dense no dash would show at a useful zoom anyway (the plan's prim
/// for the same entity draws solid past its dash limit too).
fn dash_segments(l: &WorldLine) -> Option<Vec<([f64; 3], [f64; 3])>> {
    let (pat, k) = l.dashing.as_ref()?;
    let mut lens: Vec<f64> = pat.dashes.iter().map(|&d| (d * k).abs()).collect();
    // A zero (a dot, or the filler between doubled gaps) still moves the
    // walk along: a hairline the plan would show as a dot.
    for len in &mut lens {
        *len = len.max(1e-6);
    }
    let total: f64 = lens.iter().sum();
    let d = [l.b[0] - l.a[0], l.b[1] - l.a[1], l.b[2] - l.a[2]];
    let path = d[0].hypot(d[1]).hypot(d[2]);
    if path == 0.0
        || !(total.is_finite() && total > 0.0 && path.is_finite())
        || path / total * lens.len() as f64 > MAX_DASH_SEGMENTS as f64
    {
        return None;
    }
    let at = |t: f64| {
        [
            l.a[0] + d[0] / path * t,
            l.a[1] + d[1] / path * t,
            l.a[2] + d[2] / path * t,
        ]
    };
    // Start `phase` drawing units into the pattern.
    let mut idx = 0usize;
    let mut ph = l.phase.rem_euclid(total);
    while ph >= lens[idx] {
        ph -= lens[idx];
        idx = (idx + 1) % lens.len();
    }
    let mut left = lens[idx] - ph;
    let mut on = pat.dashes[idx] >= 0.0;
    let mut t = 0.0;
    let mut segs: Vec<([f64; 3], [f64; 3])> = Vec::new();
    while t < path && segs.len() <= MAX_DASH_SEGMENTS {
        let step = left.min(path - t);
        if on {
            segs.push((at(t), at(t + step)));
        }
        t += step;
        idx = (idx + 1) % lens.len();
        left = lens[idx];
        on = pat.dashes[idx] >= 0.0;
    }
    if segs.is_empty() || segs.len() > MAX_DASH_SEGMENTS {
        None
    } else {
        Some(segs)
    }
}

/// Tiles per side of the grid the line buffers are sorted by.
const TILES: usize = 16;

/// Reorder the line buffers into tiles, so that what is off screen can be
/// skipped. Inside a tile, primitives stay in drawing order.
/// `box3`: lifted, each primitive's box in the drawing (else empty).
fn tile_lines(
    prims: &[Prim],
    box3: &[[f64; 6]],
    index: &mut GpuIndex,
    data: &mut GpuData,
    prim_off: &[Vec<u32>],
) {
    let n = prims.len();
    // Which primitives have line geometry, and where they are.
    let has_line = |i: usize| prim_off[0][i + 1] > prim_off[0][i];
    let mut b = [f64::MAX, f64::MAX, f64::MIN, f64::MIN];
    for (i, p) in prims.iter().enumerate() {
        if has_line(i) && p.bbox.iter().all(|v| v.is_finite()) {
            b[0] = b[0].min(p.bbox[0]);
            b[1] = b[1].min(p.bbox[1]);
            b[2] = b[2].max(p.bbox[2]);
            b[3] = b[3].max(p.bbox[3]);
        }
    }
    let (w, h) = ((b[2] - b[0]).max(1e-12), (b[3] - b[1]).max(1e-12));
    let tile_of = |p: &Prim| -> usize {
        if !p.bbox.iter().all(|v| v.is_finite()) || b[0] > b[2] {
            return 0;
        }
        let cx = (((p.bbox[0] + p.bbox[2]) / 2.0 - b[0]) / w * TILES as f64) as usize;
        let cy = (((p.bbox[1] + p.bbox[3]) / 2.0 - b[1]) / h * TILES as f64) as usize;
        cy.min(TILES - 1) * TILES + cx.min(TILES - 1)
    };
    let tiles = TILES * TILES;
    let mut count = vec![0u32; tiles + 1];
    let mut tid = Vec::with_capacity(n);
    for (i, p) in prims.iter().enumerate() {
        let t = if has_line(i) { tile_of(p) } else { usize::MAX };
        tid.push(t);
        if t != usize::MAX {
            count[t + 1] += 1;
        }
    }
    for t in 0..tiles {
        count[t + 1] += count[t];
    }
    let total = count[tiles] as usize;
    let mut order = vec![0u32; total];
    let mut next = count.clone();
    let mut tile_bbox = vec![[f64::MAX, f64::MAX, f64::MIN, f64::MIN]; tiles];
    let mut tile_box3 = vec![EMPTY3; if box3.is_empty() { 0 } else { tiles }];
    for (i, p) in prims.iter().enumerate() {
        let t = tid[i];
        if t == usize::MAX {
            continue;
        }
        order[next[t] as usize] = i as u32;
        next[t] += 1;
        if let Some(b) = box3.get(i) {
            grow3(&mut tile_box3[t], b);
        }
        if p.bbox.iter().all(|v| v.is_finite()) {
            let tb = &mut tile_bbox[t];
            tb[0] = tb[0].min(p.bbox[0]);
            tb[1] = tb[1].min(p.bbox[1]);
            tb[2] = tb[2].max(p.bbox[2]);
            tb[3] = tb[3].max(p.bbox[3]);
        } else {
            // Unbounded: always drawn.
            tile_bbox[t] = [f64::MIN, f64::MIN, f64::MAX, f64::MAX];
        }
    }
    let mut line_pos = Vec::with_capacity(LEVELS);
    for (k, old) in std::mem::take(&mut data.line_pts).into_iter().enumerate() {
        if !index.built[k] {
            line_pos.push(Vec::new());
            data.line_pts.push(Vec::new());
            continue;
        }
        let mut new = Vec::with_capacity(old.len());
        let mut pos = Vec::with_capacity(total + 1);
        for &i in &order {
            pos.push(new.len() as u32);
            let (a, z) = (
                prim_off[k][i as usize] as usize,
                prim_off[k][i as usize + 1] as usize,
            );
            new.extend_from_slice(&old[a..z]);
        }
        pos.push(new.len() as u32);
        line_pos.push(pos);
        data.line_pts.push(new);
    }
    index.order = order;
    index.tile_start = count;
    index.tile_bbox = tile_bbox;
    index.tile_box3 = tile_box3;
    index.line_pos = line_pos;
}

/// Whether the GPU draws this primitive (see `add_prim`).
/// The layer texel of drawing layer `l` (past the last: the "always" one).
fn layer_id(l: u32, n_layers: usize) -> u16 {
    if l == NO_LAYER || l as usize >= n_layers || l >= MAX_LAYER as u32 {
        n_layers.min(MAX_LAYER as usize) as u16
    } else {
        l as u16
    }
}

/// The selection, as the GPU draws it over the drawing.
pub struct GpuSelection {
    /// Fill buffer ranges of the selected polygons (opaque) and solid
    /// hatches (half covering), adjacent ones joined.
    pub fills: Vec<Range<u32>>,
    /// Fill buffer ranges of the selected solid hatches.
    pub hatches: Vec<Range<u32>>,
}

/// The selection's outlines, until they are uploaded.
pub struct SelData {
    version: u64,
    line_pts: Vec<Vec<Vtx>>,
}

/// The selection over the bulk of the drawing: of the primitives `ids`
/// (ascending) that the GPU draws, the fill ranges to draw again in the
/// selection colour, and the outlines (polylines, polygon edges, hatch
/// boundaries) as line buffers at every level, in `color`. Made once per
/// selection, so a selected block of thousands of entities is not
/// tessellated again every frame the view moves.
pub fn build_selection(
    prims: &[Prim],
    ids: &[u32],
    index: &GpuIndex,
    n_layers: usize,
    version: u64,
    color: [u8; 4],
    lifted: Option<&Lifted>,
) -> (GpuSelection, SelData) {
    let mut sel = GpuSelection {
        fills: Vec::new(),
        hatches: Vec::new(),
    };
    let join = |out: &mut Vec<Range<u32>>, r: Range<u32>| {
        if r.end <= r.start {
            return;
        }
        match out.last_mut() {
            Some(last) if last.end == r.start => last.end = r.end,
            _ => out.push(r),
        }
    };
    for &i in ids {
        let i = i as usize;
        let (Some(p), Some(&a), Some(&b)) = (
            prims.get(i),
            index.fill_off.get(i),
            index.fill_off.get(i + 1),
        ) else {
            continue;
        };
        match &p.shape {
            Shape::Fill(_) => join(&mut sel.fills, a..b),
            Shape::Hatch(h) if h.solid => join(&mut sel.hatches, a..b),
            _ => {}
        }
    }
    let (origin, tols) = (index.origin, &index.tols);
    let chunks: Vec<Chunk> = ids
        .par_chunks(1024)
        .map(|run| {
            let mut c = Chunk::default();
            for &i in run {
                let Some(p) = prims.get(i as usize).filter(|p| on_gpu(p)) else {
                    continue;
                };
                let layer = layer_id(p.layer, n_layers);
                let place = Place::new(origin, lifted, i as usize);
                let vtx = |q: [f64; 2]| {
                    let (pos, z) = place.at(q);
                    Vtx {
                        pos,
                        color,
                        layer,
                        corner: [0, 0],
                        z,
                    }
                };
                let closed_ring = |ring: &[[f64; 2]]| -> Vec<[f64; 2]> {
                    let mut line: Vec<[f64; 2]> =
                        ring.iter().copied().filter(|&q| finite(q)).collect();
                    if line.len() > 1 {
                        line.push(line[0]);
                    }
                    line
                };
                match &p.shape {
                    Shape::Poly { pts, closed } => {
                        let mut line: Vec<[f64; 2]> =
                            pts.iter().copied().filter(|&q| finite(q)).collect();
                        if *closed && line.len() > 1 {
                            line.push(line[0]);
                        }
                        push_levels(&mut c, line, tols, vtx);
                    }
                    Shape::Fill(pts) => push_levels(&mut c, closed_ring(pts), tols, vtx),
                    Shape::Hatch(h) => {
                        for poly in &h.polys {
                            for ring in std::iter::once(&poly.outer).chain(&poly.holes) {
                                push_levels(&mut c, closed_ring(ring), tols, vtx);
                            }
                        }
                    }
                    _ => {}
                }
            }
            c
        })
        .collect();
    let mut line_pts: Vec<Vec<Vtx>> = (0..LEVELS).map(|_| Vec::new()).collect();
    for c in chunks {
        for (dst, src) in line_pts.iter_mut().zip(c.lp) {
            dst.extend(src);
        }
    }
    (sel, SelData { version, line_pts })
}

fn on_gpu(p: &Prim) -> bool {
    match &p.shape {
        Shape::Poly { .. } => p.dashing.is_none(),
        Shape::Fill(_) => true,
        Shape::Hatch(h) => h.solid,
        _ => false,
    }
}

fn rel(p: [f64; 2], origin: [f64; 2]) -> [f32; 2] {
    [(p[0] - origin[0]) as f32, (p[1] - origin[1]) as f32]
}

fn finite(p: [f64; 2]) -> bool {
    p[0].is_finite() && p[1].is_finite()
}

fn tri_area([a, b, c]: &[[f64; 2]; 3]) -> f64 {
    ((b[0] - a[0]) * (c[1] - a[1]) - (c[0] - a[0]) * (b[1] - a[1])).abs()
}

#[allow(clippy::too_many_arguments)]
fn add_prim(
    c: &mut Chunk,
    index: u32,
    p: &Prim,
    place: Place,
    layer: u16,
    tols: &[f64; LEVELS],
    tri_z: Option<&[f32]>,
    color: &(dyn Fn(u32, bool) -> [u8; 4] + Sync),
) {
    let vtx = |q: [f64; 2], col: [u8; 4]| {
        let (pos, z) = place.at(q);
        Vtx {
            pos,
            color: col,
            layer,
            corner: [0, 0],
            z,
        }
    };
    match &p.shape {
        Shape::Poly { pts, closed } if p.dashing.is_none() => {
            let col = color(p.color, false);
            // A non-finite point ends a line and starts the next.
            for part in pts.split(|&q| !finite(q)) {
                let mut line = part.to_vec();
                if *closed && line.len() > 1 {
                    line.push(line[0]);
                }
                push_levels(c, line, tols, |q| vtx(q, col));
            }
        }
        Shape::Fill(pts) if tri_z.is_some() && pts.len() == 3 => {
            // A triangle of a surface: depth tested, with no outline.
            let z = tri_z.unwrap_or(&[0.0; 3]);
            if !pts.iter().all(|&q| finite(q)) {
                return;
            }
            let fill = color(p.color, true);
            let base = c.fv.len() as u32;
            for (k, &q) in pts.iter().enumerate() {
                let mut v = vtx(q, fill);
                v.z = z[k];
                c.fv.push(v);
            }
            c.fi.extend_from_slice(&[base, base + 1, base + 2]);
        }
        Shape::Fill(pts) => {
            let pts: Vec<[f64; 2]> = pts.iter().copied().filter(|&q| finite(q)).collect();
            if pts.len() < 2 {
                return;
            }
            let fill = color(p.color, true);
            let base = c.fv.len() as u32;
            for &q in &pts {
                c.fv.push(vtx(q, fill));
            }
            for k in 1..pts.len().saturating_sub(1) as u32 {
                c.fi.extend_from_slice(&[base, base + k, base + k + 1]);
            }
            // The outline keeps a fill too thin to cover a pixel visible.
            let mut line = pts.clone();
            line.push(pts[0]);
            push_levels(c, line, tols, |q| vtx(q, fill));
        }
        Shape::Hatch(h) if h.solid => {
            let grad = h.gradient.and_then(|(c1, c2, a)| {
                let b = h.bounds()?;
                let d = [a.cos(), a.sin()];
                let proj = |p: [f64; 2]| p[0] * d[0] + p[1] * d[1];
                let corners = [[b[0], b[1]], [b[2], b[1]], [b[2], b[3]], [b[0], b[3]]];
                let lo = corners.iter().map(|&q| proj(q)).fold(f64::MAX, f64::min);
                let hi = corners.iter().map(|&q| proj(q)).fold(f64::MIN, f64::max);
                Some((c1, c2, d, lo, hi))
            });
            let flat = color(p.color, true);
            let col_at = |q: [f64; 2]| match grad {
                Some((c1, c2, d, lo, hi)) if hi > lo => {
                    let f = (((q[0] * d[0] + q[1] * d[1]) - lo) / (hi - lo)).clamp(0.0, 1.0);
                    let mix = |s: u32, e: u32, sh: u32| {
                        let (s, e) = (((s >> sh) & 0xFF) as f64, ((e >> sh) & 0xFF) as f64);
                        (s + (e - s) * f).round() as u32
                    };
                    let rgb = (mix(c1, c2, 16) << 16) | (mix(c1, c2, 8) << 8) | mix(c1, c2, 0);
                    color(rgb, true)
                }
                _ => flat,
            };
            // Triangles share their corners: index them.
            let mut seen: HashMap<[u64; 2], u32> = HashMap::with_capacity(h.tris.len() * 2);
            for t in &h.tris {
                if !t.iter().all(|&q| finite(q)) {
                    continue;
                }
                for &q in t {
                    let key = [q[0].to_bits(), q[1].to_bits()];
                    let i = *seen.entry(key).or_insert_with(|| {
                        c.fv.push(vtx(q, col_at(q)));
                        c.fv.len() as u32 - 1
                    });
                    c.fi.push(i);
                }
            }
            // A hatch under a pixel would not be rasterised at all: a
            // small dot quad, covered by the hatch itself when it is larger.
            // It sits in the hatch's largest triangle: the middle of the box
            // can be outside the hatch (a ring, or a text's baseline).
            let largest = h
                .tris
                .iter()
                .filter(|t| t.iter().all(|&q| finite(q)))
                .max_by(|a, b| tri_area(a).total_cmp(&tri_area(b)));
            let mid = match largest {
                Some([a, b, c]) => Some([(a[0] + b[0] + c[0]) / 3.0, (a[1] + b[1] + c[1]) / 3.0]),
                None if p.bbox.iter().all(|v| v.is_finite()) => {
                    Some([(p.bbox[0] + p.bbox[2]) / 2.0, (p.bbox[1] + p.bbox[3]) / 2.0])
                }
                None => None,
            };
            if grad.is_none()
                && let Some(mid) = mid
            {
                let b = c.fv.len() as u32;
                for corner in [[-1i8, -1i8], [1, -1], [1, 1], [-1, 1]] {
                    let mut v = vtx(mid, flat);
                    v.corner = corner;
                    c.fv.push(v);
                }
                c.fi.extend_from_slice(&[b, b + 1, b + 2, b, b + 2, b + 3]);
            }
        }
        Shape::Text(_) => c.text.push(index),
        _ => c.exceptions.push(index),
    }
}

/// Append a polyline to every level of the line buffers, each simplified
/// from the one before.
fn push_levels(
    c: &mut Chunk,
    line: Vec<[f64; 2]>,
    tols: &[f64; LEVELS],
    vtx: impl Fn([f64; 2]) -> Vtx,
) {
    if line.is_empty() {
        return;
    }
    let mut cur = line;
    let skip = c.skip;
    for (k, lp) in c.lp.iter_mut().enumerate() {
        if k > 0 {
            cur = simplify(&cur, tols[k]);
        }
        if !skip[k] {
            lp.extend(cur.iter().map(|&q| vtx(q)));
            lp.push(separator());
        }
    }
}

/// Douglas-Peucker: the points of `pts` that keep every other within `tol`
/// of the simplified path. The ends always stay.
fn simplify(pts: &[[f64; 2]], tol: f64) -> Vec<[f64; 2]> {
    let n = pts.len();
    if n <= 2 {
        return pts.to_vec();
    }
    let mut keep = vec![false; n];
    keep[0] = true;
    keep[n - 1] = true;
    let mut stack = vec![(0usize, n - 1)];
    while let Some((a, b)) = stack.pop() {
        if b <= a + 1 {
            continue;
        }
        let (p, q) = (pts[a], pts[b]);
        let (dx, dy) = (q[0] - p[0], q[1] - p[1]);
        let len = dx.hypot(dy);
        let (mut far, mut at) = (0.0, a);
        for (i, r) in pts.iter().enumerate().take(b).skip(a + 1) {
            let d = if len > 1e-300 {
                ((r[0] - p[0]) * dy - (r[1] - p[1]) * dx).abs() / len
            } else {
                (r[0] - p[0]).hypot(r[1] - p[1])
            };
            if d > far {
                far = d;
                at = i;
            }
        }
        if far > tol {
            keep[at] = true;
            stack.push((a, at));
            stack.push((at, b));
        }
    }
    pts.iter()
        .zip(keep)
        .filter(|&(_, k)| k)
        .map(|(&p, _)| p)
        .collect()
}

fn separator() -> Vtx {
    Vtx {
        pos: [0.0, 0.0],
        color: [0; 4],
        layer: SEPARATOR,
        corner: [0, 0],
        z: 0.0,
    }
}

// ---------------------------------------------------------------------------
// GL

const FILL_VS: &str = r#"#version 330 core
layout(location = 0) in vec2 a_pos;
layout(location = 1) in vec4 a_color;
layout(location = 2) in uint a_layer;
layout(location = 3) in vec2 a_corner;
layout(location = 5) in float a_z;
uniform vec2 u_center;
uniform float u_scale;
uniform vec2 u_half;
uniform float u_ppp;
uniform sampler2D u_layers;
// When its alpha is not 0: the colour of everything drawn (the selection).
uniform vec4 u_tint;
// Lifted points (see `Lifted`): turned by the view, as the surfaces are.
uniform float u_lift;
uniform mat3 u_rot;
uniform vec3 u_off;
out vec4 v_color;
void main() {
    int l = int(a_layer);
    if (texelFetch(u_layers, ivec2(l & 1023, l >> 10), 0).r < 0.5) {
        gl_Position = vec4(2.0, 2.0, 2.0, 1.0);
        v_color = vec4(0.0);
        return;
    }
    bool lift = u_lift > 0.5;
    vec2 p = lift ? (u_rot * vec3(a_pos, a_z) + u_off).xy : (u_rot * vec3(a_pos - u_center, 0.0)).xy;
    vec2 px = p * u_scale + a_corner * (0.7 * u_ppp);
    gl_Position = vec4(px / u_half, lift ? 0.0 : a_z, 1.0);
    v_color = u_tint.a > 0.0 ? u_tint : a_color;
}
"#;

const LINE_VS: &str = r#"#version 330 core
layout(location = 0) in vec2 a_pos0;
layout(location = 1) in vec4 a_color;
layout(location = 2) in uint a_layer0;
layout(location = 3) in vec2 a_pos1;
layout(location = 4) in uint a_layer1;
layout(location = 5) in float a_z0;
layout(location = 6) in float a_z1;
uniform vec2 u_center;
uniform float u_scale;
uniform vec2 u_half;
uniform float u_ppp;
uniform sampler2D u_layers;
// Half the quad's width, in points.
uniform float u_width;
uniform float u_lift;
uniform mat3 u_rot;
uniform vec3 u_off;
out vec4 v_color;
out float v_d;
// A quad (triangle strip) per segment: across it the coverage falls
// linearly from 1 on the line to 0 one point away, as the feathered
// hairlines of the egui path do (wider lines: see `LINE_FS`).
void main() {
    int l = int(a_layer0);
    if (a_layer0 == 65535u || a_layer1 == 65535u
        || texelFetch(u_layers, ivec2(l & 1023, l >> 10), 0).r < 0.5) {
        gl_Position = vec4(2.0, 2.0, 2.0, 1.0);
        v_color = vec4(0.0);
        v_d = 0.0;
        return;
    }
    bool lift = u_lift > 0.5;
    vec2 pa = (lift ? (u_rot * vec3(a_pos0, a_z0) + u_off).xy : (u_rot * vec3(a_pos0 - u_center, 0.0)).xy) * u_scale;
    vec2 pb = (lift ? (u_rot * vec3(a_pos1, a_z1) + u_off).xy : (u_rot * vec3(a_pos1 - u_center, 0.0)).xy) * u_scale;
    vec2 d = pb - pa;
    float len = length(d);
    vec2 dir = len > 1e-6 ? d / len : vec2(1.0, 0.0);
    // A segment under a pixel is drawn as a one pixel dash.
    if (len < 1.0) {
        pb = pa + dir;
    }
    vec2 n = vec2(-dir.y, dir.x);
    float side = float((gl_VertexID & 1) * 2 - 1);
    vec2 p = ((gl_VertexID >> 1) == 0 ? pa : pb) + n * (side * u_width * u_ppp);
    gl_Position = vec4(p / u_half, 0.0, 1.0);
    v_color = a_color;
    v_d = side;
}
"#;

const LINE_FS: &str = r#"#version 330 core
in vec4 v_color;
in float v_d;
// The part of the half width that is fully covered (0 for a hairline).
uniform float u_core;
out vec4 f_color;
void main() {
    f_color = v_color * clamp((1.0 - abs(v_d)) / (1.0 - u_core), 0.0, 1.0);
}
"#;

/// The fragment stages of the shaded view's surfaces and lines: what is beyond
/// the section plane is discarded.
const WORLD_FS: &str = r#"#version 330 core
in vec4 v_color;
in float v_cut;
in vec3 v_n;
in vec3 v_base;
in float v_plain;
uniform float u_metal;
uniform mat3 u_rot;
// 0: solid surfaces only; 1: the see-through ones only.
uniform float u_pass;
out vec4 f_color;
void main() {
    if (v_cut > 0.0) {
        discard;
    }
    if ((v_color.a < 0.999) != (u_pass > 0.5)) {
        discard;
    }
    if (u_metal < 0.5 || v_plain > 0.5) {
        f_color = v_color;
        return;
    }
    // Metal: the normal is interpolated per pixel (smooth across a curved
    // face). Two lights: one that stays with the camera, and a sun fixed in
    // the drawing, so turning the view moves the highlights over the model;
    // the reflected sky / ground / horizon band is the drawing's too (+z up).
    vec3 n = normalize(v_n);
    if (n.z < 0.0) {
        n = -n;
    }
    vec3 Lc = normalize(vec3(-0.37, 0.46, 0.81));
    vec3 Ls = normalize(u_rot * normalize(vec3(0.45, -0.55, 0.70)));
    vec3 V = vec3(0.0, 0.0, 1.0);
    float diff = 0.72 * max(dot(n, Lc), 0.0) + 0.28 * max(dot(n, Ls), 0.0);
    float hc = max(dot(n, normalize(Lc + V)), 0.0);
    float hs = max(dot(n, normalize(Ls + V)), 0.0);
    float spec = 0.50 * pow(hc, 40.0) + 0.18 * pow(hs, 40.0) + 0.04 * pow(hs, 8.0);
    vec3 Rv = reflect(-V, n);
    float up = dot(Rv, u_rot * vec3(0.0, 0.0, 1.0));
    float e = up * 0.5 + 0.5;
    float band = smoothstep(0.42, 0.56, e) * (1.0 - 0.35 * smoothstep(0.80, 1.0, e));
    vec3 env = mix(vec3(0.08, 0.08, 0.10), vec3(0.95, 0.97, 1.0), band);
    float fres = pow(1.0 - n.z, 3.0);
    vec3 c = v_base * (0.16 + 0.52 * diff) + v_base * env * 0.50
           + vec3(spec) * mix(vec3(1.0), v_base, 0.35) + env * fres * 0.18;
    f_color = vec4(min(c, vec3(1.0)), v_color.a);
}
"#;

const WLINE_FS: &str = r#"#version 330 core
in vec4 v_color;
in float v_d;
in float v_cut;
out vec4 f_color;
void main() {
    if (v_cut > 0.0) {
        discard;
    }
    f_color = v_color * (1.0 - abs(v_d));
}
"#;

const FS: &str = r#"#version 330 core
in vec4 v_color;
out vec4 f_color;
void main() {
    f_color = v_color;
}
"#;

/// The snapshot, as a quad scaled by `u_k` and moved by `u_d` (in clip
/// coordinates of the viewport it was taken from).
const SNAP_VS: &str = r#"#version 330 core
uniform float u_k;
uniform vec2 u_d;
out vec2 v_uv;
void main() {
    vec2 c = vec2(float(gl_VertexID & 1), float(gl_VertexID >> 1)) * 2.0 - 1.0;
    v_uv = c * 0.5 + 0.5;
    gl_Position = vec4(c * u_k + u_d, 0.0, 1.0);
}
"#;

const SNAP_FS: &str = r#"#version 330 core
uniform sampler2D u_tex;
in vec2 v_uv;
out vec4 f_color;
void main() {
    f_color = texture(u_tex, v_uv);
}
"#;

/// One picture: a quad from its four corners, as a triangle strip from
/// `gl_VertexID`. The corners are relative to the scene origin, as the fill
/// shader's positions are, and the view is applied the same way.
const PICTURE_VS: &str = r#"#version 330 core
uniform vec2 u_corner[4];
uniform vec2 u_center;
uniform float u_scale;
uniform vec2 u_half;
uniform mat3 u_rot;
uniform sampler2D u_layers;
uniform int u_layer;
uniform vec4 u_uv;
out vec2 v_uv;
const vec2 UV[4] = vec2[4](vec2(0.0, 0.0), vec2(1.0, 0.0), vec2(1.0, 1.0), vec2(0.0, 1.0));
void main() {
    // Strip order: upper-left, lower-left, upper-right, lower-right (the
    // corners are upper-left, upper-right, lower-right, lower-left).
    int k = gl_VertexID == 0 ? 0 : gl_VertexID == 1 ? 3 : gl_VertexID == 2 ? 1 : 2;
    v_uv = mix(u_uv.xy, u_uv.zw, UV[k]);
    if (texelFetch(u_layers, ivec2(u_layer & 1023, u_layer >> 10), 0).r < 0.5) {
        gl_Position = vec4(2.0, 2.0, 2.0, 1.0);
        return;
    }
    vec2 p = (u_rot * vec3(u_corner[k] - u_center, 0.0)).xy;
    gl_Position = vec4(p * u_scale / u_half, 0.0, 1.0);
}
"#;

const PICTURE_FS: &str = r#"#version 330 core
uniform sampler2D u_tex;
uniform float u_alpha;
in vec2 v_uv;
out vec4 f_color;
void main() {
    // The picture's own alpha times the set's opacity (as the CPU path does).
    vec4 c = texture(u_tex, v_uv);
    f_color = vec4(c.rgb, c.a * u_alpha);
}
"#;

/// The shaded view's surfaces: the view is applied here, so turning it costs
/// only new uniforms. Lit as the CPU path lights them; depth tested.
const WORLD_VS: &str = r#"#version 330 core
layout(location = 0) in vec3 a_pos;
layout(location = 1) in vec3 a_normal;
layout(location = 2) in vec4 a_color;
layout(location = 3) in uint a_layer;
layout(location = 4) in uvec2 a_ent;
uniform mat3 u_rot;
uniform vec3 u_off;
uniform vec2 u_depth;
uniform float u_scale;
uniform vec2 u_half;
uniform sampler2D u_layers;
uniform sampler2D u_sel;
uniform vec4 u_clip;
out vec4 v_color;
out float v_cut;
out vec3 v_n;
out vec3 v_base;
out float v_plain;
bool hidden(uint layer) {
    int l = int(layer);
    return texelFetch(u_layers, ivec2(l & 1023, l >> 10), 0).r < 0.5;
}
float selected(uint e) {
    return texelFetch(u_sel, ivec2(int(e & 1023u), int(e >> 10u)), 0).r;
}
void main() {
    vec3 v = u_rot * a_pos + u_off;
    vec3 nv = u_rot * a_normal;
    float l = length(nv);
    float lambert = l > 1e-12 ? abs(dot(nv, vec3(-0.37, 0.46, 0.81))) / l : 0.6;
    float f = 0.30 + 0.70 * lambert;
    vec3 base = a_color.rgb;
    float sel = max(selected(a_ent.x), selected(a_ent.y));
    if (sel > 0.9) {
        base = vec3(1.0, 0.627, 0.0);
    } else if (sel > 0.3) {
        base = mix(base, vec3(0.35, 0.75, 1.0), 0.5);
    }
    v_color = vec4(base * f, a_color.a);
    v_n = nv;
    v_base = base;
    v_plain = (l > 1e-12 && sel < 0.9) ? 0.0 : 1.0;
    // Beyond the section plane (xyz: its normal, w: its offset from the scene's centre).
    v_cut = u_clip.w < 1e29 ? dot(u_clip.xyz, a_pos) - u_clip.w : -1.0;
    float t = clamp((v.z - u_depth.x) / max(u_depth.y, 1e-12), 0.0, 1.0);
    if (hidden(a_layer)) {
        gl_Position = vec4(2.0, 2.0, 2.0, 1.0);
        return;
    }
    // A highlighted surface wins a depth tie with a face it coincides with
    // (two boxes sharing an end plane), which is lit in another colour; less
    // than a 3D line's pull, so a line on it still shows.
    float pull = sel > 0.3 ? 0.000001 : 0.0;
    gl_Position = vec4((v.xy * u_scale) / u_half, 0.99 - 1.98 * t - pull, 1.0);
}
"#;

/// The shaded view's 3D lines: a quad per segment, as the 2D lines are, but
/// between two points of the scene. Pulled slightly toward the viewer so a
/// line on a surface shows.
const WLINE_VS: &str = r#"#version 330 core
layout(location = 0) in vec3 a_pa;
layout(location = 1) in vec3 a_pb;
layout(location = 2) in vec4 a_color;
layout(location = 3) in uint a_layer;
layout(location = 4) in uvec2 a_ent;
uniform mat3 u_rot;
uniform vec3 u_off;
uniform vec2 u_depth;
uniform float u_scale;
uniform vec2 u_half;
uniform float u_ppp;
uniform sampler2D u_layers;
uniform sampler2D u_sel;
uniform vec4 u_clip;
out vec4 v_color;
out float v_d;
out float v_cut;
bool hidden(uint layer) {
    int l = int(layer);
    return texelFetch(u_layers, ivec2(l & 1023, l >> 10), 0).r < 0.5;
}
float selected(uint e) {
    return texelFetch(u_sel, ivec2(int(e & 1023u), int(e >> 10u)), 0).r;
}
void main() {
    vec3 va = u_rot * a_pa + u_off;
    vec3 vb = u_rot * a_pb + u_off;
    vec2 pa = va.xy * u_scale;
    vec2 pb = vb.xy * u_scale;
    vec2 d = pb - pa;
    float len = length(d);
    vec2 dir = len > 1e-6 ? d / len : vec2(1.0, 0.0);
    if (len < 1.0) {
        pb = pa + dir;
    }
    vec2 n = vec2(-dir.y, dir.x);
    float side = float((gl_VertexID & 1) * 2 - 1);
    bool at_b = (gl_VertexID >> 1) != 0;
    vec2 p = (at_b ? pb : pa) + n * (side * u_ppp);
    float z = at_b ? vb.z : va.z;
    float t = clamp((z - u_depth.x) / max(u_depth.y, 1e-12), 0.0, 1.0);
    vec3 col = a_color.rgb;
    float sel = max(selected(a_ent.x), selected(a_ent.y));
    if (sel > 0.9) {
        col = vec3(1.0, 0.627, 0.0);
    } else if (sel > 0.3) {
        col = mix(col, vec3(0.35, 0.75, 1.0), 0.5);
    }
    v_color = vec4(col, 1.0);
    vec3 end = at_b ? a_pb : a_pa;
    v_cut = u_clip.w < 1e29 ? dot(u_clip.xyz, end) - u_clip.w : -1.0;
    v_d = side;
    if (hidden(a_layer)) {
        gl_Position = vec4(2.0, 2.0, 2.0, 1.0);
        v_d = 0.0;
        return;
    }
    // A small push toward the viewer: a line on a surface still shows, one
    // behind it does not. The depth range is the whole drawing's, so the
    // push is kept to a few millionths of it.
    gl_Position = vec4(p / u_half, 0.99 - 1.98 * t - 0.000002, 1.0);
}
"#;

/// A program of the shaded view, with its uniforms.
struct WProgram {
    id: glow::Program,
    rot: Option<glow::UniformLocation>,
    off: Option<glow::UniformLocation>,
    depth: Option<glow::UniformLocation>,
    scale: Option<glow::UniformLocation>,
    half: Option<glow::UniformLocation>,
    ppp: Option<glow::UniformLocation>,
    layers: Option<glow::UniformLocation>,
    sel: Option<glow::UniformLocation>,
    clip: Option<glow::UniformLocation>,
    metal: Option<glow::UniformLocation>,
    pass: Option<glow::UniformLocation>,
}

fn compile_world(gl: &glow::Context, vs: &str, fs: &str) -> Result<WProgram, String> {
    let p = compile(gl, vs, fs)?;
    let u = |n: &str| unsafe { gl.get_uniform_location(p.id, n) };
    Ok(WProgram {
        id: p.id,
        rot: u("u_rot"),
        off: u("u_off"),
        depth: u("u_depth"),
        scale: u("u_scale"),
        half: u("u_half"),
        ppp: u("u_ppp"),
        layers: u("u_layers"),
        sel: u("u_sel"),
        clip: u("u_clip"),
        metal: u("u_metal"),
        pass: u("u_pass"),
    })
}

struct Program {
    id: glow::Program,
    center: Option<glow::UniformLocation>,
    scale: Option<glow::UniformLocation>,
    half: Option<glow::UniformLocation>,
    ppp: Option<glow::UniformLocation>,
    layers: Option<glow::UniformLocation>,
    tint: Option<glow::UniformLocation>,
    width: Option<glow::UniformLocation>,
    core: Option<glow::UniformLocation>,
    lift: Option<glow::UniformLocation>,
    rot: Option<glow::UniformLocation>,
    off: Option<glow::UniformLocation>,
}

struct Resources {
    fill: Program,
    line: Program,
    wtri: WProgram,
    wline: WProgram,
    vao_wtri: glow::VertexArray,
    vao_wline: glow::VertexArray,
    vbo_wtri: glow::Buffer,
    vbo_wline: glow::Buffer,
    sel_tex: glow::Texture,
    wtri_count: i32,
    /// The boxes of the chunks of the surface buffer (see [`WorldGpu`]).
    wtri_chunks: Vec<([f32; 3], [f32; 3])>,
    wtri_glass: bool,
    wline_count: i32,
    world_uploaded: u64,
    sel_gen: u64,
    vao: glow::VertexArray,
    vbo_fill: glow::Buffer,
    ibo_fill: glow::Buffer,
    vbo_line: Vec<glow::Buffer>,
    /// The selection's outlines, per level, and their point counts.
    vbo_sel: Vec<glow::Buffer>,
    sel_counts: [u32; LEVELS],
    sel_uploaded: u64,
    layer_tex: glow::Texture,
    uploaded: u64,
    layer_hash: u64,
    snap: SnapProgram,
    /// An empty vertex array: the snapshot quad comes from `gl_VertexID`.
    vao_snap: glow::VertexArray,
    snap_tex: glow::Texture,
    /// The id of the snapshot in `snap_tex` (0: none yet).
    snap_id: u64,
}

struct SnapProgram {
    id: glow::Program,
    k: Option<glow::UniformLocation>,
    d: Option<glow::UniformLocation>,
    tex: Option<glow::UniformLocation>,
}

struct PictureProgram {
    id: glow::Program,
    corner: Option<glow::UniformLocation>,
    center: Option<glow::UniformLocation>,
    scale: Option<glow::UniformLocation>,
    half: Option<glow::UniformLocation>,
    rot: Option<glow::UniformLocation>,
    layers: Option<glow::UniformLocation>,
    layer: Option<glow::UniformLocation>,
    tex: Option<glow::UniformLocation>,
    uv: Option<glow::UniformLocation>,
    alpha: Option<glow::UniformLocation>,
}

fn compile_pictures(gl: &glow::Context) -> Result<PictureProgram, String> {
    unsafe {
        let id = link(gl, PICTURE_VS, PICTURE_FS)?;
        let u = |n: &str| gl.get_uniform_location(id, n);
        Ok(PictureProgram {
            id,
            corner: u("u_corner"),
            center: u("u_center"),
            scale: u("u_scale"),
            half: u("u_half"),
            rot: u("u_rot"),
            layers: u("u_layers"),
            layer: u("u_layer"),
            tex: u("u_tex"),
            uv: u("u_uv"),
            alpha: u("u_alpha"),
        })
    }
}

/// The pictures drawn over the scene: the set the viewer last gave, and the
/// textures of its pictures once uploaded (one per picture, `None` where the
/// upload failed).
struct PictureSet {
    list: Arc<Vec<Picture>>,
    /// The scene origin the corners are relative to.
    origin: [f64; 2],
    n_layers: usize,
}

/// The shaders are written for GL 3.3 core; ES 3.0 compiles the same code
/// under its own header, with the precisions it wants declared.
fn for_context(gl: &glow::Context, src: &str) -> String {
    if gl.version().is_embedded {
        src.replacen(
            "#version 330 core",
            "#version 300 es\nprecision highp float;\nprecision highp int;\nprecision highp sampler2D;",
            1,
        )
    } else {
        src.to_string()
    }
}

/// A program from a vertex and a fragment shader.
fn link(gl: &glow::Context, vs: &str, fs: &str) -> Result<glow::Program, String> {
    unsafe {
        let program = gl.create_program()?;
        let mut shaders = Vec::new();
        for (kind, src) in [(glow::VERTEX_SHADER, vs), (glow::FRAGMENT_SHADER, fs)] {
            let sh = gl.create_shader(kind)?;
            gl.shader_source(sh, &for_context(gl, src));
            gl.compile_shader(sh);
            if !gl.get_shader_compile_status(sh) {
                return Err(gl.get_shader_info_log(sh));
            }
            gl.attach_shader(program, sh);
            shaders.push(sh);
        }
        gl.link_program(program);
        if !gl.get_program_link_status(program) {
            return Err(gl.get_program_info_log(program));
        }
        for sh in shaders {
            gl.detach_shader(program, sh);
            gl.delete_shader(sh);
        }
        Ok(program)
    }
}

fn compile(gl: &glow::Context, vs: &str, fs: &str) -> Result<Program, String> {
    unsafe {
        let program = link(gl, vs, fs)?;
        let u = |n: &str| gl.get_uniform_location(program, n);
        Ok(Program {
            id: program,
            center: u("u_center"),
            scale: u("u_scale"),
            half: u("u_half"),
            ppp: u("u_ppp"),
            layers: u("u_layers"),
            tint: u("u_tint"),
            width: u("u_width"),
            core: u("u_core"),
            lift: u("u_lift"),
            rot: u("u_rot"),
            off: u("u_off"),
        })
    }
}

/// The GL state of a window, shared by everything that paints into it.
pub struct GlShared {
    inner: Mutex<Inner>,
}

struct Inner {
    pending: Option<GpuData>,
    pending_sel: Option<SelData>,
    pending_world: Option<WorldGpu>,
    res: Option<Resources>,
    layers: Arc<Vec<u8>>,
    layer_hash: u64,
    /// Per entity (see `WVtx::ent`): 1 if selected.
    selection: Arc<Vec<u8>>,
    selection_gen: u64,
    /// The picture pass (`None` if its shaders did not compile).
    pictures_prog: Option<PictureProgram>,
    picture_set: Option<PictureSet>,
    /// One texture per picture of `picture_set` (once `picture_dirty` is
    /// cleared by a paint).
    picture_textures: Vec<PictureTexture<glow::Texture>>,
    picture_dirty: bool,
    /// A map under the scene: its pictures, their textures, and its opacity.
    underlay_set: Option<PictureSet>,
    underlay_textures: Vec<PictureTexture<glow::Texture>>,
    underlay_dirty: bool,
    underlay_alpha: f32,
}

impl GlShared {
    /// Compile the shaders and create the buffers; `None` if this GL cannot
    /// do it (before 3.3, or ES before 3.0), and the caller draws otherwise.
    pub fn new(gl: &glow::Context) -> Option<Arc<GlShared>> {
        let v = gl.version();
        let least = if v.is_embedded { (3, 0) } else { (3, 3) };
        if (v.major, v.minor) < least {
            return None;
        }
        let res = unsafe {
            let fill = compile(gl, FILL_VS, FS).ok()?;
            let line = compile(gl, LINE_VS, LINE_FS).ok()?;
            let vao = gl.create_vertex_array().ok()?;
            let vbo_fill = gl.create_buffer().ok()?;
            let ibo_fill = gl.create_buffer().ok()?;
            let mut vbo_line = Vec::new();
            let mut vbo_sel = Vec::new();
            for _ in 0..LEVELS {
                vbo_line.push(gl.create_buffer().ok()?);
                vbo_sel.push(gl.create_buffer().ok()?);
            }
            let layer_tex = gl.create_texture().ok()?;
            let wtri = compile_world(gl, WORLD_VS, WORLD_FS).ok()?;
            let wline = compile_world(gl, WLINE_VS, WLINE_FS).ok()?;
            let vao_wtri = gl.create_vertex_array().ok()?;
            let vao_wline = gl.create_vertex_array().ok()?;
            let vbo_wtri = gl.create_buffer().ok()?;
            let vbo_wline = gl.create_buffer().ok()?;
            let sel_tex = gl.create_texture().ok()?;
            let snap = compile(gl, SNAP_VS, SNAP_FS).ok()?;
            let snap = SnapProgram {
                id: snap.id,
                k: gl.get_uniform_location(snap.id, "u_k"),
                d: gl.get_uniform_location(snap.id, "u_d"),
                tex: gl.get_uniform_location(snap.id, "u_tex"),
            };
            let vao_snap = gl.create_vertex_array().ok()?;
            let snap_tex = gl.create_texture().ok()?;
            gl.bind_texture(glow::TEXTURE_2D, Some(snap_tex));
            for (k, v) in [
                (glow::TEXTURE_MIN_FILTER, glow::LINEAR),
                (glow::TEXTURE_MAG_FILTER, glow::LINEAR),
                (glow::TEXTURE_WRAP_S, glow::CLAMP_TO_EDGE),
                (glow::TEXTURE_WRAP_T, glow::CLAMP_TO_EDGE),
            ] {
                gl.tex_parameter_i32(glow::TEXTURE_2D, k, v as i32);
            }
            gl.bind_texture(glow::TEXTURE_2D, None);
            Resources {
                fill,
                line,
                wtri,
                wline,
                vao_wtri,
                vao_wline,
                vbo_wtri,
                vbo_wline,
                sel_tex,
                wtri_count: 0,
                wtri_chunks: Vec::new(),
                wtri_glass: false,
                wline_count: 0,
                world_uploaded: u64::MAX,
                sel_gen: u64::MAX,
                vao,
                vbo_fill,
                ibo_fill,
                vbo_line,
                vbo_sel,
                sel_counts: [0; LEVELS],
                sel_uploaded: u64::MAX,
                layer_tex,
                uploaded: u64::MAX,
                layer_hash: u64::MAX,
                snap,
                vao_snap,
                snap_tex,
                snap_id: 0,
            }
        };
        Some(Arc::new(GlShared {
            inner: Mutex::new(Inner {
                pending: None,
                pending_sel: None,
                pending_world: None,
                res: Some(res),
                layers: Arc::new(Vec::new()),
                layer_hash: 0,
                selection: Arc::new(Vec::new()),
                selection_gen: 0,
                pictures_prog: compile_pictures(gl).ok(),
                picture_set: None,
                picture_textures: Vec::new(),
                picture_dirty: false,
                underlay_set: None,
                underlay_textures: Vec::new(),
                underlay_dirty: false,
                underlay_alpha: 1.0,
            }),
        }))
    }

    /// Hand over new buffers; they are uploaded by the next callback.
    pub fn set_data(&self, data: GpuData) {
        if let Ok(mut g) = self.inner.lock() {
            g.pending = Some(data);
        }
    }

    /// The selection's outlines, uploaded by the next callback.
    pub fn set_selection_lines(&self, data: SelData) {
        if let Ok(mut g) = self.inner.lock() {
            g.pending_sel = Some(data);
        }
    }

    /// The shaded view's buffers, uploaded by the next world callback.
    pub fn set_world(&self, data: WorldGpu) {
        if let Ok(mut g) = self.inner.lock() {
            g.pending_world = Some(data);
        }
    }

    /// Which entities are selected (one byte each, by `WVtx::ent`); `generation`
    /// changes with the selection.
    pub fn set_selection(&self, flags: Arc<Vec<u8>>, generation: u64) {
        if let Ok(mut g) = self.inner.lock() {
            g.selection = flags;
            g.selection_gen = generation;
        }
    }

    /// Layer visibility for the next callbacks (one byte a layer, then the
    /// "always" texel).
    pub fn set_layers(&self, visible: Arc<Vec<u8>>, hash: u64) {
        if let Ok(mut g) = self.inner.lock() {
            g.layers = visible;
            g.layer_hash = hash;
        }
    }
}

/// One view of the shaded view's buffers.
#[derive(Clone, Copy)]
pub struct WorldDraw {
    /// The [`WorldGpu::version`] to draw (nothing is drawn if it is not uploaded).
    pub version: u64,
    /// Clear the depth buffer first (the first thing drawn in a frame).
    pub clear: bool,
    /// Draw the surfaces, depth tested (shaded). Otherwise only the lines,
    /// with no hidden-line removal (wireframe).
    pub surfaces: bool,
    /// The view's rotation, column-major (GLSL's `mat3`).
    pub rot: [f32; 9],
    /// The offset (see `WorldView::offset`), drawing units.
    pub off: [f32; 3],
    /// The depth range (`lo`, `span`) of the scene in this view.
    pub depth: [f32; 2],
    /// Pixels per drawing unit, without the pixels-per-point factor.
    pub scale: f32,
    /// The section plane: the normal (xyz) and the offset from the scene's
    /// centre (w); what lies beyond it is cut away. `w` of 1e30: no section.
    pub clip: [f32; 4],
    /// Light surfaces as metal (per-pixel normals, highlights, reflection).
    pub metal: bool,
}

/// What a callback draws. Each holds several ranges, drawn one after the
/// other in a single paint: the viewer paints once per egui shape, and with
/// hundreds of shapes per frame that set-up dominates the frame.
#[derive(Clone)]
pub enum Pass {
    /// Index ranges of the fill buffer.
    Fill(Vec<Range<u32>>),
    /// Index ranges of surface triangles, drawn with the depth buffer (cleared
    /// first when the flag is set).
    Surface(Vec<Range<u32>>, bool),
    /// Point ranges of a level's line buffer (segments between consecutive
    /// ones).
    Line(usize, Vec<Range<u32>>),
    /// Index ranges of the fill buffer, all in one premultiplied colour.
    Tint(Vec<Range<u32>>, [f32; 4]),
    /// The selection's outlines at a level, if those of `version` (see
    /// [`build_selection`]) are uploaded: 2.5 points wide.
    Selection(usize, u64),
}

/// The view, as the shaders need it.
#[derive(Clone, Copy)]
pub struct ViewParams {
    /// The view centre relative to the scene origin, in drawing units.
    pub center: [f32; 2],
    /// Points per drawing unit.
    pub scale: f32,
    /// Lifted buffers: the view's rotation (column-major) and offset (see
    /// [`WorldDraw`]).
    pub lift: Option<([f32; 9], [f32; 3])>,
    /// Not lifted: the view turned this much (radians, counter-clockwise on
    /// the screen) about its centre.
    pub spin: f32,
}

/// Where the drawing goes in the framebuffer, in pixels from its bottom left
/// (GL's convention). The caller has set the GL viewport to it.
#[derive(Clone, Copy, Debug)]
pub struct Viewport {
    /// Left edge, in pixels.
    pub left: i32,
    /// Bottom edge, in pixels.
    pub bottom: i32,
    /// Width, in pixels.
    pub width: i32,
    /// Height, in pixels.
    pub height: i32,
}

impl GlShared {
    /// The shaded view's surfaces and 3D lines, depth tested. `ppp`: pixels
    /// per point.
    pub fn paint_world(&self, gl: &glow::Context, draw: &WorldDraw, vp: Viewport, ppp: f32) {
        let Ok(mut g) = self.inner.lock() else {
            return;
        };
        let Inner {
            pending_world,
            res,
            layers,
            layer_hash,
            selection,
            selection_gen,
            ..
        } = &mut *g;
        let Some(res) = res.as_mut() else {
            return;
        };
        unsafe {
            if let Some(data) = pending_world.take() {
                upload_world(gl, res, &data);
            }
            if res.world_uploaded != draw.version {
                return;
            }
            if res.layer_hash != *layer_hash {
                upload_layers(gl, res, layers);
                res.layer_hash = *layer_hash;
            }
            if res.sel_gen != *selection_gen {
                upload_selection(gl, res, selection);
                res.sel_gen = *selection_gen;
            }
            let half = [vp.width as f32 / 2.0, vp.height as f32 / 2.0];
            draw_world(gl, res, draw, half, ppp);
            // DWGVIEW_GLFINISH=1 (profiling): wait for the GPU here, so the
            // frame time includes it.
            if std::env::var_os("DWGVIEW_GLFINISH").is_some() {
                gl.finish();
            }
        }
    }

    /// Draws a pass of the buffers of `version` (nothing if they are not
    /// uploaded).
    pub fn paint(
        &self,
        gl: &glow::Context,
        version: u64,
        pass: &Pass,
        view: &ViewParams,
        vp: Viewport,
        ppp: f32,
    ) {
        let Ok(mut g) = self.inner.lock() else {
            return;
        };
        let Inner {
            pending,
            pending_sel,
            res,
            layers,
            layer_hash,
            ..
        } = &mut *g;
        let Some(res) = res.as_mut() else {
            return;
        };
        unsafe {
            if let Some(data) = pending.take() {
                upload(gl, res, &data);
            }
            if let Some(data) = pending_sel.take() {
                upload_sel(gl, res, &data);
            }
            if res.uploaded != version {
                return;
            }
            if res.layer_hash != *layer_hash {
                upload_layers(gl, res, layers);
                res.layer_hash = *layer_hash;
            }
            let prog = match pass {
                Pass::Fill(_) | Pass::Surface(..) | Pass::Tint(..) => &res.fill,
                Pass::Line(..) | Pass::Selection(..) => &res.line,
            };
            gl.use_program(Some(prog.id));
            gl.uniform_2_f32(prog.center.as_ref(), view.center[0], view.center[1]);
            gl.uniform_1_f32(prog.scale.as_ref(), view.scale * ppp);
            gl.uniform_2_f32(
                prog.half.as_ref(),
                vp.width as f32 / 2.0,
                vp.height as f32 / 2.0,
            );
            gl.uniform_1_f32(prog.ppp.as_ref(), ppp);
            gl.uniform_1_i32(prog.layers.as_ref(), 1);
            let tint = match pass {
                Pass::Tint(_, c) => *c,
                _ => [0.0; 4],
            };
            gl.uniform_4_f32(prog.tint.as_ref(), tint[0], tint[1], tint[2], tint[3]);
            // 2.5 points wide, the last half point feathered.
            let (width, core) = match pass {
                Pass::Selection(..) => (1.75, 1.25 / 1.75),
                _ => (1.0, 0.0),
            };
            gl.uniform_1_f32(prog.width.as_ref(), width);
            gl.uniform_1_f32(prog.core.as_ref(), core);
            let (lift, rot, off) = match &view.lift {
                Some((r, o)) => (1.0, *r, *o),
                None => {
                    let (s, c) = view.spin.sin_cos();
                    (0.0, [c, s, 0.0, -s, c, 0.0, 0.0, 0.0, 1.0], [0.0; 3])
                }
            };
            gl.uniform_1_f32(prog.lift.as_ref(), lift);
            gl.uniform_matrix_3_f32_slice(prog.rot.as_ref(), false, &rot);
            gl.uniform_3_f32(prog.off.as_ref(), off[0], off[1], off[2]);
            gl.active_texture(glow::TEXTURE1);
            gl.bind_texture(glow::TEXTURE_2D, Some(res.layer_tex));
            gl.bind_vertex_array(Some(res.vao));
            match pass {
                Pass::Fill(rs) | Pass::Tint(rs, _) => {
                    if rs.iter().any(|r| r.end > r.start) {
                        bind_fill(gl, res);
                        for r in rs.iter().filter(|r| r.end > r.start) {
                            gl.draw_elements(
                                glow::TRIANGLES,
                                (r.end - r.start) as i32,
                                glow::UNSIGNED_INT,
                                (r.start as i32) * 4,
                            );
                        }
                    }
                }
                Pass::Surface(rs, clear) => {
                    gl.depth_mask(true);
                    if *clear {
                        gl.clear_depth_f32(1.0);
                        gl.clear(glow::DEPTH_BUFFER_BIT);
                    }
                    if rs.iter().any(|r| r.end > r.start) {
                        gl.enable(glow::DEPTH_TEST);
                        gl.depth_func(glow::LEQUAL);
                        bind_fill(gl, res);
                        for r in rs.iter().filter(|r| r.end > r.start) {
                            gl.draw_elements(
                                glow::TRIANGLES,
                                (r.end - r.start) as i32,
                                glow::UNSIGNED_INT,
                                (r.start as i32) * 4,
                            );
                        }
                        gl.disable_vertex_attrib_array(5);
                        gl.disable(glow::DEPTH_TEST);
                    }
                }
                Pass::Line(level, rs) => {
                    for r in rs.iter().filter(|r| r.end > r.start + 1) {
                        bind_lines(gl, res.vbo_line[*level], r.start);
                        gl.draw_arrays_instanced(
                            glow::TRIANGLE_STRIP,
                            0,
                            4,
                            (r.end - r.start - 1) as i32,
                        );
                    }
                }
                Pass::Selection(level, version) => {
                    let n = res.sel_counts[*level];
                    if res.sel_uploaded == *version && n > 1 {
                        bind_lines(gl, res.vbo_sel[*level], 0);
                        gl.draw_arrays_instanced(glow::TRIANGLE_STRIP, 0, 4, n as i32 - 1);
                    }
                }
            }
            gl.bind_vertex_array(None);
            gl.active_texture(glow::TEXTURE0);
        }
    }

    /// Copy what has been drawn in `vp` so far into the snapshot texture, as
    /// snapshot `id` (not 0).
    pub fn capture_snapshot(&self, gl: &glow::Context, id: u64, vp: Viewport) {
        let Ok(mut g) = self.inner.lock() else {
            return;
        };
        let Some(res) = g.res.as_mut() else {
            return;
        };
        if vp.width <= 0 || vp.height <= 0 {
            return;
        }
        unsafe {
            gl.active_texture(glow::TEXTURE2);
            gl.bind_texture(glow::TEXTURE_2D, Some(res.snap_tex));
            gl.copy_tex_image_2d(
                glow::TEXTURE_2D,
                0,
                glow::RGBA8,
                vp.left,
                vp.bottom,
                vp.width,
                vp.height,
                0,
            );
            gl.bind_texture(glow::TEXTURE_2D, None);
            gl.active_texture(glow::TEXTURE0);
        }
        res.snap_id = id;
    }

    /// Draw snapshot `id` over the viewport it was taken of, scaled by `k`
    /// about the middle and then moved by `d` (both in clip coordinates, -1
    /// to 1 across it). Nothing is drawn if the texture holds another one.
    pub fn paint_snapshot(&self, gl: &glow::Context, id: u64, k: f32, d: [f32; 2]) {
        let Ok(g) = self.inner.lock() else {
            return;
        };
        let Some(res) = g.res.as_ref() else {
            return;
        };
        if res.snap_id != id {
            return;
        }
        unsafe {
            // The copy is the finished pixels: replace, do not blend.
            gl.disable(glow::BLEND);
            gl.use_program(Some(res.snap.id));
            gl.uniform_1_f32(res.snap.k.as_ref(), k);
            gl.uniform_2_f32(res.snap.d.as_ref(), d[0], d[1]);
            gl.uniform_1_i32(res.snap.tex.as_ref(), 2);
            gl.active_texture(glow::TEXTURE2);
            gl.bind_texture(glow::TEXTURE_2D, Some(res.snap_tex));
            gl.bind_vertex_array(Some(res.vao_snap));
            gl.draw_arrays(glow::TRIANGLE_STRIP, 0, 4);
            gl.bind_vertex_array(None);
            gl.bind_texture(glow::TEXTURE_2D, None);
            gl.active_texture(glow::TEXTURE0);
            gl.enable(glow::BLEND);
        }
    }
}

impl GlShared {
    /// The pictures drawn over the scene by [`GlShared::paint_pictures`]:
    /// their corners are relative to `origin` (the scene's, as for
    /// [`build`]), and `n_layers` is the layer count the layers were given
    /// for. The textures are made by the next paint.
    pub fn set_pictures(&self, pictures: Arc<Vec<Picture>>, origin: [f64; 2], n_layers: usize) {
        if let Ok(mut g) = self.inner.lock() {
            g.picture_set = Some(PictureSet {
                list: pictures,
                origin,
                n_layers,
            });
            g.picture_dirty = true;
        }
    }

    /// The pictures drawn under the scene by [`GlShared::paint_underlay`] (a
    /// map), `alpha` opaque (0..=1); `None` takes it away.
    pub fn set_underlay(
        &self,
        pictures: Option<Arc<Vec<Picture>>>,
        alpha: f32,
        origin: [f64; 2],
        n_layers: usize,
    ) {
        if let Ok(mut g) = self.inner.lock() {
            g.underlay_set = pictures.map(|list| PictureSet {
                list,
                origin,
                n_layers,
            });
            g.underlay_alpha = alpha.clamp(0.0, 1.0);
            g.underlay_dirty = true;
        }
    }

    /// Frees what the scene holds on the GPU (on the GL thread): the
    /// shapes', surfaces' and selection's buffers are emptied, the pictures'
    /// textures deleted and anything still waiting for upload dropped. The
    /// programs and buffer names stay, so the next scene uploads as usual.
    /// For a drawing that is closed: its buffers are as big as the drawing,
    /// and would otherwise live until the next one replaces them. `false` if
    /// nothing could be released (the state is poisoned or has no buffers).
    #[must_use]
    pub fn release_buffers(&self, gl: &glow::Context) -> bool {
        let Ok(mut g) = self.inner.lock() else {
            return false;
        };
        let g = &mut *g;
        g.pending = None;
        g.pending_sel = None;
        g.pending_world = None;
        g.picture_set = None;
        g.picture_dirty = false;
        g.selection = Arc::new(Vec::new());
        g.selection_gen = g.selection_gen.wrapping_add(1);
        // A raster drawn in several cells shares one texture.
        let mut textures: Vec<glow::Texture> = Vec::new();
        for t in std::mem::take(&mut g.picture_textures)
            .into_iter()
            .filter_map(|t| t.texture)
        {
            if !textures.contains(&t) {
                textures.push(t);
            }
        }
        unsafe {
            for t in textures {
                gl.delete_texture(t);
            }
        }
        let Some(res) = g.res.as_mut() else {
            return false;
        };
        unsafe {
            let empty: &[u8] = &[];
            let buffers = [res.vbo_fill, res.vbo_wtri, res.vbo_wline]
                .into_iter()
                .chain(res.vbo_line.iter().copied())
                .chain(res.vbo_sel.iter().copied());
            for buf in buffers {
                gl.bind_buffer(glow::ARRAY_BUFFER, Some(buf));
                gl.buffer_data_u8_slice(glow::ARRAY_BUFFER, empty, glow::STATIC_DRAW);
            }
            gl.bind_buffer(glow::ARRAY_BUFFER, None);
            // The index buffer is part of the vertex array's state.
            gl.bind_vertex_array(Some(res.vao));
            gl.buffer_data_u8_slice(glow::ELEMENT_ARRAY_BUFFER, empty, glow::STATIC_DRAW);
            gl.bind_vertex_array(None);
        }
        res.uploaded = u64::MAX;
        res.world_uploaded = u64::MAX;
        res.sel_uploaded = u64::MAX;
        res.sel_counts = [0; LEVELS];
        res.wtri_count = 0;
        res.wtri_chunks = Vec::new();
        res.wtri_glass = false;
        res.wline_count = 0;
        true
    }

    /// Draw the underlay in the 2D view, before anything else of the scene.
    pub fn paint_underlay(&self, gl: &glow::Context, view: &ViewParams, vp: Viewport, ppp: f32) {
        self.paint_set(gl, view, vp, ppp, true);
    }

    /// Draw the pictures in the 2D view, in the viewport, over what is drawn
    /// there (their layers' visibility applies). A lifted (3D) view has none.
    pub fn paint_pictures(&self, gl: &glow::Context, view: &ViewParams, vp: Viewport, ppp: f32) {
        self.paint_set(gl, view, vp, ppp, false);
    }

    fn paint_set(
        &self,
        gl: &glow::Context,
        view: &ViewParams,
        vp: Viewport,
        ppp: f32,
        under: bool,
    ) {
        if view.lift.is_some() {
            return;
        }
        let Ok(mut g) = self.inner.lock() else {
            return;
        };
        let Inner {
            pictures_prog,
            picture_set,
            picture_textures,
            picture_dirty,
            underlay_set,
            underlay_textures,
            underlay_dirty,
            underlay_alpha,
            res,
            layers,
            layer_hash,
            ..
        } = &mut *g;
        let (set, picture_textures, picture_dirty) = if under {
            (underlay_set, underlay_textures, underlay_dirty)
        } else {
            (picture_set, picture_textures, picture_dirty)
        };
        let alpha = *underlay_alpha;
        let (Some(prog), Some(set)) = (pictures_prog.as_ref(), set.as_ref()) else {
            return;
        };
        let Some(res) = res.as_mut() else {
            return;
        };
        unsafe {
            if *picture_dirty || picture_textures.len() != set.list.len() {
                // A raster still in the set keeps its texture (a map that
                // gains a tile uploads only that tile).
                let old = std::mem::take(picture_textures);
                *picture_textures = match_textures(
                    old,
                    &set.list,
                    |r| upload_picture(gl, r),
                    |t| gl.delete_texture(t),
                );
                *picture_dirty = false;
            }
            if res.layer_hash != *layer_hash {
                upload_layers(gl, res, layers);
                res.layer_hash = *layer_hash;
            }
            gl.use_program(Some(prog.id));
            gl.uniform_2_f32(prog.center.as_ref(), view.center[0], view.center[1]);
            gl.uniform_1_f32(prog.scale.as_ref(), view.scale * ppp);
            gl.uniform_2_f32(
                prog.half.as_ref(),
                vp.width as f32 / 2.0,
                vp.height as f32 / 2.0,
            );
            let (s, c) = view.spin.sin_cos();
            gl.uniform_matrix_3_f32_slice(
                prog.rot.as_ref(),
                false,
                &[c, s, 0.0, -s, c, 0.0, 0.0, 0.0, 1.0],
            );
            gl.uniform_1_i32(prog.layers.as_ref(), 1);
            gl.uniform_1_i32(prog.tex.as_ref(), 0);
            gl.active_texture(glow::TEXTURE1);
            gl.bind_texture(glow::TEXTURE_2D, Some(res.layer_tex));
            gl.active_texture(glow::TEXTURE0);
            gl.bind_vertex_array(Some(res.vao_snap));
            gl.enable(glow::BLEND);
            gl.blend_func(glow::SRC_ALPHA, glow::ONE_MINUS_SRC_ALPHA);
            gl.uniform_1_f32(prog.alpha.as_ref(), if under { alpha } else { 1.0 });
            for (p, tex) in set.list.iter().zip(picture_textures.iter()) {
                let Some(tex) = tex.texture else {
                    continue;
                };
                let mut corners = [0f32; 8];
                for (k, c) in p.corners.iter().enumerate() {
                    corners[2 * k] = (c[0] - set.origin[0]) as f32;
                    corners[2 * k + 1] = (c[1] - set.origin[1]) as f32;
                }
                let layer = layer_index(p.layer, set.n_layers) as i32;
                gl.uniform_2_f32_slice(prog.corner.as_ref(), &corners);
                gl.uniform_1_i32(prog.layer.as_ref(), layer);
                gl.uniform_4_f32(prog.uv.as_ref(), p.uv[0], p.uv[1], p.uv[2], p.uv[3]);
                gl.bind_texture(glow::TEXTURE_2D, Some(tex));
                gl.draw_arrays(glow::TRIANGLE_STRIP, 0, 4);
            }
            gl.bind_texture(glow::TEXTURE_2D, None);
            gl.bind_vertex_array(None);
            gl.disable(glow::BLEND);
        }
    }
}

/// A picture's texture, and the raster it was made from (held, so a raster
/// in a later set is known for the same one by its address).
struct PictureTexture<T> {
    raster: Arc<picture::Raster>,
    /// `None` where the upload failed.
    texture: Option<T>,
}

/// The textures of `list`, one per picture: a raster that already had one in
/// `old` keeps it, the others are uploaded once each (the cells of a tile
/// share its raster), and the textures no longer used are deleted.
fn match_textures<T: Copy + PartialEq>(
    old: Vec<PictureTexture<T>>,
    list: &[Picture],
    mut upload: impl FnMut(&picture::Raster) -> Option<T>,
    mut delete: impl FnMut(T),
) -> Vec<PictureTexture<T>> {
    let mut by_raster: std::collections::HashMap<*const picture::Raster, PictureTexture<T>> = old
        .into_iter()
        .map(|t| (Arc::as_ptr(&t.raster), t))
        .collect();
    let mut made: std::collections::HashMap<*const picture::Raster, Option<T>> =
        std::collections::HashMap::new();
    let out = list
        .iter()
        .map(|p| {
            let key = Arc::as_ptr(&p.raster);
            let texture = *made
                .entry(key)
                .or_insert_with(|| match by_raster.remove(&key) {
                    Some(kept) => kept.texture,
                    None => upload(&p.raster),
                });
            PictureTexture {
                raster: p.raster.clone(),
                texture,
            }
        })
        .collect();
    // Cells of one tile shared a texture: delete each once.
    let mut gone: Vec<T> = Vec::new();
    for t in by_raster.into_values().filter_map(|t| t.texture) {
        if !gone.contains(&t) {
            gone.push(t);
            delete(t);
        }
    }
    out
}

/// A picture's pixels as a texture (RGBA, linear, clamped). `None` if the
/// GL cannot make one.
unsafe fn upload_picture(gl: &glow::Context, r: &picture::Raster) -> Option<glow::Texture> {
    unsafe {
        let tex = gl.create_texture().ok()?;
        gl.bind_texture(glow::TEXTURE_2D, Some(tex));
        gl.pixel_store_i32(glow::UNPACK_ALIGNMENT, 1);
        for (pname, value) in [
            (glow::TEXTURE_MIN_FILTER, glow::LINEAR),
            (glow::TEXTURE_MAG_FILTER, glow::LINEAR),
            (glow::TEXTURE_WRAP_S, glow::CLAMP_TO_EDGE),
            (glow::TEXTURE_WRAP_T, glow::CLAMP_TO_EDGE),
        ] {
            gl.tex_parameter_i32(glow::TEXTURE_2D, pname, value as i32);
        }
        gl.tex_image_2d(
            glow::TEXTURE_2D,
            0,
            glow::RGBA8 as i32,
            r.width as i32,
            r.height as i32,
            0,
            glow::RGBA,
            glow::UNSIGNED_BYTE,
            glow::PixelUnpackData::Slice(Some(&r.rgba)),
        );
        gl.bind_texture(glow::TEXTURE_2D, None);
        Some(tex)
    }
}

const STRIDE: i32 = std::mem::size_of::<Vtx>() as i32;

unsafe fn upload(gl: &glow::Context, res: &mut Resources, data: &GpuData) {
    unsafe {
        gl.bind_buffer(glow::ARRAY_BUFFER, Some(res.vbo_fill));
        gl.buffer_data_u8_slice(
            glow::ARRAY_BUFFER,
            bytemuck::cast_slice(&data.fill_verts),
            glow::STATIC_DRAW,
        );
        for (buf, pts) in res.vbo_line.iter().zip(&data.line_pts) {
            gl.bind_buffer(glow::ARRAY_BUFFER, Some(*buf));
            gl.buffer_data_u8_slice(
                glow::ARRAY_BUFFER,
                bytemuck::cast_slice(pts),
                glow::STATIC_DRAW,
            );
        }
        gl.bind_buffer(glow::ARRAY_BUFFER, None);
        gl.bind_vertex_array(Some(res.vao));
        gl.bind_buffer(glow::ELEMENT_ARRAY_BUFFER, Some(res.ibo_fill));
        gl.buffer_data_u8_slice(
            glow::ELEMENT_ARRAY_BUFFER,
            bytemuck::cast_slice(&data.fill_idx),
            glow::STATIC_DRAW,
        );
        gl.bind_vertex_array(None);
        res.uploaded = data.version;
    }
}

unsafe fn upload_sel(gl: &glow::Context, res: &mut Resources, data: &SelData) {
    unsafe {
        for (k, pts) in data.line_pts.iter().enumerate() {
            gl.bind_buffer(glow::ARRAY_BUFFER, Some(res.vbo_sel[k]));
            gl.buffer_data_u8_slice(
                glow::ARRAY_BUFFER,
                bytemuck::cast_slice(pts),
                glow::STATIC_DRAW,
            );
            res.sel_counts[k] = pts.len() as u32;
        }
        gl.bind_buffer(glow::ARRAY_BUFFER, None);
        res.sel_uploaded = data.version;
    }
}

/// The attributes of a [`WVtx`] buffer, in the vertex array bound now.
unsafe fn world_attribs(gl: &glow::Context, vbo: glow::Buffer, divisor: u32) {
    unsafe {
        gl.bind_buffer(glow::ARRAY_BUFFER, Some(vbo));
        let stride = std::mem::size_of::<WVtx>() as i32;
        gl.enable_vertex_attrib_array(0);
        gl.vertex_attrib_pointer_f32(0, 3, glow::FLOAT, false, stride, 0);
        gl.enable_vertex_attrib_array(1);
        gl.vertex_attrib_pointer_f32(1, 3, glow::FLOAT, false, stride, 12);
        gl.enable_vertex_attrib_array(2);
        gl.vertex_attrib_pointer_f32(2, 4, glow::UNSIGNED_BYTE, true, stride, 24);
        gl.enable_vertex_attrib_array(3);
        gl.vertex_attrib_pointer_i32(3, 1, glow::UNSIGNED_INT, stride, 28);
        gl.enable_vertex_attrib_array(4);
        gl.vertex_attrib_pointer_i32(4, 2, glow::UNSIGNED_INT, stride, 32);
        for l in 0..5 {
            gl.vertex_attrib_divisor(l, divisor);
        }
    }
}

unsafe fn upload_world(gl: &glow::Context, res: &mut Resources, d: &WorldGpu) {
    unsafe {
        gl.bind_vertex_array(Some(res.vao_wtri));
        gl.bind_buffer(glow::ARRAY_BUFFER, Some(res.vbo_wtri));
        gl.buffer_data_u8_slice(
            glow::ARRAY_BUFFER,
            bytemuck::cast_slice(&d.tris),
            glow::STATIC_DRAW,
        );
        world_attribs(gl, res.vbo_wtri, 0);
        gl.bind_vertex_array(Some(res.vao_wline));
        gl.bind_buffer(glow::ARRAY_BUFFER, Some(res.vbo_wline));
        gl.buffer_data_u8_slice(
            glow::ARRAY_BUFFER,
            bytemuck::cast_slice(&d.lines),
            glow::STATIC_DRAW,
        );
        world_attribs(gl, res.vbo_wline, 1);
        gl.bind_vertex_array(None);
        gl.bind_buffer(glow::ARRAY_BUFFER, None);
        res.wtri_count = d.tris.len() as i32;
        res.wtri_chunks = d.chunks.clone();
        res.wtri_glass = d.has_glass;
        res.wline_count = d.lines.len() as i32;
        res.world_uploaded = d.version;
    }
}

/// The selected entities as a texture (one texel each, 1024 to a row).
unsafe fn upload_selection(gl: &glow::Context, res: &Resources, flags: &[u8]) {
    unsafe {
        const W: usize = 1024;
        let h = flags.len().div_ceil(W).max(1);
        // Each flag is a texel as it is: 255 selected (1.0), 128 hovered (0.5).
        let mut texels = vec![0u8; W * h];
        texels[..flags.len()].copy_from_slice(flags);
        gl.bind_texture(glow::TEXTURE_2D, Some(res.sel_tex));
        gl.pixel_store_i32(glow::UNPACK_ALIGNMENT, 1);
        gl.tex_image_2d(
            glow::TEXTURE_2D,
            0,
            glow::R8 as i32,
            W as i32,
            h as i32,
            0,
            glow::RED,
            glow::UNSIGNED_BYTE,
            glow::PixelUnpackData::Slice(Some(&texels)),
        );
        for (p, v) in [
            (glow::TEXTURE_MIN_FILTER, glow::NEAREST),
            (glow::TEXTURE_MAG_FILTER, glow::NEAREST),
            (glow::TEXTURE_WRAP_S, glow::CLAMP_TO_EDGE),
            (glow::TEXTURE_WRAP_T, glow::CLAMP_TO_EDGE),
        ] {
            gl.tex_parameter_i32(glow::TEXTURE_2D, p, v as i32);
        }
    }
}

unsafe fn set_world_uniforms(
    gl: &glow::Context,
    p: &WProgram,
    d: &WorldDraw,
    half: [f32; 2],
    ppp: f32,
) {
    unsafe {
        gl.use_program(Some(p.id));
        gl.uniform_matrix_3_f32_slice(p.rot.as_ref(), false, &d.rot);
        gl.uniform_3_f32(p.off.as_ref(), d.off[0], d.off[1], d.off[2]);
        gl.uniform_2_f32(p.depth.as_ref(), d.depth[0], d.depth[1]);
        gl.uniform_1_f32(p.scale.as_ref(), d.scale * ppp);
        gl.uniform_2_f32(p.half.as_ref(), half[0], half[1]);
        gl.uniform_1_f32(p.ppp.as_ref(), ppp);
        gl.uniform_1_i32(p.layers.as_ref(), 1);
        gl.uniform_1_i32(p.sel.as_ref(), 2);
        gl.uniform_4_f32(p.clip.as_ref(), d.clip[0], d.clip[1], d.clip[2], d.clip[3]);
        gl.uniform_1_f32(p.metal.as_ref(), if d.metal { 1.0 } else { 0.0 });
        gl.uniform_1_f32(p.pass.as_ref(), 0.0);
    }
}

/// The surfaces of the shaded view, the chunks that reach the screen:
/// `pass` 0 draws the solid ones, 1 the see-through ones.
unsafe fn draw_world_tris(
    gl: &glow::Context,
    res: &Resources,
    d: &WorldDraw,
    half: [f32; 2],
    ppp: f32,
    pass: f32,
) {
    unsafe {
        set_world_uniforms(gl, &res.wtri, d, half, ppp);
        gl.uniform_1_f32(res.wtri.pass.as_ref(), pass);
        gl.bind_vertex_array(Some(res.vao_wtri));
        // Only the chunks that reach the screen, and are not smaller
        // than a pixel; neighbours are drawn as one range.
        let k = d.scale * ppp;
        let (hx, hy) = (half[0] / k.max(1e-12), half[1] / k.max(1e-12));
        let r = &d.rot;
        let mut first = 0usize;
        let mut run: Option<usize> = None;
        let n = res.wtri_chunks.len();
        for (ci, (mn, mx)) in res.wtri_chunks.iter().enumerate() {
            let (mut x0, mut x1, mut y0, mut y1) = (f32::MAX, f32::MIN, f32::MAX, f32::MIN);
            for c in 0..8 {
                let p = [
                    if c & 1 == 0 { mn[0] } else { mx[0] },
                    if c & 2 == 0 { mn[1] } else { mx[1] },
                    if c & 4 == 0 { mn[2] } else { mx[2] },
                ];
                let x = r[0] * p[0] + r[3] * p[1] + r[6] * p[2] + d.off[0];
                let y = r[1] * p[0] + r[4] * p[1] + r[7] * p[2] + d.off[1];
                x0 = x0.min(x);
                x1 = x1.max(x);
                y0 = y0.min(y);
                y1 = y1.max(y);
            }
            let on_screen = x1 >= -hx && x0 <= hx && y1 >= -hy && y0 <= hy;
            // Under a pixel in both directions: nothing a viewer could see.
            let tiny = (x1 - x0) * k < 1.0 && (y1 - y0) * k < 1.0;
            let draw = on_screen && !tiny;
            match (draw, run) {
                (true, None) => {
                    run = Some(ci);
                    first = ci;
                }
                (false, Some(_)) => {
                    let (a, b) = (first * CHUNK * 3, ci * CHUNK * 3);
                    gl.draw_arrays(glow::TRIANGLES, a as i32, (b - a) as i32);
                    run = None;
                }
                _ => {}
            }
        }
        if run.is_some() {
            let a = first * CHUNK * 3;
            let b = (n * CHUNK * 3).min(res.wtri_count as usize);
            gl.draw_arrays(glow::TRIANGLES, a as i32, (b - a) as i32);
        }
    }
}

unsafe fn draw_world(gl: &glow::Context, res: &Resources, d: &WorldDraw, half: [f32; 2], ppp: f32) {
    unsafe {
        if d.surfaces {
            gl.depth_mask(true);
            if d.clear {
                gl.clear_depth_f32(1.0);
                gl.clear(glow::DEPTH_BUFFER_BIT);
            }
            gl.enable(glow::DEPTH_TEST);
            gl.depth_func(glow::LEQUAL);
        }
        gl.active_texture(glow::TEXTURE1);
        gl.bind_texture(glow::TEXTURE_2D, Some(res.layer_tex));
        gl.active_texture(glow::TEXTURE2);
        gl.bind_texture(glow::TEXTURE_2D, Some(res.sel_tex));
        if d.surfaces && res.wtri_count > 0 {
            draw_world_tris(gl, res, d, half, ppp, 0.0);
        }
        if res.wline_count > 0 {
            set_world_uniforms(gl, &res.wline, d, half, ppp);
            gl.bind_vertex_array(Some(res.vao_wline));
            gl.draw_arrays_instanced(glow::TRIANGLE_STRIP, 0, 4, res.wline_count);
        }
        // The see-through surfaces last, blended over what is behind them
        // (depth tested, not written).
        if d.surfaces && res.wtri_count > 0 && res.wtri_glass {
            gl.enable(glow::BLEND);
            gl.blend_func(glow::SRC_ALPHA, glow::ONE_MINUS_SRC_ALPHA);
            gl.depth_mask(false);
            draw_world_tris(gl, res, d, half, ppp, 1.0);
            gl.depth_mask(true);
            gl.disable(glow::BLEND);
        }
        gl.bind_vertex_array(None);
        gl.disable(glow::DEPTH_TEST);
        gl.active_texture(glow::TEXTURE0);
    }
}

unsafe fn upload_layers(gl: &glow::Context, res: &Resources, visible: &[u8]) {
    unsafe {
        const W: usize = 1024;
        let h = visible.len().div_ceil(W).max(1);
        let mut texels = vec![255u8; W * h];
        texels[..visible.len()].copy_from_slice(visible);
        gl.bind_texture(glow::TEXTURE_2D, Some(res.layer_tex));
        gl.pixel_store_i32(glow::UNPACK_ALIGNMENT, 1);
        gl.tex_image_2d(
            glow::TEXTURE_2D,
            0,
            glow::R8 as i32,
            W as i32,
            h as i32,
            0,
            glow::RED,
            glow::UNSIGNED_BYTE,
            glow::PixelUnpackData::Slice(Some(&texels)),
        );
        for (p, v) in [
            (glow::TEXTURE_MIN_FILTER, glow::NEAREST),
            (glow::TEXTURE_MAG_FILTER, glow::NEAREST),
            (glow::TEXTURE_WRAP_S, glow::CLAMP_TO_EDGE),
            (glow::TEXTURE_WRAP_T, glow::CLAMP_TO_EDGE),
        ] {
            gl.tex_parameter_i32(glow::TEXTURE_2D, p, v as i32);
        }
    }
}

unsafe fn bind_fill(gl: &glow::Context, res: &Resources) {
    unsafe {
        gl.bind_buffer(glow::ARRAY_BUFFER, Some(res.vbo_fill));
        gl.enable_vertex_attrib_array(0);
        gl.vertex_attrib_pointer_f32(0, 2, glow::FLOAT, false, STRIDE, 0);
        gl.enable_vertex_attrib_array(1);
        gl.vertex_attrib_pointer_f32(1, 4, glow::UNSIGNED_BYTE, true, STRIDE, 8);
        gl.enable_vertex_attrib_array(2);
        gl.vertex_attrib_pointer_i32(2, 1, glow::UNSIGNED_SHORT, STRIDE, 12);
        gl.enable_vertex_attrib_array(3);
        gl.vertex_attrib_pointer_f32(3, 2, glow::BYTE, false, STRIDE, 14);
        gl.enable_vertex_attrib_array(5);
        gl.vertex_attrib_pointer_f32(5, 1, glow::FLOAT, false, STRIDE, 16);
        for l in [0, 1, 2, 3, 5] {
            gl.vertex_attrib_divisor(l, 0);
        }
        gl.disable_vertex_attrib_array(4);
        gl.disable_vertex_attrib_array(6);
        gl.bind_buffer(glow::ELEMENT_ARRAY_BUFFER, Some(res.ibo_fill));
    }
}

/// Point `start` and the next one are the ends of the first instance.
unsafe fn bind_lines(gl: &glow::Context, buf: glow::Buffer, start: u32) {
    unsafe {
        let a = start as i32 * STRIDE;
        let b = a + STRIDE;
        gl.bind_buffer(glow::ARRAY_BUFFER, Some(buf));
        gl.enable_vertex_attrib_array(0);
        gl.vertex_attrib_pointer_f32(0, 2, glow::FLOAT, false, STRIDE, a);
        gl.enable_vertex_attrib_array(1);
        gl.vertex_attrib_pointer_f32(1, 4, glow::UNSIGNED_BYTE, true, STRIDE, a + 8);
        gl.enable_vertex_attrib_array(2);
        gl.vertex_attrib_pointer_i32(2, 1, glow::UNSIGNED_SHORT, STRIDE, a + 12);
        gl.enable_vertex_attrib_array(3);
        gl.vertex_attrib_pointer_f32(3, 2, glow::FLOAT, false, STRIDE, b);
        gl.enable_vertex_attrib_array(4);
        gl.vertex_attrib_pointer_i32(4, 1, glow::UNSIGNED_SHORT, STRIDE, b + 12);
        gl.enable_vertex_attrib_array(5);
        gl.vertex_attrib_pointer_f32(5, 1, glow::FLOAT, false, STRIDE, a + 16);
        gl.enable_vertex_attrib_array(6);
        gl.vertex_attrib_pointer_f32(6, 1, glow::FLOAT, false, STRIDE, b + 16);
        for l in 0..7 {
            gl.vertex_attrib_divisor(l, 1);
        }
        gl.bind_buffer(glow::ELEMENT_ARRAY_BUFFER, None);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use behin_dwg_render::picture::{FULL_UV, Picture, Raster};
    use std::sync::Arc;

    fn pic(raster: &Arc<Raster>) -> Picture {
        Picture {
            corners: [[0.0; 2]; 4],
            layer: 0,
            entity: 0,
            source: 0,
            raster: raster.clone(),
            uv: FULL_UV,
        }
    }

    fn raster(v: u8) -> Arc<Raster> {
        Arc::new(Raster {
            width: 1,
            height: 1,
            rgba: vec![v; 4],
        })
    }

    #[test]
    fn a_map_that_gains_a_tile_uploads_only_that_tile() {
        let (a, b, c) = (raster(1), raster(2), raster(3));
        let mut next = 0u32;
        let mut uploads = Vec::new();
        let mut deleted = Vec::new();
        // Two cells of tile a, one of b: two uploads.
        let first = match_textures(
            Vec::<PictureTexture<u32>>::new(),
            &[pic(&a), pic(&a), pic(&b)],
            |r| {
                next += 1;
                uploads.push(r.rgba[0]);
                Some(next)
            },
            |t| deleted.push(t),
        );
        assert_eq!(uploads, [1, 2]);
        assert_eq!(
            first.iter().map(|t| t.texture).collect::<Vec<_>>(),
            [Some(1), Some(1), Some(2)]
        );
        // b leaves, c arrives: a is kept, c uploaded, b's texture deleted.
        uploads.clear();
        let second = match_textures(
            first,
            &[pic(&c), pic(&a), pic(&a)],
            |r| {
                next += 1;
                uploads.push(r.rgba[0]);
                Some(next)
            },
            |t| deleted.push(t),
        );
        assert_eq!(uploads, [3]);
        assert_eq!(deleted, [2]);
        assert_eq!(
            second.iter().map(|t| t.texture).collect::<Vec<_>>(),
            [Some(3), Some(1), Some(1)]
        );
    }

    #[test]
    fn picture_shader_multiplies_pixel_alpha_by_the_opacity() {
        // A transparent map pixel must stay transparent at any opacity.
        assert!(super::PICTURE_FS.contains("c.a * u_alpha"));
    }

    fn line(phase: f64, dashes: Vec<f64>) -> WorldLine {
        WorldLine {
            a: [0.0; 3],
            b: [10.0, 0.0, 0.0],
            color: 0,
            layer: 0,
            top: 1,
            source: 1,
            dashing: Some((
                Arc::new(behin_dwg_render::scene::Pattern {
                    total: dashes.iter().map(|d| d.abs()).sum(),
                    dashes,
                }),
                1.0,
            )),
            phase,
            ent: [0, 0],
        }
    }

    #[test]
    fn a_dashed_world_line_becomes_dash_segments() {
        // A dash of 1 and a gap of 1 over a 10-unit line: 5 dashes.
        let segs = dash_segments(&line(0.0, vec![1.0, -1.0])).unwrap();
        assert_eq!(segs.len(), 5);
        assert_eq!(segs[0], ([0.0; 3], [1.0, 0.0, 0.0]));
        // The second dash starts after its gap: 2 to 3.
        assert_eq!(segs[1], ([2.0, 0.0, 0.0], [3.0, 0.0, 0.0]));
        // The last dash ends at the line's end, not past it.
        assert_eq!(segs[4], ([8.0, 0.0, 0.0], [9.0, 0.0, 0.0]));
    }

    #[test]
    fn the_phase_shifts_the_pattern() {
        // Half a period in: the line starts with the rest of the gap
        // (half a unit), then whole dashes shift by one and a half.
        let segs = dash_segments(&line(1.5, vec![1.0, -1.0])).unwrap();
        assert_eq!(segs[0], ([0.5, 0.0, 0.0], [1.5, 0.0, 0.0]));
        assert_eq!(segs[1], ([2.5, 0.0, 0.0], [3.5, 0.0, 0.0]));
        // Still 5 dashes of one unit in all.
        assert_eq!(segs.len(), 5);
    }

    #[test]
    fn a_dense_pattern_draws_solid() {
        // One dot every 0.001 units: 10,000 dashes, past the cap.
        assert!(dash_segments(&line(0.0, vec![0.0005, -0.0005])).is_none());
        // A line of no length: solid, not a division by zero.
        let mut l = line(0.0, vec![1.0]);
        l.b = [0.0; 3];
        assert!(dash_segments(&l).is_none());
    }
}
