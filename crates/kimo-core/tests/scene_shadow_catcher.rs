//! Native geometry and EXR transport tests, with independent projected-disk
//! integration and pixel-coordinate analytic oracles.
use exr::prelude::*;
use kimo_core::{
    commands::{dispatch, Session},
    effects::Frame,
    threed::{
        scene::Scene,
        shadow_catcher::{self, Options},
    },
};
use serde_json::{json, Value};
#[path = "support/fixture_temp.rs"]
mod fixture_temp;
use fixture_temp::FixtureDir;
use std::path::Path;
const N: usize = 65;

fn args() -> Value {
    let v = |p: [f64; 3]| json!({"position":p,"normal":[0,0,-1],"uv":[0,0],"tangent":[1,0,0,-1]});
    json!({
      "scene":{
        "sources":[{"kind":"stream","stream":{"vertices":[v([-10.,-10.,0.]),v([0.,-10.,0.]),v([0.,10.,0.]),v([-10.,10.,0.])],"indices":[[0,2,1],[0,3,2]]}}],
        "nodes":[{"source":0,"world":[[1,0,0,0],[0,1,0,0],[0,0,1,2],[0,0,0,1]],"material":0}],
        "materials":[{"albedo":[0.5,0.5,0.5],"metallic":0,"roughness":0.5,"base":null,"metal_rough":null,"occlusion":null,"normal":null,"ao_strength":1,"normal_scale":1,"double_sided":false}],
        "lights":[{"kind":"directional","travel_direction":[0,0,1],"radiance":[3,2,4]}],
        "camera":{"eye":[0,0,0],"pan":0,"tilt":0,"roll":0,"sensor_height":1,"focal_length":1,"near":0.1}},
      "options":{"receiver":{"center":[0,0,4],"normal":[0,0,-1],"u_axis":[1,0,0],"half_size":[10,10]},"ambient_irradiance":[1,2,0],"pixel_grid":1},
      "width":N,"height":N,"gamut_id":3,"reference_white_nits":100
    })
}
fn render(a: &Value) -> shadow_catcher::Output {
    let scene: Scene = serde_json::from_value(a["scene"].clone()).unwrap();
    let opts: Options = serde_json::from_value(a["options"].clone()).unwrap();
    shadow_catcher::render(
        &scene,
        a["width"].as_u64().unwrap() as usize,
        a["height"].as_u64().unwrap() as usize,
        &opts,
    )
    .unwrap()
}
fn pixel(f: &Frame, x: usize, y: usize) -> [f32; 4] {
    let i = (y * f.w + x) * 4;
    f.d[i..i + 4].try_into().unwrap()
}
fn close(a: f32, b: f64, tol: f64) {
    assert!((a as f64 - b).abs() <= tol, "{a} vs {b}");
}

#[test]
fn hard_shadow_geometry_exactly_projects_and_mirror_moves_occlusion() {
    let mut a = args();
    let out = render(&a);
    let f = &out.transfer;
    assert_eq!(out.stats.receiver_pixels, N * N);
    assert_eq!(out.stats.caster_triangles, 2);
    for y in 0..N {
        for x in 0..N {
            // Receiver world z=4, ray x=(pixel+0.5-N/2)/N. Caster x<=0
            // and hard source toward -z. At the exact shared contact edge, closed.
            let expect = if x <= N / 2 {
                [0.25, 0.5, 0., 1.]
            } else {
                [1.; 4]
            };
            assert_eq!(pixel(f, x, y), expect, "x={x}, y={y}");
        }
    }
    assert_eq!(out.stats.changed_pixels, (N / 2 + 1) * N);
    a["scene"]["nodes"][0]["world"][0][0] = json!(-1);
    let out = render(&a);
    for y in 0..N {
        for x in 0..N {
            assert_eq!(
                pixel(&out.transfer, x, y),
                if x >= N / 2 {
                    [0.25, 0.5, 0., 1.]
                } else {
                    [1.; 4]
                }
            );
        }
    }
}

/// Independent exact projected-disk measure: uniform angular radiance incident
/// on a plane normal to the disk axis gives uniform irradiance over projected
/// (u,v) direction coordinates. A ray at receiver x/gap=k meets the blocker
/// iff u <= -k/sqrt(1+k²)*sqrt(1-v²). Integrate blocked chord lengths, not
/// the engine's solid-angle sample locations/weights.
fn reference_visible(k: f64, theta: f64) -> f64 {
    let r = theta.to_radians().sin();
    let n = 8192;
    let dv = 2. * r / n as f64;
    let blocked = (0..n)
        .map(|j| {
            let v = -r + (j as f64 + 0.5) * dv;
            let h = (r * r - v * v).max(0.).sqrt();
            let boundary = -k / (1. + k * k).sqrt() * (1. - v * v).sqrt();
            (boundary + h).clamp(0., 2. * h)
        })
        .sum::<f64>()
        * dv
        / (std::f64::consts::PI * r * r);
    (1. - blocked).clamp(0., 1.)
}
#[test]
fn finite_sun_penumbra_matches_independent_disk_measure_and_scales_with_distance() {
    let mut a = args();
    a["options"]["suns"] = json!([{"light":0,"angular_radius_deg":20,"samples":128}]);
    let far = render(&a);
    a["scene"]["nodes"][0]["world"][2][3] = json!(3);
    let near = render(&a);
    let mut worst = 0f64;
    let mut far_partial = 0;
    let mut near_partial = 0;
    for (o, gap, count) in [(&far, 2., &mut far_partial), (&near, 1., &mut near_partial)] {
        for x in 0..N {
            let wx = 4. * (x as f64 + 0.5 - N as f64 / 2.) / N as f64;
            let v = reference_visible(wx / gap, 20.);
            let got = pixel(&o.transfer, x, N / 2);
            let expect = [(1. + 3. * v) / 4., (2. + 2. * v) / 4., v];
            for j in 0..3 {
                worst = worst.max((got[j] as f64 - expect[j]).abs());
            }
            if got[2] > 0. && got[2] < 1. {
                *count += 1;
            }
        }
    }
    assert!(
        worst < 0.04,
        "128 angular samples max transfer error {worst}"
    );
    assert!(
        far_partial > near_partial + 5,
        "far={far_partial}, near={near_partial}"
    );
    close(pixel(&far.transfer, N / 2, N / 2)[2], 0.5, 1e-7);
    assert_eq!(far.stats.shadow_rays, (N * N * 128) as u64);
    // Repeated output is deterministic, no per-pixel temporal noise.
    assert_eq!(near.transfer.d, render(&a).transfer.d);
}

#[test]
fn point_segment_inverse_square_ambient_precision_and_neutral_empty() {
    let mut a = args();
    a["scene"]["lights"] =
        json!([{"kind":"point","position":[0,0,2.5],"intensity":[9,18,36],"min_distance":0.01}]);
    // Geometry at z2 is beyond emitter z2.5 relative to receiver z4.
    let out = render(&a);
    assert!(out.transfer.d.iter().all(|v| *v == 1.));
    a["scene"]["nodes"][0]["world"][2][3] = json!(3);
    let out = render(&a);
    let p = pixel(&out.transfer, N / 2, N / 2);
    // distance 1.5, E = [4,8,16]; ambient [1,2,0].
    close(p[0], 0.2, 1e-7);
    close(p[1], 0.2, 1e-7);
    assert_eq!(p[2], 0.);
    a["options"]["ambient_irradiance"] = json!([1e-20, 0, 0]);
    let out = render(&a);
    let p = pixel(&out.transfer, N / 2, N / 2);
    assert!(p[0] > 0.);
    assert!((p[0] as f64 / 2.5e-21 - 1.).abs() < 1e-6);
    a["scene"]["nodes"] = json!([]);
    let out = render(&a);
    assert!(out.transfer.d.iter().all(|v| *v == 1.));
    assert_eq!(out.stats.shadow_rays, 0);
}

#[test]
fn finite_receiver_clipping_and_projected_subpixel_identity() {
    let mut a = args();
    a["options"]["receiver"]["half_size"] = json!([0.02, 10]);
    a["options"]["pixel_grid"] = json!(4);
    let o = render(&a);
    // Center pixel has 4 x samples at -0.02308,-0.00769,+0.00769,+0.02308.
    // Only the inner two hit the receiver; only negative x is shadowed.
    assert_eq!(pixel(&o.transfer, N / 2, N / 2), [0.8125, 0.875, 0.75, 1.]);
    assert_eq!(o.stats.receiver_subsamples, (N * 8) as u64);
    assert_eq!(pixel(&o.transfer, N / 2 - 1, N / 2), [1.; 4]);
    a["scene"]["camera"]["near"] = json!(4.1);
    let o = render(&a);
    assert_eq!(o.stats.receiver_pixels, 0);
    assert!(o.transfer.d.iter().all(|v| *v == 1.));
    a["scene"]["camera"]["near"] = json!(0.1);
    a["options"]["receiver"]["normal"] = json!([0, 0, 1]);
    let o = render(&a);
    assert_eq!(o.stats.receiver_pixels, 0);
}

fn write_plate(path: &str, origin: Vec2<i32>, matrix: bool) {
    let mut attr = LayerAttributes::named("plate").with_position(origin);
    if matrix {
        attr.world_to_camera = Some([
            1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1.,
        ]);
    }
    let layer = Layer::new(
        (N, N),
        attr,
        Encoding::SMALL_FAST_LOSSLESS,
        SpecificChannels::rgba(|p: Vec2<usize>| {
            let x = p.x() as f32;
            (
                4. + x / 16.,
                -2. - x / 32.,
                x / 8.,
                if p.y() % 2 == 0 { 0.25f32 } else { 0. },
            )
        }),
    );
    Image::from_layer(layer)
        .write()
        .non_parallel()
        .to_file(path)
        .unwrap();
}
fn read_rgba(path: &str) -> Vec<[f32; 4]> {
    read_first_rgba_layer_from_file(
        path,
        |res, _| vec![[0.; 4]; res.area()],
        |pixels, pos, (r, g, b, a): (f32, f32, f32, f32)| {
            pixels[pos.y() * N + pos.x()] = [r, g, b, a];
        },
    )
    .unwrap()
    .layer_data
    .channel_data
    .pixels
}
fn run(s: &mut Session, a: &Value) -> std::result::Result<Value, String> {
    dispatch(s, "render_scene3d_shadow_catcher", a)
}
#[test]
fn real_exr_transfer_and_registered_plate_preserve_hdr_signed_alpha_bits() {
    let d = FixtureDir::new("shadow-catcher");
    let dst = d.file("transfer.exr");
    let plate = d.file("plate.exr");
    let shadowed = d.file("shadowed.exr");
    let associated = d.file("shadowed-associated.exr");
    write_plate(&plate, Vec2(0, 0), false);
    let mut a = args();
    a["path"] = json!(dst);
    let mut ss = Session::new();
    let before = serde_json::to_vec(&ss.project).unwrap();
    let r = run(&mut ss, &a).unwrap();
    assert_eq!(r["mode"], "dimensionless_shadow_transfer");
    assert_eq!(r["foreground_beauty_merged"], false);
    let transfer = read_rgba(&dst);
    let orig = read_rgba(&plate);
    let metadata = kimo_core::color::interchange::exr_info(&dst).unwrap();
    assert_eq!(metadata["layers"][0]["chromaticities_xy"], Value::Null);
    assert!(metadata["layers"][0]["channels"]
        .as_array()
        .unwrap()
        .iter()
        .all(|ch| ch["sample_type"] == "F32"));
    a["path"] = json!(shadowed);
    a["plate"] = json!({"path":plate,"camera_registered":true,"alpha_mode":"straight"});
    let r = run(&mut ss, &a).unwrap();
    assert_eq!(r["plate_alpha_mode"], "straight");
    let out = read_rgba(&shadowed);
    for (i, (p, t)) in orig.iter().zip(&transfer).enumerate() {
        let expect = [p[0] * t[0], p[1] * t[1], p[2] * t[2], p[3]];
        for j in 0..4 {
            assert_eq!(out[i][j].to_bits(), expect[j].to_bits());
        }
    }
    // Multiplication also preserves associated raw RGB, including zero-alpha
    // emission, without unpremultiply/reassociate roundtrip or hidden clipping.
    a["path"] = json!(associated);
    a["plate"]["alpha_mode"] = json!("associated");
    let r = run(&mut ss, &a).unwrap();
    assert_eq!(r["plate_alpha_mode"], "associated");
    assert_eq!(read_rgba(&associated), out);
    // A known Kimo associated output may be fed back into this raw-storage
    // operation, but its explicit convention cannot be mislabeled. It may
    // carry nonzero zero-alpha radiance, so do not unassociate it.
    let relabel = d.file("wrong-relabel.exr");
    a["path"] = json!(relabel);
    a["plate"] = json!({"path":associated,"camera_registered":true,"alpha_mode":"straight"});
    let e = run(&mut ss, &a).unwrap_err();
    assert!(e.contains("caller alpha declaration conflicts"), "{e}");
    assert!(!std::path::Path::new(&relabel).exists());
    let chained = d.file("correct-associated-chain.exr");
    a["path"] = json!(chained);
    a["plate"]["alpha_mode"] = json!("associated");
    run(&mut ss, &a).unwrap();
    let reread = read_rgba(&chained);
    for (i, (p, t)) in out.iter().zip(&transfer).enumerate() {
        assert_eq!(reread[i], [p[0] * t[0], p[1] * t[1], p[2] * t[2], p[3]]);
    }
    let metadata = kimo_core::color::interchange::exr_info(&shadowed).unwrap();
    assert_eq!(metadata["layers"][0]["matching_gamut_ids"], json!([3]));
    assert_eq!(metadata["layers"][0]["declared_white_luminance"], 100.);
    assert_eq!(serde_json::to_vec(&ss.project).unwrap(), before);
    let old = std::fs::read(&shadowed).unwrap();
    a["path"] = json!(shadowed);
    assert!(run(&mut ss, &a).unwrap_err().contains("output exists"));
    assert_eq!(std::fs::read(&shadowed).unwrap(), old);
}
#[test]
fn invalid_registration_geometry_sampling_and_limits_leave_no_artifact() {
    let d = FixtureDir::new("shadow-reject");
    let plate = d.file("plate.exr");
    let shifted = d.file("shifted.exr");
    let camera = d.file("camera.exr");
    write_plate(&plate, Vec2(0, 0), false);
    write_plate(&shifted, Vec2(1, -3), false);
    write_plate(&camera, Vec2(0, 0), true);
    let path = d.file("result.exr");
    let mut a = args();
    a["path"] = json!(path);
    let mut ss = Session::new();
    let cases = [
        (
            "unmatched",
            json!({"path":plate,"camera_registered":false,"alpha_mode":"straight"}),
        ),
        (
            "shifted",
            json!({"path":shifted,"camera_registered":true,"alpha_mode":"straight"}),
        ),
        (
            "matrix",
            json!({"path":camera,"camera_registered":true,"alpha_mode":"straight"}),
        ),
        (
            "alpha",
            json!({"path":plate,"camera_registered":true,"alpha_mode":"guess"}),
        ),
    ];
    for (name, p) in cases {
        let mut b = a.clone();
        b["plate"] = p;
        assert!(run(&mut ss, &b).is_err(), "{name}");
        assert!(!Path::new(&path).exists());
    }
    let mut b = a.clone();
    b["plate"] = json!({"path":plate,"camera_registered":true,"alpha_mode":"straight"});
    b["width"] = json!(64);
    assert!(run(&mut ss, &b).is_err());
    assert!(!Path::new(&path).exists());
    let mut b = a.clone();
    b["options"]["receiver"]["u_axis"] = json!([0, 0, 1]);
    assert!(run(&mut ss, &b).is_err());
    b = a.clone();
    b["scene"]["materials"][0]["base"] =
        json!({"image":0,"wrap_s":"repeat","wrap_t":"repeat","linear":true});
    assert!(run(&mut ss, &b).is_err());
    b = a.clone();
    b["options"]["suns"] = json!([{"light":0,"angular_radius_deg":2,"samples":17}]);
    assert!(run(&mut ss, &b).is_err());
    b = a.clone();
    b["options"]["suns"] = json!([{"light":0,"angular_radius_deg":2,"samples":128}]);
    b["width"] = json!(4096);
    b["height"] = json!(4096);
    assert!(run(&mut ss, &b).is_err());
    b = a.clone();
    b["options"]["suns"] = json!([{"light":0,"angular_radius_deg":2,"samples":32},{"light":0,"angular_radius_deg":2,"samples":32}]);
    assert!(run(&mut ss, &b).is_err());
    assert!(!Path::new(&path).exists());
    let parent = Path::new(&path).parent().unwrap();
    assert_eq!(
        std::fs::read_dir(parent).unwrap().count(),
        3,
        "staging must clean up every rejection"
    );
}

/// Closed projected rectangular irradiance integral at receiver (0,0),
/// parallel source plane distance h, arbitrary rectangle relative bounds.
/// Divergence of (x,y)/(2*(h²+x²+y²)) gives h²/(h²+x²+y²)^2, integrated
/// independently on the four boundary lines. Cropping the rectangle by a
/// blocker half-plane uses the same exact integral, not engine quadrature.
fn rect_irr(h: f64, x0: f64, x1: f64, y0: f64, y1: f64) -> f64 {
    if x1 <= x0 || y1 <= y0 {
        return 0.;
    }
    let edge = |a: f64, b0: f64, b1: f64| {
        let q = h.hypot(a);
        a / (2. * q) * ((b1 / q).atan() - (b0 / q).atan())
    };
    edge(x1, y0, y1) - edge(x0, y0, y1) + edge(y1, x0, x1) - edge(y0, x0, x1)
}
#[test]
fn area_penumbra_matches_independent_weighted_rectangular_irradiance_not_visible_sample_fraction() {
    let mut a = args();
    let (w, h) = (33usize, 17usize);
    a["width"] = json!(w);
    a["height"] = json!(h);
    a["scene"]["lights"] = json!([]);
    a["scene"]["nodes"][0]["world"][2][3] = json!(2.5);
    let light = json!({"center":[0,0,1],"normal":[0,0,1],"u_axis":[1,0,0],"half_size":[1.5,0.75],"radiance":[3.,2.,4.],"samples_per_axis":32});
    a["options"]["area_lights"] = json!([light]);
    a["options"]["ambient_irradiance"] = json!([1., 2., 0.5]);
    let out = render(&a);
    assert_eq!(out.stats.area_samples, 1024);
    assert_eq!(out.stats.receiver_pixels, w * h);
    let mut worst = 0f64;
    let mut partial = 0;
    for x in 0..w {
        let px = 4. * (x as f64 + 0.5 - w as f64 / 2.) / h as f64;
        // Receiver z4, source z1, blocker z2.5. At that plane x is
        // (receiver_x+source_x)/2, so blocking x<=0 clips emitter at -px.
        let lo = -1.5 - px;
        let hi = 1.5 - px;
        let total = rect_irr(3., lo, hi, -0.75, 0.75);
        let visible = rect_irr(3., lo.max(-2. * px), hi, -0.75, 0.75);
        let p = pixel(&out.transfer, x, h / 2);
        assert_eq!(p[3], 1.);
        for j in 0..3 {
            let am = [1., 2., 0.5][j];
            let rad = [3., 2., 4.][j];
            let want = (am + rad * visible) / (am + rad * total);
            worst = worst.max((p[j] as f64 - want).abs());
        }
        if visible > 0. && visible < total {
            partial += 1;
        }
    }
    assert!(partial >= 10);
    assert!(
        worst < 0.015,
        "continuous independently integrated area-light penumbra error {worst}"
    );
    // Source behind the occluder endpoint: each segment stops at its own
    // rectangle sample; moving caster behind all sample positions is neutral.
    a["scene"]["nodes"][0]["world"][2][3] = json!(0.5);
    let neutral = render(&a);
    assert!(neutral.transfer.d.iter().all(|v| *v == 1.));
    assert_eq!(neutral.stats.blocked_rays, 0);
    a["scene"]["nodes"][0]["world"][2][3] = json!(2.5);
    a["options"]["area_lights"][0]["normal"] = json!([0, 0, -1]);
    let backside = render(&a);
    assert!(backside.transfer.d.iter().all(|v| *v == 1.));
    assert_eq!(backside.stats.shadow_rays, 0);
}

#[test]
fn native_declared_pinhole_beauty_registers_but_aperture_resolved_picture_must_not() {
    use kimo_core::render;
    let d = FixtureDir::new("lens-registration");
    let mut beauty = args();
    beauty["options"]
        .as_object_mut()
        .unwrap()
        .remove("receiver");
    let mut s = Session::new();
    let native = d.file("actual-pinhole.exr");
    beauty["path"] = json!(native);
    let r = dispatch(&mut s, "render_scene3d_linear_beauty", &beauty).unwrap();
    assert_eq!(r["camera_model"], "pinhole");
    let zero = d.file("actual-zero-aperture.exr");
    let mut bz = beauty.clone();
    bz["path"] = json!(zero);
    bz["options"]["lens"] = json!({"focus_distance":4.,"aperture_radius":0.,"samples":1});
    dispatch(&mut s, "render_scene3d_linear_beauty", &bz).unwrap();
    assert_eq!(read_rgba(&native), read_rgba(&zero));
    let lens = d.file("actual-finite-aperture.exr");
    let mut bl = bz;
    bl["path"] = json!(lens);
    bl["options"]["lens"] = json!({"focus_distance":4.,"aperture_radius":0.5,"samples":4});
    dispatch(&mut s, "render_scene3d_linear_beauty", &bl).unwrap();
    let mut a = args();
    for (i, path) in [&native, &zero].into_iter().enumerate() {
        let target = d.file(&format!("registered-{i}.exr"));
        a["path"] = json!(target);
        a["plate"] = json!({"path":path,"camera_registered":true,"alpha_mode":"associated"});
        assert_eq!(run(&mut s, &a).unwrap()["plate_alpha_mode"], "associated");
        assert!(Path::new(&target).is_file());
    }
    let target = d.file("must-not-register.exr");
    a["path"] = json!(target);
    a["plate"] = json!({"path":lens,"camera_registered":true,"alpha_mode":"associated"});
    let err = run(&mut s, &a).unwrap_err();
    assert!(
        err.contains("pinhole") && err.contains("finite-aperture"),
        "{err}"
    );
    assert!(!Path::new(&target).exists());
    // A defocused beauty is still ordinary valid RGBA for visual compositing.
    // Its associated producer marker is converted once by native ingest; no
    // claim is made that a single pinhole geometry pass matches its samples.
    let mut p = Session::new();
    dispatch(
        &mut p,
        "new_project",
        &json!({"width":N,"height":N,"fps":25}),
    )
    .unwrap();
    dispatch(
        &mut p,
        "set_color_pipeline",
        &json!({"settings":{"enabled":true,"working_gamut":3,"input_gamut":3,"input_transfer":0}}),
    )
    .unwrap();
    let asset =
        dispatch(&mut p, "import_media", &json!({"path":lens})).unwrap()["asset_id"].clone();
    let track = dispatch(&mut p, "add_track", &json!({})).unwrap()["track_id"].clone();
    dispatch(
        &mut p,
        "add_clip",
        &json!({"track_id":track,"source_type":"media","asset_id":asset,"start":0,"duration":1}),
    )
    .unwrap();
    render::prepare_at(&p.project, &mut p.cache, Some(0.)).unwrap();
    let actual = render::render_frame_opts(&p.project, 0., &p.cache, true).unwrap();
    for (got, want) in actual.d.chunks_exact(4).zip(read_rgba(&lens)) {
        for j in 0..4 {
            assert!(
                (got[j] - want[j]).abs() < 2e-6 * want[j].abs().max(1.),
                "native finite-aperture reimport {got:?} vs {want:?}"
            );
        }
    }
}
#[test]
fn legacy_zero_lens_tuple_requires_consistent_declared_pinhole_registration() {
    let d = FixtureDir::new("strict-lens-marker");
    let mut s = Session::new();
    let make = |path: &str, model: Option<&str>, radius: Option<f64>, all: bool| {
        let mut attr = LayerAttributes::named("declared-pinhole");
        if let Some(model) = model {
            attr.other.insert(
                Text::from("kimoCameraModel"),
                AttributeValue::Text(Text::from(model)),
            );
        }
        if let Some(radius) = radius {
            attr.other.insert(
                Text::from("kimoApertureRadiusSceneUnits"),
                AttributeValue::F64(radius),
            );
        }
        if all {
            attr.other.insert(
                Text::from("kimoFocusDistanceSceneUnits"),
                AttributeValue::F64(4.),
            );
            attr.other
                .insert(Text::from("kimoLensSamples"), AttributeValue::I32(1));
        }
        let layer = Layer::new(
            (N, N),
            attr,
            Encoding::FAST_LOSSLESS,
            SpecificChannels::rgba(|_| (2f32, 1f32, 0.5f32, 1f32)),
        );
        Image::from_layer(layer)
            .write()
            .non_parallel()
            .to_file(path)
            .unwrap();
    };
    for (i, (model, radius, all, ok)) in [
        (Some("pinhole"), Some(0.), true, true),
        (Some("pinhole"), Some(0.1), true, false),
        (Some("pinhole"), Some(0.), false, false),
        (None, Some(0.), true, false),
        (Some("unknown"), None, false, false),
    ]
    .into_iter()
    .enumerate()
    {
        let src = d.file(&format!("metadata-{i}.exr"));
        let dest = d.file(&format!("out-{i}.exr"));
        make(&src, model, radius, all);
        let mut a = args();
        a["path"] = json!(dest);
        a["plate"] = json!({"path":src,"camera_registered":true,"alpha_mode":"straight"});
        assert_eq!(run(&mut s, &a).is_ok(), ok, "case {i}");
        assert_eq!(Path::new(&dest).exists(), ok, "case {i}");
    }
}

#[test]
fn geometric_box_shutter_is_not_scalar_pinhole_registration() {
    let d = FixtureDir::new("geometric-shutter-registration");
    let mut beauty = args();
    beauty["options"]
        .as_object_mut()
        .unwrap()
        .remove("receiver");
    let mut s = Session::new();
    let path = d.file("resolved-shutter.exr");
    beauty["path"] = json!(path);
    beauty["animation"] = json!({});
    beauty["shutter"] = json!({"open_seconds":0.,"close_seconds":0.04,"samples":2});
    let r = dispatch(&mut s, "render_scene3d_shutter_beauty", &beauty).unwrap();
    assert_eq!(r["camera_model"], "geometric_box_shutter");
    assert_eq!(r["scalar_pinhole_registration"], false);
    // Static rails still produce exactly the old pixels, but the explicitly
    // temporal output profile must not pose as a single pinhole AOV.
    let mut still = beauty.clone();
    still.as_object_mut().unwrap().remove("animation");
    still.as_object_mut().unwrap().remove("shutter");
    let old = d.file("static-pinhole.exr");
    still["path"] = json!(old);
    dispatch(&mut s, "render_scene3d_linear_beauty", &still).unwrap();
    assert_eq!(read_rgba(&path), read_rgba(&old));
    let mut a = args();
    let out = d.file("bad-registered.exr");
    a["path"] = json!(out);
    a["plate"] = json!({"path":path,"camera_registered":true,"alpha_mode":"associated"});
    let err = run(&mut s, &a).unwrap_err();
    assert!(err.contains("pinhole"), "{err}");
    assert!(!Path::new(&out).exists());
}

#[test]
fn dielectric_radiance_is_not_arbitrary_background_registered_beauty() {
    let d = FixtureDir::new("closed-glass-registration");
    let mut beauty = args();
    beauty["width"] = json!(1);
    beauty["height"] = json!(1);
    beauty["options"] = json!({"ambient_irradiance":[0.,0.,0.],"pixel_grid":1});
    beauty["scene"]["sources"] = json!([{"kind":"primitive","primitive":{"kind":"cube","size":[2.,2.,1.],"subdivisions":1}}]);
    beauty["scene"]["nodes"][0]["world"][2][3] = json!(3.);
    beauty["scene"]["lights"] = json!([]);
    beauty["transport"] = json!({"surfaces":[{"kind":"closed_convex_dielectric","material":0,"ior":1.5,"absorption_per_scene_unit":[0.,0.,0.],"max_segments":8,"max_absolute_error":1e-6}]});
    let glass = d.file("glass-geometry.exr");
    beauty["path"] = json!(glass);
    let mut s = Session::new();
    let info = dispatch(&mut s, "render_scene3d_linear_beauty", &beauty).unwrap();
    assert_eq!(info["transport"]["arbitrary_background_over"], false);
    let mut a = args();
    a["width"] = json!(1);
    a["height"] = json!(1);
    let out = d.file("must-not-register.exr");
    a["path"] = json!(out);
    a["plate"] = json!({"path":glass,"camera_registered":true,"alpha_mode":"associated"});
    let err = run(&mut s, &a).unwrap_err();
    assert!(err.contains("unsupported custom metadata"), "{err}");
    assert!(!Path::new(&out).exists());
}

// W24: nearest foreground or explicitly registered receiver per subpixel.
// This is a physical joint integral, not reconstructed from resolved passes.
fn joint_args() -> Value {
    let mut a = args();
    a["width"] = json!(1);
    a["height"] = json!(1);
    a["options"]["pixel_grid"] = json!(2);
    a
}
fn joint_render(
    a: &Value,
    plate: Frame,
) -> std::result::Result<kimo_core::threed::scene_beauty::CompositeOutput, String> {
    let s: Scene = serde_json::from_value(a["scene"].clone()).unwrap();
    let o: Options = serde_json::from_value(a["options"].clone()).unwrap();
    kimo_core::threed::scene_beauty::render_registered_composite(&s, &o, plate)
}
fn one_plate(rgba: [f32; 4]) -> Frame {
    Frame {
        w: 1,
        h: 1,
        d: rgba.to_vec(),
    }
}

#[test]
fn registered_joint_visibility_resolves_before_coverage_and_shadow() {
    let a = joint_args();
    let p = [4., -2., 1.5, 1.];
    let out = joint_render(&a, one_plate(p)).unwrap();
    // Both left subpixels hit the front quad at z2 and both right ones see
    // the explicitly registered plane at z4. Directional light from -Z
    // shadows only the left plane points already hidden by the CG quad.
    // Independent closed-form GGX for the symmetric view angles and light
    // parallel to normal; only the view zenith dot product is needed.
    let nv = 1. / (1f64 + 2. * 0.25f64.powi(2)).sqrt();
    let nh = ((1. + nv) * 0.5).sqrt();
    let a2 = 0.5f64.powi(4);
    let f = 0.04 + 0.96 * (1. - nh).powi(5);
    let d = a2 / (std::f64::consts::PI * (1. + nh * nh * (a2 - 1.)).powi(2));
    let vis = 0.5 / ((nv * nv * (1. - a2) + a2).sqrt() + nv);
    let brdf = 0.5 * (1. - f) / std::f64::consts::PI + f * d * vis;
    for j in 0..3 {
        let amb = [1., 2., 0.][j];
        let rad = [3., 2., 4.][j];
        let cg = amb * 0.5 / std::f64::consts::PI + rad * brdf;
        let want = (cg + p[j] as f64) * 0.5;
        close(out.picture.d[j], want, 2e-7);
        // Wrong: resolved half foreground OVER independently resolved shadow
        // transfer would darken a genuinely fully-lit visible background.
        let old_transfer = (1. + amb / (amb + rad)) * 0.5;
        let wrong = (cg + p[j] as f64 * old_transfer) * 0.5;
        assert!((out.picture.d[j] as f64 - wrong).abs() > 0.1);
    }
    assert_eq!(out.picture.d[3], 1.);
    assert_eq!(out.stats.primary_rays, 4);
    assert_eq!(out.stats.foreground_subsamples, 2);
    assert_eq!(out.stats.receiver_subsamples, 2);
    assert_eq!(out.stats.receiver_shadow_rays, 2);
    assert_eq!(out.stats.receiver_blocked_rays, 0);
    assert_eq!(out.stats.foreground_shadow_rays, 2);
    assert_eq!(out.stats.foreground_blocked_rays, 0);
    assert_eq!(out.stats.planned_rays, 12);
    assert_eq!(
        out.picture.d,
        joint_render(&a, one_plate(p)).unwrap().picture.d
    );
}

#[test]
fn registered_finite_plane_holdout_and_untouched_words() {
    let mut a = joint_args();
    let p = [-0.0f32, -f32::MAX, f32::MAX, 1.];
    // The nearer real plane lies in front of the visible left CGI half.
    // CGI behind plane can't cast a shadow toward a light on the eye side.
    a["options"]["receiver"]["center"] = json!([0, 0, 1]);
    let out = joint_render(&a, one_plate(p)).unwrap();
    assert_eq!(out.stats.receiver_holdout_subsamples, 2);
    assert_eq!(out.stats.foreground_subsamples, 0);
    assert_eq!(out.stats.receiver_subsamples, 4);
    assert_eq!(out.stats.unchanged_pixels, 1);
    assert_eq!(out.stats.unchanged_channel_words, 3);
    assert_eq!(
        out.picture
            .d
            .iter()
            .map(|v| v.to_bits())
            .collect::<Vec<_>>(),
        p.map(f32::to_bits)
    );
    // For an exact primary-depth tie the authored receiver wins; the
    // opaque contact policy can still shadow that very receiver point.
    a["options"]["receiver"]["center"] = json!([0, 0, 2]);
    let tied = joint_render(&a, one_plate([4., -2., 1.5, 1.])).unwrap();
    assert_eq!(tied.stats.receiver_depth_ties, 2);
    assert_eq!(tied.stats.receiver_holdout_subsamples, 2);
    assert_eq!(tied.stats.foreground_subsamples, 0);
    // Camera roll changes which real subpixels are held out without
    // reordering the source pixels or pretending the plate contains depth.
    a["options"]["receiver"]["center"] = json!([0, 0, 1]);
    a["scene"]["camera"]["roll"] = json!(90.);
    let out = joint_render(&a, one_plate(p)).unwrap();
    assert_eq!(out.stats.receiver_holdout_subsamples, 2);
    assert_eq!(
        out.picture
            .d
            .iter()
            .map(|v| v.to_bits())
            .collect::<Vec<_>>(),
        p.map(f32::to_bits)
    );
    // Receiver outside the authored finite window: exact background except
    // explicitly modeled foreground. No hidden extrapolated receiver.
    a["scene"]["nodes"] = json!([]);
    a["options"]["receiver"]["half_size"] = json!([0.01, 0.01]);
    let out = joint_render(&a, one_plate(p)).unwrap();
    assert_eq!(out.stats.outside_receiver_subsamples, 4);
    assert_eq!(out.stats.unchanged_channel_words, 3);
    assert_eq!(
        out.picture
            .d
            .iter()
            .map(|v| v.to_bits())
            .collect::<Vec<_>>(),
        p.map(f32::to_bits)
    );
}

#[test]
fn registered_actual_finite_light_occlusion_and_exact_endpoints() {
    let mut a = joint_args();
    a["options"]["pixel_grid"] = json!(1);
    // Off-camera actual blocker centered at x=.5, z3. The center camera
    // ray does not hit it; finite rays from (0,0,4) to (1,0,2) do.
    let v = |p: [f64; 3]| json!({"position":p,"normal":[0,0,-1],"uv":[0,0],"tangent":[1,0,0,-1]});
    a["scene"]["sources"][0]["stream"]["vertices"] = json!([
        v([0.25, -0.25, 0.]),
        v([0.75, -0.25, 0.]),
        v([0.75, 0.25, 0.]),
        v([0.25, 0.25, 0.])
    ]);
    a["scene"]["nodes"][0]["world"][2][3] = json!(3.);
    a["scene"]["lights"] =
        json!([{"kind":"point","position":[1,0,2],"intensity":[10,20,30],"min_distance":0.001}]);
    a["options"]["ambient_irradiance"] = json!([1, 2, 3]);
    let p = [4., -2., 1.5, 1.];
    let out = joint_render(&a, one_plate(p)).unwrap();
    let weight = 2. / 5f64.powf(1.5);
    assert_eq!(out.stats.foreground_subsamples, 0);
    assert_eq!(out.stats.receiver_blocked_rays, 1);
    for j in 0..3 {
        close(out.picture.d[j], p[j] as f64 / (1. + 10. * weight), 2e-7);
    }
    // Same actual geometry moved past the finite source endpoint.
    a["scene"]["nodes"][0]["world"][2][3] = json!(1.);
    a["scene"]["nodes"][0]["world"][0][3] = json!(1.);
    let out = joint_render(&a, one_plate(p)).unwrap();
    assert_eq!(out.stats.receiver_blocked_rays, 0);
    assert_eq!(out.picture.d, p);

    // Restore the blocker between receiver and a real finite area emitter.
    // All four centroid connections intersect it. Independently integrate
    // their projected finite area/cosine/distance contribution.
    a["scene"]["nodes"][0]["world"][2][3] = json!(3.);
    a["scene"]["nodes"][0]["world"][0][3] = json!(0.);
    a["scene"]["lights"] = json!([]);
    a["options"]["area_lights"] = json!([{"center":[1,0,2],"normal":[0,0,1],"u_axis":[1,0,0],"half_size":[0.2,0.2],"radiance":[10,20,30],"samples_per_axis":2}]);
    let mut integral = 0.;
    for sx in [0.9f64, 1.1] {
        for sy in [-0.1f64, 0.1] {
            let r2 = sx * sx + sy * sy + 4.;
            integral += 0.04 * 4. / (r2 * r2);
        }
    }
    let out = joint_render(&a, one_plate(p)).unwrap();
    assert_eq!(out.stats.area_samples, 4);
    assert_eq!(out.stats.receiver_shadow_rays, 4);
    assert_eq!(out.stats.receiver_blocked_rays, 4);
    for j in 0..3 {
        close(out.picture.d[j], p[j] as f64 / (1. + 10. * integral), 2e-7);
    }
}

fn write_joint_plate(path: &str, width: usize, height: usize, rgba: [f32; 4]) {
    let mut attr = LayerAttributes::named("calibrated-plate");
    attr.white_luminance = Some(100.);
    attr.other.insert(
        Text::from("kimoAlphaMode"),
        AttributeValue::Text(Text::from("straight")),
    );
    let layer = Layer::new(
        (width, height),
        attr,
        Encoding::SMALL_FAST_LOSSLESS,
        SpecificChannels::rgba(|_: Vec2<usize>| (rgba[0], rgba[1], rgba[2], rgba[3])),
    );
    Image::from_layer(layer)
        .write()
        .non_parallel()
        .to_file(path)
        .unwrap();
}

#[test]
fn registered_composite_real_exr_atomic_and_strict_profile() {
    let dir = FixtureDir::new("registered-cg-plate");
    let input = dir.file("opaque.exr");
    let partial = dir.file("nonopaque.exr");
    let output = dir.file("joint.exr");
    let bad = dir.file("refused.exr");
    write_joint_plate(&input, 1, 1, [4., -2., 1.5, 1.]);
    write_joint_plate(&partial, 1, 1, [4., -2., 1.5, 0.999]);
    let mut a = joint_args();
    a["plate"] = json!({"path":input,"camera_registered":true,"alpha_mode":"straight"});
    a["path"] = json!(output);
    let mut ss = Session::new();
    let before = serde_json::to_vec(&ss.project).unwrap();
    let original = std::fs::read(&input).unwrap();
    let r = dispatch(&mut ss, "render_scene3d_registered_composite", &a).unwrap();
    assert_eq!(r["joint_before_resolve"], true);
    assert_eq!(r["stats"]["foreground_subsamples"], 2);
    let got = read_first_rgba_layer_from_file(
        &output,
        |_, _| vec![[0f32; 4]; 1],
        |p, _, (r, g, b, a): (f32, f32, f32, f32)| p[0] = [r, g, b, a],
    )
    .unwrap()
    .layer_data
    .channel_data
    .pixels;
    assert_eq!(
        got[0].as_slice(),
        joint_render(&a, one_plate([4., -2., 1.5, 1.]))
            .unwrap()
            .picture
            .d
            .as_slice()
    );
    let metadata = kimo_core::color::interchange::exr_info(&output).unwrap();
    assert_eq!(metadata["layers"][0]["matching_gamut_ids"], json!([3]));
    assert_eq!(metadata["layers"][0]["declared_white_luminance"], 100.);
    assert!(metadata["layers"][0]["channels"]
        .as_array()
        .unwrap()
        .iter()
        .all(|c| c["sample_type"] == "F32"));
    let saved = std::fs::read(&output).unwrap();
    assert!(dispatch(&mut ss, "render_scene3d_registered_composite", &a)
        .unwrap_err()
        .contains("output exists"));
    assert_eq!(std::fs::read(&output).unwrap(), saved);

    a["path"] = json!(bad);
    for (label, rejected) in [
        ("nonopaque", {
            let mut b = a.clone();
            b["plate"]["path"] = json!(partial);
            b
        }),
        ("unregistered", {
            let mut b = a.clone();
            b["plate"]["camera_registered"] = json!(false);
            b
        }),
        ("wrong association", {
            let mut b = a.clone();
            b["plate"]["alpha_mode"] = json!("associated");
            b
        }),
        ("wrong white", {
            let mut b = a.clone();
            b["reference_white_nits"] = json!(200);
            b
        }),
        ("raster mismatch", {
            let mut b = a.clone();
            b["width"] = json!(2);
            b
        }),
        ("receiver axes", {
            let mut b = a.clone();
            b["options"]["receiver"]["u_axis"] = json!([0, 0, 1]);
            b
        }),
        ("texture", {
            let mut b = a.clone();
            b["scene"]["materials"][0]["base"] =
                json!({"image":0,"wrap_s":"clamp","wrap_t":"clamp","linear":true});
            b
        }),
        ("transport", {
            let mut b = a.clone();
            b["transport"] = json!({"surfaces":[]});
            b
        }),
        ("lens", {
            let mut b = a.clone();
            b["options"]["lens"] = json!({"focus_distance":4,"aperture_radius":1,"samples":16});
            b
        }),
    ] {
        assert!(
            dispatch(&mut ss, "render_scene3d_registered_composite", &rejected).is_err(),
            "{label}"
        );
        assert!(!Path::new(&bad).exists(), "{label}");
    }
    // A valid bounded source raster, but declared light/sample work exceeds
    // the aggregate ray budget before generating geometry.
    let large = dir.file("large.exr");
    write_joint_plate(&large, 256, 256, [4., -2., 1.5, 1.]);
    a["width"] = json!(256);
    a["height"] = json!(256);
    a["plate"]["path"] = json!(large);
    a["options"]["area_lights"] = json!([{"center":[1,0,2],"normal":[0,0,1],"u_axis":[1,0,0],"half_size":[0.2,0.2],"radiance":[10,20,30],"samples_per_axis":32}]);
    let e = dispatch(&mut ss, "render_scene3d_registered_composite", &a).unwrap_err();
    assert!(e.contains("planned camera/light rays"), "{e}");
    assert!(!Path::new(&bad).exists());
    assert_eq!(std::fs::read(&input).unwrap(), original);
    assert_eq!(serde_json::to_vec(&ss.project).unwrap(), before);
    assert_eq!(
        std::fs::read_dir(Path::new(&bad).parent().unwrap())
            .unwrap()
            .count(),
        4
    );
}

#[test]
fn registered_composite_refuses_semantically_mismatched_flat_plate_headers() {
    let dir = FixtureDir::new("registered-cg-plate-metadata");
    let bad = dir.file("no-publish.exr");
    let mut a = joint_args();
    a["gamut_id"] = json!(0);
    a["path"] = json!(bad);
    let mut ss = Session::new();
    let before = serde_json::to_vec(&ss.project).unwrap();

    // All are valid flat FLOAT RGBA EXRs, and numeric pixels are opaque.
    // No false rejection from a corrupt compression or wrong raster.
    let mut near = LayerAttributes::named("registered-plate");
    near.near_clip_plane = Some(0.25);
    let mut fov = LayerAttributes::named("registered-plate");
    fov.horizontal_field_of_view = Some(75.);
    let mut far = LayerAttributes::named("registered-plate");
    far.far_clip_plane = Some(123.);
    let mut vfov = LayerAttributes::named("registered-plate");
    vfov.vertical_field_of_view = Some(45.);
    let mut state = LayerAttributes::named("registered-plate");
    state.deep_image_state = Some((1, 1));
    for (name, mut attributes, why) in [
        ("near", near, "unsupported embedded projection"),
        ("far", far, "unsupported embedded projection"),
        ("hfov", fov, "unsupported embedded projection"),
        ("vfov", vfov, "unsupported embedded projection"),
        ("deep-state", state, "unsupported embedded projection"),
        (
            "st-map",
            LayerAttributes::named("STMap"),
            "known utility or display-master",
        ),
        (
            "transfer",
            LayerAttributes::named("shadow-transfer"),
            "known utility or display-master",
        ),
        (
            "environment",
            LayerAttributes::named("environment-radiance"),
            "known utility or display-master",
        ),
        (
            "data",
            LayerAttributes::named("data-aov"),
            "known utility or display-master",
        ),
        (
            "display",
            LayerAttributes::named("display-linear-master"),
            "known utility or display-master",
        ),
    ] {
        attributes.white_luminance = Some(100.);
        let layer = Layer::new(
            (1, 1),
            attributes,
            Encoding::SMALL_FAST_LOSSLESS,
            SpecificChannels::rgba(|_: Vec2<usize>| (-0.0f32, -4f32, 8f32, 1f32)),
        );
        let src = dir.file(&format!("{name}.exr"));
        Image::from_layer(layer)
            .write()
            .non_parallel()
            .to_file(&src)
            .unwrap();
        a["plate"] = json!({"path":src,"camera_registered":true,"alpha_mode":"straight"});
        let previous = std::fs::read(&src).unwrap();
        let e = dispatch(&mut ss, "render_scene3d_registered_composite", &a).unwrap_err();
        assert!(e.contains(why), "{name}: {e}");
        assert!(!Path::new(&bad).exists());
        assert_eq!(std::fs::read(&src).unwrap(), previous);
    }
    // ASWF OpenEXR SDK 3.5.5 authored the complete seven-integer keyCode
    // attribute. The vendored writer cannot make that valid fixture itself.
    let sdk = include_bytes!("fixtures/exr/sdk-registered-composite-keycode.exr");
    let meta = exr::meta::MetaData::read_from_unbuffered(std::io::Cursor::new(sdk), true).unwrap();
    assert!(meta.headers[0].own_attributes.film_key_code.is_some());
    let src = dir.file("sdk-keycode.exr");
    std::fs::write(&src, sdk).unwrap();
    a["plate"] = json!({"path":src,"camera_registered":true,"alpha_mode":"straight"});
    let e = dispatch(&mut ss, "render_scene3d_registered_composite", &a).unwrap_err();
    assert!(e.contains("unsupported embedded projection"), "{e}");
    assert!(!Path::new(&bad).exists());
    assert_eq!(std::fs::read(&src).unwrap(), sdk);
    assert_eq!(serde_json::to_vec(&ss.project).unwrap(), before);
}

// W25 authored rational plate clock, actual shared CG/light visibility
// over shutter taps, one final FLOAT32 cast, verified native timeline replay.
fn shot_value(frame: i64, x: usize, y: usize) -> [f32; 4] {
    [
        2. + (frame - 101) as f32 * 0.25 + x as f32 * 0.125,
        -0.5 - y as f32 * 0.125,
        if x == 0 && y == 2 {
            -0.0
        } else {
            0.5 + x as f32 * 0.25
        },
        1.,
    ]
}
fn write_shot_sequence(
    folder: &Path,
    w: usize,
    h: usize,
    count: i64,
    make: impl Fn(i64, usize, usize) -> [f32; 4] + Sync,
) -> (Value, String) {
    std::fs::create_dir(folder).unwrap();
    let (p, white) = kimo_core::color::managed::chroma(0);
    let xy = |q: [f64; 2]| Vec2(q[0] as f32, q[1] as f32);
    let mut rows = vec![];
    for frame in 101..101 + count {
        let file = format!("frame_{frame:08}.exr");
        let path = folder.join(&file);
        let mut attr = LayerAttributes::named("reviewed-authored-plate");
        attr.white_luminance = Some(100.);
        attr.other.insert(
            Text::from("kimoAlphaMode"),
            AttributeValue::Text(Text::from("straight")),
        );
        attr.other.insert(
            Text::from("kimoPlateFrame"),
            AttributeValue::I32(frame as i32),
        );
        attr.other
            .insert(Text::from("kimoPlateRateNum"), AttributeValue::I32(24000));
        attr.other
            .insert(Text::from("kimoPlateRateDen"), AttributeValue::I32(1001));
        let layer = Layer::new(
            (w, h),
            attr,
            Encoding::SMALL_FAST_LOSSLESS,
            SpecificChannels::rgba(|p: Vec2<usize>| {
                let [r, g, b, a] = make(frame, p.x(), p.y());
                (r, g, b, a)
            }),
        );
        let mut im = Image::from_layer(layer);
        im.attributes.chromaticities = Some(exr::meta::attribute::Chromaticities {
            red: xy(p[0]),
            green: xy(p[1]),
            blue: xy(p[2]),
            white: xy(white),
        });
        im.write().non_parallel().to_file(&path).unwrap();
        let bytes = std::fs::read(&path).unwrap();
        rows.push(json!({"frame":frame,"file":file,"bytes":bytes.len(),"sha256":kimo_core::deps::sha256_hex(&bytes)}));
    }
    let m = json!({"schema":"kimo.verified-exr-sequence.1","width":w,"height":h,"first_frame":101,"rate":{"num":24000,"den":1001},"transfer":"scene_linear","gamut":0,"reference_white_nits":100.,"alpha":"straight","storage":"float32","frames":rows});
    let bytes = serde_json::to_vec(&m).unwrap();
    std::fs::write(folder.join("manifest.json"), &bytes).unwrap();
    (m, kimo_core::deps::sha256_hex(&bytes))
}
fn read_shot_frame(path: &Path) -> Vec<[f32; 4]> {
    let image = read_first_rgba_layer_from_file(
        path,
        |res, _| vec![[0f32; 4]; res.area()],
        |out, pos, (r, g, b, a): (f32, f32, f32, f32)| {
            // tests below use square 3x3 or 1x1 fixtures.
            let w = (out.len() as f64).sqrt() as usize;
            out[pos.y() * w + pos.x()] = [r, g, b, a];
        },
    )
    .unwrap();
    image.layer_data.channel_data.pixels
}
fn shot_args(folder: &Path, digest: &str, dest: &Path) -> Value {
    let mut a = joint_args();
    let v = |p: [f64; 3]| json!({"position":p,"normal":[0,0,-1],"uv":[0,0],"tangent":[1,0,0,-1]});
    a["scene"]["sources"][0]["stream"]["vertices"] = json!([
        v([-1.125, -0.75, 0.]),
        v([0.125, -0.75, 0.]),
        v([0.125, 0.75, 0.]),
        v([-1.125, 0.75, 0.])
    ]);
    a["scene"]["lights"] =
        json!([{"kind":"directional","travel_direction":[0.35,0,1],"radiance":[2,4,1]}]);
    let s = a["scene"].clone();
    let mut opts = a["options"].clone();
    opts["receiver"]["half_size"] = json!([3, 3]);
    opts["ambient_irradiance"] = json!([1, 2, 0.5]);
    let times = [100f64 * 1001. / 24000., 104f64 * 1001. / 24000.];
    json!({"scene":s,"options":opts,
        "animation":{
            "nodes":[{"node":0,"translation":{"times":times,"values":[[-0.2,0,2],[0.6,0,2]]}}],
            "camera":{"eye":{"times":times,"values":[[-0.177,0,0],[0.313,0,0]]}},
            "lights":[{"light":0,"radiance":{"times":times,"values":[[2,4,1],[6,1,3]]}}]
        },
        "plate_directory":folder,"manifest_sha256":digest,
        "registration":"per_frame_frozen_pinhole",
        "shutter":{"open_offset":-1,"close_offset":1,"denominator":2,"samples":4},
        "output_dir":dest})
}
fn analytic_shot(frame: i64, x: usize, y: usize) -> ([f32; 4], u64, u64) {
    let pi = std::f64::consts::PI;
    let mut sum = [0.; 3];
    let mut unchanged = [true; 3];
    let p = shot_value(frame, x, y);
    let mut hits = 0u64;
    let mut blocked = 0u64;
    let cam = -0.177 + 0.49 * (frame as f64 - 100.) / 4.;
    let l_len = (1. + 0.35f64.powi(2)).sqrt();
    let light = [-0.35 / l_len, 0., -1. / l_len];
    let nl = -light[2];
    let amb = [1., 2., 0.5];
    let inside = |x: f64, y: f64, tx: f64| x >= -1.125 + tx && x <= 0.125 + tx && y.abs() <= 0.75;
    for off in [-0.375, -0.125, 0.125, 0.375] {
        let f = (frame as f64 + off - 100.) / 4.;
        let tx = -0.2 + 0.8 * f;
        let radiance = [2. + 4. * f, 4. - 3. * f, 1. + 2. * f];
        for v in 0..2 {
            for u in 0..2 {
                let dx = (x as f64 + (u as f64 + 0.5) / 2. - 8.) / 16.;
                let dy = (y as f64 + (v as f64 + 0.5) / 2. - 8.) / 16.;
                if inside(cam + 2. * dx, 2. * dy, tx) {
                    hits += 1;
                    unchanged = [false; 3];
                    // Independent correlated Smith GGX from exact rectangle ray
                    // normal/view/light geometry. Camera stays at frame center.
                    let vlen = (1. + dx * dx + dy * dy).sqrt();
                    let view = [-dx / vlen, -dy / vlen, -1. / vlen];
                    let h: [f64; 3] = std::array::from_fn(|j| light[j] + view[j]);
                    let hl = (h.iter().map(|q| q * q).sum::<f64>()).sqrt();
                    let nh = -h[2] / hl;
                    let nv = -view[2];
                    let vh = (0..3).map(|j| view[j] * h[j] / hl).sum::<f64>();
                    let a2 = 0.5f64.powi(4);
                    let fd = 0.04 + 0.96 * (1. - vh).powi(5);
                    let d = a2 / (pi * (1. + nh * nh * (a2 - 1.)).powi(2));
                    let vis = 0.5
                        / (nl * (nv * nv * (1. - a2) + a2).sqrt()
                            + nv * (nl * nl * (1. - a2) + a2).sqrt());
                    let f = 0.5 * (1. - fd) / pi + fd * d * vis;
                    for j in 0..3 {
                        sum[j] += amb[j] * 0.5 / pi + radiance[j] * nl * f;
                    }
                } else if inside(cam + 4. * dx - 0.7, 4. * dy, tx) {
                    blocked += 1;
                    unchanged = [false; 3];
                    for j in 0..3 {
                        sum[j] += p[j] as f64 * amb[j] / (amb[j] + radiance[j] * nl);
                    }
                } else {
                    for j in 0..3 {
                        sum[j] += p[j] as f64;
                    }
                }
            }
        }
    }
    let mut out = p;
    for j in 0..3 {
        if !unchanged[j] {
            out[j] = (sum[j] / 16.) as f32;
        }
    }
    (out, hits, blocked)
}
#[test]
fn registered_animated_shot_exact_ntsc_camera_freeze_and_ingest_replay() {
    let d = FixtureDir::new("registered-animated-shot");
    let plates = Path::new(d.as_ref()).join("plates");
    let dest = Path::new(d.as_ref()).join("finished");
    let (manifest, digest) = write_shot_sequence(&plates, 16, 16, 3, shot_value);
    let a = shot_args(&plates, &digest, &dest);
    let mut s = Session::new();
    let original = serde_json::to_vec(&s.project).unwrap();
    let undo = s.undo.len();
    let r = dispatch(&mut s, "render_scene3d_registered_composite_sequence", &a).unwrap();
    assert_eq!(r["rate"], json!({"num":24000,"den":1001}));
    assert_eq!(r["samples_per_pixel"], 16);
    assert_eq!(r["frame_count"], 3);
    assert_eq!(serde_json::to_vec(&s.project).unwrap(), original);
    assert_eq!(s.undo.len(), undo);
    assert_eq!(std::fs::read_dir(&dest).unwrap().count(), 5);
    let stored: Value =
        serde_json::from_slice(&std::fs::read(dest.join("manifest.json")).unwrap()).unwrap();
    let provenance: Value =
        serde_json::from_slice(&std::fs::read(dest.join("provenance.json")).unwrap()).unwrap();
    assert_eq!(provenance["registration"], "per_frame_frozen_pinhole");
    // Compare the exact editable typed rails, not incidental JSON spelling
    // (omitted optional tracks serialize as null; integer literals as f64).
    let canonical_animation = |v: &Value| {
        let rails: kimo_core::threed::animate::Animation =
            serde_json::from_value(v.clone()).unwrap();
        serde_json::to_value(rails).unwrap()
    };
    assert_eq!(
        canonical_animation(&provenance["animation"]),
        canonical_animation(&a["animation"])
    );
    assert_eq!(stored["rate"], json!({"num":24000,"den":1001}));
    assert_eq!(stored["first_frame"], 101);
    let mut finished = Vec::new();
    for i in 0..3 {
        let frame = 101 + i as i64;
        let plan = &r["frame_plan"][i];
        assert_eq!(plan["frame"], frame);
        assert_eq!(plan["center_seconds"], (frame * 1001) as f64 / 24000.);
        for (j, off) in [-3, -1, 1, 3].iter().enumerate() {
            assert_eq!(
                plan["tap_times_seconds"][j],
                ((frame * 8 + off) * 1001) as f64 / (8. * 24000.)
            );
        }
        let path = dest.join(format!("frame_{frame:08}.exr"));
        let got = read_shot_frame(&path);
        let mut hits = 0;
        let mut blocked = 0;
        for y in 0..16 {
            for x in 0..16 {
                let (want, h, b) = analytic_shot(frame, x, y);
                hits += h;
                blocked += b;
                for c in 0..4 {
                    close(got[y * 16 + x][c], want[c] as f64, 2e-7);
                }
                if want
                    .iter()
                    .zip(shot_value(frame, x, y))
                    .all(|(v, p)| v.to_bits() == p.to_bits())
                {
                    assert_eq!(got[y * 16 + x].map(f32::to_bits), want.map(f32::to_bits));
                }
            }
        }
        assert_eq!(r["frame_stats"][i]["stats"]["foreground_subsamples"], hits);
        assert_eq!(
            r["frame_stats"][i]["stats"]["receiver_blocked_rays"],
            blocked
        );
        assert_eq!(hits, [1800, 1896, 1920][i]);
        assert_eq!(blocked, [204, 156, 132][i]);
        let bytes: Vec<u8> = got.iter().flatten().flat_map(|v| v.to_le_bytes()).collect();
        assert_eq!(
            r["package"]["frames"][i]["straight_rgba_f32le_sha256"],
            kimo_core::deps::sha256_hex(&bytes)
        );
        assert_eq!(
            manifest["frames"][i]["sha256"],
            kimo_core::deps::sha256_hex(
                &std::fs::read(plates.join(format!("frame_{frame:08}.exr"))).unwrap()
            )
        );
        finished.push(got.into_iter().flatten().collect::<Vec<f32>>());
    }
    let fps = 24000. / 1001.;
    dispatch(
        &mut s,
        "new_project",
        &json!({"fps":fps,"width":16,"height":16,"render_quality":"current"}),
    )
    .unwrap();
    dispatch(
        &mut s,
        "set_color_pipeline",
        &json!({"settings":{"enabled":true,"working_gamut":0,"input_gamut":0,"input_transfer":1}}),
    )
    .unwrap();
    let track = dispatch(&mut s, "add_track", &json!({})).unwrap()["track_id"]
        .as_str()
        .unwrap()
        .to_owned();
    let ingest=dispatch(&mut s,"ingest_verified_exr_sequence",&json!({"directory":dest,"manifest_sha256":r["package"]["manifest_sha256"],"track_id":track,"record_start_frame":7})).unwrap();
    for i in 0..3 {
        let tf = (7 + i) as f64 / fps;
        let row = &ingest["frames"][i];
        assert_eq!(row["source_frame"], 101 + i);
        assert_eq!(row["record_frame"], 7 + i);
        let id = row["clip_id"].as_str().unwrap();
        assert_eq!(s.project.find_clip(id).unwrap().start, tf);
        assert_eq!(
            row["decoded_straight_rgba_f32le_sha256"],
            r["package"]["frames"][i]["straight_rgba_f32le_sha256"]
        );
        kimo_core::render::prepare_at(&s.project, &mut s.cache, Some(tf)).unwrap();
        let raw = s.cache.frames_of(id).unwrap().get_float(0).unwrap();
        assert_eq!(
            raw.iter().map(|p| p.to_bits()).collect::<Vec<_>>(),
            finished[i].iter().map(|p| p.to_bits()).collect::<Vec<_>>()
        );
        assert_eq!(
            kimo_core::render::render_frame_opts(&s.project, tf, &s.cache, true)
                .unwrap()
                .d,
            finished[i]
        );
    }
}
#[test]
fn registered_animated_shot_raw_average_and_temporal_holdout_adversary() {
    let d = FixtureDir::new("registered-shot-rounding");
    let plates = d.as_ref().join("plates");
    let dest = d.as_ref().join("finished");
    let (_, digest) = write_shot_sequence(&plates, 1, 1, 1, |_, _, _| [1., 1., 1., 1.]);
    let mut a = shot_args(&plates, &digest, &dest);
    let v = |p: [f64; 3]| json!({"position":p,"normal":[0,0,-1],"uv":[0,0],"tangent":[1,0,0,-1]});
    a["scene"]["sources"][0]["stream"]["vertices"] = json!([
        v([-1., -1., 0.]),
        v([1., -1., 0.]),
        v([1., 1., 0.]),
        v([-1., 1., 0.])
    ]);
    a["scene"]["lights"] = json!([]);
    a["options"]["receiver"]["center"] = json!([0, 0, 4]);
    a["options"]["pixel_grid"] = json!(1);
    let eps = f32::EPSILON as f64;
    let cg = 1. + 1.25 * eps;
    a["options"]["ambient_irradiance"] = json!([
        cg * 2. * std::f64::consts::PI,
        cg * 2. * std::f64::consts::PI,
        cg * 2. * std::f64::consts::PI
    ]);
    // The first tap sees lit foreground z2; the second sees plate held out
    // by the nearer real receiver z4 while the identical quad moves to z6.
    let t = [
        (101 * 4 - 1) as f64 * 1001. / (4. * 24000.),
        (101 * 4 + 1) as f64 * 1001. / (4. * 24000.),
    ];
    a["animation"] =
        json!({"nodes":[{"node":0,"translation":{"times":t,"values":[[0,0,2],[0,0,6]]}}]});
    a["shutter"]["samples"] = json!(2);
    let mut s = Session::new();
    let r = dispatch(&mut s, "render_scene3d_registered_composite_sequence", &a).unwrap();
    let got = read_shot_frame(&dest.join("frame_00000101.exr"))[0];
    let exact = ((cg + 1.) / 2.) as f32;
    let wrong = ((cg as f32 as f64 + 1.) / 2.) as f32;
    assert_eq!(exact.to_bits(), 0x3f800001);
    assert_eq!(wrong.to_bits(), 0x3f800000);
    assert_eq!(got, [exact, exact, exact, 1.]);
    assert_eq!(
        r["frame_stats"][0]["stats"]["receiver_holdout_subsamples"],
        1
    );
    assert_eq!(r["frame_stats"][0]["stats"]["foreground_subsamples"], 1);
}
#[test]
fn registered_shot_fail_closed_same_stat_source_and_private_stage() {
    let d = FixtureDir::new("registered-shot-refuse");
    let plates = d.as_ref().join("plates");
    let dest = d.as_ref().join("none");
    let (_, digest) = write_shot_sequence(&plates, 3, 3, 3, shot_value);
    let source = plates.join("frame_00000103.exr");
    let original = std::fs::read(&source).unwrap();
    let old = std::fs::metadata(&source).unwrap().modified().unwrap();
    let mut altered = original.clone();
    let last = altered.len() - 1;
    altered[last] ^= 1;
    std::fs::write(&source, &altered).unwrap();
    std::fs::OpenOptions::new()
        .write(true)
        .open(&source)
        .unwrap()
        .set_times(std::fs::FileTimes::new().set_modified(old))
        .unwrap();
    let a = shot_args(&plates, &digest, &dest);
    let mut s = Session::new();
    let before = serde_json::to_vec(&s.project).unwrap();
    let e = dispatch(&mut s, "render_scene3d_registered_composite_sequence", &a).unwrap_err();
    assert!(e.contains("SHA256"), "{e}");
    assert!(!dest.exists());
    assert_eq!(
        std::fs::read_dir(d.as_ref()).unwrap().count(),
        1,
        "private partial stage removed"
    );
    assert_eq!(std::fs::read(&source).unwrap(), altered);
    assert_eq!(serde_json::to_vec(&s.project).unwrap(), before);
    std::fs::write(&source, &original).unwrap();
    for bad in [
        {
            let mut b = a.clone();
            b["registration"] = json!("camera-motion-reconstruction");
            b
        },
        {
            let mut b = a.clone();
            b["shutter"]["samples"] = json!(1);
            b
        },
        {
            let mut b = a.clone();
            b["manifest_sha256"] = json!("0".repeat(64));
            b
        },
        {
            let mut b = a.clone();
            b["options"]["lens"] = json!({});
            b
        },
    ] {
        assert!(dispatch(&mut s, "render_scene3d_registered_composite_sequence", &bad).is_err());
        assert!(!dest.exists());
    }
    assert_eq!(std::fs::read_dir(d.as_ref()).unwrap().count(), 1);
}

// W27 actual joint textured GGX, sampled moving geometry and opaque receiver.
fn reviewed_texture16(
    path: &Path,
    w: u32,
    h: u32,
    rgb: &[u16],
    domain: Value,
    transform: Value,
) -> Value {
    use tiff::encoder::{colortype::RGB16, TiffEncoder};
    let mut writer = TiffEncoder::new(std::fs::File::create(path).unwrap()).unwrap();
    writer.write_image::<RGB16>(w, h, rgb).unwrap();
    let bytes = std::fs::read(path).unwrap();
    json!({"source_path":path,"bytes":bytes.len(),"sha256":kimo_core::deps::sha256_hex(&bytes),
        "domain":domain,"transform":transform})
}

fn textured_shot_args(folder: &Path, digest: &str, dest: &Path, root: &Path) -> Value {
    let mut a = shot_args(folder, digest, dest);
    let uv = [[0., 0.], [1., 0.], [1., 1.], [0., 1.]];
    for (v, st) in a["scene"]["sources"][0]["stream"]["vertices"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .zip(uv)
    {
        v["uv"] = json!(st);
    }
    let color = reviewed_texture16(
        &root.join("color.tiff"),
        2,
        1,
        &[32768, 16384, 49152, 53248, 40960, 12288],
        json!({"kind":"color","gamut_id":0,"transfer":"srgb"}),
        json!({"offset":[1,0],"scale":[-1,1],"rotation_deg":0}),
    );
    let orm = reviewed_texture16(
        &root.join("orm.tiff"),
        1,
        1,
        &[32768, 49152, 16384],
        json!({"kind":"data"}),
        json!({}),
    );
    let normal = reviewed_texture16(
        &root.join("normal.tiff"),
        1,
        1,
        &[43000, 24000, 60000],
        json!({"kind":"data"}),
        json!({"scale":[-1,1],"rotation_deg":90}),
    );
    let slot = |i| json!({"image":i,"wrap_s":"clamp","wrap_t":"clamp","linear":true});
    let m = &mut a["scene"]["materials"][0];
    m["albedo"] = json!([0.75, 0.55, 0.35]);
    m["metallic"] = json!(0.6);
    m["roughness"] = json!(0.57);
    m["ao_strength"] = json!(0.5);
    m["normal_scale"] = json!(0.8);
    m["base"] = slot(0);
    m["metal_rough"] = slot(1);
    m["occlusion"] = slot(1);
    m["normal"] = slot(2);
    a["reviewed_textures"] = json!([color, orm, normal]);
    a["normal_tangent_contract"] = json!("authored_native_uv_tangent_frame");
    a
}

fn analytic_textured_shot(frame: i64, x: usize, y: usize) -> ([f32; 4], u64, u64) {
    let pi = std::f64::consts::PI;
    let data = |v: u16| f64::from((v as f64 / 65535.) as f32);
    let srgb = |v: u16| {
        let v = v as f64 / 65535.;
        f64::from(
            (if v <= 0.04045 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }) as f32,
        )
    };
    let normalize = |v: [f64; 3]| {
        let n = v.iter().map(|v| v * v).sum::<f64>().sqrt();
        v.map(|x| x / n)
    };
    let dot = |a: [f64; 3], b: [f64; 3]| (0..3).map(|j| a[j] * b[j]).sum::<f64>();
    // Explicit 90-degree, reflected UV pullback of normal XY; native T=+X,
    // B=+Y (handedness -1), N=-Z. No engine texture or BRDF code called.
    let n = normalize([
        -(2. * data(24000) - 1.) * 0.8,
        -(2. * data(43000) - 1.) * 0.8,
        -(2. * data(60000) - 1.),
    ]);
    let metal = 0.6 * data(16384);
    let rough = 0.57 * data(49152);
    let ao = 1. + 0.5 * (data(32768) - 1.);
    let a2 = rough.powi(4);
    let albedo_factor = [0.75, 0.55, 0.35];
    let lo = [32768, 16384, 49152].map(srgb);
    let hi = [53248, 40960, 12288].map(srgb);
    let p = shot_value(frame, x, y);
    let mut sum = [0.; 3];
    let mut untouched = [true; 3];
    let mut hits = 0;
    let mut blocked = 0;
    let cam = -0.177 + 0.49 * (frame as f64 - 100.) / 4.;
    let light = normalize([-0.35, 0., -1.]);
    let nl_receiver = -light[2];
    let amb = [1., 2., 0.5];
    let inside = |x: f64, y: f64, tx: f64| x >= -1.125 + tx && x <= 0.125 + tx && y.abs() <= 0.75;
    for off in [-0.375, -0.125, 0.125, 0.375] {
        let f = (frame as f64 + off - 100.) / 4.;
        let tx = -0.2 + 0.8 * f;
        let rgb = [2. + 4. * f, 4. - 3. * f, 1. + 2. * f];
        for v in 0..2 {
            for u in 0..2 {
                let dx = (x as f64 + (u as f64 + 0.5) / 2. - 8.) / 16.;
                let dy = (y as f64 + (v as f64 + 0.5) / 2. - 8.) / 16.;
                if inside(cam + 2. * dx, 2. * dy, tx) {
                    hits += 1;
                    untouched = [false; 3];
                    // Actual sample footprint is <1 base texel, so no mip
                    // selection ambiguity. Reversed U, exact 2x1 bilinear
                    // clamp and source sRGB decode before interpolation.
                    let u = 1. - (cam + 2. * dx - tx + 1.125) / 1.25;
                    let t = (u * 2. - 0.5).clamp(0., 1.);
                    let albedo: [f64; 3] =
                        std::array::from_fn(|j| albedo_factor[j] * (lo[j] * (1. - t) + hi[j] * t));
                    let view = normalize([-dx, -dy, -1.]);
                    let h = normalize(std::array::from_fn(|j| light[j] + view[j]));
                    let nl = dot(n, light).max(0.);
                    let nv = dot(n, view).max(0.);
                    let nh = dot(n, h).max(0.);
                    let vh = dot(view, h).clamp(0., 1.);
                    let d = a2 / (pi * (1. + nh * nh * (a2 - 1.)).powi(2));
                    let vis = 0.5
                        / (nl * (nv * nv * (1. - a2) + a2).sqrt()
                            + nv * (nl * nl * (1. - a2) + a2).sqrt());
                    for j in 0..3 {
                        let f0 = 0.04 * (1. - metal) + albedo[j] * metal;
                        let fr = f0 + (1. - f0) * (1. - vh).powi(5);
                        sum[j] += amb[j] * albedo[j] * (1. - metal) * ao / pi
                            + rgb[j]
                                * nl
                                * ((1. - metal) * (1. - fr) * albedo[j] / pi + fr * d * vis);
                    }
                } else if inside(cam + 4. * dx - 0.7, 4. * dy, tx) {
                    blocked += 1;
                    untouched = [false; 3];
                    for j in 0..3 {
                        sum[j] += p[j] as f64 * amb[j] / (amb[j] + rgb[j] * nl_receiver);
                    }
                } else {
                    for j in 0..3 {
                        sum[j] += p[j] as f64;
                    }
                }
            }
        }
    }
    let mut out = p;
    for j in 0..3 {
        if !untouched[j] {
            out[j] = (sum[j] / 16.) as f32;
        }
    }
    (out, hits, blocked)
}

#[test]
fn reviewed_textured_registered_shot_matches_analytic_material_geometry_and_timeline() {
    let d = FixtureDir::new("textured-registered-shot");
    let root = Path::new(d.as_ref());
    let plates = root.join("plates");
    let dest = root.join("finished");
    let (_, digest) = write_shot_sequence(&plates, 16, 16, 3, shot_value);
    let a = textured_shot_args(&plates, &digest, &dest, root);
    let mut s = Session::new();
    let before = serde_json::to_vec(&s.project).unwrap();
    let r = dispatch(&mut s, "render_scene3d_registered_composite_sequence", &a).unwrap();
    assert_eq!(serde_json::to_vec(&s.project).unwrap(), before);
    assert_eq!(r["texture_stats"]["prepared_once_per_shot"], true);
    assert_eq!(r["texture_stats"]["texture_count"], 3);
    assert_eq!(r["texture_stats"]["texture_mip_bytes"], 60);
    assert_eq!(
        r["texture_stats"]["planned_texture_fetches"],
        3 * 16 * 16 * 16 * 32
    );
    assert_eq!(
        r["texture_stats"]["charged_texture_fetches"],
        (1800 + 1896 + 1920) * 32
    );
    assert_eq!(std::fs::read_dir(&dest).unwrap().count(), 5);
    let p: Value =
        serde_json::from_slice(&std::fs::read(dest.join("provenance.json")).unwrap()).unwrap();
    assert_eq!(
        p["reviewed_textures"][0]["source_path"],
        a["reviewed_textures"][0]["source_path"]
    );
    assert_eq!(
        p["reviewed_textures"][0]["sha256"],
        a["reviewed_textures"][0]["sha256"]
    );
    assert!(p.to_string().find("reviewed-material-textures").is_none());
    let mut pixels = vec![];
    for i in 0..3 {
        let frame = 101 + i as i64;
        let got = read_shot_frame(&dest.join(format!("frame_{frame:08}.exr")));
        let mut hits = 0;
        let mut blocked = 0;
        for y in 0..16 {
            for x in 0..16 {
                let (want, h, b) = analytic_textured_shot(frame, x, y);
                hits += h;
                blocked += b;
                let px = got[y * 16 + x];
                for c in 0..4 {
                    close(px[c], want[c] as f64, 4e-7);
                }
                if want
                    .iter()
                    .zip(shot_value(frame, x, y))
                    .all(|(v, p)| v.to_bits() == p.to_bits())
                {
                    assert_eq!(px.map(f32::to_bits), want.map(f32::to_bits));
                }
            }
        }
        assert_eq!(r["frame_stats"][i]["stats"]["textured_subsamples"], hits);
        assert_eq!(
            r["frame_stats"][i]["stats"]["validated_normal_chart_triangles"],
            8
        );
        assert_eq!(
            r["frame_stats"][i]["stats"]["receiver_blocked_rays"],
            blocked
        );
        assert_eq!(
            r["frame_stats"][i]["stats"]["charged_texture_fetches"],
            hits * 32
        );
        pixels.push(got.into_iter().flatten().collect::<Vec<f32>>());
    }
    let fps = 24000. / 1001.;
    dispatch(
        &mut s,
        "new_project",
        &json!({"fps":fps,"width":16,"height":16,"render_quality":"current"}),
    )
    .unwrap();
    dispatch(
        &mut s,
        "set_color_pipeline",
        &json!({"settings":{"enabled":true,"working_gamut":0,"input_gamut":0,"input_transfer":1}}),
    )
    .unwrap();
    let track = dispatch(&mut s, "add_track", &json!({})).unwrap()["track_id"]
        .as_str()
        .unwrap()
        .to_owned();
    dispatch(&mut s,"ingest_verified_exr_sequence",&json!({"directory":dest,"manifest_sha256":r["package"]["manifest_sha256"],"track_id":track,"record_start_frame":7})).unwrap();
    for (i, want) in pixels.iter().enumerate() {
        let t = (7 + i) as f64 / fps;
        kimo_core::render::prepare_at(&s.project, &mut s.cache, Some(t)).unwrap();
        let got = kimo_core::render::render_frame_opts(&s.project, t, &s.cache, true)
            .unwrap()
            .d;
        assert_eq!(
            got.iter().map(|v| v.to_bits()).collect::<Vec<_>>(),
            want.iter().map(|v| v.to_bits()).collect::<Vec<_>>()
        );
    }
}

#[test]
fn reviewed_textured_registered_shot_refuses_unbound_domain_sha_and_normal_basis() {
    let d = FixtureDir::new("textured-shot-refuse");
    let root = Path::new(d.as_ref());
    let plates = root.join("plates");
    let dest = root.join("none");
    let (_, digest) = write_shot_sequence(&plates, 16, 16, 1, shot_value);
    let a = textured_shot_args(&plates, &digest, &dest, root);
    let mut s = Session::new();
    let before = serde_json::to_vec(&s.project).unwrap();
    let n = std::fs::read_dir(root).unwrap().count();
    for (pointer, v, why) in [
        (
            "/reviewed_textures/0/sha256",
            json!("0".repeat(64)),
            "SHA256",
        ),
        (
            "/reviewed_textures/0/domain",
            json!({"kind":"data"}),
            "color only for base",
        ),
        (
            "/scene/materials/0/base/image",
            json!(8),
            "image index missing",
        ),
        ("/scene/materials/0/normal", Value::Null, "all bind"),
        (
            "/normal_tangent_contract",
            Value::Null,
            "authored_native_uv_tangent_frame",
        ),
        (
            "/scene/sources/0/stream/vertices/0/tangent",
            json!([0, 1, 0, -1]),
            "authored tangent disagrees",
        ),
    ] {
        let mut b = a.clone();
        if pointer == "/normal_tangent_contract" {
            b.as_object_mut().unwrap().remove("normal_tangent_contract");
        } else {
            *b.pointer_mut(pointer).unwrap() = v;
        }
        let e = dispatch(&mut s, "render_scene3d_registered_composite_sequence", &b).unwrap_err();
        assert!(e.contains(why), "{pointer}: {e}");
        assert!(!dest.exists());
        assert_eq!(std::fs::read_dir(root).unwrap().count(), n);
        assert_eq!(serde_json::to_vec(&s.project).unwrap(), before);
    }
}

// A true geometric hole at the camera UV can still be crossed by a
// different solid UV on a physical light segment through the same card.
#[test]
fn reviewed_cutout_camera_hole_does_not_erase_actual_receiver_or_foreground_shadow() {
    let d = FixtureDir::new("geometric-cutout-visibility");
    let root = Path::new(d.as_ref());
    let plates = root.join("plates");
    let (_, digest) = write_shot_sequence(&plates, 1, 1, 1, |_, _, _| [1.; 4]);
    let dest = root.join("receiver-shadow");
    let mut a = shot_args(&plates, &digest, &dest);
    let vertex = |p: [f64; 3], uv: [f64; 2]| json!({"position":p,"normal":[0,0,-1],"uv":uv,"tangent":[1,0,0,-1]});
    a["scene"]["sources"][0]["stream"]["vertices"] = json!([
        vertex([-1., -1., 0.], [0., 0.]),
        vertex([1., -1., 0.], [1., 0.]),
        vertex([1., 1., 0.], [1., 1.]),
        vertex([-1., 1., 0.], [0., 1.])
    ]);
    a["scene"]["materials"][0]["double_sided"] = json!(true);
    a["scene"]["lights"] = json!([{"kind":"directional","travel_direction":[0.25,0,1],
        "radiance":vec![1.0625f64.sqrt();3]}]);
    a["animation"] = json!({});
    a["options"]["ambient_irradiance"] = json!(vec![1.; 3]);
    a["options"]["pixel_grid"] = json!(1);
    a["shutter"] = json!({"open_offset":0,"close_offset":0,"denominator":1,"samples":1});
    let map = reviewed_texture16(
        &root.join("mask.tiff"),
        2,
        1,
        &[65535, 65535, 65535, 0, 0, 0],
        json!({"kind":"data"}),
        json!({}),
    );
    a["reviewed_textures"] = json!([map]);
    a["cutout_materials"] = json!([{"material":0,"slot":{"image":0,"wrap_s":"clamp","wrap_t":"clamp","linear":true},"cutoff":0.6}]);
    let mut s = Session::new();
    let before = serde_json::to_vec(&s.project).unwrap();
    let r = dispatch(&mut s, "render_scene3d_registered_composite_sequence", &a).unwrap();
    let st = &r["frame_stats"][0]["stats"];
    assert_eq!(st["foreground_subsamples"], 0);
    assert_eq!(st["receiver_blocked_rays"], 1);
    assert!(st["cutout"]["primary"]["holes"].as_u64().unwrap() > 0);
    assert_eq!(
        read_shot_frame(&dest.join("frame_00000101.exr"))[0],
        [0.5, 0.5, 0.5, 1.]
    );
    // Same rejected primary intersection leaves a deeper actual CGI surface.
    // Its shadow ray reaches the card at x=-0.25 (raw mask=0.75).
    let deeper = root.join("foreground-shadow");
    a["output_dir"] = json!(deeper);
    let mut rear = a["scene"]["materials"][0].clone();
    rear["double_sided"] = json!(false);
    a["scene"]["materials"].as_array_mut().unwrap().push(rear);
    a["scene"]["nodes"]
        .as_array_mut()
        .unwrap()
        .push(json!({"source":0,"material":1,
        "world":[[1,0,0,0],[0,1,0,0],[0,0,1,3],[0,0,0,1]]}));
    let r = dispatch(&mut s, "render_scene3d_registered_composite_sequence", &a).unwrap();
    let st = &r["frame_stats"][0]["stats"];
    assert_eq!(st["foreground_subsamples"], 1);
    assert_eq!(st["foreground_blocked_rays"], 1);
    let pixel = read_shot_frame(&deeper.join("frame_00000101.exr"))[0];
    assert_eq!(
        pixel,
        [
            (0.5 / std::f64::consts::PI) as f32,
            (0.5 / std::f64::consts::PI) as f32,
            (0.5 / std::f64::consts::PI) as f32,
            1.
        ]
    );
    assert_eq!(serde_json::to_vec(&s.project).unwrap(), before);
    // A material with an omitted authored chart must refuse even when its
    // masked instance is deliberately far outside the camera frustum.
    a["output_dir"] = json!(root.join("refused"));
    a["scene"]["nodes"][0]["world"][0][3] = json!(1000);
    for v in a["scene"]["sources"][0]["stream"]["vertices"]
        .as_array_mut()
        .unwrap()
    {
        v["uv"] = json!([0, 0]);
    }
    let e = dispatch(&mut s, "render_scene3d_registered_composite_sequence", &a).unwrap_err();
    assert!(e.contains("nondegenerate authored UV"), "{e}");
    assert!(!root.join("refused").exists());
}
