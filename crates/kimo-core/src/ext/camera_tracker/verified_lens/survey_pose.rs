//! Strict metric camera solve from externally surveyed/artist-reviewed
//! landmarks. It does not infer 3D geometry or feature identity from footage.
//! A deterministic robust fit is validated independently on fixed heldout
//! landmarks, and no partial pose sequence or project edit is published.
use super::{kernel, CertificateRecord, LensData};
use crate::ext::{
    camera_solve::lens_plate_geometry,
    kit::*,
    track_diag::{check_survey_plate_clock, SourceBinding},
};
use crate::model::Source;
use std::{
    collections::{BTreeMap, BTreeSet},
    result::Result,
};
#[path = "survey_pose/solver.rs"]
mod solver;
const MAX_POINTS: usize = 256;
const MAX_FRAMES: usize = 64;
const MAX_FRAME: usize = 4095;
const MAX_OBSERVATIONS: usize = 8192;
const MAX_RANSAC_WORK: usize = 2_000_000;

#[derive(Clone, Copy, serde::Deserialize, serde::Serialize, PartialEq)]
#[serde(rename_all = "snake_case")]
enum Role {
    Train,
    Heldout,
}
#[derive(Clone, Copy, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "snake_case")]
enum Unit {
    Meters,
    Centimeters,
    Millimeters,
    SurveyUnits,
}
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Landmark {
    id: String,
    world: [f64; 3],
    role: Role,
}
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Seen {
    id: String,
    pixel: [f64; 2],
}
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct FrameRequest {
    source_frame: usize,
    observations: Vec<Seen>,
}
#[derive(serde::Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
struct ReviewGates {
    ransac_iterations: usize,
    inlier_threshold_px: f64,
    min_train_inlier_fraction: f64,
    max_train_rms_px: f64,
    max_heldout_px: f64,
    min_train_hull_fraction: f64,
    min_heldout_hull_fraction: f64,
}
impl ReviewGates {
    fn check(&self) -> Result<solver::Gates, String> {
        if !(96..=512).contains(&self.ransac_iterations)
            || !(0.05..=8.).contains(&self.inlier_threshold_px)
            || !(0.70..=1.).contains(&self.min_train_inlier_fraction)
            || !(0.01..=self.inlier_threshold_px).contains(&self.max_train_rms_px)
            || !(0.01..=2.).contains(&self.max_heldout_px)
            || !(0.025..=1.).contains(&self.min_train_hull_fraction)
            || !(0.015..=1.).contains(&self.min_heldout_hull_fraction)
        {
            return Err("survey camera requires bounded explicit RANSAC, consensus, residual and independent image hull gates".into());
        }
        Ok(solver::Gates {
            iterations: self.ransac_iterations,
            threshold: self.inlier_threshold_px,
            inlier_fraction: self.min_train_inlier_fraction,
            train_rms: self.max_train_rms_px,
            heldout_max: self.max_heldout_px,
            train_hull: self.min_train_hull_fraction,
            heldout_hull: self.min_heldout_hull_fraction,
        })
    }
}
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    clip_id: String,
    expect_source_sha256: String,
    world_unit: Unit,
    lens: LensData,
    certified_radius: f64,
    gates: ReviewGates,
    landmarks: Vec<Landmark>,
    frames: Vec<FrameRequest>,
}
fn id_ok(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
}
fn sha_ok(s: &str) -> bool {
    s.len() == 64
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}
fn run(ss: &mut Session, a: &Value) -> Result<Value, String> {
    // Bound nested input arrays before typed cloning; no file I/O or model
    // allocations take place for out-of-contract requests.
    let n = a
        .get("landmarks")
        .and_then(Value::as_array)
        .filter(|p| (18..=MAX_POINTS).contains(&p.len()))
        .ok_or("survey requires 18..256 distinct explicitly identified landmarks")?
        .len();
    let frames = a
        .get("frames")
        .and_then(Value::as_array)
        .filter(|f| (1..=MAX_FRAMES).contains(&f.len()))
        .ok_or("survey requires 1..64 explicitly ordered source frames")?;
    let mut total = 0usize;
    for f in frames {
        let k = f
            .get("observations")
            .and_then(Value::as_array)
            .filter(|v| (18..=n).contains(&v.len()))
            .ok_or("survey each frame requires 18..landmark_count unique observations")?
            .len();
        total += k;
    }
    if total > MAX_OBSERVATIONS {
        return Err("survey observation aggregate exceeds 8192 rows".into());
    }
    let r: Request =
        serde_json::from_value(a.clone()).map_err(|e| format!("survey camera request: {e}"))?;
    let gates = r.gates.check()?;
    if total
        .checked_mul(gates.iterations + 1)
        .is_none_or(|x| x > MAX_RANSAC_WORK)
    {
        return Err("survey camera aggregate RANSAC work exceeds bounded profile; request shorter independent ranges".into());
    }
    if r.clip_id.is_empty() || !sha_ok(&r.expect_source_sha256) {
        return Err(
            "survey camera requires explicit clip and reviewed lowercase full original SHA256"
                .into(),
        );
    }
    let mut landmarks = BTreeMap::new();
    for l in &r.landmarks {
        if !id_ok(&l.id)
            || l.world.iter().any(|x| !x.is_finite() || x.abs() > 1e9)
            || landmarks.insert(l.id.as_str(), l).is_some()
        {
            return Err("survey invalid or duplicate landmark ID/coordinate".into());
        }
    }
    for (i, l) in r.landmarks.iter().enumerate() {
        if r.landmarks[..i].iter().any(|b| b.world == l.world) {
            return Err("survey landmark roles must not alias the same world point".into());
        }
    }
    let p = &ss.project;
    let w = p.width as usize;
    let h = p.height as usize;
    if w < 16
        || h < 16
        || w.checked_mul(h)
            .is_none_or(|n| n as u64 > crate::resource_limits::current().max_pixels)
        || !p.fps.is_finite()
        || p.fps <= 0.
    {
        return Err("survey camera requires a bounded registered native canvas and clock".into());
    }
    let lens = r.lens.lens();
    let certificate = kernel::certify(lens, w, h, r.certified_radius)?;
    let mut previous = None;
    let mut all = Vec::with_capacity(r.frames.len());
    for f in &r.frames {
        if f.source_frame > MAX_FRAME || previous.is_some_and(|x| x >= f.source_frame) {
            return Err("survey source frames must be strictly increasing native ordinals 0..4095 (no interpolation or duplicates)".into());
        }
        previous = Some(f.source_frame);
        let mut ids = BTreeSet::new();
        let mut obs = Vec::with_capacity(f.observations.len());
        for b in &f.observations {
            let l = landmarks
                .get(b.id.as_str())
                .ok_or("survey observation refers to unknown landmark ID")?;
            if !ids.insert(b.id.as_str())
                || b.pixel.iter().any(|x| !x.is_finite())
                || b.pixel[0] < 0.5
                || b.pixel[0] > w as f64 - 0.5
                || b.pixel[1] < 0.5
                || b.pixel[1] > h as f64 - 0.5
            {
                return Err(
                    "survey duplicate landmark observation or pixel outside native center grid"
                        .into(),
                );
            }
            obs.push((
                b.id.as_str(),
                solver::Observation {
                    world: l.world,
                    pixel: b.pixel,
                    heldout: l.role == Role::Heldout,
                },
            ));
        }
        // Stable training order independent of JSON observation array order;
        // roles are permanent and cannot be switched across frames.
        obs.sort_by(|a, b| a.0.cmp(b.0));
        if obs.iter().filter(|x| x.1.heldout).count() < 6
            || obs.iter().filter(|x| !x.1.heldout).count() < 12
        {
            return Err("survey each frame requires at least 12 training and 6 held-out observations with fixed roles".into());
        }
        all.push(obs);
    }
    let last = previous.ok_or("survey no frames")?;
    // Native raster identity, not a fitted or retimed timeline preview. No
    // optical tracking, interpolation or pixel-value/color assumptions are
    // implied by this externally supplied correspondence workflow.
    if p.tracks.iter().map(|t| t.clips.len()).sum::<usize>() != 1 {
        return Err("survey source must be an isolated original media clip".into());
    }
    let c = p
        .find_clip(&r.clip_id)
        .ok_or("survey source clip missing")?;
    lens_plate_geometry(p, c)?;
    if c.in_point != 0.
        || c.speed != 1.
        || c.reverse_picture.is_some()
        || c.grade_graph.is_some()
        || c.motion_blur != 0.
        || p.frame_blend_conform
        || c.props
            .get("audio_only")
            .is_some_and(|q| q.base != 0. || !q.keys.is_empty() || !q.expr.is_empty())
        || !c.start.is_finite()
        || c.start < 0.
        || (c.start * p.fps - (c.start * p.fps).round()).abs() > 1e-6
        || !c.duration.is_finite()
        || last as f64 / p.fps + 1e-4 >= c.duration
    {
        return Err("survey source needs untrimmed unit-speed original raster on exact frame grid, no retiming or effects".into());
    }
    let Source::Media { asset } = &c.source else {
        return Err("survey source must be media".into());
    };
    let asset = p.assets.get(asset).ok_or("survey source asset missing")?;
    let original = p.resolve(&asset.path);
    if asset.width as usize != w
        || asset.height as usize != h
        || asset.fps != p.fps
        || !original.to_ascii_lowercase().ends_with(".mkv")
    {
        return Err("survey source must be native-size/rate original FFV1 Matroska plate; conform explicitly first".into());
    }
    let bound = SourceBinding::capture(p, c)?;
    let summary = SourceBinding::summary(&Ok(bound.clone()));
    if summary["file_sha256"].as_str() != Some(r.expect_source_sha256.as_str()) {
        return Err("survey source SHA256 differs from reviewed original".into());
    }
    check_survey_plate_clock(&original, w, h, p.fps, last + 1)
        .map_err(|e| format!("survey native frame clock/format: {e}"))?;
    crate::resource_limits::reserve(
        total
            .checked_mul(1024)
            .ok_or("survey observation memory bound overflow")?,
    )?;
    let mut solved = Vec::with_capacity(r.frames.len());
    for (f, obs) in r.frames.iter().zip(&all) {
        crate::guard::check();
        let data = obs.iter().map(|(_, o)| *o).collect::<Vec<_>>();
        let q = solver::solve(&data, lens, certificate, w, h, gates)
            .map_err(|e| format!("survey source frame {}: {e}", f.source_frame))?;
        let rows=obs.iter().zip(q.points).map(|(&(id,o),v)|json!({"id":id,"role":if o.heldout{"heldout"}else{"train"},"world":o.world,"observed_pixel":o.pixel,"projected_distorted_pixel":v.xy,"camera_depth_world_units":v.depth,"residual_px":v.error,"accepted":v.accepted})).collect::<Vec<_>>();
        solved.push(json!({"source_frame":f.source_frame,"source_time_seconds":f.source_frame as f64/p.fps,"timeline_time_seconds":c.start+f.source_frame as f64/p.fps,
            "world_to_camera_rotation":q.pose.r,"world_to_camera_translation":q.pose.t,"camera_center_world":q.center,"ideal_projection_matrix_row_major":q.projection,
            "train_inliers":q.train_inliers,"train_rms_px":q.train_rms,"heldout_rms_px":q.heldout_rms,"heldout_max_px":q.heldout_max,"pose_normal_eigenvalue_ratio":q.rank,
            "train_world_covariance_eigenvalue_ratio":q.train_spread,"heldout_world_covariance_eigenvalue_ratio":q.heldout_spread,"train_hull_fraction":q.train_hull,"heldout_hull_fraction":q.heldout_hull,
            "max_full_world_projection_difference_px":q.max_world_projection_difference,"observations":rows}));
    }
    // A failure at ANY frame refuses the whole returned solve. Keep the
    // historical source checked after native clock inspection and fitting.
    bound.verify(p, c)?;
    let hash = crate::deps::sha256_hex(&serde_json::to_vec(a).map_err(|e| e.to_string())?);
    Ok(
        json!({"format":"kimo_surveyed_camera_pose_v1","clip_id":r.clip_id,"source_binding":summary,"reviewed_request_sha256":hash,"calibration_size":[w,h],"fps":p.fps,
        "world_unit":r.world_unit,"lens":r.lens,"certified_radius":r.certified_radius,"lens_certificate":CertificateRecord::from(certificate),"gates":r.gates,
        "registered_frames":solved.len(),"frames":solved,"convention":"right-handed CV: Xcamera=R*Xworld+t; x right, y down, z forward; center=-transpose(R)*t; top-left raster origin with centers at +0.5; ideal projection K[R|t], apply Brown-Conrady separately for distorted pixels",
        "scope":"Caller-supplied world positions and registered image correspondences; no feature identity or captured geometry inferred from source pixels. Independent frozen held-out IDs never fit/rank the pose. No project camera application or interpolation of unobserved frames.","project_changed":false}),
    )
}
fn tuple(n: usize) -> Value {
    json!({"type":"array","minItems":n,"maxItems":n,"items":{"type":"number"}})
}
pub(super) fn command() -> Command {
    let landmark = json!({"type":"object","additionalProperties":false,"required":["id","world","role"],"properties":{"id":{"type":"string"},"world":tuple(3),"role":{"type":"string","enum":["train","heldout"]}}});
    let seen = json!({"type":"object","additionalProperties":false,"required":["id","pixel"],"properties":{"id":{"type":"string"},"pixel":tuple(2)}});
    let frame = json!({"type":"object","additionalProperties":false,"required":["source_frame","observations"],"properties":{"source_frame":{"type":"integer","minimum":0,"maximum":MAX_FRAME},"observations":{"type":"array","minItems":18,"maxItems":MAX_POINTS,"items":seen}}});
    let lens = json!({"type":"object","additionalProperties":false,"required":["focal_px","cx_px","cy_px","k1","k2","p1","p2"],"properties":{"focal_px":{"type":"number"},"cx_px":{"type":"number"},"cy_px":{"type":"number"},"k1":{"type":"number"},"k2":{"type":"number"},"p1":{"type":"number"},"p2":{"type":"number"}}});
    let gates = json!({"type":"object","additionalProperties":false,"required":["ransac_iterations","inlier_threshold_px","min_train_inlier_fraction","max_train_rms_px","max_heldout_px","min_train_hull_fraction","min_heldout_hull_fraction"],"properties":{
        "ransac_iterations":{"type":"integer","minimum":96,"maximum":512},"inlier_threshold_px":{"type":"number","minimum":0.05,"maximum":8},"min_train_inlier_fraction":{"type":"number","minimum":0.70,"maximum":1},"max_train_rms_px":{"type":"number","minimum":0.01,"maximum":8},"max_heldout_px":{"type":"number","minimum":0.01,"maximum":2},"min_train_hull_fraction":{"type":"number","minimum":0.025,"maximum":1},"min_heldout_hull_fraction":{"type":"number","minimum":0.015,"maximum":1}}});
    let mut schema = obj(
        vec![
            (
                "clip_id",
                s("isolated original native-size/rate video-only FFV1 Matroska"),
            ),
            (
                "expect_source_sha256",
                s("reviewed full original source SHA256"),
            ),
            (
                "world_unit",
                json!({"type":"string","enum":["meters","centimeters","millimeters","survey_units"]}),
            ),
            ("lens", lens),
            (
                "certified_radius",
                n("genuinely calibrated normalized convex disk radius .01..8"),
            ),
            ("gates", gates),
            (
                "landmarks",
                json!({"type":"array","minItems":18,"maxItems":MAX_POINTS,"items":landmark}),
            ),
            (
                "frames",
                json!({"type":"array","minItems":1,"maxItems":MAX_FRAMES,"items":frame}),
            ),
        ],
        &[
            "clip_id",
            "expect_source_sha256",
            "world_unit",
            "lens",
            "certified_radius",
            "gates",
            "landmarks",
            "frames",
        ],
    );
    schema["additionalProperties"] = json!(false);
    Command{name:"solve_surveyed_camera",description:"Resect a fixed-metric camera from reviewed identified 3D world landmarks and exact native-frame 2D distorted pixel observations. Explicit SHA-bound original FFV1 raster, certified static Brown-Conrady calibration, deterministic conditioned DLT-RANSAC and proper rigid pixel-space refinement. Fixed separate training/heldout IDs, noncoplanar world and image hull coverage, positive depth, observability and explicit residual gates; refuses any unregistered or inadequate frame, no carried poses. Returns exact world-to-camera R/t/center, off-axis ideal projection matrix, distorted observations/residuals, and source/request identities. No geometry inference from pixels or project edits, no automatic centered-camera application.",mutates:false,schema,run}
}
