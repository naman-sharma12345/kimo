//! Reuse the existing exact split extractor on one authored scene source.
//! Translate consumers' source windows on the same clock, then publish the
//! edited source, consumer placements and rebuilt projections in one history
//! transaction. Never edit a materialized linked child's tracks directly.
use super::*;
use crate::model::Track;
use crate::sequence::{self, Sequence};
use std::sync::Arc;

const MAX_SCOPES: usize = 256;
const MAX_USAGES: usize = 4096;
const MAX_ORIGINALS: usize = 64;

#[derive(Serialize)]
struct CanonicalRequest {
    sequence_id: String,
    instance_policy: &'static str,
    source_range: Request,
}
fn local_project(p: &Project, scene: &Sequence) -> Project {
    let mut local = Project {
        width: scene.width,
        height: scene.height,
        fps: scene.fps,
        tracks: scene.tracks.clone(),
        assets: p.assets.clone(),
        next_id: p.next_id,
        base_dir: p.base_dir.clone(),
        color_pipeline: p.color_pipeline.clone(),
        render_quality: p.render_quality,
        linear_blend: p.linear_blend,
        auto_motion_blur: p.auto_motion_blur,
        color_tag_sanity: p.color_tag_sanity,
        frame_blend_conform: p.frame_blend_conform,
        adaptive_denoise: p.adaptive_denoise,
        hdr_tonemap: p.hdr_tonemap,
        camera: p.camera.clone(),
        lights: p.lights.clone(),
        materials: p.materials.clone(),
        comp3d: p.comp3d.clone(),
        ..Default::default()
    };
    // Only authored leaf media participate in the temporary source proof.
    // The source authoring context may know the parent media bin, but its
    // proof registry must not import unrelated project dependency state.
    let source_assets = scene
        .tracks
        .iter()
        .flat_map(|t| &t.clips)
        .filter_map(|c| match &c.source {
            Source::Media { asset } => Some(asset.as_str()),
            _ => None,
        })
        .collect::<BTreeSet<_>>();
    local.editorial.pinned_media = p
        .editorial
        .pinned_media
        .iter()
        .filter(|(id, _)| source_assets.contains(id.as_str()))
        .map(|(id, pin)| (id.clone(), pin.clone()))
        .collect();
    // A reviewed original pin is authoritative only together with its
    // matching full dependency record. Stage the real original-media records,
    // not unrelated project-local font/LUT/graph dependency state.
    let paths = local
        .editorial
        .pinned_media
        .keys()
        .filter_map(|id| local.assets.get(id).map(|a| a.path.as_str()))
        .collect::<BTreeSet<_>>();
    local.deps = p.deps.as_ref().map(|deps| {
        deps.iter()
            .filter(|(path, _)| paths.contains(path.as_str()))
            .map(|(path, record)| (path.clone(), record.clone()))
            .collect()
    });
    local
}
fn both(k: Clock, seconds: f64, name: &str) -> Result<i64, String> {
    let t = k
        .admit(seconds, k.frame)
        .map_err(|e| format!("{name}: {e}"))?;
    if t % k.sample != 0 {
        return Err(format!(
            "{name} must also be on the exact native 48 kHz sample lattice"
        ));
    }
    Ok(t)
}
fn duration(k: Clock, scene: &Sequence) -> Result<i64, String> {
    both(
        k,
        sequence::source_duration(&scene.tracks),
        &format!("scene '{}' extent", scene.name),
    )
}
fn translated(t: i64, lo: i64, hi: i64) -> i64 {
    if t <= lo {
        t
    } else if t >= hi {
        t - (hi - lo)
    } else {
        lo
    }
}
fn revision(q: &mut Sequence) -> Result<(), String> {
    q.revision = q
        .revision
        .checked_add(1)
        .ok_or("canonical scene revision exhausted")?;
    Ok(())
}

// Walk authored occurrences only. A materialized child of a canonical link
// belongs to its source definition; recursing into that view would edit the
// same placement many times with instance-scoped identities.
fn refs(
    ts: &[Track],
    depth: usize,
    f: &mut impl FnMut(&Clip, &Track, usize, &str) -> Result<(), String>,
) -> Result<(), String> {
    if depth > sequence::DEPTH {
        return Err("canonical scene dependency depth exceeds limit".into());
    }
    for t in ts {
        for c in &t.clips {
            crate::guard::check();
            if let Source::Precomp {
                sequence_id,
                tracks,
                ..
            } = &c.source
            {
                if let Some(id) = sequence_id {
                    f(c, t, depth, id)?;
                } else {
                    refs(tracks, depth + 1, f)?;
                }
            }
        }
    }
    Ok(())
}
fn closure(p: &Project, target: &str) -> Result<BTreeSet<String>, String> {
    if p.editorial.sequences.len() > MAX_SCOPES {
        return Err("canonical scene extract source bin exceeds 256 definitions".into());
    }
    let mut affected = BTreeSet::from([target.to_owned()]);
    // The admitted DAG has bounded depth. Follow reverse references through
    // authored definitions, including unplaced parents, deterministically.
    for _ in 0..=sequence::DEPTH {
        let mut next = affected.clone();
        for (id, q) in &p.editorial.sequences {
            if affected.contains(id) {
                continue;
            }
            refs(&q.tracks, 0, &mut |_, _, _, child| {
                if affected.contains(child) {
                    next.insert(id.clone());
                }
                Ok(())
            })?;
        }
        if next == affected {
            return Ok(affected);
        }
        affected = next;
    }
    Err("canonical scene reverse dependency closure exceeds depth bound".into())
}

// Project-scoped identity state is not copied into the authoring scene. Audit
// it on the original scope, including unplaced authored definitions.
fn global_id(p: &Project, c: &Clip) -> Result<(), String> {
    partial::static_cut(p, c)?;
    if crate::av_link::is_member(p, &c.id)
        || p.links
            .iter()
            .any(|l| l.clip_id == c.id || l.driver_clip_id == c.id)
        || p.occluders.contains_key(&c.id)
        || p.occluders.values().any(|v| v.src == c.id)
        || p.editorial.cue_words.contains_key(&c.id)
        || p.editorial
            .transcripts
            .values()
            .flat_map(|v| &v.takes)
            .any(|v| v.source.clip_id.as_deref() == Some(c.id.as_str()))
        || p.editorial.multicams.values().any(|v| {
            v.angles.iter().any(|a| a.id == c.id) || v.generated_ids.values().any(|id| id == &c.id)
        })
    {
        return Err(format!(
            "canonical scene clip '{}' has external project identity bindings",
            c.id
        ));
    }
    Ok(())
}

fn leaf_sources(
    p: &Project,
    local: &Project,
    scene: &Sequence,
    k: Clock,
) -> Result<BTreeMap<source_patch::ProofKey, i64>, String> {
    let mut ext = BTreeMap::new();
    if !scene.controls.is_empty() {
        return Err(
            "canonical source controls must be baked or removed before an exact scene ripple"
                .into(),
        );
    }
    for tr in &scene.tracks {
        if p.track_mix
            .get(&tr.id)
            .is_some_and(|m| m.gain_db != 0. || m.pan != 0. || !m.effects.is_empty())
        {
            return Err(
                "canonical source track cannot own a project mixer strip in scene ripple".into(),
            );
        }
        for c in &tr.clips {
            crate::guard::check();
            global_id(p, c)?;
            let picture = picture_or_audio(local, c)?;
            match &c.source {
                Source::Media { asset } => {
                    let step = if picture { k.frame } else { k.sample };
                    let m = Member {
                        clip_id: c.id.clone(),
                        track_id: tr.id.clone(),
                        asset_id: asset.clone(),
                        picture,
                        start: k.admit(c.start, step)?,
                        end: k.admit(c.start + c.duration, step)?,
                        source_in: k.admit(c.in_point, step)?,
                    };
                    media_check(local, c, &m, k)?;
                    // Nested sound uses exact half-open sample edges. With
                    // native sample-aligned original clip geometry the flat
                    // ordinary extractor and nested mixer share that lattice.
                    if !picture
                        && occupancy::audio(local, c, false)?
                            .is_some_and(|(a, b)| (a, b) != (m.start / k.sample, m.end / k.sample))
                    {
                        return Err("canonical source ordinary sound does not occupy its declared native sample interval".into());
                    }
                    if p.editorial
                        .transcripts
                        .values()
                        .flat_map(|v| &v.takes)
                        .any(|v| v.source.asset_id.as_deref() == Some(asset.as_str()))
                    {
                        return Err(
                            "canonical scene ripple touches a transcript-derived source clock"
                                .into(),
                        );
                    }
                    source_patch::extend_extent(&mut ext, &m, k)?;
                }
                Source::Solid { .. } | Source::Gradient { .. } | Source::Shape { .. } => {
                    k.admit(c.start, k.frame)?;
                    k.admit(c.start + c.duration, k.frame)?;
                }
                _ => {
                    return Err(format!(
                        "canonical scene ripple requires a leaf source with native muted picture, independent PCM sound or source-local static graphics; '{}' is unsupported",
                        c.id
                    ));
                }
            }
        }
    }
    if ext.len() > MAX_ORIGINALS {
        return Err("canonical scene source exceeds 64 verified original roles".into());
    }
    Ok(ext)
}

#[derive(Clone, Copy)]
struct Window {
    record: i64,
    a: i64,
    b: i64,
}
fn window(p: &Project, c: &Clip, k: Clock, extent: i64) -> Result<Window, String> {
    global_id(p, c)?;
    let Source::Precomp {
        sequence_id: Some(_),
        overrides,
        ..
    } = &c.source
    else {
        return Err("expected a canonical instance".into());
    };
    if !overrides.is_empty() {
        return Err(format!(
            "canonical instance '{}' has template overrides; bake or clear them first",
            c.id
        ));
    }
    let record = both(k, c.start, "instance record start")?;
    let a = both(k, c.in_point, "instance source in")?;
    let b = both(k, c.in_point + c.duration, "instance source out")?;
    let end = both(k, c.start + c.duration, "instance record out")?;
    if b <= a || b > extent || end - record != b - a {
        return Err(format!(
            "canonical instance '{}' needs a positive, in-bounds exact unity-rate source window",
            c.id
        ));
    }
    Ok(Window { record, a, b })
}

/// Internal live references in an authored parent may be invisible to the
/// root projection audit (e.g. an unplaced scene). A stored driver on an
/// affected usage gets no guessed time mapping.
fn parent_bindings(ts: &[Track], ids: &BTreeSet<String>, depth: usize) -> Result<(), String> {
    if depth > sequence::DEPTH {
        return Err("canonical parent dependency depth exceeds limit".into());
    }
    for t in ts {
        if t.clips.iter().any(|c| ids.contains(&c.id))
            && t.clips.iter().any(|c| c.transition_in.is_some())
        {
            return Err("canonical scene extract cannot retime a usage with adjacent authored transition; remove or print it first".into());
        }
    }
    for c in ts.iter().flat_map(|t| &t.clips) {
        let bound = |id: &str| ids.contains(id);
        if c.parent.as_deref().is_some_and(bound)
            || crate::model::clip_refs(c).iter().any(|(_, id)| bound(id))
            || c.effects
                .iter()
                .any(|e| e.strings.values().any(|v| bound(v)))
            || c.mask.as_ref().is_some_and(|m| {
                m.layers
                    .iter()
                    .any(|l| l.strings.values().any(|v| bound(v)))
            })
            || c.grade_graph.as_ref().is_some_and(|g| {
                g.nodes.values().any(|n| {
                    n.effect
                        .as_ref()
                        .is_some_and(|e| e.strings.values().any(|v| bound(v)))
                        || n.mask
                            .as_ref()
                            .is_some_and(|m| m.strings.values().any(|v| bound(v)))
                })
            })
        {
            return Err(
                "canonical scene extract crosses an authored parent live clip binding".into(),
            );
        }
        if c.tags.iter().any(|v| v.starts_with("blur_fill:"))
            || c.effects
                .iter()
                .any(|e| e.strings.get("fill").is_some_and(|v| v == "1"))
        {
            return Err(
                "canonical scene extract refuses automatic parent blur-fill dependencies".into(),
            );
        }
        if let Source::Precomp {
            sequence_id: None,
            tracks,
            ..
        } = &c.source
        {
            parent_bindings(tracks, ids, depth + 1)?;
        }
    }
    Ok(())
}

fn usage_row(
    c: &Clip,
    tr: &Track,
    owner: Option<&str>,
    child: &str,
    w: Window,
    a: i64,
    b: i64,
    k: Clock,
    policy: &str,
) -> Value {
    json!({"scope":if owner.is_some(){"canonical_parent"}else{"timeline"},"parent_sequence_id":owner,
        "sequence_id":child,"clip_id":c.id,"track_id":tr.id,"policy":policy,
        "record_start_tick":w.record,"old_record_out_tick":w.record+w.b-w.a,"new_record_out_tick":w.record+b-a,
        "old_source_in_tick":w.a,"old_source_out_tick":w.b,"new_source_in_tick":a,"new_source_out_tick":b,
        "old_source_in_sample":w.a/k.sample,"old_source_out_sample":w.b/k.sample,
        "new_source_in_sample":a/k.sample,"new_source_out_sample":b/k.sample,
        "record_gap_opened_ticks":(w.b-w.a)-(b-a),"record_start_preserved":true})
}
struct Uses<'a> {
    p: &'a Project,
    k: Clock,
    target: &'a str,
    affected: &'a BTreeSet<String>,
    lo: i64,
    hi: i64,
    old_extents: BTreeMap<String, i64>,
    new_extents: BTreeMap<String, i64>,
    rows: Vec<Value>,
}
impl Uses<'_> {
    fn push(&mut self, row: Value) -> Result<(), String> {
        if self.rows.len() >= MAX_USAGES {
            return Err("canonical scene extract exceeds 4096 source usages".into());
        }
        self.rows.push(row);
        Ok(())
    }
    fn direct(
        &mut self,
        old: &[Track],
        next: &mut [Track],
        owner: Option<&str>,
    ) -> Result<bool, String> {
        // Forbid direct edits inside ordinary embedded groups in this first
        // explicit same-clock profile. Other canonical occurrences are
        // represented by their source definitions, not this projection.
        refs(old, 0, &mut |c, _, d, id| {
            if d > 0 && self.affected.contains(id) {
                return Err(format!(
                    "canonical usage '{}' lies inside an ordinary embedded group; publish its containing scene first",
                    c.id
                ));
            }
            Ok(())
        })?;
        let mut ids = BTreeSet::new();
        let mut changed = false;
        for (t, n) in old.iter().zip(next) {
            for (c, q) in t.clips.iter().zip(&mut n.clips) {
                if sequence::link(c) != Some(self.target) {
                    continue;
                }
                crate::guard::check();
                ids.insert(c.id.clone());
                let w = window(self.p, c, self.k, self.old_extents[self.target])?;
                let (a, b) = (
                    translated(w.a, self.lo, self.hi),
                    translated(w.b, self.lo, self.hi),
                );
                if b <= a {
                    return Err(format!(
                        "canonical instance '{}' is fully consumed by this scene cut; explicitly remove or retarget it first",
                        c.id
                    ));
                }
                if a != w.a || b != w.b {
                    if t.locked {
                        return Err(format!("canonical usage '{}' is on a locked track", c.id));
                    }
                    let q = Arc::make_mut(q);
                    q.in_point = self.k.seconds(a);
                    q.duration = self.k.seconds(b - a);
                    changed = true;
                }
                self.push(usage_row(
                    c,
                    t,
                    owner,
                    self.target,
                    w,
                    a,
                    b,
                    self.k,
                    "conform_source_window",
                ))?;
            }
        }
        if !ids.is_empty() {
            parent_bindings(old, &ids, 0)?;
        }
        Ok(changed)
    }
    fn indirect(&mut self, ts: &[Track], owner: Option<&str>) -> Result<(), String> {
        let mut found = vec![];
        refs(ts, 0, &mut |c, tr, d, id| {
            if id != self.target && self.affected.contains(id) {
                if d != 0 {
                    return Err(
                        "indirect affected scene usage in ordinary embedded group is unsupported"
                            .into(),
                    );
                }
                if tr.locked {
                    return Err(format!(
                        "indirect affected scene instance '{}' is on a locked track",
                        c.id
                    ));
                }
                let w = window(self.p, c, self.k, self.old_extents[id])?;
                if w.b > self.new_extents[id] {
                    return Err(format!(
                        "canonical ancestor instance '{}' would outlive shortened parent source '{}'; conform that parent explicitly",
                        c.id, id
                    ));
                }
                found.push(usage_row(
                    c,
                    tr,
                    owner,
                    id,
                    w,
                    w.a,
                    w.b,
                    self.k,
                    "preserve_parent_record_window",
                ));
            }
            Ok(())
        })?;
        let ids = found
            .iter()
            .filter_map(|v| v["clip_id"].as_str().map(str::to_owned))
            .collect::<BTreeSet<_>>();
        if !ids.is_empty() {
            parent_bindings(ts, &ids, 0)?;
        }
        for row in found {
            self.push(row)?;
        }
        Ok(())
    }
}

fn build_canonical(
    p: &Project,
    r: &CanonicalRequest,
    local: &Project,
    k: Clock,
) -> Result<(Project, Value), String> {
    validate(p)?;
    sequence::validate_snapshot(p)?;
    crate::guard::check_project(p, crate::guard::limits())?;
    let scene = &p.editorial.sequences[&r.sequence_id];
    if Clock::from_fps(p.fps)? != k || scene.width != p.width || scene.height != p.height {
        return Err("canonical scene ripple requires the same exact picture rate and raster as the owning project".into());
    }
    if !p.expr_scripts.is_empty() || !p.hooks.is_empty() {
        return Err(
            "canonical scene ripple cannot infer opaque project hook or expression bindings".into(),
        );
    }
    let lo = Clock::checked(k.delta(r.source_range.start_frame)?)?;
    let hi = Clock::checked(k.delta(r.source_range.end_frame)?)?;
    if lo % k.sample != 0 || hi % k.sample != 0 {
        return Err(
            "canonical scene ripple In and Out must both be on the exact native sample lattice"
                .into(),
        );
    }
    let old_end = duration(k, scene)?;
    if hi > old_end || hi - lo >= old_end {
        return Err("canonical scene extract must retain a positive authored scene extent".into());
    }
    let ext = leaf_sources(p, local, scene, k)?;
    let affected = closure(p, &r.sequence_id)?;
    let mut old_extents = BTreeMap::new();
    for id in &affected {
        let q = &p.editorial.sequences[id];
        if Clock::from_fps(q.fps)? != k
            || q.width != scene.width
            || q.height != scene.height
            || !q.controls.is_empty()
        {
            return Err(format!(
                "affected canonical parent '{id}' has different cadence/raster or template controls; bake or conform it first"
            ));
        }
        old_extents.insert(id.clone(), duration(k, q)?);
    }
    // Run precisely the existing exact split extractor, no local linked
    // groups (the canonical model owns ordinary independent source tracks).
    let (edited, changes) = super::build(local, &r.source_range, k)?;
    if !changes.changed() {
        return Err("canonical scene cut does not remove or shift authored material".into());
    }
    let new_end = both(
        k,
        sequence::source_duration(&edited.tracks),
        "retained scene extent",
    )?;
    if new_end != old_end - (hi - lo) {
        return Err("canonical source ripple would collapse an unrepresented exterior gap; explicitly pad/conform source extent first".into());
    }
    let new_ids = changes
        .extra
        .values()
        .map(|c| c.id.clone())
        .collect::<HashSet<_>>();
    source_patch::preflight_clip_names(p, &new_ids)?;
    source_patch::check_sources(p, &ext, k)?;
    let mut candidate = p.clone();
    candidate.next_id = edited.next_id;
    let def = Arc::make_mut(
        candidate
            .editorial
            .sequences
            .get_mut(&r.sequence_id)
            .unwrap(),
    );
    def.tracks = edited.tracks;
    revision(def)?;
    let mut revised = BTreeSet::from([r.sequence_id.clone()]);
    let mut uses = Uses {
        p,
        k,
        target: &r.sequence_id,
        affected: &affected,
        lo,
        hi,
        old_extents,
        new_extents: BTreeMap::new(),
        rows: vec![],
    };
    // Change authored child placements in every direct canonical parent,
    // including unplaced definitions. Never move other clips on its tracks.
    for id in &affected {
        if id == &r.sequence_id {
            continue;
        }
        let old = &p.editorial.sequences[id];
        // Don't clone unrelated parent definitions/revisions merely because
        // their transitive projected content will refresh.
        let mut tracks = old.tracks.clone();
        if uses.direct(&old.tracks, &mut tracks, Some(id))? {
            let def = Arc::make_mut(candidate.editorial.sequences.get_mut(id).unwrap());
            def.tracks = tracks;
            revision(def)?;
            revised.insert(id.clone());
        }
    }
    for id in &affected {
        uses.new_extents
            .insert(id.clone(), duration(k, &candidate.editorial.sequences[id])?);
    }
    for id in &affected {
        if id != &r.sequence_id {
            uses.indirect(&p.editorial.sequences[id].tracks, Some(id))?;
        }
    }
    uses.direct(&p.tracks, &mut candidate.tracks, None)?;
    uses.indirect(&p.tracks, None)?;
    // Audit all current affected root owners (source or an affected parent)
    // for existing live picture/mic/grade/transcript dependencies. No root
    // layers are deleted; discarded inner projection references are checked
    // separately after canonical reconciliation.
    let roots = p
        .tracks
        .iter()
        .flat_map(|t| &t.clips)
        .filter(|c| sequence::link(c).is_some_and(|id| affected.contains(id)))
        .map(|c| c.id.clone())
        .collect::<BTreeSet<_>>();
    let mut audit = Changes::default();
    for id in &roots {
        audit.push(
            id,
            Some(Move {
                start: 0.,
                duration: None,
                source_in: None,
            }),
            Value::Null,
        )?;
    }
    bindings(p, &mut audit, &mut candidate)?;
    sequence::reconcile(p, &mut candidate, "canonical_scene_range_extract")?;
    sequence::revisions::check_discarded_bindings(p, &candidate)?;
    // Record geometry outside reported root instances and all historical
    // definitions remain byte-for-byte unchanged, including root markers.
    if p.tracks.len() != candidate.tracks.len()
        || p.tracks.iter().zip(&candidate.tracks).any(|(a, b)| {
            a.id != b.id
                || a.locked != b.locked
                || a.muted != b.muted
                || a.solo != b.solo
                || a.name != b.name
                || a.clips.len() != b.clips.len()
                || a.clips.iter().zip(&b.clips).any(|(x, y)| {
                    x.id != y.id
                        || (!roots.contains(&x.id)
                            && !Arc::ptr_eq(x, y)
                            && serde_json::to_vec(x).ok() != serde_json::to_vec(y).ok())
                })
        })
        || p.editorial.sequence_versions.len() != candidate.editorial.sequence_versions.len()
        || p.editorial.sequence_versions.iter().any(|(id, saved)| {
            candidate
                .editorial
                .sequence_versions
                .get(id)
                .is_none_or(|new| {
                    saved.len() != new.len()
                        || saved.iter().any(|(name, snapshot)| {
                            new.get(name).is_none_or(|v| !Arc::ptr_eq(snapshot, v))
                        })
                })
        })
        || serde_json::to_vec(&p.editorial.group_origins).ok()
            != serde_json::to_vec(&candidate.editorial.group_origins).ok()
        || serde_json::to_vec(&p.markers).ok() != serde_json::to_vec(&candidate.markers).ok()
    {
        return Err("canonical scene ripple would change an unrelated record edit, historical revision or saved external anchor".into());
    }
    validate(&candidate)?;
    sequence::validate_snapshot(&candidate)?;
    crate::guard::check_project(&candidate, crate::guard::limits())?;
    for (asset, _) in ext.keys() {
        crate::media_pins::verify_asset(p, asset)?;
    }
    let revisions=affected.iter().map(|id|json!({"sequence_id":id,
        "revision_before":p.editorial.sequences[id].revision,"revision_after":candidate.editorial.sequences[id].revision,
        "authored_changed":revised.contains(id),"old_duration_tick":uses.old_extents[id],"new_duration_tick":uses.new_extents[id]})).collect::<Vec<_>>();
    let receipt = json!({"old_source_duration_frames":old_end/k.frame,"new_source_duration_frames":new_end/k.frame,
        "removed_native_samples":(hi-lo)/k.sample,
        "verified_leaf_sources":ext.iter().map(|((asset,picture),end)|json!({"asset_id":asset,"picture":picture,"verified_native_extent":end})).collect::<Vec<_>>(),
        "source_changes":changes.split_report(),"instance_windows":uses.rows,"source_revisions":revisions,
        "preserved_master_record_positions":true,"preserved_historical_revisions":true,
        "local_linked_av_metadata":false,"source_pins_verified":true});
    Ok((candidate, receipt))
}

pub(super) fn run(s: &mut Session, a: &Value, apply: bool) -> Result<Value, String> {
    let id = str_arg(a, "sequence_id")?.to_owned();
    if a["instance_policy"].as_str() != Some("conform_source_windows") {
        return Err(
            "canonical scene extract requires explicit instance_policy conform_source_windows"
                .into(),
        );
    }
    let scene = s
        .project
        .editorial
        .sequences
        .get(&id)
        .ok_or("unknown canonical scene source")?;
    let local = local_project(&s.project, scene);
    let inner = super::request(&local, a)?;
    if !inner.split_boundaries
        || inner.marker_mode != MarkerMode::Preserve
        || inner.track_ids.len() != scene.tracks.len()
        || scene
            .tracks
            .iter()
            .any(|t| !inner.track_ids.contains(&t.id))
    {
        return Err("canonical scene extract requires boundary_mode split, marker_mode preserve and every authored source track".into());
    }
    let r = CanonicalRequest {
        sequence_id: id,
        instance_policy: "conform_source_windows",
        source_range: inner,
    };
    let k = Clock::from_fps(scene.fps)?;
    let h = sequence::plan_state::digest(&s.project, &r, b"kimo-canonical-scene-range-extract-v1")?;
    if apply && str_arg(a, "expected_plan_sha256")? != h {
        return Err("stale canonical scene extract plan; inspect a new plan first".into());
    }
    let mut out = json!({"admissible":true,"scope":"canonical_source","sequence_id":r.sequence_id,"instance_policy":r.instance_policy,
        "plan_sha256":h,"start_frame":r.source_range.start_frame,"end_frame":r.source_range.end_frame,
        "removed_frames":r.source_range.end_frame-r.source_range.start_frame,"rate_num":k.num,"rate_den":k.den,
        "ticks_per_second":k.hz,"applied":false,"blocker":Value::Null});
    match build_canonical(&s.project, &r, &local, k) {
        Ok((candidate, receipt)) => {
            out["changes"] = receipt;
            if apply {
                s.project = candidate;
                s.cache = crate::render::Cache::new();
                s.fcache.clear();
                s.audio_decode_cache.clear();
                out["applied"] = json!(true);
            }
            Ok(out)
        }
        Err(e) if !apply => {
            out["admissible"] = json!(false);
            out["blocker"] = json!(e);
            Ok(out)
        }
        Err(e) => Err(e),
    }
}
