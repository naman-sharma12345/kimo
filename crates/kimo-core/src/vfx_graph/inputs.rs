//! Named timeline inputs share rendered pictures across fan-out and
//! exposure samples. The compiled program never retains timeline pixels.
use super::{blend_frame, program, Frame, Graph, HashMap, HashSet, Value};
use crate::model::{Effect, Project};
use std::collections::BTreeMap;
use std::sync::Arc;

pub(super) type Pictures = HashMap<String, Arc<Frame>>;

pub(crate) fn bind(
    project: &Project,
    owner: &str,
    g: &Graph,
    args: &Value,
    strings: &mut BTreeMap<String, String>,
) -> Result<(), String> {
    let bindings = args
        .get("clip_inputs")
        .map(|v| {
            v.as_object()
                .ok_or("clip_inputs must be a map of input node ids to clip ids")
        })
        .transpose()?;
    let slots: HashSet<&str> = g
        .nodes
        .iter()
        .filter(|n| n.kind == "input")
        .map(|n| n.id.as_str())
        .collect();
    if let Some(map) = bindings {
        for name in map.keys() {
            if !slots.contains(name.as_str()) {
                return Err(format!("no input node named '{name}'"));
            }
        }
    }
    for name in slots {
        let id = bindings
            .and_then(|m| m.get(name))
            .and_then(Value::as_str)
            .ok_or_else(|| format!("missing clip_inputs binding for '{name}'"))?;
        if project.find_clip(id).is_none() {
            return Err(format!("input '{name}' references missing clip '{id}'"));
        }
        strings.insert(format!("input:{name}"), id.to_owned());
    }
    if let Some(v) = args.get("hide_inputs") {
        if v.as_bool().ok_or("hide_inputs must be boolean")? {
            strings.insert("hide_inputs".into(), "1".into());
        }
    }
    super::multi_backing::validate_bind_project(project,g,strings,owner)?;
    // Check every upstream leg before storing the new wiring.
    let mut seen = HashSet::new();
    let mut todo: Vec<_> = strings
        .iter()
        .filter(|(k, _)| k.starts_with("input:") || k.as_str() == "mask_clip_id")
        .map(|(_, s)| s.clone())
        .collect();
    while let Some(id) = todo.pop() {
        if id == owner {
            return Err(format!("graph input cycle through '{owner}'"));
        }
        if !seen.insert(id.clone()) {
            continue;
        }
        if let Some(clip) = project.find_clip(&id) {
            todo.extend(crate::model::clip_refs(clip).into_iter().map(|(_, id)| id));
        }
    }
    Ok(())
}

pub(crate) fn apply_timeline(
    e: &Effect,
    f: &mut Frame,
    lt: f64,
    seed: u64,
    mut resolve: impl FnMut(&str) -> Option<Frame>,
) -> Result<(), String> {
    super::closed_form_matte::validate_wrapper(&e.strings)?;
    super::projective_roto::validate_wrapper(&e.strings)?;
    super::projective_roto::joint::validate_controls(&e.params,&e.strings)?;
    super::poisson_patch::validate_wrapper(&e.strings)?;
    super::multi_backing::validate_effect(&e.params,&e.strings)?;
    let mix = e.params.get("mix").map_or(1., |p| p.at(lt));
    if mix <= 0. {
        return Ok(());
    }
    let program = program::cached(e.strings.get("graph").ok_or("missing graph JSON")?, false)?;
    let mut frames = Pictures::new();
    let mut clips: HashMap<String, Arc<Frame>> = HashMap::new();
    let mut fetch = |id: &str| -> Result<Arc<Frame>, String> {
        if let Some(f) = clips.get(id) {
            return Ok(f.clone());
        }
        let mut picture = if id.is_empty() {
            Frame::new(f.w, f.h)
        } else {
            resolve(id).ok_or_else(|| format!("cannot render graph input clip '{id}'"))?
        };
        if (picture.w, picture.h) != (f.w, f.h) {
            return Err(format!("input '{id}' size mismatch"));
        }
        crate::render::unpremultiply(&mut picture);
        let picture = Arc::new(picture);
        clips.insert(id.to_owned(), picture.clone());
        Ok(picture)
    };
    for n in program.plan.iter().filter(|n| n.kind == "input") {
        let id = e
            .strings
            .get(&format!("input:{}", n.id))
            .ok_or_else(|| format!("missing clip_inputs binding for '{}'", n.id))?;
        frames.insert(n.id.clone(), fetch(id)?);
    }
    let mask = e
        .strings
        .get("mask_clip_id")
        .map(|id| fetch(id))
        .transpose()?;
    let mut result = program.render(
        f,
        mask.as_deref(),
        lt,
        seed,
        program::Clock::Bound(&e.params, &frames),
    )?;
    blend_frame(mix, f, &mut result);
    crate::effects::recycle(std::mem::replace(&mut f.d, result.d));
    Ok(())
}
