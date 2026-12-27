//! Engine-facing dailies regressions, no synthetic render stand-in:
//! separate PCM recorders, phase offsets smaller than 5ms, inverted polarity,
//! native sample-rate conversion, a decoy, embedded camera TC and fixed audio.
use kimo_core::{
    audio,
    commands::{dispatch, Session},
    model::Project,
};
use serde_json::{json, Value};
use std::{
    path::{Path, PathBuf},
    process::Command,
};

struct Fixture(PathBuf);
impl Fixture {
    fn new() -> Self {
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT: AtomicU64 = AtomicU64::new(0);
        // Windows can return the same wall-time tick for concurrent tests.
        // Reserve this fixture's directory atomically and never reuse or
        // delete another test/process's preexisting directory.
        let epoch = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        loop {
            let serial = NEXT.fetch_add(1, Ordering::Relaxed);
            let p = std::env::temp_dir().join(format!(
                "kimo-dailies-{}-{epoch}-{serial}",
                std::process::id(),
            ));
            match std::fs::create_dir(&p) {
                Ok(()) => return Self(p),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => panic!("reserve dailies fixture {}: {e}", p.display()),
            }
        }
    }
    fn path(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
#[test]
fn concurrent_fixture_directories_are_distinct_and_owned() {
    let fixtures = std::thread::scope(|scope| {
        (0..16)
            .map(|_| scope.spawn(Fixture::new))
            .collect::<Vec<_>>()
            .into_iter()
            .map(|worker| worker.join().unwrap())
            .collect::<Vec<_>>()
    });
    let paths = fixtures
        .iter()
        .map(|f| f.0.clone())
        .collect::<std::collections::BTreeSet<_>>();
    assert_eq!(paths.len(), fixtures.len());
    assert!(paths.iter().all(|p| p.is_dir()));
    drop(fixtures);
    assert!(paths.iter().all(|p| !p.exists()));
}
fn call(s: &mut Session, n: &str, v: Value) -> Value {
    dispatch(s, n, &v).unwrap_or_else(|e| panic!("{n}: {e}"))
}
fn add(s: &mut Session, path: &Path, in_point: f64, duration: f64) -> String {
    let asset = call(s, "import_media", json!({"path":path}))["asset_id"].clone();
    let tr = call(s, "add_track", json!({}))["track_id"].clone();
    call(s,"add_clip",json!({"track_id":tr,"source_type":"media","asset_id":asset,"start":2.,"in_point":in_point,"duration":duration}))["clip_id"].as_str().unwrap().into()
}
fn signal(n: usize, seed: u32) -> Vec<f32> {
    let mut rng = seed;
    let mut s = [0f32; 9];
    (0..n)
        .map(|i| {
            rng ^= rng << 13;
            rng ^= rng >> 17;
            rng ^= rng << 5;
            s[i % 9] = rng as f32 / u32::MAX as f32 - 0.5;
            // band-limit enough for the 24kHz recorder, but retain a genuine
            // unique sample waveform (no identical envelope blocks).
            (s.iter().sum::<f32>() / 9.) * 0.5
        })
        .collect()
}
fn write(path: &Path, s: &[f32], gain: f32) {
    let pcm: Vec<f32> = s.iter().flat_map(|&v| [v * gain, -v * gain]).collect();
    audio::write_wav(path.to_str().unwrap(), &pcm).unwrap();
}
fn ff(cmd: &mut Command) {
    let res = cmd.output().expect("ffmpeg on PATH");
    assert!(
        res.status.success(),
        "{}",
        String::from_utf8_lossy(&res.stderr)
    );
}

#[test]
fn measured_samples_multiple_recorders_and_fixed_audio_survive_frame_cuts() {
    let f = Fixture::new();
    let wave = signal(200000, 0x12345678);
    let a = f.path("A.wav");
    write(&a, &wave[1000..], 1.);
    let b = f.path("B.wav");
    write(&b, &wave[1931..], -0.55); // +931 samples
    let tmp = f.path("c48.wav");
    let c = f.path("C24.wav");
    write(&tmp, &wave[200..], 0.75); // -800 samples
    ff(Command::new("ffmpeg")
        .args(["-v", "error", "-nostdin", "-i"])
        .arg(&tmp)
        .args(["-ar", "24000", "-c:a", "pcm_s16le"])
        .arg(&c));
    let mut s = Session::new();
    call(
        &mut s,
        "project_set",
        json!({"fps":24,"width":64,"height":48}),
    );
    let ids = vec![
        add(&mut s, &a, 0., 3.),
        add(&mut s, &b, 0., 3.),
        add(&mut s, &c, 0., 3.),
    ];
    let before = serde_json::to_vec(&s.project).unwrap();
    let params = json!({"clip_ids":ids,"by":"audio","window":2.,"max_offset":0.1,"min_correlation":0.70,"channels":[0,0,0],"dry_run":true});
    let undo = s.undo.len();
    let redo = s.redo.len();
    let plan = call(&mut s, "sync_clips", params.clone());
    assert_eq!(
        (s.undo.len(), s.redo.len()),
        (undo, redo),
        "dry run must not touch edit history"
    );
    assert_eq!(
        before,
        serde_json::to_vec(&s.project).unwrap(),
        "preview modified the timeline"
    );
    for (k, expected) in [(1, 931), (2, -800)] {
        assert_eq!(plan["evidence"][k]["offset_samples"], expected);
        assert!(
            plan["evidence"][k]["local_offsets_samples"]
                .as_array()
                .unwrap()
                .len()
                >= 2
        );
    }
    assert_eq!(plan["evidence"][1]["polarity"], -1);
    let mut apply = params;
    apply["dry_run"] = json!(false);
    let result = call(&mut s, "sync_clips", apply);
    assert_eq!(result["positions"][2]["start_samples"], 96000);
    assert_eq!(result["positions"][0]["start_samples"], 96800);
    assert_eq!(result["positions"][1]["start_samples"], 97731);
    let group = call(
        &mut s,
        "add_multicam",
        json!({"angles":ids,"audio_angle":0}),
    );
    let id = group["multicam_id"].as_str().unwrap().to_owned();
    // Common coverage starts at the first project tick after the largest
    // measured sample-domain start (97731), not its nearest earlier frame.
    assert_eq!(group["first_picture_frame"], 49);
    let g = s.project.editorial.multicams[&id].clone();
    assert_eq!(
        g.angles.iter().map(|c| &c.id).collect::<Vec<_>>(),
        ids.iter().collect::<Vec<_>>()
    );
    let pre = s
        .project
        .tracks
        .iter()
        .find(|t| t.id == g.track_id)
        .unwrap()
        .clips
        .clone();
    let fixed = pre.last().unwrap().id.clone();
    let pre_pcm = audio::mix_strict(&s.project).unwrap();
    let r = call(
        &mut s,
        "switch_angle",
        json!({"multicam_id":id,"t":3.017,"angle":1}),
    );
    assert_eq!(r["picture_frame"], 72);
    let tr = s
        .project
        .tracks
        .iter()
        .find(|t| t.id == g.track_id)
        .unwrap();
    assert_eq!(
        tr.clips[0].id, pre[0].id,
        "unchanged span start keeps its identity"
    );
    assert_eq!(
        tr.clips.last().unwrap().id,
        fixed,
        "the audio strip keeps its identity"
    );
    assert_eq!(
        pre_pcm,
        audio::mix_strict(&s.project).unwrap(),
        "camera switching cannot perturb the sound"
    );
    let persisted = serde_json::to_vec(&s.project).unwrap();
    let saved: Project = serde_json::from_slice(&persisted).unwrap();
    // Exact authored numeric identity is required; a tolerance or rounding
    // here could silently discard real edits and invalidate switch keys.
    assert_eq!(
        persisted,
        serde_json::to_vec(&saved).unwrap(),
        "loading an untouched cut must not change its persisted identity"
    );
    let previous_ids = tr.clips.iter().map(|c| c.id.clone()).collect::<Vec<_>>();
    s.project = saved;
    let r = call(
        &mut s,
        "switch_angle",
        json!({"multicam_id":id,"t":3.5,"angle":2}),
    );
    assert_eq!(r["picture_frame"], 84);
    let tr = s
        .project
        .tracks
        .iter()
        .find(|t| t.id == g.track_id)
        .unwrap();
    assert_eq!(tr.clips[0].id, previous_ids[0]);
    assert_eq!(tr.clips[1].id, previous_ids[1]);
    assert_eq!(tr.clips.last().unwrap().id, fixed);
    assert_eq!(pre_pcm, audio::mix_strict(&s.project).unwrap());
    // Refuse replacing a manually edited generated track, even when its
    // edit is too small to distinguish with a lossy numeric tolerance.
    let tr = s
        .project
        .tracks
        .iter()
        .find(|t| t.id == g.track_id)
        .unwrap();
    let first = tr.clips[0].id.clone();
    let duration = s.project.find_clip_mut(&first).unwrap();
    duration.duration = f64::from_bits(duration.duration.to_bits() - 1);
    let before = serde_json::to_vec(&s.project).unwrap();
    let err = dispatch(
        &mut s,
        "switch_angle",
        &json!({"multicam_id":id,"t":4.,"angle":0}),
    )
    .unwrap_err();
    assert!(err.contains("manually edited"), "{err}");
    assert_eq!(before, serde_json::to_vec(&s.project).unwrap());
}

#[test]
fn decoy_and_ambiguous_repeat_do_not_move_any_clip() {
    let f = Fixture::new();
    let a = f.path("ref.wav");
    let b = f.path("good.wav");
    let bad = f.path("decoy.wav");
    let wave = signal(180000, 12345);
    write(&a, &wave, 1.);
    write(&b, &wave[57..], 0.4);
    write(&bad, &signal(180000, 8271), 1.);
    let mut s = Session::new();
    let ids = vec![
        add(&mut s, &a, 0., 2.),
        add(&mut s, &b, 0., 2.),
        add(&mut s, &bad, 0., 2.),
    ];
    let before = serde_json::to_vec(&s.project).unwrap();
    assert!(dispatch(
        &mut s,
        "sync_clips",
        &json!({"clip_ids":ids,"by":"audio","window":2.,"max_offset":0.1})
    )
    .is_err());
    assert_eq!(before, serde_json::to_vec(&s.project).unwrap());
    let path = f.path("periodic.wav");
    let rep = (0..180000).map(|i| wave[i % 1379]).collect::<Vec<_>>();
    write(&path, &rep, 1.);
    let ids = vec![add(&mut s, &path, 0., 2.), add(&mut s, &path, 0., 2.)];
    let before = serde_json::to_vec(&s.project).unwrap();
    let err = dispatch(
        &mut s,
        "sync_clips",
        &json!({"clip_ids":ids,"by":"audio","window":1.,"max_offset":0.1}),
    )
    .unwrap_err();
    assert!(err.contains("ambiguous"), "{err}");
    assert_eq!(before, serde_json::to_vec(&s.project).unwrap());
}

#[test]
fn embedded_camera_timecodes_use_each_recorded_clock_and_trim_in() {
    let f = Fixture::new();
    let a = f.path("24.mp4");
    let b = f.path("25.mp4");
    for (name, fps, tc) in [(&a, "24", "01:00:00:02"), (&b, "25", "01:00:00:05")] {
        ff(Command::new("ffmpeg")
            .args([
                "-v",
                "error",
                "-nostdin",
                "-f",
                "lavfi",
                "-i",
                &format!("testsrc2=s=64x48:r={fps}:d=2"),
                "-c:v",
                "libx264",
                "-threads",
                "1",
                "-timecode",
                tc,
            ])
            .arg(name));
    }
    let mut s = Session::new();
    let ids = vec![add(&mut s, &a, 0.125, 1.), add(&mut s, &b, 0.04, 1.)];
    let r = call(
        &mut s,
        "sync_clips",
        json!({"clip_ids":ids,"by":"recorded_timecode"}),
    );
    let delta = 0.2 + 0.04 - 2. / 24. - 0.125;
    assert!((r["offsets_seconds"][1].as_f64().unwrap() - delta).abs() < 1e-9);
    assert_eq!(r["evidence"][0]["rate"], 24.);
    assert_eq!(r["evidence"][1]["rate"], 25.);
    assert_eq!(
        r["positions"][1]["start_samples"].as_i64().unwrap()
            - r["positions"][0]["start_samples"].as_i64().unwrap(),
        (delta * 48000.).round() as i64
    );
}

#[test]
fn real_two_camera_picture_cuts_use_frame_grid_with_external_recorder() {
    let f = Fixture::new();
    let red = f.path("red.mp4");
    let blue = f.path("blue.mp4");
    let sound = f.path("production.wav");
    for (path, color) in [(&red, "red"), (&blue, "blue")] {
        ff(Command::new("ffmpeg")
            .args([
                "-v",
                "error",
                "-nostdin",
                "-f",
                "lavfi",
                "-i",
                &format!("color={color}:s=64x48:r=24:d=3"),
                "-c:v",
                "libx264",
                "-threads",
                "1",
            ])
            .arg(path));
    }
    write(&sound, &signal(160000, 17), 0.65);
    let mut s = Session::new();
    call(
        &mut s,
        "project_set",
        json!({"fps":24,"width":64,"height":48,"render_quality":"legacy"}),
    );
    let ids = vec![
        add(&mut s, &red, 0., 2.5),
        add(&mut s, &blue, 0., 2.5),
        add(&mut s, &sound, 0., 2.5),
    ];
    call(
        &mut s,
        "sync_clips",
        json!({"clip_ids":ids,"by":"timecode","fps":24,"timecodes":["00:00:00:00","00:00:00:01","00:00:00:00"]}),
    );
    let g = call(
        &mut s,
        "add_multicam",
        json!({"angles":ids,"audio_angle":2}),
    );
    let id = g["multicam_id"].as_str().unwrap();
    let pcm = audio::mix_strict(&s.project).unwrap();
    assert!(pcm.iter().any(|x| x.abs() > 0.01));
    let switch = call(
        &mut s,
        "switch_angle",
        json!({"multicam_id":id,"t":3.011,"angle":1}),
    );
    assert_eq!(switch["picture_frame"], 72);
    for (i, is_blue) in [(71, false), (72, true), (73, true)] {
        let t = i as f64 / 24.;
        let mut cache = kimo_core::render::Cache::new();
        kimo_core::render::prepare_original_scrub_frame(&s.project, &mut cache, t).unwrap();
        let image = kimo_core::render::export_frame_rgba8(&s.project, t, &cache).unwrap();
        assert!(
            if is_blue {
                image[2] > 240 && image[0] < 15
            } else {
                image[0] > 240 && image[2] < 15
            },
            "frame {i}: {:?}",
            &image[..4]
        );
    }
    assert_eq!(pcm, audio::mix_strict(&s.project).unwrap());
    assert!(dispatch(
        &mut s,
        "switch_angle",
        &json!({"multicam_id":id,"t":3.5,"angle":2})
    )
    .is_err());
    call(&mut s, "flatten_multicam", json!({"multicam_id":id}));
    assert_eq!(pcm, audio::mix_strict(&s.project).unwrap());
}
