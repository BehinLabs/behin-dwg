//! Turns a decoded [`behin_dwg::Drawing`] into flat 2D primitives for display.
//!
//! Nothing here depends on the GUI toolkit: the viewer draws [`Prim`]s and
//! the tests exercise the same code. The view is a plan view: Z is dropped
//! after OCS → WCS conversion.

use rayon::prelude::*;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use behin_dwg::Drawing;

mod capture;
mod modeller;
mod octa;
mod order;
use capture::{Capture, TriRun, keys_by_entity, max_edge2_rel, push_run};

use crate::shx::ShxFont;
use behin_dwg::bits::{CmColor, Handle, HandleRef, Point3};
use behin_dwg::dxf::aci;
use behin_dwg::objects::entities as ent;
use behin_dwg::objects::{Common, EntityCommon, Object, ObjectData};

/// A point in the plane, `[x, y]`, in drawing units.
pub type P = [f64; 2];

/// The colour of ACI 7 ("white" on a dark background, "black" on a light
/// one): a flag above the 24 RGB bits, so that a true-colour white or black
/// is left as it is.
pub const FOREGROUND: u32 = 0x0100_0000;
/// The colour of the canvas (what a WIPEOUT masks with).
pub const BACKGROUND: u32 = 0x0200_0000;
/// Marker layer index of entities whose layer reference does not resolve.
pub const NO_LAYER: u32 = u32::MAX;

/// Cap on emitted primitives, so a pathological nesting of blocks cannot
/// exhaust memory.
const MAX_PRIMS: usize = 4_000_000;
/// Top-level blocks at least this long are built in parallel.
const PARALLEL_MIN: usize = 512;
const MAX_DEPTH: usize = 16;

/// How serious a [`Diagnostic`] is, from least to most.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Severity {
    /// Informational.
    Info,
    /// Something may be wrong or was left out.
    Warning,
    /// Something failed.
    Error,
}

/// A message about reading or drawing a file.
#[derive(Debug, Clone)]
pub struct Diagnostic {
    /// How serious the problem is.
    pub severity: Severity,
    /// What happened, for the user.
    pub message: String,
    /// The object the message is about, if any (click to select).
    pub handle: Option<u64>,
}

impl Diagnostic {
    fn new(severity: Severity, message: impl Into<String>) -> Self {
        Diagnostic {
            severity,
            message: message.into(),
            handle: None,
        }
    }
    fn at(mut self, handle: u64) -> Self {
        self.handle = Some(handle);
        self
    }
}

/// An affine transform. The 2D part is what most entities need,
/// `x' = a·x + c·y + e`, `y' = b·x + d·y + f`; the rest (`g`..`l`) carries
/// the third axis, for blocks inserted with a tilted extrusion or a negative
/// Z scale: `x' += g·z`, `y' += h·z`, `z' = i·x + j·y + k·z + l`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Affine {
    /// Matrix entry: x' coefficient of x.
    pub a: f64,
    /// Matrix entry: y' coefficient of x.
    pub b: f64,
    /// Matrix entry: x' coefficient of y.
    pub c: f64,
    /// Matrix entry: y' coefficient of y.
    pub d: f64,
    /// Translation in x.
    pub e: f64,
    /// Translation in y.
    pub f: f64,
    /// Matrix entry: x' coefficient of z.
    pub g: f64,
    /// Matrix entry: y' coefficient of z.
    pub h: f64,
    /// Matrix entry: z' coefficient of x.
    pub i: f64,
    /// Matrix entry: z' coefficient of y.
    pub j: f64,
    /// Matrix entry: z' coefficient of z.
    pub k: f64,
    /// Translation in z.
    pub l: f64,
}

impl Affine {
    /// The transform that changes nothing.
    pub const IDENTITY: Affine = Affine {
        a: 1.0,
        b: 0.0,
        c: 0.0,
        d: 1.0,
        e: 0.0,
        f: 0.0,
        g: 0.0,
        h: 0.0,
        i: 0.0,
        j: 0.0,
        k: 1.0,
        l: 0.0,
    };

    /// A point of the plane (z = 0).
    pub fn apply(&self, p: P) -> P {
        [
            self.a * p[0] + self.c * p[1] + self.e,
            self.b * p[0] + self.d * p[1] + self.f,
        ]
    }

    /// A 3D point.
    pub fn apply3(&self, p: [f64; 3]) -> [f64; 3] {
        [
            self.a * p[0] + self.c * p[1] + self.g * p[2] + self.e,
            self.b * p[0] + self.d * p[1] + self.h * p[2] + self.f,
            self.i * p[0] + self.j * p[1] + self.k * p[2] + self.l,
        ]
    }

    pub(crate) fn rows(&self) -> [[f64; 4]; 3] {
        [
            [self.a, self.c, self.g, self.e],
            [self.b, self.d, self.h, self.f],
            [self.i, self.j, self.k, self.l],
        ]
    }

    pub(crate) fn from_rows(r: [[f64; 4]; 3]) -> Affine {
        Affine {
            a: r[0][0],
            c: r[0][1],
            g: r[0][2],
            e: r[0][3],
            b: r[1][0],
            d: r[1][1],
            h: r[1][2],
            f: r[1][3],
            i: r[2][0],
            j: r[2][1],
            k: r[2][2],
            l: r[2][3],
        }
    }

    /// `self` first, then `outer`.
    pub fn then(&self, outer: &Affine) -> Affine {
        let (s, o) = (self.rows(), outer.rows());
        let mut r = [[0.0; 4]; 3];
        for (row, out) in r.iter_mut().enumerate() {
            for col in 0..4 {
                let mut v = (0..3).map(|k| o[row][k] * s[k][col]).sum::<f64>();
                if col == 3 {
                    v += o[row][3];
                }
                out[col] = v;
            }
        }
        Affine::from_rows(r)
    }

    /// The transform of an INSERT in the plane: `p' = insertion + R·S·(p − base)`.
    #[cfg(test)]
    pub fn insert(base: P, insertion: P, scale: P, rotation: f64) -> Affine {
        let (s, c) = rotation.sin_cos();
        let (sx, sy) = (scale[0], scale[1]);
        let (a, b, cc, d) = (c * sx, s * sx, -s * sy, c * sy);
        Affine {
            a,
            b,
            c: cc,
            d,
            e: insertion[0] - (a * base[0] + cc * base[1]),
            f: insertion[1] - (b * base[0] + d * base[1]),
            ..Affine::IDENTITY
        }
    }

    /// The projection for looking at the drawing from `azimuth` and
    /// `elevation` (degrees): azimuth 0 looks from the front (-Y) and
    /// increases counter-clockwise seen from above; elevation 90 is the plan
    /// view, 0 an elevation, negative below. The third row is the depth.
    pub fn view(azimuth: f64, elevation: f64) -> Affine {
        let (sa, ca) = azimuth.to_radians().sin_cos();
        let (se, ce) = elevation.to_radians().sin_cos();
        // Right, toward the viewer, and up (= toward x right).
        let r = [ca, sa, 0.0];
        let d = [sa * ce, -ca * ce, se];
        let u = [
            d[1] * r[2] - d[2] * r[1],
            d[2] * r[0] - d[0] * r[2],
            d[0] * r[1] - d[1] * r[0],
        ];
        Affine::from_rows([
            [r[0], r[1], r[2], 0.0],
            [u[0], u[1], u[2], 0.0],
            [d[0], d[1], d[2], 0.0],
        ])
    }

    /// The point that this (rotation-only, orthonormal) transform takes to
    /// the screen position `c` at `depth`.
    pub fn unproject(&self, c: [f64; 2], depth: f64) -> [f64; 3] {
        // The rows are orthonormal, so the inverse is the transpose.
        [
            c[0] * self.a + c[1] * self.b + depth * self.i,
            c[0] * self.c + c[1] * self.d + depth * self.j,
            c[0] * self.g + c[1] * self.h + depth * self.k,
        ]
    }

    /// The point at world height `z` that this transform takes to the screen
    /// position `c`: where the line of sight through `c` meets the plane
    /// `Z = z`. `None` when the view runs along that plane.
    pub fn unproject_at_height(&self, c: [f64; 2], z: f64) -> Option<[f64; 3]> {
        if self.k.abs() < 1e-6 {
            return None;
        }
        let depth = (z - c[0] * self.g - c[1] * self.h) / self.k;
        Some(self.unproject(c, depth))
    }

    /// The full transform of an INSERT: the block's points are scaled and
    /// rotated about its base point, placed at `insertion` in the insert's
    /// OCS (axes `ocs_x`, `ocs_y`, `normal`), and taken to the world.
    pub fn insert3(
        base: [f64; 3],
        insertion: [f64; 3],
        scale: [f64; 3],
        rotation: f64,
        ocs_x: [f64; 3],
        ocs_y: [f64; 3],
        normal: [f64; 3],
    ) -> Affine {
        let (s, c) = rotation.sin_cos();
        // The columns of R·S, then each taken through the OCS axes.
        let col = |u: f64, v: f64, w: f64| -> [f64; 3] {
            std::array::from_fn(|k| ocs_x[k] * u + ocs_y[k] * v + normal[k] * w)
        };
        let c0 = col(c * scale[0], s * scale[0], 0.0);
        let c1 = col(-s * scale[1], c * scale[1], 0.0);
        let c2 = col(0.0, 0.0, scale[2]);
        let at = col(insertion[0], insertion[1], insertion[2]);
        let t: [f64; 3] =
            std::array::from_fn(|k| at[k] - (c0[k] * base[0] + c1[k] * base[1] + c2[k] * base[2]));
        Affine::from_rows([
            [c0[0], c1[0], c2[0], t[0]],
            [c0[1], c1[1], c2[1], t[1]],
            [c0[2], c1[2], c2[2], t[2]],
        ])
    }

    /// The angle of the transformed x axis, in radians (counter-clockwise).
    pub fn rotation(&self) -> f64 {
        self.b.atan2(self.a)
    }

    /// The length the y axis is stretched to (the scale of y).
    pub fn y_scale(&self) -> f64 {
        (self.c * self.c + self.d * self.d).sqrt()
    }
}

/// What a [`Prim`] draws.
#[derive(Debug, Clone)]
pub enum Shape {
    /// A line through `pts`.
    Poly {
        /// The points, in drawing units.
        pts: Vec<P>,
        /// Whether the last point joins the first.
        closed: bool,
    },
    /// A filled polygon: its corners in order.
    Fill(Vec<P>),
    /// A point marker.
    Point(P),
    /// A piece of text.
    Text(TextShape),
    /// A hatch: a filled area, or families of pattern lines clipped to it.
    Hatch(Arc<HatchData>),
    /// A ray (`both` false) or infinite line, drawn to the edge of the view.
    Ray {
        /// A point on the ray.
        origin: P,
        /// The direction (not necessarily unit length).
        dir: P,
        /// Whether the line also extends behind `origin`.
        both: bool,
    },
}

/// A region to hatch: an outer boundary and the islands cut out of it.
///
/// A ring is normally a closed loop of points. A boundary whose segments do
/// not chain into closed loops is kept as a soup: its pieces one after the
/// other, separated by a NaN point, with no edge across a separator and no
/// closing edge. See [`ring_edges`].
#[derive(Debug, Clone)]
pub struct HatchPoly {
    /// The outer boundary ring.
    pub outer: Vec<P>,
    /// The islands cut out of the outer ring.
    pub holes: Vec<Vec<P>>,
}

/// One family of pattern lines: the line through `origin` along `dir`, and
/// its copies displaced by whole multiples of `step`. `dashes` are signed
/// lengths along the line (dash, gap, ...); empty is continuous.
#[derive(Debug, Clone)]
pub struct HatchLines {
    /// A point on the first line.
    pub origin: P,
    /// Unit direction of the lines.
    pub dir: P,
    /// The displacement from one line to the next copy, in drawing units.
    pub step: P,
    /// Signed dash lengths along the line (dash, gap, ...); empty is continuous.
    pub dashes: Vec<f64>,
}

/// A hatch, in drawing units.
#[derive(Debug, Clone)]
pub struct HatchData {
    /// The regions the hatch covers.
    pub polys: Vec<HatchPoly>,
    /// The filled area as triangles.
    pub tris: Vec<[P; 3]>,
    /// Solid fill (and gradients, whose colours are in `gradient`).
    pub solid: bool,
    /// The families of pattern lines (empty for a solid fill).
    pub lines: Vec<HatchLines>,
    /// `(first colour, second colour, angle in radians)` of a gradient fill.
    pub gradient: Option<(u32, u32, f64)>,
    /// The HATCH object this came from (0 when derived).
    pub source: u64,
    /// A window the hatch is cut to (a viewport's), if any.
    pub clip: Option<[f64; 4]>,
}

impl HatchData {
    /// Fill by the even-odd rule over all the rings together, which is what
    /// AutoCAD's normal style does: loops that overlap or only partly lie in
    /// one another then fill the same however the view is turned (grouping
    /// them as outer and islands depends on how much of each lies inside the
    /// other, which is a guess for such loops).
    pub fn even_odd(mut self) -> HatchData {
        let rings: Vec<&Vec<P>> = self
            .polys
            .iter()
            .flat_map(|p| std::iter::once(&p.outer).chain(p.holes.iter()))
            .collect();
        let edges: usize = rings.iter().map(|r| r.len()).sum();
        let soup = rings
            .iter()
            .any(|r| r.iter().any(|p| p[0].is_nan() || p[1].is_nan()));
        if rings.len() > 1
            && (edges <= SLAB_FILL_MAX_EDGES || (soup && edges <= SLAB_FILL_MAX_SOUP_EDGES))
        {
            let mut tris = Vec::new();
            slab_fill_with(&rings, &mut tris, true);
            self.tris = tris;
        }
        self
    }

    /// Triangulate the polygons. Each polygon is filled by the even-odd rule
    /// over its rings, which is what a boundary that touches itself or has
    /// slits needs; earcut is used for very large boundaries.
    pub fn new(
        polys: Vec<HatchPoly>,
        solid: bool,
        lines: Vec<HatchLines>,
        gradient: Option<(u32, u32, f64)>,
    ) -> HatchData {
        let mut tris = Vec::new();
        for poly in &polys {
            let rings: Vec<&Vec<P>> = std::iter::once(&poly.outer)
                .chain(poly.holes.iter())
                .collect();
            let edges: usize = rings.iter().map(|r| r.len()).sum();
            let soup = rings
                .iter()
                .any(|r| r.iter().any(|p| p[0].is_nan() || p[1].is_nan()));
            if edges <= SLAB_FILL_MAX_EDGES || (soup && edges <= SLAB_FILL_MAX_SOUP_EDGES) {
                slab_fill(&rings, &mut tris);
            } else if !soup {
                earcut_fill(poly, &mut tris);
            }
        }
        HatchData {
            polys,
            tris,
            solid,
            lines,
            gradient,
            source: 0,
            clip: None,
        }
    }

    /// Cut the fill to a window (a viewport's), remembering it for the
    /// pattern lines.
    pub fn clip_to(&mut self, rect: [f64; 4]) {
        let mut out = Vec::with_capacity(self.tris.len());
        let inside =
            |p: &P| p[0] >= rect[0] && p[0] <= rect[2] && p[1] >= rect[1] && p[1] <= rect[3];
        for t in &self.tris {
            // Most triangles lie wholly inside the window: they need no cutting.
            if t.iter().all(inside) {
                out.push(*t);
                continue;
            }
            let c = clip_polygon(t, rect);
            for k in 1..c.len().saturating_sub(1) {
                out.push([c[0], c[k], c[k + 1]]);
            }
        }
        self.tris = out;
        self.clip = Some(rect);
    }

    /// `[min_x, min_y, max_x, max_y]` of the outer rings, or `None` when they have no points.
    pub fn bounds(&self) -> Option<[f64; 4]> {
        let mut b: Option<[f64; 4]> = None;
        for poly in &self.polys {
            for &p in &poly.outer {
                b = Some(match b {
                    None => [p[0], p[1], p[0], p[1]],
                    Some(b) => [
                        b[0].min(p[0]),
                        b[1].min(p[1]),
                        b[2].max(p[0]),
                        b[3].max(p[1]),
                    ],
                });
            }
        }
        b
    }
}

/// What loading a file is doing. Shared between the worker thread that loads
/// and the window that shows a progress bar.
#[derive(Debug, Default)]
pub struct LoadProgress {
    stage: std::sync::atomic::AtomicUsize,
    done: std::sync::atomic::AtomicUsize,
    total: std::sync::atomic::AtomicUsize,
    /// The step reports a fraction (no counts to show).
    fraction: std::sync::atomic::AtomicBool,
}

/// The steps of loading, in order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
#[non_exhaustive]
pub enum LoadStep {
    /// Reading the file's bytes.
    Reading,
    /// Reading a DXF's tags and converting (no finer progress is known).
    Converting,
    /// Reading a DWG's container.
    Container,
    /// Reading the header and classes.
    Sections,
    /// Decoding the objects (the longest step).
    Objects,
    /// Indexing layers, blocks and fonts.
    Indexing,
    /// Building the drawing's shapes.
    Geometry,
    /// Tessellating the surfaces of a 3D drawing (the long step there).
    Shading,
    /// Preparing the view; loading is finished.
    Done,
}

impl LoadStep {
    const ALL: [LoadStep; 9] = [
        LoadStep::Reading,
        LoadStep::Converting,
        LoadStep::Container,
        LoadStep::Sections,
        LoadStep::Objects,
        LoadStep::Indexing,
        LoadStep::Geometry,
        LoadStep::Shading,
        LoadStep::Done,
    ];

    fn label(self) -> &'static str {
        match self {
            LoadStep::Reading => "Reading file",
            LoadStep::Converting => "Parsing DXF",
            LoadStep::Container => "Reading container",
            LoadStep::Sections => "Reading header and classes",
            LoadStep::Objects => "Decoding objects",
            LoadStep::Indexing => "Indexing layers, blocks and fonts",
            LoadStep::Geometry => "Building the drawing",
            LoadStep::Shading => "Shading the surfaces",
            LoadStep::Done => "Preparing the view",
        }
    }

    /// Where the step starts and ends on the whole bar (the object decoding
    /// is the long one).
    fn span(self) -> (f32, f32) {
        match self {
            LoadStep::Reading => (0.00, 0.03),
            LoadStep::Converting => (0.03, 0.75),
            LoadStep::Container => (0.03, 0.20),
            LoadStep::Sections => (0.20, 0.25),
            LoadStep::Objects => (0.25, 0.80),
            LoadStep::Indexing => (0.80, 0.86),
            LoadStep::Geometry => (0.86, 0.92),
            LoadStep::Shading => (0.92, 0.99),
            LoadStep::Done => (1.0, 1.0),
        }
    }
}

impl LoadProgress {
    /// Reports that `step` is under way with `done` of `total` units finished.
    pub fn set(&self, step: LoadStep, done: usize, total: usize) {
        use std::sync::atomic::Ordering::Relaxed;
        self.stage.store(step as usize, Relaxed);
        self.done.store(done, Relaxed);
        self.total.store(total, Relaxed);
        self.fraction.store(false, Relaxed);
    }

    /// Shows a step as a fraction (0 to 1), without counts.
    pub fn set_fraction(&self, step: LoadStep, f: f64) {
        use std::sync::atomic::Ordering::Relaxed;
        self.stage.store(step as usize, Relaxed);
        self.done
            .store((f.clamp(0.0, 1.0) * 1_000_000.0) as usize, Relaxed);
        self.total.store(1_000_000, Relaxed);
        self.fraction.store(true, Relaxed);
    }

    /// What is being done, how far along the whole load is (0..=1), and
    /// the counts of the current step when it has them.
    pub fn snapshot(&self) -> (&'static str, f32, Option<(usize, usize)>) {
        use std::sync::atomic::Ordering::Relaxed;
        let step = LoadStep::ALL
            .get(self.stage.load(Relaxed))
            .copied()
            .unwrap_or(LoadStep::Done);
        let (done, total) = (self.done.load(Relaxed), self.total.load(Relaxed));
        let (a, b) = step.span();
        let inner = if total > 0 {
            (done as f32 / total as f32).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let fraction = self.fraction.load(Relaxed);
        let counts = (total > 1 && !fraction).then_some((done, total));
        (step.label(), a + (b - a) * inner, counts)
    }
}

/// A font as the drawing asks for it: a font file name (`swisski.ttf`,
/// `txt`, `arial.ttf`) or a family name (`Swis721 Lt BT`), with style flags.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Default)]
pub struct FontSpec {
    /// A font file name or a family name, as the drawing gives it.
    pub name: String,
    /// Bold was asked for.
    pub bold: bool,
    /// Italic was asked for.
    pub italic: bool,
}

/// Font and shape settings of one piece of text.
#[derive(Debug, Clone, Copy)]
pub struct TextStyle {
    /// Index into [`Document::font_specs`]; 0 is "no particular font".
    pub font: u16,
    /// Width factor (1 = as designed).
    pub width: f64,
    /// Oblique angle in radians.
    pub oblique: f64,
    /// Mirrored left to right / upside down (the style's generation flags).
    pub backward: bool,
    /// Whether the text is drawn upside down.
    pub upside_down: bool,
}

impl Default for TextStyle {
    fn default() -> Self {
        TextStyle {
            font: 0,
            width: 1.0,
            oblique: 0.0,
            backward: false,
            upside_down: false,
        }
    }
}

/// A piece of text placed in the drawing.
#[derive(Debug, Clone)]
pub struct TextShape {
    /// The anchor, in drawing units; `h` and `v` say which point of the text sits on it.
    pub pos: P,
    /// Text height, in drawing units.
    pub height: f64,
    /// Rotation in radians, counter-clockwise.
    pub rotation: f64,
    /// The text; lines are separated by `\n`.
    pub text: String,
    /// 0 left, 1 centre, 2 right.
    pub h: u8,
    /// 0 baseline, 1 middle, 2 top (of the capitals), 3 bottom (of the
    /// descenders).
    pub v: u8,
    /// Font and shape settings of the first run.
    pub style: TextStyle,
    /// Further runs that follow on the same baseline, each after the width
    /// of the one before (only the renderer knows the widths).
    pub extra: Vec<TextRun>,
}

impl TextShape {
    /// Where a text `w` long lies along its baseline, from the anchor: to
    /// the right, both ways or to the left by the alignment, and the other
    /// way round for backward text, which runs to the left of its start.
    fn span(&self, w: f64) -> (f64, f64) {
        let (x0, x1) = match self.h {
            1 => (-w / 2.0, w / 2.0),
            2 => (-w, 0.0),
            _ => (0.0, w),
        };
        if self.style.backward && self.h != 1 {
            (-x1, -x0)
        } else {
            (x0, x1)
        }
    }

    /// A box that holds the text: as wide as an average letter makes it
    /// (the real glyph widths are the renderer's), from the anchor to the
    /// right, both ways or to the left by the alignment, and turned with
    /// the text.
    pub fn bbox(&self) -> [f64; 4] {
        let chars = self
            .text
            .lines()
            .map(|l| l.chars().count())
            .max()
            .unwrap_or(1)
            + self
                .extra
                .iter()
                .map(|r| r.text.chars().count())
                .sum::<usize>();
        let w = self.height * 0.75 * chars as f64 * self.style.width.max(0.1);
        let hh = self.height * 1.2 * self.text.lines().count().max(1) as f64;
        let (x0, x1) = self.span(w);
        let (sn, cs) = self.rotation.sin_cos();
        [(x0, -hh), (x1, -hh), (x0, hh), (x1, hh)].iter().fold(
            [
                f64::INFINITY,
                f64::INFINITY,
                f64::NEG_INFINITY,
                f64::NEG_INFINITY,
            ],
            |b, &(x, y)| {
                let q = [self.pos[0] + cs * x - sn * y, self.pos[1] + sn * x + cs * y];
                [
                    b[0].min(q[0]),
                    b[1].min(q[1]),
                    b[2].max(q[0]),
                    b[3].max(q[1]),
                ]
            },
        )
    }
}

/// A run that continues a [`TextShape`] on its baseline.
#[derive(Debug, Clone)]
pub struct TextRun {
    /// The text of the run.
    pub text: String,
    /// Text height, in drawing units.
    pub height: f64,
    /// Font and shape settings of the run.
    pub style: TextStyle,
}

/// A linetype's dash pattern in drawing units: positive lengths are dashes,
/// negative are gaps, zero is a dot.
#[derive(Debug, PartialEq)]
pub struct Pattern {
    /// Dash lengths in drawing units: positive dash, negative gap, zero dot.
    pub dashes: Vec<f64>,
    /// The length of one repeat.
    pub total: f64,
}

/// A pattern and the factor that turns its lengths into drawing units.
pub type Dashing = (Arc<Pattern>, f64);

/// One drawn shape with its layer, colour and where it came from.
#[derive(Debug, Clone)]
pub struct Prim {
    /// What is drawn.
    pub shape: Shape,
    /// Index into [`Document::layers`], or [`NO_LAYER`] when the layer does not resolve.
    pub layer: u32,
    /// 0xRRGGBB, or [`FOREGROUND`].
    pub color: u32,
    /// The top-level entity this primitive belongs to (an INSERT's parts all
    /// carry the INSERT's handle).
    pub entity: u64,
    /// The object this primitive was actually made from: for something drawn
    /// through an INSERT, the entity in the block definition.
    pub source: u64,
    /// `[min_x, min_y, max_x, max_y]`.
    pub bbox: [f64; 4],
    /// The linetype pattern (`None`: continuous).
    pub dashing: Option<Dashing>,
    /// The opacity of a filled surface: 255 for solid, less for glass.
    pub alpha: u8,
}

/// A layer of the drawing.
#[derive(Debug, Clone)]
pub struct LayerInfo {
    /// The layer object's handle.
    pub handle: u64,
    /// The layer's name.
    pub name: String,
    /// The layer's colour: `0xRRGGBB`, or [`FOREGROUND`].
    pub color: u32,
    /// Whether the layer is on (not switched off).
    pub on: bool,
    /// Whether the layer is frozen.
    pub frozen: bool,
    /// Whether the layer is locked.
    pub locked: bool,
    /// The name of the layer's linetype.
    pub linetype: String,
    /// The layer's linetype record, as an absolute handle (0: none).
    pub linetype_handle: u64,
}

/// A layout (a tab: Model or a paper layout) of the drawing.
#[derive(Debug, Clone)]
pub struct LayoutInfo {
    /// The layout's tab name.
    pub name: String,
    /// Handle of the block record the layout draws.
    pub block: u64,
    /// A paper layout's sheet, in paper-space units (None for Model).
    pub sheet: Option<Sheet>,
}

/// The paper a layout is laid out on, as AutoCAD shows it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Sheet {
    /// The paper's edges: min x, min y, max x, max y.
    pub paper: [f64; 4],
    /// The part the plotter prints on (the paper less its margins).
    pub printable: [f64; 4],
    /// False when the layout was never regenerated (its limits are still
    /// AutoCAD's defaults): the size comes from the paper and the plot
    /// scale, and the sheet is to be centred on what the layout draws.
    pub placed: bool,
}

impl Sheet {
    /// The sheet of a LAYOUT object. The layout's limits are the paper's
    /// edges (AutoCAD keeps them so: the paper size times the plot scale);
    /// the margins are in mm on the paper as it goes through the plotter,
    /// so a layout plotted turned a quarter turn has them turned too.
    fn of(l: &behin_dwg::objects::nonentities::Layout) -> Option<Sheet> {
        let p = &l.plot;
        let turned = p.plot_rotation.rem_euclid(2) == 1;
        let (pw, ph) = if turned {
            (p.paper_height, p.paper_width)
        } else {
            (p.paper_width, p.paper_height)
        };
        let (mut a, mut b) = (l.limits_min, l.limits_max);
        // Limits never set since the layout was made (12 x 9 inches or
        // 420 x 297 mm at the origin, with no extents): the paper times
        // the plot scale (paper units per drawing unit).
        let default = a.x == 0.0
            && a.y == 0.0
            && ((b.x == 12.0 && b.y == 9.0) || (b.x == 420.0 && b.y == 297.0))
            && l.extents_max.x <= l.extents_min.x;
        let scale = p.drawing_units / p.real_world_units;
        let placed = !(default && pw > 0.0 && ph > 0.0 && scale.is_finite() && scale > 0.0);
        if !placed {
            let mm = if p.paper_units == 0 { 25.4 } else { 1.0 };
            (b.x, b.y) = (pw / mm * scale, ph / mm * scale);
            (a.x, a.y) = (0.0, 0.0);
        }
        let paper = [a.x, a.y, b.x, b.y];
        let (w, h) = (b.x - a.x, b.y - a.y);
        if !(paper.iter().all(|v| v.is_finite()) && w > 0.0 && h > 0.0) {
            return None;
        }
        let [ml, mb, mr, mt] = p.margins;
        // Left, bottom, right, top as the layout shows them.
        let m = match p.plot_rotation.rem_euclid(4) {
            1 => [mb, mr, mt, ml],
            2 => [mr, mt, ml, mb],
            3 => [mt, ml, mb, mr],
            _ => [ml, mb, mr, mt],
        };
        let k = if pw > 0.0 && ph > 0.0 { w / pw } else { 0.0 };
        let m = m.map(|v| if v.is_finite() && v > 0.0 { v * k } else { 0.0 });
        let printable = if m[0] + m[2] < w && m[1] + m[3] < h {
            [a.x + m[0], a.y + m[1], b.x - m[2], b.y - m[3]]
        } else {
            paper
        };
        Some(Sheet {
            paper,
            printable,
            placed,
        })
    }
}

/// One row of the object tree.
#[derive(Debug)]
pub struct TreeNode {
    /// The text shown on the row.
    pub label: String,
    /// The object the row stands for (selecting it selects the object).
    pub handle: Option<u64>,
    /// The layout this row belongs to (a layout, or an entity in one):
    /// clicking it shows that layout.
    pub layout: Option<usize>,
    /// Indices into [`Tree::nodes`] of the rows below this one.
    pub children: Vec<usize>,
}

/// The file's objects arranged for browsing.
#[derive(Debug, Default)]
pub struct Tree {
    /// All the rows; the other fields index into this list.
    pub nodes: Vec<TreeNode>,
    /// Indices into `nodes` of the top-level rows.
    pub roots: Vec<usize>,
}

impl Tree {
    fn add(&mut self, label: String, handle: Option<u64>, layout: Option<usize>) -> usize {
        self.nodes.push(TreeNode {
            label,
            handle,
            layout,
            children: Vec::new(),
        });
        self.nodes.len() - 1
    }

    fn link(&mut self, parent: usize, child: usize) {
        self.nodes[parent].children.push(child);
    }
}

/// The edges of a solid: each polyline of 3D points with the colour the
/// model gives it.
type Wires = Vec<(Vec<[f64; 3]>, Option<u32>)>;

/// A layout (block handle) and whether it is seen from the paper side.
type LayoutKey = (u64, bool);

/// Two sets of handles (see the fields using it).
type HandleSetPair = (HashSet<u64>, HashSet<u64>);

/// The model space's primitives, diagnostics and pictures.
type ModelBuild = (
    Arc<Vec<Prim>>,
    Vec<Diagnostic>,
    Arc<Vec<crate::picture::Picture>>,
);

/// Everything about a loaded file that does not depend on the chosen layout.
pub struct Document {
    /// The decoded file.
    pub drawing: Arc<Drawing>,
    /// The format it was read from: `"DWG"` or `"DXF"`.
    pub format: &'static str,
    /// Size of the file.
    pub file_bytes: usize,
    /// The layers, in file order; a [`Prim::layer`] indexes this list.
    pub layers: Vec<LayerInfo>,
    /// The layouts (Model and the paper layouts).
    pub layouts: Vec<LayoutInfo>,
    /// Problems found while reading the file.
    pub diagnostics: Vec<Diagnostic>,
    /// Diffuse colours (0xRRGGBB) of the MATERIAL objects that set one.
    materials: HashMap<u64, u32>,
    /// The names of the materials (by handle), for the tree's search.
    material_names: HashMap<u64, String>,
    /// The opacity (1..=254) of the materials that are not opaque.
    material_alpha: HashMap<u64, u8>,
    /// The AcDs section (R2013+: the modeller data of solids), read on
    /// first use.
    modeller: std::sync::OnceLock<modeller::Modeller>,
    /// The triangles of each solid (by handle), which no view changes.
    tess_cache: std::sync::Mutex<HashMap<u64, Arc<Vec<crate::shade::Tri>>>>,
    /// The triangles in `tess_cache`: a big model's would be gigabytes, so
    /// past [`TESS_CACHE_TRIS`] solids are tessellated again when asked for.
    tess_tris: std::sync::atomic::AtomicUsize,
    /// How many triangles each solid made (by handle), kept for every solid
    /// whether or not its triangles are: a few bytes each, they spare a
    /// listing or a check (see [`Document::solid_tri_count`]) a second
    /// tessellation of solids past the cache's cap.
    tess_counts: std::sync::Mutex<HashMap<u64, usize>>,
    /// Whether a solid has surfaces to shade (by handle), for those found out
    /// before they were tessellated (see `solid_has_surface`).
    has_surface: std::sync::Mutex<HashMap<u64, bool>>,
    /// See [`Document::set_detail_floor`]: the f64 bits, 0 for none.
    detail_floor: std::sync::atomic::AtomicU64,
    /// See [`Document::set_lazy_shx`].
    lazy_shx: std::sync::atomic::AtomicBool,
    /// The surfaces of each layout (by block handle) in drawing
    /// coordinates, which turning the view does not change.
    world_cache: std::sync::Mutex<HashMap<LayoutKey, Arc<WorldScene>>>,
    /// The flat shapes of each layout seen from a fixed angle, from which any
    /// angle is made without walking the entities again (see `turn`). `None`:
    /// the layout cannot be turned that way.
    turn_cache: std::sync::Mutex<HashMap<LayoutKey, Option<Arc<crate::turn::Template>>>>,
    /// The top-level entities to draw, when isolating (`None`: all of them).
    only: std::sync::Mutex<Option<Arc<HashSet<u64>>>>,
    /// When isolating parts of INSERTs: (the entities of a block definition to
    /// draw, the top-level entities drawn whole). Inside an INSERT that is not
    /// drawn whole, only those parts are walked.
    only_parts: std::sync::Mutex<Option<Arc<HandleSetPair>>>,
    /// When hiding parts of INSERTs: (the entities of a block definition not
    /// to draw, the top-level INSERTs they are left out of).
    hidden_parts: std::sync::Mutex<Option<Arc<HandleSetPair>>>,
    /// The model space's primitives (and their diagnostics), built once for
    /// every paper layout's viewports.
    model_cache: std::sync::OnceLock<ModelBuild>,
    /// The edges of each solid (by handle).
    wire_cache: std::sync::Mutex<HashMap<u64, Arc<Wires>>>,
    layer_by_handle: HashMap<u64, usize>,
    by_owner: HashMap<u64, Vec<usize>>,
    /// LINEs that lie along an edge of a MESH in the same block: the shaded
    /// view leaves them out (the surface already shows the edge).
    mesh_lines: HashSet<u64>,
    block_by_handle: HashMap<u64, usize>,
    model_space: u64,
    paper_space: u64,
    /// Fonts the texts refer to, interned as the geometry is built.
    fonts: std::sync::Mutex<Vec<FontSpec>>,
    /// Folders searched for SHX fonts, and what was found there (by
    /// normalised file stem), built on first use.
    shx_dirs: Vec<(PathBuf, usize)>,
    shx_index: std::sync::OnceLock<ShxIndex>,
    shx_cache: std::sync::Mutex<HashMap<String, Option<Arc<ShxFont>>>>,
    /// Dash patterns by linetype record handle (continuous ones are absent).
    patterns: HashMap<u64, Arc<Pattern>>,
    /// LTSCALE, and whether paper-space viewports keep patterns at paper size
    /// (PSLTSCALE).
    ltscale: f64,
    psltscale: bool,
}

/// The primitives of one layout.
#[derive(Default, Clone)]
pub struct Geometry {
    /// The shapes, in drawing order (surfaces from `tri_start` on).
    pub prims: Vec<Prim>,
    /// The pictures of OLE frames (see [`crate::picture`]), drawn over the
    /// primitives by the GPU.
    pub pictures: Vec<crate::picture::Picture>,
    /// With [`Document::build_heights`]: the height of each point of the
    /// 3D lines and points, by index into `prims` (one value for a point).
    pub heights: Vec<(usize, Vec<f64>)>,
    /// The lowest and highest world height of the 3D lines drawn (`None`
    /// when there are none: a flat drawing).
    pub z_range: Option<[f64; 2]>,
    /// `[min_x, min_y, max_x, max_y]` of everything drawn, or `None` when nothing is.
    pub bounds: Option<[f64; 4]>,
    /// The range of depths (toward the viewer) of the 3D geometry, in the
    /// view it was built for: where to put the pivot when the angle changes.
    pub depth: Option<[f64; 2]>,
    /// Shaded surfaces: the primitives from this index on are triangles to
    /// draw with a depth buffer (in any order); `prims.len()` if none.
    pub tri_start: usize,
    /// Per triangle from `tri_start`, the clip-space depth of its three
    /// corners (-1 near, 1 far).
    pub tri_z: Vec<f32>,
    /// The surfaces and 3D lines, drawn by the GPU from [`WorldScene`] (not
    /// among `prims`).
    pub world: Option<WorldView>,
    /// The recording `prims` were turned from (see [`crate::turn`]), in the
    /// same order: the GPU can turn them itself.
    pub turn: Option<Arc<crate::turn::Template>>,
    /// Entities drawn per layer (index = layer index).
    pub layer_counts: Vec<usize>,
    /// Problems found while building this view.
    pub diagnostics: Vec<Diagnostic>,
    /// With [`Document::set_lazy_shx`]: the SHX fonts of the texts that are
    /// drawn as strokes when drawn (empty otherwise).
    pub shx: crate::shx_text::ShxFonts,
}

impl Geometry {
    /// The primitives drawn, including the GPU's surfaces and lines.
    pub fn primitive_count(&self) -> usize {
        self.prims.len() + self.world.as_ref().map_or(0, |w| w.count())
    }

    /// Whether the drawing has depth: its points do not all lie in one plane
    /// parallel to the view's ground (a 3D solid, a mesh, a tilted block).
    pub fn is_3d(&self) -> bool {
        let Some([lo, hi]) = self.depth else {
            return false;
        };
        let extent = self
            .bounds
            .map_or(1.0, |b| (b[2] - b[0]).abs().max((b[3] - b[1]).abs()))
            .max(1.0);
        hi - lo > 1e-6 * extent
    }
}

fn cm_rgb(c: &CmColor) -> u32 {
    match c.rgb >> 24 {
        0xC2 => c.rgb & 0xFF_FFFF,
        _ => {
            let i = behin_dwg::dxf::header::cmc_index(c).unsigned_abs();
            if i == 7 {
                FOREGROUND
            } else if (1..=255).contains(&i) {
                aci::rgb(i as u8)
            } else {
                FOREGROUND
            }
        }
    }
}

/// The RGB of a colour index the model gives one of its entities (a face of
/// a solid): an AutoCAD colour index, 256 for "by layer" and 257 for "by
/// block" (both of which take the entity's own colour).
fn aci_rgb(index: u32) -> Option<u32> {
    if index & behin_dwg::acis::RGB_FLAG != 0 {
        return Some(index & 0xFF_FFFF);
    }
    (1..=255).contains(&index).then(|| aci::rgb(index as u8))
}

/// Whether an entity's colour is the one `v` names (see [`Document::has_property`]).
fn colour_is(c: &behin_dwg::objects::EntityColor, v: &str) -> bool {
    let raw = c.raw as u16;
    if let Some(hex) = v.strip_prefix('#') {
        return raw & behin_dwg::objects::EntityColor::HAS_RGB != 0
            && u32::from_str_radix(hex, 16).is_ok_and(|x| x == c.rgb);
    }
    match v {
        "bylayer" => c.raw == 256,
        "byblock" => c.raw == 0,
        _ => v
            .parse::<i16>()
            .is_ok_and(|n| n > 0 && c.raw == n && raw < 256),
    }
}

impl Document {
    /// `shx_dirs`: extra folders to look for SHX fonts in, besides the
    /// drawing's own folder (and its `fonts` subfolder) and the user's
    /// font folder.
    pub fn open(
        path: &Path,
        shx_dirs: &[PathBuf],
        progress: Option<&LoadProgress>,
    ) -> Result<Document, String> {
        if let Some(p) = progress {
            p.set(LoadStep::Reading, 0, 1);
        }
        let data = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
        // (folder, how many levels below it to look). The drawing's own
        // folder is often a crowded one (Downloads): only its top level.
        let mut dirs: Vec<(PathBuf, usize)> = Vec::new();
        if let Some(parent) = path.parent() {
            dirs.push((parent.to_path_buf(), 0));
            dirs.push((parent.join("fonts"), 2));
            dirs.push((parent.join("Fonts"), 2));
        }
        dirs.extend(shx_dirs.iter().map(|d| (d.clone(), 3)));
        Document::from_bytes(&data, dirs, progress)
    }

    /// [`Document::open`] for a file already in memory (DWG or DXF, told
    /// apart by content). With no drawing folder, SHX fonts are looked for
    /// only in `shx_dirs` and the user's font folder.
    pub fn open_bytes(
        data: &[u8],
        shx_dirs: &[PathBuf],
        progress: Option<&LoadProgress>,
    ) -> Result<Document, String> {
        if let Some(p) = progress {
            p.set(LoadStep::Reading, 0, 1);
        }
        let dirs = shx_dirs.iter().map(|d| (d.clone(), 3)).collect();
        Document::from_bytes(data, dirs, progress)
    }

    /// Decode a DWG or DXF file (told apart by content).
    fn from_bytes(
        data: &[u8],
        mut shx_dirs: Vec<(PathBuf, usize)>,
        progress: Option<&LoadProgress>,
    ) -> Result<Document, String> {
        shx_dirs.extend(default_shx_dirs().into_iter().map(|d| (d, 3)));
        let mut diagnostics = Vec::new();
        let (drawing, format) = if data.starts_with(b"AC10") {
            let mut report = |st: behin_dwg::LoadStage, done: usize, total: usize| {
                if let Some(p) = progress {
                    let step = match st {
                        behin_dwg::LoadStage::Container => LoadStep::Container,
                        behin_dwg::LoadStage::Sections => LoadStep::Sections,
                        behin_dwg::LoadStage::Objects => LoadStep::Objects,
                        // A stage this renderer does not know yet: show the last step.
                        _ => LoadStep::Objects,
                    };
                    p.set(step, done, total);
                }
            };
            let mut drawing = Drawing::from_bytes_with_progress(data, &mut report)
                .map_err(|e| format!("not a readable DWG file: {e}"))?;
            // Decoded: the raw objects (tens of MB on a big drawing) are not
            // read again; writing needs only what precedes them.
            drawing.release_object_bytes();
            (drawing, "DWG")
        } else {
            if let Some(p) = progress {
                p.set_fraction(LoadStep::Converting, 0.0);
            }
            if !behin_dwg::dxf::read::is_dxf(data) {
                return Err(behin_dwg::dxf::read::not_a_drawing(data));
            }
            let opts = behin_dwg::dxf::read::ReadOptions::default();
            // The text is read, then the objects built: both report as they go.
            let mut report_fraction = |f: f64| {
                if let Some(p) = progress {
                    p.set_fraction(LoadStep::Converting, f);
                }
            };
            let (d, report) =
                behin_dwg::dxf::read::read_with_progress(data, &opts, &mut report_fraction)
                    .map_err(|e| format!("not a readable DXF file: {e}"))?;
            for (ty, n) in &report.skipped {
                diagnostics.push(Diagnostic::new(
                    Severity::Warning,
                    format!("{n} × {ty} in the DXF cannot be converted yet and were left out"),
                ));
            }
            for w in &report.warnings {
                diagnostics.push(Diagnostic::new(Severity::Warning, w.clone()));
            }
            (d, "DXF")
        };
        if let Some(p) = progress {
            p.set(LoadStep::Indexing, 0, 1);
        }
        let mut doc = Document::new(drawing, format, diagnostics, shx_dirs);
        doc.file_bytes = data.len();
        Ok(doc)
    }

    fn new(
        drawing: Drawing,
        format: &'static str,
        mut diagnostics: Vec<Diagnostic>,
        shx_dirs: Vec<(PathBuf, usize)>,
    ) -> Document {
        let drawing = Arc::new(drawing);
        let handle_of = |name: &str| drawing.header.handle(name).map_or(0, |h| h.value);
        let model_space = handle_of("BLOCK_RECORD_MODEL_SPACE");
        let paper_space = handle_of("BLOCK_RECORD_PAPER_SPACE");

        let mut layers = Vec::new();
        let mut layer_by_handle = HashMap::new();
        let mut block_by_handle = HashMap::new();
        let mut by_owner: HashMap<u64, Vec<usize>> = HashMap::new();
        let mut layouts = Vec::new();
        let ltype_name = |h: HandleRef, from: u64| -> String {
            h.resolve(Handle(from))
                .and_then(|h| drawing.object(h))
                .and_then(|o| match &o.data {
                    ObjectData::Ltype(l) => Some(l.entry.name.clone()),
                    _ => None,
                })
                .unwrap_or_default()
        };
        for (i, o) in drawing.objects.iter().enumerate() {
            match &o.data {
                ObjectData::Layer(l) => {
                    let v2000 = drawing.version >= behin_dwg::Version::R2000;
                    let (frozen, off, locked) = if v2000 {
                        (l.values & 1 != 0, l.values & 2 != 0, l.values & 8 != 0)
                    } else {
                        (l.r13_flags[0], l.r13_flags[1], l.r13_flags[3])
                    };
                    // A negative colour index also means "off" (R13/R14, DXF).
                    let off = off || (l.color.index < 0);
                    layer_by_handle.insert(o.handle.value, layers.len());
                    layers.push(LayerInfo {
                        handle: o.handle.value,
                        name: l.entry.name.clone(),
                        color: cm_rgb(&l.color),
                        on: !off,
                        frozen,
                        locked,
                        linetype: ltype_name(l.linetype, o.handle.value),
                        linetype_handle: l
                            .linetype
                            .resolve(Handle(o.handle.value))
                            .map_or(0, |h| h.0),
                    });
                }
                ObjectData::BlockHeader(b) => {
                    block_by_handle.insert(o.handle.value, i);
                    let n = b.entry.name.to_ascii_lowercase();
                    if n.starts_with("*model_space") || n.starts_with("*paper_space") {
                        layouts.push((
                            n.starts_with("*model_space"),
                            b.entry.name.clone(),
                            o.handle.value,
                        ));
                    }
                }
                _ => {}
            }
            if let Common::Entity(e) = &o.common {
                // Entities that name no owner (DXF without block records) are
                // in model space.
                let owner = match e.entmode {
                    1 => paper_space,
                    2 => model_space,
                    _ => e
                        .owner
                        .and_then(|r| r.resolve(Handle(o.handle.value)))
                        .map_or(model_space, |h| h.0),
                };
                by_owner.entry(owner).or_default().push(i);
            }
        }
        // Some writers name the BLOCK entity (not the block record) as the
        // owner. Entities owned by a BLOCK are those of the record of the
        // same name.
        let mut repaired = 0;
        let strays: Vec<u64> = by_owner
            .keys()
            .copied()
            .filter(|k| !block_by_handle.contains_key(k) && *k != model_space && *k != paper_space)
            .collect();
        for k in strays {
            let record = drawing.object(Handle(k)).and_then(|o| match &o.data {
                ObjectData::Block(b) => block_by_handle.iter().find_map(|(&h, &i)| {
                    matches!(&drawing.objects[i].data,
                        ObjectData::BlockHeader(bh) if bh.entry.name.eq_ignore_ascii_case(&b.name))
                    .then_some(h)
                }),
                _ => None,
            });
            // Vertices and attributes are owned by their polyline or insert and
            // are drawn through it. Leave them there; report only what no
            // parent draws.
            if record.is_none()
                && drawing
                    .object(Handle(k))
                    .is_some_and(|o| o.common.is_entity())
            {
                let loose = by_owner[&k]
                    .iter()
                    .filter(|&&i| {
                        !matches!(
                            drawing.objects[i].data,
                            ObjectData::Vertex2d(_)
                                | ObjectData::Vertex3d(_)
                                | ObjectData::VertexPfaceFace(_)
                                | ObjectData::Attrib(_)
                                | ObjectData::Seqend(_)
                        )
                    })
                    .count();
                if loose > 0 {
                    diagnostics.push(Diagnostic::new(
                        Severity::Warning,
                        format!(
                            "{loose} entities are owned by entity {k:X}, which does not draw them; they are not shown"
                        ),
                    ));
                }
                continue;
            }
            let list = by_owner.remove(&k).unwrap_or_default();
            match record {
                Some(r) => {
                    repaired += list.len();
                    by_owner.entry(r).or_default().extend(list);
                }
                None => {
                    // Not drawn anywhere: say so, once.
                    diagnostics.push(Diagnostic::new(
                        Severity::Warning,
                        format!(
                            "{} entities are owned by object {k:X}, which is not a block record; they are not shown",
                            list.len()
                        ),
                    ));
                }
            }
        }
        if repaired > 0 {
            diagnostics.push(Diagnostic::new(
                Severity::Warning,
                format!(
                    "{repaired} entities name a BLOCK entity as their owner instead of its block record (a writer bug); they were assigned to the record of that name"
                ),
            ));
        }
        layers.sort_by_key(|l| l.name.to_lowercase());
        let layer_by_handle = layers
            .iter()
            .enumerate()
            .map(|(i, l)| (l.handle, i))
            .collect();
        if !layouts.iter().any(|l| l.0) {
            // No *Model_Space record (an old DXF without a BLOCK_RECORD
            // table). Entities still name their owner, so take the block
            // with the most entities that nothing inserts.
            let mut referenced = HashSet::new();
            for o in &drawing.objects {
                let (r, from) = match &o.data {
                    ObjectData::Insert(i) | ObjectData::Minsert(i) => (i.block_header, o),
                    ObjectData::Table(t) => (t.insert.block_header, o),
                    ObjectData::Dimension(d) => (d.block, o),
                    _ => continue,
                };
                if let Some(h) = r.resolve(Handle(from.handle.value)) {
                    referenced.insert(h.0);
                }
            }
            let guess = by_owner
                .iter()
                .filter(|(k, _)| {
                    !referenced.contains(*k)
                        && **k != paper_space
                        && (block_by_handle.contains_key(*k) || **k == model_space)
                })
                .max_by_key(|(k, v)| (v.len(), **k))
                .map(|(k, v)| (*k, v.len()));
            let block = guess.map_or(model_space, |g| g.0);
            let name = block_by_handle
                .get(&block)
                .and_then(|&i| match &drawing.objects[i].data {
                    ObjectData::BlockHeader(b) => Some(b.entry.name.clone()),
                    _ => None,
                })
                .unwrap_or_else(|| "unowned entities".into());
            layouts.push((true, "Model".into(), block));
            diagnostics.push(Diagnostic::new(
                Severity::Warning,
                format!(
                    "the file has no model-space block record (an old DXF without a BLOCK_RECORD \
                     table); showing block \"{name}\", which holds {} entities and is not inserted anywhere",
                    guess.map_or(0, |g| g.1)
                ),
            ));
        }
        // The paper-space block records of R2004+ files are all called
        // *Paper_Space; the tab names and their order are in the LAYOUT objects.
        let mut tabs: HashMap<u64, (String, i32, Option<Sheet>)> = HashMap::new();
        for o in &drawing.objects {
            if let ObjectData::Layout(l) = &o.data
                && let Some(h) = l.paper_space_block.resolve(Handle(o.handle.value))
            {
                tabs.insert(h.0, (l.name.clone(), l.tab_order, Sheet::of(l)));
            }
        }
        // Model space first, then the paper spaces in tab order.
        layouts.sort_by_key(|(model, name, block)| {
            (
                !*model,
                tabs.get(block).map_or(i32::MAX, |t| t.1),
                name.clone(),
            )
        });
        let layouts: Vec<LayoutInfo> = layouts
            .into_iter()
            .map(|(model, name, block)| LayoutInfo {
                name: if model {
                    "Model".into()
                } else {
                    tabs.get(&block)
                        .map(|t| t.0.clone())
                        .filter(|n| !n.is_empty())
                        .unwrap_or(name)
                },
                block,
                sheet: if model {
                    None
                } else {
                    tabs.get(&block).and_then(|t| t.2)
                },
            })
            .collect();

        for (h, e) in &drawing.errors {
            diagnostics.push(
                Diagnostic::new(
                    Severity::Error,
                    format!("object {:X} could not be decoded: {e}", h.0),
                )
                .at(h.0),
            );
        }
        let unresolved = drawing
            .objects
            .iter()
            .filter(|o| matches!(o.common, Common::Unresolved))
            .count();
        if unresolved > 0 {
            diagnostics.push(Diagnostic::new(
                Severity::Warning,
                format!("{unresolved} objects have a class that is not defined in the file; they were not interpreted"),
            ));
        }
        diagnostics.insert(
            0,
            Diagnostic::new(
                Severity::Info,
                format!(
                    "{format} {:?}: {} objects, {} layers, {} layouts",
                    drawing.version,
                    drawing.objects.len(),
                    layers.len(),
                    layouts.len()
                ),
            ),
        );
        let mut patterns = HashMap::new();
        for o in &drawing.objects {
            if let ObjectData::Ltype(l) = &o.data {
                let dashes: Vec<f64> = l.dashes.iter().map(|d| d.length).collect();
                let total: f64 = dashes.iter().map(|d| d.abs()).sum();
                if dashes.len() >= 2 && total.is_finite() && total > 0.0 {
                    patterns.insert(o.handle.value, Arc::new(Pattern { dashes, total }));
                }
            }
        }
        // Draw order: a SORTENTSTABLE lists (sort key, entity) pairs for one
        // block; entities are drawn in ascending key order, and one the table
        // does not mention is keyed by its own handle. Stable, so equal keys
        // keep file order.
        for o in &drawing.objects {
            let ObjectData::SortEntsTable(t) = &o.data else {
                continue;
            };
            let at = Handle(o.handle.value);
            let Some(block) = t.owner_block.resolve(at) else {
                continue;
            };
            let Some(list) = by_owner.get_mut(&block.0) else {
                continue;
            };
            let keys: HashMap<u64, u64> = t
                .entries
                .iter()
                .filter_map(|(sort, ent)| {
                    let e = ent.resolve(at)?.0;
                    let k = sort.resolve(at).map_or(sort.value, |h| h.0);
                    Some((e, k))
                })
                .collect();
            list.sort_by_key(|&i| {
                let h = drawing.objects[i].handle.value;
                keys.get(&h).copied().unwrap_or(h)
            });
        }
        let ltscale = drawing
            .header
            .f64("LTSCALE")
            .filter(|v| v.is_finite() && *v > 0.0)
            .unwrap_or(1.0);
        let psltscale = drawing.header.int("PSLTSCALE").is_none_or(|v| v != 0);
        let (materials, material_names, material_alpha): (
            HashMap<u64, u32>,
            HashMap<u64, String>,
            HashMap<u64, u8>,
        ) = {
            let ctx = behin_dwg::bits::Ctx::new(drawing.version);
            let read: Vec<(u64, ent::Material)> = drawing
                .objects
                .iter()
                .filter(|o| o.type_name == "MATERIAL")
                .filter_map(|o| Some((o.handle.value, ent::Material::from_rest(&o.rest, ctx)?)))
                .collect();
            // A texture's family colour replaces the diffuse colour, which is
            // a grey default for these materials (see `texture`).
            let colours = read
                .iter()
                .filter_map(|(h, m)| {
                    let texture = m.diffuse_map.as_deref().and_then(crate::texture::colour);
                    Some((*h, texture.or(m.diffuse)?))
                })
                .collect();
            let alpha = read
                .iter()
                .filter(|(_, m)| m.opacity.is_finite() && (0.0..1.0).contains(&m.opacity))
                .map(|(h, m)| (*h, (m.opacity * 255.0).round().clamp(1.0, 254.0) as u8))
                .collect();
            let names = read.into_iter().map(|(h, m)| (h, m.name)).collect();
            (colours, names, alpha)
        };
        let mesh_lines = mesh_duplicate_lines(&drawing, &by_owner);
        Document {
            drawing,
            format,
            file_bytes: 0,
            layers,
            layouts,
            diagnostics,
            materials,
            material_names,
            material_alpha,
            modeller: std::sync::OnceLock::new(),
            tess_cache: Default::default(),
            tess_tris: Default::default(),
            tess_counts: Default::default(),
            has_surface: Default::default(),
            detail_floor: Default::default(),
            lazy_shx: Default::default(),
            wire_cache: Default::default(),
            world_cache: Default::default(),
            turn_cache: Default::default(),
            only: Default::default(),
            only_parts: Default::default(),
            hidden_parts: Default::default(),
            model_cache: Default::default(),
            layer_by_handle,
            mesh_lines,
            by_owner,
            block_by_handle,
            model_space,
            paper_space,
            fonts: std::sync::Mutex::new(vec![FontSpec::default()]),
            shx_dirs,
            shx_index: std::sync::OnceLock::new(),
            shx_cache: std::sync::Mutex::new(HashMap::new()),
            patterns,
            ltscale,
            psltscale,
        }
    }

    /// The id of a font, adding it on first use.
    fn font_id(&self, spec: FontSpec) -> u16 {
        let mut f = self.fonts.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(i) = f.iter().position(|s| *s == spec) {
            return i as u16;
        }
        f.push(spec);
        (f.len() - 1).min(u16::MAX as usize) as u16
    }

    /// The name of a font by id (see [`TextStyle::font`]).
    fn font_name(&self, id: u16) -> String {
        let f = self.fonts.lock().unwrap_or_else(|e| e.into_inner());
        f.get(id as usize)
            .map(|s| s.name.clone())
            .unwrap_or_default()
    }

    /// The SHX font of that name, if one is found in the search folders. A
    /// name with a TrueType extension is never an SHX font.
    pub fn shx_font(&self, name: &str) -> Option<Arc<ShxFont>> {
        let lower = name.trim().to_ascii_lowercase();
        if lower.is_empty() || [".ttf", ".otf", ".ttc"].iter().any(|e| lower.ends_with(e)) {
            return None;
        }
        let key = font_key(&lower);
        let mut cache = self.shx_cache.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(f) = cache.get(&key) {
            return f.clone();
        }
        let font = self
            .shx_index()
            .get(&lower)
            .and_then(|p| match std::fs::read(p) {
                Ok(d) => ShxFont::parse(&d).map(Arc::new).or_else(|| {
                    eprintln!("{}: not a readable SHX font", p.display());
                    None
                }),
                Err(e) => {
                    eprintln!("{}: {e}", p.display());
                    None
                }
            });
        cache.insert(key, font.clone());
        font
    }

    fn shx_index(&self) -> &ShxIndex {
        self.shx_index.get_or_init(|| index_shx(&self.shx_dirs))
    }

    /// Where an SHX font was found (for display).
    pub fn shx_path(&self, name: &str) -> Option<PathBuf> {
        self.shx_font(name)?;
        self.shx_index()
            .get(&name.trim().to_ascii_lowercase())
            .cloned()
    }

    /// The fonts used so far, by id (see [`TextStyle::font`]).
    pub fn font_specs(&self) -> Vec<FontSpec> {
        self.fonts.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    /// Whether the object `handle` has a property that contains `value` (case
    /// insensitive). Keys: `type`, `layer`, `color` (`#rrggbb`, an ACI number,
    /// `bylayer` or `byblock`) and `material`. `None` for an unknown key or an
    /// object that is not there.
    pub fn has_property(&self, handle: u64, key: &str, value: &str) -> Option<bool> {
        let o = self.object(handle)?;
        let v = value.to_lowercase();
        match key {
            "type" => Some(o.type_name.to_lowercase().contains(&v)),
            "layer" | "color" | "material" => {
                let Common::Entity(e) = &o.common else {
                    return Some(false);
                };
                Some(match key {
                    "layer" => self
                        .layer_index(e, handle)
                        .is_some_and(|i| self.layers[i].name.to_lowercase().contains(&v)),
                    "color" => colour_is(&e.color, &v),
                    _ => e
                        .material
                        .and_then(|m| m.resolve(Handle(handle)))
                        .is_some_and(|m| {
                            self.material_names
                                .get(&m.0)
                                .is_some_and(|n| n.to_lowercase().contains(&v))
                        }),
                })
            }
            _ => None,
        }
    }

    /// The object with this handle, or `None` when the drawing has none.
    pub fn object(&self, handle: u64) -> Option<&Object> {
        self.drawing.object(Handle(handle))
    }

    /// The objects an object owns, in file order (an old-style polyline's
    /// vertices).
    pub fn children_of(&self, owner: u64) -> impl Iterator<Item = &Object> {
        self.by_owner
            .get(&owner)
            .into_iter()
            .flatten()
            .map(|&i| &self.drawing.objects[i])
    }

    /// Name of the table record (layer, linetype, style, block) behind a handle.
    pub fn table_name(&self, r: HandleRef, from: u64) -> Option<String> {
        let o = r
            .resolve(Handle(from))
            .and_then(|h| self.drawing.object(h))?;
        match &o.data {
            ObjectData::Layer(l) => Some(l.entry.name.clone()),
            ObjectData::Ltype(l) => Some(l.entry.name.clone()),
            ObjectData::Style(s) => Some(s.entry.name.clone()),
            ObjectData::BlockHeader(b) => Some(b.entry.name.clone()),
            ObjectData::DimStyle(d) => Some(d.entry.name.clone()),
            _ => None,
        }
    }

    /// The block a top-level entity inserts (an INSERT's block, a
    /// dimension's geometry block).
    fn inserted_block(&self, o: &Object) -> Option<u64> {
        let (r, from) = match &o.data {
            ObjectData::Insert(i) | ObjectData::Minsert(i) => (i.block_header, o.handle.value),
            ObjectData::Table(t) => (t.insert.block_header, o.handle.value),
            ObjectData::Dimension(d) => (d.block, o.handle.value),
            _ => return None,
        };
        r.resolve(Handle(from)).map(|h| h.0)
    }

    /// The block definitions drawn by these top-level entities, through any
    /// depth of nested inserts.
    pub fn blocks_used(&self, tops: &HashSet<u64>) -> HashSet<u64> {
        let mut seen: HashSet<u64> = HashSet::new();
        let mut stack: Vec<u64> = tops
            .iter()
            .filter_map(|&t| self.object(t).and_then(|o| self.inserted_block(o)))
            .collect();
        while let Some(b) = stack.pop() {
            if !seen.insert(b) {
                continue;
            }
            for &i in self.by_owner.get(&b).into_iter().flatten() {
                if let Some(n) = self.inserted_block(&self.drawing.objects[i]) {
                    stack.push(n);
                }
            }
        }
        seen
    }

    /// Which of the top-level entities draw `block`, directly or through
    /// nested blocks.
    pub fn block_users(&self, block: u64, tops: &HashSet<u64>) -> HashSet<u64> {
        fn reaches(
            doc: &Document,
            from: u64,
            target: u64,
            memo: &mut HashMap<u64, bool>,
            stack: &mut Vec<u64>,
        ) -> bool {
            if from == target {
                return true;
            }
            if let Some(&v) = memo.get(&from) {
                return v;
            }
            if stack.contains(&from) {
                return false;
            }
            stack.push(from);
            let mut found = false;
            for &i in doc.by_owner.get(&from).into_iter().flatten() {
                if let Some(b) = doc.inserted_block(&doc.drawing.objects[i])
                    && reaches(doc, b, target, memo, stack)
                {
                    found = true;
                    break;
                }
            }
            stack.pop();
            memo.insert(from, found);
            found
        }
        let mut memo = HashMap::new();
        tops.iter()
            .copied()
            .filter(|&t| {
                self.object(t)
                    .and_then(|o| self.inserted_block(o))
                    .is_some_and(|b| reaches(self, b, block, &mut memo, &mut Vec::new()))
            })
            .collect()
    }

    /// Every object of the file as a tree: the layouts with their entities
    /// grouped by type, the block definitions, the symbol tables, the other
    /// objects, and what could not be decoded.
    /// A row without an object behind it.
    fn info_row(t: &mut Tree, parent: usize, label: String) {
        let n = t.add(label, None, None);
        t.link(parent, n);
    }

    /// File information, summary, application and header variables.
    fn tree_header(&self, t: &mut Tree) {
        use behin_dwg::sections::Value as V;
        use behin_dwg::sections::info::{AppInfo, SummaryInfo};
        use behin_dwg::text::Codepage;
        let dr = &self.drawing;
        let head = t.add("Header".to_string(), None, None);
        t.roots.push(head);

        let file = t.add("File".to_string(), None, None);
        t.link(head, file);
        let cp = Codepage(dr.info.codepage);
        let rows = [
            format!("Format: {} {:?}", self.format, dr.version),
            format!(
                "Version code: {}",
                String::from_utf8_lossy(dr.version.magic())
            ),
            format!(
                "Code page: {} ({})",
                cp.name().unwrap_or("unknown"),
                dr.info.codepage
            ),
            format!("Size: {} bytes", self.file_bytes),
            format!(
                "Written by application version: {}.{}",
                dr.info.app_version, dr.info.app_maint_version
            ),
            format!("Maintenance version: {}", dr.info.maint_version),
            format!("Objects: {}", dr.objects.len()),
            format!("Classes: {}", dr.classes.classes.len()),
            format!("Undecodable objects: {}", dr.errors.len()),
        ];
        for r in rows {
            Self::info_row(t, file, r);
        }

        // Julian day number and milliseconds to "YYYY-MM-DD HH:MM:SS".
        let date = |d: behin_dwg::sections::info::JulianDate| -> String {
            if d.day <= 0 {
                return "-".to_string();
            }
            let j = i64::from(d.day) + 32044;
            let g = j / 146_097;
            let dg = j % 146_097;
            let c = (dg / 36_524 + 1) * 3 / 4;
            let dc = dg - c * 36_524;
            let b = dc / 1461;
            let db = dc % 1461;
            let a = (db / 365 + 1) * 3 / 4;
            let da = db - a * 365;
            let y = g * 400 + c * 100 + b * 4 + a;
            let m = (da * 5 + 308) / 153 - 2;
            let day = da - (m + 4) * 153 / 5 + 122;
            let year = y - 4800 + (m + 2) / 12;
            let month = (m + 2) % 12 + 1;
            let dayno = day + 1;
            let s = d.ms / 1000;
            format!(
                "{year:04}-{month:02}-{dayno:02} {:02}:{:02}:{:02}",
                s / 3600,
                s / 60 % 60,
                s % 60
            )
        };
        if let Some(Ok(si)) = dr
            .section("AcDb:SummaryInfo")
            .map(|d| SummaryInfo::read(d, dr.version, cp))
        {
            let g = t.add("Summary".to_string(), None, None);
            t.link(head, g);
            let mut rows: Vec<(String, String)> = vec![
                ("Title".into(), si.title.clone()),
                ("Subject".into(), si.subject.clone()),
                ("Author".into(), si.author.clone()),
                ("Keywords".into(), si.keywords.clone()),
                ("Comments".into(), si.comments.clone()),
                ("Last saved by".into(), si.last_saved_by.clone()),
                ("Revision".into(), si.revision_number.clone()),
                ("Hyperlink base".into(), si.hyperlink_base.clone()),
            ];
            rows.retain(|(_, v)| !v.is_empty());
            for (k, v) in rows {
                Self::info_row(t, g, format!("{k}: {v}"));
            }
            Self::info_row(t, g, format!("Created: {}", date(si.created)));
            Self::info_row(t, g, format!("Modified: {}", date(si.modified)));
            for (k, v) in &si.properties {
                Self::info_row(t, g, format!("{k}: {v}"));
            }
        }
        if let Some(Ok(app)) = dr
            .section("AcDb:AppInfo")
            .map(|d| AppInfo::read(d, dr.version, cp))
        {
            let g = t.add("Application".to_string(), None, None);
            t.link(head, g);
            for (k, v) in [
                ("Name", app.name.clone()),
                ("Version", app.version.clone()),
                ("Product", app.product.clone()),
                ("Comment", app.comment.clone()),
            ] {
                if !v.is_empty() {
                    Self::info_row(t, g, format!("{k}: {v}"));
                }
            }
        }

        // Header variables.
        let vars = t.add(format!("Variables ({})", dr.header.vars.len()), None, None);
        t.link(head, vars);
        let num = |v: f64| {
            let s = format!("{v:.6}");
            let s = s.trim_end_matches('0').trim_end_matches('.');
            if s.is_empty() || s == "-" {
                "0".to_string()
            } else {
                s.to_string()
            }
        };
        for (name, v) in &dr.header.vars {
            let text = match v {
                V::Bool(b) => b.to_string(),
                V::Byte(x) => x.to_string(),
                V::Short(x) => x.to_string(),
                V::Long(x) => x.to_string(),
                V::LongLong(x) => x.to_string(),
                V::Double(x) => num(*x),
                V::Point2(p) => format!("({}, {})", num(p.x), num(p.y)),
                V::Point3(p) => format!("({}, {}, {})", num(p.x), num(p.y), num(p.z)),
                V::Text(x) => format!("{x:?}"),
                V::Handle(h) => {
                    let abs = h.resolve(Handle(0)).map_or(h.value, |x| x.0);
                    match self.table_name(*h, 0) {
                        Some(n) => format!("{n} ({abs:X})"),
                        None => format!("{abs:X}"),
                    }
                }
                V::Color(c) => format!("index {} rgb {:06X}", c.index, c.rgb & 0xFF_FFFF),
            };
            let node = t.add(format!("{name} = {text}"), None, None);
            t.link(vars, node);
        }
    }

    /// Counts of entities and objects by type, and the drawing's extents.
    fn tree_statistics(&self, t: &mut Tree, extents: &[Option<[f64; 4]>]) {
        use behin_dwg::sections::Value as V;
        let dr = &self.drawing;
        let stats = t.add("Statistics".to_string(), None, None);
        t.roots.push(stats);

        // Which block record holds each entity (a vertex or attribute counts
        // with the entity that owns it).
        let mut owner_of: HashMap<u64, u64> = HashMap::new();
        for (&owner, idxs) in &self.by_owner {
            for &i in idxs {
                owner_of.insert(dr.objects[i].handle.value, owner);
            }
        }
        let layout_blocks: HashSet<u64> = self.layouts.iter().map(|l| l.block).collect();
        let container = |mut h: u64| -> Option<u64> {
            for _ in 0..8 {
                let o = *owner_of.get(&h)?;
                if self.block_by_handle.contains_key(&o) || o == self.model_space {
                    return Some(o);
                }
                h = o;
            }
            None
        };
        let mut all: BTreeMap<String, usize> = BTreeMap::new();
        let mut in_layouts: BTreeMap<String, usize> = BTreeMap::new();
        let mut in_blocks: BTreeMap<String, usize> = BTreeMap::new();
        let mut other: BTreeMap<String, usize> = BTreeMap::new();
        for o in &dr.objects {
            if o.common.is_entity() {
                *all.entry(o.type_name.clone()).or_default() += 1;
                match container(o.handle.value) {
                    Some(b) if layout_blocks.contains(&b) || b == self.model_space => {
                        *in_layouts.entry(o.type_name.clone()).or_default() += 1
                    }
                    _ => *in_blocks.entry(o.type_name.clone()).or_default() += 1,
                }
            } else {
                *other.entry(o.type_name.clone()).or_default() += 1;
            }
        }
        let group = |t: &mut Tree, parent: usize, title: &str, counts: &BTreeMap<String, usize>| {
            let total: usize = counts.values().sum();
            let g = t.add(format!("{title} ({total})"), None, None);
            t.link(parent, g);
            let mut v: Vec<(&String, &usize)> = counts.iter().collect();
            v.sort_by(|a, b| b.1.cmp(a.1).then(a.0.cmp(b.0)));
            for (name, n) in v {
                let row = t.add(format!("{name}: {n}"), None, None);
                t.link(g, row);
            }
        };
        let ents = t.add(
            format!("Entities ({})", all.values().sum::<usize>()),
            None,
            None,
        );
        t.link(stats, ents);
        group(t, ents, "All entities by type", &all);
        group(t, ents, "In layouts", &in_layouts);
        group(t, ents, "In block definitions", &in_blocks);
        group(t, stats, "Other objects by type", &other);

        // Extents: what the file says, and what is actually drawn.
        let ex = t.add("Extents".to_string(), None, None);
        t.link(stats, ex);
        let fmt_box = |lo: [f64; 3], hi: [f64; 3], z: bool| -> String {
            let p = |v: [f64; 3]| {
                if z {
                    format!("({:.3}, {:.3}, {:.3})", v[0], v[1], v[2])
                } else {
                    format!("({:.3}, {:.3})", v[0], v[1])
                }
            };
            format!(
                "{} – {}   size {:.3} × {:.3}",
                p(lo),
                p(hi),
                hi[0] - lo[0],
                hi[1] - lo[1]
            )
        };
        let point = |name: &str| -> Option<([f64; 3], bool)> {
            match dr.header.get(name)? {
                V::Point3(p) => Some(([p.x, p.y, p.z], true)),
                V::Point2(p) => Some(([p.x, p.y, 0.0], false)),
                _ => None,
            }
        };
        for (title, lo, hi) in [
            ("Model space (EXTMIN / EXTMAX)", "EXTMIN", "EXTMAX"),
            ("Paper space (PEXTMIN / PEXTMAX)", "PEXTMIN", "PEXTMAX"),
            ("Limits (LIMMIN / LIMMAX)", "LIMMIN", "LIMMAX"),
        ] {
            if let (Some((a, z)), Some((b, _))) = (point(lo), point(hi)) {
                Self::info_row(t, ex, format!("{title}: {}", fmt_box(a, b, z)));
            }
        }
        for (i, l) in self.layouts.iter().enumerate() {
            let text = match extents.get(i).copied().flatten() {
                Some(b) => fmt_box([b[0], b[1], 0.0], [b[2], b[3], 0.0], false),
                None => "nothing drawn".to_string(),
            };
            Self::info_row(t, ex, format!("Drawn in {}: {text}", l.name));
        }
    }

    /// Fonts, images, external references and file dependencies.
    fn tree_resources(&self, t: &mut Tree, font_status: &dyn Fn(&str) -> String) {
        use behin_dwg::sections::info::FileDepList;
        let dr = &self.drawing;
        let res = t.add("Resources".to_string(), None, None);
        t.roots.push(res);

        // Fonts: those the text styles name, and those set inline in MTEXT.
        let mut fonts: BTreeMap<String, (Vec<String>, Option<u64>)> = BTreeMap::new();
        for o in &dr.objects {
            if let ObjectData::Style(st) = &o.data {
                if st.font_name.is_empty() {
                    continue;
                }
                let e = fonts
                    .entry(st.font_name.to_lowercase())
                    .or_insert_with(|| (Vec::new(), Some(o.handle.value)));
                if !st.entry.name.is_empty() {
                    e.0.push(st.entry.name.clone());
                }
            }
        }
        for spec in self.font_specs().into_iter().skip(1) {
            fonts
                .entry(spec.name.to_lowercase())
                .or_insert_with(|| (vec!["(inline)".to_string()], None));
        }
        let fnode = t.add(format!("Fonts ({})", fonts.len()), None, None);
        t.link(res, fnode);
        for (name, (styles, handle)) in fonts {
            let by = if styles.is_empty() {
                String::new()
            } else {
                format!("  [{}]", styles.join(", "))
            };
            let n = t.add(
                format!("{name}{by}  —  {}", font_status(&name)),
                handle,
                None,
            );
            t.link(fnode, n);
        }

        // Image definitions.
        let images: Vec<(u64, String, bool)> = dr
            .objects
            .iter()
            .filter_map(|o| match &o.data {
                ObjectData::ImageDef(d) => Some((o.handle.value, d.file_path.clone(), d.is_loaded)),
                _ => None,
            })
            .collect();
        if !images.is_empty() {
            let g = t.add(format!("Images ({})", images.len()), None, None);
            t.link(res, g);
            for (h, path, loaded) in images {
                let n = t.add(
                    format!("{path}{}", if loaded { "" } else { "  (not loaded)" }),
                    Some(h),
                    None,
                );
                t.link(g, n);
            }
        }

        // External references.
        let xrefs: Vec<(u64, String, String)> = dr
            .objects
            .iter()
            .filter_map(|o| match &o.data {
                ObjectData::BlockHeader(b) if b.is_xref || b.is_overlaid => {
                    Some((o.handle.value, b.entry.name.clone(), b.xref_path.clone()))
                }
                _ => None,
            })
            .collect();
        if !xrefs.is_empty() {
            let g = t.add(format!("External references ({})", xrefs.len()), None, None);
            t.link(res, g);
            for (h, name, path) in xrefs {
                let n = t.add(format!("{name}  —  {path}"), Some(h), None);
                t.link(g, n);
            }
        }

        // The file's own dependency list (R2004+): fonts, images, xrefs, ...
        if let Some(Ok(deps)) = dr
            .section("AcDb:FileDepList")
            .map(|d| FileDepList::read(d, behin_dwg::text::Codepage(dr.info.codepage)))
            && !deps.files.is_empty()
        {
            let g = t.add(
                format!("File dependencies ({})", deps.files.len()),
                None,
                None,
            );
            t.link(res, g);
            for f in &deps.files {
                let feature = deps
                    .features
                    .get(f.feature_index.max(0) as usize)
                    .cloned()
                    .unwrap_or_default();
                let name = if f.found_path.is_empty() {
                    &f.full_filename
                } else {
                    &f.found_path
                };
                let n = t.add(format!("{feature}  {name}"), None, None);
                t.link(g, n);
            }
        }
    }

    /// `font_status` describes what a font name resolved to (installed,
    /// substituted, an SHX file...), for the resources list.
    ///
    /// `extents` are the bounds of what is drawn in each layout, by layout
    /// index (`None` where not computed).
    pub fn tree(&self, font_status: &dyn Fn(&str) -> String, extents: &[Option<[f64; 4]>]) -> Tree {
        let mut t = Tree::default();
        let dr = &self.drawing;
        self.tree_header(&mut t);
        self.tree_statistics(&mut t, extents);

        // One entity row: "LINE 1F  layer  extra".
        let entity_row = |o: &Object| -> String {
            let own = o.handle.value;
            let layer = match &o.common {
                Common::Entity(e) => self
                    .layer_index(e, own)
                    .map(|i| self.layers[i].name.clone())
                    .unwrap_or_default(),
                _ => String::new(),
            };
            let extra = match &o.data {
                ObjectData::Text(x) => x.value.clone(),
                ObjectData::Attrib(a) => format!("{} = {}", a.tag, a.text.value),
                ObjectData::Attdef(a) => a.attrib.tag.clone(),
                ObjectData::Mtext(m) => m.text.replace("\\P", " ").replace('\n', " "),
                ObjectData::Insert(i) | ObjectData::Minsert(i) => self
                    .table_name(i.block_header, own)
                    .map(|n| format!("→ {n}"))
                    .unwrap_or_default(),
                _ => String::new(),
            };
            let mut label = format!("{} {:X}", o.type_name, own);
            if !layer.is_empty() {
                label.push_str(&format!("  [{layer}]"));
            }
            if !extra.is_empty() {
                let short: String = extra.chars().take(40).collect();
                label.push_str(&format!("  {short}"));
            }
            label
        };
        // The drawable entities of a block record, grouped by type.
        let sub = |o: &Object| {
            matches!(
                o.data,
                ObjectData::Block(_)
                    | ObjectData::Endblk(_)
                    | ObjectData::Seqend(_)
                    | ObjectData::Vertex2d(_)
                    | ObjectData::Vertex3d(_)
                    | ObjectData::VertexPfaceFace(_)
                    | ObjectData::Attrib(_)
            )
        };
        let add_entities = |t: &mut Tree, parent: usize, block: u64, layout: Option<usize>| {
            let mut groups: BTreeMap<String, Vec<usize>> = BTreeMap::new();
            for &i in self.by_owner.get(&block).into_iter().flatten() {
                let o = &dr.objects[i];
                if !sub(o) {
                    groups.entry(o.type_name.clone()).or_default().push(i);
                }
            }
            let total: usize = groups.values().map(Vec::len).sum();
            for (ty, items) in groups {
                let g = t.add(format!("{ty}  ({})", items.len()), None, layout);
                t.link(parent, g);
                for i in items {
                    let o = &dr.objects[i];
                    let n = t.add(entity_row(o), Some(o.handle.value), layout);
                    t.link(g, n);
                }
            }
            total
        };

        // Layouts.
        let layouts = t.add(format!("Layouts ({})", self.layouts.len()), None, None);
        t.roots.push(layouts);
        for (li, l) in self.layouts.iter().enumerate() {
            let node = t.add(l.name.clone(), None, Some(li));
            t.link(layouts, node);
            let n = add_entities(&mut t, node, l.block, Some(li));
            t.nodes[node].label = format!("{}  ({n} entities)", l.name);
        }

        // Block definitions (not the layouts' own records).
        let layout_blocks: HashSet<u64> = self.layouts.iter().map(|l| l.block).collect();
        let mut blocks: Vec<(String, u64)> = self
            .block_by_handle
            .iter()
            .filter(|(h, _)| !layout_blocks.contains(h))
            .filter_map(|(&h, &i)| match &dr.objects[i].data {
                ObjectData::BlockHeader(b) => Some((b.entry.name.clone(), h)),
                _ => None,
            })
            .collect();
        blocks.sort_by_key(|(n, h)| (n.starts_with('*'), n.to_lowercase(), *h));
        let named: Vec<&(String, u64)> =
            blocks.iter().filter(|(n, _)| !n.starts_with('*')).collect();
        let anon: Vec<&(String, u64)> = blocks.iter().filter(|(n, _)| n.starts_with('*')).collect();
        let bnode = t.add(format!("Blocks ({})", named.len()), None, None);
        t.roots.push(bnode);
        for (name, h) in named {
            let node = t.add(name.clone(), Some(*h), None);
            t.link(bnode, node);
            let n = add_entities(&mut t, node, *h, None);
            t.nodes[node].label = format!("{name}  ({n})");
        }
        if !anon.is_empty() {
            let anode = t.add(format!("Anonymous blocks ({})", anon.len()), None, None);
            t.link(bnode, anode);
            for (name, h) in anon {
                let node = t.add(name.clone(), Some(*h), None);
                t.link(anode, node);
                let n = add_entities(&mut t, node, *h, None);
                t.nodes[node].label = format!("{name}  ({n})");
            }
        }

        // Symbol tables.
        let tables = t.add("Tables".to_string(), None, None);
        t.roots.push(tables);
        let mut groups: BTreeMap<&'static str, Vec<(String, u64)>> = BTreeMap::new();
        let mut table_handles: HashSet<u64> = HashSet::new();
        for o in &dr.objects {
            let (group, name) = match &o.data {
                ObjectData::Layer(l) => ("Layers", l.entry.name.clone()),
                ObjectData::Ltype(l) => ("Linetypes", l.entry.name.clone()),
                ObjectData::Style(x) => ("Text styles", x.entry.name.clone()),
                ObjectData::DimStyle(x) => ("Dimension styles", x.entry.name.clone()),
                ObjectData::View(x) => ("Views", x.entry.name.clone()),
                ObjectData::Ucs(x) => ("UCS", x.entry.name.clone()),
                ObjectData::Vport(x) => ("Viewports", x.entry.name.clone()),
                ObjectData::Appid(x) => ("Application IDs", x.entry.name.clone()),
                _ => continue,
            };
            table_handles.insert(o.handle.value);
            groups
                .entry(group)
                .or_default()
                .push((name, o.handle.value));
        }
        for (g, mut items) in groups {
            items.sort_by_key(|(n, h)| (n.to_lowercase(), *h));
            let gn = t.add(format!("{g} ({})", items.len()), None, None);
            t.link(tables, gn);
            for (name, h) in items {
                let n = t.add(format!("{name}  {h:X}"), Some(h), None);
                t.link(gn, n);
            }
        }

        self.tree_resources(&mut t, font_status);

        // The remaining objects: dictionaries, layouts, styles, ...
        let mut by_type: BTreeMap<String, Vec<usize>> = BTreeMap::new();
        for (i, o) in dr.objects.iter().enumerate() {
            let skip = o.common.is_entity()
                || table_handles.contains(&o.handle.value)
                || self.block_by_handle.contains_key(&o.handle.value)
                || o.type_name.ends_with("_CONTROL");
            if !skip {
                by_type.entry(o.type_name.clone()).or_default().push(i);
            }
        }
        let objs = t.add(
            format!(
                "Objects ({})",
                by_type.values().map(Vec::len).sum::<usize>()
            ),
            None,
            None,
        );
        t.roots.push(objs);
        for (ty, items) in by_type {
            let g = t.add(format!("{ty}  ({})", items.len()), None, None);
            t.link(objs, g);
            for i in items {
                let o = &dr.objects[i];
                let name = match &o.data {
                    ObjectData::Layout(l) => format!("  {}", l.name),
                    ObjectData::Group(x) => format!("  {}", x.name),
                    _ => String::new(),
                };
                let n = t.add(
                    format!("{ty} {:X}{name}", o.handle.value),
                    Some(o.handle.value),
                    None,
                );
                t.link(g, n);
            }
        }

        if !dr.errors.is_empty() {
            let en = t.add(
                format!("Undecodable objects ({})", dr.errors.len()),
                None,
                None,
            );
            t.roots.push(en);
            for (h, e) in &dr.errors {
                let n = t.add(format!("{:X}  {e}", h.0), Some(h.0), None);
                t.link(en, n);
            }
        }
        t
    }

    /// Key/value summary of an object for the details panel.
    pub fn describe(&self, handle: u64) -> Option<Vec<(&'static str, String)>> {
        let o = self.object(handle)?;
        let mut rows = vec![
            ("Type", o.type_name.clone()),
            ("Handle", format!("{handle:X}")),
        ];
        if let Common::Entity(e) = &o.common {
            let own = o.handle.value;
            if let Some(i) = self.layer_index(e, own) {
                rows.push(("Layer", self.layers[i].name.clone()));
            }
            let color = match (
                e.color.raw as u16 & EntityColorFlags::RGB != 0,
                e.color.index(),
            ) {
                (true, _) => format!("#{:06X}", e.color.rgb & 0xFF_FFFF),
                (_, 256) => "BYLAYER".into(),
                (_, 0) => "BYBLOCK".into(),
                (_, i) => format!("ACI {i}"),
            };
            rows.push(("Colour", color));
            let lt = match e.ltype_flags {
                0 => "BYLAYER".into(),
                1 => "BYBLOCK".into(),
                2 => "CONTINUOUS".into(),
                _ => e
                    .ltype
                    .and_then(|r| self.table_name(r, own))
                    .unwrap_or_else(|| "?".into()),
            };
            rows.push(("Linetype", lt));
            if e.ltype_scale != 1.0 && e.ltype_scale != 0.0 {
                rows.push(("Linetype scale", format!("{}", e.ltype_scale)));
            }
            let lw = behin_dwg::dxf::header::lineweight_from_index(e.lineweight);
            rows.push((
                "Lineweight",
                match lw {
                    -1 => "BYLAYER".into(),
                    -2 => "BYBLOCK".into(),
                    -3 => "DEFAULT".into(),
                    w => format!("{:.2} mm", w as f64 / 100.0),
                },
            ));
            if e.invisible != 0 {
                rows.push(("Visibility", "invisible".into()));
            }
            let owner = match e.entmode {
                1 => Some(self.paper_space),
                2 => Some(self.model_space),
                _ => e.owner.and_then(|r| r.resolve(Handle(own))).map(|h| h.0),
            };
            if let Some(owner) = owner {
                let name = self
                    .object(owner)
                    .and_then(|o| match &o.data {
                        ObjectData::BlockHeader(b) => Some(b.entry.name.clone()),
                        _ => None,
                    })
                    .unwrap_or_else(|| format!("{owner:X}"));
                rows.push(("Owner", name));
            }
        }
        Some(rows)
    }

    pub(crate) fn layer_index(&self, e: &EntityCommon, own: u64) -> Option<usize> {
        let h = e.layer.resolve(Handle(own))?;
        self.layer_by_handle.get(&h.0).copied()
    }

    /// The layout a file opens on. A drawing saved with TILEMODE off was
    /// last worked on in paper space, so it opens on its first layout (by
    /// tab order) that shows something, skipping empty ones; otherwise (or
    /// when every layout is empty) on Model. The file does not record which
    /// layout was current, so this is the best the format says.
    /// `DWGVIEW_MODEL=1` (for testing) always opens on Model.
    pub fn default_layout(&self) -> usize {
        if std::env::var_os("DWGVIEW_MODEL").is_some() {
            return 0;
        }
        if self.drawing.header.int("TILEMODE") != Some(0) {
            return 0;
        }
        (1..self.layouts.len())
            .find(|&i| !self.layout_is_empty(i))
            .unwrap_or(0)
    }

    /// Whether a layout holds nothing to show: no entities but its block's
    /// BLOCK/ENDBLK markers, its own sheet viewport (which views the sheet
    /// itself) and viewports that are switched off.
    pub fn layout_is_empty(&self, layout: usize) -> bool {
        let Some(l) = self.layouts.get(layout) else {
            return true;
        };
        let same = |a: f64, b: f64| (a - b).abs() <= 1e-6 * (1.0 + a.abs().max(b.abs()));
        self.by_owner.get(&l.block).is_none_or(|v| {
            v.iter().all(|&i| match &self.drawing.objects[i].data {
                ObjectData::Viewport(v) => {
                    let is_sheet = same(v.view_height, v.height)
                        && same(v.view_center.x, v.center.x)
                        && same(v.view_center.y, v.center.y);
                    is_sheet || v.status_flags & 0x8000 == 0
                }
                ObjectData::Block(_) | ObjectData::Endblk(_) => true,
                _ => false,
            })
        })
    }

    /// The viewing direction saved in the drawing: that of the active
    /// viewport (VPORT `*Active`), as (azimuth, elevation) in degrees for
    /// [`Affine::view`]. `None` when there is none or it looks straight
    /// down (the plan view).
    pub fn default_view_angle(&self) -> Option<(f64, f64)> {
        let v = self.drawing.objects.iter().find_map(|o| match &o.data {
            ObjectData::Vport(v) if v.entry.name.eq_ignore_ascii_case("*Active") => Some(v),
            _ => None,
        })?;
        let d = v.view_direction;
        let len = (d.x * d.x + d.y * d.y + d.z * d.z).sqrt();
        if !(len.is_finite() && len > 0.0) {
            return None;
        }
        let el = (d.z / len).clamp(-1.0, 1.0).asin().to_degrees();
        // Straight down (or up): the azimuth means nothing.
        if (el.abs() - 90.0).abs() < 0.01 {
            return (el < 0.0).then_some((0.0, -90.0));
        }
        let az = d.x.atan2(-d.y).to_degrees().rem_euclid(360.0);
        Some((az, el))
    }

    /// The view saved with the drawing (the active viewport): the point it
    /// looks at, the centre of the view relative to it (in the view's own
    /// axes), and its height in drawing units.
    pub fn saved_view(&self) -> Option<([f64; 3], [f64; 2], f64)> {
        let v = self.drawing.objects.iter().find_map(|o| match &o.data {
            ObjectData::Vport(v) if v.entry.name.eq_ignore_ascii_case("*Active") => Some(v),
            _ => None,
        })?;
        let ok = v.view_height.is_finite()
            && v.view_height > 0.0
            && v.view_center.x.is_finite()
            && v.view_center.y.is_finite();
        ok.then_some((
            [v.view_target.x, v.view_target.y, v.view_target.z],
            [v.view_center.x, v.view_center.y],
            v.view_height,
        ))
    }

    /// The window of the saved view, in drawing coordinates, when it looks
    /// straight down (a plan view): what the drawing shows when it is opened.
    pub fn saved_window(&self) -> Option<[f64; 4]> {
        let v = self.drawing.objects.iter().find_map(|o| match &o.data {
            ObjectData::Vport(v) if v.entry.name.eq_ignore_ascii_case("*Active") => Some(v),
            _ => None,
        })?;
        let d = &v.view_direction;
        let len = (d.x * d.x + d.y * d.y + d.z * d.z).sqrt();
        let plan = len > 0.0 && d.z / len > 0.999;
        let w = if v.aspect_ratio_times_height > 0.0 {
            v.aspect_ratio_times_height
        } else {
            v.view_height * 1.5
        };
        let ok = plan
            && [
                v.view_height,
                w,
                v.view_center.x,
                v.view_center.y,
                v.view_target.x,
                v.view_target.y,
            ]
            .iter()
            .all(|x| x.is_finite())
            && v.view_height > 0.0
            && w > 0.0;
        ok.then(|| {
            let (cx, cy) = (
                v.view_target.x + v.view_center.x,
                v.view_target.y + v.view_center.y,
            );
            [
                cx - w / 2.0,
                cy - v.view_height / 2.0,
                cx + w / 2.0,
                cy + v.view_height / 2.0,
            ]
        })
    }

    /// The drawing's modeller data, indexed on first use.
    fn modeller(&self) -> &modeller::Modeller {
        self.modeller
            .get_or_init(|| modeller::Modeller::read(&self.drawing))
    }

    /// The edges of a REGION, 3DSOLID or BODY as 3D polylines: from the
    /// AcDs section for R2013+, else from the object's own modeller data.
    /// The faces of a solid, region or surface (see [`behin_dwg::acis::faces`]).
    pub fn solid_faces(&self, o: &Object) -> Vec<behin_dwg::acis::Face> {
        match self
            .modeller()
            .bytes(&self.drawing, o)
            .and_then(|b| behin_dwg::acis::parse(&b).ok())
        {
            Some(recs) => behin_dwg::acis::faces(&recs),
            None => Vec::new(),
        }
    }

    /// The shaded triangles of a solid (cached: they do not depend on the
    /// view).
    pub fn solid_tris(&self, o: &Object) -> Arc<Vec<crate::shade::Tri>> {
        if let Some(t) = self
            .tess_cache
            .lock()
            .ok()
            .and_then(|m| m.get(&o.handle.value).cloned())
        {
            return t;
        }
        // Not waited for if another thread is making it: a thread that waits
        // inside the pool can be the one that has to finish the work.
        // The faces are independent: a solid with a few slow ones does not
        // hold up a thread while the others are idle.
        let faces = self.solid_faces(o);
        let parts: Vec<Vec<crate::shade::Tri>> = faces
            .par_iter()
            .map(|f| {
                let mut t = Vec::new();
                crate::shade::tessellate(f, &mut t);
                t
            })
            .collect();
        let t = Arc::new(parts.into_iter().flatten().collect::<Vec<_>>());
        match self.tess_counts.lock() {
            Ok(mut m) => {
                m.insert(o.handle.value, t.len());
            }
            Err(e) => eprintln!("scene: solid triangle counts unavailable: {e}"),
        }
        use std::sync::atomic::Ordering::Relaxed;
        if self.tess_tris.load(Relaxed) < TESS_CACHE_TRIS
            && let Ok(mut m) = self.tess_cache.lock()
            && m.insert(o.handle.value, t.clone()).is_none()
        {
            self.tess_tris.fetch_add(t.len(), Relaxed);
        }
        t
    }

    /// How many triangles the solid makes: known without tessellating it
    /// again once it has been (by a build, or [`Document::solid_tris`]),
    /// even when its triangles were not kept.
    pub fn solid_tri_count(&self, o: &Object) -> usize {
        if let Some(n) = self
            .tess_counts
            .lock()
            .ok()
            .and_then(|m| m.get(&o.handle.value).copied())
        {
            return n;
        }
        self.solid_tris(o).len()
    }

    /// Whether the solid has surfaces to shade (without making them). Once
    /// known, kept: a solid's modeller data is not parsed again for it.
    fn solid_has_surface(&self, o: &Object) -> bool {
        let h = o.handle.value;
        if let Some(n) = self
            .tess_counts
            .lock()
            .ok()
            .and_then(|m| m.get(&h).copied())
        {
            return n > 0;
        }
        if let Some(b) = self
            .has_surface
            .lock()
            .ok()
            .and_then(|m| m.get(&h).copied())
        {
            return b;
        }
        let b = self.solid_faces(o).iter().any(|f| !f.loops.is_empty());
        match self.has_surface.lock() {
            Ok(mut m) => {
                m.insert(h, b);
            }
            Err(e) => eprintln!("scene: solid surface flags unavailable: {e}"),
        }
        b
    }

    /// [`Document::solid_wires`], cached.
    pub fn solid_wires_cached(&self, o: &Object) -> Arc<Wires> {
        if let Some(t) = self
            .wire_cache
            .lock()
            .ok()
            .and_then(|m| m.get(&o.handle.value).cloned())
        {
            return t;
        }
        let t = Arc::new(self.solid_wires(o));
        if let Ok(mut m) = self.wire_cache.lock() {
            m.insert(o.handle.value, t.clone());
        }
        t
    }

    /// The edges of a solid or surface: polylines of 3D points, each with the colour the model
    /// gives it (`None`: the entity's own).
    pub fn solid_wires(&self, o: &Object) -> Vec<(Vec<[f64; 3]>, Option<u32>)> {
        match self
            .modeller()
            .bytes(&self.drawing, o)
            .and_then(|b| behin_dwg::acis::parse(&b).ok())
        {
            Some(recs) => behin_dwg::acis::wires(&recs),
            None => Vec::new(),
        }
    }

    /// Flatten one layout (block record) into primitives.
    pub fn build(&self, layout: usize) -> Geometry {
        self.build_inner(
            layout,
            true,
            None,
            &Affine::IDENTITY,
            false,
            false,
            false,
            false,
        )
    }

    /// [`Document::build`] seen through `view` (see [`Affine::view`]); with
    /// `shaded`, surfaces (solids, regions, 3D faces, ...) are filled and
    /// shaded instead of drawn as their edges.
    ///
    /// `fast` trades some of the hidden-surface accuracy for speed (while
    /// turning the view). With `gpu` the surfaces are left to a depth buffer.
    pub fn build_view(
        &self,
        layout: usize,
        view: &Affine,
        shaded: bool,
        fast: bool,
        gpu: bool,
    ) -> Geometry {
        self.build_inner(layout, true, None, view, shaded, fast, gpu, false)
    }

    /// [`Document::build_view`] of the plan, with the height of every point
    /// of the 3D lines and points kept in [`Geometry::heights`].
    pub fn build_heights(&self, layout: usize) -> Geometry {
        self.build_inner(
            layout,
            true,
            None,
            &Affine::view(0.0, 90.0),
            false,
            false,
            false,
            true,
        )
    }

    /// [`Document::build`] of layout `layout`, reporting how many of its
    /// entities are done to `progress`.
    pub fn build_with_progress(&self, layout: usize, progress: &LoadProgress) -> Geometry {
        self.build_inner(
            layout,
            true,
            Some(progress),
            &Affine::IDENTITY,
            false,
            false,
            false,
            false,
        )
    }

    /// Builds text in an SHX stroke font as one [`Shape::Text`] whose
    /// strokes are made when it is drawn ([`Geometry::shx`]), instead of a
    /// polyline per stroke, wherever the text is only moved, turned and
    /// scaled (a plan view; mirrored or tilted text is still stroked). Off by
    /// default; changes only views built after it. A drawing with many
    /// labels in a stroke font then takes a fraction of the memory (one
    /// 950k-object drawing: 4 GB of strokes). Writers that cannot draw SHX
    /// text take [`Geometry::expand_shx`] of such a view.
    pub fn set_lazy_shx(&self, on: bool) {
        self.lazy_shx
            .store(on, std::sync::atomic::Ordering::Relaxed);
    }

    /// See [`Document::set_lazy_shx`].
    pub fn lazy_shx(&self) -> bool {
        self.lazy_shx.load(std::sync::atomic::Ordering::Relaxed)
    }

    /// For a model too big to keep whole (millions of triangles): once that many are collected,
    /// surfaces whose every edge is shorter than `floor` times the model's size are left out (`0`
    /// keeps all). Under a pixel at a zoom that shows the whole model, so they cost memory and show
    /// nothing.
    pub fn set_detail_floor(&self, floor: f64) {
        self.detail_floor.store(
            floor.max(0.0).to_bits(),
            std::sync::atomic::Ordering::Relaxed,
        );
    }

    fn detail_lod(&self) -> Option<Arc<Lod>> {
        let floor = f64::from_bits(self.detail_floor.load(std::sync::atomic::Ordering::Relaxed));
        (floor > 0.0).then(|| {
            Arc::new(Lod {
                floor,
                state: std::sync::Mutex::new(([f64::MAX; 3], [f64::MIN; 3])),
                count: std::sync::atomic::AtomicUsize::new(0),
            })
        })
    }

    /// Lets go of the kept surfaces and 3D lines of every layout (they are
    /// built again when asked for): a big model's are gigabytes.
    pub fn forget_worlds(&self) {
        if let Ok(mut m) = self.world_cache.lock() {
            m.clear();
        }
        // The solids' triangles they were made from.
        if let Ok(mut m) = self.tess_cache.lock() {
            m.clear();
        }
        self.tess_tris
            .store(0, std::sync::atomic::Ordering::Relaxed);
    }

    /// `viewports`: show model space through the layout's viewports (off
    /// when building the model itself, which is what they show).
    #[allow(clippy::too_many_arguments)]
    /// Draw only these top-level entities (by handle), or all of them again
    /// (`None`). The drawing built from it differs, so the cached scenes go.
    pub fn set_only(&self, set: Option<HashSet<u64>>) {
        if let Ok(mut o) = self.only.lock() {
            *o = set.map(Arc::new);
        }
        // Showing everything again also shows whole INSERTs again.
        if let Ok(mut o) = self.only_parts.lock() {
            *o = None;
        }
        if let Ok(mut o) = self.hidden_parts.lock() {
            *o = None;
        }
        if let Ok(mut m) = self.world_cache.lock() {
            m.clear();
        }
        if let Ok(mut m) = self.turn_cache.lock() {
            m.clear();
        }
    }

    /// Isolate parts inside INSERTs (after [`Document::set_only`] named the
    /// INSERTs): inside an INSERT that is not in `whole`, only the entities
    /// in `parts` (and nested INSERTs, which draw nothing themselves) are
    /// walked.
    pub fn set_only_parts(&self, parts: HashSet<u64>, whole: HashSet<u64>) {
        if let Ok(mut o) = self.only_parts.lock() {
            *o = Some(Arc::new((parts, whole)));
        }
        if let Ok(mut m) = self.world_cache.lock() {
            m.clear();
        }
        if let Ok(mut m) = self.turn_cache.lock() {
            m.clear();
        }
    }

    /// Hide parts inside INSERTs (after [`Document::set_only`] named what is
    /// drawn): inside the top-level entities of `scope`, the entities in
    /// `parts` are not walked.
    pub fn set_hidden_parts(&self, parts: HashSet<u64>, scope: HashSet<u64>) {
        if let Ok(mut o) = self.hidden_parts.lock() {
            *o = Some(Arc::new((parts, scope)));
        }
        if let Ok(mut m) = self.world_cache.lock() {
            m.clear();
        }
        if let Ok(mut m) = self.turn_cache.lock() {
            m.clear();
        }
    }

    fn hidden_parts(&self) -> Option<Arc<(HashSet<u64>, HashSet<u64>)>> {
        self.hidden_parts.lock().ok().and_then(|o| o.clone())
    }

    fn only_parts(&self) -> Option<Arc<(HashSet<u64>, HashSet<u64>)>> {
        self.only_parts.lock().ok().and_then(|o| o.clone())
    }

    /// The handles of the entities directly in a layout's block (what
    /// isolating filters), drawn or not.
    pub fn layout_entities(&self, layout: usize) -> HashSet<u64> {
        let Some(l) = self.layouts.get(layout) else {
            return HashSet::new();
        };
        self.by_owner
            .get(&l.block)
            .map(|v| {
                v.iter()
                    .map(|&i| self.drawing.objects[i].handle.value)
                    .collect()
            })
            .unwrap_or_default()
    }

    fn only(&self) -> Option<Arc<HashSet<u64>>> {
        self.only.lock().ok().and_then(|o| o.clone())
    }

    /// The model space's primitives, built on the first call (the slow part of
    /// a paper layout's load, which reports its progress).
    fn model_prims(
        &self,
        progress: Option<&LoadProgress>,
    ) -> (
        Arc<Vec<Prim>>,
        Vec<Diagnostic>,
        Arc<Vec<crate::picture::Picture>>,
    ) {
        let build = || {
            let m = self.build_inner(
                0,
                false,
                progress,
                &Affine::IDENTITY,
                false,
                false,
                false,
                false,
            );
            (Arc::new(m.prims), m.diagnostics, Arc::new(m.pictures))
        };
        // Isolating: the model is built as it is now, not kept.
        if self.only().is_some() {
            return build();
        }
        let (p, d, pi) = self.model_cache.get_or_init(build);
        (p.clone(), d.clone(), pi.clone())
    }

    #[allow(clippy::too_many_arguments)]
    fn build_inner(
        &self,
        layout: usize,
        viewports: bool,
        progress: Option<&LoadProgress>,
        view: &Affine,
        shaded: bool,
        fast: bool,
        gpu: bool,
        keep_z: bool,
    ) -> Geometry {
        match self.layouts.get(layout) {
            Some(l) => self.build_block_inner(
                l.block, viewports, progress, view, shaded, fast, gpu, keep_z,
            ),
            None => Geometry {
                layer_counts: vec![0; self.layers.len()],
                ..Default::default()
            },
        }
    }

    /// The surfaces of a block as triangles in drawing coordinates, built on
    /// the first call and kept: turning the view only projects them again.
    /// The scene of a layout's 3D content: its surfaces (when `shaded`) and
    /// its lines (always; and then a wireframe's edges, which are not drawn
    /// shaded).
    /// The middle of the extents the file saved for `block` (model or paper
    /// space), if they are usable.
    fn saved_extents_centre(&self, block: u64) -> Option<[f64; 3]> {
        use behin_dwg::sections::Value as V;
        let (lo, hi) = if block == self.model_space {
            ("EXTMIN", "EXTMAX")
        } else if block == self.paper_space {
            ("PEXTMIN", "PEXTMAX")
        } else {
            return None;
        };
        let point = |name: &str| match self.drawing.header.get(name)? {
            V::Point3(p) => Some([p.x, p.y, p.z]),
            V::Point2(p) => Some([p.x, p.y, 0.0]),
            _ => None,
        };
        let (a, b) = (point(lo)?, point(hi)?);
        // Unset extents are saved as (1e20, -1e20).
        let ok = (0..3).all(|k| a[k].is_finite() && b[k].is_finite() && a[k] <= b[k])
            && a.iter().chain(&b).all(|v| v.abs() < 1e15);
        ok.then(|| std::array::from_fn(|k| (a[k] + b[k]) / 2.0))
    }

    fn world_scene(&self, block: u64, viewports: bool, shaded: bool) -> Arc<WorldScene> {
        if let Some(w) = self
            .world_cache
            .lock()
            .ok()
            .and_then(|m| m.get(&(block, shaded)).cloned())
        {
            return w;
        }
        // Every part shares the centre of the saved extents when they hold
        // what is drawn (checked after): else each part has its own origin.
        let hint = self.saved_extents_centre(block);
        let capture = |origin: Option<[f64; 3]>| {
            let mut b = Builder::capturing(self, block, viewports, shaded, origin);
            let top = Ctx {
                layer: NO_LAYER,
                color: FOREGROUND,
                top: 0,
                depth: 0,
                dashing: None,
                material: None,
            };
            b.block_entities(block, &Affine::IDENTITY, &top);
            b
        };
        let mut b = capture(hint);
        if b.capture.far_from_origin() {
            eprintln!(
                "behin-dwg-render: the saved extents are far from the 3D content; captured again"
            );
            // Let go of the first capture's triangles before the second.
            drop(std::mem::take(&mut b.capture));
            b = capture(None);
        }
        let mut capture = std::mem::take(&mut b.capture);
        if let Some(l) = &b.lod {
            // Now the whole extent is known: the same rule for all.
            let e2 = l.min_edge2();
            if e2 > 0.0 {
                capture.retain(|t| max_edge2_rel(&t.p) >= e2);
            }
        }
        let scene = Arc::new(WorldScene::new(
            capture,
            std::mem::take(&mut b.capture_lines),
        ));
        if let Ok(mut m) = self.world_cache.lock() {
            m.insert((block, shaded), scene.clone());
        }
        scene
    }

    #[allow(clippy::too_many_arguments)]
    fn build_block_inner(
        &self,
        block: u64,
        viewports: bool,
        progress: Option<&LoadProgress>,
        view: &Affine,
        shaded: bool,
        fast: bool,
        gpu: bool,
        keep_z: bool,
    ) -> Geometry {
        let mut g =
            self.build_block_shapes(block, viewports, progress, view, shaded, fast, gpu, keep_z);
        if self.lazy_shx() {
            g.shx = self.shx_fonts_of(&g.prims);
        }
        g
    }

    /// Gives each SHX text of a projected view the box of its strokes (a
    /// turned text has the rough box of an average letter), and the view
    /// the bounds they make: as the walk that draws it whole gives them.
    fn fit_shx_boxes(&self, g: &mut Geometry) {
        let shx = self.shx_fonts_of(&g.prims);
        if shx.is_empty() {
            return;
        }
        let n = g.tri_start.min(g.prims.len());
        g.prims[..n].par_iter_mut().for_each(|p| {
            if let Shape::Text(t) = &p.shape
                && let Some(b) = shx
                    .strokes(t)
                    .as_deref()
                    .and_then(crate::shx_text::strokes_bbox)
            {
                p.bbox = b;
            }
        });
        let flat = g.prims[..n]
            .iter()
            .map(|p| p.bbox)
            .filter(|b| b.iter().all(|v| v.is_finite()))
            .reduce(|a, b| {
                [
                    a[0].min(b[0]),
                    a[1].min(b[1]),
                    a[2].max(b[2]),
                    a[3].max(b[3]),
                ]
            });
        g.bounds = match &g.world {
            Some(w) => w.merged_bounds(flat),
            None => flat,
        };
    }

    /// The SHX fonts (by font id) of the texts among `prims`, loaded as
    /// they are first named (see [`Document::set_lazy_shx`]).
    fn shx_fonts_of(&self, prims: &[Prim]) -> crate::shx_text::ShxFonts {
        let mut used: Vec<bool> = Vec::new();
        for p in prims {
            let Shape::Text(t) = &p.shape else { continue };
            for f in std::iter::once(t.style.font).chain(t.extra.iter().map(|r| r.style.font)) {
                let f = f as usize;
                if used.len() <= f {
                    used.resize(f + 1, false);
                }
                used[f] = true;
            }
        }
        crate::shx_text::ShxFonts::new(
            used.iter()
                .enumerate()
                .map(|(id, &u)| {
                    u.then(|| self.shx_font(&self.font_name(id as u16)))
                        .flatten()
                })
                .collect(),
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn build_block_shapes(
        &self,
        block: u64,
        viewports: bool,
        progress: Option<&LoadProgress>,
        view: &Affine,
        shaded: bool,
        fast: bool,
        gpu: bool,
        keep_z: bool,
    ) -> Geometry {
        // Turning the view of a drawing the GPU draws: the flat shapes are
        // projected again from a recording of the first walk, which is much
        // faster than walking every entity.
        // (Model space shows no viewports, so asking for them changes nothing there.)
        let is_model = self
            .layouts
            .first()
            .is_some_and(|l| l.block == block && l.name == "Model");
        if gpu
            && (!viewports || is_model)
            && !keep_z
            && progress.is_none()
            && let Some(t) = self.turn_template(block, shaded)
        {
            let scene = self.world_scene(block, viewports, shaded);
            let mut g = t.project(scene, view);
            if self.lazy_shx() {
                self.fit_shx_boxes(&mut g);
            }
            return g;
        }
        self.build_block_walk(
            block, viewports, progress, view, shaded, fast, gpu, keep_z, false,
        )
        .0
    }

    /// The recording of a layout's flat shapes (see [`crate::turn::Template`]),
    /// made on first use; `None` when the layout cannot be turned that way.
    fn turn_template(&self, block: u64, shaded: bool) -> Option<Arc<crate::turn::Template>> {
        if let Some(t) = self
            .turn_cache
            .lock()
            .ok()
            .and_then(|m| m.get(&(block, shaded)).cloned())
        {
            return t;
        }
        let mut made = None;
        for view0 in crate::turn::CAPTURE_VIEWS {
            let v = Affine::view(view0.0, view0.1);
            let (g, rec) =
                self.build_block_walk(block, false, None, &v, shaded, false, true, false, true);
            if let Some(rec) = rec
                && let Some(t) = crate::turn::Template::new(g, rec, &v)
            {
                made = Some(Arc::new(t));
                break;
            }
        }
        if let Ok(mut m) = self.turn_cache.lock() {
            m.insert((block, shaded), made.clone());
        }
        made
    }

    #[allow(clippy::too_many_arguments)]
    fn build_block_walk(
        &self,
        block: u64,
        viewports: bool,
        progress: Option<&LoadProgress>,
        view: &Affine,
        shaded: bool,
        fast: bool,
        gpu: bool,
        keep_z: bool,
        record: bool,
    ) -> (Geometry, Option<Vec<Affine>>) {
        // The surfaces in drawing coordinates, made once (alongside this walk,
        // which draws the rest). Without a depth buffer the long ones are cut,
        // so that what is hidden can be told.
        let need_world = gpu || shaded;
        let top = Ctx {
            layer: NO_LAYER,
            color: FOREGROUND,
            top: 0,
            depth: 0,
            dashing: None,
            material: None,
        };
        let walk = || {
            let mut b = Builder {
                view: *view,
                reuse: None,
                skip_world: need_world,
                capture: Capture::default(),
                lod: None,
                min_edge2: 0.0,
                capturing: false,
                capture_lines: Vec::new(),
                fast,
                gpu,
                doc: self,
                g: Geometry {
                    layer_counts: vec![0; self.layers.len()],
                    ..Default::default()
                },
                unsupported: BTreeMap::new(),
                missing_layer: 0,
                missing_block: HashSet::new(),
                stack: Vec::new(),
                truncated: false,
                degenerate: 0,
                viewports,
                model: None,
                vp_warning: None,
                uses_model: false,
                dims_without_block: Vec::new(),
                progress,
                top_block: block,
                shaded,
                tris: Vec::new(),
                line_z: Vec::new(),
                keep_z,
                heights: Vec::new(),
                z_range: None,
                cur_material: None,
                cur_alpha: 255,
                rec: record.then(Vec::new),
            };
            b.block_entities(block, view, &top);
            b
        };
        let t0 = std::time::Instant::now();
        let (world, mut b) = rayon::join(
            || need_world.then(|| self.world_scene(block, viewports, shaded)),
            walk,
        );
        if let Some(w) = world {
            b.reuse = Some(if gpu {
                w
            } else {
                let mut cut = (*w).clone();
                split_long(&mut cut.tris);
                cut.tri_chunks.clear();
                Arc::new(cut)
            });
        }
        let t1 = t0.elapsed();
        if b.uses_model {
            b.g.diagnostics.extend(self.model_prims(None).1);
        }
        let rec = b.rec.take();
        let g = b.finish();
        if std::env::var_os("DWGVIEW_PROFILE").is_some() {
            eprintln!("  entities {:?}, finish {:?}", t1, t0.elapsed() - t1);
        }
        (g, rec)
    }
}

struct EntityColorFlags;
impl EntityColorFlags {
    const RGB: u16 = 0x8000;
}

/// What an entity inherits from the INSERT that contains it.
#[derive(Clone)]
struct Ctx {
    /// The INSERT's layer (for entities on layer "0"), or [`NO_LAYER`] at top level.
    layer: u32,
    /// The INSERT's resolved colour (for BYBLOCK entities).
    color: u32,
    /// The top-level entity being drawn (0 at top level, set per entity).
    top: u64,
    depth: usize,
    /// The INSERT's resolved linetype (for BYBLOCK entities).
    dashing: Option<Dashing>,
    /// The INSERT's material (a MATERIAL handle), for ByBlock entities.
    material: Option<u64>,
}

/// A triangle of a surface, before it is projected and lit.
#[derive(Clone, Debug, PartialEq)]
pub struct WorldTri {
    /// The three corners, in drawing units relative to [`WorldScene::origin`]
    /// (see [`WorldScene::corners`] for drawing coordinates).
    pub p: [[f32; 3]; 3],
    /// The surface normal at each corner (the GPU lights per corner, so a
    /// curved surface shades smoothly), packed in four bytes each (see
    /// [`WorldTri::normals`] and [`WorldTri::pack_normal`]).
    pub vn: [[i16; 2]; 3],
    /// The colour before shading and the opacity, 0xAARRGGBB: alpha 255 for
    /// a solid surface, less for glass (see [`WorldTri::rgb`],
    /// [`WorldTri::alpha`]).
    pub argb: u32,
    /// Index into [`Document::layers`], or [`NO_LAYER`].
    pub layer: u32,
    /// Indices into [`WorldScene::ids`] of the top-level entity and of the
    /// object the triangle was made from (see [`WorldScene::top_of`] and
    /// [`WorldScene::source_of`]).
    pub ent: [u32; 2],
}

impl WorldTri {
    /// The colour before shading, 0xRRGGBB.
    pub fn rgb(&self) -> u32 {
        self.argb & 0x00FF_FFFF
    }

    /// The opacity: 255 for a solid surface, less for glass.
    pub fn alpha(&self) -> u8 {
        (self.argb >> 24) as u8
    }

    /// The unit normal at each corner.
    pub fn normals(&self) -> [[f32; 3]; 3] {
        self.vn.map(octa::unpack)
    }

    /// The direction `n` as [`WorldTri::vn`] stores it (octahedral, within
    /// about 0.005°), or `None` when `n` has no direction (zero or not
    /// finite).
    pub fn pack_normal(n: [f64; 3]) -> Option<[i16; 2]> {
        octa::pack(n)
    }

    /// The face's normal for flat lighting (not of unit length): the mean of
    /// the corner normals (a flat face's are its own normal; a curved one's
    /// mean is its normal near the middle), else, when they cancel out, the
    /// normal the corners make.
    pub fn normal(&self) -> [f32; 3] {
        let n = self.normals();
        let m: [f32; 3] = std::array::from_fn(|k| n[0][k] + n[1][k] + n[2][k]);
        if m.iter().map(|v| v * v).sum::<f32>() > 1e-12 {
            return m;
        }
        let p = self.p.map(|c| c.map(f64::from));
        let (u, v): ([f64; 3], [f64; 3]) = (
            std::array::from_fn(|k| p[1][k] - p[0][k]),
            std::array::from_fn(|k| p[2][k] - p[0][k]),
        );
        [
            (u[1] * v[2] - u[2] * v[1]) as f32,
            (u[2] * v[0] - u[0] * v[2]) as f32,
            (u[0] * v[1] - u[1] * v[0]) as f32,
        ]
    }
}

/// A straight piece of a 3D line of the shaded view, in drawing coordinates.
#[derive(Clone)]
pub struct WorldLine {
    /// Start point, in drawing coordinates.
    pub a: [f64; 3],
    /// End point, in drawing coordinates.
    pub b: [f64; 3],
    /// The colour, as for [`Prim::color`].
    pub color: u32,
    /// Index into [`Document::layers`], or [`NO_LAYER`].
    pub layer: u32,
    /// Handle of the top-level entity.
    pub top: u64,
    /// Handle of the object the line was made from.
    pub source: u64,
    /// The linetype pattern (`None`: continuous).
    pub dashing: Option<Dashing>,
    /// How far along the pattern this segment starts, in drawing units: the
    /// whole length of the polyline's earlier segments, so that the dashes
    /// run on from one segment to the next (as the plan's prim for the same
    /// polyline, dashed as a whole, would).
    pub phase: f64,
    /// Indices into [`WorldScene::ids`] of `top` and `source`.
    pub ent: [u32; 2],
}

static NEXT_WORLD_ID: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

/// The surfaces and 3D lines of a layout's shaded view. They do not depend
/// on the view angle: they are built once, and the view is applied to them
/// (on the CPU, or on the GPU, see [`WorldView`]).
#[derive(Clone)]
pub struct WorldScene {
    /// Identifies this scene (for the GPU's buffers).
    pub id: u64,
    /// The surface triangles, with corners relative to `origin`.
    pub tris: Vec<WorldTri>,
    /// What the triangles' corners are relative to (drawing coordinates):
    /// near the middle of the model, so that `f32` corners keep their
    /// precision.
    pub origin: [f64; 3],
    /// The 3D line segments.
    pub lines: Vec<WorldLine>,
    /// The top-level entities drawn, each once.
    pub tops: Vec<u64>,
    /// Every handle the selection can name (tops and sources).
    pub ids: Vec<u64>,
    /// `[min x, min y, min z, max x, max y, max z]`.
    pub bbox: [f64; 6],
    /// The boxes (min, max) of each [`PICK_CHUNK`] of `tris` and of `lines`,
    /// which are ordered along a space-filling curve so that the boxes are
    /// small: what is under the pointer is looked for in the few chunks
    /// whose box is. Empty when the lists were changed after.
    tri_chunks: Vec<([f64; 3], [f64; 3])>,
    line_chunks: Vec<([f64; 3], [f64; 3])>,
}

/// Surfaces collected so far by a capture that may leave the tiny ones out.
struct Lod {
    floor: f64,
    /// The box of the surfaces kept so far.
    state: std::sync::Mutex<([f64; 3], [f64; 3])>,
    count: std::sync::atomic::AtomicUsize,
}

/// Surfaces kept whole up to this many; past it the tiny ones are left out.
const LOD_AFTER_TRIS: usize = 500_000;

impl Lod {
    /// The squared edge below which a surface is left out now (`0`: none).
    fn min_edge2(&self) -> f64 {
        if self.count.load(std::sync::atomic::Ordering::Relaxed) < LOD_AFTER_TRIS {
            return 0.0;
        }
        let Ok(s) = self.state.lock() else { return 0.0 };
        let d2: f64 = (0..3).map(|k| (s.1[k] - s.0[k]).powi(2)).sum();
        let e = self.floor;
        if d2.is_finite() && d2 > 0.0 {
            e * e * d2
        } else {
            0.0
        }
    }

    /// `added` more triangles, all within `lo`..`hi` with those before
    /// (the box of a capture so far: noting a box again changes nothing).
    fn note(&self, added: usize, lo: [f64; 3], hi: [f64; 3]) {
        if added == 0 {
            return;
        }
        if let Ok(mut s) = self.state.lock() {
            for k in 0..3 {
                s.0[k] = s.0[k].min(lo[k]);
                s.1[k] = s.1[k].max(hi[k]);
            }
        }
        self.count
            .fetch_add(added, std::sync::atomic::Ordering::Relaxed);
    }
}

/// The squared length of the longest edge of a triangle.
fn max_edge2(p: &[[f64; 3]; 3]) -> f64 {
    (0..3)
        .map(|i| {
            let (a, b) = (p[i], p[(i + 1) % 3]);
            (0..3).map(|k| (a[k] - b[k]).powi(2)).sum::<f64>()
        })
        .fold(0.0, f64::max)
}

/// How many triangles of solids a document keeps (about 200 bytes each).
const TESS_CACHE_TRIS: usize = 1_500_000;

/// Triangles per part of the work [`WorldScene::new`] splits across threads.
const SCENE_CHUNK: usize = 1 << 16;

/// Items per box of a [`WorldScene`]'s picking index.
const PICK_CHUNK: usize = 256;

/// The `ent` of a triangle [`WorldScene::new`] drops, until it is cut off.
/// Above every Morton code, so such triangles sort last.
const DROPPED: u32 = u32::MAX;

/// The Morton code (3 x 10 bits) of a point in a box.
fn morton3(p: [f64; 3], lo: [f64; 3], hi: [f64; 3]) -> u32 {
    let spread = |mut v: u32| {
        v &= 0x3ff;
        v = (v | (v << 16)) & 0x030000ff;
        v = (v | (v << 8)) & 0x0300f00f;
        v = (v | (v << 4)) & 0x030c30c3;
        v = (v | (v << 2)) & 0x09249249;
        v
    };
    let q = |k: usize| {
        let span = (hi[k] - lo[k]).max(1e-12);
        (((p[k] - lo[k]) / span).clamp(0.0, 1.0) * 1023.0) as u32
    };
    spread(q(0)) | (spread(q(1)) << 1) | (spread(q(2)) << 2)
}

impl WorldScene {
    /// The scene of a capture's triangles and of `lines`.
    fn new(capture: Capture, mut lines: Vec<WorldLine>) -> WorldScene {
        fn slot(h: u64, ids: &mut Vec<u64>, index: &mut HashMap<u64, u32>) -> u32 {
            *index.entry(h).or_insert_with(|| {
                ids.push(h);
                (ids.len() - 1) as u32
            })
        }
        let origin = capture.scene_origin();
        let Capture {
            mut tris,
            mut runs,
            keys,
            ..
        } = capture;
        let named: usize = runs.iter().map(|r| r.count).sum();
        if named != tris.len() {
            // A bug in the capture: name the rest after nothing rather than
            // read past the runs.
            debug_assert_eq!(named, tris.len(), "the runs must count every triangle");
            eprintln!(
                "behin-dwg-render: {} triangles, runs name {named}; the rest are named 0",
                tris.len()
            );
            if named > tris.len() {
                runs.clear();
                push_run(&mut runs, 0, 0, origin, tris.len());
            } else {
                push_run(&mut runs, 0, 0, origin, tris.len() - named);
            }
        }
        let runs = runs;
        // Where each part of SCENE_CHUNK triangles starts: its run, and how
        // many of that run's triangles come before the part.
        let starts: Vec<(usize, usize)> = {
            let mut v = Vec::with_capacity(tris.len().div_ceil(SCENE_CHUNK));
            let (mut r, mut before) = (0usize, 0usize);
            for at in (0..tris.len()).step_by(SCENE_CHUNK) {
                while before + runs[r].count <= at {
                    before += runs[r].count;
                    r += 1;
                }
                v.push((r, at - before));
            }
            v
        };
        // Calls `f` with the run of each triangle of part `i`.
        fn walk<T>(runs: &[TriRun], start: (usize, usize), c: T, mut f: impl FnMut(usize, T::Item))
        where
            T: IntoIterator,
        {
            let (mut r, mut used) = start;
            for t in c {
                while used == runs[r].count {
                    r += 1;
                    used = 0;
                }
                used += 1;
                f(r, t);
            }
        }
        // Two entities with the very same surfaces (a copy left on top of the
        // original): depth cannot tell them apart, and AutoCAD shows the later
        // one. Only the last of each is kept: the others' triangles are marked
        // [`DROPPED`] below, sorted last and cut off after the sort (removing
        // them first would move every triangle after them once more). The
        // capture keyed each entity as it went (count and sum of its rounded
        // `f64` corners), so the triangles are not read for it.
        let dropped: HashSet<u64> = {
            let (order, key_of) = keys_by_entity(&keys);
            let mut last: HashMap<capture::EntityKey, u64> = HashMap::new();
            for h in &order {
                last.insert(key_of[h], *h);
            }
            order
                .iter()
                .copied()
                .filter(|h| last[&key_of[h]] != *h)
                .collect()
        };
        drop(keys);
        let mut ids = Vec::new();
        let mut index = HashMap::new();
        let mut tops = Vec::new();
        let mut seen = HashSet::new();
        // A run of triangles (or lines) of one top-level entity and one source
        // object shares its slots: looked up once per run, not per item.
        let mut prev: Option<(u64, u64, [u32; 2])> = None;
        let mut ent_of = |top: u64, source: u64| -> [u32; 2] {
            match prev {
                Some((t, s, ent)) if t == top && s == source => ent,
                _ => {
                    let ent = [
                        slot(top, &mut ids, &mut index),
                        slot(source, &mut ids, &mut index),
                    ];
                    if seen.insert(top) {
                        tops.push(top);
                    }
                    prev = Some((top, source, ent));
                    ent
                }
            }
        };
        // The triangles' runs are given their slots in order (the order
        // things are first seen names them), then written in parallel, in the
        // same pass as the box of the triangles kept.
        let run_ents: Vec<[u32; 2]> = runs
            .iter()
            .map(|r| {
                if !dropped.is_empty() && dropped.contains(&r.top) {
                    [DROPPED; 2]
                } else {
                    ent_of(r.top, r.source)
                }
            })
            .collect();
        for l in &mut lines {
            l.ent = ent_of(l.top, l.source);
        }
        let merge = |a: [f64; 6], b: [f64; 6]| -> [f64; 6] {
            [
                a[0].min(b[0]),
                a[1].min(b[1]),
                a[2].min(b[2]),
                a[3].max(b[3]),
                a[4].max(b[4]),
                a[5].max(b[5]),
            ]
        };
        const EMPTY: [f64; 6] = [
            f64::INFINITY,
            f64::INFINITY,
            f64::INFINITY,
            f64::NEG_INFINITY,
            f64::NEG_INFINITY,
            f64::NEG_INFINITY,
        ];
        // Each part's corners were made relative to its own origin: moved to
        // the scene's in the same pass (`None`: already relative to it).
        let run_shift: Vec<Option<[f64; 3]>> = runs
            .iter()
            .map(|r| {
                let d: [f64; 3] = std::array::from_fn(|k| r.origin[k] - origin[k]);
                (d != [0.0; 3]).then_some(d)
            })
            .collect();
        // The box relative to `origin`, then moved to drawing coordinates.
        let (gone, mut bbox) = tris
            .par_chunks_mut(SCENE_CHUNK)
            .zip(starts.par_iter())
            .map(|(c, &start)| {
                let (mut gone, mut b) = (0usize, EMPTY);
                walk(&runs, start, c, |r, t| {
                    t.ent = run_ents[r];
                    if t.ent[0] == DROPPED {
                        gone += 1;
                        return;
                    }
                    if let Some(d) = run_shift[r] {
                        for p in &mut t.p {
                            for k in 0..3 {
                                p[k] = (f64::from(p[k]) + d[k]) as f32;
                            }
                        }
                    }
                    for p in &t.p {
                        for k in 0..3 {
                            let v = f64::from(p[k]);
                            b[k] = b[k].min(v);
                            b[k + 3] = b[k + 3].max(v);
                        }
                    }
                });
                (gone, b)
            })
            .reduce(|| (0, EMPTY), |x, y| (x.0 + y.0, merge(x.1, y.1)));
        for k in 0..3 {
            bbox[k] += origin[k];
            bbox[k + 3] += origin[k];
        }
        drop(run_ents);
        drop(run_shift);
        drop(starts);
        drop(runs);
        let line_box = lines
            .par_chunks(SCENE_CHUNK)
            .map(|c| {
                let mut b = EMPTY;
                for l in c {
                    for p in [l.a, l.b] {
                        for k in 0..3 {
                            b[k] = b[k].min(p[k]);
                            b[k + 3] = b[k + 3].max(p[k]);
                        }
                    }
                }
                b
            })
            .reduce(|| EMPTY, merge);
        bbox = merge(bbox, line_box);
        if !bbox.iter().all(|v| v.is_finite()) {
            bbox = [0.0; 6];
        }
        let (lo, hi) = ([bbox[0], bbox[1], bbox[2]], [bbox[3], bbox[4], bbox[5]]);
        // The box relative to `origin`, for the triangles' keys.
        let (rlo, rhi): ([f64; 3], [f64; 3]) = (
            std::array::from_fn(|k| lo[k] - origin[k]),
            std::array::from_fn(|k| hi[k] - origin[k]),
        );
        // In Morton order of their centres, ties in capture order.
        let keys: Vec<u32> = tris
            .par_iter()
            .map(|t| {
                if t.ent[0] == DROPPED {
                    return DROPPED;
                }
                let c: [f64; 3] = std::array::from_fn(|k| {
                    (f64::from(t.p[0][k]) + f64::from(t.p[1][k]) + f64::from(t.p[2][k])) / 3.0
                });
                morton3(c, rlo, rhi)
            })
            .collect();
        order::sort_by_key(&mut tris, &keys);
        drop(keys);
        tris.truncate(tris.len() - gone);
        let keys: Vec<u32> = lines
            .par_iter()
            .map(|l| {
                let c: [f64; 3] = std::array::from_fn(|k| (l.a[k] + l.b[k]) / 2.0);
                morton3(c, lo, hi)
            })
            .collect();
        order::sort_by_key(&mut lines, &keys);
        drop(keys);
        let boxes = |pts: &mut dyn Iterator<Item = [f64; 3]>| -> ([f64; 3], [f64; 3]) {
            let (mut mn, mut mx) = ([f64::MAX; 3], [f64::MIN; 3]);
            for p in pts {
                for k in 0..3 {
                    mn[k] = mn[k].min(p[k]);
                    mx[k] = mx[k].max(p[k]);
                }
            }
            (mn, mx)
        };
        let tri_chunks = tris
            .par_chunks(PICK_CHUNK)
            .map(|c| {
                let (mn, mx) = boxes(&mut c.iter().flat_map(|t| t.p.map(|p| p.map(f64::from))));
                (
                    std::array::from_fn(|k| mn[k] + origin[k]),
                    std::array::from_fn(|k| mx[k] + origin[k]),
                )
            })
            .collect();
        let line_chunks = lines
            .par_chunks(PICK_CHUNK)
            .map(|c| boxes(&mut c.iter().flat_map(|l| [l.a, l.b])))
            .collect();
        WorldScene {
            id: NEXT_WORLD_ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
            tris,
            origin,
            lines,
            tops,
            ids,
            bbox,
            tri_chunks,
            line_chunks,
        }
    }

    /// The same scene without its triangles and lines: what a viewer that
    /// has handed them to the GPU keeps (the box, the names), a fraction of
    /// the memory of a big model's.
    pub fn without_items(&self) -> WorldScene {
        WorldScene {
            id: self.id,
            tris: Vec::new(),
            origin: self.origin,
            lines: Vec::new(),
            tops: self.tops.clone(),
            ids: self.ids.clone(),
            bbox: self.bbox,
            tri_chunks: Vec::new(),
            line_chunks: Vec::new(),
        }
    }

    /// The middle of the bounding box: the origin the GPU works relative to.
    pub fn centre(&self) -> [f64; 3] {
        let b = self.bbox;
        std::array::from_fn(|k| (b[k] + b[k + 3]) / 2.0)
    }

    /// The corners of a triangle of this scene, in drawing coordinates.
    pub fn corners(&self, t: &WorldTri) -> [[f64; 3]; 3] {
        let o = self.origin;
        t.p.map(|p| std::array::from_fn(|k| o[k] + f64::from(p[k])))
    }

    /// Handle of the top-level entity a triangle of this scene belongs to
    /// (0 if its [`WorldTri::ent`] names nothing here).
    pub fn top_of(&self, t: &WorldTri) -> u64 {
        self.ids.get(t.ent[0] as usize).copied().unwrap_or(0)
    }

    /// Handle of the object a triangle of this scene was made from (0 if its
    /// [`WorldTri::ent`] names nothing here).
    pub fn source_of(&self, t: &WorldTri) -> u64 {
        self.ids.get(t.ent[1] as usize).copied().unwrap_or(0)
    }
}

/// A [`WorldScene`] seen through one view. The GPU takes the view as a
/// rotation and an offset: a point `p` lands at `rot * (p - origin) + k`
/// (less the screen centre, see [`WorldView::offset`]).
#[derive(Clone)]
pub struct WorldView {
    /// The surfaces and lines seen.
    pub scene: Arc<WorldScene>,
    /// The view's linear part (rows), applied to a point relative to the centre.
    pub rot: [[f64; 3]; 3],
    /// Where the scene's centre lands in the view.
    pub k: [f64; 3],
    /// Depth (toward the viewer) range of the scene in this view.
    pub depth: [f64; 2],
    /// Bounds of the scene in this view: `[min x, min y, max x, max y]`.
    pub bounds: [f64; 4],
}

impl WorldView {
    /// Triangles and line segments drawn by the GPU.
    pub fn count(&self) -> usize {
        self.scene.tris.len() + self.scene.lines.len()
    }

    /// `bounds` grown by the scene's. An empty scene (everything else
    /// isolated or hidden away) has no extent: its placeholder box at the
    /// origin would pull a fit there.
    pub fn merged_bounds(&self, bounds: Option<[f64; 4]>) -> Option<[f64; 4]> {
        if self.count() == 0 {
            return bounds;
        }
        let w = self.bounds;
        Some(match bounds {
            None => w,
            Some(b) => [
                b[0].min(w[0]),
                b[1].min(w[1]),
                b[2].max(w[2]),
                b[3].max(w[3]),
            ],
        })
    }

    /// Sees `scene` through the view `v` (see [`Affine::view`]).
    pub fn new(scene: Arc<WorldScene>, v: &Affine) -> WorldView {
        let origin = scene.centre();
        let rot = [[v.a, v.c, v.g], [v.b, v.d, v.h], [v.i, v.j, v.k]];
        let t = [v.e, v.f, v.l];
        let k = std::array::from_fn(|r| (0..3).map(|c| rot[r][c] * origin[c]).sum::<f64>() + t[r]);
        let b = scene.bbox;
        let mut depth = [f64::INFINITY, f64::NEG_INFINITY];
        let mut bounds = [
            f64::INFINITY,
            f64::INFINITY,
            f64::NEG_INFINITY,
            f64::NEG_INFINITY,
        ];
        for corner in 0..8usize {
            let p = std::array::from_fn(|k| if corner >> k & 1 == 0 { b[k] } else { b[k + 3] });
            let q = v.apply3(p);
            depth = [depth[0].min(q[2]), depth[1].max(q[2])];
            bounds = [
                bounds[0].min(q[0]),
                bounds[1].min(q[1]),
                bounds[2].max(q[0]),
                bounds[3].max(q[1]),
            ];
        }
        if !depth[0].is_finite() {
            depth = [0.0, 0.0];
            bounds = [0.0; 4];
        }
        WorldView {
            scene,
            rot,
            k,
            depth,
            bounds,
        }
    }

    /// The view-plane box of a box of the scene.
    fn view_box(&self, mn: [f64; 3], mx: [f64; 3]) -> [f64; 4] {
        let o = self.scene.centre();
        let (mut x0, mut y0, mut x1, mut y1) = (f64::MAX, f64::MAX, f64::MIN, f64::MIN);
        for c in 0..8 {
            let q = [
                if c & 1 == 0 { mn[0] } else { mx[0] },
                if c & 2 == 0 { mn[1] } else { mx[1] },
                if c & 4 == 0 { mn[2] } else { mx[2] },
            ];
            for r in 0..2 {
                let v = (0..3).map(|k| self.rot[r][k] * (q[k] - o[k])).sum::<f64>() + self.k[r];
                if r == 0 {
                    x0 = x0.min(v);
                    x1 = x1.max(v);
                } else {
                    y0 = y0.min(v);
                    y1 = y1.max(v);
                }
            }
        }
        [x0, y0, x1, y1]
    }

    /// The chunk ranges of `n` items whose box reaches within `margin` of `p`.
    fn chunks_near(
        &self,
        boxes: &[([f64; 3], [f64; 3])],
        p: P,
        margin: f64,
    ) -> Vec<std::ops::Range<usize>> {
        boxes
            .iter()
            .enumerate()
            .filter(|(_, (mn, mx))| {
                let b = self.view_box(*mn, *mx);
                p[0] >= b[0] - margin
                    && p[0] <= b[2] + margin
                    && p[1] >= b[1] - margin
                    && p[1] <= b[3] + margin
            })
            .map(|(i, _)| i * PICK_CHUNK..(i + 1) * PICK_CHUNK)
            .collect()
    }

    /// The surface triangles that can be under `p`.
    fn tris_near(&self, p: P) -> impl Iterator<Item = &WorldTri> + '_ {
        let all = &self.scene.tris;
        #[allow(clippy::single_range_in_vec_init)] // one range over everything is intended
        let ranges = if self.scene.tri_chunks.len() * PICK_CHUNK >= all.len()
            && !self.scene.tri_chunks.is_empty()
        {
            self.chunks_near(&self.scene.tri_chunks, p, 1e-9)
        } else {
            vec![0..all.len()]
        };
        ranges
            .into_iter()
            .flat_map(move |r| all[r.start.min(all.len())..r.end.min(all.len())].iter())
    }

    /// The 3D line segments that can be within `reach` of `p`.
    pub fn lines_near(&self, p: P, reach: f64) -> impl Iterator<Item = &WorldLine> + '_ {
        let all = &self.scene.lines;
        #[allow(clippy::single_range_in_vec_init)] // one range over everything is intended
        let ranges = if self.scene.line_chunks.len() * PICK_CHUNK >= all.len()
            && !self.scene.line_chunks.is_empty()
        {
            self.chunks_near(&self.scene.line_chunks, p, reach)
        } else {
            vec![0..all.len()]
        };
        ranges
            .into_iter()
            .flat_map(move |r| all[r.start.min(all.len())..r.end.min(all.len())].iter())
    }

    /// A point of the scene in the view (the plane the drawing is seen on).
    pub fn project(&self, q: [f64; 3]) -> [f64; 2] {
        let o = self.scene.centre();
        let v: [f64; 3] = std::array::from_fn(|r| {
            (0..3).map(|c| self.rot[r][c] * (q[c] - o[c])).sum::<f64>() + self.k[r]
        });
        [v[0], v[1]]
    }

    /// What is seen under `p` (a point of the view): the nearest 3D line
    /// within reach or the nearest surface under it, whichever is nearer the
    /// viewer, as its `(top, source)` handles. Judged on the same surfaces the
    /// GPU draws, so what is seen is what is picked. `None` when nothing is
    /// there.
    /// `section`: a plane (normal and offset, drawing coordinates) beyond which
    /// nothing is drawn, so nothing there is picked either.
    pub fn pick_world(
        &self,
        p: P,
        tol: f64,
        visible: impl Fn(u32) -> bool,
        section: Option<([f64; 3], f64)>,
    ) -> Option<(u64, u64)> {
        let beyond =
            |q: [f64; 3]| section.is_some_and(|(n, d)| n[0] * q[0] + n[1] * q[1] + n[2] * q[2] > d);
        let origin = self.scene.centre();
        let to_view = |q: [f64; 3]| -> [f64; 3] {
            std::array::from_fn(|r| {
                (0..3)
                    .map(|c| self.rot[r][c] * (q[c] - origin[c]))
                    .sum::<f64>()
                    + self.k[r]
            })
        };
        // The nearest line within reach (larger view depth is nearer the viewer).
        let mut line: Option<(f64, (u64, u64))> = None;
        for l in self.lines_near(p, tol) {
            if !visible(l.layer) || beyond(l.a) && beyond(l.b) {
                continue;
            }
            let (a, b) = (to_view(l.a), to_view(l.b));
            let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
            let len2 = dx * dx + dy * dy;
            let t = if len2 > 0.0 {
                (((p[0] - a[0]) * dx + (p[1] - a[1]) * dy) / len2).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let (qx, qy) = (a[0] + t * dx, a[1] + t * dy);
            if ((qx - p[0]).powi(2) + (qy - p[1]).powi(2)).sqrt() > tol {
                continue;
            }
            let z = a[2] + (b[2] - a[2]) * t;
            if line.is_none_or(|(lz, _)| z > lz) {
                line = Some((z, (l.top, l.source)));
            }
        }
        // The nearest surface under `p`.
        let mut surface: Option<(f64, (u64, u64))> = None;
        for t in self.tris_near(p) {
            if !visible(t.layer) {
                continue;
            }
            let q = self.scene.corners(t);
            if beyond(q[0]) && beyond(q[1]) && beyond(q[2]) {
                continue;
            }
            let v: [[f64; 3]; 3] = q.map(to_view);
            let (a, b, c) = (v[0], v[1], v[2]);
            let den = (b[1] - c[1]) * (a[0] - c[0]) + (c[0] - b[0]) * (a[1] - c[1]);
            if den.abs() < 1e-12 {
                continue;
            }
            let l1 = ((b[1] - c[1]) * (p[0] - c[0]) + (c[0] - b[0]) * (p[1] - c[1])) / den;
            let l2 = ((c[1] - a[1]) * (p[0] - c[0]) + (a[0] - c[0]) * (p[1] - c[1])) / den;
            let l3 = 1.0 - l1 - l2;
            if l1 < -1e-9 || l2 < -1e-9 || l3 < -1e-9 {
                continue;
            }
            let z = l1 * a[2] + l2 * b[2] + l3 * c[2];
            if surface.is_none_or(|(sz, _)| z > sz) {
                surface = Some((z, (self.scene.top_of(t), self.scene.source_of(t))));
            }
        }
        // A tolerance of a thousandth of the depth range: a line lying on a
        // surface still counts.
        let eps = (self.depth[1] - self.depth[0]).abs() * 1e-3;
        match (line, surface) {
            (Some((zl, h)), Some((sz, _))) if zl >= sz - eps => Some(h),
            (Some((_, h)), None) => Some(h),
            (_, Some((_, h))) => Some(h),
            (None, None) => None,
        }
    }

    /// The depth (toward the viewer) of the surface nearest the viewer under
    /// `p` (a point of the view), else of the nearest 3D line within `tol`.
    pub fn depth_at(&self, p: P, tol: f64) -> Option<f64> {
        let origin = self.scene.centre();
        let to_view = |q: [f64; 3]| -> [f64; 3] {
            std::array::from_fn(|r| {
                (0..3)
                    .map(|c| self.rot[r][c] * (q[c] - origin[c]))
                    .sum::<f64>()
                    + self.k[r]
            })
        };
        let mut best: Option<f64> = None;
        for t in self.tris_near(p) {
            let [a, b, c] = self.scene.corners(t).map(to_view);
            let den = (b[1] - c[1]) * (a[0] - c[0]) + (c[0] - b[0]) * (a[1] - c[1]);
            if den.abs() < 1e-12 {
                continue;
            }
            let l1 = ((b[1] - c[1]) * (p[0] - c[0]) + (c[0] - b[0]) * (p[1] - c[1])) / den;
            let l2 = ((c[1] - a[1]) * (p[0] - c[0]) + (a[0] - c[0]) * (p[1] - c[1])) / den;
            let l3 = 1.0 - l1 - l2;
            if l1 < -1e-9 || l2 < -1e-9 || l3 < -1e-9 {
                continue;
            }
            let z = l1 * a[2] + l2 * b[2] + l3 * c[2];
            best = Some(best.map_or(z, |m| m.max(z)));
        }
        if best.is_some() {
            return best;
        }
        for l in self.lines_near(p, tol) {
            let (a, b) = (to_view(l.a), to_view(l.b));
            let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
            let len2 = dx * dx + dy * dy;
            let t = if len2 > 0.0 {
                (((p[0] - a[0]) * dx + (p[1] - a[1]) * dy) / len2).clamp(0.0, 1.0)
            } else {
                0.0
            };
            if ((a[0] + t * dx - p[0]).powi(2) + (a[1] + t * dy - p[1]).powi(2)).sqrt() > tol {
                continue;
            }
            let z = a[2] + (b[2] - a[2]) * t;
            best = Some(best.map_or(z, |m| m.max(z)));
        }
        best
    }

    /// The bounds, in this view, of the surfaces and lines whose entity (top
    /// or source handle) `f` accepts: `[min x, min y, max x, max y]`.
    pub fn bounds_matching(&self, f: impl Fn(u64) -> bool) -> Option<[f64; 4]> {
        let flags: Vec<bool> = self.scene.ids.iter().map(|&h| f(h)).collect();
        let o = self.scene.centre();
        let rot = self.rot;
        let k = self.k;
        let view = move |p: [f64; 3]| -> [f64; 2] {
            let q: [f64; 3] = std::array::from_fn(|r| {
                (0..3).map(|c| rot[r][c] * (p[c] - o[c])).sum::<f64>() + k[r]
            });
            [q[0], q[1]]
        };
        // Boxes (min x, min y, max x, max y) merged; the triangles in
        // parallel (a heavy drawing has millions).
        const NONE: [f64; 4] = [f64::MAX, f64::MAX, f64::MIN, f64::MIN];
        let merge = |a: [f64; 4], b: [f64; 4]| {
            [
                a[0].min(b[0]),
                a[1].min(b[1]),
                a[2].max(b[2]),
                a[3].max(b[3]),
            ]
        };
        let grow = |b: [f64; 4], q: [f64; 2]| merge(b, [q[0], q[1], q[0], q[1]]);
        let scene = &self.scene;
        let from_tris = scene
            .tris
            .par_iter()
            .fold(
                || NONE,
                |acc, t| {
                    if flags[t.ent[0] as usize] || flags[t.ent[1] as usize] {
                        scene.corners(t).iter().fold(acc, |a, p| grow(a, view(*p)))
                    } else {
                        acc
                    }
                },
            )
            .reduce(|| NONE, merge);
        let from_lines = self
            .scene
            .lines
            .par_iter()
            .fold(
                || NONE,
                |acc, l| {
                    if flags[l.ent[0] as usize] || flags[l.ent[1] as usize] {
                        grow(grow(acc, view(l.a)), view(l.b))
                    } else {
                        acc
                    }
                },
            )
            .reduce(|| NONE, merge);
        let out = merge(from_tris, from_lines);
        (out[0] <= out[2] && out[1] <= out[3]).then_some(out)
    }

    /// The offset the shader adds: where the origin lands, relative to the
    /// centre of the screen (drawing units).
    pub fn offset(&self, center: [f64; 2]) -> [f64; 3] {
        [self.k[0] - center[0], self.k[1] - center[1], self.k[2]]
    }
}

/// Cut the long triangles into pieces. A beam face thin and tall is partly
/// hidden by a slab and partly not; drawn whole in depth order it would
/// land over the slab, but its pieces are judged one by one.
fn split_long(tris: &mut Vec<WorldTri>) {
    const CAP: usize = 500_000;
    let (mut lo, mut hi) = ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]);
    for t in tris.iter() {
        for p in &t.p {
            for k in 0..3 {
                lo[k] = lo[k].min(f64::from(p[k]));
                hi[k] = hi[k].max(f64::from(p[k]));
            }
        }
    }
    let span = (0..3).map(|k| hi[k] - lo[k]).fold(0.0, f64::max);
    if !span.is_finite() || span <= 0.0 {
        return;
    }
    let max_len2 = (span / 64.0).powi(2);
    let d2 = |a: [f32; 3], b: [f32; 3]| {
        (0..3)
            .map(|k| (f64::from(a[k]) - f64::from(b[k])).powi(2))
            .sum::<f64>()
    };
    let mut out: Vec<WorldTri> = Vec::with_capacity(tris.len());
    let mut stack: Vec<WorldTri> = Vec::new();
    for t in tris.drain(..) {
        stack.push(t);
        while let Some(t) = stack.pop() {
            let e = [d2(t.p[0], t.p[1]), d2(t.p[1], t.p[2]), d2(t.p[2], t.p[0])];
            let (i, longest) = (0..3).fold((0, 0.0), |m, k| if e[k] > m.1 { (k, e[k]) } else { m });
            if longest <= max_len2 || out.len() + stack.len() > CAP {
                out.push(t);
                continue;
            }
            // Bisect the longest edge i -> j, with k the opposite corner.
            let (j, k) = ((i + 1) % 3, (i + 2) % 3);
            let mid: [f32; 3] = std::array::from_fn(|m| {
                ((f64::from(t.p[i][m]) + f64::from(t.p[j][m])) / 2.0) as f32
            });
            // The normal at the middle: the mean of the two ends'.
            let vm: [i16; 2] = {
                let (a, b) = (octa::unpack(t.vn[i]), octa::unpack(t.vn[j]));
                let s: [f64; 3] = std::array::from_fn(|m| f64::from(a[m]) + f64::from(b[m]));
                let l = (s[0] * s[0] + s[1] * s[1] + s[2] * s[2]).sqrt();
                if l > 1e-6 {
                    octa::pack(s).unwrap_or(t.vn[i])
                } else {
                    t.vn[i]
                }
            };
            for (pa, pb, na, nb) in [(t.p[i], mid, t.vn[i], vm), (mid, t.p[j], vm, t.vn[j])] {
                stack.push(WorldTri {
                    p: [pa, pb, t.p[k]],
                    vn: [na, nb, t.vn[k]],
                    ..t.clone()
                });
            }
        }
    }
    *tris = out;
}

/// A shaded triangle in view coordinates, with what a primitive needs.
struct ShadedTri {
    /// Toward the viewer: larger is nearer.
    depth: f64,
    /// The depth of each corner.
    z: [f64; 3],
    pts: [P; 3],
    rgb: u32,
    alpha: u8,
    layer: u32,
    top: u64,
    source: u64,
}

struct Builder<'a> {
    doc: &'a Document,
    /// The view the drawing is projected through.
    view: Affine,
    /// The surfaces already in drawing coordinates (the shaded build):
    /// entities that make them are not drawn again.
    reuse: Option<Arc<WorldScene>>,
    /// The surfaces and 3D lines are drawn from the world scene (built with
    /// this walk, or alongside it): they are not built here.
    skip_world: bool,
    /// Collects the surfaces' triangles and lines when making the world
    /// scene (`capturing`).
    capture: Capture,
    /// Set while capturing a model too big to keep whole (see [`Lod`]).
    lod: Option<Arc<Lod>>,
    /// Surfaces with every edge shorter than this (squared) are left out.
    min_edge2: f64,
    capturing: bool,
    capture_lines: Vec<WorldLine>,
    /// Hidden surfaces judged coarsely, for speed.
    fast: bool,
    /// Surfaces are drawn with a depth buffer: none are culled here.
    gpu: bool,
    /// Show model space through VIEWPORT entities.
    viewports: bool,
    /// The model's primitives, built on the first viewport.
    model: Option<Arc<Vec<Prim>>>,
    /// The warning about a viewport seen from a 3D direction (once per build).
    vp_warning: Option<Diagnostic>,
    /// Whether a viewport showed the model (its diagnostics are added once).
    uses_model: bool,
    /// Dimensions with no stored geometry (drawn by AutoCAD from the style).
    dims_without_block: Vec<u64>,
    /// Told how far through the top-level block the build is.
    progress: Option<&'a LoadProgress>,
    top_block: u64,
    /// Draw surfaces filled and shaded; the triangles wait here to be
    /// sorted far to near.
    shaded: bool,
    tris: Vec<ShadedTri>,
    /// The depth of each point of the polylines (by primitive index) in the
    /// shaded view, to hide what lies behind a surface.
    line_z: Vec<(usize, Vec<f64>)>,
    /// Keep the heights of lines and points (see [`Geometry::heights`]).
    keep_z: bool,
    heights: Vec<(usize, Vec<f64>)>,
    z_range: Option<[f64; 2]>,
    /// The material of the entity being drawn (a MATERIAL handle).
    cur_material: Option<u64>,
    /// The entity's own opacity (0..=255), from its transparency.
    cur_alpha: u8,
    /// Recording for [`crate::turn::Template`]: the transform each primitive
    /// was made with (entity to view), one per primitive.
    rec: Option<Vec<Affine>>,
    g: Geometry,
    unsupported: BTreeMap<String, usize>,
    missing_layer: usize,
    missing_block: HashSet<u64>,
    stack: Vec<u64>,
    truncated: bool,
    degenerate: usize,
}

/// One entity's resolved appearance and placement.
/// A solid with at least twice this many triangles has them made into world
/// triangles in parallel parts of this many (see
/// [`Builder::shade_solid_tris`]).
const PAR_CAPTURE: usize = 16 * 1024;

/// What making a world triangle needs of the builder: a copy threads share.
#[derive(Clone, Copy)]
struct Paint<'p> {
    doc: &'p Document,
    xf: &'p Affine,
    min_edge2: f64,
    alpha: u8,
    color: u32,
    layer: u32,
}

impl Paint<'_> {
    /// Triangle `p` (normals `vn` at its corners), in drawing coordinates,
    /// and the world triangle it makes (corners not yet set): `None` when
    /// every edge is shorter than the builder keeps.
    fn tri(
        &self,
        p: [[f64; 3]; 3],
        vn: [[f64; 3]; 3],
        material: Option<u64>,
        face_color: Option<u32>,
    ) -> Option<([[f64; 3]; 3], WorldTri)> {
        let xf = self.xf;
        let lin = |n: [f64; 3]| {
            [
                xf.a * n[0] + xf.c * n[1] + xf.g * n[2],
                xf.b * n[0] + xf.d * n[1] + xf.h * n[2],
                xf.i * n[0] + xf.j * n[1] + xf.k * n[2],
            ]
        };
        // In drawing coordinates (the view is the identity while capturing).
        let q: [[f64; 3]; 3] = std::array::from_fn(|k| xf.apply3(p[k]));
        if self.min_edge2 > 0.0 && max_edge2(&q) < self.min_edge2 {
            return None;
        }
        // The material's diffuse colour, else the colour the model gives the
        // face, else the entity's colour.
        let base = match material.and_then(|h| self.doc.materials.get(&h)) {
            Some(&rgb) => rgb,
            None => match face_color.and_then(aci_rgb) {
                Some(rgb) => rgb,
                None if self.color == FOREGROUND || self.color == BACKGROUND => 0xB4BCCC,
                None => self.color,
            },
        };
        let alpha = match material.and_then(|h| self.doc.material_alpha.get(&h)) {
            Some(&m) => (m as u32 * self.alpha as u32 / 255) as u8,
            None => self.alpha,
        };
        let t = WorldTri {
            p: [[0.0; 3]; 3],
            vn: octa::pack_corners(vn.map(lin), &q),
            argb: (u32::from(alpha) << 24) | (base & 0x00FF_FFFF),
            layer: self.layer,
            ent: [0, 0],
        };
        Some((q, t))
    }
}

struct Look<'x> {
    layer: u32,
    color: u32,
    top: u64,
    source: u64,
    xf: &'x Affine,
    dashing: Option<Dashing>,
}

impl Look<'_> {
    /// A copy sharing the same transform (for building a variant with
    /// `..look.clone_look()`).
    fn clone_look(&self) -> Look<'_> {
        Look {
            layer: self.layer,
            color: self.color,
            top: self.top,
            source: self.source,
            xf: self.xf,
            dashing: self.dashing.clone(),
        }
    }
}

impl<'a> Builder<'a> {
    /// Cut the parts of 3D lines that lie behind a surface.
    fn hide_covered_lines(&mut self, depth: &crate::shade::Depth) {
        let lines = std::mem::take(&mut self.line_z);
        let mut gone = Vec::new();
        let mut extra = Vec::new();
        for (idx, zs) in lines {
            let Shape::Poly { pts, closed } = &self.g.prims[idx].shape else {
                continue;
            };
            let mut p: Vec<[f64; 3]> = pts.iter().zip(&zs).map(|(q, &z)| [q[0], q[1], z]).collect();
            if *closed && p.len() > 2 {
                p.push(p[0]);
            }
            // Runs of the line that stay in sight.
            let mut runs: Vec<Vec<P>> = Vec::new();
            let mut cur: Vec<P> = Vec::new();
            let mut tail: Option<P> = None;
            let mut any_hidden = false;
            for (si, w) in p.windows(2).enumerate() {
                let len = ((w[1][0] - w[0][0]).powi(2) + (w[1][1] - w[0][1]).powi(2)).sqrt();
                // About one sample per pixel of the depth buffer.
                let n = ((len * depth.scale()).ceil() as usize).clamp(1, 512);
                for k in 0..=n {
                    if k == 0 && si > 0 {
                        continue;
                    }
                    let t = k as f64 / n as f64;
                    let q = [
                        w[0][0] + (w[1][0] - w[0][0]) * t,
                        w[0][1] + (w[1][1] - w[0][1]) * t,
                        w[0][2] + (w[1][2] - w[0][2]) * t,
                    ];
                    if depth.hidden(q) {
                        any_hidden = true;
                        if let Some(t) = tail.take() {
                            cur.push(t);
                        }
                        if cur.len() >= 2 {
                            runs.push(std::mem::take(&mut cur));
                        } else {
                            cur.clear();
                        }
                    } else if cur.is_empty() || k == 0 || k == n {
                        // A run starts here, or this is a vertex.
                        tail = None;
                        cur.push([q[0], q[1]]);
                    } else {
                        tail = Some([q[0], q[1]]);
                    }
                }
            }
            if !any_hidden {
                continue;
            }
            if cur.len() >= 2 {
                runs.push(cur);
            }
            gone.push(idx);
            for r in runs {
                extra.push((idx, r));
            }
        }
        for (idx, r) in extra {
            let mut prim = self.g.prims[idx].clone();
            let (mut lo, mut hi) = ([f64::INFINITY; 2], [f64::NEG_INFINITY; 2]);
            for q in &r {
                for k in 0..2 {
                    lo[k] = lo[k].min(q[k]);
                    hi[k] = hi[k].max(q[k]);
                }
            }
            prim.bbox = [lo[0], lo[1], hi[0], hi[1]];
            prim.shape = Shape::Poly {
                pts: r,
                closed: false,
            };
            self.g.prims.push(prim);
        }
        let mut drop = vec![false; self.g.prims.len()];
        for i in gone {
            drop[i] = true;
        }
        let mut it = drop.into_iter();
        self.g.prims.retain(|_| !it.next().unwrap_or(false));
    }

    /// The world's lines seen through the view, as polylines of the CPU
    /// path (their depths kept, for the hidden-line pass).
    fn project_world_lines(&mut self, w: &WorldScene) {
        let v = self.view;
        for l in &w.lines {
            let (p, q) = (v.apply3(l.a), v.apply3(l.b));
            self.note_depth(p[2]);
            self.note_depth(q[2]);
            let pts = vec![[p[0], p[1]], [q[0], q[1]]];
            let look = Look {
                layer: l.layer,
                color: l.color,
                top: l.top,
                source: l.source,
                xf: &Affine::IDENTITY,
                dashing: l.dashing.clone(),
            };
            let at = self.g.prims.len();
            self.push(
                Shape::Poly {
                    pts: pts.clone(),
                    closed: false,
                },
                &pts,
                &look,
            );
            if self.g.prims.len() > at {
                self.line_z.push((at, vec![p[2], q[2]]));
            }
        }
    }

    fn finish(mut self) -> Geometry {
        self.g.heights = std::mem::take(&mut self.heights);
        self.g.z_range = self.z_range;
        if let Some(d) = self.vp_warning.take() {
            self.g.diagnostics.push(d);
        }
        // Shaded triangles, far to near (the painter's algorithm).
        let tt = std::time::Instant::now();
        let mut tris = std::mem::take(&mut self.tris);
        if let Some(w) = self.reuse.take() {
            if self.gpu {
                // The GPU draws the scene from its own buffers, through this
                // view: nothing is projected here.
                let wv = WorldView::new(w, &self.view);
                self.g.depth = Some(wv.depth);
                self.g.bounds = wv.merged_bounds(self.g.bounds);
                self.g.world = Some(wv);
            } else {
                self.project_world_lines(&w);
                // Each triangle is projected and lit on its own: in parallel.
                let v = self.view;
                let proj: Vec<ShadedTri> =
                    w.tris.par_iter().map(|t| project_tri(t, &w, &v)).collect();
                tris.extend(proj);
            }
            // The depth range of what is drawn, over the finite depths.
            let (lo, hi) = tris
                .par_iter()
                .flat_map_iter(|t| t.z.into_iter())
                .filter(|z| z.is_finite())
                .fold(
                    || (f64::INFINITY, f64::NEG_INFINITY),
                    |m, z| (m.0.min(z), m.1.max(z)),
                )
                .reduce(
                    || (f64::INFINITY, f64::NEG_INFINITY),
                    |a, b| (a.0.min(b.0), a.1.max(b.1)),
                );
            if lo <= hi {
                self.note_depth(lo);
                self.note_depth(hi);
            }
        }
        let t_split = tt.elapsed();
        let corners = |tris: &[ShadedTri]| -> Vec<[[f64; 3]; 3]> {
            tris.iter()
                .map(|t| std::array::from_fn(|k| [t.pts[k][0], t.pts[k][1], t.z[k]]))
                .collect()
        };
        if self.gpu {
            // The depth buffer sorts the surfaces out; the lines still need
            // to know what covers them.
            if !self.line_z.is_empty() {
                let (_, depth) = crate::shade::visible(
                    &corners(&tris),
                    if self.fast { 250_000 } else { 1_000_000 },
                );
                self.hide_covered_lines(&depth);
            }
            let (lo, hi) = self.g.depth.map_or((0.0, 1.0), |d| (d[0], d[1]));
            let span = (hi - lo).max(1e-12);
            self.g.tri_start = self.g.prims.len();
            // Near (large depth) maps to -0.99, far to 0.99.
            let zs: Vec<[f32; 3]> = tris
                .par_iter()
                .map(|t| {
                    std::array::from_fn(|k| {
                        let f = ((t.z[k] - lo) / span).clamp(0.0, 1.0);
                        (0.99 - 1.98 * f) as f32
                    })
                })
                .collect();
            self.g.tri_z.extend(zs.iter().flatten());
            let prims: Vec<Option<Prim>> = tris.par_iter().map(fill_prim).collect();
            for p in prims {
                match p {
                    Some(p) => {
                        self.g.bounds = Some(match self.g.bounds {
                            None => p.bbox,
                            Some(b) => [
                                b[0].min(p.bbox[0]),
                                b[1].min(p.bbox[1]),
                                b[2].max(p.bbox[2]),
                                b[3].max(p.bbox[3]),
                            ],
                        });
                        self.g.prims.push(p);
                    }
                    None => self.degenerate += 1,
                }
            }
        } else {
            // Hidden surfaces (the insides of solids behind their skin) go.
            let tv = std::time::Instant::now();
            // Glass hides nothing: only the solid surfaces go in the depth
            // buffer, and glass is kept where it is not behind one.
            let budget = if self.fast { 600_000 } else { 3_000_000 };
            let (keep, depth) = if tris.iter().any(|t| t.alpha < 255) {
                let solid: Vec<&ShadedTri> = tris.iter().filter(|t| t.alpha == 255).collect();
                let c: Vec<[[f64; 3]; 3]> = solid
                    .iter()
                    .map(|t| std::array::from_fn(|k| [t.pts[k][0], t.pts[k][1], t.z[k]]))
                    .collect();
                let (kept, depth) = crate::shade::visible(&c, budget);
                let mut kept = kept.into_iter();
                let keep: Vec<bool> = tris
                    .iter()
                    .map(|t| {
                        if t.alpha == 255 {
                            kept.next().unwrap_or(true)
                        } else {
                            let m = |i: usize| (t.pts[0][i] + t.pts[1][i] + t.pts[2][i]) / 3.0;
                            !depth.hidden([m(0), m(1), (t.z[0] + t.z[1] + t.z[2]) / 3.0])
                        }
                    })
                    .collect();
                (keep, depth)
            } else {
                crate::shade::visible(&corners(&tris), budget)
            };
            if std::env::var_os("DWGVIEW_PROFILE").is_some() {
                eprintln!(
                    "  split {:?} ({} tris), visible {:?}",
                    t_split,
                    tris.len(),
                    tv.elapsed()
                );
            }
            let mut it = keep.into_iter();
            tris.retain(|_| it.next().unwrap_or(true));
            self.hide_covered_lines(&depth);
            tris.sort_by(|a, b| a.depth.total_cmp(&b.depth));
            for t in tris {
                let look = Look {
                    layer: t.layer,
                    color: t.rgb,
                    top: t.top,
                    source: t.source,
                    xf: &Affine::IDENTITY,
                    dashing: None,
                };
                self.push(Shape::Fill(t.pts.to_vec()), &t.pts, &look);
                if t.alpha < 255
                    && let Some(p) = self.g.prims.last_mut()
                {
                    p.alpha = t.alpha;
                }
            }
        }
        if self.g.tri_z.is_empty() {
            // No depth values: everything is drawn in order.
            self.g.tri_start = self.g.prims.len();
        }
        if self.missing_layer > 0 {
            self.g.diagnostics.push(Diagnostic::new(
                Severity::Warning,
                format!(
                    "{} entities refer to a layer that does not exist; they are shown on no layer",
                    self.missing_layer
                ),
            ));
        }
        for (ty, n) in &self.unsupported {
            self.g.diagnostics.push(Diagnostic::new(
                Severity::Warning,
                format!("{n} × {ty} not drawn: the viewer cannot display this entity type yet"),
            ));
        }
        if let Some(&first) = self.dims_without_block.first() {
            self.g.diagnostics.push(
                Diagnostic::new(
                    Severity::Warning,
                    format!(
                        "{} dimensions store no geometry (AutoCAD redraws them from the dimension style); they are not drawn",
                        self.dims_without_block.len()
                    ),
                )
                .at(first),
            );
        }
        if self.degenerate > 0 {
            self.g.diagnostics.push(Diagnostic::new(
                Severity::Warning,
                format!(
                    "{} entities have non-finite coordinates and were skipped",
                    self.degenerate
                ),
            ));
        }
        if self.truncated {
            self.g.diagnostics.push(Diagnostic::new(
                Severity::Error,
                format!("more than {MAX_PRIMS} primitives; the rest of the drawing was cut off"),
            ));
        }
        self.g
    }

    /// A builder for a part of the top-level entities: the same settings, and
    /// nothing built yet.
    /// A builder that captures `block`'s surfaces and lines for the world
    /// scene, with corners relative to `origin` when given (see
    /// [`Capture::sharing`]).
    fn capturing(
        doc: &'a Document,
        block: u64,
        viewports: bool,
        shaded: bool,
        origin: Option<[f64; 3]>,
    ) -> Builder<'a> {
        Builder {
            view: Affine::IDENTITY,
            reuse: None,
            skip_world: false,
            capture: origin.map_or_else(Capture::default, Capture::sharing),
            lod: doc.detail_lod(),
            min_edge2: 0.0,
            capturing: true,
            capture_lines: Vec::new(),
            fast: false,
            gpu: false,
            doc,
            g: Geometry::default(),
            unsupported: BTreeMap::new(),
            missing_layer: 0,
            missing_block: HashSet::new(),
            stack: Vec::new(),
            truncated: false,
            degenerate: 0,
            viewports,
            model: None,
            vp_warning: None,
            uses_model: false,
            dims_without_block: Vec::new(),
            progress: None,
            top_block: block,
            shaded,
            tris: Vec::new(),
            line_z: Vec::new(),
            keep_z: false,
            heights: Vec::new(),
            z_range: None,
            cur_material: None,
            cur_alpha: 255,
            rec: None,
        }
    }

    fn fork(&self) -> Builder<'a> {
        Builder {
            doc: self.doc,
            view: self.view,
            reuse: self.reuse.clone(),
            skip_world: self.skip_world,
            capture: self.capture.fork(),
            lod: self.lod.clone(),
            min_edge2: 0.0,
            capturing: self.capturing,
            capture_lines: Vec::new(),
            fast: self.fast,
            gpu: self.gpu,
            viewports: self.viewports,
            model: None,
            vp_warning: None,
            uses_model: false,
            dims_without_block: Vec::new(),
            progress: self.progress,
            top_block: self.top_block,
            shaded: self.shaded,
            tris: Vec::new(),
            line_z: Vec::new(),
            keep_z: self.keep_z,
            heights: Vec::new(),
            z_range: None,
            cur_material: self.cur_material,
            cur_alpha: self.cur_alpha,
            rec: self.rec.as_ref().map(|_| Vec::new()),
            g: Geometry {
                layer_counts: vec![0; self.g.layer_counts.len()],
                ..Default::default()
            },
            unsupported: BTreeMap::new(),
            missing_layer: 0,
            missing_block: HashSet::new(),
            stack: self.stack.clone(),
            truncated: false,
            degenerate: 0,
        }
    }

    /// Takes a part built by [`Builder::fork`] after the parts before it:
    /// its primitives come after theirs, so the drawing order is unchanged.
    fn absorb(&mut self, mut part: Builder<'a>) {
        let base = self.g.prims.len();
        self.g.prims.append(&mut part.g.prims);
        self.g.pictures.append(&mut part.g.pictures);
        if let (Some(r), Some(p)) = (&mut self.rec, &mut part.rec) {
            r.append(p);
        }
        self.tris.append(&mut part.tris);
        self.line_z
            .extend(part.line_z.drain(..).map(|(i, z)| (i + base, z)));
        self.heights
            .extend(part.heights.drain(..).map(|(i, z)| (i + base, z)));
        if let Some(r) = part.z_range {
            self.note_z(r[0]);
            self.note_z(r[1]);
        }
        self.capture.append(&mut part.capture);
        self.capture_lines.append(&mut part.capture_lines);
        self.dims_without_block.append(&mut part.dims_without_block);
        self.g.diagnostics.append(&mut part.g.diagnostics);
        if self.g.layer_counts.len() < part.g.layer_counts.len() {
            self.g.layer_counts.resize(part.g.layer_counts.len(), 0);
        }
        for (n, k) in part.g.layer_counts.iter().enumerate() {
            self.g.layer_counts[n] += k;
        }
        if let Some(b) = part.g.bounds {
            self.g.bounds = Some(match self.g.bounds {
                None => b,
                Some(a) => [
                    a[0].min(b[0]),
                    a[1].min(b[1]),
                    a[2].max(b[2]),
                    a[3].max(b[3]),
                ],
            });
        }
        if let Some(d) = part.g.depth {
            self.note_depth(d[0]);
            self.note_depth(d[1]);
        }
        for (k, v) in part.unsupported {
            *self.unsupported.entry(k).or_insert(0) += v;
        }
        self.missing_layer += part.missing_layer;
        self.missing_block.extend(part.missing_block);
        self.degenerate += part.degenerate;
        self.truncated |= part.truncated;
        self.vp_warning = self.vp_warning.take().or(part.vp_warning);
        self.uses_model |= part.uses_model;
        if self.g.prims.len() > MAX_PRIMS {
            // The parts each stop at the cap; the drawing stops at it too.
            self.g.prims.truncate(MAX_PRIMS);
            if let Some(r) = &mut self.rec {
                r.truncate(MAX_PRIMS);
            }
            self.line_z.retain(|(i, _)| *i < MAX_PRIMS);
            self.heights.retain(|(i, _)| *i < MAX_PRIMS);
            self.truncated = true;
        }
    }

    /// The top-level entities, in parallel: each part is built on its own
    /// and the parts are joined in order.
    fn entities_in_parallel(&mut self, list: &[usize], xf: &Affine, ctx: &Ctx, report: bool) {
        use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
        let doc = self.doc;
        let total = list.len();
        let done = AtomicUsize::new(0);
        let this = &*self;
        // One entity into the part `b`; false once the part is full.
        let step = |b: &mut Builder<'a>, i: usize| -> bool {
            let n = done.fetch_add(1, Relaxed);
            if let Some(p) = this.progress
                && report
                && n.is_multiple_of(256)
            {
                p.set(LoadStep::Geometry, n, total);
            }
            if b.g.prims.len() > MAX_PRIMS {
                b.truncated = true;
                return false;
            }
            let o = &doc.drawing.objects[i];
            let mut c = ctx.clone();
            if ctx.depth == 0 {
                c.top = o.handle.value;
            }
            let from = b.capture.len();
            b.min_edge2 = b.lod.as_ref().map_or(0.0, |l| l.min_edge2());
            b.entity(o, xf, &c);
            if let Some(l) = &b.lod {
                l.note(b.capture.len() - from, b.capture.lo, b.capture.hi);
            }
            true
        };
        // Solids to shade cost far more, and far more unevenly, than other
        // entities: a fixed chunk holding a few heavy ones leaves the other
        // threads idle at the end. A list with many of them is split as
        // threads run out of work, down to one entity. Others keep fixed
        // chunks: splitting them finer only costs memory (more parts, each
        // grown on its own).
        let heavy = self.shaded
            && list
                .iter()
                .filter(|&&i| behin_dwg::acis::is_modeller_type(&doc.drawing.objects[i].type_name))
                .count()
                * 8
                >= list.len();
        let parts: Vec<Builder<'a>> = if heavy {
            list.par_iter()
                .fold(
                    || this.fork(),
                    |mut b, &i| {
                        if !b.truncated {
                            step(&mut b, i);
                        }
                        b
                    },
                )
                .collect()
        } else {
            let chunk = (total / (rayon::current_num_threads() * 8)).max(64);
            list.par_chunks(chunk)
                .map(|part| {
                    let mut b = this.fork();
                    for &i in part {
                        if !step(&mut b, i) {
                            break;
                        }
                    }
                    b
                })
                .collect()
        };
        // The joined list at its final size at once: growing it by doubling
        // holds the old and the new while a big model's is copied.
        self.capture
            .reserve_exact(parts.iter().map(|p| p.capture.len()).sum());
        for part in parts {
            self.absorb(part);
        }
        if let Some(p) = self.progress
            && report
        {
            p.set(LoadStep::Geometry, total, total);
        }
    }

    fn block_entities(&mut self, block: u64, xf: &Affine, ctx: &Ctx) {
        let doc = self.doc;
        let Some(all) = doc.by_owner.get(&block) else {
            return;
        };
        // Isolating: only the chosen top-level entities are walked.
        let only = (block == self.top_block && ctx.depth == 0)
            .then(|| doc.only())
            .flatten();
        let kept: Vec<usize> = match &only {
            Some(set) => all
                .iter()
                .copied()
                .filter(|&i| set.contains(&doc.drawing.objects[i].handle.value))
                .collect(),
            None => Vec::new(),
        };
        let list: &[usize] = if only.is_some() { &kept } else { all };
        // Isolating a part of an INSERT: the rest of its block is not walked.
        let part_kept: Vec<usize>;
        let list: &[usize] = match doc.only_parts() {
            Some(p) if ctx.depth >= 1 && !p.1.contains(&ctx.top) => {
                part_kept = list
                    .iter()
                    .copied()
                    .filter(|&i| {
                        let o = &doc.drawing.objects[i];
                        p.0.contains(&o.handle.value)
                            || matches!(o.data, ObjectData::Insert(_) | ObjectData::Minsert(_))
                    })
                    .collect();
                &part_kept
            }
            _ => list,
        };
        // Hiding a part of an INSERT: that part is left out of it.
        let hide_kept: Vec<usize>;
        let list: &[usize] = match doc.hidden_parts() {
            Some(p) if ctx.depth >= 1 && p.1.contains(&ctx.top) => {
                hide_kept = list
                    .iter()
                    .copied()
                    .filter(|&i| !p.0.contains(&doc.drawing.objects[i].handle.value))
                    .collect();
                &hide_kept
            }
            _ => list,
        };
        // A large block (a layout's, or an insert's) is built in parallel:
        // one insert with many entities would otherwise hold up its chunk.
        if list.len() >= PARALLEL_MIN {
            let report = block == self.top_block && ctx.depth == 0;
            self.entities_in_parallel(list, xf, ctx, report);
            return;
        }
        for (n, &i) in list.iter().enumerate() {
            // Every entity (a store is cheap): the count must not wait for a
            // slow first chunk of entities.
            if block == self.top_block
                && let Some(p) = self.progress
            {
                p.set(LoadStep::Geometry, n, list.len());
            }
            if self.g.prims.len() > MAX_PRIMS {
                self.truncated = true;
                return;
            }
            let o = &self.doc.drawing.objects[i];
            let mut c = ctx.clone();
            if ctx.depth == 0 {
                c.top = o.handle.value;
            }
            self.entity(o, xf, &c);
        }
        if block == self.top_block
            && let Some(p) = self.progress
        {
            p.set(LoadStep::Geometry, list.len(), list.len());
        }
    }

    fn entity(&mut self, o: &Object, xf: &Affine, ctx: &Ctx) {
        let Common::Entity(e) = &o.common else {
            return;
        };
        if e.invisible != 0 {
            return;
        }
        let own = o.handle.value;
        // Its material: its own (by handle), or the insert's (ByBlock).
        self.cur_material = match e.material_flags {
            3 => e.material.and_then(|h| h.resolve(Handle(own))).map(|h| h.0),
            1 => ctx.material,
            _ => None,
        };
        // Its own transparency (by value: 0x02/0x03 in the top byte, the
        // opacity in the low one).
        let t = e.color.transparency;
        self.cur_alpha = if matches!(t >> 24, 2 | 3) {
            (t & 0xFF) as u8
        } else {
            255
        };
        // Parts of a composite entity are drawn through their parent.
        if matches!(
            o.data,
            ObjectData::Block(_)
                | ObjectData::Endblk(_)
                | ObjectData::Seqend(_)
                | ObjectData::Vertex2d(_)
                | ObjectData::Vertex3d(_)
                | ObjectData::VertexPfaceFace(_)
                | ObjectData::Attrib(_)
        ) || (ctx.depth > 0 && matches!(o.data, ObjectData::Attdef(_)))
        {
            return;
        }

        // Layer and colour.
        let mut layer = match self.doc.layer_index(e, own) {
            Some(i) => i as u32,
            None => {
                self.missing_layer += 1;
                NO_LAYER
            }
        };
        if ctx.depth > 0
            && ctx.layer != NO_LAYER
            && layer != NO_LAYER
            && self.doc.layers[layer as usize].name == "0"
        {
            layer = ctx.layer;
        }
        let by_layer = || match layer {
            NO_LAYER => FOREGROUND,
            i => self.doc.layers[i as usize].color,
        };
        let raw = e.color.raw as u16;
        let aci_color = |i: i16| match i {
            256 => by_layer(),
            0 => ctx.color,
            7 => FOREGROUND,
            1..=255 => aci::rgb(i as u8),
            _ => FOREGROUND,
        };
        // A colour-book colour keeps its RGB value in the AcDbColor object.
        let book_rgb = (raw & behin_dwg::objects::EntityColor::HAS_BOOK != 0)
            .then_some(e.color_book)
            .flatten()
            .and_then(|h| h.resolve(behin_dwg::bits::Handle(o.handle.value)))
            .and_then(|h| self.doc.drawing.color_object(h))
            .filter(|c| c.rgb >> 24 == 0xC2)
            .map(|c| c.rgb & 0xFF_FFFF);
        let color = if let Some(rgb) = book_rgb {
            rgb
        } else if raw & EntityColorFlags::RGB != 0 {
            match e.color.rgb >> 24 {
                0xC3 => aci_color((e.color.rgb & 0xFF) as i16),
                0xC0 => by_layer(),
                0xC1 => ctx.color,
                _ => e.color.rgb & 0xFF_FFFF,
            }
        } else {
            aci_color(e.color.index())
        };
        if let Some(c) = self.g.layer_counts.get_mut(layer as usize) {
            *c += 1;
        }
        let look = Look {
            layer,
            color,
            top: ctx.top,
            source: own,
            xf,
            dashing: self.dashing_for(e, own, layer, ctx),
        };
        self.shapes(o, e, &look, ctx);
    }

    /// The linetype pattern of an entity: its own, its layer's (BYLAYER) or
    /// its INSERT's (BYBLOCK), scaled by LTSCALE and the entity's scale.
    fn dashing_for(&self, e: &EntityCommon, own: u64, layer: u32, ctx: &Ctx) -> Option<Dashing> {
        enum Src {
            Layer,
            Block,
            Continuous,
            Record(u64),
        }
        let src = if self.doc.drawing.version >= behin_dwg::Version::R2000 {
            match e.ltype_flags {
                0 => Src::Layer,
                1 => Src::Block,
                2 => Src::Continuous,
                _ => match e.ltype.and_then(|r| r.resolve(Handle(own))) {
                    Some(h) => Src::Record(h.0),
                    None => Src::Layer,
                },
            }
        } else if e.is_bylayer_ltype {
            Src::Layer
        } else {
            match e.ltype.and_then(|r| r.resolve(Handle(own))) {
                Some(h) => Src::Record(h.0),
                None => Src::Layer,
            }
        };
        let by_layer = || {
            let l = self.doc.layers.get(layer as usize)?;
            self.doc.patterns.get(&l.linetype_handle).cloned()
        };
        let pattern = match src {
            Src::Continuous => None,
            Src::Layer => by_layer(),
            Src::Block => return ctx.dashing.clone(),
            Src::Record(h) => {
                // The records named ByLayer and ByBlock stand for those.
                let name = self
                    .doc
                    .object(h)
                    .and_then(|o| match &o.data {
                        ObjectData::Ltype(l) => Some(l.entry.name.to_ascii_lowercase()),
                        _ => None,
                    })
                    .unwrap_or_default();
                match name.as_str() {
                    "bylayer" => by_layer(),
                    "byblock" => return ctx.dashing.clone(),
                    _ => self.doc.patterns.get(&h).cloned(),
                }
            }
        };
        let scale = self.doc.ltscale
            * if e.ltype_scale > 0.0 && e.ltype_scale.is_finite() {
                e.ltype_scale
            } else {
                1.0
            };
        pattern.map(|p| (p, scale))
    }

    fn shapes(&mut self, o: &Object, e: &EntityCommon, look: &Look, ctx: &Ctx) {
        let own = o.handle.value;
        match &o.data {
            ObjectData::Line(l) => {
                // Shaded, a line along a mesh edge is the surface's own edge.
                let hidden = self.shaded && self.doc.mesh_lines.contains(&own);
                let p3 = |p: Point3| [p.x, p.y, p.z];
                if !hidden {
                    self.thick_wall(
                        &[p3(l.start), p3(l.end)],
                        false,
                        l.extrusion,
                        l.thickness,
                        look,
                    );
                    self.poly3(vec![p3(l.start), p3(l.end)], false, look);
                }
            }
            ObjectData::Circle(c) => {
                let pts = arc_points(xy(c.center), c.radius, 0.0, TAU, 1.0);
                let wall = Self::ocs_world(&pts, c.extrusion, c.center.z);
                self.thick_wall(&wall, true, c.extrusion, c.thickness, look);
                self.poly_ocs(pts, c.extrusion, c.center.z, true, look);
            }
            ObjectData::Arc(a) => {
                let pts = arc_points(xy(a.center), a.radius, a.start_angle, a.end_angle, 1.0);
                let wall = Self::ocs_world(&pts, a.extrusion, a.center.z);
                self.thick_wall(&wall, false, a.extrusion, a.thickness, look);
                self.poly_ocs(pts, a.extrusion, a.center.z, false, look);
            }
            ObjectData::Ellipse(el) => {
                let (pts, full) = ellipse_points(
                    el.center,
                    el.major_axis,
                    el.extrusion,
                    el.axis_ratio,
                    el.start_angle,
                    el.end_angle,
                );
                self.poly(pts, full, look);
            }
            ObjectData::Point(p) => {
                let q = look.xf.apply(xy(p.position));
                let at = self.g.prims.len();
                self.push(Shape::Point(q), &[q], look);
                if self.keep_z && self.g.prims.len() > at {
                    let z = look.xf.apply3([p.position.x, p.position.y, p.position.z])[2];
                    self.heights.push((at, vec![z]));
                }
            }
            ObjectData::LwPolyline(p) => {
                let pts: Vec<P> = p.points.iter().map(|q| [q.x, q.y]).collect();
                let closed = p.flags & 512 != 0;
                // The width at each end of each segment, when each vertex
                // has its own and no arcs get in the way.
                let own_widths = p.flags & 32 != 0
                    && p.widths.len() == p.points.len()
                    && p.bulges.iter().all(|&b| b == 0.0);
                let seg_widths: Vec<[f64; 2]> = if own_widths {
                    p.widths.iter().map(|w| [w.x, w.y]).collect()
                } else {
                    Vec::new()
                };
                let flat = bulged(&pts, &p.bulges, closed);
                self.poly_width(
                    &flat,
                    closed,
                    p.const_width,
                    &seg_widths,
                    p.thickness,
                    p.extrusion,
                    p.elevation,
                    look,
                );
                self.poly_ocs(flat, p.extrusion, p.elevation, closed, look);
            }
            ObjectData::Polyline2d(pl) => {
                let mut pts = Vec::new();
                let mut bulges = Vec::new();
                let mut z = pl.elevation;
                for v in self.children(own) {
                    if let ObjectData::Vertex2d(v) = &v.data {
                        if v.flags & 16 != 0 {
                            continue; // spline frame control point
                        }
                        pts.push([v.point.x, v.point.y]);
                        bulges.push(v.bulge);
                        z = v.point.z;
                    }
                }
                let closed = pl.flags & 1 != 0;
                let pts = bulged(&pts, &bulges, closed);
                self.poly_ocs(pts, pl.extrusion, z, closed, look);
            }
            ObjectData::Polyline3d(pl) => {
                let pts: Vec<[f64; 3]> = self
                    .children(own)
                    .filter_map(|v| match &v.data {
                        ObjectData::Vertex3d(v) if v.flags & 16 == 0 => {
                            Some([v.point.x, v.point.y, v.point.z])
                        }
                        _ => None,
                    })
                    .collect();
                self.poly3(pts, pl.closed_flags & 1 != 0, look);
            }
            ObjectData::PolylineMesh(m) => {
                let pts: Vec<[f64; 3]> = self
                    .children(own)
                    .filter_map(|v| match &v.data {
                        ObjectData::Vertex3d(v) => Some([v.point.x, v.point.y, v.point.z]),
                        _ => None,
                    })
                    .collect();
                let (mc, nc) = (m.m_count.max(0) as usize, m.n_count.max(0) as usize);
                if mc * nc != pts.len() || pts.is_empty() {
                    self.poly3(pts, false, look);
                } else if self.shaded && mc >= 2 && nc >= 2 {
                    // A surface: the grid of quads, lit smoothly.
                    self.shade_mesh(&pts, mc, nc, m.flags & 1 != 0, m.flags & 32 != 0, look);
                } else {
                    let (mc_closed, nc_closed) = (m.flags & 1 != 0, m.flags & 32 != 0);
                    for r in 0..mc {
                        let row: Vec<[f64; 3]> = (0..nc).map(|c| pts[r * nc + c]).collect();
                        self.poly3(row, nc_closed, look);
                    }
                    for c in 0..nc {
                        let col: Vec<[f64; 3]> = (0..mc).map(|r| pts[r * nc + c]).collect();
                        self.poly3(col, mc_closed, look);
                    }
                }
            }
            ObjectData::PolylinePface(_) => {
                let mut verts = Vec::new();
                let mut faces = Vec::new();
                for v in self.children(own) {
                    match &v.data {
                        ObjectData::Vertex3d(v) => verts.push([v.point.x, v.point.y, v.point.z]),
                        ObjectData::VertexPfaceFace(f) => faces.push(f.indices),
                        _ => {}
                    }
                }
                for f in faces {
                    let pts: Vec<[f64; 3]> = f
                        .iter()
                        .filter(|&&i| i != 0)
                        .filter_map(|&i| verts.get(i.unsigned_abs() as usize - 1).copied())
                        .collect();
                    if self.shaded && pts.len() >= 3 {
                        self.shade_polygon(&pts, look);
                    } else {
                        self.poly3(pts, true, look);
                    }
                }
            }
            ObjectData::Face3d(f) => {
                let mut pts: Vec<[f64; 3]> = f.corners.iter().map(|c| [c.x, c.y, c.z]).collect();
                if pts[3] == pts[2] {
                    pts.pop();
                }
                if self.shaded {
                    self.shade_polygon(&pts, look);
                } else {
                    self.poly3(pts, true, look);
                }
            }
            ObjectData::Solid(s) => {
                // Corners 3 and 4 are swapped relative to the outline order.
                let c = &s.corners;
                let z = s.elevation;
                let pts = vec![
                    [c[0].x, c[0].y],
                    [c[1].x, c[1].y],
                    [c[3].x, c[3].y],
                    [c[2].x, c[2].y],
                ];
                if self.shaded {
                    // A planar face at its elevation: depth tested with the
                    // surfaces (a 2D fill would show over whatever is in front).
                    let pts3 = Self::ocs_world(&pts, s.extrusion, z);
                    self.shade_polygon(&pts3, look);
                } else {
                    let pts = self.ocs(pts, s.extrusion, z);
                    let pts: Vec<P> = pts.iter().map(|&p| look.xf.apply(p)).collect();
                    self.push(Shape::Fill(pts.clone()), &pts, look);
                }
            }
            ObjectData::Spline(s) => {
                let pts = spline_points(s);
                self.poly(pts, s.closed && s.fit_points.is_empty(), look);
            }
            ObjectData::Text(t) => self.text_entity(t, own, look),
            ObjectData::Mtext(m) => self.mtext(m, own, look),
            ObjectData::Leader(l) => {
                let pts: Vec<P> = l.points.iter().map(|p| xy(*p)).collect();
                self.poly(pts, false, look);
            }
            ObjectData::Mline(m) => {
                let pts: Vec<P> = m.vertices.iter().map(|v| xy(v.point)).collect();
                self.poly(pts, m.open_closed & 1 != 0, look);
            }
            ObjectData::Hatch(h) => self.hatch(h, own, look),
            ObjectData::Dimension(d) => {
                // The geometry of a dimension is its anonymous block.
                match d.block.resolve(Handle(own)) {
                    Some(b) if self.doc.block_by_handle.contains_key(&b.0) => {
                        self.insert_block(b.0, &Affine::IDENTITY.then(look.xf), look, ctx);
                    }
                    // Associative dimensions of newer files store no
                    // graphics; AutoCAD redraws them from the dimension style.
                    _ => self.dims_without_block.push(own),
                }
            }
            ObjectData::Insert(ins) | ObjectData::Minsert(ins) => self.insert(o, ins, look, ctx),
            // A table is an insert of its anonymous block, turned along its
            // horizontal direction.
            ObjectData::Table(t) => {
                let mut ins = t.insert.clone();
                let hd = t.horizontal_direction;
                if ins.rotation == 0.0 && (hd.x != 0.0 || hd.y != 0.0) {
                    ins.rotation = hd.y.atan2(hd.x);
                }
                self.insert(o, &ins, look, ctx)
            }
            ObjectData::Attdef(a) => {
                let t = &a.attrib.text;
                let shown = if t.value.is_empty() {
                    &a.attrib.tag
                } else {
                    &t.value
                };
                let mut t = t.clone();
                t.value = shown.clone();
                self.text_entity(&t, own, look);
            }
            ObjectData::Tolerance(t) => {
                let rot = t.x_direction.y.atan2(t.x_direction.x);
                let text = t.text.replace('^', " ").replace("%%v", "|");
                let style = TextStyle {
                    font: self.style_font(t.dimstyle, own),
                    ..Default::default()
                };
                self.text_at(
                    xy(t.insertion),
                    t.r13_height.max(0.18),
                    rot,
                    &text,
                    (0, 2),
                    style,
                    Vec::new(),
                    look,
                );
            }
            ObjectData::Image(im) => {
                // The clip boundary (pixel coordinates, the lower-left corner
                // of the image at (-0.5, -0.5)), or the whole image.
                let o0 = xy(im.insertion);
                let at = |fx: f64, fy: f64| -> P {
                    [
                        o0[0] + im.u_vector.x * fx + im.v_vector.x * fy,
                        o0[1] + im.u_vector.y * fx + im.v_vector.y * fy,
                    ]
                };
                // The boundary is in pixels with Y running down from the top
                // edge of the image.
                let h = im.size.y;
                let pts: Vec<P> = match (im.clipping, im.clip_boundary_type, &im.clip_boundary[..])
                {
                    (true, 1, [a, b, ..]) => vec![
                        at(a.x + 0.5, h - (a.y + 0.5)),
                        at(b.x + 0.5, h - (a.y + 0.5)),
                        at(b.x + 0.5, h - (b.y + 0.5)),
                        at(a.x + 0.5, h - (b.y + 0.5)),
                    ],
                    (true, _, poly) if poly.len() >= 3 => poly
                        .iter()
                        .map(|p| at(p.x + 0.5, h - (p.y + 0.5)))
                        .collect(),
                    _ => vec![
                        at(0.0, 0.0),
                        at(im.size.x, 0.0),
                        at(im.size.x, im.size.y),
                        at(0.0, im.size.y),
                    ],
                };
                if o.type_name == "WIPEOUT" {
                    // A wipeout hides what is under it.
                    let mask = Look {
                        color: BACKGROUND,
                        ..look.clone_look()
                    };
                    let p: Vec<P> = pts.iter().map(|&q| look.xf.apply(q)).collect();
                    self.push(Shape::Fill(p.clone()), &p, &mask);
                }
                self.poly(pts, true, look);
            }
            ObjectData::Viewport(v) => self.viewport(v, own, look),
            ObjectData::Ray(r) => {
                let origin = look.xf.apply(xy(r.point));
                let tip = look
                    .xf
                    .apply([r.point.x + r.vector.x, r.point.y + r.vector.y]);
                let d = [tip[0] - origin[0], tip[1] - origin[1]];
                let n = (d[0] * d[0] + d[1] * d[1]).sqrt();
                if n > 0.0 && n.is_finite() {
                    // Bounds count only the anchor point, so an infinite line
                    // does not stretch zoom-extents.
                    self.push(
                        Shape::Ray {
                            origin,
                            dir: [d[0] / n, d[1] / n],
                            both: o.type_name == "XLINE",
                        },
                        &[origin],
                        look,
                    );
                }
            }
            ObjectData::Ole2Frame(f) => self.picture(f, look),
            ObjectData::Region(_) | ObjectData::Acis(_) | ObjectData::Surface(_) => {
                self.solid(o, look)
            }
            ObjectData::Unknown if behin_dwg::acis::is_modeller_type(&o.type_name) => {
                self.solid(o, look)
            }
            ObjectData::Unknown if o.type_name == "MESH" => self.mesh(o, look),
            _ => {
                let _ = e;
                // Entities with proxy graphics (MESH, ...) are drawn from them.
                let drawn = match &o.graphics {
                    Some(g) => self.proxy_graphics(g, look),
                    None => false,
                };
                if !drawn {
                    *self.unsupported.entry(o.type_name.clone()).or_default() += 1;
                }
            }
        }
    }

    /// A triangle of a surface, shaded by its normal (in the entity's
    /// coordinates) against a fixed light, for the sorted fill pass.
    fn shade_tri(&mut self, p: [[f64; 3]; 3], n: [f64; 3], look: &Look) {
        self.shade_tri_smooth(p, [n; 3], look, None);
    }

    fn shade_tri_smooth(
        &mut self,
        p: [[f64; 3]; 3],
        vn: [[f64; 3]; 3],
        look: &Look,
        face_color: Option<u32>,
    ) {
        if self.skip_world {
            return;
        }
        if let Some((q, t)) = self.paint(look).tri(p, vn, self.cur_material, face_color) {
            self.capture.push(q, look.top, look.source, t);
        }
    }

    /// What making a world triangle needs of this builder and `look`.
    fn paint<'p>(&'p self, look: &'p Look) -> Paint<'p> {
        Paint {
            doc: self.doc,
            xf: look.xf,
            min_edge2: self.min_edge2,
            alpha: self.cur_alpha,
            color: look.color,
            layer: look.layer,
        }
    }

    /// A solid's (cached) triangles, as [`Builder::shade_tri_smooth`] gives
    /// each one, the face's own material replacing `entity_material`. One
    /// solid can have millions: past [`PAR_CAPTURE`] they are made in
    /// parallel parts, joined in order, so the triangles, their runs and
    /// keys are those of one serial pass.
    fn shade_solid_tris(
        &mut self,
        tris: &[crate::shade::Tri],
        look: &Look,
        entity_material: Option<u64>,
    ) {
        let one = |b: &mut Builder, t: &crate::shade::Tri| {
            b.cur_material = t.material.or(entity_material);
            b.shade_tri_smooth(t.p, t.vn.unwrap_or([t.n; 3]), look, t.color);
        };
        let mut rest = tris;
        if !self.skip_world && tris.len() >= 2 * PAR_CAPTURE {
            // Until the capture has its origin, serially: every part then
            // keeps its corners relative to the one a serial pass would.
            while !self.capture.has_origin()
                && let Some((t, r)) = rest.split_first()
            {
                one(self, t);
                rest = r;
            }
            let (paint, cap) = (self.paint(look), &self.capture);
            let parts: Vec<Capture> = rest
                .par_chunks(PAR_CAPTURE)
                .map(|chunk| {
                    let mut c = cap.part();
                    for t in chunk {
                        let material = t.material.or(entity_material);
                        if let Some((q, w)) =
                            paint.tri(t.p, t.vn.unwrap_or([t.n; 3]), material, t.color)
                        {
                            c.push(q, look.top, look.source, w);
                        }
                    }
                    c
                })
                .collect();
            self.capture
                .reserve_exact(parts.iter().map(Capture::len).sum());
            for mut p in parts {
                self.capture.append(&mut p);
            }
            rest = &[];
        }
        for t in rest {
            one(self, t);
        }
        self.cur_material = entity_material;
    }

    fn note_z(&mut self, z: f64) {
        self.z_range = Some(match self.z_range {
            None => [z, z],
            Some(r) => [r[0].min(z), r[1].max(z)],
        });
    }

    fn note_depth(&mut self, z: f64) {
        if z.is_finite() {
            self.g.depth = Some(match self.g.depth {
                None => [z, z],
                Some(d) => [d[0].min(z), d[1].max(z)],
            });
        }
    }

    /// A polygon mesh (an `m` by `n` grid of points, closed in either
    /// direction when asked), lit smoothly.
    fn shade_mesh(
        &mut self,
        pts: &[[f64; 3]],
        m: usize,
        n: usize,
        m_closed: bool,
        n_closed: bool,
        look: &Look,
    ) {
        if self.skip_world {
            return;
        }
        let mut tris = Vec::new();
        crate::shade::grid(pts, m, n, m_closed, n_closed, &mut tris);
        for t in tris {
            self.shade_tri_smooth(t.p, t.vn.unwrap_or([t.n; 3]), look, None);
        }
    }

    /// A planar polygon, triangulated (concave ones too) and shaded.
    fn shade_polygon(&mut self, pts: &[[f64; 3]], look: &Look) {
        if self.skip_world {
            return;
        }
        let mut tris = Vec::new();
        crate::shade::polygon(pts, &mut tris);
        for t in tris {
            self.shade_tri(t.p, t.n, look);
        }
    }

    /// A subdivision mesh: its faces shaded, or as edges (from its proxy
    /// graphics, which show the subdivided surface, when it has them).
    fn mesh(&mut self, o: &Object, look: &Look) {
        // Its faces and edges are in the world scene.
        if self.skip_world {
            return;
        }
        let ctx = behin_dwg::bits::Ctx::new(self.doc.drawing.version);
        let mesh = behin_dwg::objects::entities::Mesh::from_rest(&o.rest, ctx);
        // The proxy graphics hold the surface as AutoCAD shows it
        // (subdivided); the cage is the coarse fallback.
        if self.shaded
            && let Some(g) = &o.graphics
            && behin_dwg::graphics::decode(
                g,
                behin_dwg::text::Codepage(self.doc.drawing.info.codepage),
            )
            .is_ok_and(|pg| {
                pg.chunks.iter().any(|c| {
                    matches!(
                        c.primitive,
                        behin_dwg::graphics::Primitive::Shell { .. }
                            | behin_dwg::graphics::Primitive::Mesh { .. }
                    )
                })
            })
            && self.proxy_graphics(g, look)
        {
            return;
        }
        if self.shaded
            && let Some(m) = &mesh
        {
            if self.skip_world {
                return;
            }
            let verts: Vec<[f64; 3]> = m.vertices.iter().map(|p| [p.x, p.y, p.z]).collect();
            // A face's own material (its override) paints it over the mesh's.
            let own: HashMap<u32, u64> = m
                .overrides
                .iter()
                .filter_map(|ov| match ov.props.first() {
                    Some(behin_dwg::objects::entities::OverrideProp::Material(h))
                        if self.doc.materials.contains_key(&h.value) =>
                    {
                        Some((ov.face, h.value))
                    }
                    _ => None,
                })
                .collect();
            let entity_material = self.cur_material;
            for (i, f) in m.faces.iter().enumerate() {
                let pts: Vec<[f64; 3]> = f.iter().map(|&k| verts[k as usize]).collect();
                self.cur_material = own.get(&(i as u32)).copied().or(entity_material);
                self.shade_polygon(&pts, look);
            }
            self.cur_material = entity_material;
            return;
        }
        let drawn = match &o.graphics {
            Some(g) => self.proxy_graphics(g, look),
            None => false,
        };
        if drawn {
            return;
        }
        match mesh {
            Some(m) => {
                for f in &m.faces {
                    let pts: Vec<[f64; 3]> = f
                        .iter()
                        .map(|&i| {
                            let p = m.vertices[i as usize];
                            [p.x, p.y, p.z]
                        })
                        .collect();
                    self.poly3(pts, true, look);
                }
            }
            None => {
                *self.unsupported.entry(o.type_name.clone()).or_default() += 1;
            }
        }
    }

    /// A solid, region or surface: the edges of its boundary representation,
    /// or (when shading) its faces.
    fn solid(&mut self, o: &Object, look: &Look) {
        if self.shaded {
            // The walk that only draws what is not in the world scene need
            // not make the surfaces: the scene's own walk does.
            if self.skip_world && self.doc.solid_has_surface(o) {
                return;
            }
            let tris = self.doc.solid_tris(o);
            if !tris.is_empty() {
                if self.skip_world {
                    return;
                }
                // A face's own material replaces the solid's, even one with no
                // colour (Global): such a face takes the entity's colour, as in
                // FERRARI BLACK.dwg, whose spoiler is red by its layer.
                let entity_material = self.cur_material;
                self.shade_solid_tris(&tris, look, entity_material);
                return;
            }
        }
        let wires = self.doc.solid_wires_cached(o);
        if wires.is_empty() {
            // No modeller data: its proxy graphics, if any.
            let drawn = match &o.graphics {
                Some(g) => self.proxy_graphics(g, look),
                None => false,
            };
            if !drawn {
                *self.unsupported.entry(o.type_name.clone()).or_default() += 1;
            }
            return;
        }
        // One copy of the look; an edge with a colour of its own changes only that.
        let mut edge_look = look.clone_look();
        for (w, color) in wires.iter() {
            edge_look.color = color.and_then(aci_rgb).unwrap_or(look.color);
            self.poly3(w.clone(), false, &edge_look);
        }
    }

    /// Draw an entity's proxy graphics (§29) as lines: polylines, circles
    /// and arcs, and the edges of meshes and shells, all seen from above.
    /// Returns whether anything was drawn.
    fn proxy_graphics(&mut self, g: &[u8], look: &Look) -> bool {
        // Its lines and faces are in the world scene, drawn from there: the
        // proxy is not decoded again for each view.
        if self.skip_world {
            return true;
        }
        use behin_dwg::graphics::Primitive;
        let cp = behin_dwg::text::Codepage(self.doc.drawing.info.codepage);
        let Ok(pg) = behin_dwg::graphics::decode(g, cp) else {
            return false;
        };
        let mut drawn = false;
        let p2 = |p: &Point3| -> [f64; 3] { [p.x, p.y, p.z] };
        let basis = |n: &Point3| -> ([f64; 3], [f64; 3]) {
            // Two unit vectors spanning the plane with normal `n`.
            let l = (n.x * n.x + n.y * n.y + n.z * n.z).sqrt();
            let n = if l > 0.0 {
                [n.x / l, n.y / l, n.z / l]
            } else {
                [0.0, 0.0, 1.0]
            };
            let up = if n[2].abs() < 0.9 {
                [0.0, 0.0, 1.0]
            } else {
                [1.0, 0.0, 0.0]
            };
            let u = [
                up[1] * n[2] - up[2] * n[1],
                up[2] * n[0] - up[0] * n[2],
                up[0] * n[1] - up[1] * n[0],
            ];
            let ul = (u[0] * u[0] + u[1] * u[1] + u[2] * u[2]).sqrt();
            let u = [u[0] / ul, u[1] / ul, u[2] / ul];
            let v = [
                n[1] * u[2] - n[2] * u[1],
                n[2] * u[0] - n[0] * u[2],
                n[0] * u[1] - n[1] * u[0],
            ];
            (u, v)
        };
        // Shaded: the surface's own faces are filled, and its edges left out.
        let fills = self.shaded
            && pg.chunks.iter().any(|c| {
                matches!(
                    c.primitive,
                    Primitive::Shell { .. } | Primitive::Mesh { .. }
                )
            });
        for c in &pg.chunks {
            if fills
                && !matches!(
                    c.primitive,
                    Primitive::Shell { .. } | Primitive::Mesh { .. }
                )
            {
                continue;
            }
            match &c.primitive {
                Primitive::Polyline(pts) | Primitive::PolylineNormal(pts, _) => {
                    self.poly3(pts.iter().map(p2).collect(), false, look);
                    drawn = true;
                }
                Primitive::Polygon(pts) => {
                    self.poly3(pts.iter().map(p2).collect(), true, look);
                    drawn = true;
                }
                Primitive::Circle {
                    center,
                    radius,
                    normal,
                } => {
                    let (u, v) = basis(normal);
                    let pts: Vec<[f64; 3]> = (0..64)
                        .map(|i| {
                            let t = std::f64::consts::TAU * i as f64 / 64.0;
                            let (s, c) = t.sin_cos();
                            [
                                center.x + radius * (u[0] * c + v[0] * s),
                                center.y + radius * (u[1] * c + v[1] * s),
                                center.z + radius * (u[2] * c + v[2] * s),
                            ]
                        })
                        .collect();
                    self.poly3(pts, true, look);
                    drawn = true;
                }
                Primitive::Arc {
                    center,
                    radius,
                    normal,
                    start,
                    sweep,
                    ..
                } => {
                    // `start` is the direction of the arc's first point.
                    let n = [normal.x, normal.y, normal.z];
                    let sl = (start.x * start.x + start.y * start.y + start.z * start.z).sqrt();
                    if sl > 0.0 && radius.is_finite() && sweep.is_finite() {
                        let u = [start.x / sl, start.y / sl, start.z / sl];
                        let v = [
                            n[1] * u[2] - n[2] * u[1],
                            n[2] * u[0] - n[0] * u[2],
                            n[0] * u[1] - n[1] * u[0],
                        ];
                        let steps = ((sweep.abs() / std::f64::consts::TAU) * 64.0)
                            .ceil()
                            .max(2.0) as usize;
                        let pts: Vec<[f64; 3]> = (0..=steps)
                            .map(|i| {
                                let t = sweep * i as f64 / steps as f64;
                                let (s, c) = t.sin_cos();
                                [
                                    center.x + radius * (u[0] * c + v[0] * s),
                                    center.y + radius * (u[1] * c + v[1] * s),
                                    center.z + radius * (u[2] * c + v[2] * s),
                                ]
                            })
                            .collect();
                        self.poly3(pts, false, look);
                        drawn = true;
                    }
                }
                Primitive::Mesh {
                    rows,
                    cols,
                    vertices,
                    ..
                } => {
                    let (r, c) = (*rows as usize, *cols as usize);
                    if r * c == vertices.len() && r > 0 && c > 0 && self.shaded {
                        for i in 0..r.saturating_sub(1) {
                            for j in 0..c.saturating_sub(1) {
                                let quad = [
                                    p2(&vertices[i * c + j]),
                                    p2(&vertices[i * c + j + 1]),
                                    p2(&vertices[(i + 1) * c + j + 1]),
                                    p2(&vertices[(i + 1) * c + j]),
                                ];
                                self.shade_polygon(&quad, look);
                            }
                        }
                        drawn = true;
                    } else if r * c == vertices.len() && r > 0 && c > 0 {
                        for i in 0..r {
                            let row: Vec<[f64; 3]> =
                                (0..c).map(|j| p2(&vertices[i * c + j])).collect();
                            self.poly3(row, false, look);
                        }
                        for j in 0..c {
                            let col: Vec<[f64; 3]> =
                                (0..r).map(|i| p2(&vertices[i * c + j])).collect();
                            self.poly3(col, false, look);
                        }
                        drawn = true;
                    }
                }
                Primitive::Shell {
                    vertices, faces, ..
                } => {
                    // Faces: a count, then that many vertex indices.
                    let mut i = 0;
                    while i < faces.len() {
                        let n = faces[i].unsigned_abs() as usize;
                        let idx = faces.get(i + 1..i + 1 + n).unwrap_or(&[]);
                        let pts: Vec<[f64; 3]> = idx
                            .iter()
                            .filter_map(|&k| vertices.get(k.unsigned_abs() as usize))
                            .map(p2)
                            .collect();
                        if self.shaded && pts.len() >= 3 {
                            self.shade_polygon(&pts, look);
                        } else {
                            self.poly3(pts, true, look);
                        }
                        drawn = true;
                        i += 1 + n;
                    }
                }
                _ => {}
            }
        }
        drawn
    }

    /// A paper-space viewport: its outline, and model space seen through it.
    fn viewport(&mut self, v: &ent::Viewport, own: u64, look: &Look) {
        let (cx, cy) = (v.center.x, v.center.y);
        let (hw, hh) = (v.width / 2.0, v.height / 2.0);
        if hw.is_nan() || hh.is_nan() || hw <= 0.0 || hh <= 0.0 {
            return;
        }
        let rect = [cx - hw, cy - hh, cx + hw, cy + hh];
        // The sheet's own viewport (id 1) views the sheet: same centre, same
        // height. AutoCAD draws no frame for it. Viewports that are switched
        // off show nothing but their frame.
        let same = |a: f64, b: f64| (a - b).abs() <= 1e-6 * (1.0 + a.abs().max(b.abs()));
        let is_sheet = same(v.view_height, v.height)
            && same(v.view_center.x, v.center.x)
            && same(v.view_center.y, v.center.y);
        if !is_sheet {
            self.poly(
                vec![
                    [rect[0], rect[1]],
                    [rect[2], rect[1]],
                    [rect[2], rect[3]],
                    [rect[0], rect[3]],
                ],
                true,
                look,
            );
        }
        let on = v.status_flags & 0x8000 != 0;
        if !self.viewports || is_sheet || !on || v.view_height.is_nan() || v.view_height <= 0.0 {
            return;
        }
        let d = v.view_direction;
        if (d.x.abs() > 1e-6 || d.y.abs() > 1e-6 || d.z < 0.0) && self.vp_warning.is_none() {
            self.vp_warning = Some(
                Diagnostic::new(
                    Severity::Warning,
                    format!(
                        "viewport {own:X} looks at the model from a 3D direction; shown in plan"
                    ),
                )
                .at(own),
            );
        }
        if self.model.is_none() {
            if self.doc.layouts.first().is_none_or(|l| l.name != "Model") {
                return;
            }
            let (prims, _, _) = self.doc.model_prims(self.progress);
            self.model = Some(prims.clone());
            self.uses_model = true;
        }
        let model = self.model.take().unwrap_or_default();

        let scale = v.height / v.view_height;
        // The view's twist turns the model the other way on the sheet.
        let (sn, cs) = (-v.twist_angle).sin_cos();
        let (tx, ty) = (v.view_target.x, v.view_target.y);
        let (vx, vy) = (v.view_center.x, v.view_center.y);
        let tf = |p: P| {
            let (dx, dy) = (p[0] - tx, p[1] - ty);
            let (rx, ry) = (dx * cs - dy * sn, dx * sn + dy * cs);
            [cx + scale * (rx - vx), cy + scale * (ry - vy)]
        };
        let frozen: HashSet<u32> = v
            .frozen_layers
            .iter()
            .filter_map(|h| h.resolve(Handle(own)))
            .filter_map(|h| self.doc.layer_by_handle.get(&h.0))
            .map(|&i| i as u32)
            .collect();
        // The model's pictures at the viewport's transform. A picture that
        // reaches the viewport is kept whole: it is not clipped to it.
        let (_, _, pictures) = self.doc.model_prims(self.progress);
        for pic in pictures.iter() {
            if frozen.contains(&pic.layer) {
                continue;
            }
            let corners = pic.corners.map(tf);
            let (lo, hi) = corners
                .iter()
                .fold(([f64::MAX; 2], [f64::MIN; 2]), |(lo, hi), c| {
                    (
                        [lo[0].min(c[0]), lo[1].min(c[1])],
                        [hi[0].max(c[0]), hi[1].max(c[1])],
                    )
                });
            if hi[0] < rect[0] || lo[0] > rect[2] || hi[1] < rect[1] || lo[1] > rect[3] {
                continue;
            }
            self.g.pictures.push(crate::picture::Picture {
                corners,
                layer: pic.layer,
                entity: pic.entity,
                source: pic.source,
                raster: pic.raster.clone(),
                uv: crate::picture::FULL_UV,
            });
        }
        for p in model.iter() {
            if frozen.contains(&p.layer) || matches!(p.shape, Shape::Ray { .. }) {
                continue;
            }
            // Cheap reject on the transformed bounding box.
            let corners = [
                tf([p.bbox[0], p.bbox[1]]),
                tf([p.bbox[2], p.bbox[1]]),
                tf([p.bbox[2], p.bbox[3]]),
                tf([p.bbox[0], p.bbox[3]]),
            ];
            let (lo_x, hi_x) = corners
                .iter()
                .fold((f64::MAX, f64::MIN), |a, c| (a.0.min(c[0]), a.1.max(c[0])));
            let (lo_y, hi_y) = corners
                .iter()
                .fold((f64::MAX, f64::MIN), |a, c| (a.0.min(c[1]), a.1.max(c[1])));
            if hi_x < rect[0] || lo_x > rect[2] || hi_y < rect[1] || lo_y > rect[3] {
                continue;
            }
            // With PSLTSCALE a pattern keeps its paper size inside a viewport;
            // without it the pattern is scaled with the view.
            let dashing = p.dashing.as_ref().map(|(pat, k)| {
                let k = if self.doc.psltscale { *k } else { k * scale };
                (pat.clone(), k)
            });
            // The model's own entities keep their identity: selecting one
            // inside the viewport picks it, not the viewport.
            let l = Look {
                layer: p.layer,
                color: p.color,
                top: p.entity,
                source: p.source,
                xf: &Affine::IDENTITY,
                dashing,
            };
            match &p.shape {
                Shape::Poly { pts, closed } => {
                    let q: Vec<P> = pts.iter().map(|&a| tf(a)).collect();
                    for run in clip_polyline(&q, *closed, rect) {
                        self.push(
                            Shape::Poly {
                                pts: run.clone(),
                                closed: false,
                            },
                            &run,
                            &l,
                        );
                    }
                }
                Shape::Fill(pts) => {
                    let q: Vec<P> = pts.iter().map(|&a| tf(a)).collect();
                    let c = clip_polygon(&q, rect);
                    if c.len() >= 3 {
                        self.push(Shape::Fill(c.clone()), &c, &l);
                    }
                }
                Shape::Point(a) => {
                    let q = tf(*a);
                    if inside_rect(q, rect) {
                        self.push(Shape::Point(q), &[q], &l);
                    }
                }
                Shape::Text(t) => {
                    let q = tf(t.pos);
                    if inside_rect(q, rect) {
                        let height = t.height * scale;
                        let shape = TextShape {
                            pos: q,
                            height,
                            rotation: t.rotation - v.twist_angle,
                            text: t.text.clone(),
                            h: t.h,
                            v: t.v,
                            style: t.style,
                            extra: t
                                .extra
                                .iter()
                                .map(|r| TextRun {
                                    height: r.height * scale,
                                    ..r.clone()
                                })
                                .collect(),
                        };
                        let bbox = shape.bbox();
                        self.push_bbox(Shape::Text(shape), bbox, &l);
                    }
                }
                Shape::Hatch(hd) => {
                    // Rings move with the view (soup separators stay NaN);
                    // the fill is cut to the window afterwards, so open
                    // boundaries still enclose what they should.
                    let map = |ring: &[P]| -> Vec<P> { ring.iter().map(|&a| tf(a)).collect() };
                    let polys: Vec<HatchPoly> = hd
                        .polys
                        .iter()
                        .map(|poly| HatchPoly {
                            outer: map(&poly.outer),
                            holes: poly.holes.iter().map(|r| map(r)).collect(),
                        })
                        .collect();
                    // The view is a rotation and a uniform scale, so
                    // pattern frames map by transforming points.
                    let lines: Vec<HatchLines> = hd
                        .lines
                        .iter()
                        .filter_map(|f| {
                            let o = tf(f.origin);
                            let d = tf([f.origin[0] + f.dir[0], f.origin[1] + f.dir[1]]);
                            let st = tf([f.origin[0] + f.step[0], f.origin[1] + f.step[1]]);
                            let dv = [d[0] - o[0], d[1] - o[1]];
                            let k = dv[0].hypot(dv[1]);
                            (k > 0.0).then(|| HatchLines {
                                origin: o,
                                dir: [dv[0] / k, dv[1] / k],
                                step: [st[0] - o[0], st[1] - o[1]],
                                dashes: f.dashes.iter().map(|x| x * k).collect(),
                            })
                        })
                        .collect();
                    let gradient = hd.gradient.map(|(c1, c2, a)| (c1, c2, a - v.twist_angle));
                    // The view maps the model's triangles exactly, so the fill
                    // (even-odd included) is moved, not triangulated again.
                    let mut data = HatchData {
                        polys,
                        tris: hd.tris.iter().map(|t| t.map(tf)).collect(),
                        solid: hd.solid,
                        lines,
                        gradient,
                        source: hd.source,
                        clip: None,
                    };
                    data.clip_to(rect);
                    if data.tris.is_empty() && data.lines.is_empty() {
                        continue;
                    }
                    if let Some(bb) = data.bounds() {
                        let bb = [
                            bb[0].max(rect[0]),
                            bb[1].max(rect[1]),
                            bb[2].min(rect[2]),
                            bb[3].min(rect[3]),
                        ];
                        if bb[0] < bb[2] && bb[1] < bb[3] {
                            self.push_bbox(Shape::Hatch(Arc::new(data)), bb, &l);
                        }
                    }
                }
                Shape::Ray { .. } => {}
            }
        }
        self.model = Some(model);
    }

    /// A HATCH: its boundaries as loops (in the entity's coordinates), the
    /// regions they enclose by the hatch style, and the pattern.
    fn hatch(&mut self, h: &ent::Hatch, own: u64, look: &Look) {
        let to_world = |p: P| -> P {
            let q = if is_z_axis(h.extrusion) {
                p
            } else {
                let (ax, ay) = ocs_axes(h.extrusion);
                [
                    ax[0] * p[0] + ay[0] * p[1] + h.extrusion.x * h.elevation,
                    ax[1] * p[0] + ay[1] * p[1] + h.extrusion.y * h.elevation,
                ]
            };
            look.xf.apply(q)
        };
        let mut loops: Vec<Vec<P>> = Vec::new();
        for path in &h.paths {
            if path.flags & 2 != 0 {
                let p: Vec<P> = path.polyline.iter().map(|(p, _)| [p.x, p.y]).collect();
                let b: Vec<f64> = path.polyline.iter().map(|(_, b)| *b).collect();
                let pts = bulged(&p, if path.has_bulges { &b } else { &[] }, true);
                loops.push(pts);
            } else {
                let mut pieces: Vec<Vec<P>> = path
                    .segments
                    .iter()
                    .map(|seg| {
                        let mut v = Vec::new();
                        hatch_segment(seg, &mut v);
                        v
                    })
                    .collect();
                // A sampled spline edge has many more points than its shape
                // needs, and a large boundary is slow to triangulate: thin
                // them to a small fraction of the path's size (ends kept).
                let (mut lo, mut hi) = ([f64::MAX; 2], [f64::MIN; 2]);
                for p in pieces.iter().flatten() {
                    for k in 0..2 {
                        lo[k] = lo[k].min(p[k]);
                        hi[k] = hi[k].max(p[k]);
                    }
                }
                let tol = (hi[0] - lo[0]).max(hi[1] - lo[1]) * HATCH_SPLINE_TOL;
                for (seg, piece) in path.segments.iter().zip(pieces.iter_mut()) {
                    if let ent::Segment::Spline { fit_points, .. } = seg
                        && fit_points.is_empty()
                        && tol > 0.0
                    {
                        *piece = thin_samples(piece, tol);
                    }
                }
                loops.extend(path_rings(pieces));
            }
        }
        // A solid fill in a shaded 3D view is a planar surface at its
        // elevation, depth tested with the other surfaces (a flat fill would
        // show over whatever is in front of it, as the SOLID's note says).
        if self.shaded && h.solid_fill && h.gradient.is_gradient == 0 {
            let loops: Vec<Vec<P>> = loops
                .into_iter()
                .filter(|l| {
                    l.len() >= 3 && l.iter().all(|p| !p[0].is_infinite() && !p[1].is_infinite())
                })
                .collect();
            if loops.is_empty() || self.skip_world {
                return;
            }
            let mut data = HatchData::new(hatch_regions(loops, h.style), true, Vec::new(), None);
            if h.style == 0 {
                data = data.even_odd();
            }
            for t in &data.tris {
                let pts = Self::ocs_world(t, h.extrusion, h.elevation);
                self.shade_polygon(&pts, look);
            }
            return;
        }
        let loops: Vec<Vec<P>> = loops
            .into_iter()
            .map(|l| l.into_iter().map(to_world).collect::<Vec<P>>())
            .filter(|l| {
                l.len() >= 3 && l.iter().all(|p| !p[0].is_infinite() && !p[1].is_infinite())
            })
            .collect();
        if loops.is_empty() {
            return;
        }
        let polys = hatch_regions(loops, h.style);

        let gradient = (h.gradient.is_gradient != 0 && !h.gradient.colors.is_empty()).then(|| {
            let c = |i: usize| {
                let g = &h.gradient.colors;
                (g[i.min(g.len() - 1)].rgb as u32) & 0xFF_FFFF
            };
            // The angle turns with the entity's own rotation.
            let (ux, uy) = (h.gradient.angle.cos(), h.gradient.angle.sin());
            let o = to_world([0.0, 0.0]);
            let v = to_world([ux, uy]);
            (c(0), c(1), (v[1] - o[1]).atan2(v[0] - o[0]))
        });
        // Pattern lines: the frame of each family, in drawing units.
        let mut lines = Vec::new();
        if !h.solid_fill && gradient.is_none() {
            lines.extend(
                h.pattern_lines
                    .iter()
                    .filter_map(|l| pattern_family(l, to_world)),
            );
        }
        let solid = h.solid_fill || gradient.is_some();
        let mut data = HatchData::new(polys, solid, lines, gradient);
        if h.style == 0 {
            data = data.even_odd();
        }
        data.source = own;
        let Some(bbox) = data.bounds() else { return };
        // A region too degenerate to triangulate still shows its outline.
        if data.tris.is_empty() {
            for poly in &data.polys {
                self.push_xf(
                    Shape::Poly {
                        pts: poly.outer.clone(),
                        closed: true,
                    },
                    &poly.outer,
                    &Look {
                        xf: &Affine::IDENTITY,
                        ..look.clone_look()
                    },
                    look.xf,
                );
            }
            return;
        }
        self.push_bbox_xf(
            Shape::Hatch(Arc::new(data)),
            bbox,
            &Look {
                xf: &Affine::IDENTITY,
                ..look.clone_look()
            },
            look.xf,
        );
    }

    fn children(&self, owner: u64) -> impl Iterator<Item = &Object> {
        self.doc
            .by_owner
            .get(&owner)
            .into_iter()
            .flatten()
            .map(|&i| &self.doc.drawing.objects[i])
    }

    fn insert(&mut self, o: &Object, ins: &ent::Insert, look: &Look, ctx: &Ctx) {
        let own = o.handle.value;
        let Some(block) = ins.block_header.resolve(Handle(own)) else {
            return;
        };
        let Some(&bi) = self.doc.block_by_handle.get(&block.0) else {
            if self.missing_block.insert(own) {
                self.g.diagnostics.push(
                    Diagnostic::new(
                        Severity::Warning,
                        format!("insert {own:X} refers to a block that does not exist"),
                    )
                    .at(own),
                );
            }
            return;
        };
        let ObjectData::BlockHeader(bh) = &self.doc.drawing.objects[bi].data else {
            return;
        };
        if bh.is_xref || bh.is_overlaid {
            if self.missing_block.insert(block.0) {
                self.g.diagnostics.push(
                    Diagnostic::new(
                        Severity::Warning,
                        format!("external reference \"{}\" is not loaded", bh.xref_path),
                    )
                    .at(own),
                );
            }
            return;
        }
        let (cols, rows, dc, dr) = match ins.grid {
            Some((c, r, dc, dr)) if c > 0 && r > 0 => (c as usize, r as usize, dc, dr),
            _ => (1, 1, 0.0, 0.0),
        };
        let base = [bh.base_point.x, bh.base_point.y, bh.base_point.z];
        let (s, c) = ins.rotation.sin_cos();
        let (ocs_x, ocs_y) = ocs_axes(ins.extrusion);
        let normal = norm3([ins.extrusion.x, ins.extrusion.y, ins.extrusion.z]);
        let attribs: Vec<usize> = self
            .doc
            .by_owner
            .get(&own)
            .into_iter()
            .flatten()
            .copied()
            .collect();
        for r in 0..rows.min(1000) {
            for col in 0..cols.min(1000) {
                // Array offsets are in the (rotated) insert's own axes.
                let (ox, oy) = (col as f64 * dc, r as f64 * dr);
                let pos = [
                    ins.insertion.x + ox * c - oy * s,
                    ins.insertion.y + ox * s + oy * c,
                    ins.insertion.z,
                ];
                let local = Affine::insert3(
                    base,
                    pos,
                    [ins.scale.x, ins.scale.y, ins.scale.z],
                    ins.rotation,
                    ocs_x,
                    ocs_y,
                    normal,
                );
                let xf = local.then(look.xf);
                self.insert_block(block.0, &xf, look, ctx);
            }
        }
        // Attributes carry their own (WCS) placement.
        for i in attribs {
            let a = &self.doc.drawing.objects[i];
            if let (ObjectData::Attrib(at), Common::Entity(ae)) = (&a.data, &a.common)
                && ae.invisible == 0
                && at.flags & 1 == 0
            {
                self.text_entity(&at.text, a.handle.value, look);
            }
        }
    }

    fn insert_block(&mut self, block: u64, xf: &Affine, look: &Look, ctx: &Ctx) {
        if ctx.depth >= MAX_DEPTH || self.stack.contains(&block) {
            if self.missing_block.insert(block) {
                self.g.diagnostics.push(Diagnostic::new(
                    Severity::Warning,
                    format!(
                        "block {block:X} nests itself or is deeper than {MAX_DEPTH} levels; not expanded further"
                    ),
                ));
            }
            return;
        }
        self.stack.push(block);
        let inner = Ctx {
            layer: look.layer,
            color: look.color,
            top: look.top,
            depth: ctx.depth + 1,
            dashing: look.dashing.clone(),
            material: self.cur_material,
        };
        self.block_entities(block, xf, &inner);
        self.stack.pop();
    }

    /// MTEXT: lines placed on their own baselines, tab stops honoured.
    fn mtext(&mut self, m: &ent::Mtext, own: u64, look: &Look) {
        let base = if m.text_height > 0.0 {
            m.text_height
        } else {
            1.0
        };
        let lines = layout_mtext(&m.text, base);
        if lines.is_empty() {
            return;
        }
        // Attachment: 1-3 top, 4-6 middle, 7-9 bottom; left, centre, right.
        let a = m.attachment.clamp(1, 9) as u8 - 1;
        let (hx, vy) = (a % 3, a / 3);
        // Baselines below the top of the block (negative = down).
        let mut ys = Vec::with_capacity(lines.len());
        let mut y = -lines[0].height;
        ys.push(y);
        for l in &lines[1..] {
            y -= l.height * MTEXT_LINE_PITCH;
            ys.push(y);
        }
        let total = -ys[ys.len() - 1];
        let shift = match vy {
            0 => 0.0,
            1 => total / 2.0,
            _ => total,
        };
        let rot = m.x_axis.y.atan2(m.x_axis.x);
        let (sn, cs) = rot.sin_cos();
        let ins = xy(m.insertion);
        let base_font = self.style_font(m.style, own);
        for (line, y) in lines.iter().zip(ys) {
            // Runs between two tab stops share one starting point; the
            // renderer puts them one after another.
            let mut k = 0;
            while k < line.segs.len() {
                let x0 = line.segs[k].x;
                let mut end = k + 1;
                while end < line.segs.len() && line.segs[end].x == x0 {
                    end += 1;
                }
                let runs: Vec<(String, f64, TextStyle)> = line.segs[k..end]
                    .iter()
                    .map(|seg| {
                        let font = match &seg.font {
                            Some(f) => self.doc.font_id(f.clone()),
                            None => base_font,
                        };
                        (
                            seg.text.clone(),
                            seg.height,
                            TextStyle {
                                font,
                                ..Default::default()
                            },
                        )
                    })
                    .collect();
                // Tab stops and indents are offsets from the left edge: only
                // meaningful for left attachment.
                let dx = if hx == 0 { x0 } else { 0.0 };
                let dy = y + shift;
                let at = [ins[0] + dx * cs - dy * sn, ins[1] + dx * sn + dy * cs];
                let mut it = runs.into_iter();
                if let Some((text, height, style)) = it.next() {
                    let extra: Vec<TextRun> = it
                        .map(|(text, height, style)| TextRun {
                            text,
                            height,
                            style,
                        })
                        .collect();
                    self.text_at(at, height, rot, &text, (hx, 0), style, extra, look);
                }
                k = end;
            }
        }
    }

    fn text_entity(&mut self, t: &ent::Text, own: u64, look: &Look) {
        let (h, v) = match (t.horizontal_alignment, t.vertical_alignment) {
            (0, 0) => (0, 0),
            (3 | 5, _) => (0, 0),
            (4, _) => (1, 1),
            (h, v) => (h.clamp(0, 2) as u8, [0u8, 3, 1, 2][v.clamp(0, 3) as usize]),
        };
        let anchored = t.horizontal_alignment != 0 || t.vertical_alignment != 0;
        let simple_left = matches!(t.horizontal_alignment, 3 | 5);
        let p = if anchored && !simple_left {
            t.alignment
        } else {
            t.insertion
        };
        let style = TextStyle {
            font: self.style_font(t.style, own),
            width: if t.width_factor > 0.0 {
                t.width_factor
            } else {
                1.0
            },
            oblique: t.oblique_angle,
            backward: t.generation & 2 != 0,
            upside_down: t.generation & 4 != 0,
        };
        let value = unescape_percent(&t.value);
        self.text_at(
            [p.x, p.y],
            t.height,
            t.rotation,
            &value,
            (h, v),
            style,
            Vec::new(),
            look,
        );
    }

    /// Text in an SHX font, as strokes. False if any run's font is not an
    /// SHX font that was found (the text is then drawn the usual way).
    #[allow(clippy::too_many_arguments)]
    fn shx_text(
        &mut self,
        pos: P,
        height: f64,
        rot: f64,
        text: &str,
        align: (u8, u8),
        style: TextStyle,
        extra: &[TextRun],
        look: &Look,
    ) -> bool {
        let runs: Vec<(&str, f64, TextStyle)> = std::iter::once((text, height, style))
            .chain(extra.iter().map(|r| (r.text.as_str(), r.height, r.style)))
            .collect();
        let mut fonts = Vec::with_capacity(runs.len());
        for (_, _, st) in &runs {
            match self.doc.shx_font(&self.doc.font_name(st.font)) {
                Some(f) => fonts.push(f),
                None => return false,
            }
        }
        let font_refs: Vec<&ShxFont> = fonts.iter().map(Arc::as_ref).collect();
        // Moved, turned and scaled only (no mirror, no tilt): one text,
        // stroked when drawn, at the place the strokes would have.
        if self.doc.lazy_shx() && entity_is_similarity(look.xf, &self.view) {
            let xf = look.xf;
            let ys = xf.y_scale();
            let shape = TextShape {
                pos: xf.apply(pos),
                height: height * ys,
                rotation: rot + xf.rotation(),
                text: text.to_string(),
                h: align.0,
                v: align.1,
                style,
                extra: extra
                    .iter()
                    .map(|r| TextRun {
                        height: r.height * ys,
                        ..r.clone()
                    })
                    .collect(),
            };
            let runs: Vec<(&str, f64, TextStyle)> =
                std::iter::once((shape.text.as_str(), shape.height, style))
                    .chain(
                        shape
                            .extra
                            .iter()
                            .map(|r| (r.text.as_str(), r.height, r.style)),
                    )
                    .collect();
            let strokes = crate::shx_text::strokes(
                &runs,
                &font_refs,
                shape.pos,
                shape.height,
                shape.rotation,
                align,
                style,
            );
            // Nothing drawn (no glyphs): nothing pushed, as the eager path.
            if let Some(bbox) = crate::shx_text::strokes_bbox(&strokes) {
                self.push_bbox(Shape::Text(shape), bbox, look);
            }
            return true;
        }
        let strokes = crate::shx_text::strokes(&runs, &font_refs, pos, height, rot, align, style);
        for pts in strokes {
            self.poly(pts, false, look);
        }
        true
    }

    /// The font of a text style (its font file or family name).
    fn style_font(&self, style: HandleRef, from: u64) -> u16 {
        let Some(h) = style.resolve(Handle(from)) else {
            return 0;
        };
        let name = match self.doc.object(h.0).map(|o| &o.data) {
            Some(ObjectData::Style(s)) => s.font_name.clone(),
            _ => return 0,
        };
        if name.is_empty() {
            return 0;
        }
        self.doc.font_id(FontSpec {
            name,
            ..Default::default()
        })
    }

    /// `align`: horizontal (0 left, 1 centre, 2 right) and vertical
    /// (see [`TextShape::v`]).
    #[allow(clippy::too_many_arguments)]
    fn text_at(
        &mut self,
        pos: P,
        height: f64,
        rot: f64,
        text: &str,
        align: (u8, u8),
        style: TextStyle,
        extra: Vec<TextRun>,
        look: &Look,
    ) {
        let (h, v) = align;
        if text.is_empty() {
            return;
        }
        // An SHX stroke font draws the text as lines.
        if self.shx_text(pos, height, rot, text, (h, v), style, &extra, look) {
            return;
        }
        // Right-to-left scripts: joined forms, in visual order.
        let text = &crate::shaping::to_visual(text);
        let extra: Vec<TextRun> = extra
            .into_iter()
            .map(|r| TextRun {
                text: crate::shaping::to_visual(&r.text),
                ..r
            })
            .collect();
        let p = look.xf.apply(pos);
        let height = height * look.xf.y_scale();
        let rotation = rot + look.xf.rotation();
        let shape = TextShape {
            pos: p,
            height,
            rotation,
            text: text.to_string(),
            h,
            v,
            style,
            extra: extra
                .into_iter()
                .map(|r| TextRun {
                    height: r.height * look.xf.y_scale(),
                    ..r
                })
                .collect(),
        };
        let bbox = shape.bbox();
        self.push_bbox(Shape::Text(shape), bbox, look);
    }

    /// Apply OCS → WCS (arbitrary axis algorithm) to 2D points at elevation
    /// `z`, returning the plan-view position.
    fn ocs(&self, pts: Vec<P>, ext: Point3, z: f64) -> Vec<P> {
        if is_z_axis(ext) {
            return pts;
        }
        let (ax, ay) = ocs_axes(ext);
        pts.into_iter()
            .map(|p| {
                [
                    ax[0] * p[0] + ay[0] * p[1] + ext.x * z,
                    ax[1] * p[0] + ay[1] * p[1] + ext.y * z,
                ]
            })
            .collect()
    }

    /// [`Builder::poly`] for 3D points: a block inserted with a tilted
    /// extrusion shows its depth in the plan.
    fn poly3(&mut self, pts: Vec<[f64; 3]>, closed: bool, look: &Look) {
        if pts.is_empty() {
            return;
        }
        // The 3D lines live in the world scene (on the GPU), drawn from there.
        if self.skip_world {
            return;
        }
        if self.capturing {
            let q: Vec<[f64; 3]> = pts.iter().map(|&p| look.xf.apply3(p)).collect();
            let mut run = 0.0;
            for w in q.windows(2) {
                self.push_world_line(w[0], w[1], look, run);
                run += (w[1][0] - w[0][0])
                    .hypot(w[1][1] - w[0][1])
                    .hypot(w[1][2] - w[0][2]);
            }
            if closed && q.len() > 2 {
                let (a, b) = (q[q.len() - 1], q[0]);
                self.push_world_line(a, b, look, run);
            }
            return;
        }
        let mut zs = Vec::with_capacity(pts.len());
        let pts: Vec<P> = pts
            .iter()
            .map(|&p| {
                let q = look.xf.apply3(p);
                self.note_depth(q[2]);
                let wz = self.view.unproject([q[0], q[1]], q[2])[2];
                if wz.is_finite() {
                    self.note_z(wz);
                }
                zs.push(q[2]);
                [q[0], q[1]]
            })
            .collect();
        let at = self.g.prims.len();
        self.push(
            Shape::Poly {
                pts: pts.clone(),
                closed,
            },
            &pts,
            look,
        );
        if self.keep_z && self.g.prims.len() > at {
            self.heights.push((at, zs.clone()));
        }
        if self.shaded && self.g.prims.len() > at && zs.iter().all(|z| z.is_finite()) {
            self.line_z.push((at, zs));
        }
    }

    /// One segment of a 3D line, in drawing coordinates, for the world scene.
    /// `phase` is how far into the dash pattern the segment starts (see
    /// [`WorldLine::phase`]).
    fn push_world_line(&mut self, a: [f64; 3], b: [f64; 3], look: &Look, phase: f64) {
        self.capture_lines.push(WorldLine {
            a,
            b,
            color: look.color,
            layer: look.layer,
            top: look.top,
            source: look.source,
            dashing: look.dashing.clone(),
            phase,
            ent: [0, 0],
        });
    }

    /// A polyline of OCS points at elevation `z`, placed in 3D (so a
    /// circle or polyline off the ground plane has its height in a tilted
    /// view).
    /// The wall a curve sweeps when it is extruded by its thickness along
    /// its extrusion (a CIRCLE, ARC or LINE with a thickness): a quad a
    /// segment, in the shaded view (the plan shows the curve itself).
    fn thick_wall(
        &mut self,
        pts: &[[f64; 3]],
        closed: bool,
        ext: Point3,
        thickness: f64,
        look: &Look,
    ) {
        if !self.shaded || thickness == 0.0 || pts.len() < 2 {
            return;
        }
        let l = (ext.x * ext.x + ext.y * ext.y + ext.z * ext.z).sqrt();
        let n = if l > 0.0 {
            [ext.x / l, ext.y / l, ext.z / l]
        } else {
            [0.0, 0.0, 1.0]
        };
        let t = [n[0] * thickness, n[1] * thickness, n[2] * thickness];
        let up = |p: [f64; 3]| [p[0] + t[0], p[1] + t[1], p[2] + t[2]];
        let count = if closed { pts.len() } else { pts.len() - 1 };
        for i in 0..count {
            let (a, b) = (pts[i], pts[(i + 1) % pts.len()]);
            if a == b {
                continue;
            }
            self.shade_polygon(&[a, b, up(b), up(a)], look);
        }
    }

    /// 2D points of an OCS (extrusion `ext`, elevation `z`) in the world.
    fn ocs_world(pts: &[P], ext: Point3, z: f64) -> Vec<[f64; 3]> {
        if is_z_axis(ext) {
            return pts.iter().map(|p| [p[0], p[1], z]).collect();
        }
        let (ax, ay) = ocs_axes(ext);
        let l = (ext.x * ext.x + ext.y * ext.y + ext.z * ext.z).sqrt();
        let n = if l > 0.0 {
            [ext.x / l, ext.y / l, ext.z / l]
        } else {
            [0.0, 0.0, 1.0]
        };
        pts.iter()
            .map(|p| {
                [
                    ax[0] * p[0] + ay[0] * p[1] + n[0] * z,
                    ax[1] * p[0] + ay[1] * p[1] + n[1] * z,
                    ax[2] * p[0] + ay[2] * p[1] + n[2] * z,
                ]
            })
            .collect()
    }

    fn poly_ocs(&mut self, pts: Vec<P>, ext: Point3, z: f64, closed: bool, look: &Look) {
        let p3: Vec<[f64; 3]> = if is_z_axis(ext) {
            pts.iter().map(|p| [p[0], p[1], z]).collect()
        } else {
            let (ax, ay) = ocs_axes(ext);
            let n = [ext.x, ext.y, ext.z];
            pts.iter()
                .map(|p| {
                    [
                        ax[0] * p[0] + ay[0] * p[1] + n[0] * z,
                        ax[1] * p[0] + ay[1] * p[1] + n[1] * z,
                        ax[2] * p[0] + ay[2] * p[1] + n[2] * z,
                    ]
                })
                .collect()
        };
        self.poly3(p3, closed, look);
    }

    /// The width and thickness of a 2D polyline: each segment a strip of
    /// its width (filled in plan, a surface in the shaded view), and the
    /// strips and the line itself extruded by the thickness along the
    /// extrusion. `widths` holds a (start, end) pair per vertex when the
    /// vertices have their own, else `constant` goes everywhere.
    #[allow(clippy::too_many_arguments)]
    fn poly_width(
        &mut self,
        pts: &[P],
        closed: bool,
        constant: f64,
        widths: &[[f64; 2]],
        thickness: f64,
        ext: Point3,
        z: f64,
        look: &Look,
    ) {
        let wide = constant > 0.0 || widths.iter().any(|w| w[0] > 0.0 || w[1] > 0.0);
        if (!wide && thickness == 0.0) || pts.len() < 2 {
            return;
        }
        if thickness != 0.0 && !self.shaded {
            // Wireframe draws no wall, but the thickness is depth: a drawing
            // of thick polylines is 3D and opens shaded.
            let (ax, ay) = ocs_axes(ext);
            let zz = z + thickness;
            let top = [
                ax[0] * pts[0][0] + ay[0] * pts[0][1] + ext.x * zz,
                ax[1] * pts[0][0] + ay[1] * pts[0][1] + ext.y * zz,
                ax[2] * pts[0][0] + ay[2] * pts[0][1] + ext.z * zz,
            ];
            self.note_depth(look.xf.apply3(top)[2]);
        }
        if !self.shaded && !wide {
            return;
        }
        // OCS to world: the axes of the extrusion.
        let (ax, ay) = ocs_axes(ext);
        let nl = (ext.x * ext.x + ext.y * ext.y + ext.z * ext.z).sqrt();
        let n = if nl > 0.0 {
            [ext.x / nl, ext.y / nl, ext.z / nl]
        } else {
            [0.0, 0.0, 1.0]
        };
        let world = |p: P, h: f64| -> [f64; 3] {
            let zz = z + h;
            [
                ax[0] * p[0] + ay[0] * p[1] + n[0] * zz,
                ax[1] * p[0] + ay[1] * p[1] + n[1] * zz,
                ax[2] * p[0] + ay[2] * p[1] + n[2] * zz,
            ]
        };
        let count = if closed { pts.len() } else { pts.len() - 1 };
        for i in 0..count {
            let (a, b) = (pts[i], pts[(i + 1) % pts.len()]);
            let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
            let len = dx.hypot(dy);
            if len < 1e-12 {
                continue;
            }
            // Per vertex widths apply to the original vertices, which are
            // all of them when there are no arcs.
            let (w0, w1) = match widths.get(i) {
                Some(w) => (w[0], w[1]),
                None => (constant, constant),
            };
            let (nx, ny) = (-dy / len, dx / len);
            let strip = [
                [a[0] + nx * w0 / 2.0, a[1] + ny * w0 / 2.0],
                [b[0] + nx * w1 / 2.0, b[1] + ny * w1 / 2.0],
                [b[0] - nx * w1 / 2.0, b[1] - ny * w1 / 2.0],
                [a[0] - nx * w0 / 2.0, a[1] - ny * w0 / 2.0],
            ];
            let has_strip = w0 > 0.0 || w1 > 0.0;
            if !self.shaded {
                // Plan: the strip, filled, in the polyline's plane.
                if has_strip {
                    let q: Vec<P> = strip
                        .iter()
                        .map(|&p| look.xf.apply(world(p, 0.0)[..2].try_into().unwrap()))
                        .collect();
                    self.push(Shape::Fill(q.clone()), &q, look);
                }
                continue;
            }
            let mut faces: Vec<Vec<[f64; 3]>> = Vec::new();
            if has_strip {
                faces.push(strip.iter().map(|&p| world(p, 0.0)).collect());
            }
            if thickness != 0.0 {
                if has_strip {
                    faces.push(strip.iter().map(|&p| world(p, thickness)).collect());
                    for k in 0..4 {
                        let (p, q) = (strip[k], strip[(k + 1) % 4]);
                        faces.push(vec![
                            world(p, 0.0),
                            world(q, 0.0),
                            world(q, thickness),
                            world(p, thickness),
                        ]);
                    }
                } else {
                    faces.push(vec![
                        world(a, 0.0),
                        world(b, 0.0),
                        world(b, thickness),
                        world(a, thickness),
                    ]);
                }
            }
            for f in faces {
                self.shade_polygon(&f, look);
            }
        }
    }

    /// An OLE frame's picture, at the frame's corners through the entity's
    /// transform. A frame that holds no decodable picture draws nothing.
    fn picture(&mut self, frame: &behin_dwg::objects::entities::Ole2Frame, look: &Look) {
        let Ok(Some(p)) = frame.picture() else {
            return;
        };
        let Some(raster) = crate::picture::decode(p.format, &p.bytes) else {
            return;
        };
        let corners = p.corners.map(|c| look.xf.apply([c.x, c.y]));
        if !corners.iter().flatten().all(|v| v.is_finite()) {
            self.degenerate += 1;
            return;
        }
        let bbox = corners.iter().fold(
            [
                f64::INFINITY,
                f64::INFINITY,
                f64::NEG_INFINITY,
                f64::NEG_INFINITY,
            ],
            |b, c| {
                [
                    b[0].min(c[0]),
                    b[1].min(c[1]),
                    b[2].max(c[0]),
                    b[3].max(c[1]),
                ]
            },
        );
        self.g.bounds = Some(match self.g.bounds {
            None => bbox,
            Some(b) => [
                b[0].min(bbox[0]),
                b[1].min(bbox[1]),
                b[2].max(bbox[2]),
                b[3].max(bbox[3]),
            ],
        });
        self.g.pictures.push(crate::picture::Picture {
            corners,
            layer: look.layer,
            entity: look.top,
            source: look.source,
            raster: Arc::new(raster),
            uv: crate::picture::FULL_UV,
        });
    }

    fn poly(&mut self, pts: Vec<P>, closed: bool, look: &Look) {
        if pts.is_empty() {
            return;
        }
        let pts: Vec<P> = pts.iter().map(|&p| look.xf.apply(p)).collect();
        self.push(
            Shape::Poly {
                pts: pts.clone(),
                closed,
            },
            &pts,
            look,
        );
    }

    fn push(&mut self, shape: Shape, pts: &[P], look: &Look) {
        self.push_xf(shape, pts, look, look.xf);
    }

    /// [`Builder::push`] for points made with `xf` (when that is not the
    /// look's own: a hatch maps its points itself).
    fn push_xf(&mut self, shape: Shape, pts: &[P], look: &Look, xf: &Affine) {
        let mut bb = [
            f64::INFINITY,
            f64::INFINITY,
            f64::NEG_INFINITY,
            f64::NEG_INFINITY,
        ];
        for p in pts {
            bb = [
                bb[0].min(p[0]),
                bb[1].min(p[1]),
                bb[2].max(p[0]),
                bb[3].max(p[1]),
            ];
        }
        self.push_bbox_xf(shape, bb, look, xf);
    }

    fn push_bbox(&mut self, shape: Shape, bbox: [f64; 4], look: &Look) {
        self.push_bbox_xf(shape, bbox, look, look.xf);
    }

    fn push_bbox_xf(&mut self, shape: Shape, bbox: [f64; 4], look: &Look, xf: &Affine) {
        if !bbox.iter().all(|v| v.is_finite()) {
            self.degenerate += 1;
            return;
        }
        self.g.bounds = Some(match self.g.bounds {
            None => bbox,
            Some(b) => [
                b[0].min(bbox[0]),
                b[1].min(bbox[1]),
                b[2].max(bbox[2]),
                b[3].max(bbox[3]),
            ],
        });
        self.g.prims.push(Prim {
            shape,
            layer: look.layer,
            color: look.color,
            entity: look.top,
            source: look.source,
            bbox,
            dashing: look.dashing.clone(),
            alpha: 255,
        });
        if let Some(r) = &mut self.rec {
            r.push(*xf);
        }
    }
}

/// A surface triangle in view coordinates: its corners, depths and the
/// lit colour. A pure function of the triangle and the view, so triangles
/// are projected in parallel.
fn project_tri(t: &WorldTri, w: &WorldScene, v: &Affine) -> ShadedTri {
    let q: [[f64; 3]; 3] = w.corners(t).map(|c| v.apply3(c));
    // The normal in view space (the linear part of the view).
    let n = t.normal().map(f64::from);
    let nv = [
        v.a * n[0] + v.c * n[1] + v.g * n[2],
        v.b * n[0] + v.d * n[1] + v.h * n[2],
        v.i * n[0] + v.j * n[1] + v.k * n[2],
    ];
    let l = (nv[0] * nv[0] + nv[1] * nv[1] + nv[2] * nv[2]).sqrt();
    let lambert = if l > 1e-12 {
        // Light from the upper left, in front.
        const L: [f64; 3] = [-0.37, 0.46, 0.81];
        ((nv[0] * L[0] + nv[1] * L[1] + nv[2] * L[2]) / l).abs()
    } else {
        0.6
    };
    let f = 0.30 + 0.70 * lambert;
    let ch = |sh: u32| (((t.argb >> sh) & 0xFF) as f64 * f).round().min(255.0) as u32;
    ShadedTri {
        depth: (q[0][2] + q[1][2] + q[2][2]) / 3.0,
        z: [q[0][2], q[1][2], q[2][2]],
        pts: [[q[0][0], q[0][1]], [q[1][0], q[1][1]], [q[2][0], q[2][1]]],
        rgb: (ch(16) << 16) | (ch(8) << 8) | ch(0),
        alpha: t.alpha(),
        layer: t.layer,
        top: w.top_of(t),
        source: w.source_of(t),
    }
}

/// The filled primitive of a projected surface triangle (`None` if its
/// corners are not finite).
fn fill_prim(t: &ShadedTri) -> Option<Prim> {
    let bbox = [
        t.pts[0][0].min(t.pts[1][0]).min(t.pts[2][0]),
        t.pts[0][1].min(t.pts[1][1]).min(t.pts[2][1]),
        t.pts[0][0].max(t.pts[1][0]).max(t.pts[2][0]),
        t.pts[0][1].max(t.pts[1][1]).max(t.pts[2][1]),
    ];
    if !bbox.iter().all(|v| v.is_finite()) {
        return None;
    }
    Some(Prim {
        shape: Shape::Fill(t.pts.to_vec()),
        layer: t.layer,
        color: t.rgb,
        entity: t.top,
        source: t.source,
        bbox,
        dashing: None,
        alpha: t.alpha,
    })
}

const TAU: f64 = std::f64::consts::TAU;

/// `Naskh_D.SHX` and `NASKHD` are the same font: letters and digits only,
/// without the extension.
fn norm_font_name(s: &str) -> String {
    let lower = s.to_ascii_lowercase();
    let stem = lower.strip_suffix(".shx").unwrap_or(&lower);
    stem.chars().filter(|c| c.is_alphanumeric()).collect()
}

/// The user's SHX folder and the folders in `DWGVIEW_SHX_PATH`.
fn default_shx_dirs() -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = Vec::new();
    if let Some(p) = std::env::var_os("DWGVIEW_SHX_PATH") {
        dirs.extend(std::env::split_paths(&p));
    }
    let data = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("APPDATA").map(PathBuf::from))
        .or_else(|| {
            std::env::var_os("HOME").map(|h| {
                let h = PathBuf::from(h);
                if cfg!(target_os = "macos") {
                    h.join("Library/Application Support")
                } else {
                    h.join(".local/share")
                }
            })
        });
    if let Some(d) = data {
        dirs.push(d.join("behin-dwg-view").join("shx"));
    }
    dirs
}

/// The `.shx` files found in the search folders: by exact name (lower case,
/// no extension) and by normalised name. Font packs hold different fonts
/// whose names normalise alike (`TRAFICB` and `TRAFIC_B`), so the exact name
/// is tried first. Within each map an earlier folder wins.
#[derive(Debug, Default)]
struct ShxIndex {
    exact: HashMap<String, PathBuf>,
    normalised: HashMap<String, PathBuf>,
}

impl ShxIndex {
    /// `name`: lower case, with or without the `.shx` extension.
    fn get(&self, name: &str) -> Option<&PathBuf> {
        let stem = name.strip_suffix(".shx").unwrap_or(name);
        self.exact
            .get(stem)
            .or_else(|| self.normalised.get(&norm_font_name(stem)))
    }
}

/// The cache key of a font name: exact lookups and normalised fallbacks
/// differ, so it keeps the exact stem.
fn font_key(lower: &str) -> String {
    lower.strip_suffix(".shx").unwrap_or(lower).to_string()
}

/// The `.shx` files under the folders (a few levels deep). Entries are taken
/// in name order, so which of two alike-named fonts wins does not depend on
/// the file system.
fn index_shx(dirs: &[(PathBuf, usize)]) -> ShxIndex {
    fn walk(dir: &Path, depth: usize, max_depth: usize, out: &mut ShxIndex, budget: &mut usize) {
        let mut entries: Vec<_> = match std::fs::read_dir(dir) {
            Ok(rd) => rd.flatten().take(*budget).collect(),
            // Most search folders (the drawing's `fonts`) do not exist.
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return,
            Err(e) => {
                eprintln!("SHX search: {}: {e}", dir.display());
                return;
            }
        };
        *budget -= entries.len();
        entries.sort_by_key(|e| e.file_name());
        for e in entries {
            let path = e.path();
            if e.file_type().is_ok_and(|t| t.is_dir()) {
                if depth < max_depth && *budget > 0 {
                    walk(&path, depth + 1, max_depth, out, budget);
                }
            } else if path
                .extension()
                .is_some_and(|x| x.eq_ignore_ascii_case("shx"))
                && let Some(stem) = path.file_stem().and_then(|s| s.to_str())
            {
                let lower = stem.to_ascii_lowercase();
                out.normalised
                    .entry(norm_font_name(&lower))
                    .or_insert_with(|| path.clone());
                out.exact.entry(lower).or_insert(path);
            }
        }
    }
    let mut out = ShxIndex::default();
    for (d, max_depth) in dirs {
        // Each folder has its own allowance of entries.
        let mut budget = 20_000;
        walk(d, 0, *max_depth, &mut out, &mut budget);
    }
    out
}

/// The shape number for a character. SHX fonts number shapes by 8-bit code
/// (Windows-1252, then Windows-1256 for the Arabic letters); unifonts by
/// Unicode.
/// Whether `xf` only moves, turns and scales the plane uniformly (no
/// mirror, no shear, no tilt of the third axis into it): text drawn through
/// it is the same text at another place, angle and size.
fn is_similarity(xf: &Affine) -> bool {
    let scale = xf.a.hypot(xf.b);
    let tol = 1e-9 * scale.max(1e-300);
    scale > 0.0
        && (xf.a - xf.d).abs() <= tol
        && (xf.b + xf.c).abs() <= tol
        && xf.g.abs() <= tol
        && xf.h.abs() <= tol
}

/// Whether the entity drawn through `xf` (its own transform, then `view`)
/// is only moved, turned about Z and scaled uniformly: [`is_similarity`] of
/// `view⁻¹ · xf`. A view that is not a pure rotation is not undone, and
/// `xf` itself must be a similarity.
fn entity_is_similarity(xf: &Affine, view: &Affine) -> bool {
    let (v, x) = (view.rows(), xf.rows());
    let orthonormal = (0..3).all(|r| {
        (0..3).all(|c| {
            let dot: f64 = (0..3).map(|k| v[r][k] * v[c][k]).sum();
            (dot - f64::from(u8::from(r == c))).abs() < 1e-9
        })
    });
    if !orthonormal {
        return is_similarity(xf);
    }
    // Vᵀ·X, the linear part (the inverse of a rotation is its transpose).
    let m = |r: usize, c: usize| (0..3).map(|k| v[k][r] * x[k][c]).sum::<f64>();
    let scale = m(0, 0).hypot(m(1, 0));
    let tol = 1e-9 * scale.max(1e-300);
    scale > 0.0
        && (m(0, 0) - m(1, 1)).abs() <= tol
        && (m(1, 0) + m(0, 1)).abs() <= tol
        && [m(0, 2), m(1, 2), m(2, 0), m(2, 1)]
            .iter()
            .all(|v| v.abs() <= tol)
}

fn inside_rect(p: P, r: [f64; 4]) -> bool {
    p[0] >= r[0] && p[0] <= r[2] && p[1] >= r[1] && p[1] <= r[3]
}

/// One family of pattern lines in drawing units. The offset is stored already
/// turned into the hatch's own frame (what AutoCAD writes for ANSI31 at 1:1 is
/// (-2.245, 2.245), not (0, 3.175)), so it is not rotated again by the line's
/// angle; the spacing between the lines is its component across them.
fn pattern_family(l: &ent::PatternLine, to_world: impl Fn(P) -> P) -> Option<HatchLines> {
    let (sa, ca) = l.angle.sin_cos();
    let o = [l.base.x, l.base.y];
    let at = |d: P| to_world([o[0] + d[0], o[1] + d[1]]);
    let w0 = at([0.0, 0.0]);
    let uw = at([ca, sa]);
    let sw = at([l.offset.x, l.offset.y]);
    let dir = [uw[0] - w0[0], uw[1] - w0[1]];
    let f = dir[0].hypot(dir[1]);
    let step = [sw[0] - w0[0], sw[1] - w0[1]];
    if !(f > 0.0 && f.is_finite() && step[0].hypot(step[1]) > 0.0) {
        return None;
    }
    Some(HatchLines {
        origin: w0,
        dir: [dir[0] / f, dir[1] / f],
        step,
        dashes: l.dashes.iter().map(|d| d * f).collect(),
    })
}

/// The segments of one family of hatch lines inside the hatch's polygons
/// (even-odd, islands removed)
/// (and inside `window`), each with its distance along its line from the
/// pattern's anchor (for the dash phase). `None` when more than `max_lines`
/// lines would be needed.
pub fn pattern_segments(
    h: &HatchData,
    fam: &HatchLines,
    window: [f64; 4],
    max_lines: usize,
) -> Option<Vec<([P; 2], f64)>> {
    let dir = fam.dir;
    let n = [-dir[1], dir[0]];
    let spacing = n[0] * fam.step[0] + n[1] * fam.step[1];
    if !(spacing.abs() > 1e-12 && spacing.is_finite()) {
        return Some(Vec::new());
    }
    let c0 = n[0] * fam.origin[0] + n[1] * fam.origin[1];
    let corners = [
        [window[0], window[1]],
        [window[2], window[1]],
        [window[2], window[3]],
        [window[0], window[3]],
    ];
    let (mut cmin, mut cmax) = (f64::MAX, f64::MIN);
    for c in corners {
        let v = n[0] * c[0] + n[1] * c[1];
        cmin = cmin.min(v);
        cmax = cmax.max(v);
    }
    let (ka, kb) = ((cmin - c0) / spacing, (cmax - c0) / spacing);
    let (klo, khi) = (ka.min(kb).floor(), ka.max(kb).ceil());
    if !(klo.is_finite() && khi.is_finite()) || khi - klo + 1.0 > max_lines as f64 {
        return None;
    }
    let mut out = Vec::new();
    let mut crossings: Vec<(f64, i32, usize)> = Vec::new();
    let eps = {
        let b = h.bounds().unwrap_or([0.0, 0.0, 1.0, 1.0]);
        ((b[2] - b[0]).max(b[3] - b[1])).max(1e-9) * 1e-6
    };
    let mut k = klo;
    while k <= khi {
        let c = c0 + k * spacing;
        let base = [
            fam.origin[0] + k * fam.step[0],
            fam.origin[1] + k * fam.step[1],
        ];
        let t_base = dir[0] * base[0] + dir[1] * base[1];
        for poly in &h.polys {
            // Crossings of the line with each ring, signed by the side the
            // edge goes to; inside is a non-zero winding, minus the islands.
            let mut spans: Vec<(End, End)> = Vec::new();
            let mut cut: Vec<(End, End)> = Vec::new();
            for (ri, ring) in std::iter::once(&poly.outer)
                .chain(poly.holes.iter())
                .enumerate()
            {
                crossings.clear();
                for [a, b] in ring_edges(ring) {
                    let da = n[0] * a[0] + n[1] * a[1] - c;
                    let db = n[0] * b[0] + n[1] * b[1] - c;
                    if (da >= 0.0) != (db >= 0.0) {
                        let f = da / (da - db);
                        let ix = [a[0] + (b[0] - a[0]) * f, a[1] + (b[1] - a[1]) * f];
                        let d = if db > da { 1 } else { -1 };
                        crossings.push((dir[0] * ix[0] + dir[1] * ix[1], d, 0));
                    }
                }
                let ring_spans = parity_spans(&mut crossings, eps);
                if ri == 0 {
                    spans = ring_spans;
                } else {
                    cut.extend(ring_spans);
                }
            }
            let spans = subtract_spans(spans, &cut);
            for ((t0, _), (t1, _)) in spans {
                let (u0, u1) = (t0 - t_base, t1 - t_base);
                let a = [base[0] + dir[0] * u0, base[1] + dir[1] * u0];
                let b = [base[0] + dir[0] * u1, base[1] + dir[1] * u1];
                if let Some((ca, cb)) = clip_segment(a, b, window) {
                    let moved = (ca[0] - a[0]) * dir[0] + (ca[1] - a[1]) * dir[1];
                    out.push(([ca, cb], u0 + moved));
                }
            }
        }
        k += 1.0;
    }
    Some(out)
}

/// Liang–Barsky: the part of segment `a`–`b` inside `r`.
fn clip_segment(a: P, b: P, r: [f64; 4]) -> Option<(P, P)> {
    let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
    let (mut t0, mut t1) = (0.0f64, 1.0f64);
    for (p, q) in [
        (-dx, a[0] - r[0]),
        (dx, r[2] - a[0]),
        (-dy, a[1] - r[1]),
        (dy, r[3] - a[1]),
    ] {
        if p == 0.0 {
            if q < 0.0 {
                return None;
            }
        } else {
            let t = q / p;
            if p < 0.0 {
                if t > t1 {
                    return None;
                }
                t0 = t0.max(t);
            } else {
                if t < t0 {
                    return None;
                }
                t1 = t1.min(t);
            }
        }
    }
    Some((
        [a[0] + t0 * dx, a[1] + t0 * dy],
        [a[0] + t1 * dx, a[1] + t1 * dy],
    ))
}

/// The runs of a polyline that lie inside `r`.
fn clip_polyline(pts: &[P], closed: bool, r: [f64; 4]) -> Vec<Vec<P>> {
    let mut runs: Vec<Vec<P>> = Vec::new();
    let n = pts.len();
    let segs = if closed && n > 2 {
        n
    } else {
        n.saturating_sub(1)
    };
    let mut cur: Vec<P> = Vec::new();
    for i in 0..segs {
        let (a, b) = (pts[i], pts[(i + 1) % n]);
        match clip_segment(a, b, r) {
            Some((c, d)) => {
                // Continue the run if this segment starts where it left off.
                if cur.last().is_none_or(|l| *l != c) {
                    if cur.len() >= 2 {
                        runs.push(std::mem::take(&mut cur));
                    }
                    cur.clear();
                    cur.push(c);
                }
                cur.push(d);
            }
            None => {
                if cur.len() >= 2 {
                    runs.push(std::mem::take(&mut cur));
                }
                cur.clear();
            }
        }
    }
    if cur.len() >= 2 {
        runs.push(cur);
    }
    runs
}

/// Sutherland–Hodgman against an axis-aligned rectangle.
fn clip_polygon(pts: &[P], r: [f64; 4]) -> Vec<P> {
    let mut out = pts.to_vec();
    // (inside test, intersection) for each of the four edges.
    type Edge = (fn(P, [f64; 4]) -> bool, usize, f64);
    let edges: [Edge; 4] = [
        (|p, r| p[0] >= r[0], 0, r[0]),
        (|p, r| p[0] <= r[2], 0, r[2]),
        (|p, r| p[1] >= r[1], 1, r[1]),
        (|p, r| p[1] <= r[3], 1, r[3]),
    ];
    for (inside, axis, at) in edges {
        let input = std::mem::take(&mut out);
        let n = input.len();
        for i in 0..n {
            let (a, b) = (input[i], input[(i + 1) % n]);
            let (ia, ib) = (inside(a, r), inside(b, r));
            if ia != ib {
                let t = (at - a[axis]) / (b[axis] - a[axis]);
                let mut x = [a[0] + t * (b[0] - a[0]), a[1] + t * (b[1] - a[1])];
                x[axis] = at;
                out.push(x);
            }
            if ib {
                out.push(b);
            }
        }
        if out.is_empty() {
            break;
        }
    }
    out
}

/// The points of an ellipse (or elliptical arc) in plan, and whether it is
/// closed. The center and major axis are in WCS; the minor axis is
/// `ratio * (extrusion x major)`, so an ellipse whose extrusion points down
/// (mirrored geometry) is traced the other way round, not mirrored.
fn ellipse_points(
    center: Point3,
    major: Point3,
    extrusion: Point3,
    ratio: f64,
    start: f64,
    end: f64,
) -> (Vec<P>, bool) {
    let len =
        (extrusion.x * extrusion.x + extrusion.y * extrusion.y + extrusion.z * extrusion.z).sqrt();
    let (nx, ny, nz) = if len > 0.0 {
        (extrusion.x / len, extrusion.y / len, extrusion.z / len)
    } else {
        (0.0, 0.0, 1.0)
    };
    let minor = [
        ratio * (ny * major.z - nz * major.y),
        ratio * (nz * major.x - nx * major.z),
    ];
    let (t0, mut t1) = (start, end);
    if t1 <= t0 {
        t1 += TAU;
    }
    let full = (t1 - t0 - TAU).abs() < 1e-9;
    let steps = steps_for(t1 - t0);
    let pts = (0..=steps)
        .map(|i| {
            let t = t0 + (t1 - t0) * i as f64 / steps as f64;
            let (s, c) = t.sin_cos();
            [
                center.x + major.x * c + minor[0] * s,
                center.y + major.y * c + minor[1] * s,
            ]
        })
        .collect();
    (pts, full)
}

fn xy(p: Point3) -> P {
    [p.x, p.y]
}

pub(crate) fn is_z_axis(e: Point3) -> bool {
    e.x.abs() < 1e-9 && e.y.abs() < 1e-9 && (e.z - 1.0).abs() < 1e-9
}

/// The OCS X and Y axes for an extrusion direction (arbitrary axis algorithm).
/// The LINEs that lie along an edge of a MESH in the same block (both ends
/// on the two ends of one mesh edge). Block by block: the mesh and the lines
/// share the block's coordinates.
fn mesh_duplicate_lines(drawing: &Drawing, by_owner: &HashMap<u64, Vec<usize>>) -> HashSet<u64> {
    let ctx = behin_dwg::bits::Ctx::new(drawing.version);
    let mut out = HashSet::new();
    for members in by_owner.values() {
        let mut lines = Vec::new();
        let mut meshes = Vec::new();
        for &i in members {
            let o = &drawing.objects[i];
            match &o.data {
                ObjectData::Line(l) => lines.push((
                    o.handle.value,
                    [l.start.x, l.start.y, l.start.z],
                    [l.end.x, l.end.y, l.end.z],
                )),
                ObjectData::Unknown if o.type_name == "MESH" => {
                    if let Some(m) = ent::Mesh::from_rest(&o.rest, ctx) {
                        meshes.push(MeshEdges::new(&m));
                    }
                }
                _ => {}
            }
        }
        if meshes.is_empty() {
            continue;
        }
        out.extend(
            lines
                .into_iter()
                .filter(|(_, a, b)| meshes.iter().any(|m| m.spans(*a, *b)))
                .map(|(h, _, _)| h),
        );
    }
    out
}

/// A mesh's vertices and edges, for finding the lines that lie along them.
struct MeshEdges {
    tol: f64,
    verts: Vec<[f64; 3]>,
    edges: HashSet<(u32, u32)>,
    /// Vertex indices by grid cell (cell size `tol`).
    grid: HashMap<[i64; 3], Vec<u32>>,
}

impl MeshEdges {
    /// The tolerance is 1% of the mesh's bounding-box diagonal: the mesh's
    /// vertices are single precision, so a line's ends are not exact.
    fn new(m: &ent::Mesh) -> Self {
        let verts: Vec<[f64; 3]> = m.vertices.iter().map(|p| [p.x, p.y, p.z]).collect();
        let mut lo = [f64::MAX; 3];
        let mut hi = [f64::MIN; 3];
        for v in &verts {
            for k in 0..3 {
                lo[k] = lo[k].min(v[k]);
                hi[k] = hi[k].max(v[k]);
            }
        }
        let diag = if verts.is_empty() {
            0.0
        } else {
            (0..3).map(|k| (hi[k] - lo[k]).powi(2)).sum::<f64>().sqrt()
        };
        let tol = 0.01 * diag;
        let mut grid: HashMap<[i64; 3], Vec<u32>> = HashMap::new();
        if tol.is_finite() && tol > 0.0 {
            for (i, v) in verts.iter().enumerate() {
                grid.entry(grid_cell(*v, tol)).or_default().push(i as u32);
            }
        }
        let edges = m
            .edges
            .iter()
            .map(|e| (e[0].min(e[1]), e[0].max(e[1])))
            .collect();
        MeshEdges {
            tol,
            verts,
            edges,
            grid,
        }
    }

    /// The vertices within `tol` of `p`.
    fn near(&self, p: [f64; 3]) -> Vec<u32> {
        let c = grid_cell(p, self.tol);
        let mut out = Vec::new();
        for dx in -1..=1 {
            for dy in -1..=1 {
                for dz in -1..=1 {
                    let cell = [c[0] + dx, c[1] + dy, c[2] + dz];
                    for &i in self.grid.get(&cell).into_iter().flatten() {
                        let v = self.verts[i as usize];
                        let d = (0..3).map(|k| (v[k] - p[k]).powi(2)).sum::<f64>().sqrt();
                        if d <= self.tol {
                            out.push(i);
                        }
                    }
                }
            }
        }
        out
    }

    /// Whether the segment `a`-`b` runs along one of the mesh's edges.
    fn spans(&self, a: [f64; 3], b: [f64; 3]) -> bool {
        if self.grid.is_empty() {
            return false;
        }
        let ia = self.near(a);
        if ia.is_empty() {
            return false;
        }
        let ib = self.near(b);
        ia.iter().any(|&i| {
            ib.iter()
                .any(|&j| self.edges.contains(&(i.min(j), i.max(j))))
        })
    }
}

/// The grid cell of `p` for cells of size `tol`.
fn grid_cell(p: [f64; 3], tol: f64) -> [i64; 3] {
    std::array::from_fn(|k| (p[k] / tol).floor() as i64)
}

pub(crate) fn ocs_axes(e: Point3) -> ([f64; 3], [f64; 3]) {
    let n = (e.x * e.x + e.y * e.y + e.z * e.z).sqrt();
    let (nx, ny, nz) = if n > 0.0 {
        (e.x / n, e.y / n, e.z / n)
    } else {
        (0.0, 0.0, 1.0)
    };
    let ax = if nx.abs() < 1.0 / 64.0 && ny.abs() < 1.0 / 64.0 {
        norm3([nz, 0.0, -nx]) // (0,1,0) × N
    } else {
        norm3([-ny, nx, 0.0]) // (0,0,1) × N
    };
    let ay = norm3([
        ny * ax[2] - nz * ax[1],
        nz * ax[0] - nx * ax[2],
        nx * ax[1] - ny * ax[0],
    ]);
    (ax, ay)
}

fn norm3(v: [f64; 3]) -> [f64; 3] {
    let n = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    if n > 0.0 {
        [v[0] / n, v[1] / n, v[2] / n]
    } else {
        v
    }
}

/// Segments for a sweep: about one per 3.5°, at least 4.
fn steps_for(sweep: f64) -> usize {
    ((sweep.abs() / TAU * 100.0).ceil() as usize).clamp(4, 400)
}

fn arc_points(c: P, r: f64, a0: f64, a1: f64, _scale: f64) -> Vec<P> {
    let mut a1 = a1;
    if a1 <= a0 {
        a1 += TAU;
    }
    let n = steps_for(a1 - a0);
    (0..=n)
        .map(|i| {
            let t = a0 + (a1 - a0) * i as f64 / n as f64;
            [c[0] + r * t.cos(), c[1] + r * t.sin()]
        })
        .collect()
}

/// Expand polyline bulges into arc points. `bulges[i]` belongs to the
/// segment from point `i` to `i + 1` (and the closing segment for the last).
pub fn bulged(pts: &[P], bulges: &[f64], closed: bool) -> Vec<P> {
    let n = pts.len();
    let mut out = Vec::with_capacity(n);
    for i in 0..n {
        out.push(pts[i]);
        let b = bulges.get(i).copied().unwrap_or(0.0);
        let last = i + 1 == n;
        if b == 0.0 || (last && !closed) || !b.is_finite() {
            continue;
        }
        let (p0, p1) = (pts[i], pts[(i + 1) % n]);
        let chord = [p1[0] - p0[0], p1[1] - p0[1]];
        let len = (chord[0] * chord[0] + chord[1] * chord[1]).sqrt();
        if len == 0.0 {
            continue;
        }
        let theta = 4.0 * b.atan(); // included angle, signed (ccw positive)
        let r = len / (2.0 * (theta / 2.0).sin().abs());
        // The centre sits on the chord's perpendicular bisector.
        let mid = [(p0[0] + p1[0]) / 2.0, (p0[1] + p1[1]) / 2.0];
        let d = r * (theta / 2.0).cos();
        let perp = [-chord[1] / len, chord[0] / len];
        let sign = if b > 0.0 { 1.0 } else { -1.0 };
        let c = [mid[0] + sign * d * perp[0], mid[1] + sign * d * perp[1]];
        let a0 = (p0[1] - c[1]).atan2(p0[0] - c[0]);
        let steps = steps_for(theta);
        for k in 1..steps {
            let t = a0 + theta * k as f64 / steps as f64;
            out.push([c[0] + r * t.cos(), c[1] + r * t.sin()]);
        }
    }
    out
}

/// Join boundary pieces end to end into loops. Pieces may be stored in any
/// order and direction, and a boundary may touch itself at a vertex, so the
/// pieces are walked as the edges of a graph, each exactly once (an Eulerian
/// circuit): choosing greedily at such a vertex would close a small loop early
/// and tear the boundary apart.
fn chain_segments(mut pieces: Vec<Vec<P>>) -> Vec<Vec<P>> {
    pieces.retain(|p| p.len() >= 2);
    if pieces.is_empty() {
        return Vec::new();
    }
    let (mut lo, mut hi) = ([f64::MAX; 2], [f64::MIN; 2]);
    for p in pieces.iter().flatten() {
        for k in 0..2 {
            lo[k] = lo[k].min(p[k]);
            hi[k] = hi[k].max(p[k]);
        }
    }
    // The same closing tolerance as `path_rings`: arcs written by AutoCAD
    // can miss each other's ends by 1e-7 of the drawing.
    let eps = ((hi[0] - lo[0]).max(hi[1] - lo[1]).max(1.0)) * 1e-6;
    // Endpoints within `eps` are one node. Rounding alone would put two such
    // points in neighbouring cells when they straddle a cell border, so the
    // neighbours are looked at too.
    let mut node_of: HashMap<(i64, i64), usize> = HashMap::new();
    let mut node_at: Vec<P> = Vec::new();
    let mut key = |p: P| -> usize {
        let k = ((p[0] / eps).round() as i64, (p[1] / eps).round() as i64);
        for dx in -1..=1 {
            for dy in -1..=1 {
                if let Some(&n) = node_of.get(&(k.0 + dx, k.1 + dy)) {
                    let q = node_at[n];
                    if (p[0] - q[0]).abs() <= eps && (p[1] - q[1]).abs() <= eps {
                        return n;
                    }
                }
            }
        }
        let next = node_at.len();
        node_at.push(p);
        node_of.insert(k, next);
        next
    };
    let ends: Vec<(usize, usize)> = pieces
        .iter()
        .map(|p| (key(p[0]), key(p[p.len() - 1])))
        .collect();
    let nodes = node_at.len();
    let mut adj: Vec<Vec<usize>> = vec![Vec::new(); nodes];
    for (e, &(a, b)) in ends.iter().enumerate() {
        adj[a].push(e);
        if a != b {
            adj[b].push(e);
        }
    }
    // Components of the graph; an odd-degree node anywhere in one means its
    // pieces do not close up (dangling ends, overlaps), and walking them
    // would join unconnected ends: they stay separate.
    let mut comp: Vec<usize> = (0..nodes).collect();
    fn find(c: &mut [usize], mut x: usize) -> usize {
        while c[x] != x {
            c[x] = c[c[x]];
            x = c[x];
        }
        x
    }
    let mut degree = vec![0usize; nodes];
    for &(a, b) in &ends {
        degree[a] += 1;
        degree[b] += 1;
        let (ra, rb) = (find(&mut comp, a), find(&mut comp, b));
        comp[ra] = rb;
    }
    let mut odd = vec![false; nodes];
    for (n, d) in degree.iter().enumerate() {
        if !d.is_multiple_of(2) {
            let r = find(&mut comp, n);
            odd[r] = true;
        }
    }
    let mut used = vec![false; pieces.len()];
    let mut loops = Vec::new();
    for first in 0..pieces.len() {
        if used[first] {
            continue;
        }
        let root = find(&mut comp, ends[first].0);
        if odd[root] {
            used[first] = true;
            loops.push(pieces[first].clone());
            continue;
        }
        // Start where an odd-degree node makes a trail begin, else anywhere.
        let start = ends[first].0;
        // Hierholzer: (node, the edge used to arrive, and whether it was
        // walked from its first end to its last).
        let mut stack: Vec<(usize, Option<(usize, bool)>)> = vec![(start, None)];
        let mut walk: Vec<(usize, bool)> = Vec::new();
        while let Some(&(v, via)) = stack.last() {
            let next = adj[v].iter().copied().find(|&e| !used[e]);
            match next {
                Some(e) => {
                    used[e] = true;
                    let forward = ends[e].0 == v;
                    let w = if forward { ends[e].1 } else { ends[e].0 };
                    stack.push((w, Some((e, forward))));
                }
                None => {
                    stack.pop();
                    if let Some(step) = via {
                        walk.push(step);
                    }
                }
            }
        }
        walk.reverse();
        let mut pts: Vec<P> = Vec::new();
        for (e, forward) in walk {
            let piece = &pieces[e];
            let it: Box<dyn Iterator<Item = &P>> = if forward {
                Box::new(piece.iter())
            } else {
                Box::new(piece.iter().rev())
            };
            // Consecutive pieces share their joint.
            pts.extend(it.skip(usize::from(!pts.is_empty())));
        }
        if pts.len() >= 2 {
            loops.push(pts);
        }
    }
    loops
}

/// The edges of a ring: consecutive points, plus the closing edge for a
/// closed ring (not for a soup, whose pieces are separated by NaN points).
pub fn ring_edges(r: &[P]) -> Vec<[P; 2]> {
    let nan = |p: &P| p[0].is_nan() || p[1].is_nan();
    let soup = r.iter().any(nan);
    let mut out = Vec::with_capacity(r.len());
    for w in r.windows(2) {
        if !nan(&w[0]) && !nan(&w[1]) {
            out.push([w[0], w[1]]);
        }
    }
    if !soup && r.len() > 2 {
        out.push([r[r.len() - 1], r[0]]);
    }
    out
}

/// Even-odd point-in-ring test over a ring's edges.
fn inside_ring(p: P, r: &[P]) -> bool {
    let mut c = false;
    for [a, b] in ring_edges(r) {
        if (a[1] > p[1]) != (b[1] > p[1])
            && p[0] < (b[0] - a[0]) * (p[1] - a[1]) / (b[1] - a[1]) + a[0]
        {
            c = !c;
        }
    }
    c
}

/// A span's end: its position along the scan, and the edge that makes it.
type End = (f64, usize);

/// The spans between pairs of crossings (even-odd). `crossings` are
/// `(position, direction, edge)`. Two crossings at the same place and in the
/// same direction are an edge that overlaps its neighbour (boundary pieces
/// that run into each other): they are one boundary, not two that cancel. A
/// slit, an edge walked out and back, is two crossings in opposite
/// directions, and does cancel. Crossings at one place are taken together,
/// by their net direction, so an edge walked out and back several times over
/// gives the same answer whatever order rounding puts them in.
fn parity_spans(crossings: &mut [(f64, i32, usize)], eps: f64) -> Vec<(End, End)> {
    crossings.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
    let mut kept: Vec<(f64, i32, usize)> = Vec::with_capacity(crossings.len());
    for group in crossings.chunk_by(|a, b| b.0 - a.0 <= eps) {
        let net: i32 = group.iter().map(|c| c.1).sum();
        if let Some(&c) = group.iter().find(|c| c.1 == net.signum()) {
            kept.push(c);
        }
    }
    kept.as_chunks::<2>()
        .0
        .iter()
        .filter(|p| p[1].0 > p[0].0)
        .map(|p| ((p[0].0, p[0].2), (p[1].0, p[1].2)))
        .collect()
}

/// `a` with the spans of `cut` removed. The new ends are the cutting spans'
/// own ends, so they follow the cutting edges.
fn subtract_spans(a: Vec<(End, End)>, cut: &[(End, End)]) -> Vec<(End, End)> {
    let mut cur = a;
    for &(hs, he) in cut {
        let mut next = Vec::with_capacity(cur.len() + 1);
        for (s, e) in cur {
            if he.0 <= s.0 || hs.0 >= e.0 {
                next.push((s, e));
                continue;
            }
            if hs.0 > s.0 {
                next.push((s, hs));
            }
            if he.0 < e.0 {
                next.push((he, e));
            }
        }
        cur = next;
    }
    cur
}

/// Above this many ring edges a polygon is triangulated with earcut instead
/// (the slab fill is quadratic in the edge count).
const SLAB_FILL_MAX_EDGES: usize = 4000;
/// Soups cannot go to earcut, so they get a larger allowance.
const SLAB_FILL_MAX_SOUP_EDGES: usize = 40_000;

/// Fill a polygon (ring 0, the outer boundary, minus the other rings, its
/// islands) as trapezoids between consecutive vertex heights, by the even-odd
/// rule over the ring's edges, so a boundary that touches itself, has slits,
/// or has overlapping pieces is filled as intended.
fn slab_fill(rings: &[&Vec<P>], out: &mut Vec<[P; 3]>) {
    slab_fill_with(rings, out, false)
}

/// [`slab_fill`]; with `xor` every ring is an equal part of the boundary
/// (a point is filled when an odd number of rings contain it) instead of
/// ring 0 minus the others.
fn slab_fill_with(rings: &[&Vec<P>], out: &mut Vec<[P; 3]>, xor: bool) {
    // Edges as (x_low, y_low, x_high, y_high, direction), per ring.
    let mut edges: Vec<[f64; 5]> = Vec::new();
    let mut ring_of: Vec<usize> = Vec::new();
    for (ri, r) in rings.iter().enumerate() {
        for [a, b] in ring_edges(r) {
            if a[1] == b[1] || !(a[0].is_finite() && a[1].is_finite() && b[0].is_finite()) {
                continue;
            }
            edges.push(if a[1] < b[1] {
                [a[0], a[1], b[0], b[1], 1.0]
            } else {
                [b[0], b[1], a[0], a[1], -1.0]
            });
            ring_of.push(ri);
        }
    }
    if edges.len() < 2 {
        return;
    }
    let mut ys: Vec<f64> = edges.iter().flat_map(|e| [e[1], e[3]]).collect();
    ys.sort_by(|a, b| a.total_cmp(b));
    ys.dedup();
    let at = |e: &[f64; 5], y: f64| e[0] + (e[2] - e[0]) * (y - e[1]) / (e[3] - e[1]);
    // Crossings closer than this are the same place.
    let (mut lo, mut hi) = ([f64::MAX; 2], [f64::MIN; 2]);
    for e in &edges {
        for (x, y) in [(e[0], e[1]), (e[2], e[3])] {
            lo = [lo[0].min(x), lo[1].min(y)];
            hi = [hi[0].max(x), hi[1].max(y)];
        }
    }
    let eps = ((hi[0] - lo[0]).max(hi[1] - lo[1])).max(1e-9) * 1e-6;
    let mut per_ring: Vec<Vec<(f64, i32, usize)>> = vec![Vec::new(); rings.len()];
    // The edges that cross each slab, found by a sweep up the slabs (the
    // edges by their lower end): a slab only looks at the edges it crosses.
    let mut by_low: Vec<usize> = (0..edges.len()).collect();
    by_low.sort_by(|&a, &b| edges[a][1].total_cmp(&edges[b][1]));
    let mut entered = 0;
    let mut active: Vec<usize> = Vec::new();
    for w in ys.windows(2) {
        let (ya, yb) = (w[0], w[1]);
        let ym = (ya + yb) / 2.0;
        if yb.is_nan() || ya.is_nan() || ym <= ya || ym >= yb {
            continue;
        }
        while entered < by_low.len() && edges[by_low[entered]][1] <= ym {
            active.push(by_low[entered]);
            entered += 1;
        }
        active.retain(|&i| ym < edges[i][3]);
        // In edge order, as before: the spans' order must not depend on the sweep.
        active.sort_unstable();
        for c in per_ring.iter_mut() {
            c.clear();
        }
        for &i in &active {
            let e = &edges[i];
            per_ring[ring_of[i]].push((at(e, ym), e[4] as i32, i));
        }
        let mut spans = parity_spans(&mut per_ring[0], eps);
        for hole in per_ring.iter_mut().skip(1) {
            let cut = parity_spans(hole, eps);
            if xor {
                let only_new = subtract_spans(cut.clone(), &spans);
                spans = subtract_spans(spans, &cut);
                spans.extend(only_new);
                spans.sort_by(|a, b| a.0.0.total_cmp(&b.0.0));
            } else {
                spans = subtract_spans(spans, &cut);
            }
        }
        for ((_, e1), (_, e2)) in spans {
            let (e1, e2) = (&edges[e1], &edges[e2]);
            let (a0, b0) = ([at(e1, ya), ya], [at(e2, ya), ya]);
            let (a1, b1) = ([at(e1, yb), yb], [at(e2, yb), yb]);
            out.push([a0, b0, b1]);
            out.push([a0, b1, a1]);
        }
    }
}

/// Triangulate a polygon with holes by ear clipping.
fn earcut_fill(poly: &HatchPoly, out: &mut Vec<[P; 3]>) {
    let mut verts: Vec<P> = poly.outer.clone();
    let mut holes: Vec<usize> = Vec::new();
    for h in &poly.holes {
        holes.push(verts.len());
        verts.extend(h.iter().copied());
    }
    if verts.len() < 3 || verts.len() > 200_000 {
        return;
    }
    let data: Vec<f64> = verts.iter().flat_map(|v| [v[0], v[1]]).collect();
    if let Ok(idx) = earcutr::earcut(&data, &holes, 2) {
        for t in idx.as_chunks::<3>().0 {
            out.push([verts[t[0]], verts[t[1]], verts[t[2]]]);
        }
    }
}

/// The rings of one edge-defined boundary path: closed loops when its
/// segments chain into them, otherwise all of its edges as one soup ring (the
/// edges, not any order of them, define the region).
fn path_rings(pieces: Vec<Vec<P>>) -> Vec<Vec<P>> {
    let chains = chain_segments(pieces);
    let (mut lo, mut hi) = ([f64::MAX; 2], [f64::MIN; 2]);
    for p in chains.iter().flatten() {
        for k in 0..2 {
            lo[k] = lo[k].min(p[k]);
            hi[k] = hi[k].max(p[k]);
        }
    }
    let tol = ((hi[0] - lo[0]).max(hi[1] - lo[1]).max(1.0)) * 1e-6;
    let closed = |c: &Vec<P>| {
        c.len() >= 3
            && (c[0][0] - c[c.len() - 1][0]).abs() <= tol
            && (c[0][1] - c[c.len() - 1][1]).abs() <= tol
    };
    if chains.iter().all(closed) {
        return chains;
    }
    let mut soup: Vec<P> = Vec::new();
    for c in chains {
        if !soup.is_empty() {
            soup.push([f64::NAN, f64::NAN]);
        }
        soup.extend(c);
    }
    vec![soup]
}

/// The regions a hatch fills: loops nested at even depth are outer
/// boundaries, those inside them (odd depth) are islands. Style 0 (normal)
/// fills every even depth, 1 (outer) only the outermost with its islands,
/// 2 (ignore) the outermost, islands ignored.
fn hatch_regions(loops: Vec<Vec<P>>, style: i16) -> Vec<HatchPoly> {
    let n = loops.len();
    if n > 400 {
        // Too many loops for pairwise nesting: treat each as its own region.
        return loops
            .into_iter()
            .map(|outer| HatchPoly {
                outer,
                holes: Vec::new(),
            })
            .collect();
    }
    // Nesting only needs an order by size. It must not change when the view
    // turns, so it is the ring's own area (a box in view coordinates grows
    // as a thin diagonal ring is rotated, and can pass the ring around it);
    // a soup, which has no such area, uses its box.
    let area = |l: &[P]| -> f64 {
        if l.iter().all(|p| p[0].is_finite() && p[1].is_finite()) && l.len() >= 3 {
            let mut a = 0.0;
            for k in 0..l.len() {
                let (p, q) = (l[k], l[(k + 1) % l.len()]);
                a += p[0] * q[1] - q[0] * p[1];
            }
            return (a / 2.0).abs();
        }
        let (mut lo, mut hi) = ([f64::MAX; 2], [f64::MIN; 2]);
        for p in l.iter().filter(|p| p[0].is_finite() && p[1].is_finite()) {
            for k in 0..2 {
                lo[k] = lo[k].min(p[k]);
                hi[k] = hi[k].max(p[k]);
            }
        }
        ((hi[0] - lo[0]) * (hi[1] - lo[1])).max(0.0)
    };
    let areas: Vec<f64> = loops.iter().map(|l| area(l)).collect();
    // depth[i], and the smallest loop that contains i (its parent).
    let mut depth = vec![0usize; n];
    let mut parent: Vec<Option<usize>> = vec![None; n];
    for i in 0..n {
        for j in 0..n {
            if i != j && areas[j] > areas[i] && mostly_inside(&loops[i], &loops[j]) {
                depth[i] += 1;
                if parent[i].is_none_or(|p| areas[j] < areas[p]) {
                    parent[i] = Some(j);
                }
            }
        }
    }
    let mut polys = Vec::new();
    for i in 0..n {
        let outer_depth = depth[i].is_multiple_of(2);
        let keep = match style {
            0 => outer_depth,
            _ => depth[i] == 0,
        };
        if !keep {
            continue;
        }
        let holes = if style == 2 {
            Vec::new()
        } else {
            (0..n)
                .filter(|&j| parent[j] == Some(i) && !depth[j].is_multiple_of(2))
                .map(|j| loops[j].clone())
                .collect()
        };
        polys.push(HatchPoly {
            outer: loops[i].clone(),
            holes,
        });
    }
    polys
}

/// Whether ring `a` lies inside ring `b`: most of `a`'s points are. One
/// point is not enough: loops that share an edge or a corner have points on
/// each other's boundary, where inside and outside cannot be told apart.
fn mostly_inside(a: &[P], b: &[P]) -> bool {
    let pts: Vec<P> = a
        .iter()
        .copied()
        .filter(|p| p[0].is_finite() && p[1].is_finite())
        .collect();
    if pts.is_empty() {
        return false;
    }
    let step = pts.len().div_ceil(64);
    let sample: Vec<P> = pts.iter().step_by(step).copied().collect();
    let inside = sample.iter().filter(|&&p| inside_ring(p, b)).count();
    inside * 2 > sample.len()
}

/// How far a hatch's spline edge may stray from its sampled curve, as a
/// fraction of the boundary path's size: under a pixel unless zoomed in
/// thousands of times on the hatch.
const HATCH_SPLINE_TOL: f64 = 1e-4;

/// Every `m`-th point of an evenly sampled curve, for the largest `m` that
/// divides the samples and keeps the points left out within `tol` of the
/// chords. The ends stay, and a curve and its reverse keep the same points,
/// so edges that overlap in the boundary still cross pattern lines at the
/// same places.
fn thin_samples(pts: &[P], tol: f64) -> Vec<P> {
    let segs = pts.len().saturating_sub(1);
    let fits = |m: usize| {
        pts.windows(m + 1).step_by(m).all(|w| {
            let (p, q) = (w[0], w[m]);
            let (dx, dy) = (q[0] - p[0], q[1] - p[1]);
            let len = dx.hypot(dy);
            w[1..m].iter().all(|r| {
                let d = if len > 1e-300 {
                    ((r[0] - p[0]) * dy - (r[1] - p[1]) * dx).abs() / len
                } else {
                    (r[0] - p[0]).hypot(r[1] - p[1])
                };
                d <= tol
            })
        })
    };
    let Some(m) = (2..=segs / 2)
        .rev()
        .find(|&m| segs.is_multiple_of(m) && fits(m))
    else {
        return pts.to_vec();
    };
    pts.iter().step_by(m).copied().collect()
}

fn hatch_segment(seg: &ent::Segment, out: &mut Vec<P>) {
    use ent::Segment::*;
    match seg {
        Line { start, end } => {
            out.push([start.x, start.y]);
            out.push([end.x, end.y]);
        }
        Arc {
            center,
            radius,
            start_angle,
            end_angle,
            ccw,
        } => {
            // A clockwise edge stores its angles mirrored: the point at the
            // file's angle `a` is at `-a`. Its sweep is then the ccw range
            // from `-end` to `-start`, walked backwards.
            let (a0, a1) = if *ccw {
                (*start_angle, *end_angle)
            } else {
                (-*end_angle, -*start_angle)
            };
            let mut pts = arc_points([center.x, center.y], *radius, a0, a1, 1.0);
            if !ccw {
                pts.reverse();
            }
            out.extend(pts);
        }
        Ellipse {
            center,
            major_end,
            ratio,
            start_angle,
            end_angle,
            ccw,
        } => {
            let m = [major_end.x, major_end.y];
            let n = [-m[1] * ratio, m[0] * ratio];
            // Mirrored angles for a clockwise edge, as for arcs.
            let (a0, mut a1) = if *ccw {
                (*start_angle, *end_angle)
            } else {
                (-*end_angle, -*start_angle)
            };
            if a1 <= a0 {
                a1 += TAU;
            }
            let steps = steps_for(a1 - a0);
            let mut pts: Vec<P> = (0..=steps)
                .map(|i| {
                    let t = a0 + (a1 - a0) * i as f64 / steps as f64;
                    let (s, c) = t.sin_cos();
                    [
                        center.x + m[0] * c + n[0] * s,
                        center.y + m[1] * c + n[1] * s,
                    ]
                })
                .collect();
            if !ccw {
                pts.reverse();
            }
            out.extend(pts);
        }
        Spline {
            control_points,
            fit_points,
            knots,
            degree,
            rational,
            ..
        } => {
            if !fit_points.is_empty() {
                out.extend(fit_points.iter().map(|p| [p.x, p.y]));
            } else {
                // A non-rational edge stores its weights as 0, not 1.
                let cps: Vec<(P, f64)> = control_points
                    .iter()
                    .map(|(p, w)| ([p.x, p.y], if *rational && *w > 0.0 { *w } else { 1.0 }))
                    .collect();
                out.extend(nurbs(&cps, knots, *degree as usize));
            }
        }
        _ => {}
    }
}

fn spline_points(s: &ent::Spline) -> Vec<P> {
    if s.control_points.is_empty() {
        return s.fit_points.iter().map(|p| xy(*p)).collect();
    }
    let cps: Vec<(P, f64)> = s
        .control_points
        .iter()
        .map(|c| {
            (
                xy(c.point),
                if s.weighted || s.rational {
                    c.weight
                } else {
                    1.0
                },
            )
        })
        .collect();
    if s.degree < 1 {
        return cps.iter().map(|c| c.0).collect();
    }
    nurbs(&cps, &s.knots, s.degree as usize)
}

/// Sample a NURBS curve; falls back to the control polygon when the knot
/// vector does not fit.
fn nurbs(cps: &[(P, f64)], knots: &[f64], degree: usize) -> Vec<P> {
    let n = cps.len();
    let polygon = || cps.iter().map(|c| c.0).collect::<Vec<_>>();
    if degree < 1 || n <= degree || knots.len() != n + degree + 1 {
        return polygon();
    }
    let (t0, t1) = (knots[degree], knots[n]);
    if t1.is_nan() || t0.is_nan() || t1 <= t0 {
        return polygon();
    }
    let samples = (n * 16).clamp(32, 2000);
    let mut out = Vec::with_capacity(samples + 1);
    for k in 0..=samples {
        let t = if k == samples {
            t1
        } else {
            t0 + (t1 - t0) * k as f64 / samples as f64
        };
        // Knot span.
        let mut span = degree;
        while span + 1 < n && t >= knots[span + 1] {
            span += 1;
        }
        // De Boor on homogeneous coordinates.
        let mut d: Vec<[f64; 3]> = (0..=degree)
            .map(|j| {
                let (p, w) = cps[span - degree + j];
                [p[0] * w, p[1] * w, w]
            })
            .collect();
        for r in 1..=degree {
            for j in (r..=degree).rev() {
                let i = span - degree + j;
                let den = knots[i + degree + 1 - r] - knots[i];
                let a = if den.abs() < 1e-14 {
                    0.0
                } else {
                    (t - knots[i]) / den
                };
                let prev = d[j - 1];
                for (v, p) in d[j].iter_mut().zip(prev) {
                    *v = (1.0 - a) * p + a * *v;
                }
            }
        }
        let w = d[degree][2];
        if w.abs() > 1e-14 {
            out.push([d[degree][0] / w, d[degree][1] / w]);
        }
    }
    if out.len() < 2 { polygon() } else { out }
}

/// One-line pitch relative to the line's text height. AutoCAD's single
/// spacing is 5/3 of the height; TrueType fonts add their own line gap, which
/// this approximates (measured against AutoCAD's own sample).
const MTEXT_LINE_PITCH: f64 = 5.0 / 3.0 * 1.12;

/// A run of text on one line of an MTEXT.
#[derive(Debug, Clone, PartialEq)]
pub struct MRun {
    /// Offset from the left edge of the block.
    pub x: f64,
    /// Height of the run's text, in drawing units.
    pub height: f64,
    /// The run's text.
    pub text: String,
    /// A font set inline (`\f`, `\F`); `None` is the text style's own.
    pub font: Option<FontSpec>,
}

/// One line of an MTEXT: its runs and their height.
#[derive(Debug, Clone, PartialEq)]
pub struct MLine {
    /// The tallest run, which sets the line pitch.
    pub height: f64,
    /// The runs of the line, left to right.
    pub segs: Vec<MRun>,
}

/// Parse MTEXT markup into lines of runs: `\P` starts a line, a tab moves to
/// the next tab stop (`\pt<n>,<n>;`), `\H` changes the height, and fonts,
/// colours, widths and the like are dropped.
pub fn layout_mtext(src: &str, base: f64) -> Vec<MLine> {
    struct P {
        base: f64,
        h: f64,
        font: Option<FontSpec>,
        stack: Vec<(f64, Option<FontSpec>)>,
        stops: Vec<f64>,
        /// Left and first-line indent of the paragraph.
        left: f64,
        first: f64,
        lines: Vec<MLine>,
        segs: Vec<MRun>,
        text: String,
        x: f64,
        tabs: usize,
        line_h: f64,
    }
    impl P {
        fn stop(&self, k: usize) -> f64 {
            if let Some(&s) = self.stops.get(k - 1) {
                return s;
            }
            // Past the list: the default spacing of four text heights.
            let step = 4.0 * self.base;
            let last = self.stops.last().copied().unwrap_or(0.0);
            let extra = k - self.stops.len().max(1) + usize::from(self.stops.is_empty());
            last + step * extra as f64
        }
        fn flush(&mut self) {
            if !self.text.is_empty() {
                let text = unescape_percent(&std::mem::take(&mut self.text));
                self.line_h = self.line_h.max(self.h);
                self.segs.push(MRun {
                    x: self.x,
                    height: self.h,
                    text,
                    font: self.font.clone(),
                });
            }
        }
        fn newline(&mut self) {
            self.flush();
            let height = if self.segs.is_empty() {
                self.h
            } else {
                self.line_h
            };
            self.lines.push(MLine {
                height,
                segs: std::mem::take(&mut self.segs),
            });
            self.x = self.left + self.first;
            self.tabs = 0;
            self.line_h = 0.0;
        }
    }
    let mut p = P {
        base,
        h: base,
        font: None,
        stack: Vec::new(),
        stops: Vec::new(),
        left: 0.0,
        first: 0.0,
        lines: Vec::new(),
        segs: Vec::new(),
        text: String::new(),
        x: 0.0,
        tabs: 0,
        line_h: 0.0,
    };
    let mut it = s_chars(src);
    while let Some(c) = it.next() {
        match c {
            '\\' => match it.next() {
                Some('P') | Some('X') => p.newline(),
                Some('~') => p.text.push(' '),
                Some(c @ ('\\' | '{' | '}')) => p.text.push(c),
                Some('p') => {
                    // Paragraph: indents, alignment and tab stops, up to `;`.
                    let args: String = it.by_ref().take_while(|&c| c != ';').collect();
                    let args = args.strip_prefix('x').unwrap_or(&args);
                    let mut stops = Vec::new();
                    let mut in_tabs = false;
                    let (mut left, mut first) = (p.left, p.first);
                    for tok in args.split(',') {
                        let tok = tok.trim();
                        if let Some(rest) = tok.strip_prefix('l') {
                            in_tabs = false;
                            left = rest.parse().unwrap_or(left);
                        } else if let Some(rest) = tok.strip_prefix('i') {
                            in_tabs = false;
                            first = rest.parse().unwrap_or(first);
                        } else if let Some(rest) = tok.strip_prefix('t') {
                            in_tabs = true;
                            if let Ok(v) = rest.parse::<f64>() {
                                stops.push(v);
                            }
                        } else if tok.starts_with(|c: char| c.is_ascii_alphabetic()) {
                            in_tabs = false;
                        } else if in_tabs && let Ok(v) = tok.parse::<f64>() {
                            stops.push(v);
                        }
                    }
                    p.flush();
                    if !stops.is_empty() {
                        p.stops = stops;
                    }
                    (p.left, p.first) = (left, first);
                    // At the start of a line the new indent applies to it.
                    if p.segs.is_empty() {
                        p.x = p.left + p.first;
                    }
                }
                Some('H') => {
                    let arg: String = it.by_ref().take_while(|&c| c != ';').collect();
                    p.flush();
                    p.h = match arg.strip_suffix('x') {
                        Some(f) => f.parse::<f64>().map_or(p.h, |f| p.base * f),
                        None => arg.parse::<f64>().unwrap_or(p.h),
                    };
                    if !(p.h.is_finite() && p.h > 0.0) {
                        p.h = p.base;
                    }
                }
                // `\fSwis721 BT|b0|i1|c0|p34;` (a family) or
                // `\Ftxt.shx|c1;` (a font file).
                Some(c @ ('f' | 'F')) => {
                    let args: String = it.by_ref().take_while(|&c| c != ';').collect();
                    p.flush();
                    p.font = parse_font_code(&args, c == 'F');
                }
                // Arguments up to `;`: colours, tracking, oblique, width and
                // alignment.
                Some('C' | 'c' | 'T' | 'Q' | 'W' | 'A') => {
                    for n in it.by_ref() {
                        if n == ';' {
                            break;
                        }
                    }
                }
                // \S stacked text: keep numerator/denominator readable.
                Some('S') => {
                    for n in it.by_ref() {
                        match n {
                            ';' => break,
                            '^' | '/' | '#' => p.text.push('/'),
                            n => p.text.push(n),
                        }
                    }
                }
                // \U+XXXX: a Unicode code point.
                Some('U') => {
                    let mut hex = String::new();
                    if it.peek() == Some(&'+') {
                        it.next();
                        while hex.len() < 4 && it.peek().is_some_and(|c| c.is_ascii_hexdigit()) {
                            hex.extend(it.next());
                        }
                    }
                    if let Some(ch) = u32::from_str_radix(&hex, 16).ok().and_then(char::from_u32) {
                        p.text.push(ch);
                    }
                }
                // Toggles: \L \l \O \o \K \k.
                Some(_) | None => {}
            },
            '{' => {
                p.flush();
                p.stack.push((p.h, p.font.clone()));
            }
            '}' => {
                p.flush();
                if let Some((h, f)) = p.stack.pop() {
                    p.h = h;
                    p.font = f;
                }
            }
            '\t' => {
                p.flush();
                p.tabs += 1;
                p.x = p.stop(p.tabs);
            }
            '\r' => {}
            '\n' => p.newline(),
            c => p.text.push(c),
        }
    }
    p.flush();
    if !p.segs.is_empty() || p.lines.is_empty() {
        let height = if p.segs.is_empty() { p.h } else { p.line_h };
        p.lines.push(MLine {
            height,
            segs: std::mem::take(&mut p.segs),
        });
    }
    p.lines
}

/// `name|b0|i1|c0|p34`: the name, then bold and italic flags. A bare
/// `txt.shx` style name also arrives this way.
fn parse_font_code(args: &str, _file: bool) -> Option<FontSpec> {
    let mut it = args.split('|');
    let name = it.next()?.trim();
    if name.is_empty() {
        return None;
    }
    let (mut bold, mut italic) = (false, false);
    for f in it {
        match f {
            "b1" => bold = true,
            "i1" => italic = true,
            _ => {}
        }
    }
    Some(FontSpec {
        name: name.to_string(),
        bold,
        italic,
    })
}

fn s_chars(s: &str) -> std::iter::Peekable<std::str::Chars<'_>> {
    s.chars().peekable()
}

/// `%%d` degree, `%%p` plus-minus, `%%c` diameter, `%%%` percent; the
/// underline and overline toggles `%%u` `%%o` are dropped.
fn unescape_percent(s: &str) -> String {
    if !s.contains("%%") {
        return s.to_string();
    }
    let mut out = String::with_capacity(s.len());
    let mut it = s.chars().peekable();
    while let Some(c) = it.next() {
        if c == '%' && it.peek() == Some(&'%') {
            it.next();
            match it.next() {
                Some('d' | 'D') => out.push('°'),
                Some('p' | 'P') => out.push('±'),
                Some('c' | 'C') => out.push('Ø'),
                Some('%') => out.push('%'),
                Some('u' | 'U' | 'o' | 'O' | 'k' | 'K') | None => {}
                Some(o) => {
                    out.push_str("%%");
                    out.push(o);
                }
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// Plain text of MTEXT: markup removed, lines joined by `\n`, tabs as spaces.
#[cfg(test)]
pub fn strip_mtext(s: &str) -> String {
    layout_mtext(s, 1.0)
        .iter()
        .map(|l| {
            l.segs
                .iter()
                .map(|r| r.text.as_str())
                .collect::<Vec<_>>()
                .join(" ")
        })
        .collect::<Vec<_>>()
        .join("\n")
}

impl Geometry {
    /// The nearest top-level entity within `tol` world units of `p`, among
    /// primitives whose layer `visible` accepts.
    /// The top-level entity under `p` (an INSERT's parts give the INSERT).
    #[cfg(test)]
    pub fn pick(&self, p: P, tol: f64, visible: impl Fn(u32) -> bool) -> Option<u64> {
        self.pick_both(p, tol, visible).map(|(entity, _)| entity)
    }

    /// The entity under `p` and the object it was made from (inside an
    /// INSERT, the part's own object in the block).
    pub fn pick_both(&self, p: P, tol: f64, visible: impl Fn(u32) -> bool) -> Option<(u64, u64)> {
        // The best of the rest: its distance, entity and source, and whether
        // it is an area (a fill or hatch, which a surface in front of it hides).
        let mut best: Option<(f64, (u64, u64), bool)> = None;
        // The shaded surface nearest the viewer under `p`: depth, entity, source.
        let mut surface: Option<(f32, (u64, u64))> = None;
        let n = self.tri_start.min(self.prims.len());
        for (i, pr) in self.prims.iter().enumerate() {
            // (A text's box is not its bbox: it is turned.)
            let unbounded = matches!(pr.shape, Shape::Ray { .. } | Shape::Text(_));
            let outside = p[0] < pr.bbox[0] - tol
                || p[0] > pr.bbox[2] + tol
                || p[1] < pr.bbox[1] - tol
                || p[1] > pr.bbox[3] + tol;
            if !visible(pr.layer) || (outside && !unbounded) {
                continue;
            }
            if i >= n
                && let Shape::Fill(pts) = &pr.shape
                && pts.len() == 3
                && let Some(z) = self.tri_z.get((i - n) * 3..(i - n) * 3 + 3)
            {
                // A surface triangle: only where it covers `p`, and the
                // nearest one wins.
                if let Some(d) = tri_depth(p, pts, z)
                    && surface.is_none_or(|(sd, _)| d < sd)
                {
                    surface = Some((d, (pr.entity, pr.source)));
                }
                continue;
            }
            let d = match &pr.shape {
                Shape::Point(q) => dist(p, *q),
                Shape::Poly { pts, closed } => poly_distance(p, pts, *closed),
                Shape::Fill(pts) => {
                    if inside(p, pts) {
                        0.0
                    } else {
                        poly_distance(p, pts, true)
                    }
                }
                Shape::Text(t) => text_pick_distance(p, t, tol),
                Shape::Ray { origin, dir, both } => ray_distance(p, *origin, *dir, *both),
                Shape::Hatch(h) => hatch_pick_distance(p, h, tol),
            };
            if d <= tol && best.is_none_or(|(bd, _, _)| d < bd) {
                let area = matches!(pr.shape, Shape::Fill(_) | Shape::Hatch(_));
                best = Some((d, (pr.entity, pr.source), area));
            }
        }
        match (best, surface) {
            (Some((_, e, false)), _) => Some(e),
            (_, Some((_, e))) => Some(e),
            (Some((_, e, true)), None) => Some(e),
            (None, None) => None,
        }
    }

    /// Bounding box of the primitives that satisfy `f`.
    pub fn bounds_matching(&self, f: impl Fn(&Prim) -> bool) -> Option<[f64; 4]> {
        self.prims
            .iter()
            .filter(|p| f(p))
            .map(|p| p.bbox)
            .reduce(|a, b| {
                [
                    a[0].min(b[0]),
                    a[1].min(b[1]),
                    a[2].max(b[2]),
                    a[3].max(b[3]),
                ]
            })
    }
}

/// The depth (clip space: smaller is nearer) at `p` of a triangle with
/// corner depths `z`, or `None` when `p` is outside it.
fn tri_depth(p: P, t: &[P], z: &[f32]) -> Option<f32> {
    let den = (t[1][1] - t[2][1]) * (t[0][0] - t[2][0]) + (t[2][0] - t[1][0]) * (t[0][1] - t[2][1]);
    if den.abs() < 1e-18 {
        return None;
    }
    let l0 =
        ((t[1][1] - t[2][1]) * (p[0] - t[2][0]) + (t[2][0] - t[1][0]) * (p[1] - t[2][1])) / den;
    let l1 =
        ((t[2][1] - t[0][1]) * (p[0] - t[2][0]) + (t[0][0] - t[2][0]) * (p[1] - t[2][1])) / den;
    let l2 = 1.0 - l0 - l1;
    if l0 < -1e-9 || l1 < -1e-9 || l2 < -1e-9 {
        return None;
    }
    Some((l0 * z[0] as f64 + l1 * z[1] as f64 + l2 * z[2] as f64) as f32)
}

/// How far a point is from a text for picking: its turned box, as wide as
/// an average letter makes it (the real glyph widths are the renderer's),
/// padded a little.
/// Inside, just under the tolerance, so a line drawn under the text is
/// picked first when the cursor is on it.
fn text_pick_distance(p: P, t: &TextShape, tol: f64) -> f64 {
    let (s, c) = t.rotation.sin_cos();
    let d = [p[0] - t.pos[0], p[1] - t.pos[1]];
    // The point along the baseline and up from it.
    let (x, y) = (d[0] * c + d[1] * s, -d[0] * s + d[1] * c);
    let h = t.height;
    let mut chars = 0usize;
    let mut lines = 1usize;
    for (k, l) in t.text.lines().enumerate() {
        if k == 0 {
            chars = l.chars().count();
        } else {
            chars = chars.max(l.chars().count());
            lines += 1;
        }
    }
    let first = t.text.lines().next().map_or(0, |l| l.chars().count());
    let extra: usize = t.extra.iter().map(|r| r.text.chars().count()).sum();
    // Heights of extra runs are close to the main one; widths add up.
    // Letters are about half an em wide, and the height is the capital
    // height (0.72 of the em).
    let w = 0.74 * h * (chars.max(first + extra)) as f64 * t.style.width.max(0.1) + 0.3 * h;
    let pad = 0.15 * h;
    let (x0, x1) = t.span(w);
    let (x0, x1) = (x0 - pad, x1 + pad);
    // Lines stack downward from the first.
    let below = (lines - 1) as f64 * 1.5 * h;
    let (y0, y1) = match t.v {
        1 => (-h / 2.0 - below, h / 2.0),
        2 => (-h - below, 0.0),
        3 => (-below, h * 1.2),
        _ => (-0.3 * h - below, h),
    };
    let (y0, y1) = (y0 - pad, y1 + pad);
    let dx = (x0 - x).max(x - x1).max(0.0);
    let dy = (y0 - y).max(y - y1).max(0.0);
    let out = (dx * dx + dy * dy).sqrt();
    if out > 0.0 { out } else { tol * 0.99 }
}

fn ray_distance(p: P, o: P, d: P, both: bool) -> f64 {
    let t = (p[0] - o[0]) * d[0] + (p[1] - o[1]) * d[1];
    let t = if both { t } else { t.max(0.0) };
    dist(p, [o[0] + t * d[0], o[1] + t * d[1]])
}

/// How far a point is from a hatch for picking: just inside the tolerance
/// when it is within the filled area (so a line drawn under the hatch is
/// picked first), else the distance to the boundary.
fn hatch_pick_distance(p: P, h: &HatchData, tol: f64) -> f64 {
    let mut best = f64::INFINITY;
    for poly in &h.polys {
        let in_outer = inside_ring(p, &poly.outer);
        let in_hole = poly.holes.iter().any(|r| inside_ring(p, r));
        if in_outer && !in_hole {
            return tol * 0.99;
        }
        for ring in std::iter::once(&poly.outer).chain(poly.holes.iter()) {
            for [a, b] in ring_edges(ring) {
                best = best.min(seg_distance(p, a, b));
            }
        }
    }
    best
}

fn dist(a: P, b: P) -> f64 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2)).sqrt()
}

fn seg_distance(p: P, a: P, b: P) -> f64 {
    let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
    let l2 = dx * dx + dy * dy;
    let t = if l2 == 0.0 {
        0.0
    } else {
        (((p[0] - a[0]) * dx + (p[1] - a[1]) * dy) / l2).clamp(0.0, 1.0)
    };
    dist(p, [a[0] + t * dx, a[1] + t * dy])
}

fn poly_distance(p: P, pts: &[P], closed: bool) -> f64 {
    if pts.len() == 1 {
        return dist(p, pts[0]);
    }
    let mut d = f64::INFINITY;
    for w in pts.windows(2) {
        d = d.min(seg_distance(p, w[0], w[1]));
    }
    if closed && pts.len() > 2 {
        d = d.min(seg_distance(p, pts[pts.len() - 1], pts[0]));
    }
    d
}

fn inside(p: P, pts: &[P]) -> bool {
    let mut c = false;
    let n = pts.len();
    for i in 0..n {
        let (a, b) = (pts[i], pts[(i + n - 1) % n]);
        if (a[1] > p[1]) != (b[1] > p[1])
            && p[0] < (b[0] - a[0]) * (p[1] - a[1]) / (b[1] - a[1]) + a[0]
        {
            c = !c;
        }
    }
    c
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A fresh folder under the system temp dir, named for the test.
    fn shx_dir(name: &str, files: &[&str]) -> PathBuf {
        let d = std::env::temp_dir().join(format!(
            "behin-dwg-render-shx-{name}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        for f in files {
            let p = d.join(f);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, f.as_bytes()).unwrap();
        }
        d
    }

    /// Two fonts whose names normalise alike are both reachable by their own
    /// names; a name that only normalises alike still finds one.
    #[test]
    fn shx_index_prefers_the_exact_name() {
        let d = shx_dir(
            "exact",
            &["TRAFICB.SHX", "TRAFIC_B.SHX", "KETABI1.SHX", "KETABI_1.SHX"],
        );
        let index = index_shx(&[(d.clone(), 0)]);
        let found = |n: &str| {
            index
                .get(n)
                .and_then(|p| p.file_name())
                .and_then(|f| f.to_str().map(str::to_owned))
        };
        assert_eq!(found("trafic_b").as_deref(), Some("TRAFIC_B.SHX"));
        assert_eq!(found("traficb.shx").as_deref(), Some("TRAFICB.SHX"));
        assert_eq!(found("ketabi_1").as_deref(), Some("KETABI_1.SHX"));
        // `Trafic-B` is neither file's exact name: the normalised match, the
        // first by name order, stands in.
        assert_eq!(found("trafic-b").as_deref(), Some("TRAFICB.SHX"));
        assert_eq!(found("missing"), None);
        std::fs::remove_dir_all(d).unwrap();
    }

    /// An earlier folder wins over a later one (the drawing's own fonts over
    /// the bundled ones), and folders deeper than allowed are not searched.
    #[test]
    fn shx_index_keeps_folder_priority_and_depth() {
        let first = shx_dir("first", &["romans.shx"]);
        let second = shx_dir("second", &["ROMANS.SHX", "txt.shx", "a/b/deep.shx"]);
        let index = index_shx(&[
            (first.clone(), 0),
            (second.clone(), 1),
            (first.join("none"), 2),
        ]);
        assert_eq!(index.get("romans"), Some(&first.join("romans.shx")));
        assert_eq!(index.get("txt"), Some(&second.join("txt.shx")));
        assert_eq!(index.get("deep"), None);
        let index = index_shx(&[(second.clone(), 2)]);
        assert_eq!(index.get("deep"), Some(&second.join("a/b/deep.shx")));
        std::fs::remove_dir_all(first).unwrap();
        std::fs::remove_dir_all(second).unwrap();
    }

    /// A text's box starts at its anchor for left-aligned text, ends there
    /// for right-aligned, is centred on it for centred, and turns with it.
    #[test]
    fn text_box_follows_alignment_and_rotation() {
        let at = |h: u8, rotation: f64| {
            TextShape {
                pos: [100.0, 50.0],
                height: 10.0,
                rotation,
                text: "abcd".into(),
                h,
                v: 0,
                style: TextStyle {
                    font: 0,
                    width: 1.0,
                    oblique: 0.0,
                    backward: false,
                    upside_down: false,
                },
                extra: Vec::new(),
            }
            .bbox()
        };
        let left = at(0, 0.0);
        assert_eq!((left[0], left[2]), (100.0, 130.0));
        let right = at(2, 0.0);
        assert_eq!((right[0], right[2]), (70.0, 100.0));
        let mid = at(1, 0.0);
        assert!((mid[0] - 85.0).abs() < 1e-9 && (mid[2] - 115.0).abs() < 1e-9);
        // Turned a quarter: the run goes up from the anchor.
        let up = at(0, std::f64::consts::FRAC_PI_2);
        assert!(up[3] > 50.0 + 29.0 && up[0] < 100.0 && up[2] < 100.0 + 1e-9 + 12.0);
    }

    #[test]
    fn affine_insert_applies_rotation_scale_and_base() {
        let xf = Affine::insert(
            [1.0, 1.0],
            [10.0, 20.0],
            [2.0, 2.0],
            std::f64::consts::FRAC_PI_2,
        );
        let p = xf.apply([2.0, 1.0]); // (1,0) from base, scaled 2, rotated 90°
        assert!(
            (p[0] - 10.0).abs() < 1e-9 && (p[1] - 22.0).abs() < 1e-9,
            "{p:?}"
        );
    }

    #[test]
    fn affine_composition_order() {
        let a = Affine::insert([0.0; 2], [1.0, 0.0], [1.0, 1.0], 0.0);
        let b = Affine::insert([0.0; 2], [0.0, 0.0], [2.0, 2.0], 0.0);
        let p = a.then(&b).apply([0.0, 0.0]);
        assert_eq!(p, [2.0, 0.0]);
    }

    #[test]
    fn bulge_semicircle_goes_through_the_expected_apex() {
        // Bulge 1 from (0,0) to (2,0): ccw semicircle below the chord, apex (1,-1).
        let pts = bulged(&[[0.0, 0.0], [2.0, 0.0]], &[1.0, 0.0], false);
        let lowest = pts.iter().map(|p| p[1]).fold(f64::INFINITY, f64::min);
        assert!((lowest + 1.0).abs() < 1e-6, "{lowest}");
        assert!(
            pts.iter()
                .all(|p| ((p[0] - 1.0).powi(2) + p[1].powi(2)).sqrt() < 1.0 + 1e-6)
        );
        // Negative bulge: clockwise, apex above.
        let pts = bulged(&[[0.0, 0.0], [2.0, 0.0]], &[-1.0, 0.0], false);
        let highest = pts.iter().map(|p| p[1]).fold(f64::NEG_INFINITY, f64::max);
        assert!((highest - 1.0).abs() < 1e-6, "{highest}");
    }

    #[test]
    fn pattern_offset_is_in_the_hatch_frame() {
        let line = |angle: f64, ox: f64, oy: f64| ent::PatternLine {
            angle,
            base: behin_dwg::bits::Point2 { x: 0.0, y: 0.0 },
            offset: behin_dwg::bits::Point2 { x: ox, y: oy },
            dashes: Vec::new(),
        };
        let spacing = |f: &HatchLines| {
            let n = [-f.dir[1], f.dir[0]];
            (n[0] * f.step[0] + n[1] * f.step[1]).abs()
        };
        let id = |p: P| p;
        // ANSI31 at 1:1 as AutoCAD stores it: 45 degrees, (-2.245, 2.245).
        let f = pattern_family(&line(std::f64::consts::FRAC_PI_4, -2.2450, 2.2450), id).unwrap();
        assert!((spacing(&f) - 3.175).abs() < 1e-3, "{}", spacing(&f));
        // A 135-degree family of CEMETERY: (-167.55, 0) is 118.5 apart,
        // not a zero spacing.
        let f = pattern_family(&line(2.356194490192345, -167.5532, 0.0), id).unwrap();
        assert!((spacing(&f) - 118.48).abs() < 0.01, "{}", spacing(&f));
    }

    #[test]
    fn thinned_spline_samples_stay_close_and_match_reversed() {
        let pts: Vec<P> = (0..=1600)
            .map(|k| {
                let t = k as f64 / 1600.0 * 3.0;
                [t.cos() * 10.0, t.sin() * 10.0]
            })
            .collect();
        let tol = 1e-3;
        let thin = thin_samples(&pts, tol);
        assert!(thin.len() < pts.len() / 4, "{}", thin.len());
        assert_eq!((thin[0], *thin.last().unwrap()), (pts[0], pts[1600]));
        // A chord of a radius-10 circle sags by r(1 - cos(θ/2)).
        let step = 3.0 / (thin.len() - 1) as f64;
        assert!(10.0 * (1.0 - (step / 2.0).cos()) <= tol);
        let rev: Vec<P> = pts.iter().rev().copied().collect();
        let mut back = thin_samples(&rev, tol);
        back.reverse();
        assert_eq!(thin, back);
    }

    #[test]
    fn clockwise_hatch_arc_edges_have_mirrored_angles() {
        // Taken from a hatch in armchair-collection.dwg: a clockwise edge with
        // file angles 3.0168..3.0549 on a circle at (1.2117, 0) of radius
        // 1.4430 runs between the points at -3.0168 and -3.0549 (y < 0), not
        // the mirrored ones.
        let seg = ent::Segment::Arc {
            center: behin_dwg::bits::Point2 { x: 1.2117, y: 0.0 },
            radius: 1.4430,
            start_angle: 3.0168,
            end_angle: 3.0549,
            ccw: false,
        };
        let mut pts = Vec::new();
        hatch_segment(&seg, &mut pts);
        let (a, b) = (pts[0], *pts.last().unwrap());
        let at = |t: f64| [1.2117 + 1.4430 * t.cos(), 1.4430 * t.sin()];
        let (ea, eb) = (at(-3.0168), at(-3.0549));
        assert!((a[0] - ea[0]).hypot(a[1] - ea[1]) < 1e-6, "{a:?} {ea:?}");
        assert!((b[0] - eb[0]).hypot(b[1] - eb[1]) < 1e-6, "{b:?} {eb:?}");
        assert!(pts.iter().all(|p| p[1] < 0.0));
    }

    #[test]
    fn ocs_flipped_extrusion_mirrors_x() {
        let (ax, ay) = ocs_axes(Point3 {
            x: 0.0,
            y: 0.0,
            z: -1.0,
        });
        assert!((ax[0] + 1.0).abs() < 1e-9 && ax[1].abs() < 1e-9, "{ax:?}");
        assert!((ay[1] - 1.0).abs() < 1e-9, "{ay:?}");
    }

    #[test]
    fn nurbs_line_and_clamped_quadratic() {
        let cps = [([0.0, 0.0], 1.0), ([1.0, 2.0], 1.0), ([2.0, 0.0], 1.0)];
        let pts = nurbs(&cps, &[0.0, 0.0, 0.0, 1.0, 1.0, 1.0], 2);
        assert_eq!(pts.first().copied(), Some([0.0, 0.0]));
        let l = pts.last().unwrap();
        assert!((l[0] - 2.0).abs() < 1e-9 && l[1].abs() < 1e-9);
        // Midpoint of a quadratic Bézier: (0.25,0.5,0.25) weights → (1, 1).
        assert!(
            pts.iter()
                .any(|p| (p[0] - 1.0).abs() < 0.05 && (p[1] - 1.0).abs() < 0.05)
        );
    }

    #[test]
    fn mtext_codes_are_stripped() {
        assert_eq!(strip_mtext("{\\fArial|b0;Hello}\\PWorld"), "Hello\nWorld");
        assert_eq!(strip_mtext("\\H2.5;big \\Lunder\\l"), "big under");
    }

    #[test]
    fn picking_text_uses_its_turned_box_and_yields_to_lines() {
        let text = Prim {
            shape: Shape::Text(TextShape {
                pos: [0.0, 0.0],
                height: 8.0,
                rotation: std::f64::consts::FRAC_PI_2,
                text: "1025.51".into(),
                h: 0,
                v: 0,
                style: TextStyle::default(),
                extra: Vec::new(),
            }),
            layer: 0,
            color: FOREGROUND,
            entity: 1,
            source: 1,
            bbox: [-33.6, -9.6, 33.6, 9.6],
            dashing: None,
            alpha: 255,
        };
        // A circle's outline close to the text, to its right.
        let circle = Prim {
            shape: Shape::Poly {
                pts: (0..64)
                    .map(|i| {
                        let a = i as f64 / 64.0 * std::f64::consts::TAU;
                        [14.0 + 3.0 * a.cos(), 20.0 + 3.0 * a.sin()]
                    })
                    .collect(),
                closed: true,
            },
            layer: 0,
            color: FOREGROUND,
            entity: 2,
            source: 2,
            bbox: [11.0, 17.0, 17.0, 23.0],
            dashing: None,
            alpha: 255,
        };
        let g = Geometry {
            prims: vec![text, circle],
            tri_start: 2,
            ..Default::default()
        };
        // Text turned 90 degrees runs up the y axis from (0,0), about 42
        // long, and a capital height to its left. On its body:
        assert_eq!(g.pick([-3.0, 15.0], 0.5, |_| true), Some(1));
        // Right of it, off the body: nothing.
        assert_eq!(g.pick([6.0, 10.0], 0.5, |_| true), None);
        // On the circle's outline, which overlaps the text's end region.
        assert_eq!(g.pick([11.0, 20.0], 0.5, |_| true), Some(2));
    }

    #[test]
    fn picking_backward_text_hits_left_of_its_anchor() {
        let text = Prim {
            shape: Shape::Text(TextShape {
                pos: [0.0, 0.0],
                height: 8.0,
                rotation: 0.0,
                text: "1025.51".into(),
                h: 0,
                v: 0,
                style: TextStyle {
                    backward: true,
                    ..TextStyle::default()
                },
                extra: Vec::new(),
            }),
            layer: 0,
            color: FOREGROUND,
            entity: 1,
            source: 1,
            bbox: [-50.0, -10.0, 0.0, 10.0],
            dashing: None,
            alpha: 255,
        };
        let g = Geometry {
            prims: vec![text],
            tri_start: 1,
            ..Default::default()
        };
        assert_eq!(g.pick([-20.0, 3.0], 0.5, |_| true), Some(1));
        assert_eq!(g.pick([20.0, 3.0], 0.5, |_| true), None);
    }

    #[test]
    fn picking_takes_the_surface_in_front() {
        let tri = |entity| Prim {
            shape: Shape::Fill(vec![[0.0, 0.0], [10.0, 0.0], [0.0, 10.0]]),
            layer: 0,
            color: FOREGROUND,
            entity,
            source: entity,
            bbox: [0.0, 0.0, 10.0, 10.0],
            dashing: None,
            alpha: 255,
        };
        // Entity 1 is drawn first but is nearer (smaller clip depth).
        let g = Geometry {
            prims: vec![tri(1), tri(2)],
            tri_start: 0,
            tri_z: vec![-0.5, -0.5, -0.5, 0.5, 0.5, 0.5],
            ..Default::default()
        };
        assert_eq!(g.pick([2.0, 2.0], 0.1, |_| true), Some(1));
        let g = Geometry {
            prims: vec![tri(1), tri(2)],
            tri_start: 0,
            tri_z: vec![0.5, 0.5, 0.5, -0.5, -0.5, -0.5],
            ..Default::default()
        };
        assert_eq!(g.pick([2.0, 2.0], 0.1, |_| true), Some(2));
    }

    /// A triangle's corners (drawing coordinates) with the handles of its
    /// top-level entity and its source.
    pub(super) type Named = (u64, u64, [[f64; 3]; 3]);

    /// A plain triangle, facing +Z, for [`Capture::push`].
    fn plain_tri() -> WorldTri {
        WorldTri {
            p: [[0.0; 3]; 3],
            // +Z, packed.
            vn: [[0, 0]; 3],
            argb: 0xFF00_0000,
            layer: 0,
            ent: [0, 0],
        }
    }

    #[test]
    fn cut_triangles_carry_their_corner_normals_between_the_ends() {
        let pack = |n: [f64; 3]| WorldTri::pack_normal(n).expect("a direction");
        let (z, x) = (pack([0.0, 0.0, 1.0]), pack([1.0, 0.0, 0.0]));
        let mut tris = vec![WorldTri {
            p: [[0.0, 0.0, 0.0], [100.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
            vn: [z, x, z],
            ..plain_tri()
        }];
        split_long(&mut tris);
        assert!(tris.len() > 64, "{} pieces", tris.len());
        for t in &tris {
            for (c, n) in t.p.iter().zip(t.normals()) {
                let l: f32 = n.iter().map(|v| v * v).sum::<f32>().sqrt();
                assert!((l - 1.0).abs() < 1e-5, "{n:?}");
                // Between +Z and +X, in their plane.
                assert!(n[1].abs() < 1e-3 && n[0] > -1e-3 && n[2] > -1e-3, "{n:?}");
                match c {
                    [0.0, 0.0, 0.0] | [0.0, 1.0, 0.0] => assert_eq!(n, [0.0, 0.0, 1.0]),
                    [100.0, 0.0, 0.0] => assert_eq!(n, [1.0, 0.0, 0.0]),
                    _ => {}
                }
            }
        }
    }

    /// The scene of `tris`, named as they say, captured in parts of `part`
    /// triangles (each part has its own origin, as a parallel walk's do).
    pub(super) fn scene_in_parts(tris: &[Named], lines: Vec<WorldLine>, part: usize) -> WorldScene {
        let mut all = Capture::default();
        for c in tris.chunks(part.max(1)) {
            let mut p = Capture::default();
            for &(top, source, q) in c {
                p.push(q, top, source, plain_tri());
            }
            all.append(&mut p);
        }
        WorldScene::new(all, lines)
    }

    /// The scene of `tris`, named as they say.
    fn scene_of_named(tris: &[Named], lines: Vec<WorldLine>) -> WorldScene {
        scene_in_parts(tris, lines, usize::MAX)
    }

    /// What [`WorldScene::new`] keeps and how it names things, by the
    /// triangle-by-triangle rules it had before it worked on runs in parallel:
    /// the kept top-level handles, `ids`, `tops` and the box.
    fn world_scene_reference(
        tris: &[Named],
        lines: &[WorldLine],
    ) -> (HashSet<u64>, Vec<u64>, Vec<u64>, [f64; 6]) {
        let mut key_of: HashMap<u64, (usize, [i64; 3])> = HashMap::new();
        let mut order = Vec::new();
        for (top, _, t) in tris {
            let e = key_of.entry(*top).or_insert_with(|| {
                order.push(*top);
                (0, [0; 3])
            });
            e.0 += 1;
            for p in t {
                for k in 0..3 {
                    e.1[k] = e.1[k].wrapping_add((p[k] * 1e4).round() as i64);
                }
            }
        }
        let mut last = HashMap::new();
        for h in &order {
            last.insert(key_of[h], *h);
        }
        let kept: HashSet<u64> = order
            .iter()
            .copied()
            .filter(|h| last[&key_of[h]] == *h)
            .collect();
        let (mut ids, mut tops, mut bbox) = (Vec::new(), Vec::new(), [0.0; 6]);
        bbox[..3].fill(f64::INFINITY);
        bbox[3..].fill(f64::NEG_INFINITY);
        let items = tris
            .iter()
            .filter(|t| kept.contains(&t.0))
            .map(|(top, source, t)| (*top, *source, t.to_vec()))
            .chain(lines.iter().map(|l| (l.top, l.source, vec![l.a, l.b])));
        for (top, source, pts) in items {
            for h in [top, source] {
                if !ids.contains(&h) {
                    ids.push(h);
                }
            }
            if !tops.contains(&top) {
                tops.push(top);
            }
            for p in &pts {
                for k in 0..3 {
                    bbox[k] = bbox[k].min(p[k]);
                    bbox[k + 3] = bbox[k + 3].max(p[k]);
                }
            }
        }
        (kept, ids, tops, bbox)
    }

    /// Runs of one entity that a part boundary splits, an entity whose
    /// triangles come in two places, sources changing inside a run, and copies
    /// left on top of each other: the scene is what the per-triangle rules make.
    #[test]
    fn a_world_scene_keeps_and_names_as_triangle_by_triangle() {
        // Corners on a binary grid: exact in `f32` relative to any of them,
        // so the scene's corners are the very ones given.
        let tri = |top: u64, source: u64, x: f64| -> Named {
            (
                top,
                source,
                [[x, 0.0, 0.0], [x + 1.0, 0.0, 0.5], [x, 1.0, -0.25]],
            )
        };
        let mut tris = Vec::new();
        // Entity 40: a few triangles first, the rest after everything else.
        tris.extend((0..3).map(|i| tri(40, 40, 1000.0 + i as f64)));
        // Entity 10: one run across the first part boundary, its source
        // switching between itself and a block's line every triangle.
        let n10 = SCENE_CHUNK + 7;
        tris.extend((0..n10).map(|i| tri(10, if i % 2 == 0 { 10 } else { 11 }, i as f64 / 1024.0)));
        // Entity 20: an exact copy of 10 (same count, same corners): dropped,
        // since 30 below repeats it again and the last copy is the one kept.
        tris.extend((0..n10).map(|i| tri(20, 20, i as f64 / 1024.0)));
        tris.extend((0..5).map(|i| tri(40, 41, 2000.0 + i as f64)));
        tris.extend((0..n10).map(|i| tri(30, 31, i as f64 / 1024.0)));
        // Lines: a run continuing the last triangles' entity and source,
        // entities new to the lines, and one seen only among the triangles.
        let line = |top: u64, source: u64, x: f64| WorldLine {
            a: [x, -3.0, 0.0],
            b: [x + 1.0, 4.0, 9.0],
            color: 0,
            layer: 0,
            top,
            source,
            dashing: None,
            phase: 0.0,
            ent: [0, 0],
        };
        let lines: Vec<WorldLine> = (0..SCENE_CHUNK + 3)
            .map(|i| match i % 7 {
                0..=2 => line(30, 31, i as f64),
                3 => line(50, 51, -(i as f64)),
                4 => line(40, 40, 0.5),
                _ => line(50, 52, 1.0),
            })
            .collect();
        let (kept, ids, tops, bbox) = world_scene_reference(&tris, &lines);
        assert!(!kept.contains(&10) && !kept.contains(&20) && kept.contains(&30));
        // In parts that split entities, as a parallel walk's may.
        let scene = scene_in_parts(&tris, lines, 1000);
        assert_eq!(scene.ids, ids);
        assert_eq!(scene.tops, tops);
        assert_eq!(scene.bbox, bbox);
        let want = tris.iter().filter(|t| kept.contains(&t.0)).count();
        assert_eq!(scene.tris.len(), want);
        for t in &scene.tris {
            assert!(kept.contains(&scene.top_of(t)));
            assert_eq!(
                [scene.ids[t.ent[0] as usize], scene.ids[t.ent[1] as usize]],
                [scene.top_of(t), scene.source_of(t)]
            );
        }
        for l in &scene.lines {
            assert_eq!(
                [scene.ids[l.ent[0] as usize], scene.ids[l.ent[1] as usize]],
                [l.top, l.source]
            );
        }
        // The kept triangles in Morton order of their middles, ties in the
        // order they came.
        let (lo, hi) = ([bbox[0], bbox[1], bbox[2]], [bbox[3], bbox[4], bbox[5]]);
        let mut want: Vec<&Named> = tris.iter().filter(|t| kept.contains(&t.0)).collect();
        want.sort_by_key(|(_, _, t)| {
            let c: [f64; 3] = std::array::from_fn(|k| (t[0][k] + t[1][k] + t[2][k]) / 3.0);
            morton3(c, lo, hi)
        });
        assert!(scene.tris.iter().zip(want).all(|(a, b)| (
            scene.top_of(a),
            scene.source_of(a),
            scene.corners(a)
        ) == (b.0, b.1, b.2)));
    }

    #[test]
    fn a_wire_in_front_of_a_surface_is_picked_and_one_behind_is_not() {
        let tri = [[0.0, 0.0, 0.0], [10.0, 0.0, 0.0], [0.0, 10.0, 0.0]];
        let wire = |z: f64, top: u64| WorldLine {
            a: [4.0, 2.0, z],
            b: [6.0, 2.0, z],
            color: 0,
            layer: 0,
            top,
            source: top,
            dashing: None,
            phase: 0.0,
            ent: [0, 0],
        };
        let scene_of = |lines: Vec<WorldLine>| Arc::new(scene_of_named(&[(1, 1, tri)], lines));
        let view = |s: Arc<WorldScene>| WorldView::new(s, &Affine::IDENTITY);
        // In front of the surface (larger z is nearer the viewer): picked.
        let v = view(scene_of(vec![wire(5.0, 7)]));
        assert_eq!(v.pick_world([5.0, 2.0], 0.5, |_| true, None), Some((7, 7)));
        // Behind it: the surface decides, so the surface (its own handles).
        let v = view(scene_of(vec![wire(-5.0, 7)]));
        assert_eq!(v.pick_world([5.0, 2.0], 0.5, |_| true, None), Some((1, 1)));
        // Nothing under the pointer.
        let v = view(scene_of(vec![wire(5.0, 7)]));
        assert_eq!(v.pick_world([5.0, 9.0], 0.5, |_| true, None), None);
    }

    #[test]
    fn picking_gives_the_insert_and_the_part() {
        let part = Prim {
            shape: Shape::Poly {
                pts: vec![[0.0, 0.0], [10.0, 0.0]],
                closed: false,
            },
            layer: 0,
            color: 0,
            entity: 10,
            source: 20,
            bbox: [0.0, 0.0, 10.0, 0.0],
            dashing: None,
            alpha: 255,
        };
        let g = Geometry {
            prims: vec![part],
            tri_start: 1,
            ..Default::default()
        };
        assert_eq!(g.pick_both([5.0, 0.0], 0.5, |_| true), Some((10, 20)));
        assert_eq!(g.pick([5.0, 0.0], 0.5, |_| true), Some(10));
    }

    #[test]
    fn picking_prefers_the_closest_entity() {
        let mk = |entity, y| Prim {
            shape: Shape::Poly {
                pts: vec![[0.0, y], [10.0, y]],
                closed: false,
            },
            layer: 0,
            color: FOREGROUND,
            entity,
            source: entity,
            bbox: [0.0, y, 10.0, y],
            dashing: None,
            alpha: 255,
        };
        let g = Geometry {
            prims: vec![mk(1, 0.0), mk(2, 1.0)],
            ..Default::default()
        };
        assert_eq!(g.pick([5.0, 0.8], 0.5, |_| true), Some(2));
        assert_eq!(g.pick([5.0, 0.8], 0.1, |_| true), None);
        assert_eq!(g.pick([5.0, 0.2], 0.5, |l| l != 0), None);
    }

    /// Every sample drawing builds, draws something, and reports no
    /// decode errors.
    #[test]
    fn corpus_drawings_build() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../corpus/libredwg");
        let Ok(rd) = std::fs::read_dir(&dir) else {
            eprintln!("no corpus at {}; skipping", dir.display());
            return;
        };
        let mut seen = 0;
        for f in rd.flatten() {
            let path = f.path();
            let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("");
            if !ext.eq_ignore_ascii_case("dwg") && !ext.eq_ignore_ascii_case("dxf") {
                continue;
            }
            let doc = Document::open(&path, &[], None)
                .unwrap_or_else(|e| panic!("{}: {e}", path.display()));
            let g = doc.build(0);
            let errors = doc
                .diagnostics
                .iter()
                .chain(&g.diagnostics)
                .filter(|d| d.severity == Severity::Error)
                .count();
            eprintln!(
                "{:<28} layers {:>3} layouts {} prims {:>6} bounds {:?} errors {errors}",
                path.file_name().unwrap().to_string_lossy(),
                doc.layers.len(),
                doc.layouts.len(),
                g.prims.len(),
                g.bounds.map(|b| b.map(|v| (v * 10.0).round() / 10.0)),
            );
            for d in doc.diagnostics.iter().chain(&g.diagnostics) {
                eprintln!("    {:?}: {}", d.severity, d.message);
            }
            assert!(
                !doc.layouts.is_empty(),
                "{}: no model space",
                path.display()
            );
            assert!(!g.prims.is_empty(), "{}: nothing drawn", path.display());
            assert_eq!(errors, 0, "{}", path.display());
            seen += 1;
        }
        eprintln!("{seen} files");
    }

    #[test]
    fn segment_clipping() {
        let r = [0.0, 0.0, 10.0, 10.0];
        let (a, b) = clip_segment([-5.0, 5.0], [15.0, 5.0], r).unwrap();
        assert_eq!((a, b), ([0.0, 5.0], [10.0, 5.0]));
        assert!(clip_segment([-5.0, -5.0], [-1.0, 20.0], r).is_none());
        // A polyline leaving and re-entering gives two runs.
        let runs = clip_polyline(
            &[[1.0, 1.0], [20.0, 1.0], [20.0, 5.0], [2.0, 5.0]],
            false,
            r,
        );
        assert_eq!(runs.len(), 2, "{runs:?}");
    }

    #[test]
    fn polygon_clipping() {
        let r = [0.0, 0.0, 10.0, 10.0];
        let sq = [[-5.0, -5.0], [5.0, -5.0], [5.0, 5.0], [-5.0, 5.0]];
        let c = clip_polygon(&sq, r);
        let (lo, hi) = c
            .iter()
            .fold(([f64::MAX; 2], [f64::MIN; 2]), |(lo, hi), p| {
                (
                    [lo[0].min(p[0]), lo[1].min(p[1])],
                    [hi[0].max(p[0]), hi[1].max(p[1])],
                )
            });
        assert_eq!((lo, hi), ([0.0, 0.0], [5.0, 5.0]));
        assert!(clip_polygon(&[[20.0, 20.0], [30.0, 20.0], [30.0, 30.0]], r).is_empty());
    }

    #[test]
    fn mtext_paragraph_codes_do_not_leak_and_tabs_use_stops() {
        let l = layout_mtext(
            "Title\\P\\pl0.9,t8.4,12;Swiss Light\t\\fArial|b0;abc\tdef\\PNext",
            0.3,
        );
        assert_eq!(l.len(), 3, "{l:?}");
        let second = &l[1].segs;
        assert_eq!(second.len(), 3, "{second:?}");
        // The paragraph's left indent (`l0.9`) applies to every line of it.
        assert!((second[0].x - 0.9).abs() < 1e-9, "{second:?}");
        assert_eq!(second[1].x, 8.4);
        assert_eq!(second[2].x, 12.0);
        assert_eq!(second[1].text, "abc");
        assert!(
            l.iter()
                .all(|l| l.segs.iter().all(|r| !r.text.contains(';')))
        );
    }

    #[test]
    fn mtext_height_changes_and_percent_codes() {
        let l = layout_mtext("{\\H0.5x;small} big %%c10%%d", 2.0);
        let r = &l[0].segs;
        assert_eq!((r[0].height, r[0].text.as_str()), (1.0, "small"));
        assert_eq!((r[1].height, r[1].text.as_str()), (2.0, " big Ø10°"));
        assert_eq!(l[0].height, 2.0);
    }

    #[test]
    fn mtext_font_codes() {
        let l = layout_mtext("a\\fSwis721 BT|b1|i1|c0|p34;b{\\Ftxt.shx|c1;c}d", 1.0);
        let r = &l[0].segs;
        assert_eq!(r.len(), 4, "{r:?}");
        assert_eq!(r[0].font, None);
        let f = r[1].font.as_ref().unwrap();
        assert_eq!(
            (f.name.as_str(), f.bold, f.italic),
            ("Swis721 BT", true, true)
        );
        assert_eq!(r[2].font.as_ref().unwrap().name, "txt.shx");
        // The group ends: back to the font before it.
        assert_eq!(r[3].font.as_ref().unwrap().name, "Swis721 BT");
    }

    #[test]
    fn loops_sharing_an_edge_are_not_nested() {
        // The two halves of a circle: the second loop's first point is on
        // the first loop's boundary, which says nothing about containment.
        let right = vec![[0.0, -1.0], [1.0, -1.0], [1.0, 1.0], [0.0, 1.0]];
        let left = vec![[0.0, 1.0], [-1.0, 1.0], [-1.0, -1.0], [0.0, -1.0]];
        let r = hatch_regions(vec![right, left], 0);
        assert_eq!(r.len(), 2);
        assert!(r.iter().all(|p| p.holes.is_empty()));
    }

    #[test]
    fn a_loop_touching_the_outline_from_inside_is_still_an_island() {
        // A door cut out of a body, sharing a corner with the outline.
        let body = vec![[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]];
        let door = vec![[0.0, 0.0], [4.0, 1.0], [4.0, 4.0], [1.0, 4.0]];
        let r = hatch_regions(vec![body, door], 0);
        assert_eq!(r.len(), 1);
        assert_eq!(r[0].holes.len(), 1);
    }

    #[test]
    fn hatch_regions_by_style() {
        let sq = |x: f64, y: f64, w: f64| vec![[x, y], [x + w, y], [x + w, y + w], [x, y + w]];
        // An outer square, an island in it, and a square inside the island.
        let loops = vec![sq(0.0, 0.0, 10.0), sq(2.0, 2.0, 6.0), sq(4.0, 4.0, 2.0)];
        // Normal: the outer with its island as a hole, and the inner square.
        let normal = hatch_regions(loops.clone(), 0);
        assert_eq!(normal.len(), 2);
        assert_eq!(normal.iter().map(|p| p.holes.len()).sum::<usize>(), 1);
        // Outer: only the outermost, with its island.
        let outer = hatch_regions(loops.clone(), 1);
        assert_eq!((outer.len(), outer[0].holes.len()), (1, 1));
        // Ignore: the outermost alone.
        let ign = hatch_regions(loops, 2);
        assert_eq!((ign.len(), ign[0].holes.len()), (1, 0));
    }

    #[test]
    fn hatch_triangulation_covers_the_area_minus_the_hole() {
        let polys = vec![HatchPoly {
            outer: vec![[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]],
            holes: vec![vec![[4.0, 4.0], [6.0, 4.0], [6.0, 6.0], [4.0, 6.0]]],
        }];
        let h = HatchData::new(polys, true, Vec::new(), None);
        let area: f64 = h
            .tris
            .iter()
            .map(|t| {
                ((t[1][0] - t[0][0]) * (t[2][1] - t[0][1])
                    - (t[2][0] - t[0][0]) * (t[1][1] - t[0][1]))
                    .abs()
                    / 2.0
            })
            .sum();
        assert!((area - 96.0).abs() < 1e-9, "{area}");
    }

    #[test]
    fn pattern_lines_are_clipped_to_the_hole_free_area() {
        let polys = vec![HatchPoly {
            outer: vec![[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]],
            holes: vec![vec![[4.0, 4.0], [6.0, 4.0], [6.0, 6.0], [4.0, 6.0]]],
        }];
        // Horizontal lines 1 apart, through y = 0.5, 1.5, ...
        let fam = HatchLines {
            origin: [0.0, 0.5],
            dir: [1.0, 0.0],
            step: [0.0, 1.0],
            dashes: Vec::new(),
        };
        let h = HatchData::new(polys, false, vec![fam.clone()], None);
        let segs = pattern_segments(&h, &fam, [-1.0, -1.0, 11.0, 11.0], 100).unwrap();
        // 10 lines; the two through the hole (y = 4.5, 5.5) are split in two.
        assert_eq!(segs.len(), 12, "{segs:?}");
        let total: f64 = segs.iter().map(|(s, _)| s[1][0] - s[0][0]).sum();
        assert!((total - (10.0 * 10.0 - 2.0 * 2.0)).abs() < 1e-9, "{total}");
        // Too many lines for the allowance.
        assert!(pattern_segments(&h, &fam, [-1.0, -1.0, 11.0, 11.0], 3).is_none());
    }

    #[test]
    fn touching_boundaries_chain_into_one_loop() {
        // Two squares sharing the corner (10,10), stored as 8 separate
        // segments in scrambled order and direction: one boundary.
        let seg = |a: P, b: P| vec![a, b];
        let pieces = vec![
            seg([10.0, 10.0], [20.0, 10.0]),
            seg([0.0, 10.0], [0.0, 0.0]),
            seg([20.0, 20.0], [10.0, 20.0]),
            seg([10.0, 0.0], [10.0, 10.0]),
            seg([20.0, 10.0], [20.0, 20.0]),
            seg([0.0, 0.0], [10.0, 0.0]),
            seg([10.0, 20.0], [10.0, 10.0]),
            seg([10.0, 10.0], [0.0, 10.0]),
        ];
        let loops = chain_segments(pieces);
        assert_eq!(loops.len(), 1, "{loops:?}");
        assert_eq!(loops[0].len(), 9);
        // Closed, and every unit edge was walked once.
        assert_eq!(loops[0][0], loops[0][8]);
    }

    #[test]
    fn separate_boundaries_stay_separate() {
        let sq = |x: f64| {
            vec![
                vec![[x, 0.0], [x + 1.0, 0.0]],
                vec![[x + 1.0, 0.0], [x + 1.0, 1.0]],
                vec![[x + 1.0, 1.0], [x, 1.0]],
                vec![[x, 1.0], [x, 0.0]],
            ]
        };
        let mut pieces = sq(0.0);
        pieces.extend(sq(5.0));
        assert_eq!(chain_segments(pieces).len(), 2);
    }

    #[test]
    fn slab_fill_handles_self_touching_boundaries() {
        let area = |t: &[[P; 3]]| -> f64 {
            t.iter()
                .map(|t| {
                    ((t[1][0] - t[0][0]) * (t[2][1] - t[0][1])
                        - (t[2][0] - t[0][0]) * (t[1][1] - t[0][1]))
                        .abs()
                        / 2.0
                })
                .sum()
        };
        // Two squares sharing a corner, as one ring: area 200.
        let ring = vec![
            [0.0, 0.0],
            [10.0, 0.0],
            [10.0, 10.0],
            [20.0, 10.0],
            [20.0, 20.0],
            [10.0, 20.0],
            [10.0, 10.0],
            [0.0, 10.0],
        ];
        let mut t = Vec::new();
        slab_fill(&[&ring], &mut t);
        assert!((area(&t) - 200.0).abs() < 1e-9, "{}", area(&t));
        // A slit (an edge walked out and back) removes nothing.
        let slit = vec![
            [0.0, 0.0],
            [10.0, 0.0],
            [10.0, 4.0],
            [5.0, 4.0],
            [10.0, 4.0],
            [10.0, 10.0],
            [0.0, 10.0],
        ];
        let mut t = Vec::new();
        slab_fill(&[&slit], &mut t);
        assert!((area(&t) - 100.0).abs() < 1e-9, "{}", area(&t));
    }

    #[test]
    fn unchainable_paths_become_a_soup_that_fills_by_edges() {
        // A square whose right side is two overlapping collinear edges with
        // mismatched ends (as in a real file): not a clean chain.
        let seg = |a: P, b: P| vec![a, b];
        let pieces = vec![
            seg([0.0, 0.0], [10.0, 0.0]),
            seg([0.0, 10.0], [0.0, 0.0]),
            seg([10.0, 10.0], [0.0, 10.0]),
            seg([10.0, 0.0], [10.0, 6.0]),
            seg([10.0, 4.0], [10.0, 10.0]),
        ];
        let rings = path_rings(pieces);
        assert_eq!(rings.len(), 1);
        assert!(rings[0].iter().any(|p| p[0].is_nan()), "{rings:?}");
        let mut t = Vec::new();
        slab_fill(&[&rings[0]], &mut t);
        let area: f64 = t
            .iter()
            .map(|t| {
                ((t[1][0] - t[0][0]) * (t[2][1] - t[0][1])
                    - (t[2][0] - t[0][0]) * (t[1][1] - t[0][1]))
                    .abs()
                    / 2.0
            })
            .sum();
        // The whole square, with no invented slanted edges.
        assert!((area - 100.0).abs() < 1e-9, "{area}");
    }

    #[test]
    fn overlapping_pieces_count_once_but_slits_cancel() {
        let area = |t: &[[P; 3]]| -> f64 {
            t.iter()
                .map(|t| {
                    ((t[1][0] - t[0][0]) * (t[2][1] - t[0][1])
                        - (t[2][0] - t[0][0]) * (t[1][1] - t[0][1]))
                        .abs()
                        / 2.0
                })
                .sum()
        };
        // Pieces in no consistent direction (both vertical sides run down),
        // the right side as two overlapping pieces.
        let ring = vec![
            [0.0, 10.0],
            [0.0, 0.0],
            [f64::NAN, f64::NAN],
            [0.0, 0.0],
            [10.0, 0.0],
            [f64::NAN, f64::NAN],
            [10.0, 10.0],
            [10.0, 4.0],
            [f64::NAN, f64::NAN],
            [10.0, 6.0],
            [10.0, 0.0],
            [f64::NAN, f64::NAN],
            [10.0, 10.0],
            [0.0, 10.0],
        ];
        let mut t = Vec::new();
        slab_fill(&[&ring], &mut t);
        assert!((area(&t) - 100.0).abs() < 1e-6, "{}", area(&t));
        // An edge out and back (a slit) cancels: the strip it cuts is empty.
        let slit = vec![
            [0.0, 0.0],
            [10.0, 0.0],
            [10.0, 10.0],
            [0.0, 10.0],
            [0.0, 0.0],
            [f64::NAN, f64::NAN],
            [5.0, 2.0],
            [5.0, 6.0],
            [f64::NAN, f64::NAN],
            [5.0, 6.0],
            [5.0, 2.0],
        ];
        let mut t = Vec::new();
        slab_fill(&[&slit], &mut t);
        // Zero-width: the area is the square's, and nothing odd happens.
        assert!((area(&t) - 100.0).abs() < 1e-6, "{}", area(&t));
    }

    #[test]
    fn object_tree_covers_layouts_blocks_tables_and_objects() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../corpus/libredwg/example_2000.dwg");
        let Ok(doc) = Document::open(&path, &[], None) else {
            return;
        };
        let t = doc.tree(&|_| String::new(), &[]);
        let labels: Vec<&str> = t.roots.iter().map(|&r| t.nodes[r].label.as_str()).collect();
        assert!(labels[0].starts_with("Header"), "{labels:?}");
        assert!(
            labels.iter().any(|l| l.starts_with("Layouts")),
            "{labels:?}"
        );
        assert!(
            labels.iter().any(|l| l.starts_with("Resources")),
            "{labels:?}"
        );
        assert!(labels.iter().any(|l| l.starts_with("Tables")), "{labels:?}");
        assert!(
            labels.iter().any(|l| l.starts_with("Objects")),
            "{labels:?}"
        );
        // Every entity of the model layout is in the tree under it, once.
        let g = doc.build(0);
        let layouts = t
            .roots
            .iter()
            .find(|&&r| t.nodes[r].label.starts_with("Layouts"))
            .unwrap();
        let model = &t.nodes[t.nodes[*layouts].children[0]];
        let in_tree: usize = model
            .children
            .iter()
            .map(|&grp| t.nodes[grp].children.len())
            .sum();
        assert!(in_tree > 0);
        assert!(in_tree >= g.layer_counts.iter().sum::<usize>().min(in_tree));
        // Rows that stand for an object carry its handle, and it exists.
        for n in &t.nodes {
            if let Some(h) = n.handle {
                assert!(doc.object(h).is_some() || n.label.contains("  "), "{h:X}");
            }
        }
    }

    #[test]
    fn selecting_a_block_finds_the_inserts_that_draw_it() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../corpus/libredwg/example_2018.dwg");
        let Ok(doc) = Document::open(&path, &[], None) else {
            return;
        };
        let g = doc.build(0);
        let tops: HashSet<u64> = g.prims.iter().map(|p| p.entity).collect();
        let used = doc.blocks_used(&tops);
        assert!(!used.is_empty());
        // Every block drawn is used by at least one top-level entity, and
        // those entities are INSERTs or dimensions.
        let mut checked = 0;
        for &b in used.iter().take(20) {
            let users = doc.block_users(b, &tops);
            assert!(!users.is_empty(), "block {b:X} is drawn but has no user");
            for u in users {
                let o = doc.object(u).unwrap();
                assert!(
                    matches!(
                        o.data,
                        ObjectData::Insert(_)
                            | ObjectData::Minsert(_)
                            | ObjectData::Dimension(_)
                            | ObjectData::Table(_)
                    ),
                    "{}",
                    o.type_name
                );
            }
            checked += 1;
        }
        assert!(checked > 0);
        // The leaf entities drawn through blocks are the prims' sources.
        assert!(g.prims.iter().any(|p| p.source != p.entity));
    }

    #[test]
    fn load_progress_only_moves_forward() {
        let p = LoadProgress::default();
        let mut last = -1.0f32;
        let mut seen = Vec::new();
        for (step, done, total) in [
            (LoadStep::Reading, 0, 1),
            (LoadStep::Container, 0, 1),
            (LoadStep::Sections, 0, 1),
            (LoadStep::Objects, 0, 1000),
            (LoadStep::Objects, 500, 1000),
            (LoadStep::Objects, 1000, 1000),
            (LoadStep::Indexing, 0, 1),
            (LoadStep::Geometry, 0, 1),
            (LoadStep::Done, 1, 1),
        ] {
            p.set(step, done, total);
            let (label, f, counts) = p.snapshot();
            assert!(f >= last, "{label}: {f} < {last}");
            assert!((0.0..=1.0).contains(&f));
            last = f;
            seen.push((label, counts));
        }
        // Object decoding reports its own counts.
        assert!(
            seen.iter()
                .any(|(l, c)| *l == "Decoding objects" && *c == Some((500, 1000)))
        );
        assert_eq!(last, 1.0);
    }

    #[test]
    fn real_files_report_progress_while_loading() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../corpus/libredwg/example_2000.dwg");
        let p = LoadProgress::default();
        let Ok(doc) = Document::open(&path, &[], Some(&p)) else {
            return;
        };
        assert!(doc.file_bytes > 0);
        // After loading, the last thing reported is the indexing step.
        let (_, f, _) = p.snapshot();
        assert!(f >= 0.80, "{f}");
    }

    /// A large drawing's raw objects (86 MB for a 950k-object file) are not
    /// kept once decoded, and the DWG it writes is unchanged by that.
    #[test]
    fn opened_dwg_keeps_no_raw_objects_and_writes_the_same() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../corpus/libredwg/example_2007.dwg");
        let Ok(file) = std::fs::read(&path) else {
            return;
        };
        let doc = Document::open(&path, &[], None).expect("opens");
        let raw = Drawing::from_bytes(&file).expect("decodes");
        let objects = &doc.drawing.sections.objects;
        assert!(
            objects.len() * 100 < raw.sections.objects.len(),
            "kept {} of {} raw object bytes",
            objects.len(),
            raw.sections.objects.len()
        );
        assert!(
            objects.capacity() <= 4096,
            "capacity {}",
            objects.capacity()
        );
        assert_eq!(
            doc.drawing.to_bytes().expect("writes"),
            raw.to_bytes().expect("writes")
        );
    }

    #[test]
    fn statistics_count_every_entity_once() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../corpus/libredwg/example_2000.dwg");
        let Ok(doc) = Document::open(&path, &[], None) else {
            return;
        };
        let t = doc.tree(&|_| String::new(), &[Some([0.0, 0.0, 10.0, 5.0])]);
        let stats = *t
            .roots
            .iter()
            .find(|&&r| t.nodes[r].label == "Statistics")
            .expect("statistics root");
        let child = |parent: usize, prefix: &str| -> usize {
            *t.nodes[parent]
                .children
                .iter()
                .find(|&&c| t.nodes[c].label.starts_with(prefix))
                .unwrap_or_else(|| panic!("no {prefix} under {}", t.nodes[parent].label))
        };
        let entities = child(stats, "Entities");
        let total = doc
            .drawing
            .objects
            .iter()
            .filter(|o| o.common.is_entity())
            .count();
        assert_eq!(t.nodes[entities].label, format!("Entities ({total})"));
        // The three groups account for the same entities, row by row.
        let sum = |group: usize| -> usize {
            t.nodes[group]
                .children
                .iter()
                .map(|&r| {
                    t.nodes[r]
                        .label
                        .rsplit(": ")
                        .next()
                        .and_then(|n| n.parse::<usize>().ok())
                        .unwrap()
                })
                .sum()
        };
        let all = sum(child(entities, "All entities by type"));
        let lay = sum(child(entities, "In layouts"));
        let blk = sum(child(entities, "In block definitions"));
        assert_eq!(all, total);
        assert_eq!(lay + blk, total);
        // Rows are sorted by count, largest first.
        let rows: Vec<usize> = t.nodes[child(entities, "All entities by type")]
            .children
            .iter()
            .map(|&r| {
                t.nodes[r]
                    .label
                    .rsplit(": ")
                    .next()
                    .unwrap()
                    .parse()
                    .unwrap()
            })
            .collect();
        assert!(rows.windows(2).all(|w| w[0] >= w[1]), "{rows:?}");
        // Extents list the drawn size of each layout.
        let ex = child(stats, "Extents");
        let drawn: Vec<&str> = t.nodes[ex]
            .children
            .iter()
            .map(|&c| t.nodes[c].label.as_str())
            .filter(|l| l.starts_with("Drawn in"))
            .collect();
        assert_eq!(drawn.len(), doc.layouts.len());
        assert!(drawn[0].contains("size 10.000 × 5.000"), "{drawn:?}");
    }

    #[test]
    fn ellipse_minor_axis_follows_the_extrusion() {
        let p = |x, y, z| Point3 { x, y, z };
        let top = |ext: Point3| {
            // A quarter arc from the major axis end, the first quadrant.
            let (pts, full) = ellipse_points(
                p(0.0, 0.0, 0.0),
                p(10.0, 0.0, 0.0),
                ext,
                0.5,
                0.0,
                std::f64::consts::FRAC_PI_2,
            );
            assert!(!full);
            *pts.last().unwrap()
        };
        // Extrusion +Z: the arc ends at the +minor point (0, +5).
        let up = top(p(0.0, 0.0, 1.0));
        assert!(up[0].abs() < 1e-9 && (up[1] - 5.0).abs() < 1e-9, "{up:?}");
        // Extrusion -Z: the same parameters end at (0, -5), not mirrored
        // in the major direction.
        let down = top(p(0.0, 0.0, -1.0));
        assert!(
            down[0].abs() < 1e-9 && (down[1] + 5.0).abs() < 1e-9,
            "{down:?}"
        );
        // A full ellipse is closed either way.
        let (_, full) = ellipse_points(
            p(0.0, 0.0, 0.0),
            p(1.0, 0.0, 0.0),
            p(0.0, 0.0, -1.0),
            1.0,
            0.0,
            TAU,
        );
        assert!(full);
    }

    #[test]
    fn insert3_matches_the_planar_insert_for_a_z_extrusion() {
        let a = Affine::insert([1.0, 2.0], [10.0, 20.0], [2.0, 3.0], 0.5);
        let b = Affine::insert3(
            [1.0, 2.0, 0.0],
            [10.0, 20.0, 0.0],
            [2.0, 3.0, 1.0],
            0.5,
            [1.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            [0.0, 0.0, 1.0],
        );
        for p in [[0.0, 0.0], [3.0, -4.0]] {
            let (u, v) = (a.apply(p), b.apply(p));
            assert!((u[0] - v[0]).abs() < 1e-12 && (u[1] - v[1]).abs() < 1e-12);
        }
    }

    #[test]
    fn a_tilted_extrusion_carries_depth_into_the_plan() {
        // Extrusion along +X: the block's Z axis lies along world X... the
        // block's x axis (OCS x) becomes -Y or Y, and a point at z = 1 moves
        // along the normal.
        let (ax, ay) = ocs_axes(Point3 {
            x: 1.0,
            y: 0.0,
            z: 0.0,
        });
        let m = Affine::insert3(
            [0.0; 3],
            [0.0; 3],
            [1.0, 1.0, 1.0],
            0.0,
            ax,
            ay,
            [1.0, 0.0, 0.0],
        );
        let p = m.apply3([0.0, 0.0, 2.0]);
        assert!((p[0] - 2.0).abs() < 1e-12 && p[1].abs() < 1e-12 && p[2].abs() < 1e-12);
    }

    #[test]
    fn view_angles() {
        let near = |a: [f64; 3], b: [f64; 3]| a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-9);
        // Plan: x right, y up, depth along z.
        let top = Affine::view(0.0, 90.0);
        assert!(near(top.apply3([1.0, 2.0, 3.0]), [1.0, 2.0, 3.0]));
        // Front: x right, z up, depth toward -y.
        let front = Affine::view(0.0, 0.0);
        assert!(near(front.apply3([1.0, 2.0, 3.0]), [1.0, 3.0, -2.0]));
        // Right (camera on +x): the world's y points right.
        let right = Affine::view(90.0, 0.0);
        assert!(near(right.apply3([0.0, 1.0, 0.0]), [1.0, 0.0, 0.0]));
    }

    #[test]
    fn unproject_at_height_finds_the_point_on_the_plane() {
        // A point far from the origin on the plane Z = 2, seen tilted: the
        // line of sight through its screen position meets the plane there.
        for (az, el) in [(0.0, 90.0), (315.0, 35.264), (123.0, 20.0)] {
            let v = Affine::view(az, el);
            let w = [38000.0, 32000.0, 2.0];
            let p = v.apply3(w);
            let back = v.unproject_at_height([p[0], p[1]], 2.0).unwrap();
            assert!(
                back.iter().zip(w).all(|(x, y)| (x - y).abs() < 1e-6),
                "{az} {el}: {back:?}"
            );
        }
        // Looking along the plane there is no intersection.
        assert!(
            Affine::view(0.0, 0.0)
                .unproject_at_height([0.0, 0.0], 2.0)
                .is_none()
        );
    }

    #[test]
    fn unproject_inverts_a_view() {
        for (az, el) in [(0.0, 90.0), (315.0, 35.264), (123.0, -20.0), (270.0, 0.0)] {
            let v = Affine::view(az, el);
            let w = [12.5, -3.0, 7.25];
            let p = v.apply3(w);
            let back = v.unproject([p[0], p[1]], p[2]);
            for k in 0..3 {
                assert!((back[k] - w[k]).abs() < 1e-9, "{az} {el} {k}");
            }
        }
    }
}

#[cfg(test)]
mod hatch_azimuth_tests {
    use super::*;

    /// The gores of `balloon_gores.dwg` are faces of analytic spheres, cones
    /// and tori. Kept with the seam walked out and back in their boundary, the
    /// fill spilled across the neighbouring gore; with only the cycle the
    /// shaded model stays under 340,000 triangles.
    #[test]
    fn the_balloon_gores_of_an_analytic_surface_keep_only_their_cycle() {
        let path =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/balloon_gores.dwg");
        let doc = Document::open(&path, &[], None).unwrap();
        let g = doc.build_view(0, &Affine::view(-35.0, 25.0), true, false, true);
        let Some(world) = g.world else {
            panic!("a shaded view has no world scene");
        };
        let n = world.scene.tris.len();
        assert!(
            n < 340_000,
            "{n} triangles: the gores spill over each other"
        );
    }

    /// The solids of `global_material_solid.dwg` are on a red layer and use a
    /// black material, while each face has the Global material (no colour). The
    /// faces keep the layer's red instead of the solid's black.
    #[test]
    fn a_face_with_the_global_material_keeps_the_entity_colour() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/data/global_material_solid.dwg");
        let doc = Document::open(&path, &[], None).unwrap();
        let g = doc.build_view(0, &Affine::view(-35.0, 25.0), true, false, true);
        let Some(world) = g.world else {
            panic!("a shaded view has no world scene");
        };
        // The spoiler's three solids that are drawn (1E2B, 1E3E, 1E50).
        let spoiler: Vec<u32> = world
            .scene
            .tris
            .iter()
            .filter(|t| matches!(world.scene.source_of(t), 0x1E2B | 0x1E3E | 0x1E50))
            .map(|t| t.rgb())
            .collect();
        assert!(!spoiler.is_empty(), "the spoiler's triangles are drawn");
        for base in spoiler {
            let (r, g, b) = ((base >> 16) & 255, (base >> 8) & 255, base & 255);
            assert!(
                r > 2 * g && r > 2 * b,
                "spoiler face is {base:06X}, not red"
            );
        }
    }

    /// The materials of `textured_materials.dwg` have grey diffuse colours and
    /// texture maps from the AutoCAD library. Each takes its texture's family
    /// colour (tile for the floor, wood for the shelves), not the grey.
    #[test]
    fn a_textured_material_takes_its_texture_family_colour() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/data/textured_materials.dwg");
        let doc = Document::open(&path, &[], None).unwrap();
        assert_eq!(doc.materials.get(&0x7E1), Some(&0xB0704F), "piso: tile");
        assert_eq!(
            doc.materials.get(&0x893),
            Some(&0x9A6B3E),
            "divisiones: red birch"
        );
        assert_eq!(
            doc.materials.get(&0x1023),
            Some(&0x9A6B3E),
            "mueble-cds: rose myrtle"
        );
        assert_eq!(
            doc.materials.get(&0x1133),
            Some(&0x808080),
            "monitor: a BMP outside the library keeps its diffuse"
        );
    }

    /// A hatch of overlapping loops (`overlapping_hatch.dwg`) fills the same
    /// area at every azimuth of a plan view.
    #[test]
    fn a_hatch_fills_the_same_whatever_the_azimuth() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/data/overlapping_hatch.dwg");
        let doc = Document::open(&path, &[], None).unwrap();
        let mut areas = Vec::new();
        for az in (0..180).step_by(5) {
            let g = doc.build_view(0, &Affine::view(az as f64, 90.0), false, false, false);
            let mut area = 0.0;
            for p in g.prims.iter().filter(|p| p.source == 0x7B5A) {
                if let Shape::Hatch(h) = &p.shape {
                    for t in &h.tris {
                        area += ((t[1][0] - t[0][0]) * (t[2][1] - t[0][1])
                            - (t[2][0] - t[0][0]) * (t[1][1] - t[0][1]))
                            .abs()
                            / 2.0;
                    }
                }
            }
            areas.push(area);
        }
        let (lo, hi) = areas
            .iter()
            .fold((f64::MAX, 0.0f64), |(l, h), &a| (l.min(a), h.max(a)));
        assert!(hi > 0.0 && (hi - lo) / hi < 1e-3, "{areas:?}");
    }

    /// The flat shapes made by turning a recording match a walk at the new
    /// angle (`DWG_TURN_DIR` adds a folder of drawings to the corpus).
    #[test]
    fn turned_shapes_match_a_walk() {
        let mut dirs =
            vec![std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../corpus/libredwg")];
        if let Some(d) = std::env::var_os("DWG_TURN_DIR") {
            dirs.push(d.into());
        }
        let near = |a: f64, b: f64, tol: f64| (a - b).abs() <= tol || (a.is_nan() && b.is_nan());
        for dir in dirs {
            let Ok(rd) = std::fs::read_dir(&dir) else {
                continue;
            };
            for f in rd.flatten() {
                let path = f.path();
                if !path
                    .extension()
                    .and_then(|e| e.to_str())
                    .is_some_and(|e| e.eq_ignore_ascii_case("dwg"))
                {
                    continue;
                }
                let Ok(doc) = Document::open(&path, &[], None) else {
                    continue;
                };
                let Some(l) = doc.layouts.first() else {
                    continue;
                };
                let block = l.block;
                let name = path.file_name().unwrap().to_string_lossy().to_string();
                for shaded in [true, false] {
                    let Some(t) = doc.turn_template(block, shaded) else {
                        eprintln!("{name}: no template (shaded {shaded})");
                        continue;
                    };
                    for (az, el) in [(0.0, 90.0), (120.0, 25.0), (200.0, 60.0), (10.0, -30.0)] {
                        let v = Affine::view(az, el);
                        let direct = doc
                            .build_block_walk(
                                block, false, None, &v, shaded, false, true, false, false,
                            )
                            .0;
                        let scene = doc.world_scene(block, false, shaded);
                        let turned = t.project(scene, &v);
                        assert_eq!(
                            direct.prims.len(),
                            turned.prims.len(),
                            "{name} {az},{el}: prim count"
                        );
                        let ext = direct
                            .bounds
                            .map_or(1.0, |b| (b[2] - b[0]).max(b[3] - b[1]))
                            .max(1.0);
                        let tol = 1e-6 * ext;
                        let mut worst = 0.0f64;
                        for (i, (a, b)) in direct.prims.iter().zip(&turned.prims).enumerate() {
                            let ctx = format!(
                                "{name} {az},{el} prim {i} ({}, entity {:X}, source {:X})",
                                match &a.shape {
                                    Shape::Poly { pts, .. } => format!("poly of {}", pts.len()),
                                    Shape::Fill(_) => "fill".into(),
                                    Shape::Point(_) => "point".into(),
                                    Shape::Text(t) => format!("text {:?}", t.text),
                                    Shape::Hatch(_) => "hatch".into(),
                                    Shape::Ray { .. } => "ray".into(),
                                },
                                a.entity,
                                a.source
                            );
                            let mut pts_eq = |x: &[P], y: &[P]| {
                                assert_eq!(x.len(), y.len(), "{ctx}: point count");
                                for (p, q) in x.iter().zip(y) {
                                    for k in 0..2 {
                                        worst = worst.max((p[k] - q[k]).abs());
                                        assert!(near(p[k], q[k], tol), "{ctx}: {p:?} vs {q:?}");
                                    }
                                }
                            };
                            match (&a.shape, &b.shape) {
                                (
                                    Shape::Poly { pts: x, closed: c1 },
                                    Shape::Poly { pts: y, closed: c2 },
                                ) => {
                                    assert_eq!(c1, c2, "{ctx}");
                                    pts_eq(x, y)
                                }
                                (Shape::Fill(x), Shape::Fill(y)) => pts_eq(x, y),
                                (Shape::Point(x), Shape::Point(y)) => pts_eq(&[*x], &[*y]),
                                (
                                    Shape::Ray {
                                        origin: o1,
                                        dir: d1,
                                        ..
                                    },
                                    Shape::Ray {
                                        origin: o2,
                                        dir: d2,
                                        ..
                                    },
                                ) => {
                                    pts_eq(&[*o1], &[*o2]);
                                    pts_eq(&[*d1], &[*d2]);
                                }
                                (Shape::Text(x), Shape::Text(y)) => {
                                    pts_eq(&[x.pos], &[y.pos]);
                                    assert!(
                                        near(x.height, y.height, tol),
                                        "{ctx}: height {} vs {}",
                                        x.height,
                                        y.height
                                    );
                                    let dr =
                                        (x.rotation - y.rotation).rem_euclid(std::f64::consts::TAU);
                                    assert!(
                                        dr < 1e-6 || std::f64::consts::TAU - dr < 1e-6,
                                        "{ctx}: rotation {} vs {}",
                                        x.rotation,
                                        y.rotation
                                    );
                                }
                                (Shape::Hatch(x), Shape::Hatch(y)) => {
                                    // Triangulating in the view and moving the triangles
                                    // may split a degenerate region differently: the
                                    // area covered is what has to agree.
                                    let area = |h: &HatchData| -> f64 {
                                        h.tris
                                            .iter()
                                            .map(|t| {
                                                ((t[1][0] - t[0][0]) * (t[2][1] - t[0][1])
                                                    - (t[2][0] - t[0][0]) * (t[1][1] - t[0][1]))
                                                    .abs()
                                                    / 2.0
                                            })
                                            .sum()
                                    };
                                    let (ax, ay) = (area(x), area(y));
                                    if x.tris.len() != y.tris.len() {
                                        eprintln!(
                                            "{ctx}: {} vs {} triangles, area {ax:.4e} vs {ay:.4e}",
                                            x.tris.len(),
                                            y.tris.len()
                                        );
                                    }
                                    if (ax - ay).abs() > 0.05 * ax.max(ay) + 1e-5 * ext * ext {
                                        // Overlapping loops: even-odd regions are a judgement.
                                        eprintln!("{ctx}: hatch area {ax} vs {ay}");
                                    }
                                    assert!(
                                        x.lines.len() == y.lines.len(),
                                        "{ctx}: families {:?} vs {:?}",
                                        x.lines,
                                        y.lines
                                    );
                                    // Grouping loops into outer and islands is a guess for
                                    // overlapping loops: compared only when it agrees.
                                    if x.polys.len() == y.polys.len() {
                                        // Each view cleans and drops loops its own way
                                        // (thresholds are in view units, and a plane seen
                                        // at a slant is small): the extent is only reported.
                                        if (0..4).any(|k| !near(a.bbox[k], b.bbox[k], 1e-3 * ext)) {
                                            eprintln!(
                                                "{ctx}: hatch box {:?} vs {:?}",
                                                a.bbox, b.bbox
                                            );
                                        }
                                    } else {
                                        eprintln!(
                                            "{ctx}: {} vs {} regions",
                                            x.polys.len(),
                                            y.polys.len()
                                        );
                                    }
                                    for (p, q) in x.lines.iter().zip(&y.lines) {
                                        pts_eq(
                                            &[p.origin, p.dir, p.step],
                                            &[q.origin, q.dir, q.step],
                                        );
                                    }
                                }
                                // A hatch too degenerate to triangulate shows its
                                // outline instead, in one view and not in another.
                                (Shape::Hatch(_), Shape::Poly { .. })
                                | (Shape::Poly { .. }, Shape::Hatch(_)) => {
                                    eprintln!("{ctx}: hatch against its outline");
                                    continue;
                                }
                                _ => panic!("{ctx}: different shapes"),
                            }
                            // The recorded points lifted to the drawing and seen
                            // through the view are where the walk put them (how
                            // the GPU turns them).
                            if let (Shape::Poly { pts: x, .. } | Shape::Fill(x), Some(l)) =
                                (&a.shape, t.lift_of(i))
                                && let Shape::Poly { pts: rec, .. } | Shape::Fill(rec) =
                                    &t.prims()[i].shape
                            {
                                let lifted: Vec<P> = rec
                                    .iter()
                                    .map(|&q| {
                                        let w = v.apply3(l.at(q));
                                        [w[0], w[1]]
                                    })
                                    .collect();
                                pts_eq(x, &lifted);
                            }
                            assert_eq!(
                                (a.layer, a.color, a.entity, a.source),
                                (b.layer, b.color, b.entity, b.source),
                                "{ctx}"
                            );
                        }
                        eprintln!(
                            "{name:<32} shaded {shaded:<5} {az:>5},{el:>4}: {} prims, worst {worst:.2e}",
                            direct.prims.len()
                        );
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod solid_memo_tests {
    use super::*;

    fn solids_doc() -> Document {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/data/global_material_solid.dwg");
        Document::open(&path, &[], None).expect("opens")
    }

    /// A solid's triangles as the walk had them made, one at a time.
    fn shade_serially(b: &mut Builder, tris: &[crate::shade::Tri], look: &Look) {
        let entity_material = b.cur_material;
        for t in tris {
            b.cur_material = t.material.or(entity_material);
            b.shade_tri_smooth(t.p, t.vn.unwrap_or([t.n; 3]), look, t.color);
        }
        b.cur_material = entity_material;
    }

    /// A solid big enough to be made in parallel parts: its first triangles
    /// too small to keep (the origin comes later), materials and colours
    /// varying, some corners with normals and some without.
    fn heavy_solid(doc: &Document) -> Vec<crate::shade::Tri> {
        let material = doc.materials.keys().next().copied().unwrap_or(0x4D);
        (0..2 * PAR_CAPTURE + 777)
            .map(|i| {
                let x = i as f64 * 0.37 + 1234.5;
                let size = if i < 5 { 1e-6 } else { 0.5 + (i % 7) as f64 };
                let n = [0.0, (i as f64).sin(), (i as f64).cos()];
                crate::shade::Tri {
                    p: [
                        [x, 2.0, -3.0],
                        [x + size, 2.0, -3.0],
                        [x, 2.0 + size, (i % 11) as f64],
                    ],
                    n,
                    vn: (i % 3 == 0).then_some([n, [1.0, 0.0, 0.0], [0.0, 0.0, -1.0]]),
                    color: (i % 5 == 0).then_some(1 + (i % 250) as u32),
                    material: (i % 4 == 0).then_some(material),
                }
            })
            .collect()
    }

    /// Made in parallel parts or one at a time, a heavy solid gives the same
    /// triangles, runs (names and origins), entity keys and box: with an
    /// origin every part shares and with the capture's own.
    #[test]
    fn a_heavy_solid_made_in_parts_is_captured_as_one_at_a_time() {
        let doc = solids_doc();
        let tris = heavy_solid(&doc);
        let xf = Affine {
            a: 0.6,
            b: 0.8,
            c: -0.8,
            d: 0.6,
            e: 100.0,
            f: -50.0,
            ..Affine::IDENTITY
        };
        let look = Look {
            layer: 3,
            color: 0x00AB_CDEF,
            top: 0x51,
            source: 0x52,
            xf: &xf,
            dashing: None,
        };
        for origin in [None, Some([90.0, -40.0, 1.0])] {
            let make = |parallel: bool| {
                let mut b = Builder::capturing(&doc, 0, false, true, origin);
                b.min_edge2 = 1e-6;
                b.cur_material = Some(0x99);
                b.cur_alpha = 200;
                // Something captured before, from another entity.
                b.shade_tri(
                    [[0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
                    [0.0, 0.0, 1.0],
                    &Look {
                        top: 0x50,
                        ..look.clone_look()
                    },
                );
                if parallel {
                    b.shade_solid_tris(&tris, &look, Some(0x99));
                } else {
                    shade_serially(&mut b, &tris, &look);
                }
                assert_eq!(b.cur_material, Some(0x99), "the entity's material is back");
                b.capture
            };
            let (one, parts) = (make(false), make(true));
            assert!(
                one.len() > 2 * PAR_CAPTURE,
                "{origin:?}: {} kept",
                one.len()
            );
            assert_eq!(one.tris, parts.tris, "{origin:?}");
            assert_eq!(one.runs, parts.runs, "{origin:?}");
            assert_eq!(one.keys, parts.keys, "{origin:?}");
            assert_eq!((one.lo, one.hi), (parts.lo, parts.hi), "{origin:?}");
        }
    }

    /// A solid whose every triangle is too small to keep sets no origin and
    /// captures nothing, in parts as one at a time.
    #[test]
    fn a_heavy_solid_with_nothing_to_keep_captures_nothing() {
        let doc = solids_doc();
        let tris: Vec<_> = heavy_solid(&doc)
            .into_iter()
            .map(|mut t| {
                t.p[1] = t.p[0];
                t.p[2] = t.p[0];
                t
            })
            .collect();
        let xf = Affine::IDENTITY;
        let look = Look {
            layer: 0,
            color: FOREGROUND,
            top: 1,
            source: 1,
            xf: &xf,
            dashing: None,
        };
        let mut b = Builder::capturing(&doc, 0, false, true, None);
        b.min_edge2 = 1e-6;
        b.shade_solid_tris(&tris, &look, None);
        assert_eq!(b.capture.len(), 0);
        assert!(b.capture.runs.is_empty() && b.capture.keys.is_empty());
        assert!(!b.capture.has_origin());
    }

    fn solids(doc: &Document) -> Vec<&Object> {
        doc.drawing
            .objects
            .iter()
            .filter(|o| behin_dwg::acis::is_modeller_type(&o.type_name))
            .collect()
    }

    /// Past the triangle cache's cap a solid's triangles are not kept, but
    /// their count is: the heaviest-solids listing of `behin-dwg stats` read
    /// it without tessellating every solid a second time.
    #[test]
    fn a_solid_past_the_cache_cap_keeps_its_triangle_count() {
        let doc = solids_doc();
        let list = solids(&doc);
        assert!(!list.is_empty(), "the sample has solids");
        doc.tess_tris
            .store(TESS_CACHE_TRIS, std::sync::atomic::Ordering::Relaxed);
        for o in &list {
            let n = doc.solid_tris(o).len();
            let h = o.handle.value;
            assert!(
                !doc.tess_cache.lock().unwrap().contains_key(&h),
                "{h:X}: the cache is full, its triangles are not kept"
            );
            assert_eq!(doc.solid_tri_count(o), n, "{h:X}");
            // Read from what was kept, not made again.
            doc.tess_counts.lock().unwrap().insert(h, n + 12_345);
            assert_eq!(doc.solid_tri_count(o), n + 12_345, "{h:X}");
        }
    }

    /// A solid's count, asked for first, is that of its triangles.
    #[test]
    fn a_solid_triangle_count_matches_its_triangles() {
        let doc = solids_doc();
        for o in solids(&doc) {
            let n = doc.solid_tri_count(o);
            assert_eq!(n, doc.solid_tris(o).len(), "{:X}", o.handle.value);
        }
    }

    /// Whether a solid has surfaces is found once: the walk that leaves the
    /// world scene's solids out asked again at every build, and parsed the
    /// modeller data each time when the triangle cache was full.
    #[test]
    fn whether_a_solid_has_surfaces_is_found_once() {
        let doc = solids_doc();
        for o in solids(&doc) {
            let h = o.handle.value;
            let first = doc.solid_has_surface(o);
            assert_eq!(
                first,
                doc.solid_faces(o).iter().any(|f| !f.loops.is_empty()),
                "{h:X}"
            );
            assert_eq!(doc.has_surface.lock().unwrap().get(&h), Some(&first));
            // Read from what was kept, not parsed again.
            doc.has_surface.lock().unwrap().insert(h, !first);
            assert_eq!(doc.solid_has_surface(o), !first, "{h:X}");
            // Once tessellated, the count answers.
            let n = doc.solid_tris(o).len();
            assert_eq!(doc.solid_has_surface(o), n > 0, "{h:X}");
        }
    }
}

#[cfg(test)]
mod tri_run_tests {
    use super::tests::{Named, scene_in_parts};
    use super::*;

    /// Runs longer than a part of the scene's work and runs a part boundary
    /// splits: each triangle is named after its own run.
    #[test]
    fn a_scene_names_each_triangle_after_its_run() {
        let sizes = [
            (10, 10, SCENE_CHUNK + 5),
            (20, 21, 3),
            (20, 22, SCENE_CHUNK * 2 - 1),
        ];
        let mut tris: Vec<Named> = Vec::new();
        for &(top, source, n) in &sizes {
            for _ in 0..n {
                // Distinct places, so no entity is a copy of another (exact
                // in `f32`).
                let x = tris.len() as f64 / 128.0 + top as f64;
                tris.push((
                    top,
                    source,
                    [[x, 0.0, 0.0], [x + 1.0, 0.0, 0.0], [x, 1.0, 0.0]],
                ));
            }
        }
        let scene = scene_in_parts(&tris, Vec::new(), 50_000);
        assert_eq!(scene.tris.len(), tris.len());
        let mut got: Vec<(f64, u64, u64)> = scene
            .tris
            .iter()
            .map(|t| (scene.corners(t)[0][0], scene.top_of(t), scene.source_of(t)))
            .collect();
        got.sort_by(|a, b| a.0.total_cmp(&b.0));
        let want: Vec<(f64, u64, u64)> = tris.iter().map(|t| (t.2[0][0], t.0, t.1)).collect();
        assert_eq!(got, want);
        assert_eq!(scene.tops, [10, 20]);
        assert_eq!(scene.ids, [10, 20, 21, 22]);
    }

    /// A model far from the drawing's origin (survey coordinates) keeps its
    /// detail: corners are kept relative to the middle of the model, not to
    /// zero, where `f32` steps are a quarter of a unit.
    #[test]
    fn a_model_far_from_zero_keeps_its_detail() {
        let (x0, y0) = (5_432_109.875, 3_210_987.5);
        let step = 1e-3;
        let tris: Vec<Named> = (0..200)
            .map(|i| {
                let x = x0 + i as f64 * step;
                (
                    1,
                    1,
                    [[x, y0, 7.0], [x + step, y0, 7.0], [x, y0 + step, 7.25]],
                )
            })
            .collect();
        let scene = scene_in_parts(&tris, Vec::new(), 64);
        let mut got: Vec<[[f64; 3]; 3]> = scene.tris.iter().map(|t| scene.corners(t)).collect();
        got.sort_by(|a, b| a[0][0].total_cmp(&b[0][0]));
        for (g, (_, _, w)) in got.iter().zip(&tris) {
            for k in 0..3 {
                for m in 0..3 {
                    assert!((g[k][m] - w[k][m]).abs() < 1e-5, "{g:?} for {w:?}");
                }
            }
        }
        let o = scene.origin;
        assert!((o[0] - x0).abs() < 1.0 && (o[1] - y0).abs() < 1.0, "{o:?}");
    }
}
