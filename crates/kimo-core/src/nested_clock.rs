//! Source position inside an embedded sequence. The parent gates visibility;
//! its keys, fades and effects remain on the parent-local presentation clock.
use crate::model::{Clip, Project, TimeMode};

#[derive(Clone, Copy, Debug)]
pub(crate) struct ForwardClock {
    offset: f64,
    rate: f64,
}

impl ForwardClock {
    fn geometry(c: &Clip) -> Result<Self, String> {
        let clock = Self {
            offset: c.in_point,
            rate: c.speed,
        };
        if !c.duration.is_finite()
            || c.duration < 0.
            || !clock.offset.is_finite()
            || clock.offset < 0.
            || !clock.rate.is_finite()
            || clock.rate <= 0.
            || !clock.source_at(c.duration).is_finite()
        {
            return Err(format!(
                "nested composition {}: invalid interval, source in or playback rate",
                c.id
            ));
        }
        if c.retimed() || !c.speed_blend.is_off() {
            return Err(format!("nested composition {}: nonlinear retime or frame blending is not supported; use a constant rate or render the sequence first", c.id));
        }
        Ok(clock)
    }

    pub(crate) fn from_clip(c: &Clip) -> Result<Self, String> {
        if !matches!(c.time_mode, TimeMode::Normal) {
            return Err(format!(
                "nested composition {}: a forward audio clock requires normal playback",
                c.id
            ));
        }
        Self::geometry(c)
    }

    pub(crate) fn source_at(self, local: f64) -> f64 {
        self.offset + local * self.rate
    }

    /// Avoid converting an integer sample index to seconds and back before
    /// interpolation; e.g. a unity-rate impulse stays on its exact sample.
    pub(crate) fn source_sample_at(self, frame: usize, rate_hz: u32) -> f64 {
        self.offset * f64::from(rate_hz) + frame as f64 * self.rate
    }
}

/// `local` is the actual presentation sample (including optional posterize
/// or echo); reverse begins at the last *displayed* sample, not the excluded
/// out-point. Fractional/rational-speed child time isn't project-frame rounded.
pub(crate) fn picture_at(c: &Clip, local: f64, fps: f64) -> Result<f64, String> {
    let clock = ForwardClock::geometry(c)?;
    if !local.is_finite() || !fps.is_finite() || fps <= 0. {
        return Err(format!(
            "nested composition {}: non-finite time or invalid frame rate",
            c.id
        ));
    }
    let t = match c.time_mode {
        TimeMode::Normal => local,
        TimeMode::Reverse => {
            // Treat sub-frame noise near an integral duration as a whole frame.
            let n = c.duration * fps;
            let n = if (n - n.round()).abs() < 1e-7 {
                n.round()
            } else {
                n.ceil()
            };
            ((n - 1.).max(0.) / fps - local).max(0.)
        }
        TimeMode::Freeze { at } if at.is_finite() && at >= 0. => at,
        TimeMode::Freeze { .. } => {
            return Err(format!(
                "nested composition {}: invalid freeze offset",
                c.id
            ))
        }
    };
    let time = clock.source_at(t);
    if time.is_finite() {
        Ok(time)
    } else {
        Err(format!("nested composition {}: source time overflow", c.id))
    }
}

/// Only independently rated linked sequences sample-and-hold their authored
/// presentation clock. PCM deliberately uses ForwardClock without this step.
pub(crate) fn picture_at_for_scope(p: &Project, c: &Clip, local: f64) -> Result<f64, String> {
    let t = picture_at(c, local, p.fps)?;
    let fps = crate::sequence::rate::instance_fps(p, c)?;
    if fps != p.fps {
        // local arrived via record_time - clip.start. At hour-long
        // record positions, the cancellation may be several ULPs of
        // the small local coordinate even at an exact rational frame.
        // Reverse also subtracts a local time from its duration lattice.
        // A true freeze does not depend on the record-time subtraction.
        let uncertainty = if matches!(c.time_mode, TimeMode::Freeze { .. }) {
            0.
        } else {
            let duration = if matches!(c.time_mode, TimeMode::Reverse) {
                c.duration.abs()
            } else {
                0.
            };
            4. * f64::EPSILON
                * (c.start.abs() + (c.start + local).abs() + duration + 1.)
                * c.speed.abs()
        };
        crate::sequence::rate::held_time(t, fps, uncertainty)
    } else {
        Ok(t)
    }
}
