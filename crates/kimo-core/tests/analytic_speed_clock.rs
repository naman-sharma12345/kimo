use kimo_core::{audio,commands::{dispatch,Session},render};
use serde_json::{json,Value};
fn call(s:&mut Session,k:&str,a:Value)->Value{dispatch(s,k,&a).unwrap_or_else(|e|panic!("{k}: {e}"))}
fn source(i:usize)->[i16;2]{[(i%2048)as i16-1024,((i*3)%4000)as i16-2000]}
fn integral(t:f64)->f64{0.25*t.min(0.3125)+0.75*(t.min(0.75)-0.3125).max(0.)+0.5*(t-1.).max(0.)}
fn speed(t:f64)->f64{if t<0.3125{0.25}else if t<0.75{0.75}else if t<1.{0.}else{0.5}}
fn frame(s:&Session,t:f64)->Vec<f32>{let mut c=render::Cache::new();render::prepare_at(&s.project,&mut c,Some(t)).unwrap();render::render_frame(&s.project,t,&c).unwrap().d}
#[test]fn v2_picture_audio_exact_split_and_fail_closed(){
    let dir=std::env::temp_dir().join(format!("kimo-analytic-clock-{}",std::process::id()));std::fs::create_dir_all(&dir).unwrap();
    let wav=dir.join("source.wav");let media=dir.join("source.mkv");let n=96000usize;let bytes=(n*4)as u32;
    let mut b=Vec::new();b.extend(b"RIFF");b.extend((36+bytes).to_le_bytes());b.extend(b"WAVEfmt ");b.extend(16u32.to_le_bytes());b.extend(1u16.to_le_bytes());b.extend(2u16.to_le_bytes());b.extend(48000u32.to_le_bytes());b.extend(192000u32.to_le_bytes());b.extend(4u16.to_le_bytes());b.extend(16u16.to_le_bytes());b.extend(b"data");b.extend(bytes.to_le_bytes());for i in 0..n{for v in source(i){b.extend(v.to_le_bytes())}}std::fs::write(&wav,b).unwrap();
    assert!(std::process::Command::new("ffmpeg").args(["-v","error","-y","-f","lavfi","-i","nullsrc=s=32x16:r=24:d=2,format=rgb24,geq=r='4*N':g='3*N+5':b='200-3*N'","-i",wav.to_str().unwrap(),"-c:v","ffv1","-pix_fmt","bgr0","-c:a","pcm_s16le","-shortest",media.to_str().unwrap()]).status().unwrap().success());
    let mut s=Session::new();call(&mut s,"project_set",json!({"width":32,"height":16,"fps":24,"render_quality":"legacy"}));
    let tr=call(&mut s,"add_track",json!({}))["track_id"].clone();let a=call(&mut s,"import_media",json!({"path":media}))["asset_id"].clone();
    let id=call(&mut s,"add_clip",json!({"track_id":tr,"asset_id":a,"source_type":"media","start":0,"duration":1.25,"in_point":0.25}))["clip_id"].as_str().unwrap().to_owned();
    let times=[0.,0.25,0.5,0.75,0.875,1.125];
    let want:Vec<_>=times.iter().map(|&t|frame(&s,((integral(t)*24.+1e-6).floor())/24.)).collect();
    let args=json!({"clip_id":id,"clock":"analytic_v2","ease":"hold","keys":[[0,0.25],[0.3125,0.75],[0.75,0.],[1.,0.5]]});
    call(&mut s,"set_speed_ramp",args.clone());
    assert!(s.project.uses_analytic_speed_clock());
    assert!(s.project.find_clip(&id).unwrap().speed_curve.is_none());
    // Raw project loads can bypass the tool argument max_num check.
    let mut malformed=s.project.clone();
    {let c=malformed.find_clip_mut(&id).unwrap();c.in_point=1e308;c.time_mode=kimo_core::model::TimeMode::Freeze{at:1.};}
    assert!(malformed.validate_analytic_speed_clocks().unwrap_err().contains("source frame coordinate"));
    assert!(render::prepare_at(&malformed,&mut render::Cache::new(),Some(0.1)).unwrap_err().contains("source frame coordinate"));
    for at in [f64::INFINITY,-0.1,1e308]{
        {let c=malformed.find_clip_mut(&id).unwrap();c.in_point=0.;c.time_mode=kimo_core::model::TimeMode::Freeze{at};}
        assert!(malformed.validate_analytic_speed_clocks().unwrap_err().contains("freeze time"));
    }
    // Validation is about representability, not source file duration; 2-hour
    // source offsets remain valid coordinate values (decode still checks EOF).
    {let c=malformed.find_clip_mut(&id).unwrap();c.in_point=7200.;c.time_mode=kimo_core::model::TimeMode::Freeze{at:1.};}
    assert!(malformed.validate_analytic_speed_clocks().is_ok());
    for (&t,w) in times.iter().zip(&want){assert_eq!(&frame(&s,t),w,"analytic picture at {t}")}
    let full=audio::mix_strict(&s.project).unwrap();assert_eq!(full.len(),120000);
    assert_eq!(full,audio::mix(&s.project));
    for i in 0..60000{let t=i as f64/48000.;let pos=12000.+integral(t)*48000.;let j=pos.floor()as usize;let u=pos-j as f64;let a=source(j);let b=source(j+1);for ch in 0..2{
        let q=if speed(t)==0.{0.}else{((a[ch]as f64*(1.-u)+b[ch]as f64*u)/32768.)as f32};assert!((full[2*i+ch]-q).abs()<1e-7,"sample {i} channel {ch}");
    }}
    let before=serde_json::to_value(&s.project).unwrap();
    assert!(dispatch(&mut s,"set_time_remap",&json!({"clip_id":id,"keys":[[0,0],[1,1]]})).is_err());
    assert_eq!(before,serde_json::to_value(&s.project).unwrap());
    let bad=dispatch(&mut s,"set_speed_ramp",&json!({"clip_id":id,"clock":"analytic_v2","ease":"out_back","keys":[[0,0.5],[1,1]]}));assert!(bad.is_err());assert_eq!(before,serde_json::to_value(&s.project).unwrap());
    let right=call(&mut s,"split_clip",json!({"clip_id":id,"at":0.5}))["right_clip_id"].as_str().unwrap().to_owned();
    assert!(s.project.find_clip(&right).unwrap().analytic_speed_curve.is_some());
    for (&t,w) in times.iter().zip(&want){assert_eq!(&frame(&s,t),w,"picture after split at {t}")}
    let split=audio::mix_strict(&s.project).unwrap();assert_eq!(full.len(),split.len());for (a,b) in full.iter().zip(&split){assert!((a-b).abs()<1e-7)}
    call(&mut s,"undo",json!({}));assert_eq!(before,serde_json::to_value(&s.project).unwrap());
    // Holding a source frame beyond the shortened interval must preserve the
    // original display clock and actual picture after splitting a held clip.
    call(&mut s,"set_time_mode",json!({"clip_id":id,"mode":"freeze","at":0.875}));
    let held=frame(&s,0.25);assert_eq!(held,want[4]);
    call(&mut s,"split_clip",json!({"clip_id":id,"at":0.5}));
    assert_eq!(frame(&s,0.25),held);assert_eq!(frame(&s,0.875),held);
    assert!(audio::mix_strict(&s.project).unwrap().iter().all(|v|*v==0.));
    call(&mut s,"undo",json!({}));call(&mut s,"undo",json!({}));
    call(&mut s,"set_time_mode",json!({"clip_id":id,"mode":"reverse"}));
    let rev=audio::mix_strict(&s.project).unwrap();for (i,stereo) in rev.chunks_exact(2).enumerate(){assert_eq!(stereo,&full[(59999-i)*2..(60000-i)*2])}
    call(&mut s,"set_speed_ramp",json!({"clip_id":id,"clock":"analytic_v2","ease":"linear","keys":[[0,1.5]]}));
    let e=audio::mix_strict(&s.project).unwrap_err().to_string();assert!(e.contains("0..1x"));
    let previous=dir.join("master.mp4");std::fs::write(&previous,b"prior").unwrap();
    assert!(dispatch(&mut s,"export",&json!({"path":previous})).unwrap_err().contains("0..1x"));assert_eq!(std::fs::read(&previous).unwrap(),b"prior");
    call(&mut s,"set_audio",json!({"clip_id":id,"mute":true}));assert!(audio::mix_strict(&s.project).unwrap().iter().all(|v|*v==0.));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]fn split_mismatched_fps_uses_fixed_decode_phase(){
    let p=std::env::temp_dir().join(format!("kimo-v2-10to24-{}.mkv",std::process::id()));
    assert!(std::process::Command::new("ffmpeg").args(["-v","error","-y","-f","lavfi","-i","nullsrc=s=32x16:r=10:d=2,format=rgb24,geq=r='10+10*N':g='5*N+5':b='200-4*N'","-c:v","ffv1","-pix_fmt","bgr0",p.to_str().unwrap()]).status().unwrap().success());
    let mut s=Session::new();call(&mut s,"project_set",json!({"width":32,"height":16,"fps":24,"render_quality":"legacy"}));
    let tr=call(&mut s,"add_track",json!({}))["track_id"].clone();let a=call(&mut s,"import_media",json!({"path":p}))["asset_id"].clone();
    let id=call(&mut s,"add_clip",json!({"track_id":tr,"asset_id":a,"source_type":"media","start":0,"duration":0.5,"in_point":0}))["clip_id"].as_str().unwrap().to_owned();
    call(&mut s,"set_speed_ramp",json!({"clip_id":id,"clock":"analytic_v2","keys":[[0,1]]}));
    let before:Vec<_>=(0..12).map(|i|frame(&s,i as f64/24.)).collect();
    call(&mut s,"split_clip",json!({"clip_id":id,"at":1./24.}));
    for (i,w) in before.iter().enumerate(){assert_eq!(&frame(&s,i as f64/24.),w,"10->24 source after split frame {i}")}
    let mut cache=render::Cache::new();render::prepare(&s.project,&mut cache).unwrap();
    for (i,w) in before.iter().enumerate(){assert_eq!(&render::render_frame(&s.project,i as f64/24.,&cache).unwrap().d,w,"full decode window {i}")}
    call(&mut s,"undo",json!({}));
    call(&mut s,"set_time_mode",json!({"clip_id":id,"mode":"reverse"}));
    for (i,w) in before.iter().rev().enumerate(){assert_eq!(&frame(&s,i as f64/24.),w,"half-open reverse {i}")}
    call(&mut s,"split_clip",json!({"clip_id":id,"at":0.25}));
    for (i,w) in before.iter().rev().enumerate(){assert_eq!(&frame(&s,i as f64/24.),w,"reverse after split {i}")}
    std::fs::remove_file(p).unwrap();
}

#[test]fn template_clock_requires_schema3_even_without_clip(){
    let mut p=kimo_core::model::Project::default();
    assert!(!p.uses_analytic_speed_clock());
    p.templates.push(serde_json::from_value(json!({"name":"retime","params":[],"ops":[{"tool":"set_speed_ramp","args":{"clip_id":"clip1","keys":[[0,0.5]],"clock":"analytic_v2"}}]})).unwrap());
    assert!(p.uses_analytic_speed_clock());
}
