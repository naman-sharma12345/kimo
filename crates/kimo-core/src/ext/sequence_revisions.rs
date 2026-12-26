//! The named sequence revision bin deliberately does not rewind the whole session.
use super::kit::*;
use crate::sequence::{self, revisions, source_duration};
use std::sync::Arc;

fn ids(a: &Value) -> Result<(&str, &str), String> {
    let id = str_arg(a, "sequence_id")?;
    let label = str_arg(a, "label")?;
    if !revisions::valid_label(label) {
        return Err("revision label must be 1–128 trimmed bytes without control characters".into());
    }
    Ok((id, label))
}
fn expect(s: &Session, a: &Value, id: &str) -> Result<u64, String> {
    let r = s
        .project
        .editorial
        .sequences
        .get(id)
        .ok_or("no such sequence")?
        .revision;
    if a.get("expected_revision")
        .is_some_and(|v| v.as_u64() != Some(r))
    {
        return Err(format!("stale sequence revision: current is {r}"));
    }
    Ok(r)
}
fn save(s: &mut Session, a: &Value) -> Result<Value, String> {
    let (id, label) = ids(a)?;
    let revision = expect(s, a, id)?;
    if s.project
        .editorial
        .sequence_versions
        .get(id)
        .is_some_and(|v| v.contains_key(label))
    {
        return Err("revision label already exists; delete it explicitly before reuse".into());
    }
    let snap = revisions::capture(&s.project, id)?;
    let n = snap.sources.len();
    s.project
        .editorial
        .sequence_versions
        .entry(id.into())
        .or_default()
        .insert(label.into(), Arc::new(snap));
    revisions::validate_persisted(&s.project)?;
    Ok(json!({"sequence_id":id,"label":label,"source_revision":revision,"dependency_sources":n-1}))
}
fn list(s: &mut Session, a: &Value) -> Result<Value, String> {
    let id = str_arg(a, "sequence_id")?;
    let q = s
        .project
        .editorial
        .sequences
        .get(id)
        .ok_or("no such sequence")?;
    let entries = s.project.editorial.sequence_versions.get(id);
    if let Some(label) = a.get("label") {
        let label = label.as_str().ok_or("label must be a string")?;
        let saved = entries
            .and_then(|v| v.get(label))
            .ok_or("no such saved sequence revision")?;
        let historical = &saved.sources[id];
        let current_changed = saved
            .sources
            .iter()
            .filter_map(|(k, v)| {
                (!s.project.editorial.sequences.get(k).is_some_and(|now| {
                    now.name == v.name
                        && now.controls == v.controls
                        && sequence::same_tracks(&now.tracks, &v.tracks)
                }))
                .then_some(k)
            })
            .collect::<Vec<_>>();
        let sources=saved.sources.iter().map(|(id,q)|json!({"sequence_id":id,"name":q.name,"revision":q.revision,"duration":source_duration(&q.tracks),"track_count":q.tracks.len()})).collect::<Vec<_>>();
        let mut result = json!({"sequence_id":id,"label":label,"current_revision":q.revision,"saved_revision":historical.revision,"duration":source_duration(&historical.tracks),"changed_dependency_ids":current_changed,"sources":sources});
        if let Some(one) = a.get("inspect_source_id") {
            let one = one.as_str().ok_or("inspect_source_id must be a string")?;
            result["definition"] = json!(saved
                .sources
                .get(one)
                .ok_or("source is not in this saved revision closure")?);
        }
        return Ok(result);
    }
    if a.get("inspect_source_id").is_some() {
        return Err("inspect_source_id requires a saved label".into());
    }
    Ok(
        json!({"sequence_id":id,"current_revision":q.revision,"revisions":entries.into_iter().flat_map(|v|v.iter()).map(|(label,v)|{
        let root=&v.sources[id];
        json!({"label":label,"saved_revision":root.revision,"duration":source_duration(&root.tracks),"dependency_sources":v.sources.len()-1})
    }).collect::<Vec<_>>() }),
    )
}
fn restore(s: &mut Session, a: &Value) -> Result<Value, String> {
    let (id, label) = ids(a)?;
    expect(s, a, id)?;
    let (next, result) = revisions::restore(&s.project, id, label)?;
    if !result.unchanged {
        s.project = next;
    }
    Ok(
        json!({"sequence_id":id,"label":label,"revision":result.revision,"source_map":result.ids,"forked_dependency_sources":result.forked,"unchanged":result.unchanged,"no_history":result.unchanged}),
    )
}
fn delete(s: &mut Session, a: &Value) -> Result<Value, String> {
    let (id, label) = ids(a)?;
    expect(s, a, id)?;
    let versions = s
        .project
        .editorial
        .sequence_versions
        .get_mut(id)
        .ok_or("no such saved sequence revision")?;
    if versions.remove(label).is_none() {
        return Err("no such saved sequence revision".into());
    }
    if versions.is_empty() {
        s.project.editorial.sequence_versions.remove(id);
    }
    Ok(json!({"sequence_id":id,"deleted_label":label}))
}
pub fn commands() -> Vec<Command> {
    let rev = || json!({"type":"integer","minimum":1});
    let schema = || {
        obj(
            vec![
                ("sequence_id", s("live canonical root")),
                ("label", s("named saved revision")),
                ("expected_revision", rev()),
            ],
            &["sequence_id", "label"],
        )
    };
    vec![
        Command{name:"save_sequence_revision",description:"Save a named immutable canonical source revision and its reachable source DAG without changing live instances. Captures the authored edit, not media bytes.",mutates:true,schema:schema(),run:save},
        Command{name:"list_sequence_revisions",description:"List saved sequence revisions or inspect one historical source DAG and dependencies that changed since it was saved.",mutates:false,schema:obj(vec![("sequence_id",s("canonical source")),("label",s("optional saved revision")),("inspect_source_id",s("optional one historical source definition"))],&["sequence_id"]),run:list},
        Command{name:"restore_sequence_revision",description:"Publish a saved source revision atomically under its existing live ID and a new monotonic revision number. Forks changed historical dependencies so other sources remain unchanged; rejects incompatible trims, locks or discarded external bindings.",mutates:true,schema:schema(),run:restore},
        Command{name:"delete_sequence_revision",description:"Delete one saved source revision without modifying live instances, media or other saved revisions.",mutates:true,schema:schema(),run:delete},
    ]
}
