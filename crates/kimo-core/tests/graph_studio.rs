//! Small numerical scenes through real graph, edit and timeline paths.
use kimo_core::{
    commands::{dispatch, Session},
    effects::Frame,
    model::Project,
    quality, render, vfx_graph,
};
use serde_json::{json, Value};

fn close(a: f32, b: f32) {
    assert!((a - b).abs() < 0.0001, "{a} != {b}");
}
fn run(src: &Frame, graph: Value, t: f64) -> Frame {
    let _q = quality::enter(true, 1080);
    vfx_graph::run_graph(&graph.to_string(), src, None, t, 7).unwrap()
}
fn op(s: &mut Session, name: &str, args: Value) -> Value {
    dispatch(s, name, &args).unwrap()
}
fn setup() -> Session {
    let mut s = Session::new();
    s.project = Project::fresh();
    op(
        &mut s,
        "project_set",
        json!({"width":64,"height":64,"fps":24}),
    );
    s
}
fn solid(s: &mut Session, tr: &Value, start: f64, color: Value) -> Value {
    op(
        s,
        "add_clip",
        json!({"track_id":tr,"source_type":"solid","start":start,"duration":2,"color":color}),
    )["clip_id"]
        .clone()
}
fn draw(s: &Session, t: f64) -> Frame {
    render::render_frame_opts(&s.project, t, &s.cache, true).unwrap()
}

#[test]
fn multi_input_fanout_ripples_with_the_edit_and_rejects_a_cycle() {
    let mut s = setup();
    let mut add = |rgb| {
        let track = op(&mut s, "add_track", json!({}))["track_id"].clone();
        solid(&mut s, &track, 0., rgb)
    };
    let host = add(json!([0, 1, 0, 1]));
    let a = add(json!([1, 0, 0, 1]));
    let b = add(json!([0, 0, 1, 1]));
    let graph = json!({"nodes":[{"id":"plate","type":"input"},{"id":"detail","type":"input"},
      {"id":"out","type":"mix","inputs":{"a":"plate","b":"detail"}}],"output":"out"});
    op(
        &mut s,
        "add_vfx_graph",
        json!({"clip_id":host,"fade":0,"graph":graph,"clip_inputs":{"plate":a,"detail":b},"hide_inputs":true}),
    );
    let before = draw(&s, 0.75);
    close(quality::to_linear(before.d[0]), 0.25);
    close(quality::to_linear(before.d[2]), 0.75);
    assert!(dispatch(
        &mut s,
        "add_vfx_graph",
        &json!({"clip_id":a,"graph":graph,"clip_inputs":{"plate":host,"detail":b}})
    )
    .is_err());
    let result = op(
        &mut s,
        "extract_frames",
        json!({"ranges":[[6,12],[4,9],[4,6]]}),
    );
    assert_eq!(result["removed_frames"], 8);
    assert!(s.project.dangling_refs().is_empty());
    let after = draw(&s, 0.75 - 8. / 24.);
    for i in 0..4 {
        close(before.d[i], after.d[i]);
    }
    op(&mut s, "undo", json!({}));
    assert_eq!(draw(&s, 0.75).d, before.d);
}

#[test]
fn extract_many_overlaps_and_reject_invalid_edits_atomically() {
    let mut s = setup();
    let tr = op(&mut s, "add_track", json!({}))["track_id"].clone();
    for _ in 0..5 {
        solid(&mut s, &tr, 0., json!([1, 1, 1, 1]));
    }
    let snapshot = serde_json::to_value(&s.project).unwrap();
    assert!(dispatch(&mut s, "extract_frames", &json!({"ranges":[[0,4],[20,55]]})).is_err());
    assert_eq!(serde_json::to_value(&s.project).unwrap(), snapshot);
    op(&mut s, "extract_frames", json!({"ranges":[[36,42],[6,12]]}));
    let track = s
        .project
        .tracks
        .iter()
        .find(|t| t.id == tr.as_str().unwrap())
        .unwrap();
    assert_eq!(track.clips.len(), 15);
    close(s.project.duration() as f32, 1.5);
}

#[test]
fn equal_power_gains_survive_a_split_inside_a_fade() {
    let mut s = setup();
    let tr = op(&mut s, "add_track", json!({}))["track_id"].clone();
    let a = solid(&mut s, &tr, 0., json!([1, 1, 1, 1]));
    op(
        &mut s,
        "set_audio",
        json!({"clip_id":a,"fade_in":1,"fade_out":1,"fade_curve":"equal_power"}),
    );
    let old = s.project.find_clip(a.as_str().unwrap()).unwrap().clone();
    for i in 0..=128 {
        let u = i as f64 / 128.;
        close(
            old.audio.fade_gain(u, 2.).powi(2) + old.audio.fade_gain(1. + u, 2.).powi(2),
            1.,
        );
    }
    let b = op(&mut s, "split_clip", json!({"clip_id":a,"at":0.25}))["right_clip_id"].clone();
    let right = s.project.find_clip(b.as_str().unwrap()).unwrap();
    let left = s.project.find_clip(a.as_str().unwrap()).unwrap();
    close(
        right.audio.fade_gain(0.125, right.duration),
        old.audio.fade_gain(0.375, 2.),
    );
    close(
        left.audio.fade_gain(0.125, left.duration),
        old.audio.fade_gain(0.125, 2.),
    );
}

#[test]
fn hue_selection_wraps_red_and_grade_preserves_coverage_and_hdr() {
    let mut src = Frame::new(3, 1);
    src.d
        .copy_from_slice(&[1., 0., 0.04, 0.25, 0., 1., 0., 1., 1., 0.04, 0., 1.]);
    let f = run(
        &src,
        json!({"nodes":[
        {"id":"reds","type":"qualifier","inputs":{"source":"__frame__"},"params":{"hue":359,"width":5}},
        {"id":"g","type":"grade","inputs":{"source":"__frame__","mask":"reds"},"params":{"exposure":1}}
    ],"output":"g"}),
        0.,
    );
    close(quality::to_linear(f.d[0]), 2.);
    close(quality::to_linear(f.d[8]), 2.);
    close(f.d[3], 0.25);
    assert_eq!(&f.d[4..8], &src.d[4..8]);
}

#[test]
fn fractional_matte_expansion_is_symmetric() {
    let mut src = Frame::new(5, 3);
    src.d[28..32].fill(1.);
    let out = run(
        &src,
        json!({"nodes":[
        {"id":"key","type":"qualifier","inputs":{"source":"__frame__"},"params":{"luma_min":0.5,"grow":0.5}}
    ],"output":"key"}),
        0.,
    );
    for (i, p) in out.d.chunks_exact(4).enumerate() {
        close(
            p[0],
            if i == 7 {
                1.
            } else if i % 5 == 0 || i % 5 == 4 {
                0.
            } else {
                0.5
            },
        );
    }
}

#[test]
fn auto_overlap_and_splits_keep_both_pictures_and_the_transition_clock() {
    let mut s = setup();
    let track = op(&mut s, "add_track", json!({}))["track_id"].clone();
    solid(&mut s, &track, 0., json!([1, 0, 0, 1]));
    let b = solid(&mut s, &track, 2., json!([0, 0, 1, 1]));
    let response = op(
        &mut s,
        "add_transition",
        json!({"clip_id":b,"kind":"vfx_graph","duration":1,"ease":"linear"}),
    );
    assert!(response["same_track"]["outgoing"].is_string());
    let f = draw(&s, 2.25);
    close(quality::to_linear(f.d[0]), 0.75);
    close(quality::to_linear(f.d[2]), 0.25);
    let before = draw(&s, 2.75);
    let right = op(&mut s, "split_clip", json!({"clip_id":b,"at":2.25}))["right_clip_id"].clone();
    op(&mut s, "split_clip", json!({"clip_id":right,"at":2.5}));
    s.project = serde_json::from_str(&serde_json::to_string(&s.project).unwrap()).unwrap();
    assert_eq!(before.d, draw(&s, 2.75).d);
    close(draw(&s, 3.).d[2], 1.);
}

#[test]
fn transition_matte_and_alpha_use_the_finished_canvas() {
    let mut s = setup();
    let track = op(&mut s, "add_track", json!({}))["track_id"].clone();
    let b = solid(&mut s, &track, 0., json!([1, 0, 0, 0.5]));
    let graph = json!({"nodes":[{"id":"ramp","type":"gradient"},
        {"id":"cut","type":"mix","inputs":{"a":"__from__","b":"__to__","map":"ramp"},"params":{"softness":0}}],"output":"cut"});
    op(
        &mut s,
        "add_transition",
        json!({"clip_id":b,"kind":"vfx_graph","duration":1,"graph":graph}),
    );
    let f = draw(&s, 0.5);
    close(f.d[0], 0.5);
    close(f.d[3], 0.5);
    close(f.d[63 * 4 + 3], 0.);
}

#[test]
fn effect_clock_survives_edits_and_runs_in_reverse() {
    for reverse in [false, true] {
        let mut s = setup();
        let tr = op(&mut s, "add_track", json!({}))["track_id"].clone();
        let clip = solid(&mut s, &tr, 0., json!([1, 0, 0, 1]));
        let mut args = json!({"clip_id":clip,"fade":0,"graph":{"nodes":[
            {"id":"blue","type":"solid","params":{"color":[0,0,1,1]}},
            {"id":"fade","type":"mix","inputs":{"a":"__frame__","b":"blue"}}
        ],"output":"fade"}});
        if reverse {
            args["graph_time"] = json!({"base":0,"keys":[{"t":0,"v":1},{"t":1,"v":0}]});
        }
        op(&mut s, "add_vfx_graph", args);
        let f = draw(&s, 0.75);
        close(
            quality::to_linear(f.d[2]),
            if reverse { 0.25 } else { 0.75 },
        );
        op(&mut s, "split_clip", json!({"clip_id":clip,"at":0.5}));
        assert_eq!(f.d, draw(&s, 0.75).d);
    }
}

#[test]
fn displacement_filters_associated_colour_and_wraps_across_the_seam() {
    let mut src = Frame::new(2, 1);
    src.d.copy_from_slice(&[1., 0., 0., 1., 0., 0., 1., 0.]);
    let f = run(
        &src,
        json!({"nodes":[
        {"id":"v","type":"solid","params":{"color":[0.75,0.5,0,1]}},
        {"id":"d","type":"displace","inputs":{"source":"__frame__","map":"v"},"params":{"x":1,"edge":"repeat"}}
    ],"output":"d"}),
        0.,
    );
    for p in f.d.chunks_exact(4) {
        close(p[0], 1.);
        close(p[2], 0.);
        close(p[3], 0.5);
    }
}

#[test]
fn affine_flip_and_staggered_instances_have_subpixel_coverage() {
    let mut src = Frame::new(6, 1);
    src.d[..4].copy_from_slice(&[1., 0., 0., 1.]);
    let f = run(
        &src,
        json!({"nodes":[{"id":"a","type":"affine","inputs":{"source":"__frame__"},"params":{"scale_x":-1}}],"output":"a"}),
        0.,
    );
    close(f.d[23], 1.);
    let f = run(
        &src,
        json!({"nodes":[{"id":"a","type":"repeater","inputs":{"source":"__frame__"},
        "params":{"count":2.5,"step_x":2,"delay":0.25,"opacity":{"base":0,"keys":[{"t":0,"v":0},{"t":1,"v":1}]}}}],"output":"a"}),
        1.,
    );
    close(f.d[3], 1.);
    close(f.d[11], 0.75);
    close(f.d[19], 0.25);
}

#[test]
fn curl_field_is_repeatable_at_loop_boundary_but_moves_inside() {
    let src = Frame::new(37, 29);
    let g = json!({"nodes":[{"id":"a","type":"field","params":{"kind":"curl","warp":0.3,"seed":13}}],"output":"a"});
    let f = run(&src, g.clone(), 0.);
    assert_eq!(f.d, run(&src, g.clone(), 1.).d);
    assert_ne!(f.d, run(&src, g, 0.25).d);
}

#[test]
fn diffusion_respects_hdr_alpha_and_hidden_pixels_on_odd_dimensions() {
    let mut src = Frame::new(13, 9);
    src.d[0] = 4.;
    let g = json!({"nodes":[{"id":"b","type":"bloom","inputs":{"source":"__frame__"},"params":{"threshold":1,"knee":0}}],"output":"b"});
    assert!(run(&src, g.clone(), 0.).d.iter().all(|v| *v == 0.));
    src.d[3] = 1.;
    let f = run(&src, g, 0.);
    assert!(f.d[0] > 4. && f.d[7] > 0. && f.d[7] < 1.);
    close(f.d[5], 0.);
}

#[test]
fn svg_instances_follow_distance_instead_of_segment_number() {
    let mut src = Frame::new(9, 1);
    src.d[16..20].fill(1.);
    let f = run(
        &src,
        json!({"nodes":[{"id":"track","type":"repeater",
        "inputs":{"source":"__frame__"},"params":{"count":3,"path":"M -4 0 L -3 0 L 4 0",
        "step_progress":0.5,"auto_orient":1}}],"output":"track"}),
        0.,
    );
    for x in 0..9 {
        close(f.d[4 * x + 3], if x % 4 == 0 { 1. } else { 0. });
    }
}

#[test]
fn invalid_graph_is_rejected_before_moving_the_cut() {
    let mut s = setup();
    let tr = op(&mut s, "add_track", json!({}))["track_id"].clone();
    solid(&mut s, &tr, 0., json!([0, 0, 0, 1]));
    let b = solid(&mut s, &tr, 2., json!([1, 1, 1, 1]));
    let before = serde_json::to_value(&s.project).unwrap();
    let args = json!({"clip_id":b,"kind":"vfx_graph","duration":1,"graph":{"nodes":[{"id":"bad","type":"repeater","inputs":{"source":"__to__"},"params":{"count":500}}],"output":"bad"}});
    assert!(dispatch(&mut s, "add_transition", &args).is_err());
    assert_eq!(before, serde_json::to_value(&s.project).unwrap());
}
