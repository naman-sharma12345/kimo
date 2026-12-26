//! Rolling/regular edits by timecode-delta text, not just raw seconds (FEATURES.md "rolling/regular edit by
//! timecode text helpers"). `delta` on ripple_trim, roll_edit, slip_clip and slide_clip now also accepts a string
//! like "+10" (seconds, default unit), "-5 frames" / "-5f" (frame count at the project's fps), case-insensitively,
//! with or without a space before the unit. A plain number keeps behaving exactly as before (same result, byte for
//! byte) so this is additive, not a breaking change.
use kimo_core::commands::{dispatch, Session};
use serde_json::{json, Value};

fn c(s: &mut Session, n: &str, a: Value) -> Value { dispatch(s, n, &a).unwrap_or_else(|e| panic!("{n}: {e}")) }
fn err(s: &mut Session, n: &str, a: Value) -> String { dispatch(s, n, &a).unwrap_err() }

fn session_at_fps(fps: f64) -> (Session, Value) {
    let mut s = Session::new();
    c(&mut s, "project_set", json!({"width": 160, "height": 90, "fps": fps}));
    let t = c(&mut s, "add_track", json!({}))["track_id"].clone();
    (s, t)
}

fn clip(s: &mut Session, t: &Value, start: f64, dur: f64) -> String {
    c(s, "add_clip", json!({"track_id": t, "source_type": "solid", "color": [0.5,0.5,0.5], "start": start, "duration": dur}))["clip_id"].as_str().unwrap().to_string()
}

#[test]
fn ripple_trim_accepts_a_plain_seconds_string_matching_the_numeric_result() {
    let (mut s1, t1) = session_at_fps(10.0); let a1 = clip(&mut s1, &t1, 0.0, 2.0);
    let r1 = c(&mut s1, "ripple_trim", json!({"clip_id": a1, "edge": "tail", "delta": 0.5}));
    let (mut s2, t2) = session_at_fps(10.0); let a2 = clip(&mut s2, &t2, 0.0, 2.0);
    let r2 = c(&mut s2, "ripple_trim", json!({"clip_id": a2, "edge": "tail", "delta": "+0.5"}));
    assert_eq!(r1["duration"], r2["duration"]);
    assert!((r2["duration"].as_f64().unwrap() - 2.5).abs() < 1e-9);
}

#[test]
fn ripple_trim_accepts_a_frames_string_converted_by_project_fps() {
    let (mut s, t) = session_at_fps(10.0); let a = clip(&mut s, &t, 0.0, 2.0);
    // -5 frames at 10 fps == -0.5 s
    let r = c(&mut s, "ripple_trim", json!({"clip_id": a, "edge": "tail", "delta": "-5 frames"}));
    assert!((r["duration"].as_f64().unwrap() - 1.5).abs() < 1e-9, "got {:?}", r);
}

#[test]
fn roll_edit_accepts_a_compact_frames_suffix() {
    let (mut s, t) = session_at_fps(10.0);
    let a = clip(&mut s, &t, 0.0, 4.0); let b = clip(&mut s, &t, 4.0, 4.0);
    // "10f" at 10fps == 1.0s
    c(&mut s, "roll_edit", json!({"left_clip_id": a, "right_clip_id": b, "delta": "10f"}));
    let left_dur = s.project.tracks[0].clips.iter().find(|x| x.id == a).unwrap().duration;
    assert!((left_dur - 5.0).abs() < 1e-9, "left clip should have grown by 1.0s, got {left_dur}");
}

#[test]
fn slip_clip_accepts_seconds_unit_word() {
    let (mut s, t) = session_at_fps(25.0); let a = clip(&mut s, &t, 0.0, 2.0);
    let r = c(&mut s, "slip_clip", json!({"clip_id": a, "delta": "2 sec"}));
    assert!((r["in_point"].as_f64().unwrap() - 2.0).abs() < 1e-9);
}

#[test]
fn slide_clip_accepts_a_negative_frames_string() {
    let (mut s, t) = session_at_fps(24.0);
    let a = clip(&mut s, &t, 0.0, 2.0); let b = clip(&mut s, &t, 2.0, 2.0); let cc = clip(&mut s, &t, 4.0, 2.0);
    // -12 frames at 24fps == -0.5s
    c(&mut s, "slide_clip", json!({"clip_id": b, "delta": "-12 frames"}));
    let bstart = s.project.tracks[0].clips.iter().find(|x| x.id == b).unwrap().start;
    assert!((bstart - 1.5).abs() < 1e-9, "got {bstart}");
    let _ = (a, cc);
}

#[test]
fn a_malformed_delta_string_is_a_clear_error_not_a_panic() {
    let (mut s, t) = session_at_fps(30.0); let a = clip(&mut s, &t, 0.0, 2.0);
    let e = err(&mut s, "ripple_trim", json!({"clip_id": a, "edge": "tail", "delta": "banana"}));
    assert!(e.contains("delta"), "error should mention delta, got: {e}");
}

#[test]
fn an_unrecognized_unit_is_a_clear_error() {
    let (mut s, t) = session_at_fps(30.0); let a = clip(&mut s, &t, 0.0, 2.0);
    let e = err(&mut s, "ripple_trim", json!({"clip_id": a, "edge": "tail", "delta": "5 fortnights"}));
    assert!(e.to_lowercase().contains("unit") || e.to_lowercase().contains("fortnight"), "got: {e}");
}

#[test]
fn refused_slide_never_changes_a_neighbor_or_history() {
    let mut s = Session::new();
    let track = c(&mut s, "add_track", json!({}))["track_id"].as_str().unwrap().to_owned();
    let mut ids = Vec::new();
    for (start, duration) in [(0., 2.), (2., 2.), (4., 1.)] {
        ids.push(c(&mut s,"add_clip",json!({"track_id":track,"source_type":"solid","color":[1,0,0],"start":start,"duration":duration}))["clip_id"].as_str().unwrap().to_owned());
    }
    let before=serde_json::to_value(&s.project).unwrap();
    let undo=s.undo.len();
    for (clip,delta) in [(&ids[1],1.25), (&ids[1],-2.1), (&ids[0],-0.25)] {
        assert!(dispatch(&mut s,"slide_clip",&json!({"clip_id":clip,"delta":delta})).is_err());
        assert_eq!(serde_json::to_value(&s.project).unwrap(),before,"failed slide has no undo entry, so it cannot mutate anything");
        assert_eq!(s.undo.len(),undo);
    }
    c(&mut s,"slide_clip",json!({"clip_id":ids[1],"delta":0.25}));
    assert_eq!(s.undo.len(),undo+1);
    assert_eq!(s.project.find_clip(&ids[0]).unwrap().duration,2.25);
    assert_eq!(s.project.find_clip(&ids[1]).unwrap().start,2.25);
    assert_eq!(s.project.find_clip(&ids[2]).unwrap().duration,0.75);
    let after=serde_json::to_value(&s.project).unwrap();
    c(&mut s,"undo",json!({}));
    assert_eq!(serde_json::to_value(&s.project).unwrap(),before);
    c(&mut s,"redo",json!({}));
    assert_eq!(serde_json::to_value(&s.project).unwrap(),after);
}

#[test]
fn minimum_duration_is_one_frame_at_the_actual_project_timebase() {
    for fps in [24.0, 30000.0 / 1001.0, 60.0] {
        let frame = 1.0 / fps;
        for tool in ["ripple_trim", "roll_edit", "slide_clip", "rate_stretch"] {
            let (mut s, t) = session_at_fps(fps);
            let a = clip(&mut s, &t, 0.0, 3.0 * frame);
            let b = clip(&mut s, &t, 3.0 * frame, 3.0 * frame);
            let z = clip(&mut s, &t, 6.0 * frame, 3.0 * frame);
            let target = if tool == "slide_clip" { &z } else { &b };
            let args = match tool {
                "ripple_trim" => json!({"clip_id":b,"edge":"tail","delta":"-2f"}),
                "roll_edit" => json!({"left_clip_id":a,"right_clip_id":b,"delta":"+2f"}),
                "slide_clip" => json!({"clip_id":b,"delta":"+2f"}),
                _ => json!({"clip_id":b,"duration":frame}),
            };
            let n = s.undo.len();
            c(&mut s, tool, args);
            assert!((s.project.find_clip(target).unwrap().duration * fps - 1.0).abs() < 1e-6, "{tool}: fps {fps}");
            assert_eq!(s.undo.len(), n + 1);
            let before = serde_json::to_value(&s.project).unwrap();
            let bad = match tool {
                "ripple_trim" => json!({"clip_id":b,"edge":"tail","delta":-0.1*frame}),
                "roll_edit" => json!({"left_clip_id":a,"right_clip_id":b,"delta":0.1*frame}),
                "slide_clip" => json!({"clip_id":b,"delta":0.1*frame}),
                _ => json!({"clip_id":b,"duration":0.9*frame}),
            };
            assert!(dispatch(&mut s, tool, &bad).is_err(), "{tool}: subframe accepted at {fps}");
            assert_eq!(serde_json::to_value(&s.project).unwrap(), before);
            assert_eq!(s.undo.len(), n + 1);
        }
    }
}

#[test]
fn a_one_frame_gap_is_not_an_adjacent_cut_at_any_supported_edit_rate() {
    for fps in [24.0, 30000.0 / 1001.0, 60.0] {
        let frame = 1.0 / fps;
        let (mut s, t) = session_at_fps(fps);
        let a = clip(&mut s, &t, 0.0, 3.0 * frame);
        let b = clip(&mut s, &t, 4.0 * frame, 3.0 * frame);
        let z = clip(&mut s, &t, 7.0 * frame, 3.0 * frame);
        let before = serde_json::to_value(&s.project).unwrap();
        let n = s.undo.len();
        assert!(dispatch(&mut s, "roll_edit", &json!({"left_clip_id":a,"right_clip_id":b,"delta":"+1f"})).is_err());
        assert_eq!(serde_json::to_value(&s.project).unwrap(), before);
        assert_eq!(s.undo.len(), n);
        c(&mut s, "slide_clip", json!({"clip_id":b,"delta":"+1f"}));
        // The left neighbor is separated by a real gap and must not be mutated.
        assert!((s.project.find_clip(&a).unwrap().duration * fps - 3.0).abs() < 1e-6);
        assert!((s.project.find_clip(&z).unwrap().duration * fps - 2.0).abs() < 1e-6);
    }
}
