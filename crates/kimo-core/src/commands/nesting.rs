//! Structural group edits. They must not silently change channel-strip
//! processing, lose live bindings, duplicate track IDs, or flatten a retime.
use super::{json, str_arg, Session, Value};
use crate::model::{clip_refs, effective_mute, Clip, Project, Source};
use std::{collections::HashSet, sync::Arc};

fn active_strip(p: &Project, id: &str) -> bool {
    p.surround_mix.as_ref().is_some_and(|g|g.routed_track(id)) || p.track_mix
        .get(id)
        .is_some_and(|m| m.gain_db != 0. || m.pan != 0. || !m.effects.is_empty())
}

fn intersects(a: f64, b: f64, c: f64, d: f64) -> bool {
    a < d - 1e-9 && c < b - 1e-9
}

/// Preserve sound before the first image or after the last image. Evaluate
/// J/L geometry *before* subtracting the group's origin, so lead clipping
/// against project/source zero is the same as on the ungrouped timeline.
fn extent(c: &Clip, muted: bool) -> (f64, f64) {
    let (mut lo, mut hi) = (c.start, c.start + c.duration);
    if !muted
        && !c.audio.mute
        && matches!(c.source, Source::Media { .. } | Source::Precomp { .. })
        && (c.audio.lead != 0. || c.audio.tail != 0.)
    {
        let (v, _) = crate::audio::audio_view(c);
        lo = lo.min(v.start);
        hi = hi.max(v.start + v.duration);
    }
    (lo, hi)
}

/// Track order and the position *within* a track are paint order, even if
/// two clips start at the same time. Refuse to move a layer through an
/// untouched overlapping foreground or isolate a live external backdrop.
fn check_order(
    p: &Project,
    c: &Clip,
    ignore: &HashSet<&str>,
    from: (usize, usize),
    to: (usize, usize),
    start: f64,
) -> Result<(), String> {
    let backdrop = matches!(c.source, Source::Adjustment)
        || c.blend != "normal"
        || c.transition_in.is_some()
        || c.effects
            .iter()
            .any(|e| crate::effects2::needs_backdrop(&e.kind) || crate::effects2::is_post(&e.kind));
    for (i, t) in p.tracks.iter().enumerate() {
        if !backdrop && (i < from.0.min(to.0) || i > from.0.max(to.0)) {
            continue;
        }
        for (j, other) in t.clips.iter().enumerate() {
            if ignore.contains(other.id.as_str())
                || !intersects(
                    start,
                    start + c.duration,
                    other.start,
                    other.start + other.duration,
                )
            {
                continue;
            }
            let rank = (i, j);
            if (from > rank) != (to > rank) {
                return Err(format!(
                    "group edit would change paint order between '{}' and '{}'",
                    c.id, other.id
                ));
            }
            if backdrop && (from > rank || to > rank) {
                return Err(format!(
                    "group edit would change the backdrop used by '{}'",
                    c.id
                ));
            }
        }
    }
    Ok(())
}

fn check_bindings(p: &Project, sel: &HashSet<&str>) -> Result<(), String> {
    for c in p.tracks.iter().flat_map(|t| t.clips.iter()) {
        let inner = sel.contains(c.id.as_str());
        if clip_refs(c)
            .into_iter()
            .map(|(_, id)| id)
            .chain(c.parent.iter().cloned())
            // The keyer's clean plate and flare's depth occluder are
            // render-alone dependencies, unlike mask_layer/garbage_mask
            // which refer to masks on the same clip, not other clips.
            .chain(
                c.effects
                    .iter()
                    .filter_map(|e| match e.kind.as_str() {
                        "keyer" => e.strings.get("ref_clip"),
                        "lens_flare" => e.strings.get("occluder"),
                        _ => None,
                    })
                    .cloned(),
            )
            .any(|id| inner != sel.contains(id.as_str()))
        {
            return Err(format!(
                "group edit would break a cross-boundary clip reference on '{}'",
                c.id
            ));
        }
    }
    if p.links
        .iter()
        .any(|l| sel.contains(l.clip_id.as_str()) || sel.contains(l.driver_clip_id.as_str()))
        || !p.expr_scripts.is_empty()
        || p.occluders
            .iter()
            .any(|(k, s)| sel.contains(k.as_str()) || sel.contains(s.src.as_str()))
        || p.editorial
            .captions
            .values()
            .any(|g| g.clips.iter().any(|id| sel.contains(id.as_str())))
    {
        return Err(
            "group edit cannot preserve the current live expression, track, or caption binding"
                .into(),
        );
    }
    Ok(())
}

pub(super) fn group(ss: &mut Session, a: &Value) -> Result<Value, String> {
    let v = a["clip_ids"].as_array().ok_or("missing clip_ids")?;
    let ids = v
        .iter()
        .map(|i| i.as_str().ok_or("clip_ids must be strings"))
        .collect::<Result<HashSet<_>, _>>()?;
    if ids.is_empty() || ids.len() != v.len() {
        return Err("clip_ids must be nonempty and unique".into());
    }
    let p = &ss.project;
    check_bindings(p, &ids)?;
    let mut found = 0usize;
    let mut top = 0usize;
    let mut lo = f64::INFINITY;
    let mut hi = f64::NEG_INFINITY;
    for (i, t) in p.tracks.iter().enumerate() {
        let mute = effective_mute(&p.tracks, t);
        for c in t.clips.iter().filter(|c| ids.contains(c.id.as_str())) {
            if t.locked
                || active_strip(p, &t.id)
                || p.editorial.multicams.values().any(|m| m.track_id == t.id)
            {
                return Err(format!("track '{}' is locked, mixed, or multicamera-managed; grouping would change its routing",t.id));
            }
            if !c.start.is_finite()
                || !c.duration.is_finite()
                || c.duration <= 0.
                || !(c.start + c.duration).is_finite()
            {
                return Err(format!("invalid source interval on {}", c.id));
            }
            found += 1;
            top = i;
            let (a, b) = extent(c, mute);
            lo = lo.min(a);
            hi = hi.max(b);
        }
    }
    if found != ids.len() {
        return Err("no such clip or ambiguous clip id in group selection".into());
    }
    let dest = if let Some(id) = a.get("track_id") {
        let id = id.as_str().ok_or("track_id must be a string")?;
        p.tracks
            .iter()
            .position(|t| t.id == id)
            .ok_or("no such track")?
    } else {
        top
    };
    let target = &p.tracks[dest];
    if target.locked
        || active_strip(p, &target.id)
        || p.editorial
            .multicams
            .values()
            .any(|m| m.track_id == target.id)
    {
        return Err(format!(
            "destination track '{}' is locked, mixed, or multicamera-managed",
            target.id
        ));
    }
    let muted = p
        .tracks
        .iter()
        .map(|t| effective_mute(&p.tracks, t))
        .collect::<Vec<_>>();
    if muted[dest]
        && p.tracks
            .iter()
            .enumerate()
            .any(|(i, t)| !muted[i] && t.clips.iter().any(|c| ids.contains(c.id.as_str())))
    {
        return Err(
            "group destination is muted or excluded by solo; audible source would be lost".into(),
        );
    }
    // On each source track leave unrelated overlapping edit layers intact.
    // Without a stored layer-order edit, interleaving a grouped selection with
    // untouched material is not a reversible extraction.
    for t in p
        .tracks
        .iter()
        .filter(|t| t.clips.iter().any(|c| ids.contains(c.id.as_str())))
    {
        if t.clips.iter().any(|c| {
            !ids.contains(c.id.as_str()) && intersects(lo, hi, c.start, c.start + c.duration)
        }) {
            return Err(format!(
                "group selection intersects an unselected layer on track '{}'",
                t.id
            ));
        }
    }
    for (i, t) in p.tracks.iter().enumerate() {
        for (j, c) in t
            .clips
            .iter()
            .enumerate()
            .filter(|(_, c)| ids.contains(c.id.as_str()))
        {
            check_order(p, c, &ids, (i, j), (dest, usize::MAX), c.start)?;
        }
    }
    let mut g = crate::ext::svg_tools::new_clip(ss, Source::Adjustment, lo, hi - lo);
    let mut tracks = vec![];
    for (i, t) in ss.project.tracks.iter_mut().enumerate() {
        let mut anchors = std::collections::BTreeMap::new();
        let mut next = None;
        for c in t.clips.iter().rev() {
            if ids.contains(c.id.as_str()) {
                if let Some(s) = next {
                    anchors.insert(c.id.clone(), String::from(s));
                }
            } else {
                next = Some(c.id.as_str());
            }
        }
        let mut inner = t.clone();
        inner.clips.clear();
        t.clips.retain(|c| {
            if !ids.contains(c.id.as_str()) {
                return true;
            }
            let mut moved = (**c).clone();
            moved.start -= lo;
            inner.clips.push(Arc::new(moved));
            false
        });
        if !inner.clips.is_empty() {
            inner.id = format!("nest:{}:{i}", g.id);
            ss.project.editorial.group_origins.insert(
                inner.id.clone(),
                crate::editorial::GroupOrigin {
                    track_id: t.id.clone(),
                    before: anchors,
                },
            );
            inner.solo = false;
            inner.muted = muted[i];
            tracks.push(inner);
        }
    }
    g.source = Source::Precomp { tracks, sequence_id: None, overrides: Default::default() };
    let result = json!({"clip_id":g.id,"start":g.start,"duration":g.duration});
    ss.project.tracks[dest].clips.push(Arc::new(g));
    Ok(result)
}

fn check_instance(g: &Clip, extent: f64) -> Result<(), String> {
    let identity =
        serde_json::to_value(crate::model::default_props()).map_err(|e| e.to_string())?;
    let props = serde_json::to_value(&g.props).map_err(|e| e.to_string())?;
    let audio = serde_json::to_value(&g.audio).map_err(|e| e.to_string())?;
    let plain = serde_json::to_value(crate::model::Audio::default()).map_err(|e| e.to_string())?;
    if g.in_point != 0.
        || g.speed != 1.
        || g.retimed()
        || !g.speed_blend.is_off()
        || !matches!(g.time_mode, crate::model::TimeMode::Normal)
        || (g.duration - extent).abs() > 1e-9
        || props != identity
        || audio != plain
        || g.grade_graph.is_some()
        || !g.effects.is_empty()
        || g.blend != "normal"
        || g.mask.is_some()
        || g.corners.is_some()
        || g.echo.is_some()
        || g.motion_blur != 0.
        || g.motion_path.is_some()
        || g.posterize_fps != 0.
        || g.parent.is_some()
        || g.transition_in.is_some()
    {
        return Err(format!("nested composition {} has a trim, retime, mix, or appearance override; ungroup would discard it",g.id));
    }
    Ok(())
}

pub(super) fn ungroup(ss: &mut Session, a: &Value) -> Result<Value, String> {
    let id = str_arg(a, "clip_id")?;
    let p = &ss.project;
    let (ti, ci) = p
        .tracks
        .iter()
        .enumerate()
        .find_map(|(i, t)| t.clips.iter().position(|c| c.id == id).map(|j| (i, j)))
        .ok_or("not a group clip")?;
    let g = &p.tracks[ti].clips[ci];
    if crate::sequence::link(g).is_some(){return Err("linked source instance: detach_sequence_instance before ungrouping".into());}
    let Source::Precomp { tracks, .. } = &g.source else {
        return Err("not a group clip".into());
    };
    let extent = tracks
        .iter()
        .map(|t| {
            t.clips
                .iter()
                .map(|c| extent(c, effective_mute(tracks, t)).1)
                .fold(0., f64::max)
        })
        .fold(0., f64::max);
    check_instance(g, extent)?;
    check_bindings(p, &HashSet::from([id]))?;
    if active_strip(p, &p.tracks[ti].id)
        || p.tracks[ti].locked
        || p.grade_scopes.clip_bindings.contains_key(id)
        || p.grade_scopes
            .groups
            .iter()
            .any(|g| g.clips.iter().any(|i| i == id))
    {
        return Err(
            "group has a locked track, active mixer strip, or shared grade; ungroup would alter it"
                .into(),
        );
    }
    let parent_muted = effective_mute(&p.tracks, &p.tracks[ti]);
    let ignored = HashSet::from([id]);
    let mut rest = Vec::new();
    fn collect<'a>(c: &'a Clip, seen: &mut HashSet<&'a str>) {
        seen.insert(c.id.as_str());
        if let Source::Precomp { tracks, .. } = &c.source {
            for x in tracks.iter().flat_map(|t| &t.clips) {
                collect(x, seen);
            }
        }
    }
    let mut seen = HashSet::new();
    for c in p
        .tracks
        .iter()
        .flat_map(|t| &t.clips)
        .filter(|c| c.id != id)
    {
        collect(c, &mut seen);
    }
    let mut targets = HashSet::new();
    let mut n = 0;
    for inner in tracks {
        if active_strip(p, &inner.id) {
            return Err(format!(
                "nested track '{}' has an active mixer strip; render the group before ungrouping",
                inner.id
            ));
        }
        let info = p.editorial.group_origins.get(&inner.id);
        let origin = info.map(|i| i.track_id.as_str()).unwrap_or(&inner.id);
        if !targets.insert(origin) {
            return Err(format!(
                "ambiguous nested restore: multiple inner tracks lead to '{origin}'"
            ));
        }
        let dest = p.tracks.iter().position(|t| t.id == origin);
        let inner_muted = parent_muted || effective_mute(tracks, inner);
        if let Some(i) = dest {
            let t = &p.tracks[i];
            if t.locked
                || active_strip(p, &t.id)
                || effective_mute(&p.tracks, t) != inner_muted
                || p.editorial.multicams.values().any(|m| m.track_id == t.id)
            {
                return Err(format!("cannot restore nested track '{}' without changing its mute, lock or strip state",t.id));
            }
        } else if p.tracks.iter().any(|t| t.solo) && !inner_muted {
            return Err("restored track would be muted by outer solo".into());
        }
        let mut restored = inner.clone();
        restored.id = origin.to_string();
        restored.solo = false;
        restored.muted = inner_muted;
        for (src, c) in inner.clips.iter().zip(&mut restored.clips) {
            if !seen.insert(src.id.as_str()) {
                return Err(format!("ungroup would duplicate clip id '{}'", c.id));
            }
            let c = Arc::make_mut(c);
            c.start += g.start;
            check_order(
                p,
                c,
                &ignored,
                (ti, ci),
                (dest.unwrap_or(p.tracks.len()), usize::MAX),
                c.start,
            )?;
            n += 1;
            if let Some(i) = dest {
                if p.tracks[i].clips.iter().any(|x| {
                    x.id != id
                        && intersects(x.start, x.start + x.duration, c.start, c.start + c.duration)
                }) {
                    return Err(format!(
                        "restoring '{}' would overlap an existing layer on its source track",
                        c.id
                    ));
                }
            }
        }
        let before = info.map(|i| i.before.clone()).unwrap_or_default();
        if let Some(lost) = before.values().find(|next| {
            !dest.is_some_and(|d| p.tracks[d].clips.iter().any(|c| c.id == next.as_str()))
        }) {
            return Err(format!("original layer anchor '{lost}' is missing on track '{origin}'; cannot preserve draw order"));
        }
        rest.push((dest, restored, before));
    }
    ss.project.tracks[ti].clips.remove(ci);
    for (dest, t, before) in rest {
        if let Some(i) = dest {
            let dst = &mut ss.project.tracks[i].clips;
            let mut anchored = std::collections::HashMap::<String, Vec<Arc<Clip>>>::new();
            let mut trailing = vec![];
            for c in t.clips {
                if let Some(n) = before.get(&c.id) {
                    anchored.entry(n.clone()).or_default().push(c)
                } else {
                    trailing.push(c)
                }
            }
            let mut merged = Vec::with_capacity(dst.len() + trailing.len());
            for sibling in dst.drain(..) {
                if let Some(cs) = anchored.remove(&sibling.id) {
                    merged.extend(cs)
                }
                merged.push(sibling);
            }
            merged.extend(trailing);
            *dst = merged;
        } else {
            ss.project.tracks.push(t);
        }
    }
    ss.project.prune_group_origins();
    Ok(json!({"ungrouped":n}))
}
