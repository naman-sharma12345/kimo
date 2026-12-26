//! Exact source-clock alignment followed by high-quality rational rate
//! conversion to the 48 kHz discrete bus. 48 kHz keeps its byte-identical
//! old alignment path. No optional resampler provider or time-stretch.
use serde_json::{json, Value};
use std::collections::BTreeSet;

// Common production, archival and low-rate acquisition grids. For every
// admitted rate, 48000/gcd(rate,48000) fits in 4096 exact rational phases;
// no approximated phase fallback or unbounded FIR-bank allocation.
pub(super) const RATES: &[u32] = &[
    8000, 11025, 12000, 16000, 22050, 24000, 32000, 44100, 48000, 88200, 96000, 176400, 192000,
    352800, 384000,
];
const OUTPUT: u32 = 48000;
const FILTER_SIZE: u32 = 128;

pub(super) fn source_clock(rate: u32, timebase: &str) -> bool {
    RATES.contains(&rate)
        && timebase
            .split_once('/')
            .and_then(|(n, d)| {
                let n = n.parse::<u64>().ok()?.checked_mul(rate as u64)?;
                let d = d.parse::<u64>().ok()?;
                Some(n > 0 && d >= n && d % n == 0)
            })
            .unwrap_or(false)
}
pub(super) fn filter(rate: u32, first: u64, end: u64) -> Result<String, String> {
    if !RATES.contains(&rate) || end <= first {
        return Err("unsupported native conform rate or empty sample interval".into());
    }
    if rate == OUTPUT {
        return Ok(format!(
            "aresample=48000:async=1:min_comp=0.00001:min_hard_comp=0.00001:first_pts=0,atrim=start_sample={first}:end_sample={end}"
        ));
    }
    // The old 10-us tolerance is larger than a single sample at 176.4,
    // 192 or 384 kHz. A quarter of this source's sample period ensures a
    // one-sample discontinuity triggers a hard correction at ANY rate.
    let epsilon = 0.25 / rate as f64;
    let align = format!(
        "aresample={rate}:async=1:min_comp={epsilon:.12}:min_hard_comp={epsilon:.12}:first_pts=0"
    );
    // Fill/drop native source-sample discontinuities BEFORE SRC (otherwise
    // coarse/rounded target timestamps could manufacture single-sample edits).
    // Work in double precision through alignment and the rational Kaiser FIR,
    // emit native-order f32 only at the graph ingress. Trim AFTER continuous
    // origin-decoded, delay-compensated conversion, including required future
    // support. No per-clip reset at in-point and no arbitrary interpolation.
    Ok(format!("{align}:osf=dblp,aresample={OUTPUT}:resampler=swr:filter_size={FILTER_SIZE}:phase_shift=12:exact_rational=1:linear_interp=0:cutoff=0.95:filter_type=kaiser:kaiser_beta=10:tsf=dblp:osf=flt:dither_method=none,atrim=start_sample={first}:end_sample={end}"))
}
pub(super) fn report(rates: &BTreeSet<u32>) -> Option<Value> {
    (!rates.is_empty()).then(|| {
        json!({"source_rates":rates,"target_rate":OUTPUT,
        "method":"libswresample_swr_rational_kaiser","filter_size":FILTER_SIZE,
        "exact_rational":true,"internal_precision":"f64","output_precision":"f32",
        "clock":"native source PTS alignment then continuous origin SRC then 48k sample trim"})
    })
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn admitted_clock_and_filter_no_phase_fallback_or_legacy_change() {
        let gcd = |mut a: u32, mut b: u32| {
            while b != 0 {
                let r = a % b;
                a = b;
                b = r;
            }
            a
        };
        for &rate in RATES {
            assert!(source_clock(rate, &format!("1/{rate}")));
            assert!(source_clock(rate, &format!("1/{}", rate * 2)));
            assert!(!source_clock(rate, "1/1000"));
            assert!(48000 / gcd(rate, 48000) <= 4096);
            let s = filter(rate, 123, 900).unwrap();
            assert!(s.ends_with("atrim=start_sample=123:end_sample=900"));
            if rate != 48000 {
                assert!(s.contains("filter_size=128:phase_shift=12:exact_rational=1"));
                assert!(s.contains("tsf=dblp:osf=flt"));
                let tolerance: f64 = s
                    .split("min_comp=")
                    .nth(1)
                    .unwrap()
                    .split(':')
                    .next()
                    .unwrap()
                    .parse()
                    .unwrap();
                assert!(
                    tolerance * (rate as f64) < 0.5,
                    "{rate}: must detect a one-sample gap"
                );
            }
        }
        assert_eq!(filter(48000,123,900).unwrap(),"aresample=48000:async=1:min_comp=0.00001:min_hard_comp=0.00001:first_pts=0,atrim=start_sample=123:end_sample=900");
        assert!(!source_clock(47999, "1/47999"));
        assert!(filter(47999, 0, 2).is_err());
        assert!(!source_clock(96000, "1/48000"));
        assert!(!source_clock(44100, "1/48000"));
        assert!(!source_clock(96000, "1/0"));
        assert!(filter(96000, 2, 2).is_err());
    }
}
