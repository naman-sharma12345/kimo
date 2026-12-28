//! Opt-in direct mono sample-domain gain. The legacy f32 stereo and split
//! overlap paths are not used. Serialize the *actual integer evaluator* in
//! the bed provenance, rather than a rounded display-time approximation.
use crate::{
    keyframe::{Ease, Prop},
    model::Audio,
};
use serde::Serialize;
const RATE: f64 = 48000.;
const MAX_LOCAL: f64 = 120. * RATE;
const MAX_KEYS: usize = 512;
fn tick(t: f64) -> Result<i64, String> {
    let x = t * RATE;
    let n = x.round();
    // Existing split_clip shifts retained keys via subtraction of f64
    // seconds and accumulates fade offsets. Near local zero the resulting
    // cancellation is not relative to the tiny remainder. < 1e-7 of one
    // sample (2.1 ps) bounds representational error in a <=120s native take
    // including repeated slices. Real fractional sample clocks still refuse.
    if !x.is_finite() || n.abs() > MAX_LOCAL || (x - n).abs() > 1e-7 {
        return Err(
            "native sample envelope requires exact signed 48k sample ticks within +/-120 seconds"
                .into(),
        );
    }
    Ok(n as i64)
}
#[derive(Serialize)]
#[serde(rename_all = "snake_case")]
enum Shape {
    Linear,
    EqualPower,
    Smooth,
}
impl Shape {
    fn gain(&self, n: i64, d: i64) -> f64 {
        if d == 0 || n >= d {
            return 1.;
        }
        if n <= 0 {
            return 0.;
        }
        let u = n as f64 / d as f64;
        match self {
            Self::Linear => u,
            Self::EqualPower => (u * std::f64::consts::FRAC_PI_2).sin(),
            Self::Smooth => u * u * (3. - 2. * u),
        }
    }
}
#[derive(Serialize)]
struct Edge {
    duration_ticks: i64,
    offset_ticks: i64,
}
impl Edge {
    fn new(duration: f64, offset: f64) -> Result<Self, String> {
        let d = tick(duration)?;
        let o = tick(offset)?;
        if d < 0 || o < 0 || (d == 0 && o != 0) {
            return Err("native sample envelope requires nonnegative fade duration and retained offset; inactive fade must have zero offset".into());
        }
        Ok(Self {
            duration_ticks: d,
            offset_ticks: o,
        })
    }
}
#[derive(Serialize)]
struct GainKey {
    tick: i64,
    value: f64,
    hold: bool,
}
#[derive(Serialize)]
struct Volume {
    base: f64,
    keys: Vec<GainKey>,
}
impl Volume {
    fn new(p: &Prop) -> Result<Self, String> {
        let valid = |v: f64| v.is_finite() && (0. ..=4.).contains(&v);
        if !valid(p.base) || !p.expr.is_empty() || p.keys.len() > MAX_KEYS {
            return Err(
                "native sample volume needs finite 0..4 gain, no expressions and at most 512 keys"
                    .into(),
            );
        }
        let mut keys = Vec::with_capacity(p.keys.len());
        for k in &p.keys {
            let t = tick(k.t)?;
            if !valid(k.v)
                || !matches!(k.ease, Ease::Linear | Ease::Hold)
                || k.bez.is_some()
                || k.out.is_some()
                || k.inn.is_some()
                || keys.last().is_some_and(|k: &GainKey| k.tick >= t)
            {
                return Err("native sample volume keys require strictly ordered exact ticks, 0..4 gain, linear/hold easing and no tangent/Bezier handles".into());
            }
            keys.push(GainKey {
                tick: t,
                value: k.v,
                hold: k.ease == Ease::Hold,
            });
        }
        Ok(Self { base: p.base, keys })
    }
    fn gain(&self, t: i64) -> f64 {
        let k = &self.keys;
        if k.is_empty() {
            return self.base;
        }
        let idx = k.partition_point(|key| key.tick < t);
        if idx == 0 {
            return k[0].value;
        }
        if idx == k.len() {
            return k.last().unwrap().value;
        }
        let a = &k[idx - 1];
        let b = &k[idx];
        if t == b.tick {
            return b.value;
        }
        if a.hold {
            return a.value;
        }
        a.value + (b.value - a.value) * ((t - a.tick) as f64 / (b.tick - a.tick) as f64)
    }
}
#[derive(Serialize)]
pub(super) struct Envelope {
    volume: Volume,
    shape: Shape,
    fade_in: Edge,
    fade_out: Edge,
}
impl Envelope {
    /// Strip only the supported fields for the caller's unchanged strict
    /// neutral-audio admission check. Never reset unsupported DSP or pan.
    pub(super) fn take(a: &mut Audio) -> Result<Self, String> {
        if a.fade_in_law.is_some() || a.fade_out_law.is_some() {
            return Err("typed legacy overlap fade laws are unsupported in native sample bed envelopes; use explicit independent ISO lane fades".into());
        }
        let shape = match a.fade_curve.as_str() {
            "" | "linear" => Shape::Linear,
            "equal_power" => Shape::EqualPower,
            "smooth" => Shape::Smooth,
            _ => return Err("unknown native sample fade shape".into()),
        };
        let result = Self {
            volume: Volume::new(&a.volume)?,
            shape,
            fade_in: Edge::new(a.fade_in, a.fade_in_offset)?,
            fade_out: Edge::new(a.fade_out, a.fade_out_offset)?,
        };
        a.volume = Prop::new(1.);
        a.fade_curve.clear();
        a.fade_in = 0.;
        a.fade_out = 0.;
        a.fade_in_offset = 0.;
        a.fade_out_offset = 0.;
        Ok(result)
    }
    #[inline]
    pub(super) fn gain(&self, t: u64, count: u64) -> f64 {
        // The half-open timeline samples at their exact starts; remaining
        // ticks is duration-local, not duration-local-1. A crop does not
        // alter either duration or local record origin.
        let t = t as i64;
        let count = count as i64;
        self.volume.gain(t)
            * self
                .shape
                .gain(t + self.fade_in.offset_ticks, self.fade_in.duration_ticks)
            * self.shape.gain(
                count - t + self.fade_out.offset_ticks,
                self.fade_out.duration_ticks,
            )
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn seconds(t: i64) -> f64 {
        t as f64 / RATE
    }
    #[test]
    fn split_preserves_both_edge_offsets_and_signed_key_segments() {
        let mut a = Audio::default();
        a.fade_in = seconds(300);
        a.fade_out = seconds(377);
        a.fade_curve = "smooth".into();
        a.volume.set_key(seconds(15), 0.2, Ease::Linear);
        a.volume.set_key(seconds(360), 0.95, Ease::Hold);
        a.volume.set_key(seconds(771), 0.1, Ease::Linear);
        let mut original = a.clone();
        let full = Envelope::take(&mut original).unwrap();
        for s in [1, 15, 216, 360, 634, 771, 999] {
            let mut left = a.clone();
            left.fade_out_offset += seconds(1000 - s);
            let mut right = a.clone();
            right.fade_in_offset += seconds(s);
            right.volume = right.volume.shifted(seconds(s));
            let l = Envelope::take(&mut left).unwrap();
            let r = Envelope::take(&mut right).unwrap();
            for pos in 0..1000 {
                let actual = if pos < s as u64 {
                    l.gain(pos, s as u64)
                } else {
                    r.gain(pos - s as u64, (1000 - s) as u64)
                };
                assert_eq!(actual, full.gain(pos, 1000));
            }
        }
        assert!(tick(1.5 / RATE).is_err());
        assert!(tick(-1.5 / RATE).is_err());
        assert_eq!(tick(-1. / RATE).unwrap(), -1);
    }
    #[test]
    fn exact_hold_boundary_and_complementary_laws() {
        let mut p = Prop::new(0.5);
        p.set_key(seconds(-3), 0.2, Ease::Hold);
        p.set_key(seconds(7), 0.8, Ease::Linear);
        let g = Volume::new(&p).unwrap();
        assert_eq!(g.gain(6), 0.2);
        assert_eq!(g.gain(7), 0.8);
        // A coherent constant-level handoff is linear; independent
        // equal-level squared weights follow the equal-power identity.
        for n in 0..=999 {
            let a = Shape::Linear.gain(n, 999);
            let b = Shape::Linear.gain(999 - n, 999);
            assert!((a + b - 1.).abs() < 2e-16);
            let a = Shape::EqualPower.gain(n, 999);
            let b = Shape::EqualPower.gain(999 - n, 999);
            assert!((a * a + b * b - 1.).abs() < 5e-16);
        }
    }
}
