//! Authored real-world geometry: retain the photograph, not a CGI material.
//! Differential direct transport references the existing illuminated real
//! scene, so photographed occlusion is never counted twice.
use super::{dot, sub, Beam, Geometry, Ray, Scene, V3};
use crate::threed::animate::Animation;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ProxyRole {
    Receiver,
    Holdout,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ProxyBinding {
    pub node: usize,
    pub role: ProxyRole,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct PhotographicProxies {
    pub include_planar_receiver: bool,
    pub nodes: Vec<ProxyBinding>,
}

#[derive(Default)]
pub(super) struct ProxyPlan {
    roles: Vec<Option<ProxyRole>>,
    plane: bool,
}
impl ProxyPlan {
    pub(super) fn new(
        scene: &Scene,
        animation: &Animation,
        input: Option<&PhotographicProxies>,
        has_cutouts_or_sheets: bool,
    ) -> Result<Self, String> {
        let Some(input) = input else {
            return Ok(Self::default());
        };
        if input.nodes.is_empty() || input.nodes.len() > 64 {
            return Err(
                "invalid_photographic_proxy: 1..64 unique authored photographic nodes required"
                    .into(),
            );
        }
        if has_cutouts_or_sheets {
            return Err("unsupported_photographic_proxy: first opaque differential profile forbids cutout_materials and thin_absorbers".into());
        }
        crate::resource_limits::reserve(
            scene
                .nodes
                .len()
                .checked_mul(std::mem::size_of::<Option<ProxyRole>>())
                .ok_or("limit_exceeded: photographic node roles")?,
        )?;
        let mut roles = vec![None; scene.nodes.len()];
        for binding in &input.nodes {
            let row = roles
                .get_mut(binding.node)
                .ok_or("invalid_photographic_proxy: node index out of range")?;
            if row.replace(binding.role).is_some() {
                return Err("invalid_photographic_proxy: repeated node binding".into());
            }
            let node = &scene.nodes[binding.node];
            let source = scene
                .sources
                .get(node.source)
                .ok_or("invalid_photographic_proxy: missing node source")?;
            if !matches!(
                source,
                crate::threed::scene::Source::Primitive { .. }
                    | crate::threed::scene::Source::Stream { .. }
            ) {
                return Err("invalid_photographic_proxy: static explicit native primitive or stream required".into());
            }
            if animation.nodes.iter().any(|n| n.node == binding.node) {
                return Err("invalid_photographic_proxy: photographed proxy nodes must be static without animation rails".into());
            }
            let s = scene
                .materials
                .get(node.material)
                .ok_or("invalid_photographic_proxy: missing proxy material")?;
            if !s.double_sided
                || [&s.base, &s.metal_rough, &s.occlusion, &s.normal]
                    .iter()
                    .any(|s| s.is_some())
            {
                return Err("invalid_photographic_proxy: explicit untextured double_sided opaque proxy material required".into());
            }
        }
        Ok(Self {
            roles,
            plane: input.include_planar_receiver,
        })
    }

    pub(super) fn enabled(&self) -> bool {
        !self.roles.is_empty()
    }
    pub(super) fn include_plane(&self) -> bool {
        !self.enabled() || self.plane
    }
    pub(super) fn role(&self, draw: usize) -> Option<ProxyRole> {
        self.roles.get(draw).copied().flatten()
    }
    fn is_real_triangle(&self, g: &Geometry, id: usize) -> bool {
        self.role(g.triangles[id].surface).is_some()
    }
    pub(super) fn conservative_ray_bound(&self, legacy: u64) -> Result<u64, String> {
        if self.enabled() {
            legacy
                .checked_mul(2)
                .ok_or("limit_exceeded: photographic proxy differential rays".into())
        } else {
            Ok(legacy)
        }
    }
    pub(super) fn planned_per_sample(&self, beam_count: u64) -> Result<u64, String> {
        if self.enabled() {
            beam_count
                .checked_mul(2)
                .and_then(|v| v.checked_add(2 + u64::from(self.plane)))
                .ok_or("limit_exceeded: photographic proxy differential rays".into())
        } else {
            beam_count
                .checked_add(2)
                .ok_or("limit_exceeded: registered rays".into())
        }
    }
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct ProxyStats {
    pub mesh_receiver_subsamples: u64,
    pub mesh_holdout_subsamples: u64,
    pub mesh_occluded_cgi_subsamples: u64,
    pub mesh_cgi_depth_ties: u64,
    pub plane_differential_subsamples: u64,
    pub real_primary_queries: u64,
    pub virtual_primary_queries: u64,
    pub real_reference_light_rays: u64,
    pub real_reference_blocked_rays: u64,
    pub insert_light_rays: u64,
    pub insert_blocked_rays: u64,
    pub real_probe_rays: u64,
    pub real_probe_blocked_rays: u64,
    pub insert_probe_rays: u64,
    pub insert_probe_blocked_rays: u64,
}
impl ProxyStats {
    pub(super) fn add(&mut self, x: Self) {
        self.mesh_receiver_subsamples += x.mesh_receiver_subsamples;
        self.mesh_holdout_subsamples += x.mesh_holdout_subsamples;
        self.mesh_occluded_cgi_subsamples += x.mesh_occluded_cgi_subsamples;
        self.mesh_cgi_depth_ties += x.mesh_cgi_depth_ties;
        self.plane_differential_subsamples += x.plane_differential_subsamples;
        self.real_primary_queries += x.real_primary_queries;
        self.virtual_primary_queries += x.virtual_primary_queries;
        self.real_reference_light_rays += x.real_reference_light_rays;
        self.real_reference_blocked_rays += x.real_reference_blocked_rays;
        self.insert_light_rays += x.insert_light_rays;
        self.insert_blocked_rays += x.insert_blocked_rays;
        self.real_probe_rays += x.real_probe_rays;
        self.real_probe_blocked_rays += x.real_probe_blocked_rays;
        self.insert_probe_rays += x.insert_probe_rays;
        self.insert_probe_blocked_rays += x.insert_probe_blocked_rays;
    }
}

/// Separate closest queries on the same immutable BVH make exact virtual /
/// real depth ties independent of draw order. For real-real ties the native
/// stable triangle-ID policy remains deterministic.
pub(super) fn closest_real(
    plan: &ProxyPlan,
    g: &Geometry,
    ray: &Ray,
    work: &mut u64,
) -> Result<Option<crate::threed::spatial::Hit>, String> {
    g.index
        .closest(ray, work, |id| plan.is_real_triangle(g, id))
}
pub(super) fn closest_virtual(
    plan: &ProxyPlan,
    g: &Geometry,
    ray: &Ray,
    work: &mut u64,
) -> Result<Option<crate::threed::spatial::Hit>, String> {
    g.index.closest(ray, work, |id| {
        let face = &g.triangles[id];
        !plan.is_real_triangle(g, id)
            && (g.surfaces[face.surface].double_sided || dot(face.geometric, ray.direction) < 0.)
    })
}

/// Calculate energy at the actual geometric receiver; offset only the
/// visibility segment. Both reference and insert queries use the same
/// endpoint and self-skip. A reference blocker suppresses both numerator
/// and denominator. Probe/directional beams have not been pre-cosined.
#[allow(clippy::too_many_arguments)]
pub(super) fn differential_transfer(
    plan: &ProxyPlan,
    g: Option<&Geometry>,
    p: V3,
    origin: V3,
    normal: V3,
    skip: Option<usize>,
    beams: &[Beam],
    probe: &[Beam],
    ambient: V3,
    work: &mut u64,
    stats: &mut ProxyStats,
) -> Result<V3, String> {
    let mut reference = ambient;
    let mut inserted = ambient;
    for (i, beam) in beams.iter().chain(probe).enumerate() {
        let (dir, incident, endpoint) = match *beam {
            Beam::Directional { dir, irradiance } => (dir, irradiance, None),
            Beam::Point {
                position,
                intensity,
                min_distance,
            } => {
                let d = sub(position, p);
                let dist = d[0].hypot(d[1]).hypot(d[2]);
                if dist == 0. {
                    continue;
                }
                (
                    d.map(|v| v / dist),
                    intensity.map(|v| v / dist.max(min_distance).powi(2)),
                    Some(position),
                )
            }
            Beam::Area(area) => {
                let Some((dir, _, incident)) = area.incident(p)? else {
                    continue;
                };
                (dir, incident, Some(area.position))
            }
        };
        let cosine = dot(normal, dir).max(0.);
        let energy = incident.map(|v| v * cosine);
        if energy == [0.; 3] {
            continue;
        }
        let (direction, t_max) = if let Some(target) = endpoint {
            let d = sub(target, origin);
            let dist = d[0].hypot(d[1]).hypot(d[2]);
            if dist == 0. || dot(d, dir) <= 0. || dot(d, normal) <= 0. {
                return Err(
                    "invalid_photographic_proxy: emitter intersects numerical receiver origin"
                        .into(),
                );
            }
            (d.map(|v| v / dist), dist)
        } else {
            (dir, 4e9)
        };
        let ray = Ray {
            origin,
            direction,
            t_min: 0.,
            t_max,
        };
        if let Some(g) = g {
            stats.real_reference_light_rays += 1;
            stats.real_probe_rays += u64::from(i >= beams.len());
            if g.index
                .closest(&ray, work, |id| {
                    Some(id) != skip && plan.is_real_triangle(g, id)
                })?
                .is_some()
            {
                stats.real_reference_blocked_rays += 1;
                stats.real_probe_blocked_rays += u64::from(i >= beams.len());
                continue;
            }
            // If the real reference segment is clear, asking whether the
            // inserted virtual geometry blocks it is exactly the combined
            // visibility. Both use closed finite segments.
            stats.insert_light_rays += 1;
            stats.insert_probe_rays += u64::from(i >= beams.len());
            let blocked = g
                .index
                .closest(&ray, work, |id| {
                    Some(id) != skip && !plan.is_real_triangle(g, id)
                })?
                .is_some();
            for j in 0..3 {
                reference[j] += energy[j];
            }
            if blocked {
                stats.insert_blocked_rays += 1;
                stats.insert_probe_blocked_rays += u64::from(i >= beams.len());
                continue;
            }
        } else {
            for j in 0..3 {
                reference[j] += energy[j];
            }
        }
        for j in 0..3 {
            inserted[j] += energy[j];
        }
    }
    if reference
        .iter()
        .chain(inserted.iter())
        .any(|v| !v.is_finite() || *v < 0.)
    {
        return Err("invalid_photographic_proxy: nonfinite differential irradiance".into());
    }
    Ok(std::array::from_fn(|j| {
        if reference[j] == 0. {
            1.
        } else {
            (inserted[j] / reference[j]).clamp(0., 1.)
        }
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn proxy_plan_charges_two_category_queries_and_differential_light_segments() {
        let ordinary = ProxyPlan::default();
        assert_eq!(ordinary.planned_per_sample(17).unwrap(), 19);
        assert_eq!(ordinary.conservative_ray_bound(1234).unwrap(), 1234);
        for plane in [false, true] {
            let proxy = ProxyPlan {
                roles: vec![Some(ProxyRole::Receiver), None, Some(ProxyRole::Holdout)],
                plane,
            };
            assert!(proxy.enabled());
            assert_eq!(proxy.include_plane(), plane);
            assert_eq!(proxy.planned_per_sample(17).unwrap(), 36 + u64::from(plane));
            assert_eq!(proxy.conservative_ray_bound(1234).unwrap(), 2468);
            assert!(proxy.conservative_ray_bound(u64::MAX).is_err());
            assert_eq!(proxy.role(1), None);
            assert_eq!(proxy.role(3), None);
        }
    }

    #[test]
    fn differential_neutral_including_zero_reference_irradiance() {
        let proxy = ProxyPlan {
            roles: vec![Some(ProxyRole::Receiver)],
            plane: false,
        };
        let beams = [
            Beam::Directional {
                dir: [0., 0., -1.],
                irradiance: [0., 1., 7.],
            },
            Beam::Directional {
                dir: [0., 0., 1.],
                irradiance: [1., 1., 1.],
            },
        ];
        let r = differential_transfer(
            &proxy,
            None,
            [0.; 3],
            [0.; 3],
            [0., 0., -1.],
            None,
            &beams,
            &[],
            [0.; 3],
            &mut 100,
            &mut ProxyStats::default(),
        )
        .unwrap();
        assert_eq!(r, [1.; 3]);
    }
}
