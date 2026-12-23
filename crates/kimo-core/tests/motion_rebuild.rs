//! Current renderer tests. The original whip tests intentionally use the
//! unscoped (legacy) planner and cannot catch two-canvas regressions.
use kimo_core::{
    commands::{dispatch, Session},
    effects::Frame,
    model::Transition,
    quality, render, transitions, vfx_graph, vfx_look_library,
};
use serde_json::{json, Value};

fn plan(kind: &str, t: f64, w: usize, h: usize) -> transitions::Plan {
    transitions::plan(
        &Transition {
            kind: kind.into(),
            duration: 1.,
            ease: "linear".into(),
            softness: 0.08,
            angle: 0.,
            color: [0.; 3],
            intensity: 1.,
            count: 9.,
            seed: u32::MAX,
            spec: None,
        },
        t,
        w,
        h,
    )
}

fn picture(w: usize, h: usize, red: bool) -> Frame {
    let mut f = Frame::new(w, h);
    for (i, p) in f.d.chunks_exact_mut(4).enumerate() {
        p[if red { 0 } else { 2 }] = if (i % w) * 2 < w { 0.14 } else { 0.93 };
        p[3] = 1.;
    }
    f
}

#[test]
fn reveals_start_empty_finish_full_and_never_reverse() {
    for (w, h) in [(77, 33), (36, 75)] {
        let _scope = quality::enter(true, h);
        for &kind in transitions::KINDS {
            if plan(kind, 0., w, h).mask.is_none() {
                continue;
            }
            let mut last = vec![0.; w * h];
            for step in 0..=16 {
                let mask = plan(kind, step as f64 / 16., w, h).mask.unwrap();
                for (i, v) in last.iter_mut().enumerate() {
                    let a = mask(i % w, i / w);
                    assert!(
                        (0.0..=1.).contains(&a) && a + 1e-5 >= *v,
                        "{kind} {step} {i}"
                    );
                    if step == 0 || step == 16 {
                        assert!(
                            (a - step as f32 / 16.).abs() < 1e-4,
                            "{kind} {step} {i} {a}"
                        );
                    }
                    *v = a;
                }
            }
        }
    }
}

#[test]
fn paired_transitions_are_seekable_with_exact_endpoints() {
    let (w, h) = (80, 46);
    let _scope = quality::enter(true, h);
    let a = picture(w, h, true);
    let b = picture(w, h, false);
    for &kind in transitions::KINDS {
        if plan(kind, 0., w, h).compose.is_none() {
            continue;
        }
        let at = |t| plan(kind, t, w, h).compose.unwrap()(&a, &b).d;
        assert_eq!(at(0.), a.d, "{kind}");
        let mid = at(0.5);
        assert!(mid.iter().all(|v| v.is_finite()), "{kind}");
        assert!(
            mid.chunks_exact(4).all(|p| (p[3] - 1.).abs() < 0.0001),
            "{kind} has gaps"
        );
        assert_eq!(at(1.), b.d, "{kind}");
        assert_eq!(mid, at(0.5), "{kind} is order-dependent");
    }
}

#[test]
fn whip_moves_both_shots_and_blurs_the_cut() {
    let _scope = quality::enter(true, 90);
    let a = picture(256, 90, true);
    let b = picture(256, 90, false);
    let at = |k| plan("whip_left", k, 256, 90).compose.unwrap()(&a, &b);
    for (k, ch, dir) in [(0.35, 0, -1), (0.65, 2, 1)] {
        let f = at(k);
        let pos = f.d.chunks_exact(4).position(|p| p[ch] > 0.65).unwrap() as i32;
        assert!((pos - 128) * dir > 8, "{k} {pos}");
    }
    let peak = at(0.5);
    for j in [0, 2] {
        assert!(
            peak.d[..256 * 4]
                .chunks_exact(4)
                .filter(|p| p[j] > 0.18 && p[j] < 0.61)
                .count()
                > 16
        );
    }
}

fn call(s: &mut Session, n: &str, a: Value) -> Value {
    dispatch(s, n, &a).unwrap()
}

#[test]
fn camera_has_no_effect_on_a_hidden_incoming_layer_at_rest() {
    let mut s = Session::new();
    call(
        &mut s,
        "project_set",
        json!({"width":96,"height":64,"render_quality":"current"}),
    );
    for color in [[1., 0., 0.], [0., 0., 1.]] {
        let track = call(&mut s, "add_track", json!({}))["track_id"].clone();
        let clip = call(
            &mut s,
            "add_clip",
            json!({"track_id":track,"source_type":"solid","color":color,"duration":2.,"start":0.}),
        )["clip_id"]
            .clone();
        if color[2] > 0. {
            call(
                &mut s,
                "set_property",
                json!({"clip_id":clip,"property":"opacity","value":0.}),
            );
            call(
                &mut s,
                "add_transition",
                json!({"clip_id":clip,"duration":1.,"kind":"spin"}),
            );
        }
    }
    let frame = render::render_frame(&s.project, 0.5, &render::Cache::new()).unwrap();
    assert!(frame.d.chunks_exact(4).all(|p| p[0] > 0.99 && p[2] < 0.01));
}

#[test]
fn animated_looks_move_on_stills_and_bypass_at_zero() {
    let _scope = quality::enter(true, 64);
    let src = picture(112, 64, true);
    for name in vfx_look_library::NAMES {
        let at = |amt, t| {
            vfx_graph::run_graph(
                &vfx_look_library::graph_for(name, amt).unwrap().to_string(),
                &src,
                None,
                t,
                1,
            )
            .unwrap()
            .d
        };
        let frame = at(0.75, 0.09);
        assert!(frame.iter().all(|v| v.is_finite()), "{name}");
        assert!(at(0., 0.09) == src.d, "{name} changed source at zero");
        assert!(at(0.75, 0.54) != frame, "{name} is static");
        assert!(at(0.75, 0.09) == frame, "{name} changed after seek");
    }
}

/// Optional visual check. Set KIMO_REEL_A and KIMO_REEL_B to two videos at
/// least two seconds long. KIMO_REEL_OUT is the output directory.
/// cargo kproof motion_rebuild -- --ignored --nocapture
#[test]
#[ignore = "requires footage and ffmpeg with drawtext"]
fn motion_reel() {
    use std::{
        env,
        io::Write,
        path::PathBuf,
        process::{Command, Stdio},
    };
    let clips = ["KIMO_REEL_A", "KIMO_REEL_B"].map(|v| env::var(v).unwrap());
    let out = PathBuf::from(env::var("KIMO_REEL_OUT").unwrap());
    let cuts = [
        "whip_left",
        "zoom_blur",
        "light_leak",
        "card_wipe",
        "ripple_dissolve",
        "spin",
        "film_burn",
        "page_peel",
        "shatter_cells",
        "cube_spin",
        "glitch",
        "barn_doors",
    ];
    let looks = [
        "ember_drift",
        "frost_veil",
        "chrome_bloom",
        "magic_sparkle",
        "solar_flare",
        "glitch_surge",
        "dream_haze",
        "vhs_decay",
        "aurora_wash",
        "dreamy",
        "glitch",
        "echo",
    ];
    let mut filters = vec![];
    let mut index = 0;
    for (n, name) in cuts.iter().chain(looks.iter()).enumerate() {
        let frames = if n < cuts.len() { 30 } else { 48 };
        let title = name.replace('_', " ").to_uppercase();
        filters.push(format!("drawtext=fontfile=fonts/DMSans-Var.ttf:text='{:02}    {}':fontsize=16:fontcolor=white:x=18:y=377:enable='between(n,{},{})'",n+1,title,index,index+frames-1));
        index += frames;
    }
    let mut child = Command::new("ffmpeg")
        .current_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."))
        .args([
            "-v",
            "error",
            "-y",
            "-f",
            "rawvideo",
            "-pix_fmt",
            "rgba",
            "-s",
            "640x360",
            "-r",
            "24",
            "-i",
            "-",
            "-vf",
            &format!("pad=640:408:0:0:color=0x17171A,{}", filters.join(",")),
            "-pix_fmt",
            "yuv420p",
            "-c:v",
            "libx264",
            "-crf",
            "16",
            "-movflags",
            "+faststart",
        ])
        .arg(out.join("Kimo Motion.mp4"))
        .stdin(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = child.stdin.take().unwrap();
    for (n, &name) in cuts.iter().chain(looks.iter()).enumerate() {
        eprintln!("Rendering {name}");
        let mut s = Session::new();
        call(
            &mut s,
            "project_set",
            json!({"width":640,"height":360,"fps":24,"render_quality":"current"}),
        );
        let mut add = |idx: usize, start: f64| {
            let track = call(&mut s, "add_track", json!({}))["track_id"].clone();
            let asset =
                call(&mut s, "import_media", json!({"path":clips[idx%2]}))["asset_id"].clone();
            call(&mut s,"add_clip",json!({"track_id":track,"source_type":"media","asset_id":asset,"duration":2.,"start":start}))["clip_id"].clone()
        };
        let base = add(n, 0.);
        let frames = if n < cuts.len() {
            let incoming = add(n + 1, 0.25);
            let duration = match name {
                "whip_left" | "zoom_blur" | "glitch" => 0.42,
                _ => 0.75,
            };
            call(
                &mut s,
                "add_transition",
                json!({"clip_id":incoming,"duration":duration,"kind":name,"seed":31}),
            );
            30
        } else {
            call(
                &mut s,
                "apply_vfx_preset",
                json!({"clip_id":base,"preset":name,"intensity":0.8}),
            );
            48
        };
        let mut cache = render::Cache::new();
        render::prepare(&s.project, &mut cache).unwrap();
        for i in 0..frames {
            let rgba = render::export_frame_rgba8(&s.project, i as f64 / 24., &cache).unwrap();
            input.write_all(&rgba).unwrap();
        }
    }
    drop(input);
    assert!(child.wait().unwrap().success());
}

#[test]
fn echo_retains_exposures_on_opaque_footage_and_normalizes_the_first_frame() {
    let mut s = Session::new();
    call(
        &mut s,
        "project_set",
        json!({"width":96,"height":64,"fps":24,"render_quality":"current"}),
    );
    let track = call(&mut s, "add_track", json!({}))["track_id"].clone();
    let clip = call(
        &mut s,
        "add_clip",
        json!({"track_id":track,"source_type":"solid","color":[1.,0.,0.],"duration":2.,"start":0.}),
    )["clip_id"]
        .clone();
    // A red frame moving into view from the right. At the end the leading
    // picture fully covers the canvas, but the left edge still shows history.
    for (time, x) in [(0., 48.), (0.25, 0.)] {
        call(
            &mut s,
            "set_keyframe",
            json!({"clip_id":clip,"property":"x","time":time,"value":x,"ease":"linear"}),
        );
    }
    call(
        &mut s,
        "apply_vfx_preset",
        json!({"clip_id":clip,"preset":"echo","intensity":1.}),
    );
    let at = |t| render::render_frame(&s.project, t, &render::Cache::new()).unwrap();
    let right = 4 * (32 * 96 + 80);
    assert!(at(0.).d[right] > 0.99);
    let f = at(0.25);
    assert!(f.d[right] > 0.99);
    assert!((0.05..0.91).contains(&f.d[4 * (32 * 96 + 2)]));
}

#[test]
fn an_offset_preset_starts_its_animation_at_the_window() {
    let mut s = Session::new();
    call(
        &mut s,
        "project_set",
        json!({"width":96,"height":64,"render_quality":"current"}),
    );
    let track = call(&mut s, "add_track", json!({}))["track_id"].clone();
    let clip=call(&mut s,"add_clip",json!({"track_id":track,"source_type":"solid","color":[0.4,0.3,0.1],"duration":4.,"start":0.}))["clip_id"].clone();
    call(
        &mut s,
        "apply_vfx_preset",
        json!({"clip_id":clip,"preset":"glitch_surge","start_time":1.35,"end_time":3.4}),
    );
    let fx = &s.project.find_clip(clip.as_str().unwrap()).unwrap().effects[0];
    assert_eq!(fx.params["mix"].at(1.2), 0.);
    assert!((fx.params["graph_time"].at(1.44) - 0.09).abs() < 1e-8);
}
