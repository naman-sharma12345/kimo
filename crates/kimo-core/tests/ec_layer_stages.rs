//! Real EffectCraft layer checkouts through project commands and the timeline compositor.
//! The expected pixels are arithmetic constants, not the output of rendering a second clip.
use kimo_core::{commands::{dispatch, Session}, effects::Frame, render};
use serde_json::{json, Value};

fn call(s: &mut Session, cmd: &str, args: Value) -> Value {
    dispatch(s, cmd, &args).unwrap_or_else(|e| panic!("{cmd}: {e}"))
}
fn scene() -> Session {
    let mut s = Session::new();
    call(&mut s, "project_set", json!({"width":16,"height":16,"fps":24}));
    call(&mut s, "set_color_pipeline", json!({"settings":{"enabled":true,"working_gamut":0}}));
    s
}
fn solid(s: &mut Session, start: f64, duration: f64, color: [f32;4]) -> String {
    let track = call(s, "add_track", json!({}))["track_id"].clone();
    call(s, "add_clip", json!({"track_id":track,"source_type":"solid","start":start,"duration":duration,"color":color}))["clip_id"].as_str().unwrap().into()
}
fn blend(s: &mut Session, id: &str, other: &str, stage: i32) -> String {
    call(s, "add_effect", json!({"clip_id":id,"kind":"blend","params":{"blend_with_layer_stage":stage},"strings":{"blend_with_layer":other}}))["effect_id"].as_str().unwrap().into()
}
fn set(s: &mut Session, id: &str, fx: &str, param: &str, val: i32) {
    call(s, "set_effect_param", json!({"clip_id":id,"effect_id":fx,"param":param,"value":val}));
}
fn render(s: &Session, t: f64) -> Result<Frame,String> {
    render::render_frame_opts(&s.project, t, &render::Cache::new(), true)
}
fn check(f: &Frame, x: usize, want: [f32;4]) {
    let i = (8*f.w+x)*4;
    for (u,v) in f.d[i..i+4].iter().zip(want) {
        assert!((u-v).abs()<3e-5, "pixel {x}: {:?} != {want:?}", &f.d[i..i+4]);
    }
}

#[test]
fn source_masks_and_effects_are_distinct_pre_transform_float_wires() {
    let mut s = scene();
    let donor = solid(&mut s, 0., 2., [0.,1.,0.,0.5]);
    // This layer is never placed over the foreground; its effects still see its own pixels.
    call(&mut s,"set_property",json!({"clip_id":donor,"property":"x","value":100}));
    call(&mut s,"set_property",json!({"clip_id":donor,"property":"opacity","value":0}));
    call(&mut s,"set_mask",json!({"clip_id":donor,"shape":"rect","cx":0.5,"cy":0.5,"w":0.5,"h":0.75,"feather":0}));
    call(&mut s,"add_effect",json!({"clip_id":donor,"kind":"grade","params":{"lift_r":-0.25,"gain_g":4}}));
    let receiver = solid(&mut s, 0., 2., [1.,0.,0.,1.]);
    let fx = blend(&mut s,&receiver,&donor,0);
    let f = render(&s, 1.).unwrap();
    for x in [1,8] { check(&f,x,[0.,0.5,0.,0.5]); }
    set(&mut s,&receiver,&fx,"blend_with_layer_stage",1);
    let f = render(&s, 1.).unwrap(); check(&f,1,[0.;4]); check(&f,8,[0.,0.5,0.,0.5]);
    for stage in [2,-1] {
        set(&mut s,&receiver,&fx,"blend_with_layer_stage",stage);
        let f = render(&s, 1.).unwrap();
        check(&f,1,[0.;4]); check(&f,8,[-0.125,2.,0.,0.5]);
    }
}

#[test]
fn offset_sampler_honors_stage_and_target_local_clock() {
    let mut s = scene();
    // Only the named sample is in the donor's interval; it is off the timeline at t=2.
    let donor = solid(&mut s, 0.5, 1., [0.,0.,0.,1.]);
    let grade = call(&mut s,"add_effect",json!({"clip_id":donor,"kind":"grade","params":{"lift_r":0}}))["effect_id"].clone();
    for (t,v) in [(0.,0.),(1.,0.8)] {
        call(&mut s,"set_keyframe",json!({"clip_id":donor,"effect_id":grade,"property":"lift_r","time":t,"value":v,"ease":"linear"}));
    }
    let receiver = solid(&mut s, 1., 2., [0.,0.,0.,1.]);
    let fx = call(&mut s,"add_effect",json!({"clip_id":receiver,"kind":"time_difference",
        "strings":{"target_layer":donor},"params":{"time_offset":-1,"target_layer_stage":2}}))["effect_id"].as_str().unwrap().to_owned();
    // t=2, offset=-1 -> donor at comp 1 or local 0.5 -> straight red 0.4.
    check(&render(&s,2.).unwrap(),8,[0.4,0.,0.,1.]);
    set(&mut s,&receiver,&fx,"target_layer_stage",0);
    check(&render(&s,2.).unwrap(),8,[0.,0.,0.,1.]);
    set(&mut s,&receiver,&fx,"target_layer_stage",1);
    check(&render(&s,2.).unwrap(),8,[0.,0.,0.,1.]);
}

#[test]
fn own_source_does_not_sample_prior_effects_and_cycles_are_diagnosed() {
    let mut s = scene();
    let id = solid(&mut s, 0., 2., [0.,1.,0.,1.]);
    call(&mut s,"add_effect",json!({"clip_id":id,"kind":"grade","params":{"gain_g":3}}));
    let fx = blend(&mut s,&id,&id,0);
    check(&render(&s,1.).unwrap(),8,[0.,1.,0.,1.]);
    set(&mut s,&id,&fx,"blend_with_layer_stage",2);
    let e = render(&s,1.).err().expect("recursive Effects & Masks accepted");
    assert!(e.contains("own running effect stack"), "{e}");
    set(&mut s,&id,&fx,"blend_with_layer_stage",0);
    check(&render(&s,1.).unwrap(),8,[0.,1.,0.,1.]);
    let other = solid(&mut s, 0., 2., [1.,0.,0.,1.]);
    blend(&mut s,&other,&id,2); blend(&mut s,&id,&other,2);
    let e = render(&s,1.).err().expect("two-layer cycle accepted");
    assert!(e.contains("recursive layer") || e.contains("depth"),"{e}");
}

#[test]
fn missing_named_layers_invalid_selectors_and_unavailable_backdrops_fail_closed() {
    let mut s = scene();
    let id = solid(&mut s, 0., 2., [0.,0.,0.,1.]);
    let fx = blend(&mut s,&id,"not-here",2);
    assert!(render(&s,1.).err().unwrap().contains("not in this composition"));
    set(&mut s,&id,&fx,"blend_with_layer_stage",3);
    assert!(render(&s,1.).err().unwrap().contains("blend_with_layer_stage"));
    call(&mut s,"remove_effect",json!({"clip_id":id,"effect_id":fx}));
    let tr = call(&mut s,"add_track",json!({}))["track_id"].clone();
    let adj = call(&mut s,"add_adjustment_layer",json!({"track_id":tr,"start":0,"duration":2}))["clip_id"].as_str().unwrap().to_owned();
    blend(&mut s,&id,&adj,0);
    assert!(render(&s,1.).err().unwrap().contains("adjustment layers do not have independent layer pixels"));
}

#[test]
fn deleting_layer_unbinds_only_actual_clip_references() {
    let mut s = scene();
    let a = solid(&mut s, 0., 2., [0.,1.,0.,1.]);
    let b = solid(&mut s, 0., 2., [1.,0.,0.,1.]);
    blend(&mut s,&b,&a,0);
    call(&mut s,"delete_clip",json!({"clip_id":a}));
    assert!(s.project.find_clip(&b).unwrap().effects[0].strings.get("blend_with_layer").is_none());
    assert!(s.project.dangling_refs().is_empty());
    check(&render(&s,1.).unwrap(),8,[1.,0.,0.,1.]);
}

#[test]
fn adjustment_can_sample_a_donors_graph_without_its_layer_opacity() {
    let mut s = scene();
    let donor = solid(&mut s,0.,2.,[1.,0.,0.,1.]);
    call(&mut s,"set_property",json!({"clip_id":donor,"property":"opacity","value":0}));
    call(&mut s,"add_vfx_graph",json!({"clip_id":donor,"fade":0,"graph":{
        "nodes":[{"id":"plate","type":"solid","params":{"color":[2.0,-0.25,0.5,1]}}],
        "output":"plate"
    }}));
    let _base = solid(&mut s,0.,2.,[0.,0.,1.,1.]);
    let tr = call(&mut s,"add_track",json!({}))["track_id"].clone();
    let adj = call(&mut s,"add_adjustment_layer",json!({"track_id":tr,"start":0,"duration":2}))["clip_id"].as_str().unwrap().to_owned();
    let fx = blend(&mut s,&adj,&donor,2);
    check(&render(&s,1.).unwrap(),8,[2.,-0.25,0.5,1.]);
    set(&mut s,&adj,&fx,"blend_with_layer_stage",0);
    check(&render(&s,1.).unwrap(),8,[1.,0.,0.,1.]);
}

#[test]
fn offset_layer_with_native_compressed_matte_uses_the_sampled_window() {
    use std::process::Command;
    let path = std::env::temp_dir().join(format!("kimo-ec-donor-matte-{}.mkv", std::process::id()));
    struct Temp(std::path::PathBuf);
    impl Drop for Temp { fn drop(&mut self) { let _ = std::fs::remove_file(&self.0); } }
    let _cleanup = Temp(path.clone());
    // White through frame 23, then black. FFV1 ensures no ambiguity at the cut.
    let r = Command::new("ffmpeg").args(["-nostdin","-v","error","-y","-f","lavfi","-i",
        "nullsrc=s=16x16:r=24,geq=lum='if(lt(N,24),235,16)':cb=128:cr=128",
        "-frames:v","96","-threads","1","-c:v","ffv1"]).arg(&path).output().unwrap();
    assert!(r.status.success(),"{}",String::from_utf8_lossy(&r.stderr));
    let mut s = scene();
    let media = call(&mut s,"import_media",json!({"path":path}))["asset_id"].clone();
    let tr = call(&mut s,"add_track",json!({}))["track_id"].clone();
    let matte = call(&mut s,"add_clip",json!({"source_type":"media","asset_id":media,"track_id":tr,"start":0,"duration":4}))["clip_id"].as_str().unwrap().to_owned();
    let donor = solid(&mut s,0.,4.,[1.,1.,1.,1.]);
    call(&mut s,"set_matte",json!({"clip_id":donor,"matte_clip_id":matte,"channel":"red"}));
    let receiver = solid(&mut s,0.,4.,[0.,0.,0.,1.]);
    call(&mut s,"add_effect",json!({"clip_id":receiver,"kind":"time_difference",
        "strings":{"target_layer":donor},"params":{"time_offset":-2.5,"target_layer_stage":2}}));
    let mut cache = render::Cache::new();
    render::prepare_at(&s.project,&mut cache,Some(3.)).unwrap();
    assert!(!cache.frames_of(&matte).unwrap().covers(12,12),"fixture must force an out-of-window dependency");
    let f = render::render_frame_opts(&s.project,3.,&cache,true).unwrap();
    let i=(8*f.w+8)*4;
    for v in &f.d[i..i+3] { assert!(*v>0.98,"expected white matte from frame 12, not black from frame 72; {:?}", &f.d[i..i+4]); }
}

#[test]
fn tiny_positive_coverage_can_still_carry_visible_scene_linear_light() {
    let mut s = scene();
    let donor = solid(&mut s,0.,2.,[0.,0.,0.,1.]);
    call(&mut s,"set_property",json!({"clip_id":donor,"property":"opacity","value":0}));
    // 2^20 radiance at 2^-22 coverage contributes 1/4 in an associated buffer.
    let a = 2f32.powi(-22);
    call(&mut s,"add_vfx_graph",json!({"clip_id":donor,"fade":0,"graph":{
        "nodes":[{"id":"plate","type":"solid","params":{"color":[1048576.,0.,0.,a]}}],
        "output":"plate"
    }}));
    let receiver = solid(&mut s,0.,2.,[0.,0.,0.,1.]);
    blend(&mut s,&receiver,&donor,2);
    let f = render(&s,1.).unwrap();
    check(&f,8,[0.25,0.,0.,a]);
    assert_eq!(f.d[(8*f.w+8)*4+3],a);
}

#[test]
fn graph_cannot_hide_a_timeline_layer_id_in_effect_parameters() {
    use kimo_core::vfx_graph::{interpret, parse_graph};
    let mut s = scene();
    let donor = solid(&mut s,0.,2.,[0.,1.,0.,1.]);
    let receiver = solid(&mut s,0.,2.,[1.,0.,0.,1.]);
    let mut graph = json!({"nodes":[{"id":"mix","type":"effect","inputs":{"source":"__frame__"},
        "params":{"effect_kind":"blend","blend_with_layer":donor,"blend_with_layer_stage":2}}],"output":"mix"});
    let err = dispatch(&mut s,"add_vfx_graph",&json!({"clip_id":receiver,"graph":graph})).unwrap_err();
    assert!(err.contains("timeline layer binding"),"{err}");
    // A library client can bypass the command validator by supplying a precomputed order.
    let g = parse_graph(&graph).unwrap();
    let err = interpret(&g,&["mix".into()],&Frame::new(1,1),None,0.,0).err().unwrap();
    assert!(err.contains("timeline layer binding"),"{err}");
    graph["nodes"][0]["params"].as_object_mut().unwrap().remove("blend_with_layer");
    call(&mut s,"add_vfx_graph",json!({"clip_id":receiver,"graph":graph}));
}
