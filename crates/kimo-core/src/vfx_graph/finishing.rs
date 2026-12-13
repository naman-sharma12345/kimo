//! Coverage-independent keys and scene-linear secondary corrections.
//! The qualifier emits an opaque scalar map, suitable for grading or mixing.
//! Source alpha is applied once when cutting out a subject.
use super::{arr3, composite, str_param, studio::scalar, Frame, GNode, Value};
use crate::par::rows_mut;
use std::collections::VecDeque;

pub(super) fn validate(n: &GNode) -> Result<(), String> {
    match n.kind.as_str() {
        "qualifier" => {
            Key::read(&n.params, 0.)?;
        }
        "grade" => {
            Grade::read(&n.params, 0.)?;
        }
        _ => return Ok(()),
    }
    if !n.params.is_object() {
        return Err("params must be an object".into());
    }
    for k in n.inputs.keys() {
        if k != "source" && !(n.kind == "grade" && k == "mask") {
            return Err(format!("unexpected input '{k}'"));
        }
    }
    Ok(())
}

#[inline]
fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

#[inline]
fn soft(distance: f32, feather: f32) -> f32 {
    if distance <= 0. {
        return 1.;
    }
    if distance >= feather {
        return 0.;
    }
    let u = 1. - distance / feather;
    u * u * (3. - 2. * u)
}

struct Band {
    min: f32,
    max: f32,
    feather: f32,
}
impl Band {
    fn weight(&self, x: f32) -> f32 {
        soft((self.min - x).max(x - self.max), self.feather)
    }
}

struct Key<'a> {
    hue: f32,
    width: f32,
    feather: f32,
    sat: Band,
    light: Band,
    grow: f32,
    blur: f32,
    invert: bool,
    output: &'a str,
}

impl<'a> Key<'a> {
    fn read(p: &'a Value, t: f64) -> Result<Self, String> {
        let get = |k, d| scalar(p, k, d, t);
        let sat = Band {
            min: get("sat_min", 0.)?,
            max: get("sat_max", 1.)?,
            feather: get("sat_soft", 0.05)?,
        };
        let light = Band {
            min: get("luma_min", -f32::MAX)?,
            max: get("luma_max", f32::MAX)?,
            feather: get("luma_soft", 0.05)?,
        };
        let width = get("width", if p.get("hue").is_some() { 20. } else { 180. })?;
        let feather = get("feather", 10.)?;
        let grow = get("grow", 0.)?;
        let blur = get("blur", 0.)?;
        let output = str_param(p, "output", "mask");
        if !matches!(output, "mask" | "cutout" | "preview")
            || p.get("output").is_some_and(|v| !v.is_string())
        {
            return Err("qualifier output must be mask, cutout or preview".into());
        }
        if sat.min > sat.max
            || light.min > light.max
            || sat.feather < 0.
            || light.feather < 0.
            || feather < 0.
            || !(0.0..=180.).contains(&width)
            || grow.abs() > 1024.
            || !(0.0..=64.).contains(&blur)
        {
            return Err(
                "invalid qualifier bands, width (0..180), feather, grow (+/-1024) or blur (0..64)"
                    .into(),
            );
        }
        Ok(Self {
            hue: get("hue", 0.)?.rem_euclid(360.),
            width,
            feather,
            sat,
            light,
            grow,
            blur,
            invert: get("invert", 0.)? > 0.5,
            output,
        })
    }
    fn weight(&self, px: &[f32], encoded: bool, weights: [f32; 3]) -> f32 {
        if px[3] <= 0. {
            return 0.;
        }
        let linear = std::array::from_fn(|i| composite::decode(px[i], encoded));
        let [r, g, b] = linear.map(|v| v.max(0.));
        let hi = r.max(g).max(b);
        let range = hi - r.min(g).min(b);
        let sat = if hi > 0. { range / hi } else { 0. };
        let hue_weight = if self.width >= 180. {
            1.
        } else if range < 1e-7 {
            0.
        } else {
            let h = 60.
                * if hi == r {
                    (g - b) / range
                } else if hi == g {
                    2. + (b - r) / range
                } else {
                    4. + (r - g) / range
                };
            soft(
                ((h - self.hue + 180.).rem_euclid(360.) - 180.).abs() - self.width,
                self.feather,
            )
        };
        hue_weight * self.sat.weight(sat) * self.light.weight(dot(linear, weights))
    }
}

// Separable sliding extrema in linear time, even on very large holdouts.
fn extrema(src: &[f32], w: usize, h: usize, radius: usize, grow: bool) -> Vec<f32> {
    let mut dst = vec![0.; src.len()];
    rows_mut(&mut dst, h, |x, column| {
        let mut q = VecDeque::<(usize, f32)>::new();
        let mut right = 0;
        for (y, p) in column.iter_mut().enumerate() {
            while right < h.min(y + radius + 1) {
                let value = src[right * w + x];
                while q
                    .back()
                    .is_some_and(|&(_, v)| if grow { v <= value } else { v >= value })
                {
                    q.pop_back();
                }
                q.push_back((right, value));
                right += 1;
            }
            while q.front().is_some_and(|&(j, _)| j + radius < y) {
                q.pop_front();
            }
            *p = q[0].1;
        }
    });
    dst
}

pub(super) fn qualify(src: &Frame, p: &Value, t: f64) -> Result<Frame, String> {
    let key = Key::read(p, t)?;
    let (encoded, weights) = crate::quality::working_space();
    let (w, h) = (src.w, src.h);
    crate::guard::reserve(w.saturating_mul(h).saturating_mul(16));
    let mut plane = vec![0.; w * h];
    rows_mut(&mut plane, w, |y, row| {
        for (x, v) in row.iter_mut().enumerate() {
            let i = (y * w + x) * 4;
            *v = key.weight(&src.d[i..i + 4], encoded, weights);
        }
    });
    if key.grow != 0. {
        let r = key.grow.abs();
        let op = |n| {
            if n == 0 {
                return plane.clone();
            }
            let tmp = extrema(&plane, w, h, n, key.grow > 0.);
            extrema(&tmp, h, w, n, key.grow > 0.)
        };
        let mut a = op(r.floor() as usize);
        if r.fract() > 0. {
            let b = op(r.ceil() as usize);
            for (x, y) in a.iter_mut().zip(b) {
                *x += (y - *x) * r.fract();
            }
        }
        plane = a;
    }
    crate::quality::gauss_plane(&mut plane, w, h, key.blur);
    let mut out = Frame::new(w, h);
    rows_mut(&mut out.d, 4 * w, |y, row| {
        for (x, d) in row.chunks_exact_mut(4).enumerate() {
            let i = y * w + x;
            let s = &src.d[4 * i..4 * i + 4];
            let k = if key.invert { 1. - plane[i] } else { plane[i] }.clamp(0., 1.);
            match key.output {
                "cutout" => {
                    d.copy_from_slice(s);
                    d[3] *= k;
                }
                "preview" => {
                    for j in 0..3 {
                        d[j] = s[j] * k + 0.18 * (1. - k);
                    }
                    d[3] = s[3];
                }
                _ => d.copy_from_slice(&[k, k, k, 1.]),
            }
        }
    });
    Ok(out)
}

struct Grade {
    lift: [f32; 3],
    power: [f32; 3],
    gain: [f32; 3],
    gain_all: f32,
    offset: f32,
    contrast: f32,
    pivot: f32,
    saturation: f32,
    hue: (f32, f32),
    mix: f32,
}

impl Grade {
    fn read(p: &Value, t: f64) -> Result<Self, String> {
        let get = |k, d| scalar(p, k, d, t);
        let wheel = |k: &str, d: f64| -> Result<[f32; 3], String> {
            if p.get(k)
                .is_some_and(|v| v.as_array().map_or(true, |a| a.len() != 3))
            {
                return Err(format!("{k} needs RGB"));
            }
            let rgb = arr3(p, k, [d; 3], t)?;
            if rgb.iter().any(|v| !v.is_finite()) {
                return Err(format!("nonfinite {k}"));
            }
            Ok(rgb)
        };
        let gamma = wheel("gamma", 1.)?;
        let contrast = get("contrast", 1.)?;
        let pivot = get("pivot", 0.18)?;
        let exposure = get("exposure", 0.)?;
        if gamma.iter().any(|v| *v <= 0.) || contrast < 0. || pivot <= 0. || exposure.abs() > 32. {
            return Err("grade needs positive gamma and pivot, nonnegative contrast and exposure within +/-32 stops".into());
        }
        Ok(Self {
            lift: wheel("lift", 0.)?,
            power: gamma.map(|v| 1. / v),
            gain: wheel("gain_rgb", 1.)?,
            gain_all: exposure.exp2() * get("gain", 1.)?,
            offset: get("offset", 0.)?,
            contrast,
            pivot,
            saturation: get("saturation", 1.)?,
            hue: get("hue", 0.)?.to_radians().sin_cos(),
            mix: get("mix", 1.)?.clamp(0., 1.),
        })
    }
    fn apply(&self, rgb: [f32; 3], weights: [f32; 3]) -> [f32; 3] {
        let c = std::array::from_fn(|j| {
            let v = (rgb[j] * self.gain_all + self.offset + self.lift[j]) * self.gain[j];
            let v = if self.power[j] == 1. {
                v
            } else {
                v.abs().powf(self.power[j]).copysign(v)
            };
            if self.contrast == 1. {
                v
            } else {
                (v - self.pivot) * self.contrast + self.pivot
            }
        });
        if self.hue.0 == 0. && self.saturation == 1. {
            return c;
        }
        let y = dot(c, weights);
        // Rotate chroma around the neutral axis, then project back onto
        // the original luminance plane in the project's working gamut.
        let (sin, cos) = self.hue;
        let rotated = std::array::from_fn(|j| {
            cos * c[j] + sin * (c[(j + 2) % 3] - c[(j + 1) % 3]) * 0.57735026
        });
        let center = dot(rotated, weights);
        rotated.map(|v| y + (v - center) * self.saturation)
    }
}

pub(super) fn grade(src: &Frame, mask: Option<&Frame>, p: &Value, t: f64) -> Result<Frame, String> {
    let grade = Grade::read(p, t)?;
    let (encoded, weights) = crate::quality::working_space();
    let mut out = super::clone_frame(src);
    rows_mut(&mut out.d, src.w * 4, |y, row| {
        for (x, d) in row.chunks_exact_mut(4).enumerate() {
            let i = 4 * (y * src.w + x);
            let k = grade.mix
                * mask
                    .map_or(1., |m| super::luma(&m.d[i..i + 3]) * m.d[i + 3])
                    .clamp(0., 1.);
            if k == 0. || d[3] <= 0. {
                continue;
            }
            let original = std::array::from_fn(|j| composite::decode(d[j], encoded));
            let corrected = grade.apply(original, weights);
            for j in 0..3 {
                d[j] = composite::encode(original[j] + (corrected[j] - original[j]) * k, encoded);
            }
        }
    });
    if out.d.iter().any(|v| !v.is_finite()) {
        return Err("grade overflow, check gamma and gain".into());
    }
    Ok(out)
}
