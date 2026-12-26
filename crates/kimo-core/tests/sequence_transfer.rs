//! Public engine proof: canonical DAG transfer, real original media identity,
//! scope rebinding, independent forks, preserved pixels/PCM and rollback.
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
fn blank(s: &mut Session, name: &str, n: usize) -> (String, Vec<String>) {
    let x = op(
        s,
        "create_sequence_source",
        json!({"name":name,"track_count":n}),
    );
    (
        id(&x, "sequence_id"),
        x["track_ids"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap().to_owned())
            .collect(),
    )
}
fn place(s: &mut Session, seq: &str, track: &str, start: f64, src: f64, dur: f64) -> String {
    id(
        &op(
            s,
            "place_sequence_instance",
            json!({"sequence_id":seq,"track_id":track,"start":start,"source_in":src,"duration":dur}),
        ),
        "clip_id",
    )
}
fn pixels(s: &mut Session, t: f64) -> Vec<f32> {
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
            "kimo-source-transfer-{}-{}",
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

#[test]
fn imported_dependency_dag_preserves_actual_picture_pcm_and_original_path() {
    let d = Temp::new();
    let src_dir = d.0.join("origin");
    let dst_dir = d.0.join("destination");
    fs::create_dir_all(&src_dir).unwrap();
    fs::create_dir_all(&dst_dir).unwrap();
    let src_path = src_dir.join("sound.wav");
    let dst_path = dst_dir.join("sound.wav");
    let saved = src_dir.join("library.kimo");
    let mut tone = vec![0f32; 96000];
    for i in [12000usize, 30000] {
        tone[2 * i] = 0.125;
        tone[2 * i + 1] = -0.0625;
    }
    kimo_core::audio::write_wav(src_path.to_str().unwrap(), &tone).unwrap();
    kimo_core::audio::write_wav(dst_path.to_str().unwrap(), &vec![0.; 96000]).unwrap();
    assert_eq!(
        fs::metadata(&src_path).unwrap().len(),
        fs::metadata(&dst_path).unwrap().len()
    );
    let source_fp = kimo_core::proxy::fingerprint(&src_path).unwrap();

    let mut src = session();
    let v = tr(&mut src);
    let a = tr(&mut src);
    let picture = id(
        &op(
            &mut src,
            "add_clip",
            json!({"track_id":v,"source_type":"solid","start":0,"duration":1,"color":[1,0,0]}),
        ),
        "clip_id",
    );
    let mask = id(
        &op(
            &mut src,
            "add_clip",
            json!({"track_id":v,"source_type":"solid","start":0,"duration":1,"color":[0.5,0.5,0.5]}),
        ),
        "clip_id",
    );
    op(
        &mut src,
        "set_track_matte",
        json!({"clip_id":picture,"matte_clip_id":mask,"mode":"luma"}),
    );
    let asset = id(
        &op(&mut src, "import_media", json!({"path":src_path})),
        "asset_id",
    );
    let pcm = id(
        &op(
            &mut src,
            "add_audio_clip",
            json!({"asset_id":asset,"track_id":a,"start":0,"duration":1}),
        ),
        "clip_id",
    );
    let group = id(
        &op(
            &mut src,
            "group_clips",
            json!({"clip_ids":[picture,mask,pcm]}),
        ),
        "clip_id",
    );
    let child = id(
        &op(
            &mut src,
            "publish_sequence_source",
            json!({"clip_id":group,"name":"Child"}),
        ),
        "sequence_id",
    );
    let (root, tracks) = blank(&mut src, "Root", 1);
    op(
        &mut src,
        "place_sequence_instance",
        json!({"sequence_id":child,"parent_sequence_id":root,"track_id":tracks[0],"start":0,"duration":1}),
    );
    let unused = blank(&mut src, "Unrelated", 1).0;
    place(&mut src, &root, &a, 2., 0., 1.);
    let p_ref = pixels(&mut src, 2.25);
    assert!(p_ref.iter().any(|v| *v > 0.1));
    let pcm_ref = kimo_core::audio::mix_strict(&src.project).unwrap();
    assert!((pcm_ref[2 * (96000 + 12000)] - 0.125).abs() < 1e-4);

    // Persist a relative original plus a known full content identity; source
    // directory (not later destination cwd/base) must govern its resolution.
    src.project.base_dir = Some(src_dir.clone());
    src.project.assets.get_mut(&asset).unwrap().path = "sound.wav".into();
    src.project.deps = Some(BTreeMap::from([(
        "sound.wav".into(),
        kimo_core::deps::DepRecord {
            kind: "media".into(),
            rel_path: "sound.wav".into(),
            size: source_fp.stamp.bytes,
            sha256: source_fp.sha256.clone(),
            hash_mode: "full".into(),
            status: "ok".into(),
            ..Default::default()
        },
    )]));
    op(&mut src, "save_project", json!({"path":saved}));
    let source_file = fs::read(&saved).unwrap();

    let mut dst = session();
    dst.project.base_dir = Some(dst_dir.clone());
    let tr = tr(&mut dst);
    let decoy = id(
        &op(&mut dst, "import_media", json!({"path":dst_path})),
        "asset_id",
    );
    let historical = dst.undo.len();
    let transfer = op(
        &mut dst,
        "import_sequence_source",
        json!({"path":saved,"sequence_id":root,"expected_revision":2}),
    );
    assert_eq!(dst.undo.len(), historical + 1);
    assert_eq!(transfer["source_map"].as_object().unwrap().len(), 2);
    assert!(transfer["source_map"].get(&unused).is_none());
    let imported = id(&transfer, "sequence_id");
    let imported_child = transfer["source_map"][&child].as_str().unwrap().to_owned();
    let imported_asset = transfer["asset_map"][&asset].as_str().unwrap();
    assert_ne!(imported_asset, decoy);
    assert_eq!(transfer["media"][0]["sha256"], source_fp.sha256);
    assert_eq!(transfer["media"][0]["matches_recorded_identity"], true);
    assert_eq!(
        PathBuf::from(&dst.project.assets[imported_asset].path),
        fs::canonicalize(&src_path).unwrap()
    );
    let def = &dst.project.editorial.sequences[&imported_child];
    let cs: Vec<_> = def.tracks.iter().flat_map(|t| &t.clips).collect();
    assert!(cs.iter().all(|c| ![&picture, &mask, &pcm].contains(&&c.id)));
    let matte = cs
        .iter()
        .find_map(|c| c.mask.as_ref()?.matte.as_ref())
        .unwrap();
    assert!(cs.iter().any(|c| c.id == matte.source));
    assert_ne!(matte.source, mask);
    let inst = place(&mut dst, &imported, &tr, 0., 0., 1.);
    let inst2 = place(&mut dst, &imported, &tr, 2., 0.5, 0.5);
    assert_eq!(pixels(&mut dst, 0.25), p_ref);
    assert_eq!(pixels(&mut dst, 2.125), p_ref);
    let mixed = kimo_core::audio::mix_strict(&dst.project).unwrap();
    assert_eq!(&mixed[..96000], &pcm_ref[192000..288000]);
    assert_eq!(&mixed[192000..240000], &pcm_ref[240000..288000]);

    let cloned = op(
        &mut dst,
        "clone_sequence_source",
        json!({"sequence_id":imported,"name":"Fork"}),
    );
    let fork = id(&cloned, "sequence_id");
    let fork_child = cloned["source_map"][&imported_child]
        .as_str()
        .unwrap()
        .to_owned();
    assert_ne!(fork_child, imported_child);
    let fork_pic = dst.project.editorial.sequences[&fork_child]
        .tracks
        .iter()
        .flat_map(|t| &t.clips)
        .find(|c| c.mask.as_ref().is_some_and(|m| m.matte.is_some()))
        .unwrap()
        .id
        .clone();
    op(
        &mut dst,
        "edit_sequence_source",
        json!({"sequence_id":fork_child,"expected_revision":1,"edits":[{"tool":"set_property","args":{"clip_id":fork_pic,"property":"opacity","value":0}}]}),
    );
    let geometry = dst.project.find_clip(&inst2).unwrap().clone();
    op(
        &mut dst,
        "replace_sequence_instance",
        json!({"clip_id":inst2,"sequence_id":fork,"expected_revision":1}),
    );
    let now = dst.project.find_clip(&inst2).unwrap();
    assert_eq!(
        (now.start, now.in_point, now.duration, now.speed),
        (
            geometry.start,
            geometry.in_point,
            geometry.duration,
            geometry.speed
        )
    );
    assert_eq!(pixels(&mut dst, 0.25), p_ref);
    assert_ne!(pixels(&mut dst, 2.125), p_ref);
    assert_eq!(kimo_core::audio::mix_strict(&dst.project).unwrap(), mixed);
    op(&mut dst, "undo", json!({}));
    assert_eq!(pixels(&mut dst, 2.125), p_ref);
    op(&mut dst, "redo", json!({}));
    assert_ne!(pixels(&mut dst, 2.125), p_ref);

    bad(
        &mut dst,
        "delete_sequence_source",
        json!({"sequence_id":imported_child}),
        "still referenced",
    );
    bad(
        &mut dst,
        "delete_sequence_source",
        json!({"sequence_id":imported}),
        "still referenced",
    );
    op(
        &mut dst,
        "detach_sequence_instance",
        json!({"clip_id":inst}),
    );
    op(
        &mut dst,
        "delete_sequence_source",
        json!({"sequence_id":imported}),
    );
    op(
        &mut dst,
        "delete_sequence_source",
        json!({"sequence_id":imported_child}),
    );
    assert_eq!(pixels(&mut dst, 0.25), p_ref);
    assert_eq!(fs::read(&saved).unwrap(), source_file);

    // Same length and metadata, but different original bytes, cannot be
    // silently substituted against the recorded full fingerprint.
    fs::copy(&dst_path, &src_path).unwrap();
    bad(
        &mut dst,
        "import_sequence_source",
        json!({"path":saved,"sequence_id":root}),
        "original has changed",
    );
    fs::remove_file(&src_path).unwrap();
    bad(
        &mut dst,
        "import_sequence_source",
        json!({"path":saved,"sequence_id":root}),
        "original",
    );
}
use std::collections::BTreeMap;
#[test]
fn lifecycle_fails_atomically_on_stale_relink_short_source_lock_and_external_font() {
    let mut s = session();
    let tr = tr(&mut s);
    let (src, tracks) = blank(&mut s, "A", 1);
    let (short, short_tracks) = blank(&mut s, "B", 1);
    for (seq, ts, dur) in [(&src, &tracks, 1.), (&short, &short_tracks, 0.25)] {
        op(
            &mut s,
            "edit_sequence_source",
            json!({"sequence_id":seq,"expected_revision":1,"edits":[{"tool":"add_clip","args":{"track_id":ts[0],"source_type":"solid","start":0,"duration":dur,"color":[0.2,0.3,0.4]}}]}),
        );
    }
    let inst = place(&mut s, &src, &tr, 0., 0.5, 0.5);
    bad(
        &mut s,
        "clone_sequence_source",
        json!({"sequence_id":src,"expected_revision":1}),
        "stale",
    );
    bad(
        &mut s,
        "replace_sequence_instance",
        json!({"clip_id":inst,"sequence_id":short}),
        "too short",
    );
    let cloned = id(
        &op(
            &mut s,
            "clone_sequence_source",
            json!({"sequence_id":src,"expected_revision":2}),
        ),
        "sequence_id",
    );
    op(&mut s, "set_track", json!({"track_id":tr,"locked":true}));
    bad(
        &mut s,
        "replace_sequence_instance",
        json!({"clip_id":inst,"sequence_id":cloned}),
        "locked",
    );
    op(&mut s, "set_track", json!({"track_id":tr,"locked":false}));
    let Source::Precomp { tracks, .. } = &s.project.find_clip(&inst).unwrap().source else {
        panic!()
    };
    let generated = tracks[0].clips[0].id.clone();
    // A persisted incidental binding outside the projection must not become
    // stranded merely because the outer linked clip ID remains the same.
    s.project.find_clip_mut(&inst).unwrap().tags.push(generated);
    bad(
        &mut s,
        "replace_sequence_instance",
        json!({"clip_id":inst,"sequence_id":cloned}),
        "external bindings",
    );
    s.project.find_clip_mut(&inst).unwrap().tags.clear();
    op(
        &mut s,
        "replace_sequence_instance",
        json!({"clip_id":inst,"sequence_id":cloned}),
    );
    op(&mut s, "delete_sequence_source", json!({"sequence_id":src}));

    let d = Temp::new();
    let save = d.0.join("text.kimo");
    let (text, tracks) = blank(&mut s, "Text", 1);
    op(
        &mut s,
        "edit_sequence_source",
        json!({"sequence_id":text,"edits":[{"tool":"add_text","args":{"track_id":tracks[0],"text":"Font dependency","start":0,"duration":1}}]}),
    );
    op(&mut s, "save_project", json!({"path":save}));
    let mut dst = session();
    bad(
        &mut dst,
        "import_sequence_source",
        json!({"path":save,"sequence_id":text}),
        "external dependency",
    );
}
