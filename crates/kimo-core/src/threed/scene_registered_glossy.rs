//! Actual registered native rough metallic reflected geometry. The photo
//! plane is a primary compositing terminal only. Explicit virtual emitted
//! radiance and constant escape are never inferred from original photo.
use super::super::{
    glossy::{
        self, add, mul, GlossyConfig, GlossyEmission, GlossyQuadrature, GlossyRole,
        GlossyTransportStats,
    },
    shutter_clone_budget, validate_shutter_animation,
};
use super::{
    admit_total_rays, checked_pixels, dot, shade, shadow_catcher, CalibratedGrid, CameraRays,
    ExposurePixel, Frame, Geometry, MeshLights, Ray, RegisteredShutter, Scene, Stats, TextureSet,
    MAX_TRAVERSAL, V3,
};
use crate::{
    camera_projection::Camera,
    threed::{
        animate::{self, Animation},
        scene::Source,
    },
};
use serde::{Deserialize, Serialize};

const CONTRACT: &str = "primary_photo_terminal_only_known_virtual_reflection";
fn bad(s: &str) -> String {
    format!("invalid_photographic_glossy: {s}")
}
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct GlossyPhotoOptions {
    pub receiver: shadow_catcher::Receiver,
    pub photo_contract: String,
    pub pixel_grid: usize,
    #[serde(default)]
    pub suns: Vec<shadow_catcher::Sun>,
    #[serde(default)]
    pub area_lights: Vec<shadow_catcher::AreaLight>,
}
#[derive(Clone, Debug, Serialize)]
pub(crate) struct GlossyFramePlan {
    pub frame: i64,
    pub center_seconds: f64,
    pub camera_at_center: Camera,
    pub tap_times_seconds: Vec<f64>,
}
#[derive(Clone, Debug, Default, Serialize)]
pub(crate) struct GlossyPhotoStats {
    pub primary_subsamples: u64,
    pub primary_geometry_queries: u64,
    pub plane_queries: u64,
    pub visible_front_subsamples: u64,
    pub black_opaque_backface_subsamples: u64,
    pub visible_emission_subsamples: u64,
    pub visible_ordinary_subsamples: u64,
    pub visible_glossy_subsamples: u64,
    pub photo_terminal_subsamples: u64,
    pub outside_receiver_subsamples: u64,
    pub actual_geometry_triangle_tap_sum: u64,
    pub primary_direct_shadow_rays: u64,
    pub primary_direct_blocked_rays: u64,
    pub glossy: GlossyTransportStats,
    pub unchanged_original_pixels: usize,
    pub unchanged_original_channel_words: usize,
    pub changed_pixels: usize,
    pub actual_native_rays: u64,
    pub actual_traversal_work: u64,
}
pub(crate) struct RegisteredGlossyRunner<'a> {
    original: &'a Scene,
    animation: &'a Animation,
    opts: &'a GlossyPhotoOptions,
    plane: shadow_catcher::Plane,
    sampled: Scene,
    textures: TextureSet,
    draw_roles: Vec<GlossyRole>,
    quadrature: GlossyQuadrature,
    beam_bound: u64,
    primary: u64,
    planned_rays: u64,
    planned_vndf_candidates: u64,
    actual_rays: u64,
    geometry_work: u64,
    compiled_triangle_samples: u64,
    w: usize,
    h: usize,
    samples: u64,
    frames: Vec<GlossyFramePlan>,
    next: usize,
}
impl<'a> RegisteredGlossyRunner<'a> {
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn prepare(
        scene: &'a Scene,
        animation: &'a Animation,
        opts: &'a GlossyPhotoOptions,
        materials: &[usize],
        emissions: &[GlossyEmission],
        cfg: GlossyConfig,
        w: usize,
        h: usize,
        first: i64,
        count: usize,
        rate: (i64, i64),
        shutter: RegisteredShutter,
    ) -> Result<Self, String> {
        shutter.validate()?;
        if !(1..=16).contains(&count)
            || count.checked_mul(shutter.samples).is_none_or(|n| n > 64)
            || first < 0
            || first
                .checked_add(count as i64)
                .is_none_or(|n| n > 1_000_000)
            || !matches!(
                rate,
                (24000, 1001)
                    | (24, 1)
                    | (25, 1)
                    | (30000, 1001)
                    | (30, 1)
                    | (50, 1)
                    | (60000, 1001)
                    | (60, 1)
            )
            || !matches!(opts.pixel_grid, 1 | 2 | 4)
            || opts.photo_contract != CONTRACT
        {
            return Err(bad("canonical exact frame clock/taps, grid 1/2/4 and explicit photo primary-terminal only contract required"));
        }
        let pixels = checked_pixels(w, h)?;
        let samples = (opts.pixel_grid * opts.pixel_grid * shutter.samples) as u64;
        let primary = mul(mul(pixels as u64, samples)?, count as u64)?;
        if primary > 8_388_608 {
            return Err("limit_exceeded: native glossy primary samples".into());
        }
        if scene.sources.is_empty()
            || scene.nodes.is_empty()
            || scene.sources.len() > 64
            || scene.nodes.len() > 256
            || scene.materials.len() > 64
            || scene
                .sources
                .iter()
                .any(|s| !matches!(s, Source::Primitive { .. } | Source::Stream { .. }))
        {
            return Err(bad("bounded explicit native primitive/indexed stream geometry, no inferred/skin/texture source"));
        }
        let mut original_v = 0u64;
        let mut original_t = 0u64;
        for src in &scene.sources {
            let (v, t) = match src {
                Source::Primitive { primitive } => primitive.counts()?,
                Source::Stream { stream } => (stream.vertices.len(), stream.indices.len()),
                _ => unreachable!(),
            };
            original_v = add(original_v, v as u64)?;
            original_t = add(original_t, t as u64)?;
            if original_v > 500_000 || original_t > 250_000 {
                return Err("limit_exceeded: native glossy original source topology".into());
            }
        }
        crate::threed::scene::validate(scene)?;
        validate_shutter_animation(scene, animation)?;
        let roles = glossy::roles(scene, materials, emissions)?;
        let draw_roles = scene.nodes.iter().map(|n| roles[n.material]).collect();
        let quadrature = GlossyQuadrature::prepare(cfg)?;
        let (clone_bytes, compiled_triangle_samples) =
            shutter_clone_budget(scene, count * shutter.samples)?;
        let mem = pixels
            .checked_mul(std::mem::size_of::<ExposurePixel>() + 16)
            .and_then(|n| n.checked_add(clone_bytes))
            .ok_or("limit_exceeded: native glossy exposure and geometry memory")?;
        crate::resource_limits::reserve(mem)?;
        let textures = TextureSet::prepare(&[], 0)?;
        shadow_catcher::beams(&scene.lights, &opts.suns, &opts.area_lights, None)?;
        let mut beam_bound = scene.lights.len() as u64;
        for sun in &opts.suns {
            beam_bound = add(beam_bound, (sun.samples as u64).saturating_sub(1))?;
        }
        for area in &opts.area_lights {
            let n = area.samples_per_axis as u64;
            beam_bound = add(beam_bound, mul(n, n)?)?;
        }
        // All primaries could be glossy; every reflected ray may hit an
        // ordinary shaded surface that tests all admitted direct beams.
        let planned_vndf_candidates = mul(primary, quadrature.samples() as u64)?;
        if planned_vndf_candidates
            > crate::resource_limits::current()
                .max_samples
                .min(32_000_000)
        {
            return Err("limit_exceeded: native glossy VNDF candidate envelope".into());
        }
        let planned_rays = mul(
            primary,
            add(
                add(2, beam_bound)?,
                mul(quadrature.samples() as u64, add(1, beam_bound)?)?,
            )?,
        )?;
        admit_total_rays(planned_rays)?;
        let plane = shadow_catcher::Plane::new(&opts.receiver)?;
        let mut frames = Vec::with_capacity(count);
        for i in 0..count {
            let frame = first + i as i64;
            let center_seconds = RegisteredShutter::time(frame, rate);
            let camera_at_center =
                animate::sample_context(scene, animation, center_seconds)?.camera;
            if !plane.strictly_front(camera_at_center.eye) {
                return Err(bad(
                    "camera must lie on facing side of explicit photo terminal",
                ));
            }
            frames.push(GlossyFramePlan {
                frame,
                center_seconds,
                camera_at_center,
                tap_times_seconds: shutter.taps(frame, rate)?,
            });
        }
        Ok(Self {
            original: scene,
            animation,
            opts,
            plane,
            sampled: scene.clone(),
            textures,
            draw_roles,
            quadrature,
            beam_bound,
            primary,
            planned_rays,
            planned_vndf_candidates,
            actual_rays: 0,
            geometry_work: MAX_TRAVERSAL,
            compiled_triangle_samples,
            w,
            h,
            samples,
            frames,
            next: 0,
        })
    }
    pub(crate) fn frames(&self) -> &[GlossyFramePlan] {
        &self.frames
    }
    pub(crate) fn planned_primary(&self) -> u64 {
        self.primary
    }
    pub(crate) fn planned_rays(&self) -> u64 {
        self.planned_rays
    }
    pub(crate) fn planned_vndf_candidates(&self) -> u64 {
        self.planned_vndf_candidates
    }
    pub(crate) fn actual_rays(&self) -> u64 {
        self.actual_rays
    }
    pub(crate) fn traversal_work(&self) -> u64 {
        MAX_TRAVERSAL - self.geometry_work
    }
    pub(crate) fn compiled_triangle_samples(&self) -> u64 {
        self.compiled_triangle_samples
    }
    pub(crate) fn samples_per_pixel(&self) -> u64 {
        self.samples
    }
    pub(crate) fn render_next(
        &mut self,
        frame: i64,
        mut plate: Frame,
        lens: Option<&CalibratedGrid>,
    ) -> Result<(Frame, GlossyPhotoStats), String> {
        let f = self
            .frames
            .get(self.next)
            .filter(|q| q.frame == frame)
            .cloned()
            .ok_or("internal: out-of-order native glossy frame")?;
        if (plate.w, plate.h) != (self.w, self.h) {
            return Err(bad("reviewed original photo raster changed"));
        }
        super::validate_plate(&plate)?;
        let pixels = checked_pixels(self.w, self.h)?;
        let mut accum = Vec::new();
        accum
            .try_reserve_exact(pixels)
            .map_err(|e| format!("native glossy exposure allocation: {e}"))?;
        accum.resize(pixels, ExposurePixel::default());
        let camera = CameraRays::new(&f.camera_at_center, self.w, self.h)?;
        let grid = self.opts.pixel_grid;
        let start = self.geometry_work;
        let (mut primary_direct, mut secondary_direct) = (Stats::default(), Stats::default());
        let mut stats = GlossyPhotoStats::default();
        let mesh = MeshLights::default();
        for t in &f.tap_times_seconds {
            crate::guard::check();
            let ctx = animate::sample_context(self.original, self.animation, *t)?;
            self.sampled.nodes = ctx.nodes;
            self.sampled.lights = ctx.lights;
            self.sampled.camera = f.camera_at_center;
            let g = Geometry::compile(&self.sampled, &self.textures, &[])?
                .ok_or("internal: missing native glossy geometry")?;
            if g.surfaces.len() != self.draw_roles.len() {
                return Err("internal: native glossy geometry role correspondence".into());
            }
            for i in 0..g.triangles.len() {
                if i % 1024 == 0 {
                    crate::guard::check();
                }
                if g.index
                    .triangle_points(i)
                    .iter()
                    .any(|&p| !self.plane.strictly_front(p))
                {
                    return Err(bad(
                        "actual virtual triangle crosses or lies behind explicit photo terminal",
                    ));
                }
            }
            stats.actual_geometry_triangle_tap_sum = add(
                stats.actual_geometry_triangle_tap_sum,
                g.triangles.len() as u64,
            )?;
            let beams = shadow_catcher::beams(
                &self.sampled.lights,
                &self.opts.suns,
                &self.opts.area_lights,
                None,
            )?;
            if beams.len() as u64 > self.beam_bound {
                return Err("internal: native glossy sampled direct beams exceed plan".into());
            }
            for y in 0..self.h {
                crate::guard::check();
                for x in 0..self.w {
                    let i = y * self.w + x;
                    let base: V3 = std::array::from_fn(|j| f64::from(plate.d[i * 4 + j]));
                    for v in 0..grid {
                        for u in 0..grid {
                            let d = match lens.and_then(|l| l.at(x, y, u, v)) {
                                Some(s) => camera.calibrated(s.xy, s.differential).0,
                                None => camera.direction(
                                    x as f64 + (u as f64 + 0.5) / grid as f64,
                                    y as f64 + (v as f64 + 0.5) / grid as f64,
                                ),
                            };
                            let ray = Ray {
                                origin: camera.origin,
                                direction: d,
                                t_min: camera.near,
                                t_max: 4e9,
                            };
                            stats.primary_subsamples += 1;
                            stats.primary_geometry_queries += 1;
                            stats.plane_queries += 1;
                            let recv = self.plane.hit_depth(ray.origin, d, ray.t_min);
                            let hit = g.index.closest(&ray, &mut self.geometry_work, |_| true)?;
                            let depth = recv.map_or(ray.t_max, |(z, _)| z);
                            let mut same = [true; 3];
                            let rgb = if let Some(h) = hit.as_ref().filter(|h| h.t < depth) {
                                same = [false; 3];
                                let face = &g.triangles[h.triangle];
                                if dot(face.geometric, d) >= 0. {
                                    stats.black_opaque_backface_subsamples += 1;
                                    [0.; 3]
                                } else {
                                    stats.visible_front_subsamples += 1;
                                    match self.draw_roles[face.surface] {
                                        GlossyRole::Emission(e) => {
                                            stats.visible_emission_subsamples += 1;
                                            e
                                        }
                                        role => {
                                            let mut p = g.surface(
                                                h,
                                                &ray,
                                                [[0.; 3]; 2],
                                                grid,
                                                &self.textures,
                                            )?;
                                            if matches!(role, GlossyRole::Reflector) {
                                                stats.visible_glossy_subsamples += 1;
                                                p.n = p.g;
                                            } else {
                                                stats.visible_ordinary_subsamples += 1;
                                            }
                                            let direct = shade(
                                                &p,
                                                &g,
                                                &beams,
                                                &[],
                                                &mesh,
                                                [0.; 3],
                                                &mut primary_direct,
                                                &mut self.geometry_work,
                                            )?;
                                            if matches!(role, GlossyRole::Reflector) {
                                                let indirect = self.quadrature.reflected(
                                                    &p,
                                                    &g,
                                                    &self.draw_roles,
                                                    &beams,
                                                    &self.textures,
                                                    &mut stats.glossy,
                                                    &mut secondary_direct,
                                                    &mut self.geometry_work,
                                                )?;
                                                std::array::from_fn(|j| direct[j] + indirect[j])
                                            } else {
                                                direct
                                            }
                                        }
                                    }
                                }
                            } else if recv.is_some() {
                                stats.photo_terminal_subsamples += 1;
                                base
                            } else {
                                stats.outside_receiver_subsamples += 1;
                                base
                            };
                            if rgb
                                .iter()
                                .any(|v| !v.is_finite() || v.abs() > f32::MAX as f64)
                            {
                                return Err(bad(
                                    "unrepresentable native rough reflected scene-linear radiance",
                                ));
                            }
                            for j in 0..3 {
                                accum[i].rgb[j] += rgb[j];
                                accum[i].untouched[j] &= same[j];
                            }
                        }
                    }
                }
            }
        }
        stats.primary_direct_shadow_rays = primary_direct.shadow_rays;
        stats.primary_direct_blocked_rays = primary_direct.blocked_rays;
        stats.glossy.secondary_direct_shadow_rays = secondary_direct.shadow_rays;
        stats.glossy.secondary_direct_blocked_rays = secondary_direct.blocked_rays;
        stats.actual_traversal_work = start - self.geometry_work;
        stats.actual_native_rays = add(
            add(stats.primary_geometry_queries, stats.plane_queries)?,
            add(
                add(
                    stats.primary_direct_shadow_rays,
                    stats.glossy.reflection_rays,
                )?,
                stats.glossy.secondary_direct_shadow_rays,
            )?,
        )?;
        let expected_primary = mul(pixels as u64, self.samples)?;
        let q = &stats.glossy;
        if stats.primary_subsamples != expected_primary
            || stats.primary_geometry_queries != expected_primary
            || stats.plane_queries != expected_primary
            || stats.visible_front_subsamples
                + stats.black_opaque_backface_subsamples
                + stats.photo_terminal_subsamples
                + stats.outside_receiver_subsamples
                != expected_primary
            || stats.visible_emission_subsamples
                + stats.visible_ordinary_subsamples
                + stats.visible_glossy_subsamples
                != stats.visible_front_subsamples
            || q.glossy_primary_subsamples != stats.visible_glossy_subsamples
            || q.vndf_sample_candidates
                != mul(
                    q.glossy_primary_subsamples,
                    self.quadrature.samples() as u64,
                )?
            || q.below_hemisphere + q.reflection_rays != q.vndf_sample_candidates
            || q.known_escape_misses + q.opaque_geometry_hits != q.reflection_rays
            || q.opaque_backface_blocks + q.reflected_emission_hits + q.reflected_ordinary_hits
                != q.opaque_geometry_hits
            || q.reflected_glossy_terminal_direct_hits > q.reflected_ordinary_hits
            || q.secondary_direct_shadow_rays > mul(q.reflected_ordinary_hits, self.beam_bound)?
            || stats.primary_direct_shadow_rays > mul(expected_primary, self.beam_bound)?
        {
            return Err("internal: native glossy actual ray/sample accounting mismatch".into());
        }
        let total_taps = self
            .frames
            .iter()
            .map(|f| f.tap_times_seconds.len() as u64)
            .sum::<u64>();
        if total_taps == 0
            || self.compiled_triangle_samples % total_taps != 0
            || stats.actual_geometry_triangle_tap_sum
                != mul(
                    self.compiled_triangle_samples / total_taps,
                    f.tap_times_seconds.len() as u64,
                )?
        {
            return Err("internal: native glossy actual geometry/tap count mismatch".into());
        }
        self.actual_rays = add(self.actual_rays, stats.actual_native_rays)?;
        if self.actual_rays > self.planned_rays {
            return Err("internal: actual native glossy rays exceed admitted shot".into());
        }
        for (i, a) in accum.into_iter().enumerate() {
            if i % 65536 == 0 {
                crate::guard::check();
            }
            let original: [f32; 4] = plate.d[i * 4..i * 4 + 4].try_into().unwrap();
            for j in 0..3 {
                if a.untouched[j] {
                    stats.unchanged_original_channel_words += 1;
                    continue;
                }
                let v = a.rgb[j] / self.samples as f64;
                if !v.is_finite() || v.abs() > f32::MAX as f64 {
                    return Err(bad(
                        "resolved rough reflected scene-linear radiance overflow",
                    ));
                }
                plate.d[i * 4 + j] = v as f32;
            }
            if plate.d[i * 4..i * 4 + 4]
                .iter()
                .zip(original)
                .all(|(a, b)| a.to_bits() == b.to_bits())
            {
                stats.unchanged_original_pixels += 1;
            } else {
                stats.changed_pixels += 1;
            }
        }
        self.next += 1;
        Ok((plate, stats))
    }
}
