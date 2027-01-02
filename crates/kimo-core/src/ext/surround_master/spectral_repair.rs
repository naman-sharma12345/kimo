//! Editable record-clock moving spectral attenuation brush. Process only
//! the WOLA residual (mask-1)*FFT(w*x), not the original signal. Outside
//! active window support and unselected speakers the original f32 word is
//! passed through; no implicit denoising, resynthesis, or duration shift.
use crate::audio::surround_graph::{SpectralRepair, SpectralStroke};
use rustfft::{FftPlanner, num_complex::Complex};
use serde_json::{Value, json};

type Frame = [f32; 6];
type ReaderResult = Result<Frame, String>;

fn ease(x: f64) -> f64 {
    if x <= 0. {
        0.
    } else if x >= 1. {
        1.
    } else {
        0.5 - 0.5 * (std::f64::consts::PI * x).cos()
    }
}
/// Explicit absolute sample-centre time envelope and piecewise-linear core
/// frequency boundaries. Endpoint frequencies hold only over their authored
/// temporal feather; no effect outside that support.
fn pose(s: &SpectralStroke, center: i64) -> Option<(f64, f64, f64)> {
    if s.attenuation_db == 0. {
        return None;
    }
    let first = &s.keys[0];
    let last = s.keys.last().unwrap();
    let left = first.sample as i64;
    let right = last.sample as i64;
    let feather = s.time_feather_samples as i64;
    let weight = if center < left {
        ease((center - left + feather) as f64 / feather as f64)
    } else if center > right {
        ease((right + feather - center) as f64 / feather as f64)
    } else {
        1.
    };
    if weight == 0. {
        return None;
    }
    let (low, high) = if center <= left {
        (first.low_hz, first.high_hz)
    } else if center >= right {
        (last.low_hz, last.high_hz)
    } else {
        let n = s.keys.partition_point(|k| k.sample <= center as u64);
        let a = &s.keys[n - 1];
        let b = &s.keys[n];
        let t = (center as u64 - a.sample) as f64 / (b.sample - a.sample) as f64;
        (
            a.low_hz + (b.low_hz - a.low_hz) * t,
            a.high_hz + (b.high_hz - a.high_hz) * t,
        )
    };
    Some((low, high, weight * s.attenuation_db))
}
fn attenuation(f: f64, lo: f64, hi: f64, feather: f64, db: f64) -> f64 {
    let w = if f < lo {
        ease((f - lo + feather) / feather)
    } else if f > hi {
        ease((hi + feather - f) / feather)
    } else {
        1.
    };
    db * w
}
// Store nonnegative dB attenuation during union. Max, not cumulative,
// protects a user from accidental extra attenuation when brush paths
// overlap and makes ordering immaterial.
fn mask(c: &SpectralRepair, center: i64, out: &mut [f64]) -> bool {
    out.fill(0.);
    let hz = 48000. / c.fft_size as f64;
    for s in &c.strokes {
        let Some((lo, hi, db)) = pose(s, center) else {
            continue;
        };
        let f = s.frequency_feather_hz;
        let a = ((lo - f) / hz).floor().max(0.) as usize;
        let z = (((hi + f) / hz).ceil() as usize).min(out.len() - 1);
        for (k, v) in out.iter_mut().enumerate().take(z + 1).skip(a) {
            *v = v.max(attenuation(k as f64 * hz, lo, hi, f, db));
        }
    }
    let mut active = false;
    for v in out {
        // exp_m1 avoids subtractive loss for feather values near unity.
        *v = (-*v * std::f64::consts::LN_10 / 20.).exp_m1();
        active |= *v != 0.;
    }
    active
}
fn window_start(n: usize) -> i64 {
    -(n as i64 - (n / 4) as i64)
}
fn center(start: i64, n: usize, origin: u64) -> i64 {
    start + n as i64 / 2 + origin as i64
}
/// Conservative union of complete nonzero-mask analysis/synthesis window
/// spans, clipped to the physical programme. Not every supported word
/// necessarily changes (e.g. a zero input or a window's zero endpoint).
pub(super) fn support(c: &SpectralRepair, origin: u64, frames: u64) -> Result<Value, String> {
    c.validate_span(origin, frames)?;
    let n = c.fft_size;
    let hop = n / 4;
    let end = frames as i64;
    let mut ranges: Vec<(u64, u64)> = vec![];
    let mut active = 0u64;
    let mut start = window_start(n);
    while start < end {
        if start % ((hop * 128) as i64) == 0 {
            crate::guard::check();
        }
        // A core >= one FFT bin always contains a discrete bin. A positive
        // temporally-feathered brush therefore has a nonzero mask somewhere.
        if c.strokes
            .iter()
            .any(|s| pose(s, center(start, n, origin)).is_some())
        {
            active += 1;
            let a = origin + start.max(0) as u64;
            let b = origin + (start + n as i64).min(end).max(0) as u64;
            if a < b {
                if let Some(last) = ranges.last_mut() {
                    if a <= last.1 {
                        last.1 = last.1.max(b);
                    } else {
                        ranges.push((a, b));
                    }
                } else {
                    ranges.push((a, b));
                }
            }
        }
        start += hop as i64;
    }
    Ok(
        json!({"window_size":n,"hop_samples":hop,"active_windows":active,"linked_speakers":c.linked_speakers,
        "active_support_samples":ranges.iter().map(|(a,b)|b-a).sum::<u64>(),
        "active_support":ranges.iter().map(|(a,b)|json!({"start_sample":a,"end_sample_exclusive":b})).collect::<Vec<_>>(),
        "absolute_record_clock":true,"mask_union":"maximum nonnegative dB attenuation","support_conservative":true}),
    )
}
pub(super) fn process(
    c: &SpectralRepair,
    origin: u64,
    frames: u64,
    mut read: impl FnMut() -> ReaderResult,
    mut write: impl FnMut(Frame) -> Result<(), String>,
) -> Result<(), String> {
    c.validate_span(origin, frames)?;
    let n = c.fft_size;
    let hop = n / 4;
    crate::audio::reserve_audio(
        n.checked_mul(512)
            .ok_or("spectral repair work buffer overflow")?,
    )
    .map_err(|e| e.to_string())?;
    let window: Vec<f64> = (0..n)
        .map(|i| {
            (0.5 - 0.5 * (std::f64::consts::TAU * i as f64 / n as f64).cos())
                .max(0.)
                .sqrt()
        })
        .collect();
    let norm: Vec<f64> = (0..hop)
        .map(|i| (0..4).map(|j| window[i + j * hop].powi(2)).sum::<f64>())
        .collect();
    if norm.iter().any(|v| !v.is_finite() || *v <= 0.) {
        return Err("spectral repair nonpositive overlap normalization".into());
    }
    let mut selected = [false; 6];
    for s in &c.linked_speakers {
        selected[*s as usize] = true;
    }
    let mut planner = FftPlanner::<f64>::new();
    let fwd = planner.plan_fft_forward(n);
    let inv = planner.plan_fft_inverse(n);
    let mut scratch = vec![
        Complex::ZERO;
        fwd.get_inplace_scratch_len()
            .max(inv.get_inplace_scratch_len())
    ];
    let mut spec = vec![Complex::ZERO; n];
    let mut gains = vec![0.; n / 2 + 1];
    let mut input = vec![[0f32; 6]; n];
    let mut delta = vec![[0f64; 6]; n];
    let end = frames as i64;
    let mut start = window_start(n);
    let mut consumed = 0u64;
    let mut emitted = 0u64;
    let mut active = 0u64;
    while start < end {
        crate::guard::check();
        for v in &mut input[n - hop..] {
            *v = if consumed < frames {
                consumed += 1;
                read()?
            } else {
                [0.; 6]
            };
            if v.iter().any(|x| !x.is_finite()) {
                return Err("spectral repair nonfinite input PCM".into());
            }
        }
        if mask(c, center(start, n, origin), &mut gains) {
            active += 1;
            if active > 32768 {
                return Err("spectral repair actual active-window budget exceeded".into());
            }
            for ch in 0..6 {
                if !selected[ch] {
                    continue;
                }
                for (i, v) in spec.iter_mut().enumerate() {
                    *v = Complex::new(input[i][ch] as f64 * window[i], 0.);
                }
                fwd.process_with_scratch(&mut spec, &mut scratch);
                for (i, v) in spec.iter_mut().enumerate() {
                    *v *= gains[i.min(n - i)];
                }
                if spec.iter().any(|v| !v.re.is_finite() || !v.im.is_finite()) {
                    return Err("spectral repair nonfinite masked spectrum".into());
                }
                inv.process_with_scratch(&mut spec, &mut scratch);
                for i in 0..n {
                    delta[i][ch] += spec[i].re * window[i] / n as f64;
                }
            }
        }
        if start >= 0 {
            let count = ((end - start) as usize).min(hop);
            for i in 0..count {
                let mut y = input[i];
                for ch in 0..6 {
                    // In the exact neutral case, do not round-trip or even
                    // add +0 to the source word (preserves signed zero).
                    if selected[ch] && delta[i][ch] != 0. {
                        y[ch] = (input[i][ch] as f64 + delta[i][ch] / norm[i]) as f32;
                    }
                }
                if y.iter().any(|v| !v.is_finite()) {
                    return Err("spectral repair produced nonfinite PCM".into());
                }
                write(y)?;
                emitted += 1;
            }
        }
        input.copy_within(hop.., 0);
        delta.copy_within(hop.., 0);
        delta[n - hop..].fill([0.; 6]);
        start += hop as i64;
    }
    if consumed != frames || emitted != frames {
        return Err("spectral repair changed programme extent".into());
    }
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::surround_graph::{Speaker, SpectralKey};
    fn repair() -> SpectralRepair {
        SpectralRepair {
            fft_size: 1024,
            linked_speakers: vec![Speaker::FL, Speaker::FR],
            strokes: vec![SpectralStroke {
                keys: vec![
                    SpectralKey {
                        sample: 3000,
                        low_hz: 800.,
                        high_hz: 1200.,
                    },
                    SpectralKey {
                        sample: 6000,
                        low_hz: 1200.,
                        high_hz: 1600.,
                    },
                ],
                time_feather_samples: 512,
                frequency_feather_hz: 128.,
                attenuation_db: 40.,
            }],
        }
    }
    fn render(c: &SpectralRepair, input: &[Frame]) -> Vec<Frame> {
        let mut iter = input.iter();
        let mut y = vec![];
        process(
            c,
            0,
            input.len() as u64,
            || Ok(*iter.next().unwrap()),
            |x| {
                y.push(x);
                Ok(())
            },
        )
        .unwrap();
        y
    }
    #[test]
    fn explicit_brush_preserves_outside_and_unselected_bits_and_union_order() {
        let c = repair();
        let x: Vec<Frame> = (0..12000)
            .map(|i| {
                let v = (std::f64::consts::TAU * 1000. * i as f64 / 48000.).sin() as f32 * 0.25;
                [v, -v * 0.5, -0.0, 0.12, v, 0.19]
            })
            .collect();
        let y = render(&c, &x);
        let audit = support(&c, 0, x.len() as u64).unwrap();
        let spans = audit["active_support"].as_array().unwrap();
        assert!(x.iter().zip(&y).any(|(a, b)| a[0] != b[0]));
        for (i, (a, b)) in x.iter().zip(&y).enumerate() {
            let inside = spans.iter().any(|r| {
                r["start_sample"].as_u64().unwrap() <= i as u64
                    && (i as u64) < r["end_sample_exclusive"].as_u64().unwrap()
            });
            for ch in 0..6 {
                if ch >= 2 || !inside {
                    assert_eq!(a[ch].to_bits(), b[ch].to_bits());
                }
            }
            assert_eq!(b[1], -0.5 * b[0]);
        }
        let mut doubled = c.clone();
        doubled.strokes.push(c.strokes[0].clone());
        assert_eq!(render(&doubled, &x), y);
        let mut other = c.strokes[0].clone();
        other.attenuation_db = 20.;
        other.keys[0].low_hz = 700.;
        doubled.strokes.push(other);
        let a = render(&doubled, &x);
        doubled.strokes.reverse();
        assert_eq!(render(&doubled, &x), a);
    }
    #[test]
    fn disabled_short_programme_is_exact_and_bad_span_refused() {
        let mut c = repair();
        c.strokes[0].attenuation_db = 0.;
        c.strokes[0].keys[0].sample = 0;
        c.strokes[0].keys[1].sample = 256;
        let x = vec![[-0., 0., 1.25, -0.5, 0.01, 0.]; 301];
        let y = render(&c, &x);
        for (a, b) in x.iter().zip(y) {
            assert_eq!(a.map(f32::to_bits), b.map(f32::to_bits));
        }
        assert!(c.validate_span(0, 255).is_err());
    }
}
