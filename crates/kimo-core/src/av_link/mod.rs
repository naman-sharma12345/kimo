//! Persistent dual-system A/V editorial links. Authoritative integer geometry
//! is projected onto ordinary clip fields rather than introducing a second
//! renderer or timeline. Generic editing fails closed if it would invalidate
//! a link; one plan validates all changed members before publishing.
pub(crate) mod clock;
mod linked_slide;
mod multicam_assembly;
mod multicam_camera_replace;
mod multicam_extract;
mod multicam_range;
mod multicam_record_resize;
mod multicam_relocate;
mod multicam_sound_slip;
mod multicam_split;
mod occupancy;
mod range_extract;
mod recorder_crossfade;
pub(crate) mod revision_merge;
mod scene_insert;
pub use recorder_crossfade::NativeRecorderCrossfade;
mod section_permutation;
mod sound_roll;
mod source_patch;
mod source_range;
mod structure;
mod turnover;
use crate::commands::Session;
use crate::ext::kit::*;
use crate::model::{Clip, Project, Source, TimeMode};
use clock::Clock;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Member {
    clip_id: String,
    track_id: String,
    asset_id: String,
    picture: bool,
    start: i64,
    end: i64,
    source_in: i64,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Group {
    rate_num: u32,
    rate_den: u32,
    ticks_per_second: i64,
    members: Vec<Member>,
}
type Bin = BTreeMap<String, Group>;
type Index<'a> = HashMap<&'a str, (&'a crate::model::Track, &'a Clip)>;
fn index(p: &Project) -> Result<Index<'_>, String> {
    let mut by = Index::new();
    for t in &p.tracks {
        for c in &t.clips {
            if by.insert(&c.id, (t, c)).is_some() {
                return Err("duplicate top-level clip identity".into());
            }
        }
    }
    Ok(by)
}
impl Group {
    fn clock(&self, p: &Project) -> Result<Clock, String> {
        let c = Clock::from_fps(p.fps)?;
        if (c.num, c.den, c.hz) != (self.rate_num, self.rate_den, self.ticks_per_second) {
            return Err("linked A/V project frame rate changed; unlink before changing it".into());
        }
        Ok(c)
    }
    fn picture(&self) -> &Member {
        &self.members[0]
    }
}
fn near(a: f64, b: f64) -> bool {
    a.is_finite()
        && b.is_finite()
        && (a - b).abs() <= 8. * f64::EPSILON * a.abs().max(b.abs()).max(1.)
}
impl Member {
    fn projected(&self, k: Clock) -> Result<(f64, f64, f64), String> {
        Clock::checked(self.start)?;
        Clock::checked(self.end)?;
        Clock::checked(self.source_in)?;
        if self.end <= self.start {
            return Err("linked clip must have positive duration".into());
        }
        if self.picture {
            if [self.start, self.end, self.source_in]
                .into_iter()
                .any(|v| v % k.frame != 0)
            {
                return Err("linked picture coordinate is not frame-aligned".into());
            }
            if self.end - self.start < k.frame {
                return Err("linked picture is shorter than one frame".into());
            }
            Ok((
                k.seconds(self.start),
                k.seconds(self.end - self.start),
                k.seconds(self.source_in),
            ))
        } else {
            let a = k.nearest_sample(self.start);
            let b = k.nearest_sample(self.end);
            let src = k.nearest_sample(self.source_in);
            if b <= a {
                return Err("linked sound would be shorter than one sample".into());
            }
            Ok((
                a as f64 / 48000.,
                (b - a) as f64 / 48000.,
                src as f64 / 48000.,
            ))
        }
    }
    fn change(&mut self, kind: &str, d: i64, k: Clock) -> Result<(), String> {
        match kind {
            "move" => {
                self.start = Clock::add(self.start, d)?;
                self.end = Clock::add(self.end, d)?;
            }
            "trim_head" => {
                let old_start = self.start;
                self.start = Clock::add(self.start, d)?;
                // Once sound has been moved by a fractional picture frame,
                // rounding source and record changes independently can slip
                // the still-visible samples by one. A head trim consumes
                // exactly the projected record sample delta; the residual
                // from prior source slips remains unchanged.
                let advance = if self.picture {
                    d
                } else {
                    (k.nearest_sample(self.start) - k.nearest_sample(old_start)) * k.sample
                };
                self.source_in = Clock::add(self.source_in, advance)?;
            }
            "trim_tail" => self.end = Clock::add(self.end, d)?,
            "slip" => self.source_in = Clock::add(self.source_in, d)?,
            _ => return Err("unsupported linked edit kind".into()),
        }
        Ok(())
    }
}
fn media_check(p: &Project, c: &Clip, m: &Member, k: Clock) -> Result<(), String> {
    let Source::Media { asset } = &c.source else {
        return Err(format!("linked clip '{}' must remain media", c.id));
    };
    let a = p
        .assets
        .get(asset)
        .ok_or_else(|| format!("linked clip '{}' has missing media asset", c.id))?;
    let ao = c.props.get("audio_only");
    if *asset != m.asset_id
        || c.speed != 1.
        || c.retimed()
        || !matches!(c.time_mode, TimeMode::Normal)
        || c.audio.reverse
        || (!m.picture
            && (c.audio.pitch != 0. || c.audio.echo != 0. || !c.audio.effects.is_empty()))
        || c.audio.lead != 0.
        || c.audio.tail != 0.
        || c.transition_in.is_some()
        || ao.is_some_and(|v| !v.keys.is_empty() || !v.expr.is_empty())
        || (m.picture && (!c.audio.mute || ao.is_some_and(|v| v.base >= 0.5)))
        || (!m.picture && ao.is_none_or(|v| v.base < 0.5))
    {
        return Err(format!(
            "linked clip '{}': use forward unity-rate picture-only or sound-only media without split-edit, transition or time-changing audio processor; unlink before changing clocks/roles",
            c.id
        ));
    }
    let (_, dur, src) = m.projected(k)?;
    if !a.duration.is_finite() || a.duration <= 0. || src + dur > a.duration + 1e-7 {
        return Err(format!(
            "linked clip '{}' has insufficient source handles for [{src:.9}, {:.9})",
            c.id,
            src + dur
        ));
    }
    // Exact source frame ordinals require matching media rate for picture;
    // audio does not use container frame rate.
    if m.picture && (!a.fps.is_finite() || (a.fps - p.fps).abs() > 1e-7) {
        return Err(format!(
            "linked picture '{}' requires source frame rate equal to the project",
            c.id
        ));
    }
    Ok(())
}
/// Called by normal project admission and save/load, even for offline media
/// with valid stored handles. A legacy trim may not quietly break one member.
pub fn validate(p: &Project) -> Result<(), String> {
    multicam_range::validate_native_profiles(p)?;
    recorder_crossfade::validate(p)?;
    let bin = &p.editorial.av_links;
    if bin.is_empty() {
        return Ok(());
    }
    if bin.len() > 1024 {
        return Err("linked A/V group limit exceeded".into());
    }
    let by = index(p)?;
    let mut seen = HashSet::new();
    for (id, g) in bin {
        if id.is_empty()
            || !(2..=17).contains(&g.members.len())
            || !g.members[0].picture
            || g.members[1..].iter().any(|m| m.picture)
        {
            return Err("invalid linked A/V group membership".into());
        }
        let k = g.clock(p)?;
        if g.members[1..]
            .iter()
            .any(|m| m.start >= g.picture().end || m.end <= g.picture().start)
        {
            return Err("linked sound must overlap its picture interval".into());
        }
        let mut tracks = HashSet::new();
        for m in &g.members {
            if !seen.insert(m.clip_id.as_str()) || !tracks.insert(m.track_id.as_str()) {
                return Err("ambiguous clip or track in linked A/V group".into());
            }
            let (tr, c) = by.get(m.clip_id.as_str()).ok_or_else(|| {
                format!(
                    "linked clip '{}' cannot be removed independently; unlink first",
                    m.clip_id
                )
            })?;
            if tr.id != m.track_id {
                return Err(format!(
                    "linked clip '{}' cannot change track independently",
                    m.clip_id
                ));
            }
            media_check(p, c, m, k)?;
            let (start, dur, src) = m.projected(k)?;
            if !near(c.start, start) || !near(c.duration, dur) || !near(c.in_point, src) {
                return Err(format!(
                    "linked clip '{}' geometry changed independently; use edit_linked_av or unlink first",
                    m.clip_id
                ));
            }
        }
    }
    Ok(())
}
/// A managed multicam with native PCM recorder certificates needs a newer
/// reader than schema25: its source origin may be an odd 96k native sample.
pub(crate) fn managed_native_recorder_has(p: &Project) -> bool {
    p.editorial.multicams.values().any(|g| {
        !g.native_audio_angles.is_empty()
            && (g.angles.iter().any(|c| c.audio.native_pcm_clock.is_some())
                || p.tracks
                    .iter()
                    .filter(|t| t.id == g.track_id)
                    .flat_map(|t| &t.clips)
                    .any(|c| c.audio.native_pcm_clock.is_some()))
    })
}
/// A resized multicam retains the complete original availability inventory,
/// regardless of whether all cameras happen to overlap its current extent.
/// Current editorial interchange/stem isolation formats do not carry
/// independent native recorder transition metadata. Never emit a hard cut
/// in place of the reviewed crossfade.
pub(crate) fn guard_managed_recorder_crossfade_tool(
    p: &Project,
    name: &str,
    args: &Value,
) -> Result<(), String> {
    if !recorder_crossfade::has(p) {
        return Ok(());
    }
    if matches!(
        name,
        "export_aaf"
            | "export_edl"
            | "export_timeline"
            | "export_ale"
            | "export_reel_edl"
            | "export_verified_linked_otio"
            | "export_verified_otio"
            | "export_native_sound_bed_package"
            | "export_verified_native_adm_objects"
            | "export_surround_float_master"
            | "export_surround_movie"
            | "export_template_package"
            | "export_surround_master"
            | "export_surround_fold_down"
            | "export_surround_stems"
            | "project_merge"
            | "import_clips"
            | "export_ltc_recorder_conform"
    ) {
        return Err("managed recorder crossfade cannot be transferred by this profile; clear it or export the actual native program mix".into());
    }
    if name == "read_samples" {
        let target = args.get("target").and_then(Value::as_str).unwrap_or("mix");
        let stage =
            args.get("stage")
                .and_then(Value::as_str)
                .unwrap_or(if target.starts_with("track:") {
                    "post_mix"
                } else {
                    "post_filter"
                });
        if target.starts_with("track:") || (target.starts_with("clip:") && stage == "post_mix") {
            return Err("managed recorder crossfade post-mix read requires target mix; isolated source/post_filter clip reads are nominal original source".into());
        }
    }
    Ok(())
}
pub(crate) fn managed_recorder_crossfade_has(p: &Project) -> bool {
    recorder_crossfade::has(p)
}
pub(crate) use recorder_crossfade::{
    validate as validate_recorder_crossfades, view as managed_recorder_crossfade_view,
};
pub(crate) fn managed_retained_availability_has(p: &Project) -> bool {
    p.editorial
        .multicams
        .values()
        .any(|g| g.retained_camera_availability)
}
pub(crate) fn has_links(p: &Project) -> bool {
    !p.editorial.av_links.is_empty()
}
pub(crate) fn is_member(p: &Project, id: &str) -> bool {
    p.editorial
        .av_links
        .values()
        .any(|g| g.members.iter().any(|m| m.clip_id == id))
}
pub(crate) fn sound_member(p: &Project, id: &str) -> bool {
    p.editorial
        .av_links
        .values()
        .any(|g| g.members.iter().any(|m| !m.picture && m.clip_id == id))
}
fn lock_and_check(p: &Project, by: &Index<'_>, m: &Member, k: Clock) -> Result<(), String> {
    let (t, c) = by.get(m.clip_id.as_str()).ok_or("missing linked member")?;
    if t.locked {
        return Err(format!("linked track '{}' is locked", t.id));
    }
    media_check(p, c, m, k)?;
    // Reject clips which are managed by another editorial/compositing clock.
    // Layer-local masks/effects may travel with the clip; live project ties
    // cannot be inferred from a trim delta.
    // Some render-alone consumers predate model::clip_refs. Treat
    // their driver links as scope boundaries too, rather than creating a
    // duplicated key/flare that silently uses another shot's driver.
    let aux = |clip: &Clip| {
        clip.effects
            .iter()
            .filter_map(|e| match e.kind.as_str() {
                "keyer" => e.strings.get("ref_clip"),
                "lens_flare" => e.strings.get("occluder"),
                _ => None,
            })
            .cloned()
            .collect::<Vec<_>>()
    };
    if p.editorial.multicams.values().any(|mc| mc.track_id == t.id)
        || p.editorial
            .captions
            .values()
            .any(|g| g.clips.contains(&c.id))
        || p.editorial.cue_words.contains_key(&c.id)
        || c.parent.is_some()
        || !crate::model::clip_refs(c).is_empty()
        || !aux(c).is_empty()
        || p.tracks.iter().flat_map(|t| &t.clips).any(|o| {
            o.parent.as_deref() == Some(&c.id)
                || crate::model::clip_refs(o).iter().any(|(_, id)| id == &c.id)
                || aux(o).iter().any(|id| id == &c.id)
        })
        || p.links
            .iter()
            .any(|l| l.clip_id == c.id || l.driver_clip_id == c.id)
        || !p.expr_scripts.is_empty()
        || p.occluders.contains_key(&c.id)
        || p.occluders.values().any(|spec| spec.src == c.id)
    {
        return Err(format!(
            "linked clip '{}' is managed by an unsupported live editorial/compositing binding",
            c.id
        ));
    }
    let (st, d, _) = m.projected(k)?;
    let lo = st.min(c.start);
    let hi = (st + d).max(c.start + c.duration);
    if p.tracks.iter().flat_map(|t| &t.clips).any(|x| {
        x.id != c.id && x.transition_in.is_some() && x.start >= lo - 1e-8 && x.start <= hi + 1e-8
    }) {
        return Err(format!(
            "linked clip '{}' may feed an authored transition; remove it before editing",
            c.id
        ));
    }
    Ok(())
}
fn link(s: &mut Session, a: &Value) -> Result<Value, String> {
    validate(&s.project)?;
    let k = Clock::from_fps(s.project.fps)?;
    let picture = str_arg(a, "picture_clip_id")?;
    let audio = a["audio_clip_ids"]
        .as_array()
        .filter(|a| !a.is_empty() && a.len() <= 16)
        .ok_or("link one picture with 1..16 sound clips")?;
    let mut roles = vec![(picture, true)];
    for v in audio {
        roles.push((v.as_str().ok_or("audio_clip_ids must be strings")?, false));
    }
    let by = index(&s.project)?;
    let mut members = vec![];
    let mut occupied = HashSet::new();
    for (id, picture) in roles {
        let (t, c) = by
            .get(id)
            .ok_or_else(|| format!("no such top-level clip '{id}'"))?;
        if !occupied.insert(t.id.as_str())
            || s.project
                .editorial
                .av_links
                .values()
                .any(|g| g.members.iter().any(|m| m.clip_id == id))
        {
            return Err("a link requires distinct unlinked clips on distinct tracks".into());
        }
        let step = if picture { k.frame } else { k.sample };
        let Source::Media { asset } = &c.source else {
            return Err("linked A/V needs media clips".into());
        };
        let m = Member {
            clip_id: id.into(),
            track_id: t.id.clone(),
            asset_id: asset.clone(),
            picture,
            start: k.admit(c.start, step)?,
            end: k.admit(c.start + c.duration, step)?,
            source_in: k.admit(c.in_point, step)?,
        };
        lock_and_check(&s.project, &by, &m, k)?;
        members.push(m);
    }
    let id = s.project.gen_id("avlink");
    let g = Group {
        rate_num: k.num,
        rate_den: k.den,
        ticks_per_second: k.hz,
        members,
    };
    s.project.editorial.av_links.insert(id.clone(), g.clone());
    validate(&s.project)?;
    Ok(json!({"group_id":id,"group":g}))
}
fn unlink(s: &mut Session, a: &Value) -> Result<Value, String> {
    let id = str_arg(a, "group_id")?;
    let g = s
        .project
        .editorial
        .av_links
        .remove(id)
        .ok_or("no such linked group")?;
    if g.members.iter().any(|m| {
        s.project
            .tracks
            .iter()
            .any(|t| t.id == m.track_id && t.locked)
    }) {
        return Err("cannot unlink members on locked tracks".into());
    }
    Ok(json!({"group_id":id,"unlinked":g.members.len()}))
}
fn inspect(s: &mut Session, a: &Value) -> Result<Value, String> {
    validate(&s.project)?;
    let groups = &s.project.editorial.av_links;
    let k = if groups.is_empty() {
        Clock::from_fps(s.project.fps).ok()
    } else {
        Some(Clock::from_fps(s.project.fps)?)
    };
    let views=groups.iter().filter(|(id,_)|a.get("group_id").is_none_or(|v|v.as_str()==Some(id.as_str()))).map(|(id,g)|{
        let k=k.unwrap();
        json!({"group_id":id,"ticks_per_second":k.hz,"rate_num":k.num,"rate_den":k.den,"members":g.members.iter().map(|m|json!({"clip_id":m.clip_id,"track_id":m.track_id,"picture":m.picture,"start_tick":m.start,"end_tick":m.end,"source_in_tick":m.source_in,"start_sample":(!m.picture).then(||k.nearest_sample(m.start)),"end_sample":(!m.picture).then(||k.nearest_sample(m.end)),"source_in_sample":(!m.picture).then(||k.nearest_sample(m.source_in))})).collect::<Vec<_>>()})
    }).collect::<Vec<_>>();
    if a.get("group_id").is_some() && views.is_empty() {
        return Err("no such linked group".into());
    }
    Ok(json!({"groups":views,"revision":crate::ext::batch::revision(s)}))
}
fn ids_value(groups: &Bin) -> HashSet<&str> {
    groups
        .values()
        .flat_map(|g| g.members.iter().map(|m| m.clip_id.as_str()))
        .collect()
}
fn same_tracks(a: &Group, b: &Group) -> bool {
    a.members.len() == b.members.len()
        && a.members.iter().all(|m| {
            b.members
                .iter()
                .any(|n| m.picture == n.picture && m.track_id == n.track_id)
        })
}
fn roll(left: &mut Group, right: &mut Group, d: i64, k: Clock) -> Result<(), String> {
    if !same_tracks(left, right)
        || left.members.iter().any(|m| {
            right
                .members
                .iter()
                .find(|n| n.track_id == m.track_id)
                .is_none_or(|n| m.end != n.start)
        })
    {
        return Err(
            "linked roll requires corresponding butt-cuts on every picture/sound track".into(),
        );
    }
    for m in &mut left.members {
        m.change("trim_tail", d, k)?;
    }
    for m in &mut right.members {
        m.change("trim_head", d, k)?;
    }
    Ok(())
}
fn edit(s: &mut Session, a: &Value) -> Result<Value, String> {
    validate(&s.project)?;
    let p = &s.project;
    let k = Clock::from_fps(p.fps)?;
    let id = str_arg(a, "group_id")?;
    let kind = str_arg(a, "kind")?;
    let d = k.delta(
        a["delta_frames"]
            .as_i64()
            .ok_or("delta_frames must be a signed integer")?,
    )?;
    let dry = a
        .get("dry_run")
        .map(|v| v.as_bool().ok_or("dry_run must be boolean"))
        .transpose()?
        .unwrap_or(false);
    let rev = crate::ext::batch::revision(s);
    if a.get("expect_revision")
        .is_some_and(|v| v.as_str() != Some(&rev))
    {
        return Err("stale linked edit revision; preview again".into());
    }
    let original = &p.editorial.av_links;
    let first = original.get(id).ok_or("no such linked group")?;
    let by = index(p)?;
    let mut plan = Bin::new();
    plan.insert(id.into(), first.clone());
    match kind {
        "roll" => {
            let r = str_arg(a, "right_group_id")?;
            if r == id {
                return Err("linked roll requires two distinct groups".into());
            }
            let mut right = original.get(r).ok_or("no such right linked group")?.clone();
            roll(plan.get_mut(id).unwrap(), &mut right, d, k)?;
            plan.insert(r.into(), right);
        }
        "ripple_tail" => {
            // All subsequent *linked* groups on the same track set move
            // together, using the same integer delta. Refuse any incomplete
            // scope rather than moving a subset of a mixed sequence.
            let cut = first.picture().end;
            let marker_cut = k.seconds(cut.min(Clock::add(cut, d)?));
            if p.markers
                .iter()
                .any(|m| m.time + m.duration > marker_cut - 1e-8)
            {
                return Err(
                    "linked ripple cannot implicitly move markers; use explicit marker edit".into(),
                );
            }
            let track_ids = first
                .members
                .iter()
                .map(|m| m.track_id.as_str())
                .collect::<HashSet<_>>();
            for (other, g) in original.iter().filter(|(other, _)| other.as_str() != id) {
                if !g
                    .members
                    .iter()
                    .any(|m| track_ids.contains(m.track_id.as_str()))
                {
                    continue;
                }
                if g.picture().start >= cut && same_tracks(first, g) {
                    if first.members.iter().any(|m| {
                        g.members
                            .iter()
                            .find(|n| n.track_id == m.track_id)
                            .is_none_or(|n| n.start < m.end)
                    }) {
                        return Err("linked ripple encounters an interleaved sound edit".into());
                    }
                    let mut next = g.clone();
                    for m in &mut next.members {
                        m.change("move", d, k)?
                    }
                    plan.insert(other.clone(), next);
                } else if first.members.iter().any(|m| {
                    g.members
                        .iter()
                        .any(|n| n.track_id == m.track_id && n.end > m.end)
                }) {
                    return Err("linked ripple crosses a group with a different track scope".into());
                }
            }
            let all_linked = ids_value(original);
            for m in &first.members {
                let (t, _) = by[m.clip_id.as_str()];
                let (_, old_duration, _) = m.projected(k)?;
                let boundary = m.projected(k)?.0 + old_duration;
                for c in &t.clips {
                    if all_linked.contains(c.id.as_str()) {
                        continue;
                    }
                    if c.start + c.duration > boundary - 1e-9 {
                        return Err(format!(
                            "linked ripple reaches unlinked material on '{}'; use a complete explicit edit scope",
                            t.id
                        ));
                    }
                    if !m.picture
                        && occupancy::audio(p, c, false)?
                            .is_some_and(|(_, end)| end > k.nearest_sample(m.end))
                    {
                        return Err(format!(
                            "linked ripple reaches an unlinked audible tail on '{}'; use a complete explicit edit scope",
                            t.id
                        ));
                    }
                }
            }
            for m in &mut plan.get_mut(id).unwrap().members {
                m.change("trim_tail", d, k)?
            }
        }
        _ => {
            for m in &mut plan.get_mut(id).unwrap().members {
                m.change(kind, d, k)?
            }
        }
    }
    let affected = ids_value(&plan);
    let affected_tracks = plan
        .values()
        .flat_map(|g| &g.members)
        .map(|m| m.track_id.as_str())
        .collect::<HashSet<_>>();
    let sound_tracks = plan
        .values()
        .flat_map(|g| &g.members)
        .filter(|m| !m.picture)
        .map(|m| m.track_id.as_str())
        .collect::<HashSet<_>>();
    let sound_members = original
        .values()
        .flat_map(|g| &g.members)
        .filter(|m| !m.picture)
        .map(|m| m.clip_id.as_str())
        .collect::<HashSet<_>>();
    let mut occupied: HashMap<&str, Vec<occupancy::Occupied>> = HashMap::new();
    for t in p
        .tracks
        .iter()
        .filter(|t| affected_tracks.contains(t.id.as_str()))
    {
        for c in &t.clips {
            if !affected.contains(c.id.as_str()) {
                occupied
                    .entry(&t.id)
                    .or_default()
                    .push(occupancy::Occupied::clip(
                        p,
                        c,
                        sound_members.contains(c.id.as_str()),
                        sound_tracks.contains(t.id.as_str()),
                    )?);
            }
        }
    }
    for g in plan.values() {
        for m in &g.members {
            lock_and_check(p, &by, m, k)?;
            let next = occupancy::Occupied::member(m, k)?;
            let v = occupied.entry(&m.track_id).or_default();
            if v.iter().any(|old| next.picture_overlap(*old)) {
                return Err(format!(
                    "linked edit overlaps another clip on '{}'",
                    m.track_id
                ));
            }
            if v.iter().any(|old| next.sound_overlap(*old)) {
                return Err(format!(
                    "linked edit overlaps existing audible samples on '{}'",
                    m.track_id
                ));
            }
            v.push(next);
        }
    }
    let mut candidate = p.clone();
    for (gid, g) in &plan {
        for m in &g.members {
            let (st, len, src) = m.projected(k)?;
            let prior = original[gid]
                .members
                .iter()
                .find(|x| x.clip_id == m.clip_id)
                .unwrap();
            let (old_start, old_dur, _) = prior.projected(k)?;
            let c = candidate.find_clip_mut(&m.clip_id).unwrap();
            // Head changes preserve the existing timeline-relative content and
            // shift clip-local keys/fades by the actual projected sample/frame delta.
            let head = if matches!(kind, "trim_head") || (kind == "roll" && gid != id) {
                st - old_start
            } else {
                0.
            };
            if head != 0. {
                crate::keyframe::shift_clip_clock(c, head);
                if c.audio.fade_in > 0. {
                    c.audio.fade_in_offset += head;
                }
            }
            let tail = (len - old_dur) + head;
            if tail != 0. && c.audio.fade_out > 0. {
                c.audio.fade_out_offset -= tail;
            }
            c.start = st;
            c.duration = len;
            c.in_point = src;
        }
        candidate.editorial.av_links.insert(gid.clone(), g.clone());
    }
    crate::guard::check_project(&candidate, crate::guard::limits())?;
    if !dry && d != 0 {
        s.project = candidate;
    }
    Ok(
        json!({"kind":kind,"delta_frames":a["delta_frames"],"groups":plan,"revision":rev,"dry_run":dry,"no_history":dry||d==0}),
    )
}
pub fn commands() -> Vec<Command> {
    let mut commands = vec![
        Command {
            name: "link_av_clips",
            description: "Persist one picture clip and its separate sound clips as an exact frame/sample-linked editorial group. Requires muted picture audio, audio-only sound clips on distinct tracks and supported 1x source handles.",
            mutates: true,
            schema: obj(
                vec![
                    ("picture_clip_id", s("picture media clip with audio muted")),
                    (
                        "audio_clip_ids",
                        json!({"type":"array","minItems":1,"maxItems":16,"items":{"type":"string"}}),
                    ),
                ],
                &["picture_clip_id", "audio_clip_ids"],
            ),
            run: link,
        },
        Command {
            name: "inspect_av_links",
            description: "Inspect persistent A/V group identities, frame-rate rationals, authoritative ticks, sound sample boundaries and project revision.",
            mutates: false,
            schema: obj(vec![("group_id", s("optional linked group"))], &[]),
            run: inspect,
        },
        Command {
            name: "unlink_av_clips",
            description: "Remove a persistent A/V link without moving any media; ordinary independent timeline edits then become available.",
            mutates: true,
            schema: obj(vec![("group_id", s("linked group"))], &["group_id"]),
            run: unlink,
        },
        Command {
            name: "edit_linked_av",
            description: "Atomically move, trim, slip, roll or ripple complete persistent audio/video link groups by exact project frames. Source handles and track locks are checked for every member; unsupported overlapping or unlinked ripple scope is refused.",
            mutates: true,
            schema: obj(
                vec![
                    ("group_id", s("target or left linked group")),
                    (
                        "kind",
                        json!({"type":"string","enum":["move","trim_head","trim_tail","slip","roll","ripple_tail"]}),
                    ),
                    ("delta_frames", json!({"type":"integer"})),
                    ("right_group_id", s("required right group for roll")),
                    ("dry_run", json!({"type":"boolean"})),
                    ("expect_revision", s("optimistic revision from a preview")),
                ],
                &["group_id", "kind", "delta_frames"],
            ),
            run: edit,
        },
    ];
    commands.extend(structure::commands());
    commands.extend(range_extract::commands());
    commands.extend(section_permutation::commands());
    commands.extend(scene_insert::commands());
    commands.extend(recorder_crossfade::commands());
    commands.extend(source_patch::commands());
    commands.extend(sound_roll::commands());
    commands.extend(linked_slide::commands());
    commands.extend(multicam_range::commands());
    commands.extend(multicam_assembly::commands());
    commands.extend(multicam_sound_slip::commands());
    commands.extend(multicam_record_resize::commands());
    commands.extend(multicam_camera_replace::commands());
    commands.extend(multicam_split::commands());
    commands.extend(multicam_relocate::commands());
    commands.extend(source_range::commands());
    commands.extend(turnover::commands());
    commands
}
