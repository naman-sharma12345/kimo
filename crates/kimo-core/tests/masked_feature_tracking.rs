//! Actual native decode/dispatch metamorphic test. Two distinct lossless
//! originals differ only in explicitly hidden pixels. Masked features, loss
//! reasons, admission and robust fit must remain exactly identical.
use kimo_core::{
    commands::{dispatch, Session},
    effects::Frame,
};
use serde_json::{json, Value};
use std::{
    io::Write,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::atomic::{AtomicU64, Ordering},
};
const W: usize = 256;
const H: usize = 192;
const FPS: usize = 25;
struct Temp(PathBuf);
impl Temp {
    fn new() -> Self {
        static N: AtomicU64 = AtomicU64::new(0);
        loop {
            let p = std::env::temp_dir().join(format!(
                "kimo-masked-tracking-{}-{}",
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
fn hidden(frame: usize, x: usize, y: usize) -> bool {
    x < 2 * frame
        || y < frame
        || if frame == 1 {
            (80..138).contains(&x) && (55..111).contains(&y)
        } else {
            (109..127).contains(&x) && (78..92).contains(&y)
        }
}
fn texture() -> Vec<u8> {
    let mut seed = 0x135791u64;
    let noise: Vec<_> = (0..W * H)
        .map(|_| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed & 255) as f32
        })
        .collect();
    let mut t = vec![0u8; W * H];
    for y in 1..H - 1 {
        for x in 1..W - 1 {
            let mut s = 0.;
            for yy in y - 1..=y + 1 {
                for xx in x - 1..=x + 1 {
                    s += noise[yy * W + xx];
                }
            }
            t[y * W + x] = (3. * s / 9. - 256.).clamp(0., 255.).round() as u8;
        }
    }
    t
}
fn movie(path: &Path, variant: bool) {
    let t = texture();
    let mut child = Command::new("ffmpeg")
        .args([
            "-v", "error", "-f", "rawvideo", "-pix_fmt", "gray", "-s", "256x192", "-r", "25", "-i",
            "pipe:0", "-an", "-c:v", "ffv1", "-threads", "1", "-n",
        ])
        .arg(path)
        .stdin(Stdio::piped())
        .spawn()
        .expect("FFmpeg required");
    let mut pipe = child.stdin.take().unwrap();
    for frame in 0..4 {
        let mut pixels = vec![0u8; W * H];
        for y in 0..H {
            for x in 0..W {
                let i = y * W + x;
                pixels[i] = if hidden(frame, x, y) {
                    let a = ((x * 31 + y * 17 + frame * 29) & 255) as u8;
                    if variant {
                        255 - a
                    } else {
                        a
                    }
                } else {
                    t[(y - frame) * W + x - 2 * frame]
                };
            }
        }
        pipe.write_all(&pixels).unwrap();
    }
    drop(pipe);
    assert!(child.wait().unwrap().success());
}
fn mask(path: &Path, frame: usize) -> Value {
    let mut f = Frame::try_new(W, H).unwrap();
    for y in 0..H {
        for x in 0..W {
            let v = if hidden(frame, x, y) { 0. } else { 1. };
            f.d[(y * W + x) * 4..][..4].copy_from_slice(&[v, v, v, 1.]);
        }
    }
    let b = kimo_core::pixels::encode(&f).unwrap();
    std::fs::write(path, &b).unwrap();
    json!({"frame":frame,"visibility":{"path":path,"sha256":kimo_core::deps::sha256_hex(&b)}})
}
fn setup(path: &Path) -> (Session, Value) {
    let mut s = Session::new();
    call(
        &mut s,
        "project_set",
        json!({"width":W,"height":H,"fps":FPS,"render_quality":"current","hdr_tonemap":false,"color_tag_sanity":false,"frame_blend_conform":false}),
    );
    call(
        &mut s,
        "set_color_pipeline",
        json!({"settings":{"enabled":true,"input_transfer":0,"input_gamut":0,"working_gamut":0}}),
    );
    let t = call(&mut s, "add_track", json!({}))["track_id"].clone();
    let a = call(&mut s, "import_media", json!({"path":path}))["asset_id"].clone();
    let c=call(&mut s,"add_clip",json!({"track_id":t,"asset_id":a,"source_type":"media","start":0,"duration":4./FPS as f64,"fit":"stretch"}))["clip_id"].clone();
    (s, c)
}
fn req(c: &Value, media: &Path, masks: &[Value]) -> Value {
    json!({"clip_id":c,"expect_source_sha256":kimo_core::deps::sha256_hex(&std::fs::read(media).unwrap()),"start":0,"end":3,
        "roi":[20./W as f64,20./H as f64,(W-20)as f64/W as f64,20./H as f64,(W-20)as f64/W as f64,(H-20)as f64/H as f64,20./W as f64,(H-20)as f64/H as f64],
        "masks":masks,"max_features":180,"min_distance":4.,"window":5,"levels":2,"fb_threshold_px":0.12,"holdout_every":4,
        "min_train":12,"min_heldout":6,"min_train_hull_fraction":0.05,"min_heldout_hull_fraction":0.03,"max_heldout_p95_px":0.15})
}
fn fit(s: &mut Session, id: &Value, roi: &Value) -> Value {
    call(
        s,
        "fit_track_homography",
        json!({"track_id":id,"corners":roi,"smooth":0,"f_scale_px":0.08,"ransac_threshold_px":0.15,"include_rows":true}),
    )
}
#[test]
fn hidden_content_is_metamorphically_invisible_to_real_masked_tracking_and_fit() {
    let d = Temp::new();
    let a = d.0.join("hidden-a.mkv");
    let b = d.0.join("hidden-b.mkv");
    movie(&a, false);
    movie(&b, true);
    assert_ne!(std::fs::read(&a).unwrap(), std::fs::read(&b).unwrap());
    let masks: Vec<_> = (0..4)
        .map(|i| mask(&d.0.join(format!("mask-{i}.kimopx")), i))
        .collect();
    let (mut sa, ca) = setup(&a);
    let (mut sb, cb) = setup(&b);
    let ra = req(&ca, &a, &masks);
    let rb = req(&cb, &b, &masks);
    let before = serde_json::to_vec(&sa.project).unwrap();
    let undo = sa.undo.len();
    let ta = call(&mut sa, "track_features_masked", ra.clone());
    let tb = call(&mut sb, "track_features_masked", rb.clone());
    assert_ne!(
        ta["source_binding"]["file_sha256"],
        tb["source_binding"]["file_sha256"]
    );
    assert_eq!(ta["visibility"], tb["visibility"]);
    assert_eq!(ta["visibility"]["ready_for_fit"], true, "{ta}");
    assert!(
        ta["visibility"]["permanent_losses"]
            .as_array()
            .unwrap()
            .len()
            > 3
    );
    let ia = call(
        &mut sa,
        "track_set_info",
        json!({"track_id":ta["track_id"],"frames":[0,1,2,3],"include_status":true}),
    );
    let ib = call(
        &mut sb,
        "track_set_info",
        json!({"track_id":tb["track_id"],"frames":[0,1,2,3],"include_status":true}),
    );
    assert_eq!(ia["feature_data"], ib["feature_data"]);
    let mut lost = 0;
    for feat in ia["feature_data"].as_array().unwrap() {
        if let Some(i) = feat["died_at_frame"].as_u64() {
            lost += 1;
            assert!(feat["lost_reason"].as_str().is_some());
            let p = feat["positions"].as_array().unwrap();
            for v in &p[i as usize..] {
                assert_eq!(v["alive"], false);
                assert_eq!(v["xy"], p[i as usize - 1]["xy"]);
            }
        }
    }
    assert!(lost >= 4);
    let fa = fit(&mut sa, &ta["track_id"], &ra["roi"]);
    let fb = fit(&mut sb, &tb["track_id"], &rb["roi"]);
    assert_eq!(fa["summary"], fb["summary"]);
    let da = call(
        &mut sa,
        "fit_info",
        json!({"fit_id":fa["fit_id"],"frames":[0,1,2,3]}),
    );
    let db = call(
        &mut sb,
        "fit_info",
        json!({"fit_id":fb["fit_id"],"frames":[0,1,2,3]}),
    );
    for (i, (a, b)) in da["frames_data"]
        .as_array()
        .unwrap()
        .iter()
        .zip(db["frames_data"].as_array().unwrap())
        .enumerate()
    {
        assert_eq!(a["H_px"], b["H_px"]);
        let h: [[f64; 3]; 3] = serde_json::from_value(a["H_px"].clone()).unwrap();
        for (x, y) in [
            (35., 35.),
            (218., 37.),
            (218., 154.),
            (36., 151.),
            (120., 90.),
        ] {
            let w = h[2][0] * x + h[2][1] * y + h[2][2];
            let px = (h[0][0] * x + h[0][1] * y + h[0][2]) / w;
            let py = (h[1][0] * x + h[1][1] * y + h[1][2]) / w;
            assert!(
                (px - x - 2. * i as f64).hypot(py - y - i as f64) < 0.15,
                "known motion at {i} failed"
            );
        }
    }
    assert!(dispatch(
        &mut sa,
        "fit_track_homography",
        &json!({"track_id":ta["track_id"],"corners":ra["roi"],"sparse_frames":"carry"})
    )
    .unwrap_err()
    .contains("cannot carry"));
    assert!(
        dispatch(&mut sa, "ecc_refine_track", &json!({"fit_id":fa["fit_id"]}))
            .unwrap_err()
            .contains("unmasked ECC")
    );
    assert!(dispatch(
        &mut sa,
        "lk_residual_audit",
        &json!({"fit_id":fa["fit_id"]})
    )
    .unwrap_err()
    .contains("unmasked direct-anchor LK"));
    let mut strict = ra.clone();
    strict["min_train_hull_fraction"] = json!(0.99);
    let t = call(&mut sa, "track_features_masked", strict);
    assert_eq!(t["visibility"]["ready_for_fit"], false);
    assert!(dispatch(
        &mut sa,
        "fit_track_homography",
        &json!({"track_id":t["track_id"],"corners":ra["roi"]})
    )
    .unwrap_err()
    .contains("convex-hull coverage"));
    let mut malformed = ra.clone();
    malformed["masks"][1]["frame"] = json!(0);
    assert!(dispatch(&mut sa, "track_features_masked", &malformed)
        .unwrap_err()
        .contains("consecutive"));
    // Swap one visibility byte while retaining same file size and mtime;
    // exact revalidation must not trust a stat-based cache.
    let path = d.0.join("mask-2.kimopx");
    let old = std::fs::metadata(&path).unwrap().modified().unwrap();
    let mut bytes = std::fs::read(&path).unwrap();
    let at = 16 + (100 * W + 100) * 16;
    let val = if bytes[at..at + 4] == 1f32.to_le_bytes() {
        0f32
    } else {
        1f32
    };
    for j in 0..3 {
        bytes[at + 4 * j..at + 4 * j + 4].copy_from_slice(&val.to_le_bytes())
    }
    let mut file = std::fs::OpenOptions::new().write(true).open(&path).unwrap();
    file.write_all(&bytes).unwrap();
    file.set_times(std::fs::FileTimes::new().set_modified(old))
        .unwrap();
    drop(file);
    assert!(dispatch(
        &mut sa,
        "fit_track_homography",
        &json!({"track_id":ta["track_id"],"corners":ra["roi"]})
    )
    .unwrap_err()
    .contains("visibility frame 2"));
    assert!(dispatch(&mut sa,"apply_track_fit_matte",&json!({"fit_id":fa["fit_id"],"target_clip_id":ca,"points":[{"x":0.2,"y":0.25},{"x":0.4,"y":0.25},{"x":0.4,"y":0.45},{"x":0.2,"y":0.45}]})).unwrap_err().contains("visibility frame 2"));
    assert_eq!(serde_json::to_vec(&sa.project).unwrap(), before);
    assert_eq!(sa.undo.len(), undo);
}

#[test]
fn hidden_visibility_does_not_trust_subsampled_chroma_before_the_mask() {
    let d = Temp::new();
    let path = d.0.join("original.mkv");
    movie(&path, false);
    let subsampled = d.0.join("chroma420.mkv");
    assert!(Command::new("ffmpeg")
        .args(["-v", "error", "-threads", "1", "-i"])
        .arg(&path)
        .args(["-an", "-pix_fmt", "yuv420p", "-c:v", "ffv1", "-threads", "1", "-n"])
        .arg(&subsampled)
        .status()
        .unwrap()
        .success());
    let masks: Vec<_> = (0..4)
        .map(|i| mask(&d.0.join(format!("mask-{i}.kimopx")), i))
        .collect();
    let (mut s, c) = setup(&subsampled);
    let req = req(&c, &subsampled, &masks);
    let e = dispatch(&mut s, "track_features_masked", &req).unwrap_err();
    assert!(e.contains("subsampled/encoded chroma"), "{e}");
}
