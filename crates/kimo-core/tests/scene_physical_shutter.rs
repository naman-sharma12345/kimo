//! Independent two-instant visibility/exposure fixtures. Full source→managed
//! host→compositor path, not a synthetic motion-smear oracle.
use kimo_core::{
    commands::{dispatch, Session},
    effects::Frame,
    keyframe::{Ease, Prop},
    render,
};
use serde_json::{json, Value};
use std::sync::atomic::{AtomicU64, Ordering};
fn call(s: &mut Session, n: &str, v: Value) -> Value {
    dispatch(s, n, &v).unwrap_or_else(|e| panic!("{n}: {e}"))
}
fn frame(s: &Session, t: f64) -> Frame {
    render::render_frame_opts(&s.project, t, &render::Cache::new(), true).unwrap()
}
fn pixel(f: &Frame, x: usize, y: usize) -> [f32; 4] {
    let off = (y * f.w + x) * 4;
    f.d[off..off + 4].try_into().unwrap()
}
fn near(g: [f32; 4], want: [f32; 4]) {
    for (a, b) in g.into_iter().zip(want) {
        assert!((a - b).abs() < 2e-4, "{g:?} != {want:?}")
    }
}
fn setup() -> (Session, Value) {
    let mut s = Session::new();
    call(
        &mut s,
        "project_set",
        json!({"width":64,"height":64,"fps":24,"render_quality":"current"}),
    );
    call(
        &mut s,
        "set_color_pipeline",
        json!({"settings":{"enabled":true,"working_gamut":0}}),
    );
    s.project.camera.insert("cam_fov".into(), Prop::new(90.));
    let tr = call(&mut s, "add_track", json!({}))["track_id"].clone();
    (s, tr)
}
/// An emissive rectangle exactly in independent screen space when camera is
/// centered, at the declared world z. Emissive sRGB unit primary is linear 1.
fn plate(z: f64, l: f64, r: f64, t: f64, b: f64, em: [f64; 3]) -> Value {
    let k = (32. + z) / 32.;
    let (l, r, t, b) = ((l - 32.) * k, (r - 32.) * k, (t - 32.) * k, (b - 32.) * k);
    json!({"kind":"mesh","color":[0,0,0],"emissive":em,
        "tris":[[l,t,z,r,t,z,r,b,z],[l,t,z,r,b,z,l,b,z]]})
}
fn cfg(sh: Value, objects: Vec<Value>) -> Value {
    json!({"look":"studio","tonemap":"none","ao":0,"dof":0,"shadows":false,"env":0,"ambient":[0,0,0],"lights":[],
        "exposure":2,"ssaa":2,"shutter_deg":360,"blur_samples":2,"physical_shutter":sh,"objects":objects})
}
fn add(s: &mut Session, tr: &Value, cfg: Value) -> Value {
    call(
        s,
        "add_scene3d",
        json!({"track_id":tr,"start":2,"duration":2,"config":cfg}),
    )["clip_id"]
        .clone()
}
fn exposure_pair(holdout: bool) -> Vec<Value> {
    let bg = plate(0., 0., 64., 0., 64., [1., 0., 0.]);
    let mut front = plate(-8., 18., 46., 18., 46., [0., 0., 1.]);
    // At shutter midpoint #1 front occupies the center. At #2 it fully
    // disoccludes the backdrop. No source pixel at #1 contains red there.
    front["keys"] = json!([{"t":0.5+0.25/24.,"pos":[0,0,0]},{"t":0.5+0.75/24.,"pos":[50,0,0]}]);
    front["holdout"] = json!(holdout);
    vec![bg, front]
}
#[test]
fn radiance_reveals_hidden_geometry_before_tone_mapping() {
    let (mut s, tr) = setup();
    add(
        &mut s,
        &tr,
        cfg(
            json!({"phase_degrees":0,"output":"radiance"}),
            exposure_pair(false),
        ),
    );
    let f = frame(&s, 2.5);
    near(pixel(&f, 32, 32), [2., 0., 2., 1.]);
    near(pixel(&f, 10, 32), [4., 0., 0., 1.]);
    // Explicitly exceeds nominal SDR white: a working-linear HDR source.
    // The old per-sample scene tone mapping clipped each primary to 1.
}
#[test]
fn occluding_holdout_has_temporal_associated_coverage_and_no_hidden_rgb() {
    let (mut s, tr) = setup();
    add(
        &mut s,
        &tr,
        cfg(
            json!({"phase_degrees":0,"output":"radiance"}),
            exposure_pair(true),
        ),
    );
    let f = frame(&s, 2.5);
    near(pixel(&f, 32, 32), [2., 0., 0., 0.5]); // straight red radiance 4, area-time coverage 1/2
    near(pixel(&f, 10, 32), [4., 0., 0., 1.]);
}
#[test]
fn display_shutter_defers_highlight_rolloff_and_avoids_srgb_average() {
    let (mut s, tr) = setup();
    add(
        &mut s,
        &tr,
        cfg(
            json!({"phase_degrees":0,"output":"display"}),
            exposure_pair(false),
        ),
    );
    let f = frame(&s, 2.5);
    // 'none' display clips only after integration: [2,0,2]→[1,0,1].
    // Averaging already-clipped samples could only yield [.5,0,.5] in
    // encoded space (or ~.214 after input transfer decoding).
    near(pixel(&f, 32, 32), [1., 0., 1., 1.]);
}
#[test]
fn boundary_samples_outside_clip_keep_zero_exposure_coverage() {
    let (mut s, tr) = setup();
    add(
        &mut s,
        &tr,
        cfg(
            json!({"output":"radiance"}),
            vec![plate(0., 0., 64., 0., 64., [1., 0., 0.])],
        ),
    );
    // Centered 360° shutter: half of the quadrature lies before clip start.
    let f = frame(&s, 2.);
    near(pixel(&f, 32, 32), [2., 0., 0., 0.5]);
    assert_eq!(frame(&s, 2.).d, f.d, "identical run is deterministic");
}
#[test]
fn custom_narrow_peak_and_gaussian_weight_affect_actual_render() {
    for (curve, rgb) in [
        (
            json!({"phase_degrees":0,"output":"radiance","curve":"custom","points":[[0,0],[0.04,0],[0.05,1],[0.06,0],[1,0]]}),
            [0., 0., 4., 1.],
        ),
        (
            json!({"phase_degrees":0,"output":"radiance","curve":"gaussian"}),
            [2., 0., 2., 1.],
        ),
    ] {
        let (mut s, tr) = setup();
        add(&mut s, &tr, cfg(curve, exposure_pair(false)));
        near(pixel(&frame(&s, 2.5), 32, 32), rgb);
    }
}
#[test]
fn freeze_stops_native_geometry_but_camera_keeps_its_composition_clock() {
    let (mut s, tr) = setup();
    let mut o = plate(0., 24., 40., 24., 40., [1., 0., 0.]);
    o["keys"] = json!([{"t":0.,"pos":[0,0,0]},{"t":2.,"pos":[200,0,0]}]);
    let c = add(
        &mut s,
        &tr,
        cfg(json!({"phase_degrees":0,"output":"radiance"}), vec![o]),
    );
    call(
        &mut s,
        "set_time_mode",
        json!({"clip_id":c,"mode":"freeze","at":0}),
    );
    let mut cam = Prop::new(0.);
    cam.set_key(2.5 + 0.25 / 24., 0., Ease::Linear);
    cam.set_key(2.5 + 0.75 / 24., 32., Ease::Linear);
    s.project.camera.insert("cam_x".into(), cam);
    let f = frame(&s, 2.5);
    near(pixel(&f, 32, 32), [2., 0., 0., 0.5]);
    near(pixel(&f, 4, 32), [2., 0., 0., 0.5]);
    near(pixel(&f, 16, 32), [0., 0., 0., 0.]);
}
#[test]
fn reverse_retimes_each_tap_not_just_the_exposure_center() {
    let (mut s, tr) = setup();
    let mut o = plate(0., 24., 40., 24., 40., [1., 0., 0.]);
    // Timeline local .5 + shutter offsets. Reverse source values
    // 1.5-off; first tap centered, second moved right. Old clock rendered
    // 1.5+off, both poses centered on the same (wrong) side of the key.
    o["keys"] = json!([{"t":1.5-0.75/24.,"pos":[32,0,0]},{"t":1.5-0.25/24.,"pos":[0,0,0]}]);
    let c = add(
        &mut s,
        &tr,
        cfg(json!({"phase_degrees":0,"output":"radiance"}), vec![o]),
    );
    call(
        &mut s,
        "set_time_mode",
        json!({"clip_id":c,"mode":"reverse"}),
    );
    let f = frame(&s, 2.5);
    near(pixel(&f, 32, 32), [2., 0., 0., 0.5]);
    near(pixel(&f, 60, 32), [2., 0., 0., 0.5]);
}
#[test]
fn physical_config_rejects_unimplemented_overlap_and_ambiguous_exposure() {
    let (mut s, tr) = setup();
    for sh in [
        json!({"curve":"invalid"}),
        json!({"phase_degrees":800}),
        json!({"curve":"custom","points":[[0,1],[0,2],[1,0]]}),
        json!({"curve":"custom","points":[[0,0],[1,0]]}),
        json!({"curve":"box","points":[[0,1],[1,1]]}),
        json!({"typo":true}),
    ] {
        assert!(dispatch(
            &mut s,
            "add_scene3d",
            &json!({"track_id":tr,"start":2,"duration":2,"config":cfg(sh,exposure_pair(false))})
        )
        .is_err());
    }
    let mut c = cfg(json!({"output":"radiance"}), exposure_pair(false));
    c["objects"][0]["opacity"] = json!(0.5);
    assert!(dispatch(
        &mut s,
        "add_scene3d",
        &json!({"track_id":tr,"start":2,"duration":2,"config":c})
    )
    .is_err());
    let mut c = cfg(json!({"output":"radiance"}), exposure_pair(false));
    c["dof"] = json!(1);
    assert!(dispatch(
        &mut s,
        "add_scene3d",
        &json!({"track_id":tr,"start":2,"duration":2,"config":c})
    )
    .is_err());
    assert!(s.project.tracks[0].clips.is_empty());
    let c = add(
        &mut s,
        &tr,
        cfg(json!({"output":"radiance"}), exposure_pair(false)),
    );
    let error = dispatch(
        &mut s,
        "add_effect",
        &json!({"clip_id":c,"kind":"3d_channel_extract","params":{"channel":0}}),
    )
    .unwrap_err();
    assert!(error.contains("single-time native auxiliary channels cannot label physical shutter-integrated geometry"),"{error}");
    assert!(
        s.project
            .find_clip(c.as_str().unwrap())
            .unwrap()
            .effects
            .is_empty(),
        "rejected auxiliary consumer must roll back"
    );
    assert!(
        dispatch(
            &mut s,
            "set_color_pipeline",
            &json!({"settings":{"enabled":false}})
        )
        .is_err(),
        "radiance must never fall into display-only compositing"
    );
}
#[test]
fn physical_shutter_requires_new_schema_and_round_trips() {
    static N: AtomicU64 = AtomicU64::new(0);
    struct Cleanup(std::path::PathBuf);
    impl Drop for Cleanup {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.0);
        }
    }
    let p = Cleanup(std::env::temp_dir().join(format!(
        "kimo-physical-shutter-{}-{}.json",
        std::process::id(),
        N.fetch_add(1, Ordering::Relaxed)
    )));
    let (mut s, tr) = setup();
    add(
        &mut s,
        &tr,
        cfg(
            json!({"phase_degrees":0,"output":"radiance"}),
            exposure_pair(false),
        ),
    );
    call(&mut s, "save_project", json!({"path":p.0}));
    let mut v: Value = serde_json::from_slice(&std::fs::read(&p.0).unwrap()).unwrap();
    assert_eq!(v["kimo"]["schema_version"], 7);
    let mut t = Session::new();
    call(&mut t, "load_project", json!({"path":p.0}));
    near(pixel(&frame(&t, 2.5), 32, 32), [2., 0., 2., 1.]);
    v["kimo"]["schema_version"] = json!(6);
    std::fs::write(&p.0, serde_json::to_vec(&v).unwrap()).unwrap();
    assert!(dispatch(&mut t, "load_project", &json!({"path":p.0}))
        .unwrap_err()
        .contains("requiring schema_version 7"));
}
