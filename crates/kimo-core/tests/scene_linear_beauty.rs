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

// Independent continuous uniform circular aperture half-plane integral.
// For plane depth z and vertical edge E, intersection x = z*x_ray +
// (1-z/F)*lens_x. Its aperture-induced displacement is a uniform disk
// projection of radius R=abs(1-z/F)*r. Integrate the disk chord analytically.
fn lens_halfplane_oracle(x: usize, z: f64, edge: f64, focus: f64, radius: f64) -> f64 {
    let pinhole = z * ((x as f64 + 0.5 - N as f64 / 2.) / N as f64);
    let r = radius * (1. - z / focus).abs();
    if r == 0. {
        return if pinhole <= edge { 1. } else { 0. };
    }
    let u = (edge - pinhole) / r;
    if u <= -1. {
        0.
    } else if u >= 1. {
        1.
    } else {
        0.5 + (u.asin() + u * (1. - u * u).sqrt()) / std::f64::consts::PI
    }
}
fn lens_scene(z: f64) -> Value {
    let mut a = args();
    a["scene"]["lights"] = json!([]);
    a["scene"]["sources"] = json!([quad(-10., 0.13, -10., 10.), quad(-10., 10., -10., 10.)]);
    a["scene"]["materials"] = json!([mat([1., 0., 0.], 0., 0.5), mat([0., 1., 0.], 0., 0.5)]);
    a["scene"]["nodes"] = json!([node(0, 0, 0., z)]);
    a["options"] = json!({"ambient_irradiance":vec![std::f64::consts::PI;3],"pixel_grid":1,"lens":{"focus_distance":4.,"aperture_radius":0.8,"samples":256}});
    a
}
#[test]
fn lens_zero_is_exact_pinhole_focus_plane_is_exact_and_defocus_matches_circle_integral() {
    let a = args();
    let pinhole = render(&a);
    let mut zero = a.clone();
    zero["options"]["lens"] = json!({"focus_distance":4.,"aperture_radius":0.,"samples":1});
    let same = render(&zero);
    assert_eq!(pinhole.associated_rgba, same.associated_rgba);
    assert_eq!(pinhole.stats.primary_rays, same.stats.primary_rays);
    let focused = lens_scene(4.);
    let l = render(&focused);
    let mut p = focused.clone();
    p["options"].as_object_mut().unwrap().remove("lens");
    let p = render(&p);
    assert_eq!(
        l.associated_rgba, p.associated_rgba,
        "every lens ray at ideal focus plane lands at the original pinhole point"
    );
    assert_eq!(l.stats.aperture_samples, 256);
    assert_eq!(l.stats.primary_rays, (N * N * 256) as u64);
    for z in [2., 8.] {
        let a = lens_scene(z);
        let o = render(&a);
        let mut partial = 0;
        let mut max_error = 0f64;
        for x in 0..N {
            let p = px(&o, x, N / 2);
            let e = lens_halfplane_oracle(x, z, 0.13, 4., 0.8);
            max_error = max_error.max((p[3] as f64 - e).abs());
            assert_eq!(p[0], p[3]);
            assert_eq!(p[1], 0.);
            assert_eq!(p[2], 0.);
            if p[3] > 0. && p[3] < 1. {
                partial += 1;
            }
        }
        assert!(
            max_error < 0.015,
            "depth {z}: circular aperture quadrature oracle error {max_error}"
        );
        assert!(partial >= 6, "expected actual defocused foreground edge");
        assert_eq!(o.stats.primary_rays, (N * N * 256) as u64);
        assert_eq!(o.stats.shadow_rays, 0);
        assert_eq!(
            o.associated_rgba,
            render(&a).associated_rgba,
            "deterministic lens sampling"
        );
    }
}
#[test]
fn defocused_foreground_occludes_focused_or_far_background_per_ray_not_after_render_blur() {
    let mut a = lens_scene(2.);
    let only_near = render(&a);
    a["scene"]["nodes"] = json!([node(0, 0, 0., 2.), node(1, 1, 0., 4.)]);
    let mixed = render(&a);
    let mut partial = 0;
    for y in 0..N {
        for x in 0..N {
            let near = px(&only_near, x, y);
            let p = px(&mixed, x, y);
            assert_eq!(
                p,
                [near[3], 1. - near[3], 0., 1.],
                "actual foreground rays obscure the background (x{x}, y{y})"
            );
            if near[3] > 0. && near[3] < 1. {
                partial += 1;
            }
        }
    }
    assert!(partial > 0);
    assert_eq!(mixed.stats.covered_subsamples, (N * N * 256) as u64);
    // Near plane uses the existing camera-axis Z even with a finite aperture.
    a["scene"]["camera"]["near"] = json!(2.1);
    let clipped = render(&a);
    assert!(clipped
        .associated_rgba
        .chunks_exact(4)
        .all(|p| p == &[0., 1., 0., 1.]));
}
#[test]
fn lens_exr_metadata_and_ray_budget_reject_invalid_profile_without_publication() {
    let d = FixtureDir::new("native-thin-lens");
    let path = d.file("actual-lens.exr");
    let mut a = lens_scene(2.);
    a["options"]["lens"]["samples"] = json!(16);
    a["options"]["pixel_grid"] = json!(2);
    a["path"] = json!(path);
    let mut s = Session::new();
    let output = run(&mut s, &a).unwrap();
    assert_eq!(output["camera_model"], "thin_lens_uniform_disk");
    assert_eq!(output["stats"]["aperture_samples"], 16);
    assert_eq!(output["stats"]["primary_rays"], N * N * 4 * 16);
    let header = MetaData::read_from_file(&path, true).unwrap();
    let h = &header.headers[0];
    let attr = |name: &str| {
        h.own_attributes
            .other
            .get(&Text::from(name))
            .or_else(|| h.shared_attributes.other.get(&Text::from(name)))
            .unwrap()
    };
    assert_eq!(
        attr("kimoAlphaMode"),
        &AttributeValue::Text(Text::from("associated"))
    );
    assert_eq!(
        attr("kimoCameraModel"),
        &AttributeValue::Text(Text::from("thin_lens_uniform_disk"))
    );
    assert_eq!(
        attr("kimoFocusDistanceSceneUnits"),
        &AttributeValue::F64(4.)
    );
    assert_eq!(
        attr("kimoApertureRadiusSceneUnits"),
        &AttributeValue::F64(0.8)
    );
    assert_eq!(attr("kimoLensSamples"), &AttributeValue::I32(16));
    let exact = render(&a);
    let read = read_first_rgba_layer_from_file(
        &path,
        |d, _| vec![[0f32; 4]; d.area()],
        |p, pos, (r, g, b, a): (f32, f32, f32, f32)| p[pos.y() * N + pos.x()] = [r, g, b, a],
    )
    .unwrap()
    .layer_data
    .channel_data
    .pixels;
    for (i, p) in read.iter().enumerate() {
        for j in 0..4 {
            assert_eq!(p[j].to_bits(), exact.associated_rgba[i * 4 + j].to_bits());
        }
    }
    let absent = d.file("invalid.exr");
    a["path"] = json!(absent);
    for lens in [
        json!({"focus_distance":0.05,"aperture_radius":0.001,"samples":16}),
        json!({"focus_distance":4.,"aperture_radius":2.,"samples":16}),
        json!({"focus_distance":4.,"aperture_radius":0.8,"samples":5}),
        json!({"focus_distance":4.,"aperture_radius":0.,"samples":16}),
        json!({"focus_distance":4.,"aperture_radius":-0.1,"samples":4}),
    ] {
        a["options"]["lens"] = lens;
        let err = run(&mut s, &a).unwrap_err();
        assert!(err.contains("invalid_lens"), "{err}");
        assert!(!std::path::Path::new(&absent).exists());
    }
    // A physically nonzero aperture below world-coordinate ULP cannot
    // silently degenerate into a pinhole at extreme camera translation.
    a["scene"]["camera"]["eye"] = json!([1e8, 1e8, 1e8]);
    a["options"]["lens"] = json!({"focus_distance":4.,"aperture_radius":1e-10,"samples":16});
    let error = run(&mut s, &a).unwrap_err();
    assert!(error.contains("representable"), "{error}");
    assert!(!std::path::Path::new(&absent).exists());
    a["scene"]["camera"]["eye"] = json!([0, 0, 0]);
    a["options"]["lens"] = json!({"focus_distance":4.,"aperture_radius":0.8,"samples":256});
    a["width"] = json!(1024);
    a["height"] = json!(1024);
    a["options"]["pixel_grid"] = json!(4);
    assert!(run(&mut s, &a)
        .unwrap_err()
        .contains("planned camera/light rays"));
    assert!(!std::path::Path::new(&absent).exists());
    let original = std::fs::read(&path).unwrap();
    a["path"] = json!(path);
    assert!(run(&mut s, &a).is_err());
    assert_eq!(std::fs::read(&path).unwrap(), original);
}

fn rectangular_light(center: [f64; 3], normal: [f64; 3], half: [f64; 2], samples: usize) -> Value {
    json!({"center":center,"normal":normal,"u_axis":[1.,0.,0.],"half_size":half,"radiance":[50.,20.,10.],"samples_per_axis":samples})
}
/// Dense independent continuous direct-light GGX integral for a centered
/// one-sided rectangle and coaxial surface/eye. Kernel is projected solid
/// angle h²/r⁴, not center irradiance or a percentage shadow shortcut.
fn rectangular_ggx_reference() -> [f64; 3] {
    let n = 512usize;
    let (hx, hy, h) = (1.5, 0.75, 3.);
    let darea = 4. * hx * hy / (n * n) as f64;
    let albedo = [0.6f64, 0.3, 0.1];
    let metallic = 0.5;
    let rough = 0.6f64;
    let a2 = rough.powi(4);
    let radiance = [50., 20., 10.];
    let mut out = [0.; 3];
    for iy in 0..n {
        for ix in 0..n {
            let x = hx * (2. * (ix as f64 + 0.5) / n as f64 - 1.);
            let y = hy * (2. * (iy as f64 + 0.5) / n as f64 - 1.);
            let square = x * x + y * y + h * h;
            let nl = h / square.sqrt();
            let nh = ((1. + nl) / 2.).sqrt();
            let d = a2 / (std::f64::consts::PI * (nh * nh * (a2 - 1.) + 1.).powi(2));
            let vis = 0.5 / (nl + (nl * nl * (1. - a2) + a2).sqrt());
            for j in 0..3 {
                let f0 = 0.04 * (1. - metallic) + metallic * albedo[j];
                let f = f0 + (1. - f0) * (1. - nh).powi(5);
                let brdf =
                    (1. - metallic) * (1. - f) * albedo[j] / std::f64::consts::PI + f * d * vis;
                out[j] += brdf * radiance[j] * darea * nl * nl / square;
            }
        }
    }
    out
}
#[test]
fn finite_rectangular_emitter_real_ggx_matches_dense_integral_and_is_one_sided() {
    let mut a = args();
    a["width"] = json!(9);
    a["height"] = json!(9);
    a["scene"]["lights"] = json!([]);
    a["scene"]["materials"][0] = mat([0.6, 0.3, 0.1], 0.5, 0.6);
    a["options"]["area_lights"] = json!([rectangular_light(
        [0., 0., 1.],
        [0., 0., 1.],
        [1.5, 0.75],
        32
    )]);
    let f = render(&a);
    let p = px(&f, 4, 4);
    let truth = rectangular_ggx_reference();
    assert_eq!(p[3], 1.);
    assert_eq!(f.stats.area_samples, 1024);
    assert_eq!(f.stats.shadow_rays, 9 * 9 * 1024);
    for j in 0..3 {
        assert!(
            (p[j] as f64 - truth[j]).abs() / truth[j] < 0.0003,
            "{} vs {}",
            p[j],
            truth[j]
        );
    }
    // Explicit one-sided orientation, and no 'point intensity' reinterpretation.
    a["options"]["area_lights"][0]["normal"] = json!([0., 0., -1.]);
    let back = render(&a);
    assert_eq!(px(&back, 4, 4), [0., 0., 0., 1.]);
    assert_eq!(back.stats.shadow_rays, 0);
}
#[test]
fn area_softbox_visibility_is_actual_finite_segments_not_center_shadow_or_infinite_ray() {
    let mut a = args();
    a["width"] = json!(9);
    a["height"] = json!(9);
    a["scene"]["lights"] = json!([]);
    a["options"]["area_lights"] = json!([rectangular_light(
        [1.5, 0., 1.],
        [0., 0., 1.],
        [1., 0.75],
        16
    )]);
    let lit = px(&render(&a), 4, 4);
    assert!(lit[0] > 0. && lit[3] == 1.);
    a["scene"]["sources"]
        .as_array_mut()
        .unwrap()
        .push(quad(0.24, 1.26, -10., 10.));
    a["scene"]["nodes"]
        .as_array_mut()
        .unwrap()
        .push(node(1, 0, 0., 2.5));
    // Camera center ray at x=0 misses the blocker, but every light sample
    // from emitter x in [.5,2.5] crosses the finite blocker x∈[.25,1.25].
    let shadow = render(&a);
    assert_eq!(px(&shadow, 4, 4), [0., 0., 0., 1.]);
    assert!(shadow.stats.blocked_rays >= 256);
    a["scene"]["nodes"][1]["world"][2][3] = json!(0.5); // beyond emitter plane z=1
    let beyond = render(&a);
    assert_eq!(px(&beyond, 4, 4), lit);
}
#[test]
fn area_source_profile_rejects_near_field_bad_axes_aggregate_and_joint_lens_budget_atomically() {
    let d = FixtureDir::new("native-area-light");
    let path = d.file("invalid.exr");
    let mut a = args();
    a["path"] = json!(path);
    a["width"] = json!(9);
    a["height"] = json!(9);
    a["scene"]["lights"] = json!([]);
    let good = rectangular_light([0., 0., 1.], [0., 0., 1.], [1.5, 0.75], 32);
    let mut s = Session::new();
    let near = rectangular_light([0., 0., 3.99], [0., 0., 1.], [1.5, 0.75], 2);
    let mut bad = good.clone();
    bad["u_axis"] = json!([0., 0., 1.]);
    for light in [
        near,
        bad,
        rectangular_light([0., 0., 1.], [0., 0., 1.], [1.5, 0.75], 3),
    ] {
        a["options"]["area_lights"] = json!([light]);
        let err = run(&mut s, &a).unwrap_err();
        assert!(err.contains("invalid_area_light"), "{err}");
        assert!(!std::path::Path::new(&path).exists());
    }
    a["options"]["area_lights"] = json!(vec![good.clone(); 5]);
    assert!(run(&mut s, &a).unwrap_err().contains("4096"));
    assert!(!std::path::Path::new(&path).exists());
    a["options"]["area_lights"] = json!([good]);
    a["width"] = json!(64);
    a["height"] = json!(64);
    a["options"]["lens"] = json!({"focus_distance":4.,"aperture_radius":0.5,"samples":256});
    assert!(run(&mut s, &a)
        .unwrap_err()
        .contains("planned camera/light rays"));
    assert!(!std::path::Path::new(&path).exists());
}

/// Independent continuous spherical integral for a constant dome and coaxial
/// view. Does not use the engine's pixel grid, coordinate mapping or pbr::sample.
#[test]
fn native_hdri_exr_matches_dense_hemisphere_ggx_and_refuses_wrong_domain() {
    let dir = FixtureDir::new("hdr-dome-ggx");
    let src = dir.file("radiance.exr");
    let dst = dir.file("out.exr");
    write_rgb_file(&src, 14, 7, |_, _| (4.0f32, 2.0f32, 0.5f32)).unwrap();
    let mut a = args();
    a["width"] = json!(1);
    a["height"] = json!(1);
    a["path"] = json!(dst);
    a["scene"]["lights"] = json!([]);
    a["scene"]["materials"][0] = mat([0.6, 0.3, 0.1], 0.5, 0.7);
    a["environment"] = json!({"source_path":src,"projection":"cell_latlong_y_up",
        "rotation_degrees":0,"polar_bins":64});
    let mut ss = Session::new();
    let stats = run(&mut ss, &a).unwrap();
    assert_eq!(stats["stats"]["environment_samples"], 8192);
    assert_eq!(stats["stats"]["environment_shadow_rays"], 4096);
    let read = |path: &str| {
        read_first_rgba_layer_from_file(
            path,
            |_, _| [0f32; 4],
            |p, _, (r, g, b, a): (f32, f32, f32, f32)| *p = [r, g, b, a],
        )
        .unwrap()
        .layer_data
        .channel_data
        .pixels
    };
    let got = read(&dst);
    // sun_reference normalizes mean dome irradiance to unity at its axis;
    // a hemisphere of constant radiance carries pi times that irradiance.
    let truth = sun_reference(90., 0.7, 0.5, [0.6, 0.3, 0.1], [4., 2., 0.5])
        .map(|v| v * std::f64::consts::PI);
    for c in 0..3 {
        assert!(
            (got[c] as f64 / truth[c] - 1.).abs() < 0.002,
            "{got:?} vs {truth:?}"
        );
    }
    assert_eq!(got[3], 1.);
    let negative = dir.file("bad.exr");
    write_rgb_file(&negative, 4, 2, |_, _| (-0.125f32, 1f32, 2f32)).unwrap();
    let rejected = dir.file("rejected.exr");
    a["path"] = json!(rejected);
    a["environment"]["source_path"] = json!(negative);
    assert!(run(&mut ss, &a).unwrap_err().contains("nonnegative"));
    assert!(!std::path::Path::new(&rejected).exists());
    // A 2:1 perspective projection must not quietly become a dome.
    let camera = dir.file("camera.exr");
    let mut attrs = LayerAttributes::default();
    attrs.horizontal_field_of_view = Some(90.);
    Image::from_layer(Layer::new(
        (4, 2),
        attrs,
        Encoding::SMALL_FAST_LOSSLESS,
        SpecificChannels::rgb(|_: Vec2<usize>| (1f32, 1f32, 1f32)),
    ))
    .write()
    .non_parallel()
    .to_file(&camera)
    .unwrap();
    a["environment"]["source_path"] = json!(camera);
    assert!(run(&mut ss, &a)
        .unwrap_err()
        .contains("invalid_environment"));
    assert!(!std::path::Path::new(&rejected).exists());
    a["environment"]["source_path"] = json!(src);
    a["width"] = json!(512);
    a["height"] = json!(512);
    assert!(run(&mut ss, &a)
        .unwrap_err()
        .contains("planned camera/light rays"));
    assert!(!std::path::Path::new(&rejected).exists());
}

#[test]
fn native_hdri_rotation_and_real_geometry_shadow_no_fake_ambient() {
    let dir = FixtureDir::new("hdr-dome-shadow");
    let src = dir.file("small-emitter.exr");
    // Emission about +X,-Z, away from the primary camera ray.
    write_rgb_file(&src, 64, 32, |x, y| {
        if x == 39 && (y == 15 || y == 16) {
            (1200f32, 900f32, 400f32)
        } else {
            (0f32, 0f32, 0f32)
        }
    })
    .unwrap();
    let mut a = args();
    a["width"] = json!(1);
    a["height"] = json!(1);
    a["scene"]["lights"] = json!([]);
    a["environment"] = json!({"source_path":src,"projection":"cell_latlong_y_up",
        "rotation_degrees":0,"polar_bins":32});
    let mut ss = Session::new();
    let mut go = |a: &mut Value, name: &str| {
        let path = dir.file(name);
        a["path"] = json!(path);
        let stats = run(&mut ss, a).unwrap();
        let p = read_first_rgba_layer_from_file(
            path,
            |_, _| [0f32; 4],
            |p, _, (r, g, b, a): (f32, f32, f32, f32)| *p = [r, g, b, a],
        )
        .unwrap()
        .layer_data
        .channel_data
        .pixels;
        (stats, p)
    };
    let (before, lit) = go(&mut a, "lit.exr");
    assert!(lit[0] > 0. && lit[3] == 1.);
    assert_eq!(before["stats"]["environment_shadow_rays"], 2);
    a["environment"]["rotation_degrees"] = json!(180.);
    let (back, dark) = go(&mut a, "back.exr");
    assert_eq!(dark, [0., 0., 0., 1.]);
    assert_eq!(back["stats"]["environment_shadow_rays"], 0);
    a["environment"]["rotation_degrees"] = json!(0.);
    a["scene"]["sources"]
        .as_array_mut()
        .unwrap()
        .push(quad(-0.2, 0.2, -0.2, 0.2));
    // tan(7.5 * 2pi/64) = 0.906, blocker at z=3 cuts both directions.
    a["scene"]["nodes"]
        .as_array_mut()
        .unwrap()
        .push(node(1, 0, 0.91, 3.));
    let (shadow, blocked) = go(&mut a, "blocked.exr");
    assert_eq!(blocked, [0., 0., 0., 1.]);
    assert_eq!(shadow["stats"]["environment_blocked_rays"], 2);
}

fn mirror_fixture() -> Value {
    let mut a = args();
    let n = std::f64::consts::FRAC_1_SQRT_2;
    let mirror = |x: f64, y: f64| json!({"position":[x,y,x],"normal":[n,0.,-n],"uv":[0,0],"tangent":[n,0,n,-1]});
    // The center +Z camera ray reflects into +X. This plane intersects
    // z=4 at x=0, and its winding faces the pinhole.
    let mirror = json!({"kind":"stream","stream":{"vertices":[mirror(-0.5,-0.5),mirror(0.5,-0.5),mirror(0.5,0.5),mirror(-0.5,0.5)],
        "indices":[[0,2,1],[0,3,2]]}});
    let target = |z: f64, y: f64| json!({"position":[0.,y,z],"normal":[-1,0,0],"uv":[0,0],"tangent":[0,0,1,1]});
    let target = json!({"kind":"stream","stream":{"vertices":[target(-0.5,-0.5),target(0.5,-0.5),target(0.5,0.5),target(-0.5,0.5)],
        "indices":[[0,1,2],[0,2,3]]}});
    a["scene"]["sources"] = json!([mirror, target]);
    a["scene"]["nodes"] = json!([node(0, 0, 0., 4.), node(1, 1, 2., 4.)]);
    a["scene"]["materials"] = json!([
        mat([0.9, 0.2, 0.9], 0., 0.5),
        mat([0.6, 0.3, 0.1], 0.5, 0.7),
        mat([0., 0., 0.], 0., 0.5)
    ]);
    a["scene"]["camera"]["sensor_height"] = json!(0.2);
    a["scene"]["lights"] = json!([]);
    a["width"] = json!(1);
    a["height"] = json!(1);
    a["transport"] = json!({"surfaces":[{"kind":"ideal_mirror","material":0,"reflectance":[0.5,0.25,1.]},{"kind":"emission","material":1,"radiance":[8.,6.,1.]}]});
    a
}
fn read_one(path: &str) -> [f32; 4] {
    read_first_rgba_layer_from_file(
        path,
        |_, _| [0f32; 4],
        |p, _, (r, g, b, a): (f32, f32, f32, f32)| *p = [r, g, b, a],
    )
    .unwrap()
    .layer_data
    .channel_data
    .pixels
}
#[test]
fn ideal_mirror_true_off_camera_emission_nearest_occlusion_and_secondary_ggx() {
    let dir = FixtureDir::new("native-ideal-mirror");
    let mut a = mirror_fixture();
    let mut s = Session::new();
    let out = dir.file("emission.exr");
    a["path"] = json!(out);
    let r = run(&mut s, &a).unwrap();
    assert_eq!(read_one(&out), [4., 1.5, 1., 1.]);
    assert_eq!(r["stats"]["mirror_emissive_hits"], 1);
    assert_eq!(r["stats"]["primary_emissive_hits"], 0);
    // Add a nearer black ordinary plane: reflection must NOT see through it.
    a["scene"]["nodes"]
        .as_array_mut()
        .unwrap()
        .push(node(1, 2, 1., 4.));
    let out = dir.file("occluded.exr");
    a["path"] = json!(out);
    let r = run(&mut s, &a).unwrap();
    assert_eq!(read_one(&out), [0., 0., 0., 1.]);
    assert_eq!(r["stats"]["mirror_geometry_hits"], 1);
    assert_eq!(r["stats"]["mirror_emissive_hits"], 0);
    a["scene"]["nodes"].as_array_mut().unwrap().pop();
    a["transport"]["surfaces"].as_array_mut().unwrap().pop();
    // Actual secondary normal/view/light are co-axial along -X. Point
    // emitter terminates before the mirror, so no fictitious infinite shadow.
    a["scene"]["lights"] =
        json!([{"kind":"point","position":[1.,0.,4.],"intensity":[4.,2.,1.],"min_distance":0.1}]);
    let out = dir.file("secondary-ggx.exr");
    a["path"] = json!(out);
    let r = run(&mut s, &a).unwrap();
    let p = read_one(&out);
    let pi = std::f64::consts::PI;
    for j in 0..3 {
        let alb = [0.6, 0.3, 0.1][j];
        let f0 = 0.02 + 0.5 * alb;
        let brdf = 0.5 * (1. - f0) * alb / pi + f0 / (4. * pi * 0.7f64.powi(4));
        let expected = brdf * [4., 2., 1.][j] * [0.5, 0.25, 1.][j];
        close(p[j], expected, 1e-6);
    }
    assert_eq!(p[3], 1.);
    assert_eq!(r["stats"]["shadow_rays"], 1);
    assert_eq!(r["stats"]["blocked_rays"], 0);
}
#[test]
fn ideal_mirror_rotated_hdri_original_cells_and_joint_aperture_coverage() {
    let dir = FixtureDir::new("native-ideal-mirror-dome");
    let src = dir.file("dome.exr");
    // Native reflection direction -Z is the original longitude center.
    // Choose two complete center columns so seam boundary roundoff doesn't
    // masquerade as physical light. Black seam must rotate onto that ray.
    write_rgb_file(&src, 8, 4, |x, _| {
        if x == 3 || x == 4 {
            (8f32, 6f32, 4f32)
        } else {
            (0f32, 0f32, 0f32)
        }
    })
    .unwrap();
    let mut a = args();
    a["width"] = json!(1);
    a["height"] = json!(1);
    a["scene"]["lights"] = json!([]);
    a["transport"] =
        json!({"surfaces":[{"kind":"ideal_mirror","material":0,"reflectance":[0.5,0.5,0.5]}]});
    a["environment"] = json!({"source_path":src,"projection":"cell_latlong_y_up","rotation_degrees":0.,"polar_bins":4});
    let mut s = Session::new();
    let out = dir.file("dome-mirror.exr");
    a["path"] = json!(out);
    let r = run(&mut s, &a).unwrap();
    assert_eq!(read_one(&out), [4., 3., 2., 1.]);
    assert_eq!(r["stats"]["mirror_environment_hits"], 1);
    assert_eq!(r["stats"]["environment_shadow_rays"], 0);
    a["environment"]["rotation_degrees"] = json!(180.);
    let out = dir.file("dome-turned.exr");
    a["path"] = json!(out);
    run(&mut s, &a).unwrap();
    assert_eq!(read_one(&out), [0., 0., 0., 1.]);
    a["environment"]["rotation_degrees"] = json!(0.);
    a["scene"]["sources"][0] = quad(-10., 0., -10., 10.);
    a["options"]["lens"] = json!({"focus_distance":8.,"aperture_radius":0.8,"samples":16});
    let out = dir.file("aperture.exr");
    a["path"] = json!(out);
    let r = run(&mut s, &a).unwrap();
    assert_eq!(read_one(&out), [2., 1.5, 1., 0.5]);
    assert_eq!(r["stats"]["mirror_rays"], 8);
    assert_eq!(r["stats"]["covered_subsamples"], 8);
}
#[test]
fn ideal_mirror_fail_closed_recursive_texture_and_preflight() {
    let dir = FixtureDir::new("native-ideal-mirror-refusal");
    let dst = dir.file("rejected.exr");
    let mut a = mirror_fixture();
    a["path"] = json!(dst);
    let mut s = Session::new();
    let before = serde_json::to_vec(&s.project).unwrap();
    a["transport"]["surfaces"][1] =
        json!({"kind":"ideal_mirror","material":1,"reflectance":[1.,1.,1.]});
    assert!(run(&mut s, &a).unwrap_err().contains("recursive"));
    assert!(!std::path::Path::new(&dst).exists());
    a["transport"]["surfaces"].as_array_mut().unwrap().pop();
    a["scene"]["materials"][1]["base"] =
        json!({"image":0,"wrap_s":"clamp","wrap_t":"clamp","linear":true});
    let err = run(&mut s, &a).unwrap_err();
    assert!(err.contains("untextured"), "{err}");
    assert!(!std::path::Path::new(&dst).exists());
    a["scene"]["materials"][1]["base"] = json!(null);
    a["width"] = json!(4096);
    a["height"] = json!(4096);
    a["options"]["pixel_grid"] = json!(2);
    let err = run(&mut s, &a).unwrap_err();
    assert!(err.contains("planned camera/light rays"), "{err}");
    assert!(!std::path::Path::new(&dst).exists());
    assert_eq!(before, serde_json::to_vec(&s.project).unwrap());
}

fn shutter_call(s: &mut Session, a: &Value) -> std::result::Result<Value, String> {
    dispatch(s, "render_scene3d_shutter_beauty", a)
}
fn read_all(path: &str, w: usize, h: usize) -> Vec<[f32; 4]> {
    read_first_rgba_layer_from_file(
        path,
        |sz, _| vec![[0f32; 4]; sz.area()],
        move |p, pos, (r, g, b, a): (f32, f32, f32, f32)| p[pos.y() * w + pos.x()] = [r, g, b, a],
    )
    .map(|i| {
        assert_eq!(i.layer_data.size, Vec2(w, h));
        i.layer_data.channel_data.pixels
    })
    .unwrap()
}

#[test]
fn geometric_shutter_joint_camera_and_moving_rectangle_matches_all_pixel_coverage() {
    let dir = FixtureDir::new("geometric-shutter-moving");
    let mut a = args();
    let (w, h) = (9, 5);
    a["width"] = json!(w);
    a["height"] = json!(h);
    a["scene"]["sources"][0] = quad(-0.37, 0.37, -10., 10.);
    a["scene"]["lights"] = json!([]);
    a["transport"] = json!({"surfaces":[{"kind":"emission","material":0,"radiance":[12.,6.,3.]}]});
    a["animation"] = json!({"nodes":[{"node":0,"translation":{"times":[0.,1.],"values":[[-0.81,0.,4.],[0.93,0.,4.]]}}],
        "camera":{"eye":{"times":[0.,1.],"values":[[0.1,0.,0.],[-0.2,0.,0.]]}}});
    a["shutter"] = json!({"open_seconds":0.,"close_seconds":1.,"samples":8});
    a["options"]["pixel_grid"] = json!(2);
    let out = dir.file("moving.exr");
    a["path"] = json!(out);
    let mut s = Session::new();
    let r = shutter_call(&mut s, &a).unwrap();
    let pix = read_all(&out, w, h);
    let mut total = 0u64;
    for y in 0..h {
        for x in 0..w {
            let mut hits = 0;
            // Independent authored planar geometry / pinhole equations. Each
            // x sample occurs twice at the two y samples; no raster/shutter
            // production helper is used to author expected coverage.
            for i in 0..8 {
                let t = (i as f64 + 0.5) / 8.;
                let center = -0.81 + 1.74 * t;
                let eye = 0.1 - 0.3 * t;
                for offset in [0.25, 0.75] {
                    let world_x = eye + 4. * (x as f64 + offset - w as f64 * 0.5) / h as f64;
                    let d = (world_x - center).abs();
                    assert!((d - 0.37).abs() > 1e-4);
                    if d < 0.37 {
                        hits += 2;
                    }
                }
            }
            let f = hits as f32 / 32.;
            assert_eq!(pix[y * w + x], [12. * f, 6. * f, 3. * f, f], "{x},{y}");
            total += hits;
        }
    }
    assert_eq!(r["stats"]["covered_subsamples"], total);
    assert_eq!(r["stats"]["primary_rays"], (w * h * 32) as u64);
    assert_eq!(r["samples_per_pixel"], 32);
    assert_eq!(r["planned_rays"], (w * h * 32) as u64);
    assert!(pix.iter().any(|p| p[3] > 0. && p[3] < 1.));
    assert_eq!(r["camera_model"], "geometric_box_shutter");
    let meta = MetaData::read_from_file(&out, true).unwrap();
    let tag = |key: &str| {
        meta.headers[0]
            .own_attributes
            .other
            .iter()
            .chain(meta.headers[0].shared_attributes.other.iter())
            .find_map(|(k, v)| k.eq(key).then_some(v))
    };
    assert!(
        matches!(tag("kimoCameraModel"),Some(AttributeValue::Text(v)) if v.eq("geometric_box_shutter"))
    );
    assert!(matches!(
        tag("kimoShutterSamples"),
        Some(AttributeValue::I32(8))
    ));
    assert!(matches!(tag("kimoShutterCloseSeconds"),Some(AttributeValue::F64(v)) if *v==1.));
}

#[test]
fn geometric_shutter_integrates_correlated_moving_occluder_and_animated_light() {
    let dir = FixtureDir::new("geometric-shutter-shadow");
    let mut a = args();
    a["width"] = json!(1);
    a["height"] = json!(1);
    a["scene"]["sources"]
        .as_array_mut()
        .unwrap()
        .push(quad(-0.12, 0.12, -0.2, 0.2));
    a["scene"]["nodes"]
        .as_array_mut()
        .unwrap()
        .push(node(1, 0, 0.6, 3.));
    a["scene"]["materials"][0] = mat([0.6, 0.3, 0.1], 0.5, 0.7);
    a["scene"]["lights"] = json!([{"kind":"point","position":[1.5,0.,2.5],"intensity":[4.,2.,1.],"min_distance":0.01}]);
    a["animation"] = json!({"nodes":[{"node":1,"translation":{"times":[0.,1.],"values":[[0.6,0.,3.],[1.1,0.,3.]]}}],
        "lights":[{"light":0,"intensity":{"times":[0.,1.],"values":[[4.,2.,1.],[12.,6.,3.]]}}]});
    a["shutter"] = json!({"open_seconds":0.,"close_seconds":1.,"samples":4});
    let out = dir.file("animated-light-caster.exr");
    a["path"] = json!(out);
    let mut s = Session::new();
    let stats = shutter_call(&mut s, &a).unwrap();
    assert_eq!(stats["stats"]["shadow_rays"], 4);
    assert_eq!(stats["stats"]["blocked_rays"], 2);
    assert_eq!(stats["planned_rays"], 8);
    // Actual point ray crosses z=3 at x=1.0; caster is off the center camera
    // ray. Last two (brighter light) taps are blocked. Closed GGX at 45°
    // incident, coaxial view; no independent averaging of shadow & light.
    let nl = std::f64::consts::FRAC_1_SQRT_2;
    let nh = ((1. + nl) / 2.).sqrt();
    let a2 = 0.7f64.powi(4);
    let d = a2 / (std::f64::consts::PI * (nh * nh * (a2 - 1.) + 1.).powi(2));
    let vis = 0.5 / (nl + (nl * nl * (1. - a2) + a2).sqrt());
    let actual = read_one(&out);
    for j in 0..3 {
        let alb = [0.6, 0.3, 0.1][j];
        let f0 = 0.02 + 0.5 * alb;
        let f = f0 + (1. - f0) * (1. - nh).powi(5);
        let brdf = 0.5 * (1. - f) * alb / std::f64::consts::PI + f * d * vis;
        let expect = brdf * nl * [3., 1.5, 0.75][j] / 4.5;
        close(actual[j], expect, 1e-7);
    }
    assert_eq!(actual[3], 1.);
}

#[test]
fn geometric_shutter_preserves_raw_f64_until_final_cast_and_atomic_refusals() {
    let dir = FixtureDir::new("geometric-shutter-precision");
    let mut a = args();
    a["width"] = json!(1);
    a["height"] = json!(1);
    a["scene"]["sources"] = json!([quad(-10., 0., -10., 10.), quad(0., 10., -10., 10.)]);
    a["scene"]["nodes"] = json!([node(0, 0, 0., 4.), node(1, 1, 0., 4.)]);
    a["scene"]["materials"] = json!([mat([0.5; 3], 0., 0.5), mat([0.5; 3], 0., 0.5)]);
    a["scene"]["lights"] = json!([]);
    a["transport"] = json!({"surfaces":[{"kind":"emission","material":0,"radiance":[1.00000004,0.,0.]},
                                      {"kind":"emission","material":1,"radiance":[1.0000001,0.,0.]}]});
    a["animation"] = json!({"camera":{"eye":{"times":[0.,1.],"values":[[-1.,0.,0.],[1.,0.,0.]]}}});
    a["shutter"] = json!({"open_seconds":0.,"close_seconds":1.,"samples":2});
    let out = dir.file("raw-precision.exr");
    a["path"] = json!(out);
    let mut s = Session::new();
    shutter_call(&mut s, &a).unwrap();
    let exact = ((1.00000004f64 + 1.0000001) / 2.) as f32;
    let double_rounded = ((1.00000004f32 as f64 + 1.0000001f32 as f64) / 2.) as f32;
    assert_ne!(exact.to_bits(), double_rounded.to_bits());
    assert_eq!(read_one(&out), [exact, 0., 0., 1.]);
    let rejected = dir.file("rejected.exr");
    a["path"] = json!(rejected);
    let mut b = a.clone();
    b["options"]["lens"] = json!({"focus_distance":4.,"aperture_radius":0.,"samples":1});
    assert!(shutter_call(&mut s, &b)
        .unwrap_err()
        .contains("unsupported_shutter"));
    b = a.clone();
    b["animation"]["nodes"] =
        json!([{"node":0,"scale":{"times":[0.,1.],"values":[[1.,1.,1.],[-1.,1.,1.]]}}]);
    assert!(shutter_call(&mut s, &b)
        .unwrap_err()
        .contains("sign crossings"));
    b = a.clone();
    b["width"] = json!(4096);
    b["height"] = json!(4096);
    b["shutter"]["samples"] = json!(64);
    assert!(shutter_call(&mut s, &b)
        .unwrap_err()
        .contains("planned camera/light rays"));
    b = a;
    b["shutter"]["open_seconds"] = json!(1000000.);
    b["shutter"]["close_seconds"] = json!(1000000f64.next_up());
    b["shutter"]["samples"] = json!(64);
    assert!(shutter_call(&mut s, &b)
        .unwrap_err()
        .contains("not strictly representable"));
    assert!(!std::path::Path::new(&rejected).exists());
}

#[test]
fn geometric_shutter_native_quaternion_rotation_matches_independent_inverse_plane_test() {
    let dir = FixtureDir::new("geometric-shutter-rotation");
    let mut a = args();
    let (w, h) = (13, 9);
    a["width"] = json!(w);
    a["height"] = json!(h);
    a["scene"]["sources"] = json!([quad(-0.87, 0.87, -0.23, 0.23)]);
    a["scene"]["lights"] = json!([]);
    a["transport"] = json!({"surfaces":[{"kind":"emission","material":0,"radiance":[3.,7.,11.]}]});
    let c = std::f64::consts::FRAC_1_SQRT_2;
    a["animation"] = json!({"nodes":[{"node":0,
        "translation":{"times":[0.],"values":[[0.,0.,4.]]},
        "rotation":{"times":[0.,1.],"values":[[1.,0.,0.,0.],[c,0.,0.,c]]}}]});
    a["shutter"] = json!({"open_seconds":0.,"close_seconds":1.,"samples":8});
    let output = dir.file("rotating.exr");
    a["path"] = json!(output);
    let mut s = Session::new();
    shutter_call(&mut s, &a).unwrap();
    let actual = read_all(&output, w, h);
    for y in 0..h {
        for x in 0..w {
            let px = 4. * (x as f64 + 0.5 - w as f64 * 0.5) / h as f64;
            let py = 4. * (y as f64 + 0.5 - h as f64 * 0.5) / h as f64;
            let mut hits = 0;
            for i in 0..8 {
                let angle = std::f64::consts::FRAC_PI_2 * (i as f64 + 0.5) / 8.;
                let (sin, cos) = angle.sin_cos();
                let lx = px * cos + py * sin;
                let ly = -px * sin + py * cos;
                assert!((lx.abs() - 0.87).abs() > 1e-4 && (ly.abs() - 0.23).abs() > 1e-4);
                if lx.abs() < 0.87 && ly.abs() < 0.23 {
                    hits += 1;
                }
            }
            let f = hits as f32 / 8.;
            assert_eq!(actual[y * w + x], [3. * f, 7. * f, 11. * f, f], "{x},{y}");
        }
    }
    assert!(actual.iter().any(|p| p[3] > 0. && p[3] < 1.));
}

fn glass_args(size: [f64; 3]) -> Value {
    let mut a = args();
    a["width"] = json!(1);
    a["height"] = json!(1);
    a["scene"]["sources"] =
        json!([{"kind":"primitive","primitive":{"kind":"cube","size":size,"subdivisions":1}}]);
    a["scene"]["nodes"] = json!([node(0, 0, 0., 3.)]);
    a["scene"]["lights"] = json!([]);
    a["transport"] = json!({"surfaces":[{"kind":"closed_convex_dielectric","material":0,"ior":1.5,
        "absorption_per_scene_unit":[0.2,0.5,1.],"max_segments":32,"max_absolute_error":1e-6}]});
    a
}
#[test]
fn closed_convex_glass_uniform_hdr_fresnel_beer_infinite_series() {
    let dir = FixtureDir::new("native-closed-glass-slab");
    let src = dir.file("uniform-dome.exr");
    write_rgb_file(&src, 8, 4, |_, _| (4f32, 2f32, 1f32)).unwrap();
    let mut a = glass_args([4., 4., 1.]);
    a["environment"] = json!({"source_path":src,"projection":"cell_latlong_y_up","rotation_degrees":0.,"polar_bins":4});
    let out = dir.file("glass.exr");
    a["path"] = json!(out);
    let mut s = Session::new();
    let r = run(&mut s, &a).unwrap();
    let actual = read_one(&out);
    let fresnel = 0.04f64;
    for c in 0..3 {
        let beer = (-[0.2f64, 0.5, 1.][c]).exp();
        let truth =
            [4., 2., 1.][c] * (fresnel + (1. - fresnel).powi(2) * beer / (1. - fresnel * beer));
        assert!(
            (actual[c] as f64 - truth).abs() < 1.3e-6,
            "{actual:?} {truth}"
        );
    }
    assert_eq!(actual[3], 1.);
    assert_eq!(r["stats"]["dielectric_primary_hits"], 1);
    assert!(r["stats"]["dielectric_internal_segments"].as_u64().unwrap() > 1);
    assert!(
        r["stats"]["dielectric_max_omitted_radiance"]
            .as_f64()
            .unwrap()
            <= 1e-6
    );
    let meta = MetaData::read_from_file(&out, true).unwrap();
    assert!(meta.headers[0]
        .own_attributes
        .other
        .iter()
        .chain(meta.headers[0].shared_attributes.other.iter())
        .any(|(k, v)| k.eq("kimoDielectricTransport")
            && matches!(v,AttributeValue::Text(t) if t.eq("closed_convex_fresnel_beer_bounded"))));
}
#[test]
fn closed_convex_glass_true_snell_refraction_hits_offaxis_narrow_emitter() {
    let d = FixtureDir::new("native-closed-glass-refract");
    let mut a = glass_args([4., 4., 1.]);
    let theta = (1f64 / 3.).atan();
    let ci = theta.cos();
    let st = theta.sin() / 1.5;
    let ct = (1. - st * st).sqrt();
    let x = 2.5 / 3. + st / ct + 1. / 3.;
    assert!((x - 4.5 / 3.).abs() > 0.1);
    let sources = a["scene"]["sources"].as_array_mut().unwrap();
    sources.push(quad(x - 0.025, x + 0.025, -0.1, 0.1));
    a["scene"]["nodes"]
        .as_array_mut()
        .unwrap()
        .push(node(1, 1, 0., 4.5));
    a["scene"]["materials"]
        .as_array_mut()
        .unwrap()
        .push(mat([0., 0., 0.], 0., 0.5));
    a["scene"]["camera"]["pan"] = json!(theta.to_degrees());
    a["transport"]["surfaces"]
        .as_array_mut()
        .unwrap()
        .push(json!({"kind":"emission","material":1,"radiance":[4.,2.,1.]}));
    let out = d.file("refracted.exr");
    a["path"] = json!(out);
    let mut s = Session::new();
    let r = run(&mut s, &a).unwrap();
    let px = read_one(&out);
    let rs = (ci - 1.5 * ct) / (ci + 1.5 * ct);
    let rp = (1.5 * ci - ct) / (1.5 * ci + ct);
    let f = 0.5 * (rs * rs + rp * rp);
    for j in 0..3 {
        let expect = [4., 2., 1.][j] * (1. - f).powi(2) * (-[0.2, 0.5, 1.][j] / ct).exp();
        assert!((px[j] as f64 - expect).abs() < 1e-6, "{px:?} {expect}");
    }
    assert_eq!(px[3], 1.);
    assert_eq!(r["stats"]["primary_emissive_hits"], 0);
}
#[test]
fn closed_convex_glass_internal_tir_preserves_uniform_environment_energy() {
    let dir = FixtureDir::new("native-closed-glass-tir");
    let src = dir.file("uniform-tir.exr");
    write_rgb_file(&src, 8, 4, |_, _| (2f32, 3f32, 4f32)).unwrap();
    let mut a = glass_args([2., 4., 1.]);
    a["scene"]["camera"]["eye"] = json!([-1.7, 0., 0.]);
    a["scene"]["camera"]["pan"] = json!(45.);
    a["transport"]["surfaces"][0]["absorption_per_scene_unit"] = json!([0., 0., 0.]);
    a["transport"]["surfaces"][0]["max_segments"] = json!(64);
    a["environment"] = json!({"source_path":src,"projection":"cell_latlong_y_up","rotation_degrees":0.,"polar_bins":4});
    let out = dir.file("tir.exr");
    a["path"] = json!(out);
    let mut s = Session::new();
    let r = run(&mut s, &a).unwrap();
    let got = read_one(&out);
    assert!(r["stats"]["dielectric_tir_events"].as_u64().unwrap() > 0);
    for j in 0..3 {
        assert!((got[j] - [2., 3., 4.][j]).abs() <= 1.3e-6, "{got:?}");
    }
    assert_eq!(got[3], 1.);
}
#[test]
fn closed_convex_glass_refuses_open_clipped_intersecting_direct_or_insufficient_paths_atomically() {
    let dir = FixtureDir::new("native-closed-glass-refusal");
    let src = dir.file("uniform-refusal.exr");
    write_rgb_file(&src, 8, 4, |_, _| (4f32, 2f32, 1f32)).unwrap();
    let mut a = glass_args([4., 4., 1.]);
    a["environment"] = json!({"source_path":src,"projection":"cell_latlong_y_up","rotation_degrees":0.,"polar_bins":4});
    let rejected = dir.file("unpublished.exr");
    a["path"] = json!(rejected);
    let mut s = Session::new();
    let before = serde_json::to_vec(&s.project).unwrap();
    let mut b = a.clone();
    b["transport"]["surfaces"][0]["max_segments"] = json!(1);
    b["transport"]["surfaces"][0]["max_absolute_error"] = json!(1e-12);
    assert!(run(&mut s, &b)
        .unwrap_err()
        .contains("remaining absolute HDR radiance bound"));
    b = a.clone();
    b["scene"]["sources"][0] = quad(-1., 1., -1., 1.);
    assert!(run(&mut s, &b).unwrap_err().contains("closed convex"));
    b = a.clone();
    b["scene"]["sources"][0] = json!({"kind":"primitive","primitive":{"kind":"torus","major_radius":1.,"minor_radius":0.3,"radial_segments":12,"tubular_segments":8}});
    assert!(run(&mut s, &b).unwrap_err().contains("genus-zero"));
    b = a.clone();
    b["scene"]["camera"]["near"] = json!(3.);
    assert!(run(&mut s, &b).unwrap_err().contains("near plane clips"));
    b = a.clone();
    b["scene"]["sources"]
        .as_array_mut()
        .unwrap()
        .push(quad(-0.3, 0.3, -0.3, 0.3));
    b["scene"]["nodes"]
        .as_array_mut()
        .unwrap()
        .push(node(1, 1, 0., 3.));
    b["scene"]["materials"]
        .as_array_mut()
        .unwrap()
        .push(mat([0., 0., 0.], 0., 0.5));
    b["transport"]["surfaces"]
        .as_array_mut()
        .unwrap()
        .push(json!({"kind":"emission","material":1,"radiance":[4.,2.,1.]}));
    assert!(run(&mut s, &b)
        .unwrap_err()
        .contains("not strictly separated"));
    b = a.clone();
    b["scene"]["lights"] =
        json!([{"kind":"directional","travel_direction":[0,0,1],"radiance":[1,1,1]}]);
    assert!(run(&mut s, &b).unwrap_err().contains("no direct"));
    b = a;
    b["width"] = json!(4096);
    b["height"] = json!(4096);
    b["options"]["pixel_grid"] = json!(4);
    assert!(run(&mut s, &b)
        .unwrap_err()
        .contains("planned camera/light rays"));
    assert!(!std::path::Path::new(&rejected).exists());
    assert_eq!(before, serde_json::to_vec(&s.project).unwrap());
}

fn emitting_quad(x0: f64, x1: f64, y0: f64, y1: f64) -> Value {
    let v = |x: f64, y: f64| json!({"position":[x,y,0.],"normal":[0,0,1],"uv":[0,0],"tangent":[1,0,0,1]});
    json!({"kind":"stream","stream":{"vertices":[v(x0,y0),v(x1,y0),v(x1,y1),v(x0,y1)],"indices":[[0,1,2],[0,2,3]]}})
}
fn mesh_light_args() -> Value {
    let mut a = args();
    a["width"] = json!(1);
    a["height"] = json!(1);
    a["scene"]["lights"] = json!([]);
    a["scene"]["materials"] = json!([mat([0.6, 0.3, 0.1], 0.5, 0.6), mat([0., 0., 0.], 0., 0.5)]);
    a["scene"]["sources"]
        .as_array_mut()
        .unwrap()
        .push(emitting_quad(-1., 1., -1., 1.));
    let mut n = node(1, 1, 0., 2.);
    n["world"][0][0] = json!(0.75);
    n["world"][1][1] = json!(0.5);
    a["scene"]["nodes"].as_array_mut().unwrap().push(n);
    a["transport"] = json!({"surfaces":[{"kind":"mesh_emitter","material":1,"radiance":[50.,20.,10.],"subdivisions":32}]});
    a
}
/// Independent dense rectangular surface integral over the same physical
/// world area, not the triangular sampler, geometry renderer or pbr helper.
fn rectangular_mesh_reference() -> [f64; 3] {
    let mut sum = [0.; 3];
    let n = 512;
    let a2 = 0.6f64.powi(4);
    let pi = std::f64::consts::PI;
    for iy in 0..n {
        let y = (iy as f64 + 0.5) / n as f64 - 0.5;
        for ix in 0..n {
            let x = 1.5 * ((ix as f64 + 0.5) / n as f64 - 0.5);
            let square = 4. + x * x + y * y;
            let nl = 2. / square.sqrt();
            let nh = ((1. + nl) / 2.).sqrt();
            let d = a2 / (pi * (nh * nh * (a2 - 1.) + 1.).powi(2));
            let vis = 0.5 / (nl + (nl * nl * (1. - a2) + a2).sqrt());
            for c in 0..3 {
                let alb = [0.6, 0.3, 0.1][c];
                let f0 = 0.02 + 0.5 * alb;
                let f = f0 + (1. - f0) * (1. - nh).powi(5);
                let brdf = 0.5 * (1. - f) * alb / pi + f * d * vis;
                sum[c] += brdf * [50., 20., 10.][c] * nl * nl / square;
            }
        }
    }
    sum.map(|x| x * 1.5 / (n * n) as f64)
}
#[test]
fn actual_transformed_mesh_emitter_matches_dense_ggx_and_old_emission_is_not_light() {
    let d = FixtureDir::new("native-mesh-emitter-reference");
    let mut a = mesh_light_args();
    let mut s = Session::new();
    let dst = d.file("mesh-transformed.exr");
    a["path"] = json!(dst);
    let r = run(&mut s, &a).unwrap();
    let actual = read_one(&dst);
    let truth = rectangular_mesh_reference();
    for i in 0..3 {
        assert!(
            (actual[i] as f64 / truth[i] - 1.).abs() < 0.0004,
            "{actual:?}/{truth:?}"
        );
    }
    assert_eq!(actual[3], 1.);
    assert_eq!(r["stats"]["mesh_emitter_samples"], 2048);
    assert_eq!(r["stats"]["mesh_emitter_triangles"], 2);
    assert_eq!(r["stats"]["mesh_emitter_active_area"], 1.5);
    assert_eq!(r["stats"]["mesh_shadow_rays"], 2048);
    assert_eq!(r["stats"]["mesh_blocked_rays"], 0);
    // Independently authored same world-space area must render the same.
    a["scene"]["sources"][1] = emitting_quad(-0.75, 0.75, -0.5, 0.5);
    a["scene"]["nodes"][1] = node(1, 1, 0., 2.);
    let dst = d.file("mesh-world-authored.exr");
    a["path"] = json!(dst);
    run(&mut s, &a).unwrap();
    assert_eq!(read_one(&dst), actual);
    // Existing emission-only role stays visible-radiance termination, not
    // an accidental source of indirect light.
    a["transport"]["surfaces"][0] =
        json!({"kind":"emission","material":1,"radiance":[50.,20.,10.]});
    let dst = d.file("emission-only.exr");
    a["path"] = json!(dst);
    let r = run(&mut s, &a).unwrap();
    assert_eq!(read_one(&dst), [0., 0., 0., 1.]);
    assert_eq!(r["stats"]["mesh_shadow_rays"], 0);
}
#[test]
fn mesh_emitter_same_draw_occludes_real_finite_endpoint_only() {
    let d = FixtureDir::new("native-mesh-emitter-self-occlusion");
    let mut a = mesh_light_args();
    a["transport"]["surfaces"][0]["subdivisions"] = json!(8);
    a["scene"]["sources"][1] = emitting_quad(0.8, 1.2, -0.2, 0.2);
    a["scene"]["nodes"][1] = node(1, 1, 0., 2.);
    let mut s = Session::new();
    let path = d.file("unblocked.exr");
    a["path"] = json!(path);
    let r = run(&mut s, &a).unwrap();
    let lit = read_one(&path);
    assert!(lit[0] > 0. && lit[3] == 1.);
    assert_eq!(r["stats"]["mesh_shadow_rays"], 128);
    assert_eq!(r["stats"]["mesh_blocked_rays"], 0);
    // Add the blocker to the SAME emissive stream/draw. Its normal is -Z
    // (back-facing towards receiver). It therefore contributes no direct
    // illumination but must occlude the farther forward-facing source.
    let v = |x: f64, y: f64| json!({"position":[x,y,1.],"normal":[0,0,-1],"uv":[0,0],"tangent":[1,0,0,-1]});
    a["scene"]["sources"][1]["stream"]["vertices"]
        .as_array_mut()
        .unwrap()
        .extend([v(0.35, -0.2), v(0.65, -0.2), v(0.65, 0.2), v(0.35, 0.2)]);
    a["scene"]["sources"][1]["stream"]["indices"]
        .as_array_mut()
        .unwrap()
        .extend([json!([4, 6, 5]), json!([4, 7, 6])]);
    let path = d.file("self-occluded.exr");
    a["path"] = json!(path);
    let r = run(&mut s, &a).unwrap();
    assert_eq!(read_one(&path), [0., 0., 0., 1.]);
    assert_eq!(r["stats"]["mesh_shadow_rays"], 128);
    assert_eq!(r["stats"]["mesh_blocked_rays"], 128);
    // Move this same nonilluminating geometry behind the actual finite
    // emitter endpoint. It cannot occlude a connection ending earlier.
    for i in 4..8 {
        a["scene"]["sources"][1]["stream"]["vertices"][i]["position"][2] = json!(-1.);
    }
    let path = d.file("beyond-emitter.exr");
    a["path"] = json!(path);
    let r = run(&mut s, &a).unwrap();
    assert_eq!(read_one(&path), lit);
    assert_eq!(r["stats"]["mesh_blocked_rays"], 0);
}
#[test]
fn mesh_emitter_visible_radiance_one_sided_and_invalid_near_field_and_ray_budget() {
    let d = FixtureDir::new("native-mesh-emitter-bounds");
    let mut a = mesh_light_args();
    let mut s = Session::new();
    let dst = d.file("visible.exr");
    a["path"] = json!(dst);
    a["scene"]["sources"][1] = quad(-0.75, 0.75, -0.5, 0.5); // faces camera, not receiver
    a["scene"]["nodes"][1] = node(1, 1, 0., 2.);
    let r = run(&mut s, &a).unwrap();
    assert_eq!(read_one(&dst), [50., 20., 10., 1.]);
    assert_eq!(r["stats"]["primary_mesh_emissive_hits"], 1);
    assert_eq!(r["stats"]["mesh_shadow_rays"], 0);
    let rejected = d.file("rejected.exr");
    a = mesh_light_args();
    a["path"] = json!(rejected);
    let mut b = a.clone();
    b["scene"]["nodes"][1]["world"][2][3] = json!(3.99);
    b["transport"]["surfaces"][0]["subdivisions"] = json!(4);
    assert!(run(&mut s, &b).unwrap_err().contains("receiver too close"));
    b = a.clone();
    b["scene"]["materials"][1]["double_sided"] = json!(true);
    assert!(run(&mut s, &b).unwrap_err().contains("one-sided"));
    b = a.clone();
    b["scene"]["sources"][1] =
        json!({"kind":"primitive","primitive":{"kind":"cube","size":[1.,1.,1.],"subdivisions":4}});
    assert!(run(&mut s, &b).unwrap_err().contains("max8192"));
    b = a.clone();
    b["width"] = json!(640);
    b["height"] = json!(480);
    assert!(run(&mut s, &b)
        .unwrap_err()
        .contains("planned camera/light rays"));
    b = a;
    b["transport"]["surfaces"]
        .as_array_mut()
        .unwrap()
        .push(json!({"kind":"ideal_mirror","material":0,"reflectance":[1.,1.,1.]}));
    assert!(run(&mut s, &b).unwrap_err().contains("does not combine"));
    assert!(!std::path::Path::new(&rejected).exists());
}

fn indirect_args() -> Value {
    let mut a = args();
    a["width"] = json!(1);
    a["height"] = json!(1);
    a["scene"]["sources"] = json!([
        quad(-0.001, 0.001, -0.001, 0.001),
        emitting_quad(-1000., 1000., -1000., 1000.)
    ]);
    a["scene"]["nodes"] = json!([node(0, 0, 0., 4.), node(1, 1, 0., 2.)]);
    a["scene"]["materials"] = json!([
        mat([0.8, 0.6, 0.4], 0., 0.5),
        mat([0.6, 0.3, 0.1], 0.2, 0.85)
    ]);
    a["scene"]["lights"] =
        json!([{"kind":"directional","travel_direction":[0,0,-1],"radiance":[4.,2.,1.]}]);
    a["indirect"] = json!({"kind":"single_diffuse_interreflection","samples":1024});
    a
}
/// Fraction of the circle of projected radius r contained in a square of
/// half-size h. A small coaxial primary patch blocks the secondary source's
/// vertical direct illumination; the finite secondary square clips the tail.
fn square_angular_fraction(r: f64, h: f64) -> f64 {
    if r <= h {
        1.
    } else if r >= 2f64.sqrt() * h {
        0.
    } else {
        1. - 4. / std::f64::consts::PI * (h / r).acos()
    }
}
fn independent_parallel_bounce() -> [f64; 3] {
    let (a, b, d) = (0.001f64, 1000f64, 2f64);
    let cut = |r: f64| r * r / (r * r + d * d);
    let bounds = [
        0.,
        cut(a),
        cut(a * 2f64.sqrt()),
        cut(b),
        cut(b * 2f64.sqrt()),
        1.,
    ];
    let mut rgb = [0.; 3];
    let a2 = 0.85f64.powi(4);
    let pi = std::f64::consts::PI;
    let n = 65536;
    for interval in bounds.windows(2) {
        // Uniform in u=sin²(theta) is the analytic cosine measure. Resolve
        // exact finite-square transitions instead of undersampling endpoint
        // cones. Derive all BRDF terms separately from the production code.
        let du = (interval[1] - interval[0]) / n as f64;
        for i in 0..n {
            let u = interval[0] + du * (i as f64 + 0.5);
            let nv = (1. - u).sqrt();
            let nh = ((1. + nv) / 2.).sqrt();
            let r = d * (u / (1. - u)).sqrt();
            let visible = square_angular_fraction(r, b) - square_angular_fraction(r, a);
            let d_term = a2 / (pi * (nh * nh * (a2 - 1.) + 1.).powi(2));
            let v_term = 0.5 / ((nv * nv * (1. - a2) + a2).sqrt() + nv);
            let fp = 0.04 + 0.96 * (1. - nh).powi(5);
            for j in 0..3 {
                let alb = [0.6, 0.3, 0.1][j];
                let fs0 = 0.04 * 0.8 + 0.2 * alb;
                let fs = fs0 + (1. - fs0) * (1. - nh).powi(5);
                let secondary =
                    (0.8 * (1. - fs) * alb / pi + fs * d_term * v_term) * [4., 2., 1.][j];
                rgb[j] += (1. - fp) * [0.8, 0.6, 0.4][j] * secondary * visible * du;
            }
        }
    }
    rgb
}
#[test]
fn true_single_diffuse_interreflection_matches_independent_continuous_parallel_bounce() {
    let dir = FixtureDir::new("native-indirect-parallel");
    let mut a = indirect_args();
    let mut s = Session::new();
    let out = dir.file("direct-only.exr");
    a["path"] = json!(out);
    let mut baseline = a.clone();
    baseline.as_object_mut().unwrap().remove("indirect");
    run(&mut s, &baseline).unwrap();
    assert_eq!(read_one(&out), [0., 0., 0., 1.]); // direct light faces the WRONG way
    let out = dir.file("one-bounce.exr");
    a["path"] = json!(out);
    let r = run(&mut s, &a).unwrap();
    let got = read_one(&out);
    let expected = independent_parallel_bounce();
    for j in 0..3 {
        assert!(
            (got[j] as f64 / expected[j] - 1.).abs() < 0.0006,
            "{got:?} vs {expected:?}"
        );
    }
    assert_eq!(got[3], 1.);
    assert_eq!(r["stats"]["indirect_rays"], 1024);
    assert_eq!(r["stats"]["indirect_ordinary_hits"], 1024);
    assert_eq!(r["stats"]["indirect_secondary_shadow_rays"], 1024);
    assert_eq!(r["stats"]["blocked_rays"], 0);
    assert_eq!(r["indirect"]["max_indirect_bounces"], 1);
}
#[test]
fn indirect_real_backface_geometry_blocks_nearest_secondary_without_light_leak() {
    let dir = FixtureDir::new("native-indirect-backface");
    let mut a = indirect_args();
    let mut s = Session::new();
    let out = dir.file("lit.exr");
    a["path"] = json!(out);
    run(&mut s, &a).unwrap();
    let lit = read_one(&out);
    // One-sided n=-Z sheet between primary and lit secondary. It is off the
    // camera's center ray. It faces the primary camera but the actual
    // diffuse transport approaches its BACK; it must block, not be culled.
    a["scene"]["sources"]
        .as_array_mut()
        .unwrap()
        .push(quad(0.01, 100., -100., 100.));
    a["scene"]["nodes"]
        .as_array_mut()
        .unwrap()
        .push(node(2, 1, 0., 3.));
    let out = dir.file("blocked.exr");
    a["path"] = json!(out);
    let r = run(&mut s, &a).unwrap();
    let shadow = read_one(&out);
    assert_eq!(shadow[3], 1.);
    for j in 0..3 {
        assert!(
            shadow[j] > 0.35 * lit[j] && shadow[j] < 0.65 * lit[j],
            "{shadow:?} vs {lit:?}"
        );
    }
    let blocks = r["stats"]["indirect_backface_blocks"].as_u64().unwrap();
    assert!((400..600).contains(&blocks));
    assert_eq!(
        r["stats"]["indirect_ordinary_hits"].as_u64().unwrap() + blocks,
        1024
    );
}
#[test]
fn indirect_hdr_source_actual_secondary_and_no_double_counting_direct_dome() {
    let dir = FixtureDir::new("native-indirect-hdri");
    let source = dir.file("behind-dome.exr");
    write_rgb_file(&source, 8, 4, |x, _| {
        if x == 0 || x == 7 {
            (4f32, 2f32, 1f32)
        } else {
            (0f32, 0f32, 0f32)
        }
    })
    .unwrap();
    let mut a = indirect_args();
    a["scene"]["lights"] = json!([]);
    a["indirect"]["samples"] = json!(256);
    a["environment"] = json!({"source_path":source,"projection":"cell_latlong_y_up","rotation_degrees":0.,"polar_bins":4});
    let mut s = Session::new();
    let out = dir.file("environment-bounce.exr");
    a["path"] = json!(out);
    let r = run(&mut s, &a).unwrap();
    let lit = read_one(&out);
    assert!(lit[0] > 0. && lit[3] == 1.);
    assert!(
        r["stats"]["indirect_secondary_shadow_rays"]
            .as_u64()
            .unwrap()
            > 0
    );
    assert_eq!(
        r["stats"]["indirect_secondary_shadow_rays"],
        r["stats"]["environment_shadow_rays"]
    );
    // One plain surface, all transport rays miss. Native direct HDRI still
    // contributes exactly once: no extra environmental direct diffuse.
    let src = dir.file("front-dome.exr");
    write_rgb_file(&src, 8, 4, |x, _| {
        if x == 3 || x == 4 {
            (4f32, 2f32, 1f32)
        } else {
            (0f32, 0f32, 0f32)
        }
    })
    .unwrap();
    let mut b = args();
    b["scene"]["lights"] = json!([]);
    b["width"] = json!(1);
    b["height"] = json!(1);
    b["environment"] = json!({"source_path":src,"projection":"cell_latlong_y_up","rotation_degrees":0.,"polar_bins":4});
    let out = dir.file("plain-direct.exr");
    b["path"] = json!(out);
    run(&mut s, &b).unwrap();
    let expect = read_one(&out);
    assert!(expect[0] > 0.);
    b["indirect"] = json!({"kind":"single_diffuse_interreflection","samples":64});
    let out = dir.file("plain-with-bounce.exr");
    b["path"] = json!(out);
    let r = run(&mut s, &b).unwrap();
    assert_eq!(read_one(&out), expect);
    assert_eq!(r["stats"]["indirect_misses"], 64);
}
#[test]
fn indirect_actual_secondary_mesh_direct_transport_and_strict_refusals() {
    let dir = FixtureDir::new("native-indirect-mesh");
    let mut a = indirect_args();
    a["scene"]["lights"] = json!([]);
    a["scene"]["sources"]
        .as_array_mut()
        .unwrap()
        .push(quad(0.8, 1.2, -0.2, 0.2));
    a["scene"]["nodes"]
        .as_array_mut()
        .unwrap()
        .push(node(2, 2, 0., 3.));
    a["scene"]["materials"]
        .as_array_mut()
        .unwrap()
        .push(mat([0., 0., 0.], 0., 0.5));
    a["transport"] = json!({"surfaces":[{"kind":"mesh_emitter","material":2,"radiance":[16.,8.,4.],"subdivisions":4}]});
    a["indirect"]["samples"] = json!(256);
    let mut s = Session::new();
    let out = dir.file("only-direct-mesh.exr");
    a["path"] = json!(out);
    let mut base = a.clone();
    base.as_object_mut().unwrap().remove("indirect");
    run(&mut s, &base).unwrap();
    assert_eq!(read_one(&out), [0., 0., 0., 1.]);
    let out = dir.file("mesh-bounce.exr");
    a["path"] = json!(out);
    let r = run(&mut s, &a).unwrap();
    let q = read_one(&out);
    assert!(q[0] > 0. && q[3] == 1.);
    assert!(r["stats"]["mesh_shadow_rays"].as_u64().unwrap() > 0);
    assert_eq!(
        r["stats"]["mesh_shadow_rays"],
        r["stats"]["indirect_secondary_shadow_rays"]
    );
    // No unsupported source silently becomes a rough recursive or fake fill.
    let rejected = dir.file("must-not-publish.exr");
    a["path"] = json!(rejected);
    let mut b = a.clone();
    b["options"]["ambient_irradiance"] = json!([0.1, 0., 0.]);
    assert!(run(&mut s, &b)
        .unwrap_err()
        .contains("zero unoccluded ambient"));
    b = a.clone();
    b["scene"]["materials"][1]["base"] =
        json!({"image":0,"wrap_s":"clamp","wrap_t":"clamp","linear":true});
    assert!(run(&mut s, &b).unwrap_err().contains("untextured"));
    b = a.clone();
    b["indirect"]["samples"] = json!(8);
    assert!(run(&mut s, &b).unwrap_err().contains("16/64/256/1024"));
    b = a.clone();
    b["width"] = json!(1024);
    b["height"] = json!(1024);
    assert!(run(&mut s, &b)
        .unwrap_err()
        .contains("planned camera/light rays"));
    b = a;
    b.as_object_mut().unwrap().remove("transport");
    b["transport"] =
        json!({"surfaces":[{"kind":"ideal_mirror","material":0,"reflectance":[1.,1.,1.]}]});
    assert!(run(&mut s, &b).unwrap_err().contains("does not combine"));
    assert!(!std::path::Path::new(&rejected).exists());
}
