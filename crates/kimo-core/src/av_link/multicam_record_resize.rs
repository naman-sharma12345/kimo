//! Change a reviewed multicam's absolute record interval without moving the
//! retained edit. Cameras keep their full source-availability windows; each
//! recorder follows the difference between independently rounded record edges.
use super::multicam_range::{self as mc, Old};
use super::*;
use std::sync::Arc;

const LIMIT: usize = 4096;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Segment {
    angle: usize,
    record_in_frame: i64,
    record_out_frame: i64,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    multicam_id: String,
    record_in_frame: i64,
    record_out_frame: i64,
    head_segments: Vec<Segment>,
    tail_segments: Vec<Segment>,
}

struct Span<'a> {
    a: i64,
    b: i64,
    angle: usize,
    prior: Option<&'a Old>,
}
fn extension<'a>(
    rows: &[Segment],
    lo: i64,
    hi: i64,
    cameras: usize,
) -> Result<Vec<Span<'a>>, String> {
    let mut at = lo;
    let mut last = None;
    let mut spans = vec![];
    for q in rows {
        if q.angle >= cameras
            || q.record_in_frame != at
            || q.record_out_frame <= at
            || q.record_out_frame > hi
            || last == Some(q.angle)
        {
            return Err("head/tail segments require exact contiguous extension coverage by available picture angles, without redundant cuts".into());
        }
        spans.push(Span {
            a: at,
            b: q.record_out_frame,
            angle: q.angle,
            prior: None,
        });
        last = Some(q.angle);
        at = q.record_out_frame;
    }
    if at != hi {
        return Err("missing explicit head/tail picture extension coverage".into());
    }
    Ok(spans)
}
fn push<'a>(v: &mut Vec<Span<'a>>, next: Span<'a>) -> Result<(), String> {
    if let Some(last) = v.last_mut() {
        if last.b != next.a {
            return Err("internal gap in resized multicam coverage".into());
        }
        // Coalesce the extension seam only. An existing authored cut with
        // the same angle on both sides is *not* silently removed.
        if last.angle == next.angle && (last.prior.is_none() || next.prior.is_none()) {
            last.b = next.b;
            last.prior = last.prior.or(next.prior);
            return Ok(());
        }
    }
    if v.len() >= LIMIT {
        return Err("resized multicam exceeds switch limit".into());
    }
    v.push(next);
    Ok(())
}
fn bytes<T: Serialize>(x: &T) -> Result<Vec<u8>, String> {
    serde_json::to_vec(x).map_err(|e| e.to_string())
}
fn run(s: &mut Session, args: &Value, apply: bool) -> Result<Value, String> {
    let mut input = args.clone();
    if apply {
        input
            .as_object_mut()
            .ok_or("record resize requires object")?
            .remove("expected_plan_sha256");
    }
    let r: Request = serde_json::from_value(input)
        .map_err(|e| format!("invalid multicam record resize: {e}"))?;
    let (lo, hi) = (r.record_in_frame, r.record_out_frame);
    if lo < 0 || hi <= lo || r.head_segments.len() > LIMIT || r.tail_segments.len() > LIMIT {
        return Err(
            "record resize needs a positive half-open record range and bounded extensions".into(),
        );
    }
    let p = &s.project;
    validate(p)?;
    crate::sequence::validate_snapshot(p)?;
    crate::guard::check_project(p, crate::guard::limits())?;
    let hash = crate::sequence::plan_state::digest(p, &r, b"kimo-multicam-record-resize-v1")?;
    if apply && str_arg(args, "expected_plan_sha256")? != hash {
        return Err("stale reviewed multicam record resize; review again".into());
    }
    let k = Clock::from_fps(p.fps)?;
    let (in_tick, out_tick) = (Clock::checked(k.delta(lo)?)?, Clock::checked(k.delta(hi)?)?);
    let mc::Existing {
        g,
        start,
        end,
        index,
        old,
        audio,
        mut extents,
    } = mc::inspect_committed(p, &r.multicam_id, k)?;
    if g.native_audio_angles.is_empty() {
        return Err("record resize requires a reviewed native multicam group".into());
    }
    let track = &p.tracks[index];
    if track.locked {
        return Err("managed multicam track is locked".into());
    }
    if !p.hooks.is_empty()
        || p.track_mix.contains_key(&g.track_id)
        || p.surround_mix.is_some()
        || p.master_speech_level != 0.
    {
        return Err("record resize refuses live hooks or managed track/master processing".into());
    }
    let (overlap_a, overlap_b) = (lo.max(start), hi.min(end));
    if overlap_b <= overlap_a {
        return Err("record resize must overlap the existing record range; moving/rippling a group is not supported".into());
    }
    let mut spans = extension(&r.head_segments, lo, overlap_a, g.audio_angle)?;
    for o in old.values() {
        crate::guard::check();
        let (a, b) = (o.start.max(lo), o.end.min(hi));
        if a < b {
            push(
                &mut spans,
                Span {
                    a,
                    b,
                    angle: o.angle,
                    prior: Some(o),
                },
            )?;
        }
    }
    for q in extension(&r.tail_segments, overlap_b, hi, g.audio_angle)? {
        push(&mut spans, q)?;
    }
    let changed = (lo, hi) != (start, end);
    let mut candidate = p.clone();
    let mut recipe = g.clone();
    recipe.start = k.seconds(in_tick);
    recipe.duration = k.seconds(out_tick - in_tick);
    if changed {
        recipe.retained_camera_availability = true;
    }
    recipe.switches.clear();
    recipe.generated_ids.clear();
    let mut used = mc::reserve_ids(p)?;
    let mut untouched = HashSet::new();
    let mut clips = Vec::with_capacity(spans.len() + audio.len());
    let mut rows = vec![];
    for Span { a, b, angle, prior } in spans {
        crate::guard::check();
        let id = match prior {
            Some(o) => o.id.clone(),
            None => mc::allocate(&mut candidate, &mut used)?,
        };
        // Preserving the same Arc also preserves floating projection bits
        // and references from unrelated editorial snapshots.
        let same = prior.is_some_and(|o| o.start == a && o.end == b);
        let c = if let Some(o) = prior.filter(|_| same) {
            untouched.insert(o.id.as_str());
            o.c.clone()
        } else {
            Arc::new(mc::picture_clip(p, g, k, angle, &id, a, b)?.0)
        };
        let relative = if lo == start {
            prior.filter(|o| o.start == a).map(|o| o.relative)
        } else {
            None
        }
        .unwrap_or(k.seconds(k.delta(a - lo)?));
        recipe.switches.push((relative, angle));
        recipe
            .generated_ids
            .insert(mc::key(relative, angle), id.clone());
        rows.push(json!({"clip_id":id,"angle":angle,"record_in_frame":a,"record_out_frame":b,"source_in_frame":mc::af(k,c.in_point)?,"unchanged":same}));
        clips.push(c);
    }
    let (old_a, old_b) = mc::audio_bounds(k, start, end)?;
    let (new_a, new_b) = mc::audio_bounds(k, lo, hi)?;
    let delta = (new_a - old_a) / k.sample;
    let mut mics = vec![];
    for ((key, c), (_, angle)) in audio.iter().zip(mc::audio_keys(g)?) {
        crate::guard::check();
        let rate = c
            .audio
            .native_pcm_clock
            .as_ref()
            .map_or(48000, |clock| clock.rate);
        let ratio = i64::from(rate / 48000);
        let first =
            crate::audio::native_pcm::samples(c.in_point, rate).map_err(|e| e.to_string())?;
        let next = u64::try_from(i128::from(first) + i128::from(delta) * i128::from(ratio))
            .map_err(
                |_| "resized recorder precedes its native source or exceeds exact sample range",
            )?;
        let exclusive = next
            .checked_add(
                u64::try_from((new_b - new_a) / k.sample * ratio)
                    .map_err(|_| "native count overflow")?,
            )
            .ok_or("native source extent overflow")?;
        let new = if changed {
            let sec = next as f64 / f64::from(rate);
            if crate::audio::native_pcm::samples(sec, rate).map_err(|e| e.to_string())? != next {
                return Err("resized recorder source in cannot be projected exactly".into());
            }
            let mut q = (***c).clone();
            q.start = k.seconds(new_a);
            q.duration = k.seconds(new_b - new_a);
            q.in_point = sec;
            let hidden = &mut recipe.angles[angle];
            (hidden.start, hidden.duration, hidden.in_point) = (q.start, q.duration, q.in_point);
            Arc::new(q)
        } else {
            (*c).clone()
        };
        recipe.generated_ids.insert(key.clone(), c.id.clone());
        mics.push(json!({"clip_id":c.id,"role":recipe.angles[angle].name,"source_rate_hz":rate,"old_source_in_sample":first,"source_in_sample":next,"source_out_sample":exclusive,"record_in_sample":new_a/k.sample,"record_out_sample":new_b/k.sample}));
        clips.push(new);
    }
    let availability=recipe.angles[..g.audio_angle].iter().enumerate().map(|(i,c)| {
        let (a,b)=(mc::af(k,c.start)?,mc::af(k,c.start+c.duration)?);
        Ok(json!({"angle":i,"role":c.name,"recipe_clip_id":c.id,"record_in_frame":a,"record_out_frame":b,"source_in_frame":mc::af(k,c.in_point)?,"overlaps_new_group":a<hi&&b>lo}))
    }).collect::<Result<Vec<Value>,String>>()?;
    if changed {
        let affected = track
            .clips
            .iter()
            .filter(|c| !untouched.contains(c.id.as_str()))
            .map(Arc::as_ref)
            .collect::<Vec<_>>();
        mc::audit_clips(p, &r.multicam_id, &affected, &mut candidate)?;
        recipe.generated_digest = Some(mc::digest(&clips)?);
        candidate.tracks[index].clips = clips;
        candidate
            .editorial
            .multicams
            .insert(r.multicam_id.clone(), recipe);
        if candidate
            .dangling_refs()
            .iter()
            .any(|d| affected.iter().any(|c| c.id == d.removed_id))
        {
            return Err("record resize would discard an external binding".into());
        }
        // Verify the changed projection using the same committed-recipe
        // inspector as re-angle and revision merge. Include both original
        // and final media windows, even for cameras no longer displayed.
        let result = mc::verify_committed(&candidate, &r.multicam_id, k)?;
        for (id, end) in result.packet {
            let high = extents.packet.entry(id).or_default();
            *high = (*high).max(end);
        }
        for (id, extent) in result.native {
            revision_merge::sealed_sources::add_native(&mut extents.native, id, extent)?;
        }
        validate(&candidate)?;
        let reviewed = bytes(&candidate)?;
        crate::sequence::reconcile(p, &mut candidate, "apply_multicam_record_resize")?;
        crate::sequence::revisions::check_discarded_bindings(p, &candidate)?;
        if reviewed != bytes(&candidate)? {
            return Err("record resize would reconcile an unreviewed project change".into());
        }
        crate::sequence::validate_snapshot(&candidate)?;
        crate::guard::check_project(&candidate, crate::guard::limits())?;
    }
    let proof = mc::prove_native_extents(p, &extents, k)?;
    proof.verify_live(p)?;
    let report = json!({"applied":apply&&changed,"no_history":!apply||!changed,"plan_sha256":hash,"multicam_id":r.multicam_id,"track_id":track.id,"old_record_in_frame":start,"old_record_out_frame":end,"record_in_frame":lo,"record_out_frame":hi,"retained_in_frame":overlap_a,"retained_out_frame":overlap_b,"old_record_in_sample":old_a/k.sample,"old_record_out_sample":old_b/k.sample,"record_in_sample":new_a/k.sample,"record_out_sample":new_b/k.sample,"picture_segments":rows,"camera_availability":availability,"fixed_audio_clips":mics,"retained_camera_availability":changed||g.retained_camera_availability,"unrelated_tracks_unchanged":true,"automatic_sync_inferred":false,"native_source_proof":"private_sha256_snapshot_v1","verified_original_bytes":proof.total_bytes});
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
    let schema = |apply: bool| {
        let frame = json!({"type":"integer","minimum":0});
        let segment = json!({"type":"object","additionalProperties":false,"required":["angle","record_in_frame","record_out_frame"],"properties":{"angle":{"type":"integer","minimum":0,"maximum":7},"record_in_frame":frame,"record_out_frame":frame}});
        let list = json!({"type":"array","maxItems":LIMIT,"items":segment,"description":"Explicit contiguous segments on just this newly added edge; empty if not extending."});
        let mut fields = vec![
            ("multicam_id", s("existing reviewed native multicam group")),
            ("record_in_frame", frame.clone()),
            ("record_out_frame", frame),
            ("head_segments", list.clone()),
            ("tail_segments", list),
        ];
        let mut required = vec![
            "multicam_id",
            "record_in_frame",
            "record_out_frame",
            "head_segments",
            "tail_segments",
        ];
        if apply {
            fields.push((
                "expected_plan_sha256",
                s("reviewed exact record resize digest"),
            ));
            required.push("expected_plan_sha256");
        }
        let mut out = obj(fields, &required);
        out["additionalProperties"] = json!(false);
        out
    };
    vec![
        Command {
            name: "plan_multicam_record_resize",
            description: "Preview a trim or explicit head/tail extension of a managed multicam reel. Retain original camera handles and common-interval picture cuts; check independently rounded audio edges on exact native recorder clocks, available FIR handles, original byte identities and external bindings.",
            mutates: false,
            schema: schema(false),
            run: |s, a| run(s, a, false),
        },
        Command {
            name: "apply_multicam_record_resize",
            description: "Apply a reviewed multicam record resize without rippling other tracks. Preserve camera availability, retained piece IDs, recorder phase/certificates and picture/audio source alignment; no inferred sync.",
            mutates: true,
            schema: schema(true),
            run: |s, a| run(s, a, true),
        },
    ]
}
