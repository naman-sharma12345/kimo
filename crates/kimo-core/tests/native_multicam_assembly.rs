//! Native staggered dailies from reviewed original frame/sample anchors.
//! Three camera takes have no globally common interval. Two independent
//! recorder sources span arbitrary NTSC group edges without clock drift.
use kimo_core::{
    commands::{Session, dispatch},
    render,
};
use serde_json::{Value, json};
use std::{
    path::{Path, PathBuf},
    process::Command,
    sync::atomic::{AtomicU64, Ordering},
};
struct Dir(PathBuf);
impl Dir {
    fn new() -> Self {
        static N: AtomicU64 = AtomicU64::new(0);
        loop {
            let p = std::env::temp_dir().join(format!(
                "kimo-multicam-range-{}-{}",
                std::process::id(),
                N.fetch_add(1, Ordering::Relaxed)
            ));
            match std::fs::create_dir(&p) {
                Ok(()) => return Self(p),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => panic!("{e}"),
            }
        }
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
fn id(s: &mut Session, n: &str, a: Value, key: &str) -> String {
    op(s, n, a)[key].as_str().unwrap().to_owned()
}
fn bad(s: &mut Session, n: &str, a: Value, reason: &str) {
    let p = serde_json::to_vec(&s.project).unwrap();
    let h = (s.undo.len(), s.redo.len(), s.project.next_id);
    let e = dispatch(s, n, &a).unwrap_err();
    assert!(e.contains(reason), "{n}: {e}");
    assert_eq!(serde_json::to_vec(&s.project).unwrap(), p);
    assert_eq!((s.undo.len(), s.redo.len(), s.project.next_id), h);
}
fn t(f: i64) -> f64 {
    f as f64 * 1001. / 30000.
}
fn movie(path: &Path, seed: u8) {
    let raw = path.with_extension("rgb");
    let mut b = vec![];
    for f in 0..30u8 {
        for y in 0..32u8 {
            for x in 0..32u8 {
                b.extend([7 * f + seed, 2 * x + seed, 2 * y + f]);
            }
        }
    }
    std::fs::write(&raw, b).unwrap();
    assert!(
        Command::new("ffmpeg")
            .args([
                "-v",
                "error",
                "-nostdin",
                "-f",
                "rawvideo",
                "-pixel_format",
                "rgb24",
                "-video_size",
                "32x32",
                "-framerate",
                "30000/1001",
                "-i"
            ])
            .arg(raw)
            .args([
                "-an",
                "-c:v",
                "png",
                "-threads:v",
                "1",
                "-video_track_timescale",
                "30000"
            ])
            .arg(path)
            .status()
            .unwrap()
            .success()
    );
}
fn val(i: i64, ch: i64, seed: i64) -> i16 {
    ((i * 67 + ch * 317 + seed * 229) % 4093 - 2046) as i16
}
fn wav(path: &Path, seed: i64) {
    let size = 48000u32 * 4;
    let mut b = vec![];
    b.extend(b"RIFF");
    b.extend((size + 36).to_le_bytes());
    b.extend(b"WAVEfmt ");
    b.extend(16u32.to_le_bytes());
    b.extend(1u16.to_le_bytes());
    b.extend(2u16.to_le_bytes());
    b.extend(48000u32.to_le_bytes());
    b.extend(192000u32.to_le_bytes());
    b.extend(4u16.to_le_bytes());
    b.extend(16u16.to_le_bytes());
    b.extend(b"data");
    b.extend(size.to_le_bytes());
    for i in 0..48000 {
        for ch in 0..2 {
            b.extend(val(i, ch, seed).to_le_bytes());
        }
    }
    std::fs::write(path, b).unwrap();
}
fn fresh() -> Session {
    let mut s = Session::new();
    op(
        &mut s,
        "project_set",
        json!({"width":32,"height":32,"fps":30000./1001.}),
    );
    s
}
fn sample(f: i64) -> i64 {
    (2 * f * 1001 * 48000 + 30000) / 60000
}
const END: i64 = 20;
fn protected(s: &mut Session) -> String {
    let tr = id(
        s,
        "add_track",
        json!({"name":"Protected exterior picture"}),
        "track_id",
    );
    for (a, b, col) in [
        (0, 1, json!([0.2, 0.1, 0.3])),
        (19, 20, json!([0.4, 0.3, 0.1])),
    ] {
        op(
            s,
            "add_clip",
            json!({"track_id":tr,"source_type":"solid","start":t(a),"duration":t(b-a),"color":col}),
        );
    }
    op(s, "set_track", json!({"track_id":tr,"locked":true}));
    tr
}
fn direct(paths: &[PathBuf], after: bool) -> Session {
    let mut s = fresh();
    protected(&mut s);
    let tr = id(
        &mut s,
        "add_track",
        json!({"name":"Independent flat cuts"}),
        "track_id",
    );
    let assets = paths[..3]
        .iter()
        .map(|p| id(&mut s, "import_media", json!({"path":p}), "asset_id"))
        .collect::<Vec<_>>();
    let cuts = if after {
        [(0, 1, 6, 3), (1, 6, 14, 5), (2, 14, 19, 8)]
    } else {
        [(0, 1, 7, 3), (1, 7, 14, 6), (2, 14, 19, 8)]
    };
    for (a, b, c, src) in cuts {
        let id = id(
            &mut s,
            "add_clip",
            json!({"track_id":tr,"asset_id":assets[a],"source_type":"media","start":t(b),"duration":t(c-b),"in_point":t(src)}),
            "clip_id",
        );
        op(&mut s, "set_audio", json!({"clip_id":id,"mute":true}));
    }
    s
}
fn frames(s: &mut Session) -> Vec<Vec<f32>> {
    render::prepare_range(&s.project, &mut s.cache, 0., t(END - 1)).unwrap();
    (0..END)
        .map(|f| render::render_frame(&s.project, t(f), &s.cache).unwrap().d)
        .collect()
}
fn exact_frames(s: &mut Session, expect: &[Vec<f32>]) {
    for (f, (actual, want)) in frames(s).iter().zip(expect).enumerate() {
        assert!(
            actual
                .iter()
                .zip(want)
                .all(|(a, b)| a.to_bits() == b.to_bits()),
            "exact independent picture {f}"
        );
    }
}
fn exact_pcm(s: &Session) {
    let out = kimo_core::audio::mix_strict(&s.project).unwrap();
    assert_eq!(out.len(), sample(END) as usize * 2);
    let first = sample(1);
    let last = sample(19);
    assert_eq!((first, last), (1602, 30430));
    for i in 0..sample(END) {
        for ch in 0..2 {
            let val = if (first..last).contains(&i) {
                let n = i - first;
                i32::from(val(321 + n, ch, 7)) + i32::from(val(777 + n, ch, 19))
            } else {
                0
            };
            assert_eq!(
                out[(2 * i + ch) as usize],
                val as f32 / 32768.,
                "exact independent PCM {i}/{ch}"
            );
        }
    }
}
fn plan(s: &mut Session, tool: &str, req: &Value) -> Value {
    let before = serde_json::to_vec(&s.project).unwrap();
    let h = (s.undo.len(), s.redo.len(), s.project.next_id);
    let q = op(s, tool, req.clone());
    assert_eq!(serde_json::to_vec(&s.project).unwrap(), before);
    assert_eq!((s.undo.len(), s.redo.len(), s.project.next_id), h);
    q
}
fn apply_args(req: &Value, p: &Value) -> Value {
    let mut q = req.clone();
    q["expected_plan_sha256"] = p["plan_sha256"].clone();
    q
}
fn branch(path: &Path) -> Session {
    let mut s = Session::new();
    op(&mut s, "load_project", json!({"path":path}));
    s
}
fn fixed(s: &Session, g: &str) -> Vec<(String, Vec<u8>)> {
    let rec = &s.project.editorial.multicams[g];
    ["audio", "audio:4"]
        .iter()
        .map(|key| {
            let id = rec.generated_ids[*key].clone();
            (
                id.clone(),
                serde_json::to_vec(s.project.find_clip(&id).unwrap()).unwrap(),
            )
        })
        .collect()
}

#[test]
fn exact_staggered_assembly_reangle_and_project_merge_preserve_two_recorder_strips() {
    let dir = Dir::new();
    let paths = ["a.mov", "b.mov", "c.mov", "boom.wav", "radio.wav"]
        .map(|f| dir.0.join(f))
        .to_vec();
    for (i, seed) in [3, 29, 43].into_iter().enumerate() {
        movie(&paths[i], seed);
    }
    wav(&paths[3], 7);
    wav(&paths[4], 19);
    let mut s = fresh();
    let protected_id = protected(&mut s);
    let protected_before = serde_json::to_vec(&s.project.tracks[0]).unwrap();
    let assets = paths
        .iter()
        .map(|p| id(&mut s, "import_media", json!({"path":p}), "asset_id"))
        .collect::<Vec<_>>();
    let req = json!({"record_in_frame":1,"record_out_frame":19,
        "cameras":[
          {"role":"wide","asset_id":assets[0],"record_in_frame":0,"record_out_frame":9,"source_in_frame":2},
          {"role":"side","asset_id":assets[1],"record_in_frame":6,"record_out_frame":15,"source_in_frame":5},
          {"role":"reverse","asset_id":assets[2],"record_in_frame":13,"record_out_frame":21,"source_in_frame":7}],
        "sound":[{"role":"boom","asset_id":assets[3],"source_in_sample":321},{"role":"radio","asset_id":assets[4],"source_in_sample":777}],
        "picture_segments":[{"angle":0,"record_in_frame":1,"record_out_frame":7},
          {"angle":1,"record_in_frame":7,"record_out_frame":14},{"angle":2,"record_in_frame":14,"record_out_frame":19}]});
    bad(&mut s, "plan_native_multicam_assembly", req.clone(), "pin");
    op(&mut s, "pin_original_media", json!({"asset_ids":assets}));
    // A 96 kHz recorder with valid one-second handles is deliberately
    // outside this native 48 kHz assembly profile. Do not silently resample.
    let high = dir.0.join("96k-recorder.wav");
    let w = std::fs::read(&paths[3]).unwrap();
    let mut high_bytes = w[..44].to_vec();
    let data_size = (2 * (w.len() - 44)) as u32;
    high_bytes[4..8].copy_from_slice(&(data_size + 36).to_le_bytes());
    high_bytes[24..28].copy_from_slice(&96000u32.to_le_bytes());
    high_bytes[28..32].copy_from_slice(&384000u32.to_le_bytes());
    high_bytes[40..44].copy_from_slice(&data_size.to_le_bytes());
    high_bytes.extend_from_slice(&w[44..]);
    high_bytes.extend_from_slice(&w[44..]);
    std::fs::write(&high, high_bytes).unwrap();
    let high_asset = id(&mut s, "import_media", json!({"path":high}), "asset_id");
    op(
        &mut s,
        "pin_original_media",
        json!({"asset_ids":[high_asset]}),
    );
    let mut mixed_rate = req.clone();
    mixed_rate["sound"][0]["asset_id"] = json!(high_asset);
    bad(
        &mut s,
        "plan_native_multicam_assembly",
        mixed_rate,
        "native 48 kHz",
    );
    let mut gap = req.clone();
    gap["picture_segments"][1]["record_in_frame"] = json!(8);
    bad(&mut s, "plan_native_multicam_assembly", gap, "contiguous");
    let mut unavailable = req.clone();
    unavailable["picture_segments"][0]["angle"] = json!(1);
    bad(
        &mut s,
        "plan_native_multicam_assembly",
        unavailable,
        "available",
    );
    let mut short = req.clone();
    short["sound"][0]["source_in_sample"] = json!(40000);
    bad(&mut s, "plan_native_multicam_assembly", short, "handles");
    let q = plan(&mut s, "plan_native_multicam_assembly", &req);
    assert_eq!(q["record_in_sample"], 1602);
    assert_eq!(q["record_out_sample"], 30430);
    assert_eq!(q["fixed_audio_clips"].as_array().unwrap().len(), 2);
    assert_eq!(q["native_source_proof"], "private_sha256_snapshot_v1");
    assert_eq!(q["automatic_sync_inferred"], false);
    let apply = apply_args(&req, &q);
    let mut stale = apply.clone();
    stale["sound"][0]["source_in_sample"] = json!(322);
    bad(&mut s, "apply_native_multicam_assembly", stale, "stale");
    let original = std::fs::read(&paths[4]).unwrap();
    let mut decoy = original.clone();
    *decoy.last_mut().unwrap() ^= 1;
    let m = std::fs::metadata(&paths[4]).unwrap().modified().unwrap();
    let restore = |v: &[u8]| {
        std::fs::write(&paths[4], v).unwrap();
        std::fs::OpenOptions::new()
            .write(true)
            .open(&paths[4])
            .unwrap()
            .set_times(std::fs::FileTimes::new().set_modified(m))
            .unwrap();
    };
    restore(&decoy);
    bad(
        &mut s,
        "apply_native_multicam_assembly",
        apply.clone(),
        "identity",
    );
    restore(&original);
    let before_project = serde_json::to_vec(&s.project).unwrap();
    let history = s.undo.len();
    let a = op(&mut s, "apply_native_multicam_assembly", apply);
    assert_eq!(s.undo.len(), history + 1);
    assert_eq!(a["picture_segments"], q["picture_segments"]);
    assert_eq!(a["fixed_audio_clips"], q["fixed_audio_clips"]);
    let g = a["multicam_id"].as_str().unwrap().to_owned();
    let track = a["track_id"].as_str().unwrap().to_owned();
    assert_eq!(
        s.project.editorial.multicams[&g].native_audio_angles,
        vec![3, 4]
    );
    let fixed_ids = fixed(&s, &g);
    assert_ne!(fixed_ids[0].0, fixed_ids[1].0);
    let base_ref = frames(&mut direct(&paths, false));
    let reangle_ref = frames(&mut direct(&paths, true));
    assert_ne!(base_ref[6], reangle_ref[6]);
    exact_frames(&mut s, &base_ref);
    exact_pcm(&s);
    assert_eq!(
        serde_json::to_vec(&s.project.tracks[0]).unwrap(),
        protected_before
    );
    op(&mut s, "undo", json!({}));
    assert_eq!(serde_json::to_vec(&s.project).unwrap(), before_project);
    op(&mut s, "redo", json!({}));
    exact_frames(&mut s, &base_ref);
    exact_pcm(&s);
    assert_eq!(fixed(&s, &g), fixed_ids);

    let base = dir.0.join("base.kimo");
    op(&mut s, "save_project", json!({"path":base}));
    let doc: Value = serde_json::from_slice(&std::fs::read(&base).unwrap()).unwrap();
    assert_eq!(doc["kimo"]["schema_version"], 25);
    let low = dir.0.join("underdeclared.kimo");
    let mut wrong = doc.clone();
    wrong["kimo"]["schema_version"] = json!(24);
    std::fs::write(&low, serde_json::to_vec(&wrong).unwrap()).unwrap();
    bad(
        &mut Session::new(),
        "load_project",
        json!({"path":low}),
        "schema_version 25",
    );
    bad(
        &mut s,
        "switch_angle",
        json!({"multicam_id":g,"t":t(7),"angle":2}),
        "plan_multicam_picture_range",
    );
    bad(
        &mut s,
        "plan_multicam_picture_range",
        json!({"multicam_id":g,"record_in_frame":3,"record_out_frame":7,"angle":1}),
        "handles",
    );
    op(&mut s, "set_track", json!({"track_id":track,"locked":true}));
    let reangle = json!({"multicam_id":g,"record_in_frame":6,"record_out_frame":9,"angle":1});
    bad(
        &mut s,
        "plan_multicam_picture_range",
        reangle.clone(),
        "locked",
    );
    op(
        &mut s,
        "set_track",
        json!({"track_id":track,"locked":false}),
    );

    let q = plan(&mut s, "plan_multicam_picture_range", &reangle);
    let a = op(
        &mut s,
        "apply_multicam_picture_range",
        apply_args(&reangle, &q),
    );
    assert_eq!(a["fixed_audio_clips"].as_array().unwrap().len(), 2);
    assert!(a["fixed_audio_unchanged"].as_bool().unwrap());
    assert_eq!(fixed(&s, &g), fixed_ids);
    exact_frames(&mut s, &reangle_ref);
    exact_pcm(&s);
    op(&mut s, "undo", json!({}));
    exact_frames(&mut s, &base_ref);
    exact_pcm(&s);
    op(&mut s, "redo", json!({}));
    exact_frames(&mut s, &reangle_ref);
    exact_pcm(&s);
    let incoming = dir.0.join("incoming.kimo");
    op(&mut s, "save_project", json!({"path":incoming}));
    let mut reopened = branch(&incoming);
    exact_frames(&mut reopened, &reangle_ref);
    exact_pcm(&reopened);
    assert_eq!(fixed(&reopened, &g), fixed_ids);
    // An actual separate saved branch merge carrying the complete edited
    // multicam owner, with neither fixed sound nor unrelated marker lost.
    let mut current = branch(&base);
    let marker = id(
        &mut current,
        "add_marker",
        json!({"time":t(11),"name":"Editor A anchor"}),
        "marker_id",
    );
    let args = json!({"base":format!("file:{}",base.display()),"theirs":format!("file:{}",incoming.display()),"merge_profile":"verified_editorial","on_conflict":"fail","dry_run":true});
    let m = plan(&mut current, "project_merge", &args);
    assert_eq!(m["admissible"], true, "{m}");
    let mut apply = apply_args(&args, &m);
    apply["dry_run"] = json!(false);
    op(&mut current, "project_merge", apply);
    assert!(current.project.markers.iter().any(|m| m.id == marker));
    assert_eq!(fixed(&current, &g), fixed_ids);
    exact_frames(&mut current, &reangle_ref);
    exact_pcm(&current);
    assert_eq!(
        serde_json::to_vec(
            current
                .project
                .tracks
                .iter()
                .find(|t| t.id == protected_id)
                .unwrap()
        )
        .unwrap(),
        protected_before
    );
}
