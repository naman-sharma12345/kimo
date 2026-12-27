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
    threed::{scene::Scene, scene_beauty::composite, shadow_catcher},
};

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
}

fn color_tag<'a>(p: &'a OriginalPlate, key: &str) -> Result<&'a str, String> {
    let rows=p.decoded_picture["color"].as_array().ok_or("original plate color tags missing")?;
    let mut found=rows.iter().filter(|r|r.get(0).and_then(Value::as_str)==Some(key));
    let tag=found.next().and_then(|r|r.get(1)).and_then(Value::as_str)
        .ok_or_else(||format!("explicit original plate {key} tag required"))?;
    if found.next().is_some(){return Err(format!("ambiguous original plate {key} tag"));}
    Ok(tag)
}
fn profile(p:&OriginalPlate) -> Result<usize,String> {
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
fn validate_plan(q:&Plan,p:&OriginalPlate,plate_sha:&str,w:u32,h:u32)->Result<(),String>{
    if q.schema!="kimo.native-shot-composite-plan.1" || q.plate_manifest_sha256!=plate_sha
        || q.plate_movie_sha256!=p.output_sha256 || !label_ok(&q.facility_shot_id) || !label_ok(&q.facility_version)
        || q.camera_registration!="authored_undistorted_centered_pinhole" || q.conform!="bt709_limited_444_inverse_oetf"
        || !q.reference_white_nits.is_finite() || !(1. ..=10000.).contains(&q.reference_white_nits) {
        return Err("invalid native composite plan identity, explicit undistorted pinhole registration or BT.709 conform".into());
    }
    if w>4096||h>4096{return Err("native composite return raster exceeds 4096 per axis".into());}
    if q.frames.len()!=p.plate_frames.len(){return Err("native composite plan needs every original native frame including handles".into());}
    crate::threed::scene::validate(&q.scene)?;
    // External texture and glTF paths would need separate hash pinning. Existing
    // opaque scalar material ray path is deterministic over the reviewed plan.
    if q.scene.materials.iter().any(|m|[&m.base,&m.metal_rough,&m.occlusion,&m.normal].iter().any(|x|x.is_some())){
        return Err("native composite return currently requires scalar opaque materials; external textures are not silently loaded".into());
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
    }
    // Do not silently disagree about the start camera. Every frame still uses
    // its explicit per-ordinal camera, including handles.
    if serde_json::to_value(q.scene.camera).map_err(|e|e.to_string())?!=serde_json::to_value(q.frames[0].camera).map_err(|e|e.to_string())?{
        return Err("base scene camera must equal first authored native frame camera".into());
    }
    Ok(())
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
    let bits=profile(&p)?;validate_plan(&q,&p,plate_sha,w,h)?;
    let n=p.plate_frames.len();let pixels=w as usize*h as usize;
    let bytes=pixels.checked_mul(if bits==8{3}else{6}).ok_or("native 444 frame bytes overflow")?;
    if bytes.checked_mul(n).is_none_or(|x|x>256*1024*1024){return Err("limit_exceeded: native composite return verified raw decode span exceeds bounded 256 MiB; use a shorter original shot turnover".into());}
    let cap=match a.get("max_output_mib"){None=>4096,Some(x)=>x.as_u64().filter(|v|(16..=32768).contains(v)).ok_or("max_output_mib must be integer 16..32768")?}<<20;
    let deadline=Instant::now().checked_add(Duration::from_secs(crate::guard::limits().timeout_s)).ok_or("native composite return deadline overflow")?;
    // Stage original verified source bytes in a private directory; all decode
    // hashes and actual working samples refer to those exact same immutable bytes.
    let mut total=0u64;for b in [p.output_bytes,pb.len() as u64,qb.len() as u64]{add_bytes(&mut total,b,cap)?;}
    let per_frame_est=(pixels as u64).saturating_mul(16).saturating_add(1<<20);
    let mut estimated=total;add_bytes(&mut estimated,per_frame_est.saturating_mul(n as u64),cap)?;
    crate::resource_limits::reserve(bytes.saturating_mul(2).saturating_add(pixels.saturating_mul(64)))?;
    let st=stage(&target)?;let movie=st.0.join("verified-source.mov");let original_movie=member(&original,"plate.mov")?;
    copy_verified(&original_movie,&movie,p.output_bytes,&p.output_sha256)?;
    verify_original_movie(&movie,&p,rate,deadline)?;
    if crate::proxy::fingerprint(&movie)?.sha256!=p.output_sha256{return Err("private verified source changed before native decode".into());}
    let pix=p.decoded_picture["pix_fmt"].as_str().ok_or("native 444 profile missing")?;
    let mut cmd=native_plate_ffmpeg(&movie);
    cmd.args(["-map","0:v:0","-an","-sn","-dn","-fps_mode","passthrough","-c:v","rawvideo","-threads:v","1","-pix_fmt",&format!("+{pix}"),"-f","rawvideo","-"]);
    let mut stream=crate::color::process::DecodeStream::new(&mut cmd,bytes,n,remaining(deadline)?)?;
    let mut receipts=Vec::with_capacity(n);let mut frames=Vec::with_capacity(n);
    let mut renderer=composite::Sequence::new(q.scene,q.options.clone())?;
    // DecodeStream's rendezvous can have a worker-held raw frame AND a
    // main-held one. The linear frame and KIMOPX hash encode overlap too.
    let raw_queue=bytes.saturating_mul(2);
    let linear_and_encode=pixels.saturating_mul(32).saturating_add(16);
    let predecode_headroom=raw_queue.saturating_add(linear_and_encode);
    let (readback_reserve,writer_headroom)=crate::ext::scene_linear_beauty::stamped_composite_workspace(w as usize,h as usize)?;
    // The strict reader's own reserve is exact for our encoding; allow an
    // extra metadata parse and an asynchronously allocated raw queue. The
    // preflight thresholds only evict optional geometry/lights, never reject
    // a shot the original ephemeral path could otherwise render.
    let readback_headroom=readback_reserve.saturating_add(1<<20).saturating_add(raw_queue);
    let writer_headroom=writer_headroom.saturating_add(raw_queue);
    let stage_workspace=json!({"predecode_additional_bytes":predecode_headroom,
        "strict_exr_readback_bytes":readback_reserve,
        "readback_eviction_headroom_bytes":readback_headroom,
        "writer_eviction_headroom_bytes":writer_headroom});
    for (row,plan) in p.plate_frames.iter().zip(&q.frames){
        crate::guard::check();remaining(deadline)?;
        renderer.release_for_workspace(predecode_headroom);
        let data=stream.next()?.ok_or("native 444 decode ended before every reviewed ordinal")?;
        if crate::deps::sha256_hex(&data)!=row.decoded_sha256{return Err(format!("decoded source hash mismatch at native ordinal {}",row.source_ordinal));}
        renderer.release_for_workspace(bytes.saturating_add(linear_and_encode));
        let frame=linear_frame(&data,w as usize,h as usize,bits,q.reference_white_nits)?;
        let linear_sha=crate::deps::sha256_hex(&crate::pixels::encode(&frame)?[16..]);drop(data);
        let result=renderer.render(frame,plan.camera,plan.node_worlds.as_deref())?;
        renderer.release_for_workspace(writer_headroom.max(readback_headroom));
        let name=frame_name(row.plate_frame,"exr");let dest=st.0.join(&name);
        crate::ext::scene_linear_beauty::write_stamped_composite(&result.frame,dest.to_str().ok_or("native return path not UTF-8")?,q.reference_white_nits,row.plate_frame,(rate.num,rate.den))?;
        // Prove actual stamped EXR is accepted by the SAME strict existing ingest
        // and preserves every F32 bit. Never make a manifest for a partial file.
        renderer.release_for_workspace(readback_headroom);
        let back=renderer.verify_readback(||crate::color::exr_channels::returned_beauty(&dest,(w as usize,h as usize),true,0,q.reference_white_nits,row.plate_frame,(rate.num,rate.den)))?;
        if back.d.len()!=result.frame.d.len()||!back.d.iter().zip(&result.frame.d).all(|(x,y)|x.to_bits()==y.to_bits()){
            return Err("native composite EXR round-trip sample identity mismatch".into());
        }
        let stored=crate::proxy::fingerprint(&dest)?;add_bytes(&mut total,stored.stamp.bytes,cap)?;
        OpenOptions::new().read(true).write(true).open(&dest).map_err(|e|e.to_string())?.sync_all().map_err(|e|e.to_string())?;
        frames.push(json!({"plate_frame":row.plate_frame,"source_ordinal":row.source_ordinal,"sha256":stored.sha256,"bytes":stored.stamp.bytes}));
        receipts.push(json!({"plate_frame":row.plate_frame,"source_ordinal":row.source_ordinal,"source_decoded_sha256":row.decoded_sha256,"linear_plate_sample_sha256":linear_sha,"camera":plan.camera,"stats":result.stats}));
    }
    if stream.next()?.is_some(){return Err("native source decode unexpectedly emitted an extra picture".into());}stream.finish()?;drop(stream);
    // Release retained geometry/lights before manifests, hashing and publication.
    let preparation=renderer.finish();
    if crate::proxy::fingerprint(&movie)?.sha256!=p.output_sha256||crate::proxy::fingerprint(&original_movie)?.sha256!=p.output_sha256||read_reviewed(&mp,plate_sha)?!=pb||read_reviewed(&qp,plan_sha)?!=qb{return Err("reviewed source or scene plan changed before native composite return publication".into());}
    fs::remove_file(&movie).map_err(|e|e.to_string())?;
    let manifest=json!({"schema":"kimo.native-shot-return.1","plate_manifest_sha256":plate_sha,"plate_movie_sha256":p.output_sha256,"source_clip_id":p.clip_id,"source_asset_id":p.asset_id,"source_original_sha256":p.original_sha256,"facility_shot_id":q.facility_shot_id,"facility_version":q.facility_version,"width":w,"height":h,"color":{"transfer":"scene_linear","gamut":0,"reference_white":q.reference_white_nits,"alpha":"associated"},"frames":frames});
    let verified:Facility=serde_json::from_value(manifest.clone()).map_err(|e|e.to_string())?;validate_facility(&verified,&p,plate_sha,w,h)?;
    let mb=serde_json::to_vec_pretty(&manifest).map_err(|e|e.to_string())?;add_bytes(&mut total,mb.len() as u64,cap)?;
    let manifest_sha=write_bytes(&st.0.join("return-manifest.json"),&mb)?;
    write_bytes(&st.0.join("scene-plan.json"),&qb)?;
    let receipt=json!({"schema":"kimo.native-shot-composite-receipt.1","plate_manifest_sha256":plate_sha,"plate_movie_sha256":p.output_sha256,"scene_plan_sha256":plan_sha,"return_manifest_sha256":manifest_sha,"conform":"explicit limited-range BT.709 YUV444 8/10 NCL matrix and inverse BT.709 OETF with signed excursions, no clipping or view transform","registration":"caller-authored undistorted centered square-pixel pinhole at each exact native ordinal; no camera solve, optical calibration or rectification asserted","preparation":preparation,"stage_workspace":stage_workspace,"frames":receipts});
    let rb=serde_json::to_vec_pretty(&receipt).map_err(|e|e.to_string())?;add_bytes(&mut total,rb.len() as u64,cap)?;write_bytes(&st.0.join("native-composite-receipt.json"),&rb)?;
    package::sync_dir(&st.0)?;crate::guard::check();remaining(deadline)?;package::publish(&st.0,&target)?;
    let synced=cfg!(unix)&&target.parent().is_some_and(|p|package::sync_dir(p).is_ok());
    Ok(json!({"directory":target,"return_manifest_sha256":manifest_sha,"plate_manifest_sha256":plate_sha,"scene_plan_sha256":plan_sha,"native_returned_frames":n,"record_frames":p.record_frame_map.len(),"project_changed":false,"parent_directory_sync":synced,"next_tool":"ingest_native_shot_return","preparation":preparation,"stage_workspace":stage_workspace,"scope":"verified exact native ordinal decode, explicit BT709 444 float conform, caller-authored camera and native joint CG/shadow; no automatic tracking/rectification or unsupported color conversion"}))
}
pub(in crate::ext::conform_source_media) fn command()->Command{
    Command{name:"render_native_shot_composite_return",mutates:false,description:"Render a verified native shot's exact picture ordinals through authored CG and shadows into a float EXR facility return. Supply original plate-map plus reviewed scene-plan.json containing every native ordinal/decoded hash, exact authored centered pinhole camera and optional complete node-world overrides. Limited-range tagged BT.709 YUV444 8/10 only, explicit inverse OETF to scene-linear Rec.709; no chroma/lens guessing, scalar opaque CGI, full original raster, bounded 256 MiB raw decode span. Each EXR carries exact plate frame/rate stamps, is bit-verified by existing native ingest reader, and is recorded in the return manifest. Atomic new directory; no source/project change or metric matchmove claim.",schema:obj(vec![("plate_directory",s("absolute verified original native plate directory")),("plate_manifest_sha256",s("reviewed original plate-map.json SHA-256")),("plan_directory",s("separate absolute directory containing reviewed scene-plan.json")),("plan_manifest_sha256",s("reviewed exact scene-plan.json SHA-256")),("output_dir",s("new separate absolute directory")),("max_output_mib",json!({"type":"integer","minimum":16,"maximum":32768,"default":4096}))],&["plate_directory","plate_manifest_sha256","plan_directory","plan_manifest_sha256","output_dir"]),run}
}

#[cfg(test)]
mod tests {
    use super::*;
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
}
