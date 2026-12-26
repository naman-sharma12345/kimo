use kimo_core::commands::{dispatch, Session};
use kimo_core::render::{render_frame, Cache};
use serde_json::{json, Value};

fn call(s: &mut Session, name: &str, args: Value) -> Value {
    dispatch(s, name, &args).unwrap_or_else(|e| panic!("{name}: {e}"))
}
fn scene() -> (Session, String) {
    let mut s = Session::new();
    call(
        &mut s,
        "project_set",
        json!({"width":160,"height":90,"fps":25}),
    );
    let track = call(&mut s, "add_track", json!({}))["track_id"].clone();
    let clip=call(&mut s,"add_shape",json!({"track_id":track,"shape":"rect","width":20,"height":20,"fill":[1,1,1,1],"start":0,"duration":6}))["clip_id"].as_str().unwrap().to_string();
    (s, clip)
}
fn points() -> Value {
    json!([{"t":0,"x":-24,"y":5,"z":0},{"t":0.4,"x":-12,"y":22,"z":50},{"t":3,"x":42,"y":-3,"z":90},{"t":4,"x":65,"y":-8,"z":90}])
}
fn pose(s: &mut Session, id: &str, t: f64, f: &str) -> f64 {
    call(
        s,
        "sample_property",
        json!({"clip_id":id,"property":f,"times":[t],"space":"clip"}),
    )["values"][0]
        .as_f64()
        .unwrap()
}

#[test]
fn sparse_rail_hits_authored_knots_without_axis_overshoot_and_has_continuous_velocity() {
    let (mut s, id) = scene();
    let r = call(
        &mut s,
        "set_motion_rail_3d",
        json!({"clip_id":id,"waypoints":points(),"stop_ends":true}),
    );
    assert_eq!(r["waypoints"], 4);
    let fields = ["x", "y", "pos_z"];
    let coords = [
        [-24.0, 5.0, 0.0],
        [-12.0, 22.0, 50.0],
        [42.0, -3.0, 90.0],
        [65.0, -8.0, 90.0],
    ];
    let ts = [0.0, 0.4, 3.0, 4.0];
    for (axis, f) in fields.iter().enumerate() {
        let p = &s.project.find_clip(&id).unwrap().props[*f];
        assert_eq!(p.keys.len(), 4);
        for i in 0..4 {
            assert_eq!(p.at(ts[i]), coords[i][axis]);
        }
        for i in 0..3 {
            let (a, b) = (coords[i][axis], coords[i + 1][axis]);
            for j in 1..100 {
                let x = p.at(ts[i] + (ts[i + 1] - ts[i]) * j as f64 / 100.0);
                assert!(
                    x >= a.min(b) - 1e-9 && x <= a.max(b) + 1e-9,
                    "{f}: {a}, {x}, {b}"
                );
            }
        }
        assert_eq!(p.keys[0].out.unwrap().dv, 0.0);
        assert_eq!(p.keys[3].inn.unwrap().dv, 0.0);
        for i in 1..3 {
            let a = p.keys[i].inn.unwrap();
            let b = p.keys[i].out.unwrap();
            assert!(
                (a.dv / a.dt - b.dv / b.dt).abs() < 1e-9,
                "C1 handles ({f} {i})"
            );
            let h = 1e-5;
            let v = p.at(ts[i]);
            let left = (v - p.at(ts[i] - h)) / h;
            let right = (p.at(ts[i] + h) - v) / h;
            assert!(
                (left - right).abs() < 0.03,
                "rendered {f} slope: {left} vs {right}"
            );
        }
    }
    assert_eq!(pose(&mut s, &id, 0.4, "pos_z"), 50.0);
    // Serialize and reload through the actual project format; no rail-only
    // serializer and no hidden runtime cache must be required.
    let packed = serde_json::to_vec(&s.project).unwrap();
    let restored: kimo_core::model::Project = serde_json::from_slice(&packed).unwrap();
    let p = &restored.find_clip(&id).unwrap().props["y"];
    assert_eq!(
        p.at(1.2),
        s.project.find_clip(&id).unwrap().props["y"].at(1.2)
    );
}

#[test]
fn linear_rail_changes_real_projected_pixels_and_camera_moves_them_back() {
    let (mut s, id) = scene();
    let path = json!([{"t":0,"x":0,"y":0,"z":0},{"t":2,"x":40,"y":0,"z":60}]);
    call(
        &mut s,
        "set_motion_rail_3d",
        json!({"clip_id":id,"interpolation":"linear","waypoints":path}),
    );
    assert_eq!(pose(&mut s, &id, 1.0, "x"), 20.0);
    assert_eq!(pose(&mut s, &id, 1.0, "pos_z"), 30.0);
    let bbox = |s: &Session, t: f64| {
        let f = render_frame(&s.project, t, &Cache::new()).unwrap();
        let mut x0 = 160;
        let mut x1 = 0;
        for y in 0..90 {
            for x in 0..160 {
                if f.d[(y * 160 + x) * 4] > 0.5 {
                    x0 = x0.min(x);
                    x1 = x1.max(x);
                }
            }
        }
        assert!(x0 <= x1, "expected visible white plane");
        ((x0 + x1) as f64 / 2.0, (x1 - x0 + 1) as f64)
    };
    let (x0, w0) = bbox(&s, 0.0);
    let (x1, w1) = bbox(&s, 2.0);
    assert!(
        x1 > x0 + 10.0 && w1 < w0,
        "moving right and away: {x0},{w0} -> {x1},{w1}"
    );
    call(
        &mut s,
        "set_motion_rail_3d",
        json!({"camera":true,"interpolation":"linear","waypoints":path}),
    );
    let (x2, w2) = bbox(&s, 2.0);
    assert!(
        (x2 - x0).abs() <= 1.5 && (w2 - w0).abs() <= 2.0,
        "camera translation should cancel layer translation: {x2}, {w2} vs {x0}, {w0}"
    );
    call(&mut s, "undo", json!({}));
    assert_eq!(bbox(&s, 2.0), (x1, w1));
}

#[test]
fn position_replacement_is_explicit_and_bad_inputs_are_atomic() {
    let (mut s, id) = scene();
    let a = json!({"clip_id":id,"waypoints":points()});
    call(&mut s, "set_motion_rail_3d", a.clone());
    let before = serde_json::to_value(&s.project).unwrap();
    assert!(dispatch(&mut s, "set_motion_rail_3d", &a)
        .unwrap_err()
        .contains("replace:true"));
    let mut bad = a.clone();
    bad["replace"] = json!(true);
    bad["waypoints"][1]["t"] = json!(0);
    assert!(dispatch(&mut s, "set_motion_rail_3d", &bad).is_err());
    let mut both = a.clone();
    both["camera"] = json!(true);
    assert!(dispatch(&mut s, "set_motion_rail_3d", &both).is_err());
    assert_eq!(before, serde_json::to_value(&s.project).unwrap());
    let mut overwrite = a;
    overwrite["replace"] = json!(true);
    overwrite["waypoints"][1]["y"] = json!(11);
    call(&mut s, "set_motion_rail_3d", overwrite);
    assert_eq!(pose(&mut s, &id, 0.4, "y"), 11.0);
    call(&mut s, "undo", json!({}));
    assert_eq!(before, serde_json::to_value(&s.project).unwrap());
}
