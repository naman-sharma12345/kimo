//! A normalized Laplacian-style stack of low-pass images. Every level
//! carries associated linear radiance and the coverage of its emitters.
//! No full-resolution blur kernels, including for very broad halos.
use super::{arr3, composite, str_param, studio::scalar, Frame, Value};
use crate::par::rows_mut;

pub(super) struct Settings {
    threshold: f32,
    knee: f32,
    intensity: f32,
    scatter: f32,
    levels: usize,
    tint: [f32; 3],
    glow: bool,
}

impl Settings {
    pub(super) fn read(p: &Value, t: f64) -> Result<Self, String> {
        let get = |k, d| scalar(p, k, d, t);
        let levels = get("levels", 6.)?;
        if !(1.0..=10.).contains(&levels) {
            return Err("bloom needs 1..10 levels".into());
        }
        let tint = arr3(p, "tint", [1.; 3], t)?;
        if p.get("tint")
            .is_some_and(|v| v.as_array().map_or(true, |a| a.len() != 3))
            || !tint.iter().all(|v| v.is_finite() && *v >= 0.)
        {
            return Err("tint must be three nonnegative linear gains".into());
        }
        Ok(Self {
            levels: levels.round() as usize,
            threshold: get("threshold", 0.7)?.max(0.),
            knee: get("knee", 0.25)?.max(0.),
            intensity: get("intensity", 0.5)?.max(0.),
            scatter: get("scatter", 0.65)?.clamp(0., 1.),
            tint,
            glow: str_param(p, "output", "composite") == "glow",
        })
    }

    #[inline]
    fn extract(&self, p: &[f32], encoded: bool) -> [f32; 4] {
        let rgb: [f32; 3] = std::array::from_fn(|c| composite::decode(p[c], encoded).max(0.));
        let peak = rgb[0].max(rgb[1]).max(rgb[2]);
        if peak == 0. || p[3] <= 0. {
            return [0.; 4];
        }
        let delta = peak - self.threshold;
        let soft = if self.knee > 0. {
            let x = (delta + self.knee).clamp(0., 2. * self.knee);
            x * x / (4. * self.knee)
        } else {
            0.
        };
        let a = p[3] * (delta.max(soft) / peak).min(1.);
        [rgb[0] * a, rgb[1] * a, rgb[2] * a, a]
    }
}

// First stage integrates a 2x2 footprint, thresholding before reduction
// so even an isolated subpixel highlight contributes to the result.
fn down(src: &Frame, first: Option<&Settings>, encoded: bool) -> Frame {
    let (w, h) = (src.w.div_ceil(2), src.h.div_ceil(2));
    let mut out = Frame::new(w, h);
    rows_mut(&mut out.d, 4 * w, |y, row| {
        for (x, d) in row.chunks_exact_mut(4).enumerate() {
            for sy in [y * 2, (y * 2 + 1).min(src.h - 1)] {
                for sx in [x * 2, (x * 2 + 1).min(src.w - 1)] {
                    let i = 4 * (sy * src.w + sx);
                    let px = &src.d[i..i + 4];
                    let light;
                    let tap = if let Some(settings) = first {
                        light = settings.extract(px, encoded);
                        &light[..]
                    } else {
                        px
                    };
                    for c in 0..4 {
                        d[c] += tap[c] * 0.25;
                    }
                }
            }
        }
    });
    out
}

// Quadratic B-spline reconstruction. At a quarter texel, the weights
// on the near, middle and distant sample are 9/32, 22/32 and 1/32.
#[inline]
fn up(src: &Frame, x: usize, y: usize) -> [f32; 4] {
    let axis = |x: usize, n: usize| {
        let m = x / 2;
        let (l, r) = (m.saturating_sub(1), (m + 1).min(n - 1));
        if x % 2 == 0 {
            [(l, 9.), (m, 22.), (r, 1.)]
        } else {
            [(r, 9.), (m, 22.), (l, 1.)]
        }
    };
    let mut sum = [0.; 4];
    for (sy, wy) in axis(y, src.h) {
        for (sx, wx) in axis(x, src.w) {
            let i = 4 * (sy * src.w + sx);
            for c in 0..4 {
                sum[c] += src.d[i + c] * (wx * wy / 1024.);
            }
        }
    }
    sum
}

pub(super) fn apply(src: &Frame, p: &Value, t: f64) -> Result<Frame, String> {
    let settings = Settings::read(p, t)?;
    let encoded = crate::quality::encoded();
    if settings.intensity == 0. || src.w == 0 || src.h == 0 {
        return Ok(if settings.glow {
            Frame::new(src.w, src.h)
        } else {
            super::clone_frame(src)
        });
    }
    let mut stack = vec![down(src, Some(&settings), encoded)];
    for _ in 1..settings.levels {
        crate::guard::check();
        let f = stack.last().unwrap();
        if (f.w == 1 && f.h == 1) || settings.scatter == 0. {
            break;
        }
        stack.push(down(f, None, encoded));
    }
    let mut blurred = stack.pop().unwrap();
    while let Some(mut next) = stack.pop() {
        rows_mut(&mut next.d, 4 * next.w, |y, row| {
            for (x, d) in row.chunks_exact_mut(4).enumerate() {
                let light = up(&blurred, x, y);
                for c in 0..4 {
                    d[c] += (light[c] - d[c]) * settings.scatter;
                }
            }
        });
        crate::effects::recycle(blurred.d);
        blurred = next;
    }
    let mut out = Frame::new(src.w, src.h);
    rows_mut(&mut out.d, 4 * src.w, |y, row| {
        for (x, d) in row.chunks_exact_mut(4).enumerate() {
            let i = 4 * (y * src.w + x);
            let base = &src.d[i..i + 4];
            let light = up(&blurred, x, y);
            let a = if settings.glow { 0. } else { base[3] };
            let glow = (light[3] * settings.intensity).clamp(0., 1.);
            let coverage = a + (1. - a) * glow;
            if coverage <= 0. {
                continue;
            }
            if glow == 0. && !settings.glow {
                d.copy_from_slice(base);
                continue;
            }
            for c in 0..3 {
                let radiance = composite::decode(base[c], encoded) * a
                    + light[c] * settings.tint[c] * settings.intensity;
                d[c] = composite::encode(radiance / coverage, encoded);
            }
            d[3] = coverage;
        }
    });
    crate::effects::recycle(blurred.d);
    Ok(out)
}
