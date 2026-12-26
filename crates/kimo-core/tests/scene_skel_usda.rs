//! Export actual animated native skin sources; the optional SDK independently
//! computes skinning transforms and all mesh points, rather than parsing text.
use kimo_core::{
    commands::{dispatch, Session},
    threed::{
        animate::{self, Animation},
        node_ingest,
        scene::{self, Scene},
    },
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
        let p = std::env::temp_dir().join(format!(
            "kimo-usdskel-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir(&p).unwrap();
        Self(p)
    }
}
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
fn qz(deg: f64) -> [f64; 4] {
    let a = deg.to_radians() / 2.;
    [a.cos(), 0., 0., a.sin()]
}
fn qx(deg: f64) -> [f64; 4] {
    let a = deg.to_radians() / 2.;
    [a.cos(), a.sin(), 0., 0.]
}
fn pose(t: [f64; 3], q: [f64; 4]) -> Value {
    json!({"translation":t,"rotation":q,"scale":[1,1,1]})
}
fn fixture(path: &Path) -> Value {
    let mut sc: Value =
        serde_json::from_str(include_str!("../../../examples/skin_rig/arm.json")).unwrap();
    let sk = &mut sc["sources"][0]["skin"];
    sk["joints"][0]["keys"] = json!([{"time":0,"local":pose([0.;3],qz(0.))},
        {"time":1.375,"local":pose([0.5,-0.2,0.3],qz(-33.))},{"time":2,"local":pose([0.,0.4,0.4],qz(22.))}]);
    sk["joints"][1]["keys"] = json!([{"time":0,"local":pose([2.,0.,0.],qz(0.))},
        {"time":0.75,"local":pose([2.,0.,0.],qx(55.))},{"time":2,"local":pose([2.,0.,0.],qz(80.))}]);
    // Child declared before parent proves path/topological ordering, separate from author array order.
    sk["joints"].as_array_mut().unwrap().reverse();
    let mut lbs = sc["sources"][0].clone();
    lbs["skin"]["method"] = json!("linear_blend");
    sc["sources"].as_array_mut().unwrap().push(lbs);
    sc["nodes"][0]["world"] = json!([
        [0., -1.2, 0., 1.],
        [1.2, 0., 0., 0.],
        [0., 0., 0.9, 3.],
        [0., 0., 0., 1.]
    ]);
    let mut third = sc["nodes"][1].clone();
    third["source"] = json!(1);
    third["material"] = json!(1);
    third["world"] = json!([
        [-1., 0., 0., 4.],
        [0., 1., 0., 2.],
        [0., 0., 1., 3.],
        [0., 0., 0., 1.]
    ]);
    sc["nodes"].as_array_mut().unwrap().push(third);
    let mut m = sc["materials"][0].clone();
    m["double_sided"] = json!(true);
    m["albedo"] = json!([0.15, 0.6, 0.4]);
    sc["materials"].as_array_mut().unwrap().push(m);
    json!({"scene":sc,"path":path,"ids":{"sources":["ArmDQ","ArmLBS"],"nodes":["A","B","C"],"materials":["Warm","Cool"],"lights":["Key"],"parents":{"B":"A"}},
       "meters_per_scene_unit":0.025,"meters_per_unit":0.01,"width":320,"height":180,"far":100,
       "animation":{"start_time":0.125,"end_time":1.875,"time_codes_per_second":24000./1001.,"start_time_code":1001.}})
}
fn run(s: &mut Session, a: &Value) -> Result<Value, String> {
    dispatch(s, "export_scene3d_skel_usda", a)
}
#[test]
fn animated_skin_interop_no_clobber_and_optional_sdk_numeric_oracle() {
    let d = Scratch::new();
    let path = d.0.join("shot.usda");
    let a = fixture(&path);
    let mut ss = Session::new();
    let project = serde_json::to_vec(&ss.project).unwrap();
    let r = run(&mut ss, &a).unwrap();
    assert_eq!(r["rig_sources"], 2);
    assert_eq!(r["unique_vertices"], 578);
    let bytes = std::fs::read(&path).unwrap();
    assert!(run(&mut ss, &a).is_err());
    assert_eq!(std::fs::read(&path).unwrap(), bytes);
    assert_eq!(serde_json::to_vec(&ss.project).unwrap(), project);
    let body = std::str::from_utf8(&bytes).unwrap();
    assert!(
        body.contains("def Skeleton")
            && body.contains("primvars:skel:jointWeights")
            && body.contains("quatf[] rotations.timeSamples")
    );
    let Some(python) = std::env::var_os("KIMO_OPENUSD_PYTHON") else {
        return;
    };
    let scene: Scene = serde_json::from_value(a["scene"].clone()).unwrap();
    let times = [0.125, 0.31, 0.75, 1.05, 1.375, 1.62, 1.875];
    let mut refs = vec![];
    for time in times {
        let sampled = animate::sample(&scene, &Animation::default(), time).unwrap();
        let compiled = scene::compile(&sampled, &mut scene::Cache::new()).unwrap();
        let mut draws = vec![];
        for d in &compiled.draws {
            let world = node_ingest::transform(&d.stream, d.world).unwrap();
            draws.push(
                json!({"local":d.stream.vertices.iter().map(|v|v.position).collect::<Vec<_>>(),
                "normals":d.stream.vertices.iter().map(|v|v.normal).collect::<Vec<_>>(),
                "world":world.vertices.iter().map(|v|v.position).collect::<Vec<_>>()}),
            );
        }
        refs.push(json!({"code":1001.+(time-0.125)*24000./1001.,"draws":draws}));
    }
    let oracle = d.0.join("oracle.json");
    std::fs::write(&oracle, serde_json::to_vec(&refs).unwrap()).unwrap();
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/support/scene_skel_verify.py");
    assert!(std::process::Command::new(python)
        .arg(script)
        .arg(&path)
        .arg(&oracle)
        .status()
        .unwrap()
        .success());
}
#[test]
fn skeletal_export_refuses_unsupported_or_invalid_before_publication() {
    let d = Scratch::new();
    let path = d.0.join("no.usda");
    let mut ss = Session::new();
    for (pointer, v, needle) in [
        (
            "/scene/sources/0/skin/joints/0/keys/1/local/scale",
            json!([2, 1, 1]),
            "unit local",
        ),
        (
            "/scene/sources/0/skin/weights/0/0/weight",
            json!(0.1),
            "sum to one",
        ),
        ("/animation/end_time", json!(0.01), "time interval"),
        (
            "/animation/time_codes_per_second",
            json!(0),
            "time interval",
        ),
        (
            "/scene/materials/0/normal",
            json!({"image":0,"linear":true,"wrap_s":"repeat","wrap_t":"repeat"}),
            "texture",
        ),
        ("/ids/parents/A", json!("B"), "cycle"),
        (
            "/scene/sources/0/skin/joints/0/id",
            json!("x".repeat(65)),
            "identifiers max 64",
        ),
        (
            "/scene/sources/0/skin/joints/0/parent",
            json!("x".repeat(65)),
            "identifiers max 64",
        ),
        (
            "/scene/sources/0/skin/weights/0/0/joint",
            json!("x".repeat(65)),
            "identifiers max 64",
        ),
    ] {
        let mut a = fixture(&path);
        if let Some(x) = a.pointer_mut(pointer) {
            *x = v;
        } else {
            let (p, k) = pointer.rsplit_once('/').unwrap();
            a.pointer_mut(p).unwrap()[k] = v;
        }
        let e = run(&mut ss, &a).unwrap_err();
        assert!(e.contains(needle), "{pointer}: {e}");
        assert!(!path.exists());
    }
    let mut a = fixture(&path);
    a.as_object_mut().unwrap().remove("animation");
    assert!(dispatch(&mut ss, "export_scene3d_usda", &a)
        .unwrap_err()
        .contains("unsupported geometry"));
    assert_eq!(std::fs::read_dir(&d.0).unwrap().count(), 0);
}

// This pair has positive native f64 dot ~1.1e-10, but the authored quatf dot
// is negative (~-1.55e-8). A two-key USD curve follows the opposite half-turn.
const NEAR_PI_A: [f64; 4] = [
    -0.14105854125978654,
    -0.8494834031095981,
    -0.508317646237661,
    0.00967503500774695,
];
const NEAR_PI_B: [f64; 4] = [
    -0.8313186380637572,
    -0.17332669220153998,
    0.5218843128152744,
    0.08064703228031099,
];
fn half_turn(path: &Path, start: f64, end: f64) -> Value {
    let mut a = fixture(path);
    let sc = &mut a["scene"];
    sc["sources"].as_array_mut().unwrap().truncate(1);
    sc["nodes"].as_array_mut().unwrap().truncate(1);
    sc["materials"].as_array_mut().unwrap().truncate(1);
    let skin = &mut sc["sources"][0]["skin"];
    skin["method"] = json!("linear_blend");
    let j = skin["joints"].as_array_mut().unwrap();
    j.remove(0);
    j[0]["keys"] = json!([{"time":start,"local":pose([0.;3],NEAR_PI_A)},
                           {"time":end,"local":pose([0.;3],NEAR_PI_B)}]);
    for row in skin["weights"].as_array_mut().unwrap() {
        *row = json!([{"joint":"shoulder","weight":1.}]);
    }
    a["ids"] = json!({"sources":["Arm"],"nodes":["A"],"materials":["Warm"],"lights":["Key"]});
    a["animation"] =
        json!({"start_time":start,"end_time":end,"time_codes_per_second":1.,"start_time_code":0.});
    a
}
#[test]
fn near_half_turn_preserves_native_interpolation_hemisphere() {
    let d = Scratch::new();
    let path = d.0.join("arc.usda");
    let a = half_turn(&path, 0., 2.);
    let mut ss = Session::new();
    run(&mut ss, &a).unwrap();
    let body = std::fs::read_to_string(&path).unwrap();
    assert_eq!(
        body.matches("1e0:").count(),
        2,
        "guard midpoint in both sampled tracks"
    );
    let no = d.0.join("collapsed.usda");
    let e = run(&mut ss, &half_turn(&no, 1., 1. + f64::EPSILON)).unwrap_err();
    assert!(e.contains("unrepresentable time"), "{e}");
    assert!(!no.exists());
    let Some(python) = std::env::var_os("KIMO_OPENUSD_PYTHON") else {
        return;
    };
    let scene: Scene = serde_json::from_value(a["scene"].clone()).unwrap();
    let mut refs = vec![];
    for time in [0., 0.25, 0.5, 0.75, 1., 1.25, 1.5, 1.75, 2.] {
        let sampled = animate::sample(&scene, &Animation::default(), time).unwrap();
        let compiled = scene::compile(&sampled, &mut scene::Cache::new()).unwrap();
        refs.push(json!({"code":time,"points":compiled.draws[0].stream.vertices.iter().map(|v|v.position).collect::<Vec<_>>()}));
    }
    let oracle = d.0.join("arc-oracle.json");
    std::fs::write(&oracle, serde_json::to_vec(&refs).unwrap()).unwrap();
    let script =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/support/scene_skel_arc_verify.py");
    assert!(std::process::Command::new(python)
        .arg(script)
        .arg(path)
        .arg(oracle)
        .status()
        .unwrap()
        .success());
}

#[test]
fn live_sparse_blendshapes_compose_with_joint_motion_render_and_sdk() {
    let d = Scratch::new();
    let path = d.0.join("morph.usda");
    let mut a = fixture(&path);
    let targets = json!([
      {"id":"ZLift","weight":0.,"keys":[{"time":0.,"weight":0.},{"time":0.4,"weight":1.},{"time":1.8,"weight":0.7}],"deltas":(272..289).map(|i|json!({"vertex":i,"position":[0.2,0.,0.9],"normal":[0.06,0.,0.],"tangent":[0.,0.08,0.]})).collect::<Vec<_>>()},
      {"id":"ABulge","weight":0.2,"keys":[{"time":0.1,"weight":0.1},{"time":1.2,"weight":0.8}],"deltas":(264..289).map(|i|json!({"vertex":i,"position":[0.,0.12,0.],"normal":[0.0,0.05,0.0],"tangent":[0.0,0.0,0.03]})).collect::<Vec<_>>()}
    ]);
    for source in a["scene"]["sources"].as_array_mut().unwrap() {
        source["skin"]["morphs"] = targets.clone();
    }
    let sc: Scene = serde_json::from_value(a["scene"].clone()).unwrap();
    let sampled = animate::sample(&sc, &Animation::default(), 1.05).unwrap();
    let posed = scene::compile(&sampled, &mut scene::Cache::new()).unwrap();
    let mut nomorph = sampled.clone();
    for s in &mut nomorph.sources {
        if let scene::Source::Skin { skin } = s {
            skin.morphs.clear();
        }
    }
    let original = scene::compile(&nomorph, &mut scene::Cache::new()).unwrap();
    let x = scene::render_cpu(&posed, 320, 180).unwrap();
    let y = scene::render_cpu(&original, 320, 180).unwrap();
    assert!(x.covered > 0 && y.covered > 0 && x.frame.d != y.frame.d);
    let mut ss = Session::new();
    let old = serde_json::to_vec(&ss.project).unwrap();
    run(&mut ss, &a).unwrap();
    assert_eq!(serde_json::to_vec(&ss.project).unwrap(), old);
    let bytes = std::fs::read_to_string(&path).unwrap();
    assert!(
        bytes.contains("def BlendShape")
            && bytes.contains("blendShapeWeights.timeSamples")
            && bytes.contains("skel:blendShapeTargets")
    );
    let no = d.0.join("invalid.usda");
    let mut invalid = a.clone();
    invalid["path"] = json!(no);
    invalid["scene"]["sources"][0]["skin"]["morphs"][0]["deltas"][0]["vertex"] = json!(99999);
    assert!(run(&mut ss, &invalid)
        .unwrap_err()
        .contains("vertex indices"));
    assert!(!no.exists());
    let Some(python) = std::env::var_os("KIMO_OPENUSD_PYTHON") else {
        return;
    };
    let mut refs = vec![];
    for time in [0.125, 0.31, 0.4, 0.75, 1.05, 1.2, 1.375, 1.62, 1.8, 1.875] {
        let sampled = animate::sample(&sc, &Animation::default(), time).unwrap();
        let compiled = scene::compile(&sampled, &mut scene::Cache::new()).unwrap();
        let mut draws = vec![];
        for d in &compiled.draws {
            draws.push(json!({"local":d.stream.vertices.iter().map(|v|v.position).collect::<Vec<_>>(),"normal":d.stream.vertices.iter().map(|v|v.normal).collect::<Vec<_>>() }));
        }
        refs.push(json!({"code":1001.+(time-0.125)*24000./1001.,"draws":draws}));
    }
    let oracle = d.0.join("morph-oracle.json");
    std::fs::write(&oracle, serde_json::to_vec(&refs).unwrap()).unwrap();
    let script =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/support/scene_skel_morph_verify.py");
    assert!(std::process::Command::new(python)
        .arg(script)
        .arg(path)
        .arg(oracle)
        .status()
        .unwrap()
        .success());
}

#[test]
fn affine_and_morph_point_cache_has_exact_samples_shared_topology_and_sdk_readback() {
    let d = Scratch::new();
    let path = d.0.join("cache.usda");
    let mut a = fixture(&path);
    // Non-unit animated joint-local scale is valid native LBS but explicitly
    // refused by the editable live UsdSkel rigid profile.
    a["scene"]["sources"][1]["skin"]["joints"][0]["keys"][1]["local"]["scale"] =
        json!([1.2, 0.75, 1.1]);
    let morph = json!([{"id":"Lift","weight":0.,"keys":[{"time":0.,"weight":0.},{"time":0.6,"weight":1.},{"time":2.,"weight":0.4}],"deltas":(272..289).map(|i|json!({"vertex":i,"position":[0.15,0.,0.8],"normal":[0.08,0.,0.],"tangent":[0.,0.07,0.]})).collect::<Vec<_>>() }]);
    for src in a["scene"]["sources"].as_array_mut().unwrap() {
        src["skin"]["morphs"] = morph.clone();
    }
    let mut ss = Session::new();
    let before = serde_json::to_vec(&ss.project).unwrap();
    let e = run(&mut ss, &a).unwrap_err();
    assert!(e.contains("unit local"), "{e}");
    assert!(!path.exists());
    a.as_object_mut().unwrap().remove("animation");
    let times = [0.125, 0.31, 0.6, 0.75, 1.05, 1.375, 1.62, 1.875];
    a["point_cache"] =
        json!({"times":times,"time_codes_per_second":24000./1001.,"start_time_code":1001.});
    a["scene"]["sources"].as_array_mut().unwrap().push(
        json!({"kind":"primitive","primitive":{"kind":"cube","size":[1.,1.,1.],"subdivisions":1}}),
    );
    a["scene"]["nodes"].as_array_mut().unwrap().push(json!({"source":2,"material":1,"world":[[1.,0.,0.,-3.],[0.,1.,0.,1.],[0.,0.,1.,3.],[0.,0.,0.,1.]]}));
    a["ids"]["sources"]
        .as_array_mut()
        .unwrap()
        .push(json!("StaticCube"));
    a["ids"]["nodes"].as_array_mut().unwrap().push(json!("D"));
    let r = dispatch(&mut ss, "export_scene3d_point_cache_usda", &a).unwrap();
    assert_eq!(r["cache_sources"], 2);
    assert_eq!(r["vertex_samples"], 578 * times.len());
    assert_eq!(r["unique_vertices"], 602);
    let bytes = std::fs::read(&path).unwrap();
    let text = std::str::from_utf8(&bytes).unwrap();
    assert!(
        text.contains("points.timeSamples")
            && text.contains("normals.timeSamples")
            && text.contains("extent.timeSamples")
            && text.contains("primvars:kimo:tangent.timeSamples")
            && !text.contains("def Skeleton")
    );
    assert!(dispatch(&mut ss, "export_scene3d_point_cache_usda", &a).is_err());
    assert_eq!(std::fs::read(&path).unwrap(), bytes);
    assert_eq!(serde_json::to_vec(&ss.project).unwrap(), before);
    let no = d.0.join("bad-cache.usda");
    // 4,624 vertex samples fit this limit, but repeated triangle/weight/key
    // and morph validation work is larger. Reject before opening a cache.
    let mut overwork = a.clone();
    overwork["path"] = json!(no);
    let old_limit = ss.resource_limits.max_samples;
    ss.resource_limits.max_samples = 5_000;
    let budget_error = dispatch(&mut ss, "export_scene3d_point_cache_usda", &overwork).unwrap_err();
    ss.resource_limits.max_samples = old_limit;
    assert!(budget_error.contains("workload"), "{budget_error}");
    assert!(!no.exists());
    for timing in [
        json!({"times":[0.2,0.2],"time_codes_per_second":24.,"start_time_code":0.}),
        json!({"times":[1.,1.+f64::EPSILON],"time_codes_per_second":0.001,"start_time_code":1001.}),
        json!({"times":Vec::<f64>::new(),"time_codes_per_second":24.,"start_time_code":0.}),
        json!({"times":(0..129).map(f64::from).collect::<Vec<_>>(),"time_codes_per_second":24.,"start_time_code":0.}),
    ] {
        let mut bad = a.clone();
        bad["path"] = json!(no);
        bad["point_cache"] = timing;
        assert!(dispatch(&mut ss, "export_scene3d_point_cache_usda", &bad).is_err());
        assert!(!no.exists());
    }
    // Late native morph collapse must not publish a partial first-frame cache.
    let mut bad = a.clone();
    bad["path"] = json!(no);
    let skin = &mut bad["scene"]["sources"][0]["skin"];
    let tri = skin["stream"]["indices"][0].as_array().unwrap();
    let (i, j) = (
        tri[0].as_u64().unwrap() as usize,
        tri[1].as_u64().unwrap() as usize,
    );
    let pa: [f32; 3] =
        serde_json::from_value(skin["stream"]["vertices"][i]["position"].clone()).unwrap();
    let pb: [f32; 3] =
        serde_json::from_value(skin["stream"]["vertices"][j]["position"].clone()).unwrap();
    let delta = std::array::from_fn::<_, 3, _>(|k| f64::from(pa[k]) - f64::from(pb[k]));
    skin["morphs"] = json!([{"id":"Collapse","weight":0.,"keys":[{"time":0.125,"weight":0.},{"time":1.875,"weight":1.}],"deltas":[{"vertex":j,"position":delta,"normal":[0.,0.,0.],"tangent":[0.,0.,0.]}]}]);
    let error = dispatch(&mut ss, "export_scene3d_point_cache_usda", &bad).unwrap_err();
    assert!(error.contains("zero-area"), "{error}");
    assert!(!no.exists());
    let Some(python) = std::env::var_os("KIMO_OPENUSD_PYTHON") else {
        return;
    };
    let scene: Scene = serde_json::from_value(a["scene"].clone()).unwrap();
    let mut refs = vec![];
    for time in times {
        let sampled = animate::sample(&scene, &Animation::default(), time).unwrap();
        let compiled = scene::compile(&sampled, &mut scene::Cache::new()).unwrap();
        let mut draws = vec![];
        for d in &compiled.draws {
            let world = node_ingest::transform(&d.stream, d.world).unwrap();
            draws.push(json!({"local":d.stream.vertices.iter().map(|v|v.position).collect::<Vec<_>>(),"normal":d.stream.vertices.iter().map(|v|v.normal).collect::<Vec<_>>(),"tangent":d.stream.vertices.iter().map(|v|v.tangent).collect::<Vec<_>>(),"uv":d.stream.vertices.iter().map(|v|v.uv).collect::<Vec<_>>(),"indices":d.stream.indices,"world":world.vertices.iter().map(|v|v.position).collect::<Vec<_>>() }));
        }
        refs.push(json!({"code":1001.+(time-0.125)*(24000./1001.),"draws":draws}));
    }
    let oracle = d.0.join("cache-oracle.json");
    std::fs::write(&oracle, serde_json::to_vec(&refs).unwrap()).unwrap();
    let script =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/support/scene_point_cache_verify.py");
    assert!(std::process::Command::new(&python)
        .arg(script)
        .arg(&path)
        .arg(&oracle)
        .status()
        .unwrap()
        .success());
    let importer = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tools/scene_usd_to_kimo.py");
    let refusal = std::process::Command::new(python)
        .arg(importer)
        .arg(path)
        .args(["--meters-per-scene-unit", "0.025", "--target-path"])
        .arg(&no)
        .output()
        .unwrap();
    let why = String::from_utf8_lossy(&refusal.stderr);
    assert!(!refusal.status.success() && refusal.stdout.is_empty() && !no.exists());
    assert!(
        why.contains("unsupported stage metadata or time samples")
            || why.contains("time samples unsupported"),
        "{why}"
    );
}

#[test]
fn shot_cache_samples_actual_node_camera_light_tracks_and_compensates_static_child() {
    let d = Scratch::new();
    let path = d.0.join("shot-context.usda");
    let mut a = fixture(&path);
    a.as_object_mut().unwrap().remove("animation");
    let times = [0.125, 0.5, 0.875, 1.25, 1.875];
    a["point_cache"] =
        json!({"times":times,"time_codes_per_second":24000./1001.,"start_time_code":1001.});
    a["scene"]["sources"][1]["skin"]["joints"][0]["keys"][1]["local"]["scale"] =
        json!([1.15, 0.85, 1.1]);
    a["scene"]["sources"][0]["skin"]["morphs"] = json!([{"id":"TipLift","weight":0.,"keys":[{"time":0.,"weight":0.},{"time":0.75,"weight":1.}],"deltas":(272..289).map(|i|json!({"vertex":i,"position":[0.,0.,0.6],"normal":[0.04,0.,0.],"tangent":[0.,0.05,0.]})).collect::<Vec<_>>() }]);
    a["scene_animation"] = json!({
      "nodes":[
        {"node":0,"translation":{"times":[0.,2.],"values":[[0.1,0.1,2.8],[1.5,-0.4,3.7]]},"rotation":{"times":[0.,1.2,2.],"values":[qz(-20.),qz(35.),qz(10.)]},"scale":{"times":[0.,2.],"values":[[1.2,0.9,1.1],[0.8,1.25,1.0]]}},
        {"node":2,"translation":{"times":[0.,2.],"values":[[4.,2.,3.],[3.2,1.2,2.]]},"rotation":{"times":[0.,2.],"values":[qx(5.),qx(-20.)]},"scale":{"times":[0.,2.],"values":[[-1.,1.,1.],[-1.2,0.85,1.1]]}}
      ],
      "camera":{"eye":{"times":[0.,2.],"values":[[2.0,0.,-7.0],[2.4,-0.6,-7.5]]},"pan":{"times":[0.,2.],"values":[-5.,7.]},"tilt":{"times":[0.,2.],"values":[-2.,4.]},"roll":{"times":[0.,2.],"values":[0.,15.]}},
      "lights":[{"light":0,"travel_direction":{"times":[0.,2.],"values":[[0.3,0.25,1.],[-0.4,0.7,0.3]]},"radiance":{"times":[0.,0.875,2.],"values":[[3.,2.,1.],[0.,0.,0.],[0.8,2.5,4.]]}}]
    });
    let scene: Scene = serde_json::from_value(a["scene"].clone()).unwrap();
    let anim: Animation = serde_json::from_value(a["scene_animation"].clone()).unwrap();
    let first = animate::sample(&scene, &anim, times[0]).unwrap();
    let last = animate::sample(&scene, &anim, times[4]).unwrap();
    assert_eq!(
        first.nodes[1].world, last.nodes[1].world,
        "native static child stays fixed despite stage parent motion"
    );
    let first_image = scene::render_cpu(
        &scene::compile(&first, &mut scene::Cache::new()).unwrap(),
        320,
        180,
    )
    .unwrap();
    let last_image = scene::render_cpu(
        &scene::compile(&last, &mut scene::Cache::new()).unwrap(),
        320,
        180,
    )
    .unwrap();
    assert!(
        first_image.covered > 0
            && last_image.covered > 0
            && first_image.frame.d != last_image.frame.d
    );
    let mut ss = Session::new();
    let before = serde_json::to_vec(&ss.project).unwrap();
    let r = dispatch(&mut ss, "export_scene3d_point_cache_usda", &a).unwrap();
    assert_eq!(r["sampled_scene_context"], true);
    assert_eq!(r["cache_sources"], 2);
    let body = std::fs::read_to_string(&path).unwrap();
    assert!(
        body.contains("xformOp:transform.timeSamples")
            && body.contains("inputs:intensity.timeSamples")
            && body.contains("inputs:color.timeSamples")
    );
    assert_eq!(serde_json::to_vec(&ss.project).unwrap(), before);
    // Source-local animation sampled at a bad intermediate pose must fail closed.
    let no = d.0.join("bad-shot.usda");
    let mut invalid = a.clone();
    invalid["path"] = json!(no);
    invalid["scene_animation"]["nodes"][0]["scale"] =
        json!({"times":[0.,0.875,2.],"values":[[1.,1.,1.],[0.,1.,1.],[1.,1.,1.]]});
    assert!(
        dispatch(&mut ss, "export_scene3d_point_cache_usda", &invalid)
            .unwrap_err()
            .contains("singular")
    );
    assert!(!no.exists());
    let mut invalid = a.clone();
    invalid["path"] = json!(no);
    invalid["scene_animation"]["lights"][0]["travel_direction"] =
        json!({"times":[0.,0.875,2.],"values":[[0.,0.,1.],[0.,0.,0.],[1.,0.,0.]]});
    assert!(
        dispatch(&mut ss, "export_scene3d_point_cache_usda", &invalid)
            .unwrap_err()
            .contains("shot light")
    );
    assert!(!no.exists());
    let mut invalid = a.clone();
    invalid["path"] = json!(no);
    invalid["animation"] =
        json!({"start_time":0.,"end_time":2.,"start_time_code":0.,"time_codes_per_second":24.});
    assert!(dispatch(&mut ss, "export_scene3d_skel_usda", &invalid)
        .unwrap_err()
        .contains("scene_animation"));
    assert!(!no.exists());
    // Valid timed placement/camera/light shot with ordinary static mesh only.
    let static_path = d.0.join("static-geometry-shot.usda");
    let mut pure = a.clone();
    pure["path"] = json!(static_path);
    for src in pure["scene"]["sources"].as_array_mut().unwrap() {
        let stream = src["skin"]["stream"].clone();
        *src = json!({"kind":"stream","stream":stream});
    }
    let r = dispatch(&mut ss, "export_scene3d_point_cache_usda", &pure).unwrap();
    assert_eq!(r["cache_sources"], 0);
    assert_eq!(r["vertex_samples"], 0);
    let body = std::fs::read_to_string(&static_path).unwrap();
    assert!(body.contains("xformOp:transform.timeSamples") && !body.contains("points.timeSamples"));
    assert!(dispatch(&mut ss, "export_scene3d_usda", &pure)
        .unwrap_err()
        .contains("scene_animation"));
    let Some(python) = std::env::var_os("KIMO_OPENUSD_PYTHON") else {
        return;
    };
    let mut refs = vec![];
    for time in times {
        let sampled = animate::sample(&scene, &anim, time).unwrap();
        let compiled = scene::compile(&sampled, &mut scene::Cache::new()).unwrap();
        let mut draws = vec![];
        for d in &compiled.draws {
            let world = node_ingest::transform(&d.stream, d.world).unwrap();
            draws.push(json!({"matrix":d.world,"points":d.stream.vertices.iter().map(|v|v.position).collect::<Vec<_>>(),"world":world.vertices.iter().map(|v|v.position).collect::<Vec<_>>(),"pixels":world.vertices.iter().map(|v|sampled.camera.project(v.position.map(f64::from),320,180).unwrap()).collect::<Vec<_>>() }));
        }
        refs.push(json!({"code":1001.+(time-0.125)*(24000./1001.),"draws":draws,"camera":sampled.camera,"lights":sampled.lights}));
    }
    let oracle = d.0.join("shot-oracle.json");
    std::fs::write(&oracle, serde_json::to_vec(&refs).unwrap()).unwrap();
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/support/scene_shot_verify.py");
    assert!(std::process::Command::new(python)
        .arg(script)
        .arg(path)
        .arg(oracle)
        .status()
        .unwrap()
        .success());
}
