//! Real encoded media and exact PCM originals. Same-name/same-size valid
//! decoys must fail even with identical file stamps; successful relocation
//! must preserve all pictures, PCM, canonical asset references and undo.
use kimo_core::{
    audio,
    commands::{dispatch, Session},
    model::Source,
    proxy, render,
};
use serde_json::{json, Value};
use std::{
    io::Write,
    path::{Path, PathBuf},
    process::Command,
};

struct Dir(PathBuf);
impl Dir {
    fn new() -> Self {
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT: AtomicU64 = AtomicU64::new(0);
        // A coarse Windows clock can return the same instant for parallel
        // tests. Reserve a unique directory atomically and only delete the
        // directory this fixture actually created.
        loop {
            let d = std::env::temp_dir().join(format!(
                "kimo-original-pin-{}-{}-{}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_nanos(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            match std::fs::create_dir(&d) {
                Ok(()) => return Self(d),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => panic!("cannot reserve unique media test directory: {e}"),
            }
        }
    }
    fn p(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }
}
impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
fn op(s: &mut Session, n: &str, a: Value) -> Value {
    dispatch(s, n, &a).unwrap_or_else(|e| panic!("{n}: {e}"))
}
fn ff(c: &mut Command) {
    let r = c.output().unwrap();
    assert!(r.status.success(), "{}", String::from_utf8_lossy(&r.stderr));
}
fn movie(path: &Path, color: &str) {
    ff(Command::new("ffmpeg")
        .args([
            "-v",
            "error",
            "-nostdin",
            "-f",
            "lavfi",
            "-i",
            &format!("color=c={color}:size=96x64:rate=25:duration=0.8"),
            "-c:v",
            "libx264",
            "-pix_fmt",
            "yuv420p",
            "-g",
            "25",
            "-bf",
            "2",
            "-threads:v",
            "1",
            "-video_track_timescale",
            "25000",
        ])
        .arg(path));
}
fn pcm(path: &Path, freq: u32) {
    ff(Command::new("ffmpeg")
        .args([
            "-v",
            "error",
            "-nostdin",
            "-f",
            "lavfi",
            "-i",
            &format!("sine=frequency={freq}:sample_rate=48000:duration=0.8"),
            "-ac",
            "2",
            "-c:a",
            "pcm_s16le",
        ])
        .arg(path));
}
fn pad_mov(path: &Path, to: u64) {
    let n = to - std::fs::metadata(path).unwrap().len();
    assert!(n >= 8 && n <= u32::MAX as u64);
    let mut f = std::fs::OpenOptions::new().append(true).open(path).unwrap();
    f.write_all(&(n as u32).to_be_bytes()).unwrap();
    f.write_all(b"free").unwrap();
    f.write_all(&vec![0; n as usize - 8]).unwrap();
}
fn write_same_stamp(path: &Path, bytes: &[u8]) {
    let before = proxy::stamp(path).unwrap();
    let modified = std::fs::metadata(path).unwrap().modified().unwrap();
    std::fs::write(path, bytes).unwrap();
    std::fs::OpenOptions::new()
        .write(true)
        .open(path)
        .unwrap()
        .set_times(std::fs::FileTimes::new().set_modified(modified))
        .unwrap();
    assert_eq!(
        proxy::stamp(path).unwrap(),
        before,
        "decoy deliberately preserves byte length and mtime"
    );
}
fn frame(s: &mut Session, t: f64) -> Vec<f32> {
    render::prepare_preview_range(&s.project, &mut s.cache, t, t).unwrap();
    render::render_frame(&s.project, t, &s.cache).unwrap().d
}
fn snapshot(s: &Session) -> Vec<u8> {
    serde_json::to_vec(&s.project).unwrap()
}

#[test]
fn content_pins_relink_offline_originals_atomically_with_same_stat_decoys_proxy_and_nested_picture()
{
    let d = Dir::new();
    for dir in ["src dir/ünï", "decoys", "online"] {
        std::fs::create_dir_all(d.p(dir)).unwrap();
    }
    let v = d.p("src dir/ünï/same.mov");
    let badv = d.p("decoys/same.mov");
    let goodv = d.p("online/renamed.mov");
    let a = d.p("src dir/ünï/same.wav");
    let bada = d.p("decoys/same.wav");
    let gooda = d.p("online/renamed.wav");
    movie(&v, "red");
    movie(&badv, "blue");
    let size = std::fs::metadata(&v)
        .unwrap()
        .len()
        .max(std::fs::metadata(&badv).unwrap().len())
        + 1024;
    pad_mov(&v, size);
    pad_mov(&badv, size);
    pcm(&a, 315);
    pcm(&bada, 519);
    assert_eq!(
        std::fs::metadata(&v).unwrap().len(),
        std::fs::metadata(&badv).unwrap().len()
    );
    assert_eq!(
        std::fs::metadata(&a).unwrap().len(),
        std::fs::metadata(&bada).unwrap().len()
    );
    assert_eq!(
        render::probe(v.to_str().unwrap()).unwrap(),
        render::probe(badv.to_str().unwrap()).unwrap()
    );
    assert_eq!(
        render::probe(a.to_str().unwrap()).unwrap(),
        render::probe(bada.to_str().unwrap()).unwrap()
    );
    let expected_v = std::fs::read(&v).unwrap();
    let expected_a = std::fs::read(&a).unwrap();
    let wrong_v = std::fs::read(&badv).unwrap();
    let wrong_a = std::fs::read(&bada).unwrap();
    assert_ne!(expected_v, wrong_v);
    assert_ne!(expected_a, wrong_a);

    let mut s = Session::new();
    op(
        &mut s,
        "new_project",
        json!({"width":96,"height":64,"fps":25}),
    );
    let track = op(&mut s, "add_track", json!({"name":"Picture"}))["track_id"].clone();
    let vid = op(&mut s, "import_media", json!({"path":v}))["asset_id"]
        .as_str()
        .unwrap()
        .to_owned();
    let aud = op(&mut s, "import_media", json!({"path":a}))["asset_id"]
        .as_str()
        .unwrap()
        .to_owned();
    let first = op(
        &mut s,
        "add_clip",
        json!({"track_id":track,"asset_id":vid,"source_type":"media","start":0.,"duration":0.8}),
    )["clip_id"]
        .clone();
    let group = op(&mut s, "group_clips", json!({"clip_ids":[first]}))["clip_id"].clone();
    let seq = op(
        &mut s,
        "publish_sequence_source",
        json!({"clip_id":group,"name":"Pinned camera"}),
    )["sequence_id"]
        .clone();
    op(
        &mut s,
        "place_sequence_instance",
        json!({"sequence_id":seq,"track_id":track,"start":0.8}),
    );
    op(
        &mut s,
        "add_audio_clip",
        json!({"asset_id":aud,"start":0.,"duration":0.8}),
    );
    let proxy_path = d.p("edit proxy.mp4");
    op(
        &mut s,
        "proxy_generate",
        json!({"asset_id":vid,"path":proxy_path,"max_side":96}),
    );
    op(&mut s, "proxy_set_enabled", json!({"enabled":true}));
    let result = op(&mut s, "pin_original_media", json!({"asset_ids":[vid,aud]}));
    assert_eq!(result["pinned"], 2);
    assert_eq!(
        s.project.editorial.pinned_media[&vid].sha256,
        kimo_core::deps::sha256_hex(&expected_v)
    );
    assert_eq!(
        s.project.editorial.pinned_media[&aud].sha256,
        kimo_core::deps::sha256_hex(&expected_a)
    );
    let before0 = frame(&mut s, 0.20);
    let before1 = frame(&mut s, 1.20);
    assert!(
        s.cache.proxy_assets().is_empty(),
        "pinned original bypasses preview proxies"
    );
    let before_pcm = audio::mix_strict(&s.project).unwrap();
    assert!(before_pcm.iter().any(|v| v.abs() > 0.01));
    let proj = d.p("pinned.kimo");
    op(&mut s, "save_project", json!({"path":proj}));
    let file: Value = serde_json::from_slice(&std::fs::read(&proj).unwrap()).unwrap();
    assert_eq!(file["kimo"]["schema_version"], 11);
    assert_eq!(
        file["editorial"]["pinned_media"][&vid]["sha256"],
        kimo_core::deps::sha256_hex(&expected_v)
    );

    // Deliberately same path + same size + same mtime (!!), but decoy bytes.
    // Full uncached verification must fail despite warmed renderer/proxy caches.
    write_same_stamp(&v, &wrong_v);
    assert_eq!(op(&mut s, "verify_original_media", json!({}))["changed"], 1);
    let e = render::prepare_preview_range(&s.project, &mut s.cache, 0.2, 0.2).unwrap_err();
    assert!(e.contains("content identity mismatch"), "{e}");
    std::fs::write(&v, &expected_v).unwrap();
    write_same_stamp(&a, &wrong_a);
    assert!(
        audio::mix_strict(&s.project).is_err(),
        "pinned altered audio must not become a quiet/incorrect decoded mix"
    );
    std::fs::write(&a, &expected_a).unwrap();

    // Move originals completely offline, then reopen persisted project in
    // a fresh session. Canonical sequences still hold the same asset IDs.
    std::fs::rename(&v, &goodv).unwrap();
    std::fs::rename(&a, &gooda).unwrap();
    let mut r = Session::new();
    op(&mut r, "load_project", json!({"path":proj}));
    assert_eq!(
        op(&mut r, "verify_original_media", json!({}))["offline_or_unreadable"],
        2
    );
    assert!(render::prepare_preview_range(&r.project, &mut r.cache, 0.2, 0.2).is_err());
    let before = snapshot(&r);
    let hist = r.undo.len();
    assert!(dispatch(
        &mut r,
        "relink_media",
        &json!({"search_dirs":[d.p("decoys")],"apply":true})
    )
    .unwrap_err()
    .contains("heuristic"));
    let wrong = json!({"paths":{(vid.clone()):badv,(aud.clone()):gooda}});
    assert!(dispatch(&mut r, "plan_verified_media_relink", &wrong)
        .unwrap_err()
        .contains("content identity mismatch"));
    assert_eq!(snapshot(&r), before);
    assert_eq!(r.undo.len(), hist);
    let paths = json!({(vid.clone()):goodv,(aud.clone()):gooda});
    let plan = op(&mut r, "plan_verified_media_relink", json!({"paths":paths}));
    assert_eq!(plan["verified_count"], 2);
    assert_eq!(snapshot(&r), before);
    // Candidate is swapped with a stat-identical valid decoy *after* plan.
    write_same_stamp(&gooda, &wrong_a);
    assert!(dispatch(
        &mut r,
        "apply_verified_media_relink",
        &json!({"paths":paths,"plan_id":plan["plan_id"]})
    )
    .is_err());
    assert_eq!(snapshot(&r), before);
    assert_eq!(r.undo.len(), hist);
    assert!(r.project.proxies.entries.contains_key(&vid));
    std::fs::write(&gooda, &expected_a).unwrap();
    let plan = op(&mut r, "plan_verified_media_relink", json!({"paths":paths}));
    let applied = op(
        &mut r,
        "apply_verified_media_relink",
        json!({"paths":paths,"plan_id":plan["plan_id"]}),
    );
    assert_eq!(applied["relinked"], 2);
    assert_eq!(applied["detached_proxies"].as_array().unwrap().len(), 1);
    assert!(!r.project.proxies.entries.contains_key(&vid));
    assert!(proxy_path.is_file());
    assert_eq!(r.undo.len(), hist + 1);
    assert_eq!(
        op(&mut r, "verify_original_media", json!({}))["verified"],
        2
    );
    assert_eq!(
        r.project.editorial.sequences[seq.as_str().unwrap()]
            .tracks
            .iter()
            .flat_map(|t| &t.clips)
            .find_map(|c| match &c.source {
                Source::Media { asset } => Some(asset.as_str()),
                _ => None,
            }),
        Some(vid.as_str())
    );
    assert_eq!(frame(&mut r, 0.20), before0);
    assert_eq!(frame(&mut r, 1.20), before1);
    assert_eq!(audio::mix_strict(&r.project).unwrap(), before_pcm);
    let after = snapshot(&r);
    op(&mut r, "undo", json!({}));
    assert_eq!(snapshot(&r), before);
    assert_eq!(
        op(&mut r, "verify_original_media", json!({}))["offline_or_unreadable"],
        2
    );
    op(&mut r, "redo", json!({}));
    assert_eq!(snapshot(&r), after);
    // The corrected project must persist exact path/identity, and canonical
    // transfer must move the pin onto the newly allocated asset identity.
    let relocated = d.p("relocated.kimo");
    op(&mut r, "save_project", json!({"path":relocated}));
    let mut q = Session::new();
    op(
        &mut q,
        "new_project",
        json!({"width":96,"height":64,"fps":25}),
    );
    let moved = op(
        &mut q,
        "import_sequence_source",
        json!({"path":relocated,"sequence_id":seq}),
    );
    let mapped = moved["asset_map"][&vid].as_str().unwrap();
    assert_eq!(
        q.project.editorial.pinned_media[mapped].sha256,
        r.project.editorial.pinned_media[&vid].sha256
    );
    assert_eq!(
        op(&mut q, "verify_original_media", json!({}))["verified"],
        1
    );
    let mut lowered: Value = serde_json::from_slice(&std::fs::read(&relocated).unwrap()).unwrap();
    lowered["kimo"]["schema_version"] = json!(10);
    let low = d.p("cannot-downgrade.kimo");
    std::fs::write(&low, lowered.to_string()).unwrap();
    assert!(
        dispatch(&mut Session::new(), "load_project", &json!({"path":low}))
            .unwrap_err()
            .contains("schema_version 11")
    );
}

#[test]
fn prior_full_dependency_may_be_explicitly_adopted_but_never_partial_evidence() {
    let d = Dir::new();
    let old = d.p("old.wav");
    let relocated = d.p("relocated.wav");
    pcm(&old, 315);
    let mut s = Session::new();
    let id = op(&mut s, "import_media", json!({"path":old}))["asset_id"]
        .as_str()
        .unwrap()
        .to_owned();
    op(&mut s, "pin_original_media", json!({"asset_ids":[id]}));
    let digest = s.project.editorial.pinned_media[&id].sha256.clone();
    op(&mut s, "unpin_original_media", json!({"asset_ids":[id]}));
    assert!(s.project.editorial.pinned_media.is_empty());
    assert_eq!(
        s.project.deps.as_ref().unwrap()[old.to_str().unwrap()].sha256,
        digest
    );
    std::fs::rename(&old, &relocated).unwrap();
    let paths = json!({(id.clone()):relocated});
    assert!(dispatch(
        &mut s,
        "plan_verified_media_relink",
        &json!({"paths":paths})
    )
    .is_err());
    let mut partial = s.project.clone();
    partial
        .deps
        .as_mut()
        .unwrap()
        .get_mut(old.to_str().unwrap())
        .unwrap()
        .hash_mode = "head_tail".into();
    let mut u = Session::new();
    u.project = partial;
    assert!(dispatch(
        &mut u,
        "plan_verified_media_relink",
        &json!({"paths":paths,"adopt_recorded_full_hash":true})
    )
    .unwrap_err()
    .contains("no trustworthy recorded full-file"));
    let p = op(
        &mut s,
        "plan_verified_media_relink",
        json!({"paths":paths,"adopt_recorded_full_hash":true}),
    );
    assert_eq!(
        p["items"][0]["identity_origin"],
        "prior_full_dependency_record"
    );
    let r = op(
        &mut s,
        "apply_verified_media_relink",
        json!({"paths":paths,"plan_id":p["plan_id"],"adopt_recorded_full_hash":true}),
    );
    assert_eq!(r["adopted_full_pins"], 1);
    assert_eq!(s.project.editorial.pinned_media[&id].sha256, digest);
}
