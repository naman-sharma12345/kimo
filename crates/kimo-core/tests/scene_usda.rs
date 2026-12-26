//! Exercise the registered command; when requested, load its real on-disk output
//! in Pixar's independent SDK and compare against Kimo's prior CPU transform/projection.
use kimo_core::{
    commands::{dispatch, Session},
    threed::{node_ingest, scene},
};
use serde_json::{json, Value};
use std::{
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};
struct Scratch(PathBuf);
impl Scratch {
    fn new() -> Self {
        static N: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "kimo-scene-usda-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir(&path).unwrap();
        Self(path)
    }
}
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
fn fixture(path: &Path) -> Value {
    let mut a: Value =
        serde_json::from_str(include_str!("../../../examples/scene_usda/shot.json")).unwrap();
    a["path"] = json!(path);
    a
}
fn run(s: &mut Session, a: &Value) -> Result<Value, String> {
    dispatch(s, "export_scene3d_usda", a)
}
#[test]
fn scene_handoff_and_sdk_interoperability() {
    let d = Scratch::new();
    let path = d.0.join("shot.usda");
    let a = fixture(&path);
    let mut ss = Session::new();
    let project = serde_json::to_vec(&ss.project).unwrap();
    let undo = ss.undo.len();
    let result = run(&mut ss, &a).unwrap();
    assert_eq!(result["unique_triangles"], 13);
    assert_eq!(result["instances"], 3);
    let body = std::fs::read_to_string(&path).unwrap();
    assert!(body.contains("instanceable = true"));
    assert!(body.contains("UsdPreviewSurface"));
    assert!(body.contains("DistantLight"));
    assert!(run(&mut ss, &a).unwrap_err().contains("no overwrite"));
    assert_eq!(std::fs::read_to_string(&path).unwrap(), body);
    assert_eq!(ss.undo.len(), undo);
    assert_eq!(serde_json::to_vec(&ss.project).unwrap(), project);
    let Some(python) = std::env::var_os("KIMO_OPENUSD_PYTHON") else {
        eprintln!("Set KIMO_OPENUSD_PYTHON for Pixar SDK interoperability assertions");
        return;
    };
    let scene: scene::Scene = serde_json::from_value(a["scene"].clone()).unwrap();
    let cmp = scene::compile(&scene, &mut scene::Cache::new()).unwrap();
    let mut proofs = vec![];
    for draw in &cmp.draws {
        let world = node_ingest::transform(&draw.stream, draw.world).unwrap();
        let mut vertices = vec![];
        for (local, v) in draw.stream.vertices.iter().zip(&world.vertices) {
            let px = scene
                .camera
                .project(v.position.map(f64::from), 2048, 858)
                .unwrap()
                .unwrap();
            vertices.push(json!({"world":v.position,"normal":v.normal,"uv":local.uv,"local_tangent":local.tangent,"pixel":px}));
        }
        proofs.push(
            json!({"vertices":vertices,"indices":draw.stream.indices,"world_matrix":draw.world}),
        );
    }
    let oracle = d.0.join("kimo.json");
    std::fs::write(&oracle, serde_json::to_vec(&proofs).unwrap()).unwrap();
    // Shuffle every positional array (including sources, materials and nodes)
    // while retaining the stable author IDs. Composed paths and contents must survive.
    let mut b = a.clone();
    b["path"] = json!(d.0.join("reordered.usda"));
    for node in b["scene"]["nodes"].as_array_mut().unwrap() {
        node["source"] = json!(1 - node["source"].as_u64().unwrap());
        node["material"] = json!(2 - node["material"].as_u64().unwrap());
    }
    for k in ["sources", "materials", "nodes"] {
        b["scene"][k].as_array_mut().unwrap().reverse();
        b["ids"][k].as_array_mut().unwrap().reverse();
    }
    run(&mut ss, &b).unwrap();
    let mut metric = a.clone();
    metric["path"] = json!(d.0.join("meters.usda"));
    metric["meters_per_unit"] = json!(1.0);
    run(&mut ss, &metric).unwrap();
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/support/scene_usda_verify.py");
    assert!(std::process::Command::new(python)
        .arg(script)
        .arg(&path)
        .arg(&oracle)
        .arg(b["path"].as_str().unwrap())
        .arg(metric["path"].as_str().unwrap())
        .status()
        .unwrap()
        .success());
}
#[test]
fn invalid_scenes_do_not_publish_or_stage_partial_output() {
    let d = Scratch::new();
    let path = d.0.join("bad.usda");
    let mut ss = Session::new();
    for (pointer, value, needle) in [
        ("/ids/nodes/0", json!("Hero"), "unique"),
        ("/ids/nodes/0", json!("../path"), "identifiers"),
        ("/ids/parents/Boom", json!("Crate"), "cycle"),
        ("/ids/parents/Hero", json!("Nobody"), "unknown parent"),
        ("/scene/nodes/0/world/0", json!([0, 0, 0, 0]), "singular"),
        ("/scene/sources/0/stream/indices/0/0", json!(999), "bounds"),
        (
            "/scene/materials/0/base",
            json!({"image":0,"linear":true,"wrap_s":"repeat","wrap_t":"repeat"}),
            "unsupported texture",
        ),
        (
            "/scene/lights/0",
            json!({"kind":"point","position":[1,2,3],"intensity":[1,1,1],"min_distance":0.01}),
            "unsupported point light",
        ),
        (
            "/scene/sources/1",
            json!({"kind":"gltf_scene","bytes":[],"buffers":[],"derive_tangents":false,"scene_index":0}),
            "unsupported geometry",
        ),
        ("/scene/nodes/1/skeleton", json!({}), "unknown field"),
        ("/meters_per_unit", json!(0), "physical scales"),
        ("/meters_per_scene_unit", json!(1e100), "representable"),
        ("/far", json!(0.15), "near/far"),
        ("/width", json!(0), "raster"),
    ] {
        let mut a = fixture(&path);
        if let Some(v) = a.pointer_mut(pointer) {
            *v = value;
        } else {
            let (p, k) = pointer.rsplit_once('/').unwrap();
            a.pointer_mut(p).unwrap()[k] = value;
        }
        let err = run(&mut ss, &a).unwrap_err();
        assert!(err.contains(needle), "{pointer}: {err}");
        assert!(
            matches!(
                kimo_core::errors::classify(&err).0,
                "invalid_source" | "invalid_value" | "limit_exceeded"
            ),
            "{pointer}: {err}"
        );
        assert!(!path.exists());
    }
    assert_eq!(std::fs::read_dir(&d.0).unwrap().count(), 0);
}
#[test]
fn respects_session_budget_before_mesh_generation() {
    let d = Scratch::new();
    let a = fixture(&d.0.join("bad.usda"));
    let mut ss = Session::new();
    // Keep above general dispatcher overhead; lower the sample cap passed to the command.
    ss.resource_limits.max_samples = 12;
    assert!(run(&mut ss, &a).unwrap_err().contains("budget"));
    assert_eq!(std::fs::read_dir(&d.0).unwrap().count(), 0);
}
