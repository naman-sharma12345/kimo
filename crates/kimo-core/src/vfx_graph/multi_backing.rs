//! Verified multi-backing element extraction. Solve scalar soft coverage or
//! diagonal RGB transmission from distinct actual caller-reviewed captures,
//! then enforce independent heldout closure before returning any picture.
use super::{Frame, GNode, Graph, Params, Value};
use crate::model::{Effect, Project, Source, Track};
use std::collections::{BTreeMap, BTreeSet};
mod kernel;
use kernel::{Config, Model, Output, Pair};
pub(super) const KIND: &str = "multi_backing_extract";
pub(super) const REQUIRED: &[&str] = &[
    "capture0",
    "backing0",
    "capture1",
    "backing1",
    "heldout_capture",
    "heldout_backing",
];
const MAX_PIXELS: usize = 8_388_608;

fn settings(v: &Value) -> Result<Config, String> {
    let o = v
        .as_object()
        .ok_or("multi_backing_extract params must be an object")?;
    for key in o.keys() {
        if !matches!(
            key.as_str(),
            "model"
                | "output"
                | "min_training_span"
                | "min_holdout_separation"
                | "max_training_residual"
                | "max_holdout_residual"
                | "min_positive_alpha"
        ) {
            return Err(format!(
                "multi_backing_extract unexpected parameter '{key}'"
            ));
        }
    }
    let model = match o.get("model").and_then(Value::as_str) {
        Some("scalar") => Model::Scalar,
        Some("chromatic") => Model::Chromatic,
        _ => {
            return Err("multi_backing_extract requires explicit model scalar or chromatic".into())
        }
    };
    let output=match o.get("output").and_then(Value::as_str){Some("matte")=>Output::Matte,Some("cutout")=>Output::Cutout,Some("composite")=>Output::Composite,Some("transmittance")=>Output::Transmittance,Some("associated_foreground")=>Output::AssociatedForeground,_=>return Err("multi_backing_extract requires explicit output matte, cutout, composite, transmittance or associated_foreground".into())};
    if model == Model::Chromatic && matches!(output, Output::Matte | Output::Cutout) {
        return Err("chromatic transmission is not scalar alpha or ordinary RGBA cutout; use composite, transmittance or associated_foreground".into());
    }
    let number = |key: &str, lo: f64, hi: f64| {
        o.get(key)
            .and_then(Value::as_f64)
            .filter(|x| x.is_finite() && (lo..=hi).contains(x))
            .ok_or_else(|| {
                format!("multi_backing_extract requires explicit static {key} in {lo}..{hi}")
            })
    };
    let min_positive_alpha = if output == Output::Cutout {
        number("min_positive_alpha", 1e-6, 0.05)?
    } else {
        if o.contains_key("min_positive_alpha") {
            return Err(
                "multi_backing_extract min_positive_alpha applies only to scalar cutout".into(),
            );
        }
        0.
    };
    Ok(Config {
        model,
        output,
        min_training_span: number("min_training_span", 1e-4, 64.)?,
        min_holdout_separation: number("min_holdout_separation", 1e-4, 64.)?,
        max_training_residual: number("max_training_residual", 1e-7, 0.1)?,
        max_holdout_residual: number("max_holdout_residual", 1e-7, 0.1)?,
        min_positive_alpha,
    })
}
pub(super) fn validate(n: &GNode) -> Result<(), String> {
    let config = settings(&n.params)?;
    if REQUIRED.iter().any(|k| !n.inputs.contains_key(*k))
        || n.inputs.keys().any(|k| {
            !REQUIRED.contains(&k.as_str())
                && !matches!(k.as_str(), "capture2" | "backing2" | "target")
        })
    {
        return Err("multi_backing_extract requires exactly 2 training capture/backing pairs, optional third pair, and independent heldout capture/backing".into());
    }
    if n.inputs.contains_key("capture2") != n.inputs.contains_key("backing2") {
        return Err("multi_backing_extract optional third training pair requires both capture2 and backing2".into());
    }
    if n.inputs.contains_key("target") != (config.output == Output::Composite) {
        return Err("multi_backing_extract target input required iff output composite".into());
    }
    if n.inputs.values().collect::<BTreeSet<_>>().len() != n.inputs.len() {
        return Err("multi_backing_extract all capture, backing, heldout and target graph slots must be distinct".into());
    }
    Ok(())
}
pub(crate) fn graph_has_typed(g: &Graph) -> bool {
    g.nodes.iter().any(|n| n.kind == KIND)
}
pub(super) fn validate_graph_bindings(g: &Graph) -> Result<(), String> {
    for n in g.nodes.iter().filter(|n| n.kind == KIND) {
        validate(n)?;
        for (role, id) in &n.inputs {
            if !g.nodes.iter().any(|x| x.id == *id && x.kind == "input") {
                return Err(format!("multi_backing_extract {role} must reference its distinct direct timeline input node, not a synthesized graph branch"));
            }
        }
    }
    Ok(())
}
pub(super) fn validate_clip_bindings(
    nodes: &[GNode],
    strings: &BTreeMap<String, String>,
) -> Result<(), String> {
    for n in nodes.iter().filter(|n| n.kind == KIND) {
        let mut clips = BTreeSet::new();
        for (role, id) in &n.inputs {
            let clip = strings
                .get(&format!("input:{id}"))
                .filter(|s| !s.is_empty())
                .ok_or_else(|| {
                    format!(
                        "multi_backing_extract missing actual timeline input binding for {role}"
                    )
                })?;
            if !clips.insert(clip) {
                return Err("multi_backing_extract training, heldout, clean backings and target cannot alias the same timeline clip".into());
            }
        }
    }
    Ok(())
}
/// Inspect the declared digital input dependency graph, not just distinct
/// top-level names. A heldout plate that transitively reads a training role
/// (or vice versa) cannot serve as independent evidence. An isolated clip
/// renderer strips linked track mattes, so refuse those rather than silently
/// inspect a different image from the declared capture. This is still not
/// proof that independent physical captures were actually made.
fn validate_role_dependencies(
    p: &Project,
    tracks: &[Track],
    owner: &str,
    g: &Graph,
    strings: &BTreeMap<String, String>,
    historical: bool,
) -> Result<(), String> {
    validate_clip_bindings(&g.nodes, strings)?;
    let mut lookup = BTreeMap::new();
    let mut pending: Vec<&crate::model::Clip> = tracks
        .iter()
        .flat_map(|t| t.clips.iter().map(|c| &**c))
        .collect();
    while let Some(c) = pending.pop() {
        crate::guard::check();
        if lookup.insert(c.id.as_str(), c).is_some() {
            return Err(
                "multi_backing_extract ambiguous duplicate clip identity in input scope".into(),
            );
        }
        if lookup.len() > 32768 {
            return Err("multi_backing_extract input dependency scope exceeds 32768 clips".into());
        }
        if let Source::Precomp { tracks, .. } = &c.source {
            pending.extend(tracks.iter().flat_map(|t| t.clips.iter().map(|c| &**c)));
        }
    }
    for n in g.nodes.iter().filter(|n| n.kind == KIND) {
        let role_clips = n
            .inputs
            .iter()
            .map(|(role, id)| (role.as_str(), strings[&format!("input:{id}")].as_str()))
            .collect::<BTreeMap<_, _>>();
        let train: BTreeSet<_> = role_clips
            .iter()
            .filter_map(|(&r, &id)| (r != "target" && !r.starts_with("heldout_")).then_some(id))
            .collect();
        let held: BTreeSet<_> = role_clips
            .iter()
            .filter_map(|(&r, &id)| r.starts_with("heldout_").then_some(id))
            .collect();
        for (&role, &root) in &role_clips {
            let forbidden = if role.starts_with("heldout_") {
                Some(&train)
            } else if role == "target" {
                None
            } else {
                Some(&held)
            };
            let mut todo = vec![root.to_string()];
            let mut seen = BTreeSet::new();
            while let Some(id) = todo.pop() {
                crate::guard::check();
                if !seen.insert(id.clone()) {
                    continue;
                }
                if seen.len() > 32768 {
                    return Err(
                        "multi_backing_extract input dependency traversal exceeds scope bound"
                            .into(),
                    );
                }
                if id == owner {
                    return Err(
                        "multi_backing_extract input dependency cycle through graph owner".into(),
                    );
                }
                if forbidden.is_some_and(|f| f.contains(id.as_str())) {
                    return Err(format!("multi_backing_extract {role} has a transitive training/heldout dependency through clip '{id}'; roles must be independent"));
                }
                let c=lookup.get(id.as_str()).ok_or_else(||format!("multi_backing_extract required input/dependency '{id}' is missing from its reviewed timeline scope"))?;
                if c.mask.as_ref().is_some_and(|m| m.matte.is_some()) {
                    return Err(format!("multi_backing_extract {role} input/dependency '{id}' is track-matted; bake the actual registered plate explicitly first"));
                }
                todo.extend(
                    crate::model::clip_refs(c)
                        .into_iter()
                        .map(|(_, id)| id)
                        .filter(|id| !id.is_empty()),
                );
                if let Some(parent) = &c.parent {
                    todo.push(parent.clone());
                }
                if let Source::Precomp { tracks, .. } = &c.source {
                    todo.extend(
                        tracks
                            .iter()
                            .flat_map(|t| t.clips.iter().map(|c| c.id.clone())),
                    );
                }
                if !historical {
                    // An arbitrary expression can dynamically reference other
                    // clips; no sound/static dependency closure is available.
                    if p.expr_scripts.iter().any(|x| x.clip_id == id) {
                        return Err(format!("multi_backing_extract {role} input/dependency has live expression script; bake independently reviewed plates first"));
                    }
                    todo.extend(
                        p.links
                            .iter()
                            .filter(|x| x.clip_id == id)
                            .map(|x| x.driver_clip_id.clone()),
                    );
                    if let Some(occ) = p.occluders.get(&id) {
                        todo.push(occ.src.clone());
                    }
                    if let Some((src, _)) = crate::planar::anchor_src(&id) {
                        todo.push(src);
                    }
                }
            }
        }
    }
    Ok(())
}
/// Validate actual frames rather than just their metadata. Inputs are
/// registered by the artist as timeline rasters and sampled at the same
/// frame time. No resizing, clamping, masking or fill is done in this node.
fn registered(f: &Frame, w: usize, h: usize, role: &str) -> Result<(), String> {
    if (f.w, f.h) != (w, h) || w.checked_mul(h).and_then(|n| n.checked_mul(4)) != Some(f.d.len()) {
        return Err(format!("multi_backing_extract {role} must match full registered raster; no implicit resampling"));
    }
    for (i, p) in f.d.chunks_exact(4).enumerate() {
        if i % 32768 == 0 {
            crate::guard::check();
        }
        if p[3] != 1. || p[..3].iter().any(|v| !v.is_finite() || v.abs() > 1e6) {
            return Err(format!("multi_backing_extract {role} pixel {i} requires finite signed bounded scene-linear RGB and exactly opaque alpha"));
        }
    }
    Ok(())
}
fn rgb(f: &Frame, i: usize) -> [f32; 3] {
    [f.d[4 * i], f.d[4 * i + 1], f.d[4 * i + 2]]
}
pub(super) fn apply(
    train: &[(&Frame, &Frame)],
    held: (&Frame, &Frame),
    target: Option<&Frame>,
    params: &Value,
) -> Result<Frame, String> {
    if !crate::quality::v10() || crate::quality::managed_gamut().is_none() {
        return Err(
            "multi_backing_extract requires current managed scene-linear working space".into(),
        );
    }
    let s = settings(params)?;
    if !(2..=3).contains(&train.len()) || target.is_some() != (s.output == Output::Composite) {
        return Err("multi_backing_extract incomplete actual frame bindings".into());
    }
    let (w, h) = (train[0].0.w, train[0].0.h);
    let n = w
        .checked_mul(h)
        .filter(|&n| {
            n > 0 && n <= MAX_PIXELS && n as u64 <= crate::resource_limits::current().max_pixels
        })
        .ok_or("multi_backing_extract registered raster exceeds 8388608 pixel/session limit")?;
    for (i, (c, b)) in train.iter().enumerate() {
        registered(c, w, h, &format!("training capture {i}"))?;
        registered(b, w, h, &format!("training backing {i}"))?;
    }
    registered(held.0, w, h, "heldout capture")?;
    registered(held.1, w, h, "heldout backing")?;
    if let Some(t) = target {
        registered(t, w, h, "target backing")?;
    }
    crate::resource_limits::reserve(
        n.checked_mul(16)
            .ok_or("multi_backing_extract output size overflow")?,
    )?;
    let mut out = Frame::try_new(w, h)?;
    // Pixel-local fit and evidence gates; no unbounded unknown-band work or
    // allocated coefficient rasters. Every pixel must pass before the graph
    // returns its complete output, including pixels outside the element.
    for (i, q) in out.d.chunks_exact_mut(4).enumerate() {
        if i % 1024 == 0 {
            crate::guard::check();
        }
        let mut pairs = [Pair {
            capture: [0.; 3],
            backing: [0.; 3],
        }; 3];
        for (j, (c, b)) in train.iter().enumerate() {
            pairs[j] = Pair {
                capture: rgb(c, i),
                backing: rgb(b, i),
            };
        }
        let hpair = Pair {
            capture: rgb(held.0, i),
            backing: rgb(held.1, i),
        };
        let pixel = kernel::solve(&pairs[..train.len()], hpair, target.map(|f| rgb(f, i)), s)
            .map_err(|e| format!("multi_backing_extract pixel ({},{}): {e}", i % w, i / w))?;
        q.copy_from_slice(&pixel);
    }
    Ok(out)
}

fn declares(v: &Value) -> bool {
    match v {
        Value::String(s) => {
            s == KIND
                || (s.contains(KIND)
                    && serde_json::from_str::<Value>(s)
                        .ok()
                        .is_some_and(|v| !v.is_string() && declares(&v)))
        }
        Value::Array(a) => a.iter().any(declares),
        Value::Object(m) => {
            m.get("type").and_then(Value::as_str) == Some(KIND) || m.values().any(declares)
        }
        _ => false,
    }
}
pub(super) fn nested(n: &GNode) -> bool {
    n.kind == "effect"
        && n.params.get("effect_kind").and_then(Value::as_str) == Some("vfx_graph")
        && n.params.get("graph").is_some_and(declares)
}
fn graph_has(v: &Value) -> bool {
    v.get("nodes")
        .and_then(Value::as_array)
        .is_some_and(|nodes| {
            nodes.iter().any(|n| {
                n.get("type").and_then(Value::as_str) == Some(KIND)
                    || (n.get("type").and_then(Value::as_str) == Some("effect")
                        && n.pointer("/params/effect_kind").and_then(Value::as_str)
                            == Some("vfx_graph")
                        && n.pointer("/params/graph").is_some_and(declares))
            })
        })
}
pub(super) fn validate_effect(
    params: &Params,
    strings: &BTreeMap<String, String>,
) -> Result<(), String> {
    let Some(text) = strings.get("graph").filter(|t| t.contains(KIND)) else {
        return Ok(());
    };
    let v: Value = serde_json::from_str(text).map_err(|e| format!("invalid graph JSON: {e}"))?;
    if !graph_has(&v) {
        return Ok(());
    }
    if strings.contains_key("mask_layer") {
        return Err("multi_backing_extract cannot use an effect-level mask_layer; use explicit downstream graph/layer masking after the verified extraction".into());
    }
    if strings.contains_key("wrapper_working_gamut") || strings.contains_key("ocio_domain") {
        return Err("multi_backing_extract requires actual scene-linear working inputs; no graph color-domain wrapper".into());
    }
    if params
        .get("mix")
        .is_some_and(|p| p.base != 1. || !p.keys.is_empty() || !p.expr.is_empty())
    {
        return Err("multi_backing_extract requires full static graph mix=1; no fade or opacity ramp of the graph result".into());
    }
    let graph = super::parse_graph(&v)?;
    validate_graph_bindings(&graph)?;
    validate_clip_bindings(&graph.nodes, strings)
}
fn actual_graphs(c: &crate::model::Clip) -> impl Iterator<Item = (Value, Option<&Effect>)> + '_ {
    c.effects
        .iter()
        .filter(|e| e.kind == "vfx_graph")
        .filter_map(|e| {
            e.strings
                .get("graph")
                .filter(|s| s.contains(KIND))
                .and_then(|s| serde_json::from_str::<Value>(s).ok())
                .filter(graph_has)
                .map(|g| (g, Some(e)))
        })
        .chain(
            c.transition_in
                .as_ref()
                .and_then(|t| t.spec.as_ref())
                .and_then(|s| s.graph.as_ref())
                .filter(|v| graph_has(v))
                .cloned()
                .map(|v| (v, None)),
        )
}
fn tracks_have(t: &[Track]) -> bool {
    t.iter().flat_map(|t| &t.clips).any(|c| {
        actual_graphs(c).next().is_some()
            || matches!(&c.source,Source::Precomp{tracks:n,..} if tracks_have(n))
    })
}
fn managed(p: &Project) -> bool {
    p.v10()
        && p.color_pipeline.enabled
        && !p.color_pipeline.is_reference_display_master()
        && !p.hdr_tonemap
        && !p.color_tag_sanity
        && !p.frame_blend_conform
        && !p.adaptive_denoise
}
pub(super) fn validate_bind_project(
    p: &Project,
    g: &Graph,
    strings: &BTreeMap<String, String>,
    owner: &str,
) -> Result<(), String> {
    if !graph_has_typed(g) {
        return Ok(());
    }
    if !managed(p) {
        return Err("multi_backing_extract requires current managed scene-linear project; disable legacy hdr_tonemap, color_tag_sanity, frame_blend_conform and adaptive_denoise".into());
    }
    validate_role_dependencies(p, &p.tracks, owner, g, strings, false)
}
fn check_host(c: &crate::model::Clip) -> Result<(), String> {
    if matches!(c.source, Source::Adjustment) && actual_graphs(c).next().is_some() {
        return Err(
            "multi_backing_extract requires a picture layer, not RGB-only adjustment host".into(),
        );
    }
    Ok(())
}
fn check_tracks(p: &Project, t: &[Track], historical: bool, compile: bool) -> Result<(), String> {
    for c in t.iter().flat_map(|t| &t.clips) {
        check_host(c)?;
        for (v, effect) in actual_graphs(c) {
            let e = effect
                .ok_or("multi_backing_extract is a timeline input graph node, not a transition")?;
            validate_effect(&e.params, &e.strings)?;
            let graph = super::parse_graph(&v)?;
            validate_role_dependencies(p, t, &c.id, &graph, &e.strings, historical)?;
            if !historical {
                if !managed(p) {
                    return Err("multi_backing_extract requires current managed scene-linear project; disable legacy hdr_tonemap, color_tag_sanity, frame_blend_conform and adaptive_denoise".into());
                }
                if p.links.iter().any(|x| {
                    x.clip_id == c.id
                        && x.effect_id.as_deref() == Some(e.id.as_str())
                        && x.property == "mix"
                }) || p.expr_scripts.iter().any(|x| {
                    x.clip_id == c.id
                        && x.effect_id.as_deref() == Some(e.id.as_str())
                        && x.property == "mix"
                }) {
                    return Err("multi_backing_extract graph mix cannot have live links or expression scripts".into());
                }
            }
            if compile {
                super::program::cached(&v.to_string(), false)?;
            }
        }
        if let Source::Precomp { tracks: n, .. } = &c.source {
            check_tracks(p, n, historical, compile)?;
        }
    }
    Ok(())
}
pub(crate) fn project_has(p: &Project) -> bool {
    tracks_have(&p.tracks)
        || p.editorial
            .sequences
            .values()
            .any(|s| tracks_have(&s.tracks))
        || p.editorial
            .sequence_versions
            .values()
            .flat_map(|v| v.values())
            .flat_map(|v| v.sources.values())
            .any(|s| tracks_have(&s.tracks))
        || p.templates.iter().any(|t| {
            t.ops.iter().any(declares)
                || t.params
                    .iter()
                    .filter_map(|p| p.default.as_ref())
                    .any(declares)
        })
        || p.hooks.values().flatten().any(|h| declares(&h.args))
}
pub(crate) fn validate_project(p: &Project) -> Result<(), String> {
    check_tracks(p, &p.tracks, false, true)?;
    for s in p.editorial.sequences.values() {
        check_tracks(p, &s.tracks, false, true)?;
    }
    for rev in p
        .editorial
        .sequence_versions
        .values()
        .flat_map(|v| v.values())
    {
        crate::guard::check();
        for s in rev.sources.values() {
            check_tracks(p, &s.tracks, true, true)?;
        }
    }
    Ok(())
}
pub(crate) fn validate_render_project(p: &Project) -> Result<(), String> {
    check_tracks(p, &p.tracks, false, false)?;
    for s in p.editorial.sequences.values() {
        check_tracks(p, &s.tracks, false, false)?;
    }
    Ok(())
}
