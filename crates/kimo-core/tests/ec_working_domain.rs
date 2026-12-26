//! Bridged finishing effects must see the scene-linear working space and float depth,
//! not a fabricated display-space default.
use kimo_core::{commands::{dispatch,Session},render,color::managed};
use serde_json::{json,Value};

fn call(s:&mut Session,name:&str,args:Value)->Value { dispatch(s,name,&args).unwrap_or_else(|e|panic!("{name}: {e}")) }
fn scene(gamut:usize)->(Session,String) {
    let mut s=Session::new();
    call(&mut s,"project_set",json!({"width":16,"height":16,"fps":24}));
    call(&mut s,"set_color_pipeline",json!({"settings":{"enabled":true,"working_gamut":gamut}}));
    let track=call(&mut s,"add_track",json!({}))["track_id"].clone();
    let id=call(&mut s,"add_clip",json!({"track_id":track,"source_type":"solid","start":0,"duration":1,"color":[0.0,1.0,0.5]}))["clip_id"].as_str().unwrap().to_owned();
    (s,id)
}
fn sample(s:&Session)->[f32;4] {
    let f=render::render_frame(&s.project,0.5,&render::Cache::new()).unwrap();
    f.d[(8*f.w+8)*4..(8*f.w+8)*4+4].try_into().unwrap()
}
#[test]
fn managed_levels_preserve_signed_hdr_until_explicit_clip_request() {
    let (mut s,id)=scene(0);
    call(&mut s,"add_effect",json!({"clip_id":id,"kind":"grade","params":{"lift_r":-0.25,"gain_g":4.0}}));
    let before=sample(&s);
    assert!(before[0]<0.0 && before[1]>1.0,"fixture must contain signed HDR");
    let effect=call(&mut s,"add_effect",json!({"clip_id":id,"kind":"levels_individual_controls","params":{"rgb_rgb_out_white":0.5}}))["effect_id"].clone();
    let after=sample(&s);
    for i in 0..3 { assert!((after[i]-0.5*before[i]).abs()<2e-6,"{before:?} -> {after:?}"); }
    assert_eq!(after[3],before[3]);
    for param in ["clip_to_output_black","clip_to_output_white"] {
        call(&mut s,"set_effect_param",json!({"clip_id":id,"effect_id":effect,"param":param,"value":1.0}));
    }
    let clipped=sample(&s);
    assert!(clipped[0].abs()<1e-6 && (clipped[1]-0.5).abs()<1e-6,"explicit clipping still works: {clipped:?}");
}

#[test]
fn profile_converter_reads_actual_acescg_not_default_srgb() {
    let (mut s,id)=scene(3);
    let before=sample(&s);
    // Working AP1 to linear Rec.709 using independent native matrix oracle.
    let want=managed::mv(managed::conversion(3,0),[before[0] as f64,before[1] as f64,before[2] as f64]);
    call(&mut s,"add_effect",json!({"clip_id":id,"kind":"color_profile_converter","params":{"input_profile":0,"output_profile":1,"linearize_output_profile":1}}));
    let out=sample(&s);
    for i in 0..3 { assert!((out[i] as f64-want[i]).abs()<3e-5,"{out:?} vs {want:?}"); }
    assert_eq!(out[3],before[3]);
}
#[test]
fn camera_gamut_must_not_be_mislabeled_as_srgb_by_profile_converter() {
    let (mut s,id)=scene(5);
    call(&mut s,"add_effect",json!({"clip_id":id,"kind":"color_profile_converter"}));
    let Err(err)=render::render_frame(&s.project,0.5,&render::Cache::new()) else { panic!("unsupported current working profile accepted") };
    assert!(err.contains("camera gamut"), "{err}");
}

#[test]
fn bridged_extra_color_wrapper_fails_instead_of_silently_being_ignored() {
    let (mut s,id)=scene(0);
    let fx=call(&mut s,"add_effect",json!({"clip_id":id,"kind":"levels_individual_controls"}))["effect_id"].clone();
    call(&mut s,"set_effect_encoding",json!({"clip_id":id,"effect_id":fx,"gamut":0,"transfer":1}));
    let Err(e)=render::render_frame(&s.project,0.5,&render::Cache::new()) else { panic!("unsupported explicit color wrapper silently ignored") };
    assert!(e.contains("wrappers are not supported"),"{e}");
    call(&mut s,"set_effect_encoding",json!({"clip_id":id,"effect_id":fx,"clear":true}));
    assert!(render::render_frame(&s.project,0.5,&render::Cache::new()).is_ok());
}
