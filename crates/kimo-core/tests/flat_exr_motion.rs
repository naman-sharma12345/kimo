//! Independent external EXR motion vector and exact registered host consumer.
use exr::prelude::*;
use kimo_core::{
    commands::{dispatch, Session},
    effects::Frame,
    render,
};
use serde_json::{json, Value};
use std::{
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};
struct Temp(PathBuf);
impl Temp {
    fn new() -> Self {
        static N: AtomicU64 = AtomicU64::new(0);
        let p = std::env::temp_dir().join(format!(
            "kimo-flat-motion-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir(&p).unwrap();
        Self(p)
    }
    fn file(&self, n: &str) -> PathBuf {
        self.0.join(n)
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
fn pixel(f: &Frame, x: usize, y: usize) -> [f32; 4] {
    let i = (y * f.w + x) * 4;
    f.d[i..i + 4].try_into().unwrap()
}
fn near(g: [f32; 4], w: [f32; 4]) {
    for (a, b) in g.into_iter().zip(w) {
        assert!((a - b).abs() < 3e-5, "{g:?} != {w:?}")
    }
}
fn frame(s: &mut Session) -> std::result::Result<Frame, String> {
    render::prepare_at(&s.project, &mut s.cache, Some(0.5))?;
    render::render_frame_opts(&s.project, 0.5, &s.cache, true)
}
fn beauty(path: &Path, associated: bool, origin: Vec2<i32>) {
    let layer = Layer::new(
        (64, 36),
        LayerAttributes::named("beauty").with_position(origin),
        Encoding::SMALL_FAST_LOSSLESS,
        SpecificChannels::rgba(|p: Vec2<usize>| {
            let x = p.x();
            let (r, g, b, a) = if x < 16 {
                (4f32, 0f32, 0f32, 0.5f32)
            } else if x < 32 {
                (0., 0., 4., 0.5)
            } else if x < 48 {
                (0., 2., 0., 1.)
            } else {
                (0., 0., 0., 0.)
            };
            let k = if associated { a } else { 1. };
            (r * k, g * k, b * k, a)
        }),
    );
    Image::from_layer(layer)
        .write()
        .non_parallel()
        .to_file(path)
        .unwrap();
}
fn setup(b: &Path) -> (Session, Value) {
    let mut s = Session::new();
    call(
        &mut s,
        "project_set",
        json!({"width":64,"height":36,"fps":24,"render_quality":"current"}),
    );
    call(
        &mut s,
        "set_color_pipeline",
        json!({"settings":{"enabled":true,"input_gamut":0,"input_transfer":0,"working_gamut":0}}),
    );
    let asset = call(&mut s, "import_media", json!({"path":b}))["asset_id"].clone();
    let t = call(&mut s, "add_track", json!({}))["track_id"].clone();
    let c = call(
        &mut s,
        "add_clip",
        json!({"track_id":t,"asset_id":asset,"source_type":"media","start":0,"duration":1}),
    )["clip_id"]
        .clone();
    (s, c)
}
fn vectors(path: &Path, origin: Vec2<i32>, problem: &str, crop: bool) {
    let layer = Layer::new(
        if crop { (48, 36) } else { (64, 36) },
        LayerAttributes::named("motion").with_position(origin),
        Encoding::SMALL_FAST_LOSSLESS,
        SpecificChannels::build()
            .with_channel("velocity.U")
            .with_channel("velocity.V")
            .with_channel("match")
            .with_channel("coverage")
            .with_pixel_fn(|p: Vec2<usize>| {
                let x = p.x();
                let y = p.y();
                // Independent contract: normalized-canvas Y-up and
                // target-to-current raw vector. Canonical current→target
                // right/down movement = +8 px, -4.5 px.
                let (mut dx, mut dy, mut valid, mut cov) = if x < 16 {
                    (
                        -0.125f32,
                        -0.125f32,
                        if y >= 5 { 1f32 } else { 0f32 },
                        0.5f32,
                    )
                } else if x < 32 {
                    (0., 0., 1., 0.5)
                } else if x < 48 {
                    (1e20, -1e20, 0., 1.)
                } else {
                    (0., 0., 0., 0.)
                };
                if problem == "pixels" && x < 16 {
                    dx = 8.;
                    dy = -4.5;
                }
                if problem == "flag" && x == 10 && y == 18 {
                    valid = 0.5;
                }
                if problem == "coverage" && x == 10 && y == 18 {
                    cov = 0.4;
                }
                if problem == "outside" && x == 10 && y == 18 {
                    dx = -2.;
                }
                if problem == "background" && x == 52 && y == 18 {
                    valid = 1.;
                }
                if problem == "tiny" && x == 52 && y == 18 {
                    cov = 1e-8;
                }
                (dx, dy, valid, cov)
            }),
    );
    let mut image = Image::from_layer(layer);
    image.attributes.display_window = IntegerBounds::new(origin, Vec2(64, 36));
    image.write().non_parallel().to_file(path).unwrap();
}
fn motion_args(c: &Value, p: &Path, associated: bool) -> Value {
    json!({"clip_id":c,"path":p,"part_index":0,"xy_channels":["velocity.U","velocity.V"],
        "validity_channel":"match","coverage_channel":"coverage","units":"normalized_canvas","direction":"target_to_current",
        "y_axis":"up","signed_interval_seconds":-1.0/24.0,"beauty_alpha":if associated{"associated"}else{"straight"}})
}
fn extract(c: &Value, offset: f64, display: usize) -> Value {
    json!({"clip_id":c,"kind":"motion_vector_extract","params":{"frame_offset":offset,"display":display,"display_scale":16.}})
}
fn speed(c: &Value, invert: bool) -> Value {
    json!({"clip_id":c,"kind":"motion_speed_matte","params":{"frame_offset":-1,"speed":200.,"feather":0.,"invert":if invert{1}else{0}}})
}
#[test]
fn raw_signed_vectors_keep_direction_and_distinguish_static_invalid_background() {
    let d = Temp::new();
    let b = d.file("beauty.exr");
    let a = d.file("vectors.exr");
    beauty(&b, false, Vec2(-5, 9));
    vectors(&a, Vec2(-5, 9), "", true);
    let (mut s, c) = setup(&b);
    let r = call(&mut s, "attach_flat_exr_motion", motion_args(&c, &a, false));
    assert_eq!(r["required_frame_offset"], json!(-1.0));
    assert_eq!(
        r["validity_provenance"],
        "external_declared_current_sample_correspondence"
    );
    let e = call(&mut s, "add_effect", extract(&c, -1., 0))["effect_id"].clone();
    let f = frame(&mut s).unwrap();
    near(pixel(&f, 8, 18), [8., -4.5, 1., 1.]);
    near(pixel(&f, 24, 18), [0., 0., 1., 1.]);
    near(pixel(&f, 40, 18), [0., 0., 0., 1.]);
    near(pixel(&f, 52, 18), [0.; 4]);
    near(pixel(&f, 8, 1), [0., 0., 0., 1.]);
    call(&mut s, "remove_effect", json!({"clip_id":c,"effect_id":e}));
    call(&mut s, "add_effect", extract(&c, -1., 1));
    let f = frame(&mut s).unwrap();
    near(pixel(&f, 8, 18), [0.75, 0.359375, 1., 1.]);
    near(pixel(&f, 24, 18), [0.5, 0.5, 1., 1.]);
}
#[test]
fn speed_matte_uses_pinned_seconds_and_never_double_multiplies_partial_alpha() {
    let d = Temp::new();
    let b = d.file("beauty.exr");
    let a = d.file("vectors.exr");
    beauty(&b, true, Vec2(0, 0));
    vectors(&a, Vec2(0, 0), "", false);
    let (mut s, c) = setup(&b);
    call(&mut s, "attach_flat_exr_motion", motion_args(&c, &a, true));
    let fx = call(&mut s, "add_effect", speed(&c, false))["effect_id"].clone();
    let f = frame(&mut s).unwrap();
    assert!((8f64.hypot(4.5) * 24.) > 200.);
    near(pixel(&f, 8, 18), [2., 0., 0., 0.5]);
    near(pixel(&f, 24, 18), [0.; 4]);
    near(pixel(&f, 40, 18), [0.; 4]);
    call(&mut s, "remove_effect", json!({"clip_id":c,"effect_id":fx}));
    call(&mut s, "add_effect", speed(&c, true));
    let f = frame(&mut s).unwrap();
    near(pixel(&f, 8, 18), [0.; 4]);
    near(pixel(&f, 24, 18), [0., 0., 2., 0.5]);
    near(pixel(&f, 40, 18), [0.; 4]); // invalid never enters inverse selection
}
#[test]
fn malformed_registration_validity_coverage_and_interval_are_refused() {
    let d = Temp::new();
    let b = d.file("beauty.exr");
    beauty(&b, false, Vec2(0, 0));
    let (mut s, c) = setup(&b);
    let before = serde_json::to_vec(&s.project).unwrap();
    for (i, origin, problem, want) in [
        (0, Vec2(0, 0), "flag", "binary"),
        (1, Vec2(0, 0), "coverage", "coverage differs"),
        (2, Vec2(0, 0), "outside", "outside target display"),
        (3, Vec2(0, 0), "background", "validity without current"),
        (4, Vec2(1, 0), "", "display windows"),
        (5, Vec2(0, 0), "tiny", "coverage differs"),
    ] {
        let a = d.file(&format!("bad-{i}.exr"));
        vectors(&a, origin, problem, false);
        let err = dispatch(
            &mut s,
            "attach_flat_exr_motion",
            &motion_args(&c, &a, false),
        )
        .unwrap_err();
        assert!(err.contains(want), "{problem}: expected {want}, got {err}");
        assert_eq!(serde_json::to_vec(&s.project).unwrap(), before);
    }
    let a = d.file("vectors.exr");
    vectors(&a, Vec2(0, 0), "", false);
    for (field, value, want) in [
        ("units", json!("unknown"), "units"),
        ("direction", json!("guessed"), "direction"),
        (
            "xy_channels",
            json!(["velocity.U", "velocity.U"]),
            "distinct",
        ),
        ("signed_interval_seconds", json!(0), "interval"),
        ("signed_interval_seconds", json!(1), "±8"),
    ] {
        let mut args = motion_args(&c, &a, false);
        args[field] = value;
        let err = dispatch(&mut s, "attach_flat_exr_motion", &args).unwrap_err();
        assert!(err.contains(want), "{field}: {err}");
        assert_eq!(serde_json::to_vec(&s.project).unwrap(), before);
    }
}
#[test]
fn wrong_dynamic_offset_and_geometry_prefix_fail_closed() {
    let d = Temp::new();
    let b = d.file("beauty.exr");
    let a = d.file("vectors.exr");
    beauty(&b, false, Vec2(0, 0));
    vectors(&a, Vec2(0, 0), "", false);
    let (mut s, c) = setup(&b);
    call(&mut s, "attach_flat_exr_motion", motion_args(&c, &a, false));
    for off in [1., -2., 0., -0.75] {
        let err = dispatch(&mut s, "add_effect", &extract(&c, off, 0)).unwrap_err();
        assert!(err.contains("pinned signed_interval_seconds"), "{err}");
    }
    let fx = call(&mut s, "add_effect", extract(&c, -1., 0))["effect_id"].clone();
    let err = dispatch(&mut s, "project_set", &json!({"fps":30})).unwrap_err();
    assert!(err.contains("pinned signed_interval_seconds"), "{err}");
    let err = dispatch(
        &mut s,
        "set_effect_param",
        &json!({"clip_id":c,"effect_id":fx,"param":"frame_offset","value":-2}),
    )
    .unwrap_err();
    assert!(err.contains("pinned signed_interval_seconds"), "{err}");
    let err = dispatch(
        &mut s,
        "set_keyframe",
        &json!({"clip_id":c,"effect_id":fx,"property":"frame_offset","time":0.25,"value":-1}),
    )
    .unwrap_err();
    assert!(err.contains("static") || err.contains("keyframe"), "{err}");
    call(&mut s, "remove_effect", json!({"clip_id":c,"effect_id":fx}));
    let blur = call(
        &mut s,
        "add_effect",
        json!({"clip_id":c,"kind":"blur","params":{"radius":1}}),
    )["effect_id"]
        .clone();
    assert!(dispatch(&mut s, "add_effect", &extract(&c, -1., 0))
        .unwrap_err()
        .contains("before geometry"));
    call(
        &mut s,
        "remove_effect",
        json!({"clip_id":c,"effect_id":blur}),
    );
    call(&mut s, "add_effect", extract(&c, -1., 0));
    assert!(frame(&mut s).is_ok());
    vectors(&a, Vec2(0, 0), "", true);
    let err = frame(&mut s).err().expect("changed original refused");
    assert!(err.contains("original bytes changed"), "{err}");
}
#[test]
fn paired_motion_dependency_and_schema12_roundtrip() {
    let d = Temp::new();
    let b = d.file("beauty.exr");
    let a = d.file("vectors.exr");
    beauty(&b, false, Vec2(0, 0));
    vectors(&a, Vec2(0, 0), "", false);
    let (mut s, c) = setup(&b);
    call(&mut s, "attach_flat_exr_motion", motion_args(&c, &a, false));
    call(&mut s, "add_effect", extract(&c, -1., 0));
    let expected = frame(&mut s).unwrap();
    assert!(s
        .project
        .external_refs()
        .iter()
        .any(|r| r.field.ends_with(".strings.aux_path") && Path::new(&r.path) == a));
    let p = d.file("motion.kimo");
    call(&mut s, "save_project", json!({"path":p}));
    let mut v: Value = serde_json::from_slice(&std::fs::read(&p).unwrap()).unwrap();
    assert_eq!(v["kimo"]["schema_version"], 12);
    let mut t = Session::new();
    call(&mut t, "load_project", json!({"path":p}));
    assert_eq!(frame(&mut t).unwrap().d, expected.d);
    v["kimo"]["schema_version"] = json!(11);
    std::fs::write(&p, serde_json::to_vec(&v).unwrap()).unwrap();
    assert!(dispatch(&mut t, "load_project", &json!({"path":p}))
        .unwrap_err()
        .contains("schema_version 12"));
}

#[test]
fn native_pixel_right_down_forward_target_profile_matches_normalized_reverse_oracle() {
    let d = Temp::new();
    let b = d.file("beauty.exr");
    let a = d.file("vectors-pixels.exr");
    beauty(&b, false, Vec2(0, 0));
    vectors(&a, Vec2(0, 0), "pixels", false);
    let (mut s, c) = setup(&b);
    let mut args = motion_args(&c, &a, false);
    args["units"] = json!("pixels");
    args["direction"] = json!("current_to_target");
    args["y_axis"] = json!("down");
    args["signed_interval_seconds"] = json!(1.0 / 24.0);
    let r = call(&mut s, "attach_flat_exr_motion", args);
    assert_eq!(r["required_frame_offset"], json!(1.));
    call(&mut s, "add_effect", extract(&c, 1., 0));
    let f = frame(&mut s).unwrap();
    near(pixel(&f, 8, 18), [8., -4.5, 1., 1.]);
    near(pixel(&f, 24, 18), [0., 0., 1., 1.]);
}
