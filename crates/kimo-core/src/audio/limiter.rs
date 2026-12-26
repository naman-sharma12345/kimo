//! In-place lookahead limiter for interleaved 48 kHz stereo PCM.
use super::SR;
use std::collections::VecDeque;

pub(super) const LOOKAHEAD: usize = SR * 5 / 1000;

/// 5 ms lookahead, linked stereo peaks, 80 ms release. The smoothing and hard
/// ceiling are unchanged; only the way we obtain each lookahead minimum differs.
pub fn limit(pcm: &mut [f32], ceiling_db: f64) {
    limit_with(pcm, ceiling_db, |_| {}, || {});
}

// High-bit exports use the same DSP and supply their cancellation and budget
// hooks. The legacy and preview paths compile the empty closures away.
pub(super) fn limit_with(
    pcm: &mut [f32], ceiling_db: f64,
    reserve: impl FnOnce(usize), mut check: impl FnMut(),
) {
    let ceil = 10f32.powf(ceiling_db as f32 / 20.0);
    let lookahead = LOOKAHEAD;
    let release = (-1.0 / (SR as f32 * 0.08)).exp();
    let attack = 1.0 - (-3.0 / lookahead.max(1) as f32).exp();
    let frames = pcm.len() / 2;
    let mut gain = 1.0_f32;
    let mut next = 0;

    // Each input frame enters once, before its PCM is changed. Keep increasing
    // target gains with ascending source indices; the front is the minimum for
    // the inclusive window [i, i + lookahead]. At most 241 entries at 48 kHz,
    // independent of the duration (no per-movie peak or envelope buffers).
    let slots = frames.min(lookahead + 1);
    reserve(slots * std::mem::size_of::<(usize, f32)>());
    let mut minima: VecDeque<(usize, f32)> = VecDeque::with_capacity(slots);
    for i in 0..frames {
        if i % 32768 == 0 { check(); }
        if minima.front().is_some_and(|&(index, _)| index < i) {
            minima.pop_front();
        }
        let end = (i + lookahead + 1).min(frames);
        while next < end {
            let peak = pcm[2 * next].abs().max(pcm[2 * next + 1].abs());
            let need = if peak > ceil { ceil / peak } else { 1.0 };
            while minima.back().is_some_and(|&(_, old)| old >= need) {
                minima.pop_back();
            }
            minima.push_back((next, need));
            next += 1;
        }
        let target = minima.front().expect("current frame is in the window").1;
        if target < gain {
            gain += (target - gain) * attack;
        } else {
            gain = target + (gain - target) * release;
        }
        let applied = gain.min(1.0).max(0.0);
        pcm[2 * i] *= applied;
        pcm[2 * i + 1] *= applied;
    }
    // Also preserves legacy behaviour on an odd trailing sample.
    for (i, v) in pcm.iter_mut().enumerate() {
        if i % 65536 == 0 { check(); }
        *v = v.clamp(-ceil, ceil);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Independent scalar oracle: sample every future peak directly from an
    // immutable input, rather than using a queue or reading modified PCM.
    fn reference(input: &[f32], db: f64) -> Vec<f32> {
        let mut out = input.to_vec();
        let ceil = 10f32.powf(db as f32 / 20.0);
        let la = (SR as f32 * 0.005) as usize;
        let att = 1.0 - (-3.0 / la.max(1) as f32).exp();
        let rel = (-1.0 / (SR as f32 * 0.08)).exp();
        let n = input.len() / 2;
        let mut gain = 1.0;
        for i in 0..n {
            let mut min = 1.0_f32;
            for samples in input[i * 2..(i + la + 1).min(n) * 2].chunks_exact(2) {
                let peak = samples[0].abs().max(samples[1].abs());
                if peak > ceil { min = min.min(ceil / peak); }
            }
            if min < gain { gain += (min - gain) * att; }
            else { gain = min + (gain - min) * rel; }
            for v in &mut out[i * 2..i * 2 + 2] { *v *= gain.min(1.0).max(0.0); }
        }
        for v in &mut out { *v = v.clamp(-ceil, ceil); }
        out
    }

    fn assert_bit_exact(input: &[f32]) {
        for db in [-12.0, -1.5, 0.0, 3.0] {
            let expected = reference(input, db);
            let mut got = input.to_vec();
            limit(&mut got, db);
            assert!(expected.iter().zip(&got).all(|(a, b)| a.to_bits() == b.to_bits()),
                    "envelope differs at ceiling {db}, input length {}", input.len());
        }
    }

    #[test]
    fn bit_exact_across_window_edges_stereo_peaks_and_release_tails() {
        let la = (SR as f32 * 0.005) as usize;
        for n in [0, 1, 2, la - 1, la, la + 1, la * 19] {
            let mut samples = vec![0.04; n * 2];
            for (k, pair) in samples.chunks_exact_mut(2).enumerate() {
                if [0, la - 1, la, la + 1, n.saturating_sub(1)].contains(&k) { pair[k % 2] = -2.25; }
                if (la + 26..la + 72).contains(&k) { pair[1] = 1.75; }
            }
            assert_bit_exact(&samples);
            samples.push(-4.0);
            assert_bit_exact(&samples);
        }
    }

    #[test]
    fn checked_path_budgets_only_lookahead_and_stays_interruptible() {
        let mut pcm = vec![1.7; SR * 4];
        let mut bytes = 0;
        let mut checks = 0;
        limit_with(&mut pcm, -1.5, |n| bytes = n, || checks += 1);
        assert_eq!(bytes, (SR / 200 + 1) * std::mem::size_of::<(usize, f32)>());
        assert!(checks >= 6);
    }

    #[test]
    fn bit_exact_for_random_silence_monotone_and_repeated_extrema() {
        let mut seed = 7_u32;
        let random: Vec<_> = (0..8000).map(|_| {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            ((seed >> 8) as f32 / 16777215.0 - 0.5) * 6.0
        }).collect();
        assert_bit_exact(&random);
        assert_bit_exact(&vec![0.0; 2000]);
        let rising: Vec<_> = (0..1200).map(|k| k as f32 / 300.0).collect();
        assert_bit_exact(&rising);
        assert_bit_exact(&rising.into_iter().rev().collect::<Vec<_>>());
        assert_bit_exact(&[2.0, -2.0].repeat(1000));
    }
}
