//! Strict forward 80-bit longitudinal SMPTE clock recovery on a native 48 kHz
//! PCM sample lattice. No signal generation, resampling, guessed video rate,
//! or interpolation of missing timecode words. See SMPTE ST 12-1 §9.2/9.3.
use serde::Serialize;
use std::collections::VecDeque;
const SR: i64 = 48_000;
const MIN_WORDS: usize = 8;
const MAX_SAMPLES: usize = 60 * SR as usize;
const SYNC: [bool; 16] = [
    false, false, true, true, true, true, true, true, true, true, true, true, true, true, false,
    true,
];
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct Rate {
    pub num: i64,
    pub den: i64,
    pub nominal: i64,
    pub drop: bool,
}
impl Rate {
    pub(crate) fn new(num: i64, den: i64, drop: bool) -> Result<Self, String> {
        let nominal=match(num,den){(24,1)|(24_000,1001)=>24,(25,1)=>25,(30,1)|(30_000,1001)=>30,_=>return Err("LTC requires explicit canonical 24,25,30,24000/1001 or 30000/1001 rate; high-rate paired-field LTC unsupported".into())};
        if drop && (num, den) != (30_000, 1001) {
            return Err("LTC drop-frame requires 30000/1001 rate".into());
        }
        Ok(Self {
            num,
            den,
            nominal,
            drop,
        })
    }
    fn word_samples(self) -> f64 {
        SR as f64 * self.den as f64 / self.num as f64
    }
    fn day_words(self) -> i64 {
        self.nominal * 86400 - if self.drop { 2 * (24 * 60 - 24 * 6) } else { 0 }
    }
    fn ordinal(self, h: i64, m: i64, s: i64, f: i64) -> Result<i64, String> {
        if h >= 24 || m >= 60 || s >= 60 || f >= self.nominal || f < 0 {
            return Err("LTC BCD value outside declared frame rate/time address".into());
        }
        if self.drop && m % 10 != 0 && s == 0 && f < 2 {
            return Err("invalid skipped LTC drop-frame time address".into());
        }
        let minutes = h * 60 + m;
        Ok((h * 3600 + m * 60 + s) * self.nominal + f
            - if self.drop {
                2 * (minutes - minutes / 10)
            } else {
                0
            })
    }
}
#[derive(Clone, Copy, Debug)]
struct Bit {
    one: bool,
    start: i64,
    end: i64,
}
#[derive(Clone, Debug, Serialize)]
pub(crate) struct Word {
    pub label: String,
    pub day_frame: i64,
    pub codeword_start_sample: i64,
    pub codeword_end_sample_exclusive: i64,
    pub polarity_even_zeroes: bool,
}
#[derive(Clone, Debug, Serialize)]
pub(crate) struct Lock {
    pub rate: Rate,
    pub words: Vec<Word>,
    pub measured_samples: usize,
    pub coverage: f64,
    pub peak_to_peak: f64,
    pub measured_clock_drift_ppm: f64,
    pub max_phase_residual_samples: f64,
    pub sample_stable: bool,
    pub midnight_wraps: usize,
    pub phase_sample_numerator: i64,
    pub phase_sample_denominator: i64,
}
impl Lock {
    /// Relative LTC time coordinate of a clip's source in-point, as exact
    /// rational 48k samples. Positive delay means the observed LTC transition
    /// arrived late relative to the chosen physical reference; subtract it
    /// from observed source edge, hence add it to the source time coordinate.
    pub(crate) fn clock_at(
        &self,
        in_sample: i64,
        signal_delay_samples: i64,
    ) -> Result<i128, String> {
        if !self.sample_stable || self.midnight_wraps != 0 {
            return Err("LTC timing drift or midnight rollover makes automatic sample alignment ambiguous; conform/calibrate or select a stable same-day window".into());
        }
        Ok(
            (in_sample as i128 + signal_delay_samples as i128) * self.rate.num as i128
                - self.phase_sample_numerator as i128,
        )
    }
}
fn levels(data: &[f32]) -> Result<(f64, f64), String> {
    let mut lo = f32::INFINITY;
    let mut hi = f32::NEG_INFINITY;
    for (i, &x) in data.iter().enumerate() {
        if i % 65536 == 0 {
            crate::guard::check()
        }
        if !x.is_finite() {
            return Err("nonfinite LTC PCM sample".into());
        }
        lo = lo.min(x);
        hi = hi.max(x);
    }
    let spread = f64::from(hi) - f64::from(lo);
    if !spread.is_finite() || spread < 0.02 {
        return Err("LTC channel has insufficient signal swing".into());
    }
    // A fixed histogram yields deterministic robust tenth/ninetieth percentiles
    // without an additional source-length PCM allocation or sort.
    const N: usize = 2048;
    let mut counts = [0usize; N];
    for (i, &x) in data.iter().enumerate() {
        if i % 65536 == 0 {
            crate::guard::check()
        }
        let b = (((f64::from(x) - f64::from(lo)) / spread) * (N - 1) as f64)
            .round()
            .clamp(0., (N - 1) as f64) as usize;
        counts[b] += 1;
    }
    let quantile = |target: usize| {
        let mut cumulative = 0;
        for (i, n) in counts.iter().enumerate() {
            cumulative += n;
            if cumulative > target {
                return f64::from(lo) + spread * i as f64 / (N - 1) as f64;
            }
        }
        f64::from(hi)
    };
    let a = quantile(data.len() / 10);
    let b = quantile(data.len() * 9 / 10);
    if b - a < 0.02 {
        return Err("LTC channel has insufficient sustained two-level swing".into());
    }
    Ok((a, b))
}
fn edges(data: &[f32], first: i64, low: f64, high: f64) -> Vec<i64> {
    let center = (low + high) * 0.5;
    let margin = (high - low) * 0.12;
    let mut state = None;
    let mut prior_side = None;
    let mut crossing = None;
    let mut result = Vec::new();
    for (i, &x) in data.iter().enumerate() {
        if i % 65536 == 0 {
            crate::guard::check()
        }
        let x = f64::from(x);
        let side = x >= center;
        if prior_side.is_some_and(|p| p != side) {
            crossing = Some((side, i));
        }
        prior_side = Some(side);
        let stable = if x >= center + margin {
            Some(true)
        } else if x <= center - margin {
            Some(false)
        } else {
            None
        };
        if let Some(new) = stable {
            if state.is_some_and(|old| old != new) {
                let pos = crossing
                    .filter(|(s, _)| *s == new)
                    .map(|(_, q)| q)
                    .unwrap_or(i);
                let edge = first + pos as i64;
                if result.last().is_none_or(|last| edge > *last) {
                    result.push(edge);
                }
            }
            state = Some(new);
        }
    }
    result
}
fn read_bits(bits: &VecDeque<Bit>, offset: usize, count: usize) -> i64 {
    (0..count)
        .map(|i| if bits[offset + i].one { 1 << i } else { 0 })
        .sum()
}
fn word(bits: &VecDeque<Bit>, rate: Rate) -> Result<Option<Word>, String> {
    if bits.len() != 80 || !SYNC.iter().enumerate().all(|(i, v)| bits[64 + i].one == *v) {
        return Ok(None);
    }
    let first = bits[0].start;
    let end = bits[79].end;
    if ((end - first) as f64 - rate.word_samples()).abs() > 3.0 {
        return Err("LTC sync word has wrong physical codeword period for declared rate".into());
    }
    let fu = read_bits(bits, 0, 4);
    let ft = read_bits(bits, 8, 2);
    let su = read_bits(bits, 16, 4);
    let st = read_bits(bits, 24, 3);
    let mu = read_bits(bits, 32, 4);
    let mt = read_bits(bits, 40, 3);
    let hu = read_bits(bits, 48, 4);
    let ht = read_bits(bits, 56, 2);
    if [fu, su, mu, hu].iter().any(|v| *v > 9) || st > 5 || mt > 5 || ht > 2 {
        return Err("LTC sync word contains invalid BCD digits".into());
    }
    // Bit10 is a drop flag only on the 30-frame word system. Unused bits
    // in 24/25-frame words are not a drop-frame declaration.
    if rate.nominal == 30 && bits[10].one != rate.drop {
        return Err("recorded LTC drop-frame flag differs from explicit declared mode".into());
    }
    let (h, m, s, f) = (ht * 10 + hu, mt * 10 + mu, st * 10 + su, ft * 10 + fu);
    let frame = rate.ordinal(h, m, s, f)?;
    let delim = if rate.drop { ';' } else { ':' };
    Ok(Some(Word {
        label: format!("{h:02}:{m:02}:{s:02}{delim}{f:02}"),
        day_frame: frame,
        codeword_start_sample: first,
        codeword_end_sample_exclusive: end,
        polarity_even_zeroes: bits.iter().filter(|b| !b.one).count() % 2 == 0,
    }))
}
pub(crate) fn decode(data: &[f32], first: i64, rate: Rate) -> Result<Lock, String> {
    if first < 0
        || data.len() < SR as usize / 2
        || data.len() > MAX_SAMPLES
        || first.checked_add(data.len() as i64).is_none()
    {
        return Err("LTC read needs 0.5..60 seconds on a bounded native sample clock".into());
    }
    let (low, high) = levels(data)?;
    let transitions = edges(data, first, low, high);
    let half = rate.word_samples() / 160.;
    let tolerance = (half * 0.22).max(2.0);
    let classify = |n: i64| {
        if (n as f64 - half).abs() <= tolerance {
            1
        } else if (n as f64 - 2. * half).abs() <= tolerance {
            2
        } else {
            0
        }
    };
    let mut bits = VecDeque::with_capacity(80);
    let mut words = Vec::new();
    let mut i = 0usize;
    let mut invalid_word: Option<String> = None;
    while i + 1 < transitions.len() {
        if i % 65536 == 0 {
            crate::guard::check()
        }
        let period = classify(transitions[i + 1] - transitions[i]);
        let (one, step) = if period == 2 {
            (false, 1)
        } else if period == 1
            && i + 2 < transitions.len()
            && classify(transitions[i + 2] - transitions[i + 1]) == 1
        {
            (true, 2)
        } else {
            bits.clear();
            i += 1;
            continue;
        };
        if bits.len() == 80 {
            bits.pop_front();
        }
        bits.push_back(Bit {
            one,
            start: transitions[i],
            end: transitions[i + step],
        });
        i += step;
        match word(&bits, rate) {
            Ok(Some(w)) => words.push(w),
            Ok(None) => {}
            Err(e) => {
                invalid_word = Some(e);
                bits.clear();
            }
        }
    }
    if let Some(e) = invalid_word {
        return Err(e);
    }
    if words.len() < MIN_WORDS {
        return Err("no confident continuous forward LTC lock (need at least eight valid consecutive codewords)".into());
    }
    let mut wraps = 0usize;
    let mut prior = &words[0];
    for next in &words[1..] {
        let successor = (prior.day_frame + 1) % rate.day_words();
        if next.day_frame != successor
            || next.codeword_start_sample != prior.codeword_end_sample_exclusive
        {
            return Err("discontinuous or competing LTC codeword runs; select one continuous verified recording window".into());
        }
        if successor == 0 {
            wraps += 1;
        }
        prior = next;
    }
    let a = &words[0];
    let b = words.last().unwrap();
    let coverage =
        (b.codeword_end_sample_exclusive - a.codeword_start_sample) as f64 / data.len() as f64;
    if coverage < 0.70 {
        return Err("LTC valid run covers less than 70% of selected source window; choose a continuous clock region".into());
    }
    // Each observed transition is an exact recorded integer sample. Fit a
    // robust phase on the declared rational clock via median intercept; this
    // is not resampling, analog sub-sample estimation or guessing timecode.
    let mut offsets: Vec<i128> = words
        .iter()
        .enumerate()
        .map(|(i, w)| {
            w.codeword_start_sample as i128 * rate.num as i128
                - (a.day_frame as i128 + i as i128) * SR as i128 * rate.den as i128
        })
        .collect();
    offsets.sort_unstable();
    let phase = offsets[offsets.len() / 2];
    let residual = offsets
        .iter()
        .map(|v| (*v - phase).abs() as f64 / rate.num as f64)
        .fold(0., f64::max);
    let elapsed = (b.codeword_start_sample - a.codeword_start_sample) as f64;
    let expected = (words.len() - 1) as f64 * rate.word_samples();
    let drift = (elapsed / expected - 1.) * 1e6;
    let stable = residual <= 2.0;
    Ok(Lock {
        rate,
        words,
        measured_samples: data.len(),
        coverage,
        peak_to_peak: high - low,
        measured_clock_drift_ppm: drift,
        max_phase_residual_samples: residual,
        sample_stable: stable,
        midnight_wraps: wraps,
        phase_sample_numerator: i64::try_from(phase)
            .map_err(|_| "LTC phase exceeds signed sample range")?,
        phase_sample_denominator: rate.num,
    })
}
