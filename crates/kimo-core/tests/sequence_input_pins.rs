//! Public engine acceptance: exact resolved first font face, authored .cube
//! transform/intensity, content identity, immutable prepared picture and schema.
use kimo_core::{
    commands::{dispatch, Session},
    model::Source,
    render,
};
use serde_json::{json, Value};
use std::{collections::BTreeMap, fs, path::PathBuf};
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
        json!({"width":128,"height":80,"fps":24,"render_quality":"current","auto_motion_blur":0}),
    );
    s
}
fn img(s: &mut Session, t: f64) -> Vec<f32> {
    render::prepare_range(&s.project, &mut s.cache, t, t).unwrap();
    render::render_frame(&s.project, t, &s.cache).unwrap().d
}
fn bad(s: &mut Session, n: &str, a: Value, needle: &str) {
    let before = serde_json::to_vec(&s.project).unwrap();
    let old = (s.undo.len(), s.redo.len(), s.project.next_id);
    let e = dispatch(s, n, &a).expect_err(n);
    assert!(e.contains(needle), "{n}: {e}");
    assert_eq!(serde_json::to_vec(&s.project).unwrap(), before);
    assert_eq!((s.undo.len(), s.redo.len(), s.project.next_id), old);
}
struct Temp(PathBuf);
impl Temp {
    fn new() -> Self {
        let d = std::env::temp_dir().join(format!(
            "kimo-pinned-inputs-{}-{}",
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
fn content_pinned_font_and_lut_transfer_preserves_render_and_refuses_substitution() {
    let d = Temp::new();
    let src_dir = d.0.join("library");
    let dst_dir = d.0.join("edit");
    fs::create_dir_all(&src_dir).unwrap();
    fs::create_dir_all(&dst_dir).unwrap();
    let font_src =
        kimo_core::text::system_fallback_font().expect("test runner needs a system fallback font");
    let font_ext = font_src.extension().unwrap().to_str().unwrap();
    let font_name = format!("title.{font_ext}");
    let font = src_dir.join(&font_name);
    fs::copy(font_src, &font).unwrap();
    let font_bytes = fs::read(&font).unwrap();
    fs::write(dst_dir.join(&font_name), vec![0; font_bytes.len()]).unwrap();
    let cube = src_dir.join("grade.cube");
    let cube_bytes=b"TITLE \"Pinned grade\"\nLUT_3D_SIZE 2\nDOMAIN_MIN -0.2 0.0 0.0\nDOMAIN_MAX 1.2 1.0 1.0\n0.1 0.0 0.2\n0.8 0.0 0.2\n0.1 0.7 0.2\n0.8 0.7 0.2\n0.1 0.0 0.9\n0.8 0.0 0.9\n0.1 0.7 0.9\n0.8 0.7 0.9\n".to_vec();
    fs::write(&cube, &cube_bytes).unwrap();
    let mut decoy = cube_bytes.clone();
    let at = decoy.windows(3).position(|v| v == b"0.1").unwrap();
    decoy[at + 2] = b'6';
    assert_eq!(decoy.len(), cube_bytes.len());
    fs::write(dst_dir.join("grade.cube"), &decoy).unwrap();
    let saved = src_dir.join("library.kimo");
    let final_file = dst_dir.join("edit.kimo");

    let mut src = session();
    op(&mut src, "save_project", json!({"path":saved})); // project-relative paths, same native resolver as render
    let v = id(&op(&mut src, "add_track", json!({})), "track_id");
    let t = id(&op(&mut src, "add_track", json!({})), "track_id");
    let bg = id(
        &op(
            &mut src,
            "add_clip",
            json!({"track_id":v,"source_type":"solid","start":0,"duration":1,"color":[0.2,0.4,0.7]}),
        ),
        "clip_id",
    );
    let fx = id(
        &op(
            &mut src,
            "add_effect",
            json!({"clip_id":bg,"kind":"lut","params":{"intensity":0.35},"strings":{"path":"grade.cube"}}),
        ),
        "effect_id",
    );
    op(
        &mut src,
        "set_keyframe",
        json!({"clip_id":bg,"effect_id":fx,"property":"intensity","time":0,"value":0.2}),
    );
    op(
        &mut src,
        "set_keyframe",
        json!({"clip_id":bg,"effect_id":fx,"property":"intensity","time":1,"value":0.8}),
    );
    let title = id(
        &op(
            &mut src,
            "add_text",
            json!({"track_id":t,"text":"TITLE","font":font_name,"size":32,"start":0,"duration":1,"color":[1,1,1],"letter_spacing":1.5}),
        ),
        "clip_id",
    );
    op(
        &mut src,
        "set_property",
        json!({"clip_id":title,"property":"y","value":-5}),
    );
    let group = id(
        &op(&mut src, "group_clips", json!({"clip_ids":[bg,title]})),
        "clip_id",
    );
    let seq = id(
        &op(
            &mut src,
            "publish_sequence_source",
            json!({"clip_id":group,"name":"Title package"}),
        ),
        "sequence_id",
    );
    let expected = img(&mut src, 0.5);
    assert!(
        expected
            .chunks_exact(4)
            .any(|p| p[0] > 0.9 && p[1] > 0.9 && p[2] > 0.9),
        "actual title must render"
    );
    assert!(
        (expected[0] - 0.2).abs() > 0.01,
        "actual LUT must affect background"
    );
    let mut records = BTreeMap::new();
    for (path, stored, kind) in [
        (&font, font_name.as_str(), "font"),
        (&cube, "grade.cube", "lut"),
    ] {
        let f = kimo_core::proxy::fingerprint(path).unwrap();
        records.insert(
            stored.into(),
            kimo_core::deps::DepRecord {
                kind: kind.into(),
                rel_path: stored.into(),
                size: f.stamp.bytes,
                sha256: f.sha256,
                hash_mode: "full".into(),
                status: "ok".into(),
                ..Default::default()
            },
        );
    }
    src.project.deps = Some(records);
    op(&mut src, "save_project", json!({"path":saved}));
    let original_project = fs::read(&saved).unwrap();

    let mut dst = session();
    op(&mut dst, "save_project", json!({"path":final_file}));
    let v = id(&op(&mut dst, "add_track", json!({})), "track_id");
    let transfer = op(
        &mut dst,
        "import_sequence_source",
        json!({"path":saved,"sequence_id":seq,"expected_revision":1}),
    );
    let imported = id(&transfer, "sequence_id");
    assert_eq!(transfer["pinned_inputs"].as_array().unwrap().len(), 2);
    assert_eq!(dst.project.editorial.pinned_sequence_inputs.len(), 2);
    for q in transfer["pinned_inputs"].as_array().unwrap() {
        assert_eq!(q["matches_recorded_identity"], true);
        let path = PathBuf::from(q["path"].as_str().unwrap());
        assert!(path.starts_with(fs::canonicalize(&src_dir).unwrap()));
        assert_eq!(
            q["sha256"],
            kimo_core::proxy::fingerprint(&path).unwrap().sha256
        );
        if q["kind"] == "font" {
            assert_eq!(q["font_face_index"], 0)
        }
    }
    let canonical = &dst.project.editorial.sequences[&imported];
    let txt = canonical
        .tracks
        .iter()
        .flat_map(|t| &t.clips)
        .find(|c| matches!(c.source, Source::Text { .. }))
        .unwrap();
    if let Source::Text {
        font: bound,
        letter_spacing,
        ..
    } = &txt.source
    {
        assert_eq!(PathBuf::from(bound), fs::canonicalize(&font).unwrap());
        assert_eq!(*letter_spacing, 1.5);
    }
    let e = canonical
        .tracks
        .iter()
        .flat_map(|t| &t.clips)
        .flat_map(|c| &c.effects)
        .find(|e| e.kind == "lut")
        .unwrap();
    assert_eq!(e.params["intensity"].keys.len(), 2);
    assert_eq!(
        PathBuf::from(&e.strings["path"]),
        fs::canonicalize(&cube).unwrap()
    );
    let instance = id(
        &op(
            &mut dst,
            "place_sequence_instance",
            json!({"sequence_id":imported,"track_id":v,"start":0,"duration":1}),
        ),
        "clip_id",
    );
    assert_eq!(img(&mut dst, 0.5), expected);
    assert_eq!(fs::read(&saved).unwrap(), original_project);
    op(
        &mut dst,
        "save_project",
        json!({"path":final_file,"with_history":true}),
    );
    let file: Value = serde_json::from_slice(&fs::read(&final_file).unwrap()).unwrap();
    assert_eq!(file["kimo"]["schema_version"], 9);
    let mut old_reader = file.clone();
    old_reader["kimo"]["schema_version"] = json!(8);
    let forged = dst_dir.join("downgraded.kimo");
    fs::write(&forged, serde_json::to_vec(&old_reader).unwrap()).unwrap();
    let mut reopened = session();
    bad(
        &mut reopened,
        "load_project",
        json!({"path":forged}),
        "schema_version 9",
    );
    op(
        &mut reopened,
        "load_project",
        json!({"path":final_file,"restore":true,"with_history":true}),
    );
    assert_eq!(img(&mut reopened, 0.5), expected);
    // The prepared render holds immutable exact bytes; replacing the source
    // files mid-window cannot change its pixels, even if size is identical.
    fs::write(&cube, &decoy).unwrap();
    assert_eq!(
        render::render_frame(&reopened.project, 0.5, &reopened.cache)
            .unwrap()
            .d,
        expected
    );
    let mismatch =
        render::prepare_range(&reopened.project, &mut reopened.cache, 0.5, 0.5).unwrap_err();
    assert!(mismatch.contains("content identity mismatch"), "{mismatch}");
    bad(
        &mut reopened,
        "import_sequence_source",
        json!({"path":saved,"sequence_id":seq}),
        "recorded content identity",
    );
    fs::write(&cube, &cube_bytes).unwrap();
    fs::remove_file(&font).unwrap();
    let missing =
        render::prepare_range(&reopened.project, &mut reopened.cache, 0.5, 0.5).unwrap_err();
    assert!(missing.contains("title."), "{missing}");
    let mut altered_font = font_bytes.clone();
    let last = altered_font.len() - 1;
    altered_font[last] ^= 1;
    fs::write(&font, &altered_font).unwrap();
    assert!(
        render::prepare_range(&reopened.project, &mut reopened.cache, 0.5, 0.5)
            .unwrap_err()
            .contains("content identity mismatch")
    );
    fs::write(&font, &font_bytes).unwrap();
    assert_eq!(img(&mut reopened, 0.5), expected);
    op(
        &mut reopened,
        "detach_sequence_instance",
        json!({"clip_id":instance}),
    );
    op(
        &mut reopened,
        "delete_sequence_source",
        json!({"sequence_id":imported}),
    );
    assert_eq!(img(&mut reopened, 0.5), expected);
    fs::write(&cube, &decoy).unwrap();
    assert!(
        render::prepare_range(&reopened.project, &mut reopened.cache, 0.5, 0.5)
            .unwrap_err()
            .contains("content identity mismatch")
    );
}
