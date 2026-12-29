//! Bounded deterministic discrete XPBD membrane with actual rest-edge stretch,
//! signed rest-dihedral hinge bending, area mass, aerodynamic pressure and
//! exact pinned tracks. This is not a continuum/self-collision/tearing claim.
use super::{
    scene::{Scene, Source},
    scene_displacement::{stream_hash, validate_open_chart},
    vertex_stream::{unit, Stream},
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    ops::{Add, Div, Mul, Sub},
};
type V = [f64; 3];
const MAX_TICKS: u32 = 4096;
const MAX_VERTICES: usize = 4096;
const MAX_TRIANGLES: usize = 8192;
const MAX_WORK: u64 = 128_000_000;
const MAX_COORD: f64 = 1e5;
fn bad(s: &str) -> String {
    format!("invalid_native_cloth: {s}")
}
fn finite(v: V) -> bool {
    v.iter().all(|x| x.is_finite() && x.abs() <= MAX_COORD)
}
fn sub(a: V, b: V) -> V {
    std::array::from_fn(|i| a[i] - b[i])
}
fn add(a: V, b: V) -> V {
    std::array::from_fn(|i| a[i] + b[i])
}
fn scale(a: V, s: f64) -> V {
    a.map(|x| x * s)
}
fn dot(a: V, b: V) -> f64 {
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}
fn cross(a: V, b: V) -> V {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}
fn len(a: V) -> f64 {
    a[0].hypot(a[1]).hypot(a[2])
}
fn checked_mul(a: u64, b: u64) -> Result<u64, String> {
    a.checked_mul(b)
        .ok_or("limit_exceeded: native cloth work product".into())
}
fn checked_add(a: u64, b: u64) -> Result<u64, String> {
    a.checked_add(b)
        .ok_or("limit_exceeded: native cloth work sum".into())
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct PinKey {
    pub tick: u32,
    pub position: V,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Pin {
    pub vertex: usize,
    pub keys: Vec<PinKey>,
}
/// First certified profile: an axis-aligned source-local halfspace. Its
/// exact contact coordinate is representable by the native FLOAT32 stream,
/// so rounded actual rendered triangles cannot penetrate between vertices.
#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Plane {
    pub axis: usize,
    pub positive: bool,
    pub offset: f64,
    pub thickness: f64,
}
impl Plane {
    fn sign(self) -> f64 {
        if self.positive {
            1.
        } else {
            -1.
        }
    }
    fn limit(self) -> f64 {
        self.offset + self.thickness
    }
    fn gap(self, p: V) -> f64 {
        self.sign() * p[self.axis] - self.limit()
    }
    fn validate(self) -> Result<(), String> {
        let lim = self.limit();
        if self.axis >= 3
            || !self.offset.is_finite()
            || self.offset.abs() > MAX_COORD
            || !self.thickness.is_finite()
            || !(0. ..=100.).contains(&self.thickness)
            || !lim.is_finite()
            || lim.abs() > MAX_COORD
            || f64::from(lim as f32) != lim
        {
            return Err(bad(
                "axis-aligned plane and exactly FLOAT32 representable offset+thickness required",
            ));
        }
        Ok(())
    }
    fn project(self, p: &mut V) -> bool {
        if self.gap(*p) < 0. {
            p[self.axis] = self.sign() * self.limit();
            true
        } else {
            false
        }
    }
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Config {
    pub source: usize,
    pub start_frame: i64,
    pub steps_per_frame: u32,
    pub iterations: u32,
    pub surface_density: f64,
    pub stretch_compliance: f64,
    pub bend_compliance: f64,
    pub gravity: V,
    pub initial_velocity: V,
    pub velocity_damping_per_second: f64,
    pub wind_velocity: V,
    pub air_density: f64,
    pub drag_coefficient: f64,
    pub pins: Vec<Pin>,
    pub plane: Option<Plane>,
}
#[derive(Clone, Copy, Debug)]
struct Edge {
    v: [usize; 2],
    rest: f64,
}
#[derive(Clone, Copy, Debug)]
struct Hinge {
    v: [usize; 4],
    rest: f64,
}
#[derive(Clone, Copy, Debug)]
struct Face {
    v: [usize; 3],
    area: f64,
}
#[derive(Clone, Debug, Serialize, Default)]
pub(crate) struct Work {
    pub planned_weighted_operations: u64,
    pub actual_solver_steps: u32,
    pub stretch_projections: u64,
    pub hinge_projections: u64,
    pub triangle_pressure_evaluations: u64,
    pub plane_tests: u64,
    pub plane_projections: u64,
    pub pin_updates: u64,
    pub sample_stream_builds: u64,
}
#[derive(Clone, Debug, Serialize)]
pub(crate) struct SampleReceipt {
    pub tick: u32,
    pub stream_sha256: String,
    pub max_relative_edge_length_error: f64,
    pub max_abs_dihedral_error: f64,
    pub max_speed: f64,
    pub min_plane_gap: Option<f64>,
    pub min_native_plane_gap: Option<f64>,
    pub pinned_vertices: usize,
}
#[derive(Clone, Debug, Serialize)]
pub(crate) struct ClothReceipt {
    pub source: usize,
    pub source_instances: usize,
    pub vertices: usize,
    pub triangles: usize,
    pub unique_stretch_edges: usize,
    pub rest_dihedral_hinges: usize,
    pub rest_area: f64,
    pub total_rest_mass: f64,
    pub rate_num: i64,
    pub rate_den: i64,
    pub start_frame: i64,
    pub steps_per_frame: u32,
    pub dt_seconds: f64,
    pub max_tick: u32,
    pub max_relative_edge_length_error_all_ticks: f64,
    pub max_abs_dihedral_error_all_ticks: f64,
    pub min_plane_gap_all_ticks: Option<f64>,
    pub max_pin_error: f64,
    pub work: Work,
    pub samples: Vec<SampleReceipt>,
}
pub(crate) struct Pose {
    pub positions: Vec<V>,
    pub velocities: Vec<V>,
    pub stream: Stream,
}
pub(crate) struct Bake {
    pub receipt: ClothReceipt,
    pub poses: Vec<Pose>,
    pub ticks: Vec<u32>,
}
struct Prepared<'a> {
    cfg: &'a Config,
    rest: &'a Stream,
    faces: Vec<Face>,
    edges: Vec<Edge>,
    hinges: Vec<Hinge>,
    mass: Vec<f64>,
    inverse: Vec<f64>,
    pins: BTreeMap<usize, &'a [PinKey]>,
    dt: f64,
    instances: usize,
    rest_area: f64,
    total_mass: f64,
}
/// Forward-mode exact first derivative of signed hinge angle. Raw area
/// vectors are never independently normalized (the atan2 arguments share
/// their positive product magnitude); normalize only the directed edge.
/// The independent proof checks this derivative with central differences.
#[derive(Clone, Copy, Debug)]
struct D {
    v: f64,
    d: [f64; 12],
}
impl D {
    fn variable(v: f64, i: usize) -> Self {
        let mut d = [0.; 12];
        d[i] = 1.;
        Self { v, d }
    }
    fn sqrt(self) -> Self {
        let v = self.v.sqrt();
        Self {
            v,
            d: self.d.map(|q| q / (2. * v)),
        }
    }
    fn atan2(self, x: Self) -> Self {
        let v = self.v.atan2(x.v);
        let den = self.v * self.v + x.v * x.v;
        Self {
            v,
            d: std::array::from_fn(|i| (x.v * self.d[i] - self.v * x.d[i]) / den),
        }
    }
}
impl Add for D {
    type Output = Self;
    fn add(self, r: Self) -> Self {
        Self {
            v: self.v + r.v,
            d: std::array::from_fn(|i| self.d[i] + r.d[i]),
        }
    }
}
impl Sub for D {
    type Output = Self;
    fn sub(self, r: Self) -> Self {
        Self {
            v: self.v - r.v,
            d: std::array::from_fn(|i| self.d[i] - r.d[i]),
        }
    }
}
impl Mul for D {
    type Output = Self;
    fn mul(self, r: Self) -> Self {
        Self {
            v: self.v * r.v,
            d: std::array::from_fn(|i| self.d[i] * r.v + self.v * r.d[i]),
        }
    }
}
impl Div for D {
    type Output = Self;
    fn div(self, r: Self) -> Self {
        let v = self.v / r.v;
        Self {
            v,
            d: std::array::from_fn(|i| (self.d[i] - v * r.d[i]) / r.v),
        }
    }
}
fn ds(a: [D; 3], b: [D; 3]) -> [D; 3] {
    std::array::from_fn(|i| a[i] - b[i])
}
fn dc(a: [D; 3], b: [D; 3]) -> [D; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}
fn dd(a: [D; 3], b: [D; 3]) -> D {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn angle(p: [V; 4]) -> Result<f64, String> {
    let edge = sub(p[1], p[0]);
    let l = len(edge);
    let a = cross(edge, sub(p[2], p[0]));
    let b = cross(sub(p[3], p[0]), edge);
    if l < 1e-7 || len(a) < 1e-12 || len(b) < 1e-12 {
        return Err(bad("collapsed or singular dihedral hinge"));
    }
    // Normalize both normals only in the value-only independent metric to
    // prevent extreme products; gradient uses equivalent raw formula.
    let a = unit(a)?;
    let b = unit(b)?;
    let y = dot(scale(edge, 1. / l), cross(a, b));
    let x = dot(a, b);
    let theta = y.atan2(x);
    if !theta.is_finite() {
        return Err(bad("nonfinite dihedral angle"));
    }
    Ok(theta)
}
fn hinge_gradient(p: [V; 4]) -> Result<(f64, [V; 4]), String> {
    angle(p)?;
    let q: [[D; 3]; 4] =
        std::array::from_fn(|i| std::array::from_fn(|j| D::variable(p[i][j], 3 * i + j)));
    let edge = ds(q[1], q[0]);
    let length = dd(edge, edge).sqrt();
    let axis = edge.map(|v| v / length);
    let a = dc(edge, ds(q[2], q[0]));
    let b = dc(ds(q[3], q[0]), edge);
    let theta = dd(axis, dc(a, b)).atan2(dd(a, b));
    if !theta.v.is_finite() || theta.d.iter().any(|v| !v.is_finite() || v.abs() > 1e9) {
        return Err(bad("ill-conditioned dihedral derivative"));
    }
    Ok((
        theta.v,
        std::array::from_fn(|i| std::array::from_fn(|j| theta.d[3 * i + j])),
    ))
}
fn wrapped(theta: f64, rest: f64) -> Result<f64, String> {
    let e = (theta - rest + std::f64::consts::PI).rem_euclid(std::f64::consts::TAU)
        - std::f64::consts::PI;
    if e.abs() >= std::f64::consts::PI - 1e-6 {
        return Err(bad("dihedral hinge reached ambiguous angular wrap; self-collision/fold-through is unsupported"));
    }
    Ok(e)
}
fn rigid(m: &[[f64; 4]; 4]) -> bool {
    if m[3] != [0., 0., 0., 1.] || m.iter().flatten().any(|v| !v.is_finite()) {
        return false;
    }
    let r: [V; 3] = std::array::from_fn(|i| [m[i][0], m[i][1], m[i][2]]);
    (0..3).all(|i| (0..3).all(|j| (dot(r[i], r[j]) - if i == j { 1. } else { 0. }).abs() < 1e-8))
        && (dot(r[0], cross(r[1], r[2])) - 1.).abs() < 1e-8
}
impl<'a> Prepared<'a> {
    fn new(scene: &'a Scene, cfg: &'a Config, rate: (i64, i64)) -> Result<Self, String> {
        if !matches!(
            rate,
            (24000, 1001)
                | (24, 1)
                | (25, 1)
                | (30000, 1001)
                | (30, 1)
                | (50, 1)
                | (60000, 1001)
                | (60, 1)
        ) || cfg.start_frame < 0
            || cfg.start_frame > 1_000_000
            || !(1..=64).contains(&cfg.steps_per_frame)
            || !(1..=32).contains(&cfg.iterations)
        {
            return Err(bad("canonical film rate, nonnegative start frame, 1..64 substeps/frame and 1..32 XPBD iterations required"));
        }
        if !cfg.surface_density.is_finite()
            || !(1e-4..=1e5).contains(&cfg.surface_density)
            || [cfg.stretch_compliance, cfg.bend_compliance]
                .iter()
                .any(|x| !x.is_finite() || !(0. ..=1000.).contains(x))
            || !finite(cfg.gravity)
            || !finite(cfg.initial_velocity)
            || !finite(cfg.wind_velocity)
            || !cfg.velocity_damping_per_second.is_finite()
            || !(0. ..=100.).contains(&cfg.velocity_damping_per_second)
            || !cfg.air_density.is_finite()
            || !(0. ..=100.).contains(&cfg.air_density)
            || !cfg.drag_coefficient.is_finite()
            || !(0. ..=10.).contains(&cfg.drag_coefficient)
        {
            return Err(bad("finite bounded rest density, compliance, gravity, velocity, wind/air/drag and damping parameters required"));
        }
        if let Some(p) = cfg.plane {
            p.validate()?;
        }
        let Some(Source::Stream { stream: rest }) = scene.sources.get(cfg.source) else {
            return Err(bad("explicit indexed cloth stream source required"));
        };
        if rest.vertices.len() > MAX_VERTICES || rest.indices.len() > MAX_TRIANGLES {
            return Err("limit_exceeded: native cloth source max4096 points/8192 triangles".into());
        }
        crate::resource_limits::reserve(rest.vertices.len() * 512 + rest.indices.len() * 512)?;
        validate_open_chart(rest).map_err(|e| bad(&e))?;
        let instances = scene
            .nodes
            .iter()
            .filter(|n| n.source == cfg.source)
            .count();
        if instances == 0
            || scene
                .nodes
                .iter()
                .any(|n| n.source == cfg.source && !rigid(&n.world))
        {
            return Err(bad("cloth needs instantiated static proper unit rigid placements; forces/collider are source-local"));
        }
        if rest
            .vertices
            .iter()
            .any(|v| !finite(v.position.map(f64::from)))
        {
            return Err(bad(
                "rest cloth outside bounded source-local coordinate range",
            ));
        }
        let p: Vec<V> = rest
            .vertices
            .iter()
            .map(|v| v.position.map(f64::from))
            .collect();
        if cfg
            .plane
            .is_some_and(|plane| p.iter().any(|&p| plane.gap(p) < 0.))
        {
            return Err(bad("rest cloth penetrates explicit contact plane"));
        }
        let mut mass = vec![0.; p.len()];
        let mut faces = Vec::with_capacity(rest.indices.len());
        let mut map = BTreeMap::<[usize; 2], Vec<(bool, usize)>>::new();
        let mut area_sum = 0.;
        for ids in &rest.indices {
            crate::guard::check();
            let v = ids.map(|i| i as usize);
            let raw = cross(sub(p[v[1]], p[v[0]]), sub(p[v[2]], p[v[0]]));
            let area = len(raw) * 0.5;
            if !area.is_finite() || area < 1e-10 {
                return Err(bad("rest triangle area below physical simulation bound"));
            }
            area_sum += area;
            for j in v {
                mass[j] += area * cfg.surface_density / 3.;
            }
            faces.push(Face { v, area });
            for k in 0..3 {
                let a = v[k];
                let b = v[(k + 1) % 3];
                let c = v[(k + 2) % 3];
                map.entry([a.min(b), a.max(b)])
                    .or_default()
                    .push((a < b, c));
            }
        }
        let mut edges = Vec::with_capacity(map.len());
        let mut hinges = Vec::new();
        for (ab, adj) in map {
            let rest_len = len(sub(p[ab[0]], p[ab[1]]));
            if !rest_len.is_finite() || rest_len < 1e-6 {
                return Err(bad("rest stretch edge below supported length"));
            }
            edges.push(Edge {
                v: ab,
                rest: rest_len,
            });
            if adj.len() == 2 {
                let (left, right) = if adj[0].0 {
                    (adj[0].1, adj[1].1)
                } else {
                    (adj[1].1, adj[0].1)
                };
                let v = [ab[0], ab[1], left, right];
                let rest_angle = angle(v.map(|j| p[j]))?;
                if rest_angle.abs() >= std::f64::consts::PI - 1e-6 {
                    return Err(bad("ambiguous rest hinge fold"));
                }
                hinges.push(Hinge {
                    v,
                    rest: rest_angle,
                });
            }
        }
        if cfg.pins.len() > p.len() {
            return Err(bad("too many cloth pins"));
        }
        let mut pin_map = BTreeMap::new();
        let mut key_count = 0usize;
        for pin in &cfg.pins {
            if pin.vertex >= p.len()
                || pin.keys.is_empty()
                || pin.keys[0].tick != 0
                || pin.keys[0].position != p[pin.vertex]
                || pin.keys.iter().any(|k| {
                    k.tick > MAX_TICKS
                        || !finite(k.position)
                        || cfg.plane.is_some_and(|pl| pl.gap(k.position) < 0.)
                })
                || pin.keys.windows(2).any(|k| k[0].tick >= k[1].tick)
                || pin_map.insert(pin.vertex, pin.keys.as_slice()).is_some()
            {
                return Err(bad("unique in-range pin, exact tick-zero rest position, sorted bounded ticks and plane-admitted targets required"));
            }
            key_count = key_count
                .checked_add(pin.keys.len())
                .ok_or("limit_exceeded: cloth pin keys")?;
            if key_count > 65_536 {
                return Err("limit_exceeded: native cloth pin keys".into());
            }
        }
        if mass
            .iter()
            .any(|v| !v.is_finite() || *v < 1e-12 || *v > 1e12)
        {
            return Err(bad("rest area lumped point mass out of physical bounds"));
        }
        let inverse = mass
            .iter()
            .enumerate()
            .map(|(i, m)| if pin_map.contains_key(&i) { 0. } else { 1. / m })
            .collect();
        let total_mass = mass.iter().sum();
        Ok(Self {
            cfg,
            rest,
            faces,
            edges,
            hinges,
            mass,
            inverse,
            pins: pin_map,
            dt: rate.1 as f64 / (rate.0 as f64 * cfg.steps_per_frame as f64),
            instances,
            rest_area: area_sum,
            total_mass,
        })
    }
    fn pin_at(keys: &[PinKey], tick: u32) -> V {
        let i = keys.partition_point(|k| k.tick <= tick);
        if i == keys.len() {
            return keys[i - 1].position;
        }
        let a = &keys[i - 1];
        let b = &keys[i];
        if a.tick == tick {
            return a.position;
        }
        let u = (tick - a.tick) as f64 / (b.tick - a.tick) as f64;
        std::array::from_fn(|j| a.position[j] + (b.position[j] - a.position[j]) * u)
    }
    fn admit(&self, ticks: &[u32], diagnostic: bool) -> Result<Work, String> {
        if ticks.is_empty()
            || ticks.len() > 256
            || ticks.windows(2).any(|w| w[0] >= w[1])
            || ticks.last().is_some_and(|t| *t > MAX_TICKS)
        {
            return Err(bad(
                "1..256 sorted unique requested sample ticks, max4096 simulation ticks",
            ));
        }
        let n = self.mass.len() as u64;
        let f = self.faces.len() as u64;
        let e = self.edges.len() as u64;
        let h = self.hinges.len() as u64;
        // Weight the 12-component dual dihedral differentiation and actual
        // candidate evaluations, not merely projected triangles or rendered taps.
        let per_iter = checked_add(
            checked_add(checked_mul(e, 24)?, checked_mul(h, 192)?)?,
            checked_mul(n, 8)?,
        )?;
        let per_step = checked_add(
            checked_mul(per_iter, self.cfg.iterations as u64)?,
            checked_add(
                checked_mul(f, 64)?,
                checked_add(checked_mul(n, 32)?, checked_mul(h, 16)?)?,
            )?,
        )?;
        let total = checked_add(
            checked_mul(per_step, *ticks.last().unwrap() as u64)?,
            checked_mul(
                checked_add(checked_mul(f, 48)?, checked_mul(n, 32)?)?,
                ticks.len() as u64,
            )?,
        )?;
        let cap = MAX_WORK.min(
            crate::resource_limits::current()
                .max_samples
                .saturating_mul(4),
        );
        if total > cap {
            return Err(
                "limit_exceeded: native cloth tick/constraint/pressure weighted work".into(),
            );
        }
        // Cache only explicitly requested states. Diagnostic JSON also has
        // a conservative word limit; no entire dense motion archive implied.
        let words = checked_mul(
            checked_add(checked_mul(n, 18)?, checked_mul(f, 3)?)?,
            ticks.len() as u64,
        )?;
        if diagnostic && words > 1_000_000 {
            return Err("limit_exceeded: native cloth diagnostic sample JSON words".into());
        }
        let memory = checked_add(
            checked_mul(
                checked_add(checked_mul(n, 128)?, checked_mul(f, 24)?)?,
                ticks.len() as u64,
            )?,
            checked_add(checked_mul(n, 512)?, checked_mul(f, 512)?)?,
        )?;
        let memory = checked_add(
            memory,
            if diagnostic {
                checked_mul(words, 32)?
            } else {
                0
            },
        )?;
        crate::resource_limits::reserve(
            usize::try_from(memory).map_err(|_| "limit_exceeded: cloth cache bytes")?,
        )?;
        Ok(Work {
            planned_weighted_operations: total,
            ..Work::default()
        })
    }
}
fn xpbd(
    p: &mut [V],
    inverse: &[f64],
    ids: &[usize],
    grad: &[V],
    c: f64,
    alpha: f64,
    lambda: &mut f64,
) -> Result<(), String> {
    let den = ids
        .iter()
        .zip(grad)
        .fold(alpha, |s, (&i, &g)| s + inverse[i] * dot(g, g));
    if !den.is_finite() || den < 0. {
        return Err(bad("nonfinite XPBD constraint denominator"));
    }
    if den == 0. {
        if c.abs() > 1e-9 {
            return Err(bad("inconsistent fixed zero-compliance cloth constraint"));
        }
        return Ok(());
    }
    let dl = (-c - alpha * *lambda) / den;
    *lambda += dl;
    if !dl.is_finite() {
        return Err(bad("nonfinite XPBD constraint correction"));
    }
    for (&i, &g) in ids.iter().zip(grad) {
        if inverse[i] != 0. {
            p[i] = add(p[i], scale(g, inverse[i] * dl));
            if !finite(p[i]) {
                return Err(bad("cloth constraint escaped finite coordinate envelope"));
            }
        }
    }
    Ok(())
}
fn frames(rest: &Stream, p: &[V], plane: Option<Plane>) -> Result<(Stream, Option<f64>), String> {
    let mut s = rest.clone();
    for (v, &p) in s.vertices.iter_mut().zip(p) {
        v.position = p.map(|q| q as f32);
    }
    let min_plane = plane.map(|pl| {
        s.vertices
            .iter()
            .map(|v| pl.gap(v.position.map(f64::from)))
            .fold(f64::INFINITY, f64::min)
    });
    if min_plane.is_some_and(|g| g < 0.) {
        return Err(bad(
            "native FLOAT32 triangle failed plane halfspace certificate",
        ));
    }
    let mut sums = vec![([0.; 3], [0.; 3], [0.; 3]); s.vertices.len()];
    for (i, ids) in s.indices.iter().enumerate() {
        if i % 1024 == 0 {
            crate::guard::check();
        }
        let [a, b, c] = ids.map(|i| s.vertices[i as usize]);
        let e = sub(b.position.map(f64::from), a.position.map(f64::from));
        let f = sub(c.position.map(f64::from), a.position.map(f64::from));
        let raw = cross(e, f);
        let area = len(raw);
        let (u, v) = (
            f64::from(b.uv[0]) - f64::from(a.uv[0]),
            f64::from(b.uv[1]) - f64::from(a.uv[1]),
        );
        let (r, t) = (
            f64::from(c.uv[0]) - f64::from(a.uv[0]),
            f64::from(c.uv[1]) - f64::from(a.uv[1]),
        );
        let det = u * t - v * r;
        if area < 1e-12 || det.abs() < 1e-15 {
            return Err(bad("collapsed FLOAT32 cloth facet or UV differential"));
        }
        let tangent: V = std::array::from_fn(|j| (e[j] * t - f[j] * v) / det);
        let bitangent: V = std::array::from_fn(|j| (f[j] * u - e[j] * r) / det);
        for &id in ids {
            let (ns, ts, bs) = &mut sums[id as usize];
            *ns = add(*ns, raw);
            *ts = add(*ts, scale(tangent, area));
            *bs = add(*bs, scale(bitangent, area));
        }
    }
    for (i, (v, (ns, ts, bs))) in s.vertices.iter_mut().zip(sums).enumerate() {
        if i % 1024 == 0 {
            crate::guard::check();
        }
        let n = unit(ns).map_err(|_| bad("cancelled cloth smooth normal"))?;
        let t =
            unit(sub(ts, scale(n, dot(n, ts)))).map_err(|_| bad("cancelled cloth UV tangent"))?;
        let hand = dot(
            cross(n, t),
            unit(bs).map_err(|_| bad("cancelled cloth UV bitangent"))?,
        );
        if hand.abs() <= 1e-5 {
            return Err(bad("ambiguous cloth tangent handedness"));
        }
        v.normal = n.map(|v| v as f32);
        v.tangent = [
            t[0] as f32,
            t[1] as f32,
            t[2] as f32,
            if hand < 0. { -1. } else { 1. },
        ];
    }
    for (i, ids) in s.indices.iter().enumerate() {
        if i % 1024 == 0 {
            crate::guard::check();
        }
        let [a, b, c] = ids.map(|i| s.vertices[i as usize]);
        let n = unit(cross(
            sub(b.position.map(f64::from), a.position.map(f64::from)),
            sub(c.position.map(f64::from), a.position.map(f64::from)),
        ))?;
        let det = (f64::from(b.uv[0]) - f64::from(a.uv[0]))
            * (f64::from(c.uv[1]) - f64::from(a.uv[1]))
            - (f64::from(b.uv[1]) - f64::from(a.uv[1])) * (f64::from(c.uv[0]) - f64::from(a.uv[0]));
        if [a, b, c]
            .iter()
            .any(|v| dot(n, v.normal.map(f64::from)) <= 1e-5 || v.tangent[3] != det.signum() as f32)
        {
            return Err(bad("actual cloth shading frame disagrees with folded facet; refine cloth or parameters"));
        }
    }
    s.validate().map_err(|e| bad(&e))?;
    Ok((s, min_plane))
}
pub(crate) fn bake(
    scene: &Scene,
    cfg: &Config,
    rate: (i64, i64),
    ticks: &[u32],
    diagnostic: bool,
) -> Result<Bake, String> {
    let plan = Prepared::new(scene, cfg, rate)?;
    let mut work = plan.admit(ticks, diagnostic)?;
    let mut p: Vec<V> = plan
        .rest
        .vertices
        .iter()
        .map(|v| v.position.map(f64::from))
        .collect();
    let mut velocity = vec![cfg.initial_velocity; p.len()];
    for &i in plan.pins.keys() {
        velocity[i] = [0.; 3];
    }
    let mut poses = Vec::with_capacity(ticks.len());
    let mut receipts = Vec::with_capacity(ticks.len());
    let mut edge_max = 0f64;
    let mut bend_max = 0f64;
    let mut min_plane: Option<f64> = None;
    let mut max_pin = 0f64;
    let max_tick = *ticks.last().unwrap();
    let dt = plan.dt;
    let dx = cfg.stretch_compliance / (dt * dt);
    let db = cfg.bend_compliance / (dt * dt);
    let damping = (-cfg.velocity_damping_per_second * dt).exp();
    let mut next_sample = 0;
    let mut edge_l = vec![0.; plan.edges.len()];
    let mut hinge_l = vec![0.; plan.hinges.len()];
    let mut forces = vec![[0.; 3]; p.len()];
    for tick in 0..=max_tick {
        crate::guard::check();
        if tick > 0 {
            work.actual_solver_steps += 1;
            forces.fill([0.; 3]);
            for face in &plan.faces {
                work.triangle_pressure_evaluations += 1;
                let [a, b, c] = face.v;
                let raw = cross(sub(p[b], p[a]), sub(p[c], p[a]));
                let area = len(raw) * 0.5;
                if area < 1e-12 || area < face.area * 1e-6 {
                    return Err(bad("collapsed simulation cloth face"));
                }
                let normal = scale(raw, 1. / (area * 2.));
                let average = scale(add(add(velocity[a], velocity[b]), velocity[c]), 1. / 3.);
                let relative = sub(cfg.wind_velocity, average);
                let vn = dot(relative, normal);
                let pressure =
                    0.5 * cfg.air_density * cfg.drag_coefficient * area * vn * vn.abs() / 3.;
                let force = scale(normal, pressure);
                for i in face.v {
                    forces[i] = add(forces[i], force);
                }
            }
            let old = p.clone();
            for i in 0..p.len() {
                if plan.inverse[i] != 0. {
                    let acc = add(cfg.gravity, scale(forces[i], plan.inverse[i]));
                    velocity[i] = scale(add(velocity[i], scale(acc, dt)), damping);
                    p[i] = add(p[i], scale(velocity[i], dt));
                    if !finite(p[i]) || !finite(velocity[i]) {
                        return Err(bad("simulation integration escaped finite bounds"));
                    }
                }
            }
            for (&i, keys) in &plan.pins {
                p[i] = Prepared::pin_at(keys, tick);
                work.pin_updates += 1;
            }
            edge_l.fill(0.);
            hinge_l.fill(0.);
            for _ in 0..cfg.iterations {
                crate::guard::check();
                for (j, e) in plan.edges.iter().enumerate() {
                    let a = e.v[0];
                    let b = e.v[1];
                    let delta = sub(p[a], p[b]);
                    let length = len(delta);
                    if length < 1e-10 {
                        return Err(bad("collapsed simulated stretch edge"));
                    }
                    let g = scale(delta, 1. / length);
                    xpbd(
                        &mut p,
                        &plan.inverse,
                        &e.v,
                        &[g, scale(g, -1.)],
                        length - e.rest,
                        dx,
                        &mut edge_l[j],
                    )?;
                    work.stretch_projections += 1;
                }
                for (j, h) in plan.hinges.iter().enumerate() {
                    if j % 1024 == 0 {
                        crate::guard::check();
                    }
                    let (theta, grad) = hinge_gradient(h.v.map(|i| p[i]))?;
                    let c = wrapped(theta, h.rest)?;
                    xpbd(&mut p, &plan.inverse, &h.v, &grad, c, db, &mut hinge_l[j])?;
                    work.hinge_projections += 1;
                }
                if let Some(pl) = cfg.plane {
                    for (i, p) in p.iter_mut().enumerate() {
                        work.plane_tests += 1;
                        if plan.inverse[i] != 0. && pl.project(p) {
                            work.plane_projections += 1;
                        }
                    }
                }
            }
            // Reconstruct actual velocities after all positional constraints.
            // Frictionless inelastic normal contact: cancel inward component
            // at the plane only, preserve tangential velocity.
            for i in 0..p.len() {
                velocity[i] = scale(sub(p[i], old[i]), 1. / dt);
                if let Some(pl) = cfg.plane {
                    if plan.inverse[i] != 0.
                        && pl.gap(p[i]) == 0.
                        && pl.sign() * velocity[i][pl.axis] < 0.
                    {
                        velocity[i][pl.axis] = 0.;
                    }
                }
                if !finite(velocity[i]) {
                    return Err(bad("post-constraint velocity outside finite bounds"));
                }
            }
        }
        let mut edge_err = 0f64;
        let mut bend_err = 0f64;
        for e in &plan.edges {
            edge_err = edge_err.max((len(sub(p[e.v[0]], p[e.v[1]])) / e.rest - 1.).abs());
        }
        for h in &plan.hinges {
            bend_err = bend_err.max(wrapped(angle(h.v.map(|i| p[i]))?, h.rest)?.abs());
        }
        // Check entire actual triangle field at every tick, including late
        // folds between requested shutter samples (not a self-intersection test).
        for f in &plan.faces {
            let [a, b, c] = f.v;
            let area = len(cross(sub(p[b], p[a]), sub(p[c], p[a]))) * 0.5;
            if !area.is_finite() || area < 1e-12 || area < f.area * 1e-6 {
                return Err(bad("collapsed simulation facet between sample ticks"));
            }
        }
        let gap = cfg
            .plane
            .map(|pl| p.iter().map(|&p| pl.gap(p)).fold(f64::INFINITY, f64::min));
        if gap.is_some_and(|g| g < 0.) {
            return Err(bad("simulated fabric penetrates exact plane halfspace"));
        }
        if let Some(g) = gap {
            min_plane = Some(min_plane.map_or(g, |x| x.min(g)));
        }
        for (&i, keys) in &plan.pins {
            let err = len(sub(p[i], Prepared::pin_at(keys, tick)));
            max_pin = max_pin.max(err);
            if err != 0. {
                return Err("internal: cloth pin position not exact".into());
            }
        }
        edge_max = edge_max.max(edge_err);
        bend_max = bend_max.max(bend_err);
        if ticks.get(next_sample) == Some(&tick) {
            let (stream, native_gap) = frames(plan.rest, &p, cfg.plane)?;
            let receipt = SampleReceipt {
                tick,
                stream_sha256: stream_hash(&stream),
                max_relative_edge_length_error: edge_err,
                max_abs_dihedral_error: bend_err,
                max_speed: velocity.iter().map(|&v| len(v)).fold(0., f64::max),
                min_plane_gap: gap,
                min_native_plane_gap: native_gap,
                pinned_vertices: plan.pins.len(),
            };
            work.sample_stream_builds += 1;
            receipts.push(receipt);
            poses.push(Pose {
                positions: p.clone(),
                velocities: velocity.clone(),
                stream,
            });
            next_sample += 1;
        }
    }
    if work.actual_solver_steps != max_tick
        || work.stretch_projections
            != checked_mul(
                checked_mul(plan.edges.len() as u64, cfg.iterations as u64)?,
                max_tick as u64,
            )?
        || work.hinge_projections
            != checked_mul(
                checked_mul(plan.hinges.len() as u64, cfg.iterations as u64)?,
                max_tick as u64,
            )?
        || work.triangle_pressure_evaluations
            != checked_mul(plan.faces.len() as u64, max_tick as u64)?
        || work.sample_stream_builds != ticks.len() as u64
        || work.pin_updates != checked_mul(plan.pins.len() as u64, max_tick as u64)?
        || work.plane_tests
            != if cfg.plane.is_some() {
                checked_mul(
                    checked_mul(p.len() as u64, cfg.iterations as u64)?,
                    max_tick as u64,
                )?
            } else {
                0
            }
        || work.plane_projections > work.plane_tests
    {
        return Err("internal: cloth actual solver work mismatch".into());
    }
    Ok(Bake {
        receipt: ClothReceipt {
            source: cfg.source,
            source_instances: plan.instances,
            vertices: p.len(),
            triangles: plan.faces.len(),
            unique_stretch_edges: plan.edges.len(),
            rest_dihedral_hinges: plan.hinges.len(),
            rest_area: plan.rest_area,
            total_rest_mass: plan.total_mass,
            rate_num: rate.0,
            rate_den: rate.1,
            start_frame: cfg.start_frame,
            steps_per_frame: cfg.steps_per_frame,
            dt_seconds: dt,
            max_tick,
            max_relative_edge_length_error_all_ticks: edge_max,
            max_abs_dihedral_error_all_ticks: bend_max,
            min_plane_gap_all_ticks: min_plane,
            max_pin_error: max_pin,
            work,
            samples: receipts,
        },
        poses,
        ticks: ticks.to_vec(),
    })
}

#[derive(Clone, Debug, Serialize)]
pub(crate) struct Tap {
    pub frame: i64,
    pub tick: u32,
    pub seconds: f64,
}
pub(crate) struct ShotCloth {
    pub bake: Bake,
    pub taps: Vec<Tap>,
    pub next: usize,
}
impl ShotCloth {
    pub(crate) fn new(
        scene: &Scene,
        animation: &super::animate::Animation,
        cfg: &Config,
        rate: (i64, i64),
        first: i64,
        count: usize,
        shutter: super::scene_beauty::RegisteredShutter,
        frame_times: &[(i64, Vec<f64>)],
    ) -> Result<Self, String> {
        if scene
            .nodes
            .iter()
            .enumerate()
            .any(|(i, n)| n.source == cfg.source && animation.nodes.iter().any(|a| a.node == i))
        {
            return Err(bad("cloth instance placements must be static proper rigid transforms; simulation is source-local"));
        }
        let mut taps = Vec::new();
        let mut unique = BTreeSet::new();
        let n = shutter.samples as i128;
        let den = 2 * n * i128::from(shutter.denominator);
        if frame_times.len() != count || den == 0 {
            return Err("internal: cloth shutter plan count".into());
        }
        for (i, (frame, times)) in frame_times.iter().enumerate() {
            if *frame != first + i as i64 || times.len() != shutter.samples {
                return Err("internal: cloth shutter frame order".into());
            }
            for (j, &seconds) in times.iter().enumerate() {
                let off = if n == 1 {
                    0
                } else {
                    2 * n * i128::from(shutter.open_offset)
                        + (2 * j as i128 + 1)
                            * i128::from(shutter.close_offset - shutter.open_offset)
                };
                let tick_num = (i128::from(*frame - cfg.start_frame) * den + off)
                    * i128::from(cfg.steps_per_frame);
                if tick_num < 0 || tick_num % den != 0 {
                    return Err(bad("every exact shutter midpoint must align to a nonnegative integer simulation tick"));
                }
                let tick = u32::try_from(tick_num / den)
                    .map_err(|_| "limit_exceeded: native cloth shutter tick")?;
                if tick > MAX_TICKS {
                    return Err("limit_exceeded: native cloth shutter ticks".into());
                }
                unique.insert(tick);
                taps.push(Tap {
                    frame: *frame,
                    tick,
                    seconds,
                });
            }
        }
        let ticks = unique.into_iter().collect::<Vec<_>>();
        let bake = bake(scene, cfg, rate, &ticks, false)?;
        Ok(Self {
            bake,
            taps,
            next: 0,
        })
    }
    pub(crate) fn apply_next(&mut self, scene: &mut Scene, t: f64) -> Result<(), String> {
        let tap = self
            .taps
            .get(self.next)
            .filter(|p| p.seconds.to_bits() == t.to_bits())
            .ok_or("internal: cloth actual shutter tap order differs from exact admitted clock")?;
        let i = self
            .bake
            .ticks
            .binary_search(&tap.tick)
            .map_err(|_| "internal: cloth sampled stream not cached")?;
        let out = self.bake.poses[i].stream.clone();
        if out.vertices.len() != self.bake.receipt.vertices
            || out.indices.len() != self.bake.receipt.triangles
        {
            return Err("internal: cloth posed native topology changed".into());
        }
        scene.sources[self.bake.receipt.source] = Source::Stream { stream: out };
        self.next += 1;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn native_cloth_signed_dihedral_dual_gradient_matches_independent_central_differences_and_translation(
    ) {
        let p = [
            [0.1, -0.12, 0.03],
            [1., 0.2, 0.1],
            [0.17, 0.93, 0.25],
            [0.33, -0.71, 0.45],
        ];
        let (v, g) = hinge_gradient(p).unwrap();
        assert!((v - angle(p).unwrap()).abs() < 1e-14);
        for j in 0..4 {
            for k in 0..3 {
                let mut a = p;
                let mut b = p;
                a[j][k] += 1e-6;
                b[j][k] -= 1e-6;
                let central = (angle(a).unwrap() - angle(b).unwrap()) / 2e-6;
                assert!(
                    (central - g[j][k]).abs() < 2e-8,
                    "{j}/{k}: {} vs {}",
                    g[j][k],
                    central
                );
            }
        }
        for k in 0..3 {
            assert!(g.iter().map(|v| v[k]).sum::<f64>().abs() < 1e-12);
        }
    }
    #[test]
    fn native_cloth_xpbd_two_point_exact_compliant_correction() {
        let mut p = [[0., 0., 0.], [1.4, 0., 0.]];
        let inv = [1., 0.5];
        let grad = [[-1., 0., 0.], [1., 0., 0.]];
        let mut lambda = 0.;
        let c = 0.4;
        let alpha = 0.3;
        let d = -c / (1.0 + 0.5 + alpha);
        xpbd(&mut p, &inv, &[0, 1], &grad, c, alpha, &mut lambda).unwrap();
        assert!((lambda - d).abs() < 1e-15);
        assert!((p[0][0] + d).abs() < 1e-15);
        assert!((p[1][0] - (1.4 + 0.5 * d)).abs() < 1e-15);
    }
    fn scene() -> Scene {
        let v = |x: f64, y: f64| serde_json::json!({"position":[x,y,0.],"normal":[0.,0.,1.],"uv":[x,y],"tangent":[1.,0.,0.,1.]});
        serde_json::from_value(serde_json::json!({
            "sources":[{"kind":"stream","stream":{"vertices":[v(0.,0.),v(1.,0.),v(1.,1.),v(0.,1.)],"indices":[[0,1,2],[0,2,3]]}}],
            "nodes":[{"source":0,"material":0,"world":[[1,0,0,0],[0,1,0,0],[0,0,1,3],[0,0,0,1]]}],
            "materials":[{"albedo":[0.5,0.4,0.3],"metallic":0,"roughness":0.5,"base":null,"metal_rough":null,"occlusion":null,"normal":null,"ao_strength":1,"normal_scale":1,"double_sided":true}],
            "lights":[],"camera":{"eye":[0,0,0],"pan":0,"tilt":0,"roll":0,"sensor_height":1,"focal_length":1,"near":0.1}
        })).unwrap()
    }
    fn config() -> Config {
        Config {
            source: 0,
            start_frame: 0,
            steps_per_frame: 4,
            iterations: 4,
            surface_density: 2.,
            stretch_compliance: 1e-4,
            bend_compliance: 1e-3,
            gravity: [0., 9.8, 0.],
            initial_velocity: [0.1, 0., 0.],
            velocity_damping_per_second: 0.,
            wind_velocity: [0.; 3],
            air_density: 0.,
            drag_coefficient: 0.,
            pins: vec![],
            plane: None,
        }
    }
    #[test]
    fn native_cloth_uniform_freefall_exact_discrete_gravity_and_plane_pins() {
        let s = scene();
        let mut c = config();
        let ticks = [0, 1, 4, 8];
        let b = bake(&s, &c, (25, 1), &ticks, true).unwrap();
        // Two half-unit rest triangles at density two yield analytic mass
        // two. Each triangle is distributed in thirds to its three vertices;
        // their finite IEEE sum need not be bit-exact at the binade boundary.
        // Permit only two representable lower-side ULPs of reduction error.
        assert!((b.receipt.total_rest_mass - 2.).abs() <= 2. * f64::EPSILON);
        assert_eq!(b.receipt.unique_stretch_edges, 5);
        assert_eq!(b.receipt.rest_dihedral_hinges, 1);
        let Source::Stream { stream } = &s.sources[0] else {
            unreachable!()
        };
        for (pose, tick) in b.poses.iter().zip(ticks) {
            let n = tick as f64;
            let dt = 0.01;
            let expected = [0.1 * dt * n, 9.8 * dt * dt * n * (n + 1.) / 2., 0.];
            for (i, &p) in pose.positions.iter().enumerate() {
                let rest = stream.vertices[i].position.map(f64::from);
                assert!(len(sub(sub(p, rest), expected)) < 1e-11);
            }
        }
        c.initial_velocity = [0.; 3];
        c.gravity = [0., 0., 9.8];
        c.plane = Some(Plane {
            axis: 2,
            positive: false,
            offset: -0.125,
            thickness: 0.,
        });
        c.pins = vec![Pin {
            vertex: 0,
            keys: vec![
                PinKey {
                    tick: 0,
                    position: [0., 0., 0.],
                },
                PinKey {
                    tick: 10,
                    position: [0.1, 0., 0.],
                },
            ],
        }];
        let b = bake(&s, &c, (25, 1), &[0, 10, 32], true).unwrap();
        assert_eq!(b.receipt.max_pin_error, 0.);
        assert!(b.receipt.work.plane_projections > 0);
        for p in &b.poses {
            assert!(p.stream.vertices.iter().all(|v| v.position[2] <= 0.125));
        }
        assert_eq!(b.poses[2].positions[0], [0.1, 0., 0.]);
    }
}
