//! Verify the public graph contract, including color math and eager MCP validation.
use kimo_core::{
    commands::{dispatch, Session},
    effects::Frame,
    quality,
    vfx_graph::{parse_graph, run_graph, validate},
};
use serde_json::{json, Value};

fn graph(a: [f32; 4], b: [f32; 4], za: [f32; 4], zb: [f32; 4], params: Value) -> Value {
    json!({"nodes":[{"type":"solid","id":"a","params":{"color":a}},
                    {"type":"solid","id":"b","params":{"color":b}},
                    {"type":"solid","id":"za","params":{"color":za}},
                    {"type":"solid","id":"zb","params":{"color":zb}},
                    {"type":"depth_merge","id":"sorted","inputs":{"a":"a","b":"b","depth_a":"za","depth_b":"zb"},"params":params}],"output":"sorted"})
}
const RED: [f32; 4] = [1., 0., 0., 1.];
const BLUE: [f32; 4] = [0., 0., 1., 1.];
fn data(z: f32) -> [f32; 4] {
    [z, z, z, 1.]
}
fn render(g: &Value, t: f64) -> [f32; 4] {
    let out = run_graph(&g.to_string(), &Frame::new(5, 3), None, t, 31).unwrap();
    let first: [f32; 4] = out.d[..4].try_into().unwrap();
    assert!(out.d.chunks_exact(4).all(|p| p == first));
    first
}
fn close(got: [f32; 4], want: [f32; 4]) {
    for (x, y) in got.iter().zip(want) {
        assert!((x - y).abs() < 1e-4, "{got:?} != {want:?}");
    }
}

#[test]
fn depth_order_handles_unclamped_distances_reverse_z_and_hard_ties() {
    assert_eq!(
        render(&graph(RED, BLUE, data(3.), data(6.), json!({})), 0.),
        RED
    );
    assert_eq!(
        render(
            &graph(RED, BLUE, data(3.), data(6.), json!({"near":"bright"})),
            0.
        ),
        BLUE
    );
    assert_eq!(
        render(&graph(RED, BLUE, data(-4.), data(-4.), json!({})), 0.),
        BLUE
    );
}

#[test]
fn translucent_overlap_is_porter_duff_not_a_color_cut_or_an_alpha_dissolve() {
    let (a, b) = ([1., 0., 0., 0.5], [0., 0., 2., 0.25]);
    close(
        render(&graph(a, b, data(0.), data(1.), json!({})), 0.),
        [0.8, 0., 0.4, 0.625],
    );
    close(
        render(&graph(a, b, data(1.), data(0.), json!({})), 0.),
        [0.6, 0., 0.8, 0.625],
    );
    close(
        render(
            &graph(a, b, data(0.), data(0.), json!({"softness":0.5})),
            0.,
        ),
        [0.7, 0., 0.6, 0.625],
    );
}

#[test]
fn no_hidden_color_or_depth_occluder_leaks_from_zero_coverage() {
    let hidden = [9., 4., 7., 0.];
    assert_eq!(
        render(&graph(hidden, BLUE, data(0.), data(1.), json!({})), 0.),
        BLUE
    );
    assert_eq!(
        render(&graph(RED, hidden, data(1.), data(0.), json!({})), 0.),
        RED
    );
    assert_eq!(
        render(&graph(hidden, hidden, data(0.), data(0.), json!({})), 0.),
        [0.; 4]
    );
}

#[test]
fn maps_use_raw_channel_values_and_positive_bias_favors_b() {
    let (za, zb) = ([0.1, 0.4, 0.9, 1.], [0.75, 0.5, 0.3, 1.]);
    let mut g = graph(
        RED,
        BLUE,
        za,
        zb,
        json!({"channel_a":"green","channel_b":"green","bias":{"base":0.,"keys":[{"t":0.,"v":0.,"ease":"linear"},{"t":1.,"v":0.2,"ease":"linear"}]}}),
    );
    assert_eq!(render(&g, 0.), RED);
    assert_eq!(render(&g, 1.), BLUE);
    g["nodes"][4]["params"] = json!({"channel_a":"blue","channel_b":"red"});
    assert_eq!(render(&g, 0.), BLUE);
    g["nodes"][4]["params"] = json!({"near":"bright","bias":0.7});
    assert_eq!(render(&g, 0.), BLUE);
}

#[test]
fn missing_depth_sorts_behind_valid_depth_except_when_alpha_is_the_scalar() {
    let missing = [0., 0., 0., 0.];
    assert_eq!(
        render(&graph(RED, BLUE, missing, data(1.), json!({})), 0.),
        BLUE
    );
    assert_eq!(
        render(&graph(RED, BLUE, data(1.), missing, json!({})), 0.),
        RED
    );
    assert_eq!(
        render(
            &graph(RED, BLUE, missing, data(1.), json!({"channel_a":"alpha"})),
            0.
        ),
        RED
    );
    assert_eq!(
        render(&graph(RED, BLUE, missing, missing, json!({})), 0.),
        BLUE
    );
}

#[test]
fn diagnostic_order_and_soft_transition_width_are_predictable() {
    let p = json!({"softness":0.4,"output":"order"});
    for (z, w) in [
        (0.2, 0.),
        (0.4, 0.15625),
        (0.5, 0.5),
        (0.6, 0.84375),
        (0.8, 1.),
    ] {
        close(
            render(&graph(RED, BLUE, data(z), data(0.5), p.clone()), 0.),
            [w, w, w, 1.],
        );
    }
}

#[test]
fn srgb_pictures_mix_in_linear_light_but_depth_is_unmodified_data() {
    let _guard = quality::enter(true, 3);
    let g = graph(RED, BLUE, data(0.1), data(0.1), json!({"softness":0.1}));
    close(
        render(&g, 0.),
        [quality::to_srgb(0.5), 0., quality::to_srgb(0.5), 1.],
    );
    let d = graph(
        RED,
        BLUE,
        data(0.4),
        data(0.5),
        json!({"output":"order","softness":0.4}),
    );
    close(render(&d, 0.), [0.15625, 0.15625, 0.15625, 1.]);
}

#[test]
fn mcp_discovers_node_and_rejects_invalid_contract_without_changing_clip() {
    let mut ss = Session::new();
    let catalog = dispatch(&mut ss, "vfx_graph_describe", &json!({})).unwrap();
    assert!(catalog["catalog"].as_str().unwrap().contains("depth_merge"));
    let track = dispatch(&mut ss, "add_track", &json!({})).unwrap();
    let cid=dispatch(&mut ss,"add_shape",&json!({"track_id":track["track_id"],"start":0,"duration":2,"shape":"rect","width":16,"height":16})).unwrap()["clip_id"].as_str().unwrap().to_string();
    for p in [
        json!({"near":"wrong"}),
        json!({"output":2}),
        json!({"channel_b":"depth"}),
        json!({"softness":-0.01}),
        json!({"bias":"zero"}),
        json!({"typo":1}),
        json!([]),
    ] {
        let g = graph(RED, BLUE, data(0.), data(1.), p);
        let e = dispatch(&mut ss, "add_vfx_graph", &json!({"clip_id":cid,"graph":g})).unwrap_err();
        assert!(e.contains("sorted"), "{e}");
    }
    let mut g = graph(RED, BLUE, data(0.), data(1.), json!({}));
    g["nodes"][4]["inputs"]
        .as_object_mut()
        .unwrap()
        .remove("depth_a");
    assert!(validate(&parse_graph(&g).unwrap())
        .unwrap_err()
        .contains("depth_a"));
    g["nodes"][4]["inputs"]["mask"] = json!("za");
    assert!(validate(&parse_graph(&g).unwrap())
        .unwrap_err()
        .contains("unexpected input"));
    assert!(ss.project.find_clip(&cid).unwrap().effects.is_empty());
    let g = graph(RED, BLUE, data(0.), data(1.), json!({}));
    assert!(dispatch(
        &mut ss,
        "add_vfx_graph",
        &json!({"clip_id":cid,"graph":g,"fade":0})
    )
    .unwrap()["effect_id"]
        .is_string());
}

#[test]
fn a_single_frame_interleaves_the_same_two_surfaces_and_handles_missing_samples() {
    // Nine pixels of raw Z data, not nine differently ordered timeline layers.
    let mut src = Frame::new(9, 1);
    for (p, z) in
        src.d
            .chunks_exact_mut(4)
            .zip([0., 0.25, 0.499, 0.5, 0.75, 1., 2., f32::NAN, f32::INFINITY])
    {
        p.copy_from_slice(&[z, 0., 0., 1.]);
    }
    let mut g = graph(RED, BLUE, data(0.), data(0.5), json!({}));
    g["nodes"][4]["inputs"]["depth_a"] = json!("__frame__");
    let out = run_graph(&g.to_string(), &src, None, 0., 0).unwrap();
    for (i, p) in out.d.chunks_exact(4).enumerate() {
        assert_eq!(p, if i < 3 { RED } else { BLUE }, "pixel {i}");
    }
}
