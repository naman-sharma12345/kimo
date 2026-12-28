//! Import baked rigid, centered perspective cameras from a normalized DCC
//! sample packet (OpenUSD adapter in tools/camera_usd_to_samples.py).
//! This is not a general USD parser or a lens-distortion importer.
use super::kit::*;
use crate::keyframe::{Ease, Prop};

const MAX_SAMPLES: usize = 100_000;
type Quat = [f64; 4];
type M = [[f64; 3]; 3];

fn rotation(q: Quat) -> Result<M, String> {
    if q.iter().any(|v| !v.is_finite()) {
        return Err("orientation must be finite".into());
    }
    let norm = q.iter().map(|v| v * v).sum::<f64>().sqrt();
    if (norm - 1.0).abs() > 1e-5 || !norm.is_finite() {
        return Err("orientation must be a unit quaternion".into());
    }
    // Basis conversion: USD world and camera-local X,Y,-Z become Kimo X,-Y,Z.
    let [w, x, y, z] = [q[0] / norm, q[1] / norm, -q[2] / norm, -q[3] / norm];
    Ok([
        [
            1.0 - 2.0 * (y * y + z * z),
            2.0 * (x * y - w * z),
            2.0 * (x * z + w * y),
        ],
        [
            2.0 * (x * y + w * z),
            1.0 - 2.0 * (x * x + z * z),
            2.0 * (y * z - w * x),
        ],
        [
            2.0 * (x * z - w * y),
            2.0 * (y * z + w * x),
            1.0 - 2.0 * (x * x + y * y),
        ],
    ])
}

fn closest(v: f64, prior: f64) -> f64 {
    prior + (v - prior + 180.0).rem_euclid(360.0) - 180.0
}
/// R = Ry(pan) Rx(tilt) Rz(roll). The two regular solutions plus
/// free roll at gimbal lock allow a continuous representative of control
/// angles wherever possible. Output rotation is correct at every sample.
pub(super) fn decompose(m: M, previous: Option<[f64; 3]>) -> [f64; 3] {
    let cos_tilt = m[1][0].hypot(m[1][1]);
    let tilt = (-m[1][2]).atan2(cos_tilt).to_degrees();
    let prior = previous.unwrap_or([0.0; 3]);
    if cos_tilt < 1e-10 {
        let roll = prior[2];
        let pan = (-m[2][0]).atan2(m[0][0]).to_degrees() + tilt.signum() * roll;
        return [closest(pan, prior[0]), closest(tilt, prior[1]), roll];
    }
    let pan = m[0][2].atan2(m[2][2]).to_degrees();
    let roll = m[1][0].atan2(m[1][1]).to_degrees();
    if previous.is_none() {
        return [pan, tilt, roll];
    }
    let unroll = |a: [f64; 3]| std::array::from_fn::<_, 3, _>(|i| closest(a[i], prior[i]));
    let a = unroll([pan, tilt, roll]);
    let b = unroll([pan + 180.0, 180.0 - tilt, roll + 180.0]);
    let distance = |v: [f64; 3]| {
        v.iter()
            .zip(prior)
            .map(|(x, y)| (x - y).powi(2))
            .sum::<f64>()
    };
    if distance(a) <= distance(b) {
        a
    } else {
        b
    }
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct CameraSample {
    timecode: f64,
    eye: [f64; 3],
    orientation_wxyz: Quat,
    vertical_fov_degrees: f64,
    aspect_ratio: f64,
}

fn run(ss: &mut Session, a: &Value) -> Result<Value, String> {
    let ratio = num_arg(a, "meters_per_unit")? / num_arg(a, "meters_per_kimo_pixel")?;
    let tcps = num_arg(a, "time_codes_per_second")?;
    let offset = match a.get("timecode_offset") {
        None => 0.0,
        Some(v) => v.as_f64().ok_or("timecode_offset must be a number")?,
    };
    let replace = a
        .get("replace")
        .map(|v| v.as_bool().ok_or("replace must be boolean"))
        .transpose()?
        .unwrap_or(false);
    if !(ratio.is_finite() && ratio > 0.0 && tcps.is_finite() && tcps > 0.0 && offset.is_finite())
        || ss.project.width == 0
        || ss.project.height == 0
        || num_arg(a, "meters_per_unit")? <= 0.0
        || num_arg(a, "meters_per_kimo_pixel")? <= 0.0
    {
        return Err("positive finite stage/unit scale and timecode rate required".into());
    }
    if !replace && !ss.project.camera.is_empty() {
        return Err("existing project camera requires replace:true".into());
    }
    let samples = a
        .get("samples")
        .and_then(Value::as_array)
        .ok_or("samples array required")?;
    if samples.is_empty()
        || samples.len() > MAX_SAMPLES
        || samples.len() as u64 > crate::resource_limits::current().max_samples
    {
        return Err(format!(
            "camera sample limit: 1..{MAX_SAMPLES} and session max_samples"
        ));
    }
    crate::resource_limits::reserve(
        samples
            .len()
            .checked_mul(1024)
            .ok_or("camera allocation overflow")?,
    )?;
    crate::guard::check();
    let fields = [
        "cam_x", "cam_y", "cam_z", "cam_pan", "cam_tilt", "cam_roll", "cam_fov",
    ];
    let mut props: [Prop; 7] = std::array::from_fn(|_| Prop::new(0.0));
    for p in &mut props {
        p.keys.reserve(samples.len());
    }
    let (mut previous, mut prev_time, mut start) = (None, None, 0.0);
    let aspect = ss.project.width as f64 / ss.project.height as f64;
    for (i, row) in samples.iter().enumerate() {
        crate::guard::check();
        let s: CameraSample =
            serde_json::from_value(row.clone()).map_err(|e| format!("sample {i}: {e}"))?;
        let t = (s.timecode - offset) / tcps;
        let fov = s.vertical_fov_degrees;
        if !t.is_finite() || t < 0.0 || prev_time.is_some_and(|p| t - p <= 1e-6) {
            return Err(format!(
                "sample {i}: timeline seconds must be nonnegative and strictly increasing by >1e-6"
            ));
        }
        if !s.aspect_ratio.is_finite() || (s.aspect_ratio / aspect - 1.0).abs() > 1e-5 {
            return Err(format!("sample {i}: film gate does not match square-pixel project aspect {aspect}; conform plate/gate explicitly first"));
        }
        if !fov.is_finite() || !(5.0..=170.0).contains(&fov) {
            return Err(format!(
                "sample {i}: vertical field of view outside Kimo range 5..170"
            ));
        }
        let angles = decompose(rotation(s.orientation_wxyz)?, previous);
        let focal_px = (ss.project.height as f64 / 2.0) / (fov.to_radians() / 2.0).tan();
        // Convert USD's explicit eye to the legacy Kimo pivot, not vice versa.
        let v = [
            ratio * s.eye[0],
            -ratio * s.eye[1],
            -ratio * s.eye[2] + focal_px,
            angles[0],
            angles[1],
            angles[2],
            fov,
        ];
        if v.iter().any(|v| !v.is_finite()) {
            return Err(format!("sample {i}: camera conversion overflow"));
        }
        for (p, val) in props.iter_mut().zip(v) {
            if i == 0 {
                p.base = val;
            }
            p.set_key(t, val, Ease::Linear);
        }
        if i == 0 {
            start = t;
        }
        previous = Some(angles);
        prev_time = Some(t);
    }
    // All input checked and curves allocated; replace atomically as one undo
    // operation. Do not disturb unrelated camera properties.
    for (field, p) in fields.into_iter().zip(props) {
        ss.project.camera.insert(field.into(), p);
    }
    Ok(
        json!({"samples":samples.len(),"range_seconds":[start,prev_time.unwrap()],
        "properties":fields,"source_convention":"USD Y-up, -Z-forward, camera-to-world quaternion",
        "notes":"Rigid centered perspective only; correct at input samples; Euler interpolation between samples; film gate matched, no lens distortion/offset/clipping imported"}),
    )
}

pub fn commands() -> Vec<Command> {
    vec![Command{name:"import_camera_samples",description:"Import a baked centered perspective camera from a normalized OpenUSD/DCC camera sample packet. Each sample supplies timecode, optical eye in scene units, unit camera-to-world quaternion in wxyz order (right-handed Y-up, negative-Z forward), vertical FOV in degrees, and film gate aspect ratio. time_codes_per_second converts labels to seconds, timecode_offset removes start numbering. Explicit physical scene scale; project raster aspect and supported FOV must match. Validated atomically; replace:true required for an existing project camera. Does not read arbitrary USD or import geometry, lens distortion, aperture offsets, clipping or nonrigid transforms. Use the optional Pixar bridge to generate this packet from a USD rig.",mutates:true,run,
    schema:obj(vec![("samples",json!({"type":"array","minItems":1,"maxItems":MAX_SAMPLES,"items":{"type":"object","required":["timecode","eye","orientation_wxyz","vertical_fov_degrees","aspect_ratio"],"properties":{"timecode":{"type":"number"},"eye":{"type":"array","minItems":3,"maxItems":3,"items":{"type":"number"}},"orientation_wxyz":{"type":"array","minItems":4,"maxItems":4,"items":{"type":"number"}},"vertical_fov_degrees":{"type":"number"},"aspect_ratio":{"type":"number"}}}})),
        ("meters_per_unit",n("meters per source scene unit")),("meters_per_kimo_pixel",n("meters per Kimo world pixel")),
        ("time_codes_per_second",n("source timecode rate")),("timecode_offset",n("source code for Kimo timeline zero, default 0")),("replace",json!({"type":"boolean"}))],
        &["samples","meters_per_unit","meters_per_kimo_pixel","time_codes_per_second"])}]
}
