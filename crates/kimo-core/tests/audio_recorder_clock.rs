//! Actual pinned native PCM WAVE recordings, known independent +50 ppm
//! sample-clock drift, polarity/gain differences and extra mic ordinals.
//! No generated tool responses or copyrighted audio.
use kimo_core::{commands::{dispatch, Session},deps};
use serde_json::{json,Value};
use std::path::{Path,PathBuf};
const SR:usize=48000;
const FRAMES:usize=24*SR;
const OFFSET:i64=137;
const NUM:i64=20001;
const DEN:i64=20000;
struct Temp(PathBuf);
impl Temp{fn new()->Self{
 let p=std::env::temp_dir().join(format!("kimo-recorder-clock-{}-{}",std::process::id(),std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
 std::fs::create_dir(&p).unwrap();Self(p)
}}
impl Drop for Temp{fn drop(&mut self){let _=std::fs::remove_dir_all(&self.0);}}
fn op(s:&mut Session,n:&str,a:Value)->Value{dispatch(s,n,&a).unwrap_or_else(|e|panic!("{n}: {e}"))}
fn signal()->Vec<i16>{
 let mut state=0x7f193456u32;let mut boxs=[0i32;16];let mut sum=0i32;let mut out=Vec::with_capacity(FRAMES);
 for i in 0..FRAMES{
  state^=state<<13;state^=state>>17;state^=state<<5;
  let v=(state%24001)as i32-12000;sum-=boxs[i%16];boxs[i%16]=v;sum+=v;
  out.push((sum/8)as i16);
 }
 out
}
fn wav_header(ch:u16,frames:usize)->Vec<u8>{
 let size=frames as u32*u32::from(ch)*2;let mut b=vec![];b.extend(b"RIFF");b.extend((36+size).to_le_bytes());b.extend(b"WAVEfmt ");b.extend(16u32.to_le_bytes());b.extend(1u16.to_le_bytes());b.extend(ch.to_le_bytes());b.extend((SR as u32).to_le_bytes());b.extend((SR as u32*u32::from(ch)*2).to_le_bytes());b.extend((ch*2).to_le_bytes());b.extend(16u16.to_le_bytes());b.extend(b"data");b.extend(size.to_le_bytes());b
}
fn reference(p:&Path,s:&[i16]){
 let mut b=wav_header(1,s.len());for v in s{b.extend(v.to_le_bytes());}std::fs::write(p,b).unwrap();
}
fn candidate(p:&Path,s:&[i16],nonlinear:bool){
 let n=FRAMES+512;let mut b=wav_header(4,n);let mut q=0x193cb77fu32;
 for j in 0..n{
  // True source mapping: candidate = OFFSET + source * 20001/20000.
  // Optional third-window recorder discontinuity of exactly 24 samples,
  // not included in first or middle waveform anchor.
  let shift=if nonlinear&&j>18*SR{24}else{0};
  let v=(j as i64-OFFSET-shift)*DEN;
  let x=v.div_euclid(NUM);let u=v.rem_euclid(NUM)as f64/NUM as f64;
  let at=|k:i64|usize::try_from(k).ok().and_then(|i|s.get(i)).copied().unwrap_or(0)as f64;
  let mic=(-0.72*(at(x)*(1.-u)+at(x+1)*u)+113.).round()as i16;
  q^=q<<13;q^=q>>17;q^=q<<5;let other=(q%24001)as i16-12000;
  for sample in [0i16,(j%997)as i16-498,mic,other]{b.extend(sample.to_le_bytes());}
 }
 std::fs::write(p,b).unwrap();
}
fn rf64(p:&Path){
 let src=std::fs::read(p).unwrap();assert_eq!(&src[..4],b"RIFF");
 let mut body=src[12..].to_vec();assert_eq!(&body[24..28],b"data");
 let data=u32::from_le_bytes(body[28..32].try_into().unwrap())as u64;
 body[28..32].copy_from_slice(&u32::MAX.to_le_bytes());
 let mut output=Vec::with_capacity(src.len()+36);output.extend(b"RF64");output.extend(u32::MAX.to_le_bytes());output.extend(b"WAVEds64");
 output.extend(28u32.to_le_bytes());output.extend((4+36+body.len()as u64).to_le_bytes());output.extend(data.to_le_bytes());
 output.extend((data/8).to_le_bytes());output.extend(0u32.to_le_bytes());output.extend(body);
 std::fs::write(p,output).unwrap();
}
fn add(s:&mut Session,p:&Path)->Value{
 let a=op(s,"import_media",json!({"path":p}))["asset_id"].clone();
 op(s,"pin_original_media",json!({"asset_ids":[a]}));a
}
fn args(r:&Value,c:&Value)->Value{
 json!({"reference_asset_id":r,"candidate_asset_id":c,"reference_channel":0,"candidate_channel":2,
  "anchors":[{"reference_start_sample":SR,"candidate_start_sample":SR},
   {"reference_start_sample":11*SR,"candidate_start_sample":11*SR},
   {"reference_start_sample":21*SR,"candidate_start_sample":21*SR}]})
}
#[test]
fn known_50ppm_native_dual_recorder_multichannel_affine_measurement_is_read_only(){
 if std::process::Command::new("ffmpeg").arg("-version").output().is_err(){eprintln!("ffmpeg unavailable: skipped import fixture");return;}
 let dir=Temp::new();let rpath=dir.0.join("reference.wav");let cpath=dir.0.join("candidate.wav");
 let s=signal();reference(&rpath,&s);candidate(&cpath,&s,false);rf64(&cpath);
 let rb=std::fs::read(&rpath).unwrap();let cb=std::fs::read(&cpath).unwrap();
 let mut session=Session::new();let r=add(&mut session,&rpath);let c=add(&mut session,&cpath);
 let before=serde_json::to_vec(&session.project).unwrap();let nundo=session.undo.len();
 let a=args(&r,&c);let got=op(&mut session,"measure_audio_recorder_clock",a.clone());
 assert_eq!(serde_json::to_vec(&session.project).unwrap(),before);assert_eq!(session.undo.len(),nundo);
 assert_eq!(got["reference_source"]["native_channels"],1);assert_eq!(got["candidate_source"]["native_channels"],4);
 assert_eq!(got["reference_source"]["container"],"riff");assert_eq!(got["candidate_source"]["container"],"rf64");
 assert_eq!(got["candidate_source"]["channel"],2);assert_eq!(got["reference_source"]["sha256"],deps::sha256_hex(&rb));
 assert_eq!(got["candidate_source"]["sha256"],deps::sha256_hex(&cb));
 assert_eq!(got["measurement_resolution_samples"],1);assert_eq!(got["polarity"],-1);
 assert_eq!(got["automatic_edit"],false);assert_eq!(got["genlock_claimed"],false);
 let ppm=got["relative_candidate_rate_ppm"].as_f64().unwrap();
 assert!((ppm-50.).abs()<=2.1,"integer anchor quantisation should be <=2.1ppm: {got}");
 assert!(got["maximum_observed_residual_samples"].as_f64().unwrap()<=2.);
 let rows=got["anchors"].as_array().unwrap();assert_eq!(rows.len(),3);
 for (i,v) in rows.iter().enumerate(){
  let reference=v["reference_sample"].as_i64().unwrap();let candidate=v["candidate_sample"].as_i64().unwrap();
  assert_eq!(reference,((1+10*i)*SR+SR/2)as i64);
  let expected=OFFSET+((reference*NUM+DEN/2)/DEN);
  assert!((candidate-expected).abs()<=1,"integer lag differs from injected recorder clock: {v}");
  assert!(v["peak"].as_f64().unwrap()>0.96,"native reference/other waveform correlation: {v}");
 }
 let error=got["observed_constant_offset_error_samples_at_last_anchor"].as_i64().unwrap();
 assert!((error-48).abs()<=2,"20s * 50 ppm * 48 kHz = 48 samples: {got}");
 assert_eq!(std::fs::read(&rpath).unwrap(),rb);assert_eq!(std::fs::read(&cpath).unwrap(),cb);
 // An unrelated simultaneous channel must fail rather than choosing its
 // highest-energy signal or making a dubious fit.
 let mut wrong=a.clone();wrong["candidate_channel"]=json!(3);
 assert!(dispatch(&mut session,"measure_audio_recorder_clock",&wrong).is_err());
 assert_eq!(serde_json::to_vec(&session.project).unwrap(),before);
 // The reader hashes even unselected bytes outside every measured window.
 let mut changed=cb.clone();let end=changed.len()-1;changed[end]^=1;std::fs::write(&cpath,&changed).unwrap();
 let e=dispatch(&mut session,"measure_audio_recorder_clock",&a).unwrap_err();
 assert!(e.contains("SHA-256"),"{e}");
 assert_eq!(serde_json::to_vec(&session.project).unwrap(),before);
 assert_eq!(std::fs::read(&cpath).unwrap(),changed);
}
#[test]
fn native_measured_nonaffine_clock_refuses_even_three_locally_strong_windows(){
 if std::process::Command::new("ffmpeg").arg("-version").output().is_err(){return;}
 let dir=Temp::new();let rpath=dir.0.join("reference.wav");let cpath=dir.0.join("nonlinear.wav");
 let s=signal();reference(&rpath,&s);candidate(&cpath,&s,true);
 let mut session=Session::new();let r=add(&mut session,&rpath);let c=add(&mut session,&cpath);
 let before=serde_json::to_vec(&session.project).unwrap();let nundo=session.undo.len();
 let e=dispatch(&mut session,"measure_audio_recorder_clock",&args(&r,&c)).unwrap_err();
 assert!(e.contains("disagrees with single affine rate"),"must refuse incompatible anchor slope, not a different error: {e}");
 assert_eq!(serde_json::to_vec(&session.project).unwrap(),before);assert_eq!(session.undo.len(),nundo);
}
