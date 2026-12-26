use kimo_core::{commands::{dispatch, Session}, render::{self, Cache}};
use serde_json::{json, Value};
use std::{sync::atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed}, time::Duration};

#[global_allocator]
static A: kimo_core::guard::Counting = kimo_core::guard::Counting;

fn c(s: &mut Session, name: &str, args: Value) -> Value {
    dispatch(s, name, &args).unwrap_or_else(|e| panic!("{name}: {e}"))
}

#[test]
fn broad_reachable_graph_frontier_fits_export_planner_estimate() {
    let mut s = Session::new();
    let (w,h) = (384,216);
    c(&mut s,"project_set",json!({"width":w,"height":h,"fps":24}));
    let tr=c(&mut s,"add_track",json!({}))["track_id"].clone();
    let clip=c(&mut s,"add_clip",json!({"track_id":tr,"source_type":"solid",
        "color":[0.,0.,0.],"start":0,"duration":1}))["clip_id"].clone();
    let mut nodes:Vec<Value>=(0..24).map(|i|json!({"id":format!("plate_{i:02}"),"type":"solid",
        "params":{"color":[i as f64/32.,0.25,0.5,1.]}})).collect();
    let mut frontier:Vec<String>=nodes.iter().map(|v|v["id"].as_str().unwrap().to_owned()).collect();
    while frontier.len()>1 {
        let mut next=Vec::new();
        for g in frontier.chunks(2) {
            if g.len()==1 { next.push(g[0].clone());continue; }
            let id=format!("branch_{:02}",nodes.len());
            nodes.push(json!({"id":id,"type":"blend","inputs":{"a":g[0],"b":g[1]},
                "params":{"space":"native"}}));
            next.push(id);
        }
        frontier=next;
    }
    c(&mut s,"add_vfx_graph",json!({"clip_id":clip,
        "graph":{"nodes":nodes,"output":frontier[0]}}));
    let cache=Cache::new();
    let estimate=render::frame_buffers(&s.project);
    let base=kimo_core::guard::LIVE.load(Relaxed);
    let hi=AtomicUsize::new(base);
    let stop=AtomicBool::new(false);
    // Always signal the sampler, including on unwinding; no hung test threads.
    struct Done<'a>(&'a AtomicBool);
    impl Drop for Done<'_> { fn drop(&mut self){self.0.store(true,Relaxed);} }
    std::thread::scope(|sc|{
        sc.spawn(||while !stop.load(Relaxed){
            hi.fetch_max(kimo_core::guard::LIVE.load(Relaxed),Relaxed);
            std::thread::sleep(Duration::from_micros(50));
        });
        let _done=Done(&stop);
        for _ in 0..2 {
            let f=render::render_frame(&s.project,0.5,&cache).unwrap();
            hi.fetch_max(kimo_core::guard::LIVE.load(Relaxed),Relaxed);
            assert!(f.d.iter().all(|v|v.is_finite()));
            // Opaque rightmost input is the same regardless of execution schedule.
            for px in f.d.chunks_exact(4) {
                for (a,b) in px.iter().zip([23./32.,0.25,0.5,1.]) {
                    assert!((*a-b).abs()<1e-5,"unexpected composite {px:?}");
                }
            }
        }
    });
    let frame_bytes=(w*h*16) as usize;
    let peak=hi.load(Relaxed).saturating_sub(base);
    eprintln!("reachable graph: measured {} bytes = {:.3} full-float buffers; estimate {estimate}",
              peak,peak as f64/frame_bytes as f64);
    assert!(peak<=estimate*frame_bytes,"reachable graph live frontier exceeded estimated worker memory");
}
