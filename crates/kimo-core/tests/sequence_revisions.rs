//! Native editorial version proof: exact picture/PCM, two differently trimmed
//! live instances, shared-child isolation, monotonic revision and rollback.
use kimo_core::{
    commands::{dispatch, Session},
    model::Source,
    render,
};
use serde_json::{json, Value};
use std::{fs, path::PathBuf};
fn op(s: &mut Session, n: &str, a: Value) -> Value {
    dispatch(s, n, &a).unwrap_or_else(|e| panic!("{n}: {e}"))
}
fn id(v: &Value, k: &str) -> String {
    v[k].as_str().unwrap().to_owned()
}
fn session() -> Session {
    let mut s = Session::new();
    op(
        &mut s,
        "project_set",
        json!({"width":64,"height":64,"fps":24,"render_quality":"current","auto_motion_blur":0}),
    );
    s
}
fn tr(s: &mut Session) -> String {
    id(&op(s, "add_track", json!({})), "track_id")
}
fn blank(s: &mut Session, name: &str) -> (String, String) {
    let a = op(s, "create_sequence_source", json!({"name":name}));
    (
        id(&a, "sequence_id"),
        a["track_ids"][0].as_str().unwrap().to_owned(),
    )
}
fn pix(s: &mut Session, t: f64) -> Vec<f32> {
    render::prepare_range(&s.project, &mut s.cache, t, t).unwrap();
    render::render_frame(&s.project, t, &s.cache).unwrap().d
}
fn bad(s: &mut Session, n: &str, a: Value, needle: &str) {
    let before = serde_json::to_vec(&s.project).unwrap();
    let history = (s.undo.len(), s.redo.len(), s.project.next_id);
    let e = dispatch(s, n, &a).expect_err(n);
    assert!(e.contains(needle), "{n}: {e}");
    assert_eq!(serde_json::to_vec(&s.project).unwrap(), before);
    assert_eq!((s.undo.len(), s.redo.len(), s.project.next_id), history);
}
struct Temp(PathBuf);
impl Temp {
    fn new() -> Self {
        let d = std::env::temp_dir().join(format!(
            "kimo-sequence-versions-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&d).unwrap();
        Self(d)
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
fn projections(s: &Session, id: &str) -> Vec<String> {
    fn walk(c: &kimo_core::model::Clip, ids: &mut Vec<String>) {
        ids.push(c.id.clone());
        if let Source::Precomp { tracks, .. } = &c.source {
            for c in tracks.iter().flat_map(|t| &t.clips) {
                walk(c, ids)
            }
        }
    }
    let mut ids = vec![];
    walk(s.project.find_clip(id).unwrap(), &mut ids);
    ids
}

#[test]
fn restore_isolates_shared_descendants_and_recovers_every_picture_and_pcm_sample() {
    let d = Temp::new();
    let wav = d.0.join("impulses.wav");
    let saved = d.0.join("versions.kimo");
    let mut tone = vec![0f32; 96000];
    for i in [12000usize, 30000] {
        tone[2 * i] = 0.125;
        tone[2 * i + 1] = -0.0625;
    }
    kimo_core::audio::write_wav(wav.to_str().unwrap(), &tone).unwrap();
    let mut s = session();
    let v = tr(&mut s);
    let a = tr(&mut s);
    let pic = id(
        &op(
            &mut s,
            "add_clip",
            json!({"track_id":v,"source_type":"solid","start":0,"duration":1,"color":[1,0,0]}),
        ),
        "clip_id",
    );
    let asset = id(&op(&mut s, "import_media", json!({"path":wav})), "asset_id");
    let pcm = id(
        &op(
            &mut s,
            "add_audio_clip",
            json!({"asset_id":asset,"track_id":a,"start":0,"duration":1}),
        ),
        "clip_id",
    );
    let grp = id(
        &op(&mut s, "group_clips", json!({"clip_ids":[pic,pcm]})),
        "clip_id",
    );
    let child = id(
        &op(
            &mut s,
            "publish_sequence_source",
            json!({"clip_id":grp,"name":"Shared child"}),
        ),
        "sequence_id",
    );
    let (root, local) = blank(&mut s, "Editorial cut");
    op(
        &mut s,
        "place_sequence_instance",
        json!({"sequence_id":child,"parent_sequence_id":root,"track_id":local,"start":0,"duration":1}),
    );
    let first = id(
        &op(
            &mut s,
            "place_sequence_instance",
            json!({"sequence_id":root,"track_id":a,"start":2,"duration":1}),
        ),
        "clip_id",
    );
    let second = id(
        &op(
            &mut s,
            "place_sequence_instance",
            json!({"sequence_id":root,"track_id":a,"start":4,"source_in":0.5,"duration":0.5}),
        ),
        "clip_id",
    );
    let before = kimo_core::audio::mix_strict(&s.project).unwrap();
    let frames = [0.25, 2.25, 4.125];
    let red: Vec<_> = frames.into_iter().map(|t| pix(&mut s, t)).collect();
    assert!(red.iter().all(|f| f[0] == 1. && f[1] == 0.));
    let first_ids = projections(&s, &first);
    let second_ids = projections(&s, &second);
    let h = s.undo.len();
    let mark = op(
        &mut s,
        "save_sequence_revision",
        json!({"sequence_id":root,"label":"Approved v1","expected_revision":2}),
    );
    assert_eq!(mark["dependency_sources"], 1);
    assert_eq!(s.undo.len(), h + 1);
    bad(
        &mut s,
        "save_sequence_revision",
        json!({"sequence_id":root,"label":"Approved v1"}),
        "label already exists",
    );
    let versions = op(
        &mut s,
        "list_sequence_revisions",
        json!({"sequence_id":root,"label":"Approved v1","inspect_source_id":child}),
    );
    assert_eq!(versions["changed_dependency_ids"], json!([]));
    assert_eq!(versions["definition"]["revision"], 1);

    op(
        &mut s,
        "edit_sequence_source",
        json!({"sequence_id":child,"expected_revision":1,"edits":[
            {"tool":"set_property","args":{"clip_id":pic,"property":"opacity","value":0}},
            {"tool":"set_audio","args":{"clip_id":pcm,"volume":0.5}}
        ]}),
    );
    let edited = kimo_core::audio::mix_strict(&s.project).unwrap();
    for (x, y) in before.iter().zip(&edited) {
        assert!((x * 0.5 - y).abs() < 2e-6);
    }
    for t in frames {
        assert_eq!(pix(&mut s, t)[0], 0.);
    }
    let changed = op(
        &mut s,
        "list_sequence_revisions",
        json!({"sequence_id":root,"label":"Approved v1"}),
    );
    assert_eq!(changed["changed_dependency_ids"], json!([child]));
    bad(
        &mut s,
        "restore_sequence_revision",
        json!({"sequence_id":root,"label":"Approved v1","expected_revision":1}),
        "stale",
    );
    op(&mut s, "set_track", json!({"track_id":a,"locked":true}));
    bad(
        &mut s,
        "restore_sequence_revision",
        json!({"sequence_id":root,"label":"Approved v1","expected_revision":2}),
        "locked",
    );
    op(&mut s, "set_track", json!({"track_id":a,"locked":false}));
    let h = s.undo.len();
    let restore = op(
        &mut s,
        "restore_sequence_revision",
        json!({"sequence_id":root,"label":"Approved v1","expected_revision":2}),
    );
    assert_eq!(restore["revision"], 3);
    assert_eq!(restore["source_map"][&root], root);
    let historical_child = restore["source_map"][&child].as_str().unwrap().to_owned();
    assert_ne!(historical_child, child);
    assert_eq!(
        restore["forked_dependency_sources"],
        json!([historical_child])
    );
    assert_eq!(s.undo.len(), h + 1);
    assert_eq!(s.project.editorial.sequences[&child].revision, 2);
    assert_eq!(projections(&s, &first), first_ids);
    assert_eq!(projections(&s, &second), second_ids);
    assert_eq!(
        pix(&mut s, frames[0])[0],
        0.,
        "unrelated child instance must remain edited"
    );
    assert_eq!(pix(&mut s, frames[1]), red[1]);
    assert_eq!(pix(&mut s, frames[2]), red[2]);
    let restored = kimo_core::audio::mix_strict(&s.project).unwrap();
    for (i, (x, y)) in before.iter().zip(&restored).enumerate() {
        let expected = if i < 96000 { x * 0.5 } else { *x };
        assert!((expected - y).abs() < 2e-6, "sample {i}: {expected} {y}");
    }
    let h = s.undo.len();
    let n = s.project.editorial.sequences.len();
    let same = op(
        &mut s,
        "restore_sequence_revision",
        json!({"sequence_id":root,"label":"Approved v1","expected_revision":3}),
    );
    assert_eq!(same["unchanged"], true);
    assert_eq!(same["source_map"][&child], historical_child);
    assert_eq!(s.project.editorial.sequences.len(), n);
    assert_eq!(s.undo.len(), h);
    op(&mut s, "undo", json!({}));
    assert_eq!(kimo_core::audio::mix_strict(&s.project).unwrap(), edited);
    assert_eq!(pix(&mut s, frames[1])[0], 0.);
    op(&mut s, "redo", json!({}));
    assert_eq!(kimo_core::audio::mix_strict(&s.project).unwrap(), restored);
    op(
        &mut s,
        "save_project",
        json!({"path":saved,"with_history":true}),
    );
    let file: Value = serde_json::from_slice(&fs::read(&saved).unwrap()).unwrap();
    assert_eq!(file["kimo"]["schema_version"], 10);
    let older = d.0.join("downgraded.kimo");
    let mut invalid = file.clone();
    invalid["kimo"]["schema_version"] = json!(9);
    fs::write(&older, serde_json::to_vec(&invalid).unwrap()).unwrap();
    let mut reopened = session();
    bad(
        &mut reopened,
        "load_project",
        json!({"path":older}),
        "schema_version 10",
    );
    op(
        &mut reopened,
        "load_project",
        json!({"path":saved,"with_history":true,"restore":true}),
    );
    assert_eq!(projections(&reopened, &second), second_ids);
    assert_eq!(
        kimo_core::audio::mix_strict(&reopened.project).unwrap(),
        restored
    );
    assert_eq!(pix(&mut reopened, frames[2]), red[2]);
    for c in [&first, &second] {
        op(
            &mut reopened,
            "detach_sequence_instance",
            json!({"clip_id":c}),
        );
    }
    bad(
        &mut reopened,
        "delete_sequence_source",
        json!({"sequence_id":root}),
        "named saved revisions",
    );
    op(
        &mut reopened,
        "delete_sequence_revision",
        json!({"sequence_id":root,"label":"Approved v1","expected_revision":3}),
    );
    op(
        &mut reopened,
        "delete_sequence_source",
        json!({"sequence_id":root}),
    );
    assert_eq!(
        kimo_core::audio::mix_strict(&reopened.project).unwrap(),
        restored
    );
}

#[test]
fn version_admission_preserves_locked_canonical_tracks_and_historical_media() {
    let d = Temp::new();
    let wav = d.0.join("sample.wav");
    kimo_core::audio::write_wav(wav.to_str().unwrap(), &vec![0.; 192000]).unwrap();
    let mut s = session();
    let t = tr(&mut s);
    let (root, local) = blank(&mut s, "Growing edit");
    let add = op(
        &mut s,
        "edit_sequence_source",
        json!({"sequence_id":root,"edits":[{"tool":"add_clip","args":{"track_id":local,"source_type":"solid","start":0,"duration":1,"color":[0.2,0.3,0.4]}}]}),
    );
    let c = add["results"][0]["clip_id"].as_str().unwrap().to_owned();
    op(
        &mut s,
        "save_sequence_revision",
        json!({"sequence_id":root,"label":"Short"}),
    );
    op(
        &mut s,
        "edit_sequence_source",
        json!({"sequence_id":root,"edits":[{"tool":"trim_clip","args":{"clip_id":c,"duration":2}}]}),
    );
    let instance = id(
        &op(
            &mut s,
            "place_sequence_instance",
            json!({"sequence_id":root,"track_id":t,"start":0,"source_in":1.0,"duration":1.0}),
        ),
        "clip_id",
    );
    bad(
        &mut s,
        "restore_sequence_revision",
        json!({"sequence_id":root,"label":"Short"}),
        "too short",
    );
    op(&mut s, "delete_clip", json!({"clip_id":instance}));
    op(
        &mut s,
        "edit_sequence_source",
        json!({"sequence_id":root,"edits":[{"tool":"set_track","args":{"track_id":local,"locked":true}}]}),
    );
    bad(
        &mut s,
        "restore_sequence_revision",
        json!({"sequence_id":root,"label":"Short"}),
        "canonical track",
    );
    op(
        &mut s,
        "edit_sequence_source",
        json!({"sequence_id":root,"edits":[{"tool":"set_track","args":{"track_id":local,"locked":false}}]}),
    );
    op(
        &mut s,
        "restore_sequence_revision",
        json!({"sequence_id":root,"label":"Short"}),
    );

    // Asset referenced only by an unplaced historical definition remains a
    // required pool identity even after all live definitions stop using it.
    let asset = id(&op(&mut s, "import_media", json!({"path":wav})), "asset_id");
    let (hist, tr) = blank(&mut s, "Archived source");
    let a = op(
        &mut s,
        "edit_sequence_source",
        json!({"sequence_id":hist,"edits":[{"tool":"add_clip","args":{"track_id":tr,"source_type":"media","asset_id":asset,"start":0,"duration":1}}]}),
    );
    let media = a["results"][0]["clip_id"].as_str().unwrap().to_owned();
    op(
        &mut s,
        "save_sequence_revision",
        json!({"sequence_id":hist,"label":"With audio"}),
    );
    op(
        &mut s,
        "edit_sequence_source",
        json!({"sequence_id":hist,"edits":[{"tool":"delete_clip","args":{"clip_id":media}}]}),
    );
    let p = d.0.join("archive.kimo");
    op(&mut s, "save_project", json!({"path":p}));
    let file: Value = serde_json::from_slice(&fs::read(&p).unwrap()).unwrap();
    let mut missing = file.clone();
    missing["assets"].as_object_mut().unwrap().remove(&asset);
    let bad_media = d.0.join("missing-asset.kimo");
    fs::write(&bad_media, serde_json::to_vec(&missing).unwrap()).unwrap();
    let mut reopened = session();
    bad(
        &mut reopened,
        "load_project",
        json!({"path":bad_media}),
        "missing media-pool asset",
    );
    let mut unrelated = file.clone();
    let q =
        unrelated["editorial"]["sequence_versions"][&hist]["With audio"]["sources"][&hist].clone();
    unrelated["editorial"]["sequence_versions"][&hist]["With audio"]["sources"]["extra"] = q;
    let extra = d.0.join("extra-source.kimo");
    fs::write(&extra, serde_json::to_vec(&unrelated).unwrap()).unwrap();
    bad(
        &mut reopened,
        "load_project",
        json!({"path":extra}),
        "exact dependency closure",
    );
    op(
        &mut reopened,
        "load_project",
        json!({"path":p,"restore":true}),
    );
    op(
        &mut reopened,
        "restore_sequence_revision",
        json!({"sequence_id":hist,"label":"With audio"}),
    );
    assert!(reopened.project.editorial.sequences[&hist]
        .tracks
        .iter()
        .flat_map(|t| &t.clips)
        .any(|c| matches!(&c.source,Source::Media{asset:a} if a==&asset)));
}
