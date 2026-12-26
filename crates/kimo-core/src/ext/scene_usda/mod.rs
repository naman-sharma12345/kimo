//! Export a bounded static Kimo scene descriptor. No runtime USD or Python dependency.
use super::kit::*;
use crate::threed::{
    lighting_stage::Light,
    primitives,
    scene::{Scene, Source},
    vertex_stream::Stream,
};
use serde::Deserialize;
use std::{
    collections::{HashMap, HashSet},
    fmt::Write,
    path::Path,
};
#[path = "matrix.rs"]
mod matrix;
use matrix::{basis, convert, local, pose, travel, xform};

/// Name maps are explicit: never silently shift an asset's identity on reorder.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Ids {
    sources: Vec<String>,
    nodes: Vec<String>,
    materials: Vec<String>,
    lights: Vec<String>,
    #[serde(default)]
    parents: HashMap<String, String>,
}
fn names(names: &[String], n: usize, group: &str) -> Result<(), String> {
    if names.len() != n {
        return Err(format!("ids.{group}: expected {n} identifiers"));
    }
    let mut seen = HashSet::new();
    for id in names {
        let mut b = id.bytes();
        let start = b
            .next()
            .is_some_and(|c| c.is_ascii_alphabetic() || c == b'_');
        if !start
            || id.len() > 64
            || !b.all(|c| c.is_ascii_alphanumeric() || c == b'_')
            || !seen.insert(id)
        {
            return Err(format!(
                "ids.{group}: expected unique, nonempty ASCII USD identifiers <=64 bytes"
            ));
        }
    }
    Ok(())
}
fn parents(ids: &Ids) -> Result<Vec<Option<usize>>, String> {
    let index: HashMap<_, _> = ids.nodes.iter().enumerate().map(|(i, n)| (n, i)).collect();
    let mut links = vec![None; ids.nodes.len()];
    for (child, parent) in &ids.parents {
        let c = index.get(child).ok_or("unknown child id in parents")?;
        let p = index.get(parent).ok_or("unknown parent id in parents")?;
        links[*c] = Some(*p);
    }
    for i in 0..links.len() {
        let mut cur = Some(i);
        let mut seen = HashSet::new();
        while let Some(n) = cur {
            if !seen.insert(n) {
                return Err("cycle in node parents".into());
            }
            if seen.len() > 32 {
                return Err("hierarchy exceeds 32 levels".into());
            }
            cur = links[n];
        }
    }
    Ok(links)
}
fn f32_checked(v: f64) -> Result<f32, String> {
    let f = v as f32;
    if !f.is_finite() || (v != 0. && f == 0.) {
        Err("value outside representable USD float range".into())
    } else {
        Ok(f)
    }
}
fn mesh(out: &mut String, src: &str, st: &Stream, s: f64) -> Result<(), String> {
    // All coordinates are authored in stage units. The positive scalar and proper
    // basis rotation preserve orientation, split normals, seams and tangent w.
    let mut lo = [f32::INFINITY; 3];
    let mut hi = [f32::NEG_INFINITY; 3];
    writeln!(out,"def Mesh \"{src}\" {{\nuniform token subdivisionScheme = \"none\"\nuniform token orientation = \"rightHanded\"").unwrap();
    fn points(p: [f32; 3], s: f64) -> Result<[f32; 3], String> {
        let p = basis(p.map(f64::from)).map(|v| v * s);
        Ok([f32_checked(p[0])?, f32_checked(p[1])?, f32_checked(p[2])?])
    }
    out.push_str("point3f[] points = [");
    for (i, v) in st.vertices.iter().enumerate() {
        if i % 4096 == 0 {
            crate::guard::check();
        }
        let p = points(v.position, s)?;
        for k in 0..3 {
            lo[k] = lo[k].min(p[k]);
            hi[k] = hi[k].max(p[k]);
        }
        write!(out, "({:e},{:e},{:e}),", p[0], p[1], p[2]).unwrap();
    }
    writeln!(
        out,
        "]\nfloat3[] extent = [({:e},{:e},{:e}),({:e},{:e},{:e})]",
        lo[0], lo[1], lo[2], hi[0], hi[1], hi[2]
    )
    .unwrap();
    out.push_str("normal3f[] normals = [");
    for v in &st.vertices {
        let [x, y, z] = v.normal;
        write!(out, "({x:e},{:e},{:e}),", -y, -z).unwrap();
    }
    out.push_str("] (interpolation = \"vertex\")\ntexCoord2f[] primvars:st = [");
    for v in &st.vertices {
        let [u, w] = v.uv;
        write!(out, "({u:e},{w:e}),").unwrap();
    }
    out.push_str("] (interpolation = \"vertex\")\nfloat4[] primvars:kimo:tangent = [");
    for v in &st.vertices {
        let [x, y, z, w] = v.tangent;
        write!(out, "({x:e},{:e},{:e},{w:e}),", -y, -z).unwrap();
    }
    out.push_str("] (interpolation = \"vertex\")\nint[] faceVertexCounts = [");
    for _ in &st.indices {
        out.push_str("3,");
    }
    out.push_str("]\nint[] faceVertexIndices = [");
    for (i, &[a, b, c]) in st.indices.iter().enumerate() {
        if i % 4096 == 0 {
            crate::guard::check();
        }
        let p = |i: u32| points(st.vertices[i as usize].position, s).map(|v| v.map(f64::from));
        let (pa, pb, pc) = (p(a)?, p(b)?, p(c)?);
        let e: [f64; 3] = std::array::from_fn(|j| pb[j] - pa[j]);
        let f: [f64; 3] = std::array::from_fn(|j| pc[j] - pa[j]);
        if (0..3).all(|j| e[(j + 1) % 3] * f[(j + 2) % 3] == e[(j + 2) % 3] * f[(j + 1) % 3]) {
            return Err("USD point precision collapses triangle".into());
        }
        write!(out, "{a},{b},{c},").unwrap();
    }
    out.push_str("]\n}\n");
    Ok(())
}
fn node(
    out: &mut String,
    sc: &Scene,
    ids: &Ids,
    links: &[Option<usize>],
    i: usize,
    s: f64,
) -> Result<(), String> {
    let n = &sc.nodes[i];
    let id = &ids.nodes[i];
    let mat = &ids.materials[n.material];
    let src = &ids.sources[n.source];
    writeln!(
        out,
        "def Xform \"n_{id}\" {{\ncustom string kimo:nodeId = \"{id}\"\ncustom int kimo:drawOrder = {i}"
    )
    .unwrap();
    xform(
        out,
        &convert(&local(&n.world, links[i].map(|p| &sc.nodes[p].world))?, s),
    )?;
    // Bind only the instance, not child nodes, which have independent materials.
    let side = if sc.materials[n.material].double_sided {
        "Two"
    } else {
        "One"
    };
    writeln!(out,"def Xform \"Asset\" (\n instanceable = true\n prepend references = </_Library/{side}/{src}>\n prepend apiSchemas = [\"MaterialBindingAPI\"]\n) {{\n rel material:binding = </World/Looks/{mat}>\n}}").unwrap();
    for (c, p) in links.iter().enumerate() {
        if *p == Some(i) {
            node(out, sc, ids, links, c, s)?;
        }
    }
    out.push_str("}\n");
    Ok(())
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Args {
    path: String,
    scene: Scene,
    ids: Ids,
    meters_per_scene_unit: f64,
    meters_per_unit: f64,
    width: u32,
    height: u32,
    far: f64,
}
fn render(a: &Args) -> Result<(String, usize, usize), String> {
    let (sc, ids) = (&a.scene, &a.ids);
    crate::threed::scene::validate(sc)?;
    names(&ids.sources, sc.sources.len(), "sources")?;
    names(&ids.materials, sc.materials.len(), "materials")?;
    names(&ids.nodes, sc.nodes.len(), "nodes")?;
    names(&ids.lights, sc.lights.len(), "lights")?;
    let links = parents(ids)?;
    let s = a.meters_per_scene_unit / a.meters_per_unit;
    if [a.meters_per_scene_unit, a.meters_per_unit, s]
        .iter()
        .any(|x| !x.is_finite() || *x <= 0.)
        || a.width == 0
        || a.height == 0
        || a.width > i32::MAX as u32
        || a.height > i32::MAX as u32
    {
        return Err("positive finite physical scales and positive int32 raster required".into());
    }
    for (i, m) in sc.materials.iter().enumerate() {
        if m.base.is_some()
            || m.normal.is_some()
            || m.occlusion.is_some()
            || m.metal_rough.is_some()
        {
            return Err(format!(
                "unsupported texture binding: material {}",
                ids.materials[i]
            ));
        }
        m.validate(&[])?;
    }
    if sc.lights.iter().any(|l| matches!(l, Light::Point { .. })) {
        return Err(
            "unsupported point light: Kimo min_distance clamp has no direct USD Lux equivalent"
                .into(),
        );
    }
    let (mut nv, mut nt) = (0usize, 0usize);
    for (i, src) in sc.sources.iter().enumerate() {
        let (v,t)=match src{
        Source::Primitive{primitive}=>primitive.counts()?,Source::Stream{stream}=>(stream.vertices.len(),stream.indices.len()),
        _=>return Err(format!("unsupported geometry source {}: only primitive and stream are losslessly handed off",ids.sources[i]))
    };
        nv += v;
        nt += t;
    }
    // Bound arithmetic on 32-bit hosts before computing the byte estimate.
    if nv > 1_000_000 || nt > 1_000_000 {
        return Err("limit_exceeded: scene geometry exceeds USDA authoring budget".into());
    }
    // Worst-case scientific floats, indices, refs/stage metadata, generation scratch.
    let size = nv
        .checked_mul(320)
        .and_then(|v| {
            v.checked_add(
                nt * 48
                    + sc.nodes.len() * 4096
                    + sc.sources.len() * 2048
                    + sc.materials.len() * 2048
                    + sc.lights.len() * 2048
                    + 8192,
            )
        })
        .ok_or("stage size overflow")?;
    if size > 128 * 1024 * 1024 || (nt as u64) > crate::resource_limits::current().max_samples {
        return Err(
            "limit_exceeded: scene exceeds USDA authoring budget (128 MiB estimate or session sample limit)".into(),
        );
    }
    crate::resource_limits::reserve(size + nv * 160 + nt * 64)
        .map_err(|e| format!("limit_exceeded: {e}"))?;
    let mut out = String::new();
    out.try_reserve_exact(size)
        .map_err(|_| "stage allocation failed")?;
    writeln!(out,"#usda 1.0\n(\n defaultPrim = \"World\"\n upAxis = \"Y\"\n metersPerUnit = {:e}\n renderSettingsPrimPath = \"/World/Render/Settings\"\n)\nclass \"_Library\" {{\n def Scope \"Meshes\" {{",a.meters_per_unit).unwrap();
    for (i, src) in sc.sources.iter().enumerate() {
        crate::guard::check();
        match src {
            Source::Primitive { primitive } => {
                let g = primitives::generate(primitive)?;
                mesh(
                    &mut out,
                    &ids.sources[i],
                    &Stream {
                        vertices: g.vertices,
                        indices: g.indices,
                    },
                    s,
                )?;
            }
            Source::Stream { stream } => mesh(&mut out, &ids.sources[i], stream, s)?,
            _ => unreachable!(),
        }
    }
    out.push_str("}\n");
    for (alias, two) in [("One", false), ("Two", true)] {
        writeln!(out, "def Scope \"{alias}\" {{").unwrap();
        for src in &ids.sources {
            writeln!(out,"def Xform \"{src}\" {{\n def Mesh \"Mesh\" (prepend references = </_Library/Meshes/{src}>) {{\n uniform bool doubleSided = {two}\n }}\n}}").unwrap();
        }
        out.push_str("}\n");
    }
    out.push_str("}\ndef Xform \"World\" {\ndef Scope \"Looks\" {\n");
    for (id, m) in ids.materials.iter().zip(&sc.materials) {
        let c = m.albedo;
        let (side, ao, normal) = (m.double_sided, m.ao_strength, m.normal_scale);
        writeln!(out,"def Material \"{id}\" {{\n custom bool kimo:doubleSided = {side}\n custom double kimo:aoStrength = {ao:e}\n custom double kimo:normalScale = {normal:e}\n token outputs:surface.connect = </World/Looks/{id}/Surface.outputs:surface>\n def Shader \"Surface\" {{\n uniform token info:id = \"UsdPreviewSurface\"\n color3f inputs:diffuseColor = ({:e},{:e},{:e})\n float inputs:roughness = {:e}\n float inputs:metallic = {:e}\n token outputs:surface\n }}\n}}",f32_checked(c[0])?,f32_checked(c[1])?,f32_checked(c[2])?,f32_checked(m.roughness)?,f32_checked(m.metallic)?).unwrap();
    }
    out.push_str("}\ndef Xform \"Objects\" {\n");
    for (i, p) in links.iter().enumerate() {
        if p.is_none() {
            node(&mut out, sc, ids, &links, i, s)?;
        }
    }
    out.push_str("}\ndef Scope \"Lights\" {\n");
    for (id, l) in ids.lights.iter().zip(&sc.lights) {
        let Light::Directional {
            travel_direction,
            radiance,
        } = l
        else {
            unreachable!()
        };
        let peak = radiance.iter().copied().fold(0., f64::max);
        let c = if peak == 0. {
            [0.; 3]
        } else {
            radiance.map(|v| v / peak)
        };
        writeln!(out,"def DistantLight \"{id}\" {{\n float inputs:angle = 0\n bool inputs:normalize = true\n float inputs:intensity = {:e}\n color3f inputs:color = ({:e},{:e},{:e})",f32_checked(peak)?,f32_checked(c[0])?,f32_checked(c[1])?,f32_checked(c[2])?).unwrap();
        xform(&mut out, &travel(*travel_direction)?)?;
        out.push_str("}\n");
    }
    let cam = &sc.camera;
    let near = f32_checked(cam.near * s)?;
    let far = f32_checked(a.far * s)?;
    let gate = f32_checked(cam.sensor_height * 0.01 / a.meters_per_unit)?;
    let focal = f32_checked(cam.focal_length * 0.01 / a.meters_per_unit)?;
    let gate_x = f32_checked(
        cam.sensor_height * 0.01 / a.meters_per_unit * f64::from(a.width) / f64::from(a.height),
    )?;
    if near <= 0. || far <= near || gate <= 0. || gate_x <= 0. || focal <= 0. {
        return Err("unrepresentable lens or invalid near/far interval".into());
    }
    writeln!(out,"}}\ndef Camera \"Camera\" {{\n token projection = \"perspective\"\n float verticalAperture = {gate:e}\n float horizontalAperture = {gate_x:e}\n float focalLength = {focal:e}\n float2 clippingRange = ({near:e},{far:e})").unwrap();
    // Rows of camera-to-world are columns of world-to-camera. Use the same actual
    // Kimo view math, evaluated at unit basis with eye zero to avoid cancellation.
    let mut zero = *cam;
    zero.eye = [0.; 3];
    let cols = [
        zero.view([1., 0., 0.])?,
        zero.view([0., 1., 0.])?,
        zero.view([0., 0., 1.])?,
    ];
    let cols = std::array::from_fn(|i| std::array::from_fn(|j| cols[j][i]));
    xform(&mut out, &convert(&pose(cols, cam.eye), s))?;
    writeln!(out,"}}\ndef Scope \"Render\" {{\n def RenderSettings \"Settings\" {{\n rel camera = </World/Camera>\n int2 resolution = ({},{})\n float pixelAspectRatio = 1\n }}\n}}\n}}",a.width,a.height).unwrap();
    Ok((out, nv, nt))
}
/// Bound the second, typed allocation even for an input that is deliberately
/// invalid. In particular, do not copy an embedded glTF blob we cannot export.
fn preflight(v: &Value) -> Result<(), String> {
    let sc = &v["scene"];
    let ids = &v["ids"];
    for (k, n) in [
        ("sources", 64),
        ("nodes", 256),
        ("materials", 64),
        ("lights", 64),
    ] {
        for field in [&sc[k], &ids[k]] {
            if field.as_array().is_some_and(|a| a.len() > n) {
                return Err(format!("limit_exceeded: {k} max {n}"));
            }
        }
        if ids[k]
            .as_array()
            .is_some_and(|a| a.iter().any(|v| v.as_str().is_some_and(|s| s.len() > 64)))
        {
            return Err(format!("invalid_argument: {k} identifiers max 64 bytes"));
        }
    }
    if let Some(p) = ids["parents"].as_object() {
        if p.len() > 256
            || p.iter()
                .any(|(k, v)| k.len() > 64 || v.as_str().is_some_and(|s| s.len() > 64))
        {
            return Err("limit_exceeded: parent map too large".into());
        }
    }
    let mut verr = 0usize;
    let mut terr = 0usize;
    if let Some(srcs) = sc["sources"].as_array() {
        for source in srcs {
            match source["kind"].as_str(){
            Some("primitive")=>{
                if source["primitive"]["profile"].as_array().is_some_and(|a|a.len()>512){
                    return Err("limit_exceeded: primitive profile max 512 points".into());
                }
            }
            Some("stream")=>{
                let st=&source["stream"];
                let n=st["vertices"].as_array().map_or(0,Vec::len);
                let t=st["indices"].as_array().map_or(0,Vec::len);
                verr=verr.saturating_add(n);terr=terr.saturating_add(t);
            }
            Some(_)=>return Err("invalid_source: unsupported geometry source; only primitive and stream are supported".into()),
            None=>return Err("invalid_source: expected a geometry source kind".into()),
        }
        }
    }
    if verr > 1_000_000
        || terr > 1_000_000
        || verr * 320 + terr * 48 > 128 * 1024 * 1024
        || terr as u64 > crate::resource_limits::current().max_samples
    {
        return Err("limit_exceeded: stream geometry exceeds stage authoring budget".into());
    }
    crate::resource_limits::reserve(verr * 48 + terr * 12)
        .map_err(|e| format!("limit_exceeded: {e}"))
}
fn run(_: &mut Session, v: &Value) -> Result<Value, String> {
    preflight(v)?;
    let a = Args::deserialize(v).map_err(|e| format!("invalid_argument: scene_usda: {e}"))?;
    let (body, nv, nt) = render(&a).map_err(|e| {
        if e.starts_with("limit_exceeded:") {
            e
        } else {
            format!("invalid_source: scene_usda: {e}")
        }
    })?;
    super::camera_usd::publish(Path::new(&a.path), &body)?;
    Ok(
        json!({"path":a.path,"default_prim":"/World","camera_prim":"/World/Camera","settings_prim":"/World/Render/Settings","sources":a.scene.sources.len(),"instances":a.scene.nodes.len(),"unique_vertices":nv,"unique_triangles":nt,"materials":a.scene.materials.len(),"lights":a.scene.lights.len(),"mutated":false}),
    )
}
pub fn commands() -> Vec<Command> {
    let schema = obj(
        vec![
            (
                "scene",
                json!({"type":"object","description":"Static Kimo compile_scene3d_descriptor scene: primitive or indexed stream sources, scalar surfaces, directional lights, camera-v2 (film dimensions in mm)."}),
            ),
            (
                "ids",
                json!({"type":"object","description":"Stable ASCII identifier arrays: sources, nodes, materials, lights (one per corresponding descriptor item). Optional parents maps child node IDs to parent IDs; source world poses retained."}),
            ),
            ("path", s("new .usda path")),
            (
                "meters_per_scene_unit",
                n("physical size of one source coordinate unit"),
            ),
            ("meters_per_unit", n("target USD stage unit in meters")),
            ("width", json!({"type":"integer","minimum":1})),
            ("height", json!({"type":"integer","minimum":1})),
            (
                "far",
                n("explicit far clip in source units, beyond camera.near"),
            ),
        ],
        &[
            "scene",
            "ids",
            "path",
            "meters_per_scene_unit",
            "meters_per_unit",
            "width",
            "height",
            "far",
        ],
    );
    vec![Command{name:"export_scene3d_usda",description:"Export a static Kimo scene descriptor as editable OpenUSD ASCII. Includes parent transforms, reusable native mesh instances (points, normals, triangle indices, UV and tangent), bound scalar UsdPreviewSurface materials, directional Lux lights, explicit camera and RenderSettings. Y-up with physical units. Rejects unsupported inputs, no overwrite, no project mutation; not a renderer, general USD import, rig or simulation export.",mutates:false,schema,run}]
}
