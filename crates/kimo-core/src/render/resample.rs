//! Filter straight RGBA as associated light. Reduction integrates the entire
//! footprint in source axes, including fractional edge texels. This is exact
//! box coverage for axis-aligned reductions. Full-quality rotated footprints
//! use the sibling rotated_area module.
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

// Axis-aligned area samplers (e.g. parallax, pans, zooms and their shutter
// samples). Precompute edge overlaps once per axis, then reuse a bounded set
// of decoded scanlines. Never regroup the reference filter's floating-point
// sums: horizontal weights * alpha, then vertical weights, then normalization.
#[derive(Clone, Copy, Debug)]
struct AxisTaps {
    first: usize,
    len: usize,
    weights: [f32; 4],
}

impl AxisTaps {
    fn new(center: f64, n: usize, width: f64) -> Option<Self> {
        if !center.is_finite() || !width.is_finite() || !(0.0..=3.0).contains(&width) || width == 0.0 {
            return None;
        }
        let lo = (center + 0.5 - width * 0.5).max(0.);
        let hi = (center + 0.5 + width * 0.5).min(n as f64);
        if lo >= hi {
            return Some(Self { first: 0, len: 0, weights: [0.; 4] });
        }
        let first = lo as usize;
        let len = hi.ceil() as usize - first;
        if len > 4 { return None; }
        let mut weights = [0.; 4];
        for (i, v) in weights.iter_mut().take(len).enumerate() {
            let s = first + i;
            *v = (hi.min((s + 1) as f64) - lo.max(s as f64)) as f32;
        }
        Some(Self { first, len, weights })
    }
}

#[inline]
fn area_taps(
    x: AxisTaps, y: AxisTaps, area: f32, encoded: bool,
    pixel: impl Fn(usize, usize) -> [f32; 4],
) -> [f32; 4] {
    let mut sum = [0.; 4];
    for j in 0..y.len {
        let mut row = [0.; 4];
        for i in 0..x.len {
            let p = pixel(x.first + i, y.first + j);
            let weight = x.weights[i] * p[3];
            if weight == 0. { continue; }
            for k in 0..3 { row[k] += weight * p[k]; }
            row[3] += weight;
        }
        for k in 0..4 { sum[k] += row[k] * y.weights[j]; }
    }
    if sum[3] <= 0. { return [0.; 4]; }
    for k in 0..3 { sum[k] = encode(sum[k] / sum[3], encoded); }
    sum[3] = (sum[3] / area).min(1.);
    sum
}

#[inline]
fn pixel(src: &Frame, x: usize, y: usize) -> [f32; 4] {
    let i = (y * src.w + x) * 4;
    [src.d[i], src.d[i + 1], src.d[i + 2], src.d[i + 3]]
}

fn spare_heap() -> usize {
    crate::guard::BUDGET.load(std::sync::atomic::Ordering::Relaxed)
        .saturating_sub(crate::guard::LIVE.load(std::sync::atomic::Ordering::Relaxed))
}

fn scanline_budget(bytes: usize, workers: usize, spare: usize) -> bool {
    bytes <= 2 * 1024 * 1024 && bytes.saturating_mul(workers).saturating_mul(2) <= spare
}

fn build_axis_plan(positions: &[f64], n: usize, width: f64) -> Option<Vec<AxisTaps>> {
    let mut taps = Vec::new();
    taps.try_reserve_exact(positions.len()).ok()?;
    for &position in positions {
        taps.push(AxisTaps::new(position, n, width)?);
    }
    Some(taps)
}

/// Apply the optimized filter to the requested inclusive output rect when each
/// footprint covers at most four texels per axis. For rotations, severe
/// reduction, or allocation pressure the caller keeps the original sampler.
/// Scratch per worker is four scanlines, not another full float image.
pub(super) fn axis_area(
    src: &Frame, dst: &mut Frame, rect: (usize, usize, usize, usize),
    xt: &[f64], yt: &[f64], width: f64, encoded: bool,
) -> bool {
    if std::env::var("KIMO_AXIS_AREA").ok().as_deref() == Some("off") || width > 3. {
        return false;
    }
    let (x0, y0, x1, y1) = rect;
    // Large atypically skinny canvases must not allocate axis plans larger
    // than their frame; preserve the scalar path beyond the supported table.
    if x1 - x0 >= 16384 || y1 - y0 >= 16384 { return false; }
    let plan_bytes = (x1 - x0 + 1 + y1 - y0 + 1) * std::mem::size_of::<AxisTaps>();
    if plan_bytes.saturating_mul(2) > spare_heap() { return false; }
    let xs = build_axis_plan(&xt[x0..=x1], src.w, width);
    let ys = build_axis_plan(&yt[y0..=y1], src.h, width);
    let (Some(xs), Some(ys)) = (xs, ys) else { return false; };
    let left = xs.iter().filter(|x| x.len > 0).map(|x| x.first).min().unwrap_or(0);
    let right = xs.iter().filter(|x| x.len > 0).map(|x| x.first + x.len).max().unwrap_or(left);
    let span = right - left;
    let rows = ys.len();
    let workers = crate::par::threads().min(rows / 8).max(1);
    let rows_per = rows.div_ceil(workers);
    let row_stride = dst.w * 4;
    let area = (width * width) as f32;
    let run = |stripe: usize, canvas: &mut [f32]| {
        // Decode straight RGB into a four-row ring, only when a new source
        // scanline enters the footprint. Keep original, unassociated alpha.
        let requested = span * 4;
        let mut cache = Vec::<[f32; 4]>::new();
        let can_cache = encoded && requested > 0 && {
            let bytes = requested * std::mem::size_of::<[f32; 4]>();
            scanline_budget(bytes, workers, spare_heap()) && cache.try_reserve_exact(requested).is_ok()
        };
        let mut ids = [usize::MAX; 4];
        if can_cache { cache.resize(requested, [0.; 4]); }
        for (row, output) in canvas.chunks_exact_mut(row_stride).enumerate() {
            if row % 8 == 0 { crate::guard::check(); }
            let y = ys[stripe * rows_per + row];
            if y.len == 0 { continue; }
            if can_cache {
                for j in 0..y.len {
                    let line = y.first + j;
                    let slot = line % 4;
                    if ids[slot] != line {
                        let start = (line * src.w + left) * 4;
                        let range = &src.d[start..start + span * 4];
                        for (d, p) in cache[slot * span..(slot + 1) * span].iter_mut().zip(range.chunks_exact(4)) {
                            *d = [decode(p[0], true), decode(p[1], true), decode(p[2], true), p[3]];
                        }
                        ids[slot] = line;
                    }
                }
                for (i, &x) in xs.iter().enumerate() {
                    let result = area_taps(x, y, area, encoded,
                        |sx, sy| cache[(sy % 4) * span + sx - left]);
                    let k = (x0 + i) * 4;
                    output[k..k + 4].copy_from_slice(&result);
                }
            } else {
                for (i, &x) in xs.iter().enumerate() {
                    let result = area_taps(x, y, area, encoded, |sx, sy| {
                        let p = pixel(src, sx, sy);
                        [decode(p[0], encoded), decode(p[1], encoded), decode(p[2], encoded), p[3]]
                    });
                    let k = (x0 + i) * 4;
                    output[k..k + 4].copy_from_slice(&result);
                }
            }
        }
    };
    let out = &mut dst.d[y0 * row_stride..(y1 + 1) * row_stride];
    if workers == 1 {
        run(0, out);
    } else {
        std::thread::scope(|scope| {
            for (stripe, buf) in out.chunks_mut(rows_per * row_stride).enumerate() {
                let run = &run;
                crate::guard::scope_spawn(scope, move || run(stripe, buf));
            }
        });
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn axis_area_matches_scalar_with_alpha_hdr_edges_and_motion() {
        let (w, h) = (43, 31);
        let mut src = Frame::new(w, h);
        let mut seed = 17_u32;
        for p in src.d.chunks_exact_mut(4) {
            for c in &mut p[..3] {
                seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                *c = (seed >> 8) as f32 / 16777215.0 * 2.2 - 0.4;
            }
            p[3] = match seed % 5 { 0 => 0., 1 => 1., _ => ((seed >> 16) as f32) / 65535. };
        }
        for encoded in [true, false] {
            for width in [1., 1.00000003, 1.4, 2., 2.75, 3.] {
                for offset in [-1.2, -0.5, 0.0, 0.37, 0.999999, 1.75] {
                    // Bounded destination rect with coordinates outside the
                    // source and fractional pixel overlaps at every border.
                    let x_coords: Vec<_> = (0..w).map(|i| (i as f64 - w as f64 / 2.0) * width + w as f64 / 2.0 + offset).collect();
                    let y_coords: Vec<_> = (0..h).map(|i| (i as f64 - h as f64 / 2.0) * width + h as f64 / 2.0 - offset).collect();
                    let mut dst = Frame::new(w, h);
                    assert!(axis_area(&src, &mut dst, (0, 0, w - 1, h - 1), &x_coords, &y_coords, width, encoded));
                    for (y, &sy) in y_coords.iter().enumerate() {
                        for (x, &sx) in x_coords.iter().enumerate() {
                            let expected = area(&src, sx, sy, width, encoded);
                            let got = pixel(&dst, x, y);
                            assert_eq!(expected.map(f32::to_bits), got.map(f32::to_bits), "encoded={encoded} width={width} ({sx}, {sy})");
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn scanline_budget_bounds_scratch() {
        let bytes = 4 * 3840 * std::mem::size_of::<[f32; 4]>();
        assert_eq!(bytes, 245_760);
        assert!(scanline_budget(bytes, 4, 8 << 20));
        assert!(!scanline_budget(bytes, 4, 1 << 20));
        assert!(!scanline_budget(3 << 20, 1, usize::MAX));
    }

    #[test]
    fn axis_render_observes_cancellation() {
        // Allocate first so the expected failure comes from the row loop.
        let src = Frame::new(32, 16);
        let mut dst = Frame::new(32, 16);
        let xs: Vec<_> = (0..32).map(|i| i as f64).collect();
        let ys: Vec<_> = (0..16).map(|i| i as f64).collect();
        let token = crate::guard::new_token();
        token.store(true, std::sync::atomic::Ordering::Relaxed);
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            crate::guard::with_token(&token, || {
                axis_area(&src, &mut dst, (0, 0, 31, 15), &xs, &ys, 1., true)
            })
        }));
        assert!(result.is_err());
    }

    #[test]
    fn axis_plan_declines_wide_reductions_and_nonfinite_coordinates() {
        for (center,width) in [(0., 3.01), (0., 0.), (f64::INFINITY, 1.), (0., f64::NAN)] {
            assert!(AxisTaps::new(center, 10, width).is_none());
        }
    }
}
