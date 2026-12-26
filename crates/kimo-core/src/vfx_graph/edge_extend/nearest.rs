//! Exact nearest-source transform on a pixel-center grid, with deterministic
//! ties (lowest x, then lowest y). Linear work in the pixel count, independent
//! of radius. No weight pyramid, iterative flooding, or per-donor pixel list.
const NO_ROW: u32 = u32::MAX;

pub(super) fn visit(
    w: usize,
    h: usize,
    radius: f64,
    mut donor: impl FnMut(usize) -> bool,
    mut receive: impl FnMut(usize, usize),
) -> Result<(), String> {
    if w == 0 || h == 0 || radius == 0.0 {
        return Ok(());
    }
    // For these bounds, both squared components and their sum fit i64.
    if w > i32::MAX as usize || h > i32::MAX as usize {
        return Err("edge_extend: frame axes exceed distance transform bounds".into());
    }
    let n = w.checked_mul(h).ok_or("edge_extend: frame size overflow")?;
    let mut seed_y = Vec::new();
    seed_y
        .try_reserve_exact(n)
        .map_err(|e| format!("edge_extend: nearest-row scratch: {e}"))?;
    let mut count = 0;
    // In-column candidates above (including self). Cache-friendly row sweeps.
    for y in 0..h {
        for x in 0..w {
            let i = y * w + x;
            let row = if donor(i) {
                count += 1;
                y as u32
            } else if y != 0 {
                seed_y[i - w]
            } else {
                NO_ROW
            };
            seed_y.push(row);
        }
    }
    if count == 0 || count == n {
        return Ok(());
    }
    // Consider the nearest candidate below. Keep the smaller row on ties.
    for y in (0..h - 1).rev() {
        for x in 0..w {
            let i = y * w + x;
            let here = seed_y[i];
            let below = seed_y[i + w];
            if below != NO_ROW
                && (here == NO_ROW || below.abs_diff(y as u32) < here.abs_diff(y as u32))
            {
                seed_y[i] = below;
            }
        }
    }
    let r2 = radius * radius;
    // Lower envelope of equal-curvature parabolas d_x(q) = (q-x)^2 + dy^2.
    // First integer sample where the right donor wins STRICTLY, so ties pick
    // the smaller donor column. Reuse per-row buffers; no 2nd full-size map.
    let mut hull = Vec::<(usize, i64)>::new();
    hull.try_reserve_exact(w)
        .map_err(|e| format!("edge_extend: row-envelope scratch: {e}"))?;
    for y in 0..h {
        let base = y * w;
        let cost = |x: usize| (seed_y[base + x] as i64 - y as i64).pow(2);
        hull.clear();
        for q in 0..w {
            if seed_y[base + q] == NO_ROW || cost(q) as f64 > r2 {
                continue;
            }
            let qq = q as i64;
            let b = qq * qq + cost(q);
            let mut start = 0;
            while let Some(&(i, previous_start)) = hull.last() {
                let ii = i as i64;
                let first = (b - (ii * ii + cost(i))).div_euclid(2 * (qq - ii)) + 1;
                if first > previous_start {
                    start = first;
                    break;
                }
                hull.pop();
            }
            // If it first wins outside the picture, this candidate can be
            // ignored for this row (the next candidate compares to the hull).
            if start < w as i64 {
                hull.push((q, start));
            }
        }
        if hull.is_empty() {
            continue;
        }
        let mut k = 0;
        for x in 0..w {
            if k + 1 < hull.len() && hull[k + 1].1 <= x as i64 {
                k += 1;
            }
            let sx = hull[k].0;
            let d2 = (x as i64 - sx as i64).pow(2) + cost(sx);
            if d2 != 0 && (d2 as f64) <= r2 {
                receive(base + x, seed_y[base + sx] as usize * w + sx);
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn transform_matches_independent_brute_force_including_ties_and_fractional_radii() {
        for h in 1..=8usize {
            for w in 1..=9usize {
                for seed in 0..16u32 {
                    let mut state = seed;
                    let donors: Vec<_> = (0..w * h)
                        .map(|_| {
                            state = state.wrapping_mul(1664525).wrapping_add(1013904223);
                            state >> 29 == 0
                        })
                        .collect();
                    for radius in [0., 1., 1.42, 2.8, 8., 36.] {
                        let mut matches = vec![None; w * h];
                        visit(w, h, radius, |i| donors[i], |i, s| matches[i] = Some(s)).unwrap();
                        for i in 0..w * h {
                            let want = if donors[i] {
                                None
                            } else {
                                (0..w * h)
                                    .filter(|&s| donors[s])
                                    .map(|s| {
                                        let d2 = (s % w).abs_diff(i % w).pow(2)
                                            + (s / w).abs_diff(i / w).pow(2);
                                        (d2, s % w, s / w, s)
                                    })
                                    .filter(|v| v.0 as f64 <= radius * radius)
                                    .min()
                                    .map(|v| v.3)
                            };
                            assert_eq!(
                                matches[i], want,
                                "{w}x{h}, seed {seed}, radius {radius}, pixel {i}"
                            );
                        }
                    }
                }
            }
        }
    }
}
