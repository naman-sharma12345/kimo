//! Current-quality timeline transitions. Masks run in the layer compositor.
//! Camera and surface transitions sample two associated, full-size canvases.
use super::{hash, sstep, vnoise, voro, Frame, Plan, Transition};
use crate::{par::rows_mut, render::composite};
use std::f32::consts::{PI, TAU};
type Pixel = [f32; 4];

pub(super) fn build(p: &mut Plan, tr: &Transition, travel: f32, w: f32, h: f32) {
    // Back and elastic eases can overshoot position, never coverage or exposure.
    let k = travel.clamp(0., 1.);
    let kind = tr.kind.as_str();
    let seed = tr.seed;
    let soft = tr.softness.clamp(0., 1.) as f32;
    let aa = crate::quality::px(2.).max(1.);
    let feather = |span: f32| aa + (soft - 0.08).max(0.) * span;
    let n = tr.count.round().clamp(2., 128.) as f32;
    let angle = tr.angle as f32;
    let strength = tr.intensity.clamp(0., 4.) as f32;
    let color = tr.color.map(|v| v as f32);
    match kind {
        "vfx_graph" => {}
        "morph_cut" => p.morph = Some(k),
        "push" => crate::pushwipe::push_plan(p, tr, k, w as usize, h as usize),
        "gradient_wipe" => crate::pushwipe::gradient_plan(p, tr, k, w as usize, h as usize),
        "slide_left" | "slide_right" | "slide_up" | "slide_down" => {
            let d = 1. - travel as f64;
            match kind {
                "slide_left" => p.dx = d * w as f64,
                "slide_right" => p.dx = -d * w as f64,
                "slide_up" => p.dy = d * h as f64,
                _ => p.dy = -d * h as f64,
            }
        }
        "wipe" | "wipe_left" | "wipe_right" | "wipe_up" | "wipe_down" | "diagonal" => {
            let deg = match kind {
                "wipe_left" => 0.,
                "wipe_right" => 180.,
                "wipe_up" => 90.,
                "wipe_down" => 270.,
                "diagonal" if angle == 0. => 45.,
                _ => angle,
            };
            let (s, c) = deg.to_radians().sin_cos();
            let span = w * c.abs() + h * s.abs();
            let edge = sweep(k, span, feather(span));
            mask(p, w, h, move |x, y| edge(x * c + y * s + span * 0.5));
        }
        "iris" | "split_h" | "split_v" => {
            let axis = match kind {
                "split_h" => 0,
                "split_v" => 1,
                _ => 2,
            };
            let r = 0.5 * [w, h, w.hypot(h)][axis];
            let edge = sweep(k, r, feather(r));
            mask(p, w, h, move |x, y| {
                edge(match axis {
                    0 => x.abs(),
                    1 => y.abs(),
                    _ => x.hypot(y),
                })
            });
        }
        "clock" => {
            let start = (angle - 90.).to_radians();
            // Signed angular distance to both boundaries avoids a jagged fixed seam.
            mask(p, w, h, move |x, y| {
                let width =
                    (aa / (TAU * x.hypot(y).max(0.5)) + (soft - 0.08).max(0.) * 0.5).min(0.5);
                let a = ((y.atan2(x) - start) / TAU - k * 0.5 + 0.5).rem_euclid(1.) - 0.5;
                sstep(((k * (1. + 2. * width)) * 0.5 - a.abs()) / width)
            });
        }
        "blinds" => {
            let pitch = (h / n).max(1.);
            let edge = sweep(k, 1., feather(pitch) / pitch);
            mask(p, w, h, move |_, y| {
                let r = (y + 0.5 * h) / pitch;
                edge(0.82 * r.fract() + 0.18 * r.floor() / (n - 1.))
            });
        }
        "checker" | "block_dissolve" => {
            let pitch = (w / n).max(1.);
            let checker = kind == "checker";
            let edge = sweep(k, 1., soft.max(0.035));
            mask(p, w, h, move |x, y| {
                let (u, v) = ((x + w * 0.5) / pitch, (y + h * 0.5) / pitch);
                let (i, j) = (u as i32, v as i32);
                if checker {
                    let d = (u.fract() - 0.5).abs().max((v.fract() - 0.5).abs());
                    edge(
                        0.41 * ((i + j) & 1) as f32
                            + 0.59 * (x / w + y / h + 1.) * 0.5 * 0.48
                            + 0.58 * d,
                    )
                } else {
                    edge(hash(i, j, seed))
                }
            });
        }
        "noise_dissolve" => {
            let freq = n / w;
            let edge = sweep(k, 1., soft.max(0.025));
            mask(p, w, h, move |x, y| {
                let (u, v) = (x * freq, y * freq);
                let warp = vnoise(u, v, seed) - 0.5;
                let field = 0.55 * vnoise(u * 2. + warp, v * 2. - warp, seed ^ 231)
                    + 0.30 * vnoise(u * 5., v * 5., seed ^ 91)
                    + 0.15 * vnoise(u * 13., v * 13., seed ^ 7);
                edge((0.5 + 1.55 * (field - 0.5)).clamp(0., 1.))
            });
        }
        "dip_black" | "dip_white" | "dip_color" => {
            let tint = match kind {
                "dip_black" => [0.; 3],
                "dip_white" => [1.; 3],
                _ => color,
            };
            p.op = sstep(2. * k - 1.);
            p.dip = Some((tint, sstep(k * 2.)));
        }
        "flash" | "light_leak" | "film_burn" => {
            let burn = kind == "film_burn";
            let flash = kind == "flash";
            p.op = sstep(
                (k - 0.5)
                    / if flash {
                        0.12
                    } else if burn {
                        0.19
                    } else {
                        0.42
                    }
                    + 0.5,
            );
            if k > 0. && k < 1. && strength > 0. {
                p.overlay = Some(Box::new(move |f| {
                    illuminate(f, k, seed, strength, flash, burn, color)
                }));
            }
        }
        "whip_left" | "whip_right" | "zoom" | "zoom_blur" | "spin" => {
            let movement = match kind {
                "whip_left" => Move::Pan(1.),
                "whip_right" => Move::Pan(-1.),
                "spin" => Move::Roll,
                "zoom" => Move::Push,
                _ => Move::Crash,
            };
            pair(p, k, move |a, b| camera(a, b, k, movement, strength));
        }
        "glitch" => pair(p, k, move |a, b| tear(a, b, k, seed, strength, n)),
        "page_peel" => pair(p, k, move |a, b| peel(a, b, k, angle, strength, soft)),
        "card_wipe" => pair(p, k, move |a, b| cards(a, b, k, n.min(32.), soft)),
        "barn_doors" => pair(p, k, move |a, b| doors(a, b, k, strength)),
        "ripple_dissolve" => pair(p, k, move |a, b| water(a, b, k, strength, n, soft)),
        "shatter_cells" => pair(p, k, move |a, b| cells(a, b, k, n, seed, strength)),
        "shatter" => pair(p, k, move |a, b| {
            crate::glass::compose(a, b, k, seed, n / 9., strength)
        }),
        "cube_spin" | "flip_over" => {
            let cube = kind == "cube_spin";
            pair(p, k, move |a, b| turn(a, b, k, angle, cube));
        }
        _ => p.op = k,
    }
}

fn mask(p: &mut Plan, w: f32, h: f32, f: impl Fn(f32, f32) -> f32 + 'static) {
    p.mask = Some(Box::new(move |x, y| {
        f(x as f32 + 0.5 - w * 0.5, y as f32 + 0.5 - h * 0.5)
    }));
}

fn sweep(k: f32, span: f32, width: f32) -> impl Fn(f32) -> f32 {
    let front = k * (span + width);
    move |distance| sstep((front - distance) / width)
}

fn copy(f: &Frame) -> Frame {
    Frame {
        w: f.w,
        h: f.h,
        d: f.d.clone(),
    }
}

fn transfer(f: &mut Frame, encode: bool) {
    let convert = if encode {
        composite::encode
    } else {
        composite::decode
    };
    rows_mut(&mut f.d, 4 * f.w, |_, row| {
        for px in row.chunks_exact_mut(4) {
            let a = px[3];
            if a > 0. {
                for c in &mut px[..3] {
                    *c = convert(*c / a, true) * a;
                }
            }
        }
    });
}

// Convert only once per input. All interpolation, including the shutter,
// operates on associated linear light. Endpoints bypass all resampling.
fn pair(p: &mut Plan, k: f32, render: impl Fn(&Frame, &Frame) -> Frame + 'static) {
    p.compose = Some(Box::new(move |a, b| {
        if k <= 0. {
            return copy(a);
        }
        if k >= 1. {
            return copy(b);
        }
        if !crate::quality::encoded() {
            return render(a, b);
        }
        let mut a = copy(a);
        let mut b = copy(b);
        transfer(&mut a, false);
        transfer(&mut b, false);
        let mut out = render(&a, &b);
        transfer(&mut out, true);
        out
    }));
}

fn draw(f: &Frame, pixel: impl Fn(f32, f32) -> Pixel + Sync) -> Frame {
    let mut out = Frame::new(f.w, f.h);
    rows_mut(&mut out.d, 4 * f.w, |y, row| {
        for (x, p) in row.chunks_exact_mut(4).enumerate() {
            p.copy_from_slice(&pixel(x as f32 + 0.5, y as f32 + 0.5));
        }
    });
    out
}

#[inline]
fn mix(a: Pixel, b: Pixel, t: f32) -> Pixel {
    std::array::from_fn(|i| a[i] + (b[i] - a[i]) * t)
}
fn shade(mut p: Pixel, s: f32) -> Pixel {
    for v in &mut p[..3] {
        *v *= s;
    }
    p
}

#[inline]
fn sample(f: &Frame, x: f32, y: f32) -> Pixel {
    let x = (x - 0.5).clamp(0., (f.w - 1) as f32);
    let y = (y - 0.5).clamp(0., (f.h - 1) as f32);
    let (i, j) = (x as usize, y as usize);
    let get = |x, y| {
        let i: usize = 4 * (y * f.w + x);
        f.d[i..i + 4].try_into().unwrap()
    };
    let (r, d) = ((i + 1).min(f.w - 1), (j + 1).min(f.h - 1));
    mix(
        mix(get(i, j), get(r, j), x.fract()),
        mix(get(i, d), get(r, d), x.fract()),
        y.fract(),
    )
}

fn bell(x: f32) -> f32 {
    (-x * x).exp()
}

#[derive(Clone, Copy)]
enum Move {
    Pan(f32),
    Roll,
    Push,
    Crash,
}

// Both sides accelerate through the cut in the same direction. Sample a
// local arc of the camera path with a tapered shutter, strongest at the cut.
fn camera(a: &Frame, b: &Frame, k: f32, m: Move, it: f32) -> Frame {
    let (w, h) = (a.w as f32, a.h as f32);
    let (cx, cy) = (w * 0.5, h * 0.5);
    let energy = (4. * k * (1. - k)).powi(3) * it.min(1.8);
    let cross = if matches!(m, Move::Push) { 0.48 } else { 0.25 };
    let blend = sstep((k - 0.5) / cross + 0.5);
    let path = |q: f32| {
        let r = q.abs().min(1.35);
        let z = r * r * it.min(1.8);
        let (pan, roll, zoom) = match m {
            Move::Pan(sign) => (sign * q.signum() * 0.26 * w * z, 0., 1. + 0.30 * z),
            Move::Roll => (0., q.signum() * z * 1.38, 1. + z * 0.92),
            Move::Push => (0., 0., (q.signum() * 0.19 * z).exp()),
            Move::Crash => (0., 0., (q.signum() * 0.51 * z).exp()),
        };
        let (s, c) = roll.sin_cos();
        (pan, c / zoom, s / zoom)
    };
    let span = match m {
        Move::Push => 0.045,
        Move::Pan(_) => 0.24,
        _ => 0.17,
    };
    let samples = (1. + w.max(h) * span * energy * 0.68).ceil().clamp(1., 64.) as usize;
    let taps = |q: f32| {
        let mut taps = Vec::with_capacity(samples);
        for i in 0..samples {
            let t = (i as f32 + 0.5) / samples as f32 - 0.5;
            let (dx, c, s) = path(q + t * span * (4. * k * (1. - k)).powi(2));
            taps.push((dx, c, s, 1. - 4. * t * t));
        }
        taps
    };
    let from = taps(2. * k);
    let to = taps(2. * (k - 1.));
    // Only the outer fringe of a whip or roll can overscan. Reflect it
    // once before the clamped sampler instead of replicating a border row.
    let mirror = |u: f32, size: f32| size - (u.abs() - size).abs();
    draw(a, |x, y| {
        let mut acc = [0.; 4];
        let mut weight = 0.;
        for (pic, taps, gain) in [(a, &from, 1. - blend), (b, &to, blend)] {
            if gain <= 0. {
                continue;
            }
            for &(dx, c, s, wt) in taps {
                // Ease the incoming lens magnification back to unity at the
                // frame boundary. A simple zoom-out would show repeated faces.
                let c = if c > 1. && matches!(m, Move::Crash | Move::Push) {
                    let radius = ((x - cx) / cx).abs().max(((y - cy) / cy).abs());
                    let gain = c.min(1.9);
                    gain / (1. + (gain - 1.) * radius * radius)
                } else {
                    c
                };
                let u = cx + c * (x - cx) - s * (y - cy) + dx;
                let v = cy + s * (x - cx) + c * (y - cy);
                let p = sample(pic, mirror(u, w), mirror(v, h));
                for j in 0..4 {
                    acc[j] += p[j] * wt * gain;
                }
                weight += wt * gain;
            }
        }
        acc.map(|v| v / weight)
    })
}

fn illuminate(f: &mut Frame, k: f32, seed: u32, it: f32, flash: bool, burn: bool, color: [f32; 3]) {
    let (w, h) = (f.w as f32, f.h as f32);
    let encoded = crate::quality::encoded();
    let ox = 0.16 + 0.68 * hash(11, 12, seed);
    let oy = 0.16 + 0.68 * hash(13, 14, seed);
    let env = 1. - (2. * k - 1.).abs();
    let tint = if color == [0.; 3] {
        [1.; 3]
    } else {
        color.map(|c| composite::decode(c, encoded))
    };
    let flash_gain = if k < 0.5 {
        sstep((k - 0.28) / 0.22)
    } else {
        1. - sstep((k - 0.5) / 0.42)
    };
    rows_mut(&mut f.d, 4 * f.w, |y, row| {
        for (x, p) in row.chunks_exact_mut(4).enumerate() {
            let (u, v) = ((x as f32 + 0.5) / w, (y as f32 + 0.5) / h);
            let coverage = p[3];
            if coverage <= 0. {
                continue;
            }
            let light = if flash {
                tint.map(|c| c * flash_gain)
            } else if burn {
                let d = ((u - ox) * w).hypot((v - oy) * h) / w.hypot(h);
                let grain = 0.24 * (vnoise(6. * u + k, 5. * v, seed) - 0.5)
                    + 0.10 * (vnoise(19. * u, 17. * v - k, seed ^ 12) - 0.5)
                    + 0.04 * (vnoise(68. * u, 51. * v, seed ^ 43) - 0.5);
                let front = 1.16 * env - d + grain;
                let hot = sstep(front / 0.18) * sstep(env / 0.23);
                let core = sstep((front - 0.08) / 0.68);
                [
                    hot,
                    hot * (0.12 + 0.64 * core),
                    hot * (0.015 + 0.34 * core * core),
                ]
            } else {
                let axis = if ox < 0.5 { u } else { 1. - u };
                let d = axis + 0.24 * (v - oy) - 1.7 * k + 0.38;
                let veil = bell(d / 0.53);
                let streak = bell((d + 0.24) / 0.086);
                let spill = bell((d - 0.28) / 0.18) * bell((v - oy) / 0.6);
                let a = sstep(env / 0.75);
                [
                    a * (0.68 * veil + 0.26 * streak + 0.14 * spill),
                    a * (0.24 * veil + 0.35 * streak),
                    a * (0.075 * veil + 0.18 * spill),
                ]
            };
            for j in 0..3 {
                let src = composite::decode(p[j] / coverage, encoded);
                let out = if flash {
                    src + (light[j] - src * flash_gain) * it.min(1.)
                } else {
                    src + light[j] * it * (1. - src.clamp(0., 1.))
                };
                p[j] = composite::encode(out, encoded) * coverage;
            }
        }
    });
}

fn tear(a: &Frame, b: &Frame, k: f32, seed: u32, it: f32, n: f32) -> Frame {
    let (w, h) = (a.w as f32, a.h as f32);
    let beat = (k * 13.).floor() as i32;
    let power = (4. * k * (1. - k)).powi(3) * it;
    draw(a, |x, y| {
        let row = (y * n / h) as i32;
        let line = (y * n * 6. / h) as i32;
        let column = (x * 6. / w) as i32;
        // Stable hand-off per packet, independent of the evolving tear.
        let phase = 0.16 + 0.46 * hash(row, 0, seed) + 0.20 * hash(line, column, seed ^ 151);
        let f = if k >= phase { b } else { a };
        let offset = power
            * w
            * ((hash(row, beat, seed ^ 81) - 0.5) * 0.17
                + (hash(line, beat, seed ^ 71) - 0.5) * 0.042);
        let u = (x + offset).rem_euclid(w);
        let mut pix = sample(f, u, y);
        for (channel, sign) in [(0, -1.), (2, 1.)] {
            let c = sample(f, (u + sign * w * 0.009 * power).rem_euclid(w), y);
            if c[3] > 0. {
                pix[channel] = c[channel] * pix[3] / c[3];
            }
        }
        pix
    })
}

fn doors(a: &Frame, b: &Frame, k: f32, it: f32) -> Frame {
    let half = a.w as f32 * 0.5;
    let dx = k * half;
    draw(a, |x, y| {
        let d = (x - half).abs() - dx;
        let u = x - (x - half).signum() * dx;
        let shadow =
            0.32 * it.min(2.) * bell(d / (half * 0.055)) * sstep(k * 12.) * sstep((1. - k) * 12.);
        mix(
            shade(sample(b, x, y), 1. - shadow),
            sample(a, u, y),
            sstep(d + 0.5),
        )
    })
}

fn cards(a: &Frame, b: &Frame, k: f32, n: f32, soft: f32) -> Frame {
    let pitch = a.w as f32 / n;
    let duration = 0.34 + 0.22 * soft;
    draw(a, |x, y| {
        let col = (x / pitch).floor();
        let local = sstep((k - (1. - duration) * col / (n - 1.)) / duration);
        let cx = (col + 0.5) * pitch;
        let width = (PI * local).cos().abs();
        let cover = sstep(0.5 + width * pitch * 0.5 - (x - cx).abs()).max(width.powi(8));
        let paper = if local < 0.5 { a } else { b };
        let u = cx + ((x - cx) / width.max(0.01)).clamp(-pitch * 0.5, pitch * 0.5);
        let base = mix(sample(a, x, y), sample(b, x, y), local);
        mix(
            shade(base, 0.32),
            shade(sample(paper, u, y), 0.42 + 0.58 * width),
            cover,
        )
    })
}

// Project a strip onto a cylinder. Its printed distance along the arc
// grows faster than its screen distance, with a lifted, pale underside.
fn peel(a: &Frame, b: &Frame, k: f32, angle: f32, it: f32, soft: f32) -> Frame {
    let (s, c) = if angle == 0. { 135_f32 } else { angle }
        .to_radians()
        .sin_cos();
    let (w, h) = (a.w as f32, a.h as f32);
    let span = c.abs() * w + s.abs() * h;
    let r = span * (0.062 + 0.06 * soft) * (4. * k * (1. - k));
    let edge = span * (k - 0.5);
    draw(a, |x, y| {
        let d = c * (x - 0.5 * w) + s * (y - 0.5 * h) - edge;
        if d >= r {
            return sample(a, x, y);
        }
        let behind = shade(
            sample(b, x, y),
            1. - 0.42 * it.min(2.) * bell(d / r.max(1.)),
        );
        if d < -0.5 {
            return behind;
        }
        let t = (d / r.max(0.01)).clamp(0., 1.);
        let arc = (1. - t).asin();
        let offset = r * (1. - arc) - d;
        let mut face = sample(a, x + c * offset, y + s * offset);
        let back = arc.sin().powi(2);
        for j in 0..3 {
            face[j] = face[j] * (1. - 0.69 * back)
                + face[3] * (0.38 * back + 0.24 * bell((t - 0.28) / 0.16)) * it;
        }
        mix(behind, face, sstep(d + 0.5))
    })
}

fn water(a: &Frame, b: &Frame, k: f32, it: f32, n: f32, soft: f32) -> Frame {
    let (cx, cy) = (a.w as f32 * 0.5, a.h as f32 * 0.5);
    let radius = cx.hypot(cy);
    let width = soft.max(1. / radius);
    let front = k * (1. + width);
    draw(a, |x, y| {
        let (u, v) = (x - cx, y - cy);
        let r = u.hypot(v);
        let d = front - r / radius - width * 0.5;
        let wave = (d * n * TAU).sin() * bell((d - 0.035) / 0.14) * 4. * k * (1. - k) * it;
        let shift = 0.027 * wave * radius / r.max(1.);
        let (x, y) = (x + u * shift, y + v * shift);
        shade(
            mix(
                sample(a, x, y),
                sample(b, x, y),
                sstep(0.5 + d / width + 0.28 * wave),
            ),
            1. + 0.14 * wave,
        )
    })
}

fn cells(a: &Frame, b: &Frame, k: f32, n: f32, seed: u32, it: f32) -> Frame {
    let (w, h) = (a.w as f32, a.h as f32);
    let pitch = (w / n).max(3.);
    let (ox, oy) = (
        w * (0.3 + 0.4 * hash(5, 6, seed)),
        h * (0.3 + 0.4 * hash(7, 8, seed)),
    );
    draw(a, |x, y| {
        let (q, d1, d2, cx, cy) = voro(x, y, pitch, seed);
        let delay = 0.08 + 0.55 * ((cx - ox).hypot(cy - oy) / w.hypot(h)).min(1.) + 0.14 * q;
        let local = (k - delay) / 0.22;
        let lift = sstep(local);
        let crack = sstep((local + 0.36) / 0.34) * (1. - lift) * it;
        let z = 1. - 0.33 * lift;
        let mut tile = sample(a, cx + (x - cx) * z, cy + (y - cy) * z);
        let edge = bell((d2 - d1) / (pitch * 0.034).max(1.));
        for j in 0..3 {
            tile[j] += tile[3] * crack * (0.46 * edge + 0.10 * q);
        }
        mix(tile, sample(b, x, y), lift)
    })
}

fn turn(a: &Frame, b: &Frame, k: f32, angle: f32, cube: bool) -> Frame {
    let mut faces = if cube {
        crate::transitions3d::cube_spin(a, b, k, angle as f64)
    } else {
        crate::transitions3d::flip_over(a, b, k, angle as f64)
    };
    // A low-resolution ambient plate keeps the edge-on frame from flashing black.
    let mut plate = Frame::new(16.min(a.w), 12.min(a.h));
    for y in 0..plate.h {
        let (y0, y1) = (y * a.h / plate.h, (y + 1) * a.h / plate.h);
        for x in 0..plate.w {
            let (x0, x1) = (x * a.w / plate.w, (x + 1) * a.w / plate.w);
            let mut sum = [0.; 4];
            for py in y0..y1 {
                for px in x0..x1 {
                    let i = 4 * (py * a.w + px);
                    for j in 0..4 {
                        sum[j] += a.d[i + j] * (1. - k) + b.d[i + j] * k;
                    }
                }
            }
            let count = ((y1 - y0) * (x1 - x0)) as f32;
            let c = shade(sum.map(|v| v / count), 0.22);
            plate.d[(y * plate.w + x) * 4..][..4].copy_from_slice(&c);
        }
    }
    let (w, h) = (a.w as f32, a.h as f32);
    rows_mut(&mut faces.d, a.w * 4, |y, row| {
        for (x, p) in row.chunks_exact_mut(4).enumerate() {
            if p[3] < 1. {
                let bg = sample(
                    &plate,
                    (x as f32 + 0.5) * plate.w as f32 / w,
                    (y as f32 + 0.5) * plate.h as f32 / h,
                );
                let hole = 1. - p[3];
                for j in 0..4 {
                    p[j] += hole * bg[j];
                }
            }
        }
    });
    faces
}
