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
