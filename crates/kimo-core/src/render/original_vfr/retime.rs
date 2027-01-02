//! Exact, bounded forward motion for managed native VFR originals. The
//! legacy speed field is explicitly canonicalized to a small rational:
//! an adjacent binary64 approximation is not the same reviewed rate.
use super::{authored, gcd, has_binding, plan, Clip, Project, Source, MAX_RECORD};

const MAX_RATE_DEN: i128 = 1001;
const MAX_RATE_NUM: i128 = 4 * MAX_RATE_DEN;
// Exact record-frame export is bounded to the same million-frame profile;
// local floating-point renderer addressing stays much finer than a frame.
pub(super) const MAX_RETIME_RECORD: i128 = 1_000_000;

pub(crate) fn has_retimed_clip(p: &Project, c: &Clip) -> bool {
    (c.speed != 1. || c.native_vfr_timewarp.is_some())
        && matches!(&c.source, Source::Media { asset } if has_binding(p, asset))
}
pub(crate) fn has_retimed_project(p: &Project) -> bool {
    p.tracks
        .iter()
        .flat_map(|tr| &tr.clips)
        .any(|c| has_retimed_clip(p, c))
}

// For an exact rational with denominator <=1001 the binary64 rounding
// error is far below the continued-fraction convergence bound 1/(2*q*q).
// Search convergents, not a nearest-rate heuristic. Canonical equality is
// checked explicitly so a neighboring floating-point value always refuses.
pub(super) fn rate(speed: f64) -> Result<(i128, i128), String> {
    if (0.25..=4.).contains(&speed) {
        let mut x = speed;
        let (mut p0, mut p1, mut q0, mut q1) = (0i128, 1i128, 1i128, 0i128);
        for _ in 0..32 {
            let a = x.floor();
            if !a.is_finite() || a > MAX_RATE_NUM as f64 {
                break;
            }
            let (n, d) = (a as i128 * p1 + p0, a as i128 * q1 + q0);
            if n > MAX_RATE_NUM || d > MAX_RATE_DEN {
                break;
            }
            if n > 0 && d > 0 && (n as f64 / d as f64).to_bits() == speed.to_bits() {
                return Ok((n, d));
            }
            let frac = x - a;
            if frac == 0. {
                break;
            }
            (p0, p1, q0, q1) = (p1, n, q1, d);
            x = 1. / frac;
        }
    }
    Err("managed original-native VFR speed requires exact canonical forward rational 1/4..4 with denominator <=1001".into())
}

pub(crate) fn refuse_relative_edit(p: &Project, c: &Clip) -> Result<(), String> {
    if has_retimed_clip(p, c) {
        return Err(format!("clip '{}': verified rational VFR uses exact split_clip and absolute trim_clip; this compound/relative source edit is not admitted",c.id));
    }
    Ok(())
}

#[derive(Clone, Copy)]
pub(crate) struct ExactSplit {
    left_duration: f64,
    right_duration: f64,
    right_start: f64,
    right_in: f64,
    timewarp_cut: Option<u32>,
}
impl ExactSplit {
    pub(crate) fn apply(self, left: &mut Clip, right: &mut Clip) {
        left.duration = self.left_duration;
        right.duration = self.right_duration;
        right.start = self.right_start;
        right.in_point = self.right_in;
        if let Some(cut) = self.timewarp_cut {
            // Generic cut clones both clip fields, then the exact native
            // map overrides the generic source-in shift with integer window
            // offsets on the same authored curve.
            let left_map = left
                .native_vfr_timewarp
                .as_mut()
                .expect("admitted native timewarp split");
            let right_map = right
                .native_vfr_timewarp
                .as_mut()
                .expect("admitted native timewarp split");
            let whole = left_map.window_count;
            left_map.window_count = cut;
            right_map.window_start += cut;
            right_map.window_count = whole - cut;
            left.in_point = 0.;
            right.in_point = 0.;
        }
    }
}
/// Preserve phase at cuts by subtracting integer *absolute record*
/// positions, rather than multiplying a rounded subtraction of seconds.
pub(crate) fn split(p: &Project, c: &Clip, at: f64) -> Result<Option<ExactSplit>, String> {
    if !has_retimed_clip(p, c) {
        return Ok(None);
    }
    let Source::Media { asset } = &c.source else {
        unreachable!()
    };
    let b = &p.editorial.original_vfr[asset];
    let clock = plan(p, c, b)?;
    let record = crate::ext::reel_edl::exact_rate(p.fps)?;
    let (rnum, rden) = (i128::from(record.num), i128::from(record.den));
    let cut = authored(at, rden, rnum, MAX_RECORD as i128, "retimed record cut")?;
    let local = cut - i128::from(clock.begin);
    if local <= 0 || local >= clock.len as i128 {
        return Err("retimed cut must be inside the exact record-frame span".into());
    }
    let rec = |n: i128| n as f64 * rden as f64 / rnum as f64;
    if c.native_vfr_timewarp.is_some() {
        return Ok(Some(ExactSplit {
            left_duration: rec(local),
            right_duration: rec(clock.len as i128 - local),
            right_start: rec(cut),
            right_in: 0.,
            timewarp_cut: Some(local as u32),
        }));
    }
    let (_, speed_den) = rate(c.speed)?;
    let right_base = clock.base + local * clock.step;
    let g = gcd(clock.den, clock.step);
    let joint_den = i128::from(b.source_time_base_den) * rnum * speed_den;
    let units = right_base / g;
    let right_in = units as f64 * g as f64 / joint_den as f64;
    if authored(
        right_in,
        g,
        joint_den,
        1i128 << 50,
        "retimed split source in",
    )? != units
    {
        return Err("retimed split source in is not exactly representable".into());
    }
    Ok(Some(ExactSplit {
        left_duration: rec(local),
        right_duration: rec(clock.len as i128 - local),
        right_start: rec(cut),
        right_in,
        timewarp_cut: None,
    }))
}

/// Verify common-rate record indexing without any local subtraction of
/// large authored positions. Exact frame coordinates are canonicalized
/// with the same serialization ULP convention as the clip record lattice.
fn record_coordinate(fps: f64, absolute_time: f64) -> f64 {
    let absolute = absolute_time * fps;
    let n = absolute.round();
    let canonical = n / fps;
    let coordinate = if absolute_time.to_bits().abs_diff(canonical.to_bits()) <= 2 {
        n
    } else {
        absolute.floor()
    };
    coordinate
}

pub(super) fn record_index(c: &Clip, fps: f64, absolute_time: f64) -> usize {
    (record_coordinate(fps, absolute_time) - (c.start * fps).round()).max(0.) as usize
}
pub(super) fn contains(c: &Clip, fps: f64, absolute_time: f64) -> bool {
    let i = record_coordinate(fps, absolute_time);
    let begin = (c.start * fps).round();
    i >= begin && i < begin + (c.duration * fps).round()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn all_reduced_bounded_forward_rationals_are_canonical() {
        let mut count = 0;
        for q in 1..=MAX_RATE_DEN {
            for n in (q + 3) / 4..=4 * q {
                if gcd(n, q) != 1 {
                    continue;
                }
                let v = n as f64 / q as f64;
                assert_eq!(rate(v).unwrap(), (n, q));
                if v > 0.25 {
                    assert!(rate(f64::from_bits(v.to_bits() - 1)).is_err());
                }
                if v < 4. {
                    assert!(rate(f64::from_bits(v.to_bits() + 1)).is_err());
                }
                count += 1;
            }
        }
        assert_eq!(count, 1_143_422);
    }
}
