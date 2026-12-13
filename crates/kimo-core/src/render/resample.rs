//! Filter straight RGBA as associated light. Reduction integrates the entire
//! footprint in source axes, including fractional edge texels. This is exact
//! box coverage for axis-aligned reductions and an approximation for rotation.
//! Work scales with the covered input area, even for tiny thumbnails.
use super::{
    composite::{decode, encode},
    Frame,
};

#[inline]
pub(super) fn area(src: &Frame, sx: f64, sy: f64, width: f64, encoded: bool) -> [f32; 4] {
    rectangle(src, sx, sy, width, width, encoded)
}

#[inline]
pub(crate) fn rectangle(src: &Frame, sx: f64, sy: f64, width: f64, height: f64, encoded: bool) -> [f32; 4] {
    let edge = |s: f64, n: usize, width: f64| {
        let lo = (s + 0.5 - width * 0.5).max(0.);
        let hi = (s + 0.5 + width * 0.5).min(n as f64);
        (lo, hi, lo as usize..hi.ceil() as usize)
    };
    let (left, right, xs) = edge(sx, src.w, width);
    let (top, bottom, ys) = edge(sy, src.h, height);
    if left >= right || top >= bottom {
        return [0.; 4];
    }
    let mut sum = [0.; 4];
    for y in ys {
        let dy = bottom.min((y + 1) as f64) - top.max(y as f64);
        let mut row = [0.; 4];
        for x in xs.clone() {
            let i = (y * src.w + x) * 4;
            let p = &src.d[i..i + 4];
            let dx = right.min((x + 1) as f64) - left.max(x as f64);
            let weight = dx as f32 * p[3];
            if weight == 0. {
                continue;
            }
            for j in 0..3 {
                row[j] += weight * decode(p[j], encoded);
            }
            row[3] += weight;
        }
        for j in 0..4 {
            sum[j] += row[j] * dy as f32;
        }
    }
    if sum[3] <= 0. {
        return [0.; 4];
    }
    for j in 0..3 {
        sum[j] = encode(sum[j] / sum[3], encoded);
    }
    sum[3] = (sum[3] / (width * height) as f32).min(1.);
    sum
}

/// A sharp cubic interior needs fractional coverage at the four outer edges
/// too. Otherwise a subpixel pan makes the first and last columns pop on/off.
#[inline]
pub(super) fn edge_alpha(s: f64, n: usize, scale: f64) -> f32 {
    let distance = (s + 0.5).min(n as f64 - 0.5 - s);
    (0.5 + distance * scale).clamp(0., 1.) as f32
}
