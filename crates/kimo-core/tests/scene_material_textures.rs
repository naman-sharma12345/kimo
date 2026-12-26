//! Native texture path acceptance: actual geometry, decoded TIFF samples,
//! AA/scene-linear reflectance, packed data and world tangent orientation.
use exr::prelude::*;
use kimo_core::{
    commands::{dispatch, Session},
    threed::{
        scene::Scene,
        scene_beauty::{self, Options, Output},
        scene_texture::{TextureInput, TextureSet},
    },
};
use serde_json::{json, Value};
#[path = "support/fixture_temp.rs"]
mod fixture_temp;
use fixture_temp::FixtureDir;
const N: usize = 33;
fn slot(image: usize) -> Value {
    json!({"image":image,"wrap_s":"repeat","wrap_t":"repeat","linear":true})
}
fn texture(w: usize, h: usize, p: Vec<u8>, domain: Value) -> Value {
    json!({"source":{"kind":"rgba8","width":w,"height":h,"rgba8":p},"domain":domain})
}
fn args() -> Value {
    let v =
        |p: [f64; 3]| json!({"position":p,"normal":[0,0,-1],"uv":[0.5,0.5],"tangent":[1,0,0,-1]});
    json!({"scene":{"sources":[{"kind":"stream","stream":{"vertices":[v([-10.,-10.,0.]),v([10.,-10.,0.]),v([10.,10.,0.]),v([-10.,10.,0.])],"indices":[[0,2,1],[0,3,2]]}}],
      "nodes":[{"source":0,"world":[[1,0,0,0],[0,1,0,0],[0,0,1,4],[0,0,0,1]],"material":0}],
      "materials":[{"albedo":[1,1,1],"metallic":0,"roughness":0.6,"base":null,"metal_rough":null,"occlusion":null,"normal":null,"ao_strength":1,"normal_scale":1,"double_sided":false}],
      "camera":{"eye":[0,0,0],"pan":0,"tilt":0,"roll":0,"sensor_height":1,"focal_length":1,"near":0.1},"lights":[]},
      "options":{"ambient_irradiance":vec![std::f64::consts::PI;3],"pixel_grid":1},
      "width":N,"height":N,"gamut_id":0,"reference_white_nits":100,"textures":[]})
}
fn render(a: &Value) -> Output {
    let scene: Scene = serde_json::from_value(a["scene"].clone()).unwrap();
    let options: Options = serde_json::from_value(a["options"].clone()).unwrap();
    let inputs: Vec<TextureInput> = serde_json::from_value(a["textures"].clone()).unwrap();
    let set = TextureSet::prepare(&inputs, a["gamut_id"].as_u64().unwrap() as usize).unwrap();
    scene_beauty::render_textured(&scene, N, N, &options, &set).unwrap()
}
fn center(o: &Output) -> [f32; 4] {
    let i = (N / 2 * N + N / 2) * 4;
    o.associated_rgba[i..i + 4].try_into().unwrap()
}
fn close(a: f32, b: f64, tol: f64) {
    assert!((a as f64 - b).abs() < tol * b.abs().max(1.), "{a} vs {b}");
}

#[test]
fn actual_projected_ray_footprint_honors_minification_and_srgb_filter() {
    let mut a = args();
    a["scene"]["materials"][0]["base"] = slot(0);
    a["textures"] = json!([texture(
        2,
        1,
        vec![0, 0, 0, 255, 255, 255, 255, 255],
        json!({"kind":"color","gamut_id":0,"transfer":"srgb"})
    )]);
    let o = render(&a);
    assert_eq!(center(&o), [0.5, 0.5, 0.5, 1.]);
    // 512 UV repeats across the 20-world-unit plane; each camera sample at z4
    // spans 4/33 world units -> >12 texture texels on a 4x4 map. The mip must
    // converge to the checker area mean, not phase-sensitive base sampling.
    let check: Vec<u8> = (0..16)
        .flat_map(|i| {
            let v = if (i / 4 + i % 4) % 2 == 0 { 0 } else { 255 };
            [v, v, v, 255]
        })
        .collect();
    a["textures"] = json!([texture(
        4,
        4,
        check,
        json!({"kind":"color","gamut_id":0,"transfer":"linear"})
    )]);
    let verts = a["scene"]["sources"][0]["stream"]["vertices"]
        .as_array_mut()
        .unwrap();
    for (v, uv) in verts
        .iter_mut()
        .zip([[0, 0], [512, 0], [512, 512], [0, 512]])
    {
        v["uv"] = json!(uv);
    }
    let o = render(&a);
    assert_eq!(o.stats.textured_subsamples, (N * N) as u64);
    for p in o.associated_rgba.chunks_exact(4) {
        assert_eq!(p, [0.5, 0.5, 0.5, 1.]);
    }
}
#[test]
fn packed_roughness_metal_and_occlusion_only_affects_ambient() {
    let mut a = args();
    let s = &mut a["scene"]["materials"][0];
    s["albedo"] = json!([0.8, 0.5, 0.25]);
    s["metallic"] = json!(0.8);
    s["roughness"] = json!(0.6);
    s["metal_rough"] = slot(0);
    s["occlusion"] = slot(0);
    s["ao_strength"] = json!(0.5);
    a["textures"] = json!([texture(
        1,
        1,
        vec![64, 128, 192, 255],
        json!({"kind":"data"})
    )]);
    let p = center(&render(&a));
    let metal = 0.8 * 192. / 255.;
    let ao = 1. + 0.5 * (64. / 255. - 1.);
    for j in 0..3 {
        close(p[j], [0.8, 0.5, 0.25][j] * (1. - metal) * ao, 2e-7);
    }
    a["options"]["ambient_irradiance"] = json!([0, 0, 0]);
    a["scene"]["lights"] =
        json!([{"kind":"directional","travel_direction":[0,0,1],"radiance":[10,10,10]}]);
    let p = center(&render(&a));
    let rough = 0.6 * 128. / 255.;
    let alpha: f64 = rough * rough;
    let d = 1. / (std::f64::consts::PI * alpha * alpha);
    for j in 0..3 {
        let alb = [0.8, 0.5, 0.25][j];
        let f0 = 0.04 * (1. - metal) + metal * alb;
        close(
            p[j],
            10. * ((1. - metal) * (1. - f0) * alb / std::f64::consts::PI + f0 * d / 4.),
            2e-6,
        );
    }
    a["scene"]["materials"][0]["occlusion"] = Value::Null;
    assert_eq!(center(&render(&a)), p);
}
#[test]
fn native_mirror_world_tangent_and_normal_uv_rotation_change_real_brdf() {
    let mut a = args();
    a["scene"]["materials"][0]["normal"] = slot(0);
    a["textures"] = json!([texture(
        1,
        1,
        vec![255, 128, 255, 255],
        json!({"kind":"data"})
    )]);
    a["options"]["ambient_irradiance"] = json!([0, 0, 0]);
    a["scene"]["lights"] =
        json!([{"kind":"directional","travel_direction":[-1,0,1],"radiance":[10,10,10]}]);
    let bright = center(&render(&a));
    assert!(bright[0] > 1.);
    a["scene"]["nodes"][0]["world"][0][0] = json!(-1);
    let dark = center(&render(&a));
    assert!(dark[0] < 1e-5 && dark[3] == 1.);
    a["scene"]["nodes"][0]["world"][0][0] = json!(1);
    a["textures"][0]["transform"] = json!({"rotation_deg":90,"offset":[1,0],"scale":[1,1]});
    a["scene"]["lights"][0]["travel_direction"] = json!([0, 1, 1]); // to -Y,-Z
    let rotated = center(&render(&a));
    close(rotated[0], bright[0] as f64, 2e-4);
}
fn run(s: &mut Session, a: &Value) -> std::result::Result<Value, String> {
    dispatch(s, "render_scene3d_linear_beauty", a)
}
fn real_tiff(path: &str) {
    use tiff::encoder::{colortype::RGB16, TiffEncoder};
    let mut enc = TiffEncoder::new(std::fs::File::create(path).unwrap()).unwrap();
    enc.write_image::<RGB16>(2, 1, &[32768, 16384, 65535, 65535, 0, 0])
        .unwrap();
}
#[test]
fn real_tiff16_and_native_textured_float_exr_channel_roundtrip() {
    let d = FixtureDir::new("native-material-textures");
    let tiff = d.file("albedo.tiff");
    let path = d.file("beauty.exr");
    real_tiff(&tiff);
    let mut a = args();
    a["path"] = json!(path);
    a["scene"]["materials"][0]["base"] = slot(0);
    a["textures"] = json!([{"source":{"kind":"tiff","path":tiff},"domain":{"kind":"color","gamut_id":0,"transfer":"linear"}}]);
    // The UV at center samples intermediate texels in linear space. 16-bit
    // source precision is not quantized through RGBA8 or a display transform.
    let o = render(&a);
    let p = center(&o);
    close(p[0], (32768. / 65535. + 1.) / 2., 1e-7);
    close(p[1], (16384. / 65535.) / 2., 1e-7);
    close(p[2], 0.5, 1e-7);
    let mut ss = Session::new();
    let meta = run(&mut ss, &a).unwrap();
    assert_eq!(meta["texture_count"], 1);
    assert_eq!(meta["stats"]["textured_subsamples"], (N * N) as u64);
    let rgba = read_first_rgba_layer_from_file(
        &path,
        |size, _| vec![[0f32; 4]; size.area()],
        |p, pos, (r, g, b, a): (f32, f32, f32, f32)| p[pos.y() * N + pos.x()] = [r, g, b, a],
    )
    .unwrap()
    .layer_data
    .channel_data
    .pixels;
    for (i, p) in rgba.iter().enumerate() {
        for j in 0..4 {
            assert_eq!(p[j].to_bits(), o.associated_rgba[i * 4 + j].to_bits());
        }
    }
    let old = std::fs::read(&path).unwrap();
    assert!(run(&mut ss, &a).is_err());
    assert_eq!(std::fs::read(&path).unwrap(), old);
}
#[test]
fn reject_wrong_domains_nonopaque_material_maps_tangent_seams_and_invalid_source() {
    let d = FixtureDir::new("texture-rejection");
    let output = d.file("failed.exr");
    let invalid = d.file("not-a-texture.tiff");
    std::fs::write(&invalid, b"not TIFF").unwrap();
    let mut a = args();
    a["path"] = json!(output);
    a["scene"]["materials"][0]["base"] = slot(0);
    let mut ss = Session::new();
    let cases = [
        texture(
            1,
            1,
            vec![255, 255, 255, 128],
            json!({"kind":"color","gamut_id":0,"transfer":"srgb"}),
        ),
        texture(1, 1, vec![255, 255, 255, 255], json!({"kind":"data"})),
        texture(
            1,
            1,
            vec![255, 255, 255],
            json!({"kind":"color","gamut_id":0,"transfer":"srgb"}),
        ),
        json!({"source":{"kind":"tiff","path":invalid},"domain":{"kind":"color","gamut_id":0,"transfer":"linear"}}),
        json!({"source":{"kind":"rgba8","width":1,"height":1,"rgba8":[255,255,255,255]},"domain":{"kind":"color","gamut_id":0,"transfer":"linear"},"transform":{"scale":[0,1]}}),
    ];
    for c in cases {
        a["textures"] = json!([c]);
        assert!(run(&mut ss, &a).is_err());
    }
    a["scene"]["materials"][0]["base"] = Value::Null;
    a["scene"]["materials"][0]["normal"] = slot(0);
    a["textures"] = json!([texture(
        1,
        1,
        vec![128, 128, 0, 255],
        json!({"kind":"data"})
    )]);
    assert!(run(&mut ss, &a).is_err());
    a["textures"] = json!([texture(
        1,
        1,
        vec![128, 128, 255, 255],
        json!({"kind":"data"})
    )]);
    a["scene"]["sources"][0]["stream"]["vertices"][0]["tangent"][3] = json!(1);
    assert!(run(&mut ss, &a).is_err());
    a["scene"]["sources"][0]["stream"]["vertices"][0]["tangent"][3] = json!(-1);
    a["textures"][0]["transform"] = json!({"scale":[2,1]});
    assert!(run(&mut ss, &a).is_err());
    assert!(!std::path::Path::new(&output).exists());
    assert_eq!(
        std::fs::read_dir(std::path::Path::new(&output).parent().unwrap())
            .unwrap()
            .count(),
        1
    );
}

/// Actual new renderer proof artifact: explicit authored studio arrangement,
/// copper/ceramic-like UV patterns, roughness and low-amplitude tangent grooves.
/// The EXR remains scene-linear; make a separate display preview externally.
#[test]
#[ignore = "optional native textured studio EXR visual proof"]
fn textured_studio_visual_fixture() {
    let dir =
        std::path::PathBuf::from(std::env::var("KIMO_TEXTURE_PROOF").expect("proof directory"));
    std::fs::create_dir_all(&dir).unwrap();
    let size = 64usize;
    let mut base = Vec::new();
    let mut orm = Vec::new();
    let mut normal = Vec::new();
    for y in 0..size {
        for x in 0..size {
            let u = (x as f64 + 0.5) / size as f64;
            let v = (y as f64 + 0.5) / size as f64;
            let band = ((u * 8.).floor() as usize + (v * 4.).floor() as usize) % 2 == 0;
            let c = if band { [190, 97, 49] } else { [35, 69, 83] };
            base.extend([c[0], c[1], c[2], 255]);
            orm.extend([
                255,
                if band { 75 } else { 168 },
                if band { 225 } else { 30 },
                255,
            ]);
            let nx = 0.09 * (std::f64::consts::TAU * u * 8.).sin();
            let ny = 0.06 * (std::f64::consts::TAU * v * 4.).sin();
            let enc = |x: f64| ((x * 0.5 + 0.5) * 255.).round() as u8;
            normal.extend([enc(nx), enc(ny), enc((1. - nx * nx - ny * ny).sqrt()), 255]);
        }
    }
    let mut a = args();
    a["width"] = json!(480);
    a["height"] = json!(320);
    a["options"]["pixel_grid"] = json!(1);
    a["options"]["ambient_irradiance"] = json!([0.45, 0.5, 0.7]);
    a["options"]["suns"] = json!([{"light":0,"angular_radius_deg":2,"samples":8}]);
    a["scene"]["camera"] = json!({"eye":[0,-2,-7],"pan":0,"tilt":-8,"roll":0,"sensor_height":24,"focal_length":35,"near":0.1});
    a["scene"]["sources"] = json!([
        {"kind":"primitive","primitive":{"kind":"sphere","radius":1.05,"longitude_slices":48,"latitude_slices":24}},
        {"kind":"primitive","primitive":{"kind":"torus","major_radius":0.84,"minor_radius":0.32,"radial_segments":48,"tubular_segments":24}},
        {"kind":"primitive","primitive":{"kind":"cube","size":[14,0.1,14],"subdivisions":1}}
    ]);
    let (s, c) = 70f64.to_radians().sin_cos();
    a["scene"]["nodes"] = json!([
        {"source":0,"world":[[1,0,0,-1.45],[0,1,0,0.15],[0,0,1,2.5],[0,0,0,1]],"material":0},
        {"source":1,"world":[[1,0,0,1.45],[0,c,-s,0.15],[0,s,c,2.8],[0,0,0,1]],"material":0},
        {"source":2,"world":[[1,0,0,0],[0,1,0,1.25],[0,0,1,3],[0,0,0,1]],"material":1}
    ]);
    let mut hero = a["scene"]["materials"][0].clone();
    hero["base"] = slot(0);
    hero["metal_rough"] = slot(1);
    hero["normal"] = slot(2);
    hero["metallic"] = json!(0.9);
    hero["roughness"] = json!(0.9);
    let mut floor = a["scene"]["materials"][0].clone();
    floor["albedo"] = json!([0.20, 0.24, 0.29]);
    floor["roughness"] = json!(0.85);
    a["scene"]["materials"] = json!([hero, floor]);
    a["scene"]["lights"] = json!([
        {"kind":"directional","travel_direction":[0.5,1,0.7],"radiance":[3.2,2.9,2.5]},
        {"kind":"point","position":[-3,-3,-2],"intensity":[25,30,45],"min_distance":0.1},
        {"kind":"directional","travel_direction":[-1,0.3,-0.8],"radiance":[1.2,1.6,2.4]}
    ]);
    a["textures"] = json!([
        texture(
            size,
            size,
            base,
            json!({"kind":"color","gamut_id":0,"transfer":"srgb"})
        ),
        texture(size, size, orm, json!({"kind":"data"})),
        texture(size, size, normal, json!({"kind":"data"}))
    ]);
    let path = dir.join("native-textured-studio.exr");
    a["path"] = json!(path);
    std::fs::write(
        dir.join("native-textured-studio-input.json"),
        serde_json::to_vec_pretty(&a).unwrap(),
    )
    .unwrap();
    let r = run(&mut Session::new(), &a).unwrap();
    assert!(r["stats"]["textured_subsamples"].as_u64().unwrap() > 1000);
    std::fs::write(
        dir.join("native-textured-studio-report.json"),
        serde_json::to_vec_pretty(&r).unwrap(),
    )
    .unwrap();
}

#[test]
fn strict_tiff_rejects_nonopaque_rgba_and_oriented_or_conflicting_color_tags() {
    use tiff::{
        encoder::{
            colortype::{RGB8, RGBA8},
            Rational, TiffEncoder,
        },
        tags::Tag,
    };
    let d = FixtureDir::new("texture-tiff-tags");
    let alpha = d.file("alpha.tiff");
    let orient = d.file("oriented.tiff");
    let chroma = d.file("chroma.tiff");
    {
        let mut enc = TiffEncoder::new(std::fs::File::create(&alpha).unwrap()).unwrap();
        let mut img = enc.new_image::<RGBA8>(1, 1).unwrap();
        img.encoder()
            .write_tag(Tag::ExtraSamples, &[2u16][..])
            .unwrap();
        img.write_data(&[255, 255, 255, 128]).unwrap();
    }
    {
        let mut enc = TiffEncoder::new(std::fs::File::create(&orient).unwrap()).unwrap();
        let mut img = enc.new_image::<RGB8>(1, 1).unwrap();
        img.encoder().write_tag(Tag::Orientation, 3u16).unwrap();
        img.write_data(&[255, 255, 255]).unwrap();
    }
    {
        let mut enc = TiffEncoder::new(std::fs::File::create(&chroma).unwrap()).unwrap();
        let mut img = enc.new_image::<RGB8>(1, 1).unwrap();
        img.encoder()
            .write_tag(
                Tag::Unknown(318),
                &[
                    Rational {
                        n: 32168,
                        d: 100000,
                    },
                    Rational {
                        n: 33767,
                        d: 100000,
                    },
                ][..],
            )
            .unwrap();
        img.write_data(&[255, 255, 255]).unwrap();
    }
    for path in [&alpha, &orient, &chroma] {
        let input:TextureInput=serde_json::from_value(json!({"source":{"kind":"tiff","path":path},"domain":{"kind":"color","gamut_id":0,"transfer":"linear"}})).unwrap();
        assert!(TextureSet::prepare(&[input], 0).is_err(), "{path}");
    }
    // Same declared AP1 white tag is admissible when source primaries match
    // caller declaration. Raw constant white remains white in AP1.
    let input:TextureInput=serde_json::from_value(json!({"source":{"kind":"tiff","path":chroma},"domain":{"kind":"color","gamut_id":3,"transfer":"linear"}})).unwrap();
    assert!(TextureSet::prepare(&[input], 3).is_ok());
}
