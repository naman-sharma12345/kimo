//! Explicit three-way named revision merge into the current canonical root.
use super::kit::*;
use crate::{
    model::Project,
    sequence::{self, merge, revisions},
};
use serde::Serialize;

#[derive(Clone, Serialize)]
struct Request {
    sequence_id: String,
    base_label: String,
    incoming_label: String,
}
fn request(s: &Session, a: &Value) -> Result<Request, String> {
    let sequence_id = str_arg(a, "sequence_id")?.to_owned();
    let base_label = str_arg(a, "base_label")?.to_owned();
    let incoming_label = str_arg(a, "incoming_label")?.to_owned();
    if base_label == incoming_label {
        return Err("base and incoming revision labels must differ".into());
    }
    let q = s
        .project
        .editorial
        .sequences
        .get(&sequence_id)
        .ok_or("no such canonical source")?;
    if a.get("expected_revision")
        .is_some_and(|r| r.as_u64() != Some(q.revision))
    {
        return Err(format!(
            "stale sequence revision: current is {}",
            q.revision
        ));
    }
    let versions = s
        .project
        .editorial
        .sequence_versions
        .get(&sequence_id)
        .ok_or("source has no named revisions")?;
    if !versions.contains_key(&base_label) || !versions.contains_key(&incoming_label) {
        return Err("both explicit base and incoming named revisions must exist".into());
    }
    Ok(Request {
        sequence_id,
        base_label,
        incoming_label,
    })
}
struct Plan {
    hash: String,
    analysis: merge::Analysis,
    global: Option<String>,
    candidate: Option<(Project, revisions::Restore)>,
}
fn make(p: &Project, r: &Request) -> Result<Plan, String> {
    revisions::validate(p)?;
    let hash = sequence::plan_state::digest(p, r, b"kimo-sequence-merge-v1")?;
    let versions = &p.editorial.sequence_versions[&r.sequence_id];
    let analysis = merge::analyze(
        p,
        &r.sequence_id,
        &versions[&r.base_label],
        &versions[&r.incoming_label],
    )?;
    let mut global = None;
    let mut candidate = None;
    if let Some(snap) = &analysis.snapshot {
        match revisions::publish_snapshot(p, &r.sequence_id, snap).and_then(|(q, r)| {
            for (i, t) in p.tracks.iter().enumerate().filter(|(_, t)| t.locked) {
                if !q.tracks.get(i).is_some_and(|other| {
                    sequence::same_tracks(std::slice::from_ref(t), std::slice::from_ref(other))
                }) {
                    return Err(format!(
                        "locked destination track '{}' would update through merged source",
                        t.id
                    ));
                }
            }
            crate::guard::check_project(&q, crate::guard::limits())?;
            Ok((q, r))
        }) {
            Ok(v) => candidate = Some(v),
            Err(e) => global = Some(e),
        }
    }
    Ok(Plan {
        hash,
        analysis,
        global,
        candidate,
    })
}
fn plan(s: &mut Session, a: &Value) -> Result<Value, String> {
    let r = request(s, a)?;
    let p = make(&s.project, &r)?;
    let candidate_revision = p.candidate.as_ref().map(|(_, v)| v.revision);
    Ok(
        json!({"admissible":p.candidate.is_some(),"plan_sha256":p.hash,"sequence_id":r.sequence_id,
        "base_label":r.base_label,"incoming_label":r.incoming_label,"current_revision":s.project.editorial.sequences[&r.sequence_id].revision,
        "candidate_revision":candidate_revision,"changed_logical_source_ids":p.analysis.changed_sources,
        "conflict_count":p.analysis.total_conflicts,"conflicts":p.analysis.conflicts,"conflicts_truncated":p.analysis.total_conflicts>p.analysis.conflicts.len(),
        "global_blocker":p.global,"forked_dependency_sources":p.candidate.as_ref().map(|(_,v)|&v.forked)}),
    )
}
fn apply(s: &mut Session, a: &Value) -> Result<Value, String> {
    let req = request(s, a)?;
    let expected = str_arg(a, "expected_plan_sha256")?;
    if expected.len() != 64
        || !expected
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    {
        return Err("expected_plan_sha256 must be the exact lowercase merge plan digest".into());
    }
    let mut p = make(&s.project, &req)?;
    if p.hash != expected {
        return Err("stale sequence revision merge plan; re-plan from the current project".into());
    }
    let (next, restore) = p.candidate.take().ok_or_else(|| {
        let detail = p
            .global
            .or_else(|| {
                p.analysis
                    .conflicts
                    .first()
                    .map(|c| format!("{}: {}", c.path, c.reason))
            })
            .unwrap_or("unknown merge conflict".into());
        format!("sequence revision merge conflicts: {detail}")
    })?;
    if !restore.unchanged {
        s.project = next;
    }
    Ok(
        json!({"applied":!restore.unchanged,"unchanged":restore.unchanged,"no_history":restore.unchanged,"sequence_id":req.sequence_id,
        "revision":restore.revision,"source_map":restore.ids,"forked_dependency_sources":restore.forked,"plan_sha256":p.hash}),
    )
}
pub fn commands() -> Vec<Command> {
    let fields = || {
        vec![
            ("sequence_id", s("canonical live root")),
            ("base_label", s("explicit common named base revision")),
            ("incoming_label", s("named incoming revision")),
            ("expected_revision", json!({"type":"integer","minimum":1})),
        ]
    };
    let mut apply_fields = fields();
    apply_fields.push(("expected_plan_sha256", s("exact digest from merge plan")));
    vec![
        Command{name:"plan_sequence_revision_merge",description:"Plan a three-way merge of an explicit saved base, the current source, and an incoming saved revision. Reports conflicting authored values, order, source identity, timing or overlap and a stale-plan digest.",mutates:false,schema:obj(fields(),&["sequence_id","base_label","incoming_label"]),run:plan},
        Command{name:"apply_sequence_revision_merge",description:"Publish a previously verified conflict-free three-way source revision merge in one undo transaction. Requires its exact plan digest and isolates changed historical descendants from unrelated source users.",mutates:true,schema:obj(apply_fields,&["sequence_id","base_label","incoming_label","expected_plan_sha256"]),run:apply},
    ]
}
