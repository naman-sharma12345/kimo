//! Native descriptor rigs must not disappear into a legacy project source,
//! and labeled/auxiliary scenes need the reader version which knows them.
use kimo_core::{
    commands::{dispatch, Session},
    model::Source,
};
use serde_json::{json, Value};
use std::{
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};
struct Scratch(PathBuf);
impl Scratch {
    fn new() -> Self {
        static N: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "kimo-scene-schema-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir(&path).unwrap();
        Self(path)
    }
}
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
fn call(s: &mut Session, n: &str, a: Value) -> Value {
    dispatch(s, n, &a).unwrap_or_else(|e| panic!("{n}: {e}"))
}
fn setup() -> (Session, Value) {
    let mut s = Session::new();
    call(
        &mut s,
        "project_set",
        json!({"width":64,"height":48,"fps":24}),
    );
    let t = call(&mut s, "add_track", json!({}))["track_id"].clone();
    (s, t)
}
fn add(s: &mut Session, t: &Value, config: Value) -> Value {
    call(
        s,
        "add_scene3d",
        json!({"track_id":t,"start":0,"duration":1,"config":config}),
    )["clip_id"]
        .clone()
}
fn saved(p: &Path) -> Value {
    serde_json::from_slice(&std::fs::read(p).unwrap()).unwrap()
}
fn assert_rejected(s: &mut Session, cmd: &str, a: Value, msg: &str) {
    let before = serde_json::to_vec(&s.project).unwrap();
    let undo = s.undo.len();
    let e = dispatch(s, cmd, &a).unwrap_err();
    assert!(e.contains(msg), "{cmd}: {e}");
    assert_eq!(before, serde_json::to_vec(&s.project).unwrap());
    assert_eq!(undo, s.undo.len());
}
fn schema(s: &mut Session, p: &Path, history: bool) -> Value {
    call(
        s,
        "save_project",
        json!({"path":p,"with_history":history,"history_steps":0}),
    );
    saved(p)
}
fn write(p: &Path, v: &Value) {
    std::fs::write(p, serde_json::to_vec(v).unwrap()).unwrap();
}
#[test]
fn live_native_rig_never_deserializes_or_normalizes_to_empty_legacy_geometry() {
    let d = Scratch::new();
    let (mut s, t) = setup();
    let descriptor: Value =
        serde_json::from_str(include_str!("../../../examples/skin_rig/arm.json")).unwrap();
    let rig: kimo_core::threed::scene::Scene = serde_json::from_value(descriptor.clone()).unwrap();
    let packet: Value = serde_json::to_value(&rig).unwrap();
    assert_eq!(packet["sources"][0]["kind"], "skin");
    assert_eq!(
        packet["sources"][0]["skin"]["joints"][1]["keys"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    assert_rejected(
        &mut s,
        "add_scene3d",
        json!({"track_id":t,"start":0,"duration":1,"config":descriptor}),
        "not a timeline Scene3D config",
    );
    assert_rejected(
        &mut s,
        "add_scene3d",
        json!({"track_id":t,"start":0,"duration":1,"config":{"objects":[{"kind":"skin","skin":{}}]}}),
        "descriptor-only",
    );
    let id = add(&mut s, &t, json!({"objects":[{"kind":"box"}]}));
    let p = d.0.join("ordinary.kimo");
    let original = schema(&mut s, &p, false);
    assert_eq!(original["kimo"]["schema_version"], 2);
    let mut r = Session::new();
    call(&mut r, "load_project", json!({"path":p}));
    assert!(matches!(
        &r.project.find_clip(id.as_str().unwrap()).unwrap().source,
        Source::Scene3D(_)
    ));
    // Historical unrelated metadata remains permissive; only incompatible
    // known descriptor/skin fields and invalid object labels are refused.
    let mut old = original.clone();
    old["tracks"][0]["clips"][0]["source"]["comment"] = json!("legacy extra");
    let p = d.0.join("legacy-comment.kimo");
    write(&p, &old);
    call(&mut r, "load_project", json!({"path":p}));
    call(&mut s, "group_clips", json!({"clip_ids":[id]}));
    let nested = schema(&mut s, &d.0.join("nested.kimo"), false);
    // Find the actual scene source in serialized nested project and forge the known
    // incompatible shapes, rather than guessing serde's internally tagged key.
    fn scene_source(v: &mut Value) -> Option<&mut Value> {
        if v.get("type").and_then(Value::as_str) == Some("scene3_d") {
            return Some(v);
        }
        match v {
            Value::Object(o) => o.values_mut().find_map(scene_source),
            Value::Array(a) => a.iter_mut().find_map(scene_source),
            _ => None,
        }
    }
    for i in 0..3 {
        let mut bad = nested.clone();
        let raw = scene_source(&mut bad).unwrap();
        let error = match i {
            0 => {
                raw["sources"] = descriptor["sources"].clone();
                "not a timeline Scene3D config"
            }
            1 => {
                raw["objects"][0]["kind"] = json!("skin");
                "descriptor-only"
            }
            _ => {
                raw["objects"][0]["object_id"] = json!(0);
                "object_id"
            }
        };
        let p = d.0.join(format!("bad-{i}.kimo"));
        write(&p, &bad);
        assert_rejected(&mut r, "load_project", json!({"path":p}), error);
    }
}

#[test]
fn labeled_nested_source_and_aux_effect_force_schema4_and_old_headers_fail() {
    let d = Scratch::new();
    let (mut s, t) = setup();
    let id = add(
        &mut s,
        &t,
        json!({"objects":[{"kind":"box","object_id":65535}]}),
    );
    let group = call(&mut s, "group_clips", json!({"clip_ids":[id]}))["clip_id"].clone();
    let p = d.0.join("nested-labeled.kimo");
    let raw = schema(&mut s, &p, false);
    assert_eq!(raw["kimo"]["schema_version"], 4);
    let mut r = Session::new();
    call(&mut r, "load_project", json!({"path":p}));
    // Top-level find_clip intentionally does not address nested group members.
    let parent = r
        .project
        .find_clip(group.as_str().unwrap())
        .expect("restored group");
    let Source::Precomp { tracks, .. } = &parent.source else {
        panic!("group not restored")
    };
    let child = tracks
        .iter()
        .flat_map(|t| &t.clips)
        .find(|c| c.id == id.as_str().unwrap())
        .expect("restored nested clip");
    let Source::Scene3D(sc) = &child.source else {
        panic!("nested scene not restored")
    };
    assert_eq!(sc.objects[0].object_id, Some(65535));
    let mut bad = raw;
    bad["kimo"]["schema_version"] = json!(3);
    let p = d.0.join("old-label-header.kimo");
    write(&p, &bad);
    assert_rejected(
        &mut r,
        "load_project",
        json!({"path":p}),
        "schema_version 4",
    );
    // The depth consumer itself needs the new renderer, even without labels.
    let (mut a, t) = setup();
    let id = add(&mut a, &t, json!({"objects":[{"kind":"box"}]}));
    call(
        &mut a,
        "add_effect",
        json!({"clip_id":id,"kind":"depth_matte","params":{"depth":200,"feather":0}}),
    );
    let mut raw = schema(&mut a, &d.0.join("depth.kimo"), false);
    assert_eq!(raw["kimo"]["schema_version"], 4);
    raw["kimo"]["schema_version"] = json!(2);
    let p = d.0.join("old-depth-header.kimo");
    write(&p, &raw);
    assert_rejected(
        &mut r,
        "load_project",
        json!({"path":p}),
        "schema_version 4",
    );
}
#[test]
fn history_only_labels_force_schema4_even_when_active_project_is_legacy() {
    let d = Scratch::new();
    let (mut s, t) = setup();
    let id = add(
        &mut s,
        &t,
        json!({"objects":[{"kind":"box","object_id":90}]}),
    );
    call(&mut s, "checkpoint", json!({"name":"labeled"}));
    call(&mut s, "undo", json!({"steps":1}));
    assert!(s.project.find_clip(id.as_str().unwrap()).is_none());
    assert_eq!(
        schema(&mut s, &d.0.join("current.kimo"), false)["kimo"]["schema_version"],
        2
    );
    let p = d.0.join("history.kimo");
    let raw = schema(&mut s, &p, true);
    assert_eq!(raw["kimo"]["schema_version"], 4);
    let mut r = Session::new();
    call(
        &mut r,
        "load_project",
        json!({"path":p,"with_history":true,"restore":true}),
    );
    call(&mut r, "restore", json!({"name":"labeled"}));
    assert!(
        matches!(&r.project.find_clip(id.as_str().unwrap()).unwrap().source,Source::Scene3D(sc) if sc.objects[0].object_id==Some(90))
    );
    // Rebind a forged old-version header to the actual history hash so the
    // loader must inspect the snapshot, not dismiss it as unrelated history.
    let mut downgraded = raw;
    downgraded["kimo"]["schema_version"] = json!(3);
    write(&p, &downgraded);
    let mut h = 0xcbf29ce484222325u64;
    for b in std::fs::read(&p).unwrap() {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x100000001b3);
    }
    let hp = d.0.join("history.kimo.history");
    let mut history = saved(&hp);
    history["project_sha"] = json!(format!("{h:016x}"));
    write(&hp, &history);
    assert_rejected(
        &mut r,
        "load_project",
        json!({"path":p,"with_history":true}),
        "history snapshot",
    );
}
