//! Solve RGB = alpha F + (1-alpha) B inside a narrow trimap band. A pair
//! of sliding sums estimates local foreground and background independently.
//! Ambiguous pixels keep their geometric prior instead of disappearing.
use crate::{effects::Frame, render::composite};

#[derive(Clone, Copy, Default)]
struct Stats {
    value: [f64; 8],
}
impl Stats {
    fn add(&mut self, s: &Stats, sign: f64) {
        for j in 0..8 {
            self.value[j] += s.value[j] * sign;
        }
    }
    fn color(&self, base: usize) -> Option<[f64; 3]> {
        let mass = self.value[base + 3];
        if mass < 2. {
            return None;
        }
        Some(std::array::from_fn(|j| self.value[base + j] / mass))
    }
    fn solve(&self, p: [f64; 3], prior: f32, strength: f32) -> f32 {
        let (Some(f), Some(b)) = (self.color(0), self.color(4)) else {
            return prior;
        };
        let mut projection = 0.;
        let mut energy = 0.;
        for j in 0..3 {
            let d = f[j] - b[j];
            projection += (p[j] - b[j]) * d;
            energy += d * d;
        }
        if energy < 1e-8 {
            return prior;
        }
        let alpha = (projection / energy).clamp(0., 1.);
        let error = (0..3)
            .map(|j| (p[j] - b[j] - alpha * (f[j] - b[j])).powi(2))
            .sum::<f64>();
        // Penalize weak colour separation and colours outside the two-colour model.
        let confidence = energy / (energy + 0.0008 + 20. * error);
        prior + (alpha as f32 - prior) * strength * confidence as f32
    }
}

/// Adjust coverage only. Call before artistic expand, feather and inversion.
/// A radius of zero or a strength of zero returns the original matte.
pub fn refine_boundary(cov: &mut [f32], f: &Frame, radius: usize, strength: f32) {
    let (w, h) = (f.w, f.h);
    if radius == 0 || strength <= 0. || w == 0 || h == 0 || cov.len() != w * h {
        return;
    }
    let radius = radius.min(64);
    let strength = strength.min(1.);
    let (encoded, _) = crate::quality::working_space();
    crate::guard::reserve(w.saturating_mul(h).saturating_mul(12));
    let trimap = crate::matting::trimap_from_alpha(cov, w, h, radius);
    let color = |i: usize| -> [f64; 3] {
        std::array::from_fn(|j| composite::decode(f.d[4 * i + j], encoded) as f64)
    };
    let mut columns = vec![Stats::default(); w];
    let reach = radius * 2 + 2;
    let update = |columns: &mut [Stats], y: usize, sign: f64| {
        for (x, c) in columns.iter_mut().enumerate() {
            let i = y * w + x;
            let base = match trimap[i] {
                255 => 0,
                0 => 4,
                _ => continue,
            };
            let a = f.d[4 * i + 3].clamp(0., 1.) as f64 * sign;
            if a == 0. {
                continue;
            }
            let rgb = color(i);
            for j in 0..3 {
                c.value[base + j] += a * rgb[j];
            }
            c.value[base + 3] += a;
        }
    };
    for y in 0..reach.min(h) {
        update(&mut columns, y, 1.);
    }
    for y in 0..h {
        if y % 32 == 0 {
            crate::guard::check();
        }
        if y > reach {
            update(&mut columns, y - reach - 1, -1.);
        }
        if y + reach < h {
            update(&mut columns, y + reach, 1.);
        }
        let mut window = Stats::default();
        for col in columns.iter().take(reach) {
            window.add(col, 1.);
        }
        for x in 0..w {
            if x > reach {
                window.add(&columns[x - reach - 1], -1.);
            }
            if x + reach < w {
                window.add(&columns[x + reach], 1.);
            }
            let i = y * w + x;
            if trimap[i] == 128 && f.d[4 * i + 3] > 0. {
                cov[i] = window.solve(color(i), cov[i], strength).clamp(0., 1.);
            }
        }
    }
}
