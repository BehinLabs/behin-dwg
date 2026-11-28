//! Lengths and areas of curves, in drawing units, from the entities' own data
//! (arcs exactly, not their drawn chords): what the survey tools report for a
//! picked line, polyline, arc or circle.

use std::f64::consts::TAU;

use behin_dwg::objects::ObjectData;

use crate::scene::{Document, P};

/// A curve's size. `area` is for a closed curve only (unsigned), on its own
/// plane.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Extent {
    /// Length in drawing units (the perimeter when closed).
    pub length: f64,
    /// Unsigned area in square drawing units; `None` for an open curve.
    pub area: Option<f64>,
}

/// The length and, when `closed`, the signed area (counter-clockwise
/// positive) of a polyline whose segment `i` (from point `i` to `i + 1`)
/// bulges by `bulges[i]` (tan of a quarter of its arc's angle).
pub fn poly_length_area(pts: &[P], bulges: &[f64], closed: bool) -> (f64, f64) {
    let n = pts.len();
    if n < 2 {
        return (0.0, 0.0);
    }
    let segs = if closed { n } else { n - 1 };
    let (mut length, mut twice) = (0.0, 0.0);
    for i in 0..segs {
        let (a, b) = (pts[i], pts[(i + 1) % n]);
        let chord = (b[0] - a[0]).hypot(b[1] - a[1]);
        // The shoelace term of the chord…
        twice += a[0] * b[1] - b[0] * a[1];
        let bulge = bulges.get(i).copied().unwrap_or(0.0);
        if bulge == 0.0 || !bulge.is_finite() || chord == 0.0 {
            length += chord;
            continue;
        }
        // …and the circular segment between chord and arc, on the side
        // the bulge's sign says.
        let theta = 4.0 * bulge.atan();
        let r = chord / (2.0 * (theta / 2.0).sin().abs());
        length += r * theta.abs();
        twice += r * r * (theta - theta.sin());
    }
    (length, if closed { twice / 2.0 } else { 0.0 })
}

/// The ellipse's perimeter (Ramanujan's second approximation: well under a
/// millionth off for any ratio a surveyor meets).
fn ellipse_perimeter(a: f64, b: f64) -> f64 {
    let h = ((a - b) / (a + b)).powi(2);
    std::f64::consts::PI * (a + b) * (1.0 + 3.0 * h / (10.0 + (4.0 - 3.0 * h).sqrt()))
}

/// The length and area of an entity; `None` for what has neither (text, a
/// block reference) or is not handled yet (splines).
pub fn entity_extent(doc: &Document, handle: u64) -> Option<Extent> {
    let o = doc.object(handle)?;
    Some(match &o.data {
        ObjectData::Line(l) => {
            let d = [
                l.end.x - l.start.x,
                l.end.y - l.start.y,
                l.end.z - l.start.z,
            ];
            Extent {
                length: (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt(),
                area: None,
            }
        }
        ObjectData::Circle(c) => Extent {
            length: TAU * c.radius,
            area: Some(std::f64::consts::PI * c.radius * c.radius),
        },
        ObjectData::Arc(a) => {
            let mut sweep = a.end_angle - a.start_angle;
            if sweep <= 0.0 {
                sweep += TAU;
            }
            Extent {
                length: a.radius * sweep,
                area: None,
            }
        }
        ObjectData::Ellipse(e) => {
            let major =
                (e.major_axis.x.powi(2) + e.major_axis.y.powi(2) + e.major_axis.z.powi(2)).sqrt();
            let minor = major * e.axis_ratio;
            let full = (e.end_angle - e.start_angle - TAU).abs() < 1e-9
                || (e.end_angle - e.start_angle).abs() < 1e-12;
            if !full {
                // An elliptical arc's length has no closed form; not yet.
                return None;
            }
            Extent {
                length: ellipse_perimeter(major, minor),
                area: Some(std::f64::consts::PI * major * minor),
            }
        }
        ObjectData::LwPolyline(p) => {
            let pts: Vec<P> = p.points.iter().map(|q| [q.x, q.y]).collect();
            let closed = p.flags & 512 != 0;
            let (length, area) = poly_length_area(&pts, &p.bulges, closed);
            Extent {
                length,
                area: closed.then_some(area.abs()),
            }
        }
        ObjectData::Polyline2d(pl) => {
            let (mut pts, mut bulges) = (Vec::new(), Vec::new());
            for v in doc.children_of(handle) {
                if let ObjectData::Vertex2d(v) = &v.data
                    && v.flags & 16 == 0
                {
                    pts.push([v.point.x, v.point.y]);
                    bulges.push(v.bulge);
                }
            }
            let closed = pl.flags & 1 != 0;
            let (length, area) = poly_length_area(&pts, &bulges, closed);
            Extent {
                length,
                area: closed.then_some(area.abs()),
            }
        }
        ObjectData::Polyline3d(pl) => {
            let pts: Vec<[f64; 3]> = doc
                .children_of(handle)
                .filter_map(|v| match &v.data {
                    ObjectData::Vertex3d(v) if v.flags & 16 == 0 => {
                        Some([v.point.x, v.point.y, v.point.z])
                    }
                    _ => None,
                })
                .collect();
            let closed = pl.closed_flags & 1 != 0;
            let n = pts.len();
            let segs = if closed { n } else { n.saturating_sub(1) };
            let length = (0..segs)
                .map(|i| {
                    let (a, b) = (pts[i], pts[(i + 1) % n]);
                    ((b[0] - a[0]).powi(2) + (b[1] - a[1]).powi(2) + (b[2] - a[2]).powi(2)).sqrt()
                })
                .sum();
            // The area of its plan (a 3D outline is not on one plane).
            let flat: Vec<P> = pts.iter().map(|p| [p[0], p[1]]).collect();
            let (_, area) = poly_length_area(&flat, &[], closed);
            Extent {
                length,
                area: closed.then_some(area.abs()),
            }
        }
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: f64, b: f64) {
        assert!((a - b).abs() < 1e-9, "{a} != {b}");
    }

    #[test]
    fn a_square() {
        let sq = [[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]];
        let (l, a) = poly_length_area(&sq, &[], true);
        close(l, 40.0);
        close(a, 100.0);
        let (l, a) = poly_length_area(&sq, &[], false);
        close(l, 30.0);
        close(a, 0.0);
        // Clockwise: the same area, negative.
        let cw: Vec<P> = sq.iter().rev().copied().collect();
        close(poly_length_area(&cw, &[], true).1, -100.0);
    }

    #[test]
    fn two_half_circles_make_a_circle() {
        let (l, a) = poly_length_area(&[[-1.0, 0.0], [1.0, 0.0]], &[1.0, 1.0], true);
        close(l, TAU);
        close(a, std::f64::consts::PI);
    }

    #[test]
    fn a_bulge_adds_or_cuts_a_segment() {
        // A 10×10 square whose top edge (right to left) bows out by a half
        // circle of radius 5: 100 + π·25/2.
        let pts = [[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]];
        let out = poly_length_area(&pts, &[0.0, 0.0, 1.0, 0.0], true);
        close(out.1, 100.0 + std::f64::consts::PI * 12.5);
        close(out.0, 30.0 + std::f64::consts::PI * 5.0);
        // Bowed in: 100 − π·25/2.
        let inward = poly_length_area(&pts, &[0.0, 0.0, -1.0, 0.0], true);
        close(inward.1, 100.0 - std::f64::consts::PI * 12.5);
    }

    #[test]
    fn a_quarter_arc_segment() {
        // Bulge tan(22.5°): a quarter circle of radius 10 from (10,0) to (0,10).
        let b = (std::f64::consts::PI / 8.0).tan();
        let (l, _) = poly_length_area(&[[10.0, 0.0], [0.0, 10.0]], &[b], false);
        close(l, TAU * 10.0 / 4.0);
        // Closed through the centre: the quarter disc.
        let (_, a) = poly_length_area(
            &[[0.0, 0.0], [10.0, 0.0], [0.0, 10.0]],
            &[0.0, b, 0.0],
            true,
        );
        close(a, std::f64::consts::PI * 25.0);
    }

    #[test]
    fn degenerate_input() {
        assert_eq!(poly_length_area(&[], &[], true), (0.0, 0.0));
        assert_eq!(poly_length_area(&[[1.0, 1.0]], &[], true), (0.0, 0.0));
        // A NaN bulge is drawn straight.
        close(
            poly_length_area(&[[0.0, 0.0], [3.0, 4.0]], &[f64::NAN], false).0,
            5.0,
        );
    }

    #[test]
    fn ellipse_perimeter_of_a_circle_and_a_flat_one() {
        close(ellipse_perimeter(1.0, 1.0), TAU);
        // a = 2, b = 1: 9.688448220547675…
        assert!((ellipse_perimeter(2.0, 1.0) - 9.688_448_220_547_675).abs() < 1e-6);
    }
}
