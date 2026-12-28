//! KIMO 8.5 MCP tools: add_vfx_graph (commit a node graph as a clip effect), vfx_graph_describe (compact node
//! catalog for a small model), vfx_preview (render a graph at a few times without committing it, with cheap metrics
//! so a model can look and tweak before a full render -- WHAT TO BUILD item 3).
use super::kit::*;
use crate::effects::Frame;
use crate::keyframe::{Ease, Key, Prop};
use crate::model::*;
use crate::vfx_graph;

fn ramp_prop(start: f64, end: f64, peak: f64, fade: f64) -> Prop {
    if fade == 0. {
        let mut mix = Prop::new(0.);
        if start > 0. { mix.set_key(0., 0., Ease::Hold); }
        mix.set_key(start, peak, Ease::Hold);
        mix.set_key(end, 0., Ease::Hold);
        return mix;
    }
    let fade = fade.max(0.001).min(((end - start) / 2.0).max(0.001));
    let mut pr = Prop::new(0.0);
    pr.keys.push(Key { t: start, v: 0.0, ease: Ease::InOut, bez: None, out: None, inn: None });
    pr.keys.push(Key { t: start + fade, v: peak, ease: Ease::Linear, bez: None, out: None, inn: None });
    pr.keys.push(Key { t: (end - fade).max(start + fade), v: peak, ease: Ease::InOut, bez: None, out: None, inn: None });
    pr.keys.push(Key { t: end, v: 0.0, ease: Ease::Linear, bez: None, out: None, inn: None });
    pr
}
fn num(a: &Value, k: &str, d: f64, lo: f64, hi: f64) -> Result<f64, String> {
    match a.get(k) { None => Ok(d), Some(v) if v.is_null() => Ok(d),
        Some(v) => { let x = v.as_f64().filter(|x| x.is_finite()).ok_or_else(|| format!("{k} must be a number ({lo}..{hi})"))?; if !(lo..=hi).contains(&x) { Err(format!("{k} must be between {lo} and {hi}, got {x}")) } else { Ok(x) } } }
}

/// Render through the same transforms, working space, mask time and seed as a committed graph.
fn render_clip_at(ss: &Session, clip: &Clip, t: f64) -> Result<Frame, String> {
    let p = &ss.project;
    let mut f = crate::render::render_clip_alone_as(p, clip, t, &ss.cache)
        .ok_or_else(|| format!("vfx_preview could not render clip '{}' at {t}", clip.id))?;
    crate::render::unpremultiply(&mut f);
    crate::color::pipeline::output(p, &mut f)?;
    Ok(f)
}

fn check_mask(p: &Project, cid: &str, g: &vfx_graph::Graph, mask: Option<&str>) -> Result<(),String> {
    if let Some(id) = mask {
        if id == cid { return Err("a graph cannot use its own clip as mask_clip_id".into()); }
        if p.find_clip(id).is_none() { return Err(format!("mask_clip_id '{id}' is not a clip")); }
    } else if g.nodes.iter().any(|n| n.kind == "mask_clip" || n.inputs.values().any(|id| id == vfx_graph::MASK_CLIP)) {
        return Err("this graph needs a mask_clip_id".into());
    }
    Ok(())
}

fn mean_luma(f: &Frame) -> f64 { let n = f.w * f.h; if n == 0 { return 0.0; } (0..n).map(|i| vfx_graph::luma(&f.d[i * 4..i * 4 + 3]) as f64).sum::<f64>() / n as f64 }
fn clipping_pct(f: &Frame) -> f64 { let n = f.w * f.h; if n == 0 { return 0.0; } let bad = (0..n).filter(|&i| (0..3).any(|j| f.d[i * 4 + j] >= 0.995 || f.d[i * 4 + j] <= 0.005)).count(); bad as f64 / n as f64 }
fn edge_energy(f: &Frame) -> f64 {
    let (w, h) = (f.w, f.h); if w < 3 || h < 3 { return 0.0; }
    let l = |x: usize, y: usize| vfx_graph::luma(&f.d[(y * w + x) * 4..(y * w + x) * 4 + 3]) as f64;
    let mut sum = 0.0; let mut n = 0usize;
    for y in 1..h - 1 { for x in 1..w - 1 {
        let gx = -l(x - 1, y - 1) - 2.0 * l(x - 1, y) - l(x - 1, y + 1) + l(x + 1, y - 1) + 2.0 * l(x + 1, y) + l(x + 1, y + 1);
        let gy = -l(x - 1, y - 1) - 2.0 * l(x, y - 1) - l(x + 1, y - 1) + l(x - 1, y + 1) + 2.0 * l(x, y + 1) + l(x + 1, y + 1);
        sum += (gx * gx + gy * gy).sqrt(); n += 1;
    } }
    if n == 0 { 0.0 } else { sum / n as f64 }
}
fn diff_from_source(a: &Frame, b: &Frame) -> f64 {
    if a.w != b.w || a.h != b.h { return 1.0; }
    let n = a.w * a.h; if n == 0 { return 0.0; }
    (0..n).map(|i| (vfx_graph::luma(&a.d[i * 4..i * 4 + 3]) - vfx_graph::luma(&b.d[i * 4..i * 4 + 3])).abs() as f64).sum::<f64>() / n as f64
}

fn graph_clock_schema() -> Value {
    json!({"description":"Optional graph time in seconds. A number freezes animation. A Prop maps clip-local time to graph time independently of footage and mix. Keys must increase.", "oneOf":[{"type":"number"},{"type":"object"}]})
}

fn inputs_schema() -> Value {
    json!({"type":"object","additionalProperties":{"type":"string"},"description":"Map each input node id to a timeline clip id. Sources are sampled at timeline time."})
}

fn graph_clock(a: &Value, params: &mut crate::effects::Params) -> Result<(), String> {
    if let Some(v) = a.get("graph_time") {
        let prop = vfx_graph::value_to_prop(v)?;
        if prop.keys.windows(2).any(|w| w[0].t >= w[1].t) {
            return Err("graph_time keys must be in strictly increasing order".into());
        }
        params.insert("graph_time".into(), prop);
    }
    Ok(())
}

pub fn commands() -> Vec<Command> { vec![
    Command { name: "add_vfx_graph", description: "Apply a VFX node graph to a clip: camera-depth volumetric fog, haze and light scattering (volume_scatter), depth compositing, particles and bloom. See vfx_graph_describe for node contracts. Registered authored depth proxies are not measured geometry. Ramped in/out over a clip-local window.", mutates: true,
        schema: obj(vec![
            ("clip_id", s("clip to apply it to")),
            ("graph", json!({"type":"object","description":"the node graph: {\"nodes\":[{\"id\":..,\"type\":..,\"inputs\":{..},\"params\":{..}}],\"output\":\"<node id>\"} -- see vfx_graph_describe for node types"})),
            ("mix", n("0..1, overall strength at full ramp, default 1.0")),
            ("clip_inputs", inputs_schema()),
            ("hide_inputs", json!({"type":"boolean","description":"Hide bound pictures from the main composite. Audio remains independent. Default false."})),
            ("graph_time", graph_clock_schema()),
            ("start_time", n("clip-local seconds the effect ramps in from, default 0")),
            ("end_time", n("clip-local seconds the effect ramps out by, default the clip's own duration")),
            ("fade", n("Seconds to fade the graph in and out. Default 15% of the window with a 0.05 s minimum. Use 0 for hard cuts or a seamless loop.")),
            ("mask_clip_id", s("optional: another clip (e.g. a track_matte output) rendered at the SAME instant and exposed to the graph as the \"__mask_clip__\" input -- see vfx_graph_describe's time note")),
            ("effect_id", s("the effect_id returned by an earlier add_vfx_graph call, to update that same graph instead of adding a new one")),
            ("remove", json!({"type":"boolean","description":"true removes the clip's vfx_graph (or the one named by effect_id)"}))], &["clip_id"]),
        run: |ss, a| attach(ss, a, false) },
    Command { name: "vfx_graph_describe", description: "Discover VFX node contracts for depth compositing, volumetric lighting, particles and bloom. volume_scatter creates depth-terminated fog, haze and camera-depth scattering. volume_scatter is a graph node, not a standalone effect; use add_vfx_graph or vfx_preview with registered depth data.", mutates: false,
        schema: obj(vec![], &[]),
        run: |_, _| Ok(json!({"catalog": vfx_graph::describe_catalog()})) },
    Command { name: "vfx_preview", description: "KIMO 8.5 VFX graph: render 1-6 frames of a graph to PNG without committing it, with cheap metrics, so a model can tweak before a full render.", mutates: false,
        schema: obj(vec![
            ("clip_id", s("clip to preview the graph against")),
            ("clip_inputs", inputs_schema()),
            ("graph_time", graph_clock_schema()),
            ("graph", json!({"type":"object","description":"the node graph, same shape as add_vfx_graph's"})),
            ("times", json!({"type":"array","items":{"type":"number"},"minItems":1,"maxItems":6,"description":"1-6 clip-local seconds to render"})),
            ("mask_clip_id", s("optional: another clip rendered at the same instant, exposed as \"__mask_clip__\"")),
            ("out_dir", s("directory to write the PNGs into; default the project's own directory, or the current directory"))], &["clip_id", "graph", "times"]),
        run: |ss, a| {
            let cid = str_arg(a, "clip_id")?.to_string();
            let graph_v = a.get("graph").cloned().ok_or("vfx_preview needs 'graph'")?;
            let g = vfx_graph::parse_graph(&graph_v).map_err(|e| format!("vfx_preview: {e}"))?;
            vfx_graph::validate(&g).map_err(|e| format!("vfx_preview: {e}"))?;
            let times: Vec<f64> = a.get("times").and_then(|v| v.as_array()).ok_or("vfx_preview needs 'times' (1-6 numbers)")?
                .iter().map(|v| v.as_f64().ok_or_else(|| "times entries must be numbers".to_string())).collect::<Result<_, _>>()?;
            if times.is_empty() || times.len() > 6 { return Err("vfx_preview: 'times' must have 1-6 entries".into()); }
            let out_dir = match a.get("out_dir") { None | Some(Value::Null) => ss.project.base_dir.as_ref().map(|p| p.to_string_lossy().into_owned()).unwrap_or_else(|| ".".to_string()), Some(Value::String(s)) if !s.is_empty() => s.clone(), _ => return Err("out_dir must be a non-empty string".into()) };
            std::fs::create_dir_all(&out_dir).map_err(|e| format!("cannot create out_dir {out_dir:?}: {e}"))?;
            let mask_id = a.get("mask_clip_id").and_then(Value::as_str);
            check_mask(&ss.project, &cid, &g, mask_id)?;
            let mut clip = ss.project.find_clip(&cid).ok_or("no such clip")?.clone();
            let pos = clip.effects.iter().position(|e| e.kind == "vfx_graph").unwrap_or(clip.effects.len());
            if pos < clip.effects.len() { clip.effects.remove(pos); }
            let mut preview = clip.clone();
            let mut strings = std::collections::BTreeMap::from([("graph".into(), graph_v.to_string())]);
            if let Some(id) = mask_id { strings.insert("mask_clip_id".into(), id.into()); }
            vfx_graph::bind(&ss.project, &cid, &g, a, &mut strings)?;
            let mut params = Default::default();
            graph_clock(a, &mut params)?;
            preview.effects.insert(pos, Effect { id: "preview".into(), kind: "vfx_graph".into(), params, strings });
            let mut frames = Vec::new();
            for (i, &t) in times.iter().enumerate() {
                if !(0.0..clip.duration).contains(&t) { return Err(format!("time {t} outside clip-local span")); }
                let global = clip.start + t;
                crate::render::prepare_at(&ss.project, &mut ss.cache, Some(global))?;
                let src = render_clip_at(ss, &clip, global)?;
                let out = render_clip_at(ss, &preview, global)?;
                let path = format!("{}/vfx_preview_{i:02}_t{t:.3}s.png", out_dir.trim_end_matches('/'));
                crate::render::write_image(&out, &path).map_err(|e| format!("vfx_preview: PNG write failed: {e}"))?;
                frames.push(json!({
                    "time": t, "path": path,
                    "mean_luma": mean_luma(&out), "clipping_pct": clipping_pct(&out),
                    "edge_energy": edge_energy(&out), "diff_from_source": diff_from_source(&out, &src),
                }));
            }
            Ok(json!({"frames": frames}))
        } },
] }

// Presets append to a stack. The public add_vfx_graph tool keeps its
// established replace-first behaviour when no effect_id is supplied.
pub(super) fn attach(ss: &mut Session, a: &Value, append: bool) -> Result<Value, String> {
    let cid = str_arg(a, "clip_id")?.to_string();
    let dur = ss.project.find_clip(&cid).ok_or_else(|| format!("no such clip {cid}"))?.duration;
    let eid_in = a.get("effect_id").and_then(|v| v.as_str()).map(|s| s.to_string());
    if a.get("remove").and_then(|v| v.as_bool()).unwrap_or(false) {
        let c = ss.project.find_clip_mut(&cid).ok_or_else(|| format!("no such clip {cid}"))?;
        let n0 = c.effects.len();
        match &eid_in { Some(id) => c.effects.retain(|e| !(e.kind == "vfx_graph" && &e.id == id)), None => c.effects.retain(|e| e.kind != "vfx_graph") }
        return Ok(json!({"removed": n0 - c.effects.len()}));
    }
    let graph_v = a.get("graph").cloned().ok_or("add_vfx_graph needs 'graph' (the node graph object)")?;
    let g = vfx_graph::parse_graph(&graph_v).map_err(|e| format!("add_vfx_graph: {e}"))?;
    vfx_graph::validate(&g).map_err(|e| format!("add_vfx_graph: {e}"))?;
    check_mask(&ss.project, &cid, &g, a.get("mask_clip_id").and_then(Value::as_str))?;
    let mix = num(a, "mix", 1.0, 0.0, 1.0)?;
    let start = num(a, "start_time", 0.0, 0.0, dur)?;
    let end = num(a, "end_time", dur, start, dur)?;
    let full_backing=vfx_graph::graph_has_multi_backing(&g);
    let full_joint=vfx_graph::graph_has_multi_plane_roto(&g);
    let full_insert=vfx_graph::graph_has_plate_insert(&g);
    let full_graph=full_backing||full_joint;
    let default_fade = if full_graph{0.}else{((end - start) * 0.15).max(0.05)};
    if end <= start { return Err("add_vfx_graph requires end_time greater than start_time".into()); }
    let fade = num(a, "fade", default_fade, 0., f64::MAX)?;
    let mut params: std::collections::BTreeMap<String, Prop> = std::collections::BTreeMap::new();
    if full_graph {
        if mix!=1.||fade!=0.||start!=0.||end!=dur{return Err(if full_backing {"multi_backing_extract requires full clip span, mix=1 and fade=0; use downstream compositing for creative blending".into()}else{"multi-plane roto requires full clip span, mix=1 and fade=0; use downstream compositing for creative blending".into()});}
        params.insert("mix".into(),Prop::new(1.));
    }else{params.insert("mix".into(), ramp_prop(start, end, mix, fade));}
    graph_clock(a, &mut params)?;
    let mut strings: std::collections::BTreeMap<String, String> = std::collections::BTreeMap::new();
    strings.insert("graph".into(), graph_v.to_string());
    if full_insert {
        // Only the measured plate authoring tool can supply a new reviewed
        // dependency. An edit of the same already-bound graph may preserve
        // its existing texture; the typed node still checks the actual SHA.
        let path=if append {a.get("insert_aux_path").and_then(Value::as_str).map(str::to_owned)}else{eid_in.as_ref().and_then(|id|ss.project.find_clip(&cid)?.effects.iter().find(|e|&e.id==id&&e.kind=="vfx_graph")?.strings.get("aux_path").cloned())};
        strings.insert("aux_path".into(),path.ok_or("use apply_track_fit_plate_insert to author a reviewed texture dependency")?);
        use crate::vfx_graph::projective_roto::joint::insert::member_key_index;
        if append {
            if let Some(paths)=a.get("insert_aux_member_paths") {
                let paths=paths.as_object().ok_or("moving plate insert requires registered member path object")?;
                for (key,value) in paths{
                    if member_key_index(key).is_none(){return Err("moving plate insert unknown registered dependency key".into());}
                    strings.insert(key.clone(),value.as_str().ok_or("moving plate insert registered member path must be string")?.to_owned());
                }
            }
        } else if let Some(effect)=eid_in.as_ref().and_then(|id|ss.project.find_clip(&cid)?.effects.iter().find(|e|&e.id==id&&e.kind=="vfx_graph")) {
            for (k,v) in &effect.strings{if member_key_index(k).is_some(){strings.insert(k.clone(),v.clone());}}
            let find_insert=|v:&Value|v["nodes"].as_array().and_then(|nodes|nodes.iter().find(|n|n["type"]=="tracked_plate_insert")).map(|n|n["params"]["insert"].clone());
            let previous=serde_json::from_str::<Value>(effect.strings.get("graph").ok_or("plate insert edit has no existing graph")?).map_err(|e|e.to_string())?;
            let before=find_insert(&previous).unwrap_or(Value::Null);
            let after=find_insert(&graph_v).ok_or("moving plate insert requires typed graph identity")?;
            if before.get("texture_sequence").is_some()||after.get("texture_sequence").is_some(){
                for key in ["texture_sequence","texture_sha256","texture_width","texture_height","working_gamut","alpha_mode"]{
                    if before.get(key)!=after.get(key){return Err("moving plate insert texture/clock identity change requires a new explicit reviewed authoring transaction".into());}
                }
            }
        }
    }

    if let Some(mid) = a.get("mask_clip_id").and_then(|v| v.as_str()) {
        strings.insert("mask_clip_id".into(), mid.to_string());
    }
    vfx_graph::bind(&ss.project, &cid, &g, a, &mut strings)?;
    let eid = match &eid_in {
        Some(id) => { if ss.project.find_clip(&cid).unwrap().effects.iter().any(|e| &e.id == id && e.kind == "vfx_graph") { id.clone() } else { return Err(format!("add_vfx_graph: no existing vfx_graph effect_id '{id}' on clip {cid}")); } }
        None if append => ss.project.gen_id("fx"),
        None => ss.project.find_clip(&cid).unwrap().effects.iter().find(|e| e.kind == "vfx_graph").map(|e| e.id.clone()).unwrap_or_else(|| ss.project.gen_id("fx")),
    };
    let c = ss.project.find_clip_mut(&cid).unwrap();
    let replaced = if let Some(e) = c.effects.iter_mut().find(|e| e.id == eid) { e.params = params; e.strings = strings; true }
        else { c.effects.push(Effect { id: eid.clone(), kind: "vfx_graph".into(), params, strings }); false };
    Ok(json!({"effect_id": eid, "updated": replaced, "nodes": g.nodes.len(), "mix": mix}))
}
