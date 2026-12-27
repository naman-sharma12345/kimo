//! A reviewed split edit of audio only at a common dual-system cut.
//! Picture and both outside microphone source windows are untouched.
//! Integer sample displacement preserves existing fractional NTSC residues.
use super::*;
use std::collections::BTreeMap;

const MAX_DELTA_SAMPLES: i64 = 60 * 48000;
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    left_group_id: String,
    right_group_id: String,
    delta_samples: i64,
}
fn request(a: &Value, apply: bool) -> Result<Request, String> {
    let mut raw = a.clone();
    if apply {
        raw.as_object_mut()
            .ok_or("linked sound roll needs an object")?
            .remove("expected_plan_sha256");
    }
    let r: Request =
        serde_json::from_value(raw).map_err(|e| format!("invalid linked sound roll: {e}"))?;
    if r.left_group_id == r.right_group_id
        || r.delta_samples == 0
        || r.delta_samples.unsigned_abs() > MAX_DELTA_SAMPLES as u64
    {
        return Err("linked sound roll needs two distinct groups and a nonzero signed sample displacement of at most 60 seconds".into());
    }
    Ok(r)
}
fn paired(g: &Group, other: &Group) -> Result<(), String> {
    if g.picture().end != other.picture().start || !same_tracks(g, other) {
        return Err("linked sound roll requires adjacent picture cuts on the same picture and microphone tracks".into());
    }
    Ok(())
}

fn run(s: &mut Session, a: &Value, apply: bool) -> Result<Value, String> {
    let r = request(a, apply)?;
    let p = &s.project;
    validate(p)?;
    crate::sequence::validate_snapshot(p)?;
    let k = Clock::from_fps(p.fps)?;
    let h = crate::sequence::plan_state::digest(p, &r, b"kimo-linked-sound-only-roll-v1")?;
    if apply && str_arg(a, "expected_plan_sha256")? != h {
        return Err("stale linked sound roll plan; preview again".into());
    }
    let l = p
        .editorial
        .av_links
        .get(&r.left_group_id)
        .ok_or("unknown left linked group")?;
    let q = p
        .editorial
        .av_links
        .get(&r.right_group_id)
        .ok_or("unknown right linked group")?;
    paired(l, q)?;
    let old_cut = k.nearest_sample(l.members[1].end);
    let d = r
        .delta_samples
        .checked_mul(k.sample)
        .ok_or("linked sound roll sample displacement overflow")?;
    let new_cut = old_cut
        .checked_add(r.delta_samples)
        .ok_or("linked sound roll sample coordinate overflow")?;
    let by = index(p)?;
    let affected = l.members[1..]
        .iter()
        .chain(&q.members[1..])
        .map(|m| m.clip_id.as_str())
        .collect::<HashSet<_>>();
    let mut left = l.clone();
    let mut right = q.clone();
    let mut candidate = p.clone();
    range_extract::audit_member_scope(
        p,
        l.members[1..].iter().chain(&q.members[1..]),
        &mut candidate,
    )?;
    let mut extents = BTreeMap::<source_patch::ProofKey, i64>::new();
    let mut cuts = Vec::new();
    for (prev_l, next_l) in l.members[1..].iter().zip(&mut left.members[1..]) {
        crate::guard::check();
        let i = q
            .members
            .iter()
            .position(|m| !m.picture && m.track_id == prev_l.track_id)
            .ok_or("missing corresponding microphone track")?;
        let prev_r = &q.members[i];
        let next_r = &mut right.members[i];
        if k.nearest_sample(prev_l.end) != old_cut || k.nearest_sample(prev_r.start) != old_cut {
            return Err("linked sound roll requires one common, butt-joined microphone sample boundary; no gap/overlap inference".into());
        }
        // Shift each member on its own authoritative tick lattice. Sample
        // roundoff from earlier picture-frame edits remains attached to it.
        next_l.change("trim_tail", d, k)?;
        next_r.change("trim_head", d, k)?;
        if k.nearest_sample(next_l.end) != new_cut
            || k.nearest_sample(next_r.start) != new_cut
            || k.nearest_sample(next_r.source_in)
                != k.nearest_sample(prev_r.source_in) + r.delta_samples
        {
            return Err("linked sound roll failed its sample-clock invariants".into());
        }
        // Inspect both original and edited source and occupancy. This is a
        // strict native-source edit, not an arbitrary overlap/crossfade.
        let (t, _) = by[prev_l.clip_id.as_str()];
        for m in [prev_l, prev_r, &*next_l, &*next_r] {
            lock_and_check(p, &by, m, k)?;
            let (_, c) = by[m.clip_id.as_str()];
            source_patch::static_appearance(p, c)?;
            let occ = occupancy::Occupied::member(m, k)?;
            for other in &t.clips {
                if affected.contains(other.id.as_str()) {
                    continue;
                }
                let occupied =
                    occupancy::Occupied::clip(p, other, sound_member(p, &other.id), true)?;
                if occ.picture_overlap(occupied) || occ.sound_overlap(occupied) {
                    return Err(format!(
                        "linked sound roll on '{}' overlaps another clip or audible source",
                        t.id
                    ));
                }
            }
            source_patch::extend_extent(&mut extents, m, k)?;
        }
        for m in [&*next_l, &*next_r] {
            let c = candidate
                .find_clip_mut(&m.clip_id)
                .ok_or("missing editable microphone")?;
            (c.start, c.duration, c.in_point) = m.projected(k)?;
        }
        cuts.push(json!({
            "track_id":prev_l.track_id,"left_clip_id":prev_l.clip_id,"right_clip_id":prev_r.clip_id,
            "old_cut_sample":old_cut,"new_cut_sample":new_cut,
            "left_source_in_sample":k.nearest_sample(next_l.source_in),
            "old_right_source_in_sample":k.nearest_sample(prev_r.source_in),
            "new_right_source_in_sample":k.nearest_sample(next_r.source_in),
            "left_end_tick":next_l.end,"right_start_tick":next_r.start,
            "right_source_in_tick":next_r.source_in
        }));
    }
    candidate
        .editorial
        .av_links
        .insert(r.left_group_id.clone(), left);
    candidate
        .editorial
        .av_links
        .insert(r.right_group_id.clone(), right);
    // Reject a shift eliminating a shot's entire microphone: each microphone
    // must still overlap the associated fixed picture interval.
    validate(&candidate)?;
    crate::guard::check_project(&candidate, crate::guard::limits())?;
    source_patch::check_sources(p, &extents, k)?;
    for (id, _) in extents.keys() {
        crate::guard::check();
        crate::media_pins::verify_asset(p, id)?;
    }
    let result = json!({
        "admissible":true, "applied":apply, "plan_sha256":h,"audio_sample_rate":48000,
        "rate_num":k.num,"rate_den":k.den,"ticks_per_second":k.hz,
        "left_group_id":r.left_group_id,"right_group_id":r.right_group_id,
        "fixed_picture_cut_frame":l.picture().end/k.frame,
        "old_cut_sample":old_cut, "new_cut_sample":new_cut,
        "delta_samples":r.delta_samples,"split":if new_cut<k.nearest_sample(l.picture().end) {"J"}else if new_cut>k.nearest_sample(l.picture().end) {"L"}else{"straight"},
        "microphone_cuts":cuts
    });
    if apply {
        s.project = candidate;
        s.cache = crate::render::Cache::new();
        s.fcache.clear();
        s.audio_decode_cache.clear();
    }
    Ok(result)
}

pub(super) fn commands() -> Vec<Command> {
    let fields = || {
        vec![
            (
                "left_group_id",
                s("left of two picture-butt-joined A/V groups"),
            ),
            (
                "right_group_id",
                s("right of two picture-butt-joined A/V groups"),
            ),
            (
                "delta_samples",
                json!({"type":"integer","minimum":-MAX_DELTA_SAMPLES,"maximum":MAX_DELTA_SAMPLES,"description":"signed 48 kHz sample change of common microphone boundary; picture cut stays fixed"}),
            ),
        ]
    };
    let mut write_fields = fields();
    write_fields.push(("expected_plan_sha256", s("digest of exact reviewed plan")));
    let base = ["left_group_id", "right_group_id", "delta_samples"];
    let mut write_req = base.to_vec();
    write_req.push("expected_plan_sha256");
    vec![
        Command{name:"plan_linked_sound_roll",description:"Preview a sample-exact J/L sound edit at an adjacent dual-system picture cut. Keeps all picture unchanged, verifies pinned native PCM sources and complete microphone scope.",mutates:false,schema:obj(fields(),&base),run:|s,a|run(s,a,false)},
        Command{name:"apply_linked_sound_roll",description:"Apply a reviewed common microphone cut shift without moving the picture cut. Preserves integer native sound source samples, stable member IDs and one undo step; refuses ambiguity or stale plans.",mutates:true,schema:obj(write_fields,&write_req),run:|s,a|run(s,a,true)},
    ]
}
