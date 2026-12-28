//! Reviewed half-open multicamera picture-only replacement. The existing
//! multicam recipe remains editable; its actual audio strip is never rebuilt.
use super::*;
use crate::editorial::Multicam;
use std::{
    collections::{BTreeMap, BTreeSet, HashSet},
    sync::Arc,
};

const MAX_SWITCHES: usize = 4096;
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    multicam_id: String,
    record_in_frame: i64,
    record_out_frame: i64,
    angle: usize,
}
fn request(a: &Value, apply: bool) -> Result<Request, String> {
    let mut v = a.clone();
    if apply {
        v.as_object_mut()
            .ok_or("multicam range requires an object")?
            .remove("expected_plan_sha256");
    }
    let r: Request =
        serde_json::from_value(v).map_err(|e| format!("invalid multicam picture range: {e}"))?;
    if r.record_in_frame < 0 || r.record_out_frame <= r.record_in_frame {
        return Err(
            "multicam picture range needs a nonempty half-open record frame interval".into(),
        );
    }
    Ok(r)
}
pub(super) fn digest(clips: &[Arc<Clip>]) -> Result<String, String> {
    Ok(crate::deps::sha256_hex(
        &serde_json::to_vec(clips).map_err(|e| e.to_string())?,
    ))
}
pub(super) fn key(t: f64, angle: usize) -> String {
    format!("{:016x}:{angle}", t.to_bits())
}
pub(super) fn af(k: Clock, t: f64) -> Result<i64, String> {
    Ok(k.admit(t, k.frame)? / k.frame)
}
fn normal(p: &Project, c: &Clip) -> Result<String, String> {
    let Source::Media { asset } = &c.source else {
        return Err("verified multicam range requires original media recipes".into());
    };
    if c.speed != 1.
        || c.retimed()
        || !matches!(c.time_mode, TimeMode::Normal)
        || c.transition_in.is_some()
        || c.audio.lead != 0.
        || c.audio.tail != 0.
        || c.audio.reverse
        || c.parent.is_some()
        || !crate::model::clip_refs(c).is_empty()
        || c.tags.iter().any(|x| x.starts_with("blur_fill:"))
    {
        return Err("verified multicam range requires forward unbound static media without transitions or split edits".into());
    }
    source_patch::static_appearance(p, c)?;
    Ok(asset.clone())
}
pub(super) fn picture_clip(
    p: &Project,
    g: &Multicam,
    k: Clock,
    angle: usize,
    id: &str,
    start: i64,
    end: i64,
) -> Result<(Clip, i64), String> {
    let r = g
        .angles
        .get(angle)
        .ok_or("unknown multicam picture angle")?;
    let asset = normal(p, r)?;
    if crate::render::original_vfr::has_binding(p, &asset) {
        return Err("verified multicam needs CFR picture; registered native VFR original must be conformed explicitly".into());
    }
    let a = p
        .assets
        .get(&asset)
        .ok_or("missing multicam picture asset")?;
    if a.width == 0
        || a.height == 0
        || !a.fps.is_finite()
        || (a.fps - p.fps).abs() > 1e-10
        || r.props.get("audio_only").is_some_and(|v| v.base >= 0.5)
    {
        return Err("selected multicam angle must be native matching-rate picture, not an audio-only recorder".into());
    }
    let left = af(k, r.start)?;
    let right = af(k, r.start + r.duration)?;
    if start < left || end > right || end <= start {
        return Err("multicam range exceeds original picture angle handles".into());
    }
    let origin = af(k, r.in_point)?
        .checked_add(start - left)
        .ok_or("multicam source frame overflow")?;
    let stop = origin
        .checked_add(end - start)
        .ok_or("multicam source exclusive frame overflow")?;
    let mut c = r.clone();
    c.id = id.into();
    c.name = None;
    c.audio.mute = true;
    c.start = k.seconds(Clock::checked(k.delta(start)?)?);
    c.duration = k.seconds(Clock::checked(k.delta(end - start)?)?);
    c.in_point = k.seconds(Clock::checked(k.delta(origin)?)?);
    Ok((c, stop))
}
fn same_picture(actual: &Clip, mut want: Clip, k: Clock) -> Result<(), String> {
    if af(k, actual.start)? != af(k, want.start)?
        || af(k, actual.start + actual.duration)? != af(k, want.start + want.duration)?
        || af(k, actual.in_point)? != af(k, want.in_point)?
    {
        return Err(
            "generated multicam picture source/record clock disagrees with its recipe".into(),
        );
    }
    // Preserve prior floating projection bits for unchanged pieces; the
    // authoritative frame ordinals already matched exactly above.
    (want.start, want.duration, want.in_point) = (actual.start, actual.duration, actual.in_point);
    if serde_json::to_vec(&want).map_err(|e| e.to_string())?
        != serde_json::to_vec(actual).map_err(|e| e.to_string())?
    {
        return Err(
            "generated multicam picture appearance or role differs from static recipe".into(),
        );
    }
    Ok(())
}
/// Ordered persistent sound identities, with the original "audio" alias
/// retained for the first recorder for legacy consumers.
pub(super) fn audio_keys(g: &Multicam) -> Result<Vec<(String, usize)>, String> {
    if g.native_audio_angles.is_empty() {
        return Ok(vec![("audio".into(), g.audio_angle)]);
    }
    let n = g.native_audio_angles.len();
    let pics = g
        .angles
        .len()
        .checked_sub(n)
        .ok_or("invalid native recorder angle count")?;
    if !(1..=4).contains(&n)
        || !(2..=8).contains(&pics)
        || g.audio_angle != pics
        || g.native_audio_angles
            .iter()
            .copied()
            .ne(pics..g.angles.len())
    {
        return Err("invalid reviewed native multicam fixed recorder angle inventory".into());
    }
    Ok(g.native_audio_angles
        .iter()
        .copied()
        .enumerate()
        .map(|(i, a)| {
            (
                if i == 0 {
                    "audio".into()
                } else {
                    format!("audio:{a}")
                },
                a,
            )
        })
        .collect())
}
pub(super) fn audio_bounds(k: Clock, start: i64, end: i64) -> Result<(i64, i64), String> {
    let left = k.delta(start)?;
    let right = k.delta(end)?;
    if left < 0 || right <= left {
        return Err("invalid native multicam record frame range".into());
    }
    // Absolute picture edges are independently rounded once. Never round a
    // duration or an offset incrementally at fractional NTSC boundaries.
    let a = k
        .nearest_sample(left)
        .checked_mul(k.sample)
        .ok_or("native sound boundary overflow")?;
    let b = k
        .nearest_sample(right)
        .checked_mul(k.sample)
        .ok_or("native sound boundary overflow")?;
    Ok((Clock::checked(a)?, Clock::checked(b)?))
}
#[derive(Default)]
pub(super) struct VerifiedExtents {
    pub packet: BTreeMap<source_patch::ProofKey, i64>,
    pub native: revision_merge::sealed_sources::NativeExtents,
}
fn audio_extent(
    p: &Project,
    g: &Multicam,
    k: Clock,
    c: &Clip,
    angle: usize,
    start: i64,
    end: i64,
    ext: &mut VerifiedExtents,
) -> Result<(), String> {
    let recipe = g
        .angles
        .get(angle)
        .ok_or("missing fixed multicam audio recipe")?;
    let asset = normal(p, recipe)?;
    if normal(p, c)? != asset
        || c.audio.mute
        || c.props.get("audio_only").is_none_or(|v| v.base < 0.5)
    {
        return Err(
            "verified multicam range requires the original continuous generated sound-only bed"
                .into(),
        );
    }
    let a = p.assets.get(&asset).ok_or("missing fixed audio original")?;
    if a.width != 0 || a.height != 0 || a.fps != 0. {
        return Err("fixed multicam bed must be a separate native PCM recorder asset".into());
    }
    let rec_in = k.admit(c.start, k.sample)?;
    let rec_out = k.admit(c.start + c.duration, k.sample)?;
    let (want_in, want_out) = if g.native_audio_angles.is_empty() {
        (k.delta(start)?, k.delta(end)?)
    } else {
        audio_bounds(k, start, end)?
    };
    if rec_in != want_in || rec_out != want_out || rec_out <= rec_in {
        return Err("fixed audio bed must span the exact group on native 48 kHz samples".into());
    }
    let orig_start = k.admit(recipe.start, k.sample)?;
    let orig_end = k.admit(recipe.start + recipe.duration, k.sample)?;
    if !g.native_audio_angles.is_empty() {
        if (orig_start, orig_end) != (rec_in, rec_out) {
            return Err(
                "reviewed fixed recorder recipe must match exact independent record sample window"
                    .into(),
            );
        }
        let mut want = recipe.clone();
        want.id = c.id.clone();
        want.name = None;
        (want.start, want.duration, want.in_point) = (c.start, c.duration, c.in_point);
        if serde_json::to_vec(&want).map_err(|e| e.to_string())?
            != serde_json::to_vec(c).map_err(|e| e.to_string())?
        {
            return Err(
                "reviewed fixed recorder strip state differs from its committed original recipe"
                    .into(),
            );
        }
    }
    if let Some(clock) = &c.audio.native_pcm_clock {
        // Native source phase and record time are independent. An odd 96k
        // sample source origin is valid even though it has no 48k coordinate.
        if g.native_audio_angles.is_empty()
            || recipe.audio.native_pcm_clock.as_ref() != Some(clock)
            || !matches!(clock.rate, 48000 | 96000)
        {
            return Err(
                "reviewed native recorder certificate disagrees with managed recipe".into(),
            );
        }
        let pin = p
            .editorial
            .pinned_media
            .get(&asset)
            .ok_or("missing native recorder original pin")?;
        if pin.sha256 != clock.sha256
            || pin.bytes != clock.bytes
            || !matches!(pin.extension.as_str(), "wav" | "wave")
        {
            return Err(
                "native recorder certificate disagrees with reviewed WAVE original identity".into(),
            );
        }
        let first =
            crate::audio::native_pcm::samples(c.in_point, clock.rate).map_err(|e| e.to_string())?;
        if crate::audio::native_pcm::samples(recipe.in_point, clock.rate)
            .map_err(|e| e.to_string())?
            != first
        {
            return Err(
                "fixed native recorder source sample origin disagrees with its recipe".into(),
            );
        }
        let record_count = (rec_out - rec_in) / k.sample;
        let count = u64::try_from(record_count)
            .map_err(|_| "negative fixed audio duration")?
            .checked_mul(u64::from(clock.rate) / 48000)
            .ok_or("native recorder extent overflow")?;
        let extent = revision_merge::sealed_sources::NativeExtent {
            rate: clock.rate,
            first,
            exclusive: first
                .checked_add(count)
                .ok_or("native recorder extent overflow")?,
            expected: Some(clock.clone()),
        };
        extent.check_clock(clock)?;
        revision_merge::sealed_sources::add_native(&mut ext.native, asset, extent)?;
    } else {
        if recipe.audio.native_pcm_clock.is_some() {
            return Err("missing generated native recorder certificate".into());
        }
        let src = k.admit(c.in_point, k.sample)?;
        let orig_src = k.admit(recipe.in_point, k.sample)?;
        if orig_start > rec_in
            || orig_end < rec_out
            || Clock::add(orig_src, rec_in - orig_start)? != src
            || (!g.native_audio_angles.is_empty() && orig_src != src)
        {
            return Err("fixed audio bed source sample origin disagrees with its recipe".into());
        }
        let stop = Clock::add(src, rec_out - rec_in)? / k.sample;
        let e = ext.packet.entry((asset, false)).or_default();
        *e = (*e).max(stop);
    }
    Ok(())
}
#[derive(Clone)]
struct Old {
    start: i64,
    end: i64,
    angle: usize,
    relative: f64,
    id: String,
    c: Arc<Clip>,
}
fn record_source(ext: &mut BTreeMap<source_patch::ProofKey, i64>, c: &Clip, exclusive: i64) {
    let Source::Media { asset } = &c.source else {
        unreachable!()
    };
    let e = ext.entry((asset.clone(), true)).or_default();
    *e = (*e).max(exclusive);
}
pub(super) fn reserve_ids(p: &Project) -> Result<HashSet<String>, String> {
    fn tracks(
        t: &[crate::model::Track],
        ids: &mut HashSet<String>,
        depth: usize,
    ) -> Result<(), String> {
        if depth > 32 {
            return Err("multicam ID scope exceeds nested depth bound".into());
        }
        ids.extend(t.iter().map(|t| t.id.clone()));
        for c in t.iter().flat_map(|t| &t.clips) {
            crate::guard::check();
            ids.insert(c.id.clone());
            if let Source::Precomp { tracks: t, .. } = &c.source {
                tracks(t, ids, depth + 1)?;
            }
        }
        Ok(())
    }
    let mut ids = HashSet::new();
    tracks(&p.tracks, &mut ids, 0)?;
    for s in p.editorial.sequences.values() {
        tracks(&s.tracks, &mut ids, 0)?;
    }
    for vs in p.editorial.sequence_versions.values() {
        for v in vs.values() {
            for s in v.sources.values() {
                tracks(&s.tracks, &mut ids, 0)?;
            }
        }
    }
    for (gid, g) in &p.editorial.multicams {
        ids.insert(gid.clone());
        ids.extend(g.angles.iter().map(|c| c.id.clone()));
        ids.extend(g.generated_ids.values().cloned());
    }
    Ok(ids)
}
pub(super) fn allocate(p: &mut Project, ids: &mut HashSet<String>) -> Result<String, String> {
    let n = p.next_id;
    let id = format!("clip{n}");
    if !ids.insert(id.clone()) {
        return Err(format!("multicam generated ID collision: {id}"));
    }
    p.next_id = n
        .checked_add(1)
        .ok_or("multicam generated ID counter overflow")?;
    Ok(id)
}
fn audit(
    p: &Project,
    gid: &str,
    affected: &[Old],
    candidate: &mut Project,
    k: Clock,
) -> Result<(), String> {
    if affected.is_empty() {
        return Ok(());
    }
    let ids = affected
        .iter()
        .map(|o| o.id.as_str())
        .collect::<HashSet<_>>();
    if !p.hooks.is_empty()
        || p.grade_scopes
            .clip_bindings
            .keys()
            .any(|id| ids.contains(id.as_str()))
        || p.grade_scopes
            .groups
            .iter()
            .any(|g| g.clips.iter().any(|id| ids.contains(id.as_str())))
        || p.editorial
            .captions
            .values()
            .any(|g| g.clips.iter().any(|c| ids.contains(c.as_str())))
        || p.editorial.group_origins.iter().any(|(id, g)| {
            ids.contains(id.as_str())
                || g.before
                    .iter()
                    .any(|(a, b)| ids.contains(a.as_str()) || ids.contains(b.as_str()))
        })
        || p.tracks.iter().flat_map(|t| &t.clips).any(|c| {
            c.tags.iter().any(|t| t.starts_with("blur_fill:"))
                || c.effects
                    .iter()
                    .any(|e| e.strings.get("fill").is_some_and(|s| s == "1"))
        })
    {
        return Err("verified multicam range refuses live hook, caption, ungroup-order or linked blur-fill state".into());
    }
    // Use the full ordinary source-edit binding audit. Only this explicitly
    // reviewed multicam owner is exempted from the generic managed-track guard.
    let mut scope = p.clone();
    scope.editorial.multicams.remove(gid);
    let members = affected
        .iter()
        .map(|o| {
            let Source::Media { asset } = &o.c.source else {
                unreachable!()
            };
            Member {
                clip_id: o.id.clone(),
                track_id: String::new(),
                asset_id: asset.clone(),
                picture: true,
                start: o.start * k.frame,
                end: o.end * k.frame,
                source_in: 0,
            }
        })
        .collect::<Vec<_>>();
    range_extract::audit_member_scope(&scope, members.iter(), candidate)
}
// Shared strict review of an existing committed recipe. An editorial merge
// must validate the actual generated native clips, not merely trust a saved
// recipe digest or re-build the fixed audio strip.
struct Existing<'a> {
    g: &'a Multicam,
    start: i64,
    end: i64,
    index: usize,
    old: BTreeMap<i64, Old>,
    audio: Vec<(String, &'a Arc<Clip>)>,
    extents: VerifiedExtents,
}
fn inspect_committed<'a>(p: &'a Project, gid: &str, k: Clock) -> Result<Existing<'a>, String> {
    let g = p
        .editorial
        .multicams
        .get(gid)
        .ok_or("unknown multicam recipe")?;
    let start = af(k, g.start)?;
    let end = af(k, g.start + g.duration)?;
    if g.grid_fps != Some(p.fps)
        || !(2..=16).contains(&g.angles.len())
        || !(1..=MAX_SWITCHES).contains(&g.switches.len())
        || g.audio_angle >= g.angles.len()
    {
        return Err("verified multicam range needs a modern exact-grid picture group, a picture angle and contained record range".into());
    }
    if p.editorial
        .multicams
        .iter()
        .any(|(id, o)| id != gid && o.track_id == g.track_id)
    {
        return Err("ambiguous multicam track ownership".into());
    }
    let index = p
        .tracks
        .iter()
        .position(|t| t.id == g.track_id)
        .ok_or("missing generated multicam track")?;
    let track = &p.tracks[index];
    if p.tracks.iter().filter(|t| t.id == g.track_id).count() != 1 {
        return Err("ambiguous multicam track identity".into());
    }
    super::index(p)?;
    let sound_keys = audio_keys(g)?;
    if g.generated_ids.len() != g.switches.len() + sound_keys.len()
        || track.clips.len() != g.switches.len() + sound_keys.len()
        || g.generated_digest.as_deref() != Some(digest(&track.clips)?.as_str())
    {
        return Err("generated multicam track was manually modified or lacks a complete committed recipe; flatten or restore it first".into());
    }
    let mut extents = VerifiedExtents::default();
    if !g.native_audio_angles.is_empty() {
        // Preserve the full usable source coverage, including cameras not
        // currently selected anywhere. The interval may be staggered; only
        // an actual selected switch requires a given camera's availability.
        let mut ids = HashSet::new();
        for (angle, c) in g.angles.iter().enumerate() {
            if c.id.is_empty() || !ids.insert(&c.id) || p.find_clip(&c.id).is_some() {
                return Err("reviewed native multicam angle identity is ambiguous".into());
            }
            if angle < g.audio_angle {
                let a = af(k, c.start)?;
                let b = af(k, c.start + c.duration)?;
                if a >= end || b <= start {
                    return Err("reviewed native camera availability does not overlap group".into());
                }
                let (want, stop) = picture_clip(p, g, k, angle, "", a, b)?;
                record_source(&mut extents.packet, &want, stop);
            }
        }
    }
    let mut old = BTreeMap::new();
    for (i, (relative, angle)) in g.switches.iter().enumerate() {
        crate::guard::check();
        let a = af(k, g.start + relative)?;
        let b = g
            .switches
            .get(i + 1)
            .map(|v| af(k, g.start + v.0))
            .transpose()?
            .unwrap_or(end);
        if (i == 0 && a != start)
            || a < start
            || b > end
            || b <= a
            || sound_keys.iter().any(|(_, n)| n == angle)
        {
            return Err("malformed exact multicam switch geometry".into());
        }
        let id = g
            .generated_ids
            .get(&key(*relative, *angle))
            .ok_or("missing stable generated multicam picture ID")?;
        let c = &track.clips[i];
        if c.id != *id || is_member(p, id) {
            return Err(
                "multicam generated picture identities or linked ownership disagree".into(),
            );
        }
        let (want, stop) = picture_clip(p, g, k, *angle, id, a, b)?;
        same_picture(c, want, k)?;
        record_source(&mut extents.packet, c, stop);
        old.insert(
            a,
            Old {
                start: a,
                end: b,
                angle: *angle,
                relative: *relative,
                id: id.clone(),
                c: c.clone(),
            },
        );
    }
    let mut audio = vec![];
    for (i, (key, angle)) in sound_keys.into_iter().enumerate() {
        let c = track
            .clips
            .get(g.switches.len() + i)
            .ok_or("missing fixed recorder strip")?;
        if g.generated_ids.get(&key) != Some(&c.id) || is_member(p, &c.id) {
            return Err("fixed multicam audio identity disagrees".into());
        }
        audio_extent(p, g, k, c, angle, start, end, &mut extents)?;
        audio.push((key, c));
    }
    Ok(Existing {
        g,
        start,
        end,
        index,
        old,
        audio,
        extents,
    })
}
pub(super) fn verify_committed(
    p: &Project,
    gid: &str,
    k: Clock,
) -> Result<VerifiedExtents, String> {
    Ok(inspect_committed(p, gid, k)?.extents)
}
/// Saved schema25 requires a complete coherent native recipe projection,
/// never a malformed partial sound inventory that an older rebuild could
/// silently lose. Offline pins remain valid structurally.
pub(super) fn validate_native_profiles(p: &Project) -> Result<(), String> {
    let mut n = 0usize;
    let mut recipe_ids = HashSet::new();
    for (id, g) in &p.editorial.multicams {
        if g.native_audio_angles.is_empty() {
            if g.generated_ids.keys().any(|k| k.starts_with("audio:")) {
                return Err(
                    "reviewed native multicam missing complete fixed recorder inventory".into(),
                );
            }
            continue;
        }
        let mut roles = HashSet::new();
        for c in &g.angles {
            if !recipe_ids.insert(&c.id)
                || c.name.as_ref().is_none_or(|r| {
                    r.is_empty()
                        || r.len() > 64
                        || !r
                            .bytes()
                            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-' | b'.'))
                        || !roles.insert(r)
                })
            {
                return Err(
                    "reviewed native multicam has ambiguous angle IDs or recorder/camera roles"
                        .into(),
                );
            }
        }
        n += 1;
        if n > 128 {
            return Err("reviewed native multicam group bound exceeded".into());
        }
        let k = Clock::from_fps(p.fps)?;
        let ext = verify_committed(p, id, k)?;
        for ((asset, picture), extent) in ext.packet {
            if !p.editorial.pinned_media.contains_key(&asset) {
                return Err("reviewed native multicam requires every original pin".into());
            }
            let a = p
                .assets
                .get(&asset)
                .ok_or("reviewed native multicam original missing")?;
            let end = if picture {
                k.seconds(k.delta(extent)?)
            } else {
                extent as f64 / 48000.
            };
            if !a.duration.is_finite() || a.duration <= 0. || end > a.duration + 1e-6 {
                return Err(
                    "reviewed native multicam source extent exceeds pinned metadata".into(),
                );
            }
        }
        for (asset, extent) in ext.native {
            let a = p
                .assets
                .get(&asset)
                .ok_or("reviewed native recorder original missing")?;
            if !p.editorial.pinned_media.contains_key(&asset)
                || !a.duration.is_finite()
                || a.duration <= 0.
                || extent.exclusive as f64 / f64::from(extent.rate) > a.duration + 1e-6
            {
                return Err(
                    "reviewed native recorder source extent exceeds pinned metadata".into(),
                );
            }
        }
    }
    if super::managed_native_recorder_has(p) {
        crate::audio::native_pcm::validate_project(p)?;
    }
    Ok(())
}
fn run(s: &mut Session, a: &Value, apply: bool) -> Result<Value, String> {
    let r = request(a, apply)?;
    let p = &s.project;
    validate(p)?;
    crate::sequence::validate_snapshot(p)?;
    crate::guard::check_project(p, crate::guard::limits())?;
    let h = crate::sequence::plan_state::digest(p, &r, b"kimo-multicam-picture-range-v1")?;
    if apply && str_arg(a, "expected_plan_sha256")? != h {
        return Err("stale verified multicam range plan; preview again".into());
    }
    let k = Clock::from_fps(p.fps)?;
    let Existing {
        g,
        start,
        end,
        index,
        old,
        audio,
        mut extents,
    } = inspect_committed(p, &r.multicam_id, k)?;
    if p.tracks[index].locked {
        return Err("generated multicam track is locked".into());
    }
    if r.angle >= g.angles.len()
        || audio_keys(g)?.iter().any(|(_, n)| *n == r.angle)
        || r.record_in_frame < start
        || r.record_out_frame > end
    {
        return Err(
            "verified multicam range needs a picture angle and contained record range".into(),
        );
    }
    let lo = r.record_in_frame;
    let hi = r.record_out_frame;
    let angle_at = |f: i64| {
        old.range(..=f)
            .next_back()
            .map(|(_, o)| o.angle)
            .ok_or("no prior multicam switch")
    };
    let changed = old
        .values()
        .any(|o| o.start < hi && o.end > lo && o.angle != r.angle);
    // Even a no-op plan checks the explicit requested original's handles.
    let (want, stop) = picture_clip(p, g, k, r.angle, "", lo, hi)?;
    record_source(&mut extents.packet, &want, stop);
    let mut switches = old
        .iter()
        .map(|(f, o)| (*f, o.angle))
        .collect::<BTreeMap<_, _>>();
    if changed {
        switches.retain(|f, _| *f < lo || *f >= hi);
        if lo == start || angle_at(lo - 1)? != r.angle {
            switches.insert(lo, r.angle);
        }
        if hi < end && !switches.contains_key(&hi) && angle_at(hi)? != r.angle {
            switches.insert(hi, angle_at(hi)?);
        }
    }
    if switches.len() > MAX_SWITCHES {
        return Err("verified multicam switch limit exceeded".into());
    }
    let affected = old
        .values()
        .filter(|o| {
            switches.get(&o.start) != Some(&o.angle)
                || switches
                    .range((
                        std::ops::Bound::Excluded(o.start),
                        std::ops::Bound::Unbounded,
                    ))
                    .next()
                    .map(|(f, _)| *f)
                    .unwrap_or(end)
                    != o.end
        })
        .cloned()
        .collect::<Vec<_>>();
    let mut candidate = p.clone();
    audit(p, &r.multicam_id, &affected, &mut candidate, k)?;
    let mut ids = reserve_ids(p)?;
    let mut generated = BTreeMap::new();
    let mut recipe = g.clone();
    let mut new_clips = vec![];
    let mut rows = vec![];
    recipe.switches.clear();
    for (&st, &angle) in &switches {
        crate::guard::check();
        let en = switches
            .range((std::ops::Bound::Excluded(st), std::ops::Bound::Unbounded))
            .next()
            .map(|(f, _)| *f)
            .unwrap_or(end);
        let prior = old.get(&st).filter(|o| o.angle == angle);
        let relative = old
            .get(&st)
            .map(|o| o.relative)
            .unwrap_or_else(|| st as f64 / p.fps - g.start);
        let id = if let Some(o) = prior {
            o.id.clone()
        } else {
            allocate(&mut candidate, &mut ids)?
        };
        let c = if let Some(o) = prior.filter(|o| o.end == en) {
            o.c.clone()
        } else {
            let (c, stop) = picture_clip(p, g, k, angle, &id, st, en)?;
            record_source(&mut extents.packet, &c, stop);
            Arc::new(c)
        };
        recipe.switches.push((relative, angle));
        generated.insert(key(relative, angle), id.clone());
        rows.push(json!({"clip_id":id,"angle":angle,"record_in_frame":st,"record_out_frame":en,"source_in_frame":af(k,c.in_point)?,"unchanged":prior.is_some_and(|o|o.end==en)}));
        new_clips.push(c);
    }
    // The real audio strip is carried unchanged, rather than reconstructed
    // from source recipe or mapped into the new picture segments.
    for (key, c) in &audio {
        new_clips.push((*c).clone());
        generated.insert(key.clone(), c.id.clone());
    }
    recipe.generated_ids = generated;
    recipe.generated_digest = Some(digest(&new_clips)?);
    candidate.tracks[index].clips = new_clips;
    candidate
        .editorial
        .multicams
        .insert(r.multicam_id.clone(), recipe);
    // No removed target may cause the enclosing dispatcher to clear a
    // reference elsewhere, and sequence reconciliation cannot rewrite an
    // outside track on behalf of this strict picture-only operation.
    let removed = affected
        .iter()
        .filter(|o| candidate.find_clip(&o.id).is_none())
        .map(|o| o.id.as_str())
        .collect::<HashSet<_>>();
    if candidate
        .dangling_refs()
        .iter()
        .any(|r| removed.contains(r.removed_id.as_str()))
    {
        return Err("multicam range would discard an external binding".into());
    }
    crate::sequence::reconcile(p, &mut candidate, "apply_multicam_picture_range")?;
    crate::sequence::revisions::check_discarded_bindings(p, &candidate)?;
    if candidate.tracks.len() != p.tracks.len()
        || candidate
            .tracks
            .iter()
            .zip(&p.tracks)
            .enumerate()
            .any(|(i, (a, b))| {
                i != index && serde_json::to_vec(a).ok() != serde_json::to_vec(b).ok()
            })
        || candidate.tracks[index]
            .clips
            .iter()
            .rev()
            .zip(audio.iter().rev())
            .any(|(c, (_, old))| !Arc::ptr_eq(c, old))
    {
        return Err("multicam range would alter the fixed audio bed or an external track".into());
    }
    validate(&candidate)?;
    crate::guard::check_project(&candidate, crate::guard::limits())?;
    let source_proof = if g.native_audio_angles.is_empty() {
        source_patch::check_sources(p, &extents.packet, k)?;
        for (id, _) in extents.packet.keys() {
            crate::guard::check();
            crate::media_pins::verify_asset(p, id)?;
        }
        None
    } else {
        Some(prove_native_extents(p, &extents, k)?)
    };
    let sound_rows = audio
        .iter()
        .map(|(key, c)| {
            Ok(json!({"key":key,"clip_id":c.id,
        "sha256":crate::deps::sha256_hex(&serde_json::to_vec(c).map_err(|e|e.to_string())?)}))
        })
        .collect::<Result<Vec<Value>, String>>()?;
    let primary = &sound_rows[0];
    let mut report = json!({"applied":apply&&changed,"no_history":!apply||!changed,"plan_sha256":h,"multicam_id":r.multicam_id,"track_id":g.track_id,
        "record_in_frame":lo,"record_out_frame":hi,"picture_angle":r.angle,"rate_num":k.num,"rate_den":k.den,"segments":rows,
        "fixed_audio_clip_id":primary["clip_id"],"fixed_audio_sha256":primary["sha256"],
        "fixed_audio_unchanged":true,"other_tracks_unchanged":true});
    if let Some(proof) = source_proof {
        proof.verify_live(p)?;
        report["fixed_audio_clips"] = json!(sound_rows);
        report["native_source_proof"] = json!("private_sha256_snapshot_v1");
    }
    crate::guard::check();
    if apply && changed {
        s.project = candidate;
        s.cache = crate::render::Cache::new();
        s.fcache.clear();
        s.audio_decode_cache.clear();
    }
    Ok(report)
}
pub(super) fn prove_native_extents(
    p: &Project,
    ext: &VerifiedExtents,
    k: Clock,
) -> Result<revision_merge::sealed_sources::BoundOriginals, String> {
    let ids = ext
        .packet
        .keys()
        .map(|(id, _)| id.clone())
        .chain(ext.native.keys().cloned())
        .collect::<BTreeSet<_>>();
    revision_merge::sealed_sources::BoundOriginals::capture_with_native(
        p,
        &ids,
        &ext.packet,
        &ext.native,
        k,
    )
}
pub(super) fn commands() -> Vec<Command> {
    let names = [
        "multicam_id",
        "record_in_frame",
        "record_out_frame",
        "angle",
    ];
    let fields = || {
        vec![
            (
                "multicam_id",
                s("existing exact-grid multicam recipe with committed generated track"),
            ),
            ("record_in_frame", json!({"type":"integer","minimum":0})),
            (
                "record_out_frame",
                json!({"type":"integer","minimum":1,"description":"exclusive record frame"}),
            ),
            (
                "angle",
                json!({"type":"integer","minimum":0,"description":"zero-based native picture angle; not audio recorder"}),
            ),
        ]
    };
    let mut req = names.to_vec();
    req.push("expected_plan_sha256");
    let mut output = fields();
    output.push(("expected_plan_sha256", s("digest of reviewed exact range")));
    vec![
        Command {
            name: "plan_multicam_picture_range",
            description: "Preview an exact half-open picture angle replacement in an existing multicam. Checks pinned native CFR pictures, original fixed PCM sound bed, handles and stable generated identities.",
            mutates: false,
            schema: obj(fields(), &names),
            run: |s, a| run(s, a, false),
        },
        Command {
            name: "apply_multicam_picture_range",
            description: "Apply reviewed multicamera picture re-angle without rebuilding sound or changing other tracks. Keeps picture outside the selected range and downstream switches, retains exact audio strip, one undo step.",
            mutates: true,
            schema: obj(output, &req),
            run: |s, a| run(s, a, true),
        },
    ]
}
