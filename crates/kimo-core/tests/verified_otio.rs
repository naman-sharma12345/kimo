//! Native entry-point round trip and transactional refusals with real,
//! generated, silent CFR movie bytes. No private OTIO metadata is needed
//! for the foreign-document path; reviewed pool fingerprints are mandatory.
use kimo_core::commands::{dispatch, Session};
use serde_json::{json, Value};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
    sync::atomic::{AtomicU64, Ordering},
};
struct Temp(PathBuf);
impl Temp {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        loop {
            let d = std::env::temp_dir().join(format!(
                "kimo_verified_otio_{}_{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            match fs::create_dir(&d) {
                Ok(()) => return Self(d),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => panic!("{e}"),
            }
        }
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
fn op(s: &mut Session, n: &str, a: Value) -> Value {
    dispatch(s, n, &a).unwrap_or_else(|e| panic!("{n}: {e}"))
}
fn movie(p: &Path) {
    assert!(Command::new("ffmpeg")
        .args([
            "-v",
            "error",
            "-f",
            "lavfi",
            "-i",
            "testsrc2=s=32x24:r=24:d=1",
            "-threads",
            "1",
            "-an",
            "-c:v",
            "qtrle"
        ])
        .arg(p)
        .status()
        .unwrap()
        .success());
}
fn fresh() -> Session {
    let mut s = Session::new();
    op(
        &mut s,
        "project_set",
        json!({"fps":25,"width":32,"height":24}),
    );
    s
}
fn pinned(s: &mut Session, p: &Path) -> (String, String) {
    let a = op(s, "import_media", json!({"path":p}))["asset_id"]
        .as_str()
        .unwrap()
        .to_owned();
    op(s, "pin_original_media", json!({"asset_ids":[a]}));
    let hash = s.project.editorial.pinned_media[&a].sha256.clone();
    (a, hash)
}
fn bind(a: &str, sha: &str) -> Value {
    json!({"studio://plates/shot01":{"asset_id":a,"sha256":sha}})
}
fn cut(s: &mut Session, p: &Path) -> (Value, String) {
    let (a, h) = pinned(s, p);
    let b = bind(&a, &h);
    let t = op(s, "add_track", json!({"name":"Online Picture"}))["track_id"].clone();
    op(
        s,
        "add_clip",
        json!({"track_id":t,"source_type":"media","asset_id":a,"start":2./25.,"in_point":3./24.,"duration":9./25.}),
    );
    op(
        s,
        "add_clip",
        json!({"track_id":t,"source_type":"media","asset_id":a,"start":13./25.,"in_point":8./24.,"duration":6./25.}),
    );
    let out = op(
        s,
        "export_verified_otio",
        json!({"bindings":b,"track_id":t}),
    );
    (
        serde_json::from_str(out["content"].as_str().unwrap()).unwrap(),
        h,
    )
}
#[test]
fn pinned_mixed_clocks_relocate_and_foreign_edits_are_preserved() {
    let temp = Temp::new();
    let orig = temp.0.join("plate.mov");
    movie(&orig);
    let mut src = fresh();
    let (mut doc, h) = cut(&mut src, &orig);
    // Simulate a standard third-party writer which supplies arbitrary clip
    // names but no Kimo-specific metadata. A second drive/path is bound
    // by original bytes, not an OTIO filename or basename match.
    let track = &mut doc["tracks"]["children"][0];
    let children = track["children"].as_array_mut().unwrap();
    assert_eq!(children.len(), 4);
    for node in children {
        if node["OTIO_SCHEMA"] == "Clip.2" {
            assert_eq!(node["source_range"]["start_time"]["rate"], 24.);
            assert_eq!(node["source_range"]["duration"]["rate"], 25.);
            let r = &mut node["media_references"]["DEFAULT_MEDIA"];
            r.as_object_mut().unwrap().remove("metadata");
            node["name"] = json!("shot-01");
        }
    }
    let relocated = temp.0.join("different filename.mov");
    fs::copy(&orig, &relocated).unwrap();
    let mut dst = fresh();
    let (a, hash) = pinned(&mut dst, &relocated);
    assert_eq!(hash, h);
    let existing_track = op(&mut dst, "add_track", json!({"name":"Online Picture"}))["track_id"]
        .as_str()
        .unwrap()
        .to_owned();
    let existing_clip = op(
        &mut dst,
        "add_clip",
        json!({"track_id":existing_track,"source_type":"solid","start":0.,"duration":1.}),
    )["clip_id"]
        .as_str()
        .unwrap()
        .to_owned();
    op(
        &mut dst,
        "set_meta",
        json!({"id":existing_clip,"name":"shot-01"}),
    );
    let args = json!({"content":doc.to_string(),"bindings":bind(&a,&h)});
    let mut preview = args.clone();
    preview["dry_run"] = json!(true);
    let before = dst.project.next_id;
    let pre = op(&mut dst, "import_verified_otio", preview);
    assert_eq!(pre["cuts"], 2);
    assert_eq!(dst.project.next_id, before);
    let applied = op(&mut dst, "import_verified_otio", args);
    assert_eq!(pre["edit_map"], applied["edit_map"]);
    let t = dst
        .project
        .tracks
        .iter()
        .find(|t| Some(t.id.as_str()) == applied["track_id"].as_str())
        .unwrap();
    for (c, (st, si, n)) in t.clips.iter().zip([(2, 3, 9), (13, 8, 6)]) {
        assert_eq!(c.start, st as f64 / 25.);
        assert_eq!(c.duration, n as f64 / 25.);
        assert_eq!(c.in_point, si as f64 / 24.);
        assert!(c.audio.mute);
        assert!(c.name.is_none());
        let row = applied["edit_map"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["clip_id"] == c.id)
            .unwrap();
        assert_eq!(row["otio_label"], "shot-01");
    }
    assert!(t.name.is_empty());
    assert_eq!(applied["otio_track_label"], "Online Picture");
    assert_eq!(
        kimo_core::ext::names::resolve_ref(&dst.project, "clip", "@shot-01").unwrap(),
        existing_clip
    );
    assert_eq!(
        kimo_core::ext::names::resolve_ref(&dst.project, "track", "@Online Picture").unwrap(),
        existing_track
    );
    op(&mut dst, "undo", json!({}));
    assert!(dst
        .project
        .tracks
        .iter()
        .all(|t| Some(t.id.as_str()) != applied["track_id"].as_str()));
    op(&mut dst, "redo", json!({}));
    assert!(dst
        .project
        .tracks
        .iter()
        .any(|t| Some(t.id.as_str()) == applied["track_id"].as_str()));
}
#[test]
fn refusals_never_advance_destination_or_guess_a_path() {
    let tmp = Temp::new();
    let path = tmp.0.join("source.mov");
    movie(&path);
    let mut src = fresh();
    let (doc, h) = cut(&mut src, &path);
    let mut dst = fresh();
    let (a, _) = pinned(&mut dst, &path);
    let b = bind(&a, &h);
    let raw = doc.to_string();
    let mut cases = vec![(
        raw.replacen(
            "\"OTIO_SCHEMA\":\"Timeline.1\"",
            "\"OTIO_SCHEMA\":\"Timeline.1\",\"OTIO_SCHEMA\":\"Timeline.1\"",
            1,
        ),
        b.clone(),
        "duplicate",
    )];
    for (ptr,value,reason) in [
      ("/tracks/children/0/children/1/source_range/start_time/value",json!(2.5),"integer"),
      ("/tracks/children/0/children/1/source_range/duration/value",json!(10000),"extent"),
      ("/tracks/children/0/children/1/media_references/DEFAULT_MEDIA/target_url",json!("/never/opened/source.mov"),"binding"),
      ("/tracks/children/0/children/1/media_references/DEFAULT_MEDIA/metadata/kimo_original_v1/sha256",json!("wrong"),"pin"),
      ("/tracks/children/0/children/1/OTIO_SCHEMA",json!("Transition.1"),"unsupported"),
      ("/tracks/children/0/kind",json!("Audio"),"video track"),
    ] {let mut d=doc.clone();*d.pointer_mut(ptr).unwrap()=value;cases.push((d.to_string(),b.clone(),reason));}
    cases.push((raw.clone(), bind(&a, &"0".repeat(64)), "SHA-256"));
    let before = serde_json::to_value(&dst.project).unwrap();
    let id = dst.project.next_id;
    for (content, bindings, reason) in cases {
        let e = dispatch(
            &mut dst,
            "import_verified_otio",
            &json!({"content":content,"bindings":bindings}),
        )
        .unwrap_err();
        assert!(e.contains(reason), "{reason}: {e}");
        assert_eq!(dst.project.next_id, id);
        assert_eq!(serde_json::to_value(&dst.project).unwrap(), before);
    }
    let mut bytes = fs::read(&path).unwrap();
    let last = bytes.len() - 1;
    bytes[last] ^= 1;
    fs::write(&path, bytes).unwrap();
    let err = dispatch(
        &mut dst,
        "import_verified_otio",
        &json!({"content":raw,"bindings":b}),
    )
    .unwrap_err();
    assert!(err.contains("identity mismatch"), "{err}");
    assert_eq!(dst.project.next_id, id);
    assert_eq!(serde_json::to_value(&dst.project).unwrap(), before);
}
