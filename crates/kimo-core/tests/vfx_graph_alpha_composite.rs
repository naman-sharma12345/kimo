use kimo_core::{
    commands::{dispatch, Session},
    effects::Frame,
    quality, vfx_graph,
};
use serde_json::{json, Value};

fn graph(params: Value) -> Value {
    json!({"nodes":[{"id":"comp","type":"alpha_composite","inputs":{"source":"__mask_clip__","backdrop":"__frame__"},"params":params}],"output":"comp"})
}

fn frame(p: &[[f32; 4]]) -> Frame {
    let mut f = Frame::new(p.len(), 1);
    for (d, q) in f.d.chunks_exact_mut(4).zip(p) {
        d.copy_from_slice(q)
    }
    f
}

#[test]
fn all_operators_match_independent_coverage_region_reference() {
    let _q = quality::enter(true, 1);
    let mut s = Vec::new();
    let mut d = Vec::new();
    for sa in [0f32, 0.1, 0.5, 1.] {
        for da in [0f32, 0.25, 0.75, 1.] {
            s.push([1.5, -0.1, 0.75, sa]);
            d.push([0.25, 1.7, 0.1, da]);
        }
    }
    let (source, backdrop) = (frame(&s), frame(&d));
    // Which input "owns" each of three disjoint regions? 0=none, 1=src, 2=dst.
    // Columns: source only, backdrop only, and intersection. Independent oracle
    // for the production implementation's multiplicative Porter-Duff factors.
    for (op, owners) in [
        ("clear", [0, 0, 0]),
        ("source", [1, 0, 1]),
        ("destination", [0, 2, 2]),
        ("source_over", [1, 2, 1]),
        ("destination_over", [1, 2, 2]),
        ("source_in", [0, 0, 1]),
        ("destination_in", [0, 0, 2]),
        ("source_out", [1, 0, 0]),
        ("destination_out", [0, 2, 0]),
        ("source_atop", [0, 2, 1]),
        ("destination_atop", [1, 0, 2]),
        ("xor", [1, 2, 0]),
    ] {
        for space in ["linear", "native"] {
            for opacity in [0., 0.6, 1.] {
                let pic = vfx_graph::run_graph(
                    &graph(json!({"op":op,"space":space,"source_opacity":opacity})).to_string(),
                    &backdrop,
                    Some(&source),
                    0.,
                    0,
                )
                .unwrap();
                for (i, p) in pic.d.chunks_exact(4).enumerate() {
                    let (sa, da) = (f64::from(s[i][3]) * opacity, f64::from(d[i][3]));
                    let mut want = [0f64; 4];
                    let cv = |v| {
                        if space == "linear" {
                            f64::from(quality::to_linear(v))
                        } else {
                            f64::from(v)
                        }
                    };
                    for (owner, area) in
                        owners.iter().zip([sa * (1. - da), da * (1. - sa), sa * da])
                    {
                        let rgb = match owner {
                            1 => s[i],
                            2 => d[i],
                            _ => continue,
                        };
                        want[3] += area;
                        for c in 0..3 {
                            want[c] += area * cv(rgb[c]);
                        }
                    }
                    assert!((f64::from(p[3]) - want[3]).abs() < 2e-7, "{op} {i} alpha");
                    for c in 0..3 {
                        assert!(
                            (cv(p[c]) * f64::from(p[3]) - want[c]).abs() < 5e-6,
                            "{op} {space} {i} {c}"
                        );
                    }
                    if want[3] == 0. {
                        assert_eq!(p, [0.; 4]);
                    }
                }
            }
        }
    }
}

#[test]
fn holdout_uses_alpha_only_and_ignores_hidden_nonfinite_rgb() {
    let _q = quality::enter(true, 1);
    let dst = frame(&[[3., -0.2, 0.55, 0.5], [f32::NAN, 4., 4., 0.]]);
    let src = frame(&[[f32::NAN, f32::NAN, f32::NAN, 0.25], [2., 0.3, -1., 0.8]]);
    let run = |p| vfx_graph::run_graph(&graph(p).to_string(), &dst, Some(&src), 0., 0).unwrap();
    assert_eq!(
        &run(json!({"op":"destination_out"})).d[..4],
        &[3., -0.2, 0.55, 0.375]
    );
    assert_eq!(
        &run(json!({"op":"source_over"})).d[4..],
        &[2., 0.3, -1., 0.8]
    );
}

#[test]
fn shared_node_and_keyframed_opacity_do_not_mutate_inputs() {
    let _q = quality::enter(true, 1);
    let input = Frame::new(2, 1);
    let g=json!({"nodes":[{"id":"p","type":"solid","params":{"color":[2.,-0.5,0.25,0.8]}},
        {"id":"both","type":"alpha_composite","inputs":{"source":"p","backdrop":"p"},
        "params":{"op":"source_out","source_opacity":{"base":0.0,"keys":[{"t":0,"v":0.0,"ease":"linear"},{"t":1,"v":1.0,"ease":"linear"}]}}},
        {"id":"out","type":"alpha_composite","inputs":{"backdrop":"both","source":"p"},"params":{"op":"destination_in"}}],
        "output":"out"}).to_string();
    let out = vfx_graph::run_graph(&g, &input, None, 0.5, 0).unwrap();
    for p in out.d.chunks_exact(4) {
        assert_eq!(&p[..3], &[2., -0.5, 0.25]);
        assert!((p[3] - 0.064).abs() < 1e-6); // (0.8*0.5)*(1-0.8)*0.8
    }
}

#[test]
fn discoverable_and_invalid_controls_fail_loudly() {
    let mut session = Session::new();
    let catalog = dispatch(&mut session, "vfx_graph_describe", &json!({})).unwrap();
    assert!(catalog["catalog"]
        .as_str()
        .unwrap()
        .contains("alpha_composite"));
    let f = Frame::new(2, 1);
    for p in [
        json!({"op":"src_rank"}),
        json!({"space":"gamma22"}),
        json!({"op":2}),
        json!({"source_opacity":1.5}),
        json!({"source_opacity":null}),
        json!({"opacity":0.5}),
    ] {
        assert!(vfx_graph::run_graph(&graph(p).to_string(), &f, Some(&f), 0., 0).is_err());
    }
    let mut extra = graph(json!({}));
    extra["nodes"][0]["inputs"]["mistyped"] = json!("__frame__");
    assert!(vfx_graph::run_graph(&extra.to_string(), &f, Some(&f), 0., 0).is_err());
}
