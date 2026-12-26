//! Affine and dual-quaternion kernels, f64 until the vertex-stream boundary.
use super::super::{
    animate::quat_mat3,
    mesh::{Matrix, IDENTITY},
    vertex_stream::unit,
};
pub(super) type V3 = [f64; 3];
type Q = [f64; 4];
pub(super) fn dot(a: V3, b: V3) -> f64 {
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}
fn cross(a: V3, b: V3) -> V3 {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}
pub(super) fn mul(a: &Matrix, b: &Matrix) -> Matrix {
    std::array::from_fn(|i| std::array::from_fn(|j| (0..4).map(|k| a[i][k] * b[k][j]).sum()))
}
pub(super) fn inverse(m: &Matrix) -> Result<Matrix, String> {
    if m[3] != [0., 0., 0., 1.] || m.iter().flatten().any(|x| !x.is_finite()) {
        return Err("nonfinite/nonaffine skin matrix".into());
    }
    let r: [V3; 3] = std::array::from_fn(|i| [m[i][0], m[i][1], m[i][2]]);
    let co = [cross(r[1], r[2]), cross(r[2], r[0]), cross(r[0], r[1])];
    let det = dot(r[0], co[0]);
    let s = (0..3)
        .map(|j| r[0][j].hypot(r[1][j]).hypot(r[2][j]))
        .product::<f64>();
    if !det.is_finite() || !s.is_finite() || det <= 0. || det < 1e-7 * s {
        return Err("singular, reflected or ill-conditioned skin matrix".into());
    }
    let mut out = IDENTITY;
    for i in 0..3 {
        for j in 0..3 {
            out[i][j] = co[j][i] / det;
        }
        out[i][3] = -(0..3).map(|j| out[i][j] * m[j][3]).sum::<f64>();
    }
    let maxnorm = |a: &Matrix| {
        (0..3)
            .map(|i| (0..3).map(|j| a[i][j].abs()).sum::<f64>())
            .fold(0., f64::max)
    };
    if maxnorm(m) * maxnorm(&out) > 1e8 {
        return Err("ill-conditioned skin matrix (condition bound exceeds 1e8)".into());
    }
    if out.iter().flatten().any(|v| !v.is_finite()) {
        return Err("inverse skin matrix overflow".into());
    }
    Ok(out)
}
pub(super) fn transform(m: &Matrix, p: V3) -> V3 {
    std::array::from_fn(|i| (0..3).map(|j| m[i][j] * p[j]).sum::<f64>() + m[i][3])
}
pub(super) fn frame(m: &Matrix, n: V3, t: V3) -> Result<(V3, V3), String> {
    let inv = inverse(m)?;
    let n = unit(std::array::from_fn(|j| {
        (0..3).map(|k| inv[k][j] * n[k]).sum()
    }))?;
    let t = std::array::from_fn(|j| (0..3).map(|k| m[j][k] * t[k]).sum());
    let d = dot(n, t);
    Ok((n, unit(std::array::from_fn(|i| t[i] - n[i] * d))?))
}
pub(super) fn trs(t: V3, q: Q, s: V3) -> Matrix {
    let r = quat_mat3(q);
    let mut out = IDENTITY;
    for i in 0..3 {
        for j in 0..3 {
            out[i][j] = r[i][j] * s[j];
        }
        out[i][3] = t[i];
    }
    out
}
fn qdot(a: Q, b: Q) -> f64 {
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}
fn conj(q: Q) -> Q {
    [q[0], -q[1], -q[2], -q[3]]
}
fn qmul(a: Q, b: Q) -> Q {
    let [w, x, y, z] = a;
    let [v, i, j, k] = b;
    [
        w * v - x * i - y * j - z * k,
        w * i + x * v + y * k - z * j,
        w * j - x * k + y * v + z * i,
        w * k + x * j - y * i + z * v,
    ]
}
#[derive(Clone, Copy)]
pub(super) struct DualQuat {
    real: Q,
    dual: Q,
}
impl DualQuat {
    pub(super) fn from_rigid(m: &Matrix) -> Result<Self, String> {
        let r: [V3; 3] = std::array::from_fn(|i| [m[i][0], m[i][1], m[i][2]]);
        for i in 0..3 {
            for j in 0..3 {
                if (dot(r[i], r[j]) - f64::from(i == j)).abs() > 1e-8 {
                    return Err("dual_quaternion requires rigid relative skin transforms (use linear_blend for scale/shear)".into());
                }
            }
        }
        if (dot(r[0], cross(r[1], r[2])) - 1.).abs() > 1e-8 {
            return Err("dual_quaternion requires proper rotation".into());
        }
        // Largest quaternion component first: stable at trace=-1 (half turns).
        let vals = [
            1. + r[0][0] + r[1][1] + r[2][2],
            1. + r[0][0] - r[1][1] - r[2][2],
            1. - r[0][0] + r[1][1] - r[2][2],
            1. - r[0][0] - r[1][1] + r[2][2],
        ];
        let i = (0..4).max_by(|&a, &b| vals[a].total_cmp(&vals[b])).unwrap();
        let v = 0.5 * vals[i].sqrt();
        let s = 0.25 / v;
        let q = match i {
            0 => [
                v,
                (r[2][1] - r[1][2]) * s,
                (r[0][2] - r[2][0]) * s,
                (r[1][0] - r[0][1]) * s,
            ],
            1 => [
                (r[2][1] - r[1][2]) * s,
                v,
                (r[0][1] + r[1][0]) * s,
                (r[0][2] + r[2][0]) * s,
            ],
            2 => [
                (r[0][2] - r[2][0]) * s,
                (r[0][1] + r[1][0]) * s,
                v,
                (r[1][2] + r[2][1]) * s,
            ],
            _ => [
                (r[1][0] - r[0][1]) * s,
                (r[0][2] + r[2][0]) * s,
                (r[1][2] + r[2][1]) * s,
                v,
            ],
        };
        let real = q.map(|v| v / qdot(q, q).sqrt());
        let dual = qmul([0., m[0][3], m[1][3], m[2][3]], real).map(|x| x * 0.5);
        Ok(Self { real, dual })
    }
    pub(super) fn blend(palette: &[Self], weights: &[(usize, f64)]) -> Result<Matrix, String> {
        // weights sorted strongest first, equal weights use stable joint IDs.
        // Flip *both* quaternion halves when aligning hemispheres.
        let anchor = palette[weights[0].0].real;
        let mut r = [0.; 4];
        let mut d = [0.; 4];
        for &(j, w) in weights {
            let q = palette[j];
            let w = if qdot(anchor, q.real) < 0. { -w } else { w };
            for i in 0..4 {
                r[i] += q.real[i] * w;
                d[i] += q.dual[i] * w;
            }
        }
        let n = qdot(r, r).sqrt();
        if !n.is_finite() || n < 1e-8 {
            return Err("degenerate dual quaternion blend".into());
        }
        r = r.map(|x| x / n);
        d = d.map(|x| x / n);
        let proj = qdot(r, d);
        for i in 0..4 {
            d[i] -= proj * r[i];
        }
        let tr = qmul(d, conj(r));
        Ok(trs([tr[1] * 2., tr[2] * 2., tr[3] * 2.], r, [1.; 3]))
    }
}
