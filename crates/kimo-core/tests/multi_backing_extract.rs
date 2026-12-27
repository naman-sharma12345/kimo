//! Native timeline graph, exact dyadic independent affine-image oracle,
//! registered actual inputs, scalar coverage vs chromatic transmission.
use kimo_core::{
    commands::{dispatch, Session},
    effects::Frame,
    render,
};
use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};
const W: usize = 32;
const H: usize = 24;
const BACK: [[f32; 3]; 4] = [
    [0.125, -0.25, 0.25],
    [0.875, 0.75, 1.25],
    [1.625, 1.5, 2.],
    [0.5, 0.25, 0.625],
];
const ROLES: [(&str, &str); 4] = [
    ("capture0", "backing0"),
    ("capture1", "backing1"),
    ("capture2", "backing2"),
    ("heldout_capture", "heldout_backing"),
];
struct Temp(PathBuf);
impl Temp {
    fn new() -> Self {
        static N: AtomicU64 = AtomicU64::new(0);
        loop {
            let p = std::env::temp_dir().join(format!(
                "kimo-multi-backing-{}-{}",
                std::process::id(),
                N.fetch_add(1, Ordering::Relaxed)
            ));
            match std::fs::create_dir(&p) {
                Ok(()) => return Self(p),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => panic!("{e}"),
            }
        }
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
fn write(path: &Path, f: &Frame) {
    std::fs::write(path, kimo_core::pixels::encode(f).unwrap()).unwrap();
}
fn read(path: &Path) -> Frame {
    kimo_core::pixels::read(path.to_str().unwrap()).unwrap()
}
fn fixture(chromatic: bool, output: &str) -> (BTreeMap<String, Frame>, Frame, Frame, Vec<bool>) {
    let mut frames = BTreeMap::new();
    for (c, b) in ROLES {
        frames.insert(c.to_owned(), Frame::new(W, H));
        frames.insert(b.to_owned(), Frame::new(W, H));
    }
    if output == "composite" {
        frames.insert("target".into(), Frame::new(W, H));
    }
    let mut expected = Frame::new(W, H);
    let mut target = Frame::new(W, H);
    let mut clear = Vec::new();
    for y in 0..H {
        for x in 0..W {
            let i = 4 * (y * W + x);
            let a = if (5..27).contains(&x) && (4..20).contains(&y) {
                ((x * 7 + y * 3) % 17) as f32 / 16.
            } else {
                0.
            };
            let t = if chromatic {
                [1. - a / 2., 1. - a, 1. - a * 0.75]
            } else {
                [1. - a; 3]
            };
            let foreground = [
                -0.625 + (x % 4) as f32 / 32.,
                2.5 + (y % 7) as f32 / 32.,
                0.75 + (x % 5) as f32 / 32.,
            ];
            let p = foreground.map(|v| v * a);
            let offset = [
                (x % 5) as f32 / 32.,
                (y % 3) as f32 / 64.,
                ((x + y) % 7) as f32 / 64.,
            ];
            for (j, (cr, br)) in ROLES.iter().enumerate() {
                let b: [f32; 3] = std::array::from_fn(|k| BACK[j][k] + offset[k]);
                let c: [f32; 3] = std::array::from_fn(|k| {
                    (f64::from(p[k]) + f64::from(t[k]) * f64::from(b[k])) as f32
                });
                frames.get_mut(*cr).unwrap().d[i..i + 4].copy_from_slice(&[c[0], c[1], c[2], 1.]);
                frames.get_mut(*br).unwrap().d[i..i + 4].copy_from_slice(&[b[0], b[1], b[2], 1.]);
            }
            let b = [
                -0.375 + x as f32 / 64.,
                3. + y as f32 / 64.,
                0.5 + ((x * y) % 7) as f32 / 32.,
            ];
            target.d[i..i + 4].copy_from_slice(&[b[0], b[1], b[2], 1.]);
            if let Some(f) = frames.get_mut("target") {
                f.d[i..i + 4].copy_from_slice(&target.d[i..i + 4]);
            }
            let q = match output {
                "composite" => {
                    let c: [f32; 3] = std::array::from_fn(|j| {
                        (f64::from(p[j]) + f64::from(t[j]) * f64::from(b[j])) as f32
                    });
                    [c[0], c[1], c[2], 1.]
                }
                "cutout" => [p[0], p[1], p[2], a],
                "matte" => [a, a, a, 1.],
                "transmittance" => [t[0], t[1], t[2], 1.],
                "associated_foreground" => [p[0], p[1], p[2], 1.],
                _ => panic!("bad output"),
            };
            expected.d[i..i + 4].copy_from_slice(&q);
            clear.push(a == 0.);
        }
    }
    (frames, expected, target, clear)
}
fn setup(d: &Temp, frames: &BTreeMap<String, Frame>) -> (Session, Value, BTreeMap<String, Value>) {
    let mut s = Session::new();
    call(
        &mut s,
        "project_set",
        json!({"width":W,"height":H,"fps":24,"render_quality":"current","hdr_tonemap":false,"color_tag_sanity":false,"frame_blend_conform":false,"adaptive_denoise":false}),
    );
    call(
        &mut s,
        "set_color_pipeline",
        json!({"settings":{"enabled":true,"input_transfer":0,"input_gamut":0,"working_gamut":0,"tone_map":false,"gamut_compress":false}}),
    );
    let mut clips = BTreeMap::new();
    for (name, f) in frames {
        let path = d.0.join(format!("{name}.kimopx"));
        write(&path, f);
        let asset = call(&mut s, "import_media", json!({"path":path}))["asset_id"].clone();
        let tr = call(&mut s, "add_track", json!({}))["track_id"].clone();
        let clip=call(&mut s,"add_clip",json!({"track_id":tr,"asset_id":asset,"source_type":"media","start":0,"duration":1.,"fit":"stretch"}))["clip_id"].clone();
        clips.insert(name.clone(), clip);
    }
    let tr = call(&mut s, "add_track", json!({}))["track_id"].clone();
    let host = call(
        &mut s,
        "add_clip",
        json!({"track_id":tr,"source_type":"solid","color":[0.,0.,0.],"start":0,"duration":1.}),
    )["clip_id"]
        .clone();
    (s, host, clips)
}
fn graph(clips: &BTreeMap<String, Value>, model: &str, output: &str) -> Value {
    let mut nodes = clips
        .keys()
        .map(|k| json!({"id":k,"type":"input"}))
        .collect::<Vec<_>>();
    let ports = clips
        .keys()
        .map(|k| (k.clone(), json!(k)))
        .collect::<BTreeMap<_, _>>();
    let mut params = json!({"model":model,"output":output,"min_training_span":0.15,"min_holdout_separation":0.15,"max_training_residual":2e-6,"max_holdout_residual":2e-6});
    if output == "cutout" {
        params["min_positive_alpha"] = json!(1e-5);
    }
    nodes.push(
        json!({"id":"extract","type":"multi_backing_extract","inputs":ports,"params":params}),
    );
    json!({"nodes":nodes,"output":"extract"})
}
fn attach(
    s: &mut Session,
    host: &Value,
    clips: &BTreeMap<String, Value>,
    g: Value,
) -> Result<Value, String> {
    dispatch(
        s,
        "add_vfx_graph",
        &json!({"clip_id":host,"clip_inputs":clips,"graph":g,"hide_inputs":true,"fade":0}),
    )
}
fn rendered(s: &mut Session) -> Result<Frame, String> {
    render::prepare_at(&s.project, &mut s.cache, Some(0.5))?;
    render::render_frame_opts(&s.project, 0.5, &s.cache, true)
}
fn compare(a: &Frame, b: &Frame) {
    let err =
        a.d.iter()
            .zip(&b.d)
            .map(|(a, b)| (a - b).abs())
            .fold(0., f32::max);
    assert!(err <= 2e-6, "full native raster max error {err}");
}
#[test]
fn native_scalar_and_chromatic_exact_raster_reconstruction() {
    for (model, output) in [
        ("scalar", "cutout"),
        ("scalar", "matte"),
        ("scalar", "composite"),
        ("chromatic", "composite"),
        ("chromatic", "transmittance"),
        ("chromatic", "associated_foreground"),
    ] {
        let d = Temp::new();
        let (f, truth, target, clear) = fixture(model == "chromatic", output);
        let (mut s, host, clips) = setup(&d, &f);
        attach(&mut s, &host, &clips, graph(&clips, model, output)).unwrap();
        let got = rendered(&mut s).unwrap();
        compare(&got, &truth);
        for (i, &c) in clear.iter().enumerate() {
            if c && output == "composite" {
                assert_eq!(
                    got.d[4 * i..4 * i + 4]
                        .iter()
                        .map(|p| p.to_bits())
                        .collect::<Vec<_>>(),
                    target.d[4 * i..4 * i + 4]
                        .iter()
                        .map(|p| p.to_bits())
                        .collect::<Vec<_>>()
                );
            }
            if c && output == "cutout" {
                assert_eq!(got.d[4 * i..4 * i + 4], [0.; 4]);
            }
        }
        if model == "chromatic" && output == "composite" {
            let path = d.0.join("turnover.kimo");
            call(&mut s, "save_project", json!({"path":path}));
            let mut v: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
            assert_eq!(v["kimo"]["schema_version"], 22);
            let mut loaded = Session::new();
            call(&mut loaded, "load_project", json!({"path":path}));
            assert_eq!(rendered(&mut loaded).unwrap().d, got.d);
            v["kimo"]["schema_version"] = json!(21);
            let old = d.0.join("downgraded.kimo");
            std::fs::write(&old, serde_json::to_vec(&v).unwrap()).unwrap();
            assert!(dispatch(&mut loaded, "load_project", &json!({"path":old}))
                .unwrap_err()
                .contains("schema_version 22"));
        }
    }
}
#[test]
fn strict_bindings_heldout_only_admission_and_typed_refusals() {
    let d = Temp::new();
    let (f, truth, _, _) = fixture(false, "composite");
    let (mut s, host, clips) = setup(&d, &f);
    let g = graph(&clips, "scalar", "composite");
    let before = serde_json::to_vec(&s.project).unwrap();
    let mut alias = clips.clone();
    alias.insert("heldout_capture".into(), clips["capture1"].clone());
    assert!(attach(&mut s, &host, &alias, g.clone())
        .unwrap_err()
        .contains("alias"));
    let mut bad = g.clone();
    bad["nodes"].as_array_mut().unwrap().last_mut().unwrap()["params"]["output"] = json!("cutout");
    bad["nodes"].as_array_mut().unwrap().last_mut().unwrap()["params"]["model"] =
        json!("chromatic");
    assert!(attach(&mut s, &host, &clips, bad)
        .unwrap_err()
        .contains("chromatic transmission"));
    assert!(dispatch(
        &mut s,
        "add_vfx_graph",
        &json!({"clip_id":host,"graph":g,"clip_inputs":clips,"hide_inputs":true,"mix":0.5})
    )
    .unwrap_err()
    .contains("mix=1"));
    assert_eq!(before, serde_json::to_vec(&s.project).unwrap());
    let fx = attach(&mut s, &host, &clips, g.clone()).unwrap()["effect_id"].clone();
    let exact = rendered(&mut s).unwrap();
    compare(&exact, &truth);
    let state = serde_json::to_vec(&s.project).unwrap();
    assert!(dispatch(
        &mut s,
        "set_effect_encoding",
        &json!({"clip_id":host,"effect_id":fx,"gamut":0,"transfer":1})
    )
    .unwrap_err()
    .contains("color-domain wrapper"));
    assert_eq!(state, serde_json::to_vec(&s.project).unwrap());
    assert!(
        dispatch(&mut s, "project_set", &json!({"hdr_tonemap":true}))
            .unwrap_err()
            .contains("hdr_tonemap")
    );
    assert_eq!(state, serde_json::to_vec(&s.project).unwrap());
    // Same actual bytes for all training pairs; a bounded heldout-only
    // change must not change a single fitted composite FLOAT word.
    let hf = d.0.join("heldout_capture.kimopx");
    let mut changed = read(&hf);
    changed.d[4 * (W * 10 + 12)] += 5e-7;
    write(&hf, &changed);
    s.cache = render::Cache::new();
    assert_eq!(rendered(&mut s).unwrap().d, exact.d);
    changed.d[4 * (W * 10 + 12)] += 0.01;
    write(&hf, &changed);
    s.cache = render::Cache::new();
    assert!(rendered(&mut s).err().unwrap().contains("held-out pair"));
    write(&hf, &f["heldout_capture"]);
    let bf = d.0.join("backing1.kimopx");
    write(&bf, &f["backing0"]);
    let b2 = d.0.join("backing2.kimopx");
    write(&b2, &f["backing0"]);
    s.cache = render::Cache::new();
    assert!(rendered(&mut s)
        .err()
        .unwrap()
        .contains("training backing contrast"));
    write(&bf, &f["backing1"]);
    write(&b2, &f["backing2"]);
    let mut nonopaque = read(&hf);
    nonopaque.d[3] = 0.5;
    write(&hf, &nonopaque);
    s.cache = render::Cache::new();
    assert!(rendered(&mut s)
        .err()
        .unwrap()
        .contains("exactly opaque alpha"));
    write(&hf, &f["heldout_capture"]);
    s.cache = render::Cache::new();
    assert_eq!(rendered(&mut s).unwrap().d, exact.d);
}

#[test]
fn native_declared_role_dependencies_mattes_and_effect_mask_fail_closed() {
    let d = Temp::new();
    let (f, _, _, _) = fixture(false, "composite");
    let (mut s, host, clips) = setup(&d, &f);
    let g = graph(&clips, "scalar", "composite");
    // Track-matted plates cannot silently be read as isolated pre-track-
    // matte images. Use target (not training/heldout) to isolate this gate.
    call(
        &mut s,
        "set_track_matte",
        json!({"clip_id":clips["backing0"],"matte_clip_id":clips["target"],"mode":"alpha_inverted"}),
    );
    let before = serde_json::to_vec(&s.project).unwrap();
    assert!(attach(&mut s, &host, &clips, g.clone())
        .unwrap_err()
        .contains("track-matted"));
    assert_eq!(before, serde_json::to_vec(&s.project).unwrap());
    call(
        &mut s,
        "remove_track_matte",
        json!({"clip_id":clips["backing0"]}),
    );
    let fx = attach(&mut s, &host, &clips, g.clone()).unwrap()["effect_id"].clone();
    let before = serde_json::to_vec(&s.project).unwrap();
    assert!(dispatch(
        &mut s,
        "set_track_matte",
        &json!({"clip_id":clips["heldout_capture"],"matte_clip_id":clips["target"],"mode":"alpha"})
    )
    .unwrap_err()
    .contains("track-matted"));
    assert_eq!(before, serde_json::to_vec(&s.project).unwrap());
    // Heldout -> training direct explicit dependency is forbidden.
    assert!(dispatch(&mut s,"add_set_channels",&json!({"clip_id":clips["heldout_capture"],"ref_clip_id":clips["capture0"],"r_source":"ref","r_channel":"red"})).unwrap_err().contains("transitive training/heldout dependency"));
    assert_eq!(before, serde_json::to_vec(&s.project).unwrap());
    // Training -> intermediate -> heldout must fail even though the graph
    // input slots and clip IDs are all different.
    let tr = call(&mut s, "add_track", json!({}))["track_id"].clone();
    let bridge = call(
        &mut s,
        "add_clip",
        json!({"track_id":tr,"source_type":"solid","color":[0.1,0.2,0.3],"start":0,"duration":1.}),
    )["clip_id"]
        .clone();
    call(
        &mut s,
        "add_set_channels",
        json!({"clip_id":clips["capture0"],"ref_clip_id":bridge,"r_source":"ref","r_channel":"red"}),
    );
    let before = serde_json::to_vec(&s.project).unwrap();
    assert!(dispatch(&mut s,"add_set_channels",&json!({"clip_id":bridge,"ref_clip_id":clips["heldout_capture"],"r_source":"ref","r_channel":"red"})).unwrap_err().contains("transitive training/heldout dependency"));
    assert_eq!(before, serde_json::to_vec(&s.project).unwrap());
    // A mask layer is fine for intentional downstream use, but the graph
    // effect itself must not blend its verified result with the carrier.
    let mask=call(&mut s,"add_mask",json!({"clip_id":host,"kind":"rect","mode":"none","params":{"cx":0.5,"cy":0.5,"w":0.5,"h":0.5}}))["mask_id"].clone();
    let before = serde_json::to_vec(&s.project).unwrap();
    assert!(dispatch(
        &mut s,
        "set_effect_mask",
        &json!({"clip_id":host,"effect_id":fx,"mask_id":mask})
    )
    .unwrap_err()
    .contains("effect-level mask_layer"));
    assert_eq!(before, serde_json::to_vec(&s.project).unwrap());
}

#[test]
fn scalar_cutout_intentionally_composes_in_downstream_graph() {
    let d = Temp::new();
    let (f, p, _, _) = fixture(false, "cutout");
    let (mut s, host, clips) = setup(&d, &f);
    let mut g = graph(&clips, "scalar", "cutout");
    let nodes = g["nodes"].as_array_mut().unwrap();
    nodes.push(
        json!({"id":"creative_backdrop","type":"solid","params":{"color":[0.25,0.5,0.75,1.]}}),
    );
    nodes.push(json!({"id":"composite_downstream","type":"alpha_composite","inputs":{"source":"extract","backdrop":"creative_backdrop"},"params":{"op":"source_over"}}));
    g["output"] = json!("composite_downstream");
    attach(&mut s, &host, &clips, g).unwrap();
    let r = rendered(&mut s).unwrap();
    let mut expected = p;
    for v in expected.d.chunks_exact_mut(4) {
        let a = v[3];
        for j in 0..3 {
            v[j] += (1. - a) * [0.25, 0.5, 0.75][j];
        }
        v[3] = 1.;
    }
    compare(&r, &expected);
}
