//! The studio look for 3D scenes (scene3d.rs render_studio) and add_scene3d's config checks: floors that reach behind the
//! camera stay visible, metal reflects the studio instead of going black, shadow catchers ground objects, mistakes name
//! their field, three.js-style sizes are caught, and saved scenes keep the look they were made with.
use kimo_core::commands::{dispatch, Session};
use kimo_core::effects::Frame;
use kimo_core::scene3d::{self, Scene3D};
use kimo_core::three_d::Camera;
use serde_json::{json, Value};

const W: usize = 320; const H: usize = 180;
fn scene(cfg: Value) -> Scene3D { let (c, _) = scene3d::prepare_config(cfg).unwrap(); serde_json::from_value(c).unwrap() }
fn draw(sc: &Scene3D) -> Frame { let mut f = Frame::new(W, H); scene3d::render(sc, &mut f, 0.0, &Camera::from_props(&Default::default(), 0.0)); f }
fn px(f: &Frame, x: usize, y: usize) -> [f32; 4] { let i = (y * f.w + x) * 4; [f.d[i], f.d[i + 1], f.d[i + 2], f.d[i + 3]] }

#[test] fn a_floor_that_reaches_behind_the_camera_is_still_drawn() {
    // 4000 px deep, centred on the subject: its near corners are behind the camera, which used to drop both triangles
    let f = draw(&scene(json!({"objects": [{"kind": "plane", "size": [4000, 1, 4000], "pos": [0, 60, 0], "color": "#808080"}]})));
    let floor = (0..W).filter(|&x| px(&f, x, H - 5)[3] > 0.99).count(); assert!(floor > W * 9 / 10, "the floor covers the bottom row: {floor}/{W}");
    assert!(px(&f, W / 2, 5)[3] < 0.01, "and not the sky");
}

#[test] fn polished_metal_reflects_the_studio_instead_of_going_black() {
    let f = draw(&scene(json!({"objects": [{"kind": "sphere", "size": [60, 60, 60], "color": [0.9, 0.9, 0.92], "rough": 0.1, "metal": 1.0}]})));
    let lum: Vec<f32> = (0..W * H).filter(|&i| f.d[i * 4 + 3] > 0.99).map(|i| (f.d[i * 4] + f.d[i * 4 + 1] + f.d[i * 4 + 2]) / 3.0).collect();
    let mean = lum.iter().sum::<f32>() / lum.len() as f32; let hot = lum.iter().filter(|&&v| v > 0.9).count();
    assert!(lum.len() > 5000, "the sphere is drawn: {}", lum.len()); assert!(mean > 0.25, "mean brightness {mean}"); assert!(hot > 20, "soft boxes show as highlights: {hot}");
}

#[test] fn colours_stay_true_under_the_neutral_tone_map() {
    // a matte face square to a unit light: brand colours below the shoulder come out as given, not darker or shifted
    let f = draw(&scene(json!({"env": 0, "ao": 0, "shadows": false, "objects": [{"kind": "box", "size": [200, 200, 1], "color": "#4060a0", "rough": 1.0, "flat": true}],
        "lights": [{"kind": "directional", "dir": [0, 0, 1], "intensity": 1.0}]})));
    let c = px(&f, W / 2, H / 2); let want = [0x40 as f32 / 255.0, 0x60 as f32 / 255.0, 0xa0 as f32 / 255.0];
    for j in 0..3 { assert!((c[j] - want[j]).abs() < 0.05, "channel {j}: {} vs {}", c[j], want[j]); }
}

#[test] fn a_shadow_catcher_shows_only_the_shadow() {
    let f = draw(&scene(json!({"objects": [{"kind": "sphere", "size": [30, 30, 30], "pos": [0, 0, 0], "color": "#ff5c28"},
        {"kind": "plane", "size": [2000, 1, 2000], "pos": [0, 40, 0], "catcher": true}],
        "lights": [{"kind": "directional", "dir": [0, 1, 0.15], "intensity": 1.5}]})));
    let below = (0..W * H).filter(|&i| { let (x, y) = (i % W, i / W); y > H / 2 + 30 && (x as i64 - W as i64 / 2).abs() < 20 }).map(|i| f.d[i * 4 + 3]).fold(0f32, f32::max);
    assert!(below > 0.3, "the sphere's shadow lands on the catcher: alpha {below}");
    assert!(px(&f, 10, H - 5)[3] < 0.02, "the catcher is clear where nothing is shadowed: {:?}", px(&f, 10, H - 5));
}

#[test] fn config_mistakes_name_their_field() {
    let e = scene3d::prepare_config(json!({"objects": [{"kind": "rbox", "round": [1, 1, 1]}]})).unwrap_err(); assert!(e.contains("objects[0].round") && e.contains("number"), "{e}");
    let e = scene3d::prepare_config(json!({"objects": [{"kind": "torus"}]})).unwrap_err(); assert!(e.contains("objects[0].kind") && e.contains("sphere"), "{e}");
    let e = scene3d::prepare_config(json!({"ambient": 0.2})).unwrap_err(); assert!(e.contains("ambient"), "{e}");
    let (c, w) = scene3d::prepare_config(json!({"objects": [{"type": "sphere", "roughness": 0.3, "colour": "#ff0000", "size": 50, "glow": 1}]})).unwrap();
    let o = &c["objects"][0]; assert_eq!(o["kind"], "sphere"); assert_eq!(o["rough"], 0.3); assert_eq!(o["size"], json!([50.0, 50.0, 50.0])); assert_eq!(o["color"], json!([1.0, 0.0, 0.0]));
    assert!(w.iter().any(|m| m.contains("glow")), "unknown keys are reported: {w:?}");
}

#[test] fn new_scenes_get_the_studio_look_and_saved_ones_keep_theirs() {
    let (c, _) = scene3d::prepare_config(json!({"objects": []})).unwrap(); assert_eq!(c["look"], "studio"); assert_eq!(c["shadows"], true); assert!(c["lights"].as_array().unwrap().len() == 1);
    let (c, _) = scene3d::prepare_config(json!({"look": "basic", "objects": []})).unwrap(); assert!(c.get("env").is_none(), "basic gets no studio defaults");
    let saved: Scene3D = serde_json::from_value(json!({"objects": [], "lights": [], "ambient": [0.1, 0.1, 0.1], "dof": 0.0, "focus": 0.0, "ssaa": 0, "shadows": false, "ao": 0.0, "env": 0.0, "shutter_deg": 0.0, "blur_samples": 0})).unwrap();
    assert_eq!(saved.look, "", "a project saved before the studio look renders as before");
    assert!(serde_json::to_value(&saved).unwrap().get("look").is_none(), "and saves back byte-for-byte without the new keys");
}

#[test] fn three_js_sized_objects_get_a_warning() {
    let mut s = Session::new(); dispatch(&mut s, "project_set", &json!({"width": 1920, "height": 1080, "fps": 30})).unwrap();
    let t = dispatch(&mut s, "add_track", &json!({})).unwrap()["track_id"].as_str().unwrap().to_string();
    let r = dispatch(&mut s, "add_scene3d", &json!({"track_id": t, "start": 0, "duration": 1, "config": {"objects": [{"kind": "box", "size": [1.2, 1.2, 1.2]}]}})).unwrap();
    assert!(r["warnings"][0].as_str().unwrap_or("").contains("pixels"), "{r}");
    let r = dispatch(&mut s, "add_scene3d", &json!({"track_id": t, "start": 0, "duration": 1, "config": {"objects": [{"kind": "box", "size": [300, 300, 300]}]}})).unwrap();
    assert!(r.get("warnings").is_none(), "a well-sized scene has none: {r}");
}

/// Not a check: writes the same 1280x720 product shot in the basic and studio looks, for people to compare.
/// `KIMO_SHOWCASE_DIR=<dir> cargo test --profile gate -p kimo-core --test scene3d_studio -- --ignored showcase`
#[test] #[ignore] fn showcase() {
    let dir = std::env::var("KIMO_SHOWCASE_DIR").expect("set KIMO_SHOWCASE_DIR");
    for look in ["basic", "studio"] {
        let mut s = Session::new(); dispatch(&mut s, "project_set", &json!({"width": 1280, "height": 720, "fps": 30, "render_quality": "current"})).unwrap();
        let bg = dispatch(&mut s, "add_track", &json!({})).unwrap()["track_id"].as_str().unwrap().to_string();
        dispatch(&mut s, "add_clip", &json!({"track_id": bg, "source_type": "gradient", "gradient": "radial", "color": "#1b1440", "color2": "#05050a", "start": 0, "duration": 2})).unwrap();
        let t = dispatch(&mut s, "add_track", &json!({})).unwrap()["track_id"].as_str().unwrap().to_string();
        let mut cfg = json!({"objects": [
            {"kind": "rbox", "size": [200, 200, 200], "round": 26, "pos": [-110, 20, 0], "rot": [18, 35, 0], "color": "#ff5c28", "rough": 0.35, "metal": 0.0},
            {"kind": "sphere", "size": [80, 80, 80], "pos": [170, 40, -40], "color": [0.9, 0.9, 0.92], "rough": 0.08, "metal": 1.0},
            {"kind": "capsule", "size": [34, 170, 34], "pos": [40, 35, 140], "rot": [0, 0, 70], "color": "#f4f0e8", "rough": 0.6},
            {"kind": "plane", "size": [6000, 1, 6000], "pos": [0, 121, 0], "color": "#2a2440", "rough": 0.7}]});
        if look == "basic" { cfg["look"] = json!("basic"); cfg["lights"] = json!([{"kind": "directional", "dir": [0.45, 0.8, 0.55], "intensity": 1.6}]); cfg["shadows"] = json!(true); cfg["env"] = json!(1.0); cfg["ao"] = json!(0.4); }
        let r = dispatch(&mut s, "add_scene3d", &json!({"track_id": t, "start": 0, "duration": 2, "config": cfg})).unwrap(); eprintln!("{look}: {r}");
        let t0 = std::time::Instant::now(); dispatch(&mut s, "render_frame", &json!({"time": 0.5, "path": format!("{dir}/scene3d_{look}.png"), "inline": "never"})).unwrap(); eprintln!("{look}: rendered in {:?}", t0.elapsed());
    }
}

#[test] fn a_kinetic_title_starts_at_once_and_keeps_its_subtitle() {
    let mut s = Session::new(); dispatch(&mut s, "project_set", &json!({"width": 640, "height": 360, "fps": 30})).unwrap();
    let t = dispatch(&mut s, "add_track", &json!({})).unwrap()["track_id"].as_str().unwrap().to_string();
    let r = dispatch(&mut s, "add_title", &json!({"track_id": t, "style": "kinetic", "text": "Build something real", "subtitle": "engine test", "start": 0, "duration": 4})).unwrap();
    let n = s.project.tracks.iter().flat_map(|t| t.clips.iter()).filter(|c| matches!(&c.source, kimo_core::model::Source::Text { text, .. } if text == "engine test")).count();
    assert_eq!(n, 1, "the subtitle is a clip: {r}");
    let f = kimo_core::render::render_frame(&s.project, 0.35, &kimo_core::render::Cache::new()).unwrap();
    let ink = (0..f.w * f.h).filter(|&i| f.d[i * 4 + 3] > 0.5 && f.d[i * 4] > 0.5).count(); assert!(ink > 200, "the first word is on screen by 0.35 s: {ink} px");
}
