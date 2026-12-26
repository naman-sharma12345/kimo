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

#[test]
fn animated_timewarp_integrates_speed_and_keeps_prior_motion_continuous() {
    let mut s=scene();
    let id=solid(&mut s,0.0,3.0,0.1);
    let grade=call(&mut s,"add_effect",json!({"clip_id":id,"kind":"grade","params":{"lift_r":0.0}}))["effect_id"].clone();
    for (t,lift) in [(0.0,0.0),(2.0,0.4)] {
        call(&mut s,"set_keyframe",json!({"clip_id":id,"effect_id":grade,"property":"lift_r","time":t,"value":lift,"ease":"linear"}));
    }
    // Timewarp samples its source before effects; a precomp makes its animated grade
    // genuine source animation, not a preceding effect that Timewarp intentionally ignores.
    assert!((red(&s,2.0)-0.5).abs()<1e-6);
    let gid=call(&mut s,"group_clips",json!({"clip_ids":[id]}))["clip_id"].clone();
    let warp=call(&mut s,"add_effect",json!({"clip_id":gid,"kind":"timewarp","params":{"method":0,"adjust_time_by":0,"speed":0.0}}))["effect_id"].clone();
    for (t,rate) in [(0.0,0.0),(2.0,100.0)] {
        call(&mut s,"set_keyframe",json!({"clip_id":gid,"effect_id":warp,"property":"speed","time":t,"value":rate,"ease":"linear"}));
    }
    // Integrating rate 0→100% over 2 seconds advances exactly one second in the source:
    // red at source time 1 = 0.1+0.4/2 = .3. Former current-rate product jumps to .5.
    assert!((red(&s,2.0)-0.3).abs()<1e-6,"use the integral of speed, not t × current speed");
}

#[test]
fn nested_prefix_failure_is_not_treated_as_a_missing_echo_frame() {
    let mut s=scene();
    let id=solid(&mut s,0.0,3.0,0.125);
    let psf=call(&mut s,"add_effect",json!({"clip_id":id,"kind":"psf_deconvolve","params":{"sigma_x":0.0,"sigma_y":0.0}}))["effect_id"].clone();
    for (t,sigma) in [(0.5,9.0),(1.5,0.0)] {
        call(&mut s,"set_keyframe",json!({"clip_id":id,"effect_id":psf,"property":"sigma_x","time":t,"value":sigma,"ease":"linear"}));
    }
    assert!((red(&s,1.5)-0.125).abs()<1e-6);
    call(&mut s,"add_effect",json!({"clip_id":id,"kind":"echo","params":{"echo_time":-1.0,"number_of_echoes":1.0}}));
    let Err(e)=render::render_frame(&s.project,1.5,&render::Cache::new()) else { panic!("invalid sampled effect silently omitted") };
    assert!(e.contains("sigma_x") && e.contains("sample at clip-local"), "{e}");
}
