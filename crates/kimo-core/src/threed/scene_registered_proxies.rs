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
    ReflectionReceiver,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ProxyBinding {
    pub node: usize,
    pub role: ProxyRole,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reflectance_rgb: Option<V3>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ReflectionReference {
    ReviewedEnvironmentEscape,
    ExplicitBlackEscape,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct PhotographicProxies {
    pub include_planar_receiver: bool,
    pub nodes: Vec<ProxyBinding>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reflection_reference: Option<ReflectionReference>,
}
impl PhotographicProxies {
    pub(crate) fn uses_reflection(&self) -> bool {
        self.reflection_reference.is_some()
    }
    pub(crate) fn retains_reflected_escape(&self) -> bool {
        self.reflection_reference == Some(ReflectionReference::ReviewedEnvironmentEscape)
    }
}

#[derive(Default)]
pub(super) struct ProxyPlan {
    roles: Vec<Option<ProxyRole>>,
    plane: bool,
    reflection_reference: Option<ReflectionReference>,
    reflectance: Vec<Option<V3>>,
}
impl ProxyPlan {
    pub(super) fn new(
        scene: &Scene,
        animation: &Animation,
        input: Option<&PhotographicProxies>,
        has_cutouts_or_sheets: bool,
        has_environment: bool,
        has_reviewed_textures: bool,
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
        let has_reflectors = input
            .nodes
            .iter()
            .any(|b| b.role == ProxyRole::ReflectionReceiver);
        if has_reflectors != input.reflection_reference.is_some() {
            return Err("invalid_photographic_reflection: reflection_receiver requires one explicit reflection_reference; non-reflective profiles forbid it".into());
        }
        if has_reflectors {
            if input.include_planar_receiver {
                return Err("unsupported_photographic_reflection: use explicit real mesh receivers/holdouts; analytic plane not admitted with reflection".into());
            }
            if input.retains_reflected_escape() != has_environment {
                return Err("invalid_photographic_reflection: reviewed_environment presence must match explicit reflected reference escape".into());
            }
            if has_reviewed_textures
                || scene.nodes.iter().any(|n| {
                    scene.materials.get(n.material).is_some_and(|s| {
                        [&s.base, &s.metal_rough, &s.occlusion, &s.normal]
                            .iter()
                            .any(|v| v.is_some())
                    })
                })
            {
                return Err("unsupported_photographic_reflection: bounded one-bounce secondary GGX requires untextured opaque virtual geometry (no secondary UV footprint approximations)".into());
            }
            crate::resource_limits::reserve(
                scene
                    .nodes
                    .len()
                    .checked_mul(std::mem::size_of::<Option<V3>>())
                    .ok_or("limit_exceeded: photographic reflection roles")?,
            )?;
        }
        let mut reflectance = if has_reflectors {
            vec![None; scene.nodes.len()]
        } else {
            Vec::new()
        };
        for binding in &input.nodes {
            let row = roles
                .get_mut(binding.node)
                .ok_or("invalid_photographic_proxy: node index out of range")?;
            if row.replace(binding.role).is_some() {
                return Err("invalid_photographic_proxy: repeated node binding".into());
            }
            if binding.role == ProxyRole::ReflectionReceiver {
                let rho=binding.reflectance_rgb.ok_or("invalid_photographic_reflection: explicit reflectance_rgb required for reflection_receiver")?;
                if rho
                    .iter()
                    .any(|v| !v.is_finite() || !(0. ..=1.).contains(v))
                {
                    return Err("invalid_photographic_reflection: finite ideal RGB reflectance in 0..1 required".into());
                }
                reflectance[binding.node] = Some(rho);
            } else if binding.reflectance_rgb.is_some() {
                return Err(
                    "invalid_photographic_reflection: reflectance_rgb only for reflection_receiver"
                        .into(),
                );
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
            reflection_reference: input.reflection_reference,
            reflectance,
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
    pub(super) fn has_reflections(&self) -> bool {
        self.reflection_reference.is_some()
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
                .and_then(|v| {
                    v.checked_add(2 + u64::from(self.plane) + 2 * u64::from(self.has_reflections()))
                })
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
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reflection: Option<ReflectionStats>,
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
        if let Some(r) = x.reflection {
            self.reflection.get_or_insert_with(Default::default).add(r);
        }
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

/// Actual differential mirror transport. Legacy proxy receipts omit this
/// optional nested record rather than gaining misleading zero counters.
#[derive(Clone, Debug, Default, Serialize)]
pub struct ReflectionStats {
    pub receiver_subsamples: u64,
    pub zero_reflectance_subsamples: u64,
    pub real_reflected_queries: u64,
    pub virtual_reflected_queries: u64,
    pub real_reference_blocked_subsamples: u64,
    pub real_virtual_reflection_depth_ties: u64,
    pub unchanged_no_virtual_reflection: u64,
    pub replaced_known_reference_subsamples: u64,
    pub reviewed_reference_escape_samples: u64,
    pub explicit_black_reference_escape_samples: u64,
    pub secondary_shadow_rays: u64,
    pub secondary_blocked_rays: u64,
    pub secondary_probe_rays: u64,
    pub secondary_probe_blocked_rays: u64,
    pub max_removed_reference_rgb: f64,
    pub max_added_virtual_rgb: f64,
    pub max_absolute_delta_rgb: f64,
}
impl ReflectionStats {
    fn add(&mut self, r: Self) {
        self.receiver_subsamples += r.receiver_subsamples;
        self.zero_reflectance_subsamples += r.zero_reflectance_subsamples;
        self.real_reflected_queries += r.real_reflected_queries;
        self.virtual_reflected_queries += r.virtual_reflected_queries;
        self.real_reference_blocked_subsamples += r.real_reference_blocked_subsamples;
        self.real_virtual_reflection_depth_ties += r.real_virtual_reflection_depth_ties;
        self.unchanged_no_virtual_reflection += r.unchanged_no_virtual_reflection;
        self.replaced_known_reference_subsamples += r.replaced_known_reference_subsamples;
        self.reviewed_reference_escape_samples += r.reviewed_reference_escape_samples;
        self.explicit_black_reference_escape_samples += r.explicit_black_reference_escape_samples;
        self.secondary_shadow_rays += r.secondary_shadow_rays;
        self.secondary_blocked_rays += r.secondary_blocked_rays;
        self.secondary_probe_rays += r.secondary_probe_rays;
        self.secondary_probe_blocked_rays += r.secondary_probe_blocked_rays;
        self.max_removed_reference_rgb = self
            .max_removed_reference_rgb
            .max(r.max_removed_reference_rgb);
        self.max_added_virtual_rgb = self.max_added_virtual_rgb.max(r.max_added_virtual_rgb);
        self.max_absolute_delta_rgb = self.max_absolute_delta_rgb.max(r.max_absolute_delta_rgb);
    }
}

/// Remove ONLY the explicitly modeled reference contribution that an
/// actual virtual object replaces. Preserve original words when no optical
/// change occurs. Never fabricate a real off-camera surface's radiance.
#[allow(clippy::too_many_arguments)]
pub(super) fn reflection_delta(
    plan: &ProxyPlan,
    g: &Geometry,
    p: &super::super::ShadingPoint,
    base: V3,
    beams: &[Beam],
    probe: &[Beam],
    env: Option<&super::super::super::scene_environment::Prepared>,
    ambient: V3,
    textures: &super::TextureSet,
    beauty: &mut super::Stats,
    work: &mut u64,
    stats: &mut ReflectionStats,
) -> Result<(V3, [bool; 3]), String> {
    stats.receiver_subsamples += 1;
    let rho = plan
        .reflectance
        .get(g.triangles[p.triangle].surface)
        .copied()
        .flatten()
        .ok_or("internal: missing reflection receiver RGB reflectance")?;
    if rho == [0.; 3] {
        stats.zero_reflectance_subsamples += 1;
        return Ok((base, [true; 3]));
    }
    // Real photographic mirror is authored GEOMETRIC facet orientation,
    // not a virtual material normal, arbitrary shading normal or guessed
    // roughness value. Its reflected ray launches at robust native origin.
    let nv = dot(p.g, p.view);
    if nv <= 0. {
        return Err(
            "invalid_photographic_reflection: geometric mirror facet faces away from camera".into(),
        );
    }
    let dir = super::unit(std::array::from_fn(|j| 2. * nv * p.g[j] - p.view[j]))?;
    if dot(p.g, dir) <= 0. {
        return Err(
            "invalid_photographic_reflection: reflected ray crossed its own geometric face".into(),
        );
    }
    let ray = Ray {
        origin: p.origin,
        direction: dir,
        t_min: 0.,
        t_max: 4e9,
    };
    stats.real_reflected_queries += 1;
    let real = g.index.closest(&ray, work, |id| {
        id != p.triangle && plan.is_real_triangle(g, id)
    })?;
    stats.virtual_reflected_queries += 1;
    let virtual_hit = g.index.closest(&ray, work, |id| {
        let face = &g.triangles[id];
        !plan.is_real_triangle(g, id)
            && (g.surfaces[face.surface].double_sided || dot(face.geometric, ray.direction) < 0.)
    })?;
    let Some(hit) = virtual_hit else {
        stats.unchanged_no_virtual_reflection += 1;
        return Ok((base, [true; 3]));
    };
    if let Some(reference_hit) = real {
        if reference_hit.t <= hit.t {
            stats.real_reference_blocked_subsamples += 1;
            stats.real_virtual_reflection_depth_ties += u64::from(reference_hit.t == hit.t);
            return Ok((base, [true; 3]));
        }
        return Err("unsupported_photographic_reflection: inserted reflection would replace unknown real-proxy reference radiance".into());
    }
    let reference = match plan
        .reflection_reference
        .ok_or("internal: missing optical reference")?
    {
        ReflectionReference::ReviewedEnvironmentEscape => {
            stats.reviewed_reference_escape_samples += 1;
            env.ok_or("internal: missing retained reviewed reflected reference cells")?
                .escape_radiance(dir)?
        }
        ReflectionReference::ExplicitBlackEscape => {
            stats.explicit_black_reference_escape_samples += 1;
            [0.; 3]
        }
    };
    // Actual secondary view points toward the reflector, not the original
    // camera. Untextured first profile refuses missing secondary texture
    // differentials rather than pretending the primary UV footprint applies.
    let q = g.surface(&hit, &ray, [[0.; 3]; 2], 1, textures)?;
    if q.textured {
        return Err("unsupported_photographic_reflection: textured secondary hit".into());
    }
    let before = (
        beauty.shadow_rays,
        beauty.blocked_rays,
        beauty.environment_shadow_rays,
        beauty.environment_blocked_rays,
    );
    let reflected = super::shade(
        &q,
        g,
        beams,
        probe,
        &super::MeshLights::default(),
        ambient,
        beauty,
        work,
    )?;
    stats.secondary_shadow_rays += beauty.shadow_rays - before.0;
    stats.secondary_blocked_rays += beauty.blocked_rays - before.1;
    stats.secondary_probe_rays += beauty.environment_shadow_rays - before.2;
    stats.secondary_probe_blocked_rays += beauty.environment_blocked_rays - before.3;
    stats.replaced_known_reference_subsamples += 1;
    let mut result = base;
    let mut identical = [true; 3];
    for j in 0..3 {
        let remove = rho[j] * reference[j];
        let add = rho[j] * reflected[j];
        if !remove.is_finite() || !add.is_finite() || remove < 0. || add < 0. {
            return Err(
                "invalid_photographic_reflection: nonfinite or negative modeled optical radiance"
                    .into(),
            );
        }
        stats.max_removed_reference_rgb = stats.max_removed_reference_rgb.max(remove);
        stats.max_added_virtual_rgb = stats.max_added_virtual_rgb.max(add);
        stats.max_absolute_delta_rgb = stats.max_absolute_delta_rgb.max((add - remove).abs());
        (result[j], identical[j]) = replace_reference_component(base[j], remove, add)?;
    }
    Ok((result, identical))
}

fn replace_reference_component(base: f64, remove: f64, add: f64) -> Result<(f64, bool), String> {
    if add == remove {
        return Ok((base, true));
    }
    // Nonnegative remaining photo radiance is a strict sufficiency
    // condition for the declared reference on this original pixel.
    // Never clamp away a contradictory reference/photograph.
    if base < remove {
        return Err("invalid_photographic_reflection: insufficient nonnegative modeled reference component in original photo".into());
    }
    let result = (base - remove) + add;
    if !result.is_finite() {
        return Err(
            "invalid_photographic_reflection: differential optical radiance overflow".into(),
        );
    }
    Ok((result, result == base))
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
                ..Default::default()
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
    fn delta_reflection_replaces_existing_component_without_clamping() {
        assert_eq!(
            replace_reference_component(0.75, 0.25, 0.125).unwrap(),
            (0.625, false)
        );
        assert_eq!(
            replace_reference_component(0.75, 0.25, 0.25).unwrap(),
            (0.75, true)
        );
        let (z, keep) = replace_reference_component(-0., 0., 0.).unwrap();
        assert!(keep && z.is_sign_negative());
        assert!(replace_reference_component(0.1, 0.2, 0.5).is_err());
        let plan = ProxyPlan {
            roles: vec![Some(ProxyRole::ReflectionReceiver)],
            plane: false,
            reflection_reference: Some(ReflectionReference::ExplicitBlackEscape),
            reflectance: vec![Some([0.5; 3])],
        };
        // Two primary, two reflected category queries, and a conservative
        // two-beam receiver/light envelope, shared with the W33 profile.
        assert_eq!(plan.planned_per_sample(17).unwrap(), 38);
        assert_eq!(plan.conservative_ray_bound(19).unwrap(), 38);
    }
    #[test]
    fn differential_neutral_including_zero_reference_irradiance() {
        let proxy = ProxyPlan {
            roles: vec![Some(ProxyRole::Receiver)],
            plane: false,
            ..Default::default()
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
