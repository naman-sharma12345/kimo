use kimo_core::commands::{dispatch, Session};
use kimo_core::render::{render_frame, Cache};
use serde_json::{json, Value};

fn call(s: &mut Session, n: &str, a: Value) -> Value {
    dispatch(s, n, &a).unwrap_or_else(|e| panic!("{n}: {e}"))
}
fn scene() -> (Session, String) {
    let mut s = Session::new();
    call(
        &mut s,
        "project_set",
        json!({"width":160,"height":90,"fps":25}),
    );
    let track = call(&mut s, "add_track", json!({}))["track_id"].clone();
    let clip=call(&mut s,"add_shape",json!({"track_id":track,"shape":"rect","width":20,"height":20,"fill":[1,1,1,1],"start":0,"duration":4}))["clip_id"].as_str().unwrap().to_string();
    call(&mut s, "set_camera", json!({"cam_x":30}));
    (s, clip)
}
fn center(s: &Session, t: f64) -> f64 {
    let f = render_frame(&s.project, t, &Cache::new()).unwrap();
    let (a, b) =
        f.d.chunks_exact(4)
            .enumerate()
            .fold((0.0, 0.0), |(sum, weight), (i, p)| {
                let v = f64::from(p[0]);
                (sum + v * ((i % f.w) as f64 + 0.5), weight + v)
            });
    assert!(b > 0.0);
    a / b
}

#[test]
fn forced_3d_removes_the_camera_pop_at_depth_zero() {
    let (mut s, id) = scene();
    call(
        &mut s,
        "set_keyframes",
        json!({"clip_id":id,"property":"pos_z","keys":[{"t":0,"v":-30},{"t":2,"v":30}]}),
    );
    let (before, at, after) = (center(&s, 0.999), center(&s, 1.0), center(&s, 1.001));
    // Legacy behavior demonstrably jumps to centre because the perspective
    // plane ceases to exist at this exact key sample.
    assert!((at - 80.0).abs() < 0.1 && (before - at).abs() > 20.0 && (after - at).abs() > 20.0);
    call(
        &mut s,
        "set_layer_dimension",
        json!({"clip_id":id,"mode":"3d"}),
    );
    let (before, at, after) = (center(&s, 0.999), center(&s, 1.0), center(&s, 1.001));
    assert!(
        (at - 50.0).abs() < 0.1 && (before - at).abs() < 0.1 && (after - at).abs() < 0.1,
        "camera motion should be continuous: {before}, {at}, {after}"
    );
    let json = serde_json::to_vec(&s.project).unwrap();
    s.project = serde_json::from_slice(&json).unwrap();
    assert!(
        (center(&s, 1.0) - 50.0).abs() < 0.1,
        "3D state survives reload"
    );
    call(
        &mut s,
        "set_layer_dimension",
        json!({"clip_id":id,"mode":"2d"}),
    );
    assert!((center(&s, 0.999) - 80.0).abs() < 0.1);
    assert!((center(&s, 1.001) - 80.0).abs() < 0.1);
    assert_eq!(
        s.project.find_clip(&id).unwrap().props["pos_z"].keys.len(),
        2,
        "3D editing data is not erased"
    );
    call(
        &mut s,
        "set_layer_dimension",
        json!({"clip_id":id,"mode":"auto"}),
    );
    assert!((center(&s, 1.0) - 80.0).abs() < 0.1);
    call(&mut s, "undo", json!({}));
    assert!((center(&s, 0.999) - 80.0).abs() < 0.1);
}
#[test]
fn explicit_3d_receives_camera_even_with_no_tilt_or_depth_props() {
    let (mut s, id) = scene();
    assert!((center(&s, 1.0) - 80.0).abs() < 0.1);
    call(
        &mut s,
        "set_layer_dimension",
        json!({"clip_id":id,"mode":"3d"}),
    );
    assert!((center(&s, 1.0) - 50.0).abs() < 0.1);
    let before = serde_json::to_value(&s.project).unwrap();
    assert!(dispatch(
        &mut s,
        "set_layer_dimension",
        &json!({"clip_id":id,"mode":"4d"})
    )
    .is_err());
    assert_eq!(before, serde_json::to_value(&s.project).unwrap());
}

#[test]
fn zero_depth_rail_enables_real_3d_camera_projection() {
    let (mut s, id) = scene();
    call(
        &mut s,
        "set_motion_rail_3d",
        json!({"clip_id":id,"interpolation":"linear","waypoints":[
            {"t":0,"x":0,"y":0,"z":0},{"t":2,"x":20,"y":0,"z":0}
        ]}),
    );
    assert!((center(&s, 1.0) - 60.0).abs() < 0.1);
}
