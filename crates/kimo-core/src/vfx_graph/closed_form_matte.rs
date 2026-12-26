//! Global opt-in matting: exact hard FG/BG trimap, local linear RGB model,
//! matrix-free PCG on unknown alpha. This is a classical prior, not a
//! learned segmentation or recovery of intrinsically indistinguishable
//! foreground/background. Optional *known* opaque clean plate algebra
//! recovers foreground color under the estimated alpha; no guessed plate.
use super::{Frame, GNode, Value};
use crate::model::{Effect, Project, Source, Track};
use std::collections::BTreeMap;
mod solver;
pub(super) const KIND: &str = "closed_form_matte";
// At zero delivered alpha, C=B is necessary for any finite foreground to
// reproduce the observation. Allow only a small FLOAT/numerical tolerance;
// never imply that color hidden by the trimap could fix a mismatched plate.
const ZERO_RECOMPOSE_REL_TOL: f64 = 1e-5;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mode {
    Matte,
    Cutout,
    CleanPlateCutout,
}
#[derive(Clone, Copy, Debug)]
struct Settings {
    epsilon: f64,
    guide_scale: f64,
    tolerance: f64,
    iterations: usize,
    background_max: f64,
    foreground_min: f64,
    alpha_channel: bool,
    mode: Mode,
}
fn settings(p: &Value) -> Result<Settings, String> {
    let o = p
        .as_object()
        .ok_or("closed_form_matte params must be an object")?;
    for k in o.keys() {
        if !matches!(
            k.as_str(),
            "epsilon"
                | "guide_scale"
                | "tolerance"
                | "iterations"
                | "background_max"
                | "foreground_min"
                | "trimap_channel"
                | "output"
        ) {
            return Err(format!("unknown closed_form_matte parameter {k:?}"));
        }
    }
    let num = |k: &str, d: f64, lo: f64, hi: f64| -> Result<f64, String> {
        match o.get(k) {
            None => Ok(d),
            Some(v) => v
                .as_f64()
                .filter(|v| v.is_finite() && (lo..=hi).contains(v))
                .ok_or_else(|| {
                    format!("closed_form_matte {k} must be a static finite number in {lo}..{hi}")
                }),
        }
    };
    let iterations = num("iterations", 512., 1., 1024.)?;
    if iterations.fract() != 0. {
        return Err("closed_form_matte iterations must be an integer".into());
    }
    let background_max = num("background_max", 0.01, 0., 0.25)?;
    let foreground_min = num("foreground_min", 0.99, 0.75, 1.)?;
    let alpha_channel = match o.get("trimap_channel").map(Value::as_str) {
        None | Some(Some("alpha")) => true,
        Some(Some("red")) => false,
        _ => return Err("trimap_channel must be alpha or opaque working-space red data".into()),
    };
    let mode = match o.get("output").map(Value::as_str) {
        None | Some(Some("matte")) => Mode::Matte,
        Some(Some("cutout")) => Mode::Cutout,
        Some(Some("clean_plate_cutout")) => Mode::CleanPlateCutout,
        _ => {
            return Err(
                "closed_form_matte output must be matte, cutout or clean_plate_cutout".into(),
            )
        }
    };
    Ok(Settings {
        epsilon: num("epsilon", 1e-6, 1e-8, 1.)?,
        guide_scale: num("guide_scale", 1., 1e-6, 1e6)?,
        tolerance: num("tolerance", 1e-6, 1e-8, 1e-2)?,
        iterations: iterations as usize,
        background_max,
        foreground_min,
        alpha_channel,
        mode,
    })
}
pub(super) fn validate(n: &GNode) -> Result<(), String> {
    let s = settings(&n.params)?;
    if n.inputs
        .keys()
        .any(|k| !matches!(k.as_str(), "source" | "trimap" | "background"))
    {
        return Err(
            "closed_form_matte accepts only source, trimap and optional background inputs".into(),
        );
    }
    if !n.inputs.contains_key("source") || !n.inputs.contains_key("trimap") {
        return Err(
            "closed_form_matte requires source and explicitly registered trimap inputs".into(),
        );
    }
    if n.inputs.contains_key("background") != (s.mode == Mode::CleanPlateCutout) {
        return Err(
            "closed_form_matte background input required iff output is clean_plate_cutout".into(),
        );
    }
    Ok(())
}
fn raster(f: &Frame, w: usize, h: usize) -> Result<(), String> {
    if (f.w, f.h) != (w, h)
        || f.d.len()
            != w.checked_mul(h)
                .and_then(|n| n.checked_mul(4))
                .ok_or("closed-form matte raster overflow")?
    {
        return Err("closed_form_matte inputs must have exactly matched full RGBA raster dimensions (no implicit resampling)".into());
    }
    Ok(())
}
fn opaque(src: &Frame, guide_scale: Option<f64>) -> Result<(), String> {
    for (i, p) in src.d.chunks_exact(4).enumerate() {
        if i % 65536 == 0 {
            crate::guard::check();
        }
        if p[3] != 1. || p[..3].iter().any(|v| !v.is_finite()) {
            return Err(format!("closed_form_matte source/clean background requires actual finite opaque RGB at pixel {i}"));
        }
        if let Some(scale) = guide_scale {
            if p[..3].iter().any(|v| f64::from(*v).abs() / scale > 64.) {
                return Err("closed_form_matte RGB exceeds normalized guide magnitude 64; explicitly increase guide_scale for this HDR input".into());
            }
        }
    }
    Ok(())
}
fn labels(trimap: &Frame, s: &Settings) -> Result<(Vec<i32>, usize), String> {
    let n = trimap
        .w
        .checked_mul(trimap.h)
        .ok_or("closed-form matte trimap size overflow")?;
    crate::resource_limits::reserve(
        n.checked_mul(4)
            .ok_or("closed-form matte label allocation overflow")?,
    )?;
    let mut labels = Vec::new();
    labels
        .try_reserve_exact(n)
        .map_err(|e| format!("closed-form matte label allocation: {e}"))?;
    let (mut unknown, mut fg, mut bg) = (0usize, 0usize, 0usize);
    for (i, p) in trimap.d.chunks_exact(4).enumerate() {
        if i % 65536 == 0 {
            crate::guard::check();
        }
        if !s.alpha_channel && p[3] != 1. {
            return Err("closed_form_matte red trimap must be opaque numeric data; use trimap_channel alpha for coverage maps".into());
        }
        let v = f64::from(p[if s.alpha_channel { 3 } else { 0 }]);
        if !(0.0..=1.0).contains(&v) {
            return Err("closed_form_matte trimap data must be finite inside [0,1]".into());
        }
        if v <= s.background_max {
            labels.push(solver::BG);
            bg += 1;
        } else if v >= s.foreground_min {
            labels.push(solver::FG);
            fg += 1;
        } else {
            if unknown >= solver::MAX_UNKNOWN {
                return Err(
                    "closed_form_matte unknown band exceeds one million pixels; tighten trimap"
                        .into(),
                );
            }
            labels.push(unknown as i32);
            unknown += 1;
        }
    }
    if unknown > 0 && (fg == 0 || bg == 0) {
        return Err("closed_form_matte unknown band requires both explicit hard foreground and hard background constraints".into());
    }
    Ok((labels, unknown))
}
pub(super) fn apply(
    src: &Frame,
    trimap: &Frame,
    background: Option<&Frame>,
    params: &Value,
) -> Result<Frame, String> {
    if !crate::quality::v10() || crate::quality::managed_gamut().is_none() {
        return Err("closed_form_matte requires a current managed scene-linear working frame, not display-coded RGB".into());
    }
    let s = settings(params)?;
    if src.w == 0 || src.h == 0 {
        return Err("closed_form_matte input is empty".into());
    }
    raster(src, src.w, src.h)?;
    raster(trimap, src.w, src.h)?;
    opaque(src, Some(s.guide_scale))?;
    if background.is_some() != (s.mode == Mode::CleanPlateCutout) {
        return Err("closed_form_matte background required iff clean_plate_cutout".into());
    }
    if let Some(b) = background {
        raster(b, src.w, src.h)?;
        opaque(b, None)?;
    }
    let (labels, unknown) = labels(trimap, &s)?;
    let solution = solver::solve(src, &labels, unknown, &s)?;
    // Retain explicit solve status in the implementation. Only a converged
    // unconstrained linear system is returned; final physical alpha clips
    // possible numerical/model overshoots to [0,1].
    let _diagnostic = (solution.iterations, solution.residual_rms, solution.clipped);
    // The hard-label vector and solved unknowns remain live while the
    // output allocates. Respect the session as well as global allocator.
    crate::resource_limits::reserve(
        src.d
            .len()
            .checked_mul(4)
            .ok_or("closed-form matte output allocation overflow")?,
    )?;
    let mut out = Frame::try_new(src.w, src.h)?;
    for (i, (q, &label)) in out.d.chunks_exact_mut(4).zip(&labels).enumerate() {
        if i % 65536 == 0 {
            crate::guard::check();
        }
        let a = match label {
            solver::BG => 0.,
            solver::FG => 1.,
            v => solution.alpha[v as usize] as f32,
        };
        let p = &src.d[i * 4..i * 4 + 4];
        match s.mode {
            Mode::Matte => q.copy_from_slice(&[a, a, a, 1.]),
            Mode::Cutout => {
                // Observed composite RGB, explicitly not reconstructed F.
                // Don't invent hidden color at known transparent pixels.
                if a > 0. {
                    q[..3].copy_from_slice(&p[..3]);
                    q[3] = a;
                }
            }
            Mode::CleanPlateCutout => {
                let b = &background.expect("validated background").d[i * 4..i * 4 + 4];
                if a == 0. {
                    for j in 0..3 {
                        let (observed, plate) = (f64::from(p[j]), f64::from(b[j]));
                        let tolerance =
                            ZERO_RECOMPOSE_REL_TOL * observed.abs().max(plate.abs()).max(1.);
                        if (observed - plate).abs() > tolerance {
                            return Err(format!("closed_form_matte clean plate cannot recompose zero-alpha pixel {i}, RGB channel {j}: observed {observed:.8e} vs background {plate:.8e} (tolerance {tolerance:.3e}); correct trimap/plate or use matte output"));
                        }
                    }
                    continue;
                }
                let alpha = f64::from(a);
                for j in 0..3 {
                    let color = if a == 1. {
                        p[j]
                    } else {
                        ((f64::from(p[j]) - (1. - alpha) * f64::from(b[j])) / alpha) as f32
                    };
                    if !color.is_finite() {
                        return Err("closed_form_matte clean-plate foreground exceeds finite FLOAT at tiny alpha; use matte output instead".into());
                    }
                    q[j] = color;
                }
                q[3] = a;
            }
        }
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
// The generic graph effect wrapper cannot express a nested typed node's
// binding or reader contract. Catch even encoded graph JSON in its params.
pub(super) fn nested_matte(n: &GNode) -> bool {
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
// cannot apply a color-domain wrapper coherently to source, trimap and clean
// plate; older graph paths even bypass such wrapper flags. Reject the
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
        return Err("closed_form_matte requires working-linear graph inputs and cannot use a color-domain wrapper".into());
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
fn tracks_have_matte(t: &[Track]) -> bool {
    t.iter().flat_map(|t| &t.clips).any(|c| {
        actual_graphs(c).next().is_some()
            || matches!(&c.source,Source::Precomp{tracks:n,..} if tracks_have_matte(n))
    })
}
// The adjustment renderer mixes only RGB back into the backdrop; it cannot
// honor this node's declared opaque scalar or newly reconstructed coverage.
// Reject the unsupported host rather than silently discard the solved alpha.
fn adjustment_host(c: &crate::model::Clip) -> Result<(), String> {
    if matches!(c.source, Source::Adjustment) && actual_graphs(c).next().is_some() {
        return Err("closed_form_matte cannot use an adjustment layer: precompose the backdrop into a picture layer to preserve solved alpha".into());
    }
    Ok(())
}
fn validate_adjustment_hosts(t: &[Track]) -> Result<(), String> {
    for c in t.iter().flat_map(|t| &t.clips) {
        adjustment_host(c)?;
        if let Source::Precomp { tracks, .. } = &c.source {
            validate_adjustment_hosts(tracks)?;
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
    validate_adjustment_hosts(&p.tracks)?;
    if !managed_project(p)
        && (tracks_have_matte(&p.tracks)
            || p.editorial
                .sequences
                .values()
                .any(|s| tracks_have_matte(&s.tracks)))
    {
        return Err(
            "closed_form_matte requires current managed scene-linear working project".into(),
        );
    }
    Ok(())
}
pub(crate) fn project_has(p: &Project) -> bool {
    tracks_have_matte(&p.tracks)
        || p.editorial
            .sequences
            .values()
            .any(|s| tracks_have_matte(&s.tracks))
        || p.editorial
            .sequence_versions
            .values()
            .flat_map(|v| v.values())
            .flat_map(|v| v.sources.values())
            .any(|s| tracks_have_matte(&s.tracks))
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
            adjustment_host(c)?;
            for (v, effect) in actual_graphs(c) {
                if let Some(e) = effect {
                    validate_wrapper(&e.strings)?;
                }
                if !historical && !managed_project(p) {
                    return Err(
                        "closed_form_matte requires current managed scene-linear working project"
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

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    fn mixture(w: usize, h: usize) -> (Frame, Frame, Frame, Vec<f64>) {
        let mut source = Frame::new(w, h);
        let mut trimap = Frame::new(w, h);
        let mut back = Frame::new(w, h);
        let foreground = [2.0f64, -0.2, 0.4];
        let background = [0.1f64, 0.5, 1.2];
        let mut truth = vec![];
        for y in 0..h {
            for x in 0..w {
                let i = (y * w + x) * 4;
                let a = x as f64 / (w - 1) as f64;
                truth.push(a);
                for j in 0..3 {
                    source.d[i + j] = (a * foreground[j] + (1. - a) * background[j]) as f32;
                    back.d[i + j] = background[j] as f32;
                }
                source.d[i + 3] = 1.;
                back.d[i + 3] = 1.;
                trimap.d[i + 3] = if x == 0 {
                    0.
                } else if x == w - 1 {
                    1.
                } else {
                    0.5
                };
            }
        }
        (source, trimap, back, truth)
    }
    #[test]
    fn analytic_signed_hdr_color_line_and_clean_plate_recompose() {
        let (source, trimap, back, truth) = mixture(17, 9);
        let _quality = crate::quality::enter_frame(true, source.h, true, 0);
        let params = json!({"epsilon":1e-8,"tolerance":1e-8,"iterations":1024});
        let matte = apply(&source, &trimap, None, &params).unwrap();
        let error = matte
            .d
            .chunks_exact(4)
            .zip(&truth)
            .map(|(p, a)| (f64::from(p[0]) - a).abs())
            .fold(0f64, f64::max);
        assert!(
            error < 0.002,
            "analytic alpha reconstruction max error {error}"
        );
        for p in matte.d.chunks_exact(4) {
            assert_eq!(p[0], p[1]);
            assert_eq!(p[1], p[2]);
            assert_eq!(p[3], 1.);
        }
        let mut p = params.clone();
        p["output"] = json!("clean_plate_cutout");
        let cut = apply(&source, &trimap, Some(&back), &p).unwrap();
        for (i, px) in cut.d.chunks_exact(4).enumerate() {
            let a = f64::from(px[3]);
            assert_eq!(px[3], matte.d[i * 4]);
            for j in 0..3 {
                let recomposed = a * f64::from(px[j]) + (1. - a) * f64::from(back.d[i * 4 + j]);
                assert!((recomposed - f64::from(source.d[i * 4 + j])).abs() < 3e-6);
            }
        }
        let center = (4 * source.w + 8) * 4;
        assert!(cut.d[center] > 1.9 && cut.d[center + 1] < -0.19);
        assert_eq!(&cut.d[..4], &[0.; 4]);
        assert_eq!(cut.d[(source.w - 1) * 4 + 3], 1.);
    }
    #[test]
    fn exact_hard_trimap_and_explicit_ambiguity_nonconvergence_refusal() {
        let (mut source, mut trimap, back, _) = mixture(17, 9);
        let _quality = crate::quality::enter_frame(true, source.h, true, 0);
        let mut no_bg = trimap.d.clone();
        for p in no_bg.chunks_exact_mut(4) {
            if p[3] == 0. {
                p[3] = 0.5;
            }
        }
        let invalid = Frame {
            w: source.w,
            h: source.h,
            d: no_bg,
        };
        assert!(apply(&source, &invalid, None, &json!({}))
            .err()
            .unwrap()
            .contains("both explicit hard"));
        assert!(apply(
            &source,
            &trimap,
            None,
            &json!({"iterations":1,"tolerance":1e-8})
        )
        .err()
        .unwrap()
        .contains("did not converge"));
        assert!(apply(&source, &trimap, Some(&back), &json!({})).is_err());
        source.d[3] = 0.5;
        assert!(apply(&source, &trimap, None, &json!({}))
            .err()
            .unwrap()
            .contains("opaque RGB"));
        source.d[3] = 1.;
        for p in trimap.d.chunks_exact_mut(4) {
            p[3] = if p[3] == 1. { 1. } else { 0. };
        }
        let hard = apply(&source, &trimap, None, &json!({})).unwrap();
        for (a, b) in hard.d.chunks_exact(4).zip(trimap.d.chunks_exact(4)) {
            assert_eq!(a[0], b[3]);
        }
    }
}
