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
const RAZOR_DROPPED: [usize; 6] = [2, 9, 24, 30, 39, 48];
struct Fixture(PathBuf);
impl Fixture {
    fn new() -> Self {
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        // Windows clock ticks may be shared by simultaneous test threads.
        // Only the successful exclusive creator owns/cleans this tree.
        loop {
            let p = std::env::temp_dir().join(format!(
                "kimo-native-scenes-{}-{stamp}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            match std::fs::create_dir(&p) {
                Ok(()) => return Self(p),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => panic!("create native-scene fixture directory: {e}"),
            }
        }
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
    generate_rate(f, 24)
}
fn generate_rate(f: &Fixture, rate: u32) -> PathBuf {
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
    let drops: &[usize] = if rate == 25 { &RAZOR_DROPPED } else { &DROPPED };
    let select = format!(
        "select='{}'",
        drops
            .iter()
            .map(|n| format!("not(eq(n,{n}))"))
            .collect::<Vec<_>>()
            .join("*")
    );
    ff(Command::new("ffmpeg")
        .args([
            "-v",
            "error",
            "-nostdin",
            "-f",
            "rawvideo",
            "-pix_fmt",
            "rgb24",
            "-s",
            "96x64",
            "-r",
            &rate.to_string(),
            "-i",
        ])
        .arg(&rgb)
        .args([
            "-vf",
            &select,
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
            &(rate * 1000).to_string(),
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

fn razor_ord(n: usize) -> usize {
    n - RAZOR_DROPPED.iter().filter(|v| **v < n).count()
}

#[test]
fn exact_scene_razor_maps_vfr_occurrence_and_preserves_every_rendered_picture() {
    use kimo_core::render::{self, Cache};
    let f = Fixture::new();
    let path = generate_rate(&f, 25);
    let mut s = Session::new();
    call(
        &mut s,
        "new_project",
        json!({"width":96,"height":64,"fps":25}),
    );
    let track = call(&mut s, "add_track", json!({"name":"Picture"}))["track_id"].clone();
    let asset = call(&mut s, "import_media", json!({"path":path}))["asset_id"].clone();
    let cid=call(&mut s,"add_clip",json!({"track_id":track,"asset_id":asset,"source_type":"media","start":10./25.,"in_point":4./25.,"duration":54./25.,"fit":"cover"}))["clip_id"].as_str().unwrap().to_string();
    // A second occurrence of the exact same asset must not be changed.
    let sibling=call(&mut s,"add_clip",json!({"track_id":track,"asset_id":asset,"source_type":"media","start":3.,"in_point":0.,"duration":8./25.}))["clip_id"].as_str().unwrap().to_string();
    let sibling_before = serde_json::to_value(s.project.find_clip(&sibling).unwrap()).unwrap();
    s.project.find_clip_mut(&cid).unwrap().name = Some("aerial".into());
    s.project.find_clip_mut(&cid).unwrap().tags = vec!["camera-a".into()];
    let frame_pixels = |p: &kimo_core::model::Project| {
        let mut cache = Cache::new_export();
        render::prepare_export_range(p, &mut cache, 10. / 25., 63. / 25.).unwrap();
        (10..64)
            .map(|n| render::render_frame(p, n as f64 / 25., &cache).unwrap().d)
            .collect::<Vec<_>>()
    };
    let before_pixels = frame_pixels(&s.project);
    let saved = serde_json::to_vec(&s.project).unwrap();
    let undo = s.undo.len();
    let args = json!({"clip_id":cid,"analysis_side":96,"translation_radius":8});
    let r = call(&mut s, "plan_source_scene_razor", args.clone());
    println!("Native scene razor plan: {}", r);
    assert_eq!(r["source_frame_count"], 62);
    assert_eq!(
        r["source_native_range"],
        json!({"first_ordinal":razor_ord(4),"out_exclusive_ordinal":razor_ord(58)})
    );
    assert_eq!(r["applicable_cut_count"], 2);
    let candidates = r["hard_cut_candidates"].as_array().unwrap();
    for (i, (native, record)) in [(25, 31), (49, 55)].into_iter().enumerate() {
        assert_eq!(candidates[i]["source_ordinal"], razor_ord(native));
        assert_eq!(candidates[i]["source_pts"], native * 1000);
        assert_eq!(candidates[i]["before"]["source_pts"], (native - 2) * 1000);
        assert_eq!(candidates[i]["timeline_frame"], record);
        assert_eq!(candidates[i]["eligible"], true);
    }
    let other = r["non_cut_events_not_applied"].as_array().unwrap();
    assert_eq!(
        other
            .iter()
            .map(|v| v["kind"].as_str().unwrap())
            .collect::<Vec<_>>(),
        vec!["flash", "dissolve"]
    );
    assert_eq!(serde_json::to_vec(&s.project).unwrap(), saved);
    assert_eq!(s.undo.len(), undo);
    let token = r["plan_id"].clone();
    let invalid = json!({"clip_id":cid,"analysis_side":96,"translation_radius":8,"plan_id":token,"source_ordinals":[razor_ord(25),razor_ord(18)]});
    assert!(dispatch(&mut s, "apply_source_scene_razor", &invalid).is_err());
    assert_eq!(serde_json::to_vec(&s.project).unwrap(), saved);
    let wrong = json!({"clip_id":cid,"analysis_side":96,"translation_radius":8,"plan_id":"0000000000000000000000000000000000000000000000000000000000000000"});
    assert!(dispatch(&mut s, "apply_source_scene_razor", &wrong)
        .unwrap_err()
        .contains("stale"));
    assert_eq!(serde_json::to_vec(&s.project).unwrap(), saved);
    let applied = call(
        &mut s,
        "apply_source_scene_razor",
        json!({"clip_id":cid,"analysis_side":96,"translation_radius":8,"plan_id":token}),
    );
    println!("Applied native scene razor: {}", applied);
    assert_eq!(applied["split_count"], 2);
    let pieces = applied["segments"].as_array().unwrap();
    let expected = [(10, 31, 4, 25), (31, 55, 25, 49), (55, 64, 49, 58)];
    for (i, (a, b, x, y)) in expected.into_iter().enumerate() {
        let p = &pieces[i];
        assert_eq!(p["timeline_in_frame"], a);
        assert_eq!(p["timeline_out_exclusive_frame"], b);
        assert_eq!(p["source_in_grid_frame"], x);
        assert_eq!(p["source_out_exclusive_grid_frame"], y);
        let c = s.project.find_clip(p["clip_id"].as_str().unwrap()).unwrap();
        assert_eq!(c.start, a as f64 / 25.);
        assert_eq!(c.start + c.duration, b as f64 / 25.);
        assert_eq!(c.in_point, x as f64 / 25.);
        assert_eq!(c.tags, vec!["camera-a"]);
        assert_eq!(c.name.as_deref(), (i == 0).then_some("aerial"));
    }
    assert_eq!(pieces[0]["clip_id"], cid);
    assert_eq!(
        serde_json::to_value(s.project.find_clip(&sibling).unwrap()).unwrap(),
        sibling_before
    );
    assert_eq!(s.project.tracks[0].clips.len(), 4);
    let after_pixels = frame_pixels(&s.project);
    for (i, (a, b)) in before_pixels.iter().zip(&after_pixels).enumerate() {
        assert_eq!(
            a,
            b,
            "native split altered actual rendered record frame {}",
            i + 10
        );
    }
    assert_eq!(s.undo.len(), undo + 1);
    call(&mut s, "undo", json!({}));
    assert_eq!(serde_json::to_vec(&s.project).unwrap(), saved);
}

#[test]
fn native_scene_razor_refuses_off_grid_source_transform_dependencies_and_stale_source_identity() {
    let f = Fixture::new();
    let path = generate_rate(&f, 25);
    let mut s = Session::new();
    call(
        &mut s,
        "new_project",
        json!({"width":96,"height":64,"fps":30}),
    );
    let track = call(&mut s, "add_track", json!({}))["track_id"].clone();
    let asset = call(&mut s, "import_media", json!({"path":path}))["asset_id"].clone();
    let id = call(
        &mut s,
        "add_clip",
        json!({"track_id":track,"asset_id":asset,"source_type":"media","start":0.,"duration":2.}),
    )["clip_id"]
        .as_str()
        .unwrap()
        .to_owned();
    let error = dispatch(&mut s, "plan_source_scene_razor", &json!({"clip_id":id})).unwrap_err();
    assert!(error.contains("between project frame ticks"), "{error}");
    // Same original at a correct native picture rate.
    call(&mut s, "project_set", json!({"fps":25}));
    let args = json!({"clip_id":id,"analysis_side":96,"translation_radius":8});
    call(&mut s, "set_speed", json!({"clip_id":id,"speed":2.}));
    assert!(dispatch(&mut s, "plan_source_scene_razor", &args)
        .unwrap_err()
        .contains("cut-only"));
    call(&mut s, "set_speed", json!({"clip_id":id,"speed":1.}));
    call(
        &mut s,
        "set_property",
        json!({"clip_id":id,"property":"x","value":1.}),
    );
    assert!(dispatch(&mut s, "plan_source_scene_razor", &args)
        .unwrap_err()
        .contains("transformed"));
    call(
        &mut s,
        "set_property",
        json!({"clip_id":id,"property":"x","value":0.}),
    );
    let other=call(&mut s,"add_clip",json!({"track_id":track,"source_type":"solid","color":[0.2,0.3,0.4],"start":0.,"duration":2.}))["clip_id"].as_str().unwrap().to_owned();
    s.project.find_clip_mut(&other).unwrap().parent = Some(id.clone());
    let saved = serde_json::to_vec(&s.project).unwrap();
    assert!(dispatch(&mut s, "plan_source_scene_razor", &args)
        .unwrap_err()
        .contains("referenced by clip"));
    assert_eq!(serde_json::to_vec(&s.project).unwrap(), saved);
    s.project.find_clip_mut(&other).unwrap().parent = None;
    let plan = call(&mut s, "plan_source_scene_razor", args.clone());
    assert_eq!(plan["applicable_cut_count"], 2);
    // A source-byte change that leaves every decoded picture and timestamp
    // identical must still make a reviewed plan stale. Add a harmless MOV
    // free atom (not a replacement picture or fake detector result).
    use std::io::Write;
    let mut media = std::fs::OpenOptions::new()
        .append(true)
        .open(&path)
        .unwrap();
    media
        .write_all(&[0, 0, 0, 8, b'f', b'r', b'e', b'e'])
        .unwrap();
    drop(media);
    let before = serde_json::to_vec(&s.project).unwrap();
    let err = dispatch(
        &mut s,
        "apply_source_scene_razor",
        &json!({"clip_id":id,"analysis_side":96,"translation_radius":8,"plan_id":plan["plan_id"]}),
    )
    .unwrap_err();
    assert!(err.contains("stale"), "{err}");
    assert_eq!(serde_json::to_vec(&s.project).unwrap(), before);
}

#[test]
fn scene_razor_marks_fractional_microsecond_seek_boundaries_and_refuses_live_embedded_sound() {
    let f = Fixture::new();
    let path = generate_rate(&f, 24);
    let mut s = Session::new();
    call(
        &mut s,
        "new_project",
        json!({"width":96,"height":64,"fps":24}),
    );
    let track = call(&mut s, "add_track", json!({}))["track_id"].clone();
    let asset = call(&mut s, "import_media", json!({"path":path}))["asset_id"].clone();
    let id = call(
        &mut s,
        "add_clip",
        json!({"track_id":track,"asset_id":asset,"source_type":"media","start":0.,"duration":2.5}),
    )["clip_id"]
        .as_str()
        .unwrap()
        .to_owned();
    let plan = call(
        &mut s,
        "plan_source_scene_razor",
        json!({"clip_id":id,"analysis_side":96,"translation_radius":8}),
    );
    assert_eq!(plan["hard_cut_candidates"].as_array().unwrap().len(), 2);
    assert_eq!(plan["applicable_cut_count"], 0);
    assert_eq!(plan["hard_cut_candidates"][0]["source_grid_frame"], 25);
    assert_eq!(plan["hard_cut_candidates"][0]["eligible"], false);
    assert!(plan["hard_cut_candidates"][0]["reason"]
        .as_str()
        .unwrap()
        .contains("microsecond"));
    let before = serde_json::to_vec(&s.project).unwrap();
    let err = dispatch(
        &mut s,
        "apply_source_scene_razor",
        &json!({"clip_id":id,"analysis_side":96,"translation_radius":8,"plan_id":plan["plan_id"]}),
    )
    .unwrap_err();
    assert!(err.contains("not exactly seekable"), "{err}");
    assert_eq!(serde_json::to_vec(&s.project).unwrap(), before);

    // Same 25fps VFR pixels remuxed with a real native PCM stream; picture
    // razor requires explicit mute (or a separate sound track), even on silence.
    let f2 = Fixture::new();
    let video = generate_rate(&f2, 25);
    let av = f2.path("picture with native PCM.mov");
    ff(Command::new("ffmpeg")
        .args(["-v", "error", "-i"])
        .arg(video)
        .args([
            "-f",
            "lavfi",
            "-i",
            "anullsrc=channel_layout=stereo:sample_rate=48000",
            "-t",
            "2.72",
            "-map",
            "0:v:0",
            "-map",
            "1:a:0",
            "-c:v",
            "copy",
            "-c:a",
            "pcm_s16le",
        ])
        .arg(&av));
    let mut s = Session::new();
    call(
        &mut s,
        "new_project",
        json!({"width":96,"height":64,"fps":25}),
    );
    let track = call(&mut s, "add_track", json!({}))["track_id"].clone();
    let asset = call(&mut s, "import_media", json!({"path":av}))["asset_id"].clone();
    let id = call(
        &mut s,
        "add_clip",
        json!({"track_id":track,"asset_id":asset,"source_type":"media","start":0.,"duration":2.}),
    )["clip_id"]
        .as_str()
        .unwrap()
        .to_owned();
    let args = json!({"clip_id":id,"analysis_side":96,"translation_radius":8});
    assert!(dispatch(&mut s, "plan_source_scene_razor", &args)
        .unwrap_err()
        .contains("muted embedded audio"));
    call(&mut s, "set_audio", json!({"clip_id":id,"mute":true}));
    let plan = call(&mut s, "plan_source_scene_razor", args);
    assert_eq!(plan["applicable_cut_count"], 2);
    let result = call(
        &mut s,
        "apply_source_scene_razor",
        json!({"clip_id":id,"analysis_side":96,"translation_radius":8,"plan_id":plan["plan_id"],"source_ordinals":[razor_ord(49)]}),
    );
    assert_eq!(result["split_count"], 1);
    assert_eq!(result["segments"][1]["timeline_in_frame"], 49);
    for c in &s.project.tracks[0].clips {
        assert!(c.audio.mute);
    }
}
