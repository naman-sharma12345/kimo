//! Current-quality sprites. Coverage lives in a premultiplied buffer until the
//! shutter closes. All random choices are attached to a birth, never a frame.
use super::{h, Emitter, Frame};
use std::f32::consts::TAU;

fn smooth(v: f32) -> f32 {
    let v = v.clamp(0., 1.);
    v * v * (3. - 2. * v)
}
fn bell(v: f32) -> f32 {
    let a = (1. - v * v).max(0.);
    a * a * a
}

struct Canvas<'a> {
    pixels: &'a mut [f32],
    w: usize,
    h: usize,
    add: bool,
}
impl Canvas<'_> {
    fn paint(
        &mut self,
        center: [f32; 2],
        ext: [f32; 2],
        col: [f32; 3],
        opacity: f32,
        shade: impl Fn(f32, f32) -> (f32, f32),
    ) {
        let [x, y] = center;
        let [ex, ey] = ext;
        let x0 = (x - ex).floor() as usize;
        let x1 = ((x + ex).ceil() as usize).min(self.w);
        if x0 >= x1 || opacity <= 0. {
            return;
        }
        for j in (y - ey).floor() as usize..((y + ey).ceil() as usize).min(self.h) {
            let dy = j as f32 + 0.5 - y;
            for i in x0..x1 {
                let (cov, light) = shade(i as f32 + 0.5 - x, dy);
                let a = (cov * opacity).min(1.);
                if a <= 0. {
                    continue;
                }
                let k = (j * self.w + i) * 4;
                let p = &mut self.pixels[k..k + 4];
                let keep = if self.add { 1. } else { 1. - a };
                for c in 0..3 {
                    p[c] = p[c] * keep + col[c] * a * light;
                }
                p[3] = (a + p[3] * keep).min(1.);
            }
        }
    }

    // Analytic tapered segment. Bound both ends so even a very fast drop
    // cannot have its tail clipped by the radius of its head.
    fn line(
        &mut self,
        p: [f32; 2],
        delta: [f32; 2],
        r: f32,
        col: [f32; 3],
        opacity: f32,
        taper: f32,
    ) {
        let [vx, vy] = delta;
        let len = vx.hypot(vy);
        if len < 0.01 {
            return;
        }
        let (dx, dy) = (vx / len, vy / len);
        let ext = delta.map(|v| v.abs() * 0.5 + r + 1.);
        self.paint(
            [p[0] + vx * 0.5, p[1] + vy * 0.5],
            ext,
            col,
            opacity,
            |x, y| {
                let along = x * dx + y * dy;
                let u = (along / len + 0.5).clamp(0., 1.);
                let half = r * (1. - 0.55 * u * taper);
                let perp = (x * dy - y * dx).abs();
                let edge = (along.abs() - 0.5 * len).max(0.);
                let a = (half + 0.5 - perp.hypot(edge)).clamp(0., 1.).min(2. * half);
                (a * (1. - u * taper), 1.)
            },
        );
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn draw(
    buf: &mut [f32],
    w: usize,
    height: usize,
    e: &Emitter,
    i: i64,
    age: f64,
    u: f64,
    pos: (f64, f64),
    vel: (f64, f64),
    size: f64,
    alpha: f64,
    color: [f64; 3],
    history: &[(f64, f64)],
) {
    if alpha <= 0. || size <= 0. {
        return;
    }
    let mut c = Canvas {
        pixels: buf,
        w,
        h: height,
        add: e.additive,
    };
    let rand = |k| h(e.seed, i, k) as f32;
    let (p, v) = ([pos.0 as f32, pos.1 as f32], [vel.0 as f32, vel.1 as f32]);
    let (age, u) = (age as f32, u as f32);
    let mut a = alpha as f32;
    let mut r = (size as f32).max(0.48);
    let mut col = color.map(|x| x as f32);
    let mut kind = e.sprite.as_str();
    let phase = TAU * rand(17);
    let depth = rand(18);
    let pulse = (0.5 + 0.5 * (phase + age * (3. + depth * 5.)).sin()).powi(3);
    let mut rotation = phase + age * (rand(19) - 0.5) * 3.;
    // A single blast contains fast incandescent fragments, a hot central
    // plume, and dimmer drifting material with a slower cooling curve.
    if kind == "blast" {
        if depth < 0.68 {
            kind = "spark";
            r *= 0.31;
            a *= 1.6 * (0.65 + 0.35 * pulse);
        } else {
            kind = "puff";
            r *= 1.3 + u * 8.;
            a *= 0.57 * (1. - smooth(u * 1.45)) + 0.23;
            let heat = 1. - smooth(u * 1.82);
            col = std::array::from_fn(|j| {
                col[j] * heat * [1.42, 0.66, 0.31][j] + [0.42, 0.35, 0.31][j] * (1. - heat) * col[0]
            });
        }
    }
    if kind == "paper" || kind == "card" || kind == "bokeh" {
        let hue = (0.85 * rand(23) + 0.15 * u) as f64;
        col = std::array::from_fn(|j| super::lerp(e.color0[j], e.color1[j], hue) as f32);
        if kind == "paper" {
            // Stagger channel interpolation across the two supplied inks.
            for j in 0..3 {
                col[j] = super::lerp(
                    e.color0[j],
                    e.color1[j],
                    smooth(0.5 + 0.72 * (hue as f32 * TAU + 2.1 * j as f32).sin()) as f64,
                ) as f32;
            }
        }
        if kind == "card" {
            rotation = 0.47 * (rotation * 0.7).sin();
        }
    }
    if kind == "firefly" {
        a *= 0.22 + 1.35 * pulse;
    }
    if kind == "star" {
        a *= 0.32 + 0.9 * pulse;
    }
    if kind == "mote" {
        a *= 0.5 + 0.5 * pulse;
    }
    if kind == "flake" {
        a *= 0.55 + 0.45 * depth;
    }
    if kind == "ember" {
        a *= 0.48 + 0.52 * pulse;
    }
    if !history.is_empty() && (e.sprite != "blast" || kind == "spark") {
        let mut from = p;
        for (j, &(x, y)) in history.iter().rev().enumerate() {
            let q = 1. - j as f32 / history.len() as f32;
            let to = [x as f32, y as f32];
            c.line(
                from,
                [to[0] - from[0], to[1] - from[1]],
                (r * 0.4 * q).max(0.3),
                col,
                a * q * q * 0.61,
                1. - ((q - 1. / history.len() as f32) / q).powi(2),
            );
            from = to;
        }
    }
    if matches!(kind, "streak" | "spark" | "ember") {
        let rain = kind == "streak";
        let duration = if rain {
            0.018 + 0.024 * depth
        } else if history.is_empty() {
            0.035
        } else {
            0.012
        };
        c.line(
            p,
            v.map(|x| -x * duration),
            r * if rain { 0.56 } else { 0.48 },
            col,
            a,
            0.98,
        );
        if rain {
            r *= 0.8;
        }
    }
    let (sn, cs) = rotation.sin_cos();
    let flip = (phase + age * (3.5 + depth * 4.5)).cos();
    let reach = match kind {
        "star" | "firefly" => 4.8,
        "spark" | "ember" => 3.8,
        "flame" => 2.4,
        "soft" => 2.2,
        "puff" => 1.55,
        "mote" | "flake" => 1.9,
        _ => 1.35,
    };
    let extent = r * reach + 1.;
    c.paint(p, [extent; 2], col, a, |x, y| {
        let (s, t) = ((x * cs + y * sn) / r, (y * cs - x * sn) / r);
        let d2 = s * s + t * t;
        if d2 > (reach + 1. / r).powi(2) {
            return (0., 0.);
        }
        let d = d2.sqrt();
        let edge = |dist: f32| (0.5 + r * dist).clamp(0., 1.);
        match kind {
            "streak" => (bell(d / 1.25) * 0.84, 1.),
            "spark" | "ember" => (
                edge(0.7 - d) + 0.17 * bell(d / 3.8),
                1. + 0.65 * bell(d / 1.4),
            ),
            "hard" => (edge(1. - d), 1.),
            "card" | "paper" => {
                let half = 0.95 * flip.abs().max(0.025);
                let bottom = 0.46 + 0.09 * s * flip;
                let mask = edge(half - s.abs()) * edge(bottom - t.abs());
                let sheen = bell((s + 0.85 * flip) / 0.3);
                let rim = 1. - edge((half - s.abs()).min(bottom - t.abs()) - 0.065);
                (mask, 0.62 + 0.45 * flip.abs() + 0.6 * sheen + 0.35 * rim)
            }
            "bokeh" => {
                let iris = d * (1. + 0.035 * (s * t).powi(2));
                let feather = 0.09 + 0.12 * depth + 0.6 / r;
                (
                    smooth((1. + feather - iris) / (2. * feather))
                        * (0.52 + 0.64 * bell((iris - 0.88) / 0.24)),
                    1.,
                )
            }
            "ring" | "bubble" | "foam" => {
                let rim = bell((d - 0.94) / (0.105 + 0.95 / r));
                if kind == "ring" {
                    return (rim, 1.);
                }
                let gleam = bell(
                    ((x / r + 0.41).powi(2) + (y / r + 0.54).powi(2)).sqrt() / (0.24 + 0.5 / r),
                );
                let light = ((x + y) / r * 0.72).abs();
                (
                    rim * (0.25 + 0.84 * light.powi(4)) + gleam + 0.048 * edge(1. - d),
                    1. + gleam,
                )
            }
            "firefly" | "star" => {
                let ray = if kind == "star" {
                    bell(s / (0.1 + 0.35 / r)) * bell(t / 4.8)
                        + bell(t / (0.1 + 0.35 / r)) * bell(s / 4.8)
                } else {
                    0.
                };
                (
                    0.15 * bell(d / 4.8) + bell(d / 1.2) + ray * (0.24 + 0.8 * pulse),
                    1. + 0.48 * bell(d),
                )
            }
            "puff" => (bell(d / 1.55), 1.),
            "flame" => {
                let trail = (y / r).clamp(-1.6, 1.6);
                let lateral = x / r + 0.28 * trail * sn;
                let shape = lateral * lateral * (1. - trail * 0.38) + trail * trail * 0.31;
                ((1. - shape * 0.65).max(0.).powi(2), 1.)
            }
            "flake" | "mote" => {
                let blur = (0.18 + 0.7 * depth * depth + 0.28 / r).min(0.88);
                (
                    smooth((1. + blur - d) / (2. * blur)) * (1. - 0.5 * blur),
                    1.,
                )
            }
            _ => (bell(d / 2.2), 1.),
        }
    });
}

// Advect a shared density field through the accumulated plume. A single
// sample per covered pixel keeps the noise coherent between overlapping puffs.
pub(super) fn develop(e: &Emitter, buf: &mut [f32], w: usize, height: usize, time: f64) {
    let fire = e.sprite == "flame";
    if !(fire || e.sprite == "puff" || e.sprite == "blast") || w == 0 || height == 0 {
        return;
    }
    let scale = 1080. / height as f32;
    let seed = e.seed as u32;
    let time = time as f32;
    let speed = e.speed as f32;
    let (sn, cs) = (e.angle as f32).to_radians().sin_cos();
    crate::par::rows_mut(buf, w * 4, |y, row| {
        for (x, p) in row.chunks_exact_mut(4).enumerate() {
            if p[3] <= 0. {
                continue;
            }
            let noise = crate::transitions::vnoise;
            let a = (x as f32 * scale - time * speed * cs) * 0.011;
            let b = (y as f32 * scale - time * speed * sn) * 0.011;
            let swirl = noise(a * 0.72, b * 0.72 + time * 0.5, seed) - 0.5;
            let (a, b) = (a + 1.2 * swirl, b + 0.6 * swirl);
            let field = 0.55 * noise(a, b, seed ^ 33)
                + 0.3 * noise(a * 2.6 + time * 0.5, b * 2.6, seed ^ 55)
                + 0.15 * noise(a * 6., b * 6., seed ^ 77);
            if fire {
                let heat = p[3] * (0.16 + field * 1.4);
                let value = 0.28 + 1.05 * smooth(heat * 1.45);
                let gain = value * (0.65 + 0.7 * field) / (1. + 0.49 * p[0]);
                p[0] *= gain * 1.45;
                p[1] *= gain * (0.45 + 0.8 * heat);
                p[2] *= gain * heat;
                p[3] *= value.min(1.);
            } else {
                let density = (0.16 + 1.65 * smooth((field - 0.14) * 1.35)).min(1. / p[3]);
                for j in 0..3 {
                    p[j] *= density * (0.83 + 0.43 * field);
                }
                p[3] *= density;
            }
        }
    });
}

/// Fixed population convenience layers use the same optics as full emitters.
/// Their size control is already measured in output pixels.
pub(crate) fn simple(
    f: &mut Frame,
    t: f64,
    kind: &str,
    count: u32,
    color: [f64; 3],
    size: f64,
    seed: u64,
) {
    if count == 0 || f.h == 0 {
        return;
    }
    let (sprite, life, speed, angle, spread, y, height, r, alpha) = match kind {
        "rain" => ("streak", 1.05, 1430., 99., 2., -0.05, 0., 0.35, 0.68),
        "snow" => ("flake", 10., 125., 91., 9., -0.05, 0., 0.95, 0.88),
        "embers" => ("ember", 3.6, 290., 270., 20., 1.02, 0., 0.68, 0.98),
        "sparks" => ("spark", 1.35, 850., 270., 25., 1.02, 0., 0.58, 1.),
        _ => ("mote", 7., 16., 280., 60., 0.55, 1.15, 0.94, 0.38),
    };
    let hot = matches!(kind, "embers" | "sparks");
    let radius = size * r * 1080. / f.h as f64;
    let e = Emitter {
        shape: "rect".into(),
        sprite: sprite.into(),
        width: 1.18,
        y,
        height,
        life,
        rate: count as f64 / life,
        speed,
        speed_var: speed * 0.33,
        angle,
        spread,
        turbulence: match kind {
            "rain" => 0.,
            "embers" => 140.,
            "sparks" => 95.,
            "snow" => 28.,
            _ => 6.,
        },
        size0: radius,
        size1: radius * if hot { 0.25 } else { 1. },
        size_var: 0.55,
        color0: color,
        color1: color,
        alpha0: alpha,
        alpha1: if hot || kind == "dust" { 0. } else { alpha },
        fade_in: if kind == "dust" { 0.32 } else { 0.04 },
        prewarm: true,
        additive: true,
        seed,
        ..Emitter::default()
    };
    super::render(&e, f, t);
}
