//! Public command path: source revision, scoped child IDs, actual rendered
//! pixels/PCM, project persistence, graph dependencies and atomic rejection.
use kimo_core::{
    commands::{dispatch, Session},
    model::{Project, Source},
    render,
};
use serde_json::{json, Value};
use std::{path::PathBuf, sync::Arc};
fn op(s: &mut Session, n: &str, a: Value) -> Value {
    dispatch(s, n, &a).unwrap_or_else(|e| panic!("{n}: {e}"))
}
fn session() -> Session {
    let mut s = Session::new();
    op(
        &mut s,
        "project_set",
        json!({"width":64,"height":64,"fps":24,"render_quality":"current"}),
    );
    s
}
fn track(s: &mut Session) -> String {
    op(s, "add_track", json!({}))["track_id"]
        .as_str()
        .unwrap()
        .into()
}
fn solid(s: &mut Session, tr: &str, start: f64, duration: f64, col: [f64; 3]) -> String {
    op(
        s,
        "add_clip",
        json!({"track_id":tr,"source_type":"solid","start":start,"duration":duration,"color":col}),
    )["clip_id"]
        .as_str()
        .unwrap()
        .into()
}
fn group(s: &mut Session, ids: &[String]) -> String {
    op(s, "group_clips", json!({"clip_ids":ids}))["clip_id"]
        .as_str()
        .unwrap()
        .into()
}
fn publish(s: &mut Session, id: &str, name: &str) -> String {
    op(
        s,
        "publish_sequence_source",
        json!({"clip_id":id,"name":name}),
    )["sequence_id"]
        .as_str()
        .unwrap()
        .into()
}
fn pixel(s: &mut Session, t: f64) -> Vec<f32> {
    render::prepare_range(&s.project, &mut s.cache, t, t).unwrap();
    render::render_frame(&s.project, t, &s.cache).unwrap().d
        [(64 * 32 + 32) * 4..(64 * 32 + 32) * 4 + 4]
        .to_vec()
}
fn ids(p: &Project, id: &str) -> Vec<String> {
    let Source::Precomp { tracks, .. } = &p.find_clip(id).unwrap().source else {
        panic!()
    };
    tracks
        .iter()
        .flat_map(|t| t.clips.iter().map(|c| c.id.clone()))
        .collect()
}
fn date_path(kind: &str) -> PathBuf {
    std::env::temp_dir().join(format!(
        "kimo-shared-{}-{}-{kind}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ))
}
struct Files(Vec<PathBuf>);
impl Drop for Files {
    fn drop(&mut self) {
        for p in &self.0 {
            let _ = std::fs::remove_file(p);
        }
    }
}
#[test]
fn canonical_edit_updates_both_distinctly_trimmed_picture_and_audio_instances() {
    let wav = date_path("impulses.wav");
    let saved = date_path("scene.kimo");
    let _files = Files(vec![
        wav.clone(),
        saved.clone(),
        PathBuf::from(format!("{}.history", saved.display())),
    ]);
    let mut tone = vec![0f32; 96000];
    for i in [12000, 30000] {
        tone[2 * i] = 0.125;
        tone[2 * i + 1] = -0.0625;
    }
    kimo_core::audio::write_wav(wav.to_str().unwrap(), &tone).unwrap();
    let mut s = session();
    let v = track(&mut s);
    let a = track(&mut s);
    let pic = solid(&mut s, &v, 0., 1., [1., 0., 0.]);
    let asset = op(&mut s, "import_media", json!({"path":wav}))["asset_id"].clone();
    let pcm = op(
        &mut s,
        "add_audio_clip",
        json!({"track_id":a,"asset_id":asset,"start":0,"duration":1}),
    )["clip_id"]
        .as_str()
        .unwrap()
        .to_string();
    let first = group(&mut s, &[pic.clone(), pcm.clone()]);
    let seq = publish(&mut s, &first, "Shot A");
    let second = op(
        &mut s,
        "place_sequence_instance",
        json!({"sequence_id":seq,"track_id":a,"start":2,"source_in":0.5,"duration":0.5}),
    )["clip_id"]
        .as_str()
        .unwrap()
        .to_string();
    let first_ids = ids(&s.project, &first);
    let second_ids = ids(&s.project, &second);
    assert!(first_ids
        .iter()
        .all(|x| !second_ids.contains(x) && x != &pic && x != &pcm));
    let before = kimo_core::audio::mix_strict(&s.project).unwrap();
    let events = [12000, 30000, 102000];
    for &i in &events {
        assert!(
            (before[2 * i] - 0.125).abs() < 1e-3,
            "{i}: {}",
            before[2 * i]
        );
    }
    assert_eq!(pixel(&mut s, 0.25), vec![1., 0., 0., 1.]);
    assert_eq!(pixel(&mut s, 2.125), vec![1., 0., 0., 1.]);
    let history = s.undo.len();
    op(
        &mut s,
        "edit_sequence_source",
        json!({"sequence_id":seq,"expected_revision":1,"edits":[
            {"tool":"set_property","args":{"clip_id":pic,"property":"opacity","value":0}},
            {"tool":"set_audio","args":{"clip_id":pcm,"volume":0.5}}
        ]}),
    );
    assert_eq!(s.undo.len(), history + 1);
    assert_eq!(ids(&s.project, &first), first_ids);
    assert_eq!(ids(&s.project, &second), second_ids);
    let c = s.project.find_clip(&second).unwrap();
    assert_eq!((c.start, c.in_point, c.duration), (2., 0.5, 0.5));
    assert_eq!(pixel(&mut s, 0.25), vec![0., 0., 0., 1.]);
    assert_eq!(pixel(&mut s, 2.125), vec![0., 0., 0., 1.]);
    let after = kimo_core::audio::mix_strict(&s.project).unwrap();
    assert_eq!(before.len(), after.len());
    for (i, (&x, &y)) in before.iter().zip(&after).enumerate() {
        assert!((y - x * 0.5).abs() < 2e-6, "sample {i}: {x}, {y}");
    }
    op(&mut s, "undo", json!({}));
    assert_eq!(pixel(&mut s, 2.125), vec![1., 0., 0., 1.]);
    op(&mut s, "redo", json!({}));
    assert_eq!(pixel(&mut s, 2.125), vec![0., 0., 0., 1.]);
    op(
        &mut s,
        "save_project",
        json!({"path":saved,"with_history":true}),
    );
    let file: Value = serde_json::from_slice(&std::fs::read(&saved).unwrap()).unwrap();
    assert_eq!(file["kimo"]["schema_version"], 4);
    let mut again = session();
    op(
        &mut again,
        "load_project",
        json!({"path":saved,"with_history":true,"restore":true}),
    );
    assert_eq!(ids(&again.project, &second), second_ids);
    // Run once to prime the same proof used for repeated frame/sample reads.
    // A later direct media-pool edit cannot reuse that proof for a missing asset.
    kimo_core::sequence::validate_snapshot(&again.project).unwrap();
    let mut missing = again.project.clone();
    missing.assets.remove(asset.as_str().unwrap());
    assert!(kimo_core::sequence::validate_snapshot(&missing)
        .unwrap_err()
        .contains("missing media-pool asset"));

    assert_eq!(kimo_core::audio::mix_strict(&again.project).unwrap(), after);
    op(&mut again, "undo", json!({}));
    assert_eq!(pixel(&mut again, 0.25), vec![1., 0., 0., 1.]);
}
#[test]
fn source_dag_rejects_cycles_stale_edits_locked_instances_and_forged_projections() {
    let mut s = session();
    let ta = track(&mut s);
    let tb = track(&mut s);
    let a = solid(&mut s, &ta, 0., 1., [1., 0., 0.]);
    let ainst = group(&mut s, &[a.clone()]);
    let sa = publish(&mut s, &ainst, "A");
    let b = solid(&mut s, &tb, 2., 1., [0., 0., 1.]);
    let binst = group(&mut s, &[b.clone()]);
    let sb = publish(&mut s, &binst, "B");
    let info = op(
        &mut s,
        "inspect_sequence_sources",
        json!({"sequence_id":sb}),
    );
    let btrack = info["tracks"][0]["id"].clone();
    let atrack = op(
        &mut s,
        "inspect_sequence_sources",
        json!({"sequence_id":sa}),
    )["tracks"][0]["id"]
        .clone();
    op(
        &mut s,
        "place_sequence_instance",
        json!({"sequence_id":sa,"parent_sequence_id":sb,"expected_revision":1,"track_id":btrack,"start":0}),
    );
    assert_eq!(pixel(&mut s, 2.5), vec![1., 0., 0., 1.]);
    let state = serde_json::to_vec(&s.project).unwrap();
    let history = s.undo.len();
    let cycle = dispatch(
        &mut s,
        "place_sequence_instance",
        &json!({"sequence_id":sb,"parent_sequence_id":sa,"track_id":atrack,"start":0}),
    )
    .unwrap_err();
    assert!(cycle.contains("cycle"), "{cycle}");
    let fail=dispatch(&mut s,"edit_sequence_source",&json!({"sequence_id":sa,"expected_revision":0,"edits":[{"tool":"delete_clip","args":{"clip_id":a}}]})).unwrap_err();
    assert!(fail.contains("stale"));
    assert_eq!(serde_json::to_vec(&s.project).unwrap(), state);
    assert_eq!(history, s.undo.len());
    op(&mut s, "set_track", json!({"track_id":tb,"locked":true}));
    let err=dispatch(&mut s,"edit_sequence_source",&json!({"sequence_id":sa,"edits":[{"tool":"set_property","args":{"clip_id":a,"property":"opacity","value":0}}]})).unwrap_err();
    assert!(err.contains("locked"), "{err}");
    op(&mut s, "set_track", json!({"track_id":tb,"locked":false}));
    op(
        &mut s,
        "edit_sequence_source",
        json!({"sequence_id":sa,"expected_revision":1,"edits":[{"tool":"set_property","args":{"clip_id":a,"property":"opacity","value":0}}]}),
    );
    assert_eq!(pixel(&mut s, 2.5), vec![0., 0., 1., 1.]); // inner no longer hides blue
    let mut bad = s.project.clone();
    let c = bad.find_clip_mut(&ainst).unwrap();
    if let Source::Precomp { tracks, .. } = &mut c.source {
        Arc::make_mut(&mut tracks[0].clips[0]).duration = 0.12345;
    }
    assert!(kimo_core::sequence::validate_snapshot(&bad)
        .unwrap_err()
        .contains("stale"));
    assert!(render::render_frame(&bad, 0.25, &s.cache).is_err());
    // Deserialized/hand-constructed projects cannot mount the same linked
    // owner twice, even if both views share the very same allocation.
    let mut duplicate = s.project.clone();
    let mount = duplicate
        .tracks
        .iter()
        .flat_map(|t| &t.clips)
        .find(|c| c.id == ainst)
        .unwrap()
        .clone();
    duplicate.tracks[0].clips.push(mount);
    assert!(kimo_core::sequence::validate_snapshot(&duplicate)
        .unwrap_err()
        .contains("duplicate"));
}
#[test]
fn scoped_parent_edit_preserves_empty_link_placeholders_and_other_source_users() {
    let mut s = session();
    let ta = track(&mut s);
    let tb = track(&mut s);
    let a = solid(&mut s, &ta, 0., 1., [1., 0., 0.]);
    let ainst = group(&mut s, &[a]);
    let sa = publish(&mut s, &ainst, "A independently mounted");
    let b = solid(&mut s, &tb, 2., 1., [0., 0., 1.]);
    let binst = group(&mut s, &[b]);
    let sb = publish(&mut s, &binst, "parent B");
    let btrack = op(
        &mut s,
        "inspect_sequence_sources",
        json!({"sequence_id":sb}),
    )["tracks"][0]["id"]
        .clone();
    let child=op(&mut s,"place_sequence_instance",json!({"sequence_id":sa,"parent_sequence_id":sb,"expected_revision":1,"track_id":btrack,"start":0}))["clip_id"].as_str().unwrap().to_owned();
    assert_eq!(pixel(&mut s, 0.5), vec![1., 0., 0., 1.]);
    assert_eq!(pixel(&mut s, 2.5), vec![1., 0., 0., 1.]);
    let original_child = s.project.editorial.sequences[&sa].clone();
    let original_instance = serde_json::to_value(s.project.find_clip(&ainst).unwrap()).unwrap();
    let before = serde_json::to_vec(&s.project).unwrap();
    let undo = s.undo.len();
    let edit = json!({"sequence_id":sb,"expected_revision":2,"edits":[{"tool":"set_property","args":{"clip_id":child,"property":"opacity","value":0}}]});
    op(&mut s, "set_track", json!({"track_id":tb,"locked":true}));
    let locked_state = serde_json::to_vec(&s.project).unwrap();
    assert!(dispatch(&mut s, "edit_sequence_source", &edit)
        .unwrap_err()
        .contains("locked"));
    assert_eq!(serde_json::to_vec(&s.project).unwrap(), locked_state);
    op(&mut s, "undo", json!({}));
    assert_eq!(serde_json::to_vec(&s.project).unwrap(), before);
    assert_eq!(s.undo.len(), undo);
    op(&mut s, "edit_sequence_source", edit);
    assert_eq!(s.undo.len(), undo + 1);
    assert!(Arc::ptr_eq(
        &s.project.editorial.sequences[&sa],
        &original_child
    ));
    assert_eq!(
        serde_json::to_value(s.project.find_clip(&ainst).unwrap()).unwrap(),
        original_instance
    );
    let parent = &s.project.editorial.sequences[&sb];
    assert_eq!(parent.revision, 3);
    let authored = parent
        .tracks
        .iter()
        .flat_map(|t| &t.clips)
        .find(|c| c.id == child)
        .unwrap();
    match &authored.source {
        Source::Precomp {
            sequence_id,
            tracks,
            overrides,
        } => {
            assert_eq!(sequence_id.as_deref(), Some(sa.as_str()));
            assert!(tracks.is_empty() && overrides.is_empty());
        }
        _ => panic!("canonical linked child changed source kind"),
    }
    kimo_core::sequence::validate_snapshot(&s.project).unwrap();
    assert_eq!(pixel(&mut s, 0.5), vec![1., 0., 0., 1.]);
    assert_eq!(pixel(&mut s, 2.5), vec![0., 0., 1., 1.]);
    op(&mut s, "undo", json!({}));
    assert_eq!(serde_json::to_vec(&s.project).unwrap(), before);
    assert_eq!(pixel(&mut s, 2.5), vec![1., 0., 0., 1.]);
    op(&mut s, "redo", json!({}));
    assert_eq!(pixel(&mut s, 2.5), vec![0., 0., 1., 1.]);
}
#[test]
fn duplicate_split_and_detach_keep_independent_ids_and_rebind_local_matte() {
    let mut s = session();
    let t = track(&mut s);
    let t2 = track(&mut s);
    let m = solid(&mut s, &t, 0., 1., [1., 1., 1.]);
    let c = solid(&mut s, &t2, 0., 1., [0., 1., 0.]);
    op(
        &mut s,
        "set_track_matte",
        json!({"clip_id":c,"matte_clip_id":m}),
    );
    let g = group(&mut s, &[m.clone(), c.clone()]);
    let seq = publish(&mut s, &g, "Matte");
    let copy = op(&mut s, "duplicate_clip", json!({"clip_id":g,"start":2}))["clip_id"]
        .as_str()
        .unwrap()
        .to_string();
    let check = |p: &Project, id: &str| {
        let cl = p.find_clip(id).unwrap();
        let Source::Precomp {
            tracks,
            sequence_id,
            ..
        } = &cl.source
        else {
            panic!()
        };
        assert_eq!(sequence_id.as_ref(), Some(&seq));
        assert_eq!(
            tracks[1].clips[0]
                .mask
                .as_ref()
                .unwrap()
                .matte
                .as_ref()
                .unwrap()
                .source,
            tracks[0].clips[0].id
        );
    };
    check(&s.project, &g);
    check(&s.project, &copy);
    assert_ne!(ids(&s.project, &g), ids(&s.project, &copy));
    op(&mut s, "split_clip", json!({"clip_id":copy,"at":2.5}));
    let right = s
        .project
        .tracks
        .iter()
        .flat_map(|t| &t.clips)
        .find(|c| c.start == 2.5)
        .unwrap()
        .id
        .clone();
    check(&s.project, &right);
    assert_ne!(ids(&s.project, &copy), ids(&s.project, &right));
    op(&mut s, "detach_sequence_instance", json!({"clip_id":copy}));
    op(
        &mut s,
        "edit_sequence_source",
        json!({"sequence_id":seq,"edits":[{"tool":"set_property","args":{"clip_id":c,"property":"opacity","value":0}}]}),
    );
    assert_eq!(pixel(&mut s, 2.25), vec![0., 1., 0., 1.]);
    assert_eq!(pixel(&mut s, 2.75), vec![0., 0., 0., 1.]);
}
