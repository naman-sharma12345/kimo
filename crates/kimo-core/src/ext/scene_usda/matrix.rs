//! Kimo matrices multiply column points. GfMatrix multiplies row points.
//! B=diag(1,-1,-1) changes both world and local basis without reflecting winding.
use crate::threed::{mesh::Matrix, vertex_stream::unit};
use std::fmt::Write;

pub(super) type V3 = [f64; 3];
pub(super) fn basis(v: V3) -> V3 {
    [v[0], -v[1], -v[2]]
}
fn cross(a: V3, b: V3) -> V3 {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}
fn dot(a: V3, b: V3) -> f64 {
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}
pub(super) fn inverse_linear(m: &Matrix) -> Result<[V3; 3], String> {
    let rows: [V3; 3] = std::array::from_fn(|i| [m[i][0], m[i][1], m[i][2]]);
    let cof = [
        cross(rows[1], rows[2]),
        cross(rows[2], rows[0]),
        cross(rows[0], rows[1]),
    ];
    let det = dot(rows[0], cof[0]);
    let volume = (0..3)
        .map(|c| m[0][c].hypot(m[1][c]).hypot(m[2][c]))
        .product::<f64>();
    if det == 0. || !det.is_finite() || !volume.is_finite() || det.abs() < 1e-6 * volume {
        return Err("singular/ill-conditioned affine transform".into());
    }
    Ok(std::array::from_fn(|i| {
        std::array::from_fn(|j| cof[j][i] / det)
    }))
}
/// Derive (already resolved) Kimo child local transform, including shear and mirrors.
pub(super) fn local(world: &Matrix, parent: Option<&Matrix>) -> Result<Matrix, String> {
    inverse_linear(world)?;
    let Some(p) = parent else { return Ok(*world) };
    let inv = inverse_linear(p)?;
    let mut m = *world;
    for i in 0..3 {
        for j in 0..4 {
            m[i][j] = (0..3)
                .map(|k| inv[i][k] * (world[k][j] - if j == 3 { p[k][3] } else { 0. }))
                .sum();
        }
    }
    // Refuse catastrophic cancellation rather than publishing a numerically different placement.
    for i in 0..3 {
        for j in 0..4 {
            let check =
                (0..3).map(|k| p[i][k] * m[k][j]).sum::<f64>() + if j == 3 { p[i][3] } else { 0. };
            if !check.is_finite() || (check - world[i][j]).abs() > 1e-9 * (1. + world[i][j].abs()) {
                return Err("parent-relative transform loses precision".into());
            }
        }
    }
    Ok(m)
}
pub(super) fn convert(m: &Matrix, scale: f64) -> Matrix {
    let b = [1., -1., -1.];
    std::array::from_fn(|i| {
        std::array::from_fn(|j| {
            if i == 3 {
                if j == 3 {
                    1.
                } else {
                    0.
                }
            } else if j == 3 {
                scale * b[i] * m[i][j]
            } else {
                b[i] * b[j] * m[i][j]
            }
        })
    })
}
pub(super) fn pose(cols: [V3; 3], t: V3) -> Matrix {
    std::array::from_fn(|i| {
        std::array::from_fn(|j| {
            if i == 3 {
                if j == 3 {
                    1.
                } else {
                    0.
                }
            } else if j == 3 {
                t[i]
            } else {
                cols[j][i]
            }
        })
    })
}
pub(super) fn travel(dir: V3) -> Result<Matrix, String> {
    let z = unit(basis(dir).map(|x| -x))?;
    let anchor = if z[1].abs() < 0.9 {
        [0., 1., 0.]
    } else {
        [1., 0., 0.]
    };
    let x = unit(cross(anchor, z))?;
    Ok(pose([x, cross(z, x), z], [0.; 3]))
}
pub(super) fn matrix_value(out: &mut String, m: &Matrix) -> Result<(), String> {
    if m.iter().flatten().any(|v| !v.is_finite()) {
        return Err("non-finite USD matrix".into());
    }
    out.push('(');
    for j in 0..4 {
        if j != 0 {
            out.push_str(", ");
        }
        write!(
            out,
            "({:e}, {:e}, {:e}, {:e})",
            m[0][j], m[1][j], m[2][j], m[3][j]
        )
        .unwrap();
    }
    out.push(')');
    Ok(())
}
pub(super) fn xform(out: &mut String, m: &Matrix) -> Result<(), String> {
    out.push_str("matrix4d xformOp:transform = ");
    matrix_value(out, m)?;
    out.push_str("\nuniform token[] xformOpOrder = [\"xformOp:transform\"]\n");
    Ok(())
}
pub(super) fn sampled_xforms<'a>(
    out: &mut String,
    frames: impl IntoIterator<Item = (f64, &'a Matrix)>,
) -> Result<(), String> {
    out.push_str("matrix4d xformOp:transform.timeSamples = {\n");
    for (code, m) in frames {
        write!(out, "{code:e}: ").unwrap();
        matrix_value(out, m)?;
        out.push_str(",\n");
    }
    out.push_str("}\n");
    Ok(())
}
