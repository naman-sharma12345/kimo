//! The oracle uses independent NTSC rational arithmetic, authored PCM16
//! codes, and a separate uninterrupted picture-only source reference.
use kimo_core::{
    commands::{dispatch, Session},
    render,
};
use serde_json::{json, Value};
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
                "kimo-recovery-sourcepatch-{}-{}",
                std::process::id(),
                N.fetch_add(1, Ordering::Relaxed)
            ));
            match std::fs::create_dir(&p) {
                Ok(()) => return Self(p),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => panic!("fixture: {e}"),
            }
        }
    }
}
impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
fn cmd(s: &mut Session, n: &str, a: Value) -> Value {
    dispatch(s, n, &a).unwrap_or_else(|e| panic!("{n}: {e}"))
}
fn id(s: &mut Session, n: &str, a: Value, key: &str) -> String {
    cmd(s, n, a)[key].as_str().unwrap().to_owned()
}
fn t(f: i64) -> f64 {
    f as f64 * 1001. / 30000.
}
fn samp(f: i64) -> i64 {
    (2 * f * 1001 * 48000 + 30000) / (2 * 30000)
}
fn pcm(i: i64, ch: i64, seed: i64) -> i16 {
    ((i * 73 + ch * 263 + seed * 61) % 24569 - 12284) as i16
}
fn wave(path: &Path, seed: i64) {
    let n = 48000i64;
    let size = (4 * n) as u32;
    let mut w = Vec::new();
    w.extend(b"RIFF");
    w.extend((size + 36).to_le_bytes());
    w.extend(b"WAVEfmt ");
    w.extend(16u32.to_le_bytes());
    w.extend(1u16.to_le_bytes());
    w.extend(2u16.to_le_bytes());
    w.extend(48000u32.to_le_bytes());
    w.extend(192000u32.to_le_bytes());
    w.extend(4u16.to_le_bytes());
    w.extend(16u16.to_le_bytes());
    w.extend(b"data");
    w.extend(size.to_le_bytes());
    for i in 0..n {
        for c in 0..2 {
            w.extend(pcm(i, c, seed).to_le_bytes());
        }
    }
    std::fs::write(path, w).unwrap();
}
fn movie(path: &Path, seed: u8) {
    // Direct RGB24 raw input, each ordinal independently distinguishable.
    let raw = path.with_extension("rgb");
    let mut pixels = Vec::new();
    for f in 0..23u8 {
        for y in 0..32u8 {
            for x in 0..32u8 {
                pixels.extend([f * 8 + seed, 2 * x + seed, 2 * y + f]);
            }
        }
    }
    std::fs::write(&raw, pixels).unwrap();
    assert!(Command::new("ffmpeg")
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
        .success());
}
fn setup() -> Session {
    let mut s = Session::new();
    cmd(
        &mut s,
        "project_set",
        json!({"width":32,"height":32,"fps":30000./1001.}),
    );
    s
}
fn frame(s: &mut Session, f: i64) -> Vec<f32> {
    render::prepare_range(&s.project, &mut s.cache, t(f), t(f)).unwrap();
    render::render_frame(&s.project, t(f), &s.cache).unwrap().d
}
fn rejection(s: &mut Session, n: &str, a: Value, reason: &str) {
    let before = serde_json::to_vec(&s.project).unwrap();
    let h = (s.undo.len(), s.redo.len(), s.project.next_id);
    let e = dispatch(s, n, &a).unwrap_err();
    assert!(e.to_lowercase().contains(reason), "{n}: {e}");
    assert_eq!(serde_json::to_vec(&s.project).unwrap(), before);
    assert_eq!((s.undo.len(), s.redo.len(), s.project.next_id), h);
}

#[test]
fn cut_through_matches_every_native_picture_and_pcm_code_then_rejects_stale_edits() {
    let d = Dir::new();
    let v0 = d.0.join("old.mov");
    let v1 = d.0.join("new.mov");
    let a0 = d.0.join("old.wav");
    let a1 = d.0.join("new.wav");
    movie(&v0, 3);
    movie(&v1, 29);
    wave(&a0, 1);
    wave(&a1, 19);
    let mut s = setup();
    let v = id(&mut s, "add_track", json!({}), "track_id");
    let a = id(&mut s, "add_track", json!({}), "track_id");
    let mut asset = |p: &Path| id(&mut s, "import_media", json!({"path":p}), "asset_id");
    let old = asset(&v0);
    let new = asset(&v1);
    let old_sound = asset(&a0);
    let new_sound = asset(&a1);
    let p = id(
        &mut s,
        "add_clip",
        json!({"track_id":v,"source_type":"media","asset_id":old,"start":t(1),"duration":t(8),"in_point":t(2)}),
        "clip_id",
    );
    cmd(
        &mut s,
        "set_meta",
        json!({"id":p,"target":"clip","name":"cameraA"}),
    );
    cmd(&mut s, "set_audio", json!({"clip_id":p,"mute":true}));
    let mic = id(
        &mut s,
        "add_audio_clip",
        json!({"track_id":a,"asset_id":old_sound,"start":samp(1) as f64/48000.,"duration":(samp(9)-samp(1)) as f64/48000.,"in_point":117./48000.}),
        "clip_id",
    );
    let g = id(
        &mut s,
        "link_av_clips",
        json!({"picture_clip_id":p,"audio_clip_ids":[mic]}),
        "group_id",
    );
    let mut r = json!({"group_id":g,"record_in_frame":3,"record_out_frame":6,"picture":{"asset_id":new,"source_in_frame":13},"sound":{}});
    r["sound"][&mic] = json!({"asset_id":new_sound,"source_in_sample":777});
    let normal_next = s.project.next_id;
    for (counter, reason) in [
        (
            g.strip_prefix("avlink").unwrap().parse::<u64>().unwrap(),
            "collision",
        ),
        (
            p.strip_prefix("clip").unwrap().parse::<u64>().unwrap() - 1,
            "collision",
        ),
        (u64::MAX, "overflow"),
    ] {
        s.project.next_id = counter;
        rejection(&mut s, "plan_linked_source_patch", r.clone(), reason);
    }
    s.project.next_id = normal_next;
    rejection(&mut s, "plan_linked_source_patch", r.clone(), "pin");
    cmd(
        &mut s,
        "pin_original_media",
        json!({"asset_ids":[old,new,old_sound,new_sound]}),
    );
    let mut refpic = setup();
    let rtrack = id(&mut refpic, "add_track", json!({}), "track_id");
    let refasset = id(&mut refpic, "import_media", json!({"path":v1}), "asset_id");
    cmd(
        &mut refpic,
        "add_clip",
        json!({"track_id":rtrack,"source_type":"media","asset_id":refasset,"start":0.,"duration":t(9),"in_point":t(10)}),
    );
    let before = (1..9).map(|f| frame(&mut s, f)).collect::<Vec<_>>();
    let ref_frames = (3..6).map(|f| frame(&mut refpic, f)).collect::<Vec<_>>();
    let original = serde_json::to_vec(&s.project).unwrap();
    let history = s.undo.len();
    let planned = cmd(&mut s, "plan_linked_source_patch", r.clone());
    r["expected_plan_sha256"] = planned["plan_sha256"].clone();
    assert_eq!(s.undo.len(), history);
    assert_eq!(serde_json::to_vec(&s.project).unwrap(), original);
    let mut bad = r.clone();
    bad["picture"]["source_in_frame"] = json!(12);
    rejection(&mut s, "apply_linked_source_patch", bad, "stale");
    let mut changed = std::fs::read(&a1).unwrap();
    let last = changed.len() - 1;
    changed[last] ^= 1;
    std::fs::write(&a1, &changed).unwrap();
    rejection(&mut s, "apply_linked_source_patch", r.clone(), "identity");
    wave(&a1, 19);
    let applied = cmd(&mut s, "apply_linked_source_patch", r.clone());
    assert_eq!(applied["pieces"], planned["pieces"]);
    assert_eq!(s.undo.len(), history + 1);
    assert_eq!(s.project.editorial.av_links.len(), 3);
    assert_eq!(
        s.project
            .tracks
            .iter()
            .flat_map(|t| &t.clips)
            .filter(|c| c.name.as_deref() == Some("cameraA"))
            .count(),
        1
    );
    assert_eq!(
        s.project.find_clip(&p).unwrap().name.as_deref(),
        Some("cameraA")
    );
    assert_eq!(applied["pieces"][0]["group_id"], g);
    for f in 1..9 {
        let actual = frame(&mut s, f);
        let expected = if (3..6).contains(&f) {
            &ref_frames[(f - 3) as usize]
        } else {
            &before[(f - 1) as usize]
        };
        assert!(
            actual == *expected,
            "full native picture mismatch on record frame {f}"
        );
    }
    let sounds = kimo_core::audio::mix_strict(&s.project).unwrap();
    for i in samp(1)..samp(9) {
        let (origin, seed) = if (samp(3)..samp(6)).contains(&i) {
            (777 + i - samp(3), 19)
        } else {
            (117 + i - samp(1), 1)
        };
        for ch in 0..2 {
            let got = sounds[(2 * i + ch) as usize];
            let want = pcm(origin, ch, seed) as f32 / 32768.;
            assert_eq!(
                got, want,
                "record sample {i} channel {ch}, expected source {origin}"
            );
        }
    }
    let saved = s.project.clone();
    cmd(&mut s, "undo", json!({}));
    assert_eq!(s.project.editorial.av_links.len(), 1);
    for f in 1..9 {
        assert!(frame(&mut s, f) == before[(f - 1) as usize]);
    }
    cmd(&mut s, "redo", json!({}));
    assert_eq!(
        serde_json::to_value(&s.project).unwrap(),
        serde_json::to_value(saved).unwrap()
    );
    let dest = d.0.join("roundtrip.kimo");
    cmd(&mut s, "save_project", json!({"path":dest}));
    let mut s2 = Session::new();
    cmd(&mut s2, "load_project", json!({"path":dest}));
    assert_eq!(kimo_core::audio::mix_strict(&s2.project).unwrap(), sounds);
    assert!(frame(&mut s2, 5) == ref_frames[2]);
    // Check the lock before visiting the media.
    cmd(&mut s2, "set_track", json!({"track_id":a,"locked":true}));
    let mut plan = r.clone();
    plan.as_object_mut().unwrap().remove("expected_plan_sha256");
    plan["record_in_frame"] = json!(1);
    plan["record_out_frame"] = json!(3);
    rejection(&mut s2, "plan_linked_source_patch", plan.clone(), "locked");
    plan["sound"] = json!({});
    rejection(&mut s2, "plan_linked_source_patch", plan, "source patch");
}
