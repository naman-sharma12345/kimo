use kimo_core::{commands::{dispatch,Session}, toolgroups};
use serde_json::{json,Value};
use std::{path::{Path,PathBuf},process::Command};

struct Temp(PathBuf);
impl Drop for Temp { fn drop(&mut self){let _=std::fs::remove_dir_all(&self.0);} }
fn call(s:&mut Session,n:&str,a:Value)->Value { dispatch(s,n,&a).unwrap_or_else(|e|panic!("{n}: {e}")) }
fn clip(s:&mut Session,tr:&Value,asset:&Value,start:f64,duration:f64,in_point:f64)->Value {
    call(s,"add_clip",json!({"track_id":tr,"source_type":"media","asset_id":asset,"start":start,"duration":duration,"in_point":in_point}))["clip_id"].clone()
}
fn ff(args:&[&str])->Vec<u8> {
    let out=Command::new("ffmpeg").args(["-v","error","-nostdin","-threads","1","-filter_threads","1"]).args(args).output().expect("FFmpeg is required");
    assert!(out.status.success(),"{}",String::from_utf8_lossy(&out.stderr));out.stdout
}
fn source_pixels(p:&Path)->Vec<u8>{
    ff(&["-i",p.to_str().unwrap(),"-map","0:v:0","-fps_mode","passthrough","-c:v","rawvideo","-threads","1","-f","rawvideo","-pix_fmt","rgba","-"])
}

#[test]
fn vfr_four_up_trim_monitor_selects_decoded_picture_ordinals_without_editing(){
    let d=std::env::temp_dir().join(format!("kimo-trim-monitor-{}-{}",std::process::id(),std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
    std::fs::create_dir(&d).unwrap(); let _temp=Temp(d.clone());
    let src=d.join("camera.mp4");
    // Uniform but uniquely valued frames; omit native 0.5 s. B-frames
    // ensure packets are not mistaken for presentation order.
    ff(&["-f","lavfi","-i","color=gray:s=64x64:r=10:d=2","-vf","geq=lum='32+N*8':cb=128:cr=128,select='not(eq(n,5))'",
         "-fps_mode","vfr","-c:v","libx264","-x264-params","bframes=2:b-adapt=0:scenecut=0","-g","20","-crf","12","-pix_fmt","yuv420p","-threads","1",src.to_str().unwrap()]);
    let probe=Command::new("ffprobe").args(["-v","error","-select_streams","v:0","-show_entries","stream=has_b_frames","-of","csv=p=0"]).arg(&src).output().unwrap();
    assert!(probe.status.success() && String::from_utf8_lossy(&probe.stdout).trim().parse::<u32>().unwrap()>0,"fixture must have reordered pictures");
    let mut s=Session::new();
    call(&mut s,"project_set",json!({"width":64,"height":64,"fps":10}));
    let a=call(&mut s,"import_media",json!({"path":src}))["asset_id"].clone();
    let tr=call(&mut s,"add_track",json!({}))["track_id"].clone();
    let prev=clip(&mut s,&tr,&a,0.,0.4,0.1);
    let sel=clip(&mut s,&tr,&a,0.4,0.3,0.3);
    let next=clip(&mut s,&tr,&a,0.7,0.3,1.);
    let original=serde_json::to_vec(&s.project).unwrap(); let undo=s.undo.len();
    let image=d.join("four-up.png");
    let report=call(&mut s,"trim_monitor",json!({"clip_id":sel,"path":image,"tile_px":64}));
    assert_eq!(toolgroups::group_of("trim_monitor"),"timeline");
    assert_eq!(&report["edit_validated"],&json!(false)); assert_eq!(report["conformed_export_frame"],false);
    let slots=report["slots"].as_array().unwrap();
    for (i,(id,ordinal)) in [(prev,4),(sel.clone(),3),(sel.clone(),4),(next,9)].into_iter().enumerate() {
        assert_eq!(slots[i]["clip_id"],id);
        assert_eq!(slots[i]["status"],"ready");
        assert_eq!(slots[i]["source_frame"]["ordinal"],ordinal,"slot {i}: {}",slots[i]);
    }
    // Source out sample is timeline 0.6 -> clip-local 0.2 -> requested
    // source 0.5. The missing 0.5 frame is held from 0.4 through <0.6.
    assert!((slots[2]["source_frame"]["requested_seconds"].as_f64().unwrap()-0.5).abs()<1e-9);
    assert!((slots[2]["source_frame"]["pts_seconds"].as_f64().unwrap()-0.4).abs()<1e-9);
    assert!((slots[2]["source_frame"]["interval_end_seconds"].as_f64().unwrap()-0.6).abs()<1e-9);
    let handles=&report["original_handles"];
    assert_eq!((&handles["left_project_frames"],&handles["right_project_frames"]),(&json!(3),&json!(14)));
    assert_eq!((&handles["left_whole_source_frames"],&handles["right_whole_source_frames"]),(&json!(3),&json!(14)));

    // Independently decode every original native frame. The actual PNG
    // must contain precisely the reference image for each selected ordinal,
    // with no proxy/rate/adjacent-keyframe substitution.
    let original_pixels=source_pixels(&src);
    let sheet_pixels=source_pixels(&image);
    assert_eq!(original_pixels.len(),19*64*64*4);
    assert_eq!(sheet_pixels.len(),4*64*64*4);
    for (i,k) in [4,3,4,9].into_iter().enumerate(){
        for row in 0..64 {
            let a=(k*64+row)*64*4;
            let b=(row*4*64+i*64)*4;
            assert_eq!(&sheet_pixels[b..b+64*4],&original_pixels[a..a+64*4],"panel {i}, row {row}");
        }
    }
    let shifted=call(&mut s,"trim_monitor",json!({"clip_id":sel,"slip_frames":2}));
    assert_eq!(shifted["proposed"]["within_picture_extent"],true);
    assert_eq!(shifted["slots"][1]["source_frame"]["ordinal"],4);
    assert_eq!(shifted["slots"][2]["source_frame"]["ordinal"],6);
    let impossible=call(&mut s,"trim_monitor",json!({"clip_id":sel,"slip_frames":-4}));
    assert_eq!(impossible["proposed"]["within_picture_extent"],false);
    assert_eq!(impossible["slots"][1]["status"],"outside_picture");
    assert_eq!(impossible["slots"][2]["status"],"outside_picture");
    assert_eq!(impossible["original_handles"]["left_project_frames"],3);
    assert_eq!(serde_json::to_vec(&s.project).unwrap(),original);
    assert_eq!(s.undo.len(),undo);

    // Explicit errors replace invented native pictures/permissions.
    assert!(dispatch(&mut s,"trim_monitor",&json!({"clip_id":sel,"slip_frames":0.1})).is_err());
    assert!(dispatch(&mut s,"trim_monitor",&json!({"clip_id":sel,"path":image})).is_err());

    let tr2=call(&mut s,"add_track",json!({}))["track_id"].clone();
    let c=clip(&mut s,&tr2,&a,0.2,0.2,0.);
    let gap=call(&mut s,"trim_monitor",json!({"clip_id":c}));
    assert_eq!(gap["slots"][0]["status"],"gap_or_track_edge");
    assert_eq!(gap["slots"][3]["status"],"gap_or_track_edge");
    call(&mut s,"set_speed",json!({"clip_id":c,"speed":2}));
    assert!(dispatch(&mut s,"trim_monitor",&json!({"clip_id":c})).unwrap_err().contains("unsupported"));
}

#[test]
fn monitor_preserves_anamorphic_display_geometry(){
    let d=std::env::temp_dir().join(format!("kimo-trim-sar-{}",std::process::id()));
    std::fs::create_dir(&d).unwrap(); let _temp=Temp(d.clone());
    let src=d.join("anamorphic.mp4");
    ff(&["-f","lavfi","-i","color=white:s=64x64:r=10:d=1","-vf","setsar=2/1",
         "-c:v","libx264","-pix_fmt","yuv420p","-threads","1",src.to_str().unwrap()]);
    let mut s=Session::new();
    call(&mut s,"project_set",json!({"width":64,"height":64,"fps":10}));
    let a=call(&mut s,"import_media",json!({"path":src}))["asset_id"].clone();
    let tr=call(&mut s,"add_track",json!({}))["track_id"].clone();
    let id=clip(&mut s,&tr,&a,0.,0.2,0.);
    let image=d.join("sheet.png");
    call(&mut s,"trim_monitor",json!({"clip_id":id,"path":image,"tile_px":64}));
    let px=source_pixels(&image);
    let luma=|x,y| px[(y*256+x)*4] as u8;
    // 64x64 coded frame is 2:1 displayed: 64x32 content with 16px bars
    // above and below. A forced square raster would fill the entire cell.
    assert_eq!(luma(96usize,8usize),0);
    assert!(luma(96,32)>240);
    assert_eq!(luma(96,56),0);
}
