//! Export bounded static/deformed Kimo scene descriptors. No runtime USD or Python dependency.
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
#[path = "skel.rs"]
mod skel;
mod shot;
mod cache;
use matrix::{basis, convert, local, sampled_xforms, xform};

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
fn usd_point(p: [f32; 3], s: f64) -> Result<[f32; 3], String> {
    let p = basis(p.map(f64::from)).map(|v| v * s);
    Ok([f32_checked(p[0])?, f32_checked(p[1])?, f32_checked(p[2])?])
}
fn triangle_survives(pa:[f32;3],pb:[f32;3],pc:[f32;3])->bool {
    let (pa,pb,pc)=(pa.map(f64::from),pb.map(f64::from),pc.map(f64::from));
    let e:[f64;3]=std::array::from_fn(|j|pb[j]-pa[j]);
    let f:[f64;3]=std::array::from_fn(|j|pc[j]-pa[j]);
    !(0..3).all(|j| e[(j+1)%3]*f[(j+2)%3] == e[(j+2)%3]*f[(j+1)%3])
}
fn mesh_open(out: &mut String, src: &str, st: &Stream, s: f64) -> Result<(), String> {
    // All coordinates are authored in stage units. The positive scalar and proper
    // basis rotation preserve orientation, split normals, seams and tangent w.
    let mut lo = [f32::INFINITY; 3];
    let mut hi = [f32::NEG_INFINITY; 3];
    writeln!(out,"def Mesh \"{src}\" {{\nuniform token subdivisionScheme = \"none\"\nuniform token orientation = \"rightHanded\"").unwrap();
    out.push_str("point3f[] points = [");
    for (i, v) in st.vertices.iter().enumerate() {
        if i % 4096 == 0 {
            crate::guard::check();
        }
        let p = usd_point(v.position, s)?;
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
        let p = |i: u32| usd_point(st.vertices[i as usize].position, s);
        if !triangle_survives(p(a)?,p(b)?,p(c)?) {
            return Err("USD point precision collapses triangle".into());
        }
        write!(out, "{a},{b},{c},").unwrap();
    }
    out.push_str("]\n");
    Ok(())
}
fn mesh(out:&mut String,src:&str,st:&Stream,s:f64)->Result<(),String>{
    mesh_open(out,src,st,s)?;
    out.push_str("}\n");
    Ok(())
}
fn node(
    out: &mut String,
    sc: &Scene,
    ids: &Ids,
    links: &[Option<usize>],
    i: usize,
    s: f64,
    live_skeletons: bool,
    shot_frames: Option<&[shot::Frame]>,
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
    if let Some(frames)=shot_frames{
        xform(out,&frames[0].locals[i])?;
        sampled_xforms(out,frames.iter().map(|f|(f.code,&f.locals[i])))?;
    } else {
        xform(out,&convert(&local(&n.world,links[i].map(|p|&sc.nodes[p].world))?,s))?;
    }
    // Bind only the instance, not child nodes, which have independent materials.
    let side = if sc.materials[n.material].double_sided {
        "Two"
    } else {
        "One"
    };
    if live_skeletons && matches!(&sc.sources[n.source], Source::Skin { .. }) {
        let two = sc.materials[n.material].double_sided;
        // A library reference preserves shared authored bind data and animation;
        // do not mark an animated rig instanceable (resolved skeleton bindings
        // need distinct instance namespaces). Per-node material/sidedness stays local.
        writeln!(out,"def SkelRoot \"Asset\" (\n prepend references = </_Library/Rigs/{src}>\n prepend apiSchemas = [\"MaterialBindingAPI\"]\n) {{\n rel material:binding = </World/Looks/{mat}>\n over \"Mesh\" {{\n uniform bool doubleSided = {two}\n }}\n}}").unwrap();
    } else {
        writeln!(out,"def Xform \"Asset\" (\n instanceable = true\n prepend references = </_Library/{side}/{src}>\n prepend apiSchemas = [\"MaterialBindingAPI\"]\n) {{\n rel material:binding = </World/Looks/{mat}>\n}}").unwrap();
    }
    for (c, p) in links.iter().enumerate() {
        if *p == Some(i) {
            node(out, sc, ids, links, c, s, live_skeletons,shot_frames)?;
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
    #[serde(default)]
    animation: Option<skel::Options>,
    #[serde(default)]
    point_cache: Option<cache::Options>,
    #[serde(default)]
    scene_animation: Option<crate::threed::animate::Animation>,
}
fn render(a: &Args) -> Result<(String, usize, usize), String> {
    let (sc, ids) = (&a.scene, &a.ids);
    if let Some(o) = &a.animation {
        o.check()?;
    }
    if let Some(o)=&a.point_cache{o.check()?;}
    if a.animation.is_some() && a.point_cache.is_some(){return Err("rig and point-cache export are distinct modes".into());}
    if a.scene_animation.is_some() && a.point_cache.is_none(){return Err("sampled scene animation requires point-cache timing".into());}
    let mut rig_bytes = 0usize;
    let mut cache_samples=0usize;
    let mut cache_workload=0usize;
    let mut num_rigs = 0;
    let mut num_caches=0;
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
        Source::Skin{skin} if a.animation.is_some()=>{
            let o=a.animation.as_ref().unwrap();
            rig_bytes=rig_bytes.checked_add(skel::estimate(skin,o)?).ok_or("USD rig estimate overflow")?;
            num_rigs+=1;
            (skin.stream.vertices.len(),skin.stream.indices.len())
        },
        Source::Skin{skin} if a.point_cache.is_some()=>{
            let (bytes,samples,workload)=cache::estimate(skin,a.point_cache.as_ref().unwrap())?;
            rig_bytes=rig_bytes.checked_add(bytes).ok_or("USD point cache estimate overflow")?;
            cache_samples=cache_samples.checked_add(samples).ok_or("USD point cache sample overflow")?;
            cache_workload=cache_workload.checked_add(workload).ok_or("USD point cache workload overflow")?;
            num_caches+=1;
            (skin.stream.vertices.len(),skin.stream.indices.len())
        },
        _=>return Err(format!("unsupported geometry source {}: only primitive and stream are losslessly handed off",ids.sources[i]))
    };
        nv += v;
        nt += t;
    }
    if a.animation.is_some() && num_rigs == 0 {
        return Err("skeletal USD export requires at least one native skin source".into());
    }
    if a.point_cache.is_some() && num_caches==0 && !a.scene_animation.as_ref().is_some_and(shot::has_tracks){return Err("USD point cache requires a native skin source or actual scene animation tracks".into());}
    if let Some(anim)=&a.scene_animation{
        let (bytes,work)=shot::estimate(sc,anim,a.point_cache.as_ref().unwrap())?;
        rig_bytes=rig_bytes.checked_add(bytes).ok_or("USD shot context text estimate overflow")?;
        cache_workload=cache_workload.checked_add(work).ok_or("USD shot context aggregate work overflow")?;
    }
    if cache_samples as u64 > crate::resource_limits::current().max_samples || cache_workload as u64 > crate::resource_limits::current().max_samples{return Err("limit_exceeded: aggregate USD point cache and shot context workload".into());}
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
        .and_then(|size| size.checked_add(rig_bytes))
        .ok_or("stage size overflow")?;
    if size > 128 * 1024 * 1024 || (nt as u64) > crate::resource_limits::current().max_samples {
        return Err(
            "limit_exceeded: scene exceeds USDA authoring budget (128 MiB estimate or session sample limit)".into(),
        );
    }
    crate::resource_limits::reserve(size + nv * 160 + nt * 64)
        .map_err(|e| format!("limit_exceeded: {e}"))?;
    let shot_frames=a.scene_animation.as_ref().map(|anim|shot::frames(sc,anim,&links,a.point_cache.as_ref().unwrap(),s)).transpose()?;
    let shot_frames=shot_frames.as_deref();
    // Cached context matrices are now live. Recheck total session allowance
    // before reserving the stage text and native deformation scratch.
    if shot_frames.is_some(){crate::resource_limits::reserve(size+nv*160+nt*64).map_err(|e|format!("limit_exceeded: {e}"))?;}
    let mut out = String::new();
    out.try_reserve_exact(size)
        .map_err(|_| "stage allocation failed")?;
    writeln!(out,"#usda 1.0\n(\n defaultPrim = \"World\"\n upAxis = \"Y\"\n metersPerUnit = {:e}\n renderSettingsPrimPath = \"/World/Render/Settings\"",a.meters_per_unit).unwrap();
    if let Some(o) = &a.animation {
        writeln!(out," timeCodesPerSecond = {:e}\n framesPerSecond = {:e}\n startTimeCode = {:e}\n endTimeCode = {:e}",o.time_codes_per_second,o.time_codes_per_second,o.start_time_code,o.end_code()).unwrap();
    }
    if let Some(o)=&a.point_cache{
        writeln!(out," timeCodesPerSecond = {:e}\n framesPerSecond = {:e}\n startTimeCode = {:e}\n endTimeCode = {:e}",o.time_codes_per_second,o.time_codes_per_second,o.start_time_code,o.end_code()).unwrap();
    }
    out.push_str(")\nclass \"_Library\" {\n def Scope \"Meshes\" {\n");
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
            Source::Skin { skin } => {
                if let Some(o)=&a.point_cache{cache::write_mesh(&mut out,&ids.sources[i],skin,s,o)?;}
                else{mesh(&mut out,&ids.sources[i],&skin.stream,s)?;}
            },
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
    if let Some(o) = &a.animation {
        out.push_str("def Scope \"Rigs\" {\n");
        for (i, source) in sc.sources.iter().enumerate() {
            if let Source::Skin { skin } = source {
                skel::write_rig(&mut out, &ids.sources[i], skin, s, o)?;
            }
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
            node(&mut out, sc, ids, &links, i, s, a.animation.is_some(),shot_frames)?;
        }
    }
    out.push_str("}\ndef Scope \"Lights\" {\n");
    for (i,(id,l)) in ids.lights.iter().zip(&sc.lights).enumerate(){
        let initial=if let Some(frames)=shot_frames{frames[0].lights[i]}else{shot::light(l)?};
        let [red,green,blue]=initial.color;
        writeln!(out,"def DistantLight \"{id}\" {{\n float inputs:angle = 0\n bool inputs:normalize = true\n float inputs:intensity = {:e}\n color3f inputs:color = ({red:e},{green:e},{blue:e})",initial.intensity).unwrap();
        xform(&mut out,&initial.matrix)?;
        if let Some(frames)=shot_frames{shot::light_samples(&mut out,frames,i)?;}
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
    if let Some(frames)=shot_frames{
        xform(&mut out,&frames[0].camera)?;
        sampled_xforms(&mut out,frames.iter().map(|f|(f.code,&f.camera)))?;
    }else{xform(&mut out,&shot::camera(cam,s)?)?;}
    writeln!(out,"}}\ndef Scope \"Render\" {{\n def RenderSettings \"Settings\" {{\n rel camera = </World/Camera>\n int2 resolution = ({},{})\n float pixelAspectRatio = 1\n }}\n}}\n}}",a.width,a.height).unwrap();
    Ok((out, nv, nt))
}
/// Bound the second, typed allocation even for an input that is deliberately
/// invalid. In particular, do not copy an embedded glTF blob we cannot export.
fn preflight(v: &Value, allow_skin: bool) -> Result<(), String> {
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
    let mut skin_input_bytes = 0usize;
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
            Some("skin") if allow_skin=>{
                let skin=&source["skin"];let st=&skin["stream"];
                let n=st["vertices"].as_array().map_or(0,Vec::len);let t=st["indices"].as_array().map_or(0,Vec::len);
                verr=verr.saturating_add(n);terr=terr.saturating_add(t);
                if skin["weights"].as_array().is_some_and(|rows|rows.len()!=n||rows.iter().any(|r|r.as_array().is_some_and(|w|w.len()>8)))||
                    skin["joints"].as_array().is_some_and(|js|js.len()>256||js.iter().any(|j|j["keys"].as_array().is_some_and(|k|k.len()>4096))){
                    return Err("limit_exceeded: USD skin influence/key limits".into());
                }
                // Bound typed asset allocation before cloning identifier strings.
                let long_id = |v: &Value| v.as_str().is_some_and(|s| s.len() > 64);
                if skin["joints"].as_array().is_some_and(|js| js.iter().any(|j| long_id(&j["id"]) || long_id(&j["parent"]))) ||
                    skin["weights"].as_array().is_some_and(|rows| rows.iter().filter_map(Value::as_array).flatten().any(|w| long_id(&w["joint"]))) {
                    return Err("invalid_argument: skin joint identifiers max 64 bytes".into());
                }
                let mut keys=0usize;
                if let Some(js)=skin["joints"].as_array(){for j in js{keys=keys.saturating_add(j["keys"].as_array().map_or(0,Vec::len));}}
                if keys>65536{return Err("limit_exceeded: max65536 skin keys per source".into());}
                let (mut morph_keys,mut morph_deltas)=(0usize,0usize);
                if let Some(ms)=skin["morphs"].as_array(){
                    if ms.len()>64||ms.iter().any(|m|long_id(&m["id"])||m["keys"].as_array().is_some_and(|ks|ks.len()>4096)){return Err("limit_exceeded: USD blendshape count/ID/key limits".into());}
                    for m in ms{morph_keys=morph_keys.saturating_add(m["keys"].as_array().map_or(0,Vec::len));morph_deltas=morph_deltas.saturating_add(m["deltas"].as_array().map_or(0,Vec::len));}
                    if morph_keys>65536||morph_deltas>1_000_000||morph_deltas as u64>crate::resource_limits::current().max_samples{return Err("limit_exceeded: USD blendshape deltas/keys budget".into());}
                }
                skin_input_bytes=skin_input_bytes.saturating_add(n.saturating_mul(1024)).saturating_add(keys.saturating_mul(128)).saturating_add(t.saturating_mul(12)).saturating_add(morph_deltas.saturating_mul(96)).saturating_add(morph_keys.saturating_mul(32));
            }
            Some(_)=>return Err("invalid_source: unsupported geometry source; only primitive and stream are supported by the static exporter (use skeletal export for skin)".into()),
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
    crate::resource_limits::reserve((verr * 48 + terr * 12).saturating_add(skin_input_bytes))
        .map_err(|e| format!("limit_exceeded: {e}"))
}
fn run(_: &mut Session, v: &Value) -> Result<Value, String> {
    preflight(v, false)?;
    if !v["scene_animation"].is_null(){return Err("invalid_argument: static export does not accept scene_animation".into());}
    let a = Args::deserialize(v).map_err(|e| format!("invalid_argument: scene_usda: {e}"))?;
    if a.animation.is_some() || a.point_cache.is_some() {
        return Err("invalid_argument: static scene export does not accept animation or point-cache timing".into());
    }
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
fn run_skel(_: &mut Session, v: &Value) -> Result<Value, String> {
    preflight(v, true)?;
    if !v["scene_animation"].is_null(){return Err("invalid_argument: live skeletal export does not accept scene_animation; use the sampled point cache".into());}
    let a = Args::deserialize(v).map_err(|e| format!("invalid_argument: scene_usda: {e}"))?;
    if a.point_cache.is_some(){return Err("invalid_argument: skeletal export does not accept point_cache timing".into());}
    let timing = a
        .animation
        .as_ref()
        .ok_or("invalid_argument: skeletal animation range required")?;
    let (body, nv, nt) = render(&a).map_err(|e| {
        if e.starts_with("limit_exceeded:") {
            e
        } else {
            format!("invalid_source: scene_usda: {e}")
        }
    })?;
    super::camera_usd::publish(Path::new(&a.path), &body)?;
    let rigs = a
        .scene
        .sources
        .iter()
        .filter(|s| matches!(s, Source::Skin { .. }))
        .count();
    Ok(
        json!({"path":a.path,"default_prim":"/World","rig_sources":rigs,
        "unique_vertices":nv,"unique_triangles":nt,"startTimeCode":timing.start_time_code,
        "endTimeCode":timing.end_code(),"timeCodesPerSecond":timing.time_codes_per_second,"mutated":false}),
    )
}
fn run_cache(_: &mut Session,v:&Value)->Result<Value,String>{
    preflight(v,true)?;
    if !v["scene_animation"].is_null(){shot::preflight(&v["scene_animation"])?;}
    if v["point_cache"]["times"].as_array().is_some_and(|a|a.len()>cache::MAX_TIMES){return Err("limit_exceeded: USD point cache max128 source times".into());}
    let a=Args::deserialize(v).map_err(|e|format!("invalid_argument: point cache: {e}"))?;
    if a.animation.is_some(){return Err("invalid_argument: point cache does not accept live skeletal animation options".into());}
    let t=a.point_cache.as_ref().ok_or("invalid_argument: point_cache timing required")?;
    let (body,nv,nt)=render(&a).map_err(|e|if e.starts_with("limit_exceeded:"){e}else{format!("invalid_source: point cache: {e}")})?;
    super::camera_usd::publish(Path::new(&a.path),&body)?;
    let mut sources=0usize;let mut vertex_samples=0usize;
    for source in &a.scene.sources{if let Source::Skin{skin}=source{sources+=1;vertex_samples+=skin.stream.vertices.len()*t.times.len();}}
    Ok(json!({"path":a.path,"default_prim":"/World","cache_sources":sources,"unique_vertices":nv,"unique_triangles":nt,"vertex_samples":vertex_samples,"source_times":t.times,"time_codes":t.times.iter().map(|&time|t.code(time)).collect::<Vec<_>>(),"timeCodesPerSecond":t.time_codes_per_second,"sampled_scene_context":a.scene_animation.is_some(),"mutated":false}))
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
    let mut skeletal_schema = schema.clone();
    skeletal_schema["properties"]["scene"] = json!({"type":"object","description":"Native scene descriptor with at least one skin source (unit joint scales, optional sparse blendshapes), optional primitive/stream, scalar materials, directional lights and camera-v2."});
    skeletal_schema["properties"]["animation"] = json!({"type":"object","required":["start_time","end_time","time_codes_per_second","start_time_code"],"additionalProperties":false,
        "properties":{"start_time":{"type":"number","minimum":0},"end_time":{"type":"number","minimum":0},"time_codes_per_second":{"type":"number","minimum":0.001,"maximum":480},"start_time_code":{"type":"number"}}});
    skeletal_schema["required"]
        .as_array_mut()
        .unwrap()
        .push(json!("animation"));
    let mut cache_schema=schema.clone();
    cache_schema["properties"]["scene"]=json!({"type":"object","description":"Native scene descriptor with skin sources (including affine LBS/morph targets) or scene animation tracks and primitive/stream geometry, scalar materials, directional lights and centered camera."});
    cache_schema["properties"]["point_cache"]=json!({"type":"object","required":["times","time_codes_per_second","start_time_code"],"additionalProperties":false,"properties":{"times":{"type":"array","minItems":1,"maxItems":128,"items":{"type":"number","minimum":0,"maximum":1000000}},"time_codes_per_second":{"type":"number","minimum":0.001,"maximum":480},"start_time_code":{"type":"number"}}});
    cache_schema["properties"]["scene_animation"]=json!({"type":"object","description":"Optional native sample_scene3d_animation node, camera and directional-light tracks. Evaluated at every explicit point-cache time, including local transforms compensating animated parents. Allows timed static-geometry-only shots if tracks are present."});
    cache_schema["required"].as_array_mut().unwrap().push(json!("point_cache"));
    vec![Command{name:"export_scene3d_point_cache_usda",description:"Export sampled native skeletal and blendshape geometry as a standard OpenUSD point cache. Exact requested source times, fixed shared indexed topology, points/normals/tangents and sample extents, optional timed native placements, centered camera and directional lights; scalar materials. No live rig, topology change, arbitrary Alembic or exact between-sample native motion claim; no overwrite or mutation.",mutates:false,schema:cache_schema,run:run_cache},Command{name:"export_scene3d_skel_usda",description:"Export native Kimo skin rigs as animated OpenUSD UsdSkel assets. Rigid joint TRS, joint and blendshape key times, bind/rest matrices, stable IDs and weight bindings; scalar materials, explicit physical units and static node/camera/light poses. Rejects nonunit joint scales, unsupported sources, texture graphs and overwrite. No timeline mutation, general UsdSkel import or constraints.",mutates:false,schema:skeletal_schema,run:run_skel},
    Command{name:"export_scene3d_usda",description:"Export a static Kimo scene descriptor as editable OpenUSD ASCII. Includes parent transforms, reusable native mesh instances (points, normals, triangle indices, UV and tangent), bound scalar UsdPreviewSurface materials, directional Lux lights, explicit camera and RenderSettings. Y-up with physical units. Rejects unsupported inputs, no overwrite, no project mutation; not a renderer, general USD import, rig or simulation export.",mutates:false,schema,run}]
}
