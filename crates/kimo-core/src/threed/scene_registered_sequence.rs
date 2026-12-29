//! Exact rational shot frame clock and bounded joint native CG/plate exposure.
//! A photographed frame is already exposed. Its authored matched pinhole
//! camera is frozen at that frame's timestamp across CGI geometry/light
//! shutter taps; no fictional subframe camera/plate reconstruction.
use super::{
    admit_total_rays, checked_pixels, prepare_plan, render_raw, resolve_pixel, shadow_catcher,
    texture_plan, validate_plate, AbsorberPlan, CalibratedGrid, CompositeOutput, CompositeStats,
    CutoutMaterial, CutoutPlan, ExposurePixel, Frame, RigPlan, RigStats, Scene, TextureSet,
    ThinAbsorber, PhotographicProxies, ProxyPlan, MAX_TRAVERSAL,
};
use crate::{
    camera_projection::Camera,
    threed::animate::{self, Animation},
    threed::scene_environment::Prepared,
};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct RegisteredShutter {
    /// Rational offsets in exact frame periods, not seconds or UI angles.
    pub open_offset: i64,
    pub close_offset: i64,
    pub denominator: u32,
    pub samples: usize,
}
impl RegisteredShutter {
    pub(super) fn validate(self) -> Result<(), String> {
        let d = i64::from(self.denominator);
        if !(1..=4096).contains(&self.denominator)
            || !matches!(self.samples, 1 | 2 | 4 | 8)
            || !(-d..=0).contains(&self.open_offset)
            || !(0..=d).contains(&self.close_offset)
            || (self.samples == 1 && (self.open_offset != 0 || self.close_offset != 0))
            || (self.samples > 1 && self.close_offset <= self.open_offset)
        {
            return Err("invalid registered shot shutter: rational offsets within +/- one frame, denominator 1..4096; one center sample requires both offsets zero, 2/4/8 samples require increasing interval containing center".into());
        }
        Ok(())
    }
    /// Compute exact rational film clock midpoints before the one f64
    /// conversion required by the existing native authored keyframe rails.
    pub(super) fn time(frame: i64, rate: (i64, i64)) -> f64 {
        (i128::from(frame) * i128::from(rate.1)) as f64 / rate.0 as f64
    }
    pub(super) fn taps(self, frame: i64, rate: (i64, i64)) -> Result<Vec<f64>, String> {
        self.validate()?;
        if self.samples == 1 {
            return Ok(vec![Self::time(frame, rate)]);
        }
        let d = i128::from(self.denominator);
        let n = self.samples as i128;
        let begin = i128::from(self.open_offset);
        let end = i128::from(self.close_offset);
        let whole = i128::from(frame) * d;
        let scale = i128::from(rate.1);
        let denom = 2 * n * d * i128::from(rate.0);
        let rational = |value: i128| (value * scale) as f64 / denom as f64;
        let open = rational(2 * n * (whole + begin));
        let close = rational(2 * n * (whole + end));
        let mut taps = Vec::with_capacity(self.samples);
        for i in 0..n {
            let t = rational(2 * n * (whole + begin) + (2 * i + 1) * (end - begin));
            if !(open < t && t < close) || taps.last().is_some_and(|v| *v >= t) {
                return Err("registered shot shutter midpoint not strictly representable".into());
            }
            taps.push(t);
        }
        Ok(taps)
    }
}

#[derive(Clone, Debug, Serialize)]
pub(crate) struct RegisteredFramePlan {
    pub frame: i64,
    pub center_seconds: f64,
    pub camera_at_center: Camera,
    pub tap_times_seconds: Vec<f64>,
    pub planned_rays: u64,
    pub tap_planned_rays: Vec<u64>,
}
pub(crate) struct RegisteredSequenceRunner<'a> {
    original: &'a Scene,
    animation: &'a Animation,
    opts: &'a shadow_catcher::Options,
    textures: Option<&'a TextureSet>,
    probe: Option<&'a Prepared>,
    lens: Option<&'a CalibratedGrid>,
    proxies: ProxyPlan,
    sampled: Scene,
    rigs: RigPlan,
    actual_rig_work: RigStats,
    cloth:Option<crate::threed::scene_cloth::ShotCloth>,
    w: usize,
    h: usize,
    samples_per_pixel: u64,
    frames: Vec<RegisteredFramePlan>,
    planned_rays: u64,
    compiled_triangle_samples: u64,
    next: usize,
    work: u64,
    planned_texture_fetches: u64,
    texture_work: u64,
    cutouts: CutoutPlan,
    planned_cutout_fetches: u64,
    cutout_work: u64,
    absorbers: AbsorberPlan,
    planned_absorber_work: u64,
    absorber_work: u64,
}
fn apply_sample(
    sampled: &mut Scene,
    original: &Scene,
    animation: &Animation,
    t: f64,
    frozen_camera: Camera,
) -> Result<(), String> {
    let ctx = animate::sample_context(original, animation, t)?;
    sampled.nodes = ctx.nodes;
    sampled.lights = ctx.lights;
    // The original plate is caller-registered to the center camera, not the
    // unknowable subframe moving camera of an already exposed photograph.
    sampled.camera = frozen_camera;
    Ok(())
}
fn add_tap_stats(total: &mut CompositeStats, tap: CompositeStats) {
    total.primary_rays += tap.primary_rays;
    total.foreground_subsamples += tap.foreground_subsamples;
    total.receiver_subsamples += tap.receiver_subsamples;
    total.outside_receiver_subsamples += tap.outside_receiver_subsamples;
    total.receiver_holdout_subsamples += tap.receiver_holdout_subsamples;
    total.receiver_depth_ties += tap.receiver_depth_ties;
    total.receiver_shadowed_subsamples += tap.receiver_shadowed_subsamples;
    total.foreground_shadow_rays += tap.foreground_shadow_rays;
    total.foreground_blocked_rays += tap.foreground_blocked_rays;
    total.receiver_shadow_rays += tap.receiver_shadow_rays;
    total.receiver_blocked_rays += tap.receiver_blocked_rays;
    total.caster_triangles = total.caster_triangles.max(tap.caster_triangles);
    total.area_samples = total.area_samples.max(tap.area_samples);
    total.planned_rays += tap.planned_rays;
    total.traversal_work += tap.traversal_work;
    total.textured_subsamples += tap.textured_subsamples;
    total.charged_texture_fetches += tap.charged_texture_fetches;
    total.validated_normal_chart_triangles += tap.validated_normal_chart_triangles;
    if let Some(rig) = tap.articulated_rigs {
        total
            .articulated_rigs
            .get_or_insert_with(Default::default)
            .add(rig);
    }
    if let Some(probe) = tap.reviewed_probe {
        total
            .reviewed_probe
            .get_or_insert_with(Default::default)
            .add(probe);
    }
    if let Some(sheet) = tap.thin_absorbers {
        total
            .thin_absorbers
            .get_or_insert_with(Default::default)
            .add(sheet);
    }
    if let Some(proxy) = tap.photographic_proxies {
        total.photographic_proxies.get_or_insert_with(Default::default).add(proxy);
    }
    if let Some(mask) = tap.cutout {
        total.cutout.get_or_insert_with(Default::default).add(mask);
    }
}

impl<'a> RegisteredSequenceRunner<'a> {
    /// Reject invalid bindings and whole-shot fetch work before opening any
    /// TIFF or constructing its mip pyramid. The prepared set separately
    /// validates actual role domains and normal texels.
    pub(crate) fn preflight_reviewed_inputs(
        scene: &Scene,
        animation: &Animation,
        opts: &shadow_catcher::Options,
        w: usize,
        h: usize,
        count: usize,
        shutter: RegisteredShutter,
        map_count: Option<usize>,
        probe_directions: u64,
        require_conservative_rays: bool,
        cutouts: &[CutoutMaterial],
        absorbers: &[ThinAbsorber],
        proxy_input: Option<&PhotographicProxies>,
    ) -> Result<(), String> {
        shutter.validate()?;
        if !(1..=16).contains(&count)
            || count.checked_mul(shutter.samples).is_none_or(|v| v > 64)
            || !matches!(opts.pixel_grid, 1 | 2 | 4)
        {
            return Err("invalid registered textured shot frame/shutter/grid bounds".into());
        }
        let rigs = RigPlan::new(scene, count * shutter.samples, absorbers)?;
        crate::threed::scene::validate(scene)?;
        let proxies=ProxyPlan::new(scene,animation,proxy_input,!cutouts.is_empty()||!absorbers.is_empty(),probe_directions!=0,map_count.is_some())?;
        if !rigs.is_empty() {
            super::super::shutter_clone_budget_profile(scene, count * shutter.samples, true)?;
        }
        let primary = (checked_pixels(w, h)? as u64)
            .checked_mul((opts.pixel_grid * opts.pixel_grid) as u64)
            .and_then(|n| n.checked_mul((count * shutter.samples) as u64))
            .ok_or("limit_exceeded: registered shot primary sample count")?;
        let cutout_plan = CutoutPlan::new(scene, cutouts, map_count)?;
        cutout_plan.preflight(primary, scene, opts, probe_directions)?;
        let sheet = AbsorberPlan::new(scene, absorbers, cutouts, map_count)?;
        if !sheet.is_empty() {
            sheet.bound(CutoutPlan::ray_bound(
                primary,
                scene,
                opts,
                probe_directions,
            )?)?;
        }
        texture_plan(scene, map_count, primary, cutouts, absorbers)?;
        if probe_directions != 0 || require_conservative_rays || proxies.enabled() {
            let rays = CutoutPlan::ray_bound(primary, scene, opts, probe_directions)?;
            admit_total_rays(proxies.conservative_ray_bound(rays)?)?;
        }
        Ok(())
    }

    /// Pre-plan every tap before a plate snapshot, output frame or geometry
    /// build. One shot-wide ray/geometry plan and actual traversal counter.
    pub(crate) fn prepare(
        scene: &'a Scene,
        animation: &'a Animation,
        opts: &'a shadow_catcher::Options,
        w: usize,
        h: usize,
        first: i64,
        count: usize,
        rate: (i64, i64),
        shutter: RegisteredShutter,
        textures: Option<&'a TextureSet>,
        probe: Option<&'a Prepared>,
        lens: Option<&'a CalibratedGrid>,
        cutout_bindings: &[CutoutMaterial],
        absorber_bindings: &[ThinAbsorber],
        proxy_input: Option<&PhotographicProxies>,
    ) -> Result<Self, String> {
        shutter.validate()?;
        if !(1..=16).contains(&count)
            || first < 0
            || first
                .checked_add(count as i64)
                .is_none_or(|v| v > 1_000_000)
            || count.checked_mul(shutter.samples).is_none_or(|v| v > 64)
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
            return Err("invalid registered shot: 1..16 contiguous frames, canonical exact manifest FPS, at most 64 total shutter taps".into());
        }
        let pixels = checked_pixels(w, h)?;
        if !matches!(opts.pixel_grid, 1 | 2 | 4) {
            return Err("invalid_registered_composite: pixel_grid 1,2,4 required".into());
        }
        let rigs = RigPlan::new(scene, count * shutter.samples, absorber_bindings)?;
        crate::threed::scene::validate(scene)?;
        super::super::validate_shutter_animation(scene, animation)?;
        let proxies=ProxyPlan::new(scene,animation,proxy_input,!cutout_bindings.is_empty()||!absorber_bindings.is_empty(),probe.is_some(),textures.is_some())?;
        let primary = (pixels as u64)
            .checked_mul((opts.pixel_grid * opts.pixel_grid) as u64)
            .and_then(|n| n.checked_mul((count * shutter.samples) as u64))
            .ok_or("limit_exceeded: registered shot primary sample count")?;
        let cutouts = CutoutPlan::new(scene, cutout_bindings, textures.map(TextureSet::len))?;
        let probe_directions = probe.map_or(0, |p| p.active_directions() as u64);
        let conservative_cutout_fetches =
            cutouts.preflight(primary, scene, opts, probe_directions)?;
        let absorbers = AbsorberPlan::new(
            scene,
            absorber_bindings,
            cutout_bindings,
            textures.map(TextureSet::len),
        )?;
        if !absorbers.is_empty() {
            absorbers.bound(CutoutPlan::ray_bound(
                primary,
                scene,
                opts,
                probe_directions,
            )?)?;
        }
        let planned_texture_fetches = texture_plan(
            scene,
            textures.map(TextureSet::len),
            primary,
            cutout_bindings,
            absorber_bindings,
        )?;
        if let Some(set) = textures {
            cutouts.validate_textures(set)?;
            absorbers.validate_maps(set)?;
            // Complete role validation before any plate checkout.
            for surface in &scene.materials {
                set.validate_surface(surface)?;
            }
        }
        let (clone_bytes, compiled_triangle_samples) = super::super::shutter_clone_budget_profile(
            scene,
            count * shutter.samples,
            !rigs.is_empty(),
        )?;
        let accum_bytes = if shutter.samples > 1 {
            std::mem::size_of::<ExposurePixel>()
        } else {
            0
        };
        let memory = pixels
            .checked_mul(accum_bytes + 16)
            .and_then(|b| b.checked_add(clone_bytes))
            .ok_or("limit_exceeded: registered shot accumulation and scene clone")?;
        crate::resource_limits::reserve(memory)?;
        let mut sampled = rigs.scene_shell(scene);
        let mut frames = Vec::with_capacity(count);
        let mut planned_rays = 0u64;
        for i in 0..count {
            crate::guard::check();
            let frame = first + i as i64;
            let center_seconds = RegisteredShutter::time(frame, rate);
            let camera_at_center =
                animate::sample_context(scene, animation, center_seconds)?.camera;
            let tap_times_seconds = shutter.taps(frame, rate)?;
            let mut tap_planned_rays = Vec::with_capacity(tap_times_seconds.len());
            let mut frame_rays = 0u64;
            for &t in &tap_times_seconds {
                apply_sample(&mut sampled, scene, animation, t, camera_at_center)?;
                let plan = prepare_plan(&sampled, w, h, opts, textures, probe, &proxies)?;
                frame_rays = frame_rays
                    .checked_add(plan.planned)
                    .ok_or("limit_exceeded: registered frame planned rays")?;
                planned_rays = planned_rays
                    .checked_add(plan.planned)
                    .ok_or("limit_exceeded: registered shot planned rays")?;
                admit_total_rays(planned_rays)?;
                tap_planned_rays.push(plan.planned);
            }
            frames.push(RegisteredFramePlan {
                frame,
                center_seconds,
                camera_at_center,
                tap_times_seconds,
                planned_rays: frame_rays,
                tap_planned_rays,
            });
        }
        let planned_absorber_work = absorbers.bound(planned_rays)?;
        let planned_cutout_fetches = cutouts.fetch_bound(planned_rays)?;
        if planned_cutout_fetches > conservative_cutout_fetches {
            return Err("internal: registered cutout ray plan exceeded preflight".into());
        }
        Ok(Self {
            original: scene,
            animation,
            opts,
            textures,
            probe,
            lens,
            proxies,
            sampled,
            rigs,
            actual_rig_work: RigStats::default(),
            cloth:None,
            w,
            h,
            samples_per_pixel: (opts.pixel_grid * opts.pixel_grid * shutter.samples) as u64,
            frames,
            planned_rays,
            compiled_triangle_samples,
            next: 0,
            work: MAX_TRAVERSAL,
            planned_texture_fetches,
            texture_work: planned_texture_fetches,
            cutouts,
            planned_cutout_fetches,
            cutout_work: planned_cutout_fetches,
            absorbers,
            planned_absorber_work,
            absorber_work: planned_absorber_work,
        })
    }
    pub(crate) fn planned_absorber_work(&self) -> u64 {
        self.planned_absorber_work
    }
    pub(crate) fn charged_absorber_work(&self) -> u64 {
        self.planned_absorber_work - self.absorber_work
    }
    pub(crate) fn frames(&self) -> &[RegisteredFramePlan] {
        &self.frames
    }
    pub(crate) fn planned_rays(&self) -> u64 {
        self.planned_rays
    }
    pub(crate) fn compiled_triangle_samples(&self) -> u64 {
        self.compiled_triangle_samples
    }
    pub(crate) fn samples_per_pixel(&self) -> u64 {
        self.samples_per_pixel
    }
    pub(crate) fn traversal_work(&self) -> u64 {
        MAX_TRAVERSAL - self.work
    }
    pub(crate) fn planned_texture_fetches(&self) -> u64 {
        self.planned_texture_fetches
    }
    pub(crate) fn charged_texture_fetches(&self) -> u64 {
        self.planned_texture_fetches - self.texture_work
    }
    pub(crate) fn planned_cutout_fetches(&self) -> u64 {
        self.planned_cutout_fetches
    }
    pub(crate) fn charged_cutout_fetches(&self) -> u64 {
        self.planned_cutout_fetches - self.cutout_work
    }
    pub(crate) fn articulated_stats(&self) -> Option<serde_json::Value> {
        if self.rigs.is_empty() {
            return None;
        }
        Some(serde_json::json!({
            "profile":"immutable_original_native_joint_morph_rig_to_unique_posed_stream",
            "admission":self.rigs,"actual":self.actual_rig_work,
            "shared_instances":true,"deformation_before_geometry":true,
            "camera_and_light_geometry_at_same_shutter_tap":true
        }))
    }
    /// The simulation has already baked/validated every selected native
    /// stream before any reviewed photo payload checkout. Insert exactly
    /// one shared source stream at each actual planned shutter tap.
    pub(crate) fn attach_cloth(&mut self,cloth:crate::threed::scene_cloth::ShotCloth)->Result<(),String>{
        if !self.rigs.is_empty()||self.cloth.is_some()||self.next!=0
            ||cloth.taps.len()!=self.frames.iter().map(|f|f.tap_times_seconds.len()).sum::<usize>(){
            return Err("invalid_native_cloth: incompatible articulations or cloth shutter plan".into());
        }
        self.cloth=Some(cloth);Ok(())
    }
    pub(crate) fn cloth_stats(&self)->Option<serde_json::Value>{
        self.cloth.as_ref().map(|c|serde_json::json!({
            "simulation":c.bake.receipt,"actual_tap_stream_uses":c.next,"tap_plan":c.taps,
            "shared_source_stream_per_tap":true,"actual_deformed_geometry_before_bvh":true
        }))
    }
    fn pose(&mut self, t: f64) -> Result<Option<RigStats>, String> {
        if let Some(c)=&mut self.cloth{c.apply_next(&mut self.sampled,t)?;}
        if self.rigs.is_empty() {
            return Ok(None);
        }
        let stats = self.rigs.apply(&mut self.sampled, self.original, t)?;
        self.actual_rig_work.add(stats.clone());
        Ok(Some(stats))
    }
    pub(crate) fn render_next(
        &mut self,
        frame: i64,
        mut plate: Frame,
    ) -> Result<CompositeOutput, String> {
        let fp = self
            .frames
            .get(self.next)
            .filter(|x| x.frame == frame)
            .cloned()
            .ok_or("registered shot frames must render in canonical plan order")?;
        if (plate.w, plate.h) != (self.w, self.h) {
            return Err("registered shot plate raster changed after admission".into());
        }
        validate_plate(&plate)?;
        let mut stats = CompositeStats::default();
        if fp.tap_times_seconds.len() == 1 {
            // One center tap shares exactly the static joint resolver. The
            // only difference is the inherited shot-wide traversal counter.
            apply_sample(
                &mut self.sampled,
                self.original,
                self.animation,
                fp.tap_times_seconds[0],
                fp.camera_at_center,
            )?;
            let posed = self.pose(fp.tap_times_seconds[0])?;
            let p = prepare_plan(
                &self.sampled,
                self.w,
                self.h,
                self.opts,
                self.textures,
                self.probe,
                &self.proxies,
            )?;
            if p.planned != fp.tap_planned_rays[0] {
                return Err("internal: registered shot sampled ray plan changed".into());
            }
            stats = render_raw(
                &self.sampled,
                self.opts,
                &mut plate,
                p,
                self.lens,
                &mut self.work,
                self.textures,
                &mut self.texture_work,
                &self.cutouts,
                &mut self.cutout_work,
                &self.absorbers,
                &mut self.absorber_work,
                &self.proxies,
                None,
            )?;
            stats.articulated_rigs = posed;
        } else {
            let pixels = checked_pixels(self.w, self.h)?;
            crate::resource_limits::reserve(pixels * std::mem::size_of::<ExposurePixel>())?;
            let mut accum = Vec::new();
            accum
                .try_reserve_exact(pixels)
                .map_err(|e| format!("registered shot exposure allocation: {e}"))?;
            accum.resize(pixels, ExposurePixel::default());
            for (&t, &expected) in fp.tap_times_seconds.iter().zip(&fp.tap_planned_rays) {
                crate::guard::check();
                apply_sample(
                    &mut self.sampled,
                    self.original,
                    self.animation,
                    t,
                    fp.camera_at_center,
                )?;
                let posed = self.pose(t)?;
                let p = prepare_plan(
                    &self.sampled,
                    self.w,
                    self.h,
                    self.opts,
                    self.textures,
                    self.probe,
                    &self.proxies,
                )?;
                if p.planned != expected {
                    return Err("internal: registered shot sampled ray plan changed".into());
                }
                let mut tap = render_raw(
                    &self.sampled,
                    self.opts,
                    &mut plate,
                    p,
                    self.lens,
                    &mut self.work,
                    self.textures,
                    &mut self.texture_work,
                    &self.cutouts,
                    &mut self.cutout_work,
                    &self.absorbers,
                    &mut self.absorber_work,
                    &self.proxies,
                    Some(&mut accum),
                )?;
                tap.articulated_rigs = posed;
                add_tap_stats(&mut stats, tap);
            }
            // No temporary FLOAT32 beauty or shadowed plate: all raw sample
            // sums are carried jointly and only this final cast rounds them.
            for (i, (px, a)) in plate.d.chunks_exact_mut(4).zip(accum).enumerate() {
                if i % 65536 == 0 {
                    crate::guard::check();
                }
                resolve_pixel(px, a.rgb, a.untouched, self.samples_per_pixel, &mut stats)?;
            }
        }
        if stats.planned_rays != fp.planned_rays
            || stats.primary_rays != self.w as u64 * self.h as u64 * self.samples_per_pixel
        {
            return Err(
                "internal: registered shot actual sample count differs from admitted plan".into(),
            );
        }
        if self.next + 1 == self.frames.len() && !self.rigs.is_empty() {
            let planned = &self.rigs;
            let actual = &self.actual_rig_work;
            if planned.planned_stream_builds != actual.posed_stream_builds
                || planned.planned_unique_vertices != actual.unique_posed_vertices
                || planned.planned_unique_triangles != actual.unique_posed_triangles
                || planned.planned_instance_triangles != actual.instanced_posed_triangles
            {
                return Err("internal: registered rig actual pose count differs from exact planned source/tap topology".into());
            }
        }
        if self.next+1==self.frames.len() && self.cloth.as_ref().is_some_and(|c|c.next!=c.taps.len()){
            return Err("internal: actual cloth shutter stream count differed from plan".into());
        }
        self.next += 1;
        Ok(CompositeOutput {
            picture: plate,
            stats,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exact_rational_shutter_offsets_and_centers() {
        let s = RegisteredShutter {
            open_offset: -1,
            close_offset: 1,
            denominator: 2,
            samples: 4,
        };
        let r = (24000, 1001);
        let t = s.taps(101, r).unwrap();
        // 101 plus offsets -3/8,-1/8,1/8,3/8 frame periods.
        for (i, v) in t.iter().enumerate() {
            let num = 101 * 8 + [-3, -1, 1, 3][i];
            assert_eq!(
                v.to_bits(),
                ((num * 1001) as f64 / (8 * 24000) as f64).to_bits()
            );
        }
        let q = RegisteredShutter {
            open_offset: 0,
            close_offset: 0,
            denominator: 1,
            samples: 1,
        };
        assert_eq!(
            q.taps(101, r).unwrap()[0].to_bits(),
            ((101 * 1001) as f64 / 24000f64).to_bits()
        );
        assert!(RegisteredShutter { samples: 1, ..s }.taps(101, r).is_err());
    }
}
