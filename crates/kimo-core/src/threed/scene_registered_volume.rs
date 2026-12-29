//! Exact bounded heterogeneous voxel optical depth and native single scattering.
//! The original photograph is a declared frozen radiance terminal, not inferred
//! real depth/light transport. Ordinary virtual geometry can receive the same
//! volume transmittance on actual direct-light segments.
use super::super::{shutter_clone_budget, validate_shutter_animation};
use super::{
    admit_total_rays, checked_pixels, dot, shadow_catcher, sub, unit, Beam, CalibratedGrid,
    CameraRays, ExposurePixel, Frame, Geometry, MeshLights, Ray, RegisteredShutter, Scene, Stats,
    TextureSet, MAX_TRAVERSAL, V3,
};
use crate::{
    camera_projection::Camera,
    threed::{
        animate::{self, Animation},
        scene_environment::Prepared,
    },
};
use serde::{Deserialize, Serialize};
#[path = "scene_registered_multiscatter.rs"]
mod multiple_scattering;
pub(crate) use multiple_scattering::{
    solve_multiscatter_volume, multiscatter_grid_descriptor, MultiScatterVolume, MultiScatterPhotoOptions,
    RegisteredMultiScatterRunner,
};
const MAX_AXIS: usize = 32;
const MAX_INTERVALS: usize = 3 * MAX_AXIS;
const MAX_GRID_WORK: u64 = 160_000_000;
const MAX_WORLD: f64 = 1e9;

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ParticipatingVolume {
    pub bounds_min: V3,
    pub bounds_max: V3,
    pub dimensions: [usize; 3],
    /// World-axis grid, flattened x fastest, then y, then z.
    pub density: Vec<f32>,
    pub extinction_per_density_unit: V3,
    pub scattering_albedo_rgb: V3,
    pub emission_per_density_unit: V3,
    pub phase_g: f64,
    pub quadrature_samples: usize,
}
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct VolumeSceneOptions {
    pub receiver: shadow_catcher::Receiver,
    pub pixel_grid: usize,
    pub photo_terminal_contract: String,
    #[serde(default)]
    pub suns: Vec<shadow_catcher::Sun>,
    #[serde(default)]
    pub area_lights: Vec<shadow_catcher::AreaLight>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub real_holdout_nodes: Vec<usize>,
}

#[derive(Clone, Copy, Default, Debug)]
struct Segment {
    a: f64,
    b: f64,
    density: f64,
    cell: usize,
}
struct Segments {
    rows: [Segment; MAX_INTERVALS],
    len: usize,
    work: u64,
}
impl Segments {
    fn empty() -> Self {
        Self {
            rows: [Segment::default(); MAX_INTERVALS],
            len: 0,
            work: 3,
        }
    }
    fn rows(&self) -> &[Segment] {
        &self.rows[..self.len]
    }
}
struct Grid<'a> {
    desc: &'a ParticipatingVolume,
    planes: [Vec<f64>; 3],
    nonzero: bool,
    max_ray_work: u64,
}
impl<'a> Grid<'a> {
    fn prepare(d: &'a ParticipatingVolume) -> Result<Self, String> {
        if d.dimensions.iter().any(|n| !(1..=MAX_AXIS).contains(n)) {
            return Err(
                "invalid_participating_volume: dimensions 1..32 on each world axis required".into(),
            );
        }
        let count = d.dimensions.iter().product::<usize>();
        if d.density.len() != count
            || d.density
                .iter()
                .any(|v| !v.is_finite() || !(0. ..=64.).contains(v))
        {
            return Err("invalid_participating_volume: complete finite density grid, 0..64 per voxel, x-fast indexing required".into());
        }
        if d.bounds_min
            .iter()
            .chain(d.bounds_max.iter())
            .any(|v| !v.is_finite() || v.abs() > MAX_WORLD)
            || (0..3).any(|j| d.bounds_max[j] <= d.bounds_min[j])
        {
            return Err(
                "invalid_participating_volume: finite bounded ordered world AABB required".into(),
            );
        }
        if d.extinction_per_density_unit
            .iter()
            .any(|v| !v.is_finite() || !(0. ..=1e4).contains(v))
            || d.scattering_albedo_rgb
                .iter()
                .any(|v| !v.is_finite() || !(0. ..=1.).contains(v))
            || d.emission_per_density_unit
                .iter()
                .any(|v| !v.is_finite() || !(0. ..=1e6).contains(v))
            || !d.phase_g.is_finite()
            || !(-0.9..=0.9).contains(&d.phase_g)
            || !matches!(d.quadrature_samples, 2 | 4 | 8 | 16)
        {
            return Err("invalid_participating_volume: RGB extinction 0..1e4, albedo 0..1, emission 0..1e6, phase g -0.9..0.9, quadrature 2/4/8/16 required".into());
        }
        crate::resource_limits::reserve(
            count * 4 + d.dimensions.iter().map(|v| v + 1).sum::<usize>() * 8,
        )?;
        let planes = std::array::from_fn(|j| {
            let n = d.dimensions[j];
            let lo = d.bounds_min[j];
            let hi = d.bounds_max[j];
            (0..=n)
                .map(|i| {
                    if i == n {
                        hi
                    } else {
                        lo + (hi - lo) * (i as f64 / n as f64)
                    }
                })
                .collect::<Vec<_>>()
        });
        if planes.iter().any(|p| p.windows(2).any(|v| v[0] >= v[1])) {
            return Err(
                "invalid_participating_volume: voxel plane spacing not representable".into(),
            );
        }
        let max_ray_work = 2 * d.dimensions.iter().map(|v| *v as u64).sum::<u64>() + 3;
        Ok(Self {
            desc: d,
            planes,
            nonzero: d.density.iter().any(|v| *v != 0.),
            max_ray_work,
        })
    }
    fn corners(&self) -> [V3; 8] {
        std::array::from_fn(|i| {
            std::array::from_fn(|j| {
                if i & (1 << j) != 0 {
                    self.desc.bounds_max[j]
                } else {
                    self.desc.bounds_min[j]
                }
            })
        })
    }
    fn scattering(&self) -> bool {
        self.nonzero
            && (0..3).any(|j| {
                self.desc.extinction_per_density_unit[j] > 0.
                    && self.desc.scattering_albedo_rgb[j] > 0.
            })
    }
    /// Exact segment partition in represented f64 ray parameters. Each of
    /// three internal-plane streams is naturally sorted by ray direction;
    /// merge them without allocating, sorting or midpoint cell guessing.
    /// Simultaneous boundary events advance all corresponding axes.
    /// Parallel rays use the half-open voxel convention [lower, upper).
    fn segments(&self, origin: V3, direction: V3, near: f64, far: f64) -> Result<Segments, String> {
        let mut out = Segments::empty();
        if !near.is_finite()
            || !far.is_finite()
            || near < 0.
            || far < near
            || origin
                .iter()
                .chain(direction.iter())
                .any(|v| !v.is_finite())
        {
            return Err("invalid_participating_volume: invalid finite optical ray segment".into());
        }
        if !self.nonzero {
            return Ok(out);
        }
        let mut entry = near;
        let mut exit = far;
        for j in 0..3 {
            let lo = self.desc.bounds_min[j];
            let hi = self.desc.bounds_max[j];
            let o = origin[j];
            let d = direction[j];
            if d == 0. {
                if o < lo || o >= hi {
                    return Ok(out);
                }
            } else {
                let a = (lo - o) / d;
                let b = (hi - o) / d;
                entry = entry.max(a.min(b));
                exit = exit.min(a.max(b));
            }
        }
        if exit <= entry {
            return Ok(out);
        }
        if !entry.is_finite() || !exit.is_finite() {
            return Err("invalid_participating_volume: nonfinite AABB optical segment".into());
        }
        let mut cells = [0usize; 3];
        let mut events = [[f64::INFINITY; MAX_AXIS]; 3];
        let mut counts = [0usize; 3];
        let mut sign = [0isize; 3];
        for j in 0..3 {
            let n = self.desc.dimensions[j];
            let d = direction[j];
            if d == 0. {
                let i = self.planes[j].partition_point(|v| *v <= origin[j]);
                if i == 0 || i > n {
                    return Err("internal: parallel optical voxel classification".into());
                }
                cells[j] = i - 1;
                out.work += n as u64; // conservative bound for bounded search
            } else {
                sign[j] = if d > 0. { 1 } else { -1 };
                let mut passed = 0;
                for k in 1..n {
                    let i = if d > 0. { k } else { n - k };
                    let t = (self.planes[j][i] - origin[j]) / d;
                    out.work += 1;
                    if t <= entry {
                        passed += 1;
                    } else if t < exit {
                        events[j][counts[j]] = t;
                        counts[j] += 1;
                    }
                }
                cells[j] = if d > 0. { passed } else { n - 1 - passed };
            }
        }
        let mut cursor = [0usize; 3];
        let mut here = entry;
        loop {
            let next = (0..3)
                .filter(|&j| cursor[j] < counts[j])
                .map(|j| events[j][cursor[j]])
                .fold(exit, f64::min);
            if next > here {
                if out.len >= MAX_INTERVALS {
                    return Err("internal: optical voxel segment bound".into());
                }
                let [nx, ny, nz] = self.desc.dimensions;
                let [x, y, z] = cells;
                if x >= nx || y >= ny || z >= nz {
                    return Err("internal: optical voxel index outside grid".into());
                }
                let cell = (z * ny + y) * nx + x;
                let density = f64::from(self.desc.density[cell]);
                out.rows[out.len] = Segment {
                    a: here,
                    b: next,
                    density,
                    cell,
                };
                out.len += 1;
                out.work += 1;
            }
            if next >= exit {
                break;
            }
            for j in 0..3 {
                // More than one consecutive crossing may have the same t
                // when represented world ray precision is coarse. Advance
                // all exact ties, never allocate a fake positive interval.
                while cursor[j] < counts[j] && events[j][cursor[j]] == next {
                    cells[j] = cells[j]
                        .checked_add_signed(sign[j])
                        .ok_or("internal: optical voxel step underflow")?;
                    cursor[j] += 1;
                }
            }
            here = next;
        }
        if out.work > self.max_ray_work {
            return Err("internal: optical voxel grid work exceeded ray bound".into());
        }
        Ok(out)
    }
}
fn charge(remaining: &mut u64, used: u64) -> Result<(), String> {
    *remaining = remaining
        .checked_sub(used)
        .ok_or("limit_exceeded: actual participating volume voxel traversal work")?;
    Ok(())
}
fn density_integral(s: &Segments) -> f64 {
    s.rows().iter().map(|r| r.density * (r.b - r.a)).sum()
}
fn light_transmittance(grid: &Grid, ray: &Ray, remaining: &mut u64) -> Result<V3, String> {
    let segments = grid.segments(ray.origin, ray.direction, ray.t_min, ray.t_max)?;
    charge(remaining, segments.work)?;
    let integral = density_integral(&segments);
    if !integral.is_finite() || integral < 0. {
        return Err("invalid_participating_volume: nonfinite optical density integral".into());
    }
    Ok(grid
        .desc
        .extinction_per_density_unit
        .map(|k| (-k * integral).exp()))
}
fn phase_hg(g: f64, cos: f64) -> f64 {
    (1. - g * g)
        / (4. * std::f64::consts::PI * (1. + g * g - 2. * g * cos.clamp(-1., 1.)).powf(1.5))
}
/// Gauss-Legendre nodes and positive weights on [0,1], normalized to unit
/// integral. The exponential quantile transform integrates a constant
/// scattering source exactly, even for very high optical depth.
fn quadrature(n: usize) -> &'static [(f64, f64)] {
    match n {
        2 => &[(0.21132486540518713, 0.5), (0.7886751345948129, 0.5)],
        4 => &[
            (0.06943184420297371, 0.17392742256872692),
            (0.33000947820757187, 0.3260725774312731),
            (0.6699905217924281, 0.3260725774312731),
            (0.9305681557970262, 0.17392742256872692),
        ],
        8 => &[
            (0.019855071751231884, 0.05061426814518815),
            (0.10166676129318664, 0.11119051722668724),
            (0.2372337950418355, 0.15685332293894363),
            (0.4082826787521751, 0.1813418916891810),
            (0.5917173212478249, 0.1813418916891810),
            (0.7627662049581645, 0.15685332293894363),
            (0.8983332387068134, 0.11119051722668724),
            (0.9801449282487681, 0.05061426814518815),
        ],
        16 => &[
            (0.005299532504175031, 0.013576229705877047),
            (0.0277124884633837, 0.031126761969323947),
            (0.06718439880608412, 0.04757925584124639),
            (0.1222977958224985, 0.06231448562776694),
            (0.1910618777986781, 0.07479799440828837),
            (0.2709916111713863, 0.08457825969750127),
            (0.35919822461037054, 0.0913017075224618),
            (0.4524937450811813, 0.09472530522753425),
            (0.5475062549188188, 0.09472530522753425),
            (0.6408017753896295, 0.0913017075224618),
            (0.7290083888286137, 0.08457825969750127),
            (0.8089381222013219, 0.07479799440828837),
            (0.8777022041775016, 0.06231448562776694),
            (0.9328156011939159, 0.04757925584124639),
            (0.9722875115366163, 0.031126761969323947),
            (0.994700467495825, 0.013576229705877047),
        ],
        _ => unreachable!("preflight volume quadrature"),
    }
}
fn optical_distance(u: f64, length: f64, tau: f64, loss: f64) -> f64 {
    if tau == 0. {
        u * length
    } else {
        length * (-(-u * loss).ln_1p() / tau)
    }
}
fn emission_integral(rho: f64, emission: f64, length: f64, tau: f64, loss: f64) -> f64 {
    rho * emission * length * if tau == 0. { 1. } else { loss / tau }
}

#[derive(Debug, Serialize, Default)]
pub(crate) struct VolumeStats {
    pub primary_subsamples: u64,
    pub virtual_primary_subsamples: u64,
    pub real_holdout_subsamples: u64,
    pub photo_terminal_subsamples: u64,
    pub volume_camera_subsamples: u64,
    pub occupied_volume_intervals: u64,
    pub scattering_quadrature_points: u64,
    pub scattering_light_rays: u64,
    pub scattering_blocked_rays: u64,
    pub virtual_surface_light_rays: u64,
    pub virtual_surface_blocked_rays: u64,
    pub actual_grid_work: u64,
    pub actual_traversal_work: u64,
    pub max_camera_optical_depth_rgb: V3,
    pub max_volume_emission_rgb: f64,
    pub max_volume_scatter_rgb: f64,
    pub unchanged_original_pixels: usize,
    pub changed_pixels: usize,
}

/// Integrate the actual incident light at one volume quadrature point.
/// There is no artificial surface cosine in a volume phase evaluation.
#[allow(clippy::too_many_arguments)]
fn scattering_source_channel(
    grid: &Grid,
    g: Option<&Geometry>,
    point: V3,
    camera_dir: V3,
    channel: usize,
    beams: &[Beam],
    probe: &[Beam],
    grid_work: &mut u64,
    geom_work: &mut u64,
    stats: &mut VolumeStats,
) -> Result<f64, String> {
    let mut sum = 0.;
    for beam in beams.iter().chain(probe) {
        let (dir, incident, end) = match *beam {
            Beam::Directional { dir, irradiance } => (dir, irradiance, 4e9),
            Beam::Point {
                position,
                intensity,
                min_distance,
            } => {
                let d = sub(position, point);
                let length = d[0].hypot(d[1]).hypot(d[2]);
                if length == 0. {
                    return Err("invalid_participating_volume: point emitter coincides with volume quadrature point".into());
                }
                (
                    d.map(|v| v / length),
                    intensity.map(|v| v / length.max(min_distance).powi(2)),
                    length,
                )
            }
            Beam::Area(area) => {
                let Some((dir, dist, incident)) = area.incident(point)? else {
                    continue;
                };
                (dir, incident, dist)
            }
        };
        if incident[channel] == 0. {
            continue;
        }
        let ray = Ray {
            origin: point,
            direction: dir,
            t_min: 0.,
            t_max: end,
        };
        stats.scattering_light_rays += 1;
        if let Some(g) = g {
            if g.index.blocked(&ray, geom_work)? {
                stats.scattering_blocked_rays += 1;
                continue;
            }
        }
        let tr = light_transmittance(grid, &ray, grid_work)?;
        let phase = phase_hg(grid.desc.phase_g, dot(dir, camera_dir));
        sum += incident[channel] * tr[channel] * phase;
    }
    if !sum.is_finite() || sum < 0. {
        return Err("invalid_participating_volume: nonfinite scattering incident radiance".into());
    }
    Ok(sum)
}
/// Integrate the camera optical path in actual world-length segments.
/// Camera extinction/emission in each cell is exact; the only numerical
/// integration is the declared single-scattering source quadrature.
#[allow(clippy::too_many_arguments)]
fn integrate_camera(
    grid: &Grid,
    g: Option<&Geometry>,
    origin: V3,
    direction: V3,
    start: f64,
    end: f64,
    beams: &[Beam],
    probe: &[Beam],
    grid_work: &mut u64,
    geom_work: &mut u64,
    stats: &mut VolumeStats,
) -> Result<(V3, V3), String> {
    let s = grid.segments(origin, direction, start, end)?;
    charge(grid_work, s.work)?;
    let mut tr = [1.; 3];
    let mut emission = [0.; 3];
    let mut scatter = [0.; 3];
    let mut optical = [0.; 3];
    let mut occupied = false;
    let active = grid.scattering() && (!beams.is_empty() || !probe.is_empty());
    for row in s.rows() {
        if row.density == 0. {
            continue;
        }
        occupied = true;
        stats.occupied_volume_intervals += 1;
        let length = row.b - row.a;
        for j in 0..3 {
            let tau = grid.desc.extinction_per_density_unit[j] * row.density * length;
            if !tau.is_finite() || tau < 0. {
                return Err("invalid_participating_volume: nonfinite camera optical depth".into());
            }
            optical[j] += tau;
            let loss = -(-tau).exp_m1();
            emission[j] += tr[j]
                * emission_integral(
                    row.density,
                    grid.desc.emission_per_density_unit[j],
                    length,
                    tau,
                    loss,
                );
            if active
                && tau > 0.
                && loss > 0.
                && grid.desc.scattering_albedo_rgb[j] > 0.
                && tr[j] > 0.
            {
                let mut source = 0.;
                for (u, w) in quadrature(grid.desc.quadrature_samples) {
                    charge(grid_work, 1)?;
                    stats.scattering_quadrature_points += 1;
                    let distance = optical_distance(*u, length, tau, loss);
                    if !distance.is_finite() || distance < 0. || distance > length {
                        return Err(
                            "invalid_participating_volume: invalid optical quantile sample".into(),
                        );
                    }
                    let p = std::array::from_fn(|k| origin[k] + direction[k] * (row.a + distance));
                    let v = scattering_source_channel(
                        grid, g, p, direction, j, beams, probe, grid_work, geom_work, stats,
                    )?;
                    source += w * v;
                }
                scatter[j] += tr[j] * grid.desc.scattering_albedo_rgb[j] * loss * source;
            }
            tr[j] *= (-tau).exp();
        }
    }
    if occupied {
        stats.volume_camera_subsamples += 1;
    }
    for j in 0..3 {
        stats.max_camera_optical_depth_rgb[j] =
            stats.max_camera_optical_depth_rgb[j].max(optical[j]);
        stats.max_volume_emission_rgb = stats.max_volume_emission_rgb.max(emission[j]);
        stats.max_volume_scatter_rgb = stats.max_volume_scatter_rgb.max(scatter[j]);
    }
    let added = std::array::from_fn(|j| emission[j] + scatter[j]);
    if added
        .iter()
        .chain(tr.iter())
        .any(|v| !v.is_finite() || *v < 0.)
    {
        return Err("invalid_participating_volume: camera transport nonfinite".into());
    }
    Ok((tr, added))
}

#[derive(Clone, Debug, Serialize)]
pub(crate) struct VolumeFramePlan {
    pub frame: i64,
    pub center_seconds: f64,
    pub camera_at_center: Camera,
    pub tap_times_seconds: Vec<f64>,
    pub planned_camera_intervals: u64,
    pub planned_camera_grid_work: u64,
}
pub(crate) struct RegisteredVolumeRunner<'a> {
    original: &'a Scene,
    animation: &'a Animation,
    opts: &'a VolumeSceneOptions,
    grid: Grid<'a>,
    plane: shadow_catcher::Plane,
    holdout: Vec<bool>,
    has_virtual: bool,
    sampled: Scene,
    w: usize,
    h: usize,
    frames: Vec<VolumeFramePlan>,
    next: usize,
    samples_per_pixel: u64,
    compiled_triangle_samples: u64,
    primary: u64,
    beam_bound: u64,
    planned_rays: u64,
    planned_grid_work: u64,
    remaining_grid_work: u64,
    preflight_grid_work: u64,
    geom_work: u64,
    actual_rays: u64,
    admitted: bool,
}
impl<'a> RegisteredVolumeRunner<'a> {
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn prepare(
        scene: &'a Scene,
        animation: &'a Animation,
        opts: &'a VolumeSceneOptions,
        volume: &'a ParticipatingVolume,
        w: usize,
        h: usize,
        first: i64,
        count: usize,
        rate: (i64, i64),
        shutter: RegisteredShutter,
        probe_bound: u64,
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
            || opts.photo_terminal_contract != "visible_frozen_radiance_terminal"
        {
            return Err("invalid_participating_volume: canonical 1..16 frames, 64 taps, pixel grid 1/2/4 and visible_frozen_radiance_terminal required".into());
        }
        let pixels = checked_pixels(w, h)?;
        let primary = (pixels as u64)
            .checked_mul((opts.pixel_grid * opts.pixel_grid * shutter.samples * count) as u64)
            .filter(|v| *v <= 8_388_608)
            .ok_or("limit_exceeded: participating volume primary camera samples")?;
        crate::threed::scene::validate(scene)?;
        validate_shutter_animation(scene, animation)?;
        if scene.sources.iter().any(|s| {
            !matches!(
                s,
                crate::threed::scene::Source::Primitive { .. }
                    | crate::threed::scene::Source::Stream { .. }
            )
        }) {
            return Err("unsupported_participating_volume: first bounded profile requires explicit rigid native primitive or indexed stream geometry".into());
        }
        if scene.nodes.iter().any(|n| {
            let m = &scene.materials[n.material];
            [&m.base, &m.metal_rough, &m.occlusion, &m.normal]
                .iter()
                .any(|v| v.is_some())
        }) {
            return Err("unsupported_participating_volume: untextured opaque CG and real holdout geometry only".into());
        }
        if opts.real_holdout_nodes.len() > 64 {
            return Err("limit_exceeded: photographic volume real holdout nodes".into());
        }
        crate::resource_limits::reserve(scene.nodes.len())?;
        let mut holdout = vec![false; scene.nodes.len()];
        for &idx in &opts.real_holdout_nodes {
            let row = holdout
                .get_mut(idx)
                .ok_or("invalid_participating_volume: real holdout node out of range")?;
            if *row {
                return Err("invalid_participating_volume: duplicate real holdout node".into());
            }
            *row = true;
            if !scene.materials[scene.nodes[idx].material].double_sided
                || animation.nodes.iter().any(|n| n.node == idx)
            {
                return Err("invalid_participating_volume: real holdout must be static explicit double-sided opaque mesh".into());
            }
        }
        let has_virtual = holdout.iter().any(|v| !*v);
        let grid = Grid::prepare(volume)?;
        let plane = shadow_catcher::Plane::new(&opts.receiver)?;
        if grid.corners().iter().any(|p| !plane.strictly_front(*p)) {
            return Err("invalid_participating_volume: entire world volume must be strictly on camera-facing side of frozen photo terminal".into());
        }
        let (clone_bytes, triangles) = shutter_clone_budget(scene, count * shutter.samples)?;
        let memory = pixels
            .checked_mul(std::mem::size_of::<ExposurePixel>() + 16)
            .and_then(|v| v.checked_add(clone_bytes))
            .ok_or("limit_exceeded: participating volume exposure and scene clone memory")?;
        crate::resource_limits::reserve(memory)?;
        // Conservative emission/source-slot bound includes zero-energy
        // animated lights and full reviewed probe quadrature bins.
        shadow_catcher::beams(&scene.lights, &opts.suns, &opts.area_lights, None)?;
        let mut beam_bound = (scene.lights.len() as u64)
            .checked_add(probe_bound)
            .ok_or("limit_exceeded: volume beam count")?;
        for sun in &opts.suns {
            beam_bound = beam_bound
                .checked_add((sun.samples as u64).saturating_sub(1))
                .ok_or("limit_exceeded: volume sun rays")?;
        }
        for area in &opts.area_lights {
            let n = area.samples_per_axis as u64;
            beam_bound = beam_bound
                .checked_add(n.checked_mul(n).ok_or("limit_exceeded: volume area rays")?)
                .ok_or("limit_exceeded: volume area rays")?;
        }
        let mut frames = Vec::with_capacity(count);
        for i in 0..count {
            let frame = first + i as i64;
            let center_seconds = RegisteredShutter::time(frame, rate);
            let camera_at_center =
                animate::sample_context(scene, animation, center_seconds)?.camera;
            if !plane.strictly_front(camera_at_center.eye) {
                return Err(
                    "invalid_participating_volume: camera must face known photo terminal".into(),
                );
            }
            for p in grid.corners() {
                if camera_at_center.view(p)?[2] <= camera_at_center.near {
                    return Err("invalid_participating_volume: whole medium must lie beyond frozen camera near plane; no clipped/inside volume camera".into());
                }
            }
            let tap_times_seconds = shutter.taps(frame, rate)?;
            frames.push(VolumeFramePlan {
                frame,
                center_seconds,
                camera_at_center,
                tap_times_seconds,
                planned_camera_intervals: 0,
                planned_camera_grid_work: 0,
            });
        }
        let samples_per_pixel = (opts.pixel_grid * opts.pixel_grid * shutter.samples) as u64;
        Ok(Self {
            original: scene,
            animation,
            opts,
            grid,
            plane,
            holdout,
            has_virtual,
            sampled: scene.clone(),
            w,
            h,
            frames,
            next: 0,
            samples_per_pixel,
            compiled_triangle_samples: triangles,
            primary,
            beam_bound,
            planned_rays: 0,
            planned_grid_work: 0,
            remaining_grid_work: 0,
            preflight_grid_work: 0,
            geom_work: MAX_TRAVERSAL,
            actual_rays: 0,
            admitted: false,
        })
    }

    /// Pre-count complete occupied camera voxel intervals and grid work on
    /// the actual frozen spatial lattice. Geometry may only truncate these
    /// intervals. Whole-shot secondary sample and light optical-work
    /// bounds are then known before any photo EXR payload or HDR decode.
    pub(crate) fn admit_camera_lattice(
        &mut self,
        lens: Option<&CalibratedGrid>,
    ) -> Result<(), String> {
        if self.admitted {
            return Err("internal: volume camera admission already performed".into());
        }
        let mut total_intervals = 0u64;
        let mut total_camera_work = 0u64;
        let mut preflight = 0u64;
        let limit = MAX_GRID_WORK.min(
            crate::resource_limits::current()
                .max_samples
                .saturating_mul(4),
        );
        let g = self.opts.pixel_grid;
        for f in &mut self.frames {
            let camera = CameraRays::new(&f.camera_at_center, self.w, self.h)?;
            let mut intervals = 0u64;
            let mut work = 0u64;
            for y in 0..self.h {
                crate::guard::check();
                for x in 0..self.w {
                    for v in 0..g {
                        for u in 0..g {
                            let d = sample_dir(&camera, lens, g, x, y, u, v);
                            let norm = d[0].hypot(d[1]).hypot(d[2]);
                            let dir = unit(d)?;
                            let s = self.grid.segments(
                                camera.origin,
                                dir,
                                camera.near * norm,
                                4e9 * norm,
                            )?;
                            work = work
                                .checked_add(s.work)
                                .ok_or("limit_exceeded: volume camera grid work")?;
                            let nonzero = s.rows().iter().filter(|r| r.density > 0.).count() as u64;
                            intervals = intervals
                                .checked_add(nonzero)
                                .ok_or("limit_exceeded: volume camera interval count")?;
                            if nonzero > 0 {
                                let (t,_)=self.plane.hit_depth(camera.origin,d,camera.near)
                                .ok_or("invalid_participating_volume: occupied camera volume ray has no declared frozen photo terminal")?;
                                let last = s
                                    .rows()
                                    .last()
                                    .ok_or("internal: volume camera interval list")?
                                    .b;
                                if t * norm < last {
                                    return Err("invalid_participating_volume: frozen photo terminal does not lie behind full camera volume segment".into());
                                }
                            }
                            if work.checked_add(preflight).is_none_or(|v| v > limit) {
                                return Err(
                                    "limit_exceeded: preflight frozen camera volume traversal"
                                        .into(),
                                );
                            }
                        }
                    }
                }
            }
            preflight = preflight
                .checked_add(work)
                .ok_or("limit_exceeded: volume preflight grid work")?;
            let taps = f.tap_times_seconds.len() as u64;
            f.planned_camera_intervals = intervals
                .checked_mul(taps)
                .ok_or("limit_exceeded: volume occupied intervals per exposure")?;
            f.planned_camera_grid_work = work
                .checked_mul(taps)
                .ok_or("limit_exceeded: volume grid work per exposure")?;
            total_intervals = total_intervals
                .checked_add(f.planned_camera_intervals)
                .ok_or("limit_exceeded: volume shot intervals")?;
            total_camera_work = total_camera_work
                .checked_add(f.planned_camera_grid_work)
                .ok_or("limit_exceeded: volume shot grid work")?;
        }
        let quadrature = if self.grid.scattering() && self.beam_bound > 0 {
            total_intervals
                .checked_mul(3 * self.grid.desc.quadrature_samples as u64)
                .ok_or("limit_exceeded: volume quadrature samples")?
        } else {
            0
        };
        let scatter = quadrature
            .checked_mul(self.beam_bound)
            .ok_or("limit_exceeded: volume scattering source segments")?;
        let surface = if self.has_virtual {
            self.primary
                .checked_mul(self.beam_bound)
                .ok_or("limit_exceeded: volume surface light segments")?
        } else {
            0
        };
        let light = scatter
            .checked_add(surface)
            .ok_or("limit_exceeded: volume combined optical light segments")?;
        self.planned_rays = self
            .primary
            .checked_mul(2)
            .and_then(|v| v.checked_add(light))
            .ok_or("limit_exceeded: volume actual geometry ray envelope")?;
        admit_total_rays(self.planned_rays)?;
        self.planned_grid_work = light
            .checked_mul(self.grid.max_ray_work)
            .and_then(|v| v.checked_add(preflight))
            .and_then(|v| v.checked_add(total_camera_work))
            .and_then(|v| v.checked_add(quadrature))
            .filter(|v| *v <= limit)
            .ok_or("limit_exceeded: whole-shot volume voxel and per-quadrature work")?;
        self.preflight_grid_work = preflight;
        self.remaining_grid_work = self.planned_grid_work - preflight;
        self.admitted = true;
        Ok(())
    }
    pub(crate) fn frames(&self) -> &[VolumeFramePlan] {
        &self.frames
    }
    pub(crate) fn planned_rays(&self) -> u64 {
        self.planned_rays
    }
    pub(crate) fn planned_grid_work(&self) -> u64 {
        self.planned_grid_work
    }
    pub(crate) fn actual_grid_work(&self) -> u64 {
        self.planned_grid_work - self.remaining_grid_work
    }
    pub(crate) fn preflight_grid_work(&self) -> u64 {
        self.preflight_grid_work
    }
    pub(crate) fn traversal_work(&self) -> u64 {
        MAX_TRAVERSAL - self.geom_work
    }
    pub(crate) fn actual_rays(&self) -> u64 {
        self.actual_rays
    }
    pub(crate) fn samples_per_pixel(&self) -> u64 {
        self.samples_per_pixel
    }
    pub(crate) fn compiled_triangle_samples(&self) -> u64 {
        self.compiled_triangle_samples
    }

    pub(crate) fn render_next(
        &mut self,
        frame: i64,
        mut plate: Frame,
        lens: Option<&CalibratedGrid>,
        env: Option<&Prepared>,
    ) -> Result<(Frame, VolumeStats), String> {
        let f = self
            .frames
            .get(self.next)
            .filter(|r| r.frame == frame && self.admitted)
            .cloned()
            .ok_or("internal: unadmitted/out-of-order volume frame")?;
        if (plate.w, plate.h) != (self.w, self.h) {
            return Err("invalid_participating_volume: source raster changed".into());
        }
        super::validate_plate(&plate)?;
        let pixels = checked_pixels(self.w, self.h)?;
        let mut accum = Vec::new();
        accum
            .try_reserve_exact(pixels)
            .map_err(|e| format!("participating volume exposure allocation: {e}"))?;
        accum.resize(pixels, ExposurePixel::default());
        let camera = CameraRays::new(&f.camera_at_center, self.w, self.h)?;
        let g = self.opts.pixel_grid;
        let textures = TextureSet::prepare(&[], 0)?;
        let mut stats = VolumeStats::default();
        let mut beauty = Stats::default();
        let g_before = self.geom_work;
        let v_before = self.remaining_grid_work;
        let mut actual_primary_queries = 0u64;
        for t in &f.tap_times_seconds {
            crate::guard::check();
            let context = animate::sample_context(self.original, self.animation, *t)?;
            self.sampled.nodes = context.nodes;
            self.sampled.lights = context.lights;
            self.sampled.camera = f.camera_at_center;
            let geometry = Geometry::compile(&self.sampled, &textures, &[])?;
            let direct = shadow_catcher::beams(
                &self.sampled.lights,
                &self.opts.suns,
                &self.opts.area_lights,
                None,
            )?;
            let probe = env.map_or(&[][..], |p| p.beams.as_slice());
            if direct.len() as u64 + probe.len() as u64 > self.beam_bound {
                return Err("internal: volume sampled beam count exceeds plan".into());
            }
            for y in 0..self.h {
                crate::guard::check();
                for x in 0..self.w {
                    let i = y * self.w + x;
                    let base = std::array::from_fn(|j| f64::from(plate.d[i * 4 + j]));
                    for v in 0..g {
                        for u in 0..g {
                            let d = sample_dir(&camera, lens, g, x, y, u, v);
                            let norm = d[0].hypot(d[1]).hypot(d[2]);
                            let dir = unit(d)?;
                            let ray = Ray {
                                origin: camera.origin,
                                direction: d,
                                t_min: camera.near,
                                t_max: 4e9,
                            };
                            stats.primary_subsamples += 1;
                            let plane = self.plane.hit_depth(ray.origin, d, camera.near);
                            let mut real = None;
                            let mut virtual_hit = None;
                            if let Some(geometry) = &geometry {
                                actual_primary_queries += 2;
                                real = geometry.index.closest(&ray, &mut self.geom_work, |id| {
                                    self.holdout[geometry.triangles[id].surface]
                                })?;
                                virtual_hit =
                                    geometry.index.closest(&ray, &mut self.geom_work, |id| {
                                        let face = &geometry.triangles[id];
                                        !self.holdout[face.surface]
                                            && (geometry.surfaces[face.surface].double_sided
                                                || dot(face.geometric, ray.direction) < 0.)
                                    })?;
                            }
                            let plane_depth = plane.map_or(ray.t_max, |(z, _)| z);
                            let real_depth = real.as_ref().map_or(ray.t_max, |r| r.t);
                            let terminal = virtual_hit
                                .as_ref()
                                .map_or(ray.t_max, |r| r.t)
                                .min(real_depth)
                                .min(plane_depth);
                            let virtual_visible = virtual_hit
                                .as_ref()
                                .is_some_and(|h| h.t < plane_depth && h.t < real_depth);
                            let rgb = if virtual_visible {
                                stats.virtual_primary_subsamples += 1;
                                let geo = geometry
                                    .as_ref()
                                    .ok_or("internal: missing volume virtual geometry")?;
                                let p = geo.surface(
                                    virtual_hit.as_ref().unwrap(),
                                    &ray,
                                    [[0.; 3]; 2],
                                    g,
                                    &textures,
                                )?;
                                if p.textured {
                                    return Err("internal: volume virtual textured geometry escaped admission".into());
                                }
                                super::super::shade_with_transmission(
                                    &p,
                                    geo,
                                    &direct,
                                    probe,
                                    &MeshLights::default(),
                                    [0.; 3],
                                    &mut beauty,
                                    &mut self.geom_work,
                                    |r, work, skip| {
                                        stats.virtual_surface_light_rays += 1;
                                        if geo.index.blocked_except(r, work, Some(skip))? {
                                            stats.virtual_surface_blocked_rays += 1;
                                            Ok(None)
                                        } else {
                                            Ok(Some(light_transmittance(
                                                &self.grid,
                                                r,
                                                &mut self.remaining_grid_work,
                                            )?))
                                        }
                                    },
                                )?
                            } else {
                                if real.is_some() && real_depth <= plane_depth {
                                    stats.real_holdout_subsamples += 1;
                                } else if plane.is_some() {
                                    stats.photo_terminal_subsamples += 1;
                                }
                                base
                            };
                            let (tr, add) = integrate_camera(
                                &self.grid,
                                geometry.as_ref(),
                                camera.origin,
                                dir,
                                camera.near * norm,
                                terminal * norm,
                                &direct,
                                probe,
                                &mut self.remaining_grid_work,
                                &mut self.geom_work,
                                &mut stats,
                            )?;
                            for j in 0..3 {
                                let optical = tr[j] * rgb[j] + add[j];
                                accum[i].rgb[j] += optical;
                                accum[i].untouched[j] &=
                                    !virtual_visible && tr[j] == 1. && add[j] == 0.;
                            }
                        }
                    }
                }
            }
        }
        stats.actual_grid_work = v_before - self.remaining_grid_work;
        stats.actual_traversal_work = g_before - self.geom_work;
        let max_scatter_points = f
            .planned_camera_intervals
            .checked_mul(3 * self.grid.desc.quadrature_samples as u64)
            .ok_or("internal: volume frame quadrature envelope")?;
        let actual_rays =
            actual_primary_queries + stats.scattering_light_rays + stats.virtual_surface_light_rays;
        self.actual_rays = self
            .actual_rays
            .checked_add(actual_rays)
            .ok_or("limit_exceeded: actual volume optical rays")?;
        if self.actual_rays > self.planned_rays {
            return Err("internal: actual volume shot rays exceed admitted envelope".into());
        }
        let per_frame_primary = pixels as u64 * self.samples_per_pixel;
        let expected = per_frame_primary * 2
            + (max_scatter_points
                + if self.has_virtual {
                    per_frame_primary
                } else {
                    0
                })
                * self.beam_bound;
        if stats.primary_subsamples != per_frame_primary
            || stats.occupied_volume_intervals > f.planned_camera_intervals
            || stats.scattering_quadrature_points > max_scatter_points
            || actual_rays > expected
            || stats.virtual_surface_light_rays != beauty.shadow_rays
        {
            return Err(
                "internal: actual participating volume samples exceed conservative shot envelope"
                    .into(),
            );
        }
        for (i, (p, a)) in plate.d.chunks_exact_mut(4).zip(accum).enumerate() {
            if i % 65536 == 0 {
                crate::guard::check();
            }
            let mut same = true;
            for j in 0..3 {
                if a.untouched[j] {
                    continue;
                }
                let rgb = (a.rgb[j] / self.samples_per_pixel as f64) as f32;
                if !rgb.is_finite() {
                    return Err(
                        "invalid_participating_volume: resolved scene-linear RGB overflow".into(),
                    );
                }
                same &= rgb.to_bits() == p[j].to_bits();
                p[j] = rgb;
            }
            if same {
                stats.unchanged_original_pixels += 1;
            } else {
                stats.changed_pixels += 1;
            }
        }
        self.next += 1;
        Ok((plate, stats))
    }
}
fn sample_dir(
    camera: &CameraRays,
    lens: Option<&CalibratedGrid>,
    grid: usize,
    x: usize,
    y: usize,
    u: usize,
    v: usize,
) -> V3 {
    match lens.and_then(|l| l.at(x, y, u, v)) {
        Some(s) => camera.calibrated(s.xy, s.differential).0,
        None => camera.direction(
            x as f64 + (u as f64 + 0.5) / grid as f64,
            y as f64 + (v as f64 + 0.5) / grid as f64,
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn volume() -> ParticipatingVolume {
        ParticipatingVolume {
            bounds_min: [0.; 3],
            bounds_max: [2., 4., 4.],
            dimensions: [2, 2, 2],
            density: (0..8).map(|i| i as f32).collect(),
            extinction_per_density_unit: [0.4, 0.8, 1.2],
            scattering_albedo_rgb: [0.5; 3],
            emission_per_density_unit: [0.1; 3],
            phase_g: 0.3,
            quadrature_samples: 4,
        }
    }
    #[test]
    fn anisotropic_voxel_crossings_and_simultaneous_corner_events() {
        let desc = volume();
        let g = Grid::prepare(&desc).unwrap();
        let s = g
            .segments([-1., -2., -2.], [1. / 3., 2. / 3., 2. / 3.], 0., 20.)
            .unwrap();
        assert!((density_integral(&s) - 21.).abs() < 1e-12);
        assert_eq!(s.len, 2);
        let parallel = g.segments([-1., 2., 0.], [1., 0., 0.], 0., 10.).unwrap();
        assert_eq!(density_integral(&parallel), 5.);
        let reverse = g.segments([3., 2., 0.], [-1., 0., 0.], 0., 10.).unwrap();
        assert_eq!(density_integral(&reverse), 5.);
        assert_eq!(parallel.rows()[0].density, 2.);
        assert_eq!(reverse.rows()[0].density, 3.);
        let outside = g.segments([-1., 4., 0.], [1., 0., 0.], 0., 10.).unwrap();
        assert_eq!(outside.len, 0);
    }

    #[test]
    fn optical_quantile_quadrature_and_exact_emission_limits() {
        for n in [2, 4, 8, 16] {
            let q = quadrature(n);
            assert!((q.iter().map(|(_, w)| w).sum::<f64>() - 1.).abs() < 1e-14);
            let tau = 0.7f64;
            let loss = -(-tau).exp_m1();
            let truth = -(-2. * tau).exp_m1() / 2.;
            let front = loss
                * q.iter()
                    .map(|(u, w)| w * (-tau * optical_distance(*u, 1., tau, loss)).exp())
                    .sum::<f64>();
            assert!((front - truth).abs() < 1e-14);
            for (u, _) in q {
                let s = optical_distance(*u, 3., 1e6, 1.);
                assert!(s.is_finite() && s >= 0. && s <= 3.);
            }
        }
        assert_eq!(emission_integral(2., 0.5, 3., 0., 0.), 3.);
        let mut d = volume();
        d.density.fill(0.);
        let g = Grid::prepare(&d).unwrap();
        let mut work = 100;
        let r = Ray {
            origin: [-1., 2., 0.],
            direction: [1., 0., 0.],
            t_min: 0.,
            t_max: 10.,
        };
        assert_eq!(light_transmittance(&g, &r, &mut work).unwrap(), [1.; 3]);
    }
}
