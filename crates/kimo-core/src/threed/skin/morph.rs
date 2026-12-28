//! Native sparse additive blendshapes, evaluated in bind space before skinning.
use super::{valid_id, Stream};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
const MAX_TARGETS: usize = 64;
const MAX_DELTAS: usize = 1_000_000;
const MAX_KEYS: usize = 4096;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MorphDelta {
    pub vertex: u32,
    pub position: [f64; 3],
    pub normal: [f64; 3],
    /// Authored tangent direction delta; handedness remains the bind sign.
    pub tangent: [f64; 3],
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MorphKey {
    pub time: f64,
    pub weight: f64,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MorphTarget {
    pub id: String,
    pub weight: f64,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub keys: Vec<MorphKey>,
    /// Sparse vertex-indexed deltas, ascending unique indices.
    pub deltas: Vec<MorphDelta>,
}
impl MorphTarget {
    pub(crate) fn at(&self, t: f64) -> f64 {
        if self.keys.is_empty() {
            return self.weight;
        }
        let i = self.keys.partition_point(|k| k.time <= t);
        if i == 0 {
            return self.keys[0].weight;
        }
        if i == self.keys.len() {
            return self.keys[i - 1].weight;
        }
        let (a, b) = (&self.keys[i - 1], &self.keys[i]);
        let u = (t - a.time) / (b.time - a.time);
        a.weight * (1. - u) + b.weight * u
    }
    pub(crate) fn max_weight(&self, start: f64, end: f64) -> f64 {
        self.keys
            .iter()
            .filter(|k| k.time > start && k.time < end)
            .map(|k| k.weight)
            .fold(self.at(start).max(self.at(end)), f64::max)
    }
}
fn weight_ok(w: f64) -> bool {
    w.is_finite() && (0. ..=1.).contains(&w)
}
pub(super) fn validate(targets: &[MorphTarget], vertices: usize) -> Result<(), String> {
    if targets.len() > MAX_TARGETS {
        return Err("morph: max64 targets per skin".into());
    }
    let mut ids = HashSet::new();
    let mut n = 0usize;
    let mut keys = 0usize;
    for m in targets {
        if !valid_id(&m.id) || !ids.insert(m.id.as_str()) {
            return Err("morph target IDs must be unique ASCII identifiers".into());
        }
        if !weight_ok(m.weight) {
            return Err("morph weights require finite 0..1 values".into());
        }
        keys = keys.saturating_add(m.keys.len());
        n = n.saturating_add(m.deltas.len());
        if m.deltas.is_empty()
            || n > MAX_DELTAS
            || n as u64 > crate::resource_limits::current().max_samples
            || m.keys.len() > MAX_KEYS
            || keys > 65536
        {
            return Err("limit_exceeded: morph target deltas/keys budget".into());
        }
        let mut last = None;
        for k in &m.keys {
            if !k.time.is_finite()
                || !weight_ok(k.weight)
                || last.is_some_and(|t: f64| k.time <= t || !(k.time - t).is_finite())
            {
                return Err(
                    "morph keys require finite strictly increasing times and 0..1 weights".into(),
                );
            }
            last = Some(k.time);
        }
        let mut prev = None;
        for (i, d) in m.deltas.iter().enumerate() {
            if i % 4096 == 0 {
                crate::guard::check();
            }
            if d.vertex as usize >= vertices || prev.is_some_and(|v| d.vertex <= v) {
                return Err("morph deltas require sorted unique valid vertex indices".into());
            }
            if d.position.iter().any(|x| !x.is_finite() || x.abs() > 1e9)
                || d.normal
                    .iter()
                    .chain(d.tangent.iter())
                    .any(|x| !x.is_finite() || x.abs() > 2.)
                || d.position
                    .iter()
                    .chain(d.normal.iter())
                    .chain(d.tangent.iter())
                    .all(|v| *v == 0.)
            {
                return Err(
                    "morph deltas require finite bounded nonzero position/normal/tangent offsets"
                        .into(),
                );
            }
            prev = Some(d.vertex);
        }
    }
    Ok(())
}
pub(super) fn clone_bytes(targets: &[MorphTarget]) -> usize {
    targets.iter().fold(0usize, |n, m| {
        n.saturating_add(256)
            .saturating_add(m.deltas.len().saturating_mul(96))
            .saturating_add(m.keys.len().saturating_mul(32))
    })
}
#[derive(Clone, Copy, Default)]
struct Accum {
    p: [f64; 3],
    n: [f64; 3],
    t: [f64; 3],
    active: bool,
}
pub(super) fn apply_at(
    stream: &mut Stream,
    targets: &[MorphTarget],
    time: Option<f64>,
) -> Result<(), String> {
    let mut active: Vec<_> = targets
        .iter()
        .filter_map(|m| {
            let weight = time.map_or(m.weight, |t| m.at(t));
            (weight != 0.).then_some((m, weight))
        })
        .collect();
    if active.is_empty() {
        return Ok(());
    }
    // Stable ordering makes artist target reordering bit deterministic.
    active.sort_unstable_by(|a, b| a.0.id.cmp(&b.0.id));
    crate::resource_limits::reserve(stream.vertices.len() * std::mem::size_of::<Accum>())?;
    let mut sum = vec![Accum::default(); stream.vertices.len()];
    for (m, weight) in active {
        for (i, d) in m.deltas.iter().enumerate() {
            if i % 4096 == 0 {
                crate::guard::check();
            }
            let v = &mut sum[d.vertex as usize];
            for j in 0..3 {
                v.p[j] += weight * d.position[j];
                v.n[j] += weight * d.normal[j];
                v.t[j] += weight * d.tangent[j];
            }
            v.active = true;
        }
    }
    for (i, (v, d)) in stream.vertices.iter_mut().zip(sum).enumerate() {
        if i % 4096 == 0 {
            crate::guard::check();
        }
        if !d.active {
            continue;
        }
        let p = std::array::from_fn::<_, 3, _>(|j| f64::from(v.position[j]) + d.p[j]);
        if p.iter().any(|x| !x.is_finite() || x.abs() > 1e9) {
            return Err(format!(
                "morph vertex {i}: position outside native stream range"
            ));
        }
        let n = std::array::from_fn(|j| f64::from(v.normal[j]) + d.n[j]);
        let t = std::array::from_fn::<_, 3, _>(|j| f64::from(v.tangent[j]) + d.t[j]);
        let n = unit(n).map_err(|e| format!("morph vertex {i} normal: {e}"))?;
        let dot: f64 = n.iter().zip(t).map(|(n, t)| n * t).sum();
        let t = unit(std::array::from_fn(|j| t[j] - n[j] * dot))
            .map_err(|e| format!("morph vertex {i} tangent: {e}"))?;
        v.position = p.map(|x| x as f32);
        v.normal = n.map(|x| x as f32);
        v.tangent = [t[0] as f32, t[1] as f32, t[2] as f32, v.tangent[3]];
    }
    stream.validate().map_err(|e| format!("morphed mesh: {e}"))
}
fn unit(v: [f64; 3]) -> Result<[f64; 3], String> {
    if v[0].hypot(v[1]).hypot(v[2]) < 1e-8 {
        return Err("degenerate blendshape frame".into());
    }
    crate::threed::vertex_stream::unit(v)
}
