//! Exact opt-in reverse picture/audio interval, absolute conformed decode
//! origin across cuts, and legacy compatibility. Real lossless A/V source.
use kimo_core::{
    commands::{dispatch, Session},
    render,
};
use serde_json::{json, Value};
use std::{fs, path::PathBuf, process::Command};
const RATE: usize = 48_000;
const FPS: usize = 25;
const S: usize = RATE / FPS;
fn t(f: usize) -> f64 {
    f as f64 / FPS as f64
}
fn op(s: &mut Session, n: &str, a: Value) -> Value {
    dispatch(s, n, &a).unwrap_or_else(|e| panic!("{n}: {e}"))
}
fn id(v: &Value, k: &str) -> String {
    v[k].as_str().unwrap().to_owned()
}
fn project() -> Session {
    let mut s = Session::new();
    op(
        &mut s,
        "project_set",
        json!({"width":64,"height":64,"fps":FPS,"render_quality":"current","auto_motion_blur":0}),
    );
    s
}
fn reject(s: &mut Session, n: &str, a: Value, needle: &str) {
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
        let p = std::env::temp_dir().join(format!(
            "kimo-half-open-reverse-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&p).unwrap();
        Self(p)
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
fn fixture(d: &Temp) -> (PathBuf, Vec<f32>) {
    let v = d.0.join("ordinals.rgb");
    let a = d.0.join("clock.s16");
    let out = d.0.join("original.mov");
    let mut raw = Vec::new();
    for i in 0..12u8 {
        for y in 0..64u8 {
            for x in 0..64u8 {
                raw.extend([19 + i * 17, 3 + x, 239 - i * 13 - y / 2]);
            }
        }
    }
    fs::write(&v, raw).unwrap();
    // Independent signed sample codes vary on every tick, including source
    // in and out boundaries. A frame-length off-by-one cannot hide in silence.
    let codes: Vec<i16> = (0..12 * S)
        .flat_map(|j| {
            [
                (j as i32 % 8191 - 4095) as i16,
                (2000 - j as i32 % 4093) as i16,
            ]
        })
        .collect();
    fs::write(
        &a,
        codes
            .iter()
            .flat_map(|x| x.to_le_bytes())
            .collect::<Vec<u8>>(),
    )
    .unwrap();
    assert!(Command::new("ffmpeg")
        .args([
            "-v", "error", "-y", "-f", "rawvideo", "-pix_fmt", "rgb24", "-s", "64x64", "-r", "25",
            "-i"
        ])
        .arg(&v)
        .args(["-f", "s16le", "-ar", "48000", "-ac", "2", "-i"])
        .arg(&a)
        .args([
            "-map",
            "0:v:0",
            "-map",
            "1:a:0",
            "-c:v",
            "png",
            "-pix_fmt",
            "rgb24",
            "-threads:v",
            "1",
            "-c:a",
            "pcm_s16le"
        ])
        .arg(&out)
        .status()
        .unwrap()
        .success());
    (out, codes.into_iter().map(|x| x as f32 / 32768.).collect())
}
fn picture(s: &mut Session, p: &std::path::Path, start: usize, inp: usize, n: usize) -> String {
    let asset = id(&op(s, "import_media", json!({"path":p})), "asset_id");
    let tr = id(&op(s, "add_track", json!({})), "track_id");
    id(
        &op(
            s,
            "add_clip",
            json!({"track_id":tr,"asset_id":asset,"source_type":"media","start":t(start),"in_point":t(inp),"duration":t(n)}),
        ),
        "clip_id",
    )
}
fn frames(s: &mut Session, start: usize, n: usize) -> Vec<Vec<f32>> {
    render::prepare_range(&s.project, &mut s.cache, t(start), t(start + n - 1)).unwrap();
    (start..start + n)
        .map(|i| render::render_frame(&s.project, t(i), &s.cache).unwrap().d)
        .collect()
}
fn compare(s: &mut Session, src: &[Vec<f32>], pcm: &[f32], dst: usize, first: usize, n: usize) {
    let f = frames(s, dst, n);
    for i in 0..n {
        assert_eq!(
            f[i],
            src[first + n - 1 - i],
            "picture {} must be original source ordinal {}",
            dst + i,
            first + n - 1 - i
        );
    }
    let actual = kimo_core::audio::mix_strict(&s.project).unwrap();
    let mut expected = vec![0f32; 2 * (dst + n) * S];
    for k in 0..n * S {
        let j = (first + n) * S - 1 - k;
        expected[(dst * S + k) * 2..(dst * S + k) * 2 + 2].copy_from_slice(&pcm[j * 2..j * 2 + 2]);
    }
    assert_eq!(actual.len(), expected.len());
    for (i, (a, b)) in actual.iter().zip(expected).enumerate() {
        assert_eq!(
            a.to_bits(),
            b.to_bits(),
            "reverse PCM sample {i}: {a} != {b}"
        );
    }
}
#[test]
fn exact_half_open_reverse_has_no_duplicate_endpoint_and_retains_split_source_phase() {
    let d = Temp::new();
    let (raw, pcm) = fixture(&d);
    let mut reference = project();
    picture(&mut reference, &raw, 0, 0, 12);
    let refs = frames(&mut reference, 0, 12);
    assert_ne!(refs[2], refs[3]);
    assert_ne!(refs[6], refs[7]);
    let mut s = project();
    let clip = picture(&mut s, &raw, 2, 2, 6);
    op(
        &mut s,
        "set_time_mode",
        json!({"clip_id":clip,"mode":"reverse"}),
    );
    let legacy = frames(&mut s, 2, 6);
    // The historical saved mode is deliberately preserved, even though its
    // first two ticks share the excluded out-point's last picture.
    for (i, j) in [7, 7, 6, 5, 4, 3].iter().copied().enumerate() {
        assert_eq!(legacy[i], refs[j]);
    }
    let stale_legacy = s.cache.snapshot();
    // The legacy in-point-relative buffer actually contains slot 2, so a
    // mere numeric coverage guard cannot distinguish it from original
    // source-zero ordinal 2. Their independently rendered pixels differ.
    assert!(stale_legacy.frames_of(&clip).unwrap().covers(2, 2));
    assert_ne!(refs[2], refs[4]);
    op(
        &mut s,
        "set_time_mode",
        json!({"clip_id":clip,"mode":"reverse","picture_clock":"half_open"}),
    );
    let e = render::render_frame(&s.project, t(7), &stale_legacy)
        .err()
        .expect("an old relative window cannot satisfy a source-zero ordinal");
    assert!(e.contains("cache origin"), "{e}");
    compare(&mut s, &refs, &pcm, 2, 2, 6);
    let mut short = render::Cache::new();
    render::prepare_original_scrub_frame(&s.project, &mut short, t(7)).unwrap();
    assert!(render::render_frame(&s.project, t(2), &short)
        .err()
        .expect("missing source window must fail")
        .contains("source frame"));
    for i in (2..8).rev() {
        render::prepare_stream_frame(&s.project, &mut s.cache, t(i)).unwrap();
        assert_eq!(
            render::render_frame(&s.project, t(i), &s.cache).unwrap().d,
            refs[9 - i]
        );
    }
    reject(
        &mut s,
        "split_clip",
        json!({"clip_id":clip,"at":t(5)+0.01}),
        "picture frame grid",
    );
    reject(
        &mut s,
        "project_set",
        json!({"fps":24}),
        "authored project FPS",
    );
    reject(
        &mut s,
        "set_speed",
        json!({"clip_id":clip,"speed":2}),
        "cannot reinterpret half-open reverse source window",
    );
    reject(
        &mut s,
        "project_set",
        json!({"frame_blend_conform":true}),
        "temporal conform",
    );
    op(&mut s, "split_clip", json!({"clip_id":clip,"at":t(5)}));
    compare(&mut s, &refs, &pcm, 2, 2, 6);
    let exchange = d.0.join("unsafe.otio");
    reject(
        &mut s,
        "export_timeline",
        json!({"path":exchange,"format":"otio"}),
        "print the half-open reverse",
    );
    assert!(!exchange.exists());
    let path = d.0.join("reversed.kimo");
    op(&mut s, "save_project", json!({"path":path}));
    let mut raw_project: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    assert_eq!(raw_project["kimo"]["schema_version"], 17);
    let mut loaded = Session::new();
    op(&mut loaded, "load_project", json!({"path":path}));
    compare(&mut loaded, &refs, &pcm, 2, 2, 6);
    raw_project["kimo"]["schema_version"] = json!(16);
    let old = d.0.join("old-reader.kimo");
    fs::write(&old, serde_json::to_vec(&raw_project).unwrap()).unwrap();
    reject(
        &mut loaded,
        "load_project",
        json!({"path":old}),
        "schema_version 17",
    );
    op(&mut s, "undo", json!({}));
    compare(&mut s, &refs, &pcm, 2, 2, 6);
    op(
        &mut s,
        "ripple_trim",
        json!({"clip_id":clip,"edge":"tail","delta":-t(1)}),
    );
    compare(&mut s, &refs, &pcm, 2, 3, 5);
    op(
        &mut s,
        "ripple_trim",
        json!({"clip_id":clip,"edge":"head","delta":-t(1)}),
    );
    compare(&mut s, &refs, &pcm, 2, 3, 4);
}

/// At one hour on a 25Hz record grid, binary64 subtraction at the
/// second frame yields 0.9999999999990905, not 1. A source clock must
/// not repeat its first reverse picture even with a late record placement.
#[test]
fn half_open_reverse_respects_exact_hour_mark_and_real_subframes() {
    let d = Temp::new();
    let (raw, _) = fixture(&d);
    let mut reference = project();
    picture(&mut reference, &raw, 0, 0, 12);
    let refs = frames(&mut reference, 0, 12);
    let mut s = project();
    let start = FPS * 3600;
    let clip = picture(&mut s, &raw, start, 2, 6);
    let naive = (t(start + 1) - t(start)) * FPS as f64;
    assert!(
        naive < 1. && 1. - naive > 8. * f64::EPSILON,
        "fixture must expose origin cancellation"
    );
    op(
        &mut s,
        "set_time_mode",
        json!({"clip_id":clip,"mode":"reverse","picture_clock":"half_open"}),
    );
    for (i, f) in frames(&mut s, start, 6).iter().enumerate() {
        assert_eq!(*f, refs[7 - i], "source-reverse ordinal {}", 7 - i);
    }
    // Snapping the exact arithmetic boundary must not round a real
    // earlier subframe forward or a later subframe back.
    for (record, ordinal) in [
        (t(start + 1) - 1e-6, 7),
        (t(start + 1), 6),
        (t(start + 1) + 1e-6, 6),
    ] {
        render::prepare_range(&s.project, &mut s.cache, record, record).unwrap();
        assert_eq!(
            render::render_frame(&s.project, record, &s.cache)
                .unwrap()
                .d,
            refs[ordinal]
        );
    }
}
