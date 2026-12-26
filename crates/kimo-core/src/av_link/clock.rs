//! One exact lattice for picture frames and 48 kHz samples.
//! Keep edits in the lattice and round a sound boundary only when projecting.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Clock {
    pub num: u32,
    pub den: u32,
    pub hz: i64,
    pub frame: i64,
    pub sample: i64,
}
const MAX_TICK: i64 = 1 << 50;
impl Clock {
    pub fn from_fps(fps: f64) -> Result<Self, String> {
        let gcd = |mut a: i64, mut b: i64| {
            while b != 0 {
                let r = a % b;
                a = b;
                b = r;
            }
            a
        };
        // Admit exact integer and NTSC-rate projects, not rounded labels.
        // 29.97 (decimal) is a different clock from 30000/1001.
        let pair = if fps.is_finite() && (1.0..=480.0).contains(&fps) && fps == fps.round() {
            (fps as u32, 1)
        } else {
            [24000, 30000, 48000, 60000, 120000, 240000, 480000]
                .into_iter()
                .find(|n| (fps - *n as f64 / 1001.).abs() <= 1e-10)
                .map(|n| (n, 1001))
                .ok_or("linked A/V requires an exact integer or NTSC rational project frame rate")?
        };
        let (n, d) = pair;
        let hz = i64::from(n) / gcd(i64::from(n), 48000) * 48000;
        Ok(Self {
            num: n,
            den: d,
            hz,
            frame: hz / i64::from(n) * i64::from(d),
            sample: hz / 48000,
        })
    }
    pub fn checked(x: i64) -> Result<i64, String> {
        if (0..MAX_TICK).contains(&x) {
            Ok(x)
        } else {
            Err("linked clock outside supported nonnegative tick range".into())
        }
    }
    pub fn add(x: i64, delta: i64) -> Result<i64, String> {
        Self::checked(x.checked_add(delta).ok_or("linked edit tick overflow")?)
    }
    pub fn delta(self, frames: i64) -> Result<i64, String> {
        let ticks = frames
            .checked_mul(self.frame)
            .ok_or("linked delta overflow")?;
        if ticks.unsigned_abs() >= MAX_TICK as u64 {
            Err("linked delta outside exact tick range".into())
        } else {
            Ok(ticks)
        }
    }
    pub fn seconds(self, ticks: i64) -> f64 {
        ticks as f64 / self.hz as f64
    }
    pub fn admit(self, sec: f64, step: i64) -> Result<i64, String> {
        let raw = sec * self.hz as f64;
        let snapped = (raw / step as f64).round() * step as f64;
        // ULP allowance for arithmetic/JSON, never enough to silently move a
        // frame or a sample. Even at the upper bound use <= 1/16 tick.
        if !raw.is_finite()
            || (raw - snapped).abs() > (16. * f64::EPSILON * raw.abs().max(1.)).clamp(1e-7, 0.0625)
        {
            return Err(
                "linked media edge is not on its required picture-frame or audio-sample grid"
                    .into(),
            );
        }
        Self::checked(snapped as i64)
    }
    pub fn nearest_sample(self, ticks: i64) -> i64 {
        (ticks + self.sample / 2) / self.sample
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn thousand_edits_match_independent_rational_oracle_at_hour_mark() {
        for (n, d) in [(24000, 1001), (30000, 1001)] {
            let c = Clock::from_fps(n as f64 / d as f64).unwrap();
            let frame0 = (3600. * n as f64 / d as f64).floor() as i64;
            let mut frame = frame0;
            let initial = c.delta(frame).unwrap();
            let mut tick = initial;
            let mut seed = 39u64;
            for _ in 0..1000 {
                seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
                let shift = ((seed >> 32) % 13) as i64 - 6;
                frame += shift;
                tick = Clock::add(tick, c.delta(shift).unwrap()).unwrap();
                let expect =
                    (2_i128 * frame as i128 * d as i128 * 48000 + n as i128) / (2 * n as i128);
                assert_eq!(c.nearest_sample(tick), expect as i64);
                assert_eq!(c.admit(c.seconds(tick), c.frame).unwrap(), tick);
            }
            assert_eq!(
                Clock::add(tick, c.delta(frame0 - frame).unwrap()).unwrap(),
                initial
            );
        }
        assert!(Clock::from_fps(29.97).is_err());
    }
}
