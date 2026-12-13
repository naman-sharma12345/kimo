//! Pixel centres are zero-based. Resample associated linear RGB, then
//! return straight pixels to the graph. All copies share one source image.
use super::{composite, luma, str_param, studio::scalar, Frame, GNode, Value};
use crate::par::rows_mut;

#[derive(Clone, Copy, PartialEq)]
enum Edge {
    Transparent,
    Clamp,
    Repeat,
    Mirror,
}

impl Edge {
    fn read(p: &Value, default: &str) -> Self {
        match str_param(p, "edge", default) {
            "repeat" => Self::Repeat,
            "mirror" => Self::Mirror,
            "clamp" => Self::Clamp,
            _ => Self::Transparent,
        }
    }
    #[inline]
    fn index(self, i: i64, n: usize) -> Option<usize> {
        let n = n as i64;
        if (0..n).contains(&i) {
            return Some(i as usize);
        }
        Some(match self {
            Self::Transparent => return None,
            Self::Clamp => i.clamp(0, n - 1),
            Self::Repeat => i.rem_euclid(n),
            Self::Mirror => {
                let j = i.rem_euclid(n * 2);
                j.min(2 * n - 1 - j)
            }
        } as usize)
    }
}

struct Sampler<'a> {
    src: &'a Frame,
    edge: Edge,
    encoded: bool,
}

impl Sampler<'_> {
    #[inline]
    fn at(&self, x: f64, y: f64) -> [f32; 4] {
        let (ix, iy) = (x.floor() as i64, y.floor() as i64);
        let (u, v) = ((x - x.floor()) as f32, (y - y.floor()) as f32);
        let mut out = [0.; 4];
        for (j, wy) in [(iy, 1. - v), (iy.saturating_add(1), v)] {
            if wy == 0. {
                continue;
            }
            let Some(sy) = self.edge.index(j, self.src.h) else {
                continue;
            };
            for (i, wx) in [(ix, 1. - u), (ix.saturating_add(1), u)] {
                if wx == 0. {
                    continue;
                }
                let Some(sx) = self.edge.index(i, self.src.w) else {
                    continue;
                };
                let k = 4 * (sy * self.src.w + sx);
                let p = &self.src.d[k..k + 4];
                if wx == 1. && wy == 1. {
                    return [p[0], p[1], p[2], p[3]];
                }
                let a = p[3] * wx * wy;
                for c in 0..3 {
                    out[c] += a * composite::decode(p[c], self.encoded);
                }
                out[3] += a;
            }
        }
        if out[3] > 0. {
            for c in 0..3 {
                out[c] = composite::encode(out[c] / out[3], self.encoded);
            }
        }
        out
    }
}

pub(super) fn displace(src: &Frame, map: &Frame, p: &Value, t: f64) -> Result<Frame, String> {
    let kind = str_param(p, "kind", "vector");
    let ax = scalar(p, "x", 20., t)?;
    let ay = scalar(p, "y", 20., t)?;
    let dispersion = scalar(p, "dispersion", 0., t)?.clamp(-1., 1.);
    let mix = scalar(p, "mix", 1., t)?.clamp(0., 1.);
    let (w, h) = (src.w, src.h);
    let encoded = crate::quality::encoded();
    let sam = Sampler {
        src,
        edge: Edge::read(p, "mirror"),
        encoded,
    };
    let mut out = Frame::new(w, h);
    rows_mut(&mut out.d, w * 4, |y, row| {
        let height = |x: usize, y: usize| {
            let i = 4 * (y * w + x);
            let m = &map.d[i..i + 4];
            luma(m) * m[3]
        };
        for (x, d) in row.chunks_exact_mut(4).enumerate() {
            let i = 4 * (y * w + x);
            let m = &map.d[i..i + 4];
            let (dx, dy) = match kind {
                "uv" => (
                    m[0] * (w - 1) as f32 - x as f32,
                    m[1] * (h - 1) as f32 - y as f32,
                ),
                "height" => (
                    ax * 0.5 * (height((x + 1).min(w - 1), y) - height(x.saturating_sub(1), y)),
                    ay * 0.5 * (height(x, (y + 1).min(h - 1)) - height(x, y.saturating_sub(1))),
                ),
                _ => ((2. * m[0] - 1.) * ax, (2. * m[1] - 1.) * ay),
            };
            let strength = mix * m[3].clamp(0., 1.);
            let sample = |k: f32| {
                sam.at(
                    x as f64 + dx as f64 * k as f64,
                    y as f64 + dy as f64 * k as f64,
                )
            };
            let mut px = sample(strength);
            if dispersion != 0. {
                let red = sample(strength * (1. + dispersion));
                let blue = sample(strength * (1. - dispersion));
                let a = red[3].max(px[3]).max(blue[3]);
                if a > 0. {
                    for (c, s) in [red, px, blue].iter().enumerate() {
                        px[c] =
                            composite::encode(composite::decode(s[c], encoded) * s[3] / a, encoded);
                    }
                }
                px[3] = a;
            }
            d.copy_from_slice(&px);
        }
    });
    Ok(out)
}

pub(super) struct Placement {
    pivot: [f64; 2],
    origin: [f64; 2],
    forward: [f64; 4],
    inverse: [f64; 4],
    footprint: [f64; 2],
    opacity: f32,
}

// The path parser records the length at the start of every nonempty
// segment. Distance-based spacing stays uniform across unequal segments.
fn follow(path: &crate::paths::Path, u: f64, wrap: bool, normal: f64) -> (f64, f64, f64) {
    let distance = (if wrap {
        u.rem_euclid(1.)
    } else {
        u.clamp(0., 1.)
    }) * path.total;
    let i = path
        .cum
        .partition_point(|&start| start <= distance)
        .saturating_sub(1);
    let [x, y, x1, y1] = path.segs[i];
    let length = (x1 - x).hypot(y1 - y);
    let (dx, dy) = ((x1 - x) / length, (y1 - y) / length);
    let along = distance - path.cum[i];
    (
        x + dx * along - dy * normal,
        y + dy * along + dx * normal,
        dy.atan2(dx).to_degrees(),
    )
}

pub(super) fn placements(n: &GNode, t: f64, w: usize, h: usize) -> Result<Vec<Placement>, String> {
    let p = &n.params;
    let path = p
        .get("path")
        .map(|v| {
            let data = v.as_str().ok_or("path must be SVG path data")?;
            crate::paths::Path::parse(data, false)
        })
        .transpose()?;
    let repeat = n.kind == "repeater";
    let count = if repeat {
        scalar(p, "count", 5., t)?
    } else {
        1.
    };
    if !(0.0..=256.).contains(&count) {
        return Err("repeater count must be in 0..256".into());
    }
    let delay = if repeat {
        scalar(p, "delay", 0., t)? as f64
    } else {
        0.
    };
    let offset = if repeat {
        scalar(p, "offset", 0., t)? as f64
    } else {
        0.
    };
    let mut result = Vec::with_capacity(count.ceil() as usize);
    for i in 0..count.ceil() as usize {
        let time = t - i as f64 * delay;
        let get = |k, d| super::num(p, k, d, time);
        let j = i as f64 + offset;
        let scale = get("step_scale", 1.)?;
        if scale <= 0. {
            return Err("step_scale must be positive".into());
        }
        let factor = scale.powf(j);
        let sx = get("scale_x", 1.)? * factor;
        let sy = get("scale_y", 1.)? * factor;
        let skew = get("skew_x", 0.)?;
        if skew.abs() >= 89.99 {
            return Err("skew_x must be between -89.99 and 89.99 degrees".into());
        }
        let shear = skew.to_radians().tan();
        let (path_x, path_y, heading) = if let Some(path) = &path {
            let u = get("progress", 0.)? + j * get("step_progress", 0.)?;
            let (x, y, angle) = follow(path, u, get("wrap", 0.)? > 0.5, get("normal_offset", 0.)?);
            (
                x,
                y,
                if get("auto_orient", 0.)? > 0.5 {
                    angle
                } else {
                    0.
                },
            )
        } else {
            (0., 0., 0.)
        };
        let angle = heading + get("rotation", 0.)? + j * get("step_rotation", 0.)?;
        let (s, c) = angle.to_radians().sin_cos();
        let px = get("pivot_x", 0.5)? * w as f64 - 0.5;
        let py = get("pivot_y", 0.5)? * h as f64 - 0.5;
        let ox = px + path_x + get("x", 0.)? + j * get("step_x", 0.)?;
        let oy = py + path_y + get("y", 0.)? + j * get("step_y", 0.)?;
        let opacity =
            get("opacity", 1.)?.clamp(0., 1.) * get("decay", 1.)?.clamp(0., 1.).powi(i as i32);
        if ![sx, sy, shear, s, c, px, py, ox, oy, opacity]
            .iter()
            .all(|x| x.is_finite())
        {
            return Err("nonfinite affine transform".into());
        }
        // Crossing zero scale is a valid flip animation.
        if sx.abs() < 1e-8 || sy.abs() < 1e-8 || opacity == 0. {
            continue;
        }
        let forward = [c * sx, (c * shear - s) * sy, s * sx, (s * shear + c) * sy];
        let inverse = [(c + shear * s) / sx, (s - shear * c) / sx, -s / sy, c / sy];
        result.push(Placement {
            pivot: [px, py],
            origin: [ox, oy],
            forward,
            inverse,
            footprint: [
                inverse[0].hypot(inverse[1]).max(1.),
                inverse[2].hypot(inverse[3]).max(1.),
            ],
            opacity: opacity as f32 * (count - i as f32).min(1.),
        });
    }
    Ok(result)
}

impl Placement {
    // Compute a conservative transformed rectangle once per copy. A sparse
    // 100-copy radial pattern need not resample the entire canvas 100 times.
    fn bounds(&self, b: (usize, usize, usize, usize), w: usize, h: usize) -> [usize; 4] {
        let [a, bx, c, d] = self.forward;
        let [fx, fy] = self.footprint;
        let mut lo = [w as f64, h as f64];
        let mut hi = [0f64; 2];
        for x in [b.0 as f64 - fx, b.2 as f64 + fx] {
            for y in [b.1 as f64 - fy, b.3 as f64 + fy] {
                let (x, y) = (x - self.pivot[0], y - self.pivot[1]);
                let q = [
                    a * x + bx * y + self.origin[0],
                    c * x + d * y + self.origin[1],
                ];
                for k in 0..2 {
                    lo[k] = lo[k].min(q[k]);
                    hi[k] = hi[k].max(q[k]);
                }
            }
        }
        [
            lo[0].floor() as usize,
            lo[1].floor() as usize,
            (hi[0].ceil() as usize).min(w),
            (hi[1].ceil() as usize).min(h),
        ]
    }
}

pub(super) fn instances(src: &Frame, n: &GNode, t: f64) -> Result<Frame, String> {
    let (w, h) = (src.w, src.h);
    let edge = Edge::read(&n.params, "transparent");
    let encoded = crate::quality::encoded();
    let mode = composite::mode_id(str_param(&n.params, "mode", "normal"));
    let sam = Sampler { src, edge, encoded };
    let mut out = Frame::new(w, h);
    let Some(b) = crate::render::alpha_bbox(src) else {
        return Ok(out);
    };
    let copies: Vec<_> = placements(n, t, w, h)?
        .into_iter()
        .map(|p| {
            let bounds = if edge == Edge::Transparent {
                p.bounds(b, w, h)
            } else {
                [0, 0, w, h]
            };
            (p, bounds)
        })
        .collect();
    rows_mut(&mut out.d, 4 * w, |y, row| {
        for (p, [x0, y0, x1, y1]) in &copies {
            if y < *y0 || y >= *y1 || x0 >= x1 {
                continue;
            }
            let [a, b, c, d] = p.inverse;
            let dy = y as f64 - p.origin[1];
            let [fx, fy] = p.footprint;
            for x in *x0..*x1 {
                let dx = x as f64 - p.origin[0];
                let sx = p.pivot[0] + a * dx + b * dy;
                let sy = p.pivot[1] + c * dx + d * dy;
                let pixel = if edge == Edge::Transparent && (fx > 1.000001 || fy > 1.000001) {
                    crate::render::resample::rectangle(src, sx, sy, fx, fy, encoded)
                } else {
                    sam.at(sx, sy)
                };
                composite::over(
                    &mut row[4 * x..4 * x + 4],
                    &pixel,
                    pixel[3] * p.opacity,
                    mode,
                    encoded,
                );
            }
        }
    });
    crate::render::unpremultiply(&mut out);
    Ok(out)
}
