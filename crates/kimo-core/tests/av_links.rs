//! Persistent source-clock edit regression. The independent sample oracle
//! uses integer arithmetic rather than deriving answers from engine ticks.
use kimo_core::{
    commands::{dispatch, Session},
    model::Asset,
    render,
};
use serde_json::{json, Value};
use std::path::PathBuf;
fn op(s: &mut Session, n: &str, a: Value) -> Value {
    dispatch(s, n, &a).unwrap_or_else(|e| panic!("{n}: {e}"))
}
fn track(s: &mut Session) -> String {
    op(s, "add_track", json!({}))["track_id"]
        .as_str()
        .unwrap()
        .to_owned()
}
fn mock(s: &mut Session, id: &str, fps: f64) {
    s.project.assets.insert(
        id.into(),
        Asset {
            origin: None,
            hash: None,
            kind: None,
            id: id.into(),
            path: format!("{id}.offline"),
            width: 64,
            height: 64,
            duration: 300.,
            fps,
            bin: None,
        },
    );
}
fn pair(
    s: &mut Session,
    v: &str,
    a: &str,
    pa: &str,
    aa: &str,
    n: i64,
    d: i64,
    start: i64,
    end: i64,
    src_frame: i64,
    sound_src: i64,
) -> (String, String, String) {
    let t = |f: i64| f as f64 * d as f64 / n as f64;
    let b = |f: i64| sample(f, n, d);
    let pic=op(s,"add_clip",json!({"track_id":v,"source_type":"media","asset_id":pa,"start":t(start),"duration":t(end-start),"in_point":t(src_frame)}))["clip_id"].as_str().unwrap().to_owned();
    op(s, "set_audio", json!({"clip_id":pic,"mute":true}));
    let snd=op(s,"add_audio_clip",json!({"track_id":a,"asset_id":aa,"start":b(start) as f64/48000.,"duration":(b(end)-b(start)) as f64 /48000.,"in_point":sound_src as f64/48000.}))["clip_id"].as_str().unwrap().to_owned();
    let g = op(
        s,
        "link_av_clips",
        json!({"picture_clip_id":pic,"audio_clip_ids":[snd]}),
    )["group_id"]
        .as_str()
        .unwrap()
        .to_owned();
    (g, pic, snd)
}
fn sample(frame: i64, n: i64, d: i64) -> i64 {
    ((2i128 * frame as i128 * d as i128 * 48000 + n as i128).div_euclid(2 * n as i128)) as i64
}
fn sound(s: &mut Session, g: &str) -> (i64, i64, i64) {
    let q = op(s, "inspect_av_links", json!({"group_id":g}));
    let m = &q["groups"][0]["members"][1];
    (
        m["start_sample"].as_i64().unwrap(),
        m["end_sample"].as_i64().unwrap(),
        m["source_in_sample"].as_i64().unwrap(),
    )
}
fn edit(s: &mut Session, id: &str, k: &str, d: i64, right: &str) {
    op(
        s,
        "edit_linked_av",
        json!({"group_id":id,"kind":k,"delta_frames":d,"right_group_id":right}),
    );
}
#[test]
fn linked_ntsc_clock_thousand_edit_inverse_steps_and_locks() {
    for (n, d) in [(24000, 1001), (30000, 1001)] {
        let mut s = Session::new();
        op(
            &mut s,
            "project_set",
            json!({"width":64,"height":64,"fps":n as f64/d as f64}),
        );
        let v = track(&mut s);
        let a = track(&mut s);
        let music = track(&mut s);
        let fps = s.project.fps;
        mock(&mut s, "P", fps);
        mock(&mut s, "A", 0.);
        let st = 3600 * n / d;
        let mid = st + 96;
        let end = mid + 97;
        let (g, p, au) = pair(&mut s, &v, &a, "P", "A", n, d, st, mid, 24, 10000);
        let (r, _, _) = pair(&mut s, &v, &a, "P", "A", n, d, mid, end, 72, 80000);
        op(&mut s, "set_track", json!({"track_id":music,"locked":true}));
        let initial = sound(&mut s, &g);
        let next = sound(&mut s, &r);
        let mut seed = 13u64;
        for i in 0..1000 {
            seed = seed
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            let q = ((seed >> 32) % 9 + 1) as i64;
            let delta = match i % 5 {
                0 => q,
                1 => -q,
                _ => q,
            };
            match i % 5 {
                0 => {
                    edit(&mut s, &g, "roll", delta, &r);
                    assert_eq!(sound(&mut s, &g).1, initial.1 + sample(delta, n, d));
                    let t = sound(&mut s, &r);
                    assert_eq!(
                        (t.0, t.2),
                        (next.0 + sample(delta, n, d), next.2 + sample(delta, n, d))
                    );
                    edit(&mut s, &g, "roll", -delta, &r);
                }
                1 => {
                    edit(&mut s, &g, "trim_tail", delta, "");
                    assert_eq!(sound(&mut s, &g).1, initial.1 + sample(delta, n, d));
                    edit(&mut s, &g, "trim_tail", -delta, "");
                }
                2 => {
                    edit(&mut s, &g, "slip", delta, "");
                    assert_eq!(sound(&mut s, &g).2, initial.2 + sample(delta, n, d));
                    edit(&mut s, &g, "slip", -delta, "");
                }
                3 => {
                    edit(&mut s, &g, "ripple_tail", delta, "");
                    assert_eq!(sound(&mut s, &r).0, next.0 + sample(delta, n, d));
                    edit(&mut s, &g, "ripple_tail", -delta, "");
                }
                _ => {
                    edit(&mut s, &g, "trim_head", delta, "");
                    assert_eq!(sound(&mut s, &g).0, initial.0 + sample(delta, n, d));
                    assert_eq!(sound(&mut s, &g).2, initial.2 + sample(delta, n, d));
                    edit(&mut s, &g, "trim_head", -delta, "");
                }
            }
            assert_eq!(sound(&mut s, &g), initial);
            assert_eq!(sound(&mut s, &r), next);
        }
        let frozen = serde_json::to_vec(&s.project).unwrap();
        let h = s.undo.len();
        assert!(
            dispatch(&mut s, "move_clip", &json!({"clip_id":p,"start":12}))
                .unwrap_err()
                .contains("linked")
        );
        assert!(dispatch(&mut s, "delete_clip", &json!({"clip_id":au}))
            .unwrap_err()
            .contains("linked"));
        assert_eq!(serde_json::to_vec(&s.project).unwrap(), frozen);
        assert_eq!(s.undo.len(), h);
        let preview = op(
            &mut s,
            "edit_linked_av",
            json!({"group_id":g,"kind":"slip","delta_frames":1,"dry_run":true}),
        );
        assert_eq!(serde_json::to_vec(&s.project).unwrap(), frozen);
        op(&mut s, "set_track", json!({"track_id":a,"locked":true}));
        let locked = serde_json::to_vec(&s.project).unwrap();
        let h = s.undo.len();
        assert!(dispatch(&mut s,"edit_linked_av",&json!({"group_id":g,"kind":"slip","delta_frames":1,"expect_revision":preview["revision"]})).unwrap_err().contains("stale"));
        assert!(dispatch(
            &mut s,
            "edit_linked_av",
            &json!({"group_id":g,"kind":"slip","delta_frames":1})
        )
        .unwrap_err()
        .contains("locked"));
        assert_eq!(serde_json::to_vec(&s.project).unwrap(), locked);
        assert_eq!(s.undo.len(), h);
    }
}
struct Files(Vec<PathBuf>);
impl Drop for Files {
    fn drop(&mut self) {
        for p in &self.0 {
            let _ = std::fs::remove_file(p);
        }
    }
}
#[test]
fn exact_linked_sound_and_picture_survive_move_slip_undo_and_reload() {
    let base = std::env::temp_dir().join(format!(
        "kimo-avlink-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let video = base.with_extension("mkv");
    let raw = base.with_extension("rgb");
    let audio = base.with_extension("wav");
    let project = base.with_extension("kimo");
    let _files = Files(vec![
        video.clone(),
        raw.clone(),
        audio.clone(),
        project.clone(),
        PathBuf::from(format!("{}.history", project.display())),
    ]);
    let mut pixels = vec![];
    for i in 0..60u8 {
        for _ in 0..64 * 64 {
            pixels.extend([i * 4, 3, 251 - i * 4]);
        }
    }
    std::fs::write(&raw, pixels).unwrap();
    assert!(std::process::Command::new("ffmpeg")
        .args([
            "-v",
            "error",
            "-y",
            "-f",
            "rawvideo",
            "-pix_fmt",
            "rgb24",
            "-s",
            "64x64",
            "-r",
            "30000/1001",
            "-i",
            raw.to_str().unwrap(),
            "-c:v",
            "ffv1",
            "-pix_fmt",
            "bgr0",
            video.to_str().unwrap()
        ])
        .status()
        .unwrap()
        .success());
    let mut pcm = vec![0f32; 48000 * 4];
    for i in [19001usize, 30000] {
        pcm[i * 2] = 0.125;
        pcm[i * 2 + 1] = -0.0625;
    }
    kimo_core::audio::write_wav(audio.to_str().unwrap(), &pcm).unwrap();
    let mut s = Session::new();
    op(
        &mut s,
        "project_set",
        json!({"width":64,"height":64,"fps":30000./1001.}),
    );
    let v = track(&mut s);
    let a = track(&mut s);
    let pa = op(&mut s, "import_media", json!({"path":video}))["asset_id"]
        .as_str()
        .unwrap()
        .to_owned();
    let aa = op(&mut s, "import_media", json!({"path":audio}))["asset_id"]
        .as_str()
        .unwrap()
        .to_owned();
    let (g, _, _) = pair(&mut s, &v, &a, &pa, &aa, 30000, 1001, 5, 25, 5, 12000);
    let frame = |s: &mut Session, f: i64| {
        let t = f as f64 * 1001. / 30000.;
        render::prepare_range(&s.project, &mut s.cache, t, t).unwrap();
        render::render_frame(&s.project, t, &s.cache).unwrap().d
    };
    let pic = frame(&mut s, 10);
    let init = sound(&mut s, &g);
    edit(&mut s, &g, "move", 1, "");
    let moved = sound(&mut s, &g);
    let before_trim = kimo_core::audio::mix_strict(&s.project).unwrap();
    edit(&mut s, &g, "trim_head", 1, "");
    let trimmed = sound(&mut s, &g);
    assert_eq!(trimmed.0 - moved.0, 1601);
    assert_eq!(
        trimmed.2 - moved.2,
        1601,
        "a fractional move must not slip retained source PCM when trimming its head"
    );
    assert_eq!(
        kimo_core::audio::mix_strict(&s.project).unwrap(),
        before_trim
    );
    edit(&mut s, &g, "trim_head", -1, "");
    assert_eq!(sound(&mut s, &g), moved);
    for _ in 1..5 {
        edit(&mut s, &g, "move", 1, "")
    }
    let now = sound(&mut s, &g);
    assert_eq!(now.0, init.0 + 8008);
    assert_eq!(now.1, init.1 + 8008);
    assert_eq!(frame(&mut s, 15), pic);
    let p = kimo_core::audio::mix_strict(&s.project).unwrap();
    for i in [19001, 30000] {
        let dst = (now.0 + i - now.2) as usize;
        assert!((p[2 * dst] - 0.125).abs() < 0.001, "sample {dst}");
        assert_eq!(p[2 * (dst - 1)], 0.);
    }
    let decoded = kimo_core::audio::mix(&s.project);
    assert_eq!(p, decoded);
    edit(&mut s, &g, "slip", 1, "");
    let expected = sound(&mut s, &g);
    assert_eq!(expected.2, now.2 + 1602);
    let edited = kimo_core::audio::mix_strict(&s.project).unwrap();
    assert_ne!(edited, p);
    op(
        &mut s,
        "save_project",
        json!({"path":project,"with_history":true}),
    );
    let wire: Value = serde_json::from_slice(&std::fs::read(&project).unwrap()).unwrap();
    assert_eq!(wire["kimo"]["schema_version"], 5);
    let mut loaded = Session::new();
    op(
        &mut loaded,
        "load_project",
        json!({"path":project,"with_history":true,"restore":true}),
    );
    assert_eq!(sound(&mut loaded, &g), expected);
    assert_eq!(
        kimo_core::audio::mix_strict(&loaded.project).unwrap(),
        edited
    );
    op(&mut loaded, "undo", json!({}));
    assert_eq!(sound(&mut loaded, &g), now);
    assert_eq!(kimo_core::audio::mix_strict(&loaded.project).unwrap(), p);
    // Linked razor must retain actual source pixels and samples on both
    // sides, even at an absolute NTSC frame that falls between samples.
    let frames = |s: &mut Session| {
        let t = |f: i64| f as f64 * 1001. / 30000.;
        render::prepare_range(&s.project, &mut s.cache, t(10), t(29)).unwrap();
        (10..30)
            .map(|f| render::render_frame(&s.project, t(f), &s.cache).unwrap().d)
            .collect::<Vec<_>>()
    };
    let picture_before = frames(&mut loaded);
    let frozen = serde_json::to_vec(&loaded.project).unwrap();
    let history = loaded.undo.len();
    let preview = op(
        &mut loaded,
        "split_linked_av",
        json!({"group_id":g,"cut_frame":17,"dry_run":true}),
    );
    assert_eq!(serde_json::to_vec(&loaded.project).unwrap(), frozen);
    assert_eq!(loaded.undo.len(), history);
    let cut = op(
        &mut loaded,
        "split_linked_av",
        json!({"group_id":g,"cut_frame":17,"expect_revision":preview["revision"]}),
    );
    let right = cut["right_group_id"].as_str().unwrap().to_owned();
    assert_eq!(cut["right_group_id"], preview["right_group_id"]);
    assert_eq!(cut["clips"], preview["clips"]);
    let l = sound(&mut loaded, &g);
    let r = sound(&mut loaded, &right);
    assert_eq!(l.1, r.0);
    assert_eq!((r.2 - l.2), (r.0 - l.0));
    assert_eq!(l.1, sample(17, 30000, 1001));
    assert_eq!(
        kimo_core::audio::mix_strict(&loaded.project).unwrap(),
        p,
        "razor must not move any PCM event"
    );
    assert_eq!(
        frames(&mut loaded),
        picture_before,
        "razor must not change picture ordinals"
    );
    assert_eq!(loaded.undo.len(), history + 1);
    op(&mut loaded, "undo", json!({}));
    assert!(!loaded.project.editorial.av_links.contains_key(&right));
    op(&mut loaded, "redo", json!({}));
    assert!(loaded.project.editorial.av_links.contains_key(&right));
    // Duplicate the right group onto a free region at +30 frames and
    // compare the complete PCM interval at its new timeline position.
    let dup = op(
        &mut loaded,
        "duplicate_linked_av",
        json!({"group_id":right,"delta_frames":30}),
    );
    let new_id = dup["group_id"].as_str().unwrap().to_owned();
    let cp = sound(&mut loaded, &new_id);
    assert_eq!((cp.0 - r.0, cp.1 - r.1, cp.2), (48048, 48048, r.2));
    let pcm_copy = kimo_core::audio::mix_strict(&loaded.project).unwrap();
    assert_eq!(
        &pcm_copy[2 * cp.0 as usize..2 * cp.1 as usize],
        &p[2 * r.0 as usize..2 * r.1 as usize]
    );
    let f1 = frame(&mut loaded, 18);
    let f2 = frame(&mut loaded, 48);
    assert_eq!(f1, f2);
    let delete = op(&mut loaded, "delete_linked_av", json!({"group_id":new_id}));
    assert_eq!(delete["removed_clip_ids"].as_array().unwrap().len(), 2);
    assert!(!loaded.project.editorial.av_links.contains_key(&new_id));
    assert_eq!(kimo_core::audio::mix_strict(&loaded.project).unwrap(), p);
    op(&mut loaded, "undo", json!({}));
    assert_eq!(sound(&mut loaded, &new_id), cp);
    op(&mut loaded, "redo", json!({}));
    assert!(!loaded.project.editorial.av_links.contains_key(&new_id));
}

#[test]
fn partial_edits_and_revision_copy_fail_closed_and_history_keeps_reader_gate() {
    let mut s = Session::new();
    op(
        &mut s,
        "project_set",
        json!({"width":64,"height":64,"fps":24}),
    );
    let v = track(&mut s);
    let a = track(&mut s);
    let other = track(&mut s);
    mock(&mut s, "P", 24.);
    mock(&mut s, "A", 0.);
    mock(&mut s, "replacement", 24.);
    let (g, p, snd) = pair(&mut s, &v, &a, "P", "A", 24, 1, 12, 36, 24, 1000);
    let initial = sound(&mut s, &g);
    let baseline = serde_json::to_vec(&s.project).unwrap();
    let history = s.undo.len();
    let fail = [
        ("trim_clip", json!({"clip_id":p,"duration":0.25})),
        (
            "ripple_trim",
            json!({"clip_id":p,"edge":"tail","delta":0.25}),
        ),
        (
            "replace_clip_media",
            json!({"clip_id":p,"asset_id":"replacement"}),
        ),
        ("delete_track", json!({"track_id":a})),
        ("insert_gap", json!({"track_id":v,"at":0.,"duration":0.25})),
        (
            "extract_frames",
            json!({"ranges":[[0,3]],"track_ids":[v,a]}),
        ),
        ("project_set", json!({"fps":25})),
        ("duplicate_clip", json!({"clip_id":snd,"start":4})),
        (
            "import_clips",
            json!({"source":"current","clip_ids":[p,snd],"track_id":other}),
        ),
        (
            "batch",
            json!({"ops":[{"tool":"set_property","args":{"clip_id":p,"property":"x","value":12}},{"tool":"move_clip","args":{"clip_id":snd,"start":2}}]}),
        ),
    ];
    for (n, args) in fail {
        let e = dispatch(&mut s, n, &args).unwrap_err();
        assert!(e.contains("linked"), "{n}: {e}");
        assert_eq!(
            serde_json::to_vec(&s.project).unwrap(),
            baseline,
            "{n} rollback"
        );
        assert_eq!(s.undo.len(), history);
    }
    // Nonatomic batches still isolate a rejected op; nearby supported edits
    // succeed and one Undo restores the initial linked snapshot.
    let result = op(
        &mut s,
        "batch",
        json!({"atomic":false,"stop_on_error":false,"ops":[
            {"tool":"set_property","args":{"clip_id":p,"property":"x","value":12}},
            {"tool":"move_clip","args":{"clip_id":snd,"start":2}},
            {"tool":"set_audio","args":{"clip_id":snd,"volume":0.5}}
        ]}),
    );
    assert_eq!(result["applied"], 2);
    assert_eq!(sound(&mut s, &g), initial);
    assert_eq!(s.project.find_clip(&p).unwrap().props["x"].base, 12.);
    assert_eq!(s.project.find_clip(&snd).unwrap().audio.volume.base, 0.5);
    op(&mut s, "undo", json!({}));
    assert!(kimo_core::av_link::validate(&s.project).is_ok());
    op(&mut s, "checkpoint", json!({"name":"linked"}));
    op(&mut s, "unlink_av_clips", json!({"group_id":g}));
    op(&mut s, "checkpoint", json!({"name":"unlinked"}));
    let before = serde_json::to_vec(&s.project).unwrap();
    let history = s.undo.len();
    let err = dispatch(
        &mut s,
        "project_merge",
        &json!({"base":"checkpoint:unlinked","theirs":"checkpoint:linked","dry_run":true}),
    )
    .unwrap_err();
    assert!(err.contains("linked A/V group metadata"), "{err}");
    assert_eq!(serde_json::to_vec(&s.project).unwrap(), before);
    assert_eq!(s.undo.len(), history);
    let base = std::env::temp_dir().join(format!(
        "kimo-linked-history-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let saved = base.with_extension("kimo");
    let no_history = base.with_extension("plain");
    let corrupt = base.with_extension("forged");
    let _files = Files(vec![
        saved.clone(),
        no_history.clone(),
        corrupt.clone(),
        PathBuf::from(format!("{}.history", saved.display())),
    ]);
    op(&mut s, "save_project", json!({"path":no_history}));
    let read = |p: &PathBuf| serde_json::from_slice::<Value>(&std::fs::read(p).unwrap()).unwrap();
    assert_eq!(read(&no_history)["kimo"]["schema_version"], 2);
    op(
        &mut s,
        "save_project",
        json!({"path":saved,"with_history":true}),
    );
    let raw = read(&saved);
    assert_eq!(raw["kimo"]["schema_version"], 5);
    assert!(
        raw["editorial"].get("av_links").is_none(),
        "current project is deliberately unlinked"
    );
    let mut loaded = Session::new();
    op(
        &mut loaded,
        "load_project",
        json!({"path":saved,"with_history":true,"restore":true}),
    );
    assert!(loaded.project.editorial.av_links.is_empty());
    op(&mut loaded, "undo", json!({}));
    assert_eq!(sound(&mut loaded, &g), initial);
    let mut forged = serde_json::to_value(&loaded.project).unwrap();
    forged["kimo"] = json!({"schema_version":4});
    std::fs::write(&corrupt, serde_json::to_vec(&forged).unwrap()).unwrap();
    assert!(
        dispatch(&mut loaded, "load_project", &json!({"path":corrupt}))
            .unwrap_err()
            .contains("requiring schema_version 5")
    );
    // The clip revision reader must enforce the same gate, not silently
    // ignore a link catalogue it doesn't know how to copy.
    let source = format!("file:{}", corrupt.display());
    assert!(dispatch(
        &mut loaded,
        "import_clips",
        &json!({"source":source,"clip_ids":[p]})
    )
    .unwrap_err()
    .contains("requiring schema_version 5"));
    assert_eq!(sound(&mut loaded, &g), initial);
}

#[test]
fn complete_mix_does_not_invent_terminal_sample_at_an_exact_endpoint() {
    let mut s = Session::new();
    let t = track(&mut s);
    let end = (2. / 48000. + 1602. / 48000.) * 48000.;
    assert!(
        end > 1604.0,
        "regression needs the actual binary64 upward-rounding witness"
    );
    let clip = op(
        &mut s,
        "add_clip",
        json!({"track_id":t,"source_type":"solid","start":2./48000.,"duration":1602./48000.}),
    )["clip_id"]
        .clone();
    assert_eq!(
        kimo_core::audio::mix_strict(&s.project).unwrap().len(),
        2 * 1604
    );
    op(
        &mut s,
        "trim_clip",
        json!({"clip_id":clip,"duration":1602.25/48000.}),
    );
    assert_eq!(
        kimo_core::audio::mix_strict(&s.project).unwrap().len(),
        2 * 1605
    );
}

#[test]
fn structural_edit_admission_covers_independently_timed_sound_and_locked_tracks() {
    let mut s = Session::new();
    op(&mut s, "project_set", json!({"fps":30000./1001.}));
    let v = track(&mut s);
    let a = track(&mut s);
    mock(&mut s, "P", 30000. / 1001.);
    mock(&mut s, "A", 0.);
    let pic=op(&mut s,"add_clip",json!({"track_id":v,"source_type":"media","asset_id":"P","start":0,"duration":20.*1001./30000.,"in_point":10.*1001./30000.}))["clip_id"].clone();
    op(&mut s, "set_audio", json!({"clip_id":pic,"mute":true}));
    // Sound starts later than picture and ends later. Its subframe offset
    // must survive the razor, not be forced to the picture's first frame.
    let snd=op(&mut s,"add_audio_clip",json!({"track_id":a,"asset_id":"A","start":1700./48000.,"duration":34000./48000.,"in_point":1000./48000.}))["clip_id"].clone();
    let g = op(
        &mut s,
        "link_av_clips",
        json!({"picture_clip_id":pic,"audio_clip_ids":[snd]}),
    )["group_id"]
        .as_str()
        .unwrap()
        .to_owned();
    let before = serde_json::to_vec(&s.project).unwrap();
    let h = s.undo.len();
    assert!(dispatch(
        &mut s,
        "split_linked_av",
        &json!({"group_id":g,"cut_frame":1})
    )
    .unwrap_err()
    .contains("does not cross"));
    assert!(dispatch(
        &mut s,
        "duplicate_linked_av",
        &json!({"group_id":g,"delta_frames":1})
    )
    .unwrap_err()
    .contains("overlaps"));
    assert_eq!(serde_json::to_vec(&s.project).unwrap(), before);
    assert_eq!(h, s.undo.len());
    op(&mut s, "set_track", json!({"track_id":a,"locked":true}));
    let before = serde_json::to_vec(&s.project).unwrap();
    let h = s.undo.len();
    for (n, args) in [
        ("split_linked_av", json!({"group_id":g,"cut_frame":5})),
        (
            "duplicate_linked_av",
            json!({"group_id":g,"delta_frames":50}),
        ),
        ("delete_linked_av", json!({"group_id":g})),
    ] {
        assert!(
            dispatch(&mut s, n, &args).unwrap_err().contains("locked"),
            "{n}"
        );
        assert_eq!(serde_json::to_vec(&s.project).unwrap(), before);
        assert_eq!(h, s.undo.len());
    }
    op(&mut s, "set_track", json!({"track_id":a,"locked":false}));
    let q = op(
        &mut s,
        "split_linked_av",
        json!({"group_id":g,"cut_frame":5}),
    );
    let right = q["right_group_id"].as_str().unwrap();
    assert_eq!(sound(&mut s, &g), (1700, 8008, 1000));
    assert_eq!(sound(&mut s, right), (8008, 35700, 7308));
}

#[test]
fn split_preserves_actual_gain_pan_and_active_fade_envelopes() {
    let path = std::env::temp_dir().join(format!(
        "kimo-linked-envelope-{}-{}.wav",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let _files = Files(vec![path.clone()]);
    let mut pcm = Vec::with_capacity(96000);
    for i in 0..48000 {
        let x = (i as f32 * 0.071).sin() * 0.18;
        pcm.extend([x, -x * 0.7]);
    }
    kimo_core::audio::write_wav(path.to_str().unwrap(), &pcm).unwrap();
    let mut s = Session::new();
    op(&mut s, "project_set", json!({"fps":24}));
    let v = track(&mut s);
    let a = track(&mut s);
    mock(&mut s, "P", 24.);
    let asset = op(&mut s, "import_media", json!({"path":path}))["asset_id"]
        .as_str()
        .unwrap()
        .to_owned();
    let (g, _, snd) = pair(&mut s, &v, &a, "P", &asset, 24, 1, 0, 24, 0, 0);
    op(
        &mut s,
        "set_audio",
        json!({"clip_id":snd,"fade_in":0.6,"fade_out":0.7,"fade_curve":"equal_power"}),
    );
    for (time, val, pan) in [(0., 0.3, -0.3), (0.55, 0.8, 0.25), (1., 0.4, -0.1)] {
        op(
            &mut s,
            "set_audio_volume_key",
            json!({"clip_id":snd,"time":time,"value":val}),
        );
        op(
            &mut s,
            "set_audio_pan_key",
            json!({"clip_id":snd,"time":time,"value":pan}),
        );
    }
    let before = kimo_core::audio::mix_strict(&s.project).unwrap();
    op(
        &mut s,
        "split_linked_av",
        json!({"group_id":g,"cut_frame":9}),
    );
    let after = kimo_core::audio::mix_strict(&s.project).unwrap();
    assert_eq!(before.len(), 96000);
    assert_eq!(before.len(), after.len());
    for (i, (x, y)) in before.iter().zip(&after).enumerate() {
        assert!(
            (x - y).abs() < 2e-6,
            "envelope moved at sample channel {i}: {x} -> {y}"
        );
    }
}
