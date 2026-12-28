//! Stateless, source-native camera measurement. No timeline/cache/proxy
//! sampling, legacy solve store, source rectification or inferred intrinsics.
//! The reviewed turnaround picture bytes, not their record-clock repeats,
//! are the actual observations. A complete candidate is NOT caller approval.
use super::*;
use crate::{camera_projection::{Camera,NativePinholeGate},sfm};

const MAX_NATIVE_FRAMES:usize=32;
const MAX_NATIVE_PIXELS:usize=1_048_576;
const MAX_ENCODED_BYTES:u64=256<<20;
const MAX_FEATURES:usize=300;
const WORLD_MAX:f64=1e9;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request{
    plate_directory:String,
    plate_manifest_sha256:String,
    optical_gate:NativePinholeGate,
    mode:String,
    world_units_per_solver_unit:f64,
    near:f64,
    #[serde(default="default_features")]
    max_features:usize,
    #[serde(default="default_keyframes")]
    max_keyframes:usize,
    #[serde(default="default_thresh")]
    reproj_thresh:f64,
}
fn default_features()->usize{200}
fn default_keyframes()->usize{12}
fn default_thresh()->f64{2.}
pub(crate) fn schema()->Value{
    json!({"type":"object","additionalProperties":false,
        "description":"Stateless source-ordinal camera measurement. No clip, project cache, legacy solve ID, self-calibration or approval. Exact verified native plate, fixed reviewed optical gate, explicit hypothesis.",
        "required":["plate_directory","plate_manifest_sha256","optical_gate","mode","world_units_per_solver_unit","near"],
        "properties":{
            "plate_directory":{"type":"string","description":"absolute reviewed native plate directory with plate-map.json and plate.mov"},
            "plate_manifest_sha256":{"type":"string","pattern":"^[0-9a-f]{64}$"},
            "optical_gate":{"type":"object","additionalProperties":false,
                "required":["width","height","focal_px","cx_px","cy_px","coordinate_convention","k1","k2","p1","p2"],
                "properties":{"width":{"type":"integer","minimum":64,"maximum":4096},"height":{"type":"integer","minimum":64,"maximum":4096},
                    "focal_px":{"type":"number","minimum":1,"maximum":1000000},"cx_px":{"type":"number","minimum":0},"cy_px":{"type":"number","minimum":0},
                    "coordinate_convention":{"type":"string","enum":["origin_zero_edges_centers_half"]},
                    "k1":{"type":"number","const":0},"k2":{"type":"number","const":0},"p1":{"type":"number","const":0},"p2":{"type":"number","const":0}}},
            "mode":{"type":"string","enum":["full","rotation"],"description":"explicit geometry hypothesis; full requires translation/parallax, rotation returns directions only; no guessed fallback"},
            "world_units_per_solver_unit":{"type":"number","exclusiveMinimum":0,"maximum":WORLD_MAX},
            "near":{"type":"number","exclusiveMinimum":0,"maximum":WORLD_MAX},
            "max_features":{"type":"integer","minimum":100,"maximum":MAX_FEATURES,"default":200},
            "max_keyframes":{"type":"integer","minimum":4,"maximum":16,"default":12},
            "reproj_thresh":{"type":"number","minimum":0.5,"maximum":4,"default":2}
        }})
}
fn request_opts(q:&Request)->Result<sfm::SolveOpts,String>{
    if !matches!(q.mode.as_str(),"full"|"rotation")
        ||!(100..=MAX_FEATURES).contains(&q.max_features)||!(4..=16).contains(&q.max_keyframes)
        ||!q.reproj_thresh.is_finite()||!(0.5..=4.).contains(&q.reproj_thresh)
        ||!q.world_units_per_solver_unit.is_finite()||q.world_units_per_solver_unit<=0.||q.world_units_per_solver_unit>WORLD_MAX
        ||!q.near.is_finite()||q.near<=0.||q.near>WORLD_MAX{
        return Err("native source solve requires explicit hypothesis, bounded scale/near, features 100..300, keyframes 4..16 and reprojection threshold 0.5..4".into())
    }
    Ok(sfm::SolveOpts{focal_px:Some(q.optical_gate.focal_px),refine_focal:false,refine_pp:false,refine_dist:false,
        max_keyframes:q.max_keyframes,reproj_thresh:q.reproj_thresh,seed:7,tangential:false})
}
fn intrinsics(g:&NativePinholeGate)->sfm::Intr{
    sfm::Intr{f:g.focal_px,cx:g.cx_px,cy:g.cy_px,k1:0.,k2:0.,p1:0.,p2:0.}
}
fn same_intrinsics(k:sfm::Intr,g:&NativePinholeGate)->bool{
    [k.f,k.cx,k.cy,k.k1,k.k2,k.p1,k.p2].map(f64::to_bits)==[g.focal_px,g.cx_px,g.cy_px,g.k1,g.k2,g.p1,g.p2].map(f64::to_bits)
}
// Actual KLT samples use integer array-index centers; solve in raster-edge
// coordinates only after tracking, exactly once for every observation.
fn edge_observations(tracks:&mut [sfm::Track],n:usize,w:usize,h:usize)->Result<(),String>{
    for tr in tracks{
        crate::guard::check();
        let mut previous=None;
        for (i,x,y) in &mut tr.obs{
            if *i>=n||previous.is_some_and(|p|p>=*i)||!x.is_finite()||!y.is_finite()
                ||!(0. ..=(w-1) as f64).contains(x)||!(0. ..=(h-1) as f64).contains(y){
                return Err("native KLT observation outside verified array grid or source order".into())
            }
            previous=Some(*i);*x+=0.5;*y+=0.5;
        }
    }
    Ok(())
}
// Bounded four-level pyramids, current/previous gray frames, detector's
// gradient/score/sorted candidate arrays, two raw decoder buffers, and
// bounded retained observation vectors. Reserve a conservative upper
// estimate before tracking; re-admit sparse solve workspace after raw IO
// is dropped. This is not a claim of measured exact process RSS.
fn workspace(pixels:usize,n:usize,features:usize)->Result<(usize,usize),String>{
    let observations=n.checked_mul(features).ok_or("native tracking observations overflow")?;
    if observations as u64>crate::resource_limits::current().max_samples{
        return Err("limit_exceeded: native camera observation cap".into())
    }
    let tracks=observations.checked_mul(1024).ok_or("native tracking workspace overflow")?;
    let tracking=pixels.checked_mul(160).and_then(|x|x.checked_add(tracks)).and_then(|x|x.checked_add(16<<20)).ok_or("native tracking workspace overflow")?;
    let solving=observations.checked_mul(2048).and_then(|x|x.checked_add(16<<20)).ok_or("native sparse solve workspace overflow")?;
    Ok((tracking,solving))
}
fn luma(raw:&[u8],pixels:usize,bits:usize)->Result<(Vec<f32>,String),String>{
    let bps=match bits{8=>1,10=>2,_=>return Err("unsupported native luma sample depth".into())};
    let len=pixels.checked_mul(bps).ok_or("native luma byte count overflow")?;
    if len.checked_mul(3)!=Some(raw.len()){return Err("verified native 444 frame length differs from optical raster".into())}
    let y=&raw[..len];let digest=crate::deps::sha256_hex(y);
    let mut g=Vec::new();g.try_reserve_exact(pixels).map_err(|_|"native luma allocation failed")?;
    for (i,b) in y.chunks_exact(bps).enumerate(){
        if i%65536==0{crate::guard::check();}
        let v=if bits==8{f32::from(b[0])}else{
            let x=u16::from_le_bytes([b[0],b[1]]);
            if x>1023{return Err("native 10-bit luma code exceeds ten bits".into())}
            // Exact code scaling to approximately the legacy 0..255 tracker
            // range (up to 255.75 for legal packed 1023), no clipping/OETF.
            f32::from(x)*0.25
        };
        g.push(v)
    }
    Ok((g,digest))
}
// Verify the final reviewed original/private member via the bounded regular
// no-follow input opener, not a late generic fingerprint of a mutable name.
fn verify_movie_member(root:&Path,p:&OriginalPlate)->Result<(),String>{
    let name=member(root,"plate.mov")?;let before=crate::proxy::stamp(&name)?;
    if before.bytes!=p.output_bytes{return Err("reviewed native solve MOV byte identity changed".into())}
    let mut file=open_regular(&name)?;
    if file.metadata().map_err(|e|e.to_string())?.len()!=p.output_bytes{return Err("reviewed native solve MOV handle length changed".into())}
    crate::resource_limits::reserve(1<<20)?;
    let mut buf=vec![0u8;1<<20];let mut hash=Sha256::new();let mut count=0u64;
    loop{
        crate::guard::check();let n=file.read(&mut buf).map_err(|e|e.to_string())?;if n==0{break}
        count=count.checked_add(n as u64).ok_or("reviewed native solve MOV count overflow")?;
        if count>p.output_bytes{return Err("reviewed native solve MOV grew while hashing".into())}
        hash.update(&buf[..n]);
    }
    if count!=p.output_bytes||hash.finish_hex()!=p.output_sha256||member(root,"plate.mov")?!=name||crate::proxy::stamp(&name)?!=before{
        return Err("reviewed native solve MOV content identity changed".into())
    }
    Ok(())
}
// Recompute actual support of the returned geometry against the translated
// KLT observations. Refuse missing/nonfinite poses, invalid point-track
// membership, insufficient observed support or incomplete frame evidence.
fn measured_rows(sol:&sfm::Solution,tracks:&[sfm::Track],q:&Request,n:usize)->Result<(Vec<Camera>,Vec<Value>),String>{
    let expected_mode=if q.mode=="full"{"full"}else{"rotation_only"};
    if !same_intrinsics(sol.intr,&q.optical_gate)||sol.mode!=expected_mode||sol.poses.len()!=n||sol.registered!=n
        ||sol.frame_rms.len()!=n||!sol.rms.is_finite()||sol.rms<0.||sol.points.len()!=sol.point_track.len(){
        return Err("native camera solve incomplete or inconsistent; no complete packet can be inferred".into())
    }
    let min_support=if q.mode=="full"{10}else{8};
    let cut=q.reproj_thresh*3.;
    let mut counts=vec![0usize;n];let mut rejected=vec![0usize;n];let mut sums=vec![0.;n];
    let mut seen=std::collections::BTreeSet::new();
    for (point,&ti) in sol.points.iter().zip(&sol.point_track){
        crate::guard::check();
        if !seen.insert(ti)||point.iter().any(|v|!v.is_finite()||(q.mode=="full"&&(*v*q.world_units_per_solver_unit).abs()>WORLD_MAX)){
            return Err("invalid native camera solved point basis".into())
        }
        let tr=tracks.get(ti).ok_or("native camera solved track missing")?;
        for &(i,x,y) in &tr.obs{
            let pose=sol.poses.get(i).and_then(Option::as_ref).ok_or("native camera solve has an unregistered source picture")?;
            if let Some((u,v))=sfm::project(pose,point,&sol.intr){
                let s=(u-x).powi(2)+(v-y).powi(2);
                if s.is_finite()&&s.sqrt()<cut{counts[i]+=1;sums[i]+=s;continue}
            }
            rejected[i]+=1;
        }
    }
    let mut cameras=Vec::with_capacity(n);let mut metrics=Vec::with_capacity(n);
    for i in 0..n{
        crate::guard::check();
        let pose=sol.poses[i].as_ref().ok_or_else(||format!("native source picture {i} is unregistered"))?;
        if counts[i]<min_support||!sol.frame_rms[i].is_finite()||sol.frame_rms[i]<0.||!sums[i].is_finite(){
            return Err(format!("native source picture {i} has insufficient finite measured reprojection support ({} inliers, requires {min_support}); no pose fill",counts[i]))
        }
        if q.mode=="rotation"&&pose.t.iter().any(|v|*v!=0.){
            return Err("rotation hypothesis cannot output measured translation".into())
        }
        let camera=crate::ext::camera_solve::native_camera_from_pose(pose,q.optical_gate.focal_px/q.optical_gate.height as f64,q.world_units_per_solver_unit,q.near)?;
        crate::threed::scene_beauty::composite::validate_offaxis_camera(&camera,q.optical_gate.width as usize,q.optical_gate.height as usize,&q.optical_gate)?;
        cameras.push(camera);
        metrics.push(json!({"reprojection_rms_px":(sums[i]/counts[i] as f64).sqrt(),
            "solver_frame_rms_px":sol.frame_rms[i],"inlier_observations":counts[i],"other_solved_track_observations":rejected[i]}));
    }
    Ok((cameras,metrics))
}

pub(crate) fn run(a:&Value)->Result<Value,String>{
    let q:Request=serde_json::from_value(a.clone()).map_err(|e|format!("invalid native_plate solve request: {e}"))?;
    let opts=request_opts(&q)?;
    let deadline=Instant::now().checked_add(Duration::from_secs(crate::guard::limits().timeout_s)).ok_or("native solve deadline overflow")?;
    let original=input_dir(&q.plate_directory)?;
    let mp=member(&original,"plate-map.json")?;
    let pb=read_reviewed(&mp,&q.plate_manifest_sha256)?;
    let p:OriginalPlate=serde_json::from_slice(&pb).map_err(|e|format!("invalid reviewed native plate: {e}"))?;
    let (rate,w,h)=validate_plate(&p)?;
    let bits=native_composite::profile(&p)?;
    let n=p.plate_frames.len();let (w,h)=(w as usize,h as usize);
    let pixels=w.checked_mul(h).ok_or("native camera raster overflow")?;
    if !(4..=MAX_NATIVE_FRAMES).contains(&n)||w<64||h<64||pixels>MAX_NATIVE_PIXELS||p.output_bytes>MAX_ENCODED_BYTES{
        return Err("limit_exceeded: native camera solve requires 4..32 verified pictures including handles, each axis >=64, <=1048576 pixels and <=256 MiB encoded plate".into())
    }
    let bytes=pixels.checked_mul(if bits==8{3}else{6}).ok_or("native camera raw frame overflow")?;
    if bytes.checked_mul(n).is_none_or(|x|x>256<<20){return Err("limit_exceeded: native camera raw decode span".into())}
    // Only to validate the reviewed numerical gate before IO; no pose inferred.
    let neutral=Camera{eye:[0.;3],pan:0.,tilt:0.,roll:0.,sensor_height:1.,focal_length:q.optical_gate.focal_px/h as f64,near:q.near};
    crate::threed::scene_beauty::composite::validate_offaxis_camera(&neutral,w,h,&q.optical_gate)?;
    let (tracking_workspace,solving_workspace)=workspace(pixels,n,q.max_features)?;
    crate::resource_limits::reserve(tracking_workspace)?;
    let temp=std::env::temp_dir().canonicalize().map_err(|e|e.to_string())?;
    if temp.starts_with(&original){return Err("native camera solve requires transient staging separate from reviewed plate directory".into())}
    let st=stage(&temp.join("native-camera-solve"))?;
    if st.0.starts_with(&original){return Err("native camera solve requires transient staging separate from reviewed plate directory".into())}
    let movie=st.0.join("plate.mov");
    crate::resource_limits::reserve((2<<20)+(64<<10))?;
    copy_verified(&member(&original,"plate.mov")?,&movie,p.output_bytes,&p.output_sha256)?;
    verify_original_movie(&movie,&p,rate,deadline)?;
    verify_movie_member(&st.0,&p)?;
    // Same fixed native-decoder route as the verified return producer: no
    // project cache, seek, resampling, timeline FPS fit or orientation change.
    let pix=p.decoded_picture["pix_fmt"].as_str().ok_or("native camera picture format missing")?;
    let mut cmd=native_plate_ffmpeg(&movie);
    cmd.args(["-map","0:v:0","-an","-sn","-dn","-fps_mode","passthrough","-c:v","rawvideo","-threads:v","1","-pix_fmt",&format!("+{pix}"),"-f","rawvideo","-"]);
    // Admission is a fresh live-memory check, not a retained reservation.
    // Recheck after the file-copy/header/hash phase before allocating KLT
    // images alongside the two decoder buffers.
    crate::resource_limits::reserve(tracking_workspace)?;
    let mut stream=crate::color::process::DecodeStream::new_exact(&mut cmd,bytes,n,remaining(deadline)?)?;
    let mut seen=0usize;let mut luma_hashes=Vec::with_capacity(n);
    let mut tracks=sfm::build_tracks(&mut |i|{
        crate::guard::check();remaining(deadline)?;
        if i!=seen{return Err("native camera tracking requested an out-of-order source picture".into())}
        let row=p.plate_frames.get(i).ok_or("native camera tracking requested an unverified picture")?;
        let raw=stream.next()?.ok_or("native camera raw decode ended before reviewed source ordinal")?;
        if crate::deps::sha256_hex(&raw)!=row.decoded_sha256{
            return Err(format!("native camera decoded picture content mismatch at original ordinal {}",row.source_ordinal))
        }
        let (g,d)=luma(&raw,pixels,bits)?;seen+=1;luma_hashes.push(d);Ok(g)
    },n,w,h,q.max_features)?;
    if seen!=n||stream.next()?.is_some(){return Err("native camera tracking did not consume exactly complete verified source pictures".into())}
    stream.finish()?;drop(stream);
    if tracks.len()<30{return Err(format!("native source solve has only {} retained feature tracks; no measured camera packet",tracks.len()))}
    edge_observations(&mut tracks,n,w,h)?;
    crate::resource_limits::reserve(solving_workspace)?;
    let sol=sfm::solve_known_pinhole(&tracks,n,w as f64,h as f64,intrinsics(&q.optical_gate),&opts,&q.mode)?;
    crate::guard::check();remaining(deadline)?;
    let (cameras,metrics)=measured_rows(&sol,&tracks,&q,n)?;
    // Keep the reviewed snapshot until the actual solve is finished; detect
    // same-stat changes and source replacement before returning any packet.
    verify_movie_member(&st.0,&p)?;verify_movie_member(&original,&p)?;
    if read_reviewed(&member(&original,"plate-map.json")?,&q.plate_manifest_sha256)?!=pb{return Err("reviewed native plate manifest changed during camera solve".into())}
    let rows:Vec<_>=p.plate_frames.iter().zip(&cameras).map(|(r,c)|json!({
        "plate_index":r.plate_index,"plate_frame":r.plate_frame,"source_ordinal":r.source_ordinal,
        "source_pts":r.source_pts,"source_interval_end_pts":r.source_interval_end_pts,"source_decoded_sha256":r.decoded_sha256,"camera":c})).collect();
    let clock_json=|x:Clock|json!({"num":x.num,"den":x.den});
    // Intentionally NOT accepted by Plan8 until a caller actually reviews
    // these measurements and supplies its own explicit caller_reviewed
    // declaration with the exact scene-plan hash. No legacy store or apply.
    let candidate=json!({"schema":"kimo.reviewed-native-pinhole.1","provenance":"requires_caller_review",
        "plate_manifest_sha256":q.plate_manifest_sha256,"plate_movie_sha256":p.output_sha256,"source_original_sha256":p.original_sha256,
        "plate_rate":clock_json(p.plate_rate),"source_time_base":clock_json(p.source_time_base),"gate":q.optical_gate,"rows":rows});
    let digest=crate::deps::sha256_hex(&serde_json::to_vec(&candidate).map_err(|e|e.to_string())?);
    let measurements:Vec<_>=p.plate_frames.iter().zip(metrics).zip(luma_hashes).map(|((r,mut m),sha)|{
        m["plate_index"]=json!(r.plate_index);m["source_ordinal"]=json!(r.source_ordinal);
        m["source_decoded_sha256"]=json!(r.decoded_sha256);m["raw_luma_plane_sha256"]=json!(sha);m
    }).collect();
    crate::guard::check();remaining(deadline)?;
    Ok(json!({"schema":"kimo.native-ordinal-camera-measurement.1","project_changed":false,"legacy_solve_stored":false,
        "mode":sol.mode,"registered":n,"tracks":tracks.len(),"points":sol.points.len(),"solver_rms_px":sol.rms,
        "inlier_threshold_px":q.reproj_thresh*3.,"measurements":measurements,
        "intrinsics":"caller-reviewed fixed zero-distortion hypothesis; not self-calibrated",
        "observations":if bits==8{"exact decoded Y plane codes; KLT index coordinates translated +0.5 once before solve"}else{"exact decoded ten-bit Y plane codes divided by 4; KLT index coordinates translated +0.5 once before solve"},
        "world_units_per_solver_unit":q.world_units_per_solver_unit,"near":q.near,
        "geometry_scope":if q.mode=="rotation"{"rotation-only directions; no translation or recovered scene depth"}else{"estimated monocular geometry up to solver similarity; scale is caller-specified, not measured metric scale"},
        "source_scope":"verified selected native turnover MOV bytes and every decoded picture/PTS; original source SHA and original PTS are reviewed turnover records, not a reread of the original camera file or fitted timeline frames",
        "workspace_estimate":{"tracking_additional_bytes":tracking_workspace,"solving_additional_bytes":solving_workspace},
        "candidate_sha256":digest,"camera_packet_candidate":candidate,
        "review_required":true,"scope":"complete measured candidate for explicit caller review; not a Plan8 approval, persisted calibration, automatic matchmove or camera accuracy certification"}))
}

#[cfg(test)]
mod tests{
    use super::*;
    #[test]
    fn native_luma_uses_exact_code_planes_and_index_centers(){
        let raw=[16u8,235,128,128,128,128];let (g,h)=luma(&raw,2,8).unwrap();
        assert_eq!(g,vec![16.,235.]);assert_eq!(h,crate::deps::sha256_hex(&raw[..2]));
        let values=[64u16,1023,512,512,512,512];let raw:Vec<_>=values.into_iter().flat_map(u16::to_le_bytes).collect();
        let (g,h)=luma(&raw,2,10).unwrap();
        assert_eq!(g,vec![16.,255.75]);assert_eq!(h,crate::deps::sha256_hex(&raw[..4]));
        let mut bad=raw.clone();bad[1]=4;assert!(luma(&bad,2,10).is_err());assert!(luma(&raw[..11],2,10).is_err());
        let mut tracks=[sfm::Track{obs:vec![(0,7.,9.125),(1,8.25,10.75)]}];
        edge_observations(&mut tracks,2,320,240).unwrap();
        assert_eq!(tracks[0].obs,vec![(0,7.5,9.625),(1,8.75,11.25)]);
        let mut duplicate=[sfm::Track{obs:vec![(0,7.,9.),(0,8.,10.)]}];
        assert!(edge_observations(&mut duplicate,2,320,240).is_err());
        let mut outside=[sfm::Track{obs:vec![(0,320.,9.)]}];assert!(edge_observations(&mut outside,2,320,240).is_err());
    }
    #[test]
    fn known_offaxis_intrinsics_full_solve_matches_independent_camera_motion(){
        // Analytic source observations, not a fake video or engine-produced
        // pose truth. Camera yaw and nonplanar world points authored directly.
        let k=sfm::Intr{f:210.,cx:149.375,cy:110.125,k1:0.,k2:0.,p1:0.,p2:0.};
        let n=7usize;let center=|i:usize|{let t=i as f64;[0.38*t,0.04*(0.4*t).sin(),0.05*t]};
        let mut tracks=Vec::new();
        for j in 0..135usize{
            let x=[((j*31%137) as f64/136.-0.5)*6.,((j*53%139) as f64/138.-0.5)*4.,6.+((j*79%149) as f64/148.)*9.];
            let obs=(0..n).filter_map(|i|{
                let c=center(i);let q=[x[0]-c[0],x[1]-c[1],x[2]-c[2]];
                let theta=0.008*i as f64;let (s,c)=theta.sin_cos();
                let z=s*q[0]+c*q[2];let u=k.cx+k.f*(c*q[0]-s*q[2])/z;let v=k.cy+k.f*q[1]/z;
                (u>=5.&&u<315.&&v>=5.&&v<235.&&z>0.).then_some((i,u-0.5,v-0.5))
            }).collect::<Vec<_>>();
            if obs.len()==n{tracks.push(sfm::Track{obs});}
        }
        assert!(tracks.len()>60);
        edge_observations(&mut tracks,n,320,240).unwrap();
        let opts=sfm::SolveOpts{focal_px:Some(k.f),refine_focal:false,refine_dist:false,refine_pp:false,max_keyframes:n,reproj_thresh:1.,seed:7,tangential:false};
        let sol=sfm::solve_known_pinhole(&tracks,n,320.,240.,k,&opts,"full").expect("known fully translating off-axis solve");
        assert_eq!(sol.registered,n);assert!(sol.rms<0.1,"noiseless independent observation rms {}",sol.rms);
        assert_eq!([sol.intr.f,sol.intr.cx,sol.intr.cy].map(f64::to_bits),[k.f,k.cx,k.cy].map(f64::to_bits));
        let c1=center(1);let baseline=(c1[0]*c1[0]+c1[1]*c1[1]+c1[2]*c1[2]).sqrt();
        for (i,p) in sol.poses.iter().enumerate(){
            let p=p.as_ref().unwrap();let expected=center(i).map(|v|v/baseline);
            let got=p.center();
            assert!(got.into_iter().zip(expected).all(|(a,b)|(a-b).abs()<0.03),"baseline-gauged camera center {i}: {got:?} vs {expected:?}");
            let (s,c)=(0.008*i as f64).sin_cos();let expected=[[c,0.,-s],[0.,1.,0.],[s,0.,c]];
            assert!(p.r.iter().flatten().zip(expected.iter().flatten()).all(|(a,b)|(a-b).abs()<0.006),"relative rotation {i}");
        }
    }
}
