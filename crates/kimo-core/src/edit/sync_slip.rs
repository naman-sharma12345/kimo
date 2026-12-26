//! Multi-clip slip: a source-relative operation, not a timeline displacement.
//! Keep the selection explicit, validate the entire group before committing,
//! and convert common project-frame movement through each clip's playback rate.
use super::*;
use crate::commands::Session;
use std::collections::HashSet;

pub(super) fn command() -> Command {
    Command {
        name: "slip_synced_clips",
        description: "Slip selected forward media clips together by signed project frames, without changing timeline timing or local animation. Checks all source handles, track locks and supported playback modes; no partial edits. A dry run reports source ranges and revision.",
        mutates: true,
        schema: obj(vec![
            ("clip_ids",json!({"type":"array","minItems":1,"maxItems":256,"uniqueItems":true,"items":{"type":"string"}})),
            ("delta_frames",json!({"type":"integer","description":"Signed project-frame shift of content; source seconds shift by delta_frames / project fps * each clip speed."})),
            ("dry_run",json!({"type":"boolean","description":"Validate sources and report changes without editing."})),
            ("expect_revision",s("Require the timeline revision returned by the dry run.")),
        ], &["clip_ids","delta_frames"]),
        run,
    }
}

fn run(ss: &mut Session, args: &Value) -> Result<Value, String> {
    let p = &ss.project;
    let fps = p.fps;
    if !fps.is_finite() || fps <= 0. {
        return Err("invalid project frame rate".into());
    }
    let d = args["delta_frames"]
        .as_i64()
        .filter(|v| v.unsigned_abs() < (1_u64 << 53))
        .ok_or("delta_frames must be an exactly representable signed integer")?;
    let dry = args
        .get("dry_run")
        .map(|v| v.as_bool().ok_or("dry_run must be boolean"))
        .transpose()?
        .unwrap_or(false);
    let rev = crate::ext::batch::revision(ss);
    if let Some(expected) = args.get("expect_revision") {
        if expected.as_str() != Some(&rev) {
            return Err("stale timeline revision; preview the slip again".into());
        }
    }
    let ids = args["clip_ids"]
        .as_array()
        .filter(|a| !a.is_empty() && a.len() <= 256)
        .ok_or("select 1..256 distinct media clip IDs")?;
    let mut seen = HashSet::new();
    let mut plan = Vec::with_capacity(ids.len());
    let mut report = Vec::with_capacity(ids.len());
    for id in ids {
        let id = id.as_str().ok_or("clip_ids must contain strings")?;
        if !seen.insert(id) {
            return Err(format!("duplicate selected clip '{id}'"));
        }
        let (ti, ci) = loc(p, id)?;
        unlocked(p, ti)?;
        let c = &p.tracks[ti].clips[ci];
        if !matches!(c.source, Source::Media { .. }) || !at_least_frame(c.duration, fps) {
            return Err(format!(
                "clip '{id}' needs a forward media source at least one frame long"
            ));
        }
        // Transition-in may consume a source handle outside the apparent clip.
        // Reject a possible outgoing transition too, even on a separate track
        // (Kimo may lift incoming footage to another layer for the transition).
        let end = c.start + c.duration;
        if p.tracks.iter().flat_map(|t| &t.clips).any(|v| {
            v.id != c.id
                && v.transition_in.is_some()
                && v.start < end + EPS
                && v.start >= c.start - EPS
        }) {
            return Err(format!(
                "clip '{id}' may feed a transition; remove it before slipping"
            ));
        }
        let shift = d as f64 / fps * c.speed;
        let old = c.in_point;
        let new = old + shift;
        if d != 0 && new == old {
            return Err(format!(
                "clip '{id}' slip is not representable in its source clock"
            ));
        }
        super::sync_roll::check_source(p, c, new, c.duration)?;
        let new = new.max(0.); // eliminate roundoff a hair below source time zero
        report.push(json!({"clip_id":id,"track_id":p.tracks[ti].id,
            "old_in":old,"new_in":new,"new_out":new+c.duration*c.speed}));
        plan.push((ti, ci, new));
    }
    if !dry && d != 0 {
        for (ti, ci, new) in plan {
            ss.project.tracks[ti].cm(ci).in_point = new;
        }
    }
    Ok(json!({"delta_frames":d,"clips":report,"revision":rev,
        "dry_run":dry,"no_history":dry||d==0}))
}
