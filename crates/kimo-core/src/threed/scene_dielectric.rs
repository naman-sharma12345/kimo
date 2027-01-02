//! One explicitly bounded homogeneous closed convex optical medium.
//! Geometry is the actual world-space triangle mesh, not a screen distortion
//! or reconstructed surface. Refraction uses certified FACET normals.
use super::{bounded_vec, cross, dot, sub, unit, Geometry, Hit, Ray, Role, Scene, Stats, V3};
use crate::threed::scene_environment::Prepared;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy, Debug)]
pub(super) struct Glass {
    pub ior: f64,
    pub absorption: V3,
    pub max_segments: usize,
    pub max_absolute_error: f64,
}
impl Glass {
    pub fn validate(self) -> Result<Self, String> {
        if !self.ior.is_finite()
            || !(1. ..=3.).contains(&self.ior)
            || self
                .absorption
                .iter()
                .any(|a| !a.is_finite() || !(0. ..=1e6).contains(a))
            || !(1..=128).contains(&self.max_segments)
            || !self.max_absolute_error.is_finite()
            || !(1e-12..=1e-2).contains(&self.max_absolute_error)
        {
            return Err("invalid_dielectric: IOR 1..3, RGB absorption 0..1e6 per scene unit, max_segments 1..128, absolute radiance error 1e-12..1e-2 required".into());
        }
        Ok(self)
    }
}
#[derive(Clone, Copy)]
struct Plane {
    p: V3,
    n: V3,
}
impl Plane {
    fn signed(self, p: V3) -> (f64, f64) {
        let q = sub(p, self.p);
        let d = dot(q, self.n);
        // Actual mesh positions are represented f32 promoted to f64. Use
        // local differences; only numerical roundoff (not a scene-space
        // artistic epsilon) is admitted on a support plane.
        let tol = 128. * f64::EPSILON * (0..3).map(|i| (q[i] * self.n[i]).abs()).sum::<f64>();
        (d, tol)
    }
}
#[derive(Clone, Copy)]
struct EdgeUse {
    face: usize,
    opposite: usize,
    from: usize,
    to: usize,
}
pub(super) struct Certified {
    profile: Glass,
    edge_flags: Vec<[bool; 3]>,
    max_exterior: V3,
}
fn len(v: V3) -> f64 {
    v[0].hypot(v[1]).hypot(v[2])
}
fn key(p: V3) -> [u64; 3] {
    p.map(|x| if x == 0. { 0 } else { x.to_bits() })
}

impl Certified {
    pub fn certify(
        g: &Geometry,
        scene: &Scene,
        env: Option<&Prepared>,
    ) -> Result<Option<Self>, String> {
        let count = (0..g.triangles.len())
            .filter(|&i| matches!(g.role(i), Role::Dielectric(_)))
            .count();
        if count == 0 {
            return Ok(None);
        }
        if !(4..=4096).contains(&count) {
            return Err(
                "limit_exceeded: closed convex dielectric needs 4..4096 actual triangles".into(),
            );
        }
        let other = g.triangles.len() - count;
        // Bound topology proof memory before collecting any glass index list.
        crate::resource_limits::reserve(count * 1024 + g.triangles.len() * 4)?;
        let ids: Vec<_> = (0..g.triangles.len())
            .filter(|&i| matches!(g.role(i), Role::Dielectric(_)))
            .collect();
        let Role::Dielectric(profile) = g.role(ids[0]) else {
            unreachable!()
        };
        let mut welded = BTreeMap::<[u64; 3], usize>::new();
        let mut verts = Vec::<V3>::new();
        let mut edges = BTreeMap::<(usize, usize), Vec<EdgeUse>>::new();
        let mut links = BTreeMap::<usize, Vec<(usize, usize)>>::new();
        let mut distinct = BTreeSet::new();
        let mut planes = Vec::with_capacity(ids.len());
        for &id in &ids {
            crate::guard::check();
            let points = g.index.triangle_points(id);
            let a = sub(points[1], points[0]);
            let b = sub(points[2], points[0]);
            if len(cross(a, b)) <= 1e-8 * len(a) * len(b) {
                return Err(
                    "invalid_dielectric: poorly conditioned or degenerate glass triangle".into(),
                );
            }
            let mut f = [0; 3];
            for i in 0..3 {
                let p = points[i];
                let k = key(p);
                f[i] = *welded.entry(k).or_insert_with(|| {
                    let n = verts.len();
                    verts.push(p);
                    n
                });
            }
            let mut sorted = f;
            sorted.sort_unstable();
            if sorted[0] == sorted[1] || sorted[1] == sorted[2] || !distinct.insert(sorted) {
                return Err("invalid_dielectric: collapsed or duplicate welded face".into());
            }
            for i in 0..3 {
                let (from, to) = (f[(i + 1) % 3], f[(i + 2) % 3]);
                let use_ = EdgeUse {
                    face: id,
                    opposite: i,
                    from,
                    to,
                };
                let incident = edges.entry((from.min(to), from.max(to))).or_default();
                if incident.len() >= 2 {
                    return Err("invalid_dielectric: nonmanifold welded edge".into());
                }
                incident.push(use_);
                links.entry(f[i]).or_default().push((from, to));
            }
            planes.push(Plane {
                p: points[0],
                n: g.triangles[id].geometric,
            });
        }
        if verts.len() < 4 || verts.len() > 4096 {
            return Err(
                "limit_exceeded: closed convex dielectric needs 4..4096 unique welded vertices"
                    .into(),
            );
        }
        let cert = (ids.len() as u64)
            .checked_mul(verts.len() as u64 + 3 * other as u64)
            .ok_or("limit_exceeded: dielectric certification work")?;
        if cert > 32_000_000 || cert > crate::resource_limits::current().max_samples {
            return Err(
                "limit_exceeded: closed convex dielectric support/exterior certification work"
                    .into(),
            );
        }
        if verts.len() as i64 - edges.len() as i64 + ids.len() as i64 != 2 {
            return Err("invalid_dielectric: closed welded genus-zero boundary required".into());
        }
        let mut neighbors = BTreeMap::<usize, Vec<usize>>::new();
        let mut edge_flags = vec![[false; 3]; g.triangles.len()];
        for e in edges.values() {
            let [a, b] = e.as_slice() else {
                return Err("invalid_dielectric: open boundary edge".into());
            };
            if a.from != b.to || a.to != b.from {
                return Err("invalid_dielectric: glass boundary winding is inconsistent".into());
            }
            neighbors.entry(a.face).or_default().push(b.face);
            neighbors.entry(b.face).or_default().push(a.face);
            // Within a coplanar triangulated face the optical normal is
            // unique. Exact optical creases/vertices are singular interfaces.
            let sharp = dot(g.triangles[a.face].geometric, g.triangles[b.face].geometric)
                < 1. - 32. * f64::EPSILON;
            edge_flags[a.face][a.opposite] = sharp;
            edge_flags[b.face][b.opposite] = sharp;
        }
        let mut seen = BTreeSet::new();
        let mut todo = vec![ids[0]];
        while let Some(i) = todo.pop() {
            if seen.insert(i) {
                todo.extend(neighbors[&i].iter().copied());
            }
        }
        if seen.len() != ids.len() {
            return Err("invalid_dielectric: disconnected glass boundary".into());
        }
        // Each welded vertex's incident link must be one closed loop, not
        // multiple pinched sheets sharing only a position.
        for link in links.values() {
            let mut adj = BTreeMap::<usize, Vec<usize>>::new();
            for &(a, b) in link {
                adj.entry(a).or_default().push(b);
                adj.entry(b).or_default().push(a);
            }
            if adj.values().any(|v| v.len() != 2 || v[0] == v[1]) {
                return Err("invalid_dielectric: nonmanifold glass vertex link".into());
            }
            let mut visited = BTreeSet::new();
            let mut todo = vec![*adj.keys().next().unwrap()];
            while let Some(i) = todo.pop() {
                if visited.insert(i) {
                    todo.extend(adj[&i].iter().copied());
                }
            }
            if visited.len() != adj.len() {
                return Err("invalid_dielectric: pinched glass vertex link".into());
            }
        }
        let center: V3 =
            std::array::from_fn(|i| verts.iter().map(|v| v[i]).sum::<f64>() / verts.len() as f64);
        for plane in &planes {
            crate::guard::check();
            let (d, tol) = plane.signed(center);
            if d >= -tol {
                return Err("invalid_dielectric: convex glass requires strict interior and outward orientation".into());
            }
            for &v in &verts {
                let (d, tol) = plane.signed(v);
                if d > tol {
                    return Err(
                        "invalid_dielectric: glass mesh is not convex at a support plane".into(),
                    );
                }
            }
        }
        // Every glass vertex must lie strictly beyond the near plane.
        // This simultaneously certifies camera exterior and no clipped entry.
        for &v in &verts {
            let z = scene.camera.view(v)?[2];
            if z <= scene.camera.near + 64. * f64::EPSILON * z.abs().max(scene.camera.near).max(1.)
            {
                return Err("unsupported_dielectric: near plane clips or lies inside glass; entire medium must be beyond near".into());
            }
        }
        let mut max_exterior = env
            .map(Prepared::max_escape_radiance)
            .transpose()?
            .unwrap_or([0.; 3]);
        for i in 0..g.triangles.len() {
            let Role::Emission(rgb) = g.role(i) else {
                continue;
            };
            if i % 64 == 0 {
                crate::guard::check();
            }
            let pts = g.index.triangle_points(i);
            if !planes.iter().any(|p| {
                pts.iter().all(|&v| {
                    let (d, tol) = p.signed(v);
                    d > tol
                })
            }) {
                return Err("unsupported_dielectric: exterior triangle not strictly separated from closed convex glass by a support plane (intersecting/touching or ambiguous)".into());
            }
            for j in 0..3 {
                max_exterior[j] = max_exterior[j].max(rgb[j]);
            }
        }
        Ok(Some(Self {
            profile,
            edge_flags,
            max_exterior,
        }))
    }

    fn interface(
        &self,
        g: &Geometry,
        hit: &Hit,
        ray: &Ray,
        inside: bool,
    ) -> Result<Interface, String> {
        let bsum = hit.barycentric.iter().sum::<f64>();
        if !bsum.is_finite() || bsum <= 0. {
            return Err("invalid_dielectric: invalid optical hit barycentrics".into());
        }
        let b = hit.barycentric.map(|v| v / bsum);
        if (0..3).any(|i| b[i] <= 64. * f64::EPSILON && self.edge_flags[hit.triangle][i]) {
            return Err("unsupported_dielectric: exact optical edge or corner has no unique interface normal".into());
        }
        let verts = g.index.triangle_points(hit.triangle);
        let p: V3 = std::array::from_fn(|j| (0..3).map(|i| verts[i][j] * b[i]).sum());
        let outward = g.triangles[hit.triangle].geometric;
        let n = if inside { outward.map(|v| -v) } else { outward };
        let i = unit(ray.direction)?;
        if dot(n, i) >= 0. || !bounded_vec(p) {
            return Err(
                "invalid_dielectric: optical ray reached wrong interface side or invalid point"
                    .into(),
            );
        }
        let error: V3 = std::array::from_fn(|j| {
            (0..3).map(|i| (verts[i][j] * b[i]).abs()).sum::<f64>() * 16. * f64::EPSILON
        });
        Ok(Interface {
            p,
            n,
            i,
            error,
            triangle: hit.triangle,
        })
    }

    fn exterior(
        &self,
        g: &Geometry,
        env: Option<&Prepared>,
        ray: &Ray,
        skip: usize,
        work: &mut u64,
    ) -> Result<V3, String> {
        if let Some(hit) = g.closest_except(ray, work, Some(skip))? {
            return match g.role(hit.triangle){
                Role::Emission(rgb)=>Ok(rgb),
                _=>Err("unsupported_dielectric: exterior optical ray hit non-emissive or re-entered dielectric geometry".into())
            };
        }
        if let Some(env) = env {
            env.escape_radiance(ray.direction)
        } else {
            Ok([0.; 3])
        }
    }
    /// Every possible exterior source must have a caller-certified bound,
    /// including a finite camera-projected photographic radiance screen.
    pub fn include_exterior_bound(&mut self, bound: V3) -> Result<(), String> {
        if bound
            .iter()
            .any(|x| !x.is_finite() || *x < 0. || *x > f32::MAX as f64)
        {
            return Err("invalid_dielectric: invalid photographic exterior radiance bound".into());
        }
        for j in 0..3 {
            self.max_exterior[j] = self.max_exterior[j].max(bound[j]);
        }
        Ok(())
    }
    fn exterior_query(
        at: &Interface,
        dir: V3,
        incident_side: bool,
        stats: &mut Stats,
        work: &mut u64,
        query: &mut impl FnMut(&Ray, usize, &mut u64) -> Result<V3, String>,
    ) -> Result<V3, String> {
        let ray = Ray {
            origin: at.offset(incident_side)?,
            direction: dir,
            t_min: 0.,
            t_max: 4e9,
        };
        stats.dielectric_exterior_rays += 1;
        query(&ray, at.triangle, work)
    }
    fn omitted(&self, throughput: V3) -> f64 {
        (0..3)
            .map(|j| throughput[j] * self.max_exterior[j])
            .fold(0., f64::max)
    }
    fn finish(&self, rgb: V3, bound: f64, stats: &mut Stats) -> Result<V3, String> {
        if rgb
            .iter()
            .any(|v| !v.is_finite() || *v < 0. || *v > f32::MAX as f64)
        {
            return Err("invalid_dielectric: optical radiance overflow".into());
        }
        stats.dielectric_max_omitted_radiance = stats.dielectric_max_omitted_radiance.max(bound);
        Ok(rgb)
    }

    pub fn trace(
        &self,
        g: &Geometry,
        hit: &Hit,
        ray: &Ray,
        env: Option<&Prepared>,
        stats: &mut Stats,
        work: &mut u64,
    ) -> Result<V3, String> {
        self.trace_with_exterior(g, hit, ray, stats, work, |r, skip, w| {
            self.exterior(g, env, r, skip, w)
        })
    }

    /// The same certified convex optical path, with an explicitly supplied
    /// bounded exterior-radiance query. No independent approximate Fresnel
    /// or screen-space optical model is introduced.
    pub fn trace_with_exterior(
        &self,
        g: &Geometry,
        hit: &Hit,
        ray: &Ray,
        stats: &mut Stats,
        work: &mut u64,
        mut query: impl FnMut(&Ray, usize, &mut u64) -> Result<V3, String>,
    ) -> Result<V3, String> {
        stats.dielectric_primary_hits += 1;
        let mut current = self.interface(g, hit, ray, false)?;
        let entry = split(current.i, current.n, 1., self.profile.ior)?;
        let mut rgb = [0.; 3];
        if entry.r > 0. {
            let e = Self::exterior_query(&current, entry.reflected, true, stats, work, &mut query)?;
            for j in 0..3 {
                rgb[j] = entry.r * e[j];
            }
        }
        let mut throughput = [1. - entry.r; 3];
        let Some(mut direction) = entry.transmitted else {
            return self.finish(rgb, 0., stats);
        };
        let mut incident_side = false; // entry transmission into the medium
        for _ in 0..self.profile.max_segments {
            let bound = self.omitted(throughput);
            if bound <= self.profile.max_absolute_error {
                return self.finish(rgb, bound, stats);
            }
            let ray = Ray {
                origin: current.offset(incident_side)?,
                direction,
                t_min: 0.,
                t_max: 4e9,
            };
            stats.dielectric_internal_segments += 1;
            let hit = g
                .index
                .closest(&ray, work, |id| {
                    id != current.triangle && matches!(g.role(id), Role::Dielectric(_))
                })?
                .ok_or("invalid_dielectric: internal ray did not hit a closed boundary")?;
            let exit = self.interface(g, &hit, &ray, true)?;
            let distance = len(sub(exit.p, current.p));
            if distance <= 0. || !distance.is_finite() {
                return Err("invalid_dielectric: degenerate internal optical segment".into());
            }
            for j in 0..3 {
                throughput[j] *= (-self.profile.absorption[j] * distance).exp();
            }
            let bound = self.omitted(throughput);
            if bound <= self.profile.max_absolute_error {
                return self.finish(rgb, bound, stats);
            }
            let split = split(exit.i, exit.n, self.profile.ior, 1.)?;
            if let Some(outward) = split.transmitted {
                if split.r < 1. {
                    let rad = Self::exterior_query(&exit, outward, false, stats, work, &mut query)?;
                    // Entry and exit radiance eta-squared factors cancel in
                    // the same exterior medium. Reflected internal segments
                    // do not change refractive index. No extra cosine or
                    // distance factor is applied to exterior radiance.
                    for j in 0..3 {
                        rgb[j] += throughput[j] * (1. - split.r) * rad[j];
                    }
                }
            } else {
                stats.dielectric_tir_events += 1;
            }
            for j in 0..3 {
                throughput[j] *= split.r;
            }
            current = exit;
            direction = split.reflected;
            incident_side = true;
        }
        let bound = self.omitted(throughput);
        if bound > self.profile.max_absolute_error {
            return Err(format!("limit_exceeded: dielectric remaining absolute HDR radiance bound {bound:e} exceeds requested {:e} after {} internal segments",self.profile.max_absolute_error,self.profile.max_segments));
        }
        self.finish(rgb, bound, stats)
    }
}

struct Interface {
    p: V3,
    n: V3,
    i: V3,
    error: V3,
    triangle: usize,
}
impl Interface {
    fn offset(&self, incident: bool) -> Result<V3, String> {
        let n = if incident { self.n } else { self.n.map(|v| -v) };
        let delta = dot(n.map(f64::abs), self.error);
        let p = std::array::from_fn(|j| {
            let x = self.p[j] + n[j] * delta;
            if n[j] > 0. {
                x.next_up()
            } else if n[j] < 0. {
                x.next_down()
            } else {
                x
            }
        });
        if !bounded_vec(p) || dot(sub(p, self.p), n) <= 0. {
            return Err("invalid_dielectric: optical interface origin not representable".into());
        }
        Ok(p)
    }
}
struct Split {
    r: f64,
    reflected: V3,
    transmitted: Option<V3>,
}
fn split(i: V3, n: V3, n1: f64, n2: f64) -> Result<Split, String> {
    let cos = -dot(i, n);
    if cos <= 0. || !cos.is_finite() {
        return Err("invalid_dielectric: incident ray outside optical hemisphere".into());
    }
    let cos = cos.min(1.);
    let reflected = unit(std::array::from_fn(|j| i[j] + 2. * cos * n[j]))?;
    if n1 == n2 {
        return Ok(Split {
            r: 0.,
            reflected,
            transmitted: Some(i),
        });
    }
    let eta = n1 / n2;
    let sin2 = eta * eta * (1. - cos) * (1. + cos);
    if sin2 >= 1. {
        return Ok(Split {
            r: 1.,
            reflected,
            transmitted: None,
        });
    }
    let ct = (1. - sin2).sqrt();
    let rs = (n1 * cos - n2 * ct) / (n1 * cos + n2 * ct);
    let rp = (n2 * cos - n1 * ct) / (n2 * cos + n1 * ct);
    let r = (0.5 * (rs * rs + rp * rp)).clamp(0., 1.);
    let transmitted = unit(std::array::from_fn(|j| {
        eta * i[j] + (eta * cos - ct) * n[j]
    }))?;
    if dot(transmitted, n) >= 0. {
        return Err("invalid_dielectric: unresolved grazing transmitted ray".into());
    }
    Ok(Split {
        r,
        reflected,
        transmitted: Some(transmitted),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exact_normal_and_snell_and_total_internal_reflection() {
        let n = [0., 0., -1.];
        let x = split([0., 0., 1.], n, 1., 1.5).unwrap();
        assert!((x.r - 0.04).abs() < 1e-15);
        assert_eq!(x.transmitted, Some([0., 0., 1.]));
        assert_eq!(x.reflected, [0., 0., -1.]);
        let angle = 30f64.to_radians();
        let q = split([angle.sin(), 0., angle.cos()], n, 1., 1.5).unwrap();
        let d = q.transmitted.unwrap();
        assert!((d[0] - 1. / 3.).abs() < 1e-15);
        let internal = 70.53f64.to_radians();
        let tir = split([internal.sin(), 0., internal.cos()], n, 1.5, 1.).unwrap();
        assert_eq!(tir.r, 1.);
        assert!(tir.transmitted.is_none());
        let vacuum = split([angle.sin(), 0., angle.cos()], n, 1., 1.).unwrap();
        assert_eq!(vacuum.r, 0.);
        assert_eq!(vacuum.transmitted, Some([angle.sin(), 0., angle.cos()]));
    }
}
