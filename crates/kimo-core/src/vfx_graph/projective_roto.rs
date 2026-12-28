//! Editable plane-bound roto: exact rational-projective cubic evaluation,
//! bounded subpixel subdivision and analytic pixel-area coverage. Fit data
//! may be measured/imported, but this node itself does not solve tracking,
//! reconstruct occluded detail or certify feature identity.
use super::{Frame, GNode, Graph, Value, SOURCE_FRAME};
use crate::model::{Clip, Effect, Project, Source, TimeMode, Track};
use serde::Deserialize;
use std::collections::BTreeMap;
mod feather;
mod geometry;
pub(crate) mod joint;
mod shapes;
pub(super) const KIND: &str = "projective_roto_matte";
type Point = [f64; 2];
type Quad = [Point; 4];
#[derive(Clone, Copy, Deserialize)]
#[serde(deny_unknown_fields)]
struct Feather {
    inner_px: f64,
    outer_px: f64,
    #[serde(default = "quality")]
    samples_per_axis: usize,
}
fn quality() -> usize {
    8
}

#[derive(Clone, Copy, Deserialize)]
#[serde(deny_unknown_fields)]
struct Vertex {
    x: f64,
    y: f64,
    #[serde(default)]
    ix: f64,
    #[serde(default)]
    iy: f64,
    #[serde(default)]
    ox: f64,
    #[serde(default)]
    oy: f64,
}
impl Vertex {
    fn p(self) -> Point {
        [self.x, self.y]
    }
    fn incoming(self) -> Point {
        [self.x + self.ix, self.y + self.iy]
    }
    fn outgoing(self) -> Point {
        [self.x + self.ox, self.y + self.oy]
    }
}
#[derive(Clone, Copy, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum Role {
    Island,
    Hole,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ExtraContour {
    role: Role,
    points: Vec<Vertex>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Key {
    t: f64,
    quad: Quad,
}
#[derive(Clone, Copy, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum Mode {
    #[default]
    Matte,
    Cutout,
}
fn default_tolerance() -> f64 {
    0.001
}
/// Optional exact same-source bake contract. Deliberately absent for a
/// detached target or manually authored local vector shape. A standard
/// content-preserving split advances both source in-point and graph offset;
/// a raw slip, retime, replacement or refit cannot silently retain a fit.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct BoundTarget {
    asset_id: String,
    in_point: f64,
    speed: f64,
    fps: f64,
    fit: f64,
    frame_blend: bool,
    // W16 newly fitted graphs record the actual native/FFmpeg fit sampling
    // algorithm. W15 files lacked this assertion and retain their historical
    // behavior; they cannot be retroactively certified against mode changes.
    #[serde(default)]
    linear_resample: Option<bool>,
}
impl BoundTarget {
    fn valid(&self) -> bool {
        !self.asset_id.is_empty()
            && self.in_point.is_finite()
            && self.in_point >= 0.
            && self.speed.is_finite()
            && self.speed > 0.
            && self.fps.is_finite()
            && self.fps > 0.
            && self.fit.is_finite()
    }
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Spec {
    width: usize,
    height: usize,
    points: Vec<Vertex>,
    #[serde(default)]
    contours: Vec<ExtraContour>,
    #[serde(default)]
    feather: Option<Feather>,
    #[serde(default)]
    shape_keys: Vec<shapes::ShapeKey>,
    reference_quad: Quad,
    keys: Vec<Key>,
    end: f64,
    #[serde(default = "default_tolerance")]
    tolerance_px: f64,
    #[serde(default)]
    output: Mode,
    #[serde(default)]
    bound_target: Option<BoundTarget>,
}
fn check_contour_counts(base: usize, extra: Option<&Value>) -> Result<(), String> {
    // Count raw paths before allocating deserialized vertices.
    if let Some(extra) = extra {
        let extra = extra
            .as_array()
            .filter(|a| (1..=31).contains(&a.len()))
            .ok_or("projective roto contours must contain 1..31 explicit island/hole paths")?;
        let mut total = base;
        for c in extra {
            let n = c
                .get("points")
                .and_then(Value::as_array)
                .map_or(0, Vec::len);
            if !(3..=256).contains(&n) {
                return Err(
                    "projective roto each island/hole contour requires 3..256 editable vertices"
                        .into(),
                );
            }
            total += n;
            if total > 1024 {
                return Err("projective roto compound exceeds 1024 total authored vertices".into());
            }
        }
    }
    Ok(())
}
pub(crate) fn validate_author_paths(
    points: Option<&Value>,
    contours: Option<&Value>,
) -> Result<(), String> {
    let p = points
        .and_then(Value::as_array)
        .filter(|p| (3..=256).contains(&p.len()))
        .ok_or("projective roto points must contain 3..256 editable vertices")?;
    check_contour_counts(p.len(), contours)?;
    let base = p
        .iter()
        .map(|p| Vertex::deserialize(p).map_err(|e| format!("projective roto points: {e}")))
        .collect::<Result<Vec<_>, _>>()?;
    let extras = contours
        .map(|v| {
            Vec::<ExtraContour>::deserialize(v)
                .map_err(|e| format!("projective roto contours: {e}"))
        })
        .transpose()?
        .unwrap_or_default();
    for p in base
        .iter()
        .chain(extras.iter().flat_map(|c| c.points.iter()))
    {
        if [p.x, p.y, p.ix, p.iy, p.ox, p.oy]
            .iter()
            .any(|x| !x.is_finite())
        {
            return Err(
                "projective roto all authored anchors and control offsets must be finite".into(),
            );
        }
    }
    Ok(())
}
pub(crate) fn validate_author_feather(v: Option<&Value>) -> Result<(), String> {
    if let Some(v) = v {
        Feather::deserialize(v)
            .map_err(|e| format!("projective roto feather: {e}"))?
            .check()?;
    }
    Ok(())
}
impl Spec {
    fn parse(v: &Value) -> Result<Self, String> {
        let n = v
            .get("points")
            .and_then(Value::as_array)
            .map_or(0, Vec::len);
        let k = v.get("keys").and_then(Value::as_array).map_or(0, Vec::len);
        if !(3..=256).contains(&n) || !(1..=2000).contains(&k) {
            return Err(
                "projective roto requires 3..256 editable vertices and 1..2000 quad keys".into(),
            );
        }
        check_contour_counts(n, v.get("contours"))?;
        validate_author_feather(v.get("feather"))?;
        shapes::check_key_counts(v)?;
        let s = Self::deserialize(v).map_err(|e| format!("projective roto parameters: {e}"))?;
        if v.pointer("/bound_target/linear_resample")
            .is_some_and(|v| !v.is_boolean())
        {
            return Err("projective roto recorded linear_resample must be boolean".into());
        }
        if s.bound_target.as_ref().is_some_and(|b| !b.valid()) {
            return Err("projective roto malformed fitted source-clock contract".into());
        }
        if !(1..=32768).contains(&s.width)
            || !(1..=32768).contains(&s.height)
            || s.width.checked_mul(s.height).map_or(true, |n| {
                n as u64 > crate::resource_limits::current().max_pixels
            })
        {
            return Err("projective roto registered canvas exceeds raster limits".into());
        }
        if !(0.0001..=0.05).contains(&s.tolerance_px) {
            return Err(
                "projective roto tolerance_px must be finite in 0.0001..0.05 destination pixels"
                    .into(),
            );
        }
        if !s.end.is_finite() || s.end <= 0. || s.end > 86400. || s.keys[0].t != 0. {
            return Err("projective roto first key must be at 0 and explicit end must be within (0,86400] seconds".into());
        }
        if s.reference_quad
            .iter()
            .flatten()
            .any(|v| !(0.0..=1.0).contains(v))
            || !geometry::quad_ok(&s.reference_quad, s.width, s.height)
        {
            return Err("projective roto reference_quad must be a positive winding convex TL/TR/BR/BL native canvas quad".into());
        }
        let mut last = 0.;
        for k in &s.shape_keys {
            if !k.t.is_finite() || k.t <= last || k.t >= s.end {
                return Err("projective roto shape_keys require strictly increasing times after base t=0 and before end".into());
            }
            last = k.t;
        }
        for p in s
            .points
            .iter()
            .chain(s.contours.iter().flat_map(|c| c.points.iter()))
            .chain(s.shape_keys.iter().flat_map(|k| {
                k.points
                    .iter()
                    .chain(k.contours.iter().flat_map(|c| c.points.iter()))
            }))
        {
            if [p.x, p.y, p.ix, p.iy, p.ox, p.oy]
                .iter()
                .any(|v| !v.is_finite())
                || [p.p(), p.incoming(), p.outgoing()].iter().any(|p| {
                    p.iter().any(|v| !v.is_finite()) || !geometry::inside(&s.reference_quad, *p)
                })
            {
                return Err("projective roto every anchor and tangent control must be finite and inside the registered reference quad".into());
            }
        }
        for (i, key) in s.keys.iter().enumerate() {
            crate::guard::check();
            if !key.t.is_finite()
                || key.t < 0.
                || key.t >= s.end
                || key.quad.iter().flatten().any(|v| !(-4.0..=5.0).contains(v))
                || !geometry::quad_ok(&key.quad, s.width, s.height)
            {
                return Err(format!(
                    "projective roto invalid time, destination bounds or winding at key {i}"
                ));
            }
            if i > 0 {
                let prev = &s.keys[i - 1];
                if key.t <= prev.t
                    || !geometry::interval_ok(&prev.quad, &key.quad, s.width, s.height)
                {
                    return Err(format!("projective roto quad interpolation folds or degenerates, or overlapping time keys {i}"));
                }
            }
        }
        Ok(s)
    }
    fn curves_for(points: &[Vertex]) -> Vec<[Point; 4]> {
        (0..points.len())
            .map(|i| {
                let a = points[i];
                let b = points[(i + 1) % points.len()];
                [a.p(), a.outgoing(), b.incoming(), b.p()]
            })
            .collect()
    }
    fn curves(&self) -> Vec<[Point; 4]> {
        Self::curves_for(&self.points)
    }
    fn compound_curves(&self) -> Vec<(bool, Vec<[Point; 4]>)> {
        std::iter::once((false, self.curves()))
            .chain(
                self.contours
                    .iter()
                    .map(|c| (c.role == Role::Hole, Self::curves_for(&c.points))),
            )
            .collect()
    }
    fn map_at(&self, t: f64) -> Result<geometry::Map, String> {
        let eps = 8. * f64::EPSILON * t.abs().max(self.end).max(1.);
        let t = if t.abs() <= eps { 0. } else { t };
        if !t.is_finite() || t < 0. || t >= self.end - eps {
            return Err("projective roto graph clock outside explicit half-open measured span; no extrapolation".into());
        }
        // For a same-source fit, the actual owning host supplies the held
        // picture's frame clock. Detached/manual graphs retain continuous
        // authored animation; no inferred time snapping here.
        // Explicit hold through the final sampled frame interval. Earlier
        // in-betweens linearly interpolate measured correspondences, not H
        // matrix coefficients or ordinary Bézier handles.
        let i = self.keys.partition_point(|k| k.t <= t).saturating_sub(1);
        let a = &self.keys[i];
        let q = if let Some(b) = self.keys.get(i + 1) {
            let u = (t - a.t) / (b.t - a.t);
            std::array::from_fn(|i| {
                std::array::from_fn(|j| a.quad[i][j] + u * (b.quad[i][j] - a.quad[i][j]))
            })
        } else {
            a.quad
        };
        geometry::Map::new(&self.reference_quad, &q, self.width, self.height)
    }
}
pub(super) fn has_bound(n: &GNode) -> bool {
    (n.kind == KIND || n.kind == joint::KIND || n.kind == joint::insert::KIND)
        && n.params.get("bound_target").is_some_and(|b| !b.is_null())
}
pub(super) fn validate_graph_bindings(g: &Graph) -> Result<(), String> {
    joint::insert::validate_graph_binding(g)?;
    for n in g.nodes.iter().filter(|n| has_bound(n)) {
        if n.inputs.get("source").map(String::as_str) != Some(SOURCE_FRAME) {
            return Err("projective roto fitted source contract requires the direct owning clip source, not another graph branch".into());
        }
        // This general graph's exposure integrates animated nodes while
        // keeping source/input pictures fixed. It is not a complete plate
        // shutter and must not move a fitted matte over the held picture.
        if g.nodes.iter().any(|n| n.kind == "exposure") {
            return Err(
                "projective roto fitted source contract cannot use frozen-input graph exposure"
                    .into(),
            );
        }
    }
    Ok(())
}
pub(super) fn validate(n: &GNode) -> Result<(), String> {
    if n.inputs.len() != 1 || !n.inputs.contains_key("source") {
        return Err("projective roto requires exactly one source input".into());
    }
    let s = Spec::parse(&n.params)?;
    // Verify contour simplicity at the reference and stable reprojection at
    // all measured instants before authoring. Render rechecks its exact
    // interpolated quad and projected contour at every invocation.
    let reference = geometry::Map::new(&s.reference_quad, &s.reference_quad, s.width, s.height)?;
    if s.contours.is_empty() && s.feather.is_none() && s.shape_keys.is_empty() {
        geometry::flatten(&reference, &s.curves(), s.tolerance_px)?;
    } else {
        geometry::flatten_compound(&reference, &s.compound_curves(), s.tolerance_px)?;
    }
    for k in &s.shape_keys {
        crate::guard::check();
        let map = s.map_at(k.t)?;
        geometry::flatten_compound(&map, &s.curves_at(k.t), s.tolerance_px)?;
    }
    for k in &s.keys {
        geometry::Map::new(&s.reference_quad, &k.quad, s.width, s.height)?;
    }
    Ok(())
}
pub(super) fn apply(source: &Frame, params: &Value, t: f64) -> Result<Frame, String> {
    if !crate::quality::v10() || crate::quality::managed_gamut().is_none() {
        return Err("projective roto requires current managed scene-linear graph".into());
    }
    let s = Spec::parse(params)?;
    if (source.w, source.h) != (s.width, s.height)
        || source.d.len()
            != s.width
                .checked_mul(s.height)
                .and_then(|n| n.checked_mul(4))
                .ok_or("projective roto input size overflow")?
    {
        return Err("projective roto source no longer matches the registered canvas; re-track or explicitly rebuild the graph".into());
    }
    let map = s.map_at(t)?;
    let coverage = if s.contours.is_empty() && s.feather.is_none() && s.shape_keys.is_empty() {
        let poly = geometry::flatten(&map, &s.curves(), s.tolerance_px)?;
        geometry::raster(&poly, s.width, s.height)?
    } else {
        let cs = geometry::flatten_compound(&map, &s.curves_at(t), s.tolerance_px)?;
        if let Some(f) = s.feather {
            feather::raster(&cs, s.width, s.height, f)?
        } else {
            geometry::raster_compound(&cs, s.width, s.height)?
        }
    };
    // Output allocates with the coverage plane still retained.
    crate::resource_limits::reserve(
        source
            .d
            .len()
            .checked_mul(4)
            .ok_or("projective roto output size overflow")?,
    )?;
    let mut out = Frame::try_new(s.width, s.height)?;
    for (i, cov) in coverage.into_iter().enumerate() {
        if i % 65536 == 0 {
            crate::guard::check();
        }
        let p = &source.d[i * 4..i * 4 + 4];
        let q = &mut out.d[i * 4..i * 4 + 4];
        let a = cov as f32;
        if s.output == Mode::Matte {
            q.copy_from_slice(&[a, a, a, 1.]);
        } else {
            if !(0.0..=1.).contains(&p[3]) || p[..3].iter().any(|v| !v.is_finite()) {
                return Err(
                    "projective roto cutout requires finite RGB and source coverage [0,1]".into(),
                );
            }
            q.copy_from_slice(p);
            q[3] *= a; // straight RGB, alpha only. Never double-premultiply.
        }
    }
    Ok(out)
}

// Persisted graph guard: include actual direct or nested generic declarations,
// live clips, canonical sequences, historical DAGs, transitions/templates and
// hooks. Older readers must fail closed; a nested generic graph cannot own
// the registration/reader contract of this typed node.
fn declares(v: &Value) -> bool {
    match v {
        Value::String(s) => {
            s == KIND
                || (s.contains(KIND)
                    && serde_json::from_str::<Value>(s)
                        .ok()
                        .is_some_and(|x| !x.is_string() && declares(&x)))
        }
        Value::Array(a) => a.iter().any(declares),
        Value::Object(o) => o.values().any(declares),
        _ => false,
    }
}
pub(super) fn nested_matte(n: &GNode) -> bool {
    n.kind == "effect"
        && n.params.get("effect_kind").and_then(Value::as_str) == Some("vfx_graph")
        && n.params
            .get("graph")
            .is_some_and(|v| declares(v) || joint::declares(v))
}
fn graph_has(v: &Value) -> bool {
    joint::graph_has(v)
        || v.get("nodes").and_then(Value::as_array).is_some_and(|a| {
            a.iter().any(|n| {
                n.get("type").and_then(Value::as_str) == Some(KIND)
                    || (n.get("type").and_then(Value::as_str) == Some("effect")
                        && n.pointer("/params/effect_kind").and_then(Value::as_str)
                            == Some("vfx_graph")
                        && n.pointer("/params/graph").is_some_and(declares))
            })
        })
}
pub(super) fn validate_wrapper(strings: &BTreeMap<String, String>) -> Result<(), String> {
    if strings.contains_key("wrapper_working_gamut") || strings.contains_key("ocio_domain") {
        if let Some(text) = strings
            .get("graph")
            .filter(|t| t.contains(KIND) || joint::kind_text(t))
        {
            let v: Value =
                serde_json::from_str(text).map_err(|e| format!("invalid graph JSON: {e}"))?;
            if graph_has(&v) {
                return Err("projective roto graph cannot use a color-domain wrapper".into());
            }
        }
    }
    Ok(())
}
fn graphs(c: &crate::model::Clip) -> impl Iterator<Item = (Value, Option<&Effect>)> + '_ {
    c.effects
        .iter()
        .filter(|e| e.kind == "vfx_graph")
        .filter_map(|e| {
            e.strings
                .get("graph")
                .filter(|s| s.contains(KIND) || joint::kind_text(s))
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
fn declares_field(v: &Value, field: &str) -> bool {
    match v {
        Value::String(s) => {
            s.contains(field)
                && serde_json::from_str::<Value>(s)
                    .ok()
                    .is_some_and(|x| !x.is_string() && declares_field(&x, field))
        }
        Value::Array(a) => a.iter().any(|v| declares_field(v, field)),
        Value::Object(o) => {
            (o.get("type").and_then(Value::as_str) == Some(KIND)
                && o.get("params").is_some_and(|p| p.get(field).is_some()))
                || (o.contains_key("fit_id")
                    && o.contains_key("target_clip_id")
                    && o.contains_key(field))
                || o.values().any(|v| declares_field(v, field))
        }
        _ => false,
    }
}
fn tracks_have_field(t: &[Track], field: &str) -> bool {
    t.iter().flat_map(|t| &t.clips).any(|c| {
        graphs(c).any(|(v, _)| declares_field(&v, field))
            || matches!(&c.source,Source::Precomp{tracks:n,..} if tracks_have_field(n,field))
    })
}
fn project_has_field(p: &Project, field: &str) -> bool {
    tracks_have_field(&p.tracks, field)
        || p.editorial
            .sequences
            .values()
            .any(|s| tracks_have_field(&s.tracks, field))
        || p.editorial
            .sequence_versions
            .values()
            .flat_map(|v| v.values())
            .flat_map(|v| v.sources.values())
            .any(|s| tracks_have_field(&s.tracks, field))
        || p.templates.iter().any(|t| {
            t.ops.iter().any(|v| declares_field(v, field))
                || t.params
                    .iter()
                    .filter_map(|p| p.default.as_ref())
                    .any(|v| declares_field(v, field))
        })
        || p.hooks
            .values()
            .flatten()
            .any(|h| declares_field(&h.args, field))
}
pub(crate) fn project_has_compound(p: &Project) -> bool {
    project_has_field(p, "contours")
}
pub(crate) fn project_has_feather(p: &Project) -> bool {
    project_has_field(p, "feather")
}
pub(crate) fn project_has_shapes(p: &Project) -> bool {
    project_has_field(p, "shape_keys")
}
pub(crate) fn validate_author_shape_keys(v: &Value) -> Result<(), String> {
    shapes::check_key_counts(v)?;
    if let Some(keys) = v.get("shape_keys").and_then(Value::as_array) {
        let mut last = 0.;
        for v in keys {
            let k = shapes::ShapeKey::deserialize(v)
                .map_err(|e| format!("projective roto shape_keys: {e}"))?;
            if !k.t.is_finite() || k.t <= last {
                return Err("projective roto shape_keys require increasing times after t=0".into());
            }
            last = k.t;
        }
    }
    Ok(())
}
fn declares_recorded_resample(v: &Value) -> bool {
    match v {
        Value::String(s) => {
            s.contains("linear_resample")
                && serde_json::from_str::<Value>(s)
                    .ok()
                    .is_some_and(|v| !v.is_string() && declares_recorded_resample(&v))
        }
        Value::Array(a) => a.iter().any(declares_recorded_resample),
        Value::Object(o) => {
            (o.get("type").and_then(Value::as_str) == Some(KIND)
                && o.get("params")
                    .and_then(|p| p.get("bound_target"))
                    .is_some_and(|b| b.get("linear_resample").is_some()))
                || o.values().any(declares_recorded_resample)
        }
        _ => false,
    }
}
fn tracks_have_recorded_resample(t: &[Track]) -> bool {
    t.iter().flat_map(|t| &t.clips).any(|c| {
        graphs(c).any(|(v, _)| declares_recorded_resample(&v))
            || matches!(&c.source,Source::Precomp{tracks:n,..} if tracks_have_recorded_resample(n))
    })
}
pub(crate) fn project_has_recorded_resample(p: &Project) -> bool {
    tracks_have_recorded_resample(&p.tracks)
        || p.editorial
            .sequences
            .values()
            .any(|s| tracks_have_recorded_resample(&s.tracks))
        || p.editorial
            .sequence_versions
            .values()
            .flat_map(|v| v.values())
            .flat_map(|v| v.sources.values())
            .any(|s| tracks_have_recorded_resample(&s.tracks))
        || p.templates.iter().any(|t| {
            t.ops.iter().any(declares_recorded_resample)
                || t.params
                    .iter()
                    .filter_map(|p| p.default.as_ref())
                    .any(declares_recorded_resample)
        })
        || p.hooks
            .values()
            .flatten()
            .any(|h| declares_recorded_resample(&h.args))
}
fn tracks_have(t: &[Track]) -> bool {
    t.iter().flat_map(|t| &t.clips).any(|c| {
        graphs(c).next().is_some()
            || matches!(&c.source,Source::Precomp{tracks:n,..} if tracks_have(n))
    })
}
fn adjustment_host(c: &Clip) -> Result<(), String> {
    if matches!(c.source, Source::Adjustment) && graphs(c).next().is_some() {
        return Err("projective roto cannot use an adjustment layer: precompose the backdrop into a picture layer to preserve matte alpha".into());
    }
    Ok(())
}
fn managed(p: &Project) -> bool {
    p.v10() && p.color_pipeline.enabled && !p.color_pipeline.is_reference_display_master()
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
fn check_bound_target(p: &Project, c: &Clip, e: &Effect, params: &Value) -> Result<(), String> {
    let Some(value) = params.get("bound_target").filter(|v| !v.is_null()) else {
        return Ok(());
    };
    let b = BoundTarget::deserialize(value)
        .map_err(|e| format!("projective roto bound target: {e}"))?;
    let end = params
        .get("end")
        .and_then(Value::as_f64)
        .ok_or("projective roto bound target lacks end")?;
    let fail = || {
        "projective roto tracked source-clock drift: remove/rebuild or re-track before source slip, replacement, fit, retime or out-of-span extension".to_string()
    };
    if !b.valid()
        || [c.in_point, c.duration, c.start, c.speed, p.fps, end]
            .iter()
            .any(|v| !v.is_finite())
        || c.in_point < 0.
        || c.duration <= 0.
        || end <= 0.
        || !matches!(&c.source,Source::Media{asset} if asset==&b.asset_id)
        || p.fps != b.fps
        || p.frame_blend_conform != b.frame_blend
        || c.speed != b.speed
        || c.retimed()
        || !matches!(c.time_mode, TimeMode::Normal)
        || c.posterize_fps != 0.
        || crate::reframe::active(c)
        || c.props.get("fit").map_or(b.fit != 0., |q| {
            q.base != b.fit || !q.keys.is_empty() || !q.expr.is_empty()
        })
        || c.props
            .get("flow_blur")
            .is_some_and(|q| q.base != 0. || !q.keys.is_empty() || !q.expr.is_empty())
        || e.params.contains_key("graph_time")
    {
        return Err(fail());
    }
    if b.linear_resample
        .is_some_and(|recorded| recorded != p.color_pipeline.linear_resample)
    {
        return Err("projective roto fitted source resampling drift: changing linear_resample may move source features on the registered canvas; restore the recorded mode or re-track".into());
    }
    let offset = match e.params.get("graph_offset") {
        None => 0.,
        Some(q) if q.base.is_finite() && q.keys.is_empty() && q.expr.is_empty() => q.base,
        _ => return Err(fail()),
    };
    let expected = b.in_point + offset * b.speed;
    let epsilon = 8.
        * f64::EPSILON
        * expected
            .abs()
            .max(c.in_point.abs())
            .max(c.start.abs())
            .max(end.abs())
            .max(1.);
    if !expected.is_finite()
        || offset < -epsilon
        || offset + c.duration > end + epsilon
        || (expected - c.in_point).abs() > epsilon
    {
        return Err(fail());
    }
    let shift_frames = offset * b.fps;
    if !shift_frames.is_finite() || (shift_frames - shift_frames.round()).abs() > 1e-6 {
        return Err("projective roto fitted source-clock drift: head shifts must align to the measured project frame grid".into());
    }
    if offset > epsilon {
        // The legacy constant-speed compressed decoder seeks newly at the
        // clip's in-point then conforms cadence. A changed head can therefore
        // choose different source pictures, even with matching fps metadata.
        // Only the fixed single-frame native pixel source is currently
        // certifiable without re-decoding the original registered grid.
        let fixed = p
            .assets
            .get(&b.asset_id)
            .is_some_and(|a| a.path.ends_with(".kimopx"));
        if !fixed {
            return Err("projective roto fitted source-clock drift: compressed/other media head shift may reset conform phase; re-track or pre-bake to a verified fixed decode grid before splitting or trimming the head".into());
        }
    }
    // The binding captures pre-effect source geometry. Upstream spatial
    // effects would invalidate it. Post-effects operate on picture+matte.
    if c.effects
        .iter()
        .take_while(|other| other.id != e.id)
        .any(|other| {
            !matches!(other.kind.as_str(), "grade" | "color_wheels" | "hsl")
                || !other.strings.is_empty()
        })
    {
        return Err("projective roto fitted source must precede spatial/temporal effects".into());
    }
    let controlled = |effect: Option<&str>, property: &str| {
        effect == Some(e.id.as_str()) && matches!(property, "graph_time" | "graph_offset")
            || effect.is_none()
                && matches!(property, "fit" | "flow_blur" | "reframe_x" | "reframe_y")
    };
    if p.links
        .iter()
        .any(|l| l.clip_id == c.id && controlled(l.effect_id.as_deref(), &l.property))
        || p.expr_scripts
            .iter()
            .any(|l| l.clip_id == c.id && controlled(l.effect_id.as_deref(), &l.property))
    {
        return Err("projective roto fitted source-clock controls cannot be linked or expression-script driven".into());
    }
    Ok(())
}
/// Match the picture the native decoder actually owns at this clip-local
/// instant. Clamp only its true half-open final frame (the host decoder's
/// legacy epsilon can select the exclusive out-point just before the end),
/// never an arbitrary short/missing decode window.
pub(crate) fn host_frame_clock(
    p: &Project,
    c: &Clip,
    e: &Effect,
    params: &Value,
    local: f64,
    cache: &crate::render::Cache,
    exact_source: bool,
) -> Result<(f64,usize), String> {
    if params.get("planes").is_some() {
        joint::check_bound(p, c, e, params)?;
    }
    check_bound_target(p, c, e, params)?;
    if params.get("bound_target").is_none_or(Value::is_null) {
        return Err("projective roto fitted source contract is absent".into());
    }
    if !local.is_finite() || local < 0. || local >= c.duration {
        return Err("projective roto owning clip time outside its half-open source span".into());
    }
    let mut total = crate::render::media_total(c, p.fps);
    if params.get("planes").is_some() {
        let frames=c.duration*p.fps;let rounded=frames.round();
        if (frames-rounded).abs()<1e-6{total=(rounded as usize).max(1);}
    }
    let index = crate::render::media_index(c, local, p.fps).min(total - 1);
    if params.get("planes").is_some() {
        let sha=params.get("source_sha256").and_then(Value::as_str).ok_or("multi-plane roto missing reviewed source SHA256")?;
        if exact_source || !cache.multi_plane_snapshot_verified(&c.id,sha,index) {
            return Err("multi-plane roto requires exact prepared immutable SHA256 snapshot picture; sparse/temporal source bypass is not admitted".into());
        }
    }
    // A normal media draw must really have the requested picture; older
    // generic media paths can clamp against a shorter decode window. The
    // temporal resolver separately checks exact coverage before returning
    // its sparse frame and marks that scoped source as checked.
    if !exact_source
        && !cache
            .frames_of(&c.id)
            .is_some_and(|f| f.covers(index, index))
    {
        return Err("projective roto fitted source frame is not exactly prepared; no arbitrary edge-frame substitution".into());
    }
    let offset = e.params.get("graph_offset").map_or(0., |q| q.base);
    let t = index as f64 / p.fps + offset;
    if !t.is_finite() {
        return Err("projective roto sampled frame clock is nonfinite".into());
    }
    Ok((t,index))
}

fn live_binding(p: &Project, t: &[Track]) -> Result<(), String> {
    for c in t.iter().flat_map(|t| &t.clips) {
        adjustment_host(c)?;
        // No repeated graph parsing for ordinary graph effects. Only the
        // opt-in fitted source-clock contract needs pre-render verification.
        for e in c.effects.iter().filter(|e| e.kind == "vfx_graph") {
            let Some(raw) = e.strings.get("graph").filter(|s| {
                (s.contains(KIND) || joint::kind_text(s)) && s.contains("bound_target")
            }) else {
                continue;
            };
            let v: Value = serde_json::from_str(raw)
                .map_err(|e| format!("projective roto graph JSON: {e}"))?;
            for n in v
                .get("nodes")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter(|n| {
                    matches!(
                        n.get("type").and_then(Value::as_str),
                        Some(KIND) | Some(joint::KIND) | Some(joint::insert::KIND)
                    )
                })
            {
                let params = n.get("params").unwrap_or(&Value::Null);
                if matches!(n.get("type").and_then(Value::as_str),Some(joint::KIND)|Some(joint::insert::KIND)) {
                    joint::check_bound(p, c, e, params)?;
                }
                check_bound_target(p, c, e, params)?;
            }
        }
        if let Source::Precomp { tracks: n, .. } = &c.source {
            live_binding(p, n)?;
        }
    }
    Ok(())
}
pub(crate) fn validate_render_project(p: &Project) -> Result<(), String> {
    if !managed(p)
        && (tracks_have(&p.tracks)
            || p.editorial
                .sequences
                .values()
                .any(|s| tracks_have(&s.tracks)))
    {
        return Err("projective roto requires current managed scene-linear project".into());
    }
    live_binding(p, &p.tracks)?;
    // Canonical scenes render through their own nested project and guard.
    Ok(())
}
pub(crate) fn validate_project(p: &Project) -> Result<(), String> {
    fn walk(p: &Project, t: &[Track], historical: bool) -> Result<(), String> {
        for c in t.iter().flat_map(|t| &t.clips) {
            adjustment_host(c)?;
            for (v, e) in graphs(c) {
                let Some(e) = e else {
                    return Err("projective roto requires a clip-local graph, not a normalized transition clock".into());
                };
                validate_wrapper(&e.strings)?;
                joint::validate_effect(e)?;
                if !historical {
                    if !managed(p) {
                        return Err(
                            "projective roto requires current managed scene-linear project".into(),
                        );
                    }
                    for n in v
                        .get("nodes")
                        .and_then(Value::as_array)
                        .into_iter()
                        .flatten()
                        .filter(|n| {
                            matches!(
                                n.get("type").and_then(Value::as_str),
                                Some(KIND) | Some(joint::KIND) | Some(joint::insert::KIND)
                            )
                        })
                    {
                        if n.pointer("/params/width").and_then(Value::as_u64)
                            != Some(p.width as u64)
                            || n.pointer("/params/height").and_then(Value::as_u64)
                                != Some(p.height as u64)
                        {
                            return Err("projective roto registered graph canvas differs from project; re-track or remove/rebuild graph before resize".into());
                        }
                        let params = n.get("params").unwrap_or(&Value::Null);
                        if matches!(n.get("type").and_then(Value::as_str),Some(joint::KIND)|Some(joint::insert::KIND)) {
                            joint::check_bound(p, c, e, params)?;
                        }
                        check_bound_target(p, c, e, params)?;
                    }
                }
                super::program::cached(&v.to_string(), false)?;
            }
            if let Source::Precomp { tracks: n, .. } = &c.source {
                walk(p, n, historical)?;
            }
        }
        Ok(())
    }
    walk(p, &p.tracks, false)?;
    for s in p.editorial.sequences.values() {
        walk(p, &s.tracks, false)?;
    }
    for rev in p
        .editorial
        .sequence_versions
        .values()
        .flat_map(|v| v.values())
    {
        crate::guard::check();
        for s in rev.sources.values() {
            walk(p, &s.tracks, true)?;
        }
    }
    Ok(())
}
