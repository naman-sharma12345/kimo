//! kimo's door to the effects vendored from EffectCraft (crate `kimo_ec`, MIT OR Apache-2.0):
//! lists each one in kimo's effect catalogue under a snake_case kind (the effect's name: "Card Dance" -> card_dance),
//! maps kimo's numeric params onto its parameters, and runs it on a layer frame.
//!
//! Parameter mapping (names are the EffectCraft ids in snake_case):
//! - numbers, sliders, angles (degrees), percents (0..100 as in After Effects) and pixels (1080p px; scaled with the
//!   frame in current render quality) keep their units;
//! - checkboxes are 0/1, popups are the 0-based option index (options listed in the description);
//! - points are `<name>_x`, `<name>_y` as fractions of the layer (0.5, 0.5 = centre); 3D points add `<name>_z` in px;
//! - colours are `<name>_r`, `_g`, `_b` (0..1) and `_a` where the colour has alpha.
//! Layer parameters bind another clip by id. Their numeric `<parameter>_stage` selector chooses
//! pre-transform source, masks, or effects and masks. Unbound inputs keep the vendor default.
use crate::effects::{Frame, Params};
use kimo_ec::{ParamUi, Value};
use std::collections::{BTreeSet, HashMap};
use std::sync::OnceLock;

type C = (&'static str, f64, &'static str);
type Entry = (&'static str, &'static str, &'static [C]);

/// How one kimo param feeds one EffectCraft parameter.
#[derive(Clone)]
enum Map { Num, Bool, Enum, PointX, PointY, PointZ, Col(usize) }
/// Stage on a layer wire, not a screen-space composite of the clip.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum LayerStage { Source, Masks, EffectsMasks }

struct LayerBinding { clip: String, stage: Option<LayerStage> }

struct Bridged { spec: &'static kimo_ec::EffectSpec, params: Vec<(String, &'static str, Map)>, layers: Vec<(String, &'static str)> }

fn leak(s: String) -> &'static str { Box::leak(s.into_boxed_str()) }
fn snake(s: &str) -> String {
    let mut o = String::new(); let mut prev_us = true; let ch: Vec<char> = s.chars().collect();
    for (i, &c) in ch.iter().enumerate() {
        // a capital starts a word after a lowercase letter or digit (matchingTolerance), not inside an acronym (HLS, LUT)
        if c.is_ascii_uppercase() && i > 0 && !prev_us && ch[i - 1].is_ascii_lowercase() { o.push('_'); }
        if c.is_ascii_alphanumeric() { o.push(c.to_ascii_lowercase()); prev_us = false; } else if !prev_us { o.push('_'); prev_us = true; }
    }
    o.trim_matches('_').to_string()
}
fn kind_of(name: &str) -> String { snake(&name.replace("4-Color", "Four Color").replace("EXtractoR", "Extractor").replace("IDentifier", "Identifier").replace('&', "and").replace('+', "plus").replace("(", " ").replace(")", " ")).replace("__", "_") }

/// The bridged effects (kind -> effect), skipping any kind kimo already has.
fn table(existing: &BTreeSet<String>) -> &'static (Vec<Entry>, HashMap<&'static str, Bridged>) {
    static T: OnceLock<(Vec<Entry>, HashMap<&'static str, Bridged>)> = OnceLock::new();
    T.get_or_init(|| {
        let (mut cat, mut map) = (vec![], HashMap::new());
        for spec in kimo_ec::registry() {
            let kind = kind_of(spec.name);
            // Driver-only native operators historically weren't in CATALOG2,
            // but their kinds are already reserved by the timeline renderer.
            // Keep the distinct vendor algorithm accessible under a qualified
            // kind; an unbound native operator must never become an EC effect.
            let kind = if crate::layerfx::KINDS.contains(&kind.as_str()) && !existing.contains(&kind) {
                format!("ec_{kind}")
            } else { kind };
            if kind.is_empty() || existing.contains(&kind) || map.contains_key(kind.as_str()) { continue; }
            let kind = leak(kind); let mut ps: Vec<C> = vec![]; let mut mp = vec![]; let mut lys: Vec<(String, &'static str)> = vec![];
            let mut layered = false;
            for p in &spec.params {
                let base = snake(&p.id.replace('/', "_"));
                let range = |ui: &ParamUi| match ui { ParamUi::Slider { min, max, .. } => format!("{min}..{max}"), ParamUi::Percent => "0..100 %".into(), ParamUi::Angle => "degrees".into(), ParamUi::Pixels => "px".into(), _ => String::new() };
                match (&p.ui, &p.default) {
                    (ParamUi::Hidden, _) | (ParamUi::Mask, _) | (ParamUi::Path, _) | (ParamUi::Text, _) | (ParamUi::File { .. }, _) | (ParamUi::Gradient, _) => {}
                    (ParamUi::Layer, _) | (_, Value::Layer(_)) => { layered = true; lys.push((base.clone(), p.id)); }
                    (ParamUi::Popup { options }, v) => { ps.push((leak(base.clone()), v.as_f64(), leak(format!("{}: {}", p.name, options.iter().enumerate().map(|(i, o)| format!("{i} {o}")).collect::<Vec<_>>().join(", "))))); mp.push((base, p.id, Map::Enum)); }
                    (_, Value::Bool(b)) => { ps.push((leak(base.clone()), if *b { 1.0 } else { 0.0 }, leak(format!("{} (0/1)", p.name)))); mp.push((base, p.id, Map::Bool)); }
                    (_, Value::Vec2(v)) => { for (k, m, d) in [("x", Map::PointX, v[0]), ("y", Map::PointY, v[1])] { let n = format!("{base}_{k}"); ps.push((leak(n.clone()), d, leak(format!("{} {k} (0..1 of the layer)", p.name)))); mp.push((n, p.id, m)); } }
                    (_, Value::Vec3(v)) => { for (k, m, d) in [("x", Map::PointX, v[0]), ("y", Map::PointY, v[1]), ("z", Map::PointZ, v[2])] { let n = format!("{base}_{k}"); ps.push((leak(n.clone()), d, leak(format!("{} {k}{}", p.name, if k == "z" { " (px)" } else { " (0..1 of the layer)" })))); mp.push((n, p.id, m)); } }
                    (_, Value::Color(c)) => { for (i, k) in ["r", "g", "b", "a"].iter().enumerate() { if i == 3 && (c[3] - 1.0).abs() < 1e-9 { continue; } let n = format!("{base}_{k}"); ps.push((leak(n.clone()), c[i], leak(format!("{} {k} (0..1)", p.name)))); mp.push((n, p.id, Map::Col(i))); } }
                    (ui, Value::Scalar(v)) => { ps.push((leak(base.clone()), *v, leak(format!("{} {}", p.name, range(ui)).trim().to_string()))); mp.push((base, p.id, Map::Num)); }
                    (_, Value::Enum(e)) => { ps.push((leak(base.clone()), *e as f64, leak(p.name.to_string()))); mp.push((base, p.id, Map::Enum)); }
                    _ => {}
                }
            }
            // kimo param names must be unique per effect
            let mut seen = BTreeSet::new(); let keep: Vec<bool> = ps.iter().map(|c| seen.insert(c.0)).collect();
            let mut ps: Vec<C> = ps.into_iter().zip(&keep).filter(|(_, k)| **k).map(|(c, _)| c).collect(); let mp = mp.into_iter().zip(&keep).filter(|(_, k)| **k).map(|(m, _)| m).collect();
            // Host-owned selectors do not map to ordinary effect parameters. Keeping an
            // "effect default" preserves each vendor routine's own source preference.
            for (name, _) in &lys {
                ps.push((leak(format!("{name}_stage")), -1.0, "Layer stage: -1 effect default, 0 Source, 1 Masks, 2 Effects & Masks (before placement/opacity)"));
            }
            let origin=if spec.id.starts_with("kimo.") {format!("Kimo native {}",spec.category)} else {format!("After Effects {}, from EffectCraft",spec.category)};
            let desc = leak(format!("{} ({origin}){}", spec.name, if layered { format!(". Layer inputs: strings {} = a clip id (default: this layer)", lys.iter().map(|l| l.0.as_str()).collect::<Vec<_>>().join(", ")) } else { String::new() }));
            cat.push((kind, desc, &*Box::leak(ps.into_boxed_slice())));
            map.insert(kind, Bridged { spec, params: mp, layers: lys });
        }
        (cat, map)
    })
}

/// The `strings` keys bridged effect `kind` reads: its layer inputs (clip ids).
pub fn string_keys(kind: &str) -> Vec<String> {
    if kind==crate::ext::flat_exr_aux::CRYPTO_EFFECT {return vec!["selection".into()];}
    let _ = crate::color::catalog3();
    let (_, map)=table(&BTreeSet::new());
    let b=map.get(kind).or_else(|| {
        crate::layerfx::KINDS.contains(&kind).then(|| map.get(format!("ec_{kind}").as_str())).flatten()
    });
    b.map(|b|b.layers.iter().map(|l|l.0.clone()).collect()).unwrap_or_default()
}

/// Whether a timeline effect requests native auxiliary visibility planes.
pub(crate) fn reads_aux(kind: &str) -> bool {
    if kind==crate::ext::flat_exr_aux::CRYPTO_EFFECT {return true;}
    let _ = crate::color::catalog3();
    table(&BTreeSet::new()).1.get(kind).is_some_and(|b| kimo_ec::channel3d::reads_aux(b.spec.id))
}

/// Named layer dependencies of a built-in EC effect. Other string parameters (LUT paths,
/// source labels, etc.) are never treated as clip IDs, even if their values look like one.
pub(crate) fn bound_inputs(e: &crate::model::Effect) -> impl Iterator<Item=(&str, &str)> {
    let _ = crate::color::catalog3();
    let (_, map) = table(&BTreeSet::new());
    resolve_bridge(map,&e.kind,&e.params,&e.strings).into_iter()
        .flat_map(|b| &b.layers)
        .filter_map(|(key, _)| e.strings.get(key).filter(|id| !id.is_empty()).map(|id| (key.as_str(), id.as_str())))
}

/// Catalogue entries for the bridged effects not already named in `existing`.
pub fn catalog(existing: &BTreeSet<String>) -> Vec<Entry> { table(existing).0.clone() }

/// What the renderer is drawing while a clip's effects run: lets bridged effects read other clips and this clip at other times.
#[derive(Clone, Copy)]
struct HostCtx { p: *const crate::model::Project, c: *const crate::model::Clip, t: f64, cache: *const crate::render::Cache, thread: std::thread::ThreadId, depth: usize, exact_source: bool }
// thread-local-ok: HostGuard restores the previous render context when a nested effect finishes or unwinds.
thread_local! { static HOST: std::cell::Cell<Option<HostCtx>> = const { std::cell::Cell::new(None) }; }
/// Restores the previous host context during normal return and unwinding.
/// The guard must never leave `with_host`; even a safe mem::forget on an exported guard would
/// allow later effects to dereference the dead Project/Clip/Cache in the TLS slot.
struct HostGuard(Option<HostCtx>);
impl Drop for HostGuard { fn drop(&mut self) { HOST.with(|h| h.set(self.0)); } }
/// Execute a renderer call with this borrowed clip as its effect host. The private guard cannot
/// be moved, leaked or dropped out of sequence by a caller. All reads stay on this thread.
pub(crate) fn with_host<R>(p: &crate::model::Project, c: &crate::model::Clip, t: f64, cache: &crate::render::Cache, run: impl FnOnce() -> R) -> R {
    with_host_source(p,c,t,cache,false,run)
}
/// Used only after the exact temporal source resolver returned a picture.
/// Its checked sparse frame need not reside in the normal current-time cache.
pub(crate) fn with_host_source<R>(p: &crate::model::Project, c: &crate::model::Clip, t: f64, cache: &crate::render::Cache, exact_source: bool, run: impl FnOnce() -> R) -> R {
    let prev = HOST.with(|h| h.get());
    let ctx = HostCtx { p, c, t, cache, thread: std::thread::current().id(), depth: prev.map_or(0, |h| h.depth.saturating_add(1)), exact_source };
    let _guard = HostGuard(HOST.with(|h| h.replace(Some(ctx))));
    run()
}

/// Mark the current borrowed host after exact source checkout, without
/// increasing host recursion depth or changing the existing source scope.
pub(crate) fn with_exact_host_source<R>(run:impl FnOnce()->R)->R{
    let _guard=HostGuard(HOST.with(|h|{let old=h.get();h.set(old.map(|mut c|{c.exact_source=true;c}));old}));
    run()
}

/// Numeric parameter map belonging to a concrete effect instance, not just its name. A
/// generic VFX node does not own a temporal clip-prefix and must not pretend to have one.
fn effect_index(c: &crate::model::Clip, kind: &str, params: &Params) -> Option<usize> {
    c.effects.iter().position(|e| e.kind == kind && std::ptr::eq(&e.params, params))
}

/// EffectCraft's host services on kimo's renderer. Only the rendering thread may use it (the renderer's caches are not
/// shared across threads): calls from an effect's worker threads get None, as with no host.
struct KHost { aux: Option<crate::scene3d::aux::Pass>, ctx: HostCtx, layers: Vec<LayerBinding>, before: Option<usize>, scale: f64, bridge: &'static Bridged, layer_size: [f64;2], failure: std::sync::Mutex<Option<String>> }
// SAFETY: every method checks it runs on the thread that created the context, inside the renderer's scope (HostGuard).
unsafe impl Sync for KHost {}
impl KHost {
    fn here(&self) -> Option<(&crate::model::Project, &crate::model::Clip, &crate::render::Cache)> {
        if std::thread::current().id() != self.ctx.thread { return None; }
        // SAFETY: the pointers come from references the renderer holds for the whole HostGuard scope, which outlives the effect call.
        unsafe { Some((&*self.ctx.p, &*self.ctx.c, &*self.ctx.cache)) }
    }
    fn fail(&self, message: String) {
        // EffectHost's sampling API uses Option and cannot distinguish absence from errors.
        // Retain actual render failures and propagate them after the vendor call, not as
        // a transparent missing sample.
        if let Ok(mut e) = self.failure.lock() { if e.is_none() { *e = Some(message); } }
    }
    fn layer_sample(&self, id: u64, t: f64, default: LayerStage) -> Option<kimo_ec::LayerPixels> {
        let Some((p, owner, cache)) = self.here() else {
            self.fail("cross-thread layer checkout is unavailable".into());
            return None;
        };
        let binding = self.layers.get(usize::try_from(id).ok()?)?;
        let stage = binding.stage.unwrap_or(default);
        let run = || -> Result<_, String> {
            if !t.is_finite() { return Err("sample time is not finite".into()); }
            if self.ctx.depth >= 8 { return Err("nested layer sampling exceeds the depth limit of 8 (possible layer-reference cycle)".into()); }
            let c = p.find_clip(&binding.clip).ok_or("named layer is not in this composition")?;
            if stage == LayerStage::EffectsMasks && c.id == owner.id {
                return Err("Effects & Masks cannot read its own running effect stack; choose Source or Masks".into());
            }
            crate::guard::check();
            let frame = crate::render::render_ec_layer_sample(p, c, t, stage, cache)?;
            Ok(self.pixels(&frame))
        };
        match run() {
            Ok(px) => Some(px),
            Err(e) => { self.fail(format!("layer '{}' ({stage:?}) at {t}s: {e}", binding.clip)); None }
        }
    }
    fn buf(&self, f: &Frame) -> kimo_ec::Buf { kimo_ec::Buf { img: to_img(f), offset: [0.0, 0.0], scale: self.scale } }
    fn pixels(&self, f: &Frame) -> kimo_ec::LayerPixels { kimo_ec::LayerPixels { buf: self.buf(f), size: [f.w as f64 / self.scale, f.h as f64 / self.scale] } }
}
impl kimo_ec::EffectHost for KHost {
    fn aux(&self) -> Option<std::sync::Arc<kimo_ec::AuxChannels>> { self.aux.as_ref().map(|a| a.data.clone()) }
    fn geometry_coverage_grid(&self) -> Option<u8> { self.aux.as_ref().map(|a| a.ss) }
    fn layer(&self, id: u64, with_effects: bool) -> Option<kimo_ec::LayerPixels> {
        self.layer_at(id, self.ctx.t, with_effects)
    }
    fn layer_at(&self, id: u64, comp_time: f64, with_effects: bool) -> Option<kimo_ec::LayerPixels> {
        self.layer_sample(id, comp_time, if with_effects { LayerStage::EffectsMasks } else { LayerStage::Source })
    }
    fn layer_masks(&self, id: u64) -> Option<kimo_ec::LayerPixels> {
        self.layer_sample(id, self.ctx.t, LayerStage::Masks)
    }
    fn audio(&self, _id: u64, _start: f64, _frames: usize, _rate: u32) -> Option<Vec<f32>> { None }
    fn params_at(&self, layer_time: f64) -> Option<kimo_ec::Params> {
        let (_, c, _) = self.here()?;
        let e = c.effects.get(self.before?)?;
        if !layer_time.is_finite() { return None; }
        crate::guard::check();
        match evaluate_params(self.bridge, &e.params, &e.strings, self.layer_size, layer_time) {
            Ok((params, _)) => Some(params),
            Err(e) => { self.fail(e); None }
        }
    }
    fn param_at(&self, effect_index: usize, id: &str, layer_time: f64) -> Option<Value> {
        let (_, c, _) = self.here()?;
        if self.before != Some(effect_index) || !layer_time.is_finite() { return None; }
        let e = c.effects.get(effect_index)?;
        let def = self.bridge.spec.params.iter().find(|p| p.id == id)?;
        crate::guard::check();
        let mut v = kimo_ec::default_value(def, self.layer_size);
        // Evaluate only the requested parameter (Timewarp integrates up to 50,000 speed
        // samples; creating an entire effect Params map at each sample is unnecessary).
        for (name, key, mapper) in &self.bridge.params {
            if *key == id {
                if let Some(p) = e.params.get(name) {
                    v = mapped_value(mapper, v, p.at(layer_time), self.layer_size);
                }
            }
        }
        let mut layer_index=0u64;
        for (name, key) in &self.bridge.layers {
            if e.strings.get(name).is_some_and(|s| !s.is_empty()) {
                if *key == id { return Some(Value::Layer(Some(layer_index))); }
                layer_index+=1;
            }
        }
        Some(v)
    }
    fn param_is_static(&self, effect_index: usize, id: &str) -> bool {
        let Some((_, c, _)) = self.here() else { return false; };
        if self.before != Some(effect_index) || !self.bridge.spec.params.iter().any(|p| p.id == id) {
            return false;
        }
        let Some(e) = c.effects.get(effect_index) else { return false; };
        self.bridge.params.iter().filter(|(_, key, _)| *key == id)
            .all(|(name, _, _)| e.params.get(name).is_none_or(|p| p.keys.is_empty() && p.expr.is_empty()))
    }
    fn admit_temporal_batch(&self, unique: usize, outputs: usize) -> bool {
        let Some((p,_,_))=self.here() else {return false};
        // EC fetch_with holds the original inputs, resampled working copies,
        // ordered output images (including duplicates), and the common grid.
        // Admission here is for that batch, not a total estimate of every
        // possible effect's scratch memory. Nested calls check live usage again.
        let count=unique.saturating_mul(2).saturating_add(outputs).saturating_add(2);
        let bytes=(p.width as usize).saturating_mul(p.height as usize).saturating_mul(16).saturating_mul(count);
        let m=crate::guard::MemProfile::host();
        let budget=m.budget.min(crate::guard::limits().mem_bytes);
        if bytes> (budget/3).min(budget.saturating_sub(m.live)).min(m.available.unwrap_or(usize::MAX)) {
            self.fail(format!("temporal effect batch of {outputs} picture(s) exceeds memory admission; reduce samples or resolution"));
            false
        } else {true}
    }
    fn self_at(&self, layer_time: f64, effects: usize) -> Option<kimo_ec::Buf> {
        let (p, c, cache) = self.here()?;
        // Nested temporal effects strictly decrease the prefix length, but sample branching can
        // still explode; bound recursive host reads and honor the renderer cancellation token.
        if !(0.0..c.duration).contains(&layer_time) { return None; }
        if self.ctx.depth >= 8 {
            self.fail("nested temporal host sampling exceeds the depth limit of 8".into());
            return None;
        }
        crate::guard::check();
        let Some(before) = self.before else {
            self.fail("temporal host sampling requires an actual timeline effect instance".into());
            return None;
        };
        if matches!(c.source, crate::model::Source::Adjustment) {
            self.fail("temporal self sampling an adjustment-layer backdrop is not supported".into());
            return None;
        }
        let n = effects.min(before);
        match crate::render::render_effect_prefix(p, c, layer_time, n, cache) {
            Ok(f) => Some(self.buf(&f)),
            Err(e) => { self.fail(format!("sample at clip-local {layer_time} seconds: {e}")); None }
        }
    }
}
fn to_img(f: &Frame) -> kimo_ec::Image { crate::guard::reserve(f.d.len().saturating_mul(4)); kimo_ec::Image { width: f.w as u32, height: f.h as u32, data: f.d.chunks_exact(4).map(|c| { let a = c[3].clamp(0.0, 1.0); [c[0] * a, c[1] * a, c[2] * a, a] }).collect() } }

/// EffectCraft has built-in profile IDs for these standard gamuts. The Kimo camera
/// capture gamuts (ARRI WG3, Sony SGamut3/Cine) have no corresponding built-in EC profile.
fn ec_working_space(gamut: usize) -> Option<kimo_ec::color::ColorSpace> {
    use kimo_ec::color::ColorSpace::*;
    match gamut {
        0 => Some(Rec709), 1 => Some(Rec2020), 2 => Some(DisplayP3),
        3 => Some(AcesCg), 4 => Some(Aces2065), _ => None,
    }
}

fn mapped_value(m: &Map, v: Value, x: f64, layer: [f64;2]) -> Value {
    match (m, v) {
        (Map::Num, _) => Value::Scalar(x), (Map::Bool, _) => Value::Bool(x >= 0.5), (Map::Enum, _) => Value::Enum(x.round().max(0.0) as u32),
        (Map::PointX, Value::Vec2(c)) => Value::Vec2([x * layer[0], c[1]]), (Map::PointY, Value::Vec2(c)) => Value::Vec2([c[0], x * layer[1]]),
        (Map::PointX, Value::Vec3(c)) => Value::Vec3([x * layer[0], c[1], c[2]]), (Map::PointY, Value::Vec3(c)) => Value::Vec3([c[0], x * layer[1], c[2]]), (Map::PointZ, Value::Vec3(c)) => Value::Vec3([c[0], c[1], x]),
        (Map::Col(i), Value::Color(mut c)) => { c[*i] = x; Value::Color(c) }
        (_, old) => old,
    }
}

fn evaluate_params(b: &Bridged, params: &Params, strings: &std::collections::BTreeMap<String,String>, layer: [f64;2], t: f64) -> Result<(kimo_ec::Params, Vec<LayerBinding>), String> {
    let mut vals: HashMap<String, Value> = b.spec.params.iter().map(|p| (p.id.to_string(), kimo_ec::default_value(p, layer))).collect();
    for (name, id, m) in &b.params {
        let Some(prop) = params.get(name) else { continue }; let x = prop.at(t);
        let v = vals.entry(id.to_string()).or_insert(Value::Scalar(0.0));
        *v = mapped_value(m, v.clone(), x, layer);
    }
    // layer inputs: a clip id per layer parameter (index into the host's list); none = the effect's own fallback (this layer)
    let mut host_layers = Vec::new();
    for (name, id) in &b.layers {
        let Some(cid) = strings.get(name).filter(|s| !s.is_empty()) else { continue; };
        let selector = format!("{name}_stage");
        let v = params.get(&selector).map_or(-1.0, |p| p.at(t));
        if !(-1.0..=2.0).contains(&v) {
            return Err(format!("{selector} must be -1 (effect default), 0 (Source), 1 (Masks), or 2 (Effects & Masks); got {v}"));
        }
        let stage = match v.round() as i8 { 0 => Some(LayerStage::Source), 1 => Some(LayerStage::Masks), 2 => Some(LayerStage::EffectsMasks), _ => None };
        vals.insert((*id).to_string(), Value::Layer(Some(host_layers.len() as u64)));
        host_layers.push(LayerBinding { clip: cid.clone(), stage });
    }
    Ok((kimo_ec::Params { values: vals }, host_layers))
}

// Compatibility for saved generic EC effects with an unambiguous vendor-only
// parameter/port. Native driver effects still use their prior parameter names
// or hide, including after deletion clears their source. A completely
// unconfigured ambiguous old name now has the safe native no-driver behavior.
fn resolve_bridge<'a>(
    map: &'a HashMap<&'static str, Bridged>,
    kind: &str,
    params: &Params,
    strings: &std::collections::BTreeMap<String,String>,
) -> Option<&'a Bridged> {
    if let Some(b)=map.get(kind) { return Some(b); }
    if !crate::layerfx::KINDS.contains(&kind) || strings.contains_key("hide")
        || crate::layerfx::source_key(kind).is_some_and(|key| strings.contains_key(key)) {
        return None;
    }
    let b=map.get(format!("ec_{kind}").as_str())?;
    let vendor_param = b.params.iter().any(|(k,_,_)| params.contains_key(k));
    let vendor_port = b.layers.iter().any(|(k,_)| strings.contains_key(k) || params.contains_key(&format!("{k}_stage")));
    (vendor_param || vendor_port).then_some(b)
}

// Explicit typed external Cryptomatte selection. Source host identity is
// essential; graph nodes and generic standalone frames may not borrow IDs.
pub(crate) fn apply_crypto(params:&Params,strings:&std::collections::BTreeMap<String,String>,f:&mut Frame)->Result<(),String>{
    let ctx=HOST.with(|h|h.get()).filter(|h|h.thread==std::thread::current().id())
        .ok_or("Cryptomatte selection requires exact timeline host")?;
    // Same scoped HostGuard lifetime as the vendor host path below.
    let (p,c)=unsafe{(&*ctx.p,&*ctx.c)};
    let i=effect_index(c,crate::ext::flat_exr_aux::CRYPTO_EFFECT,params);
    crate::ext::flat_exr_aux::apply_crypto(p,c,i,params,strings,f)
}

/// Bound projective roto is an exact owning effect instance, not a standalone
/// or graph-wrapped RGB operation. Reuse the same scoped host lifetime and
/// pointer identity as other typed checkout consumers.
pub(crate) fn projective_roto_bound_clock(params:&Params,node_params:&serde_json::Value,local:f64)->Result<(f64,usize),String>{
    let ctx=HOST.with(|h|h.get()).filter(|h|h.thread==std::thread::current().id())
        .ok_or("projective roto fitted source contract requires exact timeline host")?;
    // Scoped borrows do not escape HostGuard.
    let(p,c,cache)=unsafe{(&*ctx.p,&*ctx.c,&*ctx.cache)};
    let i=effect_index(c,"vfx_graph",params).ok_or("projective roto fitted source contract requires actual owning graph effect")?;
    crate::vfx_graph::projective_roto::host_frame_clock(p,c,&c.effects[i],node_params,local,cache,ctx.exact_source)
}

/// The tracked plate insert uses the owning effect's registered aux_path
/// (normal external_refs/relocation), and verifies the ACTUAL texture bytes
/// against its explicit typed graph hash before reading any texel.
pub(crate) fn tracked_insert_texture(params:&Params,node_params:&serde_json::Value,index:usize)->Result<Frame,String>{
    let ctx=HOST.with(|h|h.get()).filter(|h|h.thread==std::thread::current().id()).ok_or("plate insert requires owning timeline graph host")?;
    let(p,c)=unsafe{(&*ctx.p,&*ctx.c)};
    let i=effect_index(c,"vfx_graph",params).ok_or("plate insert requires actual owning graph effect")?;
    let path=c.effects[i].strings.get("aux_path").ok_or("plate insert missing registered texture dependency")?;
    crate::vfx_graph::projective_roto::joint::insert::read_host_texture(p,&c.effects[i],path,node_params,index)
}

/// Direct tracked temporal denoise must sample adjacent ordered source
/// prefixes in the same scoped timeline host, never a generic RGB frame.
pub(crate) fn apply_tracked_denoise(params:&Params,strings:&std::collections::BTreeMap<String,String>,f:&mut Frame,lt:f64)->Result<(),String>{
    let ctx=HOST.with(|h|h.get()).filter(|h|h.thread==std::thread::current().id())
        .ok_or("tracked temporal denoise requires exact timeline host")?;
    if ctx.depth>=8{return Err("tracked temporal denoise nested source checkout exceeds depth limit".into());}
    // Scoped pointers live until with_host's HostGuard drops, same as the
    // EffectCraft host's self_at callback. No reference escapes this call.
    let (p,c,cache)=unsafe{(&*ctx.p,&*ctx.c,&*ctx.cache)};
    let i=effect_index(c,crate::tracked_temporal_denoise::KIND,params)
        .ok_or("tracked temporal denoise requires actual ordered clip effect")?;
    crate::tracked_temporal_denoise::apply(p,c,i,params,strings,lt,cache,f)
}

/// Run `kind` when it is a bridged effect.
pub fn apply(kind: &str, params: &Params, strings: &std::collections::BTreeMap<String, String>, f: &mut Frame, t: f64, seed: u64) -> Option<Result<(), String>> {
    let _ = crate::color::catalog3(); // builds the table with kimo's own kinds excluded
    let (_, map) = table(&BTreeSet::new()); let b = resolve_bridge(map,kind,params,strings)?;
    // The bridge runs before the generic native color wrappers in effects::apply. Its host
    // samples also need a consistent declared domain, so don't pretend these wrappers work.
    if strings.contains_key("wrapper_working_gamut") || strings.contains_key("ocio_domain") {
        return Some(Err(format!("effect {kind}: additional color-domain wrappers are not supported for bridged EffectCraft effects; use explicit color_managed stages in the effect stack")));
    }
    let (w, h) = (f.w, f.h); if w == 0 || h == 0 { return Some(Ok(())); }
    let s = crate::quality::px(1.0) as f64; let s = if s > 0.0 && s.is_finite() { s } else { 1.0 };
    let layer = [w as f64 / s, h as f64 / s];
    let (prm, host_layers) = match evaluate_params(b, params, strings, layer, t) {
        Ok(v) => v, Err(e) => return Some(Err(format!("effect {kind}: {e}")))
    };
    let ctx_now = HOST.with(|h| h.get()).filter(|h| h.thread == std::thread::current().id());
    if ctx_now.is_none() && !host_layers.is_empty() {
        return Some(Err(format!("effect {kind}: bound layer input requires a timeline host")));
    }
    let host = if let Some(ctx) = ctx_now {
        let (p,c) = unsafe { (&*ctx.p,&*ctx.c) };
        let before = effect_index(c, kind, params);
        let aux = match crate::scene3d::aux::checkout(p,c,t,before,b.spec.id,&prm,s,(w,h),f) {
            Ok(a) => a, Err(e) => return Some(Err(format!("effect {kind}: {e}"))),
        };
        Some(KHost { aux, ctx, layers: host_layers, before, scale: s, bridge: b, layer_size: layer, failure: std::sync::Mutex::new(None) })
    } else if kimo_ec::channel3d::reads_aux(b.spec.id) {
        return Some(Err(format!("effect {kind}: auxiliary checkout requires a timeline Scene3D source or a registered flat EXR picture")));
    } else { None };
    let fps = ctx_now.map(|ctx| unsafe { (*ctx.p).fps }).unwrap_or(0.0); let effect_index = host.as_ref().and_then(|h| h.before).unwrap_or(0);
    // Actual working domain is a render scope, not the source/clip's declared encoding.
    // Managed projects preserve signed, scene-linear 32-bit float through EC effects. Legacy
    // projects retain the historical display-style clipping policy.
    let gamut = crate::quality::managed_gamut();
    let working_space = gamut.and_then(ec_working_space);
    if b.spec.id == "ec.utility.colorprofileconverter" {
        if gamut.is_some() && working_space.is_none() && (prm.e("inputProfile") == 0 || prm.e("outputProfile") == 0) {
            return Some(Err("Color Profile Converter cannot represent this project camera gamut; use color_managed with explicit gamut/transfer IDs".into()));
        }
    }
    let img = to_img(f);
    let adjustment = host.as_ref().and_then(KHost::here).is_some_and(|(_, c, _)| matches!(c.source, crate::model::Source::Adjustment));
    let ctx = kimo_ec::EffectCtx { params: &prm, time: t, layer_size: layer, seed: (seed ^ (seed >> 32)) as u32, adjustment, env: kimo_ec::EffectEnv { host: host.as_ref().map(|h| h as &dyn kimo_ec::EffectHost), frame_rate: fps, effect_index, comp_time: ctx_now.map_or(t, |c| c.t), working_space, working_linear: gamut.is_some(), float_depth: gamut.is_some(), ..Default::default() } };
    let out = match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| kimo_ec::apply(b.spec, &ctx, kimo_ec::Buf { img, offset: [0.0, 0.0], scale: s }))) { Ok(o) => o, Err(_) => return Some(Err(format!("effect {kind} failed on this frame"))) };
    if let Some(host) = &host {
        if let Ok(failure) = host.failure.lock() {
            if let Some(e) = &*failure { return Some(Err(format!("effect {kind}: {e}"))); }
        }
    }
    // the effect may have grown its buffer (blur margins, displacement padding): read back the layer's own rectangle
    let (ox, oy) = (out.offset[0].round() as i64, out.offset[1].round() as i64); let k = out.scale / s;
    // In scene-linear float, tiny nonzero coverage can still carry visible energy
    // (e.g. fine emissive particles). The legacy display floor is not a zero-alpha test.
    let alpha_floor = if gamut.is_some() { 0.0 } else { 1e-6 };
    for y in 0..h { for x in 0..w {
        let px = if (k - 1.0).abs() < 1e-9 { out.img.get(x as i64 + ox, y as i64 + oy) } else { out.img.sample_bilinear((x as f64 + 0.5) * k + out.offset[0], (y as f64 + 0.5) * k + out.offset[1]) };
        let o = (y * w + x) * 4; let a = px[3]; if a > alpha_floor { for j in 0..3 { f.d[o + j] = px[j] / a; } } else { for j in 0..3 { f.d[o + j] = 0.0; } } f.d[o + 3] = a.clamp(0.0, 1.0); } }
    Some(Ok(()))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn scoped_host_restores_on_nested_panic() {
        let cache = crate::render::Cache::new();
        let mut session = crate::commands::Session::new();
        let track = crate::commands::dispatch(&mut session, "add_track", &serde_json::json!({})).unwrap()["track_id"].clone();
        let id = crate::commands::dispatch(&mut session, "add_clip", &serde_json::json!({"track_id":track,"source_type":"solid","start":0,"duration":2})).unwrap()["clip_id"].as_str().unwrap().to_owned();
        let p = &session.project;
        let c = p.find_clip(&id).unwrap();
        assert!(HOST.with(|h| h.get().is_none()));
        with_host(p, c, 1.0, &cache, || {
            assert_eq!(HOST.with(|h| h.get().unwrap().t), 1.0);
            assert!(std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                with_host(p, c, 0.25, &cache, || {
                    assert_eq!(HOST.with(|h| h.get().unwrap().t), 0.25);
                    panic!("test unwind")
                })
            })).is_err());
            assert_eq!(HOST.with(|h| h.get().unwrap().t), 1.0);
        });
        assert!(HOST.with(|h| h.get().is_none()));
    }
    #[test]
    fn names_are_snake_case() { assert_eq!(kind_of("Card Dance"), "card_dance"); assert_eq!(kind_of("Color Balance (HLS)"), "color_balance_hls"); assert_eq!(kind_of("Black & White"), "black_and_white"); assert_eq!(snake("matchingTolerance"), "matching_tolerance"); assert_eq!(kind_of("Particle Emitter 2D"), "particle_emitter_2d"); assert_eq!(kind_of("3D Glasses"), "3d_glasses"); assert_eq!(kind_of("4-Color Gradient"), "four_color_gradient"); assert_eq!(kind_of("CC Ball Action"), "cc_ball_action"); }
}
