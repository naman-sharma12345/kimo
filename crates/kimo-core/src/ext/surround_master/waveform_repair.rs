//! Sample-addressed manual de-click / short-gap waveform interpolation.
//! Fit a real stable Burg AR predictor jointly on separate clean before/
//! after contexts (never fit through damage), then solve a banded two-sided
//! prediction-error least-squares problem for the missing samples. Outside
//! the explicitly marked samples and selected speakers, PCM is untouched.
use crate::audio::surround_graph::WaveformRepair;
type Frame = [f32; 6];

/// Burg lattice reflection coefficients estimated across distinct contexts.
/// Their forward/backward errors are never joined at the damaged interval.
fn burg(left: &[f64], right: &[f64], order: usize) -> Vec<f64> {
    let mut f = [left[1..].to_vec(), right[1..].to_vec()];
    let mut b = [
        left[..left.len() - 1].to_vec(),
        right[..right.len() - 1].to_vec(),
    ];
    let mut a = vec![1.0];
    let mut base_energy = 0.;
    for m in 0..order {
        crate::guard::check();
        let mut dot = 0.;
        let mut energy = 0.;
        for side in 0..2 {
            for (u, v) in f[side][m..].iter().zip(&b[side]) {
                dot += u * v;
                energy += u * u + v * v;
            }
        }
        if m == 0 {
            base_energy = energy;
        }
        // Stop once the residual is effectively numerical noise; fitting
        // further reflections there is ill-conditioned and adds no evidence.
        if !energy.is_finite() || energy <= base_energy * 1e-15 || energy <= 1e-30 {
            break;
        }
        let k = (-2. * dot / energy).clamp(-1. + 1e-8, 1. - 1e-8);
        let mut next = vec![0.; a.len() + 1];
        next[0] = 1.;
        next[a.len()] = k;
        for j in 1..a.len() {
            next[j] = a[j] + k * a[a.len() - j];
        }
        // Stable reflection coefficients can still form extremely
        // ill-conditioned high-order polynomials. Retain the last stable,
        // bounded model rather than fitting huge cancellation coefficients.
        if next.iter().map(|v| v.abs()).sum::<f64>() > 65536. {
            break;
        }
        a = next;
        for side in 0..2 {
            for (u, v) in f[side][m..].iter_mut().zip(&mut b[side]) {
                let (x, y) = (*u, *v);
                *u = x + k * y;
                *v = y + k * x;
            }
        }
    }
    a
}

/// Solve a symmetric positive-definite banded system in place. Storage
/// row i, offset d represents (i,i-d); no dense duration-sized matrix.
fn cholesky(h: &mut [f64], rhs: &mut [f64], p: usize) -> Result<(), String> {
    let stride = p + 1;
    let n = rhs.len();
    for i in 0..n {
        crate::guard::check();
        for j in i.saturating_sub(p)..=i {
            let mut v = h[i * stride + i - j];
            for k in i.saturating_sub(p)..j {
                v -= h[i * stride + i - k] * h[j * stride + j - k];
            }
            h[i * stride + i - j] = if i == j {
                if !v.is_finite() || v <= 0. {
                    return Err("waveform_repair prediction is ill-conditioned; use a lower order or shorter interval".into());
                }
                v.sqrt()
            } else {
                v / h[j * stride]
            };
        }
    }
    for i in 0..n {
        let mut v = rhs[i];
        for j in i.saturating_sub(p)..i {
            v -= h[i * stride + i - j] * rhs[j];
        }
        rhs[i] = v / h[i * stride];
    }
    for i in (0..n).rev() {
        let mut v = rhs[i];
        for j in i + 1..(i + p + 1).min(n) {
            v -= h[j * stride + j - i] * rhs[j];
        }
        rhs[i] = v / h[i * stride];
    }
    Ok(())
}

/// Stable one-sided trajectories supply a phase-aware regularization prior;
/// the final solution still honors both fixed contexts simultaneously.
fn extrapolate(a: &[f64], known: &[f64], gap: usize) -> Result<Vec<f64>, String> {
    let p = a.len() - 1;
    let mut history = known[known.len() - p..].to_vec();
    history.reserve(gap);
    for _ in 0..gap {
        crate::guard::check();
        let x = -(1..=p)
            .map(|j| a[j] * history[history.len() - j])
            .sum::<f64>();
        if !x.is_finite() || x.abs() > 32. {
            return Err("waveform_repair prediction exceeds context support; use a shorter interval or lower order".into());
        }
        history.push(x);
    }
    Ok(history.split_off(p))
}

/// Condition on the neighboring samples without treating damaged values as
/// observations. Unit normalization preserves scaling and sign of coherent
/// speaker pairs; no cross-channel leakage, amplitude normalization of the
/// final signal, or artificial limiter.
fn bridge(left: &[f64], right: &[f64], gap: usize, order: usize) -> Result<Vec<f64>, String> {
    let scale = left.iter().chain(right).fold(0.0f64, |m, v| m.max(v.abs()));
    if scale == 0. {
        return Ok(vec![0.; gap]);
    }
    let mean = left.iter().chain(right).map(|x| x / scale).sum::<f64>()
        / (left.len() + right.len()) as f64;
    let l: Vec<_> = left.iter().map(|x| x / scale - mean).collect();
    let r: Vec<_> = right.iter().map(|x| x / scale - mean).collect();
    let prior: Vec<_> = (0..gap)
        .map(|i| {
            let t = (i + 1) as f64 / (gap + 1) as f64;
            l[l.len() - 1] * (1. - t) + r[0] * t
        })
        .collect();
    let a = burg(&l, &r, order);
    let p = a.len() - 1;
    if p == 0 {
        return Ok(prior.into_iter().map(|x| (x + mean) * scale).collect());
    }
    // A straight-line prior destroys the weakly constrained coherent
    // low-frequency modes of a long gap. Blend independent stable
    // forward and backward trajectories, then solve the actual joint
    // residual equations, not the prior alone.
    let forward = extrapolate(&a, &l, gap)?;
    let reversed = r.iter().rev().copied().collect::<Vec<_>>();
    let backward = extrapolate(&a, &reversed, gap)?;
    let prior: Vec<_> = (0..gap)
        .map(|i| {
            let t = (i + 1) as f64 / (gap + 1) as f64;
            let u = t * t * (3. - 2. * t);
            (1. - u) * forward[i] + u * backward[gap - 1 - i]
        })
        .collect();
    let stride = p + 1;
    let mut h = vec![0.; gap * stride];
    let mut rhs = vec![0.; gap];
    let mut terms = Vec::with_capacity(stride);
    // Include every forward and time-reversed residual touching the gap.
    // The surrounding samples are fixed, and only gap samples are unknown.
    let mut equation = |sample: i64, backwards: bool| {
        terms.clear();
        let mut known = 0.;
        for (k, coef) in a.iter().copied().enumerate() {
            let i = if backwards {
                sample + k as i64
            } else {
                sample - k as i64
            };
            if i < 0 {
                known += coef * l[(l.len() as i64 + i) as usize];
            } else if i >= gap as i64 {
                known += coef * r[i as usize - gap];
            } else {
                terms.push((i as usize, coef));
            }
        }
        for &(i, u) in &terms {
            rhs[i] -= u * known;
            for &(j, v) in &terms {
                if j <= i {
                    h[i * stride + i - j] += u * v;
                }
            }
        }
    };
    for i in 0..gap + p {
        if i % 32 == 0 {
            crate::guard::check();
        }
        equation(i as i64, false);
    }
    for i in -(p as i64)..gap as i64 {
        if i % 32 == 0 {
            crate::guard::check();
        }
        equation(i, true);
    }
    // Small scaled ridge towards the two-sided predictor trajectories
    // keeps the system positive definite without flattening coherent modes.
    let diag = (0..gap).map(|i| h[i * stride]).sum::<f64>() / gap as f64;
    let ridge = (1e-8 * diag).max(1e-12);
    for i in 0..gap {
        h[i * stride] += ridge;
        rhs[i] += ridge * prior[i];
    }
    cholesky(&mut h, &mut rhs, p)?;
    for x in &mut rhs {
        *x += mean;
        // Refuse runaway extrapolation rather than hiding it behind a clamp
        // or replacing good neighbouring material. Legitimate float overs
        // are retained, including peaks above unity.
        if !x.is_finite() || x.abs() > 32. {
            return Err("waveform_repair extrapolation exceeds context support; use a shorter interval or lower order".into());
        }
        *x *= scale;
        if !(*x as f32).is_finite() {
            return Err("waveform_repair produced nonfinite PCM".into());
        }
    }
    Ok(rhs)
}

pub(super) fn process(
    cfg: &WaveformRepair,
    origin: u64,
    frames: u64,
    mut read: impl FnMut() -> Result<Frame, String>,
    mut write: impl FnMut(Frame) -> Result<(), String>,
) -> Result<(), String> {
    cfg.validate()?;
    let context = cfg.context_samples as u64;
    let mut local = Vec::with_capacity(cfg.regions.len());
    let mut max_gap = 0usize;
    for r in &cfg.regions {
        let start = r
            .start_sample
            .checked_sub(origin)
            .ok_or("waveform_repair begins before programme span")?;
        let end = r
            .end_sample
            .checked_sub(origin)
            .ok_or("waveform_repair ends before programme span")?;
        if start < context || end.checked_add(context).is_none_or(|e| e > frames) {
            return Err("waveform_repair requires full clean context on both sides inside the programme span".into());
        }
        max_gap = max_gap.max((end - start) as usize);
        local.push((start, end));
    }
    // Upper bound across all simultaneous context frames/normalized
    // channels, error lattice, selected damage and banded solver buffers.
    crate::audio::reserve_audio(
        cfg.context_samples * 256 + max_gap * (cfg.predictor_order + 16) * 16 + 65536,
    )
    .map_err(|e| e.to_string())?;
    let mut cursor = 0u64;
    for (start, end) in local {
        crate::guard::check();
        while cursor < start - context {
            if cursor % 4096 == 0 {
                crate::guard::check();
            }
            write(read()?)?;
            cursor += 1;
        }
        let mut left = Vec::with_capacity(context as usize);
        let mut right = Vec::with_capacity(context as usize);
        let mut damage = Vec::with_capacity((end - start) as usize);
        for _ in 0..context {
            left.push(read()?);
        }
        for _ in start..end {
            damage.push(read()?);
        }
        for _ in 0..context {
            right.push(read()?);
        }
        for s in &cfg.speakers {
            crate::guard::check();
            let ch = *s as usize;
            let l = left.iter().map(|x| x[ch] as f64).collect::<Vec<_>>();
            let r = right.iter().map(|x| x[ch] as f64).collect::<Vec<_>>();
            let replacement = bridge(&l, &r, damage.len(), cfg.predictor_order)?;
            for (f, v) in damage.iter_mut().zip(replacement) {
                f[ch] = v as f32;
            }
        }
        for f in left.into_iter().chain(damage).chain(right) {
            write(f)?;
        }
        cursor = end + context;
    }
    while cursor < frames {
        if cursor % 4096 == 0 {
            crate::guard::check();
        }
        write(read()?)?;
        cursor += 1;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::surround_graph::{RepairRegion, Speaker};
    fn cfg(regions: &[(u64, u64)], speakers: Vec<Speaker>) -> WaveformRepair {
        WaveformRepair {
            regions: regions
                .iter()
                .map(|&(a, b)| RepairRegion {
                    start_sample: a,
                    end_sample: b,
                })
                .collect(),
            context_samples: 1024,
            predictor_order: 24,
            speakers,
        }
    }
    fn render(x: &[Frame], cfg: &WaveformRepair) -> Vec<Frame> {
        let mut read = x.iter().copied();
        let mut out = Vec::new();
        process(
            cfg,
            0,
            x.len() as u64,
            || read.next().ok_or("overread input".into()),
            |x| {
                out.push(x);
                Ok(())
            },
        )
        .unwrap();
        assert!(read.next().is_none());
        assert_eq!(out.len(), x.len());
        out
    }
    fn waveform(i: usize) -> f32 {
        // Deterministic test oscillators, not a musical composition.
        let t = i as f64 * std::f64::consts::TAU / 48000.;
        (0.12 * (t * 620.).sin()
            + 0.22 * (t * 1390. + 0.4).cos()
            + 0.04 * (t * 2790. - 0.6).sin()
            + 0.013) as f32
    }
    #[test]
    fn known_clean_multitone_repairs_click_and_gap_preserves_exact_samples_and_coherence() {
        let regions = [(3000, 3011), (7300, 7396)];
        let n = 10000;
        let clean: Vec<Frame> = (0..n)
            .map(|i| {
                let x = waveform(i);
                [x, -2. * x, 0.125, 0., -0., 0.375]
            })
            .collect();
        let mut damaged = clean.clone();
        for (a, b) in regions {
            for (i, x) in damaged[a as usize..b as usize].iter_mut().enumerate() {
                x[0] = if i % 2 == 0 { 1.3 } else { -0.9 };
                x[1] = -2. * x[0];
                x[2] = 0.875; // deliberately unselected, must not be repaired.
            }
        }
        let c = cfg(&regions, vec![Speaker::FL, Speaker::FR]);
        let restored = render(&damaged, &c);
        let mut before = 0.0f64;
        let mut after = 0.0f64;
        let mut max = 0.0f64;
        for i in 0..n {
            let inside = regions
                .iter()
                .any(|&(a, b)| (a as usize..b as usize).contains(&i));
            for ch in 0..6 {
                if !inside || ch >= 2 {
                    assert_eq!(
                        restored[i][ch].to_bits(),
                        damaged[i][ch].to_bits(),
                        "untouched sample modified"
                    );
                } else {
                    before += (damaged[i][ch] as f64 - clean[i][ch] as f64).powi(2);
                    after += (restored[i][ch] as f64 - clean[i][ch] as f64).powi(2);
                    max = max.max((restored[i][ch] as f64 - clean[i][ch] as f64).abs());
                }
            }
            assert!((restored[i][1] + 2. * restored[i][0]).abs() < 1e-6);
        }
        let improvement = 10. * (before / after).log10();
        eprintln!(
            "multitone gap repair error reduction {improvement:.2} dB; max absolute error {max:e}"
        );
        assert!(improvement > 45.0 && max < 0.02);
    }
    #[test]
    fn explicit_clipped_peak_recovers_float_overs_and_constant_or_silent_context() {
        let n = 4000usize;
        let region = (1990u64, 2011u64);
        let clean: Vec<Frame> = (0..n)
            .map(|i| {
                let t = (i as f64 - 2000.) * std::f64::consts::TAU * 600. / 48000.;
                [(1.4 * t.cos()) as f32, 0.25, 0., 0., 0., 0.]
            })
            .collect();
        let mut bad = clean.clone();
        for x in &mut bad[region.0 as usize..region.1 as usize] {
            x[0] = x[0].clamp(-1., 1.);
            x[1] = -1.;
            x[2] = 0.8;
        }
        let c = cfg(&[region], vec![Speaker::FL, Speaker::FR, Speaker::FC]);
        let restored = render(&bad, &c);
        let error = (restored[2000][0] - clean[2000][0]).abs();
        eprintln!(
            "recovered float peak {}, true 1.4, error {error}",
            restored[2000][0]
        );
        assert!(restored[2000][0] > 1.35 && error < 0.005);
        for i in region.0 as usize..region.1 as usize {
            assert_eq!(restored[i][1], 0.25);
            assert_eq!(restored[i][2], 0.);
        }
    }
    #[test]
    fn banded_solver_matches_independent_dense_spd_product() {
        let x = [0.1, -3., 2.4, 0.9, -1., 3.1, -0.4];
        let n = x.len();
        let p = 2usize;
        let a = |i: usize, j: usize| match i.abs_diff(j) {
            0 => 6. + i as f64,
            1 => -0.8,
            2 => 0.25,
            _ => 0.,
        };
        let mut h = vec![0.; n * (p + 1)];
        let mut rhs = vec![0.; n];
        for i in 0..n {
            for j in 0..n {
                rhs[i] += a(i, j) * x[j];
            }
            for j in i.saturating_sub(p)..=i {
                h[i * (p + 1) + i - j] = a(i, j);
            }
        }
        cholesky(&mut h, &mut rhs, p).unwrap();
        for (want, got) in x.iter().zip(rhs) {
            assert!((*want - got).abs() < 1e-12);
        }
    }
    #[test]
    fn exact_clock_validation_context_and_session_guard_precede_read() {
        let c = cfg(&[(3000, 3010)], vec![Speaker::FL]);
        let fail = |c: &WaveformRepair, origin, frames| {
            process(
                c,
                origin,
                frames,
                || panic!("invalid repair read input"),
                |_| panic!("invalid repair wrote output"),
            )
        };
        assert!(fail(&c, 0, 3500)
            .unwrap_err()
            .contains("full clean context"));
        assert!(fail(&c, 2990, 9999)
            .unwrap_err()
            .contains("full clean context"));
        let mut overlapping = c.clone();
        overlapping.regions.push(RepairRegion {
            start_sample: 3030,
            end_sample: 3040,
        });
        assert!(overlapping.validate().is_err());
        let mut duplicate = c.clone();
        duplicate.speakers.push(Speaker::FL);
        assert!(duplicate.validate().is_err());
        let mut large = c.clone();
        large.regions[0].end_sample = 3513;
        assert!(large.validate().is_err());
        let mut limits = crate::resource_limits::current();
        limits.memory_bytes = 32768;
        let _guard = crate::resource_limits::install(limits);
        assert!(fail(&c, 0, 6000).unwrap_err().contains("resource"));
    }
}
