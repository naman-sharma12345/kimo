//! Joint native pinhole/shadow/foreground integration. Averaging beauty and
//! shadow transfer separately before applying over is not generally valid:
//! E[(1-coverage)*T] != (1-E[coverage])*E[T]. Instead select the nearest
//! visible layer and evaluate its own radiance at each shared subpixel.
use super::*;
use crate::{camera_projection::{Camera,NativePinholeGate}, effects::Frame};
use shadow_catcher::{Options as CompositeOptions, Plane};
use super::super::environment_probe::PreparedProbe;
pub(crate) mod exposure;
mod parallel;
pub(crate) mod holdout;
pub use holdout::Stats as PlateHoldoutStats;

#[derive(Clone, Debug, Serialize)]
pub struct CompositeStats {
    pub beauty: Stats,
    pub receiver: shadow_catcher::Stats,
    pub plate_subsamples: u64,
    pub receiver_hidden_cg_subsamples: u64,
    pub traversal_work: u64,
    #[serde(skip_serializing_if="Option::is_none")]
    pub plate_holdout: Option<PlateHoldoutStats>,
    /// Actual environment lookups on selected visible CG subsamples.
    #[serde(skip_serializing_if="Option::is_none")]
    pub environment_shaded_subsamples: Option<u64>,
    /// Only emitted on explicit opt-in, including a serial-only fallback.
    /// All visibility/sample/actual traversal counters above are unchanged.
    #[serde(skip_serializing_if="Option::is_none")]
    pub parallel_execution: Option<BandExecution>,
}
#[derive(Clone,Debug,Default,Serialize)]
pub struct BandExecution{
    pub requested_workers:usize,
    pub max_workers:usize,
    pub waves:u64,
    pub parallel_pixels:usize,
    pub serial_pixels:usize,
    pub max_wave_admitted_work:u64,
    pub max_stack_and_overhead_bytes:usize,
    pub max_estimated_loader_queue_margin_bytes:usize,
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
    plate: Frame,
    opts: &CompositeOptions,
    textures: &TextureSet,
) -> Result<CompositeOutput, String> {
    let pixels = validate_frame(scene, &plate, opts)?;
    let plane = Plane::new(&opts.receiver)?;
    let camera = CameraRays::new(&scene.camera, plate.w, plate.h)?;
    let lights = Lighting::new(scene, opts, plane)?;
    let samples = check_rays(pixels, opts, &lights, 1)?;
    let geometry = Geometry::compile(scene, textures, &[])?;
    render_prepared(plate, opts, textures, &camera, &lights, &geometry, samples, MAX_TRAVERSAL)
}
fn validate_frame(scene: &Scene, plate: &Frame, opts: &CompositeOptions) -> Result<usize,String> {
    super::super::scene::validate(scene)?;
    crate::color::frame::validate(plate)?;
    let pixels=validate_canvas(plate.w,plate.h)?;
    if plate.d.chunks_exact(4).any(|p|p[3]!=1.) {
        return Err("invalid_composite_plate: opaque scene-linear plate required (alpha 1 everywhere)".into());
    }
    validate_options(opts)?;
    Ok(pixels)
}
fn validate_canvas(w:usize,h:usize)->Result<usize,String>{
    let pixels=w.checked_mul(h).ok_or("limit_exceeded: joint composite pixel count")?;
    if w==0||h==0||w>4096||h>4096||pixels as u64>crate::resource_limits::current().max_pixels {
        return Err("limit_exceeded: joint scene composite target 1..4096 per axis and session max_pixels".into());
    }
    Ok(pixels)
}
fn validate_options(opts:&CompositeOptions)->Result<(),String>{
    if !matches!(opts.pixel_grid,1|2|4)||opts.ambient_irradiance.iter().any(|v|!v.is_finite()||!(0. ..=1e9).contains(v)) {
        return Err("invalid_scene_composite: pixel_grid 1,2,4 and bounded nonnegative ambient irradiance required".into());
    }
    Ok(())
}
/// Mandatory immutable lighting separate from optional geometry/direct
/// light retention. A pressure eviction can never reload or rebake it.
struct EnvironmentLighting {
    probe:PreparedProbe,
    receiver_irradiance:V3,
}
impl EnvironmentLighting {
    fn new(probe:PreparedProbe,opts:&CompositeOptions)->Result<Self,String>{
        if opts.ambient_irradiance.iter().any(|v|v.to_bits()!=0f64.to_bits()){
            return Err("reviewed environment probe requires explicit +0 constant ambient irradiance; no double-counted lighting".into());
        }
        let receiver_irradiance=probe.receiver_irradiance(Plane::new(&opts.receiver)?.n)?;
        Ok(Self{probe,receiver_irradiance})
    }
}
struct Lighting {
    plane: Plane,
    beauty_beams: Vec<Beam>,
    receiver_beams: Vec<Beam>,
}
impl Lighting {
    fn new(scene:&Scene,opts:&CompositeOptions,plane:Plane)->Result<Self,String>{
        let beauty_beams=shadow_catcher::beams(&scene.lights,&opts.suns,&opts.area_lights,None)?;
        let receiver_beams=shadow_catcher::beams(&scene.lights,&opts.suns,&opts.area_lights,Some(plane.n))?;
        Ok(Self {plane,beauty_beams,receiver_beams})
    }
    fn retained_bytes(&self)->usize {
        self.beauty_beams.capacity().saturating_add(self.receiver_beams.capacity())
            .saturating_mul(std::mem::size_of::<Beam>())
    }
}
fn check_rays(pixels:usize,opts:&CompositeOptions,lights:&Lighting,temporal_taps:u64)->Result<u64,String>{
    let samples=(opts.pixel_grid*opts.pixel_grid) as u64;
    // Each camera sample shades CG OR plate, never both. Re-evaluate limits
    // on EVERY frame even when geometry and lights are reused.
    let planned=(pixels as u64).checked_mul(samples)
        .and_then(|n|n.checked_mul(1+lights.beauty_beams.len().max(lights.receiver_beams.len()) as u64))
        .and_then(|n|n.checked_mul(temporal_taps))
        .ok_or("limit_exceeded: joint scene composite planned rays")?;
    if planned>MAX_RAYS.min(crate::resource_limits::current().max_samples){
        return Err("limit_exceeded: joint scene composite planned camera/light rays exceed 48000000 or session max_samples".into());
    }
    Ok(samples)
}

#[derive(Clone,Debug,Default,Serialize,PartialEq,Eq)]
pub struct SequenceStats {
    pub geometry_compilations: usize,
    pub geometry_reuses: usize,
    pub lighting_builds: usize,
    pub lighting_reuses: usize,
    pub memory_evictions: usize,
    pub geometry_not_retained: usize,
}
type Worlds=Vec<[[f64;4];4]>;
struct CachedGeometry {
    worlds: Worlds,
    geometry: Option<Geometry>,
    accounted_bytes: usize,
}
fn same_worlds(a:&[[[f64;4];4]], b:&[[[f64;4];4]])->bool{
    a.len()==b.len()&&a.iter().zip(b).all(|(x,y)|x.iter().flatten().zip(y.iter().flatten()).all(|(x,y)|x.to_bits()==y.to_bits()))
}
/// One verified native sequence owns its scene sources, materials, constant
/// lights/options, and scalar texture set. There is no API to change these
/// inputs or carry a prepared BVH into a different scene by accident.
/// The only per-frame inputs are its plate, exact camera and complete optional
/// world-matrix array. One geometry entry, dropped BEFORE compiling a changed
/// transform; no unbounded frame/result cache. Camera-dependent work is never
/// cached. Retention is conservatively capped and can be evicted on pressure.
pub struct Sequence {
    scene: Scene,
    opts: CompositeOptions,
    base_worlds: Worlds,
    textures: TextureSet,
    environment: Option<EnvironmentLighting>,
    lights: Option<Lighting>,
    cached: Option<CachedGeometry>,
    stats: SequenceStats,
}
/// Use the actual ray constructor to preflight every reviewed pose before
/// native return directory staging; no duplicate camera math/eye limits.
pub(crate) fn validate_offaxis_camera(camera:&Camera,w:usize,h:usize,gate:&NativePinholeGate)->Result<(),String>{
    CameraRays::new_with_gate(camera,w,h,gate).map(|_|())
}
impl Sequence {
    /// Validate and take ownership of one immutable scalar-material scene.
    pub fn new(scene:Scene,opts:CompositeOptions)->Result<Self,String>{
        super::super::scene::validate(&scene)?;
        if scene.materials.iter().any(|m|[&m.base,&m.metal_rough,&m.occlusion,&m.normal].iter().any(|x|x.is_some())){
            return Err("native composite sequence requires immutable opaque scalar materials".into());
        }
        let base_worlds=scene.nodes.iter().map(|n|n.world).collect();
        Ok(Self {scene,opts,base_worlds,textures:TextureSet::prepare(&[],0)?,environment:None,lights:None,cached:None,stats:SequenceStats::default()})
    }
    /// Own one already prepared immutable texture set for a whole native
    /// sequence. The supplied plate/scene colors must be in the explicitly
    /// declared working gamut; the prepared texture color basis is checked.
    /// No texture path or decoding occurs inside this backend. The caller
    /// should bind approved external source bytes before preparing the set.
    /// Validate all material bindings (including unused material entries)
    /// before any per-frame render; the actual UV/tangent geometry is still
    /// checked when the acceleration data is compiled.
    pub fn new_with_textures(scene:Scene,opts:CompositeOptions,textures:TextureSet,working_gamut:usize)->Result<Self,String>{
        super::super::scene::validate(&scene)?;
        if working_gamut>7||textures.working_gamut()!=working_gamut {
            return Err("native composite sequence texture working gamut differs from declared scene/plate working gamut".into());
        }
        if textures.is_empty() {
            return Err("native textured composite sequence requires at least one prepared texture".into());
        }
        for material in &scene.materials { textures.validate_surface(material)?; }
        let base_worlds=scene.nodes.iter().map(|n|n.world).collect();
        Ok(Self {scene,opts,base_worlds,textures,environment:None,lights:None,cached:None,stats:SequenceStats::default()})
    }
    /// Own the one prepared reviewed environment alongside immutable PBR
    /// mips for the entire sharp or held-exposure sequence. No external
    /// file/profile parsing belongs inside this backend.
    pub(crate) fn new_with_environment(scene:Scene,opts:CompositeOptions,textures:TextureSet,working_gamut:usize,probe:PreparedProbe)->Result<Self,String>{
        if working_gamut!=0{return Err("reviewed environment probe requires scene-linear Rec.709 working gamut".into());}
        let environment=EnvironmentLighting::new(probe,&opts)?;
        let mut s=Self::new_with_textures(scene,opts,textures,working_gamut)?;
        s.environment=Some(environment);Ok(s)
    }
    pub(crate) fn mandatory_immutable_asset_bytes(&self)->Result<usize,String>{
        self.textures.mip_bytes().checked_add(self.environment.as_ref().map_or(0,|e|e.probe.retained_bytes())).ok_or_else(||"mandatory texture and environment storage overflow".into())
    }
    pub(crate) fn environment_receiver_irradiance(&self)->Option<V3>{self.environment.as_ref().map(|e|e.receiver_irradiance)}
    /// Drop owned acceleration resources and return exact preparation counts.
    pub fn finish(self)->SequenceStats { self.stats }
    /// Optional retained acceleration data must never be the reason that
    /// the cold path's required workspace is refused. Drop both caches before
    /// entering a downstream phase whose own actual allocation is checked.
    fn evict_retained(&mut self)->bool {
        let had_geometry=self.cached.take().is_some();
        let had_lights=self.lights.take().is_some();
        let evicted=had_geometry||had_lights;
        self.stats.memory_evictions+=usize::from(evicted);
        evicted
    }
    fn retention_cap()->u64 {
        let limit=crate::resource_limits::current().memory_bytes.min(crate::guard::BUDGET.load(std::sync::atomic::Ordering::Relaxed) as u64);
        (limit/8).min(128<<20)
    }
    fn retained_bytes(&self)->usize {
        self.cached.as_ref().map_or(0,|c|c.accounted_bytes)
            .saturating_add(self.lights.as_ref().map_or(0,Lighting::retained_bytes))
    }
    /// Before allocating another backend stage, relinquish optional retained
    /// resources if the effective session/process budget lacks this additional
    /// workspace. Returns whether retention was dropped; this is not an
    /// allocation or permission to bypass that stage's own admission checks.
    pub fn release_for_workspace(&mut self,additional:usize)->bool {
        (self.cached.is_some()||self.lights.is_some())
            && (self.retained_bytes() as u64>Self::retention_cap()||crate::resource_limits::reserve(additional).is_err())
            && self.evict_retained()
    }
    /// The strict native EXR reader is read-only. Its metadata inspection can
    /// add a little memory after our exact workspace preflight; evict on a
    /// typed reserve refusal and retry that SAME verification once. Never
    /// retry a parse, color, alpha or sample-identity error, or a render.
    pub(crate) fn verify_readback<T>(&mut self, mut read: impl FnMut()->Result<T,String>)->Result<T,String> {
        match read() {
            Err(e) if e.starts_with("memory_bytes=")&&self.evict_retained()=>read(),
            r=>r,
        }
    }
    /// Consume one opaque scene-linear frame with a new exact camera and
    /// optional complete world-matrix replacement. Validate all frame-local
    /// inputs/ray limits even when the immutable acceleration data is warm.
    /// The sequence owns its immutable prepared assets; no external path,
    /// texture reload, or cross-scene prepared state can be inserted here.
    pub fn render(&mut self,plate:Frame,camera:Camera,world_override:Option<&[[[f64;4];4]]>)->Result<CompositeOutput,String>{
        self.render_bounded(plate,camera,world_override,1,MAX_TRAVERSAL)
    }
    // The exposure caller admits its entire temporal ray count and supplies
    // the remaining shared traversal ledger. Legacy single-tap render always
    // calls with one tap and the original full per-frame allowance.
    fn render_bounded(&mut self,plate:Frame,camera:Camera,world_override:Option<&[[[f64;4];4]]>,temporal_taps:u64,work_limit:u64)->Result<CompositeOutput,String>{
        self.render_bounded_with_holdout(plate,camera,world_override,temporal_taps,work_limit,None)
    }
    /// Sharp scalar native foreground occlusion; the map is borrowed only
    /// for this exact picture and never cached or used for light rays.
    pub(crate) fn render_holdout(&mut self,plate:Frame,camera:Camera,world_override:Option<&[[[f64;4];4]]>,map:&holdout::Map)->Result<CompositeOutput,String>{
        if !self.textures.is_empty()||self.environment.is_some(){return Err("foreground holdout first profile requires scalar opaque materials without environment probe".into())}
        map.validate(plate.w,plate.h,&self.opts)?;
        self.render_bounded_with_holdout(plate,camera,world_override,1,MAX_TRAVERSAL,Some(map))
    }
    /// Plan7-only internal entry. No legacy scalar or ordinary environment
    /// entry implicitly accepts a reviewed map. Enforce the actual retained
    /// immutable assets, one borrowed map, and exact plate/temporal floor.
    fn validate_environment_holdout(&self,plate:&Frame,map:&holdout::Map,held:bool)->Result<(),String>{
        if self.textures.is_empty()||self.environment.is_none(){
            return Err("integrated foreground holdout requires immutable typed textures and prepared environment probe".into())
        }
        map.validate(plate.w,plate.h,&self.opts)?;
        let pixels=plate.w.checked_mul(plate.h).ok_or("foreground holdout canvas overflow")?;
        let mandatory=holdout::mandatory_environment_workspace(self.mandatory_immutable_asset_bytes()?,pixels,map.retained_bytes()?,held)?;
        let limit=crate::resource_limits::current().memory_bytes.min(crate::guard::BUDGET.load(std::sync::atomic::Ordering::Relaxed) as u64);
        if mandatory as u64>limit{return Err("limit_exceeded: immutable material mips, environment, foreground holdout and plate/temporal workspace exceed session memory budget".into())}
        Ok(())
    }
    pub(crate) fn render_environment_holdout(&mut self,plate:Frame,camera:Camera,world_override:Option<&[[[f64;4];4]]>,map:&holdout::Map)->Result<CompositeOutput,String>{
        self.validate_environment_holdout(&plate,map,false)?;
        self.render_bounded_with_holdout(plate,camera,world_override,1,MAX_TRAVERSAL,Some(map))
    }
    fn render_bounded_with_holdout(&mut self,plate:Frame,camera:Camera,world_override:Option<&[[[f64;4];4]]>,temporal_taps:u64,work_limit:u64,holdout:Option<&holdout::Map>)->Result<CompositeOutput,String>{
        self.render_bounded_with_projection(plate,camera,world_override,temporal_taps,work_limit,holdout,None)
    }
    /// Transient reviewed off-axis gate: no gate stored on Sequence or Scene.
    /// Explicit sharp scalar-only first profile; use the existing serial
    /// renderer and identical primary/shadow query/work accounting.
    pub(crate) fn render_offaxis_sharp(&mut self,plate:Frame,camera:Camera,world_override:Option<&[[[f64;4];4]]>,gate:&NativePinholeGate)->Result<CompositeOutput,String>{
        self.render_bounded_with_projection(plate,camera,world_override,1,MAX_TRAVERSAL,None,Some(gate))
    }
    fn render_bounded_with_projection(&mut self,plate:Frame,camera:Camera,world_override:Option<&[[[f64;4];4]]>,temporal_taps:u64,work_limit:u64,holdout:Option<&holdout::Map>,gate:Option<&NativePinholeGate>)->Result<CompositeOutput,String>{
        let reviewed_rays=if let Some(gate)=gate{
            if temporal_taps!=1||holdout.is_some()||self.opts.pixel_grid!=1||!self.textures.is_empty()||self.environment.is_some(){
                return Err("reviewed off-axis native render requires sharp scalar pixel_grid=1, no temporal taps, foreground holdout, textures or environment".into())
            }
            Some(CameraRays::new_with_gate(&camera,plate.w,plate.h,gate)?)
        }else{None};
        self.release_for_workspace(plate.w.saturating_mul(plate.h).saturating_mul(64));
        let worlds=world_override.unwrap_or(&self.base_worlds);
        if worlds.len()!=self.scene.nodes.len(){return Err("native composite frame node worlds must exactly match scene node count".into());}
        if self.cached.as_ref().is_some_and(|c|!same_worlds(&c.worlds,worlds)){self.cached=None;}
        self.scene.camera=camera;
        for (node,world) in self.scene.nodes.iter_mut().zip(worlds){node.world=*world;}
        let pixels=validate_frame(&self.scene,&plate,&self.opts)?;
        if self.environment.is_some(){
            let mandatory=self.mandatory_immutable_asset_bytes()?.checked_add(pixels.checked_mul(16).ok_or("native environment plate bytes overflow")?).ok_or("native environment and plate workspace overflow")?;
            let limit=crate::resource_limits::current().memory_bytes.min(crate::guard::BUDGET.load(std::sync::atomic::Ordering::Relaxed) as u64);
            if mandatory as u64>limit{return Err("limit_exceeded: immutable texture/environment and opaque plate workspace exceed session memory budget".into());}
        }
        let new_plane=if self.lights.is_none(){Some(Plane::new(&self.opts.receiver)?)}else{None};
        let camera=match reviewed_rays{
            Some(rays)=>rays,
            None=>CameraRays::new(&self.scene.camera,plate.w,plate.h)?,
        };
        if let Some(plane)=new_plane{
            self.lights=Some(Lighting::new(&self.scene,&self.opts,plane)?);
            self.stats.lighting_builds+=1;
        }else{self.stats.lighting_reuses+=1;}
        let lights=self.lights.as_ref().ok_or("native composite sequence lighting not prepared")?;
        let samples=check_rays(pixels,&self.opts,lights,temporal_taps)?;
        if let Some(cached)=&self.cached{
            self.stats.geometry_reuses+=1;
            return render_prepared_with_holdout(plate,&self.opts,&self.textures,&camera,lights,&cached.geometry,samples,work_limit,holdout,self.environment.as_ref(),gate.is_some());
        }
        let geometry=Geometry::compile(&self.scene,&self.textures, &[])?;
        self.stats.geometry_compilations+=1;
        // This is the same conservative allocation upper estimate already
        // used by Geometry::compile, not a claimed exact resident byte count.
        let bound=geometry.as_ref().map_or(0,|g|g.normals.len().saturating_mul(224)
            .saturating_add(g.index.triangles().saturating_mul(480)));
        let bound=bound.saturating_add(worlds.len().saturating_mul(std::mem::size_of::<[[f64;4];4]>()));
        let light_bytes=lights.retained_bytes();
        let retain_cap=Self::retention_cap();
        if (bound.saturating_add(light_bytes) as u64)<=retain_cap&&crate::resource_limits::reserve(pixels.saturating_mul(64)).is_ok(){
            self.cached=Some(CachedGeometry {worlds:worlds.to_vec(),geometry,accounted_bytes:bound});
            render_prepared_with_holdout(plate,&self.opts,&self.textures,&camera,lights,&self.cached.as_ref().unwrap().geometry,samples,work_limit,holdout,self.environment.as_ref(),gate.is_some())
        }else{
            self.stats.geometry_not_retained+=1;
            // Large geometry remains ephemeral, as in the original one-frame path.
            let out=render_prepared_with_holdout(plate,&self.opts,&self.textures,&camera,lights,&geometry,samples,work_limit,holdout,self.environment.as_ref(),gate.is_some());
            if light_bytes as u64>retain_cap { self.lights=None; }
            out
        }
    }
}
fn empty_band_stats(environment:bool)->CompositeStats{
    CompositeStats{
        beauty:Stats::default(),
        receiver:shadow_catcher::Stats{receiver_pixels:0,changed_pixels:0,receiver_subsamples:0,
            shadow_rays:0,blocked_rays:0,area_samples:0,traversal_work:0,caster_triangles:0},
        plate_subsamples:0,receiver_hidden_cg_subsamples:0,traversal_work:0,parallel_execution:None,plate_holdout:None,environment_shaded_subsamples:environment.then_some(0),
    }
}
fn merge_dynamic(dst:&mut CompositeStats,src:&CompositeStats)->Result<(),String>{
    // Only integer dynamic counters reduce across stripes. Geometry/sample
    // metadata (area, aperture, triangle counts) is set once on the parent.
    macro_rules! sum {($x:expr,$y:expr)=>{$x=$x.checked_add($y).ok_or("native composite counter overflow")?;}}
    sum!(dst.beauty.covered_pixels,src.beauty.covered_pixels);
    sum!(dst.beauty.covered_subsamples,src.beauty.covered_subsamples);
    sum!(dst.beauty.primary_rays,src.beauty.primary_rays);
    sum!(dst.beauty.shadow_rays,src.beauty.shadow_rays);
    sum!(dst.beauty.blocked_rays,src.beauty.blocked_rays);
    sum!(dst.beauty.traversal_work,src.beauty.traversal_work);
    sum!(dst.beauty.textured_subsamples,src.beauty.textured_subsamples);
    sum!(dst.receiver.receiver_pixels,src.receiver.receiver_pixels);
    sum!(dst.receiver.changed_pixels,src.receiver.changed_pixels);
    sum!(dst.receiver.receiver_subsamples,src.receiver.receiver_subsamples);
    sum!(dst.receiver.shadow_rays,src.receiver.shadow_rays);
    sum!(dst.receiver.blocked_rays,src.receiver.blocked_rays);
    sum!(dst.receiver.traversal_work,src.receiver.traversal_work);
    sum!(dst.plate_subsamples,src.plate_subsamples);
    sum!(dst.receiver_hidden_cg_subsamples,src.receiver_hidden_cg_subsamples);
    match (&mut dst.environment_shaded_subsamples,src.environment_shaded_subsamples){
        (Some(dst),Some(n))=>{sum!(*dst,n);},
        (None,None)=>{},
        _=>return Err("internal: native environment stripe statistics missing".into()),
    }
    Ok(())
}
fn render_prepared(
    plate:Frame,opts:&CompositeOptions,textures:&TextureSet,camera:&CameraRays,
    lights:&Lighting,geometry:&Option<Geometry>,samples:u64,work_limit:u64,
)->Result<CompositeOutput,String>{
    render_prepared_policy(plate,opts,textures,camera,lights,geometry,samples,work_limit,parallel::Policy::requested())
}
fn render_prepared_with_holdout(
    plate:Frame,opts:&CompositeOptions,textures:&TextureSet,camera:&CameraRays,
    lights:&Lighting,geometry:&Option<Geometry>,samples:u64,work_limit:u64,
    holdout:Option<&holdout::Map>,environment:Option<&EnvironmentLighting>,force_serial:bool,
)->Result<CompositeOutput,String>{
    if holdout.is_some()||force_serial{
        // Registered foreground and initial reviewed off-axis sharp profiles
        // deliberately bypass opt-in bands; they use the same serial math.
        render_prepared_policy_and_holdout(plate,opts,textures,camera,lights,geometry,samples,work_limit,None,holdout,environment)
    }else if environment.is_some(){
        render_prepared_policy_and_holdout(plate,opts,textures,camera,lights,geometry,samples,work_limit,parallel::Policy::requested(),None,environment)
    }else{
        render_prepared(plate,opts,textures,camera,lights,geometry,samples,work_limit)
    }
}
fn render_prepared_policy(
    plate:Frame,opts:&CompositeOptions,textures:&TextureSet,camera:&CameraRays,
    lights:&Lighting,geometry:&Option<Geometry>,samples:u64,work_limit:u64,
    policy:Option<parallel::Policy>,
)->Result<CompositeOutput,String>{
    render_prepared_policy_and_holdout(plate,opts,textures,camera,lights,geometry,samples,work_limit,policy,None,None)
}
fn render_prepared_policy_and_holdout(
    mut plate:Frame,opts:&CompositeOptions,textures:&TextureSet,camera:&CameraRays,
    lights:&Lighting,geometry:&Option<Geometry>,samples:u64,work_limit:u64,
    policy:Option<parallel::Policy>,holdout:Option<&holdout::Map>,environment:Option<&EnvironmentLighting>,
)->Result<CompositeOutput,String>{
    if holdout.is_some()&&policy.is_some(){return Err("foreground holdout is serial-only".into());}
    let (w,h)=(plate.w,plate.h);
    let beauty_beams=&lights.beauty_beams;
    let receiver_beams=&lights.receiver_beams;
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
        plate_subsamples: 0, receiver_hidden_cg_subsamples: 0, traversal_work: 0, parallel_execution:None,
        plate_holdout:holdout.map(|_|holdout::Stats::default()),
        environment_shaded_subsamples:environment.map(|_|0),
    };
    let mut work=work_limit;
    let mut start=0;
    let total=w*h;
    let differential=camera.differential();
    if let Some(policy)=policy{
        let mut execution=BandExecution{requested_workers:policy.workers,max_workers:1,..BandExecution::default()};
        // One closest query then exactly one exclusive shade OR transfer
        // branch per subpixel. Every beam can launch at most one any-hit.
        // Cap each disjoint worker's complete possible charge before it runs.
        let query=geometry.as_ref().map_or(0,|g|g.index.max_query_work());
        if let Some(cost)=parallel::per_pixel(query,samples,beauty_beams.len().max(receiver_beams.len())){
            while let Some(wave)=parallel::plan(total-start,work,cost,policy){
                if !parallel::admit_stacks(wave.workers,total){break}
                crate::guard::check();
                let end=start+wave.pixels;
                let results=parallel::run(&mut plate.d[start*4..end*4],start,wave,cost,|at,data,credit|{
                    let mut local=empty_band_stats(environment.is_some());let mut left=credit;
                    render_band(data,w,at,opts,textures,camera,lights,geometry,samples,differential,&mut local,&mut left,None,environment)?;
                    let spent=credit-left;
                    if local.beauty.traversal_work.checked_add(local.receiver.traversal_work)!=Some(spent){
                        return Err("internal: native composite stripe charge accounting".into());
                    }
                    Ok((local,spent))
                })?;
                let mut spent=0u64;
                for (local,actual) in results{
                    spent=spent.checked_add(actual).ok_or("native composite wave work overflow")?;
                    merge_dynamic(&mut stats,&local)?;
                }
                if spent>wave.credits{return Err("internal: native composite wave exceeded admitted work".into())}
                work=work.checked_sub(spent).ok_or("internal: native composite wave exceeded remaining work")?;
                execution.waves+=1;execution.max_workers=execution.max_workers.max(wave.workers);
                execution.parallel_pixels+=wave.pixels;
                execution.max_wave_admitted_work=execution.max_wave_admitted_work.max(wave.credits);
                execution.max_stack_and_overhead_bytes=execution.max_stack_and_overhead_bytes.max(parallel::stack_bytes(wave.workers).unwrap_or(0));
                execution.max_estimated_loader_queue_margin_bytes=execution.max_estimated_loader_queue_margin_bytes.max(parallel::loader_margin(total).unwrap_or(0));
                start=end;
                crate::guard::check();
            }
        }
        // Inadequate worst-case credits or stack headroom: original serial
        // renderer, full remaining global work, only the untouched suffix.
        execution.serial_pixels=total-start;
        stats.parallel_execution=Some(execution);
    }
    render_band(&mut plate.d[start*4..],w,start,opts,textures,camera,lights,geometry,samples,differential,&mut stats,&mut work,holdout,environment)?;
    stats.traversal_work=work_limit-work;
    Ok(CompositeOutput{frame:plate,stats})
}

/// A contiguous owned pixel slice, with absolute original canvas position.
/// The original per-pixel arithmetic/ray/sample order is unchanged.
fn render_band(
    data:&mut[f32],w:usize,start_pixel:usize,
    opts:&CompositeOptions,textures:&TextureSet,camera:&CameraRays,
    lights:&Lighting,geometry:&Option<Geometry>,samples:u64,differential:[V3;2],
    stats:&mut CompositeStats,work:&mut u64,holdout:Option<&holdout::Map>,environment:Option<&EnvironmentLighting>,
)->Result<(),String>{
    let plane=&lights.plane;
    let beauty_beams=&lights.beauty_beams;
    let receiver_beams=&lights.receiver_beams;
    let receiver_ambient=environment.map_or(opts.ambient_irradiance,|e|e.receiver_irradiance);
    if data.is_empty(){return Ok(())}
    let end=start_pixel+data.len()/4;
    for y in start_pixel/w..=(end-1)/w {
        crate::guard::check();
        let first_x=start_pixel.saturating_sub(y*w);
        let last_x=(end-y*w).min(w);
        for x in first_x..last_x {
            let i = (y * w + x - start_pixel) * 4;
            let src = [data[i] as f64, data[i + 1] as f64, data[i + 2] as f64];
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
                    let receiver = plane.hit_depth(ray.origin, ray.direction, ray.t_min);
                    let start_work = *work;
                    stats.beauty.primary_rays += 1;
                    let hit = match geometry {
                        Some(g) if camera.near <= ray.t_max => g.closest(&ray, work)?,
                        _ => None,
                    };
                    // A native foreground holdout participates only in
                    // primary visibility. Keep the old full ray query and
                    // numeric tie policy for CG/receiver; do not use the
                    // photographed map as a light caster or multiply a
                    // second shadow into original foreground pixels.
                    if let Some(z)=holdout.and_then(|m|m.depth(y*w+x)){
                        let t=camera.ray_parameter_from_camera_z(direction,z)?;
                        let cg=hit.as_ref().map(|h|h.t);
                        let recv=receiver.map(|(t,_)|t);
                        if holdout::wins(t,cg,recv){
                            let st=stats.plate_holdout.as_mut().ok_or("foreground holdout statistics missing")?;
                            st.winning_holdout_subsamples+=1;
                            if cg.is_some_and(|t|recv.is_none_or(|r|t<r)){st.suppressed_cg_subsamples+=1;}
                            else if recv.is_some(){st.suppressed_receiver_subsamples+=1;}
                            stats.beauty.traversal_work+=start_work-*work;
                            for j in 0..3{plate_weight[j]+=1.;}
                            stats.plate_subsamples+=1;
                            continue;
                        }
                    }
                    if let (Some(g), Some(hit)) = (geometry, &hit) {
                        if receiver.is_none_or(|(z, _)| hit.t < z) {
                            let p = g.surface(hit, &ray, differential, opts.pixel_grid, textures)?;
                            if p.textured { stats.beauty.textured_subsamples += 1; }
                            let mut value = shade(&p, g, beauty_beams, &[], &MeshLights::default(), opts.ambient_irradiance, &mut stats.beauty, work)?;
                            if let Some(e)=environment{
                                // Direct beams already evaluated with their
                                // exact BVH visibility and zero ambient. Add
                                // one distant probe contribution at this
                                // actual sampled texture/normal/view. No
                                // separate background/alpha or ray pass.
                                let indirect=e.probe.radiance(&p.material,p.n,p.view,p.ao)?.total();
                                for j in 0..3{value[j]+=indirect[j];}
                                *stats.environment_shaded_subsamples.as_mut().ok_or("native environment statistics missing")?+=1;
                            }
                            for j in 0..3 { rgb[j] += value[j]; }
                            cg_count += 1;
                            stats.beauty.traversal_work += start_work - *work;
                            continue;
                        }
                        stats.receiver_hidden_cg_subsamples += 1;
                    }
                    stats.beauty.traversal_work += start_work - *work;
                    let transfer = if let Some((_z, p)) = receiver {
                        if !bounded_vec(p) {
                            return Err("invalid_receiver: projected point outside supported world bounds".into());
                        }
                        recv_count += 1;
                        let start = *work;
                        let value = shadow_catcher::transfer_at(p, plane.n, receiver_beams, receiver_ambient,
                            geometry.as_ref().map(|g| &g.index), &mut stats.receiver, work)?;
                        stats.receiver.traversal_work += start - *work;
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
                data[i + j] = out as f32;
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod sequence_tests {
    use super::*;
    use serde_json::json;
    fn fixture()->(Scene,CompositeOptions){
        let scene:Scene=serde_json::from_value(json!({
            "sources":[{"kind":"primitive","primitive":{"kind":"sphere","radius":0.7,"longitude_slices":16,"latitude_slices":8}}],
            "nodes":[{"source":0,"material":0,"world":[[1,0,0,0],[0,1,0,0],[0,0,1,2],[0,0,0,1]]}],
            "materials":[{"albedo":[0.15,0.55,0.3],"metallic":0.25,"roughness":0.45,"base":null,"metal_rough":null,"occlusion":null,"normal":null,"ao_strength":1,"normal_scale":1,"double_sided":false}],
            "lights":[{"kind":"directional","travel_direction":[0.7,0.2,1],"radiance":[2.,1.5,0.8]}],
            "camera":{"eye":[0,0,0],"pan":0,"tilt":0,"roll":0,"sensor_height":1,"focal_length":1,"near":0.1}
        })).unwrap();
        let opts:CompositeOptions=serde_json::from_value(json!({"receiver":{"center":[0,0,4],"normal":[0,0,-1],"u_axis":[1,0,0],"half_size":[10,10]},"ambient_irradiance":[0.3,0.4,0.5],"pixel_grid":2})).unwrap();(scene,opts)
    }
    fn plate(i:usize)->Frame{
        let mut p=Frame::new(17,13);
        for (j,x) in p.d.chunks_exact_mut(4).enumerate(){x.copy_from_slice(&[2.+i as f32/32.,-0.25+j as f32/512.,0.8,1.]);}p
    }
    fn exact_dynamic(a:&CompositeOutput,b:&CompositeOutput){
        assert_eq!(a.frame.d.len(),b.frame.d.len());
        assert!(a.frame.d.iter().zip(&b.frame.d).all(|(x,y)|x.to_bits()==y.to_bits()),"parallel float pixels changed");
        let mut sa=serde_json::to_value(&a.stats).unwrap();
        let mut sb=serde_json::to_value(&b.stats).unwrap();
        sa.as_object_mut().unwrap().remove("parallel_execution");
        sb.as_object_mut().unwrap().remove("parallel_execution");
        assert_eq!(sa,sb,"parallel ray/visibility/actual work counters changed");
    }
    #[test]
    fn parallel_closed_probe_matches_serial_and_preserves_actual_integer_work(){
        use super::super::super::environment_probe::{Bake,Config,Encoding,Orientation};
        let (mut scene,mut opts)=fixture();opts.ambient_irradiance=[0.;3];opts.pixel_grid=2;
        scene.materials[0].metallic=1.;scene.materials[0].roughness=0.5;
        let mut hdr=Frame::new(16,8);for px in hdr.d.chunks_exact_mut(4){px.copy_from_slice(&[2.,4.,8.,1.]);}
        let config=Config{encoding:Encoding::SceneLinearRec709RelativeRadiance,orientation:Orientation::NorthMinusWorldY,
            reference_white_nits:100.,intensity:1.,yaw_degrees:37.,bake:Bake{irradiance_width:16,prefilter_width:32,levels:4,brdf_lut_size:16,samples:64}};
        let env=EnvironmentLighting::new(PreparedProbe::prepare(hdr,config,0,100.).unwrap(),&opts).unwrap();
        let textures=TextureSet::prepare(&[],0).unwrap();let geometry=Geometry::compile(&scene,&textures, &[]).unwrap();
        let lights=Lighting::new(&scene,&opts,Plane::new(&opts.receiver).unwrap()).unwrap();let camera=CameraRays::new(&scene.camera,17,13).unwrap();
        let samples=check_rays(17*13,&opts,&lights,1).unwrap();
        let serial=render_prepared_policy_and_holdout(plate(0),&opts,&textures,&camera,&lights,&geometry,samples,MAX_TRAVERSAL,None,None,Some(&env)).unwrap();
        let parallel=render_prepared_policy_and_holdout(plate(0),&opts,&textures,&camera,&lights,&geometry,samples,MAX_TRAVERSAL,Some(parallel::Policy{workers:3,min_pixels:1,target_pixels:7}),None,Some(&env)).unwrap();
        exact_dynamic(&serial,&parallel);
        assert!(serial.stats.beauty.covered_subsamples>0);
        assert_eq!(serial.stats.environment_shaded_subsamples,Some(serial.stats.beauty.covered_subsamples));
        assert!(parallel.stats.parallel_execution.as_ref().unwrap().parallel_pixels>0);
        // The existing matched receiver-fill control has identical direct
        // visibility and transfer; only actual CG receiver shading changes.
        let mut control=opts.clone();control.ambient_irradiance=env.receiver_irradiance;
        let without=render_prepared_policy(plate(0),&control,&textures,&camera,&lights,&geometry,samples,MAX_TRAVERSAL,None).unwrap();
        assert_eq!(serial.stats.traversal_work,without.stats.traversal_work);
        assert_eq!(serial.stats.receiver.changed_pixels,without.stats.receiver.changed_pixels);
        assert!(serial.frame.d.iter().zip(&without.frame.d).any(|(a,b)|a.to_bits()!=b.to_bits()));
        assert!(serde_json::to_value(&without.stats).unwrap().get("environment_shaded_subsamples").is_none());
        assert!(EnvironmentLighting::new(env.probe,&control).err().unwrap().contains("double-counted"));
    }
    #[test]
    fn parallel_bands_exact_textured_signed_hdr_and_shared_work_limit(){
        use crate::threed::{scene_texture::{Domain,Source,TextureInput,Transform,Transfer},texture_material::{Slot,Wrap}};
        let (mut scene,mut opts)=fixture();
        let make=|rgba8,domain|TextureInput{source:Source::Rgba8{width:2,height:2,rgba8},domain,transform:Transform::default()};
        let inputs=vec![
            make(vec![128,64,192,255,200,50,20,255,30,220,90,255,220,200,60,255],Domain::Color{gamut_id:0,transfer:Transfer::Srgb}),
            make(vec![128,64,160,255,255,192,20,255,80,64,255,255,220,140,96,255],Domain::Data),
            make(vec![128,128,255,255,192,128,237,255,64,128,237,255,128,192,237,255],Domain::Data),
        ];
        let slot=|image|Slot{image,wrap_s:Wrap::Repeat,wrap_t:Wrap::Clamp,linear:true};
        scene.materials[0].base=Some(slot(0));scene.materials[0].metal_rough=Some(slot(1));
        scene.materials[0].occlusion=Some(slot(1));scene.materials[0].normal=Some(slot(2));
        let prepared=TextureSet::prepare(&inputs,0).unwrap();
        let geometry=Geometry::compile(&scene,&prepared, &[]).unwrap();
        let make_plate=||{let mut p=plate(0);p.d[0]=-0.;p.d[1]=-0.25;p};
        let mut tight_tail=false;
        for grid in [1,2,4]{
            opts.pixel_grid=grid;
            let lights=Lighting::new(&scene,&opts,Plane::new(&opts.receiver).unwrap()).unwrap();
            let camera=CameraRays::new(&scene.camera,17,13).unwrap();
            let samples=check_rays(17*13,&opts,&lights,1).unwrap();
            let render=|work,policy|render_prepared_policy(make_plate(),&opts,&prepared,&camera,&lights,&geometry,samples,work,policy);
            let serial=render(MAX_TRAVERSAL,None).unwrap();
            assert!(serial.stats.beauty.textured_subsamples>0);
            assert!(serde_json::to_value(&serial.stats).unwrap().get("parallel_execution").is_none());
            for workers in [2,3,4]{
                let policy=parallel::Policy{workers,min_pixels:1,target_pixels:7};
                let actual=render(MAX_TRAVERSAL,Some(policy)).unwrap();
                exact_dynamic(&serial,&actual);
                let x=actual.stats.parallel_execution.as_ref().unwrap();
                assert!(x.waves>0&&x.max_workers>=2&&x.parallel_pixels>0,"actual band workers required");
                assert_eq!(x.parallel_pixels+x.serial_pixels,17*13);
            }
            // Use exactly the measured serial charge, not an inflated
            // allowance. Worst-case wave admission may switch to a serial
            // untouched suffix; no false cap refusal, same actual work.
            let policy=parallel::Policy{workers:3,min_pixels:1,target_pixels:7};
            let tight=render(serial.stats.traversal_work,Some(policy)).unwrap();
            exact_dynamic(&serial,&tight);
            let x=tight.stats.parallel_execution.as_ref().unwrap();
            tight_tail|=x.parallel_pixels>0&&x.serial_pixels>0;
            assert_eq!(x.parallel_pixels+x.serial_pixels,17*13);
            let cap=serial.stats.traversal_work-1;
            let a=render(cap,None).err().unwrap();
            let b=render(cap,Some(policy)).err().unwrap();
            assert_eq!(a,b);assert!(b.contains("traversal work budget"));
        }
        assert!(tight_tail,"actual strict budget test must exercise parallel-to-serial suffix");
    }
    #[test]
    fn foreground_holdout_v1_never_enters_parallel_stripe_reduction(){
        let (scene,mut opts)=fixture();opts.pixel_grid=1;
        let textures=TextureSet::prepare(&[],0).unwrap();
        let geometry=Geometry::compile(&scene,&textures, &[]).unwrap();
        let lights=Lighting::new(&scene,&opts,Plane::new(&opts.receiver).unwrap()).unwrap();
        let camera=CameraRays::new(&scene.camera,17,13).unwrap();
        let samples=check_rays(17*13,&opts,&lights,1).unwrap();
        let no_foreground=holdout::Map::from_registered(17,13,vec![[0.;4];17*13]).unwrap();
        let both=render_prepared_policy_and_holdout(plate(0),&opts,&textures,&camera,&lights,&geometry,samples,
            MAX_TRAVERSAL,Some(parallel::Policy{workers:2,min_pixels:1,target_pixels:7}),Some(&no_foreground),None);
        assert!(both.err().unwrap().contains("serial-only"));
        let sharp=render_prepared_policy(plate(0),&opts,&textures,&camera,&lights,&geometry,samples,MAX_TRAVERSAL,None).unwrap();
        let actual=render_prepared_with_holdout(plate(0),&opts,&textures,&camera,&lights,&geometry,samples,MAX_TRAVERSAL,Some(&no_foreground),None,false).unwrap();
        assert!(actual.frame.d.iter().zip(&sharp.frame.d).all(|(x,y)|x.to_bits()==y.to_bits()));
        assert!(actual.stats.parallel_execution.is_none());
        assert_eq!(actual.stats.plate_holdout.as_ref().unwrap().winning_holdout_subsamples,0);
        let mut comparable=serde_json::to_value(&actual.stats).unwrap();
        comparable.as_object_mut().unwrap().remove("plate_holdout");
        assert_eq!(comparable,serde_json::to_value(&sharp.stats).unwrap());
    }
    #[test]
    fn parallel_bands_stack_refusal_serial_fallback_and_cumulative_tap_allowance(){
        let (scene,opts)=fixture();
        let textures=TextureSet::prepare(&[],0).unwrap();
        let geometry=Geometry::compile(&scene,&textures, &[]).unwrap();
        let lights=Lighting::new(&scene,&opts,Plane::new(&opts.receiver).unwrap()).unwrap();
        let camera=CameraRays::new(&scene.camera,17,13).unwrap();
        let samples=check_rays(17*13,&opts,&lights,2).unwrap();
        let serial=render_prepared_policy(plate(0),&opts,&textures,&camera,&lights,&geometry,samples,MAX_TRAVERSAL,None).unwrap();
        let policy=parallel::Policy{workers:4,min_pixels:1,target_pixels:5};
        // Prepared immutable data and owned plate already exist. An optional
        // thread stack allowance that won't fit must not reject serial work.
        let owned=plate(0);
        let mut lim=crate::resource_limits::current();lim.memory_bytes=0;
        let refused={
            let _scope=crate::resource_limits::install(lim);
            render_prepared_policy(owned,&opts,&textures,&camera,&lights,&geometry,samples,serial.stats.traversal_work,Some(policy)).unwrap()
        };
        exact_dynamic(&serial,&refused);
        let t=refused.stats.parallel_execution.as_ref().unwrap();
        assert_eq!((t.max_workers,t.parallel_pixels,t.serial_pixels),(1,0,17*13));
        // Plan3 passes each sequential tap the frame's remaining actual
        // traversal budget. Independent bands must preserve that contract.
        let one=serial.stats.traversal_work;assert!(one>0);
        let mut left=2*one;
        for _ in 0..2{
            let tap=render_prepared_policy(plate(0),&opts,&textures,&camera,&lights,&geometry,samples,left,Some(policy)).unwrap();
            exact_dynamic(&serial,&tap);left-=tap.stats.traversal_work;
        }
        assert_eq!(left,0);
        let denied=render_prepared_policy(plate(0),&opts,&textures,&camera,&lights,&geometry,samples,one-1,Some(policy)).err().unwrap();
        assert!(denied.contains("traversal work budget"));
    }

    #[test]
    fn immutable_sequence_geometry_and_light_reuse_matches_every_fresh_pixel_and_stat(){
        let (scene,opts)=fixture();let base=vec![scene.nodes[0].world];
        let mut shifted=base.clone();shifted[0][0][3]=0.31;
        let mut negative_zero=shifted.clone();negative_zero[0][0][1]=-0.0;
        assert!(!same_worlds(&shifted,&negative_zero));
        let worlds=[&base,&base,&shifted,&shifted,&negative_zero,&negative_zero,&base];
        let mut sequence=Sequence::new(scene.clone(),opts.clone()).unwrap();
        let mut covered=false;let mut outputs=Vec::new();
        for (i,world) in worlds.into_iter().enumerate(){
            // Camera and input plate change each frame, independently of BVH.
            let cam=Camera{eye:[i as f64*0.035,0.,0.],pan:i as f64*0.55,..scene.camera};
            let mut fresh=scene.clone();fresh.camera=cam;fresh.nodes[0].world=world[0];
            let expected=render(&fresh,plate(i),&opts).unwrap();
            let actual=sequence.render(plate(i),cam,Some(world.as_slice())).unwrap();
            assert!(actual.frame.d.iter().zip(&expected.frame.d).all(|(a,b)|a.to_bits()==b.to_bits()),"frame {i} changed");
            assert_eq!(serde_json::to_value(&actual.stats).unwrap(),serde_json::to_value(&expected.stats).unwrap());
            covered|=actual.stats.beauty.covered_subsamples>0;outputs.push(actual.frame.d);
        }
        assert!(covered&&outputs[0]!=outputs[1]&&outputs[1]!=outputs[2]);
        assert_eq!(sequence.stats.geometry_compilations,4,"exact world change, including signed zero, invalidates");
        assert_eq!(sequence.stats.geometry_reuses,3);
        assert_eq!(sequence.stats.lighting_builds,1);
        assert_eq!(sequence.stats.lighting_reuses,6);
        assert_eq!(sequence.stats.geometry_not_retained,0);
    }
    #[test]
    fn sequence_rechecks_frame_errors_and_drops_cache_before_pressure_or_transform_rebuild(){
        let (scene,opts)=fixture();let mut seq=Sequence::new(scene.clone(),opts.clone()).unwrap();
        let first=seq.render(plate(0),scene.camera,None).unwrap();assert!(seq.cached.is_some());
        // Only the session-local limit changes, not the process/global allocator.
        let mut limit=crate::resource_limits::current();limit.memory_bytes=0;
        {let _scope=crate::resource_limits::install(limit);seq.release_for_workspace(17*13*64);}
        assert!(seq.cached.is_none()&&seq.lights.is_none());assert_eq!(seq.stats.memory_evictions,1);
        let again=seq.render(plate(0),scene.camera,None).unwrap();assert_eq!(again.frame.d,first.frame.d);assert_eq!(seq.stats.geometry_compilations,2);
        let mut invalid=vec![scene.nodes[0].world];invalid[0][3][3]=2.;
        assert!(seq.render(plate(0),scene.camera,Some(&invalid)).is_err());assert!(seq.cached.is_none(),"changed invalid transform drops old cached geometry before validation");
        let bad_camera=Camera{near:-1.,..scene.camera};assert!(seq.render(plate(0),bad_camera,None).is_err());
        let mut p=plate(0);p.d[3]=0.5;assert!(seq.render(p,scene.camera,None).is_err());
        let mut limit=crate::resource_limits::current();limit.max_samples=1;
        {let _scope=crate::resource_limits::install(limit);assert!(seq.render(plate(0),scene.camera,None).is_err(),"per-frame ray limit cannot be bypassed by warm lighting");}
        let recovered=seq.render(plate(0),scene.camera,None).unwrap();assert_eq!(recovered.frame.d,first.frame.d);assert_eq!(seq.stats.geometry_compilations,3);
    }
    #[test]
    fn downstream_registered_workspace_evicts_warm_and_preserves_fresh_equivalence() {
        let (scene,opts)=fixture();
        let mut seq=Sequence::new(scene.clone(),opts.clone()).unwrap();
        let first=seq.render(plate(0),scene.camera,None).unwrap();
        assert!(seq.cached.is_some());
        // Actual shared strict-reader accounting for nominal 256x256 F32
        // RGBA PIZ tiles, even a 17x13 clipped tile. The former 64B/pixel
        // heuristic admits retention at a budget that rejects this readback.
        let required=crate::color::exr_channels::registered_workspace_bytes(17*13,256*256*16,1).unwrap();
        assert_eq!(required,6_298_552);
        let mut limit=crate::resource_limits::current();
        limit.memory_bytes=(required-1) as u64;
        {
            let _scope=crate::resource_limits::install(limit);
            assert!(crate::resource_limits::reserve(17*13*64).is_ok());
            assert!(crate::resource_limits::reserve(required).is_err());
            assert!(seq.release_for_workspace(required));
        }
        assert!(seq.cached.is_none()&&seq.lights.is_none());
        let cold=render(&scene,plate(0),&opts).unwrap();
        let again=seq.render(plate(0),scene.camera,None).unwrap();
        assert_eq!(first.frame.d,cold.frame.d);
        assert_eq!(again.frame.d,cold.frame.d);
        assert_eq!(seq.stats.memory_evictions,1);
        // A late typed reader reserve refusal drops retained resources and
        // repeats the same immutable read once. Non-memory errors do not retry.
        let mut attempts=0;
        let verified=seq.verify_readback(|| {
            attempts+=1;
            if attempts==1 { Err("memory_bytes=123 exceeded".into()) }
            else { Ok(again.frame.d.clone()) }
        }).unwrap();
        assert_eq!(attempts,2);
        assert_eq!(verified,cold.frame.d);
        assert!(seq.cached.is_none()&&seq.lights.is_none());
        assert_eq!(seq.stats.memory_evictions,2);
        let _=seq.render(plate(0),scene.camera,None).unwrap();
        let mut attempts=0;
        let bad:Result<(),String>=seq.verify_readback(|| {
            attempts+=1;
            Err("registered alpha metadata conflict".into())
        });
        assert_eq!(bad.unwrap_err(),"registered alpha metadata conflict");
        assert_eq!(attempts,1);
        assert!(seq.cached.is_some());
    }

    #[test]
    fn immutable_textured_sequence_matches_fresh_render_all_bits_and_uv_motion() {
        use crate::threed::{scene_texture::{Domain, Source, TextureInput, Transform, Transfer},texture_material::{Slot,Wrap}};
        let (mut scene,opts)=fixture();
        let make=|rgba8,domain|TextureInput{source:Source::Rgba8{width:2,height:2,rgba8},domain,transform:Transform::default()};
        let inputs=vec![
            make(vec![128,64,192,255,200,50,20,255,30,220,90,255,220,200,60,255],Domain::Color{gamut_id:0,transfer:Transfer::Srgb}),
            make(vec![128,64,160,255,255,192,20,255,80,64,255,255,220,140,96,255],Domain::Data),
            make(vec![128,128,255,255,192,128,237,255,64,128,237,255,128,192,237,255],Domain::Data),
        ];
        let slot=|image|Slot{image,wrap_s:Wrap::Repeat,wrap_t:Wrap::Clamp,linear:true};
        let scalar=scene.clone();
        scene.materials[0].base=Some(slot(0));
        scene.materials[0].metal_rough=Some(slot(1));
        scene.materials[0].occlusion=Some(slot(1));
        scene.materials[0].normal=Some(slot(2));
        assert!(Sequence::new(scene.clone(),opts.clone()).is_err(),"legacy scalar constructor does not silently load textures");
        assert!(Sequence::new_with_textures(scene.clone(),opts.clone(),TextureSet::prepare(&inputs,0).unwrap(),1).is_err(),"working color basis must match prepared set");
        let prepared=TextureSet::prepare(&inputs,0).unwrap();
        assert_eq!(prepared.working_gamut(),0);
        let mut sequence=Sequence::new_with_textures(scene.clone(),opts.clone(),TextureSet::prepare(&inputs,0).unwrap(),0).unwrap();
        let base=vec![scene.nodes[0].world];let mut shifted=base.clone();shifted[0][0][3]=0.31;
        let scalar_pixels=render(&scalar,plate(0),&opts).unwrap().frame.d;
        for (i,worlds) in [&base,&base,&shifted,&shifted].into_iter().enumerate(){
            let cam=Camera{eye:[i as f64*0.025,0.,0.],pan:i as f64*0.6,..scene.camera};
            let mut fresh=scene.clone();fresh.camera=cam;fresh.nodes[0].world=worlds[0];
            let expected=render_textured(&fresh,plate(i),&opts,&prepared).unwrap();
            let actual=sequence.render(plate(i),cam,Some(worlds.as_slice())).unwrap();
            assert!(actual.frame.d.iter().zip(&expected.frame.d).all(|(a,b)|a.to_bits()==b.to_bits()),"textured frame {i} differs from fresh geometry/UV evaluation");
            assert_eq!(serde_json::to_value(&actual.stats).unwrap(),serde_json::to_value(&expected.stats).unwrap());
            assert!(actual.stats.beauty.textured_subsamples>0);
            if i==0{assert_ne!(actual.frame.d,scalar_pixels);}
        }
        let stats=sequence.finish();
        assert_eq!((stats.geometry_compilations,stats.geometry_reuses),(2,2));
        assert_eq!((stats.lighting_builds,stats.lighting_reuses),(1,3));
    }

}
