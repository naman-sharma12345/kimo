//! Temporal effect stack regressions through the same public commands/render used by MCP and CLI.
use kimo_core::{commands::{dispatch,Session}, render};
use serde_json::{Value, json};

fn call(s:&mut Session,name:&str,args:Value)->Value { dispatch(s,name,&args).unwrap_or_else(|e|panic!("{name}: {e}")) }
fn scene()->Session {
    let mut s=Session::new();
    call(&mut s,"project_set",json!({"width":16,"height":16,"fps":24,"render_quality":"legacy"}));
    s
}
fn solid(s:&mut Session,start:f64,duration:f64,color:f64)->String {
    let track=call(s,"add_track",json!({}))["track_id"].clone();
    call(s,"add_clip",json!({"track_id":track,"source_type":"solid","start":start,"duration":duration,"color":[color,color,color]}))["clip_id"].as_str().unwrap().to_owned()
}
fn red(s:&Session,t:f64)->f32 {
    let f=render::render_frame(&s.project,t,&render::Cache::new()).unwrap();
    f.d[(8*f.w+8)*4]
}
#[test]
fn duplicate_same_kind_temporal_effects_each_sample_their_own_prefix() {
    let mut s=scene();
    let id=solid(&mut s,0.0,3.0,0.125);
    let one=json!({"clip_id":id,"kind":"echo","params":{"echo_time":0.0,"number_of_echoes":1.0,"echo_operator":0.0}});
    call(&mut s,"add_effect",one.clone());
    assert!((red(&s,1.0)-0.25).abs()<1e-6);
    call(&mut s,"add_effect",one);
    assert!((red(&s,1.0)-0.50).abs()<1e-6,"second echo must sample first echo, not original source");
}
#[test]
fn nested_temporal_effects_read_other_layers_at_the_sampled_comp_time() {
    let mut s=scene();
    let target=solid(&mut s,1.0,2.0,0.125);
    let id=solid(&mut s,0.0,3.0,0.125);
    // Target is absent at t=.5 and matches the source at t=1.5. Echo a temporal difference
    // one second earlier. Both clip colors match now, but the earlier difference is nonzero.
    call(&mut s,"add_effect",json!({"clip_id":id,"kind":"time_difference","strings":{"target_layer":target}}));
    assert!((red(&s,1.5)).abs()<1e-6);
    call(&mut s,"add_effect",json!({"clip_id":id,"kind":"echo","params":{"echo_time":-1.0,"number_of_echoes":1.0,"echo_operator":0.0}}));
    assert!((red(&s,1.5)-0.125).abs()<1e-6,"nested host must sample absent target at .5, not current at 1.5");
}
