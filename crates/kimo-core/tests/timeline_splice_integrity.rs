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
    let project_before = serde_json::to_vec(&s.project).unwrap();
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
    let project_after = serde_json::to_vec(&s.project).unwrap();
    run(&mut s, "undo", json!({}));
    // Unlike ordinary failed edits, explicit undo/redo intentionally reseeds
    // the transient allocator above existing ids, with a floor of 1000
    // (Project::recompute_next_id). Check restored content independently.
    assert_eq!(s.project.next_id, s.project.max_id_suffix().max(999) + 1);
    assert_eq!(serde_json::to_vec(&s.project).unwrap(), project_before);
    assert!(s.project.markers.is_empty());
    run(&mut s, "redo", json!({}));
    assert_eq!(serde_json::to_vec(&s.project).unwrap(), project_after);
    assert_eq!(s.project.next_id, s.project.max_id_suffix().max(999) + 1);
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

#[test]
fn sync_roll_refuses_any_unsafe_track_and_applies_one_exact_fractional_rate_edit() {
    let mut s = Session::new();
    let fps = 30000. / 1001.;
    let f = 108_000_i64;
    run(
        &mut s,
        "project_set",
        json!({"width":40,"height":32,"fps":fps}),
    );
    let mut tracks = Vec::new();
    let mut right_ids = Vec::new();
    for _ in 0..3 {
        let t = run(&mut s, "add_track", json!({}))["track_id"].clone();
        solid(&mut s, &t, (f - 9) as f64 / fps, 9. / fps, "#880000");
        right_ids.push(solid(&mut s, &t, f as f64 / fps, 11. / fps, "#008800"));
        tracks.push(t);
    }
    let req = json!({"track_ids":[tracks[0],tracks[1]],"cut_frame":f,"delta_frames":-4});
    let snap = serde_json::to_vec(&s.project).unwrap();
    let mut preview = req.clone();
    preview["dry_run"] = json!(true);
    let depth = s.undo.len();
    let plan = run(&mut s, "roll_synced_cut", preview.clone());
    assert_eq!(plan["pairs"].as_array().unwrap().len(), 2);
    assert_eq!(serde_json::to_vec(&s.project).unwrap(), snap);
    assert_eq!(s.undo.len(), depth);
    for bad in [
        json!({"track_ids":[tracks[0],tracks[0]],"cut_frame":f,"delta_frames":-4}),
        json!({"track_ids":[tracks[0],tracks[1]],"cut_frame":f+1,"delta_frames":-4}),
        json!({"track_ids":[tracks[0],tracks[1]],"cut_frame":f,"delta_frames":11}),
        json!({"track_ids":[tracks[0],tracks[1]],"cut_frame":f,"delta_frames":1.5}),
    ] {
        assert!(dispatch(&mut s, "roll_synced_cut", &bad).is_err());
        assert_eq!(serde_json::to_vec(&s.project).unwrap(), snap);
        assert_eq!(s.undo.len(), depth);
    }
    run(
        &mut s,
        "set_track",
        json!({"track_id":tracks[1],"locked":true}),
    );
    assert!(dispatch(&mut s, "roll_synced_cut", &req)
        .unwrap_err()
        .contains("locked"));
    let mut stale = req.clone();
    stale["expect_revision"] = plan["revision"].clone();
    assert!(dispatch(&mut s, "roll_synced_cut", &stale)
        .unwrap_err()
        .contains("stale"));
    run(&mut s, "undo", json!({}));
    let r = run(&mut s, "roll_synced_cut", stale);
    assert_eq!(r["to_frame"], f - 4);
    for (i, id) in right_ids.iter().enumerate() {
        let clip = s.project.find_clip(id).unwrap();
        let expect = if i < 2 { f - 4 } else { f };
        assert!((clip.start * fps - expect as f64).abs() < 1e-6);
        assert!(((clip.start + clip.duration) * fps - (f + 11) as f64).abs() < 1e-6);
    }
    assert_eq!(s.undo.len(), depth + 1);
    run(&mut s, "undo", json!({}));
    assert_eq!(serde_json::to_vec(&s.project).unwrap(), snap);
}

#[test]
fn sync_roll_moves_real_pcm_and_picture_to_the_same_frame_and_checks_source_handles() {
    use kimo_core::audio;
    let mut s = Session::new();
    run(
        &mut s,
        "project_set",
        json!({"width":40,"height":32,"fps":24}),
    );
    let pic = run(&mut s, "add_track", json!({}))["track_id"].clone();
    let snd = run(&mut s, "add_track", json!({}))["track_id"].clone();
    solid(&mut s, &pic, 0., 1., "#ff0000");
    solid(&mut s, &pic, 1., 1., "#0000ff");
    let mut paths = Vec::new();
    for (i, value) in [0.2_f32, -0.35].into_iter().enumerate() {
        let path =
            std::env::temp_dir().join(format!("kimo-sync-roll-{}-{i}.wav", std::process::id()));
        // Synthetic DC samples are unambiguous on both sides of the cut.
        audio::write_wav(
            path.to_str().unwrap(),
            &vec![value; 2 * 2 * audio::SR as usize],
        )
        .unwrap();
        let asset = run(&mut s, "import_media", json!({"path":path}))["asset_id"].clone();
        run(
            &mut s,
            "add_audio_clip",
            json!({"track_id":snd,"asset_id":asset,"in_point":0.5,"start":i as f64,"duration":1}),
        );
        paths.push(path);
    }
    let req = |delta: i32| json!({"cut_frame":24,"delta_frames":delta,"track_ids":[pic,snd]});
    let original = serde_json::to_vec(&s.project).unwrap();
    // Both changes fit the timeline but would expose nonexistent source media.
    for delta in [-13, 13] {
        assert!(dispatch(&mut s, "roll_synced_cut", &req(delta))
            .unwrap_err()
            .contains("handle"));
        assert_eq!(serde_json::to_vec(&s.project).unwrap(), original);
    }
    let a = draw(&s, 0.5);
    let b = draw(&s, 1.5);
    assert_ne!(a, b);
    run(&mut s, "roll_synced_cut", req(6));
    assert_eq!(draw(&s, 29. / 24.), a);
    assert_eq!(draw(&s, 30. / 24.), b);
    let samples = audio::mix_strict(&s.project).unwrap();
    let cut = (audio::SR as usize * 5 / 4) * 2;
    assert_eq!(samples.len(), audio::SR as usize * 4);
    assert!(
        samples[cut - 2] > 0.1 && samples[cut] < -0.1,
        "wrong PCM at synchronized cut: {:?}",
        &samples[cut - 2..cut + 2]
    );
    for p in paths {
        std::fs::remove_file(p).unwrap();
    }
}

/// Snapshot all user-editable state, not caches, call counters, or return media.
fn edit_session_state(s: &Session) -> Value {
    json!({"project":s.project,"undo":s.undo,"redo":s.redo,
        "undo_labels":s.undo_labels,"redo_labels":s.redo_labels,
        "checkpoints":s.checkpoints,"origin":s.created_with,"source_marks":s.source_marks})
}

#[test]
fn rejected_project_replacement_leaves_provenance_history_and_marks_intact() {
    let (mut s, tr, _, _) = scene();
    s.created_with = Some(json!({"fixture":"original"}));
    s.source_marks
        .insert("asset1".into(), (Some(0.5), Some(1.)));
    run(&mut s, "checkpoint", json!({"name":"keep"}));
    run(&mut s, "add_marker", json!({"time":0.25}));
    run(&mut s, "undo", json!({}));
    let before = edit_session_state(&s);
    assert!(dispatch(&mut s, "new_project", &json!({"height":0})).is_err());
    assert_eq!(edit_session_state(&s), before);

    // An out-of-limits project with an otherwise valid, matching history. A
    // crash restore returns no_history, so testing only normal load misses it.
    let path = std::env::temp_dir().join(format!(
        "kimo-edit-invalid-load-{}.json",
        std::process::id()
    ));
    let sidecar = path.with_extension("json.history");
    let mut invalid = s.project.clone();
    invalid.fps = 0.;
    let bytes = serde_json::to_vec(&invalid).unwrap();
    std::fs::write(&path, &bytes).unwrap();
    std::fs::write(
        &sidecar,
        serde_json::to_vec(&json!({
            "project_sha":format!("{:016x}",kimo_core::commands::fnv64(&bytes)),
            "undo":[], "undo_labels":[],"checkpoints":[]
        }))
        .unwrap(),
    )
    .unwrap();
    for restore in [false, true] {
        assert!(dispatch(
            &mut s,
            "load_project",
            &json!({"path":path,"with_history":true,"restore":restore})
        )
        .is_err());
        assert_eq!(edit_session_state(&s), before);
    }
    std::fs::remove_file(&path).unwrap();
    std::fs::remove_file(&sidecar).unwrap();
    run(&mut s, "set_track", json!({"track_id":tr,"locked":true}));
    let locked = edit_session_state(&s);
    assert!(dispatch(&mut s, "new_project", &json!({})).is_err());
    assert_eq!(edit_session_state(&s), locked);
}

#[test]
fn atomic_subcommands_do_not_publish_nested_history_or_discard_redo_during_rehearsal() {
    let (mut s, tr, _, _) = scene();
    s.created_with = Some(json!({"fixture":"held"}));
    s.source_marks.insert("asset1".into(), (Some(0.), Some(1.)));
    run(&mut s, "add_marker", json!({"time":0.25}));
    run(&mut s, "undo", json!({}));
    let before = edit_session_state(&s);
    let path_shape = json!({"tool":"add_path_shape","args":{
        "track_id":tr,"start":0.0,"duration":1.0,"d":"M0 0 L8 2 L1 7 Z"}});
    let rehearsal = run(
        &mut s,
        "batch",
        json!({"dry_run":true,"ops":[
            path_shape,{"tool":"clear_source_marks","args":{}},{"tool":"new_project","args":{}}
        ]}),
    );
    assert_eq!(rehearsal["applied"], 3);
    assert_eq!(edit_session_state(&s), before);
    assert!(dispatch(
        &mut s,
        "batch",
        &json!({"ops":[path_shape,
            {"tool":"new_project","args":{}},
            {"tool":"duplicate_clip","args":{"clip_id":"absent","start":1}}
        ]})
    )
    .is_err());
    assert_eq!(edit_session_state(&s), before);
    let count = s.undo.len();
    run(&mut s, "add_path_shape", path_shape["args"].clone());
    assert_eq!(
        s.undo.len(),
        count + 1,
        "shape creation is one undo, not two"
    );
    run(&mut s, "undo", json!({}));
    assert_eq!(serde_json::to_value(&s.project).unwrap(), before["project"]);
}

#[test]
fn three_point_sync_insert_preserves_cross_track_bindings_and_marker_timing() {
    use kimo_core::model::Asset;
    let mut s = Session::new();
    let pic = run(&mut s, "add_track", json!({}))["track_id"].clone();
    let lower = run(&mut s, "add_track", json!({}))["track_id"].clone();
    let locked = run(&mut s, "add_track", json!({}))["track_id"].clone();
    let base = solid(&mut s, &pic, 0., 3., "#ff0000");
    let child = solid(&mut s, &lower, 0., 3., "#00ff00");
    let pin = solid(&mut s, &locked, 0., 3., "#0000ff");
    run(
        &mut s,
        "set_parent",
        json!({"clip_id":child,"parent_id":base,"mode":"keep_local"}),
    );
    run(
        &mut s,
        "set_track",
        json!({"track_id":locked,"locked":true}),
    );
    run(&mut s, "add_marker", json!({"time":1.5}));
    // Structural fixture: media metadata is already imported; no decoding in
    // this command, so there is deliberately no external media dependency.
    s.project.assets.insert(
        "fixture".into(),
        Asset {
            id: "fixture".into(),
            path: "unneeded.mp4".into(),
            width: 64,
            height: 64,
            duration: 4.,
            fps: 30.,
            origin: None,
            hash: None,
            kind: None,
            bin: None,
        },
    );
    let before = edit_session_state(&s);
    let history = s.undo.len();
    assert!(dispatch(&mut s,"insert_edit",&json!({"asset_id":"fixture","source_in":0.5,"duration":0.5,"track_id":locked,"at":1,"sync":"all"})).is_err());
    assert_eq!(edit_session_state(&s), before);
    let r = run(
        &mut s,
        "insert_edit",
        json!({"asset_id":"fixture","source_in":0.5,"duration":0.5,"track_id":pic,"at":1,"sync":"all"}),
    );
    assert_eq!(r["rippled_tracks"], json!([pic, lower]));
    assert_eq!(
        s.project.find_clip(&child).unwrap().parent.as_deref(),
        Some(base.as_str())
    );
    let p = &s.project.tracks[0].clips[1];
    let q = &s.project.tracks[1].clips[1];
    assert_ne!(p.id, base);
    assert_eq!(q.parent.as_deref(), Some(p.id.as_str()));
    assert_eq!((p.start, q.start), (1.5, 1.5));
    assert_eq!(s.project.markers[0].time, 2.);
    assert_eq!(s.project.find_clip(&pin).unwrap().duration, 3.);
    assert_eq!(s.undo.len(), history + 1);
    run(&mut s, "undo", json!({}));
    assert_eq!(serde_json::to_value(&s.project).unwrap(), before["project"]);
}

#[test]
fn synchronized_slip_shifts_audio_content_without_moving_the_edit() {
    use kimo_core::audio;
    let mut s = Session::new();
    run(
        &mut s,
        "project_set",
        json!({"width":40,"height":32,"fps":24}),
    );
    let pic = run(&mut s, "add_track", json!({}))["track_id"].clone();
    solid(&mut s, &pic, 0., 1., "#f00");
    let path = std::env::temp_dir().join(format!("kimo-synced-slip-{}.wav", std::process::id()));
    let mut samples = vec![0.12_f32; 4 * audio::SR as usize];
    samples[3 * audio::SR as usize / 2..].fill(-0.12);
    audio::write_wav(path.to_str().unwrap(), &samples).unwrap();
    let asset = run(&mut s, "import_media", json!({"path":path}))["asset_id"].clone();
    let mut ids = Vec::new();
    let mut tracks = Vec::new();
    for _ in 0..2 {
        let tr = run(&mut s, "add_track", json!({}))["track_id"].clone();
        ids.push(
            run(
                &mut s,
                "add_audio_clip",
                json!({"track_id":tr,"asset_id":asset,
            "start":0,"in_point":0.25,"duration":1}),
            )["clip_id"]
                .clone(),
        );
        tracks.push(tr);
    }
    let old_pcm = audio::mix_strict(&s.project).unwrap();
    let ix = audio::SR as usize / 4; // 0.125s, stereo
    assert!(old_pcm[ix] > 0.10);
    let before = edit_session_state(&s);
    for frames in [-7, 19] {
        let err = dispatch(
            &mut s,
            "slip_synced_clips",
            &json!({"clip_ids":ids,"delta_frames":frames}),
        )
        .unwrap_err();
        assert!(err.contains("handle"), "{err}");
        assert_eq!(edit_session_state(&s), before);
    }
    assert!(dispatch(
        &mut s,
        "slip_synced_clips",
        &json!({"clip_ids":[ids[0],ids[0]],"delta_frames":12})
    )
    .is_err());
    let preview = run(
        &mut s,
        "slip_synced_clips",
        json!({"clip_ids":ids,"delta_frames":12,"dry_run":true}),
    );
    assert_eq!(edit_session_state(&s), before);
    assert_eq!(preview["clips"][0]["new_in"], 0.75);
    assert!(dispatch(
        &mut s,
        "slip_synced_clips",
        &json!({"clip_ids":ids,"delta_frames":12,"expect_revision":"stale"})
    )
    .is_err());
    let image = draw(&s, 0.125);
    run(
        &mut s,
        "slip_synced_clips",
        json!({"clip_ids":ids,"delta_frames":12,"expect_revision":preview["revision"]}),
    );
    let new_pcm = audio::mix_strict(&s.project).unwrap();
    assert_eq!(old_pcm.len(), new_pcm.len());
    assert!(new_pcm[ix] < -0.10);
    assert_eq!(draw(&s, 0.125), image);
    for id in &ids {
        let c = s.project.find_clip(id.as_str().unwrap()).unwrap();
        assert_eq!((c.start, c.duration, c.in_point), (0., 1., 0.75));
    }
    assert_eq!(s.undo.len(), before["undo"].as_array().unwrap().len() + 1);
    run(&mut s, "undo", json!({}));
    assert_eq!(serde_json::to_value(&s.project).unwrap(), before["project"]);
    run(
        &mut s,
        "set_track",
        json!({"track_id":tracks[1],"locked":true}),
    );
    let locked = edit_session_state(&s);
    assert!(dispatch(
        &mut s,
        "slip_synced_clips",
        &json!({"clip_ids":ids,"delta_frames":12})
    )
    .is_err());
    assert_eq!(edit_session_state(&s), locked);
    std::fs::remove_file(&path).unwrap();
}
