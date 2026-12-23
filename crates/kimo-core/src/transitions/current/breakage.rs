//! Two fracture patterns share a textured, depth-sorted polygon renderer.
//! Geometry is derived only from the seed and canvas. A seek never needs a
//! previous frame, and the moving pieces carry the live outgoing footage.
use super::{bell, hash, sample, sstep, Frame, TAU};
type Point = (f32, f32);

fn sites(w: f32, h: f32, n: f32, seed: u32, glass: bool, impact: Point) -> Vec<Point> {
    let mut sites = Vec::new();
    if glass {
        // Unequal concentric rows split long radial splinters into small
        // chips at the point of impact and wide plates at the perimeter.
        sites.push(impact);
        let rays = (n * 2.1).round().clamp(9., 52.) as i32;
        let mut radius = 0.019 * w.min(h);
        let mut ring = 0;
        while radius < w.hypot(h) && ring < 24 {
            for j in 0..rays {
                let a = TAU
                    * (j as f32 + 0.55 * hash(j, 0, seed) + 0.32 * hash(j, ring, seed ^ 54))
                    / rays as f32;
                let r = radius * (0.84 + 0.32 * hash(j, ring, seed ^ 5));
                let (x, y) = (impact.0 + r * a.cos(), impact.1 + r * a.sin());
                if x >= 0. && x < w && y >= 0. && y < h {
                    sites.push((x, y));
                }
            }
            ring += 1;
            radius *= 1.55 + 0.24 * hash(ring, 1, seed);
        }
    } else {
        let pitch = (w / n).max(3.).max((w * h / 12000.).sqrt());
        for j in 0..(h / pitch).ceil() as i32 {
            for i in 0..(w / pitch).ceil() as i32 {
                let x = (i as f32 + 0.09 + 0.82 * hash(i, j, seed)) * pitch;
                let y = (j as f32 + 0.09 + 0.82 * hash(i, j, seed ^ 37)) * pitch;
                sites.push((x.min(w), y.min(h)));
            }
        }
    }
    sites
}

pub(super) fn compose(
    a: &Frame,
    b: &Frame,
    k: f32,
    n: f32,
    seed: u32,
    it: f32,
    glass: bool,
) -> Frame {
    let (w, h) = (a.w as f32, a.h as f32);
    let mut out = super::copy(b);
    if w == 0. || h == 0. {
        return out;
    }
    let origin = (
        w * (0.34 + 0.32 * hash(5, 6, seed)),
        h * (0.34 + 0.32 * hash(7, 8, seed)),
    );
    let max_r = origin.0.max(w - origin.0).hypot(origin.1.max(h - origin.1));
    let points = sites(w, h, n, seed, glass, origin);
    let polygons = crate::fracture::voronoi(&points, (0., 0., w, h));
    let mut pieces = Vec::new();
    for (i, &(x, y)) in points.iter().enumerate() {
        let rand = |j| hash(i as i32, j, seed ^ 0x3948);
        let distance = (x - origin.0).hypot(y - origin.1) / max_r;
        let release = if glass {
            0.11 + 0.29 * distance + 0.075 * rand(1)
        } else {
            0.05 + 0.36 * (0.65 * x / w + 0.35 * y / h) + 0.14 * rand(1)
        };
        let t = ((k - release) / (1. - release)).clamp(0., 1.);
        let z = (rand(2) - 0.24) * t * if glass { 0.94 } else { 0.48 };
        pieces.push((z, i, t, release));
    }
    pieces.sort_by(|a, b| a.0.total_cmp(&b.0));
    for (z, i, t, release) in pieces {
        let poly = &polygons[i];
        if poly.len() < 3 {
            continue;
        }
        let rand = |j| hash(i as i32, j, seed ^ 0x3948);
        let fade = 1. - sstep((t - 0.52 - 0.14 * rand(3)) / 0.33);
        if fade <= 0. {
            continue;
        }
        let (x, y) = points[i];
        let axis = (y - origin.1).atan2(x - origin.0) + (rand(4) - 0.5) * 0.45;
        let travel = max_r * (0.3 + rand(5) * 0.95) * t * (0.86 + 0.14 * t) * (0.75 + 0.25 * it);
        let (cx, cy) = if glass {
            (
                x + travel * axis.cos(),
                y + travel * axis.sin() + h * t * t * 0.78,
            )
        } else {
            (
                x + (rand(5) - 0.3) * w * t * 0.39,
                y + h * t * (1.58 * t - 0.26 * rand(6)),
            )
        };
        // Rotate around an in-plane hinge, roll, then project at the
        // fragment's centre depth. Invert that transform once per piece.
        let hinge = if glass {
            axis + 0.9 * rand(7)
        } else {
            rand(7) * TAU
        };
        let tilt = t * (1.9 + 5.2 * rand(8)) * (if rand(9) < 0.5 { -1. } else { 1. });
        let roll = t * (rand(10) - 0.5) * 5.;
        let (sn, cs) = hinge.sin_cos();
        let (sr, cr) = (hinge + roll).sin_cos();
        let (slope, face) = tilt.sin_cos();
        let scale = 1. / (1. - z);
        if face.abs() * scale < 0.003 {
            continue;
        }
        let project = |(px, py): Point| {
            let (dx, dy) = (px - x, py - y);
            let u = scale * (cs * dx + sn * dy);
            let v = scale * face * (cs * dy - sn * dx);
            (cx + cr * u - sr * v, cy + sr * u + cr * v)
        };
        let mut bounds = [w, h, 0., 0.];
        let mut edges = Vec::with_capacity(poly.len());
        for j in 0..poly.len() {
            let p = project(poly[j].0);
            let q = project(poly[(j + 1) % poly.len()].0);
            bounds = [
                bounds[0].min(p.0),
                bounds[1].min(p.1),
                bounds[2].max(p.0),
                bounds[3].max(p.1),
            ];
            let (dx, dy) = (q.0 - p.0, q.1 - p.1);
            let len = dx.hypot(dy);
            if len < 0.0001 {
                continue;
            }
            let nx = -dy / len * face.signum();
            let ny = dx / len * face.signum();
            edges.push((nx, ny, -nx * p.0 - ny * p.1, poly[j].1 != usize::MAX));
        }
        if edges.len() < 3 {
            continue;
        }
        let open = sstep(t * 20.);
        let crack = if glass {
            sstep((k - 0.02 - 0.13 * (x - origin.0).hypot(y - origin.1) / max_r) * 26.)
        } else {
            sstep((k - release + 0.075) * 15.)
        };
        let width = (h / 720.).clamp(0.65, 3.5);
        let offset = if glass {
            width * it * (crack * 0.65 + 3. * slope)
        } else {
            0.
        };
        let reflection = bell((slope * cr + 0.42 * slope * sr - 0.58) / 0.18);
        let gain = 1. - open * (0.12 + 0.42 * (1. - face.abs()));
        for j in (bounds[1] - 1.) as usize..((bounds[3] + 1.) as usize).min(a.h) {
            for l in (bounds[0] - 1.) as usize..((bounds[2] + 1.) as usize).min(a.w) {
                let (px, py) = (l as f32 + 0.5, j as f32 + 0.5);
                let mut d = f32::MAX;
                let mut light = 0.;
                for &(nx, ny, c, inside) in &edges {
                    let dist = px * nx + py * ny + c;
                    if dist < d {
                        d = dist;
                        light = if inside || t > 0. {
                            0.5 + 0.35 * (nx + ny)
                        } else {
                            0.
                        };
                        if d < -0.5 {
                            break;
                        }
                    }
                }
                if d < -0.5 || (d < 0. && t == 0.) {
                    continue;
                }
                let cov = fade * if t == 0. { 1. } else { (d + 0.5).clamp(0., 1.) };
                let u = ((px - cx) * cr + (py - cy) * sr) / scale;
                let v = ((py - cy) * cr - (px - cx) * sr) / (scale * face);
                let mut tex = sample(
                    a,
                    x + cs * u - sn * v + offset * sr,
                    y + sn * u + cs * v - offset * cr,
                );
                let rim = crack * (1. - sstep(d / (width * 1.6)));
                let glint = it
                    * (rim * light * (0.38 + reflection)
                        + open * reflection * if glass { 0.36 } else { 0.12 });
                let dst = &mut out.d[(j * a.w + l) * 4..][..4];
                for c in 0..3 {
                    tex[c] =
                        tex[c] * gain * (1. - 0.36 * rim) + tex[3] * glint * [0.69, 0.88, 1.][c];
                }
                for c in 0..4 {
                    dst[c] += (tex[c] - dst[c]) * cov;
                }
            }
        }
    }
    out
}
