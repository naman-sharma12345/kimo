//! Actual encoded VFR source, with known hard cuts, a bright return flash,
//! equal-palette rearrangement, a real cross-dissolve, and coherent textured
//! camera pans that would confuse a bare frame-difference threshold.
use kimo_core::commands::{dispatch, Session};
use serde_json::{json, Value};
use std::{path::PathBuf, process::Command};
const W: usize = 96;
const H: usize = 64;
const TILE: usize = 4;
const PALETTE: [[u8; 3]; 8] = [
    [235, 20, 20],
    [20, 235, 20],
    [20, 20, 235],
    [235, 235, 20],
    [235, 20, 235],
    [20, 235, 235],
    [235, 235, 235],
    [20, 20, 20],
];
const DROPPED: [usize; 4] = [2, 9, 30, 39];
struct Fixture(PathBuf);
impl Fixture {
    fn new() -> Self {
        let p = std::env::temp_dir().join(format!(
            "kimo-native-scenes-{}-{}",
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
    let o = c.output().unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    o.stdout
}
fn shuffle<T>(v: &mut [T], mut r: u64) {
    for i in (1..v.len()).rev() {
        r ^= r << 13;
        r ^= r >> 7;
        r ^= r << 17;
        v.swap(i, (r as usize) % (i + 1));
    }
}
fn grid(w: usize, h: usize, seed: u64) -> Vec<[u8; 3]> {
    let mut v = (0..w * h)
        .map(|i| PALETTE[i % PALETTE.len()])
        .collect::<Vec<_>>();
    shuffle(&mut v, seed);
    v
}
fn picture(g: &[[u8; 3]], gw: usize, shift: usize) -> Vec<u8> {
    let mut v = Vec::with_capacity(W * H * 3);
    for y in 0..H {
        for x in 0..W {
            v.extend_from_slice(&g[y / TILE * gw + (x + shift) / TILE]);
        }
    }
    v
}
fn generate(f: &Fixture) -> PathBuf {
    let gw = 40;
    let a = grid(gw, H / TILE, 0x12345);
    let d = grid(gw, H / TILE, 0xabcd1);
    let settled = picture(&a, gw, 44);
    // Exactly the same source palette counts, rearranged into a new shot.
    // A histogram-only detector cannot reliably separate this cut.
    let mut tg = vec![];
    for y in (0..H).step_by(TILE) {
        for x in (0..W).step_by(TILE) {
            let i = (y * W + x) * 3;
            tg.push([settled[i], settled[i + 1], settled[i + 2]]);
        }
    }
    shuffle(&mut tg, 0x787654);
    let b = picture(&tg, W / TILE, 0);
    shuffle(&mut tg, 0xabcdef);
    let c = picture(&tg, W / TILE, 0);
    let mut raw = vec![];
    for n in 0..68 {
        let p = match n {
            0..=4 => picture(&a, gw, 0),
            5..=15 => picture(&a, gw, (n - 4) * 4),
            18 => vec![250; W * H * 3], // short exposure-like white return flash
            16..=24 => settled.clone(),
            25..=34 => b.clone(),
            35..=42 => b
                .iter()
                .zip(&c)
                .map(|(a, b)| (((*a as usize) * (42 - n) + (*b as usize) * (n - 34) + 4) / 8) as u8)
                .collect(),
            43..=48 => c.clone(),
            _ => picture(&d, gw, ((n - 49) * 4).min(60)),
        };
        raw.extend_from_slice(&p);
    }
    let rgb = f.path("source.rgb");
    std::fs::write(&rgb, raw).unwrap();
    let path = f.path("scene changes VFR.mov");
    ff(Command::new("ffmpeg")
        .args([
            "-v", "error", "-nostdin", "-f", "rawvideo", "-pix_fmt", "rgb24", "-s", "96x64", "-r",
            "24", "-i",
        ])
        .arg(&rgb)
        .args([
            "-vf",
            "select='not(eq(n,2))*not(eq(n,9))*not(eq(n,30))*not(eq(n,39))'",
            "-fps_mode",
            "vfr",
            "-c:v",
            "libx264",
            "-g",
            "96",
            "-bf",
            "3",
            "-crf",
            "12",
            "-pix_fmt",
            "yuv444p",
            "-threads:v",
            "1",
            "-video_track_timescale",
            "24000",
        ])
        .arg(&path));
    path
}
fn call(s: &mut Session, n: &str, a: Value) -> Value {
    dispatch(s, n, &a).unwrap_or_else(|e| panic!("{n}: {e}"))
}
fn ord(n: usize) -> usize {
    n - DROPPED.iter().filter(|x| **x < n).count()
}
fn events(r: &Value) -> Vec<(&str, usize, Option<usize>)> {
    r["events"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| {
            (
                v["kind"].as_str().unwrap(),
                v["source_ordinal"].as_u64().unwrap() as usize,
                v["interval_out_exclusive"]["source_ordinal"]
                    .as_u64()
                    .map(|n| n as usize),
            )
        })
        .collect()
}
#[test]
fn native_pts_motion_flash_equal_histogram_cut_and_dissolve() {
    let f = Fixture::new();
    let path = generate(&f);
    let native: Value = serde_json::from_slice(&ff(Command::new("ffprobe")
        .args([
            "-v",
            "error",
            "-select_streams",
            "v:0",
            "-show_entries",
            "stream=time_base:frame=best_effort_timestamp",
            "-of",
            "json",
        ])
        .arg(&path)))
    .unwrap();
    assert_eq!(native["streams"][0]["time_base"], "1/24000");
    let pts = native["frames"].as_array().unwrap();
    let kept = (0..68).filter(|n| !DROPPED.contains(n)).collect::<Vec<_>>();
    assert_eq!(pts.len(), kept.len());
    for (i, p) in pts.iter().enumerate() {
        assert_eq!(p["best_effort_timestamp"], kept[i] as i64 * 1000);
    }
    let mut s = Session::new();
    call(
        &mut s,
        "project_set",
        json!({"fps":30,"width":64,"height":48}),
    );
    let asset = call(&mut s, "import_media", json!({"path":path}))["asset_id"].clone();
    let saved = serde_json::to_vec(&s.project).unwrap();
    let undo = s.undo.len();
    let r = call(
        &mut s,
        "detect_source_scenes",
        json!({"asset_id":asset,"analysis_side":96,"translation_radius":8,"return_scores":true}),
    );
    println!("Native event evidence: {}", r["events"]);
    assert_eq!(r["source_frame_count"], 64);
    assert_eq!(r["native_time_base"], json!({"num":1,"den":24000}));
    assert_eq!(r["range"]["analysed_pictures"], 64);
    assert_eq!(
        events(&r),
        vec![
            ("flash", ord(18), Some(ord(19))),
            ("hard_cut", ord(25), None),
            ("dissolve", ord(35), Some(ord(42))),
            ("hard_cut", ord(49), None)
        ]
    );
    let all = r["events"].as_array().unwrap();
    for (v, orig) in all.iter().zip([18, 25, 35, 49]) {
        assert_eq!(v["source_pts"], orig * 1000);
        assert!((v["source_seconds"].as_f64().unwrap() - orig as f64 / 24.).abs() < 1e-12);
    }
    assert!(
        all[1]["entry_histogram_difference"].as_f64().unwrap() < 0.15,
        "equal-palette cut must use spatial evidence: {all:?}"
    );
    assert!(
        r["motion_explained_high_raw_pairs"].as_u64().unwrap() >= 8,
        "coherent textured pan evidence missing"
    );
    assert!(all[0]["return_residual"].as_f64().unwrap() < 0.065);
    assert!(all[2]["crossfade_model_max_residual"].as_f64().unwrap() < 0.06);
    assert_eq!(saved, serde_json::to_vec(&s.project).unwrap());
    assert_eq!(undo, s.undo.len());
    // Native ordinal subrange reports the same actual source PTS, not
    // zero-based subrange indices or the 30fps project picture lattice.
    let part = call(
        &mut s,
        "detect_source_scenes",
        json!({"asset_id":asset,"first_ordinal":ord(20),"out_ordinal":ord(46),"analysis_side":96,"translation_radius":8}),
    );
    assert_eq!(
        events(&part),
        vec![
            ("hard_cut", ord(25), None),
            ("dissolve", ord(35), Some(ord(42)))
        ]
    );
    assert_eq!(part["events"][0]["source_pts"], 25000);
    // Pure fast pan, including the VFR dropped frame, no real scene boundary.
    let pan = call(
        &mut s,
        "detect_source_scenes",
        json!({"asset_id":asset,"out_ordinal":ord(17),"analysis_side":96,"translation_radius":8}),
    );
    assert_eq!(pan["count"], 0, "{pan}");
    assert!(dispatch(
        &mut s,
        "detect_source_scenes",
        &json!({"asset_id":asset,"out_ordinal":10000})
    )
    .is_err());
    assert_eq!(saved, serde_json::to_vec(&s.project).unwrap());
    assert_eq!(undo, s.undo.len());
}

#[test]
fn short_unrelated_bright_cut_is_not_a_flash_and_fades_keep_intervals() {
    let f = Fixture::new();
    let path = f.path("short return and fades.mov");
    let rgb = f.path("fade source.rgb");
    let mut raw = vec![];
    let shape = |seed: u64, lo: u8, step: u8| {
        let mut colors = (0..W / TILE * (H / TILE))
            .map(|i| [lo + (i % 4) as u8 * step; 3])
            .collect::<Vec<_>>();
        shuffle(&mut colors, seed);
        picture(&colors, W / TILE, 0)
    };
    let a = shape(0x331cd, 20, 40);
    let bright = shape(0xab321, 130, 40);
    let c = shape(0xd3e234, 25, 55);
    let d = shape(0xbe123, 45, 60);
    let black = vec![0; W * H * 3];
    let mix = |a: &[u8], b: &[u8], q: usize, m: usize| {
        a.iter()
            .zip(b)
            .map(|(a, b)| (((*a as usize) * (m - q) + (*b as usize) * q + m / 2) / m) as u8)
            .collect::<Vec<_>>()
    };
    for n in 0..60 {
        let p = match n {
            0..=7 | 10..=15 => a.clone(),
            8..=9 => bright.clone(),
            16..=23 => mix(&a, &black, n - 15, 8),
            24 => black.clone(),
            25..=32 => mix(&black, &c, n - 24, 8),
            33..=39 => c.clone(),
            40..=46 => mix(&c, &black, n - 39, 7),
            47..=54 => mix(&black, &d, n - 46, 8),
            _ => d.clone(),
        };
        raw.extend_from_slice(&p);
    }
    std::fs::write(&rgb, raw).unwrap();
    ff(Command::new("ffmpeg")
        .args([
            "-v", "error", "-nostdin", "-f", "rawvideo", "-pix_fmt", "rgb24", "-s", "96x64", "-r",
            "24", "-i",
        ])
        .arg(&rgb)
        .args([
            "-c:v",
            "libx264",
            "-g",
            "96",
            "-bf",
            "3",
            "-crf",
            "10",
            "-pix_fmt",
            "yuv444p",
            "-threads:v",
            "1",
            "-video_track_timescale",
            "24000",
        ])
        .arg(&path));
    let mut s = Session::new();
    let asset = call(&mut s, "import_media", json!({"path":path}))["asset_id"].clone();
    let r = call(
        &mut s,
        "detect_source_scenes",
        json!({"asset_id":asset,"analysis_side":96,"translation_radius":6}),
    );
    println!("Fade and unrelated return evidence: {}", r["events"]);
    assert_eq!(
        events(&r),
        vec![
            ("hard_cut", 8, None),
            ("hard_cut", 10, None),
            ("fade_out", 16, Some(23)),
            ("fade_in", 25, Some(32)),
            ("dip_to_black", 40, Some(54))
        ]
    );
    let dip = &r["events"][4];
    assert_eq!(dip["dip_frame"]["source_ordinal"], 46);
    assert_eq!(dip["dip_frame"]["source_pts"], 46000);
    assert_eq!(r["flash_count"], 0);
    assert_eq!(r["gradual_count"], 3);
}
