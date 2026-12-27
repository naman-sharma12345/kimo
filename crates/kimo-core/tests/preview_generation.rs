//! Race the asynchronous preview worker against seeks, edits and stops.
//! Streams are process-global, so keep all cases in this one test.
#[path = "support/owned_media_temp.rs"]
mod owned_media_temp;
use kimo_core::{
    commands::{dispatch, Session},
    preview_stream as stream, render,
};
use serde_json::{json, Value};
use std::{
    path::PathBuf,
    time::{Duration, Instant},
};

struct Fixture(PathBuf);
impl Drop for Fixture {
    fn drop(&mut self) {
        stream::stop();
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn call(s: &mut Session, tool: &str, args: Value) -> Value {
    dispatch(s, tool, &args).unwrap_or_else(|e| panic!("{tool}: {e}"))
}

// Compare the complete BMP with independent full-size export followed by
// the original byte filter, including the alpha channel and top-down rows.
fn reference(s: &Session, frame: usize, scale: f64) -> Vec<u8> {
    let p = &s.project;
    let mut cache = render::Cache::new_export();
    let time = frame as f64 / p.fps;
    render::prepare_export_range(p, &mut cache, time, time).unwrap();
    let bytes = render::export_frame_rgba8(p, time, &cache).unwrap();
    let (w, h) = stream::draft_size(p.width, p.height, scale);
    let draft = kimo_core::ext::preview_range::box_downscale(
        &bytes,
        p.width as usize,
        p.height as usize,
        w,
        h,
    );
    stream::bmp(&draft, w, h)
}

#[test]
fn published_frames_follow_current_direction_and_revision_without_retired_files() {
    let fixture = Fixture(owned_media_temp::reserve("preview-generation"));
    let dir = &fixture.0;
    let mut s = Session::new();
    call(
        &mut s,
        "project_set",
        json!({"width":200,"height":112,"fps":25}),
    );
    let track = call(&mut s, "add_track", json!({}))["track_id"].clone();
    let id = call(
        &mut s,
        "add_shape",
        json!({"track_id":track,"shape":"rect","width":93,"height":47,
        "start":0,"duration":6,"fill":[1.0,0.45,0.21]}),
    )["clip_id"]
        .clone();
    call(
        &mut s,
        "set_keyframes",
        json!({"clip_id":id,"property":"x","keys":[{"t":0,"v":-80},{"t":6,"v":80}]}),
    );
    for (i, scale) in [0.25, 0.5, 0.37, 1.0].into_iter().enumerate() {
        let start = stream::start(&s.project, dir, scale, 0., 1., true).unwrap();
        for (at, rate) in [(4., -1.), (0.8, 2.), (2.6, 1.), (5., -2.)] {
            stream::update(&s.project, at, Some(rate), Some(true), true).unwrap();
            std::thread::sleep(Duration::from_millis(3));
        }
        call(
            &mut s,
            "set_property",
            json!({"clip_id":id,"property":"opacity","value":0.2+i as f64*0.18}),
        );
        let r = stream::update(&s.project, 4., Some(-1.), Some(false), true).unwrap();
        let generation = r["gen"].as_u64().unwrap();
        assert!(generation > start["gen"].as_u64().unwrap());
        let deadline = Instant::now() + Duration::from_secs(15);
        loop {
            let report = stream::update(&s.project, 4., None, None, false).unwrap();
            assert_eq!(report["gen"], generation);
            assert!(report["error"].is_null(), "{report}");
            if report["ready_ahead"].as_u64().unwrap() >= stream::PRIME as u64 {
                for (seq, item) in report["frames"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .take(stream::PRIME)
                    .enumerate()
                {
                    let index = 100 - seq;
                    assert_eq!(item["index"], index);
                    let name = item["name"].as_str().unwrap();
                    assert!(name.starts_with(&format!("{generation:016x}")));
                    assert_eq!(
                        std::fs::read(dir.join(name)).unwrap(),
                        reference(&s, index, scale),
                        "scale {scale} frame {index}"
                    );
                }
                break;
            }
            assert!(Instant::now() < deadline, "stream failed to fill: {report}");
            std::thread::sleep(Duration::from_millis(5));
        }
        // An uncached seek must also use the new revision and scale.
        let f = stream::frame(&s.project, 0.4).unwrap();
        assert_eq!(
            std::fs::read(dir.join(f["name"].as_str().unwrap())).unwrap(),
            reference(&s, 10, scale)
        );
        stream::update(&s.project, 0., Some(1.), Some(true), true).unwrap();
        stream::stop();
        assert!(std::fs::read_dir(dir).unwrap().next().is_none());
    }
    // Force an atomic rename failure beyond the paused priming window.
    // No failed frame or .part file should be published, and the next
    // generation must recover without rebuilding the stream.
    let started = stream::start(&s.project, dir, 0.5, 0., 1., false).unwrap();
    let epoch = started["gen"].as_u64().unwrap();
    let blocked = stream::PRIME + 1;
    let conflict = dir.join(format!("{epoch:016x}{blocked:016x}.bmp"));
    std::fs::create_dir(&conflict).unwrap();
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        let report = stream::update(&s.project, 0., None, Some(true), false).unwrap();
        if let Some(error) = report["error"].as_str() {
            assert!(error.contains("cannot write"), "{error}");
            assert!(report["frames"]
                .as_array()
                .unwrap()
                .iter()
                .all(|x| x["index"] != blocked));
            assert!(!conflict.with_extension("part").exists());
            break;
        }
        assert!(Instant::now() < deadline, "{report}");
        std::thread::sleep(Duration::from_millis(5));
    }
    std::fs::remove_dir(&conflict).unwrap();
    let restarted = stream::update(&s.project, 5., Some(-1.), Some(false), true).unwrap();
    assert_ne!(restarted["gen"], started["gen"]);
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        let report = stream::update(&s.project, 5., None, None, false).unwrap();
        assert!(report["error"].is_null(), "{report}");
        if report["ready_ahead"].as_u64().unwrap() > 0 {
            break;
        }
        assert!(Instant::now() < deadline, "{report}");
        std::thread::sleep(Duration::from_millis(5));
    }
    stream::stop();
    std::thread::sleep(Duration::from_millis(100));
    assert!(std::fs::read_dir(dir).unwrap().next().is_none());
}
