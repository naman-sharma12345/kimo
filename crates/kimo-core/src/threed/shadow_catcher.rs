//! Planar camera-matched shadow transfer: explicit Lambertian irradiance ratios,
//! exact opaque ray occlusion, and optional physically angular sun penumbrae.
//! Independent of display tonemapping; unchanged pixels multiply by exactly one.
use super::{
    lighting_stage::{self, Light},
    mesh::Mesh,
    scene::{self, Scene},
    spatial::{Occluders, Ray},
    vertex_stream::unit,
};
use crate::{camera_projection::Camera, effects::Frame};
use serde::{Deserialize, Serialize};

const MAX_TRIANGLES: usize = 250_000;
const MAX_VERTICES: usize = 500_000;
pub(super) const MAX_TRAVERSAL: u64 = 200_000_000;
pub(super) const MAX_RAYS: u64 = 48_000_000;
pub(super) const MAX_WORLD: f64 = 1e9;
pub(super) type V3 = [f64; 3];

pub(super) fn dot(a: V3, b: V3) -> f64 {
    a.iter().zip(b).map(|(a, b)| a * b).sum()
}
pub(super) fn cross(a: V3, b: V3) -> V3 {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}
pub(super) fn sub(a: V3, b: V3) -> V3 {
    std::array::from_fn(|j| a[j] - b[j])
}
fn at(a: V3, b: V3, t: f64) -> V3 {
    std::array::from_fn(|j| a[j] + b[j] * t)
}
pub(super) fn bounded_vec(a: V3) -> bool {
    a.iter().all(|v| v.is_finite() && v.abs() <= MAX_WORLD)
}

/// Finite one-sided rectangle. `u_axis` must be perpendicular to `normal`;
/// the v axis is normal cross u. Extents are positive *half* sizes.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Receiver {
    pub center: V3,
    pub normal: V3,
    pub u_axis: V3,
    pub half_size: [f64; 2],
}
/// Angular radius (not diameter) of a uniform-radiance directional emitter.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Sun {
    pub light: usize,
    pub angular_radius_deg: f64,
    pub samples: usize,
}
fn default_grid() -> usize {
    2
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Options {
    pub receiver: Receiver,
    /// Unoccluded diffuse irradiance in the same RGB basis as the scene lights/plate.
    pub ambient_irradiance: V3,
    #[serde(default)]
    pub suns: Vec<Sun>,
    /// Fixed centered grid: 1, 2, or 4 samples per pixel axis.
    #[serde(default = "default_grid")]
    pub pixel_grid: usize,
}
#[derive(Clone, Debug, Serialize)]
pub struct Stats {
    pub receiver_pixels: usize,
    pub changed_pixels: usize,
    pub receiver_subsamples: u64,
    pub shadow_rays: u64,
    pub blocked_rays: u64,
    pub traversal_work: u64,
    pub caster_triangles: usize,
}
pub struct Output {
    pub transfer: Frame,
    pub stats: Stats,
}

struct Plane {
    center: V3,
    n: V3,
    u: V3,
    v: V3,
    half: [f64; 2],
}
impl Plane {
    fn new(r: &Receiver) -> Result<Self, String> {
        if !bounded_vec(r.center)
            || !bounded_vec(r.normal)
            || !bounded_vec(r.u_axis)
            || r.half_size
                .iter()
                .any(|v| !v.is_finite() || *v <= 0. || *v > MAX_WORLD)
        {
            return Err(
                "invalid_receiver: finite bounded center/axes and positive half sizes required"
                    .into(),
            );
        }
        let n = unit(r.normal)?;
        let u = unit(r.u_axis)?;
        if dot(n, u).abs() > 1e-10 {
            return Err("invalid_receiver: normal and u_axis must be perpendicular".into());
        }
        let u = unit(sub(u, n.map(|v| v * dot(n, u))))?;
        let v = unit(cross(n, u))?;
        // Enforce the ray coordinate bound at every possible receiver position.
        if (0..3).any(|j| {
            r.center[j].abs() + u[j].abs() * r.half_size[0] + v[j].abs() * r.half_size[1]
                > MAX_WORLD
        }) {
            return Err(
                "invalid_receiver: rectangle exceeds supported world coordinate bounds".into(),
            );
        }
        Ok(Self {
            center: r.center,
            n,
            u,
            v,
            half: r.half_size,
        })
    }
    /// Ray parameter = camera-axis positive depth, not Euclidean distance.
    fn hit(&self, eye: V3, direction: V3, near: f64) -> Option<V3> {
        let den = dot(self.n, direction);
        if den >= 0. {
            return None;
        } // one-facing side only
        let z = dot(self.n, sub(self.center, eye)) / den;
        if !z.is_finite() || z < near {
            return None;
        }
        let p = at(eye, direction, z);
        let q = sub(p, self.center);
        if q.iter().any(|v| !v.is_finite())
            || dot(q, self.u).abs() > self.half[0]
            || dot(q, self.v).abs() > self.half[1]
        {
            return None;
        }
        Some(p)
    }
}
/// Exact inverse of the camera-v2 rotation order: R_y(pan) R_x(tilt) R_z(roll).
/// No legacy camera reinterpretation. Camera-local ray has z=1 so t is camera Z.
fn world_vector(camera: &Camera, mut p: V3) -> V3 {
    let (s, c) = camera.roll.to_radians().sin_cos();
    p = [c * p[0] - s * p[1], s * p[0] + c * p[1], p[2]];
    let (s, c) = camera.tilt.to_radians().sin_cos();
    p = [p[0], c * p[1] - s * p[2], s * p[1] + c * p[2]];
    let (s, c) = camera.pan.to_radians().sin_cos();
    [c * p[0] + s * p[2], p[1], -s * p[0] + c * p[2]]
}
pub(super) struct CameraRays {
    pub(super) origin: V3,
    right: V3,
    down: V3,
    forward: V3,
    focal: f64,
    pub(super) near: f64,
    half: [f64; 2],
}
impl CameraRays {
    pub(super) fn new(c: &Camera, w: usize, h: usize) -> Result<Self, String> {
        c.validate()?;
        let focal = h as f64 * (c.focal_length / c.sensor_height);
        if !bounded_vec(c.eye)
            || !focal.is_finite()
            || focal <= 0.
            || !((w.max(h) as f64) / focal).is_finite()
            || (w.max(h) as f64) / focal > 1e9
        {
            return Err("invalid_camera: bounded pinhole projection required".into());
        }
        Ok(Self {
            origin: c.eye,
            right: world_vector(c, [1., 0., 0.]),
            down: world_vector(c, [0., 1., 0.]),
            forward: world_vector(c, [0., 0., 1.]),
            focal,
            near: c.near,
            half: [w as f64 / 2., h as f64 / 2.],
        })
    }
    /// World ray-direction derivative per full output pixel, shared with
    /// the primary-ray UV footprint.
    pub(super) fn differential(&self) -> [V3; 2] {
        [
            self.right.map(|v| v / self.focal),
            self.down.map(|v| v / self.focal),
        ]
    }
    /// Camera-local aperture plane offset, before the pinhole ray direction.
    /// This shares the exact camera-v2 rotation and never changes the existing
    /// pinhole catcher or projection convention.
    pub(super) fn aperture_offset(&self, x: f64, y: f64) -> V3 {
        std::array::from_fn(|j| x * self.right[j] + y * self.down[j])
    }
    /// Exact per-world-axis maximum extent of a circular aperture disk.
    pub(super) fn aperture_extent(&self, radius: f64) -> V3 {
        std::array::from_fn(|j| radius * self.right[j].hypot(self.down[j]))
    }
    pub(super) fn direction(&self, x: f64, y: f64) -> V3 {
        let (u, v) = (
            (x - self.half[0]) / self.focal,
            (y - self.half[1]) / self.focal,
        );
        std::array::from_fn(|j| self.forward[j] + u * self.right[j] + v * self.down[j])
    }
}

// Equal-solid-angle annular quadrature. Opposed angular sectors cancel lateral first
// moments; z midpoints integrate the axial first moment exactly. The weight makes
// irradiance on a plane perpendicular to the central direction equal the authored
// directional irradiance, independent of angular radius. For oblique surfaces apply
// max(0,n·l) per ray, NOT the central cosine or normalized PCF visibility.
fn sun_directions(axis: V3, radius_deg: f64, samples: usize) -> Result<Vec<(V3, f64)>, String> {
    if !radius_deg.is_finite()
        || !(0. ..=45.).contains(&radius_deg)
        || (radius_deg == 0. && samples != 1)
        || (radius_deg > 0. && (radius_deg < 1e-6 || !matches!(samples, 8 | 32 | 128)))
    {
        return Err("invalid_sun: angular radius 0 or 1e-6..45 degrees; 0 uses 1 sample, positive radius uses 8, 32 or 128".into());
    }
    if radius_deg == 0. {
        return Ok(vec![(axis, 1.)]);
    }
    let rings = match samples {
        8 => 1,
        32 => 2,
        _ => 4,
    };
    let sectors = samples / rings;
    // Stable 1-cos(theta) even for very small nonzero angles.
    let delta = 2. * (radius_deg.to_radians() / 2.).sin().powi(2);
    let weight = 2. / (2. - delta) / samples as f64;
    let seed = if axis[0].abs() < 0.8 {
        [1., 0., 0.]
    } else {
        [0., 1., 0.]
    };
    let u = unit(cross(axis, seed))?;
    let v = cross(axis, u);
    let mut out = Vec::with_capacity(samples);
    for ring in 0..rings {
        let d = delta * (ring as f64 + 0.5) / rings as f64;
        let z = 1. - d;
        let r = (d * (2. - d)).sqrt();
        for k in 0..sectors {
            let phi = std::f64::consts::TAU * (k as f64 + 0.5) / sectors as f64
                + ring as f64 * 2.399963229728653;
            let (sn, cs) = phi.sin_cos();
            let dir = unit(std::array::from_fn(|j| {
                axis[j] * z + r * (u[j] * cs + v[j] * sn)
            }))?;
            out.push((dir, weight));
        }
    }
    Ok(out)
}

#[derive(Clone, Copy)]
pub(super) enum Beam {
    Directional {
        dir: V3,
        irradiance: V3,
    },
    Point {
        position: V3,
        intensity: V3,
        min_distance: f64,
    },
}
pub(super) fn beams(
    lights: &[Light],
    suns: &[Sun],
    normal: Option<V3>,
) -> Result<Vec<Beam>, String> {
    lighting_stage::validate(lights)?;
    let mut sun_at = vec![None; lights.len()];
    for sun in suns {
        if sun.light >= lights.len()
            || !matches!(lights[sun.light], Light::Directional { .. })
            || sun_at[sun.light].replace(sun).is_some()
        {
            return Err("invalid_sun: one sun option per valid directional light".into());
        }
    }
    let mut out = Vec::new();
    for (i, l) in lights.iter().enumerate() {
        match l {
            Light::Directional {
                travel_direction,
                radiance,
            } => {
                let axis = unit(travel_direction.map(|v| -v))?;
                let samples = if let Some(sun) = sun_at[i] {
                    sun_directions(axis, sun.angular_radius_deg, sun.samples)?
                } else {
                    vec![(axis, 1.)]
                };
                for (dir, weight) in samples {
                    let c = normal.map_or(1., |n| dot(n, dir).max(0.)) * weight;
                    let irradiance = radiance.map(|v| v * c);
                    if irradiance.iter().any(|v| *v > 0.) {
                        out.push(Beam::Directional { dir, irradiance });
                    }
                }
            }
            Light::Point {
                position,
                intensity,
                min_distance,
            } => {
                if intensity.iter().any(|v| *v > 0.) {
                    out.push(Beam::Point {
                        position: *position,
                        intensity: *intensity,
                        min_distance: *min_distance,
                    });
                }
            }
        }
    }
    Ok(out)
}

pub(super) fn opaque_geometry(
    scene: &Scene,
    allow_textures: bool,
) -> Result<scene::Compiled, String> {
    // The catcher is a geometry-only opaque profile: don't silently drop material
    // slots. The beauty path may admit textures only after independent exact
    // opaque source and color/data binding validation.
    for node in &scene.nodes {
        let m = &scene.materials[node.material];
        if !allow_textures
            && [&m.base, &m.metal_rough, &m.occlusion, &m.normal]
                .iter()
                .any(|s| s.is_some())
        {
            return Err("unsupported_material: shadow catcher supports explicitly opaque untextured caster geometry".into());
        }
    }
    // Known native counts are preflighted BEFORE source generation or shared
    // geometry instantiation. Implicit contour meshing uses the native compiler
    // bounds and the same post-resolution aggregate cap. glTF embedded material
    // opacity is not determined by this geometry-only pass: convert it to an
    // explicitly opaque native descriptor upstream instead.
    let mut known_vertices = 0usize;
    let mut known_triangles = 0usize;
    for node in &scene.nodes {
        use scene::Source;
        let counts=match &scene.sources[node.source]{
            Source::Primitive{primitive}=>Some(primitive.counts()?),
            Source::Stream{stream}=>Some((stream.vertices.len(),stream.indices.len())),
            Source::Skin{skin}=>Some((skin.stream.vertices.len(),skin.stream.indices.len())),
            Source::GltfScene{..}=>return Err("unsupported_source: extract opaque glTF casters into native streams before shadow catcher".into()),
            _=>None,
        };
        if let Some((v, t)) = counts {
            known_vertices = known_vertices
                .checked_add(v)
                .ok_or("limit_exceeded: catcher vertex count")?;
            known_triangles = known_triangles
                .checked_add(t)
                .ok_or("limit_exceeded: catcher triangle count")?;
            if known_vertices > MAX_VERTICES || known_triangles > MAX_TRIANGLES {
                return Err("limit_exceeded: shadow catcher caster geometry max 500000 vertices / 250000 triangles".into());
            }
        }
    }
    let compiled = scene::compile(scene, &mut scene::Cache::new())?;
    let verts = compiled.stats.vertices;
    let tris = compiled.stats.triangles;
    if verts > MAX_VERTICES || tris > MAX_TRIANGLES {
        return Err(
            "limit_exceeded: shadow catcher caster geometry max 500000 vertices / 250000 triangles"
                .into(),
        );
    }
    Ok(compiled)
}

fn caster_geometry(scene: &Scene) -> Result<Option<Occluders>, String> {
    let compiled = opaque_geometry(scene, false)?;
    let verts = compiled.stats.vertices;
    let tris = compiled.stats.triangles;
    if compiled.draws.is_empty() {
        return Ok(None);
    }
    crate::resource_limits::reserve(verts * 100 + tris * 320)?;
    let mut mesh = Mesh {
        positions: Vec::with_capacity(verts),
        indices: Vec::with_capacity(tris),
    };
    for draw in &compiled.draws {
        crate::guard::check();
        // Exactly the native CPU scene renderer's f32 world stream, including mirrored
        // affine winding and all skin/morph deformation, with no second transform path.
        let st = super::node_ingest::transform(&draw.stream, draw.world)?;
        let base = mesh.positions.len() as u32;
        mesh.positions
            .extend(st.vertices.iter().map(|v| v.position.map(f64::from)));
        mesh.indices
            .extend(st.indices.iter().map(|v| v.map(|i| i + base)));
    }
    Ok(Some(Occluders::build(mesh)?))
}

fn transfer_at(
    p: V3,
    n: V3,
    beams: &[Beam],
    ambient: V3,
    geometry: Option<&Occluders>,
    stats: &mut Stats,
    work: &mut u64,
) -> Result<V3, String> {
    // Accumulate visible and total irradiance independently: all-lit terms are
    // bit-identical, and ambient much dimmer than the blocked emitter is not lost
    // to catastrophic cancellation (unlike 1 - removed/total).
    let mut total = ambient;
    let mut visible = ambient;
    for beam in beams {
        let (dir, max_t, e) = match *beam {
            Beam::Directional { dir, irradiance } => (dir, 4e9, irradiance),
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
                let dir = d.map(|v| v / dist);
                let c = dot(n, dir).max(0.) / dist.max(min_distance).powi(2);
                if c == 0. {
                    continue;
                }
                (dir, dist, intensity.map(|v| v * c))
            }
        };
        if e.iter().all(|v| *v == 0.) {
            continue;
        }
        for j in 0..3 {
            total[j] += e[j];
        }
        let blocked = if let Some(g) = geometry {
            stats.shadow_rays += 1;
            // Finite point-light segment; a blocker beyond the emitter is irrelevant.
            // No map-resolution, normal or constant world-scale bias. The receiver is
            // not part of caster geometry and a shared contact boundary is closed.
            g.blocked(
                &Ray {
                    origin: p,
                    direction: dir,
                    t_min: 0.,
                    t_max: max_t,
                },
                work,
            )?
        } else {
            false
        };
        if blocked {
            stats.blocked_rays += 1;
        } else {
            for j in 0..3 {
                visible[j] += e[j];
            }
        }
    }
    Ok(std::array::from_fn(|j| {
        if total[j] == 0. {
            1.
        } else {
            (visible[j] / total[j]).clamp(0., 1.)
        }
    }))
}

pub fn render(scene: &Scene, w: usize, h: usize, opts: &Options) -> Result<Output, String> {
    scene::validate(scene)?;
    let pixels = w
        .checked_mul(h)
        .ok_or("limit_exceeded: shadow catcher pixel count")?;
    let limits = crate::resource_limits::current();
    if w == 0 || h == 0 || w > 4096 || h > 4096 || pixels as u64 > limits.max_pixels {
        return Err(
            "limit_exceeded: shadow catcher target 1..4096 per axis and session max_pixels".into(),
        );
    }
    if !matches!(opts.pixel_grid, 1 | 2 | 4)
        || opts
            .ambient_irradiance
            .iter()
            .any(|v| !v.is_finite() || !(0. ..=1e9).contains(v))
    {
        return Err("invalid_shadow_catcher: pixel_grid 1,2,4 and bounded nonnegative ambient irradiance required".into());
    }
    let plane = Plane::new(&opts.receiver)?;
    let camera = CameraRays::new(&scene.camera, w, h)?;
    let beams = beams(&scene.lights, &opts.suns, Some(plane.n))?;
    let samples = (opts.pixel_grid * opts.pixel_grid) as u64;
    let planned = (pixels as u64)
        .checked_mul(samples)
        .and_then(|n| n.checked_mul(beams.len().max(1) as u64))
        .ok_or("limit_exceeded: shadow catcher ray count overflow")?;
    if planned > MAX_RAYS.min(limits.max_samples) {
        return Err("limit_exceeded: planned shadow catcher sample/light rays exceed 48000000 or session max_samples".into());
    }
    let geometry = caster_geometry(scene)?;
    let caster_triangles = geometry.as_ref().map_or(0, |g| g.triangles());
    crate::resource_limits::reserve(pixels * 16)?;
    let mut transfer = Frame::try_new(w, h)?;
    let mut stats = Stats {
        receiver_pixels: 0,
        changed_pixels: 0,
        receiver_subsamples: 0,
        shadow_rays: 0,
        blocked_rays: 0,
        traversal_work: 0,
        caster_triangles,
    };
    let mut work = MAX_TRAVERSAL;
    for y in 0..h {
        crate::guard::check();
        for x in 0..w {
            let mut rgb = [0.; 3];
            let mut covered = 0;
            for v in 0..opts.pixel_grid {
                for u in 0..opts.pixel_grid {
                    let off = |i: usize| (i as f64 + 0.5) / opts.pixel_grid as f64;
                    let dir = camera.direction(x as f64 + off(u), y as f64 + off(v));
                    let f = if let Some(p) = plane.hit(camera.origin, dir, camera.near) {
                        covered += 1;
                        if !bounded_vec(p) {
                            return Err(
                                "invalid_receiver: projected point outside world coordinate bounds"
                                    .into(),
                            );
                        }
                        transfer_at(
                            p,
                            plane.n,
                            &beams,
                            opts.ambient_irradiance,
                            geometry.as_ref(),
                            &mut stats,
                            &mut work,
                        )?
                    } else {
                        [1.; 3]
                    };
                    for j in 0..3 {
                        rgb[j] += f[j];
                    }
                }
            }
            stats.receiver_subsamples += covered;
            if covered > 0 {
                stats.receiver_pixels += 1;
            }
            let i = (y * w + x) * 4;
            for j in 0..3 {
                transfer.d[i + j] = (rgb[j] / samples as f64) as f32;
            }
            transfer.d[i + 3] = 1.;
            if transfer.d[i..i + 3].iter().any(|v| *v < 1.) {
                stats.changed_pixels += 1;
            }
        }
    }
    stats.traversal_work = MAX_TRAVERSAL - work;
    Ok(Output { transfer, stats })
}

/// Multiply matching scene-linear plate storage (straight or associated) by RGB transfer only. Neither
/// alpha nor signed/HDR values are clamped, and fully lit pixels retain exact bits.
pub fn apply(plate: &mut Frame, transfer: &Frame) -> Result<(), String> {
    crate::color::frame::validate(plate)?;
    crate::color::frame::validate(transfer)?;
    if (plate.w, plate.h) != (transfer.w, transfer.h)
        || transfer
            .d
            .chunks_exact(4)
            .any(|p| p[3] != 1. || p[..3].iter().any(|v| !(0. ..=1.).contains(v)))
    {
        return Err(
            "invalid_shadow_transfer: matching dimensions, RGB ratios 0..1, alpha 1 required"
                .into(),
        );
    }
    for (i, (p, t)) in plate
        .d
        .chunks_exact_mut(4)
        .zip(transfer.d.chunks_exact(4))
        .enumerate()
    {
        if i % 65536 == 0 {
            crate::guard::check();
        }
        for j in 0..3 {
            if t[j] != 1. {
                p[j] *= t[j];
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn camera_ray_reprojects_to_exact_native_pixel_with_all_three_rotations() {
        let camera = Camera {
            eye: [3.4, -2.1, 0.7],
            pan: 37.,
            tilt: -23.,
            roll: 16.,
            sensor_height: 24.,
            focal_length: 35.,
            near: 0.125,
        };
        let rays = CameraRays::new(&camera, 211, 137).unwrap();
        for (x, y) in [
            (0.125, 0.75),
            (123.4, 56.7),
            (210.875, 136.25),
            (105.5, 68.5),
        ] {
            for z in [0.126, 0.7, 9., 300.] {
                let world = at(camera.eye, rays.direction(x, y), z);
                let p = camera.project(world, 211, 137).unwrap().unwrap();
                for (got, want) in p.into_iter().zip([x, y, z]) {
                    assert!((got - want).abs() < 1e-10, "{got} vs {want}");
                }
            }
        }
    }
    #[test]
    fn sun_quadrature_preserves_authored_projected_energy_and_unit_directions() {
        let axis = unit([0.2, -0.7, -0.4]).unwrap();
        for radius in [0.000001, 0.1, 10., 45.] {
            for count in [8, 32, 128] {
                let rays = sun_directions(axis, radius, count).unwrap();
                let mut moment = [0.; 3];
                for (dir, w) in rays {
                    assert!((dot(dir, dir) - 1.).abs() < 1e-14);
                    assert!(dot(dir, axis) >= radius.to_radians().cos() - 1e-15);
                    for j in 0..3 {
                        moment[j] += dir[j] * w;
                    }
                }
                for j in 0..3 {
                    assert!((moment[j] - axis[j]).abs() < 2e-14);
                }
            }
        }
    }
}
