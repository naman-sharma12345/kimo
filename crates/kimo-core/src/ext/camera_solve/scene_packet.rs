//! Strict source-bound bridge from SFM world-to-camera poses to the independent
//! physical Scene Camera-v2. No legacy pivot offsets, guessed extrapolation,
//! global timeline mutation or assertion about physical solve accuracy.
use super::*;
use crate::{camera_projection::Camera, deps::Sha256};

const PAGE_MAX: usize = 256;
const WORLD_MAX: f64 = 1e9;
const SOURCE_CENTER_EPS_PX: f64 = 1e-6;

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    world_units_per_solver_unit: f64,
    near: f64,
    #[serde(default)]
    offset: usize,
    #[serde(default = "default_count")]
    count: usize,
    #[serde(default)]
    expect_packet_id: Option<String>,
}
fn default_count() -> usize { 64 }

pub(super) fn schema() -> Value {
    json!({"type":"object","additionalProperties":false,
        "required":["world_units_per_solver_unit","near"],"properties":{
            "world_units_per_solver_unit":{"type":"number","exclusiveMinimum":0,"description":"explicit scene scale; X_scene = X_solver times this value"},
            "near":{"type":"number","exclusiveMinimum":0,"description":"near depth in the same scene units"},
            "offset":{"type":"integer","minimum":0,"default":0,"description":"first solve sample index, not a frame index"},
            "count":{"type":"integer","minimum":1,"maximum":PAGE_MAX,"default":64},
            "expect_packet_id":{"type":"string","description":"required when offset > 0; pins source, project revision, geometry, scale and near across pages"}
        }})
}

fn exact_frame(seconds: f64, fps: f64, name: &str) -> Result<usize,String> {
    let f = seconds * fps;
    if !f.is_finite() || f < 0. || f >= (1u64 << 52) as f64
        || f >= usize::MAX as f64 || (f - f.round()).abs() > 1e-6
    {
        return Err(format!("{name} must lie on the project frame grid"));
    }
    Ok(f.round() as usize)
}

pub(crate) fn scene_camera(p: &sfm::Pose, focal_ratio: f64, scale: f64, near: f64)
    -> Result<Camera,String>
{
    if p.r.iter().flatten().chain(&p.t).any(|v| !v.is_finite()) {
        return Err("nonfinite measured camera pose".into());
    }
    // Reject non-rigid/improper transforms, even if an external store injected
    // them. The native camera consumes an actual rotation, not a general matrix.
    let r = &p.r;
    let dot = |i:usize,j:usize| (0..3).map(|k|r[i][k]*r[j][k]).sum::<f64>();
    if (0..3).any(|i|(0..3).any(|j|(dot(i,j)-if i==j {1.}else{0.}).abs()>1e-7)) {
        return Err("nonrigid measured rotation".into());
    }
    let det = r[0][0]*(r[1][1]*r[2][2]-r[1][2]*r[2][1])
        -r[0][1]*(r[1][0]*r[2][2]-r[1][2]*r[2][0])
        +r[0][2]*(r[1][0]*r[2][1]-r[1][1]*r[2][0]);
    if (det-1.).abs()>1e-7 { return Err("improper measured rotation".into()); }
    let rc = std::array::from_fn(|i| std::array::from_fn(|j| r[j][i]));
    let [pan,tilt,roll] = super::super::camera_samples::decompose(rc,None);
    let cam=Camera { eye:p.center().map(|v|v*scale), pan,tilt,roll,
        sensor_height:1., focal_length:focal_ratio, near };
    cam.validate()?;
    if cam.eye.iter().any(|v|v.abs()>WORLD_MAX) {
        return Err("scene camera eye exceeds native bounded world coordinates".into());
    }
    // Independently compare the public camera's view transform against the
    // measured matrix. This catches decomposition errors including gimbal
    // lock, without relying on a rendered picture or a legacy FOV pivot.
    let reference=Camera {eye:[0.;3],..cam};
    for j in 0..3 {
        let mut axis=[0.;3];axis[j]=1.;
        let v=reference.view(axis)?;
        if (0..3).any(|i|(v[i]-r[i][j]).abs()>1e-7) {
            return Err("measured pose cannot be represented by native camera rotation".into());
        }
    }
    Ok(cam)
}

// Hash the actual measured geometry, not just the solve's session-local ID:
// ground-plane editing can replace the pose/point basis with the same ID.
// No allocation proportional to the point cloud.
fn geometry_digest(r: &Rec) -> String {
    let mut h=Sha256::new();
    h.update(b"kimo-scene-camera-v1\0");
    for v in [r.f0,r.w,r.h,r.sol.poses.len(),r.sol.points.len(),r.sol.frame_rms.len()]{
        h.update(&(v as u64).to_le_bytes());
    }
    for v in [r.fps,r.clip_start,r.sol.intr.f,r.sol.intr.cx,r.sol.intr.cy,
        r.sol.intr.k1,r.sol.intr.k2,r.sol.intr.p1,r.sol.intr.p2,r.sol.rms] {
        h.update(&v.to_bits().to_le_bytes());
    }
    h.update(r.sol.mode.as_bytes());
    for pose in &r.sol.poses {
        match pose {
            None=>h.update(&[0]),
            Some(p)=>{h.update(&[1]);for v in p.r.iter().flatten().chain(&p.t){
                h.update(&v.to_bits().to_le_bytes());
            }}
        }
    }
    for p in &r.sol.points {for v in p {h.update(&v.to_bits().to_le_bytes());}}
    for v in &r.sol.frame_rms {h.update(&v.to_bits().to_le_bytes());}
    h.finish_hex()
}

struct Packet {
    clip_id:String, binding:SourceBinding, k:sfm::Intr,
    w:usize,h:usize, f0:usize, clip_start:f64, sample_fps:f64, count:usize,
    mode:&'static str, registered:usize, point_count:usize, rms:f64, digest:String,
    rows:Vec<(usize,Camera,f64)>,
}
fn packet(r:&Rec, q:&Request)->Result<Packet,String> {
    let k=r.sol.intr;
    let count=r.sol.poses.len();
    if r.w==0||r.h==0||!r.fps.is_finite()||r.fps<=0.||!k.f.is_finite()||k.f<1.
        ||[k.cx,k.cy,k.k1,k.k2,k.p1,k.p2].iter().any(|v|!v.is_finite())
        ||[k.k1,k.k2].iter().any(|v|v.abs()>1.)
        ||[k.p1,k.p2].iter().any(|v|v.abs()>0.2) {
        return Err("invalid measured lens or sample clock".into());
    }
    if (k.cx-r.w as f64/2.).abs()>SOURCE_CENTER_EPS_PX
        ||(k.cy-r.h as f64/2.).abs()>SOURCE_CENTER_EPS_PX {
        return Err("off-axis principal point unsupported by centered Camera-v2; no automatic crop or shift".into());
    }
    if (r.w.max(r.h) as f64)/k.f>1e9 {
        return Err("camera gate exceeds native ray bounds".into());
    }
    if count>100_000||r.sol.points.len()>1_000_000
        ||(count.saturating_add(r.sol.points.len()) as u64)>crate::resource_limits::current().max_samples
        ||r.sol.frame_rms.len()!=count {
        return Err("scene camera packet exceeds measured sample/point limit or has an inconsistent residual table".into());
    }
    // Rotation-only solve points are sight directions, not reconstructed 3D
    // locations. Never advertise them as geometry for placing a mesh.
    if !matches!(r.sol.mode,"full"|"rotation_only"){
        return Err("unsupported measured camera solve mode".into());
    }
    if r.sol.points.iter().any(|v|v.iter().any(|x|!x.is_finite()
        ||(r.sol.mode=="full"&&(*x*q.world_units_per_solver_unit).abs()>WORLD_MAX))){
        return Err("solved point basis contains nonfinite or out-of-bounds scene coordinates; choose a smaller scene scale or a valid solve".into());
    }
    let registered=r.sol.poses.iter().filter(|p|p.is_some()).count();
    if registered<3||registered!=r.sol.registered||!r.sol.rms.is_finite()||r.sol.rms<0. {
        return Err("insufficient finite registered-camera evidence".into());
    }
    if q.offset>=count{return Err("scene packet offset outside measured samples".into());}
    let end=q.offset.saturating_add(q.count).min(count);
    let mut rows=Vec::with_capacity(end-q.offset);
    for i in q.offset..end {
        let p=r.sol.poses[i].as_ref().ok_or_else(||format!("sample {i} is unregistered; no interpolation or carried pose"))?;
        let e=r.sol.frame_rms[i];
        if !e.is_finite()||e<0. {return Err(format!("sample {i} lacks a finite reprojection measurement"));}
        rows.push((i,scene_camera(p,k.f/r.h as f64,q.world_units_per_solver_unit,q.near)?,e));
    }
    Ok(Packet {
        clip_id:r.clip_id.clone(),binding:r.binding.clone().map_err(|e|format!("unbound scene camera: {e}; re-run solve_camera on the raw plate"))?,
        k,w:r.w,h:r.h,f0:r.f0,clip_start:r.clip_start,sample_fps:r.fps,count,
        mode:r.sol.mode,registered,point_count:r.sol.points.len(),rms:r.sol.rms,digest:geometry_digest(r),rows
    })
}

pub(super) fn run(ss:&Session,a:&Value)->Result<Value,String>{
    let args=a.as_object().ok_or("arguments must be an object")?;
    if args.keys().any(|k|!["solve_id","scene_packet"].contains(&k.as_str())){
        return Err("scene_packet cannot be combined with legacy scale_px/frames/every or unknown arguments".into());
    }
    let id=str_arg(a,"solve_id")?;
    if id.trim().is_empty(){return Err("scene_packet needs an explicit solve_id".into());}
    let q:Request=serde_json::from_value(a["scene_packet"].clone())
        .map_err(|e|format!("invalid scene_packet: {e}"))?;
    if !q.world_units_per_solver_unit.is_finite()||q.world_units_per_solver_unit<=0.
        ||q.world_units_per_solver_unit>WORLD_MAX||!q.near.is_finite()||q.near<=0.||q.near>WORLD_MAX
        ||!(1..=PAGE_MAX).contains(&q.count) {
        return Err("scene_packet needs positive bounded world scale/near and count 1..256".into());
    }
    if q.offset>0&&q.expect_packet_id.is_none(){
        return Err("scene_packet offset > 0 requires expect_packet_id from first page".into());
    }
    crate::resource_limits::reserve(q.count*2048)?;
    // Capture measured geometry under the store lock, never hash the media
    // while holding it. No mutation of the solve or project.
    let rec={
        let m=STORE.lock().unwrap_or_else(|e|e.into_inner());
        packet(m.get(id).ok_or("no such camera solve")?,&q)?
    };
    crate::guard::check();
    let p=&ss.project;
    if rec.w!=p.width as usize||rec.h!=p.height as usize||!p.fps.is_finite()||p.fps<=0.{
        return Err("source calibration canvas or project clock changed".into());
    }
    let c=p.find_clip(&rec.clip_id).ok_or("source clip no longer exists")?;
    let mut raw=c.clone();
    let proof=SourceBinding::summary(&Ok(rec.binding.clone()));
    let sha=proof["file_sha256"].as_str().ok_or("missing source digest")?;
    let distorted=[rec.k.k1,rec.k.k2,rec.k.p1,rec.k.p2].iter().any(|v|*v!=0.);
    let lens_mode=match raw.effects.as_slice() {
        [] if !distorted => json!({"mode":"raw_zero_distortion"}),
        [] => return Err("measured lens distortion is not zero; attach_camera_lens to rectify the same plate first".into()),
        [e] => {
            super::super::camera_tracker::matches_attached_lens(e,rec.k,rec.w,rec.h,sha)?;
            let report=json!({"mode":"attached_undistort","effect_id":e.id});
            raw.effects.clear();
            report
        }
        _ => return Err("scene_packet needs a raw plate or its single exact attached rectification, not arbitrary effects".into()),
    };
    lens_plate_geometry(p,&raw)?;
    if raw.motion_blur!=0.||raw.blend!="normal"
        ||!super::super::track_diag::authored_static_property(&raw,"opacity",1.)
        ||raw.props.get("layer_dimension").is_some_and(|v|v.base>0.||!v.base.is_finite()||!v.keys.is_empty()||!v.expr.is_empty()) {
        return Err("plate must remain an isolated opaque normal-blend 2D source without shutter blur".into());
    }
    rec.binding.verify(p,&raw).map_err(|e|format!("scene_camera_source_drift: {e}"))?;
    let start=exact_frame(raw.start,p.fps,"plate start")?;
    let duration=exact_frame(raw.duration,p.fps,"plate duration")?;
    let stride=p.fps/rec.sample_fps;
    if !stride.is_finite()||!(1.-1e-9..=30.+1e-9).contains(&stride)||(stride-stride.round()).abs()>1e-9 {
        return Err("scene camera sample stride is not an exact supported project-frame step".into());
    }
    let stride=stride.round() as usize;
    let expected_start=start.checked_add(rec.f0).ok_or("frame index overflow")?;
    if exact_frame(rec.clip_start,p.fps,"stored solve start")?!=expected_start {
        return Err("scene camera source clock disagrees with stored measured start".into());
    }
    let clip_frame=|i:usize|->Result<usize,String>{
        rec.f0.checked_add(i.checked_mul(stride).ok_or("sample frame overflow")?).ok_or("sample frame overflow".into())
    };
    if clip_frame(rec.count-1)? >= duration {
        return Err("measured sample range exceeds source clip's half-open span".into());
    }
    let revision=crate::ext::batch::revision(ss);
    let key=json!({"solve_id":id,"geometry_sha256":rec.digest,"source":proof,
        "revision":revision,"scale":q.world_units_per_solver_unit,"near":q.near,
        "plate":lens_mode});
    let packet_id=crate::deps::sha256_hex(&serde_json::to_vec(&key).map_err(|e|e.to_string())?);
    if q.expect_packet_id.as_ref().is_some_and(|v|v!=&packet_id) {
        return Err("scene_camera_packet_drift: geometry, source, project revision or packet settings changed; restart at offset 0".into());
    }
    let mut rows=Vec::with_capacity(rec.rows.len());
    for (i,camera,rms) in rec.rows {
        let source_clip_frame=clip_frame(i)?;
        let timeline_frame=start.checked_add(source_clip_frame).ok_or("timeline frame overflow")?;
        if timeline_frame as u64 >= (1u64<<52){return Err("timeline frame exceeds exact numeric range".into());}
        rows.push(json!({"sample_index":i,"source_clip_frame":source_clip_frame,
            "timeline_frame":timeline_frame,"timeline_seconds":timeline_frame as f64/p.fps,
            "camera":camera,"reprojection_rms_px":rms}));
    }
    let next=q.offset+rows.len();
    Ok(json!({"packet_id":packet_id,"project_revision":revision,"solve_id":id,
        "clip_id":rec.clip_id,"source_binding":proof,"geometry_sha256":rec.digest,
        "width":rec.w,"height":rec.h,"project_fps":p.fps,"sample_step_frames":stride,
        "sample_count":rec.count,"registered_samples":rec.registered,"mode":rec.mode,
        "point_count":rec.point_count,"points_kind":if rec.mode=="rotation_only" {"directions_only"}else{"solver_world_points"},
        "reprojection_rms_px":rec.rms,"lens":lens_mode,"offset":q.offset,
        "next_offset":if next<rec.count {Some(next)}else{None},
        "world_units_per_solver_unit":q.world_units_per_solver_unit,
        "world_mapping":if rec.mode=="rotation_only" {
            "Rotation-only: exported points are sight directions, not reconstructed positions. No point-cloud placement or translation/depth claim."
        }else{"X_scene = X_solver * world_units_per_solver_unit; use points from export_camera_solve, not points_kimo"},
        "samples":rows,
        "limitations":"Static measured samples only; no interpolated/unregistered frames or metric-scale claim, no off-axis, no rolling-shutter correction. The isolated decoded plate and exact attached lens (if needed) are bound now; no continuing file lock or verification of a later exported EXR/composited frame. Caller must retain the same undistorted origin-zero square-pixel gate."}))
}

#[cfg(test)]
mod scene_packet_tests {
    use super::*;
    use crate::commands::dispatch;
    use std::{io::Write, path::PathBuf, sync::atomic::{AtomicUsize,Ordering}};
    const W:usize=96;
    const H:usize=64;
    const FPS:f64=30000./1001.;
    static NEXT:AtomicUsize=AtomicUsize::new(0);

    struct Plate { dir:PathBuf, path:PathBuf, id:String, bytes:Vec<u8> }
    impl Drop for Plate {
        fn drop(&mut self){
            STORE.lock().unwrap_or_else(|e|e.into_inner()).remove(&self.id);
            let _=std::fs::remove_dir_all(&self.dir);
        }
    }
    fn call(s:&mut Session,n:&str,a:Value)->Value{
        dispatch(s,n,&a).unwrap_or_else(|e|panic!("{n}: {e}"))
    }
    // Independent closed-form world->camera Rz(-roll) Rx(-tilt) Ry(-pan)
    // with t=-R*eye. Includes exact gimbal-lock poses and negative roll.
    fn pose(eye:[f64;3],pan:f64,tilt:f64,roll:f64)->sfm::Pose{
        let (sp,cp)=pan.to_radians().sin_cos();
        let (st,ct)=tilt.to_radians().sin_cos();
        let (sr,cr)=roll.to_radians().sin_cos();
        let r=[
            [cr*cp+sr*st*sp,sr*ct,-cr*sp+sr*st*cp],
            [-sr*cp+cr*st*sp,cr*ct,sr*sp+cr*st*cp],
            [ct*sp,-st,ct*cp],
        ];
        let t=std::array::from_fn(|i|-(0..3).map(|j|r[i][j]*eye[j]).sum::<f64>());
        sfm::Pose{r,t}
    }
    fn fixture(distorted:bool)->(Plate,Session,String){
        let n=NEXT.fetch_add(1,Ordering::Relaxed);
        let dir=std::env::temp_dir().join(format!("kimo-scene-camera-{}-{n}",std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path=dir.join("plate.bmp");
        let mut bytes=vec![0u8;54+3*W*H];let size=bytes.len() as u32;
        bytes[..2].copy_from_slice(b"BM");bytes[2..6].copy_from_slice(&size.to_le_bytes());
        bytes[10..14].copy_from_slice(&54u32.to_le_bytes());bytes[14..18].copy_from_slice(&40u32.to_le_bytes());
        bytes[18..22].copy_from_slice(&(W as i32).to_le_bytes());bytes[22..26].copy_from_slice(&(H as i32).to_le_bytes());
        bytes[26..28].copy_from_slice(&1u16.to_le_bytes());bytes[28..30].copy_from_slice(&24u16.to_le_bytes());
        bytes[34..38].copy_from_slice(&((3*W*H) as u32).to_le_bytes());
        for (i,b) in bytes[54..].iter_mut().enumerate(){*b=(i*17+i/19)as u8;}
        std::fs::write(&path,&bytes).unwrap();
        let mut s=Session::new();
        call(&mut s,"project_set",json!({"width":W,"height":H,"fps":FPS}));
        let tr=call(&mut s,"add_track",json!({}))["track_id"].clone();
        let asset=call(&mut s,"import_media",json!({"path":path}))["asset_id"].clone();
        let cid=call(&mut s,"add_clip",json!({"track_id":tr,"source_type":"media",
            "asset_id":asset,"start":17./FPS,"duration":40./FPS,"fit":"stretch"}))["clip_id"].as_str().unwrap().to_string();
        assert!((s.project.fps-FPS).abs()<1e-10);
        let bound=SourceBinding::capture(&s.project,s.project.find_clip(&cid).unwrap()).unwrap();
        let k=sfm::Intr{f:88.,cx:W as f64/2.,cy:H as f64/2.,k1:if distorted{-0.12}else{0.},
            k2:0.,p1:if distorted{0.003}else{0.},p2:0.};
        // Known pose/lens truth injected for a geometry/registration test,
        // not an accuracy claim for a camera solver on this still source.
        let poses=vec![pose([1.,2.,-3.],35.,22.,-17.),
            pose([2.,1.,-1.],28.,90.,-41.), pose([-1.,3.,2.],-80.,-90.,61.),
            pose([0.5,1.,4.],179.,19.,30.), pose([0.5,1.,3.],-179.,-12.,23.)];
        let sol=sfm::Solution{mode:"full",k1k2:[k.k1,k.k2],
            poses:poses.into_iter().map(Some).collect(),intr:k,
            points:vec![[0.,0.,8.],[3.,-2.,4.]],point_track:vec![0,1],
            rms:0.3,frame_rms:vec![0.1,0.2,0.3,0.4,0.5],registered:5,notes:vec![]};
        let id=format!("scene-fixture-{}-{n}",std::process::id());
        STORE.lock().unwrap().insert(id.clone(),Rec{binding:Ok(bound),clip_id:cid.clone(),f0:3,
            fps:FPS/2.,clip_start:20./FPS,w:W,h:H,sol,ntracks:32,seconds:0.,
            tangential:distorted,applied:None,placed:vec![]});
        (Plate{dir,path,id,bytes},s,cid)
    }
    fn request(p:&Plate)->Value{
        json!({"solve_id":p.id,"scene_packet":{"world_units_per_solver_unit":2.75,"near":0.025,"count":2}})
    }

    #[test]
    fn scene_packet_projection_matches_measured_matrix_at_regular_and_gimbal_poses(){
        let(p,mut s,_)=fixture(false);
        let before=serde_json::to_vec(&s.project).unwrap();let u=s.undo.len();
        let mut req=request(&p);
        req["scene_packet"]["count"]=json!(256);
        let v=call(&mut s,"camera_solve_info",req);
        assert!(v.get("quality").is_none(),"objective measurements only in strict packet");
        assert_eq!(v["sample_step_frames"],2);
        assert_eq!(v["sample_count"],5);
        assert!(v["next_offset"].is_null());assert_eq!(v["lens"]["mode"],"raw_zero_distortion");
        let sol=super::super::solution(&p.id).unwrap();
        for(i,row)in v["samples"].as_array().unwrap().iter().enumerate(){
            assert_eq!(row["sample_index"],i);
            assert_eq!(row["source_clip_frame"],3+2*i);
            assert_eq!(row["timeline_frame"],20+2*i);
            assert_eq!(row["timeline_seconds"].as_f64().unwrap(),(20+2*i) as f64/FPS);
            let measured=sol.poses[i].unwrap();
            let camera:Camera=serde_json::from_value(row["camera"].clone()).unwrap();
            // Use three nontrivial camera-space points, back-project to solver
            // space with independent R^T and verify the actual public math
            // tool/native Camera convention. No legacy z-focal offset.
            let eye=measured.center();let mut world=vec![];
            for local in [[0.2,-0.4,1.5],[-0.75,0.3,3.],[0.65,0.25,8.]]{
                let point: [f64;3] = std::array::from_fn(|j|eye[j]+(0..3).map(|k|measured.r[k][j]*local[k]).sum::<f64>());
                world.push(point.map(|v|v*2.75));
                let out=camera.project(*world.last().unwrap(),W as u32,H as u32).unwrap().unwrap();
                let wanted=[W as f64/2.+sol.intr.f*local[0]/local[2],
                    H as f64/2.+sol.intr.f*local[1]/local[2],local[2]*2.75];
                assert!((0..3).all(|j|(out[j]-wanted[j]).abs()<1e-9),"pose {i}: {out:?} != {wanted:?}");
            }
            let out=call(&mut s,"camera_project_points",json!({"camera":row["camera"],"points":world,"width":W,"height":H}));
            for(got,point) in out["projected"].as_array().unwrap().iter().zip(world){
                assert_eq!(*got,json!(camera.project(point,W as u32,H as u32).unwrap().unwrap()));
            }
        }
        assert_eq!(serde_json::to_vec(&s.project).unwrap(),before);assert_eq!(s.undo.len(),u);
    }

    #[test]
    fn scene_packet_requires_unanimated_authored_opaque_plate_even_with_identity_samples(){
        use crate::keyframe::{Ease,Op,Prop};
        let(p,mut s,cid)=fixture(false);let req=request(&p);
        let mut keyed_identity=Prop::new(1.);
        keyed_identity.set_key(0.,1.,Ease::Linear);
        keyed_identity.set_key(1.,1.,Ease::Linear);
        let mut expression_identity=Prop::new(1.);
        expression_identity.expr.push(Op::Clamp{min:0.,max:1.});
        // Neither effective transform sampling nor checking only the base
        // would reject these authored animations. Both are deliberately
        // identical to opacity 1 at every sampled time.
        for t in [0.,0.5,1.]{
            assert_eq!(keyed_identity.at(t),1.);
            assert_eq!(expression_identity.at(t),1.);
        }
        for (authored,allowed) in [(None,true),(Some(Prop::new(1.)),true),
            (Some(Prop::new(0.5)),false),(Some(keyed_identity),false),(Some(expression_identity),false)] {
            let clip=s.project.find_clip_mut(&cid).unwrap();
            match authored {
                Some(value)=>{clip.props.insert("opacity".into(),value);}
                None=>{clip.props.remove("opacity");}
            }
            // The fixture supplies known measured poses and a fresh exact
            // source binding for this authored state, so a rejection cannot
            // merely be explained by stale source identity.
            let binding=SourceBinding::capture(&s.project,s.project.find_clip(&cid).unwrap()).unwrap();
            STORE.lock().unwrap().get_mut(&p.id).unwrap().binding=Ok(binding);
            let before=serde_json::to_vec(&s.project).unwrap();let undo=s.undo.len();
            let result=dispatch(&mut s,"camera_solve_info",&req);
            if allowed {
                let packet=result.unwrap();
                assert_eq!(packet["sample_count"],5);
                assert_eq!(packet["lens"]["mode"],"raw_zero_distortion");
            }else{
                let err=result.unwrap_err();
                assert!(err.contains("isolated opaque normal-blend 2D source"),"{err}");
            }
            assert_eq!(serde_json::to_vec(&s.project).unwrap(),before);
            assert_eq!(s.undo.len(),undo);
        }
    }

    #[test]
    fn scene_packet_paging_pins_clock_source_project_and_ground_geometry(){
        let(p,mut s,_)=fixture(false);let mut req=request(&p);
        let first=call(&mut s,"camera_solve_info",req.clone());assert_eq!(first["next_offset"],2);
        req["scene_packet"]["offset"]=json!(2);
        assert!(dispatch(&mut s,"camera_solve_info",&req).unwrap_err().contains("expect_packet_id"));
        req["scene_packet"]["expect_packet_id"]=first["packet_id"].clone();
        let next=call(&mut s,"camera_solve_info",req.clone());
        assert_eq!(next["packet_id"],first["packet_id"]);assert_eq!(next["samples"][0]["timeline_frame"],24);
        // In-session ground reorientation can change the scene basis without
        // changing the solve ID or project version.
        {let mut m=STORE.lock().unwrap();m.get_mut(&p.id).unwrap().sol.points[0][0]+=0.01;}
        assert!(dispatch(&mut s,"camera_solve_info",&req).unwrap_err().contains("packet_drift"));
        {let mut m=STORE.lock().unwrap();m.get_mut(&p.id).unwrap().sol.points[0][0]-=0.01;}
        let old_camera=s.project.camera.clone();
        s.project.camera.insert("cam_pan".into(),crate::keyframe::Prop::new(3.));
        assert!(dispatch(&mut s,"camera_solve_info",&req).unwrap_err().contains("packet_drift"));
        s.project.camera=old_camera;
        let stamp=std::fs::metadata(&p.path).unwrap().modified().unwrap();
        let mut f=std::fs::OpenOptions::new().write(true).open(&p.path).unwrap();let mut changed=p.bytes.clone();changed[80]^=1;
        f.write_all(&changed).unwrap();f.set_times(std::fs::FileTimes::new().set_modified(stamp)).unwrap();drop(f);
        assert!(dispatch(&mut s,"camera_solve_info",&req).unwrap_err().contains("source_drift"));
        assert!((std::fs::metadata(&p.path).unwrap().len() as usize)==p.bytes.len());
    }

    #[test]
    fn rotation_only_reports_directions_not_placement_points(){
        let(p,mut s,_)=fixture(false);
        {
            let mut m=STORE.lock().unwrap();
            let r=m.get_mut(&p.id).unwrap();
            r.sol.mode="rotation_only";
            for pose in r.sol.poses.iter_mut().flatten(){pose.t=[0.;3];}
        }
        let v=call(&mut s,"camera_solve_info",request(&p));
        assert_eq!(v["points_kind"],"directions_only");
        assert!(v["world_mapping"].as_str().unwrap().contains("not reconstructed positions"));
        for row in v["samples"].as_array().unwrap(){assert_eq!(row["camera"]["eye"],json!([0.,0.,0.]));}
        {
            let mut m=STORE.lock().unwrap();
            let r=m.get_mut(&p.id).unwrap();
            r.sol.mode="full";
            r.sol.points[0][0]=WORLD_MAX;
        }
        assert!(dispatch(&mut s,"camera_solve_info",&request(&p)).unwrap_err().contains("out-of-bounds"));
    }

    #[test]
    fn scene_packet_requires_exact_bound_rectification_and_rejects_missing_offaxis_or_malformed_samples(){
        let(p,mut s,cid)=fixture(true);let req=request(&p);
        let before=serde_json::to_vec(&s.project).unwrap();
        assert!(dispatch(&mut s,"camera_solve_info",&req).unwrap_err().contains("attach_camera_lens"));
        assert_eq!(serde_json::to_vec(&s.project).unwrap(),before);
        let rehearsal=call(&mut s,"attach_camera_lens",json!({"clip_id":cid,"solve_id":p.id}));
        let applied=call(&mut s,"attach_camera_lens",json!({"clip_id":cid,"solve_id":p.id,"dry_run":false,"expect_revision":rehearsal["revision"]}));
        let corrected=call(&mut s,"camera_solve_info",req.clone());
        assert_eq!(corrected["lens"]["mode"],"attached_undistort");assert_eq!(corrected["lens"]["effect_id"],applied["effect_id"]);
        let e=&mut s.project.find_clip_mut(&cid).unwrap().effects[0];
        e.params.get_mut("k1").unwrap().base+=0.001;
        assert!(dispatch(&mut s,"camera_solve_info",&req).unwrap_err().contains("unchanged attached calibration"));
        s.project.find_clip_mut(&cid).unwrap().effects[0].params.get_mut("k1").unwrap().base=-0.12;
        {let mut m=STORE.lock().unwrap();m.get_mut(&p.id).unwrap().sol.intr.cx+=1.;}
        assert!(dispatch(&mut s,"camera_solve_info",&req).unwrap_err().contains("off-axis"));
        {let mut m=STORE.lock().unwrap();let r=m.get_mut(&p.id).unwrap();r.sol.intr.cx-=1.;r.sol.poses[1]=None;r.sol.registered=4;}
        assert!(dispatch(&mut s,"camera_solve_info",&req).unwrap_err().contains("unregistered"));
        let mut invalid=req.clone();invalid["scene_packet"]["near"]=json!(-1.);
        assert!(dispatch(&mut s,"camera_solve_info",&invalid).is_err());
        let mut incompatible=req;incompatible["every"]=json!(2);
        assert!(dispatch(&mut s,"camera_solve_info",&incompatible).unwrap_err().contains("legacy"));
    }
}
