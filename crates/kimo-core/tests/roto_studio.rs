//! Numerical motion and matte checks for the reference-based path solver.
use kimo_core::{
    commands::{dispatch, Session},
    effects::Frame,
    masks::{PathKey, PathPt},
    quality,
    robust_est::Model,
    roto::{self, Options},
};
use serde_json::{json, Value};
use std::io::Write;
use std::process::{Command, Stdio};
const W: usize = 128;
const H: usize = 96;

fn anchor(frame: usize, dx: f64, dy: f64) -> PathKey {
    PathKey {
        t: frame as f64 / 10.,
        hold: false,
        points: [(26., 22.), (82., 22.), (82., 70.), (26., 70.)]
            .iter()
            .map(|(x, y)| PathPt {
                x: (x + dx) / W as f64,
                y: (y + dy) / H as f64,
                ..Default::default()
            })
            .collect(),
    }
}
fn image(dx: i32, dy: i32, flat: bool) -> Vec<f32> {
    let mut g = vec![12.; W * H];
    for y in 22..70 {
        for x in 26..82 {
            let mut bits = ((x + y * W) as u32).wrapping_mul(0x9e3779b1);
            bits = (bits ^ (bits >> 15)).wrapping_mul(0x7feb352d);
            g[(y as i32 + dy) as usize * W + (x as i32 + dx) as usize] = if flat {
                210.
            } else {
                40. + (bits >> 25) as f32
            };
        }
    }
    g
}
fn error(k: &PathKey, dx: f64, dy: f64) -> f64 {
    let expected = anchor(0, dx, dy);
    k.points
        .iter()
        .zip(expected.points)
        .map(|(a, b)| ((a.x - b.x) * W as f64).hypot((a.y - b.y) * H as f64))
        .fold(0., f64::max)
}
fn opts() -> Options {
    Options {
        motion: Model::Translation,
        flex: 0.,
        ..Options::default()
    }
}

#[test]
fn occlusion_is_flagged_and_relocked_with_a_lighting_change() {
    let solve = roto::solve_frames(
        |i| {
            Ok(if (3..=4).contains(&i) {
                vec![73.; W * H]
            } else {
                image(i as i32 * 2, 0, false)
                    .into_iter()
                    .map(|v| v * 0.68 + 21.)
                    .collect()
            })
        },
        W,
        H,
        10.,
        0,
        7,
        &[anchor(0, 0., 0.)],
        &opts(),
    )
    .unwrap();
    assert_eq!(solve.measurements.iter().filter(|s| s.predicted).count(), 2);
    assert!(solve.measurements[4].recovered);
    let worst = solve
        .keys
        .iter()
        .enumerate()
        .map(|(i, k)| error(k, (i + 1) as f64 * 2., 0.))
        .fold(0., f64::max);
    println!("occlusion + relock, max vertex error {worst:.4} px");
    assert!(worst < 0.3);
}

#[test]
fn featureless_interior_uses_contour_normal_motion() {
    let solve = roto::solve_frames(
        |i| Ok(image(i as i32 * 3, i as i32, true)),
        W,
        H,
        10.,
        0,
        4,
        &[anchor(0, 0., 0.)],
        &opts(),
    )
    .unwrap();
    let worst = solve
        .keys
        .iter()
        .enumerate()
        .map(|(i, k)| error(k, (i + 1) as f64 * 3., (i + 1) as f64))
        .fold(0., f64::max);
    println!("flat silhouette, max vertex error {worst:.4} px");
    assert!(solve.measurements.iter().all(|s| !s.predicted));
    assert!(worst < 0.5);
}

#[test]
fn wide_search_recovers_a_jump_outside_local_window() {
    let result = roto::solve_frames(
        |i| Ok(image(15 * i as i32, 0, false)),
        W,
        H,
        10.,
        0,
        1,
        &[anchor(0, 0., 0.)],
        &opts(),
    )
    .unwrap();
    assert!(result.measurements[0].recovered);
    assert!(error(&result.keys[0], 15., 0.) < 0.3);
}

#[test]
fn corrections_are_exact_and_holds_skip_decode() {
    let mut a = anchor(0, 0., 0.);
    a.hold = true;
    let solved = roto::solve_frames(
        |i| {
            assert!(i >= 3);
            Ok(image(i as i32, 0, false))
        },
        W,
        H,
        10.,
        0,
        6,
        &[a, anchor(3, 3., 0.), anchor(6, 6., 0.)],
        &opts(),
    )
    .unwrap();
    assert_eq!(solved.keys.len(), 2);
    assert!(solved
        .measurements
        .iter()
        .all(|s| s.disagreement_px.is_some()));
    assert!(error(&solved.keys[0], 4., 0.) < 0.3);
}

#[test]
fn boundary_recovers_linear_light_fraction_and_preserves_sure_pixels() {
    let _q = quality::enter(true, 1080);
    let mut f = Frame::new(32, 10);
    let mut cov = vec![0.; 320];
    for (i, p) in f.d.chunks_exact_mut(4).enumerate() {
        let x = i % 32;
        let a = if x < 15 {
            1.
        } else if x == 15 {
            0.25
        } else {
            0.
        };
        p.copy_from_slice(&[quality::to_srgb(a), quality::to_srgb(1. - a), 0., 1.]);
        cov[i] = if x < 16 { 1. } else { 0. };
    }
    roto::refine_boundary(&mut cov, &f, 3, 1.);
    assert!((cov[15] - 0.25).abs() < 0.002);
    assert_eq!(cov[10], 1.);
    assert_eq!(cov[20], 0.);
    let mut flat = vec![0.5; 320];
    roto::refine_boundary(&mut flat, &f, 3, 1.);
    assert!(flat.iter().all(|&a| a == 0.5));
}

fn op(s: &mut Session, k: &str, v: Value) -> Value {
    dispatch(s, k, &v).unwrap_or_else(|e| panic!("{k}: {e}"))
}
#[test]
fn decoded_footage_correct_resolve_review_clear_and_undo() {
    let dir = std::env::temp_dir().join(format!("kimo-path-solve-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("shot.mkv");
    let mut ff = Command::new("ffmpeg")
        .args([
            "-v",
            "error",
            "-y",
            "-f",
            "rawvideo",
            "-pixel_format",
            "gray",
            "-video_size",
            "128x96",
            "-framerate",
            "10",
            "-i",
            "-",
            "-c:v",
            "ffv1",
        ])
        .arg(&path)
        .stdin(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = ff.stdin.take().unwrap();
    for i in 0..7 {
        let f = if i == 3 {
            vec![60.; W * H]
        } else {
            image(i * 2, 0, false)
        };
        input
            .write_all(&f.into_iter().map(|v| v as u8).collect::<Vec<_>>())
            .unwrap();
    }
    drop(input);
    assert!(ff.wait().unwrap().success());
    let mut s = Session::new();
    op(
        &mut s,
        "project_set",
        json!({"width":W,"height":H,"fps":10,"render_quality":"current"}),
    );
    let tr = op(&mut s, "add_track", json!({}))["track_id"].clone();
    let asset = op(&mut s, "import_media", json!({"path":path}))["asset_id"].clone();
    let clip = op(
        &mut s,
        "add_clip",
        json!({"track_id":tr,"source_type":"media","asset_id":asset,"start":0,"duration":0.7}),
    )["clip_id"]
        .clone();
    let mask = op(
        &mut s,
        "add_mask",
        json!({"clip_id":clip,"kind":"path","points":anchor(0,0.,0.).points}),
    )["mask_id"]
        .clone();
    let args = json!({"clip_id":clip,"mask_id":mask,"motion":"translation","flex":0,"detail":2});
    let diag = json!({"clip_id":clip,"mask_id":mask,"details":true});
    let report = op(&mut s, "roto_solve", args.clone());
    assert_eq!(report["frames"], 6);
    assert_eq!(report["predicted_frames"], 1);
    let check = op(&mut s, "roto_review", diag.clone());
    assert_eq!(check["review_ranges"][0]["suggested_key"], 0.3);
    let points = anchor(3, 6., 0.).points;
    op(
        &mut s,
        "set_mask_path_key",
        json!({"clip_id":clip,"mask_id":mask,"time":0.3,"points":points}),
    );
    let second = op(&mut s, "roto_solve", args);
    assert_eq!(second["anchors"], 2);
    let before = op(&mut s, "roto_review", diag.clone());
    let clear = op(
        &mut s,
        "roto_solve",
        json!({"clip_id":clip,"mask_id":mask,"clear":true}),
    );
    assert_eq!(clear["cleared"], 5);
    let keys = &s
        .project
        .find_clip(clip.as_str().unwrap())
        .unwrap()
        .mask
        .as_ref()
        .unwrap()
        .layers[0]
        .path_keys;
    assert_eq!(keys.len(), 2);
    assert_eq!(keys[1].points, points);
    op(&mut s, "undo", json!({}));
    assert_eq!(op(&mut s, "roto_review", diag), before);
    std::fs::remove_file(path).unwrap();
    let _ = std::fs::remove_dir(dir);
}
