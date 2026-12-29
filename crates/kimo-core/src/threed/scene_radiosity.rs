//! Reciprocal finite-area, multi-bounce diffuse radiosity on actual opaque
//! one-sided native triangles. The solved unknown is constant emitted plus
//! reflected radiance per actual triangle. The symmetric represented exchange
//! matrix and represented areas define the discrete equation; no claim of an
//! exact continuous transport integral, specular transport, or path tracing.
use super::{
    admit_total_rays, bounded_vec, cross, dot, sub, Geometry, Ray, Role, Scene, TextureSet,
    MAX_TRAVERSAL, V3,
};
use serde::{Deserialize, Serialize};

const MAX_PATCHES: usize = 128;
const MAX_VERTICES: usize = 8192;
const MAX_PAIR_CANDIDATES: u64 = 4_194_304;
const MAX_SOLVE_TERMS: u64 = 16_000_000;
const MAX_EMISSION: f64 = 1_000_000.;
const PI: f64 = std::f64::consts::PI;
fn bad(s: &str) -> String {
    format!("invalid_native_radiosity: {s}")
}
pub(super) fn mul(a: u64, b: u64) -> Result<u64, String> {
    a.checked_mul(b)
        .ok_or("limit_exceeded: native radiosity work product".into())
}
pub(super) fn add(a: u64, b: u64) -> Result<u64, String> {
    a.checked_add(b)
        .ok_or("limit_exceeded: native radiosity work sum".into())
}
fn length(v: V3) -> f64 {
    v[0].hypot(v[1]).hypot(v[2])
}
fn finite_positive(x: f64) -> bool {
    x.is_finite() && x >= 0.
}

// Directed-rounding enclosure of nonnegative represented F64 inputs. The
// exact discrete equation is Gij/Ai where the SAME represented Gij is stored
// symmetrically, not independently rounded directed form factors.
fn add_up(a: f64, b: f64) -> f64 {
    if a == 0. {
        b
    } else if b == 0. {
        a
    } else {
        (a + b).next_up()
    }
}
fn add_down(a: f64, b: f64) -> f64 {
    if a == 0. {
        b
    } else if b == 0. {
        a
    } else {
        (a + b).next_down().max(0.)
    }
}
fn mul_up(a: f64, b: f64) -> f64 {
    if a == 0. || b == 0. {
        0.
    } else {
        (a * b).next_up()
    }
}
fn mul_down(a: f64, b: f64) -> f64 {
    if a == 0. || b == 0. {
        0.
    } else {
        (a * b).next_down().max(0.)
    }
}
fn div_up(a: f64, b: f64) -> f64 {
    if a == 0. {
        0.
    } else {
        (a / b).next_up()
    }
}
fn div_down(a: f64, b: f64) -> f64 {
    if a == 0. {
        0.
    } else {
        (a / b).next_down().max(0.)
    }
}
fn sub_up(a: f64, b: f64) -> f64 {
    if a <= b {
        0.
    } else {
        (a - b).next_up()
    }
}
fn sub_down(a: f64, b: f64) -> f64 {
    if a <= b {
        0.
    } else {
        (a - b).next_down().max(0.)
    }
}
#[derive(Clone, Copy, Default, Debug)]
struct Bounds {
    lo: f64,
    hi: f64,
}
impl Bounds {
    fn point(x: f64) -> Self {
        Self { lo: x, hi: x }
    }
    fn add(self, b: Self) -> Self {
        Self {
            lo: add_down(self.lo, b.lo),
            hi: add_up(self.hi, b.hi),
        }
    }
    fn mul(self, b: Self) -> Self {
        Self {
            lo: mul_down(self.lo, b.lo),
            hi: mul_up(self.hi, b.hi),
        }
    }
    fn div(self, b: f64) -> Self {
        Self {
            lo: div_down(self.lo, b),
            hi: div_up(self.hi, b),
        }
    }
    // The exact difference is known nonnegative (physical row admission).
    fn nonnegative_sub(self, b: Self) -> Self {
        Self {
            lo: sub_down(self.lo, b.hi),
            hi: sub_up(self.hi, b.lo),
        }
    }
    fn residual(self, x: f64) -> f64 {
        sub_up(self.hi, x).max(sub_up(x, self.lo))
    }
    fn distance(self, b: Self) -> f64 {
        sub_up(self.hi, b.lo).max(sub_up(b.hi, self.lo))
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct RadiosityMaterial {
    pub material: usize,
    pub reflectance_rgb: V3,
    pub emitted_radiance: V3,
}
#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct RadiosityConfig {
    pub subdivisions: usize,
    pub max_iterations: usize,
    pub max_absolute_error: f64,
}
#[derive(Clone, Copy, Debug)]
pub(super) struct Plan {
    pub patches: usize,
    pub samples_per_patch: usize,
    pub all_samples: u64,
    pub pair_candidates: u64,
    pub solver_terms: u64,
}
#[derive(Clone, Debug, Default, Serialize)]
pub(crate) struct ExchangeStats {
    pub tested_triangle_pairs: u64,
    pub mutually_facing_possible_pairs: u64,
    pub quadrature_candidates: u64,
    pub positive_finite_connections: u64,
    pub blocked_finite_connections: u64,
    pub visible_finite_connections: u64,
    pub planned_pair_candidates: u64,
    pub minimum_admitted_separation_over_cell_diameters: Option<f64>,
    pub actual_exchange_traversal_work: u64,
}
#[derive(Clone, Debug, Serialize)]
pub(crate) struct PatchReceipt {
    pub triangle: usize,
    pub material: usize,
    pub actual_world_points: [V3; 3],
    pub geometric_normal: V3,
    pub area: f64,
    pub sample_count: usize,
    pub cell_diameter: f64,
    pub reflectance_rgb: V3,
    pub emitted_radiance: V3,
    pub first_reflection_radiance: V3,
    pub converged_radiance: V3,
    pub represented_exchange_row_sum: f64,
    pub certified_row_sum_upper: f64,
}
#[derive(Clone, Debug, Serialize)]
pub(crate) struct Energy {
    pub emitted_flux_rgb: V3,
    pub escaped_flux_rgb: V3,
    pub absorbed_flux_rgb: V3,
    pub nominal_balance_residual_rgb: V3,
    pub certified_balance_abs_upper_rgb: V3,
    pub equation_residual_flux_upper: f64,
}
#[derive(Clone, Debug, Serialize)]
pub(crate) struct SolveReceipt {
    pub patch_count: usize,
    pub samples_per_patch: usize,
    pub total_samples: u64,
    pub exchange_matrix: Vec<Vec<f64>>,
    pub patches: Vec<PatchReceipt>,
    pub exchange_stats: ExchangeStats,
    pub iterations: usize,
    pub rhs_evaluations: usize,
    pub planned_solver_terms: u64,
    pub actual_solver_terms: u64,
    pub contraction_upper: f64,
    pub residual_abs_upper: f64,
    pub discrete_radiance_error_upper: f64,
    pub requested_absolute_error: f64,
    pub energy: Energy,
}
#[derive(Clone)]
struct Patch {
    points: [V3; 3],
    normal: V3,
    material: usize,
    area: f64,
    diameter: f64,
    samples: Vec<V3>,
    rho: V3,
    emission: V3,
}
pub(super) struct Solved {
    pub geometry: Geometry,
    patches: Vec<Patch>,
    radiance: Vec<V3>,
    pub receipt: SolveReceipt,
}

fn material_for(
    scene: &Scene,
    bindings: &[RadiosityMaterial],
) -> Result<Vec<RadiosityMaterial>, String> {
    if scene.materials.is_empty()
        || scene.materials.len() > 64
        || bindings.len() != scene.materials.len()
    {
        return Err(bad(
            "one explicit diffuse reflectance/emission binding per used scene material required",
        ));
    }
    let mut out = vec![None; scene.materials.len()];
    let mut used = vec![false; scene.materials.len()];
    for node in &scene.nodes {
        *used
            .get_mut(node.material)
            .ok_or_else(|| bad("native node material index out of range"))? = true;
    }
    if used.contains(&false) {
        return Err(bad("all bound materials must be instantiated"));
    }
    for &m in bindings {
        let slot = out
            .get_mut(m.material)
            .ok_or_else(|| bad("radiosity material index out of range"))?;
        if slot.is_some()
            || m.reflectance_rgb
                .iter()
                .any(|x| !x.is_finite() || !(0. ..=0.95).contains(x))
            || m.emitted_radiance
                .iter()
                .any(|x| !x.is_finite() || !(0. ..=MAX_EMISSION).contains(x))
        {
            return Err(bad("unique bounded Lambertian reflectance <=0.95 and nonnegative finite emission required"));
        }
        let surface = &scene.materials[m.material];
        if surface.double_sided
            || surface.metallic != 0.
            || surface.roughness != 1.
            || surface.albedo != m.reflectance_rgb
            || [
                &surface.base,
                &surface.metal_rough,
                &surface.occlusion,
                &surface.normal,
            ]
            .iter()
            .any(|s| s.is_some())
        {
            return Err(bad("explicit one-sided untextured pure diffuse material: albedo equals reflectance, metallic 0, roughness 1"));
        }
        *slot = Some(m);
    }
    out.into_iter()
        .map(|x| x.ok_or_else(|| bad("missing diffuse material binding")))
        .collect()
}
pub(super) fn plan(
    scene: &Scene,
    materials: &[RadiosityMaterial],
    cfg: RadiosityConfig,
) -> Result<Plan, String> {
    if !matches!(cfg.subdivisions, 1 | 2 | 4 | 8 | 16)
        || !(1..=128).contains(&cfg.max_iterations)
        || !cfg.max_absolute_error.is_finite()
        || !(1e-12..=100.).contains(&cfg.max_absolute_error)
    {
        return Err(bad("equal-area subdivisions 1/2/4/8/16, 1..128 iterations and absolute tolerance 1e-12..100 required"));
    }
    if scene.sources.is_empty()
        || scene.sources.len() > 64
        || scene.nodes.is_empty()
        || scene.nodes.len() > 128
        || !scene.lights.is_empty()
    {
        return Err(bad("bounded static explicit native geometry and self-emission only; no direct lights or environment"));
    }
    material_for(scene, materials)?;
    let (mut vertices, mut triangles) = (0usize, 0usize);
    let mut counts = Vec::with_capacity(scene.sources.len());
    for s in &scene.sources {
        let (v, t) = match s {
            super::super::scene::Source::Stream { stream } => {
                (stream.vertices.len(), stream.indices.len())
            }
            super::super::scene::Source::Primitive { primitive } => primitive.counts()?,
            _ => return Err(bad("explicit opaque native primitive/indexed stream only")),
        };
        vertices = vertices
            .checked_add(v)
            .ok_or("limit_exceeded: radiosity source vertices")?;
        triangles = triangles
            .checked_add(t)
            .ok_or("limit_exceeded: radiosity source triangles")?;
        if vertices > MAX_VERTICES || triangles > MAX_PATCHES {
            return Err("limit_exceeded: native radiosity source topology".into());
        }
        counts.push((v, t));
    }
    let (mut v, mut t) = (0usize, 0usize);
    let mut used = vec![false; counts.len()];
    for node in &scene.nodes {
        let &(nv, nt) = counts
            .get(node.source)
            .ok_or_else(|| bad("native node source index out of range"))?;
        used[node.source] = true;
        v = v
            .checked_add(nv)
            .ok_or("limit_exceeded: radiosity instance vertices")?;
        t = t
            .checked_add(nt)
            .ok_or("limit_exceeded: radiosity instance triangles")?;
        if v > MAX_VERTICES || t > MAX_PATCHES {
            return Err("limit_exceeded: native radiosity actual instanced topology".into());
        }
    }
    if used.contains(&false) || t == 0 {
        return Err(bad(
            "all authored finite patch sources must be instantiated",
        ));
    }
    let samples_per_patch = cfg.subdivisions * cfg.subdivisions;
    let all_samples = mul(t as u64, samples_per_patch as u64)?;
    let pairs = mul(t as u64, (t - 1) as u64)? / 2;
    let pair_candidates = mul(
        pairs,
        mul(samples_per_patch as u64, samples_per_patch as u64)?,
    )?;
    let solver_terms = mul(
        mul(mul(t as u64, t as u64)?, 3)?,
        (cfg.max_iterations + 2) as u64,
    )?;
    if pair_candidates > MAX_PAIR_CANDIDATES || solver_terms > MAX_SOLVE_TERMS {
        return Err(
            "limit_exceeded: native radiosity finite pair quadrature or iterative solve work"
                .into(),
        );
    }
    // Every admitted directed endpoint candidate and solve term has a
    // conservative separate bound before any geometry construction.
    let bytes = t
        .checked_mul(t)
        .and_then(|n| n.checked_mul(8 * 3))
        .and_then(|n| n.checked_add(all_samples as usize * std::mem::size_of::<V3>()))
        .and_then(|n| n.checked_add(v * 256 + t * 1024))
        .ok_or("limit_exceeded: radiosity geometry/matrix memory")?;
    crate::resource_limits::reserve(bytes)?;
    super::super::scene::validate(scene)?;
    Ok(Plan {
        patches: t,
        samples_per_patch,
        all_samples,
        pair_candidates,
        solver_terms,
    })
}

fn build_patches(
    g: &Geometry,
    scene: &Scene,
    bindings: &[RadiosityMaterial],
    n: usize,
    plan: Plan,
) -> Result<Vec<Patch>, String> {
    let roles = material_for(scene, bindings)?;
    let mut patches = Vec::with_capacity(plan.patches);
    for id in 0..g.triangles.len() {
        crate::guard::check();
        let face = &g.triangles[id];
        let points = g.index.triangle_points(id);
        let e1 = sub(points[1], points[0]);
        let e2 = sub(points[2], points[0]);
        let normal = face.geometric;
        let twice_area = length(cross(e1, e2));
        let lengths = [length(e1), length(e2), length(sub(points[2], points[1]))];
        let diameter = lengths.into_iter().fold(0., f64::max) / n as f64;
        let shortest = lengths.into_iter().fold(f64::INFINITY, f64::min);
        if !finite_positive(twice_area)
            || twice_area <= 1e-8 * lengths[0] * lengths[1]
            || !finite_positive(diameter)
            || diameter <= 0.
            || points.iter().any(|&p| !bounded_vec(p))
        {
            return Err(bad(
                "degenerate/poorly conditioned actual native patch triangle",
            ));
        }
        let mut samples = Vec::with_capacity(plan.samples_per_patch);
        let mut insert = |u: f64, v: f64| -> Result<(), String> {
            let offset: V3 = std::array::from_fn(|j| u * e1[j] + v * e2[j]);
            let p: V3 = std::array::from_fn(|j| points[0][j] + offset[j]);
            let represented = sub(p, points[0]);
            if !bounded_vec(p)
                || (0..3).any(|j| (represented[j] - offset[j]).abs() > shortest / n as f64 * 1e-7)
            {
                return Err(bad(
                    "actual interior quadrature sample exceeds supported coordinate precision",
                ));
            }
            samples.push(p);
            Ok(())
        };
        for i in 0..n {
            for j in 0..n - i {
                insert(
                    (i as f64 + 1. / 3.) / n as f64,
                    (j as f64 + 1. / 3.) / n as f64,
                )?;
                if i + j + 1 < n {
                    insert(
                        (i as f64 + 2. / 3.) / n as f64,
                        (j as f64 + 2. / 3.) / n as f64,
                    )?;
                }
            }
        }
        if samples.len() != plan.samples_per_patch {
            return Err("internal: actual radiosity sample lattice mismatch".into());
        }
        let material = scene.nodes[face.surface].material;
        let role = roles[material];
        patches.push(Patch {
            points,
            normal,
            material,
            area: 0.5 * twice_area,
            diameter,
            samples,
            rho: role.reflectance_rgb,
            emission: role.emitted_radiance,
        });
    }
    if patches.len() != plan.patches {
        return Err("internal: actual native radiosity triangle count mismatch".into());
    }
    Ok(patches)
}

fn plane_range(a: &Patch, b: &Patch) -> (f64, f64) {
    b.points
        .iter()
        .map(|&p| dot(a.normal, sub(p, a.points[0])))
        .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), q| {
            (lo.min(q), hi.max(q))
        })
}
fn interval_gap(a: (f64, f64), b: (f64, f64)) -> f64 {
    (a.0 - b.1).max(b.0 - a.1).max(0.)
}
fn separation(a: &Patch, b: &Patch, ab: (f64, f64), ba: (f64, f64)) -> f64 {
    // Conservative lower bound from separating face planes or AABB intervals.
    // This is intentionally stricter than a sample-only distance check:
    // touching/ambiguous near-field positive pairs refuse, not silently
    // normalized or integrated by an unresolved point surrogate.
    let range = |p: &Patch, j: usize| {
        p.points
            .iter()
            .map(|v| v[j])
            .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), q| {
                (lo.min(q), hi.max(q))
            })
    };
    let axis_gap: V3 = std::array::from_fn(|j| interval_gap(range(a, j), range(b, j)));
    let normal_gap = |r: (f64, f64)| r.0.max(-r.1).max(0.);
    let scale = 1.
        + a.points
            .iter()
            .chain(&b.points)
            .flatten()
            .map(|v| v.abs())
            .fold(0., f64::max);
    (length(axis_gap).max(normal_gap(ab)).max(normal_gap(ba)) - 256. * f64::EPSILON * scale).max(0.)
}
fn exchange(
    g: &Geometry,
    p: &[Patch],
    plan: Plan,
    work: &mut u64,
) -> Result<(Vec<Vec<f64>>, ExchangeStats), String> {
    let n = p.len();
    let mut matrix = vec![vec![0.; n]; n];
    let mut stats = ExchangeStats {
        planned_pair_candidates: plan.pair_candidates,
        ..Default::default()
    };
    let before = *work;
    for i in 0..n {
        for j in i + 1..n {
            crate::guard::check();
            stats.tested_triangle_pairs += 1;
            let (a, b) = (&p[i], &p[j]);
            let ab = plane_range(a, b);
            let ba = plane_range(b, a);
            if ab.1 <= 0. || ba.1 <= 0. {
                continue;
            } // physically nonpositive flat projected cosines
            stats.mutually_facing_possible_pairs += 1;
            let gap = separation(a, b, ab, ba);
            let min_gap = a.diameter + b.diameter;
            if !gap.is_finite() || gap < min_gap {
                return Err(bad("underresolved or contacting mutually facing finite patch pair; smaller cells or separated geometry required"));
            }
            let ratio = gap / min_gap;
            stats.minimum_admitted_separation_over_cell_diameters = Some(
                stats
                    .minimum_admitted_separation_over_cell_diameters
                    .map_or(ratio, |x| x.min(ratio)),
            );
            let wa = a.area / a.samples.len() as f64;
            let wb = b.area / b.samples.len() as f64;
            let mut gij = 0.;
            for &s in &a.samples {
                for &t in &b.samples {
                    stats.quadrature_candidates += 1;
                    let delta = sub(t, s);
                    let d = length(delta);
                    let square = d * d;
                    if !square.is_finite() || square <= 0. {
                        return Err(bad("nonrepresentable actual finite pair segment"));
                    }
                    if d < min_gap {
                        return Err(bad(
                            "actual quadrature pair violates admitted cell separation",
                        ));
                    }
                    let dir = delta.map(|v| v / d);
                    let ca = dot(a.normal, dir).clamp(0., 1.);
                    let cb = (-dot(b.normal, dir)).clamp(0., 1.);
                    if ca == 0. || cb == 0. {
                        continue;
                    }
                    stats.positive_finite_connections += 1;
                    let ray = Ray {
                        origin: s,
                        direction: dir,
                        t_min: 0.,
                        t_max: d,
                    };
                    if g.index
                        .closest(&ray, work, |id| id != i && id != j)?
                        .is_some()
                    {
                        stats.blocked_finite_connections += 1;
                        continue;
                    }
                    stats.visible_finite_connections += 1;
                    let term = wa * wb / square * ca * cb / PI;
                    if !finite_positive(term) {
                        return Err(bad("nonfinite reciprocal finite area exchange term"));
                    }
                    gij += term;
                }
            }
            if !finite_positive(gij) {
                return Err(bad("nonfinite reciprocal finite area exchange"));
            }
            // The identical represented scalar is authoritative both ways.
            matrix[i][j] = gij;
            matrix[j][i] = gij;
        }
    }
    stats.actual_exchange_traversal_work = before - *work;
    if stats.tested_triangle_pairs != n as u64 * (n as u64 - 1) / 2
        || stats.quadrature_candidates
            != mul(
                stats.mutually_facing_possible_pairs,
                mul(plan.samples_per_patch as u64, plan.samples_per_patch as u64)?,
            )?
        || stats.quadrature_candidates > plan.pair_candidates
        || stats.positive_finite_connections > stats.quadrature_candidates
        || stats.visible_finite_connections + stats.blocked_finite_connections
            != stats.positive_finite_connections
    {
        return Err("internal: actual reciprocal pair/evaluation accounting mismatch".into());
    }
    Ok((matrix, stats))
}

struct Rows {
    nominal: Vec<f64>,
    nominal_area: Vec<f64>,
    upper: Vec<f64>,
    area_exchange: Vec<Bounds>,
    q: f64,
}
fn rows(p: &[Patch], g: &[Vec<f64>]) -> Result<Rows, String> {
    let mut result = Rows {
        nominal: Vec::new(),
        nominal_area: Vec::new(),
        upper: Vec::new(),
        area_exchange: Vec::new(),
        q: 0.,
    };
    if g.len() != p.len() || g.iter().any(|r| r.len() != p.len()) {
        return Err("internal: finite reciprocal exchange matrix dimensions mismatch".into());
    }
    for (i, row) in g.iter().enumerate() {
        if row[i] != 0.
            || row
                .iter()
                .enumerate()
                .any(|(j, &x)| !finite_positive(x) || x.to_bits() != g[j][i].to_bits())
        {
            return Err(
                "internal: finite reciprocal represented exchange symmetry/diagonal failed".into(),
            );
        }
        let mut sum = Bounds::default();
        let mut nominal = 0.;
        for &x in row {
            sum = sum.add(Bounds::point(x));
            nominal += x;
        }
        let fraction = sum.div(p[i].area);
        if !finite_positive(fraction.hi) || fraction.hi > 1. {
            return Err(bad(
                "finite quadrature form factor row exceeds unity (no clipping or renormalization)",
            ));
        }
        result.nominal.push(nominal / p[i].area);
        result.nominal_area.push(nominal);
        result.upper.push(fraction.hi);
        result.area_exchange.push(sum);
        for rho in p[i].rho {
            result.q = result.q.max(mul_up(rho, fraction.hi));
        }
    }
    if !result.q.is_finite() || result.q >= 1. {
        return Err(bad("discrete diffuse system is not a contraction"));
    }
    Ok(result)
}

fn incoming(row: &[f64], l: &[V3], c: usize) -> (f64, Bounds) {
    let (mut total, mut b) = (0., Bounds::default());
    for (&g, l) in row.iter().zip(l) {
        total += g * l[c];
        b = b.add(Bounds::point(g).mul(Bounds::point(l[c])));
    }
    (total, b)
}
fn rhs(p: &[Patch], g: &[Vec<f64>], l: &[V3]) -> Result<(Vec<V3>, f64), String> {
    let mut next = Vec::with_capacity(p.len());
    let mut residual = 0f64;
    for i in 0..p.len() {
        crate::guard::check();
        let mut n = [0.; 3];
        for c in 0..3 {
            let (s, b) = incoming(&g[i], l, c);
            n[c] = p[i].emission[c] + p[i].rho[c] * (s / p[i].area);
            let rb = Bounds::point(p[i].emission[c])
                .add(Bounds::point(p[i].rho[c]).mul(b.div(p[i].area)));
            residual = residual.max(rb.residual(l[i][c]));
            if !finite_positive(n[c]) || !finite_positive(residual) || !finite_positive(rb.hi) {
                return Err(bad(
                    "nonfinite discrete diffuse iteration or residual enclosure",
                ));
            }
        }
        next.push(n);
    }
    Ok((next, residual))
}

fn energy(
    p: &[Patch],
    g: &[Vec<f64>],
    row: &Rows,
    l: &[V3],
    residual: f64,
) -> Result<Energy, String> {
    let mut e = Energy {
        emitted_flux_rgb: [0.; 3],
        escaped_flux_rgb: [0.; 3],
        absorbed_flux_rgb: [0.; 3],
        nominal_balance_residual_rgb: [0.; 3],
        certified_balance_abs_upper_rgb: [0.; 3],
        equation_residual_flux_upper: 0.,
    };
    let pi = Bounds {
        lo: PI.next_down(),
        hi: PI.next_up(),
    };
    let area_upper = p.iter().fold(0., |s, q| add_up(s, q.area));
    e.equation_residual_flux_upper = mul_up(mul_up(pi.hi, area_upper), residual);
    for c in 0..3 {
        let (mut em, mut es, mut ab) = (Bounds::default(), Bounds::default(), Bounds::default());
        for i in 0..p.len() {
            let a = p[i].area;
            let (sum, inc) = incoming(&g[i], l, c);
            let escape_area = Bounds::point(a).nonnegative_sub(row.area_exchange[i]);
            let absorption = Bounds::point(1.).nonnegative_sub(Bounds::point(p[i].rho[c]));
            em = em.add(Bounds::point(a).mul(Bounds::point(p[i].emission[c])));
            es = es.add(escape_area.mul(Bounds::point(l[i][c])));
            ab = ab.add(absorption.mul(inc));
            e.emitted_flux_rgb[c] += PI * a * p[i].emission[c];
            e.escaped_flux_rgb[c] += PI * (a - row.nominal_area[i]) * l[i][c];
            e.absorbed_flux_rgb[c] += PI * (1. - p[i].rho[c]) * sum;
        }
        e.nominal_balance_residual_rgb[c] =
            e.emitted_flux_rgb[c] - e.escaped_flux_rgb[c] - e.absorbed_flux_rgb[c];
        e.certified_balance_abs_upper_rgb[c] = em.mul(pi).distance(es.add(ab).mul(pi));
        if !e.nominal_balance_residual_rgb[c].is_finite()
            || !finite_positive(e.certified_balance_abs_upper_rgb[c])
        {
            return Err(bad("nonfinite radiosity discrete energy accounting"));
        }
    }
    if !finite_positive(e.equation_residual_flux_upper) {
        return Err(bad("nonfinite radiosity energy residual flux bound"));
    }
    Ok(e)
}
fn solve_matrix(
    p: &[Patch],
    matrix: Vec<Vec<f64>>,
    exchange_stats: ExchangeStats,
    plan: Plan,
    cfg: RadiosityConfig,
) -> Result<(Vec<V3>, SolveReceipt), String> {
    let row = rows(p, &matrix)?;
    let denom = (1. - row.q).next_down();
    if denom <= 0. {
        return Err(bad("unrepresentable positive contraction denominator"));
    }
    let mut l: Vec<V3> = p.iter().map(|p| p.emission).collect();
    let mut first = None;
    let (mut final_res, mut final_error, mut iterations) = (0., f64::INFINITY, 0usize);
    for iteration in 0..=cfg.max_iterations {
        let (next, residual) = rhs(p, &matrix, &l)?;
        if first.is_none() {
            first = Some(next.clone());
        }
        let bound = div_up(residual, denom);
        final_res = residual;
        final_error = bound;
        iterations = iteration;
        if bound <= cfg.max_absolute_error {
            break;
        }
        if iteration == cfg.max_iterations {
            return Err(bad("diffuse finite discrete contraction tolerance not achieved within admitted iteration limit"));
        }
        // This update is deterministic and nonnegative. The a-posteriori
        // interval residual certificate covers every actual F64 rounding.
        l = next;
    }
    if !finite_positive(final_error) || final_error > cfg.max_absolute_error {
        return Err("internal: diffuse radiosity residual certificate failed".into());
    }
    let e = energy(p, &matrix, &row, &l, final_res)?;
    let first = first.ok_or("internal: missing first reflection")?;
    let patches = p
        .iter()
        .enumerate()
        .map(|(i, q)| PatchReceipt {
            triangle: i,
            material: q.material,
            actual_world_points: q.points,
            geometric_normal: q.normal,
            area: q.area,
            sample_count: q.samples.len(),
            cell_diameter: q.diameter,
            reflectance_rgb: q.rho,
            emitted_radiance: q.emission,
            first_reflection_radiance: first[i],
            converged_radiance: l[i],
            represented_exchange_row_sum: row.nominal[i],
            certified_row_sum_upper: row.upper[i],
        })
        .collect();
    let actual_solver_terms = mul(
        mul(mul(plan.patches as u64, plan.patches as u64)?, 3)?,
        (iterations + 2) as u64,
    )?;
    if actual_solver_terms > plan.solver_terms {
        return Err("internal: radiosity solver exceeded planned terms".into());
    }
    let receipt = SolveReceipt {
        patch_count: p.len(),
        samples_per_patch: plan.samples_per_patch,
        total_samples: plan.all_samples,
        exchange_matrix: matrix,
        patches,
        exchange_stats,
        iterations,
        rhs_evaluations: iterations + 1,
        planned_solver_terms: plan.solver_terms,
        actual_solver_terms,
        contraction_upper: row.q,
        residual_abs_upper: final_res,
        discrete_radiance_error_upper: final_error,
        requested_absolute_error: cfg.max_absolute_error,
        energy: e,
    };
    Ok((l, receipt))
}

pub(super) fn prepare(
    scene: &Scene,
    bindings: &[RadiosityMaterial],
    cfg: RadiosityConfig,
    plan: Plan,
    work: &mut u64,
) -> Result<Solved, String> {
    let textures = TextureSet::prepare(&[], 0)?;
    let roles = vec![Role::Ordinary; scene.materials.len()];
    let geometry = Geometry::compile(scene, &textures, &roles)?
        .ok_or_else(|| bad("no actual instantiated finite patch geometry"))?;
    let patches = build_patches(&geometry, scene, bindings, cfg.subdivisions, plan)?;
    let (matrix, exchange_stats) = exchange(&geometry, &patches, plan, work)?;
    let (radiance, receipt) = solve_matrix(&patches, matrix, exchange_stats, plan, cfg)?;
    Ok(Solved {
        geometry,
        patches,
        radiance,
        receipt,
    })
}
pub(crate) fn diagnostic(
    scene: &Scene,
    bindings: &[RadiosityMaterial],
    cfg: RadiosityConfig,
) -> Result<SolveReceipt, String> {
    let plan = plan(scene, bindings, cfg)?;
    admit_total_rays(plan.pair_candidates)?;
    let mut work = MAX_TRAVERSAL;
    Ok(prepare(scene, bindings, cfg, plan, &mut work)?.receipt)
}

#[derive(Clone, Debug, Default, Serialize)]
pub(crate) struct ReceiverStats {
    pub groups_tested: u64,
    pub sample_candidates: u64,
    pub positive_finite_connections: u64,
    pub blocked_finite_connections: u64,
    pub visible_finite_connections: u64,
    pub max_addition_rgb: V3,
    pub max_discrete_addition_error_upper: f64,
}
impl Solved {
    pub(super) fn triangle_count(&self) -> usize {
        self.patches.len()
    }
    pub(super) fn radiance(&self, id: usize) -> V3 {
        self.radiance[id]
    }
    pub(super) fn emitted(&self, id: usize) -> V3 {
        self.patches[id].emission
    }
    /// Global conservative receiver-plane support: all actual vertices are
    /// strictly camera-facing, any plane point is at least one source cell
    /// diameter away. This rejects underresolved near-field before decoding.
    pub(super) fn validate_receiver(
        &self,
        plane: &super::shadow_catcher::Plane,
    ) -> Result<(), String> {
        let center = plane.screen_point(0.5, 0.5);
        for p in &self.patches {
            for &q in &p.points {
                if !plane.strictly_front(q) || dot(plane.n, sub(q, center)) < p.diameter {
                    return Err(bad("actual geometry crosses/behind photographic plane or unresolved finite receiver separation"));
                }
            }
        }
        Ok(())
    }
    pub(super) fn receiver(
        &self,
        point: V3,
        normal: V3,
        rho: V3,
        stats: &mut ReceiverStats,
        work: &mut u64,
    ) -> Result<V3, String> {
        if !bounded_vec(point) {
            return Err(bad(
                "photographic receiver outside supported coordinate bounds",
            ));
        }
        if rho == [0.; 3] {
            return Ok([0.; 3]);
        }
        let mut addition = [0.; 3];
        let mut error_weight = 0.;
        for (id, p) in self.patches.iter().enumerate() {
            stats.groups_tested += 1;
            let l = self.radiance[id];
            // For exactly zero solved radiance there is no computed addition.
            // Still trace finite geometry if the certified discrete error is
            // nonzero, to conservatively bound any true converged contribution.
            if l == [0.; 3] && self.receipt.discrete_radiance_error_upper == 0. {
                continue;
            }
            if dot(p.normal, sub(point, p.points[0])) <= 0. {
                continue;
            }
            let weight = p.area / p.samples.len() as f64;
            for &t in &p.samples {
                stats.sample_candidates += 1;
                let delta = sub(t, point);
                let d = length(delta);
                let square = d * d;
                if !square.is_finite() || square <= 0. || d < p.diameter {
                    return Err(bad("unresolved actual photographic source connection"));
                }
                let dir = delta.map(|v| v / d);
                let emit = (-dot(p.normal, dir)).clamp(0., 1.);
                let receive = dot(normal, dir).clamp(0., 1.);
                if emit == 0. || receive == 0. {
                    continue;
                }
                stats.positive_finite_connections += 1;
                let ray = Ray {
                    origin: point,
                    direction: dir,
                    t_min: 0.,
                    t_max: d,
                };
                if self
                    .geometry
                    .index
                    .closest(&ray, work, |q| q != id)?
                    .is_some()
                {
                    stats.blocked_finite_connections += 1;
                    continue;
                }
                stats.visible_finite_connections += 1;
                let fac = weight / square * emit * receive / PI;
                if !finite_positive(fac) {
                    return Err(bad("nonfinite photographic projected diffuse addition"));
                }
                error_weight = add_up(error_weight, fac);
                for c in 0..3 {
                    addition[c] += rho[c] * l[c] * fac;
                }
            }
        }
        let max_rho = rho.into_iter().fold(0., f64::max);
        let propagated = mul_up(
            mul_up(max_rho, error_weight),
            self.receipt.discrete_radiance_error_upper,
        );
        if addition.iter().any(|v| !finite_positive(*v)) || !finite_positive(propagated) {
            return Err(bad(
                "nonfinite photographic diffuse addition or discrete error bound",
            ));
        }
        for c in 0..3 {
            stats.max_addition_rgb[c] = stats.max_addition_rgb[c].max(addition[c]);
        }
        stats.max_discrete_addition_error_upper =
            stats.max_discrete_addition_error_upper.max(propagated);
        Ok(addition)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn patch(area: f64, rho: V3, emission: V3) -> Patch {
        Patch {
            points: [[0.; 3]; 3],
            normal: [0., 0., 1.],
            material: 0,
            area,
            diameter: 1.,
            samples: vec![[0.; 3]],
            rho,
            emission,
        }
    }
    #[test]
    fn native_radiosity_exact_discrete_reciprocity_two_patch_solve() {
        let p = [
            patch(2., [0.6, 0.4, 0.2], [1., 0.3, 0.1]),
            patch(3., [0.7, 0.5, 0.3], [0.1, 0.2, 0.3]),
        ];
        let g = vec![vec![0., 0.5], vec![0.5, 0.]];
        let plan = Plan {
            patches: 2,
            samples_per_patch: 1,
            all_samples: 2,
            pair_candidates: 1,
            solver_terms: 2 * 2 * 3 * 66,
        };
        let cfg = RadiosityConfig {
            subdivisions: 1,
            max_iterations: 64,
            max_absolute_error: 1e-10,
        };
        let (l, r) = solve_matrix(&p, g, ExchangeStats::default(), plan, cfg).unwrap();
        for c in 0..3 {
            let a = p[0].rho[c] * 0.5 / p[0].area;
            let b = p[1].rho[c] * 0.5 / p[1].area;
            let x = (p[0].emission[c] + a * p[1].emission[c]) / (1. - a * b);
            let y = p[1].emission[c] + b * x;
            assert!((l[0][c] - x).abs() <= r.discrete_radiance_error_upper + 1e-15);
            assert!((l[1][c] - y).abs() <= r.discrete_radiance_error_upper + 1e-15);
            assert!(r.energy.nominal_balance_residual_rgb[c].abs() < 1e-8);
        }
        assert!(r.iterations > 1 && r.discrete_radiance_error_upper <= cfg.max_absolute_error);
        assert_eq!(
            r.exchange_matrix[0][1].to_bits(),
            r.exchange_matrix[1][0].to_bits()
        );
    }
    #[test]
    fn native_radiosity_refuses_nonconservative_rows_and_unmet_accuracy() {
        let p = [patch(1., [0.95; 3], [1.; 3]), patch(1., [0.95; 3], [0.; 3])];
        assert!(rows(&p, &[vec![0., 1.01], vec![1.01, 0.]]).is_err());
        let plan = Plan {
            patches: 2,
            samples_per_patch: 1,
            all_samples: 2,
            pair_candidates: 1,
            solver_terms: 36,
        };
        let cfg = RadiosityConfig {
            subdivisions: 1,
            max_iterations: 1,
            max_absolute_error: 1e-12,
        };
        assert!(solve_matrix(
            &p,
            vec![vec![0., 0.9], vec![0.9, 0.]],
            ExchangeStats::default(),
            plan,
            cfg
        )
        .is_err());
    }
}
