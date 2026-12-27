//! Joint pinhole native CG / authored planar photographic receiver composition.
//! Visibility, lighting and alpha coverage must be evaluated on the same
//! subpixel sample before resolving. Independent averaged RGBA and shadow
//! transfer cannot generally reconstruct this result.
use super::{
    admit_total_rays, bounded_vec, checked_pixels, shade, shadow_catcher, Beam, CameraRays,
    Geometry, MeshLights, Ray, Scene, Stats, TextureSet, MAX_TRAVERSAL, V3,
};
use crate::effects::Frame;
use serde::Serialize;

#[derive(Clone, Debug, Default, Serialize)]
pub struct CompositeStats {
    pub primary_rays: u64,
    pub foreground_subsamples: u64,
    pub receiver_subsamples: u64,
    pub outside_receiver_subsamples: u64,
    pub receiver_holdout_subsamples: u64,
    pub receiver_depth_ties: u64,
    pub receiver_shadowed_subsamples: u64,
    pub foreground_shadow_rays: u64,
    pub foreground_blocked_rays: u64,
    pub receiver_shadow_rays: u64,
    pub receiver_blocked_rays: u64,
    pub unchanged_pixels: usize,
    pub changed_pixels: usize,
    pub unchanged_channel_words: usize,
    pub caster_triangles: usize,
    pub area_samples: usize,
    pub planned_rays: u64,
    pub traversal_work: u64,
}
pub struct CompositeOutput {
    pub picture: Frame,
    pub stats: CompositeStats,
}

/// One same-size opaque registered plate picture. Each authored FLOAT32 RGB
/// pixel is assumed piecewise constant across its own subpixel grid. The
/// receiver is a primary geometric holdout and Lambertian shadow target, not
/// an extra visible CG mesh or an inferred illumination blocker. Existing
/// direct-light, sidedness and caster contact conventions are unchanged.
///
/// Ownership of this decoded frame is transferred: any failed ray or resource
/// limit discards the in-progress result rather than returning a partial image.
pub fn render_registered_composite(
    scene: &Scene,
    opts: &shadow_catcher::Options,
    mut plate: Frame,
) -> Result<CompositeOutput, String> {
    let (w, h) = (plate.w, plate.h);
    let pixels = checked_pixels(w, h)?;
    crate::color::frame::validate(&plate)?;
    for (i, p) in plate.d.chunks_exact(4).enumerate() {
        if i % 65536 == 0 {
            crate::guard::check();
        }
        if p[3] != 1. {
            return Err("invalid_registered_composite: plate alpha must be exactly one everywhere; no inferred background behind real transparency".into());
        }
    }

    super::super::scene::validate(scene)?;
    if scene.nodes.iter().any(|n| {
        !matches!(
            &scene.sources[n.source],
            super::super::scene::Source::Primitive { .. }
                | super::super::scene::Source::Stream { .. }
        )
    }) {
        return Err("unsupported_registered_composite: explicit static primitive or indexed stream geometry required; bake other sources first".into());
    }
    if scene.materials.iter().any(|m| {
        [&m.base, &m.metal_rough, &m.occlusion, &m.normal]
            .iter()
            .any(|s| s.is_some())
    }) {
        return Err(
            "unsupported_registered_composite: ordinary untextured opaque GGX materials required"
                .into(),
        );
    }
    if !matches!(opts.pixel_grid, 1 | 2 | 4)
        || opts
            .ambient_irradiance
            .iter()
            .any(|v| !v.is_finite() || !(0. ..=1e9).contains(v))
    {
        return Err("invalid_registered_composite: pixel_grid 1,2,4 and bounded nonnegative ambient irradiance required".into());
    }
    let plane = shadow_catcher::Plane::new(&opts.receiver)?;
    let camera = CameraRays::new(&scene.camera, w, h)?;
    let beauty_beams = shadow_catcher::beams(&scene.lights, &opts.suns, &opts.area_lights, None)?;
    // Directional catcher energies include cosine with the receiver's actual
    // normal; point and area connections evaluate it at each sampled point.
    let receiver_beams =
        shadow_catcher::beams(&scene.lights, &opts.suns, &opts.area_lights, Some(plane.n))?;
    let samples = (opts.pixel_grid * opts.pixel_grid) as u64;
    // One native primary query and one analytic plane intersection, then
    // EITHER foreground or receiver lights: both share one preflight budget
    // and one actual BVH traversal counter. No second beauty/catcher render.
    let planned = (pixels as u64)
        .checked_mul(samples)
        .and_then(|n| n.checked_mul(2 + beauty_beams.len().max(receiver_beams.len()) as u64))
        .ok_or("limit_exceeded: registered composite planned rays")?;
    admit_total_rays(planned)?;

    let textures = TextureSet::prepare(&[], 0)?;
    let geometry = Geometry::compile(scene, &textures, &[])?;
    let mesh = MeshLights::default();
    let differential = camera.differential();
    let mut work = MAX_TRAVERSAL;
    let mut beauty_stats = Stats::default();
    let mut receiver_stats = shadow_catcher::Stats::default();
    let mut stats = CompositeStats {
        caster_triangles: geometry.as_ref().map_or(0, |g| g.index.triangles()),
        area_samples: beauty_beams
            .iter()
            .filter(|b| matches!(b, Beam::Area(_)))
            .count(),
        planned_rays: planned,
        ..CompositeStats::default()
    };
    for y in 0..h {
        crate::guard::check();
        for x in 0..w {
            let i = (y * w + x) * 4;
            let original: [f32; 4] = plate.d[i..i + 4].try_into().unwrap();
            let base = [original[0] as f64, original[1] as f64, original[2] as f64];
            let mut sum: V3 = [0.; 3];
            let mut untouched = [true; 3];
            let off = |i| (i as f64 + 0.5) / opts.pixel_grid as f64;
            for v in 0..opts.pixel_grid {
                for u in 0..opts.pixel_grid {
                    let dir = camera.direction(x as f64 + off(u), y as f64 + off(v));
                    let ray = Ray {
                        origin: camera.origin,
                        direction: dir,
                        t_min: camera.near,
                        t_max: 4e9,
                    };
                    stats.primary_rays += 1;
                    let receiver = plane.hit_depth(camera.origin, dir, camera.near);
                    let foreground = match &geometry {
                        Some(g) if ray.t_min <= ray.t_max => g.closest(&ray, &mut work)?,
                        _ => None,
                    };
                    let lin = match (&geometry, &foreground, receiver) {
                        (Some(g), Some(hit), plane_hit)
                            if plane_hit.is_none_or(|(z, _)| hit.t < z) =>
                        {
                            // Same exact native material shade and geometry
                            // visibility as independent beauty, on this sample.
                            let p =
                                g.surface(hit, &ray, differential, opts.pixel_grid, &textures)?;
                            if p.textured {
                                return Err("unsupported_registered_composite: unexpected texture evaluation".into());
                            }
                            let rgb = shade(
                                &p,
                                g,
                                &beauty_beams,
                                &[],
                                &mesh,
                                opts.ambient_irradiance,
                                &mut beauty_stats,
                                &mut work,
                            )?;
                            stats.foreground_subsamples += 1;
                            untouched = [false; 3];
                            rgb
                        }
                        (_, hidden, Some((z, point))) => {
                            if !bounded_vec(point) {
                                return Err("invalid_receiver: projected point outside world coordinate bounds".into());
                            }
                            stats.receiver_subsamples += 1;
                            if let Some(hit) = hidden {
                                stats.receiver_holdout_subsamples += 1;
                                stats.receiver_depth_ties += u64::from(hit.t == z);
                            }
                            // Nearest planar receiver (receiver wins an exact
                            // depth tie). It remains an invisible diffuse
                            // target, not a fabricated photographed material.
                            let ratio = shadow_catcher::transfer_at(
                                point,
                                plane.n,
                                &receiver_beams,
                                opts.ambient_irradiance,
                                geometry.as_ref().map(|g| &g.index),
                                &mut receiver_stats,
                                &mut work,
                            )?;
                            if ratio
                                .iter()
                                .any(|r| !r.is_finite() || !(0. ..=1.).contains(r))
                            {
                                return Err("invalid_registered_composite: nonfinite/invalid receiver ratio".into());
                            }
                            stats.receiver_shadowed_subsamples +=
                                u64::from(ratio.iter().any(|r| *r != 1.));
                            for j in 0..3 {
                                untouched[j] &= ratio[j] == 1.;
                            }
                            std::array::from_fn(|j| base[j] * ratio[j])
                        }
                        _ => {
                            stats.outside_receiver_subsamples += 1;
                            base
                        }
                    };
                    for j in 0..3 {
                        sum[j] += lin[j];
                    }
                }
            }
            // Resolve the actual joint subpixel radiance once. When a channel
            // had no foreground replacement and every selected ratio was one,
            // keep the original FLOAT32 word (including signed zero).
            for j in 0..3 {
                if untouched[j] {
                    stats.unchanged_channel_words += 1;
                } else {
                    let value = sum[j] / samples as f64;
                    if !value.is_finite() || value.abs() > f32::MAX as f64 {
                        return Err("registered composite scene-linear radiance overflow".into());
                    }
                    plate.d[i + j] = value as f32;
                }
            }
            if plate.d[i..i + 4]
                .iter()
                .zip(original)
                .all(|(a, b)| a.to_bits() == b.to_bits())
            {
                stats.unchanged_pixels += 1;
            } else {
                stats.changed_pixels += 1;
            }
        }
    }
    stats.foreground_shadow_rays = beauty_stats.shadow_rays;
    stats.foreground_blocked_rays = beauty_stats.blocked_rays;
    stats.receiver_shadow_rays = receiver_stats.shadow_rays;
    stats.receiver_blocked_rays = receiver_stats.blocked_rays;
    stats.traversal_work = MAX_TRAVERSAL - work;
    Ok(CompositeOutput {
        picture: plate,
        stats,
    })
}
