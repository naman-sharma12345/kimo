//! Explicit registered donor compositing. A selected image-space domain
//! borrows gradient structure, not hidden content; hard target boundary,
//! opaque scene-linear plates, finite signed output and exact complement.
use super::{Frame, GNode, Value};
use crate::model::{Effect, Project, Source, Track};
use std::collections::BTreeMap;
mod solver;
pub(super) const KIND: &str = "poisson_patch";
#[derive(Clone, Copy, PartialEq, Eq)]
enum Guidance {
    Donor,
    Mixed,
}
struct Settings {
    guidance: Guidance,
    red_mask: bool,
    threshold: f64,
    tolerance: f64,
    iterations: usize,
}
fn settings(v: &Value) -> Result<Settings, String> {
    let obj = v
        .as_object()
        .ok_or("poisson_patch params must be an object")?;
    for k in obj.keys() {
        if !matches!(
            k.as_str(),
            "guidance" | "mask_channel" | "threshold" | "tolerance" | "iterations"
        ) {
            return Err(format!("unknown poisson_patch parameter {k:?}"));
        }
    }
    let guidance = match obj.get("guidance").map(Value::as_str) {
        None | Some(Some("donor")) => Guidance::Donor,
        Some(Some("mixed")) => Guidance::Mixed,
        _ => return Err("poisson_patch guidance must be donor or mixed".into()),
    };
    let red_mask = match obj.get("mask_channel").map(Value::as_str) {
        None | Some(Some("alpha")) => false,
        Some(Some("red")) => true,
        _ => {
            return Err(
                "poisson_patch mask_channel must be alpha or opaque working-space red".into(),
            )
        }
    };
    let number = |key: &str, default: f64, min: f64, max: f64| -> Result<f64, String> {
        match obj.get(key) {
            None => Ok(default),
            Some(v) => v
                .as_f64()
                .filter(|v| v.is_finite() && (min..=max).contains(v))
                .ok_or_else(|| {
                    format!("poisson_patch {key} must be a static finite number in {min}..{max}")
                }),
        }
    };
    let threshold = number("threshold", 0.5, 0., 1.)?;
    if threshold <= 0. || threshold >= 1. {
        return Err("poisson_patch threshold must be strictly inside (0,1)".into());
    }
    let iterations = number("iterations", 1024., 1., 2048.)?;
    if iterations.fract() != 0. {
        return Err("poisson_patch iterations must be an integer".into());
    }
    Ok(Settings {
        guidance,
        red_mask,
        threshold,
        tolerance: number("tolerance", 1e-8, 1e-10, 1e-4)?,
        iterations: iterations as usize,
    })
}
pub(super) fn validate(n: &GNode) -> Result<(), String> {
    settings(&n.params)?;
    if n.inputs.len() != 3
        || ["source", "donor", "region"]
            .iter()
            .any(|k| !n.inputs.contains_key(*k))
    {
        return Err(
            "poisson_patch requires exactly registered source, donor and region inputs".into(),
        );
    }
    Ok(())
}
fn registered(f: &Frame, w: usize, h: usize, opaque: bool, role: &str) -> Result<(), String> {
    if f.w != w || f.h != h || Some(f.d.len()) != w.checked_mul(h).and_then(|n| n.checked_mul(4)) {
        return Err(format!("poisson_patch {role} must match the full registered source raster; no implicit resampling"));
    }
    for (i, p) in f.d.chunks_exact(4).enumerate() {
        if i % 65536 == 0 {
            crate::guard::check();
        }
        if p.iter().any(|v| !v.is_finite()) || !(0.0..=1.).contains(&p[3]) || (opaque && p[3] != 1.)
        {
            return Err(format!(
                "poisson_patch {role} pixel {i} requires finite RGB/alpha [0,1]{}",
                if opaque {
                    " and exactly opaque coverage"
                } else {
                    ""
                }
            ));
        }
    }
    Ok(())
}
pub(super) fn apply(
    source: &Frame,
    donor: &Frame,
    region: &Frame,
    params: &Value,
) -> Result<Frame, String> {
    if !crate::quality::v10() || crate::quality::managed_gamut().is_none() {
        return Err("poisson_patch requires current managed scene-linear working RGB".into());
    }
    let s = settings(params)?;
    let (w, h) = (source.w, source.h);
    if w == 0 || h == 0 {
        return Err("poisson_patch source raster is empty".into());
    }
    let n = w.checked_mul(h).ok_or("poisson_patch raster overflow")?;
    if n as u64 > crate::resource_limits::current().max_pixels {
        return Err("poisson_patch registered raster exceeds pixel limits".into());
    }
    registered(source, w, h, true, "source")?;
    registered(donor, w, h, true, "donor")?;
    registered(region, w, h, s.red_mask, "region")?;
    let mask = if s.red_mask { 0 } else { 3 };
    // Count/validate before allocating per-selected-pixel structures.
    let mut count = 0usize;
    for (i, p) in region.d.chunks_exact(4).enumerate() {
        if i % 65536 == 0 {
            crate::guard::check();
        }
        let value = f64::from(p[mask]);
        if !(0.0..=1.).contains(&value) {
            return Err(format!(
                "poisson_patch region scalar outside [0,1] at pixel {i}"
            ));
        }
        if value >= s.threshold {
            let (x, y) = (i % w, i / w);
            if x == 0 || y == 0 || x + 1 == w || y + 1 == h {
                return Err("poisson_patch selected region touches canvas boundary; provide an explicit one-pixel target collar for Dirichlet conditions".into());
            }
            count += 1;
            if count > solver::MAX_UNKNOWN {
                return Err(
                    "poisson_patch selected region exceeds 524288 pixels; solve smaller patches"
                        .into(),
                );
            }
        }
    }
    crate::resource_limits::reserve(
        n.checked_mul(16)
            .ok_or("poisson_patch output bytes overflow")?,
    )?;
    let mut out = Frame::try_new(w, h)?;
    out.d.copy_from_slice(&source.d);
    if count == 0 {
        return Ok(out);
    }
    crate::resource_limits::reserve(
        n.checked_mul(4)
            .and_then(|v| v.checked_add(count.checked_mul(std::mem::size_of::<usize>())?))
            .ok_or("poisson_patch domain admission overflow")?,
    )?;
    let mut labels = solver::filled(n, -1i32)?;
    let mut pixels = Vec::new();
    pixels
        .try_reserve_exact(count)
        .map_err(|e| format!("poisson_patch selected pixel allocation: {e}"))?;
    for (i, p) in region.d.chunks_exact(4).enumerate() {
        if i % 65536 == 0 {
            crate::guard::check();
        }
        if f64::from(p[mask]) >= s.threshold {
            labels[i] = pixels.len() as i32;
            pixels.push(i);
        }
    }
    let domain = solver::Domain::new(&labels, w, pixels)?;
    drop(labels);
    domain.solve(source, donor, &s, &mut out)?;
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
// The generic graph effect wrapper cannot express a nested typed node's
// binding or reader contract. Catch even encoded graph JSON in its params.
pub(super) fn nested_patch(n: &GNode) -> bool {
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
// The graph's math must see its actual working-linear channels. The host
// cannot apply a color-domain wrapper coherently to target, donor and region; older graph paths even bypass such wrapper flags. Reject the
// configuration before mutation AND before a direct-library invocation.
pub(super) fn validate_wrapper(strings: &BTreeMap<String, String>) -> Result<(), String> {
    if !strings.contains_key("wrapper_working_gamut") && !strings.contains_key("ocio_domain") {
        return Ok(());
    }
    let Some(text) = strings.get("graph").filter(|t| t.contains(KIND)) else {
        return Ok(());
    };
    let graph: Value =
        serde_json::from_str(text).map_err(|e| format!("invalid graph JSON: {e}"))?;
    if graph_has(&graph) {
        return Err("poisson_patch requires working-linear graph inputs and cannot use a color-domain wrapper".into());
    }
    Ok(())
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
fn tracks_have_patch(t: &[Track]) -> bool {
    t.iter().flat_map(|t| &t.clips).any(|c| {
        actual_graphs(c).next().is_some()
            || matches!(&c.source,Source::Precomp{tracks:n,..} if tracks_have_patch(n))
    })
}
// RGB-only adjustment hosts intentionally ignore alpha from graph output.
// Even an opaque intermediate branch cannot promise its declared coverage
// there; require an ordinary precomposed picture for this plate operation.
fn check_host(c: &crate::model::Clip) -> Result<(), String> {
    if matches!(c.source, Source::Adjustment) && actual_graphs(c).next().is_some() {
        return Err("poisson_patch requires a picture layer, not an RGB-only adjustment layer; precompose the target plate".into());
    }
    Ok(())
}
fn check_hosts(t: &[Track]) -> Result<(), String> {
    for c in t.iter().flat_map(|t| &t.clips) {
        check_host(c)?;
        if let Source::Precomp { tracks, .. } = &c.source {
            check_hosts(tracks)?;
        }
    }
    Ok(())
}
fn managed_project(p: &Project) -> bool {
    p.v10() && p.color_pipeline.enabled && !p.color_pipeline.is_reference_display_master()
}
// Render and preview can be called with a directly constructed Project, not
// only one that passed dispatch's mutation guard. An enabled pipeline may be
// display-linear reference mastering, not the scene-linear domain. Avoid
// repeatedly parsing every graph in valid contexts; runtime nodes also
// check their quality scope and wrappers.
pub(crate) fn validate_render_project(p: &Project) -> Result<(), String> {
    check_hosts(&p.tracks)?;
    if !managed_project(p)
        && (tracks_have_patch(&p.tracks)
            || p.editorial
                .sequences
                .values()
                .any(|s| tracks_have_patch(&s.tracks)))
    {
        return Err("poisson_patch requires current managed scene-linear working project".into());
    }
    Ok(())
}
pub(crate) fn project_has(p: &Project) -> bool {
    tracks_have_patch(&p.tracks)
        || p.editorial
            .sequences
            .values()
            .any(|s| tracks_have_patch(&s.tracks))
        || p.editorial
            .sequence_versions
            .values()
            .flat_map(|v| v.values())
            .flat_map(|v| v.sources.values())
            .any(|s| tracks_have_patch(&s.tracks))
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
    fn tracks(p: &Project, t: &[Track], historical: bool) -> Result<(), String> {
        for c in t.iter().flat_map(|t| &t.clips) {
            check_host(c)?;
            for (v, effect) in actual_graphs(c) {
                if let Some(e) = effect {
                    validate_wrapper(&e.strings)?;
                }
                if !historical && !managed_project(p) {
                    return Err(
                        "poisson_patch requires current managed scene-linear working project"
                            .into(),
                    );
                }
                super::program::cached(&v.to_string(), effect.is_none())?;
            }
            if let Source::Precomp { tracks: n, .. } = &c.source {
                tracks(p, n, historical)?;
            }
        }
        Ok(())
    }
    tracks(p, &p.tracks, false)?;
    for s in p.editorial.sequences.values() {
        tracks(p, &s.tracks, false)?;
    }
    for rev in p
        .editorial
        .sequence_versions
        .values()
        .flat_map(|v| v.values())
    {
        crate::guard::check();
        for s in rev.sources.values() {
            tracks(p, &s.tracks, true)?;
        }
    }
    Ok(())
}
