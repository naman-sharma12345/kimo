//! Tests of the public graph node against independent optical formulas.
use kimo_core::{
    commands::{dispatch, Session},
    effects::Frame,
    quality,
    vfx_graph::{parse_graph, run_graph, validate},
};
use serde_json::{json, Value};

fn graph(src: [f32; 4], depth: [f32; 4], params: Value) -> Value {
    json!({"nodes":[{"id":"src","type":"solid","params":{"color":src}},
       {"id":"z","type":"solid","params":{"color":depth}},
       {"id":"fog","type":"volume_scatter","inputs":{"source":"src","depth":"z"},"params":params}],"output":"fog"})
}
fn render(g: &Value, w: usize, h: usize, t: f64) -> Frame {
    run_graph(&g.to_string(), &Frame::new(w, h), None, t, 21).unwrap()
}
fn center(g: &Value, t: f64) -> [f32; 4] {
    render(g, 1, 1, t).d[..4].try_into().unwrap()
}
fn close(actual: f32, expected: f64, tol: f64) {
    assert!(
        ((actual as f64) - expected).abs() < tol,
        "{} != {} (tol {})",
        actual,
        expected,
        tol
    )
}
const BLACK: [f32; 4] = [0., 0., 0., 1.];

#[test]
fn homogeneous_medium_matches_closed_form_and_normalized_depth() {
    let g = graph(
        [0.8, 0.4, 0.2, 1.],
        [0.5, 0.0, 0.0, 1.],
        json!({
        "density":std::f64::consts::LN_2/3.,"z_near":1,"z_far":5,"fog_color":[0.2,0.6,0.8]}),
    );
    let q = center(&g, 0.);
    for (a, b) in q.iter().zip([0.5, 0.5, 0.5, 1.]) {
        close(*a, b, 2e-6);
    }
    let mut p = g.clone();
    p["nodes"][2]["params"]["output"] = json!("transmittance");
    close(center(&p, 0.)[0], 0.5, 2e-6);
    // Bright-near, same physical camera depth by different data channel.
    p["nodes"][1]["params"]["color"] = json!([0.8, 0.5, 0.1, 1.]);
    p["nodes"][2]["params"]["channel"] = json!("green");
    p["nodes"][2]["params"]["near"] = json!("bright");
    close(center(&p, 0.)[0], 0.5, 2e-6);
}

#[test]
fn perspective_rays_integrate_exponential_height_analytically() {
    let g = graph(
        BLACK,
        [2., 0., 0., 1.],
        json!({"depth_units":"camera_z","z_near":0,"z_far":6,
        "density":0.25,"height_falloff":0.7,"fov_y":90,"output":"transmittance"}),
    );
    let q = render(&g, 1, 2, 0.);
    // At normalized rows .25/.75 and vertical FOV 90, slopes are +/- .5.
    // Camera-space y on z=2 plane is +1/-1; actual ray length is sqrt(5).
    for (row, dy) in [1f64, -1.].iter().enumerate() {
        let a = -0.7 * dy;
        let integral = 0.25 * 5f64.sqrt() * a.exp_m1() / a;
        close(q.d[4 * row], (-integral).exp(), 1e-6);
    }
    assert!(q.d[0] > q.d[4]); // upper ray has less fog than ground-facing ray
}

#[test]
fn local_light_respects_visible_surface_and_agrees_with_dense_numeric_oracle() {
    let light = json!({"position":[0.,0.,4.],"color":[1.,0.5,0.25],"intensity":2.,
        "radius":0.7,"range":1.6,"anisotropy":0.,"samples":32});
    let p = json!({"depth_units":"camera_z","z_near":0,"z_far":10,"density":0.15,
        "fog_color":[0,0,0],"light":light});
    let behind = graph(BLACK, [6., 0., 0., 1.], p.clone());
    let near = graph(BLACK, [1., 0., 0., 1.], p.clone());
    assert_eq!(center(&near, 0.), BLACK); // ray ends before luminous sphere
    let got = center(&behind, 0.);
    let n = 100_000;
    let step = 6. / n as f64;
    let mut expected = 0.;
    // Independent brute-force full-ray Riemann integral, not the engine's
    // sphere clipping or exact optical segment weights. Isotropic lighting.
    for i in 0..n {
        let z = (i as f64 + 0.5) * step;
        let r = (z - 4.).abs();
        if r >= 1.6 {
            continue;
        }
        let taper = (1. - r * r / (1.6 * 1.6)).powi(2);
        expected +=
            0.15 * (-0.15 * z).exp() * (-0.15 * r).exp() * 2. * taper / (r * r + 0.7 * 0.7) * step;
    }
    assert!(expected > 0.15);
    for (c, m) in [1., 0.5, 0.25].iter().enumerate() {
        close(got[c], expected * m, 0.002);
    }
    // A surface at the near edge receives less light than a farther ray.
    let partial = graph(BLACK, [3.2, 0., 0., 1.], p);
    assert!(center(&partial, 0.)[0] > 0. && center(&partial, 0.)[0] < got[0]);
    assert_eq!(center(&behind, 0.), got);
}

#[test]
fn linear_light_hdr_coverage_and_explicit_fog_layer_are_distinct() {
    let _guard = quality::enter(true, 3);
    let p = json!({"z_near":0,"z_far":2,"density":std::f64::consts::LN_2,
        "fog_color":[0.1,3.0,0.4]});
    let g = graph([1., 0.5, 0.1, 0.3], [0.5, 0., 0., 1.], p.clone());
    let q = center(&g, 0.);
    for (c, v) in [1., 0.5, 0.1].iter().enumerate() {
        let f = [0.1, 3.0, 0.4][c] as f32;
        close(
            q[c],
            quality::to_srgb(quality::to_linear(*v) * 0.5 + f * 0.5) as f64,
            2e-5,
        )
    }
    close(q[3], 0.3, 2e-7);
    assert!(q[1] > 1.);
    let hidden = graph([7., 8., 9., 0.], [0.5, 0., 0., 1.], p);
    assert_eq!(center(&hidden, 0.), [0.; 4]);
    let mut fog = hidden;
    fog["nodes"][2]["params"]["output"] = json!("fog");
    let layer = center(&fog, 0.);
    close(layer[3], 0.5, 1e-6);
    close(layer[1], quality::to_srgb(3.0) as f64, 1e-6);
}

#[test]
fn density_map_missing_depth_and_zero_density_are_defined() {
    let mut g = graph(
        [0.2, 0.3, 0.4, 0.7],
        [0.1, 0., 0., 0.],
        json!({
        "density":1.,"z_near":0.,"z_far":2.,"output":"transmittance"}),
    );
    close(center(&g, 0.)[0], (-2f64).exp(), 1e-6);
    g["nodes"][2]["params"]["missing_depth"] = json!("skip");
    assert_eq!(center(&g, 0.), [1.; 4]);
    g["nodes"][2]["params"]["missing_depth"] = json!("near");
    assert_eq!(center(&g, 0.), [1.; 4]);
    g["nodes"][2]["params"]["channel"] = json!("alpha");
    g["nodes"][1]["params"]["color"] = json!([0., 0., 0., 0.5]);
    g["nodes"][2]["params"]["density_channel"] = json!("green");
    g["nodes"][2]["inputs"]["density"] = json!("mask");
    g["nodes"]
        .as_array_mut()
        .unwrap()
        .push(json!({"id":"mask","type":"solid","params":{"color":[1.,0.25,1.,1.]}}));
    close(center(&g, 0.)[0], (-0.25f64).exp(), 1e-6);
    g["nodes"][3]["params"]["color"] = json!([1., 1., 1., 0.]);
    assert_eq!(center(&g, 0.), [1.; 4]);
    g["nodes"][2]["params"]["output"] = json!("composite");
    let q = center(&g, 0.);
    assert_eq!(q, [0.2, 0.3, 0.4, 0.7]); // identity when density is absent/zero
}

#[test]
fn burst_height_gradient_finite_and_local_emitter_parameters_keyframe() {
    let g = graph(
        BLACK,
        [1., 0., 0., 1.],
        json!({"z_near":0,"z_far":10000,"density":1000,
        "height_falloff":100,"fov_y":174,"output":"transmittance"}),
    );
    let q = render(&g, 9, 9, 0.);
    assert!(q.d.iter().all(|x| x.is_finite() && (0.0..=1.).contains(x)));
    let p = json!({"z_near":0,"z_far":8,"density":0.2,"fog_color":[0,0,0],
        "light":{"position":[{"base":0,"keys":[{"t":0,"v":0,"ease":"linear"},{"t":1,"v":8,"ease":"linear"}]},0,4],
            "intensity":3,"range":2,"radius":0.45}});
    let moving = graph(BLACK, [1., 0., 0., 1.], p);
    assert!(center(&moving, 0.)[0] > 0.1);
    assert_eq!(center(&moving, 1.), BLACK);
}

#[test]
fn rejects_bad_params_wiring_without_mutating_project() {
    for params in [
        json!({"bogus":1}),
        json!({"near":"bright","depth_units":"camera_z"}),
        json!({"output":"image"}),
        json!({"z_near":3,"z_far":2}),
        json!({"fov_y":0}),
        json!({"channel":12}),
        json!({"density":null}),
        json!({"density":-1}),
        json!({"fog_color":[1,2]}),
        json!({"light":{"samples":33}}),
        json!({"light":{"samples":4.5}}),
        json!({"light":{"radius":2,"range":2}}),
        json!({"light":{"extra":true}}),
        json!({"light":{"position":[0,0]} }),
        json!({"height_falloff":-0.1}),
    ] {
        let g = graph(BLACK, [0., 0., 0., 1.], params);
        let e = validate(&parse_graph(&g).unwrap()).unwrap_err();
        assert!(e.contains("fog"), "{e}");
    }
    let mut g = graph(BLACK, [0., 0., 0., 1.], json!({}));
    g["nodes"][2]["inputs"]
        .as_object_mut()
        .unwrap()
        .remove("depth");
    assert!(validate(&parse_graph(&g).unwrap())
        .unwrap_err()
        .contains("depth"));
    let mut ss = Session::new();
    let catalog = dispatch(&mut ss, "vfx_graph_describe", &json!({})).unwrap();
    assert!(catalog["catalog"]
        .as_str()
        .unwrap()
        .contains("volume_scatter"));
    let track = dispatch(&mut ss, "add_track", &json!({})).unwrap();
    let cid = dispatch(
        &mut ss,
        "add_shape",
        &json!({"track_id":track["track_id"],"start":0,"duration":2,
        "shape":"rect","width":16,"height":16}),
    )
    .unwrap()["clip_id"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(dispatch(&mut ss, "add_vfx_graph", &json!({"clip_id":cid,"graph":g})).is_err());
    assert!(ss.project.find_clip(&cid).unwrap().effects.is_empty());
}

#[test]
fn nonfinite_depth_samples_never_poison_neighboring_pixels() {
    let mut map = Frame::new(5, 1);
    for (p, z) in map
        .d
        .chunks_exact_mut(4)
        .zip([0.1, 0.5, f32::NAN, f32::INFINITY, 0.9])
    {
        p.copy_from_slice(&[z, 0., 0., 1.]);
    }
    let mut g = graph(
        BLACK,
        [0., 0., 0., 1.],
        json!({
            "missing_depth":"skip","output":"transmittance","density":0.5,"z_near":0,"z_far":5
        }),
    );
    g["nodes"][2]["inputs"]["depth"] = json!("__frame__");
    let a = run_graph(&g.to_string(), &map, None, 0., 1).unwrap();
    let b = run_graph(&g.to_string(), &map, None, 0., 32).unwrap();
    assert_eq!(a.d, b.d);
    assert!(a.d.iter().all(|x| x.is_finite()));
    assert_eq!(&a.d[8..16], &[1.; 8]);
    assert!(a.d[0] < 1. && a.d[4] < a.d[0] && a.d[16] < a.d[4]);
}

#[test]
fn narrow_emitter_resolves_peak_with_bounded_samples() {
    // Former uniform distance midpoints overestimated the .015-radius case
    // by almost 3x. Compare the nonuniform 32-interval rule to an independent
    // dense midpoint integral over the full visible ray. Also stress the
    // smallest declared radius, without increasing the engine sample budget.
    for (radius, strength, tolerance) in [(0.015_f64, 0.015_f64, 0.012_f64), (0.001, 0.001, 0.03)] {
        let sigma = 0.15_f64;
        let depth = 6.5_f64;
        let emitter_z = 4.0_f64;
        let range = 3.0_f64;
        let g = graph(
            BLACK,
            [depth as f32, 0., 0., 1.],
            json!({
                "depth_units":"camera_z","z_near":0,"z_far":10,"density":sigma,
                "fog_color":[0,0,0],"light":{"position":[0,0,emitter_z],"color":[1,1,1],
                "intensity":strength,"radius":radius,"range":range,"anisotropy":0,"samples":32}
            }),
        );
        let n = 500_000usize;
        let step = depth / n as f64;
        let mut reference = 0.;
        for i in 0..n {
            let z = (i as f64 + 0.5) * step;
            let r = (z - emitter_z).abs();
            if r < range {
                reference += sigma
                    * (-sigma * z).exp()
                    * (-sigma * r).exp()
                    * strength
                    * (1. - r * r / (range * range)).powi(2)
                    / (r * r + radius * radius)
                    * step;
            }
        }
        assert!(reference > 0.2);
        let got = center(&g, 0.);
        let rel = (got[0] as f64 / reference - 1.).abs();
        assert!(
            rel < tolerance,
            "radius {radius}: got {}, reference {reference}, relative error {rel}",
            got[0]
        );
        assert_eq!(got, center(&g, 0.), "repeat determinism");
        assert_eq!(got[3], 1.);
    }
}

#[test]
fn explicit_curves_are_strict_before_attachment_and_at_runtime() {
    let mut ss = Session::new();
    let tr = dispatch(&mut ss, "add_track", &json!({})).unwrap()["track_id"].clone();
    let clip = dispatch(
        &mut ss,
        "add_shape",
        &json!({
            "track_id":tr,"start":0,"duration":2,"shape":"rect","width":16,"height":16
        }),
    )
    .unwrap()["clip_id"]
        .clone();
    let before = serde_json::to_vec(&ss.project).unwrap();
    let undo = ss.undo.len();
    let invalid = [
        json!({"density":{"base":0.06,"keyframes":[{"t":1,"v":0.2}]}}),
        json!({"density":{"base":0.06,"keys":[{"t":1,"v":0.2},{"t":0,"v":0.1}]}}),
        json!({"density":{"base":0.06,"keys":[{"t":1,"v":0.2},{"t":1,"v":0.1}]}}),
        json!({"density":{"base":0.06,"keys":[{"t":0,"v":0.1},{"t":1,"v":-0.1}]}}),
        json!({"density":{"base":0.06,"keys":[{"t":0,"v":0.1,"easing":"linear"}]}}),
        json!({"density":{"base":0.06,"keys":[{"t":0,"v":0.1,"ease":"not_ease"}]}}),
        json!({"density":{"base":0.06,"keys":[{"t":0,"v":0.1,"bez":[0,0,2,1]}]}}),
        json!({"density":{"base":0.06,"keys":[{"t":0,"v":0.1,"out":{"dt":0.2,"dv":0.1,"extra":0}}]}}),
        json!({"density":{"base":0.06,"keys":[{"t":0,"v":0.1,"out":{"dt":-0.2,"dv":0.1}}]}}),
        json!({"density":{"base":0.06,"expr":[{"op":"sin","freq":1,"amp":0.01}]}}),
        json!({"light":{"samples":{"base":16}}}),
        json!({"light":{"radius":{"base":0.25,"keys":[{"t":0,"v":0.25},{"t":1,"v":2}]},"range":1}}),
        json!({"z_near":{"base":1,"keys":[{"t":0,"v":1},{"t":1,"v":4}]},"z_far":3}),
        json!({"fog_color":[0.1,0.2,{"base":0.3,"keys":[{"t":1,"v":65}]}]}),
    ];
    for params in invalid {
        let g = graph(BLACK, [1., 0., 0., 1.], params);
        let why = validate(&parse_graph(&g).unwrap()).unwrap_err();
        assert!(why.contains("fog"), "{why}");
        assert!(dispatch(&mut ss, "add_vfx_graph", &json!({"clip_id":clip,"graph":g})).is_err());
        assert_eq!(serde_json::to_vec(&ss.project).unwrap(), before);
        assert_eq!(ss.undo.len(), undo);
    }
    let mut typo = graph(BLACK, [1., 0., 0., 1.], json!({}));
    typo["nodes"][2]["parameters"] = json!({"density":1});
    assert!(parse_graph(&typo)
        .err()
        .unwrap()
        .contains("unknown volume_scatter field"));
    assert!(dispatch(
        &mut ss,
        "add_vfx_graph",
        &json!({"clip_id":clip,"graph":typo})
    )
    .is_err());
    assert_eq!(serde_json::to_vec(&ss.project).unwrap(), before);

    // Existing graph node metadata remains accepted; strictness is opt-in by
    // the *new* volume kind, not a migration of other saved effects.
    let mut valid = graph(
        BLACK,
        [1., 0., 0., 1.],
        json!({"z_near":0,"z_far":2,
        "density":{"base":0.1,"keys":[{"t":0,"v":0.1,"bez":[0.25,0.25,0.75,0.75]},
            {"t":1,"v":0.3}]},"output":"transmittance"}),
    );
    valid["nodes"][0]["metadata"] = json!({"label":"legacy"});
    assert!(validate(&parse_graph(&valid).unwrap()).is_ok());
    close(center(&valid, 0.5)[0], (-0.4_f64).exp(), 1e-6);

    // Key endpoints are valid, but an explicit easing overshoots the domain
    // between them. Runtime must fail rather than exporting incorrect pixels.
    let overshoot = graph(
        BLACK,
        [1., 0., 0., 1.],
        json!({
            "light":{"anisotropy":{"base":0.9,"keys":[{"t":0,"v":0.9,"ease":"out_back"},
                    {"t":1,"v":0.95}]}}
        }),
    );
    assert!(validate(&parse_graph(&overshoot).unwrap()).is_ok());
    let result = run_graph(&overshoot.to_string(), &Frame::new(1, 1), None, 0.6, 21);
    assert!(result.err().unwrap().contains("anisotropy"));
}
