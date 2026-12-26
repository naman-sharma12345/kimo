//! Native VFX plate turnover: exact source ordinal and project-clock mapping,
//! not a synthetic resample. Real VFR B-frame source, lossless decoded byte
//! oracle, explicit handle/retime/pin refusal and atomic output publication.
use kimo_core::commands::{dispatch, Session};
use serde_json::{json, Value};
use std::{
    io::Write,
    path::{Path, PathBuf},
    process::Command,
};
struct Fixture(PathBuf);
impl Fixture {
    fn new() -> Self {
        let p = std::env::temp_dir().join(format!(
            "kimo-native-plate-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir(&p).unwrap();
        Self(p)
    }
    fn p(&self, n: &str) -> PathBuf {
        self.0.join(n)
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
fn ff(c: &mut Command) -> Vec<u8> {
    let r = c.output().unwrap();
    assert!(r.status.success(), "{}", String::from_utf8_lossy(&r.stderr));
    r.stdout
}
fn vfr(path: &Path, base: u32) {
    ff(Command::new("ffmpeg")
        .args([
            "-v",
            "error",
            "-nostdin",
            "-f",
            "lavfi",
            "-i",
            "color=gray:s=64x64:r=10:d=2",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=315:sample_rate=48000:duration=2",
            "-map",
            "0:v:0",
            "-map",
            "1:a:0",
            "-vf",
            &format!("geq=lum='{base}+N*8':cb=128:cr=128,select='not(eq(n,5))'"),
            "-filter_threads",
            "1",
            "-fps_mode",
            "vfr",
            "-c:v",
            "libx264",
            "-x264-params",
            "bframes=2:b-adapt=0:scenecut=0",
            "-x264opts",
            "colormatrix=bt709:colorprim=bt709:transfer=bt709",
            "-g",
            "20",
            "-crf",
            "12",
            "-pix_fmt",
            "yuv420p",
            "-color_range",
            "tv",
            "-colorspace",
            "bt709",
            "-color_primaries",
            "bt709",
            "-color_trc",
            "bt709",
            "-threads:v",
            "1",
            "-c:a",
            "pcm_s16le",
        ])
        .arg(path));
}
fn probe(path: &Path) -> Value {
    serde_json::from_slice(&ff(Command::new("ffprobe").args(["-v","error","-select_streams","v:0","-show_entries","stream=width,height,pix_fmt,sample_aspect_ratio,color_range,color_space,color_primaries,color_transfer,chroma_location,time_base,duration_ts,has_b_frames:frame=best_effort_timestamp,duration,pkt_duration","-of","json"]).arg(path))).unwrap()
}
fn decode(path: &Path) -> Vec<u8> {
    ff(Command::new("ffmpeg")
        .args([
            "-v",
            "error",
            "-nostdin",
            "-noautorotate",
            "-threads",
            "1",
            "-i",
        ])
        .arg(path)
        .args([
            "-map",
            "0:v:0",
            "-an",
            "-sn",
            "-dn",
            "-fps_mode",
            "passthrough",
            "-c:v",
            "rawvideo",
            "-threads:v",
            "1",
            "-pix_fmt",
            "+yuv420p",
            "-f",
            "rawvideo",
            "-",
        ]))
}
fn pad(path: &Path, total: u64) {
    let n = total - std::fs::metadata(path).unwrap().len();
    assert!(n >= 8);
    let mut f = std::fs::OpenOptions::new().append(true).open(path).unwrap();
    f.write_all(&(n as u32).to_be_bytes()).unwrap();
    f.write_all(b"free").unwrap();
    f.write_all(&vec![0; n as usize - 8]).unwrap();
}
fn op(s: &mut Session, n: &str, a: Value) -> Value {
    dispatch(s, n, &a).unwrap_or_else(|e| panic!("{n}: {e}"))
}
fn refuse(s: &mut Session, a: Value, want: &str) {
    let old = serde_json::to_vec(&s.project).unwrap();
    let h = s.undo.len();
    let path = PathBuf::from(a["output_dir"].as_str().unwrap());
    let e = dispatch(s, "export_native_shot_plate", &a).expect_err("plate must refuse");
    assert!(e.contains(want), "{e}");
    assert!(!path.exists());
    assert_eq!(serde_json::to_vec(&s.project).unwrap(), old);
    assert_eq!(s.undo.len(), h);
}
fn num(v: &Value) -> i64 {
    v.as_i64().or_else(|| v.as_str()?.parse().ok()).unwrap()
}
fn sha(path: &Path) -> String {
    kimo_core::deps::sha256_hex(&std::fs::read(path).unwrap())
}
#[test]
fn native_shot_plate_preserves_every_original_decoded_picture_and_exact_vfr_handle_mapping() {
    let f = Fixture::new();
    let original = f.p("camera-vfr.mov");
    let wrong = f.p("different-camera.mov");
    vfr(&original, 32);
    vfr(&wrong, 48);
    let total = std::fs::metadata(&original)
        .unwrap()
        .len()
        .max(std::fs::metadata(&wrong).unwrap().len())
        + 1024;
    pad(&original, total);
    pad(&wrong, total);
    let original_bytes = std::fs::read(&original).unwrap();
    assert_ne!(original_bytes, std::fs::read(&wrong).unwrap());
    let native = probe(&original);
    let orig = decode(&original);
    const FRAME_BYTES: usize = 64 * 64 * 3 / 2;
    assert_eq!(orig.len(), 19 * FRAME_BYTES);
    assert!(num(&native["streams"][0]["has_b_frames"]) > 0);
    let native_pts: Vec<_> = native["frames"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| num(&v["best_effort_timestamp"]))
        .collect();
    let tb = native["streams"][0]["time_base"]
        .as_str()
        .unwrap()
        .split_once('/')
        .unwrap();
    let tick_num = tb.0.parse::<i64>().unwrap();
    let tick_den = tb.1.parse::<i64>().unwrap();
    assert_eq!(
        native_pts[5] * tick_num * 10,
        6 * tick_den,
        "actual missing 0.5s native frame, B-picture presentation order preserved"
    );
    let mut s = Session::new();
    op(
        &mut s,
        "new_project",
        json!({"width":64,"height":64,"fps":10}),
    );
    let a = op(&mut s, "import_media", json!({"path":original}))["asset_id"]
        .as_str()
        .unwrap()
        .to_owned();
    let t = op(&mut s, "add_track", json!({}))["track_id"]
        .as_str()
        .unwrap()
        .to_owned();
    let c=op(&mut s,"add_clip",json!({"track_id":t,"source_type":"media","asset_id":a,"start":1.2,"duration":0.4,"in_point":0.3}))["clip_id"].as_str().unwrap().to_owned();
    op(
        &mut s,
        "set_property",
        json!({"clip_id":c,"property":"opacity","value":0.4}),
    );
    let request = |out: &Path, before: u64, after: u64, raw: bool| json!({"clip_id":c,"output_dir":out,"handle_frames_before":before,"handle_frames_after":after,"raw_source_only":raw,"max_output_mib":16});
    refuse(
        &mut s,
        request(&f.p("no-pin"), 2, 2, true),
        "explicit original media SHA pin",
    );
    op(&mut s, "pin_original_media", json!({"asset_ids":[a]}));
    refuse(
        &mut s,
        request(&f.p("no-raw-approval"), 2, 2, false),
        "raw_source_only=true",
    );
    refuse(
        &mut s,
        request(&f.p("missing-left-handles"), 4, 2, true),
        "insufficient whole native left",
    );
    refuse(
        &mut s,
        request(&f.p("missing-right-handles"), 2, 100, true),
        "insufficient whole native right",
    );
    let before = serde_json::to_vec(&s.project).unwrap();
    let h = s.undo.len();
    let out = f.p("verified-plate");
    let report = op(
        &mut s,
        "export_native_shot_plate",
        request(&out, 2, 2, true),
    );
    assert_eq!(report["verified_native_pictures"], 7);
    assert_eq!(report["record_frames"], 4);
    assert_eq!(report["shot_native_pictures"], 3);
    assert_eq!(report["plate_first_frame_number"], 999);
    assert_eq!(report["shot_in_plate_frame_number"], 1001);
    assert_eq!(report["project_changed"], false);
    assert_eq!(serde_json::to_vec(&s.project).unwrap(), before);
    assert_eq!(s.undo.len(), h);
    assert_eq!(std::fs::read(&original).unwrap(), original_bytes);
    let movie = out.join("plate.mov");
    let manifest = out.join("plate-map.json");
    let m: Value = serde_json::from_slice(&std::fs::read(&manifest).unwrap()).unwrap();
    assert_eq!(report["manifest_sha256"], sha(&manifest));
    assert_eq!(m["output_sha256"], sha(&movie));
    assert_eq!(m["original_sha256"], sha(&original));
    assert_eq!(m["record_start_frame"], 12);
    assert_eq!(m["record_out_exclusive_frame"], 16);
    assert_eq!(m["shot_native_ordinal_in"], 3);
    assert_eq!(m["shot_native_ordinal_out_exclusive"], 6);
    assert_eq!(m["scope"]["audio_streams_omitted"], 1);
    assert_eq!(m["scope"]["project_transforms_and_grade_not_applied"], true);
    assert_eq!(m["scope"]["alpha_pixel_formats_unsupported"], true);
    let mut selected = Vec::new();
    for (i, v) in m["plate_frames"].as_array().unwrap().iter().enumerate() {
        let ordinal = i + 1;
        assert_eq!(v["source_ordinal"], ordinal);
        assert_eq!(v["source_pts"], native_pts[ordinal]);
        assert_eq!(v["source_interval_end_pts"], native_pts[ordinal + 1]);
        assert_eq!(v["plate_frame"], 999 + i);
        assert_eq!(
            v["decoded_sha256"],
            kimo_core::deps::sha256_hex(&orig[ordinal * FRAME_BYTES..(ordinal + 1) * FRAME_BYTES])
        );
        selected.push(ordinal);
    }
    assert_eq!(selected, (1..8).collect::<Vec<_>>());
    let maps = m["record_frame_map"].as_array().unwrap();
    for (i, (&ordinal, &frame)) in [3usize, 4, 4, 5]
        .iter()
        .zip([1001i64, 1002, 1002, 1003].iter())
        .enumerate()
    {
        assert_eq!(maps[i]["record_frame"], 12 + i);
        assert_eq!(maps[i]["source_ordinal"], ordinal);
        assert_eq!(maps[i]["plate_frame"], frame);
    }
    // Independent raw sample oracle, not a second use of the engine's frame
    // hash result. Every native selected sample and its real plate tick.
    assert_eq!(
        decode(&movie).as_slice(),
        &orig[FRAME_BYTES..8 * FRAME_BYTES]
    );
    let output = probe(&movie);
    assert_eq!(output["streams"][0]["time_base"], "1/10");
    assert_eq!(num(&output["streams"][0]["duration_ts"]), 7);
    for (i, frame) in output["frames"].as_array().unwrap().iter().enumerate() {
        assert_eq!(num(&frame["best_effort_timestamp"]), i as i64);
        assert_eq!(
            num(frame
                .get("duration")
                .or_else(|| frame.get("pkt_duration"))
                .unwrap()),
            1
        );
    }
    for field in [
        "width",
        "height",
        "pix_fmt",
        "sample_aspect_ratio",
        "color_range",
        "color_space",
        "color_primaries",
        "color_transfer",
        "chroma_location",
    ] {
        assert_eq!(
            output["streams"][0][field], native["streams"][0][field],
            "{field}"
        );
    }
    let streams: Value = serde_json::from_slice(&ff(Command::new("ffprobe")
        .args([
            "-v",
            "error",
            "-show_entries",
            "stream=codec_type",
            "-of",
            "json",
        ])
        .arg(&movie)))
    .unwrap();
    assert_eq!(streams["streams"], json!([{"codec_type":"video"}]));
    let movie_sha = sha(&movie);
    assert!(dispatch(
        &mut s,
        "export_native_shot_plate",
        &request(&out, 2, 2, true)
    )
    .unwrap_err()
    .contains("already exists"));
    assert_eq!(sha(&movie), movie_sha);
    op(&mut s, "set_speed", json!({"clip_id":c,"speed":2}));
    refuse(
        &mut s,
        request(&f.p("retimed"), 2, 2, true),
        "ordinary forward 1x",
    );
    op(&mut s, "undo", json!({}));
    let stamp = kimo_core::proxy::stamp(&original).unwrap();
    let modified = std::fs::metadata(&original).unwrap().modified().unwrap();
    std::fs::write(&original, std::fs::read(&wrong).unwrap()).unwrap();
    std::fs::OpenOptions::new()
        .write(true)
        .open(&original)
        .unwrap()
        .set_times(std::fs::FileTimes::new().set_modified(modified))
        .unwrap();
    assert_eq!(kimo_core::proxy::stamp(&original).unwrap(), stamp);
    refuse(
        &mut s,
        request(&f.p("same-stat-wrong-source"), 2, 2, true),
        "content identity mismatch",
    );
    std::fs::write(&original, original_bytes).unwrap();
    assert!(!std::fs::read_dir(&f.0).unwrap().flatten().any(|e| e
        .file_name()
        .to_string_lossy()
        .starts_with(".kimo-conform-")));
}
