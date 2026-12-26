//! Real variable-presentation long-GOP camera-style material and source
//! audio. Expected output mapping is computed from known generated native
//! frame times, independently of the tool's fps filter and manifest.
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
const YUV: usize = W * H * 3 / 2;
struct Fixture(PathBuf);
impl Fixture {
    fn new() -> Self {
        let p = std::env::temp_dir().join(format!(
            "kimo-source-conform-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir(&p).unwrap();
        Self(p)
    }
    fn path(&self, s: &str) -> PathBuf {
        self.0.join(s)
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
fn ff(cmd: &mut Command) -> Vec<u8> {
    let o = cmd.output().unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    o.stdout
}
fn vfr(path: &Path, late_sound: bool) {
    let mut c = Command::new("ffmpeg");
    c.args([
        "-v",
        "error",
        "-nostdin",
        "-f",
        "lavfi",
        "-i",
        "nullsrc=s=64x48:r=10:d=2,geq=lum='20+N*9':cb=100:cr=150",
    ]);
    if late_sound {
        c.args(["-itsoffset", "0.25"]);
    }
    c.args([
        "-f",
        "lavfi",
        "-i",
        "sine=frequency=733:sample_rate=44100:duration=2",
        "-vf",
        "select='not(between(n,5,9))*not(eq(mod(n,7),3))'",
        "-fps_mode",
        "vfr",
        "-c:v",
        "libx264",
        "-g",
        "24",
        "-bf",
        "3",
        "-threads:v",
        "1",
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
        "-x264opts",
        "colorprim=bt709:transfer=bt709:colormatrix=bt709",
        "-c:a",
        "aac",
    ])
    .arg(path);
    ff(&mut c);
}
fn call(s: &mut Session, name: &str, v: Value) -> Value {
    dispatch(s, name, &v).unwrap_or_else(|e| panic!("{name}: {e}"))
}
fn decode(path: &Path, pix: &str) -> Vec<u8> {
    ff(Command::new("ffmpeg")
        .args(["-v", "error", "-nostdin", "-noautorotate", "-i"])
        .arg(path)
        .args([
            "-map",
            "0:v:0",
            "-an",
            "-fps_mode",
            "passthrough",
            "-c:v",
            "rawvideo",
            "-threads:v",
            "1",
            "-pix_fmt",
            pix,
            "-f",
            "rawvideo",
            "-",
        ]))
}
fn probe(path: &Path, args: &[&str]) -> Value {
    serde_json::from_slice(&ff(Command::new("ffprobe")
        .args(["-v", "error"])
        .args(args)
        .args(["-of", "json"])
        .arg(path)))
    .unwrap()
}
fn pcm_hash(path: &Path, filter: Option<&str>) -> String {
    let mut c = Command::new("ffmpeg");
    c.args(["-v", "error", "-nostdin", "-i"])
        .arg(path)
        .args(["-map", "0:a:0", "-vn"]);
    if let Some(f) = filter {
        c.args(["-af", f]);
    }
    c.args(["-c:a", "pcm_f32le", "-f", "hash", "-hash", "sha256", "-"]);
    String::from_utf8(ff(&mut c))
        .unwrap()
        .trim()
        .strip_prefix("SHA256=")
        .unwrap()
        .to_owned()
}

#[test]
fn presentation_hold_conform_preserves_every_native_pixel_and_exact_media_ticks() {
    let f = Fixture::new();
    let path = f.path("original variable.mp4");
    vfr(&path, false);
    let original = kimo_core::deps::sha256_hex(&std::fs::read(&path).unwrap());
    let mut s = Session::new();
    call(
        &mut s,
        "project_set",
        json!({"fps":24000./1001.,"width":W,"height":H,"render_quality":"legacy"}),
    );
    let id = call(&mut s, "import_media", json!({"path":path}))["asset_id"].clone();
    let before = serde_json::to_vec(&s.project).unwrap();
    let undo = s.undo.len();
    let target = f.path("conform bundle");
    let r = call(
        &mut s,
        "conform_source_media",
        json!({"asset_id":id,"output_dir":target}),
    );
    assert_eq!(r["source_frames"], 12);
    assert_eq!(r["output_frames"], 48);
    assert_eq!(r["verified_video_frames"], 48);
    assert_eq!(r["output_rate"], json!({"num":24000,"den":1001}));
    assert_eq!(r["audio"]["native_rate"], 44100);
    assert_eq!(r["audio"]["output_samples"], 96096);
    assert_eq!(before, serde_json::to_vec(&s.project).unwrap());
    assert_eq!(s.undo.len(), undo);
    let movie = target.join("conformed.mov");
    let map: Value =
        serde_json::from_slice(&std::fs::read(target.join("frame-map.json")).unwrap()).unwrap();
    let kept = [0i64, 1, 2, 4, 11, 12, 13, 14, 15, 16, 18, 19];
    let ip = probe(
        &path,
        &[
            "-select_streams",
            "v:0",
            "-show_entries",
            "stream=time_base:frame=best_effort_timestamp",
        ],
    );
    let tb = ip["streams"][0]["time_base"]
        .as_str()
        .unwrap()
        .split_once('/')
        .unwrap();
    let (a, b) = (tb.0.parse::<i64>().unwrap(), tb.1.parse::<i64>().unwrap());
    for (i, v) in ip["frames"].as_array().unwrap().iter().enumerate() {
        assert_eq!(
            v["best_effort_timestamp"].as_i64().unwrap() * a * 10,
            kept[i] * b
        );
    }
    let raw = decode(&path, "yuv420p");
    let result = decode(&movie, "yuv420p");
    assert_eq!(raw.len(), kept.len() * YUV);
    assert_eq!(result.len(), 48 * YUV);
    let mut expected = vec![];
    for n in 0..48i64 {
        // n*1001/24000 lies inside the half-open interval beginning
        // at kept[i]/10, so no rounding toward a future native frame.
        let i = kept
            .iter()
            .rposition(|p| p * 24000 <= n * 1001 * 10)
            .unwrap();
        expected.push(i);
        assert_eq!(
            &result[n as usize * YUV..(n as usize + 1) * YUV],
            &raw[i * YUV..(i + 1) * YUV],
            "wrong decoded picture {n}"
        );
    }
    let mut mapped = vec![];
    for run in map["output_runs"].as_array().unwrap() {
        for _ in run["output_in"].as_u64().unwrap()..run["output_out_exclusive"].as_u64().unwrap() {
            mapped.push(run["source_ordinal"].as_u64().unwrap() as usize);
        }
    }
    assert_eq!(mapped, expected);
    assert_eq!(map["source_frames"].as_array().unwrap().len(), 12);
    let out=probe(&movie,&["-select_streams","v:0","-show_entries","stream=time_base,duration_ts,pix_fmt,color_range,color_space,color_transfer,color_primaries:frame=best_effort_timestamp,duration"]);
    let v = &out["streams"][0];
    assert_eq!(v["time_base"], "1/24000");
    assert_eq!(v["duration_ts"], 48048);
    for (k, x) in [
        ("pix_fmt", "yuv420p"),
        ("color_range", "tv"),
        ("color_space", "bt709"),
        ("color_transfer", "bt709"),
        ("color_primaries", "bt709"),
    ] {
        assert_eq!(v[k], x, "lost {k}");
    }
    for (i, frame) in out["frames"].as_array().unwrap().iter().enumerate() {
        assert_eq!(frame["best_effort_timestamp"], i as i64 * 1001);
        assert_eq!(frame["duration"], 1001);
    }
    let filter="asetpts=PTS-STARTPTS,aresample=48000:async=0:first_pts=0,apad=whole_len=96096,atrim=end_sample=96096,asetpts=N/SR/TB";
    assert_eq!(pcm_hash(&path, Some(filter)), pcm_hash(&movie, None));
    assert_eq!(map["audio"]["pcm_sha256"], pcm_hash(&movie, None));
    assert_eq!(
        original,
        kimo_core::deps::sha256_hex(&std::fs::read(&path).unwrap())
    );
    // A real import/render checkout at fractional project fps, including
    // opposite sides of a long VFR hold, uses the conformed pictures.
    let a = call(&mut s, "import_media", json!({"path":movie}));
    assert!((a["fps"].as_f64().unwrap() - 24000. / 1001.).abs() < 1e-10);
    assert!((a["duration"].as_f64().unwrap() - 2.002).abs() < 1e-10);
    let tr = call(&mut s, "add_track", json!({}))["track_id"].clone();
    call(
        &mut s,
        "add_clip",
        json!({"track_id":tr,"source_type":"media","asset_id":a["asset_id"],"start":0.,"duration":2.002}),
    );
    let ref_rgba = decode(&movie, "rgba");
    let stride = W * H * 4;
    for n in [0usize, 5, 12, 22, 27, 47] {
        let t = n as f64 * 1001. / 24000.;
        let mut cache = render::Cache::new_export();
        render::prepare_range(&s.project, &mut cache, t, t).unwrap();
        let fr = render::render_frame(&s.project, t, &cache).unwrap();
        let i = (H / 2 * W + W / 2) * 4;
        for ch in 0..3 {
            assert!(
                (fr.d[i + ch] * 255. - ref_rgba[n * stride + i + ch] as f32).abs() <= 2.,
                "engine conform sample frame {n} channel {ch}"
            );
        }
    }
}

#[test]
fn noncoincident_audio_is_not_silently_moved_and_output_is_non_destructive() {
    let f = Fixture::new();
    let path = f.path("late audio.mp4");
    vfr(&path, true);
    let mut s = Session::new();
    call(
        &mut s,
        "project_set",
        json!({"fps":24,"width":W,"height":H}),
    );
    let id = call(&mut s, "import_media", json!({"path":path}))["asset_id"].clone();
    let out = f.path("out");
    let e = dispatch(
        &mut s,
        "conform_source_media",
        &json!({"asset_id":id,"output_dir":out}),
    )
    .unwrap_err();
    assert!(
        e.contains("origins differ") || e.contains("audio timestamps"),
        "{e}"
    );
    assert!(
        !out.exists(),
        "failed conform must not publish partial media"
    );
    let r = call(
        &mut s,
        "conform_source_media",
        json!({"asset_id":id,"output_dir":out,"audio_mode":"omit"}),
    );
    assert_eq!(r["audio"]["omitted_audio_streams"], 1);
    let movie = out.join("conformed.mov");
    let m = probe(&movie, &["-show_entries", "stream=codec_type"]);
    assert_eq!(m["streams"].as_array().unwrap().len(), 1);
    let before = std::fs::read(&movie).unwrap();
    let e = dispatch(
        &mut s,
        "conform_source_media",
        &json!({"asset_id":id,"output_dir":out,"audio_mode":"omit"}),
    )
    .unwrap_err();
    assert!(e.contains("already exists"), "{e}");
    assert_eq!(before, std::fs::read(&movie).unwrap());
}

#[test]
fn shifted_ten_bit_source_keeps_nonzero_native_origin_and_low_bits() {
    let f = Fixture::new();
    let raw = f.path("ten bit planar.raw");
    let path = f.path("shifted original.mov");
    let mut samples = Vec::new();
    for n in 0..10u16 {
        for x in 0..W * H {
            samples.extend_from_slice(&(67 + n * 13 + (x % 4) as u16).to_le_bytes());
        }
        for x in 0..W * H / 2 {
            samples.extend_from_slice(&(517 + (x % 3) as u16).to_le_bytes());
        }
        for x in 0..W * H / 2 {
            samples.extend_from_slice(&(513 + (x % 5) as u16).to_le_bytes());
        }
    }
    std::fs::write(&raw, samples).unwrap();
    let enc = Command::new("ffmpeg")
        .args(["-hide_banner", "-h", "encoder=libx264"])
        .output()
        .unwrap();
    let caps = String::from_utf8_lossy(&enc.stdout);
    let ten = caps.lines().any(|l| {
        l.contains("Supported pixel formats:") && l.split_whitespace().any(|p| p == "yuv422p10le")
    });
    let mut c = Command::new("ffmpeg");
    c.args([
        "-v",
        "error",
        "-nostdin",
        "-f",
        "rawvideo",
        "-pix_fmt",
        "yuv422p10le",
        "-s",
        "64x48",
        "-r",
        "25",
        "-i",
    ])
    .arg(&raw)
    .args([
        "-vf",
        "select='not(eq(n,3))',setpts=PTS+2/TB",
        "-fps_mode",
        "vfr",
        "-copyts",
    ]);
    if ten {
        c.args([
            "-c:v",
            "libx264",
            "-qp",
            "0",
            "-g",
            "10",
            "-bf",
            "0",
            "-x264opts",
            "colorprim=bt709:transfer=bt709:colormatrix=bt709",
        ]);
    } else {
        c.args(["-c:v", "ffv1", "-level", "3", "-g", "1"]);
    }
    c.args([
        "-pix_fmt",
        "yuv422p10le",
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
        "-video_track_timescale",
        "25000",
    ])
    .arg(&path);
    ff(&mut c);
    let mut s = Session::new();
    call(
        &mut s,
        "project_set",
        json!({"fps":30,"width":W,"height":H}),
    );
    let id = call(&mut s, "import_media", json!({"path":path}))["asset_id"].clone();
    let target = f.path("ten bit conform");
    if !ten {
        let err = dispatch(
            &mut s,
            "conform_source_media",
            &json!({"asset_id":id,"output_dir":target}),
        )
        .unwrap_err();
        assert!(!err.is_empty());
        assert!(
            !target.exists(),
            "host without 10-bit lossless encoder cannot produce a reduced-precision substitute"
        );
        return;
    }
    let r = call(
        &mut s,
        "conform_source_media",
        json!({"asset_id":id,"output_dir":target}),
    );
    let map: Value =
        serde_json::from_slice(&std::fs::read(target.join("frame-map.json")).unwrap()).unwrap();
    assert_eq!(map["source_origin_pts"], 50000);
    assert_eq!(map["source_time_base"], json!({"num":1,"den":25000}));
    let movie = target.join("conformed.mov");
    let input = decode(&path, "yuv422p10le");
    let output = decode(&movie, "yuv422p10le");
    let bytes = W * H * 4;
    assert_eq!(
        output.len(),
        r["output_frames"].as_u64().unwrap() as usize * bytes
    );
    let times = map["source_frames"].as_array().unwrap();
    assert_eq!(input.len(), times.len() * bytes);
    for n in 0..output.len() / bytes {
        let i = times
            .iter()
            .rposition(|v| (v["pts"].as_i64().unwrap() - 50000) * 30 <= n as i64 * 25000)
            .unwrap();
        assert_eq!(
            &output[n * bytes..(n + 1) * bytes],
            &input[i * bytes..(i + 1) * bytes],
            "10-bit source interval frame {n}"
        );
    }
    let v = probe(
        &movie,
        &[
            "-select_streams",
            "v:0",
            "-show_entries",
            "stream=pix_fmt,time_base,start_pts",
        ],
    );
    assert_eq!(v["streams"][0]["pix_fmt"], "yuv422p10le");
    assert_eq!(v["streams"][0]["start_pts"], 0);
    // Nonzero low two bits prove this isn't 8-bit data expanded to 10-bit.
    assert!(output
        .chunks_exact(2)
        .any(|b| u16::from_le_bytes([b[0], b[1]]) & 3 != 0));
}
