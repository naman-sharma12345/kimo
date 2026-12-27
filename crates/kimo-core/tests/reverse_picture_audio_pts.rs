//! Real picture + PCM source with an interior timestamp gap. Exact reverse
//! must preserve the original presentation sample clock, not the order in
//! which decoded packets arrive. No synthetic mixer-only bypass.
use kimo_core::commands::{dispatch, Session};
use serde_json::{json, Value};
use std::{fs, path::{Path,PathBuf}, process::Command, sync::atomic::{AtomicU64,Ordering}};
const RATE:usize=48000;
const FPS:usize=25;
const FRAME:usize=RATE/FPS;
const GAP_START:usize=12000;
const GAP:usize=4800;
const MARKS:[(usize,i16,i16);3]=[(9000,10000,-8000),(16000,10100,-8100),(31000,10200,-8200)];
fn t(f:usize)->f64{f as f64/FPS as f64}
fn op(s:&mut Session,n:&str,a:Value)->Value{dispatch(s,n,&a).unwrap_or_else(|e|panic!("{n}: {e}"))}
fn id(v:&Value,key:&str)->String{v[key].as_str().unwrap().to_owned()}
struct Temp(PathBuf);
impl Temp{
    fn new()->Self{
        static NEXT:AtomicU64=AtomicU64::new(0);
        for _ in 0..1024{let n=NEXT.fetch_add(1,Ordering::Relaxed);let p=std::env::temp_dir().join(format!("kimo-reverse-audio-pts-{}-{n}",std::process::id()));
            match fs::create_dir(&p){Ok(())=>return Self(p),Err(e) if e.kind()==std::io::ErrorKind::AlreadyExists=>continue,Err(e)=>panic!("create exact reverse PTS fixture directory: {e}")}
        }
        panic!("allocate exact reverse PTS fixture directory")
    }
}
impl Drop for Temp{fn drop(&mut self){let _=fs::remove_dir_all(&self.0);}}
fn fixture(d:&Temp)->PathBuf{
    let pcm=d.0.join("markers.s16");let out=d.0.join("gapped-original.nut");
    let mut raw=vec![0u8;RATE*4];
    for (i,l,r) in MARKS{raw[i*4..i*4+2].copy_from_slice(&l.to_le_bytes());raw[i*4+2..i*4+4].copy_from_slice(&r.to_le_bytes());}
    fs::write(&pcm,raw).unwrap();
    // Native 48k timebase, explicit real 4,800-sample hole after sample
    // 12,000, with original clip long enough that a wrong collapse can
    // still produce all requested PCM (no short-read masking the defect).
    assert!(Command::new("ffmpeg").args(["-v","error","-y","-threads","1","-f","lavfi","-i","color=red:s=32x32:r=25:d=1.2","-f","s16le","-ar","48000","-ac","2","-i"]).arg(&pcm)
        .args(["-af","asetnsamples=n=1200,asetpts=PTS+gte(T\\,0.25)*4800","-map","0:v:0","-map","1:a:0","-c:v","png","-threads:v","1","-pix_fmt","rgb24","-c:a","pcm_s16le","-f","nut"]).arg(&out).status().unwrap().success());
    out
}
fn new_clip(path:&Path)->(Session,String){
    let mut s=Session::new();op(&mut s,"project_set",json!({"width":32,"height":32,"fps":FPS}));
    let a=id(&op(&mut s,"import_media",json!({"path":path})),"asset_id");let t1=id(&op(&mut s,"add_track",json!({})),"track_id");
    let cid=id(&op(&mut s,"add_clip",json!({"track_id":t1,"source_type":"media","asset_id":a,"start":t(2),"in_point":t(3),"duration":t(20)})),"clip_id");
    (s,cid)
}
fn verify(s:&mut Session){
    // Selected source [3*FRAME,23*FRAME), program start 2*FRAME. Audio
    // markers after native gap move by exactly GAP before reverse; exact
    // half-open output uses END-1-relative source index for every sample.
    let end=23*FRAME;let mut expected=vec![0f32;22*FRAME*2];
    for (i,l,r) in MARKS{let clock=i+if i>=GAP_START{GAP}else{0};let dst=2*FRAME+end-1-clock;
        expected[dst*2]=l as f32/32768.;expected[dst*2+1]=r as f32/32768.;}
    let actual=kimo_core::audio::mix_strict(&s.project).unwrap();assert_eq!(actual.len(),expected.len());
    for (i,(a,b)) in actual.iter().zip(expected).enumerate(){assert_eq!(a.to_bits(),b.to_bits(),"media-relative reversed PCM sample {i}: {a} != {b}");}
}
#[test]
fn half_open_reverse_fills_real_native_pts_gap_before_reversing_and_splitting(){
    let d=Temp::new();let path=fixture(&d);let (mut s,cid)=new_clip(&path);
    op(&mut s,"set_time_mode",json!({"clip_id":cid,"mode":"reverse","picture_clock":"half_open"}));
    verify(&mut s);
    // Both pieces still decode from media origin. Trims/splits cannot
    // accidentally restart a packet-arrival clock across the actual gap.
    op(&mut s,"split_clip",json!({"clip_id":cid,"at":t(12)}));verify(&mut s);
}
