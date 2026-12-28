//! Actual file branches with independent dual-system timing edits, a
//! structural cross-shot overwrite, multicamera switch and two authored
//! overlapping graphics. Exact source-picture and PCM oracle through merge.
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
                "kimo-editorial-revision-{}-{}",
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
fn pic(s: &mut Session, tr: &str, asset: &str, a: i64, b: i64, ip: i64) -> String {
    let c = id(
        s,
        "add_clip",
        json!({"track_id":tr,"source_type":"media","asset_id":asset,"start":t(a),"duration":t(b-a),"in_point":t(ip)}),
        "clip_id",
    );
    op(s, "set_audio", json!({"clip_id":c,"mute":true}));
    c
}
fn mic(s: &mut Session, tr: &str, asset: &str, a: i64, b: i64, ip: i64) -> String {
    id(
        s,
        "add_audio_clip",
        json!({"track_id":tr,"asset_id":asset,"start":sample(a)as f64/48000.,"duration":(sample(b)-sample(a))as f64/48000.,"in_point":ip as f64/48000.}),
        "clip_id",
    )
}
fn solid(s: &mut Session, tr: &str, a: i64, b: i64, color: Value, opacity: f64) -> String {
    let c = id(
        s,
        "add_clip",
        json!({"track_id":tr,"source_type":"solid","start":t(a),"duration":t(b-a),"color":color}),
        "clip_id",
    );
    op(
        s,
        "set_property",
        json!({"clip_id":c,"property":"opacity","value":opacity}),
    );
    c
}
fn branch(path: &Path) -> Session {
    let mut s = Session::new();
    op(&mut s, "load_project", json!({"path":path}));
    s
}
fn file(p: &Path) -> String {
    format!("file:{}", p.display())
}
fn merge_args(base: &Path, theirs: &Path) -> Value {
    json!({"base":file(base),"theirs":file(theirs),"merge_profile":"verified_editorial","on_conflict":"fail","dry_run":true})
}
fn plan(s: &mut Session, a: &Value) -> Value {
    let p = serde_json::to_vec(&s.project).unwrap();
    let h = (s.undo.len(), s.redo.len(), s.project.next_id);
    let v = op(s, "project_merge", a.clone());
    assert_eq!(serde_json::to_vec(&s.project).unwrap(), p);
    assert_eq!((s.undo.len(), s.redo.len(), s.project.next_id), h);
    v
}
fn apply_args(a: &Value, p: &Value) -> Value {
    let mut q = a.clone();
    q["dry_run"] = json!(false);
    q["expected_plan_sha256"] = p["plan_sha256"].clone();
    q
}
fn blocked(s: &mut Session, a: &Value, reason: &str) {
    let p = plan(s, a);
    assert_eq!(p["admissible"], false, "{p}");
    assert!(p["blocker"].as_str().unwrap().contains(reason), "{p}");
    bad(s, "project_merge", apply_args(a, &p), reason);
}
fn frames(s: &mut Session) -> Vec<Vec<f32>> {
    render::prepare_range(&s.project, &mut s.cache, 0., t(34)).unwrap();
    (0..35)
        .map(|f| render::render_frame(&s.project, t(f), &s.cache).unwrap().d)
        .collect()
}
fn same(a: &[Vec<f32>], b: &[Vec<f32>]) {
    assert_eq!(a.len(), b.len());
    for (f, (x, y)) in a.iter().zip(b).enumerate() {
        if let Some(i) = x
            .iter()
            .zip(y)
            .position(|(a, b)| a.to_bits() != b.to_bits())
        {
            panic!("frame {f} channel word {i}: {} != {}", x[i], y[i]);
        }
    }
}
fn pcm(s: &Session, merged: bool) {
    let data = kimo_core::audio::mix_strict(&s.project).unwrap();
    assert_eq!(data.len(), 2 * sample(35) as usize);
    let cut = 11175;
    // (record in/out, original PCM in, independently authored source seed)
    let mut spans = vec![
        (sample(1), cut, 501, 1),
        (sample(1), cut, 1801, 19),
        (cut, sample(10), 3001 + cut - sample(6), 39),
        (cut, sample(10), 4001 + cut - sample(6), 62),
        (sample(25), sample(35), 321, 7),
        (sample(25), sample(35), 777, 13),
    ];
    if merged {
        spans.extend([
            (sample(10), sample(12), 5501, 1),
            (sample(10), sample(12), 6501, 19),
            (sample(12), sample(19), 777, 73),
            (sample(12), sample(19), 977, 81),
            (sample(19), sample(22), 7501 + sample(19) - sample(16), 39),
            (sample(19), sample(22), 8501 + sample(19) - sample(16), 62),
        ]);
    } else {
        spans.extend([
            (sample(10), sample(16), 5501, 1),
            (sample(10), sample(16), 6501, 19),
            (sample(16), sample(22), 7501, 39),
            (sample(16), sample(22), 8501, 62),
        ]);
    }
    for (n, v) in data.iter().enumerate() {
        let i = n as i64 / 2;
        let ch = n as i64 % 2;
        let code = spans
            .iter()
            .filter(|(a, b, _, _)| (*a..*b).contains(&i))
            .map(|(a, _, ip, seed)| i32::from(val(ip + i - a, ch, *seed)))
            .sum::<i32>();
        assert_eq!(
            v.to_bits(),
            (code as f32 / 32768.).to_bits(),
            "native master sample {i}/{ch}"
        );
    }
}
fn independent(paths: &[PathBuf], merged: bool) -> Session {
    let mut s = fresh();
    let cams = paths[..2]
        .iter()
        .map(|p| id(&mut s, "import_media", json!({"path":p}), "asset_id"))
        .collect::<Vec<_>>();
    let v = track(&mut s, "flat independent");
    let overlay = track(&mut s, "stacking oracle");
    let protected = track(&mut s, "fixed record");
    let mut shots = vec![(0, 1, 7, 2), (1, 7, 10, 12)];
    if merged {
        shots.extend([
            (0, 10, 12, 4),
            (1, 12, 19, 11),
            (1, 19, 22, 11),
            (0, 25, 27, 2),
            (1, 27, 35, 12),
        ]);
    } else {
        shots.extend([
            (0, 10, 16, 4),
            (1, 16, 22, 8),
            (0, 25, 30, 2),
            (1, 30, 35, 15),
        ]);
    }
    for (i, a, b, ip) in shots {
        pic(&mut s, &v, &cams[i], a, b, ip);
    }
    // Deliberately unsorted overlapping authored paint order.
    solid(
        &mut s,
        &overlay,
        4,
        7,
        json!([0.3, 0.1, 0.2]),
        if merged { 0.45 } else { 0.2 },
    );
    solid(&mut s, &overlay, 2, 6, json!([0.1, 0.45, 0.12]), 0.3);
    solid(&mut s, &protected, 0, 1, json!([0.2, 0.3, 0.4]), 1.);
    s
}

#[test]
fn merge_file_branches_keeps_atomic_groups_generated_multicam_and_authored_paint_order() {
    let dir = Dir::new();
    let mut paths = vec![dir.0.join("a.mov"), dir.0.join("b.mov")];
    movie(&paths[0], 3);
    movie(&paths[1], 29);
    for (i, seed) in [1, 19, 39, 62, 73, 81, 7, 13].into_iter().enumerate() {
        let p = dir.0.join(format!("recorder-{i}.wav"));
        wav(&p, seed);
        paths.push(p);
    }
    let mut s = fresh();
    let assets = paths
        .iter()
        .map(|p| id(&mut s, "import_media", json!({"path":p}), "asset_id"))
        .collect::<Vec<_>>();
    op(&mut s, "pin_original_media", json!({"asset_ids":assets}));
    let v = track(&mut s, "Picture");
    let a = track(&mut s, "Boom");
    let b = track(&mut s, "Lav");
    let overlay = track(&mut s, "Authored overlay stack");
    let protected = track(&mut s, "Protected track");
    let late = solid(&mut s, &overlay, 4, 7, json!([0.3, 0.1, 0.2]), 0.2);
    let early = solid(&mut s, &overlay, 2, 6, json!([0.1, 0.45, 0.12]), 0.2);
    let fixed = solid(&mut s, &protected, 0, 1, json!([0.2, 0.3, 0.4]), 1.);
    op(
        &mut s,
        "set_track",
        json!({"track_id":protected,"locked":true}),
    );
    let mut groups = vec![];
    for (i, (cam, row, lo, hi, ip, x, y)) in [
        (0, 2, 1, 6, 2, 501, 1801),
        (1, 4, 6, 10, 11, 3001, 4001),
        (0, 2, 10, 16, 4, 5501, 6501),
        (1, 4, 16, 22, 8, 7501, 8501),
    ]
    .into_iter()
    .enumerate()
    {
        let p = pic(&mut s, &v, &assets[cam], lo, hi, ip);
        let x = mic(&mut s, &a, &assets[row], lo, hi, x);
        let y = mic(&mut s, &b, &assets[row + 1], lo, hi, y);
        let ids = if i == 1 { vec![y, x] } else { vec![x, y] };
        groups.push(id(
            &mut s,
            "link_av_clips",
            json!({"picture_clip_id":p,"audio_clip_ids":ids}),
            "group_id",
        ));
    }
    let m0 = track(&mut s, "angle A originals");
    let m1 = track(&mut s, "angle B originals");
    let m2 = track(&mut s, "recorder original");
    let independent_mic = track(&mut s, "external independent mic");
    let p0 = pic(&mut s, &m0, &assets[0], 25, 35, 2);
    let p1 = pic(&mut s, &m1, &assets[1], 25, 35, 10);
    let p2 = mic(&mut s, &m2, &assets[8], 25, 35, 321);
    mic(&mut s, &independent_mic, &assets[9], 25, 35, 777);
    op(
        &mut s,
        "set_track",
        json!({"track_id":independent_mic,"locked":true}),
    );
    let mc = id(
        &mut s,
        "add_multicam",
        json!({"angles":[p0,p1,p2],"audio_angle":2}),
        "multicam_id",
    );
    op(
        &mut s,
        "switch_angle",
        json!({"multicam_id":mc,"t":t(30),"angle":1}),
    );
    let fixed_audio = s.project.editorial.multicams[&mc].generated_ids["audio"].clone();
    let fixed_audio_before =
        serde_json::to_vec(s.project.find_clip(&fixed_audio).unwrap()).unwrap();
    let old_other = serde_json::to_vec(
        s.project
            .tracks
            .iter()
            .find(|t| t.id == independent_mic)
            .unwrap(),
    )
    .unwrap();
    let old_protected =
        serde_json::to_vec(s.project.tracks.iter().find(|t| t.id == protected).unwrap()).unwrap();
    op(
        &mut s,
        "add_marker",
        json!({"time":t(23),"name":"fixed record anchor"}),
    );
    let base = dir.0.join("common.kimo");
    op(&mut s, "save_project", json!({"path":base}));
    // Separate incoming editor: structural source overwrite, managed multicam
    // re-angle and one ordinary graphic. Current editor touches different
    // linked groups on the very same picture/microphone tracks.
    let mut theirs = branch(&base);
    let mut q = json!({"group_ids":[groups[2],groups[3]],"template_group_id":groups[2],"record_in_frame":12,"record_out_frame":19,
    "picture":{"asset_id":assets[1],"source_in_frame":11},"sound_by_track":{}});
    q["sound_by_track"][&a] = json!({"asset_id":assets[6],"source_in_sample":777});
    q["sound_by_track"][&b] = json!({"asset_id":assets[7],"source_in_sample":977});
    q["expected_plan_sha256"] =
        op(&mut theirs, "plan_linked_source_range_overwrite", q.clone())["plan_sha256"].clone();
    let new_group = id(
        &mut theirs,
        "apply_linked_source_range_overwrite",
        q,
        "replacement_group_id",
    );
    let mut r = json!({"multicam_id":mc,"record_in_frame":27,"record_out_frame":31,"angle":1});
    r["expected_plan_sha256"] =
        op(&mut theirs, "plan_multicam_picture_range", r.clone())["plan_sha256"].clone();
    op(&mut theirs, "apply_multicam_picture_range", r);
    op(
        &mut theirs,
        "set_property",
        json!({"clip_id":late,"property":"opacity","value":0.45}),
    );
    let incoming = dir.0.join("incoming.kimo");
    op(&mut theirs, "save_project", json!({"path":incoming}));
    let incoming_groups = theirs.project.editorial.av_links.clone();
    let incoming_mc = serde_json::to_vec(&theirs.project.editorial.multicams[&mc]).unwrap();
    // Current editor's precise dialogue cut and distinct overlay change.
    op(
        &mut s,
        "edit_linked_av",
        json!({"group_id":groups[0],"right_group_id":groups[1],"kind":"roll","delta_frames":1}),
    );
    let mut q = json!({"left_group_id":groups[0],"right_group_id":groups[1],"delta_samples":-37});
    q["expected_plan_sha256"] =
        op(&mut s, "plan_linked_sound_roll", q.clone())["plan_sha256"].clone();
    op(&mut s, "apply_linked_sound_roll", q);
    op(
        &mut s,
        "set_property",
        json!({"clip_id":early,"property":"opacity","value":0.3}),
    );
    let before = serde_json::to_vec(&s.project).unwrap();
    let own0 = serde_json::to_vec(&s.project.editorial.av_links[&groups[0]]).unwrap();
    let own1 = serde_json::to_vec(&s.project.editorial.av_links[&groups[1]]).unwrap();
    let expected_before = frames(&mut independent(&paths, false));
    let expected_after = frames(&mut independent(&paths, true));
    same(&frames(&mut s), &expected_before);
    pcm(&s, false);
    let args = merge_args(&base, &incoming);
    let p = plan(&mut s, &args);
    assert_eq!(p["admissible"], true, "{p}");
    let original = std::fs::read(&incoming).unwrap();
    let mut altered = original.clone();
    altered.extend_from_slice(b"\n");
    std::fs::write(&incoming, altered).unwrap();
    bad(&mut s, "project_merge", apply_args(&args, &p), "stale");
    std::fs::write(&incoming, original).unwrap();
    let p = plan(&mut s, &args);
    assert_eq!(p["admissible"], true, "{p}");
    let original = std::fs::read(&paths[6]).unwrap();
    let mut altered = original.clone();
    let n = altered.len() - 1;
    altered[n] ^= 1;
    std::fs::write(&paths[6], altered).unwrap();
    bad(&mut s, "project_merge", apply_args(&args, &p), "identity");
    std::fs::write(&paths[6], original).unwrap();
    // A byte-identical target is still not an admitted authored regular
    // original if the direct path is replaced by a symlink after rehearsal.
    // The strict private proof must not follow it, even with a matching pin.
    #[cfg(unix)]
    {
        let p = plan(&mut s, &args);
        let saved = paths[6].with_extension("original-backup.wav");
        std::fs::rename(&paths[6], &saved).unwrap();
        std::os::unix::fs::symlink(&saved, &paths[6]).unwrap();
        bad(&mut s, "project_merge", apply_args(&args, &p), "nonsymlink");
        std::fs::remove_file(&paths[6]).unwrap();
        std::fs::rename(saved, &paths[6]).unwrap();
    }

    let mut conflict = branch(&base);
    op(
        &mut conflict,
        "edit_linked_av",
        json!({"group_id":groups[0],"kind":"slip","delta_frames":1}),
    );
    let f = dir.0.join("conflicting.kimo");
    op(&mut conflict, "save_project", json!({"path":f}));
    blocked(&mut s, &merge_args(&base, &f), "coherent unit");
    let mut locked = branch(&base);
    locked
        .project
        .find_clip_mut(&fixed)
        .unwrap()
        .props
        .get_mut("opacity")
        .unwrap()
        .base = 0.75;
    let f = dir.0.join("locked.kimo");
    op(&mut locked, "save_project", json!({"path":f}));
    blocked(&mut s, &merge_args(&base, &f), "locked");
    let mut collision = branch(&base);
    // Both branches allocated from the same saved ID counter. The incoming
    // group creation consumes one avlink then member clips; these two
    // additions attempt to claim one of those incoming clip identities.
    solid(&mut collision, &overlay, 22, 23, json!([0.2, 0.1, 0.1]), 1.);
    solid(&mut collision, &overlay, 23, 24, json!([0.1, 0.2, 0.1]), 1.);
    blocked(&mut collision, &args, "conflict");

    let p = plan(&mut s, &args);
    assert_eq!(p["admissible"], true, "{p}");
    let h = s.undo.len();
    let merged = op(&mut s, "project_merge", apply_args(&args, &p));
    assert_eq!(
        merged["changes"]["native_source_proof"],
        "private_sha256_snapshot_v1"
    );
    assert!(
        merged["changes"]["verified_original_bytes"]
            .as_u64()
            .unwrap()
            > 0
    );
    assert_eq!(s.undo.len(), h + 1);
    assert_eq!(merged["changes"], p["changes"]);
    assert_eq!(
        serde_json::to_vec(&s.project.editorial.av_links[&groups[0]]).unwrap(),
        own0
    );
    assert_eq!(
        serde_json::to_vec(&s.project.editorial.av_links[&groups[1]]).unwrap(),
        own1
    );
    for g in [&groups[2], &groups[3], &new_group] {
        assert_eq!(
            serde_json::to_vec(&s.project.editorial.av_links[g]).unwrap(),
            serde_json::to_vec(&incoming_groups[g]).unwrap()
        );
    }
    assert_eq!(
        serde_json::to_vec(&s.project.editorial.multicams[&mc]).unwrap(),
        incoming_mc
    );
    assert_eq!(
        serde_json::to_vec(s.project.find_clip(&fixed_audio).unwrap()).unwrap(),
        fixed_audio_before
    );
    assert_eq!(
        serde_json::to_vec(s.project.tracks.iter().find(|t| t.id == protected).unwrap()).unwrap(),
        old_protected
    );
    assert_eq!(
        serde_json::to_vec(
            s.project
                .tracks
                .iter()
                .find(|t| t.id == independent_mic)
                .unwrap()
        )
        .unwrap(),
        old_other
    );
    let stack = s.project.tracks.iter().find(|t| t.id == overlay).unwrap();
    assert_eq!(
        [stack.clips[0].id.as_str(), stack.clips[1].id.as_str()],
        [late.as_str(), early.as_str()]
    );
    assert_eq!(stack.clips[0].props["opacity"].base, 0.45);
    assert_eq!(stack.clips[1].props["opacity"].base, 0.3);
    same(&frames(&mut s), &expected_after);
    pcm(&s, true);
    op(&mut s, "undo", json!({}));
    assert_eq!(serde_json::to_vec(&s.project).unwrap(), before);
    same(&frames(&mut s), &expected_before);
    pcm(&s, false);
    op(&mut s, "redo", json!({}));
    same(&frames(&mut s), &expected_after);
    pcm(&s, true);
    let saved = dir.0.join("merged.kimo");
    op(&mut s, "save_project", json!({"path":saved}));
    let mut opened = branch(&saved);
    same(&frames(&mut opened), &expected_after);
    pcm(&opened, true);
}

#[test]
fn independent_nonoverlapping_branch_moves_cannot_create_new_overlap() {
    let dir = Dir::new();
    let mut s = fresh();
    let tr = track(&mut s, "ordinary cuts");
    let a = solid(&mut s, &tr, 1, 2, json!([0.3, 0.1, 0.2]), 1.);
    let b = solid(&mut s, &tr, 3, 4, json!([0.1, 0.2, 0.3]), 1.);
    let base = dir.0.join("base.kimo");
    op(&mut s, "save_project", json!({"path":base}));
    let mut theirs = branch(&base);
    op(&mut theirs, "move_clip", json!({"clip_id":b,"start":t(2)}));
    let incoming = dir.0.join("theirs.kimo");
    op(&mut theirs, "save_project", json!({"path":incoming}));
    op(&mut s, "move_clip", json!({"clip_id":a,"start":t(2)}));
    blocked(&mut s, &merge_args(&base, &incoming), "overlap");
}

#[test]
fn reviewed_merge_rejects_pinned_concealed_ffv1_crc_error_even_when_native_clock_survives() {
    let dir = Dir::new();
    let raw = dir.0.join("raw.gray");
    let path = dir.0.join("concealed.mkv");
    // Independent four-frame lossless FFV1 fixture with explicit slice CRC.
    let mut signal = Vec::new();
    for i in 0..4 {
        for y in 0..32 {
            for x in 0..32 {
                signal.push(((x * 19 + y * 7 + i * 13) % 256) as u8);
            }
        }
    }
    std::fs::write(&raw, signal).unwrap();
    assert!(
        Command::new("ffmpeg")
            .args([
                "-v", "error", "-f", "rawvideo", "-pix_fmt", "gray", "-s", "32x32", "-r", "25",
                "-i"
            ])
            .arg(&raw)
            .args([
                "-an",
                "-c:v",
                "ffv1",
                "-level",
                "3",
                "-slicecrc",
                "1",
                "-threads",
                "1",
                "-n"
            ])
            .arg(&path)
            .status()
            .unwrap()
            .success()
    );
    let packets = Command::new("ffprobe")
        .args([
            "-v",
            "error",
            "-show_packets",
            "-show_entries",
            "packet=pos,size",
            "-of",
            "json",
        ])
        .arg(&path)
        .output()
        .unwrap();
    assert!(packets.status.success(), "{:?}", packets.stderr);
    let p: Value = serde_json::from_slice(&packets.stdout).unwrap();
    let pos = p["packets"][2]["pos"]
        .as_str()
        .unwrap()
        .parse::<usize>()
        .unwrap();
    let mut damaged = std::fs::read(&path).unwrap();
    damaged[pos + 12] ^= 33;
    std::fs::write(&path, &damaged).unwrap();
    // Establish the dangerous premise independently: this actual damaged
    // source still yields complete clock rows with success status while the
    // native decoder logs an error.
    let probe = Command::new("ffprobe")
        .args([
            "-v",
            "error",
            "-threads",
            "1",
            "-select_streams",
            "v:0",
            "-show_entries",
            "frame=best_effort_timestamp,duration,pkt_duration,width,height,interlaced_frame",
            "-of",
            "json",
        ])
        .arg(&path)
        .output()
        .unwrap();
    assert!(
        probe.status.success(),
        "{}",
        String::from_utf8_lossy(&probe.stderr)
    );
    assert!(String::from_utf8_lossy(&probe.stderr).contains("CRC mismatch"));
    let clock: Value = serde_json::from_slice(&probe.stdout).unwrap();
    assert_eq!(clock["frames"].as_array().unwrap().len(), 4);

    let mut s = fresh();
    op(&mut s, "project_set", json!({"fps":25.0}));
    let asset = id(&mut s, "import_media", json!({"path":path}), "asset_id");
    // Pin *after* corruption: a matching full reviewed SHA is not proof
    // that the source is decodable without concealed/repaired pictures.
    op(&mut s, "pin_original_media", json!({"asset_ids":[asset]}));
    let tr = track(&mut s, "reviewed picture");
    let clip = id(
        &mut s,
        "add_clip",
        json!({"track_id":tr,"source_type":"media","asset_id":asset,"start":0.,"duration":3./25.}),
        "clip_id",
    );
    op(&mut s, "set_audio", json!({"clip_id":clip,"mute":true}));
    let base = dir.0.join("base.kimo");
    op(&mut s, "save_project", json!({"path":base}));
    let mut theirs = branch(&base);
    op(
        &mut theirs,
        "move_clip",
        json!({"clip_id":clip,"start":1./25.}),
    );
    let incoming = dir.0.join("incoming.kimo");
    op(&mut theirs, "save_project", json!({"path":incoming}));
    blocked(
        &mut s,
        &merge_args(&base, &incoming),
        "strict native media error diagnostic",
    );
    assert_eq!(std::fs::read(&path).unwrap(), damaged);
}
