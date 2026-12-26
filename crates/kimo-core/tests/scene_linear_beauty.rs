//! Real source geometry, direct-light numerical oracles and EXR transfer.
use exr::prelude::*;
use kimo_core::{
    commands::{dispatch, Session},
    threed::{
        scene::Scene,
        scene_beauty::{self, Options, Output},
    },
};
use serde_json::{json, Value};
#[path = "support/fixture_temp.rs"]
mod fixture_temp;
use fixture_temp::FixtureDir;
const N: usize = 33;
fn quad(x0: f64, x1: f64, y0: f64, y1: f64) -> Value {
    let v = |p: [f64; 3]| json!({"position":p,"normal":[0,0,-1],"uv":[0,0],"tangent":[1,0,0,-1]});
    json!({"kind":"stream","stream":{"vertices":[v([x0,y0,0.]),v([x1,y0,0.]),v([x1,y1,0.]),v([x0,y1,0.])],"indices":[[0,2,1],[0,3,2]]}})
}
fn node(src: usize, mat: usize, x: f64, z: f64) -> Value {
    json!({"source":src,"material":mat,"world":[[1,0,0,x],[0,1,0,0],[0,0,1,z],[0,0,0,1]]})
}
fn mat(albedo: [f64; 3], m: f64, r: f64) -> Value {
    json!({"albedo":albedo,"metallic":m,"roughness":r,"base":null,"metal_rough":null,"occlusion":null,"normal":null,"ao_strength":1,"normal_scale":1,"double_sided":false})
}
fn args() -> Value {
    json!({"scene":{"sources":[quad(-10.,10.,-10.,10.)],"nodes":[node(0,0,0.,4.)],"materials":[mat([0.6,0.3,0.1],0.5,0.3)],
        "camera":{"eye":[0,0,0],"pan":0,"tilt":0,"roll":0,"sensor_height":1,"focal_length":1,"near":0.1},
        "lights":[{"kind":"directional","travel_direction":[0,0,1],"radiance":[100,50,25]}]},
        "options":{"ambient_irradiance":[0,0,0],"pixel_grid":1},"width":N,"height":N,"gamut_id":3,"reference_white_nits":100})
}
fn render(a: &Value) -> Output {
    let s: Scene = serde_json::from_value(a["scene"].clone()).unwrap();
    let o: Options = serde_json::from_value(a["options"].clone()).unwrap();
    scene_beauty::render(
        &s,
        a["width"].as_u64().unwrap() as usize,
        a["height"].as_u64().unwrap() as usize,
        &o,
    )
    .unwrap()
}
fn px(f: &Output, x: usize, y: usize) -> [f32; 4] {
    let i = (y * f.width + x) * 4;
    f.associated_rgba[i..i + 4].try_into().unwrap()
}
fn center(f: &Output) -> [f32; 4] {
    px(f, N / 2, N / 2)
}
fn close(a: f32, b: f64, tol: f64) {
    assert!((a as f64 - b).abs() <= tol * b.abs().max(1.), "{a} vs {b}");
}

/// Independent coaxial GGX oracle from closed form BRDF, no renderer/BRDF helper.
#[test]
fn direct_hdr_beauty_exact_closed_form_and_no_planar_self_acne() {
    let a = args();
    let o = render(&a);
    let p = center(&o);
    let (albedo, radiance) = ([0.6, 0.3, 0.1], [100., 50., 25.]);
    let m = 0.5;
    let alpha = 0.09;
    let d = 1. / (std::f64::consts::PI * alpha * alpha);
    for c in 0..3 {
        let f0 = 0.04 * (1. - m) + m * albedo[c];
        let f = (1. - m) * (1. - f0) * albedo[c] / std::f64::consts::PI + f0 * d / 4.;
        close(p[c], radiance[c] * f, 1e-6);
    }
    assert!(p[0] > 300. && p[3] == 1.);
    assert_eq!(o.stats.covered_pixels, N * N);
    assert_eq!(o.stats.shadow_rays, (N * N) as u64);
    assert_eq!(
        o.stats.blocked_rays, 0,
        "no acne on adjacent planar triangles"
    );
    assert_eq!(o.associated_rgba, render(&a).associated_rgba);
}

#[test]
fn exact_nearest_tie_one_sided_and_mirrored_transforms() {
    let mut a = args();
    a["scene"]["lights"] = json!([]);
    a["options"]["ambient_irradiance"] = json!(vec![std::f64::consts::PI; 3]);
    a["scene"]["materials"] = json!([mat([0.8, 0.1, 0.2], 0., 0.5), mat([0.1, 0.7, 0.3], 0., 0.5)]);
    a["scene"]["nodes"] = json!([node(0, 0, 0., 4.), node(0, 1, 0., 3.)]);
    assert_eq!(center(&render(&a)), [0.1, 0.7, 0.3, 1.]);
    a["scene"]["nodes"][1]["world"][2][3] = json!(4);
    assert_eq!(
        center(&render(&a)),
        [0.8, 0.1, 0.2, 1.],
        "exact tie first draw"
    );
    a["scene"]["nodes"][0]["world"][0][0] = json!(-1);
    assert_eq!(
        center(&render(&a)),
        [0.8, 0.1, 0.2, 1.],
        "mirror preserves outward winding"
    );
    // Rotate first quad 180° around x, so its camera side is now the back.
    a["scene"]["nodes"][0]["world"] =
        json!([[1, 0, 0, 0], [0, -1, 0, 0], [0, 0, -1, 3], [0, 0, 0, 1]]);
    assert_eq!(center(&render(&a)), [0.1, 0.7, 0.3, 1.]);
    a["scene"]["materials"][0]["double_sided"] = json!(true);
    assert_eq!(
        center(&render(&a)),
        [0.8, 0.1, 0.2, 1.],
        "double-sided material flips oriented normals"
    );
}

#[test]
fn off_camera_occluder_casts_real_shadow_and_point_segment_ends_at_light() {
    let mut a = args();
    a["scene"]["sources"]
        .as_array_mut()
        .unwrap()
        .push(quad(-0.12, 0.12, -0.12, 0.12));
    a["scene"]["materials"][0] = mat([0.7, 0.4, 0.2], 0., 0.5);
    a["scene"]["lights"] =
        json!([{"kind":"directional","travel_direction":[-1,0,1],"radiance":[10,10,10]}]);
    let lit = center(&render(&a));
    assert!(lit[0] > 0. && lit[3] == 1.);
    a["scene"]["nodes"]
        .as_array_mut()
        .unwrap()
        .push(node(1, 0, 1., 3.));
    let shadow = render(&a);
    assert_eq!(center(&shadow), [0., 0., 0., 1.]);
    assert!(shadow.stats.blocked_rays > 0);
    a["scene"]["lights"] =
        json!([{"kind":"point","position":[2,0,2],"intensity":[10,10,10],"min_distance":0.01}]);
    assert_eq!(center(&render(&a)), [0., 0., 0., 1.]);
    a["scene"]["lights"][0]["position"] = json!([0.5, 0, 3.5]);
    let closer = center(&render(&a));
    assert!(closer[0] > 0. && closer[3] == 1.);
    // Moving emitter ahead of blocker must equal the no-blocker result.
    a["scene"]["nodes"].as_array_mut().unwrap().pop();
    assert_eq!(center(&render(&a)), closer);
}

/// Axisymmetric continuous angular integral (dense midpoint in cos(theta));
/// independent closed GGX formula, not the engine's ring/sectors or sample().
fn sun_reference(theta: f64, r: f64, m: f64, albedo: [f64; 3], radiance: [f64; 3]) -> [f64; 3] {
    let c = theta.to_radians().cos();
    let alpha = (r * r).max(0.001);
    let a2 = alpha * alpha;
    let mut sum = [0.; 3];
    let count = 65536;
    for i in 0..count {
        let nl = c + (1. - c) * (i as f64 + 0.5) / count as f64;
        let nh = ((1. + nl) / 2.).sqrt();
        let d = a2 / (std::f64::consts::PI * (nh * nh * (a2 - 1.) + 1.).powi(2));
        let vis = 0.5 / (nl + (nl * nl * (1. - a2) + a2).sqrt());
        for j in 0..3 {
            let f0 = 0.04 * (1. - m) + m * albedo[j];
            let f = f0 + (1. - f0) * (1. - nh).powi(5);
            sum[j] += ((1. - m) * (1. - f) * albedo[j] / std::f64::consts::PI + f * d * vis) * nl;
        }
    }
    std::array::from_fn(|j| sum[j] * 2. / (1. + c) / count as f64 * radiance[j])
}
#[test]
fn angular_sun_beauty_matches_dense_continuous_ggx_integral() {
    let mut a = args();
    a["scene"]["materials"][0] = mat([0.6, 0.3, 0.1], 0.5, 0.7);
    a["options"]["suns"] = json!([{"light":0,"angular_radius_deg":20,"samples":128}]);
    let p = center(&render(&a));
    let truth = sun_reference(20., 0.7, 0.5, [0.6, 0.3, 0.1], [100., 50., 25.]);
    for j in 0..3 {
        close(p[j], truth[j], 0.003);
    }
    assert_eq!(p[3], 1.);
}
#[test]
fn associated_pixel_coverage_exact_and_near_plane_clipping() {
    let mut a = args();
    a["scene"]["sources"][0] = quad(-10., 0., -10., 10.);
    a["scene"]["lights"] = json!([]);
    a["scene"]["materials"][0] = mat([0.8, 0.4, 0.2], 0., 0.5);
    a["options"]["ambient_irradiance"] = json!([
        std::f64::consts::PI,
        2. * std::f64::consts::PI,
        3. * std::f64::consts::PI
    ]);
    a["options"]["pixel_grid"] = json!(4);
    let o = render(&a);
    let p = center(&o);
    assert_eq!(p, [0.4, 0.4, 0.3, 0.5]);
    assert_eq!(px(&o, N / 2 - 1, N / 2), [0.8, 0.8, 0.6, 1.]);
    assert_eq!(px(&o, N / 2 + 1, N / 2), [0., 0., 0., 0.]);
    // Correct associated over white: Cg + (1-A)*Cb, never multiply Cg again.
    let composited = [p[0] + (1. - p[3]), p[1] + (1. - p[3]), p[2] + (1. - p[3])];
    for (g, e) in composited.into_iter().zip([0.9, 0.9, 0.8]) {
        close(g, e, 1e-6);
    }
    a["scene"]["camera"]["near"] = json!(4.1);
    let o = render(&a);
    assert!(o.associated_rgba.iter().all(|v| *v == 0.));
    assert_eq!(o.stats.covered_pixels, 0);
}
fn run(s: &mut Session, a: &Value) -> std::result::Result<Value, String> {
    dispatch(s, "render_scene3d_linear_beauty", a)
}
#[test]
fn full_float_associated_exr_roundtrip_and_atomic_rejections() {
    let d = FixtureDir::new("native-linear-beauty");
    let output = d.file("beauty.exr");
    let fail = d.file("rejected.exr");
    let mut a = args();
    a["path"] = json!(output);
    a["scene"]["sources"][0] = quad(-10., 0., -10., 10.);
    a["options"]["pixel_grid"] = json!(4);
    let direct = render(&a);
    let mut ss = Session::new();
    let before = serde_json::to_vec(&ss.project).unwrap();
    let r = run(&mut ss, &a).unwrap();
    assert_eq!(r["alpha_mode"], "associated");
    assert_eq!(r["tone_map"], false);
    let out = read_first_rgba_layer_from_file(
        &output,
        |size, _| vec![[0f32; 4]; size.area()],
        |p, pos, (r, g, b, a): (f32, f32, f32, f32)| p[pos.y() * N + pos.x()] = [r, g, b, a],
    )
    .unwrap()
    .layer_data
    .channel_data
    .pixels;
    for (i, p) in out.iter().enumerate() {
        for j in 0..4 {
            assert_eq!(p[j].to_bits(), direct.associated_rgba[i * 4 + j].to_bits());
        }
    }
    assert!(out[N * (N / 2) + N / 2][0] > 1.);
    assert_eq!(out[N * (N / 2) + N / 2][3], 0.5);
    let meta = kimo_core::color::interchange::exr_info(&output).unwrap();
    assert_eq!(meta["layers"][0]["matching_gamut_ids"], json!([3]));
    assert!(meta["layers"][0]["channels"]
        .as_array()
        .unwrap()
        .iter()
        .all(|ch| ch["sample_type"] == "F32"));
    assert_eq!(serde_json::to_vec(&ss.project).unwrap(), before);
    let saved = std::fs::read(&output).unwrap();
    assert!(run(&mut ss, &a).is_err());
    assert_eq!(std::fs::read(&output).unwrap(), saved);
    a["path"] = json!(fail);
    let mut b = a.clone();
    b["scene"]["materials"][0]["base"] =
        json!({"image":0,"wrap_s":"repeat","wrap_t":"repeat","linear":true});
    assert!(run(&mut ss, &b).is_err());
    b = a.clone();
    b["options"]["suns"] = json!([{"light":0,"angular_radius_deg":2,"samples":128}]);
    b["width"] = json!(4096);
    b["height"] = json!(4096);
    assert!(run(&mut ss, &b).is_err());
    b = a.clone();
    b["options"]["ambient_irradiance"] = json!([-1, 0, 0]);
    assert!(run(&mut ss, &b).is_err());
    // Explicitly inward normals on the front geometry may not silently shade.
    b = a.clone();
    for v in b["scene"]["sources"][0]["stream"]["vertices"]
        .as_array_mut()
        .unwrap()
    {
        v["normal"] = json!([0, 0, 1]);
    }
    assert!(run(&mut ss, &b).is_err());
    assert!(!std::path::Path::new(&fail).exists());
    assert_eq!(
        std::fs::read_dir(std::path::Path::new(&fail).parent().unwrap())
            .unwrap()
            .count(),
        1
    );
}
