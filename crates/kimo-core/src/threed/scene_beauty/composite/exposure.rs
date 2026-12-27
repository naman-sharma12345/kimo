//! Joint CG + receiver temporal exposure over one explicitly held opaque
//! source picture. No physical source shutter reconstruction or interpolation.
//! Existing native opaque scalar or typed immutable textured shader runs at
//! each caller-authored camera/world pose. No per-tap texture reprepare.
use super::*;
use serde::{Deserialize, Serialize};
use crate::threed::mesh::Matrix;

const MAX_EVALUATIONS:usize=4096;
#[derive(Clone,Copy,Debug,Deserialize,Serialize)]
#[serde(rename_all="snake_case")]
enum Curve {Box,Triangle}
#[derive(Clone,Copy,Debug,Deserialize,Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Grid {
    cells:u8,
    open_cells:u8,
    length_cells:u8,
    curve:Curve,
}
#[derive(Debug,Deserialize,Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Sample {
    pub(crate) cell:u8,
    pub(crate) camera:Camera,
    // Missing is not equivalent to an explicit null base-world selection.
    #[serde(deserialize_with="required_worlds")]
    pub(crate) node_worlds:Option<Vec<Matrix>>,
}
fn required_worlds<'de,D:serde::Deserializer<'de>>(d:D)->Result<Option<Vec<Matrix>>,D::Error>{
    Option::<Vec<Matrix>>::deserialize(d)
}
#[derive(Clone,Copy,Debug,Serialize)]
pub(crate) struct Weight {pub(crate) num:u32,pub(crate) den:u32}
impl Grid {
    pub(crate) fn count(self)->Result<usize,String>{
        if !(2..=8).contains(&self.cells)||self.length_cells<2||self.open_cells.checked_add(self.length_cells).is_none_or(|n|n>self.cells){
            return Err("held plate exposure requires 2..8 grid cells and 2..8 consecutive samples wholly inside the native picture cell".into())
        }
        Ok(usize::from(self.length_cells))
    }
    pub(crate) fn weights(self)->Result<Vec<Weight>,String>{
        let n=self.count()?;
        let w:Vec<u32>=(0..n).map(|j|match self.curve{Curve::Box=>1,Curve::Triangle=>(2*j+1).min(2*n-(2*j+1))as u32}).collect();
        let den=w.iter().sum();Ok(w.into_iter().map(|num|Weight{num,den}).collect())
    }
    pub(crate) fn phase(self,cell:u8)->Result<(u32,u32),String>{
        self.count()?;
        if cell<self.open_cells||cell>=self.open_cells+self.length_cells{return Err("held plate exposure sample outside admitted cell interval".into())}
        Ok((2*u32::from(cell)+1,2*u32::from(self.cells)))
    }
    pub(crate) fn validate_rows(self,scene:&Scene,opts:&CompositeOptions,w:usize,h:usize,frames:usize)->Result<(),String>{
        let taps=self.count()?;
        if frames==0||frames.checked_mul(taps).is_none_or(|n|n>MAX_EVALUATIONS){return Err("held plate exposure total native pose evaluations exceed 4096".into())}
        let pixels=validate_canvas(w,h)?;validate_options(opts)?;
        let lights=Lighting::new(scene,opts,Plane::new(&opts.receiver)?)?;
        check_rays(pixels,opts,&lights,taps as u64)?;
        Ok(())
    }
    pub(crate) fn validate_samples(self,samples:&[Sample],scene:&Scene,w:usize,h:usize)->Result<(),String>{
        if samples.len()!=self.count()?{return Err("held plate exposure needs every exact ordered sample camera/world pose".into())}
        for (j,s) in samples.iter().enumerate(){
            crate::guard::check();
            if usize::from(s.cell)!=usize::from(self.open_cells)+j{return Err("held plate exposure sample cells must exactly match ordered grid".into())}
            CameraRays::new(&s.camera,w,h)?;
            if let Some(worlds)=&s.node_worlds{
                if worlds.len()!=scene.nodes.len()||worlds.iter().any(|m|m[3]!=[0.,0.,0.,1.]||m.iter().flatten().any(|v|!v.is_finite())){
                    return Err("held plate exposure requires complete finite affine node worlds or explicit null base worlds".into())
                }
            }
        }
        Ok(())
    }
}
// Enforce exact alias identity for the legacy per-frame pose fields. Equal
// serialized numeric labels or a different signed zero cannot relabel sample 0.
pub(crate) fn same_camera(camera:Camera,other:Camera)->bool{
    let Camera{eye,pan,tilt,roll,sensor_height,focal_length,near}=camera;
    let a=[eye[0],eye[1],eye[2],pan,tilt,roll,sensor_height,focal_length,near];
    let Camera{eye,pan,tilt,roll,sensor_height,focal_length,near}=other;
    let b=[eye[0],eye[1],eye[2],pan,tilt,roll,sensor_height,focal_length,near];
    a.map(f64::to_bits)==b.map(f64::to_bits)
}
pub(crate) fn first_pose_matches(camera:Camera,worlds:Option<&[Matrix]>,s:&Sample)->bool{
    same_camera(camera,s.camera)&&match(worlds,s.node_worlds.as_deref()){
        (None,None)=>true,(Some(a),Some(b))=>same_worlds(a,b),_=>false
    }
}
#[derive(Serialize)]
pub(crate) struct TapStats {pub(crate) cell:u8,pub(crate) weight:Weight,pub(crate) stats:CompositeStats}
#[derive(Serialize)]
pub(crate) struct ExposureStats {
    pub(crate) taps:Vec<TapStats>,
    pub(crate) cumulative_traversal_work:u64,
    pub(crate) traversal_work_limit:u64,
}
pub(crate) struct Output {pub(crate) frame:Frame,pub(crate) stats:ExposureStats}
/// Additional mandatory resident bytes beyond the held input frame: one
/// mutable tap, RGB64 accumulator and one exact unchanged-bit mask per pixel.
pub(crate) fn extra_workspace(pixels:usize)->Result<usize,String>{
    pixels.checked_mul(16+24+1).ok_or("held plate exposure workspace overflow".into())
}
/// Mandatory resident typed mip storage, held RGBA32F input and all temporal
/// scratch. Optional retained geometry/light storage is deliberately excluded
/// so it can be evicted. The native facility also budgets its raw queue and
/// exact downstream EXR writer/readback workspace separately.
pub(crate) fn mandatory_held_texture_workspace(mip_bytes:usize,pixels:usize)->Result<usize,String>{
    let held=pixels.checked_mul(16).ok_or("held plate texture workspace overflow")?;
    mip_bytes.checked_add(held).and_then(|x|x.checked_add(extra_workspace(pixels).ok()?))
        .ok_or("held plate texture workspace overflow".into())
}
fn check_mandatory_held_texture_workspace(mip_bytes:usize,pixels:usize)->Result<(),String>{
    let mandatory=mandatory_held_texture_workspace(mip_bytes,pixels)?;
    let limit=crate::resource_limits::current().memory_bytes.min(crate::guard::BUDGET.load(std::sync::atomic::Ordering::Relaxed) as u64);
    if mandatory as u64>limit{return Err("limit_exceeded: immutable material mips plus held plate and temporal workspace exceed session memory budget".into())}
    Ok(())
}
struct Accumulator {sum:Vec<[f64;3]>,unchanged:Vec<u8>,total:u32,received:u32}
impl Accumulator {
    fn new(pixels:usize,total:u32)->Result<Self,String>{
        if total==0{return Err("held plate exposure has zero weight".into())}
        let mut sum=Vec::new();sum.try_reserve_exact(pixels).map_err(|_|"held plate exposure sum allocation failed")?;
        sum.resize(pixels,[0.;3]);
        let mut unchanged=Vec::new();unchanged.try_reserve_exact(pixels).map_err(|_|"held plate exposure identity mask allocation failed")?;
        unchanged.resize(pixels,7);Ok(Self{sum,unchanged,total,received:0})
    }
    fn add(&mut self,plate:&Frame,tap:&Frame,w:Weight)->Result<(),String>{
        if w.den!=self.total||w.num==0||self.received.checked_add(w.num).is_none_or(|n|n>self.total)||tap.w!=plate.w||tap.h!=plate.h||tap.d.len()!=plate.d.len()||tap.d.len()!=self.sum.len()*4 {
            return Err("held plate exposure tap shape or weight differs".into())
        }
        crate::color::frame::validate(tap)?;
        for (i,(src,dst)) in plate.d.chunks_exact(4).zip(tap.d.chunks_exact(4)).enumerate(){
            if i%65536==0{crate::guard::check()}
            if dst[3]!=1.{return Err("held plate exposure tap must remain opaque".into())}
            for c in 0..3{
                if src[c].to_bits()!=dst[c].to_bits(){self.unchanged[i]&=!(1<<c);}
                let term=f64::from(dst[c])*f64::from(w.num);
                // Seed from the first actual tap instead of +0 so a run
                // of identical negative zeros stays negative even if its
                // held plate value was different before compositing.
                if self.received==0{self.sum[i][c]=term}else{self.sum[i][c]+=term}
            }
        }
        self.received+=w.num;Ok(())
    }
    fn finish(self,mut plate:Frame)->Result<Frame,String>{
        if self.received!=self.total{return Err("held plate exposure missing sample weight".into())}
        for (i,px) in plate.d.chunks_exact_mut(4).enumerate(){
            if i%65536==0{crate::guard::check()}
            for c in 0..3{
                if self.unchanged[i]&(1<<c)!=0{continue}
                let v=self.sum[i][c]/f64::from(self.total);
                if !v.is_finite()||v.abs()>f64::from(f32::MAX){return Err("held plate exposure radiance overflow".into())}
                px[c]=v as f32;
            }
        }
        crate::color::frame::validate(&plate)?;Ok(plate)
    }
}
impl Sequence {
    /// One verified plate picture held across the exact explicit sample list.
    /// The entire output frame owns one cumulative ray admission and traversal
    /// allowance. No separate tap may reset either allowance or keep images.
    pub(crate) fn render_exposure(&mut self,plate:Frame,grid:Grid,samples:&[Sample])->Result<Output,String>{
        self.render_exposure_bounded(plate,grid,samples,MAX_TRAVERSAL)
    }
    fn render_exposure_bounded(&mut self,plate:Frame,grid:Grid,samples:&[Sample],work_limit:u64)->Result<Output,String>{
        let pixels=validate_frame(&self.scene,&plate,&self.opts)?;
        // Native Plan.3 authoring remains scalar-only. Plan.4 and internal
        // typed callers own validated immutable mips in the same Sequence.
        // Reject the mandatory aggregate even without counting allocation;
        // charge only additional actual scratch to the live-process reserve.
        if !self.textures.is_empty(){check_mandatory_held_texture_workspace(self.mandatory_immutable_asset_bytes()?,pixels)?;}
        grid.validate_samples(samples,&self.scene,plate.w,plate.h)?;
        // Native plan has already preflighted all rows before opening its
        // output. render_bounded also rechecks the full tap count against
        // the actual immutable beams before each renderer invocation.
        let weights=grid.weights()?;
        let extra=extra_workspace(pixels)?;
        self.release_for_workspace(extra);
        crate::resource_limits::reserve(extra)?;
        let mut acc=Accumulator::new(pixels,weights[0].den)?;
        let mut remaining=work_limit;
        let mut stats=Vec::with_capacity(samples.len());
        for (s,w) in samples.iter().zip(weights){
            crate::guard::check();
            self.release_for_workspace(pixels.checked_mul(16).ok_or("held plate tap overflow")?);
            let mut tap=Frame::try_new(plate.w,plate.h)?;
            tap.d.copy_from_slice(&plate.d);
            let out=self.render_bounded(tap,s.camera,s.node_worlds.as_deref(),samples.len() as u64,remaining)?;
            remaining=remaining.checked_sub(out.stats.traversal_work).ok_or("held plate exposure cumulative traversal accounting overflow")?;
            acc.add(&plate,&out.frame,w)?;
            stats.push(TapStats{cell:s.cell,weight:w,stats:out.stats});
            // out.frame drops before the next tap's allocation.
        }
        Ok(Output{frame:acc.finish(plate)?,stats:ExposureStats{taps:stats,cumulative_traversal_work:work_limit-remaining,traversal_work_limit:work_limit}})
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn associated_joint_sample_oracle_and_unchanged_signed_hdr_plate(){
        let plate=Frame{w:2,h:1,d:vec![1.5,0.25,-0.125,1.,f32::MAX,-0.,-0.125,1.]};
        let mut acc=Accumulator::new(2,5).unwrap();
        for (first,n) in [([0.75,0.5,0.125,1.],1),([0.375,0.0625,-0.03125,1.],3),([1.5,0.25,-0.125,1.],1)]{
            let mut d=first.to_vec();d.extend_from_slice(&plate.d[4..]);
            acc.add(&plate,&Frame{w:2,h:1,d},Weight{num:n,den:5}).unwrap();
        }
        let out=acc.finish(plate).unwrap();
        assert_eq!(out.d[..4],[0.675,0.1875,-0.01875,1.]);
        assert_eq!(out.d[4].to_bits(),f32::MAX.to_bits());assert_eq!(out.d[5].to_bits(),(-0f32).to_bits());
        assert_eq!(out.d[6..],[-0.125,1.]);
        let grid=Grid{cells:4,open_cells:0,length_cells:3,curve:Curve::Triangle};
        assert_eq!(grid.weights().unwrap().iter().map(|w|(w.num,w.den)).collect::<Vec<_>>(),[(1,5),(3,5),(1,5)]);
        assert_eq!(grid.phase(2).unwrap(),(5,8));assert!(grid.phase(3).is_err());
        assert!(Grid{open_cells:2,..grid}.count().is_err());
        let camera=serde_json::json!({"eye":[0,0,0],"pan":0,"tilt":0,"roll":0,"sensor_height":1,"focal_length":1,"near":0.1});
        assert!(serde_json::from_value::<Sample>(serde_json::json!({"cell":0,"camera":camera,"node_worlds":null})).unwrap().node_worlds.is_none());
        assert!(serde_json::from_value::<Sample>(serde_json::json!({"cell":0,"camera":camera})).is_err());
    }
    fn fixture()->(Scene,CompositeOptions){
        let world=[[1.,0.,0.,0.],[0.,1.,0.,0.],[0.,0.,1.,2.],[0.,0.,0.,1.]];
        let scene=serde_json::from_value(serde_json::json!({
            "sources":[{"kind":"primitive","primitive":{"kind":"cube","size":[0.5,0.5,0.2],"subdivisions":1}}],
            "nodes":[{"source":0,"world":world,"material":0}],
            "materials":[{"albedo":[0.2,0.4,0.7],"metallic":0.,"roughness":0.5,"base":null,"metal_rough":null,"occlusion":null,"normal":null,"ao_strength":1.,"normal_scale":1.,"double_sided":false}],
            "lights":[{"kind":"directional","travel_direction":[-1.,0.,1.],"radiance":[3.,3.,3.]}],
            "camera":{"eye":[0.,0.,0.],"pan":0.,"tilt":0.,"roll":0.,"sensor_height":1.,"focal_length":1.,"near":0.1}
        })).unwrap();
        let opts=serde_json::from_value(serde_json::json!({"receiver":{"center":[0.,0.,4.],"normal":[0.,0.,-1.],"u_axis":[1.,0.,0.],"half_size":[10.,10.]},"ambient_irradiance":[1.,1.,1.],"pixel_grid":1})).unwrap();
        (scene,opts)
    }
    #[test]
    fn one_output_shares_exact_traversal_allowance_and_cumulative_ray_admission(){
        let (scene,mut opts)=fixture();
        let grid=Grid{cells:2,open_cells:0,length_cells:2,curve:Curve::Box};
        let samples=[Sample{cell:0,camera:scene.camera,node_worlds:None},Sample{cell:1,camera:scene.camera,node_worlds:None}];
        let plate=||Frame{w:3,h:3,d:[1.5,0.25,-0.125,1.].repeat(9)};
        let sharp=super::super::render(&scene,plate(),&opts).unwrap();
        let one=sharp.stats.traversal_work;assert!(one>0);
        let mut seq=Sequence::new(scene.clone(),opts.clone()).unwrap();
        let error=seq.render_exposure_bounded(plate(),grid,&samples,one).err().unwrap();
        assert!(error.contains("traversal work budget"),"{error}");
        let mut seq=Sequence::new(scene.clone(),opts.clone()).unwrap();
        let result=seq.render_exposure_bounded(plate(),grid,&samples,2*one).unwrap();
        assert_eq!(result.stats.cumulative_traversal_work,2*one);
        assert_eq!(result.stats.taps[0].stats.traversal_work,one);
        assert_eq!(result.stats.taps[1].stats.traversal_work,one);
        assert_eq!(result.frame.d.iter().map(|v|v.to_bits()).collect::<Vec<_>>(),sharp.frame.d.iter().map(|v|v.to_bits()).collect::<Vec<_>>());
        opts.pixel_grid=2;
        let three=Grid{cells:4,open_cells:0,length_cells:3,curve:Curve::Triangle};
        // Each 1080p tap fits 48M rays separately, all three do not.
        let err=three.validate_rows(&scene,&opts,1920,1080,1).unwrap_err();
        assert!(err.contains("planned camera/light rays"),"{err}");
        assert!(three.validate_rows(&scene,&opts,32,32,1).is_ok());
        assert!(three.validate_rows(&scene,&opts,32,32,2000).is_err());
    }

    #[test]
    fn typed_exposure_owns_one_material_set_and_matches_independent_fresh_spatial_taps(){
        use crate::threed::{scene_texture::{Domain,Source,TextureInput,Transform,Transfer},texture_material::{Slot,Wrap}};
        let (mut scene,mut opts)=fixture();opts.pixel_grid=2;
        let make=|rgba8,domain|TextureInput{source:Source::Rgba8{width:2,height:2,rgba8},domain,transform:Transform::default()};
        let inputs=vec![
            make(vec![128,64,192,255,200,50,20,255,30,220,90,255,220,200,60,255],Domain::Color{gamut_id:0,transfer:Transfer::Srgb}),
            make(vec![128,64,160,255,255,192,20,255,80,64,255,255,220,140,96,255],Domain::Data),
            make(vec![128,128,255,255,160,128,250,255,95,128,250,255,128,161,250,255],Domain::Data),
        ];
        let slot=|image|Slot{image,wrap_s:Wrap::Mirror,wrap_t:Wrap::Clamp,linear:true};
        let mat=&mut scene.materials[0];mat.base=Some(slot(0));mat.metal_rough=Some(slot(1));mat.occlusion=Some(slot(1));mat.normal=Some(slot(2));mat.albedo=[0.82,0.76,0.9];mat.metallic=0.65;
        let base=vec![scene.nodes[0].world];let mut shifted=base.clone();shifted[0][0][3]=0.1;
        let grid=Grid{cells:4,open_cells:0,length_cells:3,curve:Curve::Triangle};
        let samples=[Sample{cell:0,camera:scene.camera,node_worlds:Some(base.clone())},Sample{cell:1,camera:Camera{eye:[0.08,0.,0.],pan:1.2,..scene.camera},node_worlds:Some(shifted.clone())},Sample{cell:2,camera:Camera{eye:[-0.05,0.,0.],pan:-0.4,..scene.camera},node_worlds:Some(shifted)}];
        let plate=||{let mut f=Frame::new(17,13);for (i,p) in f.d.chunks_exact_mut(4).enumerate(){p.copy_from_slice(&[1.5+i as f32/32.,-0.,-0.125,1.]);}f};
        let fresh=TextureSet::prepare(&inputs,0).unwrap();let mip_bytes=fresh.mip_bytes();assert_eq!(mip_bytes,3*5*12);
        let mut seq=Sequence::new_with_textures(scene.clone(),opts.clone(),TextureSet::prepare(&inputs,0).unwrap(),0).unwrap();
        let pixels=17*13;let mandatory=mandatory_held_texture_workspace(mip_bytes,pixels).unwrap();assert_eq!(mandatory,mip_bytes+57*pixels);assert!(mandatory_held_texture_workspace(usize::MAX,pixels).is_err());
        // Direct-call aggregate must fail even without a counting allocator:
        // already allocated mips and plate are not optional eviction targets.
        let mut limit=crate::resource_limits::current();limit.memory_bytes=(mandatory-1) as u64;
        {let _scope=crate::resource_limits::install(limit);let e=seq.render_exposure(plate(),grid,&samples).err().expect("held textured aggregate must refuse");assert!(e.contains("immutable material mips plus held plate"),"{e}");}
        let mut controls=Vec::new();for sample in &samples{
            let mut authored=scene.clone();authored.camera=sample.camera;authored.nodes[0].world=sample.node_worlds.as_ref().unwrap()[0];
            controls.push(super::super::render_textured(&authored,plate(),&opts,&fresh).unwrap());
        }
        let total_work=controls.iter().map(|c|c.stats.traversal_work).sum::<u64>();assert!(total_work>0);
        let mut limited=Sequence::new_with_textures(scene.clone(),opts.clone(),TextureSet::prepare(&inputs,0).unwrap(),0).unwrap();
        let e=limited.render_exposure_bounded(plate(),grid,&samples,total_work-1).err().expect("typed taps must share one work ledger");assert!(e.contains("traversal work budget"),"{e}");
        let held=plate();let out=seq.render_exposure(plate(),grid,&samples).unwrap();
        let mut changed=0;for (i,v) in out.frame.d.iter().enumerate(){
            if i%4==3{assert_eq!(*v,1.);continue;}
            let a=controls[0].frame.d[i];let b=controls[1].frame.d[i];let c=controls[2].frame.d[i];
            let expect=if [a,b,c].iter().all(|x|x.to_bits()==held.d[i].to_bits()){held.d[i]}else{((f64::from(a)+3.*f64::from(b)+f64::from(c))/5.)as f32};
            assert_eq!(v.to_bits(),expect.to_bits(),"held typed material output sample {i}");if v.to_bits()!=b.to_bits(){changed+=1;}
        }
        assert!(changed>0&&out.stats.taps.iter().all(|s|s.stats.beauty.textured_subsamples>0));
        for(j,t)in out.stats.taps.iter().enumerate(){assert_eq!(serde_json::to_value(&t.stats).unwrap(),serde_json::to_value(&controls[j].stats).unwrap());}
        assert_eq!(out.stats.cumulative_traversal_work,controls.iter().map(|c|c.stats.traversal_work).sum::<u64>());
        assert_eq!(seq.textures.mip_bytes(),mip_bytes);assert_eq!(seq.textures.len(),3);let st=seq.finish();assert_eq!((st.geometry_compilations,st.geometry_reuses),(2,1));assert_eq!((st.lighting_builds,st.lighting_reuses),(1,2));
    }

}
