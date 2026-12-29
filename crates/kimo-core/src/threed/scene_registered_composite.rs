//! Joint pinhole native CG / authored planar photographic receiver composition.
//! Visibility, lighting and alpha coverage must be evaluated on the same
//! subpixel sample before resolving. Independent averaged RGBA and shadow
//! transfer cannot generally reconstruct this result.
use super::super::{scene_environment::Prepared, texture_material::Surface};
use super::{
    admit_total_rays, bounded_vec, checked_pixels, cross, dot, shade, shadow_catcher, sub, unit,
    Beam, CameraRays, Geometry, MeshLights, Ray, Scene, Stats, TextureSet, MAX_TRAVERSAL, V3,
};
use crate::effects::Frame;
use serde::Serialize;
#[path = "scene_registered_sequence.rs"]
mod registered_sequence;
pub(crate) use registered_sequence::{RegisteredSequenceRunner, RegisteredShutter};
#[path = "scene_registered_cutout.rs"]
mod cutout;
pub(crate) use cutout::CutoutMaterial;
use cutout::{CutoutPlan, CutoutStats};
#[path = "scene_registered_absorber.rs"]
mod absorber;
pub(crate) use absorber::ThinAbsorber;
use absorber::{AbsorberPlan, AbsorberStats};
#[path = "scene_registered_lens.rs"]
mod lens;
pub(crate) use lens::{CalibratedGrid, CalibratedLens};
#[path = "scene_registered_glass.rs"]
mod photographic_glass;
#[path = "scene_registered_volume.rs"]
mod participating_volume;
pub(crate) use participating_volume::{ParticipatingVolume,VolumeSceneOptions,RegisteredVolumeRunner,MultiScatterVolume,MultiScatterPhotoOptions,RegisteredMultiScatterRunner,solve_multiscatter_volume,multiscatter_grid_descriptor};
#[path = "scene_registered_interactive_light.rs"]
mod interactive_light;
pub(crate) use interactive_light::{InteractiveMeshEmitter,InteractiveLightOptions,RegisteredInteractiveLightRunner};
#[path = "scene_registered_radiosity.rs"]
mod registered_radiosity;
pub(crate) use registered_radiosity::{RadiosityPhotoOptions,RegisteredRadiosityRunner};
#[path = "scene_registered_glossy.rs"]
mod registered_glossy;
pub(crate) use registered_glossy::{GlossyPhotoOptions,RegisteredGlossyRunner};
pub(crate) use photographic_glass::{PhotographicGlass,PhotographicGlassOptions,PhotographicGlassRunner,PhotoEscape};
#[path = "scene_registered_proxies.rs"]
mod proxy;
pub(crate) use proxy::PhotographicProxies;
use proxy::{ProxyPlan, ProxyRole, ProxyStats, ReflectionStats};
#[path = "scene_registered_rigs.rs"]
mod rigs;
use rigs::{RigPlan, RigStats};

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
    // Absent from the legacy untextured stats/serialization.
    #[serde(skip_serializing_if = "zero_u64")]
    pub textured_subsamples: u64,
    #[serde(skip_serializing_if = "zero_u64")]
    pub charged_texture_fetches: u64,
    #[serde(skip_serializing_if = "zero_u64")]
    pub validated_normal_chart_triangles: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cutout: Option<CutoutStats>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub thin_absorbers: Option<AbsorberStats>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reviewed_probe: Option<ProbeStats>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub articulated_rigs: Option<RigStats>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub photographic_proxies: Option<ProxyStats>,
}
#[derive(Clone, Debug, Default, Serialize)]
pub struct ProbeStats {
    pub foreground_shadow_rays: u64,
    pub foreground_blocked_rays: u64,
    pub receiver_shadow_rays: u64,
    pub receiver_blocked_rays: u64,
}
impl ProbeStats {
    fn add(&mut self, v: Self) {
        self.foreground_shadow_rays += v.foreground_shadow_rays;
        self.foreground_blocked_rays += v.foreground_blocked_rays;
        self.receiver_shadow_rays += v.receiver_shadow_rays;
        self.receiver_blocked_rays += v.receiver_blocked_rays;
    }
}
fn zero_u64(v: &u64) -> bool {
    *v == 0
}

/// Conservative native trilinear bound: up to four texels from each of
/// two mip levels per linear slot; nearest uses one. ORM may be sampled
/// twice if two distinct slots refer to the same prepared map.
fn texture_fetches(surface: &Surface) -> u64 {
    [
        &surface.base,
        &surface.metal_rough,
        &surface.occlusion,
        &surface.normal,
    ]
    .into_iter()
    .flatten()
    .map(|slot| if slot.linear { 8 } else { 1 })
    .sum()
}

const MAX_TEXTURE_FETCHES: u64 = 128_000_000;

/// A caller declaration alone cannot turn an arbitrary orthonormal
/// placeholder tangent into a UV tangent basis. This reviewed shot profile
/// checks every actually instantiated normal-mapped triangle, including
/// off-camera geometry and animated reflected/nonuniform transforms. Smooth
/// authored tangents may differ modestly from a triangle's differential, but
/// must face its projected increasing-U direction and agree on handedness.
fn validate_normal_charts(geometry: &Geometry) -> Result<u64, String> {
    let mut checked = 0u64;
    for (i, face) in geometry.triangles.iter().enumerate() {
        if i % 4096 == 0 {
            crate::guard::check();
        }
        if geometry.surfaces[face.surface].normal.is_none() {
            continue;
        }
        let [a, b, c] = geometry.index.triangle_points(i);
        let [u, v, w] = face.indices.map(|j| geometry.uvs[j as usize]);
        let e1 = sub(b, a);
        let e2 = sub(c, a);
        let uv1 = [v[0] - u[0], v[1] - u[1]];
        let uv2 = [w[0] - u[0], w[1] - u[1]];
        let scale = uv1
            .iter()
            .chain(uv2.iter())
            .fold(0f64, |m, v| m.max(v.abs()));
        if !scale.is_finite() || scale == 0. {
            return Err(
                "invalid_registered_normal_chart: nondegenerate authored UV triangle required"
                    .into(),
            );
        }
        let d1 = uv1.map(|v| v / scale);
        let d2 = uv2.map(|v| v / scale);
        let det = d1[0] * d2[1] - d1[1] * d2[0];
        if !det.is_finite() || det.abs() < 1e-8 {
            return Err(
                "invalid_registered_normal_chart: ill-conditioned authored UV triangle".into(),
            );
        }
        // Common positive factor 1/abs(det*scale) is immaterial for unit
        // tangent comparisons; use the determinant sign without tiny division.
        let du: V3 = std::array::from_fn(|j| (e1[j] * d2[1] - e2[j] * d1[1]) * det.signum());
        let dv: V3 = std::array::from_fn(|j| (e2[j] * d1[0] - e1[j] * d2[0]) * det.signum());
        for j in face.indices {
            let n = unit(geometry.normals[j as usize])?;
            let tangent = geometry.tangents[j as usize];
            let actual = unit([tangent[0], tangent[1], tangent[2]])?;
            let projected_u = unit(sub(du, n.map(|v| v * dot(n, du)))).map_err(|_| {
                "invalid_registered_normal_chart: collapsed projected increasing-U basis"
            })?;
            let projected_v = unit(sub(dv, n.map(|v| v * dot(n, dv)))).map_err(|_| {
                "invalid_registered_normal_chart: collapsed projected increasing-V basis"
            })?;
            if dot(actual, projected_u) < 0.95
                || tangent[3] * dot(cross(n, projected_u), projected_v) < 1e-4
            {
                return Err("invalid_registered_normal_chart: authored tangent disagrees with actual UV differential or handedness; rederive/split the tangent chart".into());
            }
        }
        checked += 1;
    }
    Ok(checked)
}

fn texture_plan(
    scene: &Scene,
    count: Option<usize>,
    primary: u64,
    cutouts: &[CutoutMaterial],
    absorbers: &[ThinAbsorber],
) -> Result<u64, String> {
    let Some(count) = count else {
        if !cutouts.is_empty() {
            return Err("invalid_cutout_mask: reviewed_textures required".into());
        }
        return Ok(0);
    };
    let mut used = std::collections::BTreeSet::new();
    // No unreviewed map indices, including otherwise unused material slots.
    for surface in &scene.materials {
        for slot in [
            &surface.base,
            &surface.metal_rough,
            &surface.occlusion,
            &surface.normal,
        ]
        .into_iter()
        .flatten()
        {
            if slot.image >= count {
                return Err("invalid_texture_binding: reviewed texture image index missing".into());
            }
        }
    }
    let mut per_hit = 0u64;
    for node in &scene.nodes {
        let surf = &scene.materials[node.material];
        per_hit = per_hit.max(texture_fetches(surf));
        for slot in [&surf.base, &surf.metal_rough, &surf.occlusion, &surf.normal]
            .into_iter()
            .flatten()
        {
            used.insert(slot.image);
        }
    }
    for binding in cutouts {
        used.insert(binding.slot.image);
    }
    for binding in absorbers {
        if let Some(slot) = &binding.slot {
            used.insert(slot.image);
        }
    }
    // Cutout-only maps are consumed by geometric intersections, not GGX.
    if (per_hit == 0 && cutouts.is_empty() && absorbers.iter().all(|b| b.slot.is_none()))
        || used.len() != count
    {
        return Err(
            "reviewed registered texture inputs must all bind actual scene node material slots"
                .into(),
        );
    }
    primary
        .checked_mul(per_hit)
        .filter(|&n| n <= MAX_TEXTURE_FETCHES)
        .ok_or_else(|| "limit_exceeded: registered shot texture fetch budget".into())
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
    validate_plate(&plate)?;
    let plan = prepare_plan(scene, plate.w, plate.h, opts, None, None, &ProxyPlan::default())?;
    admit_total_rays(plan.planned)?;
    let mut work = MAX_TRAVERSAL;
    let mut texture_work = 0;
    let mut cutout_work = 0;
    let stats = render_raw(
        scene,
        opts,
        &mut plate,
        plan,
        None,
        &mut work,
        None,
        &mut texture_work,
        &CutoutPlan::default(),
        &mut cutout_work,
        &AbsorberPlan::default(),
        &mut 0,
        &ProxyPlan::default(),
        None,
    )?;
    Ok(CompositeOutput {
        picture: plate,
        stats,
    })
}

fn validate_plate(plate: &Frame) -> Result<(), String> {
    checked_pixels(plate.w, plate.h)?;
    crate::color::frame::validate(plate)?;
    for (i, p) in plate.d.chunks_exact(4).enumerate() {
        if i % 65536 == 0 {
            crate::guard::check();
        }
        if p[3] != 1. {
            return Err("invalid_registered_composite: plate alpha must be exactly one everywhere; no inferred background behind real transparency".into());
        }
    }
    Ok(())
}

struct CompositePlan<'p> {
    plane: Option<shadow_catcher::Plane>,
    camera: CameraRays,
    beauty_beams: Vec<Beam>,
    receiver_beams: Vec<Beam>,
    beauty_probe: &'p [Beam],
    reflected_reference:Option<&'p Prepared>,
    receiver_probe: Vec<Beam>,
    has_probe: bool,
    samples: u64,
    planned: u64,
}

fn prepare_plan<'p>(
    scene: &Scene,
    w: usize,
    h: usize,
    opts: &shadow_catcher::Options,
    textures: Option<&TextureSet>,
    probe: Option<&'p Prepared>,
    proxies: &ProxyPlan,
) -> Result<CompositePlan<'p>, String> {
    let pixels = checked_pixels(w, h)?;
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
    if textures.is_none()
        && scene.materials.iter().any(|m| {
            [&m.base, &m.metal_rough, &m.occlusion, &m.normal]
                .iter()
                .any(|s| s.is_some())
        })
    {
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
    let plane = if proxies.include_plane(){Some(shadow_catcher::Plane::new(&opts.receiver)?)}else{None};
    let camera = CameraRays::new(&scene.camera, w, h)?;
    let beauty_beams = shadow_catcher::beams(&scene.lights, &opts.suns, &opts.area_lights, None)?;
    // Directional catcher energies include cosine with the receiver's actual
    // normal; point and area connections evaluate it at each sampled point.
    let receiver_beams = if let Some(plane) = &plane {
        shadow_catcher::beams(&scene.lights, &opts.suns, &opts.area_lights, Some(plane.n))?
    }else{Vec::new()};
    let beauty_probe = probe.map_or(&[][..], |p| p.beams.as_slice());
    if !beauty_probe.is_empty() {
        crate::resource_limits::reserve(beauty_probe.len() * std::mem::size_of::<Beam>())?;
    }
    let mut receiver_probe = Vec::with_capacity(beauty_probe.len());
    for beam in beauty_probe {
        let Beam::Directional { dir, irradiance } = beam else {
            return Err("internal: non-spherical beam in reviewed probe".into());
        };
        let Some(plane)=&plane else{continue;};
        let e = irradiance.map(|v| v * dot(plane.n, *dir).max(0.));
        if e != [0.; 3] {
            receiver_probe.push(Beam::Directional {
                dir: *dir,
                irradiance: e,
            });
        }
    }
    let samples = (opts.pixel_grid * opts.pixel_grid) as u64;
    // One native primary query and one analytic plane intersection, then
    // EITHER foreground or receiver lights: both share one preflight budget
    // and one actual BVH traversal counter. No second beauty/catcher render.
    let per_sample=proxies.planned_per_sample((beauty_beams.len() + beauty_probe.len())
                    .max(receiver_beams.len() + receiver_probe.len()) as u64)?;
    let planned = (pixels as u64)
        .checked_mul(samples)
        .and_then(|n| n.checked_mul(per_sample))
        .ok_or("limit_exceeded: registered composite planned rays")?;
    Ok(CompositePlan {
        plane,
        camera,
        beauty_beams,
        receiver_beams,
        beauty_probe,
        reflected_reference:if proxies.has_reflections(){probe}else{None},
        receiver_probe,
        has_probe: probe.is_some(),
        samples,
        planned,
    })
}

#[derive(Clone, Copy)]
struct ExposurePixel {
    rgb: V3,
    untouched: [bool; 3],
}
impl Default for ExposurePixel {
    fn default() -> Self {
        Self {
            rgb: [0.; 3],
            untouched: [true; 3],
        }
    }
}

/// Resolve one joint raw accumulated pixel. Static calls retain the exact
/// original W24 averaging and bit-preserving untouched-word policy.
fn resolve_pixel(
    pixel: &mut [f32],
    sum: V3,
    untouched: [bool; 3],
    samples: u64,
    stats: &mut CompositeStats,
) -> Result<(), String> {
    let original: [f32; 4] = (&*pixel).try_into().unwrap();
    for j in 0..3 {
        if untouched[j] {
            stats.unchanged_channel_words += 1;
        } else {
            let value = sum[j] / samples as f64;
            if !value.is_finite() || value.abs() > f32::MAX as f64 {
                return Err("registered composite scene-linear radiance overflow".into());
            }
            pixel[j] = value as f32;
        }
    }
    if pixel
        .iter()
        .zip(original)
        .all(|(a, b)| a.to_bits() == b.to_bits())
    {
        stats.unchanged_pixels += 1;
    } else {
        stats.changed_pixels += 1;
    }
    Ok(())
}

/// Raw spatial sample sums remain f64 until the final
/// static or temporal resolve. In accumulation mode the source plate stays
/// untouched across every tap; all taps share one shot traversal budget.
fn render_raw(
    scene: &Scene,
    opts: &shadow_catcher::Options,
    plate: &mut Frame,
    plan: CompositePlan<'_>,
    lens: Option<&CalibratedGrid>,
    work: &mut u64,
    textures: Option<&TextureSet>,
    texture_work: &mut u64,
    cutouts: &CutoutPlan,
    cutout_work: &mut u64,
    absorbers: &AbsorberPlan,
    absorber_work: &mut u64,
    proxies: &ProxyPlan,
    mut exposure: Option<&mut [ExposurePixel]>,
) -> Result<CompositeStats, String> {
    let (w, h) = (plate.w, plate.h);
    let CompositePlan {
        plane,
        camera,
        beauty_beams,
        receiver_beams,
        beauty_probe,
        reflected_reference,
        receiver_probe,
        has_probe,
        samples,
        planned,
    } = plan;
    let start_work = *work;
    let empty;
    let textures = match textures {
        Some(t) => t,
        None => {
            empty = TextureSet::prepare(&[], 0)?;
            &empty
        }
    };
    let geometry = Geometry::compile(scene, textures, &[])?;
    let normal_charts = if textures.is_empty() {
        0
    } else {
        geometry
            .as_ref()
            .map(validate_normal_charts)
            .transpose()?
            .unwrap_or(0)
    };
    let mut cutout_stats = CutoutStats::default();
    let start_cutout_work = *cutout_work;
    if !cutouts.is_empty() {
        let g = geometry
            .as_ref()
            .ok_or("internal: missing instantiated cutout geometry")?;
        cutout_stats.validated_chart_triangles = cutouts.validate_geometry(g, textures)?;
    }
    let sheets = match &geometry {
        Some(g) => absorbers.compile(g, textures)?,
        None => Vec::new(),
    };
    let mut absorber_stats = AbsorberStats {
        validated_sheets: sheets.len() as u64,
        ..AbsorberStats::default()
    };
    let start_absorber_work = *absorber_work;
    let mesh = MeshLights::default();
    let pinhole_differential = camera.differential();
    let mut beauty_stats = Stats::default();
    let mut receiver_stats = shadow_catcher::Stats::default();
    let mut proxy_stats = ProxyStats::default();
    let mut reflection_stats=ReflectionStats::default();
    let mut probe_rays = shadow_catcher::ProbeRays::default();
    let mut stats = CompositeStats {
        caster_triangles: geometry.as_ref().map_or(0, |g| g.index.triangles()),
        area_samples: beauty_beams
            .iter()
            .filter(|b| matches!(b, Beam::Area(_)))
            .count(),
        planned_rays: planned,
        validated_normal_chart_triangles: normal_charts,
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
                    let (dir, differential) = match lens.and_then(|g| g.at(x, y, u, v)) {
                        Some(s) => camera.calibrated(s.xy, s.differential),
                        None => (
                            camera.direction(x as f64 + off(u), y as f64 + off(v)),
                            pinhole_differential,
                        ),
                    };
                    let ray = Ray {
                        origin: camera.origin,
                        direction: dir,
                        t_min: camera.near,
                        t_max: 4e9,
                    };
                    stats.primary_rays += 1;
                    let receiver = plane.as_ref().and_then(|p|p.hit_depth(camera.origin,dir,camera.near));
                    let real = match &geometry {
                        Some(g) if proxies.enabled() && ray.t_min<=ray.t_max=>{
                            proxy_stats.real_primary_queries+=1;
                            proxy::closest_real(proxies,g,&ray,work)?
                        },
                        _=>None,
                    };
                    let foreground = match &geometry {
                        Some(g) if proxies.enabled() && ray.t_min<=ray.t_max=>{
                            proxy_stats.virtual_primary_queries+=1;
                            proxy::closest_virtual(proxies,g,&ray,work)?
                        },
                        Some(g)
                            if ray.t_min <= ray.t_max
                                && (!cutouts.is_empty() || !sheets.is_empty()) =>
                        {
                            g.index.closest_hit(
                                &ray,
                                work,
                                |id| {
                                    let t = &g.triangles[id];
                                    !absorbers.is_sheet(t.surface)
                                        && (g.surfaces[t.surface].double_sided
                                            || dot(t.geometric, ray.direction) < 0.)
                                },
                                |hit| {
                                    cutouts.accepts(
                                        g,
                                        textures,
                                        hit,
                                        cutout_work,
                                        &mut cutout_stats.primary,
                                    )
                                },
                            )?
                        }
                        Some(g) if ray.t_min <= ray.t_max => g.closest(&ray, work)?,
                        _ => None,
                    };
                    let terminal = foreground
                        .as_ref()
                        .map_or(ray.t_max, |h| h.t)
                        .min(receiver.map_or(ray.t_max, |(z, _)| z))
                        .min(real.as_ref().map_or(ray.t_max,|h|h.t));
                    let cam_t = absorber::transmission(
                        &sheets,
                        textures,
                        &ray,
                        terminal,
                        absorber_work,
                        work,
                        &mut absorber_stats.primary_crossings,
                    )?;
                    // Real proxies win exact depth ties with inserted CG
                    // and the analytic plane, independent of draw ordering.
                    let nearest_real=real.as_ref().filter(|h|foreground.as_ref().is_none_or(|f|h.t<=f.t) && receiver.is_none_or(|(z,_)|h.t<=z));
                    let lin = if let (Some(g),Some(hit))=(&geometry,nearest_real){
                        stats.receiver_subsamples+=1;
                        if let Some(f)=&foreground {
                            proxy_stats.mesh_occluded_cgi_subsamples+=1;
                            proxy_stats.mesh_cgi_depth_ties+=u64::from(f.t==hit.t);
                        }
                        match proxies.role(g.triangles[hit.triangle].surface).ok_or("internal: missing photographic proxy role")? {
                            ProxyRole::Holdout=>{
                                proxy_stats.mesh_holdout_subsamples+=1;
                                base
                            },
                            ProxyRole::ReflectionReceiver=>{
                                let p=g.surface(hit,&ray,differential,opts.pixel_grid,textures)?;
                                let (rgb,identity)=proxy::reflection_delta(proxies,g,&p,base,&beauty_beams,beauty_probe,reflected_reference,
                                    opts.ambient_irradiance,textures,&mut beauty_stats,work,&mut reflection_stats)?;
                                for j in 0..3{untouched[j]&=identity[j];}
                                rgb
                            },
                            ProxyRole::Receiver=>{
                                proxy_stats.mesh_receiver_subsamples+=1;
                                // Untextured role is explicit; the native
                                // barycentric position and outward ULP
                                // origin are identical to CGI shading.
                                let p=g.surface(hit,&ray,differential,opts.pixel_grid,textures)?;
                                let ratio=proxy::differential_transfer(proxies,Some(g),p.p,p.origin,p.g,Some(hit.triangle),&beauty_beams,beauty_probe,opts.ambient_irradiance,work,&mut proxy_stats)?;
                                stats.receiver_shadowed_subsamples+=u64::from(ratio.iter().any(|r|*r!=1.));
                                for j in 0..3{untouched[j]&=ratio[j]==1.;}
                                std::array::from_fn(|j|base[j]*ratio[j])
                            }
                        }
                    } else { match (&geometry, &foreground, receiver) {
                        (Some(g), Some(hit), plane_hit)
                            if plane_hit.is_none_or(|(z, _)| hit.t < z) =>
                        {
                            // Same exact native material shade and geometry
                            // visibility as independent beauty, on this sample.
                            // Charge the conservative fetch bound before
                            // sampling; unchanged untextured calls spend zero.
                            let fetches = if textures.is_empty() {
                                0
                            } else {
                                texture_fetches(&g.surfaces[g.triangles[hit.triangle].surface])
                            };
                            *texture_work = texture_work.checked_sub(fetches).ok_or(
                                "limit_exceeded: registered shot actual texture fetch work",
                            )?;
                            let p =
                                g.surface(hit, &ray, differential, opts.pixel_grid, textures)?;
                            if p.textured {
                                stats.textured_subsamples += 1;
                                stats.charged_texture_fetches += fetches;
                            }
                            let rgb = if !sheets.is_empty() {
                                super::shade_with_transmission(
                                    &p,
                                    g,
                                    &beauty_beams,
                                    beauty_probe,
                                    &mesh,
                                    opts.ambient_irradiance,
                                    &mut beauty_stats,
                                    work,
                                    |r, w, skip| {
                                        segment(
                                            g,
                                            textures,
                                            absorbers,
                                            &sheets,
                                            cutouts,
                                            r,
                                            Some(skip),
                                            w,
                                            cutout_work,
                                            &mut cutout_stats.foreground_shadow,
                                            absorber_work,
                                            &mut absorber_stats.foreground_shadow_crossings,
                                        )
                                    },
                                )?
                            } else if cutouts.is_empty() {
                                shade(
                                    &p,
                                    g,
                                    &beauty_beams,
                                    beauty_probe,
                                    &mesh,
                                    opts.ambient_irradiance,
                                    &mut beauty_stats,
                                    work,
                                )?
                            } else {
                                super::shade_with_visibility(
                                    &p,
                                    g,
                                    &beauty_beams,
                                    beauty_probe,
                                    &mesh,
                                    opts.ambient_irradiance,
                                    &mut beauty_stats,
                                    work,
                                    |ray, work, skip| {
                                        g.index.blocked_hit_except(ray, work, Some(skip), |hit| {
                                            cutouts.accepts(
                                                g,
                                                textures,
                                                hit,
                                                cutout_work,
                                                &mut cutout_stats.foreground_shadow,
                                            )
                                        })
                                    },
                                )?
                            };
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
                            let plane=plane.as_ref().ok_or("internal: analytic plane hit without plane")?;
                            let ratio = if proxies.enabled(){
                                proxy_stats.plane_differential_subsamples+=1;
                                proxy::differential_transfer(proxies,geometry.as_ref(),point,point,plane.n,None,&beauty_beams,beauty_probe,opts.ambient_irradiance,work,&mut proxy_stats)?
                            } else if has_probe {
                                shadow_catcher::transfer_at_transmission_probe(
                                    point,
                                    plane.n,
                                    &receiver_beams,
                                    &receiver_probe,
                                    opts.ambient_irradiance,
                                    geometry.is_some(),
                                    &mut receiver_stats,
                                    &mut probe_rays,
                                    work,
                                    |ray, w| {
                                        let g = geometry
                                            .as_ref()
                                            .ok_or("internal: missing receiver geometry")?;
                                        if !sheets.is_empty() {
                                            segment(
                                                g,
                                                textures,
                                                absorbers,
                                                &sheets,
                                                cutouts,
                                                ray,
                                                None,
                                                w,
                                                cutout_work,
                                                &mut cutout_stats.receiver_shadow,
                                                absorber_work,
                                                &mut absorber_stats.receiver_shadow_crossings,
                                            )
                                        } else if !cutouts.is_empty() {
                                            let blocked = g.index.blocked_hit_except(
                                                ray,
                                                w,
                                                None,
                                                |hit| {
                                                    cutouts.accepts(
                                                        g,
                                                        textures,
                                                        hit,
                                                        cutout_work,
                                                        &mut cutout_stats.receiver_shadow,
                                                    )
                                                },
                                            )?;
                                            Ok((!blocked).then_some([1.; 3]))
                                        } else {
                                            Ok((!g.index.blocked(ray, w)?).then_some([1.; 3]))
                                        }
                                    },
                                )?
                            } else if !sheets.is_empty() {
                                let g = geometry
                                    .as_ref()
                                    .ok_or("internal: missing absorber scene")?;
                                shadow_catcher::transfer_at_transmission(
                                    point,
                                    plane.n,
                                    &receiver_beams,
                                    opts.ambient_irradiance,
                                    true,
                                    &mut receiver_stats,
                                    work,
                                    |r, w| {
                                        segment(
                                            g,
                                            textures,
                                            absorbers,
                                            &sheets,
                                            cutouts,
                                            r,
                                            None,
                                            w,
                                            cutout_work,
                                            &mut cutout_stats.receiver_shadow,
                                            absorber_work,
                                            &mut absorber_stats.receiver_shadow_crossings,
                                        )
                                    },
                                )?
                            } else if cutouts.is_empty() {
                                shadow_catcher::transfer_at(
                                    point,
                                    plane.n,
                                    &receiver_beams,
                                    opts.ambient_irradiance,
                                    geometry.as_ref().map(|g| &g.index),
                                    &mut receiver_stats,
                                    work,
                                )?
                            } else {
                                let g = geometry
                                    .as_ref()
                                    .ok_or("internal: cutout receiver missing geometry")?;
                                shadow_catcher::transfer_at_visibility(
                                    point,
                                    plane.n,
                                    &receiver_beams,
                                    opts.ambient_irradiance,
                                    true,
                                    &mut receiver_stats,
                                    work,
                                    |ray, work| {
                                        g.index.blocked_hit_except(ray, work, None, |hit| {
                                            cutouts.accepts(
                                                g,
                                                textures,
                                                hit,
                                                cutout_work,
                                                &mut cutout_stats.receiver_shadow,
                                            )
                                        })
                                    },
                                )?
                            };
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
                    }};
                    for j in 0..3 {
                        if cam_t[j] != 1. {
                            untouched[j] = false;
                            sum[j] += lin[j] * cam_t[j];
                        } else {
                            sum[j] += lin[j];
                        }
                    }
                }
            }
            if let Some(accum) = exposure.as_deref_mut() {
                let a = &mut accum[y * w + x];
                for j in 0..3 {
                    a.rgb[j] += sum[j];
                    a.untouched[j] &= untouched[j];
                }
            } else {
                resolve_pixel(&mut plate.d[i..i + 4], sum, untouched, samples, &mut stats)?;
            }
        }
    }
    if !sheets.is_empty() {
        absorber_stats.charged_intersections_and_texels = start_absorber_work - *absorber_work;
        stats.thin_absorbers = Some(absorber_stats);
    }
    if proxies.enabled(){
        // Explicitly reconcile actual native query counts with the
        // admitted per-tap ray envelope. Optional analytic plane tests
        // also consume one admitted operation per camera sample.
        let actual=proxy_stats.real_primary_queries.checked_add(proxy_stats.virtual_primary_queries)
            .and_then(|n|n.checked_add(if proxies.include_plane(){stats.primary_rays}else{0}))
            .and_then(|n|n.checked_add(proxy_stats.real_reference_light_rays))
            .and_then(|n|n.checked_add(proxy_stats.insert_light_rays))
            .and_then(|n|n.checked_add(reflection_stats.real_reflected_queries))
            .and_then(|n|n.checked_add(reflection_stats.virtual_reflected_queries))
            .and_then(|n|n.checked_add(beauty_stats.shadow_rays))
            .ok_or("limit_exceeded: actual photographic proxy sample rays")?;
        if actual>planned{return Err("internal: actual photographic proxy rays exceed admitted plan".into());}
        receiver_stats.shadow_rays+=proxy_stats.real_reference_light_rays+proxy_stats.insert_light_rays;
        receiver_stats.blocked_rays+=proxy_stats.real_reference_blocked_rays+proxy_stats.insert_blocked_rays;
        probe_rays.rays+=proxy_stats.real_probe_rays+proxy_stats.insert_probe_rays;
        probe_rays.blocked+=proxy_stats.real_probe_blocked_rays+proxy_stats.insert_probe_blocked_rays;
        if proxies.has_reflections(){
            proxy_stats.reflection=Some(reflection_stats.clone());
        }
        stats.photographic_proxies=Some(proxy_stats);
    }
    if has_probe {
        stats.reviewed_probe = Some(ProbeStats {
            foreground_shadow_rays: beauty_stats.environment_shadow_rays-reflection_stats.secondary_probe_rays,
            foreground_blocked_rays: beauty_stats.environment_blocked_rays-reflection_stats.secondary_probe_blocked_rays,
            receiver_shadow_rays: probe_rays.rays,
            receiver_blocked_rays: probe_rays.blocked,
        });
    }
    stats.foreground_shadow_rays = beauty_stats.shadow_rays-reflection_stats.secondary_shadow_rays;
    stats.foreground_blocked_rays = beauty_stats.blocked_rays-reflection_stats.secondary_blocked_rays;
    stats.receiver_shadow_rays = receiver_stats.shadow_rays;
    stats.receiver_blocked_rays = receiver_stats.blocked_rays;
    stats.traversal_work = start_work - *work;
    if !cutouts.is_empty() {
        cutout_stats.charged_mask_texel_fetches = start_cutout_work - *cutout_work;
        stats.cutout = Some(cutout_stats);
    }
    Ok(stats)
}

// Find the nearest accepted ordinary surface (including true cutouts), not the
// first arbitrary BVH candidate. Nothing behind it, or the emitter, transmits.
#[allow(clippy::too_many_arguments)]
fn segment(
    g: &Geometry,
    textures: &TextureSet,
    plan: &AbsorberPlan,
    sheets: &[absorber::Sheet<'_>],
    cutouts: &CutoutPlan,
    ray: &Ray,
    skip: Option<usize>,
    work: &mut u64,
    mask_work: &mut u64,
    mask_stats: &mut cutout::CutoutCandidates,
    sheet_work: &mut u64,
    crossings: &mut u64,
) -> Result<Option<V3>, String> {
    let opaque = g.index.closest_hit(
        ray,
        work,
        |i| Some(i) != skip && !plan.is_sheet(g.triangles[i].surface),
        |h| cutouts.accepts(g, textures, h, mask_work, mask_stats),
    )?;
    let t = absorber::transmission(
        sheets,
        textures,
        ray,
        opaque.as_ref().map_or(ray.t_max, |h| h.t),
        sheet_work,
        work,
        crossings,
    )?;
    Ok(opaque.is_none().then_some(t))
}
