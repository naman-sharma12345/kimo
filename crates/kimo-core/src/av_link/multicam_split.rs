//! Razor a reviewed native managed multicam in place. Adjacent managed tracks
//! preserve compositing and sample-addition order; disjoint exact record spans
//! prevent duplicate audio or hidden overlap at the cut.
use super::multicam_range as mc;
use super::*;
use crate::editorial::Multicam;
use std::sync::Arc;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    multicam_id: String,
    split_record_frame: i64,
}
fn bytes<T: Serialize>(x: &T) -> Result<Vec<u8>, String> {
    serde_json::to_vec(x).map_err(|e| e.to_string())
}
fn frame_seconds(k: Clock, frame: i64) -> Result<f64, String> {
    Ok(k.seconds(Clock::checked(k.delta(frame)?)?))
}
pub(super) fn side(g: &Multicam, k: Clock, a: i64, b: i64) -> Result<Multicam, String> {
    let mut q = g.clone();
    q.retained_camera_availability = true;
    q.start = if a == mc::af(k, g.start)? {
        g.start
    } else {
        frame_seconds(k, a)?
    };
    q.duration = frame_seconds(k, b - a)?;
    q.switches.clear();
    q.generated_ids.clear();
    q.generated_digest = None;
    Ok(q)
}
pub(super) struct Projection {
    lo: i64,
    pub(super) recipe: Multicam,
    pub(super) clips: Vec<Arc<Clip>>,
    pub(super) picture_rows: Vec<Value>,
    pub(super) sound_rows: Vec<Value>,
}
impl Projection {
    pub(super) fn new(recipe: Multicam, lo: i64) -> Self {
        Self {
            lo,
            recipe,
            clips: vec![],
            picture_rows: vec![],
            sound_rows: vec![],
        }
    }
    pub(super) fn picture(
        &mut self,
        p: &Project,
        k: Clock,
        old: &mc::Old,
        a: i64,
        b: i64,
        id: String,
        preserve_left_relative: bool,
    ) -> Result<(), String> {
        self.picture_with_copy(p, k, old, a, b, id, preserve_left_relative, false)
    }
    pub(super) fn picture_with_copy(
        &mut self,
        p: &Project,
        k: Clock,
        old: &mc::Old,
        a: i64,
        b: i64,
        id: String,
        preserve_left_relative: bool,
        copy: bool,
    ) -> Result<(), String> {
        let unchanged = old.start == a && old.end == b;
        if copy && id == old.id {
            return Err("donor picture needs a distinct copied identity".into());
        }
        let clip = if unchanged && !copy {
            if id != old.id {
                return Err("multicam split attempted to reidentify an unchanged picture".into());
            }
            old.c.clone()
        } else {
            let mut q = mc::picture_clip(p, &self.recipe, k, old.angle, &id, a, b)?.0;
            if a == old.start {
                q.start = old.c.start;
                q.in_point = old.c.in_point;
            }
            if unchanged {
                q.duration = old.c.duration;
            }
            Arc::new(q)
        };
        let relative = if preserve_left_relative && a == old.start {
            old.relative
        } else {
            frame_seconds(k, a - self.lo)?
        };
        self.recipe.switches.push((relative, old.angle));
        self.recipe
            .generated_ids
            .insert(mc::key(relative, old.angle), id.clone());
        self.picture_rows.push(json!({"clip_id":id,"previous_clip_id":old.id,"angle":old.angle,"record_in_frame":a,"record_out_frame":b,"source_in_frame":mc::af(k,clip.in_point)?,"unchanged_live_object":unchanged&&!copy}));
        self.clips.push(clip);
        Ok(())
    }
    pub(super) fn recorder(
        &mut self,
        k: Clock,
        original: &Clip,
        angle: usize,
        key: &str,
        id: String,
        a: i64,
        b: i64,
        source: u64,
        rate: u32,
    ) -> Result<(), String> {
        let sec = source as f64 / f64::from(rate);
        if crate::audio::native_pcm::samples(sec, rate).map_err(|e| e.to_string())? != source {
            return Err("multicam split native source phase cannot be projected exactly".into());
        }
        let count = u64::try_from((b - a) / k.sample)
            .map_err(|_| "multicam split audio span overflow")?
            .checked_mul(u64::from(rate) / 48000)
            .ok_or("multicam split native count overflow")?;
        let exclusive = source
            .checked_add(count)
            .ok_or("multicam split exclusive native sample overflow")?;
        let mut c = original.clone();
        c.id = id.clone();
        c.start = k.seconds(a);
        c.duration = k.seconds(b - a);
        c.in_point = sec;
        let hidden = &mut self.recipe.angles[angle];
        (hidden.start, hidden.duration, hidden.in_point) = (c.start, c.duration, c.in_point);
        self.recipe.generated_ids.insert(key.into(), id.clone());
        self.sound_rows.push(json!({"clip_id":id,"previous_clip_id":original.id,"role":hidden.name,
            "recipe_clip_id":hidden.id,"native_source_in_sample":source,"native_source_out_sample":exclusive,"source_rate_hz":rate,
            "record_in_sample":a/k.sample,"record_out_sample":b/k.sample}));
        self.clips.push(Arc::new(c));
        Ok(())
    }
    pub(super) fn seal(&mut self) -> Result<(), String> {
        self.recipe.generated_digest = Some(mc::digest(&self.clips)?);
        Ok(())
    }
}
fn run(s: &mut Session, args: &Value, apply: bool) -> Result<Value, String> {
    let mut input = args.clone();
    if apply {
        input
            .as_object_mut()
            .ok_or("multicam split requires object")?
            .remove("expected_plan_sha256");
    }
    let r: Request =
        serde_json::from_value(input).map_err(|e| format!("invalid multicam split: {e}"))?;
    if r.multicam_id.is_empty() || r.split_record_frame < 0 {
        return Err(
            "multicam split requires an existing group and nonnegative absolute record frame"
                .into(),
        );
    }
    let p = &s.project;
    validate(p)?;
    crate::media_pins::validate(p)?;
    crate::sequence::validate_snapshot(p)?;
    crate::guard::check_project(p, crate::guard::limits())?;
    let hash =
        crate::sequence::plan_state::digest(p, &r, b"kimo-reviewed-managed-multicam-split-v1")?;
    if apply && str_arg(args, "expected_plan_sha256")? != hash {
        return Err("stale reviewed multicam split plan; preview again".into());
    }
    let k = Clock::from_fps(p.fps)?;
    let mc::Existing {
        g,
        start,
        end,
        index,
        old,
        audio,
        extents,
    } = mc::inspect_committed(p, &r.multicam_id, k)?;
    let cut = r.split_record_frame;
    if g.native_audio_angles.is_empty()
        || audio
            .iter()
            .any(|(_, c)| c.audio.native_pcm_clock.is_none())
    {
        return Err("multicam split requires reviewed native WAVE certificates on every fixed recorder; no legacy PCM decoder seam inference".into());
    }
    if cut <= start || cut >= end {
        return Err(
            "multicam split requires a strictly interior exact project picture frame".into(),
        );
    }
    let track = &p.tracks[index];
    if track.locked {
        return Err("managed multicam track is locked".into());
    }
    if !p.hooks.is_empty()
        || p.track_mix.contains_key(&track.id)
        || p.surround_mix.is_some()
        || p.master_speech_level != 0.
        || p.editorial
            .captions
            .values()
            .any(|c| c.track_id == track.id)
        || p.editorial
            .group_origins
            .values()
            .any(|o| o.track_id == track.id)
    {
        return Err("multicam split refuses live hooks, managed mixer/master or track-level caption/ungroup state".into());
    }
    // Audit every clip on the managed track: left clips may remain, but
    // right ones move to a new track and the sound strips physically split.
    // This is deliberately stricter than re-angle's changed-only audit.
    let mut candidate = p.clone();
    mc::audit_clips(
        p,
        &r.multicam_id,
        &track.clips.iter().map(Arc::as_ref).collect::<Vec<_>>(),
        &mut candidate,
    )?;
    let mut used = mc::reserve_ids(p)?;
    let right_gid = multicam_assembly::id(&mut candidate, &mut used, "multicam")?;
    let right_tid = multicam_assembly::id(&mut candidate, &mut used, "track")?;
    if p.track_mix.contains_key(&right_tid)
        || p.editorial
            .captions
            .values()
            .any(|c| c.track_id == right_tid)
        || p.editorial
            .group_origins
            .values()
            .any(|o| o.track_id == right_tid)
    {
        return Err("new managed track identity collides with existing track-level state".into());
    }
    let mut right_recipe = side(g, k, cut, end)?;
    right_recipe.track_id = right_tid.clone();
    for c in &mut right_recipe.angles {
        crate::guard::check();
        c.id = mc::allocate(&mut candidate, &mut used)?;
    }
    let mut left = Projection::new(side(g, k, start, cut)?, start);
    let mut right = Projection::new(right_recipe, cut);
    for o in old.values() {
        crate::guard::check();
        if o.start < cut {
            left.picture(p, k, o, o.start, o.end.min(cut), o.id.clone(), true)?;
        }
        if o.end > cut {
            let id = if o.start < cut {
                mc::allocate(&mut candidate, &mut used)?
            } else {
                o.id.clone()
            };
            right.picture(p, k, o, o.start.max(cut), o.end, id, false)?;
        }
    }
    let (a, m) = mc::audio_bounds(k, start, cut)?;
    let (mid, b) = mc::audio_bounds(k, cut, end)?;
    if m != mid {
        return Err("multicam split record sample boundary disagreement".into());
    }
    for ((key, c), (_, angle)) in audio.iter().zip(mc::audio_keys(g)?) {
        crate::guard::check();
        let clock = c
            .audio
            .native_pcm_clock
            .as_ref()
            .ok_or("missing native WAVE certificate")?;
        let rate = clock.rate;
        let src = crate::audio::native_pcm::samples(c.in_point, rate).map_err(|e| e.to_string())?;
        let shift = u64::try_from((m - a) / k.sample)
            .map_err(|_| "negative split sound interval")?
            .checked_mul(u64::from(rate) / 48000)
            .ok_or("multicam split recorder phase overflow")?;
        let right_src = src
            .checked_add(shift)
            .ok_or("multicam split recorder source overflow")?;
        left.recorder(k, c, angle, key, c.id.clone(), a, m, src, rate)?;
        right.recorder(
            k,
            c,
            angle,
            key,
            mc::allocate(&mut candidate, &mut used)?,
            m,
            b,
            right_src,
            rate,
        )?;
    }
    left.seal()?;
    right.seal()?;
    // Keep two adjacent tracks in the original stack position, each with
    // the original visibility flags. With no managed strip effects, only
    // one track contributes any given absolute frame or audio sample.
    candidate.tracks[index].clips = left.clips;
    let mut new_track = track.clone();
    new_track.id = right_tid.clone();
    new_track.name = right_gid.clone();
    new_track.clips = right.clips;
    candidate.tracks.insert(index + 1, new_track);
    candidate
        .editorial
        .multicams
        .insert(r.multicam_id.clone(), left.recipe);
    candidate
        .editorial
        .multicams
        .insert(right_gid.clone(), right.recipe);
    let l = mc::verify_committed(&candidate, &r.multicam_id, k)?;
    let rr = mc::verify_committed(&candidate, &right_gid, k)?;
    // Both certified recipes retain the complete camera coverage, even if
    // some takes are wholly outside either half. The recorder window union
    // must equal the original per-source exterior bounds and certificates.
    let mut union = l;
    for (id, end) in rr.packet {
        let e = union.packet.entry(id).or_default();
        *e = (*e).max(end);
    }
    for (id, e) in rr.native {
        revision_merge::sealed_sources::add_native(&mut union.native, id, e)?;
    }
    if union.packet != extents.packet || union.native != extents.native {
        return Err(
            "multicam split changed the complete available source proof or native recorder bounds"
                .into(),
        );
    }
    validate(&candidate)?;
    let expected = bytes(&candidate)?;
    crate::sequence::reconcile(p, &mut candidate, "apply_multicam_split")?;
    crate::sequence::revisions::check_discarded_bindings(p, &candidate)?;
    if expected != bytes(&candidate)? {
        return Err("multicam split would reconcile an unreviewed project change".into());
    }
    crate::sequence::validate_snapshot(&candidate)?;
    crate::guard::check_project(&candidate, crate::guard::limits())?;
    if candidate.tracks.len() != p.tracks.len() + 1 {
        return Err("multicam split changed unrelated track count".into());
    }
    for (i, old_track) in p.tracks.iter().enumerate() {
        crate::guard::check();
        if i == index {
            continue;
        }
        let retained = &candidate.tracks[if i < index { i } else { i + 1 }];
        if bytes(old_track)? != bytes(retained)?
            || old_track
                .clips
                .iter()
                .zip(&retained.clips)
                .any(|(x, y)| !Arc::ptr_eq(x, y))
        {
            return Err("multicam split would change an unrelated track or its live clips".into());
        }
    }
    // Assert every non-seam picture still has its exact original live Arc
    // on the correct side. Right pictures may change owner track only.
    for o in old.values() {
        if o.start < cut && o.end > cut {
            continue;
        }
        let idx = if o.start < cut { index } else { index + 1 };
        if !candidate.tracks[idx]
            .clips
            .iter()
            .any(|c| Arc::ptr_eq(c, &o.c))
        {
            return Err("multicam split would rebuild an unchanged picture".into());
        }
    }
    let proof = mc::prove_native_extents(p, &extents, k)?;
    proof.verify_live(p)?;
    let report = json!({"applied":apply,"no_history":!apply,"plan_sha256":hash,"multicam_id":r.multicam_id,
        "split_record_frame":cut,"split_record_sample":m/k.sample,"rate_num":k.num,"rate_den":k.den,
        "left":{"multicam_id":r.multicam_id,"track_id":track.id,"record_in_frame":start,"record_out_frame":cut,"picture_segments":left.picture_rows,"fixed_audio_clips":left.sound_rows},
        "right":{"multicam_id":right_gid,"track_id":right_tid,"record_in_frame":cut,"record_out_frame":end,"picture_segments":right.picture_rows,"fixed_audio_clips":right.sound_rows},
        "camera_inventory_retained_on_both_sides":true,"existing_picture_ids_preserved":true,
        "adjacent_track_order":true,"independent_native_source_phase_preserved":true,
        "unrelated_tracks_unchanged":true,"automatic_sync_inferred":false,
        "native_source_proof":"private_sha256_snapshot_v1","verified_original_bytes":proof.total_bytes});
    crate::guard::check();
    if apply {
        s.project = candidate;
        s.cache = crate::render::Cache::new();
        s.fcache.clear();
        s.audio_decode_cache.clear();
    }
    Ok(report)
}
pub(super) fn commands() -> Vec<Command> {
    let required = ["multicam_id", "split_record_frame"];
    let fields = || {
        vec![
            (
                "multicam_id",
                s("existing reviewed native managed multicam group"),
            ),
            (
                "split_record_frame",
                json!({"type":"integer","minimum":0,"description":"absolute project frame strictly inside the group; the right group begins on this frame"}),
            ),
        ]
    };
    let mut preview = obj(fields(), &required);
    preview["additionalProperties"] = json!(false);
    let mut output = fields();
    output.push(("expected_plan_sha256", s("reviewed exact split digest")));
    let mut req = required.to_vec();
    req.push("expected_plan_sha256");
    let mut confirm = obj(output, &req);
    confirm["additionalProperties"] = json!(false);
    vec![
        Command {
            name: "plan_multicam_split",
            description: "Preview a razor split of a reviewed managed multicam into two separately editable reels. Keeps all original camera availability and unaffected live picture objects; fixed certified 48/96k WAVE source clocks share one exact record-sample seam. Refuses unsafe bindings, locks and mixer processing.",
            mutates: false,
            schema: preview,
            run: |s, a| run(s, a, false),
        },
        Command {
            name: "apply_multicam_split",
            description: "Split one reviewed managed multicam into adjacent independent managed tracks in one undo. No ripple, guessed sync or source resampling phase change; original record frames, sound and unrelated tracks are preserved.",
            mutates: true,
            schema: confirm,
            run: |s, a| run(s, a, true),
        },
    ]
}
