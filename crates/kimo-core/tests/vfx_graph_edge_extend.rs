//! Exercise public graph and edit-command surfaces; verify source-over changed
//! because the fringe colour was corrected, not because the matte was eroded.
use kimo_core::{
    commands::{dispatch, Session},
    effects::Frame,
    quality,
    vfx_graph::{run_graph, SOURCE_FRAME},
};
use serde_json::{json, Value};

fn graph(params: Value) -> Value {
    json!({"nodes":[{"id":"fringe","type":"edge_extend","inputs":{"source":SOURCE_FRAME},"params":params}],"output":"fringe"})
}
fn run(f: &Frame, p: Value) -> Frame {
    run_graph(&graph(p).to_string(), f, None, 0., 1).unwrap()
}
fn frame(w: usize, data: &[[f32; 4]]) -> Frame {
    assert_ne!(w, 0);
    assert_eq!(data.len() % w, 0);
    Frame {
        w,
        h: data.len() / w,
        d: data.iter().flatten().copied().collect(),
    }
}
fn bits(p: &[f32]) -> Vec<u32> {
    p.iter().map(|v| v.to_bits()).collect()
}

#[test]
fn cutout_replaces_contaminated_rgb_not_alpha_then_composites_as_straight_colour() {
    let _q = quality::enter(false, 3);
    let src = frame(
        5,
        &[
            [0., 1., 0., 0.],
            [0., 1., 0., 0.25],
            [2., -0.2, 0.4, 1.],
            [0., 1., 0., 0.75],
            [0., 1., 0., 0.],
        ],
    );
    let result = run(&src, json!({}));
    for i in 0..5 {
        let p = &result.d[i * 4..i * 4 + 4];
        assert_eq!(p[3].to_bits(), src.d[i * 4 + 3].to_bits());
        assert_eq!(
            &p[..3],
            if (1..=3).contains(&i) {
                &[2., -0.2, 0.4]
            } else {
                &[0., 1., 0.]
            }
        );
    }
    let mut g = graph(json!({}));
    let ns = g["nodes"].as_array_mut().unwrap();
    ns.push(json!({"id":"bg","type":"solid","params":{"color":[0.2,0.3,0.6,1]}}));
    ns.push(json!({"id":"over","type":"blend","inputs":{"a":"bg","b":"fringe"}}));
    g["output"] = json!("over");
    let comp = run_graph(&g.to_string(), &src, None, 0., 1).unwrap();
    let a = 0.25;
    let want = [
        2. * a + 0.2 * (1. - a),
        -0.2 * a + 0.3 * (1. - a),
        0.4 * a + 0.6 * (1. - a),
        1.,
    ];
    for (x, y) in comp.d[4..8].iter().zip(want) {
        assert!((x - y).abs() < 1e-6);
    }
}

#[test]
fn padding_is_explicit_and_respects_radius_and_byte_exact_noops() {
    let src = frame(
        5,
        &[
            [-0.23, 2., 0.9, 0.],
            [3., 4., 5., 0.],
            [-0.11, 1.3, 0.09, 0.95],
            [0., 0.5, 0., 0.2],
            [3., 4., 5., 0.],
        ],
    );
    let dst = run(&src, json!({"target":"fringe_and_padding","radius":1}));
    assert_eq!(bits(&dst.d[..4]), bits(&src.d[..4]));
    assert_eq!(bits(&dst.d[4..7]), bits(&src.d[8..11]));
    assert_eq!(dst.d[7].to_bits(), 0f32.to_bits());
    assert_eq!(bits(&dst.d[8..12]), bits(&src.d[8..12]));
    assert_eq!(bits(&dst.d[16..]), bits(&src.d[16..]));
    for p in [
        json!({"radius":0}),
        json!({"strength":0}),
        json!({"core_alpha":0.99}),
    ] {
        assert_eq!(bits(&run(&src, p).d), bits(&src.d));
    }
}

#[test]
fn strength_blends_in_linear_light_in_encoded_workspaces() {
    let _q = quality::enter(true, 3);
    let src = frame(2, &[[1., 0., 0., 1.], [0., 1., 0., 0.4]]);
    let dst = run(&src, json!({"strength":0.5}));
    let expected = quality::to_srgb(0.5);
    assert!((dst.d[4] - expected).abs() < 1e-4 && (dst.d[5] - expected).abs() < 1e-4);
    assert_eq!(dst.d[7].to_bits(), src.d[7].to_bits());
}

#[test]
fn avoids_donating_invalid_colours_and_preserves_unknown_coverage() {
    let f = frame(
        4,
        &[
            [f32::NAN, 1., 0., 1.],
            [0., 1., 0., 0.1],
            [2., 3., 4., 1.],
            [1., 0., 0., f32::NAN],
        ],
    );
    let result = run(&f, json!({}));
    assert_eq!(&result.d[4..7], &[2., 3., 4.]);
    assert_eq!(bits(&result.d[..4]), bits(&f.d[..4]));
    assert_eq!(bits(&result.d[12..]), bits(&f.d[12..]));
}

#[test]
fn public_mcp_discovers_and_rejects_unsupported_parameters_without_mutating_clip() {
    let mut ss = Session::new();
    let catalog = dispatch(&mut ss, "vfx_graph_describe", &json!({})).unwrap();
    assert!(catalog["catalog"].as_str().unwrap().contains("edge_extend"));
    let tid = dispatch(&mut ss, "add_track", &json!({})).unwrap()["track_id"].clone();
    let cid = dispatch(
        &mut ss,
        "add_shape",
        &json!({"track_id":tid,"start":0,"duration":2,"shape":"rect","width":16,"height":16}),
    )
    .unwrap()["clip_id"]
        .clone();
    let mut bad: Vec<Value> = vec![
        json!({"radius":-1}),
        json!({"radius":4097}),
        json!({"core_alpha":0}),
        json!({"strength":2}),
        json!({"strength":{"base":0.5}}),
        json!({"target":"hidden"}),
        json!({"feather":4}),
    ]
    .into_iter()
    .map(graph)
    .collect();
    let mut extra = graph(json!({}));
    extra["nodes"][0]["inputs"]["map"] = json!(SOURCE_FRAME);
    bad.push(extra);
    let mut typo = graph(json!({}));
    typo["nodes"][0]["parameters"] = json!({});
    bad.push(typo);
    for g in bad {
        assert!(
            dispatch(&mut ss, "add_vfx_graph", &json!({"clip_id":cid,"graph":g}))
                .unwrap_err()
                .contains("fringe")
        );
    }
    assert!(ss
        .project
        .find_clip(cid.as_str().unwrap())
        .unwrap()
        .effects
        .is_empty());
    let res = dispatch(
        &mut ss,
        "add_vfx_graph",
        &json!({"clip_id":cid,"graph":graph(json!({"radius":3}))}),
    )
    .unwrap();
    assert!(res["effect_id"].is_string());
}

#[test]
fn degenerate_frames_and_malformed_storage_are_handled_before_allocating_scratch() {
    // Public Frame can be constructed by embedders. Misreported size must not
    // allocate scratch for that geometry or panic, even on radius-zero paths.
    let g = graph(json!({})).to_string();
    for (w, h) in [(7, 3), (usize::MAX, 5)] {
        let bad = Frame {
            w,
            h,
            d: vec![0.0; 4],
        };
        assert!(run_graph(&g, &bad, None, 0., 1)
            .err()
            .unwrap()
            .contains("storage"));
    }
    for f in [
        Frame {
            w: 0,
            h: 4,
            d: vec![],
        },
        Frame::new(51, 19),
    ] {
        let dst = run(&f, json!({"target":"fringe_and_padding"}));
        assert_eq!(bits(&dst.d), bits(&f.d));
    }
}
