//! Actual registered timeline graph plate and trimap inputs, hard alpha
//! constraints, signed HDR clean-plate algebra, schema14 and strict errors.
use kimo_core::{
    commands::{dispatch, Session},
    effects::Frame,
    render,
    vfx_graph::SOURCE_FRAME,
};
use serde_json::{json, Value};
use std::{
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};
const W: usize = 32;
const H: usize = 16;
struct Temp(PathBuf);
impl Temp {
    fn new() -> Self {
        static N: AtomicU64 = AtomicU64::new(0);
        let p = std::env::temp_dir().join(format!(
            "kimo-closed-form-matte-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir(&p).unwrap();
        Self(p)
    }
    fn file(&self, n: &str) -> PathBuf {
        self.0.join(n)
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
fn alpha(x: usize) -> f64 {
    ((x as f64 - 3.) / (W as f64 - 7.)).clamp(0., 1.)
}
fn fixtures(d: &Temp, unknown_only: bool) -> [PathBuf; 3] {
    let mut src = Frame::new(W, H);
    let mut tri = Frame::new(W, H);
    let mut bg = Frame::new(W, H);
    let foreground = [2., -0.2, 0.4];
    let background = [0.1, 0.5, 1.2];
    for y in 0..H {
        for x in 0..W {
            let i = (y * W + x) * 4;
            let a = alpha(x);
            for j in 0..3 {
                src.d[i + j] = (a * foreground[j] + (1. - a) * background[j]) as f32;
                bg.d[i + j] = background[j] as f32;
            }
            src.d[i + 3] = 1.;
            bg.d[i + 3] = 1.;
            tri.d[i + 3] = if unknown_only {
                0.5
            } else if a == 0. {
                0.
            } else if a == 1. {
                1.
            } else {
                0.5
            };
        }
    }
    let files = [
        d.file("source.kimopx"),
        d.file("trimap.kimopx"),
        d.file("background.kimopx"),
    ];
    for (p, f) in files.iter().zip([src, tri, bg]) {
        std::fs::write(p, kimo_core::pixels::encode(&f).unwrap()).unwrap();
    }
    files
}
fn clip(s: &mut Session, path: &Path) -> Value {
    let asset = call(s, "import_media", json!({"path":path}))["asset_id"].clone();
    let tr = call(s, "add_track", json!({}))["track_id"].clone();
    call(
        s,
        "add_clip",
        json!({"track_id":tr,"asset_id":asset,"source_type":"media","start":0,"duration":1}),
    )["clip_id"]
        .clone()
}
fn setup(d: &Temp, unknown_only: bool) -> (Session, [Value; 3]) {
    setup_files(fixtures(d, unknown_only))
}
fn setup_files(files: [PathBuf; 3]) -> (Session, [Value; 3]) {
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
    let source = clip(&mut s, &files[0]);
    let trimap = clip(&mut s, &files[1]);
    let background = clip(&mut s, &files[2]);
    (s, [source, trimap, background])
}
fn graph(output: &str) -> Value {
    let mut nodes = vec![json!({"id":"trimap","type":"input"})];
    let mut inputs = json!({"source":SOURCE_FRAME,"trimap":"trimap"});
    if output == "clean_plate_cutout" {
        nodes.push(json!({"id":"known-background","type":"input"}));
        inputs["background"] = json!("known-background");
    }
    nodes.push(
        json!({"id":"solve","type":"closed_form_matte","inputs":inputs,
        "params":{"output":output,"epsilon":1e-8,"tolerance":1e-7,"iterations":1024}}),
    );
    json!({"nodes":nodes,"output":"solve"})
}
fn attach(s: &mut Session, ids: &[Value; 3], g: Value, background: bool) -> Result<Value, String> {
    let mut bindings = json!({"trimap":ids[1]});
    if background {
        bindings["known-background"] = ids[2].clone();
    }
    dispatch(
        s,
        "add_vfx_graph",
        &json!({"clip_id":ids[0],"graph":g,"clip_inputs":bindings,"hide_inputs":true}),
    )
}
fn frame(s: &mut Session) -> Result<Frame, String> {
    render::prepare_at(&s.project, &mut s.cache, Some(0.5))?;
    render::render_frame_opts(&s.project, 0.5, &s.cache, true)
}
#[test]
fn actual_timeline_matte_recovers_analytic_alpha_and_clean_plate_associated_foreground() {
    let d = Temp::new();
    let (mut s, ids) = setup(&d, false);
    // Move the not-yet-used clean plate outside the current picture span.
    call(&mut s, "move_clip", json!({"clip_id":ids[2],"start":2}));
    let fx = attach(&mut s, &ids, graph("matte"), false).unwrap()["effect_id"].clone();
    let matte = frame(&mut s).unwrap();
    let mut max = 0f64;
    for y in 0..H {
        for x in 0..W {
            let i = (y * W + x) * 4;
            let a = alpha(x);
            max = max.max((f64::from(matte.d[i]) - a).abs());
            assert!((matte.d[i] - matte.d[i + 1]).abs() < 1e-6);
            assert_eq!(matte.d[i + 3], 1.);
        }
    }
    assert!(max < 0.004, "analytic matte alpha max error {max}");
    call(
        &mut s,
        "remove_effect",
        json!({"clip_id":ids[0],"effect_id":fx}),
    );
    call(&mut s, "move_clip", json!({"clip_id":ids[2],"start":0}));
    attach(&mut s, &ids, graph("clean_plate_cutout"), true).unwrap();
    let f = frame(&mut s).unwrap();
    let i = (8 * W + 16) * 4;
    let a = alpha(16) as f32;
    assert!((f.d[i + 3] - a).abs() < 0.004);
    assert!(
        (f.d[i] - 2. * a).abs() < 0.012
            && (f.d[i + 1] + 0.2 * a).abs() < 0.012
            && (f.d[i + 2] - 0.4 * a).abs() < 0.012
    );
    assert_eq!(&f.d[..4], &[0.; 4]);
}
#[test]
fn strict_graph_arguments_and_unspecified_trimap_fail_without_fake_output() {
    let d = Temp::new();
    let (mut s, ids) = setup(&d, true);
    let catalog = call(&mut s, "vfx_graph_describe", json!({}));
    assert!(catalog["catalog"]
        .as_str()
        .unwrap()
        .contains("closed_form_matte"));
    let before = serde_json::to_vec(&s.project).unwrap();
    for (field, v) in [
        ("epsilon", json!(0)),
        ("iterations", json!(0)),
        ("guide_scale", json!(0)),
        ("tolerance", json!(0.2)),
        ("trimap_channel", json!("guessed")),
        ("unexpected", json!(1)),
    ] {
        let mut g = graph("matte");
        g["nodes"][1]["params"][field] = v;
        assert!(
            attach(&mut s, &ids, g, false).unwrap_err().contains(field),
            "{field}"
        );
        assert_eq!(serde_json::to_vec(&s.project).unwrap(), before);
    }
    let mut invalid = graph("matte");
    invalid["nodes"][1]["params"]["output"] = json!("clean_plate_cutout");
    assert!(attach(&mut s, &ids, invalid, false)
        .unwrap_err()
        .contains("background"));
    attach(&mut s, &ids, graph("clean_plate_cutout"), true).unwrap();
    let err = frame(&mut s)
        .err()
        .expect("unknown-only trimap must refuse");
    assert!(err.contains("both explicit hard"), "{err}");
}
#[test]
fn managed_schema14_and_registered_input_roundtrip() {
    let d = Temp::new();
    let (mut s, ids) = setup(&d, false);
    attach(&mut s, &ids, graph("clean_plate_cutout"), true).unwrap();
    let before = frame(&mut s).unwrap();
    let p = d.file("closed-form-matte.kimo");
    call(&mut s, "save_project", json!({"path":p}));
    let mut v: Value = serde_json::from_slice(&std::fs::read(&p).unwrap()).unwrap();
    assert_eq!(v["kimo"]["schema_version"], 14);
    let mut loaded = Session::new();
    call(&mut loaded, "load_project", json!({"path":p}));
    assert_eq!(frame(&mut loaded).unwrap().d, before.d);
    v["kimo"]["schema_version"] = json!(13);
    std::fs::write(&p, serde_json::to_vec(&v).unwrap()).unwrap();
    assert!(dispatch(&mut loaded, "load_project", &json!({"path":p}))
        .unwrap_err()
        .contains("schema_version 14"));
}

#[test]
fn enclosing_domain_wrappers_and_hidden_nested_nodes_are_rejected_atomically() {
    let d = Temp::new();
    let (mut s, ids) = setup(&d, false);
    let fx = attach(&mut s, &ids, graph("clean_plate_cutout"), true).unwrap()["effect_id"].clone();
    let before = serde_json::to_vec(&s.project).unwrap();
    let err = dispatch(
        &mut s,
        "set_effect_encoding",
        &json!({"clip_id":ids[0],"effect_id":fx,"gamut":0,"transfer":1}),
    )
    .unwrap_err();
    assert!(
        err.contains("closed_form_matte") && err.contains("color-domain wrapper"),
        "{err}"
    );
    assert_eq!(serde_json::to_vec(&s.project).unwrap(), before);
    let err = dispatch(&mut s, "project_set", &json!({"render_quality":"legacy"})).unwrap_err();
    assert!(err.contains("closed_form_matte"), "{err}");
    assert_eq!(serde_json::to_vec(&s.project).unwrap(), before);
    let inner = json!({
        "nodes":[{"id":"trimap","type":"solid","params":{"color":[0.5,0.5,0.5,0.5]}},
                 {"id":"m","type":"closed_form_matte","inputs":{"source":SOURCE_FRAME,"trimap":"trimap"}}],
        "output":"m"
    });
    let outer = json!({
        "nodes":[{"id":"hidden","type":"effect","inputs":{"source":SOURCE_FRAME},
                  "params":{"effect_kind":"vfx_graph","graph":inner.to_string()}}],
        "output":"hidden"
    });
    let err = dispatch(
        &mut s,
        "add_vfx_graph",
        &json!({"clip_id":ids[0],"graph":outer}),
    )
    .unwrap_err();
    assert!(
        err.contains("explicit graph node") && err.contains("closed_form_matte"),
        "{err}"
    );
    assert_eq!(serde_json::to_vec(&s.project).unwrap(), before);
}

#[test]
fn bad_clean_plate_at_hard_background_refuses_impossible_recomposition_but_matte_remains_valid() {
    let d = Temp::new();
    let files = fixtures(&d, false);
    // Material mismatch only at a hard BG pixel. The matte has an authored
    // zero there, but no possible finite straight RGB can reproduce C != B.
    let mut plate = kimo_core::pixels::read(files[2].to_str().unwrap()).unwrap();
    plate.d[0] += 0.2;
    std::fs::write(&files[2], kimo_core::pixels::encode(&plate).unwrap()).unwrap();
    let (mut s, ids) = setup_files(files);
    call(&mut s, "move_clip", json!({"clip_id":ids[2],"start":2}));
    let fx = attach(&mut s, &ids, graph("matte"), false).unwrap()["effect_id"].clone();
    let matte = frame(&mut s).unwrap();
    assert_eq!(&matte.d[..4], &[0., 0., 0., 1.]);
    call(
        &mut s,
        "remove_effect",
        json!({"clip_id":ids[0],"effect_id":fx}),
    );
    call(&mut s, "move_clip", json!({"clip_id":ids[2],"start":0}));
    attach(&mut s, &ids, graph("clean_plate_cutout"), true).unwrap();
    let err = frame(&mut s)
        .err()
        .expect("physically impossible clean-plate reconstruction must refuse");
    assert!(err.contains("cannot recompose zero-alpha pixel 0"), "{err}");
}

#[test]
fn adjustment_host_cannot_silently_discard_solved_alpha() {
    let d = Temp::new();
    let (mut s, ids) = setup(&d, false);
    let track = call(&mut s, "add_track", json!({}))["track_id"].clone();
    let adjustment = call(&mut s, "add_adjustment_layer", json!({"track_id":track,"start":0,"duration":1}))["clip_id"].clone();
    let before = serde_json::to_vec(&s.project).unwrap();
    let mut hosts = ids.clone();
    hosts[0] = adjustment;
    for mode in ["matte", "cutout", "clean_plate_cutout"] {
        let e = attach(&mut s, &hosts, graph(mode), mode == "clean_plate_cutout").unwrap_err();
        assert!(e.contains("adjustment layer") && e.contains("preserve solved alpha"), "{e}");
        assert_eq!(serde_json::to_vec(&s.project).unwrap(), before);
    }
    // A direct-library caller cannot bypass authoring guards by constructing
    // an unsupported clip object, even after its original graph was valid.
    attach(&mut s, &ids, graph("cutout"), false).unwrap();
    s.project.find_clip_mut(ids[0].as_str().unwrap()).unwrap().source = kimo_core::model::Source::Adjustment;
    let e = frame(&mut s).err().expect("direct host must refuse");
    assert!(e.contains("adjustment layer") && e.contains("preserve solved alpha"), "{e}");
}
