//! Real MOV timecode tracks and decoded presentation clocks, with distinct
//! offline/online rasters. No nominal metadata-only fake media in the proof.
use kimo_core::{
    commands::{dispatch, Session},
    render,
};
use serde_json::{json, Value};
use std::{
    path::{Path, PathBuf},
    process::Command,
};
struct Fixture(PathBuf);
impl Fixture {
    fn new() -> Self {
        let p = std::env::temp_dir().join(format!(
            "kimo-reel-edl-{}-{}",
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
fn ff(c: &mut Command) -> Vec<u8> {
    let r = c.output().unwrap();
    assert!(r.status.success(), "{}", String::from_utf8_lossy(&r.stderr));
    r.stdout
}
fn source(
    path: &Path,
    w: usize,
    h: usize,
    seed: usize,
    label: Option<&str>,
    vfr: bool,
    rate: &str,
) {
    let mut cmd = Command::new("ffmpeg");
    cmd.args([
        "-v",
        "error",
        "-nostdin",
        "-f",
        "lavfi",
        "-i",
        &format!("nullsrc=s={w}x{h}:r={rate}:d=1.5,geq=lum='16+mod(N*9+{seed},210)':cb=128:cr=128"),
    ]);
    if vfr {
        cmd.args(["-vf", "select='not(between(n,6,10))'", "-fps_mode", "vfr"]);
    }
    cmd.args([
        "-c:v",
        "libx264",
        "-g",
        "45",
        "-bf",
        "3",
        "-crf",
        "10",
        "-threads:v",
        "1",
        "-pix_fmt",
        "yuv420p",
        "-video_track_timescale",
        if rate == "30000/1001" {
            "30000"
        } else {
            "24000"
        },
    ]);
    if let Some(tc) = label {
        cmd.args(["-timecode", tc]);
    }
    ff(cmd.arg(path));
}
fn call(s: &mut Session, n: &str, a: Value) -> Value {
    dispatch(s, n, &a).unwrap_or_else(|e| panic!("{n}: {e}"))
}
fn session(fps: f64) -> Session {
    let mut s = Session::new();
    call(
        &mut s,
        "project_set",
        json!({"fps":fps,"width":64,"height":48,"render_quality":"legacy"}),
    );
    s
}
fn frame(n: i64) -> f64 {
    n as f64 * 1001. / 30000.
}
fn put(s: &mut Session, tr: &Value, a: &Value, record: i64, len: i64, src: i64) -> String {
    call(s,"add_clip",json!({"track_id":tr,"source_type":"media","asset_id":a,"start":frame(record),"duration":frame(len),"in_point":frame(src)}))["clip_id"].as_str().unwrap().into()
}
fn decode(path: &Path) -> Vec<u8> {
    ff(Command::new("ffmpeg")
        .args(["-v", "error", "-nostdin", "-i"])
        .arg(path)
        .args([
            "-map",
            "0:v:0",
            "-an",
            "-vf",
            "scale=64:48,format=rgba",
            "-fps_mode",
            "passthrough",
            "-c:v",
            "rawvideo",
            "-threads:v",
            "1",
            "-f",
            "rawvideo",
            "-",
        ]))
}
#[test]
fn actual_drop_frame_reel_turnover_and_online_reconform_preserve_native_cut_frames() {
    let f = Fixture::new();
    let a = f.path("offline A.mov");
    let b = f.path("offline B.mov");
    let ao = f.path("online A.mov");
    let bo = f.path("online B.mov");
    for (p, w, h, seed, label) in [
        (&a, 64, 48, 17, "00:00:59;25"),
        (&b, 64, 48, 61, "10:10:00;00"),
        (&ao, 128, 96, 17, "00:00:59;25"),
        (&bo, 128, 96, 61, "10:10:00;00"),
    ] {
        source(p, w, h, seed, Some(label), false, "30000/1001");
    }
    let mut s = session(30000. / 1001.);
    let aa = call(&mut s, "import_media", json!({"path":a}))["asset_id"].clone();
    let ab = call(&mut s, "import_media", json!({"path":b}))["asset_id"].clone();
    let tr = call(&mut s, "add_track", json!({"name":"Offline picture"}))["track_id"].clone();
    let first = put(&mut s, &tr, &aa, 3, 8, 4);
    put(&mut s, &tr, &ab, 15, 6, 7);
    put(&mut s, &tr, &aa, 25, 4, 20);
    let reels = json!({"CAM_A":{"asset_id":aa},"CAM_B":{"asset_id":ab}});
    let edl = f.path("turnover.edl");
    let params = json!({"track_id":tr,"reels":reels,"drop_frame":true,"record_start_timecode":"01:00:59;28","path":edl});
    let before = serde_json::to_vec(&s.project).unwrap();
    let r = call(&mut s, "export_reel_edl", params.clone());
    assert_eq!(r["event_count"], 3);
    assert_eq!(r["rate_num"], 30000);
    assert_eq!(r["rate_den"], 1001);
    assert_eq!(before, serde_json::to_vec(&s.project).unwrap());
    let e = r["edit_map"].as_array().unwrap();
    assert_eq!(e[0]["source_in_tc"], "00:00:59:29");
    assert_eq!(e[0]["source_out_tc"], "00:01:00:09");
    assert_eq!(e[0]["record_in_tc"], "01:01:00:03");
    assert_eq!(e[0]["record_out_tc"], "01:01:00:11");
    assert_eq!(e[1]["source_in_tc"], "10:10:00:07");
    for reel in r["reels"].as_array().unwrap() {
        assert_eq!(reel["source_timecode_evidence"], "tmcd_packet_verified");
    }
    let text = std::fs::read_to_string(&edl).unwrap();
    assert!(text.contains("FCM: DROP FRAME"));
    assert!(
        text.contains("00:00:59:29 00:01:00:09 01:01:00:03 01:01:00:11"),
        "{text}"
    );
    assert!(text.contains("CAM_A") && text.contains("CAM_B"));
    // Exact online relink by explicit reel and verified source clock, even
    // though the original asset path/raster/bytes differ from offline.
    let mut dst = session(30000. / 1001.);
    let online = json!({"CAM_A":{"path":"online A.mov"},"CAM_B":{"path":"online B.mov"}});
    let args = json!({"path":edl,"reels":online,"start_frame":2,"dry_run":true});
    let before = serde_json::to_vec(&dst.project).unwrap();
    let undo = dst.undo.len();
    let plan = call(&mut dst, "import_reel_edl", args.clone());
    assert_eq!(plan["edit_map"], r["edit_map"]);
    assert_eq!(before, serde_json::to_vec(&dst.project).unwrap());
    assert_eq!(undo, dst.undo.len());
    let mut apply = args.clone();
    apply["dry_run"] = json!(false);
    let made = call(&mut dst, "import_reel_edl", apply);
    assert_eq!(made["event_count"], 3);
    assert_eq!(dst.undo.len(), undo + 1);
    assert_eq!(dst.project.assets.len(), 2);
    assert!(dst
        .project
        .assets
        .values()
        .all(|a| a.width == 128 && a.height == 96));
    for (j, c) in made["clips"].as_array().unwrap().iter().enumerate() {
        let p = dst
            .project
            .find_clip(c["clip_id"].as_str().unwrap())
            .unwrap();
        assert!(p.audio.mute);
        let (rec, len, src) = [(5, 8, 4), (17, 6, 7), (27, 4, 20)][j];
        assert!((p.start - frame(rec)).abs() < 1e-12);
        assert!((p.duration - frame(len)).abs() < 1e-12);
        assert!((p.in_point - frame(src)).abs() < 1e-12);
    }
    // Render actual original online footage at both cut edges and repeat
    // source use. Independent uninterrupted FFmpeg oracle, not engine seek.
    let raw_a = decode(&ao);
    let raw_b = decode(&bo);
    let stride = 64 * 48 * 4;
    for (rec, src, raw) in [
        (5, 4, &raw_a),
        (12, 11, &raw_a),
        (17, 7, &raw_b),
        (22, 12, &raw_b),
        (27, 20, &raw_a),
        (30, 23, &raw_a),
    ] {
        let t = frame(rec);
        let mut cache = render::Cache::new_export();
        render::prepare_range(&dst.project, &mut cache, t, t).unwrap();
        let p = render::render_frame(&dst.project, t, &cache).unwrap();
        let i = (24 * 64 + 32) * 4;
        for ch in 0..3 {
            assert!(
                (p.d[i + ch] * 255. - raw[src as usize * stride + i + ch] as f32).abs() <= 2.,
                "record {rec}, native {src}, ch {ch}"
            );
        }
    }
    let unchanged = std::fs::read(&edl).unwrap();
    s.project.find_clip_mut(&first).unwrap().speed = 1.1;
    let mut overwrite = params;
    overwrite["overwrite"] = json!(true);
    assert!(dispatch(&mut s, "export_reel_edl", &overwrite)
        .unwrap_err()
        .contains("unsupported"));
    assert_eq!(unchanged, std::fs::read(&edl).unwrap());
}

#[test]
fn explicit_reel_and_timecode_failures_are_atomic_and_vfr_is_never_guessed() {
    let f = Fixture::new();
    let a = f.path("source.mov");
    let v = f.path("variable.mov");
    source(&a, 64, 48, 14, Some("00:00:59;25"), false, "30000/1001");
    source(&v, 64, 48, 14, Some("00:00:59;25"), true, "30000/1001");
    let good="TITLE: Strict\nFCM: DROP FRAME\n001 R001 V C 00:00:59:29 00:01:00:09 01:01:00:03 01:01:00:11\n";
    let path = f.path("external.edl");
    let mut s = session(30000. / 1001.);
    let before = serde_json::to_vec(&s.project).unwrap();
    let undo = s.undo.len();
    let map = json!({"R001":{"path":a}});
    let args = json!({"path":path,"reels":map,"record_start_timecode":"01:00:59;28"});
    for (text, why) in [
        (
            good.replace("00:01:00:09", "00:01:00:00"),
            "skipped drop-frame",
        ),
        (good.replace(" V C ", " V D 008 "), "unsupported event"),
        (
            format!("{good}M2 R001 050.0 00:00:59:25\n"),
            "unsupported event",
        ),
        (
            good.replace("00:01:00:09", "00:01:00:10"),
            "unequal source/record",
        ),
    ] {
        std::fs::write(&path, text).unwrap();
        let e = dispatch(&mut s, "import_reel_edl", &args).unwrap_err();
        assert!(e.contains(why), "{why}: {e}");
        assert_eq!(before, serde_json::to_vec(&s.project).unwrap());
        assert_eq!(undo, s.undo.len());
    }
    std::fs::write(&path, good).unwrap();
    let mut missing = args.clone();
    missing["reels"] = json!({"WRONG":{"path":a}});
    assert!(dispatch(&mut s, "import_reel_edl", &missing)
        .unwrap_err()
        .contains("unmapped reel"));
    let mut mismatch = args.clone();
    mismatch["reels"]["R001"]["source_start_timecode"] = json!("00:00:59;24");
    assert!(dispatch(&mut s, "import_reel_edl", &mismatch)
        .unwrap_err()
        .contains("contradicts embedded"));
    let mut variable = args.clone();
    variable["reels"]["R001"]["path"] = json!(v);
    let e = dispatch(&mut s, "import_reel_edl", &variable).unwrap_err();
    assert!(e.contains("rate") || e.contains("frame lattice"), "{e}");
    let mut no_origin = args.clone();
    no_origin
        .as_object_mut()
        .unwrap()
        .remove("record_start_timecode");
    assert!(dispatch(&mut s, "import_reel_edl", &no_origin)
        .unwrap_err()
        .contains("record_start_timecode"));
    assert_eq!(before, serde_json::to_vec(&s.project).unwrap());
    assert_eq!(undo, s.undo.len());
}

#[test]
fn fractional_nondrop_reel_clock_needs_actual_or_explicit_origin() {
    let f = Fixture::new();
    let raw = f.path("untagged 23976.mov");
    source(&raw, 64, 48, 39, None, false, "24000/1001");
    let fps = 24000. / 1001.;
    let mut s = session(fps);
    let a = call(&mut s, "import_media", json!({"path":raw}))["asset_id"].clone();
    let tr = call(&mut s, "add_track", json!({}))["track_id"].clone();
    call(
        &mut s,
        "add_clip",
        json!({"track_id":tr,"source_type":"media","asset_id":a,"start":3./fps,"duration":9./fps,"in_point":12./fps}),
    );
    let path = f.path("nondrop.edl");
    let plain = json!({"track_id":tr,"path":path,"reels":{"FILM01":{"asset_id":a}}});
    let err = dispatch(&mut s, "export_reel_edl", &plain).unwrap_err();
    assert!(err.contains("no recorded source timecode"), "{err}");
    assert!(!path.exists());
    let mut exact = plain;
    exact["reels"]["FILM01"]["source_start_timecode"] = json!("12:34:56:20");
    exact["record_start_timecode"] = json!("02:59:59:22");
    let out = call(&mut s, "export_reel_edl", exact);
    let e = &out["edit_map"][0];
    assert_eq!(e["source_in_tc"], "12:34:57:08");
    assert_eq!(e["source_out_tc"], "12:34:57:17");
    assert_eq!(e["record_in_tc"], "03:00:00:01");
    assert_eq!(e["record_out_tc"], "03:00:00:10");
    assert_eq!(
        out["reels"][0]["source_timecode_evidence"],
        "caller-provided"
    );
    assert_eq!(out["rate_num"], 24000);
    assert_eq!(out["rate_den"], 1001);
    let mut dst = session(fps);
    let i = call(
        &mut dst,
        "import_reel_edl",
        json!({"path":path,"reels":{"FILM01":{"path":raw,"source_start_timecode":"12:34:56:20"}}}),
    );
    let c = dst
        .project
        .find_clip(i["clips"][0]["clip_id"].as_str().unwrap())
        .unwrap();
    assert!((c.start - 3. / fps).abs() < 1e-12);
    assert!((c.duration - 9. / fps).abs() < 1e-12);
    assert!((c.in_point - 12. / fps).abs() < 1e-12);
    // An EDL grade comment is not a harmless label for a cut-only route.
    let text = std::fs::read_to_string(&path).unwrap();
    std::fs::write(
        &path,
        format!("{text}\n* ASC_SOP (1.0 1.0 1.0)(0.1 0 0)(1 1 1)\n"),
    )
    .unwrap();
    let before = serde_json::to_vec(&dst.project).unwrap();
    let e = dispatch(
        &mut dst,
        "import_reel_edl",
        &json!({"path":path,"reels":{"FILM01":{"path":raw,"source_start_timecode":"12:34:56:20"}}}),
    )
    .unwrap_err();
    assert!(e.contains("semantic EDL comment"), "{e}");
    assert_eq!(before, serde_json::to_vec(&dst.project).unwrap());
}
