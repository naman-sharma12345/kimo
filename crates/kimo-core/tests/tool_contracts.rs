//! Tool contract suite (unit 9). Every row runs one tool through `dispatch` on a fresh Session and asserts: the call succeeds, the row's own check on the
//! project JSON before/after, byte-exact undo, byte-exact redo, and that the registry `mutates` flag equals (before != after). Error rows assert the call
//! fails, the project JSON is unchanged and the undo stack length is unchanged. No media, no network.
use kimo_core::commands::{dispatch, registry_ref, Session};
use kimo_core::render;
use serde_json::{json, Value};

type Step<'a> = (&'a str, Value);
fn pj(ss: &Session) -> Value { serde_json::to_value(&ss.project).unwrap() }
fn call(ss: &mut Session, n: &str, a: Value) -> Value { dispatch(ss, n, &a).unwrap_or_else(|e| panic!("setup {n}: {e}")) }
fn fresh(setup: &[Step]) -> Session { let mut ss = Session::new(); call(&mut ss, "project_set", json!({"width": 320, "height": 180, "fps": 25})); for (n, a) in setup { call(&mut ss, n, a.clone()); } ss }
fn clips(p: &Value) -> Vec<Value> { p["tracks"].as_array().unwrap().iter().flat_map(|t| t["clips"].as_array().unwrap().iter().cloned()).collect() }
fn clip(p: &Value, id: &str) -> Value { clips(p).into_iter().find(|c| c["id"] == id).unwrap_or_else(|| panic!("no clip {id}")) }
fn without(v: &Value, keys: &[&str]) -> Value { let mut v = v.clone(); for k in keys { v.as_object_mut().unwrap().remove(*k); } v }

fn row(setup: &[Step], tool: &str, args: Value, check: impl Fn(&Value, &Value, &Value)) -> Session {
    let mut ss = fresh(setup); let before = pj(&ss);
    let res = dispatch(&mut ss, tool, &args).unwrap_or_else(|e| panic!("{tool} failed: {e}")); let after = pj(&ss);
    check(&res, &before, &after);
    assert!(ss.project.dangling_refs().is_empty(), "{tool}: dangling clip references after the call: {:?}", ss.project.dangling_refs());
    let mutates = registry_ref().iter().find(|c| c.name == tool).unwrap_or_else(|| panic!("{tool} not in registry")).mutates;
    assert_eq!(mutates, before != after, "{tool}: registry mutates={mutates} but project {}changed", if before != after { "" } else { "un" });
    if before != after {
        call(&mut ss, "undo", json!({})); assert_eq!(pj(&ss), before, "{tool}: undo is not byte-exact"); assert!(ss.project.dangling_refs().is_empty(), "{tool}: dangling refs after undo");
        call(&mut ss, "redo", json!({})); assert_eq!(pj(&ss), after, "{tool}: redo does not re-apply byte-exactly"); assert!(ss.project.dangling_refs().is_empty(), "{tool}: dangling refs after redo");
    }
    ss
}
fn row_err(setup: &[Step], tool: &str, args: Value, want: Option<&str>) {
    let mut ss = fresh(setup); let before = pj(&ss); let depth = ss.undo.len();
    match dispatch(&mut ss, tool, &args) { Ok(r) => panic!("{tool} {args} should have failed but returned {r}"), Err(e) => if let Some(w) = want { assert!(e.contains(w), "{tool}: error '{e}' lacks '{w}'") } }
    assert_eq!(pj(&ss), before, "{tool}: a failed call changed the project"); assert_eq!(ss.undo.len(), depth, "{tool}: a failed call left an undo step");
}
fn renders_ok(ss: &Session) { let cache = render::Cache::new(); for t in [0.1, 0.5, 1.2] { render::render_frame(&ss.project, t, &cache).unwrap_or_else(|e| panic!("render at {t} failed: {e}")); } }

fn base() -> Vec<Step<'static>> { vec![("add_track", json!({})), ("add_track", json!({}))] }
/// Build the setup list for a project with one shape clip; returns (setup, track1, track2, clip).
fn one_clip() -> (Vec<Step<'static>>, String, String, String) {
    let mut ss = fresh(&base()); let p = pj(&ss); let t1 = p["tracks"][0]["id"].as_str().unwrap().to_string(); let t2 = p["tracks"][1]["id"].as_str().unwrap().to_string();
    let c = call(&mut ss, "add_shape", json!({"track_id": t1, "shape": "rect", "width": 60, "height": 40, "fill": [1, 0.5, 0, 1], "start": 1.0, "duration": 2.0}))["clip_id"].as_str().unwrap().to_string();
    let mut s = base(); s.push(("add_shape", json!({"track_id": t1, "shape": "rect", "width": 60, "height": 40, "fill": [1, 0.5, 0, 1], "start": 1.0, "duration": 2.0}))); (s, t1, t2, c)
}

#[test] fn duplicate_clip_copies_everything_but_id_and_start() {
    let (mut s, t1, _t2, c) = one_clip(); s.push(("add_effect", json!({"clip_id": c, "kind": "blur", "params": {"radius": 4}}))); s.push(("set_keyframe", json!({"clip_id": c, "property": "scale", "time": 0.5, "value": 1.5})));
    row(&s, "duplicate_clip", json!({"clip_id": c, "start": 5.0}), |res, b, a| {
        assert_eq!(clips(a).len(), clips(b).len() + 1, "exactly one clip added"); let nid = res["clip_id"].as_str().unwrap(); assert_ne!(nid, c);
        let (src, dup) = (clip(a, &c), clip(a, nid)); assert_eq!(dup["start"], 5.0); assert_eq!(dup["track_id"].as_str().unwrap_or(&t1), t1);
        assert_eq!(without(&without(&src, &["id", "start"]), &[]), without(&dup, &["id", "start"]), "everything except id and start must match the source");
        // documented current behaviour: effect ids are copied verbatim (they are only unique within a clip)
        assert_eq!(src["effects"][0]["id"], dup["effects"][0]["id"]);
    });
}

#[test] fn duplicate_clip_onto_another_track() {
    let (s, _t1, t2, c) = one_clip();
    row(&s, "duplicate_clip", json!({"clip_id": c, "start": 0.0, "track_id": t2}), |_r, b, a| {
        assert_eq!(a["tracks"][1]["clips"].as_array().unwrap().len(), 1, "lands on the requested track"); assert_eq!(a["tracks"][0]["clips"], b["tracks"][0]["clips"], "source track untouched");
    });
}
#[test] fn duplicate_clip_errors() {
    let (s, _t1, _t2, c) = one_clip();
    row_err(&s, "duplicate_clip", json!({"clip_id": "nope", "start": 1.0}), None);
    row_err(&s, "duplicate_clip", json!({"clip_id": c, "start": 1.0, "track_id": "nope"}), None);
}
#[test] fn insert_gap_shifts_later_clips_and_splits_the_spanning_one() {
    let (mut s, t1, _t2, _c) = one_clip(); // clip 1.0..3.0
    s.push(("add_shape", json!({"track_id": t1, "shape": "rect", "width": 10, "height": 10, "fill": [1, 1, 1, 1], "start": 4.0, "duration": 1.0})));
    row(&s, "insert_gap", json!({"track_id": t1, "at": 2.0, "duration": 0.5}), |_r, b, a| {
        let (cb, ca) = (clips(b), clips(a)); assert_eq!(ca.len(), cb.len() + 1, "the spanning clip splits in two");
        let mut ds: Vec<f64> = ca.iter().map(|c| c["start"].as_f64().unwrap()).collect(); ds.sort_by(|x, y| x.partial_cmp(y).unwrap());
        let want = [1.0, 2.5, 4.5]; for (g, w) in ds.iter().zip(want.iter()) { assert!((g - w).abs() < 1e-9, "starts {ds:?}"); }
        let spanning: f64 = ca.iter().filter(|c| c["start"].as_f64().unwrap() < 3.0).map(|c| c["duration"].as_f64().unwrap()).sum(); assert!((spanning - 2.0).abs() < 1e-9, "durations of the two halves sum to the original");
    });
}
#[test] fn insert_gap_before_everything_moves_all_clips_by_exactly_duration() {
    let (s, t1, _t2, _c) = one_clip();
    row(&s, "insert_gap", json!({"track_id": t1, "at": 0.0, "duration": 1.25}), |_r, b, a| { let (x, y) = (clips(b)[0]["start"].as_f64().unwrap(), clips(a)[0]["start"].as_f64().unwrap()); assert!((y - x - 1.25).abs() < 1e-9); assert_eq!(clips(a).len(), clips(b).len()); });
}
#[test] fn insert_gap_rejects_bad_input() {
    let (s, t1, _t2, _c) = one_clip();
    row_err(&s, "insert_gap", json!({"track_id": t1, "at": 2.0, "duration": -1.0}), None);
    row_err(&s, "insert_gap", json!({"track_id": t1, "at": 2.0, "duration": 1e18}), None);
    row_err(&s, "insert_gap", json!({"track_id": "nope", "at": 2.0, "duration": 1.0}), None);
}
#[test] fn slip_clip_moves_only_the_in_point() {
    let (mut s, _t1, _t2, c) = one_clip(); s.push(("trim_clip", json!({"clip_id": c, "in_point": 1.0})));
    row(&s, "slip_clip", json!({"clip_id": c, "delta": 0.25}), |_r, b, a| {
        let (x, y) = (clip(b, &c), clip(a, &c)); assert!((y["in_point"].as_f64().unwrap() - x["in_point"].as_f64().unwrap() - 0.25).abs() < 1e-9);
        assert_eq!(without(&x, &["in_point"]), without(&y, &["in_point"]), "nothing but the in point changes");
    });
}
#[test] fn slip_clip_cannot_go_before_the_source_start() {
    let (s, _t1, _t2, c) = one_clip(); let mut ss = fresh(&s); let id = pj(&ss)["tracks"][0]["clips"][0]["id"].as_str().unwrap().to_string(); let _ = c;
    let r = dispatch(&mut ss, "slip_clip", &json!({"clip_id": id, "delta": -50.0}));
    let after = clip(&pj(&ss), &id)["in_point"].as_f64().unwrap(); assert!(after >= 0.0, "in point {after} went negative (result {r:?})");
}
#[test] fn rate_stretch_sets_duration_and_speed_keeps_source_range() {
    let (s, _t1, _t2, c) = one_clip();
    row(&s, "rate_stretch", json!({"clip_id": c, "duration": 4.0}), |_r, b, a| {
        let (x, y) = (clip(b, &c), clip(a, &c)); assert!((y["duration"].as_f64().unwrap() - 4.0).abs() < 1e-9);
        let (rb, ra) = (x["speed"].as_f64().unwrap() * x["duration"].as_f64().unwrap(), y["speed"].as_f64().unwrap() * y["duration"].as_f64().unwrap()); assert!((rb - ra).abs() < 1e-9, "source range changed {rb} -> {ra}");
    });
    row_err(&s, "rate_stretch", json!({"clip_id": c, "duration": 0.0}), None); row_err(&s, "rate_stretch", json!({"clip_id": c, "duration": -1.0}), None); row_err(&s, "rate_stretch", json!({"clip_id": "nope", "duration": 1.0}), None);
}
#[test] fn set_text_changes_text_only_and_rejects_non_text() {
    let mut s = base(); let ss0 = fresh(&base()); let t1 = pj(&ss0)["tracks"][0]["id"].as_str().unwrap().to_string();
    s.push(("add_text", json!({"track_id": t1, "text": "HELLO", "start": 0.0, "duration": 2.0})));
    let (os, _, _, shape) = one_clip(); let _ = os;
    let probe = { let ss = fresh(&s); pj(&ss)["tracks"][0]["clips"][0]["id"].as_str().unwrap().to_string() };
    row(&s, "set_text", json!({"clip_id": probe, "text": "WORLD"}), |_r, b, a| {
        let (x, y) = (clip(b, &probe), clip(a, &probe)); assert_ne!(x["source"], y["source"]); assert_eq!(without(&x, &["source"]), without(&y, &["source"]));
        assert!(y["source"].to_string().contains("WORLD"));
    });
    let (s2, _, _, c2) = one_clip(); let _ = shape; row_err(&s2, "set_text", json!({"clip_id": c2, "text": "x"}), None);
}
#[test] fn remove_mask_leaves_no_dangling_state() {
    let (mut s, _t1, _t2, c) = one_clip(); s.push(("add_mask", json!({"clip_id": c, "kind": "ellipse"})));
    let ss = row(&s, "remove_mask", json!({"clip_id": c}), |_r, b, a| { assert!(!clip(b, &c)["mask"].is_null()); assert!(clip(a, &c)["mask"].is_null()); });
    renders_ok(&ss);
}
#[test] fn read_only_list_tools_do_not_touch_the_project() {
    let (s, _t1, _t2, c) = one_clip();
    for (t, a) in [("list_markers", json!({})), ("list_materials", json!({})), ("list_fonts", json!({})), ("list_masks", json!({"clip_id": c}))] {
        row(&s, t, a, |_r, b, a| assert_eq!(b, a)); }
}

fn keyed(prop: &str, keys: &[(f64, f64)]) -> (Vec<Step<'static>>, String) {
    let (mut s, _t1, _t2, c) = one_clip(); for (t, v) in keys { s.push(("set_keyframe", json!({"clip_id": c, "property": prop, "time": t, "value": v}))); } (s, c)
}
fn keys_of(p: &Value, c: &str, prop: &str) -> Vec<(f64, f64)> { clip(p, c)["props"][prop]["keys"].as_array().map(|a| a.iter().map(|k| (k["t"].as_f64().unwrap(), k["v"].as_f64().unwrap())).collect()).unwrap_or_default() }
fn sample(keys: &[(f64, f64)], t: f64) -> f64 { if keys.is_empty() { return 0.0; } if t <= keys[0].0 { return keys[0].1; } for w in keys.windows(2) { if t <= w[1].0 { let u = (t - w[0].0) / (w[1].0 - w[0].0).max(1e-12); return w[0].1 + (w[1].1 - w[0].1) * u; } } keys.last().unwrap().1 }

#[test] fn ungroup_restores_the_original_clips_ignoring_ids() {
    let (mut s, t1, _t2, a) = one_clip(); s.push(("add_shape", json!({"track_id": t1, "shape": "ellipse", "width": 20, "height": 20, "fill": [0, 1, 0, 1], "start": 0.5, "duration": 1.0})));
    let b = { let ss = fresh(&s); pj(&ss)["tracks"][0]["clips"][1]["id"].as_str().unwrap().to_string() };
    let mut s2 = s.clone(); s2.push(("group_clips", json!({"clip_ids": [a.clone(), b.clone()]})));
    let g = { let ss = fresh(&s2); clips(&pj(&ss)).into_iter().find(|c| c["source"]["type"] == "precomp").expect("group clip")["id"].as_str().unwrap().to_string() };
    row(&s2, "ungroup_clip", json!({"clip_id": g}), |_r, _b, after| {
        let starts: Vec<f64> = { let mut v: Vec<f64> = clips(after).iter().map(|c| c["start"].as_f64().unwrap()).collect(); v.sort_by(|x, y| x.partial_cmp(y).unwrap()); v };
        assert_eq!(starts.len(), 2, "two clips come back: {starts:?}"); assert!((starts[0] - 0.5).abs() < 1e-9 && (starts[1] - 1.0).abs() < 1e-9, "original starts {starts:?}");
    });
}
// Recorded behaviour: freeze_frame is accepted on a shape clip (it is not media-only), and an unknown clip errors.
#[test] fn freeze_frame_on_a_shape_clip_is_undoable_and_unknown_clip_errors() { let (s, _t1, _t2, c) = one_clip(); row(&s, "freeze_frame", json!({"clip_id": c, "at": 1.5}), |_r, b, a| assert_ne!(b, a)); row_err(&s, "freeze_frame", json!({"clip_id": "nope", "at": 1.5}), None); row_err(&s, "freeze_frame", json!({"clip_id": c, "at": -3.0}), Some("outside")); row_err(&s, "freeze_frame", json!({"clip_id": c, "at": 99.0}), Some("outside")); }
// Recorded behaviour: freeze_frame holds the WHOLE clip (before and after `at`), as the corrected description says.
#[test] fn freeze_frame_holds_the_whole_clip_on_one_source_time() {
    let (s, _t1, _t2, c) = one_clip(); let ss = row(&s, "freeze_frame", json!({"clip_id": c, "at": 2.0}), |_r, b, a| assert_ne!(b, a));
    let cl: kimo_core::model::Clip = serde_json::from_value(clip(&pj(&ss), &c)).unwrap(); let (a, b, d) = (cl.display_time(0.1), cl.display_time(1.0), cl.display_time(1.9));
    assert!((a - b).abs() < 1e-9 && (b - d).abs() < 1e-9, "display time must be constant over the whole clip: {a} {b} {d}"); assert!((a - 1.0).abs() < 1e-9, "held at clip-local 1.0 (timeline 2.0 - start 1.0), got {a}");
}

#[test] fn marker_add_list_remove_round_trip() {
    let mut ss = fresh(&base()); let r = call(&mut ss, "add_marker", json!({"time": 1.5, "name": "m1"})); let id = r["marker_id"].as_str().or(r["id"].as_str()).unwrap_or_else(|| panic!("no marker id in {r}")).to_string();
    let listed = call(&mut ss, "list_markers", json!({})).to_string(); assert!(listed.contains("m1"));
    let before = pj(&ss); call(&mut ss, "remove_marker", json!({"marker_id": id})); assert!(!call(&mut ss, "list_markers", json!({})).to_string().contains("m1"), "still listed after removal");
    call(&mut ss, "undo", json!({})); assert_eq!(pj(&ss), before, "undo restores byte-exactly"); renders_ok(&ss);
    row_err(&[], "remove_marker", json!({"marker_id": "nope"}), None);
}
#[test] fn remove_light_with_a_relit_clip_does_not_break_rendering() {
    let (mut s, _t1, _t2, c) = one_clip(); s.push(("set_light", json!({"id": "key", "kind": "point", "pos": [100, 50, 80], "intensity": 1.0}))); s.push(("set_relight", json!({"clip_id": c})));
    let ss = row(&s, "remove_light", json!({"id": "key"}), |_r, b, a| { assert!(b["lights"].to_string().contains("key")); assert!(!a["lights"].to_string().contains("\"key\"")); });
    renders_ok(&ss); assert!(!call(&mut { ss }, "list_lights", json!({})).to_string().contains("\"key\""));
    row_err(&s, "remove_light", json!({"id": "nope"}), None);
}
#[test] fn remove_material_with_a_relit_clip_does_not_break_rendering() {
    let (mut s, _t1, _t2, c) = one_clip(); s.push(("set_material", json!({"name": "gold", "metal": 1.0, "albedo": [1, 0.8, 0.3]}))); s.push(("set_relight", json!({"clip_id": c, "strings": {"material": "gold"}})));
    let ss = row(&s, "remove_material", json!({"name": "gold"}), |_r, b, a| { assert!(b["materials"].to_string().contains("gold")); assert!(!a["materials"].to_string().contains("gold")); });
    renders_ok(&ss);
}
#[test] fn remove_motion_path_and_track_matte_leave_renderable_projects() {
    let (mut s, _t1, _t2, c) = one_clip(); s.push(("set_motion_path", json!({"clip_id": c, "shape": "circle", "cx": 160, "cy": 90, "rx": 40, "ry": 40})));
    renders_ok(&row(&s, "remove_motion_path", json!({"clip_id": c}), |_r, b, a| assert_ne!(b, a)));
    let (mut s2, t1, _t2, c2) = one_clip(); s2.push(("add_shape", json!({"track_id": t1, "shape": "ellipse", "width": 50, "height": 50, "fill": [1, 1, 1, 1], "start": 1.0, "duration": 2.0})));
    let m = { let ss = fresh(&s2); pj(&ss)["tracks"][0]["clips"][1]["id"].as_str().unwrap().to_string() }; s2.push(("set_track_matte", json!({"clip_id": c2, "matte_clip_id": m})));
    renders_ok(&row(&s2, "remove_track_matte", json!({"clip_id": c2}), |_r, b, a| assert_ne!(b, a)));
}
#[test] fn curve_tools_keep_endpoints_and_exactness() {
    let ks: Vec<(f64, f64)> = (0..11).map(|i| (i as f64 * 0.2, (i as f64 * 0.7).sin())).collect();
    let (s, c) = keyed("x", &ks);
    row(&s, "remove_key", json!({"clip_id": c, "property": "x", "time": 0.4}), |_r, b, a| { assert_eq!(keys_of(a, &c, "x").len(), keys_of(b, &c, "x").len() - 1); assert!(!keys_of(a, &c, "x").iter().any(|k| (k.0 - 0.4).abs() < 1e-9)); });
    row(&s, "move_key", json!({"clip_id": c, "property": "x", "time": 0.4, "new_time": 0.45}), |_r, b, a| {
        let (kb, ka) = (keys_of(b, &c, "x"), keys_of(a, &c, "x")); assert_eq!(kb.len(), ka.len()); let diff: Vec<_> = kb.iter().zip(ka.iter()).filter(|(x, y)| x != y).collect(); assert_eq!(diff.len(), 1, "only one key changes: {diff:?}"); assert!((diff[0].1 .0 - 0.45).abs() < 1e-9);
    });
    let tol = 0.05;
    row(&s, "simplify_curve", json!({"clip_id": c, "property": "x", "tolerance": tol}), |_r, b, a| {
        let (kb, ka) = (keys_of(b, &c, "x"), keys_of(a, &c, "x")); assert!(ka.len() < kb.len(), "simplify removed nothing"); assert_eq!(ka.first(), kb.first()); assert_eq!(ka.last(), kb.last());
        let worst = (0..=200).map(|i| { let t = 2.0 * i as f64 / 200.0; (sample(&kb, t) - sample(&ka, t)).abs() }).fold(0.0, f64::max); assert!(worst <= tol * 1.0001 + 1e-9, "max deviation {worst} > tolerance {tol}");
    });
    // recorded behaviour: smooth_curve keeps the key count and key times; endpoint VALUES move (see the ignored test below)
    row(&s, "smooth_curve", json!({"clip_id": c, "property": "x", "sigma": 1.0}), |_r, b, a| { let (kb, ka) = (keys_of(b, &c, "x"), keys_of(a, &c, "x")); assert_eq!(kb.len(), ka.len()); for (x, y) in kb.iter().zip(ka.iter()) { assert_eq!(x.0, y.0, "key times must not move"); } });
    row_err(&s, "remove_key", json!({"clip_id": c, "property": "x", "time": 9.0}), None);
}

fn tv(k: &[(f64, f64)]) -> f64 { k.windows(2).map(|w| (w[1].1 - w[0].1).abs()).sum() }
#[test] fn smooth_curve_rows() {
    let noisy: Vec<(f64, f64)> = (0..21).map(|i| (i as f64 * 0.1, if i % 2 == 0 { 1.0 } else { -1.0 } + i as f64 * 0.05)).collect(); let (s, c) = keyed("x", &noisy);
    row(&s, "smooth_curve", json!({"clip_id": c, "property": "x", "sigma": 2.0}), |_r, b, a| { let (kb, ka) = (keys_of(b, &c, "x"), keys_of(a, &c, "x")); assert_eq!(kb.len(), ka.len()); for (x, y) in kb.iter().zip(ka.iter()) { assert_eq!(x.0, y.0); } assert!(tv(&ka) < tv(&kb) * 0.5, "total variation {} -> {}", tv(&kb), tv(&ka)); });
    row(&s, "smooth_curve", json!({"clip_id": c, "property": "x", "sigma": 2.0, "pin_ends": true}), |_r, b, a| { let (kb, ka) = (keys_of(b, &c, "x"), keys_of(a, &c, "x")); assert_eq!(kb[0].1, ka[0].1); assert_eq!(kb.last().unwrap().1, ka.last().unwrap().1); assert!(tv(&ka) < tv(&kb)); });
    row(&s, "smooth_curve", json!({"clip_id": c, "property": "x", "sigma": 2.0}), |_r, b, a| { assert_ne!(keys_of(b, &c, "x")[0].1, keys_of(a, &c, "x")[0].1, "without pin_ends the first value moves (edge-replicating Gaussian)"); });
    let flat: Vec<(f64, f64)> = (0..8).map(|i| (i as f64 * 0.2, 0.7)).collect(); let (s2, c2) = keyed("x", &flat);
    let mut ss = fresh(&s2); let before = keys_of(&pj(&ss), &c2, "x"); call(&mut ss, "smooth_curve", json!({"clip_id": c2, "property": "x", "sigma": 3.0})); for (x, y) in before.iter().zip(keys_of(&pj(&ss), &c2, "x").iter()) { assert!((x.1 - y.1).abs() < 1e-12, "a constant curve must not change"); }
    let ramp: Vec<(f64, f64)> = (0..11).map(|i| (i as f64 * 0.2, i as f64)).collect(); let (s3, c3) = keyed("x", &ramp);
    let mut ss = fresh(&s3); call(&mut ss, "smooth_curve", json!({"clip_id": c3, "property": "x", "sigma": 300.0})); let k = keys_of(&pj(&ss), &c3, "x"); let (lo, hi) = k.iter().fold((f64::MAX, f64::MIN), |(l, h), x| (l.min(x.1), h.max(x.1)));
    assert!(hi - lo < 0.02 * 10.0, "huge sigma should flatten a 0..10 ramp to under 2% of its range, spread {}", hi - lo); eprintln!("huge sigma on 0..10 ramp -> {:.3} (end-average 5, edge replication, not the mean of keys)", k[0].1);
    row_err(&s3, "smooth_curve", json!({"clip_id": c3, "property": "nope"}), None);
}
#[test] fn set_keyframe_with_effect_id_on_a_duplicate_edits_only_the_duplicate() {
    let (mut s, _t1, _t2, c) = one_clip(); s.push(("add_effect", json!({"clip_id": c, "kind": "blur", "params": {"radius": 4}})));
    let mut ss = fresh(&s); let eid = clip(&pj(&ss), &c)["effects"][0]["id"].as_str().unwrap().to_string();
    let nid = call(&mut ss, "duplicate_clip", json!({"clip_id": c, "start": 5.0}))["clip_id"].as_str().unwrap().to_string(); let before = pj(&ss);
    call(&mut ss, "set_keyframe", json!({"clip_id": nid, "effect_id": eid, "property": "radius", "time": 0.5, "value": 9.0})); let after = pj(&ss);
    assert_eq!(clip(&before, &c), clip(&after, &c), "the source clip must not change"); assert_ne!(clip(&before, &nid), clip(&after, &nid));
}

fn matte_setup() -> (Vec<Step<'static>>, String, String) {
    let (mut s, t1, _t2, c) = one_clip(); s.push(("add_shape", json!({"track_id": t1, "shape": "ellipse", "width": 50, "height": 50, "fill": [1, 1, 1, 1], "start": 1.0, "duration": 2.0})));
    let m = { let ss = fresh(&s); pj(&ss)["tracks"][0]["clips"][1]["id"].as_str().unwrap().to_string() }; s.push(("set_track_matte", json!({"clip_id": c, "matte_clip_id": m}))); (s, c, m)
}
#[test] fn duplicate_of_a_matte_source_and_of_a_matted_clip_still_render() {
    let (s, c, m) = matte_setup();
    renders_ok(&row(&s, "duplicate_clip", json!({"clip_id": m, "start": 6.0}), |res, b, a| { assert_eq!(clips(a).len(), clips(b).len() + 1); assert_eq!(clip(a, &c), clip(b, &c), "the matted clip keeps pointing at its own matte"); let _ = res; }));
    renders_ok(&row(&s, "duplicate_clip", json!({"clip_id": c, "start": 6.0}), |res, b, a| {
        let dup = clip(a, res["clip_id"].as_str().unwrap()); let src = clip(b, &c);
        assert!(!src["mask"]["matte"].is_null(), "setup: the matte reference lives under mask.matte"); eprintln!("duplicate of matted clip: mask.matte = {}", dup["mask"]["matte"]);
        assert_eq!(dup["mask"]["matte"], src["mask"]["matte"], "the copy keeps the same matte reference");
    }));
}
#[test] fn duplicate_of_a_clip_with_a_mask_layer_that_references_another_clip_renders() {
    let (mut s, _t1, _t2, c) = one_clip(); let (_s2, t1b) = (0, { let ss = fresh(&s); pj(&ss)["tracks"][0]["id"].as_str().unwrap().to_string() });
    s.push(("add_shape", json!({"track_id": t1b, "shape": "ellipse", "width": 30, "height": 30, "fill": [1, 1, 1, 1], "start": 1.0, "duration": 2.0})));
    let r = { let ss = fresh(&s); pj(&ss)["tracks"][0]["clips"][1]["id"].as_str().unwrap().to_string() }; s.push(("add_mask", json!({"clip_id": c, "kind": "ellipse", "ref_clip": r})));
    renders_ok(&row(&s, "duplicate_clip", json!({"clip_id": c, "start": 6.0}), |_r, b, a| assert_eq!(clips(a).len(), clips(b).len() + 1)));
}

#[test] fn freeze_frame_hold_from_here_plays_then_holds() {
    let (s, _t1, _t2, c) = one_clip(); // clip 1.0..3.0
    let ss = row(&s, "freeze_frame", json!({"clip_id": c, "at": 2.0, "hold_from_here": true}), |r, b, a| {
        assert_eq!(clips(a).len(), clips(b).len() + 1, "split adds exactly one clip"); let rid = r["right_clip_id"].as_str().unwrap().to_string();
        assert!(clip(a, &rid)["start"].as_f64().unwrap() - 2.0 < 1e-9);
    });
    let p = pj(&ss); let mut cs = clips(&p); cs.sort_by(|x, y| x["start"].as_f64().unwrap().partial_cmp(&y["start"].as_f64().unwrap()).unwrap());
    let first: kimo_core::model::Clip = serde_json::from_value(cs[0].clone()).unwrap(); let second: kimo_core::model::Clip = serde_json::from_value(cs[1].clone()).unwrap();
    assert!(first.display_time(0.5) > first.display_time(0.1) + 0.3, "first half plays normally"); assert!((second.display_time(0.1) - second.display_time(0.9)).abs() < 1e-9, "second half is constant");
    row_err(&s, "freeze_frame", json!({"clip_id": c, "at": 1.0, "hold_from_here": true}), Some("strictly inside"));
}

fn frame_bytes(ss: &Session, t: f64) -> Vec<f32> { render::render_frame(&ss.project, t, &render::Cache::new()).unwrap().d.clone() }
#[test] fn render_after_remove_light_equals_a_project_that_never_had_the_light() {
    let (mut with, _t1, _t2, c) = one_clip(); with.push(("set_relight", json!({"clip_id": c})));
    let never = fresh(&with); let mut had = { let mut w = with.clone(); w.push(("set_light", json!({"id": "key", "kind": "point", "pos": [100, 50, 80], "intensity": 2.0}))); fresh(&w) };
    call(&mut had, "remove_light", json!({"id": "key"}));
    for t in [0.1, 1.5, 2.5] { assert_eq!(frame_bytes(&had, t), frame_bytes(&never, t), "stale light state visible at t={t}"); }
}
#[test] fn deleting_a_matte_source_clears_the_reference_reports_it_and_renders_as_unmatted() {
    let (s, c, m) = matte_setup(); let mut ss = fresh(&s); let orig = pj(&ss); let orig_frames: Vec<_> = [0.1, 1.5, 2.5].iter().map(|t| frame_bytes(&ss, *t)).collect();
    let res = call(&mut ss, "delete_clip", json!({"clip_id": m}));
    assert_eq!(res["cleared_refs"], json!([{"clip_id": c, "field": "mask.matte.source", "removed_id": m}]));
    assert!(clip(&pj(&ss), &c)["mask"]["matte"].is_null()); assert!(ss.project.dangling_refs().is_empty());
    // same project built without ever having a matte (the matte clip is gone in both)
    let (mut s_nm, t1, _t2, _c2) = one_clip(); let _ = t1; s_nm.push(("noop_marker", json!({}))); s_nm.pop();
    let mut plain = fresh(&s); call(&mut plain, "remove_track_matte", json!({"clip_id": c})); call(&mut plain, "delete_clip", json!({"clip_id": m}));
    for t in [0.1, 1.5, 2.5] { assert_eq!(frame_bytes(&ss, t), frame_bytes(&plain, t), "cleared matte must render exactly like a clip with no matte (t={t})"); }
    call(&mut ss, "undo", json!({})); assert_eq!(pj(&ss), orig, "undo restores the matte and the source clip"); assert!(ss.project.dangling_refs().is_empty());
    for (i, t) in [0.1, 1.5, 2.5].iter().enumerate() { assert_eq!(frame_bytes(&ss, *t), orig_frames[i], "render after undo equals the original"); }
}
#[test] fn deleting_a_mask_reference_clip_clears_ref_clip_and_ripple_delete_does_too() {
    let (mut s2, _t1, _t2, c2) = one_clip(); let t1b = { let ss = fresh(&s2); pj(&ss)["tracks"][0]["id"].as_str().unwrap().to_string() };
    s2.push(("add_shape", json!({"track_id": t1b, "shape": "ellipse", "width": 30, "height": 30, "fill": [1, 1, 1, 1], "start": 1.0, "duration": 2.0})));
    let r = { let ss = fresh(&s2); pj(&ss)["tracks"][0]["clips"][1]["id"].as_str().unwrap().to_string() }; s2.push(("add_mask", json!({"clip_id": c2, "kind": "ellipse", "ref_clip": r})));
    for tool in ["delete_clip", "ripple_delete"] {
        let mut ss = fresh(&s2); let orig = pj(&ss); let res = call(&mut ss, tool, json!({"clip_id": r}));
        let cr = res["cleared_refs"].as_array().unwrap_or_else(|| panic!("{tool}: no cleared_refs in {res}")); assert_eq!(cr.len(), 1); assert_eq!(cr[0]["removed_id"], r.as_str()); assert!(cr[0]["field"].as_str().unwrap().ends_with(".ref_clip"));
        assert!(ss.project.dangling_refs().is_empty()); renders_ok(&ss);
        call(&mut ss, "undo", json!({})); assert_eq!(pj(&ss), orig); assert!(ss.project.dangling_refs().is_empty());
    }
}
#[test] fn deleting_the_clip_an_emitter_spawns_on_or_collides_with_clears_those_fields() {
    let (mut s, t1, _t2, _c) = one_clip();
    s.push(("add_shape", json!({"track_id": t1, "shape": "ellipse", "width": 30, "height": 30, "fill": [1, 1, 1, 1], "start": 1.0, "duration": 2.0})));
    let r = { let ss = fresh(&s); pj(&ss)["tracks"][0]["clips"][1]["id"].as_str().unwrap().to_string() };
    s.push(("add_emitter", json!({"track_id": t1, "start": 1.0, "duration": 2.0, "config": {"shape": "layer", "emit_clip": r, "colliders": [{"kind": "layer", "clip_id": r}]}})));
    let mut ss = fresh(&s); let orig = pj(&ss); assert!(ss.project.dangling_refs().is_empty());
    let res = call(&mut ss, "delete_clip", json!({"clip_id": r})); let cr = res["cleared_refs"].as_array().unwrap(); assert_eq!(cr.len(), 2, "{res}");
    let fields: Vec<&str> = cr.iter().map(|x| x["field"].as_str().unwrap()).collect(); assert!(fields.contains(&"source.emit_clip") && fields.contains(&"source.colliders.0.clip_id"), "{fields:?}");
    assert!(ss.project.dangling_refs().is_empty()); renders_ok(&ss);
    call(&mut ss, "undo", json!({})); assert_eq!(pj(&ss), orig);
}
#[test] fn refs_inside_a_precomp_are_found_and_cleared() {
    let (s, c, m) = matte_setup(); let mut ss = fresh(&s);
    // move the matted clip into a precomp that sits on the same track; its matte source stays at the top level
    let mut g = ss.project.find_clip(&c).unwrap().clone(); g.id = "clip9000".into(); let inner = ss.project.tracks[0].clone();
    let mut it = inner.clone(); it.clips = vec![std::sync::Arc::new(ss.project.find_clip(&c).unwrap().clone())]; g.mask = None; g.source = kimo_core::model::Source::Precomp { sequence_id: None, tracks: vec![it], overrides: Default::default() };
    ss.project.tracks[0].clips.retain(|x| x.id != c); ss.project.tracks[0].clips.push(std::sync::Arc::new(g));
    assert!(ss.project.dangling_refs().is_empty(), "nested ref to a live top-level clip is fine");
    let res = call(&mut ss, "delete_clip", json!({"clip_id": m})); assert_eq!(res["cleared_refs"].as_array().unwrap().len(), 1, "{res}"); assert!(ss.project.dangling_refs().is_empty());
}
fn scoped_setup() -> (Vec<Step<'static>>, String) {
    let (mut s, _t1, _t2, c) = one_clip(); s.push(("create_shared_grade_graph", json!({"id": "warm"}))); s.push(("bind_shared_grade_graphs", json!({"clip_id": c, "graphs": ["warm"]}))); (s, c)
}
#[test] fn deleting_a_clip_with_a_shared_grade_binding_succeeds_and_clears_it() {
    let (s, c) = scoped_setup(); let mut ss = fresh(&s); let orig = pj(&ss);
    let res = dispatch(&mut ss, "delete_clip", &json!({"clip_id": c})).unwrap_or_else(|e| panic!("delete_clip of a grade-bound clip failed: {e}"));
    assert!(res["cleared_refs"].as_array().unwrap().iter().any(|x| x["field"] == "grade_scopes.clip_bindings"), "{res}");
    assert!(ss.project.dangling_refs().is_empty()); assert!(ss.project.grade_scopes.graphs.contains_key("warm"), "the shared graph itself stays");
    call(&mut ss, "undo", json!({})); assert_eq!(pj(&ss), orig);
}
#[test] fn duplicate_of_a_grade_bound_clip_keeps_the_binding() {
    let (s, c) = scoped_setup();
    row(&s, "duplicate_clip", json!({"clip_id": c, "start": 6.0}), |res, _b, a| { let nid = res["clip_id"].as_str().unwrap(); assert_eq!(a["grade_scopes"]["clip_bindings"][nid], json!(["warm"])); });
}
#[test] fn v1_project_has_no_dangling_refs() {
    let mut ss = Session::new(); call(&mut ss, "load_project", json!({"path": concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/data/v1_project.kimo")}));
    assert!(ss.project.dangling_refs().is_empty(), "{:?}", ss.project.dangling_refs());
}
#[test] fn find_clip_does_not_reach_precomp_children_while_flat_clips_does() {
    // PINNED CURRENT BEHAVIOUR (a finding): lookups by id used by tools see only top-level clips; render and Scopes::validate see nested ones too.
    let (s, c, _m) = matte_setup(); let mut ss = fresh(&s);
    let mut g = ss.project.find_clip(&c).unwrap().clone(); g.id = "clip9000".into(); let mut it = ss.project.tracks[0].clone(); it.clips = vec![std::sync::Arc::new(ss.project.find_clip(&c).unwrap().clone())];
    g.source = kimo_core::model::Source::Precomp { sequence_id: None, tracks: vec![it], overrides: Default::default() }; ss.project.tracks[0].clips.retain(|x| x.id != c); ss.project.tracks[0].clips.push(std::sync::Arc::new(g));
    assert!(ss.project.find_clip(&c).is_none() && ss.project.find_clip_mut(&c).is_none(), "tool lookups do not reach nested clips");
    assert!(render::flat_clips(&ss.project.tracks, 0.0).iter().any(|x| x.id == c), "render/validation do see them");
}
#[test] fn remove_mask_layer_with_a_ref_clip_leaves_no_dangling_ref_and_renders_like_never_had_it() {
    let (mut s, t1, _t2, c) = one_clip();
    s.push(("add_shape", json!({"track_id": t1, "shape": "ellipse", "width": 30, "height": 30, "fill": [1, 1, 1, 1], "start": 1.0, "duration": 2.0})));
    let r = { let ss = fresh(&s); pj(&ss)["tracks"][0]["clips"][1]["id"].as_str().unwrap().to_string() };
    let never = fresh(&s); let mut s2 = s.clone(); s2.push(("add_mask", json!({"clip_id": c, "kind": "ellipse", "ref_clip": r})));
    let mid = { let ss = fresh(&s2); clip(&pj(&ss), &c)["mask"]["layers"][0]["id"].as_str().unwrap().to_string() };
    let ss = row(&s2, "remove_mask_layer", json!({"clip_id": c, "mask_id": mid}), |_r, _b, a| assert!(clip(a, &c)["mask"]["layers"].as_array().map(|l| l.is_empty()).unwrap_or(true)));
    for t in [0.1, 1.5, 2.5] { assert_eq!(frame_bytes(&ss, t), frame_bytes(&never, t), "stale mask layer visible at t={t}"); }
}
#[test] fn set_track_locks_names_and_reorders() {
    let (s, t1, t2, c) = one_clip();
    row(&s, "set_track", json!({"track_id": t1, "name": "Main"}), |_r, b, a| { assert_ne!(b, a); assert_eq!(a["tracks"][0]["name"], "Main"); });
    row(&s, "set_track", json!({"track_id": t1, "locked": true}), |_r, _b, a| assert_eq!(a["tracks"][0]["locked"], true));
    let mut ss = fresh(&s); call(&mut ss, "set_track", json!({"track_id": t1, "locked": true}));
    assert!(dispatch(&mut ss, "ripple_delete", &json!({"clip_id": c})).unwrap_err().contains("locked"), "the edit.rs tools honour the lock");

    row(&s, "set_track", json!({"track_id": t2, "index": 0}), |_r, _b, a| assert_eq!(a["tracks"][0]["id"], t2.as_str()));
    row_err(&s, "set_track", json!({"track_id": "nope", "locked": true}), Some("no such track"));
}
#[test] fn remove_silence_cuts_extracts_ranges_and_closes_the_gap() {
    let (s, t1, _t2, _c) = one_clip(); // one clip 1.0..3.0
    let ss = row(&s, "remove_silence_cuts", json!({"track_id": t1, "ranges": [[1.5, 2.0]]}), |_r, b, a| { assert_ne!(b, a); assert!(clips(a).len() >= 2, "the clip is cut around the range"); });
    let d = ss.project.duration(); assert!((d - 2.5).abs() < 1e-6, "0.5 s extracted from a clip ending at 3.0 leaves 2.5, got {d}");
    row_err(&s, "remove_silence_cuts", json!({"track_id": "nope", "ranges": [[1.0, 1.5]]}), None);
}
#[test] fn set_camera_sets_base_values_and_validates() {
    let (s, _t1, _t2, _c) = one_clip();
    row(&s, "set_camera", json!({"cam_z": 120.0, "cam_fov": 60.0}), |_r, b, a| { assert_ne!(b, a); assert_eq!(a["camera"]["cam_z"]["base"], 120.0); assert_eq!(a["camera"]["cam_fov"]["base"], 60.0); });
    row_err(&s, "set_camera", json!({"cam_fov": 3.0}), Some("5..170")); row_err(&s, "set_camera", json!({"cam_fov": 171.0}), Some("5..170"));
}
#[test] fn add_counter_and_prompt_box_add_clips_and_survive_undo() {
    let (s, t1, _t2, _c) = one_clip(); std::env::set_var("KIMO_FONTS", concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fonts")); assert!(std::path::Path::new(&kimo_core::text::resolve_font("Montserrat")).ends_with("tests/fonts/Montserrat-Var.ttf"), "text test needs tests/fonts/Montserrat-Var.ttf, no silent system-font fallback");
    let ss = row(&s, "add_counter", json!({"track_id": t1, "start": 0.0, "duration": 1.0, "from": 0, "to": 100, "prefix": "$"}), |_r, b, a| assert!(clips(a).len() > clips(b).len(), "counter adds clips"));
    renders_ok(&ss);
    let ss = row(&s, "add_prompt_box", json!({"track_id": t1, "start": 0.0, "duration": 2.0, "text": "make it pop"}), |_r, b, a| assert!(clips(a).len() > clips(b).len(), "prompt box adds clips"));
    renders_ok(&ss);
    row_err(&s, "add_counter", json!({"track_id": "nope", "start": 0.0, "duration": 1.0}), None);
}
#[test] fn add_counter_is_one_clip_that_counts_up() {
    let mut ss = kimo_core::commands::Session::new();
    let t = kimo_core::commands::dispatch(&mut ss, "add_track", &json!({})).unwrap()["track_id"].as_str().unwrap().to_string();
    let r = kimo_core::commands::dispatch(&mut ss, "add_counter", &json!({"track_id": t, "start": 1.0, "duration": 1.0, "hold": 0.5, "from": 0, "to": 1500, "prefix": "$", "grouping": "western"})).unwrap();
    assert_eq!(r["clip_ids"].as_array().unwrap().len(), 1, "one clip, not one per frame: {r}");
    let c = ss.project.tracks[0].clips[0].clone();
    let kimo_core::model::Source::Text { text, .. } = &c.source else { panic!("a text clip") };
    let at = |g: f64| kimo_core::render::dyn_text(text, g, ss.project.fps);
    assert_eq!(at(1.0), "$0"); assert_eq!(at(2.0), "$1,500"); assert_eq!(at(2.4), "$1,500", "holds the final value");
    let mid: f64 = at(1.3).trim_start_matches('$').replace(',', "").parse().unwrap(); assert!(mid > 0.0 && mid < 1500.0, "rolling at 1.3 s: {mid}");
    assert!((c.start - 1.0).abs() < 1e-9 && (c.duration - 1.5).abs() < 1e-9, "on screen for the roll and the hold");
}
#[test] fn set_text_can_remove_an_outline_and_restyle() {
    let mut ss = Session::new();
    let t = dispatch(&mut ss, "add_track", &json!({})).unwrap()["track_id"].as_str().unwrap().to_string();
    let id = dispatch(&mut ss, "add_text", &json!({"track_id": t, "text": "Hi", "start": 0.0, "duration": 1.0, "stroke_width": 6.0})).unwrap()["clip_id"].as_str().unwrap().to_string();
    dispatch(&mut ss, "set_text", &json!({"clip_id": id, "stroke_width": 0, "letter_spacing": 4, "font": "Inter", "shadow": 3, "align": "left"})).unwrap();
    let kimo_core::model::Source::Text { stroke_width, letter_spacing, font, shadow, align, .. } = &ss.project.find_clip(&id).unwrap().source else { panic!() };
    assert_eq!((*stroke_width, *letter_spacing, font.as_str(), *shadow, align.as_str()), (0.0, 4.0, "Inter", 3.0, "left"));
    assert!(dispatch(&mut ss, "set_text", &json!({"clip_id": id, "stroke_width": -1})).is_err(), "a negative outline is refused");
    assert!(dispatch(&mut ss, "set_text", &json!({"clip_id": id, "align": "middle"})).is_err());
}
#[test] fn add_title_moves_as_a_whole() {
    let mut ss = Session::new(); dispatch(&mut ss, "project_set", &json!({"width": 1280, "height": 720, "fps": 30})).unwrap();
    let t = dispatch(&mut ss, "add_track", &json!({})).unwrap()["track_id"].as_str().unwrap().to_string();
    dispatch(&mut ss, "add_title", &json!({"track_id": t, "style": "lower_third", "text": "Alex", "subtitle": "Coach"})).unwrap();
    let before: Vec<(f64, f64)> = ss.project.tracks[0].clips.iter().map(|c| (c.props["x"].base, c.props["y"].base)).collect();
    let t2 = dispatch(&mut ss, "add_track", &json!({})).unwrap()["track_id"].as_str().unwrap().to_string();
    dispatch(&mut ss, "add_title", &json!({"track_id": t2, "style": "lower_third", "text": "Alex", "subtitle": "Coach", "x": 40, "y": -30})).unwrap();
    let after: Vec<(f64, f64)> = ss.project.tracks[1].clips.iter().map(|c| (c.props["x"].base, c.props["y"].base)).collect();
    assert_eq!(before.len(), after.len());
    for (b, a) in before.iter().zip(&after) { assert!((a.0 - b.0 - 40.0).abs() < 1e-9 && (a.1 - b.1 + 30.0).abs() < 1e-9, "{b:?} -> {a:?}"); }
}
#[test] fn text_to_shapes_makes_one_path_per_letter_where_the_text_was() {
    let mut ss = Session::new(); dispatch(&mut ss, "project_set", &json!({"width": 640, "height": 360, "fps": 30})).unwrap();
    let t = dispatch(&mut ss, "add_track", &json!({})).unwrap()["track_id"].as_str().unwrap().to_string();
    // A test-owned copy of the production font: no host fonts, alias races
    // or CWD dependencies. Replacing the backing file after the raster is
    // drawn must not make the vectorizer mix old glyph IDs with a new face.
    struct FontFile(std::path::PathBuf);
    impl Drop for FontFile { fn drop(&mut self){let _=std::fs::remove_file(&self.0);} }
    let font=FontFile(std::env::temp_dir().join(format!("kimo-glyph-oracle-{}-{}.ttf",std::process::id(),std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos())));
    std::fs::copy(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fonts/Montserrat-Var.ttf"),&font.0).unwrap();
    assert!(!kimo_core::text::resolve_font_info(font.0.to_str().unwrap()).1);
    let id = dispatch(&mut ss, "add_text", &json!({"track_id": t, "text": "Hi o", "start": 0.0, "duration": 2.0, "font": font.0, "size": 80})).unwrap()["clip_id"].as_str().unwrap().to_string();
    let before = render::render_frame(&ss.project, 1.0, &render::Cache::new()).unwrap();
    std::fs::write(&font.0,b"replacement font not yet available").unwrap();
    let r = dispatch(&mut ss, "text_to_shapes", &json!({"clip_id": id})).unwrap();
    assert_eq!(r["glyphs"], 3, "H, i, o (the space has no outline): {r}");
    assert!(ss.project.find_clip(&id).is_none(), "the text clip is replaced");
    let after = render::render_frame(&ss.project, 1.0, &render::Cache::new()).unwrap();
    let ink = |f: &kimo_core::effects::Frame| -> Vec<bool> { (0..f.w * f.h).map(|i| f.d[i * 4 + 3] > 0.5 && f.d[i * 4] > 0.5).collect() };
    let (a, b) = (ink(&before), ink(&after)); let both = a.iter().zip(&b).filter(|(x, y)| **x && **y).count(); let either = a.iter().zip(&b).filter(|(x, y)| **x || **y).count();
    assert!(either > 500 && both as f64 / either as f64 > 0.9, "the shapes cover the same pixels as the text: IoU {}", both as f64 / either as f64);
    let id2 = dispatch(&mut ss, "add_text", &json!({"track_id": t, "text": "ab", "start": 3.0, "duration": 2.0, "size": 60})).unwrap()["clip_id"].as_str().unwrap().to_string();
    let r = dispatch(&mut ss, "text_to_shapes", &json!({"clip_id": id2, "draw_on": 0.6})).unwrap();
    let c = ss.project.find_clip(r["clip_ids"][0].as_str().unwrap()).unwrap();
    assert!(c.effects.iter().any(|e| e.kind == "shape_trim"), "draw-on traces with a trim");
}
#[test] fn a_transition_between_clips_on_one_track_makes_its_own_overlap() {
    let mut ss = Session::new(); dispatch(&mut ss, "project_set", &json!({"width": 320, "height": 180, "fps": 30})).unwrap();
    let t = dispatch(&mut ss, "add_track", &json!({})).unwrap()["track_id"].as_str().unwrap().to_string();
    let a = dispatch(&mut ss, "add_clip", &json!({"track_id": t, "source_type": "solid", "color": [1, 0, 0], "start": 0.0, "duration": 2.0})).unwrap()["clip_id"].as_str().unwrap().to_string();
    let b = dispatch(&mut ss, "add_clip", &json!({"track_id": t, "source_type": "solid", "color": [0, 0, 1], "start": 2.0, "duration": 2.0})).unwrap()["clip_id"].as_str().unwrap().to_string();
    let r = dispatch(&mut ss, "add_transition", &json!({"clip_id": b, "kind": "crossfade", "duration": 1.0})).unwrap();
    assert!(r["same_track"].is_object(), "{r}");
    assert!((ss.project.find_clip(&a).unwrap().duration - 3.0).abs() < 1e-9, "the outgoing clip plays on under the incoming one");
    assert!((ss.project.find_clip(&b).unwrap().start - 2.0).abs() < 1e-9, "the cut stays where it was");
    let f = render::render_frame(&ss.project, 2.5, &render::Cache::new()).unwrap(); let i = (90 * 320 + 160) * 4;
    assert!(f.d[i] > 0.15 && f.d[i + 2] > 0.15, "halfway through, red and blue are mixed: {:?}", &f.d[i..i + 3]);
}
#[test] fn source_text_keyframes_change_one_clip() {
    let mut ss = Session::new();
    let t = dispatch(&mut ss, "add_track", &json!({})).unwrap()["track_id"].as_str().unwrap().to_string();
    let id = dispatch(&mut ss, "add_text", &json!({"track_id": t, "text": "Ready", "start": 0.0, "duration": 3.0})).unwrap()["clip_id"].as_str().unwrap().to_string();
    dispatch(&mut ss, "set_text_keyframes", &json!({"clip_id": id, "keys": [{"time": 1.0, "text": "Set"}, {"time": 2.0, "text": "Go"}]})).unwrap();
    let c = ss.project.find_clip(&id).unwrap();
    assert_eq!((render::text_at(c, "Ready", 0.5), render::text_at(c, "Ready", 1.0), render::text_at(c, "Ready", 2.7)), ("Ready", "Set", "Go"));
}
#[test] fn tabular_figures_give_digits_one_width_and_axes_are_stored() {
    let mut fx = kimo_core::model::TextFx::default();
    let w = |fx: &kimo_core::model::TextFx, t: &str| kimo_core::text::measure_text(t, "Inter", 80.0, 0.0, 600.0, "left", 1000.0, 300.0, Some(fx)).unwrap().width;
    assert!((w(&fx, "1111") - w(&fx, "8888")).abs() > 1.0, "proportional digits differ");
    fx.tabular = true; assert!((w(&fx, "1111") - w(&fx, "8888")).abs() < 0.5, "tabular digits match: {} vs {}", w(&fx, "1111"), w(&fx, "8888"));
    let mut ss = Session::new(); let t = dispatch(&mut ss, "add_track", &json!({})).unwrap()["track_id"].as_str().unwrap().to_string();
    let id = dispatch(&mut ss, "add_text", &json!({"track_id": t, "text": "12", "start": 0.0, "duration": 1.0})).unwrap()["clip_id"].as_str().unwrap().to_string();
    dispatch(&mut ss, "set_font_axes", &json!({"clip_id": id, "axes": {"wdth": [{"time": 0, "value": 75}, {"time": 1, "value": 125}]}, "tabular": true})).unwrap();
    let fx = ss.project.find_clip(&id).unwrap().text_fx.clone().unwrap(); assert!(fx.tabular && fx.axes["wdth"].keys.len() == 2);
    assert!(dispatch(&mut ss, "set_font_axes", &json!({"clip_id": id, "axes": {"width": 1}})).is_err(), "axis tags are 4 letters");
}
#[test] fn key_velocity_shapes_the_curve_and_copies_across() {
    let mut ss = Session::new(); let t = dispatch(&mut ss, "add_track", &json!({})).unwrap()["track_id"].as_str().unwrap().to_string();
    let id = dispatch(&mut ss, "add_clip", &json!({"track_id": t, "source_type": "solid", "color": [1, 1, 1], "start": 0.0, "duration": 2.0})).unwrap()["clip_id"].as_str().unwrap().to_string();
    for (p, v0, v1) in [("x", 0.0, 100.0), ("y", 0.0, -50.0)] { dispatch(&mut ss, "set_keyframe", &json!({"clip_id": id, "property": p, "time": 0.0, "value": v0})).unwrap(); dispatch(&mut ss, "set_keyframe", &json!({"clip_id": id, "property": p, "time": 1.0, "value": v1})).unwrap(); }
    let lin = ss.project.find_clip(&id).unwrap().props["x"].at(0.2);
    dispatch(&mut ss, "set_key_velocity", &json!({"clip_id": id, "property": "x", "time": 0.0, "out_speed": 0, "out_influence": 75})).unwrap();
    let eased = ss.project.find_clip(&id).unwrap().props["x"].at(0.2); assert!(eased < lin * 0.7, "a slow start: {eased} vs linear {lin}");
    dispatch(&mut ss, "copy_ease", &json!({"clip_id": id, "property": "x", "to": [{"property": "y"}]})).unwrap();
    let (x, y) = { let c = ss.project.find_clip(&id).unwrap(); (c.props["x"].at(0.2) / 100.0, c.props["y"].at(0.2) / -50.0) };
    assert!((x - y).abs() < 0.02, "y moves with the same feel as x: {x} vs {y}");
    let g = dispatch(&mut ss, "key_graph", &json!({"clip_id": id, "property": "x"})).unwrap(); assert!(g["graph"].as_array().unwrap().len() > 10);
}
#[test] fn add_sfx_synthesizes_and_places_a_sound() {
    let mut ss = Session::new();
    let r = dispatch(&mut ss, "add_sfx", &json!({"kind": "whoosh", "at": [1.0, 3.0]})).unwrap();
    assert_eq!(r["placed"], 2, "{r}");
    let c = ss.project.find_clip(r["clip_ids"][0].as_str().unwrap()).unwrap(); assert!((c.start - (1.0 - 0.8 * 0.55)).abs() < 1e-3, "a whoosh peaks on its mark: starts at {}", c.start);
    let r = dispatch(&mut ss, "add_sfx", &json!({"kind": "riser", "at": 4.0, "duration": 2.0})).unwrap();
    let c = ss.project.find_clip(r["clip_ids"][0].as_str().unwrap()).unwrap(); assert!((c.start + c.duration - 4.0).abs() < 1e-3, "a riser ends on its mark");
    assert!(dispatch(&mut ss, "add_sfx", &json!({"kind": "laser", "at": 1.0})).is_err());
}
fn text_scene(text: &str) -> (Session, String) {
    let mut ss = Session::new(); dispatch(&mut ss, "project_set", &json!({"width": 480, "height": 270, "fps": 30})).unwrap();
    let t = dispatch(&mut ss, "add_track", &json!({})).unwrap()["track_id"].as_str().unwrap().to_string();
    let id = dispatch(&mut ss, "add_text", &json!({"track_id": t, "text": text, "start": 0.0, "duration": 2.0, "font": "Inter", "size": 70, "color": [1, 1, 1]})).unwrap()["clip_id"].as_str().unwrap().to_string();
    (ss, id)
}
fn frame(ss: &Session, t: f64) -> kimo_core::effects::Frame { render::render_frame(&ss.project, t, &render::Cache::new()).unwrap() }
fn count(f: &kimo_core::effects::Frame, pred: &dyn Fn(f32, f32, f32) -> bool) -> usize { (0..f.w * f.h).filter(|&i| f.d[i * 4 + 3] > 0.5 && pred(f.d[i * 4], f.d[i * 4 + 1], f.d[i * 4 + 2])).count() }
#[test] fn shading_layers_draw_an_outline_behind_the_fill() {
    let (mut ss, id) = text_scene("Hi");
    let plain = count(&frame(&ss, 1.0), &|r, g, b| r > 0.5 && g > 0.5 && b > 0.5);
    dispatch(&mut ss, "set_text_layers", &json!({"clip_id": id, "layers": [{"kind": "outline", "color": [1, 0, 0], "width": 6}, {"kind": "fill", "color": [1, 1, 1]}]})).unwrap();
    let f = frame(&ss, 1.0); let red = count(&f, &|r, g, b| r > 0.8 && g < 0.2 && b < 0.2); let white = count(&f, &|r, g, b| r > 0.5 && g > 0.5 && b > 0.5);
    assert!(red > 200, "a red outline around the letters: {red} px"); assert!((white as f64 - plain as f64).abs() < plain as f64 * 0.15, "the white fill is unchanged on top: {white} vs {plain}");
    assert!(dispatch(&mut ss, "set_text_layers", &json!({"clip_id": id, "layers": [{"kind": "bevel", "color": [1, 1, 1]}]})).is_err());
}
#[test] fn a_style_run_colours_one_word_and_superscript_shrinks() {
    let (mut ss, id) = text_scene("red and white");
    dispatch(&mut ss, "set_text_runs", &json!({"clip_id": id, "runs": [{"match": "red", "color": [1, 0, 0]}]})).unwrap();
    let f = frame(&ss, 1.0); let red = count(&f, &|r, g, b| r > 0.8 && g < 0.2 && b < 0.2); let white = count(&f, &|r, g, b| r > 0.8 && g > 0.8 && b > 0.8);
    assert!(red > 100 && white > red, "one word red, the rest white: red {red}, white {white}");
    let (mut s2, id2) = text_scene("x2"); let before = count(&frame(&s2, 1.0), &|r, _, _| r > 0.5);
    dispatch(&mut s2, "set_text_runs", &json!({"clip_id": id2, "runs": [{"from": 1, "to": 2, "script": "super"}]})).unwrap();
    let after = count(&frame(&s2, 1.0), &|r, _, _| r > 0.5); assert!(after < before, "the superscript 2 is smaller: {after} vs {before}");
}
#[test] fn character_offset_decodes_letters_and_bad_expressions_are_refused() {
    let (mut a, ida) = text_scene("ABC"); let plain = frame(&a, 1.0);
    let an = dispatch(&mut a, "add_text_animator", &json!({"clip_id": ida, "unit": "char"})).unwrap();
    let aid = an["animator_id"].as_str().unwrap().to_string();
    let differs = |x: &kimo_core::effects::Frame, y: &kimo_core::effects::Frame| x.d.iter().zip(&y.d).filter(|(p, q)| (*p - *q).abs() > 0.02).count();
    dispatch(&mut a, "set_animator_selectors", &json!({"clip_id": ida, "animator_id": aid, "char_offset": 26})).unwrap();
    assert_eq!(differs(&frame(&a, 1.0), &plain), 0, "26 steps wrap the alphabet back to ABC");
    dispatch(&mut a, "set_animator_selectors", &json!({"clip_id": ida, "animator_id": aid, "char_offset": 1})).unwrap();
    assert!(differs(&frame(&a, 1.0), &plain) > 200, "one step changes the letters");
    assert!(dispatch(&mut a, "set_animator_selectors", &json!({"clip_id": ida, "animator_id": aid, "expr": "i +"})).is_err());
    dispatch(&mut a, "set_animator_selectors", &json!({"clip_id": ida, "animator_id": aid, "expr": "smoothstep(0, 1, t*2 - i/n)", "selectors": [{"mode": "intersect", "start": 0, "end": 0.5}]})).unwrap();
}
#[test] fn extruded_text_draws_lit_letters_and_dissolve_adds_particles() {
    let mut ss = Session::new(); dispatch(&mut ss, "project_set", &json!({"width": 480, "height": 270, "fps": 30, "render_quality": "current"})).unwrap();
    let r = dispatch(&mut ss, "add_text3d", &json!({"text": "Hi", "start": 0.0, "duration": 2.0, "per_char": "flip"})).unwrap();
    assert_eq!(r["letters"], 2, "{r}"); assert!(r["triangles"].as_u64().unwrap() > 20);
    // A fixed absolute pixel count assumes a particular bundled/fallback
    // font. Compare the actual authored contours against independent raster
    // coverage, and prove both letters are lit after their flip settles.
    let size=270.0*0.16; let depth=size*0.22;
    let mut fx=kimo_core::model::TextFx::default(); fx.weight=800.;
    let glyphs=kimo_core::text::glyph_contours("Hi","Inter",size,0.,800.,"center",480.,270.,Some(&fx)).unwrap();
    assert_eq!(glyphs.len(),2);
    let focal=135./25f64.to_radians().tan();
    let scale=focal/(focal-depth/2.);
    let f=render::render_frame_opts(&ss.project,1.5,&render::Cache::new(),true).unwrap();
    for (letter, contours) in glyphs {
        let signed_area=|p:&Vec<[f64;2]>| p.iter().zip(p.iter().cycle().skip(1)).take(p.len()).map(|(a,b)|a[0]*b[1]-a[1]*b[0]).sum::<f64>()/2.;
        let expected=contours.iter().map(signed_area).sum::<f64>().abs()*scale*scale;
        assert!(expected>30.,"{letter}: fixture has a real outline");
        let lo=contours.iter().flatten().map(|p|p[0]).fold(f64::MAX,f64::min);
        let hi=contours.iter().flatten().map(|p|p[0]).fold(f64::MIN,f64::max);
        // Front plane is nearest. The narrow extrusion walls can add small
        // coverage as projected depth varies; allow a bounded envelope.
        let x0=(240.+lo*scale).floor().max(0.) as usize;
        let x1=(240.+hi*scale).ceil().min(f.w as f64) as usize;
        let mut coverage=0f64;let mut lit=0usize;
        for y in 0..f.h {for x in x0..x1 {let i=(y*f.w+x)*4;
            coverage+=f64::from(f.d[i+3]);
            if f.d[i+3]>0.5 && f.d[i..i+3].iter().sum::<f32>()>0.6 {lit+=1;}
        }}
        assert!((0.85*expected..=1.25*expected).contains(&coverage),"{letter}: projected outline {expected:.1} px², raster coverage {coverage:.1}");
        assert!(lit as f64>0.6*expected,"{letter}: {lit} lit pixels versus expected outline {expected:.1}");
    }
    let (mut s2, id) = text_scene("Bye"); let d = dispatch(&mut s2, "text_dissolve", &json!({"clip_id": id, "at": 0.5})).unwrap();
    assert!(d["track_id"].is_string(), "{d}"); assert!(s2.project.find_clip(&id).unwrap().props["opacity"].at(1.9) < 0.1, "the text fades out");
}
#[test] fn a_3d_scene_keeps_its_size_with_supersampling() {
    let width = |ssaa: u64| { let mut ss = Session::new(); dispatch(&mut ss, "project_set", &json!({"width": 480, "height": 270, "fps": 30, "render_quality": "current"})).unwrap();
        let t = dispatch(&mut ss, "add_track", &json!({})).unwrap()["track_id"].as_str().unwrap().to_string();
        dispatch(&mut ss, "add_scene3d", &json!({"track_id": t, "start": 0.0, "duration": 1.0, "config": {"ssaa": ssaa, "objects": [{"kind": "box", "size": [100, 100, 1], "color": [1, 1, 1], "flat": true}], "lights": [{"kind": "directional", "dir": [0, 0, 1]}], "ambient": [0.5, 0.5, 0.5]}})).unwrap();
        let f = frame(&ss, 0.5); let xs: Vec<usize> = (0..f.w * f.h).filter(|&i| f.d[i * 4 + 3] > 0.5 && f.d[i * 4] > 0.15).map(|i| i % f.w).collect(); xs.iter().max().unwrap() - xs.iter().min().unwrap() + 1 };
    let (a, b) = (width(1), width(2)); assert!((a as i64 - 100).abs() <= 2 && (b as i64 - a as i64).abs() <= 2, "a 100-unit box is 100 px with or without supersampling: {a} / {b}");
}
#[test] fn get_scopes_is_read_only_and_reports_stats() {
    let (s, _t1, _t2, _c) = one_clip(); let mut ss = fresh(&s); let before = pj(&ss);
    let r = call(&mut ss, "get_scopes", json!({"time": 1.5})); assert_eq!(pj(&ss), before, "read-only"); assert!(r.is_object() && !r.as_object().unwrap().is_empty(), "{r}");
    eprintln!("get_scopes keys: {:?}", r.as_object().unwrap().keys().collect::<Vec<_>>());
}
#[test] fn a_locked_track_blocks_every_tool_that_would_change_its_clips() {
    let (s, t1, t2, c) = one_clip();
    let cases: Vec<(&str, Value)> = vec![
        ("move_clip", json!({"clip_id": c, "start": 0.5})), ("delete_clip", json!({"clip_id": c})), ("trim_clip", json!({"clip_id": c, "duration": 1.0})),
        ("set_property", json!({"clip_id": c, "property": "opacity", "value": 0.5})), ("add_effect", json!({"clip_id": c, "kind": "blur", "params": {"radius": 3}})),
        ("set_keyframe", json!({"clip_id": c, "property": "opacity", "time": 0.5, "value": 0.2})), ("duplicate_clip", json!({"clip_id": c, "start": 5.0})),
        ("split_clip", json!({"clip_id": c, "at": 2.0})), ("add_shape", json!({"track_id": t1, "shape": "rect", "width": 10, "height": 10, "fill": [1, 1, 1, 1], "start": 4.0, "duration": 1.0})),
        ("add_mask", json!({"clip_id": c, "kind": "ellipse"})),
    ];
    for (tool, args) in cases {
        let mut ss = fresh(&s); call(&mut ss, "set_track", json!({"track_id": t1, "locked": true})); let before = pj(&ss); let depth = ss.undo.len();
        let e = dispatch(&mut ss, tool, &args).expect_err(&format!("{tool} must be blocked on a locked track")); assert!(e.contains("locked"), "{tool}: {e}");
        assert_eq!(pj(&ss), before, "{tool}: project must be byte-identical after a blocked call"); assert_eq!(ss.undo.len(), depth, "{tool}: undo stack unchanged");
        call(&mut ss, "set_track", json!({"track_id": t1, "locked": false})); dispatch(&mut ss, tool, &args).unwrap_or_else(|e| panic!("{tool} after unlock: {e}"));
    }
    // other tracks are unaffected, reads and renders on locked tracks work
    let mut ss = fresh(&s); call(&mut ss, "set_track", json!({"track_id": t1, "locked": true}));
    call(&mut ss, "add_shape", json!({"track_id": t2, "shape": "rect", "width": 10, "height": 10, "fill": [1, 1, 1, 1], "start": 0.0, "duration": 1.0})); call(&mut ss, "get_scopes", json!({"time": 1.5})); renders_ok(&ss);
    call(&mut ss, "add_track", json!({}));
}
#[test] fn loop_clip_repeats_with_gap_and_validates() {
    let (s, t1, _t2, c) = one_clip(); // clip 1.0..3.0 (duration 2)
    let ss = row(&s, "loop_clip", json!({"clip_id": c, "times": 3, "gap": 0.5}), |r, b, a| {
        assert_eq!(clips(a).len(), clips(b).len() + 3); let ids: Vec<String> = r["clip_ids"].as_array().unwrap().iter().map(|x| x.as_str().unwrap().to_string()).collect();
        for (k, id) in ids.iter().enumerate() { let cc = clip(a, id); assert!((cc["start"].as_f64().unwrap() - (1.0 + (k as f64 + 1.0) * 2.5)).abs() < 1e-9); assert_eq!(cc["duration"], clip(a, &c)["duration"]); }
    });
    renders_ok(&ss); let _ = t1;
    row_err(&s, "loop_clip", json!({"clip_id": c, "times": 0}), Some("times")); row_err(&s, "loop_clip", json!({"clip_id": c, "times": 2.5}), Some("times")); row_err(&s, "loop_clip", json!({"clip_id": c, "times": 101}), Some("times"));
    row_err(&s, "loop_clip", json!({"clip_id": c, "times": 1, "gap": -1.0}), Some("gap")); row_err(&s, "loop_clip", json!({"clip_id": "nope", "times": 1}), None);
    let (sg, cg) = scoped_setup(); row(&sg, "loop_clip", json!({"clip_id": cg, "times": 1}), |r, _b, a| { let nid = r["clip_ids"][0].as_str().unwrap(); assert_eq!(a["grade_scopes"]["clip_bindings"][nid], json!(["warm"])); });
}
#[test] fn distribute_clips_lays_clips_end_to_end_in_start_order() {
    let (mut s, t1, _t2, c) = one_clip(); s.push(("add_shape", json!({"track_id": t1, "shape": "rect", "width": 10, "height": 10, "fill": [1, 1, 1, 1], "start": 7.0, "duration": 1.0}))); s.push(("add_shape", json!({"track_id": t1, "shape": "rect", "width": 10, "height": 10, "fill": [1, 1, 1, 1], "start": 4.0, "duration": 0.5})));
    let ss = row(&s, "distribute_clips", json!({"track_id": t1, "gap": 0.25}), |r, _b, a| { assert_eq!(r["moved"], 2); assert_eq!(clip(a, &c)["start"], 1.0, "first clip keeps its start"); });
    let mut st: Vec<(f64, f64)> = clips(&pj(&ss)).iter().map(|x| (x["start"].as_f64().unwrap(), x["duration"].as_f64().unwrap())).collect(); st.sort_by(|a, b| a.partial_cmp(b).unwrap());
    assert_eq!(st, vec![(1.0, 2.0), (3.25, 0.5), (4.0, 1.0)]);
    row(&s, "distribute_clips", json!({"track_id": t1, "start": 0.0}), |_r, _b, a| assert_eq!(clip(a, &c)["start"], 0.0));
    // already in place: nothing changes and registry mutates flag holds via row()
    let (s1, t, _t2, _c1) = one_clip(); let mut ss2 = fresh(&s1); let before = pj(&ss2); let r = call(&mut ss2, "distribute_clips", json!({"track_id": t})); assert_eq!(r["moved"], 0); assert_eq!(pj(&ss2), before);
    row_err(&s, "distribute_clips", json!({"track_id": t1, "gap": -1.0}), Some("gap")); row_err(&s, "distribute_clips", json!({"track_id": "nope"}), Some("no such track"));
}
#[test] fn swap_clips_exchanges_order_within_the_same_span() {
    let (mut s, t1, t2, c) = one_clip(); // c: 1.0..3.0
    s.push(("add_shape", json!({"track_id": t1, "shape": "rect", "width": 10, "height": 10, "fill": [1, 1, 1, 1], "start": 3.5, "duration": 1.0})));
    let d = { let ss = fresh(&s); pj(&ss)["tracks"][0]["clips"][1]["id"].as_str().unwrap().to_string() };
    row(&s, "swap_clips", json!({"clip_a": c, "clip_b": d}), |r, _b, a| {
        assert_eq!(r["first"], d.as_str()); assert!((clip(a, &d)["start"].as_f64().unwrap() - 1.0).abs() < 1e-9); assert!((clip(a, &c)["start"].as_f64().unwrap() - 2.5).abs() < 1e-9, "span 1.0..4.5 kept, gap 0.5 kept");
    });
    row(&s, "swap_clips", json!({"clip_a": d, "clip_b": c}), |_r, _b, a| assert!((clip(a, &d)["start"].as_f64().unwrap() - 1.0).abs() < 1e-9));
    row_err(&s, "swap_clips", json!({"clip_a": c, "clip_b": c}), Some("differ")); row_err(&s, "swap_clips", json!({"clip_a": c, "clip_b": "nope"}), None);
    let mut s2 = s.clone(); s2.push(("add_shape", json!({"track_id": t2, "shape": "rect", "width": 10, "height": 10, "fill": [1, 1, 1, 1], "start": 1.0, "duration": 1.0})));
    let e = { let ss = fresh(&s2); pj(&ss)["tracks"][1]["clips"][0]["id"].as_str().unwrap().to_string() }; row_err(&s2, "swap_clips", json!({"clip_a": c, "clip_b": e}), Some("same track"));
    let mut s3 = s.clone(); s3.push(("add_shape", json!({"track_id": t1, "shape": "rect", "width": 10, "height": 10, "fill": [1, 1, 1, 1], "start": 3.1, "duration": 0.3}))); row_err(&s3, "swap_clips", json!({"clip_a": c, "clip_b": d}), Some("within the span"));
}
#[test] fn dangling_refs_validator_can_fail() {
    let (s, _c, m) = matte_setup(); let mut ss = fresh(&s); ss.project.tracks.iter_mut().for_each(|t| t.clips.retain(|c| c.id != m));
    assert_eq!(ss.project.dangling_refs().len(), 1, "raw removal bypassing the tools must be detected");
}

fn write_wav(path: &std::path::Path, hz: f64, amp: f64, secs: f64) {
    let sr = 48000u32; let n = (sr as f64 * secs) as usize; let mut b = Vec::new(); let data = (n * 2) as u32;
    b.extend(b"RIFF"); b.extend((36 + data).to_le_bytes()); b.extend(b"WAVEfmt "); b.extend(16u32.to_le_bytes()); b.extend(1u16.to_le_bytes()); b.extend(1u16.to_le_bytes()); b.extend(sr.to_le_bytes()); b.extend((sr * 2).to_le_bytes()); b.extend(2u16.to_le_bytes()); b.extend(16u16.to_le_bytes()); b.extend(b"data"); b.extend(data.to_le_bytes());
    for i in 0..n { let v = (amp * (2.0 * std::f64::consts::PI * hz * i as f64 / sr as f64).sin() * 32767.0) as i16; b.extend(v.to_le_bytes()); }
    std::fs::write(path, b).unwrap();
}
/// Needs ffmpeg/ffprobe (audio decode), so it is ignored by default: run with `cargo test --release -p kimo-core --test tool_contracts -- --ignored`.
#[test] #[ignore = "needs ffmpeg for audio decode"]
fn auto_duck_leaves_clips_outside_the_dialogue_shared_with_the_undo_snapshot() {
    use std::sync::Arc;
    let dir = std::env::temp_dir().join(format!("kimo-duck-{}", std::process::id())); std::fs::create_dir_all(&dir).unwrap(); let (mw, vw) = (dir.join("music.wav"), dir.join("voice.wav")); write_wav(&mw, 220.0, 0.3, 1.0); write_wav(&vw, 440.0, 0.6, 1.0);
    let mut ss = fresh(&[]); let tm = call(&mut ss, "add_track", json!({}))["track_id"].as_str().unwrap().to_string(); let td = call(&mut ss, "add_track", json!({}))["track_id"].as_str().unwrap().to_string();
    let ma = call(&mut ss, "import_media", json!({"path": mw.to_str().unwrap()})); let va = call(&mut ss, "import_media", json!({"path": vw.to_str().unwrap()}));
    let (ma, va) = (ma["asset_id"].as_str().unwrap().to_string(), va["asset_id"].as_str().unwrap().to_string());
    for i in 0..4 { call(&mut ss, "add_audio_clip", json!({"track_id": tm, "asset_id": ma, "start": i as f64, "duration": 1.0})); }
    call(&mut ss, "add_audio_clip", json!({"track_id": td, "asset_id": va, "start": 1.0, "duration": 1.0}));
    let before = pj(&ss); call(&mut ss, "auto_duck", json!({"track": tm, "under": td, "amount_db": -12.0}));
    let (cur, prev) = (&ss.project.tracks[0].clips, &ss.undo.last().unwrap().tracks[0].clips); assert_eq!(cur.len(), 4);
    let shared: Vec<bool> = cur.iter().zip(prev.iter()).map(|(a, b)| Arc::ptr_eq(a, b)).collect();
    // the clip ending exactly where the voice starts (0..1 s) legitimately gets an envelope key at t=1.0 (inclusive end sample), so it is copied; recorded behaviour
    assert_eq!(&shared[1..], &[false, true, true], "the clip under the voice is copied; the two clips after it stay shared: {shared:?}"); eprintln!("auto_duck shared flags per clip: {shared:?}");
    call(&mut ss, "undo", json!({})); assert_eq!(pj(&ss), before); let _ = std::fs::remove_dir_all(&dir);
}

// ---- RV-7 delivery tools (apply/undo of relink_media is covered in tests/delivery.rs; its contract here is argument validation)
#[test] fn list_dependencies_and_collect_project_leave_the_project_unchanged() {
    let (s, _t1, _t2, _c) = one_clip();
    row(&s, "list_dependencies", json!({}), |res, _b, _a| { assert_eq!(res["summary"]["missing"], 0); assert!(res["items"].is_array()); });
    let d = std::env::temp_dir().join(format!("kimo_tc_collect_{}", std::process::id())); let _ = std::fs::remove_dir_all(&d);
    row(&s, "collect_project", json!({"dest_dir": d.to_str().unwrap()}), |res, _b, _a| { assert_eq!(res["missing"], 0); assert!(d.join("project.kimo").exists() && d.join("collect_manifest.json").exists()); assert!(!d.join(".collect-tmp").exists()); });
    let _ = std::fs::remove_dir_all(&d);
}
#[test] fn collect_and_relink_reject_bad_arguments_without_touching_the_project() {
    let (s, _t1, _t2, _c) = one_clip();
    // /tmp is not a drive-absolute existing directory on Windows. Use an
    // owned, actually occupied destination and an actually absent sibling.
    let d=std::env::temp_dir().join(format!("kimo-tc-collect-bad-{}-{}",std::process::id(),
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
    std::fs::create_dir(&d).unwrap();
    struct Cleanup(std::path::PathBuf);impl Drop for Cleanup{fn drop(&mut self){let _=std::fs::remove_dir_all(&self.0);}}
    let _cleanup=Cleanup(d.clone());
    let occupied=d.join("occupied");std::fs::create_dir(&occupied).unwrap();
    std::fs::write(occupied.join("sentinel"),b"keep this").unwrap();
    let absent=d.join("absent");assert!(!absent.exists());
    row_err(&s, "collect_project", json!({"dest_dir": occupied, "copy": "zip"}), Some("copy must be"));
    row_err(&s, "collect_project", json!({"dest_dir": occupied}), Some("dest_exists"));
    row_err(&s, "relink_media", json!({"search_dirs": []}), Some("search_dirs"));
    row_err(&s, "relink_media", json!({"search_dirs": [absent]}), Some("not a directory"));
    row_err(&s, "relink_media", json!({"search_dirs": [occupied], "match": "x"}), Some("match must be"));
    assert_eq!(std::fs::read(occupied.join("sentinel")).unwrap(),b"keep this");
    assert_eq!(std::fs::read_dir(&occupied).unwrap().count(),1,"failed collect must create no files");
    assert!(!absent.exists());
}

// ---- RV-8 transcript tools: row() enforces apply/undo/redo byte-exactness and that the registry `mutates` flag matches whether the project changed.
fn tr_csv() -> String {
    let p = std::env::temp_dir().join(format!("kimo_tc_tr_{}.csv", std::process::id())); let mut t = 0.0; let mut s = String::from("word,start,end,confidence\n");
    for (i, w) in "Cold tyres read lower than warm ones because the air inside contracts. Check them before you drive.".split_whitespace().enumerate() { s.push_str(&format!("{},{:.2},{:.2},{}\n", w, t, t + 0.4, if i == 1 { 0.2 } else { 0.9 })); t += 0.4; }
    std::fs::write(&p, s).unwrap(); p.to_str().unwrap().to_string()
}
#[test] fn transcript_tools_contracts() {
    let csv = tr_csv(); let t1 = pj(&fresh(&base()))["tracks"][0]["id"].as_str().unwrap().to_string();
    let imp: Step = ("transcript_import", json!({"path": csv})); let mut with_tr = base(); with_tr.push(imp.clone()); let mut with_caps = with_tr.clone(); with_caps.push(("transcript_to_captions", json!({"track_id": t1})));
    row(&base(), "transcript_import", imp.1.clone(), |r, b, a| { assert_eq!(r["words_added"], 17); assert!(b["editorial"].get("transcripts").is_none() && a["editorial"]["transcripts"]["tr1"].is_object()); });
    row(&with_tr, "transcript_get", json!({"include_words": true}), |r, _b, _a| { assert_eq!(r["untrusted"], true); assert_eq!(r["word_count"], 17); });
    row(&with_tr, "transcript_edit_word", json!({"from_index": 1, "to_index": 1, "display": "tires"}), |r, _b, a| { assert!(r.is_object()); assert_eq!(a["editorial"]["transcripts"]["tr1"]["words"][1]["display"], "tires"); });
    row(&with_tr, "transcript_set_take", json!({"take_id": "take1", "speed": 2.0}), |r, _b, _a| assert!(r["words_moved"].as_u64().unwrap() >= 16));
    row(&with_tr, "transcript_coverage", json!({"script_text": "Cold tyres read lower than warm ones"}), |r, _b, _a| { assert!(r["coverage_pct"].as_f64().unwrap() >= 99.0); assert!(r["timeline"]["takes"].is_array()); });
    row(&with_tr, "transcript_to_captions", json!({"track_id": t1}), |r, _b, a| { assert_eq!(r["overlaps"], 0); assert!(a["editorial"]["captions"].as_object().unwrap().len() == 1); });
    row(&with_caps, "validate_captions", json!({"all": true}), |r, _b, _a| { assert_eq!(r["groups"].as_array().unwrap().len(), 1); assert_eq!(r["skipped"].as_array().unwrap().len(), 3); });
    row(&with_caps, "transcript_edit_preview", json!({"edits": [{"op": "delete", "from_index": 2, "to_index": 3}]}), |r, _b, _a| { assert_eq!(r["read_only"], true); assert_eq!(r["audio_cut_ranges"].as_array().unwrap().len(), 1); });
    row_err(&with_tr, "transcript_import", json!({}), Some("path"));
    row_err(&base(), "transcript_import", json!({"path": "/nonexistent/x.srt"}), Some("cannot read"));
    row_err(&with_tr, "transcript_get", json!({"transcript_id": "nope"}), Some("no such transcript"));
    row_err(&with_tr, "transcript_edit_word", json!({"word_id": "w1"}), Some("display"));
    row_err(&with_tr, "transcript_set_take", json!({"take_id": "take1", "speed": 0.0}), Some("speed"));
    row_err(&with_tr, "transcript_coverage", json!({}), Some("script_text"));
    row_err(&with_tr, "transcript_to_captions", json!({"track_id": "nope"}), Some("track"));
    row_err(&with_caps, "validate_captions", json!({}), Some("group_id"));
    row_err(&with_tr, "transcript_edit_preview", json!({"edits": [{"op": "delete", "from_index": 999}]}), Some("outside"));
}
#[test] fn batch_rows_success_dry_run_and_structured_failures() {
    let (s, t1, _t2, c) = one_clip();
    let ops = json!([{"id": "a", "tool": "add_shape", "args": {"track_id": t1, "shape": "rect", "width": 8, "height": 8, "start": 0.0, "duration": 1.0}}, {"tool": "set_blend", "args": {"clip_id": "$a.clip_id", "mode": "add"}}]);
    row(&s, "batch", json!({"ops": ops}), |r, b, a| { assert_eq!(r["applied"], 2); assert_eq!(r["created"]["clip_ids"].as_array().unwrap().len(), 1); assert_ne!(b, a); });
    { let mut ss = fresh(&s); let b = pj(&ss); let r = call(&mut ss, "batch", json!({"ops": ops, "dry_run": true})); assert!(r["revision"].is_string()); assert_eq!(pj(&ss), b, "dry_run changes nothing"); }
    row_err(&s, "batch", json!({"ops": [{"tool": "undo"}]}), Some("forbidden_in_batch"));
    row_err(&s, "batch", json!({"ops": [{"tool": "add_track", "args": {"name": "$zz.x"}}]}), Some("invalid_reference"));
    row_err(&s, "batch", json!({"ops": [{"tool": "delete_clip", "args": {"clip_id": c}}, {"tool": "delete_clip", "args": {"clip_id": c}}]}), Some("batch_failed"));
    row_err(&s, "batch", json!({"ops": [{"tool": "add_track"}], "expect_revision": "deadbeef", "dry_run": false}), Some("project_drift"));
}
// RV-12 explicit-window auto_duck contracts: project state and history remain byte-exact.
#[test] fn auto_duck_explicit_windows_overlap_and_under_ignored_contracts() {
 let(s,t,_under,c)=one_clip();
 for windows in [json!([[1.2,2.4]]),json!([[1.2,2.0],[1.8,2.4]])] {
  row(&s,"auto_duck",json!({"track":t,"speech_windows":windows,"amount_db":-18}),|r,_,a|{assert_eq!(r["mode"],"explicit_windows");let keys=clip(a,&c)["audio"]["duck_gain"]["keys"].as_array().unwrap().clone();assert!(keys.iter().any(|k|(k["v"].as_f64().unwrap()-10f64.powf(-18.0/20.0)).abs()<1e-12));});
 }
 row(&s,"auto_duck",json!({"track":t,"under":"absent ignored","speech_windows":[[1.2,2.4]]}),|r,_,_|assert_eq!(r["under_ignored"],true));
 row_err(&s,"auto_duck",json!({"track":t}),Some("under"));
}
#[test] fn auto_duck_explicit_empty_clears_previous_envelope_contract() {
 let(mut s,t,_,c)=one_clip();s.push(("auto_duck",json!({"track":t,"speech_windows":[[1.2,2.4]]})));
 row(&s,"auto_duck",json!({"track":t,"speech_windows":[]}),|r,_,a|{assert_eq!(r["envelope_cleared"],true);assert!(clip(a,&c)["audio"]["duck_gain"]["keys"].as_array().unwrap().is_empty());});
}
#[test] fn recipe_tool_rows_list_describe_apply_and_structured_failures() {
    let (s, t1, _t2, _c) = one_clip();
    row(&s, "recipe_list", json!({"query": "title"}), |r, _, _| { assert!(r["count"].as_u64().unwrap() >= 2); });
    row(&s, "recipe_describe", json!({"name": "title_card"}), |r, _, _| { assert_eq!(r["recipe_version"], 1); assert!(r["params"]["properties"]["easing"]["enum"].is_array()); });
    row(&s, "recipe_apply", json!({"name": "title_card", "start": 0.5, "params": {"title": "Hi", "subtitle": "there"}, "track_id": t1}), |r, b, a| { assert_eq!(r["ok"], true); assert_ne!(b, a); assert!(r["roles"]["title_card/title"].is_string()); assert_eq!(r["anchors"]["unit"], "timeline seconds"); });
    row_err(&s, "recipe_describe", json!({"name": "nope"}), Some("Valid:"));
    row_err(&s, "recipe_apply", json!({"name": "title_card", "start": 0.0, "params": {"title": "x", "easing": "wobble"}}), Some("Valid:"));
    row_err(&s, "recipe_apply", json!({"name": "title_card", "start": -1.0, "params": {"title": "x"}}), Some("start"));
    row_err(&s, "recipe_apply", json!({"name": "title_card", "params": {"title": "x"}}), None);
}
#[test] fn audio_speech_intervals_silent_contract_and_errors(){
 let mut s=Session::new();let t=call(&mut s,"add_track",json!({}))["track_id"].clone();call(&mut s,"add_clip",json!({"track_id":t,"source_type":"solid","start":0,"duration":1}));
let before=pj(&s);let r=call(&mut s,"audio_speech_intervals",json!({"target":"mix"}));assert_eq!(r["speech"],json!([]));assert_eq!(r["count"],0);assert_eq!(r["speech_ratio"],0.);assert_eq!(r["truncated"],false);assert_eq!(r["params"]["pad_ms"],120.);assert_eq!(r["method"],"energy_zcr_spectral_vad_v1");assert_eq!(pj(&s),before);assert_eq!(r,call(&mut s,"audio_speech_intervals",json!({"target":"mix"})));
 let a=call(&mut s,"audio_probe",json!({"target":{"mix":true}}));let b=call(&mut s,"audio_speech_intervals",json!({"target":"mix","mode":"silence"}));assert_eq!(a["silence"],b["silence"]);
 let wave=call(&mut s,"audio_speech_intervals",json!({"target":"mix","image":"waveform"}));assert!(std::path::Path::new(wave["waveform"]["path"].as_str().unwrap()).exists());assert_eq!(pj(&s),before);assert!(dispatch(&mut s,"audio_speech_intervals",&json!({"target":{"clip_id":"missing"}})).is_err());assert!(dispatch(&mut s,"audio_speech_intervals",&json!({"aggressiveness":4})).is_err());
}
#[test]fn audio_transients_contract_read_only_silence_and_errors(){
 let(s,_,_,_)=one_clip();row(&s,"audio_transients",json!({"target":"mix"}),|r,b,a|{assert_eq!(r["count"],0);assert_eq!(a,b);});
 row_err(&s,"audio_transients",json!({"target":"mix","start":100}),Some("range_empty"));row_err(&s,"audio_transients",json!({"mode":"bogus"}),Some("Valid:"));
}
#[test] fn set_keyframes_rows_write_atomically_and_reject_bad_keys() {
    let (s, _t1, _t2, c) = one_clip();
    row(&s, "set_keyframes", json!({"clip_id": c, "property": "opacity", "keys": [{"t": 2.0, "v": 3.0}, {"t": 0.0, "v": 0.0, "ease": "out"}]}), |r, b, a| { assert_eq!(r["written"], 2); assert_ne!(b, a); });
    row_err(&s, "set_keyframes", json!({"clip_id": c, "property": "opacity", "keys": [{"t": 0.0, "v": 1.0}, {"t": 1.0}]}), Some("keys[1]"));
    row_err(&s, "set_keyframes", json!({"clip_id": c, "property": "opacity", "keys": [{"t": 0.0, "v": 1.0, "ease": "wobble"}]}), Some("Valid:"));
    row_err(&s, "set_keyframes", json!({"clip_id": c, "property": "nope", "keys": [{"t": 0.0, "v": 1.0}]}), Some("Valid:"));
}
#[test] fn set_expression_generator_rows() {
    let (s, _t1, _t2, c) = one_clip();
    row(&s, "set_expression", json!({"clip_id": c, "property": "opacity", "op": "spring", "from": 0.0, "to": 1.0}), |r, b, a| { assert_ne!(b, a); assert_eq!(r["ops"], 1); });
    row(&s, "set_expression", json!({"clip_id": c, "property": "x", "op": "noise_impulse", "seed": 3, "combine": "add"}), |r, _, _| { assert_eq!(r["ops"], 1); });
    row(&s, "set_expression", json!({"clip_id": c, "property": "x", "op": "bezier", "duration": 2.0}), |r, _, _| { assert_eq!(r["ops"], 1); });
    row_err(&s, "set_expression", json!({"clip_id": c, "property": "x", "op": "spring", "mass": -1.0}), Some("mass"));
    row_err(&s, "set_expression", json!({"clip_id": c, "property": "x", "op": "bezier", "duration": 0.0}), Some("duration"));
}
#[test] fn bake_property_rows_replace_keys_and_drop_expressions() {
    let (s, _t1, _t2, c) = one_clip();
    row(&s, "bake_property", json!({"clip_id": c, "property": "opacity", "start": 0.0, "end": 1.0, "n": 5}), |r, b, a| { assert_ne!(b, a); assert_eq!(r["keys"], 5); assert_eq!(r["expressions_dropped"], 0); });
    row(&s, "bake_property", json!({"clip_id": c, "property": "x", "start": 0.0, "end": 2.0, "fps": 10}), |r, _, _| { assert_eq!(r["keys"], 21); });
    row_err(&s, "bake_property", json!({"clip_id": c, "property": "nope", "start": 0.0, "end": 1.0, "n": 3}), Some("Properties on this clip"));
    row_err(&s, "bake_property", json!({"clip_id": c, "property": "x", "start": 0.0, "end": 1.0}), Some("fps"));
}
#[test] fn sample_property_rows_read_without_changing_anything() {
    let (s, _t1, _t2, c) = one_clip();
    row(&s, "sample_property", json!({"clip_id": c, "property": "opacity", "times": [0.0, 1.5, 2.5]}), |r, b, a| { assert_eq!(b, a); assert_eq!(r["values"].as_array().unwrap().len(), 3); assert_eq!(r["active"].as_array().unwrap().len(), 3); });
    row(&s, "sample_property", json!({"clip_id": c, "property": "x", "times": {"start": 0.0, "end": 3.0, "n": 4}, "space": "clip"}), |r, _, _| { assert_eq!(r["space"], "clip"); });
    row_err(&s, "sample_property", json!({"clip_id": c, "property": "nope", "times": [0.0]}), Some("Properties on this clip"));
    row_err(&s, "sample_property", json!({"clip_id": c, "property": "x", "times": []}), Some("1 to"));
}
#[test]fn shader_resource_readonly_rows(){for tool in ["get_limits","set_limits"]{row(&[],tool,json!({}),|_,a,b|assert_eq!(a,b));}row(&[],"effect_describe",json!({"kind":"pixel_expr"}),|r,a,b|{assert_eq!(a,b);assert!(r["formula"].as_str().unwrap().contains("expression"));});row(&[],"read_pixels",json!({"time":0,"region":{"x":0,"y":0,"w":1,"h":1}}),|r,a,b|{assert_eq!(a,b);assert_eq!(r["count"],1);});}

#[test]fn raw_audio_key_mutation_and_response_readonly_contracts(){let(s,_,_,_)=one_clip();row(&s,"audio_filter_response",json!({"coeffs":[1],"freqs":[100,1000]}),|r,b,a|{assert_eq!(a,b);assert_eq!(r["response"][0]["magnitude_db"],0.);});row(&s,"audio_effect_describe",json!({"kind":"biquad"}),|r,b,a|{assert_eq!(a,b);assert!(r["formula"].as_str().unwrap().contains("DF-II"));});row_err(&s,"read_samples",json!({"rate":44100}),Some("fixed 48000"));row_err(&s,"import_samples",json!({"rate":0,"channels":2,"data":[]}),Some("rate"));}

#[test] fn transform_node_rows() {
    let (s, t1, _t2, c) = one_clip();
    row(&s, "add_null", json!({"track_id": t1, "start": 0.0, "duration": 2.0, "x": 5.0}), |r, b, a| { assert_ne!(b, a); assert_eq!(r["null"], true); });
    let nul = json!({"track_id": t1, "start": 0.0, "duration": 2.0, "x": 5.0}); let mut s2 = s.clone(); s2.push(("add_null", nul.clone())); let mut probe = fresh(&s); let pid = call(&mut probe, "add_null", nul)["clip_id"].as_str().unwrap().to_string();
    row(&s2, "set_parent", json!({"clip_id": c, "parent_id": pid}), |r, b, a| { assert_ne!(b, a); assert!(r["adjusted"].is_object()); });
    row(&s, "get_transform", json!({"clip_id": c, "t": 0.5, "space": "canvas_px"}), |r, b, a| { assert_eq!(b, a); assert_eq!(r["singular"], false); });
    row_err(&s, "set_parent", json!({"clip_id": c, "parent_id": c}), Some("parent_cycle"));
    row_err(&s, "get_transform", json!({"clip_id": c, "space": "zzz"}), Some("Valid:"));
}

#[test] fn name_meta_rows() {
    let (s, t1, _t2, c) = one_clip();
    row(&s, "set_meta", json!({"id": c, "name": "hero", "role": "bg", "add_tags": ["lint:allow_bleed"]}), |r, b, a| { assert_ne!(b, a); assert_eq!(r["name"], "hero"); });
    row(&s, "set_meta", json!({"target": "track", "id": t1, "name": "main"}), |_, b, a| { assert_ne!(b, a); });
    row(&s, "find", json!({"name_glob": "*", "limit": 5}), |r, b, a| { assert_eq!(b, a); assert!(r["total"].as_u64().unwrap() >= 1); });
    row_err(&s, "set_meta", json!({"id": c, "name": "bad name"}), Some("invalid_name"));
    row_err(&s, "find", json!({"limit": 0}), Some("limit"));
}

#[test] fn project_diff_rows() {
    let (s, _t1, _t2, _c) = one_clip();
    row(&s, "project_diff", json!({"a": "current", "b": "current"}), |r, b, a| { assert_eq!(b, a); assert_eq!(r["identical"], true); });
    row_err(&s, "project_diff", json!({"a": "undo:0", "b": "current"}), Some("n >= 1"));
}

// ---- batch 5: Lottie both ways, 3D page transitions, more audio effects, marker export
fn centroid(f: &kimo_core::effects::Frame, pred: &dyn Fn(f32, f32, f32) -> bool) -> Option<(f64, f64, usize)> {
    let (mut sx, mut sy, mut n) = (0.0, 0.0, 0usize);
    for i in 0..f.w * f.h { if f.d[i * 4 + 3] > 0.5 && pred(f.d[i * 4], f.d[i * 4 + 1], f.d[i * 4 + 2]) { sx += (i % f.w) as f64; sy += (i / f.w) as f64; n += 1; } }
    if n == 0 { None } else { Some((sx / n as f64, sy / n as f64, n)) }
}
#[test] fn lottie_export_then_import_draws_the_same_animation() {
    let mut ss = fresh(&[]); let t = call(&mut ss, "add_track", json!({}))["track_id"].as_str().unwrap().to_string();
    let e = call(&mut ss, "add_shape", json!({"track_id": t, "shape": "ellipse", "width": 40, "height": 40, "fill": [1, 0, 0, 1], "start": 0.0, "duration": 2.0}))["clip_id"].as_str().unwrap().to_string();
    call(&mut ss, "set_keyframe", json!({"clip_id": e, "property": "x", "time": 0.0, "value": -100.0, "ease": "in_out"}));
    call(&mut ss, "set_keyframe", json!({"clip_id": e, "property": "x", "time": 2.0, "value": 100.0}));
    call(&mut ss, "set_keyframe", json!({"clip_id": e, "property": "scale", "time": 0.0, "value": 0.5, "ease": "out_back"}));
    call(&mut ss, "set_keyframe", json!({"clip_id": e, "property": "scale", "time": 1.0, "value": 1.0}));
    let t2 = call(&mut ss, "add_track", json!({}))["track_id"].as_str().unwrap().to_string();
    let p = call(&mut ss, "add_path_shape", json!({"track_id": t2, "start": 0.0, "duration": 2.0, "points": [[-30, 40], [30, 40], [0, 80]], "closed": true, "fill": [0, 0, 1, 1]}))["clip_id"].as_str().unwrap().to_string();
    call(&mut ss, "set_keyframe", json!({"clip_id": p, "property": "rotation", "time": 0.0, "value": 0.0}));
    call(&mut ss, "set_keyframe", json!({"clip_id": p, "property": "rotation", "time": 2.0, "value": 90.0}));
    let r = call(&mut ss, "export_lottie", json!({})); let doc = r["lottie"].clone();
    assert_eq!(r["layers"], 2, "{r}"); assert_eq!(doc["w"], 320); assert_eq!(doc["fr"], 25.0);
    assert_eq!(doc["layers"][0]["ty"], 4, "the top track is the first layer");
    let back = &doc["layers"][1]; assert_eq!(back["ks"]["p"]["x"]["a"], 1, "x is animated"); assert!(back["ks"]["s"]["k"].as_array().unwrap().len() > 5, "out_back is sampled per frame");
    // import into a fresh project of the same size and compare where things are drawn
    let mut s2 = fresh(&[]); let ir = call(&mut s2, "import_lottie", json!({"lottie": doc}));
    assert_eq!(ir["layers"], 2, "{ir}"); assert_eq!(ir["fit_scale"], 1.0);
    for t in [0.0, 0.7, 1.3, 1.9] {
        let (a, b) = (frame(&ss, t), frame(&s2, t));
        let red = |r: f32, g: f32, b: f32| r > 0.6 && g < 0.3 && b < 0.3; let blue = |r: f32, g: f32, b: f32| b > 0.6 && r < 0.3 && g < 0.3;
        let (ra, rb) = (centroid(&a, &red).unwrap(), centroid(&b, &red).unwrap()); let (ba, bb) = (centroid(&a, &blue).unwrap(), centroid(&b, &blue).unwrap());
        assert!((ra.0 - rb.0).abs() < 1.5 && (ra.1 - rb.1).abs() < 1.5 && (ra.2 as f64 / rb.2 as f64 - 1.0).abs() < 0.1, "t={t}: the circle matches: {ra:?} vs {rb:?}");
        assert!((ba.0 - bb.0).abs() < 1.5 && (ba.1 - bb.1).abs() < 1.5 && (ba.2 as f64 / bb.2 as f64 - 1.0).abs() < 0.1, "t={t}: the rotating triangle matches: {ba:?} vs {bb:?}");
    }
    let er = dispatch(&mut s2, "import_lottie", &json!({"lottie": {"w": 10}})).unwrap_err(); assert!(er.contains("not a Lottie"), "{er}");
}
#[test] fn lottie_import_follows_parents_groups_and_precomps() {
    // a null that moves right, a parented square inside a group with a static offset, and a precomp holding a solid
    let doc = json!({"v": "5.7.4", "fr": 25, "ip": 0, "op": 50, "w": 320, "h": 180, "assets": [{"id": "c1", "layers": [{"ty": 1, "ind": 1, "ip": 0, "op": 50, "st": 0, "sc": "#00ff00", "sw": 20, "sh": 20, "ks": {"p": {"a": 0, "k": [10, 10]}, "a": {"a": 0, "k": [10, 10]}}}]}],
        "layers": [
            {"ty": 3, "ind": 1, "ip": 0, "op": 50, "st": 0, "ks": {"p": {"a": 1, "k": [{"t": 0, "s": [60, 90], "o": {"x": 0, "y": 0}, "i": {"x": 1, "y": 1}}, {"t": 50, "s": [260, 90]}]}}},
            {"ty": 4, "ind": 2, "parent": 1, "ip": 0, "op": 50, "st": 0, "ks": {"p": {"a": 0, "k": [0, 0]}},
             "shapes": [{"ty": "gr", "it": [{"ty": "rc", "p": {"a": 0, "k": [0, 0]}, "s": {"a": 0, "k": [20, 20]}, "r": {"a": 0, "k": 0}}, {"ty": "fl", "c": {"a": 0, "k": [1, 0, 0, 1]}, "o": {"a": 0, "k": 100}}, {"ty": "tr", "p": {"a": 0, "k": [0, -40]}}]}]},
            {"ty": 0, "ind": 3, "refId": "c1", "ip": 0, "op": 50, "st": 0, "w": 320, "h": 180, "ks": {"p": {"a": 0, "k": [160, 150]}, "a": {"a": 0, "k": [10, 10]}}}]});
    let mut ss = fresh(&[]); let r = call(&mut ss, "import_lottie", json!({"lottie": doc})); assert_eq!(r["layers"], 2, "{r}");
    let red = |r: f32, g: f32, b: f32| r > 0.6 && g < 0.3 && b < 0.3; let green = |r: f32, g: f32, b: f32| g > 0.6 && r < 0.3 && b < 0.3;
    let (a, b) = (centroid(&frame(&ss, 0.0), &red).unwrap(), centroid(&frame(&ss, 1.0), &red).unwrap());
    assert!((a.0 - 59.5).abs() < 2.0 && (a.1 - 49.5).abs() < 2.0, "the square starts under the null, 40 px up: {a:?}");
    assert!((b.0 - 159.5).abs() < 2.0, "and follows the null half way across: {b:?}");
    let g = centroid(&frame(&ss, 0.5), &green).unwrap(); assert!((g.0 - 159.5).abs() < 2.0 && (g.1 - 149.5).abs() < 2.0 && (g.2 as i64 - 400).abs() < 40, "the precomp's solid sits where its layer puts it: {g:?}");
}
#[test] fn cube_spin_and_flip_over_turn_between_two_shots() {
    for kind in ["cube_spin", "flip_over"] {
        let mut ss = fresh(&[]); let t1 = call(&mut ss, "add_track", json!({}))["track_id"].as_str().unwrap().to_string(); let t2 = call(&mut ss, "add_track", json!({}))["track_id"].as_str().unwrap().to_string();
        call(&mut ss, "add_shape", json!({"track_id": t1, "shape": "rect", "width": 320, "height": 180, "fill": [1, 0, 0, 1], "start": 0.0, "duration": 4.0}));
        let b = call(&mut ss, "add_shape", json!({"track_id": t2, "shape": "rect", "width": 320, "height": 180, "fill": [0, 0, 1, 1], "start": 1.0, "duration": 3.0}))["clip_id"].as_str().unwrap().to_string();
        call(&mut ss, "add_transition", json!({"clip_id": b, "kind": kind, "duration": 1.0, "ease": "linear"}));
        let red = |r: f32, g: f32, b: f32| r > 0.3 && g < 0.1 && b < 0.1; let blue = |r: f32, g: f32, b: f32| b > 0.3 && r < 0.1 && g < 0.1;
        let m = frame(&ss, if kind == "cube_spin" { 1.5 } else { 1.3 }); let (nr, nb) = (count(&m, &red), count(&m, &blue));
        if kind == "cube_spin" { assert!(nr > 2000 && nb > 2000, "{kind}: both faces show mid-way: red {nr} blue {nb}"); } else { assert!(nr > 2000 && nb < 50, "{kind}: the front still shows before half way: red {nr} blue {nb}"); }
        let total = (320 * 180) as usize; let black = count(&m, &|r, g, b| r + g + b < 0.05); assert!(black > 500 && black < total, "{kind}: the turning card leaves the background showing: {black}");
        let e = frame(&ss, 2.1); assert!(count(&e, &blue) > total * 99 / 100, "{kind}: ends on the incoming shot");
    }
}
#[test] fn new_audio_effects_build_filters_ffmpeg_accepts() {
    use kimo_core::editorial::AudioEffect;
    let fx = vec![AudioEffect::Dehum { frequency: 60.0, harmonics: 4.0, q: 30.0 }, AudioEffect::Delay { delay_ms: 350.0, feedback: 0.4, mix: 0.35 }, AudioEffect::Bandpass { frequency: 1500.0, width: 0.7 },
        AudioEffect::Chorus { delay_ms: 40.0, depth_ms: 2.0, rate_hz: 0.4, mix: 0.4 }, AudioEffect::Flanger { delay_ms: 2.0, depth_ms: 3.0, regen: 30.0, rate_hz: 0.5 }, AudioEffect::Phaser { rate_hz: 0.5, decay: 0.4 },
        AudioEffect::Declick { threshold: 2.0 }, AudioEffect::Tremolo { rate_hz: 5.0, depth: 0.5 }];
    let kinds = registry_ref().iter().find(|c| c.name == "add_audio_effect").unwrap().schema["properties"]["kind"]["enum"].clone(); for k in ["dehum", "delay", "bandpass", "declick"] { assert!(kinds.as_array().unwrap().iter().any(|x| x == k), "{k} in the schema"); }
    if std::process::Command::new("ffmpeg").arg("-version").output().is_err() { eprintln!("ffmpeg not found; skipping"); return; }
    for f in &fx { let chain = f.filter();
        let o = std::process::Command::new("ffmpeg").args(["-v", "error", "-f", "lavfi", "-i", "sine=frequency=440:duration=0.5", "-af", &chain, "-f", "null", "-"]).output().unwrap();
        assert!(o.status.success(), "ffmpeg rejects {chain}: {}", String::from_utf8_lossy(&o.stderr)); }
}
#[test] fn export_markers_writes_csv_and_youtube_chapters() {
    let mut ss = fresh(&[]); for (t, n) in [(5.0, "Setup"), (30.0, "The idea, \"quoted\""), (75.5, "Wrap")] { call(&mut ss, "add_marker", json!({"time": t, "name": n})); }
    let c = call(&mut ss, "export_markers", json!({})); let csv = c["content"].as_str().unwrap();
    assert!(csv.starts_with("Marker Name,Color,In,Out,Duration") && csv.contains("\"The idea, \"\"quoted\"\"\",") && csv.contains("00:00:30:00"), "{csv}");
    let y = call(&mut ss, "export_markers", json!({"format": "youtube_chapters"})); let txt = y["content"].as_str().unwrap();
    assert_eq!(txt, "0:00 Intro\n0:05 Setup\n0:30 The idea, \"quoted\"\n1:15 Wrap\n"); assert!(y["warnings"].as_array().unwrap().iter().any(|w| w.as_str().unwrap().contains("10 s")), "Intro is only 5 s: {y}");
}

// ---- batch 6: After Effects-class effects (effects_ec.rs)
#[test] fn every_batch6_effect_applies_through_add_effect_and_renders() {
    let kinds: Vec<&str> = kimo_core::effects_ec::CATALOG4.iter().map(|c| c.0).collect(); assert!(kinds.len() >= 36, "{}", kinds.len());
    let listed = dispatch(&mut Session::new(), "list_effects", &json!({})).unwrap(); for k in &kinds { assert!(listed.as_array().unwrap().iter().any(|e| e["kind"] == *k), "{k} is listed"); }
    let mut unchanged = vec![];
    for k in &kinds {
        let mut ss = fresh(&[]); let t = call(&mut ss, "add_track", json!({}))["track_id"].as_str().unwrap().to_string();
        let a = call(&mut ss, "add_shape", json!({"track_id": t, "shape": "ellipse", "width": 200, "height": 120, "fill": [0.9, 0.3, 0.1, 1], "stroke_width": 6, "stroke_color": [0.1, 0.8, 0.3, 1], "start": 0.0, "duration": 2.0}))["clip_id"].as_str().unwrap().to_string();
        let before = frame_bytes(&ss, 1.0);
        let mut args = json!({"clip_id": a, "kind": k}); if *k == "mesh_warp" { args["params"] = json!({"rows": 1, "cols": 1}); args["strings"] = json!({"mesh": "[[0,0],[30,0],[0,0],[0,-20]]"}); }
        if *k == "color_range" { args["params"] = json!({"u_min": -0.5, "u_max": 0.5, "v_min": 0.2, "v_max": 0.5}); }
        call(&mut ss, "add_effect", args);
        let after = frame_bytes(&ss, 1.0); assert!(after.iter().all(|v| v.is_finite()), "{k}: finite pixels");
        if before == after { unchanged.push(*k); }
    }
    // a few are neutral at their defaults on this picture (e.g. key cleaner on a clean matte)
    assert!(unchanged.len() <= 6, "effects that did nothing at defaults: {unchanged:?}");
    let mut ss = fresh(&[]); let t = call(&mut ss, "add_track", json!({}))["track_id"].as_str().unwrap().to_string();
    let a = call(&mut ss, "add_shape", json!({"track_id": t, "shape": "rect", "width": 100, "height": 100, "start": 0.0, "duration": 1.0}))["clip_id"].as_str().unwrap().to_string();
    let e = dispatch(&mut ss, "add_effect", &json!({"clip_id": a, "kind": "mesh_warp", "params": {"rows": 2, "cols": 2}, "strings": {"mesh": "[[0,0]]"}})).and_then(|_| render::render_frame(&ss.project, 0.5, &render::Cache::new()).map(|_| ()).map_err(|e| e.to_string()));
    assert!(e.is_err() && format!("{e:?}").contains("needs 9"), "a wrong point count is reported: {e:?}");
}

// ---- batch 7: EffectCraft's effects through the bridge (crates/kimo-ec, src/ec_bridge.rs)
// Native geometry channels must fail closed on a bitmap. A valid scene
// independently provides two full-coverage plates at view Z=70 and Z=120.
const AUX_EC: &[&str] = &["3d_channel_extract","cryptomatte","depth_matte","depth_of_field","extractor","fog_3d","id_matte","identifier"];
fn prove_aux_effect(k:&str) {
    let mut s=fresh(&[]);
    call(&mut s,"project_set",json!({"render_quality":"current"}));
    call(&mut s,"set_color_pipeline",json!({"settings":{"enabled":true,"working_gamut":0}}));
    s.project.camera.insert("cam_fov".into(),kimo_core::keyframe::Prop::new(90.));
    let track=call(&mut s,"add_track",json!({}))["track_id"].as_str().unwrap().to_owned();
    let face=|id:u16,z:f64,x0:f64,x1:f64,color:[f64;3]| {
        let scale=(90.+z)/90.;
        let (l,r,t,b)=((x0-160.)*scale,(x1-160.)*scale,-90.*scale,90.*scale);
        json!({"kind":"mesh","object_id":id,"color":color,"tris":[[l,t,z,r,t,z,r,b,z],[l,t,z,r,b,z,l,b,z]]})
    };
    let c=call(&mut s,"add_scene3d",json!({"track_id":track,"start":0,"duration":2,"config":{
        "look":"studio","ssaa":1,"env":0,"ao":0,"shadows":false,"tonemap":"none","ambient":[0.8,0.8,0.8],"lights":[],
        "objects":[face(11,-20.,0.,160.,[0.8,0.2,0.1]),face(22,30.,160.,320.,[0.1,0.8,0.2])]
    }}))["clip_id"].as_str().unwrap().to_owned();
    let render=|s:&Session| render::render_frame_opts(&s.project,1.0,&render::Cache::new(),true);
    let before=render(&s).unwrap();
    let px=|f:&kimo_core::effects::Frame,x:usize|->[f32;4]{f.d[(90*f.w+x)*4..(90*f.w+x+1)*4].try_into().unwrap()};
    assert!(px(&before,100)[0]>px(&before,100)[1] && px(&before,220)[1]>px(&before,220)[0]);
    assert_eq!((px(&before,100)[3],px(&before,220)[3]),(1.,1.));
    let p=match k {
        "3d_channel_extract"=>json!({"channel":0,"black_point":0,"white_point":140}),
        "depth_matte"=>json!({"depth":100}),
        "depth_of_field"=>json!({"focal_plane":70,"maximum_radius":60,"focal_plane_thickness":0}),
        "fog_3d"=>json!({"fog_start_depth":70,"fog_end_depth":120,"fog_opacity":100}),
        "id_matte"=>json!({"id_selection":22,"use_coverage":1}),
        "identifier"=>json!({"display":1,"id":22}),
        "cryptomatte"|"extractor"=>json!({}),
        _=>unreachable!(),
    };
    call(&mut s,"add_effect",json!({"clip_id":c,"kind":k,"params":p}));
    // No fake Cryptomatte or arbitrary EXR planes: their current native scene
    // checkout is explicitly unsupported even on a Z/ID-enabled source.
    if matches!(k,"cryptomatte"|"extractor") {
        let err=render(&s).err().expect("unsupported channel type must error");
        assert!(err.contains("not available"),"{k}: {err}");return;
    }
    let f=render(&s).unwrap_or_else(|err|panic!("{k}: native checkout failed: {err}"));
    assert!(f.d.iter().all(|v|v.is_finite()),"{k}: non-finite");
    assert_ne!(f.d,before.d,"{k}: native checkout did not affect the plate");
    let near=|v:f32,e:f32|assert!((v-e).abs()<2e-4,"{k}: {v} != {e}");
    let a=px(&f,100);let b=px(&f,220);
    match k {
        "3d_channel_extract"=>{for j in 0..3{near(a[j],70./140.);near(b[j],120./140.);}},
        "depth_matte"|"id_matte"=>{near(a[3],0.);near(b[3],1.);assert_eq!(b,px(&before,220));},
        "identifier"=>{near(a[0],0.);near(b[0],1.);},
        "fog_3d"=>{for j in 0..3{near(a[j],px(&before,100)[j]);near(b[j],1.);}},
        "depth_of_field"=>{assert_eq!(a,px(&before,100),"focused plane must stay exact");assert!(px(&f,160)[0]>px(&before,160)[0]+0.005,"far edge must acquire actual spatial blur");},
        _=>unreachable!(),
    }
}

#[test] fn every_effectcraft_effect_runs_through_add_effect() {
    let listed = dispatch(&mut Session::new(), "list_effects", &json!({})).unwrap();
    let kinds: Vec<(String, Vec<String>)> = listed.as_array().unwrap().iter().filter(|e| e["description"].as_str().unwrap_or("").contains("from EffectCraft"))
        .map(|e| (e["kind"].as_str().unwrap().to_string(), e["params"].as_array().unwrap().iter().map(|p| p["name"].as_str().unwrap().to_string()).collect())).collect();
    eprintln!("bridged EffectCraft effects: {}: {}", kinds.len(), kinds.iter().map(|k| k.0.as_str()).collect::<Vec<_>>().join(" ")); assert!(kinds.len() >= 80, "{}", kinds.len());
    let (mut failed, mut unchanged, mut slow) = (vec![], vec![], vec![]);
    for (k, _) in &kinds {
        let mut ss = fresh(&[]); let t = call(&mut ss, "add_track", json!({}))["track_id"].as_str().unwrap().to_string();
        let a = call(&mut ss, "add_shape", json!({"track_id": t, "shape": "ellipse", "width": 200, "height": 120, "fill": [0.9, 0.3, 0.1, 1], "stroke_width": 6, "stroke_color": [0.1, 0.8, 0.3, 1], "start": 0.0, "duration": 2.0}))["clip_id"].as_str().unwrap().to_string();
        let before = frame_bytes(&ss, 1.0);
        if let Err(e) = dispatch(&mut ss, "add_effect", &json!({"clip_id": a, "kind": k})) { failed.push(format!("{k}: add_effect: {e}")); continue; }
        if AUX_EC.contains(&k.as_str()) {
            let err=render::render_frame(&ss.project,1.0,&render::Cache::new()).err().expect("flat bitmap cannot supply registered auxiliary samples");
            assert!(err.contains("no registered auxiliary passes") && err.contains("native Scene3D") && err.contains("attach_flat_exr_aux"),"{k}: {err}");
            prove_aux_effect(k);
            continue;
        }
        let t0 = std::time::Instant::now();
        match render::render_frame(&ss.project, 1.0, &render::Cache::new()) {
            Ok(f) => { if !f.d.iter().all(|v| v.is_finite()) { failed.push(format!("{k}: non-finite pixels")); } if f.d == before { unchanged.push(k.clone()); } }
            Err(e) => failed.push(format!("{k}: render: {e}")),
        }
        if t0.elapsed().as_secs_f64() > 3.0 { slow.push(format!("{k} {:.1}s", t0.elapsed().as_secs_f64())); }
    }
    eprintln!("unchanged at defaults ({}): {unchanged:?}", unchanged.len()); eprintln!("slow: {slow:?}");
    assert!(failed.is_empty(), "{} failed:\n{}", failed.len(), failed.join("\n"));
    // many After Effects effects are neutral at their defaults (Brightness 0, Liquify with no strokes, wipes at 0 %): see the param test below
}
#[test] fn effectcraft_effects_read_kimo_params() {
    // a parameter set through add_effect reaches the effect: these are neutral at their defaults and change the picture once set
    for (k, params) in [("brightness_and_contrast", json!({"brightness": 60})), ("slant", json!({"slant": 30})), ("tile_grid", json!({"tile_size": 20, "rotation": 30})), ("color_balance_hls", json!({"hue": 120})), ("iris_wipe", json!({"outer_radius": 60})), ("card_wipe", json!({"completion": 50}))] {
        let mut ss = fresh(&[]); let t = call(&mut ss, "add_track", json!({}))["track_id"].as_str().unwrap().to_string();
        let a = call(&mut ss, "add_shape", json!({"track_id": t, "shape": "rect", "width": 300, "height": 160, "fill": [0.9, 0.3, 0.1, 1], "start": 0.0, "duration": 2.0}))["clip_id"].as_str().unwrap().to_string();
        let before = frame_bytes(&ss, 1.0);
        if let Err(e) = dispatch(&mut ss, "add_effect", &json!({"clip_id": a, "kind": k, "params": params})) { panic!("{k}: {e}"); }
        assert_ne!(frame_bytes(&ss, 1.0), before, "{k} with {params} changes the picture");
    }
}

// ---- batch 8: the bridge's host services (other clips as layer inputs, this clip at other times)
#[test] fn effectcraft_time_effects_read_earlier_frames() {
    let mut ss = fresh(&[]); let t = call(&mut ss, "add_track", json!({}))["track_id"].as_str().unwrap().to_string();
    let a = call(&mut ss, "add_shape", json!({"track_id": t, "shape": "rect", "width": 20, "height": 20, "fill": [1, 1, 1, 1], "start": 0.0, "duration": 2.0}))["clip_id"].as_str().unwrap().to_string();
    call(&mut ss, "set_keyframe", json!({"clip_id": a, "property": "x", "time": 0.0, "value": -120.0})); call(&mut ss, "set_keyframe", json!({"clip_id": a, "property": "x", "time": 2.0, "value": 120.0}));
    let g = call(&mut ss, "group_clips", json!({"clip_ids": [a]})); let gid = g["clip_id"].as_str().or_else(|| g["group_id"].as_str()).unwrap_or_else(|| panic!("{g}")).to_string();
    let lit = |ss: &Session| frame_bytes(ss, 1.0).chunks_exact(4).filter(|c| c[0] + c[1] + c[2] > 0.15).count();
    let before = lit(&ss); assert!(before > 300, "the square is drawn: {before}");
    call(&mut ss, "add_effect", json!({"clip_id": gid, "kind": "echo", "params": {"echo_time": -0.1, "number_of_echoes": 4, "decay": 0.8}}));
    let after = lit(&ss); assert!(after > before * 3, "four echoes trail the moving square: {before} -> {after} px");
}
#[test] fn effectcraft_layer_inputs_take_a_clip_id() {
    let mut ss = fresh(&[]); let t1 = call(&mut ss, "add_track", json!({}))["track_id"].as_str().unwrap().to_string(); let t2 = call(&mut ss, "add_track", json!({}))["track_id"].as_str().unwrap().to_string();
    let shape = json!({"shape": "ellipse", "width": 160, "height": 100, "fill": [0.2, 0.6, 0.9, 1], "start": 0.0, "duration": 2.0});
    let mut s1 = shape.clone(); s1["track_id"] = json!(t1); let plate = call(&mut ss, "add_shape", s1)["clip_id"].as_str().unwrap().to_string();
    let mut s2 = shape.clone(); s2["track_id"] = json!(t2); let top = call(&mut ss, "add_shape", s2)["clip_id"].as_str().unwrap().to_string();
    let keys = dispatch(&mut Session::new(), "list_effects", &json!({})).unwrap(); let dm = keys.as_array().unwrap().iter().find(|e| e["kind"] == "difference_matte").unwrap().clone();
    assert!(dm["description"].as_str().unwrap().contains("difference_layer"), "the layer input is documented: {dm}");
    let top_id = top.clone(); let lit = move |ss: &Session| render::render_clip_alone(&ss.project, &top_id, 1.0, &render::Cache::new()).unwrap().d.chunks_exact(4).filter(|c| c[3] > 0.05).count(); let before = lit(&ss);
    call(&mut ss, "add_effect", json!({"clip_id": top, "kind": "difference_matte", "strings": {"difference_layer": plate}}));
    let after = lit(&ss); assert!(after * 20 < before, "matching the same picture keys it all out: {before} -> {after}");
    let e = dispatch(&mut ss, "add_effect", &json!({"clip_id": top, "kind": "difference_matte", "strings": {"nope": plate}})).unwrap_err(); assert!(e.contains("unknown strings key"), "{e}");
}

// ---- batch 9: tracker and segmentation effects (Object Matte, Warp Stabilizer, 3D Camera Tracker, Face Track)
#[test] fn object_matte_keeps_the_clicked_object_and_cuts_the_rest() {
    let mut ss = fresh(&[]); let t1 = call(&mut ss, "add_track", json!({}))["track_id"].as_str().unwrap().to_string(); let t2 = call(&mut ss, "add_track", json!({}))["track_id"].as_str().unwrap().to_string();
    let bg = call(&mut ss, "add_shape", json!({"track_id": t1, "shape": "rect", "width": 320, "height": 180, "fill": [0.12, 0.14, 0.2, 1], "start": 0.0, "duration": 1.0}))["clip_id"].as_str().unwrap().to_string();
    let fg = call(&mut ss, "add_shape", json!({"track_id": t2, "shape": "ellipse", "width": 140, "height": 100, "fill": [0.95, 0.6, 0.2, 1], "start": 0.0, "duration": 1.0}))["clip_id"].as_str().unwrap().to_string();
    let g = call(&mut ss, "group_clips", json!({"clip_ids": [bg, fg]})); let gid = g["clip_id"].as_str().unwrap_or_else(|| panic!("{g}")).to_string();
    call(&mut ss, "add_effect", json!({"clip_id": gid, "kind": "object_matte", "params": {"object_point_x": 0.5, "object_point_y": 0.5}}));
    let f = render::render_clip_alone(&ss.project, &gid, 0.5, &render::Cache::new()).unwrap(); let a = |x: usize, y: usize| f.d[(y * f.w + x) * 4 + 3];
    assert!(a(160, 90) > 0.9, "the clicked ellipse stays: {}", a(160, 90)); assert!(a(10, 10) < 0.1 && a(300, 170) < 0.1, "the background goes: {} {}", a(10, 10), a(300, 170));
}

// ---- batch 10: FilmCraft's audio DSP (crates/kimo-fc-audio) as add_audio_effect kinds
fn sine(hz: f64, secs: f64) -> Vec<f32> { (0..(48000.0 * secs) as usize).flat_map(|i| { let v = (0.3 * (std::f64::consts::TAU * hz * i as f64 / 48000.0).sin()) as f32; [v, v] }).collect() }
fn zero_crossings_hz(pcm: &[f32]) -> f64 { let l: Vec<f32> = pcm.chunks_exact(2).map(|p| p[0]).skip(9600).collect(); let n = l.windows(2).filter(|w| w[0] <= 0.0 && w[1] > 0.0).count(); n as f64 / (l.len() as f64 / 48000.0) }
#[test] fn every_filmcraft_audio_effect_processes_audio() {
    let kinds = kimo_core::ext::editorial_tools::dsp_kinds(); assert!(kinds.len() >= 40, "{}", kinds.len());
    let mut silent = vec![];
    for (k, info) in &kinds {
        let mut pcm = sine(440.0, 1.0); let n = pcm.len();
        kimo_core::editorial::process_dsp(&mut pcm, info.id, &Default::default()).unwrap_or_else(|e| panic!("{k}: {e}"));
        assert_eq!(pcm.len(), n, "{k}: length kept"); assert!(pcm.iter().all(|v| v.is_finite()), "{k}: finite samples");
        let rms = (pcm.iter().map(|v| (*v as f64).powi(2)).sum::<f64>() / n as f64).sqrt(); if rms < 1e-4 { silent.push(k.clone()); }
    }
    assert!(silent.iter().all(|k| k == "mute"), "only mute goes silent at defaults: {silent:?}");
    // a parameter reaches the effect: an octave up doubles the pitch
    let mut pcm = sine(220.0, 1.0); let mut p = std::collections::BTreeMap::new(); p.insert("semitones".to_string(), 12.0);
    if kimo_core::editorial::process_dsp(&mut pcm, "pitch_shifter", &p).is_ok() { let hz = zero_crossings_hz(&pcm); assert!((hz - 440.0).abs() < 25.0, "pitch_shifter +12 st: {hz} Hz"); }
    // the tool validates names and ranges before touching the clip, listing what the effect takes
    let mut ss = fresh(&[]); let e = dispatch(&mut ss, "add_audio_effect", &json!({"clip_id": "x", "kind": "parametric_eq", "params": {"nope": 1}})).unwrap_err();
    assert!(e.contains("unknown parametric_eq parameter nope") && e.contains("Hz"), "{e}");
    let kinds_enum = registry_ref().iter().find(|c| c.name == "add_audio_effect").unwrap().schema["properties"]["kind"]["enum"].clone();
    for k in ["parametric_eq", "mastering", "compressor_dsp", "eq", "dehum"] { assert!(kinds_enum.as_array().unwrap().iter().any(|x| x == k), "{k} in the schema"); }
}

#[test] fn move_clip_onto_another_track() {
    let (mut s, _t1, t2, c) = one_clip(); s.push(("add_effect", json!({"clip_id": c, "kind": "blur", "params": {"radius": 4}})));
    row(&s, "move_clip", json!({"clip_id": c, "start": 0.4, "track_id": t2}), |r, b, a| {
        assert_eq!(r["track_id"], json!(t2));
        assert!(a["tracks"][0]["clips"].as_array().unwrap().is_empty(), "leaves its old track");
        let moved = &a["tracks"][1]["clips"][0]; assert_eq!(moved["id"], json!(c)); assert_eq!(moved["start"], 0.4);
        assert_eq!(without(moved, &["start"]), without(&clip(b, &c), &["start"]), "only start (and track) change");
    });
}

#[test] fn move_clip_to_its_own_track_is_a_plain_move() {
    let (s, t1, _t2, c) = one_clip();
    row(&s, "move_clip", json!({"clip_id": c, "start": 2.5, "track_id": t1}), |_r, _b, a| { assert_eq!(a["tracks"][0]["clips"][0]["start"], 2.5); });
}

#[test] fn move_clip_refuses_bad_starts_and_locked_or_missing_tracks() {
    let (s, _t1, t2, c) = one_clip();
    row_err(&s, "move_clip", json!({"clip_id": c, "start": -1.0}), Some("start"));
    row_err(&s, "move_clip", json!({"clip_id": c, "start": 1.0, "track_id": "nope"}), Some("nope"));
    let mut l = s.clone(); l.push(("set_track", json!({"track_id": t2, "locked": true})));
    row_err(&l, "move_clip", json!({"clip_id": c, "start": 1.0, "track_id": t2}), Some("locked"));
}

/// Fresh projects (new_project, a new engine session) blur every moving layer like a 180-degree film shutter; legacy
/// projects do not; set_motion_blur shutter_angle 0 turns it off for one clip and it stays off.
#[test] fn fresh_projects_blur_moving_layers_and_one_clip_can_opt_out() {
    fn edge_px(ss: &Session) -> usize { let f = render::render_frame(&ss.project, 0.25, &render::Cache::new()).unwrap(); f.d.chunks(4).filter(|p| p[0] > 0.04 && p[0] < 0.96).count() }
    fn moving(fresh: bool) -> (Session, String) {
        let mut ss = Session::new(); if fresh { ss.project = kimo_core::model::Project::fresh(); }
        call(&mut ss, "project_set", json!({"width": 320, "height": 180, "fps": 25}));
        let t = call(&mut ss, "add_track", json!({}))["track_id"].as_str().unwrap().to_string();
        let c = call(&mut ss, "add_shape", json!({"track_id": t, "shape": "rect", "width": 40, "height": 40, "fill": [1, 1, 1, 1], "start": 0.0, "duration": 1.0}))["clip_id"].as_str().unwrap().to_string();
        call(&mut ss, "set_keyframe", json!({"clip_id": c, "property": "x", "time": 0.0, "value": -150}));
        call(&mut ss, "set_keyframe", json!({"clip_id": c, "property": "x", "time": 0.5, "value": 150}));
        (ss, c)
    }
    let (legacy, _) = moving(false); let (mut ss, c) = moving(true);
    assert_eq!(ss.project.auto_motion_blur, 180.0);
    let (sharp, blurred) = (edge_px(&legacy), edge_px(&ss));
    assert!(blurred > sharp * 3 && blurred > 300, "a 600 px/s layer smears about 12 px each side at 180 degrees: {blurred} soft pixels vs {sharp} without blur");
    call(&mut ss, "set_motion_blur", json!({"clip_id": c, "shutter_angle": 0}));
    assert_eq!(ss.project.tracks[0].clips[0].motion_blur, -1.0, "off is stored so it does not fall back to the automatic shutter");
    assert!(edge_px(&ss) * 3 < blurred, "opted-out clip renders sharp");
    // project_set turns it off project-wide, and rejects nonsense
    call(&mut ss, "set_motion_blur", json!({"clip_id": c, "shutter_angle": 90})); assert_eq!(ss.project.tracks[0].clips[0].motion_blur, 90.0);
    assert!(dispatch(&mut ss, "project_set", &json!({"auto_motion_blur": -5})).is_err());
    call(&mut ss, "project_set", json!({"auto_motion_blur": 0})); assert_eq!(ss.project.auto_motion_blur, 0.0);
}
