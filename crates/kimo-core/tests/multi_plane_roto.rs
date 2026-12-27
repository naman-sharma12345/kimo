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
