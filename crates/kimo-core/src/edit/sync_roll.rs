//! Frame-addressed grouped rolls. Plan every edge and source handle against
//! the same immutable timeline before moving any picture or sound.
use super::*;
use crate::commands::Session;
use std::collections::HashSet;

pub(super) fn command() -> Command {
    Command {
        name: "roll_synced_cut",
        description: "Roll a common butt-cut on selected picture/audio tracks by a signed number of project frames. Keeps the outer endpoints fixed, validates media handles and all track locks before changing anything. Dry run returns the affected clip pairs and revision; a successful edit is one undo.",
        mutates: true,
        schema: obj(vec![
            ("track_ids",json!({"type":"array","minItems":1,"maxItems":256,"uniqueItems":true,"items":{"type":"string"}})),
            ("cut_frame",json!({"type":"integer","minimum":0,"description":"Original shared edit boundary, in project frames."})),
            ("delta_frames",json!({"type":"integer","description":"Positive moves the cut later; negative moves it earlier."})),
            ("dry_run",json!({"type":"boolean","description":"Validate and preview without modifying project or undo history."})),
            ("expect_revision",s("Reject if the timeline has changed since this preview.")),
        ], &["track_ids","cut_frame","delta_frames"]),
        run,
    }
}

pub(super) fn check_source(p: &Project, c: &Clip, new_in: f64, new_dur: f64) -> Result<(), String> {
    crate::render::original_vfr::refuse_relative_edit(p,c)?;
    if c.retimed()
        || !matches!(c.time_mode, TimeMode::Normal)
        || c.audio.reverse
        || c.audio.lead != 0.
        || c.audio.tail != 0.
        || c.transition_in.is_some()
    {
        return Err(format!("clip {}: retimed, reverse/frozen, transitioned or split-audio edits need explicit per-clip trimming",c.id));
    }
    match &c.source{
        Source::Media{asset}=>{
            let a=p.assets.get(asset).ok_or_else(||format!("clip {}: missing source asset",c.id))?;
            if !c.speed.is_finite() || c.speed<=0. || !a.duration.is_finite() || a.duration<=0. {
                return Err(format!("clip {}: need forward media with known source duration for handle checks",c.id));
            }
            let out=new_in+new_dur*c.speed;
            if !new_in.is_finite() || !out.is_finite() || new_in < -EPS || out > a.duration+EPS {
                return Err(format!("clip {}: insufficient media handle for [{new_in:.6}, {out:.6}) in {:.6} seconds",c.id,a.duration));
            }
        }
        Source::Solid{..}|Source::Gradient{..}|Source::Shape{..}=>{}
        _=>return Err(format!("clip {}: supported media handles require forward media, solids, shapes or gradients; nested or procedural sources require an explicit edit",c.id)),
    }
    Ok(())
}

fn run(ss: &mut Session, args: &Value) -> Result<Value, String> {
    let p = &ss.project;
    let fps = p.fps;
    if !fps.is_finite() || fps <= 0. {
        return Err("invalid project frame rate".into());
    }
    let cut = args["cut_frame"]
        .as_i64()
        .filter(|v| *v >= 0)
        .ok_or("cut_frame must be a nonnegative integer")?;
    let delta = args["delta_frames"]
        .as_i64()
        .ok_or("delta_frames must be a signed integer")?;
    let to = cut
        .checked_add(delta)
        .filter(|v| *v >= 0)
        .ok_or("cut would move outside the timeline")?;
    // The project stores seconds as f64. Never accept integer frame inputs
    // which cease to be distinct when converted to that representation.
    const MAX_EXACT_FRAME: i64 = (1_i64 << 53) - 1;
    if cut > MAX_EXACT_FRAME
        || to > MAX_EXACT_FRAME
        || delta.unsigned_abs() > MAX_EXACT_FRAME as u64
    {
        return Err("unrepresentable edit clock".into());
    }
    let boundary = cut as f64 / fps;
    let change = delta as f64 / fps;
    let dry = args
        .get("dry_run")
        .map(|v| v.as_bool().ok_or("dry_run must be boolean"))
        .transpose()?
        .unwrap_or(false);
    let revision = crate::ext::batch::revision(ss);
    if let Some(expected) = args.get("expect_revision") {
        if expected.as_str() != Some(&revision) {
            return Err("stale timeline revision; preview the common cut again".into());
        }
    }
    let list = args["track_ids"]
        .as_array()
        .filter(|v| !v.is_empty() && v.len() <= 256)
        .ok_or("select 1..256 distinct track IDs")?;
    let mut seen = HashSet::new();
    let mut plan = Vec::with_capacity(list.len());
    let mut report = Vec::with_capacity(list.len());
    for v in list {
        let id = v.as_str().ok_or("track_ids must contain strings")?;
        if !seen.insert(id) {
            return Err(format!("duplicate selected track '{id}'"));
        }
        let ti = p
            .tracks
            .iter()
            .position(|tr| tr.id == id)
            .ok_or_else(|| format!("no such track '{id}'"))?;
        unlocked(p, ti)?;
        let tr = &p.tracks[ti];
        let mut ends = tr
            .clips
            .iter()
            .enumerate()
            .filter(|(_, c)| adjacent(c.start + c.duration, boundary, fps));
        let mut starts = tr
            .clips
            .iter()
            .enumerate()
            .filter(|(_, c)| adjacent(c.start, boundary, fps));
        let (Some((li, l)), Some((ri, r))) = (ends.next(), starts.next()) else {
            return Err(format!("track {id}: no butt-cut at frame {cut}"));
        };
        if li == ri || ends.next().is_some() || starts.next().is_some() {
            return Err(format!("track {id}: ambiguous cut at frame {cut}"));
        }
        let lo = boundary.min(to as f64 / fps);
        let hi = boundary.max(to as f64 / fps);
        let tol = CUT_EPS_FRAMES / fps;
        if tr.clips.iter().enumerate().any(|(i, c)| {
            i != li && i != ri && c.start < hi - tol && c.start + c.duration > lo + tol
        }) {
            return Err(format!("track {id}: another clip overlaps the roll"));
        }
        let ldur = l.duration + change;
        let rdur = r.duration - change;
        if !at_least_frame(ldur, fps) || !at_least_frame(rdur, fps) {
            return Err(format!("track {id}: roll would leave less than one frame"));
        }
        let rin = r.in_point + change * r.speed;
        check_source(p, l, l.in_point, ldur)?;
        check_source(p, r, rin, rdur)?;
        report.push(
            json!({"track_id":id,"left_clip_id":l.id,"right_clip_id":r.id,
            "left_duration":ldur,"right_duration":rdur,"right_start":r.start+change}),
        );
        plan.push((ti, li, ri, ldur, rdur));
    }
    if !dry && delta != 0 {
        for (ti, li, ri, ldur, rdur) in plan {
            let tr = &mut ss.project.tracks[ti];
            tr.cm(li).duration = ldur;
            let r = tr.cm(ri);
            slices::head(r, change);
            r.start += change;
            r.duration = rdur;
        }
    }
    Ok(
        json!({"from_frame":cut,"to_frame":to,"delta_frames":delta,"pairs":report,
        "revision":revision,"dry_run":dry,"no_history":dry||delta==0}),
    )
}
