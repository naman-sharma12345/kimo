//! The editor's own picture and PCM are compared before/after the one
//! public detach command, not a separate mock pipeline.
use kimo_core::{audio,commands::{dispatch,Session},render,model::{Source,TimeMode}};
use serde_json::{json,Value};
use std::path::{Path,PathBuf};

fn op(s:&mut Session,n:&str,a:Value)->Value{dispatch(s,n,&a).unwrap_or_else(|e|panic!("{n}: {e}"))}
struct Temp(PathBuf);
impl Temp{fn new()->Self{let p=std::env::temp_dir().join(format!("kimo-detach-{}-{}",std::process::id(),std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));std::fs::create_dir(&p).unwrap();Self(p)}}
impl Drop for Temp{fn drop(&mut self){let _=std::fs::remove_dir_all(&self.0);}}
fn fixture(p:&Path,sound:bool){
    let mut ff=std::process::Command::new("ffmpeg");
    ff.args(["-v","error","-y","-f","lavfi","-i","testsrc2=size=32x16:rate=25:duration=3"]);
    if sound{ff.args(["-f","lavfi","-i","aevalsrc=.045*sin(2*PI*(133*t+37*t*t))|.02*cos(2*PI*(251*t+23*t*t)):s=48000:d=3","-c:a","pcm_s16le","-shortest"]);}
    ff.args(["-c:v","ffv1","-threads","1"]).arg(p);assert!(ff.status().unwrap().success());
}
fn setup(path:&Path,source:f64)->(Session,String,String,String){
    let mut s=Session::new();op(&mut s,"project_set",json!({"width":32,"height":16,"fps":25}));
    let a=op(&mut s,"import_media",json!({"path":path}))["asset_id"].as_str().unwrap().to_owned();
    let t=op(&mut s,"add_track",json!({"name":"Camera"}))["track_id"].as_str().unwrap().to_owned();
    let c=op(&mut s,"add_clip",json!({"track_id":t,"source_type":"media","asset_id":a,"start":0.4,"duration":0.8,"in_point":source}))["clip_id"].as_str().unwrap().to_owned();
    (s,a,t,c)
}
fn pictures(s:&Session)->Vec<Vec<f32>>{
    [0.48,0.76,1.04].into_iter().map(|t|{
        let mut cache=render::Cache::new();render::prepare_range(&s.project,&mut cache,t,t).unwrap();
        render::render_frame(&s.project,t,&cache).unwrap().d
    }).collect()
}
fn pcm(s:&Session)->(Vec<f32>,Vec<f32>){
    (audio::mix(&s.project),audio::mix_strict(&s.project).unwrap())
}
fn rejected(s:&mut Session,params:Value,why:&str){
    let before=serde_json::to_vec(&s.project).unwrap();let n=s.undo.len();
    let err=dispatch(s,"detach_audio",&params).unwrap_err();
    assert!(err.contains(why),"{err}");
    assert_eq!(serde_json::to_vec(&s.project).unwrap(),before);
    assert_eq!(s.undo.len(),n);
}
#[test]
fn independent_sound_retains_pcm_j_cut_fades_and_picture_across_reopen(){
    if std::process::Command::new("ffmpeg").arg("-version").output().is_err(){eprintln!("ffmpeg unavailable: skipped");return;}
    let d=Temp::new();let p=d.0.join("camera.mkv");fixture(&p,true);
    let (mut s,a,t,c)=setup(&p,0.8);
    op(&mut s,"set_audio",json!({"clip_id":c,"volume":0.65,"fade_in":0.1,"fade_out":0.1,"fade_curve":"equal_power","highpass":100.0}));
    op(&mut s,"set_audio_volume_key",json!({"clip_id":c,"time":0.4,"value":0.4}));
    op(&mut s,"set_audio_pan_key",json!({"clip_id":c,"time":0.4,"value":-0.3}));
    op(&mut s,"set_split_edit",json!({"clip_id":c,"kind":"j","seconds":0.2}));
    let n=s.undo.len();let orig_audio=serde_json::to_value(&s.project.find_clip(&c).unwrap().audio).unwrap();
    let want=pcm(&s);assert!(want.1.iter().any(|v|v.abs()>0.001));
    let pics=pictures(&s);
    let r=op(&mut s,"detach_audio",json!({"clip_id":c}));
    let sound=r["audio_clip_id"].as_str().unwrap().to_owned();
    assert_eq!(r["source_asset_id"],a);assert_eq!(r["group_id"],Value::Null);
    assert_eq!(s.undo.len(),n+1);assert_eq!(s.project.tracks.len(),2);
    assert_eq!(s.project.tracks[0].id,t);assert_eq!(s.project.tracks[1].id,r["audio_track_id"].as_str().unwrap());
    let detached=s.project.find_clip(&sound).unwrap();
    assert!(matches!(&detached.source,Source::Media{asset} if asset==&a));
    assert_eq!(serde_json::to_value(&detached.audio).unwrap(),orig_audio);
    assert!(s.project.find_clip(&c).unwrap().audio.mute);
    assert_eq!(pcm(&s),want);assert_eq!(pictures(&s),pics);
    op(&mut s,"undo",json!({}));assert_eq!(s.project.tracks.len(),1);assert_eq!(pcm(&s),want);
    op(&mut s,"redo",json!({}));assert_eq!(pcm(&s),want);
    let save=d.0.join("edit.kimo");op(&mut s,"save_project",json!({"path":save}));
    let mut fresh=Session::new();op(&mut fresh,"load_project",json!({"path":save}));
    assert_eq!(pcm(&fresh),want);assert_eq!(pictures(&fresh),pics);
    op(&mut fresh,"move_clip",json!({"clip_id":sound,"start":0.6}));
    assert_ne!(audio::mix_strict(&fresh.project).unwrap(),want.1);
    assert_eq!(pictures(&fresh),pics);assert_eq!(fresh.project.find_clip(&c).unwrap().start,0.4);
}
#[test]
fn linked_detach_moves_native_frame_sample_group_and_preserves_same_clock(){
    if std::process::Command::new("ffmpeg").arg("-version").output().is_err(){eprintln!("ffmpeg unavailable: skipped");return;}
    let d=Temp::new();let p=d.0.join("camera.mkv");fixture(&p,true);
    let (mut s,_,t,c)=setup(&p,0.);
    // Solo wins over mute; a new dedicated soundtrack must inherit both
    // flags and cannot change any other track's audible state.
    op(&mut s,"set_track",json!({"track_id":t,"muted":true,"solo":true}));
    let want=pcm(&s);assert!(want.1.iter().any(|v|v.abs()>0.001));
    let n=s.undo.len();let r=op(&mut s,"detach_audio",json!({"clip_id":c,"linked":true}));
    let sound=r["audio_clip_id"].as_str().unwrap();let group=r["group_id"].as_str().unwrap();
    assert_eq!(s.undo.len(),n+1);assert!(s.project.tracks[1].muted&&s.project.tracks[1].solo);
    assert_eq!(pcm(&s),want);
    op(&mut s,"edit_linked_av",json!({"group_id":group,"kind":"move","delta_frames":2}));
    assert!((s.project.find_clip(&c).unwrap().start-0.48).abs()<1e-10);
    assert!((s.project.find_clip(sound).unwrap().start-0.48).abs()<1e-10);
    let moved=audio::mix_strict(&s.project).unwrap();let pad=2*3840;
    assert_eq!(moved.len(),want.1.len()+pad);
    assert!(moved[..pad].iter().all(|&v|v==0.));
    assert_eq!(moved[pad..],want.1);
}
#[test]
fn unsupported_routes_and_bad_link_are_transactional(){
    if std::process::Command::new("ffmpeg").arg("-version").output().is_err(){eprintln!("ffmpeg unavailable: skipped");return;}
    let d=Temp::new();let p=d.0.join("camera.mkv");fixture(&p,true);
    let (mut s,a,t,c)=setup(&p,0.4);
    rejected(&mut s,json!({"clip_id":c,"linked":true}),"source-in zero");
    op(&mut s,"set_track_mix",json!({"track_id":t,"gain_db":-2.}));
    rejected(&mut s,json!({"clip_id":c}),"non-neutral mixer");
    op(&mut s,"set_track_mix",json!({"track_id":t,"gain_db":0.}));
    op(&mut s,"set_track",json!({"track_id":t,"locked":true}));
    rejected(&mut s,json!({"clip_id":c}),"locked");
    op(&mut s,"set_track",json!({"track_id":t,"locked":false}));
    let other=op(&mut s,"add_audio_clip",json!({"asset_id":a,"track_id":t,"start":0.6,"duration":0.4}))["clip_id"].as_str().unwrap().to_owned();
    rejected(&mut s,json!({"clip_id":c}),"overlapping");
    op(&mut s,"set_audio",json!({"clip_id":other,"mute":true}));
    op(&mut s,"set_time_mode",json!({"clip_id":c,"mode":"freeze","at":0.2}));
    rejected(&mut s,json!({"clip_id":c}),"held frame");
    op(&mut s,"set_time_mode",json!({"clip_id":c,"mode":"normal"}));
    op(&mut s,"set_audio",json!({"clip_id":c,"mute":true}));
    rejected(&mut s,json!({"clip_id":c}),"already muted");
    let silent=d.0.join("silent.mkv");fixture(&silent,false);
    let (mut s,_,_,c)=setup(&silent,0.);
    rejected(&mut s,json!({"clip_id":c}),"no audio stream");
}
#[test]
fn independent_legacy_reverse_and_exact_profile_refusal(){
    if std::process::Command::new("ffmpeg").arg("-version").output().is_err(){eprintln!("ffmpeg unavailable: skipped");return;}
    let d=Temp::new();let p=d.0.join("camera.mkv");fixture(&p,true);
    let (mut s,_,_,c)=setup(&p,0.4);
    op(&mut s,"set_time_mode",json!({"clip_id":c,"mode":"reverse","picture_clock":"half_open"}));
    rejected(&mut s,json!({"clip_id":c}),"half-open reverse");
    op(&mut s,"set_time_mode",json!({"clip_id":c,"mode":"reverse","picture_clock":"legacy"}));
    let want=pcm(&s);assert!(want.1.iter().any(|v|v.abs()>0.001));
    let pics=pictures(&s);let r=op(&mut s,"detach_audio",json!({"clip_id":c}));
    let sound=s.project.find_clip(r["audio_clip_id"].as_str().unwrap()).unwrap();
    assert!(matches!(sound.time_mode,TimeMode::Reverse));
    assert!(sound.reverse_picture.is_none());
    assert!(s.project.find_clip(&c).unwrap().reverse_picture.is_none());
    assert_eq!(pcm(&s),want);assert_eq!(pictures(&s),pics);
}
