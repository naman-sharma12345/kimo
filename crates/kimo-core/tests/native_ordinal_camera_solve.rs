//! Actual native source-ordinal camera measurement. Independently rasterized
//! known pure rotation of a continuous texture, original VFR gap, verified
//! lossless 444 turnover. No measured real-world/metric calibration claim.
use kimo_core::commands::{dispatch,Session};
use serde_json::{json,Value};
use std::{fs,path::Path,process::Command};
#[path="support/fixture_temp.rs"] mod fixture_temp;
use fixture_temp::FixtureDir;
const W:usize=256;const H:usize=192;const F:f64=180.;
const CX:f64=113.25;const CY:f64=102.75;const YAW_PER_INPUT:f64=0.012;
fn call(s:&mut Session,name:&str,a:Value)->Value{dispatch(s,name,&a).unwrap_or_else(|e|panic!("{name}: {e}"))}
fn sha(path:&Path)->String{kimo_core::deps::sha256_hex(&fs::read(path).unwrap())}
fn ff(args:&[&str])->Vec<u8>{
    let o=Command::new("ffmpeg").args(["-v","error","-nostdin","-filter_threads","1"]).args(args).output().unwrap();
    assert!(o.status.success(),"FFmpeg {args:?}: {}",String::from_utf8_lossy(&o.stderr));o.stdout
}
fn texture(x:f64,y:f64)->f64{
    // Fixed continuous world radiance field, independently bilinearly sampled
    // at a point on plane Z=1 reached by the actual rotated camera ray.
    let ix=x.floor() as u64;let iy=y.floor() as u64;
    let h=|a:u64,b:u64|{
        let mut v=a.wrapping_mul(0x9e3779b97f4a7c15)^b.wrapping_mul(0xbf58476d1ce4e5b9)^0xd1b54a32d192ed03;
        v=(v^(v>>30)).wrapping_mul(0xbf58476d1ce4e5b9);v=(v^(v>>27)).wrapping_mul(0x94d049bb133111eb);v^=v>>31;
        (v&65535) as f64/65535.
    };
    let u=x-ix as f64;let v=y-iy as f64;
    (h(ix,iy)*(1.-u)+h(ix+1,iy)*u)*(1.-v)+(h(ix,iy+1)*(1.-u)+h(ix+1,iy+1)*u)*v
}
fn marked_vfr_source(d:&FixtureDir)->(String,Vec<u8>){
    let raw_path=d.file("source.yuv");let path=d.file("source.mov");
    let mut raw=Vec::with_capacity(8*W*H*3);
    for i in 0..8{
        let (s,c)=(YAW_PER_INPUT*i as f64).sin_cos();
        for y in 0..H{for x in 0..W{
            let dx=(x as f64+0.5-CX)/F;let dy=(y as f64+0.5-CY)/F;
            let wz=-s*dx+c;let wx=c*dx+s;
            raw.push((16.+219.*texture(256.+100.*wx/wz,256.+100.*dy/wz)).round() as u8);
        }}
        raw.extend(std::iter::repeat_n(128,W*H*2));
    }
    fs::write(&raw_path,&raw).unwrap();
    ff(&["-f","rawvideo","-pixel_format","yuv444p","-video_size","256x192","-framerate","10",
        "-color_range","tv","-colorspace","bt709","-color_primaries","bt709","-color_trc","bt709","-i",&raw_path,
        "-vf","setsar=1,select='not(eq(n,3))'","-fps_mode","vfr","-enc_time_base:v","1/10","-c:v","libx264","-qp","0","-g","1","-bf","0","-threads:v","1",
        "-pix_fmt","+yuv444p","-color_range","tv","-colorspace","bt709","-color_primaries","bt709","-color_trc","bt709",
        "-x264opts","colormatrix=bt709:colorprim=bt709:transfer=bt709","-video_track_timescale","1000","-movie_timescale","1000",&path]);
    let decoded=ff(&["-noautorotate","-threads","1","-i",&path,"-map","0:v:0","-an","-fps_mode","passthrough","-c:v","rawvideo","-threads:v","1","-pix_fmt","+yuv444p","-f","rawvideo","-"]);
    let b=W*H*3;
    let want:Vec<_>=[0usize,1,2,4,5,6,7].into_iter().flat_map(|i|raw[i*b..(i+1)*b].iter().copied()).collect();
    assert_eq!(decoded,want,"fixture is exact lossless selected original pictures");
    let o=Command::new("ffprobe").args(["-v","error","-select_streams","v:0","-show_entries","stream=time_base:packet=pts","-show_packets","-of","json",&path]).output().unwrap();
    assert!(o.status.success(),"{}",String::from_utf8_lossy(&o.stderr));let meta:Value=serde_json::from_slice(&o.stdout).unwrap();
    assert_eq!(meta["streams"][0]["time_base"],"1/1000");
    let pts:Vec<_>=meta["packets"].as_array().unwrap().iter().map(|p|p["pts"].as_i64().unwrap()).collect();
    assert_eq!(pts,vec![0,100,200,400,500,600,700]);
    (path,decoded)
}
fn reject(s:&mut Session,q:&Value,needle:&str){
    let before=serde_json::to_vec(&s.project).unwrap();let undo=s.undo.len();
    let e=dispatch(s,"solve_camera",q).unwrap_err();assert!(e.contains(needle),"{e}");
    assert_eq!(serde_json::to_vec(&s.project).unwrap(),before);assert_eq!(s.undo.len(),undo);
}
#[test]
fn measured_native_vfr_source_ordinals_preserve_exact_gate_and_authored_rotation(){
    let d=FixtureDir::new("native-ordinal-solve");
    let (path,decoded)=marked_vfr_source(&d);let original=sha(Path::new(&path));
    let mut source=Session::new();
    call(&mut source,"new_project",json!({"width":W,"height":H,"fps":10}));
    let a=call(&mut source,"import_media",json!({"path":path}))["asset_id"].clone();
    call(&mut source,"pin_original_media",json!({"asset_ids":[a]}));
    let tr=call(&mut source,"add_track",json!({}))["track_id"].clone();
    let c=call(&mut source,"add_clip",json!({"track_id":tr,"source_type":"media","asset_id":a,"start":1.2,"duration":0.4,"in_point":0.2}))["clip_id"].clone();
    let plate=d.as_ref().join("plate");
    let turnover=call(&mut source,"export_native_shot_plate",json!({"clip_id":c,"output_dir":plate,"handle_frames_before":1,"handle_frames_after":1,"raw_source_only":true,"max_output_mib":16}));
    let mp=plate.join("plate-map.json");let pd=sha(&mp);assert_eq!(turnover["manifest_sha256"],pd);
    let p:Value=serde_json::from_slice(&fs::read(&mp).unwrap()).unwrap();let rows=p["plate_frames"].as_array().unwrap();
    assert_eq!(rows.len(),5);assert_eq!(rows.iter().map(|r|r["source_ordinal"].as_u64().unwrap()).collect::<Vec<_>>(),vec![1,2,3,4,5]);
    assert_eq!(rows.iter().map(|r|r["source_pts"].as_i64().unwrap()).collect::<Vec<_>>(),vec![100,200,400,500,600]);
    assert_eq!(p["record_frame_map"].as_array().unwrap().iter().map(|r|r["source_ordinal"].as_u64().unwrap()).collect::<Vec<_>>(),vec![2,2,3,4]);
    // Source native ordinal hash is distinct from record-grid hold mapping.
    let b=W*H*3;
    for r in rows{let i=r["source_ordinal"].as_u64().unwrap() as usize;assert_eq!(r["decoded_sha256"],kimo_core::deps::sha256_hex(&decoded[i*b..(i+1)*b]));}
    let gate=json!({"width":W,"height":H,"focal_px":F,"cx_px":CX,"cy_px":CY,"coordinate_convention":"origin_zero_edges_centers_half","k1":0.,"k2":0.,"p1":0.,"p2":0.});
    let q=json!({"native_plate":{"plate_directory":plate,"plate_manifest_sha256":pd,"optical_gate":gate,"mode":"rotation",
        "world_units_per_solver_unit":1.,"near":0.1,"max_features":180,"max_keyframes":5,"reproj_thresh":2.}});
    // Deliberately unrelated fresh session; no imported media or legacy
    // solve state is required by this directly verified turnover request.
    let mut s=Session::new();call(&mut s,"new_project",json!({"width":32,"height":24,"fps":25}));
    let before=serde_json::to_vec(&s.project).unwrap();let undo=s.undo.len();
    let legacy_before=call(&mut s,"list_camera_solves",json!({}));
    let mut invalid=q.clone();invalid["clip_id"]=json!("legacy");reject(&mut s,&invalid,"mutually exclusive");
    reject(&mut s,&json!({"native_plate":null}),"invalid native_plate");
    let mut invalid=q.clone();invalid["native_plate"]["unknown_option"]=json!(true);reject(&mut s,&invalid,"invalid native_plate");
    let mut invalid=q.clone();invalid["native_plate"]["mode"]=json!("auto");reject(&mut s,&invalid,"explicit hypothesis");
    let mut invalid=q.clone();invalid["native_plate"]["plate_manifest_sha256"]=json!("0".repeat(64));reject(&mut s,&invalid,"manifest content identity mismatch");
    let mut invalid=q.clone();invalid["native_plate"]["optical_gate"]["p1"]=json!(0.01);reject(&mut s,&invalid,"positive-zero distortion");
    let result=call(&mut s,"solve_camera",q.clone());
    assert_eq!(result["schema"],"kimo.native-ordinal-camera-measurement.1");assert_eq!(result["registered"],5);assert_eq!(result["mode"],"rotation_only");
    assert_eq!(result["review_required"],true);assert_eq!(result["legacy_solve_stored"],false);assert!(result.get("solve_id").is_none());
    assert_eq!(result["project_changed"],false);
    let candidate=&result["camera_packet_candidate"];assert_eq!(candidate["provenance"],"requires_caller_review");assert_eq!(candidate["gate"],q["native_plate"]["optical_gate"]);
    assert_eq!(candidate["source_original_sha256"],original);assert_eq!(candidate["plate_manifest_sha256"],pd);
    let poses=candidate["rows"].as_array().unwrap();let measured=result["measurements"].as_array().unwrap();assert_eq!(poses.len(),5);assert_eq!(measured.len(),5);
    let first=poses[0]["camera"]["pan"].as_f64().unwrap();let p0=rows[0]["source_pts"].as_i64().unwrap();
    for ((r,pose),m) in rows.iter().zip(poses).zip(measured){
        for key in ["plate_index","plate_frame","source_ordinal","source_pts","source_interval_end_pts"]{assert_eq!(pose[key],r[key]);}
        assert_eq!(pose["source_decoded_sha256"],r["decoded_sha256"]);assert_eq!(m["source_decoded_sha256"],r["decoded_sha256"]);
        let i=r["source_ordinal"].as_u64().unwrap() as usize;assert_eq!(m["raw_luma_plane_sha256"],kimo_core::deps::sha256_hex(&decoded[i*b..i*b+W*H]));
        assert!(m["inlier_observations"].as_u64().unwrap()>=8);
        assert!(m["reprojection_rms_px"].as_f64().unwrap()<1.5);
        let camera=&pose["camera"];
        for v in camera["eye"].as_array().unwrap(){assert_eq!(v.as_f64().unwrap(),0.);}
        assert_eq!(camera["sensor_height"],1.);assert_eq!(camera["focal_length"],F/H as f64);
        let expected=((r["source_pts"].as_i64().unwrap()-p0) as f64/100.*YAW_PER_INPUT).to_degrees();
        let actual=camera["pan"].as_f64().unwrap()-first;
        // The missing source interval is 200ms (an extra ~0.69deg).
        // Recover actual picture rotation, not a guessed uniform pose clock.
        assert!((actual-expected).abs()<0.4,"ordinal {i}: measured yaw {actual} vs independently authored {expected}");
        for key in ["roll","tilt"]{assert!(camera[key].as_f64().unwrap().abs()<0.4,"unexpected {key} {camera}");}
    }
    assert_eq!(call(&mut s,"list_camera_solves",json!({})),legacy_before);
    assert_eq!(serde_json::to_vec(&s.project).unwrap(),before);assert_eq!(s.undo.len(),undo);
    // A measured candidate does not silently become caller approval. The
    // existing Plan8 path refuses it until an explicit reviewed declaration.
    let frames:Vec<_>=poses.iter().map(|r|json!({"plate_frame":r["plate_frame"],"source_ordinal":r["source_ordinal"],
        "decoded_sha256":r["source_decoded_sha256"],"camera":r["camera"]})).collect();
    let mut plan=json!({"schema":"kimo.native-shot-composite-plan.8","plate_manifest_sha256":pd,"plate_movie_sha256":p["output_sha256"],
        "facility_shot_id":"native-measured-candidate","facility_version":"v1","camera_registration":"reviewed_zero_distortion_offaxis_pinhole_v1",
        "conform":"bt709_limited_444_inverse_oetf","reference_white_nits":100,
        "scene":{"sources":[],"nodes":[],"materials":[],"lights":[],"camera":poses[0]["camera"]},
        "options":{"receiver":{"center":[0,0,4],"normal":[0,0,-1],"u_axis":[1,0,0],"half_size":[10,10]},"ambient_irradiance":[1,1,1],"pixel_grid":1},
        "frames":frames,"reviewed_camera_packet":candidate});
    let folder=d.as_ref().join("plan");fs::create_dir(&folder).unwrap();let path_q=folder.join("scene-plan.json");
    let rejected=d.as_ref().join("unreviewed");fs::write(&path_q,serde_json::to_vec(&plan).unwrap()).unwrap();
    let req=|out:&Path|json!({"plate_directory":plate,"plate_manifest_sha256":pd,"plan_directory":folder,"plan_manifest_sha256":sha(&path_q),"output_dir":out,"max_output_mib":16});
    let failed=dispatch(&mut s,"render_native_shot_composite_return",&req(&rejected)).unwrap_err();assert!(failed.contains("caller provenance"),"{failed}");assert!(!rejected.exists());
    // Explicit review of this known synthetic fixture, only within this test.
    plan["reviewed_camera_packet"]["provenance"]=json!("caller_reviewed");
    fs::write(&path_q,serde_json::to_vec(&plan).unwrap()).unwrap();
    let dest=d.as_ref().join("reviewed-packet-return");let made=call(&mut s,"render_native_shot_composite_return",req(&dest));
    assert_eq!(made["native_returned_frames"],5);assert_eq!(made["record_frames"],4);
    assert_eq!(serde_json::to_vec(&s.project).unwrap(),before);assert_eq!(s.undo.len(),undo);
    assert_eq!(sha(Path::new(&path)),original);assert_eq!(sha(&mp),pd);
    let mov=plate.join("plate.mov");let mut bytes=fs::read(&mov).unwrap();*bytes.last_mut().unwrap()^=1;fs::write(&mov,bytes).unwrap();
    reject(&mut s,&q,"content identity mismatch while copying");
}
