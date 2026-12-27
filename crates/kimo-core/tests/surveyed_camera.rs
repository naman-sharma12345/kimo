//! Native source-bound surveyed camera resection. Independent Euler/Brown
//! geometry, explicitly heldout landmarks and deliberately wrong train IDs.
use kimo_core::commands::{dispatch, Session};
use serde_json::{json, Value};
use std::{
    io::Write,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::atomic::{AtomicU64, Ordering},
};
const W: usize = 320;
const H: usize = 180;
const FPS: usize = 25;
struct Temp(PathBuf);
impl Temp {
    fn new() -> Self {
        static N: AtomicU64 = AtomicU64::new(0);
        loop {
            let p = std::env::temp_dir().join(format!(
                "kimo-surveyed-camera-{}-{}",
                std::process::id(),
                N.fetch_add(1, Ordering::Relaxed)
            ));
            match std::fs::create_dir(&p) {
                Ok(()) => return Self(p),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => panic!("{e}"),
            }
        }
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
fn call(s: &mut Session, n: &str, a: Value) -> Value {
    dispatch(s, n, &a).unwrap_or_else(|e| panic!("{n}: {e}"))
}
fn movie(path: &Path) {
    let mut child = Command::new("ffmpeg")
        .args([
            "-v", "error", "-f", "rawvideo", "-pix_fmt", "gray", "-s", "320x180", "-r", "25", "-i",
            "pipe:0", "-an", "-c:v", "ffv1", "-threads", "1", "-n",
        ])
        .arg(path)
        .stdin(Stdio::piped())
        .spawn()
        .expect("FFmpeg required");
    let mut pipe = child.stdin.take().unwrap();
    for frame in 0..3 {
        let pixels = (0..W * H)
            .map(|k| ((k * 31 + frame * 11) % 256) as u8)
            .collect::<Vec<_>>();
        pipe.write_all(&pixels).unwrap();
    }
    drop(pipe);
    assert!(child.wait().unwrap().success());
}
fn setup(path: &Path) -> (Session, Value) {
    let mut s = Session::new();
    call(
        &mut s,
        "project_set",
        json!({"width":W,"height":H,"fps":FPS,"render_quality":"current","frame_blend_conform":false}),
    );
    let t = call(&mut s, "add_track", json!({}))["track_id"].clone();
    let a = call(&mut s, "import_media", json!({"path":path}))["asset_id"].clone();
    let c=call(&mut s,"add_clip",json!({"track_id":t,"asset_id":a,"source_type":"media","start":0,"duration":3./FPS as f64,"fit":"stretch"}))["clip_id"].clone();
    (s, c)
}
type M3 = [[f64; 3]; 3];
type P3 = [f64; 3];
fn camera(i: usize) -> (M3, P3, P3) {
    let i = i as f64;
    let (sx, cx) = (0.045 + i * 0.008).sin_cos();
    let (sy, cy) = (-0.09 + i * 0.017).sin_cos();
    let (sz, cz) = (0.025 - i * 0.007).sin_cos();
    let r = [
        [cz * cy, cz * sy * sx - sz * cx, cz * sy * cx + sz * sx],
        [sz * cy, sz * sy * sx + cz * cx, sz * sy * cx - cz * sx],
        [-sy, cy * sx, cy * cx],
    ];
    let t = [0.20 + i * 0.12, -0.17 + i * 0.03, 1.1 - i * 0.04];
    let center = std::array::from_fn(|j| -(0..3).map(|k| r[k][j] * t[k]).sum::<f64>());
    (r, t, center)
}
fn distort(c: P3) -> [f64; 2] {
    let x = c[0] / c[2];
    let y = c[1] / c[2];
    let u = x * x + y * y;
    let d = 1. - 0.18 * u + 0.06 * u * u;
    [
        210. * (x * d + 0.028 * x * y - 0.009 * (3. * x * x + y * y)) + 157.2,
        210. * (y * d + 0.014 * (x * x + 3. * y * y) - 0.018 * x * y) + 88.3,
    ]
}
fn mul(r: M3, t: P3, x: P3) -> P3 {
    std::array::from_fn(|i| r[i][0] * x[0] + r[i][1] * x[1] + r[i][2] * x[2] + t[i])
}
fn req(c: &Value, path: &Path) -> Value {
    let mut landmarks = Vec::new();
    for j in 0..5 {
        for i in 0..8 {
            let k = j * 8 + i;
            landmarks.push(json!({"id":format!("p{k:02}"),"world":[(i as f64-3.5)*0.63,(j as f64-2.)*0.55,4.0+((k*13+7)%9) as f64*0.33],"role":if k%4==0||k==39{"heldout"}else{"train"}}));
        }
    }
    let frames = [0usize, 2].map(|f| {
        let (r, t, _) = camera(f);
        let obs = landmarks
            .iter()
            .enumerate()
            .map(|(k, v)| {
                let x = std::array::from_fn(|i| v["world"][i].as_f64().unwrap());
                let mut pixel = distort(mul(r, t, x));
                if [3, 9, 17, 25, 33].contains(&k) {
                    pixel[0] += 10.;
                    pixel[1] -= 8.;
                }
                json!({"id":v["id"],"pixel":pixel})
            })
            .collect::<Vec<_>>();
        json!({"source_frame":f,"observations":obs})
    });
    json!({"clip_id":c,"expect_source_sha256":kimo_core::deps::sha256_hex(&std::fs::read(path).unwrap()),"world_unit":"meters",
        "lens":{"focal_px":210.,"cx_px":157.2,"cy_px":88.3,"k1":-0.18,"k2":0.06,"p1":0.014,"p2":-0.009},"certified_radius":1.5,
        "gates":{"ransac_iterations":192,"inlier_threshold_px":0.25,"min_train_inlier_fraction":0.75,"max_train_rms_px":0.05,"max_heldout_px":0.08,"min_train_hull_fraction":0.06,"min_heldout_hull_fraction":0.03},"landmarks":landmarks,"frames":frames})
}
#[test]
fn native_metric_absolute_poses_and_heldout_isolation() {
    let d = Temp::new();
    let path = d.0.join("survey.mkv");
    movie(&path);
    let (mut s, c) = setup(&path);
    let request = req(&c, &path);
    let before = serde_json::to_vec(&s.project).unwrap();
    let history = s.undo.len();
    let v = call(&mut s, "solve_surveyed_camera", request.clone());
    assert_eq!(v["registered_frames"], 2);
    assert_eq!(
        v["source_binding"]["file_sha256"],
        request["expect_source_sha256"]
    );
    for f in v["frames"].as_array().unwrap() {
        let i = f["source_frame"].as_u64().unwrap() as usize;
        let (r, t, center) = camera(i);
        assert_eq!(f["train_inliers"], 24);
        assert!(f["heldout_max_px"].as_f64().unwrap() < 1e-6);
        assert!(f["train_rms_px"].as_f64().unwrap() < 1e-6);
        for a in 0..3 {
            assert!((f["camera_center_world"][a].as_f64().unwrap() - center[a]).abs() < 1e-7);
            assert!((f["world_to_camera_translation"][a].as_f64().unwrap() - t[a]).abs() < 1e-7);
            for b in 0..3 {
                assert!(
                    (f["world_to_camera_rotation"][a][b].as_f64().unwrap() - r[a][b]).abs() < 1e-8
                );
            }
        }
        // Independent, never supplied 3D probe projected by returned
        // ideal matrix + explicit lens, compared to known camera geometry.
        let x = [0.31, -0.21, 6.7];
        let xh = [x[0], x[1], x[2], 1.];
        let q: P3 = std::array::from_fn(|a| {
            (0..4)
                .map(|b| {
                    f["ideal_projection_matrix_row_major"][a][b]
                        .as_f64()
                        .unwrap()
                        * xh[b]
                })
                .sum()
        });
        let ideal = [
            (q[0] / q[2] - 157.2) / 210.,
            (q[1] / q[2] - 88.3) / 210.,
            1.,
        ];
        let a = distort(ideal);
        let b = distort(mul(r, t, x));
        assert!((a[0] - b[0]).hypot(a[1] - b[1]) < 1e-6);
    }
    let mut modified = request.clone();
    for f in modified["frames"].as_array_mut().unwrap() {
        let obs = f["observations"].as_array_mut().unwrap();
        obs.reverse();
        let point = obs.iter_mut().find(|v| v["id"] == "p00").unwrap();
        point["pixel"][0] = json!(point["pixel"][0].as_f64().unwrap() + 0.02);
    }
    let b = call(&mut s, "solve_surveyed_camera", modified);
    for (a, b) in v["frames"]
        .as_array()
        .unwrap()
        .iter()
        .zip(b["frames"].as_array().unwrap())
    {
        assert_eq!(a["world_to_camera_rotation"], b["world_to_camera_rotation"]);
        assert_eq!(
            a["world_to_camera_translation"],
            b["world_to_camera_translation"]
        );
    }
    assert_eq!(before, serde_json::to_vec(&s.project).unwrap());
    assert_eq!(history, s.undo.len());
}
#[test]
fn refuses_bad_heldout_degenerate_and_wrong_source_without_edit() {
    let d = Temp::new();
    let path = d.0.join("survey-neg.mkv");
    movie(&path);
    let (mut s, c) = setup(&path);
    let request = req(&c, &path);
    let before = serde_json::to_vec(&s.project).unwrap();
    let history = s.undo.len();
    let original = std::fs::read(&path).unwrap();
    let mut bad = request.clone();
    bad["frames"][1]["observations"][0]["pixel"][0] = json!(
        bad["frames"][1]["observations"][0]["pixel"][0]
            .as_f64()
            .unwrap()
            + 2.
    );
    assert!(dispatch(&mut s, "solve_surveyed_camera", &bad)
        .unwrap_err()
        .contains("held-out maximum"));
    let mut bad = request.clone();
    for p in bad["landmarks"].as_array_mut().unwrap() {
        p["world"][2] = json!(5.);
    }
    assert!(dispatch(&mut s, "solve_surveyed_camera", &bad)
        .unwrap_err()
        .contains("coplanar"));
    let mut bad = request.clone();
    bad["expect_source_sha256"] = json!("0".repeat(64));
    assert!(dispatch(&mut s, "solve_surveyed_camera", &bad)
        .unwrap_err()
        .contains("SHA256"));
    let mut bad = request.clone();
    bad["frames"][1]["source_frame"] = json!(0);
    assert!(dispatch(&mut s, "solve_surveyed_camera", &bad)
        .unwrap_err()
        .contains("strictly increasing"));
    let mut bad = request.clone();
    bad["lens"]["k1"] = json!(-1.);
    bad["lens"]["k2"] = json!(0.);
    assert!(dispatch(&mut s, "solve_surveyed_camera", &bad)
        .unwrap_err()
        .contains("Jacobian"));
    assert_eq!(original, std::fs::read(&path).unwrap());
    assert_eq!(before, serde_json::to_vec(&s.project).unwrap());
    assert_eq!(history, s.undo.len());
}
