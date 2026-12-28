//! Premiere-style editing tools: ripple/roll/slip/slide, markers, track control, range ops.
mod slices;
mod sync_roll;
mod sync_slip;
mod silence;
mod sections;
pub(crate) use slices::{split_one,rebind};
pub(crate) use slices::cut as cut_linked_member;
use crate::commands::Command;
use crate::model::*;
use serde_json::{json, Value};

fn s(d: &str) -> Value { json!({"type":"string","description":d}) }
fn n(d: &str) -> Value { json!({"type":"number","description":d}) }
fn obj(props: Vec<(&str, Value)>, req: &[&str]) -> Value {
    let mut m = serde_json::Map::new(); for (k, v) in props { m.insert(k.into(), v); }
    json!({"type":"object","properties":m,"required":req})
}
fn sa<'a>(a: &'a Value, k: &str) -> Result<&'a str, String> { a.get(k).and_then(|v| v.as_str()).ok_or_else(|| crate::errors::arg_err(a, k, "string")) }
fn na(a: &Value, k: &str) -> Result<f64, String> { a.get(k).and_then(|v| v.as_f64()).ok_or_else(|| crate::errors::arg_err(a, k, "number")) }
fn on(a: &Value, k: &str, d: f64) -> f64 { a.get(k).and_then(|v| v.as_f64()).unwrap_or(d) }
const EPS: f64 = 1e-6;
// Compare in frame units, not a fixed number of milliseconds. The tiny
// tolerance absorbs f64 round-off at fractional rates and long timecodes,
// never a visible fraction of a frame.
const CUT_EPS_FRAMES: f64 = 1e-5;
fn at_least_frame(duration: f64, fps: f64) -> bool {
    fps.is_finite() && fps > 0.0 && duration.is_finite()
        && duration * fps >= 1.0 - CUT_EPS_FRAMES
}
fn adjacent(a: f64, b: f64, fps: f64) -> bool {
    fps.is_finite() && fps > 0.0 && ((a - b) * fps).abs() <= CUT_EPS_FRAMES
}

/// A `delta`/timecode argument: a plain number (seconds, unchanged behavior) or a timecode-delta string like
/// "+10", "-5 frames", "3f", "2 sec" (unit defaults to seconds when omitted). Frame units convert through the
/// project's own fps. FEATURES.md "rolling/regular edit by timecode text helpers".
fn delta_arg(a: &Value, k: &str, fps: f64) -> Result<f64, String> {
    let v = a.get(k).ok_or_else(|| crate::errors::arg_err(a, k, "number or timecode-delta string"))?;
    if let Some(n) = v.as_f64() { if !n.is_finite() { return Err(format!("{k} must be a finite number")); } return Ok(n); }
    let raw = v.as_str().ok_or_else(|| format!("{k} must be a number or a timecode-delta string like '+10', '-5 frames', '3f'"))?;
    let t = raw.trim();
    if t.is_empty() { return Err(format!("{k} string is empty")); }
    let bytes = t.as_bytes();
    let mut i = 0usize;
    if i < bytes.len() && (bytes[i] == b'+' || bytes[i] == b'-') { i += 1; }
    let start_digits = i;
    while i < bytes.len() && (bytes[i].is_ascii_digit() || bytes[i] == b'.') { i += 1; }
    if i == start_digits { return Err(format!("{k} '{t}' has no number in it; use e.g. '+10', '-5 frames', '3f'")); }
    let (num_part, rest) = t.split_at(i);
    let value: f64 = num_part.parse().map_err(|_| format!("{k} '{t}' is not a valid number"))?;
    let unit = rest.trim().to_ascii_lowercase();
    match unit.as_str() {
        "" | "s" | "sec" | "secs" | "second" | "seconds" => Ok(value),
        "f" | "frame" | "frames" => { if !(fps > 0.0) { return Err("project fps must be > 0 to convert a frame delta".into()); } Ok(value / fps) }
        o => Err(format!("{k} unit '{o}' not recognized; use seconds (default, or 's'/'sec') or frames ('f'/'frame'/'frames')")),
    }
}
/// Schema for a `delta`/timecode argument: accepts a JSON number or a timecode-delta string.
fn delta_schema(d: &str) -> Value { json!({"type":["number","string"],"description": format!("{d}; or a timecode-delta string like '+10', '-5 frames', '3f' (unit defaults to seconds)")}) }


/// (track index, clip index)
fn loc(p: &Project, id: &str) -> Result<(usize, usize), String> {
    for (ti, t) in p.tracks.iter().enumerate() { if let Some(ci) = t.clips.iter().position(|c| c.id == id) { return Ok((ti, ci)); } }
    Err(format!("no clip '{id}'"))
}
fn unlocked(p: &Project, ti: usize) -> Result<(), String> { if p.tracks[ti].locked { Err(format!("track {} is locked", p.tracks[ti].id)) } else { Ok(()) } }
/// Shift every clip on the track that starts at/after `t` by `d`.
fn shift_after(tr: &mut Track, t: f64, d: f64, skip: &str) { for c in tr.clips.iter_mut() { if c.id != skip && c.start >= t - EPS { let ns = (c.start + d).max(0.0); if ns != c.start { std::sync::Arc::make_mut(c).start = ns; } } } }

/// Plan all participating tracks before mutation. One razor pass constructs the
/// complete old-to-new ID map, so parent/matte/graph inputs on a different
/// selected track follow the corresponding right-hand piece.
pub(crate) fn insert_gaps<'a>(
    ss: &mut crate::commands::Session,
    track_ids: impl IntoIterator<Item = &'a str>,
    at: f64,
    duration: f64,
) -> Result<(), String> {
    if !at.is_finite() || at < 0.0 {
        return Err("at must be a finite time >= 0".into());
    }
    if !duration.is_finite() || duration <= 0.0 || duration > 1.0e6 {
        return Err("duration must be > 0 and at most 1000000 seconds".into());
    }
    let mut selected = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for id in track_ids {
        if !seen.insert(id) { continue; }
        let ti = ss.project.tracks.iter().position(|t| t.id == id).ok_or("no such track")?;
        unlocked(&ss.project, ti)?;
        selected.push(ti);
    }
    slices::razor(&mut ss.project, &selected, at)?;
    for ti in selected { shift_after(&mut ss.project.tracks[ti], at, duration, ""); }
    Ok(())
}
/// Shared core of `lift_range`, reused directly by `add_clip`'s mode:"overwrite" (same reasoning as `insert_gaps`).
pub(crate) fn do_lift_range(ss: &mut crate::commands::Session, track_id: &str, start: f64, end: f64, extract: bool) -> Result<(), String> {
    if end <= start { return Err("end must be > start".into()); }
    let ti=ss.project.tracks.iter().position(|tr|tr.id==track_id).ok_or("no such track")?;
    unlocked(&ss.project,ti)?;
    slices::lift(&mut ss.project,&[ti],start,end,extract)?;
    Ok(())
}
fn new_marker_id(p: &mut Project) -> String { p.gen_id("marker") }

pub fn commands() -> Vec<Command> { vec![
    sync_roll::command(),
    sync_slip::command(),
    Command { name: "reorder_timeline_sections", description: "Reorder a complete partition of the timeline as half-open frame ranges. All tracks and markers move together; one undo. Dry-run validates unsupported boundaries.", mutates:true,
        schema: obj(vec![
            ("ranges", json!({"type":"array","minItems":1,"maxItems":4096,"items":{"type":"array","minItems":2,"maxItems":2,"items":{"type":"integer","minimum":0}},"description":"New order of [first,end_exclusive) original-frame ranges; must cover every frame exactly once."})),
            ("dry_run", json!({"type":"boolean","description":"Preview validated section map and counts; no mutation or undo."})),
            ("expect_revision", s("Revision returned by dry_run; reject if project has since changed"))], &["ranges"]),
        run:sections::reorder },
    Command { name: "extract_frames", description: "Ripple-remove one or more half-open frame ranges on synchronized tracks. Overlaps merge in original timeline coordinates. One undo.", mutates:true,
        schema: obj(vec![
            ("ranges", json!({"type":"array","minItems":1,"maxItems":4096,"items":{"type":"array","minItems":2,"maxItems":2,"items":{"type":"integer","minimum":0}},"description":"[first frame, end exclusive] pairs at project fps"})),
            ("track_ids", json!({"type":"array","items":{"type":"string"},"description":"Defaults to all unlocked tracks"})),
            ("move_markers", json!({"type":"boolean","description":"Ripple markers too. Defaults to true when all tracks are selected."}))], &["ranges"]),
        run:slices::extract_frames },
    Command { name: "ripple_delete", description: "Delete a clip and close the gap: later clips on the same track shift left (Premiere ripple delete).", mutates: true,
        schema: obj(vec![("clip_id", s("clip"))], &["clip_id"]),
        run: |ss, a| { let id = sa(a, "clip_id")?; let (ti, ci) = loc(&ss.project, id)?; unlocked(&ss.project, ti)?;
            let c = ss.project.tracks[ti].clips.remove(ci); shift_after(&mut ss.project.tracks[ti], c.start + c.duration, -c.duration, ""); Ok(json!({"shifted_by":-c.duration})) } },
    Command { name: "ripple_trim", description: "Ripple trim: change the clip's head or tail by `delta` seconds (negative shortens). Later clips on the track shift to follow. edge: tail | head.", mutates: true,
        schema: obj(vec![("clip_id", s("clip")), ("edge", json!({"type":"string","enum":["head","tail"]})), ("delta", delta_schema("seconds, +grow / -shrink"))], &["clip_id","edge","delta"]),
        run: |ss, a| { let id = sa(a, "clip_id")?; let fps = ss.project.fps; let d = delta_arg(a, "delta", fps)?; let (ti, ci) = loc(&ss.project, id)?; unlocked(&ss.project, ti)?;
            crate::render::original_vfr::refuse_relative_edit(&ss.project,&ss.project.tracks[ti].clips[ci])?; let c = ss.project.tracks[ti].cm(ci); if c.analytic_speed_curve.is_some()&&matches!(c.time_mode,TimeMode::Reverse){return Err("reverse analytic_v2 ripple trim is not yet supported; use split_clip then ripple_delete".into())} let old_end = c.start + c.duration;
            if !at_least_frame(c.duration + d, fps) { return Err("clip would be shorter than 1 frame".into()); }
            match sa(a, "edge")? { "tail" => { crate::reverse_picture::tail_delta(c,d)?; c.duration += d; } "head" => { slices::head(c,-d); c.duration += d; } o => return Err(format!("bad edge {o}")) }
            shift_after(&mut ss.project.tracks[ti], old_end, d, id); Ok(json!({"duration": ss.project.tracks[ti].clips[ci].duration})) } },
    Command { name: "roll_edit", description: "Rolling edit: move the cut between two adjacent clips by `delta` seconds; total length is unchanged.", mutates: true,
        schema: obj(vec![("left_clip_id", s("clip before the cut")), ("right_clip_id", s("clip after the cut")), ("delta", delta_schema("seconds, + moves cut later"))], &["left_clip_id","right_clip_id","delta"]),
        run: |ss, a| { let fps = ss.project.fps; let d = delta_arg(a, "delta", fps)?; let (t1, i1) = loc(&ss.project, sa(a, "left_clip_id")?)?; let (t2, i2) = loc(&ss.project, sa(a, "right_clip_id")?)?; if t1 != t2 { return Err("clips must be on the same track".into()); } unlocked(&ss.project, t1)?;
            crate::render::original_vfr::refuse_relative_edit(&ss.project,&ss.project.tracks[t1].clips[i1])?;
            crate::render::original_vfr::refuse_relative_edit(&ss.project,&ss.project.tracks[t1].clips[i2])?;
            let tr = &mut ss.project.tracks[t1]; if !adjacent(tr.clips[i1].start + tr.clips[i1].duration, tr.clips[i2].start, fps) { return Err("clips are not adjacent".into()); }
            if !at_least_frame(tr.clips[i1].duration + d, fps) || !at_least_frame(tr.clips[i2].duration - d, fps) { return Err("roll too large".into()); }
            {let l=tr.cm(i1);crate::reverse_picture::tail_delta(l,d)?;l.duration+=d;} let r = tr.cm(i2); r.start += d; r.duration -= d; slices::head(r,d); Ok(json!({"ok":true})) } },
    Command { name: "slip_clip", description: "Slip: shift which part of the source shows inside the clip (in-point += delta) without moving or resizing it.", mutates: true,
        schema: obj(vec![("clip_id", s("clip")), ("delta", delta_schema("source seconds"))], &["clip_id","delta"]),
        run: |ss, a| { let fps = ss.project.fps; let d = delta_arg(a, "delta", fps)?; let (ti, ci) = loc(&ss.project, sa(a, "clip_id")?)?; unlocked(&ss.project, ti)?; crate::render::original_vfr::refuse_relative_edit(&ss.project,&ss.project.tracks[ti].clips[ci])?; let c = ss.project.tracks[ti].cm(ci); c.in_point = (c.in_point + d).max(0.0); Ok(json!({"in_point":c.in_point})) } },
    Command { name: "set_split_edit", description: "J/L cut: the incoming clip's audio starts `seconds` before its video (j) or the outgoing audio runs on (l); video edit unchanged.", mutates: true,
        schema: obj(vec![("clip_id", s("the INCOMING clip of the cut")), ("kind", json!({"type":"string","enum":["j","l","none"]})), ("seconds", json!({"type":"number","minimum":0,"description":"audio offset; required for j/l, ignored for none"}))], &["clip_id","kind"]),
        run: |ss, a| { let (ti, bi) = loc(&ss.project, sa(a, "clip_id")?)?; unlocked(&ss.project, ti)?;
            let kind = sa(a, "kind")?.to_string(); if !matches!(kind.as_str(), "j" | "l" | "none") { return Err(format!("kind must be j, l or none, got '{kind}'")); }
            let d = if kind == "none" { 0.0 } else { match a.get("seconds").and_then(|v| v.as_f64()) { Some(v) if v.is_finite() && v >= 0.0 => v, _ => return Err("seconds must be a finite number >= 0 for a j or l cut".into()) } };
            let tr = &ss.project.tracks[ti]; let b: &Clip = &tr.clips[bi];
            let ai = tr.clips.iter().position(|c| c.id != b.id && (c.start + c.duration - b.start).abs() < EPS);
            let forward = |c: &Clip| -> Result<(), String> { if !matches!(c.source, Source::Media { .. }) { return Err(format!("clip {} is not a media clip", c.id)); }
                if kind!="none"&&c.analytic_speed_curve.is_some(){return Err("analytic_v2 does not support J/L audio handles; clear analytic ramp or use kind none".into())} if c.audio.reverse || !matches!(c.time_mode, TimeMode::Normal) { return Err(format!("clip {}: split edits need forward-playing clips", c.id)); } Ok(()) };
            forward(b)?; if let Some(i) = ai { forward(&*tr.clips[i])?; }
            match kind.as_str() {
                "j" => { if b.in_point - d * b.speed < -1e-9 { return Err(format!("not enough handle: clip {} has {:.3} s of source before its in-point, J needs {d}", b.id, (b.in_point / b.speed).max(0.0))); }
                    if b.start - d < 0.0 { return Err(format!("clip {} starts at {} s; its audio cannot lead by {d} s", b.id, b.start)); }
                    if let Some(i) = ai { let o = &tr.clips[i]; if o.duration + o.audio.lead - d <= 0.0 { return Err(format!("the outgoing clip {}'s audio would vanish", o.id)); } } }
                "l" => { if b.duration + b.audio.tail - d <= 0.0 { return Err(format!("the incoming clip {}'s audio would vanish", b.id)); }
                    if let Some(i) = ai { let o = &tr.clips[i]; let ad = match &o.source { Source::Media { asset } => ss.project.assets.get(asset).map_or(0.0, |x| x.duration), _ => 0.0 };
                        if ad > 0.0 && o.in_point + (o.duration + d) * o.speed > ad + EPS { return Err(format!("not enough handle: clip {} has {:.3} s of source after its out-point, L needs {d}", o.id, ((ad - o.in_point) / o.speed - o.duration).max(0.0))); } } }
                _ => {}
            }
            let (lead, tail) = match kind.as_str() { "j" => (d, -d), "l" => (-d, d), _ => (0.0, 0.0) };
            let tr = &mut ss.project.tracks[ti]; if tr.clips[bi].audio.lead != lead { tr.cm(bi).audio.lead = lead; }
            if let Some(i) = ai { if tr.clips[i].audio.tail != tail { tr.cm(i).audio.tail = tail; } }
            let (b, o) = (&tr.clips[bi], ai.map(|i| &tr.clips[i]));
            Ok(json!({"incoming": b.id, "outgoing": o.map(|o| &o.id), "kind": kind, "seconds": d, "incoming_lead": b.audio.lead, "outgoing_tail": o.map(|o| o.audio.tail)})) } },
    Command { name: "slide_clip", description: "Slide: move a clip by `delta`; the previous clip's tail and next clip's head absorb the change so total length is unchanged.", mutates: true,
        schema: obj(vec![("clip_id", s("clip")), ("delta", delta_schema("seconds"))], &["clip_id","delta"]),
        run: |ss, a| { let fps = ss.project.fps; let d = delta_arg(a, "delta", fps)?; let (ti, ci) = loc(&ss.project, sa(a, "clip_id")?)?; unlocked(&ss.project, ti)?;
            let tr = &ss.project.tracks[ti]; let (st, en) = (tr.clips[ci].start, tr.clips[ci].start + tr.clips[ci].duration);
            let prev = tr.clips.iter().position(|c| adjacent(c.start + c.duration, st, fps) && c.id != tr.clips[ci].id); let next = tr.clips.iter().position(|c| adjacent(c.start, en, fps) && c.id != tr.clips[ci].id);
            for i in prev.into_iter().chain(next) {crate::render::original_vfr::refuse_relative_edit(&ss.project,&tr.clips[i])?;}
            let tr = &mut ss.project.tracks[ti];
            // Validate the entire three-clip move before mutating either neighbor.
            // An ordinary tool error is not an undo entry.
            if prev.is_some_and(|p| !at_least_frame(tr.clips[p].duration + d, fps)) { return Err("previous clip too short".into()); }
            if next.is_some_and(|x| !at_least_frame(tr.clips[x].duration - d, fps)) { return Err("next clip too short".into()); }
            if st + d < 0.0 { return Err("slide would start before the timeline".into()); }
            if let Some(p) = prev { let l=tr.cm(p);crate::reverse_picture::tail_delta(l,d)?;l.duration+=d; }
            if let Some(x) = next { let r = tr.cm(x); r.start += d; r.duration -= d; slices::head(r,d); }
            tr.cm(ci).start += d; Ok(json!({"ok":true})) } },
    Command { name: "insert_gap", description: "Insert empty time on a track at `at`: clips starting at/after it shift later by `duration` (a clip spanning `at` is split).", mutates: true,
        schema: obj(vec![("track_id", s("track")), ("at", n("seconds")), ("duration", n("seconds"))], &["track_id","at","duration"]),
        run: |ss, a| { let (at, d) = (na(a, "at")?, na(a, "duration")?); let tid = sa(a, "track_id")?.to_string(); insert_gaps(ss, [tid.as_str()], at, d)?; Ok(json!({"ok":true})) } },
    Command { name: "lift_range", description: "Lift: remove all material between `start` and `end` on a track, leaving a gap (clips are cut/trimmed as needed). extract=true closes the gap (ripple).", mutates: true,
        schema: obj(vec![("track_id", s("track")), ("start", n("s")), ("end", n("s")), ("extract", json!({"type":"boolean"}))], &["track_id","start","end"]),
        run: |ss, a| { let (st, en) = (na(a, "start")?, na(a, "end")?); let ex = a.get("extract").and_then(|v| v.as_bool()).unwrap_or(false); let tid = sa(a, "track_id")?.to_string(); do_lift_range(ss, &tid, st, en, ex)?; Ok(json!({"ok":true})) } },
    Command { name: "duplicate_clip", description: "Copy a clip (all effects, keyframes, masks) to a new start time, optionally onto another track. Returns the new clip id.", mutates: true,
        schema: obj(vec![("clip_id", s("clip")), ("start", n("new timeline start")), ("track_id", s("optional destination track"))], &["clip_id","start"]),
        run: |ss, a| { if crate::av_link::is_member(&ss.project,sa(a,"clip_id")?){return Err("cannot duplicate one linked A/V member; unlink first".into());} let (ti, ci) = loc(&ss.project, sa(a, "clip_id")?)?; let nid = ss.project.gen_id("clip"); let mut c: Clip = (*ss.project.tracks[ti].clips[ci]).clone(); c.id = nid.clone(); c.start = na(a, "start")?; c.transition_in = None;
            let dst = match a.get("track_id").and_then(|v| v.as_str()) { Some(t) => ss.project.tracks.iter().position(|x| x.id == t).ok_or("no such track")?, None => ti }; unlocked(&ss.project, dst)?; ss.project.tracks[dst].clips.push(std::sync::Arc::new(c)); let oid = sa(a, "clip_id")?.to_string(); ss.project.grade_scopes.copy_binding(&oid, &nid); Ok(json!({"clip_id":nid})) } },
    Command { name: "loop_clip", description: "Repeat a clip: add `times` extra copies right after it on the same track, each starting where the previous one ends plus `gap` seconds (default 0). Copies carry all effects, keyframes, masks and the grade binding; transitions are not copied. Returns the new clip ids in order. Does not move or trim other clips: use ripple/insert_gap first if the space is occupied.", mutates: true,
        schema: obj(vec![("clip_id", s("clip to repeat")), ("times", n("extra copies, 1..100")), ("gap", n("seconds between copies, >= 0, default 0"))], &["clip_id","times"]),
        run: |ss, a| { let t = na(a, "times")?; if t.fract() != 0.0 || !(1.0..=100.0).contains(&t) { return Err("times must be an integer 1..100".into()); } let gap = on(a, "gap", 0.0); if !gap.is_finite() || gap < 0.0 { return Err("gap must be a finite number >= 0".into()); }
            if crate::av_link::is_member(&ss.project,sa(a,"clip_id")?){return Err("cannot duplicate one linked A/V member; unlink first".into());} let (ti, ci) = loc(&ss.project, sa(a, "clip_id")?)?; unlocked(&ss.project, ti)?; let src: Clip = (*ss.project.tracks[ti].clips[ci]).clone(); let oid = src.id.clone(); let mut ids = vec![];
            for k in 1..=(t as usize) { let nid = ss.project.gen_id("clip"); let mut c = src.clone(); c.id = nid.clone(); c.start = src.start + k as f64 * (src.duration + gap); c.transition_in = None; ss.project.tracks[ti].clips.push(std::sync::Arc::new(c)); ss.project.grade_scopes.copy_binding(&oid, &nid); ids.push(nid); }
            Ok(json!({"clip_ids": ids})) } },
    Command { name: "distribute_clips", description: "Re-lay all clips of a track in start order so each begins `gap` seconds after the previous one ends (gap default 0 = butt-joined). The first clip keeps its start unless `start` is given. Only clip starts change; durations, order and everything else stay. Clips already in place are untouched. Returns how many moved.", mutates: true,
        schema: obj(vec![("track_id", s("track")), ("gap", n("seconds between clips, >= 0, default 0")), ("start", n("optional new start of the first clip, >= 0"))], &["track_id"]),
        run: |ss, a| { let gap = on(a, "gap", 0.0); if !gap.is_finite() || gap < 0.0 { return Err("gap must be a finite number >= 0".into()); } let tid = sa(a, "track_id")?.to_string(); let ti = ss.project.tracks.iter().position(|t| t.id == tid).ok_or("no such track")?; unlocked(&ss.project, ti)?;
            let first = match a.get("start").and_then(|v| v.as_f64()) { Some(v) => { if !v.is_finite() || v < 0.0 { return Err("start must be a finite number >= 0".into()); } Some(v) } None => None };
            let tr = &mut ss.project.tracks[ti]; let mut order: Vec<usize> = (0..tr.clips.len()).collect(); order.sort_by(|&x, &y| tr.clips[x].start.partial_cmp(&tr.clips[y].start).unwrap_or(std::cmp::Ordering::Equal).then(x.cmp(&y)));
            let mut cur = 0.0; let mut moved = 0usize; for (k, &i) in order.iter().enumerate() { let want = if k == 0 { first.unwrap_or(tr.clips[i].start) } else { cur + gap }; if (tr.clips[i].start - want).abs() > EPS { tr.cm(i).start = want; moved += 1; } cur = want + tr.clips[i].duration; }
            Ok(json!({"moved": moved})) } },
    Command { name: "swap_clips", description: "Swap the order of two clips on the same track. The one that was first takes the first slot's start, the other follows after the same gap that separated them, so the pair occupies exactly the same span. Durations and everything else stay. Refuses when another clip sits between or overlaps the pair, or the clips overlap each other.", mutates: true,
        schema: obj(vec![("clip_a", s("first clip")), ("clip_b", s("second clip, same track"))], &["clip_a","clip_b"]),
        run: |ss, a| { let (ia, ib) = (sa(a, "clip_a")?.to_string(), sa(a, "clip_b")?.to_string()); if ia == ib { return Err("clip_a and clip_b must differ".into()); } let (ta, ca) = loc(&ss.project, &ia)?; let (tb, cb) = loc(&ss.project, &ib)?; if ta != tb { return Err("clips must be on the same track".into()); } unlocked(&ss.project, ta)?;
            let tr = &mut ss.project.tracks[ta]; let (e, l) = if tr.clips[ca].start <= tr.clips[cb].start { (ca, cb) } else { (cb, ca) }; let (es, ee, ls, ld) = (tr.clips[e].start, tr.clips[e].start + tr.clips[e].duration, tr.clips[l].start, tr.clips[l].duration);
            if ls < ee - EPS { return Err("clips overlap each other".into()); } let gap = ls - ee; let (lo, hi) = (es, ls + ld);
            if tr.clips.iter().enumerate().any(|(i, c)| i != e && i != l && c.start < hi - EPS && c.start + c.duration > lo + EPS) { return Err("another clip sits within the span of the pair".into()); }
            let ed = ee - es; tr.cm(l).start = es; tr.cm(e).start = es + ld + gap; let _ = ed; Ok(json!({"first": tr.clips[l].id.clone(), "second": tr.clips[e].id.clone()})) } },
    Command { name: "rate_stretch", description: "Rate stretch: make a clip fit `duration` seconds by changing its speed (source range preserved).", mutates: true,
        schema: obj(vec![("clip_id", s("clip")), ("duration", n("new timeline duration"))], &["clip_id","duration"]),
        run: |ss, a| { let d = na(a, "duration")?; if !at_least_frame(d, ss.project.fps) { return Err("duration too short".into()); } let (ti, ci) = loc(&ss.project, sa(a, "clip_id")?)?; let c = ss.project.tracks[ti].cm(ci); if c.analytic_speed_curve.is_some(){return Err("rate_stretch requires constant speed; clear analytic_v2 ramp first".into())} let sp = c.speed * c.duration / d; if !(0.1..=100.0).contains(&sp) { return Err(format!("resulting speed {sp:.2} out of 0.1..100")); } c.speed = sp; c.duration = d; Ok(json!({"speed":sp})) } },
    Command { name: "add_marker", description: "Add a timeline marker (cut points, beats, notes). Returns marker id.", mutates: true,
        schema: obj(vec![("time", n("seconds")), ("name", s("label")), ("duration", n("range length, 0 = point")), ("color", s("color name"))], &["time"]),
        run: |ss, a| { let id = new_marker_id(&mut ss.project); ss.project.markers.push(Marker { id: id.clone(), time: na(a, "time")?, duration: on(a, "duration", 0.0), name: a.get("name").and_then(|v| v.as_str()).unwrap_or("").into(), color: a.get("color").and_then(|v| v.as_str()).unwrap_or("blue").into() }); ss.project.markers.sort_by(|x, y| x.time.partial_cmp(&y.time).unwrap()); Ok(json!({"marker_id":id})) } },
    Command { name: "list_markers", description: "List all markers sorted by time.", mutates: false, schema: obj(vec![], &[]),
        run: |ss, _| Ok(json!({"markers": ss.project.markers})) },
    Command { name: "remove_marker", description: "Delete a marker by id.", mutates: true, schema: obj(vec![("marker_id", s("id"))], &["marker_id"]),
        run: |ss, a| { let id = sa(a, "marker_id")?; let l = ss.project.markers.len(); ss.project.markers.retain(|m| m.id != id); if l == ss.project.markers.len() { Err("no such marker".into()) } else { Ok(json!({"ok":true})) } } },
    Command { name: "snap_time", description: "Find the nearest edit point (clip edges, markers, playhead 0) to `time` within `tolerance` seconds. Use for precise placement.", mutates: false,
        schema: obj(vec![("time", n("seconds")), ("tolerance", n("seconds, default 0.1"))], &["time"]),
        run: |ss, a| { let t = na(a, "time")?; let tol = on(a, "tolerance", 0.1); let mut pts = vec![0.0]; for tr in &ss.project.tracks { for c in &tr.clips { pts.push(c.start); pts.push(c.start + c.duration); } } for m in &ss.project.markers { pts.push(m.time); }
            let best = pts.into_iter().filter(|p| (p - t).abs() <= tol).min_by(|x, y| (x - t).abs().partial_cmp(&(y - t).abs()).unwrap()); Ok(json!({"snapped": best.is_some(), "time": best.unwrap_or(t)})) } },
    Command { name: "list_edit_points", description: "All cut points across tracks (sorted, deduped) - for scene-aware AI edits.", mutates: false, schema: obj(vec![], &[]),
        run: |ss, _| { let mut v: Vec<f64> = vec![]; for tr in &ss.project.tracks { for c in &tr.clips { v.push(c.start); v.push(c.start + c.duration); } } v.sort_by(|a, b| a.partial_cmp(b).unwrap()); v.dedup_by(|a, b| (*a - *b).abs() < 1e-3); Ok(json!({"points": v})) } },
    Command { name: "set_track", description: "Track controls: lock, mute, solo, rename, reorder. locked blocks edits from the timeline tools; muted silences this track's audio; solo plays only soloed tracks project-wide -- when any track is soloed, every non-soloed track is silent regardless of its own muted flag (standard NLE behaviour: Premiere/Resolve/Reaper all work this way); index reorders z-position, 0 = bottom.", mutates: true,
        schema: obj(vec![("track_id", s("track")), ("locked", json!({"type":"boolean"})), ("muted", json!({"type":"boolean"})), ("solo", json!({"type":"boolean"})), ("name", s("name")), ("index", n("new z index"))], &["track_id"]),
        run: |ss, a| { let tid = sa(a, "track_id")?; let ti = ss.project.tracks.iter().position(|t| t.id == tid).ok_or("no such track")?;
            if let Some(l) = a.get("locked").and_then(|v| v.as_bool()) { ss.project.tracks[ti].locked = l; } if let Some(nm) = a.get("name").and_then(|v| v.as_str()) { ss.project.tracks[ti].name = nm.into(); }
            if let Some(m) = a.get("muted").and_then(|v| v.as_bool()) { ss.project.tracks[ti].muted = m; } if let Some(so) = a.get("solo").and_then(|v| v.as_bool()) { ss.project.tracks[ti].solo = so; }
            if let Some(ix) = a.get("index").and_then(|v| v.as_f64()) { let t = ss.project.tracks.remove(ti); let ix = (ix as usize).min(ss.project.tracks.len()); ss.project.tracks.insert(ix, t); }
            Ok(json!({"ok":true, "locked": ss.project.tracks[ti].locked, "muted": ss.project.tracks[ti].muted, "solo": ss.project.tracks[ti].solo})) } },
    Command { name: "delete_track", description: "Delete a track and all its clips.", mutates: true, schema: obj(vec![("track_id", s("track"))], &["track_id"]),
        run: |ss, a| { let tid = sa(a, "track_id")?; let l = ss.project.tracks.len(); ss.project.tracks.retain(|t| t.id != tid); if l == ss.project.tracks.len() { Err("no such track".into()) } else { Ok(json!({"ok":true})) } } },
    Command { name: "split_all_at", description: "Razor: split every unlocked clip crossing `at` on all tracks (Premiere 'razor all').", mutates: true,
        schema: obj(vec![("at", n("seconds"))], &["at"]),
        run: |ss, a| { let at = na(a, "at")?; let tracks: Vec<_> = (0..ss.project.tracks.len()).filter(|&i|!ss.project.tracks[i].locked).collect();
            let cnt = slices::razor(&mut ss.project,&tracks,at)?; Ok(json!({"split": cnt})) } },
    Command { name: "remove_silence_cuts", description: "Ripple-extract silence ranges on one track, in original timeline seconds. Overlapping, repeated and touching ranges are removed once. Preview the normalized cuts with dry_run; applying the plan is one undo step.", mutates: true,
        schema: obj(vec![("track_id", s("track")), ("ranges", json!({"type":"array","maxItems":4096,"items":{"type":"array","minItems":2,"maxItems":2,"items":{"type":"number","minimum":0}}})), ("dry_run", json!({"type":"boolean","description":"report the plan without changing the project or undo history"}))], &["track_id","ranges"]),
        run: silence::remove },
] }
