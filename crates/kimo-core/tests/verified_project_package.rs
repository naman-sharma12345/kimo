//! Actual original media package roundtrip, complete canonical historical
//! assets, no source edits or derivative substitution, actual frame and PCM
//! identity after originals disappear and package moves to a new directory.
use kimo_core::{
    audio,
    commands::{dispatch, Session},
    model::Project,
    render,
};
use serde_json::{json, Value};
use std::{
    io::Write,
    path::{Path, PathBuf},
    process::Command,
};
struct Fixture(PathBuf);
impl Fixture {
    fn new() -> Self {
        let d = std::env::temp_dir().join(format!(
            "kimo-verified-package-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir(&d).unwrap();
        Self(d)
    }
    fn p(&self, n: &str) -> PathBuf {
        self.0.join(n)
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
fn op(s: &mut Session, n: &str, a: Value) -> Value {
    dispatch(s, n, &a).unwrap_or_else(|e| panic!("{n}: {e}"))
}
fn error(s: &mut Session, n: &str, a: Value) -> String {
    dispatch(s, n, &a).expect_err("expected strict package refusal")
}
fn ff(c: &mut Command) {
    let r = c.output().unwrap();
    assert!(r.status.success(), "{}", String::from_utf8_lossy(&r.stderr));
}
fn video(p: &Path, color: &str) {
    ff(Command::new("ffmpeg")
        .args([
            "-v",
            "error",
            "-nostdin",
            "-f",
            "lavfi",
            "-i",
            &format!("color=c={color}:size=96x64:rate=25:duration=0.8"),
            "-pix_fmt",
            "yuv420p",
            "-c:v",
            "libx264",
            "-g",
            "25",
            "-bf",
            "2",
            "-threads:v",
            "1",
            "-video_track_timescale",
            "25000",
        ])
        .arg(p));
}
fn tone(p: &Path) {
    ff(Command::new("ffmpeg")
        .args([
            "-v",
            "error",
            "-nostdin",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=315:sample_rate=48000:duration=1.6",
            "-ac",
            "2",
            "-c:a",
            "pcm_s16le",
        ])
        .arg(p));
}
fn pad(p: &Path, total: u64) {
    let size = total - std::fs::metadata(p).unwrap().len();
    assert!(size >= 8 && size < u32::MAX as u64);
    let mut f = std::fs::OpenOptions::new().append(true).open(p).unwrap();
    f.write_all(&(size as u32).to_be_bytes()).unwrap();
    f.write_all(b"free").unwrap();
    f.write_all(&vec![0; size as usize - 8]).unwrap();
}
fn asset(s: &mut Session, path: &Path) -> String {
    op(s, "import_media", json!({"path":path}))["asset_id"]
        .as_str()
        .unwrap()
        .to_string()
}
fn track(s: &mut Session) -> String {
    op(s, "add_track", json!({}))["track_id"]
        .as_str()
        .unwrap()
        .to_string()
}
fn media(s: &mut Session, track: &str, asset: &str) -> String {
    op(
        s,
        "add_clip",
        json!({"track_id":track,"source_type":"media","asset_id":asset,"start":0.,"duration":0.8}),
    )["clip_id"]
        .as_str()
        .unwrap()
        .to_string()
}
fn group(s: &mut Session, c: &str, title: &str) -> String {
    let g = op(s, "group_clips", json!({"clip_ids":[c]}))["clip_id"].clone();
    op(
        s,
        "publish_sequence_source",
        json!({"clip_id":g,"name":title}),
    )["sequence_id"]
        .as_str()
        .unwrap()
        .to_string()
}
fn pix(p: &Project, t: f64) -> Vec<f32> {
    let mut cache = render::Cache::new_export();
    render::prepare_export_range(p, &mut cache, t, t).unwrap();
    render::render_frame(p, t, &cache).unwrap().d
}
fn frames(p: &Project) -> Vec<Vec<f32>> {
    let mut cache = render::Cache::new_export();
    render::prepare_export_range(p, &mut cache, 0., 1.56).unwrap();
    (0..40)
        .map(|n| render::render_frame(p, n as f64 / 25., &cache).unwrap().d)
        .collect()
}
fn saved(p: &Project) -> Vec<u8> {
    serde_json::to_vec(p).unwrap()
}
fn manifest(d: &Path) -> Value {
    serde_json::from_slice(&std::fs::read(d.join("verified_manifest.json")).unwrap()).unwrap()
}

#[test]
fn verified_package_roundtrip_preserves_every_original_current_and_historical_frame_pcm_and_ids() {
    let f = Fixture::new();
    let src = f.p("source media ünï");
    std::fs::create_dir(&src).unwrap();
    let red = src.join("red.mov");
    let blue = src.join("blue.mov");
    let duplicate = src.join("duplicate renamed.mov");
    let wav = src.join("sound.wav");
    video(&red, "red");
    video(&blue, "blue");
    let size = std::fs::metadata(&red)
        .unwrap()
        .len()
        .max(std::fs::metadata(&blue).unwrap().len())
        + 1024;
    pad(&red, size);
    pad(&blue, size);
    std::fs::copy(&red, &duplicate).unwrap();
    tone(&wav);
    let original_red = std::fs::read(&red).unwrap();
    let original_blue = std::fs::read(&blue).unwrap();
    let original_wav = std::fs::read(&wav).unwrap();
    assert_eq!(original_red.len(), original_blue.len());
    assert_ne!(original_red, original_blue);
    let mut s = Session::new();
    op(
        &mut s,
        "new_project",
        json!({"width":96,"height":64,"fps":25}),
    );
    let t = track(&mut s);
    let r = asset(&mut s, &red);
    let b = asset(&mut s, &blue);
    let duplicate_id = asset(&mut s, &duplicate);
    let a = asset(&mut s, &wav);
    let c = media(&mut s, &t, &r);
    let root = group(&mut s, &c, "Camera source");
    // The red original will exist only inside the frozen historical version
    // (plus an otherwise unplaced distinct duplicate asset identity).
    op(
        &mut s,
        "place_sequence_instance",
        json!({"sequence_id":root,"track_id":t,"start":0.8,"duration":0.8}),
    );
    op(
        &mut s,
        "add_audio_clip",
        json!({"asset_id":a,"start":0.,"duration":1.6}),
    );
    let historical = frames(&s.project);
    op(
        &mut s,
        "save_sequence_revision",
        json!({"sequence_id":root,"label":"Approved red"}),
    );
    let seq = &s.project.editorial.sequences[&root];
    let inner_track = seq.tracks[0].id.clone();
    let old_clip = seq.tracks[0].clips[0].id.clone();
    op(
        &mut s,
        "edit_sequence_source",
        json!({"sequence_id":root,"edits":[
            {"tool":"delete_clip","args":{"clip_id":old_clip}},
            {"tool":"add_clip","args":{"track_id":inner_track,"source_type":"media","asset_id":b,"start":0.,"duration":0.8}}
        ]}),
    );
    op(
        &mut s,
        "save_sequence_revision",
        json!({"sequence_id":root,"label":"Current blue"}),
    );
    let before = frames(&s.project);
    assert_ne!(before, historical);
    let before_pcm = audio::mix_strict(&s.project).unwrap();
    assert!(before_pcm.iter().any(|x| x.abs() > 0.01));
    let absent = f.p("cannot-package-unpinned");
    assert!(error(
        &mut s,
        "collect_verified_original_media",
        json!({"dest_dir":absent})
    )
    .contains("pin every original"));
    assert!(!absent.exists());
    op(
        &mut s,
        "pin_original_media",
        json!({"asset_ids":[r,b,duplicate_id,a]}),
    );
    let source_project = saved(&s.project);
    let hist = s.undo.len();
    let canonical = serde_json::to_value(&s.project.editorial.sequences).unwrap();
    let versions = serde_json::to_value(&s.project.editorial.sequence_versions).unwrap();
    let pins = s.project.editorial.pinned_media.clone();
    let pack = f.p("verified package");
    let pack2 = f.p("verified package second");
    let report = op(
        &mut s,
        "collect_verified_original_media",
        json!({"dest_dir":pack}),
    );
    assert_eq!(report["verified_assets"], 4);
    assert_eq!(report["distinct_media_files"], 3);
    assert_eq!(report["historical_versions"], 2);
    assert_eq!(report["canonical_sources"], 1);
    assert_eq!(
        snapshot_sha(&pack),
        report["manifest_sha256"].as_str().unwrap()
    );
    assert_eq!(saved(&s.project), source_project);
    assert_eq!(s.undo.len(), hist);
    assert_eq!(std::fs::read(&red).unwrap(), original_red);
    assert_eq!(std::fs::read(&blue).unwrap(), original_blue);
    assert_eq!(std::fs::read(&wav).unwrap(), original_wav);
    let other = op(
        &mut s,
        "collect_verified_original_media",
        json!({"dest_dir":pack2}),
    );
    assert_eq!(
        report["manifest_sha256"], other["manifest_sha256"],
        "deterministic portable collection"
    );
    assert_eq!(
        std::fs::read(pack.join("project.kimo")).unwrap(),
        std::fs::read(pack2.join("project.kimo")).unwrap()
    );
    assert!(error(
        &mut s,
        "collect_verified_original_media",
        json!({"dest_dir":pack})
    )
    .contains("already exists"));
    let m = manifest(&pack);
    assert_eq!(m["originals"][&r], m["originals"][&duplicate_id]);
    assert_eq!(m["original_names"][&r], "red.mov");
    assert_eq!(m["original_names"][&duplicate_id], "duplicate renamed.mov");
    assert_ne!(m["originals"][&r], m["originals"][&b]);
    assert_eq!(std::fs::read_dir(pack.join("media")).unwrap().count(), 3);

    // Remove source originals, move the entire package, load its standard
    // relative-path project and use a reviewed manifest open in a new session.
    std::fs::rename(&src, f.p("offline originals")).unwrap();
    let moved = f.p("relocated package");
    std::fs::rename(&pack, &moved).unwrap();
    let verified = op(
        &mut s,
        "inspect_verified_project_package",
        json!({"directory":moved,"manifest_sha256":report["manifest_sha256"]}),
    );
    assert_eq!(verified["verified_assets"], 4);
    assert_eq!(verified["historical_versions"], 2);
    let mut direct = Session::new();
    op(
        &mut direct,
        "load_project",
        json!({"path":moved.join("project.kimo")}),
    );
    assert_eq!(frames(&direct.project), before);
    assert_eq!(audio::mix_strict(&direct.project).unwrap(), before_pcm);
    let prohibited = f.p("stranded originals.kimo");
    let direct_base = direct.project.base_dir.clone();
    let direct_snapshot = saved(&direct.project);
    assert!(
        error(&mut direct, "save_project", json!({"path":prohibited}))
            .contains("relative pinned inputs")
    );
    assert!(!prohibited.exists());
    assert_eq!(direct.project.base_dir, direct_base);
    assert_eq!(saved(&direct.project), direct_snapshot);
    // Direct package edits and undo remain relative to the same directory.
    let working = moved.join("working.kimo");
    op(
        &mut direct,
        "restore_sequence_revision",
        json!({"sequence_id":root,"label":"Approved red"}),
    );
    op(
        &mut direct,
        "save_project",
        json!({"path":working,"with_history":true}),
    );
    let mut recovered = Session::new();
    op(
        &mut recovered,
        "load_project",
        json!({"path":working,"with_history":true,"restore":true}),
    );
    assert_eq!(frames(&recovered.project), historical);
    op(&mut recovered, "undo", json!({}));
    assert_eq!(recovered.project.base_dir, direct_base);
    assert_eq!(frames(&recovered.project), before);
    assert_eq!(audio::mix_strict(&recovered.project).unwrap(), before_pcm);
    let mut q = Session::new();
    op(
        &mut q,
        "new_project",
        json!({"width":32,"height":32,"fps":24}),
    );
    // Unpinned ordinary saves retain the existing behavior.
    let ordinary = f.p("ordinary project.kimo");
    op(&mut q, "save_project", json!({"path":ordinary}));
    assert!(ordinary.is_file());
    let old = saved(&q.project);
    let h = q.undo.len();
    op(
        &mut q,
        "open_verified_project_package",
        json!({"directory":moved,"manifest_sha256":verified["manifest_sha256"]}),
    );
    assert_eq!(q.undo.len(), h + 1);
    assert_eq!(q.project.editorial.pinned_media, pins);
    assert_eq!(
        serde_json::to_value(&q.project.editorial.sequences).unwrap(),
        canonical
    );
    assert_eq!(
        serde_json::to_value(&q.project.editorial.sequence_versions).unwrap(),
        versions
    );
    assert_eq!(q.project.assets.len(), 4);
    assert!(q
        .project
        .assets
        .values()
        .all(|a| Path::new(&a.path).is_absolute()));
    assert_eq!(frames(&q.project), before);
    assert_eq!(audio::mix_strict(&q.project).unwrap(), before_pcm);
    let absolute_save = f.p("verified absolute project.kimo");
    op(
        &mut q,
        "save_project",
        json!({"path":absolute_save,"with_history":true}),
    );
    let mut reopened = Session::new();
    op(
        &mut reopened,
        "load_project",
        json!({"path":absolute_save,"with_history":true,"restore":true}),
    );
    assert_eq!(frames(&reopened.project), before);
    assert_eq!(audio::mix_strict(&reopened.project).unwrap(), before_pcm);
    let opened = saved(&q.project);
    op(&mut q, "undo", json!({}));
    assert_eq!(saved(&q.project), old);
    op(&mut q, "redo", json!({}));
    assert_eq!(saved(&q.project), opened);
    op(
        &mut q,
        "restore_sequence_revision",
        json!({"sequence_id":root,"label":"Approved red"}),
    );
    assert_eq!(
        frames(&q.project),
        historical,
        "historical-only original picture restored after relocation"
    );
    assert_eq!(audio::mix_strict(&q.project).unwrap(), before_pcm);
    println!("Verified package: {} originals, {} distinct media blobs; all 40 current and 40 historical rendered images plus exact PCM match.",report["verified_assets"],report["distinct_media_files"]);

    // Valid, same-length red/blue video substitution corrupts only the
    // packaged bytes, not nominal source metadata. Never open or mutate live
    // project from it, and never silently use another original.
    let red_rel = m["originals"][&r].as_str().unwrap();
    let tampered = pack2.join(red_rel);
    let before_stamp = kimo_core::proxy::stamp(&tampered).unwrap();
    let modified = std::fs::metadata(&tampered).unwrap().modified().unwrap();
    std::fs::write(&tampered, &original_blue).unwrap();
    std::fs::OpenOptions::new()
        .write(true)
        .open(&tampered)
        .unwrap()
        .set_times(std::fs::FileTimes::new().set_modified(modified))
        .unwrap();
    assert_eq!(kimo_core::proxy::stamp(&tampered).unwrap(), before_stamp);
    let q_before = saved(&q.project);
    let q_hist = q.undo.len();
    assert!(error(
        &mut q,
        "inspect_verified_project_package",
        json!({"directory":pack2})
    )
    .contains("content identity mismatch"));
    assert!(error(
        &mut q,
        "open_verified_project_package",
        json!({"directory":pack2,"manifest_sha256":other["manifest_sha256"]})
    )
    .contains("content identity mismatch"));
    assert_eq!(saved(&q.project), q_before);
    assert_eq!(q.undo.len(), q_hist);
    std::fs::write(&tampered, &original_red).unwrap();
    op(
        &mut q,
        "inspect_verified_project_package",
        json!({"directory":pack2}),
    );

    // An independently edited manifest cannot map an asset outside the
    // canonical package media tree, even with no expected digest supplied.
    let manifest_path = pack2.join("verified_manifest.json");
    let mtext = std::fs::read_to_string(&manifest_path).unwrap();
    let needle = format!("\"{}\": \"{}\"", r, red_rel);
    assert!(mtext.contains(&needle));
    let corrupt = mtext.replacen(&needle, &format!("\"{}\": \"../escape.mov\"", r), 1);
    std::fs::write(&manifest_path, corrupt).unwrap();
    let e = error(
        &mut q,
        "inspect_verified_project_package",
        json!({"directory":pack2}),
    );
    assert!(
        e.contains("noncanonical") || e.contains("escaping or unmapped"),
        "{e}"
    );
    std::fs::write(&manifest_path, &mtext).unwrap();
    #[cfg(unix)]
    {
        std::fs::remove_file(&tampered).unwrap();
        std::os::unix::fs::symlink(moved.join(red_rel), &tampered).unwrap();
        assert!(error(
            &mut q,
            "inspect_verified_project_package",
            json!({"directory":pack2})
        )
        .contains("not a real regular file"));
    }
    assert_eq!(saved(&q.project), q_before);
}
fn snapshot_sha(d: &Path) -> String {
    kimo_core::deps::sha256_hex(&std::fs::read(d.join("verified_manifest.json")).unwrap())
}

#[test]
fn package_refuses_historical_fonts_and_wrong_original_without_partial_directory() {
    let f = Fixture::new();
    let original = f.p("picture.mov");
    let wrong = f.p("other.mov");
    video(&original, "red");
    video(&wrong, "blue");
    let size = std::fs::metadata(&original)
        .unwrap()
        .len()
        .max(std::fs::metadata(&wrong).unwrap().len())
        + 1024;
    pad(&original, size);
    pad(&wrong, size);
    let before_bytes = std::fs::read(&original).unwrap();
    let mut s = Session::new();
    op(
        &mut s,
        "new_project",
        json!({"width":96,"height":64,"fps":25}),
    );
    let t = track(&mut s);
    let a = asset(&mut s, &original);
    let c = media(&mut s, &t, &a);
    op(&mut s, "pin_original_media", json!({"asset_ids":[a]}));
    // A changed original aborts staging, not only manifest verification.
    std::fs::write(&original, std::fs::read(&wrong).unwrap()).unwrap();
    let fail = f.p("must-not-exist");
    let before = saved(&s.project);
    let hist = s.undo.len();
    assert!(error(
        &mut s,
        "collect_verified_original_media",
        json!({"dest_dir":fail})
    )
    .contains("changed or failed exact SHA"));
    assert!(!fail.exists());
    assert_eq!(saved(&s.project), before);
    assert_eq!(s.undo.len(), hist);
    assert!(!std::fs::read_dir(&f.0).unwrap().flatten().any(|e| e
        .file_name()
        .to_string_lossy()
        .starts_with(".kimo-verified-package-")));
    std::fs::write(&original, &before_bytes).unwrap();

    // A font only reachable from an immutable historical canonical version
    // is still a dependency, despite being absent from the current render.
    let title = op(
        &mut s,
        "add_text",
        json!({"track_id":t,"text":"Historic title","start":0.,"duration":0.8,"size":20}),
    )["clip_id"]
        .clone();
    let g = op(&mut s, "group_clips", json!({"clip_ids":[c,title]}))["clip_id"].clone();
    let seq = op(
        &mut s,
        "publish_sequence_source",
        json!({"clip_id":g,"name":"Historical external font"}),
    )["sequence_id"]
        .as_str()
        .unwrap()
        .to_string();
    op(
        &mut s,
        "save_sequence_revision",
        json!({"sequence_id":seq,"label":"Title version"}),
    );
    let historic_title = s.project.editorial.sequences[&seq]
        .tracks
        .iter()
        .flat_map(|t| &t.clips)
        .find(|c| matches!(&c.source, kimo_core::model::Source::Text { .. }))
        .unwrap()
        .id
        .clone();
    op(
        &mut s,
        "edit_sequence_source",
        json!({"sequence_id":seq,"edits":[{"tool":"delete_clip","args":{"clip_id":historic_title}}]}),
    );
    let before = saved(&s.project);
    let hist = s.undo.len();
    let fail = f.p("must-not-drop-historical-font");
    let e = error(
        &mut s,
        "collect_verified_original_media",
        json!({"dest_dir":fail}),
    );
    assert!(e.contains("font/text source"), "{e}");
    assert!(!fail.exists());
    assert_eq!(saved(&s.project), before);
    assert_eq!(s.undo.len(), hist);
}

#[test]
fn verified_replacement_does_not_clear_nested_refs_or_sync_unrelated_old_edit_state() {
    let f = Fixture::new();
    let original = f.p("pooled original.mov");
    video(&original, "blue");
    let mut s = Session::new();
    op(
        &mut s,
        "new_project",
        json!({"width":96,"height":64,"fps":25}),
    );
    let a = asset(&mut s, &original);
    let bottom = track(&mut s);
    let top = track(&mut s);
    let donor=op(&mut s,"add_clip",json!({"track_id":bottom,"source_type":"solid","color":[1.,1.,1.],"start":0.,"duration":0.8}))["clip_id"].as_str().unwrap().to_owned();
    let driven = op(
        &mut s,
        "add_clip",
        json!({"track_id":top,"source_type":"solid","color":[0.,1.,0.],"start":0.,"duration":0.8}),
    )["clip_id"]
        .as_str()
        .unwrap()
        .to_owned();
    op(
        &mut s,
        "set_property",
        json!({"clip_id":donor,"property":"opacity","value":0.25}),
    );
    op(
        &mut s,
        "set_track_matte",
        json!({"clip_id":driven,"matte_clip_id":donor,"mode":"alpha"}),
    );
    op(&mut s, "pin_original_media", json!({"asset_ids":[a]}));
    let mut old = Session::new();
    old.project = s.project.clone();
    old.project.name = "Unrelated edit with colliding layer IDs".into();
    old.project.tracks[0].locked = true;
    let old_snapshot = saved(&old.project);
    assert!(error(
        &mut old,
        "set_property",
        json!({"clip_id":donor,"property":"opacity","value":0.9})
    )
    .contains("locked"));
    assert_eq!(
        saved(&old.project),
        old_snapshot,
        "ordinary locked-track edits still refused"
    );
    let g = op(&mut s, "group_clips", json!({"clip_ids":[donor,driven]}))["clip_id"]
        .as_str()
        .unwrap()
        .to_owned();
    // A same-ID tag can survive an older / locked-track saved snapshot. A
    // reviewed package open is not an edit of the previous session: do not
    // run the ordinary post-edit blurfill synchronizer over these bytes.
    s.project
        .find_clip_mut(&g)
        .unwrap()
        .tags
        .push(format!("blur_fill:{g}"));
    let before = saved(&s.project);
    let expected_tracks = serde_json::to_value(&s.project.tracks).unwrap();
    let expected_editorial = serde_json::to_value(&s.project.editorial).unwrap();
    let expected_picture = pix(&s.project, 0.);
    assert!(s.project.dangling_refs().is_empty());
    let pack = f.p("snapshot package");
    let report = op(
        &mut s,
        "collect_verified_original_media",
        json!({"dest_dir":pack}),
    );
    assert_eq!(saved(&s.project), before);
    let r = op(
        &mut old,
        "open_verified_project_package",
        json!({"directory":pack,"manifest_sha256":report["manifest_sha256"]}),
    );
    assert!(
        r.get("cleared_refs").is_none(),
        "independent loaded IDs must not be treated as deletions from the old session"
    );
    assert_eq!(
        serde_json::to_value(&old.project.tracks).unwrap(),
        expected_tracks
    );
    assert_eq!(
        serde_json::to_value(&old.project.editorial).unwrap(),
        expected_editorial
    );
    assert_eq!(pix(&old.project, 0.), expected_picture);
    assert!(old.project.dangling_refs().is_empty());
    op(&mut old, "undo", json!({}));
    assert_eq!(saved(&old.project), old_snapshot);
}
