//! Matrix-free closed-form RGB matting with exact Dirichlet trimap
//! constraints, independently implemented from Levin, Lischinski & Weiss,
//! "A Closed-Form Solution to Natural Image Matting", PAMI 2008,
//! DOI 10.1109/TPAMI.2007.1177 (local affine model / matting Laplacian).
//! Reference: https://people.csail.mit.edu/alevin/papers/Matting-Levin-Lischinski-Weiss-PAMI-o.pdf
//! Use clipped 3×3 windows at raster boundaries. Never allocate a dense
//! pixel×pixel matrix. Retain only windows touching the unknown band.
use super::{Frame, Settings};

pub(super) const BG: i32 = -1;
pub(super) const FG: i32 = -2;
pub(super) const MAX_UNKNOWN: usize = 1_000_000;
const MAX_WINDOWS: usize = 2_000_000;
const MAX_SAMPLE_VISITS: usize = 1_000_000_000;

fn filled<T: Copy>(n: usize, value: T) -> Result<Vec<T>, String> {
    let mut v = Vec::new();
    v.try_reserve_exact(n)
        .map_err(|e| format!("closed-form matte workspace allocation: {e}"))?;
    v.resize(n, value);
    Ok(v)
}
type V3 = [f64; 3];
type M3 = [[f64; 3]; 3];
fn dot3(a: V3, b: V3) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn mul(m: &M3, v: V3) -> V3 {
    [dot3(m[0], v), dot3(m[1], v), dot3(m[2], v)]
}
fn inverse(a: M3) -> Result<M3, String> {
    // Cholesky of a symmetric regularized covariance; reject ill-conditioned input.
    let mut l = [[0.; 3]; 3];
    for i in 0..3 {
        for j in 0..=i {
            let v = a[i][j] - (0..j).map(|k| l[i][k] * l[j][k]).sum::<f64>();
            if i == j {
                if !v.is_finite() || v <= 0. {
                    return Err("closed-form matte regularized covariance is not positive definite; increase epsilon".into());
                }
                l[i][j] = v.sqrt();
            } else {
                l[i][j] = v / l[j][j];
            }
        }
    }
    let mut result = [[0.; 3]; 3];
    for col in 0..3 {
        let mut y = [0.; 3];
        let mut x = [0.; 3];
        for i in 0..3 {
            y[i] = (f64::from((i == col) as u8) - (0..i).map(|k| l[i][k] * y[k]).sum::<f64>())
                / l[i][i];
        }
        for i in (0..3).rev() {
            x[i] = (y[i] - (i + 1..3).map(|k| l[k][i] * x[k]).sum::<f64>()) / l[i][i];
        }
        for i in 0..3 {
            result[i][col] = x[i];
        }
    }
    for i in 0..3 {
        for j in i + 1..3 {
            let v = (result[i][j] + result[j][i]) * 0.5;
            result[i][j] = v;
            result[j][i] = v;
        }
    }
    if result.iter().flatten().all(|v| v.is_finite()) {
        Ok(result)
    } else {
        Err("closed-form matte inverse overflow; adjust guide_scale/epsilon".into())
    }
}
#[derive(Clone, Debug)]
struct Window {
    center: usize,
    mean: V3,
    inv: M3,
    count: usize,
}
fn window_ids(center: usize, w: usize, h: usize) -> ([usize; 9], usize) {
    let (x, y) = (center % w, center / w);
    let mut ids = [0usize; 9];
    let mut n = 0;
    for yy in y.saturating_sub(1)..=(y + 1).min(h - 1) {
        for xx in x.saturating_sub(1)..=(x + 1).min(w - 1) {
            ids[n] = yy * w + xx;
            n += 1;
        }
    }
    (ids, n)
}
fn guide(src: &Frame, i: usize, scale: f64) -> V3 {
    let p = &src.d[i * 4..i * 4 + 3];
    [
        f64::from(p[0]) / scale,
        f64::from(p[1]) / scale,
        f64::from(p[2]) / scale,
    ]
}
fn centered(src: &Frame, i: usize, scale: f64, mean: V3) -> V3 {
    let a = guide(src, i, scale);
    [a[0] - mean[0], a[1] - mean[1], a[2] - mean[2]]
}
struct Operator<'a> {
    source: &'a Frame,
    labels: &'a [i32],
    scale: f64,
    windows: Vec<Window>,
    diagonal: Vec<f64>,
    visits: usize,
}
impl<'a> Operator<'a> {
    fn new(
        source: &'a Frame,
        labels: &'a [i32],
        unknown: usize,
        s: &Settings,
    ) -> Result<Self, String> {
        let (w, h) = (source.w, source.h);
        let n = w.checked_mul(h).ok_or("closed-form matte size overflow")?;
        if labels.len() != n || unknown == 0 || unknown > MAX_UNKNOWN {
            return Err(
                "closed-form matte unknown raster exceeds one million samples or is invalid".into(),
            );
        }
        crate::resource_limits::reserve(
            n.checked_add(unknown)
                .ok_or("closed-form matte label check allocation overflow")?,
        )?;
        let mut active = filled(n, false)?;
        let mut seen = filled(unknown, false)?;
        for (i, &label) in labels.iter().enumerate() {
            if i % 65536 == 0 {
                crate::guard::check();
            }
            if label >= 0 {
                let slot = seen
                    .get_mut(label as usize)
                    .ok_or("closed-form matte invalid unknown index")?;
                if *slot {
                    return Err("closed-form matte duplicate unknown index".into());
                }
                *slot = true;
                let (ids, m) = window_ids(i, w, h);
                for &center in &ids[..m] {
                    active[center] = true;
                }
            } else if label != BG && label != FG {
                return Err("closed-form matte invalid constraint label".into());
            }
        }
        if seen.iter().any(|v| !*v) {
            return Err("closed-form matte incomplete unknown index map".into());
        }
        drop(seen);
        let count = active.iter().filter(|v| **v).count();
        if count == 0 || count > MAX_WINDOWS {
            return Err(
                "closed-form matte active windows exceed two million; tighten or reduce trimap"
                    .into(),
            );
        }
        // Operator, diagonals, b/x/r/z/p/Ap PCG vectors, and modest spare.
        crate::resource_limits::reserve(
            count
                .checked_mul(std::mem::size_of::<Window>())
                .and_then(|v| v.checked_add(unknown * 72))
                .ok_or("closed-form matte workspace overflow")?,
        )?;
        let mut windows = Vec::new();
        windows
            .try_reserve_exact(count)
            .map_err(|e| format!("closed-form matte active windows: {e}"))?;
        let mut diagonal = filled(unknown, 0.)?;
        let mut visits = 0usize;
        for (center, use_window) in active.into_iter().enumerate() {
            if center % 4096 == 0 {
                crate::guard::check();
            }
            if !use_window {
                continue;
            }
            let (ids, m) = window_ids(center, w, h);
            let inv_count = 1. / m as f64;
            let mut mean = [0.; 3];
            for &i in &ids[..m] {
                let g = guide(source, i, s.guide_scale);
                for j in 0..3 {
                    mean[j] += g[j] * inv_count;
                }
            }
            let mut cov = [[0.; 3]; 3];
            for &i in &ids[..m] {
                let d = centered(source, i, s.guide_scale, mean);
                for r in 0..3 {
                    for c in 0..3 {
                        cov[r][c] += d[r] * d[c] * inv_count;
                    }
                }
            }
            for j in 0..3 {
                cov[j][j] += s.epsilon * inv_count;
            }
            let inv = inverse(cov)?;
            for &i in &ids[..m] {
                let label = labels[i];
                if label >= 0 {
                    let d = centered(source, i, s.guide_scale, mean);
                    let v = 1. - inv_count * (1. + dot3(d, mul(&inv, d)));
                    if !v.is_finite() || v < -1e-9 {
                        return Err(
                            "closed-form matte invalid Laplacian diagonal; adjust epsilon".into(),
                        );
                    }
                    diagonal[label as usize] += v.max(0.);
                }
            }
            windows.push(Window {
                center,
                mean,
                inv,
                count: m,
            });
            visits = visits
                .checked_add(m * 2)
                .ok_or("closed-form matte work overflow")?;
        }
        if diagonal.iter().any(|d| !d.is_finite() || *d <= 1e-14) {
            return Err("closed-form matte degenerate unknown constraints; increase epsilon or tighten trimap".into());
        }
        Ok(Self {
            source,
            labels,
            scale: s.guide_scale,
            windows,
            diagonal,
            visits,
        })
    }
    // L v = sum over windows [v_i - mean(v) - d_i^T (Σ+ε/m I)^-1
    //                   (sum_j d_j v_j / m)].
    // Accumulate only unknown rows. The value callback supplies either the
    // current unknown vector (known entries zero), or the hard known trimap.
    fn apply(
        &self,
        out: &mut [f64],
        value: impl Fn(i32) -> f64,
        budget: &mut usize,
    ) -> Result<(), String> {
        *budget = budget.checked_sub(self.visits).ok_or(
            "closed-form matte iteration work limit exceeded; tighten trimap or lower resolution",
        )?;
        out.fill(0.);
        let (w, h) = (self.source.w, self.source.h);
        for (k, window) in self.windows.iter().enumerate() {
            if k % 2048 == 0 {
                crate::guard::check();
            }
            let (ids, m) = window_ids(window.center, w, h);
            debug_assert_eq!(m, window.count);
            let im = 1. / m as f64;
            let mut mean_v = 0.;
            let mut cross = [0.; 3];
            let mut vs = [0.; 9];
            let mut ds = [[0.; 3]; 9];
            for (j, &i) in ids[..m].iter().enumerate() {
                let v = value(self.labels[i]);
                let d = centered(self.source, i, self.scale, window.mean);
                vs[j] = v;
                ds[j] = d;
                mean_v += v * im;
                for channel in 0..3 {
                    cross[channel] += d[channel] * v * im;
                }
            }
            let projection = mul(&window.inv, cross);
            for (j, &i) in ids[..m].iter().enumerate() {
                let label = self.labels[i];
                if label >= 0 {
                    out[label as usize] += vs[j] - mean_v - dot3(ds[j], projection);
                }
            }
        }
        Ok(())
    }
    fn unknown(&self, x: &[f64], out: &mut [f64], budget: &mut usize) -> Result<(), String> {
        self.apply(out, |l| if l >= 0 { x[l as usize] } else { 0. }, budget)
    }
}
fn dot(a: &[f64], b: &[f64]) -> f64 {
    let (mut sum, mut correction) = (0f64, 0f64);
    for (i, (&a, &b)) in a.iter().zip(b).enumerate() {
        if i % 65536 == 0 {
            crate::guard::check();
        }
        let v = a * b;
        let t = sum + v;
        correction += if sum.abs() >= v.abs() {
            (sum - t) + v
        } else {
            (v - t) + sum
        };
        sum = t;
    }
    sum + correction
}
#[derive(Debug)]
pub(super) struct Solution {
    pub(super) alpha: Vec<f64>,
    pub(super) iterations: usize,
    pub(super) residual_rms: f64,
    pub(super) clipped: usize,
}
fn completed(mut x: Vec<f64>, iters: usize, rms: f64) -> Result<Solution, String> {
    let mut clipped = 0;
    for a in &mut x {
        if !a.is_finite() {
            return Err("closed-form matte solution contains a nonfinite alpha".into());
        }
        if !(0.0..=1.0).contains(a) {
            clipped += 1;
            *a = a.clamp(0., 1.);
        }
    }
    Ok(Solution {
        alpha: x,
        iterations: iters,
        residual_rms: rms,
        clipped,
    })
}
pub(super) fn solve(
    source: &Frame,
    labels: &[i32],
    unknown: usize,
    s: &Settings,
) -> Result<Solution, String> {
    if unknown == 0 {
        return completed(Vec::new(), 0, 0.);
    }
    let op = Operator::new(source, labels, unknown, s)?;
    let mut budget = MAX_SAMPLE_VISITS
        .checked_sub(op.visits.saturating_mul(2))
        .ok_or("closed-form matte setup work limit")?;
    let mut b = filled(unknown, 0.)?;
    op.apply(&mut b, |l| if l == FG { 1. } else { 0. }, &mut budget)?;
    for v in &mut b {
        *v = -*v;
    }
    let mut x = filled(unknown, 0.5)?;
    let mut ap = filled(unknown, 0.)?;
    op.unknown(&x, &mut ap, &mut budget)?;
    let mut r = filled(unknown, 0.)?;
    for j in 0..unknown {
        r[j] = b[j] - ap[j];
    }
    // Relative to the hard-constraint RHS, or absolute per-pixel RMS for
    // nearly zero RHS. No tolerance normalized by the initial error.
    let target = s.tolerance * dot(&b, &b).sqrt().max((unknown as f64).sqrt());
    let mut rms = dot(&r, &r).sqrt();
    if rms <= target {
        return completed(x, 0, rms / (unknown as f64).sqrt());
    }
    let mut z = filled(unknown, 0.)?;
    for j in 0..unknown {
        z[j] = r[j] / op.diagonal[j];
    }
    let mut direction = filled(unknown, 0.)?;
    direction.copy_from_slice(&z);
    let mut rz = dot(&r, &z);
    for iteration in 1..=s.iterations {
        crate::guard::check();
        op.unknown(&direction, &mut ap, &mut budget)?;
        let d = dot(&direction, &ap);
        if !rz.is_finite() || rz <= 0. || !d.is_finite() || d <= 0. {
            return Err("closed-form matte PCG lost positive definiteness; increase epsilon or tighten trimap".into());
        }
        let step = rz / d;
        if !step.is_finite() {
            return Err("closed-form matte PCG step overflow".into());
        }
        for j in 0..unknown {
            x[j] += step * direction[j];
            r[j] -= step * ap[j];
        }
        rms = dot(&r, &r).sqrt();
        // Always verify true residual before claiming convergence;
        // periodic restart limits recurrence error drift.
        let restart = rms <= target || iteration % 64 == 0;
        if restart {
            op.unknown(&x, &mut ap, &mut budget)?;
            for j in 0..unknown {
                r[j] = b[j] - ap[j];
            }
            rms = dot(&r, &r).sqrt();
            if rms <= target {
                return completed(x, iteration, rms / (unknown as f64).sqrt());
            }
        }
        for j in 0..unknown {
            z[j] = r[j] / op.diagonal[j];
        }
        let next = dot(&r, &z);
        if !next.is_finite() || next <= 0. {
            return Err("closed-form matte invalid preconditioned residual".into());
        }
        if restart {
            direction.copy_from_slice(&z);
        } else {
            let beta = next / rz;
            for j in 0..unknown {
                direction[j] = z[j] + beta * direction[j];
            }
        }
        rz = next;
    }
    // A final fresh residual is more honest than the last CG recurrence.
    op.unknown(&x, &mut ap, &mut budget)?;
    for j in 0..unknown {
        r[j] = b[j] - ap[j];
    }
    rms = dot(&r, &r).sqrt();
    if rms <= target {
        return completed(x, s.iterations, rms / (unknown as f64).sqrt());
    }
    Err(format!("closed-form matte PCG did not converge in {} iterations (true residual RMS {:.3e}); increase iterations/epsilon or tighten trimap",s.iterations,rms/(unknown as f64).sqrt()))
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::vfx_graph::closed_form_matte::settings;
    use serde_json::json;
    // Independent dense matrix from literal paper formula. Adjugate inverse
    // and pivoted dense elimination deliberately do not reuse PCG/Cholesky.
    fn adj(a: M3) -> M3 {
        let [[a, b, c], [d, e, f], [g, h, i]] = a;
        let det = a * (e * i - f * h) - b * (d * i - f * g) + c * (d * h - e * g);
        [
            [
                (e * i - f * h) / det,
                (c * h - b * i) / det,
                (b * f - c * e) / det,
            ],
            [
                (f * g - d * i) / det,
                (a * i - c * g) / det,
                (c * d - a * f) / det,
            ],
            [
                (d * h - e * g) / det,
                (b * g - a * h) / det,
                (a * e - b * d) / det,
            ],
        ]
    }
    fn dense(src: &Frame, epsilon: f64) -> Vec<Vec<f64>> {
        let n = src.w * src.h;
        let mut l = vec![vec![0.; n]; n];
        for y in 0..src.h {
            for x in 0..src.w {
                let mut ids = vec![];
                for yy in y.saturating_sub(1)..=(y + 1).min(src.h - 1) {
                    for xx in x.saturating_sub(1)..=(x + 1).min(src.w - 1) {
                        ids.push(yy * src.w + xx);
                    }
                }
                let m = ids.len() as f64;
                let mu: V3 = std::array::from_fn(|j| {
                    ids.iter()
                        .map(|&i| f64::from(src.d[i * 4 + j]))
                        .sum::<f64>()
                        / m
                });
                let dev = |i: usize, j: usize| f64::from(src.d[i * 4 + j]) - mu[j];
                let cov: M3 = std::array::from_fn(|a| {
                    std::array::from_fn(|b| {
                        ids.iter().map(|&i| dev(i, a) * dev(i, b)).sum::<f64>() / m
                            + if a == b { epsilon / m } else { 0. }
                    })
                });
                let inv = adj(cov);
                for &i in &ids {
                    for &j in &ids {
                        let term = (0..3)
                            .map(|a| {
                                (0..3)
                                    .map(|b| dev(i, a) * inv[a][b] * dev(j, b))
                                    .sum::<f64>()
                            })
                            .sum::<f64>();
                        l[i][j] += (if i == j { 1. } else { 0. }) - (1. + term) / m;
                    }
                }
            }
        }
        l
    }
    fn dense_solve(l: &[Vec<f64>], labels: &[i32]) -> Vec<f64> {
        let unknown: Vec<_> = labels
            .iter()
            .enumerate()
            .filter_map(|(i, &v)| (v >= 0).then_some(i))
            .collect();
        let n = unknown.len();
        let mut a = vec![vec![0.; n + 1]; n];
        for (i, &p) in unknown.iter().enumerate() {
            for (j, &q) in unknown.iter().enumerate() {
                a[i][j] = l[p][q];
            }
            a[i][n] = -labels
                .iter()
                .enumerate()
                .filter(|(_, v)| **v == FG)
                .map(|(j, _)| l[p][j])
                .sum::<f64>();
        }
        for p in 0..n {
            let k = (p..n)
                .max_by(|&i, &j| a[i][p].abs().total_cmp(&a[j][p].abs()))
                .unwrap();
            a.swap(p, k);
            let z = a[p][p];
            assert!(z.abs() > 1e-12);
            for j in p..=n {
                a[p][j] /= z;
            }
            for i in 0..n {
                if i != p {
                    let v = a[i][p];
                    for j in p..=n {
                        a[i][j] -= v * a[p][j];
                    }
                }
            }
        }
        (0..n).map(|i| a[i][n].clamp(0., 1.)).collect()
    }
    #[test]
    fn matrix_free_closed_form_matches_independent_dense_laplacian() {
        let mut f = Frame::new(6, 5);
        let mut labels = vec![];
        let mut count = 0;
        for y in 0..f.h {
            for x in 0..f.w {
                let i = y * f.w + x;
                f.d[i * 4..i * 4 + 4].copy_from_slice(&[
                    0.1 * x as f32 + 0.031 * y as f32,
                    0.08 * y as f32 - 0.022 * x as f32,
                    0.02 * (x * y) as f32,
                    1.,
                ]);
                labels.push(if x == 0 {
                    BG
                } else if x == f.w - 1 {
                    FG
                } else {
                    let v = count;
                    count += 1;
                    v as i32
                });
            }
        }
        let s = settings(&json!({"epsilon":0.002,"tolerance":1e-8})).unwrap();
        let l = dense(&f, s.epsilon);
        for (i, row) in l.iter().enumerate() {
            assert!(row.iter().sum::<f64>().abs() < 1e-10);
            for (j, v) in row.iter().enumerate() {
                assert!((v - l[j][i]).abs() < 1e-10);
            }
        }
        let oracle = dense_solve(&l, &labels);
        let got = solve(&f, &labels, count, &s).unwrap();
        assert!(got.residual_rms < 1e-7);
        let error = got
            .alpha
            .iter()
            .zip(&oracle)
            .map(|(a, b)| (a - b).abs())
            .fold(0f64, f64::max);
        assert!(error < 2e-6, "matrix-free vs dense {error}");
    }
}
