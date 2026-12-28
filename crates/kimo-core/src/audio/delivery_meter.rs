//! Offline, six-channel 48 kHz print metering. Unlike a preview meter, an
//! output gate has the entire programme interval and can keep exact block
//! energies rather than classifying blocks into approximate histogram bins.
//!
//! ITU-R BS.1770-5 Annex 1 (48 kHz K-weighting, gated energy and 5.1
//! weights) and Annex 2 (example 192 kHz polyphase reconstruction).
//! https://www.itu.int/rec/R-REC-BS.1770-5-202311-I/en
//! No certified-meter or arbitrary-channel-layout claim.
use kimo_fc_audio::biquad::{Biquad, Coeffs};
use serde::{Deserialize, Serialize};

const SR: u64 = 48000;
const STEP: u64 = 4800;
const WEIGHTS: [f64; 6] = [1., 1., 1., 0., 1.41, 1.41];
const PREF: Coeffs = Coeffs {
    b0: 1.53512485958697,
    b1: -2.69169618940638,
    b2: 1.19839281085285,
    a1: -1.69065929318241,
    a2: 0.73248077421585,
};
const RLB: Coeffs = Coeffs {
    b0: 1.,
    b1: -2.,
    b2: 1.,
    a1: -1.99004745483398,
    a2: 0.99007225036621,
};
// Annex 2 example 4-phase, 12 taps/phase, exact dyadic coefficients in
// Q13 integer form. Float arithmetic allows overs without a headroom shift.
pub(crate) const PHASE: [[i16; 12]; 4] = [
    [
        14, 90, -161, 272, -487, 1125, 7964, -838, 390, -218, 122, -68,
    ],
    [
        -239, 240, -424, 730, -1364, 3810, 6388, -1641, 832, -477, 271, -155,
    ],
    [
        -155, 271, -477, 832, -1641, 6388, 3810, -1364, 730, -424, 240, -239,
    ],
    [
        -68, 122, -218, 390, -838, 7964, 1125, -487, 272, -161, 90, 14,
    ],
];
/// For one causal Annex-2 phase, a contiguous programme crop replaces
/// a contiguous prefix/suffix of the 12-tap support with zeroes. The
/// maximum absolute contiguous weighted subsum is therefore an upper
/// bound for the reconstructed peak of every crop, not merely the
/// complete signal. Compute both prefix extremes in O(taps), no clip
/// enumeration or duration-sized allocation. Also bound original samples.
pub(crate) struct CropPeakBound {
    ring: [[f64; 24]; 6],
    pos: usize,
    bound: f64,
    full_peak: f64,
    frames: u64,
}
impl CropPeakBound {
    pub(crate) fn new() -> Self {
        Self { ring: [[0.; 24]; 6], pos: 0, bound: 0., full_peak: 0., frames: 0 }
    }
    fn frame(&mut self, x: [f64; 6]) {
        self.pos = (self.pos + 11) % 12;
        for ch in 0..6 {
            let p = self.pos;
            let h = &mut self.ring[ch];
            h[p] = x[ch];
            h[p+12] = x[ch];
            self.bound = self.bound.max(x[ch].abs());
            self.full_peak = self.full_peak.max(x[ch].abs());
            for phase in PHASE {
                let (mut sum, mut min, mut max) = (0f64, 0f64, 0f64);
                let mut sub = 0f64;
                for (v, c) in h[p..p+12].iter().zip(phase) {
                    sum += *v * c as f64;
                    sub = sub.max(sum - min).max(max - sum);
                    min = min.min(sum);
                    max = max.max(sum);
                }
                self.bound = self.bound.max(sub / 8192.);
                self.full_peak = self.full_peak.max(sum.abs() / 8192.);
            }
        }
    }
    pub(crate) fn push(&mut self, x: [f64; 6]) -> Result<(), String> {
        if x.iter().any(|v|!v.is_finite() || v.abs() > f32::MAX as f64 * 2.) {
            return Err("peak_safe needs finite bounded programme samples".into());
        }
        if self.frames % 4096 == 0 { crate::guard::check(); }
        self.frame(x);
        self.frames = self.frames.checked_add(1).ok_or("peak_safe programme frame overflow")?;
        Ok(())
    }
    pub(crate) fn finish(mut self, ceiling_db: f64) -> Result<PeakSafe, String> {
        if self.frames == 0 || !ceiling_db.is_finite() || !(-24. ..=0.).contains(&ceiling_db) {
            return Err("peak_safe requires a nonempty programme and -24..0 dBTP ceiling".into());
        }
        // The final 11 causal reconstructions see zero padding, exactly as
        // in the delivered-signal meter. No synthetic programme samples.
        for _ in 0..11 { self.frame([0.; 6]); }
        let target=10f64.powf(ceiling_db/20.);
        let l1=PHASE.iter().map(|p|p.iter().map(|&c|(c as i32).abs()).sum::<i32>() as f64/8192.)
            .fold(1f64,f64::max);
        // One entire PCM24 LSB is a conservative bound for both signed
        // quantization and the FLOAT32 cast at |x|<=1. Add the phase L1
        // gain and numerical slack. Keep an extra 0.01 dB implementation
        // margin; this is a finite Annex-2 estimator, not a proof about
        // continuous analogue reconstruction or all external meters.
        let precision_margin=l1/8388608. + 1e-10;
        let conservative_target=target*10f64.powf(-0.01/20.) - precision_margin;
        let gain=if self.bound==0. { 1. } else { (conservative_target/self.bound).min(1.) };
        if !gain.is_finite() || gain < 10f64.powf(-96./20.) {
            return Err("peak_safe requires more than 96 dB attenuation; reduce the authored mix".into());
        }
        Ok(PeakSafe { common_gain: gain, gain_db: 20.*gain.log10(),
            programme_sample_frames:self.frames, raw_programme_true_peak_dbtp:db_peak(self.full_peak),
            raw_all_crops_bound_dbtp:db_peak(self.bound), precision_margin_linear:precision_margin,
            implementation_margin_db:0.01, verification_profile:"ITU-R BS.1770 Annex 2 example 4x FIR + sample peaks",
            pcm_sha256:None })
    }
}
#[derive(Clone, Debug, Serialize)]
pub(crate) struct PeakSafe {
    pub common_gain: f64,
    pub gain_db: f64,
    pub programme_sample_frames: u64,
    pub raw_programme_true_peak_dbtp: Option<f64>,
    pub raw_all_crops_bound_dbtp: Option<f64>,
    pub precision_margin_linear: f64,
    pub implementation_margin_db: f64,
    pub verification_profile: &'static str,
    #[serde(skip_serializing_if="Option::is_none")]
    pub pcm_sha256: Option<String>,
}
fn db_peak(x: f64) -> Option<f64> {
    (x > 0.).then(|| 20. * x.log10())
}
fn lufs(e: f64) -> f64 {
    -0.691 + 10. * e.log10()
}
fn finite(x: f64) -> Option<f64> {
    x.is_finite().then_some(x)
}
fn absolute_gate() -> f64 {
    10f64.powf((-70. + 0.691) / 10.)
}

#[derive(Clone, Debug, Serialize)]
pub(crate) struct Measurements {
    pub sample_frames: u64,
    pub integrated_lufs: Option<f64>,
    pub relative_gate_lufs: Option<f64>,
    pub absolute_gated_blocks: u64,
    pub relative_gated_blocks: u64,
    pub max_momentary_lufs: Option<f64>,
    pub max_short_term_lufs: Option<f64>,
    pub loudness_range_lu: Option<f64>,
    pub loudness_range_recommended: bool,
    pub sample_peak_dbfs: Option<f64>,
    pub true_peak_dbtp: Option<f64>,
    pub sample_peak_dbfs_per_channel: [Option<f64>; 6],
    pub true_peak_dbtp_per_channel: [Option<f64>; 6],
}

pub(crate) struct Meter {
    expected: u64,
    frames: u64,
    filters: [(Biquad, Biquad); 6],
    sub: f64,
    sub_pos: u64,
    blocks_seen: u64,
    ring: [f64; 30],
    ring_pos: usize,
    integrated: Vec<f64>,
    short_term: Vec<f64>,
    max_m: f64,
    max_s: f64,
    hist: [[f64; 24]; 6],
    peak_pos: usize,
    sample_peak: [f64; 6],
    true_peak: [f64; 6],
}
impl Meter {
    pub(crate) fn new(frames: u64) -> Result<Self, String> {
        // At most one f64 per 100 ms gated energy and one per 1 s LRA
        // window. Reserve exactly; no duration-sized sample copy.
        let blocks = usize::try_from((frames / STEP).saturating_sub(3))
            .map_err(|_| "loudness block count overflow")?;
        let short = usize::try_from((frames / SR).saturating_sub(2))
            .map_err(|_| "LRA block count overflow")?;
        let bytes = blocks
            .checked_add(short)
            .and_then(|n| n.checked_mul(size_of::<f64>()))
            .ok_or("loudness meter memory overflow")?;
        crate::audio::reserve_audio(bytes).map_err(|e| e.to_string())?;
        let mut integrated = Vec::new();
        let mut short_term = Vec::new();
        integrated
            .try_reserve_exact(blocks)
            .map_err(|e| format!("loudness energy allocation: {e}"))?;
        short_term
            .try_reserve_exact(short)
            .map_err(|e| format!("short-term energy allocation: {e}"))?;
        Ok(Self {
            expected: frames,
            frames: 0,
            filters: [(Biquad::new(), Biquad::new()); 6],
            sub: 0.,
            sub_pos: 0,
            blocks_seen: 0,
            ring: [0.; 30],
            ring_pos: 0,
            integrated,
            short_term,
            max_m: 0.,
            max_s: 0.,
            hist: [[0.; 24]; 6],
            peak_pos: 0,
            sample_peak: [0.; 6],
            true_peak: [0.; 6],
        })
    }
    fn peak_frame(&mut self, x: [f64; 6]) {
        self.peak_pos = (self.peak_pos + 11) % 12;
        for ch in 0..6 {
            let p = self.peak_pos;
            let h = &mut self.hist[ch];
            let sample = x[ch].abs();
            self.sample_peak[ch] = self.sample_peak[ch].max(sample);
            h[p] = x[ch];
            h[p + 12] = x[ch];
            let h = &h[p..p + 12];
            let mut peak = sample;
            for phase in PHASE {
                let y = h.iter().zip(phase).map(|(s, c)| *s * c as f64).sum::<f64>() / 8192.;
                peak = peak.max(y.abs());
            }
            self.true_peak[ch] = self.true_peak[ch].max(peak);
        }
    }
    pub(crate) fn push(&mut self, x: [f64; 6]) -> Result<(), String> {
        if self.frames == self.expected {
            return Err("surround meter received excess samples".into());
        }
        if x.iter().any(|x| !x.is_finite()) {
            return Err("nonfinite programme PCM".into());
        }
        if self.frames % 4096 == 0 {
            crate::guard::check();
        }
        self.peak_frame(x);
        let mut weighted = 0.;
        for ch in 0..6 {
            if WEIGHTS[ch] == 0. {
                continue;
            } // LFE participates ONLY in peak metering.
            let (pre, rlb) = &mut self.filters[ch];
            let v = rlb.tick(&RLB, pre.tick(&PREF, x[ch]));
            weighted += v * v * WEIGHTS[ch];
        }
        if !weighted.is_finite() {
            return Err("nonfinite loudness energy".into());
        }
        self.sub += weighted;
        self.frames += 1;
        self.sub_pos += 1;
        if self.sub_pos == STEP {
            self.ring[self.ring_pos] = self.sub;
            self.sub = 0.;
            self.sub_pos = 0;
            self.blocks_seen += 1;
            self.ring_pos = (self.ring_pos + 1) % 30;
            let recent = |n: usize| -> f64 {
                (0..n)
                    .map(|j| self.ring[(self.ring_pos + 29 - j) % 30])
                    .sum::<f64>()
                    / (n as f64 * STEP as f64)
            };
            if self.blocks_seen >= 4 {
                let m = recent(4);
                self.max_m = self.max_m.max(m);
                // Keep even the currently sub-gate blocks: a common gain
                // changes membership of the absolute gate, not just level.
                self.integrated.push(m);
            }
            if self.blocks_seen >= 30 {
                let st = recent(30);
                self.max_s = self.max_s.max(st);
                // Tech 3342 short-term distribution at a 1-second hop. Its
                // histogram excludes samples below the absolute -70 step.
                if self.blocks_seen % 10 == 0 && st > absolute_gate() {
                    self.short_term.push(st);
                }
            }
        }
        Ok(())
    }
    pub(crate) fn finish(self) -> Result<Measurements, String> {
        self.finish_with_blocks().map(|(m, _)| m)
    }
    pub(crate) fn finish_with_blocks(mut self) -> Result<(Measurements, Vec<f64>), String> {
        if self.frames != self.expected {
            return Err(format!(
                "surround meter received {} of {} sample frames",
                self.frames, self.expected
            ));
        }
        // The example FIR is causal, so the last 11 input frames have
        // outstanding reconstruction samples. Flush PEAK only; padding
        // integrated/short-term windows would change programme loudness.
        for _ in 0..11 {
            self.peak_frame([0.; 6]);
        }
        let absolute = absolute_gate();
        let (absolute_sum, count) = self
            .integrated
            .iter()
            .filter(|e| **e > absolute)
            .fold((0., 0u64), |(s, n), e| (s + e, n + 1));
        let mean = |v: &[f64]| (!v.is_empty()).then(|| v.iter().sum::<f64>() / v.len() as f64);
        let threshold = (count > 0).then(|| absolute_sum / count as f64 / 10.);
        let (gated_sum, gated_count) = match threshold {
            Some(t) => self
                .integrated
                .iter()
                .filter(|e| **e > absolute && **e > t)
                .fold((0., 0u64), |(s, n), e| (s + e, n + 1)),
            None => (0., 0),
        };
        let loudness = (gated_count > 0).then(|| lufs(gated_sum / gated_count as f64));
        let range = if let Some(mean) = mean(&self.short_term) {
            self.short_term.retain(|&e| e > mean / 100.);
            self.short_term.sort_unstable_by(f64::total_cmp);
            if self.short_term.len() < 2 {
                None
            } else {
                let percentile = |p: f64| {
                    let n = p * (self.short_term.len() - 1) as f64;
                    let i = n.floor() as usize;
                    let u = n - i as f64;
                    lufs(self.short_term[i]) * (1. - u)
                        + lufs(self.short_term[(i + 1).min(self.short_term.len() - 1)]) * u
                };
                Some((percentile(0.95) - percentile(0.10)).max(0.))
            }
        } else {
            None
        };
        Ok((
            Measurements {
                sample_frames: self.frames,
                integrated_lufs: loudness,
                relative_gate_lufs: threshold.map(lufs),
                absolute_gated_blocks: count,
                relative_gated_blocks: gated_count,
                max_momentary_lufs: finite(lufs(self.max_m)),
                max_short_term_lufs: finite(lufs(self.max_s)),
                loudness_range_lu: range,
                loudness_range_recommended: self.frames >= 60 * SR && range.is_some(),
                sample_peak_dbfs: db_peak(self.sample_peak.iter().copied().fold(0., f64::max)),
                true_peak_dbtp: db_peak(self.true_peak.iter().copied().fold(0., f64::max)),
                sample_peak_dbfs_per_channel: self.sample_peak.map(db_peak),
                true_peak_dbtp_per_channel: self.true_peak.map(db_peak),
            },
            self.integrated,
        ))
    }
}

/// Solve the exact *unquantized* gated-energy gain intervals. With uniform
/// gain, all window energies scale by 10^(dB/10). As gain increases, the
/// absolute-gated set grows; its mean (in the original energy domain) falls,
/// so the relative gate's retained set grows monotonically too. Between
/// absolute-gate crossings the loudness is base + gain dB. This avoids a
/// naive iterative target correction skipping discontinuous gate changes.
/// The finite candidate list is only a guide: actual PCM24 remeasurement
/// remains the conformance decision.
pub(crate) fn gain_candidates(
    mut blocks: Vec<f64>,
    target: f64,
    lower: f64,
    upper: f64,
) -> Vec<f64> {
    crate::guard::check();
    // Any block strictly below the attainable absolute gate has no effect on
    // the raw solution. Retain exact nonzero top intervals without a copy.
    blocks.retain(|e| *e > 0. && lufs(*e) + upper >= -70.);
    blocks.sort_unstable_by(|a, b| b.total_cmp(a));
    crate::guard::check();
    let mut best: Vec<(f64, f64)> = Vec::with_capacity(4);
    let mut n = 0usize;
    let mut sum = 0.;
    let mut retained = 0usize;
    let mut retained_sum = 0.;
    while n < blocks.len() {
        if n % 4096 == 0 {
            crate::guard::check();
        }
        // Equal-energy blocks enter the absolute gate together. Never
        // evaluate a nonexistent partially admitted tie group.
        let edge = blocks[n];
        while n < blocks.len() && blocks[n] == edge {
            sum += blocks[n];
            n += 1;
            if n % 4096 == 0 {
                crate::guard::check();
            }
        }
        let rel = sum / n as f64 / 10.;
        while retained < n && blocks[retained] > rel {
            retained_sum += blocks[retained];
            retained += 1;
            if retained % 4096 == 0 {
                crate::guard::check();
            }
        }
        if retained == 0 {
            continue;
        }
        let gate_lo = -70. - lufs(edge);
        let gate_hi = blocks.get(n).map_or(f64::INFINITY, |e| -70. - lufs(*e));
        let lo = lower.max(gate_lo);
        let hi = upper.min(gate_hi);
        if lo > hi {
            continue;
        }
        let base = lufs(retained_sum / retained as f64);
        // Stay off the discontinuity when possible: a few PCM24 LSBs can
        // move a near-threshold block across it. The actual remeasure below
        // checks even a tiny or degenerate feasible gain interval.
        let margin = ((hi - lo) * 0.5).min(0.001);
        let inside_lo = if lo == gate_lo { lo + margin } else { lo };
        let inside_hi = (if hi == gate_hi { hi - margin } else { hi }).max(inside_lo);
        let db = (target - base).clamp(inside_lo, inside_hi);
        let score = (base + db - target).abs();
        if best
            .iter()
            .any(|(_, previous)| (db - previous).abs() < 1e-7)
        {
            continue;
        }
        let idx =
            best.partition_point(|(err, previous)| (*err, previous.abs()) < (score, db.abs()));
        if idx < 4 {
            if best.len() == 4 {
                best.pop();
            }
            best.insert(idx, (score, db));
        }
    }
    best.into_iter().map(|(_, db)| db).collect()
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Mode {
    #[default]
    Analyze,
    Verify,
    NormalizeGain,
    PeakSafe,
}
fn tolerance() -> f64 {
    0.5
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Contract {
    #[serde(default)]
    pub mode: Mode,
    #[serde(default)]
    pub target_lufs: Option<f64>,
    #[serde(default)]
    pub max_true_peak_dbtp: Option<f64>,
    #[serde(default = "tolerance")]
    pub tolerance_lu: f64,
}
impl Contract {
    pub(crate) fn validate(mut self) -> Result<Self, String> {
        if self
            .target_lufs
            .is_some_and(|v| !v.is_finite() || !(-69.9..=0.).contains(&v))
            || self
                .max_true_peak_dbtp
                .is_some_and(|v| !v.is_finite() || !(-24.0..=0.).contains(&v))
            || !self.tolerance_lu.is_finite()
            || !(0.02..=2.).contains(&self.tolerance_lu)
        {
            return Err("surround delivery target_lufs -69.9..0, max_true_peak_dbtp -24..0, tolerance_lu .02..2 required".into());
        }
        match self.mode {
            Mode::Verify if self.target_lufs.is_none() && self.max_true_peak_dbtp.is_none() => {
                return Err("verify needs a loudness or true-peak target".into())
            }
            Mode::PeakSafe if self.target_lufs.is_some() || self.max_true_peak_dbtp.is_none() => {
                return Err("peak_safe needs an explicit max_true_peak_dbtp and no target_lufs; use normalize_gain for LUFS normalization".into())
            }
            Mode::NormalizeGain => {
                if self.target_lufs.is_none() {
                    return Err("normalize_gain needs target_lufs".into());
                }
                self.max_true_peak_dbtp.get_or_insert(-1.);
            }
            _ => {}
        }
        Ok(self)
    }
    pub(crate) fn meets(&self, m: &Measurements) -> Option<bool> {
        if self.target_lufs.is_none() && self.max_true_peak_dbtp.is_none() {
            return None;
        }
        let loud = self.target_lufs.is_none_or(|t| {
            m.integrated_lufs
                .is_some_and(|v| (t - v).abs() <= self.tolerance_lu)
        });
        let peak = self
            .max_true_peak_dbtp
            .is_none_or(|t| m.true_peak_dbtp.is_none_or(|v| v <= t));
        Some(loud && peak)
    }
    pub(crate) fn refusal(&self, m: &Measurements) -> String {
        let show =
            |v: Option<f64>, none: &str| v.map_or_else(|| none.to_owned(), |x| format!("{x:.3}"));
        format!("surround delivery target not met: measured integrated {} LUFS, true peak {} dBTP; requested {} LUFS (+/-{} LU), ceiling {} dBTP. Adjust the authored master/limiter or select analyze.",show(m.integrated_lufs,"unmeasurable"),show(m.true_peak_dbtp,"silent"),show(self.target_lufs,"not specified"),self.tolerance_lu,show(self.max_true_peak_dbtp,"not specified"))
    }
}
#[derive(Debug, Serialize)]
pub(crate) struct Report {
    pub contract: Contract,
    pub gain_db: f64,
    pub target_met: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub before_normalization: Option<Measurements>,
    pub measurements: Measurements,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub peak_safe: Option<PeakSafe>,
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn peak_safe_bound_matches_exhaustive_real_meter_crops() {
        let x=(0..18).map(|i|{
            let a=if i%4<2 {0.69} else {-0.69};
            [a,-a,a*0.5,-a*0.25,0.,0.]
        }).collect::<Vec<_>>();
        let mut bound=CropPeakBound::new();
        for &a in &x{bound.push(a).unwrap();}
        let safe=bound.finish(-3.).unwrap();
        let mut actual_max=-100.;
        for i in 0..x.len() {
            for j in i+1..=x.len(){
                let mut raw=Meter::new((j-i) as u64).unwrap();
                let mut reduced=Meter::new((j-i) as u64).unwrap();
                for &f in &x[i..j] {
                    raw.push(f).unwrap();
                    reduced.push(f.map(|v|(v*safe.common_gain*8388608.).round()/8388608.)).unwrap();
                }
                actual_max=f64::max(actual_max,raw.finish().unwrap().true_peak_dbtp.unwrap());
                assert!(reduced.finish().unwrap().true_peak_dbtp.unwrap() <= -3.);
            }
        }
        assert!((safe.raw_all_crops_bound_dbtp.unwrap()-actual_max).abs()<1e-10);
        assert!(safe.raw_all_crops_bound_dbtp.unwrap()>safe.raw_programme_true_peak_dbtp.unwrap()+0.5);
        assert!((0.0..1.).contains(&safe.common_gain));
        let mut silence=CropPeakBound::new();
        silence.push([0.;6]).unwrap();
        let quiet=silence.finish(-3.).unwrap();
        assert_eq!(quiet.common_gain,1.);
        assert_eq!(quiet.raw_all_crops_bound_dbtp,None);
    }

    fn tone(ch: usize, a: f64, freq: f64, frames: u64) -> Measurements {
        let mut m = Meter::new(frames).unwrap();
        for i in 0..frames {
            let mut x = [0.; 6];
            x[ch] = a * (std::f64::consts::TAU * freq * i as f64 / SR as f64).sin();
            m.push(x).unwrap();
        }
        m.finish().unwrap()
    }
    #[test]
    fn weighting_lfe_exclusion_and_full_loudness_windows() {
        let n = SR * 4;
        let a = 0.125;
        let front = tone(0, a, 1000., n);
        let side = tone(4, a, 1000., n);
        let lfe = tone(3, a, 1000., n);
        // Analytically compute steady-state weighted tone power from transfer
        // function, not the streaming meter's block sums.
        let expect = -0.691
            + 10.
                * (a * a / 2.
                    * (PREF.magnitude(1000., SR as f64) * RLB.magnitude(1000., SR as f64)).powi(2))
                .log10();
        assert!((front.integrated_lufs.unwrap() - expect).abs() < 0.002);
        assert!(
            (side.integrated_lufs.unwrap()
                - front.integrated_lufs.unwrap()
                - 10. * 1.41f64.log10())
            .abs()
                < 1e-10
        );
        assert_eq!(front.absolute_gated_blocks, 37);
        assert_eq!(front.relative_gated_blocks, 37);
        assert!(front.max_short_term_lufs.is_some());
        assert!(!front.loudness_range_recommended);
        assert!(lfe.integrated_lufs.is_none() && lfe.max_momentary_lufs.is_none());
        assert_eq!(lfe.true_peak_dbtp, front.true_peak_dbtp);
        let short = tone(0, a, 1000., STEP * 3 + STEP - 1);
        assert!(short.integrated_lufs.is_none() && short.max_momentary_lufs.is_none());
        assert!(short.true_peak_dbtp.is_some());
    }
    #[test]
    fn gain_candidates_bound_sampled_oracle_across_absolute_gate_jumps() {
        // Independent brute force: scale each window's energy, re-evaluate
        // both gates for EVERY gain. The continuous interval solver should
        // never do worse than a feasible sampled point by more than its
        // deliberate 0.001 dB boundary margin.
        let eval = |energies: &[f64], gain: f64| -> Option<f64> {
            let scaled = energies
                .iter()
                .map(|e| *e * 10f64.powf(gain / 10.))
                .filter(|e| lufs(*e) > -70.)
                .collect::<Vec<_>>();
            if scaled.is_empty() {
                return None;
            }
            let relative = lufs(scaled.iter().sum::<f64>() / scaled.len() as f64) - 10.;
            let final_blocks = scaled
                .iter()
                .filter(|e| lufs(**e) > relative)
                .collect::<Vec<_>>();
            Some(lufs(
                final_blocks.iter().copied().sum::<f64>() / final_blocks.len() as f64,
            ))
        };
        let mut rng = 13241u64;
        for i in 0..150 {
            let mut energies = vec![0.; 3];
            for _ in 0..(5 + i % 45) {
                rng = rng.wrapping_mul(6364136223846793005).wrapping_add(1);
                // Many exact ties, many currently sub-gate blocks, and both
                // very large and very small gates across the gain interval.
                let level = -95. + ((rng >> 32) % 17) as f64 * 3.;
                energies.push(10f64.powf((level + 0.691) / 10.));
            }
            let target = -69.5 + (i % 40) as f64;
            let lower = -24.;
            let upper = 24. - (i % 7) as f64;
            let mut brute = f64::INFINITY;
            for j in 0..=((upper - lower) * 4.) as u64 {
                let gain = lower + j as f64 / 4.;
                if let Some(level) = eval(&energies, gain) {
                    brute = brute.min((level - target).abs());
                }
            }
            if brute.is_finite() {
                let candidates = gain_candidates(energies.clone(), target, lower, upper);
                let best = candidates
                    .iter()
                    .filter_map(|g| eval(&energies, *g))
                    .map(|v| (v - target).abs())
                    .fold(f64::INFINITY, f64::min);
                assert!(
                    best <= brute + 0.0011,
                    "fixture {i}: candidate error {best}, sampled oracle {brute}"
                );
                assert!(
                    candidates.len() <= 4 && candidates.iter().all(|g| (lower..=upper).contains(g))
                );
            }
        }
    }
    #[test]
    fn final_two_samples_require_reconstruction_tail_and_lfe_still_peaks() {
        let mut m = Meter::new(2).unwrap();
        let mut x = [0.; 6];
        x[3] = 0.7;
        m.push(x).unwrap();
        m.push(x).unwrap();
        let r = m.finish().unwrap();
        // Exact published phase's adjacent dominant tap sum, in Q13:
        // (3810+6388)/8192 * .7 occurs AFTER real input sample 1.
        let expected = 0.7f64 * 10198. / 8192.;
        assert!((r.true_peak_dbtp_per_channel[3].unwrap() - 20. * expected.log10()).abs() < 1e-12);
        assert!((r.sample_peak_dbfs.unwrap() - 20. * 0.7f64.log10()).abs() < 1e-12);
        assert_eq!(r.true_peak_dbtp_per_channel[0], None);
        assert!(r.integrated_lufs.is_none());
        assert_eq!(r.sample_frames, 2);
        let rule = Contract {
            mode: Mode::Verify,
            target_lufs: None,
            max_true_peak_dbtp: Some(-2.),
            tolerance_lu: 0.5,
        };
        assert_eq!(
            rule.meets(&r),
            Some(false),
            "sample-only gate would have accepted this"
        );
    }
    #[test]
    fn relative_gate_exact_near_threshold_and_reject_partial_pcm() {
        // Independently known energies: 1e-2, 1e-3, 1e-4 above absolute gate.
        // Absolute-gated mean=.0037, relative threshold=.00037. Third block
        // excluded (not rounded into a bin); final power mean=.0055.
        let mut m = Meter::new(0).unwrap();
        m.integrated = vec![1e-2, 1e-3, 1e-4];
        let r = m.finish().unwrap();
        assert_eq!(r.absolute_gated_blocks, 3);
        assert_eq!(r.relative_gated_blocks, 2);
        assert!((r.integrated_lufs.unwrap() - lufs(0.0055)).abs() < 1e-12);
        assert!(Meter::new(1).unwrap().finish().is_err());
        let mut m = Meter::new(0).unwrap();
        assert!(m.push([0.; 6]).is_err());
    }
}
