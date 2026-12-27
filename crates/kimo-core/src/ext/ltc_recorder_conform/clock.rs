//! Exact measured affine recorder map; integer position arithmetic and a
//! shared, bandlimited interpolated polyphase kernel for all program channels.
use crate::editorial::ltc::Lock;
use serde::Serialize;
const MAX_PPM: i128 = 2000;
const PHASES: usize = 2048;
const RADIUS: usize = 48;
const TAPS: usize = 2 * RADIUS;
#[derive(Clone, Serialize)]
pub(super) struct Clock {
    /// Native recorded sample coordinate = output sample * numerator / denominator.
    pub numerator: i64,
    pub denominator: i64,
    pub input_frames: usize,
    pub output_frames: usize,
    pub observed_span_samples: i64,
    pub nominal_span_numerator: i64,
    pub nominal_span_denominator: i64,
    pub max_residual_numerator: i64,
    pub max_residual_denominator: i64,
    pub leading_unmeasured_samples: i64,
    pub trailing_unmeasured_samples: i64,
    pub measured_drift_ppm: f64,
    pub output_duration_residual_numerator: i64,
}
fn gcd(mut a: i128, mut b: i128) -> i128 {
    while b != 0 {
        (a, b) = (b, a % b);
    }
    a
}
impl Clock {
    pub fn fit(l: &Lock, frames: usize) -> Result<Self, String> {
        if l.midnight_wraps != 0 || l.words.len() < 80 || l.measured_samples != frames {
            return Err(
                "recorder conform needs one unambiguous same-day LTC run of at least 80 codewords"
                    .into(),
            );
        }
        let first = &l.words[0];
        let last = l.words.last().unwrap();
        let k = l.words.len() as i128 - 1;
        let nominal = k * 48000 * l.rate.den as i128;
        let rate = l.rate.num as i128;
        let observed = (last.codeword_start_sample - first.codeword_start_sample) as i128;
        if observed <= 0 || (observed * rate - nominal).abs() * 1_000_000 > nominal * MAX_PPM {
            return Err("measured recorder clock drift exceeds supported +/-2000 ppm".into());
        }
        let dev = (observed * rate - nominal).abs();
        if dev != 0 && dev < 4 * rate {
            return Err("recorder drift is below the four-sample endpoint evidence resolution; do not guess a correction".into());
        }
        let one_word = (48000 * l.rate.den + l.rate.num - 1) / l.rate.num;
        let leading = first.codeword_start_sample;
        let trailing = frames as i64 - last.codeword_end_sample_exclusive;
        if !(0..=2 * one_word).contains(&leading) || !(0..=2 * one_word).contains(&trailing) {
            return Err("LTC coverage does not reach both take edges within two codewords; split or recover the recording rather than extrapolate".into());
        }
        let origin = first.codeword_start_sample as i128;
        let mut residual = 0i128;
        for (i, w) in l.words.iter().enumerate() {
            if w.day_frame - first.day_frame != i as i64 {
                return Err("ambiguous LTC word ordinal".into());
            }
            for (measured, j) in [
                (w.codeword_start_sample, i),
                (w.codeword_end_sample_exclusive, i + 1),
            ] {
                residual =
                    residual.max(((measured as i128 - origin) * k - j as i128 * observed).abs());
            }
        }
        if residual > 2 * k {
            return Err("affine recorder clock leaves more than two native samples of residual; nonconstant drift or discontinuity unsupported".into());
        }
        let divisor = gcd(observed * rate, nominal);
        let n = observed * rate / divisor;
        let d = nominal / divisor;
        let extent = frames as i128 * d;
        let count = (extent + n / 2) / n;
        Ok(Self {
            numerator: n as i64,
            denominator: d as i64,
            input_frames: frames,
            output_frames: usize::try_from(count).map_err(|_| "output sample count overflow")?,
            observed_span_samples: observed as i64,
            nominal_span_numerator: nominal as i64,
            nominal_span_denominator: rate as i64,
            max_residual_numerator: residual as i64,
            max_residual_denominator: k as i64,
            leading_unmeasured_samples: leading,
            trailing_unmeasured_samples: trailing,
            measured_drift_ppm: (observed * rate - nominal) as f64 * 1e6 / nominal as f64,
            output_duration_residual_numerator: (count * n - extent) as i64,
        })
    }
}
pub(super) struct Kernel {
    q: Vec<f64>,
}
impl Kernel {
    pub fn new(clock: &Clock) -> Result<Self, String> {
        // Exact unity retains every native value. Other rates are filtered
        // with a 96-tap 4-term Blackman-Harris window. Passband supports
        // production audio; guard band below Nyquist suppresses aliasing.
        if clock.numerator == clock.denominator {
            return Ok(Self { q: vec![] });
        }
        crate::resource_limits::reserve((PHASES + 1) * TAPS * 8)?;
        let cutoff = 0.94 / (clock.numerator as f64 / clock.denominator as f64).max(1.);
        let mut q = Vec::with_capacity((PHASES + 1) * TAPS);
        for phase in 0..=PHASES {
            crate::guard::check();
            let start = q.len();
            let u = phase as f64 / PHASES as f64;
            for j in 0..TAPS {
                let x = j as f64 + 1. - RADIUS as f64 - u;
                let p = std::f64::consts::PI * x;
                let w = p / RADIUS as f64;
                let window = 0.35875
                    + 0.48829 * w.cos()
                    + 0.14128 * (2. * w).cos()
                    + 0.01168 * (3. * w).cos();
                let t = p * cutoff;
                q.push(if t == 0. {
                    cutoff * window
                } else {
                    cutoff * window * t.sin() / t
                });
            }
            let norm = q[start..].iter().sum::<f64>();
            for v in &mut q[start..] {
                *v /= norm;
            }
        }
        Ok(Self { q })
    }
    pub fn sample(&self, clock: &Clock, pcm: &[f32], channels: usize, frame: usize) -> [f32; 2] {
        if self.q.is_empty() {
            let i = frame * channels;
            return [pcm[i], if channels == 2 { pcm[i + 1] } else { 0. }];
        }
        let den = clock.denominator as i128;
        let pos = frame as i128 * clock.numerator as i128;
        let base = (pos / den) as i64;
        let phase = (pos % den) * PHASES as i128;
        let step = (phase / den) as usize;
        let u = (phase % den) as f64 / den as f64;
        let mut out = [0f64; 2];
        for j in 0..TAPS {
            let q0 = self.q[step * TAPS + j];
            let q1 = self.q[(step + 1) * TAPS + j];
            let w = q0 + (q1 - q0) * u;
            // Extend recorded endpoint values only for missing FIR support;
            // do not invent new audio records or extrapolate a new clock.
            let i = (base + 1 - RADIUS as i64 + j as i64).clamp(0, clock.input_frames as i64 - 1)
                as usize
                * channels;
            out[0] += w * pcm[i] as f64;
            if channels == 2 {
                out[1] += w * pcm[i + 1] as f64;
            }
        }
        [out[0] as f32, out[1] as f32]
    }
}
