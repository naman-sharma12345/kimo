//! A creative result must not depend on the engine approving an edit.
use kimo_core::{commands::{dispatch, registry_ref, Session}, observe};
use serde_json::json;

#[test]
fn registry_has_evidence_not_a_judge() {
    let names: Vec<_> = registry_ref().iter().map(|cmd| cmd.name).collect();
    for retired in ["review", "self_review", "apply_review_fixes"] {
        assert!(!names.contains(&retired));
        assert!(dispatch(&mut Session::new(), retired, &json!({})).is_err());
    }
    for kept in ["validate_timeline", "render_frame", "contact_sheet", "watch", "review_export"] {
        assert!(names.contains(&kept), "{kept}");
    }
}

#[test]
fn intentional_single_frame_black_is_preserved_and_measured() {
    let mut ss = Session::new();
    dispatch(&mut ss, "project_set", &json!({"width":64,"height":64,"fps":24})).unwrap();
    let t = dispatch(&mut ss, "add_track", &json!({})).unwrap()["track_id"].clone();
    let args = json!({"track_id":t,"source_type":"solid","start":0,"color":[0,0,0],"duration":1.0/24.0,"observe":"fast",
        "expect":[{"luma":[0,0.01],"at":0}]});
    let result = observe::wrap(&mut ss, &args, |ss, a| dispatch(ss, "add_clip", a)).unwrap();
    let obs = &result["observe"];
    assert_eq!(result["expect_passed"], 1);
    assert!(!obs["probes"].as_array().unwrap().is_empty(), "{obs}");
    assert_eq!(obs["probes"][0]["after"]["crushed"], 1.0);
    assert!(obs.get("findings").is_none() && obs.get("counts").is_none());
    assert!(ss.project.find_clip(result["clip_id"].as_str().unwrap()).is_some());
}

#[test]
fn reordering_overlapping_tracks_returns_changed_pixels() {
    let mut ss = Session::new();
    dispatch(&mut ss, "project_set", &json!({"width":64,"height":64,"fps":24})).unwrap();
    let mut tracks = vec![];
    for color in [[1,0,0], [0,0,1]] {
        let t = dispatch(&mut ss, "add_track", &json!({})).unwrap()["track_id"].clone();
        dispatch(&mut ss, "add_clip", &json!({"track_id":t,"source_type":"solid","start":0,"color":color,"duration":1})).unwrap();
        tracks.push(t);
    }
    let r = observe::wrap(&mut ss, &json!({"track_id":tracks[1],"index":0,"observe":"full"}),
        |ss, a| dispatch(ss, "set_track", a)).unwrap();
    assert_eq!(r["observe"]["touched"]["clips"].as_array().unwrap().len(), 2, "{r}");
    let sample = &r["observe"]["probes"][0];
    assert_eq!(sample["changed_share"], 1.0, "{sample}");
    assert_ne!(sample["before"]["luma"], sample["after"]["luma"]);

    // Track names do not alter pixels or audio and should not report false edits.
    let r = observe::wrap(&mut ss, &json!({"track_id":tracks[0],"name":"dialogue","observe":"numbers"}),
        |ss, a| dispatch(ss, "set_track", a)).unwrap();
    assert!(r.get("observe").is_none(), "{r}");
}

#[test]
fn solo_changes_report_the_other_tracks_affected() {
    let mut ss = Session::new();
    let a = dispatch(&mut ss,"add_track",&json!({})).unwrap()["track_id"].clone();
    let b = dispatch(&mut ss,"add_track",&json!({})).unwrap()["track_id"].clone();
    let clip = dispatch(&mut ss,"add_clip",&json!({"track_id":a,"source_type":"solid","start":0,"color":[1,0,0],"duration":3})).unwrap()["clip_id"].clone();
    let r = observe::wrap(&mut ss,&json!({"track_id":b,"solo":true,"observe":"numbers"}),|ss,a| dispatch(ss,"set_track",a)).unwrap();
    assert_eq!(r["observe"]["touched"]["clips"], json!([clip]));
    assert_eq!(r["observe"]["touched"]["spans"], json!([[0.0,3.0]]));
}
