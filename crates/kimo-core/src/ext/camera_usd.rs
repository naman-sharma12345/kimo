//! OpenUSD camera handoff for the actual project/track-solved camera.
//! Kimo uses X right, Y down, Z forward, and stores a camera pivot one
//! screen focal length in front of the optical eye. USD cameras use X
//! right, Y up, -Z forward. B=diag(1,-1,-1) converts both world and local
//! axes; USD's camera-to-world quaternion represents B R B.
use super::kit::*;
use crate::model::Project;
use crate::three_d::Camera;
use std::fmt::Write as _;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

const MAX_SAMPLES: usize = 100_000;
const MAX_FRAME: i64 = 1 << 40;
type Quat = [f64; 4];
#[derive(Clone, Copy, Debug)]
struct Sample {
    timecode: f64,
    eye: [f64; 3],
    orient: Quat,
    focal: f32,
}
struct Options {
    first: i64,
    last: i64,
    offset: i64,
    subs: usize,
    scale: f64,
    meters_per_unit: f64,
    film_height_mm: f64,
    near: f64,
    far: f64,
}
fn hamilton(a: Quat, b: Quat) -> Quat {
    let [w, x, y, z] = a;
    let [r, i, j, k] = b;
    [
        w * r - x * i - y * j - z * k,
        w * i + x * r + y * k - z * j,
        w * j - x * k + y * r + z * i,
        w * k + x * j - y * i + z * r,
    ]
}

fn project_sample(
    p: &Project,
    frame: f64,
    code: f64,
    scale: f64,
    film_height: f32,
) -> Result<Sample, String> {
    let time = frame / p.fps;
    if !time.is_finite() {
        return Err("camera sample time overflow".into());
    }
    let cam = Camera::from_props(&p.camera, time);
    let half = cam.fov.to_radians() * 0.5;
    let focal_px = p.height as f64 / 2.0 / half.tan();
    // Preserve Kimo's *optical eye*, including focal-length animation,
    // not its stored forward pivot. Convert world units and change basis.
    let eye = [
        cam.pos[0] * scale,
        -cam.pos[1] * scale,
        (focal_px - cam.pos[2]) * scale,
    ];
    let (py, ty, rz) = (
        -cam.pan.to_radians() / 2.0,
        cam.tilt.to_radians() / 2.0,
        -cam.roll.to_radians() / 2.0,
    );
    // R_usd = R_y(-pan) R_x(tilt) R_z(-roll). Real part first.
    let q = hamilton(
        hamilton(
            [py.cos(), 0.0, py.sin(), 0.0],
            [ty.cos(), ty.sin(), 0.0, 0.0],
        ),
        [rz.cos(), 0.0, 0.0, rz.sin()],
    );
    let norm = q.iter().map(|v| v * v).sum::<f64>().sqrt();
    let orient = q.map(|v| v / norm);
    let focal = (f64::from(film_height) * focal_px / p.height as f64) as f32;
    if eye.iter().chain(orient.iter()).any(|x| !x.is_finite()) || !focal.is_finite() || focal <= 0.0
    {
        return Err(format!(
            "non-finite or unrepresentable camera at project frame {frame}"
        ));
    }
    Ok(Sample {
        timecode: code,
        eye,
        orient,
        focal,
    })
}

fn film_value(v: f64) -> Result<f32, String> {
    let f = v as f32;
    if f > 0.0 && f.is_finite() {
        Ok(f)
    } else {
        Err("camera film/clip value outside positive USD float range".into())
    }
}

fn stage(p: &Project, o: &Options) -> Result<(String, usize), String> {
    if p.width == 0
        || p.height == 0
        || p.width > i32::MAX as u32
        || p.height > i32::MAX as u32
        || !(p.fps.is_finite() && p.fps > 0.0)
    {
        return Err("invalid project raster/rate".into());
    }
    if o.first < 0
        || o.last < o.first
        || o.last > MAX_FRAME
        || o.offset.unsigned_abs() > MAX_FRAME as u64
        || !(1..=16).contains(&o.subs)
    {
        return Err(
            "invalid camera frame range or sample rate (start>=0, end>=start, 1..16 samples/frame)"
                .into(),
        );
    }
    if [o.scale, o.meters_per_unit, o.film_height_mm, o.near, o.far]
        .iter()
        .any(|x| !x.is_finite() || *x <= 0.0)
        || o.near >= o.far
    {
        return Err(
            "positive finite scale, stage units, film height and ordered clipping planes required"
                .into(),
        );
    }
    let scale = o.scale / o.meters_per_unit;
    if !scale.is_finite() || scale <= 0.0 {
        return Err("camera world scale is not representable".into());
    }
    let count = ((o.last - o.first) as u64)
        .checked_mul(o.subs as u64)
        .and_then(|n| n.checked_add(1))
        .ok_or("sample count overflow")?;
    if count > MAX_SAMPLES as u64 || count > crate::resource_limits::current().max_samples {
        return Err(format!(
            "camera sample count {count} exceeds limit (max {MAX_SAMPLES})"
        ));
    }
    let count = count as usize;
    // USD camera film/lens numbers are tenths of a scene unit, not mm
    // (unless the stage is centimeters). Keep the physical gate explicit.
    let film_y = film_value(o.film_height_mm * 0.01 / o.meters_per_unit)?;
    let film_x = film_value(f64::from(film_y) * p.width as f64 / p.height as f64)?;
    let near = film_value(o.near * scale)?;
    let far = film_value(o.far * scale)?;
    if near >= far {
        return Err("USD clipping planes collapse at float precision".into());
    }
    crate::resource_limits::reserve(count.checked_mul(640).ok_or("camera allocation overflow")?)?;
    crate::guard::check();
    let mut samples: Vec<Sample> = Vec::with_capacity(count);
    for i in 0..count {
        crate::guard::check();
        let frame = o.first as f64 + i as f64 / o.subs as f64;
        let code = frame + o.offset as f64;
        let mut s = project_sample(p, frame, code, scale, film_y)?;
        // Same orientation can have two quaternion signs. Keep adjacent
        // samples in the same hemisphere for stable interpolation.
        if samples.last().is_some_and(|old| {
            old.orient
                .iter()
                .zip(s.orient)
                .map(|(a, b)| a * b)
                .sum::<f64>()
                < 0.0
        }) {
            s.orient = s.orient.map(|v| -v);
        }
        samples.push(s);
    }
    let fmt3 = |v: [f64; 3]| format!("({:e}, {:e}, {:e})", v[0], v[1], v[2]);
    let fmt4 = |v: Quat| format!("({:e}, {:e}, {:e}, {:e})", v[0], v[1], v[2], v[3]);
    let first = &samples[0];
    let last = &samples[count - 1];
    let mut text = String::with_capacity(count.saturating_mul(220));
    writeln!(text,"#usda 1.0\n(\n    defaultPrim = \"Camera\"\n    upAxis = \"Y\"\n    metersPerUnit = {}\n    timeCodesPerSecond = {}\n    framesPerSecond = {}\n    startTimeCode = {}\n    endTimeCode = {}\n    renderSettingsPrimPath = \"/Render/Settings\"\n)\n",o.meters_per_unit,p.fps,p.fps,first.timecode,last.timecode).unwrap();
    writeln!(text,"def Camera \"Camera\"\n{{\n    token projection = \"perspective\"\n    float horizontalAperture = {film_x}\n    float verticalAperture = {film_y}\n    float horizontalApertureOffset = 0\n    float verticalApertureOffset = 0\n    float2 clippingRange = ({near}, {far})\n    float focalLength = {}\n    double3 xformOp:translate = {}\n    quatd xformOp:orient = {}\n    uniform token[] xformOpOrder = [\"xformOp:translate\", \"xformOp:orient\"]",first.focal,fmt3(first.eye),fmt4(first.orient)).unwrap();
    for attr in 0..3 {
        let name = [
            "double3 xformOp:translate",
            "quatd xformOp:orient",
            "float focalLength",
        ][attr];
        writeln!(text, "    {name}.timeSamples = {{").unwrap();
        for s in &samples {
            let val = match attr {
                0 => fmt3(s.eye),
                1 => fmt4(s.orient),
                _ => s.focal.to_string(),
            };
            writeln!(text, "        {}: {val},", s.timecode).unwrap();
        }
        writeln!(text, "    }}").unwrap();
    }
    writeln!(text,"}}\n\ndef Scope \"Render\" {{\n    def RenderSettings \"Settings\" {{\n        int2 resolution = ({}, {})\n        float pixelAspectRatio = 1\n        rel camera = </Camera>\n    }}\n}}",p.width,p.height).unwrap();
    Ok((text, count))
}

/// No-clobber publication; not a check-then-rename race. A failed render or
/// cancellation leaves no incomplete USD at the intended path.
pub(super) fn publish(path: &Path, body: &str) -> Result<(), String> {
    if path
        .extension()
        .and_then(|v| v.to_str())
        .is_none_or(|v| !v.eq_ignore_ascii_case("usda"))
    {
        return Err("USD handoff requires a .usda path".into());
    }
    let dir = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    struct Temp(PathBuf);
    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.0);
        }
    }
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let (temp, mut f) = (0..64)
        .find_map(|_| {
            let tmp = dir.join(format!(
                ".kimo-camera-{}-{}.tmp",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            let mut opts = std::fs::OpenOptions::new();
            opts.create_new(true).write(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                opts.mode(0o600);
            }
            match opts.open(&tmp) {
                Ok(f) => Some(Ok((Temp(tmp), f))),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => None,
                Err(e) => Some(Err(e.to_string())),
            }
        })
        .ok_or("could not allocate camera handoff staging file")??;
    f.write_all(body.as_bytes()).map_err(|e| e.to_string())?;
    f.sync_all().map_err(|e| e.to_string())?;
    drop(f);
    crate::guard::check();
    std::fs::hard_link(&temp.0, path)
        .map_err(|e| format!("USD handoff publication failed (no overwrite): {e}"))
}

fn run(ss: &mut Session, a: &Value) -> Result<Value, String> {
    let path = str_arg(a, "path")?;
    let int = |k: &str, d: i64| -> Result<i64, String> {
        match a.get(k) {
            None => Ok(d),
            Some(v) => v
                .as_i64()
                .filter(|v| v.unsigned_abs() <= MAX_FRAME as u64)
                .ok_or_else(|| format!("{k} requires a bounded integer")),
        }
    };
    let number = |k: &str, d: f64| -> Result<f64, String> {
        match a.get(k) {
            None => Ok(d),
            Some(v) => v.as_f64().ok_or_else(|| format!("{k} requires a number")),
        }
    };
    let o = Options {
        first: int("start_frame", 0)?,
        last: int(
            "end_frame",
            (ss.project.duration() * ss.project.fps).ceil().max(1.0) as i64 - 1,
        )?,
        offset: int("frame_offset", 0)?,
        subs: usize::try_from(int("samples_per_frame", 1)?)
            .map_err(|_| "samples_per_frame must be positive")?,
        scale: num_arg(a, "meters_per_kimo_pixel")?,
        meters_per_unit: number("meters_per_unit", 0.01)?,
        film_height_mm: number("film_height_mm", 24.0)?,
        near: number("near", 0.1)?,
        far: number("far", 1e6)?,
    };
    let (body, count) = stage(&ss.project, &o)?;
    publish(Path::new(path), &body)?;
    Ok(
        json!({"path":path,"camera_prim":"/Camera","settings_prim":"/Render/Settings","samples":count,
        "timeCodesPerSecond":ss.project.fps,"startTimeCode":o.first+o.offset,"endTimeCode":o.last+o.offset,
        "meters_per_kimo_pixel":o.scale,"meters_per_unit":o.meters_per_unit,"film_height_mm":o.film_height_mm,
        "resolution":[ss.project.width,ss.project.height],"format":"OpenUSD USDA camera","mutated":false}),
    )
}

pub fn commands() -> Vec<Command> {
    vec![Command{name:"export_camera_usda",description:"Export the actual animated project/solved camera to an OpenUSD ASCII camera stage with standard perspective optics and RenderSettings. Camera optical eye includes Kimo's focal-plane offset, world/local axes convert to Y-up negative-Z, frame_offset supports shot numbering (e.g. 1001). start_frame and end_frame are inclusive project frame indices, samples_per_frame 1..16. Explicit meters_per_kimo_pixel scale required; no inference of real-world solve scale. Only the camera and raster settings are exported, no lens-distortion, geometry or other scene data. No overwrite. No project mutation.",mutates:false,run,
        schema:obj(vec![("path",s("new .usda file")),("meters_per_kimo_pixel",n("physical scene scale; required")),
            ("meters_per_unit",n("stage unit, default .01 = centimeter")),("film_height_mm",n("vertical film gate, default 24 mm")),
            ("start_frame",json!({"type":"integer","minimum":0})),("end_frame",json!({"type":"integer","minimum":0})),("frame_offset",json!({"type":"integer"})),
            ("samples_per_frame",json!({"type":"integer","minimum":1,"maximum":16})),("near",n("near clipping in Kimo pixels")),("far",n("far clipping in Kimo pixels"))],
            &["path","meters_per_kimo_pixel"])}]
}
