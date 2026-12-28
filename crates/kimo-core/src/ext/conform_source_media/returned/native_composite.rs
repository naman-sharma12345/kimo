//! Produce a real native facility return directly from verified ordinal plate
//! bytes. Deliberately narrow fixed BT.709 limited-range 4:4:4 profile (no
//! chroma reconstruction, implicit color/lens conversion or guessed frames).
//! Every source byte hash is checked during raw decode. Each authored camera
//! and optional node world matrix is explicitly indexed by source ordinal;
//! geometry is not inferred from picture or mislabeled as a measured solve.
use super::*;
use crate::{
    camera_projection::Camera,
    effects::Frame,
    threed::{scene::Scene, scene_beauty::composite::{self,holdout,exposure::{self,Grid,Sample}}, scene_texture::{Domain,Source as TextureSource,TextureInput,TextureSet,Transform}, shadow_catcher},
};
#[path="native_composite/holdout_plan.rs"]
mod holdout_plan;
#[path="native_composite/probe_plan.rs"]
mod probe_plan;
#[path="native_composite/offaxis_plan.rs"]
mod offaxis_plan;
const INTEGRATED_SCHEMA:&str="kimo.native-shot-composite-plan.7";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Plan {
    schema: String,
    plate_manifest_sha256: String,
    plate_movie_sha256: String,
    facility_shot_id: String,
    facility_version: String,
    camera_registration: String,
    conform: String,
    reference_white_nits: f64,
    scene: Scene,
    options: shadow_catcher::Options,
    frames: Vec<PlanRow>,
    // Versions 1/3 remain scalar-only; versions 2/4 require explicit reviewed
    // direct-file TIFF identities. No caller filesystem paths in the list.
    #[serde(default,deserialize_with="parse_texture_bundle")]
    texture_bundle: Option<Vec<ReviewedTexture>>,
    // Plans.3/4 are held recorded plate/CG-only exposure, not inferred
    // physical source shutter. Old plans must omit these exact fields.
    #[serde(default,deserialize_with="parse_grid")]
    exposure: Option<Grid>,
    #[serde(default,deserialize_with="parse_policy")]
    plate_temporal_policy: Option<String>,
    #[serde(default,deserialize_with="parse_policy")]
    plate_holdout_policy:Option<String>,
    #[serde(default,deserialize_with="probe_plan::parse")]
    environment_probe:Option<probe_plan::ReviewedProbe>,
    #[serde(default,deserialize_with="probe_plan::parse_sampling")]
    render_sampling:Option<probe_plan::Sampling>,
    #[serde(default,deserialize_with="offaxis_plan::parse")]
    reviewed_camera_packet:Option<offaxis_plan::ReviewedPacket>,
}
// Omitted is the legacy scalar plan. An explicit null bundle is never an
// identity-bearing texture list, and must not create a subtler plan.1 mode.
fn parse_texture_bundle<'de,D:serde::Deserializer<'de>>(d:D)->Result<Option<Vec<ReviewedTexture>>,D::Error>{
    Vec::<ReviewedTexture>::deserialize(d).map(Some)
}
fn parse_grid<'de,D:serde::Deserializer<'de>>(d:D)->Result<Option<Grid>,D::Error>{Grid::deserialize(d).map(Some)}
fn parse_policy<'de,D:serde::Deserializer<'de>>(d:D)->Result<Option<String>,D::Error>{String::deserialize(d).map(Some)}
fn parse_samples<'de,D:serde::Deserializer<'de>>(d:D)->Result<Option<Vec<Sample>>,D::Error>{Vec::<Sample>::deserialize(d).map(Some)}
const MAX_REVIEWED_TEXTURES:usize=64;
const MAX_REVIEWED_TEXTURE_BYTES:u64=64<<20;
const MAX_REVIEWED_BUNDLE_BYTES:u64=256<<20;
#[derive(Deserialize,Serialize)]
#[serde(deny_unknown_fields)]
struct ReviewedTexture {
    file: String,
    bytes: u64,
    sha256: String,
    domain: Domain,
    #[serde(default)]
    transform: Transform,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PlanRow {
    plate_frame: i64,
    source_ordinal: usize,
    decoded_sha256: String,
    camera: Camera,
    /// Complete node-world override or none. No interpolation or guessed pose.
    #[serde(default)]
    node_worlds: Option<Vec<[[f64;4];4]>>,
    #[serde(default,deserialize_with="parse_samples")]
    samples: Option<Vec<Sample>>,
    #[serde(default,deserialize_with="holdout_plan::parse")]
    holdout:Option<holdout_plan::ReviewedHoldout>,
}

fn color_tag<'a>(p: &'a OriginalPlate, key: &str) -> Result<&'a str, String> {
    let rows=p.decoded_picture["color"].as_array().ok_or("original plate color tags missing")?;
    let mut found=rows.iter().filter(|r|r.get(0).and_then(Value::as_str)==Some(key));
    let tag=found.next().and_then(|r|r.get(1)).and_then(Value::as_str)
        .ok_or_else(||format!("explicit original plate {key} tag required"))?;
    if found.next().is_some(){return Err(format!("ambiguous original plate {key} tag"));}
    Ok(tag)
}
pub(super) fn profile(p:&OriginalPlate) -> Result<usize,String> {
    // No swscale, YUV upsample, primaries guessing, display gamma or PQ/HLG.
    // This matched native profile is linear Rec.709 relative to declared white.
    for (k,v) in [("color_range","tv"),("color_space","bt709"),("color_primaries","bt709"),("color_transfer","bt709")] {
        if color_tag(p,k)? != v {return Err(format!("native composite return requires explicit {k}={v}; conform unsupported color outside this profile"));}
    }
    match p.decoded_picture["pix_fmt"].as_str() {
        Some("yuv444p")=>Ok(8), Some("yuv444p10le")=>Ok(10),
        _=>Err("native composite return requires limited-range BT.709 yuv444p or yuv444p10le; no implicit chroma resampling".into()),
    }
}
fn texture_basename_ok(name:&str)->bool {
    // Portable direct directory member: don't even resolve traversal, drive,
    // device, alternate-stream or nested names. Case-fold identity separately.
    if name.len()>128||!name.is_ascii(){return false;}
    let lower=name.to_ascii_lowercase();
    let Some(stem)=lower.strip_suffix(".tiff").or_else(||lower.strip_suffix(".tif")) else{return false;};
    if stem.is_empty()||!stem.bytes().all(|b|b.is_ascii_alphanumeric()||b==b'_'||b==b'-'){return false;}
    if matches!(stem,"con"|"prn"|"aux"|"nul")||((stem.starts_with("com")||stem.starts_with("lpt"))&&stem.len()==4&&matches!(stem.as_bytes()[3],b'1'..=b'9')){return false;}
    true
}
fn validate_texture_contract(q:&Plan)->Result<u64,String>{
    let slots = |m:&crate::threed::texture_material::Surface| [m.base.is_some(),m.metal_rough.is_some(),m.occlusion.is_some(),m.normal.is_some()];
    if matches!(q.schema.as_str(),"kimo.native-shot-composite-plan.1"|"kimo.native-shot-composite-plan.3"|holdout_plan::SCHEMA|offaxis_plan::SCHEMA) {
        if q.texture_bundle.is_some()||q.scene.materials.iter().any(|m|slots(m).into_iter().any(|x|x)){
            return Err("native composite return currently requires scalar opaque materials; external textures are not silently loaded".into());
        }
        return Ok(0);
    }
    let is_temporal_textured=q.schema=="kimo.native-shot-composite-plan.4";
    let is_environment=probe_plan::is_environment_profile(&q.schema);
    let profile=if q.schema==INTEGRATED_SCHEMA{"plan.7"}else if is_environment{"plan.6"}else if is_temporal_textured{"plan.4"}else{"plan.2"};
    let bundle=q.texture_bundle.as_ref().filter(|b|!b.is_empty()&&b.len()<=MAX_REVIEWED_TEXTURES)
        .ok_or_else(||format!("{profile} requires 1..64 explicit reviewed TIFF texture assets"))?;
    if q.scene.nodes.iter().any(|n|matches!(&q.scene.sources[n.source],crate::threed::scene::Source::GltfScene{..})){
        return Err("unsupported_source: extract opaque glTF geometry and explicit UV/tangent streams before reviewed textured native return".into());
    }
    let mut names=std::collections::BTreeSet::new();
    let mut bytes=0u64;
    for a in bundle {
        if !texture_basename_ok(&a.file)||!names.insert(a.file.to_ascii_lowercase()){
            return Err("reviewed texture assets need unique portable direct TIFF basenames (case-insensitive); no paths or device names".into());
        }
        if a.bytes==0||a.bytes>MAX_REVIEWED_TEXTURE_BYTES||!sha_ok(&a.sha256){
            return Err("reviewed texture asset needs nonempty exact bytes <=64 MiB and lower-case SHA-256".into());
        }
        bytes=bytes.checked_add(a.bytes).ok_or("reviewed texture bundle bytes overflow")?;
        if bytes>MAX_REVIEWED_BUNDLE_BYTES{return Err("reviewed texture bundle encoded bytes exceed 256 MiB".into());}
        if matches!(a.domain,Domain::Color{gamut_id,..} if gamut_id>7){
            return Err("reviewed color texture requires source gamut_id 0..7".into());
        }
        a.transform.validate()?;
    }
    let mut used=vec![false;bundle.len()];
    let active:std::collections::BTreeSet<_>=q.scene.nodes.iter().map(|n|n.material).collect();
    for (i,m) in q.scene.materials.iter().enumerate(){
        for (slot,is_base,is_normal) in [(&m.base,true,false),(&m.metal_rough,false,false),(&m.occlusion,false,false),(&m.normal,false,true)] {
            if let Some(slot)=slot {
                let a=bundle.get(slot.image).ok_or("invalid_texture_binding: reviewed texture image index missing")?;
                if is_base!=matches!(a.domain,Domain::Color{..}){
                    return Err("invalid_texture_binding: reviewed color texture only for base; rough/metal/AO/normal are raw data".into());
                }
                if is_normal&&!a.transform.normal_compatible(){return Err("unsupported_normal_transform: reviewed normal UV signed scales must have equal magnitude".into());}
                if active.contains(&i){used[slot.image]=true;}
            }
        }
    }
    if used.iter().any(|x|!*x){return Err(format!("{profile} reviewed texture bundle requires every texture asset to be bound by an active scene material"));}
    Ok(bytes)
}
fn validate_plan(q:&Plan,p:&OriginalPlate,plate_sha:&str,w:u32,h:u32)->Result<u64,String>{
    if !matches!(q.schema.as_str(),"kimo.native-shot-composite-plan.1"|"kimo.native-shot-composite-plan.2"|"kimo.native-shot-composite-plan.3"|"kimo.native-shot-composite-plan.4"|holdout_plan::SCHEMA|probe_plan::SCHEMA|INTEGRATED_SCHEMA|offaxis_plan::SCHEMA) || q.plate_manifest_sha256!=plate_sha
        || q.plate_movie_sha256!=p.output_sha256 || !label_ok(&q.facility_shot_id) || !label_ok(&q.facility_version)
        || q.camera_registration!=(if q.schema==offaxis_plan::SCHEMA{offaxis_plan::REGISTRATION}else{"authored_undistorted_centered_pinhole"}) || q.conform!="bt709_limited_444_inverse_oetf"
        || !q.reference_white_nits.is_finite() || !(1. ..=10000.).contains(&q.reference_white_nits) {
        return Err("invalid native composite plan identity, explicit undistorted pinhole registration or BT.709 conform".into());
    }
    if w>4096||h>4096{return Err("native composite return raster exceeds 4096 per axis".into());}
    if q.frames.len()!=p.plate_frames.len(){return Err("native composite plan needs every original native frame including handles".into());}
    crate::threed::scene::validate(&q.scene)?;
    // The optional v2 bundle is identity-bound and type-checked before any
    // caller texture file is opened. Existing scalar v1 path remains exact.
    let texture_bytes=validate_texture_contract(q)?;
    let textured_exposure=q.schema=="kimo.native-shot-composite-plan.4";
    let environment_exposure=probe_plan::is_environment_profile(&q.schema)&&q.render_sampling==Some(probe_plan::Sampling::HeldExposure);
    if q.schema=="kimo.native-shot-composite-plan.3"||textured_exposure||environment_exposure{
        let profile=if q.schema==INTEGRATED_SCHEMA{"plan.7 held_exposure"}else if environment_exposure{"plan.6 held_exposure"}else if textured_exposure{"plan.4"}else{"plan.3"};
        let grid=q.exposure.ok_or_else(||format!("{profile} needs exact held plate exposure grid"))?;
        if q.plate_temporal_policy.as_deref()!=Some("held_observed_picture"){
            return Err(format!("{profile} requires explicit held_observed_picture (no inferred source subframe exposure)"))
        }
        // The turnover movie uses the authored uniform plate grid even for
        // VFR original footage. Do not relabel source ordinal as physical
        // source time: this first profile admits only reviewed original CFR
        // intervals within the selected turnover span exactly aligned to
        // this same rational picture grid (not unselected source pictures).
        let rate=p.plate_rate.rat()?;let tb=p.source_time_base.rat()?;
        let tick=Rat{num:rate.den,den:rate.num};
        for r in &p.plate_frames{
            let i=i64::try_from(r.source_ordinal).map_err(|_|"source ordinal overflow")?;
            if !tb.equal_ticks(r.source_pts,tick,i)||!tb.equal_ticks(r.source_interval_end_pts,tick,i.checked_add(1).ok_or("source ordinal overflow")?){
                return Err("held plate exposure requires reviewed original exact CFR intervals at the plate rate; VFR/different-rate original must be conformed separately".into())
            }
        }
        grid.validate_rows(&q.scene,&q.options,w as usize,h as usize,q.frames.len())?;
    }else if q.exposure.is_some()||q.plate_temporal_policy.is_some()||q.frames.iter().any(|f|f.samples.is_some()){
        return Err("held plate exposure fields require plan.3 or plan.4 or explicit plan.6/7 held_exposure; plan.1/2 do not accept temporal poses".into());
    }
    for (f,original) in q.frames.iter().zip(&p.plate_frames) {
        if f.plate_frame!=original.plate_frame||f.source_ordinal!=original.source_ordinal||f.decoded_sha256!=original.decoded_sha256{
            return Err("native composite plan frame, source ordinal or decoded hash differs from reviewed original map".into());
        }
        f.camera.validate()?;
        if f.node_worlds.as_ref().is_some_and(|x|x.len()!=q.scene.nodes.len()){
            return Err("native composite frame node worlds must exactly match scene node count".into());
        }
        if f.node_worlds.as_ref().is_some_and(|x|x.iter().any(|m|m.iter().flatten().any(|v|!v.is_finite())||m[3]!=[0.,0.,0.,1.])){
            return Err("native composite frame node worlds must be finite affine matrices".into());
        }
        if let Some(grid)=q.exposure{
            let samples=f.samples.as_deref().ok_or("held plate exposure requires all ordered poses for every original frame/handle")?;
            grid.validate_samples(samples,&q.scene,w as usize,h as usize)?;
            if !exposure::first_pose_matches(f.camera,f.node_worlds.as_deref(),&samples[0]){
                return Err("held plate exposure frame camera and node worlds must exactly alias the first evaluated sample".into())
            }
        }
    }
    // Do not silently disagree about the start camera. Every frame still uses
    // its explicit per-ordinal camera, including handles.
    if if q.exposure.is_some()||q.schema==offaxis_plan::SCHEMA{!exposure::same_camera(q.scene.camera,q.frames[0].camera)}
    else{serde_json::to_value(q.scene.camera).map_err(|e|e.to_string())?!=serde_json::to_value(q.frames[0].camera).map_err(|e|e.to_string())?}{
        return Err("base scene camera must equal first authored native frame camera".into());
    }
    Ok(texture_bytes)
}
// Verify every reviewed texture at a durable boundary with the same bounded
// no-follow handle admission as its initial copy. A generic path hash could
// otherwise follow a just-replaced symlink or block on a changed FIFO.
fn verify_texture_member(root:&Path,a:&ReviewedTexture)->Result<(),String>{
    let path=member(root,&a.file)?;
    let before=crate::proxy::stamp(&path)?;
    if before.bytes!=a.bytes{return Err(format!("reviewed texture byte count changed: {}",a.file));}
    let mut file=open_regular(&path)?;
    if file.metadata().map_err(|e|e.to_string())?.len()!=a.bytes{
        return Err(format!("reviewed texture handle byte count changed: {}",a.file));
    }
    crate::resource_limits::reserve(1<<20)?;
    let mut buf=vec![0u8;1<<20];let mut count=0u64;let mut digest=Sha256::new();
    loop {
        crate::guard::check();
        let n=file.read(&mut buf).map_err(|e|e.to_string())?;
        if n==0{break;}
        count=count.checked_add(n as u64).ok_or("reviewed texture recheck overflow")?;
        if count>a.bytes{return Err(format!("reviewed texture grew while verifying: {}",a.file));}
        digest.update(&buf[..n]);
    }
    if count!=a.bytes||digest.finish_hex()!=a.sha256||member(root,&a.file)?!=path||crate::proxy::stamp(&path)?!=before{
        return Err(format!("reviewed texture content identity changed before native publication: {}",a.file));
    }
    Ok(())
}
fn verify_texture_members(bundle:Option<&[ReviewedTexture]>,plan_dir:&Path,stage:&Path,check_original:bool)->Result<(),String>{
    for a in bundle.unwrap_or(&[]){
        crate::guard::check();
        verify_texture_member(stage,a)?;
        if check_original{verify_texture_member(plan_dir,a)?;}
    }
    Ok(())
}
fn prepare_texture_members(bundle:Option<&[ReviewedTexture]>,plan_dir:&Path,stage:&Path,integrated:bool)->Result<Option<TextureSet>,String>{
    let Some(bundle)=bundle else{return Ok(None)};
    let mut inputs=Vec::with_capacity(bundle.len());
    for a in bundle {
        crate::guard::check();
        let input=member(plan_dir,&a.file)?;
        let output=stage.join(&a.file);
        // Existing no-follow regular file / streamed exact hash+length /
        // private stage copy primitive, no arbitrary texture path.
        if integrated{crate::resource_limits::reserve(probe_plan::COPY_VERIFY_WORKSPACE_BYTES)?;}
        copy_verified(&input,&output,a.bytes,&a.sha256)?;
        inputs.push(TextureInput{
            source:TextureSource::Tiff{path:output.to_str().ok_or("reviewed texture stage path not UTF-8")?.to_owned()},
            domain:a.domain,transform:a.transform,
        });
    }
    let tex=TextureSet::prepare(&inputs,0)?;
    // Decode exactly the same private reviewed copies. Retain these source
    // bytes with the authored plan for portable rerender, not an implicit
    // reload of a mutable original in the frame loop.
    verify_texture_members(Some(bundle),plan_dir,stage,false)?;
    Ok(Some(tex))
}
fn linear_frame(raw:&[u8],w:usize,h:usize,bits:usize,white:f64)->Result<Frame,String>{
    let pixels=w.checked_mul(h).ok_or("native plate pixel count overflow")?;
    let bps=if bits==8{1}else{2};
    if !matches!(bits,8|10)||raw.len()!=pixels.checked_mul(3*bps).ok_or("native plate raw byte size overflow")?{
        return Err("native 4:4:4 decoded raw sample layout differs from declared profile".into());
    }
    crate::resource_limits::reserve(pixels.saturating_mul(16))?;
    let mut f=Frame::try_new(w,h)?;
    let scale=(1u32<<(bits-8)) as f64;
    let max=(1u16<<bits)-1;
    let sample=|plane:usize,i:usize|->Result<f64,String>{
        let k=(plane*pixels+i)*bps;
        let v=if bps==1{u16::from(raw[k])}else{u16::from_le_bytes([raw[k],raw[k+1]])};
        if v>max{return Err("decoded 10-bit sample has nonzero upper bits".into());}Ok(f64::from(v))
    };
    // ITU-R BT.709 NCL, nominal-range 16..235 luma and 16..240 chroma
    // (scaled exactly for 10-bit). Preserve legal superblack/superwhite and
    // signed excursions; no clipping or display gamma. One RGB transfer decode.
    let (kr,kb)=(0.2126,0.0722);let kg=1.-kr-kb;
    for i in 0..pixels {
        if i%65536==0{crate::guard::check();}
        let y=(sample(0,i)?-16.*scale)/(219.*scale);
        let cb=(sample(1,i)?-128.*scale)/(224.*scale);
        let cr=(sample(2,i)?-128.*scale)/(224.*scale);
        let r=y+2.*(1.-kr)*cr;let b=y+2.*(1.-kb)*cb;
        let g=(y-kr*r-kb*b)/kg;
        for (j,v) in [r,g,b].into_iter().enumerate(){f.d[4*i+j]=crate::color::managed::decode(8,v,white) as f32;}
        f.d[4*i+3]=1.;
    }
    crate::color::frame::validate(&f)?;
    Ok(f)
}

fn temporal_receipt(grid:Grid,plan:&PlanRow,row:&PlateRow,rate:Rat,stats:exposure::ExposureStats)->Result<Value,String>{
    let samples=plan.samples.as_ref().ok_or("held plate exposure poses missing")?;
    if samples.len()!=stats.taps.len(){return Err("held plate exposure incomplete statistics".into())}
    let mut records=Vec::with_capacity(samples.len());
    for (s,tap) in samples.iter().zip(stats.taps){
        if s.cell!=tap.cell{return Err("held plate exposure sample accounting mismatch".into())}
        let (num,den)=grid.phase(s.cell)?;
        // Existing original plate validation bounds all clock/raster values.
        // Use i128 then serialize checked i64 rationals, with distinct exact
        // uniform movie-relative and original zero-origin source clocks.
        let time=|i:usize|->Result<Value,String>{
            let n=(i as i128*i128::from(den)+i128::from(num))*i128::from(rate.den);
            let d=i128::from(den)*i128::from(rate.num);
            Ok(json!({"num":i64::try_from(n).map_err(|_|"held plate exposure clock overflow")?,"den":i64::try_from(d).map_err(|_|"held plate exposure clock overflow")?}))
        };
        records.push(json!({"cell":s.cell,"phase":{"num":num,"den":den},"weight":tap.weight,
            "source_ordinal":row.source_ordinal,"plate_index":row.plate_index,"source_decoded_sha256":row.decoded_sha256,
            "plate_movie_logical_sample_seconds":time(row.plate_index)?,"original_source_logical_sample_seconds":time(row.source_ordinal)?,
            "camera":s.camera,"node_world_mode":if s.node_worlds.is_some(){"explicit_override"}else{"immutable_scene_base"},
            "node_world_argument_sha256":crate::deps::sha256_hex(&serde_json::to_vec(&s.node_worlds).map_err(|e|e.to_string())?),"stats":tap.stats}));
    }
    Ok(json!({"plate_temporal_policy":"held_observed_picture","spatial_integration":"existing native joint FLOAT32 foreground/receiver sample per tap; ordered f64 integer weighted accumulation then normalize once",
        "clock_model":"authored logical sample positions on the verified selected original CFR intervals and turnover movie grid, not measured physical subframe poses or exposure history",
        "cumulative_traversal_work":stats.cumulative_traversal_work,"traversal_work_limit":stats.traversal_work_limit,"samples":records}))
}

/// Optional cache eviction is not admission. The integrated and reviewed optical profiles also
/// check current live allocations immediately before disjoint decode/encode
/// conservative EXR writer, or strict readback scratch, including possible concurrent raw queue growth.
fn admit_native_frame_phase(renderer:&mut composite::Sequence,additional:usize,strict_io:bool)->Result<(),String>{
    renderer.release_for_workspace(additional);
    if strict_io{crate::resource_limits::reserve(additional)?;}
    Ok(())
}
fn run(_ss:&mut Session,a:&Value)->Result<Value,String>{
    use crate::ext::verified_project_package as package;
    let original=input_dir(str_arg(a,"plate_directory")?)?;
    let plan_dir=input_dir(str_arg(a,"plan_directory")?)?;
    let target=package::destination(str_arg(a,"output_dir")?)?;
    if original==plan_dir||target.starts_with(&original)||target.starts_with(&plan_dir){return Err("original plate, scene plan and new output must remain separate directories".into());}
    let plate_sha=str_arg(a,"plate_manifest_sha256")?;
    let plan_sha=str_arg(a,"plan_manifest_sha256")?;
    let mp=member(&original,"plate-map.json")?;let qp=member(&plan_dir,"scene-plan.json")?;
    let pb=read_reviewed(&mp,plate_sha)?;let qb=read_reviewed(&qp,plan_sha)?;
    let p:OriginalPlate=serde_json::from_slice(&pb).map_err(|e|format!("invalid original native plate manifest: {e}"))?;
    let q:Plan=serde_json::from_slice(&qb).map_err(|e|format!("invalid native composite plan: {e}"))?;
    let (rate,w,h)=validate_plate(&p)?;
    let bits=profile(&p)?;let texture_bytes=validate_plan(&q,&p,plate_sha,w,h)?;
    let holdout_bytes=holdout_plan::validate(&q,&p)?;
    let validated_probe=probe_plan::validate(&q)?;
    let offaxis=offaxis_plan::validate(&q,&p,plate_sha,w,h)?;
    let integrated=q.schema==INTEGRATED_SCHEMA;
    let strict_io=integrated||offaxis.is_some();
    let probe_encoded_bytes=q.environment_probe.as_ref().map_or(0,|h|h.bytes);
    let n=p.plate_frames.len();let pixels=w as usize*h as usize;
    let bytes=pixels.checked_mul(if bits==8{3}else{6}).ok_or("native 444 frame bytes overflow")?;
    if bytes.checked_mul(n).is_none_or(|x|x>256*1024*1024){return Err("limit_exceeded: native composite return verified raw decode span exceeds bounded 256 MiB; use a shorter original shot turnover".into());}
    let cap=match a.get("max_output_mib"){None=>4096,Some(x)=>x.as_u64().filter(|v|(16..=32768).contains(v)).ok_or("max_output_mib must be integer 16..32768")?}<<20;
    let deadline=Instant::now().checked_add(Duration::from_secs(crate::guard::limits().timeout_s)).ok_or("native composite return deadline overflow")?;
    // Stage original verified source bytes in a private directory; all decode
    // hashes and actual working samples refer to those exact same immutable bytes.
    let mut total=0u64;for b in [p.output_bytes,pb.len() as u64,qb.len() as u64,texture_bytes,holdout_bytes,probe_encoded_bytes]{add_bytes(&mut total,b,cap)?;}
    let per_frame_est=(pixels as u64).saturating_mul(16).saturating_add(1<<20);
    let mut estimated=total;add_bytes(&mut estimated,per_frame_est.saturating_mul(n as u64),cap)?;
    let exposure_extra=if q.exposure.is_some(){exposure::extra_workspace(pixels)?}else{0};
    let holdout_resident=if holdout_bytes>0{holdout::Map::resident_bytes(pixels)?}else{0};
    let initial_workspace=bytes.saturating_mul(2).saturating_add(pixels.saturating_mul(64)).saturating_add(exposure_extra).saturating_add(holdout_resident);
    // All new combined-profile source/map/TIFF copies precede decode and
    // bake: admit the real overlapping copy/private-fingerprint buffers
    // once as a disjoint phase, even on tiny plates and maps.
    crate::resource_limits::reserve(if strict_io{initial_workspace.max(probe_plan::COPY_VERIFY_WORKSPACE_BYTES)}else{initial_workspace})?;
    let st=stage(&target)?;let movie=st.0.join("verified-source.mov");let original_movie=member(&original,"plate.mov")?;
    if strict_io{crate::resource_limits::reserve(probe_plan::COPY_VERIFY_WORKSPACE_BYTES)?;}
    copy_verified(&original_movie,&movie,p.output_bytes,&p.output_sha256)?;
    verify_original_movie(&movie,&p,rate,deadline)?;
    if crate::proxy::fingerprint(&movie)?.sha256!=p.output_sha256{return Err("private verified source changed before native decode".into());}
    holdout_plan::copy_members(&q,&plan_dir,&st.0)?;
    let textures=prepare_texture_members(q.texture_bundle.as_deref(),&plan_dir,&st.0,integrated)?;
    let texture_mip_bytes=textures.as_ref().map_or(0,TextureSet::mip_bytes);
    let texture_count=textures.as_ref().map_or(0,TextureSet::len);
    let environment=match (q.environment_probe.as_ref(),validated_probe.as_ref()){
        (Some(h),Some(v))=>Some(probe_plan::prepare(h,v,&plan_dir,&st.0,texture_mip_bytes,q.reference_white_nits)?),
        (None,None)=>None,
        _=>return Err("internal: native environment probe validated identity missing".into()),
    };
    let environment_retained_bytes=environment.as_ref().map_or(0,|p|p.retained_bytes());
    let environment_workspace=environment.as_ref().map(|p|p.workspace());
    let mut receipts=Vec::with_capacity(n);let mut frames=Vec::with_capacity(n);
    // DecodeStream's rendezvous can have a worker-held raw frame AND a
    // main-held one. The linear frame and KIMOPX hash encode overlap too.
    let raw_queue=bytes.saturating_mul(2);
    let linear_and_encode=pixels.saturating_mul(32).saturating_add(16);
    // Main-held raw data is already live by this phase. The additional raw
    // frame accounts for a concurrently possible worker-held decoder frame.
    let linear_headroom=bytes.checked_add(linear_and_encode).ok_or("native linear and encode workspace overflow")?;
    let predecode_headroom=raw_queue.saturating_add(linear_and_encode).saturating_add(exposure_extra).saturating_add(holdout_resident);
    let (readback_reserve,writer_headroom)=crate::ext::scene_linear_beauty::stamped_composite_workspace(w as usize,h as usize)?;
    // The strict reader's own reserve is exact for our encoding; allow an
    // extra metadata parse and an asynchronously allocated raw queue. The
    // preflight thresholds only evict optional geometry/lights, never reject
    // a shot the original ephemeral path could otherwise render.
    let readback_headroom=readback_reserve.saturating_add(1<<20).saturating_add(raw_queue);
    let writer_headroom=writer_headroom.saturating_add(raw_queue);
    // Separate write vs verify phases. Never sum disjoint scratch. Plan7
    // admits the conservative writer estimate as well as exact readback.
    let writer_admission=writer_headroom.max(readback_headroom);
    let mut stage_workspace=json!({"predecode_additional_bytes":predecode_headroom,
        "strict_exr_readback_bytes":readback_reserve,
        "readback_eviction_headroom_bytes":readback_headroom,
        "writer_eviction_headroom_bytes":writer_headroom});
    if q.exposure.is_some(){stage_workspace["held_plate_exposure_extra_mandatory_bytes"]=json!(exposure_extra);}
    if integrated{
        stage_workspace["integrated_source_copy_verify_workspace_bytes"]=json!(probe_plan::COPY_VERIFY_WORKSPACE_BYTES);
        stage_workspace["integrated_linear_encode_live_admission_bytes"]=json!(linear_headroom);
        stage_workspace["integrated_return_readback_raw_queue_header_admission_bytes"]=json!(readback_headroom);
        stage_workspace["integrated_writer_and_readback_disjoint_headroom_estimate_bytes"]=json!(writer_admission);
        stage_workspace["integrated_holdout_hash_and_raw_queue_workspace_bytes"]=json!(raw_queue.checked_add(holdout_plan::INTEGRATED_HASH_WORKSPACE_BYTES).ok_or("foreground holdout hash workspace overflow")?);
        stage_workspace["integrated_holdout_header_preparse_and_raw_queue_estimate_bytes"]=json!(raw_queue.checked_add(holdout_plan::INTEGRATED_HEADER_WORKSPACE_BYTES).ok_or("foreground holdout header workspace overflow")?);
    }
    if offaxis.is_some(){
        stage_workspace["reviewed_optical_copy_verify_workspace_bytes"]=json!(probe_plan::COPY_VERIFY_WORKSPACE_BYTES);
        stage_workspace["reviewed_optical_linear_encode_live_admission_bytes"]=json!(linear_headroom);
        stage_workspace["reviewed_optical_writer_and_readback_disjoint_headroom_estimate_bytes"]=json!(writer_admission);
    }
    if holdout_bytes>0{
        stage_workspace["foreground_holdout_resident_bytes_per_picture"]=json!(holdout_resident);
        stage_workspace["foreground_holdout_bundle_encoded_bytes"]=json!(holdout_bytes);
    }
    if textures.is_some(){
        // Unlike optional BVH/light retention, prepared texture mip levels
        // are essential throughout the entire textured shot. Require their
        // aggregate plus a necessary frame/readback workspace before spawning
        // the raw decoder, then test the live process's additional headroom.
        // No double-charging already resident mips to resource_limits::reserve.
        let read_write=if integrated{writer_admission}else{readback_headroom};
        let minimum_frame_workspace=predecode_headroom.max(read_write.saturating_add(pixels.saturating_mul(16)));
        let mandatory=texture_mip_bytes.checked_add(minimum_frame_workspace).ok_or("mandatory textured composite workspace overflow")?;
        let limit=crate::resource_limits::current().memory_bytes.min(crate::guard::BUDGET.load(std::sync::atomic::Ordering::Relaxed) as u64);
        if mandatory as u64>limit{return Err("limit_exceeded: immutable material mips plus native frame/readback workspace exceed session memory budget".into());}
        crate::resource_limits::reserve(minimum_frame_workspace)?;
        stage_workspace["texture_mip_bytes"]=json!(texture_mip_bytes);
        stage_workspace["texture_encoded_bytes"]=json!(texture_bytes);
        stage_workspace["mandatory_mips_and_frame_workspace_bytes"]=json!(mandatory);
        let immutable=texture_mip_bytes.checked_add(environment_retained_bytes).ok_or("immutable mip and environment workspace overflow")?;
        let with_environment=immutable.checked_add(minimum_frame_workspace).ok_or("mandatory native environment frame workspace overflow")?;
        if environment.is_some(){
            if with_environment as u64>limit{return Err("limit_exceeded: immutable material mips plus environment and native frame/readback workspace exceed session memory budget".into());}
            crate::resource_limits::reserve(minimum_frame_workspace)?;
            stage_workspace["environment_probe_encoded_bytes"]=json!(probe_encoded_bytes);
            stage_workspace["environment_probe_retained_bytes"]=json!(environment_retained_bytes);
            stage_workspace["mandatory_mips_probe_and_native_frame_workspace_bytes"]=json!(with_environment);
            if integrated{
                let combined=holdout::mandatory_environment_workspace(immutable,pixels,holdout_resident,q.exposure.is_some())?;
                if combined>with_environment||combined as u64>limit{
                    return Err("limit_exceeded: immutable material mips, environment, foreground holdout and plate/temporal workspace exceed session memory budget".into())
                }
                stage_workspace["mandatory_integrated_holdout_render_bytes"]=json!(combined);
            }
        }
        if q.exposure.is_some(){
            // The shared held renderer also validates this exact lower bound
            // for direct Rust callers. Native minimum above includes the raw
            // queue/encode/readback overlap, so it must cover it as well.
            let held=exposure::mandatory_held_texture_workspace(texture_mip_bytes,pixels)?;
            if held>mandatory||held as u64>limit{return Err("limit_exceeded: immutable material mips plus held plate and temporal workspace exceed session memory budget".into());}
            stage_workspace["mandatory_mips_held_plate_and_temporal_render_bytes"]=json!(held);
            if environment.is_some(){
                let all=exposure::mandatory_held_texture_workspace(immutable,pixels)?;
                if all>with_environment||all as u64>limit{return Err("limit_exceeded: immutable material mips plus environment, held plate and temporal workspace exceed session memory budget".into());}
                stage_workspace["mandatory_mips_probe_held_plate_and_temporal_render_bytes"]=json!(all);
            }
        }
    }
    let mut renderer=match (textures,environment) {
        (Some(t),Some(e))=>composite::Sequence::new_with_environment(q.scene,q.options.clone(),t,0,e)?,
        (Some(t),None)=>composite::Sequence::new_with_textures(q.scene,q.options.clone(),t,0)?,
        (None,None)=>composite::Sequence::new(q.scene,q.options.clone())?,
        (None,Some(_))=>return Err("plan.6 reviewed probe requires immutable typed texture bundle".into()),
    };
    // Single actual scene-bound prepared probe and its constant receiver
    // irradiance have been established BEFORE the first native picture.
    let environment_receipt=environment_workspace.map(|ws|json!({"prepared_environment_probe_count":1,
        "prepared_texture_set_count":1,"render_sampling":q.render_sampling,"reviewed_environment_probe":q.environment_probe,
        "working_gamut":0,"reference_white_nits":q.reference_white_nits,"receiver_irradiance":renderer.environment_receiver_irradiance(),
        "bake_integration_terms":ws.bake_terms,"source_decode_workspace_bytes":ws.source_decode_workspace_bytes,
        "preparation_additional_bytes":ws.preparation_additional_bytes,
        "native_copy_verify_workspace_bytes":probe_plan::COPY_VERIFY_WORKSPACE_BYTES,
        "native_preparation_workspace_bytes":validated_probe.as_ref().map(|v|v.preparation_workspace_bytes),
        "baked_payload_bytes":ws.baked_payload_bytes,
        "baked_level_headers_bytes":ws.baked_level_headers_bytes,"baked_polar_metadata_bytes":ws.baked_polar_metadata_bytes,
        "retained_bytes":environment_retained_bytes,"lighting":"distant unoccluded split-sum GGX, indirect diffuse AO only, explicit direct beam visibility retained, no display transform or inferred source lighting"}));
    let pix=p.decoded_picture["pix_fmt"].as_str().ok_or("native 444 profile missing")?;
    let mut cmd=native_plate_ffmpeg(&movie);
    cmd.args(["-map","0:v:0","-an","-sn","-dn","-fps_mode","passthrough","-c:v","rawvideo","-threads:v","1","-pix_fmt",&format!("+{pix}"),"-f","rawvideo","-"]);
    let mut stream=crate::color::process::DecodeStream::new(&mut cmd,bytes,n,remaining(deadline)?)?;
    let mut decoded_holdouts=0usize;
    for (row,plan) in p.plate_frames.iter().zip(&q.frames){
        crate::guard::check();remaining(deadline)?;
        renderer.release_for_workspace(predecode_headroom);
        let map=plan.holdout.as_ref().map(|member|holdout_plan::read_map(&mut renderer,&st.0,member,(w as usize,h as usize),raw_queue,integrated)).transpose()?;
        if map.is_some(){decoded_holdouts=decoded_holdouts.checked_add(1).ok_or("foreground holdout count overflow")?;}
        renderer.release_for_workspace(predecode_headroom);
        let data=stream.next()?.ok_or("native 444 decode ended before every reviewed ordinal")?;
        if crate::deps::sha256_hex(&data)!=row.decoded_sha256{return Err(format!("decoded source hash mismatch at native ordinal {}",row.source_ordinal));}
        admit_native_frame_phase(&mut renderer,linear_headroom,strict_io)?;
        let frame=linear_frame(&data,w as usize,h as usize,bits,q.reference_white_nits)?;
        let linear_sha=crate::deps::sha256_hex(&crate::pixels::encode(&frame)?[16..]);drop(data);
        let (rendered,stats,temporal)=if let Some(grid)=q.exposure{
            let poses=plan.samples.as_deref().ok_or("held plate exposure poses missing")?;
            let held_headroom=raw_queue.saturating_add(exposure_extra);
            renderer.release_for_workspace(held_headroom);
            crate::resource_limits::reserve(held_headroom)?;
            let out=if integrated{
                let map=map.as_ref().ok_or("integrated held foreground holdout map missing")?;
                let reviewed=plan.holdout.as_ref().ok_or("integrated held foreground holdout identity missing")?;
                renderer.render_environment_holdout_exposure(frame,grid,poses,reviewed.camera,map)?
            }else{renderer.render_exposure(frame,grid,poses)?};
            let mut t=temporal_receipt(grid,plan,row,rate,out.stats)?;
            if integrated{
                let reviewed=plan.holdout.as_ref().ok_or("integrated held foreground holdout identity missing")?;
                t["held_foreground_map_sha256"]=json!(reviewed.sha256);
                t["held_foreground_camera"]=json!(reviewed.camera);
            }
            let summary=json!({"temporal_taps":poses.len(),"cumulative_traversal_work":t["cumulative_traversal_work"],"traversal_work_limit":t["traversal_work_limit"]});
            (out.frame,summary,Some(t))
        }else{
            let result=if let Some(v)=offaxis.as_ref(){
                // Render with the exact approved packet row (already proven
                // bit-identical to the plan camera alias), not any inference.
                let camera=q.reviewed_camera_packet.as_ref().ok_or("reviewed native camera packet missing")?.camera_at(row.plate_index)?;
                renderer.render_offaxis_sharp(frame,camera,plan.node_worlds.as_deref(),&v.gate)?
            }else if integrated{
                let map=map.as_ref().ok_or("integrated foreground holdout map missing")?;
                renderer.render_environment_holdout(frame,plan.camera,plan.node_worlds.as_deref(),map)?
            }else if let Some(map)=map.as_ref(){renderer.render_holdout(frame,plan.camera,plan.node_worlds.as_deref(),map)?}
            else{renderer.render(frame,plan.camera,plan.node_worlds.as_deref())?};
            (result.frame,serde_json::to_value(result.stats).map_err(|e|e.to_string())?,None)
        };
        drop(map);
        admit_native_frame_phase(&mut renderer,writer_admission,strict_io)?;
        let name=frame_name(row.plate_frame,"exr");let dest=st.0.join(&name);
        crate::ext::scene_linear_beauty::write_stamped_composite(&rendered,dest.to_str().ok_or("native return path not UTF-8")?,q.reference_white_nits,row.plate_frame,(rate.num,rate.den))?;
        // Prove actual stamped EXR is accepted by the SAME strict existing ingest
        // and preserves every F32 bit. Never make a manifest for a partial file.
        admit_native_frame_phase(&mut renderer,readback_headroom,strict_io)?;
        let back=renderer.verify_readback(||crate::color::exr_channels::returned_beauty(&dest,(w as usize,h as usize),true,0,q.reference_white_nits,row.plate_frame,(rate.num,rate.den)))?;
        if back.d.len()!=rendered.d.len()||!back.d.iter().zip(&rendered.d).all(|(x,y)|x.to_bits()==y.to_bits()){
            return Err("native composite EXR round-trip sample identity mismatch".into());
        }
        let stored=crate::proxy::fingerprint(&dest)?;add_bytes(&mut total,stored.stamp.bytes,cap)?;
        OpenOptions::new().read(true).write(true).open(&dest).map_err(|e|e.to_string())?.sync_all().map_err(|e|e.to_string())?;
        frames.push(json!({"plate_frame":row.plate_frame,"source_ordinal":row.source_ordinal,"sha256":stored.sha256,"bytes":stored.stamp.bytes}));
        let mut receipt=json!({"plate_frame":row.plate_frame,"source_ordinal":row.source_ordinal,"source_decoded_sha256":row.decoded_sha256,"linear_plate_sample_sha256":linear_sha,"camera":plan.camera,"stats":stats});
        if let Some(t)=temporal{receipt["held_plate_exposure"]=t;}
        if let Some(h)=&plan.holdout{receipt["reviewed_foreground_holdout"]=json!(h);}
        receipts.push(receipt);
    }
    if integrated&&decoded_holdouts!=n{return Err("integrated foreground holdout decode count differs from native pictures".into());}
    if stream.next()?.is_some(){return Err("native source decode unexpectedly emitted an extra picture".into());}stream.finish()?;drop(stream);
    // Release retained geometry/lights before manifests, hashing and publication.
    let preparation=renderer.finish();
    if crate::proxy::fingerprint(&movie)?.sha256!=p.output_sha256||crate::proxy::fingerprint(&original_movie)?.sha256!=p.output_sha256||read_reviewed(&mp,plate_sha)?!=pb||read_reviewed(&qp,plan_sha)?!=qb{return Err("reviewed source or scene plan changed before native composite return publication".into());}
    verify_texture_members(q.texture_bundle.as_deref(),&plan_dir,&st.0,true)?;
    holdout_plan::verify_members(&q.frames,&plan_dir,&st.0)?;
    probe_plan::verify_members(q.environment_probe.as_ref(),&plan_dir,&st.0)?;
    fs::remove_file(&movie).map_err(|e|e.to_string())?;
    let manifest=json!({"schema":"kimo.native-shot-return.1","plate_manifest_sha256":plate_sha,"plate_movie_sha256":p.output_sha256,"source_clip_id":p.clip_id,"source_asset_id":p.asset_id,"source_original_sha256":p.original_sha256,"facility_shot_id":q.facility_shot_id,"facility_version":q.facility_version,"width":w,"height":h,"color":{"transfer":"scene_linear","gamut":0,"reference_white":q.reference_white_nits,"alpha":"associated"},"frames":frames});
    let verified:Facility=serde_json::from_value(manifest.clone()).map_err(|e|e.to_string())?;validate_facility(&verified,&p,plate_sha,w,h)?;
    let mb=serde_json::to_vec_pretty(&manifest).map_err(|e|e.to_string())?;add_bytes(&mut total,mb.len() as u64,cap)?;
    let manifest_sha=write_bytes(&st.0.join("return-manifest.json"),&mb)?;
    write_bytes(&st.0.join("scene-plan.json"),&qb)?;
    let mut receipt=json!({"schema":"kimo.native-shot-composite-receipt.1","plate_manifest_sha256":plate_sha,"plate_movie_sha256":p.output_sha256,"scene_plan_sha256":plan_sha,"return_manifest_sha256":manifest_sha,"conform":"explicit limited-range BT.709 YUV444 8/10 NCL matrix and inverse BT.709 OETF with signed excursions, no clipping or view transform","registration":"caller-authored undistorted centered square-pixel pinhole at each exact native ordinal; no camera solve, optical calibration or rectification asserted","preparation":preparation,"stage_workspace":stage_workspace,"frames":receipts});
    if let Some(bundle)=q.texture_bundle.as_ref() {
        receipt["schema"]=json!("kimo.native-shot-composite-receipt.2");
        receipt["reviewed_texture_bundle"]=json!(bundle);
        receipt["prepared_texture_count"]=json!(texture_count);
        receipt["prepared_texture_working_gamut"]=json!(0);
        receipt["prepared_texture_mip_bytes"]=json!(texture_mip_bytes);
    }
    if let Some(grid)=q.exposure{
        receipt["schema"]=json!(if q.texture_bundle.is_some(){"kimo.native-shot-composite-receipt.4"}else{"kimo.native-shot-composite-receipt.3"});
        if q.texture_bundle.is_some(){
            // The sole prepare_texture_members call completed before owning
            // the Sequence; no preparation path exists inside render_exposure.
            receipt["prepared_texture_set_count"]=json!(1);
            receipt["texture_preparation_scope"]=json!("one immutable verified texture set across every native ordinal and temporal sample");
        }
        receipt["plate_temporal_policy"]=json!("held_observed_picture");receipt["exposure_grid"]=json!(grid);
        receipt["registration"]=json!("caller-authored undistorted centered square-pixel camera/world sample poses on the exact CFR logical grid within the reviewed original-source span; recorded plate held, no measured subframe camera/physical source shutter reconstruction");
    }
    if holdout_bytes>0{
        receipt["schema"]=json!("kimo.native-shot-composite-receipt.5");
        receipt["plate_holdout_policy"]=json!(holdout_plan::POLICY);
        receipt["holdout_semantics"]=json!("caller-authored exact registered raw camera-axis Z and binary M foreground map per selected native ordinal; primary visibility only, foreground wins exact ray-depth ties, no light casting, alpha reconstruction or measured metric depth");
    }
    if let Some(e)=environment_receipt.as_ref(){
        receipt["schema"]=json!("kimo.native-shot-composite-receipt.6");
        receipt["environment"]=e.clone();
    }
    if integrated{
        receipt["schema"]=json!("kimo.native-shot-composite-receipt.7");
        receipt["decoded_foreground_holdout_count"]=json!(decoded_holdouts);
        receipt["foreground_map_sampling"]=json!(if q.exposure.is_some(){"one reviewed Z/M map and bit-identical registered camera held across all authored CG world taps of each native picture"}else{"one reviewed Z/M map at each exact native registered camera"});
        receipt["registration"]=json!(if q.exposure.is_some(){"caller-authored centered square-pixel pinhole and registered foreground map fixed within each exact CFR held picture; authored CG world poses and joint visibility vary over ordered taps, no inferred source depth, camera motion or physical shutter reconstruction"}else{"caller-authored centered square-pixel pinhole and registered foreground Z/M per exact native picture; no inferred metric depth or source camera solve"});
    }
    if let Some(v)=offaxis.as_ref(){
        receipt["schema"]=json!("kimo.native-shot-composite-receipt.8");
        receipt["camera_registration"]=json!(offaxis_plan::REGISTRATION);
        receipt["camera_packet_provenance"]=json!("caller_reviewed");
        receipt["reviewed_camera_packet_sha256"]=json!(v.sha256);
        receipt["reviewed_optical_gate"]=json!(v.gate);
        receipt["source_original_sha256"]=json!(p.original_sha256);
        receipt["registration"]=json!("caller-reviewed source-bound optical gate and exact native-ordinal Camera-v2 poses with explicit zero distortion; source sampling grid unchanged, virtual CG/receiver rays use original focal_px and fractional edge-origin principal point; sharp scalar serial, not measured calibration, inferred tracking, lens rectification or sensor reconstruction");
    }
    let rb=serde_json::to_vec_pretty(&receipt).map_err(|e|e.to_string())?;add_bytes(&mut total,rb.len() as u64,cap)?;write_bytes(&st.0.join("native-composite-receipt.json"),&rb)?;
    package::sync_dir(&st.0)?;crate::guard::check();remaining(deadline)?;package::publish(&st.0,&target)?;
    let synced=cfg!(unix)&&target.parent().is_some_and(|p|package::sync_dir(p).is_ok());
    let mut result=json!({"directory":target,"return_manifest_sha256":manifest_sha,"plate_manifest_sha256":plate_sha,"scene_plan_sha256":plan_sha,"native_returned_frames":n,"record_frames":p.record_frame_map.len(),"project_changed":false,"parent_directory_sync":synced,"next_tool":"ingest_native_shot_return","preparation":preparation,"stage_workspace":stage_workspace,"scope":"verified exact native ordinal decode, explicit BT709 444 float conform, caller-authored camera and native joint CG/shadow; no automatic tracking/rectification or unsupported color conversion"});
    if let Some(bundle)=q.texture_bundle.as_ref(){
        result["reviewed_texture_bundle"]=json!(bundle);
        result["prepared_texture_count"]=json!(texture_count);
        result["prepared_texture_mip_bytes"]=json!(texture_mip_bytes);
    }
    if let Some(grid)=q.exposure{
        result["plate_temporal_policy"]=json!("held_observed_picture");result["exposure_grid"]=json!(grid);
        if q.texture_bundle.is_some(){result["prepared_texture_set_count"]=json!(1);}
        result["scope"]=json!(if q.texture_bundle.is_some(){"verified exact CFR source/plate ordinals in the reviewed turnover held at every authored centered pinhole camera/world pose; joint opaque typed immutable PBR CG and receiver shadow exposure, all taps share one prepared material bundle, one unchanged return-clock picture per plate ordinal, not source exposure reconstruction or measured subframe tracking"}else{"verified exact CFR source/plate ordinals in the reviewed turnover held at every authored centered pinhole camera/world pose; joint scalar CG and receiver shadow exposure, one unchanged return-clock picture per plate ordinal, not source exposure reconstruction or measured subframe tracking"});
    }
    if holdout_bytes>0{
        result["plate_holdout_policy"]=json!(holdout_plan::POLICY);
        result["reviewed_foreground_holdout_count"]=json!(n);
        result["scope"]=json!("verified native ordinal decode, caller-bound sharp scalar CG/receiver shadows and registered camera-axis foreground holdout Z/M; primary visibility only, not measured depth or a new light caster");
    }
    if let Some(e)=environment_receipt{
        result["environment"]=e;
        result["scope"]=json!("verified exact native ordinals, explicit scene-linear Rec.709, typed immutable PBR and one reviewed distant HDR environment across sharp or exact held CG poses; joint foreground/direct receiver shadows, environment unoccluded irradiance, no actual source lighting/depth inference, local/plate reflection, GI or display transform");
    }
    if integrated{
        result["decoded_foreground_holdout_count"]=json!(decoded_holdouts);
        result["foreground_map_sampling"]=receipt["foreground_map_sampling"].clone();
        result["scope"]=json!("explicit reviewed binary Z/M primary visibility, immutable typed PBR and distant HDR probe in one joint native sharp or held CG exposure; held registered camera and source unchanged across authored world taps, winning real foreground source bits preserved, no measured depth, subframe tracking, real foreground light casting, local reflection or display transform");
    }
    if let Some(v)=offaxis{
        result["camera_registration"]=json!(offaxis_plan::REGISTRATION);
        result["camera_packet_provenance"]=json!("caller_reviewed");
        result["reviewed_camera_packet_sha256"]=json!(v.sha256);
        result["reviewed_optical_gate"]=json!(v.gate);
        result["scope"]=json!("verified native ordinal decode and caller-reviewed exact square-pixel off-axis zero-distortion optical metadata/poses; sharp scalar joint CG and receiver shadows through same virtual gate, no source picture warp, measured camera solve, automatic tracking or lens rectification");
    }
    Ok(result)
}
pub(in crate::ext::conform_source_media) fn command()->Command{
    Command{name:"render_native_shot_composite_return",mutates:false,description:"Render a verified native shot's exact picture ordinals through authored CG and shadows into a float EXR facility return. Supply original plate-map plus reviewed scene-plan.json containing every native ordinal/decoded hash, exact authored pinhole camera and optional complete node-world overrides. Limited-range tagged BT.709 YUV444 8/10 only, explicit inverse OETF to scene-linear Rec.709; no chroma/lens guessing, opaque CGI, full original raster, bounded 256 MiB raw decode span. Plan.1 scalar; plan.2 admits only direct reviewed TIFF PBR material assets with explicit color/data roles, exact byte identities and bounded immutable mips. Plan.3 scalar CG-only exposure over held pictures with exact CFR source intervals in the reviewed turnover: explicit ordered sample cameras/worlds and weights, cumulative per-output ray/work caps; not physical source shutter reconstruction. Plan.4 combines the exact plan.2 reviewed immutable PBR bundle and plan.3 held exposure: each tap uses the same prepared maps, cumulative ray/work and mandatory mip/temporal memory caps. Plan.5 sharp scalar uses a caller-reviewed registered raw FLOAT32 foreground holdout Z/M map for every native ordinal: primary visibility only, binary coverage, no inferred depth or added light casting. Plan.6 typed PBR with sharp or exact held exposure adds one reviewed immutable scene-linear Rec.709 HDR KIMOPX distant environment probe, bounded split-sum bake; direct light shadows and unoccluded receiver irradiance, no inferred source lighting or local reflections. Plan.7 integrates reviewed typed PBR and HDR probe with registered binary foreground Z/M, pixel_grid=1 serial, explicitly sharp or held CG exposure; held picture/map and exact camera fixed across every world-pose tap, foreground primary visibility only. Plan.8 sharp scalar pixel_grid=1 admits one strict inline reviewed_camera_packet with exact plate/source hashes, original PTS intervals, camera poses and explicit zero-distortion off-axis optical gate (focal and fractional principal point in edge-origin pixels); no measured camera solve or source rectification, no other asset/exposure options. Each EXR carries exact plate frame/rate stamps, is bit-verified by existing native ingest reader, and is recorded in the return manifest. Atomic new directory; no source/project change or metric matchmove claim.",schema:obj(vec![("plate_directory",s("absolute verified original native plate directory")),("plate_manifest_sha256",s("reviewed original plate-map.json SHA-256")),("plan_directory",s("separate absolute directory containing reviewed scene-plan.json")),("plan_manifest_sha256",s("reviewed exact scene-plan.json SHA-256")),("output_dir",s("new separate absolute directory")),("max_output_mib",json!({"type":"integer","minimum":16,"maximum":32768,"default":4096}))],&["plate_directory","plate_manifest_sha256","plan_directory","plan_manifest_sha256","output_dir"]),run}
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn durable_reviewed_texture_recheck_is_content_bound_and_regular(){
        let dir=std::env::temp_dir().join(format!("kimo-reviewed-material-recheck-{}-{}",std::process::id(),std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
        fs::create_dir(&dir).unwrap();
        struct Cleanup(std::path::PathBuf);
        impl Drop for Cleanup{fn drop(&mut self){let _=fs::remove_dir_all(&self.0);}}
        let _drop=Cleanup(dir.clone());
        // Mirror production's admitted canonical root. Windows may add a
        // verbatim path prefix when member() canonicalizes the child.
        let dir=input_dir(dir.to_str().expect("UTF-8 reviewed fixture root")).unwrap();
        let path=dir.join("asset.tif");let original=b"reviewed identity check fixture, not a TIFF decode";
        fs::write(&path,original).unwrap();
        let a=ReviewedTexture{file:"asset.tif".into(),bytes:original.len() as u64,sha256:crate::deps::sha256_hex(original),domain:Domain::Data,transform:Transform::default()};
        verify_texture_member(&dir,&a).unwrap();
        let modified=fs::metadata(&path).unwrap().modified().unwrap();
        let mut altered=original.to_vec();altered[0]^=1;fs::write(&path,&altered).unwrap();
        OpenOptions::new().write(true).open(&path).unwrap().set_times(fs::FileTimes::new().set_modified(modified)).unwrap();
        assert!(verify_texture_member(&dir,&a).unwrap_err().contains("content identity changed"));
        fs::write(&path,original).unwrap();
        verify_texture_member(&dir,&a).unwrap();
        #[cfg(unix)]{
            // Matching reviewed bytes in another file are not authority to
            // follow a substituted name during the post-render recheck.
            let other=dir.join("other.tif");fs::rename(&path,&other).unwrap();
            std::os::unix::fs::symlink(&other,&path).unwrap();
            assert!(verify_texture_member(&dir,&a).unwrap_err().contains("nonsymlink file"));
        }
    }
    #[test]
    fn native_444_eight_and_exact_scaled_ten_bit_codes_agree_and_keep_excursions(){
        // Two pixels, three planar channels. Neutral chroma; below nominal
        // black and above nominal white must retain signed/extended RGB.
        let raw8=[0u8,255,128,128,128,128];
        let raw10:Vec<u8>=raw8.iter().flat_map(|x|(u16::from(*x)*4).to_le_bytes()).collect();
        let a=linear_frame(&raw8,2,1,8,100.).unwrap();
        let b=linear_frame(&raw10,2,1,10,100.).unwrap();
        assert_eq!(a.d.iter().map(|x|x.to_bits()).collect::<Vec<_>>(),b.d.iter().map(|x|x.to_bits()).collect::<Vec<_>>());
        assert!(a.d[..3].iter().all(|x|*x<0.));assert!(a.d[4..7].iter().all(|x|*x>1.));
        assert_eq!((a.d[3],a.d[7]),(1.,1.));
        let mut bad=raw10;bad[..2].copy_from_slice(&1024u16.to_le_bytes());
        assert!(linear_frame(&bad,2,1,10,100.).err().unwrap().contains("upper bits"));
    }
    #[test]
    fn integrated_live_linear_encode_writer_and_return_readback_refuse_before_allocation(){
        let scene:Scene=serde_json::from_value(json!({"sources":[{"kind":"primitive","primitive":{"kind":"sphere","radius":0.5,"longitude_slices":8,"latitude_slices":4}}],
            "nodes":[{"source":0,"material":0,"world":[[1,0,0,0],[0,1,0,0],[0,0,1,2],[0,0,0,1]]}],
            "materials":[{"albedo":[0.5,0.5,0.5],"metallic":0,"roughness":0.5,"base":null,"metal_rough":null,"occlusion":null,"normal":null,"ao_strength":1,"normal_scale":1,"double_sided":false}],
            "lights":[],"camera":{"eye":[0,0,0],"pan":0,"tilt":0,"roll":0,"sensor_height":1,"focal_length":1,"near":0.1}})).unwrap();
        let opts:shadow_catcher::Options=serde_json::from_value(json!({"receiver":{"center":[0,0,4],"normal":[0,0,-1],"u_axis":[1,0,0],"half_size":[10,10]},"ambient_irradiance":[0,0,0],"pixel_grid":1})).unwrap();
        let mut renderer=composite::Sequence::new(scene,opts).unwrap();
        let pixels=32*32;let bytes=pixels*3;let raw_queue=2*bytes;
        let linear_headroom=bytes+32*pixels+16;
        let (strict_exr,writer_estimate)=crate::ext::scene_linear_beauty::stamped_composite_workspace(32,32).unwrap();
        let readback_headroom=strict_exr+(1<<20)+raw_queue;
        let writer_admission=(writer_estimate+raw_queue).max(readback_headroom);
        for additional in [linear_headroom,writer_admission,readback_headroom]{
            let mut limits=crate::resource_limits::current();limits.memory_bytes=(additional-1) as u64;
            {
                let _scope=crate::resource_limits::install(limits);
                // The new profile must refuse this exact stage's additional
                // allocation even after eviction; the old helper deliberately
                // retains legacy eviction-only semantics.
                let err=admit_native_frame_phase(&mut renderer,additional,true).unwrap_err();
                assert!(err.starts_with("memory_bytes="),"{err}");
                assert!(admit_native_frame_phase(&mut renderer,additional,false).is_ok());
            }
            limits.memory_bytes=(additional+(1<<20)) as u64;
            let _scope=crate::resource_limits::install(limits);
            assert!(admit_native_frame_phase(&mut renderer,additional,true).is_ok());
        }
    }

}
