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
use crate::{camera_projection::{Camera,NativePinholeGate}, effects::Frame};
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
/// One-sided finite rectangular ideal area emitter in explicitly declared
/// scene units. `radiance` is emitted working-linear RGB radiance per
/// projected source area and solid angle, not point intensity or irradiance.
/// This transient ray-render profile does not add visible emitter geometry
/// or alter the persisted scene Light enum used by existing raster paths.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AreaLight {
    pub center: V3,
    pub normal: V3,
    pub u_axis: V3,
    pub half_size: [f64; 2],
    pub radiance: V3,
    pub samples_per_axis: usize,
}
const MAX_AREA_LIGHTS: usize = 16;
const MAX_AREA_SAMPLES: usize = 4096;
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
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub area_lights: Vec<AreaLight>,
    /// Fixed centered grid: 1, 2, or 4 samples per pixel axis.
    #[serde(default = "default_grid")]
    pub pixel_grid: usize,
}
#[derive(Clone, Debug, Default, Serialize)]
pub struct Stats {
    pub receiver_pixels: usize,
    pub changed_pixels: usize,
    pub receiver_subsamples: u64,
    pub shadow_rays: u64,
    pub blocked_rays: u64,
    /// Active rectangular-emitter quadrature points (zero-radiance lights omitted).
    pub area_samples: usize,
    pub traversal_work: u64,
    pub caster_triangles: usize,
}
pub struct Output {
    pub transfer: Frame,
    pub stats: Stats,
}

pub(super) struct Plane {
    center: V3,
    pub(super) n: V3,
    u: V3,
    v: V3,
    half: [f64; 2],
}
impl Plane {
    pub(super) fn new(r: &Receiver) -> Result<Self, String> {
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
    /// Actual finite screen point, parameterized over [0,1] on each axis.
    /// Used only by the photographic optical projection support certificate.
    pub(super) fn screen_point(&self,s:f64,t:f64)->V3{
        std::array::from_fn(|j|self.center[j]+self.u[j]*(2.*s-1.)*self.half[0]+self.v[j]*(2.*t-1.)*self.half[1])
    }
    pub(super) fn strictly_front(&self,p:V3)->bool{
        let delta=sub(p,self.center);
        let scale=(0..3).map(|j|p[j].abs()+self.center[j].abs()).sum::<f64>()+1.;
        dot(self.n,delta)>128.*f64::EPSILON*scale
    }
    pub(super) fn screen_reconstruct(&self,p:V3)->Result<V3,String>{
        let q=sub(p,self.center);let u=dot(q,self.u);let v=dot(q,self.v);
        if u.abs()>self.half[0]||v.abs()>self.half[1]{
            return Err("invalid_photographic_glass: exterior point beyond the finite projection screen".into());
        }
        let r=std::array::from_fn(|j|self.center[j]+self.u[j]*u+self.v[j]*v);
        let scale=(0..3).map(|j|p[j].abs()+self.center[j].abs()+self.half[0]+self.half[1]).sum::<f64>()+1.;
        if (0..3).any(|j|(r[j]-p[j]).abs()>256.*f64::EPSILON*scale){
            return Err("invalid_photographic_glass: insufficient numerical screen intersection conditioning".into());
        }
        Ok(r)
    }
    /// Ray parameter = camera-axis positive depth, not Euclidean distance.
    fn hit(&self, eye: V3, direction: V3, near: f64) -> Option<V3> {
        self.hit_depth(eye, direction, near).map(|(_, p)| p)
    }
    /// Keep the native camera-axis parameter for joint foreground/receiver
    /// visibility. The independent catcher uses exactly the same point math.
    pub(super) fn hit_depth(&self, eye: V3, direction: V3, near: f64) -> Option<(f64, V3)> {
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
        Some((z, p))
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
    /// Exact reviewed gate for the native off-axis sharp-only route. The
    /// legacy centered constructor and every other ray consumer stay unchanged.
    pub(super) fn new_with_gate(c:&Camera,w:usize,h:usize,gate:&NativePinholeGate)->Result<Self,String>{
        gate.validate(c,w,h)?;
        let mut rays=Self::new(c,w,h)?;
        // Preserve the reviewed focal length itself, not h*(focal_px/h),
        // which may differ by one ULP. The existing basis is camera-v2.
        rays.focal=gate.focal_px;
        rays.half=[gate.cx_px,gate.cy_px];
        Ok(rays)
    }
    /// Convert declared positive camera-axis depth to the actual parameter
    /// of this unnormalized world ray. Ideal Camera-v2 rays have axis speed
    /// one; use the computed forward basis to account for finite rotations.
    /// Do NOT normalize direction or compare Euclidean distance.
    pub(super) fn ray_parameter_from_camera_z(&self,direction:V3,z:f64)->Result<f64,String>{
        let axis=dot(direction,self.forward);
        if !z.is_finite()||z<=0.||!axis.is_finite()||axis<=0.{
            return Err("invalid foreground holdout camera-axis ray depth".into());
        }
        let t=z/axis;
        if !t.is_finite()||t<=0.{return Err("invalid foreground holdout ray parameter".into())}
        Ok(t)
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
    /// Actual inverse calibrated camera ray and its distorted-raster
    /// pixel derivatives. The local +Z remains one, as for pinhole rays.
    pub(super) fn calibrated(&self,xy:[f64;2],diff:[[f64;2];2])->(V3,[V3;2]){
        let dir=std::array::from_fn(|j|self.forward[j]+xy[0]*self.right[j]+xy[1]*self.down[j]);
        let derivative=diff.map(|v|std::array::from_fn(|j|v[0]*self.right[j]+v[1]*self.down[j]));
        (dir,derivative)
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
pub(super) struct AreaSample {
    pub(super) position: V3,
    center: V3,
    normal: V3,
    u: V3,
    v: V3,
    half: [f64; 2],
    area_weight: f64,
    radiance: V3,
    min_gap: f64,
}
impl AreaSample {
    /// Actual source differential incident radiance integrated over this
    /// equal-area patch: Le * cos(emitter) * dArea / distance^2. The receiver
    /// cosine / BRDF and segment visibility belong to the caller, once only.
    pub(super) fn incident(&self, p: V3) -> Result<Option<(V3, f64, V3)>, String> {
        let q = sub(p, self.center);
        let plane = dot(self.normal, q);
        let gx = (dot(self.u, q).abs() - self.half[0]).max(0.);
        let gy = (dot(self.v, q).abs() - self.half[1]).max(0.);
        let gap = plane.hypot(gx).hypot(gy);
        if gap == 0. {
            return Err(
                "invalid_area_light: shading point intersects the rectangular emitter".into(),
            );
        }
        if plane <= 0. {
            return Ok(None);
        } // true one-sided emission
          // Fixed midpoint quadrature is not an adaptive near-field solver.
          // Refuse points closer to the rectangle than a full sample-cell
          // diagonal. Off-axis near-coplanar points are allowed if distant
          // from the *actual rectangle*, rather than its infinite plane.
        if gap < self.min_gap {
            return Err("invalid_area_light: receiver too close to rectangle for its sample grid; increase samples_per_axis or separate the emitter".into());
        }
        let d = sub(self.position, p);
        let dist = d[0].hypot(d[1]).hypot(d[2]);
        let square = dist * dist;
        if !square.is_finite() || square <= 0. {
            return Err(
                "invalid_area_light: emitter distance outside representable integration scale"
                    .into(),
            );
        }
        let dir = d.map(|v| v / dist);
        let emit = dot(self.normal, dir.map(|v| -v)).clamp(0., 1.);
        if emit == 0. {
            return Ok(None);
        }
        let factor = self.area_weight / square * emit;
        let incident = self.radiance.map(|v| v * factor);
        if !factor.is_finite() || incident.iter().any(|v| !v.is_finite() || *v < 0.) {
            return Err("invalid_area_light: finite emitter irradiance overflow".into());
        }
        Ok(Some((dir, dist, incident)))
    }
}
fn area_beams(areas: &[AreaLight]) -> Result<Vec<Beam>, String> {
    if areas.is_empty() {
        return Ok(Vec::new());
    }
    if areas.len() > MAX_AREA_LIGHTS {
        return Err("invalid_area_light: max16 rectangular emitters".into());
    }
    let mut count = 0usize;
    for light in areas {
        if !matches!(light.samples_per_axis, 2 | 4 | 8 | 16 | 32) {
            return Err("invalid_area_light: samples_per_axis must be 2,4,8,16 or 32".into());
        }
        count += light.samples_per_axis * light.samples_per_axis;
        if count > MAX_AREA_SAMPLES {
            return Err("limit_exceeded: max4096 rectangular emitter samples per render".into());
        }
    }
    crate::resource_limits::reserve(count * std::mem::size_of::<Beam>())?;
    let mut out = Vec::with_capacity(count);
    for l in areas {
        crate::guard::check();
        if !bounded_vec(l.center)
            || !bounded_vec(l.normal)
            || !bounded_vec(l.u_axis)
            || l.half_size
                .iter()
                .any(|v| !v.is_finite() || *v <= 0. || *v > MAX_WORLD)
            || l.radiance
                .iter()
                .any(|v| !v.is_finite() || !(0. ..=1e9).contains(v))
        {
            return Err("invalid_area_light: finite bounded center/axes, positive half sizes and nonnegative RGB radiance required".into());
        }
        let n = unit(l.normal).map_err(|_| "invalid_area_light: normal must be nonzero")?;
        let u = unit(l.u_axis).map_err(|_| "invalid_area_light: u_axis must be nonzero")?;
        if dot(n, u).abs() > 1e-10 {
            return Err("invalid_area_light: normal and u_axis must be perpendicular".into());
        }
        let u = unit(sub(u, n.map(|v| v * dot(n, u))))?;
        let v = unit(cross(n, u))?;
        let [hx, hy] = l.half_size;
        if (0..3).any(|j| l.center[j].abs() + u[j].abs() * hx + v[j].abs() * hy > MAX_WORLD) {
            return Err(
                "invalid_area_light: rectangle exceeds supported world coordinate bounds".into(),
            );
        }
        let grid = l.samples_per_axis as f64;
        let area_weight = (2. * hx / grid) * (2. * hy / grid);
        let min_gap = 2. * hx.hypot(hy) / grid;
        if !area_weight.is_finite() || area_weight <= 0. || !min_gap.is_finite() || min_gap <= 0. {
            return Err(
                "invalid_area_light: rectangle sample area/spacing outside representable scale"
                    .into(),
            );
        }
        if l.radiance == [0.; 3] {
            continue;
        }
        for y in 0..l.samples_per_axis {
            for x in 0..l.samples_per_axis {
                let ax = hx * (2. * (x as f64 + 0.5) / grid - 1.);
                let ay = hy * (2. * (y as f64 + 0.5) / grid - 1.);
                let offset: V3 = std::array::from_fn(|j| u[j] * ax + v[j] * ay);
                let position = std::array::from_fn(|j| l.center[j] + offset[j]);
                let actual = sub(position, l.center);
                if !bounded_vec(position)
                    || actual == [0.; 3]
                    || (0..3).any(|j| (actual[j] - offset[j]).abs() > hx.min(hy) * 1e-7)
                {
                    return Err("invalid_area_light: rectangle sample positions exceed representable world precision".into());
                }
                out.push(Beam::Area(AreaSample {
                    position,
                    center: l.center,
                    normal: n,
                    u,
                    v,
                    half: l.half_size,
                    area_weight,
                    radiance: l.radiance,
                    min_gap,
                }));
            }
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
    Area(AreaSample),
}
pub(super) fn beams(
    lights: &[Light],
    suns: &[Sun],
    areas: &[AreaLight],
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
    out.extend(area_beams(areas)?);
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

pub(super) fn transfer_at(
    p: V3,
    n: V3,
    beams: &[Beam],
    ambient: V3,
    geometry: Option<&Occluders>,
    stats: &mut Stats,
    work: &mut u64,
) -> Result<V3, String> {
    transfer_at_visibility(p, n, beams, ambient, geometry.is_some(), stats, work,
        |ray, work| geometry.ok_or("internal: missing receiver geometry")?.blocked(ray, work))
}

/// Exact same radiometry and finite segments; the registered geometric cutout
/// route can supply actual UV-hit-dependent visibility instead of always-solid.
pub(super) fn transfer_at_visibility(
    p: V3,
    n: V3,
    beams: &[Beam],
    ambient: V3,
    has_geometry: bool,
    stats: &mut Stats,
    work: &mut u64,
    mut blocked: impl FnMut(&Ray, &mut u64) -> Result<bool, String>,
) -> Result<V3, String> {
    transfer_at_transmission(p,n,beams,ambient,has_geometry,stats,work,|ray,work|{
        Ok((!blocked(ray,work)?).then_some([1.;3]))
    })
}

pub(super) fn transfer_at_transmission(
    p: V3,
    n: V3,
    beams: &[Beam],
    ambient: V3,
    has_geometry: bool,
    stats: &mut Stats,
    work: &mut u64,
    visibility: impl FnMut(&Ray, &mut u64) -> Result<Option<V3>, String>,
) -> Result<V3, String> {
    transfer_at_transmission_probe(p,n,beams,&[],ambient,has_geometry,stats,&mut ProbeRays::default(),work,visibility)
}

#[derive(Clone,Debug,Default,Serialize)]
pub(super) struct ProbeRays{
    pub rays:u64,
    pub blocked:u64,
}

pub(super) fn transfer_at_transmission_probe(
    p: V3,
    n: V3,
    beams: &[Beam],
    probe:&[Beam],
    ambient: V3,
    has_geometry: bool,
    stats: &mut Stats,
    probe_stats:&mut ProbeRays,
    work: &mut u64,
    mut visibility: impl FnMut(&Ray, &mut u64) -> Result<Option<V3>, String>,
) -> Result<V3, String> {
    // Accumulate visible and total irradiance independently: all-lit terms are
    // bit-identical, and ambient much dimmer than the blocked emitter is not lost
    // to catastrophic cancellation (unlike 1 - removed/total).
    let mut total = ambient;
    let mut visible = ambient;
    for (index,beam) in beams.iter().chain(probe).enumerate(){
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
            Beam::Area(area) => {
                let Some((dir, dist, incident)) = area.incident(p)? else {
                    continue;
                };
                let c = dot(n, dir).max(0.);
                (dir, dist, incident.map(|v| v * c))
            }
        };
        if e.iter().all(|v| *v == 0.) {
            continue;
        }
        for j in 0..3 {
            total[j] += e[j];
        }
        let transmitted = if has_geometry {
            stats.shadow_rays += 1;probe_stats.rays+=u64::from(index>=beams.len());
            // Finite point-light segment; a blocker beyond the emitter is irrelevant.
            // No map-resolution, normal or constant world-scale bias. The receiver is
            // not part of caster geometry and a shared contact boundary is closed.
            visibility(
                &Ray {
                    origin: p,
                    direction: dir,
                    t_min: 0.,
                    t_max: max_t,
                },
                work,
            )?
        } else {
            Some([1.;3])
        };
        if let Some(t)=transmitted {
            for j in 0..3 {
                visible[j] += e[j]*t[j];
            }
        }else{stats.blocked_rays+=1;probe_stats.blocked+=u64::from(index>=beams.len());}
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
    let beams = beams(&scene.lights, &opts.suns, &opts.area_lights, Some(plane.n))?;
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
        area_samples: beams.iter().filter(|b| matches!(b, Beam::Area(_))).count(),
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
    fn reviewed_offaxis_rays_preserve_exact_focal_and_rotated_pixel_centers(){
        use crate::camera_projection::NativePixelConvention;
        let mut gate=NativePinholeGate{width:211,height:137,focal_px:100.01,cx_px:17.125,cy_px:111.75,
            coordinate_convention:NativePixelConvention::OriginZeroEdgesCentersHalf,k1:0.,k2:0.,p1:0.,p2:0.};
        let camera=Camera{eye:[3.4,-2.1,0.7],pan:37.,tilt:-23.,roll:16.,
            sensor_height:1.,focal_length:gate.focal_px/137.,near:0.125};
        // This fixture deliberately differs by 1 ULP if reconstructed.
        assert_ne!((137.*camera.focal_length).to_bits(),gate.focal_px.to_bits());
        let rays=CameraRays::new_with_gate(&camera,211,137,&gate).unwrap();
        assert_eq!(rays.focal.to_bits(),gate.focal_px.to_bits());
        for (x,y) in [(0.5,0.5),(100.5,11.5),(210.5,136.5),(17.125,111.75)]{
            let d=rays.direction(x,y);
            for z in [0.25,1.,9.,300.]{
                // Independent chart uses Camera-v2 world->view and the
                // explicit edge-origin pinhole, not CameraRays projection.
                let q=camera.view(at(camera.eye,d,z)).unwrap();
                let want=[gate.cx_px+gate.focal_px*q[0]/q[2],gate.cy_px+gate.focal_px*q[1]/q[2],q[2]];
                let projected=gate.project(&camera,at(camera.eye,d,z),211,137).unwrap().unwrap();
                for ((g,e),actual) in want.into_iter().zip([x,y,z]).zip(projected){
                    assert!((g-e).abs()<1e-10,"{g} vs {e}");
                    assert!((actual-e).abs()<1e-10,"actual forward projection {actual} vs native ray {e}");
                }
                assert!((rays.ray_parameter_from_camera_z(d,z).unwrap()-z).abs()<1e-10);
            }
            let dd=rays.differential();
            for (delta,expect) in [(sub(rays.direction(x+1.,y),d),dd[0]),(sub(rays.direction(x,y+1.),d),dd[1])]{
                assert!(delta.into_iter().zip(expect).all(|(a,b)|(a-b).abs()<1e-14));
            }
        }
        assert!(CameraRays::new_with_gate(&camera,212,137,&gate).is_err());
        gate.k1=-0.;
        assert!(CameraRays::new_with_gate(&camera,211,137,&gate).is_err());
        gate.k1=0.;gate.cx_px=211.01;
        assert!(CameraRays::new_with_gate(&camera,211,137,&gate).is_err());
        // A centered gate whose exact focal round-trips through the legacy
        // focal ratio must have bit-identical ray directions/derivatives.
        gate.cx_px=105.5;gate.cy_px=68.5;gate.focal_px=171.25;
        let c=Camera{focal_length:1.25,..camera};
        let old=CameraRays::new(&c,211,137).unwrap();let new=CameraRays::new_with_gate(&c,211,137,&gate).unwrap();
        for (x,y) in [(0.5,0.5),(100.5,20.5),(210.5,136.5)]{
            assert_eq!(old.direction(x,y).map(f64::to_bits),new.direction(x,y).map(f64::to_bits));
        }
        assert_eq!(old.differential().map(|v|v.map(f64::to_bits)),new.differential().map(|v|v.map(f64::to_bits)));
    }
    #[test]
    fn rectangular_quadrature_matches_closed_projected_irradiance_and_one_sided_emission() {
        let light = AreaLight {
            center: [0., 0., 1.],
            normal: [0., 0., 1.],
            u_axis: [1., 0., 0.],
            half_size: [1.5, 0.75],
            radiance: [2., 3., 5.],
            samples_per_axis: 32,
        };
        let beams = area_beams(&[light]).unwrap();
        assert_eq!(beams.len(), 1024);
        let mut sum = [0.; 3];
        for beam in beams {
            let Beam::Area(sample) = beam else {
                panic!("area")
            };
            let (dir, dist, e) = sample.incident([0., 0., 4.]).unwrap().unwrap();
            assert!(dist >= 3. && dist < 4.);
            assert!((dot(dir, dir) - 1.).abs() < 1e-14);
            for j in 0..3 {
                sum[j] += e[j] * dot([0., 0., -1.], dir).max(0.);
            }
            assert!(sample.incident([0., 0., 0.]).unwrap().is_none());
            assert!(sample
                .incident([0., 0., 1.])
                .unwrap_err()
                .contains("intersects"));
            assert!(sample
                .incident([0., 0., 1.001])
                .unwrap_err()
                .contains("too close"));
        }
        // Continuous projected form factor: integrate divergence of
        // (x,y)/(2*(h²+x²+y²)) around the rectangle boundary. This is
        // independent of either the actual quadrature or a point proxy.
        let h = 3f64;
        let a = 1.5f64;
        let b = 0.75f64;
        let qa = a.hypot(h);
        let qb = b.hypot(h);
        let irr = 2. * (a / qa * (b / qa).atan() + b / qb * (a / qb).atan());
        for j in 0..3 {
            let want = irr * [2., 3., 5.][j];
            assert!(
                (sum[j] - want).abs() / want < 0.0002,
                "{} vs {want}",
                sum[j]
            );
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
