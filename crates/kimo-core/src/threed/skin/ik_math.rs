//! Pure f64 two-segment IK and deterministic shortest-swing orientation math.
pub(super) type V3 = [f64; 3];
pub(super) type Q = [f64; 4];
pub(super) const ID_Q: Q = [1., 0., 0., 0.];
pub(super) fn add(a: V3, b: V3) -> V3 {
    std::array::from_fn(|i| a[i] + b[i])
}
pub(super) fn sub(a: V3, b: V3) -> V3 {
    std::array::from_fn(|i| a[i] - b[i])
}
pub(super) fn mul(a: V3, s: f64) -> V3 {
    a.map(|x| x * s)
}
pub(super) fn dot(a: V3, b: V3) -> f64 {
    a.iter().zip(b).map(|(a, b)| a * b).sum()
}
pub(super) fn cross(a: V3, b: V3) -> V3 {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}
pub(super) fn len(a: V3) -> f64 {
    a[0].hypot(a[1]).hypot(a[2])
}
fn unit(a: V3) -> Result<V3, String> {
    let l = len(a);
    if !l.is_finite() || l <= 0. {
        return Err("IK direction has no finite length".into());
    }
    Ok(mul(a, 1. / l))
}
pub(super) fn qmul(a: Q, b: Q) -> Q {
    let [w, x, y, z] = a;
    let [v, i, j, k] = b;
    [
        w * v - x * i - y * j - z * k,
        w * i + x * v + y * k - z * j,
        w * j - x * k + y * v + z * i,
        w * k + x * j - y * i + z * v,
    ]
}
pub(super) fn qunit(q: Q) -> Result<Q, String> {
    let n = q[0].hypot(q[1]).hypot(q[2]).hypot(q[3]);
    if !n.is_finite() || n < 1e-12 {
        return Err("IK orientation is not finite and normalizable".into());
    }
    Ok(q.map(|x| x / n))
}
pub(super) fn conj(q: Q) -> Q {
    [q[0], -q[1], -q[2], -q[3]]
}
pub(super) fn rotate(q: Q, v: V3) -> V3 {
    let xyz = [q[1], q[2], q[3]];
    add(v, mul(cross(xyz, add(cross(xyz, v), mul(v, q[0]))), 2.))
}
pub(super) fn swing(from: V3, to: V3, plane_normal: V3) -> Result<Q, String> {
    let a = unit(from)?;
    let b = unit(to)?;
    let c = dot(a, b).clamp(-1., 1.);
    let axis = cross(a, b);
    let sine = len(axis);
    if sine > 1e-12 {
        let (s, w) = (sine.atan2(c) * 0.5).sin_cos();
        let v = mul(axis, s / sine);
        return qunit([w, v[0], v[1], v[2]]);
    }
    if c >= 0. {
        return Ok(ID_Q);
    }
    // The antiparallel swing has no unique axis. The target's pole plane fixes
    // it (both desired and old directions are in that plane at a half turn).
    let projected = sub(plane_normal, mul(a, dot(plane_normal, a)));
    let n = unit(projected).map_err(|_| "IK antiparallel swing lacks pole plane".to_string())?;
    Ok([0., n[0], n[1], n[2]])
}
#[derive(Clone, Copy, Debug)]
pub(super) struct Geometry {
    pub middle: V3,
    pub tip: V3,
    pub plane_normal: V3,
    pub requested_distance: f64,
    pub solved_distance: f64,
    pub bend_degrees: f64,
    pub clamped: bool,
}
/// Bend angle: 0 degrees straight, 180 degrees fully folded. The selected
/// distance is bounded by physical bone lengths and optional bend limits.
pub(super) fn geometry(
    origin: V3,
    target: V3,
    pole: V3,
    l1: f64,
    l2: f64,
    limits: [f64; 2],
    clamp: bool,
) -> Result<Geometry, String> {
    if origin
        .iter()
        .chain(&target)
        .chain(&pole)
        .any(|x| !x.is_finite())
        || !l1.is_finite()
        || !l2.is_finite()
        || l1 < 1e-8
        || l2 < 1e-8
    {
        return Err("IK requires finite coordinates and two nonzero bones >=1e-8".into());
    }
    if !limits
        .iter()
        .all(|x| x.is_finite() && (0. ..=180.).contains(x))
        || limits[0] > limits[1]
    {
        return Err("IK bend limits require 0 <= min <= max <= 180 degrees".into());
    }
    let reach = l1 + l2;
    let coord = origin
        .iter()
        .chain(target.iter())
        .fold(0.0f64, |a, b| a.max(b.abs()));
    if coord * f64::EPSILON * 64. > l1.min(l2) * 1e-6 {
        return Err("IK coordinate precision cannot resolve bone length".into());
    }
    let delta = sub(target, origin);
    let wanted = len(delta);
    if wanted <= reach * 1e-12 || !wanted.is_finite() {
        return Err("IK target at root has no unique aim direction".into());
    }
    let direction = unit(delta)?;
    let p = sub(pole, origin);
    // A nearly axial pole makes p - dot(p,d)*d susceptible to severe
    // cancellation. Use its plane normal, then reconstruct an orthogonal
    // side by a second cross product rather than normalizing that residual.
    let pole_plane = cross(direction, p);
    if len(pole_plane) <= len(p).max(1e-12) * 1e-10 {
        return Err("IK pole collinear with root-to-target axis".into());
    }
    let side = unit(cross(unit(pole_plane)?, direction))?;
    let normal = unit(cross(direction, side))?;
    let dist_at = |bend: f64| -> f64 {
        if bend == 0. {
            return reach;
        }
        if bend == 180. {
            return (l1 - l2).abs();
        }
        (l1 - l2)
            .abs()
            .hypot(2. * (l1 * l2).sqrt() * (bend.to_radians() * 0.5).cos())
    };
    let min = dist_at(limits[1]);
    let max = dist_at(limits[0]);
    // Permit only natural binary64 coordinate/distance roundoff at a legal
    // boundary, not a scale-dependent blanket reach tolerance.
    let tol = (reach * 32. + coord * 8.) * f64::EPSILON;
    if !clamp && (wanted < min - tol || wanted > max + tol) {
        return Err("IK target unreachable under bone lengths and bend limits".into());
    }
    let d = wanted.clamp(min, max);
    if d <= reach * 1e-12 {
        return Err("IK fully folded equal-length chain has no unique nonzero aim distance".into());
    }
    // Use half-angle triangle identities instead of recovering a small bend
    // from acos(1 - epsilon). At a specified bend limit retain that angle
    // directly, even if its target distance rounds to straight/folded reach.
    let half_pair = |bend: f64| match bend {
        0. => (0., 1.),
        180. => (1., 0.),
        _ => (bend.to_radians() * 0.5).sin_cos(),
    };
    let (sh, ch) = if min == max || wanted >= max {
        half_pair(limits[0])
    } else if wanted <= min {
        half_pair(limits[1])
    } else {
        let difference = (l1 - l2).abs();
        let denominator = 2. * (l1 * l2).sqrt();
        // Factored differences avoid catastrophic subtraction of squares.
        let sh = ((reach - d) * (reach + d)).max(0.).sqrt() / denominator;
        let ch = ((d - difference) * (d + difference)).max(0.).sqrt() / denominator;
        let n = sh.hypot(ch);
        (sh / n, ch / n)
    };
    // Triangle in the exact orthonormal pole plane. At a full fold ch=0
    // produces zero transverse displacement, and at a nearly straight locked
    // bend sh remains finite even if the longitudinal distance is unchanged.
    let x = l1 * ((l1 - l2) + 2. * l2 * ch * ch) / d;
    let y = 2. * l1 * l2 * sh * ch / d;
    let middle = add(origin, add(mul(direction, x), mul(side, y)));
    let tip = add(origin, mul(direction, d));
    let a = sub(middle, origin);
    let b = sub(tip, middle);
    let coordinate_error = coord.max(reach) * 64. * f64::EPSILON;
    if (len(a) - l1).abs() > l1 * 1e-8 + coordinate_error
        || (len(b) - l2).abs() > l2 * 1e-8 + coordinate_error
    {
        return Err("IK target precision lost the declared bone length".into());
    }
    let (ua, ub) = (unit(a)?, unit(b)?);
    let bend = len(cross(ua, ub)).atan2(dot(ua, ub)).to_degrees();
    let angle_tol = 1e-7 + (coordinate_error / l1.min(l2)).to_degrees();
    if bend < limits[0] - angle_tol || bend > limits[1] + angle_tol {
        return Err("IK numerical bend escaped requested limit".into());
    }
    Ok(Geometry {
        middle,
        tip,
        plane_normal: normal,
        requested_distance: wanted,
        solved_distance: d,
        bend_degrees: bend,
        clamped: wanted != d,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    fn close(a: V3, b: V3, t: f64) {
        assert!(len(sub(a, b)) < t, "{a:?} vs {b:?}");
    }
    #[test]
    fn analytic_asymmetric_geometry_and_pole_mirror() {
        let g = geometry(
            [0.; 3],
            [3., 0., 0.],
            [0., 4., 0.],
            2.,
            3.,
            [0., 180.],
            false,
        )
        .unwrap();
        close(g.middle, [2. / 3., (32.0_f64).sqrt() / 3., 0.], 1e-12);
        close(g.tip, [3., 0., 0.], 1e-12);
        let other = geometry(
            [0.; 3],
            [3., 0., 0.],
            [0., -4., 0.],
            2.,
            3.,
            [0., 180.],
            false,
        )
        .unwrap();
        close(other.middle, [g.middle[0], -g.middle[1], 0.], 1e-12);
        assert!(!g.clamped);
    }
    #[test]
    fn reach_limits_and_fold_singularities() {
        assert!(geometry(
            [0.; 3],
            [6., 0., 0.],
            [0., 1., 0.],
            2.,
            3.,
            [0., 180.],
            false
        )
        .unwrap_err()
        .contains("unreachable"));
        let g = geometry(
            [0.; 3],
            [6., 0., 0.],
            [0., 1., 0.],
            2.,
            3.,
            [0., 180.],
            true,
        )
        .unwrap();
        assert!(g.clamped);
        close(g.tip, [5., 0., 0.], 1e-12);
        assert!(g.bend_degrees < 1e-9);
        let g = geometry(
            [0.; 3],
            [0.5, 0., 0.],
            [0., 1., 0.],
            2.,
            3.,
            [20., 110.],
            true,
        )
        .unwrap();
        assert!(g.clamped);
        assert!((g.bend_degrees - 110.).abs() < 1e-9);
        assert!(g.solved_distance > 0.5);
        assert!(
            geometry([0.; 3], [0.; 3], [0., 1., 0.], 2., 2., [0., 180.], true)
                .unwrap_err()
                .contains("no unique")
        );
        assert!(geometry(
            [0.; 3],
            [1., 0., 0.],
            [2., 0., 0.],
            2.,
            3.,
            [0., 180.],
            false
        )
        .unwrap_err()
        .contains("collinear"));
    }
    #[test]
    fn near_axis_pole_and_tiny_or_folded_exact_bend_constraints() {
        let target = [1.2323412, 2.7467291, -0.8376183];
        let direction = unit(target).unwrap();
        let side = unit(cross(direction, [0., 0., 1.])).unwrap();
        // A valid pole just above the refusal threshold used to reject
        // after projection cancellation corrupted the two bone lengths.
        let pole = add(mul(direction, 5.), mul(side, 5e-9));
        let g = geometry([0.; 3], target, pole, 2., 2., [0., 180.], false).unwrap();
        close(g.tip, target, 1e-12);
        assert!((len(g.middle) - 2.).abs() < 1e-12);
        assert!((len(sub(g.tip, g.middle)) - 2.).abs() < 1e-12);
        assert!(dot(g.middle, side) > 0.);
        let ambiguous = add(mul(direction, 5.), mul(side, 5e-11));
        assert!(
            geometry([0.; 3], target, ambiguous, 2., 2., [0., 180.], false)
                .unwrap_err()
                .contains("collinear")
        );
        for angle in [0., 1e-8, 1e-6, 1e-5, 0.01, 179.99, 179.999999, 180.] {
            let g = geometry(
                [0.; 3],
                [4.1, 0., 0.],
                [0., 1., 0.],
                2.,
                2.1,
                [angle, angle],
                true,
            )
            .unwrap();
            assert!(
                (g.bend_degrees - angle).abs() < 1e-10,
                "{angle}: {}",
                g.bend_degrees
            );
            if angle == 0. || angle == 180. {
                assert_eq!(g.middle[1], 0.);
            } else {
                assert!(g.middle[1] > 0.);
            }
            assert!((len(g.middle) - 2.).abs() < 1e-12);
            assert!((len(sub(g.tip, g.middle)) - 2.1).abs() < 1e-12);
        }
    }
    #[test]
    fn many_nonaxis_poses_and_swing_endpoint() {
        for i in 1..100 {
            let phi = i as f64 * 0.193;
            let dir = [phi.cos() * 0.8, phi.sin() * 0.8, 0.6];
            let origin = [1.3, -2.4, 4.7];
            let target = add(origin, mul(dir, 0.5 + i as f64 * 0.039));
            let g = geometry(
                origin,
                target,
                add(origin, [0.8, 0.9, -0.2]),
                2.5,
                2.,
                [0., 180.],
                false,
            )
            .unwrap();
            close(g.tip, target, 1e-9);
            assert!((g.requested_distance - g.solved_distance).abs() < 1e-9);
            let old = unit([0.1, 0.3, -0.7]).unwrap();
            let want = unit(sub(g.middle, origin)).unwrap();
            let q = swing(old, want, g.plane_normal).unwrap();
            close(rotate(q, old), want, 1e-10);
        }
        let q = swing([1., 0., 0.], [-1., 0., 0.], [0., 0., 1.]).unwrap();
        close(rotate(q, [1., 0., 0.]), [-1., 0., 0.], 1e-12);
    }
}
