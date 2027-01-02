//! Deterministic direct radiance from real transformed mesh triangles.
//! No inferred light from an ordinary/emission-only material, no path bounce.
use super::{bounded_vec, cross, dot, sub, Geometry, Ray, Role, Scene, ShadingPoint, Stats, V3};
use crate::threed::pbr;
const MAX_MESH_SAMPLES: usize = 8192;

#[derive(Clone, Copy, Debug)]
pub(super) struct Emitter {
    pub radiance: V3,
    pub subdivisions: usize,
}
impl Emitter {
    pub fn validate(self) -> Result<Self, String> {
        if self
            .radiance
            .iter()
            .any(|v| !v.is_finite() || !(0. ..=1e9).contains(v))
            || !matches!(self.subdivisions, 1 | 2 | 4 | 8 | 16 | 32)
        {
            return Err("invalid_mesh_emitter: finite nonnegative RGB radiance <=1e9 and subdivisions 1/2/4/8/16/32 required".into());
        }
        Ok(self)
    }
    fn samples(self) -> usize {
        self.subdivisions * self.subdivisions
    }
}

/// Conservative source-count admission before scene geometry/primitive
/// tessellation. Each node instance contributes its actual source topology.
pub(super) fn planned_samples(scene: &Scene, roles: &[Role]) -> Result<usize, String> {
    let mut total = 0usize;
    let mut active = 0usize;
    for node in &scene.nodes {
        let Some(Role::MeshEmitter(emitter)) = roles.get(node.material).copied() else {
            continue;
        };
        if scene.materials[node.material].double_sided {
            return Err("unsupported_mesh_emitter: one-sided native winding required for both emission and camera visibility".into());
        }
        let faces =
            match &scene.sources[node.source] {
                super::super::scene::Source::Primitive { primitive } => primitive.counts()?.1,
                super::super::scene::Source::Stream { stream } => stream.indices.len(),
                _ => return Err(
                    "unsupported_mesh_emitter: explicit native primitive/stream source required"
                        .into(),
                ),
            };
        if faces == 0 {
            return Err("invalid_mesh_emitter: emitter contains no triangles".into());
        }
        let n = faces
            .checked_mul(emitter.samples())
            .ok_or("limit_exceeded: mesh emitter sample count")?;
        total = total
            .checked_add(n)
            .ok_or("limit_exceeded: mesh emitter sample count")?;
        if total > MAX_MESH_SAMPLES {
            return Err(
                "limit_exceeded: native mesh emitters max8192 finite triangle samples".into(),
            );
        }
        if emitter.radiance != [0.; 3] {
            active += n;
        }
    }
    Ok(active)
}
fn length(v: V3) -> f64 {
    v[0].hypot(v[1]).hypot(v[2])
}
fn segment_distance(p: V3, a: V3, b: V3) -> f64 {
    let e = sub(b, a);
    let t = (dot(sub(p, a), e) / dot(e, e)).clamp(0., 1.);
    length(sub(sub(p, a), e.map(|v| v * t)))
}
/// Distance to the actual finite triangle, not the plane and not the closest
/// quadrature point. An off-axis coplanar receiver is not a near-field collision.
fn triangle_distance(p: V3, points: [V3; 3], normal: V3, plane: f64) -> f64 {
    if (0..3).all(|i| {
        dot(
            cross(sub(points[(i + 1) % 3], points[i]), sub(p, points[i])),
            normal,
        ) >= 0.
    }) {
        plane.abs()
    } else {
        (0..3)
            .map(|i| segment_distance(p, points[i], points[(i + 1) % 3]))
            .fold(f64::INFINITY, f64::min)
    }
}
fn centroids(n: usize, mut f: impl FnMut(f64, f64) -> Result<(), String>) -> Result<(), String> {
    // Exact equal-area subdivision into n² small triangles. Their barycentric
    // centroid samples integrate affine functions exactly and converge area
    // transport without random noise, Duffy bias or vertex singularities.
    for i in 0..n {
        for j in 0..n - i {
            f(
                (i as f64 + 1. / 3.) / n as f64,
                (j as f64 + 1. / 3.) / n as f64,
            )?;
            if i + j + 1 < n {
                f(
                    (i as f64 + 2. / 3.) / n as f64,
                    (j as f64 + 2. / 3.) / n as f64,
                )?;
            }
        }
    }
    Ok(())
}
struct Group {
    triangle: usize,
    points: [V3; 3],
    normal: V3,
    positions: Vec<V3>,
    radiance: V3,
    weight: f64,
    min_gap: f64,
}
/// Exact actual geometric work for a photographed Lambertian receiver.
#[derive(Clone, Copy, Debug, Default, serde::Serialize)]
pub(crate) struct MeshReceiverStats {
    pub groups_tested: u64,
    pub sample_candidates: u64,
    pub shadow_rays: u64,
    pub blocked_rays: u64,
}
#[derive(Default)]
pub(super) struct MeshLights {
    groups: Vec<Group>,
    pub samples: usize,
    pub active_triangles: usize,
    pub active_area: f64,
}
impl MeshLights {
    pub fn build(g: &Geometry, planned: usize) -> Result<Self, String> {
        crate::resource_limits::reserve(
            planned * (std::mem::size_of::<V3>() + std::mem::size_of::<Group>()),
        )?;
        let mut result = Self::default();
        for id in 0..g.triangles.len() {
            let Role::MeshEmitter(emitter) = g.role(id) else {
                continue;
            };
            crate::guard::check();
            if emitter.radiance == [0.; 3] {
                continue;
            }
            let points = g.index.triangle_points(id);
            let e1 = sub(points[1], points[0]);
            let e2 = sub(points[2], points[0]);
            let cross_length = length(cross(e1, e2));
            let lengths = [length(e1), length(e2), length(sub(points[2], points[1]))];
            let longest = lengths.into_iter().fold(0., f64::max);
            let shortest = lengths.into_iter().fold(f64::INFINITY, f64::min);
            let area = 0.5 * cross_length;
            let n = emitter.subdivisions;
            let weight = area / emitter.samples() as f64;
            let min_gap = longest / n as f64; // one full finite sample-cell diameter
            if !weight.is_finite()
                || weight <= 0.
                || min_gap <= 0.
                || !min_gap.is_finite()
                || cross_length <= 1e-8 * lengths[0] * lengths[1]
            {
                return Err(
                    "invalid_mesh_emitter: degenerate/poorly conditioned actual world triangle"
                        .into(),
                );
            }
            let expected = result
                .samples
                .checked_add(emitter.samples())
                .ok_or("limit_exceeded: actual mesh emitter sample count")?;
            if expected > planned {
                return Err(
                    "internal: mesh emitter actual topology exceeded admitted sample count".into(),
                );
            }
            let mut positions = Vec::new();
            positions
                .try_reserve_exact(emitter.samples())
                .map_err(|e| format!("mesh emitter allocation: {e}"))?;
            centroids(n, |u, v| {
                let offset: V3 = std::array::from_fn(|j| u * e1[j] + v * e2[j]);
                let p: V3 = std::array::from_fn(|j| points[0][j] + offset[j]);
                let represented = sub(p, points[0]);
                if !bounded_vec(p)
                    || (0..3)
                        .any(|j| (represented[j] - offset[j]).abs() > shortest / n as f64 * 1e-7)
                {
                    return Err("invalid_mesh_emitter: interior sample position outside supported world precision".into());
                }
                positions.push(p);
                Ok(())
            })?;
            if positions.len() != emitter.samples() {
                return Err("internal: triangle quadrature count mismatch".into());
            }
            result.groups.push(Group {
                triangle: id,
                points,
                normal: g.triangles[id].geometric,
                positions,
                radiance: emitter.radiance,
                weight,
                min_gap,
            });
            result.samples = expected;
            result.active_triangles += 1;
            result.active_area += area;
        }
        if result.samples != planned {
            return Err(
                "internal: mesh emitter actual topology differed from admitted exact sample count"
                    .into(),
            );
        }
        Ok(result)
    }

    /// Radiometric irradiance on an explicit analytic photographic plane.
    /// Uses the exact same actual transformed emitter triangles, geometric
    /// normals, equal-area samples, near-field certificate and target-face
    /// finite visibility as mesh GGX. The analytic receiver is not a BVH
    /// triangle; its exact intersection is the connection origin. All real
    /// and virtual opaque geometry, including emitter's other triangles,
    /// can block it. No artificial ambient, inverse-distance twice or
    /// reconstructed photographic material is used.
    pub fn receiver_irradiance(
        &self, point:V3, normal:V3, g:&Geometry,
        stats:&mut MeshReceiverStats, work:&mut u64,
    )->Result<V3,String>{
        if !bounded_vec(point) {return Err("invalid_photographic_mesh_light: receiver point outside world bounds".into());}
        let mut rgb=[0.;3];
        for group in &self.groups {
            stats.groups_tested+=1;
            let plane=dot(group.normal,sub(point,group.points[0]));
            if plane<0. {continue;}
            let gap=triangle_distance(point,group.points,group.normal,plane);
            if !gap.is_finite()||gap==0.{return Err("invalid_mesh_emitter: photographic receiver intersects actual emitter triangle".into());}
            if plane==0.{continue;}
            if gap<group.min_gap{
                return Err("invalid_mesh_emitter: photographic receiver too close to finite triangle for sample grid; increase subdivisions or separate emitter".into());
            }
            for &position in &group.positions{
                stats.sample_candidates+=1;
                let delta=sub(position,point);let distance=length(delta);let square=distance*distance;
                if square<=0.||!square.is_finite(){return Err("invalid_mesh_emitter: photographic sample distance outside representable integration scale".into());}
                let direction=delta.map(|v|v/distance);
                let emit=(-dot(group.normal,direction)).clamp(0.,1.);
                let receive=dot(normal,direction).clamp(0.,1.);
                if emit==0.||receive==0.{continue;}
                let ray=Ray{origin:point,direction,t_min:0.,t_max:distance};
                stats.shadow_rays+=1;
                if g.index.closest(&ray,work,|id|id!=group.triangle)?.is_some(){
                    stats.blocked_rays+=1;continue;
                }
                // Integrate Le cos(theta_e) cos(theta_r) dA / |p-e|^2.
                let fac=group.weight/square*emit*receive;
                if !fac.is_finite()||fac<0.{return Err("invalid_mesh_emitter: projected photographic irradiance overflow".into());}
                for j in 0..3{rgb[j]+=group.radiance[j]*fac;}
            }
        }
        if rgb.iter().any(|v|!v.is_finite()||*v<0.){return Err("invalid_mesh_emitter: nonfinite photographic irradiance".into());}
        Ok(rgb)
    }

    /// Add physical mesh direct terms after the unchanged analytic/dome beam
    /// kernel. Target triangle is excluded from its own finite visibility
    /// segment, never its draw, mesh, adjacent triangles or other emitters.
    pub fn add_direct(
        &self,
        p: &ShadingPoint,
        g: &Geometry,
        rgb: &mut V3,
        stats: &mut Stats,
        work: &mut u64,
    ) -> Result<(), String> {
        for group in &self.groups {
            let plane = dot(group.normal, sub(p.p, group.points[0]));
            if plane < 0. {
                continue;
            }
            let gap = triangle_distance(p.p, group.points, group.normal, plane);
            if !gap.is_finite() || gap == 0. {
                return Err(
                    "invalid_mesh_emitter: receiver intersects actual emitter triangle".into(),
                );
            }
            if plane == 0. {
                continue;
            } // physical zero emitted projected cosine
            if gap < group.min_gap {
                return Err("invalid_mesh_emitter: receiver too close to finite triangle for its sample grid; increase subdivisions or separate emitter".into());
            }
            for &position in &group.positions {
                let d = sub(position, p.p);
                let dist = length(d);
                let square = dist * dist;
                if square <= 0. || !square.is_finite() {
                    return Err("invalid_mesh_emitter: sample distance outside representable integration scale".into());
                }
                let dir = d.map(|v| v / dist);
                let emit = (-dot(group.normal, dir)).clamp(0., 1.);
                let nl = dot(p.n, dir).max(0.);
                if emit == 0. || nl == 0. || dot(p.g, dir) <= 0. {
                    continue;
                }
                let q = sub(position, p.origin);
                let shadow_dist = length(q);
                if !shadow_dist.is_finite()
                    || shadow_dist == 0.
                    || dot(q, dir) <= 0.
                    || dot(q, p.g) <= 0.
                    || dot(group.normal, sub(p.origin, group.points[0])) <= 0.
                {
                    return Err(
                        "invalid_mesh_emitter: shadow origin intersects finite emitter tolerance"
                            .into(),
                    );
                }
                // No point beyond the emitter can occlude this connection.
                // All other actual same-draw geometry remains a real blocker.
                let ray = Ray {
                    origin: p.origin,
                    direction: q.map(|v| v / shadow_dist),
                    t_min: 0.,
                    t_max: shadow_dist,
                };
                stats.shadow_rays += 1;
                stats.mesh_shadow_rays += 1;
                if g.index
                    .closest(&ray, work, |id| id != p.triangle && id != group.triangle)?
                    .is_some()
                {
                    stats.blocked_rays += 1;
                    stats.mesh_blocked_rays += 1;
                    continue;
                }
                let fac = group.weight / square * emit;
                if !fac.is_finite() || fac < 0. {
                    return Err("invalid_mesh_emitter: projected irradiance overflow".into());
                }
                let f = pbr::sample(&p.material, p.n, dir, p.view)?;
                for j in 0..3 {
                    rgb[j] += (f.diffuse[j] + f.specular[j]) * (group.radiance[j] * fac) * nl;
                }
            }
        }
        Ok(())
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn equal_area_centroids_integrate_affine_barycentric_terms_exactly() {
        for n in [1, 2, 4, 8, 16, 32] {
            let mut count = 0usize;
            let mut sum = [0f64; 3];
            centroids(n, |u, v| {
                assert!(u > 0. && v > 0. && u + v < 1.);
                count += 1;
                sum[0] += 1. - u - v;
                sum[1] += u;
                sum[2] += v;
                Ok(())
            })
            .unwrap();
            assert_eq!(count, n * n);
            for x in sum {
                assert!((x / count as f64 - 1. / 3.).abs() < 1e-14);
            }
        }
    }
    #[test]
    fn photographic_mesh_irradiance_analytic_centroid_and_finite_target_blocking() {
        use super::super::TextureSet;
        let triangle=|z:f64|{
            let v=|p:[f64;3],uv:[f64;2]|serde_json::json!({"position":p,"normal":[0,0,1],"uv":uv,"tangent":[1,0,0,1]});
            serde_json::json!({"kind":"stream","stream":{"vertices":[v([0.,0.,z],[0.,0.]),v([1.,0.,z],[1.,0.]),v([0.,1.,z],[0.,1.])],"indices":[[0,1,2]]}})
        };
        let m=|double_sided|serde_json::json!({"albedo":[0.5,0.5,0.5],"metallic":0,"roughness":0.5,"base":null,"metal_rough":null,"occlusion":null,"normal":null,"ao_strength":1,"normal_scale":1,"double_sided":double_sided});
        let build=|z:f64|->Geometry{
            let identity=serde_json::json!([[1,0,0,0],[0,1,0,0],[0,0,1,0],[0,0,0,1]]);
            let scene:Scene=serde_json::from_value(serde_json::json!({
                "sources":[triangle(1.),triangle(z)],"nodes":[{"source":0,"world":identity,"material":0},{"source":1,"world":identity,"material":1}],
                "materials":[m(false),m(true)],"lights":[],"camera":{"eye":[0,0,0],"pan":0,"tilt":0,"roll":0,"sensor_height":1,"focal_length":1,"near":0.1}
            })).unwrap();
            Geometry::compile(&scene,&TextureSet::prepare(&[],0).unwrap(),&[Role::MeshEmitter(Emitter{radiance:[2.,4.,8.],subdivisions:1}),Role::Ordinary]).unwrap().unwrap()
        };
        let receiver=[1./3.,1./3.,3.];let mut stats=MeshReceiverStats::default();let mut work=100_000;
        let beyond=build(0.);let mesh=MeshLights::build(&beyond,1).unwrap();
        let actual=mesh.receiver_irradiance(receiver,[0.,0.,-1.],&beyond,&mut stats,&mut work).unwrap();
        assert_eq!(actual,[0.25,0.5,1.]);assert_eq!((stats.sample_candidates,stats.shadow_rays,stats.blocked_rays),(1,1,0));
        let between=build(2.);let mesh=MeshLights::build(&between,1).unwrap();let mut stats=MeshReceiverStats::default();
        assert_eq!(mesh.receiver_irradiance(receiver,[0.,0.,-1.],&between,&mut stats,&mut work).unwrap(),[0.;3]);
        assert_eq!((stats.shadow_rays,stats.blocked_rays),(1,1));
        assert!(mesh.receiver_irradiance([1./3.,1./3.,1.5],[0.,0.,-1.],&between,&mut stats,&mut work).unwrap_err().contains("too close"));
    }

    #[test]
    fn actual_triangle_distance_distinguishes_close_plane_from_distant_finite_shape() {
        let pts = [[0., 0., 0.], [1., 0., 0.], [0., 1., 0.]];
        let n = [0., 0., 1.];
        assert_eq!(triangle_distance([0.2, 0.2, 0.5], pts, n, 0.5), 0.5);
        assert!((triangle_distance([1., 1., 0.], pts, n, 0.) - 0.5f64.sqrt()).abs() < 1e-15);
        assert_eq!(triangle_distance([-2., 0., 0.], pts, n, 0.), 2.);
    }
}
