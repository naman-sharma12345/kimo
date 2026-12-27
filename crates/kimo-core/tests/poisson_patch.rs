//! Actual named-input graph path, independent dense Dirichlet solution,
//! signed scene-linear HDR donor, exact complement, and explicit failure.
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
const W: usize = 18;
// Public project_set admits dimensions >=16. The extra unselected rows
// remain part of the independently checked exact Dirichlet complement.
const H: usize = 16;
struct Temp(PathBuf);
impl Temp {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "kimo-poisson-patch-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir(&path).unwrap();
        Self(path)
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
fn call(s: &mut Session, name: &str, a: Value) -> Value {
    dispatch(s, name, &a).unwrap_or_else(|e| panic!("{name}: {e}"))
}
fn selected(x: usize, y: usize) -> bool {
    ((3..11).contains(&x) && (3..11).contains(&y) && !((6..8).contains(&x) && (6..8).contains(&y)))
        || ((13..16).contains(&x) && (4..7).contains(&y))
}
fn fixtures() -> (Frame, Frame, Frame) {
    let mut target = Frame::new(W, H);
    let mut donor = Frame::new(W, H);
    let mut mask = Frame::new(W, H);
    for y in 0..H {
        for x in 0..W {
            let i = 4 * (y * W + x);
            let rgb = [
                1.75 + ((x * 13 + y * 5) % 17) as f32 / 16.,
                -0.375 + (x % 5) as f32 / 64. - y as f32 / 128.,
                0.25 + ((x * x + 3 * y) % 11) as f32 / 32.,
            ];
            donor.d[i..i + 4].copy_from_slice(&[rgb[0], rgb[1], rgb[2], 1.]);
            let t = if selected(x, y) {
                [5., -2., 3.]
            } else {
                [rgb[0] + 0.5, rgb[1] - 0.125, rgb[2] + 0.25]
            };
            target.d[i..i + 4].copy_from_slice(&[t[0], t[1], t[2], 1.]);
            mask.d[i + 3] = if selected(x, y) { 1. } else { 0.3 };
        }
    }
    (target, donor, mask)
}
fn write(p: &Path, f: &Frame) {
    std::fs::write(p, kimo_core::pixels::encode(f).unwrap()).unwrap();
}
fn setup(d: &Temp, target: &Frame, donor: &Frame, mask: &Frame) -> (Session, [Value; 3]) {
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
    let ids = [
        ("target.kimopx", target),
        ("donor.kimopx", donor),
        ("region.kimopx", mask),
    ]
    .map(|(name, f)| {
        let p = d.0.join(name);
        write(&p, f);
        let aid = call(&mut s, "import_media", json!({"path":p}))["asset_id"].clone();
        let tr = call(&mut s, "add_track", json!({}))["track_id"].clone();
        call(
            &mut s,
            "add_clip",
            json!({"track_id":tr,"source_type":"media","asset_id":aid,"start":0,"duration":1}),
        )["clip_id"]
            .clone()
    });
    (s, ids)
}
fn graph(params: Value) -> Value {
    json!({"nodes":[{"id":"donor","type":"input"},{"id":"region","type":"input"},
        {"id":"patch","type":"poisson_patch","inputs":{"source":SOURCE_FRAME,"donor":"donor","region":"region"},"params":params}],"output":"patch"})
}
fn attach(s: &mut Session, ids: &[Value; 3], g: Value) -> Result<Value, String> {
    dispatch(
        s,
        "add_vfx_graph",
        &json!({"clip_id":ids[0],"graph":g,"clip_inputs":{"donor":ids[1],"region":ids[2]},"hide_inputs":true,"fade":0}),
    )
}
fn frame(s: &mut Session) -> Result<Frame, String> {
    render::prepare_at(&s.project, &mut s.cache, Some(0.5))?;
    render::render_frame_opts(&s.project, 0.5, &s.cache, true)
}
/// Independent absolute-color dense solve: assemble A and boundary RHS
/// directly, then eliminate with row pivot. Does not use correction-space
/// RHS, matrix-free stencil, IC or recurrence from the production solver.
fn oracle(t: &Frame, s: &Frame, mixed: bool) -> Vec<[f64; 3]> {
    let pixels = (0..W * H)
        .filter(|&i| selected(i % W, i / W))
        .collect::<Vec<_>>();
    let n = pixels.len();
    let mut map = vec![None; W * H];
    for (i, &p) in pixels.iter().enumerate() {
        map[p] = Some(i);
    }
    let mut a = vec![vec![0.; n + 3]; n];
    for (i, &p) in pixels.iter().enumerate() {
        a[i][i] = 4.;
        for q in [p - 1, p + 1, p - W, p + W] {
            let mut gt = [0.; 3];
            let mut gs = [0.; 3];
            for c in 0..3 {
                gt[c] = t.d[4 * p + c] as f64 - t.d[4 * q + c] as f64;
                gs[c] = s.d[4 * p + c] as f64 - s.d[4 * q + c] as f64;
            }
            let mag = |g: [f64; 3]| g[0] * g[0] + g[1] * g[1] + g[2] * g[2];
            let g = if mixed && mag(gt) > mag(gs) { gt } else { gs };
            for c in 0..3 {
                a[i][n + c] += g[c];
            }
            if let Some(j) = map[q] {
                a[i][j] -= 1.;
            } else {
                for c in 0..3 {
                    a[i][n + c] += t.d[4 * q + c] as f64;
                }
            }
        }
    }
    for i in 0..n {
        let p = (i..n)
            .max_by(|&p, &q| a[p][i].abs().partial_cmp(&a[q][i].abs()).unwrap())
            .unwrap();
        a.swap(i, p);
        let d = a[i][i];
        assert!(d.abs() > 1e-12);
        for j in i..n + 3 {
            a[i][j] /= d;
        }
        let row = a[i].clone();
        for k in 0..n {
            if k != i {
                let f = a[k][i];
                for j in i..n + 3 {
                    a[k][j] -= f * row[j];
                }
            }
        }
    }
    let mut out =
        t.d.chunks_exact(4)
            .map(|p| [p[0] as f64, p[1] as f64, p[2] as f64])
            .collect::<Vec<_>>();
    for (i, &p) in pixels.iter().enumerate() {
        out[p] = [a[i][n], a[i][n + 1], a[i][n + 2]];
    }
    out
}
#[test]
fn real_graph_donor_and_mixed_match_independent_dense_hdr_solution() {
    let d = Temp::new();
    let (target, donor, mask) = fixtures();
    let (mut s, ids) = setup(&d, &target, &donor, &mask);
    for mode in ["donor", "mixed"] {
        attach(
            &mut s,
            &ids,
            graph(json!({"guidance":mode,"tolerance":1e-10})),
        )
        .unwrap();
        let actual = frame(&mut s).unwrap();
        let want = oracle(&target, &donor, mode == "mixed");
        let mut max = 0.0_f64;
        for (i, p) in actual.d.chunks_exact(4).enumerate() {
            assert_eq!(p[3], 1.);
            for j in 0..3 {
                max = max.max((p[j] as f64 - want[i][j]).abs());
                if !selected(i % W, i / W) {
                    assert_eq!(p[j].to_bits(), target.d[4 * i + j].to_bits());
                } else if mode == "donor" {
                    assert!((p[j] - (donor.d[4 * i + j] + [0.5, -0.125, 0.25][j])).abs() < 2e-6);
                }
            }
        }
        assert!(max < 2e-6, "{mode} dense error {max}");
        assert_eq!(
            frame(&mut s).unwrap().d,
            actual.d,
            "deterministic repeated render"
        );
    }
    let path = d.0.join("patch.kimo");
    call(&mut s, "save_project", json!({"path":path}));
    let mut v: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    assert_eq!(v["kimo"]["schema_version"], 16);
    let mut loaded = Session::new();
    call(&mut loaded, "load_project", json!({"path":path}));
    assert_eq!(frame(&mut loaded).unwrap().d, frame(&mut s).unwrap().d);
    v["kimo"]["schema_version"] = json!(15);
    std::fs::write(&path, serde_json::to_vec(&v).unwrap()).unwrap();
    assert!(dispatch(&mut loaded, "load_project", &json!({"path":path}))
        .unwrap_err()
        .contains("schema_version 16"));
}
#[test]
fn actual_graph_explicit_bad_regions_opaque_host_and_nonconvergence() {
    let d = Temp::new();
    let (target, mut donor, mut mask) = fixtures();
    let (mut s, ids) = setup(&d, &target, &donor, &mask);
    let before = serde_json::to_vec(&s.project).unwrap();
    for (key, value) in [
        ("guidance", json!("guess")),
        ("threshold", json!(1.)),
        ("iterations", json!(0)),
        ("tolerance", json!(1.)),
        ("unknown", json!(true)),
    ] {
        let mut p = json!({});
        p[key] = value;
        assert!(attach(&mut s, &ids, graph(p)).unwrap_err().contains(key));
        assert_eq!(serde_json::to_vec(&s.project).unwrap(), before);
    }
    attach(
        &mut s,
        &ids,
        graph(json!({"tolerance":1e-10,"iterations":1})),
    )
    .unwrap();
    let err = frame(&mut s)
        .err()
        .expect("one strict iteration cannot solve textured domain");
    assert!(err.contains("did not converge"), "{err}");
    let fx = attach(&mut s, &ids, graph(json!({}))).unwrap()["effect_id"].clone();
    let before = serde_json::to_vec(&s.project).unwrap();
    assert!(dispatch(
        &mut s,
        "set_effect_encoding",
        &json!({"clip_id":ids[0],"effect_id":fx,"gamut":0,"transfer":1})
    )
    .unwrap_err()
    .contains("color-domain wrapper"));
    assert_eq!(serde_json::to_vec(&s.project).unwrap(), before);
    mask.d[3] = 1.;
    write(&d.0.join("region.kimopx"), &mask);
    s.cache = render::Cache::new();
    let err = frame(&mut s).err().expect("selected border must refuse");
    assert!(err.contains("target collar"), "{err}");
    mask.d[3] = 0.;
    write(&d.0.join("region.kimopx"), &mask);
    donor.d[3] = 0.5;
    write(&d.0.join("donor.kimopx"), &donor);
    s.cache = render::Cache::new();
    let err = frame(&mut s).err().expect("nonopaque donor must refuse");
    assert!(
        err.contains("donor") && err.contains("exactly opaque"),
        "{err}"
    );
}
#[test]
fn empty_explicit_region_is_exact_identity() {
    let d = Temp::new();
    let (target, donor, mut mask) = fixtures();
    for p in mask.d.chunks_exact_mut(4) {
        p[3] = 0.;
    }
    let (mut s, ids) = setup(&d, &target, &donor, &mask);
    attach(&mut s, &ids, graph(json!({}))).unwrap();
    assert_eq!(frame(&mut s).unwrap().d, target.d);
}

#[test]
fn adjustment_layer_is_not_an_opaque_registered_picture_host() {
    let d = Temp::new();
    let (target, donor, mask) = fixtures();
    let (mut s, ids) = setup(&d, &target, &donor, &mask);
    let track = call(&mut s, "add_track", json!({}))["track_id"].clone();
    let adjustment = call(
        &mut s,
        "add_adjustment_layer",
        json!({"track_id":track,"start":0,"duration":1}),
    )["clip_id"]
        .clone();
    let before = serde_json::to_vec(&s.project).unwrap();
    let bad = [adjustment, ids[1].clone(), ids[2].clone()];
    assert!(attach(&mut s, &bad, graph(json!({})))
        .unwrap_err()
        .contains("RGB-only adjustment layer"));
    assert_eq!(serde_json::to_vec(&s.project).unwrap(), before);
    attach(&mut s, &ids, graph(json!({}))).unwrap();
    s.project
        .find_clip_mut(ids[0].as_str().unwrap())
        .unwrap()
        .source = kimo_core::model::Source::Adjustment;
    assert!(frame(&mut s)
        .err()
        .unwrap()
        .contains("RGB-only adjustment layer"));
}
