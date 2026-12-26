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
