//! Exercise the public command dispatcher and production renderer. No codecs,
//! UI, external footage or timing-sensitive benchmark assertions are required.
use kimo_core::{
    commands::{dispatch, Session},
    render,
};
use serde_json::{json, Value};
use std::sync::Arc;

fn run(s: &mut Session, name: &str, args: Value) -> Value {
    dispatch(s, name, &args).unwrap_or_else(|e| panic!("{name}: {e}"))
}

fn scene() -> (Session, Value, String, String) {
    let mut s = Session::new();
    run(
        &mut s,
        "project_set",
        json!({"width":40,"height":32,"fps":24}),
    );
    let track = run(&mut s, "add_track", json!({}))["track_id"].clone();
    // The later-listed solid covers the earlier one from t=2 onward.
    let a = solid(&mut s, &track, 0., 4., "#ff0000");
    let b = solid(&mut s, &track, 2., 2., "#0000ff");
    (s, track, a, b)
}

fn solid(s: &mut Session, track: &Value, at: f64, duration: f64, color: &str) -> String {
    run(s,"add_clip",json!({"track_id":track,"source_type":"solid","start":at,"duration":duration,"color":color}))["clip_id"].as_str().unwrap().to_owned()
}

fn draw(s: &Session, t: f64) -> Vec<f32> {
    render::render_frame(&s.project, t, &s.cache).unwrap().d
}

#[test]
fn rejected_edits_leave_project_ids_and_redo_intact() {
    let (mut s, track, id, _) = scene();
    run(&mut s, "add_marker", json!({"time":0.5}));
    run(&mut s, "undo", json!({}));
    let snap = serde_json::to_vec(&s.project).unwrap();
    let history = (
        s.undo.len(),
        s.redo.len(),
        s.undo_labels.clone(),
        s.redo_labels.clone(),
    );
    let original = s.project.tracks[0].clips[0].clone();
    for (name, args) in [
        // duplicate_clip allocates an ID before looking up its destination.
        (
            "duplicate_clip",
            json!({"clip_id":id,"start":1,"track_id":"missing-track"}),
        ),
        // add_null creates a real clip via nested dispatch before validating x.
        ("add_null", json!({"track_id":track,"x":"not a number"})),
    ] {
        assert!(dispatch(&mut s, name, &args).is_err());
        assert_eq!(
            serde_json::to_vec(&s.project).unwrap(),
            snap,
            "{name} leaked edits"
        );
        assert!(Arc::ptr_eq(&s.project.tracks[0].clips[0], &original));
        assert_eq!(
            (
                s.undo.len(),
                s.redo.len(),
                s.undo_labels.clone(),
                s.redo_labels.clone()
            ),
            history
        );
    }
    run(&mut s, "redo", json!({}));
    assert_eq!(s.project.markers.len(), 1);
}

#[test]
fn non_atomic_batch_keeps_good_edits_but_not_the_failed_edits_id() {
    let (mut s, _, id, _) = scene();
    let before = s.project.next_id;
    let old_history = s.undo.len();
    let r = run(
        &mut s,
        "batch",
        json!({"atomic":false,"stop_on_error":false,"ops":[
            {"tool":"add_marker","args":{"time":0.25}},
            {"tool":"duplicate_clip","args":{"clip_id":id,"start":1,"track_id":"missing-track"}},
            {"tool":"add_marker","args":{"time":0.75}}
        ]}),
    );
    assert_eq!(r["applied"], 2);
    assert_eq!(
        s.project.next_id,
        before + 2,
        "only successful edits may consume IDs"
    );
    assert_eq!(s.project.markers.len(), 2);
    assert_eq!(s.undo.len(), old_history + 1);
    run(&mut s, "undo", json!({}));
    assert_eq!(s.project.next_id, before);
    assert!(s.project.markers.is_empty());
}

#[test]
fn an_underlay_cut_never_jumps_in_front_of_a_later_clip() {
    for name in ["split_clip", "split_all_at", "freeze_frame"] {
        let (mut s, _, id, _) = scene();
        let times = [0.5, 1., 1.5, 2., 2.5, 3.75];
        let frames = times.map(|t| draw(&s, t));
        assert_ne!(
            frames[0], frames[4],
            "fixture must contain two visible colors"
        );
        let args = match name {
            "split_all_at" => json!({"at":1}),
            "freeze_frame" => json!({"clip_id":id,"at":1,"hold_from_here":true}),
            _ => json!({"clip_id":id,"at":1}),
        };
        run(&mut s, name, args);
        for (i, t) in times.into_iter().enumerate() {
            assert_eq!(draw(&s, t), frames[i], "{name} changed paint order at {t}");
        }
    }
}

#[test]
fn razor_and_lift_detach_only_changed_future_clips() {
    for name in ["split_all_at", "lift_range"] {
        let (mut s, track, a, b) = scene();
        // One right-hand dependent must follow the newly sliced parent.
        let child = solid(&mut s, &track, 2.5, 0.25, "#123456");
        run(
            &mut s,
            "set_parent",
            json!({"clip_id":child,"parent_id":a,"mode":"keep_local"}),
        );
        let old_b = s.project.tracks[0]
            .clips
            .iter()
            .find(|c| c.id == b)
            .unwrap()
            .clone();
        let old_child = s.project.tracks[0]
            .clips
            .iter()
            .find(|c| c.id == child)
            .unwrap()
            .clone();
        let args = if name == "split_all_at" {
            json!({"at":1})
        } else {
            json!({"track_id":track,"start":0.75,"end":1.5})
        };
        run(&mut s, name, args);
        let get = |id: &str| {
            s.project.tracks[0]
                .clips
                .iter()
                .find(|c| c.id == id)
                .unwrap()
        };
        assert!(
            Arc::ptr_eq(get(&b), &old_b),
            "{name} deep-cloned untouched footage"
        );
        assert!(!Arc::ptr_eq(get(&child), &old_child));
        let parent = get(&child).parent.as_ref().unwrap();
        assert_ne!(parent, &a);
        assert_eq!(
            get(parent).start,
            if name == "split_all_at" { 1. } else { 1.5 }
        );
    }
}

#[test]
fn synchronized_insert_rebinds_parent_across_tracks_and_shifts_each_track_once() {
    let mut s = Session::new();
    let picture = run(&mut s, "add_track", json!({}))["track_id"].clone();
    let overlay = run(&mut s, "add_track", json!({}))["track_id"].clone();
    let p = solid(&mut s, &picture, 0., 4., "#ff0000");
    let child = solid(&mut s, &overlay, 0., 4., "#0000ff");
    run(
        &mut s,
        "set_parent",
        json!({"clip_id":child,"parent_id":p,"mode":"keep_local"}),
    );
    let unrelated = run(&mut s, "add_track", json!({}))["track_id"].clone();
    let unselected = solid(&mut s, &unrelated, 0., 4., "#00ff00");
    let before = serde_json::to_vec(&s.project).unwrap();
    let history = s.undo.len();
    run(
        &mut s,
        "add_clip",
        json!({"track_id":picture,"start":1,"duration":0.5,"mode":"insert",
        "source_type":"solid","color":"#ffffff","ripple_tracks":[overlay,picture,overlay]}),
    );
    assert_eq!(s.undo.len(), history + 1);
    let left = s.project.find_clip(&child).unwrap();
    assert_eq!(
        (left.start, left.duration, left.parent.as_deref()),
        (0., 1., Some(p.as_str()))
    );
    let right = &s.project.tracks[1].clips[1];
    let right_parent = &s.project.tracks[0].clips[1];
    assert_eq!((right.start, right.duration), (1.5, 3.));
    assert_eq!((right_parent.start, right_parent.duration), (1.5, 3.));
    assert_eq!(right.parent.as_deref(), Some(right_parent.id.as_str()));
    assert_eq!(s.project.tracks[2].clips.len(), 1);
    assert_eq!(s.project.find_clip(&unselected).unwrap().duration, 4.);
    let after = serde_json::to_vec(&s.project).unwrap();
    run(&mut s, "undo", json!({}));
    assert_eq!(serde_json::to_vec(&s.project).unwrap(), before);
    run(&mut s, "redo", json!({}));
    assert_eq!(serde_json::to_vec(&s.project).unwrap(), after);
}
