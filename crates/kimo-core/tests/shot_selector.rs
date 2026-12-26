//! Shot-scoped editing must never silently edit a bounded read page.
//! Make the 101st matched shot the regression, and verify long windows at real cut boundaries.
use kimo_core::commands::{dispatch, Session};
use serde_json::{json, Value};
use std::sync::Arc;

fn call(s: &mut Session, name: &str, args: Value) -> Value {
    dispatch(s, name, &args).unwrap_or_else(|e| panic!("{name}: {e}"))
}

fn bytes(s: &Session) -> Vec<u8> { serde_json::to_vec(&s.project).unwrap() }

fn fixture(n: usize) -> Session {
    let mut s = Session::new();
    call(&mut s, "project_set", json!({"width":192,"height":108,"fps":24}));
    let tr = call(&mut s, "add_track", json!({}))["track_id"].clone();
    call(&mut s, "set_meta", json!({"target":"track","id":tr,"name":"Picture"}));
    call(&mut s, "add_clip", json!({"track_id":tr,"source_type":"solid","color":[0.2,0.3,0.4],"start":0,"duration":2}));
    let template = s.project.tracks[0].clips[0].as_ref().clone();
    s.project.tracks[0].clips = (0..n).map(|i| {
        let mut c = template.clone();
        c.id = format!("shot{i:04}");
        c.name = Some(format!("scene{:02}_shot{:02}", i/25, i%25));
        c.role = Some("picture".into());
        c.start = (i*2) as f64;
        c.tags = vec!["narrative".into()];
        Arc::new(c)
    }).collect();
    s.project.recompute_next_id();
    s
}

fn selector(q: Value) -> Value {
    json!({"return":"minimal","ops":[{"foreach":{"var":"c","in":{"find":q}},
        "ops":[{"tool":"set_meta","args":{"id":"{{c}}","add_tags":["new_look"]}}]}]})
}

fn err(s: &mut Session, tool: &str, args: Value) -> String { dispatch(s, tool, &args).unwrap_err() }

fn summary_ids(v: &Value) -> Vec<String> {
    v["tracks_bottom_to_top"].as_array().unwrap().iter()
        .flat_map(|t| t["clips"].as_array().unwrap().iter().map(|c| c["id"].as_str().unwrap().to_string()))
        .collect()
}

fn find_ids(v: &Value) -> Vec<String> {
    v["matches"].as_array().unwrap().iter().map(|c| c["id"].as_str().unwrap().to_string()).collect()
}

#[test]
fn exhaustive_find_batch_applies_150_and_one_undo_restores_exact_bytes() {
    let mut s = fixture(150);
    let before = bytes(&s);
    let history = s.undo.len();
    let first = call(&mut s, "find", json!({"tag":"narrative"}));
    assert_eq!(first["count"], 100);
    assert_eq!(first["total"], 150);
    let mut args = selector(json!({"tag":"narrative"}));
    args["expect_revision"] = first["revision"].clone();
    let applied = call(&mut s, "batch", args);
    assert_eq!(applied["count"], 150);
    assert_eq!(call(&mut s, "find", json!({"tag":"new_look"}))["total"], 150);
    assert_eq!(s.undo.len(), history + 1);
    call(&mut s, "undo", json!({}));
    assert_eq!(bytes(&s), before);
}

#[test]
fn exhaustive_selectors_never_truncate_or_accept_invalid_filters() {
    let mut s = fixture(620);
    let before = bytes(&s);
    let hist = s.undo.len();
    // Prepend an actual mutation to prove preflight failure means nothing, even for non-atomic requests.
    let mut args = selector(json!({"tag":"narrative"}));
    args["atomic"] = json!(false);
    args["ops"].as_array_mut().unwrap().insert(0, json!({"tool":"set_meta","args":{"id":"shot0000","name":"bad_partial"}}));
    let why = err(&mut s, "batch", args);
    assert!(why.contains("matched 620") && why.contains("only 500") && why.contains("no ops ran"), "{why}");
    for q in [
        json!({"tag":"narrative","limit":3}),
        json!({"tag":"narrative","offset":1}),
        json!({"tagg":"narrative"}),
        json!({"kind":"track","tag":"narrative"}),
        json!({"kind":1}),
        json!({"track":"missing"}),
        json!({"range_mode":"half_open"}),
    ] { assert!(dispatch(&mut s,"batch",&selector(q)).is_err()); }
    assert_eq!(bytes(&s), before);
    assert_eq!(s.undo.len(), hist);
    // An explicit list of ids from a reviewed page is an intentional subset.
    let p = call(&mut s, "find", json!({"tag":"narrative","limit":3}));
    let plan = json!({"expect_revision":p["revision"],"ops":[{"foreach":{"var":"c","in":find_ids(&p)},
        "ops":[{"tool":"set_meta","args":{"id":"{{c}}","add_tags":["new_look"]}}]}]});
    call(&mut s,"batch",plan);
    assert_eq!(call(&mut s,"find",json!({"tag":"new_look"}))["total"],3);
}

#[test]
fn stable_revision_pagination_across_620_shots_and_scoped_summary() {
    let mut s = fixture(620);
    let mut ids = Vec::new();
    let mut q = json!({"tag":"narrative","limit":100});
    loop {
        let r = call(&mut s,"find",q.clone());
        ids.extend(find_ids(&r));
        assert_eq!(r["total"],620);
        if r["next_offset"].is_null() { assert_eq!(r["truncated"],false); break; }
        assert_eq!(r["truncated"],true);
        q["offset"] = r["next_offset"].clone();
        q["expect_revision"] = r["revision"].clone();
    }
    assert_eq!(ids,(0..620).map(|i|format!("shot{i:04}")).collect::<Vec<_>>());
    let all = call(&mut s,"timeline_summary",json!({}));
    assert_eq!(summary_ids(&all).len(),620);
    assert!(all.get("revision").is_none(), "legacy shape stays intact");
    let mut q = json!({"track":"@Picture","time_range":[20,40],"limit":5});
    let p = call(&mut s,"timeline_summary",q.clone());
    assert_eq!(p["total"],10);
    assert_eq!(p["count"],5);
    assert_eq!(p["duration"],1240.0);
    assert_eq!(summary_ids(&p),ids[10..15]);
    assert!(serde_json::to_string(&p).unwrap().len() < serde_json::to_string(&all).unwrap().len()/15);
    q["offset"] = p["next_offset"].clone();
    q["expect_revision"] = p["revision"].clone();
    let p2 = call(&mut s,"timeline_summary",q.clone());
    assert_eq!(summary_ids(&p2),ids[15..20]);
    assert!(p2["next_offset"].is_null());
    let before = bytes(&s);
    assert!(err(&mut s,"find",json!({"offset":100})).contains("project_drift"));
    assert!(err(&mut s,"timeline_summary",json!({"limitt":5})).contains("invalid_filter"));
    assert_eq!(bytes(&s),before);
    call(&mut s,"set_meta",json!({"id":"shot0000","name":"changed"}));
    assert!(err(&mut s,"timeline_summary",q).contains("project_drift"));
    assert!(err(&mut s,"find",json!({"offset":5,"expect_revision":p["revision"]})).contains("project_drift"));
    let mut stale = selector(json!({"tag":"narrative"})); stale["expect_revision"]=p["revision"].clone();
    assert!(err(&mut s,"batch",stale.clone()).contains("project_drift"));
    stale["expand_only"]=json!(true);
    assert!(err(&mut s,"batch",stale).contains("project_drift"));
}

#[test]
fn touching_cuts_half_open_mode_and_legacy_inclusive_are_explicit() {
    let mut s = fixture(25);
    let r = call(&mut s,"find",json!({"time_range":[20,22]}));
    assert_eq!(find_ids(&r),vec!["shot0009","shot0010","shot0011"]);
    let r = call(&mut s,"find",json!({"time_range":[20,22],"range_mode":"half_open"}));
    assert_eq!(find_ids(&r),vec!["shot0010"]);
    let r = call(&mut s,"timeline_summary",json!({"time_range":[20,22]}));
    assert_eq!(summary_ids(&r),vec!["shot0010"]);
    let r = call(&mut s,"timeline_summary",json!({"time_range":[20,22],"range_mode":"inclusive"}));
    assert_eq!(summary_ids(&r),vec!["shot0009","shot0010","shot0011"]);
    let r = call(&mut s,"find",json!({"time_range":[22,22],"range_mode":"half_open"}));
    assert_eq!(r["count"],0);
    // At 24 fps the first clip is [4/24, 5/24) and should not match the next frame.
    let prev = Arc::make_mut(&mut s.project.tracks[0].clips[0]); prev.start=4./24.;prev.duration=1./24.;
    let next = Arc::make_mut(&mut s.project.tracks[0].clips[1]); next.start=5./24.;next.duration=1./24.;
    let r = call(&mut s,"find",json!({"time_range":[5./24.,6./24.],"range_mode":"half_open"}));
    assert_eq!(find_ids(&r),vec!["shot0001"]);
    let r = call(&mut s,"timeline_summary",json!({"time_range":[5./24.,6./24.]}));
    assert_eq!(r["tracks_bottom_to_top"][0]["clips"][0]["start"], json!(5./24.));
}

#[test]
fn scoped_rehearsal_is_not_a_history_entry_or_a_live_mutation() {
    let mut s=fixture(25);
    let before=bytes(&s);
    let hist=s.undo.len();
    let mut args=selector(json!({"tag":"narrative"}));
    args["expand_only"]=json!(true);
    let r=call(&mut s,"batch",args.clone());
    assert_eq!(r["count"],25);
    assert!(r["revision"].is_string());
    assert_eq!(bytes(&s),before);
    assert_eq!(s.undo.len(),hist);
    args["expand_only"]=json!(false); args["dry_run"]=json!(true);
    args["expect_revision"]=r["revision"].clone();
    call(&mut s,"batch",args.clone());
    assert_eq!(bytes(&s),before);
    assert_eq!(s.undo.len(),hist);
    args["dry_run"]=json!("true");
    assert!(err(&mut s,"batch",args).contains("dry_run must be a boolean"));
    assert_eq!(bytes(&s),before);
    assert_eq!(s.undo.len(),hist);
}
