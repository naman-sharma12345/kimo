//! Native UsdSkel authoring for a declared rigid-joint, scalar-material subset.
//! Reuse the static USD scene's basis and matrix conventions.
use super::{
    f32_checked,
    matrix::{basis, convert},
    Write,
};
use crate::threed::{
    mesh::{world_matrices, Matrix, Node, IDENTITY},
    skin::{Method, Skin, Trs},
};
use serde::Deserialize;
use std::collections::HashMap;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Options {
    pub start_time: f64,
    pub end_time: f64,
    pub time_codes_per_second: f64,
    pub start_time_code: f64,
}
impl Options {
    pub fn check(&self) -> Result<(), String> {
        if ![
            self.start_time,
            self.end_time,
            self.time_codes_per_second,
            self.start_time_code,
            self.end_code(),
        ]
        .iter()
        .all(|x| x.is_finite())
            || self.start_time < 0.
            || self.end_time < self.start_time
            || self.end_time > 1e6
            || !(0.001..=480.).contains(&self.time_codes_per_second)
            || self.start_time_code.abs() > 1e8
            || self.end_code().abs() > 1e8
            || (self.end_time > self.start_time && self.end_code() <= self.start_time_code)
        {
            return Err(
                "invalid skeletal USD time interval/rate or unrepresentable timecodes".into(),
            );
        }
        Ok(())
    }
    pub fn code(&self, t: f64) -> f64 {
        self.start_time_code + (t - self.start_time) * self.time_codes_per_second
    }
    pub fn end_code(&self) -> f64 {
        self.code(self.end_time)
    }
}
struct Rig {
    /// Source-array index, parent-first; path tokens are stable under joint-array reordering.
    order: Vec<usize>,
    names: Vec<String>,
    times: Vec<f64>,
    width: usize,
    morph_order: Vec<usize>,
}
fn rigid(t: &Trs) -> Result<(), String> {
    if t.scale != [1.; 3] {
        return Err("UsdSkel handoff requires unit local bind/pose/key scale; affine-scaled skin must be baked explicitly".into());
    }
    t.matrix()?;
    Ok(())
}

impl Rig {
    fn new(skin: &Skin, o: &Options) -> Result<Self, String> {
        skin.validate()?;
        let idx: HashMap<_, _> = skin
            .joints
            .iter()
            .enumerate()
            .map(|(i, j)| (j.id.as_str(), i))
            .collect();
        let path = |i: usize| -> Result<String, String> {
            let mut parts = vec![skin.joints[i].id.as_str()];
            let mut j = &skin.joints[i];
            while let Some(p) = j.parent.as_deref() {
                if parts.len() == 64 {
                    return Err("USD skeleton joint path exceeds 64 levels".into());
                }
                j = &skin.joints[*idx.get(p).ok_or("missing skeleton parent")?];
                parts.push(j.id.as_str());
            }
            parts.reverse();
            Ok(parts.join("/"))
        };
        let mut keyed = vec![
            (o.start_time, o.code(o.start_time)),
            (o.end_time, o.code(o.end_time)),
        ];
        let mut sorted = Vec::with_capacity(skin.joints.len());
        for (i, j) in skin.joints.iter().enumerate() {
            rigid(&j.bind_local)?;
            if let Some(t) = &j.pose_local {
                rigid(t)?;
            }
            for k in &j.keys {
                rigid(&k.local)?;
                if k.time > o.start_time && k.time < o.end_time {
                    keyed.push((k.time, o.code(k.time)));
                }
            }
            // Near a half-turn, the native f64 shortest-arc choice is not
            // reliably recoverable from two independently rounded USD quatf
            // values. Insert one *native evaluated* midpoint on the intended
            // arc, keeping both resulting quaternion arcs far from orthogonal.
            // This also preserves negative-dot arcs and cropped key intervals.
            for keys in j.keys.windows(2) {
                let lo = keys[0].time.max(o.start_time);
                let hi = keys[1].time.min(o.end_time);
                if hi <= lo {
                    continue;
                }
                let a = j.local_at(lo).rotation;
                let b = j.local_at(hi).rotation;
                let dot = a.iter().zip(b).map(|(a, b)| a * b).sum::<f64>();
                if dot.abs() <= 1e-4 {
                    let mid = lo + (hi - lo) * 0.5;
                    if mid <= lo || mid >= hi {
                        return Err("USD half-turn guard sample has unrepresentable time".into());
                    }
                    keyed.push((mid, o.code(mid)));
                }
            }
            sorted.push((path(i)?, i));
        }
        let mut morph_order: Vec<_> = (0..skin.morphs.len()).collect();
        morph_order.sort_unstable_by(|&a, &b| skin.morphs[a].id.cmp(&skin.morphs[b].id));
        for m in &skin.morphs {
            for k in &m.keys {
                if k.time > o.start_time && k.time < o.end_time {
                    keyed.push((k.time, o.code(k.time)));
                }
            }
        }
        sorted.sort();
        let (names, order) = sorted.into_iter().unzip();
        keyed.sort_by(|a, b| a.0.total_cmp(&b.0));
        keyed.dedup_by(|a, b| a.0 == b.0);
        if keyed.windows(2).any(|x| x[1].1 <= x[0].1) {
            return Err("distinct rig key times collapse at USD timecode precision".into());
        }
        let times = keyed.into_iter().map(|x| x.0).collect::<Vec<_>>();
        let width = skin
            .weights
            .iter()
            .map(Vec::len)
            .max()
            .ok_or("missing skin weights")?;
        Ok(Self {
            order,
            names,
            times,
            width,
            morph_order,
        })
    }
    fn size(&self, skin: &Skin) -> Result<usize, String> {
        let keys = self
            .times
            .len()
            .checked_mul(self.order.len() + self.morph_order.len())
            .ok_or("USD skin animation sample overflow")?;
        if keys > 1_000_000 || keys as u64 > crate::resource_limits::current().max_samples {
            return Err("limit_exceeded: USD rig animation sample budget".into());
        }
        let names = self.names.iter().map(String::len).sum::<usize>();
        // Fixed decimal/scientific strings per transform/joint, authored once per source.
        let n = skin.stream.vertices.len();
        let morph_deltas: usize = skin.morphs.iter().map(|m| m.deltas.len()).sum();
        Ok(n * self.width * 32
            + keys * 256
            + self.order.len() * 1024
            + names * 3
            + morph_deltas * 256
            + self.morph_order.len() * 2048
            + 2048)
    }
}
pub(super) fn estimate(skin: &Skin, o: &Options) -> Result<usize, String> {
    Rig::new(skin, o)?.size(skin)
}
fn matrix(out: &mut String, m: &Matrix) {
    out.push('(');
    for j in 0..4 {
        if j > 0 {
            out.push(',');
        }
        write!(
            out,
            "({:e},{:e},{:e},{:e})",
            m[0][j], m[1][j], m[2][j], m[3][j]
        )
        .unwrap();
    }
    out.push(')');
}
fn matrices(out: &mut String, name: &str, ms: &[Matrix], scale: f64) -> Result<(), String> {
    write!(out, "uniform matrix4d[] {name} = [").unwrap();
    for m in ms {
        let m = convert(m, scale);
        if m.iter().flatten().any(|v| !v.is_finite()) {
            return Err("nonfinite USD bind/rest matrix".into());
        }
        matrix(out, &m);
        out.push(',');
    }
    out.push_str("]\n");
    Ok(())
}
fn tokens(out: &mut String, attr: &str, values: impl IntoIterator<Item = impl AsRef<str>>) {
    write!(out, "uniform token[] {attr} = [").unwrap();
    for v in values {
        write!(out, "\"{}\",", v.as_ref()).unwrap();
    }
    out.push_str("]\n");
}
#[derive(Clone, Copy)]
struct Sample {
    t: [f32; 3],
    q: [f32; 4],
}
fn sample(t: Trs, scale: f64, prev: Option<[f32; 4]>) -> Result<Sample, String> {
    rigid(&t)?;
    let p = basis(t.translation).map(|x| x * scale);
    let [w, x, y, z] = t.rotation;
    let n = (w * w + x * x + y * y + z * z).sqrt();
    let q = [w / n, x / n, -y / n, -z / n];
    let mut q = [
        f32_checked(q[0])?,
        f32_checked(q[1])?,
        f32_checked(q[2])?,
        f32_checked(q[3])?,
    ];
    if prev.is_some_and(|old| {
        q.iter()
            .zip(old)
            .map(|(a, b)| f64::from(*a) * f64::from(b))
            .sum::<f64>()
            < 0.
    }) {
        q = q.map(|x| -x);
    }
    Ok(Sample {
        t: [f32_checked(p[0])?, f32_checked(p[1])?, f32_checked(p[2])?],
        q,
    })
}
fn values(out: &mut String, samples: &[Sample], rotation: bool) {
    out.push('[');
    for s in samples {
        if rotation {
            let [w, x, y, z] = s.q;
            write!(out, "({w:e},{x:e},{y:e},{z:e}),").unwrap();
        } else {
            let [x, y, z] = s.t;
            write!(out, "({x:e},{y:e},{z:e}),").unwrap();
        }
    }
    out.push(']');
}
// A SkelRoot is a Boundable. Without authored extent, Pixar's generic
// BBoxCache can use joint-only bounds that miss actual skinned surface points
// (including off-key motion). Bound the *whole declared interval* without
// requiring a per-frame deformation bake or relying on a sampling heuristic.
fn extent_radius(
    skin: &Skin,
    rig: &Rig,
    index: &HashMap<&str, usize>,
    bind: &[Matrix],
    o: &Options,
    scale: f64,
) -> Result<f32, String> {
    let norm = |p: [f64; 3]| p.iter().map(|x| x * x).sum::<f64>().sqrt();
    let bind_origins: Vec<[f64; 3]> = bind.iter().map(|m| [m[0][3], m[1][3], m[2][3]]).collect();
    let mut pose_bounds: Vec<f64> = Vec::with_capacity(rig.order.len());
    for &j in &rig.order {
        let joint = &skin.joints[j];
        // Translation is piecewise linear. The Euclidean norm is convex,
        // so endpoints and interior native keys bound every interpolant.
        let local = joint
            .keys
            .iter()
            .filter(|k| k.time > o.start_time && k.time < o.end_time)
            .map(|k| norm(k.local.translation))
            .fold(
                norm(joint.local_at(o.start_time).translation)
                    .max(norm(joint.local_at(o.end_time).translation)),
                f64::max,
            );
        // All parent rotations are rigid. Triangle inequality bounds the
        // world-space origin from the root along its joint chain.
        let parent = joint
            .parent
            .as_deref()
            .map_or(0., |p| pose_bounds[index[p]]);
        pose_bounds.push(parent + local);
    }
    let mut radius = 0.0f64;
    for (i, (v, weights)) in skin.stream.vertices.iter().zip(&skin.weights).enumerate() {
        if i % 4096 == 0 {
            crate::guard::check();
        }
        let p = v.position.map(f64::from);
        let sum: f64 = weights.iter().map(|w| w.weight).sum();
        let r = if matches!(skin.method, Method::DualQuaternion) && weights.len() > 1 {
            // For rigid relative transforms, each dual quaternion's real
            // norm is 1 and dual norm = |translation|/2. Hemisphere-aligned
            // real blend norm >= the anchor's weight (strongest influence).
            // The projection step removes only a scalar from the recovered
            // translation: |t_blend| <= sum(w_i * |t_i|) / max(w_i).
            let anchor = weights.iter().map(|w| w.weight).fold(0., f64::max);
            let tr: f64 = weights
                .iter()
                .map(|w| {
                    let j = index[w.joint.as_str()];
                    w.weight * (pose_bounds[j] + norm(bind_origins[j]))
                })
                .sum();
            norm(p) + tr / anchor
        } else {
            // Linear blend (or a single rigid weight): each transformed
            // point's norm <= its bind distance to joint + pose origin bound.
            weights
                .iter()
                .map(|w| {
                    let j = index[w.joint.as_str()];
                    let relative = std::array::from_fn(|k| p[k] - bind_origins[j][k]);
                    w.weight * (norm(relative) + pose_bounds[j]) / sum
                })
                .sum()
        };
        // Cancellation in a small deformed position can still involve large
        // bind/pose operands. Absolute precision headroom therefore depends
        // on their *un-cancelled* magnitudes, not only the final radius.
        let operands = norm(p)
            + weights
                .iter()
                .map(|w| {
                    let j = index[w.joint.as_str()];
                    pose_bounds[j] + norm(bind_origins[j])
                })
                .fold(0., f64::max);
        radius = radius.max(r + 1e-4 * (r + operands));
    }
    // Apply the same positive scale as the mesh. The precision headroom
    // above covers quantization and accumulation through a <=64-deep chain.
    // A tiny positive normal fallback protects outward rounding of subnormals.
    // Additive pre-skin morph displacement: norm of the sum is <= the sum
    // of each shape's largest displacement times its maximal interval weight.
    // LBS transports by a convex sum of rotations; DQ by a unit rotation.
    let morph_radius: f64 = skin
        .morphs
        .iter()
        .map(|m| {
            m.max_weight(o.start_time, o.end_time)
                * m.deltas.iter().map(|d| norm(d.position)).fold(0., f64::max)
        })
        .sum();
    f32_checked(((radius + morph_radius * 1.0001) * scale).max(4. * f64::from(f32::MIN_POSITIVE)))
        .map_err(|e| format!("USD animated skeleton extent: {e}"))
}

fn morph_weights(out: &mut String, skin: &Skin, rig: &Rig, t: f64) -> Result<(), String> {
    out.push('[');
    for &i in &rig.morph_order {
        write!(out, "{:e},", f32_checked(skin.morphs[i].at(t))?).unwrap();
    }
    out.push(']');
    Ok(())
}
fn write_morph_targets(out: &mut String, skin: &Skin, rig: &Rig, scale: f64) -> Result<(), String> {
    if rig.morph_order.is_empty() {
        return Ok(());
    }
    out.push_str("def Scope \"BlendShapes\" {\n");
    for &i in &rig.morph_order {
        let m = &skin.morphs[i];
        writeln!(
            out,
            "def BlendShape \"{}\" {{\nuniform int[] pointIndices = [",
            m.id
        )
        .unwrap();
        for d in &m.deltas {
            write!(out, "{},", d.vertex).unwrap();
        }
        out.push_str("]\n");
        for (name, component, unit) in [
            ("uniform vector3f[] offsets", 0, scale),
            ("uniform vector3f[] normalOffsets", 1, 1.),
            ("custom uniform vector3f[] kimo:tangentOffsets", 2, 1.),
        ] {
            write!(out, "{name} = [").unwrap();
            for (j, d) in m.deltas.iter().enumerate() {
                if j % 4096 == 0 {
                    crate::guard::check();
                }
                let v = basis(match component {
                    0 => d.position,
                    1 => d.normal,
                    _ => d.tangent,
                })
                .map(|x| x * unit);
                write!(
                    out,
                    "({:e},{:e},{:e}),",
                    f32_checked(v[0])?,
                    f32_checked(v[1])?,
                    f32_checked(v[2])?
                )
                .unwrap();
            }
            out.push_str("]\n");
        }
        out.push_str("}\n");
    }
    out.push_str("}\n");
    Ok(())
}

pub(super) fn write_rig(
    out: &mut String,
    id: &str,
    skin: &Skin,
    scale: f64,
    o: &Options,
) -> Result<(), String> {
    let rig = Rig::new(skin, o)?;
    let index: HashMap<_, _> = rig
        .order
        .iter()
        .enumerate()
        .map(|(i, &j)| (skin.joints[j].id.as_str(), i))
        .collect();
    let mut nodes = Vec::with_capacity(rig.order.len());
    let mut rest = Vec::with_capacity(nodes.capacity());
    for &j in &rig.order {
        let x = &skin.joints[j];
        let m = x.bind_local.matrix()?;
        nodes.push(Node {
            parent: x.parent.as_deref().map(|p| index[p]),
            local: m,
            mesh: None,
        });
        rest.push(m);
    }
    let bind = world_matrices(&nodes, 0)?;
    let e = extent_radius(skin, &rig, &index, &bind, o, scale)?;
    writeln!(out,"def SkelRoot \"{id}\" {{\n float3[] extent = [(-{e:e},-{e:e},-{e:e}),({e:e},{e:e},{e:e})]\n def Skeleton \"Skeleton\" (prepend apiSchemas = [\"SkelBindingAPI\"]) {{").unwrap();
    tokens(out, "joints", rig.names.iter());
    tokens(
        out,
        "jointNames",
        rig.order.iter().map(|&i| skin.joints[i].id.as_str()),
    );
    matrices(out, "bindTransforms", &bind, scale)?;
    matrices(out, "restTransforms", &rest, scale)?;
    // Relative target is mapped under each composed asset path.
    out.push_str(
        "rel skel:animationSource = <../Animation>\n}\ndef SkelAnimation \"Animation\" {\n",
    );
    tokens(out, "joints", rig.names.iter());
    // Store once, then emit translation and rotation time series. Unit scales
    // are exact half-float and can remain constant.
    let mut poses = Vec::with_capacity(rig.times.len());
    let mut previous: Option<Vec<Sample>> = None;
    for &time in &rig.times {
        crate::guard::check();
        let cur = rig
            .order
            .iter()
            .enumerate()
            .map(|(i, &j)| {
                sample(
                    skin.joints[j].local_at(time),
                    scale,
                    previous.as_ref().map(|p| p[i].q),
                )
            })
            .collect::<Result<Vec<_>, _>>()?;
        previous = Some(cur.clone());
        poses.push(cur);
    }
    for (ty, attr, rot) in [
        ("float3[]", "translations", false),
        ("quatf[]", "rotations", true),
    ] {
        write!(out, "{ty} {attr} = ").unwrap();
        values(out, &poses[0], rot);
        write!(out, "\n{ty} {attr}.timeSamples = {{\n").unwrap();
        for (&time, pose) in rig.times.iter().zip(&poses) {
            write!(out, "{:e}: ", o.code(time)).unwrap();
            values(out, pose, rot);
            out.push_str(",\n");
        }
        out.push_str("}\n");
    }
    out.push_str("half3[] scales = [");
    for _ in &rig.order {
        out.push_str("(1,1,1),");
    }
    out.push_str("]\n");
    if !rig.morph_order.is_empty() {
        tokens(
            out,
            "blendShapes",
            rig.morph_order.iter().map(|&i| &skin.morphs[i].id),
        );
        out.push_str("float[] blendShapeWeights = ");
        morph_weights(out, skin, &rig, rig.times[0])?;
        out.push_str("\nfloat[] blendShapeWeights.timeSamples = {\n");
        for &t in &rig.times {
            write!(out, "{:e}: ", o.code(t)).unwrap();
            morph_weights(out, skin, &rig, t)?;
            out.push_str(",\n");
        }
        out.push_str("}\n");
    }
    out.push_str("}\n");
    write_morph_targets(out, skin, &rig, scale)?;
    write!(out,"def Mesh \"Mesh\" (\n prepend references = </_Library/Meshes/{id}>\n prepend apiSchemas = [\"SkelBindingAPI\"]\n) {{\n rel skel:skeleton = <../Skeleton>\n matrix4d primvars:skel:geomBindTransform = ").unwrap();
    matrix(out, &IDENTITY);
    out.push('\n');
    let method = match skin.method {
        Method::LinearBlend => "classicLinear",
        Method::DualQuaternion => "dualQuaternion",
    };
    writeln!(
        out,
        "uniform token primvars:skel:skinningMethod = \"{method}\""
    )
    .unwrap();
    // Use the same strongest-first/ID-tiebreak convention as Kimo, including
    // dual quaternion hemisphere selection, then zero-pad to a constant width.
    let mut row = Vec::with_capacity(rig.width);
    for indices in [true, false] {
        let name = if indices {
            "int[] primvars:skel:jointIndices"
        } else {
            "float[] primvars:skel:jointWeights"
        };
        write!(out, "{name} = [").unwrap();
        for (i, ws) in skin.weights.iter().enumerate() {
            if i % 4096 == 0 {
                crate::guard::check();
            }
            row.clear();
            row.extend(ws.iter().map(|w| (index[w.joint.as_str()], w.weight)));
            row.sort_unstable_by(|a, b| {
                b.1.total_cmp(&a.1).then_with(|| {
                    skin.joints[rig.order[a.0]]
                        .id
                        .cmp(&skin.joints[rig.order[b.0]].id)
                })
            });
            let sum: f64 = row.iter().map(|&(_, w)| w).sum();
            for (j, w) in row.iter().copied() {
                if indices {
                    write!(out, "{j},").unwrap();
                } else {
                    write!(out, "{:e},", f32_checked(w / sum)?).unwrap();
                }
            }
            for _ in row.len()..rig.width {
                out.push_str("0,");
            }
        }
        writeln!(
            out,
            "] (interpolation = \"vertex\"\n elementSize = {}\n)",
            rig.width
        )
        .unwrap();
    }
    if !rig.morph_order.is_empty() {
        tokens(
            out,
            "skel:blendShapes",
            rig.morph_order.iter().map(|&i| &skin.morphs[i].id),
        );
        out.push_str("rel skel:blendShapeTargets = [");
        for &i in &rig.morph_order {
            write!(out, "<../BlendShapes/{}>,", skin.morphs[i].id).unwrap();
        }
        out.push_str("]\n");
    }
    out.push_str("}\n}\n");
    Ok(())
}
