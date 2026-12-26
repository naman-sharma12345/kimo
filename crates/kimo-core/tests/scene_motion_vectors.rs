//! Exact native surface correspondence: independent elementary pinhole,
//! source clocks and categorical target-visibility fixtures.
use kimo_core::{
    commands::{Session, dispatch},
    effects::Frame,
    keyframe::{Ease, Prop},
    render,
};
use serde_json::{Value, json};
fn call(s: &mut Session, n: &str, a: Value) -> Value {
    dispatch(s, n, &a).unwrap_or_else(|e| panic!("{n}: {e}"))
}
fn setup(objects: Vec<Value>, ssaa: u32) -> (Session, String) {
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
    let c = call(
        &mut s,
        "add_scene3d",
        json!({"track_id":tr,"start":2,"duration":2,"config":{
            "look":"studio","ssaa":ssaa,"shadows":false,"ao":0,"env":0,"dof":0,"objects":objects
        }}),
    )["clip_id"]
        .as_str()
        .unwrap()
        .to_owned();
    (s, c)
}
fn face(id: u16, z: f64, x0: f64, x1: f64, y0: f64, y1: f64) -> Value {
    let scale = (32. + z) / 32.;
    let (l, r, t, b) = (
        (x0 - 32.) * scale,
        (x1 - 32.) * scale,
        (y0 - 32.) * scale,
        (y1 - 32.) * scale,
    );
    json!({"kind":"mesh","object_id":id,"color":[0.7,0.3,0.2],"tris":[[l,t,z,r,t,z,r,b,z],[l,t,z,r,b,z,l,b,z]]})
}
fn raw(s: &mut Session, c: &str, off: f64) -> String {
    call(s,"add_effect",json!({"clip_id":c,"kind":"motion_vector_extract","params":{"frame_offset":off,"display":0}}))["effect_id"].as_str().unwrap().to_owned()
}
fn frame(s: &Session, t: f64) -> Result<Frame, String> {
    render::render_frame_opts(&s.project, t, &render::Cache::new(), true)
}
fn px(f: &Frame, x: usize, y: usize) -> [f32; 4] {
    let n = (y * f.w + x) * 4;
    f.d[n..n + 4].try_into().unwrap()
}
fn near(got: [f32; 4], expected: [f32; 4]) {
    for (a, b) in got.into_iter().zip(expected) {
        assert!((a - b).abs() < 3e-4, "{got:?} != {expected:?}");
    }
}
fn moving_plate() -> Value {
    let mut o = face(1, 0., 5., 50., 12., 56.);
    o["keys"] = json!([{"t":0,"pos":[0,0,0]},{"t":1,"pos":[24,-12,0]}]);
    o
}

#[test]
fn forward_backward_and_frozen_reverse_use_exact_picture_source_clock() {
    // smoothstep(.75)-smoothstep(.5)=.34375.
    for (off, expected) in [(6., [8.25, -4.125, 1., 1.]), (-6., [-8.25, 4.125, 1., 1.])] {
        let (mut s, c) = setup(vec![moving_plate()], 2);
        raw(&mut s, &c, off);
        near(px(&frame(&s, 2.5).unwrap(), 40, 33), expected);
    }
    let (mut s, c) = setup(vec![moving_plate()], 2);
    raw(&mut s, &c, 6.);
    call(
        &mut s,
        "set_time_mode",
        json!({"clip_id":c,"mode":"freeze","at":0.5}),
    );
    near(px(&frame(&s, 3.).unwrap(), 40, 33), [0., 0., 1., 1.]);
    call(
        &mut s,
        "set_time_mode",
        json!({"clip_id":c,"mode":"reverse"}),
    );
    near(px(&frame(&s, 3.5).unwrap(), 40, 33), [-8.25, 4.125, 1., 1.]);
}

#[test]
fn camera_motion_is_perspective_not_translation_of_rgb() {
    let (mut s, c) = setup(vec![face(7, 0., 0., 64., 0., 64.)], 1);
    let mut pan = Prop::new(0.);
    pan.set_key(2.5, 0., Ease::Linear);
    pan.set_key(2.75, 10., Ease::Linear);
    s.project.camera.insert("cam_pan".into(), pan);
    raw(&mut s, &c, 6.);
    // Source screen sample 32.5,32.5 corresponds to world point
    // (0.5,0.5,0). Rotation of the target camera by 10 degrees
    // gives view x=c*.5-s*32, z=s*.5+c*32.
    let (sin, cos) = 10f64.to_radians().sin_cos();
    let z = sin * 0.5 + cos * 32.;
    let target_x = 32. + 32. * (cos * 0.5 - sin * 32.) / z;
    let target_y = 32. + 32. * 0.5 / z;
    near(
        px(&frame(&s, 2.5).unwrap(), 32, 32),
        [(target_x - 32.5) as f32, (target_y - 32.5) as f32, 1., 1.],
    );
}

fn occlusion_scene(holdout: bool) -> (Session, String) {
    let a = face(77, 0., 0., 64., 0., 64.);
    let mut b = face(77, -8., 20., 44., 20., 44.);
    b["holdout"] = json!(holdout);
    b["keys"] = json!([{"t":0.5,"pos":[-40,0,0]},{"t":0.75,"pos":[0,0,0]}]);
    setup(vec![a, b], 2)
}
#[test]
fn target_occlusion_checks_object_identity_not_shared_labels() {
    for holdout in [false, true] {
        let (mut s, c) = occlusion_scene(holdout);
        raw(&mut s, &c, 6.);
        let f = frame(&s, 2.5).unwrap();
        near(px(&f, 32, 32), [0., 0., 0., 1.]); // currently visible, target occluded
        near(px(&f, 52, 32), [0., 0., 1., 1.]); // currently and subsequently visible, stationary
    }
}
#[test]
fn self_occlusion_requires_corresponding_depth_not_just_object_id() {
    let o = json!({"kind":"box","object_id":7,"size":[24,24,20],"keys":[
        {"t":0.5,"rot":[0,0,0]},{"t":0.75,"rot":[0,180,0]}
    ]});
    let (mut s, c) = setup(vec![o], 2);
    raw(&mut s, &c, 6.);
    // The center of the former front face rotates to the rear. The
    // same object is at the target pixel, but the correspondence is hidden.
    near(px(&frame(&s, 2.5).unwrap(), 32, 32), [0., 0., 0., 1.]);
}

#[test]
fn temporal_boundary_and_offscreen_motion_are_explicitly_invalid() {
    let (mut s, c) = setup(vec![face(1, 0., 8., 56., 8., 56.)], 2);
    raw(&mut s, &c, 6.);
    near(px(&frame(&s, 3.9).unwrap(), 32, 32), [0., 0., 0., 1.]); // target beyond clip
    let mut o = face(1, 0., 8., 56., 8., 56.);
    o["keys"] = json!([{"t":0.5,"pos":[0,0,0]},{"t":0.75,"pos":[80,0,0]}]);
    let (mut s, c) = setup(vec![o], 2);
    raw(&mut s, &c, 6.);
    near(px(&frame(&s, 2.5).unwrap(), 32, 32), [0., 0., 0., 1.]);
}

#[test]
fn motion_speed_matte_resolves_coverage_and_never_calls_invalid_static() {
    let mut o = face(1, 0., 8.5, 48., 12., 52.);
    o["keys"] = json!([{"t":0.5,"pos":[0,0,0]},{"t":0.75,"pos":[6,0,0]}]);
    let (mut s, c) = setup(vec![o], 4);
    call(
        &mut s,
        "add_effect",
        json!({"clip_id":c,"kind":"motion_speed_matte","params":{
             "frame_offset":6,"speed":24,"feather":4
        }}),
    );
    let f = frame(&s, 2.5).unwrap();
    // Actual motion 6/.25=24 px/s, feather midpoint=.5.
    // Source silhouette alpha .5 must become .25, not .125.
    assert!((px(&f, 8, 32)[3] - 0.25).abs() < 3e-4);
    assert!((px(&f, 20, 32)[3] - 0.5).abs() < 3e-4);
    let (mut s, c) = occlusion_scene(false);
    call(
        &mut s,
        "add_effect",
        json!({"clip_id":c,"kind":"motion_speed_matte","params":{
            "frame_offset":6,"speed":10,"invert":1
        }}),
    );
    let f = frame(&s, 2.5).unwrap();
    assert_eq!(
        px(&f, 32, 32)[3],
        0.,
        "invalid target cannot masquerade as stationary"
    );
    assert_eq!(px(&f, 52, 32)[3], 1.);
}

#[test]
fn motion_admission_and_unsupported_temporal_clock_are_explicit() {
    let (mut s, c) = setup(vec![face(1, 0., 5., 55., 5., 55.)], 2);
    let before = render::frame_buffers(&s.project);
    let fx = raw(&mut s, &c, 0.);
    assert!(frame(&s, 2.5).err().unwrap().contains("nonzero"));
    call(
        &mut s,
        "set_effect_param",
        json!({"clip_id":c,"effect_id":fx,"param":"frame_offset","value":1}),
    );
    assert!(render::frame_buffers(&s.project) > before);
    s.project.find_clip_mut(&c).unwrap().posterize_fps = 12.;
    assert!(frame(&s, 2.5).err().unwrap().contains("posterized"));
}

#[test]
fn raw_vector_requires_signed_float_domain_and_false_color_is_explicit() {
    let (mut s, c) = setup(vec![moving_plate()], 2);
    let fx = raw(&mut s, &c, 6.);
    call(
        &mut s,
        "set_color_pipeline",
        json!({"settings":{"enabled":false}}),
    );
    assert!(
        frame(&s, 2.5)
            .err()
            .unwrap()
            .contains("managed working-float")
    );
    call(
        &mut s,
        "set_effect_param",
        json!({"clip_id":c,"effect_id":fx,"param":"display","value":1}),
    );
    call(
        &mut s,
        "set_effect_param",
        json!({"clip_id":c,"effect_id":fx,"param":"display_scale","value":16}),
    );
    near(
        px(&frame(&s, 2.5).unwrap(), 40, 33),
        [0.5 + 8.25 / 32., 0.5 - 4.125 / 32., 1., 1.],
    );
}

#[test]
fn motion_consumer_requires_new_schema_even_without_authored_object_ids() {
    let mut o = moving_plate();
    o.as_object_mut().unwrap().remove("object_id");
    let (mut s, c) = setup(vec![o], 2);
    raw(&mut s, &c, 6.);
    let expected = frame(&s, 2.5).unwrap();
    struct Temp(std::path::PathBuf);
    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.0);
        }
    }
    let path = Temp(std::env::temp_dir().join(
        format!("kimo-motion-schema-{}-{}.json",std::process::id(),
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()),
    ));
    call(&mut s, "save_project", json!({"path":path.0}));
    let mut v: Value = serde_json::from_slice(&std::fs::read(&path.0).unwrap()).unwrap();
    assert_eq!(v["kimo"]["schema_version"], 7);
    let mut r = Session::new();
    call(&mut r, "load_project", json!({"path":path.0}));
    assert_eq!(frame(&r, 2.5).unwrap().d, expected.d);
    v["kimo"]["schema_version"] = json!(6);
    std::fs::write(&path.0, serde_json::to_vec(&v).unwrap()).unwrap();
    let e = dispatch(&mut r, "load_project", &json!({"path":path.0})).unwrap_err();
    assert!(e.contains("schema_version 7"), "{e}");
}

#[test]
fn graph_effect_nodes_do_not_pretend_to_own_surface_correspondence() {
    let (mut s, c) = setup(vec![moving_plate()], 2);
    let err=dispatch(&mut s,"add_vfx_graph",&json!({"clip_id":c,"graph":{
        "nodes":[{"id":"m","type":"effect","inputs":{"source":"__frame__"},"params":{"effect_kind":"motion_vector_extract"}}],
        "output":"m"
    }})).unwrap_err();
    assert!(
        err.contains("registered native Scene3D timeline effect"),
        "{err}"
    );
}
