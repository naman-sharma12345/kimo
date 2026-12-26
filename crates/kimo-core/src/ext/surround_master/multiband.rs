//! Centered complementary linear-phase crossover bank for native 5.1
//! multiband dynamics. Lowpass differences telescope to an exact delta;
//! use f64 FFT overlap-add with the shared absolute programme clock.
use crate::audio::surround_graph::Multiband;
use rustfft::{num_complex::Complex, FftPlanner};

type Frame = [f32; 6];
const RATE: f64 = 48000.;

/// Symmetric DC-normalized 4-term Blackman-Harris windowed ideal lowpass.
/// Difference of adjacent lowpasses and the complementary final highpass
/// gives a phase-aligned, non-circular, exactly complementary kernel bank.
pub(super) fn lowpass(hz: f64, taps: usize) -> Vec<f64> {
    let rad = taps / 2;
    let f = hz / RATE;
    let mut h = Vec::with_capacity(taps);
    for i in 0..taps {
        let k = i.abs_diff(rad) as f64;
        let angle = std::f64::consts::PI * k / rad as f64;
        let win = 0.35875
            + 0.48829 * angle.cos()
            + 0.14128 * (2. * angle).cos()
            + 0.01168 * (3. * angle).cos();
        let ideal = if i == rad {
            2. * f
        } else {
            (std::f64::consts::TAU * f * k).sin() / (std::f64::consts::PI * k)
        };
        h.push(ideal * win);
    }
    let dc = h.iter().sum::<f64>();
    for x in &mut h {
        *x /= dc;
    }
    h
}

pub(super) fn selected(c: &Multiband) -> [bool; 6] {
    let mut s = [false; 6];
    for &ch in &c.speakers {
        s[ch as usize] = true;
    }
    s
}

/// Read programme input and its separate aligned dry reader exactly once.
/// Emit selected speaker content in each pre-gain/compression band; excluded
/// speakers are zero in the bands and passed untouched at final rejoin.
pub(super) fn split(
    cfg: &Multiband,
    frames: u64,
    mut read: impl FnMut() -> Result<Frame, String>,
    mut dry: impl FnMut() -> Result<Frame, String>,
    mut band: impl FnMut(usize, Frame) -> Result<(), String>,
) -> Result<(), String> {
    cfg.validate()?;
    if frames == 0 {
        return Ok(());
    }
    let pick = selected(cfg);
    let count = cfg.crossovers_hz.len();
    let m = cfg.taps;
    let rad = m / 2;
    let n = (2 * m).next_power_of_two();
    let hop = n - m + 1;
    // Bounds kernel spectra, two plans/scratch, shared input FFT and
    // inverse workspace, f64 lowpass blocks and per-speaker tails.
    let bytes = n
        .checked_mul(144 + count * 112)
        .ok_or("multiband buffer size overflow")?;
    crate::audio::reserve_audio(bytes).map_err(|e| e.to_string())?;
    let mut planner = FftPlanner::<f64>::new();
    let forward = planner.plan_fft_forward(n);
    let inverse = planner.plan_fft_inverse(n);
    let scratch_len = forward
        .get_inplace_scratch_len()
        .max(inverse.get_inplace_scratch_len());
    if scratch_len > 2 * n {
        return Err("unexpected multiband FFT scratch extent".into());
    }
    let mut scratch = vec![Complex::ZERO; scratch_len];
    let mut fft = vec![Complex::ZERO; n];
    let mut source_spec = vec![Complex::ZERO; n];
    let mut spectra = Vec::with_capacity(count);
    for &f in &cfg.crossovers_hz {
        crate::guard::check();
        fft.fill(Complex::ZERO);
        for (z, x) in fft.iter_mut().zip(lowpass(f, m)) {
            z.re = x;
        }
        forward.process_with_scratch(&mut fft, &mut scratch);
        spectra.push(fft[..=n / 2].to_vec());
    }
    let mut input = vec![[0f32; 6]; hop];
    let mut low = vec![vec![[0.0f64; 6]; hop]; count];
    let mut overlap = vec![vec![[0.0f64; 6]; m - 1]; count];
    let extent = frames
        .checked_add(rad as u64)
        .ok_or("multiband sample clock overflow")?;
    let mut base = 0u64;
    let mut consumed = 0u64;
    let mut emitted = 0u64;
    while base < extent {
        crate::guard::check();
        let take = (extent - base).min(hop as u64) as usize;
        for x in &mut input[..take] {
            *x = if consumed < frames {
                consumed += 1;
                read()?
            } else {
                [0.; 6]
            };
        }
        for ch in 0..6 {
            if !pick[ch] {
                continue;
            }
            crate::guard::check();
            source_spec.fill(Complex::ZERO);
            for (z, x) in source_spec.iter_mut().zip(&input[..take]) {
                z.re = x[ch] as f64;
            }
            forward.process_with_scratch(&mut source_spec, &mut scratch);
            for k in 0..count {
                crate::guard::check();
                let h = &spectra[k];
                for i in 0..n {
                    fft[i] = source_spec[i] * if i <= n / 2 { h[i] } else { h[n - i].conj() };
                }
                inverse.process_with_scratch(&mut fft, &mut scratch);
                for i in 0..take {
                    low[k][i][ch] = fft[i].re / n as f64 + overlap[k].get(i).map_or(0., |v| v[ch]);
                }
                for (i, v) in overlap[k].iter_mut().enumerate() {
                    v[ch] = fft[hop + i].re / n as f64;
                }
            }
        }
        for i in 0..take {
            if i % 4096 == 0 {
                crate::guard::check();
            }
            // Compensate precisely the integer group delay. Future input
            // beyond programme end is zero (never a crop-relative reset).
            if base + (i as u64) < rad as u64 {
                continue;
            }
            let original = dry()?;
            let mut previous = [0.0f64; 6];
            for k in 0..=count {
                let current = if k == count {
                    original.map(f64::from)
                } else {
                    low[k][i]
                };
                let y = std::array::from_fn(|ch| {
                    if pick[ch] {
                        (current[ch] - previous[ch]) as f32
                    } else {
                        0.
                    }
                });
                if y.iter().any(|x| !x.is_finite()) {
                    return Err("multiband crossover produced nonfinite PCM".into());
                }
                band(k, y)?;
                previous = current;
            }
            emitted += 1;
        }
        base += take as u64;
    }
    if consumed != frames || emitted != frames {
        return Err("multiband crossover changed programme sample count".into());
    }
    Ok(())
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use crate::audio::surround_graph::{Band, Speaker};
    fn config() -> Multiband {
        Multiband {
            crossovers_hz: vec![5000., 13000.],
            taps: 257,
            bands: vec![Band::default(); 3],
            speakers: vec![
                Speaker::FL,
                Speaker::FR,
                Speaker::FC,
                Speaker::SL,
                Speaker::SR,
            ],
        }
    }
    pub(crate) fn bands(x: &[Frame], c: &Multiband) -> Vec<Vec<Frame>> {
        let mut signal = x.iter().copied();
        let mut dry = x.iter().copied();
        let mut out = vec![vec![]; c.bands.len()];
        split(
            c,
            x.len() as u64,
            || signal.next().ok_or("overread signal".into()),
            || dry.next().ok_or("overread dry".into()),
            |k, v| {
                out[k].push(v);
                Ok(())
            },
        )
        .unwrap();
        assert!(signal.next().is_none() && dry.next().is_none());
        assert!(out.iter().all(|b| b.len() == x.len()));
        out
    }
    #[test]
    fn actual_complementary_fft_bank_matches_direct_centered_scalar_oracle_and_reconstructs() {
        let c = config();
        let n = 3101;
        let marks = [
            (0usize, 0usize, 0.125f32),
            (767, 0, -0.5),
            (768, 1, 0.25),
            (1439, 2, 0.75),
            (1536, 4, -0.375),
            (n - 1, 5, 0.25),
            (120, 3, 0.7),
        ];
        let mut x = vec![[0.; 6]; n];
        for &(i, ch, v) in &marks {
            x[i][ch] = v;
        }
        let got = bands(&x, &c);
        let h: Vec<_> = c
            .crossovers_hz
            .iter()
            .map(|f| lowpass(*f, c.taps))
            .collect();
        let pick = selected(&c);
        let rad = c.taps / 2;
        let mut max_error = 0.0f64;
        let mut max_sum = 0.0f64;
        for i in 0..n {
            for ch in 0..6 {
                let mut prev = 0.;
                let mut reconstruct = 0.;
                for k in 0..c.bands.len() {
                    let low = if k == h.len() {
                        x[i][ch] as f64
                    } else {
                        marks
                            .iter()
                            .filter(|(_, speaker, _)| *speaker == ch)
                            .map(|(j, _, v)| {
                                (i + rad)
                                    .checked_sub(*j)
                                    .and_then(|d| h[k].get(d))
                                    .map_or(0., |a| a * (*v as f64))
                            })
                            .sum::<f64>()
                    };
                    let expected = if pick[ch] { (low - prev) as f32 } else { 0. };
                    prev = low;
                    max_error = max_error.max((expected - got[k][i][ch]).abs() as f64);
                    reconstruct += got[k][i][ch] as f64;
                }
                max_sum =
                    max_sum.max((reconstruct - if pick[ch] { x[i][ch] as f64 } else { 0. }).abs());
            }
        }
        eprintln!(
            "complementary FFT max scalar error {max_error:e}, reconstruction error {max_sum:e}"
        );
        assert!(max_error < 1e-7 && max_sum < 1e-7);
    }
    #[test]
    fn independent_frequency_response_dc_symmetry_cutoff_and_far_stopband() {
        let n = 4097;
        for cutoff in [100., 600., 4000., 18000.] {
            let h = lowpass(cutoff, n);
            let rad = n / 2;
            assert!(h.iter().zip(h.iter().rev()).all(|(a, b)| a == b));
            let response = |f: f64| {
                h.iter()
                    .enumerate()
                    .map(|(i, a)| {
                        a * (std::f64::consts::TAU * f * (i as f64 - rad as f64) / RATE).cos()
                    })
                    .sum::<f64>()
            };
            assert!((response(0.) - 1.).abs() < 1e-12);
            assert!((response(cutoff) - 0.5).abs() < 2e-4);
            let pass = response((cutoff - 100.).max(0.));
            let stop = response(cutoff + 100.).abs();
            eprintln!("crossover {cutoff} Hz, pass gain {pass}, stop gain {stop}");
            assert!((pass - 1.).abs() < 1e-4 && stop < 1e-4);
        }
    }
    #[test]
    fn FFT_memory_admission_and_unresolved_band_refuse_before_input() {
        let mut c = config();
        c.crossovers_hz = vec![5000., 5300.];
        assert!(c.validate().unwrap_err().contains("separated"));
        let c = config();
        let mut limits = crate::resource_limits::current();
        limits.memory_bytes = 1024;
        let _guard = crate::resource_limits::install(limits);
        let r = split(
            &c,
            10,
            || panic!("read before reserve"),
            || panic!("dry before reserve"),
            |_, _| panic!("write before reserve"),
        );
        assert!(r.unwrap_err().contains("resource"));
    }
}
