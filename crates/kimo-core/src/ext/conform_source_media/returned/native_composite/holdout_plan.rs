//! Native per-ordinal foreground visibility map. An identity-pinned raw
//! EXR assertion accompanying a caller-authored exact shot camera.
use super::*;
use crate::threed::scene_beauty::composite::holdout;
pub(super) const SCHEMA:&str="kimo.native-shot-composite-plan.5";
pub(super) const POLICY:&str="foreground_camera_axis_z_binary_v1";
const MAX_MEMBER:u64=192<<20;
const MAX_BUNDLE:u64=512<<20;
#[derive(Deserialize,Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ReviewedHoldout{
    file:String,
    bytes:u64,
    sha256:String,
    plate_frame:i64,
    source_ordinal:usize,
    source_pts:i64,
    source_interval_end_pts:i64,
    source_decoded_sha256:String,
    camera:Camera,
}
pub(super) fn parse<'de,D:serde::Deserializer<'de>>(d:D)->Result<Option<ReviewedHoldout>,D::Error>{
    ReviewedHoldout::deserialize(d).map(Some)
}
pub(super) fn validate(q:&Plan,p:&OriginalPlate)->Result<u64,String>{
    if q.schema!=SCHEMA{
        if q.plate_holdout_policy.is_some()||q.frames.iter().any(|f|f.holdout.is_some()){
            return Err("foreground holdout fields require explicit plan.5; legacy plans do not accept foreground maps".into())
        }
        return Ok(0)
    }
    if q.plate_holdout_policy.as_deref()!=Some(POLICY)||q.options.pixel_grid!=1{
        return Err("plan.5 requires explicit foreground_camera_axis_z_binary_v1 policy and pixel_grid=1".into())
    }
    let mut bytes=0u64;
    for (frame,row) in q.frames.iter().zip(&p.plate_frames){
        let h=frame.holdout.as_ref().ok_or("plan.5 needs one reviewed foreground holdout for every original picture and handle")?;
        // Exact portable direct basename removes casefold collisions, output
        // EXR name collisions, path aliases and duplicate ordinal members.
        if h.file!=format!("holdout-{:06}.exr",row.plate_index)||h.bytes==0||h.bytes>MAX_MEMBER||!sha_ok(&h.sha256){
            return Err("foreground holdout needs exact direct holdout-NNNNNN.exr plate-index filename and reviewed nonempty <=192 MiB SHA-256 member".into())
        }
        if h.plate_frame!=row.plate_frame||h.source_ordinal!=row.source_ordinal
            ||h.source_pts!=row.source_pts||h.source_interval_end_pts!=row.source_interval_end_pts
            ||h.source_decoded_sha256!=row.decoded_sha256||!exposure::same_camera(h.camera,frame.camera){
            return Err("foreground holdout reviewed native ordinal, PTS interval, decoded picture or exact camera binding differs from plate/plan".into())
        }
        bytes=bytes.checked_add(h.bytes).ok_or("foreground holdout byte count overflow")?;
        if bytes>MAX_BUNDLE{return Err("reviewed foreground holdout bundle exceeds 512 MiB encoded member cap".into())}
    }
    Ok(bytes)
}
pub(super) fn copy_members(q:&Plan,plan_dir:&Path,stage:&Path)->Result<(),String>{
    for h in q.frames.iter().filter_map(|f|f.holdout.as_ref()){
        crate::guard::check();
        copy_verified(&member(plan_dir,&h.file)?,&stage.join(&h.file),h.bytes,&h.sha256)?;
    }
    Ok(())
}
// The reviewed bytes stay in the private portable output, and original paths
// are independently rechecked before publication; never follow late symlinks.
fn verify_member(root:&Path,h:&ReviewedHoldout)->Result<PathBuf,String>{
    let path=member(root,&h.file)?;
    let before=crate::proxy::stamp(&path)?;
    if before.bytes!=h.bytes{return Err("foreground holdout member byte count changed".into())}
    let mut file=open_regular(&path)?;
    if file.metadata().map_err(|e|e.to_string())?.len()!=h.bytes{return Err("foreground holdout handle byte count changed".into())}
    crate::resource_limits::reserve(1<<20)?;
    let mut buf=vec![0u8;1<<20];let mut count=0u64;let mut digest=Sha256::new();
    loop{
        crate::guard::check();
        let n=file.read(&mut buf).map_err(|e|e.to_string())?;if n==0{break}
        count=count.checked_add(n as u64).ok_or("foreground holdout byte count overflow")?;
        if count>h.bytes{return Err("foreground holdout member grew during verification".into())}
        digest.update(&buf[..n]);
    }
    if count!=h.bytes||digest.finish_hex()!=h.sha256||member(root,&h.file)?!=path||crate::proxy::stamp(&path)?!=before{
        return Err("reviewed foreground holdout content identity changed".into())
    }
    Ok(path)
}
pub(super) fn verify_members(frames:&[PlanRow],plan_dir:&Path,stage:&Path)->Result<(),String>{
    for h in frames.iter().filter_map(|f|f.holdout.as_ref()){
        verify_member(stage,h)?;verify_member(plan_dir,h)?;
    }
    Ok(())
}
/// One map is owned per native picture. A strict immutable EXR read can
/// drop optional geometry/light retention and retry only a typed memory
/// refusal. The actual reader also admits its exact block workspace plus
/// the concurrently possible raw decoder queue before allocating.
pub(super) fn read_map(
    renderer:&mut composite::Sequence,stage:&Path,h:&ReviewedHoldout,dims:(usize,usize),raw_queue:usize
)->Result<holdout::Map,String>{
    let pixels=dims.0.checked_mul(dims.1).ok_or("foreground holdout raster size overflow")?;
    renderer.release_for_workspace(1<<20);
    let private=verify_member(stage,h)?;
    let headroom=pixels.checked_mul(32).and_then(|n|n.checked_add(raw_queue)).ok_or("foreground holdout decode workspace overflow")?;
    renderer.release_for_workspace(headroom);
    let raw=renderer.verify_readback(||crate::color::exr_channels::registered_holdout(&private,dims,raw_queue))?;
    renderer.release_for_workspace(1<<20);
    if verify_member(stage,h)?!=private{return Err("foreground holdout member path changed during exact raw read".into())}
    holdout::Map::from_registered(dims.0,dims.1,raw)
}
