use kimo_core::commands::{dispatch, Session};
use serde_json::{json, Value};

fn call(s: &mut Session, name: &str, args: Value) -> Value {
    dispatch(s, name, &args).unwrap_or_else(|err| panic!("{name}: {err}"))
}

fn scene() -> (Session, String) {
    let mut s = Session::new();
    let t = call(&mut s, "add_track", json!({}))["track_id"].clone();
    let id = call(
        &mut s,
        "add_clip",
        json!({"source_type":"solid","track_id":t,"start":0,"duration":10}),
    )["clip_id"]
        .as_str()
        .unwrap()
        .to_owned();
    (s, id)
}

#[test]
fn irregular_spacing_preserves_extrema_and_matches_incoming_outgoing_derivatives() {
    let (mut s, id) = scene();
    let points = [
        (0., 1.),
        (0.125, 6.),
        (1.25, 7.),
        (2.5, 7.),
        (4., -20.),
        (4.1, -30.),
        (6., 0.),
    ];
    for (time, value) in points {
        call(
            &mut s,
            "set_keyframe",
            json!({"clip_id":id,"property":"x","time":time,"value":value,"ease":"out_back"}),
        );
    }
    let before = serde_json::to_value(&s.project).unwrap();
    let args = json!({"clip_id":id,"property":"x"});
    let report = call(&mut s, "smooth_keyframes", args.clone());
    assert_eq!(report["smoothed_segments"], 6);
    let prop = &s.project.find_clip(&id).unwrap().props["x"];
    for (t, v) in points {
        assert_eq!(prop.at(t), v);
    }
    for pair in points.windows(2) {
        let ((t, a), (end, b)) = (pair[0], pair[1]);
        for i in 1..1000 {
            let v = prop.at(t + (end - t) * i as f64 / 1000.);
            assert!(
                v >= a.min(b) - 1e-9 && v <= a.max(b) + 1e-9,
                "overshoot {v}"
            );
        }
    }
    for i in 1..points.len() - 1 {
        let a = prop.keys[i].inn.unwrap();
        let b = prop.keys[i].out.unwrap();
        assert!((a.dv / a.dt - b.dv / b.dt).abs() < 1e-9);
        if [2, 3, 5].contains(&i) {
            assert_eq!(a.dv, 0.);
        } else {
            assert!(a.dv.abs() > 1e-3);
        }
    }
    let after = serde_json::to_value(&s.project).unwrap();
    call(&mut s, "undo", json!({}));
    assert_eq!(serde_json::to_value(&s.project).unwrap(), before);
    call(&mut s, "redo", json!({}));
    assert_eq!(serde_json::to_value(&s.project).unwrap(), after);
    let graph = call(&mut s, "key_graph", args);
    assert_eq!(graph["keys"][2]["out"]["speed"], 0.);
}

#[test]
fn effect_holds_are_hard_boundaries_and_tension_scales_velocity() {
    let (mut s, id) = scene();
    let fx = call(&mut s, "add_effect", json!({"clip_id":id,"kind":"blur"}))["effect_id"].clone();
    for i in 0..5 {
        let ease = if i == 1 { "hold" } else { "linear" };
        call(
            &mut s,
            "set_keyframe",
            json!({"clip_id":id,"effect_id":fx,"property":"radius","time":i,"value":i*10,"ease":ease}),
        );
    }
    let args = json!({"clip_id":id,"effect_id":fx,"property":"radius","endpoints":"linear","tension":0.25});
    let report = call(&mut s, "smooth_keyframes", args);
    assert_eq!(report["holds"], 1);
    let prop = &s.project.find_clip(&id).unwrap().effects[0].params["radius"];
    assert_eq!(prop.at(1.99), 10.);
    assert_eq!(prop.at(2.), 20.);
    assert_eq!(prop.keys[1].inn.unwrap().dv, 0.);
    assert_eq!(prop.keys[2].out.unwrap().dv, 0.);
    for i in [0, 3] {
        let h = prop.keys[i].out.unwrap();
        assert!((h.dv / h.dt - 7.5).abs() < 1e-9);
    }
}

#[test]
fn invalid_controls_leave_project_and_history_intact() {
    let (mut s, id) = scene();
    for time in [0, 1] {
        call(
            &mut s,
            "set_keyframe",
            json!({"clip_id":id,"property":"x","time":time,"value":time*10}),
        );
    }
    let before = serde_json::to_value(&s.project).unwrap();
    let depth = s.undo.len();
    for mut args in [
        json!({"tension":1.1}),
        json!({"endpoints":"bad"}),
        json!({"effect_id":1}),
        json!({"tension":false}),
    ] {
        args["clip_id"] = json!(id);
        args["property"] = json!("x");
        assert!(dispatch(&mut s, "smooth_keyframes", &args).is_err());
        assert_eq!(serde_json::to_value(&s.project).unwrap(), before);
        assert_eq!(s.undo.len(), depth);
    }
}
