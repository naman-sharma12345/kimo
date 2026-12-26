//! Transactional editorial turnover: replace several linked source families
//! simultaneously after a deterministic, inspectable compatibility plan.
use super::kit::*;
use crate::{
    model::{Clip, Project, Source, Track},
    sequence::{self, controls, source_duration},
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    io::{self, Write},
    sync::Arc,
};

const MAX_MAPPINGS: usize = 32;
const MAX_USAGES: usize = 4096;
const MAX_DIGEST_BYTES: usize = 256 << 20;

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Mapping {
    old_sequence_id: String,
    new_sequence_id: String,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
enum Scope {
    Timeline,
    All,
}
#[derive(Clone, Debug, Serialize)]
struct Request {
    mappings: BTreeMap<String, String>,
    scope: Scope,
    instance_ids: Option<BTreeSet<String>>,
}
fn parse(p: &Project, a: &Value) -> Result<Request, String> {
    let raw = a
        .get("mappings")
        .and_then(Value::as_array)
        .filter(|v| !v.is_empty() && v.len() <= MAX_MAPPINGS)
        .ok_or("mappings must contain 1..32 source pairs")?;
    let mut mappings = BTreeMap::new();
    for m in raw {
        let pair: Mapping = serde_json::from_value(m.clone())
            .map_err(|e| format!("invalid conform mapping: {e}"))?;
        if pair.old_sequence_id == pair.new_sequence_id {
            return Err("conform source and destination must differ".into());
        }
        if !p.editorial.sequences.contains_key(&pair.old_sequence_id)
            || !p.editorial.sequences.contains_key(&pair.new_sequence_id)
        {
            return Err(format!(
                "conform mapping '{}' → '{}' needs two existing canonical sources",
                pair.old_sequence_id, pair.new_sequence_id
            ));
        }
        if mappings
            .insert(pair.old_sequence_id, pair.new_sequence_id)
            .is_some()
        {
            return Err("duplicate source mapping".into());
        }
    }
    let scope = match a.get("scope") {
        None => Scope::Timeline,
        Some(v) => match v.as_str() {
            Some("timeline") => Scope::Timeline,
            Some("all") => Scope::All,
            _ => return Err("scope must be timeline or all".into()),
        },
    };
    let instance_ids = match a.get("instance_ids") {
        None => None,
        Some(v) => {
            if scope == Scope::All {
                return Err("explicit instance_ids applies only to timeline conform".into());
            }
            let ids = v
                .as_array()
                .filter(|v| !v.is_empty() && v.len() <= MAX_USAGES)
                .ok_or("instance_ids must contain 1..4096 linked timeline IDs")?;
            let mut set = BTreeSet::new();
            for id in ids {
                let id = id
                    .as_str()
                    .filter(|s| !s.is_empty())
                    .ok_or("instance_ids must be strings")?;
                if !set.insert(id.to_owned()) {
                    return Err("duplicate selected instance ID".into());
                }
            }
            Some(set)
        }
    };
    Ok(Request {
        mappings,
        scope,
        instance_ids,
    })
}
struct DigestWriter {
    hash: crate::deps::Sha256,
    n: usize,
}
impl Write for DigestWriter {
    fn write(&mut self, b: &[u8]) -> io::Result<usize> {
        let before = self.n;
        self.n = self
            .n
            .checked_add(b.len())
            .ok_or_else(|| io::Error::other("conform digest input overflow"))?;
        if self.n > MAX_DIGEST_BYTES {
            return Err(io::Error::other(
                "conform plan state exceeds 256 MiB digest budget",
            ));
        }
        if self.n / (1 << 20) != before / (1 << 20) {
            crate::guard::check()
        }
        self.hash.update(b);
        Ok(b.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}
fn digest(p: &Project, request: &Request) -> Result<String, String> {
    let mut w = DigestWriter {
        hash: crate::deps::Sha256::new(),
        n: 0,
    };
    w.write_all(b"kimo-sequence-conform-v1\0")
        .map_err(|e| e.to_string())?;
    serde_json::to_writer(&mut w, request).map_err(|e| e.to_string())?;
    w.write_all(b"\0").map_err(|e| e.to_string())?;
    serde_json::to_writer(&mut w, p).map_err(|e| e.to_string())?;
    w.write_all(&p.next_id.to_le_bytes())
        .map_err(|e| e.to_string())?;
    if let Some(dir) = &p.base_dir {
        w.write_all(dir.to_string_lossy().as_bytes())
            .map_err(|e| e.to_string())?;
    }
    Ok(w.hash.finish_hex())
}
#[derive(Clone, Debug, Serialize)]
struct Usage {
    scope: &'static str,
    parent_sequence_id: Option<String>,
    track_id: String,
    clip_id: String,
    old_sequence_id: String,
    new_sequence_id: String,
    old_revision_before_plan: u64,
    replacement_revision_before_plan: u64,
    embedded_group_ids: Vec<String>,
    local_timeline_start: f64,
    duration: f64,
    speed: f64,
    picture_in: f64,
    picture_out: Option<f64>,
    audio_in: f64,
    audio_out: Option<f64>,
    replacement_duration: f64,
    overridden_controls: Vec<String>,
    reasons: Vec<String>,
}
struct Builder<'a> {
    p: &'a Project,
    req: &'a Request,
    durations: BTreeMap<String, f64>,
    seen: BTreeSet<String>,
    usages: Vec<Usage>,
}
impl Builder<'_> {
    fn usage(
        &mut self,
        c: &Clip,
        track: &Track,
        owner: Option<&str>,
        containers: &[String],
        from: &str,
        to: &str,
        locked: bool,
        values: &controls::Overrides,
    ) -> Result<bool, String> {
        if self.usages.len() >= MAX_USAGES {
            return Err("conform exceeds 4096 uses; choose a smaller explicit scope".into());
        }
        crate::guard::check();
        let old = &self.p.editorial.sequences[from];
        let new = &self.p.editorial.sequences[to];
        let end = self.durations[to];
        let (aud, _) = crate::audio::audio_view(c);
        let mut row = Usage {
            scope: if owner.is_some() {
                "canonical_source"
            } else {
                "timeline"
            },
            parent_sequence_id: owner.map(str::to_owned),
            track_id: track.id.clone(),
            clip_id: c.id.clone(),
            old_sequence_id: from.into(),
            new_sequence_id: to.into(),
            old_revision_before_plan: old.revision,
            replacement_revision_before_plan: new.revision,
            embedded_group_ids: containers.to_vec(),
            local_timeline_start: c.start,
            duration: c.duration,
            speed: c.speed,
            picture_in: c.in_point,
            picture_out: None,
            audio_in: aud.in_point,
            audio_out: None,
            replacement_duration: end,
            overridden_controls: values.keys().cloned().collect(),
            reasons: vec![],
        };
        if locked {
            row.reasons
                .push("destination or containing track is locked".into());
        }
        match crate::nested_clock::ForwardClock::from_clip(c) {
            Ok(clock) => {
                let picture_out = clock.source_at(c.duration);
                let audio_out = aud.in_point + aud.duration * aud.speed;
                row.picture_out = Some(picture_out);
                if audio_out.is_finite() {
                    row.audio_out = Some(audio_out)
                }
                if picture_out > end + 1e-9
                    || !audio_out.is_finite()
                    || aud.in_point < 0.
                    || audio_out > end + 1e-9
                {
                    row.reasons.push(
                        "replacement source is too short for the existing picture/audio interval"
                            .into(),
                    )
                }
            }
            Err(e) => row.reasons.push(e),
        }
        if let Err(e) = controls::validate_overrides(new, values) {
            row.reasons.push(e)
        } else {
            for key in values.keys() {
                if let Err(e) = controls::compatible(old, new, key, false) {
                    row.reasons.push(e);
                }
            }
        }
        let ready = row.reasons.is_empty();
        if owner.is_none() {
            self.seen.insert(c.id.clone());
        }
        self.usages.push(row);
        Ok(ready)
    }
    /// Explicit mapping pairs operate on the original reference graph. Newly
    /// assigned target IDs are never reinterpreted as another mapping's source.
    /// Authored canonical children have empty projections; timeline traversal
    /// skips linked projections and visits ordinary embedded scopes only.
    fn tracks(
        &mut self,
        ts: &[Track],
        owner: Option<&str>,
        containers: &[String],
        ancestor_locked: bool,
        depth: usize,
    ) -> Result<(Vec<Track>, bool), String> {
        if depth > sequence::DEPTH {
            return Err("conform nesting exceeds supported depth".into());
        }
        let mut out = ts.to_vec();
        let mut changed = false;
        for (orig, track) in ts.iter().zip(&mut out) {
            let locked = ancestor_locked || orig.locked;
            for (src, c) in orig.clips.iter().zip(&mut track.clips) {
                match &src.source {
                    Source::Precomp {
                        sequence_id: Some(from),
                        overrides,
                        ..
                    } => {
                        let selected = owner.is_some()
                            || self
                                .req
                                .instance_ids
                                .as_ref()
                                .is_none_or(|ids| ids.contains(&src.id));
                        if selected {
                            if let Some(to) = self.req.mappings.get(from) {
                                // Borrow independent request text before the mutable
                                // report operation; no chained replacement.
                                let to = to.clone();
                                if self.usage(
                                    src, orig, owner, containers, from, &to, locked, overrides,
                                )? {
                                    if let Source::Precomp {
                                        sequence_id,
                                        tracks,
                                        ..
                                    } = &mut Arc::make_mut(c).source
                                    {
                                        *sequence_id = Some(to);
                                        tracks.clear();
                                    }
                                    changed = true;
                                }
                            }
                        }
                    }
                    Source::Precomp {
                        sequence_id: None,
                        tracks,
                        ..
                    } => {
                        let mut path = containers.to_vec();
                        path.push(src.id.clone());
                        let (nested, dirty) =
                            self.tracks(tracks, owner, &path, locked, depth + 1)?;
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
        }
        Ok((out, changed))
    }
}
struct Plan {
    hash: String,
    usages: Vec<Usage>,
    global: Vec<String>,
    changed: BTreeMap<String, (u64, u64)>,
    unused: Vec<String>,
    graph_validation: &'static str,
    candidate: Option<Project>,
}
impl Plan {
    fn report(&self, request: &Request, offset: usize, limit: usize) -> Value {
        let blocked = self.usages.iter().filter(|x| !x.reasons.is_empty()).count();
        json!({"admissible":self.candidate.is_some(),"plan_sha256":self.hash,
            "scope":request.scope,"mappings":request.mappings,"instance_ids":request.instance_ids,
            "usage_total":self.usages.len(),"blocked_usages":blocked,"global_blockers":self.global,"graph_validation":self.graph_validation,
            "changed_canonical_sources":self.changed.iter().map(|(id,(before,after))|json!({"sequence_id":id,"previous_revision":before,"candidate_revision":after})).collect::<Vec<_>>(),
            "unused_mapping_sources":self.unused,"offset":offset,"limit":limit,
            "truncated":offset.saturating_add(limit)<self.usages.len(),
            "usages":self.usages.iter().skip(offset).take(limit).collect::<Vec<_>>()})
    }
}
fn make_plan(p: &Project, req: &Request) -> Result<Plan, String> {
    sequence::validate_snapshot(p)?;
    let hash = digest(p, req)?;
    let mut builder = Builder {
        p,
        req,
        durations: req
            .mappings
            .values()
            .map(|id| {
                (
                    id.clone(),
                    source_duration(&p.editorial.sequences[id].tracks),
                )
            })
            .collect(),
        seen: BTreeSet::new(),
        usages: vec![],
    };
    let mut candidate = p.clone();
    let mut global = vec![];
    let mut changed = BTreeMap::new();
    let (tracks, _) = builder.tracks(&p.tracks, None, &[], false, 0)?;
    candidate.tracks = tracks;
    if req.scope == Scope::All {
        for (id, def) in &p.editorial.sequences {
            let (tracks, dirty) = builder.tracks(&def.tracks, Some(id), &[], false, 0)?;
            if dirty {
                let Some(revision) = def.revision.checked_add(1) else {
                    global.push(format!("canonical source '{id}' revision exhausted"));
                    continue;
                };
                let q = Arc::make_mut(candidate.editorial.sequences.get_mut(id).unwrap());
                q.tracks = tracks;
                q.revision = revision;
                changed.insert(id.clone(), (def.revision, revision));
            }
        }
    }
    if let Some(want) = &req.instance_ids {
        let missing = want.difference(&builder.seen).collect::<Vec<_>>();
        if !missing.is_empty() {
            global.push(format!("{} selected instance IDs not matched to the requested timeline source mappings: {:?}",missing.len(),&missing[..missing.len().min(64)]))
        }
    }
    if builder.usages.is_empty() {
        global.push("no linked instances match the selected conform scope".into());
    }
    let used: BTreeSet<_> = builder
        .usages
        .iter()
        .map(|r| r.old_sequence_id.as_str())
        .collect();
    let unused = req
        .mappings
        .keys()
        .filter(|k| !used.contains(k.as_str()))
        .cloned()
        .collect();
    let blocked = builder.usages.iter().any(|r| !r.reasons.is_empty());
    let mut graph_validation = "not_run_due_to_usage_or_selection_conflicts";
    if !blocked && global.is_empty() {
        let check = (|| -> Result<(), String> {
            sequence::reconcile(p, &mut candidate, "sequence_refresh")?;
            for (i, t) in p.tracks.iter().enumerate().filter(|(_, t)| t.locked) {
                if !candidate.tracks.get(i).is_some_and(|new| {
                    sequence::same_tracks(std::slice::from_ref(t), std::slice::from_ref(new))
                }) {
                    return Err(format!(
                        "locked destination track '{}' would update through a dependent source",
                        t.id
                    ));
                }
            }
            sequence::revisions::check_discarded_bindings(p, &candidate)?;
            crate::guard::check_project(&candidate, crate::guard::limits())?;
            Ok(())
        })();
        if let Err(e) = check {
            global.push(e);
            graph_validation = "failed";
        } else {
            graph_validation = "passed";
        }
    }
    Ok(Plan {
        hash,
        usages: builder.usages,
        changed,
        unused,
        graph_validation,
        candidate: (!blocked && global.is_empty()).then_some(candidate),
        global,
    })
}
fn page(a: &Value, key: &str, default: usize, max: usize) -> Result<usize, String> {
    match a.get(key) {
        None => Ok(default),
        Some(v) => v
            .as_u64()
            .filter(|x| *x <= max as u64)
            .map(|x| x as usize)
            .ok_or_else(|| format!("{key} must be an integer 0..{max}")),
    }
}
fn plan(s: &mut Session, a: &Value) -> Result<Value, String> {
    let req = parse(&s.project, a)?;
    let offset = page(a, "offset", 0, MAX_USAGES)?;
    let limit = page(a, "limit", 256, 1024)?;
    if limit == 0 {
        return Err("limit must be at least 1".into());
    }
    let p = make_plan(&s.project, &req)?;
    Ok(p.report(&req, offset, limit))
}
fn apply(s: &mut Session, a: &Value) -> Result<Value, String> {
    let req = parse(&s.project, a)?;
    let expected = str_arg(a, "expected_plan_sha256")?;
    if expected.len() != 64
        || !expected
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    {
        return Err("expected_plan_sha256 must be the exact lowercase plan digest".into());
    }
    let mut p = make_plan(&s.project, &req)?;
    if expected != p.hash {
        return Err("stale sequence conform plan; re-plan from the current project".into());
    }
    let candidate = p.candidate.take().ok_or_else(|| {
        let blocked = p
            .usages
            .iter()
            .filter(|x| !x.reasons.is_empty())
            .map(|x| format!("{}: {}", x.clip_id, x.reasons.join("; ")))
            .take(10)
            .collect::<Vec<_>>();
        format!(
            "sequence conform conflicts: {}",
            p.global
                .iter()
                .cloned()
                .chain(blocked)
                .collect::<Vec<_>>()
                .join("; ")
        )
    })?;
    let n = p.usages.len();
    let sources = p.changed.len();
    s.project = candidate;
    Ok(
        json!({"applied":true,"plan_sha256":p.hash,"conformed_uses":n,"changed_canonical_sources":sources,"source_revisions":p.changed,"unused_mapping_sources":p.unused}),
    )
}
pub fn commands() -> Vec<Command> {
    let fields = || {
        vec![
            (
                "mappings",
                json!({"type":"array","minItems":1,"maxItems":32,"items":{"type":"object","properties":{"old_sequence_id":{"type":"string"},"new_sequence_id":{"type":"string"}},"required":["old_sequence_id","new_sequence_id"]}}),
            ),
            (
                "scope",
                json!({"type":"string","enum":["timeline","all"],"description":"timeline linked uses only, or explicitly all timeline and canonical definitions"}),
            ),
            (
                "instance_ids",
                json!({"type":"array","items":{"type":"string"},"description":"optional selected linked timeline instance IDs; timeline scope only"}),
            ),
        ]
    };
    let mut preview = fields();
    preview.extend([
        ("offset", json!({"type":"integer","minimum":0})),
        (
            "limit",
            json!({"type":"integer","minimum":1,"maximum":1024}),
        ),
    ]);
    let mut commit = fields();
    commit.push((
        "expected_plan_sha256",
        s("exact digest returned by plan_sequence_conform"),
    ));
    vec![
        Command{name:"plan_sequence_conform",description:"Plan simultaneous replacement of multiple linked source sequences without changing their existing trim geometry. Reports usage-level and graph-wide conflicts, affected source revisions and an exact stale-plan digest.",mutates:false,schema:obj(preview,&["mappings"]),run:plan},
        Command{name:"apply_sequence_conform",description:"Apply a previously verified multi-source conform plan atomically, preserving instance edit geometry and template values. Requires its exact digest; rejects stale plans, locks, graph cycles, incompatible source bounds or lost bindings.",mutates:true,schema:obj(commit,&["mappings","expected_plan_sha256"]),run:apply},
    ]
}
