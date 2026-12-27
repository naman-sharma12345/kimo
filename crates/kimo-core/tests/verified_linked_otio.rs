//! Standard OTIO track ranges plus exact authoritative linked clock metadata.
//! Independent native PCM and picture comparisons; no foreign path guessing.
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
                "kimo-linked-otio-{}-{}",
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
    (1..12)
        .map(|f| {
            let t = t(f);
            render::prepare_range(&s.project, &mut s.cache, t, t).unwrap();
            render::render_frame(&s.project, t, &s.cache).unwrap().d
        })
        .collect()
}
fn sound(s: &Session) -> Vec<f32> {
    let p = kimo_core::audio::mix_strict(&s.project).unwrap();
    // Independent frame-roll residue +1 and sound-only roll -37 samples.
    let edge = (2 * (sample(6) * 30000 + 1001 * 48000) + 30000) / 60000 - 37;
    assert_eq!(edge, 11175);
    let lo = sample(1);
    let hi = sample(12);
    assert!(p.len() >= 2 * hi as usize);
    for i in 0..p.len() / 2 {
        let i = i as i64;
        for ch in 0..2 {
            let expected = if !(lo..hi).contains(&i) {
                0i32
            } else if i < edge {
                i32::from(val(501 + i - lo, ch, 1)) + i32::from(val(1801 + i - lo, ch, 19))
            } else {
                i32::from(val(3001 + i - sample(6), ch, 39))
                    + i32::from(val(4001 + i - sample(6), ch, 62))
            };
            assert_eq!(
                p[(2 * i + ch) as usize],
                expected as f32 / 32768.,
                "sample {i}/{ch}"
            );
        }
    }
    p
}
fn bind(s: &mut Session, paths: &[PathBuf]) -> (Vec<String>, Value) {
    let ids = paths
        .iter()
        .map(|p| id(s, "import_media", json!({"path":p}), "asset_id"))
        .collect::<Vec<_>>();
    op(s, "pin_original_media", json!({"asset_ids":ids}));
    let mut b = json!({});
    for (i, id) in ids.iter().enumerate() {
        // Locators deliberately do not point to an accessible local source.
        b[format!("studio://offline/asset{i}")] =
            json!({"asset_id":id,"sha256":s.project.editorial.pinned_media[id].sha256});
    }
    (ids, b)
}
fn inspect(s: &mut Session, id: &str) -> Value {
    op(s, "inspect_av_links", json!({"group_id":id}))["groups"][0].clone()
}
#[test]
fn standard_linked_otio_relocates_exact_fractional_ntsc_and_independent_microphones() {
    let dir = Dir::new();
    let mut paths = vec![dir.0.join("cam-a.mov"), dir.0.join("cam-b.mov")];
    movie(&paths[0], 3);
    movie(&paths[1], 29);
    for (i, seed) in [1, 19, 39, 62].into_iter().enumerate() {
        let p = dir.0.join(format!("mic-{i}.wav"));
        wav(&p, seed);
        paths.push(p);
    }
    let mut s = fresh();
    let v = id(&mut s, "add_track", json!({"name":"camera"}), "track_id");
    let a = id(&mut s, "add_track", json!({"name":"dialogueA"}), "track_id");
    let b = id(&mut s, "add_track", json!({"name":"dialogueB"}), "track_id");
    let (ids, bindings) = bind(&mut s, &paths);
    let mut groups = vec![];
    let mut mic_ids = vec![];
    for (row, (lo, hi, src, ain, bin)) in [(1, 6, 2, 501, 1801), (6, 12, 11, 3001, 4001)]
        .into_iter()
        .enumerate()
    {
        let pic = id(
            &mut s,
            "add_clip",
            json!({"track_id":v,"source_type":"media","asset_id":ids[row],"start":t(lo),"duration":t(hi-lo),"in_point":t(src)}),
            "clip_id",
        );
        op(&mut s, "set_audio", json!({"clip_id":pic,"mute":true}));
        op(
            &mut s,
            "set_meta",
            json!({"target":"clip","id":pic,"name":format!("sourceShot{row}")}),
        );
        let mut m = vec![];
        for (j, (tr, src)) in [(&a, ain), (&b, bin)].into_iter().enumerate() {
            m.push(id(&mut s,"add_audio_clip",json!({"track_id":tr,"asset_id":ids[2+2*row+j],"start":sample(lo)as f64/48000.,"duration":(sample(hi)-sample(lo))as f64/48000.,"in_point":src as f64/48000.}),"clip_id"));
        }
        mic_ids.push(m.clone());
        if row == 1 {
            m.reverse();
        }
        groups.push(id(
            &mut s,
            "link_av_clips",
            json!({"picture_clip_id":pic,"audio_clip_ids":m}),
            "group_id",
        ));
    }
    op(
        &mut s,
        "edit_linked_av",
        json!({"group_id":groups[0],"right_group_id":groups[1],"kind":"roll","delta_frames":1}),
    );
    let mut req = json!({"left_group_id":groups[0],"right_group_id":groups[1],"delta_samples":-37});
    req["expected_plan_sha256"] =
        op(&mut s, "plan_linked_sound_roll", req.clone())["plan_sha256"].clone();
    op(&mut s, "apply_linked_sound_roll", req);
    let original_picture = frames(&mut s);
    let original_audio = sound(&s);
    let old = groups
        .iter()
        .map(|g| inspect(&mut s, g))
        .collect::<Vec<_>>();
    let export = json!({"bindings":bindings,"group_ids":groups});
    op(
        &mut s,
        "set_audio",
        json!({"clip_id":mic_ids[0][0],"volume":0.5}),
    );
    bad(
        &mut s,
        "export_verified_linked_otio",
        export.clone(),
        "neutral",
    );
    op(&mut s, "undo", json!({}));
    let out = op(&mut s, "export_verified_linked_otio", export);
    let doc: Value = serde_json::from_str(out["content"].as_str().unwrap()).unwrap();
    let tracks = &doc["tracks"]["children"];
    assert_eq!(tracks[0]["kind"], "Video");
    assert_eq!(tracks[1]["kind"], "Audio");
    assert_eq!(tracks[2]["kind"], "Audio");
    assert_eq!(
        tracks[0]["children"][1]["source_range"]["duration"]["rate"],
        30000. / 1001.
    );
    let aclip = &tracks[1]["children"][1];
    assert_eq!(aclip["source_range"]["start_time"]["rate"], 48000.);
    assert_eq!(
        aclip["source_range"]["duration"]["value"],
        11175 - sample(1)
    );
    // Byte-identical originals moved to a new folder/name, while the
    // original OTIO opaque locators intentionally remain unusable.
    let dst_dir = dir.0.join("another disk");
    std::fs::create_dir(&dst_dir).unwrap();
    let copies = paths
        .iter()
        .enumerate()
        .map(|(i, p)| {
            let q = dst_dir.join(format!(
                "relocated-{i}.{}",
                p.extension().unwrap().to_str().unwrap()
            ));
            std::fs::copy(p, &q).unwrap();
            q
        })
        .collect::<Vec<_>>();
    let mut dst = fresh();
    op(&mut dst, "add_track", json!({"name":"camera"}));
    let (_mapped, local) = bind(&mut dst, &copies);
    let text = serde_json::to_string_pretty(&doc).unwrap();
    let args = json!({"content":text,"bindings":local});
    for(pointer,value,reason)in [
        ("/tracks/children/1/children/0/source_range/duration/value",json!(sample(1)+1),"disagree"),
        ("/tracks/children/1/children/1/source_range/start_time/value",json!(502),"disagree"),
        ("/tracks/children/1/children/1/metadata",json!({}),"authoritative ticks"),
        ("/tracks/children/2/kind",json!("Video"),"Audio"),
        ("/tracks/children/0/children/1/media_references/DEFAULT_MEDIA/metadata/kimo_original_v1/sha256",json!("changed"),"pin"),
    ]{
        let mut changed=doc.clone();*changed.pointer_mut(pointer).unwrap_or_else(|| panic!("fixture pointer missing: {pointer}"))=value;
        bad(&mut dst,"plan_verified_linked_otio",json!({"content":changed.to_string(),"bindings":local}),reason);
    }
    // The minimal standard native export omits empty optional effects; add an
    // unsupported effect as a foreign document can, rather than assuming the
    // key is already present in the pristine native JSON.
    let mut changed = doc.clone();
    changed["tracks"]["children"][1]["children"][1]["effects"] =
        json!([{"name":"unsupported"}]);
    bad(
        &mut dst,
        "plan_verified_linked_otio",
        json!({"content":changed.to_string(),"bindings":local}),
        "effects",
    );
    let duplicate = doc.to_string().replacen(
        "\"OTIO_SCHEMA\":\"Timeline.1\"",
        "\"OTIO_SCHEMA\":\"Timeline.1\",\"OTIO_SCHEMA\":\"Timeline.1\"",
        1,
    );
    bad(
        &mut dst,
        "plan_verified_linked_otio",
        json!({"content":duplicate,"bindings":local}),
        "duplicate",
    );
    let old_dst = serde_json::to_vec(&dst.project).unwrap();
    let count = dst.undo.len();
    let preview = op(&mut dst, "plan_verified_linked_otio", args.clone());
    assert_eq!(serde_json::to_vec(&dst.project).unwrap(), old_dst);
    assert_eq!(dst.undo.len(), count);
    let mut apply = args.clone();
    apply["expected_plan_sha256"] = preview["plan_sha256"].clone();
    let mut stale = apply.clone();
    stale["content"] = json!(format!("{text}\n"));
    bad(&mut dst, "import_verified_linked_otio", stale, "stale");
    let bytes = std::fs::read(&copies[5]).unwrap();
    let mut changed = bytes.clone();
    let last = changed.len() - 1;
    changed[last] ^= 1;
    std::fs::write(&copies[5], changed).unwrap();
    bad(
        &mut dst,
        "import_verified_linked_otio",
        apply.clone(),
        "identity",
    );
    std::fs::write(&copies[5], bytes).unwrap();
    let done = op(&mut dst, "import_verified_linked_otio", apply);
    assert_eq!(done["group_ids"], preview["group_ids"]);
    assert_eq!(done["tracks"], preview["tracks"]);
    assert_eq!(dst.undo.len(), count + 1);
    let native_ids = done["group_ids"].as_array().unwrap();
    let destination_tracks = done["tracks"].as_array().unwrap();
    for (i, g) in native_ids.iter().enumerate() {
        let restored = inspect(&mut dst, g.as_str().unwrap());
        for (j, old_track) in [&v, &a, &b].into_iter().enumerate() {
            let old_m = old[i]["members"]
                .as_array()
                .unwrap()
                .iter()
                .find(|m| m["track_id"].as_str() == Some(old_track.as_str()))
                .unwrap();
            let new_m = restored["members"]
                .as_array()
                .unwrap()
                .iter()
                .find(|m| m["track_id"] == destination_tracks[j]["track_id"])
                .unwrap();
            for f in [
                "picture",
                "start_tick",
                "end_tick",
                "source_in_tick",
                "start_sample",
                "end_sample",
                "source_in_sample",
            ] {
                assert_eq!(old_m[f], new_m[f], "{i}/{j}/{f}");
            }
        }
    }
    assert!(dst
        .project
        .tracks
        .iter()
        .skip(1)
        .all(|t| t.name.is_empty() && t.clips.iter().all(|c| c.name.is_none())));
    assert_eq!(frames(&mut dst), original_picture);
    assert_eq!(sound(&dst), original_audio);
    op(&mut dst, "undo", json!({}));
    assert!(
        dst.project.editorial.av_links.is_empty()
            && dst.project.tracks.iter().all(|t| t.clips.is_empty())
    );
    op(&mut dst, "redo", json!({}));
    assert_eq!(frames(&mut dst), original_picture);
    assert_eq!(sound(&dst), original_audio);
    let saved = dst_dir.join("linked-result.kimo");
    op(&mut dst, "save_project", json!({"path":saved}));
    let mut loaded = Session::new();
    op(&mut loaded, "load_project", json!({"path":saved}));
    assert_eq!(frames(&mut loaded), original_picture);
    assert_eq!(sound(&loaded), original_audio);
}
