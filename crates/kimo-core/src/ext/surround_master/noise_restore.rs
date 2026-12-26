//! Learn an explicit stationary noise print and apply a common six-channel
//! spectral attenuation mask. Centered offline WOLA aligns every PCM sample;
//! no phase rotation, source hallucination or independent channel gain drift.
use crate::audio::surround_graph::NoiseRestore;
use rustfft::{num_complex::Complex, Fft, FftPlanner};
use std::sync::Arc;

type Frame = [f32; 6];
type ReaderResult = Result<Frame, String>;
const SR: f64 = 48000.;

struct Stft {
    n: usize,
    hop: usize,
    window: Vec<f64>,
    norm: Vec<f64>,
    forward: Arc<dyn Fft<f64>>,
    inverse: Arc<dyn Fft<f64>>,
    scratch: Vec<Complex<f64>>,
    spec: [Vec<Complex<f64>>; 6],
}
impl Stft {
    fn new(n: usize) -> Result<Self, String> {
        // Conservative bounded reservation covers six spectra, planner/
        // scratch, input and OLA frames, window/profile/gain work arrays.
        // n is validated in the fixed 512..8192 set before this call.
        let bytes = n
            .checked_mul(1024)
            .ok_or("noise restoration buffer overflow")?;
        crate::audio::reserve_audio(bytes).map_err(|e| e.to_string())?;
        let hop = n / 4;
        let window: Vec<f64> = (0..n)
            .map(|i| {
                (0.5 - 0.5 * (std::f64::consts::TAU * i as f64 / n as f64).cos())
                    .max(0.)
                    .sqrt()
            })
            .collect();
        // Every output has all four overlap contributions, including the
        // zero-supported boundary frames. Normalize the actual product of
        // analysis and synthesis windows, not an assumed COLA constant.
        let norm = (0..hop)
            .map(|i| (0..4).map(|j| window[i + j * hop].powi(2)).sum())
            .collect();
        let mut planner = FftPlanner::<f64>::new();
        let forward = planner.plan_fft_forward(n);
        let inverse = planner.plan_fft_inverse(n);
        let scratch = vec![
            Complex::ZERO;
            forward
                .get_inplace_scratch_len()
                .max(inverse.get_inplace_scratch_len())
        ];
        Ok(Self {
            n,
            hop,
            window,
            norm,
            forward,
            inverse,
            scratch,
            spec: std::array::from_fn(|_| vec![Complex::ZERO; n]),
        })
    }
    fn analyse(&mut self, x: &[Frame], selected: [bool; 6]) -> Result<(), String> {
        for ch in 0..6 {
            if !selected[ch] {
                continue;
            }
            for (i, z) in self.spec[ch].iter_mut().enumerate() {
                *z = Complex::new(x[i][ch] as f64 * self.window[i], 0.);
            }
            self.forward
                .process_with_scratch(&mut self.spec[ch], &mut self.scratch);
            if self.spec[ch]
                .iter()
                .any(|z| !z.re.is_finite() || !z.im.is_finite())
            {
                return Err("non-finite noise restoration spectrum".into());
            }
        }
        Ok(())
    }
    fn power(&self, selected: [bool; 6], out: &mut [f64]) {
        let count = selected.iter().filter(|v| **v).count() as f64;
        for (bin, v) in out.iter_mut().enumerate() {
            *v = (0..6)
                .filter(|&ch| selected[ch])
                .map(|ch| self.spec[ch][bin].norm_sqr())
                .sum::<f64>()
                / count;
        }
    }
    fn synthesize(&mut self, mask: &[f64], overlap: &mut [[f64; 6]]) {
        for ch in 0..6 {
            let s = &mut self.spec[ch];
            for (i, z) in s.iter_mut().enumerate() {
                // Real, symmetric nonnegative gain: no per-speaker phase
                // rotation or differential spectral masking.
                *z *= mask[i.min(self.n - i)];
            }
            self.inverse.process_with_scratch(s, &mut self.scratch);
            for i in 0..self.n {
                overlap[i][ch] += s[i].re * self.window[i] / self.n as f64;
            }
        }
    }
    fn render(
        &mut self,
        frames: u64,
        selected: [bool; 6],
        mut read: impl FnMut() -> ReaderResult,
        mut write: impl FnMut(Frame) -> Result<(), String>,
        mut mask_for: impl FnMut(&[f64], &mut [f64]),
    ) -> Result<(), String> {
        let end = i64::try_from(frames).map_err(|_| "noise restoration sample count overflow")?;
        let bins = self.n / 2 + 1;
        let mut input = vec![[0.; 6]; self.n];
        let mut overlap = vec![[0f64; 6]; self.n];
        let mut power = vec![0.; bins];
        let mut mask = vec![1.; bins];
        let mut start = -(self.n as i64 - self.hop as i64);
        let mut consumed = 0u64;
        let mut emitted = 0u64;
        while start < end {
            crate::guard::check();
            // Input windows begin N-H samples before programme origin,
            // then remain on its absolute hop lattice. No crop-time reset.
            for x in &mut input[self.n - self.hop..] {
                *x = if consumed < frames {
                    consumed += 1;
                    read()?
                } else {
                    [0.; 6]
                };
            }
            self.analyse(&input, [true; 6])?;
            self.power(selected, &mut power);
            mask_for(&power, &mut mask);
            if mask.iter().any(|v| !v.is_finite() || *v < 0. || *v > 1.) {
                return Err("invalid noise restoration mask".into());
            }
            self.synthesize(&mask, &mut overlap);
            if start >= 0 {
                let n = ((end - start) as usize).min(self.hop);
                for i in 0..n {
                    let y = overlap[i].map(|v| (v / self.norm[i]) as f32);
                    if y.iter().any(|v| !v.is_finite()) {
                        return Err("noise restoration produced non-finite PCM".into());
                    }
                    write(y)?;
                    emitted += 1;
                }
            }
            input.copy_within(self.hop.., 0);
            overlap.copy_within(self.hop.., 0);
            overlap[self.n - self.hop..].fill([0.; 6]);
            start += self.hop as i64;
        }
        if consumed != frames || emitted != frames {
            return Err("noise restoration changed programme sample count".into());
        }
        Ok(())
    }
}
struct Suppression {
    print: Vec<f64>,
    previous: Vec<f64>,
    first: bool,
    floor: f64,
    over: f64,
    strength: f64,
    close: f64,
}
fn local_power(x: &[f64], i: usize) -> f64 {
    0.25 * x[i.saturating_sub(1)] + 0.5 * x[i] + 0.25 * x[(i + 1).min(x.len() - 1)]
}
impl Suppression {
    fn apply(&mut self, power: &[f64], mask: &mut [f64]) {
        for i in 0..mask.len() {
            let p = local_power(power, i);
            let noise = local_power(&self.print, i) * self.over;
            // Power subtraction (not waveform subtraction). Mild adjacent
            // bin averaging and a bounded mask floor reduce musical noise.
            // A bin without measured noise is not attenuated.
            let wanted = if noise <= 0. {
                1.
            } else if p <= noise {
                self.floor
            } else {
                (1. - noise / p).sqrt().max(self.floor)
            };
            let wanted = 1. - self.strength * (1. - wanted);
            // Open instantly to retain new signal; close gradually to avoid
            // gain flutter. Start from first actual window, never a crop.
            self.previous[i] = if self.first || wanted >= self.previous[i] {
                wanted
            } else {
                self.previous[i] + self.close * (wanted - self.previous[i])
            };
            mask[i] = self.previous[i];
        }
        self.first = false;
    }
}
pub(super) struct Restorer {
    stft: Stft,
    selected: [bool; 6],
    suppression: Suppression,
}
impl Restorer {
    pub(super) fn learn(
        c: &NoiseRestore,
        profile_frames: u64,
        mut read: impl FnMut() -> ReaderResult,
    ) -> Result<Self, String> {
        c.validate()?;
        if profile_frames != c.noise_end_sample - c.noise_start_sample {
            return Err("noise profile clock differs from authored range".into());
        }
        let mut stft = Stft::new(c.fft_size)?;
        let mut selected = [false; 6];
        for speaker in &c.profile_speakers {
            selected[*speaker as usize] = true;
        }
        let bins = stft.n / 2 + 1;
        let mut frame = vec![[0.; 6]; stft.n];
        let mut power = vec![0.; bins];
        let mut print = vec![0.; bins];
        for v in &mut frame {
            *v = read()?;
        }
        let windows = (profile_frames - stft.n as u64) / stft.hop as u64 + 1;
        for i in 0..windows {
            crate::guard::check();
            if i > 0 {
                frame.copy_within(stft.hop.., 0);
                for v in &mut frame[stft.n - stft.hop..] {
                    *v = read()?;
                }
            }
            stft.analyse(&frame, selected)?;
            stft.power(selected, &mut power);
            for (sum, v) in print.iter_mut().zip(&power) {
                *sum += *v;
            }
        }
        for v in &mut print {
            *v /= windows as f64;
        }
        if print.iter().any(|v| !v.is_finite()) || !print.iter().any(|v| *v > 0.) {
            return Err("noise_restore has a silent or invalid learned noise print on the selected speakers".into());
        }
        let close = if c.smoothing_ms == 0. {
            1.
        } else {
            -(-(stft.hop as f64) / (c.smoothing_ms * SR / 1000.)).exp_m1()
        };
        let suppression = Suppression {
            print,
            previous: vec![1.; bins],
            first: true,
            floor: 10f64.powf(-c.max_reduction_db / 20.),
            over: 10f64.powf(c.oversubtract_db / 10.),
            strength: c.strength,
            close,
        };
        Ok(Self {
            stft,
            selected,
            suppression,
        })
    }
    pub(super) fn process(
        &mut self,
        frames: u64,
        read: impl FnMut() -> ReaderResult,
        write: impl FnMut(Frame) -> Result<(), String>,
    ) -> Result<(), String> {
        let suppression = &mut self.suppression;
        self.stft
            .render(frames, self.selected, read, write, |p, g| {
                suppression.apply(p, g)
            })
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use crate::audio::surround_graph::Speaker;
    // Fixed independent noise sequence, not a song or inferred speech.
    pub(crate) fn fixture() -> (Vec<Frame>, Vec<f64>, NoiseRestore) {
        let cfg = NoiseRestore {
            noise_start_sample: 0,
            noise_end_sample: 24000,
            fft_size: 2048,
            strength: 1.,
            max_reduction_db: 24.,
            oversubtract_db: 6.,
            smoothing_ms: 20.,
            profile_speakers: vec![Speaker::FL, Speaker::FR],
        };
        let mut seed = 196151u64;
        let mut clean = vec![];
        let input = (0..96000)
            .map(|i| {
                seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
                let noise = (((seed >> 32) as u32) as f64 / 4294967296. * 2. - 1.) * 0.025;
                // Nonmusical constant test tone, silence and one sample impulse.
                let v = if (30000..72000).contains(&i) {
                    0.16 * (std::f64::consts::TAU * 1000. * i as f64 / 48000.).sin()
                } else if i == 84000 {
                    0.5
                } else {
                    0.
                };
                clean.push(v);
                let x = (v + noise) as f32;
                [x, -x * 0.5, x * 0.25, x * 0.125, 0., -x]
            })
            .collect();
        (input, clean, cfg)
    }
    fn restore(input: &[Frame], c: &NoiseRestore) -> Vec<Frame> {
        let mut i = c.noise_start_sample as usize;
        let mut p = Restorer::learn(c, c.noise_end_sample - c.noise_start_sample, || {
            let v = input[i];
            i += 1;
            Ok(v)
        })
        .unwrap();
        let mut input = input.iter().copied();
        let len = input.len();
        let mut out = vec![];
        p.process(
            len as u64,
            || Ok(input.next().unwrap()),
            |x| {
                out.push(x);
                Ok(())
            },
        )
        .unwrap();
        out
    }
    pub(crate) fn metrics(input: &[Frame], out: &[Frame], clean: &[f64]) -> (f64, f64, f64) {
        let rms = |x: &[Frame], r: std::ops::Range<usize>, reference: bool| {
            let n = r.len() as f64;
            (r.map(|i| (x[i][0] as f64 - if reference { clean[i] } else { 0. }).powi(2))
                .sum::<f64>()
                / n)
                .sqrt()
        };
        let noise_db =
            20. * (rms(input, 8000..20000, false) / rms(out, 8000..20000, false)).log10();
        let snr_gain =
            20. * (rms(input, 38000..63000, true) / rms(out, 38000..63000, true)).log10();
        let amplitude = |x: &[Frame]| {
            2. * (38000..62000)
                .map(|i| x[i][0] as f64 * (std::f64::consts::TAU * 1000. * i as f64 / 48000.).sin())
                .sum::<f64>()
                / 24000.
        };
        let tone_db = 20. * (amplitude(out) / 0.16).log10();
        (noise_db, snr_gain, tone_db)
    }
    #[test]
    fn unity_mask_wola_reconstructs_exact_clock_including_short_boundaries() {
        for n in [512, 2048] {
            for len in [1, n - 1, n, n + 137, 5 * n + 17] {
                let input: Vec<Frame> = (0..len)
                    .map(|i| {
                        let v = ((i as f64 * 0.137).sin() * 0.61) as f32;
                        [v, -v * 0.5, 0.125, -0.5, 0., 0.75]
                    })
                    .collect();
                let mut read = input.iter().copied();
                let mut out = vec![];
                Stft::new(n)
                    .unwrap()
                    .render(
                        len as u64,
                        [true; 6],
                        || Ok(read.next().unwrap()),
                        |x| {
                            out.push(x);
                            Ok(())
                        },
                        |_, g| g.fill(1.),
                    )
                    .unwrap();
                assert_eq!(out.len(), len);
                for (a, b) in input.iter().zip(out) {
                    for ch in 0..6 {
                        assert!((a[ch] - b[ch]).abs() < 1e-7);
                    }
                }
            }
        }
    }
    #[test]
    fn learned_noise_print_reduces_stationary_noise_preserves_tone_and_common_channels() {
        let (input, clean, c) = fixture();
        let out = restore(&input, &c);
        let (noise_db, snr_gain, tone_db) = metrics(&input, &out, &clean);
        eprintln!("noise reduction {noise_db:.3} dB; residual SNR improvement {snr_gain:.3} dB; tone gain {tone_db:.3} dB");
        assert!(noise_db > 10. && snr_gain > 8. && tone_db.abs() < 0.5);
        assert_eq!(out.len(), input.len());
        for x in &out {
            assert!((x[1] + 0.5 * x[0]).abs() < 1e-7);
            assert!((x[2] - 0.25 * x[0]).abs() < 1e-7);
            assert!((x[5] + x[0]).abs() < 1e-7);
        }
        let peak = (83000..85000)
            .max_by(|&i, &j| out[i][0].abs().total_cmp(&out[j][0].abs()))
            .unwrap();
        assert_eq!(peak, 84000);
        let mut mild = c.clone();
        mild.strength = 0.5;
        let mild_out = restore(&input, &mild);
        let (mild_db, _, _) = metrics(&input, &mild_out, &clean);
        assert!(mild_db > 0. && mild_db < noise_db);
    }
    #[test]
    fn silent_profile_and_tiny_memory_budget_refuse() {
        let (_, _, cfg) = fixture();
        assert!(Restorer::learn(&cfg, 24000, || Ok([0.; 6]))
            .err()
            .unwrap()
            .contains("silent"));
        let mut limits = crate::resource_limits::current();
        limits.memory_bytes = 32 * 1024;
        let _guard = crate::resource_limits::install(limits);
        assert!(Restorer::learn(&cfg, 24000, || Ok([0.1; 6])).is_err());
    }
}
