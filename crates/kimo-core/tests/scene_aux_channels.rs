//! Analytical planar surfaces in a real perspective camera. Geometry stops
//! halfway through one raster pixel so double alpha or center-only ID tests fail.
use kimo_core::{
    commands::{Session, dispatch},
    effects::Frame,
    keyframe::Prop,
    render,
};
use serde_json::{Value, json};
fn call(s: &mut Session, cmd: &str, args: Value) -> Value {
    dispatch(s, cmd, &args).unwrap_or_else(|e| panic!("{cmd}: {e}"))
}
fn face(id: u16, z: f64, right: f64) -> Value {
    // f=16 px (32x32 at 90°); view depth=f+z. Invert the projection.
    let k = (16. + z) / 16.;
    let (l, r, t, b) = ((8.5 - 16.) * k, (right - 16.) * k, -6. * k, 6. * k);
    json!({"kind":"mesh","object_id":id,"color":[0.7,0.2,0.1],"tris":[
        [l,t,z, r,t,z, r,b,z], [l,t,z, r,b,z, l,b,z]
    ]})
}
fn scene() -> (Session, String) {
    let mut s = Session::new();
    call(
        &mut s,
        "project_set",
        json!({"width":32,"height":32,"fps":24}),
    );
    call(
        &mut s,
        "set_color_pipeline",
        json!({"settings":{"enabled":true,"working_gamut":0}}),
    );
    s.project.camera.insert("cam_fov".into(), Prop::new(90.));
    let track = call(&mut s, "add_track", json!({}))["track_id"].clone();
    let c = call(
        &mut s,
        "add_scene3d",
        json!({"track_id":track,"start":2,"duration":2,"config":{
            "ssaa":2,"look":"studio","shadows":false,"ao":0,"dof":0,"env":0,
            "objects":[face(65000,-4.,16.5),face(19,4.,24.)]
        }}),
    );
    (s, c["clip_id"].as_str().expect("clip_id").into())
}
fn effect(s: &mut Session, clip: &str, k: &str, params: Value) {
    call(
        s,
        "add_effect",
        json!({"clip_id":clip,"kind":k,"params":params}),
    );
}
fn frame(s: &Session, time: f64) -> Result<Frame, String> {
    render::render_frame_opts(&s.project, time, &render::Cache::new(), true)
}
fn sample(f: &Frame, x: usize) -> [f32; 4] {
    let n = (16 * f.w + x) * 4;
    f.d[n..n + 4].try_into().unwrap()
}
fn near(a: f32, b: f32) {
    assert!((a - b).abs() < 3e-4, "{a} != {b}");
}
#[test]
fn camera_z_is_raw_not_a_depth_colormap_or_a_color_profile() {
    let (mut s, c) = scene();
    effect(
        &mut s,
        &c,
        "3d_channel_extract",
        json!({"channel":0,"black_point":0,"white_point":1,"clamp_output":0,"antialias":0}),
    );
    let f = frame(&s, 2.5).unwrap();
    for (x, z) in [(12, 12.), (20, 20.)] {
        let px = sample(&f, x);
        for v in &px[..3] {
            near(*v, z);
        }
        near(px[3], 1.);
    }
}
#[test]
fn depth_and_labeled_id_mattes_resolve_actual_subsample_visibility() {
    for (kind, params, expected) in [
        (
            "depth_matte",
            json!({"depth":16,"feather":0}),
            [0., 0., 0.5, 1.],
        ),
        (
            "id_matte",
            json!({"id_selection":65000,"use_coverage":1}),
            [0.5, 1., 0.5, 0.],
        ),
        (
            "id_matte",
            json!({"id_selection":19,"use_coverage":1}),
            [0., 0., 0.5, 1.],
        ),
    ] {
        let (mut s, c) = scene();
        effect(&mut s, &c, kind, params);
        call(
            &mut s,
            "set_property",
            json!({"clip_id":c,"property":"x","value":3}),
        );
        let f = frame(&s, 2.5).unwrap();
        for (x, a) in [8usize, 12, 16, 20].into_iter().zip(expected) {
            near(sample(&f, x + 3)[3], a);
        }
    }
}
#[test]
fn unsupported_or_unregistered_passes_do_not_silently_render_beauty() {
    for mode in [
        "missing_label",
        "translucent",
        "temporal",
        "warped",
        "unsupported",
    ] {
        let (mut s, c) = scene();
        let clip = s.project.find_clip_mut(&c).unwrap();
        let kimo_core::model::Source::Scene3D(sc) = &mut clip.source else {
            unreachable!()
        };
        match mode {
            "missing_label" => sc.objects[0].object_id = None,
            "translucent" => sc.objects[0].opacity = 0.5,
            "temporal" => sc.shutter_deg = 180.,
            "warped" => effect(&mut s, &c, "twirl", json!({"angle":45})),
            _ => (),
        }
        effect(
            &mut s,
            &c,
            "id_matte",
            json!({"id_selection":19,"aux_channel":if mode=="unsupported"{1}else{0}}),
        );
        let e = frame(&s, 2.5).err().unwrap();
        assert!(
            e.contains("object_id")
                || e.contains("flat visibility")
                || e.contains("image-space")
                || e.contains("not available"),
            "{mode}: {e}"
        );
    }
}

#[test]
fn moving_geometry_and_frozen_picture_use_the_identical_source_clock() {
    let (mut s, c) = scene();
    let clip = s.project.find_clip_mut(&c).unwrap();
    let kimo_core::model::Source::Scene3D(sc) = &mut clip.source else {
        unreachable!()
    };
    sc.objects[0].keys = serde_json::from_value(json!([
        {"t":0,"pos":[0,0,0]},{"t":1,"pos":[24,0,0]}
    ]))
    .unwrap();
    effect(
        &mut s,
        &c,
        "id_matte",
        json!({"id_selection":65000,"use_coverage":1}),
    );
    // Clip starts at 2s; the near surface leaves screen x=12 by local time 1.
    near(sample(&frame(&s, 2.).unwrap(), 12)[3], 1.);
    near(sample(&frame(&s, 3.).unwrap(), 12)[3], 0.);
    call(
        &mut s,
        "set_time_mode",
        json!({"clip_id":c,"mode":"freeze","at":0}),
    );
    near(sample(&frame(&s, 3.).unwrap(), 12)[3], 1.);
}

#[test]
fn multiworker_export_accounts_for_the_scene_auxiliary_samples() {
    let (mut s, c) = scene();
    let base = render::frame_buffers(&s.project);
    effect(&mut s, &c, "id_matte", json!({"id_selection":19}));
    assert!(
        render::frame_buffers(&s.project) > base,
        "auxiliary sample planes need a larger worker envelope"
    );
}

fn normal_effect(s: &mut Session, c: &str, aa: bool) {
    effect(
        s,
        c,
        "3d_channel_extract",
        json!({"channel":3,"black_point":0,"white_point":1,"antialias":if aa{1}else{0}}),
    );
}
fn check_rgba(got: [f32; 4], expected: [f32; 4]) {
    for (u, v) in got.into_iter().zip(expected) {
        near(u, v);
    }
}
#[test]
fn normals_follow_mirrored_nonuniform_geometry_and_camera_rotation() {
    let norm = |v: [f64; 3]| {
        let l = v.iter().map(|x| x * x).sum::<f64>().sqrt();
        v.map(|x| x / l)
    };
    // Object plane z=.5*x+.25*y, then scale (-2,3,.5) => world
    // z=-.125*x+y/24. Facing camera gives normal (-.125, 1/24, -1).
    let p = |x: f64, y: f64| [x, y, 0.5 * x + 0.25 * y];
    let tri = |a: [f64; 3], b: [f64; 3], c: [f64; 3]| {
        (0..3).flat_map(|i| [a, b, c][i]).collect::<Vec<_>>()
    };
    let (sn, cs) = 12f64.to_radians().sin_cos();
    let [x, y, z] = norm([-0.125, 1. / 24., -1.]);
    let nv = [cs * x - sn * z, y, sn * x + cs * z];
    let want = [
        (nv[0] * 0.5 + 0.5) as f32,
        (nv[1] * 0.5 + 0.5) as f32,
        (nv[2] * 0.5 + 0.5) as f32,
        1.,
    ];
    for look in ["studio", "basic"] {
        let (mut s, c) = scene();
        call(&mut s, "project_set", json!({"render_quality":"current"}));
        s.project.camera.insert("cam_pan".into(), Prop::new(12.));
        let clip = s.project.find_clip_mut(&c).unwrap();
        let kimo_core::model::Source::Scene3D(sc) = &mut clip.source else {
            unreachable!()
        };
        sc.look = look.into();
        sc.ssaa = 3;
        sc.objects=serde_json::from_value(json!([{
            "kind":"mesh","scale":[-2,3,0.5],"tris":[tri(p(-20.,-20.),p(20.,-20.),p(20.,20.)),tri(p(-20.,-20.),p(20.,20.),p(-20.,20.))]
        }])).unwrap();
        normal_effect(&mut s, &c, true);
        check_rgba(sample(&frame(&s, 2.5).unwrap(), 16), want);
    }
}

// Perspective inversion for the back plate z=0.75*x+4. Its facing normal
// is (0.6,0,-0.8) regardless of illumination or pixel location.
fn sloped_back_plate() -> Value {
    let p = |sx: f64, sy: f64| {
        let u = sx - 16.;
        let x = u * 20. / (16. - 0.75 * u);
        let z = 0.75 * x + 4.;
        [x, (sy - 16.) * (16. + z) / 16., z]
    };
    let tri =
        |a: [f64; 3], b: [f64; 3], c: [f64; 3]| a.into_iter().chain(b).chain(c).collect::<Vec<_>>();
    let (a, b, c, d) = (p(8.5, 10.), p(24., 10.), p(24., 22.), p(8.5, 22.));
    json!({"kind":"mesh","object_id":19,"color":[0.1,0.3,0.9],"tris":[tri(a,b,c),tri(a,c,d)]})
}
fn normal_edge_scene() -> (Session, String) {
    let (mut s, c) = scene();
    call(&mut s, "project_set", json!({"render_quality":"current"}));
    let clip = s.project.find_clip_mut(&c).unwrap();
    let kimo_core::model::Source::Scene3D(sc) = &mut clip.source else {
        unreachable!()
    };
    sc.ssaa = 4;
    sc.objects[1] = serde_json::from_value(sloped_back_plate()).unwrap();
    (s, c)
}
#[test]
fn real_normal_cones_resolve_silhouette_and_two_visible_surfaces() {
    for invert in [false, true] {
        let (mut s, c) = normal_edge_scene();
        effect(
            &mut s,
            &c,
            "normal_direction_matte",
            json!({"polar":0,"cone_angle":10,"angular_feather":0,"invert":if invert{1}else{0}}),
        );
        let f = frame(&s, 2.5).unwrap();
        let expected = if invert {
            [0., 0., 0.5, 1.]
        } else {
            [0.5, 1., 0.5, 0.]
        };
        for (x, a) in [8, 12, 16, 20].into_iter().zip(expected) {
            near(sample(&f, x)[3], a);
        }
    }
    let (mut s, c) = normal_edge_scene();
    normal_effect(&mut s, &c, true);
    let f = frame(&s, 2.5).unwrap();
    check_rgba(sample(&f, 4), [0., 0., 0., 0.]);
    check_rgba(sample(&f, 8), [0.25, 0.25, 0., 0.5]);
    check_rgba(sample(&f, 12), [0.5, 0.5, 0., 1.]);
    check_rgba(sample(&f, 16), [0.65, 0.5, 0.05, 1.]);
    check_rgba(sample(&f, 20), [0.8, 0.5, 0.1, 1.]);
}

#[test]
fn undefined_normal_transforms_are_rejected_rather_than_fabricated() {
    let (mut s, c) = scene();
    let clip = s.project.find_clip_mut(&c).unwrap();
    let kimo_core::model::Source::Scene3D(sc) = &mut clip.source else {
        unreachable!()
    };
    sc.objects[0].scale[0] = 0.;
    normal_effect(&mut s, &c, false);
    assert!(frame(&s, 2.5).err().unwrap().contains("singular"));
}

#[test]
fn angular_feather_is_in_degrees_with_controllable_facing_axis() {
    let (mut s, c) = normal_edge_scene();
    let angle = 0.8f64.acos().to_degrees();
    effect(
        &mut s,
        &c,
        "normal_direction_matte",
        json!({"polar":0,"cone_angle":angle,"angular_feather":12}),
    );
    let f = frame(&s, 2.5).unwrap();
    near(sample(&f, 12)[3], 1.);
    near(sample(&f, 20)[3], 0.5);
    near(sample(&f, 16)[3], 0.75);
    let (mut s, c) = normal_edge_scene();
    effect(
        &mut s,
        &c,
        "normal_direction_matte",
        json!({"polar":angle,"azimuth":0,"cone_angle":1}),
    );
    let f = frame(&s, 2.5).unwrap();
    near(sample(&f, 12)[3], 0.);
    near(sample(&f, 20)[3], 1.);
}

#[test]
fn invisible_holdout_has_no_normal_even_when_it_writes_nearest_depth() {
    let (mut s, c) = scene();
    call(&mut s, "project_set", json!({"render_quality":"current"}));
    let clip = s.project.find_clip_mut(&c).unwrap();
    let kimo_core::model::Source::Scene3D(sc) = &mut clip.source else {
        unreachable!()
    };
    let mut h = face(23, -8., 16.5);
    h["holdout"] = json!(true);
    sc.objects.push(serde_json::from_value(h).unwrap());
    normal_effect(&mut s, &c, true);
    let f = frame(&s, 2.5).unwrap();
    check_rgba(sample(&f, 12), [0., 0., 0., 0.]);
    check_rgba(sample(&f, 20), [0.5, 0.5, 0., 1.]);
}

#[test]
fn normal_readbacks_do_not_invent_a_plane_for_bitmap_or_warped_sources() {
    let (mut s, c) = scene();
    effect(&mut s, &c, "twirl", json!({"angle":20}));
    effect(
        &mut s,
        &c,
        "normal_direction_matte",
        json!({"cone_angle":30}),
    );
    assert!(frame(&s, 2.5).err().unwrap().contains("image-space"));
    let mut s = Session::new();
    call(
        &mut s,
        "project_set",
        json!({"width":32,"height":32,"fps":24}),
    );
    let tr = call(&mut s, "add_track", json!({}))["track_id"].clone();
    let c = call(
        &mut s,
        "add_clip",
        json!({"track_id":tr,"source_type":"solid","color":[1,0,0],"start":0,"duration":2}),
    )["clip_id"]
        .as_str()
        .unwrap()
        .to_owned();
    effect(&mut s, &c, "normal_direction_matte", json!({}));
    let error = frame(&s, 1.).err().expect("unregistered solid must not invent an auxiliary plane");
    assert!(error.contains("no registered auxiliary passes: use native Scene3D or attach_flat_exr_aux on an exact registered EXR picture"), "unexpected auxiliary source diagnostic: {error}");
}
