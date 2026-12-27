//! Atomic split-mode mixed-track ripple extraction. Independent NTSC and
//! source PCM oracles; native images compared over complete surviving windows.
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
                "kimo-split-extract-{}-{}",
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
    assert!(e.contains(reason), "{n}: expected {reason:?}, got {e}");
    assert_eq!(serde_json::to_vec(&s.project).unwrap(), p);
    assert_eq!((s.undo.len(), s.redo.len(), s.project.next_id), h);
}
fn t(f: i64) -> f64 {
    f as f64 * 1001. / 30000.
}
fn sample(f: i64) -> i64 {
    (2 * f * 1001 * 48000 + 30000) / 60000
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
fn track(s: &mut Session, name: &str) -> String {
    id(s, "add_track", json!({"name":name}), "track_id")
}
fn picture(s: &mut Session, track: &str, asset: &str, lo: i64, hi: i64, src: i64) -> String {
    let c = id(
        s,
        "add_clip",
        json!({"track_id":track,"source_type":"media","asset_id":asset,"start":t(lo),"duration":t(hi-lo),"in_point":t(src)}),
        "clip_id",
    );
    op(s, "set_audio", json!({"clip_id":c,"mute":true}));
    c
}
fn mic(s: &mut Session, track: &str, asset: &str, a: i64, b: i64, src: i64) -> String {
    id(
        s,
        "add_audio_clip",
        json!({"track_id":track,"asset_id":asset,"start":a as f64/48000.,"duration":(b-a) as f64/48000.,"in_point":src as f64/48000.}),
        "clip_id",
    )
}
fn link(s: &mut Session, p: &str, m: &[&str]) -> String {
    id(
        s,
        "link_av_clips",
        json!({"picture_clip_id":p,"audio_clip_ids":m}),
        "group_id",
    )
}
fn import(s: &mut Session, paths: &[PathBuf], pin: bool) -> Vec<String> {
    let ids = paths
        .iter()
        .map(|p| id(s, "import_media", json!({"path":p}), "asset_id"))
        .collect::<Vec<_>>();
    if pin {
        op(s, "pin_original_media", json!({"asset_ids":ids}));
    }
    ids
}
fn plan(s: &mut Session, args: &Value) -> Value {
    let before = serde_json::to_vec(&s.project).unwrap();
    let h = (s.undo.len(), s.redo.len(), s.project.next_id);
    let p = op(s, "plan_linked_range_extract", args.clone());
    assert_eq!(serde_json::to_vec(&s.project).unwrap(), before);
    assert_eq!((s.undo.len(), s.redo.len(), s.project.next_id), h);
    p
}
fn blocked(s: &mut Session, args: &Value, reason: &str) {
    let p = plan(s, args);
    assert_eq!(p["admissible"], false, "{p}");
    assert!(p["blocker"].as_str().unwrap().contains(reason), "{p}");
    let mut q = args.clone();
    q["expected_plan_sha256"] = p["plan_sha256"].clone();
    bad(s, "apply_linked_range_extract", q, reason);
}
fn apply(s: &mut Session, args: &Value) -> Value {
    let p = plan(s, args);
    assert_eq!(p["admissible"], true, "{p}");
    let mut q = args.clone();
    q["expected_plan_sha256"] = p["plan_sha256"].clone();
    let n = s.undo.len();
    let out = op(s, "apply_linked_range_extract", q);
    assert_eq!(out["changes"], p["changes"]);
    assert_eq!(out["applied"], true);
    assert_eq!(s.undo.len(), n + 1);
    out
}
fn frames(s: &mut Session, count: i64) -> Vec<Vec<f32>> {
    (0..count)
        .map(|f| {
            render::prepare_range(&s.project, &mut s.cache, t(f), t(f)).unwrap();
            render::render_frame(&s.project, t(f), &s.cache).unwrap().d
        })
        .collect()
}
fn member(s: &mut Session, g: &str, tr: &str) -> Value {
    op(s, "inspect_av_links", json!({"group_id":g}))["groups"][0]["members"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["track_id"] == tr)
        .unwrap()
        .clone()
}
fn pcm(s: &Session, source: impl Fn(i64, i64) -> i32, after: bool) {
    let data = kimo_core::audio::mix_strict(&s.project).unwrap();
    let cut = sample(3);
    let shift = sample(8) - cut;
    assert_eq!(shift, 8008);
    for (i, v) in data.iter().enumerate() {
        let src = i as i64 / 2;
        let in_original = if after && src >= cut {
            src + shift
        } else {
            src
        };
        let expected = source(in_original, i as i64 % 2) as f32 / 32768.;
        assert_eq!(
            *v, expected,
            "PCM native index {i}, oracle source {in_original}, after {after}"
        );
    }
}
fn field_tick(v: &Value, field: &str) -> i64 {
    v[field].as_i64().unwrap()
}
#[test]
fn cut_through_group_and_ordinary_boundaries_preserves_exact_multichannel_windows() {
    let dir = Dir::new();
    let mut paths = vec![dir.0.join("cam-a.mov"), dir.0.join("cam-b.mov")];
    movie(&paths[0], 3);
    movie(&paths[1], 29);
    for (i, seed) in [1, 19, 39, 62, 7].into_iter().enumerate() {
        let p = dir.0.join(format!("mic-{i}.wav"));
        wav(&p, seed);
        paths.push(p);
    }
    let mut s = fresh();
    let v = track(&mut s, "picture");
    let a = track(&mut s, "mic A");
    let b = track(&mut s, "mic B");
    let fx = track(&mut s, "independent sound");
    let overlay = track(&mut s, "graphic");
    let locked = track(&mut s, "protected");
    let ids = import(&mut s, &paths, false);
    // The pre-existing sound-roll workflow needs only its four native
    // recorder pins. Leave the camera originals and standalone sound
    // unpinned until the split-extract refusal has been exercised.
    op(
        &mut s,
        "pin_original_media",
        json!({"asset_ids":&ids[2..6]}),
    );
    let mut groups = vec![];
    for (row, (lo, hi, src, ain, bin)) in [
        (1, 6, 2, 501, 1801),
        (6, 12, 11, 3001, 4001),
        (13, 18, 4, 5501, 6501),
    ]
    .into_iter()
    .enumerate()
    {
        let asset = if row == 1 { 1 } else { 0 };
        let (sa, sb) = if row == 1 { (4, 5) } else { (2, 3) };
        let c = picture(&mut s, &v, &ids[asset], lo, hi, src);
        let x = mic(&mut s, &a, &ids[sa], sample(lo), sample(hi), ain);
        let y = mic(&mut s, &b, &ids[sb], sample(lo), sample(hi), bin);
        let g = if row == 1 {
            link(&mut s, &c, &[&y, &x])
        } else {
            link(&mut s, &c, &[&x, &y])
        };
        groups.push(g);
    }
    // Carry the genuine +1 sample NTSC roll residue, then an explicit
    // speech J-cut inside the deletion. Neither exterior is retimed.
    op(
        &mut s,
        "edit_linked_av",
        json!({"group_id":groups[0],"right_group_id":groups[1],"kind":"roll","delta_frames":1}),
    );
    let mut q = json!({"left_group_id":groups[0],"right_group_id":groups[1],"delta_samples":-37});
    q["expected_plan_sha256"] =
        op(&mut s, "plan_linked_sound_roll", q.clone())["plan_sha256"].clone();
    op(&mut s, "apply_linked_sound_roll", q);
    let fstart = sample(1) + 13;
    let fend = sample(12) - 7;
    let standalone = mic(&mut s, &fx, &ids[6], fstart, fend, 2150);
    op(
        &mut s,
        "set_meta",
        json!({"target":"clip","id":standalone,"name":"foley"}),
    );
    let plate = id(
        &mut s,
        "add_clip",
        json!({"track_id":overlay,"source_type":"solid","start":t(2),"duration":t(9),"color":[0.12,0.2,0.3]}),
        "clip_id",
    );
    op(
        &mut s,
        "set_property",
        json!({"clip_id":plate,"property":"opacity","value":0.125}),
    );
    id(
        &mut s,
        "add_clip",
        json!({"track_id":locked,"source_type":"solid","start":t(22),"duration":t(1),"color":[0.4,0.3,0.7]}),
        "clip_id",
    );
    op(
        &mut s,
        "set_track",
        json!({"track_id":locked,"locked":true}),
    );
    let frozen =
        serde_json::to_vec(s.project.tracks.iter().find(|tr| tr.id == locked).unwrap()).unwrap();
    let marker = id(
        &mut s,
        "add_marker",
        json!({"time":t(15),"name":"Future"}),
        "marker_id",
    );
    let args = json!({"start_frame":3,"end_frame":8,"track_ids":[v,a,b,fx,overlay],"boundary_mode":"split","marker_mode":"ripple"});
    let mut old = args.clone();
    old.as_object_mut().unwrap().remove("boundary_mode");
    blocked(&mut s, &old, "range boundary");
    let mut explicit = old.clone();
    explicit["boundary_mode"] = json!("whole");
    assert_eq!(plan(&mut s, &old), plan(&mut s, &explicit));
    // Missing pins refuse without consuming any IDs or touching history.
    blocked(&mut s, &args, "pin");
    op(&mut s, "pin_original_media", json!({"asset_ids":ids}));
    let mut invalid = args.clone();
    invalid["end_frame"] = json!(7);
    blocked(&mut s, &invalid, "integral 48 kHz");
    invalid = args.clone();
    invalid["track_ids"] = json!([v, a, fx, overlay]);
    blocked(&mut s, &invalid, "scope");
    invalid = args.clone();
    invalid["start_frame"] = json!(2);
    invalid["end_frame"] = json!(7);
    blocked(&mut s, &invalid, "mismatched J/L");
    op(&mut s, "set_track", json!({"track_id":a,"locked":true}));
    blocked(&mut s, &args, "locked");
    op(&mut s, "set_track", json!({"track_id":a,"locked":false}));
    let p = plan(&mut s, &args);
    assert_eq!(p["admissible"], true, "{p}");
    let mut stale = args.clone();
    stale["expected_plan_sha256"] = p["plan_sha256"].clone();
    let tmp = id(
        &mut s,
        "add_marker",
        json!({"time":t(19),"name":"Stale"}),
        "marker_id",
    );
    bad(&mut s, "apply_linked_range_extract", stale, "stale");
    op(&mut s, "remove_marker", json!({"marker_id":tmp}));
    let p = plan(&mut s, &args);
    assert_eq!(p["admissible"], true, "{p}");
    let mut changed = args.clone();
    changed["expected_plan_sha256"] = p["plan_sha256"].clone();
    let raw = std::fs::read(&paths[6]).unwrap();
    let mut corrupted = raw.clone();
    let n = corrupted.len() - 1;
    corrupted[n] ^= 1;
    std::fs::write(&paths[6], corrupted).unwrap();
    bad(&mut s, "apply_linked_range_extract", changed, "identity");
    std::fs::write(&paths[6], raw).unwrap();
    let before = frames(&mut s, 23);
    let g2_before = member(&mut s, &groups[1], &a);
    let last_before = member(&mut s, &groups[2], &a);
    let g1_before = member(&mut s, &groups[0], &a);
    let before_project = serde_json::to_vec(&s.project).unwrap();
    let source = |i: i64, ch: i64| {
        let mut p = 0i32;
        let edge = 11175;
        if (sample(1)..edge).contains(&i) {
            p += i32::from(val(501 + i - sample(1), ch, 1))
                + i32::from(val(1801 + i - sample(1), ch, 19));
        } else if (edge..sample(12)).contains(&i) {
            p += i32::from(val(3001 + i - sample(6), ch, 39))
                + i32::from(val(4001 + i - sample(6), ch, 62));
        } else if (sample(13)..sample(18)).contains(&i) {
            p += i32::from(val(5501 + i - sample(13), ch, 1))
                + i32::from(val(6501 + i - sample(13), ch, 19));
        }
        if (fstart..fend).contains(&i) {
            p += i32::from(val(2150 + i - fstart, ch, 7));
        }
        p
    };
    pcm(&s, source, false);
    let out = apply(&mut s, &args);
    let report = &out["changes"];
    assert_eq!(out["removed_samples"], 8008);
    assert_eq!(report["created_clips"], 2); // ordinary graphic and ordinary sound right remainders
    assert_eq!(report["created_group_ids"], json!([]));
    assert_eq!(report["modified_group_ids"], json!([groups[0], groups[1]]));
    assert_eq!(report["moved_group_ids"], json!([groups[2]]));
    let g1 = member(&mut s, &groups[0], &a);
    let g2 = member(&mut s, &groups[1], &a);
    let last = member(&mut s, &groups[2], &a);
    assert_eq!(g1["clip_id"], g1_before["clip_id"]);
    assert_eq!(g1["start_tick"], g1_before["start_tick"]);
    assert_eq!(g1["source_in_tick"], g1_before["source_in_tick"]);
    assert_eq!(g1["end_sample"], sample(3));
    assert_eq!(g2["clip_id"], g2_before["clip_id"]);
    assert_eq!(g2["source_in_sample"], 3001 + sample(8) - sample(6));
    assert_eq!(g2["start_sample"], sample(3));
    assert_eq!(g2["end_sample"], sample(12) - 8008);
    assert_eq!(last["clip_id"], last_before["clip_id"]);
    assert_eq!(last["source_in_tick"], last_before["source_in_tick"]);
    assert_eq!(
        field_tick(&last, "start_sample"),
        field_tick(&last_before, "start_sample") - 8008
    );
    let ordinary = s.project.tracks.iter().find(|tr| tr.id == fx).unwrap();
    assert_eq!(ordinary.clips.len(), 2);
    assert_eq!(ordinary.clips[0].id, standalone);
    assert_eq!(ordinary.clips[0].name.as_deref(), Some("foley"));
    assert!(ordinary.clips[1].name.is_none());
    assert_eq!(
        serde_json::to_vec(s.project.tracks.iter().find(|tr| tr.id == locked).unwrap()).unwrap(),
        frozen
    );
    assert_eq!(
        s.project
            .markers
            .iter()
            .find(|m| m.id == marker)
            .unwrap()
            .time,
        t(10)
    );
    let after_frames = |s: &mut Session| {
        let after = frames(s, 23);
        for (f, image) in after.iter().enumerate() {
            let original = if f < 3 {
                f
            } else if f < 13 {
                f + 5
            } else if f < 22 {
                19
            } else {
                f
            };
            assert_eq!(image, &before[original], "native complete frame {f}");
        }
    };
    after_frames(&mut s);
    pcm(&s, source, true);
    op(&mut s, "undo", json!({}));
    assert_eq!(serde_json::to_vec(&s.project).unwrap(), before_project);
    pcm(&s, source, false);
    assert_eq!(frames(&mut s, 23), before);
    op(&mut s, "redo", json!({}));
    after_frames(&mut s);
    pcm(&s, source, true);
    let saved = dir.0.join("ripple.kimo");
    op(&mut s, "save_project", json!({"path":saved}));
    let mut reopened = Session::new();
    op(&mut reopened, "load_project", json!({"path":saved}));
    after_frames(&mut reopened);
    pcm(&reopened, source, true);
}

#[test]
fn both_exteriors_of_one_group_get_guarded_ids_and_exact_independent_sound_extents() {
    let dir = Dir::new();
    let paths = vec![dir.0.join("movie.mov"), dir.0.join("mic.wav")];
    movie(&paths[0], 4);
    wav(&paths[1], 17);
    let mut s = fresh();
    let v = track(&mut s, "picture");
    let a = track(&mut s, "recorder");
    let assets = import(&mut s, &paths, true);
    let p = picture(&mut s, &v, &assets[0], 1, 12, 2);
    let alo = sample(1) + 2;
    let ahi = sample(12) - 3;
    let m = mic(&mut s, &a, &assets[1], alo, ahi, 401);
    op(
        &mut s,
        "set_meta",
        json!({"target":"clip","id":m,"name":"recorder"}),
    );
    let g = link(&mut s, &p, &[&m]);
    let args = json!({"start_frame":3,"end_frame":8,"track_ids":[v,a],"marker_mode":"preserve","boundary_mode":"split"});
    // A counter collision and overflow must be refused before it can replace
    // the existing group (or overwrite an unrelated/historical clip).
    let n = s.project.next_id;
    s.project.next_id = g.trim_start_matches("avlink").parse().unwrap();
    blocked(&mut s, &args, "collision");
    s.project.next_id = u64::MAX;
    blocked(&mut s, &args, "overflow");
    s.project.next_id = n;
    let old = member(&mut s, &g, &a);
    let before = frames(&mut s, 12);
    let source = |i: i64, ch: i64| {
        if (alo..ahi).contains(&i) {
            i32::from(val(401 + i - alo, ch, 17))
        } else {
            0
        }
    };
    pcm(&s, source, false);
    let out = apply(&mut s, &args);
    let report = &out["changes"];
    assert_eq!(report["created_clips"], 2);
    assert_eq!(report["modified_group_ids"], json!([g]));
    let new = report["created_group_ids"][0].as_str().unwrap().to_owned();
    assert_ne!(new, g);
    let l = member(&mut s, &g, &a);
    let r = member(&mut s, &new, &a);
    assert_eq!(l["clip_id"], old["clip_id"]);
    assert_eq!(l["start_tick"], old["start_tick"]);
    assert_eq!(l["source_in_tick"], old["source_in_tick"]);
    assert_eq!(l["end_sample"], sample(3));
    assert_eq!(r["start_sample"], sample(3));
    assert_eq!(r["end_sample"], ahi - 8008);
    assert_eq!(r["source_in_sample"], 401 + sample(8) - alo);
    assert_ne!(r["clip_id"], old["clip_id"]);
    assert!(
        s.project
            .find_clip(r["clip_id"].as_str().unwrap())
            .unwrap()
            .name
            .is_none()
    );
    let got = frames(&mut s, 7);
    for f in 0..7 {
        assert_eq!(got[f], before[if f < 3 { f } else { f + 5 }]);
    }
    pcm(&s, source, true);
    op(&mut s, "undo", json!({}));
    assert_eq!(frames(&mut s, 12), before);
    pcm(&s, source, false);
    op(&mut s, "redo", json!({}));
    assert_eq!(frames(&mut s, 7), got);
    pcm(&s, source, true);
}

#[test]
fn native_equivalent_fractional_ticks_at_exact_boundaries_are_not_orphan_sound() {
    let dir = Dir::new();
    let paths = vec![dir.0.join("movie.mov"), dir.0.join("mic.wav")];
    movie(&paths[0], 2);
    wav(&paths[1], 11);
    let mut s = fresh();
    let v = track(&mut s, "picture");
    let a = track(&mut s, "recorder");
    let assets = import(&mut s, &paths, true);
    let mut groups = vec![];
    for (lo, hi, src, ip) in [(0, 1, 1, 111), (1, 6, 4, 222), (6, 10, 9, 333)] {
        let p = picture(&mut s, &v, &assets[0], lo, hi, src);
        let m = mic(&mut s, &a, &assets[1], sample(lo), sample(hi), ip);
        groups.push(link(&mut s, &p, &[&m]));
    }
    let before_left = member(&mut s, &groups[0], &a);
    let before_right = member(&mut s, &groups[2], &a);
    let left_picture = member(&mut s, &groups[0], &v);
    // frame 1 is 8008 ticks while its nearest sample is 8010 ticks;
    // literally comparing ticks would incorrectly leave an orphan at In.
    assert_eq!(
        field_tick(&before_left, "end_tick"),
        field_tick(&left_picture, "end_tick") + 2
    );
    assert_eq!(before_left["end_sample"], sample(1));
    let args = json!({"start_frame":1,"end_frame":6,"track_ids":[v,a],"marker_mode":"preserve","boundary_mode":"split"});
    let out = apply(&mut s, &args);
    assert_eq!(out["changes"]["created_clips"], 0);
    assert_eq!(out["changes"]["removed_group_ids"], json!([groups[1]]));
    assert_eq!(member(&mut s, &groups[0], &a), before_left);
    let new = member(&mut s, &groups[2], &a);
    assert_eq!(new["source_in_tick"], before_right["source_in_tick"]);
    assert_eq!(
        field_tick(&new, "start_tick"),
        field_tick(&before_right, "start_tick") - 5 * 8008
    );
    assert_eq!(new["start_sample"], sample(1));
    let pcm = kimo_core::audio::mix_strict(&s.project).unwrap();
    for (j, v) in pcm.iter().enumerate() {
        let i = j as i64 / 2;
        let ch = j as i64 % 2;
        let expected = if i < sample(1) {
            val(111 + i, ch, 11)
        } else if i < sample(5) {
            val(333 + i - sample(1), ch, 11)
        } else {
            0
        };
        assert_eq!(*v, expected as f32 / 32768.);
    }
}
