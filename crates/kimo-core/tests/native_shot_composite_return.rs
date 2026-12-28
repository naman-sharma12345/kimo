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
    // World transforms alternate on every native ordinal, so exact geometry
    // invalidation cannot be skipped; lights are immutable across the shot.
    assert_eq!(result["preparation"]["geometry_compilations"],rows.len());
    assert_eq!(result["preparation"]["geometry_reuses"],0);
    assert_eq!(result["preparation"]["lighting_builds"],1);
    assert_eq!(result["preparation"]["lighting_reuses"],rows.len()-1);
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
        let h=&header.headers[0];let block=h.max_block_pixel_size();
        let exr_block_raw=block.width()*block.height()*h.channels.bytes_per_pixel;
        let exact=32*32*32+6*exr_block_raw+24*h.chunk_count;
        assert_eq!(result["stage_workspace"]["strict_exr_readback_bytes"],exact);
        assert!(result["stage_workspace"]["readback_eviction_headroom_bytes"].as_u64().unwrap()>exact as u64);
        assert!(result["stage_workspace"]["predecode_additional_bytes"].as_u64().unwrap()>=2*(32*32*3) as u64+(32*32*32+16) as u64);
        let attrs=&h.own_attributes.other;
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


// A regular fractional-rate camera original must not lose its final encoded
// ordinal when the plate MOV uses passthrough timestamps. The real wind farm
// source reproduced this at 24000/1001: 12 stored samples but duration_ts=11011
// rather than 12012, leaving the last sample outside the MOV edit and 11
// normally decoded pictures. Generate a deterministic tiny tagged source here;
// independent ffprobe packet ticks and raw bytes, not a rounded duration,
// make the native turnover/return regression suitable for CI.
fn exact_cfr_source(path: &Path, num: i64, den: i64) {
    // Native planar 444 input, no lavfi/geq graph format negotiation. Each of
    // 12 frames has a different valid luma code and known chroma, so a lost
    // or duplicated ordinal fails an independent byte oracle immediately.
    let mut raw = Vec::with_capacity(12 * 32 * 32 * 3);
    for i in 0..12u8 {
        raw.extend(std::iter::repeat_n(16 + i * 14, 32 * 32));
        raw.extend(std::iter::repeat_n(90, 32 * 32));
        raw.extend(std::iter::repeat_n(166, 32 * 32));
    }
    encode_exact_cfr_source(path,num,den,&raw);
}
fn encode_exact_cfr_source(path:&Path,num:i64,den:i64,raw:&[u8]){
    let rate = format!("{num}/{den}");
    let tb = format!("{den}/{num}");
    let raw_path = path.with_extension("yuv");
    fs::write(&raw_path, raw).unwrap();
    let out = Command::new("ffmpeg")
        .args([
            "-v", "error", "-nostdin", "-f", "rawvideo", "-pixel_format", "yuv444p",
            "-video_size", "32x32", "-framerate", &rate,
            // Declare input as well as output: untagged raw input causes
            // FFmpeg to negotiate a color conversion, which +pix forbids.
            "-color_range", "tv", "-colorspace", "bt709",
            "-color_primaries", "bt709", "-color_trc", "bt709", "-i",
        ])
        .arg(&raw_path)
        .args([
            "-vf", "setsar=1", "-filter_threads", "1", "-frames:v", "12",
            "-fps_mode", "cfr", "-r", &rate, "-enc_time_base:v", &tb,
            "-c:v", "libx264", "-qp", "0", "-g", "1", "-bf", "0", "-threads:v", "1",
            "-pix_fmt", "+yuv444p", "-color_range", "tv", "-colorspace", "bt709",
            "-color_primaries", "bt709", "-color_trc", "bt709",
            "-x264opts", "colormatrix=bt709:colorprim=bt709:transfer=bt709",
            "-video_track_timescale", &num.to_string(),
            "-movie_timescale", &num.to_string(),
        ])
        .arg(path).output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    assert_eq!(decode(path, "yuv444p").as_slice(), raw, "fixture itself must be lossless");
}

fn assert_exact_packet_lattice(path: &Path, num: i64, den: i64, count: usize) {
    let out = Command::new("ffprobe")
        .args(["-v", "error", "-select_streams", "v:0", "-count_frames", "-show_entries",
               "stream=time_base,nb_frames,nb_read_frames,start_pts,duration_ts,avg_frame_rate:packet=pts,dts,duration",
               "-show_packets", "-of", "json"])
        .arg(path).output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let q: Value = serde_json::from_slice(&out.stdout).unwrap();
    let st = &q["streams"][0];
    let integer = |v: &Value| v.as_i64().or_else(|| v.as_str()?.parse().ok()).unwrap();
    assert_eq!(st["time_base"], format!("1/{num}"));
    assert_eq!(st["avg_frame_rate"], format!("{num}/{den}"));
    assert_eq!(integer(&st["start_pts"]), 0);
    assert_eq!(integer(&st["duration_ts"]), den * count as i64);
    assert_eq!(integer(&st["nb_frames"]), count as i64);
    assert_eq!(integer(&st["nb_read_frames"]), count as i64);
    let packets = q["packets"].as_array().unwrap();
    assert_eq!(packets.len(), count);
    for (i, packet) in packets.iter().enumerate() {
        assert_eq!(integer(&packet["pts"]), den * i as i64);
        assert_eq!(integer(&packet["dts"]), den * i as i64);
        assert_eq!(integer(&packet["duration"]), den);
    }
}
#[test]
fn exact_fractional_native_ordinal_terminal_duration_and_geometry_return() {
    const FB: usize = 32 * 32 * 3;
    // The existing true-VFR fixture above continues to enforce dropped/repeated
    // record mappings independently. Also exercise ordinary integer rates so
    // terminal-duration authoring cannot break unchanged 24/25fps turnover.
    for (num, den) in [(24000, 1001), (30000, 1001), (24, 1), (25, 1)] {
        let t = Temp::new();
        let film = t.p("camera.mov");
        exact_cfr_source(&film, num, den);
        assert_exact_packet_lattice(&film, num, den, 12);
        let orig = decode(&film, "yuv444p");
        assert_eq!(orig.len(), 12 * FB);
        let original_sha = sha(&film);
        let mut s = Session::new();
        let fps = num as f64 / den as f64;
        call(&mut s, "new_project", json!({"width":32,"height":32,"fps":fps}));
        let a = call(&mut s, "import_media", json!({"path":film}))["asset_id"].clone();
        call(&mut s, "pin_original_media", json!({"asset_ids":[a]}));
        let tr = call(&mut s, "add_track", json!({}))["track_id"].clone();
        let c = call(&mut s, "add_clip",
            json!({"track_id":tr,"source_type":"media","asset_id":a,
                   "start":0,"duration":10./fps,"in_point":1./fps}))["clip_id"].clone();
        let before = serde_json::to_vec(&s.project).unwrap();
        let undo = s.undo.len();
        let plate = t.p("native-plate");
        let r = call(&mut s, "export_native_shot_plate",
            json!({"clip_id":c,"output_dir":plate,"handle_frames_before":1,
                   "handle_frames_after":1,"raw_source_only":true,"max_output_mib":16}));
        let p: Value = serde_json::from_slice(&fs::read(plate.join("plate-map.json")).unwrap()).unwrap();
        let dp = r["manifest_sha256"].as_str().unwrap();
        assert_eq!(dp, sha(&plate.join("plate-map.json")));
        assert_eq!(p["plate_rate"], json!({"num":num,"den":den}));
        assert_eq!(r["verified_native_pictures"], 12);
        assert_eq!(r["record_frames"], 10);
        assert_exact_packet_lattice(&plate.join("plate.mov"), num, den, 12);
        assert_eq!(decode(&plate.join("plate.mov"), "yuv444p"), orig);
        let rows = p["plate_frames"].as_array().unwrap();
        let map = p["record_frame_map"].as_array().unwrap();
        assert_eq!(rows.len(), 12);
        assert_eq!(map.len(), 10);
        for (i, row) in rows.iter().enumerate() {
            assert_eq!(row["source_ordinal"], i);
            assert_eq!(row["plate_frame"], 1000 + i);
            assert_eq!(row["decoded_sha256"], kimo_core::deps::sha256_hex(&orig[i*FB..(i+1)*FB]));
        }
        for (i, row) in map.iter().enumerate() {
            assert_eq!(row["record_frame"], i);
            assert_eq!(row["source_ordinal"], i + 1);
            assert_eq!(row["plate_frame"], 1001 + i);
        }
        // Continue all 12 fractional native pictures through the joint
        // compositing producer and strict return ingestion (including both
        // handles). The ordinary 24/25 and 29.97 cases are covered by their
        // actual raw and packet oracle above, not just static rate arithmetic.
        if num == 24000 {
            let qd = t.p("plan");
            fs::create_dir(&qd).unwrap();
            let qh = write_plan(&qd, &plan(&p, dp));
            let dest = t.p("native-facility");
            let out = call(&mut s, "render_native_shot_composite_return", op_request(&plate, dp, &qd, &qh, &dest));
            assert_eq!(out["native_returned_frames"], 12);
            assert_eq!(out["record_frames"], 10);
            let record = t.p("record");
            let rr = call(&mut s, "ingest_native_shot_return",
                json!({"plate_directory":plate,"plate_manifest_sha256":dp,"return_directory":dest,
                       "return_manifest_sha256":out["return_manifest_sha256"],"output_dir":record,
                       "max_output_mib":16}));
            assert_eq!(rr["native_returned_frames"], 12);
            assert_eq!(rr["record_frames"], 10);
            let rm: Value = serde_json::from_slice(&fs::read(record.join("return-map.json")).unwrap()).unwrap();
            assert_eq!(rm["record_frame_map"], p["record_frame_map"]);
            assert_eq!(rm["project_rate"], json!({"num":num,"den":den}));
            let manifest: Value = serde_json::from_slice(&fs::read(dest.join("return-manifest.json")).unwrap()).unwrap();
            assert_eq!(manifest["frames"].as_array().unwrap().len(), 12);
            for (i, row) in manifest["frames"].as_array().unwrap().iter().enumerate() {
                let n = 1000 + i;
                assert_eq!(row["plate_frame"], n);
                assert_eq!(row["source_ordinal"], i);
                let exr = dest.join(format!("frame-{n:06}.exr"));
                assert_eq!(sha(&exr), row["sha256"]);
                let header = exr::meta::MetaData::read_from_file(&exr,true).unwrap();
                let attrs = &header.headers[0].own_attributes.other;
                for (name, want) in [("kimoPlateFrame", n as i32), ("kimoPlateRateNum", num as i32), ("kimoPlateRateDen", den as i32)] {
                    assert!(attrs.iter().any(|(k,v)| k.eq(name) && matches!(v,exr::meta::attribute::AttributeValue::I32(x) if *x == want)), "missing {name}");
                }
                let path = record.join(format!("media/frame-{n:06}.kimopx"));
                let f = kimo_core::pixels::read(path.to_str().unwrap()).unwrap();
                let raw = &orig[i*FB..(i+1)*FB];
                // Untouched corner from every preserved ordinal, plus actual
                // alternating visible CG center; no source-clock interpolation.
                for j in 0..4 {
                    assert!((f.d[j]-oracle(raw,8,0)[j]).abs()<2e-6);
                }
                let center=4*(16*32+16);
                let expected = if i%2==0 { oracle(raw,8,16*32+16) } else { [0.2,0.7,0.3,1.] };
                for j in 0..4 {
                    assert!((f.d[center+j]-expected[j]).abs()<2e-6);
                }
            }
        }
        assert_eq!(sha(&film), original_sha);
        assert_eq!(serde_json::to_vec(&s.project).unwrap(), before);
        assert_eq!(s.undo.len(), undo);
    }
}

// Version 2 reviewed texture files: actual opaque TIFF samples and typed
// material roles through the same native ordinal composite/EXR return/ingest.
// Plan1 stays scalar; this does not treat arbitrary texture paths as reviewed.
fn rgb_tiff(path:&Path, pixels:&[u8]) {
    tiff::encoder::TiffEncoder::new(fs::File::create(path).unwrap()).unwrap()
        .write_image::<tiff::encoder::colortype::RGB8>(2,2,pixels).unwrap();
}
fn texture_asset(path:&Path,domain:Value)->Value {
    json!({"file":path.file_name().unwrap().to_str().unwrap(),
        "bytes":fs::metadata(path).unwrap().len(),"sha256":sha(path),"domain":domain,
        "transform":{"offset":[0.,0.],"scale":[1.,1.],"rotation_deg":0.}})
}
fn textured_plan_v2(p:&Value,pd:&str,assets:Vec<Value>)->Value {
    let mut q=plan(p,pd);
    q["schema"]=json!("kimo.native-shot-composite-plan.2");
    q["texture_bundle"]=json!(assets);
    let vertex=|position:[f64;3],uv:[f64;2]|json!({"position":position,"normal":[0,0,-1],"uv":uv,"tangent":[1,0,0,-1]});
    q["scene"]["sources"]=json!([{"kind":"stream","stream":{"vertices":[
        vertex([-1.,-1.,0.],[0.,0.]),vertex([1.,-1.,0.],[1.,0.]),
        vertex([1.,1.,0.],[1.,1.]),vertex([-1.,1.,0.],[0.,1.])],
        "indices":[[0,2,1],[0,3,2]]}}]);
    q["scene"]["nodes"]=json!([{"source":0,"material":0,"world":world(0.)}]);
    let slot=|image|json!({"image":image,"wrap_s":"clamp","wrap_t":"clamp","linear":false});
    q["scene"]["materials"]=json!([{"albedo":[1,1,1],"metallic":1,"roughness":1,
        "base":slot(0),"metal_rough":slot(1),"occlusion":slot(1),"normal":slot(2),
        "ao_strength":1,"normal_scale":1,"double_sided":false}]);
    // The existing fixture ambient is exactly pi; no direct lights. Each
    // textured visible quadrant is decoded base color times raw AO, with
    // explicit zero metal stored in B, no hidden display transform.
    q["options"]["pixel_grid"]=json!(1);
    for row in q["frames"].as_array_mut().unwrap() { row.as_object_mut().unwrap().remove("node_worlds"); }
    q
}
#[test]
fn native_plan2_reviewed_tiff_bundle_preserves_roles_uv_and_exact_native_return() {
    let t=Temp::new();let mut s=Session::new();let(plate,p,pd,_)=turnover(&mut s,&t,"yuv444p");
    let qd=t.p("textured-plan");fs::create_dir(&qd).unwrap();
    let base=qd.join("base.tif");let arm=qd.join("arm.tif");let normal=qd.join("normal.tif");
    let palette:[[u8;3];4]=[[128,64,192],[200,50,20],[30,220,90],[220,200,60]];
    rgb_tiff(&base,&palette.iter().flatten().copied().collect::<Vec<_>>());
    rgb_tiff(&arm,&[128,64,0].repeat(4));
    rgb_tiff(&normal,&[128,128,255].repeat(4));
    let assets=vec![texture_asset(&base,json!({"kind":"color","gamut_id":0,"transfer":"srgb"})),
        texture_asset(&arm,json!({"kind":"data"})),texture_asset(&normal,json!({"kind":"data"}))];
    let q=textured_plan_v2(&p,&pd,assets);let qh=write_plan(&qd,&q);
    let before=serde_json::to_vec(&s.project).unwrap();let undo=s.undo.len();
    // Legacy v1 must not silently load even a correctly reviewed texture.
    let mut bad=q.clone();bad["schema"]=json!("kimo.native-shot-composite-plan.1");
    let bh=write_plan(&qd,&bad);fail(&mut s,&op_request(&plate,&pd,&qd,&bh,&t.p("legacy-refuses")),"scalar opaque materials");
    let mut bad=q.clone();bad["texture_bundle"]=Value::Null;
    let bh=write_plan(&qd,&bad);fail(&mut s,&op_request(&plate,&pd,&qd,&bh,&t.p("null-bundle")),"invalid native composite plan");
    let mut bad=q.clone();bad["texture_bundle"][0]["domain"]=json!({"kind":"data"});
    let bh=write_plan(&qd,&bad);fail(&mut s,&op_request(&plate,&pd,&qd,&bh,&t.p("wrong-domain")),"color texture only for base");
    let mut bad=q.clone();bad["texture_bundle"][2]["transform"]=json!({"scale":[2,1]});
    let bh=write_plan(&qd,&bad);fail(&mut s,&op_request(&plate,&pd,&qd,&bh,&t.p("wrong-normal-transform")),"normal UV signed scales");
    let mut bad=q.clone();bad["texture_bundle"][0]["file"]=json!("../base.tif");
    let bh=write_plan(&qd,&bad);fail(&mut s,&op_request(&plate,&pd,&qd,&bh,&t.p("traversal")),"portable direct TIFF basenames");
    let mut bad=q.clone();bad["texture_bundle"][0]["file"]=json!("C:\\base.tif");
    let bh=write_plan(&qd,&bad);fail(&mut s,&op_request(&plate,&pd,&qd,&bh,&t.p("drive-path")),"portable direct TIFF basenames");
    let mut bad=q.clone();bad["texture_bundle"][1]["file"]=json!("BASE.TIF");
    let bh=write_plan(&qd,&bad);fail(&mut s,&op_request(&plate,&pd,&qd,&bh,&t.p("case-duplicate")),"case-insensitive");
    let mut bad=q.clone();bad["scene"]["materials"][0]["normal"]["image"]=json!(99);
    let bh=write_plan(&qd,&bad);fail(&mut s,&op_request(&plate,&pd,&qd,&bh,&t.p("missing-index")),"reviewed texture image index missing");
    let mut bad=q.clone();let mut unused=q["texture_bundle"][0].clone();unused["file"]=json!("unused.tif");
    bad["texture_bundle"].as_array_mut().unwrap().push(unused);
    let bh=write_plan(&qd,&bad);fail(&mut s,&op_request(&plate,&pd,&qd,&bh,&t.p("unused-asset")),"every texture asset");
    let mut bad=q.clone();bad["texture_bundle"][0]["bytes"]=json!(64u64<<20);
    let bh=write_plan(&qd,&bad);fail(&mut s,&op_request(&plate,&pd,&qd,&bh,&t.p("output-cap")),"max_output_mib storage bound");
    let mut bad=q.clone();
    bad["texture_bundle"]=json!((0..5).map(|i|json!({"file":format!("big{i}.tif"),"bytes":64u64<<20,"sha256":"a".repeat(64),"domain":{"kind":"data"}})).collect::<Vec<_>>());
    let bh=write_plan(&qd,&bad);fail(&mut s,&op_request(&plate,&pd,&qd,&bh,&t.p("bundle-cap")),"encoded bytes exceed 256 MiB");
    // Real same-size/same-mtime texture mutation. Do not rely on timestamp
    // identity or the hash of the plan alone; copy verifier must reject it.
    assert_eq!(write_plan(&qd,&q),qh);
    let original=fs::read(&base).unwrap();let modified=fs::metadata(&base).unwrap().modified().unwrap();
    let mut tampered=original.clone();let last=tampered.len()-1;tampered[last]^=1;
    fs::write(&base,&tampered).unwrap();
    fs::OpenOptions::new().write(true).open(&base).unwrap().set_times(fs::FileTimes::new().set_modified(modified)).unwrap();
    fail(&mut s,&op_request(&plate,&pd,&qd,&qh,&t.p("stale-same-stat")),"content identity mismatch");
    fs::write(&base,&original).unwrap();
    #[cfg(unix)] {
        let alias=qd.join("symlink.tif");std::os::unix::fs::symlink(&base,&alias).unwrap();
        let mut bad=q.clone();bad["texture_bundle"][0]["file"]=json!("symlink.tif");
        let bh=write_plan(&qd,&bad);fail(&mut s,&op_request(&plate,&pd,&qd,&bh,&t.p("symlink-asset")),"nonsymlink file");
    }
    let nonopaque=qd.join("nonopaque.tif");
    {
        let mut enc=tiff::encoder::TiffEncoder::new(fs::File::create(&nonopaque).unwrap()).unwrap();
        let mut im=enc.new_image::<tiff::encoder::colortype::RGBA8>(2,2).unwrap();
        im.encoder().write_tag(tiff::tags::Tag::ExtraSamples,&[2u16][..]).unwrap();
        im.write_data(&[128,64,192,128].repeat(4)).unwrap();
    }
    let mut bad=q.clone();bad["texture_bundle"][0]=texture_asset(&nonopaque,json!({"kind":"color","gamut_id":0,"transfer":"srgb"}));
    let bh=write_plan(&qd,&bad);fail(&mut s,&op_request(&plate,&pd,&qd,&bh,&t.p("nonopaque-asset")),"opaque alpha=1");
    assert_eq!(write_plan(&qd,&q),qh);
    // Real native v2 render, then unmodified version-one facility ingress.
    let dest=t.p("textured-native");let out=call(&mut s,"render_native_shot_composite_return",op_request(&plate,&pd,&qd,&qh,&dest));
    assert_eq!(out["prepared_texture_count"],3);
    assert_eq!(out["prepared_texture_mip_bytes"],3*(2*2+1)*12);
    assert_eq!(out["reviewed_texture_bundle"],q["texture_bundle"]);
    let n=p["plate_frames"].as_array().unwrap().len();
    assert_eq!(out["preparation"]["geometry_compilations"],1);
    assert_eq!(out["preparation"]["geometry_reuses"],n-1);
    assert_eq!(sha(&dest.join("scene-plan.json")),qh);
    for a in q["texture_bundle"].as_array().unwrap(){
        let file=a["file"].as_str().unwrap();
        assert_eq!(sha(&dest.join(file)),a["sha256"]);
        assert_eq!(fs::read(dest.join(file)).unwrap(),fs::read(qd.join(file)).unwrap());
    }
    let receipt:Value=serde_json::from_slice(&fs::read(dest.join("native-composite-receipt.json")).unwrap()).unwrap();
    assert_eq!(receipt["schema"],"kimo.native-shot-composite-receipt.2");
    assert_eq!(receipt["scene_plan_sha256"],qh);
    assert_eq!(receipt["reviewed_texture_bundle"],q["texture_bundle"]);
    let facility:Value=serde_json::from_slice(&fs::read(dest.join("return-manifest.json")).unwrap()).unwrap();
    assert_eq!(facility["schema"],"kimo.native-shot-return.1");
    let record=t.p("record-textured");
    let rr=call(&mut s,"ingest_native_shot_return",json!({"plate_directory":plate,"plate_manifest_sha256":pd,"return_directory":dest,"return_manifest_sha256":out["return_manifest_sha256"],"output_dir":record,"max_output_mib":16}));
    assert_eq!(rr["native_returned_frames"],n);
    let map:Value=serde_json::from_slice(&fs::read(record.join("return-map.json")).unwrap()).unwrap();
    assert_eq!(map["record_frame_map"],p["record_frame_map"]);
    let bytes=decode(&plate.join("plate.mov"),"yuv444p");
    let e=|v:u8|{let x=f64::from(v)/255.;if x<=0.04045{x/12.92}else{((x+0.055)/1.055).powf(2.4)}};
    for (i,row) in p["plate_frames"].as_array().unwrap().iter().enumerate(){
        let label=row["plate_frame"].as_i64().unwrap();
        let f=kimo_core::pixels::read(record.join(format!("media/frame-{label:06}.kimopx")).to_str().unwrap()).unwrap();
        let raw=&bytes[i*32*32*3..(i+1)*32*32*3];
        for j in 0..4{assert!((f.d[j]-oracle(raw,8,0)[j]).abs()<2e-6,"uncovered native source ordinal must remain exact within f32 color tolerance");}
        for (k,(x,y)) in [(10,10),(21,10),(10,21),(21,21)].into_iter().enumerate(){
            let at=4*(y*32+x);
            for j in 0..3{
                let expected=(e(palette[k][j])*(128./255.)) as f32;
                assert!((f.d[at+j]-expected).abs()<2e-6,"ordinal {i} UV quadrant {k} channel {j}: {} != {expected}",f.d[at+j]);
            }
            assert_eq!(f.d[at+3],1.);
        }
    }
    // The emitted reviewed plan and exact texture TIFF bundle are portable;
    // rerender using the published directory itself as the reviewed plan
    // directory, without re-opening the original authoring directory.
    let portable=t.p("portable-rerender");
    let again=call(&mut s,"render_native_shot_composite_return",op_request(&plate,&pd,&dest,&qh,&portable));
    let rec2=t.p("portable-record");
    call(&mut s,"ingest_native_shot_return",json!({"plate_directory":plate,"plate_manifest_sha256":pd,"return_directory":portable,"return_manifest_sha256":again["return_manifest_sha256"],"output_dir":rec2,"max_output_mib":16}));
    for row in p["plate_frames"].as_array().unwrap() {
        let n=row["plate_frame"].as_i64().unwrap();let file=format!("media/frame-{n:06}.kimopx");
        assert_eq!(fs::read(record.join(&file)).unwrap(),fs::read(rec2.join(&file)).unwrap(),"portable reviewed texture render changed bits");
    }
    assert_eq!(serde_json::to_vec(&s.project).unwrap(),before);assert_eq!(s.undo.len(),undo);
}

// Plan.3 must return one picture per already verified CFR native ordinal.
// The original recorded plate is held; independently authored camera/CG
// samples make foreground and shadow visibility correlate across exposure.
fn held_camera(x:f64)->Value{json!({"eye":[x,0,0],"pan":0,"tilt":0,"roll":0,"sensor_height":1,"focal_length":1,"near":0.1})}
fn held_world(x:f64)->Value{json!([[1,0,0,x],[0,1,0,0],[0,0,1,2],[0,0,0,1]])}
fn held_sharp(p:&Value,pd:&str,j:usize)->Value{
    let mut q=plan(p,pd);
    let eyes=[0.,0.5,-0.5];let centers=[0.,2.5,-3.];
    let camera=held_camera(eyes[j]);let world=held_world(centers[j]);
    q["scene"]["camera"]=camera.clone();q["scene"]["nodes"][0]["world"]=world.clone();
    q["scene"]["sources"][0]=json!({"kind":"primitive","primitive":{"kind":"cube","size":[0.5,0.5,0.2],"subdivisions":1}});
    let light=3.*2f64.sqrt();
    q["scene"]["lights"]=json!([{"kind":"directional","travel_direction":[-1,0,1],"radiance":[light,light,light]}]);
    q["options"]=json!({"receiver":{"center":[0,0,4],"normal":[0,0,-1],"u_axis":[1,0,0],"half_size":[10,10]},"ambient_irradiance":[1,1,1],"pixel_grid":1});
    for row in q["frames"].as_array_mut().unwrap(){row["camera"]=camera.clone();row["node_worlds"]=json!([world.clone()]);}
    q
}
fn held_plan(p:&Value,pd:&str)->Value{
    let mut q=held_sharp(p,pd,0);q["schema"]=json!("kimo.native-shot-composite-plan.3");q["plate_temporal_policy"]=json!("held_observed_picture");
    q["exposure"]=json!({"cells":4,"open_cells":0,"length_cells":3,"curve":"triangle"});
    for row in q["frames"].as_array_mut().unwrap(){row["samples"]=json!([
        {"cell":0,"camera":held_camera(0.),"node_worlds":[held_world(0.)]},
        {"cell":1,"camera":held_camera(0.5),"node_worlds":[held_world(2.5)]},
        {"cell":2,"camera":held_camera(-0.5),"node_worlds":[held_world(-3.)]}
    ]);}
    q
}
fn read_held_exr(path:&Path)->Vec<[f32;4]>{
    exr::prelude::read_first_rgba_layer_from_file(path,|dim,_|vec![[0.;4];dim.width()*dim.height()],
        |v,pos,(r,g,b,a):(f32,f32,f32,f32)|v[pos.y()*32+pos.x()]=[r,g,b,a]).unwrap().layer_data.channel_data.pixels
}
#[test]
fn exact_cfr_held_plate_cg_exposure_preserves_native_clock_and_joint_visible_shadow_math(){
    let t=Temp::new();let mut s=Session::new();let film=t.p("held-source.mov");
    let (num,den)=(24000,1001);let fps=num as f64/den as f64;
    exact_cfr_source(&film,num,den);
    call(&mut s,"new_project",json!({"width":32,"height":32,"fps":fps}));
    let a=call(&mut s,"import_media",json!({"path":film}))["asset_id"].clone();
    call(&mut s,"pin_original_media",json!({"asset_ids":[a]}));let tr=call(&mut s,"add_track",json!({}))["track_id"].clone();
    let c=call(&mut s,"add_clip",json!({"track_id":tr,"source_type":"media","asset_id":a,"start":0.,"in_point":3./fps,"duration":2./fps}))["clip_id"].clone();
    let plate=t.p("plate");let output=call(&mut s,"export_native_shot_plate",json!({"clip_id":c,"output_dir":plate,"handle_frames_before":1,"handle_frames_after":1,"raw_source_only":true,"max_output_mib":16}));
    let pd=output["manifest_sha256"].as_str().unwrap().to_owned();let p:Value=serde_json::from_slice(&fs::read(plate.join("plate-map.json")).unwrap()).unwrap();
    let rows=p["plate_frames"].as_array().unwrap();assert_eq!(rows.len(),4);assert_eq!(rows[0]["source_ordinal"],2);
    let raw=decode(&plate.join("plate.mov"),"yuv444p");let fb=32*32*3;assert_eq!(raw.len(),4*fb);
    let plan_dir=t.p("plan");fs::create_dir(&plan_dir).unwrap();
    let before=serde_json::to_vec(&s.project).unwrap();let undo=s.undo.len();let orig_sha=sha(&film);let plate_sha=sha(&plate.join("plate.mov"));
    let mut sharp_dirs=Vec::new();
    for j in 0..3{
        let q=held_sharp(&p,&pd,j);let qh=write_plan(&plan_dir,&q);let d=t.p(&format!("sharp-{j}"));
        call(&mut s,"render_native_shot_composite_return",op_request(&plate,&pd,&plan_dir,&qh,&d));sharp_dirs.push(d);
    }
    let q=held_plan(&p,&pd);
    // Complete native poses and aliases must be explicit before staging.
    let mut bad=q.clone();bad["frames"][2]["samples"].as_array_mut().unwrap().pop();let bh=write_plan(&plan_dir,&bad);
    fail(&mut s,&op_request(&plate,&pd,&plan_dir,&bh,&t.p("missing-tap")),"every exact ordered sample");
    let mut bad=q.clone();bad["frames"][0]["samples"][1]["cell"]=json!(0);let bh=write_plan(&plan_dir,&bad);
    fail(&mut s,&op_request(&plate,&pd,&plan_dir,&bh,&t.p("bad-grid")),"exactly match ordered grid");
    let mut bad=q.clone();bad["frames"][0]["samples"][1].as_object_mut().unwrap().remove("node_worlds");let bh=write_plan(&plan_dir,&bad);
    fail(&mut s,&op_request(&plate,&pd,&plan_dir,&bh,&t.p("missing-worlds")),"missing field `node_worlds`");
    let mut bad=q.clone();bad["frames"][0]["camera"]=held_camera(0.125);let bh=write_plan(&plan_dir,&bad);
    fail(&mut s,&op_request(&plate,&pd,&plan_dir,&bh,&t.p("bad-alias")),"must exactly alias");
    let mut bad=q.clone();bad["schema"]=json!("kimo.native-shot-composite-plan.1");let bh=write_plan(&plan_dir,&bad);
    fail(&mut s,&op_request(&plate,&pd,&plan_dir,&bh,&t.p("legacy-extra-fields")),"fields require plan.3");
    let qh=write_plan(&plan_dir,&q);let dest=t.p("held-facility");
    let result=call(&mut s,"render_native_shot_composite_return",op_request(&plate,&pd,&plan_dir,&qh,&dest));
    assert_eq!(result["native_returned_frames"],4);assert_eq!(result["record_frames"],2);assert_eq!(result["plate_temporal_policy"],"held_observed_picture");
    let receipt:Value=serde_json::from_slice(&fs::read(dest.join("native-composite-receipt.json")).unwrap()).unwrap();
    assert_eq!(receipt["schema"],"kimo.native-shot-composite-receipt.3");assert_eq!(receipt["scene_plan_sha256"],qh);
    let mf:Value=serde_json::from_slice(&fs::read(dest.join("return-manifest.json")).unwrap()).unwrap();assert_eq!(mf["schema"],"kimo.native-shot-return.1");
    let center=16*32+16;let mut signed=0usize;let mut changed=0usize;
    for (i,row) in rows.iter().enumerate(){
        let f=row["plate_frame"].as_i64().unwrap();let file=format!("frame-{f:06}.exr");
        assert_eq!(mf["frames"][i]["source_ordinal"],row["source_ordinal"]);assert_eq!(mf["frames"][i]["plate_frame"],row["plate_frame"]);assert_eq!(mf["frames"][i]["sha256"],sha(&dest.join(&file)));
        let sharp:Vec<_>=sharp_dirs.iter().map(|d|read_held_exr(&d.join(&file))).collect();let actual=read_held_exr(&dest.join(&file));
        let pm=oracle(&raw[i*fb..(i+1)*fb],8,center);
        // Independent geometry at center: first tap sees opaque front CG,
        // second sees one quarter irradiance on the plate, third clear plate.
        assert!((0..3).any(|j|(sharp[0][center][j]-pm[j]).abs()>0.01));
        for j in 0..3{assert!((sharp[1][center][j]-pm[j]*0.25).abs()<2e-6,"shadow sample {i}/{j}: {} vs {}",sharp[1][center][j],pm[j]*0.25);assert!((sharp[2][center][j]-pm[j]).abs()<2e-6);}
        for (k,v) in actual.iter().enumerate(){
            for j in 0..4{
                let source=[sharp[0][k][j],sharp[1][k][j],sharp[2][k][j]];
                let want=if source.iter().all(|x|x.to_bits()==source[0].to_bits()){source[0]}else{((f64::from(source[0])+3.*f64::from(source[1])+f64::from(source[2]))/5.)as f32};
                assert_eq!(v[j].to_bits(),want.to_bits(),"native exposure output frame {f} pixel {k} channel {j}");
                if j<3&&v[j]<0.{signed+=1;}
                if j<3&&(v[j]-sharp[0][k][j]).abs()>1e-3{changed+=1;}
            }
        }
        let stats=&receipt["frames"][i]["held_plate_exposure"];let taps=stats["samples"].as_array().unwrap();assert_eq!(taps.len(),3);
        let used=taps.iter().map(|v|v["stats"]["traversal_work"].as_u64().unwrap()).sum::<u64>();assert_eq!(stats["cumulative_traversal_work"],used);assert!(used<=stats["traversal_work_limit"].as_u64().unwrap());
        for (j,tap) in taps.iter().enumerate(){let weight_num=[1,3,1][j];assert_eq!(tap["phase"],json!({"num":2*j+1,"den":8}));assert_eq!(tap["weight"],json!({"num":weight_num,"den":5}));assert_eq!(tap["source_ordinal"],row["source_ordinal"]);assert_eq!(tap["source_decoded_sha256"],row["decoded_sha256"]);
            assert_eq!(tap["plate_movie_logical_sample_seconds"],json!({"num":(8*i+2*j+1)as i64*den,"den":8*num}));
            assert_eq!(tap["original_source_logical_sample_seconds"],json!({"num":(8*(i+2)+2*j+1)as i64*den,"den":8*num}));
        }
    }
    assert!(signed>0&&changed>0,"nontrivial signed/temporal witnesses missing");
    let record=t.p("record");let rr=call(&mut s,"ingest_native_shot_return",json!({"plate_directory":plate,"plate_manifest_sha256":pd,"return_directory":dest,"return_manifest_sha256":result["return_manifest_sha256"],"output_dir":record,"max_output_mib":16}));
    assert_eq!(rr["native_returned_frames"],4);assert_eq!(rr["record_frames"],2);
    let map:Value=serde_json::from_slice(&fs::read(record.join("return-map.json")).unwrap()).unwrap();assert_eq!(map["record_frame_map"],p["record_frame_map"]);
    assert_eq!(sha(&film),orig_sha);assert_eq!(sha(&plate.join("plate.mov")),plate_sha);assert_eq!(serde_json::to_vec(&s.project).unwrap(),before);assert_eq!(s.undo.len(),undo);
    // The held source still passes full private source identity verification
    // before temporal samples. An identical-size mutation cannot publish.
    let movie=plate.join("plate.mov");let original=fs::read(&movie).unwrap();let mut edited=original.clone();let last=edited.len()-1;edited[last]^=1;fs::write(&movie,edited).unwrap();
    fail(&mut s,&op_request(&plate,&pd,&plan_dir,&qh,&t.p("changed-held-plate")),"member content identity mismatch");
    fs::write(&movie,original).unwrap();assert_eq!(sha(&movie),plate_sha);
    assert!(fs::read_dir(&t.0).unwrap().all(|e|!e.unwrap().file_name().to_string_lossy().starts_with(".kimo-conform-")));
}
#[test]
fn held_plate_exposure_refuses_original_vfr_even_when_turnover_movie_is_uniform(){
    let t=Temp::new();let mut s=Session::new();let(plate,p,pd,_)=turnover(&mut s,&t,"yuv444p");
    let plan_dir=t.p("held-plan");fs::create_dir(&plan_dir).unwrap();let qh=write_plan(&plan_dir,&held_plan(&p,&pd));
    fail(&mut s,&op_request(&plate,&pd,&plan_dir,&qh,&t.p("held-vfr-refused")),"reviewed original exact CFR intervals");
}

// Plan.4 composes the existing reviewed Plan2 source materials with the
// independently clocked held Plan3 exposure; not a new renderer or codec.
fn bind_held_texture_bundle(q:&mut Value,assets:&[Value],schema:&str){
    q["schema"]=json!(schema);q["texture_bundle"]=json!(assets);
    let slot=|image|json!({"image":image,"wrap_s":"mirror","wrap_t":"repeat","linear":true});
    let m=&mut q["scene"]["materials"][0];m["albedo"]=json!([0.83,0.7,0.95]);m["metallic"]=json!(0.62);m["roughness"]=json!(0.74);
    m["base"]=slot(0);m["metal_rough"]=slot(1);m["occlusion"]=slot(1);m["normal"]=slot(2);m["normal_scale"]=json!(0.65);m["ao_strength"]=json!(0.8);
}
#[test]
fn reviewed_textured_held_exposure_matches_three_independent_native_plan2_controls_and_returns_exact_clock(){
    let t=Temp::new();let mut s=Session::new();let film=t.p("held-textured-source.mov");let(num,den)=(24000,1001);let fps=num as f64/den as f64;
    exact_cfr_source(&film,num,den);call(&mut s,"new_project",json!({"width":32,"height":32,"fps":fps}));
    let a=call(&mut s,"import_media",json!({"path":film}))["asset_id"].clone();call(&mut s,"pin_original_media",json!({"asset_ids":[a]}));
    let tr=call(&mut s,"add_track",json!({}))["track_id"].clone();let c=call(&mut s,"add_clip",json!({"track_id":tr,"source_type":"media","asset_id":a,"start":0.,"in_point":3./fps,"duration":2./fps}))["clip_id"].clone();
    let plate=t.p("plate");let pt=call(&mut s,"export_native_shot_plate",json!({"clip_id":c,"output_dir":plate,"handle_frames_before":1,"handle_frames_after":1,"raw_source_only":true,"max_output_mib":16}));
    let pd=pt["manifest_sha256"].as_str().unwrap().to_owned();let p:Value=serde_json::from_slice(&fs::read(plate.join("plate-map.json")).unwrap()).unwrap();let rows=p["plate_frames"].as_array().unwrap();assert_eq!(rows.len(),4);
    let qd=t.p("reviewed-textured-plan");fs::create_dir(&qd).unwrap();let base=qd.join("base.tif");let arm=qd.join("arm.tif");let normal=qd.join("normal.tif");
    rgb_tiff(&base,&[128,64,192,200,50,20,30,220,90,220,200,60]);rgb_tiff(&arm,&[128,64,160,255,192,20,80,64,255,220,140,96]);rgb_tiff(&normal,&[128,128,255,160,128,250,95,128,250,128,161,250]);
    let assets=vec![texture_asset(&base,json!({"kind":"color","gamut_id":0,"transfer":"srgb"})),texture_asset(&arm,json!({"kind":"data"})),texture_asset(&normal,json!({"kind":"data"}))];
    let mut q=held_plan(&p,&pd);bind_held_texture_bundle(&mut q,&assets,"kimo.native-shot-composite-plan.4");let qh=write_plan(&qd,&q);
    let before=serde_json::to_vec(&s.project).unwrap();let undo=s.undo.len();let orig_sha=sha(&film);let plate_sha=sha(&plate.join("plate.mov"));
    // Both independent contracts are mandatory, not optional semantics in
    // legacy Plan2 or scalar Plan3, nor a permissive null bundle.
    let mut bad=q.clone();bad["schema"]=json!("kimo.native-shot-composite-plan.3");let bh=write_plan(&qd,&bad);fail(&mut s,&op_request(&plate,&pd,&qd,&bh,&t.p("legacy3-reject-typed")),"scalar opaque materials");
    let mut bad=q.clone();bad["schema"]=json!("kimo.native-shot-composite-plan.2");let bh=write_plan(&qd,&bad);fail(&mut s,&op_request(&plate,&pd,&qd,&bh,&t.p("legacy2-reject-held")),"fields require plan.3 or plan.4");
    let mut bad=q.clone();bad.as_object_mut().unwrap().remove("texture_bundle");let bh=write_plan(&qd,&bad);fail(&mut s,&op_request(&plate,&pd,&qd,&bh,&t.p("missing-bundle")),"plan.4 requires 1..64");
    let mut bad=q.clone();bad.as_object_mut().unwrap().remove("exposure");let bh=write_plan(&qd,&bad);fail(&mut s,&op_request(&plate,&pd,&qd,&bh,&t.p("missing-exposure")),"plan.4 needs exact held plate exposure grid");
    let mut bad=q.clone();bad["plate_temporal_policy"]=json!("infer_camera_shutter");let bh=write_plan(&qd,&bad);fail(&mut s,&op_request(&plate,&pd,&qd,&bh,&t.p("bad-policy")),"plan.4 requires explicit held_observed_picture");
    let mut bad=q.clone();bad["frames"][1]["samples"].as_array_mut().unwrap().pop();let bh=write_plan(&qd,&bad);fail(&mut s,&op_request(&plate,&pd,&qd,&bh,&t.p("missing-pose")),"every exact ordered sample");
    let mut bad=q.clone();bad["texture_bundle"][0]["domain"]=json!({"kind":"data"});let bh=write_plan(&qd,&bad);fail(&mut s,&op_request(&plate,&pd,&qd,&bh,&t.p("wrong-domain")),"color texture only for base");
    let mut bad=q.clone();bad["texture_bundle"][2]["transform"]=json!({"scale":[2,1]});let bh=write_plan(&qd,&bad);fail(&mut s,&op_request(&plate,&pd,&qd,&bh,&t.p("wrong-normal-transform")),"normal UV signed scales");
    let mut bad=q.clone();bad["texture_bundle"][0]["file"]=json!("../base.tif");let bh=write_plan(&qd,&bad);fail(&mut s,&op_request(&plate,&pd,&qd,&bh,&t.p("bad-path")),"portable direct TIFF basenames");
    assert_eq!(write_plan(&qd,&q),qh);
    // Actual same-size/same-mtime source member drift still refuses the held
    // renderer before it owns prepared immutable mips or publishes a shot.
    let original=fs::read(&arm).unwrap();let modified=fs::metadata(&arm).unwrap().modified().unwrap();let mut altered=original.clone();altered[0]^=1;fs::write(&arm,&altered).unwrap();
    fs::OpenOptions::new().write(true).open(&arm).unwrap().set_times(fs::FileTimes::new().set_modified(modified)).unwrap();
    fail(&mut s,&op_request(&plate,&pd,&qd,&qh,&t.p("stale-arm")),"content identity mismatch");fs::write(&arm,&original).unwrap();
    // Three unmodified native Plan2 sharp controls at the exact authored
    // temporal sample poses, including both handles. Independent exposure
    // oracle below weights actual decoded EXR pixels instead of calling the
    // new accumulation routine or evaluating a blurred alpha separately.
    let mut controls=Vec::new();for j in 0..3{
        let mut sharp=held_sharp(&p,&pd,j);bind_held_texture_bundle(&mut sharp,&assets,"kimo.native-shot-composite-plan.2");let proof=write_plan(&qd,&sharp);let d=t.p(&format!("typed-sharp-{j}"));
        call(&mut s,"render_native_shot_composite_return",op_request(&plate,&pd,&qd,&proof,&d));controls.push(d);
    }
    assert_eq!(write_plan(&qd,&q),qh);
    let dest=t.p("held-textured-native");let result=call(&mut s,"render_native_shot_composite_return",op_request(&plate,&pd,&qd,&qh,&dest));
    assert_eq!(result["prepared_texture_count"],3);assert_eq!(result["prepared_texture_mip_bytes"],180);assert_eq!(result["prepared_texture_set_count"],1);
    assert_eq!(result["reviewed_texture_bundle"],q["texture_bundle"]);
    assert_eq!(result["stage_workspace"]["held_plate_exposure_extra_mandatory_bytes"],32*32*41);
    assert_eq!(result["stage_workspace"]["mandatory_mips_held_plate_and_temporal_render_bytes"],180+32*32*57);
    assert!(result["stage_workspace"]["mandatory_mips_and_frame_workspace_bytes"].as_u64().unwrap()>=180+32*32*57);
    let receipt:Value=serde_json::from_slice(&fs::read(dest.join("native-composite-receipt.json")).unwrap()).unwrap();assert_eq!(receipt["schema"],"kimo.native-shot-composite-receipt.4");assert_eq!(receipt["plate_temporal_policy"],"held_observed_picture");assert_eq!(receipt["reviewed_texture_bundle"],q["texture_bundle"]);assert_eq!(receipt["prepared_texture_working_gamut"],0);assert_eq!(receipt["prepared_texture_set_count"],1);
    let facility:Value=serde_json::from_slice(&fs::read(dest.join("return-manifest.json")).unwrap()).unwrap();assert_eq!(facility["schema"],"kimo.native-shot-return.1");assert_eq!(sha(&dest.join("scene-plan.json")),qh);
    for a in &assets{let name=a["file"].as_str().unwrap();assert_eq!(sha(&dest.join(name)),a["sha256"]);assert_eq!(fs::read(dest.join(name)).unwrap(),fs::read(qd.join(name)).unwrap());}
    let record=t.p("held-textured-record");let rr=call(&mut s,"ingest_native_shot_return",json!({"plate_directory":plate,"plate_manifest_sha256":pd,"return_directory":dest,"return_manifest_sha256":result["return_manifest_sha256"],"output_dir":record,"max_output_mib":16}));assert_eq!(rr["native_returned_frames"],4);assert_eq!(rr["record_frames"],2);
    let map:Value=serde_json::from_slice(&fs::read(record.join("return-map.json")).unwrap()).unwrap();assert_eq!(map["record_frame_map"],p["record_frame_map"]);
    let raw=decode(&plate.join("plate.mov"),"yuv444p");let mut changed=0;let mut untouched=0;let mut typed=0u64;
    for (i,row) in rows.iter().enumerate(){
        let num=row["plate_frame"].as_i64().unwrap();let name=format!("frame-{num:06}.exr");let sharp:Vec<_>=controls.iter().map(|d|read_held_exr(&d.join(&name))).collect();
        let f=kimo_core::pixels::read(record.join(format!("media/frame-{num:06}.kimopx")).to_str().unwrap()).unwrap();let source=&raw[i*32*32*3..(i+1)*32*32*3];assert_eq!(f.d.len(),32*32*4);
        for pidx in 0..32*32{
            let original=oracle(source,8,pidx);for j in 0..4{
                let a=sharp[0][pidx][j];let b=sharp[1][pidx][j];let c=sharp[2][pidx][j];let e=((f64::from(a)+3.*f64::from(b)+f64::from(c))/5.)as f32;let v=f.d[pidx*4+j];
                assert_eq!(v.to_bits(),e.to_bits(),"actual native typed exposure ordinal {num} pixel {pidx} channel {j}");
                if j==3{assert_eq!(v,1.);}else if v.to_bits()!=b.to_bits(){changed+=1;}
                if j<3&&[a,b,c].iter().all(|x|(*x-original[j]).abs()<2e-6){assert!((v-original[j]).abs()<2e-6);untouched+=1;}
            }
        }
        let exp=&receipt["frames"][i]["held_plate_exposure"];let samples=exp["samples"].as_array().unwrap();assert_eq!(samples.len(),3);
        let w=samples.iter().map(|t|t["stats"]["traversal_work"].as_u64().unwrap()).sum::<u64>();assert_eq!(exp["cumulative_traversal_work"],w);assert!(w<=exp["traversal_work_limit"].as_u64().unwrap());
        for (j,tap) in samples.iter().enumerate(){let weight_num=[1,3,1][j];assert_eq!(tap["source_decoded_sha256"],row["decoded_sha256"]);assert_eq!(tap["phase"],json!({"num":2*j+1,"den":8}));assert_eq!(tap["weight"],json!({"num":weight_num,"den":5}));typed+=tap["stats"]["beauty"]["textured_subsamples"].as_u64().unwrap();}
    }
    assert!(changed>0&&untouched>0&&typed>0,"typed spatial/temporal/source witnesses missing");
    assert_eq!(serde_json::to_vec(&s.project).unwrap(),before);assert_eq!(s.undo.len(),undo);assert_eq!(sha(&film),orig_sha);assert_eq!(sha(&plate.join("plate.mov")),plate_sha);
    // Portable rerender uses exact published Plan4 plus its checked original
    // TIFFs as a new reviewed input; never reads mutable old authoring paths.
    let portable=t.p("held-textured-portable");let again=call(&mut s,"render_native_shot_composite_return",op_request(&plate,&pd,&dest,&qh,&portable));let rec2=t.p("held-textured-portable-record");
    call(&mut s,"ingest_native_shot_return",json!({"plate_directory":plate,"plate_manifest_sha256":pd,"return_directory":portable,"return_manifest_sha256":again["return_manifest_sha256"],"output_dir":rec2,"max_output_mib":16}));
    for r in rows{let name=format!("media/frame-{:06}.kimopx",r["plate_frame"].as_i64().unwrap());assert_eq!(fs::read(record.join(&name)).unwrap(),fs::read(rec2.join(&name)).unwrap());}
}

// Plan.5 maps are typed raw two-channel foreground visibility, not beauty
// alpha or an inferred depth field. Exact native source and camera binding.
fn write_foreground_holdout(path:&Path,size:(usize,usize),origin:[i32;2],sample:impl Fn(usize,usize)->(f32,f32)+Sync){
    use exr::prelude::*;
    let channels=SpecificChannels::build().with_channel("Z").with_channel("M");
    let layer=Layer::new(size,LayerAttributes::named("foreground").with_position(Vec2(origin[0],origin[1])),
        Encoding::FAST_LOSSLESS,channels.with_pixel_fn(|p:Vec2<usize>|sample(p.x(),p.y())));
    Image::from_layer(layer).write().non_parallel().to_file(path).unwrap();
}
fn holdout_member(path:&Path,row:&Value,camera:&Value)->Value{
    // The receipt deliberately serializes the same typed camera; normalize
    // JSON integer/floating number variants without changing any f64 bits.
    let camera:kimo_core::camera_projection::Camera=serde_json::from_value(camera.clone()).unwrap();
    json!({"file":path.file_name().unwrap().to_str().unwrap(),"bytes":fs::metadata(path).unwrap().len(),"sha256":sha(path),
        "plate_frame":row["plate_frame"],"source_ordinal":row["source_ordinal"],"source_pts":row["source_pts"],"source_interval_end_pts":row["source_interval_end_pts"],
        "source_decoded_sha256":row["decoded_sha256"],"camera":camera})
}
#[test]
fn native_foreground_holdout_joint_visibility_preserves_exact_source_and_record_clock(){
    let t=Temp::new();let mut s=Session::new();let film=t.p("foreground-source.mov");
    let(num,den)=(24000,1001);let fps=num as f64/den as f64;
    exact_cfr_source(&film,num,den);call(&mut s,"new_project",json!({"width":32,"height":32,"fps":fps}));
    let a=call(&mut s,"import_media",json!({"path":film}))["asset_id"].clone();call(&mut s,"pin_original_media",json!({"asset_ids":[a]}));
    let tr=call(&mut s,"add_track",json!({}))["track_id"].clone();let c=call(&mut s,"add_clip",json!({"track_id":tr,"source_type":"media","asset_id":a,"start":0.,"in_point":3./fps,"duration":2./fps}))["clip_id"].clone();
    let plate=t.p("holdout-plate");let pt=call(&mut s,"export_native_shot_plate",json!({"clip_id":c,"output_dir":plate,"handle_frames_before":1,"handle_frames_after":1,"raw_source_only":true,"max_output_mib":16}));
    let pd=pt["manifest_sha256"].as_str().unwrap().to_owned();let p:Value=serde_json::from_slice(&fs::read(plate.join("plate-map.json")).unwrap()).unwrap();let rows=p["plate_frames"].as_array().unwrap();assert_eq!(rows.len(),4);
    let qd=t.p("holdout-plan");fs::create_dir(&qd).unwrap();
    // Native sharp controls: visible CG, receiver shadow, clear and CG.
    let mut sharp=held_sharp(&p,&pd,0);
    for (i,f) in sharp["frames"].as_array_mut().unwrap().iter_mut().enumerate(){
        *f=held_sharp(&p,&pd,i%3)["frames"][i].clone();
    }
    let mut source=sharp.clone();
    source["scene"]["nodes"][0]["world"]=world(100.);
    for f in source["frames"].as_array_mut().unwrap(){f["node_worlds"]=json!([world(100.)]);}
    let qh=write_plan(&qd,&sharp);let sharp_dest=t.p("sharp-control");
    call(&mut s,"render_native_shot_composite_return",op_request(&plate,&pd,&qd,&qh,&sharp_dest));
    let qh=write_plan(&qd,&source);let source_dest=t.p("source-control");
    call(&mut s,"render_native_shot_composite_return",op_request(&plate,&pd,&qd,&qh,&source_dest));
    let mut q=sharp.clone();q["schema"]=json!("kimo.native-shot-composite-plan.5");q["plate_holdout_policy"]=json!("foreground_camera_axis_z_binary_v1");
    for (i,row) in rows.iter().enumerate(){
        let path=qd.join(format!("holdout-{i:06}.exr"));
        write_foreground_holdout(&path,(32,32),[0,0],|x,_|{
            if i==0&&x<=16{(1.,1.)}else if i==1&&x<=16{(4.,1.)}
            else if i==3{(10.,1.)}else{(0.,0.)}
        });
        let cam=q["frames"][i]["camera"].clone();
        q["frames"][i]["holdout"]=holdout_member(&path,row,&cam);
    }
    let before=serde_json::to_vec(&s.project).unwrap();let undo=s.undo.len();let orig_sha=sha(&film);let plate_sha=sha(&plate.join("plate.mov"));
    let mut bad=q.clone();bad["schema"]=json!("kimo.native-shot-composite-plan.1");let bh=write_plan(&qd,&bad);fail(&mut s,&op_request(&plate,&pd,&qd,&bh,&t.p("legacy-fields")),"foreground holdout fields require explicit plan.5");
    let mut bad=q.clone();bad["frames"][3].as_object_mut().unwrap().remove("holdout");let bh=write_plan(&qd,&bad);fail(&mut s,&op_request(&plate,&pd,&qd,&bh,&t.p("missing-holdout")),"every original picture and handle");
    let mut bad=q.clone();bad["frames"][0]["holdout"]["source_pts"]=json!(123456);let bh=write_plan(&qd,&bad);fail(&mut s,&op_request(&plate,&pd,&qd,&bh,&t.p("wrong-clock")),"ordinal, PTS interval");
    let mut bad=q.clone();bad["frames"][0]["holdout"]["camera"]=camera();bad["frames"][0]["holdout"]["camera"]["eye"][0]=json!(0.125);
    let bh=write_plan(&qd,&bad);fail(&mut s,&op_request(&plate,&pd,&qd,&bh,&t.p("wrong-camera")),"exact camera binding");
    let mut bad=q.clone();bad["options"]["pixel_grid"]=json!(2);let bh=write_plan(&qd,&bad);fail(&mut s,&op_request(&plate,&pd,&qd,&bh,&t.p("unsupported-coverage-grid")),"pixel_grid=1");
    let member=qd.join("holdout-000000.exr");let original=fs::read(&member).unwrap();
    let mut altered=original.clone();altered[0]^=1;fs::write(&member,&altered).unwrap();let bh=write_plan(&qd,&q);
    fail(&mut s,&op_request(&plate,&pd,&qd,&bh,&t.p("changed-map")),"member content identity mismatch");fs::write(&member,&original).unwrap();
    // Valid EXR bytes cannot substitute semantically invalid fractional
    // coverage or a differently sized registered raster, even if rehashed.
    write_foreground_holdout(&member,(32,32),[0,0],|_,_|(1.,0.5));let mut bad=q.clone();let cam=bad["frames"][0]["camera"].clone();bad["frames"][0]["holdout"]=holdout_member(&member,&rows[0],&cam);
    let bh=write_plan(&qd,&bad);fail(&mut s,&op_request(&plate,&pd,&qd,&bh,&t.p("fractional-mask")),"binary +0/1 M");
    write_foreground_holdout(&member,(16,32),[0,0],|_,_|(1.,1.));let mut bad=q.clone();bad["frames"][0]["holdout"]=holdout_member(&member,&rows[0],&cam);let bh=write_plan(&qd,&bad);
    fail(&mut s,&op_request(&plate,&pd,&qd,&bh,&t.p("wrong-raster")),"must match source canvas");
    write_foreground_holdout(&member,(32,32),[2,0],|_,_|(1.,1.));let mut bad=q.clone();bad["frames"][0]["holdout"]=holdout_member(&member,&rows[0],&cam);let bh=write_plan(&qd,&bad);
    fail(&mut s,&op_request(&plate,&pd,&qd,&bh,&t.p("shifted-raster")),"full origin-zero Z/M");
    write_foreground_holdout(&member,(32,32),[0,0],|_,_|(-1.,1.));let mut bad=q.clone();bad["frames"][0]["holdout"]=holdout_member(&member,&rows[0],&cam);let bh=write_plan(&qd,&bad);
    fail(&mut s,&op_request(&plate,&pd,&qd,&bh,&t.p("negative-covered-Z")),"covered finite positive Z");
    fs::write(&member,&original).unwrap();
    let qh=write_plan(&qd,&q);let dest=t.p("foreground-native-return");let result=call(&mut s,"render_native_shot_composite_return",op_request(&plate,&pd,&qd,&qh,&dest));
    assert_eq!(result["plate_holdout_policy"],"foreground_camera_axis_z_binary_v1");assert_eq!(result["reviewed_foreground_holdout_count"],4);
    assert_eq!(result["stage_workspace"]["foreground_holdout_resident_bytes_per_picture"],32*32*16);
    let receipt:Value=serde_json::from_slice(&fs::read(dest.join("native-composite-receipt.json")).unwrap()).unwrap();
    assert_eq!(receipt["schema"],"kimo.native-shot-composite-receipt.5");assert_eq!(receipt["scene_plan_sha256"],qh);
    let mut changed=0usize;let mut signed=0usize;let center=16*32+16;
    for (i,row) in rows.iter().enumerate(){
        let f=row["plate_frame"].as_i64().unwrap();let file=format!("frame-{f:06}.exr");
        let src=read_held_exr(&source_dest.join(&file));let baseline=read_held_exr(&sharp_dest.join(&file));let actual=read_held_exr(&dest.join(&file));
        let hm=&q["frames"][i]["holdout"];let name=hm["file"].as_str().unwrap();
        assert_eq!(sha(&dest.join(name)),hm["sha256"]);assert_eq!(receipt["frames"][i]["reviewed_foreground_holdout"],hm.clone());
        for (j,value) in actual.iter().enumerate(){
            let expected=if i<2&&j%32<=16{src[j]}else{baseline[j]};
            assert_eq!(value.map(f32::to_bits),expected.map(f32::to_bits),"ordinal {i} pixel {j}");
            if *value!=baseline[j]{changed+=1;}
            signed+=value[..3].iter().filter(|x|**x<0.).count();
        }
        let h=&receipt["frames"][i]["stats"]["plate_holdout"];
        assert_eq!(h["winning_holdout_subsamples"],if i<2{17*32}else{0});
        if i==0{assert!(h["suppressed_cg_subsamples"].as_u64().unwrap()>0);assert_ne!(baseline[center],src[center]);assert_eq!(actual[center],src[center]);}
        if i==1{
            assert!(h["suppressed_receiver_subsamples"].as_u64().unwrap()>0);
            for j in 0..3{assert!((baseline[center][j]-src[center][j]*0.25).abs()<2e-6);}
            assert_eq!(actual[center],src[center],"foreground exact depth tie keeps real plate rather than receiver shadow");
        }
    }
    assert!(changed>0&&signed>0);
    let record=t.p("foreground-record");let rr=call(&mut s,"ingest_native_shot_return",json!({"plate_directory":plate,"plate_manifest_sha256":pd,"return_directory":dest,"return_manifest_sha256":result["return_manifest_sha256"],"output_dir":record,"max_output_mib":16}));
    assert_eq!(rr["native_returned_frames"],4);assert_eq!(rr["record_frames"],2);
    let map:Value=serde_json::from_slice(&fs::read(record.join("return-map.json")).unwrap()).unwrap();assert_eq!(map["record_frame_map"],p["record_frame_map"]);
    for row in rows{
        let f=row["plate_frame"].as_i64().unwrap();let e=read_held_exr(&dest.join(format!("frame-{f:06}.exr")));
        let work=kimo_core::pixels::read(record.join(format!("media/frame-{f:06}.kimopx")).to_str().unwrap()).unwrap();
        assert!(work.d.iter().zip(e.iter().flatten()).all(|(a,b)|a.to_bits()==b.to_bits()));
    }
    assert_eq!(sha(&film),orig_sha);assert_eq!(sha(&plate.join("plate.mov")),plate_sha);assert_eq!(serde_json::to_vec(&s.project).unwrap(),before);assert_eq!(s.undo.len(),undo);
    assert!(fs::read_dir(&t.0).unwrap().all(|e|!e.unwrap().file_name().to_string_lossy().starts_with(".kimo-conform-")));
}

fn bind_environment_probe(q:&mut Value,asset:&Value,mode:&str){
    q["schema"]=json!("kimo.native-shot-composite-plan.6");
    q["environment_probe"]=asset.clone();q["render_sampling"]=json!(mode);
    q["options"]["ambient_irradiance"]=json!([0.,0.,0.]);
}
#[test]
fn reviewed_hdr_probe_native_typed_sharp_and_held_have_exact_visibility_and_color(){
    let t=Temp::new();let mut s=Session::new();let film=t.p("probe-source.mov");let(num,den)=(24000,1001);let fps=num as f64/den as f64;
    exact_cfr_source(&film,num,den);call(&mut s,"new_project",json!({"width":32,"height":32,"fps":fps}));
    let a=call(&mut s,"import_media",json!({"path":film}))["asset_id"].clone();call(&mut s,"pin_original_media",json!({"asset_ids":[a]}));
    let tr=call(&mut s,"add_track",json!({}))["track_id"].clone();let c=call(&mut s,"add_clip",json!({"track_id":tr,"source_type":"media","asset_id":a,"start":0.,"in_point":3./fps,"duration":2./fps}))["clip_id"].clone();
    let plate=t.p("plate");let pt=call(&mut s,"export_native_shot_plate",json!({"clip_id":c,"output_dir":plate,"handle_frames_before":1,"handle_frames_after":1,"raw_source_only":true,"max_output_mib":16}));
    let pd=pt["manifest_sha256"].as_str().unwrap().to_owned();let p:Value=serde_json::from_slice(&fs::read(plate.join("plate-map.json")).unwrap()).unwrap();let rows=p["plate_frames"].as_array().unwrap();assert_eq!(rows.len(),4);
    let qd=t.p("reviewed-probe-plan");fs::create_dir(&qd).unwrap();let base=qd.join("base.tif");let arm=qd.join("arm.tif");let normal=qd.join("normal.tif");
    rgb_tiff(&base,&[128,64,192,200,50,20,30,220,90,220,200,60]);rgb_tiff(&arm,&[128,64,160,255,192,20,80,64,255,220,140,96]);rgb_tiff(&normal,&[128,128,255,160,128,250,95,128,250,128,161,250]);
    let assets=vec![texture_asset(&base,json!({"kind":"color","gamut_id":0,"transfer":"srgb"})),texture_asset(&arm,json!({"kind":"data"})),texture_asset(&normal,json!({"kind":"data"}))];
    let probe_path=qd.join("woodland.kimopx");let mut hdr=kimo_core::effects::Frame::new(16,8);
    for px in hdr.d.chunks_exact_mut(4){px.copy_from_slice(&[2.,4.,8.,1.]);}
    let raw_probe=kimo_core::pixels::encode(&hdr).unwrap();fs::write(&probe_path,&raw_probe).unwrap();
    let probe=json!({"file":"woodland.kimopx","bytes":raw_probe.len(),"sha256":sha(&probe_path),"width":16,"height":8,
        "encoding":"scene_linear_rec709_relative_radiance","orientation":"north_minus_world_y","yaw_degrees":37.,"reference_white_nits":100.,"intensity":1.,
        "bake":{"irradiance_width":16,"prefilter_width":32,"levels":4,"brdf_lut_size":16,"samples":64}});
    let mut sharp=held_sharp(&p,&pd,0);bind_held_texture_bundle(&mut sharp,&assets,"kimo.native-shot-composite-plan.2");bind_environment_probe(&mut sharp,&probe,"sharp");
    let mut held=held_plan(&p,&pd);bind_held_texture_bundle(&mut held,&assets,"kimo.native-shot-composite-plan.4");bind_environment_probe(&mut held,&probe,"held_exposure");
    let before=serde_json::to_vec(&s.project).unwrap();let undo=s.undo.len();let film_before=sha(&film);let plate_before=sha(&plate.join("plate.mov"));
    // Strict profile/data/file identity preflight. No best-effort ambient,
    // alpha interpretation, disguised dimensions or legacy field acceptance.
    let mut bad=sharp.clone();bad["schema"]=json!("kimo.native-shot-composite-plan.2");let bh=write_plan(&qd,&bad);fail(&mut s,&op_request(&plate,&pd,&qd,&bh,&t.p("legacy-env")),"require explicit plan.6");
    let mut bad=sharp.clone();bad.as_object_mut().unwrap().remove("render_sampling");let bh=write_plan(&qd,&bad);fail(&mut s,&op_request(&plate,&pd,&qd,&bh,&t.p("mode")),"explicit sharp or held_exposure");
    let mut bad=sharp.clone();bad.as_object_mut().unwrap().remove("environment_probe");let bh=write_plan(&qd,&bad);fail(&mut s,&op_request(&plate,&pd,&qd,&bh,&t.p("missing-env")),"one reviewed environment_probe");
    let mut bad=sharp.clone();bad["options"]["ambient_irradiance"]=json!([1,1,1]);let bh=write_plan(&qd,&bad);fail(&mut s,&op_request(&plate,&pd,&qd,&bh,&t.p("double-ambient")),"explicit +0 constant ambient");
    for (key,value,needle) in [("encoding",json!("srgb"),"scene_linear_rec709_relative_radiance"),("reference_white_nits",json!(203),"reference-white"),("orientation",json!("unknown"),"north_minus_world_y"),("file",json!("../woodland.kimopx"),"portable direct KIMOPX"),("bytes",json!(1),"exact KIMOPX01"),("width",json!(4096),"2:1 equirectangular")]{
        let mut bad=sharp.clone();bad["environment_probe"][key]=value;let bh=write_plan(&qd,&bad);fail(&mut s,&op_request(&plate,&pd,&qd,&bh,&t.p(&format!("bad-{key}"))),needle);
    }
    let mut bad=held.clone();bad["render_sampling"]=json!("sharp");let bh=write_plan(&qd,&bad);fail(&mut s,&op_request(&plate,&pd,&qd,&bh,&t.p("bad-sampling")),"held plate exposure fields");
    let qh=write_plan(&qd,&sharp);let modtime=fs::metadata(&probe_path).unwrap().modified().unwrap();let mut tamper=raw_probe.clone();tamper[24]^=1;fs::write(&probe_path,&tamper).unwrap();fs::OpenOptions::new().write(true).open(&probe_path).unwrap().set_times(fs::FileTimes::new().set_modified(modtime)).unwrap();
    fail(&mut s,&op_request(&plate,&pd,&qd,&qh,&t.p("stale-probe")),"content identity mismatch");fs::write(&probe_path,&raw_probe).unwrap();
    let mut invalid=raw_probe.clone();invalid[28..32].copy_from_slice(&0.5f32.to_le_bytes());fs::write(&probe_path,&invalid).unwrap();
    let mut bad=sharp.clone();bad["environment_probe"]["sha256"]=json!(sha(&probe_path));let bh=write_plan(&qd,&bad);fail(&mut s,&op_request(&plate,&pd,&qd,&bh,&t.p("invalid-alpha")),"opaque alpha1");fs::write(&probe_path,&raw_probe).unwrap();
    assert_eq!(write_plan(&qd,&sharp),qh);
    // Independent sharp physical controls (CG at center, a directly shadowed
    // receiver at center, then clear source) and one exact held output.
    let mut dirs=Vec::new();let mut control_receipts=Vec::new();
    for j in 0..3{
        let mut q=held_sharp(&p,&pd,j);bind_held_texture_bundle(&mut q,&assets,"kimo.native-shot-composite-plan.2");bind_environment_probe(&mut q,&probe,"sharp");let h=write_plan(&qd,&q);let d=t.p(&format!("probe-sharp-{j}"));
        let result=call(&mut s,"render_native_shot_composite_return",op_request(&plate,&pd,&qd,&h,&d));assert_eq!(result["environment"]["prepared_environment_probe_count"],1);assert_eq!(result["environment"]["prepared_texture_set_count"],1);
        let receipt:Value=serde_json::from_slice(&fs::read(d.join("native-composite-receipt.json")).unwrap()).unwrap();assert_eq!(receipt["schema"],"kimo.native-shot-composite-receipt.6");assert_eq!(receipt["environment"]["render_sampling"],"sharp");control_receipts.push(receipt);dirs.push(d);
    }
    let h=write_plan(&qd,&held);let dest=t.p("probe-held-return");let result=call(&mut s,"render_native_shot_composite_return",op_request(&plate,&pd,&qd,&h,&dest));
    let r:Value=serde_json::from_slice(&fs::read(dest.join("native-composite-receipt.json")).unwrap()).unwrap();assert_eq!(r["schema"],"kimo.native-shot-composite-receipt.6");
    let env=&r["environment"];assert_eq!(env["render_sampling"],"held_exposure");assert_eq!(env["reviewed_environment_probe"],probe);assert_eq!(env["prepared_environment_probe_count"],1);assert_eq!(env["prepared_texture_set_count"],1);assert_eq!(env["bake_integration_terms"],155648);assert_eq!(env["baked_payload_bytes"],28160);
    assert_eq!(sha(&dest.join("woodland.kimopx")),probe["sha256"]);assert_eq!(fs::read(dest.join("woodland.kimopx")).unwrap(),raw_probe);
    let resident=env["retained_bytes"].as_u64().unwrap();assert!(resident>=28160);
    assert_eq!(env["native_copy_verify_workspace_bytes"],(2<<20)+(64<<10));
    assert_eq!(env["native_preparation_workspace_bytes"],env["native_copy_verify_workspace_bytes"]);
    assert_eq!(result["stage_workspace"]["mandatory_mips_probe_held_plate_and_temporal_render_bytes"],resident+180+32*32*57);
    assert!(result["stage_workspace"]["mandatory_mips_probe_and_native_frame_workspace_bytes"].as_u64().unwrap()>=resident+180+32*32*57);
    let irradiance=[2.*std::f64::consts::PI,4.*std::f64::consts::PI,8.*std::f64::consts::PI];
    for j in 0..3{assert!((env["receiver_irradiance"][j].as_f64().unwrap()-irradiance[j]).abs()<irradiance[j]*2e-6);}
    let mut control=held_sharp(&p,&pd,0);bind_held_texture_bundle(&mut control,&assets,"kimo.native-shot-composite-plan.2");control["options"]["ambient_irradiance"]=env["receiver_irradiance"].clone();
    let ch=write_plan(&qd,&control);let baseline=t.p("matched-constant-ambient");call(&mut s,"render_native_shot_composite_return",op_request(&plate,&pd,&qd,&ch,&baseline));
    let baseline_receipt:Value=serde_json::from_slice(&fs::read(baseline.join("native-composite-receipt.json")).unwrap()).unwrap();assert_eq!(baseline_receipt["schema"],"kimo.native-shot-composite-receipt.2");
    let record=t.p("probe-held-record");let rr=call(&mut s,"ingest_native_shot_return",json!({"plate_directory":plate,"plate_manifest_sha256":pd,"return_directory":dest,"return_manifest_sha256":result["return_manifest_sha256"],"output_dir":record,"max_output_mib":16}));
    assert_eq!(rr["native_returned_frames"],4);assert_eq!(rr["record_frames"],2);
    let map:Value=serde_json::from_slice(&fs::read(record.join("return-map.json")).unwrap()).unwrap();assert_eq!(map["record_frame_map"],p["record_frame_map"]);
    let raw=decode(&plate.join("plate.mov"),"yuv444p");let fb=32*32*3;let center=16*32+16;let mut changed=0usize;let mut kept=0usize;let mut typed=0u64;let mut hdr_witness=0usize;
    for (i,row) in rows.iter().enumerate(){
        let frame=row["plate_frame"].as_i64().unwrap();let name=format!("frame-{frame:06}.exr");
        let sharp:Vec<_>=dirs.iter().map(|d|read_held_exr(&d.join(&name))).collect();let matched=read_held_exr(&baseline.join(&name));
        let f=kimo_core::pixels::read(record.join(format!("media/frame-{frame:06}.kimopx")).to_str().unwrap()).unwrap();
        let src=&raw[i*fb..(i+1)*fb];let pm=oracle(src,8,center);
        // No environment shadow-ray creation: center tap1 is existing known
        // fully shadowed direct beam E=3 plus unoccluded pi*L, tap2 is clear.
        for j in 0..3{let want=f64::from(pm[j])*irradiance[j]/(irradiance[j]+3.);assert!((f64::from(sharp[1][center][j])-want).abs()<3e-6);assert!((sharp[2][center][j]-pm[j]).abs()<2e-6);}
        assert!((0..3).any(|j|(sharp[0][center][j]-pm[j]).abs()>0.01));
        let stats=&r["frames"][i]["held_plate_exposure"];let taps=stats["samples"].as_array().unwrap();assert_eq!(taps.len(),3);
        for (j,tap) in taps.iter().enumerate(){let st=&tap["stats"];assert_eq!(st,&control_receipts[j]["frames"][i]["stats"]);assert_eq!(st["environment_shaded_subsamples"],st["beauty"]["covered_subsamples"]);typed+=st["beauty"]["textured_subsamples"].as_u64().unwrap();}
        let used=taps.iter().map(|x|x["stats"]["traversal_work"].as_u64().unwrap()).sum::<u64>();assert_eq!(stats["cumulative_traversal_work"],used);assert!(used<=stats["traversal_work_limit"].as_u64().unwrap());
        assert_eq!(baseline_receipt["frames"][i]["stats"]["traversal_work"],control_receipts[0]["frames"][i]["stats"]["traversal_work"]);
        for k in 0..32*32{
            let original=oracle(src,8,k);
            for j in 0..4{
                let a=sharp[0][k][j];let b=sharp[1][k][j];let c=sharp[2][k][j];let want=if a.to_bits()==b.to_bits()&&b.to_bits()==c.to_bits(){a}else{((f64::from(a)+3.*f64::from(b)+f64::from(c))/5.)as f32};
                let got=f.d[k*4+j];assert_eq!(got.to_bits(),want.to_bits(),"native IBL held ordinal {frame} pixel {k} ch{j}");if j==3{assert_eq!(got,1.);continue;}
                if a.to_bits()!=matched[k][j].to_bits(){changed+=1;}
                // Existing clear plate or matched direct receiver transfer
                // must never be changed by painting probe colors into it.
                if [a,b,c].iter().all(|x|(*x-original[j]).abs()<2e-6){assert!((got-original[j]).abs()<2e-6);kept+=1;}
                if (a-matched[k][j]).abs()>1e-3&&a>1.{hdr_witness+=1;}
            }
        }
    }
    assert!(changed>0&&kept>0&&typed>0&&hdr_witness>0,"actual typed probe source, visibility, and HDR witnesses missing");
    // A baked return remains editable/portable at exact native clock. No
    // original project, original media, or reviewed turnover modified.
    assert_eq!(serde_json::to_vec(&s.project).unwrap(),before);assert_eq!(s.undo.len(),undo);assert_eq!(sha(&film),film_before);assert_eq!(sha(&plate.join("plate.mov")),plate_before);
    assert!(fs::read_dir(&t.0).unwrap().all(|e|!e.unwrap().file_name().to_string_lossy().starts_with(".kimo-conform-")));
}

#[test]
fn integrated_reviewed_foreground_environment_native_exposure_matches_sharp_controls_and_source(){
    let t=Temp::new();let mut s=Session::new();let film=t.p("integrated-source.mov");let(num,den)=(24000,1001);let fps=num as f64/den as f64;
    exact_cfr_source(&film,num,den);call(&mut s,"new_project",json!({"width":32,"height":32,"fps":fps}));
    let a=call(&mut s,"import_media",json!({"path":film}))["asset_id"].clone();call(&mut s,"pin_original_media",json!({"asset_ids":[a]}));
    let tr=call(&mut s,"add_track",json!({}))["track_id"].clone();let c=call(&mut s,"add_clip",json!({"track_id":tr,"source_type":"media","asset_id":a,"start":0.,"in_point":3./fps,"duration":2./fps}))["clip_id"].clone();
    let plate=t.p("integrated-plate");let pt=call(&mut s,"export_native_shot_plate",json!({"clip_id":c,"output_dir":plate,"handle_frames_before":1,"handle_frames_after":1,"raw_source_only":true,"max_output_mib":16}));
    let pd=pt["manifest_sha256"].as_str().unwrap().to_owned();let p:Value=serde_json::from_slice(&fs::read(plate.join("plate-map.json")).unwrap()).unwrap();let rows=p["plate_frames"].as_array().unwrap();assert_eq!(rows.len(),4);
    let qd=t.p("reviewed-integrated-plan");fs::create_dir(&qd).unwrap();let base=qd.join("base.tif");let arm=qd.join("arm.tif");let normal=qd.join("normal.tif");
    rgb_tiff(&base,&[128,64,192,200,50,20,30,220,90,220,200,60]);rgb_tiff(&arm,&[128,64,160,255,192,20,80,64,255,220,140,96]);rgb_tiff(&normal,&[128,128,255,160,128,250,95,128,250,128,161,250]);
    let assets=vec![texture_asset(&base,json!({"kind":"color","gamut_id":0,"transfer":"srgb"})),texture_asset(&arm,json!({"kind":"data"})),texture_asset(&normal,json!({"kind":"data"}))];
    let probe_path=qd.join("woodland.kimopx");let mut hdr=kimo_core::effects::Frame::new(16,8);
    for px in hdr.d.chunks_exact_mut(4){px.copy_from_slice(&[2.,4.,8.,1.]);}
    let raw_probe=kimo_core::pixels::encode(&hdr).unwrap();fs::write(&probe_path,&raw_probe).unwrap();
    // A visible HDR sample carries only 1/5 of the triangular held shutter.
    // Use a deliberately bright authored fixture so extended CG radiance
    // remains above display white after the exact weighted average, rather
    // than relying on a sharp-holdout HDR witness alone.
    let gain=32.;
    let probe=json!({"file":"woodland.kimopx","bytes":raw_probe.len(),"sha256":sha(&probe_path),"width":16,"height":8,
        "encoding":"scene_linear_rec709_relative_radiance","orientation":"north_minus_world_y","yaw_degrees":37.,"reference_white_nits":100.,"intensity":gain,
        "bake":{"irradiance_width":16,"prefilter_width":32,"levels":4,"brdf_lut_size":16,"samples":64}});
    let mut held=held_plan(&p,&pd);bind_held_texture_bundle(&mut held,&assets,"kimo.native-shot-composite-plan.4");bind_environment_probe(&mut held,&probe,"held_exposure");
    // Same reviewed camera in every tap. Keep the known analytically blocked
    // center receiver at z4 with directional light (-1,0,1): move the small
    // cube to world X=2 rather than legacy moving-camera X=2.5.
    for row in held["frames"].as_array_mut().unwrap(){
        for (j,x) in row["samples"].as_array_mut().unwrap().iter_mut().enumerate(){let wx=[0.,2.,-3.][j];x["camera"]=held_camera(0.);x["node_worlds"]=json!([held_world(wx)]);}
    }
    let no_holdout=held.clone();
    held["schema"]=json!("kimo.native-shot-composite-plan.7");held["plate_holdout_policy"]=json!("foreground_camera_axis_z_binary_v1");
    for (i,row) in rows.iter().enumerate(){
        let path=qd.join(format!("holdout-{i:06}.exr"));
        // Four independent map cases: front left half, exact receiver tie
        // left half (nearer cube still wins), no foreground, far foreground.
        write_foreground_holdout(&path,(32,32),[0,0],|x,_|if i==0&&x<=16{(1.,1.)}else if i==1&&x<=16{(4.,1.)}else if i==3{(10.,1.)}else{(0.,0.)});
        let cam=held["frames"][i]["camera"].clone();held["frames"][i]["holdout"]=holdout_member(&path,row,&cam);
    }
    let h=write_plan(&qd,&held);let before=serde_json::to_vec(&s.project).unwrap();let undo=s.undo.len();let film_before=sha(&film);let plate_before=sha(&plate.join("plate.mov"));
    let reject=|s:&mut Session,bad:Value,name:&str,needle:&str|{
        let bh=write_plan(&qd,&bad);fail(s,&op_request(&plate,&pd,&qd,&bh,&t.p(name)),needle);
    };
    let mut bad=held.clone();bad["schema"]=json!("kimo.native-shot-composite-plan.6");reject(&mut s,bad,"legacy-combination","foreground holdout fields require explicit plan.5");
    let mut bad=held.clone();bad["schema"]=json!("kimo.native-shot-composite-plan.5");reject(&mut s,bad,"old-scalar-combination","scalar opaque materials");
    let mut bad=held.clone();bad.as_object_mut().unwrap().remove("environment_probe");reject(&mut s,bad,"missing-probe","one reviewed environment_probe");
    let mut bad=held.clone();bad.as_object_mut().unwrap().remove("texture_bundle");reject(&mut s,bad,"missing-textures","explicit reviewed TIFF texture assets");
    let mut bad=held.clone();bad["frames"][3].as_object_mut().unwrap().remove("holdout");reject(&mut s,bad,"missing-map","every original picture and handle");
    let mut bad=held.clone();bad["frames"][1]["holdout"]["source_pts"]=json!(123456);reject(&mut s,bad,"map-clock","ordinal, PTS interval");
    let mut bad=held.clone();bad["frames"][2]["samples"][1]["camera"]["eye"][0]=json!(0.125);reject(&mut s,bad,"moving-camera","bit-identical registered camera");
    let mut bad=held.clone();bad["frames"][2]["samples"][2]["camera"]["eye"][0]=json!(-0.0);reject(&mut s,bad,"signed-zero-camera","bit-identical registered camera");
    let mut bad=held.clone();bad["frames"][0]["holdout"]["camera"]["eye"][0]=json!(0.125);reject(&mut s,bad,"map-camera","exact camera binding");
    let mut bad=held.clone();bad["options"]["pixel_grid"]=json!(2);reject(&mut s,bad,"subpixel-mask","pixel_grid=1");
    let mut bad=held.clone();bad["render_sampling"]=json!("sharp");reject(&mut s,bad,"sharp-held-mix","held plate exposure fields");
    let first_map=qd.join("holdout-000000.exr");let original_map=fs::read(&first_map).unwrap();
    let mut changed=original_map.clone();changed[0]^=1;fs::write(&first_map,&changed).unwrap();assert_eq!(write_plan(&qd,&held),h);
    fail(&mut s,&op_request(&plate,&pd,&qd,&h,&t.p("stale-map")),"member content identity mismatch");
    write_foreground_holdout(&first_map,(32,32),[0,0],|_,_|(1.,0.5));let mut bad=held.clone();
    bad["frames"][0]["holdout"]=holdout_member(&first_map,&rows[0],&held["frames"][0]["camera"]);reject(&mut s,bad,"fractional-coverage","binary +0/1 M");
    fs::write(&first_map,&original_map).unwrap();assert_eq!(write_plan(&qd,&held),h);

    let mut sharp_dirs=Vec::new();let mut sharp_receipts=Vec::new();
    for j in 0..3{
        let mut q=held.clone();q["render_sampling"]=json!("sharp");q.as_object_mut().unwrap().remove("exposure");q.as_object_mut().unwrap().remove("plate_temporal_policy");
        for row in q["frames"].as_array_mut().unwrap(){
            let x=row["samples"][j].clone();row["camera"]=x["camera"].clone();row["node_worlds"]=x["node_worlds"].clone();row.as_object_mut().unwrap().remove("samples");
        }
        let world=q["frames"][0]["node_worlds"][0].clone();q["scene"]["nodes"][0]["world"]=world;
        let qh=write_plan(&qd,&q);let dest=t.p(&format!("integrated-sharp-{j}"));let r=call(&mut s,"render_native_shot_composite_return",op_request(&plate,&pd,&qd,&qh,&dest));
        assert_eq!(r["decoded_foreground_holdout_count"],4);let immutable=r["prepared_texture_mip_bytes"].as_u64().unwrap()+r["environment"]["retained_bytes"].as_u64().unwrap();
        assert_eq!(r["stage_workspace"]["mandatory_integrated_holdout_render_bytes"],immutable+32*32*32);
        assert_eq!(r["environment"]["prepared_environment_probe_count"],1);assert_eq!(r["environment"]["prepared_texture_set_count"],1);
        let receipt:Value=serde_json::from_slice(&fs::read(dest.join("native-composite-receipt.json")).unwrap()).unwrap();assert_eq!(receipt["schema"],"kimo.native-shot-composite-receipt.7");
        sharp_receipts.push(receipt);sharp_dirs.push(dest);
    }
    let nqh=write_plan(&qd,&no_holdout);let no_map_dest=t.p("plan6-held-control");call(&mut s,"render_native_shot_composite_return",op_request(&plate,&pd,&qd,&nqh,&no_map_dest));
    let no_map_receipt:Value=serde_json::from_slice(&fs::read(no_map_dest.join("native-composite-receipt.json")).unwrap()).unwrap();assert_eq!(no_map_receipt["schema"],"kimo.native-shot-composite-receipt.6");
    assert_eq!(write_plan(&qd,&held),h);let dest=t.p("integrated-held-return");let result=call(&mut s,"render_native_shot_composite_return",op_request(&plate,&pd,&qd,&h,&dest));
    assert_eq!(result["native_returned_frames"],4);assert_eq!(result["record_frames"],2);assert_eq!(result["decoded_foreground_holdout_count"],4);
    assert_eq!(result["environment"]["prepared_environment_probe_count"],1);assert_eq!(result["environment"]["prepared_texture_set_count"],1);
    let immutable=result["prepared_texture_mip_bytes"].as_u64().unwrap()+result["environment"]["retained_bytes"].as_u64().unwrap();
    assert_eq!(result["stage_workspace"]["mandatory_integrated_holdout_render_bytes"],immutable+32*32*73);
    assert_eq!(result["stage_workspace"]["foreground_holdout_resident_bytes_per_picture"],16*32*32);
    assert_eq!(result["stage_workspace"]["integrated_source_copy_verify_workspace_bytes"],(2<<20)+(64<<10));
    assert_eq!(result["stage_workspace"]["integrated_linear_encode_live_admission_bytes"],32*32*(3+32)+16);
    assert_eq!(result["stage_workspace"]["integrated_return_readback_raw_queue_header_admission_bytes"],result["stage_workspace"]["readback_eviction_headroom_bytes"]);
    assert_eq!(result["stage_workspace"]["integrated_writer_and_readback_disjoint_headroom_estimate_bytes"],
        result["stage_workspace"]["writer_eviction_headroom_bytes"].as_u64().unwrap().max(result["stage_workspace"]["readback_eviction_headroom_bytes"].as_u64().unwrap()));
    assert!(result["stage_workspace"]["mandatory_mips_probe_and_native_frame_workspace_bytes"].as_u64().unwrap()
        >=immutable+32*32*16+result["stage_workspace"]["integrated_writer_and_readback_disjoint_headroom_estimate_bytes"].as_u64().unwrap());
    let receipt:Value=serde_json::from_slice(&fs::read(dest.join("native-composite-receipt.json")).unwrap()).unwrap();
    assert_eq!(receipt["schema"],"kimo.native-shot-composite-receipt.7");assert_eq!(receipt["decoded_foreground_holdout_count"],4);
    let manifest:Value=serde_json::from_slice(&fs::read(dest.join("return-manifest.json")).unwrap()).unwrap();assert_eq!(manifest["schema"],"kimo.native-shot-return.1");
    let raw=decode(&plate.join("plate.mov"),"yuv444p");let fb=32*32*3;let center=16*32+16;let mut hidden=0u64;let mut typed=0u64;let mut signed=0usize;let mut hdr_witness=0usize;
    let irradiance=[2.*std::f64::consts::PI,4.*std::f64::consts::PI,8.*std::f64::consts::PI].map(|v|v*gain);
    for (i,row) in rows.iter().enumerate(){
        let f=row["plate_frame"].as_i64().unwrap();let name=format!("frame-{f:06}.exr");
        let actual=read_held_exr(&dest.join(&name));let no_map=read_held_exr(&no_map_dest.join(&name));let controls:Vec<_>=sharp_dirs.iter().map(|d|read_held_exr(&d.join(&name))).collect();
        let pm=oracle(&raw[i*fb..(i+1)*fb],8,center);
        let frame_receipt=&receipt["frames"][i];let reviewed=&held["frames"][i]["holdout"];
        assert_eq!(frame_receipt["reviewed_foreground_holdout"],*reviewed);
        assert_eq!(sha(&dest.join(reviewed["file"].as_str().unwrap())),reviewed["sha256"]);
        assert_eq!(frame_receipt["linear_plate_sample_sha256"],no_map_receipt["frames"][i]["linear_plate_sample_sha256"]);
        let temporal=&frame_receipt["held_plate_exposure"];assert_eq!(temporal["held_foreground_map_sha256"],reviewed["sha256"]);assert_eq!(temporal["held_foreground_camera"],reviewed["camera"]);
        let taps=temporal["samples"].as_array().unwrap();assert_eq!(taps.len(),3);let work=taps.iter().map(|x|x["stats"]["traversal_work"].as_u64().unwrap()).sum::<u64>();assert_eq!(temporal["cumulative_traversal_work"],work);
        for (j,tap) in taps.iter().enumerate(){
            let st=&tap["stats"];assert_eq!(st,&sharp_receipts[j]["frames"][i]["stats"]);assert!(st.get("parallel_execution").is_none());
            assert_eq!(st["environment_shaded_subsamples"],st["beauty"]["covered_subsamples"]);typed+=st["beauty"]["textured_subsamples"].as_u64().unwrap();
            hidden+=st["plate_holdout"]["suppressed_cg_subsamples"].as_u64().unwrap()+st["plate_holdout"]["suppressed_receiver_subsamples"].as_u64().unwrap();
        }
        for (k,got) in actual.iter().enumerate(){
            let original=oracle(&raw[i*fb..(i+1)*fb],8,k);
            for j in 0..4{
                let a=controls[0][k][j];let b=controls[1][k][j];let c=controls[2][k][j];
                let want=if a.to_bits()==b.to_bits()&&b.to_bits()==c.to_bits(){a}else{((f64::from(a)+3.*f64::from(b)+f64::from(c))/5.)as f32};
                assert_eq!(got[j].to_bits(),want.to_bits(),"integrated weighted float ordinal {i} pixel {k} channel {j}");
                if i==0&&k%32<=16{assert!((got[j]-original[j]).abs()<2e-6);}
                if i>=2||k%32>16{assert_eq!(got[j].to_bits(),no_map[k][j].to_bits());}
                if j<3&&got[j]<0.{signed+=1;}if j<3&&got[j]>1.&&i>=2{hdr_witness+=1;}
            }
            assert_eq!(got[3],1.);
        }
        if i==0{for j in 0..3{assert!((actual[center][j]-pm[j]).abs()<2e-6);}}
        if i==1{
            assert!((0..3).any(|j|(controls[0][center][j]-pm[j]).abs()>0.01)); // nearer CG survives receiver tie
            for j in 0..3{
                assert!((controls[1][center][j]-pm[j]).abs()<2e-6);assert!((controls[2][center][j]-pm[j]).abs()<2e-6);
                let ratio=irradiance[j]/(irradiance[j]+3.);
                let expected=3./5.*f64::from(pm[j])*(1.-ratio);
                assert!((f64::from(actual[center][j])-f64::from(no_map[center][j])-expected).abs()<4e-6,"receiver tie must suppress direct shadow with probe fill");
            }
        }
    }
    eprintln!("integrated native nontrivial witnesses: hidden={hidden} typed={typed} signed={signed} hdr_over_white={hdr_witness}");
    assert!(hidden>0&&typed>0&&signed>0&&hdr_witness>0,
        "integrated native nontrivial witnesses: hidden={hidden} typed={typed} signed={signed} hdr_over_white={hdr_witness}");
    let record=t.p("integrated-record");let rr=call(&mut s,"ingest_native_shot_return",json!({"plate_directory":plate,"plate_manifest_sha256":pd,"return_directory":dest,"return_manifest_sha256":result["return_manifest_sha256"],"output_dir":record,"max_output_mib":16}));
    assert_eq!(rr["native_returned_frames"],4);assert_eq!(rr["record_frames"],2);
    let map:Value=serde_json::from_slice(&fs::read(record.join("return-map.json")).unwrap()).unwrap();assert_eq!(map["record_frame_map"],p["record_frame_map"]);
    // A native Plan7 output itself contains every exact reviewed member for
    // a portable rerender without the pre-render authoring directory.
    let portable=t.p("integrated-portable");let replay=call(&mut s,"render_native_shot_composite_return",op_request(&plate,&pd,&dest,&h,&portable));assert_eq!(replay["decoded_foreground_holdout_count"],4);
    for row in rows{
        let f=row["plate_frame"].as_i64().unwrap();let name=format!("frame-{f:06}.exr");
        let expected=read_held_exr(&dest.join(&name));let rerender=read_held_exr(&portable.join(&name));let actual=kimo_core::pixels::read(record.join(format!("media/frame-{f:06}.kimopx")).to_str().unwrap()).unwrap();
        assert!(actual.d.iter().zip(expected.iter().flatten()).all(|(a,b)|a.to_bits()==b.to_bits()));
        assert!(rerender.iter().zip(&expected).all(|(a,b)|a.map(f32::to_bits)==b.map(f32::to_bits)));
    }
    assert_eq!(serde_json::to_vec(&s.project).unwrap(),before);assert_eq!(s.undo.len(),undo);assert_eq!(sha(&film),film_before);assert_eq!(sha(&plate.join("plate.mov")),plate_before);
    assert!(fs::read_dir(&t.0).unwrap().all(|e|!e.unwrap().file_name().to_string_lossy().starts_with(".kimo-conform-")));
}

// Known, caller-reviewed optical metadata on a verified marked CFR turnover.
// The source itself was not camera-solved. Independent rectangle projection
// and disjoint directional shadow footprint give exact analytic coverage,
// not a comparison against another implementation of CameraRays.
fn offaxis_sharp(p:&Value,pd:&str,cx:f64,cy:f64)->Value{
    let mut q=plan(p,pd);
    q["schema"]=json!("kimo.native-shot-composite-plan.8");
    q["camera_registration"]=json!("reviewed_zero_distortion_offaxis_pinhole_v1");
    let c=json!({"eye":[0.,0.,0.],"pan":0.,"tilt":0.,"roll":0.,"sensor_height":1.,"focal_length":0.75,"near":0.1});
    let v=|x:f64,y:f64|json!({"position":[x,y,0.],"normal":[0,0,-1],"uv":[0,0],"tangent":[1,0,0,-1]});
    q["scene"]["sources"]=json!([{"kind":"stream","stream":{"vertices":[v(-0.5625,-0.3125),v(0.1875,-0.3125),v(0.1875,0.4375),v(-0.5625,0.4375)],"indices":[[0,2,1],[0,3,2]]}}]);
    q["scene"]["nodes"][0]["world"]=held_world(0.);
    q["scene"]["camera"]=c.clone();
    let e=3.*2f64.sqrt();
    q["scene"]["lights"]=json!([{"kind":"directional","travel_direction":[1,0,1],"radiance":[e,e,e]}]);
    q["options"]=json!({"receiver":{"center":[0,0,4],"normal":[0,0,-1],"u_axis":[1,0,0],"half_size":[4,4]},"ambient_irradiance":[1,1,1],"pixel_grid":1});
    for frame in q["frames"].as_array_mut().unwrap(){
        frame["camera"]=c.clone();
        frame.as_object_mut().unwrap().remove("node_worlds");
    }
    let rows:Vec<_>=p["plate_frames"].as_array().unwrap().iter().map(|r|json!({
        "plate_index":r["plate_index"],"plate_frame":r["plate_frame"],"source_ordinal":r["source_ordinal"],
        "source_pts":r["source_pts"],"source_interval_end_pts":r["source_interval_end_pts"],
        "source_decoded_sha256":r["decoded_sha256"],"camera":c
    })).collect();
    q["reviewed_camera_packet"]=json!({"schema":"kimo.reviewed-native-pinhole.1","provenance":"caller_reviewed",
        "plate_manifest_sha256":pd,"plate_movie_sha256":p["output_sha256"],"source_original_sha256":p["original_sha256"],
        "plate_rate":p["plate_rate"],"source_time_base":p["source_time_base"],
        "gate":{"width":32,"height":32,"focal_px":24.,"cx_px":cx,"cy_px":cy,
            "coordinate_convention":"origin_zero_edges_centers_half","k1":0.,"k2":0.,"p1":0.,"p2":0.},"rows":rows});
    q
}
#[test]
fn reviewed_offaxis_native_sharp_preserves_ordinal_identity_and_analytic_coverage(){
    let t=Temp::new();let mut s=Session::new();let film=t.p("reviewed-optical-source.mov");
    let (num,den)=(24000,1001);let fps=num as f64/den as f64;
    // Distinct per-pixel chroma coordinates and changing ordinal luma.
    // A source warp, transposition, shifted sample or wrong ordinal cannot
    // satisfy the independent full-raster RGB oracle by uniformity.
    let mut marked=Vec::with_capacity(12*32*32*3);
    for i in 0..12u8{
        for y in 0..32u8{for x in 0..32u8{marked.push(16+i*14+((3*u16::from(x)+5*u16::from(y))%45) as u8);}}
        for _ in 0..32{for x in 0..32u8{marked.push(80+x);}}
        for y in 0..32u8{for _ in 0..32{marked.push(150+y);}}
    }
    encode_exact_cfr_source(&film,num,den,&marked);
    call(&mut s,"new_project",json!({"width":32,"height":32,"fps":fps}));
    let a=call(&mut s,"import_media",json!({"path":film}))["asset_id"].clone();
    call(&mut s,"pin_original_media",json!({"asset_ids":[a]}));let tr=call(&mut s,"add_track",json!({}))["track_id"].clone();
    let c=call(&mut s,"add_clip",json!({"track_id":tr,"source_type":"media","asset_id":a,"start":0.,"in_point":3./fps,"duration":2./fps}))["clip_id"].clone();
    let plate=t.p("plate");let out=call(&mut s,"export_native_shot_plate",json!({"clip_id":c,"output_dir":plate,"handle_frames_before":1,"handle_frames_after":1,"raw_source_only":true,"max_output_mib":16}));
    let pd=out["manifest_sha256"].as_str().unwrap().to_owned();let p:Value=serde_json::from_slice(&fs::read(plate.join("plate-map.json")).unwrap()).unwrap();
    let rows=p["plate_frames"].as_array().unwrap();assert_eq!(rows.len(),4);assert_eq!(rows[0]["source_ordinal"],2);assert_eq!(rows[0]["plate_index"],0);
    let raw=decode(&plate.join("plate.mov"),"yuv444p");let fb=32*32*3;assert_eq!(raw.as_slice(),&marked[2*fb..6*fb]);
    let before=serde_json::to_vec(&s.project).unwrap();let undo=s.undo.len();let source_sha=sha(&film);let mov_sha=sha(&plate.join("plate.mov"));
    let qd=t.p("reviewed-plan");fs::create_dir(&qd).unwrap();
    let q=offaxis_sharp(&p,&pd,10.125,18.625);
    // Exact structural/provenance refusals. Each plan is individually reviewed
    // by its new SHA; none may silently become the centered legacy path.
    let reject=|s:&mut Session,name:&str,bad:&Value,err:&str|{
        let hash=write_plan(&qd,bad);fail(s,&op_request(&plate,&pd,&qd,&hash,&t.p(name)),err);
    };
    let mut bad=q.clone();bad.as_object_mut().unwrap().remove("reviewed_camera_packet");reject(&mut s,"missing",&bad,"requires complete reviewed_camera_packet");
    let mut bad=q.clone();bad["schema"]=json!("kimo.native-shot-composite-plan.1");bad["camera_registration"]=json!("authored_undistorted_centered_pinhole");reject(&mut s,"legacy",&bad,"legacy native plans do not accept optical gates");
    let mut bad=q.clone();bad["reviewed_camera_packet"]=Value::Null;reject(&mut s,"null-packet",&bad,"invalid native composite plan");
    let mut bad=q.clone();bad["reviewed_camera_packet"]["provenance"]=json!("measured_camera_solve");reject(&mut s,"fake-solve",&bad,"caller provenance");
    let mut bad=q.clone();bad["reviewed_camera_packet"]["solve_id"]=json!("not-a-real-solve");reject(&mut s,"unknown-solve",&bad,"invalid native composite plan");
    let mut bad=q.clone();bad["reviewed_camera_packet"]["source_original_sha256"]=json!("0".repeat(64));reject(&mut s,"stale-source",&bad,"source identity");
    let mut bad=q.clone();bad["reviewed_camera_packet"]["plate_movie_sha256"]=json!("0".repeat(64));reject(&mut s,"stale-mov",&bad,"source identity");
    let mut bad=q.clone();bad["reviewed_camera_packet"]["plate_manifest_sha256"]=json!("0".repeat(64));reject(&mut s,"stale-map",&bad,"source identity");
    let mut bad=q.clone();bad["reviewed_camera_packet"]["plate_rate"]=json!({"num":48000,"den":2002});reject(&mut s,"clock",&bad,"exact rational clock");
    let mut bad=q.clone();bad["reviewed_camera_packet"]["source_time_base"]["den"]=json!(123);reject(&mut s,"timebase",&bad,"exact rational clock");
    let mut bad=q.clone();bad["reviewed_camera_packet"]["rows"].as_array_mut().unwrap().pop();reject(&mut s,"missing-handle",&bad,"every ordered original picture and handle");
    let mut bad=q.clone();let row=bad["reviewed_camera_packet"]["rows"][0].clone();bad["reviewed_camera_packet"]["rows"][1]=row;reject(&mut s,"duplicate-row",&bad,"ordinal, PTS interval");
    for (field,val) in [("plate_index",json!(99)),("source_ordinal",json!(0)),("source_pts",json!(0)),("source_interval_end_pts",json!(0)),("source_decoded_sha256",json!("0".repeat(64)))]{
        let mut bad=q.clone();bad["reviewed_camera_packet"]["rows"][0][field]=val;reject(&mut s,&format!("stale-{field}"),&bad,"ordinal, PTS interval");
    }
    let mut bad=q.clone();bad["reviewed_camera_packet"]["rows"][0]["camera"]["eye"][0]=json!(-0.0);reject(&mut s,"pose-signed-zero",&bad,"exact camera alias");
    let mut bad=q.clone();bad["scene"]["camera"]["eye"][0]=json!(-0.0);reject(&mut s,"scene-signed-zero",&bad,"base scene camera");
    for (field,val) in [("width",json!(31)),("height",json!(33)),("focal_px",json!(0)),("cx_px",json!(-0.125)),("cy_px",json!(32.125))]{
        let mut bad=q.clone();bad["reviewed_camera_packet"]["gate"][field]=val;reject(&mut s,&format!("bad-gate-{field}"),&bad,"bounded plate raster");
    }
    let mut bad=q.clone();bad["reviewed_camera_packet"]["gate"]["focal_px"]=json!(25.);reject(&mut s,"focal-alias",&bad,"Camera focal alias");
    for (field,val) in [("k1",json!(-0.0)),("k2",json!(0.001)),("p1",json!(0.001)),("p2",json!(0.001))]{
        let mut bad=q.clone();bad["reviewed_camera_packet"]["gate"][field]=val;reject(&mut s,&format!("distortion-{field}"),&bad,"positive-zero distortion");
    }
    let mut bad=q.clone();bad["reviewed_camera_packet"]["gate"]["coordinate_convention"]=json!("center_origin_index_zero");reject(&mut s,"pixel-origin",&bad,"invalid native composite plan");
    let mut bad=q.clone();bad["options"]["pixel_grid"]=json!(2);reject(&mut s,"multisample",&bad,"sharp scalar pixel_grid=1");
    let mut bad=q.clone();bad["plate_temporal_policy"]=json!("held_observed_picture");reject(&mut s,"temporal",&bad,"held plate exposure fields");
    let mut bad=q.clone();bad["texture_bundle"]=json!([]);reject(&mut s,"textures",&bad,"scalar opaque materials");
    let mut bad=q.clone();bad["plate_holdout_policy"]=json!("foreground_camera_axis_z_binary_v1");reject(&mut s,"holdout",&bad,"foreground holdout fields");
    let mut bad=q.clone();bad["render_sampling"]=json!("sharp");reject(&mut s,"environment",&bad,"environment_probe/render_sampling");

    let qh=write_plan(&qd,&q);
    let dest=t.p("offaxis-native");let made=call(&mut s,"render_native_shot_composite_return",op_request(&plate,&pd,&qd,&qh,&dest));
    assert_eq!(made["native_returned_frames"],4);assert_eq!(made["record_frames"],2);
    let receipt:Value=serde_json::from_slice(&fs::read(dest.join("native-composite-receipt.json")).unwrap()).unwrap();
    assert_eq!(receipt["schema"],"kimo.native-shot-composite-receipt.8");assert_eq!(receipt["camera_packet_provenance"],"caller_reviewed");
    assert_eq!(receipt["source_original_sha256"],source_sha);assert_eq!(receipt["reviewed_optical_gate"],q["reviewed_camera_packet"]["gate"]);
    assert_eq!(receipt["reviewed_camera_packet_sha256"],made["reviewed_camera_packet_sha256"]);
    assert_eq!(made["reviewed_camera_packet_sha256"].as_str().unwrap().len(),64);
    // Same known exact focal ratio, centered control in new profile and old
    // profile. This is an exact representable ratio (24/32), not an assertion
    // that every reviewed focal rounds through the old normalized multiply.
    let cent=offaxis_sharp(&p,&pd,16.,16.);let ch=write_plan(&qd,&cent);
    let centered=t.p("centered-reviewed");call(&mut s,"render_native_shot_composite_return",op_request(&plate,&pd,&qd,&ch,&centered));
    let mut legacy=cent.clone();legacy["schema"]=json!("kimo.native-shot-composite-plan.1");
    legacy["camera_registration"]=json!("authored_undistorted_centered_pinhole");legacy.as_object_mut().unwrap().remove("reviewed_camera_packet");
    let lh=write_plan(&qd,&legacy);let old=t.p("centered-legacy");call(&mut s,"render_native_shot_composite_return",op_request(&plate,&pd,&qd,&lh,&old));
    // Empty geometry control supplies exact scene-linear source bits at every
    // distinct spatial marker. Independently check those values against the
    // actual native raw 444 source, then require exact bits at every untouched
    // output location (including signed source excursions).
    let mut clean=legacy.clone();clean["scene"]["nodes"]=json!([]);
    let sh=write_plan(&qd,&clean);let source=t.p("source-only-native");call(&mut s,"render_native_shot_composite_return",op_request(&plate,&pd,&qd,&sh,&source));

    let inside=|x:f64,y:f64|(-0.5625..=0.1875).contains(&x)&&(-0.3125..=0.4375).contains(&y);
    let mut moved=0;
    for (i,r) in rows.iter().enumerate(){
        let name=format!("frame-{:06}.exr",r["plate_frame"].as_i64().unwrap());
        let a=read_held_exr(&dest.join(&name));let b=read_held_exr(&centered.join(&name));let c=read_held_exr(&old.join(&name));
        assert!(b.iter().zip(&c).all(|(x,y)|x.map(f32::to_bits)==y.map(f32::to_bits)),"legacy centered sample bits changed");
        let base=read_held_exr(&source.join(&name));
        for (at,got) in base.iter().enumerate(){
            let expected=oracle(&raw[i*fb..(i+1)*fb],8,at);
            for j in 0..4{assert!((got[j]-expected[j]).abs()<2e-6,"source conform oracle frame {i} pixel {at} channel {j}");}
        }
        for (pixels,cx,cy,check_stats) in [(&a,10.125,18.625,true),(&b,16.,16.,false)]{
            let mut beauty=0usize;let mut shadow=0usize;
            for y in 0..32 {for x in 0..32{
                let dx=(x as f64+0.5-cx)/24.;let dy=(y as f64+0.5-cy)/24.;
                let fg=inside(2.*dx,2.*dy);
                // Directional travel (+1,0,+1): receiver z=4 ray to
                // caster z=2 intersects world (4dx-2,4dy), not CG's
                // primary ray position. Receiver half extent4 covers both.
                let sh=!fg&&inside(4.*dx-2.,4.*dy);
                let px=pixels[y*32+x];let base=base[y*32+x];
                assert_eq!(px[3].to_bits(),1f32.to_bits());
                if fg{beauty+=1;assert_ne!(px.map(f32::to_bits),base.map(f32::to_bits),"missing CG at {x},{y}");}
                else if sh{shadow+=1;for j in 0..3{assert!((px[j]-base[j]*0.25).abs()<2e-6,"analytic shadow {x},{y} channel{j}");}}
                else{assert_eq!(px.map(f32::to_bits),base.map(f32::to_bits),"unmodified registered source bits changed at {x},{y}");}
            }}
            assert_eq!(beauty,81);assert_eq!(shadow,if check_stats{16}else{20});
            if check_stats{
                let st=&receipt["frames"][i]["stats"];
                assert_eq!(st["beauty"]["covered_pixels"],beauty);assert_eq!(st["receiver"]["changed_pixels"],shadow);
                assert_eq!(st["beauty"]["primary_rays"],1024);
                assert_eq!(st["traversal_work"].as_u64().unwrap(),st["beauty"]["traversal_work"].as_u64().unwrap()+st["receiver"]["traversal_work"].as_u64().unwrap());
                assert!(st.get("parallel_execution").is_none());
            }
        }
        moved+=a.iter().zip(&b).filter(|(x,y)|x.map(f32::to_bits)!=y.map(f32::to_bits)).count();
        assert_eq!(receipt["frames"][i]["source_ordinal"],r["source_ordinal"]);assert_eq!(receipt["frames"][i]["source_decoded_sha256"],r["decoded_sha256"]);
    }
    assert!(moved>100,"center-fitted old camera must differ visibly from off-axis gate");
    let record=t.p("record");let rr=call(&mut s,"ingest_native_shot_return",json!({"plate_directory":plate,"plate_manifest_sha256":pd,"return_directory":dest,"return_manifest_sha256":made["return_manifest_sha256"],"output_dir":record,"max_output_mib":16}));
    assert_eq!(rr["native_returned_frames"],4);assert_eq!(rr["record_frames"],2);
    let map:Value=serde_json::from_slice(&fs::read(record.join("return-map.json")).unwrap()).unwrap();assert_eq!(map["record_frame_map"],p["record_frame_map"]);
    let replay=t.p("portable-replay");let mut fresh=Session::new();
    let replay_result=call(&mut fresh,"render_native_shot_composite_return",op_request(&plate,&pd,&dest,&qh,&replay));
    assert_eq!(replay_result["reviewed_camera_packet_sha256"],made["reviewed_camera_packet_sha256"]);
    for r in rows{
        let name=format!("frame-{:06}.exr",r["plate_frame"].as_i64().unwrap());
        assert!(read_held_exr(&replay.join(&name)).iter().zip(read_held_exr(&dest.join(&name))).all(|(a,b)|a.map(f32::to_bits)==b.map(f32::to_bits)),"fresh-session reviewed gate sample bits");
        let pixels=kimo_core::pixels::read(record.join(format!("media/frame-{:06}.kimopx",r["plate_frame"].as_i64().unwrap())).to_str().unwrap()).unwrap();
        assert!(pixels.d.chunks_exact(4).zip(read_held_exr(&dest.join(&name))).all(|(a,b)|a.iter().zip(b).all(|(x,y)|x.to_bits()==y.to_bits())));
    }
    assert_eq!(sha(&dest.join("scene-plan.json")),qh);assert_eq!(sha(&film),source_sha);assert_eq!(sha(&plate.join("plate.mov")),mov_sha);
    assert_eq!(serde_json::to_vec(&s.project).unwrap(),before);assert_eq!(s.undo.len(),undo);
    // Same size modified native movie with untouched reviewed packet/manifest.
    // Actual byte check must reject the new source before any native output.
    let mov=plate.join("plate.mov");let mut corrupt=fs::read(&mov).unwrap();let last=corrupt.last_mut().unwrap();*last^=1;fs::write(&mov,corrupt).unwrap();
    fail(&mut s,&op_request(&plate,&pd,&dest,&qh,&t.p("tampered-native-movie")),"content identity mismatch while copying");
}
