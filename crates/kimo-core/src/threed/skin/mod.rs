//! Native bounded mesh skinning. Bind and pose live in mesh coordinates;
//! scene node transforms are applied *after* skinning by the existing renderer.
use super::{
    animate::quat_slerp,
    mesh::{world_matrices, Matrix, Node, IDENTITY},
    vertex_stream::Stream,
};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
mod ik;
mod ik_math;
#[path = "math.rs"]
mod math;
mod morph;
pub use ik::{IkRequest, IkSolution, Reach};
use math::{frame, inverse, mul, transform, trs, DualQuat};
pub use morph::{MorphDelta, MorphKey, MorphTarget};
const MAX_JOINTS: usize = 256;
const MAX_WEIGHTS: usize = 8;
const MAX_KEYS: usize = 4096;

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Trs {
    pub translation: [f64; 3],
    /// Unit quaternion, real part first.
    pub rotation: [f64; 4],
    pub scale: [f64; 3],
}
impl Trs {
    pub(crate) fn matrix(self) -> Result<Matrix, String> {
        if self
            .translation
            .iter()
            .any(|x| !x.is_finite() || x.abs() > 1e9)
            || self
                .scale
                .iter()
                .any(|x| !x.is_finite() || !(1e-6..=1e6).contains(x))
        {
            return Err(
                "skin TRS: bounded finite translation and positive scale 1e-6..1e6 required".into(),
            );
        }
        let n = self.rotation.iter().map(|q| q * q).sum::<f64>().sqrt();
        if !n.is_finite() || (n - 1.).abs() > 1e-6 {
            return Err("skin TRS: unit quaternion [w,x,y,z] required".into());
        }
        Ok(trs(
            self.translation,
            self.rotation.map(|x| x / n),
            self.scale,
        ))
    }
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Key {
    pub time: f64,
    pub local: Trs,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Joint {
    pub id: String,
    pub parent: Option<String>,
    pub bind_local: Trs,
    /// If omitted, the bind local pose is used (not an absolute identity).
    pub pose_local: Option<Trs>,
    /// Full local TRS keys sampled by sample_scene3d_animation/render_scene3d_sequence.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub keys: Vec<Key>,
}
impl Joint {
    /// Actual native joint-local sampling; callers validate the rig and finite time.
    pub(crate) fn local_at(&self, t: f64) -> Trs {
        if self.keys.is_empty() {
            return self.pose_local.unwrap_or(self.bind_local);
        }
        let i = self.keys.partition_point(|k| k.time <= t);
        let a = if i == 0 {
            self.keys[0].local
        } else if i == self.keys.len() {
            self.keys[i - 1].local
        } else {
            let (a, b) = (&self.keys[i - 1], &self.keys[i]);
            let u = (t - a.time) / (b.time - a.time);
            let lerp =
                |a: [f64; 3], b: [f64; 3]| std::array::from_fn(|j| a[j] * (1. - u) + b[j] * u);
            let unit = |q: [f64; 4]| q.map(|x| x / q.iter().map(|v| v * v).sum::<f64>().sqrt());
            Trs {
                translation: lerp(a.local.translation, b.local.translation),
                scale: lerp(a.local.scale, b.local.scale),
                rotation: quat_slerp(unit(a.local.rotation), unit(b.local.rotation), u),
            }
        };
        a
    }
}
#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Method {
    LinearBlend,
    DualQuaternion,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Influence {
    pub joint: String,
    pub weight: f64,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Skin {
    pub stream: Stream,
    pub joints: Vec<Joint>,
    /// One row per vertex in the bind stream, 1..8 distinct joint IDs.
    pub weights: Vec<Vec<Influence>>,
    pub method: Method,
    /// Sparse additive bind-space blendshapes, evaluated before skeletal skinning.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub morphs: Vec<MorphTarget>,
}
fn valid_id(s: &str) -> bool {
    let mut b = s.bytes();
    b.next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == b'_')
        && s.len() <= 64
        && b.all(|c| c.is_ascii_alphanumeric() || c == b'_')
}
type IdTable<'a> = HashMap<&'a str, usize>;
impl Skin {
    fn ids(&self) -> Result<IdTable<'_>, String> {
        if self.joints.is_empty() || self.joints.len() > MAX_JOINTS {
            return Err("skin: 1..256 joints required".into());
        }
        let mut ids = HashMap::new();
        let mut key_total = 0;
        for (i, j) in self.joints.iter().enumerate() {
            if !valid_id(&j.id) || ids.insert(j.id.as_str(), i).is_some() {
                return Err("skin joint IDs must be unique ASCII identifiers (1..64 bytes)".into());
            }
            key_total += j.keys.len().min(MAX_KEYS + 1);
            if key_total > 65536 {
                return Err("limit_exceeded: max65536 skin keys per source".into());
            }
            if j.keys.len() > MAX_KEYS {
                return Err("skin: max4096 keys per joint".into());
            }
            let mut last = None;
            for k in &j.keys {
                if !k.time.is_finite()
                    || last.is_some_and(|p: f64| k.time <= p || !(k.time - p).is_finite())
                {
                    return Err(format!(
                        "joint {} keys require finite strictly increasing times",
                        j.id
                    ));
                }
                k.local.matrix()?;
                last = Some(k.time);
            }
        }
        Ok(ids)
    }
    fn palettes(
        &self,
        ids: &IdTable<'_>,
        poses: Option<&[Option<Trs>]>,
    ) -> Result<Vec<Matrix>, String> {
        let mut bind = Vec::with_capacity(self.joints.len());
        let mut pose = Vec::with_capacity(self.joints.len());
        for (i, j) in self.joints.iter().enumerate() {
            let parent = match &j.parent {
                Some(p) => Some(
                    *ids.get(p.as_str())
                        .ok_or_else(|| format!("joint {} missing parent {p}", j.id))?,
                ),
                None => None,
            };
            bind.push(Node {
                parent,
                local: j.bind_local.matrix()?,
                mesh: None,
            });
            pose.push(Node {
                parent,
                local: poses
                    .map_or(j.pose_local, |p| p[i])
                    .unwrap_or(j.bind_local)
                    .matrix()?,
                mesh: None,
            });
        }
        let bind = world_matrices(&bind, 0)?;
        let pose = world_matrices(&pose, 0)?;
        let mut out = Vec::with_capacity(bind.len());
        for (i, (b, p)) in bind.iter().zip(&pose).enumerate() {
            let bi = inverse(b).map_err(|e| format!("joint {} bind: {e}", self.joints[i].id))?;
            inverse(p).map_err(|e| format!("joint {} pose: {e}", self.joints[i].id))?;
            let m = if b == p { IDENTITY } else { mul(p, &bi) };
            inverse(&m).map_err(|e| format!("joint {} relative: {e}", self.joints[i].id))?;
            out.push(m);
        }
        Ok(out)
    }
    fn row(&self, v: usize, ids: &IdTable<'_>, out: &mut Vec<(usize, f64)>) -> Result<(), String> {
        out.clear();
        let row = &self.weights[v];
        if row.is_empty() || row.len() > MAX_WEIGHTS {
            return Err(format!("vertex {v}: 1..8 influences required"));
        }
        let mut sum = 0.;
        for w in row {
            let j = *ids
                .get(w.joint.as_str())
                .ok_or_else(|| format!("vertex {v}: missing influence joint {}", w.joint))?;
            if !w.weight.is_finite()
                || w.weight <= 0.
                || w.weight > 1.
                || out.iter().any(|&(i, _)| i == j)
            {
                return Err(format!(
                    "vertex {v}: distinct positive finite influence weights <=1 required"
                ));
            }
            out.push((j, w.weight));
            sum += w.weight;
        }
        if (sum - 1.).abs() > 1e-6 {
            return Err(format!("vertex {v}: weights must sum to one (got {sum})"));
        }
        // Strongest first; deterministic sign anchoring and arithmetic under
        // reorder of joint arrays or per-vertex influence rows.
        out.sort_unstable_by(|a, b| {
            b.1.total_cmp(&a.1)
                .then_with(|| self.joints[a.0].id.cmp(&self.joints[b.0].id))
        });
        let sum: f64 = out.iter().map(|(_, w)| w).sum();
        for (_, w) in out.iter_mut() {
            *w /= sum;
        }
        Ok(())
    }
    pub fn validate(&self) -> Result<(), String> {
        if self.weights.len() != self.stream.vertices.len() {
            return Err("skin: exactly one weight row per bind vertex required".into());
        }
        self.stream.validate()?;
        morph::validate(&self.morphs, self.stream.vertices.len())?;
        if self.weights.len() as u64 > crate::resource_limits::current().max_samples {
            return Err("limit_exceeded: skin vertex sample limit".into());
        }
        let ids = self.ids()?;
        let palette = self.palettes(&ids, None)?;
        if matches!(self.method, Method::DualQuaternion) {
            for m in &palette {
                DualQuat::from_rigid(m)?;
            }
        }
        let mut row = Vec::with_capacity(MAX_WEIGHTS);
        for v in 0..self.weights.len() {
            if v % 4096 == 0 {
                crate::guard::check();
            }
            self.row(v, &ids, &mut row)?;
        }
        Ok(())
    }
    pub(crate) fn clone_bytes(&self) -> Result<usize, String> {
        let mut n = self
            .stream
            .vertices
            .len()
            .saturating_mul(64)
            .saturating_add(self.stream.indices.len().saturating_mul(12))
            .saturating_add(self.weights.len().saturating_mul(32));
        for r in &self.weights {
            if r.len() > MAX_WEIGHTS {
                return Err("skin: max8 influences per vertex".into());
            }
            for w in r {
                n = n.saturating_add(48).saturating_add(w.joint.len());
            }
        }
        for j in &self.joints {
            n = n
                .saturating_add(512)
                .saturating_add(j.keys.len().saturating_mul(128));
        }
        n = n.saturating_add(morph::clone_bytes(&self.morphs));
        if n > 512 * 1024 * 1024 {
            return Err("limit_exceeded: skin source clone budget (512 MiB)".into());
        }
        Ok(n)
    }
    /// Validate the original editable source, then sample local TRS pose keys.
    /// Sampled output is static (keys removed); the caller owns the original rig.
    pub fn sample(&mut self, t: f64) -> Result<(), String> {
        if !t.is_finite() {
            return Err("skin: finite sample time required".into());
        }
        self.validate()?;
        let mut sampled = Vec::with_capacity(self.joints.len());
        for j in &self.joints {
            if j.keys.is_empty() {
                sampled.push(j.pose_local);
                continue;
            }
            let a = j.local_at(t);
            sampled.push(Some(a));
        }
        let ids = self.ids()?;
        let palette = self.palettes(&ids, Some(&sampled))?;
        if matches!(self.method, Method::DualQuaternion) {
            for m in &palette {
                DualQuat::from_rigid(m)?;
            }
        }
        // Commit new local poses only after every sampled joint is valid.
        for (j, p) in self.joints.iter_mut().zip(sampled) {
            j.pose_local = p;
            j.keys.clear();
        }
        for m in &mut self.morphs {
            m.weight = m.at(t);
            m.keys.clear();
        }
        Ok(())
    }
    /// Apply inverse bind and pose matrices with normalized fixed influence
    /// weights. The result is a validated native indexed vertex stream.
    pub fn deform(&self) -> Result<Stream, String> {
        self.deform_sample(None)
    }

    /// Sample from the immutable original bind rig without cloning or
    /// stripping any joint/morph keys. Exactly the same native math as
    /// clone -> sample(t) -> deform(), and one actual posed stream.
    pub(crate) fn deform_at(&self, t: f64) -> Result<Stream, String> {
        if !t.is_finite() {
            return Err("skin: finite sample time required".into());
        }
        self.deform_sample(Some(t))
    }
    fn deform_sample(&self, time: Option<f64>) -> Result<Stream, String> {
        self.validate()?;
        let len = self.stream.vertices.len();
        if len as u64 > crate::resource_limits::current().max_samples {
            return Err("limit_exceeded: skin vertex sample limit".into());
        }
        crate::resource_limits::reserve(len * 64 + self.stream.indices.len() * 12)?;
        let ids = self.ids()?;
        let poses = time.map(|t| {
            self.joints
                .iter()
                .map(|j| {
                    if j.keys.is_empty() {
                        j.pose_local
                    } else {
                        Some(j.local_at(t))
                    }
                })
                .collect::<Vec<_>>()
        });
        let palette = self.palettes(&ids, poses.as_deref())?;
        let dual = if matches!(self.method, Method::DualQuaternion) {
            Some(
                palette
                    .iter()
                    .map(DualQuat::from_rigid)
                    .collect::<Result<Vec<_>, _>>()?,
            )
        } else {
            None
        };
        let mut out = self.stream.clone();
        morph::apply_at(&mut out, &self.morphs, time)?;
        let mut row = Vec::with_capacity(MAX_WEIGHTS);
        for (i, v) in out.vertices.iter_mut().enumerate() {
            if i % 2048 == 0 {
                crate::guard::check();
            }
            self.row(i, &ids, &mut row)?;
            if row.iter().all(|&(j, _)| palette[j] == IDENTITY) {
                continue;
            } // bit-exact bind/rest pose
            let m = if let Some(q) = &dual {
                DualQuat::blend(q, &row)?
            } else {
                let mut m = IDENTITY;
                for i in 0..3 {
                    for j in 0..4 {
                        m[i][j] = row.iter().map(|&(k, w)| w * palette[k][i][j]).sum();
                    }
                }
                m
            };
            let p = transform(&m, v.position.map(f64::from));
            let (n, t) = frame(
                &m,
                v.normal.map(f64::from),
                [
                    f64::from(v.tangent[0]),
                    f64::from(v.tangent[1]),
                    f64::from(v.tangent[2]),
                ],
            )
            .map_err(|e| format!("skin vertex {i}: {e}"))?;
            v.position = p.map(|v| v as f32);
            v.normal = n.map(|v| v as f32);
            v.tangent = [t[0] as f32, t[1] as f32, t[2] as f32, v.tangent[3]];
        }
        out.validate().map_err(|e| format!("deformed mesh: {e}"))?;
        Ok(out)
    }
}
#[cfg(test)]
#[path = "tests.rs"]
mod tests;
