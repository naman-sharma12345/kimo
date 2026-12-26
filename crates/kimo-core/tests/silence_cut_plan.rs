//! Exercise the same public dispatch used for MCP; do not mock the timeline.
use kimo_core::commands::{dispatch, Session};
use serde_json::{json, Value};

fn call(s: &mut Session, name: &str, a: Value) -> Value {
    dispatch(s, name, &a).unwrap_or_else(|e| panic!("{name}: {e}"))
}
fn setup() -> (Session, String) {
    let mut s = Session::new();
    let t = call(&mut s, "add_track", json!({}))["track_id"].as_str().unwrap().to_owned();
    call(&mut s, "add_clip", json!({"track_id":t,"source_type":"solid","color":[1,0,0],"start":0,"duration":10}));
    (s, t)
}
fn pj(s: &Session) -> Value { serde_json::to_value(&s.project).unwrap() }

#[test]
fn union_preview_matches_commit_and_one_undo_restores_the_input() {
    let (mut s, t) = setup();
    let before = pj(&s);
    let ranges = json!([[4,5],[2,4],[1,3],[1,3],[7,8],[10,12]]);
    let steps = s.undo.len();
    let plan = call(&mut s, "remove_silence_cuts", json!({"track_id":t,"ranges":ranges,"dry_run":true}));
    assert_eq!(plan["ranges"], json!([[1.,5.],[7.,8.]]));
    assert_eq!(plan["splice_times"], json!([1.,3.]));
    assert_eq!(plan["removed_seconds"], json!(5.));
    assert_eq!(pj(&s), before);
    assert_eq!(s.undo.len(), steps);
    let applied = call(&mut s, "remove_silence_cuts", json!({"track_id":t,"ranges":ranges}));
    assert_eq!(applied["ranges"], plan["ranges"]);
    assert_eq!(applied["removed"], json!(2));
    let tr = s.project.tracks.iter().find(|tr| tr.id == t).unwrap();
    let bounds: Vec<_> = tr.clips.iter().map(|c| (c.start,c.duration)).collect();
    assert_eq!(bounds, vec![(0.,1.), (1.,2.), (3.,2.)]);
    assert_eq!(s.undo.len(), steps + 1);
    let after = pj(&s);
    call(&mut s, "undo", json!({}));
    assert_eq!(pj(&s), before);
    call(&mut s, "redo", json!({}));
    assert_eq!(pj(&s), after);
}

#[test]
fn invalid_plan_is_atomic_even_when_a_later_range_is_valid() {
    let (mut s,t) = setup();
    let before = pj(&s);
    let steps = s.undo.len();
    for invalid in [json!([1]),json!("oops"),json!([1,2,3]),json!([1,"2"]),json!([-1,2]),json!([3,2])] {
        assert!(dispatch(&mut s, "remove_silence_cuts", &json!({"track_id":t,"ranges":[invalid,[7,8]]})).is_err());
        assert_eq!(pj(&s),before);
        assert_eq!(s.undo.len(),steps);
    }
    assert!(dispatch(&mut s,"remove_silence_cuts",&json!({"track_id":t,"ranges":[],"dry_run":1})).is_err());
    let r=call(&mut s,"remove_silence_cuts",json!({"track_id":t,"ranges":[[11,25]]}));
    assert_eq!(r["no_history"],json!(true));
    assert_eq!(pj(&s),before);
    assert_eq!(s.undo.len(),steps);
    call(&mut s, "set_track",json!({"track_id":t,"locked":true}));
    let locked=pj(&s);
    assert!(dispatch(&mut s,"remove_silence_cuts",&json!({"track_id":t,"ranges":[[0,1]]})).is_err());
    assert_eq!(pj(&s),locked);
}

#[test]
fn only_the_new_join_gets_fades() {
    let (mut s,t)=setup();
    call(&mut s,"add_clip",json!({"track_id":t,"source_type":"solid","color":[0,0,1],"start":10,"duration":1}));
    // Pure edit test: mark generators as media (the de-click helper reads the
    // source class, not the asset file). The stdio proof uses real decoded media.
    let tr=s.project.tracks.iter_mut().find(|tr|tr.id==t).unwrap();
    for c in &mut tr.clips {
        std::sync::Arc::make_mut(c).source=kimo_core::model::Source::Media {asset:"fixture".into()};
    }
    let r=call(&mut s,"remove_silence_cuts",json!({"track_id":t,"ranges":[[2,3]]}));
    let mut clips:Vec<_>=s.project.tracks.iter().find(|tr|tr.id==t).unwrap().clips.iter().collect();
    clips.sort_by(|a,b|a.start.total_cmp(&b.start));
    assert_eq!(r["crossfaded_cuts"],1);
    assert!(clips[0].audio.fade_out>0. && clips[1].audio.fade_in>0.);
    assert_eq!(clips[1].audio.fade_out,0.);
    assert_eq!(clips[2].audio.fade_in,0.);
}

#[test]
fn source_clock_matches_an_independent_frame_mask_across_disordered_plans() {
    let mut seed = 0xba5e_u32;
    let mut next = || {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        seed
    };
    let fps = 24.;
    for _case in 0..64 {
        let (mut s, t) = setup();
        let mut keep = [true; 240];
        let mut ranges = Vec::new();
        for _ in 0..6 + next() % 20 {
            let a = next() as usize % keep.len();
            let b = (a + 1 + next() as usize % 24).min(keep.len());
            keep[a..b].fill(false);
            let range = [a as f64 / fps, b as f64 / fps];
            ranges.push(range);
            if next() % 3 == 0 { ranges.push(range); }
        }
        let r = call(&mut s, "remove_silence_cuts", json!({"track_id":t,"ranges":ranges}));
        let expected: Vec<_> = (0..240).filter(|&i| keep[i]).collect();
        assert!((r["removed_seconds"].as_f64().unwrap() * fps - (240 - expected.len()) as f64).abs() < 1e-6);
        let track = s.project.tracks.iter().find(|tr| tr.id == t).unwrap();
        for (out_frame, source) in expected.into_iter().enumerate() {
            let time = (out_frame as f64 + 0.5) / fps;
            let mut hits = track.clips.iter().filter(|c| c.start <= time && time < c.start + c.duration);
            let c = hits.next().expect("gap in retained output");
            assert!(hits.next().is_none(), "overlapping output spans");
            let actual = (c.in_point + c.source_time(time - c.start)) * fps;
            assert!((actual - (source as f64 + 0.5)).abs() < 1e-6, "out {out_frame}: got {actual}, expected center of {source}");
        }
    }
}
