use kimo_core::commands::{dispatch, Session};
use kimo_core::three_d::{CamView, Camera};
use serde_json::{json, Value};
const RATIO: f64 = 1920.0 / 1080.0;

fn call(s: &mut Session, n: &str, v: Value) -> Value {
    dispatch(s, n, &v).unwrap_or_else(|e| panic!("{n}: {e}"))
}
fn scene() -> Session {
    let mut s = Session::new();
    call(
        &mut s,
        "project_set",
        json!({"width":1920,"height":1080,"fps":24}),
    );
    s
}
fn product(a: [f64; 4], b: [f64; 4]) -> [f64; 4] {
    let [w, x, y, z] = a;
    let [r, i, j, k] = b;
    [
        w * r - x * i - y * j - z * k,
        w * i + x * r + y * k - z * j,
        w * j - x * k + y * r + z * i,
        w * k + x * j - y * i + z * r,
    ]
}
fn orientation(pan: f64, tilt: f64, roll: f64) -> [f64; 4] {
    let (ps, pc) = (-pan.to_radians() / 2.0).sin_cos();
    let (ts, tc) = (tilt.to_radians() / 2.0).sin_cos();
    let (rs, rc) = (-roll.to_radians() / 2.0).sin_cos();
    let p = [pc, 0.0, ps, 0.0];
    let t = [tc, ts, 0.0, 0.0];
    let r = [rc, 0.0, 0.0, rs];
    product(product(p, t), r)
}
fn sample(code: f64, pan: f64, tilt: f64, roll: f64, fov: f64) -> Value {
    json!({"timecode":code,"eye":[0.3,-0.2,0.55],"orientation_wxyz":orientation(pan,tilt,roll),
        "vertical_fov_degrees":fov,"aspect_ratio":RATIO})
}
#[test]
fn import_correct_pitch_crossing_gimbal_and_camera_eye_points() {
    let mut s = scene();
    let rows = [
        (1001.0, 17.0, 80.0, 25.0, 50.0),
        (1002.0, 25.0, 90.0, 30.0, 55.0),
        (1003.0, 35.0, 100.0, 40.0, 60.0),
    ];
    let packet = json!({"samples":rows.map(|(t,p,q,r,f)|sample(t,p,q,r,f)),
        "meters_per_unit":1,"meters_per_kimo_pixel":0.001,"time_codes_per_second":24,"timecode_offset":1001});
    let response = call(&mut s, "import_camera_samples", packet);
    assert_eq!(response["samples"], 3);
    for (code, pan, tilt, roll, fov) in rows {
        let t = (code - 1001.0) / 24.0;
        let cam = Camera::from_props(&s.project.camera, t);
        let view = CamView::new(1920, 1080, &cam);
        let eye = [300.0, 200.0, -550.0];
        let reference = Camera {
            pos: [
                eye[0],
                eye[1],
                eye[2] + 540.0 / (fov.to_radians() / 2.0).tan(),
            ],
            pan,
            tilt,
            roll,
            fov,
        };
        let expected_view = CamView::new(1920, 1080, &reference);
        let (_, cy) = tilt.to_radians().sin_cos();
        let dir = [
            pan.to_radians().sin() * cy,
            -tilt.to_radians().sin(),
            pan.to_radians().cos() * cy,
        ];
        for j in 0..3 {
            let p =
                std::array::from_fn(|i| eye[i] + dir[i] * 500.0 + if i == j { 13.0 } else { 0.0 });
            let a = view.project(p).unwrap();
            let b = expected_view.project(p).unwrap();
            assert!(
                (a.0 - b.0).abs() < 1e-7 && (a.1 - b.1).abs() < 1e-7 && (a.2 - b.2).abs() < 1e-7,
                "{code} actual {a:?} expected {b:?}"
            );
        }
    }
    let p = &s.project.camera["cam_tilt"].keys;
    assert!(
        (p[2].v - p[1].v).abs() < 20.0,
        "avoid a branch flip through 90 degrees"
    );
}

#[test]
fn camera_import_is_atomic_and_requires_explicit_replacement() {
    let mut s = scene();
    let req = json!({"samples":[sample(10.0,0.0,0.0,0.0,50.0)],
        "meters_per_unit":0.01,"meters_per_kimo_pixel":0.001,"time_codes_per_second":24,"timecode_offset":10});
    let original = serde_json::to_vec(&s.project).unwrap();
    let mut bad = req.clone();
    bad["samples"][0]["aspect_ratio"] = json!(2.0);
    assert!(dispatch(&mut s, "import_camera_samples", &bad).is_err());
    assert_eq!(original, serde_json::to_vec(&s.project).unwrap());
    call(&mut s, "import_camera_samples", req.clone());
    let imported = serde_json::to_vec(&s.project).unwrap();
    assert!(dispatch(&mut s, "import_camera_samples", &req).is_err());
    bad = req;
    bad["replace"] = json!(true);
    bad["samples"][0]["orientation_wxyz"] = json!([1, 2, 3, 4]);
    assert!(dispatch(&mut s, "import_camera_samples", &bad).is_err());
    assert_eq!(imported, serde_json::to_vec(&s.project).unwrap());
    call(&mut s, "undo", json!({}));
    assert_eq!(original, serde_json::to_vec(&s.project).unwrap());
}
