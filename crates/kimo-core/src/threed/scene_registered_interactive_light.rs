//! True finite geometric virtual mesh light added to an explicit known diffuse
//! photographic receiver. Preserve the existing captured baseline: no guessed
//! real irradiance, inferred photographic reflectance, or old shadow removal.
use super::super::{
    mesh_emitter::{planned_samples, MeshReceiverStats},
    shutter_clone_budget, validate_shutter_animation, Role, Transport, TransportSurface,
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

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct InteractiveMeshEmitter {
    pub material: usize,
    pub radiance: V3,
    pub subdivisions: usize,
}
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct InteractiveLightOptions {
    pub receiver: shadow_catcher::Receiver,
    pub reflectance_rgb: V3,
    pub photo_light_contract: String,
    pub pixel_grid: usize,
    #[serde(default)]
    pub suns: Vec<shadow_catcher::Sun>,
    #[serde(default)]
    pub area_lights: Vec<shadow_catcher::AreaLight>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub real_holdout_nodes: Vec<usize>,
}
#[derive(Clone, Debug, Serialize)]
pub(crate) struct InteractiveFramePlan {
    pub frame: i64,
    pub center_seconds: f64,
    pub camera_at_center: Camera,
    pub tap_times_seconds: Vec<f64>,
}
#[derive(Clone, Debug, Default, Serialize)]
pub(crate) struct InteractiveStats {
    pub primary_subsamples: u64,
    pub actual_primary_geometry_queries: u64,
    pub plane_queries: u64,
    pub ordinary_cg_subsamples: u64,
    pub visible_mesh_emitter_subsamples: u64,
    pub black_opaque_emitter_backface_subsamples: u64,
    pub black_opaque_cg_backface_subsamples: u64,
    pub certified_front_geometry_triangle_tap_sum: u64,
    pub real_holdout_subsamples: u64,
    pub photo_receiver_subsamples: u64,
    pub outside_receiver_subsamples: u64,
    pub photo_lit_subsamples: u64,
    pub photo_mesh: MeshReceiverStats,
    pub cg_direct_shadow_rays: u64,
    pub cg_direct_blocked_rays: u64,
    pub cg_mesh_shadow_rays: u64,
    pub cg_mesh_blocked_rays: u64,
    pub max_photo_addition_rgb: V3,
    pub active_emitter_triangle_tap_sum: u64,
    pub active_emitter_sample_tap_sum: u64,
    pub active_emitter_area_max: f64,
    pub unchanged_original_pixels: usize,
    pub unchanged_original_channel_words: usize,
    pub changed_pixels: usize,
    pub actual_traversal_work: u64,
    pub actual_native_rays: u64,
}
const CONTRACT: &str = "additive_virtual_mesh_only_preserve_original_baseline";
fn bad(s: &str) -> String {
    format!("invalid_photographic_mesh_light: {s}")
}
fn mul(a: u64, b: u64) -> Result<u64, String> {
    a.checked_mul(b)
        .ok_or("limit_exceeded: interactive mesh lighting work product".into())
}
fn add(a: u64, b: u64) -> Result<u64, String> {
    a.checked_add(b)
        .ok_or("limit_exceeded: interactive mesh lighting work sum".into())
}
pub(crate) struct RegisteredInteractiveLightRunner<'a> {
    original: &'a Scene,
    animation: &'a Animation,
    opts: &'a InteractiveLightOptions,
    plane: shadow_catcher::Plane,
    holdout: Vec<bool>,
    has_holdouts: bool,
    roles: Vec<Role>,
    sampled: Scene,
    textures: TextureSet,
    mesh_samples: u64,
    beam_bound: u64,
    primary: u64,
    total_rays: u64,
    planned_evaluations: u64,
    actual_rays: u64,
    geom_work: u64,
    compiled_triangle_samples: u64,
    w: usize,
    h: usize,
    samples: u64,
    frames: Vec<InteractiveFramePlan>,
    next: usize,
}
impl<'a> RegisteredInteractiveLightRunner<'a> {
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn prepare(
        scene: &'a Scene,
        animation: &'a Animation,
        opts: &'a InteractiveLightOptions,
        emitters: &[InteractiveMeshEmitter],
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
            || opts.photo_light_contract != CONTRACT
        {
            return Err(bad("canonical 1..16 frames, <=64 taps, grid 1/2/4 and explicit additive virtual mesh only baseline contract required"));
        }
        if opts
            .reflectance_rgb
            .iter()
            .any(|v| !v.is_finite() || !(0. ..=1.).contains(v))
        {
            return Err(bad(
                "explicit finite known Lambertian RGB reflectance 0..1 required",
            ));
        }
        if !(1..=16).contains(&emitters.len()) || opts.real_holdout_nodes.len() > 64 {
            return Err(bad("1..16 explicit mesh emitter material roles and <=64 authored real holdouts required"));
        }
        let pixels = checked_pixels(w, h)?;
        let samples = (opts.pixel_grid * opts.pixel_grid * shutter.samples) as u64;
        let primary = mul(mul(pixels as u64, samples)?, count as u64)?;
        if primary > 8_388_608 {
            return Err("limit_exceeded: interactive mesh primary camera samples".into());
        }
        // Reject any heavier unsupported source before examining its payload.
        if scene
            .sources
            .iter()
            .any(|s| !matches!(s, Source::Primitive { .. } | Source::Stream { .. }))
        {
            return Err(
                "unsupported_photographic_mesh_light: explicit rigid primitive/indexed stream only"
                    .into(),
            );
        }
        // Bound all explicit descriptors before the full stream validator
        // or any triangle/texture allocation (including unused sources).
        if scene.sources.len() > 64 || scene.nodes.len() > 256 || scene.materials.len() > 64 {
            return Err("limit_exceeded: interactive mesh scene descriptor count".into());
        }
        let mut original_v = 0u64;
        let mut original_t = 0u64;
        for source in &scene.sources {
            let (v, t) = match source {
                Source::Primitive { primitive } => primitive.counts()?,
                Source::Stream { stream } => (stream.vertices.len(), stream.indices.len()),
                _ => return Err("unsupported_photographic_mesh_light: source role".into()),
            };
            original_v = add(original_v, v as u64)?;
            original_t = add(original_t, t as u64)?;
            if original_v > 500_000 || original_t > 250_000 {
                return Err("limit_exceeded: interactive mesh original topology".into());
            }
        }
        crate::threed::scene::validate(scene)?;
        validate_shutter_animation(scene, animation)?;
        let (clone_bytes, triangles) = shutter_clone_budget(scene, count * shutter.samples)?;
        let memory = pixels
            .checked_mul(std::mem::size_of::<ExposurePixel>() + 16)
            .and_then(|n| n.checked_add(clone_bytes))
            .ok_or("limit_exceeded: interactive mesh exposure and sampled geometry memory")?;
        crate::resource_limits::reserve(memory)?;
        if scene.materials.iter().any(|m| {
            [&m.base, &m.metal_rough, &m.occlusion, &m.normal]
                .iter()
                .any(|s| s.is_some())
        }) {
            return Err(
                "unsupported_photographic_mesh_light: opaque untextured material role only".into(),
            );
        }
        let textures = TextureSet::prepare(&[], 0)?;
        let transport = Transport {
            surfaces: emitters
                .iter()
                .map(|e| TransportSurface::MeshEmitter {
                    material: e.material,
                    radiance: e.radiance,
                    subdivisions: e.subdivisions,
                })
                .collect(),
        };
        let roles = transport.roles(scene, &textures)?;
        let mesh_samples = planned_samples(scene, &roles)? as u64;
        let mut holdout = vec![false; scene.nodes.len()];
        for &index in &opts.real_holdout_nodes {
            let slot = holdout
                .get_mut(index)
                .ok_or_else(|| bad("real holdout node index out of range"))?;
            if *slot {
                return Err(bad("duplicate real holdout node"));
            }
            let n = &scene.nodes[index];
            if !scene.materials[n.material].double_sided
                || animation.nodes.iter().any(|q| q.node == index)
                || !matches!(roles[n.material], Role::Ordinary)
            {
                return Err(bad(
                    "real holdout needs static double-sided opaque nonemitter geometry",
                ));
            }
            *slot = true;
        }
        let has_holdouts = holdout.iter().any(|v| *v);
        // Baseline direct lights illuminate ordinary virtual CG only. The
        // captured photo is unchanged by them, so no legacy shadow ratio.
        shadow_catcher::beams(&scene.lights, &opts.suns, &opts.area_lights, None)?;
        let mut beam_bound = scene.lights.len() as u64;
        for sun in &opts.suns {
            beam_bound = add(beam_bound, (sun.samples as u64).saturating_sub(1))?;
        }
        for area in &opts.area_lights {
            let n = area.samples_per_axis as u64;
            beam_bound = add(beam_bound, mul(n, n)?)?;
        }
        let camera_queries = if has_holdouts { 3 } else { 2 }; // plane + actual geometry, possibly separate real/virtual
        let total_rays = mul(
            primary,
            add(add(camera_queries, beam_bound)?, mesh_samples)?,
        )?;
        admit_total_rays(total_rays)?;
        // Candidate evaluation and actual finite-ray charge include every
        // emitter group even when back-facing or black/occluded. Groups <=
        // sample count. These conservative CPU operations are not only the
        // subset of actually launched positive-cosine visibility segments.
        let planned_evaluations = mul(
            primary,
            add(add(camera_queries, beam_bound)?, mul(mesh_samples, 2)?)?,
        )?;
        if planned_evaluations
            > crate::resource_limits::current()
                .max_samples
                .saturating_mul(2)
                .min(96_000_000)
        {
            return Err(
                "limit_exceeded: interactive mesh candidate and ray evaluation envelope".into(),
            );
        }
        let plane = shadow_catcher::Plane::new(&opts.receiver)?;
        let mut frames = Vec::with_capacity(count);
        for i in 0..count {
            let frame = first + i as i64;
            let center_seconds = RegisteredShutter::time(frame, rate);
            let camera_at_center =
                animate::sample_context(scene, animation, center_seconds)?.camera;
            if !plane.strictly_front(camera_at_center.eye) {
                return Err(bad(
                    "camera must be on facing side of authored diffuse photo receiver",
                ));
            }
            frames.push(InteractiveFramePlan {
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
            holdout,
            has_holdouts,
            roles,
            sampled: scene.clone(),
            textures,
            mesh_samples,
            beam_bound,
            primary,
            total_rays,
            planned_evaluations,
            actual_rays: 0,
            geom_work: MAX_TRAVERSAL,
            compiled_triangle_samples: triangles,
            w,
            h,
            samples,
            frames,
            next: 0,
        })
    }
    pub(crate) fn planned_rays(&self) -> u64 {
        self.total_rays
    }
    pub(crate) fn planned_evaluations(&self) -> u64 {
        self.planned_evaluations
    }
    pub(crate) fn planned_primary(&self) -> u64 {
        self.primary
    }
    pub(crate) fn actual_rays(&self) -> u64 {
        self.actual_rays
    }
    pub(crate) fn traversal_work(&self) -> u64 {
        MAX_TRAVERSAL - self.geom_work
    }
    pub(crate) fn compiled_triangle_samples(&self) -> u64 {
        self.compiled_triangle_samples
    }
    pub(crate) fn samples_per_pixel(&self) -> u64 {
        self.samples
    }
    pub(crate) fn frames(&self) -> &[InteractiveFramePlan] {
        &self.frames
    }
    pub(crate) fn render_next(
        &mut self,
        frame: i64,
        mut plate: Frame,
        lens: Option<&CalibratedGrid>,
    ) -> Result<(Frame, InteractiveStats), String> {
        let f = self
            .frames
            .get(self.next)
            .filter(|f| f.frame == frame)
            .cloned()
            .ok_or("internal: out-of-order interactive mesh frame")?;
        if (plate.w, plate.h) != (self.w, self.h) {
            return Err(bad("reviewed plate raster changed"));
        }
        super::validate_plate(&plate)?;
        for (i, p) in plate.d.chunks_exact(4).enumerate() {
            if i % 65536 == 0 {
                crate::guard::check();
            }
            if p[..3].iter().any(|x| *x < 0.) {
                return Err(bad(
                    "explicit known photographed scene-linear nonnegative radiance required",
                ));
            }
        }
        let pixels = checked_pixels(self.w, self.h)?;
        let mut accum = Vec::new();
        accum
            .try_reserve_exact(pixels)
            .map_err(|e| format!("interactive mesh exposure allocation: {e}"))?;
        accum.resize(pixels, ExposurePixel::default());
        let camera = CameraRays::new(&f.camera_at_center, self.w, self.h)?;
        let grid = self.opts.pixel_grid;
        let start_work = self.geom_work;
        let mut stats = InteractiveStats::default();
        let mut beauty = Stats::default();
        for t in &f.tap_times_seconds {
            crate::guard::check();
            let ctx = animate::sample_context(self.original, self.animation, *t)?;
            self.sampled.nodes = ctx.nodes;
            self.sampled.lights = ctx.lights;
            self.sampled.camera = f.camera_at_center;
            let g = Geometry::compile(&self.sampled, &self.textures, &self.roles)?
                .ok_or("internal: no instantiated emitter geometry")?;
            // All actual geometry is strictly in the camera-facing halfspace
            // at each tap. Thus no straight virtual mesh light path between a
            // source and a CG/known plane receiver passes through an unmodeled
            // opaque photographic plane. No ambiguous behind-plane CG.
            for id in 0..g.triangles.len() {
                if id % 1024 == 0 {
                    crate::guard::check();
                }
                if g.index
                    .triangle_points(id)
                    .iter()
                    .any(|&p| !self.plane.strictly_front(p))
                {
                    return Err(bad("instantiated mesh geometry crosses or lies behind known photo receiver plane"));
                }
            }
            stats.certified_front_geometry_triangle_tap_sum = add(
                stats.certified_front_geometry_triangle_tap_sum,
                g.triangles.len() as u64,
            )?;
            let mesh = MeshLights::build(&g, self.mesh_samples as usize)?;
            stats.active_emitter_triangle_tap_sum = add(
                stats.active_emitter_triangle_tap_sum,
                mesh.active_triangles as u64,
            )?;
            stats.active_emitter_sample_tap_sum =
                add(stats.active_emitter_sample_tap_sum, mesh.samples as u64)?;
            stats.active_emitter_area_max = stats.active_emitter_area_max.max(mesh.active_area);
            if !stats.active_emitter_area_max.is_finite() {
                return Err(bad("nonfinite total instantiated emitter area"));
            }
            let direct = shadow_catcher::beams(
                &self.sampled.lights,
                &self.opts.suns,
                &self.opts.area_lights,
                None,
            )?;
            if direct.len() as u64 > self.beam_bound {
                return Err("internal: sampled baseline CG light count exceeds plan".into());
            }
            for y in 0..self.h {
                crate::guard::check();
                for x in 0..self.w {
                    let i = y * self.w + x;
                    let base: V3 = std::array::from_fn(|j| f64::from(plate.d[4 * i + j]));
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
                            stats.plane_queries += 1;
                            let recv = self.plane.hit_depth(ray.origin, d, ray.t_min);
                            let real = if self.has_holdouts {
                                stats.actual_primary_geometry_queries += 1;
                                g.index.closest(&ray, &mut self.geom_work, |id| {
                                    self.holdout[g.triangles[id].surface]
                                })?
                            } else {
                                None
                            };
                            stats.actual_primary_geometry_queries += 1;
                            // Actual opaque visibility doesn't cull backs.
                            let virtual_hit = g.index.closest(&ray, &mut self.geom_work, |id| {
                                !self.holdout[g.triangles[id].surface]
                            })?;
                            let rd = real.as_ref().map_or(ray.t_max, |h| h.t);
                            let pd = recv.map_or(ray.t_max, |(z, _)| z);
                            let mut unchanged = [true; 3];
                            let rgb = if let Some(hit) =
                                virtual_hit.as_ref().filter(|h| h.t < pd && h.t < rd)
                            {
                                unchanged = [false; 3];
                                match g.role(hit.triangle) {
                                    Role::MeshEmitter(e) => {
                                        // Emission is one-sided, opacity is not.
                                        // Never reveal a fictitious photograph
                                        // through the nonemitting back face.
                                        if dot(g.triangles[hit.triangle].geometric, d) < 0. {
                                            stats.visible_mesh_emitter_subsamples += 1;
                                            e.radiance
                                        } else {
                                            stats.black_opaque_emitter_backface_subsamples += 1;
                                            [0.; 3]
                                        }
                                    }
                                    Role::Ordinary => {
                                        let face = &g.triangles[hit.triangle];
                                        if !g.surfaces[face.surface].double_sided
                                            && dot(face.geometric, d) >= 0.
                                        {
                                            stats.black_opaque_cg_backface_subsamples += 1;
                                            [0.; 3]
                                        } else {
                                            stats.ordinary_cg_subsamples += 1;
                                            let p = g.surface(
                                                hit,
                                                &ray,
                                                [[0.; 3]; 2],
                                                grid,
                                                &self.textures,
                                            )?;
                                            shade(
                                                &p,
                                                &g,
                                                &direct,
                                                &[],
                                                &mesh,
                                                [0.; 3],
                                                &mut beauty,
                                                &mut self.geom_work,
                                            )?
                                        }
                                    }
                                    _ => {
                                        return Err(
                                            "internal: unsupported interactive material role"
                                                .into(),
                                        )
                                    }
                                }
                            } else if real.is_some() && rd <= pd {
                                stats.real_holdout_subsamples += 1;
                                base
                            } else if let Some((_, point)) = recv {
                                stats.photo_receiver_subsamples += 1;
                                if self.opts.reflectance_rgb == [0.; 3] {
                                    base
                                } else {
                                    let ir = mesh.receiver_irradiance(
                                        point,
                                        self.plane.n,
                                        &g,
                                        &mut stats.photo_mesh,
                                        &mut self.geom_work,
                                    )?;
                                    let addition: V3 = std::array::from_fn(|j| {
                                        self.opts.reflectance_rgb[j] * ir[j] / std::f64::consts::PI
                                    });
                                    if addition.iter().any(|v| !v.is_finite() || *v < 0.) {
                                        return Err(bad("invalid added Lambertian radiance"));
                                    }
                                    stats.photo_lit_subsamples +=
                                        u64::from(addition.iter().any(|&v| v != 0.));
                                    for j in 0..3 {
                                        unchanged[j] = addition[j] == 0.;
                                        stats.max_photo_addition_rgb[j] =
                                            stats.max_photo_addition_rgb[j].max(addition[j]);
                                    }
                                    std::array::from_fn(|j| base[j] + addition[j])
                                }
                            } else {
                                stats.outside_receiver_subsamples += 1;
                                base
                            };
                            if rgb
                                .iter()
                                .any(|v| !v.is_finite() || *v < 0. || *v > f32::MAX as f64)
                            {
                                return Err(bad(
                                    "negative/nonfinite or unrepresentable scene-linear radiance",
                                ));
                            }
                            for j in 0..3 {
                                accum[i].rgb[j] += rgb[j];
                                accum[i].untouched[j] &= unchanged[j];
                            }
                        }
                    }
                }
            }
        }
        stats.cg_direct_shadow_rays = beauty.shadow_rays;
        stats.cg_direct_blocked_rays = beauty.blocked_rays;
        stats.cg_mesh_shadow_rays = beauty.mesh_shadow_rays;
        stats.cg_mesh_blocked_rays = beauty.mesh_blocked_rays;
        stats.actual_traversal_work = start_work - self.geom_work;
        stats.actual_native_rays = add(
            add(stats.actual_primary_geometry_queries, stats.plane_queries)?,
            add(stats.cg_direct_shadow_rays, stats.photo_mesh.shadow_rays)?,
        )?;
        let frame_primary = mul(pixels as u64, self.samples)?;
        if stats.primary_subsamples != frame_primary
            || add(
                stats.photo_mesh.groups_tested,
                stats.photo_mesh.sample_candidates,
            )? > mul(frame_primary, mul(self.mesh_samples, 2)?)?
            || stats.active_emitter_sample_tap_sum
                != mul(self.mesh_samples, f.tap_times_seconds.len() as u64)?
        {
            return Err(
                "internal: native mesh candidate/sample accounting exceeded admitted lattice"
                    .into(),
            );
        }
        let all_taps = self
            .frames
            .iter()
            .map(|f| f.tap_times_seconds.len() as u64)
            .sum::<u64>();
        if all_taps == 0
            || self.compiled_triangle_samples % all_taps != 0
            || stats.certified_front_geometry_triangle_tap_sum
                != mul(
                    self.compiled_triangle_samples / all_taps,
                    f.tap_times_seconds.len() as u64,
                )?
        {
            return Err("internal: actual front geometry certification count differs from admitted native topology".into());
        }
        self.actual_rays = add(self.actual_rays, stats.actual_native_rays)?;
        if self.actual_rays > self.total_rays {
            return Err("internal: actual interactive mesh rays exceed admitted shot plan".into());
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
                if !v.is_finite() || v < 0. || v > f32::MAX as f64 {
                    return Err(bad("resolved radiance outside native FLOAT32 range"));
                }
                plate.d[i * 4 + j] = v as f32;
            }
            if plate.d[i * 4..i * 4 + 4]
                .iter()
                .zip(original)
                .all(|(u, v)| u.to_bits() == v.to_bits())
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
