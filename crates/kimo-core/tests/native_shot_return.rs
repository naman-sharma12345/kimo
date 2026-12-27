//! Actual W15 VFR turnover -> facility-authored FLOAT EXRs -> portable exact
//! record project. Independent raw working samples and transparent renderer.
use exr::prelude::*;
use kimo_core::{
    commands::{dispatch, Session},
    render,
};
use serde_json::{json, Value};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};
struct Temp(PathBuf);
impl Temp {
    fn new() -> Self {
        let p = std::env::temp_dir().join(format!(
            "kimo-native-return-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir(&p).unwrap();
        Self(p)
    }
    fn p(&self, n: &str) -> PathBuf {
        self.0.join(n)
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
fn sha(p: &Path) -> String {
    kimo_core::deps::sha256_hex(&fs::read(p).unwrap())
}
fn write_manifest(path: &Path, v: &Value) -> String {
    fs::write(path, serde_json::to_vec_pretty(v).unwrap()).unwrap();
    sha(path)
}
fn op(s: &mut Session, n: &str, a: Value) -> Value {
    dispatch(s, n, &a).unwrap_or_else(|e| panic!("{n}: {e}"))
}
fn vfr(p: &Path) {
    let out = Command::new("ffmpeg")
        .args([
            "-v",
            "error",
            "-nostdin",
            "-f",
            "lavfi",
            "-i",
            "color=gray:s=64x64:r=10:d=2",
            "-vf",
            "geq=lum='24+N*8':cb=128:cr=128,select='not(eq(n,5))'",
            "-filter_threads",
            "1",
            "-fps_mode",
            "vfr",
            "-c:v",
            "libx264",
            "-x264-params",
            "bframes=2:b-adapt=0:scenecut=0",
            "-x264opts",
            "colormatrix=bt709:colorprim=bt709:transfer=bt709",
            "-g",
            "20",
            "-crf",
            "12",
            "-pix_fmt",
            "yuv420p",
            "-color_range",
            "tv",
            "-colorspace",
            "bt709",
            "-color_primaries",
            "bt709",
            "-color_trc",
            "bt709",
            "-threads:v",
            "1",
        ])
        .arg(p)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}
fn work(n: i64, x: usize, associated: bool) -> [f32; 4] {
    let a = match x % 3 {
        0 => 0.5,
        1 => 1.,
        _ => 0.,
    };
    if associated && a == 0. {
        [0., 0., 0., 0.]
    } else {
        [1. + (n - 998) as f32 * 0.25, -0.25, 0.375, a]
    }
}
fn exr_frame(
    path: &Path,
    n: i64,
    associated: bool,
    marker: i64,
    header_associated: bool,
    gamut: usize,
    bad_zero: bool,
) {
    use exr::meta::attribute::{AttributeValue, Chromaticities};
    let (c, w) = kimo_core::color::managed::chroma(gamut);
    let pt = |v: [f64; 2]| Vec2(v[0] as f32, v[1] as f32);
    let mut attr = LayerAttributes::named("facility-return");
    attr.white_luminance = Some(100.);
    attr.adopted_neutral = Some(pt(w));
    attr.other.insert(
        Text::from("kimoAlphaMode"),
        AttributeValue::Text(Text::from(if header_associated {
            "associated"
        } else {
            "straight"
        })),
    );
    attr.other.insert(
        Text::from("kimoPlateFrame"),
        AttributeValue::I32(marker as i32),
    );
    attr.other
        .insert(Text::from("kimoPlateRateNum"), AttributeValue::I32(10));
    attr.other
        .insert(Text::from("kimoPlateRateDen"), AttributeValue::I32(1));
    let layer = Layer::new(
        (64, 64),
        attr,
        Encoding::SMALL_FAST_LOSSLESS,
        SpecificChannels::rgba(|pos: Vec2<usize>| {
            let p = work(n, pos.x(), associated);
            let a = p[3];
            let k = if associated { a } else { 1. };
            (
                if bad_zero && a == 0. { 1. } else { p[0] * k },
                p[1] * k,
                p[2] * k,
                a,
            )
        }),
    );
    let mut image = Image::from_layer(layer);
    image.attributes.chromaticities = Some(Chromaticities {
        red: pt(c[0]),
        green: pt(c[1]),
        blue: pt(c[2]),
        white: pt(w),
    });
    image.write().to_file(path).unwrap();
}
fn facility_frame(d: &Path, n: i64) -> PathBuf {
    d.join(format!("frame-{n:06}.exr"))
}
fn row(d: &Path, plate: i64, ordinal: i64) -> Value {
    let p = facility_frame(d, plate);
    json!({"plate_frame":plate,"source_ordinal":ordinal,"sha256":sha(&p),"bytes":fs::metadata(&p).unwrap().len()})
}
fn facility(d: &Path, p: &Value, digest: &str, associated: bool) -> Value {
    let rows: Vec<_> = p["plate_frames"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| {
            let n = r["plate_frame"].as_i64().unwrap();
            let o = r["source_ordinal"].as_i64().unwrap();
            exr_frame(
                &facility_frame(d, n),
                n,
                associated,
                n,
                associated,
                3,
                false,
            );
            row(d, n, o)
        })
        .collect();
    json!({"schema":"kimo.native-shot-return.1","plate_manifest_sha256":digest,"plate_movie_sha256":p["output_sha256"],"source_clip_id":p["clip_id"],"source_asset_id":p["asset_id"],"source_original_sha256":p["original_sha256"],"facility_shot_id":"SH010","facility_version":"v004","width":64,"height":64,"color":{"transfer":"scene_linear","gamut":3,"reference_white":100,"alpha":if associated{"associated"}else{"straight"}},"frames":rows})
}
fn fail(s: &mut Session, a: Value, want: &str) {
    let old = serde_json::to_vec(&s.project).unwrap();
    let h = s.undo.len();
    let dest = PathBuf::from(a["output_dir"].as_str().unwrap());
    let e = dispatch(s, "ingest_native_shot_return", &a)
        .expect_err("invalid facility return must refuse");
    assert!(e.contains(want), "{e}");
    assert!(!dest.exists());
    assert_eq!(serde_json::to_vec(&s.project).unwrap(), old);
    assert_eq!(s.undo.len(), h);
}
#[test]
fn facility_return_replays_exact_native_vfr_record_mapping_and_scene_linear_alpha_without_mutating_edit(
) {
    let t = Temp::new();
    let film = t.p("camera.mov");
    vfr(&film);
    let camera_sha = sha(&film);
    let mut s = Session::new();
    op(
        &mut s,
        "new_project",
        json!({"width":64,"height":64,"fps":10}),
    );
    let aid = op(&mut s, "import_media", json!({"path":film}))["asset_id"].clone();
    op(&mut s, "pin_original_media", json!({"asset_ids":[aid]}));
    let tr = op(&mut s, "add_track", json!({}))["track_id"].clone();
    let clip=op(&mut s,"add_clip",json!({"track_id":tr,"source_type":"media","asset_id":aid,"start":1.2,"duration":0.4,"in_point":0.3}))["clip_id"].clone();
    let plate = t.p("original-plate");
    let out = op(
        &mut s,
        "export_native_shot_plate",
        json!({"clip_id":clip,"output_dir":plate,"handle_frames_before":2,"handle_frames_after":2,"raw_source_only":true,"max_output_mib":16}),
    );
    let pm = plate.join("plate-map.json");
    let p: Value = serde_json::from_slice(&fs::read(&pm).unwrap()).unwrap();
    let pd = out["manifest_sha256"].as_str().unwrap();
    let original_movie_sha = sha(&plate.join("plate.mov"));
    assert_eq!(
        p["record_frame_map"]
            .as_array()
            .unwrap()
            .iter()
            .map(|x| x["source_ordinal"].as_i64().unwrap())
            .collect::<Vec<_>>(),
        [3, 4, 4, 5]
    );
    let fd = t.p("facility");
    fs::create_dir(&fd).unwrap();
    let manifest = fd.join("return-manifest.json");
    let f = facility(&fd, &p, pd, true);
    let digest = write_manifest(&manifest, &f);
    let request = |dest: &Path, ret_hash: &str| json!({"plate_directory":plate,"plate_manifest_sha256":pd,"return_directory":fd,"return_manifest_sha256":ret_hash,"output_dir":dest,"max_output_mib":16});
    fail(
        &mut s,
        request(&t.p("unreviewed"), &"0".repeat(64)),
        "reviewed manifest content identity mismatch",
    );
    // A reviewed but internally forged original mapping must never be
    // trusted just because its bytes have a matching caller-supplied SHA.
    let bad_plate = t.p("forged-original-map");
    fs::create_dir(&bad_plate).unwrap();
    let mut forged = p.clone();
    forged["record_frame_map"][2]["source_ordinal"] = json!(5);
    let forged_digest = write_manifest(&bad_plate.join("plate-map.json"), &forged);
    let mut forged_return = f.clone();
    forged_return["plate_manifest_sha256"] = json!(forged_digest);
    let fh = write_manifest(&manifest, &forged_return);
    let mut bad = request(&t.p("bad-record-map"), &fh);
    bad["plate_directory"] = json!(bad_plate);
    bad["plate_manifest_sha256"] = json!(forged_digest);
    fail(&mut s, bad, "record sample mapping disagrees");
    let mut missing = f.clone();
    missing["frames"].as_array_mut().unwrap().pop();
    let m = write_manifest(&manifest, &missing);
    fail(
        &mut s,
        request(&t.p("missing-handle"), &m),
        "every native plate frame including handles",
    );
    let mut wrong = f.clone();
    wrong["frames"][2]["source_ordinal"] = json!(4);
    let m = write_manifest(&manifest, &wrong);
    fail(
        &mut s,
        request(&t.p("wrong-id"), &m),
        "facility frame identity/order",
    );
    let mut oversized = f.clone();
    oversized["frames"][0]["bytes"] = json!(64 << 20);
    let m = write_manifest(&manifest, &oversized);
    fail(&mut s, request(&t.p("over-cap"), &m), "storage bound");
    // Every failing image is a genuine EXR with its NEW exact reviewed byte
    // digest; failure is the actual alpha/ID/color metadata or sample contract.
    let changed = facility_frame(&fd, 1001);
    let original = fs::read(&changed).unwrap();
    for (name, marker, header_assoc, gamut, bad_zero, needle) in [
        (
            "header-alpha",
            1001,
            false,
            3,
            false,
            "alpha metadata conflicts",
        ),
        (
            "header-frame",
            1002,
            true,
            3,
            false,
            "plate frame marker conflicts",
        ),
        (
            "header-color",
            1001,
            true,
            0,
            false,
            "chromaticities conflict",
        ),
        (
            "emissive-zero",
            1001,
            true,
            3,
            true,
            "nonzero RGB at zero alpha",
        ),
    ] {
        exr_frame(&changed, 1001, true, marker, header_assoc, gamut, bad_zero);
        let mut v = f.clone();
        v["frames"][2] = row(&fd, 1001, 3);
        let h = write_manifest(&manifest, &v);
        fail(&mut s, request(&t.p(name), &h), needle);
    }
    fs::write(&changed, &original).unwrap();
    assert_eq!(write_manifest(&manifest, &f), digest);
    let other = facility_frame(&fd, 1002);
    let other_bytes = fs::read(&other).unwrap();
    fs::write(&changed, &other_bytes).unwrap();
    let e = dispatch(
        &mut s,
        "ingest_native_shot_return",
        &request(&t.p("substituted"), &digest),
    )
    .expect_err("valid changed return frame must not replace reviewed bytes");
    assert!(e.contains("identity"), "{e}");
    assert!(!t.p("substituted").exists());
    fs::write(&changed, &original).unwrap();
    let before = serde_json::to_vec(&s.project).unwrap();
    let uh = s.undo.len();
    let dest = t.p("returned");
    let r = op(&mut s, "ingest_native_shot_return", request(&dest, &digest));
    assert_eq!(r["native_returned_frames"], 7);
    assert_eq!(r["record_frames"], 4);
    assert_eq!(r["placed_clips"], 3);
    assert_eq!(r["project_changed"], false);
    assert_eq!(serde_json::to_vec(&s.project).unwrap(), before);
    assert_eq!(s.undo.len(), uh);
    assert_eq!(sha(&film), camera_sha);
    assert_eq!(sha(&pm), pd);
    assert_eq!(sha(&plate.join("plate.mov")), original_movie_sha);
    let ri = dest.join("return-map.json");
    assert_eq!(r["manifest_sha256"], sha(&ri));
    let m: Value = serde_json::from_slice(&fs::read(&ri).unwrap()).unwrap();
    assert_eq!(m["original_visual_equivalence_claimed"], false);
    assert_eq!(m["working_color"]["associated_input_unassociated"], true);
    assert_eq!(m["record_project_sha256"], sha(&dest.join("record.kimo")));
    assert_eq!(sha(&dest.join("original/plate-map.json")), pd);
    assert_eq!(sha(&dest.join("original/plate.mov")), original_movie_sha);
    assert_eq!(sha(&dest.join("facility/return-manifest.json")), digest);
    for frame in m["returned_frames"].as_array().unwrap() {
        let n = frame["plate_frame"].as_i64().unwrap();
        let file = dest.join(frame["facility_exr"].as_str().unwrap());
        assert_eq!(
            fs::read(&file).unwrap(),
            fs::read(facility_frame(&fd, n)).unwrap()
        );
        let work_file = dest.join(frame["working_file"].as_str().unwrap());
        let b = fs::read(&work_file).unwrap();
        assert_eq!(
            frame["decoded_straight_rgba_sha256"],
            kimo_core::deps::sha256_hex(&b[16..])
        );
        assert_eq!(frame["working_file_sha256"], sha(&work_file));
        let f = kimo_core::pixels::read(work_file.to_str().unwrap()).unwrap();
        for (i, pix) in f.d.chunks_exact(4).enumerate() {
            let expect = work(n, i % 64, true);
            assert!(
                pix.iter()
                    .zip(expect)
                    .all(|(a, b)| a.to_bits() == b.to_bits()),
                "native frame {n} pixel {i}"
            );
        }
    }
    assert!(dispatch(
        &mut s,
        "ingest_native_shot_return",
        &request(&dest, &digest)
    )
    .unwrap_err()
    .contains("already exists"));
    assert_eq!(sha(&ri), r["manifest_sha256"].as_str().unwrap());
    // Generate a separate genuine straight-alpha return; hidden RGB at zero
    // alpha is retained as authored in the working frame, not clipped.
    let straight = t.p("facility-straight");
    fs::create_dir(&straight).unwrap();
    let st = facility(&straight, &p, pd, false);
    let sd = write_manifest(&straight.join("return-manifest.json"), &st);
    let straight_out = t.p("returned-straight");
    let mut args = request(&straight_out, &sd);
    args["return_directory"] = json!(straight);
    op(&mut s, "ingest_native_shot_return", args);
    let w = kimo_core::pixels::read(
        straight_out
            .join("media/frame-001001.kimopx")
            .to_str()
            .unwrap(),
    )
    .unwrap();
    assert_eq!(&w.d[8..12], &work(1001, 2, false));
    assert_eq!(w.d[11], 0.);
    assert!(w.d[8] > 1.);
    // Portability proof: all original facility/turnover inputs offline and
    // the return package itself relocated, direct project reads exact pins.
    fs::rename(&fd, t.p("offline-facility")).unwrap();
    fs::rename(&plate, t.p("offline-original-plate")).unwrap();
    let moved = t.p("relocated-return");
    fs::rename(&dest, &moved).unwrap();
    let mut loaded = Session::new();
    op(
        &mut loaded,
        "load_project",
        json!({"path":moved.join("record.kimo")}),
    );
    assert_eq!(loaded.project.editorial.pinned_media.len(), 7);
    let expected = [1001, 1002, 1002, 1003];
    for (i, n) in expected.into_iter().enumerate() {
        let time = (12 + i) as f64 / 10.;
        render::prepare_at(&loaded.project, &mut loaded.cache, Some(time)).unwrap();
        let f = render::render_frame_opts(&loaded.project, time, &loaded.cache, true).unwrap();
        for x in [30, 31, 32] {
            let k = (30 * 64 + x) * 4;
            let p = work(n, x, true);
            for c in 0..3 {
                assert!(
                    (f.d[k + c] - p[c] * p[3]).abs() < 2e-6,
                    "record {i} plate {n} channel {c}: {} != {}",
                    f.d[k + c],
                    p[c] * p[3]
                );
            }
            assert!((f.d[k + 3] - p[3]).abs() < 2e-6);
        }
    }
    let asset = m["returned_frames"][2]["asset_id"].clone();
    let actual = op(
        &mut loaded,
        "read_pixels",
        json!({"time":1.2,"source":{"asset_id":asset},"points":[[0,0]]}),
    );
    assert_eq!(actual["data"], json!(work(1001, 0, true)));
    let file = moved.join("media/frame-001001.kimopx");
    let mut bytes = fs::read(&file).unwrap();
    bytes[16..20].copy_from_slice(&1.0f32.to_le_bytes());
    fs::write(&file, &bytes).unwrap();
    assert!(dispatch(
        &mut loaded,
        "read_pixels",
        &json!({"time":1.2,"source":{"asset_id":asset},"points":[[0,0]]})
    )
    .unwrap_err()
    .contains("content identity mismatch"));
    assert!(!fs::read_dir(&t.0).unwrap().flatten().any(|e| e
        .file_name()
        .to_string_lossy()
        .starts_with(".kimo-conform-")));
}
