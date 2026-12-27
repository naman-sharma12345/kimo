//! Real flat RGBA EXR and independent typed geometry plates, checked through
//! actual source decoder, timeline host, EC consumers and compositing.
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
            "kimo-flat-aux-{}-{}",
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
    beauty_marked(path, associated, origin, None, None)
}
fn beauty_marked(
    path: &Path,
    associated: bool,
    origin: Vec2<i32>,
    marker: Option<&str>,
    legacy: Option<&str>,
) {
    let mut attr = LayerAttributes::named(if legacy.is_some() {
        "shadowed-plate"
    } else {
        "beauty"
    })
    .with_position(origin);
    if let Some(marker) = marker {
        attr.other.insert(
            Text::from("kimoAlphaMode"),
            AttributeValue::Text(Text::from(marker)),
        );
    }
    if let Some(mode) = legacy {
        attr.comments = Some(Text::from(
            format!("Scene-linear shadowed plate, {mode} alpha storage preserved; fixture")
                .as_str(),
        ));
    }
    let layer = Layer::new(
        (64, 36),
        attr,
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
fn aux(
    path: &Path,
    origin: Vec2<i32>,
    crop: bool,
    bad_cov: bool,
    bad_depth: bool,
    bad_normal: bool,
) {
    let channels = SpecificChannels::build()
        .with_channel("distance")
        .with_channel("hit")
        .with_channel("normal.x")
        .with_channel("normal.y")
        .with_channel("normal.z");
    let size = if crop { (48, 36) } else { (64, 36) };
    let layer = Layer::new(
        size,
        LayerAttributes::named("geometry").with_position(origin),
        Encoding::FAST_LOSSLESS,
        channels.with_pixel_fn(|p: Vec2<usize>| {
            let x = p.x();
            let (z, mut cov, n) = if x < 16 {
                (2f32, 0.5f32, [0f32, 0f32, -1f32])
            } else if x < 32 {
                (8., 0.5, [1., 0., 0.])
            } else if x < 48 {
                (20., 1., [0., 1., 0.])
            } else {
                (f32::INFINITY, 0., [0., 0., 0.])
            };
            if bad_cov && x == 23 {
                cov = 0.3;
            }
            let z = if bad_depth && x == 10 {
                f32::INFINITY
            } else {
                z
            };
            let nx = if bad_normal && x == 10 { 2. } else { n[0] };
            (z, cov, nx, n[1], n[2])
        }),
    );
    let mut im = Image::from_layer(layer);
    im.attributes.display_window = IntegerBounds::new(origin, Vec2(64, 36));
    im.write().non_parallel().to_file(path).unwrap();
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
fn args(c: &Value, p: &Path, associated: bool) -> Value {
    json!({"clip_id":c,"path":p,"part_index":0,"depth_channel":"distance","coverage_channel":"hit",
        "normal_channels":["normal.x","normal.y","normal.z"],"normal_axes":"camera_right_down_away",
        "beauty_alpha":if associated{"associated"}else{"straight"},"depth_convention":"camera_axis_positive","depth_units":"scene units"})
}
fn attach(s: &mut Session, c: &Value, p: &Path, associated: bool) {
    call(s, "attach_flat_exr_aux", args(c, p, associated));
}
#[test]
fn registered_z_coverage_and_hdr_beauty_actually_matte_without_double_alpha() {
    let d = Temp::new();
    let b = d.file("beauty.exr");
    let a = d.file("aux.exr");
    beauty(&b, false, Vec2(-5, 9));
    aux(&a, Vec2(-5, 9), false, false, false, false);
    let (mut s, c) = setup(&b);
    attach(&mut s, &c, &a, false);
    // Conditional weight 1 on covered blue and green, not a second 0.5
    // coverage multiplication; common +infinity background has zero alpha.
    call(
        &mut s,
        "add_effect",
        json!({"clip_id":c,"kind":"depth_matte","params":{"depth":5,"feather":0}}),
    );
    let f = frame(&mut s).unwrap();
    near(pixel(&f, 8, 18), [0.; 4]);
    near(pixel(&f, 24, 18), [0., 0., 2., 0.5]);
    near(pixel(&f, 40, 18), [0., 2., 0., 1.]);
    near(pixel(&f, 52, 18), [0.; 4]);
    // Transform after the matte: registration is at source, not at screen.
    call(
        &mut s,
        "set_property",
        json!({"clip_id":c,"property":"x","value":5}),
    );
    let f = frame(&mut s).unwrap();
    near(pixel(&f, 29, 18), [0., 0., 2., 0.5]);
    near(pixel(&f, 18, 18), [0.; 4]);
}
#[test]
fn signed_normals_and_cropped_registered_coverage_are_real_data() {
    let d = Temp::new();
    let b = d.file("beauty.exr");
    let a = d.file("crop.exr");
    beauty(&b, true, Vec2(0, 0));
    aux(&a, Vec2(0, 0), true, false, false, false);
    let (mut s, c) = setup(&b);
    attach(&mut s, &c, &a, true);
    let effect = call(
        &mut s,
        "add_effect",
        json!({"clip_id":c,"kind":"normal_direction_matte","params":{"polar":0,"cone_angle":10}}),
    )["effect_id"]
        .clone();
    let f = frame(&mut s).unwrap();
    near(pixel(&f, 8, 18), [2., 0., 0., 0.5]);
    near(pixel(&f, 24, 18), [0.; 4]);
    call(
        &mut s,
        "remove_effect",
        json!({"clip_id":c,"effect_id":effect}),
    );
    let effect=call(&mut s,"add_effect",json!({"clip_id":c,"kind":"3d_channel_extract","params":{"channel":3,"black_point":0.5,"white_point":1,"clamp_output":0,"antialias":0}}))["effect_id"].clone();
    let f = frame(&mut s).unwrap();
    near(pixel(&f, 8, 18), [0., 0., -1., 1.]);
    near(pixel(&f, 24, 18), [1., 0., 0., 1.]);
    near(pixel(&f, 52, 18), [0.; 4]);
    call(
        &mut s,
        "remove_effect",
        json!({"clip_id":c,"effect_id":effect}),
    );
    let effect=call(&mut s,"add_effect",json!({"clip_id":c,"kind":"3d_channel_extract","params":{"channel":4,"black_point":0,"white_point":1,"clamp_output":0,"antialias":0}}))["effect_id"].clone();
    let f = frame(&mut s).unwrap();
    near(pixel(&f, 8, 18), [0.5, 0.5, 0.5, 1.]);
    near(pixel(&f, 52, 18), [0., 0., 0., 1.]);
    call(
        &mut s,
        "remove_effect",
        json!({"clip_id":c,"effect_id":effect}),
    );
    call(
        &mut s,
        "add_effect",
        json!({"clip_id":c,"kind":"3d_channel_extract","params":{"channel":0,"black_point":0,"white_point":1,"clamp_output":0}}),
    );
    let f = frame(&mut s).unwrap();
    near(pixel(&f, 24, 18), [8., 8., 8., 1.]);
    near(pixel(&f, 52, 18), [0., 0., 0., 1.]);
}
#[test]
fn bad_alignment_coverage_depth_and_normals_fail_before_authoring() {
    let d = Temp::new();
    let b = d.file("beauty.exr");
    beauty(&b, false, Vec2(0, 0));
    let (mut s, c) = setup(&b);
    let before = serde_json::to_vec(&s.project).unwrap();
    for (i, origin, bad_cov, bad_z, bad_n, expect) in [
        (0, Vec2(1, 0), false, false, false, "display windows"),
        (1, Vec2(0, 0), true, false, false, "coverage differs"),
        (2, Vec2(0, 0), false, true, false, "finite and positive"),
        (3, Vec2(0, 0), false, false, true, "signed unit vector"),
    ] {
        let a = d.file(&format!("bad-{i}.exr"));
        aux(&a, origin, false, bad_cov, bad_z, bad_n);
        let e = dispatch(&mut s, "attach_flat_exr_aux", &args(&c, &a, false)).unwrap_err();
        assert!(e.contains(expect), "{e}");
        assert_eq!(
            serde_json::to_vec(&s.project).unwrap(),
            before,
            "invalid attachment rolls back"
        );
    }
}
#[test]
fn registered_original_stamp_change_and_image_space_prefix_fail_closed() {
    let d = Temp::new();
    let b = d.file("beauty.exr");
    let a = d.file("aux.exr");
    beauty(&b, false, Vec2(0, 0));
    aux(&a, Vec2(0, 0), false, false, false, false);
    let (mut s, c) = setup(&b);
    attach(&mut s, &c, &a, false);
    let fx = call(
        &mut s,
        "add_effect",
        json!({"clip_id":c,"kind":"blur","params":{"radius":2}}),
    )["effect_id"]
        .clone();
    let e = dispatch(
        &mut s,
        "add_effect",
        &json!({"clip_id":c,"kind":"depth_matte"}),
    )
    .unwrap_err();
    assert!(e.contains("before geometry"), "{e}");
    call(&mut s, "remove_effect", json!({"clip_id":c,"effect_id":fx}));
    call(
        &mut s,
        "add_effect",
        json!({"clip_id":c,"kind":"depth_matte","params":{"depth":5}}),
    );
    assert!(frame(&mut s).is_ok());
    // Same named file, different actual original bytes, cannot silently
    // inherit the old beauty/geometry association.
    aux(&a, Vec2(0, 0), true, false, false, false);
    let e = frame(&mut s)
        .err()
        .expect("changed original must be refused");
    assert!(e.contains("original bytes changed"), "{e}");
}
#[test]
fn matching_dependency_and_schema10_round_trip() {
    let d = Temp::new();
    let b = d.file("beauty.exr");
    let a = d.file("aux.exr");
    beauty(&b, false, Vec2(0, 0));
    aux(&a, Vec2(0, 0), false, false, false, false);
    let (mut s, c) = setup(&b);
    attach(&mut s, &c, &a, false);
    call(
        &mut s,
        "add_effect",
        json!({"clip_id":c,"kind":"normal_direction_matte","params":{"polar":0,"cone_angle":10}}),
    );
    let expected = frame(&mut s).unwrap();
    assert!(s
        .project
        .external_refs()
        .iter()
        .any(|r| r.field.ends_with(".strings.aux_path") && Path::new(&r.path) == a));
    let p = d.file("registered.kimo");
    call(&mut s, "save_project", json!({"path":p}));
    let mut v: Value = serde_json::from_slice(&std::fs::read(&p).unwrap()).unwrap();
    assert_eq!(v["kimo"]["schema_version"], 10);
    let mut t = Session::new();
    call(&mut t, "load_project", json!({"path":p}));
    assert_eq!(frame(&mut t).unwrap().d, expected.d);
    v["kimo"]["schema_version"] = json!(9);
    std::fs::write(&p, serde_json::to_vec(&v).unwrap()).unwrap();
    assert!(dispatch(&mut t, "load_project", &json!({"path":p}))
        .unwrap_err()
        .contains("schema_version 10"));
}

#[test]
fn explicit_full_beauty_alpha_marker_refuses_contradictory_binding_but_named_data_route_remains_explicit(
) {
    let d = Temp::new();
    let a = d.file("geometry.exr");
    aux(&a, Vec2(0, 0), false, false, false, false);
    for associated in [false, true] {
        let path = d.file(if associated {
            "associated.exr"
        } else {
            "straight.exr"
        });
        let marker = if associated { "associated" } else { "straight" };
        beauty_marked(&path, associated, Vec2(0, 0), Some(marker), None);
        let (mut s, c) = setup(&path);
        let before = serde_json::to_vec(&s.project).unwrap();
        let err = dispatch(&mut s, "attach_flat_exr_aux", &args(&c, &a, !associated)).unwrap_err();
        assert!(err.contains("caller alpha declaration conflicts"), "{err}");
        assert_eq!(serde_json::to_vec(&s.project).unwrap(), before);
        attach(&mut s, &c, &a, associated);
        let f = frame(&mut s).unwrap();
        near(pixel(&f, 8, 18), [2., 0., 0., 0.5]);
        // An explicit arbitrary named DATA route may intentionally select
        // storage RGB without its beauty alpha. Never unassociate it merely
        // because the full RGBA source declares associated.
        let extracted = d.file(if associated {
            "raw-associated.exr"
        } else {
            "raw-straight.exr"
        });
        call(
            &mut s,
            "extract_exr_channels",
            json!({"source_path":path,"path":extracted,"part_index":0,
            "channels":{"r":"R","g":"G","b":"B"},"domain":"data"}),
        );
        let p = read_first_rgba_layer_from_file(
            &extracted,
            |size, _| vec![[0f32; 4]; size.area()],
            |pixels, pos, (r, g, b, a): (f32, f32, f32, f32)| {
                pixels[pos.y() * 64 + pos.x()] = [r, g, b, a]
            },
        )
        .unwrap()
        .layer_data
        .channel_data
        .pixels;
        assert_eq!(
            p[18 * 64 + 8],
            [if associated { 2. } else { 4. }, 0., 0., 1.]
        );
    }
    for (name, marker, legacy, why) in [
        (
            "invalid.exr",
            Some("invented"),
            None,
            "kimoAlphaMode must be straight or associated",
        ),
        (
            "conflict.exr",
            Some("straight"),
            Some("associated"),
            "conflicting explicit alpha declarations",
        ),
        (
            "legacy.exr",
            None,
            Some("associated"),
            "caller alpha declaration conflicts",
        ),
    ] {
        let path = d.file(name);
        beauty_marked(&path, true, Vec2(0, 0), marker, legacy);
        let (mut s, c) = setup(&path);
        let before = serde_json::to_vec(&s.project).unwrap();
        let err = dispatch(&mut s, "attach_flat_exr_aux", &args(&c, &a, false)).unwrap_err();
        assert!(err.contains(why), "{name}: {err}");
        assert_eq!(serde_json::to_vec(&s.project).unwrap(), before);
    }
}
