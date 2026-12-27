//! One true diffuse interreflection from actual nearest geometry. Cosine
//! stratification is a bounded physical estimator, not AO or a screen blur.
use super::{
    cross, dot, shade, sub, unit, Beam, Geometry, MeshLights, Ray, Role, ShadingPoint, Stats,
    TextureSet, V3,
};
use serde::Deserialize;

#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IndirectKind {
    SingleDiffuseInterreflection,
}
#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Indirect {
    pub kind: IndirectKind,
    pub samples: usize,
}
pub(super) struct Quadrature {
    pub samples: usize,
    directions: Vec<V3>,
}
impl Quadrature {
    pub fn prepare(profile: &Indirect) -> Result<Self, String> {
        let (rings, sectors) = match profile.samples {
            16 => (2, 8),
            64 => (4, 16),
            256 => (8, 32),
            1024 => (16, 64),
            _ => return Err(
                "invalid_indirect: single diffuse interreflection requires 16/64/256/1024 samples"
                    .into(),
            ),
        };
        crate::resource_limits::reserve(profile.samples * std::mem::size_of::<V3>())?;
        let mut directions = Vec::new();
        directions
            .try_reserve_exact(profile.samples)
            .map_err(|e| format!("indirect quadrature allocation: {e}"))?;
        // Uniform disk measure maps to hemispheric cos(theta)/pi. Annular
        // squared-radius midpoints and opposite azimuth pairs are exact
        // equal-probability strata. Ring phase alternation reduces spoke
        // artifacts without random seeds or frame-dependent noise.
        for ring in 0..rings {
            let u = (ring as f64 + 0.5) / rings as f64;
            let radial = u.sqrt();
            let z = (1. - u).sqrt();
            let phase = if ring % 2 == 0 { 0.5 } else { 1. };
            for sector in 0..sectors / 2 {
                let (s, c) =
                    (std::f64::consts::TAU * (sector as f64 + phase) / sectors as f64).sin_cos();
                directions.push([radial * c, radial * s, z]);
                directions.push([-radial * c, -radial * s, z]);
            }
        }
        Ok(Self {
            samples: profile.samples,
            directions,
        })
    }

    pub fn diffuse(
        &self,
        p: &ShadingPoint,
        geometry: &Geometry,
        beams: &[Beam],
        environment: &[Beam],
        mesh: &MeshLights,
        textures: &TextureSet,
        stats: &mut Stats,
        work: &mut u64,
    ) -> Result<V3, String> {
        if p.material.metallic == 1. || p.material.albedo == [0.; 3] || dot(p.n, p.view) <= 0. {
            return Ok([0.; 3]);
        }
        // Stable local frame around the actual smooth shading normal. Strict
        // geometric hemisphere remains a zero-contribution rejection.
        let axis = (0..3)
            .min_by(|&a, &b| p.n[a].abs().total_cmp(&p.n[b].abs()))
            .unwrap();
        let mut basis = [0.; 3];
        basis[axis] = 1.;
        let u = unit(cross(basis, p.n))?;
        let v = cross(p.n, u);
        let mut rgb = [0.; 3];
        for &local in &self.directions {
            let dir = unit(std::array::from_fn(|j| {
                u[j] * local[0] + v[j] * local[1] + p.n[j] * local[2]
            }))?;
            if dot(p.g, dir) <= 0. {
                stats.indirect_hemisphere_clips += 1;
                continue;
            }
            stats.indirect_rays += 1;
            let ray = Ray {
                origin: p.origin,
                direction: dir,
                t_min: 0.,
                t_max: 4e9,
            };
            // Opaque visibility includes ALL sidedness. A one-sided
            // backface is an opaque black termination, never a hole to a
            // farther secondary surface. Exclude only the originating face.
            let Some(hit) = geometry.index.closest(&ray, work, |id| id != p.triangle)? else {
                stats.indirect_misses += 1; // direct environment already integrated
                continue;
            };
            stats.indirect_geometry_hits += 1;
            let face = &geometry.triangles[hit.triangle];
            if !geometry.surfaces[face.surface].double_sided && dot(face.geometric, dir) >= 0. {
                stats.indirect_backface_blocks += 1;
                continue;
            }
            match geometry.role(hit.triangle){
                Role::Emission(_)|Role::MeshEmitter(_)=>{
                    // A real mesh emitter is already a direct projected-area
                    // source. Emission-only is deliberately nonlighting.
                    // Neither is counted again as diffuse interreflection.
                    stats.indirect_emitter_terminations+=1;
                    continue;
                }
                Role::Ordinary=>{}
                _=>return Err("unsupported_indirect: secondary ideal mirror or dielectric transport not admitted".into()),
            }
            let q = geometry.surface(&hit, &ray, [[0.; 3]; 2], 1, textures)?;
            if q.textured {
                return Err(
                    "unsupported_indirect: secondary texture differentials not supported".into(),
                );
            }
            if hit.t <= 0. || dot(sub(q.p, p.p), dir) <= 0. {
                return Err("invalid_indirect: secondary intersection is within originating surface tolerance".into());
            }
            stats.indirect_ordinary_hits += 1;
            let before = stats.shadow_rays;
            // No invocation of the indirect kernel at the second surface:
            // it returns ordinary direct-lit view-dependent GGX radiance
            // through real finite/global shadow visibility only.
            let radiance = shade(&q, geometry, beams, environment, mesh, [0.; 3], stats, work)?;
            stats.indirect_secondary_shadow_rays += stats.shadow_rays - before;

            // Cosine PDF cancels the receiver cosine. The existing glTF
            // diffuse term includes view/light-dependent Fresnel and metal
            // fraction; do not substitute raw albedo or add primary specular.
            // We sample solid angle, so no second inverse-square distance
            // attenuation is applied to carried secondary radiance.
            let f = super::pbr::sample(&p.material, p.n, dir, p.view)?;
            let weight = std::f64::consts::PI / self.samples as f64;
            for j in 0..3 {
                rgb[j] += radiance[j] * f.diffuse[j] * weight;
            }
        }
        if rgb
            .iter()
            .any(|x| !x.is_finite() || *x < 0. || *x > f32::MAX as f64)
        {
            return Err("native diffuse interreflection radiance overflow".into());
        }
        Ok(rgb)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cosine_quadrature_has_exact_probability_and_second_radial_moment() {
        for count in [16, 64, 256, 1024] {
            let q = Quadrature::prepare(&Indirect {
                kind: IndirectKind::SingleDiffuseInterreflection,
                samples: count,
            })
            .unwrap();
            assert_eq!(q.directions.len(), count);
            let mut mean = [0.; 3];
            let mut radial = 0.;
            for d in q.directions {
                assert!(d[2] > 0. && (dot(d, d) - 1.).abs() < 1e-14);
                for j in 0..3 {
                    mean[j] += d[j];
                }
                radial += d[0] * d[0] + d[1] * d[1];
            }
            assert!(mean[0].abs() < 1e-12 && mean[1].abs() < 1e-12);
            assert!((radial / count as f64 - 0.5).abs() < 1e-14);
        }
    }
}
