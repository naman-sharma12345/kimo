//! Actual native two separately masked tracking regions -> joint editable
//! hard Boolean vector matte, independent convex clipping full-frame oracle.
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
static SHOT_TESTS: std::sync::Mutex<()> = std::sync::Mutex::new(());
const W: usize = 256;
const H: usize = 192;
const FPS: f64 = 25.;
const FRAMES: usize = 4;
const FX0: usize = 90;
const FX1: usize = 220;
const FY0: usize = 44;
const FY1: usize = 158;
const BG: [(i32, i32); 4] = [(0, 0), (1, 1), (2, 1), (3, 2)];
const FG: [(i32, i32); 4] = [(0, 0), (-2, 1), (-3, 2), (-4, 3)];
const SHAPES: [[[f64; 2]; 4]; 2] = [
    [
        [30.25, 29.5],
        [139.75, 29.5],
        [139.75, 168.25],
        [30.25, 168.25],
    ],
    [
        [118.25, 57.75],
        [202.5, 57.75],
        [202.5, 135.5],
        [118.25, 135.5],
    ],
];
struct Temp(PathBuf);
impl Temp {
    fn new() -> Self {
        static N: AtomicU64 = AtomicU64::new(0);
        loop {
            let p = std::env::temp_dir().join(format!(
                "kimo-joint-roto-{}-{}",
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
fn c(s: &mut Session, n: &str, a: Value) -> Value {
    dispatch(s, n, &a).unwrap_or_else(|e| panic!("{n}: {e}"))
}
fn texture(mut seed: u64) -> Vec<u8> {
    let v = (0..W * H)
        .map(|_| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed & 255) as f64
        })
        .collect::<Vec<_>>();
    let mut out = vec![0; W * H];
    for y in 1..H - 1 {
        for x in 1..W - 1 {
            let mut q = 0.;
            for j in y - 1..=y + 1 {
                for i in x - 1..=x + 1 {
                    q += v[j * W + i];
                }
            }
            out[y * W + x] = (q / 9. * 3. - 256.).round().clamp(0., 255.) as u8;
        }
    }
    out
}
fn window(x: i32, y: i32, x0: i32, y0: i32, x1: i32, y1: i32) -> bool {
    x >= x0 && x < x1 && y >= y0 && y < y1
}
fn prepare(dir: &Path) -> (PathBuf, [Vec<Value>; 2]) {
    let path = dir.join("planes.mkv");
    let mut child = Command::new("ffmpeg")
        .args([
            "-v", "error", "-f", "rawvideo", "-pix_fmt", "gray", "-s", "256x192", "-r", "25", "-i",
            "pipe:0", "-an", "-c:v", "ffv1", "-threads", "1", "-n",
        ])
        .arg(&path)
        .stdin(Stdio::piped())
        .spawn()
        .expect("FFmpeg required");
    let mut pipe = child.stdin.take().unwrap();
    let t0 = texture(12345);
    let t1 = texture(0x712651);
    let mut masks = [Vec::new(), Vec::new()];
    for f in 0..FRAMES {
        let (bx, by) = BG[f];
        let (fx, fy) = FG[f];
        let mut raster = vec![0; W * H];
        let mut m = [Frame::new(W, H), Frame::new(W, H)];
        for y in 0..H as i32 {
            for x in 0..W as i32 {
                let k = y as usize * W + x as usize;
                let valid_bg = window(x - bx, y - by, 0, 0, W as i32, H as i32);
                let in_fg = window(
                    x - fx,
                    y - fy,
                    FX0 as i32,
                    FY0 as i32,
                    FX1 as i32,
                    FY1 as i32,
                );
                if valid_bg {
                    raster[k] = t0[(y - by) as usize * W + (x - bx) as usize];
                }
                if in_fg {
                    raster[k] = t1[(y - fy) as usize * W + (x - fx) as usize];
                }
                let vis_bg = valid_bg
                    && !window(
                        x - fx,
                        y - fy,
                        FX0 as i32 - 2,
                        FY0 as i32 - 2,
                        FX1 as i32 + 2,
                        FY1 as i32 + 2,
                    );
                let vis_fg = window(
                    x - fx,
                    y - fy,
                    FX0 as i32 + 2,
                    FY0 as i32 + 2,
                    FX1 as i32 - 2,
                    FY1 as i32 - 2,
                );
                for (j, v) in [vis_bg, vis_fg].into_iter().enumerate() {
                    let z = if v { 1. } else { 0. };
                    m[j].d[4 * k..4 * k + 4].copy_from_slice(&[z, z, z, 1.]);
                }
            }
        }
        pipe.write_all(&raster).unwrap();
        for j in 0..2 {
            let p = dir.join(format!("mask-{j}-{f}.kimopx"));
            let b = kimo_core::pixels::encode(&m[j]).unwrap();
            std::fs::write(&p, &b).unwrap();
            masks[j].push(
                json!({"frame":f,"visibility":{"path":p,"sha256":kimo_core::deps::sha256_hex(&b)}}),
            );
        }
    }
    drop(pipe);
    assert!(child.wait().unwrap().success());
    (path, masks)
}
fn roi(j: usize) -> [f64; 8] {
    let (x0, y0, x1, y1) = if j == 0 {
        (20, 18, 236, 174)
    } else {
        (FX0 + 5, FY0 + 5, FX1 - 5, FY1 - 5)
    };
    [
        x0 as f64 / W as f64,
        y0 as f64 / H as f64,
        x1 as f64 / W as f64,
        y0 as f64 / H as f64,
        x1 as f64 / W as f64,
        y1 as f64 / H as f64,
        x0 as f64 / W as f64,
        y1 as f64 / H as f64,
    ]
}
fn setup(
    path: &Path,
    masks: &[Vec<Value>; 2],
) -> (Session, Value, Value, Value, [[[[f64; 3]; 3]; FRAMES]; 2]) {
    let mut s = Session::new();
    c(
        &mut s,
        "project_set",
        json!({"width":W,"height":H,"fps":FPS,"render_quality":"current","hdr_tonemap":false,"color_tag_sanity":false,"frame_blend_conform":false,"adaptive_denoise":false}),
    );
    c(
        &mut s,
        "set_color_pipeline",
        json!({"settings":{"enabled":true,"input_transfer":0,"input_gamut":0,"working_gamut":0}}),
    );
    let asset = c(&mut s, "import_media", json!({"path":path}))["asset_id"].clone();
    let tr = c(&mut s, "add_track", json!({}))["track_id"].clone();
    let clip=c(&mut s,"add_clip",json!({"track_id":tr,"asset_id":asset,"source_type":"media","start":0.,"duration":FRAMES as f64/FPS,"fit":"stretch"}))["clip_id"].clone();
    c(&mut s, "pin_original_media", json!({"asset_ids":[asset]}));
    let source_sha = kimo_core::deps::sha256_hex(&std::fs::read(path).unwrap());
    let mut planes = Vec::new();
    let mut hs = [[[[0.; 3]; 3]; FRAMES]; 2];
    for j in 0..2 {
        let r = roi(j);
        let t = c(
            &mut s,
            "track_features_masked",
            json!({"clip_id":clip,"expect_source_sha256":source_sha,"start":0,"end":3,"roi":r,"masks":masks[j],"max_features":220,"min_distance":4.,"window":5,"levels":2,"fb_threshold_px":0.12,"holdout_every":4,"min_train":12,"min_heldout":6,"min_train_hull_fraction":0.05,"min_heldout_hull_fraction":0.03,"max_heldout_p95_px":0.25}),
        );
        assert_eq!(t["visibility"]["ready_for_fit"], true);
        let f = c(
            &mut s,
            "fit_track_homography",
            json!({"track_id":t["track_id"],"corners":r,"smooth":0,"f_scale_px":0.05,"ransac_threshold_px":0.10,"min_train":12}),
        );
        assert!(f["summary"]["fit_worst_frame_p95_px"].as_f64().unwrap() < 0.25);
        let info = c(
            &mut s,
            "fit_info",
            json!({"fit_id":f["fit_id"],"frames":[0,1,2,3]}),
        );
        for i in 0..FRAMES {
            for a in 0..3 {
                for b in 0..3 {
                    hs[j][i][a][b] = info["frames_data"][i]["H_px"][a][b].as_f64().unwrap();
                }
            }
        }
        let points = SHAPES[j]
            .iter()
            .map(|p| json!({"x":p[0]/W as f64,"y":p[1]/H as f64}))
            .collect::<Vec<_>>();
        planes.push(json!({"id":if j==0{"screen"}else{"holdout"},"fit_id":f["fit_id"],"points":points,"tolerance_px":0.001}));
    }
    let req = json!({"target_clip_id":clip,"expect_source_sha256":source_sha,"planes":planes,"expression":{"op":"subtract","args":["screen","holdout"]},"output":"matte","min_heldout":6,"max_heldout_p95_px":0.25,"include_rows":true});
    (s, clip, asset, req, hs)
}
fn frame(s: &mut Session, i: usize) -> Frame {
    let t = i as f64 / FPS;
    render::prepare_at(&s.project, &mut s.cache, Some(t)).unwrap();
    render::render_frame_opts(&s.project, t, &s.cache, true).unwrap()
}
fn mapped(h: [[f64; 3]; 3], p: [f64; 2]) -> [f64; 2] {
    let v: [f64; 3] = std::array::from_fn(|i| h[i][0] * p[0] + h[i][1] * p[1] + h[i][2]);
    [v[0] / v[2], v[1] / v[2]]
}
fn cross(a: [f64; 2], b: [f64; 2], p: [f64; 2]) -> f64 {
    (b[0] - a[0]) * (p[1] - a[1]) - (b[1] - a[1]) * (p[0] - a[0])
}
fn clip(p: &[[f64; 2]], q: &[[f64; 2]]) -> Vec<[f64; 2]> {
    let mut a = p.to_vec();
    for j in 0..q.len() {
        if a.is_empty() {
            break;
        }
        let u = q[j];
        let v = q[(j + 1) % q.len()];
        let mut out = Vec::new();
        for k in 0..a.len() {
            let x = a[k];
            let y = a[(k + 1) % a.len()];
            let dx = cross(u, v, x);
            let dy = cross(u, v, y);
            if dx >= 0. {
                out.push(x);
            }
            if (dx >= 0.) != (dy >= 0.) {
                let t = dx / (dx - dy);
                out.push([x[0] + (y[0] - x[0]) * t, x[1] + (y[1] - x[1]) * t]);
            }
        }
        a = out;
    }
    a
}
fn area(p: &[[f64; 2]]) -> f64 {
    if p.len() < 3 {
        return 0.;
    }
    p.iter()
        .enumerate()
        .map(|(i, a)| {
            let b = p[(i + 1) % p.len()];
            a[0] * b[1] - a[1] * b[0]
        })
        .sum::<f64>()
        .abs()
        * 0.5
}
#[test]
fn full_native_measured_boolean_coverage_and_reader_guards() {
    let _serial = SHOT_TESTS.lock().unwrap_or_else(|e| e.into_inner());
    let d = Temp::new();
    let (path, masks) = prepare(&d.0);
    let (mut s, clip_id, asset, req, hs) = setup(&path, &masks);
    let before = serde_json::to_vec(&s.project).unwrap();
    let history = s.undo.len();
    let mut duplicate = req.clone();
    duplicate["planes"][1]["fit_id"] = req["planes"][0]["fit_id"].clone();
    assert!(dispatch(&mut s, "apply_track_fit_roto_set", &duplicate)
        .unwrap_err()
        .contains("distinct"));
    assert_eq!(before, serde_json::to_vec(&s.project).unwrap());
    let plan = c(&mut s, "apply_track_fit_roto_set", req.clone());
    assert_eq!(plan["ready"], true);
    assert_eq!(plan["measured_geometry_frames"], FRAMES);
    assert_eq!(history, s.undo.len());
    assert_eq!(before, serde_json::to_vec(&s.project).unwrap());
    // Deliberately warm an ordinary pinned-original export cache before
    // installing the joint graph. It must not count as immutable-source
    // provenance, even though its pixels and content hash are correct.
    let mut warm = render::Cache::new_export();
    render::prepare_original_scrub_frame(&s.project, &mut warm, 0.).unwrap();
    let misses = warm.decode_window_miss_count();
    let mut apply = req.clone();
    apply["dry_run"] = json!(false);
    apply["expect_revision"] = plan["revision"].clone();
    apply["expect_plan_sha256"] = json!("0".repeat(64));
    assert!(dispatch(&mut s, "apply_track_fit_roto_set", &apply)
        .unwrap_err()
        .contains("plan_drift"));
    assert_eq!(before, serde_json::to_vec(&s.project).unwrap());
    apply["expect_plan_sha256"] = plan["plan_sha256"].clone();
    let result = c(&mut s, "apply_track_fit_roto_set", apply);
    assert_eq!(result["applied"], true);
    assert_eq!(s.undo.len(), history + 1);
    assert!(render::render_frame_opts(&s.project, 0., &warm, true)
        .err()
        .unwrap()
        .contains("immutable SHA256 snapshot picture"));
    render::prepare_original_scrub_frame(&s.project, &mut warm, 0.).unwrap();
    assert!(
        warm.decode_window_miss_count() > misses,
        "ordinary warmed decode was reused"
    );
    let warm_words = render::render_frame_opts(&s.project, 0., &warm, true)
        .unwrap()
        .d;
    // A warm export scope deliberately retains ordinary pin proofs. Replace
    // the prepared original with different same-size bytes and restore its
    // precise mtime. Both a later window and a warm frame hit must recheck
    // content; the failed preparation cannot leave a qualifying frame.
    let original = std::fs::read(&path).unwrap();
    let mut decoy = original.clone();
    let n = decoy.len();
    decoy[n - 1] ^= 1;
    let mtime = std::fs::metadata(&path).unwrap().modified().unwrap();
    let stamp = kimo_core::proxy::stamp(&path).unwrap();
    let replace = |bytes: &[u8]| {
        std::fs::write(&path, bytes).unwrap();
        std::fs::OpenOptions::new()
            .write(true)
            .open(&path)
            .unwrap()
            .set_times(std::fs::FileTimes::new().set_modified(mtime))
            .unwrap();
        assert_eq!(kimo_core::proxy::stamp(&path).unwrap(), stamp);
    };
    for requested in [1. / FPS, 0.] {
        replace(&decoy);
        assert!(
            render::prepare_original_scrub_frame(&s.project, &mut warm, requested)
                .unwrap_err()
                .contains("original SHA256 verification")
        );
        assert!(render::render_frame_opts(&s.project, 0., &warm, true).is_err());
        replace(&original);
        render::prepare_original_scrub_frame(&s.project, &mut warm, 0.).unwrap();
        assert_eq!(
            render::render_frame_opts(&s.project, 0., &warm, true)
                .unwrap()
                .d,
            warm_words
        );
    }
    let mut render_words = Vec::new();
    let mut max: f64 = 0.;
    for i in 0..FRAMES {
        let a = SHAPES[0].map(|p| mapped(hs[0][i], p));
        let b = SHAPES[1].map(|p| mapped(hs[1][i], p));
        for (j, pl) in [a, b].iter().enumerate() {
            let shift = if j == 0 { BG[i] } else { FG[i] };
            for (k, p) in pl.iter().enumerate() {
                assert!(
                    (p[0] - SHAPES[j][k][0] - shift.0 as f64)
                        .hypot(p[1] - SHAPES[j][k][1] - shift.1 as f64)
                        < 0.10
                );
            }
        }
        let intersection = clip(&a, &b);
        let f = frame(&mut s, i);
        for y in 0..H {
            for x in 0..W {
                let x0 = x as f64;
                let y0 = y as f64;
                let q = [[x0, y0], [x0 + 1., y0], [x0 + 1., y0 + 1.], [x0, y0 + 1.]];
                let truth = area(&clip(&a, &q)) - area(&clip(&intersection, &q));
                let p = &f.d[4 * (y * W + x)..4 * (y * W + x) + 4];
                assert_eq!(p[0], p[1]);
                assert_eq!(p[1], p[2]);
                assert_eq!(p[3], 1.);
                max = max.max((f64::from(p[0]) - truth).abs());
            }
        }
        render_words.push(f.d);
    }
    assert!(max < 2e-6, "full native hard Boolean area error {max}");
    let after = serde_json::to_vec(&s.project).unwrap();
    assert!(dispatch(
        &mut s,
        "unpin_original_media",
        &json!({"asset_ids":[asset]})
    )
    .unwrap_err()
    .contains("SHA256 pin"));
    assert_eq!(after, serde_json::to_vec(&s.project).unwrap());
    let mut tamper = plan["graph"].clone();
    tamper["nodes"][0]["params"]["planes"][0]["shape"]["keys"][1]["quad"][0][0] = json!(0.09);
    assert!(dispatch(
        &mut s,
        "add_vfx_graph",
        &json!({"clip_id":clip_id,"effect_id":result["effect_id"],"graph":tamper})
    )
    .unwrap_err()
    .contains("measured quad hash"));
    assert_eq!(after, serde_json::to_vec(&s.project).unwrap());
    let project = d.0.join("joint.kimo");
    c(&mut s, "save_project", json!({"path":project}));
    let mut v: Value = serde_json::from_slice(&std::fs::read(&project).unwrap()).unwrap();
    assert_eq!(v["kimo"]["schema_version"], 23);
    let mut loaded = Session::new();
    c(&mut loaded, "load_project", json!({"path":project}));
    for i in 0..FRAMES {
        assert_eq!(render_words[i], frame(&mut loaded, i).d);
    }
    v["kimo"]["schema_version"] = json!(22);
    let bad = d.0.join("downgraded.kimo");
    std::fs::write(&bad, serde_json::to_vec(&v).unwrap()).unwrap();
    assert!(dispatch(&mut loaded, "load_project", &json!({"path":bad}))
        .unwrap_err()
        .contains("schema_version 23"));
}

#[test]
fn sealed_shared_measurement_exact_per_plane_tracks_fit_and_atomic_authoring() {
    let _serial = SHOT_TESTS.lock().unwrap_or_else(|e| e.into_inner());
    let d = Temp::new();
    let (path, masks) = prepare(&d.0);
    let (mut s, clip, _asset, mut req, hs) = setup(&path, &masks);
    let before = serde_json::to_vec(&s.project).unwrap();
    let history = s.undo.len();
    let count = |s: &mut Session| {
        c(s, "track_set_info", json!({}))["track_sets"]
            .as_array()
            .unwrap()
            .len()
    };
    let initial = count(&mut s);
    let roles = ["screen", "holdout"];
    let batch = json!({"clip_id":clip,"expect_source_sha256":req["expect_source_sha256"],"start":0,"end":3,"planes":(0..2).map(|j|json!({"id":roles[j],"roi":roi(j),"masks":masks[j],"max_features":220,"min_distance":4.,"window":5,"levels":2,"fb_threshold_px":0.12,"holdout_every":4,"min_train":12,"min_heldout":6,"min_train_hull_fraction":0.05,"min_heldout_hull_fraction":0.03,"max_heldout_p95_px":0.25})).collect::<Vec<_>>()});
    let mut bad = batch.clone();
    bad["planes"][1]["masks"][3]["visibility"]["sha256"] = json!("0".repeat(64));
    assert!(dispatch(&mut s, "track_features_masked_set", &bad)
        .unwrap_err()
        .contains("reviewed SHA256"));
    assert_eq!(count(&mut s), initial);
    let mut bad = batch.clone();
    bad["planes"][1]["id"] = json!("screen");
    assert!(dispatch(&mut s, "track_features_masked_set", &bad)
        .unwrap_err()
        .contains("distinct"));
    assert_eq!(count(&mut s), initial);
    let mut bad = batch.clone();
    bad["expect_source_sha256"] = json!("0".repeat(64));
    assert!(dispatch(&mut s, "track_features_masked_set", &bad)
        .unwrap_err()
        .contains("snapshot SHA256"));
    assert_eq!(count(&mut s), initial);
    let out = c(&mut s, "track_features_masked_set", batch.clone());
    assert_eq!(out["published"], true);
    assert_eq!(out["native_decode_launches"], 1);
    assert_eq!(out["decoded_frames"].as_array().unwrap().len(), FRAMES);
    assert_eq!(count(&mut s), initial + 2);
    assert_eq!(before, serde_json::to_vec(&s.project).unwrap());
    assert_eq!(history, s.undo.len());
    // Compare the entire independently decoded registered raster digest,
    // all feature words/losses/roles/statuses and subsequent measured fits.
    let mut cache = render::Cache::new();
    render::prepare_range(&s.project, &mut cache, 0., 3. / FPS).unwrap();
    let fr = cache.frames_of(clip.as_str().unwrap()).unwrap();
    for i in 0..FRAMES {
        let mut sh = kimo_core::deps::Sha256::new();
        for v in fr.get_float(i).unwrap() {
            sh.update(&v.to_bits().to_le_bytes());
        }
        assert_eq!(
            out["decoded_frames"][i]["rgba_f32le_sha256"],
            sh.finish_hex()
        );
        assert_eq!(
            out["decoded_frames"][i]["rgba8_sha256"],
            kimo_core::deps::sha256_hex(fr.get(i).unwrap())
        );
    }
    let mut sealed = req.clone();
    sealed["require_sealed_measurement"] = json!(true);
    assert!(dispatch(&mut s, "apply_track_fit_roto_set", &sealed)
        .unwrap_err()
        .contains("legacy tracks cannot be upgraded"));
    for j in 0..2 {
        let oldfit = c(
            &mut s,
            "fit_info",
            json!({"fit_id":req["planes"][j]["fit_id"]}),
        );
        let old = c(
            &mut s,
            "track_set_info",
            json!({"track_id":oldfit["track_id"],"frames":[0,1,2,3],"include_status":true}),
        );
        let new = c(
            &mut s,
            "track_set_info",
            json!({"track_id":out["planes"][j]["track_id"],"frames":[0,1,2,3],"include_status":true}),
        );
        assert_eq!(old["feature_data"], new["feature_data"]);
        assert_eq!(old["source_binding"], new["source_binding"]);
        assert!(old["visibility"].get("measurement_source").is_none());
        assert_eq!(
            new["visibility"]["measurement_source"]["batch_id"],
            out["batch_id"]
        );
        assert_eq!(
            new["visibility"]["measurement_source"]["plane_id"],
            roles[j]
        );
        assert_eq!(new["visibility"]["rows"], old["visibility"]["rows"]);
        assert_eq!(
            new["visibility"]["permanent_losses"],
            old["visibility"]["permanent_losses"]
        );
        let fit = c(
            &mut s,
            "fit_track_homography",
            json!({"track_id":out["planes"][j]["track_id"],"corners":roi(j),"smooth":0,"f_scale_px":0.05,"ransac_threshold_px":0.10,"min_train":12}),
        );
        let info = c(
            &mut s,
            "fit_info",
            json!({"fit_id":fit["fit_id"],"frames":[0,1,2,3]}),
        );
        for i in 0..FRAMES {
            assert_eq!(info["frames_data"][i]["H_px"], json!(hs[j][i]));
        }
        sealed["planes"][j]["fit_id"] = fit["fit_id"].clone();
    }
    let mut wrong = sealed.clone();
    wrong["planes"][1]["id"] = json!("wrong-role");
    assert!(dispatch(&mut s, "apply_track_fit_roto_set", &wrong)
        .unwrap_err()
        .contains("sealed role/source/profile mismatch"));
    // Separate acquisition of the same bytes is not the same reviewed batch.
    let other = c(&mut s, "track_features_masked_set", batch);
    let f = c(
        &mut s,
        "fit_track_homography",
        json!({"track_id":other["planes"][1]["track_id"],"corners":roi(1),"smooth":0,"f_scale_px":0.05,"ransac_threshold_px":0.10,"min_train":12}),
    );
    let mut mix = sealed.clone();
    mix["planes"][1]["fit_id"] = f["fit_id"].clone();
    assert!(dispatch(&mut s, "apply_track_fit_roto_set", &mix)
        .unwrap_err()
        .contains("one common acquisition batch"));
    // Native W25 geometry from legacy independently measured references.
    let plan = c(&mut s, "apply_track_fit_roto_set", req.clone());
    req["dry_run"] = json!(false);
    req["expect_revision"] = plan["revision"].clone();
    req["expect_plan_sha256"] = plan["plan_sha256"].clone();
    let applied = c(&mut s, "apply_track_fit_roto_set", req);
    let reference = (0..FRAMES).map(|i| frame(&mut s, i).d).collect::<Vec<_>>();
    c(
        &mut s,
        "remove_effect",
        json!({"clip_id":clip,"effect_id":applied["effect_id"]}),
    );
    let plan = c(&mut s, "apply_track_fit_roto_set", sealed.clone());
    assert_eq!(plan["measurement_source"]["batch_id"], out["batch_id"]);
    sealed["dry_run"] = json!(false);
    sealed["expect_revision"] = plan["revision"].clone();
    sealed["expect_plan_sha256"] = plan["plan_sha256"].clone();
    let mut downgraded = sealed.clone();
    downgraded["require_sealed_measurement"] = json!(false);
    assert!(dispatch(&mut s, "apply_track_fit_roto_set", &downgraded)
        .unwrap_err()
        .contains("plan_drift"));
    c(&mut s, "apply_track_fit_roto_set", sealed);
    for i in 0..FRAMES {
        assert_eq!(frame(&mut s, i).d, reference[i]);
    }
}

fn texture_frame(w: usize, h: usize) -> Frame {
    let mut f = Frame::new(w, h);
    for y in 0..h {
        for x in 0..w {
            let k = 4 * (y * w + x);
            f.d[k..k + 4].copy_from_slice(&[
                (x % 11) as f32 * 0.17 - 0.2,
                (y % 7) as f32 * 0.31,
                (x + y) as f32 * 0.01,
                ((x + 2 * y) % 5) as f32 * 0.25,
            ]);
        }
    }
    f
}
fn independent_insert(
    host: &[f32],
    tex: &Frame,
    screen: [[f64; 3]; 3],
    hold: [[f64; 3]; 3],
) -> (Vec<f32>, Vec<bool>) {
    let occ = SHAPES[1].map(|p| mapped(hold, p));
    let (x0, y0) = (SHAPES[0][0][0], SHAPES[0][0][1]);
    let (dw, dh) = (SHAPES[0][2][0] - x0, SHAPES[0][2][1] - y0);
    let vertex = |x: usize, y: usize| {
        mapped(
            screen,
            [
                x0 + dw * x as f64 / tex.w as f64,
                y0 + dh * y as f64 / tex.h as f64,
            ],
        )
    };
    let mut acc = vec![[0f64; 4]; W * H];
    for ty in 0..tex.h {
        for tx in 0..tex.w {
            let q = [
                vertex(tx, ty),
                vertex(tx + 1, ty),
                vertex(tx + 1, ty + 1),
                vertex(tx, ty + 1),
            ];
            let minx = q
                .iter()
                .map(|p| p[0])
                .fold(f64::INFINITY, f64::min)
                .floor()
                .clamp(0., W as f64) as usize;
            let maxx = q
                .iter()
                .map(|p| p[0])
                .fold(f64::NEG_INFINITY, f64::max)
                .ceil()
                .clamp(0., W as f64) as usize;
            let miny = q
                .iter()
                .map(|p| p[1])
                .fold(f64::INFINITY, f64::min)
                .floor()
                .clamp(0., H as f64) as usize;
            let maxy = q
                .iter()
                .map(|p| p[1])
                .fold(f64::NEG_INFINITY, f64::max)
                .ceil()
                .clamp(0., H as f64) as usize;
            let t = &tex.d[(ty * tex.w + tx) * 4..(ty * tex.w + tx) * 4 + 4];
            for y in miny..maxy {
                for x in minx..maxx {
                    let (x0, y0) = (x as f64, y as f64);
                    let cell = [[x0, y0], [x0 + 1., y0], [x0 + 1., y0 + 1.], [x0, y0 + 1.]];
                    let pc = clip(&q, &cell);
                    let visible = (area(&pc) - area(&clip(&pc, &occ))).max(0.);
                    let weight = visible * t[3] as f64;
                    let a = &mut acc[y * W + x];
                    a[3] += weight;
                    for j in 0..3 {
                        a[j] += weight * t[j] as f64;
                    }
                }
            }
        }
    }
    let mut result = host.to_vec();
    let mut exact = vec![false; W * H];
    for (i, a) in acc.iter().enumerate() {
        let ia = a[3];
        if ia <= 1e-10 {
            exact[i] = ia == 0.;
            continue;
        }
        let ba = (1. - ia) * host[i * 4 + 3] as f64;
        let oa = ia + ba;
        for j in 0..3 {
            result[4 * i + j] = ((a[j] + ba * host[4 * i + j] as f64) / oa) as f32;
        }
        result[4 * i + 3] = oa as f32;
    }
    (result, exact)
}
#[test]
fn sealed_projective_textured_insert_native_oracle_relocation_and_refusal() {
    let _serial = SHOT_TESTS.lock().unwrap_or_else(|e| e.into_inner());
    let d = Temp::new();
    let (path, masks) = prepare(&d.0);
    let (mut s, clip, asset, old, hs) = setup(&path, &masks);
    let source = (0..FRAMES).map(|i| frame(&mut s, i).d).collect::<Vec<_>>();
    let source_sha = old["expect_source_sha256"].clone();
    let roles = ["screen", "holdout"];
    let batch = json!({"clip_id":clip,"expect_source_sha256":source_sha,"start":0,"end":3,"planes":(0..2).map(|j|json!({"id":roles[j],"roi":roi(j),"masks":masks[j],"max_features":220,"min_distance":4.,"window":5,"levels":2,"fb_threshold_px":0.12,"holdout_every":4,"min_train":12,"min_heldout":6,"min_train_hull_fraction":0.05,"min_heldout_hull_fraction":0.03,"max_heldout_p95_px":0.25})).collect::<Vec<_>>()});
    let sealed = c(&mut s, "track_features_masked_set", batch.clone());
    let mut planes = old["planes"].clone();
    for j in 0..2 {
        let f = c(
            &mut s,
            "fit_track_homography",
            json!({"track_id":sealed["planes"][j]["track_id"],"corners":roi(j),"smooth":0,"f_scale_px":0.05,"ransac_threshold_px":0.10,"min_train":12}),
        );
        planes[j]["fit_id"] = f["fit_id"].clone();
    }
    let tex = texture_frame(160, 160);
    let texpath = d.0.join("insert.kimopx");
    let bytes = kimo_core::pixels::encode(&tex).unwrap();
    std::fs::write(&texpath, &bytes).unwrap();
    let sha = kimo_core::deps::sha256_hex(&bytes);
    let req = json!({"target_clip_id":clip,"expect_source_sha256":source_sha,"planes":planes,"screen_id":"screen","texture_path":texpath,"expect_texture_sha256":sha,"texture_width":tex.w,"texture_height":tex.h,"texture_working_gamut":0,"min_heldout":6,"max_heldout_p95_px":0.25,"include_rows":true});
    let before = serde_json::to_vec(&s.project).unwrap();
    let old_history = s.undo.len();
    let mut bad = req.clone();
    bad["planes"] = old["planes"].clone();
    assert!(dispatch(&mut s, "apply_track_fit_plate_insert", &bad)
        .unwrap_err()
        .contains("legacy tracks cannot be upgraded"));
    let mut bad = req.clone();
    bad["expect_texture_sha256"] = json!("0".repeat(64));
    assert!(dispatch(&mut s, "apply_track_fit_plate_insert", &bad)
        .unwrap_err()
        .contains("texture SHA/raster verification"));
    let mut bad = req.clone();
    bad["texture_working_gamut"] = json!(1);
    assert!(dispatch(&mut s, "apply_track_fit_plate_insert", &bad)
        .unwrap_err()
        .contains("working gamut"));
    let small = d.0.join("tiny.kimopx");
    let tiny = kimo_core::pixels::encode(&texture_frame(8, 8)).unwrap();
    std::fs::write(&small, &tiny).unwrap();
    let mut bad = req.clone();
    bad["texture_path"] = json!(small);
    bad["texture_width"] = json!(8);
    bad["texture_height"] = json!(8);
    bad["expect_texture_sha256"] = json!(kimo_core::deps::sha256_hex(&tiny));
    assert!(dispatch(&mut s, "apply_track_fit_plate_insert", &bad)
        .unwrap_err()
        .contains("minification-only"));
    assert_eq!(before, serde_json::to_vec(&s.project).unwrap());
    assert_eq!(old_history, s.undo.len());
    let plan = c(&mut s, "apply_track_fit_plate_insert", req.clone());
    assert_eq!(plan["ready"], true);
    assert_eq!(plan["measurement_source"]["batch_id"], sealed["batch_id"]);
    assert_eq!(plan["measured_geometry_frames"], FRAMES);
    assert_eq!(plan["area_rows"].as_array().unwrap().len(), FRAMES);
    assert_eq!(before, serde_json::to_vec(&s.project).unwrap());
    let mut apply = req;
    apply["dry_run"] = json!(false);
    apply["expect_revision"] = plan["revision"].clone();
    apply["expect_plan_sha256"] = json!("0".repeat(64));
    assert!(dispatch(&mut s, "apply_track_fit_plate_insert", &apply)
        .unwrap_err()
        .contains("plan_drift"));
    assert_eq!(before, serde_json::to_vec(&s.project).unwrap());
    apply["expect_plan_sha256"] = plan["plan_sha256"].clone();
    let result = c(&mut s, "apply_track_fit_plate_insert", apply);
    assert_eq!(result["applied"], true);
    assert_eq!(s.undo.len(), old_history + 1);
    let mut actual = Vec::new();
    let mut worst: f64 = 0.;
    let mut total_exact = 0;
    for i in 0..FRAMES {
        let f = frame(&mut s, i).d;
        let (oracle, exact) = independent_insert(&source[i], &tex, hs[0][i], hs[1][i]);
        for (a, b) in f.iter().zip(&oracle) {
            worst = worst.max((f64::from(*a) - f64::from(*b)).abs());
        }
        let exact_count = exact.iter().filter(|v| **v).count();
        assert!(exact_count > 30_000);
        for j in 0..W * H {
            if exact[j] {
                assert_eq!(&f[4 * j..4 * j + 4], &source[i][4 * j..4 * j + 4]);
            }
        }
        total_exact += exact_count;
        actual.push(f);
    }
    assert!(
        worst < 2e-6,
        "full native plate insert independent projected texture oracle {worst}"
    );
    println!("plate insert 786432 independent full RGBA words max {worst}, {total_exact} untouched pixels");
    c(&mut s, "undo", json!({}));
    assert_eq!(frame(&mut s, 0).d, source[0]);
    c(&mut s, "redo", json!({}));
    assert_eq!(frame(&mut s, 3).d, actual[3]);
    let project = d.0.join("plate-insert.kimo");
    c(&mut s, "save_project", json!({"path":project}));
    let mut v: Value = serde_json::from_slice(&std::fs::read(&project).unwrap()).unwrap();
    assert_eq!(v["kimo"]["schema_version"], 25);
    let mut missing = v.clone();
    missing["tracks"][0]["clips"][0]["effects"][0]["strings"]
        .as_object_mut()
        .unwrap()
        .remove("aux_path");
    let malformed = d.0.join("malformed-insert.kimo");
    std::fs::write(&malformed, serde_json::to_vec(&missing).unwrap()).unwrap();
    let mut offline = Session::new();
    assert!(
        dispatch(&mut offline, "load_project", &json!({"path":malformed}))
            .unwrap_err()
            .contains("registered external verified KIMOPX texture path")
    );
    v["kimo"]["schema_version"] = json!(24);
    let bad = d.0.join("downgraded-insert.kimo");
    std::fs::write(&bad, serde_json::to_vec(&v).unwrap()).unwrap();
    let mut loaded = Session::new();
    assert!(dispatch(&mut loaded, "load_project", &json!({"path":bad}))
        .unwrap_err()
        .contains("schema_version 25"));
    // Neither legacy partial-hash collection nor the existing restricted
    // verified package supports this combined input profile. Never unpin
    // to bypass that strict refusal. Explicitly copy/hash both files,
    // use native verified original-media relink, then set the registered
    // texture dependency to a relative location in the saved project.
    let snapshot = serde_json::to_vec(&s.project).unwrap();
    assert!(dispatch(
        &mut s,
        "collect_project",
        &json!({"dest_dir":d.0.join("legacy-collect")})
    )
    .unwrap_err()
    .contains("content-pinned originals require verified original path transfer"));
    assert!(dispatch(
        &mut s,
        "collect_verified_original_media",
        &json!({"dest_dir":d.0.join("verified-collect")})
    )
    .unwrap_err()
    .contains("external dependency"));
    assert_eq!(snapshot, serde_json::to_vec(&s.project).unwrap());
    let dest = d.0.join("relocated-project");
    std::fs::create_dir(&dest).unwrap();
    let new_source = dest.join("planes.mkv");
    let new_texture = dest.join("insert.kimopx");
    std::fs::copy(&path, &new_source).unwrap();
    std::fs::copy(&texpath, &new_texture).unwrap();
    assert_eq!(
        kimo_core::deps::sha256_hex(&std::fs::read(&new_source).unwrap()),
        source_sha.as_str().unwrap()
    );
    assert_eq!(
        kimo_core::deps::sha256_hex(&std::fs::read(&new_texture).unwrap()),
        sha
    );
    let paths = json!({(asset.as_str().unwrap()):new_source});
    let plan = c(&mut s, "plan_verified_media_relink", json!({"paths":paths}));
    assert_eq!(plan["verified_count"], 1);
    assert_eq!(
        c(
            &mut s,
            "apply_verified_media_relink",
            json!({"paths":paths,"plan_id":plan["plan_id"]})
        )["relinked"],
        1
    );
    assert_eq!(c(&mut s, "verify_original_media", json!({}))["verified"], 1);
    let relocated_project = dest.join("project.kimo");
    c(&mut s, "save_project", json!({"path":relocated_project}));
    let mut moved: Value =
        serde_json::from_slice(&std::fs::read(&relocated_project).unwrap()).unwrap();
    let strings = &mut moved["tracks"][0]["clips"][0]["effects"][0]["strings"];
    assert_eq!(strings["aux_path"], json!(texpath));
    strings["aux_path"] = json!("insert.kimopx");
    std::fs::write(&relocated_project, serde_json::to_vec(&moved).unwrap()).unwrap();
    c(
        &mut loaded,
        "load_project",
        json!({"path":relocated_project}),
    );
    assert_eq!(
        c(&mut loaded, "verify_original_media", json!({}))["verified"],
        1
    );
    let dep = loaded
        .project
        .external_refs()
        .into_iter()
        .find(|r| r.field.ends_with(".strings.aux_path"))
        .expect("texture exact external dependency missing");
    let relocated = PathBuf::from(loaded.project.resolve(&dep.path));
    // Windows may resolve a short 8.3 TEMP name to its canonical
    // verbatim long path. Compare the actual relocated path identity,
    // not spelling, then verify the bytes and native frames below.
    assert_eq!(
        relocated.canonicalize().unwrap(),
        new_texture.canonicalize().unwrap()
    );
    assert_eq!(
        PathBuf::from(
            loaded
                .project
                .resolve(&loaded.project.assets[asset.as_str().unwrap()].path)
        ).canonicalize().unwrap(),
        new_source.canonicalize().unwrap()
    );
    assert_eq!(
        kimo_core::deps::sha256_hex(&std::fs::read(&relocated).unwrap()),
        sha
    );
    for i in 0..FRAMES {
        assert_eq!(frame(&mut loaded, i).d, actual[i]);
    }
    // Warm valid native host cache cannot hide an actual same-stat texture
    // edit. Keep exact byte extent/mtime but change a real FLOAT sample.
    let mtime = std::fs::metadata(&relocated).unwrap().modified().unwrap();
    let stamp = kimo_core::proxy::stamp(&relocated).unwrap();
    let mut decoy = bytes.clone();
    decoy[16..20].copy_from_slice(&0.8f32.to_le_bytes());
    let replace = |v: &[u8]| {
        std::fs::write(&relocated, v).unwrap();
        std::fs::OpenOptions::new()
            .write(true)
            .open(&relocated)
            .unwrap()
            .set_times(std::fs::FileTimes::new().set_modified(mtime))
            .unwrap();
        assert_eq!(kimo_core::proxy::stamp(&relocated).unwrap(), stamp);
    };
    replace(&decoy);
    render::prepare_at(&loaded.project, &mut loaded.cache, Some(0.)).unwrap();
    assert!(
        render::render_frame_opts(&loaded.project, 0., &loaded.cache, true)
            .err()
            .unwrap()
            .contains("texture SHA/raster verification")
    );
    replace(&bytes);
    assert_eq!(frame(&mut loaded, 0).d, actual[0]);
}

// Independent symmetric positive seven-point degree-five triangle rule.
// Unlike the engine's denominator-bound Duffy quadrature and convex
// difference partition, this oracle performs fixed high-order integration
// on direct source sample-center reconstruction and subtracts each
// holdout-intersection integral. The fixture's projective motion is mild.
fn oracle_bilinear_polygon(poly: &[[f64; 2]], sample: &impl Fn([f64; 2]) -> [f64; 4]) -> [f64; 4] {
    let mut sum = [0.; 4];
    if poly.len() < 3 {
        return sum;
    }
    let mut add = |b: [f64; 3], w: f64, q: [[f64; 2]; 3]| {
        let p = std::array::from_fn(|j| q[0][j] * b[0] + q[1][j] * b[1] + q[2][j] * b[2]);
        let z = sample(p);
        for j in 0..4 {
            sum[j] += z[j] * w;
        }
    };
    for i in 1..poly.len() - 1 {
        let q = [poly[0], poly[i], poly[i + 1]];
        let ar = cross(q[0], q[1], q[2]).abs() * 0.5;
        if ar == 0. {
            continue;
        }
        add([1. / 3.; 3], ar * 0.225, q);
        for (a, b, w) in [
            (0.059715871789770, 0.470142064105115, 0.132394152788506),
            (0.797426985353087, 0.101286507323456, 0.125939180544827),
        ] {
            for j in 0..3 {
                let mut l = [b; 3];
                l[j] = a;
                add(l, ar * w, q);
            }
        }
    }
    sum
}
fn independent_bilinear_insert(
    host: &[f32],
    tex: &Frame,
    screen: [[f64; 3]; 3],
    hold: [[f64; 3]; 3],
) -> (Vec<f32>, Vec<bool>) {
    let occ = SHAPES[1].map(|p| mapped(hold, p));
    let (x0, y0) = (SHAPES[0][0][0], SHAPES[0][0][1]);
    let (dw, dh) = (SHAPES[0][2][0] - x0, SHAPES[0][2][1] - y0);
    let axis = |q: usize, n: usize| {
        if q == 0 {
            0.
        } else if q == n + 1 {
            1.
        } else {
            (q as f64 - 0.5) / n as f64
        }
    };
    let vertex =
        |x: usize, y: usize| mapped(screen, [x0 + dw * axis(x, tex.w), y0 + dh * axis(y, tex.h)]);
    let sample = |p: [f64; 2]| {
        // Independently solve the two inverse homogeneous equations in
        // the actual reference chart, not the engine inverse matrix.
        let (a, b, c) = (
            screen[0][0] - p[0] * screen[2][0],
            screen[0][1] - p[0] * screen[2][1],
            p[0] * screen[2][2] - screen[0][2],
        );
        let (d, e, f) = (
            screen[1][0] - p[1] * screen[2][0],
            screen[1][1] - p[1] * screen[2][1],
            p[1] * screen[2][2] - screen[1][2],
        );
        let det = a * e - b * d;
        let u =
            (((c * e - b * f) / det - x0) / dw * tex.w as f64 - 0.5).clamp(0., (tex.w - 1) as f64);
        let v =
            (((a * f - c * d) / det - y0) / dh * tex.h as f64 - 0.5).clamp(0., (tex.h - 1) as f64);
        let (ix, iy) = (u.floor() as usize, v.floor() as usize);
        let (jx, jy) = ((ix + 1).min(tex.w - 1), (iy + 1).min(tex.h - 1));
        let (s, t) = (u - ix as f64, v - iy as f64);
        let mut acc = [0.; 4];
        for (i, j, w) in [
            (ix, iy, (1. - s) * (1. - t)),
            (jx, iy, s * (1. - t)),
            (jx, jy, s * t),
            (ix, jy, (1. - s) * t),
        ] {
            let x = &tex.d[4 * (j * tex.w + i)..4 * (j * tex.w + i) + 4];
            let alpha = w * x[3] as f64;
            for z in 0..3 {
                acc[z] += alpha * x[z] as f64;
            }
            acc[3] += alpha;
        }
        acc
    };
    let mut acc = vec![[0.; 4]; W * H];
    for ty in 0..=tex.h {
        for tx in 0..=tex.w {
            let q = [
                vertex(tx, ty),
                vertex(tx + 1, ty),
                vertex(tx + 1, ty + 1),
                vertex(tx, ty + 1),
            ];
            let minx = q
                .iter()
                .map(|p| p[0])
                .fold(f64::INFINITY, f64::min)
                .floor()
                .clamp(0., W as f64) as usize;
            let maxx = q
                .iter()
                .map(|p| p[0])
                .fold(f64::NEG_INFINITY, f64::max)
                .ceil()
                .clamp(0., W as f64) as usize;
            let miny = q
                .iter()
                .map(|p| p[1])
                .fold(f64::INFINITY, f64::min)
                .floor()
                .clamp(0., H as f64) as usize;
            let maxy = q
                .iter()
                .map(|p| p[1])
                .fold(f64::NEG_INFINITY, f64::max)
                .ceil()
                .clamp(0., H as f64) as usize;
            for y in miny..maxy {
                for x in minx..maxx {
                    let (x0, y0) = (x as f64, y as f64);
                    let px = [[x0, y0], [x0 + 1., y0], [x0 + 1., y0 + 1.], [x0, y0 + 1.]];
                    let pc = clip(&q, &px);
                    let oc = clip(&pc, &occ);
                    if area(&pc) - area(&oc) <= 1e-12 {
                        continue;
                    }
                    let a = oracle_bilinear_polygon(&pc, &sample);
                    let b = oracle_bilinear_polygon(&oc, &sample);
                    for j in 0..4 {
                        acc[y * W + x][j] += a[j] - b[j];
                    }
                }
            }
        }
    }
    let mut result = host.to_vec();
    let mut exterior = vec![false; W * H];
    for (i, a) in acc.iter().enumerate() {
        let ia = a[3].clamp(0., 1.);
        if ia <= 1e-12 {
            exterior[i] = a[3] == 0. || a[3].abs() < 1e-14;
            continue;
        }
        let ba = (1. - ia) * host[4 * i + 3] as f64;
        let oa = ia + ba;
        for j in 0..3 {
            result[4 * i + j] = ((a[j] + ba * host[4 * i + j] as f64) / oa) as f32;
        }
        result[4 * i + 3] = oa as f32;
    }
    (result, exterior)
}
#[test]
fn sealed_projective_bilinear_insert_native_magnification_and_schema() {
    let _serial = SHOT_TESTS.lock().unwrap_or_else(|e| e.into_inner());
    let d = Temp::new();
    let (path, masks) = prepare(&d.0);
    let (mut s, clip, _asset, old, hs) = setup(&path, &masks);
    let original = (0..FRAMES).map(|i| frame(&mut s, i).d).collect::<Vec<_>>();
    let source_sha = old["expect_source_sha256"].clone();
    let roles = ["screen", "holdout"];
    let batch = json!({"clip_id":clip,"expect_source_sha256":source_sha,"start":0,"end":3,"planes":(0..2).map(|j|json!({"id":roles[j],"roi":roi(j),"masks":masks[j],"max_features":220,"min_distance":4.,"window":5,"levels":2,"fb_threshold_px":0.12,"holdout_every":4,"min_train":12,"min_heldout":6,"min_train_hull_fraction":0.05,"min_heldout_hull_fraction":0.03,"max_heldout_p95_px":0.25})).collect::<Vec<_>>()});
    let sealed = c(&mut s, "track_features_masked_set", batch);
    let mut planes = old["planes"].clone();
    for j in 0..2 {
        let f = c(
            &mut s,
            "fit_track_homography",
            json!({"track_id":sealed["planes"][j]["track_id"],"corners":roi(j),"smooth":0,"f_scale_px":0.05,"ransac_threshold_px":0.10,"min_train":12}),
        );
        planes[j]["fit_id"] = f["fit_id"].clone();
    }
    // Intentionally low horizontal resolution, high vertical resolution:
    // same measured insert mixes magnification and minification.
    let mut tex = texture_frame(9, 160);
    for t in tex.d.chunks_exact_mut(4) {
        if t[3] == 0. {
            t[0] = 800.;
            t[1] = -700.;
            t[2] = 900.;
        }
    }
    let texpath = d.0.join("mixed.kimopx");
    let bytes = kimo_core::pixels::encode(&tex).unwrap();
    std::fs::write(&texpath, &bytes).unwrap();
    let sha = kimo_core::deps::sha256_hex(&bytes);
    let req = json!({"target_clip_id":clip,"expect_source_sha256":source_sha,"planes":planes,"screen_id":"screen","texture_path":texpath,"expect_texture_sha256":sha,"texture_width":tex.w,"texture_height":tex.h,"texture_working_gamut":0,"min_heldout":6,"max_heldout_p95_px":0.25,"include_rows":true});
    let before = serde_json::to_vec(&s.project).unwrap();
    let history = s.undo.len();
    assert!(dispatch(&mut s, "apply_track_fit_plate_insert", &req)
        .unwrap_err()
        .contains("minification-only"));
    let mut bad = req.clone();
    bad["texture_filter"] = json!("unverified");
    assert!(dispatch(&mut s, "apply_track_fit_plate_insert", &bad).is_err());
    assert_eq!(before, serde_json::to_vec(&s.project).unwrap());
    assert_eq!(history, s.undo.len());
    let mut req = req;
    req["texture_filter"] = json!("projected_bilinear_integral");
    let mut soft_req = req.clone();
    let mut moving_req = req.clone();
    let plan = c(&mut s, "apply_track_fit_plate_insert", req.clone());
    assert_eq!(plan["measurement_source"]["batch_id"], sealed["batch_id"]);
    for row in plan["area_rows"].as_array().unwrap() {
        assert!(
            row["max_projected_interpolation_cell_edge_px"]
                .as_f64()
                .unwrap()
                > 1.
        );
        assert!(
            row["max_relative_basis_quadrature_error_bound"]
                .as_f64()
                .unwrap()
                <= 1e-8
        );
        assert!(row["quadrature_evaluations"].as_u64().unwrap() > 0);
        assert!(row.get("max_projected_texel_edge_px").is_none());
    }
    assert_eq!(before, serde_json::to_vec(&s.project).unwrap());
    req["dry_run"] = json!(false);
    req["expect_revision"] = plan["revision"].clone();
    req["expect_plan_sha256"] = json!("0".repeat(64));
    assert!(dispatch(&mut s, "apply_track_fit_plate_insert", &req)
        .unwrap_err()
        .contains("plan_drift"));
    req["expect_plan_sha256"] = plan["plan_sha256"].clone();
    assert_eq!(
        c(&mut s, "apply_track_fit_plate_insert", req)["applied"],
        true
    );
    let mut actual = Vec::new();
    let mut worst: f64 = 0.;
    let mut untouched = 0;
    for i in 0..FRAMES {
        let f = frame(&mut s, i).d;
        let (refp, exterior) = independent_bilinear_insert(&original[i], &tex, hs[0][i], hs[1][i]);
        for (a, b) in f.iter().zip(&refp) {
            worst = worst.max((f64::from(*a) - f64::from(*b)).abs());
        }
        for (j, z) in exterior.iter().enumerate() {
            if *z {
                assert_eq!(&f[4 * j..4 * j + 4], &original[i][4 * j..4 * j + 4]);
                untouched += 1;
            }
        }
        actual.push(f);
    }
    println!(
        "bilinear native {} words max {worst}, {untouched} untouched",
        FRAMES * W * H * 4
    );
    assert!(worst < 2e-6);
    c(&mut s, "undo", json!({}));
    assert_eq!(frame(&mut s, 0).d, original[0]);
    c(&mut s, "redo", json!({}));
    assert_eq!(frame(&mut s, 3).d, actual[3]);
    let saved = d.0.join("bilinear.kimo");
    c(&mut s, "save_project", json!({"path":saved}));
    let mut p: Value = serde_json::from_slice(&std::fs::read(&saved).unwrap()).unwrap();
    assert_eq!(p["kimo"]["schema_version"], 26);
    let mut loaded = Session::new();
    c(&mut loaded, "load_project", json!({"path":saved}));
    for i in 0..FRAMES {
        assert_eq!(frame(&mut loaded, i).d, actual[i]);
    }
    p["kimo"]["schema_version"] = json!(25);
    let downgraded = d.0.join("old-schema.kimo");
    std::fs::write(&downgraded, serde_json::to_vec(&p).unwrap()).unwrap();
    assert!(
        dispatch(&mut loaded, "load_project", &json!({"path":downgraded}))
            .unwrap_err()
            .contains("schema_version 26")
    );

    // Exercise soft authoring with this SAME measured two-plane fixture.
    // Hard-only document and rendered controls above still require schema 26.
    c(&mut s, "undo", json!({}));
    soft_req["soft_holdouts"] = json!([{"role_id":"holdout","edges":[
        {"inner_px":1.25,"outer_px":4.0},{"inner_px":2.0,"outer_px":0.5},
        {"inner_px":3.5,"outer_px":1.25},{"inner_px":0.75,"outer_px":5.0}]}]);
    let before = serde_json::to_vec(&s.project).unwrap();
    let history = s.undo.len();
    for invalid in [
        json!([]),
        json!([{"role_id":"screen","edges":soft_req["soft_holdouts"][0]["edges"]}]),
        json!([{"role_id":"holdout","edges":[]}]),
    ] {
        let mut bad = soft_req.clone();
        bad["soft_holdouts"] = invalid;
        assert!(dispatch(&mut s, "apply_track_fit_plate_insert", &bad).is_err());
        assert_eq!(serde_json::to_vec(&s.project).unwrap(), before);
        assert_eq!(s.undo.len(), history);
    }
    let soft = c(&mut s, "apply_track_fit_plate_insert", soft_req.clone());
    assert_ne!(soft["plan_sha256"], plan["plan_sha256"]);
    for row in soft["area_rows"].as_array().unwrap() {
        assert!(
            row["integrated_holdout_transmission_area"]
                .as_f64()
                .unwrap()
                > 0.
        );
        assert!(row.get("visible_geometric_area").is_none());
        assert_eq!(
            row["visibility_profile"],
            "projected_convex_miter_smoothstep_v1"
        );
    }
    soft_req["dry_run"] = json!(false);
    soft_req["expect_revision"] = soft["revision"].clone();
    soft_req["expect_plan_sha256"] = soft["plan_sha256"].clone();
    let mut changed = soft_req.clone();
    changed["soft_holdouts"][0]["edges"][0]["outer_px"] = json!(7.0);
    assert!(dispatch(&mut s, "apply_track_fit_plate_insert", &changed)
        .unwrap_err()
        .contains("plan_drift"));
    assert_eq!(
        c(&mut s, "apply_track_fit_plate_insert", soft_req)["applied"],
        true
    );
    let soft_frame = frame(&mut s, 0).d;
    assert!(
        soft_frame
            .chunks_exact(4)
            .zip(actual[0].chunks_exact(4))
            .filter(|(a, b)| *a != *b)
            .count()
            > 50
    );
    c(&mut s, "undo", json!({}));
    assert_eq!(frame(&mut s, 0).d, original[0]);
    c(&mut s, "redo", json!({}));
    assert_eq!(frame(&mut s, 0).d, soft_frame);
    let saved = d.0.join("soft.kimo");
    c(&mut s, "save_project", json!({"path":saved}));
    let mut doc: Value = serde_json::from_slice(&std::fs::read(&saved).unwrap()).unwrap();
    assert_eq!(doc["kimo"]["schema_version"], 27);
    let mut loaded = Session::new();
    c(&mut loaded, "load_project", json!({"path":saved}));
    assert_eq!(frame(&mut loaded, 0).d, soft_frame);
    doc["kimo"]["schema_version"] = json!(26);
    std::fs::write(&saved, serde_json::to_vec(&doc).unwrap()).unwrap();
    assert!(
        dispatch(&mut loaded, "load_project", &json!({"path":saved}))
            .unwrap_err()
            .contains("schema_version 27")
    );

    // Same measured raw host, this time with a four-member reviewed
    // moving texture on the exact original 25/1 clock.
    c(&mut s, "undo", json!({}));
    let directory = d.0.join("moving-exr");
    std::fs::create_dir(&directory).unwrap();
    let mut members = Vec::new();
    let mut seq_textures = Vec::new();
    for i in 0..FRAMES {
        let mut tex = texture_frame(9, 160);
        for p in tex.d.chunks_exact_mut(4) {
            p[0] += i as f32 * 0.75;
            p[1] -= i as f32 * 0.125;
        }
        let n = 101 + i;
        let file = format!("frame_{n:08}.exr");
        let path = directory.join(&file);
        kimo_core::color::interchange::write_exr(
            &tex,
            path.to_str().unwrap(),
            0,
            s.project.color_pipeline.reference_white,
        )
        .unwrap();
        let raw = std::fs::read(&path).unwrap();
        members.push(json!({"frame":n,"file":file,"bytes":raw.len(),"sha256":kimo_core::deps::sha256_hex(&raw)}));
        seq_textures.push(tex);
    }
    let manifest = directory.join("manifest.json");
    let m = json!({"schema":"kimo.verified-exr-sequence.1","width":9,"height":160,"first_frame":101,"rate":{"num":25,"den":1},"transfer":"scene_linear","gamut":0,"reference_white_nits":s.project.color_pipeline.reference_white,"storage":"float32","alpha":"straight","frames":members});
    let mb = serde_json::to_vec(&m).unwrap();
    std::fs::write(&manifest, &mb).unwrap();
    moving_req["texture_path"] = json!(manifest);
    moving_req["expect_texture_sha256"] = json!(kimo_core::deps::sha256_hex(&mb));
    moving_req["texture_sequence"] = json!({"first_frame":101,"rate_num":25,"rate_den":1});
    let before = serde_json::to_vec(&s.project).unwrap();
    let history = s.undo.len();
    let mut wrong = moving_req.clone();
    wrong["texture_sequence"]["rate_num"] = json!(24);
    assert!(dispatch(&mut s, "apply_track_fit_plate_insert", &wrong)
        .unwrap_err()
        .contains("exact matched rational clock"));
    assert_eq!(before, serde_json::to_vec(&s.project).unwrap());
    assert_eq!(history, s.undo.len());
    let moving = c(&mut s, "apply_track_fit_plate_insert", moving_req.clone());
    for (i, r) in moving["area_rows"].as_array().unwrap().iter().enumerate() {
        assert_eq!(r["insert_frame"], 101 + i);
    }
    moving_req["dry_run"] = json!(false);
    moving_req["expect_revision"] = moving["revision"].clone();
    moving_req["expect_plan_sha256"] = moving["plan_sha256"].clone();
    assert_eq!(
        c(&mut s, "apply_track_fit_plate_insert", moving_req)["applied"],
        true
    );
    let mut words = Vec::new();
    let mut err: f64 = 0.;
    for i in 0..FRAMES {
        let native = frame(&mut s, i).d;
        let (expected, untouched) =
            independent_bilinear_insert(&original[i], &seq_textures[i], hs[0][i], hs[1][i]);
        for (n, e) in native.iter().zip(&expected) {
            err = err.max((*n as f64 - *e as f64).abs());
        }
        for (j, z) in untouched.iter().enumerate() {
            if *z {
                assert_eq!(&native[4 * j..4 * j + 4], &original[i][4 * j..4 * j + 4]);
            }
        }
        words.push(native);
    }
    assert!(
        err < 2e-6,
        "moving verified texture all words max error {err}"
    );
    let refs = s.project.external_refs();
    assert_eq!(
        refs.iter()
            .filter(|r| r.field.contains(".strings.insert_member_"))
            .count(),
        FRAMES
    );
    // Deliberately reposition the prepared cache and query fractional
    // subframes held by the same native source-frame clock, not texture time.
    for i in [3, 0, 2, 1, 0, 3] {
        let t = (i as f64 + 0.375) / FPS;
        render::prepare_at(&s.project, &mut s.cache, Some(t)).unwrap();
        assert_eq!(
            render::render_frame_opts(&s.project, t, &s.cache, true)
                .unwrap()
                .d,
            words[i]
        );
    }
    let saved = d.0.join("moving.kimo");
    c(&mut s, "save_project", json!({"path":saved}));
    let mut doc: Value = serde_json::from_slice(&std::fs::read(&saved).unwrap()).unwrap();
    assert_eq!(doc["kimo"]["schema_version"], 28);
    let mut loaded = Session::new();
    c(&mut loaded, "load_project", json!({"path":saved}));
    for i in [2, 0, 3, 1] {
        assert_eq!(frame(&mut loaded, i).d, words[i]);
    }
    doc["kimo"]["schema_version"] = json!(27);
    std::fs::write(&saved, serde_json::to_vec(&doc).unwrap()).unwrap();
    assert!(
        dispatch(&mut loaded, "load_project", &json!({"path":saved}))
            .unwrap_err()
            .contains("schema_version 28")
    );
    // Same verified frame on the warm cache must not bypass dependency check.
    let path = directory.join("frame_00000103.exr");
    let bytes = std::fs::read(&path).unwrap();
    let mut changed = bytes.clone();
    let last = changed.len() - 1;
    changed[last] ^= 1;
    std::fs::write(&path, changed).unwrap();
    let t = 2. / FPS;
    render::prepare_at(&loaded.project, &mut loaded.cache, Some(t)).unwrap();
    assert!(
        render::render_frame_opts(&loaded.project, t, &loaded.cache, true)
            .err()
            .unwrap()
            .contains("reviewed SHA256")
    );
    std::fs::write(&path, bytes).unwrap();
    assert_eq!(frame(&mut loaded, 2).d, words[2]);
    // Every stored member must participate in the central dependency
    // setter, not only in diagnostics. A byte-identical member outside
    // its reviewed manifest package is not an acceptable split relocation.
    let moved = d.0.join("moving-relocated");
    std::fs::create_dir(&moved).unwrap();
    for entry in std::fs::read_dir(&directory).unwrap() {
        let entry = entry.unwrap();
        std::fs::copy(entry.path(), moved.join(entry.file_name())).unwrap();
    }
    let deps = loaded
        .project
        .external_refs()
        .into_iter()
        .filter(|r| {
            r.field.contains(".strings.insert_member_") || r.field.ends_with(".strings.aux_path")
        })
        .collect::<Vec<_>>();
    assert_eq!(deps.len(), FRAMES + 1);
    let member = deps
        .iter()
        .find(|r| r.field.ends_with(".strings.insert_member_002_path"))
        .unwrap();
    let rel = moved.join(Path::new(&member.path).file_name().unwrap());
    loaded
        .project
        .set_ref(&member.field, rel.to_str().unwrap())
        .unwrap();
    render::prepare_at(&loaded.project, &mut loaded.cache, Some(t)).unwrap();
    assert!(
        render::render_frame_opts(&loaded.project, t, &loaded.cache, true)
            .err()
            .unwrap()
            .contains("path differs from reviewed manifest package")
    );
    for r in &deps {
        let new_path = moved.join(Path::new(&r.path).file_name().unwrap());
        loaded
            .project
            .set_ref(&r.field, new_path.to_str().unwrap())
            .unwrap();
    }
    for i in [3, 0, 2] {
        assert_eq!(frame(&mut loaded, i).d, words[i]);
    }
}
