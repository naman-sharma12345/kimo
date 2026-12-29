//! Bounded actual one-bounce isotropic rough metallic GGX. Visible-normal
//! distribution (VNDF) quadrature; one-sided opaque native geometry,
//! reflected ordinary direct lighting or explicit emission, known escape.
//! No secondary recursion, anisotropy or microfacet multiple scattering.
use super::{
    cross, dot, shade, sub, unit, Beam, Geometry, MeshLights, Ray, Scene, ShadingPoint, Stats,
    TextureSet, V3,
};
use serde::{Deserialize, Serialize};
const MAX_RADIANCE: f64 = 1e9;
pub(super) fn bad(s: &str) -> String {
    format!("invalid_native_glossy: {s}")
}
pub(super) fn mul(a: u64, b: u64) -> Result<u64, String> {
    a.checked_mul(b)
        .ok_or("limit_exceeded: native glossy work product".into())
}
pub(super) fn add(a: u64, b: u64) -> Result<u64, String> {
    a.checked_add(b)
        .ok_or("limit_exceeded: native glossy work sum".into())
}
fn add3(a: V3, b: V3) -> V3 {
    std::array::from_fn(|i| a[i] + b[i])
}
fn scale(a: V3, b: f64) -> V3 {
    a.map(|v| v * b)
}
fn finite_01(a: V3) -> bool {
    a.iter().all(|v| v.is_finite() && (0. ..=1.).contains(v))
}
fn finite_radiance(a: V3) -> bool {
    a.iter()
        .all(|v| v.is_finite() && (0. ..=MAX_RADIANCE).contains(v))
}
fn norm(v: V3) -> Result<V3, String> {
    unit(v).map_err(|_| bad("finite nondegenerate VNDF direction required"))
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct GlossyConfig {
    pub samples: usize,
    pub escape_radiance_rgb: V3,
}
#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct GlossyEmission {
    pub material: usize,
    pub radiance: V3,
}
#[derive(Clone, Copy, Debug)]
pub(super) enum GlossyRole {
    Ordinary,
    Reflector,
    Emission(V3),
}

pub(super) fn roles(
    scene: &Scene,
    material_ids: &[usize],
    emitters: &[GlossyEmission],
) -> Result<Vec<GlossyRole>, String> {
    if material_ids.is_empty()
        || material_ids.len() > 64
        || emitters.len() > 64
        || scene.materials.is_empty()
        || scene.materials.len() > 64
    {
        return Err(bad(
            "1..64 unique explicit glossy material roles and at most 64 emission roles required",
        ));
    }
    let mut out = vec![GlossyRole::Ordinary; scene.materials.len()];
    let mut used = vec![false; scene.materials.len()];
    for n in &scene.nodes {
        *used
            .get_mut(n.material)
            .ok_or_else(|| bad("native material index outside scene"))? = true;
    }
    for &i in material_ids {
        let slot = out
            .get_mut(i)
            .ok_or_else(|| bad("glossy material index outside scene"))?;
        if !matches!(slot, GlossyRole::Ordinary) || !used[i] {
            return Err(bad("duplicate or uninstantiated explicit glossy material"));
        }
        let m = &scene.materials[i];
        if m.metallic != 1.
            || !finite_01(m.albedo)
            || !m.roughness.is_finite()
            || !(0.12..=1.).contains(&m.roughness)
        {
            return Err(bad("actual glossy reflector requires metallic=1, F0=albedo RGB in [0,1] and roughness 0.12..1"));
        }
        *slot = GlossyRole::Reflector;
    }
    for &e in emitters {
        let slot = out
            .get_mut(e.material)
            .ok_or_else(|| bad("emission material index outside scene"))?;
        let m = &scene.materials[e.material];
        if !matches!(slot, GlossyRole::Ordinary)
            || !used[e.material]
            || !finite_radiance(e.radiance)
            || m.albedo != [0.; 3]
            || m.metallic != 0.
            || m.roughness != 1.
        {
            return Err(bad("unique instantiated explicit emission material requires black ordinary albedo, metallic 0, roughness 1 and bounded nonnegative radiance"));
        }
        *slot = GlossyRole::Emission(e.radiance);
    }
    for m in &scene.materials {
        if m.double_sided
            || [&m.base, &m.metal_rough, &m.occlusion, &m.normal]
                .iter()
                .any(|s| s.is_some())
        {
            return Err(bad("only explicit one-sided opaque untextured material admitted, all backs opaque black"));
        }
    }
    Ok(out)
}
fn validate_glossy(f0: V3, roughness: f64) -> Result<(), String> {
    if !finite_01(f0) || !roughness.is_finite() || !(0.12..=1.).contains(&roughness) {
        return Err(bad(
            "metallic F0 RGB in [0,1] and finite roughness 0.12..1 required",
        ));
    }
    Ok(())
}
#[derive(Clone, Copy)]
struct Disk {
    x: f64,
    y: f64,
}
pub(super) struct GlossyQuadrature {
    disk: Vec<Disk>,
    pub escape: V3,
}
impl GlossyQuadrature {
    pub(super) fn prepare(cfg: GlossyConfig) -> Result<Self, String> {
        let (rings, sectors) = match cfg.samples {
            16 => (2, 8),
            64 => (4, 16),
            256 => (8, 32),
            1024 => (16, 64),
            _ => return Err(bad("VNDF lattice samples 16/64/256/1024 required")),
        };
        if !finite_radiance(cfg.escape_radiance_rgb) {
            return Err(bad(
                "explicit bounded nonnegative constant virtual escape radiance required",
            ));
        }
        crate::resource_limits::reserve(cfg.samples * std::mem::size_of::<Disk>())?;
        let mut disk = Vec::with_capacity(cfg.samples);
        for i in 0..rings {
            let r = ((i as f64 + 0.5) / rings as f64).sqrt();
            let phase = if i % 2 == 0 { 0.5 } else { 1. };
            for j in 0..sectors {
                let phi = std::f64::consts::TAU * (j as f64 + phase) / sectors as f64;
                let (s, c) = phi.sin_cos();
                disk.push(Disk { x: r * c, y: r * s });
            }
        }
        if disk.len() != cfg.samples {
            return Err("internal: VNDF disk lattice mismatch".into());
        }
        Ok(Self {
            disk,
            escape: cfg.escape_radiance_rgb,
        })
    }
    pub(super) fn samples(&self) -> usize {
        self.disk.len()
    }
}

struct Frame {
    n: V3,
    u: V3,
    w: V3,
    view: V3,
    vh: V3,
    t1: V3,
    t2: V3,
    alpha: f64,
    a2: f64,
    nv: f64,
    root_v: f64,
    f0: V3,
}
impl Frame {
    fn prepare(normal: V3, view: V3, f0: V3, roughness: f64) -> Result<Self, String> {
        validate_glossy(f0, roughness)?;
        let n = norm(normal)?;
        let view = norm(view)?;
        let nv = dot(n, view).clamp(0., 1.);
        if nv <= 0. {
            return Err(bad(
                "view must lie strictly on actual geometric reflecting side",
            ));
        }
        let axis = (0..3)
            .min_by(|&a, &b| n[a].abs().total_cmp(&n[b].abs()))
            .unwrap();
        let mut base = [0.; 3];
        base[axis] = 1.;
        let u = norm(cross(base, n))?;
        let w = norm(cross(n, u))?;
        let alpha = roughness * roughness;
        let a2 = alpha * alpha;
        let vh = norm([alpha * dot(u, view), alpha * dot(w, view), nv])?;
        let xy = vh[0] * vh[0] + vh[1] * vh[1];
        let t1 = if xy > 0. {
            [-vh[1] / xy.sqrt(), vh[0] / xy.sqrt(), 0.]
        } else {
            [1., 0., 0.]
        };
        let t2 = cross(vh, t1);
        let root_v = (a2 + (1. - a2) * nv * nv).sqrt();
        Ok(Self {
            n,
            u,
            w,
            view,
            vh,
            t1,
            t2,
            alpha,
            a2,
            nv,
            root_v,
            f0,
        })
    }
    fn to_world(&self, v: V3) -> Result<V3, String> {
        norm(std::array::from_fn(|j| {
            self.u[j] * v[0] + self.w[j] * v[1] + self.n[j] * v[2]
        }))
    }
    fn sample(&self, p: Disk) -> Result<GlossySample, String> {
        // Visible GGX normals: stretch the view, sample a disk on its
        // visible hemisphere, warp the projected lower half, unstretch.
        let s = 0.5 * (1. + self.vh[2]);
        let x = p.x;
        let y = (1. - s) * (1. - x * x).max(0.).sqrt() + s * p.y;
        let r = 1. - x * x - y * y;
        if r < -1e-12 {
            return Err(bad("VNDF projected disk escaped unit sphere"));
        }
        let nh = add3(
            add3(scale(self.t1, x), scale(self.t2, y)),
            scale(self.vh, r.max(0.).sqrt()),
        );
        // Numerical edge guard of the exact hemispherical unstretch.
        if nh[2] < -1e-12 {
            return Err(bad(
                "VNDF visible microfacet normal escaped geometric hemisphere",
            ));
        }
        let half = self.to_world(norm([
            self.alpha * nh[0],
            self.alpha * nh[1],
            nh[2].max(0.),
        ])?)?;
        let vh = dot(self.view, half).clamp(0., 1.);
        if vh <= 0. || dot(self.n, half) <= 0. {
            return Err(bad("VNDF yielded nonvisible microfacet"));
        }
        let direction = norm(sub(scale(half, 2. * vh), self.view))?;
        let nl = dot(self.n, direction).clamp(0., 1.);
        if nl <= 0. {
            // Unconditional visible-normal quadrature, invalid reflected
            // hemisphere is ZERO, never discarded and renormalized.
            return Ok(GlossySample {
                half_vector: half,
                direction,
                accepted: false,
                weight_rgb: [0.; 3],
            });
        }
        let root_l = (self.a2 + (1. - self.a2) * nl * nl).sqrt();
        // Exact f_spec * NoL / p_l = F_Schlick * G2/G1(v).
        // Stable G2/G1 = nl*(nv+root_v) /
        //                (nl*root_v+nv*root_l).
        // root_l-nl computed as a nonnegative rationalization. This is
        // algebraically the same height-correlated Smith model, and ensures
        // the represented denominator is >= numerator, so ratio <= 1.
        let diff = self.a2 * (1. - nl * nl) / (root_l + nl);
        let num = nl * (self.nv + self.root_v);
        let den = num + self.nv * diff;
        if den <= 0. || !den.is_finite() {
            return Err(bad("invalid visible-GGX Smith ratio"));
        }
        let ratio = num / den;
        let schlick = (1. - vh).powi(5);
        // Stable F = 1-(1-F0)(1-Schlick), no post-hoc energy clipping.
        let weight_rgb = self.f0.map(|f| (1. - (1. - f) * (1. - schlick)) * ratio);
        if !finite_01(weight_rgb) {
            return Err(bad(
                "nonfinite or unbounded represented VNDF single-scatter weight",
            ));
        }
        Ok(GlossySample {
            half_vector: half,
            direction,
            accepted: true,
            weight_rgb,
        })
    }
}

#[derive(Clone, Copy, Debug, Serialize)]
pub(crate) struct GlossySample {
    pub half_vector: V3,
    pub direction: V3,
    pub accepted: bool,
    pub weight_rgb: V3,
}
#[derive(Clone, Debug, Serialize)]
pub(crate) struct GlossyDiagnostic {
    pub requested_samples: usize,
    pub accepted: usize,
    pub below_hemisphere: usize,
    pub directional_single_scatter_albedo_rgb: V3,
    pub maximum_sample_weight_rgb: V3,
    pub samples: Vec<GlossySample>,
}
pub(crate) fn diagnostic(
    normal: V3,
    view: V3,
    f0: V3,
    roughness: f64,
    samples: usize,
) -> Result<GlossyDiagnostic, String> {
    let q = GlossyQuadrature::prepare(GlossyConfig {
        samples,
        escape_radiance_rgb: [0.; 3],
    })?;
    let frame = Frame::prepare(normal, view, f0, roughness)?;
    let mut receipt = GlossyDiagnostic {
        requested_samples: samples,
        accepted: 0,
        below_hemisphere: 0,
        directional_single_scatter_albedo_rgb: [0.; 3],
        maximum_sample_weight_rgb: [0.; 3],
        samples: Vec::with_capacity(samples),
    };
    for &p in &q.disk {
        crate::guard::check();
        let s = frame.sample(p)?;
        if s.accepted {
            receipt.accepted += 1;
        } else {
            receipt.below_hemisphere += 1;
        }
        for c in 0..3 {
            receipt.directional_single_scatter_albedo_rgb[c] += s.weight_rgb[c] / samples as f64;
            receipt.maximum_sample_weight_rgb[c] =
                receipt.maximum_sample_weight_rgb[c].max(s.weight_rgb[c]);
        }
        receipt.samples.push(s);
    }
    if receipt.accepted + receipt.below_hemisphere != samples {
        return Err("internal: VNDF diagnostic sample count mismatch".into());
    }
    Ok(receipt)
}

#[derive(Clone, Debug, Default, Serialize)]
pub(crate) struct GlossyTransportStats {
    pub glossy_primary_subsamples: u64,
    pub vndf_sample_candidates: u64,
    pub below_hemisphere: u64,
    pub reflection_rays: u64,
    pub known_escape_misses: u64,
    pub opaque_geometry_hits: u64,
    pub opaque_backface_blocks: u64,
    pub reflected_emission_hits: u64,
    pub reflected_ordinary_hits: u64,
    pub reflected_glossy_terminal_direct_hits: u64,
    pub secondary_direct_shadow_rays: u64,
    pub secondary_direct_blocked_rays: u64,
    pub maximum_sample_weight_rgb: V3,
    pub maximum_directional_single_scatter_albedo_rgb: V3,
}
impl GlossyQuadrature {
    pub(super) fn reflected(
        &self,
        p: &ShadingPoint,
        g: &Geometry,
        draw_roles: &[GlossyRole],
        beams: &[Beam],
        textures: &TextureSet,
        stats: &mut GlossyTransportStats,
        secondary: &mut Stats,
        work: &mut u64,
    ) -> Result<V3, String> {
        // Selected metallic receiver uses the actual geometric facet
        // normal, not a shading normal with a hidden energy correction.
        let frame = Frame::prepare(p.g, p.view, p.material.albedo, p.material.roughness)?;
        let mut result = [0.; 3];
        let mut albedo = [0.; 3];
        stats.glossy_primary_subsamples += 1;
        let scale = 1. / self.samples() as f64;
        let mesh = MeshLights::default();
        for (i, &d) in self.disk.iter().enumerate() {
            if i % 256 == 0 {
                crate::guard::check();
            }
            stats.vndf_sample_candidates += 1;
            let s = frame.sample(d)?;
            if !s.accepted {
                stats.below_hemisphere += 1;
                continue;
            }
            for c in 0..3 {
                stats.maximum_sample_weight_rgb[c] =
                    stats.maximum_sample_weight_rgb[c].max(s.weight_rgb[c]);
                albedo[c] += s.weight_rgb[c] * scale;
            }
            let ray = Ray {
                origin: p.origin,
                direction: s.direction,
                t_min: 0.,
                t_max: 4e9,
            };
            stats.reflection_rays += 1;
            let radiance = match g.index.closest(&ray, work, |id| id != p.triangle)? {
                None => {
                    stats.known_escape_misses += 1;
                    self.escape
                }
                Some(hit) => {
                    stats.opaque_geometry_hits += 1;
                    if hit.t <= 0. {
                        return Err(bad("rough reflection hit at originating surface tolerance"));
                    }
                    let face = &g.triangles[hit.triangle];
                    if dot(face.geometric, ray.direction) >= 0. {
                        stats.opaque_backface_blocks += 1;
                        [0.; 3]
                    } else {
                        match draw_roles[face.surface] {
                            GlossyRole::Emission(e) => {
                                stats.reflected_emission_hits += 1;
                                e
                            }
                            role => {
                                stats.reflected_ordinary_hits += 1;
                                let mut q = g.surface(&hit, &ray, [[0.; 3]; 2], 1, textures)?;
                                if dot(sub(q.p, p.p), ray.direction) <= 0. {
                                    return Err(bad("rough secondary hit lies within originating triangle tolerance"));
                                }
                                if matches!(role, GlossyRole::Reflector) {
                                    // Single bounce only. A secondary glossy surface
                                    // terminates with the same geometric-normal
                                    // direct GGX term, no recursive VNDF call.
                                    q.n = q.g;
                                    stats.reflected_glossy_terminal_direct_hits += 1;
                                }
                                shade(&q, g, beams, &[], &mesh, [0.; 3], secondary, work)?
                            }
                        }
                    }
                }
            };
            for c in 0..3 {
                let term = radiance[c] * s.weight_rgb[c] * scale;
                if !term.is_finite() || term < 0. {
                    return Err(bad("nonfinite single glossy finite ray radiance"));
                }
                result[c] += term;
            }
        }
        for c in 0..3 {
            stats.maximum_directional_single_scatter_albedo_rgb[c] =
                stats.maximum_directional_single_scatter_albedo_rgb[c].max(albedo[c]);
        }
        if result
            .iter()
            .any(|v| !v.is_finite() || *v < 0. || *v > f32::MAX as f64)
        {
            return Err(bad("rough reflected scene-linear radiance overflow"));
        }
        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn native_vndf_normal_incidence_white_unit_roughness_matches_analytic() {
        let mut previous = 1.;
        for n in [16, 64, 256, 1024] {
            let q = diagnostic([0., 0., 1.], [0., 0., 1.], [1.; 3], 1., n).unwrap();
            let err = (q.directional_single_scatter_albedo_rgb[0] - (1. - 2f64.ln())).abs();
            assert_eq!(q.accepted, n / 2);
            assert!(err < previous);
            previous = err;
            assert!(q.maximum_sample_weight_rgb.iter().all(|&v| v <= 1.));
        }
        assert!(previous < 0.001);
    }
    #[test]
    fn native_vndf_grazing_weights_finite_and_unconditional() {
        for r in [0.12, 0.3, 0.7, 1.] {
            let q = diagnostic([0., 0., 1.], [0.999, 0., 0.014], [0.8, 0.3, 1.], r, 256).unwrap();
            assert_eq!(q.accepted + q.below_hemisphere, 256);
            assert!(q
                .samples
                .iter()
                .all(|s| finite_01(s.weight_rgb) && (!s.accepted || s.direction[2] > 0.)));
        }
        assert!(diagnostic([0., 0., 1.], [0., 0., -1.], [1.; 3], 0.5, 64).is_err());
        assert!(diagnostic([0., 0., 1.], [0., 0., 1.], [1.; 3], 0.01, 64).is_err());
    }
}
