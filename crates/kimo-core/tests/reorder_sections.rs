use kimo_core::commands::{dispatch,Session};
use serde_json::{json,Value};

fn c(s:&mut Session,n:&str,a:Value)->Value{
    dispatch(s,n,&a).unwrap_or_else(|e|panic!("{n}: {e}"))
}
fn fixture(s:&mut Session, track:&str,start:f64,duration:f64)->String{
    c(s,"add_clip",json!({"track_id":track,"source_type":"solid","start":start,"duration":duration,"color":[1.,0.2,0.]}))["clip_id"].as_str().unwrap().to_owned()
}
fn pj(s:&Session)->Value{serde_json::to_value(&s.project).unwrap()}

#[test]
fn moves_sections_on_every_track_with_one_history_step_and_stable_existing_ids(){
    let mut s=Session::new();
    c(&mut s,"project_set",json!({"width":160,"height":90,"fps":24}));
    let a=c(&mut s,"add_track",json!({"name":"picture"}))["track_id"].as_str().unwrap().to_owned();
    let b=c(&mut s,"add_track",json!({"name":"sound"}))["track_id"].as_str().unwrap().to_owned();
    let ids:Vec<_>=(0..4).map(|i|fixture(&mut s,&a,i as f64*2.,2.)).collect();
    let sound=fixture(&mut s,&b,0.,8.);
    c(&mut s,"set_meta",json!({"id":sound,"name":"room-tone"}));
    // Marker crosses both rearranged section boundaries.
    c(&mut s,"add_marker",json!({"time":1.,"duration":4.,"name":"scene review","color":"red"}));
    c(&mut s,"add_marker",json!({"time":2.5,"name":"sound cue"}));
    let initial=pj(&s);let n=s.undo.len();
    let ranges=json!([[48,96],[0,48],[96,192]]);
    let plan=c(&mut s,"reorder_timeline_sections",json!({"ranges":ranges,"dry_run":true}));
    assert_eq!(pj(&s),initial);assert_eq!(s.undo.len(),n);
    assert_eq!(plan["new_clip_pieces"],2);
    assert_eq!(plan["split_markers"],2);
    let r=c(&mut s,"reorder_timeline_sections",json!({"ranges":ranges,"expect_revision":plan["revision"]}));
    assert_eq!(r["moved_clips"],3);
    assert_eq!(s.undo.len(),n+1);
    for (i,&at) in [2.,0.,4.,6.].iter().enumerate(){assert_eq!(s.project.find_clip(&ids[i]).unwrap().start,at);}
    let mut clips=s.project.tracks[1].clips.clone();clips.sort_by(|a,b|a.start.total_cmp(&b.start));
    let actual:Vec<_>=clips.iter().map(|c|(c.start,c.duration,c.in_point)).collect();
    assert_eq!(actual,vec![(0.,2.,2.),(2.,2.,0.),(4.,4.,4.)]);
    assert_eq!(clips.iter().filter(|c|c.name.as_deref()==Some("room-tone")).count(),1);
    let markers=&s.project.markers;
    assert_eq!(markers.iter().find(|m|m.name=="sound cue").unwrap().time,0.5);
    assert_eq!(markers.iter().filter(|m|m.name=="scene review").map(|m|m.duration).sum::<f64>(),4.);
    let final_state=pj(&s);
    c(&mut s,"undo",json!({}));assert_eq!(pj(&s),initial);
    c(&mut s,"redo",json!({}));assert_eq!(pj(&s),final_state);
}
#[test]
fn preflight_rejects_overlap_gaps_locked_tracks_and_stale_revision_without_mutation(){
    let mut s=Session::new();let track=c(&mut s,"add_track",json!({}))["track_id"].as_str().unwrap().to_owned();
    c(&mut s,"project_set",json!({"fps":24}));fixture(&mut s,&track,0.,4.);
    let ranges=json!([[48,96],[0,48]]);
    let dry=c(&mut s,"reorder_timeline_sections",json!({"ranges":ranges,"dry_run":true}));
    c(&mut s,"add_marker",json!({"time":1.,"name":"changed"}));
    for bad in [json!({"ranges":[[0,24],[48,96]]}),json!({"ranges":[[0,50],[48,96]]}),json!({"ranges":[[0,97]]}),json!({"ranges":[[0,48.1],[48,96]]}),json!({"ranges":ranges,"expect_revision":dry["revision"]})] {
        let before=pj(&s);let undo=s.undo.len();assert!(dispatch(&mut s,"reorder_timeline_sections",&bad).is_err());assert_eq!(pj(&s),before);assert_eq!(s.undo.len(),undo);
    }
    c(&mut s,"set_track",json!({"track_id":track,"locked":true}));
    let before=pj(&s);let undo=s.undo.len();
    assert!(dispatch(&mut s,"reorder_timeline_sections",&json!({"ranges":ranges})).is_err());
    assert_eq!(pj(&s),before);assert_eq!(s.undo.len(),undo);
    c(&mut s,"reorder_timeline_sections",json!({"ranges":[[0,48],[48,96]]}));
    assert_eq!(pj(&s),before);assert_eq!(s.undo.len(),undo);
}
#[test]
fn whole_matte_and_parent_layers_can_move_together_cross_section_dependencies_are_rejected(){
    let mut s=Session::new();c(&mut s,"project_set",json!({"fps":24}));
    let t=c(&mut s,"add_track",json!({}))["track_id"].as_str().unwrap().to_owned();
    let a=fixture(&mut s,&t,0.,2.);let b=fixture(&mut s,&t,0.,2.);let later=fixture(&mut s,&t,2.,2.);
    s.project.find_clip_mut(&b).unwrap().parent=Some(a.clone());
    c(&mut s,"reorder_timeline_sections",json!({"ranges":[[48,96],[0,48]]}));
    assert_eq!(s.project.find_clip(&b).unwrap().parent.as_deref(),Some(a.as_str()));
    assert_eq!(s.project.find_clip(&a).unwrap().start,2.);
    s.project.find_clip_mut(&b).unwrap().parent=Some(later);
    let before=pj(&s);assert!(dispatch(&mut s,"reorder_timeline_sections",&json!({"ranges":[[48,96],[0,48]]})).is_err());assert_eq!(pj(&s),before);
}
#[test]
fn large_feature_clock_permutation_is_exact(){
    // Populate real clip records through the same copy-on-write structures
    // without thousands of public dispatch snapshots during fixture creation.
    let mut s=Session::new();c(&mut s,"project_set",json!({"fps":24}));
    let t=c(&mut s,"add_track",json!({}))["track_id"].as_str().unwrap().to_owned();
    let id=fixture(&mut s,&t,0.,6.);
    let base=s.project.find_clip(&id).unwrap().clone();
    for i in 1..1200 {
        let mut clip=base.clone();clip.id=s.project.gen_id("clip");clip.start=i as f64*6.;clip.in_point=i as f64;
        s.project.tracks[0].clips.push(std::sync::Arc::new(clip));
    }
    let initial=pj(&s);let order:Vec<_>=(0..1200).rev().map(|i|[i*144,(i+1)*144]).collect();
    let r=c(&mut s,"reorder_timeline_sections",json!({"ranges":order}));
    assert_eq!(r["duration_frames"],172800);assert_eq!(r["new_clip_pieces"],0);
    for (i,clip) in s.project.tracks[0].clips.iter().enumerate(){
        assert_eq!(clip.start,(1199-i) as f64*6.);
        if i>0 {assert_eq!(clip.in_point,i as f64)}
    }
    c(&mut s,"undo",json!({}));assert_eq!(pj(&s),initial);
}

#[test]
fn fractional_frame_rate_and_animated_clip_clock_are_preserved(){
    let mut s=Session::new();let fps=30000.0/1001.0;
    c(&mut s,"project_set",json!({"fps":fps}));
    let t=c(&mut s,"add_track",json!({}))["track_id"].as_str().unwrap().to_owned();
    let id=fixture(&mut s,&t,0.,180./fps);
    for (f,v) in [(0.,-70.),(64.,100.),(180.,-10.)]{
        c(&mut s,"set_keyframe",json!({"clip_id":id,"property":"x","time":f/fps,"value":v,"ease":"linear"}));
    }
    let original=s.project.find_clip(&id).unwrap().clone();
    c(&mut s,"reorder_timeline_sections",json!({"ranges":[[120,180],[0,60],[60,120]]}));
    let truth=(120..180).chain(0..120);
    for (out,src) in truth.enumerate(){
        let pts=(out as f64+0.5)/fps;
        let piece=s.project.tracks[0].clips.iter().find(|c|pts>=c.start&&pts<c.start+c.duration).unwrap();
        let lt=pts-piece.start;let expected=(src as f64+0.5)/fps;
        assert!((piece.in_point+piece.source_time(lt)-expected).abs()<1e-7);
        assert!((piece.props["x"].at(lt)-original.props["x"].at(expected)).abs()<1e-7);
    }
    assert_eq!(s.project.tracks[0].clips.len(),2,"adjacent sections retain original adjacency, so no extra split");
}
