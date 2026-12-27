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

#[test]
fn whole_mixed_range_extract_is_one_exact_ntsc_picture_pcm_and_caption_transaction() {
    let base = std::env::temp_dir().join(format!(
        "kimo-mixed-extract-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let video = base.with_extension("mkv");
    let raw = base.with_extension("rgb");
    let audio = base.with_extension("wav");
    let saved = base.with_extension("kimo");
    let _files = Files(vec![
        video.clone(),
        raw.clone(),
        audio.clone(),
        saved.clone(),
        PathBuf::from(format!("{}.history", saved.display())),
    ]);
    let mut pixels = vec![];
    for i in 0..150u8 {
        for _ in 0..64 * 64 {
            pixels.extend([i, ((i as u16 * 3) % 251) as u8, 255 - i]);
        }
    }
    std::fs::write(&raw, pixels).unwrap();
    let ff = std::process::Command::new("ffmpeg")
        .args([
            "-v",
            "error",
            "-nostdin",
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
        ])
        .arg(&raw)
        .args([
            "-c:v",
            "ffv1",
            "-pix_fmt",
            "bgr0",
            "-threads:v",
            "1",
            "-filter_threads",
            "1",
        ])
        .arg(&video)
        .output()
        .unwrap();
    assert!(
        ff.status.success(),
        "{}",
        String::from_utf8_lossy(&ff.stderr)
    );
    let mut pcm = vec![0f32; 2 * 240000];
    for (i, (l, r)) in [
        (5000, (0.125, -0.0625)),
        (69000, (0.25, -0.125)),
        (126000, (-0.125, 0.0625)),
        (190500, (0.0625, 0.125)),
    ] {
        pcm[2 * i] = l;
        pcm[2 * i + 1] = r;
    }
    kimo_core::audio::write_wav(audio.to_str().unwrap(), &pcm).unwrap();
    let n = 30000;
    let d = 1001;
    let t = |f: i64| f as f64 * d as f64 / n as f64;
    let mut s = Session::new();
    op(
        &mut s,
        "project_set",
        json!({"width":64,"height":64,"fps":30000./1001.,"render_quality":"current","auto_motion_blur":0}),
    );
    let v = track(&mut s);
    let a = track(&mut s);
    let b = track(&mut s);
    let captions = track(&mut s);
    let foley = track(&mut s);
    let excluded = track(&mut s);
    let pa = op(&mut s, "import_media", json!({"path":video}))["asset_id"]
        .as_str()
        .unwrap()
        .to_owned();
    let aa = op(&mut s, "import_media", json!({"path":audio}))["asset_id"]
        .as_str()
        .unwrap()
        .to_owned();
    let (left, _, _) = pair(&mut s, &v, &a, &pa, &aa, n, d, 0, 30, 0, 1000);
    let (deleted, dp, da) = pair(&mut s, &v, &a, &pa, &aa, n, d, 30, 60, 30, 60000);
    let (later, lp, la) = pair(&mut s, &v, &a, &pa, &aa, n, d, 65, 95, 60, 120000);
    let broll=op(&mut s,"add_clip",json!({"track_id":b,"source_type":"media","asset_id":pa,"start":t(95),"duration":t(25),"in_point":t(100)}))["clip_id"].as_str().unwrap().to_owned();
    op(&mut s, "set_audio", json!({"clip_id":broll,"mute":true}));
    let font = kimo_core::text::system_fallback_font().expect("runner requires fallback font");
    let cues = op(
        &mut s,
        "add_caption_cues",
        json!({"track_id":captions,"font":font,"size":12,"y":18,"cues":[{"start":t(30),"end":t(60),"text":"REMOVE"},{"start":t(90),"end":t(120),"text":"RETAIN"}]}),
    );
    let cap_group = cues["caption_id"].as_str().unwrap().to_owned();
    let cap_deleted = cues["clip_ids"][0].as_str().unwrap().to_owned();
    let cap_kept = cues["clip_ids"][1].as_str().unwrap().to_owned();
    let standalone_start = sample(90, n, d) + 13;
    let fx=op(&mut s,"add_audio_clip",json!({"track_id":foley,"asset_id":aa,"start":standalone_start as f64/48000.,"duration":2400./48000.,"in_point":190000./48000.}))["clip_id"].as_str().unwrap().to_owned();
    let protected=op(&mut s,"add_clip",json!({"track_id":excluded,"source_type":"solid","start":t(130),"duration":t(5),"color":[0.2,0.4,0.8]}))["clip_id"].as_str().unwrap().to_owned();
    op(
        &mut s,
        "set_track",
        json!({"track_id":excluded,"locked":true}),
    );
    let frozen_protected =
        serde_json::to_vec(&s.project.tracks.iter().find(|t| t.id == excluded).unwrap()).unwrap();
    let keep_marker = op(&mut s, "add_marker", json!({"time":t(15),"name":"Before"}))["marker_id"]
        .as_str()
        .unwrap()
        .to_owned();
    let remove_marker = op(&mut s, "add_marker", json!({"time":t(45),"name":"Inside"}))
        ["marker_id"]
        .as_str()
        .unwrap()
        .to_owned();
    let move_marker = op(&mut s, "add_marker", json!({"time":t(100),"name":"Review"}))["marker_id"]
        .as_str()
        .unwrap()
        .to_owned();
    let crossing = op(
        &mut s,
        "add_marker",
        json!({"time":t(20),"duration":t(20),"name":"Crossing"}),
    )["marker_id"]
        .as_str()
        .unwrap()
        .to_owned();
    let req = json!({"start_frame":30,"end_frame":60,"track_ids":[v,a,b,captions,foley],"marker_mode":"ripple"});
    let plan = |s: &mut Session, q: Value| {
        let before = serde_json::to_vec(&s.project).unwrap();
        let h = (s.undo.len(), s.redo.len(), s.project.next_id);
        let p = op(s, "plan_linked_range_extract", q);
        assert_eq!(serde_json::to_vec(&s.project).unwrap(), before);
        assert_eq!((s.undo.len(), s.redo.len(), s.project.next_id), h);
        p
    };
    let mut preserve = req.clone();
    preserve["marker_mode"] = json!("preserve");
    assert_eq!(plan(&mut s, preserve)["admissible"], true);
    let p = plan(&mut s, req.clone());
    assert_eq!(p["admissible"], false);
    assert!(p["blocker"].as_str().unwrap().contains("marker"));
    op(&mut s, "remove_marker", json!({"marker_id":crossing}));
    let mut partial = req.clone();
    partial["track_ids"] = json!([v]);
    let p = plan(&mut s, partial);
    assert_eq!(p["admissible"], false);
    assert!(p["blocker"].as_str().unwrap().contains("scope"));
    let mut part = req.clone();
    part["start_frame"] = json!(35);
    let p = plan(&mut s, part);
    assert_eq!(p["admissible"], false);
    assert!(p["blocker"].as_str().unwrap().contains("range boundary"));
    let p = plan(&mut s, req.clone());
    assert_eq!(p["admissible"], true, "{p}");
    op(&mut s, "set_track", json!({"track_id":a,"locked":true}));
    let locked = plan(&mut s, req.clone());
    assert_eq!(locked["admissible"], false);
    assert!(locked["blocker"].as_str().unwrap().contains("locked"));
    let mut stale = req.clone();
    stale["expected_plan_sha256"] = p["plan_sha256"].clone();
    let snap = serde_json::to_vec(&s.project).unwrap();
    let h = s.undo.len();
    assert!(dispatch(&mut s, "apply_linked_range_extract", &stale)
        .unwrap_err()
        .contains("stale"));
    assert_eq!(serde_json::to_vec(&s.project).unwrap(), snap);
    assert_eq!(s.undo.len(), h);
    op(&mut s, "set_track", json!({"track_id":a,"locked":false}));
    // A cross-scope transform parent must not silently become desynchronized.
    op(
        &mut s,
        "set_parent",
        json!({"clip_id":broll,"parent_id":protected,"mode":"keep_local"}),
    );
    let blocked = plan(&mut s, req.clone());
    assert_eq!(blocked["admissible"], false);
    assert!(blocked["blocker"].as_str().unwrap().contains("binding"));
    op(&mut s, "undo", json!({}));
    let frame = |s: &mut Session, f: i64| {
        render::prepare_range(&s.project, &mut s.cache, t(f), t(f)).unwrap();
        render::render_frame(&s.project, t(f), &s.cache).unwrap().d
    };
    let before_frames = [5, 70, 100, 132].map(|f| frame(&mut s, f));
    // Independent native signed PCM16 source oracle, explicit original
    // sample placements; use half-up integer picture-to-sample arithmetic.
    let bytes = std::fs::read(&audio).unwrap();
    assert_eq!(&bytes[36..40], b"data");
    assert_eq!(u16::from_le_bytes(bytes[34..36].try_into().unwrap()), 16);
    assert_eq!(bytes.len(), 44 + 240000 * 4);
    let src = bytes[44..]
        .chunks_exact(2)
        .map(|x| i16::from_le_bytes([x[0], x[1]]) as f32 / 32768.)
        .collect::<Vec<_>>();
    let oracle = |after: bool| {
        let mut out = vec![0f32; 2 * sample(135, n, d) as usize];
        let shift = if after { sample(30, n, d) } else { 0 };
        let mut spans = vec![
            (0, 1000, sample(30, n, d)),
            (
                sample(65, n, d) - shift,
                120000,
                sample(95, n, d) - sample(65, n, d),
            ),
            (standalone_start - shift, 190000, 2400),
        ];
        if !after {
            spans.push((sample(30, n, d), 60000, sample(60, n, d) - sample(30, n, d)));
        }
        for (dst, ip, len) in spans {
            for i in 0..2 * len as usize {
                out[2 * dst as usize + i] += src[2 * ip as usize + i];
            }
        }
        out
    };
    let exact = |actual: &[f32], want: &[f32], stage: &str| {
        assert_eq!(actual.len(), want.len(), "{stage}");
        for (i, (a, b)) in actual.iter().zip(want).enumerate() {
            assert_eq!(a.to_bits(), b.to_bits(), "{stage} PCM {i}: {a} vs {b}");
        }
    };
    let before = kimo_core::audio::mix_strict(&s.project).unwrap();
    exact(&before, &oracle(false), "before mixed extract");
    let before_sound = sound(&mut s, &later);
    let before_left = sound(&mut s, &left);
    let before_project = serde_json::to_vec(&s.project).unwrap();
    let p = plan(&mut s, req.clone());
    assert_eq!(p["admissible"], true, "{p}");
    assert_eq!(p["changes"]["removed_group_ids"], json!([deleted]));
    assert_eq!(p["changes"]["moved_group_ids"], json!([later]));
    assert_eq!(p["changes"]["removed_clips"], 3);
    assert_eq!(p["changes"]["moved_clips"], 5);
    assert_eq!(p["changes"]["marker_changes"], 2);
    assert_eq!(
        p["changes"]["caption_memberships_removed"],
        json!([{"caption_id":cap_group,"clip_id":cap_deleted}])
    );
    let mut apply = req;
    apply["expected_plan_sha256"] = p["plan_sha256"].clone();
    let h = s.undo.len();
    op(&mut s, "apply_linked_range_extract", apply);
    assert_eq!(s.undo.len(), h + 1);
    assert!(!s.project.editorial.av_links.contains_key(&deleted));
    assert!(
        s.project.find_clip(&dp).is_none()
            && s.project.find_clip(&da).is_none()
            && s.project.find_clip(&cap_deleted).is_none()
    );
    assert_eq!(sound(&mut s, &left), before_left);
    let now = sound(&mut s, &later);
    let shift = sample(30, n, d);
    assert_eq!(
        now,
        (
            before_sound.0 - shift,
            before_sound.1 - shift,
            before_sound.2
        )
    );
    assert_eq!(
        s.project.find_clip(&lp).unwrap().start.to_bits(),
        t(35).to_bits()
    );
    assert_eq!(
        s.project.find_clip(&la).unwrap().in_point.to_bits(),
        (120000. / 48000f64).to_bits()
    );
    assert_eq!(
        s.project.find_clip(&broll).unwrap().start.to_bits(),
        t(65).to_bits()
    );
    assert_eq!(
        s.project.find_clip(&fx).unwrap().start.to_bits(),
        ((standalone_start - shift) as f64 / 48000.).to_bits()
    );
    assert_eq!(
        s.project.editorial.captions[&cap_group].clips,
        vec![cap_kept.clone()]
    );
    assert_eq!(
        s.project.find_clip(&cap_kept).unwrap().start.to_bits(),
        t(60).to_bits()
    );
    assert_eq!(
        serde_json::to_vec(&s.project.tracks.iter().find(|t| t.id == excluded).unwrap()).unwrap(),
        frozen_protected
    );
    assert!(s
        .project
        .markers
        .iter()
        .any(|m| m.id == keep_marker && m.time.to_bits() == t(15).to_bits()));
    assert!(!s.project.markers.iter().any(|m| m.id == remove_marker));
    assert!(s
        .project
        .markers
        .iter()
        .any(|m| m.id == move_marker && m.time.to_bits() == t(70).to_bits()));
    let actual = kimo_core::audio::mix_strict(&s.project).unwrap();
    exact(&actual, &oracle(true), "after mixed extract");
    for (f, want) in [5, 40, 70, 132].into_iter().zip(&before_frames) {
        assert_eq!(
            frame(&mut s, f),
            *want,
            "preserved complete picture at frame {f}"
        );
    }
    // Explicitly place media source ordinal 65 with no linked/extract code,
    // proving the moved linked picture is still that original frame.
    let mut reference = Session::new();
    op(
        &mut reference,
        "project_set",
        json!({"width":64,"height":64,"fps":30000./1001.,"render_quality":"current","auto_motion_blur":0}),
    );
    let tr = track(&mut reference);
    let id = op(&mut reference, "import_media", json!({"path":video}))["asset_id"]
        .as_str()
        .unwrap()
        .to_owned();
    let clip=op(&mut reference,"add_clip",json!({"track_id":tr,"source_type":"media","asset_id":id,"start":0,"duration":t(1),"in_point":t(65)}))["clip_id"].as_str().unwrap().to_owned();
    op(
        &mut reference,
        "set_audio",
        json!({"clip_id":clip,"mute":true}),
    );
    assert_eq!(frame(&mut reference, 0), frame(&mut s, 40));
    op(&mut s, "undo", json!({}));
    assert_eq!(serde_json::to_vec(&s.project).unwrap(), before_project);
    exact(
        &kimo_core::audio::mix_strict(&s.project).unwrap(),
        &oracle(false),
        "undo",
    );
    op(&mut s, "redo", json!({}));
    exact(
        &kimo_core::audio::mix_strict(&s.project).unwrap(),
        &oracle(true),
        "redo",
    );
    op(
        &mut s,
        "save_project",
        json!({"path":saved,"with_history":true}),
    );
    let mut reopened = Session::new();
    op(
        &mut reopened,
        "load_project",
        json!({"path":saved,"with_history":true,"restore":true}),
    );
    exact(
        &kimo_core::audio::mix_strict(&reopened.project).unwrap(),
        &oracle(true),
        "reload",
    );
    assert_eq!(frame(&mut reopened, 40), before_frames[1]);
}

#[test]
fn mixed_range_extract_refuses_fractional_unlinked_sound_displacement() {
    let mut s = Session::new();
    op(
        &mut s,
        "project_set",
        json!({"width":64,"height":64,"fps":30000./1001.}),
    );
    let a = track(&mut s);
    mock(&mut s, "A", 0.);
    op(
        &mut s,
        "add_audio_clip",
        json!({"track_id":a,"asset_id":"A","start":sample(10,30000,1001) as f64/48000.,"duration":1.,"in_point":0}),
    );
    let before = serde_json::to_vec(&s.project).unwrap();
    let h = s.undo.len();
    let req = json!({"start_frame":0,"end_frame":1,"track_ids":[a],"marker_mode":"preserve"});
    let p = op(&mut s, "plan_linked_range_extract", req.clone());
    assert_eq!(p["admissible"], false);
    assert!(p["blocker"].as_str().unwrap().contains("integral 48 kHz"));
    let mut q = req;
    q["expected_plan_sha256"] = p["plan_sha256"].clone();
    assert!(dispatch(&mut s, "apply_linked_range_extract", &q)
        .unwrap_err()
        .contains("integral 48 kHz"));
    assert_eq!(serde_json::to_vec(&s.project).unwrap(), before);
    assert_eq!(s.undo.len(), h);
}

#[test]
fn mixed_range_extract_refuses_fractional_linked_sound_count_or_sync_change() {
    // Independent 240kHz common integer lattice for 30000/1001 picture
    // and 48000Hz samples. A frame = 8008 ticks, a PCM sample = 5.
    let nearest = |ticks: i64| (ticks + 2) / 5;
    for (start, end, tail, needle) in [
        (7, 12, 0, "projected sound synchronization"),
        (5, 8, -1, "projected sound sample count"),
    ] {
        let mut s = Session::new();
        op(
            &mut s,
            "project_set",
            json!({"width":64,"height":64,"fps":30000./1001.}),
        );
        mock(&mut s, "P", 30000. / 1001.);
        mock(&mut s, "A", 0.);
        let v = track(&mut s);
        let a = track(&mut s);
        let (g, _, _) = pair(&mut s, &v, &a, "P", "A", 30000, 1001, start, end, 0, 37);
        if tail != 0 {
            edit(&mut s, &g, "trim_tail", tail, "");
        }
        let pic = start * 8008;
        let sound_start = sample(start, 30000, 1001) * 5;
        let sound_end = sample(end, 30000, 1001) * 5 + tail * 8008;
        let old_count = nearest(sound_end) - nearest(sound_start);
        let new_count = nearest(sound_end - 8008) - nearest(sound_start - 8008);
        let picture_shift = nearest(pic - 8008) - nearest(pic);
        let sound_shift = nearest(sound_start - 8008) - nearest(sound_start);
        if tail == 0 {
            assert_eq!(old_count, new_count);
            assert_eq!((picture_shift, sound_shift), (-1601, -1602));
        } else {
            assert_eq!((old_count, new_count), (3203, 3204));
            assert_eq!(picture_shift, sound_shift);
        }
        let original = sound(&mut s, &g);
        assert_eq!(original.0, nearest(sound_start));
        assert_eq!(original.1, nearest(sound_end));
        let req = json!({"start_frame":0,"end_frame":1,"track_ids":[v,a],"marker_mode":"preserve"});
        let before = serde_json::to_vec(&s.project).unwrap();
        let h = (s.undo.len(), s.redo.len(), s.project.next_id);
        let p = op(&mut s, "plan_linked_range_extract", req.clone());
        assert_eq!(p["admissible"], false, "{p}");
        assert!(p["blocker"].as_str().unwrap().contains(needle), "{p}");
        let mut apply = req;
        apply["expected_plan_sha256"] = p["plan_sha256"].clone();
        let e = dispatch(&mut s, "apply_linked_range_extract", &apply).unwrap_err();
        assert!(e.contains(needle), "{e}");
        assert_eq!(serde_json::to_vec(&s.project).unwrap(), before);
        assert_eq!((s.undo.len(), s.redo.len(), s.project.next_id), h);
        assert_eq!(sound(&mut s, &g), original);
    }
}

#[test]
fn mixed_range_extract_refuses_earlier_unlinked_l_tail_crossing_cut() {
    let mut s = Session::new();
    op(
        &mut s,
        "project_set",
        json!({"width":64,"height":64,"fps":24}),
    );
    let a = track(&mut s);
    mock(&mut s, "A", 0.);
    let add = |s: &mut Session, start: f64| {
        op(
            s,
            "add_audio_clip",
            json!({"track_id":a,"asset_id":"A","start":start,"duration":1.,"in_point":1.}),
        )["clip_id"]
            .as_str()
            .unwrap()
            .to_owned()
    };
    let left = add(&mut s, 0.);
    let right = add(&mut s, 1.);
    op(
        &mut s,
        "set_split_edit",
        json!({"clip_id":right,"kind":"l","seconds":0.5}),
    );
    op(&mut s, "delete_clip", json!({"clip_id":right}));
    assert_eq!(s.project.find_clip(&left).unwrap().audio.tail, 0.5);
    add(&mut s, 2.);
    let req = json!({"start_frame":26,"end_frame":28,"track_ids":[a],"marker_mode":"preserve"});
    let before = serde_json::to_vec(&s.project).unwrap();
    let p = op(&mut s, "plan_linked_range_extract", req);
    assert_eq!(p["admissible"], false);
    assert!(p["blocker"].as_str().unwrap().contains("split audio edges"));
    assert_eq!(serde_json::to_vec(&s.project).unwrap(), before);
}

#[test]
fn mixed_range_extract_refuses_audible_nested_sample_before_fractional_picture_cut() {
    // NTSC record frame 2 falls at 3203.2 PCM samples and projects to
    // 3203. Existing nested sound ending at 3203.1 samples is nominally
    // earlier but includes the actual sample 3203. Moving later linked
    // sound from frame 7 (11211) back by five frames (8008) would collide.
    let wav = std::env::temp_dir().join(format!(
        "kimo-mixed-nested-sample-{}-{}.wav",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let _files = Files(vec![wav.clone()]);
    let mut pcm = vec![0f32; 2 * 48000];
    pcm[2 * 3203] = 0.25;
    pcm[2 * 3203 + 1] = -0.125;
    pcm[2 * 12000] = 0.125;
    pcm[2 * 12000 + 1] = 0.25;
    kimo_core::audio::write_wav(wav.to_str().unwrap(), &pcm).unwrap();
    let raw = std::fs::read(&wav).unwrap();
    let code = |i: usize| i16::from_le_bytes([raw[44 + 2 * i], raw[45 + 2 * i]]) as f32 / 32768.;
    let mut s = Session::new();
    op(
        &mut s,
        "project_set",
        json!({"width":64,"height":64,"fps":30000./1001.}),
    );
    let v = track(&mut s);
    let a = track(&mut s);
    mock(&mut s, "P", 30000. / 1001.);
    let aa = op(&mut s, "import_media", json!({"path":wav}))["asset_id"]
        .as_str()
        .unwrap()
        .to_owned();
    let earlier = op(
        &mut s,
        "add_audio_clip",
        json!({"track_id":a,"asset_id":aa,"start":0.,"duration":3203.1/48000.,"in_point":0.}),
    )["clip_id"]
        .as_str()
        .unwrap()
        .to_owned();
    let nested = op(&mut s, "group_clips", json!({"clip_ids":[earlier]}))["clip_id"]
        .as_str()
        .unwrap()
        .to_owned();
    // Author on record frame five (exact picture/PCM alignment) and
    // move the persistent group by two frames. Directly linking already
    // rounded sound at frame seven instead stores its ideal start one
    // tick before the cut; the preexisting nominal group-boundary guard
    // would refuse before the actual nested-sample guard is exercised.
    let (g, _, _) = pair(&mut s, &v, &a, "P", &aa, 30000, 1001, 5, 10, 0, 12000);
    edit(&mut s, &g, "move", 2, "");
    let linked = op(&mut s, "inspect_av_links", json!({"group_id":g}));
    for m in linked["groups"][0]["members"].as_array().unwrap() {
        assert_eq!(m["start_tick"], 7 * 8008);
        assert_eq!(m["end_tick"], 12 * 8008);
    }
    assert!(s.project.find_clip(&nested).unwrap().duration < 2. * 1001. / 30000.);
    assert_eq!(sample(2, 30000, 1001), 3203);
    assert_eq!(sample(7, 30000, 1001) - sample(5, 30000, 1001), 3203);
    let old = kimo_core::audio::mix_strict(&s.project).unwrap();
    assert_eq!(old[2 * 3203].to_bits(), code(2 * 3203).to_bits());
    assert_eq!(old[2 * 11211].to_bits(), code(2 * 12000).to_bits());
    assert_ne!(old[2 * 3203], 0.);
    assert_ne!(old[2 * 11211], 0.);
    let req = json!({"start_frame":2,"end_frame":7,"track_ids":[v,a],"marker_mode":"preserve"});
    let before = serde_json::to_vec(&s.project).unwrap();
    let h = (s.undo.len(), s.redo.len(), s.project.next_id);
    let p = op(&mut s, "plan_linked_range_extract", req.clone());
    assert_eq!(p["admissible"], false, "{p}");
    assert!(
        p["blocker"]
            .as_str()
            .unwrap()
            .contains("earlier audible sample extent"),
        "{p}"
    );
    let mut apply = req;
    apply["expected_plan_sha256"] = p["plan_sha256"].clone();
    assert!(dispatch(&mut s, "apply_linked_range_extract", &apply)
        .unwrap_err()
        .contains("earlier audible sample extent"));
    assert_eq!(serde_json::to_vec(&s.project).unwrap(), before);
    assert_eq!((s.undo.len(), s.redo.len(), s.project.next_id), h);
    assert_eq!(sound(&mut s, &g).0, 11211);
    assert_eq!(kimo_core::audio::mix_strict(&s.project).unwrap(), old);
}

#[test]
fn mixed_range_extract_preserves_nearby_earlier_off_grid_clip_and_marker() {
    let mut s = Session::new();
    op(
        &mut s,
        "project_set",
        json!({"width":64,"height":64,"fps":24}),
    );
    let tr = track(&mut s);
    let before=op(&mut s,"add_clip",json!({"track_id":tr,"source_type":"solid","start":0,"duration":0.499999999,"color":[1,0,0]}))["clip_id"].as_str().unwrap().to_owned();
    let later = op(
        &mut s,
        "add_clip",
        json!({"track_id":tr,"source_type":"solid","start":1.5,"duration":0.5,"color":[0,1,0]}),
    )["clip_id"]
        .as_str()
        .unwrap()
        .to_owned();
    let marker = op(
        &mut s,
        "add_marker",
        json!({"time":0.499999999,"name":"Untouched earlier point"}),
    )["marker_id"]
        .as_str()
        .unwrap()
        .to_owned();
    let frozen = serde_json::to_vec(s.project.find_clip(&before).unwrap()).unwrap();
    let old_time = s.project.markers[0].time.to_bits();
    let mut q = json!({"start_frame":12,"end_frame":24,"track_ids":[tr],"marker_mode":"ripple"});
    let p = op(&mut s, "plan_linked_range_extract", q.clone());
    assert_eq!(p["admissible"], true, "{p}");
    assert_eq!(p["changes"]["moved_clips"], 1);
    assert_eq!(p["changes"]["marker_changes"], 0);
    q["expected_plan_sha256"] = p["plan_sha256"].clone();
    op(&mut s, "apply_linked_range_extract", q);
    assert_eq!(
        serde_json::to_vec(s.project.find_clip(&before).unwrap()).unwrap(),
        frozen
    );
    assert_eq!(s.project.find_clip(&later).unwrap().start, 1.);
    assert!(s
        .project
        .markers
        .iter()
        .any(|m| m.id == marker && m.time.to_bits() == old_time));
}

#[test]
fn linked_sound_edits_respect_actual_unlinked_l_tails_and_native_sample_rounding() {
    let wav = std::env::temp_dir().join(format!(
        "kimo-linked-audible-{}-{}.wav",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let _files = Files(vec![wav.clone()]);
    let mut raw_pcm = vec![0f32; 2 * 192000];
    for (i, (l, r)) in [
        (30000, (0.125, -0.0625)),
        (48000, (-0.25, 0.125)),
        (90000, (0.125, -0.25)),
        (120000, (0.25, 0.125)),
        (130000, (0.0625, -0.125)),
    ] {
        raw_pcm[2 * i] = l;
        raw_pcm[2 * i + 1] = r;
    }
    kimo_core::audio::write_wav(wav.to_str().unwrap(), &raw_pcm).unwrap();
    let bytes = std::fs::read(&wav).unwrap();
    assert_eq!(&bytes[36..40], b"data");
    assert_eq!(u16::from_le_bytes(bytes[34..36].try_into().unwrap()), 16);
    let source = bytes[44..]
        .chunks_exact(2)
        .map(|v| i16::from_le_bytes([v[0], v[1]]) as f32 / 32768.)
        .collect::<Vec<_>>();
    let oracle = |frames: usize, spans: &[(usize, usize, usize)]| {
        let mut out = vec![0f32; 2 * frames];
        for &(dst, ip, len) in spans {
            for i in 0..2 * len {
                out[2 * dst + i] += source[2 * ip + i];
            }
        }
        out
    };
    let exact = |actual: &[f32], expected: &[f32]| {
        assert_eq!(actual.len(), expected.len());
        for (i, (a, b)) in actual.iter().zip(expected).enumerate() {
            assert_eq!(a.to_bits(), b.to_bits(), "PCM {i}: {a} vs {b}");
        }
    };
    let setup = || {
        let mut s = Session::new();
        op(
            &mut s,
            "project_set",
            json!({"width":64,"height":64,"fps":24}),
        );
        let v = track(&mut s);
        let a = track(&mut s);
        mock(&mut s, "P", 24.);
        let aa = op(&mut s, "import_media", json!({"path":wav}))["asset_id"]
            .as_str()
            .unwrap()
            .to_owned();
        (s, v, a, aa)
    };
    let add = |s: &mut Session, tr: &str, asset: &str, start: f64, duration: f64, in_point: f64| {
        op(s,"add_audio_clip",json!({"track_id":tr,"asset_id":asset,"start":start,"duration":duration,"in_point":in_point}))["clip_id"].as_str().unwrap().to_owned()
    };
    let bad = |s: &mut Session, tool: &str, args: Value, needle: &str| {
        let p = serde_json::to_vec(&s.project).unwrap();
        let h = (s.undo.len(), s.redo.len(), s.project.next_id);
        let e = dispatch(s, tool, &args).unwrap_err();
        assert!(e.contains(needle), "{tool}: {e}");
        assert_eq!(serde_json::to_vec(&s.project).unwrap(), p);
        assert_eq!((s.undo.len(), s.redo.len(), s.project.next_id), h);
    };

    // An earlier ordinary picture interval ends at 1s, but its real L-cut
    // source PCM continues until 1.5s. A linked move or a duplicate into
    // that audible space must fail, not silently double-mix the tail.
    let (mut s, v, a, aa) = setup();
    let left = add(&mut s, &a, &aa, 0., 1., 0.5);
    let companion = add(&mut s, &a, &aa, 1., 1., 0.5);
    op(
        &mut s,
        "set_split_edit",
        json!({"clip_id":companion,"kind":"l","seconds":0.5}),
    );
    op(&mut s, "delete_clip", json!({"clip_id":companion}));
    assert_eq!(s.project.find_clip(&left).unwrap().audio.tail, 0.5);
    let (g, _, _) = pair(&mut s, &v, &a, "P", &aa, 24, 1, 48, 72, 0, 120000);
    let baseline = kimo_core::audio::mix_strict(&s.project).unwrap();
    exact(
        &baseline,
        &oracle(144000, &[(0, 24000, 72000), (96000, 120000, 48000)]),
    );
    assert_eq!(baseline[2 * 66000].to_bits(), source[2 * 90000].to_bits());
    bad(
        &mut s,
        "edit_linked_av",
        json!({"group_id":g,"kind":"move","delta_frames":-18}),
        "audible samples",
    );
    bad(
        &mut s,
        "duplicate_linked_av",
        json!({"group_id":g,"delta_frames":-24,"dry_run":true}),
        "audible samples",
    );
    bad(
        &mut s,
        "duplicate_linked_av",
        json!({"group_id":g,"delta_frames":-24}),
        "audible samples",
    );
    exact(
        &kimo_core::audio::mix_strict(&s.project).unwrap(),
        &baseline,
    );
    let (prev, _, _) = pair(&mut s, &v, &a, "P", &aa, 24, 1, 24, 30, 30, 36000);
    bad(
        &mut s,
        "edit_linked_av",
        json!({"group_id":prev,"kind":"ripple_tail","delta_frames":1}),
        "unlinked audible tail",
    );

    // The declared end of this clip is only 1e-10 seconds past sample
    // 48000. Ordinary flat audio floors the duration (48000 samples), while
    // its grouped/nested equivalent intentionally uses exact half-open ceil
    // placement (48001 samples). The old picture epsilon hides both cases;
    // only the true nested extra sample must block the linked move.
    for nested in [false, true] {
        let (mut s, v, a, aa) = setup();
        let short = add(&mut s, &a, &aa, 0., 1. + 1e-10, 0.);
        if nested {
            op(&mut s, "group_clips", json!({"clip_ids":[short]}));
        }
        let (g, _, _) = pair(&mut s, &v, &a, "P", &aa, 24, 1, 48, 72, 0, 120000);
        let before = kimo_core::audio::mix_strict(&s.project).unwrap();
        let len = if nested { 48001 } else { 48000 };
        exact(
            &before,
            &oracle(144000, &[(0, 0, len), (96000, 120000, 48000)]),
        );
        if nested {
            assert_eq!(before[2 * 48000].to_bits(), source[2 * 48000].to_bits());
            bad(
                &mut s,
                "edit_linked_av",
                json!({"group_id":g,"kind":"move","delta_frames":-24}),
                "audible samples",
            );
            exact(&kimo_core::audio::mix_strict(&s.project).unwrap(), &before);
        } else {
            assert_eq!(before[2 * 48000], 0.);
            op(
                &mut s,
                "edit_linked_av",
                json!({"group_id":g,"kind":"move","delta_frames":-24}),
            );
            let after = kimo_core::audio::mix_strict(&s.project).unwrap();
            exact(
                &after,
                &oracle(96000, &[(0, 0, 48000), (48000, 120000, 48000)]),
            );
        }
    }
}
