//! Real journal generations: kill a process after acknowledged commits,
//! verify history and original media base in a fresh session, and exercise
//! damaged records and storage failure without replaying editor side effects.
use kimo_core::{
    commands::{dispatch, Session},
    model::Asset,
};
use serde_json::{json, Value};
use std::{
    path::{Path, PathBuf},
    sync::atomic::{AtomicUsize, Ordering},
};
fn op(s: &mut Session, n: &str, a: Value) -> Value {
    dispatch(s, n, &a).unwrap_or_else(|e| panic!("{n}: {e}"))
}
struct Dir(PathBuf);
impl Dir {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        // Several tests create journals simultaneously, including two
        // subprocess-crash cases. Windows wall-clock precision is not a
        // uniqueness guarantee; claim one path exclusively before any writes.
        for _ in 0..64 {
            let d = std::env::temp_dir().join(format!(
                "kimo-journal-{}-{stamp}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            match std::fs::create_dir(&d) {
                Ok(()) => return Self(d),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => panic!("create journal fixture directory: {e}"),
            }
        }
        panic!("cannot allocate unique journal fixture directory")
    }
}
impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
fn enable(s: &mut Session, d: &Path, keep: usize) -> Value {
    let q = op(
        s,
        "set_autosave",
        json!({"enabled":true,"mode":"journal","interval_s":3600,"keep":keep,"history_steps":20,"dir":d}),
    );
    assert_eq!(q["baseline"]["durable"], true, "{q}");
    q
}
fn logged(s: &mut Session, n: &str, a: Value) -> Value {
    let r = op(s, n, a);
    assert_eq!(r["autosave"]["durable"], true, "{n}: {r}");
    r
}
fn rows(s: &mut Session) -> Vec<Value> {
    op(s, "list_autosaves", json!({}))["autosaves"]
        .as_array()
        .unwrap()
        .clone()
}
fn make_shape(s: &mut Session, tr: &Value) -> Value {
    logged(s,"add_shape",json!({"track_id":tr,"shape":"rect","width":12,"height":10,"start":0,"duration":1,"fill":[0.9,0.2,0.1]}))["clip_id"].clone()
}
#[test]
#[ignore]
fn journal_crash_child() {
    let Some(root) = std::env::var_os("KIMO_TEST_JOURNAL_CHILD") else {
        return;
    };
    let root = PathBuf::from(root);
    let journal = root.join("journal");
    let original = root.join("original");
    std::fs::create_dir(&original).unwrap();
    let mut s = Session::new();
    op(
        &mut s,
        "project_set",
        json!({"width":64,"height":64,"fps":24}),
    );
    s.project.base_dir = Some(original.clone());
    // Real media path with a relative locator. This path must not become
    // relative to the recovery directory after the editor process dies.
    let wav = original.join("voice.wav");
    kimo_core::audio::write_wav(wav.to_str().unwrap(), &vec![0.125; 9600]).unwrap();
    let asset = op(&mut s, "import_media", json!({"path":wav}))["asset_id"]
        .as_str()
        .unwrap()
        .to_owned();
    s.project.assets.get_mut(&asset).unwrap().path = "voice.wav".into();
    enable(&mut s, &journal, 5);
    let tr = logged(&mut s, "add_track", json!({}))["track_id"].clone();
    let pic = make_shape(&mut s, &tr);
    logged(&mut s, "checkpoint", json!({"name":"shape"}));
    logged(
        &mut s,
        "set_property",
        json!({"clip_id":pic,"property":"x","value":17}),
    );
    // A read-only-marked Undo had been omitted by old autosaves.
    logged(&mut s, "undo", json!({}));
    let acknowledged = json!({"project":s.project,"asset":asset,"shape":pic,"undo_labels":s.undo_labels,"redo_labels":s.redo_labels});
    if std::env::var_os("KIMO_TEST_EXPECT_BOUNDARY").is_some() {
        let (clean, meta) = kimo_core::observe::split_meta(
            &json!({"track_id":tr,"source_type":"solid","color":[0.,1.,0.],"start":1.2,"duration":1.,"expect":{"visible":"@missing","at":1.3},"observe":"numbers"}),
        );
        kimo_core::observe::begin(&mut s, &meta).unwrap();
        let tentative = op(&mut s, "add_clip", clean);
        assert!(
            tentative.get("autosave").is_none(),
            "tentative edit cannot publish a generation"
        );
        assert_ne!(
            serde_json::to_value(&s.project).unwrap(),
            acknowledged["project"]
        );
        // Deliberately never finish the postcondition. The parent kills the
        // process in the exact window that used to publish tentative state.
    }
    std::fs::write(root.join("ack"), serde_json::to_vec(&acknowledged).unwrap()).unwrap();
    // The parent kills this process; no Rust destructors or final flush.
    loop {
        std::thread::sleep(std::time::Duration::from_secs(1));
    }
}
fn assert_death_recovery(tentative: bool) {
    let dir = Dir::new();
    let mut command = std::process::Command::new(std::env::current_exe().unwrap());
    if tentative {
        command.env("KIMO_TEST_EXPECT_BOUNDARY", "1");
    }
    let mut child = command
        .args(["--ignored", "--exact", "journal_crash_child", "--nocapture"])
        .env("KIMO_TEST_JOURNAL_CHILD", &dir.0)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .unwrap();
    let start = std::time::Instant::now();
    let ack = dir.0.join("ack");
    while !ack.is_file() {
        if let Some(status) = child.try_wait().unwrap() {
            panic!("child died before journal acknowledgment: {status}")
        }
        if start.elapsed() > std::time::Duration::from_secs(35) {
            let _ = child.kill();
            let _ = child.wait();
            panic!("journal child did not acknowledge")
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    // Marker can become visible just before its tiny payload finishes
    // writing. The actual recovery acknowledgment already preceded it.
    let expected = loop {
        if let Ok(bytes) = std::fs::read(&ack) {
            if let Ok(v) = serde_json::from_slice::<Value>(&bytes) {
                break v;
            }
        }
        assert!(start.elapsed() < std::time::Duration::from_secs(35));
        std::thread::sleep(std::time::Duration::from_millis(10));
    };
    child.kill().unwrap();
    assert!(!child.wait().unwrap().success());
    let mut fresh = Session::new();
    op(
        &mut fresh,
        "set_autosave",
        json!({"dir":dir.0.join("journal")}),
    );
    let result = op(&mut fresh, "recover_autosave", json!({}));
    assert_eq!(result["mode"], "journal");
    assert_eq!(result["redo_steps"], 1);
    assert_eq!(result["checkpoints"], 1);
    assert_eq!(
        serde_json::to_value(&fresh.project).unwrap(),
        expected["project"]
    );
    assert_eq!(json!(fresh.undo_labels), expected["undo_labels"]);
    assert_eq!(json!(fresh.redo_labels), expected["redo_labels"]);
    assert_eq!(
        PathBuf::from(fresh.project.resolve("voice.wav")),
        dir.0.join("original/voice.wav")
    );
    let pic = expected["shape"].as_str().unwrap();
    assert_eq!(fresh.project.find_clip(pic).unwrap().props["x"].base, 0.);
    op(&mut fresh, "redo", json!({}));
    assert_eq!(fresh.project.find_clip(pic).unwrap().props["x"].base, 17.);
    op(&mut fresh, "undo", json!({}));
    assert_eq!(fresh.project.find_clip(pic).unwrap().props["x"].base, 0.);
    op(&mut fresh, "restore", json!({"name":"shape"}));
    assert_eq!(fresh.project.find_clip(pic).unwrap().props["x"].base, 0.);
}
#[test]
fn process_death_recovers_last_acknowledged_edit_and_exact_undo_redo() {
    assert_death_recovery(false)
}
#[test]
fn process_death_in_tentative_expectation_cannot_recover_unaccepted_edit() {
    assert_death_recovery(true)
}
#[test]
fn corrupt_generation_falls_back_within_stream_and_retention_never_prunes_other_sessions() {
    let dir = Dir::new();
    let mut other = Session::new();
    let other_id = enable(&mut other, &dir.0, 1)["stream_id"].clone();
    logged(&mut other, "add_track", json!({}));
    let mut s = Session::new();
    let id = enable(&mut s, &dir.0, 2)["stream_id"].clone();
    let tr = logged(&mut s, "add_track", json!({}))["track_id"].clone();
    let prior = serde_json::to_vec(&s.project).unwrap();
    make_shape(&mut s, &tr);
    let r = rows(&mut s);
    assert_eq!(r.iter().filter(|r| r["stream_id"] == other_id).count(), 1);
    let mine = r
        .iter()
        .filter(|r| r["stream_id"] == id)
        .collect::<Vec<_>>();
    assert_eq!(mine.len(), 2);
    let newest = PathBuf::from(
        mine.iter()
            .max_by_key(|r| r["generation"].as_u64())
            .unwrap()["path"]
            .as_str()
            .unwrap(),
    );
    let mut damaged = std::fs::read(&newest).unwrap();
    // Change a byte in the JSON payload, preserving length and valid syntax
    // where possible; the trusted content hash must no longer match.
    let needle = b"untitled";
    let at = damaged
        .windows(needle.len())
        .position(|w| w == needle)
        .unwrap();
    damaged[at] = b'U';
    std::fs::write(&newest, &damaged).unwrap();
    // An incomplete draft from a kill mid-write is not a generation.
    std::fs::write(dir.0.join("orphan.partial"), b"torn write").unwrap();
    let mut re = Session::new();
    op(&mut re, "set_autosave", json!({"dir":dir.0}));
    let before = serde_json::to_vec(&re.project).unwrap();
    let e = dispatch(&mut re, "recover_autosave", &json!({"path":newest})).unwrap_err();
    assert!(e.contains("SHA-256"), "{e}");
    assert_eq!(serde_json::to_vec(&re.project).unwrap(), before);
    let q = op(&mut re, "recover_autosave", json!({"stream_id":id}));
    assert_eq!(q["skipped"].as_array().unwrap().len(), 1);
    assert_eq!(serde_json::to_vec(&re.project).unwrap(), prior);
    // A user can relocate/rename a verified backup and request it directly.
    let backup = dir.0.join("backup.kimojournal");
    std::fs::copy(q["recovered"].as_str().unwrap(), &backup).unwrap();
    let mut another = Session::new();
    op(&mut another, "recover_autosave", json!({"path":backup}));
    assert_eq!(serde_json::to_vec(&another.project).unwrap(), prior);
}
#[test]
fn storage_failure_after_edit_is_not_edit_failure_and_manual_flush_recovers() {
    let dir = Dir::new();
    let folder = dir.0.join("journal");
    let parked = dir.0.join("parked");
    let mut s = Session::new();
    let id = enable(&mut s, &folder, 3)["stream_id"].clone();
    std::fs::rename(&folder, &parked).unwrap();
    std::fs::write(&folder, b"not a folder").unwrap();
    let r = op(&mut s, "add_track", json!({}));
    assert_eq!(r["autosave"]["durable"], false);
    assert_eq!(
        s.project.tracks.len(),
        1,
        "do not report a committed edit as failed and invite an unsafe retry"
    );
    assert!(r["autosave"]["error"].is_string());
    std::fs::remove_file(&folder).unwrap();
    std::fs::rename(&parked, &folder).unwrap();
    let flush = op(&mut s, "flush_autosave", json!({}));
    assert_eq!(flush["durable"], true);
    let mut next = Session::new();
    op(&mut next, "set_autosave", json!({"dir":folder}));
    op(&mut next, "recover_autosave", json!({"stream_id":id}));
    assert_eq!(next.project.tracks.len(), 1);
}
#[test]
fn journal_checks_schema_of_redo_even_when_current_unlinked() {
    let dir = Dir::new();
    let mut s = Session::new();
    op(&mut s, "project_set", json!({"fps":24}));
    for (id, fps) in [("picture", 24.), ("sound", 0.)] {
        s.project.assets.insert(
            id.into(),
            Asset {
                origin: None,
                hash: None,
                kind: None,
                id: id.into(),
                path: format!("{id}.offline"),
                width: 64,
                height: 64,
                duration: 10.,
                fps,
                bin: None,
            },
        );
    }
    let tr = op(&mut s, "add_track", json!({}))["track_id"].clone();
    let p = op(
        &mut s,
        "add_clip",
        json!({"track_id":tr,"source_type":"media","asset_id":"picture","start":0,"duration":1}),
    )["clip_id"]
        .clone();
    op(&mut s, "set_audio", json!({"clip_id":p,"mute":true}));
    let a = op(
        &mut s,
        "add_audio_clip",
        json!({"asset_id":"sound","start":0,"duration":1}),
    )["clip_id"]
        .clone();
    enable(&mut s, &dir.0, 3);
    let g = logged(
        &mut s,
        "link_av_clips",
        json!({"picture_clip_id":p,"audio_clip_ids":[a]}),
    )["group_id"]
        .clone();
    logged(&mut s, "undo", json!({}));
    assert!(s.project.editorial.av_links.is_empty());
    let path = rows(&mut s)[0]["path"].as_str().unwrap().to_owned();
    let bytes = std::fs::read(path).unwrap();
    let body: Value = serde_json::from_slice(&bytes[80..]).unwrap();
    assert_eq!(
        body["schema_version"], 5,
        "redo link demands reader 5 even when current scene does not"
    );
    let mut loaded = Session::new();
    op(&mut loaded, "set_autosave", json!({"dir":dir.0}));
    op(&mut loaded, "recover_autosave", json!({}));
    assert!(loaded.project.editorial.av_links.is_empty());
    op(&mut loaded, "redo", json!({}));
    assert!(loaded
        .project
        .editorial
        .av_links
        .contains_key(g.as_str().unwrap()));
    kimo_core::av_link::validate(&loaded.project).unwrap();
}

#[test]
fn expectations_publish_only_accepted_or_explicitly_kept_edits() {
    let dir = Dir::new();
    let mut s = Session::new();
    enable(&mut s, &dir.0, 20);
    let tr = logged(&mut s, "add_track", json!({}))["track_id"].clone();
    let pic = make_shape(&mut s, &tr);
    logged(
        &mut s,
        "set_property",
        json!({"clip_id":pic,"property":"x","value":16}),
    );
    logged(&mut s, "undo", json!({}));
    let prior = serde_json::to_vec(&s.project).unwrap();
    let history = op(&mut s, "history_list", json!({}));
    let all = rows(&mut s);
    let args = json!({"track_id":tr,"source_type":"solid","start":2,"duration":1,"expect":{"visible":"@not-present","at":2.5},"observe":"numbers"});
    let fail =
        kimo_core::observe::wrap(&mut s, &args, |ss, a| dispatch(ss, "add_clip", a)).unwrap_err();
    assert!(fail.contains("rolled back"));
    assert_eq!(serde_json::to_vec(&s.project).unwrap(), prior);
    assert_eq!(op(&mut s, "history_list", json!({})), history);
    assert_eq!(
        rows(&mut s)
            .iter()
            .map(|r| r["path"].clone())
            .collect::<Vec<_>>(),
        all.iter().map(|r| r["path"].clone()).collect::<Vec<_>>()
    );
    let mut keep = args;
    keep["on_fail"] = json!("keep");
    let kept =
        kimo_core::observe::wrap(&mut s, &keep, |ss, a| dispatch(ss, "add_clip", a)).unwrap();
    assert!(kept["expect_failed"].is_array());
    assert_eq!(kept["autosave"]["durable"], true);
    assert_eq!(rows(&mut s).len(), all.len() + 1);
}

#[test]
fn journal_disk_budget_preserves_last_good_generation_when_next_record_is_too_large() {
    let dir = Dir::new();
    let mut s = Session::new();
    op(&mut s, "project_set", json!({"name":"p".repeat(600_000)}));
    let cfg = op(
        &mut s,
        "set_autosave",
        json!({"enabled":true,"mode":"journal","keep":20,"history_steps":0,"disk_limit_mb":1,"dir":dir.0}),
    );
    assert_eq!(cfg["baseline"]["durable"], true);
    let r = logged(&mut s, "add_track", json!({}));
    assert_eq!(r["autosave"]["disk_budget_exceeded"], false);
    assert!(r["autosave"]["retained_disk_bytes"].as_u64().unwrap() <= 1 << 20);
    let all = rows(&mut s);
    assert_eq!(all.len(), 1, "retention by bytes beats the count limit");
    let old = all[0]["path"].clone();
    let r = op(&mut s, "project_set", json!({"name":"q".repeat(1_100_000)}));
    assert_eq!(r["autosave"]["durable"], false);
    assert_eq!(r["autosave"]["last_good"], old);
    assert_eq!(s.project.name.len(), 1_100_000);
    assert_eq!(rows(&mut s)[0]["path"], old);
    let mut fresh = Session::new();
    op(&mut fresh, "recover_autosave", json!({"path":old}));
    assert_eq!(fresh.project.name.len(), 600_000);
    assert_eq!(fresh.project.tracks.len(), 1);
}
