//! Independent references for the production layer transform, not the sampler
//! in isolation. The reference projects *source texels forward* and clips in
//! output space. The renderer gathers a square footprint in source space.
use kimo_core::{effects::Frame, quality, render};

#[test]
fn diagonal_impulse_has_the_analytic_triangle_coverage() {
    let _q = quality::enter(true, 9);
    let mut src = Frame::new(9, 9);
    let i = (5 * 9 + 5) * 4;
    src.d[i..i + 4].copy_from_slice(&[1.5, 0.25, -0.1, 0.75]);
    let out = render::transform(&src, 0.5, 45., 0., 0.);
    // The central output pixel projects to |x|+|y| <= sqrt(2).
    // It cuts a triangle out of the impulse at source offset (+1,+1).
    // The old square approximation used 0.25/4 = 6.25% (before opacity).
    let center = (4 * 9 + 4) * 4;
    let want = 0.75 * 0.5 * (2f64.sqrt() - 1.).powi(2) / 4.;
    assert!((f64::from(out.d[center + 3]) - want).abs() < 2e-8);
    for k in 0..3 {
        assert!((out.d[center + k] - src.d[i + k]).abs() < 2e-5);
    }
    // The entire impulse remains in output bounds even after spinning it.
    let mass: f32 = out.d.chunks_exact(4).map(|p| p[3]).sum();
    assert!((mass - 0.75 * 0.25).abs() < 2e-6);
}

type Point = [f64; 2];

fn clip(vertices: &[Point], axis: usize, bound: f64, sign: f64) -> Vec<Point> {
    let mut out = Vec::new();
    let Some(&last) = vertices.last() else {
        return out;
    };
    let mut prev = last;
    for &next in vertices {
        let a = sign * (prev[axis] - bound);
        let b = sign * (next[axis] - bound);
        if (a >= 0.) != (b >= 0.) {
            let t = a / (a - b);
            out.push(std::array::from_fn(|d| prev[d] + t * (next[d] - prev[d])));
        }
        if b >= 0. {
            out.push(next);
        }
        prev = next;
    }
    out
}

fn clipped_area(quad: &[Point], x: usize, y: usize) -> f64 {
    let mut poly = quad.to_vec();
    for (axis, c) in [(0, x as f64), (1, y as f64)] {
        poly = clip(&poly, axis, c - 0.5, 1.);
        poly = clip(&poly, axis, c + 0.5, -1.);
    }
    if poly.len() < 3 {
        return 0.;
    }
    // Fan about first vertex to avoid translation-dependent cancellation.
    (1..poly.len() - 1)
        .map(|i| {
            (poly[i][0] - poly[0][0]) * (poly[i + 1][1] - poly[0][1])
                - (poly[i][1] - poly[0][1]) * (poly[i + 1][0] - poly[0][0])
        })
        .sum::<f64>()
        .abs()
        * 0.5
}

#[test]
fn off_center_hdr_rgba_matches_forward_polygon_reference() {
    let (w, h) = (9, 6); // odd/even axes exercise the half-pixel pivot
    let _q = quality::enter(true, h);
    let mut src = Frame::new(w, h);
    for (i, p) in src.d.chunks_exact_mut(4).enumerate() {
        let a = [0., 0.125, 0.5, 1.][i % 4];
        p.copy_from_slice(&[
            if a == 0. { 20. } else { (i % 3) as f32 - 0.25 },
            (i % 5) as f32 / 4.,
            (i % 11) as f32 / 7.,
            a,
        ]);
    }
    for (deg, scale, dx, dy) in [
        (45f64, 0.5, 0.23, -0.41),
        (-33., 0.97, 2.1, -1.2),
        (90., 0.75, -0.2, 0.6),
        (179.999, 0.11, 0.03, 0.4),
        (-81.3, 0.25, -3.1, 2.55),
        (131., 0.0001, 1.49, -0.5001),
        (27., 0.01, -4.25, -2.75), // fully left/above pixel (0,0)'s centre
    ] {
        let f = render::transform(&src, scale, deg, dx, dy);
        let mut reference = vec![[0.; 4]; w * h];
        let (s, c) = deg.to_radians().sin_cos();
        let (cx, cy) = ((w - 1) as f64 / 2., (h - 1) as f64 / 2.);
        for (i, p) in src.d.chunks_exact(4).enumerate() {
            if p[3] == 0. {
                continue;
            }
            let quad = [[-0.5, -0.5], [0.5, -0.5], [0.5, 0.5], [-0.5, 0.5]].map(|corner| {
                let x = (i % w) as f64 + corner[0] - cx;
                let y = (i / w) as f64 + corner[1] - cy;
                [
                    cx + dx + scale * (c * x - s * y),
                    cy + dy + scale * (s * x + c * y),
                ]
            });
            for (j, dst) in reference.iter_mut().enumerate() {
                let alpha = clipped_area(&quad, j % w, j / w) * f64::from(p[3]);
                dst[3] += alpha;
                for k in 0..3 {
                    dst[k] += alpha * f64::from(quality::to_linear(p[k]));
                }
            }
        }
        for (j, (actual, want)) in f.d.chunks_exact(4).zip(reference).enumerate() {
            let a = f64::from(actual[3]);
            assert!(
                (a - want[3]).abs() < 2e-7,
                "{deg}° pixel {j}: alpha {a} vs {}",
                want[3]
            );
            for k in 0..3 {
                let light = f64::from(quality::to_linear(actual[k])) * a;
                assert!(
                    (light - want[k]).abs() < 1e-5,
                    "{deg}° pixel {j}: channel {k}"
                );
            }
        }
    }
}
