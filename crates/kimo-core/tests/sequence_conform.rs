//! Studio conform: simultaneous source-family swaps in a live timeline and
//! explicitly selected canonical DAG, exact picture/PCM and one undo entry.
use kimo_core::{
    commands::{dispatch, Session},
    model::Source,
    render,
};
use serde_json::{json, Value};
use std::{fs, path::PathBuf};
fn op(s: &mut Session, n: &str, a: Value) -> Value {
    dispatch(s, n, &a).unwrap_or_else(|e| panic!("{n}: {e}"))
}
fn id(v: &Value, k: &str) -> String {
    v[k].as_str().unwrap().to_owned()
}
fn session() -> Session {
    let mut s = Session::new();
    op(
        &mut s,
        "project_set",
        json!({"width":64,"height":64,"fps":24,"render_quality":"current","auto_motion_blur":0}),
    );
    s
}
fn track(s: &mut Session) -> String {
    id(&op(s, "add_track", json!({})), "track_id")
}
fn blank(s: &mut Session, name: &str) -> (String, String) {
    let a = op(s, "create_sequence_source", json!({"name":name}));
    (
        id(&a, "sequence_id"),
        a["track_ids"][0].as_str().unwrap().to_owned(),
    )
}
fn pixel(s: &mut Session, t: f64) -> [f32; 3] {
    render::prepare_range(&s.project, &mut s.cache, t, t).unwrap();
    let f = render::render_frame(&s.project, t, &s.cache).unwrap();
    [f.d[0], f.d[1], f.d[2]]
}
fn bad(s: &mut Session, n: &str, a: Value, needle: &str) {
    let before = serde_json::to_vec(&s.project).unwrap();
    let h = (s.undo.len(), s.redo.len(), s.project.next_id);
    let e = dispatch(s, n, &a).expect_err(n);
    assert!(e.contains(needle), "{n}: {e}");
    assert_eq!(serde_json::to_vec(&s.project).unwrap(), before);
    assert_eq!((s.undo.len(), s.redo.len(), s.project.next_id), h);
}
struct Temp(PathBuf);
impl Temp {
    fn new() -> Self {
        let d = std::env::temp_dir().join(format!(
            "kimo-batch-conform-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&d).unwrap();
        Self(d)
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
struct Root {
    sequence: String,
    instance: String,
    track: String,
}
fn source(s: &mut Session, d: &Temp, name: &str, start: f64, color: [f64; 3], amp: f32) -> Root {
    let wav = d.0.join(format!("{name}.wav"));
    let mut audio = vec![0f32; 96000];
    for i in [12000usize, 30000] {
        audio[2 * i] = amp;
        audio[2 * i + 1] = -amp / 2.;
    }
    kimo_core::audio::write_wav(wav.to_str().unwrap(), &audio).unwrap();
    let v = track(s);
    let a = track(s);
    let pic = id(
        &op(
            s,
            "add_clip",
            json!({"track_id":v,"source_type":"solid","start":start,"duration":1,"color":color}),
        ),
        "clip_id",
    );
    let asset = id(&op(s, "import_media", json!({"path":wav})), "asset_id");
    let pcm = id(
        &op(
            s,
            "add_audio_clip",
            json!({"asset_id":asset,"track_id":a,"start":start,"duration":1}),
        ),
        "clip_id",
    );
    let group = id(
        &op(s, "group_clips", json!({"clip_ids":[pic,pcm]})),
        "clip_id",
    );
    let seq = id(
        &op(
            s,
            "publish_sequence_source",
            json!({"clip_id":group,"name":name}),
        ),
        "sequence_id",
    );
    op(
        s,
        "define_sequence_control",
        json!({"sequence_id":seq,"control_id":"accent","label":"Accent","target":{"kind":"color","clip_id":pic,"slot":"solid"}}),
    );
    let root_track = s
        .project
        .tracks
        .iter()
        .find(|t| t.clips.iter().any(|c| c.id == group))
        .unwrap()
        .id
        .clone();
    Root {
        sequence: seq,
        instance: group,
        track: root_track,
    }
}
fn pair(a: &str, b: &str) -> Value {
    json!({"old_sequence_id":a,"new_sequence_id":b})
}
fn plan(s: &mut Session, req: Value) -> Value {
    let before = serde_json::to_vec(&s.project).unwrap();
    let h = (s.undo.len(), s.redo.len(), s.project.next_id);
    let p = op(s, "plan_sequence_conform", req);
    assert_eq!(serde_json::to_vec(&s.project).unwrap(), before);
    assert_eq!((s.undo.len(), s.redo.len(), s.project.next_id), h);
    p
}
fn apply_args(mut req: Value, p: &Value) -> Value {
    req["expected_plan_sha256"] = p["plan_sha256"].clone();
    req
}
fn geom(s: &Session, id: &str) -> (u64, u64, u64, u64) {
    let c = s.project.find_clip(id).unwrap();
    (
        c.start.to_bits(),
        c.in_point.to_bits(),
        c.duration.to_bits(),
        c.speed.to_bits(),
    )
}
fn source_id(s: &Session, id: &str) -> String {
    let Source::Precomp {
        sequence_id: Some(id),
        ..
    } = &s.project.find_clip(id).unwrap().source
    else {
        panic!()
    };
    id.clone()
}
#[test]
fn simultaneous_conform_preserves_all_edit_clocks_template_values_and_historical_graphs() {
    let d = Temp::new();
    let mut s = session();
    let a = source(&mut s, &d, "A", 0., [1., 0., 0.], 0.125);
    let b = source(&mut s, &d, "B", 1.5, [0., 0., 1.], 0.25);
    let work = track(&mut s);
    let (parent, local) = blank(&mut s, "Assembled cut");
    let authored_child = id(
        &op(
            &mut s,
            "place_sequence_instance",
            json!({"sequence_id":a.sequence,"parent_sequence_id":parent,"track_id":local,"start":0,"duration":1}),
        ),
        "clip_id",
    );
    let p_inst = id(
        &op(
            &mut s,
            "place_sequence_instance",
            json!({"sequence_id":parent,"track_id":work,"start":3.,"duration":1.}),
        ),
        "clip_id",
    );
    let a2 = id(
        &op(
            &mut s,
            "place_sequence_instance",
            json!({"sequence_id":a.sequence,"track_id":work,"start":5.,"source_in":0.5,"duration":0.5}),
        ),
        "clip_id",
    );
    let a3 = id(
        &op(
            &mut s,
            "place_sequence_instance",
            json!({"sequence_id":a.sequence,"track_id":work,"start":6.,"source_in":0.25,"duration":0.75,"overrides":{"accent":[0,1,0]}}),
        ),
        "clip_id",
    );
    op(
        &mut s,
        "save_sequence_revision",
        json!({"sequence_id":parent,"label":"Before turnover"}),
    );

    let ids = [
        a.instance.clone(),
        b.instance.clone(),
        p_inst.clone(),
        a2.clone(),
        a3.clone(),
    ];
    let geoms = ids.iter().map(|id| geom(&s, id)).collect::<Vec<_>>();
    let times = [0.25, 1.75, 3.25, 5.125, 6.375];
    let red = [1., 0., 0.];
    let blue = [0., 0., 1.];
    let green = [0., 1., 0.];
    assert_eq!(
        times.map(|t| pixel(&mut s, t)),
        [red, blue, red, red, green]
    );
    let before = kimo_core::audio::mix_strict(&s.project).unwrap();
    assert!((before[2 * 12000] - 0.125).abs() < 1e-3);
    assert!((before[2 * 84000] - 0.25).abs() < 1e-3);

    // Timeline only never edits a source-to-source child definition.
    let timeline_req = json!({"mappings":[pair(&a.sequence,&b.sequence)],"scope":"timeline"});
    let dry = plan(&mut s, timeline_req.clone());
    assert_eq!(dry["admissible"], true);
    assert_eq!(dry["usage_total"], 3);
    assert_eq!(dry["changed_canonical_sources"], json!([]));
    let first_page = plan(
        &mut s,
        json!({"mappings":[pair(&a.sequence,&b.sequence)],"scope":"timeline","offset":1,"limit":1}),
    );
    assert_eq!(first_page["plan_sha256"], dry["plan_sha256"]);
    assert_eq!(first_page["usages"].as_array().unwrap().len(), 1);
    assert_eq!(first_page["truncated"], true);
    op(
        &mut s,
        "set_property",
        json!({"clip_id":a2,"property":"opacity","value":0.95}),
    );
    bad(
        &mut s,
        "apply_sequence_conform",
        apply_args(timeline_req.clone(), &dry),
        "stale sequence conform plan",
    );
    op(&mut s, "undo", json!({}));

    // A blocked row must not let other ready rows leak into the project.
    op(
        &mut s,
        "set_track",
        json!({"track_id":a.track,"locked":true}),
    );
    let blocked = plan(&mut s, timeline_req.clone());
    assert_eq!(blocked["admissible"], false);
    assert!(blocked["blocked_usages"].as_u64().unwrap() >= 1);
    bad(
        &mut s,
        "apply_sequence_conform",
        apply_args(timeline_req.clone(), &blocked),
        "locked",
    );
    op(
        &mut s,
        "set_track",
        json!({"track_id":a.track,"locked":false}),
    );

    let selected =
        json!({"mappings":[pair(&a.sequence,&b.sequence)],"scope":"timeline","instance_ids":[a2]});
    assert_eq!(plan(&mut s, selected.clone())["usage_total"], 1);
    // An externally named projected layer cannot disappear merely because
    // the outer instance ID is kept. Stream binding check sees exact tokens.
    let Source::Precomp { tracks, .. } = &s.project.find_clip(&a2).unwrap().source else {
        panic!()
    };
    let inner = tracks
        .iter()
        .flat_map(|t| &t.clips)
        .next()
        .unwrap()
        .id
        .clone();
    s.project.find_clip_mut(&a2).unwrap().tags.push(inner);
    let external = plan(&mut s, selected.clone());
    assert_eq!(external["admissible"], false);
    bad(
        &mut s,
        "apply_sequence_conform",
        apply_args(selected, &external),
        "external bindings",
    );
    s.project.find_clip_mut(&a2).unwrap().tags.clear();

    let (short, short_track) = blank(&mut s, "No handles");
    op(
        &mut s,
        "edit_sequence_source",
        json!({"sequence_id":short,"edits":[{"tool":"add_clip","args":{"track_id":short_track,"source_type":"solid","start":0,"duration":0.25,"color":[0,0,0]}}]}),
    );
    let too_short =
        json!({"mappings":[pair(&a.sequence,&short)],"scope":"timeline","instance_ids":[a2]});
    let short_plan = plan(&mut s, too_short.clone());
    assert_eq!(short_plan["admissible"], false);
    bad(
        &mut s,
        "apply_sequence_conform",
        apply_args(too_short, &short_plan),
        "too short",
    );
    let (q, qt) = blank(&mut s, "Cycle candidate");
    op(
        &mut s,
        "place_sequence_instance",
        json!({"sequence_id":short,"parent_sequence_id":q,"track_id":qt,"start":0,"duration":0.25}),
    );
    let cyclic = json!({"mappings":[pair(&short,&q)],"scope":"all"});
    let cycle = plan(&mut s, cyclic.clone());
    assert_eq!(cycle["admissible"], false);
    bad(
        &mut s,
        "apply_sequence_conform",
        apply_args(cyclic, &cycle),
        "sequence cycle",
    );

    let swap = json!({"mappings":[pair(&a.sequence,&b.sequence),pair(&b.sequence,&a.sequence)],"scope":"all"});
    op(
        &mut s,
        "edit_sequence_source",
        json!({"sequence_id":parent,"edits":[{"tool":"set_track","args":{"track_id":local,"locked":true}}]}),
    );
    let canonical_lock = plan(&mut s, swap.clone());
    assert_eq!(canonical_lock["admissible"], false);
    bad(
        &mut s,
        "apply_sequence_conform",
        apply_args(swap.clone(), &canonical_lock),
        "locked",
    );
    op(
        &mut s,
        "edit_sequence_source",
        json!({"sequence_id":parent,"edits":[{"tool":"set_track","args":{"track_id":local,"locked":false}}]}),
    );
    let old_revision = s.project.editorial.sequences[&parent].revision;
    let p = plan(&mut s, swap.clone());
    assert_eq!(p["admissible"], true);
    assert_eq!(p["usage_total"], 5); // four timeline roots, one authored child reference
    assert_eq!(p["changed_canonical_sources"].as_array().unwrap().len(), 1);
    let h = s.undo.len();
    let result = op(&mut s, "apply_sequence_conform", apply_args(swap, &p));
    assert_eq!(result["conformed_uses"], 5);
    assert_eq!(s.undo.len(), h + 1);
    assert_eq!(
        s.project.editorial.sequences[&parent].revision,
        old_revision + 1
    );
    assert_eq!(
        s.project.editorial.sequences[&parent].tracks[0].clips[0].id,
        authored_child
    );
    assert_eq!(source_id(&s, &a.instance), b.sequence);
    assert_eq!(source_id(&s, &b.instance), a.sequence);
    assert_eq!(source_id(&s, &p_inst), parent);
    assert_eq!(source_id(&s, &a2), b.sequence);
    assert_eq!(source_id(&s, &a3), b.sequence);
    assert_eq!(ids.iter().map(|id| geom(&s, id)).collect::<Vec<_>>(), geoms);
    assert_eq!(
        times.map(|t| pixel(&mut s, t)),
        [blue, red, blue, blue, green]
    );
    let saved = &s.project.editorial.sequence_versions[&parent]["Before turnover"].sources[&parent];
    assert_eq!(
        kimo_core::sequence::link(&saved.tracks[0].clips[0]),
        Some(a.sequence.as_str())
    );

    let after = kimo_core::audio::mix_strict(&s.project).unwrap();
    let ratio = before[2 * 84000] / before[2 * 12000];
    assert_eq!(before.len(), after.len());
    for (i, (x, y)) in before.iter().zip(&after).enumerate() {
        let sample = i / 2;
        let expected = if (72000..120000).contains(&sample) {
            x / ratio
        } else {
            x * ratio
        };
        assert!((expected - y).abs() < 2e-6, "sample {i}: {expected} {y}");
    }
    op(&mut s, "undo", json!({}));
    assert_eq!(kimo_core::audio::mix_strict(&s.project).unwrap(), before);
    assert_eq!(
        times.map(|t| pixel(&mut s, t)),
        [red, blue, red, red, green]
    );
    op(&mut s, "redo", json!({}));
    assert_eq!(kimo_core::audio::mix_strict(&s.project).unwrap(), after);
    let saved = d.0.join("conformed.kimo");
    op(
        &mut s,
        "save_project",
        json!({"path":saved,"with_history":true}),
    );
    let mut reopened = session();
    op(
        &mut reopened,
        "load_project",
        json!({"path":saved,"with_history":true,"restore":true}),
    );
    assert_eq!(
        kimo_core::audio::mix_strict(&reopened.project).unwrap(),
        after
    );
    assert_eq!(
        times.map(|t| pixel(&mut reopened, t)),
        [blue, red, blue, blue, green]
    );
}
