//! Control points for fit-point splines.
//!
//! DWG stores a fit-point spline by its fit data only, while DXF readers
//! generally need the control points and knots. They are computed by global
//! cubic interpolation (Piegl & Tiller, *The NURBS Book*, §9.2): knots from the
//! chord lengths (or their square roots, or uniformly), the given end tangents
//! as unit derivatives, and a natural end (zero second derivative) where no
//! tangent is given. For splines fitted with a tolerance of zero this gives
//! the curve AutoCAD and the ODA compute; with a non-zero tolerance theirs only
//! approximates the fit points.

use crate::bits::Point3;

/// The knot vector and control points of the cubic through `fit`, or `None`
/// if there are too few distinct points.
pub fn interpolate(
    fit: &[Point3],
    start_tangent: Point3,
    end_tangent: Point3,
    knot_parameter: i32,
) -> Option<(Vec<f64>, Vec<Point3>)> {
    let n = fit.len().checked_sub(1)?;
    if n < 1 {
        return None;
    }
    let dist = |a: &Point3, b: &Point3| {
        ((a.x - b.x).powi(2) + (a.y - b.y).powi(2) + (a.z - b.z).powi(2)).sqrt()
    };
    // Parameters at the fit points.
    let mut u = vec![0.0; n + 1];
    for k in 1..=n {
        let d = dist(&fit[k - 1], &fit[k]);
        u[k] = u[k - 1]
            + match knot_parameter {
                1 => d.sqrt(),
                2 => 1.0,
                _ => d,
            };
    }
    if u[n] <= 0.0 {
        return None;
    }
    // Clamped cubic knots: 0×4, u1 … u(n-1), un×4.
    let mut knots = vec![0.0; 4];
    knots.extend_from_slice(&u[1..n]);
    knots.extend([u[n]; 4]);
    let m = n + 3; // control points
    let unit = |t: Point3| {
        let l = (t.x * t.x + t.y * t.y + t.z * t.z).sqrt();
        (l > 0.0).then(|| Point3::new(t.x / l, t.y / l, t.z / l))
    };
    // Rows of the linear system A·P = B, solved per coordinate.
    let mut a = vec![vec![0.0; m]; m];
    let mut b = vec![Point3::default(); m];
    a[0][0] = 1.0;
    b[0] = fit[0];
    a[m - 1][m - 1] = 1.0;
    b[m - 1] = fit[n];
    for k in 1..n {
        let span = find_span(m - 1, 3, u[k], &knots);
        let ders = basis_ders(span, u[k], &knots, 0);
        for j in 0..4 {
            a[k + 1][span - 3 + j] = ders[0][j];
        }
        b[k + 1] = fit[k];
    }
    // End conditions: first derivative = unit tangent, or second derivative 0.
    for (row, at, tangent) in [(1, 0.0, start_tangent), (m - 2, u[n], end_tangent)] {
        let span = find_span(m - 1, 3, at, &knots);
        let ders = basis_ders(span, at, &knots, 2);
        let (order, value) = match unit(tangent) {
            Some(t) => (1, t),
            None => (2, Point3::default()),
        };
        for j in 0..4 {
            a[row][span - 3 + j] = ders[order][j];
        }
        b[row] = value;
    }
    let pts = solve(a, b)?;
    Some((knots, pts))
}

fn find_span(n: usize, p: usize, u: f64, knots: &[f64]) -> usize {
    if u >= knots[n + 1] {
        return n;
    }
    let (mut low, mut high) = (p, n + 1);
    let mut mid = (low + high) / 2;
    while u < knots[mid] || u >= knots[mid + 1] {
        if u < knots[mid] {
            high = mid;
        } else {
            low = mid;
        }
        mid = (low + high) / 2;
    }
    mid
}

/// The cubic basis functions and their derivatives up to `nd` at `u`
/// (Piegl & Tiller A2.3).
fn basis_ders(span: usize, u: f64, knots: &[f64], nd: usize) -> Vec<[f64; 4]> {
    const P: usize = 3;
    let mut ndu = [[0.0f64; P + 1]; P + 1];
    let (mut left, mut right) = ([0.0; P + 1], [0.0; P + 1]);
    ndu[0][0] = 1.0;
    for j in 1..=P {
        left[j] = u - knots[span + 1 - j];
        right[j] = knots[span + j] - u;
        let mut saved = 0.0;
        for r in 0..j {
            ndu[j][r] = right[r + 1] + left[j - r];
            let temp = if ndu[j][r] != 0.0 {
                ndu[r][j - 1] / ndu[j][r]
            } else {
                0.0
            };
            ndu[r][j] = saved + right[r + 1] * temp;
            saved = left[j - r] * temp;
        }
        ndu[j][j] = saved;
    }
    let mut ders = vec![[0.0; P + 1]; nd + 1];
    for j in 0..=P {
        ders[0][j] = ndu[j][P];
    }
    for r in 0..=P {
        let (mut s1, mut s2) = (0usize, 1usize);
        let mut aa = [[0.0f64; P + 1]; 2];
        aa[0][0] = 1.0;
        for k in 1..=nd {
            let mut d = 0.0;
            let rk = r as isize - k as isize;
            let pk = P - k;
            if r >= k {
                aa[s2][0] = if ndu[pk + 1][rk as usize] != 0.0 {
                    aa[s1][0] / ndu[pk + 1][rk as usize]
                } else {
                    0.0
                };
                d = aa[s2][0] * ndu[rk as usize][pk];
            }
            let j1 = if rk >= -1 { 1 } else { (-rk) as usize };
            let j2 = if r as isize - 1 <= pk as isize {
                k - 1
            } else {
                P - r
            };
            for j in j1..=j2 {
                let idx = (rk + j as isize) as usize;
                aa[s2][j] = if ndu[pk + 1][idx] != 0.0 {
                    (aa[s1][j] - aa[s1][j - 1]) / ndu[pk + 1][idx]
                } else {
                    0.0
                };
                d += aa[s2][j] * ndu[idx][pk];
            }
            if r <= pk {
                aa[s2][k] = if ndu[pk + 1][r] != 0.0 {
                    -aa[s1][k - 1] / ndu[pk + 1][r]
                } else {
                    0.0
                };
                d += aa[s2][k] * ndu[r][pk];
            }
            ders[k][r] = d;
            std::mem::swap(&mut s1, &mut s2);
        }
    }
    let mut f = P as f64;
    for (k, row) in ders.iter_mut().enumerate().skip(1) {
        for v in row.iter_mut() {
            *v *= f;
        }
        f *= (P - k) as f64;
    }
    ders
}

/// Gaussian elimination with partial pivoting.
fn solve(mut a: Vec<Vec<f64>>, mut b: Vec<Point3>) -> Option<Vec<Point3>> {
    let n = b.len();
    for c in 0..n {
        let p = (c..n).max_by(|&i, &j| a[i][c].abs().total_cmp(&a[j][c].abs()))?;
        if a[p][c].abs() < 1e-300 {
            return None;
        }
        a.swap(c, p);
        b.swap(c, p);
        for r in c + 1..n {
            let f = a[r][c] / a[c][c];
            if f == 0.0 {
                continue;
            }
            let (top, bottom) = a.split_at_mut(r);
            for (x, y) in bottom[0][c..n].iter_mut().zip(&top[c][c..n]) {
                *x -= f * y;
            }
            b[r] = Point3::new(
                b[r].x - f * b[c].x,
                b[r].y - f * b[c].y,
                b[r].z - f * b[c].z,
            );
        }
    }
    let mut x = vec![Point3::default(); n];
    for r in (0..n).rev() {
        let mut s = b[r];
        for k in r + 1..n {
            s = Point3::new(
                s.x - a[r][k] * x[k].x,
                s.y - a[r][k] * x[k].y,
                s.z - a[r][k] * x[k].z,
            );
        }
        x[r] = Point3::new(s.x / a[r][r], s.y / a[r][r], s.z / a[r][r]);
    }
    Some(x)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The ODA File Converter's control points for SPLINE 16E of the R2018
    /// sample (fit tolerance 1e-10).
    #[test]
    fn matches_oda() {
        let p = |x, y| Point3::new(x, y, 0.0);
        let fit = [
            p(-1160.70828949499, 1466.29959801825),
            p(-803.2584206390579, 1216.773557430618),
            p(-1263.536333621469, 1021.066859620477),
            p(-1297.812348330296, 1896.854333640411),
            p(-1493.675290112675, 1867.498328089189),
            p(-1449.606128933269, 1436.943592467027),
        ];
        let (knots, ctrl) = interpolate(
            &fit,
            p(-0.8122360233169472, -0.5833289315868635),
            p(-0.03604137214685257, -0.9993502986909907),
            0,
        )
        .unwrap();
        let want_knots = [
            0.0,
            0.0,
            0.0,
            0.0,
            435.9284960592314,
            936.085340206339,
            1812.54329403786,
            2010.593961861958,
        ];
        for (a, b) in knots.iter().zip(want_knots) {
            assert!((a - b).abs() < 1e-6, "{knots:?}");
        }
        let want = [
            p(-1160.70828949499, 1466.29959801825),
            p(-1278.733898858219, 1381.536363400083),
            p(-393.9544459252915, 1231.131526494543),
            p(-1793.15627192783, 719.5692228288901),
            p(-936.5505143705682, 1967.430418368798),
            p(-1656.363244849999, 1879.620298503902),
            p(-1444.406509911975, 1581.117926364117),
            p(-1449.606128933269, 1436.943592467027),
        ];
        assert_eq!(ctrl.len(), want.len());
        for (a, b) in ctrl.iter().zip(&want) {
            assert!(
                (a.x - b.x).abs() < 1e-6 && (a.y - b.y).abs() < 1e-6,
                "{a:?} vs {b:?}"
            );
        }
    }
}
