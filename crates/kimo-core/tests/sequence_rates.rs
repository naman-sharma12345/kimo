//! Exact independent picture cadence and uninterrupted 48 kHz source clock.
//! Real lossless frame ordinals and signed stereo PCM, not placeholder assets.
use kimo_core::{
    commands::{dispatch, Session},
    render,
};
use serde_json::{json, Value};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    process::Command,
};

const ROOT: f64 = 30000. / 1001.;
fn t(frame: usize) -> f64 {
    frame as f64 * 1001. / 30000.
}
fn op(s: &mut Session, n: &str, a: Value) -> Value {
    dispatch(s, n, &a).unwrap_or_else(|e| panic!("{n}: {e}"))
}
fn id(v: &Value, k: &str) -> String {
    v[k].as_str().unwrap().to_owned()
}
fn session(fps: f64) -> Session {
    let mut s = Session::new();
    op(
        &mut s,
        "project_set",
        json!({"width":64,"height":64,"fps":fps,"render_quality":"current","auto_motion_blur":0}),
    );
    s
}
fn track(s: &mut Session) -> String {
    id(&op(s, "add_track", json!({})), "track_id")
}
fn bad(s: &mut Session, n: &str, a: Value, needle: &str) {
    let p = serde_json::to_vec(&s.project).unwrap();
    let h = (s.undo.len(), s.redo.len(), s.project.next_id);
    let e = dispatch(s, n, &a).expect_err(n);
    assert!(e.contains(needle), "{n}: {e}");
    assert_eq!(p, serde_json::to_vec(&s.project).unwrap());
    assert_eq!(h, (s.undo.len(), s.redo.len(), s.project.next_id));
}
struct Temp(PathBuf);
impl Temp {
    fn new() -> Self {
        let d = std::env::temp_dir().join(format!(
            "kimo-sequence-rate-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&d).unwrap();
        Self(d)
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
fn originals(d: &Temp) -> (PathBuf, PathBuf, Vec<f32>) {
    let raw = d.0.join("ordinals.rgb");
    let video = d.0.join("ordinals.nut");
    let audio = d.0.join("continuous.wav");
    let mut f = fs::File::create(&raw).unwrap();
    // Every full frame has an independently distinctive asymmetric pattern.
    for i in 0..50u8 {
        for x in 0..64u8 {
            for _ in 0..64 {
                f.write_all(&[i * 4, 3 + x, 251 - i * 4]).unwrap();
            }
        }
    }
    drop(f);
    assert!(Command::new("ffmpeg")
        .args([
            "-v", "error", "-y", "-threads", "1", "-f", "rawvideo", "-pix_fmt", "rgb24", "-s",
            "64x64", "-r", "25", "-i"
        ])
        .arg(&raw)
        .args(["-c:v", "ffv1", "-threads:v", "1", "-pix_fmt", "bgr0"])
        .arg(&video)
        .status()
        .unwrap()
        .success());
    // Construct the source RIFF directly from exact signed codes; the reference
    // is not inferred from Kimo's output or a one-channel quantization ratio.
    let codes: Vec<i16> = (0..96000i32)
        .flat_map(|n| [(n % 8191 - 4095) as i16, (2000 - n % 4093) as i16])
        .collect();
    let mut wav = fs::File::create(&audio).unwrap();
    let len = codes.len() as u32 * 2;
    wav.write_all(b"RIFF").unwrap();
    wav.write_all(&(36 + len).to_le_bytes()).unwrap();
    wav.write_all(b"WAVEfmt ").unwrap();
    wav.write_all(&16u32.to_le_bytes()).unwrap();
    wav.write_all(&1u16.to_le_bytes()).unwrap();
    wav.write_all(&2u16.to_le_bytes()).unwrap();
    wav.write_all(&48000u32.to_le_bytes()).unwrap();
    wav.write_all(&192000u32.to_le_bytes()).unwrap();
    wav.write_all(&4u16.to_le_bytes()).unwrap();
    wav.write_all(&16u16.to_le_bytes()).unwrap();
    wav.write_all(b"data").unwrap();
    wav.write_all(&len.to_le_bytes()).unwrap();
    for c in &codes {
        wav.write_all(&c.to_le_bytes()).unwrap();
    }
    (
        video,
        audio,
        codes.into_iter().map(|x| x as f32 / 32768.).collect(),
    )
}
fn import(s: &mut Session, p: &Path) -> String {
    id(&op(s, "import_media", json!({"path":p})), "asset_id")
}
fn source(s: &mut Session, name: &str, fps: f64, vid: &str, pcm: &str) -> String {
    let q = op(
        s,
        "create_sequence_source",
        json!({"name":name,"fps":fps,"track_count":2}),
    );
    let seq = id(&q, "sequence_id");
    let edited = op(
        s,
        "edit_sequence_source",
        json!({"sequence_id":seq,"expected_revision":1,"edits":[
            {"tool":"add_clip","args":{"track_id":q["track_ids"][0],"source_type":"media","asset_id":vid,"start":0,"duration":2}},
            {"tool":"add_clip","args":{"track_id":q["track_ids"][1],"source_type":"media","asset_id":pcm,"start":0,"duration":2}}
        ]}),
    );
    op(
        s,
        "edit_sequence_source",
        // The canonical editor accepts ordinary imported-media placement.
        // A native audio-only WAV has no picture; explicitly hide its layer
        // and independently mute the picture source, not the sound source.
        json!({"sequence_id":seq,"expected_revision":2,"edits":[
            {"tool":"set_audio","args":{"clip_id":edited["results"][0]["clip_id"],"mute":true}},
            {"tool":"set_property","args":{"clip_id":edited["results"][1]["clip_id"],"property":"opacity","value":0}}
        ]}),
    );
    seq
}
fn reference(video: &Path, fps: usize, count: usize) -> Vec<Vec<f32>> {
    let mut s = session(fps as f64);
    let asset = import(&mut s, video);
    let tr = track(&mut s);
    op(
        &mut s,
        "add_clip",
        json!({"track_id":tr,"source_type":"media","asset_id":asset,"start":0,"duration":2}),
    );
    render::prepare_range(
        &s.project,
        &mut s.cache,
        0.,
        (count - 1) as f64 / fps as f64,
    )
    .unwrap();
    (0..count)
        .map(|i| {
            render::render_frame(&s.project, i as f64 / fps as f64, &s.cache)
                .unwrap()
                .d
        })
        .collect()
}
fn exact_pcm(s: &Session, source: &[f32]) {
    let actual = kimo_core::audio::mix_strict(&s.project).unwrap();
    // NTSC frame five = exactly 8008 ticks of the 48k clock. Every
    // sample survives in its independently computed destination window.
    let mut expected = vec![0f32; 2 * (45 * 8008 / 5)];
    for (dst, src, n) in [(8008, 9600, 32032), (48048, 24000, 24024)] {
        expected[2 * dst..2 * (dst + n)].copy_from_slice(&source[2 * src..2 * (src + n)]);
    }
    assert_eq!(actual.len(), expected.len());
    for (i, (a, b)) in actual.iter().zip(expected).enumerate() {
        assert_eq!(a.to_bits(), b.to_bits(), "PCM sample {i}: {a} != {b}");
    }
}
fn exact_picture(s: &mut Session, refs: [&[Vec<f32>]; 2]) {
    // One broad prepared window intentionally contains both authored rates
    // of exactly the same shared media and otherwise identical clip geometry.
    // A cache keyed only by asset/in/duration would alias their decoded grids.
    render::prepare_range(&s.project, &mut s.cache, t(5), t(44)).unwrap();
    for (start, count, rate, source_frame, r) in
        [(5, 20, 25, 5, refs[0]), (30, 15, 24, 12, refs[1])]
    {
        for k in 0..count {
            let native = source_frame + (k * 1001 * rate / 30000);
            let f = render::render_frame(&s.project, t(start + k), &s.cache).unwrap();
            assert_eq!(
                f.d,
                r[native],
                "record frame {} must hold authored {}fps frame {}",
                start + k,
                rate,
                native
            );
        }
    }
    // Nonsequential window preparation is the same native presentation clock.
    for (record, native, r) in [
        (44, 12 + 14 * 1001 * 24 / 30000, refs[1]),
        (6, 5 + 1001 * 25 / 30000, refs[0]),
        (24, 5 + 19 * 1001 * 25 / 30000, refs[0]),
    ] {
        render::prepare_range(&s.project, &mut s.cache, t(record), t(record)).unwrap();
        assert_eq!(
            render::render_frame(&s.project, t(record), &s.cache)
                .unwrap()
                .d,
            r[native]
        );
    }
}
#[test]
fn mixed_native_sequences_keep_picture_cadence_and_continuous_ntsc_pcm() {
    let d = Temp::new();
    let (video, audio, pcm) = originals(&d);
    let a = reference(&video, 25, 25);
    let b = reference(&video, 24, 25);
    assert_ne!(
        a[5], a[6],
        "ordinal source must distinguish adjacent frames"
    );
    let mut s = session(ROOT);
    let vid = import(&mut s, &video);
    let aud = import(&mut s, &audio);
    let tr = track(&mut s);
    bad(
        &mut s,
        "create_sequence_source",
        json!({"name":"rounded","fps":23.98}),
        "exact integer or NTSC",
    );
    let q = source(&mut s, "25 fps master", 25., &vid, &aud);
    let r = source(&mut s, "24 fps master", 24., &vid, &aud);
    let inst = id(
        &op(
            &mut s,
            "place_sequence_instance",
            json!({"sequence_id":q,"track_id":tr,"start":t(5),"duration":t(20),"source_in":0.2}),
        ),
        "clip_id",
    );
    op(
        &mut s,
        "place_sequence_instance",
        json!({"sequence_id":r,"track_id":tr,"start":t(30),"duration":t(15),"source_in":0.5}),
    );
    exact_picture(&mut s, [&a, &b]);
    exact_pcm(&s, &pcm);
    // A short scrub at authored ordinal 5 must not supply that stale
    // source picture to a later record frame in the same mixed instance.
    let mut short = render::Cache::new();
    render::prepare_original_scrub_frame(&s.project, &mut short, t(5)).unwrap();
    let e = render::render_frame(&s.project, t(24), &short)
        .err()
        .expect("independent source must not substitute the previous buffer's edge");
    assert!(
        e.contains("independently rated source frame"),
        "actual rejected source ordinal: {e}"
    );
    // Even zero layer opacity must not hide an unavailable independent
    // source behind the compositor's ordinary transparent-pixel arithmetic.
    let mut hidden = s.project.clone();
    hidden
        .find_clip_mut(&inst)
        .unwrap()
        .props
        .get_mut("opacity")
        .unwrap()
        .base = 0.;
    let e = render::render_frame(&hidden, t(24), &short)
        .err()
        .expect("zero opacity cannot erase a native source error");
    assert!(e.contains("independently rated source frame"), "{e}");
    bad(
        &mut s,
        "replace_sequence_instance",
        json!({"clip_id":inst,"sequence_id":r}),
        "allow_cross_rate",
    );
    bad(
        &mut s,
        "plan_sequence_conform",
        json!({"mappings":[{"old_sequence_id":q,"new_sequence_id":r}]}),
        "allow_cross_rate",
    );
    let plan = op(
        &mut s,
        "plan_sequence_conform",
        json!({"mappings":[{"old_sequence_id":q,"new_sequence_id":r}],"allow_cross_rate":true}),
    );
    assert_eq!(plan["usages"][0]["cadence_change"], json!([25., 24.]));
    assert_eq!(plan["admissible"], true);
    bad(
        &mut s,
        "detach_sequence_instance",
        json!({"clip_id":inst}),
        "authored cadence",
    );
    bad(&mut s, "project_set", json!({"fps":25}), "frame rate");
    let file = d.0.join("mixed.kimo");
    op(&mut s, "save_project", json!({"path":file}));
    let mut raw: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    assert_eq!(raw["kimo"]["schema_version"], 16);
    let mut loaded = Session::new();
    op(&mut loaded, "load_project", json!({"path":file}));
    exact_picture(&mut loaded, [&a, &b]);
    exact_pcm(&loaded, &pcm);
    raw["kimo"]["schema_version"] = json!(15);
    let old = d.0.join("misdeclared.kimo");
    fs::write(&old, serde_json::to_vec(&raw).unwrap()).unwrap();
    bad(
        &mut loaded,
        "load_project",
        json!({"path":old}),
        "schema_version 16",
    );
    // Import into another exact rate requires an explicit rate agreement even
    // though source canvas, assets, geometry and time units are identical.
    let mut dst = session(30.);
    bad(
        &mut dst,
        "import_sequence_source",
        json!({"path":file,"sequence_id":q}),
        "allow_cross_rate",
    );
    let copied = op(
        &mut dst,
        "import_sequence_source",
        json!({"path":file,"sequence_id":q,"allow_cross_rate":true}),
    );
    let copied = id(&copied, "sequence_id");
    assert_eq!(dst.project.editorial.sequences[&copied].fps, 25.);

    // A wrapper authored at the record rate still contains its child's
    // independent cadence; its own legacy/same-rate source path cannot
    // turn the child's exact-window error into transparent pixels.
    let outer = op(
        &mut s,
        "create_sequence_source",
        json!({"name":"same-rate enclosing source"}),
    );
    let parent = id(&outer, "sequence_id");
    op(
        &mut s,
        "place_sequence_instance",
        json!({"sequence_id":q,"parent_sequence_id":parent,"track_id":outer["track_ids"][0],"start":0.,"duration":t(20),"source_in":0.2}),
    );
    op(
        &mut s,
        "place_sequence_instance",
        json!({"sequence_id":parent,"track_id":tr,"start":t(60),"duration":t(20)}),
    );
    let mut enclosing = render::Cache::new();
    render::prepare_original_scrub_frame(&s.project, &mut enclosing, t(60)).unwrap();
    assert_eq!(
        render::render_frame(&s.project, t(60), &enclosing)
            .unwrap()
            .d,
        a[5]
    );
    let e = render::render_frame(&s.project, t(79), &enclosing)
        .err()
        .expect("same-rate enclosing source must propagate the child's missing native ordinal");
    assert!(e.contains("independently rated source frame"), "{e}");
}

/// A mathematically exact parent frame can be just below an integer
/// authored-source tick after subtracting two hour-scale f64 times.
/// Rendering must not hold the preceding picture at that boundary.
#[test]
fn mixed_rate_hold_does_not_lose_an_exact_frame_at_hour_mark() {
    let mut s = session(ROOT);
    let q = op(
        &mut s,
        "create_sequence_source",
        json!({"name":"24fps frame latch","fps":24}),
    );
    let seq = id(&q, "sequence_id");
    let boundary = 1006f64 / 24.;
    op(
        &mut s,
        "edit_sequence_source",
        json!({"sequence_id":seq,"expected_revision":1,"edits":[
            {"tool":"add_clip","args":{"track_id":q["track_ids"][0],"source_type":"solid","color":[1,0,0],"start":0.,"duration":boundary}},
            {"tool":"add_clip","args":{"track_id":q["track_ids"][0],"source_type":"solid","color":[0,0,1],"start":boundary,"duration":1.}}
        ]}),
    );
    let tr = track(&mut s);
    let start = 107803usize;
    let record = start + 1250;
    // Independent integer oracle: 1250 NTSC ticks exactly consume
    // 1001 authored frames at 24 Hz, then the five-frame source in.
    assert_eq!((1250 * 1001 * 24) / 30000 + 5, 1006);
    let naive = (5. / 24. + (t(record) - t(start))) * 24.;
    assert!(
        naive < 1006. && 1006. - naive > 4. * f64::EPSILON * 1006.,
        "fixture must expose cancellation"
    );
    op(
        &mut s,
        "place_sequence_instance",
        json!({"sequence_id":seq,"track_id":tr,"start":t(start),"source_in":5./24.,"duration":42.5}),
    );
    for (when, want) in [
        (t(record) - 1e-6, [1., 0., 0., 1.]),
        (t(record), [0., 0., 1., 1.]),
        (t(record) + 1e-6, [0., 0., 1., 1.]),
    ] {
        render::prepare_range(&s.project, &mut s.cache, when, when).unwrap();
        let f = render::render_frame(&s.project, when, &s.cache).unwrap();
        assert_eq!(f.d[..4], want, "held frame at {when:.12}");
    }
}
