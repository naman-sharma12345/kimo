//! Static reciprocal multi-bounce native diffuse patches on a reviewed
//! photograph. The known authored plane is an additive receiver only;
//! unknown captured radiance never becomes a scene emitter or blocker.
use super::super::{
    radiosity::{
        self, add, mul, RadiosityConfig, RadiosityMaterial, ReceiverStats, SolveReceipt, Solved,
    },
    validate_shutter_animation,
};
use super::{
    admit_total_rays, checked_pixels, dot, shadow_catcher, CalibratedGrid, CameraRays, Frame, Ray,
    RegisteredShutter, Scene, MAX_TRAVERSAL, V3,
};
use crate::{
    camera_projection::Camera,
    threed::animate::{self, Animation},
};
use serde::{Deserialize, Serialize};

const CONTRACT: &str =
    "additive_virtual_diffuse_emission_and_reflection_preserve_original_baseline";
fn bad(s: &str) -> String {
    format!("invalid_photographic_radiosity: {s}")
}
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct RadiosityPhotoOptions {
    pub receiver: shadow_catcher::Receiver,
    pub reflectance_rgb: V3,
    pub photo_light_contract: String,
    pub pixel_grid: usize,
}
#[derive(Clone, Debug, Serialize)]
pub(crate) struct RadiosityFramePlan {
    pub frame: i64,
    pub center_seconds: f64,
    pub camera_at_center: Camera,
    pub tap_times_seconds: Vec<f64>,
}
#[derive(Clone, Debug, Default, Serialize)]
pub(crate) struct RadiosityPhotoStats {
    pub primary_subsamples: u64,
    pub primary_geometry_queries: u64,
    pub plane_queries: u64,
    pub visible_front_patch_subsamples: u64,
    pub black_opaque_backface_subsamples: u64,
    pub visible_emitting_patch_subsamples: u64,
    pub visible_reflected_patch_subsamples: u64,
    pub photo_receiver_subsamples: u64,
    pub outside_receiver_subsamples: u64,
    pub photo_lit_subsamples: u64,
    pub photo: ReceiverStats,
    pub unchanged_original_pixels: usize,
    pub unchanged_original_channel_words: usize,
    pub changed_pixels: usize,
    pub actual_native_rays: u64,
    pub actual_traversal_work: u64,
}
pub(crate) struct RegisteredRadiosityRunner {
    solved: Solved,
    plane: shadow_catcher::Plane,
    reflectance: V3,
    grid: usize,
    w: usize,
    h: usize,
    frames: Vec<RadiosityFramePlan>,
    next: usize,
    primary: u64,
    all_samples: u64,
    planned_rays: u64,
    planned_photo_evaluations: u64,
    actual_rays: u64,
    work: u64,
}
impl RegisteredRadiosityRunner {
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn prepare(
        scene: &Scene,
        animation: &Animation,
        opts: &RadiosityPhotoOptions,
        materials: &[RadiosityMaterial],
        cfg: RadiosityConfig,
        w: usize,
        h: usize,
        first: i64,
        count: usize,
        rate: (i64, i64),
        shutter: RegisteredShutter,
    ) -> Result<Self, String> {
        shutter.validate()?;
        if !matches!(opts.pixel_grid, 1 | 2 | 4)
            || opts.photo_light_contract != CONTRACT
            || !opts
                .reflectance_rgb
                .iter()
                .all(|x| x.is_finite() && (0. ..=1.).contains(x))
            || !animation.nodes.is_empty()
            || !animation.lights.is_empty()
            || shutter.samples != 1
            || !(1..=16).contains(&count)
            || first < 0
            || first
                .checked_add(count as i64)
                .is_none_or(|x| x > 1_000_000)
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
        {
            return Err(bad("one center shutter sample, static geometry and emission, canonical frame clock, known additive-only photo reflectance and grid 1/2/4 required"));
        }
        let pixels = checked_pixels(w, h)?;
        let primary = mul(
            mul(pixels as u64, (opts.pixel_grid * opts.pixel_grid) as u64)?,
            count as u64,
        )?;
        if primary > 8_388_608 {
            return Err("limit_exceeded: radiosity primary photo subsamples".into());
        }
        let plan = radiosity::plan(scene, materials, cfg)?;
        validate_shutter_animation(scene, animation)?;
        // Complete candidate lattice, not only positive-cosine rays. Static
        // solve uses the same actual BVH once, then all photographed frames.
        let photo_samples = if opts.reflectance_rgb == [0.; 3] {
            0
        } else {
            plan.all_samples
        };
        let group_bound = if photo_samples == 0 {
            0
        } else {
            plan.patches as u64
        };
        let planned_rays = add(plan.pair_candidates, mul(primary, add(2, photo_samples)?)?)?;
        admit_total_rays(planned_rays)?;
        let planned_photo_evaluations = mul(primary, add(group_bound, photo_samples)?)?;
        if planned_photo_evaluations
            > crate::resource_limits::current()
                .max_samples
                .saturating_mul(2)
                .min(96_000_000)
        {
            return Err("limit_exceeded: native radiosity photo candidate evaluations".into());
        }
        crate::resource_limits::reserve(
            pixels
                .checked_mul(16)
                .ok_or("limit_exceeded: radiosity plate memory")?,
        )?;
        let plane = shadow_catcher::Plane::new(&opts.receiver)?;
        let mut frames = Vec::with_capacity(count);
        for i in 0..count {
            let frame = first + i as i64;
            let center_seconds = RegisteredShutter::time(frame, rate);
            let camera_at_center =
                animate::sample_context(scene, animation, center_seconds)?.camera;
            if !plane.strictly_front(camera_at_center.eye) {
                return Err(bad("camera must lie on facing side of known receiver"));
            }
            frames.push(RadiosityFramePlan {
                frame,
                center_seconds,
                camera_at_center,
                tap_times_seconds: shutter.taps(frame, rate)?,
            });
        }
        let mut work = MAX_TRAVERSAL;
        let solved = radiosity::prepare(scene, materials, cfg, plan, &mut work)?;
        solved.validate_receiver(&plane)?;
        let actual_rays = solved.receipt.exchange_stats.positive_finite_connections;
        Ok(Self {
            solved,
            plane,
            reflectance: opts.reflectance_rgb,
            grid: opts.pixel_grid,
            w,
            h,
            frames,
            next: 0,
            primary,
            all_samples: photo_samples,
            planned_rays,
            planned_photo_evaluations,
            actual_rays,
            work,
        })
    }
    pub(crate) fn receipt(&self) -> &SolveReceipt {
        &self.solved.receipt
    }
    pub(crate) fn frames(&self) -> &[RadiosityFramePlan] {
        &self.frames
    }
    pub(crate) fn planned_rays(&self) -> u64 {
        self.planned_rays
    }
    pub(crate) fn planned_primary(&self) -> u64 {
        self.primary
    }
    pub(crate) fn planned_photo_evaluations(&self) -> u64 {
        self.planned_photo_evaluations
    }
    pub(crate) fn actual_rays(&self) -> u64 {
        self.actual_rays
    }
    pub(crate) fn traversal_work(&self) -> u64 {
        MAX_TRAVERSAL - self.work
    }
    pub(crate) fn samples_per_pixel(&self) -> usize {
        self.grid * self.grid
    }
    pub(crate) fn render_next(
        &mut self,
        frame: i64,
        mut plate: Frame,
        lens: Option<&CalibratedGrid>,
    ) -> Result<(Frame, RadiosityPhotoStats), String> {
        let f = self
            .frames
            .get(self.next)
            .filter(|f| f.frame == frame)
            .ok_or("internal: out-of-order diffuse radiosity frame")?;
        if (plate.w, plate.h) != (self.w, self.h) {
            return Err(bad("reviewed photograph raster changed"));
        }
        super::validate_plate(&plate)?;
        for (i, p) in plate.d.chunks_exact(4).enumerate() {
            if i % 65536 == 0 {
                crate::guard::check();
            }
            if p[..3].iter().any(|x| *x < 0.) {
                return Err(bad(
                    "explicit known nonnegative scene-linear recorded baseline required",
                ));
            }
        }
        let start = self.work;
        let camera = CameraRays::new(&f.camera_at_center, self.w, self.h)?;
        let mut stats = RadiosityPhotoStats::default();
        for y in 0..self.h {
            crate::guard::check();
            for x in 0..self.w {
                let i = (y * self.w + x) * 4;
                let original: [f32; 4] = plate.d[i..i + 4].try_into().unwrap();
                let base: V3 = std::array::from_fn(|c| f64::from(original[c]));
                let mut accum = [0.; 3];
                let mut untouched = [true; 3];
                for v in 0..self.grid {
                    for u in 0..self.grid {
                        let d = match lens.and_then(|l| l.at(x, y, u, v)) {
                            Some(s) => camera.calibrated(s.xy, s.differential).0,
                            None => camera.direction(
                                x as f64 + (u as f64 + 0.5) / self.grid as f64,
                                y as f64 + (v as f64 + 0.5) / self.grid as f64,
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
                        stats.primary_geometry_queries += 1;
                        let recv = self.plane.hit_depth(ray.origin, d, ray.t_min);
                        let hit =
                            self.solved
                                .geometry
                                .index
                                .closest(&ray, &mut self.work, |_| true)?;
                        let depth = recv.map_or(ray.t_max, |(t, _)| t);
                        let mut same = [true; 3];
                        let rgb = if let Some(h) = hit.as_ref().filter(|h| h.t < depth) {
                            same = [false; 3];
                            if dot(self.solved.geometry.triangles[h.triangle].geometric, d) < 0. {
                                stats.visible_front_patch_subsamples += 1;
                                let l = self.solved.radiance(h.triangle);
                                let e = self.solved.emitted(h.triangle);
                                if e != [0.; 3] {
                                    stats.visible_emitting_patch_subsamples += 1;
                                }
                                if (0..3).any(|c| l[c] > e[c]) {
                                    stats.visible_reflected_patch_subsamples += 1;
                                }
                                l
                            } else {
                                // Backface emits/reflects no radiance, but it is
                                // still the actual nearest opaque geometry.
                                stats.black_opaque_backface_subsamples += 1;
                                [0.; 3]
                            }
                        } else if let Some((_, point)) = recv {
                            stats.photo_receiver_subsamples += 1;
                            let addition = self.solved.receiver(
                                point,
                                self.plane.n,
                                self.reflectance,
                                &mut stats.photo,
                                &mut self.work,
                            )?;
                            if addition != [0.; 3] {
                                stats.photo_lit_subsamples += 1;
                            }
                            for c in 0..3 {
                                same[c] = addition[c] == 0.;
                            }
                            std::array::from_fn(|c| base[c] + addition[c])
                        } else {
                            stats.outside_receiver_subsamples += 1;
                            base
                        };
                        for c in 0..3 {
                            if !rgb[c].is_finite() || rgb[c] < 0. || rgb[c] > f32::MAX as f64 {
                                return Err(bad("unrepresentable scene-linear radiance"));
                            }
                            accum[c] += rgb[c];
                            untouched[c] &= same[c];
                        }
                    }
                }
                for c in 0..3 {
                    if untouched[c] {
                        stats.unchanged_original_channel_words += 1;
                        continue;
                    }
                    let q = accum[c] / (self.grid * self.grid) as f64;
                    if !q.is_finite() || q < 0. || q > f32::MAX as f64 {
                        return Err(bad("resolved scene-linear radiance exceeds native FLOAT32"));
                    }
                    plate.d[i + c] = q as f32;
                }
                if plate.d[i..i + 4]
                    .iter()
                    .zip(original)
                    .all(|(a, b)| a.to_bits() == b.to_bits())
                {
                    stats.unchanged_original_pixels += 1;
                } else {
                    stats.changed_pixels += 1;
                }
            }
        }
        let frame_primary = mul((self.w * self.h) as u64, (self.grid * self.grid) as u64)?;
        let receiver_primary = stats.photo_receiver_subsamples;
        let max_groups = if self.reflectance == [0.; 3] {
            0
        } else {
            self.solved.triangle_count() as u64
        };
        if stats.primary_subsamples != frame_primary
            || stats.plane_queries != frame_primary
            || stats.primary_geometry_queries != frame_primary
            || stats.visible_front_patch_subsamples
                + stats.black_opaque_backface_subsamples
                + receiver_primary
                + stats.outside_receiver_subsamples
                != frame_primary
            || stats.photo.groups_tested != mul(receiver_primary, max_groups)?
            || stats.photo.sample_candidates > mul(receiver_primary, self.all_samples)?
            || stats.photo.positive_finite_connections > stats.photo.sample_candidates
            || stats.photo.blocked_finite_connections + stats.photo.visible_finite_connections
                != stats.photo.positive_finite_connections
        {
            return Err(
                "internal: actual diffuse radiosity photo candidate/ray accounting mismatch".into(),
            );
        }
        stats.actual_native_rays = add(
            add(stats.primary_geometry_queries, stats.plane_queries)?,
            stats.photo.positive_finite_connections,
        )?;
        stats.actual_traversal_work = start - self.work;
        self.actual_rays = add(self.actual_rays, stats.actual_native_rays)?;
        if self.actual_rays > self.planned_rays {
            return Err("internal: actual radiosity rays exceed admitted shot plan".into());
        }
        self.next += 1;
        Ok((plate, stats))
    }
}
