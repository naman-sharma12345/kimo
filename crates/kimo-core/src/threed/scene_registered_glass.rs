//! Certified convex glass transport with a finite, camera-projected
//! photographic radiance screen. Original plate is immutable across every
//! spatial/temporal/optical sample; no hidden photo radiance is invented.
use super::super::{
    admit_total_rays, checked_pixels,
    shadow_catcher::{Plane, Receiver},
    shutter_clone_budget, validate_shutter_animation, CameraRays, Geometry, Glass, Ray, Role,
    Scene, Stats, TextureSet, MAX_TRAVERSAL, V3,
};
use super::{CalibratedGrid, CalibratedLens, ExposurePixel, Frame, RegisteredShutter};
use crate::{
    camera_projection::Camera,
    threed::{
        animate::{self, Animation},
        scene_environment::Prepared,
    },
};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct PhotographicGlass {
    pub ior: f64,
    pub absorption_per_scene_unit: V3,
    pub max_segments: usize,
    pub max_absolute_error: f64,
}
impl PhotographicGlass {
    fn native(self) -> Result<Glass, String> {
        Glass {
            ior: self.ior,
            absorption: self.absorption_per_scene_unit,
            max_segments: self.max_segments,
            max_absolute_error: self.max_absolute_error,
        }
        .validate()
    }
}
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub(crate) enum PhotoEscape {
    ReviewedEnvironment,
    ExplicitBlack,
}
#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ProjectionContract {
    VisibleStaticDiffuseCameraProjection,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct PhotographicGlassOptions {
    pub photo_plane: Receiver,
    pub pixel_grid: usize,
    pub projection_contract: ProjectionContract,
    pub outside_screen: PhotoEscape,
}

// Outward-rounded interval arithmetic for the entire rectangular screen.
// The ideal perspective image of a convex cell with positive depth lies
// in the convex hull of its projected corners. Interval-evaluate the same
// Brown-Conrady polynomial over that bounding rectangle.
#[derive(Clone, Copy)]
struct Interval {
    lo: f64,
    hi: f64,
}
impl Interval {
    fn point(x: f64) -> Self {
        Self { lo: x, hi: x }
    }
    fn band(lo: f64, hi: f64) -> Self {
        Self {
            lo: lo.next_down(),
            hi: hi.next_up(),
        }
    }
    fn plus(self, b: Self) -> Self {
        Self::band(self.lo + b.lo, self.hi + b.hi)
    }
    fn mul(self, b: Self) -> Self {
        let q = [
            self.lo * b.lo,
            self.lo * b.hi,
            self.hi * b.lo,
            self.hi * b.hi,
        ];
        Self::band(
            q.iter().copied().fold(f64::INFINITY, f64::min),
            q.iter().copied().fold(f64::NEG_INFINITY, f64::max),
        )
    }
    fn scale(self, b: f64) -> Self {
        self.mul(Self::point(b))
    }
    fn square(self) -> Self {
        let a = self.lo * self.lo;
        let b = self.hi * self.hi;
        Self::band(
            if self.lo <= 0. && self.hi >= 0. {
                0.
            } else {
                a.min(b)
            },
            a.max(b),
        )
    }
    fn div_positive(self, z: Self) -> Self {
        self.mul(Self::band(1. / z.hi, 1. / z.lo))
    }
    fn union(self, b: Self) -> Self {
        Self {
            lo: self.lo.min(b.lo),
            hi: self.hi.max(b.hi),
        }
    }
    fn finite(self) -> bool {
        self.lo.is_finite() && self.hi.is_finite() && self.lo <= self.hi
    }
}

#[derive(Clone, Copy, Debug, Serialize)]
pub(crate) struct ScreenSupport {
    pub distorted_pixel_bounds: [[f64; 2]; 2],
    pub minimum_camera_depth: f64,
    pub cells: usize,
}
/// Verify every point on the finite screen, not just actual traced
/// exits. This guarantees that EVEN OMITTED low-energy optical paths
/// cannot reach undefined photographed radiance within the screen.
fn certify_screen(
    plane: &Plane,
    camera: &Camera,
    w: usize,
    h: usize,
    lens: Option<CalibratedLens>,
) -> Result<ScreenSupport, String> {
    if !plane.strictly_front(camera.eye) {
        return Err("invalid_photographic_glass: camera must be strictly in front of the authored photo screen".into());
    }
    let mut xb = Interval {
        lo: f64::INFINITY,
        hi: f64::NEG_INFINITY,
    };
    let mut yb = xb;
    let mut min_depth = f64::INFINITY;
    const CELLS: usize = 8;
    for j in 0..CELLS {
        crate::guard::check();
        for i in 0..CELLS {
            let mut x = Interval {
                lo: f64::INFINITY,
                hi: f64::NEG_INFINITY,
            };
            let mut y = x;
            for (u, v) in [(i, j), (i + 1, j), (i, j + 1), (i + 1, j + 1)] {
                let p = plane.screen_point(u as f64 / CELLS as f64, v as f64 / CELLS as f64);
                let q = camera.view(p)?;
                // Headroom for finite world->camera affine arithmetic and
                // plane reconstruction on both vertices and actual hits.
                let scale = 1.
                    + (0..3)
                        .map(|k| p[k].abs() + camera.eye[k].abs())
                        .sum::<f64>();
                let err = 512. * f64::EPSILON * scale;
                let z = Interval::band(q[2] - err, q[2] + err);
                if z.lo <= camera.near || !z.finite() {
                    return Err("invalid_photographic_glass: photo screen not strictly beyond the frozen camera near plane".into());
                }
                min_depth = min_depth.min(z.lo);
                x = x.union(Interval::band(q[0] - err, q[0] + err).div_positive(z));
                y = y.union(Interval::band(q[1] - err, q[1] + err).div_positive(z));
            }
            let (u, v) = if let Some(l) = lens {
                let x2 = x.square();
                let y2 = y.square();
                let r2 = x2.plus(y2);
                if !r2.finite() || r2.hi >= l.certified_radius * l.certified_radius {
                    return Err("invalid_photographic_glass: full photo screen must lie inside certified ideal lens disk".into());
                }
                let s = Interval::point(1.)
                    .plus(r2.scale(l.k1))
                    .plus(r2.square().scale(l.k2));
                let xy = x.mul(y);
                let u = x
                    .mul(s)
                    .plus(xy.scale(2. * l.p1))
                    .plus(x2.scale(3.).plus(y2).scale(l.p2));
                let v = y
                    .mul(s)
                    .plus(x2.plus(y2.scale(3.)).scale(l.p1))
                    .plus(xy.scale(2. * l.p2));
                (
                    u.scale(l.focal_px).plus(Interval::point(l.cx_px)),
                    v.scale(l.focal_px).plus(Interval::point(l.cy_px)),
                )
            } else {
                let f = h as f64 * (camera.focal_length / camera.sensor_height);
                (
                    x.scale(f).plus(Interval::point(w as f64 / 2.)),
                    y.scale(f).plus(Interval::point(h as f64 / 2.)),
                )
            };
            if !u.finite() || !v.finite() {
                return Err(
                    "invalid_photographic_glass: nonfinite continuous photo projection bound"
                        .into(),
                );
            }
            xb = xb.union(u);
            yb = yb.union(v);
        }
    }
    // Strict support with margin. No synthesized border/clamping/wrapping
    // may substitute for a photographed texel.
    const M: f64 = 1e-6;
    if xb.lo < 0.5 + M
        || yb.lo < 0.5 + M
        || xb.hi > w as f64 - 0.5 - M
        || yb.hi > h as f64 - 0.5 - M
    {
        return Err(format!("invalid_photographic_glass: full finite photo screen exceeds original pixel-center sampling support: x=[{},{}], y=[{},{}]",xb.lo,xb.hi,yb.lo,yb.hi));
    }
    Ok(ScreenSupport {
        distorted_pixel_bounds: [[xb.lo, yb.lo], [xb.hi, yb.hi]],
        minimum_camera_depth: min_depth,
        cells: CELLS * CELLS,
    })
}

fn project_point(
    camera: &Camera,
    lens: Option<CalibratedLens>,
    w: usize,
    h: usize,
    p: V3,
) -> Result<[f64; 2], String> {
    let q = camera.view(p)?;
    if !q[2].is_finite() || q[2] <= camera.near {
        return Err(
            "invalid_photographic_glass: optical screen point lies outside matched camera depth"
                .into(),
        );
    }
    let xy = [q[0] / q[2], q[1] / q[2]];
    if let Some(l) = lens {
        l.forward_photo(xy)
    } else {
        let f = h as f64 * (camera.focal_length / camera.sensor_height);
        Ok([w as f64 / 2. + xy[0] * f, h as f64 / 2. + xy[1] * f])
    }
}

fn sample_photo(plate: &Frame, p: [f64; 2]) -> Result<V3, String> {
    let [x, y] = p;
    if !x.is_finite()
        || !y.is_finite()
        || x < 0.5
        || y < 0.5
        || x > plate.w as f64 - 0.5
        || y > plate.h as f64 - 0.5
    {
        return Err(
            "invalid_photographic_glass: exterior photo ray outside original pixel-center support"
                .into(),
        );
    }
    let x = x - 0.5;
    let y = y - 0.5;
    let ix = x.floor() as usize;
    let iy = y.floor() as usize;
    let dx = x - ix as f64;
    let dy = y - iy as f64;
    // Exact terminal center is valid without a second texel; no border
    // extrapolation occurs because its interpolation weight is exactly zero.
    let ix1 = if dx == 0. { ix } else { ix + 1 };
    let iy1 = if dy == 0. { iy } else { iy + 1 };
    if ix1 >= plate.w || iy1 >= plate.h {
        return Err("invalid_photographic_glass: incomplete bilinear photo support".into());
    }
    let get = |a: usize, b: usize, j: usize| f64::from(plate.d[(b * plate.w + a) * 4 + j]);
    // Monotonic convex interpolation: only round-off beyond the two
    // endpoint radiances can be corrected by the interval bound. This
    // preserves the certified maximum even at FLOAT32 HDR extremes.
    let mix = |a: f64, b: f64, t: f64| (a * (1. - t) + b * t).clamp(a.min(b), a.max(b));
    Ok(std::array::from_fn(|j| {
        let a = mix(get(ix, iy, j), get(ix1, iy, j), dx);
        let b = mix(get(ix, iy1, j), get(ix1, iy1, j), dx);
        mix(a, b, dy)
    }))
}

#[derive(Debug, Serialize, Clone)]
pub(crate) struct PhotoGlassFramePlan {
    pub frame: i64,
    pub center_seconds: f64,
    pub camera_at_center: Camera,
    pub tap_times_seconds: Vec<f64>,
    pub screen_support: Option<ScreenSupport>,
}
#[derive(Debug, Serialize, Default)]
pub(crate) struct PhotoGlassStats {
    pub primary_rays: u64,
    pub glass_primary_hits: u64,
    pub internal_segments: u64,
    pub exterior_rays: u64,
    pub total_internal_reflections: u64,
    pub photo_screen_hits: u64,
    pub hdr_escape_rays: u64,
    pub explicit_black_escape_rays: u64,
    pub unbent_photo_checks: u64,
    pub unbent_source_samples: u64,
    pub charged_photo_texels: u64,
    pub max_photo_displacement_px: f64,
    pub max_omitted_absolute_rgb: f64,
    pub max_source_rgb: V3,
    pub unchanged_original_pixels: usize,
    pub changed_pixels: usize,
    pub native_geometry_taps: usize,
    pub actual_traversal_work: u64,
    pub actual_planned_ray_operations: u64,
}
pub(crate) struct PhotographicGlassRunner<'a> {
    original: &'a Scene,
    animation: &'a Animation,
    options: &'a PhotographicGlassOptions,
    glass: Glass,
    plane: Plane,
    sampled: Scene,
    w: usize,
    h: usize,
    frames: Vec<PhotoGlassFramePlan>,
    next: usize,
    work: u64,
    planned_rays: u64,
    planned_photo_texels: u64,
    remaining_photo_texels: u64,
    certificate_work: u64,
    compiled_triangle_samples: u64,
    samples_per_pixel: u64,
}

impl<'a> PhotographicGlassRunner<'a> {
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn prepare(
        scene: &'a Scene,
        animation: &'a Animation,
        opts: &'a PhotographicGlassOptions,
        descriptor: PhotographicGlass,
        w: usize,
        h: usize,
        first: i64,
        count: usize,
        rate: (i64, i64),
        shutter: RegisteredShutter,
        has_environment: bool,
    ) -> Result<Self, String> {
        shutter.validate()?;
        if !(1..=16).contains(&count)
            || count.checked_mul(shutter.samples).is_none_or(|v| v > 64)
            || first < 0
            || first
                .checked_add(count as i64)
                .is_none_or(|v| v > 1_000_000)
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
            || w < 2
            || h < 2
        {
            return Err("invalid_photographic_glass: bounded 1..16 frames, 64 shutter taps, canonical frame rate, raster >=2 and 1/2/4 grid required".into());
        }
        if (opts.outside_screen == PhotoEscape::ReviewedEnvironment) != has_environment {
            return Err("invalid_photographic_glass: outside_screen must explicitly agree with reviewed_environment presence".into());
        }
        let pixels = checked_pixels(w, h)?;
        crate::threed::scene::validate(scene)?;
        validate_shutter_animation(scene, animation)?;
        if scene.sources.len() != 1
            || scene.nodes.len() != 1
            || scene.materials.len() != 1
            || !scene.lights.is_empty()
            || !animation.lights.is_empty()
        {
            return Err("unsupported_photographic_glass: exactly one convex glass source, node and material; no mixed geometry or direct lights".into());
        }
        if !matches!(
            &scene.sources[0],
            crate::threed::scene::Source::Primitive { .. }
                | crate::threed::scene::Source::Stream { .. }
        ) {
            return Err("unsupported_photographic_glass: rigid explicit primitive or indexed native stream only".into());
        }
        let material = &scene.materials[0];
        if material.double_sided
            || [
                &material.base,
                &material.metal_rough,
                &material.occlusion,
                &material.normal,
            ]
            .iter()
            .any(|v| v.is_some())
        {
            return Err("unsupported_photographic_glass: untextured outward one-sided optical medium required".into());
        }
        let glass = descriptor.native()?;
        let taps = count * shutter.samples;
        let (clone_bytes, tri_samples) = shutter_clone_budget(scene, taps)?;
        let triangles = tri_samples / taps as u64;
        if !(4..=4096).contains(&triangles) {
            return Err("limit_exceeded: certified photographic glass requires 4..4096 bounded mesh triangles".into());
        }
        let certificate_work = triangles
            .checked_mul(triangles)
            .and_then(|v| v.checked_mul(3 * taps as u64))
            .filter(|v| *v <= 32_000_000 && *v <= crate::resource_limits::current().max_samples)
            .ok_or("limit_exceeded: whole-shot photographic glass topology certification work")?;
        let samples_per_pixel = (opts.pixel_grid * opts.pixel_grid * shutter.samples) as u64;
        let primary = (pixels as u64)
            .checked_mul(samples_per_pixel)
            .and_then(|v| v.checked_mul(count as u64))
            .ok_or("limit_exceeded: photographic glass primary samples")?;
        // Primary BVH, optional unbent analytic check, each internal BVH,
        // and every exterior BVH+screen query even if the tail terminates early.
        let planned_rays = primary
            .checked_mul(4 + 3 * glass.max_segments as u64)
            .ok_or("limit_exceeded: photographic glass optical ray plan")?;
        admit_total_rays(planned_rays)?;
        let planned_photo_texels = primary
            .checked_mul(4 * (1 + glass.max_segments as u64))
            .filter(|v| {
                *v <= 120_000_000
                    && *v
                        <= crate::resource_limits::current()
                            .max_samples
                            .saturating_mul(4)
            })
            .ok_or("limit_exceeded: photographic glass exterior bilinear work")?;
        let memory=pixels.checked_mul(std::mem::size_of::<ExposurePixel>()+16).and_then(|v|v.checked_add(clone_bytes))
            .ok_or("limit_exceeded: photographic glass immutable plate and exposure accumulation memory")?;
        crate::resource_limits::reserve(memory)?;
        let plane = Plane::new(&opts.photo_plane)?;
        let mut frames = Vec::with_capacity(count);
        for i in 0..count {
            let frame = first + i as i64;
            let center_seconds = RegisteredShutter::time(frame, rate);
            let camera_at_center =
                animate::sample_context(scene, animation, center_seconds)?.camera;
            let tap_times_seconds = shutter.taps(frame, rate)?;
            frames.push(PhotoGlassFramePlan {
                frame,
                center_seconds,
                camera_at_center,
                tap_times_seconds,
                screen_support: None,
            });
        }
        Ok(Self {
            original: scene,
            animation,
            options: opts,
            glass,
            plane,
            sampled: scene.clone(),
            w,
            h,
            frames,
            next: 0,
            work: MAX_TRAVERSAL,
            planned_rays,
            planned_photo_texels,
            remaining_photo_texels: planned_photo_texels,
            certificate_work,
            compiled_triangle_samples: tri_samples,
            samples_per_pixel,
        })
    }

    pub(crate) fn certify_screens(&mut self, lens: Option<&CalibratedGrid>) -> Result<(), String> {
        for row in &mut self.frames {
            row.screen_support = Some(certify_screen(
                &self.plane,
                &row.camera_at_center,
                self.w,
                self.h,
                lens.map(CalibratedGrid::descriptor),
            )?);
        }
        Ok(())
    }
    pub(crate) fn frames(&self) -> &[PhotoGlassFramePlan] {
        &self.frames
    }
    pub(crate) fn planned_rays(&self) -> u64 {
        self.planned_rays
    }
    pub(crate) fn planned_photo_texels(&self) -> u64 {
        self.planned_photo_texels
    }
    pub(crate) fn charged_photo_texels(&self) -> u64 {
        self.planned_photo_texels - self.remaining_photo_texels
    }
    pub(crate) fn certificate_work(&self) -> u64 {
        self.certificate_work
    }
    pub(crate) fn compiled_triangle_samples(&self) -> u64 {
        self.compiled_triangle_samples
    }
    pub(crate) fn traversal_work(&self) -> u64 {
        MAX_TRAVERSAL - self.work
    }
    pub(crate) fn samples_per_pixel(&self) -> u64 {
        self.samples_per_pixel
    }

    pub(crate) fn render_next(
        &mut self,
        frame: i64,
        mut plate: Frame,
        lens: Option<&CalibratedGrid>,
        env: Option<&Prepared>,
    ) -> Result<(Frame, PhotoGlassStats), String> {
        let fp = self
            .frames
            .get(self.next)
            .filter(|r| r.frame == frame && r.screen_support.is_some())
            .cloned()
            .ok_or("internal: uncertified/out-of-order photographic glass frame")?;
        if (plate.w, plate.h) != (self.w, self.h) {
            return Err(
                "invalid_photographic_glass: original raster changed after admission".into(),
            );
        }
        crate::color::frame::validate(&plate)?;
        let mut info = PhotoGlassStats::default();
        for (i, p) in plate.d.chunks_exact(4).enumerate() {
            if i % 65536 == 0 {
                crate::guard::check();
            }
            if p[3] != 1. || p[..3].iter().any(|x| *x < 0.) {
                return Err("invalid_photographic_glass: original must be opaque nonnegative scene-linear physical radiance".into());
            }
            for j in 0..3 {
                info.max_source_rgb[j] = info.max_source_rgb[j].max(f64::from(p[j]));
            }
        }
        let pixels = checked_pixels(self.w, self.h)?;
        // Never edit the original while ANY optical path may read it;
        // including the one-tap case. Keep only one bounded f64 exposure.
        let mut accum = Vec::new();
        accum
            .try_reserve_exact(pixels)
            .map_err(|e| format!("photographic glass exposure allocation: {e}"))?;
        accum.resize(pixels, ExposurePixel::default());
        let textures = TextureSet::prepare(&[], 0)?;
        let mut stats = Stats::default();
        let start_work = self.work;
        let mut texels = self.remaining_photo_texels;
        let camera = CameraRays::new(&fp.camera_at_center, self.w, self.h)?;
        let desc = lens.map(CalibratedGrid::descriptor);
        let grid = self.options.pixel_grid;
        let off = |i: usize| (i as f64 + 0.5) / grid as f64;
        let unbent = self.glass.ior == 1.;
        let neutral = unbent && self.glass.absorption == [0.; 3];
        for &t in &fp.tap_times_seconds {
            crate::guard::check();
            let ctx = animate::sample_context(self.original, self.animation, t)?;
            self.sampled.nodes = ctx.nodes;
            self.sampled.camera = fp.camera_at_center;
            let geometry =
                Geometry::compile(&self.sampled, &textures, &[Role::Dielectric(self.glass)])?
                    .ok_or("invalid_photographic_glass: missing actual closed medium")?;
            for tri in 0..geometry.index.triangles() {
                if tri % 256 == 0 {
                    crate::guard::check();
                }
                if geometry
                    .index
                    .triangle_points(tri)
                    .iter()
                    .any(|&p| !self.plane.strictly_front(p))
                {
                    return Err("invalid_photographic_glass: entire closed glass must lie strictly in front of photo screen".into());
                }
            }
            let mut certified =
                super::super::dielectric::Certified::certify(&geometry, &self.sampled, env)?
                    .ok_or("internal: missing certified photographic glass")?;
            certified.include_exterior_bound(info.max_source_rgb)?;
            info.native_geometry_taps += 1;
            for y in 0..self.h {
                crate::guard::check();
                for x in 0..self.w {
                    let i = y * self.w + x;
                    let base = std::array::from_fn(|j| f64::from(plate.d[4 * i + j]));
                    for v in 0..grid {
                        for u in 0..grid {
                            let xy = [x as f64 + off(u), y as f64 + off(v)];
                            let direction = match lens.and_then(|g| g.at(x, y, u, v)) {
                                Some(s) => camera.calibrated(s.xy, s.differential).0,
                                None => camera.direction(xy[0], xy[1]),
                            };
                            let ray = Ray {
                                origin: camera.origin,
                                direction,
                                t_min: camera.near,
                                t_max: 4e9,
                            };
                            info.primary_rays += 1;
                            let rgb = if let Some(hit) = geometry.closest(&ray, &mut self.work)? {
                                if unbent {
                                    info.unbent_photo_checks += 1;
                                    // A known unbent optical path needs the actual
                                    // original pixel, not an accidental bilinear
                                    // blur of the already exposed photograph.
                                    let (_,p)=self.plane.hit_depth(camera.origin,direction,camera.near)
                                        .ok_or("invalid_photographic_glass: unbent glass ray misses declared photographic screen")?;
                                    let q = project_point(
                                        &fp.camera_at_center,
                                        desc,
                                        self.w,
                                        self.h,
                                        self.plane.screen_reconstruct(p)?,
                                    )?;
                                    if (q[0] - xy[0]).hypot(q[1] - xy[1]) > 5e-6 {
                                        return Err("invalid_photographic_glass: unbent camera-projection reciprocity failed".into());
                                    }
                                }
                                let rgb=certified.trace_with_exterior(&geometry,&hit,&ray,&mut stats,&mut self.work,|r,skip,work|{
                                    if geometry.closest_except(r,work,Some(skip))?.is_some(){
                                        return Err("invalid_photographic_glass: exterior ray re-entered certified convex medium".into());
                                    }
                                    if let Some((depth,p))=self.plane.hit_depth(r.origin,r.direction,r.t_min).filter(|(t,_)|*t<=r.t_max){
                                        let _=depth;
                                        let q=project_point(&fp.camera_at_center,desc,self.w,self.h,self.plane.screen_reconstruct(p)?)?;
                                        info.photo_screen_hits+=1;
                                        let displacement=(q[0]-xy[0]).hypot(q[1]-xy[1]);
                                        info.max_photo_displacement_px=info.max_photo_displacement_px.max(displacement);
                                        if unbent{
                                            if displacement>5e-6{return Err("invalid_photographic_glass: unexpected non-reciprocal unbent exterior ray".into());}
                                            info.unbent_source_samples+=1;
                                            Ok(base)
                                        }else{
                                            texels=texels.checked_sub(4).ok_or("limit_exceeded: actual photographic glass bilinear work")?;
                                            sample_photo(&plate,q)
                                        }
                                    }else{
                                        if unbent{return Err("invalid_photographic_glass: unbent optical path escaped authored screen".into());}
                                        if let Some(env)=env{
                                            info.hdr_escape_rays+=1;env.escape_radiance(r.direction)
                                        }else{
                                            info.explicit_black_escape_rays+=1;Ok([0.;3])
                                        }
                                    }
                                })?;
                                if neutral {
                                    base
                                } else {
                                    accum[i].untouched = [false; 3];
                                    rgb
                                }
                            } else {
                                base
                            };
                            for j in 0..3 {
                                accum[i].rgb[j] += rgb[j];
                            }
                        }
                    }
                }
            }
        }
        info.glass_primary_hits = stats.dielectric_primary_hits;
        info.internal_segments = stats.dielectric_internal_segments;
        info.exterior_rays = stats.dielectric_exterior_rays;
        info.total_internal_reflections = stats.dielectric_tir_events;
        info.max_omitted_absolute_rgb = stats.dielectric_max_omitted_radiance;
        info.actual_traversal_work = start_work - self.work;
        info.charged_photo_texels = self.remaining_photo_texels - texels;
        self.remaining_photo_texels = texels;
        info.actual_planned_ray_operations = info.primary_rays
            + info.internal_segments
            + 2 * info.exterior_rays
            + info.unbent_photo_checks;
        let bound = info.primary_rays * (4 + 3 * self.glass.max_segments as u64);
        if info.primary_rays != pixels as u64 * self.samples_per_pixel
            || info.actual_planned_ray_operations > bound
            || info.exterior_rays
                != info.photo_screen_hits + info.hdr_escape_rays + info.explicit_black_escape_rays
            || info.max_omitted_absolute_rgb > self.glass.max_absolute_error
        {
            return Err("internal: photographic glass actual optical path/statistics violated admitted plan".into());
        }
        // Every optical lookup finished before mutating the plate. One
        // scene-linear f64 exposure resolve and FLOAT32 cast.
        for (i, (p, a)) in plate.d.chunks_exact_mut(4).zip(accum).enumerate() {
            if i % 65536 == 0 {
                crate::guard::check();
            }
            let mut unchanged = true;
            for j in 0..3 {
                if a.untouched[j] {
                    continue;
                }
                let out = (a.rgb[j] / self.samples_per_pixel as f64) as f32;
                if !out.is_finite() {
                    return Err(
                        "invalid_photographic_glass: resolved photographic radiance overflow"
                            .into(),
                    );
                }
                unchanged &= out.to_bits() == p[j].to_bits();
                p[j] = out;
            }
            if unchanged {
                info.unchanged_original_pixels += 1;
            } else {
                info.changed_pixels += 1;
            }
        }
        self.next += 1;
        Ok((plate, info))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn convex_photo_sampling_preserves_hdr_bounds_and_refuses_missing_support() {
        let plate = Frame {
            w: 2,
            h: 2,
            d: vec![
                0.,
                -0.,
                f32::MAX,
                1.,
                f32::MAX,
                5.,
                f32::MAX,
                1.,
                20.,
                3.,
                f32::MAX,
                1.,
                f32::MAX,
                7.,
                f32::MAX,
                1.,
            ],
        };
        let center = sample_photo(&plate, [1., 1.]).unwrap();
        assert!(center.iter().all(|v| v.is_finite() && *v >= 0.));
        assert_eq!(center[2], f32::MAX as f64);
        assert_eq!(center[1], 3.75);
        assert_eq!(
            sample_photo(&plate, [1.5, 1.5]).unwrap(),
            [f32::MAX as f64, 7., f32::MAX as f64]
        );
        assert!(sample_photo(&plate, [0.49, 1.]).is_err());
        assert!(sample_photo(&plate, [1.51, 1.]).is_err());
    }
    #[test]
    fn whole_screen_certificate_before_any_optical_sample() {
        let camera = Camera {
            eye: [0.; 3],
            pan: 4.,
            tilt: -2.,
            roll: 2.5,
            sensor_height: 1.,
            focal_length: 1.,
            near: 0.1,
        };
        let mut receiver = Receiver {
            center: [0., 0., 6.],
            normal: [0., 0., -1.],
            u_axis: [1., 0., 0.],
            half_size: [2.9, 1.78],
        };
        let screen = Plane::new(&receiver).unwrap();
        let lens = CalibratedLens {
            width: 32,
            height: 24,
            focal_px: 24.,
            cx_px: 17.6,
            cy_px: 10.68,
            k1: 0.21,
            k2: 0.036,
            p1: 0.021,
            p2: -0.017,
            certified_radius: 1.55,
        };
        let cert = certify_screen(&screen, &camera, 32, 24, Some(lens)).unwrap();
        assert_eq!(cert.cells, 64);
        assert!(
            cert.distorted_pixel_bounds[0][0] > 0.5 && cert.distorted_pixel_bounds[1][0] < 31.5
        );
        for i in 0..=16 {
            for j in 0..=16 {
                let p = screen.screen_point(i as f64 / 16., j as f64 / 16.);
                let q = project_point(&camera, Some(lens), 32, 24, p).unwrap();
                for k in 0..2 {
                    assert!(
                        q[k] >= cert.distorted_pixel_bounds[0][k]
                            && q[k] <= cert.distorted_pixel_bounds[1][k]
                    );
                }
            }
        }
        receiver.half_size = [3.9, 2.5];
        assert!(
            certify_screen(&Plane::new(&receiver).unwrap(), &camera, 32, 24, Some(lens)).is_err()
        );
    }
}
