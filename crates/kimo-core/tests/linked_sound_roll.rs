//! Native picture and audio oracles for linked sound-only J/L roll.
//! The fixture first introduces fractional NTSC tick residuals and then
//! edits by individual samples; neither oracle derives from engine ticks.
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
        static NEXT: AtomicU64 = AtomicU64::new(0);
        loop {
            let p = std::env::temp_dir().join(format!(
                "kimo-linked-sound-roll-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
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
fn reject(s: &mut Session, n: &str, a: Value, reason: &str) {
    let p = serde_json::to_vec(&s.project).unwrap();
    let history = (s.undo.len(), s.redo.len(), s.project.next_id);
    let e = dispatch(s, n, &a).unwrap_err();
    assert!(e.contains(reason), "{n}: expected {reason:?}, got {e}");
    assert_eq!(serde_json::to_vec(&s.project).unwrap(), p);
    assert_eq!((s.undo.len(), s.redo.len(), s.project.next_id), history);
}
fn sample(f: i64) -> i64 {
    (2 * f * 1001 * 48000 + 30000) / (2 * 30000)
}
fn secs(f: i64) -> f64 {
    f as f64 * 1001. / 30000.
}
fn val(i: i64, ch: i64, seed: i64) -> i16 {
    ((73 * i + 233 * ch + 149 * seed) % 4093 - 2046) as i16
}
fn wave(p: &Path, seed: i64) {
    let size = 4 * 48000_u32;
    let mut b = Vec::new();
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
    std::fs::write(p, b).unwrap();
}
fn pic(p: &Path) {
    let raw = p.with_extension("rgb");
    let mut rgb = vec![];
    for f in 0..30u8 {
        for y in 0..32u8 {
            for x in 0..32u8 {
                rgb.extend([f * 8, 2 * x + f, 2 * y + f]);
            }
        }
    }
    std::fs::write(&raw, rgb).unwrap();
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
        .arg(p)
        .status()
        .unwrap()
        .success());
}
fn pictures(s: &mut Session) -> Vec<Vec<f32>> {
    (1..12)
        .map(|f| {
            let t = secs(f);
            render::prepare_range(&s.project, &mut s.cache, t, t).unwrap();
            render::render_frame(&s.project, t, &s.cache).unwrap().d
        })
        .collect()
}
fn verify_audio(s: &Session, cut: i64) {
    let p = kimo_core::audio::mix_strict(&s.project).unwrap();
    let lo = sample(1);
    let hi = sample(12);
    assert!(p.len() >= 2 * hi as usize);
    for i in 0..p.len() / 2 {
        let i = i as i64;
        for ch in 0..2 {
            let expected = if !(lo..hi).contains(&i) {
                0i32
            } else if i < cut {
                i32::from(val(501 + i - lo, ch, 1)) + i32::from(val(1801 + i - lo, ch, 19))
            } else {
                // Right source absolute origin is independent of moving cut;
                // preserving the same source offset through a J/L edit is
                // what the PCM oracle demands.
                i32::from(val(3001 + i - sample(6), ch, 39))
                    + i32::from(val(4001 + i - sample(6), ch, 62))
            };
            assert_eq!(
                p[(2 * i + ch) as usize],
                expected as f32 / 32768.,
                "record sample {i}, channel {ch}"
            );
        }
    }
}
fn plan_apply(s: &mut Session, left: &str, right: &str, d: i64, want: i64, split: &str) {
    let r = json!({"left_group_id":left,"right_group_id":right,"delta_samples":d});
    let p = serde_json::to_vec(&s.project).unwrap();
    let before = s.undo.len();
    let q = cmd(s, "plan_linked_sound_roll", r.clone());
    assert_eq!(serde_json::to_vec(&s.project).unwrap(), p);
    assert_eq!(s.undo.len(), before);
    assert_eq!(q["fixed_picture_cut_frame"], 7);
    assert_eq!(q["new_cut_sample"], want);
    assert_eq!(q["split"], split);
    assert_eq!(q["microphone_cuts"].as_array().unwrap().len(), 2);
    for m in q["microphone_cuts"].as_array().unwrap() {
        assert_eq!(m["new_cut_sample"], want);
        assert_eq!(
            m["new_right_source_in_sample"].as_i64().unwrap()
                - m["old_right_source_in_sample"].as_i64().unwrap(),
            d
        );
    }
    let mut apply = r;
    apply["expected_plan_sha256"] = q["plan_sha256"].clone();
    let applied = cmd(s, "apply_linked_sound_roll", apply);
    assert_eq!(applied["microphone_cuts"], q["microphone_cuts"]);
    assert_eq!(s.undo.len(), before + 1);
    verify_audio(s, want);
}

#[test]
fn two_microphones_fractional_ntsc_sound_roll_matches_full_pcm_and_fixed_picture() {
    let dir = Dir::new();
    let v = dir.0.join("camera.mov");
    pic(&v);
    let files = (0..4)
        .map(|i| dir.0.join(format!("source-{i}.wav")))
        .collect::<Vec<_>>();
    for (p, seed) in files.iter().zip([1, 19, 39, 62]) {
        wave(p, seed);
    }
    let mut s = Session::new();
    cmd(
        &mut s,
        "project_set",
        json!({"width":32,"height":32,"fps":30000./1001.}),
    );
    let vt = id(&mut s, "add_track", json!({}), "track_id");
    let a = id(&mut s, "add_track", json!({}), "track_id");
    let b = id(&mut s, "add_track", json!({}), "track_id");
    let camera = id(&mut s, "import_media", json!({"path":v}), "asset_id");
    let assets = files
        .iter()
        .map(|p| id(&mut s, "import_media", json!({"path":p}), "asset_id"))
        .collect::<Vec<_>>();
    let mut groups = vec![];
    let mut picture_ids = vec![];
    for (row, (lo, hi, source, ain, bin)) in [(1, 6, 1, 501, 1801), (6, 12, 11, 3001, 4001)]
        .into_iter()
        .enumerate()
    {
        let p = id(
            &mut s,
            "add_clip",
            json!({"track_id":vt,"source_type":"media","asset_id":camera,"start":secs(lo),"duration":secs(hi-lo),"in_point":secs(source)}),
            "clip_id",
        );
        cmd(&mut s, "set_audio", json!({"clip_id":p,"mute":true}));
        let mut mic = vec![];
        for (j, (tr, ip)) in [(&a, ain), (&b, bin)].into_iter().enumerate() {
            mic.push(id(&mut s,"add_audio_clip",json!({"track_id":tr,"asset_id":assets[2*row+j],"start":sample(lo)as f64/48000.,"duration":(sample(hi)-sample(lo))as f64/48000.,"in_point":ip as f64/48000.}),"clip_id"));
        }
        if row == 1 {
            mic.reverse();
        } // corresponding microphones are track-matched, never position-matched
        groups.push(id(
            &mut s,
            "link_av_clips",
            json!({"picture_clip_id":p,"audio_clip_ids":mic}),
            "group_id",
        ));
        picture_ids.push(p);
    }
    let left = &groups[0];
    let right = &groups[1];
    cmd(
        &mut s,
        "edit_linked_av",
        json!({"group_id":left,"right_group_id":right,"kind":"roll","delta_frames":1}),
    );
    // Raw sound edge was originally snap(sample6), then advanced by 1.6016e3
    // samples in rational time. Its projected edge is therefore one sample
    // later than the picture frame-7 projection, not a fresh nearest-frame snap.
    let residual_cut = (2 * (sample(6) * 30000 + 1001 * 48000) + 30000) / (2 * 30000);
    assert_eq!(residual_cut, sample(7) + 1);
    verify_audio(&s, residual_cut);
    let req = json!({"left_group_id":left,"right_group_id":right,"delta_samples":-37});
    reject(&mut s, "plan_linked_sound_roll", req.clone(), "pin");
    cmd(&mut s, "pin_original_media", json!({"asset_ids":assets}));
    // A locked camera is explicitly supported: this operation cannot write it.
    cmd(&mut s, "set_track", json!({"track_id":vt,"locked":true}));
    let native_frames = pictures(&mut s);
    let picture_track =
        serde_json::to_vec(s.project.tracks.iter().find(|x| x.id == vt).unwrap()).unwrap();
    let original = serde_json::to_vec(&s.project).unwrap();
    let q = cmd(&mut s, "plan_linked_sound_roll", req.clone());
    let mut apply = req.clone();
    apply["expected_plan_sha256"] = q["plan_sha256"].clone();
    let mut stale = apply.clone();
    stale["delta_samples"] = json!(-36);
    reject(&mut s, "apply_linked_sound_roll", stale, "stale");
    let mut changed = std::fs::read(&files[3]).unwrap();
    let i = changed.len() - 1;
    changed[i] ^= 1;
    std::fs::write(&files[3], changed).unwrap();
    reject(&mut s, "apply_linked_sound_roll", apply, "identity");
    wave(&files[3], 62);
    assert_eq!(serde_json::to_vec(&s.project).unwrap(), original);
    plan_apply(&mut s, left, right, -37, residual_cut - 37, "J");
    let j_state = serde_json::to_vec(&s.project).unwrap();
    assert_eq!(pictures(&mut s), native_frames);
    assert_eq!(
        serde_json::to_vec(s.project.tracks.iter().find(|x| x.id == vt).unwrap()).unwrap(),
        picture_track
    );
    cmd(&mut s, "undo", json!({}));
    assert_eq!(serde_json::to_vec(&s.project).unwrap(), original);
    verify_audio(&s, residual_cut);
    cmd(&mut s, "redo", json!({}));
    assert_eq!(serde_json::to_vec(&s.project).unwrap(), j_state);
    verify_audio(&s, residual_cut - 37);
    plan_apply(&mut s, left, right, 160, residual_cut + 123, "L");
    assert_eq!(pictures(&mut s), native_frames);
    assert_eq!(
        serde_json::to_vec(s.project.tracks.iter().find(|x| x.id == vt).unwrap()).unwrap(),
        picture_track
    );
    for p in &picture_ids {
        assert!(s.project.find_clip(p).is_some());
    }
    let saved = dir.0.join("saved.kimo");
    cmd(&mut s, "save_project", json!({"path":saved}));
    let mut loaded = Session::new();
    cmd(&mut loaded, "load_project", json!({"path":saved}));
    verify_audio(&loaded, residual_cut + 123);
    assert_eq!(pictures(&mut loaded), native_frames);
    cmd(
        &mut loaded,
        "set_track",
        json!({"track_id":b,"locked":true}),
    );
    reject(&mut loaded, "plan_linked_sound_roll", req.clone(), "locked");
    cmd(
        &mut loaded,
        "set_track",
        json!({"track_id":b,"locked":false}),
    );
    let mut huge = req.clone();
    huge["delta_samples"] = json!(20000);
    reject(
        &mut loaded,
        "plan_linked_sound_roll",
        huge,
        "positive duration",
    );
    // Occupied ordinary material on a microphone track cannot be guessed or
    // mixed through the reviewed sound cut.
    cmd(
        &mut loaded,
        "add_audio_clip",
        json!({"track_id":a,"asset_id":assets[0],"start":secs(7),"duration":secs(1),"in_point":0}),
    );
    reject(&mut loaded, "plan_linked_sound_roll", req, "overlaps");
}
