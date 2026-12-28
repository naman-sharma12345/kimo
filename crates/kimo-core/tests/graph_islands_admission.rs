//! A spatial/global node must not disable bounded execution in deep,
//! pointwise branches. Exact render, real memory sampler and strict UHD
//! admission on a mixed graph with independently retained exits.
use kimo_core::{commands::{dispatch,Session},effects,guard,render::{self,Cache}};
use serde_json::{json,Value};
use std::{sync::atomic::{AtomicBool,AtomicUsize,Ordering::Relaxed},time::{Duration,Instant}};
#[global_allocator] static A:guard::Counting=guard::Counting;
fn c(s:&mut Session,tool:&str,args:Value)->Value{dispatch(s,tool,&args).unwrap_or_else(|e|panic!("{tool}: {e}"))}
fn graph()->Value{
    let mut nodes:Vec<_>=(0..16).map(|i|json!({"id":format!("plate_{i:02}"),"type":"solid",
        "params":{"color":[i as f64/16.,0.2,0.65,0.18+i as f64/28.]}})).collect();
    let leaves:Vec<String>=nodes.iter().map(|v|v["id"].as_str().unwrap().into()).collect();
    let mut reduce=|prefix:&str,mode:&str|{
        let mut current=leaves.clone();let mut i=0;
        while current.len()>1{
            let mut next=Vec::new();
            for pair in current.chunks(2){
                if pair.len()==1{next.push(pair[0].clone());continue}
                let id=format!("{prefix}_{i:02}");i+=1;
                nodes.push(json!({"id":id,"type":"blend","inputs":{"a":pair[0],"b":pair[1]},"params":{"mode":mode,"space":"native","opacity":0.72}}));
                next.push(id);
            }
            current=next;
        }
        current.remove(0)
    };
    // Two genuinely different operations reuse all sixteen leaves. A
    // dependency-first executor cannot discard them after the first pass.
    let a=reduce("beauty","normal");let b=reduce("coverage","screen");
    nodes.extend([
        json!({"id":"merged","type":"mask_apply","inputs":{"source":a,"mask":b},"params":{"channel":"alpha"}}),
        json!({"id":"glow","type":"bloom","inputs":{"source":"merged"},"params":{"levels":4,"threshold":0.15,"intensity":0.6}}),
        // Keep the same beauty branch live across the full-canvas bloom.
        json!({"id":"composite","type":"blend","inputs":{"a":"glow","b":a},"params":{"mode":"normal","opacity":0.45}}),
        json!({"id":"out","type":"mask_apply","inputs":{"source":"composite","mask":b},"params":{"channel":"auto"}}),
    ]);
    json!({"nodes":nodes,"output":"out"})
}
struct Restore(Option<std::ffi::OsString>);
impl Drop for Restore{fn drop(&mut self){effects::pool_clear();if let Some(v)=self.0.take(){std::env::set_var("KIMO_VFX_TILES",v)}else{std::env::remove_var("KIMO_VFX_TILES")}}}
fn mode(tiled:bool){std::env::set_var("KIMO_VFX_TILES",if tiled{"on"}else{"off"})}
fn measured(s:&Session,tiled:bool)->(effects::Frame,usize,f64,usize){
    mode(tiled);effects::pool_clear();
    let estimate=render::frame_buffers(&s.project);
    let cache=Cache::new();let base=guard::LIVE.load(Relaxed);
    let high=AtomicUsize::new(base);let stop=AtomicBool::new(false);
    struct Done<'a>(&'a AtomicBool);impl Drop for Done<'_>{fn drop(&mut self){self.0.store(true,Relaxed)}}
    let start=Instant::now();
    let f=std::thread::scope(|sc|{
        sc.spawn(||while !stop.load(Relaxed){high.fetch_max(guard::LIVE.load(Relaxed),Relaxed);std::thread::sleep(Duration::from_micros(50));});
        let _done=Done(&stop);
        let f=render::render_frame(&s.project,0.5,&cache).unwrap();
        high.fetch_max(guard::LIVE.load(Relaxed),Relaxed);f
    });
    (f,high.load(Relaxed).saturating_sub(base),start.elapsed().as_secs_f64()*1000.,estimate)
}
#[test]
fn actual_mixed_graph_reduces_peak_without_changing_spatial_or_global_pixels(){
    let _restore=Restore(std::env::var_os("KIMO_VFX_TILES"));
    let (w,h)=(640u32,360u32);let mut s=Session::new();
    c(&mut s,"project_set",json!({"width":w,"height":h,"fps":24,"render_quality":"current"}));
    let tr=c(&mut s,"add_track",json!({}))["track_id"].clone();
    let clip=c(&mut s,"add_clip",json!({"track_id":tr,"source_type":"solid","color":[0.,0.,0.],"start":0,"duration":1}))["clip_id"].clone();
    c(&mut s,"add_vfx_graph",json!({"clip_id":clip,"graph":graph(),"fade":0,"mix":1}));
    let (old,old_peak,old_ms,old_est)=measured(&s,false);
    let (new,new_peak,new_ms,new_est)=measured(&s,true);
    assert_eq!((old.w,old.h),(new.w,new.h));
    assert!(old.d.iter().zip(&new.d).all(|(a,b)|a.to_bits()==b.to_bits()),"tiled graph changed float pixels");
    let fb=w as usize*h as usize*16;
    eprintln!("actual {w}x{h} fanout mixed spatial/global graph: full {old_peak} B/{old_ms:.1}ms (plan {old_est}); tiles {new_peak} B/{new_ms:.1}ms (plan {new_est}), exact float pixels");
    assert!(new_est<old_est,"tile frontier not reflected in worker admission");
    assert!(new_peak<old_peak*3/4,"tiled backend did not materially reduce actual allocations");
    assert!(new_peak<=new_est*fb,"tile allocation exceeded planner's conservative budget");
    drop(old);drop(new);effects::pool_clear();
    // Real render planner for the same graph, at a film delivery size. No
    // large rasterization for this deterministic strict-admission check.
    c(&mut s,"project_set",json!({"width":3840,"height":2160}));
    mode(false);let full=render::frame_buffers(&s.project);
    mode(true);let tile=render::frame_buffers(&s.project);
    let one=3840usize*2160*16;
    let encoder=guard::ENCODER_RSS_1080P_LOW*4;
    let full_need=full*one+encoder;let tile_need=tile*one+encoder;
    assert!(tile_need<full_need);
    let room=(full_need+tile_need)/2;
    let m=guard::MemProfile{budget:room,live:0,available:Some(room)};
    assert!(guard::export_plan_with(&m,3840,2160,4,true,full).is_err());
    assert!(guard::export_plan_with(&m,3840,2160,4,true,tile).is_ok());
    eprintln!("UHD strict estimated one-worker+encoder needs {}MiB full vs {}MiB tile; available {}MiB",full_need>>20,tile_need>>20,room>>20);
}
