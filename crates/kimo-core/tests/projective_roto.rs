//! Actual timeline graph path and independently computed exact rectangle
//! coverage, signed HDR/soft source alpha, strict reader/geometry guards.
use kimo_core::{
    commands::{dispatch, Session},
    effects::Frame,
    render,
    vfx_graph::SOURCE_FRAME,
};
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
const W: usize = 64;
const H: usize = 48;
struct Temp(PathBuf);
impl Temp {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let dir = std::env::temp_dir().join(format!(
            "kimo-projective-roto-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir(&dir).unwrap();
        Self(dir)
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
fn call(s: &mut Session, n: &str, a: Value) -> Value {
    dispatch(s, n, &a).unwrap_or_else(|e| panic!("{n}: {e}"))
}
fn setup(temp: &Temp) -> (Session, Value) {
    let mut s = Session::new();
    call(
        &mut s,
        "project_set",
        json!({"width":W,"height":H,"fps":24,"render_quality":"current"}),
    );
    call(
        &mut s,
        "set_color_pipeline",
        json!({"settings":{"enabled":true,"input_transfer":0,"input_gamut":0,"working_gamut":0}}),
    );
    let mut f = Frame::new(W, H);
    for p in f.d.chunks_exact_mut(4) {
        p.copy_from_slice(&[2., -0.2, 0.4, 0.5]);
    }
    let path = temp.0.join("source.kimopx");
    std::fs::write(&path, kimo_core::pixels::encode(&f).unwrap()).unwrap();
    let a = call(&mut s, "import_media", json!({"path":path}))["asset_id"].clone();
    let t = call(&mut s, "add_track", json!({}))["track_id"].clone();
    let c = call(
        &mut s,
        "add_clip",
        json!({"track_id":t,"asset_id":a,"source_type":"media","duration":1,"start":0}),
    )["clip_id"]
        .clone();
    (s, c)
}
fn graph(output: &str) -> Value {
    let q = [[0., 0.], [1., 0.], [1., 1.], [0., 1.]];
    let moved = q.map(|[x, y]| [x + 2.5 / W as f64, y - 1.25 / H as f64]);
    let points = [[10.25, 8.5], [24.75, 8.5], [24.75, 20.25], [10.25, 20.25]]
        .map(|[x, y]| json!({"x":x/W as f64,"y":y/H as f64}));
    json!({"nodes":[{"id":"matte","type":"projective_roto_matte","inputs":{"source":SOURCE_FRAME},
        "params":{"width":W,"height":H,"points":points,"reference_quad":q,"keys":[{"t":0,"quad":q},{"t":0.5,"quad":moved}],
            "end":1,"output":output,"tolerance_px":0.001}}],"output":"matte"})
}
fn attach(s: &mut Session, c: &Value, g: Value) -> Result<Value, String> {
    dispatch(s, "add_vfx_graph", &json!({"clip_id":c,"graph":g,"fade":0}))
}
fn frame(s: &mut Session, t: f64) -> Result<Frame, String> {
    render::prepare_at(&s.project, &mut s.cache, Some(t))?;
    render::render_frame_opts(&s.project, t, &s.cache, true)
}
fn area(x: usize, y: usize, t: f64) -> f64 {
    let u = (t / 0.5).min(1.);
    let dx = 2.5 * u;
    let dy = -1.25 * u;
    let overlap = |p: f64, a: f64, b: f64| ((p + 1.).min(b) - p.max(a)).max(0.);
    overlap(x as f64, 10.25 + dx, 24.75 + dx) * overlap(y as f64, 8.5 + dy, 20.25 + dy)
}
#[test]
fn actual_graph_fractional_coverage_and_managed_signed_cutout_remain_exact() {
    let d = Temp::new();
    let (mut s, c) = setup(&d);
    attach(&mut s, &c, graph("matte")).unwrap();
    for t in [0., 0.25, 0.5, 0.875] {
        let f = frame(&mut s, t).unwrap();
        for y in 0..H {
            for x in 0..W {
                let p = &f.d[(y * W + x) * 4..];
                let expected = area(x, y, t);
                assert_eq!(p[3], 1.);
                assert!(
                    (p[0] as f64 - expected).abs() < 2e-6,
                    "{x},{y},{t}: {:?}",
                    &p[..4]
                );
                assert_eq!(p[0], p[1]);
                assert_eq!(p[1], p[2]);
            }
        }
    }
    attach(&mut s, &c, graph("cutout")).unwrap();
    let f = frame(&mut s, 0.25).unwrap();
    for y in 0..H {
        for x in 0..W {
            let p = &f.d[(y * W + x) * 4..];
            let a = area(x, y, 0.25) * 0.5;
            for (i, expected) in [2. * a, -0.2 * a, 0.4 * a, a].into_iter().enumerate() {
                assert!((p[i] as f64 - expected).abs() < 2e-6);
            }
        }
    }
    let file = d.0.join("registered-roto.kimo");
    call(&mut s, "save_project", json!({"path":file}));
    let mut v: Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    assert_eq!(v["kimo"]["schema_version"], 15);
    let mut loaded = Session::new();
    call(&mut loaded, "load_project", json!({"path":file}));
    assert_eq!(frame(&mut loaded, 0.25).unwrap().d, f.d);
    v["kimo"]["schema_version"] = json!(14);
    std::fs::write(&file, serde_json::to_vec(&v).unwrap()).unwrap();
    assert!(dispatch(&mut loaded, "load_project", &json!({"path":file}))
        .unwrap_err()
        .contains("schema_version 15"));
}
#[test]
fn strict_projective_roto_invalid_shape_fold_registration_and_domain_are_atomic() {
    let d = Temp::new();
    let (mut s, c) = setup(&d);
    let before = serde_json::to_vec(&s.project).unwrap();
    let mut folded = graph("matte");
    folded["nodes"][0]["params"]["keys"][1]["quad"] = json!([[1, 1], [0, 1], [0, 0], [1, 0]]);
    assert!(attach(&mut s, &c, folded)
        .unwrap_err()
        .contains("interpolation folds"));
    let mut crossing = graph("matte");
    crossing["nodes"][0]["params"]["points"] =
        json!([{"x":0.2,"y":0.2},{"x":0.8,"y":0.8},{"x":0.2,"y":0.8},{"x":0.8,"y":0.2}]);
    assert!(attach(&mut s, &c, crossing)
        .unwrap_err()
        .contains("contour"));
    let mut outside = graph("matte");
    outside["nodes"][0]["params"]["points"][0]["ox"] = json!(2.);
    assert!(attach(&mut s, &c, outside).unwrap_err().contains("inside"));
    assert_eq!(serde_json::to_vec(&s.project).unwrap(), before);
    let fx = attach(&mut s, &c, graph("matte")).unwrap()["effect_id"].clone();
    let before = serde_json::to_vec(&s.project).unwrap();
    assert!(dispatch(&mut s, "project_set", &json!({"width":W+2}))
        .unwrap_err()
        .contains("registered graph canvas"));
    assert!(dispatch(
        &mut s,
        "set_effect_encoding",
        &json!({"clip_id":c,"effect_id":fx,"gamut":0,"transfer":1})
    )
    .unwrap_err()
    .contains("color-domain wrapper"));
    assert_eq!(serde_json::to_vec(&s.project).unwrap(), before);
}

fn bind_source(s: &Session, c: &Value, mut g: Value) -> Value {
    let clip = s.project.find_clip(c.as_str().unwrap()).unwrap();
    let kimo_core::model::Source::Media { asset } = &clip.source else {
        panic!("expected media")
    };
    g["nodes"][0]["params"]["bound_target"] = json!({
        "asset_id":asset, "in_point":clip.in_point, "speed":clip.speed, "fps":s.project.fps,
        "fit":clip.props.get("fit").map_or(0.,|p|p.base), "frame_blend":s.project.frame_blend_conform,
    });
    g
}
#[test]
fn bound_matte_matches_held_picture_at_subframes_and_safe_fixed_native_split() {
    let d = Temp::new();
    let (mut s, c) = setup(&d);
    let g = bind_source(&s, &c, graph("cutout"));
    let before = serde_json::to_vec(&s.project).unwrap();
    let mut branch = g.clone();
    branch["nodes"]
        .as_array_mut()
        .unwrap()
        .push(json!({"id":"other","type":"solid","params":{"color":[1,0,0,1]}}));
    branch["nodes"][0]["inputs"]["source"] = json!("other");
    assert!(attach(&mut s, &c, branch)
        .unwrap_err()
        .contains("direct owning clip source"));
    let mut frozen = g.clone();
    frozen["nodes"].as_array_mut().unwrap().push(json!({"id":"shutter","type":"exposure","inputs":{"source":"matte"},"params":{"duration":0.04,"samples":4}}));
    frozen["output"] = json!("shutter");
    assert!(attach(&mut s, &c, frozen)
        .unwrap_err()
        .contains("frozen-input graph exposure"));
    assert_eq!(serde_json::to_vec(&s.project).unwrap(), before);
    attach(&mut s, &c, g).unwrap();
    // The low-level direct API cannot use a fitted graph by pretending a
    // detached buffer is the owning conformed source, even with its actual
    // stored params and strings.
    let fx = s.project.find_clip(c.as_str().unwrap()).unwrap().effects[0].clone();
    let mut forged = Frame::new(W, H);
    let err = kimo_core::effects::apply("vfx_graph", &fx.params, &fx.strings, &mut forged, 0.25, 0)
        .unwrap_err();
    assert!(err.contains("exact timeline host"), "{err}");
    let err = render::render_frame_opts(&s.project, 0.25, &render::Cache::new(), true)
        .err()
        .expect("missing source should not render a bound matte");
    assert!(err.contains("not exactly prepared"), "{err}");
    let sample = frame(&mut s, 0.25).unwrap();
    let subframe = frame(&mut s, 0.25 + 0.5 / 24.).unwrap();
    assert_eq!(
        sample.d, subframe.d,
        "matte must not move over an unchanged held source picture"
    );
    let independent = area(15, 8, 0.25) * 0.5;
    let i = (8 * W + 15) * 4;
    assert!((subframe.d[i + 3] as f64 - independent).abs() < 2e-6);
    // The native frame-index epsilon can round a subframe immediately
    // before the trimmed exclusive out-point to the following frame.
    // A bound matte must use the actual last frame, not the next quad.
    let prior_tail = frame(&mut s, 5. / 24.).unwrap();
    call(&mut s, "trim_clip", json!({"clip_id":c,"duration":0.25}));
    let end_relative = frame(&mut s, 0.25 - 1e-8).unwrap();
    assert_eq!(
        prior_tail.d, end_relative.d,
        "trimmed half-open held frame drift"
    );
    call(&mut s, "undo", json!({}));
    let prior = frame(&mut s, 0.75).unwrap();
    // KIMOPX is a verified single fixed raster; head shifts cannot
    // resample a different native frame. Offset and graph move together.
    call(&mut s, "split_clip", json!({"clip_id":c,"at":0.5}));
    let after = frame(&mut s, 0.75).unwrap();
    assert_eq!(
        prior.d, after.d,
        "fixed original and matte must survive the split"
    );
}
#[test]
fn typed_roto_refuses_adjustment_host_before_mutation_and_render() {
    let d = Temp::new();
    let (mut s, c) = setup(&d);
    let track = call(&mut s, "add_track", json!({}))["track_id"].clone();
    let adj = call(
        &mut s,
        "add_adjustment_layer",
        json!({"track_id":track,"start":0,"duration":1}),
    )["clip_id"]
        .clone();
    let before = serde_json::to_vec(&s.project).unwrap();
    for mode in ["matte", "cutout"] {
        let e = attach(&mut s, &adj, graph(mode)).unwrap_err();
        assert!(
            e.contains("adjustment layer") && e.contains("preserve matte alpha"),
            "{e}"
        );
        assert_eq!(serde_json::to_vec(&s.project).unwrap(), before);
    }
    attach(&mut s, &c, graph("cutout")).unwrap();
    s.project.find_clip_mut(c.as_str().unwrap()).unwrap().source =
        kimo_core::model::Source::Adjustment;
    let e = frame(&mut s, 0.25).err().expect("direct host must refuse");
    assert!(
        e.contains("adjustment layer") && e.contains("preserve matte alpha"),
        "{e}"
    );
}

fn rectangle_points(x0: f64, y0: f64, x1: f64, y1: f64) -> Value {
    json!([[x0, y0], [x1, y0], [x1, y1], [x0, y1]]
        .map(|[x, y]| json!({"x":x/W as f64,"y":y/H as f64})))
}
fn compound_graph(output: &str) -> Value {
    let mut g = graph(output);
    g["nodes"][0]["params"]["contours"] = json!([
        {"role":"hole","points":rectangle_points(10.5,8.75,14.8,12.4)},
        {"role":"island","points":rectangle_points(28.3,6.5,37.1,14.65)}
    ]);
    g
}
fn compound_area(x: usize, y: usize, t: f64) -> f64 {
    let u = (t / 0.5).min(1.);
    let dx = 2.5 * u;
    let dy = -1.25 * u;
    let overlap = |p: f64, a: f64, b: f64| ((p + 1.).min(b) - p.max(a)).max(0.);
    let r = |x0: f64, y0: f64, x1: f64, y1: f64| {
        overlap(x as f64, x0 + dx, x1 + dx) * overlap(y as f64, y0 + dy, y1 + dy)
    };
    area(x, y, t) - r(10.5, 8.75, 14.8, 12.4) + r(28.3, 6.5, 37.1, 14.65)
}
#[test]
fn compound_islands_and_holes_actual_timeline_exact_signed_hdr_and_reader_gate() {
    let d = Temp::new();
    let (mut s, c) = setup(&d);
    attach(&mut s, &c, compound_graph("matte")).unwrap();
    for t in [0., 0.25, 0.5] {
        let f = frame(&mut s, t).unwrap();
        for (y, row) in f.d.chunks_exact(W * 4).enumerate() {
            for (x, p) in row.chunks_exact(4).enumerate() {
                let want = compound_area(x, y, t);
                assert!(
                    (p[0] as f64 - want).abs() < 2e-6,
                    "{x},{y},{t}: {:?} != {want}",
                    p
                );
                assert_eq!(p[0], p[1]);
                assert_eq!(p[1], p[2]);
                assert_eq!(p[3], 1.);
            }
        }
    }
    let fx = attach(&mut s, &c, compound_graph("cutout")).unwrap()["effect_id"].clone();
    let f = frame(&mut s, 0.25).unwrap();
    for y in 0..H {
        for x in 0..W {
            let i = 4 * (y * W + x);
            let a = compound_area(x, y, 0.25) * 0.5;
            for (j, want) in [2. * a, -0.2 * a, 0.4 * a, a].into_iter().enumerate() {
                assert!((f.d[i + j] as f64 - want).abs() < 2e-6);
            }
        }
    }
    let p = d.0.join("multi-roto.kimo");
    call(&mut s, "save_project", json!({"path":p}));
    let mut v: Value = serde_json::from_slice(&std::fs::read(&p).unwrap()).unwrap();
    assert_eq!(v["kimo"]["schema_version"], 17);
    let mut loaded = Session::new();
    call(&mut loaded, "load_project", json!({"path":p}));
    assert_eq!(frame(&mut loaded, 0.25).unwrap().d, f.d);
    v["kimo"]["schema_version"] = json!(16);
    std::fs::write(&p, serde_json::to_vec(&v).unwrap()).unwrap();
    assert!(dispatch(&mut loaded, "load_project", &json!({"path":p}))
        .unwrap_err()
        .contains("schema_version 17"));
    // Removing the new field restores the ordinary single-contour reader
    // gate (no new fields persisted on an older graph).
    call(&mut s, "remove_effect", json!({"clip_id":c,"effect_id":fx}));
    attach(&mut s, &c, graph("matte")).unwrap();
    call(&mut s, "save_project", json!({"path":p}));
    let v: Value = serde_json::from_slice(&std::fs::read(&p).unwrap()).unwrap();
    assert_eq!(v["kimo"]["schema_version"], 15);
}
#[test]
fn compound_topology_refuses_invalid_shapes_and_certifies_clearance_at_actual_time() {
    let d = Temp::new();
    let (mut s, c) = setup(&d);
    let before = serde_json::to_vec(&s.project).unwrap();
    for (role, points) in [
        ("hole", rectangle_points(28., 6., 31., 9.)), // outside
        ("island", rectangle_points(12., 10., 14., 12.)), // nested island
        ("island", rectangle_points(23., 9., 27., 12.)), // crosses
        ("island", rectangle_points(24.75, 9., 27., 12.)), // touches
        ("island", rectangle_points(24.751, 9., 27., 12.)), // below clearance
    ] {
        let mut g = graph("matte");
        g["nodes"][0]["params"]["contours"] = json!([{"role":role,"points":points}]);
        let err = attach(&mut s, &c, g).unwrap_err();
        assert!(err.contains("compound"), "{err}");
        assert_eq!(serde_json::to_vec(&s.project).unwrap(), before);
    }
    let mut g = graph("matte");
    g["nodes"][0]["params"]["contours"] =
        json!([{"role":"invented","points":rectangle_points(28.,6.,31.,9.)}]);
    assert!(attach(&mut s, &c, g)
        .unwrap_err()
        .contains("unknown variant"));
    // Correct topology at reference, but projection at a later measured
    // key shrinks its clearance below both curve approximation bounds.
    let mut shrink = graph("matte");
    shrink["nodes"][0]["params"]["contours"] =
        json!([{"role":"island","points":rectangle_points(25.,9.,30.,12.)}]);
    shrink["nodes"][0]["params"]["tolerance_px"] = json!(0.05);
    shrink["nodes"][0]["params"]["keys"][1]["quad"] =
        json!([[0.4, 0.4], [0.6, 0.4], [0.6, 0.6], [0.4, 0.6]]);
    attach(&mut s, &c, shrink).unwrap();
    frame(&mut s, 0.).unwrap();
    let e = frame(&mut s, 0.5)
        .err()
        .expect("cannot certify shrunken inter-contour clearance");
    assert!(e.contains("too close for the curve tolerance"), "{e}");
}
#[test]
fn dormant_compound_sequence_revision_still_requires_reader17() {
    let d = Temp::new();
    let (mut s, c) = setup(&d);
    attach(&mut s, &c, compound_graph("cutout")).unwrap();
    let ungrouped = frame(&mut s, 0.25).unwrap();
    let group = call(&mut s, "group_clips", json!({"clip_ids":[c]}))["clip_id"].clone();
    let seq = call(
        &mut s,
        "publish_sequence_source",
        json!({"clip_id":group,"name":"Compound editing"}),
    )["sequence_id"]
        .clone();
    let expected = frame(&mut s, 0.25).unwrap();
    assert!(expected
        .d
        .iter()
        .zip(&ungrouped.d)
        .all(|(a, b)| (a - b).abs() < 2e-6));
    let def = &s.project.editorial.sequences[seq.as_str().unwrap()];
    let local = def.tracks[0].clips[0].id.clone();
    let track = def.tracks[0].id.clone();
    call(
        &mut s,
        "save_sequence_revision",
        json!({"sequence_id":seq,"label":"Compound matte","expected_revision":1}),
    );
    call(
        &mut s,
        "edit_sequence_source",
        json!({"sequence_id":seq,"expected_revision":1,"edits":[
            {"tool":"delete_clip","args":{"clip_id":local}},
            {"tool":"add_clip","args":{"track_id":track,"source_type":"solid","start":0,"duration":1,"color":[0,1,0]}}
        ]}),
    );
    let file = d.0.join("compound-history.kimo");
    call(&mut s, "save_project", json!({"path":file}));
    let original = std::fs::read(&file).unwrap();
    let mut v: Value = serde_json::from_slice(&original).unwrap();
    assert_eq!(v["kimo"]["schema_version"], 17);
    v["kimo"]["schema_version"] = json!(16);
    std::fs::write(&file, serde_json::to_vec(&v).unwrap()).unwrap();
    let mut loaded = Session::new();
    assert!(dispatch(&mut loaded, "load_project", &json!({"path":file}))
        .unwrap_err()
        .contains("schema_version 17"));
    std::fs::write(&file, original).unwrap();
    call(&mut loaded, "load_project", json!({"path":file}));
    call(
        &mut loaded,
        "restore_sequence_revision",
        json!({"sequence_id":seq,"label":"Compound matte","expected_revision":2}),
    );
    assert_eq!(frame(&mut loaded, 0.25).unwrap().d, expected.d);
}

#[test]
fn recorded_fit_resample_mode_prevents_actual_subpixel_registration_drift() {
    let d = Temp::new();
    // Exactly the same independently authored RGB edge fixture used in
    // the native cover-fit registration preflight.
    let path = d.0.join("edge.png");
    std::fs::write(&path, include_bytes!("fixtures/roto-resample-edge.png")).unwrap();
    let mut s = Session::new();
    call(
        &mut s,
        "project_set",
        json!({"width":W,"height":H,"fps":24,"render_quality":"current"}),
    );
    let color = |mode| json!({"settings":{"enabled":true,"working_gamut":0,"input_gamut":0,"input_transfer":0,"linear_resample":mode}});
    call(&mut s, "set_color_pipeline", color(false));
    let aid = call(&mut s, "import_media", json!({"path":path}))["asset_id"].clone();
    let track = call(&mut s, "add_track", json!({}))["track_id"].clone();
    let c=call(&mut s,"add_clip",json!({"track_id":track,"source_type":"media","asset_id":aid,"start":0,"duration":1,"fit":"cover"}))["clip_id"].clone();
    let ffmpeg = frame(&mut s, 0.5).unwrap();
    call(&mut s, "set_color_pipeline", color(true));
    let native = frame(&mut s, 0.5).unwrap();
    let crossings = |f: &Frame| -> Vec<f64> {
        let mut out = Vec::new();
        for x in 0..W - 1 {
            let a = f.d[(H / 2 * W + x) * 4] as f64;
            let b = f.d[(H / 2 * W + x + 1) * 4] as f64;
            if (a < 0.5) != (b < 0.5) {
                out.push(x as f64 + 0.5 + (0.5 - a) / (b - a));
            }
        }
        out
    };
    let (a, b) = (crossings(&ffmpeg), crossings(&native));
    assert_eq!(a.len(), 2);
    assert_eq!(b.len(), 2);
    let shift = a
        .iter()
        .zip(&b)
        .map(|(a, b)| (a - b).abs())
        .fold(0., f64::max);
    assert!(
        shift > 0.05,
        "mismatched aspect fit really moves the visible edge: {a:?}/{b:?}"
    );
    call(&mut s, "set_color_pipeline", color(false));
    let legacy = bind_source(&s, &c, graph("cutout"));
    let mut recorded = legacy.clone();
    recorded["nodes"][0]["params"]["bound_target"]["linear_resample"] = json!(false);
    attach(&mut s, &c, recorded.clone()).unwrap();
    let picture = frame(&mut s, 0.25).unwrap();
    let before = serde_json::to_vec(&s.project).unwrap();
    let err = dispatch(&mut s, "set_color_pipeline", &color(true)).unwrap_err();
    assert!(err.contains("fitted source resampling drift"), "{err}");
    assert_eq!(serde_json::to_vec(&s.project).unwrap(), before);
    assert_eq!(frame(&mut s, 0.25).unwrap().d, picture.d);
    recorded["nodes"][0]["params"]["bound_target"]["linear_resample"] = Value::Null;
    assert!(attach(&mut s, &c, recorded)
        .unwrap_err()
        .contains("recorded linear_resample must be boolean"));
    let file = d.0.join("bound-resample.kimo");
    call(&mut s, "save_project", json!({"path":file}));
    let mut v: Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    assert_eq!(v["kimo"]["schema_version"], 16);
    v["kimo"]["schema_version"] = json!(15);
    std::fs::write(&file, serde_json::to_vec(&v).unwrap()).unwrap();
    let mut loaded = Session::new();
    assert!(dispatch(&mut loaded, "load_project", &json!({"path":file}))
        .unwrap_err()
        .contains("schema_version 16"));
    // Old field-less W15 authored graph remains readable and retains its
    // original interpretation. It has no historic proof of fit mode.
    attach(&mut s, &c, legacy).unwrap();
    call(&mut s, "set_color_pipeline", color(true));
    call(&mut s, "save_project", json!({"path":file}));
    let v: Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    assert_eq!(v["kimo"]["schema_version"], 15);
}

#[test]
fn feathered_compound_native_render_agrees_with_independent_distance_oracle_and_persists() {
    // Rectangle signed distance computed analytically per primitive, independent
    // of native segment tracing, BVH parity, and tile/pixel support shortcuts.
    fn rectangle(x: f64, y: f64, r: [f64; 4]) -> (bool, f64) {
        let [x0, y0, x1, y1] = r;
        let inside = x >= x0 && x <= x1 && y >= y0 && y <= y1;
        let d = if inside {
            (x - x0).min(x1 - x).min(y - y0).min(y1 - y)
        } else {
            (x0 - x)
                .max(0.)
                .max(x - x1)
                .hypot((y0 - y).max(0.).max(y - y1))
        };
        (inside, d)
    }
    let d = Temp::new();
    let (mut s, c) = setup(&d);
    let mut g = compound_graph("matte");
    g["nodes"][0]["params"]["feather"] =
        json!({"inner_px":3.0,"outer_px":4.0,"samples_per_axis":16});
    attach(&mut s, &c, g.clone()).unwrap();
    let f = frame(&mut s, 0.25).unwrap();
    let mut exact_zero = 0;
    let mut exact_one = 0;
    let mut soft = 0;
    for y in 0..H {
        for x in 0..W {
            let mut sum = 0.;
            // Independently evaluate denser area quadrature than the renderer.
            let n = 32;
            for dy in 0..n {
                for dx in 0..n {
                    let xx = x as f64 + (dx as f64 + 0.5) / n as f64 - 1.25;
                    let yy = y as f64 + (dy as f64 + 0.5) / n as f64 + 0.625;
                    let (outer, a) = rectangle(xx, yy, [10.25, 8.5, 24.75, 20.25]);
                    let (hole, b) = rectangle(xx, yy, [10.5, 8.75, 14.8, 12.4]);
                    let (island, c) = rectangle(xx, yy, [28.3, 6.5, 37.1, 14.65]);
                    let dist = a.min(b).min(c);
                    let t =
                        ((4. + if (outer && !hole) || island {
                            dist
                        } else {
                            -dist
                        }) / 7.)
                            .clamp(0., 1.);
                    sum += t * t * (3. - 2. * t);
                }
            }
            let want = sum / (n * n) as f64;
            let actual = f.d[4 * (y * W + x)];
            assert!(
                (f64::from(actual) - want).abs() < 0.00045,
                "{x},{y}: {actual} {want}"
            );
            if want == 0. {
                assert_eq!(actual, 0.);
                exact_zero += 1;
            } else if want == 1. {
                assert_eq!(actual, 1.);
                exact_one += 1;
            } else {
                soft += 1;
            }
        }
    }
    assert!(exact_zero > 1600 && exact_one > 0 && soft > 300);
    let path = d.0.join("feather.kimo");
    call(&mut s, "save_project", json!({"path":path}));
    let mut saved: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    assert_eq!(saved["kimo"]["schema_version"], 18);
    let mut loaded = Session::new();
    call(&mut loaded, "load_project", json!({"path":path}));
    assert_eq!(frame(&mut loaded, 0.25).unwrap().d, f.d);
    saved["kimo"]["schema_version"] = json!(17);
    std::fs::write(&path, serde_json::to_vec(&saved).unwrap()).unwrap();
    assert!(dispatch(&mut loaded, "load_project", &json!({"path":path}))
        .unwrap_err()
        .contains("schema_version 18"));
}
#[test]
fn feather_inputs_refuse_ambiguous_or_unbounded_profiles_without_mutation() {
    let d = Temp::new();
    let (mut s, c) = setup(&d);
    let before = serde_json::to_vec(&s.project).unwrap();
    for bad in [
        Value::Null,
        json!(2),
        json!({"inner_px":0.5}),
        json!({"inner_px":0.5,"outer_px":0.1}),
        json!({"inner_px":1,"outer_px":-1}),
        json!({"inner_px":1,"outer_px":300}),
        json!({"inner_px":1,"outer_px":1,"foo":1}),
        json!({"inner_px":1,"outer_px":1,"samples_per_axis":999999}),
    ] {
        let mut g = graph("matte");
        g["nodes"][0]["params"]["feather"] = bad;
        assert!(attach(&mut s, &c, g).unwrap_err().contains("feather"));
        assert_eq!(serde_json::to_vec(&s.project).unwrap(), before);
    }
}

#[test]
fn reference_shape_keys_change_geometry_before_the_plane_and_roundtrip_schema19() {
    let d = Temp::new();
    let (mut s, c) = setup(&d);
    let mut g = graph("matte");
    g["nodes"][0]["params"]["shape_keys"] =
        json!([{"t":0.5,"points":rectangle_points(13.25,10.5,30.75,23.25)}]);
    attach(&mut s, &c, g).unwrap();
    for t in [0., 0.125, 0.25, 0.375, 0.5, 0.875] {
        let f = frame(&mut s, t).unwrap();
        let u = (t / 0.5).min(1.);
        let overlap =
            |i: usize, l: f64, r: f64| ((i as f64 + 1.).min(r) - (i as f64).max(l)).max(0.);
        // Independent rectangle: artist deforms four edges by different
        // amounts, then the tracked plane translates the edited shape.
        for y in 0..H {
            for x in 0..W {
                let expected = overlap(x, 10.25 + (3. + 2.5) * u, 24.75 + (6. + 2.5) * u)
                    * overlap(y, 8.5 + (2. - 1.25) * u, 20.25 + (3. - 1.25) * u);
                assert!(
                    (f.d[(y * W + x) * 4] as f64 - expected).abs() < 2e-6,
                    "{t},{x},{y}"
                );
            }
        }
    }
    let path = d.0.join("keyed-shape.kimo");
    call(&mut s, "save_project", json!({"path":path}));
    let mut saved: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    assert_eq!(saved["kimo"]["schema_version"], 19);
    let mut load = Session::new();
    call(&mut load, "load_project", json!({"path":path}));
    assert_eq!(
        frame(&mut s, 0.375).unwrap().d,
        frame(&mut load, 0.375).unwrap().d
    );
    saved["kimo"]["schema_version"] = json!(18);
    std::fs::write(&path, serde_json::to_vec(&saved).unwrap()).unwrap();
    assert!(dispatch(&mut load, "load_project", &json!({"path":path}))
        .unwrap_err()
        .contains("schema_version 19"));
}

#[test]
fn reference_shape_keys_refuse_correspondence_changes_and_collapsed_inbetweens() {
    let d = Temp::new();
    let (mut s, c) = setup(&d);
    let compound = compound_graph("matte");
    let params = &compound["nodes"][0]["params"];
    let base = params["points"].clone();
    let extras = params["contours"].clone();
    let before = serde_json::to_vec(&s.project).unwrap();
    for value in [
        Value::Null,
        json!([]),
        json!([{"t":0.5,"points":base}]),
        json!([{"t":1.,"points":base,"contours":extras}]),
        json!([{"t":0.,"points":base,"contours":extras}]),
        json!([{"t":0.4,"points":base,"contours":extras},{"t":0.3,"points":base,"contours":extras}]),
        json!([{"t":0.5,"points":base,"contours":[extras[1],extras[0]]}]),
    ] {
        let mut g = compound.clone();
        g["nodes"][0]["params"]["shape_keys"] = value;
        assert!(attach(&mut s, &c, g).is_err());
        assert_eq!(serde_json::to_vec(&s.project).unwrap(), before);
    }
    let mut g = graph("matte");
    // Same valid rectangle and winding at both ends, but rotated vertex indices
    // are an invalid correspondence: all four corners meet at the midpoint.
    let p = g["nodes"][0]["params"]["points"].clone();
    g["nodes"][0]["params"]["shape_keys"] = json!([{"t":0.5,"points":[p[2],p[3],p[0],p[1]]}]);
    attach(&mut s, &c, g).unwrap();
    assert!(frame(&mut s, 0.).is_ok());
    assert!(frame(&mut s, 0.5).is_ok());
    assert!(
        frame(&mut s, 0.25).is_err(),
        "ambiguous interpolation must not paint an approximate matte"
    );
}
