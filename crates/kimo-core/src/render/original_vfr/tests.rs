use super::*;
use crate::{
    commands::{dispatch, Session},
    render::{self, Cache},
};
use std::{
    fs,
    io::Write,
    sync::atomic::{AtomicU64, Ordering},
};

const W: usize = 96;
const H: usize = 64;
const BYTES: usize = W * H * 4;
fn at(n: usize) -> f64 {
    n as f64 * 1001. / 24000.
}
struct Temp(PathBuf);
impl Temp {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        loop {
            let p = std::env::temp_dir().join(format!(
                "kimo-original-vfr-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            match fs::create_dir(&p) {
                Ok(()) => return Self(p),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => panic!("{e}"),
            }
        }
    }
    fn path(&self, n: &str) -> PathBuf {
        self.0.join(n)
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
fn movie(path: &Path, vfr: bool) {
    let filter = if vfr {
        "select=not(eq(n\\,4)+eq(n\\,12)),setsar=1"
    } else {
        "setsar=1"
    };
    let out = Command::new("ffmpeg")
        .args([
            "-v",
            "error",
            "-nostdin",
            "-f",
            "lavfi",
            "-i",
            "testsrc2=s=96x64:r=25:d=1.2",
            "-vf",
            filter,
            "-filter_threads",
            "1",
            "-an",
            "-c:v",
            "libx264",
            "-qp",
            "0",
            "-g",
            "1",
            "-bf",
            "0",
            "-pix_fmt",
            "yuv420p",
            "-threads:v",
            "1",
            "-x264-params",
            "colorprim=bt709:transfer=bt709:colormatrix=bt709",
            "-color_range",
            "tv",
            "-colorspace",
            "bt709",
            "-color_primaries",
            "bt709",
            "-color_trc",
            "bt709",
            "-chroma_sample_location",
            "left",
            "-enc_time_base",
            "1:1000",
            "-video_track_timescale",
            "1000",
            "-fps_mode",
            "passthrough",
        ])
        .arg(path)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let mut f = fs::OpenOptions::new().append(true).open(path).unwrap();
    f.write_all(b"\0\0\0\x0cfree1234").unwrap();
}
fn raw(path: &Path, pix: &str) -> Vec<u8> {
    let out = Command::new("ffmpeg")
        .args(["-v", "error", "-nostdin", "-i"])
        .arg(path)
        .args([
            "-map",
            "0:v:0",
            "-an",
            "-sn",
            "-dn",
            "-filter_threads",
            "1",
            "-threads:v",
            "1",
            "-pix_fmt",
            pix,
            "-fps_mode",
            "passthrough",
            "-f",
            "rawvideo",
            "-",
        ])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    out.stdout
}
fn op(s: &mut Session, n: &str, a: Value) -> Value {
    dispatch(s, n, &a).unwrap_or_else(|e| panic!("{n}: {e}"))
}
fn setup(path: &Path) -> (Session, String, String, String) {
    let mut s = Session::new();
    op(
        &mut s,
        "new_project",
        json!({"width":W,"height":H,"fps":24000./1001.,"render_quality":"legacy"}),
    );
    let a = op(&mut s, "import_media", json!({"path":path}))["asset_id"]
        .as_str()
        .unwrap()
        .to_owned();
    let tr = op(&mut s, "add_track", json!({}))["track_id"]
        .as_str()
        .unwrap()
        .to_owned();
    let c=op(&mut s,"add_clip",json!({"track_id":tr,"source_type":"media","asset_id":a,"start":at(4),"duration":at(20),"in_point":0.123}))["clip_id"].as_str().unwrap().to_owned();
    (s, a, tr, c)
}
fn enroll(s: &mut Session, a: &str) -> Value {
    let r = op(
        s,
        "set_original_vfr_conform",
        json!({"asset_id":a,"enabled":true}),
    );
    assert_eq!(r["native_frames"], 28);
    assert_eq!(r["exclusive_end_tick"], 1200);
    assert_eq!(r["source_time_base_num"], 1);
    assert_eq!(r["source_time_base_den"], 1000);
    assert_eq!(r["proxy_substitution"], false);
    r
}
fn ticks() -> Vec<i64> {
    (0..30)
        .filter(|n| *n != 4 && *n != 12)
        .map(|n| n * 40)
        .collect()
}
fn oracle(local: usize) -> usize {
    let ts = (123 * 24000 + local as i64 * 1001 * 1000) / 24000;
    ticks().partition_point(|v| *v <= ts) - 1
}
fn assert_pictures(s: &mut Session, source: &[u8], range: std::ops::Range<usize>) {
    let mut cache = Cache::new();
    for i in range {
        let local = i - 4;
        render::prepare_range(&s.project, &mut cache, at(i), at(i))
            .unwrap_or_else(|e| panic!("prepare record {i}: {e}"));
        assert!(cache.proxy_assets().is_empty());
        let f = render::export_frame_rgba8(&s.project, at(i), &cache).unwrap();
        let j = oracle(local);
        assert_eq!(
            f,
            &source[j * BYTES..(j + 1) * BYTES],
            "record {i}, ordinal {j}"
        );
    }
}
fn refused(s: &mut Session, n: &str, a: Value) {
    let before = serde_json::to_value(&s.project).unwrap();
    let e = dispatch(s, n, &a).unwrap_err();
    assert!(!e.is_empty());
    assert_eq!(
        serde_json::to_value(&s.project).unwrap(),
        before,
        "{n} mutated project on refusal: {e}"
    );
}

#[test]
fn independent_original_clock_pixels_split_trim_reload_and_staged_delivery() {
    let d = Temp::new();
    let src = d.path("original.mp4");
    movie(&src, true);
    let (mut s, id, tr, c) = setup(&src);
    let source = raw(&src, "rgba");
    assert_eq!(source.len(), 28 * BYTES);
    let yuv = raw(&src, "yuv420p");
    assert_eq!(yuv.len(), 28 * W * H * 3 / 2);
    enroll(&mut s, &id);
    let b = &s.project.editorial.original_vfr[&id];
    assert_eq!(b.presentation_ticks, ticks());
    for (i, y) in yuv.chunks_exact(W * H * 3 / 2).enumerate() {
        assert_eq!(b.native_yuv420p_frame_sha256[i], crate::deps::sha256_hex(y));
    }
    op(&mut s, "proxy_set_enabled", json!({"enabled":true}));
    assert!(render::render_frame(&s.project, at(4), &Cache::new()).is_err());
    assert_eq!(oracle(1), 3);
    assert_eq!(oracle(2), 4); // held across deleted ordinal and exact next interval
    assert_pictures(&mut s, &source, 4..24);
    let right = op(&mut s, "split_clip", json!({"clip_id":c,"at":at(11)}))["right_clip_id"]
        .as_str()
        .unwrap()
        .to_owned();
    assert_pictures(&mut s, &source, 4..24);
    let saved = d.path("exact.kimo");
    op(&mut s, "save_project", json!({"path":saved}));
    let v: Value = serde_json::from_slice(&fs::read(&saved).unwrap()).unwrap();
    assert_eq!(v["kimo"]["schema_version"], 25);
    let mut r = Session::new();
    op(&mut r, "load_project", json!({"path":saved}));
    assert_pictures(&mut r, &source, 4..24);
    refused(&mut r, "set_speed", json!({"clip_id":right,"speed":2}));
    refused(
        &mut r,
        "trim_clip",
        json!({"clip_id":right,"in_point":0.12345}),
    );
    refused(&mut r, "trim_clip", json!({"clip_id":right,"in_point":1.2}));
    refused(
        &mut r,
        "set_property",
        json!({"clip_id":right,"property":"x","value":1}),
    );
    refused(&mut r, "unpin_original_media", json!({"asset_ids":[id]}));
    op(&mut r, "set_track", json!({"track_id":tr,"locked":true}));
    refused(
        &mut r,
        "set_original_vfr_conform",
        json!({"asset_id":id,"enabled":false}),
    );
    op(&mut r, "set_track", json!({"track_id":tr,"locked":false}));
    op(
        &mut r,
        "trim_clip",
        json!({"clip_id":right,"in_point":0.123+at(8),"duration":at(12)}),
    );
    let mut ca = Cache::new();
    render::prepare_range(&r.project, &mut ca, at(11), at(11)).unwrap();
    let j = oracle(8);
    assert_eq!(
        render::export_frame_rgba8(&r.project, at(11), &ca).unwrap(),
        &source[j * BYTES..(j + 1) * BYTES]
    );
    let hi = d.path("still16.png");
    op(
        &mut r,
        "render_high_bit_still",
        json!({"time":at(11),"path":hi}),
    );
    let expect: Vec<u8> = source[j * BYTES..(j + 1) * BYTES]
        .iter()
        .flat_map(|x| (u16::from(*x) * 257).to_le_bytes())
        .collect();
    assert_eq!(raw(&hi, "rgba64le"), expect);
    assert!(render::export_alpha(
        &r.project,
        d.path("legacy_%04d.png").to_str().unwrap(),
        "png16",
        at(4),
        at(5)
    )
    .is_err());
    assert!(!d.path("legacy_0001.png").exists());
    let old = d.path("external-join.mp4");
    fs::write(&old, b"prior master").unwrap();
    assert!(render::join_export(
        &r.project,
        &[src.to_string_lossy().into_owned()],
        old.to_str().unwrap(),
        0.
    )
    .is_err());
    assert_eq!(fs::read(&old).unwrap(), b"prior master");
}

#[test]
fn same_stat_original_mutation_refuses_warm_preview_reenrollment_and_publication() {
    let d = Temp::new();
    let src = d.path("original.mp4");
    movie(&src, true);
    let (mut s, id, _, _) = setup(&src);
    enroll(&mut s, &id);
    let mut warm = Cache::new();
    render::prepare_range(&s.project, &mut warm, at(4), at(4)).unwrap();
    let original = fs::read(&src).unwrap();
    let modified = fs::metadata(&src).unwrap().modified().unwrap();
    let mut bad = original.clone();
    *bad.last_mut().unwrap() ^= 1;
    fs::write(&src, &bad).unwrap();
    fs::OpenOptions::new()
        .write(true)
        .open(&src)
        .unwrap()
        .set_times(fs::FileTimes::new().set_modified(modified))
        .unwrap();
    assert_eq!(fs::metadata(&src).unwrap().modified().unwrap(), modified);
    assert_eq!(fs::metadata(&src).unwrap().len() as usize, original.len());
    assert!(render::prepare_range(&s.project, &mut warm, at(4), at(4)).is_err());
    refused(
        &mut s,
        "set_original_vfr_conform",
        json!({"asset_id":id,"enabled":true}),
    );
    let out = d.path("still.png");
    fs::write(&out, b"prior still").unwrap();
    assert!(
        render::render_png_with(&s.project, at(4), out.to_str().unwrap(), &mut warm, None).is_err()
    );
    assert_eq!(fs::read(&out).unwrap(), b"prior still");
    let master = d.path("master.mkv");
    fs::write(&master, b"prior master").unwrap();
    assert!(crate::color::pipeline::export_high(
        &s.project,
        master.to_str().unwrap(),
        "ffv1_16",
        18
    )
    .is_err());
    assert_eq!(fs::read(&master).unwrap(), b"prior master");
    fs::write(&src, &original).unwrap();
    fs::OpenOptions::new()
        .write(true)
        .open(&src)
        .unwrap()
        .set_times(fs::FileTimes::new().set_modified(modified))
        .unwrap();
    render::prepare_range(&s.project, &mut warm, at(4), at(4)).unwrap();
    assert_eq!(
        render::export_frame_rgba8(&s.project, at(4), &warm).unwrap(),
        raw(&src, "rgba")[oracle(0) * BYTES..(oracle(0) + 1) * BYTES]
    );
}

#[test]
fn plausible_forged_saved_native_map_and_non_vfr_refused_without_prior_loss() {
    let d = Temp::new();
    let src = d.path("original.mp4");
    movie(&src, true);
    let (mut s, id, _, _) = setup(&src);
    enroll(&mut s, &id);
    let path = d.path("exact.kimo");
    op(&mut s, "save_project", json!({"path":path}));
    let v: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    let mut old = v.clone();
    old["kimo"]["schema_version"] = json!(24);
    let older = d.path("old.kimo");
    fs::write(&older, serde_json::to_vec(&old).unwrap()).unwrap();
    let mut r = Session::new();
    assert!(dispatch(&mut r, "load_project", &json!({"path":older})).is_err());
    let mut forged = v.clone();
    forged["editorial"]["original_vfr"][&id]["presentation_ticks"][4] = json!(201);
    let bad = d.path("forged.kimo");
    fs::write(&bad, serde_json::to_vec(&forged).unwrap()).unwrap();
    op(&mut r, "load_project", json!({"path":bad}));
    assert!(render::prepare_range(&r.project, &mut Cache::new(), at(4), at(4)).is_err());
    let cfr = d.path("cfr.mp4");
    movie(&cfr, false);
    let (mut c, id, _, _) = setup(&cfr);
    refused(
        &mut c,
        "set_original_vfr_conform",
        json!({"asset_id":id,"enabled":true}),
    );
    assert!(!has_project(&c.project));
}

#[test]
fn inferred_or_disagreeing_presentation_ticks_are_not_native_ordinal_evidence() {
    assert_eq!(
        explicit_native_pts(&json!({"pts":440,"best_effort_timestamp":440})).unwrap(),
        440
    );
    assert!(explicit_native_pts(&json!({"best_effort_timestamp":440}))
        .unwrap_err()
        .contains("missing explicit"));
    assert!(
        explicit_native_pts(&json!({"pts":440,"best_effort_timestamp":441}))
            .unwrap_err()
            .contains("differs")
    );
    assert!(explicit_native_pts(&json!({"pts":440})).is_err());
    assert!(explicit_native_pts(&json!({"pts":"N/A","best_effort_timestamp":440})).is_err());
}

fn managed_settings(gamut: usize) -> Value {
    json!({"enabled":true,"linear_resample":true,"input_gamut":0,"input_transfer":8,
        "working_gamut":gamut,"output_gamut":0,"output_transfer":1,
        "tone_map":false,"gamut_compress":false,"reference_white":100})
}
fn set_managed(s: &mut Session, gamut: usize) {
    op(
        s,
        "set_color_pipeline",
        json!({"settings":managed_settings(gamut)}),
    );
}
fn compare_float(got: &[f32], want: &[f32], label: &str) {
    assert_eq!(got.len(), want.len(), "{label}");
    let error = got
        .iter()
        .zip(want)
        .map(|(a, b)| (a - b).abs())
        .fold(0., f32::max);
    assert!(error < 1e-6, "{label}: max complete channel error {error}");
}
fn managed_reference(source: &[u8], local: usize, gamut: usize) -> Vec<f32> {
    let frame_bytes = W * H * 3 / 2;
    let j = oracle(local);
    managed::Converter::new(W, H, gamut)
        .unwrap()
        .decode(&source[j * frame_bytes..(j + 1) * frame_bytes])
        .unwrap()
}

#[test]
fn managed_native_vfr_actual_distinct_clock_color_cache_split_reopen_and_float_publication() {
    let d = Temp::new();
    let src = d.path("source.mp4");
    movie(&src, true);
    let (mut s, id, _, clip) = setup(&src);
    op(&mut s, "project_set", json!({"render_quality":"current"}));
    set_managed(&mut s, 0);
    let report = enroll(&mut s, &id);
    assert_eq!(report["working_color"]["unsigned_rgb_intermediate"], false);
    assert_eq!(report["working_color"]["source_excursions_clamped"], false);
    assert!(has_managed_project(&s.project));
    let source = raw(&src, "yuv420p");
    assert_eq!(source.len(), 28 * W * H * 3 / 2);
    let mut cache = Cache::new();
    let mut negative = 0;
    let mut over = 0;
    for i in 4..24 {
        let want = managed_reference(&source, i - 4, 0);
        render::prepare_range(&s.project, &mut cache, at(i), at(i)).unwrap();
        let ff = cache.frames_of(&clip).unwrap();
        assert!(ff.working_linear && ff.buf.is_empty() && ff.covers(i - 4, i - 4));
        compare_float(
            ff.get_float(i - 4).unwrap(),
            &want,
            "verified native working bytes",
        );
        let actual = render::render_frame(&s.project, at(i), &cache).unwrap();
        compare_float(&actual.d, &want, "ordinary managed compositor");
        negative += actual.d.iter().filter(|x| **x < 0.).count();
        over += actual.d.iter().filter(|x| **x > 1.).count();
        assert!(cache.proxy_assets().is_empty());
    }
    // Saturated independently authored YUV test pattern produces signed
    // RGB excursions; these must survive normal managed picture rendering.
    assert!(
        negative > 0 && over > 0,
        "native signed/overunity evidence {negative}, {over}"
    );
    let previous = render::render_frame(&s.project, at(23), &cache).unwrap().d;
    set_managed(&mut s, 3);
    // Retained caller cache cannot silently serve Rec709 working words as ACEScg.
    assert!(render::render_frame(&s.project, at(23), &cache).is_err());
    render::prepare_range(&s.project, &mut cache, at(23), at(23)).unwrap();
    let got = render::render_frame(&s.project, at(23), &cache).unwrap().d;
    compare_float(
        &got,
        &managed_reference(&source, 19, 3),
        "fresh ACEScg decode",
    );
    assert_ne!(got, previous);
    let right = op(&mut s, "split_clip", json!({"clip_id":clip,"at":at(11)}))["right_clip_id"]
        .as_str()
        .unwrap()
        .to_owned();
    let path = d.path("managed-vfr.kimo");
    op(&mut s, "save_project", json!({"path":path}));
    let v: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    assert_eq!(v["kimo"]["schema_version"], 26);
    let mut old = v.clone();
    old["kimo"]["schema_version"] = json!(25);
    let old_path = d.path("old-schema.kimo");
    fs::write(&old_path, serde_json::to_vec(&old).unwrap()).unwrap();
    let mut r = Session::new();
    assert!(dispatch(&mut r, "load_project", &json!({"path":old_path})).is_err());
    op(&mut r, "load_project", json!({"path":path}));
    let mut cache = Cache::new();
    for i in 4..24 {
        render::prepare_range(&r.project, &mut cache, at(i), at(i)).unwrap();
        compare_float(
            &render::render_frame(&r.project, at(i), &cache).unwrap().d,
            &managed_reference(&source, i - 4, 3),
            "split/reopen native scene linear",
        );
    }
    for (key, value) in [
        ("linear_resample", json!(false)),
        ("input_transfer", json!(1)),
        ("input_gamut", json!(1)),
        ("working_gamut", json!(1)),
        ("output_transfer", json!(6)),
        ("tone_map", json!(true)),
        ("gamut_compress", json!(true)),
    ] {
        let mut q = managed_settings(3);
        q[key] = value;
        refused(&mut r, "set_color_pipeline", json!({"settings":q}));
    }
    refused(
        &mut r,
        "set_clip_input_color",
        json!({"clip_id":right,"gamut":0,"transfer":8}),
    );
    refused(&mut r, "project_set", json!({"frame_blend_conform":true}));
    refused(&mut r, "project_set", json!({"render_quality":"legacy"}));
    refused(
        &mut r,
        "trim_clip",
        json!({"clip_id":right,"in_point":0.12345}),
    );
    refused(
        &mut r,
        "set_speed",
        json!({"clip_id":right,"speed":1.0000000000000002}),
    );
    // Actual generated native float stills/sequence are stage-published;
    // stale same-stat originals cannot replace the prior valid output.
    let still = d.path("working.exr");
    let tiff = d.path("working.tiff");
    op(
        &mut r,
        "render_float_exr",
        json!({"time":at(11),"path":still}),
    );
    op(
        &mut r,
        "render_float_tiff",
        json!({"time":at(11),"path":tiff}),
    );
    let still_bytes = fs::read(&still).unwrap();
    let tiff_bytes = fs::read(&tiff).unwrap();
    let seq = d.path("working-sequence");
    op(
        &mut r,
        "export_scene_linear_exr_sequence",
        json!({"dest_dir":seq,"start_frame":11,"frame_count":2,"alpha_mode":"straight"}),
    );
    assert!(seq.join("frame_00000011.exr").is_file());
    let original = fs::read(&src).unwrap();
    let mtime = fs::metadata(&src).unwrap().modified().unwrap();
    let mut changed = original.clone();
    *changed.last_mut().unwrap() ^= 1;
    fs::write(&src, &changed).unwrap();
    fs::OpenOptions::new()
        .write(true)
        .open(&src)
        .unwrap()
        .set_times(fs::FileTimes::new().set_modified(mtime))
        .unwrap();
    assert!(dispatch(
        &mut r,
        "render_float_exr",
        &json!({"time":at(11),"path":still})
    )
    .is_err());
    assert!(dispatch(
        &mut r,
        "render_float_tiff",
        &json!({"time":at(11),"path":tiff})
    )
    .is_err());
    assert_eq!(fs::read(&still).unwrap(), still_bytes);
    assert_eq!(fs::read(&tiff).unwrap(), tiff_bytes);
    let badseq = d.path("unpublished-sequence");
    assert!(dispatch(
        &mut r,
        "export_scene_linear_exr_sequence",
        &json!({"dest_dir":badseq,"start_frame":11,"frame_count":2,"alpha_mode":"straight"})
    )
    .is_err());
    assert!(!badseq.exists());
    fs::write(&src, original).unwrap();
    fs::OpenOptions::new()
        .write(true)
        .open(&src)
        .unwrap()
        .set_times(fs::FileTimes::new().set_modified(mtime))
        .unwrap();
    // Explicitly return to the historic unmanaged profile without changing
    // source PTS interpretation, and never serve old working-space floats.
    op(
        &mut r,
        "set_color_pipeline",
        json!({"settings":{"enabled":false}}),
    );
    assert!(!has_managed_project(&r.project));
    assert!(render::render_frame(&r.project, at(23), &cache).is_err());
    render::prepare_range(&r.project, &mut cache, at(23), at(23)).unwrap();
    let native = raw(&src, "rgba");
    let j = oracle(19);
    assert_eq!(
        render::export_frame_rgba8(&r.project, at(23), &cache).unwrap(),
        &native[j * BYTES..(j + 1) * BYTES]
    );
}

#[test]
fn creative_native_vfr_static_crop_affine_grade_and_raw_cache_identity() {
    let d = Temp::new();
    let src = d.path("creative.mp4");
    movie(&src, true);
    let (mut s, asset, _, clip) = setup(&src);
    op(
        &mut s,
        "project_set",
        json!({"render_quality":"current","auto_motion_blur":0}),
    );
    set_managed(&mut s, 3);
    enroll(&mut s, &asset);
    assert!(!has_creative_project(&s.project));
    let mut cache = Cache::new();
    render::prepare_range(&s.project, &mut cache, at(8), at(8)).unwrap();
    let plain = render::render_frame(&s.project, at(8), &cache).unwrap();
    for (k, v) in [("x", 7.), ("y", -3.), ("opacity", 0.5)] {
        op(
            &mut s,
            "set_property",
            json!({"clip_id":clip,"property":k,"value":v}),
        );
    }
    op(
        &mut s,
        "add_managed_linear_effect",
        json!({"clip_id":clip,"kind":"linear_grade","params":{"exposure":1,"gain_r":1.5,"gain_g":0.5,"offset":-0.125}}),
    );
    assert!(has_creative_project(&s.project));
    // A transparent accumulator must not erase a legitimate negative zero
    // by summing zero-weight resampling taps on a pure pixel translation.
    let test_texels = crate::effects::Frame {
        w: W,
        h: H,
        d: [-0.0, -1.0e-29, 450., 1.].repeat(W * H),
    };
    let placed = place_native_grid(
        &s.project,
        s.project.find_clip(&clip).unwrap(),
        &test_texels,
        7.,
        -3.,
        1.,
        0.,
    )
    .unwrap();
    let j = 7 * 4;
    assert_eq!(placed.d[j].to_bits(), (-0.0f32).to_bits());
    assert_eq!(placed.d[j + 1].to_bits(), (-1.0e-29f32).to_bits());
    assert_eq!(&placed.d[j + 2..j + 4], &[450., 1.]);
    assert!(placed.d[..j].iter().all(|x| x.to_bits() == 0));
    let v = render::render_frame_opts(&s.project, at(8), &cache, true).unwrap();
    for y in 0..H {
        for x in 0..W {
            let j = 4 * (y * W + x);
            if x < 7 || y + 3 >= H {
                assert_eq!(&v.d[j..j + 4], &[0.; 4]);
                continue;
            }
            let old = 4 * ((y + 3) * W + x - 7);
            for (i, g) in [1.5, 0.5, 1.].into_iter().enumerate() {
                assert_eq!(
                    v.d[j + i],
                    ((f64::from(plain.d[old + i]) * 2. * g - 0.125) as f32) * 0.5
                );
            }
            assert_eq!(v.d[j + 3], 0.5);
        }
    }
    for (k, v) in [
        ("x", 1.25),
        ("y", H as f64 + 1.),
        ("opacity", -0.01),
        ("scale", 2.),
        ("rotation", 1.),
    ] {
        refused(
            &mut s,
            "set_property",
            json!({"clip_id":clip,"property":k,"value":v}),
        );
    }
    refused(
        &mut s,
        "add_managed_linear_effect",
        json!({"clip_id":clip,"kind":"linear_grade"}),
    );
    refused(&mut s, "project_set", json!({"auto_motion_blur":180}));
    refused(
        &mut s,
        "set_color_pipeline",
        json!({"settings":managed_settings(0)}),
    );
    refused(
        &mut s,
        "set_speed",
        json!({"clip_id":clip,"speed":1.0000000000000002}),
    );
    op(
        &mut s,
        "trim_clip",
        json!({"clip_id":clip,"in_point":0.163}),
    );
    assert!(
        render::render_frame(&s.project, at(8), &cache).is_err(),
        "a new source in must never inherit a raw retained window from the old VFR clock"
    );
    render::prepare_range(&s.project, &mut cache, at(8), at(8)).unwrap();
    assert_ne!(
        render::render_frame_opts(&s.project, at(8), &cache, true)
            .unwrap()
            .d,
        v.d
    );
}

#[test]
fn unity_linear_grade_preserves_tiny_signed_samples_beside_hdr() {
    use crate::{effects::Frame, keyframe::Prop};
    let pr = [("exposure".to_owned(), Prop::new(1.))]
        .into_iter()
        .collect();
    let mut f = Frame {
        w: 1,
        h: 1,
        d: vec![1.0e-30, -1.0e-29, 120., 0.75],
    };
    crate::color::linear::apply(&pr, &mut f, 0.).unwrap();
    assert_eq!(f.d, vec![2.0e-30, -2.0e-29, 240., 0.75]);
}

#[test]
fn managed_rational_retime_exact_native_boundaries_split_and_stale_speed_cache() {
    let d = Temp::new();
    let src = d.path("retime.mp4");
    movie(&src, true);
    let (mut s, id, tr, c) = setup(&src);
    op(
        &mut s,
        "project_set",
        json!({"render_quality":"current","auto_motion_blur":0}),
    );
    set_managed(&mut s, 3);
    enroll(&mut s, &id);
    op(
        &mut s,
        "trim_clip",
        json!({"clip_id":c,"in_point":0.398,"duration":at(12)}),
    );
    let mut cache = Cache::new();
    render::prepare_range(&s.project, &mut cache, at(5), at(5)).unwrap();
    op(
        &mut s,
        "set_speed",
        json!({"clip_id":c,"speed":1000./1001.}),
    );
    assert!(has_retimed_project(&s.project));
    assert!(
        render::render_frame(&s.project, at(5), &cache).is_err(),
        "old clock cache cannot serve a new retime"
    );
    let binding = &s.project.editorial.original_vfr[&id];
    let clock = plan(&s.project, s.project.find_clip(&c).unwrap(), binding).unwrap();
    assert_eq!(
        clock.ordinal(binding, 1).unwrap(),
        ticks().partition_point(|pt| *pt <= 439) - 1
    );
    assert_eq!(
        clock.ordinal(binding, 2).unwrap(),
        ticks().partition_point(|pt| *pt <= 481) - 1
    );
    let bytes = raw(&src, "yuv420p");
    let mut expected = vec![];
    for i in 0..12 {
        let tick = (398 * 3 + i as i64 * 125) / 3;
        let ordinal = ticks().partition_point(|pt| *pt <= tick) - 1;
        let n = W * H * 3 / 2;
        let want = managed::Converter::new(W, H, 3)
            .unwrap()
            .decode(&bytes[n * ordinal..n * (ordinal + 1)])
            .unwrap();
        render::prepare_range(&s.project, &mut cache, at(4 + i), at(4 + i)).unwrap();
        let got = render::render_frame(&s.project, at(4 + i), &cache).unwrap();
        compare_float(&got.d, &want, "exact retimed native interval");
        expected.push(got.d);
    }
    for v in [1.0000000000000002, 0.24999999999999997, 4.000000000000001] {
        refused(&mut s, "set_speed", json!({"clip_id":c,"speed":v}));
    }
    refused(&mut s, "trim_clip", json!({"clip_id":c,"in_point":0.99}));
    refused(&mut s, "split_clip", json!({"clip_id":c,"at":at(5)+0.001}));
    refused(
        &mut s,
        "ripple_trim",
        json!({"clip_id":c,"edge":"head","delta":at(1)}),
    );
    refused(&mut s, "slip_clip", json!({"clip_id":c,"delta":at(1)}));
    refused(&mut s, "split_all_at", json!({"at":at(5)}));
    refused(
        &mut s,
        "insert_gap",
        json!({"track_id":tr,"at":at(5),"duration":at(1)}),
    );
    let right = op(&mut s, "split_clip", json!({"clip_id":c,"at":at(5)}))["right_clip_id"]
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(s.project.find_clip(&right).unwrap().duration, at(11));
    let b = &s.project.editorial.original_vfr[&id];
    let r = plan(&s.project, s.project.find_clip(&right).unwrap(), b).unwrap();
    assert_eq!(r.base * 3, 439 * r.den * 3 + 2 * r.den);
    for (i, want) in expected.iter().enumerate() {
        render::prepare_range(&s.project, &mut cache, at(4 + i), at(4 + i)).unwrap();
        assert_eq!(
            &render::render_frame(&s.project, at(4 + i), &cache)
                .unwrap()
                .d,
            want
        );
    }
    // A high absolute record address retains exact rational source phase;
    // split computes absolute integer frame coordinates, not float differences.
    let mut high = s.project.clone();
    let shifted = high.find_clip_mut(&right).unwrap();
    shifted.start = at(899_000);
    let old = plan(&high, high.find_clip(&right).unwrap(), b).unwrap();
    let plan = exact_retime_split(&high, high.find_clip(&right).unwrap(), at(899_003))
        .unwrap()
        .unwrap();
    let mut l = high.find_clip(&right).unwrap().clone();
    let mut rr = l.clone();
    plan.apply(&mut l, &mut rr);
    let next = super::plan(&high, &rr, b).unwrap();
    assert_eq!(next.base, old.base + 3 * old.step);
    assert_eq!(next.ordinal(b, 0).unwrap(), old.ordinal(b, 3).unwrap());
}

fn highbit_movie(path: &Path, layout: Layout) -> Vec<u8> {
    highbit_movie_color(path, layout, SourceColor::Bt709Sdr)
}
fn highbit_movie_color(path: &Path, layout: Layout, source_color: SourceColor) -> Vec<u8> {
    let ch = layout.chroma_rows(H);
    let mut all = vec![];
    let mut expected = vec![];
    for n in 0..30 {
        // Build u16 words explicitly rather than converting an 8-bit path.
        let mut raw = Vec::with_capacity(layout.frame_bytes(W, H).unwrap());
        for y in 0..H {
            for x in 0..W {
                raw.extend((((11 * x + 17 * y + 19 * n) % 1024) as u16).to_le_bytes());
            }
        }
        for y in 0..ch {
            for x in 0..W / 2 {
                raw.extend((((203 * x + 311 * y + 7 * n) % 1024) as u16).to_le_bytes());
            }
        }
        for y in 0..ch {
            for x in 0..W / 2 {
                raw.extend(
                    (((721 + 1024 * 512 - 109 * x + 215 * y + 11 * n) % 1024) as u16).to_le_bytes(),
                );
            }
        }
        all.extend_from_slice(&raw);
        if n != 4 && n != 12 {
            expected.extend_from_slice(&raw);
        }
    }
    let (matrix, primaries, transfer) = source_color.tags();
    let x264 = format!("colorprim={primaries}:transfer={transfer}:colormatrix={matrix}");
    let tag = [
        "-color_range",
        "tv",
        "-colorspace",
        matrix,
        "-color_primaries",
        primaries,
        "-color_trc",
        transfer,
        "-chroma_sample_location",
        "left",
    ];
    let mut cmd = Command::new("ffmpeg");
    cmd.args([
        "-v",
        "error",
        "-nostdin",
        "-f",
        "rawvideo",
        "-pix_fmt",
        layout.name(),
        "-s",
        "96x64",
        "-r",
        "25",
    ])
    .args(tag)
    .args([
        "-i",
        "-",
        "-vf",
        "select=not(eq(n\\,4)+eq(n\\,12)),setsar=1",
        "-filter_threads",
        "1",
        "-an",
        "-c:v",
        "libx264",
        "-qp",
        "0",
        "-g",
        "1",
        "-bf",
        "0",
        "-pix_fmt",
        layout.name(),
        "-threads:v",
        "1",
        "-x264-params",
        &x264,
    ])
    .args(tag)
    .args([
        "-enc_time_base",
        "1:1000",
        "-video_track_timescale",
        "1000",
        "-fps_mode",
        "passthrough",
    ])
    .arg(path)
    .stdin(std::process::Stdio::piped())
    .stderr(std::process::Stdio::piped());
    let mut child = cmd.spawn().unwrap();
    child.stdin.take().unwrap().write_all(&all).unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(
        raw(path, layout.name()),
        expected,
        "actual high-bit codec is not word-lossless"
    );
    expected
}

#[test]
fn native_ten_bit_420_and_422_exact_evidence_and_managed_only() {
    for layout in [Layout::Yuv420p10le, Layout::Yuv422p10le] {
        let d = Temp::new();
        let src = d.path("native10.mp4");
        let expected = highbit_movie(&src, layout);
        let (mut s, id, _, clip) = setup(&src);
        refused(
            &mut s,
            "set_original_vfr_conform",
            json!({"asset_id":id,"enabled":true}),
        );
        op(&mut s, "project_set", json!({"render_quality":"current"}));
        set_managed(&mut s, 3);
        let receipt = enroll(&mut s, &id);
        assert_eq!(
            receipt["working_color"]["native_pixel_format"],
            layout.name()
        );
        assert_eq!(receipt["working_color"]["native_code_bits"], 10);
        let b = &s.project.editorial.original_vfr[&id];
        assert_eq!(b.layout().unwrap(), layout);
        assert_eq!(b.version, 2);
        assert!(b.native_yuv420p_frame_sha256.is_empty());
        let bytes = layout.frame_bytes(W, H).unwrap();
        for (i, y) in expected.chunks_exact(bytes).enumerate() {
            assert_eq!(b.hashes()[i], crate::deps::sha256_hex(y));
        }
        let canonical = serde_json::to_value(b).unwrap();
        assert!(canonical.get("native_yuv420p_frame_sha256").is_none());
        assert_eq!(canonical["native_layout"], layout.name());
        let mut bad = b.clone();
        bad.native_yuv420p_frame_sha256 = bad.native_10bit_yuv_frame_sha256.clone();
        assert!(bad.validate().is_err());
        let mut bad = b.clone();
        bad.version = 1;
        assert!(bad.validate().is_err());
        assert!(has_highbit_project(&s.project));
        assert_eq!(crate::buildinfo::project_schema_version(&s.project), 29);
        refused(
            &mut s,
            "set_color_pipeline",
            json!({"settings":{"enabled":false}}),
        );
        op(
            &mut s,
            "set_speed",
            json!({"clip_id":clip,"speed":1000./1001.}),
        );
        let b = &s.project.editorial.original_vfr[&id];
        let clock = plan(&s.project, s.project.find_clip(&clip).unwrap(), b).unwrap();
        let mut cache = Cache::new();
        for i in [4, 5, 14, 23] {
            let j = clock.ordinal(b, i - 4).unwrap();
            let want = managed::Converter::new_layout(W, H, 3, layout)
                .unwrap()
                .decode(&expected[j * bytes..(j + 1) * bytes])
                .unwrap();
            render::prepare_range(&s.project, &mut cache, at(i), at(i)).unwrap();
            let actual = render::render_frame(&s.project, at(i), &cache).unwrap();
            assert_eq!(actual.d, want);
        }
    }
}

#[test]
fn explicit_native_scene_hlg_tags_mixed_color_report_and_reference_white_invariance() {
    let d = Temp::new();
    let src = d.path("scene-hlg.mp4");
    let color = SourceColor::Bt2020HlgScene;
    let layout = Layout::Yuv422p10le;
    let raw = highbit_movie_color(&src, layout, color);
    let (mut s, id, _, clip) = setup(&src);
    let args = json!({"asset_id":id,"enabled":true,"source_color":"bt2020_hlg_scene"});
    refused(&mut s, "set_original_vfr_conform", args.clone());
    op(&mut s, "project_set", json!({"render_quality":"current"}));
    set_managed(&mut s, 3);
    // Literal HLG metadata is not an automatic inference or opt-in.
    refused(
        &mut s,
        "set_original_vfr_conform",
        json!({"asset_id":id,"enabled":true}),
    );
    let receipt = op(&mut s, "set_original_vfr_conform", args);
    assert_eq!(receipt["working_color"]["binding_version"], 3);
    assert_eq!(receipt["working_color"]["source_gamut"], 1);
    assert_eq!(receipt["working_color"]["source_transfer"], 7);
    assert_eq!(receipt["working_color"]["display_ootf_applied"], false);
    assert_eq!(
        receipt["working_color"]["reference_white_applied_to_source"],
        false
    );
    let b = &s.project.editorial.original_vfr[&id];
    assert_eq!(b.color().unwrap(), color);
    assert_eq!(b.version, 3);
    assert!(has_hlg_project(&s.project) && has_highbit_project(&s.project));
    assert_eq!(crate::buildinfo::project_schema_version(&s.project), 30);
    let mut malformed = b.clone();
    malformed.version = 2;
    assert!(malformed.validate().is_err());
    let mut malformed = b.clone();
    malformed.source_color = None;
    assert!(malformed.validate().is_err());
    let bytes = layout.frame_bytes(W, H).unwrap();
    for (i, frame) in raw.chunks_exact(bytes).enumerate() {
        assert_eq!(b.hashes()[i], crate::deps::sha256_hex(frame));
    }
    let inspect = op(&mut s, "inspect_color_pipeline", json!({}));
    let c = &inspect["media_input_contracts"][0];
    assert_eq!(c["input_gamut_id"].as_f64(), Some(1.));
    assert_eq!(c["input_transfer_id"].as_f64(), Some(7.));
    assert_eq!(c["source_domain"], "scene_relative");
    assert_eq!(c["display_ootf_applied"], false);
    assert_eq!(c["reference_delivery_input_supported"], false);
    let mut cache = Cache::new();
    let i = 11;
    let j = oracle(i - 4);
    let want = managed::Converter::new_profile(W, H, 3, layout, color)
        .unwrap()
        .decode(&raw[j * bytes..(j + 1) * bytes])
        .unwrap();
    render::prepare_range(&s.project, &mut cache, at(i), at(i)).unwrap();
    let original = render::render_frame(&s.project, at(i), &cache).unwrap();
    compare_float(&original.d, &want, "actual HLG source frame");
    let mut q = managed_settings(3);
    q["reference_white"] = json!(203.);
    op(&mut s, "set_color_pipeline", json!({"settings":q}));
    let again = render::render_frame(&s.project, at(i), &cache).unwrap();
    assert!(again
        .d
        .iter()
        .zip(&original.d)
        .all(|(a, b)| a.to_bits() == b.to_bits()));
    refused(
        &mut s,
        "set_color_pipeline",
        json!({"settings":{"enabled":false}}),
    );
    refused(
        &mut s,
        "set_clip_input_color",
        json!({"clip_id":clip,"gamut":1,"transfer":7}),
    );
    refused(
        &mut s,
        "set_original_vfr_conform",
        json!({"asset_id":id,"enabled":false,"source_color":"bt2020_hlg_scene"}),
    );
}

#[test]
fn explicit_native_aperture_conform_record_grid_cache_reopen_and_refusals() {
    let d = Temp::new();
    let src = d.path("aperture.mp4");
    movie(&src, true);
    let (mut s, id, tr, clip) = setup(&src);
    op(
        &mut s,
        "project_set",
        json!({"width":80,"height":48,"render_quality":"current","auto_motion_blur":0}),
    );
    set_managed(&mut s, 0);
    // A mismatched native raster must still fail without an explicit review.
    refused(
        &mut s,
        "set_original_vfr_conform",
        json!({"asset_id":id,"enabled":true}),
    );
    let spec = json!({"canvas":[80,48],"source_rect":[3,5,90,54],"destination_rect":[5,4,60,36],"filter":"pixel_area"});
    let cmd = json!({"asset_id":id,"enabled":true,"reformat":spec});
    let receipt = op(&mut s, "set_original_vfr_conform", cmd.clone());
    assert_eq!(receipt["aperture_reformat"]["transparent_exterior"], true);
    assert_eq!(receipt["aperture_reformat"]["profile"], spec);
    assert!(has_aperture_project(&s.project));
    assert_eq!(crate::buildinfo::project_schema_version(&s.project), 31);
    let binding = s.project.editorial.original_vfr[&id].clone();
    let source = raw(&src, "yuv420p");
    assert_eq!(
        binding.hashes(),
        source
            .chunks_exact(W * H * 3 / 2)
            .map(crate::deps::sha256_hex)
            .collect::<Vec<_>>()
    );
    let i = 9;
    let native = managed_reference(&source, i - 4, 0);
    // Independent direct 2D product weights for exact 3:2 box mapping.
    // Each axis alternates [2,1]/3 and [1,2]/3 on adjacent native texels.
    let aperture = |dx: usize, dy: usize| {
        let weights = |j: usize| if j % 2 == 0 { [2., 1.] } else { [1., 2.] };
        let mut out = vec![0f32; 80 * 48 * 4];
        for y in 0..36 {
            for x in 0..60 {
                let wxy = weights(x);
                let wy = weights(y);
                let sy = 5 + y * 3 / 2;
                let sx = 3 + x * 3 / 2;
                let dest = ((dy + y) * 80 + dx + x) * 4;
                for c in 0..3 {
                    let mut sum = 0.;
                    for v in 0..2 {
                        for u in 0..2 {
                            sum +=
                                f64::from(native[((sy + v) * W + sx + u) * 4 + c]) * wxy[u] * wy[v];
                        }
                    }
                    out[dest + c] = (sum / 9.) as f32;
                }
                out[dest + 3] = 1.;
            }
        }
        out
    };
    let mut cache = Cache::new();
    render::prepare_range(&s.project, &mut cache, at(i), at(i)).unwrap();
    let frame = cache.frames_of(&clip).unwrap();
    assert_eq!(frame.fs, 80 * 48 * 4);
    compare_float(
        frame.get_float(i - 4).unwrap(),
        &aperture(5, 4),
        "prepared record aperture",
    );
    compare_float(
        &render::render_frame_opts(&s.project, at(i), &cache, true)
            .unwrap()
            .d,
        &aperture(5, 4),
        "transparent actual timeline aperture",
    );
    let mut changed = cmd.clone();
    changed["reformat"]["destination_rect"] = json!([7, 6, 60, 36]);
    let mut good_binding = binding.clone();
    op(&mut s, "set_original_vfr_conform", changed.clone());
    good_binding.reformat = s.project.editorial.original_vfr[&id].reformat;
    assert_eq!(good_binding, s.project.editorial.original_vfr[&id]);
    assert!(
        render::render_frame_opts(&s.project, at(i), &cache, true).is_err(),
        "old prepared geometry must not pass"
    );
    render::prepare_range(&s.project, &mut cache, at(i), at(i)).unwrap();
    compare_float(
        &render::render_frame_opts(&s.project, at(i), &cache, true)
            .unwrap()
            .d,
        &aperture(7, 6),
        "re-reviewed destination",
    );
    refused(
        &mut s,
        "set_original_vfr_conform",
        json!({"asset_id":id,"enabled":true}),
    );
    refused(&mut s, "project_set", json!({"width":82}));
    refused(
        &mut s,
        "set_color_pipeline",
        json!({"settings":{"enabled":false}}),
    );
    let mut bad = changed.clone();
    bad["reformat"]["source_rect"] = json!([8, 8, 90, 54]);
    refused(&mut s, "set_original_vfr_conform", bad);
    op(&mut s, "set_track", json!({"track_id":tr,"locked":true}));
    refused(&mut s, "set_original_vfr_conform", cmd);
    op(&mut s, "set_track", json!({"track_id":tr,"locked":false}));
    let saved = d.path("aperture.kimo");
    op(&mut s, "save_project", json!({"path":saved}));
    let doc: Value = serde_json::from_slice(&fs::read(&saved).unwrap()).unwrap();
    assert_eq!(doc["kimo"]["schema_version"], 31);
    op(&mut s, "load_project", json!({"path":saved}));
    render::prepare_range(&s.project, &mut cache, at(i), at(i)).unwrap();
    compare_float(
        &render::render_frame_opts(&s.project, at(i), &cache, true)
            .unwrap()
            .d,
        &aperture(7, 6),
        "saved/reopened aperture",
    );
    let mut legacy = doc;
    legacy["kimo"]["schema_version"] = json!(30);
    let bad = d.path("downgraded.kimo");
    fs::write(&bad, serde_json::to_vec(&legacy).unwrap()).unwrap();
    refused(&mut s, "load_project", json!({"path":bad}));
    op(&mut s, "delete_clip", json!({"clip_id":clip}));
    assert_eq!(crate::buildinfo::project_schema_version(&s.project), 31);
}

#[test]
fn exact_native_timewarp_actual_forward_reverse_hold_split_trim_and_cache() {
    let d = Temp::new();
    let src = d.path("timewarp.mp4");
    movie(&src, true);
    let (mut s, id, tr, clip) = setup(&src);
    op(
        &mut s,
        "project_set",
        json!({"render_quality":"current","auto_motion_blur":0}),
    );
    set_managed(&mut s, 0);
    op(
        &mut s,
        "trim_clip",
        json!({"clip_id":clip,"duration":at(14)}),
    );
    enroll(&mut s, &id);
    let keys=[(0,492),(3,1042),(5,1042),(9,321),(12,1683),(14,2004)]
        .into_iter().map(|(record_frame,source_tick_num)|json!({"record_frame":record_frame,"source_tick_num":source_tick_num})).collect::<Vec<_>>();
    let cmd = json!({"clip_id":clip,"enabled":true,"tick_den":4,"keys":keys});
    op(&mut s, "set_original_vfr_timewarp", cmd.clone());
    assert_eq!(crate::buildinfo::project_schema_version(&s.project), 32);
    let binding = s.project.editorial.original_vfr[&id].clone();
    let native = raw(&src, "yuv420p");
    let ticks_exact = [
        123, 168, 214, 260, 260, 260, 215, 170, 125, 80, 193, 307, 420, 460,
    ];
    let points = ticks();
    let expected = ticks_exact
        .iter()
        .map(|&t| {
            let j = points.partition_point(|x| *x <= t) - 1;
            let bytes = W * H * 3 / 2;
            managed::Converter::new(W, H, 0)
                .unwrap()
                .decode(&native[j * bytes..(j + 1) * bytes])
                .unwrap()
        })
        .collect::<Vec<_>>();
    let mut cache = Cache::new();
    render::prepare_range(&s.project, &mut cache, at(4), at(17)).unwrap();
    for (i, want) in expected.iter().enumerate() {
        compare_float(
            &render::render_frame(&s.project, at(4 + i), &cache)
                .unwrap()
                .d,
            want,
            "actual timewarp native ordinal",
        );
    }
    let mut changed = cmd.clone();
    changed["keys"][1]["source_tick_num"] = json!(803);
    op(&mut s, "set_original_vfr_timewarp", changed);
    assert!(
        render::render_frame(&s.project, at(5), &cache).is_err(),
        "old mapped window must be re-prepared"
    );
    op(&mut s, "set_original_vfr_timewarp", cmd.clone());
    assert_eq!(s.project.editorial.original_vfr[&id], binding);
    let split = op(&mut s, "split_clip", json!({"clip_id":clip,"at":at(11)}));
    let right = split["right_clip_id"].as_str().unwrap();
    let maps = [
        s.project
            .find_clip(&clip)
            .unwrap()
            .native_vfr_timewarp
            .as_ref()
            .unwrap(),
        s.project
            .find_clip(right)
            .unwrap()
            .native_vfr_timewarp
            .as_ref()
            .unwrap(),
    ];
    assert_eq!(
        (
            maps[0].window_start,
            maps[0].window_count,
            maps[1].window_start,
            maps[1].window_count
        ),
        (0, 7, 7, 7)
    );
    render::prepare_range(&s.project, &mut cache, at(4), at(17)).unwrap();
    for (i, want) in expected.iter().enumerate() {
        compare_float(
            &render::render_frame(&s.project, at(4 + i), &cache)
                .unwrap()
                .d,
            want,
            "split same retained native curve",
        );
    }
    op(
        &mut s,
        "trim_clip",
        json!({"clip_id":right,"duration":at(5)}),
    );
    assert_eq!(
        s.project
            .find_clip(right)
            .unwrap()
            .native_vfr_timewarp
            .as_ref()
            .unwrap()
            .window_count,
        5
    );
    refused(&mut s, "trim_clip", json!({"clip_id":right,"in_point":0.5}));
    refused(
        &mut s,
        "trim_clip",
        json!({"clip_id":right,"duration":at(8)}),
    );
    refused(&mut s, "set_speed", json!({"clip_id":right,"speed":0.5}));
    refused(
        &mut s,
        "set_original_vfr_conform",
        json!({"asset_id":id,"enabled":false}),
    );
    op(&mut s, "set_track", json!({"track_id":tr,"locked":true}));
    refused(
        &mut s,
        "set_original_vfr_timewarp",
        json!({"clip_id":right,"enabled":false,"native_in_tick":120}),
    );
    op(&mut s, "set_track", json!({"track_id":tr,"locked":false}));
    let saved = d.path("timewarp.kimo");
    op(&mut s, "save_project", json!({"path":saved}));
    let mut doc: Value = serde_json::from_slice(&fs::read(&saved).unwrap()).unwrap();
    assert_eq!(doc["kimo"]["schema_version"], 32);
    op(&mut s, "load_project", json!({"path":saved}));
    render::prepare_range(&s.project, &mut cache, at(4), at(15)).unwrap();
    for (i, want) in expected[..12].iter().enumerate() {
        compare_float(
            &render::render_frame(&s.project, at(4 + i), &cache)
                .unwrap()
                .d,
            want,
            "saved warped record window",
        );
    }
    doc["kimo"]["schema_version"] = json!(31);
    let downgraded = d.path("downgraded-timewarp.kimo");
    fs::write(&downgraded, serde_json::to_vec(&doc).unwrap()).unwrap();
    refused(&mut s, "load_project", json!({"path":downgraded}));
    op(
        &mut s,
        "set_original_vfr_timewarp",
        json!({"clip_id":right,"enabled":false,"native_in_tick":120}),
    );
    op(
        &mut s,
        "set_original_vfr_timewarp",
        json!({"clip_id":clip,"enabled":false,"native_in_tick":120}),
    );
    assert!(!has_timewarp_project(&s.project));
    assert_eq!(crate::buildinfo::project_schema_version(&s.project), 26);
}

#[test]
fn native_scene_plate_turnover_keeps_physical_handles_and_exact_retained_timewarp_rationals() {
    let d = Temp::new();
    let src = d.path("scene-turnover.mp4");
    movie(&src, true);
    let (mut s, id, _, clip) = setup(&src);
    op(
        &mut s,
        "project_set",
        json!({"render_quality":"current","auto_motion_blur":0}),
    );
    set_managed(&mut s, 0);
    op(
        &mut s,
        "trim_clip",
        json!({"clip_id":clip,"duration":at(14)}),
    );
    enroll(&mut s, &id);
    let keys=[(0,492),(3,1042),(5,1042),(9,321),(12,1683),(14,2004)].into_iter()
        .map(|(record_frame,source_tick_num)|json!({"record_frame":record_frame,"source_tick_num":source_tick_num})).collect::<Vec<_>>();
    op(
        &mut s,
        "set_original_vfr_timewarp",
        json!({"clip_id":clip,"enabled":true,"tick_den":4,"keys":keys}),
    );
    op(
        &mut s,
        "set_property",
        json!({"clip_id":clip,"property":"x","value":3}),
    );
    op(
        &mut s,
        "set_property",
        json!({"clip_id":clip,"property":"opacity","value":0.75}),
    );
    let l = turnover::plan_plate(&s.project, &clip, 2, 3).unwrap();
    assert_eq!(l.record_frame_map.len(), 14);
    assert_eq!(l.record_frame_map[1].source_tick_num, "1013");
    assert_eq!(l.record_frame_map[1].source_tick_den, "6");
    assert_eq!(
        l.record_frame_map[4].source_ordinal,
        l.record_frame_map[5].source_ordinal
    );
    assert!(l.record_frame_map[7].source_ordinal < l.record_frame_map[5].source_ordinal);
    assert_eq!(l.physical_frames.first().unwrap().plate_frame, 999);
    assert_eq!(
        l.physical_frames.len(),
        l.shot_native_envelope[1] - l.shot_native_envelope[0] + 5
    );
    let raw = raw(&src, "yuv420p");
    let n = W * H * 3 / 2;
    let mut decoded = Vec::new();
    turnover::stream(&s.project, &l, |r, fr| {
        let want = managed::Converter::new(W, H, 0)
            .unwrap()
            .decode(&raw[r.source_ordinal * n..(r.source_ordinal + 1) * n])
            .unwrap();
        compare_float(
            &fr.d,
            &want,
            "raw native plate full ordinal, no optical placement or review opacity",
        );
        assert!(fr.d.chunks_exact(4).all(|p| p[3] == 1.));
        decoded.push(r.source_ordinal);
        if r.plate_index == 0 {
            let replay = turnover::review_frame(&l, fr, true)?;
            for y in 0..H {
                for x in 0..W {
                    let i = (y * W + x) * 4;
                    if x < 3 {
                        assert_eq!(&replay.d[i..i + 4], &[0.; 4]);
                    } else {
                        assert_eq!(&replay.d[i..i + 3], &want[i - 12..i - 9]);
                        assert_eq!(replay.d[i + 3], 0.75);
                    }
                }
            }
        }
        Ok(())
    })
    .unwrap();
    assert_eq!(
        decoded,
        l.physical_frames
            .iter()
            .map(|f| f.source_ordinal)
            .collect::<Vec<_>>()
    );
    let mut forged = l.clone();
    forged.record_frame_map[0].source_tick_num = forged.physical_frames
        [forged.record_frame_map[0].plate_index]
        .source_interval_end_pts
        .to_string();
    forged.record_frame_map[0].source_tick_den = "1".into();
    assert!(forged.validate().is_err());
    assert!(turnover::plan_plate(&s.project, &clip, 1000, 0).is_err());
}

#[test]
fn exact_aaf_cfr25_profile_does_not_widen_legacy_vfr_admission() {
    let s="12".repeat(32);
    let mut b=Binding{version:2,original_sha256:s.clone(),original_bytes:1234,width:16,height:16,source_time_base_num:1,source_time_base_den:1000,presentation_ticks:vec![0,40,80],exclusive_end_tick:120,native_yuv420p_frame_sha256:vec![],native_layout:Some(Layout::Yuv422p10le),native_10bit_yuv_frame_sha256:vec![s.clone();3],source_color:None,reformat:None,reviewed_aaf_cfr25:false};
    assert!(b.validate().unwrap_err().contains("genuinely irregular"));
    assert!(serde_json::to_value(&b).unwrap().get("reviewed_aaf_cfr25").is_none());
    b.reviewed_aaf_cfr25=true;assert!(b.validate().is_ok());
    b.presentation_ticks[1]=41;assert!(b.validate().is_err());b.presentation_ticks[1]=40;
    b.exclusive_end_tick=121;assert!(b.validate().is_err());b.exclusive_end_tick=120;
    b.native_layout=Some(Layout::Yuv420p10le);assert!(b.validate().is_err());
}
