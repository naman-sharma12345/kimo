//! Scene3D: a small z-buffered 3D renderer for real geometry (boxes, rounded boxes, cylinders, capsules, spheres, planes, nulls)
//! with transform parenting, keyframed transforms, PBR-style materials (albedo, roughness, metal, emissive, opacity, Schlick fresnel),
//! directional/point/ambient lights, 2x2 supersampling and depth-of-field from the depth buffer. Seen through the project camera.
use crate::effects::Frame;
use crate::three_d::{rot_matrix, CamView, Camera};
use serde::{Deserialize, Serialize};

mod holdout;
pub(crate) use holdout::project_has_holdouts;
pub mod physical_shutter;
pub(crate) fn validate_holdout_project(p:&crate::model::Project)->Result<(),String>{
    holdout::validate_project(p)?;
    physical_shutter::validate_project(p)
}

fn d3() -> [f64; 3] { [0.0; 3] } fn d1() -> [f64; 3] { [1.0; 3] } fn dsz() -> [f64; 3] { [100.0, 100.0, 100.0] } fn dcol() -> [f64; 3] { [0.8, 0.8, 0.8] } fn dr() -> f64 { 0.5 } fn dop() -> f64 { 1.0 } fn dkind() -> String { "box".into() }
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Key { pub t: f64, #[serde(default)] pub pos: Option<[f64; 3]>, #[serde(default)] pub rot: Option<[f64; 3]>, #[serde(default)] pub scale: Option<[f64; 3]> }
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Obj {
    /// Stable, authored object-pass label (zero is reserved for empty pixels).
    /// Labels may be shared for intentionally grouped selections.
    #[serde(default, skip_serializing_if = "Option::is_none")] pub object_id: Option<u16>,
    #[serde(default = "dkind")] pub kind: String, // box | rbox | cylinder | capsule | sphere | plane | null
    #[serde(default = "dsz")] pub size: [f64; 3], #[serde(default)] pub round: f64, // rbox corner radius
    #[serde(default = "d3")] pub pos: [f64; 3], #[serde(default = "d3")] pub rot: [f64; 3], #[serde(default = "d1")] pub scale: [f64; 3],
    #[serde(default)] pub parent: Option<usize>, #[serde(default)] pub keys: Vec<Key>,
    #[serde(default = "dcol")] pub color: [f64; 3], #[serde(default = "dr")] pub rough: f64, #[serde(default)] pub metal: f64, #[serde(default = "d3")] pub emissive: [f64; 3], #[serde(default = "dop")] pub opacity: f64,
    #[serde(default)] pub flat: bool,
    /// kind "mesh": raw triangles in object space, 9 numbers each (three xyz corners, counter-clockwise seen from the
    /// side the face looks to). Normals are per face (flat shading), so extruded text keeps crisp edges.
    #[serde(default, skip_serializing_if = "Vec::is_empty")] pub tris: Vec<[f64; 9]>,
    /// Shadow catcher (studio look): the surface itself is invisible and only the shadows that fall on it are drawn, as
    /// see-through black, so 3D objects cast shadows onto the footage or background underneath the layer.
    #[serde(default, skip_serializing_if = "is_false")] pub catcher: bool,
    /// Opaque geometric depth holdout. Writes nearest depth only, never RGBA or shadows.
    #[serde(default, skip_serializing_if = "is_false")] pub holdout: bool,
}
fn is_false(b: &bool) -> bool { !*b } fn is_zero(v: &f64) -> bool { *v == 0.0 } fn is_empty(s: &String) -> bool { s.is_empty() }
fn dlk() -> String { "directional".into() } fn dli() -> f64 { 1.0 }
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Light { #[serde(default = "dlk")] pub kind: String, #[serde(default = "d3")] pub dir: [f64; 3], #[serde(default = "d3")] pub pos: [f64; 3], #[serde(default = "d1")] pub color: [f64; 3], #[serde(default = "dli")] pub intensity: f64 }
fn dam() -> [f64; 3] { [0.08, 0.09, 0.11] }
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Scene3D { #[serde(default)] pub objects: Vec<Obj>, #[serde(default)] pub lights: Vec<Light>, #[serde(default = "dam")] pub ambient: [f64; 3], #[serde(default)] pub dof: f64, #[serde(default)] pub focus: f64, #[serde(default)] pub ssaa: u32, #[serde(default)] pub shadows: bool, #[serde(default)] pub ao: f64, #[serde(default)] pub env: f64, #[serde(default)] pub shutter_deg: f64, #[serde(default)] pub blur_samples: u32,
    /// Opt-in full geometry scene-linear temporal exposure; old scenes retain their renderer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub physical_shutter: Option<physical_shutter::PhysicalShutter>,
    /// "" (basic, the look before studio; what saved projects keep) or "studio": linear-light physically based shading (GGX), a
    /// soft studio environment for reflections and fill, filmic tone mapping, near-plane clipping and soft shadows. add_scene3d
    /// picks "studio" for new scenes.
    #[serde(default, skip_serializing_if = "is_empty")] pub look: String,
    /// studio look: "neutral" (default; keeps brand colours true), "aces" (filmic, more contrast) or "none".
    #[serde(default, skip_serializing_if = "is_empty")] pub tonemap: String,
    /// studio look: exposure in stops (+1 = twice as bright), default 0.
    #[serde(default, skip_serializing_if = "is_zero")] pub exposure: f64,
    /// studio look: width of a shadow's soft edge in scene pixels (default 0 = 2% of the size of the objects casting shadows).
    #[serde(default, skip_serializing_if = "is_zero")] pub shadow_soft: f64 }

type V3 = [f64; 3];
struct Tri { p: [V3; 3], n: [V3; 3] }
fn sub(a: V3, b: V3) -> V3 { [a[0] - b[0], a[1] - b[1], a[2] - b[2]] } fn dotv(a: V3, b: V3) -> f64 { a[0] * b[0] + a[1] * b[1] + a[2] * b[2] }
fn norm(a: V3) -> V3 { let m = dotv(a, a).sqrt().max(1e-12); [a[0] / m, a[1] / m, a[2] / m] }
fn cross(a: V3, b: V3) -> V3 { [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]] }
fn sm(x: f64) -> f64 { let t = x.clamp(0.0, 1.0); t * t * (3.0 - 2.0 * t) }

fn grid(f: &dyn Fn(f64, f64) -> (V3, V3), nu: usize, nv: usize, out: &mut Vec<Tri>) {
    for i in 0..nu { for j in 0..nv { let (u0, u1, v0, v1) = (i as f64 / nu as f64, (i + 1) as f64 / nu as f64, j as f64 / nv as f64, (j + 1) as f64 / nv as f64);
        let (a, b, c, d) = (f(u0, v0), f(u1, v0), f(u1, v1), f(u0, v1)); out.push(Tri { p: [a.0, b.0, c.0], n: [a.1, b.1, c.1] }); out.push(Tri { p: [a.0, c.0, d.0], n: [a.1, c.1, d.1] }); } }
}
fn mesh(o: &Obj) -> Vec<Tri> {
    let mut t = vec![]; let s = o.size; let tau = std::f64::consts::TAU; let pi = std::f64::consts::PI;
    if o.kind == "mesh" {
        for q in &o.tris { let (a, b, c) = ([q[0], q[1], q[2]], [q[3], q[4], q[5]], [q[6], q[7], q[8]]); let n = norm(cross(sub(b, a), sub(c, a))); t.push(Tri { p: [a, b, c], n: [n, n, n] }); }
        return t;
    }
    match o.kind.as_str() {
        "plane" => { let (hx, hz) = (s[0] / 2.0, s[2] / 2.0); let n = [0.0, -1.0, 0.0]; grid(&|u, v| ([(u - 0.5) * 2.0 * hx, 0.0, (v - 0.5) * 2.0 * hz], n), 1, 1, &mut t); }
        "sphere" => { let r = s[0]; grid(&|u, v| { let (th, ph) = (u * tau, v * pi); let n = [ph.sin() * th.cos(), ph.cos(), ph.sin() * th.sin()]; ([n[0] * r, n[1] * r, n[2] * r], n) }, 48, 24, &mut t); }
        "cylinder" | "capsule" => { let (r, h) = (s[0], s[1]); let cap = o.kind == "capsule"; let hh = h / 2.0;
            // lathe profile param v in 0..1: top cap, side, bottom cap
            let f = |u: f64, v: f64| { let th = u * tau; let (c, sn) = (th.cos(), th.sin());
                if cap { let body = (hh - r).max(0.0); let tot = body * 2.0 + pi * r; let d = v * tot; if d < pi * r / 2.0 { let a = d / r; let y = -body - a.cos() * r; let rad = a.sin() * r; ([c * rad, y, sn * rad], norm([c * a.sin(), -a.cos(), sn * a.sin()])) }
                    else if d < pi * r / 2.0 + body * 2.0 { let y = -body + (d - pi * r / 2.0); ([c * r, y, sn * r], [c, 0.0, sn]) } else { let a = (d - pi * r / 2.0 - body * 2.0) / r; let y = body + a.sin() * r; let rad = a.cos() * r; ([c * rad, y, sn * rad], norm([c * a.cos(), a.sin(), sn * a.cos()])) } }
                else { if v < 0.1 { let k = v / 0.1; ([c * r * k, -hh, sn * r * k], [0.0, -1.0, 0.0]) } else if v < 0.9 { let y = -hh + (v - 0.1) / 0.8 * h; ([c * r, y, sn * r], [c, 0.0, sn]) } else { let k = (1.0 - v) / 0.1; ([c * r * k, hh, sn * r * k], [0.0, 1.0, 0.0]) } } };
            grid(&f, 40, 40, &mut t); }
        _ => { // box / rbox: subdivided cube pushed onto a rounded box
            let hx = [s[0] / 2.0, s[1] / 2.0, s[2] / 2.0]; let r = if o.kind == "rbox" { o.round.min(hx[0].min(hx[1]).min(hx[2]) - 1e-3).max(0.0) } else { 0.0 }; let nsub = if r > 0.0 { 10 } else { 1 };
            for face in 0..6 { let ax = face / 2; let sg = if face % 2 == 0 { 1.0 } else { -1.0 }; let (a1, a2) = ((ax + 1) % 3, (ax + 2) % 3);
                let f = |u: f64, v: f64| { let mut c = [0.0; 3]; c[ax] = sg; c[a1] = u * 2.0 - 1.0; c[a2] = v * 2.0 - 1.0; let mut p = [c[0] * hx[0], c[1] * hx[1], c[2] * hx[2]];
                    if r > 0.0 { let inner = [p[0].clamp(-(hx[0] - r), hx[0] - r), p[1].clamp(-(hx[1] - r), hx[1] - r), p[2].clamp(-(hx[2] - r), hx[2] - r)]; let d = norm(sub(p, inner)); let dd = sub(p, inner); let n = if dotv(dd, dd) < 1e-12 { let mut q = [0.0; 3]; q[ax] = sg; q } else { d }; p = [inner[0] + n[0] * r, inner[1] + n[1] * r, inner[2] + n[2] * r]; (p, n) }
                    else { let mut n = [0.0; 3]; n[ax] = sg; (p, n) } };
                grid(&f, nsub, nsub, &mut t); } }
    }
    t
}
fn mat_mul(a: [[f64; 3]; 3], b: [[f64; 3]; 3]) -> [[f64; 3]; 3] { let mut r = [[0.0; 3]; 3]; for i in 0..3 { for j in 0..3 { for k in 0..3 { r[i][j] += a[i][k] * b[k][j]; } } } r }
fn mv(m: [[f64; 3]; 3], v: V3) -> V3 { [m[0][0] * v[0] + m[0][1] * v[1] + m[0][2] * v[2], m[1][0] * v[0] + m[1][1] * v[1] + m[1][2] * v[2], m[2][0] * v[0] + m[2][1] * v[1] + m[2][2] * v[2]] }
fn world_point(rm:[[f64;3];3],wp:V3,ws:V3,p:V3)->V3 {
    let q=[p[0]*ws[0],p[1]*ws[1],p[2]*ws[2]];
    let r=mv(rm,q);
    [r[0]+wp[0],r[1]+wp[1],r[2]+wp[2]]
}
/// Local (pos, rot, scale) at time t from keys (smoothstep between keys).
fn local(o: &Obj, t: f64) -> (V3, V3, V3) {
    let (mut p, mut r, mut s) = (o.pos, o.rot, o.scale); if o.keys.is_empty() { return (p, r, s); }
    let mut ks: Vec<&Key> = o.keys.iter().collect(); ks.sort_by(|a, b| a.t.partial_cmp(&b.t).unwrap());
    let lerp3 = |a: V3, b: V3, u: f64| [a[0] + (b[0] - a[0]) * u, a[1] + (b[1] - a[1]) * u, a[2] + (b[2] - a[2]) * u];
    for (get, dst) in [(0usize, 0usize), (1, 1), (2, 2)] { let sel = |k: &Key| match get { 0 => k.pos, 1 => k.rot, _ => k.scale };
        let pts: Vec<(f64, V3)> = ks.iter().filter_map(|k| sel(k).map(|v| (k.t, v))).collect(); if pts.is_empty() { continue; }
        let v = if t <= pts[0].0 { pts[0].1 } else if t >= pts[pts.len() - 1].0 { pts[pts.len() - 1].1 } else { let i = pts.iter().position(|q| q.0 > t).unwrap(); let (a, b) = (pts[i - 1], pts[i]); lerp3(a.1, b.1, sm((t - a.0) / (b.0 - a.0).max(1e-9))) };
        match dst { 0 => p = v, 1 => r = v, _ => s = v } }
    (p, r, s)
}
fn world(objs: &[Obj], i: usize, t: f64, depth: usize) -> ([[f64; 3]; 3], V3, V3) {
    let (p, r, s) = local(&objs[i], t); let rm = rot_matrix(r);
    match objs[i].parent { Some(pi) if pi < objs.len() && pi != i && depth < 8 => { let (pr, pp, ps) = world(objs, pi, t, depth + 1); let sp = [p[0] * ps[0], p[1] * ps[1], p[2] * ps[2]]; let wp = mv(pr, sp); ([pr, rm].iter().fold([[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]], |a, m| mat_mul(a, *m)), [pp[0] + wp[0], pp[1] + wp[1], pp[2] + wp[2]], [ps[0] * s[0], ps[1] * s[1], ps[2] * s[2]]) }
        _ => (rm, p, s) }
}

struct Shadow { l: V3, u: V3, v: V3, u0: f64, v0: f64, su: f64, sv: f64, n: usize, d: Vec<f32> }
impl Shadow {
    fn build(l: V3, tris: &[&Tri]) -> Shadow {
        let up = if l[1].abs() > 0.95 { [1.0, 0.0, 0.0] } else { [0.0, 1.0, 0.0] }; let u = norm(cross(up, l)); let v = norm(cross(l, u));
        let (mut u0, mut u1, mut v0, mut v1) = (f64::MAX, f64::MIN, f64::MAX, f64::MIN); for t in tris { for p in &t.p { let (a, b) = (dotv(*p, u), dotv(*p, v)); u0 = u0.min(a); u1 = u1.max(a); v0 = v0.min(b); v1 = v1.max(b); } }
        let n = 1536usize; let (su, sv) = ((n as f64 - 1.0) / (u1 - u0).max(1e-6), (n as f64 - 1.0) / (v1 - v0).max(1e-6)); let mut d = vec![f32::MIN; n * n];
        for t in tris { let q = [0, 1, 2].map(|k| ((dotv(t.p[k], u) - u0) * su, (dotv(t.p[k], v) - v0) * sv, dotv(t.p[k], l))); let area = (q[1].0 - q[0].0) * (q[2].1 - q[0].1) - (q[2].0 - q[0].0) * (q[1].1 - q[0].1); if area.abs() < 1e-9 { continue; }
            let (xa, xb) = (q[0].0.min(q[1].0).min(q[2].0).floor().max(0.0) as usize, q[0].0.max(q[1].0).max(q[2].0).ceil().min(n as f64 - 1.0) as usize); let (ya, yb) = (q[0].1.min(q[1].1).min(q[2].1).floor().max(0.0) as usize, q[0].1.max(q[1].1).max(q[2].1).ceil().min(n as f64 - 1.0) as usize);
            for y in ya..=yb { crate::guard::check(); for x in xa..=xb { let (px, py) = (x as f64 + 0.5, y as f64 + 0.5); let w0 = ((q[1].0 - px) * (q[2].1 - py) - (q[2].0 - px) * (q[1].1 - py)) / area; let w1 = ((q[2].0 - px) * (q[0].1 - py) - (q[0].0 - px) * (q[2].1 - py)) / area; let w2 = 1.0 - w0 - w1; if w0 < -1e-6 || w1 < -1e-6 || w2 < -1e-6 { continue; }
                let z = (w0 * q[0].2 + w1 * q[1].2 + w2 * q[2].2) as f32; let i = y * n + x; if z > d[i] { d[i] = z; } } } }
        Shadow { l, u, v, u0, v0, su, sv, n, d }
    }
    fn lit(&self, p: V3, bias: f64) -> f64 { let (fx, fy) = ((dotv(p, self.u) - self.u0) * self.su, (dotv(p, self.v) - self.v0) * self.sv); let z = dotv(p, self.l); let mut s = 0.0; let mut c = 0.0;
        for dy in -1i32..=1 { for dx in -1i32..=1 { let (x, y) = (fx as i32 + dx, fy as i32 + dy); if x < 0 || y < 0 || x >= self.n as i32 || y >= self.n as i32 { s += 1.0; c += 1.0; continue; } let m = self.d[y as usize * self.n + x as usize] as f64; s += if z >= m - bias { 1.0 } else { 0.0 }; c += 1.0; } } s / c }
}
fn env_col(r: V3, lights: &[(V3, V3, f64, bool)]) -> V3 { let up = (-r[1]).clamp(-1.0, 1.0) * 0.5 + 0.5; let mut c = [0.02 + 0.10 * up, 0.03 + 0.14 * up, 0.05 + 0.2 * up];
    for (lp, lc, li, point) in lights { if *point { continue; } let d = dotv(r, *lp).max(0.0).powi(24) * li * 2.5; for k in 0..3 { c[k] += lc[k] * d; } } c }

/// A descriptor is deliberately not the project's legacy triangle/primitive
/// scene. The old permissive JSON reader is retained for unrelated metadata,
/// but reject fields which would otherwise silently erase an authored rig.
fn reject_descriptor_fields(v:&serde_json::Value)->Result<(),String>{
    let incompatible=|o:&serde_json::Value|["skin","joints","weights","bind_local","pose_local"].iter().any(|k|o.get(k).is_some());
    if v.get("sources").is_some()||v.get("nodes").is_some()||incompatible(v){
        return Err("native 3D scene descriptor/skin is not a timeline Scene3D config; use render_scene3d_cpu, render_scene3d_sequence or bake_scene3d_skins".into());
    }
    if let Some(objects)=v.get("objects").and_then(|a|a.as_array()){
        for (i,o) in objects.iter().enumerate(){
            if incompatible(o)||o.get("kind").or_else(||o.get("type")).and_then(|k|k.as_str())==Some("skin"){
                return Err(format!("objects[{i}]: live skin geometry is descriptor-only, not a timeline Scene3D object"));
            }
            if o.get("object_id").is_some_and(|id|!id.is_null()&&!id.as_u64().is_some_and(|n|(1..=65535).contains(&n))){
                return Err(format!("objects[{i}].object_id must be an integer in 1..65535"));
            }
        }
    }
    Ok(())
}
/// Source deserialization, including all nested precomps, sequence assets and
/// history snapshots. Do not let serde's legacy unknown-field policy turn a
/// descriptor into an empty scene or a skinned character into a fallback box.
pub(crate) fn deserialize_timeline_scene<'de,D>(d:D)->Result<Scene3D,D::Error> where D:serde::Deserializer<'de>{
    let v=serde_json::Value::deserialize(d)?;
    reject_descriptor_fields(&v).map_err(serde::de::Error::custom)?;
    let sc = serde_json::from_value(v).map_err(serde::de::Error::custom)?;
    physical_shutter::validate_scene(&sc).map_err(serde::de::Error::custom)?;
    Ok(sc)
}

/// Check and normalise an add_scene3d `config` before it is parsed, so a mistake names its field instead of surfacing
/// as a bare serde message ("invalid type: sequence, expected f64"). Also: hex colours ("#ff5c28") and a single number
/// for size/scale are accepted, common three.js names (roughness, metalness, position, rotation, type) are mapped, and a
/// new scene gets the studio look with its defaults (environment light, soft shadows, light AO, a key light when no
/// `lights` are given). Unknown keys are dropped with a warning. Returns (config, warnings).
pub fn prepare_config(cfg: serde_json::Value) -> Result<(serde_json::Value, Vec<String>), String> {
    reject_descriptor_fields(&cfg)?;
    use serde_json::{json, Map, Value};
    let mut warn: Vec<String> = vec![];
    let mut top = match cfg { Value::Object(m) => m, Value::Null => Map::new(), o => return Err(format!("config must be an object, got {o}")) };
    const TOP: &[(&str, &str)] = &[("objects", "list"), ("lights", "list"), ("ambient", "rgb"), ("dof", "num"), ("focus", "num"), ("ssaa", "num"), ("shadows", "bool"), ("ao", "num"), ("env", "num"),
        ("shutter_deg", "num"), ("blur_samples", "num"), ("physical_shutter", "object"), ("look", "str"), ("tonemap", "str"), ("exposure", "num"), ("shadow_soft", "num")];
    const OBJ: &[(&str, &str)] = &[("kind", "str"), ("object_id", "num"), ("size", "vec3"), ("round", "num"), ("pos", "vec3"), ("rot", "vec3"), ("scale", "vec3"), ("parent", "num"), ("keys", "list"), ("color", "rgb"),
        ("rough", "num"), ("metal", "num"), ("emissive", "rgb"), ("opacity", "num"), ("flat", "bool"), ("tris", "list"), ("catcher", "bool"), ("holdout", "bool")];
    const LIGHT: &[(&str, &str)] = &[("kind", "str"), ("dir", "vec3"), ("pos", "vec3"), ("color", "rgb"), ("intensity", "num")];
    const KEY: &[(&str, &str)] = &[("t", "num"), ("pos", "vec3"), ("rot", "vec3"), ("scale", "vec3")];
    const ALIAS: &[(&str, &str)] = &[("roughness", "rough"), ("metalness", "metal"), ("metallic", "metal"), ("position", "pos"), ("rotation", "rot"), ("type", "kind"), ("colour", "color"),
        ("direction", "dir"), ("emission", "emissive"), ("time", "t"), ("keyframes", "keys"), ("tone_mapping", "tonemap"), ("supersample", "ssaa")];
    fn check(m: &mut Map<String, Value>, spec: &[(&str, &str)], at: &str, warn: &mut Vec<String>) -> Result<(), String> {
        for (from, to) in ALIAS { if !m.contains_key(*to) && spec.iter().any(|(k, _)| k == to) { if let Some(v) = m.remove(*from) { warn.push(format!("{at}{from}: read as `{to}`")); m.insert(to.to_string(), v); } } }
        let names: Vec<&str> = spec.iter().map(|(k, _)| *k).collect();
        for k in m.keys().cloned().collect::<Vec<_>>() { if !names.contains(&k.as_str()) { m.remove(&k); warn.push(format!("{at}{k}: not a field here, ignored (fields: {})", names.join(", "))); } }
        for (k, ty) in spec { let Some(v) = m.get_mut(*k) else { continue }; let path = format!("{at}{k}");
            let num3 = |v: &Value| v.as_array().map_or(false, |a| a.len() == 3 && a.iter().all(|x| x.is_number()));
            match *ty {
                "num" => if !v.is_number() { return Err(format!("{path} must be a number, got {v}")); },
                "bool" => if !v.is_boolean() { return Err(format!("{path} must be true or false, got {v}")); },
                "str" => if !v.is_string() { return Err(format!("{path} must be a string, got {v}")); },
                "object" => if !v.is_object() { return Err(format!("{path} must be an object, got {v}")); },
                "list" => if !v.is_array() { return Err(format!("{path} must be a list, got {v}")); },
                "vec3" => { if let Some(x) = v.as_f64() { *v = json!([x, x, x]); } else if !num3(&*v) { return Err(format!("{path} must be [x, y, z] in pixels (or one number for all three), got {v}")); } }
                _ /* rgb */ => { let fixed: Option<Value> = if let Some(s) = v.as_str() { match crate::commands::hex_rgba(s) { Some(c) => Some(json!([c[0], c[1], c[2]])), None => return Err(format!("{path}: '{s}' is not a colour; use \"#rrggbb\" or [r, g, b] from 0 to 1")) } }
                    else if let Some(a) = v.as_array().filter(|a| a.len() == 4 && a.iter().all(|x| x.is_number())) { Some(json!([a[0].clone(), a[1].clone(), a[2].clone()])) }
                    else if !num3(&*v) { return Err(format!("{path} must be \"#rrggbb\" or [r, g, b] from 0 to 1, got {v}")); } else { None };
                    if let Some(nv) = fixed { *v = nv; } }
            } }
        Ok(())
    }
    check(&mut top, TOP, "", &mut warn)?;
    if let Some(Value::Array(objs)) = top.get_mut("objects") { for (i, o) in objs.iter_mut().enumerate() { let at = format!("objects[{i}].");
        let Value::Object(m) = o else { return Err(format!("objects[{i}] must be an object")) }; check(m, OBJ, &at, &mut warn)?;
        if m.get("object_id").is_some_and(|v| !v.as_u64().is_some_and(|id| (1..=65535).contains(&id))) {
            return Err(format!("{at}object_id must be an integer in 1..65535"));
        }
        if let Some(k) = m.get("kind").and_then(|v| v.as_str()) { const KINDS: &[&str] = &["box", "rbox", "cylinder", "capsule", "sphere", "plane", "null", "mesh"]; if !KINDS.contains(&k) { return Err(format!("{at}kind '{k}' is not one of {}", KINDS.join(", "))); } }
        if let Some(Value::Array(ks)) = m.get_mut("keys") { for (j, k) in ks.iter_mut().enumerate() { let Value::Object(km) = k else { return Err(format!("{at}keys[{j}] must be an object")) }; check(km, KEY, &format!("{at}keys[{j}]."), &mut warn)?; if !km.contains_key("t") { return Err(format!("{at}keys[{j}] needs t (seconds from the clip's start)")); } } } } }
    if let Some(Value::Array(ls)) = top.get_mut("lights") { for (i, l) in ls.iter_mut().enumerate() { let at = format!("lights[{i}].");
        let Value::Object(m) = l else { return Err(format!("lights[{i}] must be an object")) }; check(m, LIGHT, &at, &mut warn)?;
        if let Some(k) = m.get("kind").and_then(|v| v.as_str()) { if k != "directional" && k != "point" { return Err(format!("{at}kind '{k}' must be directional or point")); } } } }
    if let Some(t) = top.get("tonemap").and_then(|v| v.as_str()) { if !["neutral", "aces", "none"].contains(&t) { return Err(format!("tonemap '{t}' must be neutral, aces or none")); } }
    match top.get("look").and_then(|v| v.as_str()) { None => { top.insert("look".into(), json!("studio")); } Some("studio") | Some("basic") | Some("") => {} Some(o) => return Err(format!("look '{o}' must be studio or basic")) }
    let physical_shutter = top.contains_key("physical_shutter");
    let has_holdout = top.get("objects").and_then(Value::as_array).is_some_and(|os| os.iter().any(|o| o.get("holdout").and_then(Value::as_bool) == Some(true)));
    if top.get("look").and_then(|v| v.as_str()) == Some("studio") {
        for (k, v) in [("env", json!(1.0)), ("shadows", json!(true)), ("ao", json!(if has_holdout || physical_shutter { 0.0 } else { 0.4 })), ("ambient", json!([0.0, 0.0, 0.0])), ("tonemap", json!("neutral"))] { top.entry(k).or_insert(v); }
        top.entry("lights").or_insert(json!([{"kind": "directional", "dir": [0.45, 0.8, 0.55], "color": [1.0, 0.97, 0.92], "intensity": 1.6}]));
    }
    let normalized = Value::Object(top);
    if has_holdout || physical_shutter {
        let sc: Scene3D = serde_json::from_value(normalized.clone()).map_err(|e| format!("bad holdout scene config: {e}"))?;
        if physical_shutter { physical_shutter::validate_scene(&sc)?; } else { holdout::validate(&sc)?; }
    }
    Ok((normalized, warn))
}

/// Problems a person would see at once but an agent cannot: every object drawn too small to see or outside the frame at
/// the clip's first frame (usually three.js-style sizes like 1.5 in a scene whose units are pixels).
pub fn framing_warnings(sc: &Scene3D, cam: &Camera, w: usize, h: usize) -> Vec<String> {
    let cv = CamView::new(w, h, cam); let (mut any, mut seen, mut tiny) = (false, false, true);
    for (i, o) in sc.objects.iter().enumerate() { if o.kind == "null" || o.catcher || o.holdout { continue; } any = true; let (_, wp, ws) = world(&sc.objects, i, 0.0, 0);
        let ext = o.size.iter().zip(ws.iter()).map(|(s, k)| (s * k).abs()).fold(0.0, f64::max) * if o.kind == "sphere" { 2.0 } else { 1.0 };
        let Some((x, y, z)) = cv.project(wp) else { continue }; let r = 0.5 * ext * cv.focal() / z; if r >= 2.0 { tiny = false; }
        if r >= 2.0 && x + r > 0.0 && x - r < w as f64 && y + r > 0.0 && y - r < h as f64 { seen = true; } }
    if !any || seen { return vec![]; }
    if tiny { vec![format!("nothing is visible: every object draws smaller than 2 px. Scene units are pixels at depth 0 (a {w}x{h} frame spans {w} units across), so a size of 1 is one pixel; try sizes of 100-600.")] }
    else { vec!["nothing is visible at the clip's first frame: every object is outside the frame. Positions are pixels from the frame centre (+x right, +y down, +z away from the camera).".into()] }
}

/// Nearest view depth a triangle may reach. `CamView::project` refuses points nearer than 1.
const NEAR: f64 = 2.0;
/// Clip world-space triangles to the camera's near plane, so a floor or wall that reaches behind the camera is cut at the
/// plane instead of vanishing whole (a triangle with any corner behind the camera used to be dropped, which is why a big
/// ground plane disappeared). Triangles fully in front come back unchanged and in order.
fn clip_near(tris: Vec<Tri>, cv: &CamView) -> Vec<Tri> {
    let mut out = Vec::with_capacity(tris.len());
    for t in tris {
        let z = [cv.view_z(t.p[0]), cv.view_z(t.p[1]), cv.view_z(t.p[2])]; let inside = z.iter().filter(|&&v| v >= NEAR).count();
        if inside == 3 { out.push(t); continue; } if inside == 0 { continue; }
        // Sutherland-Hodgman against the one plane: keep the corners in front, add the points where edges cross it
        let mut poly: Vec<(V3, V3)> = Vec::with_capacity(4);
        for i in 0..3 { let j = (i + 1) % 3; let (ai, bi) = (z[i] >= NEAR, z[j] >= NEAR); if ai { poly.push((t.p[i], t.n[i])); }
            if ai != bi { let u = (NEAR - z[i]) / (z[j] - z[i]); let l = |a: V3, b: V3| [a[0] + (b[0] - a[0]) * u, a[1] + (b[1] - a[1]) * u, a[2] + (b[2] - a[2]) * u]; poly.push((l(t.p[i], t.p[j]), l(t.n[i], t.n[j]))); } }
        for k in 1..poly.len().saturating_sub(1) { out.push(Tri { p: [poly[0].0, poly[k].0, poly[k + 1].0], n: [poly[0].1, poly[k].1, poly[k + 1].1] }); }
    }
    out
}

impl Shadow {
    /// Soft shadow lookup (studio look): normal offset and slope-scaled bias sized to the map's texels, so curved, finely
    /// tessellated surfaces do not shadow themselves in a triangle pattern (acne), and a 16-tap Poisson filter for a soft
    /// penumbra `soft_px` scene pixels wide (0 = 2% of the shadow casters' size). 1 = lit, 0 = in shadow.
    fn lit_soft(&self, p: V3, n: V3, ndl: f64, soft_px: f64) -> f64 {
        let texel = (1.0 / self.su.max(1e-9)).max(1.0 / self.sv.max(1e-9)); let span = texel * (self.n as f64 - 1.0);
        let soft = ((if soft_px > 0.0 { soft_px } else { 0.02 * span }) / texel).clamp(0.5, 24.0); let q = [p[0] + n[0] * texel * 1.5, p[1] + n[1] * texel * 1.5, p[2] + n[2] * texel * 1.5];
        let tan = ((1.0 - ndl * ndl).max(0.0).sqrt() / ndl.max(1e-3)).min(8.0); let bias = texel * (1.0 + 1.5 * tan);
        let (fx, fy) = ((dotv(q, self.u) - self.u0) * self.su, (dotv(q, self.v) - self.v0) * self.sv); let z = dotv(q, self.l); let mut s = 0.0;
        for i in 0..16 { let a = i as f64 * 2.399963; let r = ((i as f64 + 0.5) / 16.0).sqrt() * soft; let (x, y) = ((fx + a.cos() * r).floor() as i64, (fy + a.sin() * r).floor() as i64);
            if x < 0 || y < 0 || x >= self.n as i64 || y >= self.n as i64 { s += 1.0; continue; } let m = self.d[y as usize * self.n + x as usize] as f64; if z >= m - bias { s += 1.0; } }
        s / 16.0
    }
}

fn s2l(c: f64) -> f64 { let c = c.max(0.0); if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) } }
fn l2s(c: f32) -> f32 { let c = c.max(0.0); if c <= 0.003_130_8 { c * 12.92 } else { 1.055 * c.powf(1.0 / 2.4) - 0.055 } }
fn lin3(c: V3) -> V3 { [s2l(c[0]), s2l(c[1]), s2l(c[2])] }
/// The shoulder of Khronos PBR Neutral tone mapping: colours below 0.76 pass through untouched (a brand orange stays that
/// orange) and only highlights roll off, desaturating towards white like a real sensor. Its toe, which takes ~0.04 off every
/// colour to cancel a dielectric's specular, is left out: it darkened deep brand colours by a visible step.
fn neutral(c: V3) -> V3 {
    let (start, desat) = (0.8 - 0.04, 0.15);
    let mut c = c.map(|v| v.max(0.0)); let peak = c[0].max(c[1]).max(c[2]); if peak < start { return c.map(|v| v.max(0.0)); }
    let d = 1.0 - start; let np = 1.0 - d * d / (peak + d - start); for v in c.iter_mut() { *v *= np / peak; } let g = 1.0 - 1.0 / (desat * (peak - np) + 1.0);
    c.map(|v| (v * (1.0 - g) + np * g).clamp(0.0, 1.0))
}
fn tonemap(mode: &str, c: V3) -> V3 {
    match mode { "none" => c.map(|v| v.clamp(0.0, 1.0)),
        "aces" => c.map(|x| { let x = x.max(0.0); ((x * (2.51 * x + 0.03)) / (x * (2.43 * x + 0.59) + 0.14)).clamp(0.0, 1.0) }), // Narkowicz ACES fit
        _ => neutral(c) }
}
/// The studio environment (linear radiance by world direction; +y is down, the camera looks along +z): a soft grey room
/// that is lighter above and dark below, with four soft boxes -- a big key up-left in front, a strip on the right, a top
/// panel and a rim behind the subject. (direction to the box, angular radius in radians, radiance)
const BOXES: [([f64; 3], f64, [f64; 3]); 4] = [
    ([-0.5547, -0.6556, -0.5121], 0.30, [4.0, 3.9, 3.7]), ([0.9877, -0.1482, 0.0494], 0.16, [3.0, 3.0, 3.1]),
    ([0.0, -0.9889, 0.1483], 0.42, [2.2, 2.2, 2.3]), ([-0.3089, -0.3089, 0.8994], 0.22, [2.5, 2.6, 2.8])];
fn grad(d: V3) -> V3 {
    let (top, hor, low) = ([0.20, 0.21, 0.23], [0.11, 0.11, 0.12], [0.035, 0.033, 0.032]); let u = -d[1];
    let (a, b, k) = if u >= 0.0 { (hor, top, sm(u)) } else { (hor, low, sm(-u * 3.0)) }; [a[0] + (b[0] - a[0]) * k, a[1] + (b[1] - a[1]) * k, a[2] + (b[2] - a[2]) * k]
}
/// Radiance seen in direction `r` off a surface of roughness `rough`: each soft box widens with roughness while its peak
/// falls, so the light it reflects stays the same (a mirror shows a crisp box, a satin finish a broad glow).
fn env_spec(r: V3, rough: f64) -> V3 {
    let mut c = grad(r);
    for (d, rad, l) in BOXES.iter() { let ang = dotv(r, *d).clamp(-1.0, 1.0).acos(); let w = (rad * rad + rough * rough).sqrt(); if ang > w * 1.2 { continue; }
        let k = (rad / w).powi(2) * (1.0 - sm((ang - w * 0.8) / (w * 0.35))); for j in 0..3 { c[j] += l[j] * k; } }
    c
}
/// Light a matte surface facing `n` receives from the environment, already divided by pi (outgoing = albedo * this).
fn env_irr(n: V3) -> V3 {
    let g = grad(n); let mut c = [0.5 * g[0] + 0.055, 0.5 * g[1] + 0.057, 0.5 * g[2] + 0.06];
    for (d, rad, l) in BOXES.iter() { let k = dotv(n, *d).max(0.0) * rad * rad; for j in 0..3 { c[j] += l[j] * k; } }
    c
}
/// Karis' analytic fit of the split-sum environment BRDF: (scale on F0, bias).
fn env_brdf(rough: f64, nv: f64) -> (f64, f64) {
    let r = [rough * -1.0 + 1.0, rough * -0.0275 + 0.0425, rough * -0.572 + 1.04, rough * 0.022 - 0.04];
    let a004 = (r[0] * r[0]).min((-9.28 * nv).exp2()) * r[0] + r[1]; (a004 * -1.04 + r[2], a004 * 1.04 + r[3])
}

/// The studio look: everything lit in linear light with a GGX microfacet BRDF (the model of three.js's
/// MeshStandardMaterial), image-based light from the studio environment for reflections and fill, soft slope-biased
/// shadows, shadow catchers, near-plane clipping and tone mapping before the supersamples are averaged (so a hot
/// highlight on an edge does not alias), written out as display sRGB like every other layer.
fn render_studio(sc: &Scene3D, f: &mut Frame, t: f64, cam: &Camera, mut pass: Option<&mut aux::Raster>, radiance_premul: bool) {
    use std::f64::consts::PI;
    let (w, h) = (f.w, f.h); let ss = if sc.ssaa == 0 { 2 } else { sc.ssaa.min(4) as usize }; let (sw, sh) = (w * ss, h * ss);
    let cv = CamView::new_ss(sw, sh, cam, ss); let eye = cv.eye(); let fl = cv.focal() / ss as f64;
    let mut zb = vec![f32::INFINITY; sw * sh]; let mut cb = if pass.is_some() { Vec::new() } else { vec![0f32; sw * sh * 4] };
    struct Draw { tris: Vec<Tri>, all: Vec<Tri>, oi: usize, zc: f64 }
    let mut draws: Vec<Draw> = vec![];
    for (i, o) in sc.objects.iter().enumerate() { if o.kind == "null" { continue; } let (rm, wp, ws) = world(&sc.objects, i, t, 0);
        let tr = |p: V3| world_point(rm,wp,ws,p);
        // Interpolate inverse-transposed covectors, then normalize at the
        // visible fragment. Normalizing before interpolation distorts smooth
        // normals under non-uniform scaling (and abs(scale) breaks mirrors).
        let tn = |n: V3| {
            let n=mv(rm, std::array::from_fn(|j| n[j] / ws[j].abs().max(1e-6).copysign(ws[j])));
            // Preserve the historical numerical normalization for uniform
            // positive scale; only non-uniform transforms require changed interpolation.
            if ws[0]>0.0 && ws[0]==ws[1] && ws[1]==ws[2] {norm(n)} else {n}
        };
        let all: Vec<Tri> = mesh(o).iter().map(|q| Tri { p: [tr(q.p[0]), tr(q.p[1]), tr(q.p[2])], n: [tn(q.n[0]), tn(q.n[1]), tn(q.n[2])] }).collect();
        let tris = clip_near(all.iter().map(|q| Tri { p: q.p, n: q.n }).collect(), &cv); draws.push(Draw { tris, all, oi: i, zc: wp[2] - eye[2] }); }
    let solid = |o: &Obj| o.opacity >= 0.999 && !o.catcher && !o.holdout;
    // Depth-only proxies first; then opaque and see-through/catcher groups
    // retain their previous ordering. Equal z favors the already-written proxy.
    let priority = |o: &Obj| if o.holdout { 2 } else if solid(o) { 1 } else { 0 };
    draws.sort_by(|a, b| { priority(&sc.objects[b.oi]).cmp(&priority(&sc.objects[a.oi])).then(b.zc.partial_cmp(&a.zc).unwrap_or(std::cmp::Ordering::Equal)) });
    let lights: Vec<(V3, V3, f64, bool)> = sc.lights.iter().map(|l| (if l.kind == "point" { l.pos } else { norm([-l.dir[0], -l.dir[1], -l.dir[2]]) }, lin3(l.color), l.intensity, l.kind == "point")).collect();
    // shadow casters: solid objects, not ground planes (a huge floor would spread the shadow map's texels thin), whole (not near-clipped)
    let casters: Vec<&Tri> = draws.iter().filter(|d| { let o = &sc.objects[d.oi]; solid(o) && o.kind != "plane" }).flat_map(|d| d.all.iter()).collect();
    let shadows: Vec<Option<Shadow>> = lights.iter().map(|l| if pass.is_none() && sc.shadows && !l.3 && !casters.is_empty() { Some(Shadow::build(l.0, &casters)) } else { None }).collect();
    let soft = sc.shadow_soft.max(0.0); let env = sc.env.max(0.0); let amb = lin3(sc.ambient); let expo = 2f64.powf(sc.exposure.clamp(-8.0, 8.0)); let tm = sc.tonemap.as_str();
    for d in &draws { let o = &sc.objects[d.oi]; let opaque = solid(o); let alb = lin3(o.color); let emi = lin3(o.emissive); let rough = o.rough.clamp(0.045, 1.0); let a2 = (rough * rough).powi(2); let metal = o.metal.clamp(0.0, 1.0);
        let f0 = [0, 1, 2].map(|c| 0.04 * (1.0 - metal) + alb[c] * metal); let dif = [0, 1, 2].map(|c| alb[c] * (1.0 - metal));
        for tri in &d.tris { let mut sp = [(0.0, 0.0, 0.0); 3]; let mut ok = true; for k in 0..3 { match cv.project(tri.p[k]) { Some(q) => sp[k] = q, None => ok = false } } if !ok { continue; }
            let area = (sp[1].0 - sp[0].0) * (sp[2].1 - sp[0].1) - (sp[2].0 - sp[0].0) * (sp[1].1 - sp[0].1); if area.abs() < 1e-9 { continue; }
            if sp[0].0.max(sp[1].0).max(sp[2].0) < 0.0 || sp[0].1.max(sp[1].1).max(sp[2].1) < 0.0 { continue; }
            let (x0, x1) = (sp[0].0.min(sp[1].0).min(sp[2].0).floor().max(0.0) as usize, (sp[0].0.max(sp[1].0).max(sp[2].0).ceil().min(sw as f64 - 1.0)).max(0.0) as usize); let (y0, y1) = (sp[0].1.min(sp[1].1).min(sp[2].1).floor().max(0.0) as usize, (sp[0].1.max(sp[1].1).max(sp[2].1).ceil().min(sh as f64 - 1.0)).max(0.0) as usize);
            let iz = [1.0 / sp[0].2, 1.0 / sp[1].2, 1.0 / sp[2].2];
            for y in y0..=y1 { crate::guard::check(); for x in x0..=x1 { let (px, py) = (x as f64 + 0.5, y as f64 + 0.5);
                let w0 = ((sp[1].0 - px) * (sp[2].1 - py) - (sp[2].0 - px) * (sp[1].1 - py)) / area; let w1 = ((sp[2].0 - px) * (sp[0].1 - py) - (sp[0].0 - px) * (sp[2].1 - py)) / area; let w2 = 1.0 - w0 - w1;
                if w0 < -1e-9 || w1 < -1e-9 || w2 < -1e-9 { continue; } let z = 1.0 / (w0 * iz[0] + w1 * iz[1] + w2 * iz[2]); let o_ = y * sw + x; if (z as f32) >= zb[o_] { continue; }
                if let Some(a) = pass.as_deref_mut() {
                    if o.holdout || (!a.needs_normals() && !a.needs_motion()) { zb[o_] = z as f32; a.hit(o_, o, [0.;3]); continue; }
                }
                if o.holdout { zb[o_] = z as f32; continue; }
                let (b0, b1, b2) = (w0 * iz[0] * z, w1 * iz[1] * z, w2 * iz[2] * z); let pw = [0, 1, 2].map(|a| b0 * tri.p[0][a] + b1 * tri.p[1][a] + b2 * tri.p[2][a]);
                if let Some(a)=pass.as_deref_mut() {
                    if a.needs_motion() { zb[o_]=z as f32; a.hit_motion(o_,o,d.oi,pw); continue; }
                }
                let mut n = norm([0, 1, 2].map(|a| b0 * tri.n[0][a] + b1 * tri.n[1][a] + b2 * tri.n[2][a]));
                if o.flat { n = norm(cross(sub(tri.p[1], tri.p[0]), sub(tri.p[2], tri.p[0]))); }
                let vdir = norm(sub(eye, pw)); if dotv(n, vdir) < 0.0 { n = [-n[0], -n[1], -n[2]]; }
                if let Some(a) = pass.as_deref_mut() {
                    zb[o_] = z as f32;
                    a.hit(o_, o, cv.view_direction(n));
                    continue;
                } let nv = dotv(n, vdir).max(1e-4); let i4 = o_ * 4;
                if o.catcher { // only the shadow, as see-through black, weighted by how much of the light each shadowed light carries
                    let (mut occ, mut tot) = (0.0, 0.0);
                    for (li_i, (lp, lc, li, point)) in lights.iter().enumerate() { if *point { continue; } let wgt = li * (lc[0] + lc[1] + lc[2]) / 3.0; tot += wgt;
                        if let Some(sm_) = &shadows[li_i] { let ndl = dotv(n, *lp); occ += wgt * if ndl <= 0.0 { 1.0 } else { 1.0 - sm_.lit_soft(pw, n, ndl, soft) }; } }
                    let a = if tot > 0.0 { (occ / tot * o.opacity.clamp(0.0, 1.0) * 0.8) as f32 } else { 0.0 }; let ia = 1.0 - a; for c in 0..3 { cb[i4 + c] *= ia; } cb[i4 + 3] = cb[i4 + 3] * ia + a; continue; }
                let mut col = [amb[0] * alb[0], amb[1] * alb[1], amb[2] * alb[2]];
                for (li_i, (lp, lc, li, point)) in lights.iter().enumerate() { let (l, att) = if *point { let dv = sub(*lp, pw); let d2 = dotv(dv, dv).max(1.0); (norm(dv), 1.0e5 / d2) } else { (*lp, 1.0) }; let ndl = dotv(n, l); if ndl <= 0.0 { continue; }
                    let hv = norm([l[0] + vdir[0], l[1] + vdir[1], l[2] + vdir[2]]); let ndh = dotv(n, hv).max(0.0); let vdh = dotv(vdir, hv).max(0.0); let fr = (1.0 - vdh).powi(5);
                    let dd = ndh * ndh * (a2 - 1.0) + 1.0; let dist = a2 / (PI * dd * dd); let vis = 0.5 / (ndl * (nv * nv * (1.0 - a2) + a2).sqrt() + nv * (ndl * ndl * (1.0 - a2) + a2).sqrt()).max(1e-6);
                    let shv = match &shadows[li_i] { Some(sm_) => sm_.lit_soft(pw, n, ndl, soft), None => 1.0 }; let e = li * att * shv * ndl;
                    // intensity 1 lights a white matte face at full strength (as in the basic look), so the specular lobe carries the pi
                    for c in 0..3 { let fc = f0[c] + (1.0 - f0[c]) * fr; col[c] += lc[c] * e * (dif[c] * (1.0 - fc) + PI * dist * vis * fc); } }
                if env > 0.0 { let r = [2.0 * nv * n[0] - vdir[0], 2.0 * nv * n[1] - vdir[1], 2.0 * nv * n[2] - vdir[2]]; let (ea, eb) = env_brdf(rough, nv); let spc = env_spec(r, rough); let irr = env_irr(n);
                    for c in 0..3 { let fs = f0[c] * ea + eb; col[c] += env * (spc[c] * fs + irr[c] * dif[c] * (1.0 - fs)); } }
                for c in 0..3 { col[c] = (col[c] + emi[c]) * expo; } let col = if radiance_premul { col } else { tonemap(tm, col) };
                let a = if opaque { 1.0 } else { (o.opacity + (1.0 - o.opacity) * (1.0 - nv).powi(5)).clamp(0.0, 1.0) as f32 };
                if opaque { zb[o_] = z as f32; for c in 0..3 { cb[i4 + c] = col[c] as f32; } cb[i4 + 3] = 1.0; } else { let ia = 1.0 - a; for c in 0..3 { cb[i4 + c] = cb[i4 + c] * ia + col[c] as f32 * a; } cb[i4 + 3] = cb[i4 + 3] * ia + a; } } } } }
    if let Some(a) = pass { a.z = zb; return; }
    post(sc, f, &cb, &zb, ss, &cv, fl, true, radiance_premul);
}

/// Extra peak workspace excluding the caller's existing destination Frame.
/// For shutter blur the single sample and accumulator coexist with raw SSAA.
pub(crate) fn workspace_bytes(sc: &Scene3D, w: usize, h: usize) -> usize {
    holdout::sample_workspace_bytes(sc, w, h).saturating_add(if sc.shutter_deg > 0. {
        w.saturating_mul(h).saturating_mul(if sc.physical_shutter.is_some(){48}else{32})
    } else { 0 })
}

/// Motion blur for a 3D scene: renders `blur_samples` (0 = 8) instants spread over a shutter of `shutter_deg`/360 of a frame centred on `t` and averages the
/// premultiplied results. Object animation and camera moves (via `cam_at`, which gets the offset in seconds) both blur, because each sample re-poses the whole scene.
/// shutter_deg = 0 renders once, identical to `render`.
pub fn render_blur(sc: &Scene3D, f: &mut Frame, t: f64, fps: f64, cam_at: &dyn Fn(f64) -> Camera) {
    if sc.physical_shutter.is_some() {
        // Direct scene rendering has no encompassing clip interval.
        if let Err(e)=physical_shutter::render(sc,f,fps,|off|Some((t+off,cam_at(off)))) {panic!("{e}");}
        return;
    }
    if sc.shutter_deg <= 0.0 { render(sc, f, t, &cam_at(0.0)); return; }
    crate::guard::reserve(workspace_bytes(sc, f.w, f.h));
    let n = if sc.blur_samples == 0 { 8 } else { sc.blur_samples.clamp(2, 32) as usize }; let sh = sc.shutter_deg.clamp(0.0, 720.0) / 360.0 / fps.max(1.0);
    let mut acc = vec![0f32; f.w * f.h * 4];
    for k in 0..n { let off = sh * ((k as f64 + 0.5) / n as f64 - 0.5); let mut g = Frame::new(f.w, f.h); render(sc, &mut g, t + off, &cam_at(off));
        for i in 0..f.w * f.h { let a = g.d[i * 4 + 3]; for j in 0..3 { acc[i * 4 + j] += g.d[i * 4 + j] * a; } acc[i * 4 + 3] += a; } }
    let inv = 1.0 / n as f32; for i in 0..f.w * f.h { let a = acc[i * 4 + 3] * inv; if a > 1e-6 { for j in 0..3 { f.d[i * 4 + j] = acc[i * 4 + j] * inv / a; } } else { for j in 0..3 { f.d[i * 4 + j] = 0.0; } } f.d[i * 4 + 3] = a.min(1.0); }
}

pub fn render(sc: &Scene3D, f: &mut Frame, t: f64, cam: &Camera) {
    raster(sc, f, t, cam, None);
}

// Windows reserves the AUX device basename even with a .rs suffix.
#[path = "scene3d/aux_channels.rs"]
pub(crate) mod aux;
mod motion;
fn raster(sc: &Scene3D, f: &mut Frame, t: f64, cam: &Camera, mut pass: Option<&mut aux::Raster>) {
    if let Err(e) = holdout::validate_sample(sc, t, cam) { panic!("{e}"); }
    crate::guard::reserve(holdout::sample_workspace_bytes(sc, f.w, f.h));
    // The source is a fresh transparent image, including fully held-out pixels.
    if holdout::has(sc) { f.d.fill(0.0); }
    if sc.look == "studio" { return render_studio(sc, f, t, cam, pass, false); }
    let (w, h) = (f.w, f.h); let ss = if sc.ssaa == 0 { 2 } else { sc.ssaa.min(4) as usize }; let (sw, sh) = (w * ss, h * ss); let cv = if crate::quality::v10() { CamView::new_ss(sw, sh, cam, ss) } else { CamView::new(sw, sh, cam) }; /* legacy projects keep their half-size look */ let eye = cv.eye(); let fl = cv.focal() / ss as f64;
    let mut zb = vec![f32::INFINITY; sw * sh]; let mut cb = if pass.is_some() { Vec::new() } else { vec![0f32; sw * sh * 4] }; // premultiplied color + coverage
    // gather draw list: opaque first, then transparent back-to-front by object center depth
    struct Draw { tris: Vec<Tri>, oi: usize, zc: f64 }
    let mut draws: Vec<Draw> = vec![];
    for (i, o) in sc.objects.iter().enumerate() { if o.kind == "null" { continue; } let (rm, wp, ws) = world(&sc.objects, i, t, 0); let tris = mesh(o);
        let tr = |p: V3| world_point(rm,wp,ws,p);
        // Interpolate inverse-transposed covectors, then normalize at the
        // visible fragment. Normalizing before interpolation distorts smooth
        // normals under non-uniform scaling (and abs(scale) breaks mirrors).
        let tn = |n: V3| {
            let n=mv(rm, std::array::from_fn(|j| n[j] / ws[j].abs().max(1e-6).copysign(ws[j])));
            // Preserve the historical numerical normalization for uniform
            // positive scale; only non-uniform transforms require changed interpolation.
            if ws[0]>0.0 && ws[0]==ws[1] && ws[1]==ws[2] {norm(n)} else {n}
        };
        let wt: Vec<Tri> = tris.iter().map(|q| Tri { p: [tr(q.p[0]), tr(q.p[1]), tr(q.p[2])], n: [tn(q.n[0]), tn(q.n[1]), tn(q.n[2])] }).collect();
        let wt = if crate::quality::v10() { clip_near(wt, &cv) } else { wt }; /* legacy projects keep dropping triangles that cross the near plane */
        draws.push(Draw { tris: wt, oi: i, zc: wp[2] - eye[2] }); }
    let priority = |o: &Obj| if o.holdout { 2 } else if o.opacity >= 0.999 { 1 } else { 0 };
    draws.sort_by(|a, b| { priority(&sc.objects[b.oi]).cmp(&priority(&sc.objects[a.oi])).then(b.zc.partial_cmp(&a.zc).unwrap_or(std::cmp::Ordering::Equal)) });
    // opaque (true) first: cmp(bo,ao) puts opaque first; within group farther first (fine for z-buffer)
    let lights: Vec<(V3, V3, f64, bool)> = sc.lights.iter().map(|l| (if l.kind == "point" { l.pos } else { norm([-l.dir[0], -l.dir[1], -l.dir[2]]) }, l.color, l.intensity, l.kind == "point")).collect();
    let shadows: Vec<Option<Shadow>> = if pass.is_none() && sc.shadows { let all: Vec<&Tri> = draws.iter().filter(|d| { let o = &sc.objects[d.oi]; o.opacity >= 0.999 && !o.holdout }).flat_map(|d| d.tris.iter()).collect(); lights.iter().map(|l| if l.3 || (holdout::has(sc) && all.is_empty()) { None } else { Some(Shadow::build(l.0, &all)) }).collect() } else { lights.iter().map(|_| None).collect() };
    for d in &draws { let o = &sc.objects[d.oi]; let opaque = o.opacity >= 0.999; let rough = o.rough.clamp(0.04, 1.0); let shin = (2.0 / (rough * rough) - 2.0).clamp(2.0, 2000.0); let f0 = |c: f64| 0.04 * (1.0 - o.metal) + c * o.metal;
        for tri in &d.tris { let mut sp = [(0.0, 0.0, 0.0); 3]; let mut ok = true; for k in 0..3 { match cv.project(tri.p[k]) { Some(q) => sp[k] = q, None => ok = false } } if !ok { continue; }
            let area = (sp[1].0 - sp[0].0) * (sp[2].1 - sp[0].1) - (sp[2].0 - sp[0].0) * (sp[1].1 - sp[0].1); if area.abs() < 1e-9 { continue; }
            let (x0, x1) = (sp[0].0.min(sp[1].0).min(sp[2].0).floor().max(0.0) as usize, (sp[0].0.max(sp[1].0).max(sp[2].0).ceil().min(sw as f64 - 1.0)).max(0.0) as usize); let (y0, y1) = (sp[0].1.min(sp[1].1).min(sp[2].1).floor().max(0.0) as usize, (sp[0].1.max(sp[1].1).max(sp[2].1).ceil().min(sh as f64 - 1.0)).max(0.0) as usize);
            if sp[0].0.max(sp[1].0).max(sp[2].0) < 0.0 || sp[0].1.max(sp[1].1).max(sp[2].1) < 0.0 { continue; }
            let iz = [1.0 / sp[0].2, 1.0 / sp[1].2, 1.0 / sp[2].2];
            for y in y0..=y1 { crate::guard::check(); for x in x0..=x1 { let (px, py) = (x as f64 + 0.5, y as f64 + 0.5);
                let w0 = ((sp[1].0 - px) * (sp[2].1 - py) - (sp[2].0 - px) * (sp[1].1 - py)) / area; let w1 = ((sp[2].0 - px) * (sp[0].1 - py) - (sp[0].0 - px) * (sp[2].1 - py)) / area; let w2 = 1.0 - w0 - w1;
                if w0 < -1e-9 || w1 < -1e-9 || w2 < -1e-9 { continue; } let izp = w0 * iz[0] + w1 * iz[1] + w2 * iz[2]; let z = 1.0 / izp; let o_ = y * sw + x; if (z as f32) >= zb[o_] { continue; }
                if let Some(a) = pass.as_deref_mut() {
                    if o.holdout || (!a.needs_normals() && !a.needs_motion()) { zb[o_] = z as f32; a.hit(o_, o, [0.;3]); continue; }
                }
                if o.holdout { zb[o_] = z as f32; continue; }
                let (b0, b1, b2) = (w0 * iz[0] * z, w1 * iz[1] * z, w2 * iz[2] * z); let pw = [0, 1, 2].map(|a| b0 * tri.p[0][a] + b1 * tri.p[1][a] + b2 * tri.p[2][a]);
                if let Some(a)=pass.as_deref_mut() {
                    if a.needs_motion() { zb[o_]=z as f32; a.hit_motion(o_,o,d.oi,pw); continue; }
                }
                let mut n = norm([0, 1, 2].map(|a| b0 * tri.n[0][a] + b1 * tri.n[1][a] + b2 * tri.n[2][a]));
                if o.flat { n = norm(cross(sub(tri.p[1], tri.p[0]), sub(tri.p[2], tri.p[0]))); }
                let vdir = norm(sub(eye, pw)); if dotv(n, vdir) < 0.0 { n = [-n[0], -n[1], -n[2]]; }
                if let Some(a) = pass.as_deref_mut() {
                    zb[o_] = z as f32;
                    a.hit(o_, o, cv.view_direction(n));
                    continue;
                }
                let nv = dotv(n, vdir).max(0.0); let mut col = [sc.ambient[0] * o.color[0], sc.ambient[1] * o.color[1], sc.ambient[2] * o.color[2]];
                for (li_i, (lp, lc, li, point)) in lights.iter().enumerate() { let (l, att) = if *point { let dv = sub(*lp, pw); let d2 = dotv(dv, dv).max(1.0); (norm(dv), 1.0e5 / d2) } else { (*lp, 1.0) }; let ndl = dotv(n, l).max(0.0); if ndl <= 0.0 { continue; }
                    let hv = norm([l[0] + vdir[0], l[1] + vdir[1], l[2] + vdir[2]]); let ndh = dotv(n, hv).max(0.0); let vdh = dotv(vdir, hv).max(0.0); let fr = (1.0 - vdh).powi(5);
                    let sp_ = ndh.powf(shin) * (shin + 8.0) / 25.0 * ndl; let shv = match &shadows[li_i] { Some(sm) => sm.lit([pw[0] + n[0] * 2.0, pw[1] + n[1] * 2.0, pw[2] + n[2] * 2.0], 3.0 + 5.0 * (1.0 - ndl)), None => 1.0 }; let li2 = li * att * shv;
                    for c in 0..3 { let fc = f0(o.color[c]) + (1.0 - f0(o.color[c])) * fr; col[c] += lc[c] * li2 * (o.color[c] * (1.0 - o.metal) * ndl / 1.0 + fc * sp_); } }
                if sc.env > 0.0 { let rv = [2.0 * dotv(n, vdir) * n[0] - vdir[0], 2.0 * dotv(n, vdir) * n[1] - vdir[1], 2.0 * dotv(n, vdir) * n[2] - vdir[2]]; let ec = env_col([-rv[0], -rv[1], -rv[2]], &lights); let fr = 0.04 + 0.96 * (1.0 - nv).powi(5); let g = sc.env * fr * (1.0 - rough).powi(2) * (1.0 + 2.0 * o.metal); for c in 0..3 { col[c] += ec[c] * g * (0.5 + 0.5 * (o.metal * o.color[c] + (1.0 - o.metal))); } }
                let rim = (1.0 - nv).powi(5) * (1.0 - rough) * 0.5; for c in 0..3 { col[c] += o.emissive[c] + rim * 0.5; }
                let a = if opaque { 1.0 } else { (o.opacity + (1.0 - o.opacity) * rim * 2.0).clamp(0.0, 1.0) };
                let i4 = o_ * 4; if opaque { zb[o_] = z as f32; for c in 0..3 { cb[i4 + c] = col[c] as f32; } cb[i4 + 3] = 1.0; } else { let ia = 1.0 - a as f32; for c in 0..3 { cb[i4 + c] = cb[i4 + c] * ia + col[c] as f32 * a as f32; } cb[i4 + 3] = cb[i4 + 3] * ia + a as f32; } } } } }
    if let Some(a) = pass { a.z = zb; return; }
    post(sc, f, &cb, &zb, ss, &cv, fl, false, false);
}

/// Shared tail of both looks: downsample the supersampled buffers, screen-space AO, depth of field, then un-premultiply into
/// `f`. `encode` (studio look) turns the linear-light result into display sRGB; basic writes its values as they are.
/// The physical shutter opt-in resolves only raw associated radiance and coverage here.
fn post(sc: &Scene3D, f: &mut Frame, cb: &[f32], zb: &[f32], ss: usize, cv: &CamView, fl: f64, encode: bool, radiance_premul: bool) {
    let (w, h) = (f.w, f.h); let sw = w * ss;
    if radiance_premul {
        // Physical mode explicitly excludes screen-space AO and DOF.
        // Resolve associated radiance/coverage without allocating Z/beauty
        // intermediates, or unassociating a subpixel silhouette.
        let n=(ss*ss) as f32;
        for y in 0..h { crate::guard::check(); for x in 0..w {
            let mut sum=[0f32;4];
            for sy in 0..ss { for sx in 0..ss {
                let off=((y*ss+sy)*sw+x*ss+sx)*4;
                for c in 0..4 {sum[c]+=cb[off+c];}
            }}
            let off=(y*w+x)*4;
            for c in 0..4 {f.d[off+c]=sum[c]/n;}
        }}
        return;
    }
    let mut zout = vec![0f32; w * h];
    // downsample + depth
    let ssn = (ss * ss) as f32; let mut tmp = vec![0f32; w * h * 4];
    for y in 0..h { for x in 0..w { let mut acc = [0f32; 4]; let mut zs = 0.0f32; let mut zn = 0f32; for sy in 0..ss { for sx in 0..ss { let o = ((y * ss + sy) * sw + x * ss + sx) * 4; for c in 0..4 { acc[c] += cb[o + c]; } let z = zb[(y * ss + sy) * sw + x * ss + sx]; if z.is_finite() { zs += z; zn += 1.0; } } }
        let o = (y * w + x) * 4; for c in 0..4 { tmp[o + c] = acc[c] / ssn; } zout[y * w + x] = if zn > 0.0 { zs / zn } else { 1e9 }; } }
    if sc.ao > 0.0 { let src = tmp.clone(); let taps: Vec<(f32, f32)> = (0..14).map(|i| { let a = i as f32 * 2.399963; let r = ((i as f32 + 0.5) / 14.0).sqrt(); (a.cos() * r, a.sin() * r) }).collect();
        for y in 0..h { for x in 0..w { let z = zout[y * w + x]; if z > 1e8 { continue; } let rad = (60.0 * (cv.focal() as f32 / ss as f32 / z) * (h as f32 / 720.0) * 12.0).clamp(3.0, 40.0); let mut occ = 0.0f32;
            for (tx, ty) in &taps { let (sx, sy) = (((x as f32 + tx * rad) as i32).clamp(0, w as i32 - 1) as usize, ((y as f32 + ty * rad) as i32).clamp(0, h as i32 - 1) as usize); let zn = zout[sy * w + sx]; let dz = z - zn; if dz > 4.0 && dz < 160.0 { occ += 1.0 - dz / 160.0; } }
            let k = 1.0 - (sc.ao as f32 * occ / 14.0 * 1.6).clamp(0.0, 0.85); let o = (y * w + x) * 4; for c in 0..3 { tmp[o + c] = src[o + c] * k; } } } }
    let focus = if sc.focus > 0.0 { sc.focus } else { cv.focal() };
    if sc.dof > 0.0 { let src = tmp.clone(); let taps: Vec<(f32, f32)> = (0..24).map(|i| { let a = i as f32 * 2.399963; let r = ((i as f32 + 0.5) / 24.0).sqrt(); (a.cos() * r, a.sin() * r) }).collect();
        for y in 0..h { for x in 0..w { let z = zout[y * w + x] as f64; let zz = if z > 1e8 { focus * 4.0 } else { z }; let coc = (sc.dof * (zz - focus).abs() / zz * fl * 0.04 * (h as f64 / 720.0)).min(40.0) as f32; if coc < 0.6 { continue; }
            let mut acc = [0f32; 4]; for (tx, ty) in &taps { let (sx, sy) = (((x as f32 + tx * coc).round() as i32).clamp(0, w as i32 - 1) as usize, ((y as f32 + ty * coc).round() as i32).clamp(0, h as i32 - 1) as usize); let o = (sy * w + sx) * 4; for c in 0..4 { acc[c] += src[o + c]; } }
            let o = (y * w + x) * 4; for c in 0..4 { tmp[o + c] = acc[c] / 24.0; } } } }
    for i in 0..w * h { let a = tmp[i * 4 + 3]; let o = i * 4; if a > 1e-4 { for c in 0..3 { let v = tmp[o + c] / a; f.d[o + c] = if encode { l2s(v) } else { v.min(4.0) }; } f.d[o + 3] = a.min(1.0); } }
}
