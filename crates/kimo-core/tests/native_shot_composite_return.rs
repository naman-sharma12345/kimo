//! End-to-end actual VFR 4:4:4 original -> verified ordinal turnover -> native
//! scene-linear joint CG return -> existing record-clock ingest. Independent
//! raw decode/matrix/transfer oracle, handle and repeat mapping, exact refusal.
use kimo_core::commands::{dispatch, Session};
use serde_json::{json, Value};
use std::{fs,path::{Path,PathBuf},process::Command};
#[path="support/owned_media_temp.rs"] mod owned_media_temp;
struct Temp(PathBuf);
impl Temp{fn new()->Self{Self(owned_media_temp::reserve("native-composite-return"))}fn p(&self,n:&str)->PathBuf{self.0.join(n)}}
impl Drop for Temp{fn drop(&mut self){let _=fs::remove_dir_all(&self.0);}}
fn sha(p:&Path)->String{kimo_core::deps::sha256_hex(&fs::read(p).unwrap())}
fn call(s:&mut Session,n:&str,a:Value)->Value{dispatch(s,n,&a).unwrap_or_else(|e|panic!("{n}: {e}"))}
fn movie(path:&Path,pix:&str){
    let out=Command::new("ffmpeg").args(["-v","error","-nostdin","-f","lavfi","-i","color=gray:s=32x32:r=10:d=0.8","-vf",&format!("format={pix},geq=lum='16+N*26':cb=90:cr=166,select='not(eq(n,3))'"),"-filter_threads","1","-fps_mode","vfr","-c:v","libx264","-qp","0","-pix_fmt",pix,"-color_range","tv","-colorspace","bt709","-color_primaries","bt709","-color_trc","bt709","-x264opts","colormatrix=bt709:colorprim=bt709:transfer=bt709","-threads:v","1"]).arg(path).output().unwrap();
    assert!(out.status.success(),"{}",String::from_utf8_lossy(&out.stderr));
}
fn decode(path:&Path,pix:&str)->Vec<u8>{let out=Command::new("ffmpeg").args(["-v","error","-nostdin","-noautorotate","-threads","1","-i"]).arg(path).args(["-map","0:v:0","-an","-sn","-dn","-fps_mode","passthrough","-c:v","rawvideo","-threads:v","1","-pix_fmt",&format!("+{pix}"),"-f","rawvideo","-"]).output().unwrap();assert!(out.status.success(),"{}",String::from_utf8_lossy(&out.stderr));out.stdout}
fn turnover(s:&mut Session,t:&Temp,pix:&str)->(PathBuf,Value,String,PathBuf){
    let film=t.p(&format!("source-{pix}.mov"));movie(&film,pix);
    call(s,"new_project",json!({"width":32,"height":32,"fps":10}));
    let a=call(s,"import_media",json!({"path":film}))["asset_id"].clone();
    call(s,"pin_original_media",json!({"asset_ids":[a]}));
    let tr=call(s,"add_track",json!({}))["track_id"].clone();
    let c=call(s,"add_clip",json!({"track_id":tr,"source_type":"media","asset_id":a,"start":1.2,"duration":0.4,"in_point":0.2}))["clip_id"].clone();
    let d=t.p(&format!("original-{pix}"));
    let out=call(s,"export_native_shot_plate",json!({"clip_id":c,"output_dir":d,"handle_frames_before":1,"handle_frames_after":1,"raw_source_only":true,"max_output_mib":16}));
    let p:Value=serde_json::from_slice(&fs::read(d.join("plate-map.json")).unwrap()).unwrap();let pd=out["manifest_sha256"].as_str().unwrap().to_owned();
    assert_eq!(p["decoded_picture"]["pix_fmt"],pix);(d,p,pd,film)
}
fn camera()->Value{json!({"eye":[0,0,0],"pan":0,"tilt":0,"roll":0,"sensor_height":1,"focal_length":1,"near":0.1})}
fn world(x: f64)->Value{json!([[1,0,0,x],[0,1,0,0],[0,0,1,3],[0,0,0,1]])}
fn plan(p:&Value,pd:&str)->Value{
    let frames:Vec<_>=p["plate_frames"].as_array().unwrap().iter().enumerate().map(|(i,r)|json!({"plate_frame":r["plate_frame"],"source_ordinal":r["source_ordinal"],"decoded_sha256":r["decoded_sha256"],"camera":camera(),"node_worlds":[world(if i%2==0{100.}else{0.})]})).collect();
    json!({"schema":"kimo.native-shot-composite-plan.1","plate_manifest_sha256":pd,"plate_movie_sha256":p["output_sha256"],"facility_shot_id":"test-spherical-prop","facility_version":"v1","camera_registration":"authored_undistorted_centered_pinhole","conform":"bt709_limited_444_inverse_oetf","reference_white_nits":100,
        "scene":{"sources":[{"kind":"primitive","primitive":{"kind":"sphere","radius":0.8,"longitude_slices":16,"latitude_slices":10}}],"nodes":[{"source":0,"material":0,"world":world(100.)}],"materials":[{"albedo":[0.2,0.7,0.3],"metallic":0,"roughness":0.5,"base":null,"metal_rough":null,"occlusion":null,"normal":null,"ao_strength":1,"normal_scale":1,"double_sided":false}],"lights":[],"camera":camera()},
        "options":{"receiver":{"center":[0,0,10],"normal":[0,0,-1],"u_axis":[1,0,0],"half_size":[100,100]},"ambient_irradiance":[std::f64::consts::PI,std::f64::consts::PI,std::f64::consts::PI],"pixel_grid":1},"frames":frames})
}
fn write_plan(path:&Path,v:&Value)->String{let p=path.join("scene-plan.json");fs::write(&p,serde_json::to_vec_pretty(v).unwrap()).unwrap();sha(&p)}
fn op_request(pd:&Path,p_hash:&str,qd:&Path,q_hash:&str,d:&Path)->Value{json!({"plate_directory":pd,"plate_manifest_sha256":p_hash,"plan_directory":qd,"plan_manifest_sha256":q_hash,"output_dir":d,"max_output_mib":16})}
fn fail(s:&mut Session,a:&Value,want:&str){let old=serde_json::to_vec(&s.project).unwrap();let undo=s.undo.len();let e=dispatch(s,"render_native_shot_composite_return",a).unwrap_err();assert!(e.contains(want),"{e}");assert!(!Path::new(a["output_dir"].as_str().unwrap()).exists());assert_eq!(serde_json::to_vec(&s.project).unwrap(),old);assert_eq!(s.undo.len(),undo);}
fn oracle(bytes:&[u8],bits:usize,i:usize)->[f32;4]{
    let n=32*32;let fac=if bits==8{1.}else{4.};
    let code=|plane:usize|if bits==8{f64::from(bytes[plane*n+i])}else{let j=2*(plane*n+i);f64::from(u16::from_le_bytes([bytes[j],bytes[j+1]]))};
    let y=(code(0)-16.*fac)/(219.*fac);let u=(code(1)-128.*fac)/(224.*fac);let v=(code(2)-128.*fac)/(224.*fac);
    // Independent explicit BT709 coefficients. Standard inverse transfer
    // extended with a sign to preserve source matrix excursions.
    let r=y+1.5748*v;let b=y+1.8556*u;let g=y-(0.0722*1.8556/0.7152)*u-(0.2126*1.5748/0.7152)*v;
    let e=|x:f64| (if x.abs()<0.081{x/4.5}else{x.signum()*((x.abs()+0.099)/1.099).powf(1./0.45)}) as f32;
    [e(r),e(g),e(b),1.]
}
#[test]
fn true_vfr_444_native_composite_return_roundtrips_all_handles_and_exact_ordinal_color(){
    let t=Temp::new();let mut s=Session::new();let(plate,p,pd,film)=turnover(&mut s,&t,"yuv444p");
    let pd_before=sha(&plate.join("plate-map.json"));let m_before=sha(&plate.join("plate.mov"));let f_before=sha(&film);
    let qd=t.p("plan");fs::create_dir(&qd).unwrap();let q=plan(&p,&pd);let qh=write_plan(&qd,&q);
    let before=serde_json::to_vec(&s.project).unwrap();let undo=s.undo.len();
    fail(&mut s,&op_request(&plate,&pd,&qd,&"0".repeat(64),&t.p("bad-plan-hash")),"manifest content identity mismatch");
    let mut bad=q.clone();bad["frames"].as_array_mut().unwrap().pop();let bh=write_plan(&qd,&bad);fail(&mut s,&op_request(&plate,&pd,&qd,&bh,&t.p("missing-handle")),"every original native frame including handles");
    let mut bad=q.clone();bad["frames"][1]["decoded_sha256"]=json!("0".repeat(64));let bh=write_plan(&qd,&bad);fail(&mut s,&op_request(&plate,&pd,&qd,&bh,&t.p("wrong-ordinal")),"source ordinal or decoded hash");
    let mut bad=q.clone();bad["camera_registration"]=json!("auto_solved");let bh=write_plan(&qd,&bad);fail(&mut s,&op_request(&plate,&pd,&qd,&bh,&t.p("fake-camera")),"explicit undistorted pinhole");
    assert_eq!(write_plan(&qd,&q),qh);
    let dest=t.p("native-facility");let req=op_request(&plate,&pd,&qd,&qh,&dest);let result=call(&mut s,"render_native_shot_composite_return",req.clone());
    let m:Value=serde_json::from_slice(&fs::read(dest.join("return-manifest.json")).unwrap()).unwrap();
    assert_eq!(result["return_manifest_sha256"],sha(&dest.join("return-manifest.json")));
    let rows=p["plate_frames"].as_array().unwrap();assert_eq!(m["frames"].as_array().unwrap().len(),rows.len());
    assert!(!dest.join("verified-source.mov").exists());assert_eq!(sha(&dest.join("scene-plan.json")),qh);
    let bytes=decode(&plate.join("plate.mov"),"yuv444p");const FB:usize=32*32*3;assert_eq!(bytes.len(),rows.len()*FB);
    let record=t.p("record");let rr=call(&mut s,"ingest_native_shot_return",json!({"plate_directory":plate,"plate_manifest_sha256":pd,"return_directory":dest,"return_manifest_sha256":result["return_manifest_sha256"],"output_dir":record,"max_output_mib":16}));
    assert_eq!(rr["native_returned_frames"],rows.len());assert_eq!(rr["record_frames"],4);
    let map:Value=serde_json::from_slice(&fs::read(record.join("return-map.json")).unwrap()).unwrap();
    assert_eq!(map["record_frame_map"],p["record_frame_map"]);
    for (i,row) in rows.iter().enumerate(){
        let raw=&bytes[i*FB..(i+1)*FB];assert_eq!(kimo_core::deps::sha256_hex(raw),row["decoded_sha256"]);
        let num=row["plate_frame"].as_i64().unwrap();let exr=dest.join(format!("frame-{num:06}.exr"));
        assert_eq!(sha(&exr),m["frames"][i]["sha256"]);
        let header=exr::meta::MetaData::read_from_file(&exr,true).unwrap();
        let attrs=&header.headers[0].own_attributes.other;
        for (name,want) in [("kimoPlateFrame",num as i32),("kimoPlateRateNum",10),("kimoPlateRateDen",1)] {
            assert!(attrs.iter().any(|(k,v)|k.eq(name)&&matches!(v,exr::meta::attribute::AttributeValue::I32(x) if *x==want)),"missing or conflicting {name} stamp");
        }
        assert_eq!(fs::read(&exr).unwrap(),fs::read(record.join("facility").join(format!("frame-{num:06}.exr"))).unwrap());
        let f=kimo_core::pixels::read(record.join(format!("media/frame-{num:06}.kimopx")).to_str().unwrap()).unwrap();
        for j in 0..4{assert!((f.d[j]-oracle(raw,8,0)[j]).abs()<2e-6,"frame {num} untouched corner channel{j}");}
        let center=4*(16*32+16);let expected=if i%2==0{oracle(raw,8,16*32+16)}else{[0.2,0.7,0.3,1.]};
        for j in 0..4{assert!((f.d[center+j]-expected[j]).abs()<2e-6,"frame {num} center channel{j} got {} want {}",f.d[center+j],expected[j]);}
    }
    assert!(dispatch(&mut s,"render_native_shot_composite_return",&req).unwrap_err().contains("already exists"));
    assert_eq!(serde_json::to_vec(&s.project).unwrap(),before);assert_eq!(s.undo.len(),undo);
    assert_eq!(sha(&film),f_before);assert_eq!(sha(&plate.join("plate.mov")),m_before);assert_eq!(sha(&plate.join("plate-map.json")),pd_before);
}
#[test]
fn native_return_refuses_subsampled_color_instead_of_guessing_chroma(){
    let t=Temp::new();let mut s=Session::new();let(plate,p,pd,_)=turnover(&mut s,&t,"yuv420p");
    let qd=t.p("plan");fs::create_dir(&qd).unwrap();let qh=write_plan(&qd,&plan(&p,&pd));
    fail(&mut s,&op_request(&plate,&pd,&qd,&qh,&t.p("must-refuse")),"no implicit chroma resampling");
}

#[test]
fn reviewed_non_mov_playlist_cannot_enter_native_plate_demux_for_either_return_tool(){
    let t=Temp::new();let mut s=Session::new();let(_plate,mut p,_pd,_)=turnover(&mut s,&t,"yuv444p");
    // A caller may review these bytes and recompute every manifest digest. A
    // matching SHA is not permission for FFmpeg to inspect external file names.
    // No referenced file is created or read in the fixture.
    let forged=t.p("reviewed-disguised-playlist");fs::create_dir(&forged).unwrap();
    let fake=forged.join("plate.mov");fs::write(&fake,b"ffconcat version 1.0\nfile 'not-the-reviewed-plate.mov'\n").unwrap();
    p["output_sha256"]=json!(sha(&fake));p["output_bytes"]=json!(fs::metadata(&fake).unwrap().len());
    let mp=forged.join("plate-map.json");fs::write(&mp,serde_json::to_vec_pretty(&p).unwrap()).unwrap();let pd=sha(&mp);
    let qd=t.p("forged-plan");fs::create_dir(&qd).unwrap();let qh=write_plan(&qd,&plan(&p,&pd));
    fail(&mut s,&op_request(&forged,&pd,&qd,&qh,&t.p("no-native-output")),"native verified MOV probe refused");
    // Existing facility ingest must use the same forced MOV admission before
    // inspecting returned EXRs (which deliberately do not exist in this test).
    let fdir=t.p("forged-facility");fs::create_dir(&fdir).unwrap();
    let frames:Vec<_>=p["plate_frames"].as_array().unwrap().iter().map(|r|json!({"plate_frame":r["plate_frame"],"source_ordinal":r["source_ordinal"],"sha256":"0".repeat(64),"bytes":1})).collect();
    let fm=json!({"schema":"kimo.native-shot-return.1","plate_manifest_sha256":pd,"plate_movie_sha256":p["output_sha256"],"source_clip_id":p["clip_id"],"source_asset_id":p["asset_id"],"source_original_sha256":p["original_sha256"],"facility_shot_id":"disguised","facility_version":"v1","width":32,"height":32,"color":{"transfer":"scene_linear","gamut":0,"reference_white":100,"alpha":"associated"},"frames":frames});
    let rp=fdir.join("return-manifest.json");fs::write(&rp,serde_json::to_vec_pretty(&fm).unwrap()).unwrap();let dest=t.p("no-ingest-output");
    let before=serde_json::to_vec(&s.project).unwrap();let undo=s.undo.len();
    let err=dispatch(&mut s,"ingest_native_shot_return",&json!({"plate_directory":forged,"plate_manifest_sha256":pd,"return_directory":fdir,"return_manifest_sha256":sha(&rp),"output_dir":dest,"max_output_mib":16})).unwrap_err();
    assert!(err.contains("native verified MOV probe refused"),"{err}");assert!(!dest.exists());
    assert_eq!(serde_json::to_vec(&s.project).unwrap(),before);assert_eq!(s.undo.len(),undo);
}
