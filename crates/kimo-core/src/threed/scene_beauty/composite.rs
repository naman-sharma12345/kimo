//! Joint native pinhole/shadow/foreground integration. Averaging beauty and
//! shadow transfer separately before applying over is not generally valid:
//! E[(1-coverage)*T] != (1-E[coverage])*E[T]. Instead select the nearest
//! visible layer and evaluate its own radiance at each shared subpixel.
use super::*;
use crate::effects::Frame;
use shadow_catcher::{Options as CompositeOptions, Plane};

#[derive(Clone, Debug, Serialize)]
pub struct CompositeStats {
    pub beauty: Stats,
    pub receiver: shadow_catcher::Stats,
    pub plate_subsamples: u64,
    pub receiver_hidden_cg_subsamples: u64,
    pub traversal_work: u64,
}
pub struct CompositeOutput {
    pub frame: Frame,
    pub stats: CompositeStats,
}
/// Opaque registered scene-linear plate, sampled piecewise-constant within each
/// source pixel. Receiver is one-sided, finite and camera-opaque (the plate wins
/// an exact depth tie); it only receives shadows, never shades or casts onto CG.
/// Opaque textured CG uses the existing GGX beauty path and the SAME caster BVH.
/// No thin-lens/aperture, inferred tracking, translucent geometry, GI or view
/// transform. Storage is opaque, so straight and associated are identical.
/// Mutate the owned plate allocation in place (no additional full-size frame).
pub fn render(
    scene: &Scene,
    plate: Frame,
    opts: &CompositeOptions,
) -> Result<CompositeOutput, String> {
    render_textured(scene, plate, opts, &TextureSet::prepare(&[], 0)?)
}
pub fn render_textured(
    scene: &Scene,
    mut plate: Frame,
    opts: &CompositeOptions,
    textures: &TextureSet,
) -> Result<CompositeOutput, String> {
    super::super::scene::validate(scene)?;
    crate::color::frame::validate(&plate)?;
    let (w, h) = (plate.w, plate.h);
    let limit = crate::resource_limits::current();
    let pixels = w.checked_mul(h).ok_or("limit_exceeded: joint composite pixel count")?;
    if w == 0 || h == 0 || w > 4096 || h > 4096 || pixels as u64 > limit.max_pixels {
        return Err("limit_exceeded: joint scene composite target 1..4096 per axis and session max_pixels".into());
    }
    if plate.d.chunks_exact(4).any(|p| p[3] != 1.) {
        return Err("invalid_composite_plate: opaque scene-linear plate required (alpha 1 everywhere)".into());
    }
    if !matches!(opts.pixel_grid, 1 | 2 | 4)
        || opts.ambient_irradiance.iter().any(|v| !v.is_finite() || !(0. ..=1e9).contains(v))
    {
        return Err("invalid_scene_composite: pixel_grid 1,2,4 and bounded nonnegative ambient irradiance required".into());
    }
    let plane = Plane::new(&opts.receiver)?;
    let camera = CameraRays::new(&scene.camera, w, h)?;
    let beauty_beams = shadow_catcher::beams(&scene.lights, &opts.suns, &opts.area_lights, None)?;
    let receiver_beams = shadow_catcher::beams(&scene.lights, &opts.suns, &opts.area_lights, Some(plane.n))?;
    let samples = (opts.pixel_grid * opts.pixel_grid) as u64;
    // Each camera sample shades CG OR the plate, never both. One shared
    // traversal limit covers closest-hit and every shadow query in both paths.
    let planned = (pixels as u64).checked_mul(samples)
        .and_then(|n| n.checked_mul(1 + beauty_beams.len().max(receiver_beams.len()) as u64))
        .ok_or("limit_exceeded: joint scene composite planned rays")?;
    if planned > MAX_RAYS.min(limit.max_samples) {
        return Err("limit_exceeded: joint scene composite planned camera/light rays exceed 48000000 or session max_samples".into());
    }
    let geometry = Geometry::compile(scene, textures)?;
    let caster_triangles = geometry.as_ref().map_or(0, |g| g.index.triangles());
    let mut stats = CompositeStats {
        beauty: Stats {
            aperture_samples: 1,
            area_samples: beauty_beams.iter().filter(|b| matches!(b, Beam::Area(_))).count(),
            triangles: caster_triangles,
            ..Stats::default()
        },
        receiver: shadow_catcher::Stats {
            receiver_pixels: 0, changed_pixels: 0, receiver_subsamples: 0,
            shadow_rays: 0, blocked_rays: 0,
            area_samples: receiver_beams.iter().filter(|b| matches!(b, Beam::Area(_))).count(),
            traversal_work: 0, caster_triangles,
        },
        plate_subsamples: 0, receiver_hidden_cg_subsamples: 0, traversal_work: 0,
    };
    let mut work = MAX_TRAVERSAL;
    let differential = camera.differential();
    for y in 0..h {
        crate::guard::check();
        for x in 0..w {
            let i = (y * w + x) * 4;
            let src = [plate.d[i] as f64, plate.d[i + 1] as f64, plate.d[i + 2] as f64];
            let mut rgb = [0.; 3];
            let mut plate_weight = [0.; 3];
            let mut cg_count = 0u64;
            let mut recv_count = 0u64;
            let mut receiver_changed = false;
            for v in 0..opts.pixel_grid {
                for u in 0..opts.pixel_grid {
                    let off = |i: usize| (i as f64 + 0.5) / opts.pixel_grid as f64;
                    let direction = camera.direction(x as f64 + off(u), y as f64 + off(v));
                    let ray = Ray { origin: camera.origin, direction, t_min: camera.near, t_max: 4e9 };
                    let receiver = plane.hit_with_depth(ray.origin, ray.direction, ray.t_min);
                    let start_work = work;
                    stats.beauty.primary_rays += 1;
                    let hit = match &geometry {
                        Some(g) if camera.near <= ray.t_max => g.closest(&ray, &mut work)?,
                        _ => None,
                    };
                    if let (Some(g), Some(hit)) = (&geometry, &hit) {
                        if receiver.is_none_or(|(z, _)| hit.t < z) {
                            let p = g.surface(hit, &ray, differential, opts.pixel_grid, textures)?;
                            if p.textured { stats.beauty.textured_subsamples += 1; }
                            let value = shade(&p, g, &beauty_beams, opts.ambient_irradiance, &mut stats.beauty, &mut work)?;
                            for j in 0..3 { rgb[j] += value[j]; }
                            cg_count += 1;
                            stats.beauty.traversal_work += start_work - work;
                            continue;
                        }
                        stats.receiver_hidden_cg_subsamples += 1;
                    }
                    stats.beauty.traversal_work += start_work - work;
                    let transfer = if let Some((_z, p)) = receiver {
                        if !bounded_vec(p) {
                            return Err("invalid_receiver: projected point outside supported world bounds".into());
                        }
                        recv_count += 1;
                        let start = work;
                        let value = shadow_catcher::transfer_at(p, plane.n, &receiver_beams, opts.ambient_irradiance,
                            geometry.as_ref().map(|g| &g.index), &mut stats.receiver, &mut work)?;
                        stats.receiver.traversal_work += start - work;
                        receiver_changed |= value.iter().any(|v| *v < 1.);
                        value
                    } else { [1.; 3] };
                    for j in 0..3 { plate_weight[j] += transfer[j]; }
                    stats.plate_subsamples += 1;
                }
            }
            stats.beauty.covered_subsamples += cg_count;
            stats.beauty.covered_pixels += usize::from(cg_count > 0);
            stats.receiver.receiver_subsamples += recv_count;
            stats.receiver.receiver_pixels += usize::from(recv_count > 0);
            stats.receiver.changed_pixels += usize::from(receiver_changed);
            // Keep all-lit untouched plate samples bit-identical, including -0.
            // Dividing weighted sums before adding also avoids unnecessary
            // overflow when the original plate legitimately approaches f32 MAX.
            if cg_count == 0 && !receiver_changed { continue; }
            for j in 0..3 {
                let out = rgb[j] / samples as f64 + src[j] * (plate_weight[j] / samples as f64);
                if !out.is_finite() || out.abs() > f32::MAX as f64 {
                    return Err("native joint scene-linear radiance overflow".into());
                }
                plate.d[i + j] = out as f32;
            }
        }
    }
    stats.traversal_work = MAX_TRAVERSAL - work;
    Ok(CompositeOutput { frame: plate, stats })
}
