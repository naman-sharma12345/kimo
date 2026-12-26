//! Real descriptor compiler, animation sampler, renderer and static USD boundary.
use kimo_core::{
    commands::{dispatch, Session},
    threed::{
        node_ingest,
        scene::{self, Scene, Source},
    },
};
use serde_json::{json, Value};
use std::{
    path::PathBuf,
    sync::atomic::{AtomicU64, Ordering},
};

fn fixture() -> Value {
    serde_json::from_str(include_str!("../../../examples/skin_rig/arm.json")).unwrap()
}
struct Scratch(PathBuf);
impl Scratch {
    fn new() -> Self {
        static N: AtomicU64 = AtomicU64::new(0);
        let p = std::env::temp_dir().join(format!(
            "kimo-skin-{}-{}",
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
fn call(s: &mut Session, name: &str, a: Value) -> Result<Value, String> {
    dispatch(s, name, &a)
}
fn compile(s: &Value) -> scene::Compiled {
    let sc: Scene = serde_json::from_value(s.clone()).unwrap();
    scene::compile(&sc, &mut scene::Cache::new()).unwrap()
}
#[test]
fn keyed_shared_skin_renders_and_bakes_without_losing_scene_worlds() {
    let d = Scratch::new();
    let a = fixture();
    let mut ss = Session::new();
    let before = serde_json::to_vec(&ss.project).unwrap();
    let undo = ss.undo.len();
    let rest = compile(&a);
    let sampled = call(
        &mut ss,
        "sample_scene3d_animation",
        json!({"scene":a,"animation":{},"time":1.0}),
    )
    .unwrap()["scene"]
        .clone();
    let posed = compile(&sampled);
    assert_eq!(rest.stats.draws, 2);
    assert_eq!(posed.stats.sources_resolved, 1);
    let p = |i: usize| posed.draws[0].stream.vertices[i].position;
    // End ring, angle zero (+Y), has full elbow weight and rotates by
    // 40deg around pivot x=2, not the model origin.
    let i = 16 * 17;
    let angle = 40_f64.to_radians();
    let expect = [
        2. + 2. * angle.cos() - 0.32 * angle.sin(),
        2. * angle.sin() + 0.32 * angle.cos(),
        0.,
    ];
    for j in 0..3 {
        assert!((f64::from(p(i)[j]) - expect[j]).abs() < 1e-6);
    }
    // Identical source pose is reused, node placement still independent.
    assert_eq!(
        serde_json::to_vec(&posed.draws[0].stream).unwrap(),
        serde_json::to_vec(&posed.draws[1].stream).unwrap()
    );
    let w0 = node_ingest::transform(&posed.draws[0].stream, posed.draws[0].world).unwrap();
    let w1 = node_ingest::transform(&posed.draws[1].stream, posed.draws[1].world).unwrap();
    assert!((w1.vertices[i].position[1] - w0.vertices[i].position[1] + 1.75).abs() < 1e-6);
    let orig = scene::render_cpu(&rest, 320, 180).unwrap();
    let deformed = scene::render_cpu(&posed, 320, 180).unwrap();
    assert!(orig.covered > 100 && deformed.covered > 100);
    assert_ne!(orig.frame.d, deformed.frame.d);
    let baked = call(&mut ss, "bake_scene3d_skins", json!({"scene":a,"time":1.0})).unwrap();
    assert_eq!(baked["baked_skin_sources"], 1);
    assert_eq!(baked["deformed_vertices"], 289);
    assert_eq!(baked["scene"]["sources"][0]["kind"], "stream");
    let original_nodes: Vec<scene::Node> = serde_json::from_value(a["nodes"].clone()).unwrap();
    assert_eq!(
        baked["scene"]["nodes"],
        serde_json::to_value(original_nodes).unwrap()
    );
    let output = scene::render_cpu(&compile(&baked["scene"]), 320, 180).unwrap();
    assert_eq!(
        deformed.frame.d, output.frame.d,
        "native skin and explicit bake must render identically"
    );
    call(
        &mut ss,
        "render_scene3d_cpu",
        json!({"scene":sampled,"width":320,"height":180,"path":d.0.join("pose.png")}),
    )
    .unwrap();
    assert!(std::fs::metadata(d.0.join("pose.png")).unwrap().len() > 1000);
    call(&mut ss,"render_scene3d_sequence",json!({"scene":a,"animation":{},"times":[0,1,2],"backend":"cpu","width":160,"height":90,"dir":d.0.join("sequence")})).unwrap();
    let seq = d.0.join("sequence");
    assert_ne!(
        std::fs::read(seq.join("frame_000.png")).unwrap(),
        std::fs::read(seq.join("frame_001.png")).unwrap()
    );
    assert_ne!(
        std::fs::read(seq.join("frame_001.png")).unwrap(),
        std::fs::read(seq.join("frame_002.png")).unwrap()
    );
    // Static USD is an explicit boundary, never a fake live skeleton.
    let mut h = json!({"scene":a,"path":d.0.join("arm.usda"),"meters_per_scene_unit":0.01,"meters_per_unit":0.01,
       "width":320,"height":180,"far":100,"ids":{"sources":["Arm"],"nodes":["A","B"],"materials":["Surface"],"lights":["Key"]}});
    assert!(call(&mut ss, "export_scene3d_usda", h.clone()).is_err());
    assert!(!d.0.join("arm.usda").exists());
    h["scene"] = baked["scene"].clone();
    call(&mut ss, "export_scene3d_usda", h).unwrap();
    assert!(d.0.join("arm.usda").is_file());
    if let Some(python) = std::env::var_os("KIMO_OPENUSD_PYTHON") {
        let verify = r#"import sys
from pxr import Usd, UsdGeom, Gf
s=Usd.Stage.Open(sys.argv[1])
cache=UsdGeom.XformCache()
a,b=[s.GetPrimAtPath('/World/Objects/n_'+n+'/Asset/Mesh') for n in ('A','B')]
assert a.IsInstanceProxy() and b.IsInstanceProxy()
assert a.GetPrimInPrototype()==b.GetPrimInPrototype()
p=Gf.Vec3d(UsdGeom.Mesh(a).GetPointsAttr().Get()[272])
expected=Gf.Vec3d(float(sys.argv[2]),-float(sys.argv[3]),-float(sys.argv[4]))
assert (p-expected).GetLength()<1e-6
w=cache.GetLocalToWorldTransform(b).Transform(p)
assert (w-p-Gf.Vec3d(0,1.75,-0.2)).GetLength()<1e-6
print('OpenUSD verifies baked articulated mesh and shared instances',Usd.GetVersion())
"#;
        assert!(std::process::Command::new(python)
            .arg("-c")
            .arg(verify)
            .arg(d.0.join("arm.usda"))
            .args(expect.map(|x| x.to_string()))
            .status()
            .unwrap()
            .success());
    }

    assert_eq!(before, serde_json::to_vec(&ss.project).unwrap());
    assert_eq!(undo, ss.undo.len());
    eprintln!(
        "arm coverage rest={}, posed={}; native posed and baked float frames identical",
        orig.covered, deformed.covered
    );
}
#[test]
fn invalid_rig_source_fails_before_render_and_original_descriptor_unchanged() {
    let d = Scratch::new();
    let mut a = fixture();
    let mut ss = Session::new();
    a["sources"][0]["skin"]["joints"][0]["parent"] = json!("elbow");
    let p = d.0.join("bad.png");
    assert!(call(
        &mut ss,
        "render_scene3d_cpu",
        json!({"scene":a,"width":160,"height":90,"path":p})
    )
    .unwrap_err()
    .contains("cycle"));
    assert!(!p.exists());
    let bad: Scene = serde_json::from_value(a.clone()).unwrap();
    assert!(matches!(&bad.sources[0], Source::Skin { .. }));
    let mut a = fixture();
    a["sources"][0]["skin"]["joints"][1]["keys"][1]["local"]["scale"] = json!([2., 1., 1.]);
    assert!(call(
        &mut ss,
        "sample_scene3d_animation",
        json!({"scene":a,"animation":{},"time":2})
    )
    .unwrap_err()
    .contains("requires rigid"));
}

#[test]
fn morph_weights_sample_and_bake_through_real_descriptor_commands() {
    let d = Scratch::new();
    let mut a = fixture();
    a["sources"][0]["skin"]["morphs"] = json!([{"id":"Lift","weight":0.,"keys":[{"time":0.,"weight":0.},{"time":2.,"weight":1.}],"deltas":(272..289).map(|i|json!({"vertex":i,"position":[0.,0.,1.],"normal":[0.1,0.,0.],"tangent":[0.,0.1,0.]})).collect::<Vec<_>>()}]);
    let mut ss = Session::new();
    let before = serde_json::to_vec(&ss.project).unwrap();
    let sampled = call(
        &mut ss,
        "sample_scene3d_animation",
        json!({"scene":a,"animation":{},"time":1.}),
    )
    .unwrap()["scene"]
        .clone();
    assert_eq!(sampled["sources"][0]["skin"]["morphs"][0]["weight"], 0.5);
    assert!(sampled["sources"][0]["skin"]["morphs"][0]
        .get("keys")
        .is_none());
    let posed = compile(&sampled);
    let v = posed.draws[0].stream.vertices[272];
    // Elbow rotates in XY, so the authored +Z half-strength delta survives exactly.
    assert!((v.position[2] - 0.5).abs() < 1e-6);
    let baked = call(&mut ss, "bake_scene3d_skins", json!({"scene":a,"time":1.})).unwrap();
    assert_eq!(baked["scene"]["sources"][0]["kind"], "stream");
    assert_eq!(
        serde_json::to_vec(&posed.draws[0].stream).unwrap(),
        serde_json::to_vec(&compile(&baked["scene"]).draws[0].stream).unwrap()
    );
    let live = scene::render_cpu(&posed, 320, 180).unwrap();
    let frozen = scene::render_cpu(&compile(&baked["scene"]), 320, 180).unwrap();
    assert!(live.covered > 100);
    assert_eq!(live.frame.d, frozen.frame.d);
    let p = d.0.join("morph.png");
    call(
        &mut ss,
        "render_scene3d_cpu",
        json!({"scene":sampled,"width":320,"height":180,"path":p}),
    )
    .unwrap();
    assert!(std::fs::metadata(&p).unwrap().len() > 1000);
    let mut invalid = a.clone();
    invalid["sources"][0]["skin"]["morphs"][0]["weight"] = json!(-0.1);
    let no = d.0.join("invalid.png");
    assert!(call(
        &mut ss,
        "render_scene3d_cpu",
        json!({"scene":invalid,"width":160,"height":90,"path":no})
    )
    .unwrap_err()
    .contains("0..1"));
    assert!(!no.exists());
    assert_eq!(serde_json::to_vec(&ss.project).unwrap(), before);
}

#[test]
fn descriptor_two_bone_ik_solves_shared_rig_renders_and_usd_handoff() {
    let d = Scratch::new();
    let mut a = fixture();
    a["sources"][0]["skin"]["joints"].as_array_mut().unwrap().push(json!({"id":"tip","parent":"elbow","bind_local":{"translation":[2.,0.,0.],"rotation":[1.,0.,0.,0.],"scale":[1.,1.,1.]},"pose_local":null}));
    let ik = json!({"root":"shoulder","middle":"elbow","tip":"tip","target":[2.4,1.2,0.5],"pole":[0.,-4.,0.]});
    let mut ss = Session::new();
    let before = serde_json::to_vec(&ss.project).unwrap();
    let args = json!({"scene":a,"source":0,"ik":ik,"time":1.});
    let mut bad = args.clone();
    bad.as_object_mut().unwrap().remove("time");
    assert!(call(&mut ss, "solve_scene3d_two_bone_ik", bad)
        .unwrap_err()
        .contains("static pose"));
    let mut bad = args.clone();
    bad["ik"]["pole"] = json!([4.8, 2.4, 1.]);
    assert!(call(&mut ss, "solve_scene3d_two_bone_ik", bad)
        .unwrap_err()
        .contains("collinear"));
    let mut bad = args.clone();
    bad["ik"]["tip"] = json!("shoulder");
    assert!(call(&mut ss, "solve_scene3d_two_bone_ik", bad)
        .unwrap_err()
        .contains("distinct"));
    let solved = call(&mut ss, "solve_scene3d_two_bone_ik", args).unwrap();
    let result = &solved["solution"];
    assert!(result["target_error"].as_f64().unwrap() < 1e-8);
    assert_eq!(result["bone_lengths"], json!([2., 2.]));
    let posed = compile(&solved["scene"]);
    let orig = call(
        &mut ss,
        "sample_scene3d_animation",
        json!({"scene":a,"animation":{},"time":1.}),
    )
    .unwrap();
    let original = scene::render_cpu(&compile(&orig["scene"]), 320, 180).unwrap();
    let edited = scene::render_cpu(&posed, 320, 180).unwrap();
    assert!(edited.covered > 100 && edited.frame.d != original.frame.d);
    assert_eq!(
        serde_json::to_vec(&posed.draws[0].stream).unwrap(),
        serde_json::to_vec(&posed.draws[1].stream).unwrap()
    );
    let baked = call(
        &mut ss,
        "bake_scene3d_skins",
        json!({"scene":solved["scene"]}),
    )
    .unwrap();
    assert_eq!(
        edited.frame.d,
        scene::render_cpu(&compile(&baked["scene"]), 320, 180)
            .unwrap()
            .frame
            .d
    );
    let stage = d.0.join("ik.usda");
    call(&mut ss,"export_scene3d_skel_usda",json!({"scene":solved["scene"],"path":stage,"meters_per_scene_unit":0.025,"meters_per_unit":0.01,"width":320,"height":180,"far":100,"ids":{"sources":["Arm"],"nodes":["A","B"],"materials":["Mat"],"lights":["Key"]},"animation":{"start_time":0.,"end_time":0.,"time_codes_per_second":24.,"start_time_code":1001.}})).unwrap();
    if let Some(python) = std::env::var_os("KIMO_OPENUSD_PYTHON") {
        let script = r#"from pxr import Usd,UsdSkel,Gf
import sys,json
s=Usd.Stage.Open(sys.argv[1]); root=UsdSkel.Root(s.GetPrimAtPath('/World/Objects/n_A/Asset')); c=UsdSkel.Cache(); assert c.Populate(root,Usd.PrimDefaultPredicate)
q=c.GetSkelQuery(UsdSkel.Skeleton(root.GetPrim().GetChild('Skeleton'))); assert list(q.GetJointOrder())==['shoulder','shoulder/elbow','shoulder/elbow/tip']
xfs=q.ComputeJointSkelTransforms(1001.); data=json.loads(sys.argv[2]); err=0.
for x,name in zip(xfs,['root_position','middle_position','tip_position']):
 p=data[name]; v=Gf.Vec3d(p[0],-p[1],-p[2])*2.5; err=max(err,(x.ExtractTranslation()-v).GetLength())
assert err<3e-6,err
print('OpenUSD actual solved native IK joint origin error',err)
"#;
        assert!(std::process::Command::new(python)
            .arg("-c")
            .arg(script)
            .arg(stage)
            .arg(result.to_string())
            .status()
            .unwrap()
            .success());
    }
    assert_eq!(serde_json::to_vec(&ss.project).unwrap(), before);
}
