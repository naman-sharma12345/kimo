//! Deterministic matrix-free Dirichlet gradient-domain compositing.
//! A correction to the target rather than absolute RGB avoids a large
//! common exposure offset dominating the convergence residual.
//! Pérez, Gangnet & Blake, "Poisson Image Editing", SIGGRAPH 2003,
//! DOI 10.1145/882262.882269. Independently implemented five-point stencil
//! and incomplete Cholesky(0) preconditioned conjugate gradients.
use super::{Frame, Guidance, Settings};

pub(super) const MAX_UNKNOWN: usize = 524_288;
const MAX_ROW_VISITS: usize = 1_000_000_000;

pub(super) fn filled<T: Copy>(n: usize, value: T) -> Result<Vec<T>, String> {
    let mut v = Vec::new();
    v.try_reserve_exact(n)
        .map_err(|e| format!("poisson_patch workspace allocation: {e}"))?;
    v.resize(n, value);
    Ok(v)
}
fn check(i: usize) {
    if i % 16384 == 0 {
        crate::guard::check();
    }
}
fn visit(budget: &mut usize, n: usize, passes: usize) -> Result<(), String> {
    *budget = budget
        .checked_sub(n.checked_mul(passes).ok_or("poisson_patch work overflow")?)
        .ok_or("poisson_patch bounded solve work exhausted; reduce the selected region")?;
    Ok(())
}
fn dot(a: &[f64], b: &[f64]) -> f64 {
    let (mut sum, mut comp) = (0.0_f64, 0.0_f64);
    for (i, (&a, &b)) in a.iter().zip(b).enumerate() {
        check(i);
        let v = a * b;
        let next = sum + v;
        comp += if sum.abs() >= v.abs() {
            (sum - next) + v
        } else {
            (v - next) + sum
        };
        sum = next;
    }
    sum + comp
}

/// All selected rows are strictly inside the raster. Each 4-neighbour
/// component has a complement boundary, making 4I - selected adjacency SPD.
/// Left/up are earlier rows; right/down are later. No grid triangles, so
/// the IC(0) off-diagonal factor for earlier j is exactly -1/diag[j].
pub(super) struct Domain {
    pub(super) pixels: Vec<usize>,
    rows: Vec<[i32; 4]>,
    diag: Vec<f64>,
}
impl Domain {
    pub(super) fn new(labels: &[i32], width: usize, pixels: Vec<usize>) -> Result<Self, String> {
        let n = pixels.len();
        if n == 0 || n > MAX_UNKNOWN {
            return Err("poisson_patch invalid selected-domain size".into());
        }
        crate::resource_limits::reserve(
            n.checked_mul(std::mem::size_of::<[i32; 4]>() + std::mem::size_of::<f64>())
                .ok_or("poisson_patch domain bytes overflow")?,
        )?;
        let mut rows = filled(n, [-1; 4])?;
        let mut diag = filled(n, 0.0_f64)?;
        for (i, &pixel) in pixels.iter().enumerate() {
            check(i);
            let neighbors = [pixel - 1, pixel - width, pixel + 1, pixel + width];
            let r = neighbors.map(|j| labels[j]);
            rows[i] = r;
            let mut d = 4.0;
            for &j in &r[..2] {
                if j >= 0 {
                    let j = j as usize;
                    if j >= i {
                        return Err("poisson_patch invalid row-major domain".into());
                    }
                    d -= 1. / diag[j].powi(2);
                }
            }
            if !d.is_finite() || d <= 0. {
                return Err("poisson_patch incomplete Cholesky lost positive definiteness".into());
            }
            diag[i] = d.sqrt();
        }
        Ok(Self { pixels, rows, diag })
    }
    fn apply(&self, x: &[f64], out: &mut [f64]) {
        for (i, row) in self.rows.iter().enumerate() {
            check(i);
            let mut v = 4. * x[i];
            for &j in row {
                if j >= 0 {
                    v -= x[j as usize];
                }
            }
            out[i] = v;
        }
    }
    fn precondition(&self, r: &[f64], out: &mut [f64]) {
        // Forward L solve. Then backward L^T solve on the same buffer.
        for i in 0..self.rows.len() {
            check(i);
            let mut v = r[i];
            for &j in &self.rows[i][..2] {
                if j >= 0 {
                    v += out[j as usize] / self.diag[j as usize];
                }
            }
            out[i] = v / self.diag[i];
        }
        for i in (0..self.rows.len()).rev() {
            check(i);
            let mut v = out[i];
            for &j in &self.rows[i][2..] {
                if j >= 0 {
                    v += out[j as usize] / self.diag[i];
                }
            }
            out[i] = v / self.diag[i];
        }
    }
    pub(super) fn solve(
        &self,
        target: &Frame,
        donor: &Frame,
        settings: &Settings,
        output: &mut Frame,
    ) -> Result<(), String> {
        let n = self.rows.len();
        // Six f64 scalar vectors reused across channels. Account for retained
        // stencil, source/mask frames and output through actual LIVE storage.
        crate::resource_limits::reserve(
            n.checked_mul(6 * std::mem::size_of::<f64>())
                .ok_or("poisson_patch solver allocation overflow")?,
        )?;
        let mut b = filled(n, 0.)?;
        let mut x = filled(n, 0.)?;
        let mut r = filled(n, 0.)?;
        let mut z = filled(n, 0.)?;
        let mut dir = filled(n, 0.)?;
        let mut ad = filled(n, 0.)?;
        let mut budget = MAX_ROW_VISITS;
        for channel in 0..3 {
            visit(&mut budget, n, 8)?;
            for (i, &pixel) in self.pixels.iter().enumerate() {
                check(i);
                // The correction equation is A delta = div(guidance -
                // target_gradient). At every outside pixel delta=0 exactly;
                // the target boundary is thus Dirichlet without quantizing
                // or estimating it. One signed edge vector per pixel pair.
                let neighbors = [pixel - 1, pixel - target.w, pixel + 1, pixel + target.w];
                let mut rhs = 0.;
                for neighbor in neighbors {
                    let gt = gradient(target, pixel, neighbor);
                    let gd = gradient(donor, pixel, neighbor);
                    let use_donor = settings.guidance == Guidance::Donor || dot3(gd) >= dot3(gt);
                    if use_donor {
                        rhs += gd[channel] - gt[channel];
                    }
                }
                b[i] = rhs;
            }
            let norm = dot(&b, &b).sqrt();
            if !norm.is_finite() {
                return Err("poisson_patch nonfinite guidance residual".into());
            }
            // Exact identity when all guidance equals target. Skip even a
            // floating conversion to preserve original outside/inside bits.
            if norm == 0. {
                continue;
            }
            let stop = settings.tolerance * norm;
            x.fill(0.);
            r.copy_from_slice(&b);
            self.precondition(&r, &mut z);
            dir.copy_from_slice(&z);
            let mut rz = dot(&r, &z);
            let mut converged = false;
            let mut rms = norm / (n as f64).sqrt();
            for iter in 1..=settings.iterations {
                crate::guard::check();
                // Conservative accounting of all vector sweeps, including
                // stencil/preconditioner, dot products and true residual.
                visit(&mut budget, n, 13)?;
                self.apply(&dir, &mut ad);
                let d = dot(&dir, &ad);
                if !rz.is_finite() || rz <= 0. || !d.is_finite() || d <= 0. {
                    return Err("poisson_patch PCG lost positive definiteness".into());
                }
                let a = rz / d;
                if !a.is_finite() {
                    return Err("poisson_patch PCG step overflow".into());
                }
                for i in 0..n {
                    check(i);
                    x[i] += a * dir[i];
                    r[i] -= a * ad[i];
                }
                let residual = dot(&r, &r).sqrt();
                if !residual.is_finite() {
                    return Err("poisson_patch nonfinite PCG residual".into());
                }
                rms = residual / (n as f64).sqrt();
                let restart = residual <= stop || iter % 64 == 0 || iter == settings.iterations;
                if restart {
                    // Always check actual A delta, not accumulated recurrence,
                    // before accepting a solution. Restart on a fresh residual.
                    self.apply(&x, &mut ad);
                    for i in 0..n {
                        check(i);
                        r[i] = b[i] - ad[i];
                    }
                    let exact = dot(&r, &r).sqrt();
                    rms = exact / (n as f64).sqrt();
                    if !exact.is_finite() {
                        return Err("poisson_patch nonfinite true residual".into());
                    }
                    if exact <= stop {
                        converged = true;
                        break;
                    }
                }
                if iter == settings.iterations {
                    break;
                }
                self.precondition(&r, &mut z);
                let next = dot(&r, &z);
                if !next.is_finite() || next <= 0. {
                    return Err("poisson_patch invalid preconditioned residual".into());
                }
                if restart {
                    dir.copy_from_slice(&z);
                } else {
                    let beta = next / rz;
                    for i in 0..n {
                        check(i);
                        dir[i] = z[i] + beta * dir[i];
                    }
                }
                rz = next;
            }
            if !converged {
                return Err(format!("poisson_patch channel {channel} did not converge in {} iterations (true residual RMS {rms:.3e}); use a smaller domain or more iterations",settings.iterations));
            }
            for (i, &pixel) in self.pixels.iter().enumerate() {
                check(i);
                let value = f64::from(target.d[4 * pixel + channel]) + x[i];
                if !value.is_finite() || value.abs() > f64::from(f32::MAX) {
                    return Err("poisson_patch result exceeds finite FLOAT; tone/scale the authored plate before solving".into());
                }
                output.d[4 * pixel + channel] = value as f32;
            }
        }
        Ok(())
    }
}
fn gradient(f: &Frame, i: usize, j: usize) -> [f64; 3] {
    std::array::from_fn(|c| f64::from(f.d[4 * i + c]) - f64::from(f.d[4 * j + c]))
}
fn dot3(g: [f64; 3]) -> f64 {
    g.into_iter().map(|v| v * v).sum()
}
