//! Actual existing after-mux route clock proof. The marked stereo words are
//! original non-musical engineering fixtures, not an encoded success mock.
use kimo_core::commands::{dispatch,Session};
use serde_json::{json,Value};
use std::{path::Path,process::Command};
#[path="support/fixture_temp.rs"]mod fixture_temp;
use fixture_temp::FixtureDir;
const FPS:usize=25;const SR:usize=48_000;const PER:usize=SR/FPS;
const W:usize=512;const H:usize=288;const FRAMES:usize=6;
fn op(s:&mut Session,n:&str,a:Value)->Value{dispatch(s,n,&a).unwrap_or_else(|e|panic!("{n}: {e}"))}
fn id(v:Value,k:&str)->String{v[k].as_str().unwrap().to_owned()}
fn word(i:usize)->[i16;2]{[((i*137+99)%6001)as i32-3000,((i*173+17)%5001)as i32-2500].map(|x|x as i16)}
fn wav(path:&Path){let n=(FRAMES*PER*4) as u32;let mut b=Vec::new();b.extend(b"RIFF");b.extend((36+n).to_le_bytes());b.extend(b"WAVEfmt ");b.extend(16u32.to_le_bytes());b.extend(1u16.to_le_bytes());b.extend(2u16.to_le_bytes());b.extend((SR as u32).to_le_bytes());b.extend((SR as u32*4).to_le_bytes());b.extend(4u16.to_le_bytes());b.extend(16u16.to_le_bytes());b.extend(b"data");b.extend(n.to_le_bytes());for i in 0..FRAMES*PER{for v in word(i){b.extend(v.to_le_bytes());}}std::fs::write(path,b).unwrap();}
fn oracle(first:usize,end:usize)->Vec<u8>{(first..end).flat_map(|i|word(i).into_iter().flat_map(|v|((v as i32)<<8).to_le_bytes()[..3].to_vec())).collect()}
fn setup(d:&FixtureDir)->(Session,String,String,Vec<String>,String){
    let wave=d.as_ref().join("record.wav");wav(&wave);let mut s=Session::new();
    op(&mut s,"project_set",json!({"width":W,"height":H,"fps":FPS,"render_quality":"legacy"}));
    let tr=id(op(&mut s,"add_track",json!({})),"track_id");let mut pic=vec![];
    for f in 0..FRAMES{pic.push(id(op(&mut s,"add_clip",json!({"track_id":tr,"source_type":"solid","color":[0.1+f as f64*0.1,0.25,0.6],"start":f as f64/FPS as f64,"duration":1./FPS as f64})),"clip_id"));}
    let a=id(op(&mut s,"import_media",json!({"path":wave})),"asset_id");op(&mut s,"pin_original_media",json!({"asset_ids":[a]}));
    let sound=id(op(&mut s,"add_audio_clip",json!({"asset_id":a,"start":0,"duration":FRAMES as f64/FPS as f64})),"clip_id");
    (s,a,tr,pic,sound)
}
fn capture(c:&mut Command)->Vec<u8>{let o=c.output().unwrap();assert!(o.status.success(),"{}",String::from_utf8_lossy(&o.stderr));o.stdout}
fn decode(p:&Path,pcm:bool)->(Vec<u8>,Vec<u8>,Value){
    let streams:Value=serde_json::from_slice(&capture(Command::new("ffprobe").args(["-v","error","-count_frames","-show_streams","-of","json"]).arg(p))).unwrap();
    let pix=capture(Command::new("ffmpeg").args(["-nostdin","-v","error","-threads","1","-i"]).arg(p).args(["-map","0:v:0","-f","rawvideo","-pix_fmt","rgba","-threads","1","-"]));
    let mut cmd=Command::new("ffmpeg");cmd.args(["-nostdin","-v","error","-threads","1","-i"]).arg(p).args(["-map","0:a:0"]);
    if pcm{cmd.args(["-c:a","pcm_s24le","-f","s24le","-"]);}else{cmd.args(["-c:a","pcm_f32le","-f","f32le","-"]);}
    let sound=capture(&mut cmd);(pix,sound,streams)
}
fn export(s:&mut Session,d:&FixtureDir,name:&str,format:&str,start:f64,end:f64)->(Vec<u8>,Vec<u8>,Value){
    let path=d.as_ref().join(name);op(s,"export_format",json!({"path":path,"format":format,"start":start,"end":end}));
    let (pix,sound,meta)=decode(&path,format=="mxf_dnxhr");assert_eq!(pix.len(),2*W*H*4,"{meta}");
    let streams=meta["streams"].as_array().unwrap();let video=streams.iter().find(|x|x["codec_type"]=="video").unwrap();let audio=streams.iter().find(|x|x["codec_type"]=="audio").unwrap();
    assert_eq!(video["codec_name"],if format=="mxf_dnxhr"{"dnxhd"}else{"vp9"});
    assert_eq!(audio["codec_name"],if format=="mxf_dnxhr"{"pcm_s24le"}else{"opus"});assert_eq!(audio["sample_rate"],"48000");assert_eq!(audio["channels"],2);
    (pix,sound,meta)
}
#[test]
fn actual_mxf_range_uses_picture_grid_not_same_length_slipped_raw_seconds_and_sparse_tail(){
    if Command::new("ffmpeg").arg("-version").output().is_err(){eprintln!("ffmpeg unavailable: skipped native fixture");return;}
    let d=FixtureDir::new("format-mxf-audio-clock");let(mut s,a,_tr,pic,early)=setup(&d);
    let (aligned,pcm,_)=export(&mut s,&d,"aligned.mxf","mxf_dnxhr",0.04,0.12);
    let (unaligned,got,_)=export(&mut s,&d,"unaligned.mxf","mxf_dnxhr",0.021,0.101);
    let expected=oracle(PER,3*PER);let old_wrong=oracle(1008,4848);
    assert_eq!(old_wrong.len(),expected.len());assert_ne!(old_wrong,expected,"equal duration conceals a real 912-sample source slip");
    assert_eq!(pcm,expected,"actual aligned MXF master source PCM words");assert_eq!(got,expected,"unaligned request must follow the same snapped picture frames");assert_eq!(unaligned,aligned);
    // The same existing MXF surface must also handle sparse late film cues
    // (there is real earlier sound, not just a picture-only placeholder).
    s.resource_limits.memory_bytes=360*1024*1024;
    let first=7200*FPS-2;let start=first as f64/FPS as f64;let end=(first+2)as f64/FPS as f64;
    for f in 0..2{op(&mut s,"move_clip",json!({"clip_id":pic[f+1],"start":(first+f)as f64/FPS as f64}));}
    op(&mut s,"add_audio_clip",json!({"asset_id":a,"start":start,"duration":2./FPS as f64,"in_point":1./FPS as f64}));
    let project=d.as_ref().join("late.kimo");op(&mut s,"save_project",json!({"path":project}));op(&mut s,"load_project",json!({"path":project}));
    let before=serde_json::to_vec(&s.project).unwrap();let(late,sound,_)=export(&mut s,&d,"late.mxf","mxf_dnxhr",start,end);
    assert_eq!(late,aligned);assert_eq!(sound,expected);assert_eq!(before,serde_json::to_vec(&s.project).unwrap());
    // A deliberate unsupported continuous-history processor must still fail
    // closed after picture staging and leave an existing master untouched.
    let path=d.as_ref().join("late.mxf");let old=std::fs::read(&path).unwrap();op(&mut s,"set_audio",json!({"clip_id":early,"compress":true}));
    let e=dispatch(&mut s,"export_format",&json!({"path":path,"format":"mxf_dnxhr","start":start,"end":end,"overwrite":true})).unwrap_err();
    assert!(e.contains("continuous reference mix"),"{e}");assert_eq!(std::fs::read(&path).unwrap(),old);
    assert!(std::fs::read_dir(d.as_ref()).unwrap().all(|x|!x.unwrap().file_name().to_string_lossy().starts_with(".kimo-render-")),"no orphan stage on success/refusal");
}
#[test]
fn actual_webm_after_mux_uses_same_picture_aligned_audio_for_both_profiles(){
    if Command::new("ffmpeg").arg("-version").output().is_err(){return;}
    let d=FixtureDir::new("format-webm-audio-clock");let(mut s,_,_,_,_)=setup(&d);
    for fmt in ["webm_alpha","webm_opus"]{
        let (pic0,a0,_)=export(&mut s,&d,&format!("{fmt}-aligned.webm"),fmt,0.04,0.12);
        let (pic1,a1,_)=export(&mut s,&d,&format!("{fmt}-unaligned.webm"),fmt,0.021,0.101);
        assert_eq!(pic0,pic1);assert!(!a0.is_empty());assert_eq!(a0,a1,"{fmt}: compare actual same-codec output, not lossy PCM to original raw words");
    }
}
