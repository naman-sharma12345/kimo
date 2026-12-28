//! Verified planar plate replacement: one hard tracked screen and 1..3
//! independently tracked convex occluders. The screen texture is integrated
//! over its actual visible projected texel cells, not raster alpha masks.
use super::*;
use crate::vfx_graph::SOURCE_FRAME;
use serde::Deserialize;
mod kernel;
pub(in crate::vfx_graph) const KIND: &str = "tracked_plate_insert";
pub(crate) const TOOL: &str = "apply_track_fit_plate_insert";
pub(crate) const MINIFY: &str = "projected_texel_area_minify";
pub(crate) const BILINEAR: &str = "projected_bilinear_integral";
const UNIT: [[f64; 2]; 4] = [[0., 0.], [1., 0.], [1., 1.], [0., 1.]];
const MAX_TEXELS: usize = 1_048_576;
const MAX_REHEARSAL_TEXELS: usize = 32_000_000;
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct TextureBinding {
    screen_id: String,
    texture_width: usize,
    texture_height: usize,
    texture_sha256: String,
    working_gamut: usize,
    alpha_mode: String,
    filter: String,
    #[serde(default)]
    soft_holdouts: Vec<SoftHold>,
    sealed_batch_id: String,
    acquisition_sha256: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SoftHold {
    role_id: String,
    edges: Vec<EdgeWidth>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct EdgeWidth {
    inner_px: f64,
    outer_px: f64,
}
struct Insert {
    joint: Joint,
    texture: TextureBinding,
    widths: Vec<Option<Vec<[f64; 2]>>>,
    screen: usize,
}
fn texture(v: &Value) -> Result<TextureBinding, String> {
    if let Some(soft) = v["insert"].get("soft_holdouts") {
        let roles = soft
            .as_array()
            .filter(|a| (1..=3).contains(&a.len()))
            .ok_or("plate insert soft_holdouts requires 1..3 explicit occluder roles")?;
        for role in roles {
            if role
                .get("edges")
                .and_then(Value::as_array)
                .is_none_or(|a| !(3..=16).contains(&a.len()))
            {
                return Err("plate insert soft holdout requires 3..16 edge width pairs".into());
            }
        }
    }
    let t = TextureBinding::deserialize(
        v.get("insert")
            .ok_or("plate insert missing reviewed texture binding")?,
    )
    .map_err(|e| format!("plate insert texture binding: {e}"))?;
    if !id_ok(&t.screen_id)
        || !sha_ok(&t.texture_sha256)
        || t.texture_width == 0
        || t.texture_height == 0
        || t.texture_width > 4096
        || t.texture_height > 4096
        || t.texture_width
            .checked_mul(t.texture_height)
            .is_none_or(|n| n > MAX_TEXELS)
        || t.working_gamut > 7
        || t.alpha_mode != "straight"
        || !matches!(t.filter.as_str(), MINIFY | BILINEAR)
        || !t.sealed_batch_id.starts_with("sealed:")
        || t.sealed_batch_id.len() > 128
        || !sha_ok(&t.acquisition_sha256)
    {
        return Err("plate insert requires bounded exact SHA FLOAT straight texture, explicit working gamut and recognized projected texture filter profile".into());
    }
    if !t.soft_holdouts.is_empty() && t.filter != BILINEAR {
        return Err("plate insert soft holdouts require projected_bilinear_integral".into());
    }
    Ok(t)
}
pub(crate) fn expression_for(screen: &str, roles: &[&str]) -> Result<Value, String> {
    let mut holds = roles.iter().filter(|id| **id != screen);
    let a = holds
        .next()
        .ok_or("plate insert requires at least one independently tracked occluder")?;
    let union = holds.fold(
        serde_json::json!(a),
        |v, id| serde_json::json!({"op":"union","args":[v,id]}),
    );
    Ok(serde_json::json!({"op":"subtract","args":[screen,union]}))
}
fn parse(v: &Value) -> Result<Insert, String> {
    let texture = texture(v)?;
    let mut base = v.clone();
    base.as_object_mut()
        .ok_or("plate insert params must be object")?
        .remove("insert");
    let joint = super::parse(&base)?;
    let roles = v["planes"]
        .as_array()
        .ok_or("plate insert missing measured roles")?
        .iter()
        .map(|p| p["id"].as_str().ok_or("plate insert missing role ID"))
        .collect::<Result<Vec<_>, _>>()?;
    let screen = roles
        .iter()
        .position(|id| *id == texture.screen_id)
        .ok_or("plate insert unknown measured screen role")?;
    if base["expression"] != expression_for(&texture.screen_id, &roles)?
        || joint.output != Mode::Matte
    {
        return Err(
            "plate insert requires screen minus union of all other measured occluder roles".into(),
        );
    }
    for (i, p) in joint.planes.iter().enumerate() {
        let n = p.points.len();
        if !p.contours.is_empty()
            || !p.shape_keys.is_empty()
            || p.feather.is_some()
            || p.points
                .iter()
                .any(|v| v.ix != 0. || v.iy != 0. || v.ox != 0. || v.oy != 0.)
            || if i == screen {
                n != 4
            } else {
                !(3..=16).contains(&n)
            }
        {
            return Err("plate insert admits four straight screen corners and 3..16 convex straight occluder vertices; no curves, holes, feather or shape-key animation".into());
        }
    }
    let mut seen = std::collections::BTreeSet::new();
    for h in &texture.soft_holdouts {
        let idx = roles
            .iter()
            .position(|&s| s == h.role_id)
            .ok_or("plate insert unknown soft holdout role")?;
        if idx == screen || !seen.insert(idx) || h.edges.len() != joint.planes[idx].points.len() {
            return Err("plate insert soft holdout role must be a unique occluder with one width pair per ordered edge".into());
        }
        if h.edges.iter().any(|e| {
            [e.inner_px, e.outer_px]
                .into_iter()
                .any(|w| !(1. / 256. ..=4096.).contains(&w))
        }) {
            return Err(
                "plate insert soft holdout widths must each be 1/256..4096 projected pixels".into(),
            );
        }
    }
    let widths: Vec<_> = roles
        .iter()
        .enumerate()
        .filter(|(i, _)| *i != screen)
        .map(|(_, id)| {
            texture
                .soft_holdouts
                .iter()
                .find(|h| h.role_id == **id)
                .map(|h| {
                    h.edges
                        .iter()
                        .map(|e| [e.inner_px, e.outer_px])
                        .collect::<Vec<_>>()
                })
        })
        .collect();
    Ok(Insert {
        widths,
        joint,
        texture,
        screen,
    })
}
fn convex(p: &[[f64; 2]]) -> bool {
    p.len() >= 3
        && (0..p.len()).all(|i| {
            let j = (i + 1) % p.len();
            (0..p.len()).all(|k| {
                if k == i || k == j {
                    return true;
                }
                let a = p[i];
                let b = p[j];
                let c = p[k];
                let z = (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0]);
                z.is_finite() && z > 0.
            })
        })
}

impl Insert {
    fn geometry(&self, t: f64) -> Result<(geometry::Map, Vec<Vec<[f64; 2]>>), String> {
        let (w, h) = (self.joint.width, self.joint.height);
        let mut screen = None;
        let mut holds = Vec::new();
        for (i, p) in self.joint.planes.iter().enumerate() {
            let map = p.map_at(t)?;
            let points = p
                .points
                .iter()
                .map(|v| map.point(v.p()))
                .collect::<Result<Vec<_>, _>>()?;
            if !convex(&points) {
                return Err(
                    "plate insert projected chart/occluder must remain positive convex".into(),
                );
            }
            if i == self.screen {
                let q: [[f64; 2]; 4] =
                    std::array::from_fn(|j| [points[j][0] / w as f64, points[j][1] / h as f64]);
                screen = Some(geometry::Map::new(&UNIT, &q, w, h)?);
            } else {
                holds.push(points);
            }
        }
        Ok((screen.ok_or("plate insert missing screen chart")?, holds))
    }
    fn raster(&self, t: f64, tex: &Frame) -> Result<kernel::Raster, String> {
        let (tw, th) = (self.texture.texture_width, self.texture.texture_height);
        if (tex.w, tex.h) != (tw, th) {
            return Err("plate insert texture differs from reviewed dimensions".into());
        }
        let (chart, holds) = self.geometry(t)?;
        if self.texture.filter == BILINEAR {
            let count = (tw + 2)
                .checked_mul(th + 2)
                .ok_or("plate insert bilinear lattice overflow")?;
            crate::resource_limits::reserve(
                count
                    .checked_mul(16)
                    .ok_or("plate insert bilinear lattice bytes overflow")?,
            )?;
            let mut lattice = Vec::new();
            lattice
                .try_reserve_exact(count)
                .map_err(|e| e.to_string())?;
            for y in 0..=th + 1 {
                crate::guard::check();
                for x in 0..=tw + 1 {
                    lattice.push(
                        chart.point([
                            kernel::bilinear::axis(tw, x),
                            kernel::bilinear::axis(th, y),
                        ])?,
                    );
                }
            }
            let inverse = chart.inverse_unit_chart()?;
            if !self.texture.soft_holdouts.is_empty() {
                return kernel::bilinear::raster_profile(
                    self.joint.width,
                    self.joint.height,
                    tw,
                    th,
                    &lattice,
                    &tex.d,
                    &holds,
                    &self.widths,
                    |p| inverse.homogeneous(p),
                );
            }
            return kernel::bilinear::raster(
                self.joint.width,
                self.joint.height,
                tw,
                th,
                &lattice,
                &tex.d,
                &holds,
                |p| inverse.homogeneous(p),
            );
        }
        let count = (tw + 1)
            .checked_mul(th + 1)
            .ok_or("plate insert lattice overflow")?;
        crate::resource_limits::reserve(
            count
                .checked_mul(16)
                .ok_or("plate insert lattice bytes overflow")?,
        )?;
        let mut lattice = Vec::new();
        lattice
            .try_reserve_exact(count)
            .map_err(|e| e.to_string())?;
        for y in 0..=th {
            crate::guard::check();
            for x in 0..=tw {
                lattice.push(chart.point([x as f64 / tw as f64, y as f64 / th as f64])?);
            }
        }
        kernel::raster(
            self.joint.width,
            self.joint.height,
            tw,
            th,
            &lattice,
            &tex.d,
            &holds,
        )
    }
}
pub(in crate::vfx_graph) fn validate(n: &GNode) -> Result<(), String> {
    if n.inputs.len() != 1 || n.inputs.get("source").map(String::as_str) != Some(SOURCE_FRAME) {
        return Err("plate insert requires actual direct host source frame".into());
    }
    let s = parse(&n.params)?;
    for k in &s.joint.planes[s.screen].keys {
        crate::guard::check();
        s.geometry(k.t)?;
    }
    Ok(())
}
pub(in crate::vfx_graph) fn validate_graph_binding(g: &Graph) -> Result<(), String> {
    if g.nodes.iter().filter(|n| n.kind == KIND).count() > 0
        && g.nodes
            .iter()
            .filter(|n| super::super::has_bound(n))
            .count()
            != 1
    {
        return Err(
            "plate insert permits exactly one fitted source-clock node per owning graph".into(),
        );
    }
    Ok(())
}
pub(crate) fn read_texture(path: &str, params: &Value) -> Result<Frame, String> {
    let t = texture(params)?;
    let f = crate::ext::track_diag::read_reviewed_texture(
        path,
        &t.texture_sha256,
        t.texture_width,
        t.texture_height,
    )
    .map_err(|e| format!("plate insert texture SHA/raster verification: {e}"))?;
    if f.d.chunks_exact(4).any(|p| !(0. ..=1.).contains(&p[3])) {
        return Err("plate insert texture requires straight FLOAT physical alpha".into());
    }
    Ok(f)
}
pub(crate) fn rehearse(params: &Value, tex: &Frame) -> Result<Value, String> {
    let s = parse(params)?;
    let n = s.joint.planes[s.screen].keys.len();
    if s.texture
        .texture_width
        .checked_mul(s.texture.texture_height)
        .and_then(|n0| n0.checked_mul(n))
        .is_none_or(|v| v > MAX_REHEARSAL_TEXELS)
    {
        return Err("plate insert full measured rehearsal exceeds 32 million texel-frames".into());
    }
    let mut rows = Vec::with_capacity(n);
    let mut aggregate_work = 0usize;
    for (i, k) in s.joint.planes[s.screen].keys.iter().enumerate() {
        crate::guard::check();
        let r = s
            .raster(k.t, tex)
            .map_err(|e| format!("plate insert measured frame {i}: {e}"))?;
        aggregate_work = aggregate_work
            .checked_add(r.work)
            .filter(|v| *v <= 1_000_000_000)
            .ok_or("plate insert full measured analytic work budget exceeded")?;
        let (touched, area, alpha) = r.summary()?;
        let mut row = serde_json::json!({"frame":i,"visible_geometric_area":area,"integrated_insert_alpha":alpha,"touched_pixels":touched,"max_projected_texel_edge_px":r.max_edge,"analytic_work":r.work});
        if let Some((relative, evaluations)) = r.quadrature {
            row["filter"] = serde_json::json!(BILINEAR);
            row["max_projected_interpolation_cell_edge_px"] = serde_json::json!(r.max_edge);
            row["max_relative_basis_quadrature_error_bound"] = serde_json::json!(relative);
            row["quadrature_evaluations"] = serde_json::json!(evaluations);
            // Sample-center interpolation cells are not texel cells.
            row.as_object_mut()
                .unwrap()
                .remove("max_projected_texel_edge_px");
        }
        if !s.texture.soft_holdouts.is_empty() {
            row.as_object_mut()
                .unwrap()
                .remove("visible_geometric_area");
            row["integrated_holdout_transmission_area"] = serde_json::json!(area);
            row["visibility_profile"] = serde_json::json!("projected_convex_miter_smoothstep_v1");
        }
        rows.push(row);
    }
    Ok(serde_json::json!(rows))
}
pub(in crate::vfx_graph) fn apply(
    source: &Frame,
    params: &Value,
    t: f64,
    tex: &Frame,
) -> Result<Frame, String> {
    if !crate::quality::v10() || crate::quality::managed_gamut().is_none() {
        return Err("plate insert requires native current managed working-light graph".into());
    }
    let s = parse(params)?;
    if (source.w, source.h) != (s.joint.width, s.joint.height) {
        return Err("plate insert host raster differs from registered measured picture".into());
    }
    let r = s.raster(t, tex)?;
    let mut out = Frame::try_new(source.w, source.h)?;
    if out.d.len() != source.d.len() {
        return Err("plate insert host raster word count mismatch".into());
    }
    out.d.copy_from_slice(&source.d);
    r.composite(&mut out.d, out.w, out.h)?;
    Ok(out)
}
fn contains(v: &Value) -> bool {
    v.get("nodes").and_then(Value::as_array).is_some_and(|a| {
        a.iter()
            .any(|n| n.get("type").and_then(Value::as_str) == Some(KIND))
    })
}
pub(crate) fn graph_has_typed(g: &Graph) -> bool {
    g.nodes.iter().any(|n| n.kind == KIND)
}
pub(super) fn validate_effect(e: &Effect) -> Result<(), String> {
    if let Some(raw) = e.strings.get("graph").filter(|s| s.contains(KIND)) {
        let v: Value = serde_json::from_str(raw).map_err(|e| e.to_string())?;
        if contains(&v)
            && e.strings
                .get("aux_path")
                .is_none_or(|p| p.is_empty() || !p.to_ascii_lowercase().ends_with(".kimopx"))
        {
            return Err(
                "plate insert requires explicit registered external verified KIMOPX texture path"
                    .into(),
            );
        }
    }
    Ok(())
}
pub(super) fn check_bound(p: &Project, c: &Clip, e: &Effect, params: &Value) -> Result<(), String> {
    let t = texture(params)?;
    validate_effect(e)?;
    if t.working_gamut != p.color_pipeline.working_gamut
        || c.mask.is_some()
        || c.effects
            .iter()
            .take_while(|q| q.id != e.id)
            .next()
            .is_some()
    {
        return Err("plate insert requires recorded scene-linear working gamut and exact raw unmasked host before any other effects".into());
    }
    Ok(())
}
fn declares(v: &Value) -> bool {
    match v {
        Value::String(s) => {
            s == KIND
                || s == TOOL
                || ((s.contains(KIND) || s.contains(TOOL))
                    && serde_json::from_str::<Value>(s)
                        .ok()
                        .is_some_and(|x| !x.is_string() && declares(&x)))
        }
        Value::Array(a) => a.iter().any(declares),
        Value::Object(o) => o.values().any(declares),
        _ => false,
    }
}
fn tracks_have(t: &[Track], pred: fn(&Value) -> bool) -> bool {
    t.iter().flat_map(|t| &t.clips).any(|c| {
        super::super::graphs(c).any(|(v, _)| pred(&v))
            || matches!(&c.source,Source::Precomp{tracks:n,..} if tracks_have(n,pred))
    })
}
fn project_declares(p: &Project, pred: fn(&Value) -> bool) -> bool {
    tracks_have(&p.tracks, pred)
        || p.editorial
            .sequences
            .values()
            .any(|s| tracks_have(&s.tracks, pred))
        || p.editorial
            .sequence_versions
            .values()
            .flat_map(|v| v.values())
            .flat_map(|v| v.sources.values())
            .any(|s| tracks_have(&s.tracks, pred))
        || p.templates.iter().any(|t| {
            t.ops.iter().any(pred) || t.params.iter().filter_map(|p| p.default.as_ref()).any(pred)
        })
        || p.hooks.values().flatten().any(|h| pred(&h.args))
}
pub(crate) fn project_has(p: &Project) -> bool {
    project_declares(p, declares)
}
fn declares_bilinear(v: &Value) -> bool {
    match v {
        Value::String(s) => {
            s == BILINEAR
                || (s.contains(BILINEAR)
                    && serde_json::from_str::<Value>(s)
                        .ok()
                        .is_some_and(|x| !x.is_string() && declares_bilinear(&x)))
        }
        Value::Array(a) => a.iter().any(declares_bilinear),
        Value::Object(o) => o.values().any(declares_bilinear),
        _ => false,
    }
}
pub(crate) fn project_has_bilinear(p: &Project) -> bool {
    project_declares(p, declares_bilinear)
}

// Persisted graphs and deferred authoring requests must not silently downgrade.
fn declares_soft(v: &Value) -> bool {
    match v {
        Value::String(s) => {
            s.contains("soft_holdouts")
                && serde_json::from_str::<Value>(s)
                    .ok()
                    .is_some_and(|x| !x.is_string() && declares_soft(&x))
        }
        Value::Array(a) => a.iter().any(declares_soft),
        Value::Object(o) => o.contains_key("soft_holdouts") || o.values().any(declares_soft),
        _ => false,
    }
}
pub(crate) fn project_has_soft(p: &Project) -> bool {
    project_declares(p, declares_soft)
}
