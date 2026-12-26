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
    for _ in 0..5 {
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
}
