//! Reviewed same-recorder microphone propagation-delay/polarity alignment.
//! Clock and physical identity remain unchanged: this is a constant finite
//! fractional read offset, not LTC drift, clip relocation or source recovery.
use super::*;
use crate::ext::verified_project_package as publish;
use serde::{Deserialize, Serialize};
use std::io::BufWriter;

const SCALE: f64 = 8388608.;
const Q: i64 = 256;
const R: i64 = 64;
const T: usize = 130; // offsets -64..65
const GUARD: i64 = R + 1;
const BETA: f64 = 8.6;
const MIN_RMS: f64 = 1e-5;
const MAX_WORDS: u64 = 16 * 1024 * 1024;
const MAX_MACS: u64 = 256 * 1024 * 1024; // conservative actual output + verification
const MAX_CALIB_WORK: u64 = 320 * 1024 * 1024;
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Mic {
    interleave_index: u32,
    recorder_channel_index: u32,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Target {
    interleave_index: u32,
    recorder_channel_index: u32,
    allow_polarity_flip: bool,
}
impl Target {
    fn mic(&self) -> Mic {
        Mic {
            interleave_index: self.interleave_index,
            recorder_channel_index: self.recorder_channel_index,
        }
    }
}
#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Window {
    start_sample: u64,
    sample_frames: u64,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    source_path: String,
    expected_sha256: String,
    dest_dir: String,
    start_sample: u64,
    sample_frames: u64,
    reference: Mic,
    targets: Vec<Target>,
    #[serde(default)]
    pass_through: Vec<Mic>,
    calibration_windows: Vec<Window>,
    heldout_windows: Vec<Window>,
    max_lag_samples: u32,
    min_correlation: f64,
    min_peak_margin: f64,
    max_window_disagreement_q256: u32,
    #[serde(default = "default_output")]
    max_output_mib: u64,
}
fn default_output() -> u64 {
    128
}
struct Extent {
    start: u64,
    count: u64,
    mics: Vec<Mic>,
}
fn validate(req: &Request) -> Result<Extent, String> {
    let total = 1 + req.targets.len() + req.pass_through.len();
    if !(1..=4).contains(&req.targets.len())
        || total > 8
        || !(2..=4).contains(&req.calibration_windows.len())
        || !(1..=3).contains(&req.heldout_windows.len())
        || !(8..=512).contains(&req.max_lag_samples)
        || !(0.80..=1.).contains(&req.min_correlation)
        || !(0.03..=0.5).contains(&req.min_peak_margin)
        || req.max_window_disagreement_q256 > 16
        || !(2..=256).contains(&req.max_output_mib)
        || req.sample_frames < 256
        || req.sample_frames > MAX_EXTRACT_SECONDS * 96000
    {
        return Err("mic alignment needs bounded explicit channels, 2..4 calibration and 1..3 heldout windows, lag 8..512, correlation .80..1, margin .03.. .5, disagreement 0..16 q256, output budget".into());
    }
    let mut mics = vec![req.reference.clone()];
    mics.extend(req.targets.iter().map(Target::mic));
    mics.extend(req.pass_through.iter().cloned());
    let (mut seen, mut recorders) = (BTreeSet::new(), BTreeSet::new());
    for m in &mics {
        if !(1..=8).contains(&m.interleave_index)
            || m.recorder_channel_index == 0
            || !seen.insert(m.interleave_index)
            || !recorders.insert(m.recorder_channel_index)
        {
            return Err("mic alignment requires distinct explicit physical and recorder microphone identities".into());
        }
    }
    let guard = req.max_lag_samples as u64 + GUARD as u64;
    let start = req
        .start_sample
        .checked_sub(guard)
        .ok_or("mic alignment requires full physical signed-lag/FIR source handles before crop")?;
    let end = req
        .start_sample
        .checked_add(req.sample_frames)
        .ok_or("mic alignment crop extent overflow")?;
    let support_end = end
        .checked_add(guard)
        .ok_or("mic alignment source handle extent overflow")?;
    let count = support_end - start;
    let mut windows = vec![];
    let mut calibration_work = 0u64;
    for (set, kind) in [
        (&req.calibration_windows, "calibration"),
        (&req.heldout_windows, "heldout"),
    ] {
        let mut prev = None;
        for w in set {
            let e = w
                .start_sample
                .checked_add(w.sample_frames)
                .ok_or("mic alignment calibration extent overflow")?;
            if !(256..=2048).contains(&w.sample_frames)
                || w.start_sample < req.start_sample
                || e > end
                || prev.is_some_and(|p| p >= w.start_sample)
            {
                return Err(format!(
                    "mic alignment {kind} needs sorted 256..2048-sample exact windows wholly inside crop"
                ));
            }
            prev = Some(w.start_sample);
            windows.push((w.start_sample, e));
            let work = (2 * req.max_lag_samples as u64 + 1) * w.sample_frames
                + 513 * (T as u64) * (T as u64 + 1) / 2;
            calibration_work = calibration_work
                .checked_add(work)
                .ok_or("mic alignment calibration work overflow")?;
        }
    }
    windows.sort_unstable();
    if windows
        .windows(2)
        .any(|w| w[0].1.checked_add(2 * guard).is_none_or(|e| e > w[1].0))
    {
        return Err("mic alignment calibration and heldout windows need disjoint independent full search/FIR supports".into());
    }
    if calibration_work
        .checked_mul(req.targets.len() as u64)
        .is_none_or(|v| v > MAX_CALIB_WORK)
    {
        return Err(
            "mic alignment bounded calibration correlation/FIR work budget exceeded".into(),
        );
    }
    if req
        .sample_frames
        .checked_mul(req.targets.len() as u64)
        .and_then(|v| v.checked_mul(T as u64 * 2))
        .is_none_or(|v| v > MAX_MACS)
    {
        return Err(
            "mic alignment full fractional interpolation work budget exceeded; choose bounded crop"
                .into(),
        );
    }
    let words = count
        .checked_mul(total as u64)
        .ok_or("mic alignment aggregate source samples overflow")?;
    if words > MAX_WORDS
        || words > crate::guard::effective_limits().max_samples
        || req
            .sample_frames
            .checked_mul(total as u64 * 4)
            .and_then(|v| v.checked_add(1024 * 1024))
            .is_none_or(|v| v > req.max_output_mib * 1024 * 1024)
    {
        return Err("mic alignment source/output sample or explicit output budget exceeded".into());
    }
    Ok(Extent { start, count, mics })
}
fn pcm24(b: &[u8]) -> i32 {
    i32::from_le_bytes([b[0], b[1], b[2], if b[2] & 128 != 0 { 255 } else { 0 }])
}
fn lift(v: i32) -> f64 {
    v as f64 / SCALE
}
fn i0(x: f64) -> f64 {
    let y = x * x / 4.;
    let mut s = 1.;
    let mut t = 1.;
    for k in 1..48 {
        t *= y / (k * k) as f64;
        s += t;
        if t <= s * 1e-17 {
            break;
        }
    }
    s
}
struct Kernels {
    h: Vec<[f64; T]>,
}
impl Kernels {
    fn new() -> Result<Self, String> {
        crate::audio::reserve_audio(256 * T * 8).map_err(|e| e.to_string())?;
        let den = i0(BETA);
        let mut h = Vec::with_capacity(256);
        for phase in 0..256 {
            let mut a = [0.; T];
            if phase == 0 {
                a[R as usize] = 1.;
            } else {
                let f = phase as f64 / 256.;
                for (i, v) in a.iter_mut().enumerate() {
                    let d = i as f64 - R as f64 - f;
                    let z = d / (R + 1) as f64;
                    let sinc = (std::f64::consts::PI * d).sin() / (std::f64::consts::PI * d);
                    *v = sinc * i0(BETA * (1. - z * z).max(0.).sqrt()) / den;
                }
                let sum = a.iter().sum::<f64>();
                if !sum.is_finite() || sum.abs() < 0.5 {
                    return Err("mic alignment invalid finite sinc DC normalization".into());
                }
                for v in &mut a {
                    *v /= sum;
                }
            }
            h.push(a);
        }
        Ok(Self { h })
    }
    fn interp(&self, x: &[i32], n: usize, q: i64) -> f64 {
        let shift = q.div_euclid(Q);
        let phase = q.rem_euclid(Q) as usize;
        if phase == 0 {
            return lift(x[(n as i64 + shift) as usize]);
        }
        let a = (n as i64 + shift - R) as usize;
        self.h[phase]
            .iter()
            .zip(&x[a..a + T])
            .map(|(c, &v)| c * lift(v))
            .sum()
    }
}
struct RefWindow {
    centered: Vec<f64>,
    energy: f64,
    n: usize,
}
impl RefWindow {
    fn new(x: &[i32]) -> Result<Self, String> {
        let n = x.len();
        let mean = x.iter().map(|&v| lift(v)).sum::<f64>() / n as f64;
        let centered: Vec<_> = x.iter().map(|&v| lift(v) - mean).collect();
        let energy = centered.iter().map(|v| v * v).sum::<f64>();
        if !energy.is_finite() || energy / (n as f64) < MIN_RMS * MIN_RMS {
            return Err(
                "mic alignment reference calibration has insufficient non-DC signal".into(),
            );
        }
        Ok(Self {
            centered,
            energy,
            n,
        })
    }
}
fn corr(dot: f64, ref_energy: f64, target_energy: f64, n: usize) -> Option<f64> {
    if !target_energy.is_finite() || target_energy / (n as f64) < MIN_RMS * MIN_RMS {
        return None;
    }
    let q = dot / (ref_energy * target_energy).sqrt();
    q.is_finite().then(|| q.clamp(-1., 1.))
}
fn integer_scores(r: &RefWindow, x: &[i32], start: usize, max: i64) -> Vec<Option<f64>> {
    (-max..=max)
        .map(|d| {
            let s = (start as i64 + d) as usize;
            let y = &x[s..s + r.n];
            let mean = y.iter().map(|&v| lift(v)).sum::<f64>() / r.n as f64;
            let (dot, e) = r
                .centered
                .iter()
                .zip(y)
                .fold((0., 0.), |(dot, e), (&a, &b)| {
                    let v = lift(b) - mean;
                    (dot + a * v, e + v * v)
                });
            corr(dot, r.energy, e, r.n)
        })
        .collect()
}
/// Fractional Pearson correlation in the same exact fixed independent
/// measurement window. The linear FIR numerator and covariance energy
/// are evaluated via centered lagged vectors' Gram matrix. The integer
/// basis and direct sample-time FIR are independently replayed before
/// accepting the chosen alignment. This makes the complete q256 search
/// around an admitted unique integer peak practical on ordinary CPUs.
struct Fine {
    left: i64,
    dim: usize,
    cross: Vec<f64>,
    gram: Vec<f64>,
    energy: f64,
    n: usize,
}
impl Fine {
    fn new(r: &RefWindow, x: &[i32], start: usize, coarse: i64) -> Result<Self, String> {
        // q is searched over coarse +/- one whole sample. Each shifted
        // 130-tap support belongs to this common lag basis.
        let left = coarse - 1 - R;
        let right = coarse + 1 + R + 1;
        let dim = (right - left + 1) as usize;
        crate::audio::reserve_audio(dim * dim * 8 + dim * 16 + (r.n + dim) * 16)
            .map_err(|e| e.to_string())?;
        let s = (start as i64 + left) as usize;
        let data: Vec<_> = x[s..s + r.n + dim - 1].iter().map(|&w| lift(w)).collect();
        let mut means = vec![0.; dim];
        let mut cross = vec![0.; dim];
        for i in 0..dim {
            let y = &data[i..i + r.n];
            means[i] = y.iter().sum::<f64>() / r.n as f64;
            cross[i] = r
                .centered
                .iter()
                .zip(y)
                .map(|(a, b)| a * (b - means[i]))
                .sum();
        }
        let mut gram = vec![0.; dim * dim];
        let mut prefix = vec![0.; data.len() + 1];
        // Prefix products of fixed lag-difference avoid an O(N*dim^2)
        // repeated full dot-product. Store actual centered covariance.
        // Exact q256 candidate evaluation uses this same finite sinc.
        for d in 0..dim {
            crate::guard::check();
            prefix[0] = 0.;
            for i in 0..data.len() - d {
                prefix[i + 1] = prefix[i] + data[i] * data[i + d];
            }
            for i in 0..dim - d {
                let j = i + d;
                let a = prefix[i + r.n] - prefix[i] - r.n as f64 * means[i] * means[j];
                gram[i * dim + j] = a;
                gram[j * dim + i] = a;
            }
        }
        Ok(Self {
            left,
            dim,
            cross,
            gram,
            energy: r.energy,
            n: r.n,
        })
    }
    fn score(&self, k: &Kernels, q: i64) -> Option<f64> {
        let shift = q.div_euclid(Q);
        let phase = q.rem_euclid(Q) as usize;
        let a = (shift - R - self.left) as usize;
        if a + T > self.dim {
            return None;
        }
        if phase == 0 {
            let i = a + R as usize;
            return corr(
                self.cross[i],
                self.energy,
                self.gram[i * self.dim + i],
                self.n,
            );
        }
        let h = &k.h[phase];
        let dot = h
            .iter()
            .enumerate()
            .map(|(i, v)| v * self.cross[a + i])
            .sum::<f64>();
        let mut e = 0.;
        for i in 0..T {
            let row = &self.gram[(a + i) * self.dim + a..(a + i) * self.dim + a + T];
            let d = row[i] * h[i];
            let off = row[i + 1..]
                .iter()
                .zip(&h[i + 1..])
                .map(|(a, b)| a * b)
                .sum::<f64>();
            e += h[i] * (d + 2. * off);
        }
        corr(dot, self.energy, e, self.n)
    }
}
#[derive(Serialize)]
struct Fit {
    start_sample: u64,
    sample_frames: u64,
    coarse_lag_samples: i64,
    coarse_signed_correlation: f64,
    runner_up_lag_samples: i64,
    runner_up_abs_correlation: f64,
    coarse_peak_margin: f64,
    measured_delay_q256: i64,
    measured_signed_correlation: f64,
    fine_candidate_count: usize,
}
fn fit(
    r: &RefWindow,
    x: &[i32],
    start: usize,
    w: Window,
    req: &Request,
    k: &Kernels,
) -> Result<Fit, String> {
    let max = req.max_lag_samples as i64;
    let scores = integer_scores(r, x, start, max);
    let best = scores
        .iter()
        .enumerate()
        .filter_map(|(i, v)| v.map(|r| (i as i64 - max, r)))
        .max_by(|a, b| {
            a.1.abs()
                .total_cmp(&b.1.abs())
                .then_with(|| b.0.abs().cmp(&a.0.abs()))
                .then_with(|| b.0.cmp(&a.0))
        })
        .ok_or("mic alignment target calibration has insufficient non-DC signal")?;
    if best.0.abs() == max {
        return Err("mic alignment strongest coarse peak hits admitted signed lag boundary".into());
    }
    let rival = scores
        .iter()
        .enumerate()
        .filter_map(|(i, v)| v.map(|r| (i as i64 - max, r.abs())))
        .filter(|(i, _)| (i - best.0).abs() > 2)
        .max_by(|a, b| a.1.total_cmp(&b.1).then_with(|| b.0.cmp(&a.0)))
        .ok_or("mic alignment no independently distinguishable competing integer peak")?;
    let margin = best.1.abs() - rival.1;
    if best.1.abs() < 0.5 || margin < req.min_peak_margin {
        return Err(
            "mic alignment ambiguous competing peak or insufficient coarse waveform coherence"
                .into(),
        );
    }
    let fine = Fine::new(r, x, start, best.0)?;
    let (lo, hi) = (
        (best.0 * Q - Q).max(-max * Q),
        (best.0 * Q + Q).min(max * Q),
    );
    let mut choice = None::<(i64, f64)>;
    let mut candidates = 0usize;
    for q in lo..=hi {
        if q % 32 == 0 {
            crate::guard::check();
        }
        if let Some(v) = fine.score(k, q) {
            candidates += 1;
            if choice.is_none_or(|(old, score)| {
                v.abs() > score.abs() || (v.abs() == score.abs() && (q.abs(), q) < (old.abs(), old))
            }) {
                choice = Some((q, v));
            }
        }
    }
    let (q, g) = choice.ok_or("mic alignment no finite fractional correlation")?;
    if q == lo || q == hi || g.abs() < req.min_correlation || g.signum() != best.1.signum() {
        return Err("mic alignment fractional peak reaches search edge, changes polarity or fails minimum coherence".into());
    }
    Ok(Fit {
        start_sample: w.start_sample,
        sample_frames: w.sample_frames,
        coarse_lag_samples: best.0,
        coarse_signed_correlation: best.1,
        runner_up_lag_samples: rival.0,
        runner_up_abs_correlation: rival.1,
        coarse_peak_margin: margin,
        measured_delay_q256: q,
        measured_signed_correlation: g,
        fine_candidate_count: candidates,
    })
}
#[derive(Serialize)]
struct Check {
    start_sample: u64,
    sample_frames: u64,
    reference_rms: f64,
    target_corrected_rms: f64,
    before_signed_correlation: f64,
    after_corrected_correlation: f64,
    measured_gain_ratio: f64, // diagnostic only; never applied
    centered_coherent_sum_before_rms: f64,
    centered_coherent_sum_after_rms: f64,
}
fn check(
    r: &RefWindow,
    x: &[i32],
    start: usize,
    w: Window,
    k: &Kernels,
    q: i64,
    pol: f64,
) -> Result<Check, String> {
    let mut raw = Vec::with_capacity(r.n);
    let mut fixed = Vec::with_capacity(r.n);
    for i in 0..r.n {
        raw.push(lift(x[start + i]));
        fixed.push(pol * k.interp(x, start + i, q));
    }
    let a = raw.iter().sum::<f64>() / r.n as f64;
    let b = fixed.iter().sum::<f64>() / r.n as f64;
    let mut before = 0.;
    let mut after = 0.;
    let mut e0 = 0.;
    let mut e1 = 0.;
    let mut s0 = 0.;
    let mut s1 = 0.;
    for i in 0..r.n {
        let u = r.centered[i];
        let v = raw[i] - a;
        let y = fixed[i] - b;
        before += u * v;
        after += u * y;
        e0 += v * v;
        e1 += y * y;
        s0 += (u + v).powi(2);
        s1 += (u + y).powi(2);
    }
    let n = r.n as f64;
    Ok(Check {
        start_sample: w.start_sample,
        sample_frames: w.sample_frames,
        reference_rms: (r.energy / n).sqrt(),
        target_corrected_rms: (e1 / n).sqrt(),
        before_signed_correlation: corr(before, r.energy, e0, r.n)
            .ok_or("mic alignment direct before-correction window is not coherent signal")?,
        after_corrected_correlation: corr(after, r.energy, e1, r.n)
            .ok_or("mic alignment direct after-correction window has insufficient signal")?,
        measured_gain_ratio: after / r.energy,
        centered_coherent_sum_before_rms: (s0 / n).sqrt(),
        centered_coherent_sum_after_rms: (s1 / n).sqrt(),
    })
}
#[derive(Serialize)]
struct Alignment {
    delay_q256: i64,
    delay_samples: f64,
    polarity: i32,
    calibration_fits: Vec<Fit>,
    heldout_fits: Vec<Fit>,
    calibration_checks: Vec<Check>,
    heldout_checks: Vec<Check>,
    cross_window_max_disagreement_q256: i64,
}
fn align(
    ref_data: &[i32],
    target: &[i32],
    req: &Request,
    extent: &Extent,
    id: &Target,
    k: &Kernels,
) -> Result<Alignment, String> {
    let fits = |wins: &[Window]| -> Result<Vec<Fit>, String> {
        wins.iter()
            .map(|&w| {
                crate::guard::check();
                let i = (w.start_sample - extent.start) as usize;
                let r = RefWindow::new(&ref_data[i..i + w.sample_frames as usize])?;
                fit(&r, target, i, w, req, k)
            })
            .collect()
    };
    let cal = fits(&req.calibration_windows)?;
    let held = fits(&req.heldout_windows)?;
    let mut q: Vec<_> = cal.iter().map(|f| f.measured_delay_q256).collect();
    q.sort_unstable();
    // Select from calibration only, deterministic lower median. Heldout
    // estimates approve or reject; never choose the applied offset.
    let chosen = q[(q.len() - 1) / 2];
    let pol = if cal[0].measured_signed_correlation < 0. {
        -1
    } else {
        1
    };
    if pol < 0 && !id.allow_polarity_flip {
        return Err(
            "mic alignment inverted measured polarity requires explicit target authorization"
                .into(),
        );
    }
    let all = cal.iter().chain(&held);
    let lo = all.clone().map(|f| f.measured_delay_q256).min().unwrap();
    let hi = all.clone().map(|f| f.measured_delay_q256).max().unwrap();
    if hi - lo > req.max_window_disagreement_q256 as i64
        || all
            .clone()
            .any(|f| f.measured_signed_correlation.signum() != pol as f64)
    {
        return Err("mic alignment calibration and independent heldout windows disagree in fractional lag/polarity; time-varying alignment refused".into());
    }
    let checks = |wins: &[Window], expected: &[Fit]| -> Result<Vec<Check>, String> {
        wins.iter()
            .zip(expected)
            .map(|(&w, fit)| {
                let i = (w.start_sample - extent.start) as usize;
                let r = RefWindow::new(&ref_data[i..i + w.sample_frames as usize])?;
                // Verify the optimized covariance score against direct actual
                // sinc samples at the measured optimum, then independently
                // measure the single common calibration-derived shift.
                let optimum = check(&r, target, i, w, k, fit.measured_delay_q256, pol as f64)?;
                if (optimum.after_corrected_correlation - fit.measured_signed_correlation.abs())
                    .abs()
                    > 1e-8
                {
                    return Err(
                        "mic alignment fractional covariance/direct sample correlation disagrees"
                            .into(),
                    );
                }
                let v = check(&r, target, i, w, k, chosen, pol as f64)?;
                if v.after_corrected_correlation < req.min_correlation
                    || v.after_corrected_correlation + 1e-12 < v.before_signed_correlation
                {
                    return Err(
                        "mic alignment actual common-shift calibration/heldout coherence failed"
                            .into(),
                    );
                }
                Ok(v)
            })
            .collect()
    };
    let cc = checks(&req.calibration_windows, &cal)?;
    let hc = checks(&req.heldout_windows, &held)?;
    Ok(Alignment {
        delay_q256: chosen,
        delay_samples: chosen as f64 / Q as f64,
        polarity: pol,
        calibration_fits: cal,
        heldout_fits: held,
        calibration_checks: cc,
        heldout_checks: hc,
        cross_window_max_disagreement_q256: hi - lo,
    })
}
fn read_support(snapshot: &Path, r: &wire::Recording, e: &Extent) -> Result<Vec<Vec<i32>>, String> {
    let (mut f, st) = guarded_input(snapshot)?;
    if st.0 != r.bytes {
        return Err("mic alignment source snapshot extent changed".into());
    }
    let align = r.format.align() as usize;
    let offset = r
        .data_offset
        .checked_add(e.start * align as u64)
        .ok_or("mic alignment source support offset overflow")?;
    f.seek(SeekFrom::Start(offset)).map_err(io)?;
    let n = e.count as usize;
    crate::audio::reserve_audio(n * e.mics.len() * 4 + FRAME_BLOCK * align)
        .map_err(|e| e.to_string())?;
    let mut selected: Vec<Vec<i32>> = e.mics.iter().map(|_| Vec::new()).collect();
    for p in &mut selected {
        p.try_reserve_exact(n).map_err(|e| e.to_string())?;
    }
    let mut left = n;
    let mut buf = vec![0; FRAME_BLOCK * align];
    let mut sha = Sha256::new();
    while left > 0 {
        crate::guard::check();
        let k = left.min(FRAME_BLOCK);
        let b = &mut buf[..k * align];
        f.read_exact(b).map_err(io)?;
        sha.update(b);
        for frame in b.chunks_exact(align) {
            for (m, row) in e.mics.iter().zip(&mut selected) {
                let i = (m.interleave_index as usize - 1) * 3;
                row.push(pcm24(&frame[i..i + 3]));
            }
        }
        left -= k;
    }
    if !unchanged(&f, snapshot, st)?
        || r.selected_hash.as_deref() != Some(sha.finish_hex().as_str())
    {
        return Err("mic alignment actual selected physical support PCM SHA256 or snapshot identity changed".into());
    }
    Ok(selected)
}
fn mono_header(r: &wire::Recording, reference: u64, count: u64) -> Result<Vec<u8>, String> {
    let rate = r.format.rate;
    let mut bext = r.bext.derived(reference, None)?;
    bext.truncate(602);
    let mut history = r.bext.coding.clone();
    if !history.is_empty() && !history.ends_with("\r\n") {
        history.push_str("\r\n");
    }
    history.push_str(&format!(
        "A=PCM,F={rate},W=32,M=mono,T=Kimo derived IEEE FLOAT32 reviewed mic phase alignment\r\n"
    ));
    if 602 + history.len() > 65536 {
        return Err("derived alignment BWF history exceeds bound".into());
    }
    bext.extend(history.as_bytes());
    let mut fmt = vec![];
    fmt.extend_from_slice(&3u16.to_le_bytes());
    fmt.extend_from_slice(&1u16.to_le_bytes());
    fmt.extend_from_slice(&rate.to_le_bytes());
    fmt.extend_from_slice(&(rate * 4).to_le_bytes());
    fmt.extend_from_slice(&4u16.to_le_bytes());
    fmt.extend_from_slice(&32u16.to_le_bytes());
    fmt.extend_from_slice(&0u16.to_le_bytes());
    let n = u32::try_from(count).map_err(|_| "mic alignment output fact extent overflow")?;
    let data = n
        .checked_mul(4)
        .ok_or("mic alignment mono output extent overflow")?;
    let mut out = b"RIFF\0\0\0\0WAVE".to_vec();
    chunk(&mut out, b"fmt ", &fmt)?;
    chunk(&mut out, b"bext", &bext)?;
    chunk(&mut out, b"fact", &n.to_le_bytes())?;
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data.to_le_bytes());
    let len = u32::try_from(out.len() as u64 + data as u64 - 8)
        .map_err(|_| "mic alignment RIFF length overflow")?;
    out[4..8].copy_from_slice(&len.to_le_bytes());
    Ok(out)
}
fn output_word(x: &[i32], i: usize, k: &Kernels, q: i64, pol: i32) -> [u8; 4] {
    ((k.interp(x, i, q) * pol as f64) as f32).to_le_bytes()
}
fn write_channel(
    root: &Path,
    r: &wire::Recording,
    reference: u64,
    req: &Request,
    e: &Extent,
    m: &Mic,
    declared: &Value,
    role: &str,
    x: &[i32],
    align: Option<&Alignment>,
    k: &Kernels,
) -> Result<Value, String> {
    let (offset, count) = (
        (req.start_sample - e.start) as usize,
        req.sample_frames as usize,
    );
    let (q, pol) = align.map_or((0, 1), |a| (a.delay_q256, a.polarity));
    let file = format!("channel-{:02}.wav", m.interleave_index);
    let path = root.join(&file);
    let h = mono_header(r, reference, req.sample_frames)?;
    let file_bytes = h.len() as u64 + req.sample_frames * 4;
    let f = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)
        .map_err(io)?;
    let mut out = BufWriter::with_capacity(BLOCK, f);
    out.write_all(&h).map_err(io)?;
    let mut full = Sha256::new();
    full.update(&h);
    let mut data = Sha256::new();
    let mut crop = Sha256::new();
    let mut buf = vec![0; FRAME_BLOCK * 4];
    let mut peak = 0f64;
    let mut over = 0usize;
    for a in (0..count).step_by(FRAME_BLOCK) {
        crate::guard::check();
        let n = (count - a).min(FRAME_BLOCK);
        for i in 0..n {
            let j = offset + a + i;
            let word = output_word(x, j, k, q, pol);
            let v = f32::from_le_bytes(word);
            if !v.is_finite() {
                return Err("mic alignment nonfinite derived FLOAT32 word".into());
            }
            peak = peak.max((v as f64).abs());
            over += usize::from(v.abs() > 1.);
            buf[i * 4..i * 4 + 4].copy_from_slice(&word);
            crop.update(&x[j].to_le_bytes()[..3]);
        }
        let b = &buf[..n * 4];
        out.write_all(b).map_err(io)?;
        full.update(b);
        data.update(b);
    }
    out.flush().map_err(io)?;
    out.get_ref().sync_all().map_err(io)?;
    drop(out);
    let file_sha = full.finish_hex();
    let data_sha = data.finish_hex();
    let source_sha = crop.finish_hex();
    let (mut f, st) = guarded_input(&path)?;
    if st.0 != file_bytes {
        return Err("mic alignment actual derived WAVE length differs".into());
    }
    let mut got = vec![0; h.len()];
    f.read_exact(&mut got).map_err(io)?;
    if got != h {
        return Err("mic alignment actual derived WAVE header differs".into());
    }
    let mut fs = Sha256::new();
    fs.update(&got);
    let mut ds = Sha256::new();
    for a in (0..count).step_by(FRAME_BLOCK) {
        crate::guard::check();
        let n = (count - a).min(FRAME_BLOCK);
        let b = &mut buf[..n * 4];
        f.read_exact(b).map_err(io)?;
        fs.update(b);
        ds.update(b);
        for (i, v) in b.chunks_exact(4).enumerate() {
            if v != output_word(x, offset + a + i, k, q, pol) {
                return Err("mic alignment actual reopened FLOAT32 word differs".into());
            }
        }
    }
    if f.read(&mut [0]).map_err(io)? != 0
        || !unchanged(&f, &path, st)?
        || fs.finish_hex() != file_sha
        || ds.finish_hex() != data_sha
    {
        return Err(
            "mic alignment reopened file/payload SHA256 or guarded identity differs".into(),
        );
    }
    let mut row = json!({"file":file,"file_bytes":file_bytes,"file_sha256":file_sha,"header_sha256":sha256_hex(&h),
        "data_sha256":data_sha,"data_bytes":count*4,"source_crop_physical_pcm24_sha256":source_sha,
        "sample_rate":r.format.rate,"sample_frames":count,"bwf_time_reference":reference,"actual_peak_linear":peak,
        "over_unity_words":over,"encoding":"float32","container":"RIFF"});
    row.as_object_mut().unwrap().extend(json!({"role":role,"mic":m,"source_declared_track":declared,"delay_q256":q,
        "polarity":pol,"sample_words_verified":true,"reference_or_passthrough_exact":align.is_none(),"alignment":align}).as_object().unwrap().clone());
    Ok(row)
}
fn run(_s: &mut Session, a: &Value) -> Result<Value, String> {
    let req: Request = serde_json::from_value(a.clone())
        .map_err(|e| format!("invalid reviewed mic alignment request: {e}"))?;
    let extent = validate(&req)?;
    let want = req.expected_sha256.as_str();
    if want.len() != 64
        || !want
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    {
        return Err("mic alignment requires complete reviewed source SHA256".into());
    }
    let source = Path::new(&req.source_path);
    if !source.is_absolute() {
        return Err("mic alignment source_path must be absolute reviewed local BWF".into());
    }
    stamp(&fs::symlink_metadata(source).map_err(io)?)?;
    let source_name = source
        .file_name()
        .and_then(|v| v.to_str())
        .filter(|s| !s.is_empty() && s.len() <= 1024 && !s.chars().any(char::is_control))
        .ok_or("invalid mic alignment source basename")?;
    let canonical = fs::canonicalize(source).map_err(io)?;
    let dest = publish::destination(&req.dest_dir)?;
    if canonical.starts_with(&dest) {
        return Err("mic alignment destination overlaps reviewed source".into());
    }
    let mut stage = Stage::new(
        dest.parent()
            .ok_or("mic alignment destination parent missing")?,
    )?;
    let snap = stage.0.join("reviewed-source.wav");
    let bytes = copy_hash(source, Some(&snap), want, None)?;
    let r = wire::scan(
        &snap,
        Some(wire::Crop {
            start: extent.start,
            count: extent.count,
        }),
    )
    .map_err(|e| format!("mic alignment actual source support/handles invalid: {e}"))?;
    confirm(&r, Some(want))?;
    if r.bytes != bytes || !r.blocked.is_empty() {
        return Err(
            "mic alignment requires supported actual native PCM24 BWF, no opaque source chunks"
                .into(),
        );
    }
    let meta = read_meta(&r)?
        .ok_or("mic alignment requires actual reviewed iXML physical/recorder mapping")?;
    if !meta.blocked.is_empty() {
        return Err("mic alignment refuses unsupported/contradictory actual source iXML".into());
    }
    if req.sample_frames > MAX_EXTRACT_SECONDS * r.format.rate as u64 {
        return Err("mic alignment crop exceeds native supported extent".into());
    }
    let reference = r
        .bext
        .reference
        .checked_add(req.start_sample)
        .filter(|v| {
            v.checked_add(req.sample_frames)
                .is_some_and(|e| e <= wire::day(r.format.rate))
        })
        .ok_or("mic alignment native BWF crop crosses source day")?;
    let tracks = meta.report["tracks"]
        .as_array()
        .ok_or("mic alignment requires actual complete declared tracks")?;
    let mut declared = vec![];
    for m in &extent.mics {
        let row = tracks
            .iter()
            .find(|x| x["interleave_index"] == m.interleave_index)
            .ok_or("mic alignment selected physical column absent from actual iXML")?;
        if m.interleave_index > r.format.channels as u32
            || row["channel_index"] != m.recorder_channel_index
        {
            return Err(
                "mic alignment explicit recorder identity differs from actual physical iXML map"
                    .into(),
            );
        }
        declared.push(row);
    }
    let sample = read_support(&snap, &r, &extent)?;
    let k = Kernels::new()?;
    let mut aligns = vec![];
    for (i, t) in req.targets.iter().enumerate() {
        aligns.push(align(&sample[0], &sample[i + 1], &req, &extent, t, &k)?);
    }
    let mut outputs = vec![];
    for (i, m) in extent.mics.iter().enumerate() {
        let a = if i >= 1 && i <= req.targets.len() {
            Some(&aligns[i - 1])
        } else {
            None
        };
        let role = if i == 0 {
            "reference"
        } else if a.is_some() {
            "target"
        } else {
            "pass_through"
        };
        outputs.push(write_channel(
            &stage.0,
            &r,
            reference,
            &req,
            &extent,
            m,
            declared[i],
            role,
            &sample[i],
            a,
            &k,
        )?);
    }
    let mut manifest = json!({"schema":"kimo.native-production-mic-phase-alignment.1","source_filename":source_name,"source":report(&r,Some(&meta)),
        "source_support_start_sample":extent.start,"source_support_sample_frames":extent.count,"source_support_interleaved_pcm24_sha256":r.selected_hash,
        "source_start_sample":req.start_sample,"sample_frames":req.sample_frames,"sample_rate":r.format.rate,"bwf_time_reference":reference,"outputs":outputs});
    manifest.as_object_mut().unwrap().extend(json!({"reference":req.reference,"targets":req.targets,"pass_through":req.pass_through,
        "calibration_windows":req.calibration_windows,"heldout_windows":req.heldout_windows,"max_lag_samples":req.max_lag_samples,
        "min_correlation":req.min_correlation,"min_peak_margin":req.min_peak_margin,"max_window_disagreement_q256":req.max_window_disagreement_q256,
        "algorithm":"integer normalized demeaned correlation unique peak (runner beyond +/-2 samples); exhaustive 1/256 lattice +/-1 around admitted integer peak; direct exact finite sinc score validation; calibration lower median; independent heldout agreement",
        "delay_sign_policy":"target later than reference is positive; output target reads source sample n + delay; fixed original record/BWF clock",
        "interpolator":"DC-normalized 130-tap Kaiser-windowed sinc, beta 8.6, offsets -64..65, integer exact bypass",
        "gain_normalization_applied":false,"time_varying_correction":false,"original_signal_identity_claimed":false,
        "derived_ixml_written":false,"derived_umid_and_loudness_cleared":true,"actual_words_verified":true,"source_unchanged":true
    }).as_object().unwrap().clone());
    let raw = serde_json::to_vec_pretty(&manifest).map_err(|e| e.to_string())?;
    if outputs
        .iter()
        .map(|o| o["file_bytes"].as_u64().unwrap())
        .sum::<u64>()
        .checked_add(raw.len() as u64)
        .is_none_or(|v| v > req.max_output_mib * 1024 * 1024)
    {
        return Err("mic alignment actual package exceeds explicit output bound".into());
    }
    let sha = write_exact(&stage.0.join("manifest.json"), &raw)?;
    for o in &outputs {
        copy_hash(
            &stage.0.join(o["file"].as_str().unwrap()),
            None,
            o["file_sha256"].as_str().unwrap(),
            o["file_bytes"].as_u64(),
        )?;
    }
    copy_hash(
        &stage.0.join("manifest.json"),
        None,
        &sha,
        Some(raw.len() as u64),
    )?;
    copy_hash(&snap, None, want, Some(bytes))?;
    fs::remove_file(&snap).map_err(io)?;
    copy_hash(source, None, want, Some(bytes))
        .map_err(|e| format!("reviewed mic alignment source changed: {e}"))?;
    if fs::canonicalize(source).map_err(io)? != canonical {
        return Err("reviewed mic alignment source path identity changed".into());
    }
    publish::sync_dir(&stage.0)?;
    crate::guard::check();
    publish::publish(&stage.0, &dest)?;
    stage.1 = true;
    Ok(crate::buildinfo::stamp(
        json!({"directory":dest,"manifest":dest.join("manifest.json"),"manifest_sha256":sha,"outputs":outputs,
        "source_sha256":want,"sample_rate":r.format.rate,"sample_frames":req.sample_frames,"bwf_time_reference":reference,
        "actual_words_verified":true,"source_unchanged":true,"project_changed":false,"gain_normalization_applied":false}),
    ))
}
pub(super) fn command() -> Command {
    let mic = json!({"type":"object","additionalProperties":false,"required":["interleave_index","recorder_channel_index"],"properties":{
        "interleave_index":{"type":"integer","minimum":1,"maximum":8},"recorder_channel_index":{"type":"integer","minimum":1}}});
    let target = json!({"type":"object","additionalProperties":false,"required":["interleave_index","recorder_channel_index","allow_polarity_flip"],"properties":{
        "interleave_index":{"type":"integer","minimum":1,"maximum":8},"recorder_channel_index":{"type":"integer","minimum":1},"allow_polarity_flip":{"type":"boolean"}}});
    let window = json!({"type":"object","additionalProperties":false,"required":["start_sample","sample_frames"],"properties":{
        "start_sample":{"type":"integer","minimum":0},"sample_frames":{"type":"integer","minimum":256,"maximum":2048}}});
    let mut schema = obj(
        vec![
            (
                "source_path",
                s("absolute reviewed native poly PCM24 source BWF"),
            ),
            (
                "expected_sha256",
                json!({"type":"string","pattern":"^[a-f0-9]{64}$"}),
            ),
            (
                "dest_dir",
                s("new absolute local aligned microphone BWF package"),
            ),
            ("start_sample", json!({"type":"integer","minimum":0})),
            (
                "sample_frames",
                json!({"type":"integer","minimum":256,"maximum":MAX_EXTRACT_SECONDS*96000}),
            ),
            ("reference", mic.clone()),
            (
                "targets",
                json!({"type":"array","minItems":1,"maxItems":4,"items":target}),
            ),
            (
                "pass_through",
                json!({"type":"array","maxItems":6,"items":mic}),
            ),
            (
                "calibration_windows",
                json!({"type":"array","minItems":2,"maxItems":4,"items":window.clone()}),
            ),
            (
                "heldout_windows",
                json!({"type":"array","minItems":1,"maxItems":3,"items":window}),
            ),
            (
                "max_lag_samples",
                json!({"type":"integer","minimum":8,"maximum":512}),
            ),
            (
                "min_correlation",
                json!({"type":"number","minimum":0.8,"maximum":1.0}),
            ),
            (
                "min_peak_margin",
                json!({"type":"number","minimum":0.03,"maximum":0.5}),
            ),
            (
                "max_window_disagreement_q256",
                json!({"type":"integer","minimum":0,"maximum":16}),
            ),
            (
                "max_output_mib",
                json!({"type":"integer","minimum":2,"maximum":256,"default":128}),
            ),
        ],
        &[
            "source_path",
            "expected_sha256",
            "dest_dir",
            "start_sample",
            "sample_frames",
            "reference",
            "targets",
            "calibration_windows",
            "heldout_windows",
            "max_lag_samples",
            "min_correlation",
            "min_peak_margin",
            "max_window_disagreement_q256",
        ],
    );
    schema["additionalProperties"] = json!(false);
    Command {
        name: "align_verified_native_mic_phase",
        mutates: false,
        run,
        schema,
        description: "Align reviewed same-recorder 48/96 kHz PCM24 BWF microphone delay against a reference using disjoint calibration and heldout windows. Unique normalized signed correlation, exhaustive fractional 1/256 search around the admitted integer peak, bounded cross-window lag and polarity agreement, direct actual finite Kaiser-sinc validation. One fixed per-target fractional read offset and explicitly permitted polarity correction; no gain change, time-varying warp or clock change. Exact pass-through/reference FLOAT32 BWF words, actual physical FIR handles and reopened whole payload checks, original iXML/clock provenance, final live source SHA and create-only publication. No inferred acoustic equalization or original signal identity.",
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn integer_lags_have_exact_words_and_fractional_kernel_dc() {
        let k = Kernels::new().unwrap();
        let x: Vec<i32> = (0..300).map(|i| i * 123 - 20000).collect();
        assert_eq!(k.interp(&x, 120, 3 * Q), lift(x[123]));
        assert_eq!(k.interp(&x, 120, -2 * Q), lift(x[118]));
        for h in &k.h {
            assert!((h.iter().sum::<f64>() - 1.).abs() < 1e-12);
        }
        let x = vec![123456; 300];
        for q in -500..500 {
            assert!((k.interp(&x, 120, q) - lift(123456)).abs() < 1e-12);
        }
    }
    #[test]
    fn covariance_score_matches_direct_actual_sinc() {
        let k = Kernels::new().unwrap();
        let x: Vec<i32> = (0..1000)
            .map(|i| {
                ((i as f64 * 0.171).sin() * 800000. + (i as f64 * 0.311).cos() * 150000.) as i32
            })
            .collect();
        let r = RefWindow::new(&x[400..656]).unwrap();
        let fine = Fine::new(&r, &x, 400, 0).unwrap();
        let w = Window {
            start_sample: 400,
            sample_frames: 256,
        };
        for q in [-256, -91, 0, 117, 256] {
            let a = fine.score(&k, q).unwrap();
            let b = check(&r, &x, 400, w, &k, q, 1.)
                .unwrap()
                .after_corrected_correlation;
            assert!((a - b).abs() < 1e-10, "q={q} a={a} b={b}");
        }
    }
}
