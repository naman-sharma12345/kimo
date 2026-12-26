//! Scene3D's SSAA4 colour/depth planes alone exceed the historical 12-buffer estimate.
use kimo_core::{commands::{dispatch,Session},guard,render::{self,Cache}};
use serde_json::{json,Value};
use std::{sync::atomic::{AtomicBool,AtomicUsize,Ordering::Relaxed},time::Duration};
#[global_allocator] static A:guard::Counting=guard::Counting;
fn c(s:&mut Session,tool:&str,args:Value)->Value{
    dispatch(s,tool,&args).unwrap_or_else(|e|panic!("{tool}: {e}"))
}
fn scene(s:&mut Session)->Value{
    let tr=c(s,"add_track",json!({}))["track_id"].clone();
    c(s,"add_scene3d",json!({"track_id":tr,"start":0,"duration":1,"config":{
        "look":"studio","ssaa":4,"shadows":false,"ao":0.,"dof":0.,"ambient":[0.8,0.8,0.8],
        "objects":[{"kind":"box","size":[64,48,24],"color":[0.8,0.3,0.1]}],"lights":[]
    }}))["clip_id"].clone()
}
fn solid(s:&mut Session)->Value{
    let tr=c(s,"add_track",json!({}))["track_id"].clone();
    c(s,"add_clip",json!({"track_id":tr,"source_type":"solid","start":0,"duration":1,
        "color":[0.1,0.3,0.7]}))["clip_id"].clone()
}
#[test]
fn ssaa4_scene_scratch_is_admitted_across_graph_inputs_and_never_exceeds_estimate(){
    let mut s=Session::new();
    c(&mut s,"project_set",json!({"width":1920,"height":1080,"fps":24}));
    let scene_id=scene(&mut s);
    let buffers=render::frame_buffers(&s.project);
    // 20 bytes/pixel * 16 supersamples + 20 bytes/pixel post = 21.25
    // float frames, before ordinary compositing and geometry.
    assert!(buffers>=guard::FRAME_BUFFERS_SAFE+22,"missing SSAA/post storage: {buffers}");
    let profile=guard::MemProfile{budget:900<<20,live:0,available:Some(900<<20)};
    assert!(guard::export_plan_with(&profile,1920,1080,4,true,guard::FRAME_BUFFERS_SAFE).is_ok());
    assert!(guard::export_plan_with(&profile,1920,1080,4,true,buffers).is_err());
    // Tiny real graph samples the live allocator; no 1080p rasterization.
    let (w,h)=(384u32,216u32);
    c(&mut s,"project_set",json!({"width":w,"height":h}));
    let alone=render::frame_buffers(&s.project);
    let mut bindings=serde_json::Map::new();let mut nodes=Vec::new();
    for i in 0..4 {
        let name=format!("input_{i}");bindings.insert(name.clone(),solid(&mut s));
        nodes.push(json!({"id":name,"type":"input"}));
    }
    // Lexical plan fetches Scene3D after retaining four full-size pictures.
    bindings.insert("input_z_scene".into(),scene_id);
    nodes.push(json!({"id":"input_z_scene","type":"input"}));
    let mut previous="input_0".to_owned();
    for i in 1..5 {
        let id=format!("blend_{i}");let right=if i==4{"input_z_scene".to_owned()}else{format!("input_{i}")};
        nodes.push(json!({"id":id,"type":"blend","inputs":{"a":previous,"b":right},"params":{"space":"native"}}));
        previous=id;
    }
    let owner=solid(&mut s);
    c(&mut s,"add_vfx_graph",json!({"clip_id":owner,"graph":{"nodes":nodes,"output":previous},"clip_inputs":bindings,"hide_inputs":true}));
    let estimate=render::frame_buffers(&s.project);
    assert!(estimate>=alone+5,"Scene3D graph ancestors omitted: scene {alone}, graph {estimate}");
    let cache=Cache::new();let base=guard::LIVE.load(Relaxed);let high=AtomicUsize::new(base);let stop=AtomicBool::new(false);
    struct Done<'a>(&'a AtomicBool);impl Drop for Done<'_>{fn drop(&mut self){self.0.store(true,Relaxed);}}
    std::thread::scope(|sc|{
        sc.spawn(||while !stop.load(Relaxed){high.fetch_max(guard::LIVE.load(Relaxed),Relaxed);std::thread::sleep(Duration::from_micros(50));});
        let _done=Done(&stop);
        let a=render::render_frame(&s.project,0.5,&cache).unwrap();
        let b=render::render_frame(&s.project,0.5,&cache).unwrap();
        assert!(a.d.iter().zip(&b.d).all(|(x,y)|x.to_bits()==y.to_bits()));
        let center=((h/2*w+w/2)*4) as usize;
        assert!(a.d[center]>a.d[center+2],"scene not visible in graph: {:?}",&a.d[center..center+4]);
        high.fetch_max(guard::LIVE.load(Relaxed),Relaxed);
    });
    let fb=(w*h*16)as usize;let peak=high.load(Relaxed).saturating_sub(base);
    eprintln!("Scene3D SSAA4 graph: measured {peak} B = {:.3} float frames, estimated {estimate}",peak as f64/fb as f64);
    assert!(peak>guard::FRAME_BUFFERS_SAFE*fb,"fixture did not exercise former undercount");
    assert!(peak<=estimate*fb,"actual Scene3D working set exceeds admission estimate");
}
