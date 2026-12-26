//! Same-track occupancy for linked A/V edit plans. Preserve the original
//! picture interval policy, and additionally check audible native sample
//! placement (including ordinary split audio and embedded composition tails).
use super::{Clock, Member};
use crate::model::{Clip, Project, Source, TimeMode};

#[derive(Clone, Copy)]
pub(super) struct Occupied {
    picture: (f64, f64),
    pub(super) sound: Option<(i64, i64)>,
}
fn sample(n: f64) -> Result<i64, String> {
    if !n.is_finite() || n < 0. || n >= 9007199254740992. || n >= usize::MAX as f64 / 16. {
        return Err("linked sound occupancy outside exact addressable sample range".into());
    }
    Ok(n as i64)
}
fn audible(p: &Project, c: &Clip) -> bool {
    if c.audio.mute
        || c.duration <= 0.
        || (c.time_remap.is_none() && matches!(c.time_mode, TimeMode::Freeze { .. }))
    {
        return false;
    }
    match &c.source {
        Source::Media { asset } => p
            .assets
            .get(asset)
            .is_none_or(|a| !crate::render::is_still_path(&a.path) && !a.path.ends_with(".kimopx")),
        Source::Precomp { .. } => true,
        _ => false,
    }
}
/// Match `audio::nested::mix_tracks`: unlinked flat media uses the legacy
/// floor-start + floor-duration; a nested instance or strict linked sound
/// uses exact half-open ceil edges. Potential media sound is conservatively
/// considered occupied unless explicitly silent/still; planning never reads
/// unverified external audio to guess silence.
pub(super) fn audio(
    p: &Project,
    c: &Clip,
    linked_sound: bool,
) -> Result<Option<(i64, i64)>, String> {
    if !audible(p, c) {
        return Ok(None);
    }
    let (v, _) = crate::audio::audio_view(c);
    let snap = crate::audio::nested::snap;
    let sr = crate::audio::SR as f64;
    let start = snap(v.start * sr);
    let exact = linked_sound || matches!(&c.source, Source::Precomp { .. });
    let (first, last) = if exact {
        (
            sample(start.ceil())?,
            sample(snap(start + v.duration * sr).ceil())?,
        )
    } else {
        let first = sample(start.floor())?;
        (
            first,
            first
                .checked_add(sample(snap(v.duration * sr).floor())?)
                .ok_or("linked sound occupancy overflow")?,
        )
    };
    if last < first {
        return Err("invalid linked sound occupancy interval".into());
    }
    Ok((first < last).then_some((first, last)))
}
impl Occupied {
    pub(super) fn clip(
        p: &Project,
        c: &Clip,
        linked_sound: bool,
        check_sound: bool,
    ) -> Result<Self, String> {
        Ok(Self {
            picture: (c.start, c.start + c.duration),
            sound: if check_sound {
                audio(p, c, linked_sound)?
            } else {
                None
            },
        })
    }
    pub(super) fn member(m: &Member, k: Clock) -> Result<Self, String> {
        let (start, duration, _) = m.projected(k)?;
        Ok(Self {
            picture: (start, start + duration),
            sound: (!m.picture).then(|| (k.nearest_sample(m.start), k.nearest_sample(m.end))),
        })
    }
    pub(super) fn picture_overlap(self, other: Self) -> bool {
        self.picture.0 < other.picture.1 - 1e-9 && self.picture.1 > other.picture.0 + 1e-9
    }
    pub(super) fn sound_overlap(self, other: Self) -> bool {
        self.sound
            .zip(other.sound)
            .is_some_and(|(a, b)| a.0 < b.1 && b.0 < a.1)
    }
}
