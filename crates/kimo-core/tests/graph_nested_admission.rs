//! Real graph A retains twenty bound frames before rendering a wrapper B,
//! which holds a shifted ordinary Set Matte source C with a broad graph.
use kimo_core::{commands::{dispatch,Session},render::{self,Cache}};
use serde_json::{json,Value};
use std::{sync::atomic::{AtomicBool,AtomicUsize,Ordering::Relaxed},time::Duration};

#[global_allocator]
static A:kimo_core::guard::Counting=kimo_core::guard::Counting;

fn c(s:&mut Session,tool:&str,args:Value)->Value{
    dispatch(s,tool,&args).unwrap_or_else(|e|panic!("{tool}: {e}"))
}
fn solid(s:&mut Session,start:f64,color:[f64;3])->Value{
    let t=c(s,"add_track",json!({}))["track_id"].clone();
    c(s,"add_clip",json!({"track_id":t,"source_type":"solid","start":start,"duration":1,"color":color}))["clip_id"].clone()
}
fn reduction(mut nodes:Vec<Value>)->Value{
    let mut cur:Vec<String>=nodes.iter().map(|n|n["id"].as_str().unwrap().to_owned()).collect();
    while cur.len()>1{
        let mut next=Vec::new();
        for pair in cur.chunks(2){
            if pair.len()==1{next.push(pair[0].clone());continue;}
            let name=format!("m{:03}",nodes.len());
            nodes.push(json!({"id":name,"type":"blend","inputs":{"a":pair[0],"b":pair[1]},"params":{"space":"native"}}));
            next.push(name);
        }
        cur=next;
    }
    json!({"nodes":nodes,"output":cur[0]})
}
#[test]
fn nested_shifted_driven_wrapper_charges_retained_ancestor_graph_pictures(){
    let (w,h)=(384u32,216u32);
    let mut s=Session::new();
    c(&mut s,"project_set",json!({"width":w,"height":h,"fps":24}));
    // The matte has ended before the outer shot. render_clip_alone_as holds
    // it to its own last time when creating B's subproject, so its graph
    // still consumes the full reachable frontier.
    let matte=solid(&mut s,0.,[0.,0.,0.]);
    let leaves=(0..24).map(|i|json!({"id":format!("plate_{i:02}"),"type":"solid",
        "params":{"color":[i as f64/32.,0.25,0.5,1.]}})).collect();
    c(&mut s,"add_vfx_graph",json!({"clip_id":matte,"graph":reduction(leaves)}));
    let wrapper=solid(&mut s,1.,[0.8,0.2,0.6]);
    c(&mut s,"set_matte",json!({"clip_id":wrapper,"matte_clip_id":matte,"channel":"alpha","hide_matte":true}));
    let child_estimate=render::frame_buffers(&s.project); // selected weighted child schedule
    let mut nodes=Vec::new();let mut bindings=serde_json::Map::new();
    for i in 0..20{
        let id=format!("input_{i:02}");let cl=solid(&mut s,1.,[0.1,0.2,0.3]);
        nodes.push(json!({"id":id,"type":"input"}));bindings.insert(id,cl);
    }
    // Lexical plan order fetches B last, after acquiring the twenty panes.
    nodes.push(json!({"id":"input_zz_wrapper","type":"input"}));bindings.insert("input_zz_wrapper".into(),wrapper);
    let owner=solid(&mut s,1.,[0.,0.,0.]);
    c(&mut s,"add_vfx_graph",json!({"clip_id":owner,"graph":reduction(nodes),"clip_inputs":bindings,"hide_inputs":true}));
    let estimate=render::frame_buffers(&s.project);
    let cache=Cache::new();
    let base=kimo_core::guard::LIVE.load(Relaxed);
    let high=AtomicUsize::new(base);let stop=AtomicBool::new(false);
    struct Done<'a>(&'a AtomicBool);
    impl Drop for Done<'_>{fn drop(&mut self){self.0.store(true,Relaxed);}}
    std::thread::scope(|sc|{
        sc.spawn(||while !stop.load(Relaxed){
            high.fetch_max(kimo_core::guard::LIVE.load(Relaxed),Relaxed);
            std::thread::sleep(Duration::from_micros(50));
        });
        let _done=Done(&stop);
        for _ in 0..2{
            let frame=render::render_frame(&s.project,1.5,&cache).unwrap();
            high.fetch_max(kimo_core::guard::LIVE.load(Relaxed),Relaxed);
            for px in frame.d.chunks_exact(4){
                for (a,b) in px.iter().zip([0.8_f32,0.2,0.6,1.]){
                    assert!((*a-b).abs()<1e-5,"shifted matte failed: {px:?}");
                }
            }
        }
    });
    let fb=(w*h*16) as usize;let peak=high.load(Relaxed).saturating_sub(base);
    eprintln!("nested held graph: measured {peak} B = {:.3} full-float buffers, estimated {estimate}",peak as f64/fb as f64);
    assert!(estimate>=child_estimate+21+4,"missing nested acquired pictures in planner: {estimate} vs child {child_estimate} plus 21 bound inputs and 4 ancestor scratch");
    assert!(peak<=estimate*fb,"nested graph actual peak exceeds planner: {peak} > {}",estimate*fb);
}
