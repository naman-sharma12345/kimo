//! Clamp-to-edge separable convolution. Walk contiguous channels for each
//! tap, so the compiler can vectorize across pixels without reassociating
//! the sums. No SIMD requirements, extra frame copies or padded rows.

#[inline]
fn accumulate(dst: &mut [f32], src: &[f32], weight: f32) {
    for (d, s) in dst.iter_mut().zip(src) {
        *d += *s * weight;
    }
}

#[inline]
fn edge<const C: usize>(dst: &mut [f32], pixel: &[f32], weight: f32) {
    for d in dst.chunks_exact_mut(C) {
        for c in 0..C {
            d[c] += pixel[c] * weight;
        }
    }
}

pub(super) fn row<const C: usize>(
    src: &[f32],
    dst: &mut [f32],
    y: usize,
    weights: &[f32],
    horizontal: bool,
) {
    let stride = dst.len();
    let radius = weights.len() / 2;
    dst.fill(0.0);
    if horizontal {
        let line = &src[y * stride..][..stride];
        for (i, &weight) in weights.iter().enumerate() {
            let shift = i.abs_diff(radius).min(stride / C) * C;
            if i < radius {
                let (left, body) = dst.split_at_mut(shift);
                edge::<C>(left, &line[..C], weight);
                accumulate(body, &line[..stride - shift], weight);
            } else {
                let (body, right) = dst.split_at_mut(stride - shift);
                accumulate(body, &line[shift..], weight);
                edge::<C>(right, &line[stride - C..], weight);
            }
        }
    } else {
        let last = src.len() / stride - 1;
        for (i, &weight) in weights.iter().enumerate() {
            let sy = (y + i).saturating_sub(radius).min(last);
            accumulate(dst, &src[sy * stride..][..stride], weight);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::row;

    // Independent per-pixel oracle using the original order of operations.
    fn reference<const C: usize>(
        src: &[f32],
        dst: &mut [f32],
        y: usize,
        weights: &[f32],
        horizontal: bool,
    ) {
        let (w, h) = (dst.len() / C, src.len() / dst.len());
        for x in 0..w {
            let mut sum = [0.0; C];
            for (i, weight) in weights.iter().enumerate() {
                let shift =
                    |x: usize, n: usize| (x + i).saturating_sub(weights.len() / 2).min(n - 1);
                let (sx, sy) = if horizontal {
                    (shift(x, w), y)
                } else {
                    (x, shift(y, h))
                };
                for c in 0..C {
                    sum[c] += src[(sy * w + sx) * C + c] * weight;
                }
            }
            dst[x * C..][..C].copy_from_slice(&sum);
        }
    }

    fn check<const C: usize>(w: usize, h: usize, radius: usize) {
        let src: Vec<_> = (0..w * h * C)
            .map(|i| ((i * 53 % 157) as f32 - 49.) / 17.)
            .collect();
        let taps: Vec<_> = (0..=radius * 2).map(|i| (i + 1) as f32 / 173.).collect();
        let mut out = vec![f32::NAN; w * C];
        let mut expected = out.clone();
        for y in 0..h {
            for axis in [true, false] {
                reference::<C>(&src, &mut expected, y, &taps, axis);
                row::<C>(&src, &mut out, y, &taps, axis);
                assert!(out
                    .iter()
                    .zip(&expected)
                    .all(|(a, b)| a.to_bits() == b.to_bits()));
            }
        }
    }

    #[test]
    fn exact_rgb_and_rgba_including_wide_kernels_and_signed_hdr() {
        for (w, h) in [(1, 1), (1, 31), (7, 1), (11, 13), (321, 5)] {
            for r in [0, 1, 4, 17, 39] {
                check::<3>(w, h, r);
                check::<4>(w, h, r);
            }
        }
    }

    #[test]
    #[ignore = "opt-in optimized single-thread kernel benchmark"]
    fn measure_rgb() {
        use std::{hint::black_box, time::Instant};
        for (w, h) in [(1920, 1080), (3840, 2160)] {
            let src: Vec<_> = (0..w * h * 3).map(|i| (i % 251) as f32 / 250.).collect();
            let taps: Vec<_> = (-13..=13)
                .map(|i| (-(i * i) as f32 / 32.).exp() / 10.)
                .collect();
            let mut tmp = vec![0.; src.len()];
            let mut dst = tmp.clone();
            let mut run = |kernel: fn(&[f32], &mut [f32], usize, &[f32], bool)| {
                let start = Instant::now();
                for (y, d) in tmp.chunks_exact_mut(w * 3).enumerate() {
                    kernel(&src, d, y, &taps, true);
                }
                for (y, d) in dst.chunks_exact_mut(w * 3).enumerate() {
                    kernel(&tmp, d, y, &taps, false);
                }
                black_box(&dst);
                start.elapsed()
            };
            run(row::<3>);
            run(reference::<3>);
            let mut times = [Vec::new(), Vec::new()];
            for i in 0..5 {
                for j in [i % 2, 1 - i % 2] {
                    times[j].push(run(if j == 0 { reference::<3> } else { row::<3> }));
                }
            }
            let [old, new] = times.map(|mut ts| {
                ts.sort();
                ts[2].as_secs_f64() * 1000.
            });
            println!(
                "{w}x{h}, 27 taps, RGB: {old:.2} ms -> {new:.2} ms ({:.2}x)",
                old / new
            );
        }
    }
}
