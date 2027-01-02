//! Reviewed in-place track relocation of one managed multicam. Translate the
//! full exact frame/sample lattice, including inactive cameras, without
//! advancing source origins, changing IDs or rippling surrounding material.
use super::multicam_range as mc;
use super::*;
use std::{collections::BTreeSet, sync::Arc};

const MAX_OVERLAPS: usize = 4096;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    multicam_id: String,
    destination_record_in_frame: i64,
    /// Exact ordinary-track overlap inventory, reviewed explicitly. A
    /// destination intersecting any other managed multicam always refuses.
    allowed_overlap_track_ids: Vec<String>,
}
fn bytes<T: Serialize>(x: &T) -> Result<Vec<u8>, String> {
    serde_json::to_vec(x).map_err(|e| e.to_string())
}
pub(super) fn checked_shift(k: Clock, t: f64, step: i64, delta: i64) -> Result<f64, String> {
    let moved = Clock::add(k.admit(t, step)?, delta)?;
    if k.seconds(moved) > crate::guard::limits().max_duration_s {
        return Err("multicam relocation exceeds supported record duration".into());
    }
    let seconds = k.seconds(moved);
    if k.admit(seconds, step)? != moved {
        return Err("multicam relocation could not preserve exact record projection".into());
    }
    Ok(seconds)
}
pub(super) fn translate(k: Clock, c: &Clip, step: i64, delta: i64) -> Result<Clip, String> {
    let mut q = c.clone();
    q.start = checked_shift(k, c.start, step, delta)?;
    let end = Clock::add(k.admit(c.start + c.duration, step)?, delta)?;
    if k.seconds(end) > crate::guard::limits().max_duration_s
        || k.admit(q.start + q.duration, step)? != end
    {
        return Err(
            "multicam relocation cannot preserve the exact translated exclusive record edge".into(),
        );
    }
    Ok(q)
}
// Review actual ordinary record occupancy, including J/L audio and nested
// compositing spans; do not infer a file is silent from unverified metadata.
// Muted picture is still conservatively editorial occupancy. A certainly
// sound-only strip does not reserve a fake picture interval: at an NTSC
// seam its rounded sample edge may differ from the exact picture edge.
// The allowlist is review scope, never permission to edit ordinary clips.
pub(super) fn inspect_collision_inventory(
    p: &Project,
    index: usize,
    k: Clock,
    lo: i64,
    hi: i64,
    aa: i64,
    ab: i64,
) -> Result<(Vec<Value>, BTreeSet<String>), String> {
    let mut rows = vec![];
    let mut actual = BTreeSet::new();
    let (left, right) = (k.seconds(k.delta(lo)?), k.seconds(k.delta(hi)?));
    let owned = p
        .editorial
        .multicams
        .values()
        .map(|g| g.track_id.as_str())
        .collect::<HashSet<_>>();
    for (i, t) in p.tracks.iter().enumerate() {
        if i == index {
            continue;
        }
        for c in &t.clips {
            crate::guard::check();
            // Exact record-frame edge comparisons when both ordinary
            // picture boundaries admit; otherwise conservatively compare
            // the actual authored seconds. No hidden same-track overwrite.
            let sound_only = c
                .props
                .get("audio_only")
                .is_some_and(|v| v.base >= 0.5 && v.keys.is_empty() && v.expr.is_empty())
                || matches!(&c.source,Source::Media{asset} if p.assets.get(asset).is_some_and(|a|a.width==0 && a.height==0));
            let picture = !sound_only
                && match (mc::af(k, c.start), mc::af(k, c.start + c.duration)) {
                    (Ok(a), Ok(b)) => a < b && a < hi && b > lo,
                    _ => c.duration > 0. && c.start < right && c.start + c.duration > left,
                };
            let sound = occupancy::audio(p, c, sound_member(p, &c.id))?
                .is_some_and(|(a, b)| a < ab && b > aa);
            if !picture && !sound {
                continue;
            }
            if owned.contains(t.id.as_str()) {
                return Err(format!(
                    "multicam relocation destination collides with another managed reel track '{}'; move it explicitly first",
                    t.id
                ));
            }
            actual.insert(t.id.clone());
            if rows.len() >= MAX_OVERLAPS {
                return Err(
                    "multicam relocation overlap inventory exceeds bounded review limit".into(),
                );
            }
            rows.push(json!({"track_id":t.id,"clip_id":c.id,"record_interval_overlap":picture,"record_sound_overlap":sound,"track_locked_unchanged":t.locked}));
        }
    }
    Ok((rows, actual))
}
fn collision_inventory(
    p: &Project,
    index: usize,
    k: Clock,
    lo: i64,
    hi: i64,
    aa: i64,
    ab: i64,
    allowed: &[String],
) -> Result<Vec<Value>, String> {
    let wanted = allowed.iter().cloned().collect::<BTreeSet<_>>();
    if allowed.len() > MAX_OVERLAPS || wanted.len() != allowed.len() || wanted.contains("") {
        return Err(
            "relocation overlap authorization requires unique explicit ordinary track IDs".into(),
        );
    }
    let (rows, actual) = inspect_collision_inventory(p, index, k, lo, hi, aa, ab)?;
    if wanted != actual {
        return Err(format!(
            "relocation destination ordinary overlap authorization must exactly match track IDs {:?}; no other clips are moved or overwritten",
            actual.into_iter().collect::<Vec<_>>()
        ));
    }
    Ok(rows)
}
fn run(s: &mut Session, args: &Value, apply: bool) -> Result<Value, String> {
    let mut input = args.clone();
    if apply {
        input
            .as_object_mut()
            .ok_or("multicam relocation requires object")?
            .remove("expected_plan_sha256");
    }
    let r: Request =
        serde_json::from_value(input).map_err(|e| format!("invalid multicam relocation: {e}"))?;
    if r.multicam_id.is_empty() || r.destination_record_in_frame < 0 {
        return Err("multicam relocation requires an existing group and nonnegative absolute destination frame".into());
    }
    let p = &s.project;
    validate(p)?;
    crate::media_pins::validate(p)?;
    crate::sequence::validate_snapshot(p)?;
    crate::guard::check_project(p, crate::guard::limits())?;
    let hash = crate::sequence::plan_state::digest(
        p,
        &r,
        b"kimo-reviewed-managed-multicam-relocation-v1",
    )?;
    if apply && str_arg(args, "expected_plan_sha256")? != hash {
        return Err("stale reviewed multicam relocation plan; preview again".into());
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
    if g.native_audio_angles.is_empty()
        || audio
            .iter()
            .any(|(_, c)| c.audio.native_pcm_clock.is_none())
    {
        return Err("multicam relocation requires reviewed native WAVE certificates on every fixed recorder".into());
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
            .any(|g| g.track_id == track.id)
        || p.editorial
            .group_origins
            .values()
            .any(|o| o.track_id == track.id)
    {
        return Err("multicam relocation refuses live hooks, managed mixer/master or track-level caption/ungroup state".into());
    }
    let lo = r.destination_record_in_frame;
    let delta_frames = lo
        .checked_sub(start)
        .ok_or("multicam relocation frame delta overflow")?;
    let delta = k.delta(delta_frames)?;
    let hi = end
        .checked_add(delta_frames)
        .ok_or("multicam relocation exclusive record frame overflow")?;
    Clock::checked(k.delta(lo)?)?;
    let new_end = Clock::checked(k.delta(hi)?)?;
    if k.seconds(new_end) > crate::guard::limits().max_duration_s {
        return Err("multicam relocation exceeds supported record duration".into());
    }
    let (a, b) = mc::audio_bounds(k, start, end)?;
    let (na, nb) = mc::audio_bounds(k, lo, hi)?;
    // An equal length is insufficient: a fractional NTSC shift can move
    // an internal picture frame to a different adjacent 48k sample even
    // when both endpoint roundings happen to agree. Require an integral
    // translation of the entire common lattice, plus both explicit edges.
    if delta % k.sample != 0 || na - a != delta || nb - b != delta {
        return Err("multicam relocation must translate the common picture/48 kHz sample lattice and both absolute rounded record edges exactly; choose a phase-preserving frame shift".into());
    }
    let overlap = collision_inventory(
        p,
        index,
        k,
        lo,
        hi,
        na / k.sample,
        nb / k.sample,
        &r.allowed_overlap_track_ids,
    )?;
    let changed = delta != 0;
    let mut candidate = p.clone();
    let mut recipe = g.clone();
    let mut camera_rows = vec![];
    let mut picture_rows = vec![];
    let mut sound_rows = vec![];
    for i in 0..g.audio_angle {
        crate::guard::check();
        let c = &g.angles[i];
        let q = translate(k, c, k.frame, delta)
            .map_err(|e| format!("retained camera availability '{}': {e}", c.id))?;
        camera_rows.push(json!({"angle":i,"recipe_clip_id":c.id,"role":c.name,"old_record_in_frame":mc::af(k,c.start)?,
            "old_record_out_frame":mc::af(k,c.start+c.duration)?,"record_in_frame":mc::af(k,q.start)?,"record_out_frame":mc::af(k,q.start+q.duration)?,"source_in_frame":mc::af(k,c.in_point)?}));
        if changed {
            recipe.angles[i] = q;
        }
    }
    for (i, o) in old.values().enumerate() {
        crate::guard::check();
        let q = translate(k, &o.c, k.frame, delta)?;
        picture_rows.push(json!({"clip_id":o.id,"angle":o.angle,"old_record_in_frame":o.start,"old_record_out_frame":o.end,
            "record_in_frame":mc::af(k,q.start)?,"record_out_frame":mc::af(k,q.start+q.duration)?,"source_in_frame":mc::af(k,q.in_point)?}));
        if changed {
            candidate.tracks[index].clips[i] = Arc::new(q);
        }
    }
    for (i, ((key, c), (_, angle))) in audio.iter().zip(mc::audio_keys(g)?).enumerate() {
        crate::guard::check();
        let rate = c
            .audio
            .native_pcm_clock
            .as_ref()
            .ok_or("missing native WAVE certificate")?
            .rate;
        let src = crate::audio::native_pcm::samples(c.in_point, rate).map_err(|e| e.to_string())?;
        let count = crate::audio::native_pcm::samples(c.duration, 48000)
            .map_err(|e| e.to_string())?
            .checked_mul(u64::from(rate) / 48000)
            .ok_or("multicam relocation native recorder extent overflow")?;
        let exclusive = src
            .checked_add(count)
            .ok_or("multicam relocation source extent overflow")?;
        let q = translate(k, c, k.sample, delta)?;
        sound_rows.push(json!({"key":key,"clip_id":c.id,"recipe_clip_id":g.angles[angle].id,"role":g.angles[angle].name,
            "source_rate_hz":rate,"native_source_in_sample":src,"native_source_out_sample":exclusive,
            "old_record_in_sample":a/k.sample,"old_record_out_sample":b/k.sample,"record_in_sample":na/k.sample,"record_out_sample":nb/k.sample}));
        if changed {
            recipe.angles[angle] = translate(k, &g.angles[angle], k.sample, delta)?;
            candidate.tracks[index].clips[old.len() + i] = Arc::new(q);
        }
    }
    if changed {
        mc::audit_clips(
            p,
            &r.multicam_id,
            &track.clips.iter().map(Arc::as_ref).collect::<Vec<_>>(),
            &mut candidate,
        )?;
        recipe.start = checked_shift(k, g.start, k.frame, delta)?;
        if k.admit(recipe.start + recipe.duration, k.frame)? != new_end {
            return Err("multicam relocation could not preserve exact group duration".into());
        }
        recipe.generated_digest = Some(mc::digest(&candidate.tracks[index].clips)?);
        candidate
            .editorial
            .multicams
            .insert(r.multicam_id.clone(), recipe);
        let result = mc::verify_committed(&candidate, &r.multicam_id, k)?;
        if result.packet != extents.packet || result.native != extents.native {
            return Err(
                "multicam relocation would alter exact original source windows or recorder phase"
                    .into(),
            );
        }
        validate(&candidate)?;
        let expected = bytes(&candidate)?;
        crate::sequence::reconcile(p, &mut candidate, "apply_multicam_relocate")?;
        crate::sequence::revisions::check_discarded_bindings(p, &candidate)?;
        if expected != bytes(&candidate)? {
            return Err("multicam relocation would reconcile an unreviewed project change".into());
        }
        crate::sequence::validate_snapshot(&candidate)?;
        crate::guard::check_project(&candidate, crate::guard::limits())?;
        if p.tracks.len() != candidate.tracks.len() {
            return Err("multicam relocation changed unrelated track count".into());
        }
        for (i, (x, y)) in p.tracks.iter().zip(&candidate.tracks).enumerate() {
            if i == index {
                continue;
            }
            if bytes(x)? != bytes(y)?
                || x.clips.len() != y.clips.len()
                || x.clips
                    .iter()
                    .zip(&y.clips)
                    .any(|(a, b)| !Arc::ptr_eq(a, b))
            {
                return Err(
                    "multicam relocation would change an unrelated track or live clip".into(),
                );
            }
        }
    }
    let proof = mc::prove_native_extents(p, &extents, k)?;
    proof.verify_live(p)?;
    let report = json!({"applied":apply&&changed,"no_history":!apply||!changed,"plan_sha256":hash,"multicam_id":r.multicam_id,"track_id":track.id,
        "rate_num":k.num,"rate_den":k.den,"old_record_in_frame":start,"old_record_out_frame":end,"record_in_frame":lo,"record_out_frame":hi,
        "delta_frames":delta_frames,"delta_record_samples":delta/k.sample,"old_record_in_sample":a/k.sample,"old_record_out_sample":b/k.sample,
        "record_in_sample":na/k.sample,"record_out_sample":nb/k.sample,"camera_availability":camera_rows,"picture_segments":picture_rows,"fixed_audio_clips":sound_rows,
        "reviewed_ordinary_overlaps":overlap,"all_original_source_intervals_unchanged":true,"switch_inventory_unchanged":true,
        "unrelated_tracks_unchanged":true,"automatic_sync_inferred":false,"ripple_applied":false,
        "native_source_proof":"private_sha256_snapshot_v1","verified_original_bytes":proof.total_bytes});
    crate::guard::check();
    if apply && changed {
        s.project = candidate;
        s.cache = crate::render::Cache::new();
        s.fcache.clear();
        s.audio_decode_cache.clear();
    }
    Ok(report)
}
pub(super) fn commands() -> Vec<Command> {
    let required = [
        "multicam_id",
        "destination_record_in_frame",
        "allowed_overlap_track_ids",
    ];
    let fields = || {
        vec![
            ("multicam_id", s("reviewed native managed multicam group")),
            (
                "destination_record_in_frame",
                json!({"type":"integer","minimum":0,"description":"absolute destination of the current group-in on the exact common frame/sample lattice"}),
            ),
            (
                "allowed_overlap_track_ids",
                json!({"type":"array","maxItems":MAX_OVERLAPS,"uniqueItems":true,"items":{"type":"string","minLength":1},"description":"exact ordinary track IDs intentionally overlapping destination record or sound span; empty for clear destination; another managed reel can never be overlapped"}),
            ),
        ]
    };
    let mut preview = obj(fields(), &required);
    preview["additionalProperties"] = json!(false);
    let mut out = fields();
    out.push((
        "expected_plan_sha256",
        s("reviewed phase-preserving whole reel relocation digest"),
    ));
    let mut req = required.to_vec();
    req.push("expected_plan_sha256");
    let mut confirm = obj(out, &req);
    confirm["additionalProperties"] = json!(false);
    vec![
        Command {
            name: "plan_multicam_relocate",
            description: "Preview an exact whole managed multicam reel move on the common picture and 48 kHz record lattice. Review destination overlaps, all translated camera availability, original native source/sample phases and locks/bindings; no ripple.",
            mutates: false,
            schema: preview,
            run: |s, a| run(s, a, false),
        },
        Command {
            name: "apply_multicam_relocate",
            description: "Move a reviewed managed multicam reel to an explicit absolute frame without rippling other tracks. Preserve all source windows, stable clip/switch IDs, native recorder phase and complete camera availability; one undo.",
            mutates: true,
            schema: confirm,
            run: |s, a| run(s, a, true),
        },
    ]
}
