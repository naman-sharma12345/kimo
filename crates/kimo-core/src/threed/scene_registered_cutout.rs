//! Reviewed deterministic geometric cutout visibility. A mask is a scalar
//! level-zero UV contour, sampled at each actual watertight ray intersection.
//! It is neither a postprocess alpha nor fractional optical transmittance.
use super::{shadow_catcher, Geometry, Scene, TextureSet};
use crate::threed::{scene::Source, spatial::Hit, texture_material::Slot};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

const MAX_CUTOUT_FETCHES: u64 = 128_000_000;
const MAX_BINDINGS: usize = 64;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct CutoutMaterial {
    pub material: usize,
    pub slot: Slot,
    pub cutoff: f64,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct CutoutCandidates {
    pub intersections: u64,
    pub holes: u64,
}
impl CutoutCandidates {
    fn add(&mut self, other: Self) {
        self.intersections += other.intersections;
        self.holes += other.holes;
    }
}
#[derive(Clone, Debug, Default, Serialize)]
pub struct CutoutStats {
    pub primary: CutoutCandidates,
    pub foreground_shadow: CutoutCandidates,
    pub receiver_shadow: CutoutCandidates,
    pub validated_chart_triangles: u64,
    pub charged_mask_texel_fetches: u64,
}
impl CutoutStats {
    pub(super) fn add(&mut self, other: Self) {
        self.primary.add(other.primary);
        self.foreground_shadow.add(other.foreground_shadow);
        self.receiver_shadow.add(other.receiver_shadow);
        self.validated_chart_triangles += other.validated_chart_triangles;
        self.charged_mask_texel_fetches += other.charged_mask_texel_fetches;
    }
}

/// Scene nodes correspond one-to-one to compiled native draws in this
/// registered profile. A single mask binding can therefore serve instanced
/// geometry without losing its actual draw identity at shadow intersections.
#[derive(Default)]
pub(super) struct CutoutPlan {
    by_draw: Vec<Option<CutoutMaterial>>,
    weighted_triangles: u64,
}
fn fetches(slot: &Slot) -> u64 {
    if slot.linear {
        4
    } else {
        1
    }
}
impl CutoutPlan {
    pub(super) fn new(
        scene: &Scene,
        bindings: &[CutoutMaterial],
        map_count: Option<usize>,
    ) -> Result<Self, String> {
        if bindings.is_empty() {
            return Ok(Self::default());
        }
        let count = map_count.ok_or("invalid_cutout_mask: reviewed_textures required")?;
        if bindings.len() > MAX_BINDINGS {
            return Err("limit_exceeded: registered cutout material bindings max64".into());
        }
        let mut materials = BTreeSet::new();
        let mut pbr_images = BTreeSet::new();
        for m in &scene.materials {
            for slot in [&m.base, &m.metal_rough, &m.occlusion, &m.normal]
                .into_iter()
                .flatten()
            {
                pbr_images.insert(slot.image);
            }
        }
        for binding in bindings {
            let material = scene
                .materials
                .get(binding.material)
                .ok_or("invalid_cutout_mask: material index missing")?;
            if !materials.insert(binding.material)
                || !scene.nodes.iter().any(|n| n.material == binding.material)
            {
                return Err(
                    "invalid_cutout_mask: each unique bound material must be instantiated".into(),
                );
            }
            if !material.double_sided {
                return Err(
                    "invalid_cutout_mask: geometric cutout material must be double_sided".into(),
                );
            }
            if binding.slot.image >= count || pbr_images.contains(&binding.slot.image) {
                return Err(
                    "invalid_cutout_mask: dedicated reviewed texture index, not a PBR map".into(),
                );
            }
            if !binding.cutoff.is_finite() || binding.cutoff <= 0. || binding.cutoff > 1. {
                return Err("invalid_cutout_mask: finite cutoff (0,1] required".into());
            }
        }
        let mut weighted_triangles = 0u64;
        let mut by_draw = Vec::with_capacity(scene.nodes.len());
        for node in &scene.nodes {
            let binding = bindings.iter().find(|b| b.material == node.material);
            if let Some(b) = binding {
                let n = match &scene.sources[node.source] {
                    Source::Primitive { primitive } => primitive.counts()?.1,
                    Source::Stream { stream } => stream.indices.len(),
                    Source::Skin { skin } => skin.stream.indices.len(),
                    _ => {
                        return Err(
                            "invalid_cutout_mask: explicit primitive/stream geometry required"
                                .into(),
                        )
                    }
                };
                weighted_triangles = weighted_triangles
                    .checked_add(
                        (n as u64)
                            .checked_mul(fetches(&b.slot))
                            .ok_or("limit_exceeded: cutout fetch plan")?,
                    )
                    .ok_or("limit_exceeded: cutout fetch plan")?;
            }
            by_draw.push(binding.cloned());
        }
        if weighted_triangles == 0 {
            return Err("invalid_cutout_mask: at least one actual masked triangle required".into());
        }
        Ok(Self {
            by_draw,
            weighted_triangles,
        })
    }
    pub(super) fn is_empty(&self) -> bool {
        self.by_draw.is_empty()
    }

    /// Safe upper bound before opening a TIFF. Zero-energy lights might be
    /// animated on later; use all authored slots, including sun/area grids.
    /// Every segment can test every masked triangle at most once in the BVH.
    pub(super) fn preflight(
        &self,
        primary: u64,
        scene: &Scene,
        opts: &shadow_catcher::Options,
        probe_directions: u64,
    ) -> Result<u64, String> {
        if self.is_empty() {
            return Ok(0);
        }
        let rays = Self::ray_bound(primary, scene, opts, probe_directions)?;
        self.fetch_bound(rays)
    }
    pub(super) fn ray_bound(
        primary: u64,
        scene: &Scene,
        opts: &shadow_catcher::Options,
        probe_directions: u64,
    ) -> Result<u64, String> {
        let mut beams = (scene.lights.len() as u64)
            .checked_add(probe_directions)
            .ok_or("limit_exceeded: registered probe ray plan")?;
        for sun in &opts.suns {
            beams = beams
                .checked_add((sun.samples as u64).saturating_sub(1))
                .ok_or("limit_exceeded: cutout light plan")?;
        }
        for area in &opts.area_lights {
            let n = area.samples_per_axis as u64;
            beams = beams
                .checked_add(n.checked_mul(n).ok_or("limit_exceeded: cutout area plan")?)
                .ok_or("limit_exceeded: cutout area plan")?;
        }
        let rays = primary
            .checked_mul(
                beams
                    .checked_add(2)
                    .ok_or("limit_exceeded: cutout ray plan")?,
            )
            .ok_or("limit_exceeded: cutout ray plan")?;
        Ok(rays)
    }
    pub(super) fn fetch_bound(&self, rays: u64) -> Result<u64, String> {
        rays.checked_mul(self.weighted_triangles)
            .filter(|&n| n <= MAX_CUTOUT_FETCHES)
            .ok_or_else(|| "limit_exceeded: registered cutout mask fetch budget".into())
    }
    pub(super) fn validate_textures(&self, textures: &TextureSet) -> Result<(), String> {
        let mut checked = BTreeSet::new();
        for b in self.by_draw.iter().flatten() {
            if checked.insert(b.slot.image) {
                textures.validate_cutout(&b.slot)?;
            }
        }
        Ok(())
    }
    /// Validate actual UV charts for every instantiated triangle at each
    /// shutter tap, including off-camera casters, not just sampled hits.
    pub(super) fn validate_geometry(
        &self,
        geometry: &Geometry,
        textures: &TextureSet,
    ) -> Result<u64, String> {
        if self.is_empty() {
            return Ok(0);
        }
        if self.by_draw.len() != geometry.surfaces.len() {
            return Err("internal: cutout draw/material correspondence failed".into());
        }
        let mut count = 0u64;
        let mut weighted = 0u64;
        for (i, face) in geometry.triangles.iter().enumerate() {
            if i % 4096 == 0 {
                crate::guard::check();
            }
            let Some(b) = &self.by_draw[face.surface] else {
                continue;
            };
            let [u, v, w] = face.indices.map(|j| geometry.uvs[j as usize]);
            for uv in [u, v, w] {
                textures.validate_cutout_uv(&b.slot, uv)?;
            }
            let e1 = [v[0] - u[0], v[1] - u[1]];
            let e2 = [w[0] - u[0], w[1] - u[1]];
            let scale = e1.iter().chain(&e2).fold(0f64, |m, v| m.max(v.abs()));
            if !scale.is_finite() || scale == 0. {
                return Err("invalid_cutout_mask: nondegenerate authored UV chart required".into());
            }
            let a = e1.map(|v| v / scale);
            let c = e2.map(|v| v / scale);
            let det = a[0] * c[1] - a[1] * c[0];
            if !det.is_finite() || det.abs() < 1e-8 {
                return Err("invalid_cutout_mask: ill-conditioned authored UV chart".into());
            }
            count += 1;
            weighted += fetches(&b.slot);
        }
        if weighted != self.weighted_triangles {
            return Err("internal: instantiated cutout triangles differ from preflight".into());
        }
        Ok(count)
    }
    /// Same exact geometric predicate for camera hits and both kinds of
    /// shadow query. The counters count candidates, not rendered pixels/rays.
    pub(super) fn accepts(
        &self,
        geometry: &Geometry,
        textures: &TextureSet,
        hit: &Hit,
        remaining: &mut u64,
        stats: &mut CutoutCandidates,
    ) -> Result<bool, String> {
        let face = &geometry.triangles[hit.triangle];
        let Some(b) = self.by_draw.get(face.surface).and_then(Option::as_ref) else {
            return Ok(true);
        };
        *remaining = remaining
            .checked_sub(fetches(&b.slot))
            .ok_or("limit_exceeded: registered cutout actual mask texel work")?;
        stats.intersections += 1;
        let sum = hit.barycentric.iter().sum::<f64>();
        if !sum.is_finite() || sum <= 0. {
            return Err("invalid cutout hit barycentrics".into());
        }
        let weights = hit.barycentric.map(|v| v / sum);
        let uv = std::array::from_fn(|j| {
            (0..3)
                .map(|k| geometry.uvs[face.indices[k] as usize][j] * weights[k])
                .sum()
        });
        let solid = textures.cutout_mask(&b.slot, uv)? >= b.cutoff;
        stats.holes += u64::from(!solid);
        Ok(solid)
    }
}
