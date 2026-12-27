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
        (
            "/meters_per_scene_unit",
            json!(1e100),
            "outside the allowed range",
        ),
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
        let code = kimo_core::errors::classify(&err).0;
        if pointer == "/meters_per_scene_unit" {
            // The public dispatcher intentionally rejects this numeric range
            // before the scene exporter runs; that is also atomic rejection.
            assert_eq!(code, "sandbox_rejected", "{pointer}: {err}");
        } else {
            assert!(
                matches!(code, "invalid_source" | "invalid_value" | "limit_exceeded"),
                "{pointer}: {err}"
            );
        }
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

#[test]
fn optional_sdk_return_path_recovers_editable_meshes_and_real_dcc_edits() {
    let Some(python) = std::env::var_os("KIMO_OPENUSD_PYTHON") else {
        return;
    };
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let script = root.join("../../tools/scene_usd_to_kimo.py");
    let d = Scratch::new();
    let src = d.0.join("source.usda");
    let mut ss = Session::new();
    let mut a = fixture(&src);
    // Source draw order != hierarchy traversal order: exact depth ties must
    // still take Kimo's original draw on return.
    for k in ["scene", "ids"] {
        a[k]["nodes"].as_array_mut().unwrap().swap(0, 2);
    }
    a["scene"]["materials"][0]["ao_strength"] = json!(0.45);
    a["scene"]["materials"][0]["normal_scale"] = json!(-0.8);
    run(&mut ss, &a).unwrap();
    let import = |s: &Path, f: &str| -> Value {
        let o = std::process::Command::new(&python)
            .arg(&script)
            .arg(s)
            .args(["--meters-per-scene-unit", "0.025", "--target-path"])
            .arg(d.0.join(f))
            .output()
            .unwrap();
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        serde_json::from_slice(&o.stdout).unwrap()
    };
    let restored = import(&src, "restored.usda");
    assert_eq!(restored["ids"], a["ids"]);
    for k in ["sources", "nodes", "materials", "lights"] {
        assert_eq!(
            restored["scene"][k].as_array().unwrap().len(),
            a["scene"][k].as_array().unwrap().len()
        );
    }
    for s in restored["scene"]["sources"].as_array().unwrap() {
        assert_eq!(s["kind"], "stream");
    }
    assert_eq!(
        restored["scene"]["materials"][0]["ao_strength"],
        a["scene"]["materials"][0]["ao_strength"]
    );
    assert_eq!(
        restored["scene"]["materials"][0]["normal_scale"],
        a["scene"]["materials"][0]["normal_scale"]
    );
    let draw = |v: &Value| {
        let sc: scene::Scene = serde_json::from_value(v["scene"].clone()).unwrap();
        let compiled = scene::compile(&sc, &mut scene::Cache::new()).unwrap();
        scene::render_cpu(&compiled, 320, 134).unwrap()
    };
    let original = draw(&a);
    let round = draw(&restored);
    assert!(original.covered > 0);
    assert_eq!(original.covered, round.covered);
    let max = original
        .frame
        .d
        .iter()
        .zip(&round.frame.d)
        .map(|(a, b)| (a - b).abs())
        .fold(0f32, f32::max);
    assert!(max < 1e-5, "round-trip CPU frame maximum difference {max}");
    eprintln!(
        "USD return: {} covered pixels, max RGBA difference {max}",
        round.covered
    );
    run(&mut ss, &restored).unwrap();
    let edits = root.join("tests/support/scene_usda_edits.py");
    assert!(std::process::Command::new(&python)
        .arg(edits)
        .arg(&src)
        .arg(&script)
        .status()
        .unwrap()
        .success());
    let edited = import(&d.0.join("artist.usda"), "edited-back.usda");
    assert_eq!(edited["ids"], a["ids"]);
    assert_eq!(
        edited["scene"]["sources"][0]["stream"]["vertices"][1]["position"][0],
        3.0
    );
    assert_eq!(edited["scene"]["materials"][0]["roughness"], 0.75);
    assert_eq!(
        edited["scene"]["lights"][0]["radiance"],
        json!([4., 2., 1.])
    );
    for (i, n) in a["scene"]["nodes"].as_array().unwrap().iter().enumerate() {
        let before = n["world"][0][3].as_f64().unwrap();
        let after = edited["scene"]["nodes"][i]["world"][0][3].as_f64().unwrap();
        assert!(
            (after - before - 2.).abs() < 1e-10,
            "inherited hierarchy edit"
        );
    }
    run(&mut ss, &edited).unwrap();
    assert_ne!(
        draw(&edited).frame.d,
        round.frame.d,
        "DCC edits must change actual Kimo frame"
    );
}

#[test]
fn foreign_standard_usd_sdk_editable_ingest_geometry_and_render() {
    let Some(python) = std::env::var_os("KIMO_OPENUSD_PYTHON") else {
        eprintln!("Set KIMO_OPENUSD_PYTHON for independent foreign USD import assertions");
        return;
    };
    let d = Scratch::new();
    let out = d.0.join("foreign");
    let script = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tools/validation/foreign_scene_usd_reference.py");
    assert!(std::process::Command::new(python)
        .arg(script)
        .arg("--out")
        .arg(&out)
        .status()
        .unwrap()
        .success());
    let load = |name: &str| -> Value {
        serde_json::from_slice(&std::fs::read(out.join(name)).unwrap()).unwrap()
    };
    let imported = load("imported.json");
    let edited = load("edited-imported.json");
    let oracle = load("oracle.json");
    let a = &imported["export_args"];
    let e = &edited["export_args"];
    assert_eq!(a["ids"], e["ids"]);
    assert_eq!(oracle["corners"], 12);
    let source: scene::Scene = serde_json::from_value(a["scene"].clone()).unwrap();
    let compiled = scene::compile(&source, &mut scene::Cache::new()).unwrap();
    assert_eq!(compiled.draws.len(), 2);
    let close = |actual: &[f64], want: &Value, tol: f64| {
        for (got, v) in actual.iter().zip(want.as_array().unwrap()) {
            assert!(
                (got - v.as_f64().unwrap()).abs() <= tol,
                "actual {got} expected {v}"
            );
        }
    };
    for (draw, check) in compiled
        .draws
        .iter()
        .zip(oracle["meshes"].as_array().unwrap())
    {
        let world = node_ingest::transform(&draw.stream, draw.world).unwrap();
        for c in check["corners"].as_array().unwrap() {
            let vi = c["vertex_index"].as_u64().unwrap() as usize;
            let v = &world.vertices[vi];
            close(&v.position.map(f64::from), &c["world"], 4e-7);
            close(&v.normal.map(f64::from), &c["normal"], 2e-7);
            close(&v.uv.map(f64::from), &c["uv"], 1e-9);
            close(
                &source
                    .camera
                    .project(v.position.map(f64::from), 160, 90)
                    .unwrap()
                    .unwrap(),
                &c["pixel"],
                3e-5,
            );
        }
        for (before, after) in draw.stream.indices.iter().zip(&world.indices) {
            assert_eq!(
                if check["flipped"].as_bool().unwrap() {
                    [before[0], before[2], before[1]]
                } else {
                    *before
                },
                *after
            );
        }
    }
    let before = scene::render_cpu(&compiled, 160, 90).unwrap();
    let edited_scene: scene::Scene = serde_json::from_value(e["scene"].clone()).unwrap();
    let edited_compiled = scene::compile(&edited_scene, &mut scene::Cache::new()).unwrap();
    let after = scene::render_cpu(&edited_compiled, 160, 90).unwrap();
    assert!(before.covered > 100 && after.covered > 100);
    assert_ne!(before.frame.d, after.frame.d);
    // The independently loaded foreign stage also returns an ordinary scene
    // usable by the unchanged, native Kimo static exporter.
    let mut session = Session::new();
    let original = serde_json::to_vec(&session.project).unwrap();
    assert_eq!(run(&mut session, a).unwrap()["instances"], 2);
    assert_eq!(serde_json::to_vec(&session.project).unwrap(), original);
    assert!(Path::new(a["path"].as_str().unwrap()).is_file());
}
