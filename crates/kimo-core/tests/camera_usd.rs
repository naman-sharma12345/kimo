//! Real command invocation, file publication, and optional OpenUSD round-trip.
use kimo_core::commands::{dispatch, Session};
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

struct Scratch(PathBuf);
impl Scratch {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let p = std::env::temp_dir().join(format!(
            "kimo-usd-proof-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir(&p).unwrap();
        Self(p)
    }
}
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
fn call(s: &mut Session, n: &str, a: Value) -> Value {
    dispatch(s, n, &a).unwrap_or_else(|e| panic!("{n}: {e}"))
}
fn camera() -> Session {
    let mut s = Session::new();
    let fps = 24000.0 / 1001.0;
    call(
        &mut s,
        "project_set",
        json!({"width":1920,"height":1080,"fps":fps}),
    );
    for (property, left, right) in [
        ("cam_x", 10.0, -31.0),
        ("cam_y", 8.0, -3.0),
        ("cam_z", 7.0, 205.0),
        ("cam_pan", 11.0, 33.0),
        ("cam_tilt", 23.0, -16.0),
        ("cam_roll", -37.0, 20.0),
        ("cam_fov", 48.0, 70.0),
    ] {
        for (frame, v) in [(0.0, left), (2.0, right)] {
            call(
                &mut s,
                "set_camera_keyframe",
                json!({"property":property,"time":frame/fps,"value":v}),
            );
        }
    }
    s
}
fn request(path: &std::path::Path) -> Value {
    json!({"path":path,"meters_per_kimo_pixel":0.001,"meters_per_unit":1.0,
        "start_frame":0,"end_frame":2,"samples_per_frame":4,"frame_offset":1001,"film_height_mm":24})
}
#[test]
fn exports_camera_samples_without_mutating_or_clobbering() {
    let dir = Scratch::new();
    let path = dir.0.join("shot.usda");
    let mut s = camera();
    let before = serde_json::to_vec(&s.project).unwrap();
    let n = s.undo.len();
    let r = call(&mut s, "export_camera_usda", request(&path));
    assert_eq!(r["samples"], 9);
    assert_eq!(r["startTimeCode"], 1001);
    assert_eq!(r["endTimeCode"], 1003);
    assert!((r["timeCodesPerSecond"].as_f64().unwrap() - 24000.0 / 1001.0).abs() < 1e-12);
    let file = std::fs::read_to_string(&path).unwrap();
    assert!(file.starts_with("#usda 1.0"));
    assert!(file.contains("quatd xformOp:orient.timeSamples"));
    assert!(file.contains("1001.25:"));
    assert!(file.contains("rel camera = </Camera>"));
    assert!(dispatch(&mut s, "export_camera_usda", &request(&path)).is_err());
    assert_eq!(std::fs::read_to_string(&path).unwrap(), file);
    let invalid = dir.0.join("invalid.usda");
    let mut req = request(&invalid);
    req["meters_per_kimo_pixel"] = json!(0);
    assert!(dispatch(&mut s, "export_camera_usda", &req).is_err());
    req["meters_per_kimo_pixel"] = json!(0.001);
    req["end_frame"] = json!(100_000);
    assert!(dispatch(&mut s, "export_camera_usda", &req).is_err());
    assert!(!invalid.exists());
    assert_eq!(
        std::fs::read_dir(&dir.0).unwrap().count(),
        1,
        "must clean temporary output"
    );
    assert_eq!(before, serde_json::to_vec(&s.project).unwrap());
    assert_eq!(n, s.undo.len());

    // Run the external SDK via an explicit opt-in, with no production
    // dependency and no false claim if the SDK isn't installed.
    if let Ok(python) = std::env::var("KIMO_OPENUSD_PYTHON") {
        let points = [[100.0, 40.0, 130.0], [0.0, 0.0, 75.0], [-80.0, 18.0, 200.0]];
        let mut samples = Vec::new();
        for i in 0..9 {
            let frame = f64::from(i) / 4.0;
            let camera =
                kimo_core::three_d::Camera::from_props(&s.project.camera, frame / s.project.fps);
            let view = kimo_core::three_d::CamView::new(1920, 1080, &camera);
            let pix: Vec<_> = points.iter().map(|p| view.project(*p)).collect();
            samples.push(
                json!({"frame":frame+1001.0,"eye":view.eye(),"projection":pix,"points":points}),
            );
        }
        let expected = dir.0.join("expected.json");
        std::fs::write(&expected, serde_json::to_vec(&samples).unwrap()).unwrap();
        let verify = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/support/camera_usd_verify.py");
        let st = std::process::Command::new(python)
            .args([verify.as_os_str(), path.as_os_str(), expected.as_os_str()])
            .status()
            .expect("run requested OpenUSD SDK verification");
        assert!(
            st.success(),
            "OpenUSD verified projection round-trip failed"
        );
        // Take the actual stage through the optional Pixar bridge and import
        // the resulting frame-sampled camera into a fresh Kimo project.
        let bridge = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../tools/camera_usd_to_samples.py");
        let python = std::env::var("KIMO_OPENUSD_PYTHON").unwrap();
        let output = std::process::Command::new(&python)
            .arg(bridge)
            .arg(&path)
            .args([
                "/Camera",
                "--meters-per-kimo-pixel",
                "0.001",
                "--samples-per-timecode",
                "4",
            ])
            .output()
            .expect("run OpenUSD bridge");
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let packet: Value = serde_json::from_slice(&output.stdout).unwrap();
        let mut reloaded = Session::new();
        call(
            &mut reloaded,
            "project_set",
            json!({"width":1920,"height":1080,"fps":s.project.fps}),
        );
        let result = call(&mut reloaded, "import_camera_samples", packet);
        assert_eq!(result["samples"], 9);
        let mut max_error = 0.0f64;
        for i in 0..9 {
            let t = f64::from(i) / 4.0 / s.project.fps;
            let a = kimo_core::three_d::Camera::from_props(&s.project.camera, t);
            let b = kimo_core::three_d::Camera::from_props(&reloaded.project.camera, t);
            let av = kimo_core::three_d::CamView::new(1920, 1080, &a);
            let bv = kimo_core::three_d::CamView::new(1920, 1080, &b);
            for pt in points {
                let (ax, ay, az) = av.project(pt).unwrap();
                let (bx, by, bz) = bv.project(pt).unwrap();
                max_error = max_error.max((ax - bx).abs()).max((ay - by).abs());
                assert!((az - bz).abs() < 1e-6);
            }
        }
        eprintln!("OpenUSD reimport max projection error {max_error}");
        assert!(max_error < 0.0002);
    } else {
        eprintln!("OpenUSD SDK verification not requested; set KIMO_OPENUSD_PYTHON (SDK must be installed).");
    }
}
