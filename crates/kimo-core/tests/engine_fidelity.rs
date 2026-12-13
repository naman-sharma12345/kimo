//! Numerical references for current projects. These tests exercise real graph,
//! render and delivery paths, independent of the legacy golden scenes.
use kimo_core::{
    commands::{dispatch, Session},
    effects::Frame,
    quality, render, vfx_graph,
};
use serde_json::{json, Value};
use std::process::Command;

fn near(a: f32, b: f32) {
    assert!((a - b).abs() < 0.0001, "{a} != {b}");
}

fn session() -> Session {
    let mut s = Session::new();
    s.project = kimo_core::model::Project::fresh();
    dispatch(
        &mut s,
        "project_set",
        &json!({"width":64,"height":64,"fps":24}),
    )
    .unwrap();
    s
}

fn solid(s: &mut Session, color: Value) -> String {
    let track = dispatch(s, "add_track", &json!({})).unwrap()["track_id"].clone();
    dispatch(
        s,
        "add_clip",
        &json!({"track_id":track,"source_type":"solid","start":0,"duration":1,
        "color":color}),
    )
    .unwrap()["clip_id"]
        .as_str()
        .unwrap()
        .into()
}

fn graph(g: Value, w: usize) -> Frame {
    let _q = quality::enter(true, 1080);
    vfx_graph::run_graph(&g.to_string(), &Frame::new(w, 1), None, 0.5, 7).unwrap()
}

#[test]
fn nested_transparency_is_applied_once() {
    let mut s = session();
    let mut id = solid(&mut s, json!([0.8, 0.4, 0.1, 0.25]));
    for _ in 0..3 {
        id = dispatch(&mut s, "group_clips", &json!({"clip_ids":[id]})).unwrap()["clip_id"]
            .as_str()
            .unwrap()
            .into();
        let f = render::render_frame_opts(&s.project, 0.5, &s.cache, true).unwrap();
        for (v, expected) in f.d[..4].iter().zip([0.2, 0.1, 0.025, 0.25]) {
            near(*v, expected);
        }
    }
}

#[test]
fn managed_composite_preserves_values_outside_sdr() {
    let mut s = session();
    dispatch(
        &mut s,
        "set_color_pipeline",
        &json!({"settings":{"enabled":true,"working_gamut":3}}),
    )
    .unwrap();
    let id = solid(&mut s, json!([0.85, 0.2, 0.05, 0.5]));
    dispatch(
        &mut s,
        "add_managed_linear_effect",
        &json!({"clip_id":id,"kind":"linear_grade","params":{"exposure":4,"offset":-1}}),
    )
    .unwrap();
    let before = render::render_frame(&s.project, 0.5, &s.cache).unwrap();
    assert!(before.d[0] > 1. && before.d[2] < 0.);
    dispatch(&mut s, "group_clips", &json!({"clip_ids":[id]})).unwrap();
    let after = render::render_frame(&s.project, 0.5, &s.cache).unwrap();
    for j in 0..4 {
        near(before.d[j], after.d[j]);
    }
}

#[test]
fn overlap_and_blend_modes_use_coverage() {
    for mode in render::BLEND_MODES {
        let out = graph(
            json!({"nodes":[
            {"id":"invisible","type":"solid","params":{"color":[0,1,0,0]}},
            {"id":"ink","type":"solid","params":{"color":[0.8,0.4,0.2,0.5]}},
            {"id":"out","type":"blend","inputs":{"a":"invisible","b":"ink"},"params":{"mode":mode}}
        ],"output":"out"}),
            1,
        );
        for (x, y) in out.d.iter().zip([0.8, 0.4, 0.2, 0.5]) {
            near(*x, y);
        }
    }
    let f = graph(
        json!({"nodes":[
        {"id":"a","type":"solid","params":{"color":[1,0,0,0.5]}},
        {"id":"b","type":"solid","params":{"color":[0,0,1,0.5]}},
        {"id":"out","type":"blend","inputs":{"a":"a","b":"b"}}
    ],"output":"out"}),
        1,
    );
    near(f.d[3], 0.75);
    near(quality::to_linear(f.d[0]), 1. / 3.);
    near(quality::to_linear(f.d[2]), 2. / 3.);
}

#[test]
fn reduction_integrates_every_texel_and_conserves_area() {
    let _q = quality::enter(true, 1080);
    let mut f = Frame::new(128, 128);
    // The old 8x8 tap cap can miss every lit column at 16:1.
    for (i, p) in f.d.chunks_exact_mut(4).enumerate() {
        p[0] = (i % 16 == 0) as u8 as f32;
        p[3] = 1.;
    }
    for dx in [0., 0.125, 0.375, 0.625] {
        let tiny = render::transform(&f, 1. / 16., 0., dx, 0.);
        let alpha: f32 = tiny.d.chunks_exact(4).map(|p| p[3]).sum();
        near(alpha, 64.);
        for x in 61..67 {
            near(quality::to_linear(tiny.d[(64 * 128 + x) * 4]), 1. / 16.);
        }
    }
}

#[test]
fn shutter_does_not_lose_its_identity_sample() {
    let mut s = session();
    let id = solid(&mut s, json!([1, 1, 1]));
    for (t, v) in [(0., -24.), (1., 24.)] {
        dispatch(
            &mut s,
            "set_keyframe",
            &json!({"clip_id":id,"property":"x","time":t,"value":v,"ease":"linear"}),
        )
        .unwrap();
    }
    dispatch(
        &mut s,
        "set_motion_blur",
        &json!({"clip_id":id,"shutter_angle":180,"samples":3}),
    )
    .unwrap();
    let f = render::render_frame_opts(&s.project, 0.5, &s.cache, true).unwrap();
    near(f.d[32 * 4 + 3], 1.);
}

#[test]
fn graph_exposure_resolves_branch_motion_and_skips_dead_work() {
    let f = graph(
        json!({"nodes":[
        {"id":"dead","type":"effect","params":{"effect_kind":"unused"},"inputs":{"source":"__mask_clip__"}},
        {"id":"bar","type":"shape","params":{"shape":"rect","w":0.25,"h":1,"feather":0,"color":[1,0,0]}},
        {"id":"slide","type":"transform","inputs":{"source":"bar"},"params":{"x":{"base":0,"keys":[{"t":0,"v":-4},{"t":1,"v":4}]}}},
        {"id":"out","type":"exposure","inputs":{"source":"slide"},"params":{"duration":1,"samples":2}}
    ],"output":"out"}),
        8,
    );
    for (i, p) in f.d.chunks_exact(4).enumerate() {
        if [1, 2, 5, 6].contains(&i) {
            near(p[3], 0.5);
            near(p[0], 1.);
        } else {
            near(p[3], 0.);
        }
    }
}

#[test]
fn gradient_stops_animate_and_ignore_hidden_colour() {
    let f = graph(
        json!({"nodes":[{"id":"g","type":"gradient","params":{"stops":[
        [{"base":0},[{"base":0,"keys":[{"t":0,"v":0},{"t":1,"v":1}]},0,0,1]],
        [1,[0,0,1,0]]
    ]}}],"output":"g"}),
        1,
    );
    near(f.d[0], 0.5);
    near(f.d[2], 0.);
    near(f.d[3], 0.5);
}

#[test]
fn graph_fanout_and_black_luma_are_unambiguous() {
    let f = graph(
        json!({"nodes":[
        {"id":"ink","type":"solid","params":{"color":[1,1,1,1]}},
        {"id":"black","type":"effect","inputs":{"source":"ink"},"params":{"effect_kind":"invert"}},
        {"id":"matte","type":"mask_apply","inputs":{"source":"ink","mask":"black"},"params":{"channel":"luma"}},
        {"id":"out","type":"blend","inputs":{"a":"matte","b":"matte"}}
    ],"output":"out"}),
        1,
    );
    near(f.d[3], 0.);
}

#[test]
fn optical_flow_does_not_interpolate_hidden_rgb() {
    let _q = quality::enter(true, 1080);
    let (mut a, mut b) = (Frame::new(64, 64), Frame::new(64, 64));
    for p in a.d.chunks_exact_mut(4) {
        p.copy_from_slice(&[1., 0., 0., 1.]);
    }
    for p in b.d.chunks_exact_mut(4) {
        p.copy_from_slice(&[0., 0., 1., 0.]);
    }
    let out = kimo_core::flow::flow_interpolate(&a, &b, 0.5, true, 3);
    for p in out.d.chunks_exact(4) {
        near(p[0], 1.);
        near(p[2], 0.);
        near(p[3], 0.5);
    }
}

#[test]
fn png16_round_trip_keeps_sub_byte_colour_and_alpha() {
    let mut s = session();
    solid(&mut s, json!([0.4321, 0.1234, 0.7654, 0.2345]));
    let dir = std::env::temp_dir().join(format!("kimo-rgba16-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("frame_%03d.png");
    dispatch(
        &mut s,
        "export_alpha",
        &json!({"format":"png16","path":path,"end":1./24.}),
    )
    .unwrap();
    let file = dir.join("frame_001.png");
    let bytes = std::fs::read(&file).unwrap();
    assert_eq!(&bytes[24..26], &[16, 6]);
    let decoded = Command::new("ffmpeg")
        .args(["-v", "error", "-i"])
        .arg(&file)
        .args(["-f", "rawvideo", "-pix_fmt", "rgba64le", "-"])
        .output()
        .unwrap();
    assert!(decoded.status.success());
    for (ch, expected) in decoded.stdout[..8]
        .chunks_exact(2)
        .zip([0.4321, 0.1234, 0.7654, 0.2345])
    {
        let value = u16::from_le_bytes([ch[0], ch[1]]) as f64;
        assert!(
            (value - expected * 65535.).abs() <= 1.,
            "{value} vs {expected}"
        );
    }
    std::fs::remove_file(file).unwrap();
    std::fs::remove_dir(dir).unwrap();
}

#[test]
fn managed_prores_has_straight_alpha_and_output_transform() {
    let mut s = session();
    solid(&mut s, json!([0.5, 0.5, 0.5, 0.25]));
    dispatch(
        &mut s,
        "set_color_pipeline",
        &json!({"settings":{"enabled":true,"working_gamut":3}}),
    )
    .unwrap();
    let file = std::env::temp_dir().join(format!("kimo-prores-alpha-{}.mov", std::process::id()));
    dispatch(
        &mut s,
        "export_alpha",
        &json!({"format":"prores4444","path":file,"end":1./24.}),
    )
    .unwrap();
    let decoded = Command::new("ffmpeg")
        .args(["-v", "error", "-i"])
        .arg(&file)
        .args(["-f", "rawvideo", "-pix_fmt", "rgba64le", "-"])
        .output()
        .unwrap();
    assert!(
        decoded.status.success(),
        "{}",
        String::from_utf8_lossy(&decoded.stderr)
    );
    for (ch, expected) in decoded.stdout[..8]
        .chunks_exact(2)
        .zip([0.5, 0.5, 0.5, 0.25])
    {
        let v = u16::from_le_bytes([ch[0], ch[1]]) as f64 / 65535.;
        assert!((v - expected).abs() < 0.015, "{v} vs {expected}");
    }
    std::fs::remove_file(file).unwrap();
}

#[test]
fn preview_matches_committed_graph_on_offset_clip() {
    let mut s = session();
    let id = solid(&mut s, json!([0, 0, 0]));
    dispatch(&mut s, "move_clip", &json!({"clip_id":id,"start":3})).unwrap();
    let graph = json!({"nodes":[
        {"id":"g","type":"gradient","params":{"space":"linear","stops":[[0,[0,0,0]],[1,[1,1,1]]]}},
        {"id":"shift","type":"transform","params":{"x":{"base":0,"keys":[{"t":0,"v":0},{"t":1,"v":8}]}},"inputs":{"source":"g"}}
    ],"output":"shift"});
    let dir = std::env::temp_dir().join(format!("kimo-preview-time-{}", std::process::id()));
    let r = dispatch(
        &mut s,
        "vfx_preview",
        &json!({"clip_id":id,"graph":graph,"times":[0.5],"out_dir":dir}),
    )
    .unwrap();
    assert!(s.project.find_clip(&id).unwrap().effects.is_empty());
    let file = r["frames"][0]["path"].as_str().unwrap();
    let preview = Command::new("ffmpeg")
        .args([
            "-v", "error", "-i", file, "-f", "rawvideo", "-pix_fmt", "rgba", "-",
        ])
        .output()
        .unwrap();
    assert!(preview.status.success());
    dispatch(
        &mut s,
        "add_vfx_graph",
        &json!({"clip_id":id,"graph":graph}),
    )
    .unwrap();
    let committed = render::render_frame_opts(&s.project, 3.5, &s.cache, true).unwrap();
    assert_eq!(preview.stdout, render::to_rgba8(&committed));
    std::fs::remove_file(file).unwrap();
    std::fs::remove_dir(dir).unwrap();
}

#[test]
fn invalid_graph_contracts_fail_before_mutating_project() {
    let mut s = session();
    let id = solid(&mut s, json!([0, 0, 0]));
    for node in [
        json!({"type":"mask_clip"}),
        json!({"type":"exposure","inputs":{"source":"__frame__"},"params":{"samples":65}}),
        json!({"type":"blend","inputs":{"a":"__frame__","b":"__frame__"},"params":{"mode":"typo"}}),
        json!({"type":"mask_apply","inputs":{"source":"__frame__","mask":"__frame__"},"params":{"channel":"typo"}}),
    ] {
        let mut node = node;
        node["id"] = json!("out");
        let args = json!({"clip_id":id,"graph":{"nodes":[node],"output":"out"}});
        assert!(dispatch(&mut s, "add_vfx_graph", &args).is_err());
        assert!(s.project.find_clip(&id).unwrap().effects.is_empty());
    }
}

#[test]
fn retimed_lossless_overlay_does_not_pick_up_invisible_blue() {
    use std::io::Write;
    use std::process::Stdio;
    let mut s = session();
    let path = std::env::temp_dir().join(format!("kimo-ffv1-overlay-{}.mkv", std::process::id()));
    let mut ff = Command::new("ffmpeg")
        .args([
            "-v", "error", "-y", "-f", "rawvideo", "-pix_fmt", "rgba", "-s", "64x64", "-r", "24",
            "-i", "-", "-c:v", "ffv1", "-pix_fmt", "bgra",
        ])
        .arg(&path)
        .stdin(Stdio::piped())
        .spawn()
        .unwrap();
    let mut pipe = ff.stdin.take().unwrap();
    for i in 0..24 {
        let pixel = if i % 2 == 0 {
            [255u8, 0, 0, 255]
        } else {
            [0u8, 0, 255, 0]
        };
        pipe.write_all(&pixel.repeat(64 * 64)).unwrap();
    }
    drop(pipe);
    assert!(ff.wait().unwrap().success());
    let asset =
        dispatch(&mut s, "import_media", &json!({"path":path})).unwrap()["asset_id"].clone();
    let tr = dispatch(&mut s, "add_track", &json!({})).unwrap()["track_id"].clone();
    let id = dispatch(
        &mut s,
        "add_clip",
        &json!({"track_id":tr,"source_type":"media","asset_id":asset,"start":0,"duration":1}),
    )
    .unwrap()["clip_id"]
        .clone();
    dispatch(
        &mut s,
        "set_speed_ramp",
        &json!({"clip_id":id,"keys":[[0,0.5]],"frame_blend":"frame_mix"}),
    )
    .unwrap();
    let t = 1. / 24.;
    render::prepare_at(&s.project, &mut s.cache, Some(t)).unwrap();
    let out = render::render_frame_opts(&s.project, t, &s.cache, true).unwrap();
    for p in out.d.chunks_exact(4) {
        near(p[3], 0.5);
        near(p[0], 0.5);
        near(p[2], 0.);
    }
    std::fs::remove_file(path).unwrap();
}

#[test]
fn zero_fade_exposes_the_first_frame_and_cuts_at_the_window_end() {
    let mut s = session();
    let id = solid(&mut s, json!([0, 0, 0]));
    let graph = json!({"nodes":[{"type":"solid","id":"white"}],"output":"white"});
    for start in [0., 0.25] {
        dispatch(
            &mut s,
            "add_vfx_graph",
            &json!({"clip_id":id,"graph":graph,"fade":0,"start_time":start,"end_time":0.75}),
        )
        .unwrap();
        for t in [0., 0.125, 0.25, 0.5, 0.75, 0.875] {
            let f = render::render_frame(&s.project, t, &s.cache).unwrap();
            near(f.d[0], if t >= start && t < 0.75 { 1. } else { 0. });
        }
    }
}

#[test]
fn long_baked_tracks_hit_exact_keys_and_hold_until_the_next_one() {
    use kimo_core::keyframe::{Ease, Key, Prop};
    let mut p = Prop::new(-1.);
    p.keys = (0..16384)
        .map(|i| Key {
            t: i as f64 / 60.,
            v: i as f64,
            ease: if i % 2 == 0 { Ease::Hold } else { Ease::Linear },
            bez: None,
            out: None,
            inn: None,
        })
        .collect();
    assert_eq!(p.at(-1.), 0.);
    assert_eq!(p.at(1e5), 16383.);
    for i in 0..16383 {
        let t = i as f64;
        assert_eq!(p.at(t / 60.), t);
        let mid = p.at((t + 0.5) / 60.);
        let want = if i % 2 == 0 { t } else { t + 0.5 };
        assert!((mid - want).abs() < 1e-8, "key {i}: {mid} != {want}");
    }
}
