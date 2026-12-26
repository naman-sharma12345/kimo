//! One process-wide stream; exercise start/seek/replacement in a single test.
//! Requires ffmpeg/ffprobe with libx264, as do the normal proxy integration tests.
use kimo_core::{commands::{dispatch, Session}, preview_stream, render};
use serde_json::{json, Value};
use std::{path::PathBuf, process::Command, time::{Duration, Instant}};

struct Fixture(PathBuf);
impl Drop for Fixture {
    fn drop(&mut self) { preview_stream::stop(); let _ = std::fs::remove_dir_all(&self.0); }
}
fn call(s: &mut Session, action: &str, args: Value) -> Value {
    dispatch(s, action, &args).unwrap_or_else(|e| panic!("{action}: {e}"))
}

#[test]
fn originals_mode_matches_export_at_vfr_cuts_and_survives_transport_edits() {
    let dir = std::env::temp_dir().join(format!("kimo-originals-{}-{}", std::process::id(), std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
    std::fs::create_dir(&dir).unwrap(); let _fixture = Fixture(dir.clone());
    let src = dir.join("camera.mp4"); let output = dir.join("stream");
    let res = Command::new("ffmpeg").args(["-v","error","-nostdin","-f","lavfi","-i",
        "testsrc2=s=192x108:r=12:d=3", "-vf","select=not(eq(mod(n\\,7)\\,3))","-fps_mode","vfr",
        "-c:v","libx264","-threads","1","-pix_fmt","yuv420p"]).arg(&src).output().expect("ffmpeg on PATH");
    assert!(res.status.success(), "{}", String::from_utf8_lossy(&res.stderr));
    let mut s = Session::new();
    call(&mut s,"project_set", json!({"width":192,"height":108,"fps":25}));
    let id = call(&mut s,"import_media",json!({"path":src}))["asset_id"].clone();
    let track = call(&mut s,"add_track",json!({}))["track_id"].clone();
    call(&mut s,"add_clip",json!({"track_id":track,"source_type":"media","asset_id":id,"in_point":0.13,"start":0,"duration":2.4}));
    call(&mut s,"proxy_generate",json!({"asset_id":id,"max_side":64,"path":dir.join("edit.mp4")}));
    call(&mut s,"proxy_set_enabled",json!({"enabled":true}));
    let normal = call(&mut s,"preview_stream",json!({"op":"start","dir":output,"scale":1}));
    assert_eq!(normal["media_mode"], "draft");
    let original = call(&mut s,"preview_stream",json!({"op":"start","dir":output,"scale":1,"media_mode":"originals"}));
    assert_ne!(normal["gen"],original["gen"],"restart cannot alias the old viewer files or ring");
    assert_eq!(original["media_mode"],"originals");
    let mut cache = render::Cache::new_export();
    render::prepare_export_range(&s.project,&mut cache,0.,2.2).unwrap();
    for index in [0,2,7,38,9,55,39] {
        let t = index as f64 / 25.;
        let expected = preview_stream::bmp(&render::export_frame_rgba8(&s.project,t,&cache).unwrap(),192,108);
        let f = call(&mut s,"preview_stream",json!({"op":"frame","time":t}));
        assert_eq!(f["index"],index);
        assert_eq!(std::fs::read(output.join(f["name"].as_str().unwrap())).unwrap(),expected,"original scrub at {index}");
    }
    // Check the asynchronous worker, not only the synchronous scrub path.
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        let r = call(&mut s,"preview_stream",json!({"op":"status"}));
        assert!(r["error"].is_null(), "{}", r["error"]);
        if let Some(f) = r["frames"].as_array().unwrap().iter().find(|f| f["index"]==2) {
            let expected = preview_stream::bmp(&render::export_frame_rgba8(&s.project,2./25.,&cache).unwrap(),192,108);
            assert_eq!(std::fs::read(output.join(f["name"].as_str().unwrap())).unwrap(),expected);
            assert_eq!(r["proxies"],json!([])); break;
        }
        assert!(Instant::now() < deadline,"originals playback did not prime");
        std::thread::sleep(Duration::from_millis(10));
    }
    let half = call(&mut s,"preview_stream",json!({"op":"update","time":0.5,"rate":0.5,"playing":true}));
    assert_eq!((&half["rate"],&half["audio_on"]),(&json!(0.5),&json!(false)));
    assert_ne!(half["gen"], original["gen"], "half speed and normal speed share stride, not audio");
    call(&mut s,"project_set",json!({"width":128,"height":72}));
    let resized = call(&mut s,"preview_stream",json!({"op":"update","time":0.5}));
    assert_eq!(resized["rate"],0.5); assert_eq!(resized["playing"],true);
    assert_ne!(resized["gen"],half["gen"]); assert_eq!(resized["media_mode"],"originals");
    assert!(dispatch(&mut s,"preview_stream",&json!({"op":"start","dir":output,"media_mode":"bad"})).is_err());
    assert_eq!(call(&mut s,"preview_stream",json!({"op":"stop"}))["stopped"],true);
    assert_eq!(std::fs::read_dir(&output).unwrap().count(),0);

    // BMP has no even-dimension requirement: scale 1 preserves the odd
    // project canvas, independently of subsampled source codec restrictions.
    let mut odd = Session::new();
    call(&mut odd,"project_set",json!({"width":17,"height":19,"fps":25}));
    let tr = call(&mut odd,"add_track",json!({}))["track_id"].clone();
    call(&mut odd,"add_clip",json!({"track_id":tr,"source_type":"solid","color":[0.2,0.6,0.1],"start":0,"duration":1}));
    let r = call(&mut odd,"preview_stream",json!({"op":"start","dir":output,"scale":1,"media_mode":"originals"}));
    assert_eq!((&r["width"],&r["height"]),(&json!(17),&json!(19)));
    let f = call(&mut odd,"preview_stream",json!({"op":"frame","time":0.32}));
    let bytes = std::fs::read(output.join(f["name"].as_str().unwrap())).unwrap();
    assert_eq!(bytes.len(),54+17*19*4);
    let mut cache = render::Cache::new_export();
    render::prepare_export_range(&odd.project,&mut cache,0.32,0.32).unwrap();
    assert_eq!(bytes,preview_stream::bmp(&render::export_frame_rgba8(&odd.project,0.32,&cache).unwrap(),17,19));
}
