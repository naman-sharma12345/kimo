//! Feed-forward linked compressor on the exact native 48 kHz bus clock.
//! Static soft knee and smoothed log-domain reduction follow the familiar
//! audio dynamics design; future-window peak hold is explicitly defined here.
use crate::audio::surround_graph::{Compressor, Detector};
use std::collections::VecDeque;

const RATE: f64 = 48000.;
fn samples(ms: f64) -> usize {
    (ms * RATE / 1000.).round() as usize
}
fn alpha(ms: f64) -> f64 {
    // Time constant: after one tau, 1-exp(-1) of the dB step is reached.
    if ms == 0. {
        1.
    } else {
        -(-1000. / (ms * RATE)).exp_m1()
    }
}
fn reduction(c: &Compressor, power: f64) -> f64 {
    if power <= 0. || c.ratio == 1. {
        return 0.;
    }
    let x = 10. * power.log10() - c.threshold_db;
    let slope = 1. - 1. / c.ratio;
    let half = c.knee_db * 0.5;
    if x <= -half {
        0.
    } else if x >= half {
        slope * x
    } else {
        slope * (x + half).powi(2) / (2. * c.knee_db)
    }
}

/// Sliding rectangular RMS, separately measured per selected speaker; use
/// the strongest speaker to drive the common gain. No channel-count boost
/// or cancellation between different speaker signals. Fixed window is
/// zero-padded before programme origin.
struct Power {
    select: [bool; 6],
    ring: Vec<[f64; 6]>,
    pos: usize,
    sum: [f64; 6],
    carry: [f64; 6],
}
impl Power {
    fn new(c: &Compressor, rms: usize) -> Result<Self, String> {
        let mut ring = Vec::new();
        ring.try_reserve_exact(rms)
            .map_err(|e| format!("compressor RMS allocation: {e}"))?;
        ring.resize(rms, [0.; 6]);
        let mut select = [false; 6];
        for s in &c.detector_speakers {
            select[*s as usize] = true;
        }
        Ok(Self {
            select,
            ring,
            pos: 0,
            sum: [0.; 6],
            carry: [0.; 6],
        })
    }
    fn add(&mut self, ch: usize, v: f64) {
        // Compensated additions avoid decay/pumping from accumulated
        // floating-point cancellation in a very long moving window.
        let y = v - self.carry[ch];
        let t = self.sum[ch] + y;
        self.carry[ch] = (t - self.sum[ch]) - y;
        self.sum[ch] = t;
    }
    fn push(&mut self, x: [f32; 6]) -> f64 {
        let power = std::array::from_fn(|ch| {
            if self.select[ch] {
                (x[ch] as f64).powi(2)
            } else {
                0.
            }
        });
        if self.ring.is_empty() {
            return power.into_iter().fold(0., f64::max);
        }
        let old = self.ring[self.pos];
        self.ring[self.pos] = power;
        for ch in 0..6 {
            self.add(ch, -old[ch]);
            self.add(ch, power[ch]);
        }
        self.pos = (self.pos + 1) % self.ring.len();
        // Rebase once per window (amortized constant work), including
        // exact silence after a loud transient has left the ring.
        if self.pos == 0 {
            self.sum = [0.; 6];
            self.carry = [0.; 6];
            for i in 0..self.ring.len() {
                if i % 4096 == 0 {
                    crate::guard::check();
                }
                let p = self.ring[i];
                for ch in 0..6 {
                    self.add(ch, p[ch]);
                }
            }
        }
        self.sum.iter().copied().fold(0., f64::max) / self.ring.len() as f64
    }
}

pub(super) struct Dynamics<'a> {
    c: &'a Compressor,
    power: Power,
    look: u64,
    next: u64,
    index: u64,
    window: VecDeque<(u64, f64)>,
    frames: u64,
    attack: f64,
    release: f64,
    applied: f64,
}
impl<'a> Dynamics<'a> {
    pub(super) fn new(c: &'a Compressor, frames: u64) -> Result<Self, String> {
        c.validate()?;
        let look = samples(c.lookahead_ms);
        let rms = if c.detector == Detector::Rms {
            samples(c.rms_ms)
        } else {
            0
        };
        // Both buffers are explicitly reserved together. Maximum lookahead
        // 4800 frames and RMS window 48000 frames; independent of programme length.
        let bytes = rms
            .checked_mul(size_of::<[f64; 6]>())
            .and_then(|v| v.checked_add((look + 1) * size_of::<(u64, f64)>()))
            .ok_or("compressor buffer overflow")?;
        crate::audio::reserve_audio(bytes).map_err(|e| e.to_string())?;
        let mut window = VecDeque::new();
        window
            .try_reserve_exact(look + 1)
            .map_err(|e| format!("compressor lookahead allocation: {e}"))?;
        Ok(Self {
            c,
            power: Power::new(c, rms)?,
            look: look as u64,
            next: 0,
            index: 0,
            window,
            frames,
            attack: alpha(c.attack_ms),
            release: alpha(c.release_ms),
            applied: 0.,
        })
    }
    pub(super) fn next_gain(
        &mut self,
        mut read: impl FnMut() -> Result<[f32; 6], String>,
    ) -> Result<f64, String> {
        let i = self.index;
        if i >= self.frames {
            return Err("compressor received excess program samples".into());
        }
        // The key's desired reduction peaks over [i,i+lookahead] inclusive.
        // Monotone queue retains the future maximum in O(1) amortized time.
        while self.window.front().is_some_and(|(j, _)| *j < i) {
            self.window.pop_front();
        }
        while self.next < (i + self.look + 1).min(self.frames) {
            if self.next % 4096 == 0 {
                crate::guard::check();
            }
            let x = read()?;
            let reduction = reduction(self.c, self.power.push(x));
            while self.window.back().is_some_and(|(_, v)| *v <= reduction) {
                self.window.pop_back();
            }
            self.window.push_back((self.next, reduction));
            self.next += 1;
        }
        let wanted = self.window.front().ok_or("compressor lookahead lost")?.1;
        let a = if wanted > self.applied {
            self.attack
        } else {
            self.release
        };
        self.applied += a * (wanted - self.applied);
        self.index += 1;
        let g = 10f64.powf((self.c.makeup_db - self.applied) / 20.);
        if g.is_finite() {
            Ok(g)
        } else {
            Err("non-finite compressor gain".into())
        }
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    // Direct, deliberately slow reference: independently calculate each
    // RMS window and each lookahead maximum, using the dB OUTPUT curve.
    pub(crate) fn oracle(c: &Compressor, key: &[[f32; 6]]) -> Vec<f64> {
        let n = key.len();
        let rms = (c.rms_ms * 48.).round() as usize;
        let look = (c.lookahead_ms * 48.).round() as usize;
        let desired: Vec<f64> = (0..n)
            .map(|i| {
                let power = c
                    .detector_speakers
                    .iter()
                    .map(|ch| {
                        let k = *ch as usize;
                        match c.detector {
                            Detector::Peak => (key[i][k] as f64).powi(2),
                            Detector::Rms => {
                                key[(i + 1).saturating_sub(rms)..=i]
                                    .iter()
                                    .map(|x| (x[k] as f64).powi(2))
                                    .sum::<f64>()
                                    / rms as f64
                            }
                        }
                    })
                    .fold(0., f64::max);
                if power == 0. {
                    return 0.;
                }
                let input = 10. * power.log10();
                let x = input - c.threshold_db;
                let output = if x <= -c.knee_db / 2. {
                    input
                } else if x >= c.knee_db / 2. {
                    c.threshold_db + x / c.ratio
                } else {
                    input + (1. / c.ratio - 1.) * (x + c.knee_db / 2.).powi(2) / (2. * c.knee_db)
                };
                input - output
            })
            .collect();
        let mut state = 0.;
        (0..n)
            .map(|i| {
                let v = desired[i..(i + look + 1).min(n)]
                    .iter()
                    .copied()
                    .fold(0., f64::max);
                let millis = if v > state { c.attack_ms } else { c.release_ms };
                let a = if millis == 0. {
                    0.
                } else {
                    (-1. / (48. * millis)).exp()
                };
                state = a * state + (1. - a) * v;
                10f64.powf((c.makeup_db - state) / 20.)
            })
            .collect()
    }
    #[test]
    fn peak_rms_knee_lookahead_and_speaker_selection_match_scalar_oracle() {
        let key: Vec<[f32; 6]> = (0..8800)
            .map(|i| {
                let mut x = [0.; 6];
                if (1900..2700).contains(&i) || (4900..6100).contains(&i) {
                    x[0] = 0.5;
                }
                if (3500..3800).contains(&i) {
                    x[2] = 0.13;
                }
                if i == 7000 || i == 8799 {
                    x[1] = 0.7;
                }
                x[3] = 1.4; // not in default detector, including LFE-only intervals
                x
            })
            .collect();
        for detector in [Detector::Peak, Detector::Rms] {
            let c = Compressor {
                threshold_db: -18.,
                ratio: 3.7,
                knee_db: 6.,
                attack_ms: 4.,
                release_ms: 30.,
                lookahead_ms: 3.75,
                detector,
                rms_ms: 7.,
                makeup_db: 1.2,
                ..Default::default()
            };
            let expected = oracle(&c, &key);
            let mut d = Dynamics::new(&c, key.len() as u64).unwrap();
            let mut i = 0;
            for (n, want) in expected.into_iter().enumerate() {
                let got = d
                    .next_gain(|| {
                        let x = key[i];
                        i += 1;
                        Ok(x)
                    })
                    .unwrap();
                assert!(
                    (got - want).abs() < 1e-10,
                    "{detector:?} frame {n}, got {got} expected {want}"
                );
            }
            assert_eq!(i, key.len());
            assert!(d.next_gain(|| Ok([0.; 6])).is_err());
        }
    }
    #[test]
    fn rms_and_lookahead_buffers_respect_tiny_session_budget() {
        let c = Compressor {
            detector: Detector::Rms,
            rms_ms: 1000.,
            lookahead_ms: 100.,
            ..Default::default()
        };
        let mut limits = crate::resource_limits::current();
        limits.memory_bytes = 32 * 1024;
        let _scope = crate::resource_limits::install(limits);
        assert!(Dynamics::new(&c, 48000).is_err());
    }
    #[test]
    fn exact_lookahead_extent_and_ratio_at_instant_settings() {
        let c = Compressor {
            threshold_db: -20.,
            ratio: 2.,
            knee_db: 0.,
            attack_ms: 0.,
            release_ms: 0.,
            lookahead_ms: 2.,
            ..Default::default()
        };
        let mut d = Dynamics::new(&c, 300).unwrap();
        let mut i = 0;
        for n in 0..300 {
            let g = d
                .next_gain(|| {
                    let v = if i == 200 {
                        [1., 0., 0., 0., 0., 0.]
                    } else {
                        [0.; 6]
                    };
                    i += 1;
                    Ok(v)
                })
                .unwrap();
            let want = if (104..=200).contains(&n) {
                10f64.powf(-10. / 20.)
            } else {
                1.
            };
            assert!((g - want).abs() < 1e-12);
        }
    }
}
