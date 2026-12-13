//! Source-over in a single pass. The canvas stores associated RGB in its
//! storage space. Transfer curves only ever operate on *straight* colour.
use super::{linear_to_srgb, srgb_to_linear, w3c_blend, Frame, BLEND_MODES};

pub(crate) fn mode_id(name: &str) -> usize {
    BLEND_MODES.iter().position(|&m| m == name).unwrap_or(0)
}

#[inline]
pub(crate) fn decode(v: f32, encoded: bool) -> f32 {
    if !encoded {
        v
    } else if (0.0..=1.0).contains(&v) {
        srgb_to_linear(v)
    } else {
        crate::quality::to_linear(v)
    }
}

#[inline]
pub(crate) fn encode(v: f32, encoded: bool) -> f32 {
    if !encoded {
        v
    } else if (0.0..=1.0).contains(&v) {
        linear_to_srgb(v)
    } else {
        crate::quality::to_srgb(v)
    }
}

#[inline]
pub(crate) fn over(d: &mut [f32], s: &[f32], alpha: f32, mode: usize, encoded: bool) {
    let a = alpha.clamp(0., 1.);
    if a == 0. {
        return;
    }
    let b = d[3];
    if b == 0. || (mode == 0 && a == 1.) {
        for j in 0..3 {
            d[j] = s[j] * a;
        }
        d[3] = a;
        return;
    }
    let coverage = b + a * (1. - b);
    if mode == 0 && !encoded {
        for j in 0..3 {
            d[j] = d[j] * (1. - a) + s[j] * a;
        }
        d[3] = coverage;
        return;
    }
    let bg: [f32; 3] = std::array::from_fn(|j| decode(d[j] / b, encoded));
    let fg: [f32; 3] = std::array::from_fn(|j| decode(s[j], encoded));
    let blend = match mode {
        0 => fg,
        1 => std::array::from_fn(|j| bg[j] + fg[j]),
        2 => std::array::from_fn(|j| bg[j] * fg[j]),
        3 => std::array::from_fn(|j| 1. - (1. - bg[j]) * (1. - fg[j])),
        4 => std::array::from_fn(|j| {
            if bg[j] < 0.5 {
                2. * bg[j] * fg[j]
            } else {
                1. - 2. * (1. - bg[j]) * (1. - fg[j])
            }
        }),
        _ => w3c_blend(
            mode,
            bg.map(|v| v.clamp(0., 1.)),
            fg.map(|v| v.clamp(0., 1.)),
        ),
    };
    for j in 0..3 {
        // Only the intersection of source and backdrop receives the blend function.
        let rgb = bg[j] * (b * (1. - a)) + a * ((1. - b) * fg[j] + b * blend[j]);
        d[j] = if encoded {
            encode(rgb / coverage, true) * coverage
        } else {
            rgb
        };
    }
    d[3] = coverage;
}

/// Interpolate straight RGBA, weighting colour by visible coverage.
#[inline]
pub(crate) fn mix(dst: &mut [f32], from: &[f32], k: f32, encoded: bool) {
    if k >= 1. {
        return;
    }
    if k <= 0. {
        dst.copy_from_slice(from);
        return;
    }
    let a = from[3] * (1. - k);
    let b = dst[3] * k;
    let alpha = a + b;
    for j in 0..3 {
        dst[j] = if alpha > 0. {
            encode(
                (decode(from[j], encoded) * a + decode(dst[j], encoded) * b) / alpha,
                encoded,
            )
        } else {
            0.
        };
    }
    dst[3] = alpha;
}

pub(super) fn region(
    dst: &mut Frame,
    src: &Frame,
    opacity: f32,
    mode: &str,
    mask: Option<&dyn Fn(usize, usize) -> f32>,
    region: Option<(usize, usize, usize, usize)>,
    encoded: bool,
) {
    let (w, h) = (dst.w, dst.h);
    if w == 0 || h == 0 || opacity <= 0. {
        return;
    }
    let (x0, y0, x1, y1) = region.unwrap_or((0, 0, w - 1, h - 1));
    let right = (x1 + 1).min(w);
    let bottom = (y1 + 1).min(h);
    if x0 >= right || y0 >= bottom {
        return;
    }
    let mode = mode_id(mode);
    let rows = &mut dst.d[y0 * w * 4..bottom * w * 4];
    // Transition masks can capture non-Sync state. Evaluate each exactly once.
    if let Some(mask) = mask {
        for (dy, row) in rows.chunks_exact_mut(w * 4).enumerate() {
            let y = y0 + dy;
            for x in x0..right {
                let i = (y * w + x) * 4;
                let s = &src.d[i..i + 4];
                if s[3] > 0. {
                    over(
                        &mut row[x * 4..x * 4 + 4],
                        s,
                        s[3] * opacity * mask(x, y),
                        mode,
                        encoded,
                    );
                }
            }
        }
    } else {
        let draw = |dy: usize, row: &mut [f32]| {
            let start = (y0 + dy) * w * 4;
            let src = &src.d[start + x0 * 4..start + right * 4];
            for (d, s) in row[x0 * 4..right * 4]
                .chunks_exact_mut(4)
                .zip(src.chunks_exact(4))
            {
                if s[3] > 0. {
                    over(d, s, s[3] * opacity, mode, encoded);
                }
            }
        };
        if (right - x0) * (bottom - y0) < 131072 || (!encoded && mode == 0) {
            for (y, row) in rows.chunks_exact_mut(w * 4).enumerate() {
                draw(y, row);
            }
        } else {
            crate::par::rows_mut(rows, w * 4, draw);
        }
    }
}
