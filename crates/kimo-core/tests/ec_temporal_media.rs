//! Real long-GOP H.264 with B frames, a two-second VFR hold, and a non-zero
//! source in. The oracle is one independent, uninterrupted FFmpeg conform,
//! not another Kimo seek or a procedural stand-in for decoded footage.
use kimo_core::{
    commands::{dispatch, Session},
    render,
};
use serde_json::{json, Value};
use std::{
    path::{Path, PathBuf},
    process::Command,
};

const W: usize = 64;
const H: usize = 48;
const BYTES: usize = W * H * 4;
// Windows' SystemTime can repeat across concurrently started tests. Own an
// atomically reserved directory per fixture, including source, proxy and
// renamed offline file, rather than using a timestamp as a unique filename.
struct Fixture(PathBuf, PathBuf);
impl Fixture {
    fn new() -> Self {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        loop {
            let dir = std::env::temp_dir().join(format!(
                "kimo-ec-media-{}-{stamp}-{}",
                std::process::id(),
                NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
            ));
            match std::fs::create_dir(&dir) {
                Ok(()) => return Self(dir.join("source.mp4"), dir),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => panic!("reserve independent temporal media fixture: {e}"),
            }
        }
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.1);
    }
}
fn fixture() -> Fixture {
    fixture_with_gap(true)
}
fn fixture_with_gap(long_hold: bool) -> Fixture {
    // The proxy validator intentionally refuses stalls longer than one second.
    // Keep a shorter VFR gap for that workflow, not for the original tests.
    let select = if long_hold {
        "select='not(between(n,36,84))*not(eq(mod(n,11),8))'"
    } else {
        "select='not(between(n,36,45))*not(eq(mod(n,11),8))'"
    };

    let file = Fixture::new();
    let out = Command::new("ffmpeg")
        .args([
            "-v",
            "error",
            "-nostdin",
            "-f",
            "lavfi",
            "-i",
            "nullsrc=s=64x48:r=24:d=8,geq=lum='16+mod(N*13,210)':cb=128:cr=128",
            "-vf",
            select,
            "-fps_mode",
            "vfr",
            "-c:v",
            "libx264",
            "-g",
            "96",
            "-bf",
            "3",
            "-crf",
            "10",
            "-threads",
            "1",
            "-pix_fmt",
            "yuv420p",
        ])
        .arg(&file.0)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    file
}
fn reference(path: &Path) -> Vec<u8> {
    let r = Command::new("ffmpeg")
        .args(["-v", "error", "-nostdin", "-ss", "0.125", "-i"])
        .arg(path)
        .args([
            "-vf",
            "fps=24,scale=64:48,format=rgba",
            "-fps_mode",
            "passthrough",
            "-threads",
            "1",
            "-f",
            "rawvideo",
            "-",
        ])
        .output()
        .unwrap();
    assert!(r.status.success(), "{}", String::from_utf8_lossy(&r.stderr));
    r.stdout
}
fn call(s: &mut Session, name: &str, v: Value) -> Value {
    dispatch(s, name, &v).unwrap_or_else(|e| panic!("{name}: {e}"))
}
fn scene(file: &Path) -> (Session, String) {
    let mut s = Session::new();
    call(
        &mut s,
        "project_set",
        json!({"width":W,"height":H,"fps":24,"render_quality":"legacy"}),
    );
    let asset = call(&mut s, "import_media", json!({"path":file}))["asset_id"].clone();
    let track = call(&mut s, "add_track", json!({}))["track_id"].clone();
    let c=call(&mut s,"add_clip",json!({"track_id":track,"source_type":"media","asset_id":asset,"start":0,"in_point":0.125,"duration":7.5}))["clip_id"].as_str().unwrap().to_string();
    (s, c)
}
fn warp(s: &mut Session, c: &str, frame: usize) -> String {
    call(s,"add_effect",json!({"clip_id":c,"kind":"timewarp","params":{"method":0,"adjust_time_by":1,"source_frame":frame}}))["effect_id"].as_str().unwrap().to_string()
}
fn assert_frame(actual: &[u8], reference: &[u8], n: usize, what: &str) {
    let expected = &reference[n * BYTES..(n + 1) * BYTES];
    if let Some(i) = actual.iter().zip(expected).position(|(a, b)| a != b) {
        panic!(
            "{what} source frame {n}, channel {i}: got {}, reference {}",
            actual[i], expected[i]
        );
    }
    assert_eq!(actual.len(), BYTES);
}
#[test]
fn arbitrary_temporal_sources_match_uninterrupted_vfr_conform_in_scrub_and_export() {
    let file = fixture();
    let oracle = reference(&file.0);
    assert_ne!(
        oracle[BYTES],
        oracle[2 * BYTES],
        "oracle distinguishes rounding onto a preceding frame"
    );
    assert_eq!(
        oracle[42 * BYTES],
        oracle[69 * BYTES],
        "fixture has a real VFR hold"
    );
    let (mut s, c) = scene(&file.0);
    let e = warp(&mut s, &c, 2);
    for (out, n) in [(126, 2), (7, 131), (126, 57), (111, 110), (19, 0)] {
        call(
            &mut s,
            "set_effect_param",
            json!({"clip_id":c,"effect_id":e,"param":"source_frame","value":n}),
        );
        for export in [false, true] {
            let mut cache = if export {
                render::Cache::new_export()
            } else {
                render::Cache::new()
            };
            // Far too small to decode the intervening timeline as one window.
            cache.decode_budget = Some(BYTES * 4);
            let t = out as f64 / 24.;
            if export {
                render::prepare_export_range(&s.project, &mut cache, t, t).unwrap();
            } else {
                render::prepare_original_scrub_frame(&s.project, &mut cache, t).unwrap();
            }
            let rgba = render::export_frame_rgba8(&s.project, t, &cache).unwrap();
            assert_frame(&rgba, &oracle, n, if export { "export" } else { "scrub" });
        }
    }
}
#[test]
fn media_temporal_sample_does_not_substitute_when_decode_budget_refuses() {
    let file = fixture();
    let (mut s, c) = scene(&file.0);
    warp(&mut s, &c, 2);
    let mut cache = render::Cache::new();
    let t = 5.;
    render::prepare_original_scrub_frame(&s.project, &mut cache, t).unwrap();
    cache.decode_budget = Some(BYTES - 1); // even one additional picture cannot fit
    let Err(err) = render::export_frame_rgba8(&s.project, t, &cache) else {
        panic!("must not substitute from the cached window");
    };
    assert!(
        err.contains("temporal frames") && err.contains("admission"),
        "{err}"
    );
}
#[test]
fn timewarp_on_precomp_fetches_descendants_at_requested_sequence_time() {
    let file = fixture();
    let oracle = reference(&file.0);
    let (mut s, c) = scene(&file.0);
    let nest = call(&mut s, "group_clips", json!({"clip_ids":[c]}))["clip_id"]
        .as_str()
        .unwrap()
        .to_string();
    warp(&mut s, &nest, 2);
    let mut cache = render::Cache::new();
    cache.decode_budget = Some(BYTES * 4);
    render::prepare_original_scrub_frame(&s.project, &mut cache, 5.).unwrap();
    assert_frame(
        &render::export_frame_rgba8(&s.project, 5., &cache).unwrap(),
        &oracle,
        2,
        "nested source",
    );
}

#[test]
fn echo_of_native_driven_prefix_reads_the_donor_at_echo_time() {
    let file = fixture();
    let oracle = reference(&file.0);
    let (mut s, donor) = scene(&file.0);
    let tr = call(&mut s, "add_track", json!({}))["track_id"].clone();
    let shot = call(
        &mut s,
        "add_clip",
        json!({"track_id":tr,"source_type":"solid","color":[1,1,1],"start":0,"duration":7.5}),
    )["clip_id"]
        .clone();
    call(
        &mut s,
        "add_channel_combiner",
        json!({"clip_id":shot,"ref_clip_id":donor,"operation":"multiply"}),
    );
    // Opaque earliest frame of the processed stack wins Composite In Back.
    call(
        &mut s,
        "add_effect",
        json!({"clip_id":shot,"kind":"echo","params":{"echo_time":-3,"number_of_echoes":1,"decay":1,"echo_operator":4}}),
    );
    let mut cache = render::Cache::new();
    cache.decode_budget = Some(BYTES * 4);
    render::prepare_original_scrub_frame(&s.project, &mut cache, 5.).unwrap();
    assert_frame(
        &render::export_frame_rgba8(&s.project, 5., &cache).unwrap(),
        &oracle,
        48,
        "native driven prefix",
    );
}

#[test]
fn nested_temporal_preview_stays_on_selected_proxy_with_original_offline() {
    let file = fixture_with_gap(false);
    let (mut s, c) = scene(&file.0);
    let asset = match &s.project.find_clip(&c).unwrap().source {
        kimo_core::model::Source::Media { asset } => asset.clone(),
        _ => unreachable!(),
    };
    let proxy = file.0.with_extension("proxy.mp4");
    call(
        &mut s,
        "proxy_generate",
        json!({"asset_id":asset,"max_side":64,"path":proxy}),
    );
    call(&mut s, "proxy_set_enabled", json!({"enabled":true}));
    let oracle = reference(&proxy);
    let nest = call(&mut s, "group_clips", json!({"clip_ids":[c]}))["clip_id"]
        .as_str()
        .unwrap()
        .to_string();
    warp(&mut s, &nest, 2);
    let mut cache = render::Cache::new();
    cache.decode_budget = Some(BYTES * 4);
    render::prepare_preview_range(&s.project, &mut cache, 5., 5.).unwrap();
    assert_eq!(cache.proxy_assets(), vec![asset]);
    let offline = file.0.with_extension("offline");
    std::fs::rename(&file.0, &offline).unwrap();
    assert_frame(
        &render::export_frame_rgba8(&s.project, 5., &cache).unwrap(),
        &oracle,
        2,
        "nested proxy",
    );
}
