//! Fixed-topology native deformation point cache as standard USD mesh samples.
//! Explicit requested times only, no hidden interpolation or DCC SDK dependency.
use super::{mesh_open, triangle_survives, usd_point, Write};
use crate::threed::{skin::Skin, vertex_stream::Stream};
use serde::Deserialize;

pub(super) const MAX_TIMES: usize = 128;
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Options {
    pub times: Vec<f64>,
    pub time_codes_per_second: f64,
    pub start_time_code: f64,
}
impl Options {
    pub fn check(&self) -> Result<(), String> {
        if self.times.is_empty()
            || self.times.len() > MAX_TIMES
            || !self.time_codes_per_second.is_finite()
            || !(0.001..=480.).contains(&self.time_codes_per_second)
            || !self.start_time_code.is_finite()
            || self.start_time_code.abs() > 1e8
        {
            return Err("point cache requires 1..128 times and finite timing/rate".into());
        }
        let mut last = None;
        for &t in &self.times {
            let code = self.code(t);
            if !t.is_finite()
                || !(0. ..=1e6).contains(&t)
                || !code.is_finite()
                || code.abs() > 1e8
                || last.is_some_and(|(old, c): (f64, f64)| t <= old || code <= c)
            {
                return Err("point cache requires distinct ascending finite source times and representable USD timecodes".into());
            }
            last = Some((t, code));
        }
        Ok(())
    }
    pub fn code(&self, t: f64) -> f64 {
        self.start_time_code + (t - self.times[0]) * self.time_codes_per_second
    }
    pub fn end_code(&self) -> f64 {
        self.code(*self.times.last().unwrap())
    }
}
pub(super) fn estimate(skin: &Skin, o: &Options) -> Result<(usize, usize, usize), String> {
    let n = skin
        .stream
        .vertices
        .len()
        .checked_mul(o.times.len())
        .ok_or("point cache vertex sample overflow")?;
    let bytes = n
        .checked_mul(256)
        .and_then(|v| v.checked_add(o.times.len() * 1024 + 2048))
        .ok_or("point cache byte estimate overflow")?;
    // The cache also repeatedly validates index/weight/key/morph records.
    // A tiny shared vertex set with huge triangle or corrective density must
    // not bypass CPU admission merely because only point arrays are animated.
    let workload = skin
        .stream
        .vertices
        .len()
        .saturating_add(skin.stream.indices.len())
        .saturating_add(skin.weights.iter().map(Vec::len).sum::<usize>())
        .saturating_add(skin.joints.iter().map(|j| j.keys.len() + 1).sum::<usize>())
        .saturating_add(
            skin.morphs
                .iter()
                .map(|m| m.deltas.len() + m.keys.len() + 1)
                .sum::<usize>(),
        )
        .checked_mul(o.times.len())
        .ok_or("point cache workload overflow")?;
    if workload as u64 > crate::resource_limits::current().max_samples || bytes > 128 * 1024 * 1024
    {
        return Err(
            "limit_exceeded: point cache sampled geometry/rig workload or USD text budget".into(),
        );
    }
    Ok((bytes, n, workload))
}
#[derive(Clone, Copy)]
struct Vertex {
    p: [f32; 3],
    n: [f32; 3],
    t: [f32; 4],
}
struct Frame {
    code: f64,
    vertices: Vec<Vertex>,
    lo: [f32; 3],
    hi: [f32; 3],
}
fn sample(skin: &Skin, time: f64) -> Result<Stream, String> {
    // Use the exact existing native pose sampler and deformation kernel. One
    // cloned transient rig per time, not a scene/mesh clone per placed node.
    // All native affine LBS and sparse morph behavior is shared with rendering.
    crate::resource_limits::reserve(skin.clone_bytes()?)
        .map_err(|e| format!("limit_exceeded: {e}"))?;
    let mut posed = skin.clone();
    posed.sample(time)?;
    posed.deform()
}
fn frame(base: &Stream, posed: &Stream, code: f64, scale: f64) -> Result<Frame, String> {
    if base.indices != posed.indices || base.vertices.len() != posed.vertices.len() {
        return Err("point cache source changed indexed topology".into());
    }
    crate::resource_limits::reserve(posed.vertices.len() * std::mem::size_of::<Vertex>())
        .map_err(|e| format!("limit_exceeded: {e}"))?;
    let mut vertices = Vec::with_capacity(posed.vertices.len());
    let mut lo = [f32::INFINITY; 3];
    let mut hi = [f32::NEG_INFINITY; 3];
    for (i, (rest, v)) in base.vertices.iter().zip(&posed.vertices).enumerate() {
        if i % 4096 == 0 {
            crate::guard::check();
        }
        if v.uv != rest.uv || v.tangent[3] != rest.tangent[3] {
            return Err("point cache source changed static UV or tangent handedness".into());
        }
        let p = usd_point(v.position, scale)?;
        for j in 0..3 {
            lo[j] = lo[j].min(p[j]);
            hi[j] = hi[j].max(p[j]);
        }
        vertices.push(Vertex {
            p,
            n: [v.normal[0], -v.normal[1], -v.normal[2]],
            t: [v.tangent[0], -v.tangent[1], -v.tangent[2], v.tangent[3]],
        });
    }
    // Native triangles may remain valid while stage-unit float32 conversion
    // collapses them: validate every pose, not just the default first mesh.
    for (i, &[a, b, c]) in posed.indices.iter().enumerate() {
        if i % 4096 == 0 {
            crate::guard::check();
        }
        if !triangle_survives(
            vertices[a as usize].p,
            vertices[b as usize].p,
            vertices[c as usize].p,
        ) {
            return Err("USD point cache precision collapses triangle".into());
        }
    }
    Ok(Frame {
        code,
        vertices,
        lo,
        hi,
    })
}
fn vec3(out: &mut String, v: [f32; 3]) {
    write!(out, "({:e},{:e},{:e}),", v[0], v[1], v[2]).unwrap();
}
pub(super) fn write_mesh(
    out: &mut String,
    src: &str,
    skin: &Skin,
    scale: f64,
    o: &Options,
) -> Result<(), String> {
    let (_, samples, _) = estimate(skin, o)?;
    // Retain only converted position/normal/tangent arrays for each unique
    // source, not per-frame duplicates of face indices or rig/skin metadata.
    let frame_memory = samples
        .checked_mul(std::mem::size_of::<Vertex>())
        .and_then(|v| v.checked_add(o.times.len() * 512))
        .ok_or("cache frame allocation overflow")?;
    crate::resource_limits::reserve(frame_memory).map_err(|e| format!("limit_exceeded: {e}"))?;
    let mut frames = Vec::with_capacity(o.times.len());
    for (i, &time) in o.times.iter().enumerate() {
        crate::guard::check();
        let posed = sample(skin, time).map_err(|e| {
            if e.starts_with("limit_exceeded:") {
                e
            } else {
                format!("USD point cache {src} at {time}: {e}")
            }
        })?;
        if i == 0 {
            mesh_open(out, src, &posed, scale)?;
        }
        frames.push(
            frame(&skin.stream, &posed, o.code(time), scale).map_err(|e| {
                if e.starts_with("limit_exceeded:") {
                    e
                } else {
                    format!("USD point cache {src} at {time}: {e}")
                }
            })?,
        );
    }
    // Standard USD point and normal samples; cached tangent frames remain
    // the established custom primvar, and exact sample extents are authored.
    for (attr, kind) in [
        ("point3f[] points", 0),
        ("normal3f[] normals", 1),
        ("float4[] primvars:kimo:tangent", 2),
    ] {
        writeln!(out, "{attr}.timeSamples = {{").unwrap();
        for f in &frames {
            write!(out, "{:e}: [", f.code).unwrap();
            for (i, v) in f.vertices.iter().enumerate() {
                if i % 4096 == 0 {
                    crate::guard::check();
                }
                match kind {
                    0 => vec3(out, v.p),
                    1 => vec3(out, v.n),
                    _ => write!(
                        out,
                        "({:e},{:e},{:e},{:e}),",
                        v.t[0], v.t[1], v.t[2], v.t[3]
                    )
                    .unwrap(),
                }
            }
            out.push_str("],\n");
        }
        out.push_str("}\n");
    }
    out.push_str("float3[] extent.timeSamples = {\n");
    for f in &frames {
        write!(out, "{:e}: [", f.code).unwrap();
        vec3(out, f.lo);
        vec3(out, f.hi);
        out.push_str("],\n");
    }
    out.push_str("}\n}\n");
    Ok(())
}
