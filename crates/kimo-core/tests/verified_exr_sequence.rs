//! Reopen actual native original EXR frame assets, verify raw straight F32
//! and associated rendered radiance against separately authored pixel values.
#[path = "support/owned_media_temp.rs"]
mod owned_media_temp;
use exr::prelude::*;
use kimo_core::{
    commands::{dispatch, Session},
    render,
};
use serde_json::{json, Value};
use std::{
    fs,
    path::{Path, PathBuf},
};
const FPS: f64 = 24000. / 1001.;
const W: usize = 32;
const H: usize = 24;
struct Temp(PathBuf);
impl Temp {
    fn new() -> Self {
        Self(owned_media_temp::reserve("kimo-verified-exr-sequence"))
    }
    fn p(&self, s: &str) -> PathBuf {
        self.0.join(s)
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
fn op(s: &mut Session, n: &str, a: Value) -> Value {
    dispatch(s, n, &a).unwrap_or_else(|e| panic!("{n}: {e}"))
}
fn setup() -> (Session, String) {
    let mut s = Session::new();
    op(
        &mut s,
        "new_project",
        json!({"fps":FPS,"width":W,"height":H,"render_quality":"current"}),
    );
    op(
        &mut s,
        "set_color_pipeline",
        json!({"settings":{"enabled":true,"working_gamut":3,"input_gamut":0,"input_transfer":1}}),
    );
    let t = op(&mut s, "add_track", json!({}))["track_id"]
        .as_str()
        .unwrap()
        .to_string();
    (s, t)
}
fn native(n: i64, x: usize, y: usize, rgba: bool) -> [f32; 4] {
    [
        1. + ((n % 17) as f32) * 0.125 + (x % 4) as f32 * 0.25,
        -0.25 + (y % 5) as f32 * 0.125,
        0.375,
        if rgba {
            ((x + y) % 4) as f32 * 0.25 + 0.25
        } else {
            1.
        },
    ]
}
fn write(path: &Path, n: i64, rgba: bool, gamut: usize, tag: &str, mark: i64) {
    write_tagged(path, n, rgba, gamut, tag, mark, |_| {});
}
fn write_tagged(
    path: &Path,
    n: i64,
    rgba: bool,
    gamut: usize,
    tag: &str,
    mark: i64,
    edit: impl FnOnce(&mut LayerAttributes),
) {
    let (p, w) = kimo_core::color::managed::chroma(gamut);
    let xy = |p: [f64; 2]| Vec2(p[0] as f32, p[1] as f32);
    let mut attr = LayerAttributes::named("sdk-style-review");
    attr.white_luminance = Some(100.);
    attr.adopted_neutral = Some(xy(w));
    attr.frames_per_second = Some((24000, 1001));
    if !tag.is_empty() {
        attr.other.insert(
            Text::from("kimoAlphaMode"),
            AttributeValue::Text(Text::from(tag)),
        );
    }
    attr.other.insert(
        Text::from("kimoPlateFrame"),
        AttributeValue::I32(mark as i32),
    );
    edit(&mut attr);
    let chrom = exr::meta::attribute::Chromaticities {
        red: xy(p[0]),
        green: xy(p[1]),
        blue: xy(p[2]),
        white: xy(w),
    };
    if rgba {
        let l = Layer::new(
            (W, H),
            attr,
            Encoding::SMALL_FAST_LOSSLESS,
            SpecificChannels::rgba(|p: Vec2<usize>| {
                let [r, g, b, a] = native(n, p.x(), p.y(), true);
                (r, g, b, a)
            }),
        );
        let mut im = Image::from_layer(l);
        im.attributes.chromaticities = Some(chrom);
        im.write().non_parallel().to_file(path).unwrap();
    } else {
        let l = Layer::new(
            (W, H),
            attr,
            Encoding::SMALL_FAST_LOSSLESS,
            SpecificChannels::rgb(|p: Vec2<usize>| {
                let [r, g, b, _] = native(n, p.x(), p.y(), false);
                (f16::from_f32(r), f16::from_f32(g), f16::from_f32(b))
            }),
        );
        let mut im = Image::from_layer(l);
        im.attributes.chromaticities = Some(chrom);
        im.write().non_parallel().to_file(path).unwrap();
    }
}
fn hash(data: &[u8]) -> String {
    kimo_core::deps::sha256_hex(data)
}
fn frame_name(n: i64) -> String {
    format!("frame_{n:08}.exr")
}
fn row(root: &Path, n: i64) -> Value {
    let file = frame_name(n);
    let bytes = fs::read(root.join(&file)).unwrap();
    json!({"frame":n,"file":file,"bytes":bytes.len(),"sha256":hash(&bytes)})
}
fn manifest(root: &Path, rgba: bool) -> Value {
    let mut rows = vec![];
    for n in 101..104 {
        let file = root.join(frame_name(n));
        write(&file, n, rgba, 3, if rgba { "straight" } else { "" }, n);
        rows.push(row(root, n));
    }
    json!({"schema":"kimo.verified-exr-sequence.1","width":W,"height":H,"first_frame":101,"rate":{"num":24000,"den":1001},
        "transfer":"scene_linear","gamut":3,"reference_white_nits":100.,"alpha":if rgba{"straight"}else{"opaque"},
        "storage":if rgba{"float32"}else{"half"},"frames":rows})
}
fn args(root: &Path, t: &str, m: &Value) -> Value {
    let bytes = serde_json::to_vec(m).unwrap();
    fs::write(root.join("manifest.json"), &bytes).unwrap();
    json!({"directory":root,"track_id":t,"record_start_frame":7,"manifest_sha256":hash(&bytes)})
}
fn oracle(n: i64, rgba: bool) -> Vec<f32> {
    (0..H)
        .flat_map(|y| (0..W).flat_map(move |x| native(n, x, y, rgba)))
        .collect()
}
fn verify_frames(s: &mut Session, t: &str, receipt: &Value, rgba: bool) {
    for (i, r) in receipt["frames"].as_array().unwrap().iter().enumerate() {
        let c = r["clip_id"].as_str().unwrap();
        let tf = (7 + i) as f64 / FPS;
        assert_eq!(s.project.find_clip(c).unwrap().start, tf);
        let aid = r["asset_id"].as_str().unwrap();
        assert_eq!(
            s.project.editorial.pinned_media[aid].sha256,
            r["original_sha256"].as_str().unwrap()
        );
        let want = oracle(101 + i as i64, rgba);
        let bytes: Vec<u8> = want.iter().flat_map(|p| p.to_le_bytes()).collect();
        assert_eq!(r["decoded_straight_rgba_f32le_sha256"], hash(&bytes));
        render::prepare_at(&s.project, &mut s.cache, Some(tf)).unwrap();
        let raw = s.cache.frames_of(c).unwrap().get_float(0).unwrap();
        assert_eq!(raw, want.as_slice());
        let got = render::render_frame_opts(&s.project, tf, &s.cache, true).unwrap();
        for (actual, v) in got.d.chunks_exact(4).zip(want.chunks_exact(4)) {
            assert_eq!(actual, &[v[0] * v[3], v[1] * v[3], v[2] * v[3], v[3]]);
        }
    }
    assert_eq!(
        s.project
            .tracks
            .iter()
            .find(|tr| tr.id == t)
            .unwrap()
            .clips
            .len(),
        3
    );
}
#[test]
fn both_uniform_float_rgba_and_half_rgb_native_reopen_and_package() {
    for rgba in [true, false] {
        let temp = Temp::new();
        let folder = temp.p("plates");
        fs::create_dir(&folder).unwrap();
        let m = manifest(&folder, rgba);
        let (mut s, t) = setup();
        let arg = args(&folder, &t, &m);
        let before = s.project.next_id;
        let undo = s.undo.len();
        let mut dry = arg.clone();
        dry["dry_run"] = json!(true);
        let plan = op(&mut s, "ingest_verified_exr_sequence", dry);
        assert_eq!(s.undo.len(), undo);
        assert_eq!(s.project.next_id, before);
        assert!(s.project.assets.is_empty());
        let made = op(&mut s, "ingest_verified_exr_sequence", arg);
        assert_eq!(plan["frames"], made["frames"]);
        assert_eq!(s.undo.len(), undo + 1);
        verify_frames(&mut s, &t, &made, rgba);
        let save = temp.p("ordinary.kimo");
        op(&mut s, "save_project", json!({"path":save}));
        let mut r = Session::new();
        op(&mut r, "load_project", json!({"path":save}));
        verify_frames(&mut r, &t, &made, rgba);
        let package = temp.p("portable");
        let out = op(
            &mut r,
            "collect_verified_original_media",
            json!({"dest_dir":package}),
        );
        let moved = temp.p("moved");
        fs::rename(&package, &moved).unwrap();
        // Prove original paths are not being used after project package rebase.
        let offline = temp.p("original-verified-offline");
        fs::rename(&folder, &offline).unwrap();
        let mut portable = Session::new();
        op(
            &mut portable,
            "open_verified_project_package",
            json!({"directory":moved,"manifest_sha256":out["manifest_sha256"]}),
        );
        verify_frames(&mut portable, &t, &made, rgba);
        for row in m["frames"].as_array().unwrap() {
            let bytes = fs::read(offline.join(row["file"].as_str().unwrap())).unwrap();
            assert_eq!(row["sha256"], hash(&bytes));
        }
    }
}
#[test]
fn malicious_or_incomplete_sequence_refuses_transactionally() {
    let temp = Temp::new();
    let mut m = manifest(&temp.0, true);
    let (mut s, t) = setup();
    let baseline = serde_json::to_value(&s.project).unwrap();
    let id = s.project.next_id;
    let original = fs::read(temp.p(&frame_name(102))).unwrap();
    let same_state = |s: &Session| {
        assert_eq!(serde_json::to_value(&s.project).unwrap(), baseline);
        assert_eq!(s.project.next_id, id);
    };
    for (ptr, v, needle) in [
        ("/frames/1/frame", json!(103), "contiguous"),
        ("/rate/den", json!(1000), "frame rate"),
        ("/frames/1/sha256", json!("0".repeat(64)), "identity"),
        ("/storage", json!("half"), "storage"),
        ("/alpha", json!("associated"), "alpha"),
        ("/width", json!(33), "canvas"),
    ] {
        let mut bad = m.clone();
        *bad.pointer_mut(ptr).unwrap() = v;
        let a = args(&temp.0, &t, &bad);
        let e = dispatch(&mut s, "ingest_verified_exr_sequence", &a).unwrap_err();
        assert!(e.contains(needle), "{needle}: {e}");
        same_state(&s);
    }
    for (tag, gamut, n, reason) in [
        ("straight", 0, 102, "chromaticities"),
        ("associated", 3, 102, "alpha"),
        ("straight", 3, 999, "marker"),
    ] {
        write(&temp.p(&frame_name(102)), 102, true, gamut, tag, n);
        m["frames"][1] = row(&temp.0, 102);
        let a = args(&temp.0, &t, &m);
        let e = dispatch(&mut s, "ingest_verified_exr_sequence", &a).unwrap_err();
        assert!(e.contains(reason), "{reason}: {e}");
        same_state(&s);
    }
    fs::write(temp.p(&frame_name(102)), [4u8; 64]).unwrap();
    m["frames"][1] = row(&temp.0, 102);
    let a = args(&temp.0, &t, &m);
    assert!(dispatch(&mut s, "ingest_verified_exr_sequence", &a).is_err());
    same_state(&s);
    fs::write(temp.p(&frame_name(102)), original).unwrap();
    m["frames"][1] = row(&temp.0, 102);
    let a = args(&temp.0, &t, &m);
    fs::rename(temp.p(&frame_name(102)), temp.p("missing.exr")).unwrap();
    assert!(dispatch(&mut s, "ingest_verified_exr_sequence", &a).is_err());
    same_state(&s);
    fs::rename(temp.p("missing.exr"), temp.p(&frame_name(102))).unwrap();
    let mut wrong = a.clone();
    wrong["manifest_sha256"] = json!("0".repeat(64));
    assert!(dispatch(&mut s, "ingest_verified_exr_sequence", &wrong)
        .unwrap_err()
        .contains("manifest digest"));
    same_state(&s);
    op(&mut s, "set_track", json!({"track_id":t,"locked":true}));
    assert!(dispatch(&mut s, "ingest_verified_exr_sequence", &a)
        .unwrap_err()
        .contains("unlocked"));
    op(&mut s, "set_track", json!({"track_id":t,"locked":false}));
    op(
        &mut s,
        "add_clip",
        json!({"track_id":t,"source_type":"solid","start":0.,"duration":1.}),
    );
    let occupied = serde_json::to_value(&s.project).unwrap();
    assert!(dispatch(&mut s, "ingest_verified_exr_sequence", &a)
        .unwrap_err()
        .contains("empty"));
    assert_eq!(serde_json::to_value(&s.project).unwrap(), occupied);
}
#[test]
fn warm_preview_cannot_reuse_a_same_size_same_mtime_mutated_original() {
    let temp = Temp::new();
    let (mut s, t) = setup();
    let m = manifest(&temp.0, true);
    let a = args(&temp.0, &t, &m);
    let _ = op(&mut s, "ingest_verified_exr_sequence", a);
    let time = 7. / FPS;
    render::prepare_at(&s.project, &mut s.cache, Some(time)).unwrap();
    let p = temp.p(&frame_name(101));
    let old = fs::metadata(&p).unwrap().modified().unwrap();
    let mut bytes = fs::read(&p).unwrap();
    let last = bytes.len() - 1;
    bytes[last] ^= 1;
    fs::write(&p, &bytes).unwrap();
    let f = fs::OpenOptions::new().write(true).open(&p).unwrap();
    f.set_times(fs::FileTimes::new().set_modified(old)).unwrap();
    drop(f);
    assert_eq!(fs::metadata(&p).unwrap().modified().unwrap(), old);
    let e = render::prepare_at(&s.project, &mut s.cache, Some(time)).unwrap_err();
    assert!(e.contains("identity mismatch"), "{e}");
}

#[test]
fn native_scene_linear_sequence_export_manifest_is_directly_reusable() {
    let temp = Temp::new();
    let input = temp.p("facility");
    fs::create_dir(&input).unwrap();
    let m = manifest(&input, true);
    let (mut s, t) = setup();
    op(&mut s, "ingest_verified_exr_sequence", args(&input, &t, &m));
    let out = temp.p("native-frames");
    let delivered = op(
        &mut s,
        "export_scene_linear_exr_sequence",
        json!({"dest_dir":out,"start_frame":7,"frame_count":3,"alpha_mode":"straight"}),
    );
    let (mut r, rt) = setup();
    let made = op(
        &mut r,
        "ingest_verified_exr_sequence",
        json!({"directory":out,"track_id":rt,"record_start_frame":7,"manifest_sha256":delivered["manifest_sha256"]}),
    );
    assert_eq!(made["manifest"]["first_frame"], 7);
    assert_eq!(
        made["verified_manifest_sha256"],
        delivered["manifest_sha256"]
    );
    assert_eq!(
        hash(made["original_manifest_utf8"].as_str().unwrap().as_bytes()),
        delivered["manifest_sha256"]
    );
    verify_frames(&mut r, &rt, &made, true);
}

#[test]
fn semantic_projection_utility_and_film_metadata_refuse_even_with_correct_rgb_color() {
    type Edit = fn(&mut LayerAttributes);
    let temp = Temp::new();
    let mut m = manifest(&temp.0, true);
    let (mut s, t) = setup();
    let initial = serde_json::to_value(&s.project).unwrap();
    let id = s.project.next_id;
    let cases: [(Edit, &str); 10] = [
        (|a| a.near_clip_plane = Some(0.1), "registration"),
        (|a| a.far_clip_plane = Some(1000.), "registration"),
        (|a| a.horizontal_field_of_view = Some(60.), "registration"),
        (|a| a.vertical_field_of_view = Some(40.), "registration"),
        (|a| a.deep_image_state = Some((1, 1)), "registration"),
        (
            |a| a.layer_name = Some(Text::from("display-linear-master")),
            "non-beauty",
        ),
        (
            |a| a.layer_name = Some(Text::from("data-aov")),
            "non-beauty",
        ),
        (
            |a| a.layer_name = Some(Text::from("shadow-transfer")),
            "non-beauty",
        ),
        (|a| a.layer_name = Some(Text::from("STMap")), "non-beauty"),
        (
            |a| a.layer_name = Some(Text::from("environment-radiance")),
            "non-beauty",
        ),
    ];
    for (edit, needle) in cases {
        write_tagged(
            &temp.p(&frame_name(102)),
            102,
            true,
            3,
            "straight",
            102,
            edit,
        );
        m["frames"][1] = row(&temp.0, 102);
        let arg = args(&temp.0, &t, &m);
        let e = dispatch(&mut s, "ingest_verified_exr_sequence", &arg).unwrap_err();
        assert!(e.contains(needle), "{needle}: {e}");
        assert_eq!(serde_json::to_value(&s.project).unwrap(), initial);
        assert_eq!(s.project.next_id, id);
    }
    // The vendored Rust EXR writer emits only six of the seven
    // standard keyCode integers. Its reader rejects that malformed
    // header before this policy can run. Use an independently authored
    // valid SDK 3.5.5 EXR with the full standard keyCode structure.
    let sdk = include_bytes!("fixtures/exr/sdk-keycode-picture.exr");
    let hdr = MetaData::read_from_unbuffered(std::io::Cursor::new(sdk), true).unwrap();
    let code = hdr.headers[0].own_attributes.film_key_code.unwrap();
    assert_eq!(
        (
            code.film_manufacturer_code,
            code.film_type,
            code.film_roll_prefix,
            code.count,
            code.perforation_offset,
            code.perforations_per_frame,
            code.perforations_per_count
        ),
        (1, 2, 3, 4, 0, 4, 64)
    );
    fs::write(temp.p(&frame_name(102)), sdk).unwrap();
    m["frames"][1] = row(&temp.0, 102);
    let arg = args(&temp.0, &t, &m);
    let e = dispatch(&mut s, "ingest_verified_exr_sequence", &arg).unwrap_err();
    assert!(
        e.contains("registration"),
        "valid SDK keyCode must reach explicit policy: {e}"
    );
    assert_eq!(serde_json::to_value(&s.project).unwrap(), initial);
    assert_eq!(s.project.next_id, id);
}

#[test]
fn native_reviewed_mesh_sequence_integrates_associated_tents_and_ingests_verified_outputs() {
    let t = Temp::new();
    let source = t.p("source");
    fs::create_dir(&source).unwrap();
    let m = manifest(&source, true);
    let bytes = serde_json::to_vec(&m).unwrap();
    fs::write(source.join("manifest.json"), &bytes).unwrap();
    let dest = t.p("warped");
    let vertices = vec![
        [0., 0.],
        [W as f64 / 2., 0.],
        [W as f64, 0.],
        [0., H as f64 / 2.],
        [W as f64 / 2., H as f64 / 2.],
        [W as f64, H as f64 / 2.],
        [0., H as f64],
        [W as f64 / 2., H as f64],
        [W as f64, H as f64],
    ];
    let frames = (101..104)
        .map(|i| json!({"source_frame":i,"vertices":vertices}))
        .collect::<Vec<_>>();
    let req = json!({"directory":source,"manifest_sha256":hash(&bytes),"dest_dir":dest,"output_width":W,"output_height":H,
        "columns":3,"rows":3,"rate_num":24000,"rate_den":1001,"frames":frames});
    let (mut s, track) = setup();
    let before = serde_json::to_vec(&s.project).unwrap();
    let history = s.undo.len();
    let mut bad = req.clone();
    bad["dest_dir"] = json!(t.p("fold-no-output"));
    bad["frames"][2]["vertices"][4] = json!([-1., -1.]);
    assert!(dispatch(&mut s, "warp_verified_mesh_sequence", &bad)
        .unwrap_err()
        .contains("folds"));
    assert!(!t.p("fold-no-output").exists());
    assert_eq!(before, serde_json::to_vec(&s.project).unwrap());
    let reply = op(&mut s, "warp_verified_mesh_sequence", req);
    assert_eq!(reply["published"], true);
    assert_eq!(before, serde_json::to_vec(&s.project).unwrap());
    assert_eq!(history, s.undo.len());
    let d = fs::read(dest.join("manifest.json")).unwrap();
    let output: Value = serde_json::from_slice(&d).unwrap();
    assert_eq!(output["alpha"], "associated");
    assert_eq!(output["first_frame"], 101);
    assert_eq!(reply["receipt"]["manifest_sha256"], hash(&d));
    for row in reply["frame_metrics"].as_array().unwrap() {
        assert_eq!(row["full_geometry_pixels"], W * H);
        assert!(row["max_independent_boundary_area_error"].as_f64().unwrap() < 1e-12);
    }
    let ingest = op(
        &mut s,
        "ingest_verified_exr_sequence",
        json!({"directory":dest,"manifest_sha256":hash(&d),"track_id":track,"record_start_frame":0}),
    );
    assert_eq!(ingest["frames"].as_array().unwrap().len(), 3);
    // Independent analytic separable tent moments. Identity geometry at
    // the native output raster still integrates sample-center reconstruction
    // over the pixel square; it is not a nearest-pixel sample.
    for i in 0..3 {
        let time = i as f64 / FPS;
        render::prepare_at(&s.project, &mut s.cache, Some(time)).unwrap();
        let got = render::render_frame_opts(&s.project, time, &s.cache, true).unwrap();
        for y in 0..H {
            for x in 0..W {
                let mut expected = [0.; 4];
                for (dy, wy) in [(-1i32, 0.125), (0, 0.75), (1, 0.125)] {
                    for (dx, wx) in [(-1i32, 0.125), (0, 0.75), (1, 0.125)] {
                        let xx = (x as i32 + dx).clamp(0, W as i32 - 1) as usize;
                        let yy = (y as i32 + dy).clamp(0, H as i32 - 1) as usize;
                        let v = native(101 + i as i64, xx, yy, true);
                        let a = wx * wy * f64::from(v[3]);
                        expected[3] += a;
                        for k in 0..3 {
                            expected[k] += a * f64::from(v[k]);
                        }
                    }
                }
                let aa = expected[3] as f32;
                for k in 0..3 {
                    // Verified EXR decoding unassociates the published FLOAT32
                    // then ordinary timeline compositing associates it again.
                    let p = (expected[k] as f32 / aa) * aa;
                    assert!((got.d[4 * (y * W + x) + k] - p).abs() <= 2e-7);
                }
                assert_eq!(got.d[4 * (y * W + x) + 3], aa);
            }
        }
    }
}
