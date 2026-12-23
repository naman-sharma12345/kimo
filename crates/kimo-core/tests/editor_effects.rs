//! Public command smoke tests for the editable editor pack.
use kimo_core::{
    commands::{dispatch, Session},
    editor_effects,
    effects::Frame,
    quality, vfx_graph,
};
use serde_json::json;

#[test]
fn presets_append_and_preserve_existing_graphs() {
    let mut s = Session::new();
    dispatch(
        &mut s,
        "project_set",
        &json!({"render_quality":"current","width":96,"height":54}),
    )
    .unwrap();
    let t = dispatch(&mut s, "add_track", &json!({})).unwrap();
    let id=dispatch(&mut s,"add_clip",&json!({"track_id":t["track_id"],"source_type":"solid","color":[0.3,0.7,0.4],"start":0,"duration":3})).unwrap()["clip_id"].as_str().unwrap().to_owned();
    let mut ids = Vec::new();
    let _q = quality::enter(true, 54);
    let mut image = Frame::new(96, 54);
    for (i, p) in image.d.chunks_exact_mut(4).enumerate() {
        p.copy_from_slice(&[(i % 96) as f32 / 96., (i / 96) as f32 / 54., 0.1, 1.]);
    }
    for name in editor_effects::NAMES {
        let a = json!({"clip_id":id,"preset":name,"start_time":0.5,"end_time":2.5});
        let result = dispatch(&mut s, "apply_vfx_preset", &a).unwrap();
        ids.push(result["effect_id"].as_str().unwrap().to_owned());
        let fx = &s.project.find_clip(&id).unwrap().effects;
        assert!(
            fx.iter().map(|f| &f.id).eq(ids.iter()),
            "{name} replaced a graph"
        );
        let e = fx.last().unwrap();
        assert_eq!(e.params["mix"].at(0.25), 0.);
        assert_eq!(e.params["mix"].at(0.5), 1.);
        assert_eq!(e.params["mix"].at(2.6), 0.);
        let at = |time| {
            vfx_graph::run_graph(&e.strings["graph"], &image, None, time, 1)
                .unwrap()
                .d
        };
        let mid = at(0.36);
        assert!(mid.iter().all(|v| v.is_finite()), "{name}");
        assert_ne!(mid, image.d, "{name}");
        assert_eq!(mid, at(0.36), "{name} must be seekable");
        if name.ends_with("_reveal") {
            assert!(at(0.).chunks_exact(4).all(|p| p[3] == 0.));
            assert!(at(1.)
                .iter()
                .zip(&image.d)
                .all(|(x, y)| (x - y).abs() < 0.0001));
        }
    }
    let bad = json!({"clip_id":id,"preset":"privacy_mosaic","controls":{"widht":0.1}});
    assert!(dispatch(&mut s, "apply_vfx_preset", &bad).is_err());
    assert_eq!(s.project.find_clip(&id).unwrap().effects.len(), ids.len());
}

#[test]
fn checked_in_gallery_graphs_render() {
    // The gallery is a separately saved project, so testing the preset
    // builder alone does not catch unsupported names in its embedded graphs.
    let gallery: serde_json::Value = serde_json::from_str(include_str!(
        "../../../examples/editor_effects/Ten Effects.kimo"
    ))
    .unwrap();
    let _q = quality::enter(true, 54);
    let mut image = Frame::new(96, 54);
    for (i, p) in image.d.chunks_exact_mut(4).enumerate() {
        p.copy_from_slice(&[(i % 96) as f32 / 96., (i / 96) as f32 / 54., 0.1, 1.]);
    }
    let mut checked = 0;
    for track in gallery["tracks"].as_array().unwrap() {
        for clip in track["clips"].as_array().unwrap() {
            for effect in clip["effects"].as_array().unwrap() {
                if effect["kind"] != "vfx_graph" {
                    continue;
                }
                let graph = effect["strings"]["graph"].as_str().unwrap();
                let frame = vfx_graph::run_graph(graph, &image, None, 0.36, 1)
                    .unwrap_or_else(|e| panic!("gallery clip {}: {e}", clip["name"]));
                assert!(frame.d.iter().all(|v| v.is_finite()));
                checked += 1;
            }
        }
    }
    assert_eq!(checked, editor_effects::NAMES.len());
}
