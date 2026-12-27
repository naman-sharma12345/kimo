//! Actual command: native lossless tracked pictures, explicit incomplete
//! donor visibility, exact original complement and no-clobber refusals.
use exr::prelude::read_first_rgba_layer_from_file;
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
const W: usize = 192;
const H: usize = 128;
const FPS: usize = 25;
struct Temp(PathBuf);
impl Temp {
    fn new() -> Self {
        static N: AtomicU64 = AtomicU64::new(0);
        loop {
            let p = std::env::temp_dir().join(format!(
                "kimo-donor-plate-{}-{}",
                std::process::id(),
                N.fetch_add(1, Ordering::Relaxed)
            ));
            match std::fs::create_dir(&p) {
                Ok(()) => return Self(p),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => panic!("{e}"),
            }
        }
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
fn inside(x: usize, y: usize) -> bool {
    (88..104).contains(&x) && (59..69).contains(&y)
}
fn blocked(frame: usize, x: usize, y: usize) -> bool {
    frame > 0 && (58..70).contains(&y) && [(88..91), (95..98), (102..105)][frame - 1].contains(&x)
}
fn texture() -> Vec<u8> {
    let mut seed = 0x1772654u64;
    let noise: Vec<_> = (0..W * H)
        .map(|_| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed & 255) as u8
        })
        .collect();
    let mut a = vec![112; W * H];
    for y in 1..H - 1 {
        for x in 1..W - 1 {
            if (76..117).contains(&x) && (48..81).contains(&y) {
                continue;
            }
            let mut sum = 0u32;
            for dy in y - 1..=y + 1 {
                for dx in x - 1..=x + 1 {
                    sum += u32::from(noise[dy * W + dx]);
                }
            }
            a[y * W + x] = ((sum / 9) as i32 * 3 - 256).clamp(0, 255) as u8;
        }
    }
    a
}
fn clip(path: &Path, tex: &[u8], clean: bool) {
    let mut child = Command::new("ffmpeg")
        .args([
            "-v", "error", "-f", "rawvideo", "-pix_fmt", "gray", "-s", "192x128", "-r", "25", "-i",
            "pipe:0", "-an", "-c:v", "ffv1", "-threads", "1", "-n",
        ])
        .arg(path)
        .stdin(Stdio::piped())
        .spawn()
        .expect("FFmpeg required");
    let mut pipe = child.stdin.take().unwrap();
    for frame in 0..if clean { 1 } else { 4 } {
        let mut out = vec![0u8; W * H];
        let dx = 2 * frame;
        let dy = frame;
        for y in 0..H - dy {
            for x in 0..W - dx {
                out[(y + dy) * W + x + dx] = if !clean && frame == 0 && inside(x, y) {
                    244
                } else if !clean && blocked(frame, x, y) {
                    8
                } else {
                    tex[y * W + x]
                };
            }
        }
        pipe.write_all(&out).unwrap();
    }
    drop(pipe);
    assert!(child.wait().unwrap().success());
}
fn mask(path: &Path, p: impl Fn(usize, usize) -> bool) -> Value {
    let mut f = Frame::try_new(W, H).unwrap();
    for y in 0..H {
        for x in 0..W {
            let v = if p(x, y) { 1. } else { 0. };
            f.d[(y * W + x) * 4..][..4].copy_from_slice(&[v, v, v, 1.]);
        }
    }
    let bytes = kimo_core::pixels::encode(&f).unwrap();
    std::fs::write(path, &bytes).unwrap();
    json!({"path":path,"sha256":kimo_core::deps::sha256_hex(&bytes)})
}
fn setup(path: &Path, frames: usize) -> (Session, Value) {
    let mut s = Session::new();
    call(
        &mut s,
        "project_set",
        json!({"width":W,"height":H,"fps":FPS,"render_quality":"current"}),
    );
    call(
        &mut s,
        "set_color_pipeline",
        json!({"settings":{"enabled":true,"input_transfer":0,"input_gamut":0,"working_gamut":0,"tone_map":false,"gamut_compress":false}}),
    );
    let t = call(&mut s, "add_track", json!({}))["track_id"].clone();
    let a = call(&mut s, "import_media", json!({"path":path}))["asset_id"].clone();
    let c=call(&mut s,"add_clip",json!({"track_id":t,"asset_id":a,"source_type":"media","start":0,"duration":frames as f64/FPS as f64,"fit":"stretch"}))["clip_id"].clone();
    (s, c)
}
fn frame(s: &mut Session) -> Frame {
    render::prepare_at(&s.project, &mut s.cache, Some(0.)).unwrap();
    render::render_frame_opts(&s.project, 0., &s.cache, true).unwrap()
}
fn pixels(path: &Path) -> Vec<[f32; 4]> {
    read_first_rgba_layer_from_file(
        path,
        |res, _| vec![[0f32; 4]; res.width() * res.height()],
        |buf, pos, (r, g, b, a): (f32, f32, f32, f32)| buf[pos.y() * W + pos.x()] = [r, g, b, a],
    )
    .unwrap()
    .layer_data
    .channel_data
    .pixels
}
#[test]
fn actual_measured_plate_join_uses_incomplete_donors_and_refuses_bad_proof() {
    let d = Temp::new();
    let tex = texture();
    let media = d.0.join("source.mkv");
    let truth = d.0.join("clean.mkv");
    clip(&media, &tex, false);
    clip(&truth, &tex, true);
    let (mut s, c) = setup(&media, 4);
    let original = frame(&mut s);
    let (mut clean, _) = setup(&truth, 1);
    let want = frame(&mut clean);
    let roi = json!([0.13, 0.15, 0.86, 0.15, 0.86, 0.85, 0.13, 0.85]);
    let track = call(
        &mut s,
        "track_features",
        json!({"clip_id":c,"roi":roi,"start":0,"end":3,"max_features":180,"min_distance":4,"window":9,"levels":2,"fb_threshold_px":0.12}),
    );
    let fit = call(
        &mut s,
        "fit_track_homography",
        json!({"track_id":track["track_id"],"corners":roi,"smooth":0,"f_scale_px":0.08,"ransac_threshold_px":0.15}),
    );
    let region = mask(&d.0.join("region.kimopx"), inside);
    let donors: Vec<_> = (1..=3)
        .map(|frame| {
            let visible = mask(&d.0.join(format!("visible-{frame}.kimopx")), |x, y| {
                x >= 2 * frame && y >= frame && !blocked(frame, x - 2 * frame, y - frame)
            });
            json!({"frame":frame,"visibility":visible})
        })
        .collect();
    let dst = d.0.join("plate.exr");
    let before = serde_json::to_vec(&s.project).unwrap();
    let undo = s.undo.len();
    let req = json!({"fit_id":fit["fit_id"],"expect_source_sha256":track["source_binding"]["file_sha256"],"target_frame":0,"region":region,"donors":donors,
        "min_visible_donors":2,"max_disagreement":0.15,"min_heldout":6,"max_heldout_p95_px":0.25,"path":dst});
    let report = call(&mut s, "assemble_planar_donor_plate", req.clone());
    assert_eq!(report["selected_pixels"], 160);
    assert_eq!(report["min_visible_seen"], 2);
    assert_eq!(report["outside_pixels_exact"], W * H - 160);
    let out = pixels(&dst);
    for y in 0..H {
        for x in 0..W {
            let i = y * W + x;
            let expected = if inside(x, y) {
                &want.d[i * 4..][..4]
            } else {
                &original.d[i * 4..][..4]
            };
            assert_eq!(
                out[i].map(f32::to_bits),
                <[f32; 4]>::try_from(expected).unwrap().map(f32::to_bits),
                "{x},{y}"
            );
        }
    }
    let saved = std::fs::read(&dst).unwrap();
    assert!(dispatch(&mut s, "assemble_planar_donor_plate", &req)
        .unwrap_err()
        .contains("already exists"));
    assert_eq!(std::fs::read(&dst).unwrap(), saved);
    let refused = d.0.join("refused.exr");
    let mut bad = req.clone();
    bad["path"] = json!(refused);
    bad["donors"][1]["frame"] = bad["donors"][0]["frame"].clone();
    assert!(dispatch(&mut s, "assemble_planar_donor_plate", &bad)
        .unwrap_err()
        .contains("distinct"));
    bad = req.clone();
    bad["path"] = json!(refused);
    bad["region"]["sha256"] = json!("0".repeat(64));
    assert!(dispatch(&mut s, "assemble_planar_donor_plate", &bad)
        .unwrap_err()
        .contains("SHA256"));
    bad = req.clone();
    bad["path"] = json!(refused);
    bad["min_visible_donors"] = json!(3);
    assert!(dispatch(&mut s, "assemble_planar_donor_plate", &bad)
        .unwrap_err()
        .contains("insufficient visible donor"));
    assert!(!refused.exists());
    assert_eq!(serde_json::to_vec(&s.project).unwrap(), before);
    assert_eq!(s.undo.len(), undo);
    let mut f = std::fs::OpenOptions::new()
        .append(true)
        .open(&media)
        .unwrap();
    f.write_all(b"changed-original").unwrap();
    drop(f);
    bad = req;
    bad["path"] = json!(refused);
    assert!(dispatch(&mut s, "assemble_planar_donor_plate", &bad)
        .unwrap_err()
        .contains("source"));
    assert!(!refused.exists());
}

#[test]
fn donor_plate_refuses_legacy_decoder_color_controls_before_fit_or_file_checkout() {
    let d = Temp::new();
    let mut s = Session::new();
    call(
        &mut s,
        "project_set",
        json!({"width":W,"height":H,"fps":FPS,"render_quality":"current"}),
    );
    call(
        &mut s,
        "set_color_pipeline",
        json!({"settings":{"enabled":true,"input_transfer":0,"input_gamut":0,"working_gamut":0}}),
    );
    let path = d.0.join("never-created.exr");
    // Deliberately missing fit and masks: active legacy transforms must be
    // rejected for the radiometric reason first, not after any I/O.
    let req = json!({"fit_id":"missing-review-fit","expect_source_sha256":"0".repeat(64),"target_frame":0,
        "region":{"path":d.0.join("missing-region.kimopx"),"sha256":"0".repeat(64)},
        "donors":[{"frame":1,"visibility":{"path":d.0.join("missing-visible-1.kimopx"),"sha256":"0".repeat(64)}},
                  {"frame":2,"visibility":{"path":d.0.join("missing-visible-2.kimopx"),"sha256":"0".repeat(64)}}],
        "min_visible_donors":2,"max_disagreement":0.15,"min_heldout":6,"max_heldout_p95_px":0.25,"path":path});
    for (hdr, tag, reason) in [
        (true, false, "hdr_tonemap=false"),
        (false, true, "color_tag_sanity=false"),
    ] {
        s.project.hdr_tonemap = hdr;
        s.project.color_tag_sanity = tag;
        let before = serde_json::to_vec(&s.project).unwrap();
        let undo = s.undo.len();
        let e = dispatch(&mut s, "assemble_planar_donor_plate", &req).unwrap_err();
        assert!(
            e.contains("scene-linear radiometry") && e.contains(reason),
            "{e}"
        );
        assert_eq!(serde_json::to_vec(&s.project).unwrap(), before);
        assert_eq!(s.undo.len(), undo);
        assert!(!path.exists());
    }
    s.project.hdr_tonemap = false;
    s.project.color_tag_sanity = false;
    assert!(dispatch(&mut s, "assemble_planar_donor_plate", &req)
        .unwrap_err()
        .contains("unknown explicit donor fit"));
    assert!(!path.exists());
}
