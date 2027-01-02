//! Exact-frame mixed-track range extraction, with opt-in cut-through boundaries. Reuse the
//! persistent A/V member clock; no parallel time model or implicit sync scope.
use super::*;
mod canonical;
mod partial;
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};

const MAX_TRACKS: usize = 64;
const MAX_CHANGES: usize = 8192;
const MAX_LAYERS: usize = 32768;
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
enum MarkerMode {
    Preserve,
    Ripple,
}
#[derive(Clone, Debug, Serialize)]
struct Request {
    start_frame: i64,
    end_frame: i64,
    track_ids: BTreeSet<String>,
    marker_mode: MarkerMode,
    // Omit the default in the old plan-state digest (whole-mode request and
    // receipt semantics remain exactly the same as before).
    #[serde(skip_serializing_if = "is_false")]
    split_boundaries: bool,
    // Present only for the opt-in live managed reel profile; none retains
    // old request hashing, schemas and exact legacy behavior.
    #[serde(skip_serializing_if = "Option::is_none")]
    managed_multicam_overlap_track_ids: Option<BTreeSet<String>>,
}
fn is_false(v: &bool) -> bool {
    !*v
}
fn request(p: &Project, a: &Value) -> Result<Request, String> {
    let start_frame = a["start_frame"]
        .as_i64()
        .filter(|x| *x >= 0)
        .ok_or("start_frame must be a nonnegative integer")?;
    let end_frame = a["end_frame"]
        .as_i64()
        .filter(|x| *x > start_frame)
        .ok_or("end_frame must exceed start_frame (end exclusive)")?;
    let tracks = a["track_ids"]
        .as_array()
        .filter(|v| !v.is_empty() && v.len() <= MAX_TRACKS)
        .ok_or("explicitly select 1..64 sync-scope track IDs")?;
    let mut track_ids = BTreeSet::new();
    for item in tracks {
        let id = item
            .as_str()
            .filter(|x| !x.is_empty())
            .ok_or("track_ids must be nonempty strings")?;
        if !p.tracks.iter().any(|t| t.id == id) {
            return Err(format!("no track '{id}'"));
        }
        if !track_ids.insert(id.to_owned()) {
            return Err(format!("duplicate selected track '{id}'"));
        }
    }
    let marker_mode = match a["marker_mode"].as_str() {
        Some("preserve") => MarkerMode::Preserve,
        Some("ripple") => MarkerMode::Ripple,
        _ => return Err("explicitly choose marker_mode preserve or ripple".into()),
    };
    let split_boundaries = match a.get("boundary_mode") {
        None => false,
        Some(v) if v.as_str() == Some("whole") => false,
        Some(v) if v.as_str() == Some("split") => true,
        _ => return Err("boundary_mode must be whole (default) or split".into()),
    };
    let managed_multicam_overlap_track_ids =
        if let Some(value) = a.get("managed_multicam_overlap_track_ids") {
            if !split_boundaries {
                return Err("live managed multicam extract requires boundary_mode split".into());
            }
            let rows = value
                .as_array()
                .filter(|v| v.len() <= MAX_TRACKS)
                .ok_or("managed multicam overlap track IDs must be an explicit bounded array")?;
            let mut ids = BTreeSet::new();
            for row in rows {
                let id = row
                    .as_str()
                    .filter(|v| !v.is_empty())
                    .ok_or("invalid managed multicam overlap track ID")?;
                if !ids.insert(id.to_owned())
                    || !p.tracks.iter().any(|t| t.id == id)
                    || p.editorial.multicams.values().any(|m| m.track_id == id)
                {
                    return Err(
                        "managed multicam overlap review needs unique existing ordinary track IDs"
                            .into(),
                    );
                }
            }
            Some(ids)
        } else {
            None
        };
    Ok(Request {
        start_frame,
        end_frame,
        track_ids,
        marker_mode,
        split_boundaries,
        managed_multicam_overlap_track_ids,
    })
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Class {
    Before,
    Remove,
    Shift,
}
fn class(a: i64, b: i64, l: i64, r: i64) -> Result<Class, String> {
    if b <= a {
        return Err("nonpositive material interval".into());
    }
    if b <= l {
        Ok(Class::Before)
    } else if a >= r {
        Ok(Class::Shift)
    } else if a >= l && b <= r {
        Ok(Class::Remove)
    } else {
        Err(
            "range boundary crosses material; split or trim it before whole-range extraction"
                .into(),
        )
    }
}
#[derive(Clone)]
struct Move {
    start: f64,
    duration: Option<f64>,
    source_in: Option<f64>,
}
#[derive(Default)]
struct Changes {
    moved: BTreeMap<String, Move>,
    removed: BTreeSet<String>,
    rows: Vec<Value>,
    removed_groups: Vec<String>,
    moved_groups: Vec<String>,
    markers: Vec<Value>,
    caption_memberships_removed: Vec<Value>,
    grade_bindings_removed: Vec<Value>,
    group_origins_removed: Vec<String>,
    // Extra right remainders sit immediately after their original left slot;
    // the original still exists when the dependency auditor runs.
    extra: BTreeMap<String, std::sync::Arc<Clip>>,
    split_rows: Vec<Value>,
    modified_groups: Vec<String>,
    created_groups: Vec<String>,
    verified_extents: BTreeMap<source_patch::ProofKey, i64>,
    verified_assets: BTreeSet<String>,
    managed: multicam_extract::ResultParts,
}
impl Changes {
    fn push(&mut self, id: &str, movement: Option<Move>, row: Value) -> Result<(), String> {
        if self.rows.len() + self.extra.len() >= MAX_CHANGES {
            return Err("range extract exceeds bounded affected clip count".into());
        }
        if self.removed.contains(id) || self.moved.contains_key(id) {
            return Err("duplicate affected clip identity".into());
        }
        self.rows.push(row);
        if let Some(m) = movement {
            self.moved.insert(id.to_owned(), m);
        } else {
            self.removed.insert(id.to_owned());
        }
        Ok(())
    }
    fn affected(&self, id: &str) -> bool {
        self.removed.contains(id) || self.moved.contains_key(id)
    }
    fn changed(&self) -> bool {
        !self.rows.is_empty() || !self.markers.is_empty() || !self.managed.rows.is_empty()
    }
    fn report(&self) -> Value {
        json!({"clips":self.rows,"removed_group_ids":self.removed_groups,"moved_group_ids":self.moved_groups,"markers":self.markers,"removed_clips":self.removed.len(),"moved_clips":self.moved.len(),"marker_changes":self.markers.len(),"caption_memberships_removed":self.caption_memberships_removed,"grade_bindings_removed":self.grade_bindings_removed,"group_origins_removed":self.group_origins_removed})
    }
    fn split_report(&self) -> Value {
        let mut out = self.report();
        out["retained_boundary_pieces"] = json!(self.split_rows);
        out["modified_group_ids"] = json!(self.modified_groups);
        out["created_group_ids"] = json!(self.created_groups);
        out["created_clips"] = json!(self.extra.len());
        out["verified_asset_ids"] = json!(self.verified_assets);
        out
    }
}
pub(super) fn picture_or_audio(p: &Project, c: &Clip) -> Result<bool, String> {
    let explicit = c.props.get("audio_only");
    if explicit.is_some_and(|v| !v.keys.is_empty() || !v.expr.is_empty()) {
        return Err(format!(
            "clip '{}' has an animated audio-only role; conform explicitly",
            c.id
        ));
    }
    let audio_only = explicit.is_some_and(|v| v.base >= 0.5);
    if let Source::Media { asset } = &c.source {
        let a = p
            .assets
            .get(asset)
            .ok_or_else(|| format!("missing media '{asset}'"))?;
        if audio_only {
            Ok(false)
        } else if a.width > 0 && a.height > 0 {
            Ok(true)
        } else if a.width == 0 && a.height == 0 && a.fps == 0. {
            Ok(false)
        } else {
            Err(format!(
                "clip '{}' has ambiguous media stream geometry; declare its audio-only role explicitly",
                c.id
            ))
        }
    } else if audio_only {
        Err(format!(
            "clip '{}' has an unsupported non-media audio-only role",
            c.id
        ))
    } else {
        Ok(true)
    }
}
fn may_sound(p: &Project, c: &Clip) -> bool {
    if c.audio.mute || (c.time_remap.is_none() && matches!(c.time_mode, TimeMode::Freeze { .. })) {
        return false;
    }
    match &c.source {
        Source::Media { asset } => p
            .assets
            .get(asset)
            .is_none_or(|a| !crate::render::is_still_path(&a.path) && !a.path.ends_with(".kimopx")),
        Source::Precomp { .. } => true,
        _ => false,
    }
}
fn known_source(c: &Clip) -> Result<bool, String> {
    fn walk(c: &Clip, depth: usize, budget: &mut usize) -> Result<bool, String> {
        if depth > 32 || *budget == 0 {
            return Err("range extract source nesting exceeds bound".into());
        }
        *budget -= 1;
        crate::guard::check();
        match &c.source {
            Source::Media { .. }
            | Source::Solid { .. }
            | Source::Gradient { .. }
            | Source::Text { .. }
            | Source::Shape { .. } => Ok(true),
            Source::Adjustment if depth > 0 => Ok(true), // local backdrop travels with its complete group
            Source::Precomp { tracks, .. } => {
                for inner in tracks.iter().flat_map(|t| &t.clips) {
                    if !walk(inner, depth + 1, budget)? {
                        return Ok(false);
                    }
                }
                Ok(true)
            }
            _ => Ok(false),
        }
    }
    let mut budget = MAX_LAYERS;
    walk(c, 0, &mut budget)
}
pub(super) fn project_last_frame(p: &Project, k: Clock) -> Result<i64, String> {
    let dur = p.duration();
    let raw = dur * k.hz as f64 / k.frame as f64;
    if !raw.is_finite() || raw < 0. || raw >= i64::MAX as f64 {
        return Err("timeline duration outside exact frame address range".into());
    }
    // Only remove arithmetic roundoff at an integer frame, not subframes.
    let n = if (raw - raw.round()).abs()
        <= (16. * f64::EPSILON * raw.abs().max(1.)).clamp(1e-10, 1e-5)
    {
        raw.round()
    } else {
        raw.ceil()
    };
    Ok(n as i64)
}
fn member_row(m: &Member, next: Option<&Member>, k: Clock, gid: &str) -> Value {
    json!({"clip_id":m.clip_id,"track_id":m.track_id,"group_id":gid,"action":if next.is_some(){"shift"}else{"remove"},"picture":m.picture,"old_start_tick":m.start,"old_end_tick":m.end,"source_in_tick":m.source_in,"new_start_tick":next.map(|x|x.start),"new_end_tick":next.map(|x|x.end),"old_start_sample":(!m.picture).then(||k.nearest_sample(m.start)),"new_start_sample":next.filter(|_| !m.picture).map(|x|k.nearest_sample(x.start))})
}
fn groups(
    p: &Project,
    r: &Request,
    k: Clock,
    lo: i64,
    hi: i64,
    candidate: &mut Project,
    changes: &mut Changes,
) -> Result<(), String> {
    let by = index(p)?;
    for (id, g) in &p.editorial.av_links {
        crate::guard::check();
        let selected: Vec<_> = g
            .members
            .iter()
            .filter(|m| r.track_ids.contains(&m.track_id))
            .collect();
        if selected.is_empty() {
            continue;
        }
        let mut touched = false;
        for m in &selected {
            if r.split_boundaries {
                let (_, b, l, _) = partial::member_range(m, k, lo, hi);
                touched |= b > l;
            } else {
                let c = class(m.start, m.end, lo, hi)
                    .map_err(|e| format!("linked group '{id}', member '{}': {e}", m.clip_id))?;
                touched |= c != Class::Before;
            }
        }
        if !touched {
            continue;
        }
        if selected.len() != g.members.len() {
            return Err(format!(
                "linked group '{id}' crosses the explicit sync track scope; select every member track"
            ));
        }
        if g.clock(p)? != k {
            return Err("linked group clock mismatch".into());
        }
        if r.split_boundaries {
            for m in &g.members {
                changes.verified_assets.insert(m.asset_id.clone());
            }
            if g.members
                .iter()
                .any(|m| partial::member_crosses(m, k, lo, hi))
            {
                partial::linked(p, id, g, &by, k, lo, hi, candidate, changes)?;
                continue;
            }
        }
        let action = class(g.picture().start, g.picture().end, lo, hi)?;
        if action == Class::Before
            || g.members.iter().any(|m| {
                let (a, b, l, r) = if r.split_boundaries {
                    partial::member_range(m, k, lo, hi)
                } else {
                    (m.start, m.end, lo, hi)
                };
                class(a, b, l, r) != Ok(action)
            })
        {
            return Err(format!(
                "linked group '{id}' has interleaved sound handles across the range; split or align the whole group first"
            ));
        }
        match action {
            Class::Remove => {
                for m in &g.members {
                    lock_and_check(p, &by, m, k)?;
                    changes.push(&m.clip_id, None, member_row(m, None, k, id))?;
                }
                candidate.editorial.av_links.remove(id);
                changes.removed_groups.push(id.clone());
            }
            Class::Shift => {
                let mut moved = g.clone();
                let picture_shift = k.nearest_sample(Clock::add(g.picture().start, lo - hi)?)
                    - k.nearest_sample(g.picture().start);
                for (old, m) in g.members.iter().zip(&mut moved.members) {
                    m.change("move", lo - hi, k)?;
                    if !m.picture {
                        // Whole-material extraction promises the retained
                        // sound unchanged. Projecting a fractional NTSC
                        // displacement onto absolute sample edges must not
                        // add/drop a sample or alter its actual picture sync.
                        let old_count = k.nearest_sample(old.end) - k.nearest_sample(old.start);
                        let new_count = k.nearest_sample(m.end) - k.nearest_sample(m.start);
                        if old_count != new_count {
                            return Err(format!(
                                "range extract would change projected sound sample count for linked member '{}'; choose a sample-integral range or explicitly align sound",
                                m.clip_id
                            ));
                        }
                        if k.nearest_sample(m.start) - k.nearest_sample(old.start) != picture_shift
                        {
                            return Err(format!(
                                "range extract would change projected sound synchronization for linked member '{}'; choose a sample-integral range or explicitly align sound",
                                m.clip_id
                            ));
                        }
                    }
                    lock_and_check(p, &by, m, k)?;
                    let (start, duration, source_in) = m.projected(k)?;
                    changes.push(
                        &old.clip_id,
                        Some(Move {
                            start,
                            duration: Some(duration),
                            source_in: Some(source_in),
                        }),
                        member_row(old, Some(m), k, id),
                    )?;
                }
                candidate.editorial.av_links.insert(id.clone(), moved);
                changes.moved_groups.push(id.clone());
            }
            Class::Before => unreachable!(),
        }
    }
    Ok(())
}
fn ordinary(
    p: &Project,
    r: &Request,
    k: Clock,
    lo: i64,
    hi: i64,
    candidate: &mut Project,
    changes: &mut Changes,
) -> Result<(), String> {
    let linked = ids_value(&p.editorial.av_links);
    for t in p.tracks.iter().filter(|t| r.track_ids.contains(&t.id)) {
        if r.managed_multicam_overlap_track_ids.is_some()
            && p.editorial.multicams.values().any(|m| m.track_id == t.id)
        {
            // Live owner clips are handled together with their hidden
            // recipes by the managed branch; never edit them twice.
            continue;
        }
        for c in &t.clips {
            crate::guard::check();
            if linked.contains(c.id.as_str()) {
                continue;
            }
            // Far earlier untouched off-grid material is not in the edit.
            // A clip at the boundary is admitted with the same exact ULP
            // allowance as the persistent linked clock.
            let end = c.start + c.duration;
            let actual_sound = occupancy::audio(p, c, false)?;
            let earlier_sound = actual_sound.is_none_or(|(_, end)| end <= k.nearest_sample(lo));
            if c.audio.lead != 0. || c.audio.tail != 0. {
                // The picture can end before the range while its L-cut
                // sound still crosses it. Inspect the effective audio view
                // before the early unaffected-picture shortcut.
                let (audio, _) = crate::audio::audio_view(c);
                if end <= k.seconds(lo)
                    && audio.start + audio.duration <= k.seconds(lo)
                    && earlier_sound
                {
                    continue;
                }
                return Err(format!(
                    "unlinked clip '{}' has split audio edges touching the extract scope; link/align or print its sound first",
                    c.id
                ));
            }
            if end <= k.seconds(lo) {
                // A nested exact half-open audio view can ceil to a sample
                // past the rounded NTSC cut even if nominal picture ends
                // earlier. Retaining it would let shifted sound double-mix.
                if !earlier_sound {
                    return Err(format!(
                        "unlinked clip '{}' has an earlier audible sample extent crossing the range boundary; align or print that sound first",
                        c.id
                    ));
                }
                continue;
            }
            let picture = picture_or_audio(p, c)?;
            let step = if picture { k.frame } else { k.sample };
            let a = k
                .admit(c.start, step)
                .map_err(|e| format!("ordinary clip '{}' start: {e}", c.id))?;
            let b = k
                .admit(end, step)
                .map_err(|e| format!("ordinary clip '{}' end: {e}", c.id))?;
            // Opt-in cutting uses the actual native half-open sample bounds
            // on ordinary sound, not ideal fractional picture ticks.
            let (cut_lo, cut_hi) = if r.split_boundaries && !picture {
                (
                    k.nearest_sample(lo) * k.sample,
                    k.nearest_sample(hi) * k.sample,
                )
            } else {
                (lo, hi)
            };
            if r.split_boundaries && partial::crosses(a, b, cut_lo, cut_hi) {
                partial::ordinary(
                    p, t, c, picture, k, a, b, cut_lo, cut_hi, candidate, changes,
                )?;
                continue;
            }
            let op = class(a, b, cut_lo, cut_hi)
                .map_err(|e| format!("ordinary clip '{}': {e}", c.id))?;
            // A nominal whole picture/sound window must also be whole
            // on the actual native PCM lattice. In particular flat audio
            // floors its start but nested audio ceils its exclusive end.
            if let Some((a, b)) = actual_sound {
                let sound_class = class(a, b, k.nearest_sample(lo), k.nearest_sample(hi))
                    .map_err(|e| format!("ordinary clip '{}' audible samples: {e}", c.id))?;
                if sound_class != op {
                    return Err(format!(
                        "ordinary clip '{}' nominal geometry and audible sample extent disagree at the range boundary; align or print that sound first",
                        c.id
                    ));
                }
            }
            if op == Class::Before {
                continue;
            }
            if r.split_boundaries {
                if let Source::Media { asset } = &c.source {
                    changes.verified_assets.insert(asset.clone());
                } else if !matches!(
                    &c.source,
                    Source::Solid { .. } | Source::Gradient { .. } | Source::Shape { .. }
                ) {
                    return Err(format!(
                        "split extract cannot verify source identity for '{}' in its affected scope; print native media first",
                        c.id
                    ));
                }
            }
            if !known_source(c)? {
                return Err(format!(
                    "clip '{}' has unsupported source/backdrop semantics for whole-range extract; print a local plate first",
                    c.id
                ));
            }
            if op == Class::Shift && (!picture || may_sound(p, c)) && (hi - lo) % k.sample != 0 {
                return Err(format!(
                    "unlinked sound on '{}' requires an integral 48 kHz sample displacement; link sound or choose a sample-aligned frame range",
                    c.id
                ));
            }
            // Verify source origin for an ordinary audio-only clip is on the
            // native sample lattice; picture content is unchanged and its
            // own source-in may be a legitimate fractional picture trim.
            if !picture {
                k.admit(c.in_point, k.sample)
                    .map_err(|e| format!("unlinked audio '{}' source in: {e}", c.id))?;
            }
            let new = if op == Class::Shift {
                Some(Clock::add(a, lo - hi)?)
            } else {
                None
            };
            let next_end = if op == Class::Shift {
                Some(Clock::add(b, lo - hi)?)
            } else {
                None
            };
            changes.push(&c.id,new.map(|tick|Move{start:k.seconds(tick),duration:None,source_in:None}),
                json!({"clip_id":c.id,"track_id":t.id,"group_id":Value::Null,"action":if op==Class::Shift{"shift"}else{"remove"},"picture":picture,"old_start_tick":a,"old_end_tick":b,"new_start_tick":new,"new_end_tick":next_end,"old_start_sample":(!picture).then(||k.nearest_sample(a)),"new_start_sample":new.filter(|_|!picture).map(|x|k.nearest_sample(x))}))?;
        }
    }
    Ok(())
}

fn live_layers<'a>(
    tracks: &'a [crate::model::Track],
    root: Option<&'a str>,
    all: &mut BTreeMap<&'a str, (&'a Clip, &'a str)>,
    depth: usize,
) -> Result<(), String> {
    if depth > 32 {
        return Err("range extract live nesting exceeds depth limit".into());
    }
    for c in tracks.iter().flat_map(|t| &t.clips) {
        let owner = root.unwrap_or(c.id.as_str());
        if all.len() >= MAX_LAYERS {
            return Err("range extract exceeds bounded live layer count".into());
        }
        if all.insert(&c.id, (c, owner)).is_some() {
            return Err("range extract requires unambiguous live clip identity; detach ambiguous embedded instances first".into());
        }
        if let Source::Precomp { tracks, .. } = &c.source {
            live_layers(tracks, Some(owner), all, depth + 1)?;
        }
    }
    Ok(())
}
fn bindings(
    p: &Project,
    changes: &mut Changes,
    candidate: &mut Project,
) -> Result<Vec<String>, String> {
    if changes.rows.is_empty() {
        return Ok(vec![]);
    }
    let mut all = BTreeMap::new();
    live_layers(&p.tracks, None, &mut all, 0)?;
    let affected = all
        .iter()
        .filter(|(_, (_, owner))| changes.affected(owner))
        .map(|(id, (_, owner))| (*id, *owner))
        .collect::<BTreeMap<_, _>>();
    let removed = affected
        .iter()
        .filter(|(_, owner)| changes.removed.contains(**owner))
        .map(|(id, _)| (*id).to_owned())
        .collect::<Vec<_>>();
    let removed_set = removed.iter().map(String::as_str).collect::<BTreeSet<_>>();
    let assets = affected
        .keys()
        .filter_map(|id| match &all[*id].0.source {
            Source::Media { asset } => Some(asset.as_str()),
            _ => None,
        })
        .collect::<BTreeSet<_>>();
    if !p.expr_scripts.is_empty() {
        return Err(
            "range extract cannot infer opaque project expression bindings; bake them first".into(),
        );
    }
    if !p.camera.is_empty() || p.comp3d.is_some() || !p.lights.is_empty() {
        return Err("range extract cannot implicitly retime global 3D camera/light clocks; print a local plate first".into());
    }
    for (id, (clip, _)) in &all {
        crate::guard::check();
        let who = affected.get(id);
        let mut refs = crate::model::clip_refs(clip)
            .into_iter()
            .map(|(_, id)| id)
            .collect::<Vec<_>>();
        refs.extend(clip.parent.iter().cloned());
        // Also refuse exact live-clip identities in less common effect/mask
        // and grade-node string slots, even if not a registered driver kind.
        for e in &clip.effects {
            refs.extend(
                e.strings
                    .values()
                    .filter(|x| all.contains_key(x.as_str()))
                    .cloned(),
            );
        }
        if let Some(mask) = &clip.mask {
            for l in &mask.layers {
                refs.extend(
                    l.strings
                        .values()
                        .filter(|x| all.contains_key(x.as_str()))
                        .cloned(),
                );
            }
        }
        if let Some(g) = &clip.grade_graph {
            for n in g.nodes.values() {
                if let Some(e) = &n.effect {
                    refs.extend(
                        e.strings
                            .values()
                            .filter(|x| all.contains_key(x.as_str()))
                            .cloned(),
                    );
                }
                if let Some(m) = &n.mask {
                    refs.extend(
                        m.strings
                            .values()
                            .filter(|x| all.contains_key(x.as_str()))
                            .cloned(),
                    );
                }
            }
        }
        for target in refs {
            let other = affected.get(target.as_str());
            if (who.is_some() || other.is_some()) && who != other {
                return Err(format!(
                    "range extract crosses live clip binding '{id}' -> '{target}'; bake or remove the binding first"
                ));
            }
        }
    }
    if p.editorial.multicams.values().any(|g| {
        g.generated_ids
            .values()
            .any(|id| affected.contains_key(id.as_str()))
    }) {
        return Err(
            "range extract touches managed multicam generated sound/picture; flatten first".into(),
        );
    }
    if p.links.iter().any(|l| {
        affected.contains_key(l.clip_id.as_str())
            || affected.contains_key(l.driver_clip_id.as_str())
    }) {
        return Err("range extract crosses live property links".into());
    }
    if p.occluders
        .iter()
        .any(|(id, o)| affected.contains_key(id.as_str()) || affected.contains_key(o.src.as_str()))
    {
        return Err("range extract crosses live occlusion bindings".into());
    }
    for g in p.grade_scopes.graphs.values() {
        for n in g.nodes.values() {
            let bound = n.effect.as_ref().is_some_and(|e| {
                e.strings
                    .values()
                    .any(|v| affected.contains_key(v.as_str()))
            }) || n.mask.as_ref().is_some_and(|m| {
                m.strings
                    .values()
                    .any(|v| affected.contains_key(v.as_str()))
            });
            if bound {
                return Err("range extract crosses shared grade source bindings".into());
            }
        }
    }
    if p.editorial.group_origins.values().any(|o| {
        o.before
            .values()
            .any(|id| removed_set.contains(id.as_str()))
    }) {
        return Err("range extract removes a saved ungroup-order anchor; ungroup first".into());
    }
    if p.editorial
        .cue_words
        .keys()
        .any(|id| affected.contains_key(id.as_str()))
        || p.editorial.captions.values().any(|g| {
            g.transcript_id.is_some() && g.clips.iter().any(|id| affected.contains_key(id.as_str()))
        })
        || p.editorial
            .transcripts
            .values()
            .flat_map(|t| &t.takes)
            .any(|t| {
                t.source
                    .clip_id
                    .as_deref()
                    .is_some_and(|id| affected.contains_key(id))
                    || t.source
                        .asset_id
                        .as_deref()
                        .is_some_and(|id| assets.contains(id))
            })
    {
        return Err("range extract crosses a transcript-derived timeline/caption clock; conform that transcript explicitly".into());
    }
    // Manual caption membership and pure grade ownership can safely travel
    // with a complete clip. Remove only records owned by deleted clips.
    if !removed.is_empty() {
        for (field, clip_id) in candidate.grade_scopes.remove_clips(&removed) {
            changes
                .grade_bindings_removed
                .push(json!({"field":field,"clip_id":clip_id}));
        }
        for (gid, g) in &mut candidate.editorial.captions {
            for clip in &g.clips {
                if removed_set.contains(clip.as_str()) {
                    changes
                        .caption_memberships_removed
                        .push(json!({"caption_id":gid,"clip_id":clip}));
                }
            }
            g.clips.retain(|id| !removed_set.contains(id.as_str()));
        }
    }
    Ok(removed)
}
/// Apply the same complete cross-track, embedded and transcript dependency
/// audit to an addressed linked source patch. No layers are being removed.
pub(super) fn audit_source_patch(
    p: &Project,
    g: &Group,
    candidate: &mut Project,
) -> Result<(), String> {
    audit_member_scope(p, g.members.iter(), candidate)
}

pub(super) fn audit_member_scope<'a>(
    p: &Project,
    members: impl Iterator<Item = &'a Member>,
    candidate: &mut Project,
) -> Result<(), String> {
    audit_clip_ids(p, members.map(|m| m.clip_id.as_str()), candidate)
}
pub(super) fn audit_clip_ids<'a>(
    p: &Project,
    ids: impl Iterator<Item = &'a str>,
    candidate: &mut Project,
) -> Result<(), String> {
    let mut changes = Changes::default();
    for id in ids {
        changes.push(
            id,
            Some(Move {
                start: 0.,
                duration: None,
                source_in: None,
            }),
            Value::Null,
        )?;
    }
    bindings(p, &mut changes, candidate)?;
    Ok(())
}

pub(super) fn static_permutation_clip(p: &Project, c: &Clip) -> Result<(), String> {
    partial::static_cut(p, c)
}
fn markers(
    p: &Project,
    r: &Request,
    k: Clock,
    lo: i64,
    hi: i64,
    candidate: &mut Project,
    changes: &mut Changes,
) -> Result<(), String> {
    if r.marker_mode == MarkerMode::Preserve {
        return Ok(());
    }
    let mut result = vec![];
    for mut m in p.markers.clone() {
        crate::guard::check();
        let cut = k.seconds(lo);
        if (m.duration == 0. && m.time < cut) || (m.duration > 0. && m.time + m.duration <= cut) {
            result.push(m);
            continue;
        }
        let a = k
            .admit(m.time, k.frame)
            .map_err(|e| format!("marker '{}': {e}", m.id))?;
        let b = k
            .admit(m.time + m.duration, k.frame)
            .map_err(|e| format!("marker '{}' end: {e}", m.id))?;
        let op = if a == b {
            if a < lo {
                Class::Before
            } else if a >= hi {
                Class::Shift
            } else {
                Class::Remove
            }
        } else {
            class(a, b, lo, hi).map_err(|e| format!("marker '{}': {e}", m.id))?
        };
        if op == Class::Before {
            result.push(m);
            continue;
        }
        if changes.markers.len() >= MAX_CHANGES {
            return Err("range extract exceeds bounded marker changes".into());
        }
        let next = if op == Class::Shift {
            Some(Clock::add(a, lo - hi)?)
        } else {
            None
        };
        changes.markers.push(json!({"marker_id":m.id,"action":if next.is_some(){"shift"}else{"remove"},"old_start_tick":a,"old_end_tick":b,"new_start_tick":next}));
        if let Some(x) = next {
            m.time = k.seconds(x);
            m.duration = k.seconds(b - a);
            result.push(m);
        }
    }
    candidate.markers = result;
    Ok(())
}
fn build(p: &Project, r: &Request, k: Clock) -> Result<(Project, Changes), String> {
    validate(p)?;
    crate::sequence::validate_snapshot(p)?;
    if r.end_frame > project_last_frame(p, k)? {
        return Err("range end exceeds displayed timeline frame count".into());
    }
    let lo = Clock::checked(k.delta(r.start_frame)?)?;
    let hi = Clock::checked(k.delta(r.end_frame)?)?;
    for t in p.tracks.iter().filter(|t| r.track_ids.contains(&t.id)) {
        if t.locked {
            return Err(format!("selected sync track '{}' is locked", t.id));
        }
        if t.clips
            .iter()
            .any(|c| c.transition_in.is_some() && c.start + c.duration > k.seconds(lo) - 1e-8)
        {
            return Err(format!(
                "range extract encounters transition on '{}' at/after the cut; remove or print it first",
                t.id
            ));
        }
        if t.clips
            .iter()
            .any(|c| c.start + c.duration > k.seconds(lo) - 1e-8)
            && p.editorial.multicams.values().any(|m| m.track_id == t.id)
            && r.managed_multicam_overlap_track_ids.is_none()
        {
            return Err(format!(
                "selected track '{}' contains managed multicam timing; flatten first",
                t.id
            ));
        }
    }
    if r.split_boundaries {
        partial::preflight(p, k, lo, hi)?;
    }
    let mut candidate = p.clone();
    let mut changes = Changes::default();
    groups(p, r, k, lo, hi, &mut candidate, &mut changes)?;
    ordinary(p, r, k, lo, hi, &mut candidate, &mut changes)?;
    let mut removed_layers = bindings(p, &mut changes, &mut candidate)?;
    markers(p, r, k, lo, hi, &mut candidate, &mut changes)?;
    for t in &mut candidate.tracks {
        t.clips.retain(|c| !changes.removed.contains(&c.id));
        for c in &mut t.clips {
            if let Some(m) = changes.moved.get(&c.id) {
                let q = tcm(c);
                q.start = m.start;
                if let Some(d) = m.duration {
                    q.duration = d;
                }
                if let Some(ip) = m.source_in {
                    q.in_point = ip;
                }
            }
        }
    }
    // Insert new right remainders in the same stacking positions, after old
    // left pieces. Use the original slot identity, never sort by record time.
    if !changes.extra.is_empty() {
        let mut inserted = 0;
        for t in &mut candidate.tracks {
            for i in (0..t.clips.len()).rev() {
                if let Some(right) = changes.extra.get(&t.clips[i].id) {
                    t.clips.insert(i + 1, right.clone());
                    inserted += 1;
                }
            }
        }
        if inserted != changes.extra.len() {
            return Err("split extract lost an incumbent track slot".into());
        }
    }
    if let Some(allowed) = &r.managed_multicam_overlap_track_ids {
        changes.managed = multicam_extract::splice(
            p,
            &mut candidate,
            k,
            r.start_frame,
            r.end_frame,
            &r.track_ids,
            allowed,
        )?;
        removed_layers.extend(changes.managed.removed_clips.iter().cloned());
    }
    // Recompute and check real project scopes without global tracker cleanup
    // or modifying the original. The enclosing command handles one undo.
    if !removed_layers.is_empty() {
        candidate.prune_group_origins();
        changes.group_origins_removed = p
            .editorial
            .group_origins
            .keys()
            .filter(|id| !candidate.editorial.group_origins.contains_key(*id))
            .cloned()
            .collect();
    }
    let reviewed = r
        .managed_multicam_overlap_track_ids
        .as_ref()
        .map(|_| serde_json::to_vec(&candidate))
        .transpose()
        .map_err(|e| e.to_string())?;
    crate::sequence::reconcile(p, &mut candidate, "range_extract_plan")?;
    crate::sequence::revisions::check_discarded_bindings(p, &candidate)?;
    if let Some(expected) = reviewed {
        if expected != serde_json::to_vec(&candidate).map_err(|e| e.to_string())? {
            return Err(
                "managed extract would reconcile an unreviewed change to final layout".into(),
            );
        }
    }
    let removed_set = removed_layers
        .iter()
        .map(String::as_str)
        .collect::<BTreeSet<_>>();
    if let Some(bad) = candidate
        .dangling_refs()
        .iter()
        .find(|r| removed_set.contains(r.removed_id.as_str()))
    {
        return Err(format!(
            "range extract would discard an external clip binding to '{}'",
            bad.removed_id
        ));
    }
    if r.split_boundaries {
        if r.managed_multicam_overlap_track_ids.is_none() {
            partial::verify_sources(p, k, &changes)?;
        }
        // No implicit changes outside the explicit sync scope.
        let existing = candidate
            .tracks
            .iter()
            .filter(|t| !changes.managed.added_tracks.contains(&t.id))
            .collect::<Vec<_>>();
        if p.tracks.len() != existing.len()
            || candidate.tracks.len() != existing.len() + changes.managed.added_tracks.len()
            || p.tracks.iter().zip(existing).any(|(old, new)| {
                old.id != new.id
                    || (!r.track_ids.contains(&old.id)
                        && (serde_json::to_vec(old).ok() != serde_json::to_vec(new).ok()
                            || (r.managed_multicam_overlap_track_ids.is_some()
                                && !old
                                    .clips
                                    .iter()
                                    .zip(&new.clips)
                                    .all(|(a, b)| std::sync::Arc::ptr_eq(a, b)))))
            })
        {
            return Err("split extract would silently change an unselected track".into());
        }
        validate(&candidate)?;
    }
    crate::guard::check_project(&candidate, crate::guard::limits())?;
    if r.managed_multicam_overlap_track_ids.is_some() {
        changes.managed.verify_originals(
            p,
            k,
            &changes.verified_assets,
            &changes.verified_extents,
        )?;
    }
    Ok((candidate, changes))
}
fn tcm(c: &mut std::sync::Arc<Clip>) -> &mut Clip {
    std::sync::Arc::make_mut(c)
}

fn hash(p: &Project, r: &Request) -> Result<String, String> {
    crate::sequence::plan_state::digest(p, r, b"kimo-linked-range-extract-v1")
}
fn response(
    r: &Request,
    k: Clock,
    h: &str,
    changes: Option<&Changes>,
    blocker: Option<&str>,
) -> Value {
    let mut out = json!({"admissible":blocker.is_none(),"plan_sha256":h,"start_frame":r.start_frame,"end_frame":r.end_frame,"removed_frames":r.end_frame-r.start_frame,"rate_num":k.num,"rate_den":k.den,"ticks_per_second":k.hz,"track_ids":r.track_ids,"marker_mode":r.marker_mode,"automation_policy":"track/master automation remains anchored on the timeline; clip-local controls travel with clips","changes":changes.map(|c| if r.split_boundaries {c.split_report()} else {c.report()}),"blocker":blocker});
    if r.split_boundaries {
        out["boundary_mode"] = json!("split");
        out["removed_samples"] = json!(
            k.delta(r.end_frame)
                .ok()
                .zip(k.delta(r.start_frame).ok())
                .map(|(hi, lo)| k.nearest_sample(hi) - k.nearest_sample(lo))
        );
    }
    if let Some(allowed) = &r.managed_multicam_overlap_track_ids {
        out["managed_multicam_overlap_track_ids"] = json!(allowed);
        if let Some(changes) = changes {
            out["changes"]["managed_multicam_reels"] = json!(changes.managed.rows);
            out["changes"]["managed_multicam_final_overlaps"] = json!(changes.managed.overlaps);
            out["changes"]["managed_multicam_added_track_ids"] =
                json!(changes.managed.added_tracks);
        }
    }
    out
}
fn plan(s: &mut Session, a: &Value) -> Result<Value, String> {
    if a.get("sequence_id").is_some() {
        if a.get("managed_multicam_overlap_track_ids").is_some() {
            return Err("live managed multicam extract requires root timeline scope".into());
        }
        return canonical::run(s, a, false);
    }
    if a.get("instance_policy").is_some() {
        return Err("instance_policy requires an explicit canonical sequence_id".into());
    }
    let r = request(&s.project, a)?;
    let k = Clock::from_fps(s.project.fps)?;
    let h = hash(&s.project, &r)?;
    match build(&s.project, &r, k) {
        Ok((_, changes)) => Ok(response(&r, k, &h, Some(&changes), None)),
        Err(e) => Ok(response(&r, k, &h, None, Some(&e))),
    }
}
fn apply(s: &mut Session, a: &Value) -> Result<Value, String> {
    if a.get("sequence_id").is_some() {
        if a.get("managed_multicam_overlap_track_ids").is_some() {
            return Err("live managed multicam extract requires root timeline scope".into());
        }
        return canonical::run(s, a, true);
    }
    if a.get("instance_policy").is_some() {
        return Err("instance_policy requires an explicit canonical sequence_id".into());
    }
    let r = request(&s.project, a)?;
    let k = Clock::from_fps(s.project.fps)?;
    let h = hash(&s.project, &r)?;
    if str_arg(a, "expected_plan_sha256")? != h {
        return Err("stale linked range extract plan; inspect a new plan first".into());
    }
    let (candidate, changes) = build(&s.project, &r, k)?;
    let changed = changes.changed();
    if changed {
        s.project = candidate;
        if r.split_boundaries {
            s.cache = crate::render::Cache::new();
            s.fcache.clear();
            s.audio_decode_cache.clear();
        }
    }
    let mut out = response(&r, k, &h, Some(&changes), None);
    out["applied"] = json!(changed);
    out["no_history"] = json!(!changed);
    Ok(out)
}
pub(super) fn commands() -> Vec<Command> {
    let fields = || {
        vec![
            ("start_frame", json!({"type":"integer","minimum":0})),
            (
                "end_frame",
                json!({"type":"integer","minimum":1,"description":"exclusive ending frame"}),
            ),
            (
                "track_ids",
                json!({"type":"array","minItems":1,"maxItems":64,"items":{"type":"string"},"description":"explicit complete sync track scope"}),
            ),
            (
                "boundary_mode",
                json!({"type":"string","enum":["whole","split"],"description":"whole (default) refuses partial material; split verifies native cut-only sources, retains both exterior windows and requires an integral native sample displacement"}),
            ),
            (
                "managed_multicam_overlap_track_ids",
                json!({"type":"array","maxItems":64,"uniqueItems":true,"items":{"type":"string"},"description":"opt into preserving live managed multicam in root split extract; exact union of ordinary tracks overlapping surviving affected reels in final layout"}),
            ),
            (
                "sequence_id",
                s(
                    "optional canonical leaf scene source; track IDs and In/Out are source-local, not record-timeline addresses",
                ),
            ),
            (
                "instance_policy",
                json!({"type":"string","enum":["conform_source_windows"],"description":"required with sequence_id; map every direct instance's retained source interval and keep its record start fixed"}),
            ),
            (
                "marker_mode",
                json!({"type":"string","enum":["preserve","ripple"],"description":"explicit global timeline marker policy"}),
            ),
        ]
    };
    let mut commit = fields();
    commit.push(("expected_plan_sha256", s("exact reviewed plan digest")));
    vec![
        Command {
            name: "plan_linked_range_extract",
            description: "Plan exact mixed-track range extraction. Whole (default) refuses cut-through clips; explicit split retains pinned boundary pieces. With sequence_id and conform_source_windows, plan a canonical leaf source ripple and every direct instance's conformed source trim at fixed record start.",
            mutates: false,
            schema: obj(
                fields(),
                &["start_frame", "end_frame", "track_ids", "marker_mode"],
            ),
            run: plan,
        },
        Command {
            name: "apply_linked_range_extract",
            description: "Apply reviewed range extraction atomically, retaining exact source/sample windows and IDs. Optional canonical source scope conforms dependent instance trims without moving unrelated record edits. Requires exact plan digest.",
            mutates: true,
            schema: obj(
                commit,
                &[
                    "start_frame",
                    "end_frame",
                    "track_ids",
                    "marker_mode",
                    "expected_plan_sha256",
                ],
            ),
            run: apply,
        },
    ]
}
