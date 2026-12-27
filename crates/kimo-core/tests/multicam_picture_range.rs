//! Exact source ordinals for a whole-window multicam re-angle: native NTSC
//! pictures, a continuous recorder bed and another independent microphone.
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
fn frames(s: &mut Session) -> Vec<Vec<f32>> {
    (0..15)
        .map(|f| {
            let t = t(f);
            render::prepare_range(&s.project, &mut s.cache, t, t).unwrap();
            render::render_frame(&s.project, t, &s.cache).unwrap().d
        })
        .collect()
}
fn audio(s: &Session) -> Vec<f32> {
    let p = kimo_core::audio::mix_strict(&s.project).unwrap();
    assert_eq!(p.len(), 2 * 24024);
    for i in 0..24024i64 {
        for ch in 0..2 {
            let exact = i32::from(val(321 + i, ch, 7)) + i32::from(val(777 + i, ch, 19));
            assert_eq!(
                p[(2 * i + ch) as usize],
                exact as f32 / 32768.,
                "independent mixed sample {i}/{ch}"
            );
        }
    }
    p
}
fn original(s: &Session, g: &str) -> String {
    s.project.editorial.multicams[g].generated_ids["audio"].clone()
}
#[test]
fn verified_reangle_replaces_only_exact_range_and_keeps_two_microphones() {
    let dir = Dir::new();
    let ca = dir.0.join("a.mov");
    let cb = dir.0.join("b.mov");
    movie(&ca, 3);
    movie(&cb, 29);
    let wa = dir.0.join("bed.wav");
    let wb = dir.0.join("second.wav");
    wav(&wa, 7);
    wav(&wb, 19);
    let mut s = fresh();
    let assets = [&ca, &cb, &wa, &wb]
        .into_iter()
        .map(|p| id(&mut s, "import_media", json!({"path":p}), "asset_id"))
        .collect::<Vec<_>>();
    let mut tracks = vec![];
    let mut clips = vec![];
    for (i, src) in [2, 10].into_iter().enumerate() {
        let t1 = id(&mut s, "add_track", json!({}), "track_id");
        let c = id(
            &mut s,
            "add_clip",
            json!({"track_id":t1,"source_type":"media","asset_id":assets[i],"start":0.,"duration":t(15),"in_point":t(src)}),
            "clip_id",
        );
        clips.push(c);
        tracks.push(t1);
    }
    for (i, src) in [321, 777].into_iter().enumerate() {
        let t1 = id(&mut s, "add_track", json!({}), "track_id");
        let c = id(
            &mut s,
            "add_audio_clip",
            json!({"track_id":t1,"asset_id":assets[i+2],"start":0.,"duration":24024./48000.,"in_point":src as f64/48000.}),
            "clip_id",
        );
        clips.push(c);
        tracks.push(t1);
    }
    let g = id(
        &mut s,
        "add_multicam",
        json!({"angles":clips[..3],"audio_angle":2}),
        "multicam_id",
    );
    for (f, angle) in [(5, 1), (8, 0), (12, 1)] {
        op(
            &mut s,
            "switch_angle",
            json!({"multicam_id":g,"t":t(f),"angle":angle}),
        );
    }
    let req = json!({"multicam_id":g,"record_in_frame":3,"record_out_frame":9,"angle":1});
    bad(&mut s, "plan_multicam_picture_range", req.clone(), "pin");
    op(&mut s, "pin_original_media", json!({"asset_ids":assets}));
    op(
        &mut s,
        "set_track",
        json!({"track_id":tracks[3],"locked":true}),
    );
    let bed = original(&s, &g);
    let gen_track = s.project.editorial.multicams[&g].track_id.clone();
    let bed_bytes = serde_json::to_vec(s.project.find_clip(&bed).unwrap()).unwrap();
    let external =
        serde_json::to_vec(s.project.tracks.iter().find(|t| t.id == tracks[3]).unwrap()).unwrap();
    let down = s
        .project
        .tracks
        .iter()
        .find(|t| t.id == gen_track)
        .unwrap()
        .clips[3]
        .clone();
    let before = frames(&mut s);
    let sound = audio(&s);
    let mut reference = fresh();
    let tr = id(&mut reference, "add_track", json!({}), "track_id");
    let a = id(
        &mut reference,
        "import_media",
        json!({"path":cb}),
        "asset_id",
    );
    op(
        &mut reference,
        "add_clip",
        json!({"track_id":tr,"source_type":"media","asset_id":a,"start":0.,"duration":t(15),"in_point":t(10)}),
    );
    let new = frames(&mut reference);
    let old = serde_json::to_vec(&s.project).unwrap();
    let history = s.undo.len();
    let q = op(&mut s, "plan_multicam_picture_range", req.clone());
    assert_eq!(serde_json::to_vec(&s.project).unwrap(), old);
    assert_eq!(s.undo.len(), history);
    assert_eq!(q["fixed_audio_clip_id"], bed);
    let mut apply = req.clone();
    apply["expected_plan_sha256"] = q["plan_sha256"].clone();
    let mut stale = apply.clone();
    stale["record_out_frame"] = json!(10);
    bad(&mut s, "apply_multicam_picture_range", stale, "stale");
    let original = std::fs::read(&cb).unwrap();
    let mut changed = original.clone();
    let i = changed.len() - 1;
    changed[i] ^= 1;
    std::fs::write(&cb, changed).unwrap();
    bad(&mut s, "apply_multicam_picture_range", apply, "identity");
    std::fs::write(&cb, original).unwrap();
    let normal_id = s.project.next_id;
    s.project.next_id = down.id.strip_prefix("clip").unwrap().parse().unwrap();
    bad(
        &mut s,
        "plan_multicam_picture_range",
        req.clone(),
        "ID collision",
    );
    s.project.next_id = normal_id;
    op(
        &mut s,
        "set_track",
        json!({"track_id":gen_track,"locked":true}),
    );
    bad(&mut s, "plan_multicam_picture_range", req.clone(), "locked");
    op(
        &mut s,
        "set_track",
        json!({"track_id":gen_track,"locked":false}),
    );
    let q = op(&mut s, "plan_multicam_picture_range", req.clone());
    let mut apply = req.clone();
    apply["expected_plan_sha256"] = q["plan_sha256"].clone();
    let applied = op(&mut s, "apply_multicam_picture_range", apply);
    assert_eq!(applied["segments"], q["segments"]);
    assert_eq!(applied["fixed_audio_clip_id"], bed);
    let result = frames(&mut s);
    for (f, x) in result.iter().enumerate() {
        assert_eq!(
            x,
            if (3..9).contains(&f) {
                &new[f]
            } else {
                &before[f]
            },
            "record picture {f}"
        );
    }
    assert!(result[3] != before[3]);
    assert_eq!(audio(&s), sound);
    assert_eq!(
        serde_json::to_vec(s.project.find_clip(&bed).unwrap()).unwrap(),
        bed_bytes
    );
    assert_eq!(
        serde_json::to_vec(s.project.tracks.iter().find(|t| t.id == tracks[3]).unwrap()).unwrap(),
        external
    );
    let after = s.project.tracks.iter().find(|t| t.id == gen_track).unwrap();
    assert!(
        after.clips.iter().any(|c| std::sync::Arc::ptr_eq(c, &down)),
        "future switch keeps actual unaffected clip and ID"
    );
    op(&mut s, "undo", json!({}));
    assert_eq!(frames(&mut s), before);
    assert_eq!(audio(&s), sound);
    op(&mut s, "redo", json!({}));
    assert_eq!(frames(&mut s), result);
    assert_eq!(audio(&s), sound);
    let plan = op(&mut s, "plan_multicam_picture_range", req.clone());
    let h = s.undo.len();
    let mut apply = req.clone();
    apply["expected_plan_sha256"] = plan["plan_sha256"].clone();
    assert_eq!(
        op(&mut s, "apply_multicam_picture_range", apply)["applied"],
        false
    );
    assert_eq!(s.undo.len(), h);
    let saved = dir.0.join("reangle.kimo");
    op(&mut s, "save_project", json!({"path":saved}));
    let mut load = Session::new();
    op(&mut load, "load_project", json!({"path":saved}));
    assert_eq!(frames(&mut load), result);
    assert_eq!(audio(&load), sound);
    // The generated-track digest guards manual edits even if the next
    // requested re-angle would otherwise be a no-op.
    let target = load
        .project
        .tracks
        .iter()
        .find(|t| t.id == gen_track)
        .unwrap()
        .clips[0]
        .id
        .clone();
    op(
        &mut load,
        "set_property",
        json!({"clip_id":target,"property":"opacity","value":0.5}),
    );
    bad(&mut load, "plan_multicam_picture_range", req, "manually");
}
