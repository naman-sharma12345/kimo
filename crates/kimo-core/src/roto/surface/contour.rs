//! Normal-flow constraints for texture-poor regions. Only the normal
//! component of an edge match is observable (the aperture problem).
use super::*;

pub(super) struct Edge {
    p: P,
    tangent: P,
    contrast: f64,
}

fn diff(img: &Plane, p: P, n: P, d: f64) -> Option<f64> {
    let at = |s: f64| img.sample((p.0 + n.0 * s, p.1 + n.1 * s));
    Some((at(d + 0.75)? - at(d - 0.75)?) as f64)
}

pub(super) fn anchors(poly: &[P], image: &Plane) -> Vec<Edge> {
    let mut out = Vec::new();
    let segments = poly.iter().zip(poly.iter().cycle().skip(1));
    let length = segments
        .clone()
        .map(|(a, b)| (a.0 - b.0).hypot(a.1 - b.1))
        .sum::<f64>();
    let step = (length / 96.).max(2.);
    let mut next = step * 0.5;
    for (a, b) in segments {
        let l = (b.0 - a.0).hypot(b.1 - a.1);
        if l <= 1e-9 {
            continue;
        }
        let t = ((b.0 - a.0) / l, (b.1 - a.1) / l);
        while next < l {
            let p = (a.0 + t.0 * next, a.1 + t.1 * next);
            let n = (-t.1, t.0);
            if let Some(contrast) = diff(image, p, n, 0.).filter(|v| v.abs() >= 14.) {
                out.push(Edge {
                    p,
                    tangent: t,
                    contrast,
                });
            }
            next += step;
        }
        next -= l;
    }
    out
}

struct Constraint {
    jac: [f64; 8],
    delta: f64,
    weight: f64,
}

impl Tracker {
    pub(super) fn contours(&self, img: &Plane, pred: H3, search: usize) -> Option<Estimate> {
        if self.edges.len() < 8 {
            return None;
        }
        let size = self.span;
        let m = match self.model {
            Model::Translation => 2,
            Model::Similarity => 4,
            Model::Affine => 6,
            Model::Perspective => 8,
        };
        let mut pose = pred;
        let mut rms = 0.;
        let mut inliers = 0;
        for round in 0..4 {
            let center = trackmath::apply(&pose, self.center)?;
            let mut rows = Vec::new();
            let r = if round == 0 { search.min(24) as i32 } else { 4 };
            for edge in &self.edges {
                let q = trackmath::apply(&pose, edge.p)?;
                let t = trackmath::apply(
                    &pose,
                    (edge.p.0 + edge.tangent.0, edge.p.1 + edge.tangent.1),
                )?;
                let length = (t.0 - q.0).hypot(t.1 - q.1).max(1e-8);
                let (nx, ny) = ((q.1 - t.1) / length, (t.0 - q.0) / length);
                let score = |d: f64| {
                    let slope = diff(img, q, (nx, ny), d).unwrap_or_default() / edge.contrast;
                    if slope <= 0.15 {
                        return 0.;
                    }
                    slope.min(1.2) * (-0.5 * (d / r as f64).powi(2)).exp()
                };
                let (mut delta, mut weight) = (0., 0.);
                for i in -r..=r {
                    let s = score(i as f64);
                    if s > weight {
                        delta = i as f64;
                        weight = s;
                    }
                }
                if weight < 0.24 {
                    continue;
                }
                let (a, b) = (score(delta - 1.), score(delta + 1.));
                delta += (0.5 * (b - a) / (2. * weight - a - b).max(1e-8)).clamp(-0.5, 0.5);
                let (x, y) = ((q.0 - center.0) / size, (q.1 - center.1) / size);
                let dot = nx * x + ny * y;
                let mut jac = [nx, ny, nx * x, nx * y, ny * x, ny * y, -dot * x, -dot * y];
                if m == 4 {
                    jac[2] = dot;
                    jac[3] = ny * x - nx * y;
                }
                rows.push(Constraint { jac, delta, weight });
            }
            if rows.len() < 8.max(m + 2) || rows.len() * 3 < self.edges.len() {
                return None;
            }
            let mut step = vec![0.; m];
            for _ in 0..3 {
                let mut lhs = vec![vec![0.; m]; m];
                let mut rhs = vec![0.; m];
                for row in &rows {
                    let err = (0..m).map(|j| row.jac[j] * step[j]).sum::<f64>() - row.delta;
                    let weight = row.weight / err.abs().max(1.);
                    for j in 0..m {
                        rhs[j] += weight * row.jac[j] * row.delta;
                        for k in 0..m {
                            lhs[j][k] += weight * row.jac[j] * row.jac[k];
                        }
                    }
                }
                // Do not claim a pose from one straight edge.
                if lhs[0][0] * lhs[1][1] - lhs[0][1].powi(2) < 0.1 {
                    return None;
                }
                for j in 0..m {
                    lhs[j][j] += if j >= 6 { 0.05 } else { 0.002 };
                }
                if !trackmath::solve_linear(&mut lhs, &mut rhs) {
                    return None;
                }
                step = rhs;
            }
            let (cx, cy) = center;
            let mut delta = IDENT;
            delta[0][2] = step[0];
            delta[1][2] = step[1];
            if m == 4 {
                delta[0][0] += step[2] / size;
                delta[1][1] += step[2] / size;
                delta[0][1] = -step[3] / size;
                delta[1][0] = step[3] / size;
            } else if m >= 6 {
                for j in 0..4 {
                    delta[j / 2][j % 2] += step[j + 2] / size;
                }
                if m == 8 {
                    delta[2][0] = step[6] / size.powi(2);
                    delta[2][1] = step[7] / size.powi(2);
                }
            }
            let shift = |x, y| [[1., 0., x], [0., 1., y], [0., 0., 1.]];
            pose = trackmath::mul(
                &shift(cx, cy),
                &trackmath::mul(&delta, &trackmath::mul(&shift(-cx, -cy), &pose)),
            );
            let points = mask_track::apply_to_path(&self.points, &pose, img.w, img.h);
            if !valid(&self.points, &points, img.w, img.h) {
                return None;
            }
            let errors: Vec<f64> = rows
                .iter()
                .map(|row| row.delta)
                .filter(|d| d.abs() < 1.75)
                .collect();
            inliers = errors.len();
            rms = (errors.iter().map(|v| v * v).sum::<f64>() / inliers.max(1) as f64).sqrt();
        }
        if inliers < 8 || inliers * 2 < self.edges.len() {
            return None;
        }
        let confidence = 0.85 * inliers as f64 / self.edges.len() as f64 / (1. + rms);
        Some(Estimate {
            pose,
            hits: vec![],
            confidence,
            inliers,
            rms,
        })
    }
}
