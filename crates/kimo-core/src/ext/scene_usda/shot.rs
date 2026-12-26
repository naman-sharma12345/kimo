//! Sampled native shot context (hierarchical placements, centered camera, directional lights).
//! Geometry and rig data remain shared; only matrices and light channels are cached.
use super::{
    cache, f32_checked,
    matrix::{convert, local, pose, sampled_xforms, travel},
    Write,
};
use crate::{
    camera_projection::Camera,
    threed::{
        animate::{self, Animation, Keys},
        lighting_stage::{self, Light},
        mesh::Matrix,
        scene::Scene,
    },
};
use serde_json::Value;
const MAX_TRACK_KEYS: usize = 65_536;

pub(super) fn has_tracks(a: &Animation) -> bool {
    !a.nodes.is_empty() || a.camera.is_some() || !a.lights.is_empty()
}
/// Bound typed copying of optional animation arrays before serde allocates them.
pub(super) fn preflight(v: &Value) -> Result<(), String> {
    let Some(a) = v.as_object() else {
        return Ok(());
    };
    let mut count = 0usize;
    let mut key = |v: &Value| -> Result<(), String> {
        let n = v["times"]
            .as_array()
            .map_or(0, Vec::len)
            .max(v["values"].as_array().map_or(0, Vec::len));
        if n > 4096 {
            return Err("limit_exceeded: shot track max4096 keys".into());
        }
        count = count.checked_add(n).ok_or("shot key count overflow")?;
        if count > MAX_TRACK_KEYS {
            return Err("limit_exceeded: shot context max65536 total track keys".into());
        }
        Ok(())
    };
    for (name, fields) in [
        ("nodes", &["translation", "rotation", "scale"][..]),
        (
            "lights",
            &[
                "travel_direction",
                "radiance",
                "position",
                "intensity",
                "min_distance",
            ][..],
        ),
    ] {
        if let Some(tracks) = a.get(name).and_then(Value::as_array) {
            if tracks.len() > 64 {
                return Err("limit_exceeded: shot max64 node/light tracks".into());
            }
            for track in tracks {
                for field in fields {
                    key(&track[*field])?;
                }
            }
        }
    }
    if let Some(c) = a.get("camera") {
        for field in ["eye", "pan", "tilt", "roll"] {
            key(&c[field])?;
        }
    }
    crate::resource_limits::reserve(count * 128 + 1_048_576)
        .map_err(|e| format!("limit_exceeded: {e}"))
}
fn keys<T>(k: &Option<Keys<T>>) -> usize {
    k.as_ref().map_or(0, |k| k.times.len())
}
fn key_count(a: &Animation) -> usize {
    let n = a
        .nodes
        .iter()
        .map(|t| keys(&t.translation) + keys(&t.rotation) + keys(&t.scale))
        .sum::<usize>();
    let c = a.camera.as_ref().map_or(0, |t| {
        keys(&t.eye) + keys(&t.pan) + keys(&t.tilt) + keys(&t.roll)
    });
    let l = a
        .lights
        .iter()
        .map(|t| {
            keys(&t.travel_direction)
                + keys(&t.radiance)
                + keys(&t.position)
                + keys(&t.intensity)
                + keys(&t.min_distance)
        })
        .sum::<usize>();
    n + c + l
}
pub(super) fn estimate(
    sc: &Scene,
    a: &Animation,
    o: &cache::Options,
) -> Result<(usize, usize), String> {
    animate::validate(sc, a)?;
    let k = key_count(a);
    if k > MAX_TRACK_KEYS {
        return Err("limit_exceeded: shot context max65536 total keys".into());
    }
    let entities = sc.nodes.len() + sc.lights.len() + 1;
    let n = entities
        .checked_mul(o.times.len())
        .ok_or("shot context sample overflow")?;
    let bytes = n
        .checked_mul(768)
        .and_then(|v| v.checked_add(4096))
        .ok_or("shot context text overflow")?;
    let workload = (entities + k)
        .checked_mul(o.times.len())
        .ok_or("shot context work overflow")?;
    if workload as u64 > crate::resource_limits::current().max_samples || bytes > 128 * 1024 * 1024
    {
        return Err("limit_exceeded: shot context workload or text budget".into());
    }
    Ok((bytes, workload))
}
#[derive(Clone, Copy)]
pub(super) struct LightSample {
    pub matrix: Matrix,
    pub intensity: f32,
    pub color: [f32; 3],
}
pub(super) fn light(l: &Light) -> Result<LightSample, String> {
    let Light::Directional {
        travel_direction,
        radiance,
    } = l
    else {
        return Err("unsupported point light in USD shot context".into());
    };
    let peak = radiance.iter().copied().fold(0., f64::max);
    let c = if peak == 0. {
        [0.; 3]
    } else {
        radiance.map(|v| v / peak)
    };
    Ok(LightSample {
        matrix: travel(*travel_direction)?,
        intensity: f32_checked(peak)?,
        color: [f32_checked(c[0])?, f32_checked(c[1])?, f32_checked(c[2])?],
    })
}
pub(super) fn camera(cam: &Camera, scale: f64) -> Result<Matrix, String> {
    // Rows of camera-to-world are columns of world-to-camera. Use actual
    // Kimo view math with eye zero, avoiding cancellation.
    let mut zero = *cam;
    zero.eye = [0.; 3];
    let cols = [
        zero.view([1., 0., 0.])?,
        zero.view([0., 1., 0.])?,
        zero.view([0., 0., 1.])?,
    ];
    let cols = std::array::from_fn(|i| std::array::from_fn(|j| cols[j][i]));
    Ok(convert(&pose(cols, cam.eye), scale))
}
fn finite(m: Matrix) -> Result<Matrix, String> {
    if m.iter().flatten().any(|v| !v.is_finite()) {
        return Err("non-finite stage shot matrix".into());
    }
    Ok(m)
}
pub(super) struct Frame {
    pub code: f64,
    pub locals: Vec<Matrix>,
    pub camera: Matrix,
    pub lights: Vec<LightSample>,
}
pub(super) fn frames(
    sc: &Scene,
    a: &Animation,
    links: &[Option<usize>],
    o: &cache::Options,
    scale: f64,
) -> Result<Vec<Frame>, String> {
    estimate(sc, a, o)?;
    let bytes = o.times.len() * (sc.nodes.len() * 128 + sc.lights.len() * 160 + 512);
    crate::resource_limits::reserve(bytes).map_err(|e| format!("limit_exceeded: {e}"))?;
    let mut frames = Vec::with_capacity(o.times.len());
    for &t in &o.times {
        crate::guard::check();
        let context =
            animate::sample_context(sc, a, t).map_err(|e| format!("shot context at {t}: {e}"))?;
        lighting_stage::validate(&context.lights).map_err(|e| format!("shot light at {t}: {e}"))?;
        // Nodes in Kimo are absolute native world poses even when the
        // stage uses an explicit parent hierarchy. A static native child
        // under a moving parent therefore needs a compensating local sample.
        let mut locals = Vec::with_capacity(context.nodes.len());
        for (i, n) in context.nodes.iter().enumerate() {
            let m = local(&n.world, links[i].map(|p| &context.nodes[p].world))
                .map_err(|e| format!("shot node {i} at {t}: {e}"))?;
            locals.push(finite(convert(&m, scale))?);
        }
        let cam = finite(
            camera(&context.camera, scale).map_err(|e| format!("shot camera at {t}: {e}"))?,
        )?;
        let lights = context
            .lights
            .iter()
            .map(light)
            .collect::<Result<Vec<_>, _>>()?;
        frames.push(Frame {
            code: o.code(t),
            locals,
            camera: cam,
            lights,
        });
    }
    Ok(frames)
}
pub(super) fn light_samples(out: &mut String, frames: &[Frame], i: usize) -> Result<(), String> {
    sampled_xforms(out, frames.iter().map(|f| (f.code, &f.lights[i].matrix)))?;
    out.push_str("float inputs:intensity.timeSamples = {\n");
    for f in frames {
        writeln!(out, "{:e}: {:e},", f.code, f.lights[i].intensity).unwrap();
    }
    out.push_str("}\ncolor3f inputs:color.timeSamples = {\n");
    for f in frames {
        let [r, g, b] = f.lights[i].color;
        writeln!(out, "{:e}: ({r:e},{g:e},{b:e}),", f.code).unwrap();
    }
    out.push_str("}\n");
    Ok(())
}
