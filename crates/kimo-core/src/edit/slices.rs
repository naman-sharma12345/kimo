//! Timeline slicing uses the original clip's clock. Work in source order,
//! so every retained interval sees the same input, even after a ripple.
use super::*;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

pub(super) fn head(c: &mut Clip, delta: f64) {
    if delta == 0. {
        return;
    }
    if let Some(map) = &mut c.time_remap {
        map.offset += delta;
    } else if matches!(c.time_mode, TimeMode::Normal) {
        let advance = if delta < 0. && c.has_speed_ramp() {
            let mut earlier = c.clone();
            earlier.speed_curve = c.speed_curve.as_ref().map(|p| p.shifted(delta));
            earlier.analytic_speed_curve = c.analytic_speed_curve.as_ref().map(|p| p.shifted(delta));
            -earlier.source_time(-delta)
        } else {
            c.source_time(delta)
        };
        c.in_point = (c.in_point + advance).max(0.);
    }
    // Reverse and hold index the original source clock. The right side of
    // a reverse cut already counts down from its new, shorter duration.
    let preserve = c.time_remap.is_none() && !matches!(c.time_mode, TimeMode::Normal);
    let curve = preserve.then(|| c.speed_curve.clone());
    let analytic = preserve.then(|| c.analytic_speed_curve.clone());
    crate::keyframe::shift_clip_clock(c, delta);
    if let Some(original) = curve {
        c.speed_curve = original;
    }
    if let Some(original) = analytic { c.analytic_speed_curve = original;
    }
}

fn tail(c: &mut Clip, removed: f64) {
    if c.time_remap.is_none() && matches!(c.time_mode, TimeMode::Reverse) {
        c.in_point += c.source_time(removed);
        c.speed_curve = c.speed_curve.as_ref().map(|p| p.shifted(removed));
        c.analytic_speed_curve = c.analytic_speed_curve.as_ref().map(|p| p.shifted(removed));
    }
    if c.audio.fade_out > 0. {
        c.audio.fade_out_offset += removed + c.audio.tail;
    }
    c.audio.tail = 0.;
    c.duration -= removed;
}

pub(crate) fn cut(c: &mut Clip, at: f64, id: String) -> Clip {
    let d = at - c.start;
    let mut right = c.clone();
    right.id = id;
    right.start = at;
    right.duration = c.duration - d;
    head(&mut right, d);
    if right.audio.fade_in > 0. {
        right.audio.fade_in_offset += d + right.audio.lead;
    }
    right.audio.lead = 0.;
    right.transition_in = right
        .transition_in
        .take()
        .filter(|tr| tr.kind == "vfx_graph")
        .and_then(|mut tr| {
            let spec = tr.spec.as_mut()?;
            let offset = spec.graph_offset.unwrap_or(0.) + d;
            spec.graph_offset = Some(offset);
            (offset < tr.duration).then_some(tr)
        });
    tail(c, right.duration);
    right
}

// References within a sliced stack must stay on the matching side of the cut.
fn rebind(c: &mut Clip, ids: &HashMap<String, String>) {
    let replace = |s: &mut String| {
        if let Some(id) = ids.get(s) {
            *s = id.clone();
        }
    };
    if let Some(parent) = &mut c.parent {
        replace(parent);
    }
    if let Some(mask) = &mut c.mask {
        if let Some(mt) = &mut mask.matte {
            replace(&mut mt.source);
        }
        for layer in &mut mask.layers {
            if let Some(id) = layer.strings.get_mut("ref_clip") {
                replace(id);
            }
        }
    }
    for e in &mut c.effects {
        for (key, id) in &mut e.strings {
            if crate::layerfx::source_key(&e.kind) == Some(key.as_str())
                || key == "ref_clip"
                || (e.kind == "vfx_graph" && key.starts_with("input:"))
            {
                replace(id);
            }
        }
    }
    if let Some(id) = c
        .transition_in
        .as_mut()
        .and_then(|t| t.spec.as_mut())
        .and_then(|s| s.luma_clip.as_mut())
    {
        replace(id);
    }
    match &mut c.source {
        Source::Emitter(e) => {
            replace(&mut e.emit_clip);
            for collider in &mut e.colliders {
                if collider.kind == "layer" {
                    replace(&mut collider.clip_id);
                }
            }
        }
        Source::Particles3D(e) => replace(&mut e.sprite.clip_id),
        Source::ShardBurst(e) => {
            if let Some(id) = e.plane.as_mut().and_then(|p| p.occlusion_target.as_mut()) {
                replace(id);
            }
        }
        _ => {}
    }
}

pub(super) fn razor(p: &mut Project, tracks: &[usize], at: f64) -> usize {
    let mut ids = HashMap::new();
    for &ti in tracks {
        let len = p.tracks[ti].clips.len();
        for ci in 0..len {
            let c = &p.tracks[ti].clips[ci];
            if c.start >= at - EPS || c.start + c.duration <= at + EPS {
                continue;
            }
            let original = c.id.clone();
            let id = p.gen_id("clip");
            let right = cut(p.tracks[ti].cm(ci), at, id.clone());
            p.tracks[ti].clips.push(Arc::new(right));
            p.grade_scopes.copy_binding(&original, &id);
            ids.insert(original, id);
        }
    }
    if !ids.is_empty() {
        for &ti in tracks {
            for c in &mut p.tracks[ti].clips {
                if c.start >= at - EPS {
                    rebind(Arc::make_mut(c), &ids);
                }
            }
        }
    }
    ids.len()
}

pub(super) fn lift(p: &mut Project, tracks: &[usize], start: f64, end: f64, extract: bool) {
    let mut ids = HashMap::new();
    for &ti in tracks {
        let mut out = Vec::new();
        for mut c in std::mem::take(&mut p.tracks[ti].clips) {
            let ce = c.start + c.duration;
            if ce <= start + EPS || c.start >= end - EPS {
                out.push(c);
                continue;
            }
            let keep_left = c.start < start - EPS;
            let keep_right = ce > end + EPS;
            let right = if keep_right {
                // Keep the original ID when only its head is removed.
                let id = if keep_left {
                    p.gen_id("clip")
                } else {
                    c.id.clone()
                };
                let mut temp = (*c).clone();
                let r = cut(&mut temp, end, id.clone());
                if keep_left {
                    p.grade_scopes.copy_binding(&c.id, &id);
                    ids.insert(c.id.clone(), id);
                }
                Some(r)
            } else {
                None
            };
            if keep_left {
                tail(Arc::make_mut(&mut c), ce - start);
                out.push(c);
            }
            if let Some(r) = right {
                out.push(Arc::new(r));
            }
        }
        p.tracks[ti].clips = out;
    }
    for &ti in tracks {
        for c in &mut p.tracks[ti].clips {
            if c.start >= end - EPS {
                let c = Arc::make_mut(c);
                if !ids.is_empty() {
                    rebind(c, &ids);
                }
                if extract {
                    c.start = (c.start - (end - start)).max(0.);
                }
            }
        }
    }
}

pub(super) fn extract_frames(
    ss: &mut crate::commands::Session,
    a: &Value,
) -> Result<Value, String> {
    let p = &mut ss.project;
    let fps = p.fps;
    if !fps.is_finite() || fps <= 0. {
        return Err("invalid project fps".into());
    }
    let mut tracks = Vec::new();
    let mut seen = HashSet::new();
    if let Some(list) = a.get("track_ids") {
        for tid in list.as_array().ok_or("track_ids must be an array")? {
            let id = tid.as_str().ok_or("track_ids must be strings")?;
            let ti = p
                .tracks
                .iter()
                .position(|tr| tr.id == id)
                .ok_or_else(|| format!("no track '{id}'"))?;
            unlocked(p, ti)?;
            if seen.insert(ti) {
                tracks.push(ti);
            }
        }
    } else {
        tracks.extend((0..p.tracks.len()).filter(|&i| !p.tracks[i].locked));
    }
    if tracks.is_empty() {
        return Err("select at least one unlocked track".into());
    }
    let mut ranges = Vec::new();
    let max_frame = (p.duration() * fps).ceil() as u64;
    for pair in a
        .get("ranges")
        .and_then(Value::as_array)
        .filter(|a| (1..=4096).contains(&a.len()))
        .ok_or("expected 1..4096 frame ranges")?
    {
        let bounds = pair
            .as_array()
            .filter(|v| v.len() == 2)
            .ok_or("each range needs [first, end_exclusive]")?;
        let (Some(start), Some(end)) = (bounds[0].as_u64(), bounds[1].as_u64()) else {
            return Err("frame indices must be nonnegative integers".into());
        };
        if end <= start || end > max_frame {
            return Err(format!(
                "invalid range [{start},{end}) for {max_frame} frames"
            ));
        }
        ranges.push((start, end));
    }
    ranges.sort_unstable();
    let mut merged: Vec<(u64, u64)> = Vec::new();
    for (a, b) in ranges {
        if let Some(last) = merged.last_mut().filter(|x| x.1 >= a) {
            last.1 = last.1.max(b);
        } else {
            merged.push((a, b));
        }
    }
    let move_markers = match a.get("move_markers") {
        None => tracks.len() == p.tracks.len(),
        Some(v) => v.as_bool().ok_or("move_markers must be boolean")?,
    };
    for &(a, b) in merged.iter().rev() {
        crate::guard::check();
        let (start, end) = (a as f64 / fps, b as f64 / fps);
        lift(p, &tracks, start, end, true);
        if move_markers {
            let ripple = |t: f64| t - (t - start).clamp(0., end - start);
            p.markers.retain_mut(|m| {
                if m.duration == 0. && m.time >= start && m.time < end {
                    return false;
                }
                let new = ripple(m.time);
                if m.duration > 0. {
                    m.duration = (ripple(m.time + m.duration) - new).max(0.);
                    if m.duration < EPS {
                        return false;
                    }
                }
                m.time = new;
                true
            });
        }
    }
    Ok(
        json!({"ranges":merged,"removed_frames":merged.iter().map(|(a,b)|b-a).sum::<u64>(),"tracks":tracks.len(),"markers_moved":move_markers}),
    )
}
