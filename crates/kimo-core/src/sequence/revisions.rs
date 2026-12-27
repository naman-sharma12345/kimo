//! Named canonical editorial versions: a bounded full source DAG snapshot,
//! independent of the session-wide undo stack. A restore publishes one root
//! and forks historical descendants instead of changing other users of them.
use super::{charge, link, same_tracks, source_duration, Bin, Sequence, MAX_NODES};
use crate::model::{Clip, Project, Source, Track};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet, HashSet},
    io::{self, Write},
    sync::Arc,
};

const MAX_PER_SOURCE: usize = 16;
const MAX_VERSIONS: usize = 128;
const MAX_BYTES: usize = 64 << 20;
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SavedRevision {
    pub sources: Bin,
}
pub type Registry = BTreeMap<String, BTreeMap<String, Arc<SavedRevision>>>;
/// A weak content proof makes ordinary edits independent of frozen DAG size.
#[derive(Debug, Default)]
pub(crate) struct Proof {
    format: (u32, u32, u64),
    frozen: BTreeMap<(String, String), std::sync::Weak<SavedRevision>>,
    assets: HashSet<String>,
}

pub(crate) fn valid_label(label: &str) -> bool {
    !label.is_empty()
        && label.len() <= 128
        && label.trim() == label
        && !label.chars().any(char::is_control)
}
fn refs(ts: &[Track], out: &mut BTreeSet<String>) {
    for c in ts.iter().flat_map(|t| &t.clips) {
        match &c.source {
            Source::Precomp {
                sequence_id: Some(id),
                ..
            } => {
                out.insert(id.clone());
            }
            Source::Precomp {
                sequence_id: None,
                tracks,
                ..
            } => refs(tracks, out),
            _ => {}
        }
    }
}
fn reachable(bin: &Bin, root: &str) -> Result<BTreeSet<String>, String> {
    let mut found = BTreeSet::new();
    let mut todo = vec![root.to_owned()];
    while let Some(id) = todo.pop() {
        if !found.insert(id.clone()) {
            continue;
        }
        let q = bin
            .get(&id)
            .ok_or_else(|| format!("missing source revision dependency '{id}'"))?;
        let mut out = BTreeSet::new();
        refs(&q.tracks, &mut out);
        todo.extend(out);
    }
    Ok(found)
}
pub(crate) fn capture(p: &Project, root: &str) -> Result<SavedRevision, String> {
    super::validate_snapshot(p)?;
    let bin = &p.editorial.sequences;
    Ok(SavedRevision {
        sources: reachable(bin, root)?
            .into_iter()
            .map(|id| {
                let def = bin[&id].clone();
                (id, def)
            })
            .collect(),
    })
}
fn charge_tracks(ts: &[Track], budget: &mut usize, depth: usize) -> Result<(), String> {
    if depth > super::DEPTH {
        return Err("saved sequence revision nesting exceeds limit".into());
    }
    charge(ts.len(), budget)?;
    for t in ts {
        charge(t.clips.len(), budget)?;
        for c in &t.clips {
            if let Source::Precomp {
                sequence_id: None,
                tracks,
                ..
            } = &c.source
            {
                charge_tracks(tracks, budget, depth + 1)?;
            }
        }
    }
    Ok(())
}
/// Every persisted version must preserve a complete, locally valid DAG and
/// all media IDs. This also keeps an otherwise-unused original in the pool.
pub(crate) fn validate(p: &Project) -> Result<(), String> {
    let reg = &p.editorial.sequence_versions;
    if reg.is_empty() {
        return Ok(());
    }
    let format = (p.width, p.height, p.fps.to_bits());
    let proof = p
        .editorial
        .sequence_versions_proof
        .get_or_init(Default::default);
    {
        let seen = proof.read().unwrap_or_else(|e| e.into_inner());
        if seen.format == format
            && seen.assets.iter().all(|id| p.assets.contains_key(id))
            && reg.values().map(|v| v.len()).sum::<usize>() == seen.frozen.len()
            && reg.iter().all(|(owner, versions)| {
                p.editorial.sequences.contains_key(owner)
                    && !versions.is_empty()
                    && versions.len() <= MAX_PER_SOURCE
                    && versions.iter().all(|(label, v)| {
                        seen.frozen
                            .get(&(owner.clone(), label.clone()))
                            .is_some_and(|old| old.ptr_eq(&Arc::downgrade(v)))
                    })
            })
        {
            return Ok(());
        }
    }
    let mut verified = Proof {
        format,
        ..Default::default()
    };
    let mut count = 0usize;
    let mut available = MAX_NODES;
    for (owner, versions) in reg {
        if !p.editorial.sequences.contains_key(owner)
            || versions.is_empty()
            || versions.len() > MAX_PER_SOURCE
        {
            return Err(format!("invalid saved sequence versions for '{owner}'"));
        }
        count = count
            .checked_add(versions.len())
            .ok_or("saved version count overflow")?;
        if count > MAX_VERSIONS {
            return Err("at most 128 saved sequence revisions per project".into());
        }
        for (label, v) in versions {
            crate::guard::check();
            if !valid_label(label) || v.sources.is_empty() || v.sources.len() > 256 {
                return Err(format!("invalid saved sequence revision '{owner}/{label}'"));
            }
            for q in v.sources.values() {
                if q.revision == 0 {
                    return Err("saved source revision cannot be zero".into());
                }
                charge(1, &mut available)?;
                charge_tracks(&q.tracks, &mut available, 0)?;
            }
            verified
                .assets
                .extend(super::validate_definitions(p, &v.sources)?);
            verified
                .frozen
                .insert((owner.clone(), label.clone()), Arc::downgrade(v));
            if reachable(&v.sources, owner)?.len() != v.sources.len() {
                return Err(format!(
                    "saved sequence revision '{owner}/{label}' is not an exact dependency closure"
                ));
            }
        }
    }
    *proof.write().unwrap_or_else(|e| e.into_inner()) = verified;
    Ok(())
}
struct Counter {
    n: usize,
}
impl Write for Counter {
    fn write(&mut self, b: &[u8]) -> io::Result<usize> {
        self.n = self
            .n
            .checked_add(b.len())
            .ok_or_else(|| io::Error::other("saved revision size overflow"))?;
        if self.n / (1 << 20) != self.n.saturating_sub(b.len()) / (1 << 20) {
            crate::guard::check();
        }
        if self.n > MAX_BYTES {
            return Err(io::Error::other(
                "saved sequence revisions exceed 64 MiB encoded budget",
            ));
        }
        Ok(b.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}
pub(crate) fn validate_persisted(p: &Project) -> Result<(), String> {
    validate(p)?;
    if !p.editorial.sequence_versions.is_empty() {
        serde_json::to_writer(&mut Counter { n: 0 }, &p.editorial.sequence_versions)
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}
pub(crate) fn has_external_paths(p: &Project) -> bool {
    p.editorial
        .sequence_versions
        .values()
        .flat_map(|vs| vs.values())
        .flat_map(|v| v.sources.values())
        .any(|q| {
            let scope = Project {
                tracks: q.tracks.clone(),
                ..Default::default()
            };
            !scope.external_refs().is_empty()
        })
}

fn check_instance(c: &Clip, root: &str, end: f64) -> Result<(), String> {
    if link(c) == Some(root) {
        let clk = crate::nested_clock::ForwardClock::from_clip(c)?;
        let (aud, _) = crate::audio::audio_view(c);
        if clk.source_at(c.duration) > end + 1e-9
            || aud.in_point < 0.
            || aud.in_point + aud.duration * aud.speed > end + 1e-9
        {
            return Err(format!(
                "saved source is too short for existing picture/audio interval on '{}'",
                c.id
            ));
        }
    }
    Ok(())
}
fn check_live_refs(ts: &[Track], root: &str, end: f64) -> Result<(), String> {
    for c in ts.iter().flat_map(|t| &t.clips) {
        check_instance(c, root, end)?;
        if let Source::Precomp {
            sequence_id: None,
            tracks,
            ..
        } = &c.source
        {
            check_live_refs(tracks, root, end)?;
        }
    }
    Ok(())
}
/// Rebind canonical sequence references only. Every local track/clip identity
/// remains exactly as authored, including local mask/effect/parent drivers.
pub(crate) fn remap_refs(
    ts: &[Track],
    ids: &BTreeMap<String, String>,
) -> Result<Vec<Track>, String> {
    fn rec(ts: &[Track], ids: &BTreeMap<String, String>) -> Result<(Vec<Track>, bool), String> {
        let mut out = ts.to_vec();
        let mut changed = false;
        for c in out.iter_mut().flat_map(|t| &mut t.clips) {
            match &c.source {
                Source::Precomp {
                    sequence_id: Some(id),
                    ..
                } => {
                    let new = ids.get(id).ok_or("restore plan missing a dependency")?;
                    if id != new {
                        if let Source::Precomp {
                            sequence_id: Some(id),
                            ..
                        } = &mut Arc::make_mut(c).source
                        {
                            *id = new.clone();
                        }
                        changed = true;
                    }
                }
                Source::Precomp {
                    sequence_id: None,
                    tracks,
                    ..
                } => {
                    let (nested, dirty) = rec(tracks, ids)?;
                    if dirty {
                        if let Source::Precomp { tracks, .. } = &mut Arc::make_mut(c).source {
                            *tracks = nested;
                        }
                        changed = true;
                    }
                }
                _ => {}
            }
        }
        Ok((out, changed))
    }
    Ok(rec(ts, ids)?.0)
}
fn projected(ts: &[Track], out: &mut HashSet<String>) {
    for t in ts {
        if t.id.starts_with("seqscope@") {
            out.insert(t.id.clone());
        }
        for c in &t.clips {
            if c.id.starts_with("seqscope@") {
                out.insert(c.id.clone());
            }
            if let Source::Precomp { tracks, .. } = &c.source {
                projected(tracks, out)
            }
        }
    }
}
/// Stream exact JSON string tokens (keys as well as values), rather than
/// allocate another full Value tree just to check a handful of discarded
/// projected IDs. Escaped quotes/backslashes and chunk boundaries are handled.
struct BindingScan<'a> {
    ids: &'a HashSet<String>,
    in_string: bool,
    escaped: bool,
    candidate: bool,
    token: Vec<u8>,
    found: bool,
    n: usize,
}
impl Write for BindingScan<'_> {
    fn write(&mut self, b: &[u8]) -> io::Result<usize> {
        const PREFIX: &[u8] = b"\"seqscope@";
        let previous = self.n;
        self.n = self
            .n
            .checked_add(b.len())
            .ok_or_else(|| io::Error::other("binding scan overflow"))?;
        if self.n > 256 << 20 {
            return Err(io::Error::other("live binding scan exceeds 256 MiB budget"));
        }
        if previous / (1 << 20) != self.n / (1 << 20) {
            crate::guard::check()
        }
        for &v in b {
            if !self.in_string {
                if v == b'"' {
                    self.in_string = true;
                    self.candidate = true;
                    self.escaped = false;
                    self.token.clear();
                    self.token.push(v);
                }
                continue;
            }
            if self.candidate {
                if self.token.len() >= super::MAX_ID * 6 + 2 {
                    self.candidate = false;
                    self.token.clear();
                } else {
                    self.token.push(v);
                    if self.token.len() <= PREFIX.len() && !PREFIX.starts_with(&self.token) {
                        self.candidate = false;
                        self.token.clear();
                    }
                }
            }
            if self.escaped {
                self.escaped = false;
                continue;
            }
            if v == b'\\' {
                self.escaped = true;
                continue;
            }
            if v == b'"' {
                if self.candidate
                    && serde_json::from_slice::<String>(&self.token)
                        .is_ok_and(|s| self.ids.contains(&s))
                {
                    self.found = true;
                    return Err(io::Error::other("discarded projected reference"));
                }
                self.in_string = false;
                self.token.clear();
            }
        }
        Ok(b.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}
pub(crate) fn check_discarded_bindings(p: &Project, next: &Project) -> Result<(), String> {
    let mut discarded = HashSet::new();
    let mut kept = HashSet::new();
    projected(&p.tracks, &mut discarded);
    projected(&next.tracks, &mut kept);
    discarded.retain(|id| !kept.contains(id));
    if !discarded.is_empty() {
        // Saved history intentionally contains historical authored identities;
        // it is not a live driver. Check every other live serialized binding.
        let mut live = next.clone();
        live.editorial.sequence_versions.clear();
        let mut scan = BindingScan {
            ids: &discarded,
            in_string: false,
            escaped: false,
            candidate: false,
            token: vec![],
            found: false,
            n: 0,
        };
        let result = serde_json::to_writer(&mut scan, &live);
        if scan.found {
            return Err(
                "sequence edit would discard a projected layer with external bindings".into(),
            );
        }
        result.map_err(|e| e.to_string())?;
    }
    Ok(())
}
#[derive(Debug)]
pub(crate) struct Restore {
    pub ids: BTreeMap<String, String>,
    pub revision: u64,
    pub forked: Vec<String>,
    pub unchanged: bool,
}
fn corresponding_tracks(saved: &[Track], now: &[Track], pairs: &mut Vec<(String, String)>) {
    let current: BTreeMap<_, _> = now
        .iter()
        .flat_map(|t| &t.clips)
        .map(|c| (c.id.as_str(), c))
        .collect();
    for c in saved.iter().flat_map(|t| &t.clips) {
        let Some(other) = current.get(c.id.as_str()) else {
            continue;
        };
        match (&c.source, &other.source) {
            (
                Source::Precomp {
                    sequence_id: Some(a),
                    ..
                },
                Source::Precomp {
                    sequence_id: Some(b),
                    ..
                },
            ) => pairs.push((a.clone(), b.clone())),
            (
                Source::Precomp {
                    sequence_id: None,
                    tracks: a,
                    ..
                },
                Source::Precomp {
                    sequence_id: None,
                    tracks: b,
                    ..
                },
            ) => corresponding_tracks(a, b, pairs),
            _ => {}
        }
    }
}
fn correspondence(
    saved: &Bin,
    now: &Bin,
    root: &str,
) -> Result<BTreeMap<String, BTreeSet<String>>, String> {
    let mut found = BTreeSet::new();
    let mut todo = vec![(root.to_owned(), root.to_owned())];
    let mut candidates: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    let mut budget = MAX_NODES;
    while let Some((a, b)) = todo.pop() {
        if !found.insert((a.clone(), b.clone())) {
            continue;
        }
        charge(1, &mut budget)?;
        let (Some(x), Some(y)) = (saved.get(&a), now.get(&b)) else {
            continue;
        };
        candidates.entry(a).or_default().insert(b);
        let mut more = vec![];
        corresponding_tracks(&x.tracks, &y.tracks, &mut more);
        charge(more.len(), &mut budget)?;
        todo.extend(more);
    }
    Ok(candidates)
}
fn visit(
    id: &str,
    root: &str,
    version: &SavedRevision,
    p: &mut Project,
    ids: &mut BTreeMap<String, String>,
    forked: &mut Vec<String>,
    candidates: &BTreeMap<String, BTreeSet<String>>,
) -> Result<(), String> {
    if ids.contains_key(id) {
        return Ok(());
    }
    let q = version
        .sources
        .get(id)
        .ok_or("saved revision dependency missing")?;
    let mut children = BTreeSet::new();
    refs(&q.tracks, &mut children);
    for child in children {
        visit(&child, root, version, p, ids, forked, candidates)?;
    }
    if id == root {
        // Root identity intentionally stays live; the caller publishes a
        // single new monotonic revision after checking its track locks.
        ids.insert(id.into(), id.into());
        return Ok(());
    }
    let tracks = remap_refs(&q.tracks, ids)?;
    if let Some(reuse) = std::iter::once(id)
        .chain(
            candidates
                .get(id)
                .into_iter()
                .flat_map(|set| set.iter().map(String::as_str)),
        )
        .find(|k| {
            p.editorial.sequences.get(*k).is_some_and(|now| {
                now.name == q.name
                    && now.width == q.width
                    && now.height == q.height
                    && now.fps == q.fps
                    && now.controls == q.controls
                    && same_tracks(&now.tracks, &tracks)
            })
        })
    {
        ids.insert(id.into(), reuse.into());
    } else {
        let new = p.gen_id("sequence");
        p.editorial.sequences.insert(
            new.clone(),
            Arc::new(Sequence {
                name: q.name.clone(),
                revision: 1,
                width: q.width,
                height: q.height,
                fps: q.fps,
                tracks,
                controls: q.controls.clone(),
            }),
        );
        ids.insert(id.into(), new.clone());
        forked.push(new);
    }
    Ok(())
}
pub(crate) fn restore(p: &Project, root: &str, label: &str) -> Result<(Project, Restore), String> {
    let saved = p
        .editorial
        .sequence_versions
        .get(root)
        .and_then(|v| v.get(label))
        .ok_or("no such saved sequence revision")?;
    publish_snapshot(p, root, saved)
}
/// Publish a previously saved or independently validated candidate source DAG
/// with exactly the same isolation, locks, source bounds and projected binding
/// checks. No history record is inserted here: the caller owns the transaction.
pub(crate) fn publish_snapshot(
    p: &Project,
    root: &str,
    saved: &SavedRevision,
) -> Result<(Project, Restore), String> {
    super::validate_snapshot(p)?;
    validate(p)?;
    super::validate_definitions(p, &saved.sources)?;
    if reachable(&saved.sources, root)?.len() != saved.sources.len() {
        return Err("candidate source revision is not a complete exact dependency closure".into());
    }
    let now = p.editorial.sequences.get(root).ok_or("no such sequence")?;
    let old = saved.sources.get(root).ok_or("saved root missing")?;
    if now.fps != old.fps || now.width != old.width || now.height != old.height {
        return Err("source revision cannot change its authored canvas/cadence; use explicit source replacement/conform".into());
    }
    let end = source_duration(&old.tracks);
    check_live_refs(&p.tracks, root, end)?;
    for q in p.editorial.sequences.values() {
        check_live_refs(&q.tracks, root, end)?;
    }
    // The source snapshot might predate a later linked track edit. A locked
    // canonical track cannot be undone implicitly by a version restore.
    let mut next = p.clone();
    let mut ids = BTreeMap::new();
    let mut forked = vec![];
    let candidates = correspondence(&saved.sources, &p.editorial.sequences, root)?;
    visit(
        root,
        root,
        saved,
        &mut next,
        &mut ids,
        &mut forked,
        &candidates,
    )?;
    let tracks = remap_refs(&old.tracks, &ids)?;
    for (i, track) in now.tracks.iter().enumerate().filter(|(_, t)| t.locked) {
        if !tracks.get(i).is_some_and(|t| {
            t.id == track.id && same_tracks(std::slice::from_ref(t), std::slice::from_ref(track))
        }) {
            return Err(format!("canonical track '{}' is locked", track.id));
        }
    }
    if now.name == old.name
        && now.controls == old.controls
        && same_tracks(&now.tracks, &tracks)
        && forked.is_empty()
    {
        return Ok((
            next,
            Restore {
                ids,
                revision: now.revision,
                forked,
                unchanged: true,
            },
        ));
    }
    let revision = now
        .revision
        .checked_add(1)
        .ok_or("source revision exhausted")?;
    next.editorial.sequences.insert(
        root.into(),
        Arc::new(Sequence {
            name: old.name.clone(),
            revision,
            width: old.width,
            height: old.height,
            fps: old.fps,
            tracks,
            controls: old.controls.clone(),
        }),
    );
    super::reconcile(p, &mut next, "sequence_refresh")?;
    check_discarded_bindings(p, &next)?;
    Ok((
        next,
        Restore {
            ids,
            revision,
            forked,
            unchanged: false,
        },
    ))
}

#[cfg(test)]
mod binding_scan_tests {
    use super::{BindingScan, HashSet, Write};
    fn scan(ids: &HashSet<String>, json: &[u8]) -> bool {
        let mut s = BindingScan {
            ids,
            in_string: false,
            escaped: false,
            candidate: false,
            token: vec![],
            found: false,
            n: 0,
        };
        for chunk in json.chunks(2) {
            if s.write_all(chunk).is_err() {
                break;
            }
        }
        s.found
    }
    #[test]
    fn exact_projected_json_tokens_survive_chunk_boundaries_and_escapes() {
        let id = r#"seqscope@6:owner/c4:a"\b"#.to_owned();
        let ids = HashSet::from([id.clone()]);
        let v = serde_json::to_vec(&serde_json::json!({"tag":id})).unwrap();
        assert!(scan(&ids, &v));
        let v = serde_json::to_vec(&serde_json::json!({(id.clone()):true})).unwrap();
        assert!(scan(&ids, &v));
        let v = serde_json::to_vec(
            &serde_json::json!({"tag":format!("{id}-suffix"),"x":format!("prefix-{id}")}),
        )
        .unwrap();
        assert!(!scan(&ids, &v));
    }
}
