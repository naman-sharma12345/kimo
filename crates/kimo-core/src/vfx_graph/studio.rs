//! Parameter checks, map-driven dissolves and looping procedural fields.
use super::{composite, luma, num, str_param, Frame, GNode, Value};
use crate::par::rows_mut;

pub(super) fn scalar(p: &Value, key: &str, default: f32, t: f64) -> Result<f32, String> {
    let v = num(p, key, default as f64, t)? as f32;
    if !v.is_finite() {
        return Err(format!("{key} must be finite"));
    }
    Ok(v)
}

pub(super) fn validate(node: &GNode) -> Result<(), String> {
    let p = &node.params;
    let choice = |key: &str, values: &[&str]| -> Result<(), String> {
        if p.get(key)
            .is_some_and(|v| !v.as_str().is_some_and(|s| values.contains(&s)))
        {
            return Err(format!("{key} must be one of {}", values.join(", ")));
        }
        Ok(())
    };
    match node.kind.as_str() {
        "mix" => {
            choice("channel", &["luma", "alpha", "red", "green", "blue"])?;
            for k in ["progress", "softness", "invert"] {
                scalar(p, k, 0., 0.)?;
            }
        }
        "field" => {
            choice("kind", &["clouds", "ridges", "vector", "curl"])?;
            Field::read(p, 0.)?;
        }
        "displace" | "affine" | "repeater" => {
            choice("edge", &["transparent", "clamp", "repeat", "mirror"])?;
            if node.kind == "displace" {
                choice("kind", &["vector", "height", "uv"])?;
                for k in ["x", "y", "mix", "dispersion"] {
                    scalar(p, k, 0., 0.)?;
                }
            } else {
                choice("mode", crate::render::BLEND_MODES)?;
                super::spatial::placements(node, 0., 1, 1)?;
            }
        }
        "bloom" => {
            choice("output", &["composite", "glow"])?;
            super::bloom::Settings::read(p, 0.)?;
        }
        _ => return Ok(()),
    }
    if !p.is_object() {
        return Err("params must be an object".into());
    }
    for key in node.inputs.keys() {
        if !super::required_inputs(&node.kind).contains(&key.as_str())
            && !(node.kind == "mix" && key == "map")
        {
            return Err(format!("unexpected input '{key}'"));
        }
    }
    Ok(())
}

pub(super) fn mix(
    a: &Frame,
    b: &Frame,
    map: Option<&Frame>,
    p: &Value,
    t: f64,
) -> Result<Frame, String> {
    let u = scalar(p, "progress", t as f32, t)?.clamp(0., 1.);
    if u == 0. {
        return Ok(super::clone_frame(a));
    }
    if u == 1. {
        return Ok(super::clone_frame(b));
    }
    let soft = scalar(p, "softness", 0.08, t)?.clamp(0., 1.);
    let invert = scalar(p, "invert", 0., t)? >= 0.5;
    let channel = str_param(p, "channel", "luma");
    let encoded = crate::quality::encoded();
    let mut out = Frame::new(a.w, a.h);
    rows_mut(&mut out.d, 4 * a.w, |y, row| {
        for (x, d) in row.chunks_exact_mut(4).enumerate() {
            let i = (y * a.w + x) * 4;
            let k = if let Some(map) = map {
                let m = &map.d[i..i + 4];
                let v = m[3]
                    * match channel {
                        "red" => m[0],
                        "green" => m[1],
                        "blue" => m[2],
                        "alpha" => 1.,
                        _ => luma(m),
                    };
                let edge = if invert { 1. - v } else { v }.clamp(0., 1.);
                if soft == 0. {
                    (u >= edge) as u8 as f32
                } else {
                    let x = ((u * (1. + soft) - edge) / soft).clamp(0., 1.);
                    x * x * (3. - 2. * x)
                }
            } else {
                u
            };
            d.copy_from_slice(&b.d[i..i + 4]);
            composite::mix(d, &a.d[i..i + 4], k, encoded);
        }
    });
    Ok(out)
}

// Rotate two independent lattice values in quadrature. Evaluating phase
// modulo one turn makes both value and velocity match at a loop boundary.
struct Field {
    phase: (f32, f32),
    seed: u32,
    scale: f32,
    offset: [f32; 2],
    octaves: usize,
    roughness: f32,
    contrast: f32,
    warp: f32,
}

impl Field {
    fn read(p: &Value, t: f64) -> Result<Self, String> {
        let get = |k, d| scalar(p, k, d, t);
        let scale = get("scale", 4.)?;
        let octaves = get("octaves", 4.)?;
        if !(0.0..=65536.).contains(&scale) || !(1.0..=8.).contains(&octaves) {
            return Err("field needs scale 0..65536 and octaves 1..8".into());
        }
        let phase = num(p, "phase", t, t)?;
        if !phase.is_finite() {
            return Err("invalid phase".into());
        }
        Ok(Self {
            phase: ((phase.rem_euclid(1.) * std::f64::consts::TAU) as f32).sin_cos(),
            seed: num(p, "seed", 1., t)? as u32,
            scale,
            offset: [get("x", 0.)?, get("y", 0.)?],
            octaves: octaves.round() as usize,
            roughness: get("roughness", 0.5)?.clamp(0., 1.),
            contrast: get("contrast", 1.)?,
            warp: get("warp", 0.)?.clamp(-64., 64.),
        })
    }

    #[inline]
    fn lattice(&self, x: i32, y: i32, seed: u32) -> f32 {
        let mut h = (x as u32).wrapping_mul(0x9e3779b1)
            ^ (y as u32).wrapping_mul(0x85ebca77)
            ^ seed.wrapping_mul(0xc2b2ae3d);
        h = (h ^ (h >> 16)).wrapping_mul(0x7feb352d);
        h = (h ^ (h >> 15)).wrapping_mul(0x846ca68b);
        h ^= h >> 16;
        ((h as i16 as f32) * self.phase.1 + ((h >> 16) as i16 as f32) * self.phase.0) / 32768.
    }

    // Value and analytic derivatives of the same quintic interpolant.
    #[inline]
    fn noise(&self, x: f32, y: f32, seed: u32) -> [f32; 3] {
        let (i, j) = (x.floor() as i32, y.floor() as i32);
        let fade = |u: f32| {
            (
                u * u * u * (u * (u * 6. - 15.) + 10.),
                30. * u * u * (u - 1.) * (u - 1.),
            )
        };
        let (u, du) = fade(x - x.floor());
        let (v, dv) = fade(y - y.floor());
        let a = self.lattice(i, j, seed);
        let b = self.lattice(i.wrapping_add(1), j, seed);
        let c = self.lattice(i, j.wrapping_add(1), seed);
        let d = self.lattice(i.wrapping_add(1), j.wrapping_add(1), seed);
        let m = a + (b - a) * u;
        let n = c + (d - c) * u;
        [
            m + (n - m) * v,
            du * ((b - a) * (1. - v) + (d - c) * v),
            dv * (n - m),
        ]
    }

    fn pixel(&self, kind: &str, mut x: f32, mut y: f32, pitch: f32) -> [f32; 4] {
        let (mut dx, mut dy) = ([0.; 3], [0.; 3]);
        if self.warp != 0. {
            dx = self.noise(x, y, self.seed ^ 127).map(|v| v * self.warp);
            dy = self.noise(x, y, self.seed ^ 575).map(|v| v * self.warp);
            x += dx[0];
            y += dy[0];
        }
        let (mut amp, mut freq, mut sum) = (1., 1., 0.);
        let (mut r, mut g) = (0., 0.);
        for k in 0..self.octaves {
            // Roll detail off before an octave becomes smaller than a pixel.
            let w = amp * (2. - pitch * freq * 2.).clamp(0., 1.);
            if w <= 0. {
                break;
            }
            let seed = self.seed.wrapping_add(k as u32);
            let n = self.noise(x * freq, y * freq, seed);
            if kind == "curl" {
                r += w * freq * (n[1] * dx[2] + n[2] * (1. + dy[2]));
                g -= w * freq * (n[1] * (1. + dx[1]) + n[2] * dy[1]);
                sum += w * freq;
            } else {
                r += w * if kind == "ridges" {
                    1. - 2. * n[0].abs()
                } else {
                    n[0]
                };
                if kind == "vector" {
                    g += w * self.noise(x * freq, y * freq, seed ^ 0x27d4eb2f)[0];
                }
                sum += w;
            }
            amp *= self.roughness;
            freq *= 2.;
        }
        let pack = |v: f32| (0.5 + 0.5 * v * self.contrast / sum.max(1e-6)).clamp(0., 1.);
        let v = pack(r);
        if matches!(kind, "curl" | "vector") {
            [v, pack(g), 0.5, 1.]
        } else {
            [v, v, v, 1.]
        }
    }
}

pub(super) fn field(w: usize, h: usize, p: &Value, t: f64) -> Result<Frame, String> {
    let field = Field::read(p, t)?;
    let kind = str_param(p, "kind", "clouds");
    let pitch = field.scale / w.min(h).max(1) as f32;
    let mut out = Frame::new(w, h);
    rows_mut(&mut out.d, 4 * w, |y, row| {
        let v = (y as f32 + 0.5) * pitch + field.offset[1];
        for (x, d) in row.chunks_exact_mut(4).enumerate() {
            let u = (x as f32 + 0.5) * pitch + field.offset[0];
            d.copy_from_slice(&field.pixel(kind, u, v, pitch));
        }
    });
    Ok(out)
}
