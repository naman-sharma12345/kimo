//! Immutable distant environment-light preparation for native scene-linear CG.
//! No file loading, scene/project mutation, display transform, ray tracing,
//! sensor/lens reconstruction, or implicit color-space interpretation.
//! Input must already be reviewed opaque relative-radiance Rec.709 RGBA f32.
//! Uses existing deterministic GGX split-sum integration, with a separately
//! defined perceptual-roughness grid (legacy CPU raster IBL is untouched).
use super::{ibl::{self, BrdfLut, EnvMap, IblSet}, pbr::Material, vertex_stream::unit};
use crate::effects::Frame;
use std::{f64::consts::PI, mem::size_of, sync::atomic::Ordering};

const MAX_SOURCE_WIDTH: usize = 2048;
const MAX_SOURCE_RADIANCE: f64 = 1e9;
const MAX_INTENSITY: f64 = 1000.;
// Keep even the highest possible fully unoccluded cosine irradiance inside
// the existing bounded nonnegative native ambient-irradiance convention.
const MAX_IRRADIANCE: f64 = 1e9;
const MAX_BAKE_TERMS: u64 = 24_000_000;
// Small upper admission margin for fixed structs, checked temporary scalars,
// vector headers and allocator metadata. Not an observed peak-memory claim.
const PREPARE_FIXED_MARGIN: usize = 64 * 1024;

/// Typed declaration: the incoming Frame has already been deliberately
/// prepared in this exact basis. KIMOPX by itself carries no such semantics.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Encoding { SceneLinearRec709RelativeRadiance }
/// Source row zero is the north pole (world -Y); source U=.5 is probe +X.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Orientation { NorthMinusWorldY }
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Bake {
    pub(crate) irradiance_width: usize,
    pub(crate) prefilter_width: usize,
    pub(crate) levels: usize,
    pub(crate) brdf_lut_size: usize,
    pub(crate) samples: usize,
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Config {
    pub(crate) encoding: Encoding,
    pub(crate) orientation: Orientation,
    pub(crate) reference_white_nits: f64,
    /// Artist-declared scene-relative radiance scale, not calibrated lux.
    pub(crate) intensity: f64,
    /// Positive turns world +X toward probe +Z. Applies to BOTH shading
    /// directions and the receiver normal; source image is never flipped.
    pub(crate) yaw_degrees: f64,
    pub(crate) bake: Bake,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Workspace {
    pub(crate) source_pixels: usize,
    /// Canonical KIMOPX01 header and RGBA32F sample bytes, for producer use.
    pub(crate) source_encoded_bytes: usize,
    pub(crate) source_rgb_bytes: usize,
    pub(crate) baked_payload_bytes: usize,
    pub(crate) baked_level_headers_bytes: usize,
    pub(crate) baked_polar_metadata_bytes: usize,
    pub(crate) bake_terms: u64,
    /// Upper admission for source read+decoded frame+temporary RGB payload.
    /// Future reviewed producer can reject before reading source bytes.
    pub(crate) source_decode_workspace_bytes: usize,
    /// Additional working storage after the caller owns its source Frame.
    /// Prepared maps and raw RGB counted together, fixed margin explicit.
    pub(crate) preparation_additional_bytes: usize,
}
fn power_range(x: usize, min: usize, max: usize) -> bool {
    x.is_power_of_two() && (min..=max).contains(&x)
}
fn mul(x: usize, y: usize) -> Result<usize,String> {
    x.checked_mul(y).ok_or_else(|| "environment probe workspace overflow".into())
}
fn add(x: usize, y: usize) -> Result<usize,String> {
    x.checked_add(y).ok_or_else(|| "environment probe workspace overflow".into())
}
impl Workspace {
    /// Exact checked payload sizes plus explicit conservative fixed margin.
    /// No implicit lowering of the requested map resolution or sample count.
    pub(crate) fn plan(width: usize, height: usize, bake: Bake) -> Result<Self,String> {
        if !(16..=MAX_SOURCE_WIDTH).contains(&width) || height.checked_mul(2) != Some(width) {
            return Err("environment probe requires exact 2:1 equirectangular raster, width 16..2048".into());
        }
        if !power_range(bake.irradiance_width,16,128) || !power_range(bake.prefilter_width,32,256)
            || !(4..=12).contains(&bake.levels) || !power_range(bake.brdf_lut_size,16,128)
            || !power_range(bake.samples,64,512) {
            return Err("environment probe bake sizes: power-of-two irradiance16..128, prefilter32..256, LUT16..128, 4..12 levels and power-of-two samples64..512 required".into());
        }
        let source_pixels=mul(width,height)?;
        let irradiance=mul(bake.irradiance_width,bake.irradiance_width/2)?;
        let prefiltered=mul(mul(bake.prefilter_width,bake.prefilter_width/2)?,bake.levels)?;
        let maps=add(irradiance,prefiltered)?;
        let lut=mul(bake.brdf_lut_size,bake.brdf_lut_size)?;
        let output_texels=add(maps,lut)?;
        let terms=u64::try_from(mul(output_texels,bake.samples)?).map_err(|_|"environment probe bake term overflow")?;
        let limits=crate::resource_limits::current();
        if source_pixels as u64>limits.max_pixels || output_texels as u64>limits.max_pixels {
            return Err("limit_exceeded: environment probe source or total prepared texels exceed session max_pixels".into());
        }
        if terms>MAX_BAKE_TERMS.min(limits.max_samples) {
            return Err("limit_exceeded: environment probe GGX/LUT/irradiance bake terms exceed 24000000 or session max_samples".into());
        }
        let source_frame_bytes=mul(source_pixels,size_of::<[f32;4]>())?;
        let source_encoded_bytes=add(16,source_frame_bytes)?;
        let source_rgb_bytes=mul(source_pixels,size_of::<[f32;3]>())?;
        let baked_payload_bytes=add(mul(maps,size_of::<[f32;3]>())?,mul(lut,size_of::<[f32;2]>())?)?;
        let baked_level_headers_bytes=mul(bake.levels,size_of::<EnvMap>())?;
        let baked_polar_metadata_bytes=mul(add(bake.levels,1)?,size_of::<Poles>())?;
        if baked_payload_bytes>ibl::MAX_IBL_BAKE_BYTES {
            return Err("limit_exceeded: environment probe baked IBL exceeds 128 MiB".into());
        }
        let source_decode_workspace_bytes=add(add(add(source_encoded_bytes,source_frame_bytes)?,source_rgb_bytes)?,PREPARE_FIXED_MARGIN)?;
        let preparation_additional_bytes=add(add(add(add(source_rgb_bytes,baked_payload_bytes)?,baked_level_headers_bytes)?,baked_polar_metadata_bytes)?,PREPARE_FIXED_MARGIN)?;
        Ok(Self {source_pixels,source_encoded_bytes,source_rgb_bytes,baked_payload_bytes,baked_level_headers_bytes,baked_polar_metadata_bytes,bake_terms:terms,
            source_decode_workspace_bytes,preparation_additional_bytes})
    }
}
impl Config {
    pub(crate) fn validate(self, working_gamut:usize, plate_reference_white_nits:f64)->Result<(),String>{
        match (self.encoding,self.orientation){(Encoding::SceneLinearRec709RelativeRadiance,Orientation::NorthMinusWorldY)=>{}}
        if working_gamut!=0 || !self.reference_white_nits.is_finite() || !(1. ..=10000.).contains(&self.reference_white_nits)
            || self.reference_white_nits.to_bits()!=plate_reference_white_nits.to_bits() {
            return Err("environment probe requires declared scene-linear Rec.709 and exact plate reference-white mapping (no implicit conversion)".into());
        }
        if !self.intensity.is_finite() || !(0. ..=MAX_INTENSITY).contains(&self.intensity) ||
            !self.yaw_degrees.is_finite() || !(-180. ..=180.).contains(&self.yaw_degrees) {
            return Err("environment probe finite intensity 0..1000 and yaw -180..180 degrees required".into());
        }
        Ok(())
    }
}
fn empty<T>(count:usize)->Result<Vec<T>,String>{
    let mut v=Vec::new();v.try_reserve_exact(count).map_err(|_|"environment probe allocation failed".to_owned())?;Ok(v)
}
#[derive(Clone, Copy)]
struct Alignment { sin:f64,cos:f64 }
impl Alignment {
    fn new(yaw:f64)->Self {let(sin,cos)=yaw.to_radians().sin_cos();Self{sin,cos}}
    fn direction(self,d:[f64;3])->[f64;3] {
        [self.cos*d[0]-self.sin*d[2],-d[1],self.sin*d[0]+self.cos*d[2]]
    }
}
fn alpha(roughness:f64)->f64 { (roughness*roughness).max(0.001) }
fn roughness_floor()->f64 { 0.001_f64.sqrt() }
fn lut_roughness(t:f64)->f64 { let min=roughness_floor(); min+(1.-min)*t }
fn roughness_coordinate(r:f64)->f64 { let min=roughness_floor(); ((r.max(min)-min)/(1.-min)).clamp(0.,1.) }
fn dot(a:[f64;3],b:[f64;3])->f64{a.iter().zip(b).map(|(a,b)|a*b).sum()}

/// The legacy IblSet grid is linear in alpha at texel centers: the first
/// level at 8 mips is alpha=.0625, too blurred for near-mirror surfaces.
/// Only this PRIVATE prepared probe set uses perceptual-roughness endpoint
/// levels r_i=r_min+(1-r_min)*i/(levels-1), alpha_i=max(.001,r_i²), and LUT
/// row centers use the same mapping. r_min=sqrt(.001) is the native GGX
/// floor: all authored roughness below it selects the exact floor lobe.
/// The source and existing `IblSet::bake`/raster callers are NOT changed.
fn bake_perceptual(env:&EnvMap, spec:Bake)->Result<IblSet,String>{
    let irradiance=ibl::irradiance_map(env,spec.irradiance_width,spec.irradiance_width/2,spec.samples)?;
    let mut prefiltered=empty(spec.levels)?;
    for i in 0..spec.levels {
        crate::guard::check();
        let r=lut_roughness(i as f64/(spec.levels-1) as f64);
        prefiltered.push(ibl::prefiltered_map(env,spec.prefilter_width,spec.prefilter_width/2,alpha(r),spec.samples)?);
    }
    let n=spec.brdf_lut_size;
    let mut texels=empty(mul(n,n)?)?;
    for y in 0..n {
        crate::guard::check();
        let r=lut_roughness((y as f64+0.5)/n as f64);
        for x in 0..n {
            let nv=(x as f64+0.5)/n as f64;
            let [scale,bias]=ibl::integrate_brdf(nv,alpha(r),spec.samples)?;
            texels.push([scale as f32,bias as f32]);
        }
    }
    let maps=IblSet {irradiance,prefiltered,lut:BrdfLut{size:n,texels}};
    maps.validate()?;
    Ok(maps)
}
/// A latitude-longitude image has a unique geometric pole, not a different
/// continuation of every first/last-row longitude. Existing EnvMap sampler
/// clamps latitude, so exact pole lookups depend on arbitrary atan2(0,0).
/// Precompute each polar answer by averaging its one equally spaced azimuth
/// row, then interpolate continuously across ONLY the half-texel polar cap.
/// All interior bilinear sampling and legacy IBL/raster storage stay intact.
#[derive(Clone,Copy)]
struct Poles {north:[f64;3],south:[f64;3]}
impl Poles {
    fn prepare(map:&EnvMap)->Self {
        let mean=|row:&[[f32;3]]| {
            let mut sums=[0.;3];for px in row {for k in 0..3{sums[k]+=f64::from(px[k]);}}
            sums.map(|v|v/row.len() as f64)
        };
        Self{north:mean(&map.texels[..map.width]),south:mean(&map.texels[(map.height-1)*map.width..map.height*map.width])}
    }
    fn sample(self,map:&EnvMap,direction:[f64;3])->Result<[f64;3],String>{
        let n=unit(direction)?;
        let v=n[1].clamp(-1.,1.).acos()/PI*map.height as f64;
        let cap=if v<0.5{Some((self.north,2.*v))}else if v>map.height as f64-0.5{
            Some((self.south,2.*(map.height as f64-v)))
        }else{None};
        if let Some((pole,t))=cap {
            if t==0. {return Ok(pole);}
            let row=map.sample_validated(direction)?;
            Ok(std::array::from_fn(|k|pole[k]*(1.-t)+row[k]*t))
        } else {map.sample_validated(direction)}
    }
}
fn allocated_bytes(maps:&IblSet)->Result<usize,String>{
    let mut bytes=mul(maps.irradiance.texels.capacity(),size_of::<[f32;3]>())?;
    bytes=add(bytes,mul(maps.prefiltered.capacity(),size_of::<EnvMap>())?)?;
    for m in &maps.prefiltered {bytes=add(bytes,mul(m.texels.capacity(),size_of::<[f32;3]>())?)?;}
    add(bytes,mul(maps.lut.texels.capacity(),size_of::<[f32;2]>())?)
}
/// Prepared environment contribution, separated to keep material AO entirely
/// on indirect diffuse. No receiver/ambient/direct-light double application.
#[derive(Clone,Copy,Debug,PartialEq)]
pub(crate) struct Contribution {pub(crate) diffuse:[f64;3],pub(crate) specular:[f64;3]}
impl Contribution {
    pub(crate) fn total(self)->[f64;3] {std::array::from_fn(|i|self.specular[i]+self.diffuse[i])}
}
/// Mandatory immutable per-shot radiance data, not optional reusable geometry
/// retention. The only future consumer should share `&PreparedProbe` across
/// spatial pixels and held-plate taps; no file/reread/lazy mutable cache.
pub(crate) struct PreparedProbe {
    maps:IblSet,
    irradiance_poles:Poles,
    prefiltered_poles:Vec<Poles>,
    config:Config,
    alignment:Alignment,
    workspace:Workspace,
    retained_bytes:usize,
}
impl PreparedProbe {
    /// Consume a verified opaque scene-linear Rec.709 Frame. Ownership lets
    /// us immediately discard the full interleaved source after copying RGB.
    /// `workspace` permits native caller to check aggregate frame/probe
    /// mandatory allocations before opening the verified source file.
    pub(crate) fn prepare(frame:Frame,config:Config,working_gamut:usize,plate_reference_white_nits:f64)->Result<Self,String>{
        config.validate(working_gamut,plate_reference_white_nits)?;
        let workspace=Workspace::plan(frame.w,frame.h,config.bake)?;
        let count=workspace.source_pixels;
        if mul(count,4)?!=frame.d.len() {return Err("environment probe RGBA32F shape mismatch".into());}
        for (i,p) in frame.d.chunks_exact(4).enumerate(){
            if i%65536==0{crate::guard::check();}
            if p[3]!=1. || p[..3].iter().any(|v|!v.is_finite()||*v<0.|| f64::from(*v)>MAX_SOURCE_RADIANCE|| f64::from(*v)*config.intensity*PI>MAX_IRRADIANCE) {
                return Err("environment probe requires finite opaque alpha1 nonnegative HDR radiance, bounded source and scaled irradiance".into());
            }
        }
        // With a library caller there may not be an allocator tracking the
        // Frame; check intrinsic minimum as well as actual additional headroom.
        let limit=crate::resource_limits::current().memory_bytes.min(crate::guard::BUDGET.load(Ordering::Relaxed) as u64);
        let intrinsic=add(mul(frame.d.capacity(),size_of::<f32>())?,workspace.preparation_additional_bytes)?;
        if intrinsic as u64>limit{return Err("limit_exceeded: environment probe source plus preparation workspace exceeds session memory budget".into());}
        crate::resource_limits::reserve(workspace.preparation_additional_bytes)?;
        let mut rgb=empty(count)?;
        for (i,p) in frame.d.chunks_exact(4).enumerate(){
            if i%65536==0{crate::guard::check();}
            rgb.push([p[0],p[1],p[2]]); // exact f32 copy; no gamma, gain or clipping
        }
        let env=EnvMap {width:frame.w,height:frame.h,texels:rgb};
        drop(frame);
        let maps=bake_perceptual(&env,config.bake)?;
        drop(env);
        let irradiance_poles=Poles::prepare(&maps.irradiance);
        let mut prefiltered_poles=empty(maps.prefiltered.len())?;
        for m in &maps.prefiltered {prefiltered_poles.push(Poles::prepare(m));}
        let pole_bytes=mul(add(prefiltered_poles.capacity(),1)?,size_of::<Poles>())?;
        let retained_bytes=add(allocated_bytes(&maps)?,pole_bytes)?;
        if retained_bytes>add(add(add(workspace.baked_payload_bytes,workspace.baked_level_headers_bytes)?,workspace.baked_polar_metadata_bytes)?,PREPARE_FIXED_MARGIN)? {
            return Err("limit_exceeded: prepared environment probe exceeds admitted retained storage".into());
        }
        Ok(Self {maps,irradiance_poles,prefiltered_poles,config,alignment:Alignment::new(config.yaw_degrees),workspace,retained_bytes})
    }
    pub(crate) fn workspace(&self)->Workspace {self.workspace}
    pub(crate) fn config(&self)->Config {self.config}
    pub(crate) fn retained_bytes(&self)->usize {self.retained_bytes}
    fn sample_prefiltered(&self,r:[f64;3],roughness:f64)->Result<[f64;3],String>{
        let count=self.maps.prefiltered.len();
        let x=roughness_coordinate(roughness)*(count-1) as f64;
        let a=x.floor() as usize;let b=(a+1).min(count-1);let t=x-a as f64;
        let lo=self.prefiltered_poles[a].sample(&self.maps.prefiltered[a],r)?;
        if a==b || t==0. {return Ok(lo);}
        let hi=self.prefiltered_poles[b].sample(&self.maps.prefiltered[b],r)?;
        Ok(std::array::from_fn(|j|lo[j]*(1.-t)+hi[j]*t))
    }
    /// Cosine-integrated irradiance (not divided by pi), in exact probe and
    /// working RGB units. Receiver transfer may use this as unoccluded fill;
    /// it is NOT a shadow map or a local/CG reflection result.
    pub(crate) fn receiver_irradiance(&self,world_normal:[f64;3])->Result<[f64;3],String>{
        let n=self.alignment.direction(unit(world_normal)?);
        let v=self.irradiance_poles.sample(&self.maps.irradiance,n)?.map(|x|x*self.config.intensity);
        if v.iter().any(|x|!x.is_finite()||*x<0.||*x>MAX_IRRADIANCE){return Err("environment probe irradiance invalid or overflow".into());}
        Ok(v)
    }
    /// Diffuse and specular split-sum incident probe contribution on the
    /// actual sampled opaque material. No global illumination/path tracing,
    /// no environment visibility, no scene/plate background painting.
    /// Borrow-only and allocation-free after the single preparation.
    pub(crate) fn radiance(&self,m:&Material,world_normal:[f64;3],world_view:[f64;3],ao:f64)->Result<Contribution,String>{
        if m.albedo.iter().any(|v|!v.is_finite()||!(0. ..=1.).contains(v))||!m.metallic.is_finite()||!(0. ..=1.).contains(&m.metallic)
            ||!m.roughness.is_finite()||!(0.001 ..=1.).contains(&m.roughness)||!ao.is_finite()||!(0. ..=1.).contains(&ao){
            return Err("environment probe requires bounded opaque albedo/metallic/roughness and diffuse AO 0..1".into());
        }
        let n=unit(self.alignment.direction(unit(world_normal)?))?;
        let v=unit(self.alignment.direction(unit(world_view)?))?;
        let nv=dot(n,v);
        if nv<=0. {return Ok(Contribution{diffuse:[0.;3],specular:[0.;3]});}
        // Existing BRDF integration, but the PRIVATE LUT's second coordinate
        // is perceptual roughness, not alpha. Scale/bias stay GGX-weighted.
        let [scale,bias]=self.maps.lut.sample_validated(nv,roughness_coordinate(m.roughness))?;
        let reflection=std::array::from_fn(|j|2.*nv*n[j]-v[j]);
        let pf=self.sample_prefiltered(reflection,m.roughness)?;
        let irr=self.irradiance_poles.sample(&self.maps.irradiance,n)?;
        let mut diffuse=[0.;3];let mut specular=[0.;3];
        for j in 0..3{
            let f0=0.04*(1.-m.metallic)+m.albedo[j]*m.metallic;
            let f=(f0*scale+bias).clamp(0.,1.);
            specular[j]=pf[j]*f*self.config.intensity;
            diffuse[j]=irr[j]/PI*m.albedo[j]*(1.-m.metallic)*(1.-f)*ao*self.config.intensity;
        }
        if diffuse.iter().chain(specular.iter()).any(|v|!v.is_finite()||*v<0.||*v>f32::MAX as f64){return Err("environment probe scene-linear radiance overflow".into());}
        Ok(Contribution{diffuse,specular})
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn cfg()->Config {Config{encoding:Encoding::SceneLinearRec709RelativeRadiance,orientation:Orientation::NorthMinusWorldY,
        reference_white_nits:100.,intensity:1.25,yaw_degrees:0.,bake:Bake{irradiance_width:16,prefilter_width:32,levels:5,brdf_lut_size:32,samples:128}}}
    fn solid(c:[f32;3])->Frame {
        let mut p=Frame::new(16,8);for x in p.d.chunks_exact_mut(4){x.copy_from_slice(&[c[0],c[1],c[2],1.]);}p
    }
    fn directional_field()->Frame{
        let mut p=Frame::new(64,32);
        for y in 0..p.h {for x in 0..p.w{
            let theta=(y as f64+0.5)*PI/p.h as f64;
            let phi=((x as f64+0.5)/p.w as f64-0.5)*2.*PI;
            let d=[theta.sin()*phi.cos(),theta.cos(),theta.sin()*phi.sin()];
            p.d[(y*p.w+x)*4..(y*p.w+x+1)*4].copy_from_slice(&[(2.+d[1]) as f32,(2.+d[2]) as f32,(2.+d[0]) as f32,1.]);
        }}p
    }
    fn metal(roughness:f64)->Material {Material{albedo:[0.5,0.75,0.9],metallic:1.,roughness}}
    fn rel(got:f64,want:f64,err:f64){assert!((got-want).abs()<=want.abs().max(1e-8)*err,"got {got}, expected {want}, relative band {err}");}
    fn close(got:f64,want:f64,err:f64){assert!((got-want).abs()<=err,"got {got}, expected {want}, absolute band {err}");}

    #[test]
    fn reviewed_probe_workspace_exact_bounds_refuses_without_quality_fallback() {
        let b=Bake{irradiance_width:16,prefilter_width:32,levels:4,brdf_lut_size:16,samples:64};
        let w=Workspace::plan(64,32,b).unwrap();
        assert_eq!(w.source_pixels,2048);assert_eq!(w.source_encoded_bytes,32784);assert_eq!(w.source_rgb_bytes,24576);
        assert_eq!(w.baked_payload_bytes,28160);assert_eq!(w.bake_terms,155648);
        assert_eq!(w.baked_level_headers_bytes,4*size_of::<EnvMap>());assert_eq!(w.baked_polar_metadata_bytes,5*size_of::<Poles>());
        assert_eq!(w.source_decode_workspace_bytes,32784+32768+24576+PREPARE_FIXED_MARGIN);
        assert_eq!(w.preparation_additional_bytes,24576+28160+4*size_of::<EnvMap>()+5*size_of::<Poles>()+PREPARE_FIXED_MARGIN);
        assert!(Workspace::plan(64,31,b).is_err());assert!(Workspace::plan(4096,2048,b).is_err());
        let huge=Bake{irradiance_width:128,prefilter_width:256,levels:12,brdf_lut_size:128,samples:512};
        assert!(Workspace::plan(16,8,huge).unwrap_err().contains("bake terms"));
        assert!(Workspace::plan(16,8,Bake{samples:63,..b}).is_err());
        let c=Config{bake:b,..cfg()};let frame=solid([1.;3]);
        let mut limits=crate::resource_limits::current();limits.memory_bytes=(16*8*16+Workspace::plan(16,8,b).unwrap().preparation_additional_bytes-1) as u64;
        let s=crate::resource_limits::install(limits);
        assert!(PreparedProbe::prepare(frame,c,0,100.).err().unwrap().contains("workspace exceeds session"));drop(s);
        let mut limits=crate::resource_limits::current();limits.max_samples=155647;
        let s=crate::resource_limits::install(limits);assert!(Workspace::plan(64,32,b).unwrap_err().contains("session max_samples"));drop(s);
        let mut limits=crate::resource_limits::current();limits.max_pixels=2047;
        let s=crate::resource_limits::install(limits);assert!(Workspace::plan(64,32,b).unwrap_err().contains("max_pixels"));drop(s);
    }
    #[test]
    fn reviewed_probe_no_color_or_alpha_guess_and_no_invalid_radiance() {
        let c=cfg();
        assert!(PreparedProbe::prepare(solid([1.;3]),c,1,100.).err().unwrap().contains("Rec.709"));
        assert!(PreparedProbe::prepare(solid([1.;3]),c,0,203.).err().unwrap().contains("reference-white"));
        assert!(PreparedProbe::prepare(solid([1.;3]),Config{yaw_degrees:f64::NAN,..c},0,100.).is_err());
        assert!(PreparedProbe::prepare(solid([1.;3]),Config{intensity:1001.,..c},0,100.).is_err());
        for x in [f32::NAN,f32::INFINITY,-0.001,1e10,1e9] {
            assert!(PreparedProbe::prepare(solid([x,1.,1.]),c,0,100.).err().unwrap().contains("bounded source"));
        }
        let mut p=solid([1.;3]);p.d[3]=0.5;assert!(PreparedProbe::prepare(p,c,0,100.).err().unwrap().contains("opaque alpha1"));
        let mut p=solid([1.;3]);p.d.pop();assert!(PreparedProbe::prepare(p,c,0,100.).err().unwrap().contains("shape mismatch"));
    }
    /// Independent hemispheric midpoint quadrature of the GGX BRDF integral.
    /// Does not call native sample(), IBL LUT, prefilter or sampling helpers.
    /// Cell measure dω=dφ*dμ. This deliberately tests the APPROXIMATE
    /// split-sum against direct integration, not exact path-traced parity.
    fn direct_constant_oracle(m:&Material,nv:f64,l:[f64;3],gain:f64,ao:f64)->Contribution{
        let (nt,np)=(120,160);let (mut d,mut s)=([0.;3],[0.;3]);
        let a=(m.roughness*m.roughness).max(0.001);let aa=a*a;let vx=(1.-nv*nv).sqrt();
        for i in 0..nt {
            let mu=(i as f64+0.5)/nt as f64;let z=(1.-mu*mu).sqrt();
            for j in 0..np {
                let phi=2.*PI*(j as f64+0.5)/np as f64;
                let h=[z*phi.cos()+vx,z*phi.sin(),mu+nv];
                let len=(h[0]*h[0]+h[1]*h[1]+h[2]*h[2]).sqrt();
                let nh=h[2]/len;let vh=(vx*h[0]+nv*h[2])/len;
                let distribution=aa/(PI*(nh*nh*(aa-1.)+1.).powi(2));
                let visibility=0.5/(mu*(nv*nv*(1.-aa)+aa).sqrt()+nv*(mu*mu*(1.-aa)+aa).sqrt());
                let w=mu*(2.*PI/(nt*np) as f64);
                for k in 0..3 {
                    let f0=0.04*(1.-m.metallic)+m.albedo[k]*m.metallic;
                    let f=f0+(1.-f0)*(1.-vh).powi(5);
                    d[k]+=(1.-m.metallic)*(1.-f)*m.albedo[k]/PI*w;
                    s[k]+=f*distribution*visibility*w;
                }
            }
        }
        Contribution{diffuse:std::array::from_fn(|k|d[k]*l[k]*gain*ao),specular:std::array::from_fn(|k|s[k]*l[k]*gain)}
    }
    #[test]
    fn constant_hdr_probe_matches_independent_hemisphere_and_preserves_ao_specular() {
        fn need_sync<T:Send+Sync>(){}
        need_sync::<PreparedProbe>();
        let c=cfg();let p=PreparedProbe::prepare(solid([2.,4.,8.]),c,0,100.).unwrap();
        assert_eq!(p.config(),c);let w=p.workspace();
        assert!(p.retained_bytes()>=w.baked_payload_bytes+w.baked_level_headers_bytes+w.baked_polar_metadata_bytes);
        for (got,want) in p.receiver_irradiance([0.,-1.,0.]).unwrap().into_iter().zip([2.*PI*1.25,4.*PI*1.25,8.*PI*1.25]){rel(got,want,2e-6);}
        let m=Material{albedo:[0.3,0.5,0.7],metallic:0.35,roughness:0.55};let normal=[0.,-1.,0.];let view=[0.6,-0.8,0.];
        let exact=direct_constant_oracle(&m,0.8,[2.,4.,8.],1.25,0.6);
        // Independent Python midpoint transcription witnessed these values,
        // with 120x160 quadrature. Tight bands are deliberately per component.
        for (a,b) in exact.diffuse.into_iter().zip([0.25394487419810846,0.7782967183900483,1.9883094638019725]){close(a,b,2e-12);}
        for (a,b) in exact.specular.into_iter().zip([0.2831268752880161,0.864742146223685,2.326461083742683]){close(a,b,2e-12);}
        let got=p.radiance(&m,normal,view,0.6).unwrap();let unoccluded=p.radiance(&m,normal,view,1.).unwrap();let zero=p.radiance(&m,normal,view,0.).unwrap();
        assert_eq!(got.specular,unoccluded.specular);assert_eq!(got.specular,zero.specular);assert_eq!(zero.diffuse,[0.;3]);
        for k in 0..3{
            rel(got.diffuse[k],exact.diffuse[k],0.065);rel(got.specular[k],exact.specular[k],0.01);rel(got.total()[k],exact.total()[k],0.035);
            rel(got.diffuse[k],0.6*unoccluded.diffuse[k],1e-14);
        }
        assert!(got.total()[2]>4.,"HDR output must remain above display white");
        let mirror=metal(0.001);let at=p.radiance(&mirror,normal,normal,0.).unwrap();
        let floor=p.radiance(&metal(roughness_floor()),normal,normal,1.).unwrap();assert_eq!(at,floor,"same exact clamped GGX roughness for all authors below floor, specular unaffected by AO");
        for k in 0..3{rel(at.specular[k],[2.,4.,8.][k]*1.25*mirror.albedo[k],0.015);}
        assert_eq!(at.diffuse,[0.;3]);assert_eq!(p.radiance(&m,normal,[0.,1.,0.],1.).unwrap().total(),[0.;3]);
        assert!(p.radiance(&m,[0.;3],view,1.).is_err());assert!(p.radiance(&m,normal,view,1.01).is_err());
    }
    #[test]
    fn asymmetric_hdr_probe_world_y_down_yaw_and_directional_mirror() {
        let c=Config{intensity:1.,..cfg()};let q=PreparedProbe::prepare(directional_field(),c,0,100.).unwrap();
        let p=PreparedProbe::prepare(directional_field(),Config{yaw_degrees:90.,..c},0,100.).unwrap();
        // Independent analytic integral for L(w)=2+dot(w,b): irradiance
        // 2*pi + (2*pi/3)*dot(n,b). Input channel directions are +Y,+Z,+X
        // in probe space; explicit Kimo world y is down. Finite map/grid/
        // deterministic quadrature approximation allowed, never a sign swap.
        let cases=[([0.,-1.,0.],[1.,0.,0.],[1.,0.,0.]),([1.,0.,0.],[0.,0.,1.],[0.,1.,0.]),
            ([0.,0.,1.],[0.,1.,0.],[0.,0.,-1.]),([0.,1.,0.],[-1.,0.,0.],[-1.,0.,0.])];
        for (world,unrot,rot) in cases {
            let got=q.receiver_irradiance(world).unwrap();let shifted=p.receiver_irradiance(world).unwrap();
            for k in 0..3 {rel(got[k],2.*PI+2.*PI/3.*unrot[k],0.035);rel(shifted[k],2.*PI+2.*PI/3.*rot[k],0.035);}
        }
        // At a geometric pole signed-zero azimuths must not choose different
        // longitude colors. The actual native ray sampler is continuous and
        // unique at north/south, unlike row-only clamping.
        let north=q.receiver_irradiance([0.,-1.,0.]).unwrap();
        assert_eq!(q.receiver_irradiance([-0.,-1.,-0.]).unwrap(),north);
        for d in [[1e-8,-1.,0.],[-1e-8,-1.,0.],[0.,-1.,1e-8],[0.,-1.,-1e-8]] {
            let near=q.receiver_irradiance(d).unwrap();for k in 0..3{close(near[k],north[k],2e-6);}
        }
        let metallic=Material{albedo:[1.;3],metallic:1.,roughness:0.001};
        let a=q.radiance(&metallic,[1.,0.,0.],[1.,0.,0.],1.).unwrap();let b=p.radiance(&metallic,[1.,0.,0.],[1.,0.,0.],1.).unwrap();
        for (got,want) in a.specular.into_iter().zip([2.,2.,3.]){rel(got,want,0.045);}
        for (got,want) in b.specular.into_iter().zip([2.,3.,2.]){rel(got,want,0.045);}
        assert_eq!(a.diffuse,[0.;3]);assert_eq!(b.diffuse,[0.;3]);assert!(a.specular[2]>b.specular[2]+0.8&&b.specular[1]>a.specular[1]+0.8);
        assert_eq!(q.radiance(&metallic,[1.,0.,0.],[1.,0.,0.],1.).unwrap(),a,"immutable repeat");
    }
}
