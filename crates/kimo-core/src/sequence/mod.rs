//! The bin owns the source graph. Embedded tracks on an instance are a
//! materialized compatibility view for the existing audio/picture engines.
//! IDs in that view are derived from the instance, not from draw order.
pub mod controls;
pub(crate) mod merge;
pub mod pins;
pub(crate) mod plan_state;
pub(crate) mod rate;
pub mod revisions;
use crate::model::{Clip, Project, Source, Track};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Sequence {
    pub name: String,
    pub revision: u64,
    pub width: u32,
    pub height: u32,
    pub fps: f64,
    pub tracks: Vec<Track>,
    #[serde(default, skip_serializing_if = "controls::Definitions::is_empty")]
    pub controls: controls::Definitions,
}
pub type Bin = BTreeMap<String, Arc<Sequence>>;
const NS: &str = "seqscope@";
pub(crate) const DEPTH: usize = 12;
pub(crate) const MAX_NODES: usize = 32768;
const MAX_ID: usize = 2048;

pub fn link(c: &Clip) -> Option<&str> {
    match &c.source {
        Source::Precomp { sequence_id, .. } => sequence_id.as_deref(),
        _ => None,
    }
}
pub fn source_duration(tracks: &[Track]) -> f64 {
    tracks
        .iter()
        .flat_map(|t| t.clips.iter())
        .map(|c| {
            let (a, _) = crate::audio::audio_view(c);
            (c.start + c.duration).max(a.start + a.duration)
        })
        .fold(0., f64::max)
}
fn ident(owner: &str, kind: char, id: &str) -> Result<String, String> {
    if id.is_empty() {
        return Err("sequence layer/track IDs cannot be empty".into());
    }
    let s = format!("{NS}{}:{owner}/{kind}{}:{id}", owner.len(), id.len());
    if s.len() > MAX_ID {
        Err("nested sequence identity exceeds supported depth/length".into())
    } else {
        Ok(s)
    }
}
pub(crate) fn charge(n: usize, available: &mut usize) -> Result<(), String> {
    *available = available
        .checked_sub(n)
        .ok_or("linked sequence expansion exceeds bounded node budget")?;
    Ok(())
}
fn walk_def(
    ts: &[Track],
    depth: usize,
    budget: &mut usize,
    refs: &mut Vec<String>,
) -> Result<(), String> {
    if depth > DEPTH {
        return Err("sequence nesting exceeds depth limit".into());
    }
    let mut ids = HashSet::new();
    charge(ts.len(), budget)?;
    for t in ts {
        if t.id.is_empty() || !ids.insert(t.id.as_str()) {
            return Err("ambiguous canonical track ID".into());
        }
        charge(t.clips.len(), budget)?;
        for c in &t.clips {
            if c.id.is_empty() || !ids.insert(c.id.as_str()) {
                return Err(format!("ambiguous canonical clip ID '{}'", c.id));
            }
            if !c.start.is_finite()
                || c.start < 0.
                || !c.duration.is_finite()
                || c.duration <= 0.
                || !(c.start + c.duration).is_finite()
            {
                return Err(format!("invalid sequence clip interval '{}'", c.id));
            }
            match &c.source {
                Source::Precomp {
                    sequence_id: Some(id),
                    tracks,
                    overrides,
                } => {
                    if !overrides.is_empty() {
                        return Err("canonical linked children cannot own template overrides in the top-level instance profile; detach or reset first".into());
                    }
                    if !tracks.is_empty() {
                        return Err(
                            "canonical sequence reference must not own projected tracks".into()
                        );
                    }
                    refs.push(id.clone());
                }
                Source::Precomp {
                    sequence_id: None,
                    tracks,
                    overrides,
                } => {
                    if !overrides.is_empty() {
                        return Err(
                            "ordinary embedded groups cannot carry template overrides".into()
                        );
                    }
                    walk_def(tracks, depth + 1, budget, refs)?
                }
                Source::Media { .. }
                | Source::Solid { .. }
                | Source::Gradient { .. }
                | Source::Text { .. }
                | Source::Shape { .. }
                | Source::Adjustment => {}
                _ => {
                    return Err(format!(
                        "source family on '{}' is not supported by linked editorial sequences",
                        c.id
                    ))
                }
            }
        }
    }
    let layer_ids: HashSet<&str> = ts
        .iter()
        .flat_map(|t| t.clips.iter().map(|c| c.id.as_str()))
        .collect();
    for c in ts.iter().flat_map(|t| &t.clips) {
        let drivers = crate::model::clip_refs(c)
            .into_iter()
            .map(|(_, id)| id)
            .chain(c.parent.iter().cloned())
            .chain(
                c.effects
                    .iter()
                    .filter_map(|e| match e.kind.as_str() {
                        "keyer" => e.strings.get("ref_clip"),
                        "lens_flare" => e.strings.get("occluder"),
                        _ => None,
                    })
                    .cloned(),
            );
        for id in drivers {
            if !layer_ids.contains(id.as_str()) {
                return Err(format!(
                    "sequence clip '{}' references '{}' outside its local tracks",
                    c.id, id
                ));
            }
        }
    }
    Ok(())
}
fn validate_bin(p: &Project) -> Result<HashSet<String>, String> {
    validate_definitions(p, &p.editorial.sequences)
}
pub(crate) fn validate_definitions(p: &Project, bin: &Bin) -> Result<HashSet<String>, String> {
    fn media(p: &Project, tracks: &[Track], used: &mut HashSet<String>) -> Result<(), String> {
        for c in tracks.iter().flat_map(|t| &t.clips) {
            match &c.source {
                Source::Media { asset } => {
                    if !p.assets.contains_key(asset) {
                        return Err(format!(
                            "sequence clip '{}' refers to missing media-pool asset '{asset}'",
                            c.id
                        ));
                    }
                    used.insert(asset.clone());
                }
                Source::Precomp { tracks, .. } => media(p, tracks, used)?,
                _ => {}
            }
        }
        Ok(())
    }
    rate::validate_definitions(p, bin)?;
    let mut used_assets = HashSet::new();
    if bin.len() > 256 {
        return Err("at most 256 reusable sequence sources".into());
    }
    let mut edges = HashMap::new();
    let mut budget = MAX_NODES;
    for (id, s) in bin {
        if id.is_empty()
            || s.width != p.width
            || s.height != p.height
            || !s.fps.is_finite()
            || s.fps <= 0.
        {
            return Err(format!("sequence '{id}' requires its authored project canvas and a positive source frame rate"));
        }
        controls::validate_definitions(s)?;
        let mut refs = Vec::new();
        walk_def(&s.tracks, 0, &mut budget, &mut refs)?;
        media(p, &s.tracks, &mut used_assets)?;
        edges.insert(id.as_str(), refs);
    }
    fn visit(
        id: &str,
        edges: &HashMap<&str, Vec<String>>,
        stack: &mut Vec<String>,
        memo: &mut HashMap<String, usize>,
    ) -> Result<usize, String> {
        if stack.len() >= DEPTH {
            return Err("sequence reference depth exceeds limit".into());
        }
        if let Some(n) = memo.get(id) {
            return Ok(*n);
        }
        if stack.iter().any(|x| x == id) {
            return Err(format!("sequence cycle: {} -> {id}", stack.join(" -> ")));
        }
        let refs = edges
            .get(id)
            .ok_or_else(|| format!("missing canonical sequence source '{id}'"))?;
        stack.push(id.to_string());
        let mut height = 1;
        for r in refs {
            height = height.max(1 + visit(r, edges, stack, memo)?);
        }
        stack.pop();
        if height > DEPTH {
            return Err("sequence reference depth exceeds limit".into());
        }
        memo.insert(id.to_string(), height);
        Ok(height)
    }
    let mut memo = HashMap::new();
    for id in edges.keys() {
        visit(id, &edges, &mut vec![], &mut memo)?;
    }
    Ok(used_assets)
}

/// Use the identical scope remapping for materialization and canonical forks.
pub(crate) fn rebind_local(c: &mut Clip, ids: &HashMap<String, String>) {
    crate::edit::rebind(c, ids);
    for e in &mut c.effects {
        let checked = crate::ec_bridge::bound_inputs(e)
            .map(|(k, _)| k.to_owned())
            .collect::<Vec<_>>();
        for k in checked
            .into_iter()
            .chain(("lens_flare" == e.kind).then(|| "occluder".into()))
        {
            if let Some(val) = e.strings.get_mut(&k) {
                if let Some(new) = ids.get(val) {
                    val.clone_from(new);
                }
            }
        }
    }
}

fn expand(
    ts: &[Track],
    owner: &str,
    bin: &Bin,
    depth: usize,
    budget: &mut usize,
    template: Option<(&controls::Definitions, &controls::Overrides)>,
) -> Result<Vec<Track>, String> {
    if depth > DEPTH {
        return Err("expanded sequence depth exceeds limit".into());
    }
    charge(ts.len(), budget)?;
    let mut ids = HashMap::new();
    for t in ts {
        charge(t.clips.len(), budget)?;
        for c in &t.clips {
            ids.insert(c.id.clone(), ident(owner, 'c', &c.id)?);
        }
    }
    let mut applied: HashMap<&str, Vec<(&controls::Definition, &controls::Value)>> = HashMap::new();
    if let Some((defs, values)) = template {
        for (id, value) in values {
            let def = defs
                .get(id)
                .ok_or("template control missing during materialization")?;
            applied
                .entry(def.target.clip_id())
                .or_default()
                .push((def, value));
        }
    }
    let mut out = Vec::with_capacity(ts.len());
    for t in ts {
        let mut tr = t.clone();
        tr.id = ident(owner, 't', &t.id)?;
        tr.clips = Vec::with_capacity(t.clips.len());
        for orig in &t.clips {
            let mut c = (**orig).clone();
            if let Some(values) = applied.get(orig.id.as_str()) {
                for (def, val) in values {
                    controls::apply(&mut c, def, val)?;
                }
            }
            c.id = ids[&orig.id].clone();
            rebind_local(&mut c, &ids);
            if let Source::Precomp {
                tracks,
                sequence_id,
                ..
            } = &mut c.source
            {
                let nested = if let Some(id) = sequence_id {
                    &bin.get(id)
                        .ok_or_else(|| format!("missing canonical sequence '{id}'"))?
                        .tracks
                } else {
                    &*tracks
                };
                *tracks = expand(nested, &c.id, bin, depth + 1, budget, None)?;
            }
            tr.clips.push(Arc::new(c));
        }
        out.push(tr);
    }
    Ok(out)
}

pub(crate) fn same_tracks(a: &[Track], b: &[Track]) -> bool {
    a.len() == b.len()
        && a.iter().zip(b).all(|(x, y)| {
            x.id == y.id
                && x.name == y.name
                && x.solo == y.solo
                && x.muted == y.muted
                && x.locked == y.locked
                && x.clips.len() == y.clips.len()
                && x.clips.iter().zip(&y.clips).all(|(a, b)| {
                    Arc::ptr_eq(a, b) || serde_json::to_vec(a).ok() == serde_json::to_vec(b).ok()
                })
        })
}
type RootSnapshot<'a> = (&'a str, &'a [Track], &'a controls::Overrides);
fn collect_roots<'a>(tracks: &'a [Track], m: &mut HashMap<&'a str, RootSnapshot<'a>>) {
    for c in tracks.iter().flat_map(|t| &t.clips) {
        if let Source::Precomp {
            tracks,
            sequence_id,
            overrides,
        } = &c.source
        {
            if let Some(id) = sequence_id {
                m.insert(&c.id, (id, tracks, overrides));
            } else {
                collect_roots(tracks, m)
            }
        }
    }
}
/// An isolated source editor must preserve canonical linked references as
/// empty placeholders rather than try to mount them without the owning bin.
/// The outer command still validates the complete source DAG, media/driver
/// references, control definitions, pins and materialized destination locks.
/// This check runs only for the crate-private scoped editor, never live edits.
pub(crate) fn validate_authored_edit_scope(tracks: &[Track]) -> Result<(), String> {
    fn visit(tracks: &[Track], depth: usize, budget: &mut usize) -> Result<(), String> {
        if depth > DEPTH {
            return Err("sequence nesting exceeds depth limit".into());
        }
        charge(tracks.len(), budget)?;
        for track in tracks {
            charge(track.clips.len(), budget)?;
            for clip in &track.clips {
                if let Source::Precomp {
                    sequence_id,
                    tracks,
                    overrides,
                } = &clip.source
                {
                    if !overrides.is_empty() {
                        return Err(
                            "canonical authored children cannot carry instance overrides".into(),
                        );
                    }
                    if sequence_id.is_some() {
                        if !tracks.is_empty() {
                            return Err(
                                "canonical sequence reference must not own projected tracks".into(),
                            );
                        }
                    } else {
                        visit(tracks, depth + 1, budget)?;
                    }
                }
            }
        }
        Ok(())
    }
    let mut budget = MAX_NODES;
    visit(tracks, 0, &mut budget)
}
/// Reconcile within the ordinary command's rollback/lock/undo transaction.
/// A moved/truncated instance keeps its outer clip geometry. A copied or
/// split instance gets its own namespace even when its source didn't change.
pub(crate) fn reconcile(before: &Project, p: &mut Project, tool: &str) -> Result<(), String> {
    let force = matches!(
        tool,
        "load_project" | "restore" | "sequence_refresh" | "open_verified_project_package"
    );
    if p.editorial.sequences.is_empty()
        && before.editorial.sequences.is_empty()
        && !force
        && !has_links(&p.tracks)
        && !has_links(&before.tracks)
    {
        return Ok(());
    }
    if before.fps != p.fps
        && !before.editorial.sequences.is_empty()
        && !p.editorial.sequences.is_empty()
        && !matches!(
            tool,
            "load_project" | "restore" | "open_verified_project_package"
        )
    {
        return Err("project frame rate cannot implicitly retime existing canonical sequences; create or import an explicitly rated source in the desired project".into());
    }
    let changed = force
        || before.editorial.sequences.len() != p.editorial.sequences.len()
        || p.editorial.sequences.iter().any(|(k, v)| {
            !before
                .editorial
                .sequences
                .get(k)
                .is_some_and(|s| Arc::ptr_eq(s, v))
        });
    rate::settings(p, &p.editorial.sequences)?;
    if changed
        || p.assets.keys().ne(before.assets.keys())
        || p.width != before.width
        || p.height != before.height
        || p.fps != before.fps
    {
        validate_bin(p)?;
    }
    if changed {
        p.editorial.sequence_proof = Default::default();
    }
    let mut old = HashMap::new();
    // Loading another file or the session's own checkpoint is not a source
    // replacement: IDs across two projects can agree accidentally, but the
    // loaded snapshot was independently validated against its own controls.
    if !matches!(
        tool,
        "load_project" | "restore" | "open_verified_project_package"
    ) {
        collect_roots(&before.tracks, &mut old);
    }
    // In this profile strips belong to parent tracks, not to generated inner
    // track IDs. A write to an inner strip cannot silently diverge per copy.
    if p.track_mix.keys().any(|id| id.starts_with(NS)) {
        return Err("linked inner mixer strips are not supported; mix the source clip or its destination track".into());
    }
    let mut budget = MAX_NODES;
    fn sync(
        ts: &mut [Track],
        bin: &Bin,
        old: &HashMap<&str, RootSnapshot<'_>>,
        old_bin: &Bin,
        dirty: bool,
        budget: &mut usize,
        template_bytes: &mut usize,
        depth: usize,
    ) -> Result<(), String> {
        if depth > DEPTH {
            return Err("sequence nesting exceeds depth limit".into());
        }
        for t in ts {
            for h in &mut t.clips {
                let Source::Precomp {
                    tracks,
                    sequence_id,
                    overrides,
                } = &h.source
                else {
                    continue;
                };
                if let Some(id) = sequence_id {
                    let source = bin.get(id).ok_or_else(|| {
                        format!("missing canonical sequence '{id}' for instance '{}'", h.id)
                    })?;
                    controls::validate_overrides(source, overrides)?;
                    controls::charge(overrides, template_bytes)?;
                    if let Some((prior_id, _, prior_values)) = old.get(h.id.as_str()) {
                        if let Some(prior_def) = old_bin.get(*prior_id) {
                            for key in overrides.keys().filter(|k| prior_values.contains_key(*k)) {
                                controls::compatible(prior_def, source, key, *prior_id == id)?;
                            }
                        }
                    }
                    if let Some((_, prior, _)) =
                        old.get(h.id.as_str()).filter(|(prior, _, prior_values)| {
                            !dirty && *prior == id && *prior_values == overrides
                        })
                    {
                        if !same_tracks(tracks, prior) {
                            return Err(format!("instance '{}' is linked; edit sequence source '{}' instead of its projected tracks",h.id,id));
                        }
                        continue;
                    }
                    let new = expand(
                        &source.tracks,
                        &h.id,
                        bin,
                        0,
                        budget,
                        Some((&source.controls, overrides)),
                    )?;
                    if let Source::Precomp { tracks, .. } = &mut Arc::make_mut(h).source {
                        *tracks = new;
                    }
                } else if !overrides.is_empty() {
                    return Err("ordinary embedded groups cannot carry template overrides".into());
                } else if has_links(tracks) {
                    if let Source::Precomp { tracks, .. } = &mut Arc::make_mut(h).source {
                        sync(
                            tracks,
                            bin,
                            old,
                            old_bin,
                            dirty,
                            budget,
                            template_bytes,
                            depth + 1,
                        )?;
                    }
                }
            }
        }
        Ok(())
    }
    let mut template_bytes = controls::MAX_PROJECT_OVERRIDE_TEXT;
    sync(
        &mut p.tracks,
        &p.editorial.sequences,
        &old,
        &before.editorial.sequences,
        changed,
        &mut budget,
        &mut template_bytes,
        0,
    )?;
    if changed {
        p.prune_group_origins();
    }
    // Include unchanged instances in the aggregate project admission too.
    fn unique(
        ts: &[Track],
        set: &mut HashSet<String>,
        budget: &mut usize,
        depth: usize,
    ) -> Result<(), String> {
        if depth > DEPTH {
            return Err("project nested depth exceeds sequence budget".into());
        }
        for t in ts {
            if t.id.starts_with(NS) {
                charge(1, budget)?;
                if !set.insert(t.id.clone()) {
                    return Err(format!("duplicate projected track '{}'", t.id));
                }
            }
            for c in &t.clips {
                if c.id.starts_with(NS) {
                    charge(1, budget)?;
                    if !set.insert(c.id.clone()) {
                        return Err(format!("duplicate projected clip '{}'", c.id));
                    }
                }
                if let Source::Precomp { tracks, .. } = &c.source {
                    unique(tracks, set, budget, depth + 1)?;
                }
            }
        }
        Ok(())
    }
    if !p.editorial.sequences.is_empty() {
        let mut total = MAX_NODES;
        unique(&p.tracks, &mut HashSet::new(), &mut total, 0)?;
    }
    Ok(())
}

/// A proof holds only weak references: live edits using Arc::make_mut cannot
/// reuse a previously validated allocation (even when it had just one strong
/// owner). No media pixels, filenames or per-frame result hashes live here.
#[derive(Debug, Default)]
pub(crate) struct Proof {
    sources: HashMap<String, std::sync::Weak<Sequence>>,
    layers: HashMap<String, std::sync::Weak<Clip>>,
    format: (u32, u32, u64),
    used_assets: HashSet<String>,
}
fn bound_roots<'a>(
    ts: &'a [Track],
    out: &mut Vec<&'a Arc<Clip>>,
    depth: usize,
) -> Result<(), String> {
    if depth > DEPTH {
        return Err("linked sequence exceeds depth limit".into());
    }
    for c in ts.iter().flat_map(|t| &t.clips) {
        if let Source::Precomp {
            tracks,
            sequence_id,
            overrides,
        } = &c.source
        {
            if sequence_id.is_some() {
                out.push(c)
            } else if !overrides.is_empty() {
                return Err("ordinary embedded group has template overrides".into());
            } else {
                bound_roots(tracks, out, depth + 1)?;
            }
        }
    }
    Ok(())
}
fn has_links(ts: &[Track]) -> bool {
    ts.iter().flat_map(|t| &t.clips).any(|c| match &c.source {
        Source::Precomp {
            sequence_id,
            tracks,
            overrides,
        } => sequence_id.is_some() || !overrides.is_empty() || has_links(tracks),
        _ => false,
    })
}
pub fn has_sources(p: &Project) -> bool {
    !p.editorial.sequences.is_empty() || has_links(&p.tracks)
}
/// Reader gate includes unplaced and historical-only authored cadences.
pub(crate) fn has_mixed_rates(p: &Project) -> bool {
    p.editorial.sequences.values().any(|s| s.fps != p.fps)
        || p.editorial
            .sequence_versions
            .values()
            .flat_map(|labels| labels.values())
            .flat_map(|v| v.sources.values())
            .any(|s| s.fps != p.fps)
}
/// Verify materialized views **against their canonical definitions**. Called
/// before save/load (including history) and picture/audio use. A tampered or
/// stale fallback must never be displayed or published as the current source.
pub fn validate_snapshot(p: &Project) -> Result<(), String> {
    if !has_sources(p) {
        return Ok(());
    }
    let mut roots = vec![];
    bound_roots(&p.tracks, &mut roots, 0)?;
    let bin = &p.editorial.sequences;
    rate::settings(p, bin)?;
    let format = (p.width, p.height, rate::proof_rate_key(p.fps, bin));
    if p.track_mix.keys().any(|id| id.starts_with(NS)) {
        return Err("unsupported mixer strip on projected sequence track".into());
    }
    let mut owners = HashSet::new();
    if roots.iter().any(|c| !owners.insert(c.id.as_str())) {
        return Err("duplicate linked sequence instance identity".into());
    }
    let proof = p.editorial.sequence_proof.get_or_init(Default::default);
    {
        let seen = proof.read().unwrap_or_else(|e| e.into_inner());
        if format == seen.format
            && seen.used_assets.iter().all(|id| p.assets.contains_key(id))
            && bin.len() == seen.sources.len()
            && bin.iter().all(|(id, s)| {
                seen.sources
                    .get(id)
                    .is_some_and(|v| v.ptr_eq(&Arc::downgrade(s)))
            })
            && roots.iter().all(|c| {
                seen.layers
                    .get(&c.id)
                    .is_some_and(|prior| prior.ptr_eq(&Arc::downgrade(c)))
            })
        {
            return Ok(());
        }
    }
    let used_assets = validate_bin(p)?;
    let mut available = MAX_NODES;
    let mut template_bytes = controls::MAX_PROJECT_OVERRIDE_TEXT;
    for c in &roots {
        let Source::Precomp {
            tracks,
            sequence_id: Some(id),
            overrides,
        } = &c.source
        else {
            unreachable!()
        };
        let def = bin
            .get(id)
            .ok_or_else(|| format!("instance '{}' refers to missing sequence '{id}'", c.id))?;
        controls::validate_overrides(def, overrides)?;
        controls::charge(overrides, &mut template_bytes)?;
        let expected = expand(
            &def.tracks,
            &c.id,
            bin,
            0,
            &mut available,
            Some((&def.controls, overrides)),
        )?;
        if !same_tracks(tracks, &expected) {
            return Err(format!(
                "stale materialized sequence instance '{}' for canonical source '{id}'",
                c.id
            ));
        }
    }
    {
        let mut verified = Proof {
            format,
            used_assets,
            sources: bin
                .iter()
                .map(|(k, v)| (k.clone(), Arc::downgrade(v)))
                .collect(),
            ..Default::default()
        };
        fn mark(ts: &[Track], m: &mut HashMap<String, std::sync::Weak<Clip>>) {
            for c in ts.iter().flat_map(|t| &t.clips) {
                if let Source::Precomp {
                    sequence_id,
                    tracks,
                    ..
                } = &c.source
                {
                    if sequence_id.is_some() {
                        m.insert(c.id.clone(), Arc::downgrade(c));
                    }
                    mark(tracks, m);
                }
            }
        }
        mark(&p.tracks, &mut verified.layers);
        *proof.write().unwrap_or_else(|e| e.into_inner()) = verified;
    }
    Ok(())
}
