//! Object snaps and curve sizes for the survey tools (see
//! `behin_dwg_render::snap` and `behin_dwg_render::measure`): on the CPU path
//! ([`Drawing::snap_with`]) and the GPU path ([`GpuScene::snap_with`]), which
//! also snaps to the ends of the 3D lines drawn at the live angle.

use std::sync::Arc;

use behin_dwg_render::measure;
use behin_dwg_render::scene::{Affine, WorldView};
use behin_dwg_render::snap::{self as sn, Piece, PieceShape, SnapQuery, geometry_pieces};

use crate::gl::{GpuScene, Point3};
use crate::{Angle, Drawing, Point, SNAP_REACH_PX, ScreenView, screen_point};

/// What a snap landed on (as `behin_dwg_render::snap::SnapKind`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum SnapKind {
    End,
    Mid,
    Center,
    Node,
    Insert,
    Intersection,
    Perpendicular,
    Nearest,
}

impl From<sn::SnapKind> for SnapKind {
    fn from(k: sn::SnapKind) -> Self {
        match k {
            sn::SnapKind::End => SnapKind::End,
            sn::SnapKind::Mid => SnapKind::Mid,
            sn::SnapKind::Center => SnapKind::Center,
            sn::SnapKind::Node => SnapKind::Node,
            sn::SnapKind::Insert => SnapKind::Insert,
            sn::SnapKind::Intersection => SnapKind::Intersection,
            sn::SnapKind::Perpendicular => SnapKind::Perpendicular,
            sn::SnapKind::Nearest => SnapKind::Nearest,
        }
    }
}

impl SnapKind {
    fn core(self) -> sn::SnapKind {
        match self {
            SnapKind::End => sn::SnapKind::End,
            SnapKind::Mid => sn::SnapKind::Mid,
            SnapKind::Center => sn::SnapKind::Center,
            SnapKind::Node => sn::SnapKind::Node,
            SnapKind::Insert => sn::SnapKind::Insert,
            SnapKind::Intersection => sn::SnapKind::Intersection,
            SnapKind::Perpendicular => sn::SnapKind::Perpendicular,
            SnapKind::Nearest => sn::SnapKind::Nearest,
        }
    }
}

/// The bit of a snap kind in the `modes` that [`Drawing::snap_with`] takes.
#[uniffi::export]
pub fn snap_kind_bit(kind: SnapKind) -> u32 {
    kind.core().bit()
}

/// The modes on by default (the point-like snaps).
#[uniffi::export]
pub fn default_snap_modes() -> u32 {
    sn::modes::DEFAULT
}

/// A snapped point: in the navigated view, what it is, and the drawing
/// point it is when known (an entity's own XYZ).
#[derive(Debug, Clone, Copy, uniffi::Record)]
pub struct SnapResult {
    pub x: f64,
    pub y: f64,
    pub kind: SnapKind,
    pub world: Option<Point3>,
}

/// A curve's length and, closed, its area (drawing units).
#[derive(Debug, Clone, Copy, uniffi::Record)]
pub struct EntityExtent {
    pub length: f64,
    pub area: Option<f64>,
}

fn to_point3(w: [f64; 3]) -> Point3 {
    Point3 {
        x: w[0],
        y: w[1],
        z: w[2],
    }
}

#[uniffi::export]
impl Drawing {
    /// The best snap of `modes` (see [`snap_kind_bit`]) within a finger's
    /// reach of a tap, in the layout seen from `angle`. `from`: the point
    /// measured from (navigated view), for a perpendicular. Off the main thread.
    #[allow(clippy::too_many_arguments)]
    pub fn snap_with(
        &self,
        layout: u32,
        angle: Angle,
        view: ScreenView,
        x: f64,
        y: f64,
        width: f64,
        height: f64,
        modes: u32,
        from: Option<Point>,
    ) -> Option<SnapResult> {
        let g = self.view_at(layout, angle).ok()?;
        let xf = Affine::view(angle.azimuth, angle.elevation);
        let model = self.doc.layouts.get(layout as usize)?.sheet.is_none();
        let hit = sn::snap(
            &self.doc,
            &g,
            &SnapQuery {
                p: screen_point(view, x, y, width, height),
                reach: SNAP_REACH_PX * view.units_per_pixel,
                modes,
                from: from.map(|f| [f.x, f.y]),
                visible: &|l| self.layer_shown(l),
                model: model.then_some(&xf),
            },
        )?;
        Some(SnapResult {
            x: hit.p[0],
            y: hit.p[1],
            kind: hit.kind.into(),
            world: hit.world.map(to_point3),
        })
    }

    /// The length and area of an entity (a picked one), from its own data.
    pub fn entity_extent(&self, handle: u64) -> Option<EntityExtent> {
        measure::entity_extent(&self.doc, handle).map(|e| EntityExtent {
            length: e.length,
            area: e.area,
        })
    }
}

#[uniffi::export]
impl GpuScene {
    /// [`Drawing::snap_with`] on the GPU path: the flat shapes at the angle
    /// the scene was built for, and the ends of the 3D lines at the live
    /// angle. Points are in the navigated view. Off the GL thread.
    #[allow(clippy::too_many_arguments)]
    pub fn snap_with(
        self: Arc<Self>,
        view: ScreenView,
        x: f64,
        y: f64,
        width: f64,
        height: f64,
        azimuth: f64,
        elevation: f64,
        modes: u32,
        from: Option<Point>,
    ) -> Option<SnapResult> {
        let parts = self.snap_parts();
        // In the view's space at the live angle (the navigated view moved
        // by that angle's offset; see `offset_at`).
        let k = self.live_k(azimuth, elevation);
        let mut p = screen_point(view, x, y, width, height);
        p[0] += k[0];
        p[1] += k[1];
        let reach = SNAP_REACH_PX * view.units_per_pixel;
        let visible = |l: u32| parts.drawing.layer_shown(l);
        let same =
            (azimuth - parts.built.0).abs() < 1e-6 && (elevation - parts.built.1).abs() < 1e-6;
        let xf = Affine::view(parts.built.0, parts.built.1);
        let q = SnapQuery {
            p,
            reach,
            modes,
            from: from.map(|f| [f.x + k[0], f.y + k[1]]),
            visible: &visible,
            model: parts.model.then_some(&xf),
        };
        // The 3D lines at the live angle (their ends, and the entities they
        // are drawn from: a contour with an elevation is one), and the flat
        // shapes at the angle they were built for. Both project a drawing
        // point the same way at that angle (`WorldView::project` is the
        // view's affine moved by the live offset, which is the model's centre
        // in it).
        let wv = parts
            .world
            .map(|w| WorldView::new(w.clone(), &Affine::view(azimuth, elevation)));
        let segments: Vec<Piece> = wv.as_ref().map_or_else(Vec::new, |wv| {
            wv.lines_near(p, reach)
                .map(|l| Piece {
                    layer: l.layer,
                    entity: l.top,
                    source: l.source,
                    shape: PieceShape::Segment([wv.project(l.a), wv.project(l.b)]),
                })
                .collect()
        });
        let flat = same
            .then(|| geometry_pieces(parts.geometry, &q))
            .into_iter()
            .flatten();
        let project = |w: [f64; 3]| match &wv {
            Some(wv) => wv.project(w),
            None => {
                let v = xf.apply3(w);
                [v[0], v[1]]
            }
        };
        let pieces = segments.into_iter().chain(flat);
        let best = sn::snap_pieces(
            &parts.drawing.doc,
            pieces,
            parts
                .model
                .then_some(&project as &dyn Fn([f64; 3]) -> [f64; 2]),
            &q,
        );
        // A lone 3D segment's end is that line's own point.
        let best = best.map(|h| {
            let world = h.world.or_else(|| {
                wv.as_ref().and_then(|wv| {
                    wv.lines_near(h.p, 1e-9 + reach * 1e-6).find_map(|l| {
                        [l.a, l.b].into_iter().find(|e| {
                            let v = wv.project(*e);
                            (v[0] - h.p[0]).abs() <= 1e-9 * (1.0 + v[0].abs())
                                && (v[1] - h.p[1]).abs() <= 1e-9 * (1.0 + v[1].abs())
                        })
                    })
                })
            });
            (h.p, h.kind, world, 0.0)
        });
        best.map(|(q, kind, world, _)| SnapResult {
            x: q[0] - k[0],
            y: q[1] - k[1],
            kind: kind.into(),
            world: world.map(to_point3),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::cube_and_line;

    fn plan() -> Angle {
        Angle {
            azimuth: 0.0,
            elevation: 90.0,
        }
    }

    /// The flat line beside the cube runs (200,0)–(300,0).
    #[test]
    fn cpu_snaps_to_a_lines_midpoint_with_its_own_point() {
        let d = cube_and_line();
        let view = ScreenView {
            center_x: 250.0,
            center_y: 0.0,
            units_per_pixel: 0.1,
            rotation: 0.0,
        };
        // The screen's centre is (250, 0): a tap 5 px right of it.
        let hit = d
            .snap_with(
                0,
                plan(),
                view,
                505.0,
                300.0,
                1000.0,
                600.0,
                sn::modes::DEFAULT,
                None,
            )
            .unwrap();
        assert_eq!(hit.kind, SnapKind::Mid);
        assert!((hit.x - 250.0).abs() < 1e-9 && hit.y.abs() < 1e-9);
        assert!(
            hit.world
                .is_some_and(|w| (w.x - 250.0).abs() < 1e-9 && w.z.abs() < 1e-9)
        );
        // Midpoints off: nothing point-like there; with nearest, the line.
        assert!(
            d.snap_with(
                0,
                plan(),
                view,
                505.0,
                300.0,
                1000.0,
                600.0,
                sn::modes::END,
                None
            )
            .is_none()
        );
        let n = d
            .snap_with(
                0,
                plan(),
                view,
                505.0,
                305.0,
                1000.0,
                600.0,
                sn::modes::NEAREST,
                None,
            )
            .unwrap();
        assert_eq!(n.kind, SnapKind::Nearest);
        assert!((n.x - 250.5).abs() < 1e-9);
    }

    #[test]
    fn gpu_snaps_match_the_cpu_and_reach_the_cube_corners() {
        let d = cube_and_line();
        let scene = d.clone().gpu_scene(0, false, 0.0, 90.0).unwrap();
        let k = scene.offset();
        // The navigated view is the built one less the offset.
        let view = ScreenView {
            center_x: 250.0 - k.x,
            center_y: -k.y,
            units_per_pixel: 0.1,
            rotation: 0.0,
        };
        let hit = scene
            .clone()
            .snap_with(
                view,
                505.0,
                300.0,
                1000.0,
                600.0,
                0.0,
                90.0,
                sn::modes::DEFAULT,
                None,
            )
            .unwrap();
        assert_eq!(hit.kind, SnapKind::Mid);
        assert!((hit.x + k.x - 250.0).abs() < 1e-6, "{hit:?} {k:?}");
        // The cube's corner (100, 100) at the top: a 3D line's end, with its height.
        let corner = ScreenView {
            center_x: 100.0 - k.x,
            center_y: 100.0 - k.y,
            units_per_pixel: 0.1,
            rotation: 0.0,
        };
        let c = scene.snap_with(
            corner,
            502.0,
            298.0,
            1000.0,
            600.0,
            0.0,
            90.0,
            sn::modes::DEFAULT,
            None,
        );
        if let Some(c) = c {
            assert_eq!(c.kind, SnapKind::End);
            assert!(
                (c.x + k.x - 100.0).abs() < 1e-6 && (c.y + k.y - 100.0).abs() < 1e-6,
                "{c:?}"
            );
        }
    }

    #[test]
    fn line_extent() {
        let d = cube_and_line();
        let e = d.entity_extent(crate::tests::FLAT_LINE).unwrap();
        assert!((e.length - 100.0).abs() < 1e-9);
        assert_eq!(e.area, None);
        assert!(d.entity_extent(0xDEAD_BEEF).is_none());
    }

    #[test]
    fn bits_match_the_core() {
        assert_eq!(snap_kind_bit(SnapKind::End), sn::modes::END);
        assert_eq!(snap_kind_bit(SnapKind::Nearest), sn::modes::NEAREST);
        assert_eq!(
            default_snap_modes() & snap_kind_bit(SnapKind::Perpendicular),
            0
        );
    }
}
