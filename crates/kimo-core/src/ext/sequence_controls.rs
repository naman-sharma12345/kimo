//! Authored template controls expose narrow typed targets and give each
//! timeline copy an independent value map. No direct projected layer edits.
use super::kit::*;
use crate::model::Source;
use crate::sequence::{
    self,
    controls::{self, Definition, Overrides, Value as ControlValue},
};
use std::sync::Arc;

fn rev(s: &Session, a: &Value, id: &str) -> Result<u64, String> {
    let q = s
        .project
        .editorial
        .sequences
        .get(id)
        .ok_or("no such sequence")?;
    if a.get("expected_revision")
        .is_some_and(|v| v.as_u64() != Some(q.revision))
    {
        return Err(format!(
            "stale sequence revision: current is {}",
            q.revision
        ));
    }
    Ok(q.revision)
}
fn unlocked(q: &sequence::Sequence, id: &str) -> Result<(), String> {
    let t = q
        .tracks
        .iter()
        .find(|t| t.clips.iter().any(|c| c.id == id))
        .ok_or("control target must be a direct canonical layer")?;
    if t.locked {
        return Err(format!("canonical track '{}' is locked", t.id));
    }
    Ok(())
}
fn define(s: &mut Session, a: &Value) -> Result<Value, String> {
    let id = str_arg(a, "sequence_id")?;
    let key = str_arg(a, "control_id")?;
    let revision = rev(s, a, id)?
        .checked_add(1)
        .ok_or("source revision exhausted")?;
    let def: Definition = serde_json::from_value(
        json!({"label":str_arg(a,"label")?,"target":a.get("target").ok_or("target is required")?}),
    )
    .map_err(|e| format!("invalid template control: {e}"))?;
    let q = s.project.editorial.sequences.get_mut(id).unwrap();
    unlocked(q, def.target.clip_id())?;
    if q.controls.contains_key(key) {
        return Err("template control ID already exists".into());
    }
    let default = controls::default_value(q, &def)?;
    let q = Arc::make_mut(q);
    q.controls.insert(key.into(), def);
    controls::validate_definitions(q)?;
    q.revision = revision;
    Ok(json!({"sequence_id":id,"control_id":key,"default":default,"revision":revision}))
}
fn set_default(s: &mut Session, a: &Value) -> Result<Value, String> {
    let id = str_arg(a, "sequence_id")?;
    let key = str_arg(a, "control_id")?;
    let old_revision = rev(s, a, id)?;
    let value: ControlValue =
        serde_json::from_value(a.get("value").ok_or("value is required")?.clone())
            .map_err(|e| format!("invalid template value: {e}"))?;
    let q = s.project.editorial.sequences.get_mut(id).unwrap();
    let def = q
        .controls
        .get(key)
        .ok_or("no such template control")?
        .clone();
    unlocked(q, def.target.clip_id())?;
    controls::validate_value(&def, &value)?;
    if controls::default_value(q, &def)? == value {
        return Ok(
            json!({"sequence_id":id,"control_id":key,"default":value,"revision":old_revision,"no_history":true}),
        );
    }
    let revision = old_revision
        .checked_add(1)
        .ok_or("source revision exhausted")?;
    let q = Arc::make_mut(q);
    let c = q
        .tracks
        .iter_mut()
        .flat_map(|t| &mut t.clips)
        .find(|c| c.id == def.target.clip_id())
        .ok_or("control target missing")?;
    controls::apply(Arc::make_mut(c), &def, &value)?;
    q.revision = revision;
    Ok(json!({"sequence_id":id,"control_id":key,"default":value,"revision":revision}))
}
fn set_instance(s: &mut Session, a: &Value) -> Result<Value, String> {
    let id = str_arg(a, "clip_id")?;
    let c = s
        .project
        .find_clip(id)
        .ok_or("template instance must be a top-level linked clip")?;
    let Source::Precomp {
        sequence_id: Some(source),
        overrides,
        ..
    } = &c.source
    else {
        return Err("template instance must be a top-level linked clip".into());
    };
    let source = source.clone();
    let revision = rev(s, a, &source)?;
    let track = s
        .project
        .tracks
        .iter()
        .find(|t| t.clips.iter().any(|c| c.id == id))
        .unwrap();
    if track.locked {
        return Err("destination track is locked".into());
    }
    let q = s.project.editorial.sequences.get(&source).unwrap();
    let values = a
        .get("values")
        .and_then(Value::as_object)
        .ok_or("values must be an object of control IDs to typed values or null")?;
    if values.len() > 64 {
        return Err("at most 64 template values".into());
    }
    let replace = match a.get("replace") {
        None => false,
        Some(v) => v.as_bool().ok_or("replace must be boolean")?,
    };
    let mut next: Overrides = if replace {
        Default::default()
    } else {
        overrides.clone()
    };
    for (key, v) in values {
        let def = q
            .controls
            .get(key)
            .ok_or_else(|| format!("unknown template control '{key}'"))?;
        if v.is_null() {
            next.remove(key);
            continue;
        }
        let value: ControlValue = serde_json::from_value(v.clone())
            .map_err(|e| format!("invalid template value for '{key}': {e}"))?;
        controls::validate_value(def, &value)?;
        next.insert(key.clone(), value);
    }
    if &next == overrides {
        return Ok(
            json!({"clip_id":id,"sequence_id":source,"revision":revision,"overrides":next,"no_history":true}),
        );
    }
    if let Source::Precomp { overrides, .. } = &mut s.project.find_clip_mut(id).unwrap().source {
        *overrides = next.clone();
    }
    Ok(json!({"clip_id":id,"sequence_id":source,"revision":revision,"overrides":next}))
}
fn inspect(s: &mut Session, a: &Value) -> Result<Value, String> {
    let (source, values, instance) = match (a.get("sequence_id"), a.get("clip_id")) {
        (Some(src), None) => (
            src.as_str()
                .ok_or("sequence_id must be a string")?
                .to_owned(),
            Overrides::new(),
            None,
        ),
        (None, Some(c)) => {
            let id = c.as_str().ok_or("clip_id must be a string")?;
            let c = s
                .project
                .find_clip(id)
                .ok_or("no such top-level template instance")?;
            let Source::Precomp {
                sequence_id: Some(source),
                overrides,
                ..
            } = &c.source
            else {
                return Err("clip is not a linked sequence instance".into());
            };
            (source.clone(), overrides.clone(), Some(id))
        }
        _ => return Err("provide exactly one of sequence_id or clip_id".into()),
    };
    let q = s
        .project
        .editorial
        .sequences
        .get(&source)
        .ok_or("no such sequence")?;
    controls::validate_overrides(q, &values)?;
    let mut out = vec![];
    for (key, def) in &q.controls {
        let default = controls::default_value(q, def)?;
        let effective = values.get(key).unwrap_or(&default);
        out.push(json!({"control_id":key,"label":def.label,"target":def.target,"default":default,"override":values.get(key),"effective":effective,"overridden":values.contains_key(key)}))
    }
    Ok(json!({"sequence_id":source,"clip_id":instance,"revision":q.revision,"controls":out}))
}
fn remove(s: &mut Session, a: &Value) -> Result<Value, String> {
    let id = str_arg(a, "sequence_id")?;
    let key = str_arg(a, "control_id")?;
    let revision = rev(s, a, id)?
        .checked_add(1)
        .ok_or("source revision exhausted")?;
    let q = s.project.editorial.sequences.get_mut(id).unwrap();
    let def = q.controls.get(key).ok_or("no such template control")?;
    unlocked(q, def.target.clip_id())?;
    let q = Arc::make_mut(q);
    q.controls.remove(key);
    q.revision = revision;
    // Reconciliation validates all live instance overrides against the new
    // definition; a still-used value makes the entire removal roll back.
    Ok(json!({"sequence_id":id,"removed_control":key,"revision":revision}))
}
pub fn commands() -> Vec<Command> {
    let r = || json!({"type":"integer","minimum":1});
    vec![
        Command{name:"define_sequence_control",description:"Expose a direct canonical text, color or static numeric layer/effect parameter as a reusable source control. Target identities and scalar value bounds are explicit; animated and structural targets are rejected.",mutates:true,schema:obj(vec![("sequence_id",s("canonical source")),("control_id",s("stable symbolic control ID")),("label",s("human-readable label")),("target",json!({"type":"object","description":"kind text|color|property|effect_param, clip_id; color slot; property name/min/max or effect_id/param/min/max"})),("expected_revision",r())],&["sequence_id","control_id","label","target"]),run:define},
        Command{name:"set_sequence_control_default",description:"Change the authored default of a template control and update dependent instances that have not overridden it. Explicit overrides remain independent.",mutates:true,schema:obj(vec![("sequence_id",s("canonical source")),("control_id",s("control ID")),("value",json!({"description":"typed text, number or RGB triple"})),("expected_revision",r())],&["sequence_id","control_id","value"]),run:set_default},
        Command{name:"set_sequence_instance_controls",description:"Set independent template values on a top-level linked sequence instance without altering its source or other instances. Null resets one override; replace=true resets unspecified overrides.",mutates:true,schema:obj(vec![("clip_id",s("linked top-level instance")),("values",json!({"type":"object","description":"control ID to typed value, or null to reset"})),("replace",json!({"type":"boolean"})),("expected_revision",r())],&["clip_id","values"]),run:set_instance},
        Command{name:"inspect_sequence_controls",description:"Inspect one source or linked instance's typed control definitions, authored defaults, explicit overrides and effective values.",mutates:false,schema:obj(vec![("sequence_id",s("source ID")),("clip_id",s("linked top-level instance ID"))],&[]),run:inspect},
        Command{name:"remove_sequence_control",description:"Remove a source control after its live instance overrides have been reset. Does not delete or change its canonical target layer.",mutates:true,schema:obj(vec![("sequence_id",s("canonical source")),("control_id",s("control ID")),("expected_revision",r())],&["sequence_id","control_id"]),run:remove},
    ]
}
