//! Positive finite-volume discrete-ordinate stationary RGB multiple scattering.
//! The known incoming boundary and the immutable photographed camera terminal
//! have deliberately separate roles. No surface coupling or continuum error
//! claim is implied by the certified exact represented linear system.
use super::*;

const MAX_CELLS: usize = 4096;
const MAX_UPDATES: u64 = 48_000_000;
const MAX_CAMERA_WORK: u64 = 120_000_000;
const CONTRACT: &str = "frozen_photo_terminal_separate_from_known_incoming_volume_boundary";

fn bad(msg: &str) -> String {
    format!("invalid_multiscatter_volume: {msg}")
}
fn bounded(x: f64, max: f64) -> bool {
    x.is_finite() && (0. ..=max).contains(&x)
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct MultiScatterVolume {
    pub bounds_min: V3,
    pub bounds_max: V3,
    pub dimensions: [usize; 3],
    pub density: Vec<f32>,
    pub extinction_per_density_unit: V3,
    pub scattering_albedo_rgb: V3,
    /// Complete per-cell emission per density unit per unit world length,
    /// x fastest, then y, then z. Positive emission needs positive density.
    pub emission_per_density_unit: Vec<V3>,
    /// Constant incoming radiance on each boundary face. Order -X,+X,-Y,+Y,-Z,+Z.
    pub incoming_face_radiance: [V3; 6],
    pub directions: usize,
    pub max_iterations: usize,
    pub absolute_radiance_tolerance: f64,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct MultiScatterPhotoOptions {
    pub receiver: shadow_catcher::Receiver,
    pub pixel_grid: usize,
    pub photo_terminal_contract: String,
}

fn descriptor(v: &MultiScatterVolume) -> Result<ParticipatingVolume, String> {
    if v.dimensions.iter().any(|n| !(1..=MAX_AXIS).contains(n)) {
        return Err(bad("1..32 bounded world axis dimensions required"));
    }
    let n = v.dimensions.iter().product::<usize>();
    if n > MAX_CELLS
        || n != v.density.len()
        || n != v.emission_per_density_unit.len()
        || v.scattering_albedo_rgb.iter().any(|&x| !bounded(x, 0.85))
        || v.extinction_per_density_unit
            .iter()
            .any(|&x| !bounded(x, 1e4))
        || v.emission_per_density_unit
            .iter()
            .flatten()
            .any(|&x| !bounded(x, 1e6))
        || v.incoming_face_radiance
            .iter()
            .flatten()
            .any(|&x| !bounded(x, 1e6))
        || v.density
            .iter()
            .zip(&v.emission_per_density_unit)
            .any(|(d, e)| *d == 0. && *e != [0.; 3])
        || !matches!(v.directions, 8 | 24 | 48)
        || !(2..=128).contains(&v.max_iterations)
        || !v.absolute_radiance_tolerance.is_finite()
        || !(1e-12..=1e-3).contains(&v.absolute_radiance_tolerance)
    {
        return Err(bad("complete <=4096 cells, RGB nonnegative known sources, isotropic albedo <=.85, 8/24/48 directions, 2..128 iterations, absolute tolerance 1e-12..1e-3 required"));
    }
    crate::resource_limits::reserve(
        n.checked_mul(8)
            .ok_or("limit_exceeded: volume density copy")?,
    )?;
    Ok(ParticipatingVolume {
        bounds_min: v.bounds_min,
        bounds_max: v.bounds_max,
        dimensions: v.dimensions,
        density: v.density.clone(),
        extinction_per_density_unit: v.extinction_per_density_unit,
        scattering_albedo_rgb: v.scattering_albedo_rgb,
        emission_per_density_unit: [0.; 3],
        phase_g: 0.,
        quadrature_samples: 2,
    })
}
pub(crate) fn multiscatter_grid_descriptor(
    v: &MultiScatterVolume,
) -> Result<ParticipatingVolume, String> {
    descriptor(v)
}

fn directions(n: usize) -> Vec<V3> {
    // Cube-symmetric equal-probability ordinates: exact rational 1/N weights,
    // no rounded weight sum. Each direction is unit to represented F64 precision.
    let patterns: &[[f64; 3]] = match n {
        8 => &[[1., 1., 1.]],
        24 => &[[3., 1., 1.], [1., 3., 1.], [1., 1., 3.]],
        48 => &[
            [1., 2., 3.],
            [1., 3., 2.],
            [2., 1., 3.],
            [2., 3., 1.],
            [3., 1., 2.],
            [3., 2., 1.],
        ],
        _ => unreachable!("validated directions"),
    };
    let mut out = Vec::with_capacity(n);
    for p in patterns {
        let len = p.iter().map(|x| x * x).sum::<f64>().sqrt();
        for b in 0..8 {
            out.push(std::array::from_fn(|j| {
                p[j] / len * if b & (1 << j) == 0 { 1. } else { -1. }
            }));
        }
    }
    out
}
// Nonnegative exact-real arithmetic over represented F64 coefficients, with
// outward rounding after each operation. Zero operations remain exact. This
// is separate from any claim of continuous/angular approximation accuracy.
fn au(a: f64, b: f64) -> f64 {
    if a == 0. {
        b
    } else if b == 0. {
        a
    } else {
        (a + b).next_up()
    }
}
fn ad(a: f64, b: f64) -> f64 {
    if a == 0. {
        b
    } else if b == 0. {
        a
    } else {
        (a + b).next_down().max(0.)
    }
}
fn mu(a: f64, b: f64) -> f64 {
    if a == 0. || b == 0. {
        0.
    } else {
        (a * b).next_up()
    }
}
fn md(a: f64, b: f64) -> f64 {
    if a == 0. || b == 0. {
        0.
    } else {
        (a * b).next_down().max(0.)
    }
}
fn du(a: f64, b: f64) -> f64 {
    if a == 0. {
        0.
    } else {
        (a / b).next_up()
    }
}
fn dd(a: f64, b: f64) -> f64 {
    if a == 0. {
        0.
    } else {
        (a / b).next_down().max(0.)
    }
}
fn su(a: f64, b: f64) -> f64 {
    if a <= b {
        0.
    } else {
        (a - b).next_up()
    }
}
fn sd(a: f64, b: f64) -> f64 {
    if a <= b {
        0.
    } else {
        (a - b).next_down().max(0.)
    }
}
#[derive(Clone, Copy, Debug, Default, Serialize)]
struct Bounds {
    lo: f64,
    hi: f64,
}
impl Bounds {
    fn point(x: f64) -> Self {
        Self { lo: x, hi: x }
    }
    fn add(self, o: Self) -> Self {
        Self {
            lo: ad(self.lo, o.lo),
            hi: au(self.hi, o.hi),
        }
    }
    fn mul(self, o: Self) -> Self {
        Self {
            lo: md(self.lo, o.lo),
            hi: mu(self.hi, o.hi),
        }
    }
    fn div(self, o: Self) -> Self {
        Self {
            lo: dd(self.lo, o.hi),
            hi: du(self.hi, o.lo),
        }
    }
    fn enlarge(self, r: f64) -> Self {
        Self {
            lo: sd(self.lo, r),
            hi: au(self.hi, r),
        }
    }
    fn mid(self) -> f64 {
        self.lo + (self.hi - self.lo) * 0.5
    }
    fn residual(self, x: f64) -> f64 {
        su(self.hi, x).max(su(x, self.lo))
    }
    fn distance(self, o: Self) -> f64 {
        su(self.hi, o.lo).max(su(o.hi, self.lo))
    }
    fn valid(self) -> bool {
        self.lo.is_finite() && self.hi.is_finite() && self.lo >= 0. && self.lo <= self.hi
    }
}

#[derive(Clone, Copy, Debug, Serialize)]
struct Cell {
    volume: f64,
    face_areas: V3,
    extinction: V3,
    scattering: V3,
    emission: V3,
    extinction_volume: V3,
    scattering_volume: V3,
    emission_volume: V3,
}
#[derive(Debug, Serialize)]
struct Energy {
    incoming: [Bounds; 3],
    emitted: [Bounds; 3],
    absorbed: [Bounds; 3],
    escaped: [Bounds; 3],
    balance_absolute_upper_rgb: V3,
}
#[derive(Debug, Serialize)]
pub(crate) struct MultiScatterReceipt {
    directions: Vec<V3>,
    /// Coefficients are finite, represented F64 physical volume/area terms.
    cells: Vec<Cell>,
    unscattered_mean_rgb: Vec<V3>,
    mean_radiance_rgb: Vec<V3>,
    iterations: usize,
    contraction_q_upper_rgb: V3,
    residual_upper_rgb: V3,
    mean_absolute_error_upper_rgb: V3,
    energy: Energy,
    planned_directional_channel_updates: u64,
    actual_directional_channel_updates: u64,
}
fn cost(v: &MultiScatterVolume) -> Result<u64, String> {
    (v.density.len() as u64)
        .checked_mul(v.directions as u64)
        .and_then(|x| x.checked_mul(3 * v.max_iterations as u64))
        .filter(|&x| x <= MAX_UPDATES.min(crate::resource_limits::current().max_samples))
        .ok_or("limit_exceeded: represented multiple-scattering directional cell updates".into())
}
fn cells(v: &MultiScatterVolume, g: &Grid) -> Result<Vec<Cell>, String> {
    let [nx, ny, nz] = v.dimensions;
    let mut out = Vec::with_capacity(v.density.len());
    for z in 0..nz {
        for y in 0..ny {
            for x in 0..nx {
                let i = (z * ny + y) * nx + x;
                let pos = [x, y, z];
                let widths: V3 =
                    std::array::from_fn(|j| g.planes[j][pos[j] + 1] - g.planes[j][pos[j]]);
                // Strictly bounded conditioning avoids subnormal geometric face and
                // volume coefficients and establishes nonzero sweep denominators.
                if widths
                    .iter()
                    .any(|&w| !w.is_finite() || !(1e-9..=1e9).contains(&w))
                {
                    return Err(bad(
                        "represented voxel widths must be between 1e-9 and 1e9 world units",
                    ));
                }
                let face_areas = [
                    widths[1] * widths[2],
                    widths[0] * widths[2],
                    widths[0] * widths[1],
                ];
                let volume = widths[0] * face_areas[0];
                let rho = f64::from(v.density[i]);
                let extinction = v.extinction_per_density_unit.map(|k| k * rho);
                let scattering =
                    std::array::from_fn(|c| extinction[c] * v.scattering_albedo_rgb[c]);
                let emission = v.emission_per_density_unit[i].map(|e| e * rho);
                let extinction_volume = extinction.map(|q| q * volume);
                let scattering_volume = scattering.map(|q| q * volume);
                let emission_volume = emission.map(|q| q * volume);
                for (physical, weighted) in [
                    (extinction, extinction_volume),
                    (scattering, scattering_volume),
                    (emission, emission_volume),
                ] {
                    if physical
                        .iter()
                        .zip(weighted)
                        .any(|(&p, w)| !p.is_finite() || !w.is_finite() || (p > 0. && w == 0.))
                    {
                        return Err(bad("nonrepresentable physical volume coefficient"));
                    }
                }
                // A positive authored coefficient must not disappear into an
                // underflowed zero during construction of the actual equation.
                for c in 0..3 {
                    if rho > 0.
                        && ((v.extinction_per_density_unit[c] > 0. && extinction[c] == 0.)
                            || (extinction[c] > 0.
                                && v.scattering_albedo_rgb[c] > 0.
                                && scattering[c] == 0.)
                            || (v.emission_per_density_unit[i][c] > 0. && emission[c] == 0.))
                    {
                        return Err(bad("underflowed optical or source coefficient"));
                    }
                }
                out.push(Cell {
                    volume,
                    face_areas,
                    extinction,
                    scattering,
                    emission,
                    extinction_volume,
                    scattering_volume,
                    emission_volume,
                });
            }
        }
    }
    Ok(out)
}
struct Sweep {
    mean: Vec<[Bounds; 3]>,
    incoming: [Bounds; 3],
    outgoing: [Bounds; 3],
    outgoing_flux: Bounds,
}
fn sweep(v: &MultiScatterVolume, cells: &[Cell], dirs: &[V3], j: &[V3]) -> Result<Sweep, String> {
    let n = cells.len();
    let mut mean = vec![[Bounds::default(); 3]; n];
    let mut intensity = vec![[Bounds::default(); 3]; n];
    let mut incoming = [Bounds::default(); 3];
    let mut outgoing = [Bounds::default(); 3];
    let mut outgoing_flux = Bounds::default();
    let [nx, ny, nz] = v.dimensions;
    let stride = [1, nx, nx * ny];
    for d in dirs {
        crate::guard::check();
        let asc = d.map(|x| x > 0.);
        for iz in 0..nz {
            for iy in 0..ny {
                for ix in 0..nx {
                    let xyz0 = [ix, iy, iz];
                    let xyz: [usize; 3] = std::array::from_fn(|k| {
                        if asc[k] {
                            xyz0[k]
                        } else {
                            v.dimensions[k] - 1 - xyz0[k]
                        }
                    });
                    let i = (xyz[2] * ny + xyz[1]) * nx + xyz[0];
                    let cell = cells[i];
                    // Adjacent cells share exactly the same represented transverse
                    // face area and directional flux coefficient, not approximated
                    // cell-width reciprocals which could lose discrete conservation.
                    let face: V3 = std::array::from_fn(|a| cell.face_areas[a] * d[a].abs());
                    let mut up = [[Bounds::default(); 3]; 3];
                    let mut exit = [false; 3];
                    let mut denominator = Bounds::default();
                    for a in 0..3 {
                        let f = Bounds::point(face[a]);
                        denominator = denominator.add(f);
                        let first = if asc[a] {
                            xyz[a] == 0
                        } else {
                            xyz[a] + 1 == v.dimensions[a]
                        };
                        exit[a] = if asc[a] {
                            xyz[a] + 1 == v.dimensions[a]
                        } else {
                            xyz[a] == 0
                        };
                        if first {
                            let face_index = 2 * a + usize::from(!asc[a]);
                            up[a] = v.incoming_face_radiance[face_index].map(Bounds::point);
                            for c in 0..3 {
                                incoming[c] = incoming[c].add(f.mul(up[a][c]));
                            }
                        } else {
                            let k = if asc[a] { i - stride[a] } else { i + stride[a] };
                            up[a] = intensity[k];
                        }
                        if exit[a] {
                            outgoing_flux = outgoing_flux.add(f);
                        }
                    }
                    for c in 0..3 {
                        let mut rhs = Bounds::point(cell.emission_volume[c]).add(
                            Bounds::point(cell.scattering_volume[c]).mul(Bounds::point(j[i][c])),
                        );
                        for a in 0..3 {
                            rhs = rhs.add(Bounds::point(face[a]).mul(up[a][c]));
                        }
                        let denom = denominator.add(Bounds::point(cell.extinction_volume[c]));
                        let value = rhs.div(denom);
                        if !value.valid() || denom.lo <= 0. {
                            return Err(bad("nonfinite or unconditioned ordinate sweep"));
                        }
                        intensity[i][c] = value;
                        mean[i][c] = mean[i][c].add(value);
                        for a in 0..3 {
                            if exit[a] {
                                outgoing[c] = outgoing[c].add(Bounds::point(face[a]).mul(value));
                            }
                        }
                    }
                }
            }
        }
    }
    let divisor = Bounds::point(dirs.len() as f64);
    for row in &mut mean {
        for c in row {
            *c = c.div(divisor);
            if !c.valid() {
                return Err(bad("nonfinite angular mean enclosure"));
            }
        }
    }
    incoming = incoming.map(|x| x.div(divisor));
    outgoing = outgoing.map(|x| x.div(divisor));
    outgoing_flux = outgoing_flux.div(divisor);
    if incoming.iter().chain(&outgoing).any(|x| !x.valid()) || !outgoing_flux.valid() {
        return Err(bad("nonfinite boundary flux enclosure"));
    }
    Ok(Sweep {
        mean,
        incoming,
        outgoing,
        outgoing_flux,
    })
}
fn solve(v: &MultiScatterVolume, g: &Grid, planned: u64) -> Result<MultiScatterReceipt, String> {
    let n = v.density.len();
    // Cells, directional scratch, angular enclosure, current and direct mean,
    // receipt and conservative serializer overhead (no all-ordinate tensor).
    crate::resource_limits::reserve(
        n.checked_mul(4096)
            .ok_or("limit_exceeded: multiscatter solve memory")?,
    )?;
    let cells = cells(v, g)?;
    let dirs = directions(v.directions);
    let mut q: V3 = [0.; 3];
    for cell in &cells {
        for c in 0..3 {
            let e = cell.extinction_volume[c];
            let s = cell.scattering_volume[c];
            if s > e || (e == 0. && s != 0.) {
                return Err(bad("nonphysical discrete absorption coefficient"));
            }
            if e > 0. {
                q[c] = q[c].max(du(s, e));
            }
        }
    }
    if q.iter().any(|&x| !bounded(x, 0.86)) {
        return Err(bad("no strict certified represented transport contraction"));
    }
    // For uniform scalar input perturbation delta and zero incoming
    // perturbation, sweep induction gives each ordinate <= q*delta.
    // Exact rational equal average has the same bound. Banach then yields
    // |J*-Jhat|_inf <= outward residual/(1-q).
    let mut current = vec![[0.; 3]; n];
    let mut direct = Vec::new();
    for iteration in 1..=v.max_iterations {
        let bounds = sweep(v, &cells, &dirs, &current)?;
        if iteration == 1 {
            direct = bounds.mean.iter().map(|x| x.map(Bounds::mid)).collect();
        }
        let mut residual: V3 = [0.; 3];
        for (a, b) in bounds.mean.iter().zip(&current) {
            for c in 0..3 {
                residual[c] = residual[c].max(a[c].residual(b[c]));
            }
        }
        let error: V3 = std::array::from_fn(|c| du(residual[c], sd(1., q[c])));
        if error.iter().any(|x| !x.is_finite()) {
            return Err(bad("nonfinite fixed-point error certificate"));
        }
        if error.iter().all(|&x| x <= v.absolute_radiance_tolerance) {
            let mut emitted = [Bounds::default(); 3];
            let mut absorbed = [Bounds::default(); 3];
            for (cell, mean) in cells.iter().zip(&current) {
                for c in 0..3 {
                    let absorption = Bounds {
                        lo: sd(cell.extinction_volume[c], cell.scattering_volume[c]),
                        hi: su(cell.extinction_volume[c], cell.scattering_volume[c]),
                    };
                    emitted[c] = emitted[c].add(Bounds::point(cell.emission_volume[c]));
                    absorbed[c] =
                        absorbed[c].add(absorption.mul(Bounds::point(mean[c]).enlarge(error[c])));
                }
            }
            // Exact I* differs from I(Jhat) by at most q*error. Sum outgoing
            // directional flux times that same bound; all internal faces
            // cancel identically in the exact represented system.
            let escaped: [Bounds; 3] = std::array::from_fn(|c| {
                bounds.outgoing[c].enlarge(mu(bounds.outgoing_flux.hi, mu(q[c], error[c])))
            });
            let mut balance: V3 = [0.; 3];
            for c in 0..3 {
                let input = emitted[c].add(bounds.incoming[c]);
                let output = absorbed[c].add(escaped[c]);
                if !input.valid() || !output.valid() || input.lo > output.hi || output.lo > input.hi
                {
                    return Err(bad(
                        "failed represented discrete energy conservation enclosure",
                    ));
                }
                balance[c] = input.distance(output);
                if !balance[c].is_finite() {
                    return Err(bad("nonfinite discrete energy certificate"));
                }
            }
            return Ok(MultiScatterReceipt {
                directions: dirs,
                cells,
                unscattered_mean_rgb: direct,
                mean_radiance_rgb: current,
                iterations: iteration,
                contraction_q_upper_rgb: q,
                residual_upper_rgb: residual,
                mean_absolute_error_upper_rgb: error,
                energy: Energy {
                    incoming: bounds.incoming,
                    emitted,
                    absorbed,
                    escaped,
                    balance_absolute_upper_rgb: balance,
                },
                planned_directional_channel_updates: planned,
                actual_directional_channel_updates: n as u64 * dirs_len(v) * 3 * iteration as u64,
            });
        }
        // Finite midpoint of outward enclosure is only an iterate, never the
        // claimed bound or update certificate. No radiance/energy clipping.
        for (dst, src) in current.iter_mut().zip(bounds.mean) {
            *dst = src.map(Bounds::mid);
        }
    }
    Err("unresolved_multiscatter_volume: requested certified discrete radiance tolerance not reached within admitted iterations".into())
}
fn dirs_len(v: &MultiScatterVolume) -> u64 {
    v.directions as u64
}
pub(crate) fn solve_multiscatter_volume(
    v: &MultiScatterVolume,
) -> Result<MultiScatterReceipt, String> {
    let d = descriptor(v)?;
    let g = Grid::prepare(&d)?;
    let planned = cost(v)?;
    solve(v, &g, planned)
}
#[derive(Clone, Debug, Serialize)]
pub(crate) struct MultiScatterFramePlan {
    frame: i64,
    center_seconds: f64,
    camera_at_center: Camera,
}
#[derive(Default, Debug, Serialize)]
pub(crate) struct MultiScatterFrameStats {
    primary_subsamples: u64,
    occupied_subsamples: u64,
    occupied_intervals: u64,
    camera_grid_work: u64,
    camera_transport_channel_updates: u64,
    unchanged_original_pixels: usize,
    unchanged_original_channel_words: usize,
    changed_pixels: usize,
    max_camera_optical_depth_rgb: V3,
    max_camera_scattered_rgb: V3,
}
pub(crate) struct RegisteredMultiScatterRunner<'a> {
    grid: Grid<'a>,
    solved: MultiScatterReceipt,
    plane: shadow_catcher::Plane,
    width: usize,
    height: usize,
    pixel_grid: usize,
    frames: Vec<MultiScatterFramePlan>,
    next: usize,
    planned_camera_work: u64,
    planned_transport_updates: u64,
    actual_camera_work: u64,
    actual_transport_updates: u64,
    admitted: bool,
}
impl<'a> RegisteredMultiScatterRunner<'a> {
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn prepare(
        scene: &Scene,
        animation: &Animation,
        opts: &MultiScatterPhotoOptions,
        volume: &MultiScatterVolume,
        desc: &'a ParticipatingVolume,
        w: usize,
        h: usize,
        first: i64,
        count: usize,
        rate: (i64, i64),
        shutter: RegisteredShutter,
    ) -> Result<Self, String> {
        shutter.validate()?;
        if !scene.sources.is_empty()
            || !scene.nodes.is_empty()
            || !scene.materials.is_empty()
            || !scene.lights.is_empty()
            || !animation.nodes.is_empty()
            || !animation.lights.is_empty()
            || shutter.samples != 1
            || !matches!(opts.pixel_grid, 1 | 2 | 4)
            || opts.photo_terminal_contract != CONTRACT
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
            return Err(bad("static authored medium only, empty native geometry and analytic lights, camera-only exact center animation, canonical clock and known frozen photo terminal required"));
        }
        crate::threed::scene::validate(scene)?;
        validate_shutter_animation(scene, animation)?;
        if (
            desc.bounds_min,
            desc.bounds_max,
            desc.dimensions,
            desc.extinction_per_density_unit,
            desc.scattering_albedo_rgb,
        ) != (
            volume.bounds_min,
            volume.bounds_max,
            volume.dimensions,
            volume.extinction_per_density_unit,
            volume.scattering_albedo_rgb,
        ) || desc.density != volume.density
        {
            return Err("internal: multiscatter camera and solver voxel descriptors differ".into());
        }
        let grid = Grid::prepare(desc)?;
        let plane = shadow_catcher::Plane::new(&opts.receiver)?;
        if grid.corners().iter().any(|&p| !plane.strictly_front(p)) {
            return Err(bad(
                "entire authored medium must be strictly before finite photo terminal",
            ));
        }
        let pixels = checked_pixels(w, h)?;
        let primary = (pixels as u64)
            .checked_mul((count * opts.pixel_grid * opts.pixel_grid) as u64)
            .filter(|&x| x <= 8_388_608)
            .ok_or("limit_exceeded: multiscatter camera subsamples")?;
        let plan = cost(volume)?;
        let planned_camera_work = primary
            .checked_mul(grid.max_ray_work)
            .and_then(|v| v.checked_mul(2))
            .filter(|&v| v <= MAX_CAMERA_WORK)
            .ok_or("limit_exceeded: conservative preflight and rendered camera voxel traversal")?;
        let max_intervals = volume.dimensions.iter().sum::<usize>() as u64;
        let planned_transport_updates = primary
            .checked_mul(max_intervals)
            .and_then(|v| v.checked_mul(3))
            .ok_or("limit_exceeded: multiscatter camera reconstruction updates")?;
        if plan
            .checked_add(planned_camera_work)
            .and_then(|v| v.checked_add(planned_transport_updates))
            .is_none_or(|v| {
                v > crate::resource_limits::current()
                    .max_samples
                    .saturating_mul(2)
            })
        {
            return Err("limit_exceeded: combined multi-scattering and camera work".into());
        }
        crate::resource_limits::reserve(
            pixels
                .checked_mul(16)
                .ok_or("limit_exceeded: multiscatter photo raster bytes")?,
        )?;
        let mut frames = Vec::with_capacity(count);
        for k in 0..count {
            let frame = first + k as i64;
            let center_seconds = RegisteredShutter::time(frame, rate);
            let camera_at_center =
                animate::sample_context(scene, animation, center_seconds)?.camera;
            if camera_at_center
                .eye
                .iter()
                .any(|x| !x.is_finite() || x.abs() > MAX_WORLD)
                || !plane.strictly_front(camera_at_center.eye)
            {
                return Err(bad(
                    "bounded camera on facing side of known photo terminal required",
                ));
            }
            for p in grid.corners() {
                if camera_at_center.view(p)?[2] <= camera_at_center.near {
                    return Err(bad("whole authored medium must lie beyond camera near plane; no internal or clipped camera"));
                }
            }
            frames.push(MultiScatterFramePlan {
                frame,
                center_seconds,
                camera_at_center,
            });
        }
        let solved = solve(volume, &grid, plan)?;
        Ok(Self {
            grid,
            solved,
            plane,
            width: w,
            height: h,
            pixel_grid: opts.pixel_grid,
            frames,
            next: 0,
            planned_camera_work,
            planned_transport_updates,
            actual_camera_work: 0,
            actual_transport_updates: 0,
            admitted: false,
        })
    }
    fn camera_segments(
        &self,
        camera: &CameraRays,
        lens: Option<&CalibratedGrid>,
        x: usize,
        y: usize,
        u: usize,
        v: usize,
    ) -> Result<Segments, String> {
        let d = sample_dir(camera, lens, self.pixel_grid, x, y, u, v);
        let norm = d[0].hypot(d[1]).hypot(d[2]);
        let dir = unit(d)?;
        let s = self
            .grid
            .segments(camera.origin, dir, camera.near * norm, 4e9 * norm)?;
        if s.rows().iter().any(|r| r.density > 0.) {
            let (terminal, _) = self
                .plane
                .hit_depth(camera.origin, d, camera.near)
                .ok_or_else(|| {
                    bad("occupied camera ray lacks finite known photo terminal support")
                })?;
            if terminal * norm
                < s.rows()
                    .last()
                    .ok_or("internal: missing camera volume segment")?
                    .b
            {
                return Err(bad(
                    "finite known photo terminal does not follow entire optical path",
                ));
            }
        }
        Ok(s)
    }
    pub(crate) fn admit_camera_lattice(
        &mut self,
        lens: Option<&CalibratedGrid>,
    ) -> Result<(), String> {
        if self.admitted {
            return Err("internal: multiscatter camera admission repeated".into());
        }
        let mut work = 0u64;
        for f in &self.frames {
            let camera = CameraRays::new(&f.camera_at_center, self.width, self.height)?;
            for y in 0..self.height {
                crate::guard::check();
                for x in 0..self.width {
                    for v in 0..self.pixel_grid {
                        for u in 0..self.pixel_grid {
                            let s = self.camera_segments(&camera, lens, x, y, u, v)?;
                            work = work
                                .checked_add(s.work)
                                .filter(|&v| v <= self.planned_camera_work / 2)
                                .ok_or("internal: exceeded multiscatter camera preflight bound")?;
                        }
                    }
                }
            }
        }
        self.actual_camera_work = work;
        self.admitted = true;
        Ok(())
    }
    pub(crate) fn receipt(&self) -> &MultiScatterReceipt {
        &self.solved
    }
    pub(crate) fn frames(&self) -> &[MultiScatterFramePlan] {
        &self.frames
    }
    pub(crate) fn planned_camera_work(&self) -> u64 {
        self.planned_camera_work
    }
    pub(crate) fn actual_camera_work(&self) -> u64 {
        self.actual_camera_work
    }
    pub(crate) fn planned_transport_updates(&self) -> u64 {
        self.planned_transport_updates
    }
    pub(crate) fn actual_transport_updates(&self) -> u64 {
        self.actual_transport_updates
    }
    pub(crate) fn render_next(
        &mut self,
        frame: i64,
        mut plate: Frame,
        lens: Option<&CalibratedGrid>,
    ) -> Result<(Frame, MultiScatterFrameStats), String> {
        let f = self
            .frames
            .get(self.next)
            .filter(|f| f.frame == frame && self.admitted)
            .ok_or("internal: unadmitted/out-of-order multiscatter frame")?;
        if (plate.w, plate.h) != (self.width, self.height) {
            return Err(bad("reviewed photo raster changed"));
        }
        super::super::validate_plate(&plate)?;
        let camera = CameraRays::new(&f.camera_at_center, self.width, self.height)?;
        let mut stats = MultiScatterFrameStats::default();
        let n = (self.pixel_grid * self.pixel_grid) as f64;
        for y in 0..self.height {
            crate::guard::check();
            for x in 0..self.width {
                let i = (y * self.width + x) * 4;
                let p = &mut plate.d[i..i + 4];
                if p[..3].iter().any(|&r| r < 0.) {
                    return Err(bad(
                        "nonnegative known photographed scene-linear radiance required",
                    ));
                }
                let mut sum: V3 = [0.; 3];
                let mut unchanged = [true; 3];
                for v in 0..self.pixel_grid {
                    for u in 0..self.pixel_grid {
                        let s = self.camera_segments(&camera, lens, x, y, u, v)?;
                        stats.primary_subsamples += 1;
                        stats.camera_grid_work += s.work;
                        let mut tr: V3 = [1.; 3];
                        let mut emit: V3 = [0.; 3];
                        let mut scatter: V3 = [0.; 3];
                        let mut depth: V3 = [0.; 3];
                        let mut occupied = false;
                        for row in s.rows() {
                            if row.density == 0. {
                                continue;
                            }
                            occupied = true;
                            stats.occupied_intervals += 1;
                            stats.camera_transport_channel_updates += 3;
                            let cell = self.solved.cells[row.cell];
                            let mean = self.solved.mean_radiance_rgb[row.cell];
                            let length = row.b - row.a;
                            for c in 0..3 {
                                let tau = cell.extinction[c] * length;
                                if !tau.is_finite() || tau < 0. {
                                    return Err(bad("nonfinite camera optical depth"));
                                }
                                depth[c] += tau;
                                let loss = -(-tau).exp_m1();
                                // sigma_t=0: exact emission length, no scatter. The
                                // ratio is stable even for very thick finite cells.
                                let k = if tau == 0. {
                                    length
                                } else {
                                    length * (loss / tau)
                                };
                                emit[c] += tr[c] * cell.emission[c] * k;
                                scatter[c] += tr[c] * cell.scattering[c] * mean[c] * k;
                                tr[c] *= (-tau).exp();
                            }
                        }
                        if occupied {
                            stats.occupied_subsamples += 1;
                        }
                        for c in 0..3 {
                            stats.max_camera_optical_depth_rgb[c] =
                                stats.max_camera_optical_depth_rgb[c].max(depth[c]);
                            stats.max_camera_scattered_rgb[c] =
                                stats.max_camera_scattered_rgb[c].max(scatter[c]);
                            let added = emit[c] + scatter[c];
                            let val = tr[c] * f64::from(p[c]) + added;
                            if !val.is_finite() || !depth[c].is_finite() || val < 0. {
                                return Err(bad("nonfinite reconstructed camera radiance"));
                            }
                            sum[c] += val;
                            unchanged[c] &= tr[c] == 1. && added == 0.;
                        }
                    }
                }
                let mut same = true;
                for c in 0..3 {
                    if !unchanged[c] {
                        let out = (sum[c] / n) as f32;
                        if !out.is_finite() {
                            return Err(bad("FLOAT32 photo reconstruction overflow"));
                        }
                        if p[c].to_bits() != out.to_bits() {
                            same = false;
                        } else {
                            stats.unchanged_original_channel_words += 1;
                        }
                        p[c] = out;
                    } else {
                        stats.unchanged_original_channel_words += 1;
                    }
                }
                if same {
                    stats.unchanged_original_pixels += 1;
                } else {
                    stats.changed_pixels += 1;
                }
            }
        }
        self.actual_camera_work = self
            .actual_camera_work
            .checked_add(stats.camera_grid_work)
            .filter(|&w| w <= self.planned_camera_work)
            .ok_or("internal: actual multiscatter camera work exceeded admission")?;
        self.actual_transport_updates = self
            .actual_transport_updates
            .checked_add(stats.camera_transport_channel_updates)
            .filter(|&v| v <= self.planned_transport_updates)
            .ok_or("internal: actual camera transport updates exceeded admission")?;
        self.next += 1;
        Ok((plate, stats))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn one() -> MultiScatterVolume {
        MultiScatterVolume {
            bounds_min: [0.; 3],
            bounds_max: [1.; 3],
            dimensions: [1; 3],
            density: vec![1.],
            extinction_per_density_unit: [2.; 3],
            scattering_albedo_rgb: [0.5; 3],
            emission_per_density_unit: vec![[1.; 3]],
            incoming_face_radiance: [[0.; 3]; 6],
            directions: 8,
            max_iterations: 100,
            absolute_radiance_tolerance: 1e-10,
        }
    }
    #[test]
    fn native_multiscatter_one_cell_exact_discrete_and_equilibrium() {
        let mut v = one();
        let s = solve_multiscatter_volume(&v).unwrap();
        let direct = 1. / (2. + 3. / 3f64.sqrt());
        let exact = 1. / (1. + 3. / 3f64.sqrt());
        assert!((s.unscattered_mean_rgb[0][0] - direct).abs() < 1e-15);
        assert!((s.mean_radiance_rgb[0][0] - exact).abs() <= s.mean_absolute_error_upper_rgb[0]);
        assert!(s.mean_radiance_rgb[0][0] > direct);
        v.incoming_face_radiance = [[1.; 3]; 6];
        for directions in [8, 24, 48] {
            v.directions = directions;
            let s = solve_multiscatter_volume(&v).unwrap();
            assert!((s.mean_radiance_rgb[0][0] - 1.).abs() <= s.mean_absolute_error_upper_rgb[0]);
            assert!(s.energy.balance_absolute_upper_rgb[0] < 1e-8);
        }
    }
    #[test]
    fn native_multiscatter_refuses_uncertified_and_unsupported_sources() {
        let mut v = one();
        v.max_iterations = 2;
        assert!(solve_multiscatter_volume(&v)
            .unwrap_err()
            .starts_with("unresolved_multiscatter_volume:"));
        v = one();
        v.scattering_albedo_rgb[0] = 1.;
        assert!(solve_multiscatter_volume(&v).is_err());
        v = one();
        v.density[0] = 0.;
        assert!(solve_multiscatter_volume(&v).is_err());
        v.emission_per_density_unit[0] = [0.; 3];
        let s = solve_multiscatter_volume(&v).unwrap();
        assert_eq!(s.mean_radiance_rgb[0], [0.; 3]);
        assert_eq!(s.mean_absolute_error_upper_rgb, [0.; 3]);
    }
}
