//! End-to-end public dispatch: actual FFmpeg lossless moving texture, KLT,
//! robust fit, reviewed bake, rendered red insert, and exact undo.
use kimo_core::{commands::{dispatch,Session},planar,render};
use serde_json::{json,Value};
use std::{io::Write,path::PathBuf,process::{Command,Stdio}};
struct Folder(PathBuf);
impl Drop for Folder{fn drop(&mut self){let _=std::fs::remove_dir_all(&self.0);}}
fn call(s:&mut Session,n:&str,a:Value)->Value{dispatch(s,n,&a).unwrap_or_else(|e|panic!("{n}: {e}"))}
const W:usize=192;const H:usize=128;
fn plate(folder:&Folder)->PathBuf{
    let out=folder.0.join("translation.mkv");
    let mut child=Command::new("ffmpeg").args(["-v","error","-y","-f","rawvideo","-pix_fmt","gray","-s","192x128","-r","24","-i","pipe:0","-an","-c:v","ffv1","-threads","1"]).arg(&out)
        .stdin(Stdio::piped()).spawn().expect("FFmpeg required for actual media tracker test");
    // Unique deterministic non-periodic texture, mildly smoothed for KLT.
    let mut seed=1234567u64;let noise:Vec<u8>=(0..W*H).map(|_|{seed^=seed<<13;seed^=seed>>7;seed^=seed<<17;(seed&255)as u8}).collect();
    let mut texture=vec![0u8;W*H];
    for y in 1..H-1{for x in 1..W-1{let mut s=0u16;for dy in y-1..=y+1{for dx in x-1..=x+1{s+=noise[dy*W+dx]as u16;}}
        texture[y*W+x]=((s/9)as i32*3-256).clamp(0,255)as u8;}}
    let mut pipe=child.stdin.take().unwrap();
    for k in 0..12{let mut frame=vec![20u8;W*H];for y in k..H{for x in 2*k..W{frame[y*W+x]=texture[(y-k)*W+x-2*k];}}pipe.write_all(&frame).unwrap();}
    drop(pipe);assert!(child.wait().unwrap().success());out
}
#[test]
fn actual_tracked_shot_fit_applies_and_renders(){
    let f=Folder(std::env::temp_dir().join(format!("kimo-apply-track-fit-{}",std::process::id())));std::fs::create_dir_all(&f.0).unwrap();
    let path=plate(&f);let mut s=Session::new();
    call(&mut s,"project_set",json!({"width":W,"height":H,"fps":24}));
    let tr=call(&mut s,"add_track",json!({}))["track_id"].clone();
    let asset=call(&mut s,"import_media",json!({"path":path}))["asset_id"].clone();
    let source=call(&mut s,"add_clip",json!({"track_id":tr,"source_type":"media","asset_id":asset,"start":2.0,"in_point":1./24.,"duration":10./24.,"fit":"stretch"}))["clip_id"].clone();
    let roi=json!([0.20,0.22,0.67,0.22,0.67,0.70,0.20,0.70]);
    let t=call(&mut s,"track_features",json!({"clip_id":source,"roi":roi,"start":2,"end":7,"max_features":120,"min_distance":5,"window":6,"levels":2,"fb_threshold_px":0.5}));
    assert_eq!(t["source_binding"]["status"],"bound");
    let f=call(&mut s,"fit_track_homography",json!({"track_id":t["track_id"],"corners":roi,"smooth":0,"ransac_threshold_px":1.,"include_rows":false}));
    let tr=call(&mut s,"add_track",json!({}))["track_id"].clone();
    let target=call(&mut s,"add_clip",json!({"track_id":tr,"source_type":"solid","color":[1.,0.,0.],"start":51./24.,"duration":4./24.}))["clip_id"].clone();
    let before=serde_json::to_vec(&s.project).unwrap();let undo=s.undo.len();
    let mut req=json!({"fit_id":f["fit_id"],"target_clip_id":target,"include_rows":true,"max_heldout_p95_px":2.});
    let plan=call(&mut s,"apply_track_fit",req.clone());assert_eq!(plan["ready"],true,"{plan}");
    assert_eq!(plan["timeline_frame_range"],json!([51,55]));assert_eq!(plan["fit_relative_frame_range"],json!([1,5]));
    assert_eq!(s.undo.len(),undo);assert_eq!(serde_json::to_vec(&s.project).unwrap(),before);
    req["dry_run"]=json!(false);req["expect_revision"]=plan["revision"].clone();
    let applied=call(&mut s,"apply_track_fit",req);assert_eq!(applied["keys_written"],32);assert_eq!(s.undo.len(),undo+1);
    let id=target.as_str().unwrap();
    let c=s.project.find_clip(id).unwrap();
    for i in 0..4{let t=i as f64/24.;let q=planar::pin_quad(c,t).unwrap();
        let step=(i+1)as f64;assert!((q[0][0]-0.20*W as f64-2.*step).abs()<1.5,"{q:?}");
        assert!((q[0][1]-0.22*H as f64-step).abs()<1.5,"{q:?}");
        let row=&plan["rows"][i]["quad_px"];for k in 0..4{assert!((q[k][0]-row[k*2].as_f64().unwrap()).abs()<1e-8);assert!((q[k][1]-row[k*2+1].as_f64().unwrap()).abs()<1e-8);}
    }
    let q=planar::pin_quad(c,2./24.).unwrap();let x=((q[0][0]+q[2][0])/2.)as usize;let y=((q[0][1]+q[2][1])/2.)as usize;
    let at=53./24.;render::prepare_at(&s.project,&mut s.cache,Some(at)).unwrap();
    let frame=render::render_frame(&s.project,at,&s.cache).unwrap();let pix=&frame.d[(y*W+x)*4..(y*W+x)*4+4];
    assert!(pix[0]>0.8&&pix[1]<0.15&&pix[2]<0.15,"rendered insert missing: {pix:?}");
    call(&mut s,"undo",json!({}));assert_eq!(serde_json::to_vec(&s.project).unwrap(),before);
}

// Uncompressed 24-bit BMP: exact same length for any texture. This exercises
// the real decode cache, not merely the source hash comparison.
fn bmp(seed:u64)->Vec<u8>{
    let mut seed=seed;
    let mut b=vec![0u8;54+3*W*H];
    b[0..2].copy_from_slice(b"BM");let n=b.len()as u32;
    b[2..6].copy_from_slice(&n.to_le_bytes());b[10..14].copy_from_slice(&54u32.to_le_bytes());
    b[14..18].copy_from_slice(&40u32.to_le_bytes());b[18..22].copy_from_slice(&(W as i32).to_le_bytes());b[22..26].copy_from_slice(&(H as i32).to_le_bytes());
    b[26..28].copy_from_slice(&1u16.to_le_bytes());b[28..30].copy_from_slice(&24u16.to_le_bytes());
    b[34..38].copy_from_slice(&((3*W*H)as u32).to_le_bytes());
    for p in b[54..].chunks_exact_mut(3){seed^=seed<<13;seed^=seed>>7;seed^=seed<<17;p.fill((seed&255)as u8);}
    b
}
#[test]
fn bound_tracking_does_not_reuse_stale_decoded_pixels(){
    let f=Folder(std::env::temp_dir().join(format!("kimo-track-fit-stalecache-{}",std::process::id())));std::fs::create_dir_all(&f.0).unwrap();
    let path=f.0.join("plate.bmp");let a=bmp(123);let b=bmp(98543);assert_eq!(a.len(),b.len());std::fs::write(&path,&a).unwrap();
    let mut s=Session::new();call(&mut s,"project_set",json!({"width":W,"height":H,"fps":24}));
    let t=call(&mut s,"add_track",json!({}))["track_id"].clone();
    let aid=call(&mut s,"import_media",json!({"path":path}))["asset_id"].clone();
    let clip=call(&mut s,"add_clip",json!({"track_id":t,"source_type":"media","asset_id":aid,"start":0,"duration":3./24.,"fit":"stretch"}))["clip_id"].clone();
    let track=|s:&mut Session|{
        let out=call(s,"track_features",json!({"clip_id":clip,"roi":[0.15,0.15,0.8,0.15,0.8,0.8,0.15,0.8],"start":0,"end":2,"max_features":32,"levels":1,"window":5}));
        let feature=call(s,"track_set_info",json!({"track_id":out["track_id"],"frames":[0],"include_status":true}))["feature_data"].clone();
        (out["source_binding"]["file_sha256"].clone(),feature)
    };
    let original=track(&mut s); // Leaves A decoded in the live cache.
    let old=std::fs::metadata(&path).unwrap().modified().unwrap();
    let mut file=std::fs::OpenOptions::new().write(true).open(&path).unwrap();file.write_all(&b).unwrap();file.set_times(std::fs::FileTimes::new().set_modified(old)).unwrap();drop(file);
    assert_eq!(std::fs::metadata(&path).unwrap().len(),a.len()as u64);
    assert_eq!(std::fs::metadata(&path).unwrap().modified().unwrap(),old);
    let bound=track(&mut s);
    s.cache=render::Cache::new();let clean=track(&mut s);
    assert_eq!(bound.0,json!(kimo_core::deps::sha256_hex(&b)));
    assert_eq!(bound,clean);assert_ne!(bound.1,original.1);
}

#[test]
fn actual_measured_fit_bakes_editable_vector_matte_with_source_clock_protection(){
    let folder=Folder(std::env::temp_dir().join(format!("kimo-projective-measured-roto-{}",std::process::id())));
    std::fs::create_dir_all(&folder.0).unwrap();let path=plate(&folder);
    let mut s=Session::new();
    call(&mut s,"project_set",json!({"width":W,"height":H,"fps":24,"render_quality":"current"}));
    call(&mut s,"set_color_pipeline",json!({"settings":{"enabled":true,"input_transfer":0,"input_gamut":0,"working_gamut":0}}));
    let tr=call(&mut s,"add_track",json!({}))["track_id"].clone();let asset=call(&mut s,"import_media",json!({"path":path}))["asset_id"].clone();
    let source=call(&mut s,"add_clip",json!({"track_id":tr,"source_type":"media","asset_id":asset,"start":1.,"in_point":1./24.,"duration":6./24.,"fit":"stretch"}))["clip_id"].clone();
    let roi=json!([0.20,0.22,0.67,0.22,0.67,0.70,0.20,0.70]);
    let track=call(&mut s,"track_features",json!({"clip_id":source,"roi":roi,"start":0,"end":5,"max_features":120,"min_distance":5,"window":6,"levels":2,"fb_threshold_px":0.5}));
    assert_eq!(track["source_binding"]["status"],"bound");
    let fit=call(&mut s,"fit_track_homography",json!({"track_id":track["track_id"],"corners":roi,"smooth":0,"ransac_threshold_px":1.,"include_rows":false}));
    let points=json!([{"x":0.30,"y":0.35},{"x":0.52,"y":0.35},{"x":0.52,"y":0.53},{"x":0.30,"y":0.53}]);
    let before=serde_json::to_vec(&s.project).unwrap();let history=s.undo.len();
    let contours=json!([{"role":"hole","points":[{"x":0.39,"y":0.42},{"x":0.43,"y":0.42},{"x":0.43,"y":0.46},{"x":0.39,"y":0.46}]}]);
    let mut req=json!({"fit_id":fit["fit_id"],"target_clip_id":source,"output":"matte","points":points,"contours":contours,"max_heldout_p95_px":2.,"include_rows":true});
    let plan=call(&mut s,"apply_track_fit_matte",req.clone());
    assert_eq!(plan["ready"],true,"{plan}");assert_eq!(plan["frames"],6);
    assert_eq!(s.undo.len(),history);assert_eq!(serde_json::to_vec(&s.project).unwrap(),before);
    req["dry_run"]=json!(false);req["expect_revision"]=plan["revision"].clone();req["expect_plan_sha256"]=json!("incorrect");
    assert!(dispatch(&mut s,"apply_track_fit_matte",&req).unwrap_err().contains("plan_drift"));
    assert_eq!(serde_json::to_vec(&s.project).unwrap(),before);
    req["expect_plan_sha256"]=plan["plan_sha256"].clone();
    let result=call(&mut s,"apply_track_fit_matte",req);
    assert_eq!(result["applied"],true);assert_eq!(result["keys_written"],6);assert_eq!(s.undo.len(),history+1);
    let c=s.project.find_clip(source.as_str().unwrap()).unwrap();
    let fx=c.effects.iter().find(|e|Some(e.id.as_str())==result["effect_id"].as_str()).unwrap();
    let actual:Value=serde_json::from_str(&fx.strings["graph"]).unwrap();
    assert_eq!(actual,plan["graph"]);
    assert_eq!(actual["nodes"][0]["params"]["points"],points);
    assert_eq!(actual["nodes"][0]["params"]["contours"],contours);
    assert_eq!(actual["nodes"][0]["params"]["bound_target"]["linear_resample"],s.project.color_pipeline.linear_resample);
    let t=1.+4./24.;
    render::prepare_at(&s.project,&mut s.cache,Some(t)).unwrap();let actual=render::render_frame(&s.project,t,&s.cache).unwrap();
    let(mut mass,mut xsum,mut ysum)=(0.,0.,0.);
    for y in 0..H{for x in 0..W{let a=actual.d[(y*W+x)*4]as f64;mass+=a;xsum+=a*(x as f64+0.5);ysum+=a*(y as f64+0.5);}}
    // Independent physical frame translation 2 px horizontally / 1 px vertically.
    assert!((xsum/mass-(0.41*W as f64+8.)).abs()<1.5);
    assert!((ysum/mass-(0.44*H as f64+4.)).abs()<1.5);
    let before=serde_json::to_vec(&s.project).unwrap();
    assert!(dispatch(&mut s,"trim_clip",&json!({"clip_id":source,"in_point":2./24.})).unwrap_err().contains("source-clock drift"));
    assert_eq!(serde_json::to_vec(&s.project).unwrap(),before);
    // A compressed-media seek from a different in-point can reset conform
    // phase even when graph time arithmetic agrees. Refuse this edit
    // atomically until the original decode grid can really be preserved.
    let err=dispatch(&mut s,"split_clip",&json!({"clip_id":source,"at":1.+3./24.})).unwrap_err();
    assert!(err.contains("head shift may reset conform phase"),"{err}");
    assert_eq!(serde_json::to_vec(&s.project).unwrap(),before);
    render::prepare_at(&s.project,&mut s.cache,Some(t)).unwrap();
    let unchanged=render::render_frame(&s.project,t,&s.cache).unwrap();
    assert_eq!(unchanged.d,actual.d);
}
