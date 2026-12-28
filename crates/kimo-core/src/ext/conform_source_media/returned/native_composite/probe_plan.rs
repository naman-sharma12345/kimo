//! Reviewed immutable distant scene-linear HDR environment for plan.6.
//! This is an asserted source basis, not inferred KIMOPX color metadata.
use super::*;
use crate::threed::environment_probe::{self as probe,PreparedProbe,Workspace};

pub(super) const SCHEMA:&str="kimo.native-shot-composite-plan.6";
pub(super) fn is_environment_profile(schema:&str)->bool{matches!(schema,SCHEMA|INTEGRATED_SCHEMA)}
// copy_verified keeps a 1 MiB copy buffer live when proxy::fingerprint
// reads the private copy using a second 1 MiB buffer. This phase precedes
// snapshot/decode/bake. Admit their maximum, not a sum of disjoint phases,
// plus a conservative fixed hashing/path/metadata margin.
pub(super) const COPY_VERIFY_WORKSPACE_BYTES:usize=(2<<20)+(64<<10);
#[derive(Clone,Copy,PartialEq,Eq,Deserialize,Serialize)]
#[serde(rename_all="snake_case")]
pub(super) enum Sampling { Sharp,HeldExposure }
#[derive(Deserialize,Serialize)]
#[serde(deny_unknown_fields)]
struct ReviewedBake {irradiance_width:usize,prefilter_width:usize,levels:usize,brdf_lut_size:usize,samples:usize}
#[derive(Deserialize,Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ReviewedProbe {
    pub(super) file:String,
    pub(super) bytes:u64,
    sha256:String,
    width:usize,
    height:usize,
    encoding:String,
    orientation:String,
    yaw_degrees:f64,
    reference_white_nits:f64,
    intensity:f64,
    bake:ReviewedBake,
}
impl ReviewedProbe {
    fn config(&self)->Result<probe::Config,String>{
        if self.encoding!="scene_linear_rec709_relative_radiance"||self.orientation!="north_minus_world_y"{
            return Err("reviewed environment probe requires explicit scene_linear_rec709_relative_radiance and north_minus_world_y orientation".into())
        }
        Ok(probe::Config{encoding:probe::Encoding::SceneLinearRec709RelativeRadiance,orientation:probe::Orientation::NorthMinusWorldY,
            reference_white_nits:self.reference_white_nits,intensity:self.intensity,yaw_degrees:self.yaw_degrees,
            bake:probe::Bake{irradiance_width:self.bake.irradiance_width,prefilter_width:self.bake.prefilter_width,levels:self.bake.levels,brdf_lut_size:self.bake.brdf_lut_size,samples:self.bake.samples}})
    }
}
pub(super) fn parse<'de,D:serde::Deserializer<'de>>(d:D)->Result<Option<ReviewedProbe>,D::Error>{ReviewedProbe::deserialize(d).map(Some)}
pub(super) fn parse_sampling<'de,D:serde::Deserializer<'de>>(d:D)->Result<Option<Sampling>,D::Error>{Sampling::deserialize(d).map(Some)}
fn portable_basename(name:&str)->bool{
    if name.len()>128||!name.is_ascii(){return false}
    let lower=name.to_ascii_lowercase();let Some(stem)=lower.strip_suffix(".kimopx")else{return false};
    !stem.is_empty()&&stem.bytes().all(|v|v.is_ascii_alphanumeric()||v==b'_'||v==b'-')&&
        !matches!(stem,"con"|"prn"|"aux"|"nul")&&
        !((stem.starts_with("com")||stem.starts_with("lpt"))&&stem.len()==4&&matches!(stem.as_bytes()[3],b'1'..=b'9'))
}
pub(super) struct Validated {
    pub(super) workspace:Workspace,
    pub(super) preparation_workspace_bytes:usize,
    config:probe::Config,
}
fn preparation_workspace_bytes(ws:Workspace)->Result<usize,String>{
    let frame_bytes=ws.source_encoded_bytes.checked_sub(16).ok_or("environment source frame size overflow")?;
    Ok(frame_bytes.checked_add(ws.preparation_additional_bytes).ok_or("environment preparation workspace overflow")?
        .max(ws.source_decode_workspace_bytes).max(COPY_VERIFY_WORKSPACE_BYTES))
}
/// Validate all declarations before opening a reviewed probe member. Passing
/// the explicit new schema is not authority to auto-interpret or relabel an
/// ordinary native pixel asset. Existing plans cannot contain either key.
pub(super) fn validate(q:&Plan)->Result<Option<Validated>,String>{
    if !is_environment_profile(&q.schema){
        if q.environment_probe.is_some()||q.render_sampling.is_some(){return Err("environment_probe/render_sampling fields require explicit plan.6 or integrated plan.7".into())}
        return Ok(None)
    }
    let profile=if q.schema==INTEGRATED_SCHEMA{"plan.7"}else{"plan.6"};
    let h=q.environment_probe.as_ref().ok_or_else(||format!("{profile} requires one reviewed environment_probe"))?;
    match q.render_sampling.ok_or_else(||format!("{profile} needs explicit sharp or held_exposure render_sampling"))?{
        Sampling::Sharp if q.exposure.is_some()||q.plate_temporal_policy.is_some()||q.frames.iter().any(|r|r.samples.is_some())=>return Err(format!("{profile} sharp render_sampling refuses held exposure fields")),
        Sampling::HeldExposure if q.exposure.is_none()=>return Err(format!("{profile} held_exposure needs exact held plate exposure grid")),
        _=>{},
    }
    if q.options.ambient_irradiance.iter().any(|v|v.to_bits()!=0f64.to_bits()){
        return Err(format!("{profile} requires explicit +0 constant ambient irradiance; probe replaces this fill, not a second ambient source"))
    }
    if !portable_basename(&h.file)||!sha_ok(&h.sha256)||q.texture_bundle.as_ref().is_some_and(|b|b.iter().any(|t|t.file.eq_ignore_ascii_case(&h.file))){
        return Err("reviewed environment probe needs unique portable direct KIMOPX basename and lower-case SHA-256 identity".into())
    }
    let config=h.config()?;config.validate(0,q.reference_white_nits)?;
    let workspace=Workspace::plan(h.width,h.height,config.bake)?;
    if h.bytes!=workspace.source_encoded_bytes as u64{return Err("reviewed environment probe exact KIMOPX01 RGBA32F byte count differs from declared raster".into())}
    Ok(Some(Validated{workspace,preparation_workspace_bytes:preparation_workspace_bytes(workspace)?,config}))
}
fn verify_member(root:&Path,h:&ReviewedProbe)->Result<(),String>{
    let path=member(root,&h.file)?;let before=crate::proxy::stamp(&path)?;
    if before.bytes!=h.bytes{return Err("reviewed environment probe byte count changed".into())}
    let mut file=open_regular(&path)?;
    if file.metadata().map_err(|e|e.to_string())?.len()!=h.bytes{return Err("reviewed environment probe handle byte count changed".into())}
    crate::resource_limits::reserve(1<<20)?;
    let mut buf=vec![0u8;1<<20];let mut count=0u64;let mut digest=Sha256::new();
    loop{crate::guard::check();let n=file.read(&mut buf).map_err(|e|e.to_string())?;if n==0{break}count=count.checked_add(n as u64).ok_or("environment probe member byte count overflow")?;if count>h.bytes{return Err("reviewed environment probe grew during verification".into())}digest.update(&buf[..n]);}
    if count!=h.bytes||digest.finish_hex()!=h.sha256||member(root,&h.file)?!=path||crate::proxy::stamp(&path)?!=before{return Err("reviewed environment probe content identity changed".into())}
    Ok(())
}
pub(super) fn verify_members(h:Option<&ReviewedProbe>,plan_dir:&Path,stage:&Path)->Result<(),String>{
    if let Some(h)=h{verify_member(stage,h)?;verify_member(plan_dir,h)?;}
    Ok(())
}
/// The exact reviewed private member is used by BOTH the digest and decode.
/// File path only admitted by portable direct member + no-follow handle.
/// No arbitrary image codec, EXR/TIFF color guessing or deferred per-tap IO.
pub(super) fn prepare(h:&ReviewedProbe,v:&Validated,plan_dir:&Path,stage:&Path,mip_bytes:usize,plate_white:f64)->Result<PreparedProbe,String>{
    let ws=v.workspace;
    let preparation_additional=v.preparation_workspace_bytes;
    let mandatory=mip_bytes.checked_add(preparation_additional).ok_or("material mips plus environment preparation workspace overflow")?;
    let limit=crate::resource_limits::current().memory_bytes.min(crate::guard::BUDGET.load(std::sync::atomic::Ordering::Relaxed) as u64);
    if mandatory as u64>limit{return Err("limit_exceeded: immutable texture mips plus environment preparation workspace exceed session memory budget".into())}
    crate::resource_limits::reserve(preparation_additional)?;
    let dst=stage.join(&h.file);copy_verified(&member(plan_dir,&h.file)?,&dst,h.bytes,&h.sha256)?;
    let path=member(stage,&h.file)?;let before=crate::proxy::stamp(&path)?;
    let file=open_regular(&path)?;
    if file.metadata().map_err(|e|e.to_string())?.len()!=h.bytes{return Err("reviewed environment probe handle byte count changed before decode".into())}
    let cap=ws.source_encoded_bytes.checked_add(1).ok_or("reviewed environment probe snapshot size overflow")?;
    // Read one bounded exact snapshot; hash, header and float samples all
    // refer to the same captured bytes, not separate opens by decoder.
    let mut raw=Vec::new();raw.try_reserve_exact(cap).map_err(|_|"environment probe snapshot allocation failed")?;
    file.take(cap as u64).read_to_end(&mut raw).map_err(|e|e.to_string())?;
    if raw.len()!=ws.source_encoded_bytes||crate::deps::sha256_hex(&raw)!=h.sha256||member(stage,&h.file)?!=path||crate::proxy::stamp(&path)?!=before{return Err("reviewed environment probe content identity mismatch before decode".into())}
    let frame=crate::pixels::decode(&raw)?;drop(raw);
    if frame.w!=h.width||frame.h!=h.height{return Err("reviewed environment probe actual decoded raster differs from declaration".into())}
    let prepared=PreparedProbe::prepare(frame,v.config,0,plate_white)?;
    if prepared.workspace()!=ws||prepared.config()!=v.config{return Err("internal: environment probe preparation contract mismatch".into())}
    verify_member(stage,h)?;
    Ok(prepared)
}


#[cfg(test)]
mod tests {
    use super::*;
    struct TestDir(PathBuf);
    impl Drop for TestDir {fn drop(&mut self){let _=fs::remove_dir_all(&self.0);}}
    #[test]
    fn minimum_probe_admits_copy_and_private_digest_buffers_before_staging(){
        let config=probe::Config{
            encoding:probe::Encoding::SceneLinearRec709RelativeRadiance,orientation:probe::Orientation::NorthMinusWorldY,
            reference_white_nits:100.,intensity:1.,yaw_degrees:0.,
            bake:probe::Bake{irradiance_width:16,prefilter_width:32,levels:4,brdf_lut_size:16,samples:64},
        };
        let workspace=Workspace::plan(16,8,config.bake).unwrap();
        let old_workspace=(workspace.source_encoded_bytes-16+workspace.preparation_additional_bytes).max(workspace.source_decode_workspace_bytes);
        let bound=preparation_workspace_bytes(workspace).unwrap();
        // Small probes used to admit less than either copy alone. The
        // conservative envelope must actually cover both overlapping buffers.
        assert!(old_workspace<1<<20);
        assert_eq!(bound,(2<<20)+(64<<10));
        let v=Validated{workspace,preparation_workspace_bytes:bound,config};
        let root=TestDir(std::env::temp_dir().join(format!("kimo-min-probe-copy-{}",std::process::id())));
        fs::create_dir(&root.0).unwrap();
        let source=root.0.join("source");let stage=root.0.join("stage");
        fs::create_dir(&source).unwrap();fs::create_dir(&stage).unwrap();
        let source=source.canonicalize().unwrap();let stage=stage.canonicalize().unwrap();
        let mut image=crate::effects::Frame::new(16,8);
        for px in image.d.chunks_exact_mut(4){px.copy_from_slice(&[2.,4.,8.,1.]);}
        let bytes=crate::pixels::encode(&image).unwrap();drop(image);
        let h=ReviewedProbe{file:"minimum.kimopx".into(),bytes:bytes.len() as u64,sha256:crate::deps::sha256_hex(&bytes),width:16,height:8,
            encoding:"scene_linear_rec709_relative_radiance".into(),orientation:"north_minus_world_y".into(),yaw_degrees:0.,reference_white_nits:100.,intensity:1.,
            bake:ReviewedBake{irradiance_width:16,prefilter_width:32,levels:4,brdf_lut_size:16,samples:64}};
        fs::write(source.join(&h.file),&bytes).unwrap();drop(bytes);
        let mip_bytes=512<<10;
        // Just below the combined mandatory floor: the old bound admits,
        // even the new standalone copy bound fits, but mip+copy does not.
        let mut limits=crate::resource_limits::current();
        limits.memory_bytes=(mip_bytes+bound-1) as u64;
        assert!(mip_bytes+old_workspace<limits.memory_bytes as usize&&bound<limits.memory_bytes as usize);
        {
            let _scope=crate::resource_limits::install(limits);
            let err=prepare(&h,&v,&source,&stage,mip_bytes,100.).err().expect("must refuse before copying");
            assert!(err.contains("immutable texture mips plus environment preparation workspace"),"{err}");
            assert!(!stage.join(&h.file).exists());
        }
        // The same reviewed bytes still prepare under a sufficient session
        // cap: no quality or sample-count fallback is available.
        limits.memory_bytes=(mip_bytes+bound+(4<<20)) as u64;
        let _scope=crate::resource_limits::install(limits);
        let actual=prepare(&h,&v,&source,&stage,mip_bytes,100.).unwrap();
        assert_eq!(actual.workspace(),workspace);assert_eq!(actual.config(),config);
        assert_eq!(crate::proxy::fingerprint(&stage.join(&h.file)).unwrap().sha256,h.sha256);
    }
}
