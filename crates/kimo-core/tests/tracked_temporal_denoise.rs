//! Real lossless compressed-video temporal checkout: actual adjacent decoded
//! frames, no synthetic flow input to timeline effect, independent noiseless
//! moving texture oracle, scene-cut and explicit unsupported path checks.
use kimo_core::{
    commands::{dispatch, Session},
    effects::Frame,
    render,
};
use serde_json::{json, Value};
use std::{
    io::Write,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::atomic::{AtomicU64, Ordering},
};
const W: usize = 80;
const H: usize = 64;
struct Temp(PathBuf);
impl Temp {
    fn new() -> Self {
        static N: AtomicU64 = AtomicU64::new(0);
        let p = std::env::temp_dir().join(format!(
            "kimo-tracked-denoise-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir(&p).unwrap();
        Self(p)
    }
    fn file(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
fn call(s: &mut Session, n: &str, a: Value) -> Value {
    dispatch(s, n, &a).unwrap_or_else(|e| panic!("{n}: {e}"))
}
fn truth(x: f64, y: f64) -> f64 {
    0.4 + 0.14 * (x * 0.27).sin() + 0.12 * (y * 0.31).cos() + 0.08 * (x * 0.22 + y * 0.17).sin()
}
fn source(path: &Path, cut: bool) {
    let mut input = Vec::new();
    for frame in 0..5usize {
        for y in 0..H {
            for x in 0..W {
                let i = y * W + x;
                let mut r = (i as u32).wrapping_mul(0x9e3779b9)
                    ^ (11u32 + frame as u32 * 6).wrapping_mul(0x85ebca6b);
                r ^= r >> 16;
                r = r.wrapping_mul(0x7feb352d);
                r ^= r >> 15;
                let n = (f64::from(r & 0xffff) / 65535. - 0.5) * 0.036;
                let v = if cut {
                    if frame == 2 {
                        0.15 + 0.1 * truth(x as f64, y as f64) + n
                    } else {
                        0.95
                    }
                } else {
                    truth(x as f64 - (frame as f64 - 2.) * 2., y as f64) + n
                };
                let sample = (v.clamp(0., 1.) * 255.).round() as u8;
                input.extend_from_slice(&[sample, sample, sample, 255]);
            }
        }
    }
    let mut p = Command::new("ffmpeg")
        .args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-nostdin",
            "-y",
            "-f",
            "rawvideo",
            "-pixel_format",
            "rgba",
            "-video_size",
            "80x64",
            "-framerate",
            "24",
            "-i",
            "pipe:0",
            "-an",
            "-c:v",
            "ffv1",
            "-pix_fmt",
            "bgra",
            "-threads",
            "1",
        ])
        .arg(path)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    p.stdin.take().unwrap().write_all(&input).unwrap();
    let out = p.wait_with_output().unwrap();
    assert!(
        out.status.success(),
        "FFV1 fixture: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}
fn setup(path: &Path) -> (Session, Value) {
    let mut s = Session::new();
    call(
        &mut s,
        "project_set",
        json!({"width":W,"height":H,"fps":24,"render_quality":"current"}),
    );
    call(
        &mut s,
        "set_color_pipeline",
        json!({"settings":{"enabled":true,"input_gamut":0,"input_transfer":0,"working_gamut":0}}),
    );
    let a = call(&mut s, "import_media", json!({"path":path}))["asset_id"].clone();
    let t = call(&mut s, "add_track", json!({}))["track_id"].clone();
    let c = call(
        &mut s,
        "add_clip",
        json!({"track_id":t,"asset_id":a,"source_type":"media","start":0,"duration":5.0/24.0}),
    )["clip_id"]
        .clone();
    (s, c)
}
fn frame(s: &mut Session, t: f64) -> Frame {
    render::prepare_at(&s.project, &mut s.cache, Some(t)).unwrap();
    render::render_frame_opts(&s.project, t, &s.cache, true).unwrap()
}
fn mse(f: &Frame) -> f64 {
    let (mut sum, mut n) = (0., 0);
    for y in 10..H - 10 {
        for x in 12..W - 12 {
            let i = (y * W + x) * 4;
            let e = f64::from(f.d[i]) - truth(x as f64, y as f64);
            sum += e * e;
            n += 1;
        }
    }
    sum / n as f64
}
fn effect(c: &Value, amount: f64) -> Value {
    json!({"clip_id":c,"kind":"tracked_temporal_denoise","params":{"amount":amount,"noise_floor":0.025,
        "relative_noise":0.08,"fb_tolerance":2.0,"max_motion":16.0,"alpha_tolerance":0.1,"quality":4}})
}
#[test]
fn actual_decoded_moving_texture_noise_decreases_and_zero_amount_is_identity() {
    let d = Temp::new();
    let src = d.file("tracked-lossless.mkv");
    source(&src, false);
    let (mut s, c) = setup(&src);
    let t = 2. / 24.;
    let before = frame(&mut s, t);
    let baseline = mse(&before);
    let fx = call(&mut s, "add_effect", effect(&c, 0.))["effect_id"].clone();
    assert_eq!(
        frame(&mut s, t).d,
        before.d,
        "amount zero must not alter decoded source"
    );
    call(&mut s, "remove_effect", json!({"clip_id":c,"effect_id":fx}));
    call(&mut s, "add_effect", effect(&c, 1.));
    let after = frame(&mut s, t);
    let filtered = mse(&after);
    assert_ne!(after.d, before.d);
    assert!(
        filtered < 0.9 * baseline,
        "actual tracked temporal MSE {filtered} vs raw {baseline}"
    );
    assert!(before
        .d
        .chunks_exact(4)
        .zip(after.d.chunks_exact(4))
        .all(|(a, b)| a[3].to_bits() == b[3].to_bits()));
    for edge in [0., 4. / 24.] {
        let f = frame(&mut s, edge);
        assert!(f.d.iter().all(|v| v.is_finite()));
    }
}
#[test]
fn actual_adjacent_unrelated_frames_do_not_bleed_across_hard_cut() {
    let d = Temp::new();
    let src = d.file("cut-lossless.mkv");
    source(&src, true);
    let (mut s, c) = setup(&src);
    let t = 2. / 24.;
    let before = frame(&mut s, t);
    call(&mut s, "add_effect", effect(&c, 1.));
    assert_eq!(
        frame(&mut s, t).d,
        before.d,
        "unrelated adjacent scene rejected, no ghosting"
    );
}
#[test]
fn unsupported_ordering_retime_and_bad_controls_roll_back() {
    let d = Temp::new();
    let src = d.file("tracked-lossless.mkv");
    source(&src, false);
    let (mut s, c) = setup(&src);
    let before = serde_json::to_vec(&s.project).unwrap();
    let mut bad = effect(&c, 1.);
    bad["params"]["noise_floor"] = json!(0);
    assert!(dispatch(&mut s, "add_effect", &bad)
        .unwrap_err()
        .contains("noise_floor"));
    assert_eq!(serde_json::to_vec(&s.project).unwrap(), before);
    let blur = call(
        &mut s,
        "add_effect",
        json!({"clip_id":c,"kind":"blur","params":{"radius":1}}),
    )["effect_id"]
        .clone();
    assert!(dispatch(&mut s, "add_effect", &effect(&c, 1.))
        .unwrap_err()
        .contains("precede spatial"));
    call(
        &mut s,
        "remove_effect",
        json!({"clip_id":c,"effect_id":blur}),
    );
    let fx = call(&mut s, "add_effect", effect(&c, 1.))["effect_id"].clone();
    call(
        &mut s,
        "set_clip_input_color",
        json!({"clip_id":c,"transfer":0,"gamut":0}),
    );
    let driver_track = call(&mut s, "add_track", json!({}))["track_id"].clone();
    let driver=call(&mut s,"add_clip",json!({"track_id":driver_track,"source_type":"solid","start":0,"duration":1,"color":[0,0,0]}))["clip_id"].clone();
    let linking_before = serde_json::to_vec(&s.project).unwrap();
    // flow_blur really is a linkable timeline control. A live/keyframed
    // geometry change must not be accepted while the denoiser is attached.
    let err = dispatch(
        &mut s,
        "link_property",
        &json!({
            "clip_id":c,"property":"flow_blur","driver_clip_id":driver,"driver_property":"opacity"
        }),
    )
    .unwrap_err();
    assert!(
        err.contains("normal source playback")
            || err.contains("source interpretation and temporal geometry cannot be linked"),
        "{err}"
    );
    assert_eq!(serde_json::to_vec(&s.project).unwrap(), linking_before);
    // The public link tool does not author input_transfer, which is static.
    // Exercise the actual saved-project guard for malformed legacy/raw
    // declarations instead of asserting on a nonexistent authoring route.
    let bad_link = d.file("linked-source-transfer.kimo");
    call(&mut s, "save_project", json!({"path":bad_link}));
    let mut raw: Value = serde_json::from_slice(&std::fs::read(&bad_link).unwrap()).unwrap();
    raw["links"] = json!([{"clip_id":c,"property":"input_transfer","driver_clip_id":driver,
        "driver_property":"opacity","multiplier":1,"offset":0,"delay":0,"fps":24}]);
    std::fs::write(&bad_link, serde_json::to_vec(&raw).unwrap()).unwrap();
    let err = dispatch(&mut s, "load_project", &json!({"path":bad_link})).unwrap_err();
    assert!(
        err.contains("source interpretation and temporal geometry cannot be linked"),
        "{err}"
    );
    assert_eq!(serde_json::to_vec(&s.project).unwrap(), linking_before);
    assert!(
        dispatch(&mut s, "set_speed", &json!({"clip_id":c,"speed":2.}))
            .unwrap_err()
            .contains("normal source playback")
    );
    assert!(dispatch(&mut s, "add_effect", &effect(&c, 1.))
        .unwrap_err()
        .contains("precede spatial"));
    assert!(dispatch(
        &mut s,
        "set_keyframe",
        &json!({"clip_id":c,"effect_id":fx,"property":"quality","time":0.04,"value":5})
    )
    .unwrap_err()
    .contains("animated quality"));
}
#[test]
fn typed_effect_requires_actual_video_host_and_schema13() {
    let d = Temp::new();
    let src = d.file("tracked-lossless.mkv");
    source(&src, false);
    let (mut s, c) = setup(&src);
    let track = call(&mut s, "add_track", json!({}))["track_id"].clone();
    let solid = call(
        &mut s,
        "add_clip",
        json!({"track_id":track,"source_type":"solid","start":1,"duration":1,"color":[1,0,0]}),
    )["clip_id"]
        .clone();
    assert!(dispatch(&mut s, "add_effect", &effect(&solid, 1.))
        .unwrap_err()
        .contains("direct video media"));
    call(&mut s, "add_effect", effect(&c, 1.));
    let expected = frame(&mut s, 2. / 24.);
    let p = d.file("tracked.kimo");
    call(&mut s, "save_project", json!({"path":p}));
    let mut v: Value = serde_json::from_slice(&std::fs::read(&p).unwrap()).unwrap();
    assert_eq!(v["kimo"]["schema_version"], 13);
    let mut r = Session::new();
    call(&mut r, "load_project", json!({"path":p}));
    assert_eq!(frame(&mut r, 2. / 24.).d, expected.d);
    v["kimo"]["schema_version"] = json!(12);
    std::fs::write(&p, serde_json::to_vec(&v).unwrap()).unwrap();
    assert!(dispatch(&mut r, "load_project", &json!({"path":p}))
        .unwrap_err()
        .contains("schema_version 13"));
}
#[test]
fn color_prefix_and_trimmed_placed_source_use_same_exact_neighbor_picture_clock() {
    let d = Temp::new();
    let src = d.file("tracked-prefix.mkv");
    source(&src, false);
    let (mut s, c) = setup(&src);
    call(
        &mut s,
        "add_effect",
        json!({"clip_id":c,"kind":"grade","params":{"gain_r":1.1,"gain_g":1.1,"gain_b":1.1}}),
    );
    call(&mut s, "add_effect", effect(&c, 1.));
    let untrimmed = frame(&mut s, 2. / 24.);
    call(
        &mut s,
        "trim_clip",
        json!({"clip_id":c,"in_point":1./24.,"duration":3./24.}),
    );
    call(&mut s, "move_clip", json!({"clip_id":c,"start":1.}));
    let moved = frame(&mut s, 1. + 1. / 24.);
    assert_eq!(moved.d,untrimmed.d,"both adjacent true source frames and the color-only prefix survive clip-local placement/trim");
}
