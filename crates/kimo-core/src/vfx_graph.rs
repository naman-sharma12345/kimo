//! A VFX graph processes straight float RGBA in project working space.
//! External inputs are fixed at the frame time. An optional output exposure
//! integrates animation inside the graph over a user-defined shutter.
use crate::render::composite;
use crate::effects::{Frame, Params};
use crate::keyframe::Prop;
use serde_json::Value;
use std::collections::{BTreeMap, HashMap, HashSet};
mod program;
mod tiles;
mod islands;
mod studio;
mod spatial;
mod bloom;
mod depth_merge;
mod alpha_composite;
mod edge_extend;
mod closed_form_matte;
mod multi_backing;
pub(crate) use multi_backing::{graph_has_typed as graph_has_multi_backing,project_has as project_has_multi_backing,validate_project as validate_multi_backing_project,validate_render_project as validate_multi_backing_render_project};
mod poisson_patch;
pub(crate) use poisson_patch::{project_has as project_has_poisson_patch, validate_project as validate_poisson_patch_project, validate_render_project as validate_poisson_patch_render_project};
pub(crate) mod projective_roto;
pub(crate) use projective_roto::joint::{graph_has_typed as graph_has_multi_plane_roto,project_has as project_has_multi_plane_roto};
pub(crate) use projective_roto::joint::insert::{graph_has_typed as graph_has_plate_insert,project_has as project_has_plate_insert,project_has_sequence as project_has_sequence_plate_insert,project_has_soft as project_has_soft_plate_insert,project_has_bilinear as project_has_bilinear_plate_insert};
pub(crate) use projective_roto::{project_has_compound as project_has_compound_roto, project_has_recorded_resample as project_has_roto_resample, project_has as project_has_projective_roto, validate_project as validate_projective_roto_project, validate_render_project as validate_projective_roto_render_project};
pub(crate) use closed_form_matte::{project_has as project_has_closed_form_matte, validate_project as validate_closed_form_matte_project, validate_render_project as validate_closed_form_matte_render_project};
mod volume_scatter;
mod inputs;
mod finishing;
mod atmosphere;
pub(crate) use inputs::{bind, apply_timeline};
pub(crate) use program::{transition, validate_transition};
pub(crate) use program::graph_workspace_for_canvas;

pub const SOURCE_FRAME: &str = "__frame__";
pub const MASK_CLIP: &str = "__mask_clip__";

#[derive(Clone)]
pub struct GNode {
    pub id: String,
    pub kind: String,
    pub inputs: BTreeMap<String, String>,
    pub params: Value,
}
#[derive(Clone)]
pub struct Graph {
    pub nodes: Vec<GNode>,
    pub output: String,
}

/// name, one-line purpose, required inputs (for vfx_graph_describe and validation)
pub const NODE_CATALOG: &[(&str, &str, &[&str])] = &[
    ("atmosphere", "Moving light and depth layers on source. kind embers/snow/sparkle/aurora/sun/haze/chrome/tape, amount 0..1, speed in time multiples, seed. Preserves source coverage.", &["source"]),
    ("input", "A live timeline picture. Bind this node's id to a clip id in clip_inputs. Transparent outside its span. Reuse the same node on many branches.", &[]),
    ("qualifier", "Make a soft hue, saturation and luminance matte. hue (degrees), width (half-angle), feather, sat_min/max, luma_min/max, sat_soft, luma_soft, invert, grow (signed pixels), blur (sigma). Output mask, cutout or preview.", &["source"]),
    ("grade", "Linear exposure (stops), gain, offset, contrast about pivot, saturation, hue rotation and lift/gamma/gain RGB wheels. Optional mask input, mix 0..1. Extended values retained.", &["source"]),
    ("mix", "Cross-dissolve straight pictures in alpha-weighted linear light. progress 0..1 (default graph time), optional map input for a traveling reveal. channel luma/alpha/red/green/blue, softness 0..1, invert 0/1.", &["a", "b"]),
    ("field", "Animated seamless-in-time fractal noise. kind clouds/ridges/vector/curl, seed, scale in cycles per short side, octaves 1..8, roughness, phase in turns (default time), x/y offsets in cells, warp, contrast.", &[]),
    ("displace", "Distort source through a map. kind vector (RG), height (surface gradients) or uv (absolute RG). x/y pixel amplitudes, dispersion, mix, edge transparent/clamp/repeat/mirror.", &["source","map"]),
    ("affine", "Animated signed scale_x/scale_y, skew_x and rotation (degrees), normalized pivot_x/pivot_y, pixel x/y and edge transparent/clamp/repeat/mirror. Optional SVG path offsets in pixels with progress 0..1 by length, step_progress, wrap, auto_orient and normal_offset.", &["source"]),
    ("repeater", "Instance a layer with animated count 1..256, offset, delay in graph time per copy, step_x/step_y pixels, step_rotation degrees, step_scale ratio, opacity, decay, mode. Supports all affine controls. Delay samples placement and opacity, not the source.", &["source"]),
    ("poisson_patch", "Gradient-domain registered donor patch compositing on opaque scene-linear source/donor pictures. Explicit region input (mask_channel alpha or opaque red, threshold inside (0,1), default 0.5, selects values >= threshold). guidance donor or mixed (stronger whole RGB edge vector; ties donor), tolerance 1e-10..1e-4 (1e-8), iterations 1..2048 (1024). Matrix-free f64 Dirichlet solve with incomplete Cholesky PCG and true residual; exact unchanged complement, signed/HDR preserved, selected region <=524288 pixels and cannot touch canvas border. Explicit refusal on nonconvergence or overflow. Not automatic inpainting; requires a real aligned donor plate.", &["source","donor","region"]),
    ("tracked_plate_insert", "Reviewed sealed same-shot plane batch, one projected screen chart and independent convex occluder roles. SHA-bound working-light FLOAT straight RGBA texture. Exact minification or projected bilinear reconstruction jointly integrates hard or authored mitered smooth holdouts before source-over. Optional exact host-index reviewed moving EXR sequence. No detached host or automatic captured-scene inference. Use apply_track_fit_plate_insert.", &["source"]),
    ("multi_plane_roto_matte", "Independently tracked hard Boolean roto of 2..4 reviewed same-shot visibility-masked plane fits. Actual rational-projective curve paths per plane and exact common-pixel Boolean polygon coverage BEFORE alpha (union/intersect/subtract/xor). Explicit measured native original SHA pin and common bound source-clock; editable paths/shape keys; measured reference and quad-key provenance digests. Matte or alpha-only cutout. Use apply_track_fit_roto_set; no feather, detached or arbitrary raster-alpha combination, extrapolation, auto tracking or hidden geometry.", &["source"]),
    ("projective_roto_matte", "Editable plane-bound roto with true rational-projective cubic curves and analytical pixel-area AA. Current managed canvas width,height; reference_quad in normalized TL/TR/BR/BL coordinates, points [{x,y,ix,iy,ox,oy}] all anchors/control offsets inside it, one simple outer contour; optional contours [{role:island|hole,points:[...]}], disjoint islands and holes strictly within exactly one island, no crossing/touch/nesting; 32 contours/1024 vertices total; actual signed pixel areas added/subtracted before clamp; keys [{t,quad}] increasing clip-local seconds starting at zero, destination normalized quad coordinates, explicit half-open end (linear corner interpolation and final held quad). tolerance_px 0.0001..0.05 (default 0.001). Optional shape_keys [{t,points,contours?}] refine fixed vertex correspondence in clip-local seconds after base t=0. Optional feather {inner_px,outer_px,samples_per_axis}: compact-support signed Euclidean smoothstep in destination pixels; width sum >=1. Output matte opaque scalar or cutout (multiply existing alpha, preserve straight HDR RGB). Folds, horizon, self-intersections, out-of-span and resize refused. Measured fit authoring via apply_track_fit_matte; this node is not automatic tracking.", &["source"]),
    ("closed_form_matte", "Global closed-form RGB matting from an opaque scene-linear source and explicit registered trimap. Hard foreground/background constraints, matrix-free regularized local color-line Laplacian solved by preconditioned CG; refuses nonconvergence, then clips the unconstrained alpha to physical [0,1]. trimap_channel alpha|red (red reads actual working RGB; use alpha for color-independent labels), background_max 0..0.25 (0.01), foreground_min 0.75..1 (0.99), epsilon 1e-8..1 (1e-6), guide_scale 1e-6..1e6 (1), tolerance 1e-8..0.01 (1e-6), iterations 1..1024 (512). output matte or cutout (observed RGB not unmixed), or clean_plate_cutout with exact opaque background input and algebraic foreground recovery. At zero delivered alpha, observed and background RGB must agree within 1e-5 * max(1, abs(observed), abs(background)) or the operation refuses impossible recomposition. No ML, no guarantee in indistinguishable FG/BG; finite bounded unknown band.", &["source","trimap"]),
    ("multi_backing_extract", "Verified repeated-backing element extraction from 2 or 3 actual registered training capture/backing pairs and a distinct heldout capture/backing pair. Fits scene-linear C=P+tau B per pixel, scalar soft alpha or diagonal RGB colored transmission; physical tau 0..1 (no clamp), explicit backing contrast/separation, train AND heldout residual and actual FLOAT32 closure gates. model scalar|chromatic; output matte|cutout (scalar only), composite (requires target), transmittance, associated_foreground (opaque diagnostic P, not ordinary foreground). Explicit static min_training_span, min_holdout_separation (1e-4..64), max_training_residual, max_holdout_residual (1e-7..0.1 scene-linear abs); min_positive_alpha (1e-6..0.05) required only for cutout. Direct distinct named timeline inputs, capture2/backing2 optional pair. All actual frames exactly opaque and working-linear; current managed host, full mix1. Not single-shot keying, foreground changes or spatial refraction.", multi_backing::REQUIRED),
    ("edge_extend", "Repair cutout edge RGB from the nearest trusted foreground pixel within radius 0..4096 in rendered pixels (8), core_alpha 0.000001..1 (0.95), strength 0..1 (1), target fringe (visible only) or fringe_and_padding (also writes hidden straight RGB). Alpha is never changed. Static controls, exact Euclidean distance, ties pick lowest x then y; signed/HDR in linear light.", &["source"]),
    ("alpha_composite", "Porter-Duff coverage operators on straight RGBA. Inputs source and backdrop. op: clear, source, destination, source_over (default), destination_over, source_in, destination_in, source_out, destination_out, source_atop, destination_atop or xor. Keyframed source_opacity 0..1, space linear (default) or native. For holdouts, stencils and overlap-aware compositing; signed/HDR RGB retained.", &["source","backdrop"]),
    ("depth_merge", "Composite two straight-RGBA passes by registered depth maps (raw data, same units). near dark/bright, positive bias favors B, softness is the full transition width. channel_a/channel_b red/green/blue/alpha/luma. output composite/order; hard ties choose B. Not a deep EXR reader.", &["a","b","depth_a","depth_b"]),
    ("volume_scatter", "Depth-terminated single-scattering camera-ray medium: Beer-Lambert haze, optional exponential height density and bounded local light. Registered source/depth, optional density input. channel/density_channel red|green|blue|alpha|luma (red), missing_depth far|near|skip (far), near dark|bright, depth_units normalized|camera_z, z_near/z_far in camera units, fov_y degrees, density and height_falloff inverse units, fog_color linear RGB, light {position:[camera x,y,z],color,intensity,radius,range,anisotropy,samples:static integer 4..32}, output composite|fog|transmittance. Explicit numeric keyframes supported; expression ops not supported. Screen-space, no hidden geometry or volumetric shadows.", &["source","depth"]),
    ("bloom", "Linear multiscale highlight diffusion. threshold, knee, intensity, scatter, levels 1..10, tint RGB, output composite/glow. Preserves HDR and generates coverage outside the silhouette.", &["source"]),
    ("effect", "Wraps any existing Kimo effect kind by name: params.effect_kind plus that effect's own params/strings. The whole catalog is available this way (twirl, bulge, kaleidoscope, turbulent_displace, droste_zoom, portal_mirror, melt_drip, bloom, glow, halation, chromatic_aberration, hsl, color_wheels, grade, displace, convolution, pixel_expr, coherent_noise, field_operator, posterize, grain, wave, ripple, zoom_blur, light_rays, edge_glow, saber, light_sweep, tilt_shift, channel_blur, ...). Use list_effects/effect_describe for the full list and each one's own params.", &["source"]),
    ("solid", "Flat colour generator (no input). params.color [r,g,b,a] 0..1, each entry a number or a keyframe Prop.", &[]),
    ("gradient", "Linear, radial or conic (params.kind). Keyframable cx, cy, angle_deg, radius, stops [[pos,[r,g,b,a]], ...] (2..64, optional alpha). space: native, linear or oklab (sRGB projects).", &[]),
    ("transform", "Scale, rotate and translate a graph branch about frame centre. Keyframable scale (positive), rotation (degrees), x and y (pixels).", &["source"]),
    ("exposure", "Output only. Integrate animated graph nodes over duration seconds, samples 2..64, phase in shutter lengths (-0.5 centred), curve box, triangle or gaussian. External frames stay fixed.", &["source"]),
    ("shape", "Soft circle/rect generator (no input): RGB=params.color, alpha=coverage. params.shape 'circle'|'rect', cx, cy, radius (circle, 0..1 of short side) or w/h (rect, 0..1), feather (0..1), color [r,g,b].", &[]),
    ("blend", "Source b over backdrop a, opacity 0..1. Current quality supports all timeline blend modes, space native or linear (default linear).", &["a", "b"]),
    ("mask_apply", "Multiply source alpha by mask. channel: auto, alpha, luma, red, green or blue. Keyframable invert 0/1.", &["source", "mask"]),
    ("mask_clip", "The externally driven mask/depth clip set via strings.mask_clip_id on the owning add_vfx_graph call, rendered at the SAME instant as this frame (no time-offset -- see the module note). No inputs; read-only source.", &[]),
    ("particles", "A deterministic seeded particle system (Kimo's existing crate::particles emitter -- point/line/circle/rect/ring shapes, or 'layer' spawning from an optional 'mask' input's alpha, edge-only with emit_edge): gravity/wind/drag/turbulence/attractor/vortex forces, soft/hard/streak/ring/star/spark/mote/puff/card sprites, additive blend, life-curve size/colour/alpha. params.preset names a built-in look (fire, sparks, snow, rain, smoke, confetti, fireflies, bokeh, magic_dust, explosion, bubbles, foam, card_dance) to start from; any other param overrides that preset's field. Optional input: mask (another node's alpha, used when params.shape is 'layer').", &[]),
];

fn known_kind(k: &str) -> bool { NODE_CATALOG.iter().any(|(n, _, _)| *n == k) }
fn required_inputs(k: &str) -> &'static [&'static str] { NODE_CATALOG.iter().find(|(n, _, _)| *n == k).map(|(_, _, r)| *r).unwrap_or(&[]) }

pub fn parse_graph(v: &Value) -> Result<Graph, String> {
    let nodes_v = v.get("nodes").and_then(|n| n.as_array()).ok_or("graph needs a 'nodes' array")?;
    if nodes_v.is_empty() { return Err("graph 'nodes' is empty".into()); }
    let mut nodes = Vec::with_capacity(nodes_v.len());
    let mut seen = HashSet::new();
    for (i, nv) in nodes_v.iter().enumerate() {
        let id = nv.get("id").and_then(|x| x.as_str()).ok_or_else(|| format!("nodes[{i}]: needs a string 'id'"))?.to_string();
        if id.is_empty() || id == SOURCE_FRAME || id == MASK_CLIP { return Err(format!("empty or reserved node id '{id}'")); }
        if !seen.insert(id.clone()) { return Err(format!("duplicate node id '{id}'")); }
        let kind = nv.get("type").and_then(|x| x.as_str()).ok_or_else(|| format!("node '{id}': needs a string 'type'"))?.to_string();
        // Preserve older graph-node compatibility, but don't silently discard
        // an authored field on strict nodes (e.g. "parameters").
        if matches!(kind.as_str(), "volume_scatter" | "edge_extend" | "alpha_composite" | "closed_form_matte" | "projective_roto_matte" | "poisson_patch" | "multi_backing_extract" | "multi_plane_roto_matte" | "tracked_plate_insert") {
            if let Some(key) = nv.as_object().and_then(|o| o.keys().find(|k| !["id", "type", "inputs", "params"].contains(&k.as_str()))) {
                return Err(format!("node '{id}': unknown {kind} field '{key}'"));
            }
        }
        let mut inputs = BTreeMap::new();
        if nv.get("inputs").is_some_and(|v| !v.is_object()) { return Err(format!("node '{id}': inputs must be an object")); }
        if let Some(obj) = nv.get("inputs").and_then(|x| x.as_object()) {
            for (k, val) in obj {
                let s = val.as_str().ok_or_else(|| format!("node '{id}': inputs.{k} must be a node id string"))?;
                inputs.insert(k.clone(), s.to_string());
            }
        }
        let params = nv.get("params").cloned().unwrap_or_else(|| Value::Object(Default::default()));
        nodes.push(GNode { id, kind, inputs, params });
    }
    let output = v.get("output").and_then(|x| x.as_str()).ok_or("graph needs a string 'output' (a node id)")?.to_string();
    Ok(Graph { nodes, output })
}

// Nodes are embedded JSON, not timeline effects: an opaque clip ID here cannot
// participate in dependency closure, cleanup on deletion, or sequence grouping.
fn check_ec_graph_wires(n: &GNode) -> Result<(), String> {
    if n.kind != "effect" { return Ok(()); }
    let Some(kind) = n.params.get("effect_kind").and_then(Value::as_str) else { return Ok(()); };
    if kind=="flat_exr_aux" {return Err(format!("node '{}' requires an explicitly registered flat EXR picture before its consumer, not a hidden graph binding",n.id));}
    if multi_backing::nested(n) {return Err(format!("node '{}': multi_backing_extract must be an explicit graph node, not a nested generic vfx_graph effect",n.id));}
    if poisson_patch::nested_patch(n) {return Err(format!("node '{}': poisson_patch must be an explicit graph node, not a nested generic vfx_graph effect",n.id));}
    if projective_roto::nested_matte(n) {return Err(format!("node '{}': projective_roto_matte must be an explicit graph node, not a nested generic vfx_graph effect",n.id));}
    if closed_form_matte::nested_matte(n) {return Err(format!("node '{}': closed_form_matte must be an explicit graph node, not a nested generic vfx_graph effect",n.id));}
    if kind=="st_map" {return Err(format!("node '{}': STMap requires a registered independent layer effect and external map dependency; use attach_st_map",n.id));}
    if kind==crate::tracked_temporal_denoise::KIND {return Err(format!("node '{}': tracked temporal denoise requires a real timeline video source and exact ordered prefix",n.id));}
    if crate::ec_bridge::reads_aux(kind) {
        return Err(format!("node '{}' ({kind}): requires a registered native Scene3D timeline effect, not a generic graph effect node",n.id));
    }
    for port in crate::ec_bridge::string_keys(kind) {
        if n.params.get(&port).is_some_and(|v| v.as_str() != Some("")) {
            return Err(format!("node '{}' ({kind}): '{port}' is a timeline layer binding, not a graph parameter; attach the effect to a clip, or use a named graph input with clip_inputs and a graph operator", n.id));
        }
    }
    Ok(())
}

/// Strict validation with small-model-fixable errors. Returns a topological node order on success.
pub fn validate(g: &Graph) -> Result<Vec<String>, String> {
    projective_roto::validate_graph_bindings(g)?;
    multi_backing::validate_graph_bindings(g)?;
    let by_id: HashMap<&str, &GNode> = g.nodes.iter().map(|n| (n.id.as_str(), n)).collect();
    let all_kinds: Vec<&str> = NODE_CATALOG.iter().map(|(k, _, _)| *k).collect();
    for n in &g.nodes {
        check_ec_graph_wires(n)?;
        studio::validate(n).and_then(|_|finishing::validate(n)).map_err(|e| format!("node '{}': {e}", n.id))?;
        if n.kind == "poisson_patch" { poisson_patch::validate(n).map_err(|e|format!("node '{}': {e}",n.id))?; }
        if n.kind == "projective_roto_matte" { projective_roto::validate(n).map_err(|e|format!("node '{}': {e}",n.id))?; }
        if n.kind == "multi_plane_roto_matte" { projective_roto::joint::validate(n).map_err(|e|format!("node '{}': {e}",n.id))?; }
        if n.kind == "tracked_plate_insert" {projective_roto::joint::insert::validate(n).map_err(|e|format!("node '{}': {e}",n.id))?;}
        if n.kind == "closed_form_matte" { closed_form_matte::validate(n).map_err(|e|format!("node '{}': {e}",n.id))?; }
        if n.kind == "edge_extend" { edge_extend::validate(n).map_err(|e| format!("node '{}': {e}", n.id))?; }
        if n.kind == "alpha_composite" { alpha_composite::validate(n).map_err(|e| format!("node '{}': {e}", n.id))?; }
        if n.kind == "depth_merge" { depth_merge::validate(n).map_err(|e| format!("node '{}': {e}", n.id))?; }
        if n.kind == "volume_scatter" { volume_scatter::validate(n).map_err(|e| format!("node '{}': {e}", n.id))?; }
        if n.kind == "atmosphere" {
            atmosphere::Settings::read(&n.params, 0.).map_err(|e| format!("node '{}': {e}", n.id))?;
        }
        if n.kind == "input" && !n.inputs.is_empty() { return Err(format!("node '{}': input cannot have dependencies", n.id)); }
        if !known_kind(&n.kind) {
            return Err(format!("node '{}': unknown type '{}', one of [{}]", n.id, n.kind, all_kinds.join(", ")));
        }
        if n.kind == "exposure" {
            if n.id != g.output { return Err(format!("node '{}': exposure must be the output", n.id)); }
            exposure(&n.params, 0.)?;
        }
        if n.kind == "blend" {
            let mode = str_param(&n.params, "mode", "normal");
            if !crate::render::BLEND_MODES.contains(&mode) { return Err(format!("node '{}': unknown blend mode '{mode}'", n.id)); }
            if !matches!(str_param(&n.params, "space", "linear"), "linear" | "native") { return Err(format!("node '{}': invalid blend space", n.id)); }
        }
        if n.kind == "mask_apply" && !matches!(str_param(&n.params, "channel", "auto"), "auto" | "alpha" | "luma" | "red" | "green" | "blue") {
            return Err(format!("node '{}': invalid mask channel", n.id));
        }
        if n.kind == "effect" && n.params.get("effect_kind").and_then(|x| x.as_str()).is_none() {
            return Err(format!("node '{}' (type effect): needs params.effect_kind (the existing effect name to wrap)", n.id));
        }
        for r in required_inputs(&n.kind) {
            let Some(target) = n.inputs.get(*r) else {
                return Err(format!("node '{}' (type {}): needs input '{}' (wire it from another node's id, or \"{}\" for the untouched frame)", n.id, n.kind, r, SOURCE_FRAME));
            };
            if target != SOURCE_FRAME && target != MASK_CLIP && !by_id.contains_key(target.as_str()) {
                return Err(format!("node '{}': input '{}' points at unknown node '{}'", n.id, r, target));
            }
        }
        // non-required inputs still must point somewhere real if given at all
        for (k, target) in &n.inputs {
            if required_inputs(&n.kind).contains(&k.as_str()) { continue; }
            if target != SOURCE_FRAME && target != MASK_CLIP && !by_id.contains_key(target.as_str()) {
                return Err(format!("node '{}': input '{}' points at unknown node '{}'", n.id, k, target));
            }
        }
    }
    if !by_id.contains_key(g.output.as_str()) {
        return Err(format!("output '{}' is not a node id in this graph", g.output));
    }
    // Kahn's topological sort over real node->node edges (SOURCE_FRAME/MASK_CLIP are not graph edges)
    let mut indeg: HashMap<&str, usize> = g.nodes.iter().map(|n| (n.id.as_str(), 0usize)).collect();
    let mut edges: HashMap<&str, Vec<&str>> = HashMap::new();
    for n in &g.nodes {
        for dep in n.inputs.values() {
            if dep != SOURCE_FRAME && dep != MASK_CLIP {
                *indeg.get_mut(n.id.as_str()).unwrap() += 1;
                edges.entry(dep.as_str()).or_default().push(n.id.as_str());
            }
        }
    }
    let mut queue: Vec<&str> = indeg.iter().filter(|(_, &d)| d == 0).map(|(k, _)| *k).collect();
    queue.sort_unstable();
    let mut order = Vec::new();
    let mut idx = 0;
    while idx < queue.len() {
        let cur = queue[idx];
        idx += 1;
        order.push(cur.to_string());
        if let Some(next) = edges.get(cur) {
            let mut next = next.clone();
            next.sort_unstable();
            for nx in next {
                let d = indeg.get_mut(nx).unwrap();
                *d -= 1;
                if *d == 0 { queue.push(nx); }
            }
        }
    }
    if order.len() != g.nodes.len() {
        let mut stuck: Vec<&str> = indeg.iter().filter(|(_, &d)| d > 0).map(|(k, _)| *k).collect();
        stuck.sort_unstable();
        return Err(format!("cycle detected among nodes: {}", stuck.join(", ")));
    }
    Ok(order)
}

// ---------- scalar/number reading: a node param is a literal number OR a full keyframe Prop (base/keys/expr JSON) ----------
pub fn value_to_prop(v: &Value) -> Result<Prop, String> {
    if let Some(n) = v.as_f64() {
        if !n.is_finite() { return Err("numeric param must be finite".into()); }
        return Ok(Prop::new(n));
    }
    if v.is_object() {
        return serde_json::from_value::<Prop>(v.clone()).map_err(|e| format!("param is not a number or a keyframe Prop object: {e}"));
    }
    Err("param must be a number or a keyframe Prop object ({\"base\":...,\"keys\":[...],\"expr\":[...]})".into())
}
fn num(params_obj: &Value, key: &str, default: f64, t: f64) -> Result<f64, String> {
    match params_obj.get(key) {
        None => Ok(default),
        Some(v) if v.is_null() => Ok(default),
        Some(v) => Ok(value_to_prop(v)?.at(t)),
    }
}
fn arr3(params_obj: &Value, key: &str, default: [f64; 3], t: f64) -> Result<[f32; 3], String> {
    match params_obj.get(key).and_then(|v| v.as_array()) {
        None => Ok([default[0] as f32, default[1] as f32, default[2] as f32]),
        Some(a) => {
            let mut out = [default[0] as f32, default[1] as f32, default[2] as f32];
            for (i, slot) in out.iter_mut().enumerate() {
                if let Some(v) = a.get(i) { *slot = value_to_prop(v)?.at(t) as f32; }
            }
            Ok(out)
        }
    }
}
fn str_param<'a>(params_obj: &'a Value, key: &str, default: &'a str) -> &'a str {
    params_obj.get(key).and_then(|v| v.as_str()).unwrap_or(default)
}

// ---------- tiny shared pixel helpers (kept local to this module; effects2.rs's own are private to it) ----------
pub(crate) fn luma(c: &[f32]) -> f32 { 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2] }
fn clone_frame(f:&Frame)->Frame { f.clone_using_pool() }
fn blend_frame(mix: f64, orig: &Frame, out: &mut Frame) {
    let k = mix.clamp(0.0, 1.0) as f32;
    if crate::quality::v10() {
        if k == 1. { return; }
        let encoded = crate::quality::encoded();
        for (d, s) in out.d.chunks_exact_mut(4).zip(orig.d.chunks_exact(4)) {
            composite::mix(d, s, k, encoded);
        }
        return;
    }
    if k >= 0.999 { return; }
    for i in 0..orig.d.len() { out.d[i] = orig.d[i] + (out.d[i] - orig.d[i]) * k; }
}

// ---------- generators ----------
fn gen_solid(w: usize, h: usize, params: &Value, t: f64) -> Result<Frame, String> {
    let c = arr3(params, "color", [1.0, 1.0, 1.0], t)?;
    let alpha = match params.get("color").and_then(|v| v.as_array()).and_then(|a| a.get(3)) {
        Some(v) => value_to_prop(v)?.at(t) as f32,
        None => 1.0,
    };
    let mut f = Frame::new(w, h);
    for i in 0..w * h { f.d[i * 4] = c[0]; f.d[i * 4 + 1] = c[1]; f.d[i * 4 + 2] = c[2]; f.d[i * 4 + 3] = alpha; }
    Ok(f)
}
mod gradient;
use gradient::gen_gradient;

fn gen_shape(w: usize, h: usize, params: &Value, t: f64) -> Result<Frame, String> {
    let shape = str_param(params, "shape", "circle").to_string();
    let (cx, cy) = (num(params, "cx", 0.5, t)? as f32 * w as f32, num(params, "cy", 0.5, t)? as f32 * h as f32);
    let md = w.min(h) as f32;
    let current = crate::quality::v10();
    let feather = (num(params, "feather", 0.05, t)? as f32 * md).max(if current { 0.5 } else { 0.01 });
    let offset = if current { 0.5 } else { 0. };
    let (cx, cy) = (cx - offset, cy - offset);
    let col = arr3(params, "color", [1.0, 1.0, 1.0], t)?;
    let mut f = Frame::new(w, h);
    match shape.as_str() {
        "circle" => {
            let r = num(params, "radius", 0.25, t)? as f32 * md;
            for y in 0..h { for x in 0..w {
                let d = (((x as f32 - cx).powi(2) + (y as f32 - cy).powi(2)).sqrt() - r) / feather;
                let a = (0.5 - d * 0.5).clamp(0.0, 1.0);
                let i = (y * w + x) * 4;
                f.d[i] = col[0]; f.d[i + 1] = col[1]; f.d[i + 2] = col[2]; f.d[i + 3] = a;
            } }
        }
        "rect" => {
            let (hw, hh) = (num(params, "w", 0.5, t)? as f32 * w as f32 * 0.5, num(params, "h", 0.5, t)? as f32 * h as f32 * 0.5);
            for y in 0..h { for x in 0..w {
                let dx = (x as f32 - cx).abs() - hw; let dy = (y as f32 - cy).abs() - hh;
                let d = dx.max(dy) / feather;
                let a = (0.5 - d * 0.5).clamp(0.0, 1.0);
                let i = (y * w + x) * 4;
                f.d[i] = col[0]; f.d[i + 1] = col[1]; f.d[i + 2] = col[2]; f.d[i + 3] = a;
            } }
        }
        other => return Err(format!("shape: 'shape' must be 'circle' or 'rect', got '{other}'")),
    }
    Ok(f)
}

// ---------- composite ----------
/// A full frame or a contiguous stripe. Color and coverage math is shared.
#[derive(Clone,Copy)]
struct PictureView<'a>{w:usize,h:usize,d:&'a [f32]}
impl<'a> From<&'a Frame> for PictureView<'a>{
    fn from(f:&'a Frame)->Self{Self{w:f.w,h:f.h,d:&f.d}}
}
impl PictureView<'_>{
    fn owned(self)->Frame{Frame::copy_using_pool(self.w,self.h,self.d)}
}
fn blend(mut out: Frame, b: PictureView<'_>, params: &Value, t: f64) -> Result<Frame, String> {
    if out.w != b.w || out.h != b.h { return Err(format!("blend: size mismatch {}x{} vs {}x{}", out.w, out.h, b.w, b.h)); }
    let mode = str_param(params, "mode", "normal").to_string();
    let opacity = num(params, "opacity", 1.0, t)?.clamp(0.0, 1.0) as f32;
    if crate::quality::v10() {
        let encoded = crate::quality::encoded() && str_param(params, "space", "linear") == "linear";
        let m = composite::mode_id(&mode);
        for (d, s) in out.d.chunks_exact_mut(4).zip(b.d.chunks_exact(4)) {
            for j in 0..3 { d[j] *= d[3]; }
            composite::over(d, s, s[3] * opacity, m, encoded);
        }
        crate::render::unpremultiply(&mut out);
        return Ok(out);
    }
    let f = |x: f32, y: f32| -> f32 { match mode.as_str() {
        "add" => (x + y).min(1.0),
        "screen" => 1.0 - (1.0 - x) * (1.0 - y),
        "multiply" => x * y,
        "overlay" => if x < 0.5 { 2.0 * x * y } else { 1.0 - 2.0 * (1.0 - x) * (1.0 - y) },
        "difference" => (x - y).abs(),
        _ => y,
    } };
    for i in 0..out.w * out.h {
        let bo = b.d[i * 4 + 3];
        for j in 0..3 {
            let composed = f(out.d[i * 4 + j], b.d[i * 4 + j]);
            out.d[i * 4 + j] = out.d[i * 4 + j] + (composed - out.d[i * 4 + j]) * opacity * bo;
        }
        out.d[i * 4 + 3] = (out.d[i * 4 + 3] + bo * opacity).min(1.0);
    }
    Ok(out)
}
fn mask_apply(mut out: Frame, mask: PictureView<'_>, params: &Value, t: f64) -> Result<Frame, String> {
    if out.w != mask.w || out.h != mask.h { return Err(format!("mask_apply: size mismatch {}x{} vs {}x{}", out.w, out.h, mask.w, mask.h)); }
    let invert = num(params, "invert", 0., t)? > 0.5;
    let channel = str_param(params, "channel", "auto");
    let current = crate::quality::v10();
    let alpha_only = channel == "auto" && current
        && mask.d.chunks_exact(4).all(|p| p[3] == 0. || p[..3] == [0.; 3]);
    for i in 0..out.w * out.h {
        let m3 = [mask.d[i * 4], mask.d[i * 4 + 1], mask.d[i * 4 + 2]];
        let m = mask.d[i * 4 + 3] * match channel {
            "alpha" => 1., "red" => m3[0], "green" => m3[1], "blue" => m3[2],
            "auto" if alpha_only || (!current && m3 == [0.; 3]) => 1.,
            _ => luma(&m3),
        };
        let m = if invert { 1.0 - m } else { m };
        out.d[i * 4 + 3] *= m.clamp(0.0, 1.0);
    }
    Ok(out)
}

// ---------- particles node: reuses crate::particles' existing deterministic emitter wholesale ----------
fn particles_emitter(params_obj: &Value, t: f64) -> Result<crate::particles::Emitter, String> {
    let mut base = match params_obj.get("preset").and_then(|v| v.as_str()) {
        Some(name) => (if crate::quality::v10() { crate::particles::preset(name) } else { crate::particles::legacy_preset(name) }).map_err(|e| format!("particles: {e}"))?,
        None => Value::Object(Default::default()),
    };
    if let (Some(obj), Some(m)) = (params_obj.as_object(), base.as_object_mut()) {
        for (k, v) in obj {
            if k == "preset" || k == "fps" { continue; }
            let resolved = if v.is_number() || v.is_object() {
                let f = value_to_prop(v)?.at(t);
                // integral values (e.g. `seed`, which is u64 on Emitter) must round-trip as a JSON integer, not 7.0
                if f.is_finite() && f.fract() == 0.0 && f >= 0.0 && f < (u64::MAX as f64) { Value::from(f as u64) } else { Value::from(f) }
            } else { v.clone() };
            m.insert(k.clone(), resolved);
        }
    }
    serde_json::from_value(base).map_err(|e| format!("particles: {e}"))
}

// ---------- node params -> (Params, strings) for the "effect" node ----------
fn effect_args(params_obj: &Value) -> Result<(Params, BTreeMap<String, String>), String> {
    let mut props: Params = BTreeMap::new();
    let mut strings: BTreeMap<String, String> = BTreeMap::new();
    if let Some(obj) = params_obj.as_object() {
        for (k, v) in obj {
            if k == "effect_kind" { continue; }
            match v {
                Value::String(s) => { strings.insert(k.clone(), s.clone()); }
                Value::Number(_) => { props.insert(k.clone(), value_to_prop(v)?); }
                Value::Object(_) => { props.insert(k.clone(), value_to_prop(v)?); }
                Value::Bool(b) => { props.insert(k.clone(), Prop::new(if *b { 1.0 } else { 0.0 })); }
                _ => return Err(format!("effect node param '{k}' must be a string, number, bool, or keyframe Prop object")),
            }
        }
    }
    Ok((props, strings))
}

fn exposure(params: &Value, t: f64) -> Result<Vec<(f64, f64)>, String> {
    let samples = num(params, "samples", 8., t)?;
    let duration = num(params, "duration", 1. / 60., t)?;
    let phase = num(params, "phase", -0.5, t)?;
    if !(2.0..=64.).contains(&samples) || samples.fract() != 0. {
        return Err("exposure samples must be an integer 2..64".into());
    }
    if !duration.is_finite() || duration < 0. || !(duration * phase).is_finite() {
        return Err("exposure needs a finite nonnegative duration and finite phase".into());
    }
    let curve = crate::shutter::parse_curve(str_param(params, "curve", "box"), params.get("curve_points"))?;
    Ok(crate::shutter::weighted_midpoints(duration * phase, duration, samples as usize, &curve))
}

/// Compile the live subgraph and count edges, including repeated uses of
/// the same buffer by one node. Dead branches never allocate frame storage.
pub fn interpret(g: &Graph, order: &[String], source: &Frame, mask_clip: Option<&Frame>, t: f64, seed: u64) -> Result<Frame, String> {
    program::Program::compile(g, order)?.render(source, mask_clip, t, seed, program::Clock::Local)
}

fn render_plan(g: &program::Program, source: &Frame, mask_clip: Option<&Frame>, time: f64, seed: u64, clock: program::Clock<'_>) -> Result<Frame, String> {

    let t = clock.at(time)?;
    let mut fitted_sample=None;
    let mut insert_texture=None;
    for n in g.plan.iter().filter(|n|projective_roto::has_bound(n)){
        let params=match &clock{
            program::Clock::Effect(p)|program::Clock::Bound(p,_)=>*p,
            _=>return Err("projective roto fitted source contract needs its actual clip host, not a standalone graph".into()),
        };
        let (sampled,index)=crate::ec_bridge::projective_roto_bound_clock(params,&n.params,time)?;
        fitted_sample=Some(sampled);
        if n.kind=="tracked_plate_insert" {insert_texture=Some(crate::ec_bridge::tracked_insert_texture(params,&n.params,index)?);}
    }
    if mask_clip.is_some_and(|m| (m.w, m.h) != (source.w,source.h)) { return Err("mask clip size mismatch".into()); }
    let external = match &clock { program::Clock::Bound(_, frames) => Some(*frames), _ => None };
    // Shared render/admission decision. Full-domain kernels are never
    // invoked on a cropped canvas, and a failed tile cannot retry larger.
    if let Some(rows)=g.tile_rows(source.w,source.h){
        return tiles::render(g,source,mask_clip,external,t,rows);
    }
    if let Some(plan)=islands::plan(g,source.w,source.h,g.live_frames()){
        return islands::render(g,&plan,source,mask_clip,external,t,fitted_sample,insert_texture.as_ref(),seed);
    }
    let evaluate = |time| evaluate(&g.plan, g.uses.iter().map(|(k,v)| (k.as_str(), *v)).collect(), &g.output, source, mask_clip, external, time, fitted_sample, insert_texture.as_ref(), seed, true);
    let Some(last) = g.plan.last().filter(|n| n.kind == "exposure") else { return evaluate(t); };
    let samples = exposure(&last.params, t)?;
    integrate_exposure(source.w,source.h,crate::quality::encoded(),&samples,time,&clock,
        g.repeatable_at_same_clock(),evaluate)
}

/// Shutter integration preserves every authored weight and the exact order
/// of f32 arithmetic. A zero shutter, held graph clock or clamped transition
/// can map several adjacent samples to exactly the same clock. For audited
/// deterministic graphs reuse only the preceding immutable result, with
/// source/bindings, seed, quality and fitted clock fixed by this invocation.
/// Recycle it BEFORE evaluating a different time: the existing one-output
/// plus shutter accumulator workspace estimate does not grow.
fn integrate_exposure(w:usize,h:usize,encoded:bool,samples:&[(f64,f64)],time:f64,
    clock:&program::Clock<'_>,reuse_equal:bool,mut evaluate:impl FnMut(f64)->Result<Frame,String>)->Result<Frame,String>{
    let mut acc=Frame::new(w,h);
    let mut previous:Option<(u64,Frame)>=None;
    for &(dt,weight) in samples{
        if weight==0.{continue;}
        crate::guard::check();
        // The shutter remains in seconds even for a duration-independent cut.
        let t=clock.at(time+dt)?;
        let key=t.to_bits();
        if !reuse_equal || !previous.as_ref().is_some_and(|(k,_)|*k==key){
            if let Some((_,frame))=previous.take(){crate::effects::recycle(frame.d);}
            previous=Some((key,evaluate(t)?));
        }
        let frame=&previous.as_ref().expect("evaluated shutter sample").1;
        for (dst,p) in acc.d.chunks_exact_mut(4).zip(frame.d.chunks_exact(4)){
            let a=weight as f32*p[3];
            for j in 0..3{dst[j]+=composite::decode(p[j],encoded)*a;}
            dst[3]+=a;
        }
        if !reuse_equal{
            if let Some((_,frame))=previous.take(){crate::effects::recycle(frame.d);}
        }
    }
    if let Some((_,frame))=previous.take(){crate::effects::recycle(frame.d);}
    for p in acc.d.chunks_exact_mut(4){
        if p[3]>0.{for j in 0..3{p[j]=composite::encode(p[j]/p[3],encoded);}p[3]=p[3].min(1.);}
    }
    Ok(acc)
}

fn evaluate<'a>(plan: &'a [GNode], mut uses: HashMap<&'a str, usize>, output: &str,
    source: &Frame, mask_clip: Option<&Frame>, external: Option<&inputs::Pictures>, t: f64, fitted_sample: Option<f64>, insert_texture:Option<&Frame>, seed: u64, reuse_last_use: bool) -> Result<Frame, String> {
    let mut bufs: HashMap<&str, Frame> = HashMap::new();
    for n in plan {
        if let Some(frame)=evaluate_node(n,&mut uses,&mut bufs,output,source,mask_clip,external,t,fitted_sample,insert_texture,seed,reuse_last_use)? {
            return Ok(frame);
        }
    }
    bufs.remove(output).ok_or_else(||format!("output node '{output}' did not run"))
}

/// Shared original full-frame instruction, including every solver and
/// fitted host clock. Mixed stripe execution never duplicates these kernels.
fn evaluate_node<'a>(n:&'a GNode,uses:&mut HashMap<&'a str,usize>,bufs:&mut HashMap<&'a str,Frame>,output:&str,
    source:&Frame,mask_clip:Option<&Frame>,external:Option<&inputs::Pictures>,t:f64,fitted_sample:Option<f64>,insert_texture:Option<&Frame>,seed:u64,reuse_last_use:bool)
    ->Result<Option<Frame>,String>{
    crate::guard::check();
    if n.kind == "input" {
        let src = external.and_then(|m|m.get(&n.id)).ok_or_else(||format!("unbound graph input '{}'", n.id))?;
        if n.id == output { return Ok(Some(clone_frame(src))); }
        return Ok(None);
    }
    let target = |key: &str| n.inputs.get(key).map(String::as_str)
        .ok_or_else(|| format!("node '{}': missing input '{key}'", n.id));
    // Only a graph-owned picture with exactly one remaining edge may
    // become the next output. External pictures are borrowed, and an
    // input used by both ports (or a later fan-out) has >1 edges.
    let reusable = match n.kind.as_str() {
        "blend" => Some("a"),
        "alpha_composite" => Some("backdrop"),
        "mask_apply" => Some("source"),
        _ => None,
    }.filter(|_| reuse_last_use).and_then(|port| target(port).ok())
        .filter(|id| uses.get(*id) == Some(&1))
        .and_then(|id| bufs.remove(id));
    let get_input = |key: &str| -> Result<&Frame, String> {
        let id = target(key)?;
        match id {
            SOURCE_FRAME => Ok(source),
            MASK_CLIP => mask_clip.ok_or_else(|| format!("node '{}': no mask_clip_id set", n.id)),
            _ => bufs.get(id).or_else(|| external?.get(id).map(|v|v.as_ref())).ok_or_else(|| format!("node '{}': input '{id}' not computed", n.id)),
        }
    };
    let out = match n.kind.as_str() {
        "atmosphere" => atmosphere::Settings::read(&n.params,t)?.apply(get_input("source")?,t),
        "qualifier" => finishing::qualify(get_input("source")?, &n.params, t)?,
        "grade" => finishing::grade(get_input("source")?, n.inputs.contains_key("mask").then(|| get_input("mask")).transpose()?, &n.params,t)?,
        "mix" => studio::mix(get_input("a")?, get_input("b")?, n.inputs.contains_key("map").then(|| get_input("map")).transpose()?, &n.params, t)?,
        "field" => studio::field(source.w, source.h, &n.params, t)?,
        "displace" => spatial::displace(get_input("source")?, get_input("map")?, &n.params, t)?,
        "affine" | "repeater" => spatial::instances(get_input("source")?, n, t)?,
        "tracked_plate_insert" => {
            let texture=insert_texture.ok_or("plate insert requires actual owning timeline graph texture")?;
            projective_roto::joint::insert::apply(get_input("source")?,&n.params,fitted_sample.ok_or("plate insert lacks exact fitted source frame")?,texture)?
        },
        "multi_plane_roto_matte" => projective_roto::joint::apply(get_input("source")?,&n.params,fitted_sample.ok_or("multi-plane roto lacks exact fitted source frame")?)?,
        "multi_backing_extract" => {
            let mut training=vec![(get_input("capture0")?,get_input("backing0")?),(get_input("capture1")?,get_input("backing1")?)];
            if n.inputs.contains_key("capture2"){training.push((get_input("capture2")?,get_input("backing2")?));}
            multi_backing::apply(&training,(get_input("heldout_capture")?,get_input("heldout_backing")?),n.inputs.contains_key("target").then(||get_input("target")).transpose()?,&n.params)?
        },
        "poisson_patch" => poisson_patch::apply(get_input("source")?,get_input("donor")?,get_input("region")?,&n.params)?,
        "projective_roto_matte" => {
            let sample=if projective_roto::has_bound(n){fitted_sample.ok_or("projective roto fitted source lacks its exact host frame")?}else{t};
            projective_roto::apply(get_input("source")?,&n.params,sample)?
        },
        "closed_form_matte" => closed_form_matte::apply(get_input("source")?,get_input("trimap")?,n.inputs.contains_key("background").then(||get_input("background")).transpose()?,&n.params)?,
        "edge_extend" => edge_extend::apply(get_input("source")?, &n.params)?,
        "depth_merge" => depth_merge::apply(get_input("a")?, get_input("b")?, get_input("depth_a")?, get_input("depth_b")?, &n.params, t)?,
        "volume_scatter" => volume_scatter::apply(get_input("source")?, get_input("depth")?, if n.inputs.contains_key("density") { Some(get_input("density")?) } else { None }, &n.params, t)?,
        "bloom" => bloom::apply(get_input("source")?, &n.params, t)?,
        "transform" => {
            let scale = num(&n.params, "scale", 1., t)?;
            let rotation = num(&n.params, "rotation", 0., t)?;
            let x = num(&n.params, "x", 0., t)?;
            let y = num(&n.params, "y", 0., t)?;
            if scale <= 0. || ![scale, rotation, x, y].iter().all(|v| v.is_finite()) {
                return Err(format!("node '{}': transform needs finite values and positive scale", n.id));
            }
            crate::render::transform(get_input("source")?, scale, rotation, x, y)
        }
        "effect" | "exposure" => {
            let dep = target("source")?;
            let mut fr = if uses.get(dep) == Some(&1) && bufs.contains_key(dep) {
                bufs.remove(dep).unwrap()
            } else { clone_frame(get_input("source")?) };
            if n.kind == "exposure" { return Ok(Some(fr)); }
            let kind = n.params.get("effect_kind").and_then(|x| x.as_str()).unwrap_or("");
            let (props, strings) = effect_args(&n.params)?;
            crate::effects::apply(kind, &props, &strings, &mut fr, t, seed).map_err(|e| format!("node '{}' (effect {kind}): {e}", n.id))?;
            fr
        }
        "solid" => gen_solid(source.w, source.h, &n.params, t)?,
        "gradient" => gen_gradient(source.w, source.h, &n.params, t)?,
        "shape" => gen_shape(source.w, source.h, &n.params, t)?,
        "blend" => {
            let b = get_input("b")?;
            let a = match reusable { Some(frame) => frame, None => clone_frame(get_input("a")?) };
            blend(a, b.into(), &n.params, t)?
        }
        "alpha_composite" => {
            let src = get_input("source")?;
            let dst = match reusable { Some(frame) => frame, None => clone_frame(get_input("backdrop")?) };
            alpha_composite::apply(dst, src, &n.params, t)?
        }
        "mask_apply" => {
            let m = get_input("mask")?;
            let s = match reusable { Some(frame) => frame, None => clone_frame(get_input("source")?) };
            mask_apply(s, m.into(), &n.params, t)?
        }
        "mask_clip" => mask_clip.map(clone_frame).ok_or_else(|| format!("node '{}' (mask_clip): no strings.mask_clip_id set on this add_vfx_graph call", n.id))?,
        "particles" => {
            let _particle_scope=crate::particles::MaskScope::enter();
            let emitter = particles_emitter(&n.params, t).map_err(|e| format!("node '{}': {e}", n.id))?;
            let mut buf = Frame::new(source.w, source.h);
            let fps = num(&n.params, "fps", 25.0, t)?.max(1.0);
            let use_mask = n.inputs.contains_key("mask") && emitter.shape == "layer";
            if use_mask {
                let mask_frame = get_input("mask")?;
                let alpha: Vec<f32> = (0..mask_frame.w * mask_frame.h).map(|i| mask_frame.d[i * 4 + 3]).collect();
                crate::particles::set_emit_mask(Some((mask_frame.w, mask_frame.h, std::sync::Arc::new(alpha))), emitter.emit_edge);
            }
            crate::particles::render_fps(&emitter, &mut buf, t, fps);
            if use_mask { crate::particles::set_emit_mask(None, false); }
            buf
        }
        other => return Err(format!("node '{}': unknown type '{}'", n.id, other)),
    };
    for dep in n.inputs.values() {
        let remaining = uses.get_mut(dep.as_str()).unwrap();
        *remaining -= 1;
        if *remaining == 0 {
            if let Some(frame) = bufs.remove(dep.as_str()) { crate::effects::recycle(frame.d); }
        }
    }
    bufs.insert(n.id.as_str(), out);
    Ok(None)
}

/// Parse + validate + interpret, in one call (the normal, non-driven entry point).
pub fn run_graph(graph_json: &str, source: &Frame, mask_clip: Option<&Frame>, t: f64, seed: u64) -> Result<Frame, String> {
    program::cached(graph_json, false)?.render(source, mask_clip, t, seed, program::Clock::Local)
}

/// The `vfx_graph` effect kind's normal (non-driven, no mask_clip) entry point -- called from effects::apply.
pub fn apply_effect(params: &Params, strings: &BTreeMap<String, String>, f: &mut Frame, t: f64, seed: u64) -> Result<(), String> {
    closed_form_matte::validate_wrapper(strings)?;
    projective_roto::validate_wrapper(strings)?;
    projective_roto::joint::validate_controls(params,strings)?;
    poisson_patch::validate_wrapper(strings)?;
    multi_backing::validate_effect(params,strings)?;
    let graph_json = strings.get("graph").ok_or("vfx_graph: strings.graph (the node graph JSON) is required")?;
    let mix = params.get("mix").map(|p| p.at(t)).unwrap_or(1.0);
    if mix <= 0.0 { return Ok(()); }
    let mut out = program::cached(graph_json, false)?.render(f, None, t, seed, program::Clock::Effect(params))?;
    blend_frame(mix, f, &mut out);
    f.d = out.d;
    Ok(())
}

/// The render pipeline provides an associated clip. Graph nodes consume straight RGBA.
pub(crate) fn try_apply_driven(e: &crate::model::Effect, f: &mut Frame, mask_src: &Frame, t: f64, seed: u64) -> Result<(),String> {
    closed_form_matte::validate_wrapper(&e.strings)?;
    projective_roto::validate_wrapper(&e.strings)?;
    projective_roto::joint::validate_controls(&e.params,&e.strings)?;
    poisson_patch::validate_wrapper(&e.strings)?;
    multi_backing::validate_effect(&e.params,&e.strings)?;
    let graph_json = e.strings.get("graph").ok_or("vfx_graph needs strings.graph")?;
    let mix = e.params.get("mix").map(|p| p.at(t)).unwrap_or(1.0);
    if mix <= 0.0 { return Ok(()); }
    let mut straight;
    let mask = if crate::quality::v10() {
        straight = clone_frame(mask_src);
        crate::render::unpremultiply(&mut straight);
        &straight
    } else { mask_src };
    let mut out = program::cached(graph_json, false)?.render(f, Some(mask), t, seed, program::Clock::Effect(&e.params))?;
    blend_frame(mix, f, &mut out);
    f.d = out.d;
    Ok(())
}

pub fn apply_driven(e: &crate::model::Effect, f: &mut Frame, mask_src: &Frame, t: f64, seed: u64) {
    let _ = try_apply_driven(e, f, mask_src, t, seed);
}

/// Compact node catalog text for vfx_graph_describe (kept out of director_profile's own tool-description budget --
/// this is a separate tool's payload, not a tool description).
pub fn describe_catalog() -> String {
    let mut s = String::new();
    for (name, desc, req) in NODE_CATALOG {
        s.push_str(&format!("{name} (inputs: {}): {desc}\n", if req.is_empty() { "none".to_string() } else { req.join(", ") }));
    }
    s.push_str("\nUnless a node declares a stricter contract, numeric node params accept a literal number OR a full keyframe Prop object ({\"base\":n,\"keys\":[{\"t\":s,\"v\":n,\"ease\":\"...\"}],\"expr\":[...]})\n");
    s.push_str("-- the same keyframe system every other Kimo effect param uses, including its expr ops (sin/wiggle/noise_impulse/spring/...) for non-keyframe-driven motion. volume_scatter accepts explicit keyframes but no expressions; light.samples must be a static integer.\n");
    s.push_str("Clip effects use local seconds. For add_transition kind vfx_graph, use __from__ and __to__ with eased graph time 0..1. Exposure duration stays in seconds. External frames stay fixed. Blend modes: ");
    s.push_str(&crate::render::BLEND_MODES.join(", "));
    s
}


#[cfg(test)]
mod last_use_tests {
    use super::*;
    use serde_json::json;
    use std::sync::Arc;

    fn pattern(seed:u32)->Frame {
        let mut state=seed;
        let mut f=Frame::new(31,17);
        for (i,p) in f.d.chunks_exact_mut(4).enumerate() {
            for j in 0..4 {
                state=state.wrapping_mul(1664525).wrapping_add(1013904223);
                let r=(state>>8) as f32/(1u32<<24) as f32;
                p[j]=if j==3 {match i%11 {0=>0.,1=>1.,_=>r}} else {r*1.8-0.2};
            }
        }
        f
    }
    fn bits(f:&Frame)->Vec<u32> {f.d.iter().map(|x|x.to_bits()).collect()}

    #[test]
    fn owned_graph_blend_and_matte_match_copy_oracle_through_aliases() {
        let source=pattern(1);let mask=pattern(2);let external=Arc::new(pattern(3));
        let pictures=inputs::Pictures::from([("x".into(),external.clone()),("y".into(),external.clone())]);
        let source_bits=bits(&source);let mask_bits=bits(&mask);let external_bits=bits(&external);
        for (current,managed) in [(false,false),(true,false),(true,true)] {
            let _scope=crate::quality::enter_frame(current,source.h,managed,0);
            for mode in crate::render::BLEND_MODES {
                for channel in ["auto","alpha","red","green","blue","luma"] {
                    let g=parse_graph(&json!({"nodes":[
                        {"id":"x","type":"input"},
                        {"id":"y","type":"input"},
                        {"id":"a","type":"solid","params":{"color":[0.6,0.3,0.1,0.7]}},
                        // Both ports of this blend refer to the same internal frame.
                        {"id":"same","type":"blend","inputs":{"a":"a","b":"a"},"params":{"mode":mode,"opacity":0.83}},
                        // same also fans out: the first branch must copy it.
                        {"id":"m1","type":"mask_apply","inputs":{"source":"same","mask":"__mask_clip__"},"params":{"channel":channel}},
                        {"id":"m2","type":"mask_apply","inputs":{"source":"same","mask":"x"},"params":{"channel":channel,"invert":1}},
                        // m1 is uniquely owned: now it may be updated in place.
                        {"id":"join","type":"blend","inputs":{"a":"m1","b":"m2"},"params":{"mode":mode,"opacity":0.67}},
                        {"id":"e1","type":"blend","inputs":{"a":"x","b":"y"},"params":{"mode":mode}},
                        {"id":"s","type":"blend","inputs":{"a":"__frame__","b":"e1"},"params":{"mode":mode,"opacity":0.3}},
                        {"id":"b","type":"blend","inputs":{"a":"join","b":"s"},"params":{"mode":mode}},
                        {"id":"out","type":"mask_apply","inputs":{"source":"b","mask":"y"},"params":{"channel":channel}}
                    ],"output":"out"})).unwrap();
                    // Bound named inputs are normally validated by add_vfx_graph;
                    // the compiled plan below is the actual evaluator topology.
                    let order=validate(&g).unwrap();
                    let plan=program::Program::compile(&g,&order).unwrap();
                    let run=|reuse|evaluate(&plan.plan,plan.uses.iter().map(|(k,v)|(k.as_str(),*v)).collect(),&plan.output,
                        &source,Some(&mask),Some(&pictures),0.,None,None,3,reuse).unwrap();
                    let old=run(false);let new=run(true);
                    assert_eq!(bits(&old),bits(&new),"mode {mode}, channel {channel}, current={current}, managed={managed}");
                    assert_eq!(source_bits,bits(&source));assert_eq!(mask_bits,bits(&mask));assert_eq!(external_bits,bits(&external));
                }
            }
        }
    }
}

#[cfg(test)]
mod exposure_reuse_test;
