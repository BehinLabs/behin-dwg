//! Unit normals in four bytes: octahedral encoding.
//!
//! A unit vector over its L1 norm lies on the octahedron |x|+|y|+|z| = 1.
//! The upper half projects onto the square |x|+|y| <= 1. The lower half is
//! folded out to the square's corners. `x` and `y` are then stored as signed
//! 16-bit fractions of 1. The direction comes back within about 0.005°,
//! far below what lighting shows. A [`WorldTri`](super::WorldTri)'s three
//! corner normals take 12 bytes in place of 36 this way.

/// The scale of a stored coordinate: `i16::MAX` is 1.
const ONE: f64 = i16::MAX as f64;

/// `v`'s sign, with +1 for zero (the fold must not lose a coordinate of 0).
fn sign(v: f64) -> f64 {
    if v < 0.0 { -1.0 } else { 1.0 }
}

/// The direction `n`, packed. `None` when `n` has none (zero, or not
/// finite).
pub(crate) fn pack(n: [f64; 3]) -> Option<[i16; 2]> {
    let l1 = n[0].abs() + n[1].abs() + n[2].abs();
    if !(l1.is_finite() && l1 > 1e-30) {
        return None;
    }
    let (mut x, mut y) = (n[0] / l1, n[1] / l1);
    if n[2] < 0.0 {
        (x, y) = ((1.0 - y.abs()) * sign(x), (1.0 - x.abs()) * sign(y));
    }
    let q = |v: f64| (v.clamp(-1.0, 1.0) * ONE).round() as i16;
    Some([q(x), q(y)])
}

/// The unit vector `e` stores.
pub(crate) fn unpack(e: [i16; 2]) -> [f32; 3] {
    let (mut x, mut y) = (f64::from(e[0]) / ONE, f64::from(e[1]) / ONE);
    let z = 1.0 - x.abs() - y.abs();
    if z < 0.0 {
        (x, y) = ((1.0 - y.abs()) * sign(x), (1.0 - x.abs()) * sign(y));
    }
    let l = (x * x + y * y + z * z).sqrt();
    [(x / l) as f32, (y / l) as f32, (z / l) as f32]
}

/// A triangle's corner normals `n`, packed. One with no direction (a
/// transform that flattens it) takes the face's (corners `q`), else +Z.
pub(crate) fn pack_corners(n: [[f64; 3]; 3], q: &[[f64; 3]; 3]) -> [[i16; 2]; 3] {
    let face = || {
        let (u, v): ([f64; 3], [f64; 3]) = (
            std::array::from_fn(|k| q[1][k] - q[0][k]),
            std::array::from_fn(|k| q[2][k] - q[0][k]),
        );
        pack([
            u[1] * v[2] - u[2] * v[1],
            u[2] * v[0] - u[0] * v[2],
            u[0] * v[1] - u[1] * v[0],
        ])
        .unwrap_or([0, 0])
    };
    n.map(|c| pack(c).unwrap_or_else(face))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The angle between `a` and `b`, in degrees (from the cross and dot
    /// products: `acos` of a dot product near 1 is too coarse to measure it).
    fn angle(a: [f64; 3], b: [f32; 3]) -> f64 {
        let b = b.map(f64::from);
        let c = [
            a[1] * b[2] - a[2] * b[1],
            a[2] * b[0] - a[0] * b[2],
            a[0] * b[1] - a[1] * b[0],
        ];
        let s = (c[0] * c[0] + c[1] * c[1] + c[2] * c[2]).sqrt();
        let d: f64 = (0..3).map(|k| a[k] * b[k]).sum();
        s.atan2(d).to_degrees()
    }

    #[test]
    fn every_direction_comes_back_within_four_thousandths_of_a_degree() {
        // A Fibonacci sphere: directions spread evenly, both halves.
        let n = 200_000;
        let mut worst: f64 = 0.0;
        for i in 0..n {
            let z = 1.0 - 2.0 * (i as f64 + 0.5) / n as f64;
            let r = (1.0 - z * z).sqrt();
            let a = i as f64 * std::f64::consts::PI * (3.0 - 5f64.sqrt());
            let v = [r * a.cos(), r * a.sin(), z];
            let back = unpack(pack(v).expect("a direction"));
            let l: f32 = back.iter().map(|c| c * c).sum::<f32>().sqrt();
            assert!((l - 1.0).abs() < 1e-6, "{v:?} -> {back:?}");
            worst = worst.max(angle(v, back));
        }
        assert!(worst < 0.004, "worst {worst}°");
    }

    #[test]
    fn axes_and_their_opposites_are_exact() {
        for k in 0..3 {
            for s in [1.0, -1.0] {
                let mut v = [0.0; 3];
                v[k] = s;
                let back = unpack(pack(v).expect("a direction"));
                assert_eq!(back.map(f64::from), v, "axis {k} sign {s}");
            }
        }
    }

    #[test]
    fn the_length_does_not_matter() {
        let v = [0.3, -0.5, -0.8];
        assert_eq!(pack(v), pack(v.map(|c| c * 1e6)));
        assert_eq!(pack(v), pack(v.map(|c| c * 1e-6)));
    }

    #[test]
    fn signed_zero_on_the_lower_half_folds_to_the_right_side() {
        // -0.0 and 0.0 are the same direction: both pack alike.
        let a = pack([0.0, 0.6, -0.8]).expect("a direction");
        let b = pack([-0.0, 0.6, -0.8]).expect("a direction");
        assert_eq!(a, b);
        assert!(angle([0.0, 0.6, -0.8], unpack(a)) < 0.01);
    }

    #[test]
    fn no_direction_is_none() {
        assert_eq!(pack([0.0; 3]), None);
        assert_eq!(pack([f64::NAN, 0.0, 1.0]), None);
        assert_eq!(pack([f64::INFINITY, 0.0, 1.0]), None);
    }

    #[test]
    fn a_corner_with_no_normal_takes_the_faces() {
        // A face in the XZ plane, wound to face +Y; two corner normals lost.
        let q = [[0.0, 0.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]];
        let n = [[0.0, 0.0, 1.0], [0.0; 3], [f64::NAN, 0.0, 0.0]];
        let e = pack_corners(n, &q);
        assert_eq!(unpack(e[0]), [0.0, 0.0, 1.0]);
        assert_eq!(unpack(e[1]), [0.0, 1.0, 0.0]);
        assert_eq!(unpack(e[2]), [0.0, 1.0, 0.0]);
        // A face with no normal either: +Z.
        let flat = [[0.0; 3]; 3];
        assert_eq!(
            pack_corners([[0.0; 3]; 3], &flat).map(unpack),
            [[0.0, 0.0, 1.0]; 3]
        );
    }
}
