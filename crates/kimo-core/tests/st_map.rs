//! Registered raw map intake exercises the actual timeline-host effect,
//! checked EXR decode, linear alpha resampling, saved dependencies and schema.
use exr::{meta::attribute::Chromaticities, prelude::*};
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
            "kimo-st-map-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir(&p).unwrap();
        Self(p)
    }
    fn file(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
fn call(s: &mut Session, n: &str, v: Value) -> Value {
    dispatch(s, n, &v).unwrap_or_else(|e| panic!("{n}: {e}"))
}
fn pix(f: &Frame, x: usize, y: usize) -> [f32; 4] {
    let i = (y * f.w + x) * 4;
    f.d[i..i + 4].try_into().unwrap()
}
fn near(g: [f32; 4], w: [f32; 4]) {
    for (a, b) in g.into_iter().zip(w) {
        assert!((a - b).abs() < 3e-5, "{g:?} != {w:?}")
    }
}
fn frame(s: &Session) -> Frame {
    render::render_frame_opts(&s.project, 0.4, &render::Cache::new(), true).unwrap()
}
fn setup(shape: bool) -> (Session, Value) {
    let mut s = Session::new();
    call(
        &mut s,
        "project_set",
        json!({"width":64,"height":36,"fps":24,"render_quality":"current"}),
    );
    call(
        &mut s,
        "set_color_pipeline",
        json!({"settings":{"enabled":true,"working_gamut":0}}),
    );
    let tr = call(&mut s, "add_track", json!({}))["track_id"].clone();
    let c = if shape {
        call(
            &mut s,
            "add_shape",
            json!({"track_id":tr,"shape":"rect","start":0,"duration":1,"width":16,"height":16,"fill":[1,0,0]}),
        )
    } else {
        call(
            &mut s,
            "add_clip",
            json!({"track_id":tr,"source_type":"gradient","start":0,"duration":1,"color":[0.1,0.2,0.8],"color2":[0.9,0.3,0.1],"angle":90}),
        )
    };
    (s, c["clip_id"].clone())
}
fn write_map(
    path: &Path,
    display: IntegerBounds,
    data: IntegerBounds,
    shift: f64,
    dy: f64,
    valid: f32,
    colored: bool,
) {
    let size = data.size;
    let layer = Layer::new(
        size,
        LayerAttributes::named("Raw ST").with_position(data.position),
        Encoding::SMALL_FAST_LOSSLESS,
        SpecificChannels::rgba(|p: Vec2<usize>| {
            let x = p.x() as i64 + i64::from(data.position.x()) - i64::from(display.position.x());
            let y = p.y() as i64 + i64::from(data.position.y()) - i64::from(display.position.y());
            (
                ((x as f64 + 0.5 + shift) / display.size.width() as f64) as f32,
                (1. - (y as f64 + 0.5 + dy) / display.size.height() as f64) as f32,
                0f32,
                valid,
            )
        }),
    );
    let mut image = Image::from_layer(layer);
    image.attributes.display_window = display;
    if colored {
        image.attributes.chromaticities = Some(Chromaticities {
            red: Vec2(0.64, 0.33),
            green: Vec2(0.30, 0.60),
            blue: Vec2(0.15, 0.06),
            white: Vec2(0.3127, 0.329),
        });
    }
    image.write().non_parallel().to_file(path).unwrap();
}
fn bounds() -> IntegerBounds {
    IntegerBounds::new(Vec2(0, 0), Vec2(64, 36))
}
fn attach(s: &mut Session, c: &Value, p: &Path) -> Value {
    call(s, "attach_st_map", json!({"clip_id":c,"path":p}))["effect_id"].clone()
}
#[test]
fn actual_host_identity_and_integer_translation_copy_pixels_and_clear_edges() {
    let d = Temp::new();
    let p = d.file("identity.exr");
    write_map(&p, bounds(), bounds(), 0., 0., 1., false);
    let (mut s, c) = setup(false);
    // A real rendered two-dimensional grid makes wrong vertical direction,
    // source quantization, phase or axis swaps observable (not just edges
    // of a horizontally varying ramp).
    call(
        &mut s,
        "add_effect",
        json!({"clip_id":c,"kind":"checkerboard","params":{"size":7,"r":0.8,"g":0.2,"b":0.1,"opacity":0.6}}),
    );
    call(
        &mut s,
        "add_effect",
        json!({"clip_id":c,"kind":"grid","params":{"size":11,"width":1,"r":0.1,"g":0.8,"b":0.2,"opacity":0.7}}),
    );
    let expected = frame(&s);
    assert_ne!(pix(&expected, 7, 5), pix(&expected, 7, 8));
    let fx = attach(&mut s, &c, &p);
    assert_eq!(
        frame(&s).d,
        expected.d,
        "non-power-of-two vertical coordinate is exact"
    );
    call(&mut s, "remove_effect", json!({"clip_id":c,"effect_id":fx}));
    let q = d.file("translate.exr");
    write_map(&q, bounds(), bounds(), 1., -1., 1., false);
    attach(&mut s, &c, &q);
    let got = frame(&s);
    for y in 0..36 {
        for x in 0..64 {
            let want = if y == 0 || x == 63 {
                [0.; 4]
            } else {
                pix(&expected, x + 1, y - 1)
            };
            near(pix(&got, x, y), want);
        }
    }
}
#[test]
fn signed_registered_data_window_and_validity_are_not_color_or_uv_zero() {
    let d = Temp::new();
    let p = d.file("cropped.exr");
    let display = IntegerBounds::new(Vec2(-32, 10), Vec2(64, 36));
    let data = IntegerBounds::new(Vec2(-20, 15), Vec2(20, 12));
    write_map(&p, display, data, 0., 0., 0.25, false);
    let (mut s, c) = setup(false);
    let expected = frame(&s);
    call(
        &mut s,
        "attach_st_map",
        json!({"clip_id":c,"path":p,"validity_channel":"A"}),
    );
    let got = frame(&s);
    for y in 0..36 {
        for x in 0..64 {
            let want = if (12..32).contains(&x) && (5..17).contains(&y) {
                pix(&expected, x, y).map(|v| v * 0.25)
            } else {
                [0.; 4]
            };
            near(pix(&got, x, y), want);
        }
    }
}
#[test]
fn fractional_warp_keeps_straight_color_at_antialiased_silhouette() {
    let d = Temp::new();
    let p = d.file("fraction.exr");
    write_map(&p, bounds(), bounds(), 0.5, 0., 1., false);
    let (mut s, c) = setup(true);
    // The shape's binary interior edge is x=24.
    let expected = frame(&s);
    attach(&mut s, &c, &p);
    let got = frame(&s);
    for y in 0..36 {
        for x in 0..63 {
            let a = pix(&expected, x, y);
            let b = pix(&expected, x + 1, y);
            near(
                pix(&got, x, y),
                std::array::from_fn(|k| (a[k] + b[k]) * 0.5),
            );
        }
    }
    near(pix(&got, 23, 18), [0.5, 0., 0., 0.5]);
}
#[test]
fn map_cache_reloads_modified_source_and_rejects_missing_file() {
    let d = Temp::new();
    let p = d.file("changed.exr");
    write_map(&p, bounds(), bounds(), 0., 0., 1., false);
    let (mut s, c) = setup(false);
    let src = frame(&s);
    attach(&mut s, &c, &p);
    assert_eq!(frame(&s).d, src.d);
    std::thread::sleep(std::time::Duration::from_millis(20));
    // Different data-window bounds guarantee a different file stamp/size.
    write_map(
        &p,
        bounds(),
        IntegerBounds::new(Vec2(1, 0), Vec2(63, 36)),
        1.,
        0.,
        1.,
        false,
    );
    near(pix(&frame(&s), 0, 9), [0.; 4]);
    near(pix(&frame(&s), 2, 9), pix(&src, 3, 9));
    std::fs::remove_file(&p).unwrap();
    assert!(
        render::render_frame_opts(&s.project, 0.4, &render::Cache::new(), true)
            .err()
            .expect("missing map must fail render")
            .contains("STMap source")
    );
}
#[test]
fn invalid_color_metadata_mismatched_window_and_channels_fail_before_mutation() {
    let d = Temp::new();
    let p = d.file("color.exr");
    write_map(&p, bounds(), bounds(), 0., 0., 1., true);
    let (mut s, c) = setup(false);
    let orig = serde_json::to_vec(&s.project).unwrap();
    let error = dispatch(&mut s, "attach_st_map", &json!({"clip_id":c,"path":p})).unwrap_err();
    assert!(error.contains("no color"), "{error}");
    let q = d.file("dimensions.exr");
    let b = IntegerBounds::new(Vec2(0, 0), Vec2(63, 36));
    write_map(&q, b, b, 0., 0., 1., false);
    let error = dispatch(&mut s, "attach_st_map", &json!({"clip_id":c,"path":q})).unwrap_err();
    assert!(error.contains("must match source canvas"), "{error}");
    let r = d.file("raw.exr");
    write_map(&r, bounds(), bounds(), 0., 0., 1., false);
    assert!(dispatch(
        &mut s,
        "attach_st_map",
        &json!({"clip_id":c,"path":r,"s_channel":"Z"})
    )
    .unwrap_err()
    .contains("float32 channel"));
    assert_eq!(serde_json::to_vec(&s.project).unwrap(), orig);
}
#[test]
fn native_analytic_lens_exr_round_trip_and_old_reader_refusal() {
    let d = Temp::new();
    let p = d.file("lens.exr");
    let (mut a, ca) = setup(false);
    let q = call(
        &mut a,
        "export_st_map",
        json!({"path":p,"width":64,"height":36,"direction":"undistort","focal_px":38,"k1":0.14,"k2":0.01,"p1":0.008,"p2":-0.007}),
    );
    assert_eq!(q["clamped_pixels"], 0);
    assert!(q["outside_coordinates"].as_u64().unwrap() > 0);
    let src = frame(&a);
    attach(&mut a, &ca, &p);
    let got = frame(&a);
    // Independent Brown-Conrady source-coordinate calculation at interior
    // pixel centers, followed by bilinear interpolation of baseline.
    for (x, y) in [(18usize, 12usize), (47, 24), (32, 18)] {
        let xn = (x as f64 + 0.5 - 32.) / 38.;
        let yn = (y as f64 + 0.5 - 18.) / 38.;
        let r2 = xn * xn + yn * yn;
        let radial = 1. + 0.14 * r2 + 0.01 * r2 * r2;
        let ux =
            38. * (xn * radial + 2. * 0.008 * xn * yn - 0.007 * (r2 + 2. * xn * xn)) + 32. - 0.5;
        let uy =
            38. * (yn * radial + 0.008 * (r2 + 2. * yn * yn) - 2. * 0.007 * xn * yn) + 18. - 0.5;
        let (ix, iy) = (ux.floor() as usize, uy.floor() as usize);
        let (fx, fy) = ((ux - ix as f64) as f32, (uy - iy as f64) as f32);
        let want = std::array::from_fn(|ch| {
            (1. - fy) * ((1. - fx) * pix(&src, ix, iy)[ch] + fx * pix(&src, ix + 1, iy)[ch])
                + fy * ((1. - fx) * pix(&src, ix, iy + 1)[ch] + fx * pix(&src, ix + 1, iy + 1)[ch])
        });
        near(pix(&got, x, y), want);
    }
    assert!(a
        .project
        .external_refs()
        .iter()
        .any(|r| r.field.ends_with(".strings.aux_path") && Path::new(&r.path) == p));
    let saved = d.file("lens.kimo");
    call(&mut a, "save_project", json!({"path":saved}));
    let mut v: Value = serde_json::from_slice(&std::fs::read(&saved).unwrap()).unwrap();
    assert_eq!(v["kimo"]["schema_version"], 8);
    let mut b = Session::new();
    call(&mut b, "load_project", json!({"path":saved}));
    assert_eq!(frame(&b).d, got.d);
    v["kimo"]["schema_version"] = json!(7);
    std::fs::write(&saved, serde_json::to_vec(&v).unwrap()).unwrap();
    assert!(dispatch(&mut b, "load_project", &json!({"path":saved}))
        .unwrap_err()
        .contains("schema_version 8"));
}

#[test]
fn real_native_hdr_geometry_warps_before_alpha_composite_without_clipping() {
    let d = Temp::new();
    let p = d.file("hdr-translation.exr");
    write_map(&p, bounds(), bounds(), 0.5, 0., 1., false);
    let (mut s, _) = setup(false);
    // Remove setup's gradient clip to leave a transparent geometry layer.
    let old = s.project.tracks[0].clips[0].id.clone();
    call(&mut s, "delete_clip", json!({"clip_id":old}));
    call(&mut s, "set_camera", json!({"cam_fov":90}));
    let tr = call(&mut s, "add_track", json!({}))["track_id"].clone();
    let c=call(&mut s,"add_scene3d",json!({"track_id":tr,"start":0,"duration":1,"config":{
        "look":"studio","ssaa":1,"tonemap":"none","ao":0,"dof":0,"env":0,"ambient":[0,0,0],"lights":[],
        "exposure":2,"shadows":false,"shutter_deg":180,"blur_samples":2,"physical_shutter":{"output":"radiance"},
        "objects":[{"kind":"mesh","color":[0,0,0],"emissive":[1,0,0],
                    "tris":[[-8,-8,0,8,-8,0,8,8,0],[-8,-8,0,8,8,0,-8,8,0]]}]
    }}))["clip_id"].clone();
    let before = frame(&s);
    near(pix(&before, 24, 18), [4., 0., 0., 1.]);
    near(pix(&before, 23, 18), [0.; 4]);
    attach(&mut s, &c, &p);
    let warped = frame(&s);
    near(pix(&warped, 23, 18), [2., 0., 0., 0.5]);
    near(pix(&warped, 30, 18), [4., 0., 0., 1.]);
}
