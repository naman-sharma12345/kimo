//! Same-shot independently measured plane masks, Boolean set operations
//! performed on their actual projected vector geometry before pixel area.
use super::{geometry, BoundTarget, Frame, GNode, Graph, Mode, Spec, Value};
use crate::model::{Clip, Effect, Project, Source, Track};
use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet};
pub(crate) mod insert;
mod sweep;
pub(in crate::vfx_graph) const KIND: &str = "multi_plane_roto_matte";
pub(crate) const TOOL: &str = "apply_track_fit_roto_set";
const MAX_PLANES: usize = 4;
const MAX_FRAMES: usize = 120;
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Plane {
    id: String,
    fit_id: String,
    track_id: String,
    mask_binding_sha256: String,
    measured_keys_sha256: String,
    min_heldout_seen: usize,
    max_heldout_p95_px: f64,
    shape: Value,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Raw {
    width: usize,
    height: usize,
    end: f64,
    output: Mode,
    bound_target: BoundTarget,
    source_sha256: String,
    source_frame_range: [usize; 2],
    planes: Vec<Plane>,
    expression: Value,
}
struct Joint {
    width: usize,
    height: usize,
    output: Mode,
    planes: Vec<Spec>,
    truth: u16,
}
fn id_ok(v: &str) -> bool {
    !v.is_empty()
        && v.len() <= 64
        && v.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
}
fn sha_ok(v: &str) -> bool {
    v.len() == 64
        && v.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}
/// Hash the immutable measured reference chart and corresponding quad keys;
/// artist path vertices and shape keys remain editable without forging a
/// new camera measurement. Provenance digest, not cryptographic signer.
pub(crate) fn measured_keys_sha(shape: &Value) -> Result<String, String> {
    let q = shape
        .get("reference_quad")
        .ok_or("multi-plane roto missing measured reference quad")?;
    let k = shape
        .get("keys")
        .ok_or("multi-plane roto missing measured quad keys")?;
    let v = serde_json::json!({"reference_quad":q,"keys":k});
    Ok(crate::deps::sha256_hex(v.to_string().as_bytes()))
}
fn expression(
    v: &Value,
    ids: &BTreeMap<&str, usize>,
    seen: &mut BTreeSet<usize>,
    depth: usize,
    budget: &mut usize,
) -> Result<u16, String> {
    if depth > 8 || *budget == 0 {
        return Err("multi-plane roto Boolean expression exceeds 15 nodes or depth 8".into());
    }
    *budget -= 1;
    if let Some(id) = v.as_str() {
        let i = *ids
            .get(id)
            .ok_or_else(|| format!("multi-plane roto unknown Boolean plane '{id}'"))?;
        seen.insert(i);
        let mut bits = 0u16;
        for j in 0..1usize << ids.len() {
            if j & (1 << i) != 0 {
                bits |= 1u16 << j;
            }
        }
        return Ok(bits);
    }
    let o = v
        .as_object()
        .filter(|o| o.len() == 2)
        .ok_or("multi-plane roto expression requires named plane or object {op,args}")?;
    let op = o
        .get("op")
        .and_then(Value::as_str)
        .ok_or("multi-plane roto missing Boolean op")?;
    let args = o
        .get("args")
        .and_then(Value::as_array)
        .filter(|a| a.len() == 2)
        .ok_or("multi-plane roto Boolean operation requires exactly two operands")?;
    let a = expression(&args[0], ids, seen, depth + 1, budget)?;
    let b = expression(&args[1], ids, seen, depth + 1, budget)?;
    Ok(match op {
        "union" => a | b,
        "intersect" => a & b,
        "subtract" => a & !b,
        "xor" => a ^ b,
        _ => {
            return Err(format!(
                "multi-plane roto unsupported Boolean operation '{op}'"
            ))
        }
    })
}
fn parse(v: &Value) -> Result<Joint, String> {
    if v.to_string().len() > 192 * 1024 {
        return Err(
            "multi-plane roto measured graph exceeds 192 KiB bounded editable cache profile".into(),
        );
    }
    if v.get("planes")
        .and_then(Value::as_array)
        .is_none_or(|p| !(2..=MAX_PLANES).contains(&p.len()))
    {
        return Err("multi-plane roto requires 2..4 distinct measured planes".into());
    }
    let r = Raw::deserialize(v).map_err(|e| format!("multi-plane roto params: {e}"))?;
    let (w, h) = (r.width, r.height);
    let n = r.source_frame_range[1];
    if r.source_frame_range[0] != 0
        || !(2..=MAX_FRAMES).contains(&n)
        || !r.bound_target.valid()
        || r.bound_target.in_point != 0.
        || r.bound_target.speed != 1.
        || r.bound_target.frame_blend
        || r.bound_target.linear_resample.is_none()
        || !sha_ok(&r.source_sha256)
        || !r.end.is_finite()
        || (r.end * r.bound_target.fps - n as f64).abs() > 1e-6
        || w < 16
        || h < 16
        || w.checked_mul(h).is_none_or(|n| {
            n > 8_388_608 || n as u64 > crate::resource_limits::current().max_pixels
        })
    {
        return Err("multi-plane roto requires pinned original unit-speed exact zero-origin native source-clock and bounded registered raster/span".into());
    }
    if v.pointer("/bound_target/linear_resample")
        .is_none_or(|x| !x.is_boolean())
    {
        return Err(
            "multi-plane roto requires explicit exact recorded source resampling mode".into(),
        );
    }
    let mut ids = BTreeMap::new();
    let mut fits = BTreeSet::new();
    let mut tracks = BTreeSet::new();
    let mut specs = Vec::with_capacity(r.planes.len());
    for (i, p) in r.planes.iter().enumerate() {
        if !id_ok(&p.id)
            || !id_ok(&p.fit_id)
            || !id_ok(&p.track_id)
            || ids.insert(p.id.as_str(), i).is_some()
            || !fits.insert(p.fit_id.as_str())
            || !tracks.insert(p.track_id.as_str())
            || !sha_ok(&p.mask_binding_sha256)
            || !sha_ok(&p.measured_keys_sha256)
            || p.measured_keys_sha256 != measured_keys_sha(&p.shape)?
            || !(6..=1000).contains(&p.min_heldout_seen)
            || !p.max_heldout_p95_px.is_finite()
            || !(0. ..=1.).contains(&p.max_heldout_p95_px)
        {
            return Err("multi-plane roto distinct measured fit/track/role, heldout, mask binding or measured quad hash invalid".into());
        }
        // Strict hard path profile: no hidden feather, per-leaf output or
        // duplicated/conflicting source-clock contracts.
        if p.shape.get("feather").is_some() || p.shape.get("bound_target").is_some() {
            return Err("multi-plane roto hard path leaf cannot contain feather or separate source-clock contract".into());
        }
        let s = Spec::parse(&p.shape)?;
        if (s.width, s.height) != (w, h)
            || s.end != r.end
            || s.output != Mode::Matte
            || s.keys.len() != n
            || s.keys
                .iter()
                .enumerate()
                .any(|(j, k)| k.t != j as f64 / r.bound_target.fps)
        {
            return Err("multi-plane roto leaf must use common exact measured frame lattice, raster, end and hard matte mode".into());
        }
        specs.push(s);
    }
    let mut seen = BTreeSet::new();
    let mut budget = 15;
    let truth = expression(&r.expression, &ids, &mut seen, 0, &mut budget)?;
    if seen.len() != ids.len() || truth & 1 != 0 {
        return Err("multi-plane roto Boolean expression must use every measured plane and not select unbounded exterior".into());
    }
    Ok(Joint {
        width: w,
        height: h,
        output: r.output,
        planes: specs,
        truth,
    })
}
fn projected(s: &Spec, t: f64) -> Result<Vec<Vec<[f64; 2]>>, String> {
    let map = s.map_at(t)?;
    Ok(
        geometry::flatten_compound(&map, &s.curves_at(t), s.tolerance_px)?
            .into_iter()
            .map(|c| c.polygon)
            .collect(),
    )
}
pub(in crate::vfx_graph) fn validate(n: &GNode) -> Result<(), String> {
    if n.inputs.len() != 1
        || n.inputs.get("source").map(String::as_str) != Some(super::SOURCE_FRAME)
    {
        return Err("multi-plane roto supports only direct owning source frame".into());
    }
    let s = parse(&n.params)?;
    // Certify each individual curve topology and chart at all measured
    // frames, and explicit artist shape keys (including between frames).
    // Cross-plane intersections intentionally remain legal and are handled
    // jointly by scanline geometry during actual render.
    for p in &s.planes {
        let reference =
            geometry::Map::new(&p.reference_quad, &p.reference_quad, p.width, p.height)?;
        geometry::flatten_compound(&reference, &p.compound_curves(), p.tolerance_px)?;
        for k in &p.shape_keys {
            crate::guard::check();
            projected(p, k.t)?;
        }
        for q in &p.keys {
            crate::guard::check();
            projected(p, q.t)?;
        }
    }
    Ok(())
}
/// Actual analytic sweep of the entire measured source lattice before
/// an authoring transaction publishes the graph. Recheck again in native
/// render; no raster cache or source pixel mutation. Cap aggregate work for
/// ordinary machines, in addition to per-sample geometric budgets.
pub(crate) fn rehearse(params: &Value) -> Result<Value, String> {
    let s = parse(params)?;
    let n = s.planes[0].keys.len();
    if s.width
        .checked_mul(s.height)
        .and_then(|n0| n0.checked_mul(n))
        .is_none_or(|p| p > 256_000_000)
    {
        return Err("multi-plane roto rehearsal exceeds 256 million native pixel-frames; use a shorter independently tracked shot".into());
    }
    let mut rows = Vec::with_capacity(n);
    for (i, k) in s.planes[0].keys.iter().enumerate() {
        crate::guard::check();
        let mut polys = Vec::new();
        for p in &s.planes {
            polys.push(projected(p, k.t)?);
        }
        let coverage = sweep::raster(&polys, s.truth, s.width, s.height)
            .map_err(|e| format!("multi-plane roto measured frame {i}: {e}"))?;
        let mut positive = 0usize;
        let mut fractional = 0usize;
        let mut area = 0.;
        for a in coverage {
            positive += usize::from(a as f32 > 0.);
            fractional += usize::from(a as f32 > 0. && (a as f32) < 1.);
            area += a;
        }
        rows.push(serde_json::json!({"source_frame":i,"positive_pixels":positive,"fractional_pixels":fractional,"area_px2":area}));
    }
    Ok(serde_json::json!(rows))
}
pub(in crate::vfx_graph) fn apply(source: &Frame, params: &Value, t: f64) -> Result<Frame, String> {
    if !crate::quality::v10() || crate::quality::managed_gamut().is_none() {
        return Err("multi-plane roto requires current managed scene-linear graph".into());
    }
    let s = parse(params)?;
    if (source.w, source.h) != (s.width, s.height) || source.d.len() != s.width * s.height * 4 {
        return Err("multi-plane roto source differs from registered exact canvas".into());
    }
    let mut polys = Vec::with_capacity(s.planes.len());
    for p in &s.planes {
        crate::guard::check();
        polys.push(projected(p, t)?);
    }
    let coverage = sweep::raster(&polys, s.truth, s.width, s.height)?;
    drop(polys);
    crate::resource_limits::reserve(
        source
            .d
            .len()
            .checked_mul(4)
            .ok_or("multi-plane roto output size overflow")?,
    )?;
    let mut out = Frame::try_new(s.width, s.height)?;
    for (i, cov) in coverage.into_iter().enumerate() {
        if i % 65536 == 0 {
            crate::guard::check();
        }
        let a = cov as f32;
        let q = &mut out.d[i * 4..i * 4 + 4];
        let p = &source.d[i * 4..i * 4 + 4];
        if s.output == Mode::Matte {
            q.copy_from_slice(&[a, a, a, 1.]);
        } else {
            if !(0. ..=1.).contains(&p[3]) || p[..3].iter().any(|v| !v.is_finite()) {
                return Err(
                    "multi-plane roto cutout requires finite working RGB and physical source alpha"
                        .into(),
                );
            }
            q.copy_from_slice(p);
            q[3] *= a;
        }
    }
    Ok(out)
}
/// Existing engine media pins validate original bytes before native source
/// consumption. Joint node binds its reviewed original digest to that pin,
/// so replacing or removing the pin is not a silent geometry rebind.
pub(super) fn check_bound(p: &Project, c: &Clip, e: &Effect, params: &Value) -> Result<(), String> {
    let asset = params
        .pointer("/bound_target/asset_id")
        .and_then(Value::as_str)
        .ok_or("multi-plane roto missing pinned source asset")?;
    let sha = params
        .get("source_sha256")
        .and_then(Value::as_str)
        .filter(|s| sha_ok(s))
        .ok_or("multi-plane roto missing reviewed original SHA256")?;
    let pin=p.editorial.pinned_media.get(asset).filter(|pin|pin.sha256==sha).ok_or("multi-plane roto requires its unchanged reviewed original-media SHA256 pin; re-pin exact source or re-track")?;
    if pin.extension != "mkv" || pin.bytes > (256u64 << 20) {
        return Err(
            "multi-plane roto requires bounded <=256MiB immutable FFV1 Matroska original".into(),
        );
    }
    if pin.width != p.width
        || pin.height != p.height
        || pin.fps != p.fps
        || p.frame_blend_conform
        || p.hdr_tonemap
        || p.color_tag_sanity
        || p.adaptive_denoise
    {
        return Err(
            "multi-plane roto native source raster/clock or decode controls drifted".into(),
        );
    }
    // The measured fit is per exact original picture and coverage; don't
    // blend it with carrier RGB or hide a fitted frame under an effect mask.
    validate_effect(e)?;
    if params.get("insert").is_some() {
        insert::check_bound(p, c, e, params)?;
    }
    if p.links.iter().any(|x| {
        x.clip_id == c.id && x.effect_id.as_deref() == Some(e.id.as_str()) && x.property == "mix"
    }) || p.expr_scripts.iter().any(|x| {
        x.clip_id == c.id && x.effect_id.as_deref() == Some(e.id.as_str()) && x.property == "mix"
    }) {
        return Err("multi-plane roto fitted graph mix cannot be driven by links/scripts".into());
    }
    Ok(())
}
pub(super) fn validate_effect(e: &Effect) -> Result<(), String> {
    validate_controls(&e.params, &e.strings)?;
    insert::validate_effect(e)
}
pub(in crate::vfx_graph) fn validate_controls(
    params: &crate::effects::Params,
    strings: &BTreeMap<String, String>,
) -> Result<(), String> {
    if let Some(raw) = strings.get("graph").filter(|s| kind_text(s)) {
        let g: Value =
            serde_json::from_str(raw).map_err(|e| format!("multi-plane roto graph JSON: {e}"))?;
        if graph_has(&g) {
            if strings.contains_key("mask_layer")
                || strings.contains_key("wrapper_working_gamut")
                || strings.contains_key("ocio_domain")
                || params
                    .get("mix")
                    .is_some_and(|p| p.base != 1. || !p.keys.is_empty() || !p.expr.is_empty())
            {
                return Err("multi-plane roto requires full static mix=1, no effect-level mask or color wrapper; compose downstream explicitly".into());
            }
        }
    }
    Ok(())
}
pub(super) fn kind_text(s: &str) -> bool {
    s.contains(KIND) || s.contains(insert::KIND)
}
pub(super) fn graph_has(v: &Value) -> bool {
    v.get("nodes").and_then(Value::as_array).is_some_and(|a| {
        a.iter().any(|n| {
            matches!(
                n.get("type").and_then(Value::as_str),
                Some(KIND) | Some(insert::KIND)
            ) || (n.get("type").and_then(Value::as_str) == Some("effect")
                && n.pointer("/params/effect_kind").and_then(Value::as_str) == Some("vfx_graph")
                && n.pointer("/params/graph").is_some_and(declares))
        })
    })
}
pub(super) fn declares(v: &Value) -> bool {
    match v {
        Value::String(s) => {
            s == KIND
                || s == TOOL
                || s == insert::KIND
                || s == insert::TOOL
                || ((kind_text(s) || s.contains(TOOL) || s.contains(insert::TOOL))
                    && serde_json::from_str::<Value>(s)
                        .ok()
                        .is_some_and(|x| !x.is_string() && declares(&x)))
        }
        Value::Array(a) => a.iter().any(declares),
        Value::Object(o) => o.values().any(declares),
        _ => false,
    }
}
pub(crate) fn graph_has_typed(g: &Graph) -> bool {
    g.nodes
        .iter()
        .any(|n| n.kind == KIND || n.kind == insert::KIND)
}
pub(crate) fn clip_has(c: &Clip) -> bool {
    super::graphs(c).any(|(v, _)| graph_has(&v))
}
fn tracks_have(t: &[Track]) -> bool {
    t.iter()
        .flat_map(|t| &t.clips)
        .any(|c| clip_has(c) || matches!(&c.source,Source::Precomp{tracks:n,..} if tracks_have(n)))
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
