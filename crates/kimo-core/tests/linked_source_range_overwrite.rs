//! A three-shot dual-microphone native overwrite with independently computed
//! NTSC fractional frame residues, retained original source offsets and full
//! picture/audio comparisons. All PCM is original technical sample data.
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
                "kimo-linked-source-range-{}-{}",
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
fn sample(f: i64) -> i64 {
    (2 * f * 1001 * 48000 + 30000) / 60000
}
fn shifted(boundary: i64, d: i64) -> i64 {
    // Old microphone began on its own nearest sample lattice, then
    // displacement of a whole rational picture frame was applied to it.
    (2 * (sample(boundary) * 30000 + d * 1001 * 48000) + 30000) / 60000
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
    (1..15)
        .map(|f| {
            let t = t(f);
            render::prepare_range(&s.project, &mut s.cache, t, t).unwrap();
            render::render_frame(&s.project, t, &s.cache).unwrap().d
        })
        .collect()
}
const ORIGINS: [[i64; 2]; 4] = [[501, 901], [3500, 4500], [8000, 9000], [13000, 14000]];
const SEEDS: [[i64; 2]; 5] = [[1, 19], [39, 62], [73, 81], [101, 121], [137, 151]];
fn sound(s: &Session, patched: bool) -> Vec<f32> {
    let p = kimo_core::audio::mix_strict(&s.project).unwrap();
    let (lo, hi) = (sample(1), sample(15));
    let (before, after) = (shifted(6, 1), shifted(9, -1));
    assert_eq!(before, sample(7) + 1);
    assert_eq!(after, sample(8) - 1);
    assert!(p.len() >= 2 * hi as usize);
    for i in 0..p.len() / 2 {
        let i = i as i64;
        for ch in 0..2 {
            let expected = if !(lo..hi).contains(&i) {
                0i32
            } else if patched && (sample(3)..sample(11)).contains(&i) {
                i32::from(val(777 + i - sample(3), ch, SEEDS[3][0]))
                    + i32::from(val(977 + i - sample(3), ch, SEEDS[3][1]))
            } else {
                let row = if i < before {
                    0
                } else if i < after {
                    1
                } else if i < sample(13) {
                    2
                } else {
                    3
                };
                let rec = [1, 6, 9, 13][row];
                let j = i - sample(rec);
                let seed_row = if row == 3 { 4 } else { row };
                i32::from(val(ORIGINS[row][0] + j, ch, SEEDS[seed_row][0]))
                    + i32::from(val(ORIGINS[row][1] + j, ch, SEEDS[seed_row][1]))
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
#[test]
fn three_inherited_exact_clock_groups_overwrite_two_old_cuts_and_keep_exterior_identities() {
    let dir = Dir::new();
    let old_movie = dir.0.join("old.mov");
    let new_movie = dir.0.join("replacement.mov");
    movie(&old_movie, 3);
    movie(&new_movie, 29);
    let mut paths = vec![];
    for row in 0..5 {
        for mic in 0..2 {
            let p = dir.0.join(format!("mic-{row}-{mic}.wav"));
            wav(&p, SEEDS[row][mic]);
            paths.push(p);
        }
    }
    let mut s = fresh();
    let vt = id(&mut s, "add_track", json!({}), "track_id");
    let a = id(&mut s, "add_track", json!({}), "track_id");
    let b = id(&mut s, "add_track", json!({}), "track_id");
    let unrelated = id(&mut s, "add_track", json!({}), "track_id");
    op(
        &mut s,
        "add_clip",
        json!({"track_id":unrelated,"source_type":"solid","color":[0.1,0.2,0.3],"start":0.,"duration":t(1)}),
    );
    op(
        &mut s,
        "set_track",
        json!({"track_id":unrelated,"locked":true}),
    );
    let old = id(
        &mut s,
        "import_media",
        json!({"path":old_movie}),
        "asset_id",
    );
    let new = id(
        &mut s,
        "import_media",
        json!({"path":new_movie}),
        "asset_id",
    );
    let assets = paths
        .iter()
        .map(|p| id(&mut s, "import_media", json!({"path":p}), "asset_id"))
        .collect::<Vec<_>>();
    let mut groups = vec![];
    let mut pictures = vec![];
    let mut audio_ids = vec![];
    for (i, (lo, hi, src)) in [(1, 6, 2), (6, 9, 10), (9, 13, 18), (13, 15, 23)]
        .into_iter()
        .enumerate()
    {
        let pic = id(
            &mut s,
            "add_clip",
            json!({"track_id":vt,"source_type":"media","asset_id":old,"start":t(lo),"duration":t(hi-lo),"in_point":t(src)}),
            "clip_id",
        );
        op(&mut s, "set_audio", json!({"clip_id":pic,"mute":true}));
        op(
            &mut s,
            "set_meta",
            json!({"target":"clip","id":pic,"name":format!("incumbent{i}")}),
        );
        let mut m = vec![];
        let asset_row = if i == 3 { 4 } else { i };
        for (j, tr) in [&a, &b].into_iter().enumerate() {
            m.push(id(&mut s,"add_audio_clip",json!({"track_id":tr,"asset_id":assets[2*asset_row+j],"start":sample(lo)as f64/48000.,"duration":(sample(hi)-sample(lo))as f64/48000.,"in_point":ORIGINS[i][j]as f64/48000.}),"clip_id"));
        }
        audio_ids.push(m.clone());
        if i == 1 {
            m.reverse();
        }
        groups.push(id(
            &mut s,
            "link_av_clips",
            json!({"picture_clip_id":pic,"audio_clip_ids":m}),
            "group_id",
        ));
        pictures.push(pic);
    }
    // Preserve the real per-microphone clock residual after two ordinary
    // frame rolls: first cut +1 sample, last cut -1 sample vs picture edges.
    op(
        &mut s,
        "edit_linked_av",
        json!({"group_id":groups[0],"right_group_id":groups[1],"kind":"roll","delta_frames":1}),
    );
    op(
        &mut s,
        "edit_linked_av",
        json!({"group_id":groups[1],"right_group_id":groups[2],"kind":"roll","delta_frames":-1}),
    );
    let mut req = json!({"group_ids":groups[..3],"template_group_id":groups[1],"record_in_frame":3,"record_out_frame":11,"picture":{"asset_id":new,"source_in_frame":10},"sound_by_track":{}});
    req["sound_by_track"][&a] = json!({"asset_id":assets[6],"source_in_sample":777});
    req["sound_by_track"][&b] = json!({"asset_id":assets[7],"source_in_sample":977});
    let mut missing = req.clone();
    missing["group_ids"] = json!([groups[0], groups[2]]);
    missing["template_group_id"] = json!(groups[0]);
    bad(
        &mut s,
        "plan_linked_source_range_overwrite",
        missing,
        "contiguous",
    );
    let mut partial = req.clone();
    partial["sound_by_track"]
        .as_object_mut()
        .unwrap()
        .remove(&b);
    bad(
        &mut s,
        "plan_linked_source_range_overwrite",
        partial,
        "assignment",
    );
    bad(
        &mut s,
        "plan_linked_source_range_overwrite",
        req.clone(),
        "pin",
    );
    let mut all = vec![old, new.clone()];
    all.extend(assets.iter().cloned());
    op(&mut s, "pin_original_media", json!({"asset_ids":all}));
    let original_unrelated =
        serde_json::to_vec(s.project.tracks.iter().find(|t| t.id == unrelated).unwrap()).unwrap();
    let future = s.project.editorial.av_links[&groups[3]].clone();
    let future_ids = [
        pictures[3].clone(),
        audio_ids[3][0].clone(),
        audio_ids[3][1].clone(),
    ];
    let future_clips = future_ids
        .iter()
        .map(|id| serde_json::to_vec(s.project.find_clip(id).unwrap()).unwrap())
        .collect::<Vec<_>>();
    let before = frames(&mut s);
    let old_sound = sound(&s, false);
    let mut reference = fresh();
    let rtrack = id(&mut reference, "add_track", json!({}), "track_id");
    let rasset = id(
        &mut reference,
        "import_media",
        json!({"path":new_movie}),
        "asset_id",
    );
    op(
        &mut reference,
        "add_clip",
        json!({"track_id":rtrack,"source_type":"media","asset_id":rasset,"start":t(1),"duration":t(14),"in_point":t(8)}),
    );
    let expected = frames(&mut reference);
    let normal = s.project.next_id;
    s.project.next_id = groups[1].strip_prefix("avlink").unwrap().parse().unwrap();
    bad(
        &mut s,
        "plan_linked_source_range_overwrite",
        req.clone(),
        "ID collision",
    );
    s.project.next_id = normal;
    let old_project = serde_json::to_vec(&s.project).unwrap();
    let n = s.undo.len();
    let preview = op(&mut s, "plan_linked_source_range_overwrite", req.clone());
    assert_eq!(serde_json::to_vec(&s.project).unwrap(), old_project);
    assert_eq!(s.undo.len(), n);
    assert_eq!(preview["removed_group_ids"], json!([groups[1]]));
    assert_eq!(
        preview["retained_exterior_groups"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    let mut apply = req.clone();
    apply["expected_plan_sha256"] = preview["plan_sha256"].clone();
    let mut stale = apply.clone();
    stale["sound_by_track"][&a]["source_in_sample"] = json!(778);
    bad(
        &mut s,
        "apply_linked_source_range_overwrite",
        stale,
        "stale",
    );
    let old_bytes = std::fs::read(&paths[7]).unwrap();
    let mut changed = old_bytes.clone();
    let end = changed.len() - 1;
    changed[end] ^= 1;
    std::fs::write(&paths[7], changed).unwrap();
    bad(
        &mut s,
        "apply_linked_source_range_overwrite",
        apply.clone(),
        "identity",
    );
    std::fs::write(&paths[7], old_bytes).unwrap();
    let done = op(&mut s, "apply_linked_source_range_overwrite", apply);
    assert_eq!(
        done["replacement_group_id"],
        preview["replacement_group_id"]
    );
    assert_eq!(
        done["retained_exterior_groups"],
        preview["retained_exterior_groups"]
    );
    assert_eq!(s.undo.len(), n + 1);
    assert_eq!(s.project.editorial.av_links.len(), 4);
    assert_eq!(
        serde_json::to_vec(&s.project.editorial.av_links[&groups[3]]).unwrap(),
        serde_json::to_vec(&future).unwrap()
    );
    for (id, bytes) in future_ids.iter().zip(&future_clips) {
        assert_eq!(
            serde_json::to_vec(s.project.find_clip(id).unwrap()).unwrap(),
            *bytes
        );
    }
    assert!(
        s.project.editorial.av_links.contains_key(&groups[0])
            && s.project.editorial.av_links.contains_key(&groups[2])
            && !s.project.editorial.av_links.contains_key(&groups[1])
    );
    assert_eq!(
        s.project.find_clip(&pictures[0]).unwrap().name.as_deref(),
        Some("incumbent0")
    );
    assert_eq!(
        s.project.find_clip(&pictures[2]).unwrap().name.as_deref(),
        Some("incumbent2")
    );
    assert!(s.project.find_clip(&pictures[1]).is_none());
    for j in 0..2 {
        assert!(s.project.find_clip(&audio_ids[0][j]).is_some());
        assert!(s.project.find_clip(&audio_ids[2][j]).is_some());
        assert!(s.project.find_clip(&audio_ids[1][j]).is_none());
    }
    let right = op(&mut s, "inspect_av_links", json!({"group_id":groups[2]}));
    for (j, tr) in [&a, &b].into_iter().enumerate() {
        let m = right["groups"][0]["members"]
            .as_array()
            .unwrap()
            .iter()
            .find(|m| m["track_id"].as_str() == Some(tr.as_str()))
            .unwrap();
        assert_eq!(m["start_sample"], sample(11));
        assert_eq!(
            m["source_in_sample"],
            ORIGINS[2][j] + sample(11) - sample(9)
        );
    }
    let result = frames(&mut s);
    for (i, got) in result.iter().enumerate() {
        let f = i + 1;
        assert_eq!(
            got,
            if (3..11).contains(&f) {
                &expected[i]
            } else {
                &before[i]
            },
            "record frame {f}"
        );
    }
    let now_sound = sound(&s, true);
    assert_ne!(now_sound, old_sound);
    assert_eq!(
        serde_json::to_vec(s.project.tracks.iter().find(|t| t.id == unrelated).unwrap()).unwrap(),
        original_unrelated
    );
    op(&mut s, "undo", json!({}));
    assert_eq!(frames(&mut s), before);
    assert_eq!(sound(&s, false), old_sound);
    op(&mut s, "redo", json!({}));
    assert_eq!(frames(&mut s), result);
    assert_eq!(sound(&s, true), now_sound);
    let saved = dir.0.join("result.kimo");
    op(&mut s, "save_project", json!({"path":saved}));
    let mut loaded = Session::new();
    op(&mut loaded, "load_project", json!({"path":saved}));
    assert_eq!(frames(&mut loaded), result);
    assert_eq!(sound(&loaded, true), now_sound);
    // Select the new contiguous full group order, then lock a participating
    // microphone. Refusal must not edit any of the other members.
    req["group_ids"] = json!([groups[0], done["replacement_group_id"], groups[2]]);
    req["template_group_id"] = done["replacement_group_id"].clone();
    req["record_in_frame"] = json!(2);
    req["record_out_frame"] = json!(12);
    op(
        &mut loaded,
        "set_track",
        json!({"track_id":b,"locked":true}),
    );
    bad(
        &mut loaded,
        "plan_linked_source_range_overwrite",
        req,
        "locked",
    );
}
