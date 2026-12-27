//! Actual named-input stale-cache regression, plus generation-local reuse.
use super::*;
use crate::commands::{dispatch,Session};
use serde_json::json;
#[test]
fn named_dependency_opacity_edit_must_not_reuse_old_silhouette_across_prepared_caches(){
    let mut s=Session::new();
    dispatch(&mut s,"project_set",&json!({"width":64,"height":32,"fps":24})).unwrap();
    let mut clip=Vec::new();
    for color in [[1.,1.,1.],[0.7,0.25,0.12]]{
        let track=dispatch(&mut s,"add_track",&json!({})).unwrap()["track_id"].clone();
        clip.push(dispatch(&mut s,"add_clip",&json!({"track_id":track,"source_type":"solid",
            "color":color,"start":0,"duration":2})).unwrap()["clip_id"].as_str().unwrap().to_owned());
    }
    let (matte,owner)=(&clip[0],&clip[1]);
    let graph=json!({"nodes":[
        {"id":"matte","type":"input"},
        {"id":"output","type":"mask_apply","inputs":{"source":"__frame__","mask":"matte"},"params":{"channel":"alpha"}}
    ],"output":"output"});
    dispatch(&mut s,"add_vfx_graph",&json!({"clip_id":owner,"graph":graph,
        "clip_inputs":{"matte":matte},"mix":1,"fade":0,"hide_inputs":true})).unwrap();
    let tr=dispatch(&mut s,"add_track",&json!({})).unwrap()["track_id"].clone();
    dispatch(&mut s,"add_emitter",&json!({"track_id":tr,"start":0,"duration":2,
        "config":{"shape":"layer","emit_clip":owner,"emit_follow":true,"rate":20}})).unwrap();
    let before_owner=serde_json::to_vec(s.project.find_clip(owner).unwrap()).unwrap();
    let t=0.375;
    let idx=32+16*64;
    let mut before_cache=Cache::new();
    prepare_at(&s.project,&mut before_cache,Some(t)).unwrap();
    let fresh_before=render_clip_alone(&s.project,owner,t,&before_cache).expect("actual checked layer");
    assert!(fresh_before.d[idx*4+3]>0.99);
    // Unadmitted direct/preview rendering gets exact fresh silhouettes,
    // not retained optional planes that can starve a later history bin.
    let (_,_,unadmitted)=silhouette_alpha(&s.project,owner,t,&before_cache).unwrap();
    let (_,_,fresh)=silhouette_alpha(&s.project,owner,t,&before_cache).unwrap();
    assert!(!std::sync::Arc::ptr_eq(&unadmitted,&fresh));
    assert_eq!(&*unadmitted,&*fresh);
    let cold_frame=render_frame_opts(&s.project,t,&before_cache,true).unwrap();
    let plan=compose_plan(&s.project,&before_cache,has_static_sources(&s.project),frame_buffers(&s.project),8,1,1);
    assert_eq!(plan,(1,1),"admitted one-frame test must fit");
    let (_,_,warm)=silhouette_alpha(&s.project,owner,t,&before_cache).expect("warm silhouette");
    assert_eq!(warm[idx].to_bits(),fresh_before.d[idx*4+3].to_bits());
    // A useful same-generation hit must actually retain the same immutable
    // alpha allocation, including an exact Cache::snapshot.
    let (_,_,hit)=silhouette_alpha(&s.project,owner,t,&before_cache).unwrap();
    assert!(std::sync::Arc::ptr_eq(&warm,&hit),"audited prepared-generation hit absent");
    let warmed_frame=render_frame_opts(&s.project,t,&before_cache,true).unwrap();
    assert_eq!(cold_frame.d,warmed_frame.d,"warming optional generation changed a complete follow frame");
    let snap=before_cache.snapshot();
    let (_,_,hit)=silhouette_alpha(&s.project,owner,t,&snap).unwrap();
    assert!(std::sync::Arc::ptr_eq(&warm,&hit),"exact snapshot lost useful reuse");
    let request=silhouette_memo::Request::new(&s.project,&before_cache,std::iter::once(owner.as_str()));
    for i in 0..12{
        let time=i as f64/24.;
        let (_,_,a)=request.alpha(owner,time).unwrap();
        let (_,_,b)=request.alpha(owner,time).unwrap();
        assert!(std::sync::Arc::ptr_eq(&a,&b),"repeated historical bin was rerendered");
    }

    dispatch(&mut s,"set_property",&json!({"clip_id":matte,"property":"opacity","value":0.25})).unwrap();
    // Change the named dependency, not the original cached render owner's
    // own properties, source, effect stack or local time.
    assert_eq!(before_owner,serde_json::to_vec(s.project.find_clip(owner).unwrap()).unwrap());
    let mut after_cache=Cache::new();
    prepare_at(&s.project,&mut after_cache,Some(t)).unwrap();
    let fresh_after=render_clip_alone(&s.project,owner,t,&after_cache).expect("actual edited layer");
    assert!((fresh_after.d[idx*4+3]-0.25).abs()<1e-6,"fixture did not edit real bound matte");
    let (_,_,mutated_old_cache)=silhouette_alpha(&s.project,owner,t,&before_cache).unwrap();
    assert_eq!(mutated_old_cache[idx].to_bits(),fresh_after.d[idx*4+3].to_bits(),
        "direct render against older prepared cache reused changed project");
    assert_eq!(compose_plan(&s.project,&after_cache,has_static_sources(&s.project),frame_buffers(&s.project),8,1,1),(1,1));
    let (_,_,after)=silhouette_alpha(&s.project,owner,t,&after_cache).expect("edited silhouette");
    eprintln!("ACTUAL warm silhouette alpha {}, independently rendered edited alpha {}, cached edited alpha {}",
        warm[idx],fresh_after.d[idx*4+3],after[idx]);
    assert!(!std::sync::Arc::ptr_eq(&warm,&after));
    let old_generation=after.clone();
    prepare_at(&s.project,&mut after_cache,Some(t)).unwrap();
    let (_,_,new_generation)=silhouette_alpha(&s.project,owner,t,&after_cache).unwrap();
    assert!(!std::sync::Arc::ptr_eq(&old_generation,&new_generation),"prepare failed to invalidate old generation");
    assert_eq!(&*new_generation,&*after);
    assert_eq!(&*after,&fresh_after.d.chunks_exact(4).map(|p|p[3]).collect::<Vec<_>>(),
        "edited dependency returned an old silhouette from an unrelated prepared cache");
}
