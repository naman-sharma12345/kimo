//! Native reusable title template proof: independent instance values vs
//! explicit source defaults, exact f32 render parity, stable scoped IDs.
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
        json!({"width":144,"height":84,"fps":24,"render_quality":"current","auto_motion_blur":0}),
    );
    s
}
fn tr(s: &mut Session) -> String {
    id(&op(s, "add_track", json!({})), "track_id")
}
fn pix(s: &mut Session, t: f64) -> Vec<f32> {
    render::prepare_range(&s.project, &mut s.cache, t, t).unwrap();
    render::render_frame(&s.project, t, &s.cache).unwrap().d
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
            "kimo-source-controls-{}-{}",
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
fn authored(
    s: &mut Session,
    font: &str,
    text: &str,
    color: [f64; 3],
    opacity: f64,
    amount: f64,
) -> (String, String, String, String) {
    let v = tr(s);
    let t = tr(s);
    let bg = id(
        &op(
            s,
            "add_clip",
            json!({"track_id":v,"source_type":"solid","start":0,"duration":1.5,"color":color}),
        ),
        "clip_id",
    );
    let fx = id(
        &op(
            s,
            "add_effect",
            json!({"clip_id":bg,"kind":"curves","params":{"amount":amount}}),
        ),
        "effect_id",
    );
    let title = id(
        &op(
            s,
            "add_text",
            json!({"track_id":t,"text":text,"font":font,"size":26,"start":0,"duration":1.5,"color":[1,1,1],"letter_spacing":1.0}),
        ),
        "clip_id",
    );
    op(
        s,
        "set_property",
        json!({"clip_id":title,"property":"opacity","value":opacity}),
    );
    op(
        s,
        "set_property",
        json!({"clip_id":title,"property":"y","value":-8}),
    );
    (v, bg, title, fx)
}
fn child_ids(s: &Session, instance: &str) -> Vec<String> {
    let Source::Precomp { tracks, .. } = &s.project.find_clip(instance).unwrap().source else {
        panic!()
    };
    tracks
        .iter()
        .flat_map(|t| t.clips.iter().map(|c| c.id.clone()))
        .collect()
}
fn overrides(s: &Session, instance: &str) -> Value {
    let x = &s.project.find_clip(instance).unwrap().source;
    let Source::Precomp { overrides, .. } = x else {
        panic!()
    };
    json!(overrides)
}
fn define(s: &mut Session, seq: &str, key: &str, target: Value) {
    op(
        s,
        "define_sequence_control",
        json!({"sequence_id":seq,"control_id":key,"label":key,"target":target}),
    );
}
fn default(s: &mut Session, seq: &str, key: &str, value: Value) {
    op(
        s,
        "set_sequence_control_default",
        json!({"sequence_id":seq,"control_id":key,"value":value}),
    );
}

#[test]
fn independent_template_variants_are_exact_and_reusable_through_copy_split_and_import() {
    let d = Temp::new();
    let font = kimo_core::text::system_fallback_font().expect("runner needs a system font");
    let f = font.to_str().unwrap();
    let mut s = session();
    let (v, bg, title, fx) = authored(&mut s, f, "DEFAULT", [0.08, 0.16, 0.22], 1., 0.1);
    let group = id(
        &op(&mut s, "group_clips", json!({"clip_ids":[bg,title]})),
        "clip_id",
    );
    let seq = id(
        &op(
            &mut s,
            "publish_sequence_source",
            json!({"clip_id":group,"name":"Reusable title"}),
        ),
        "sequence_id",
    );
    define(
        &mut s,
        &seq,
        "title",
        json!({"kind":"text","clip_id":title}),
    );
    define(
        &mut s,
        &seq,
        "background",
        json!({"kind":"color","clip_id":bg,"slot":"solid"}),
    );
    define(
        &mut s,
        &seq,
        "opacity",
        json!({"kind":"property","clip_id":title,"property":"opacity","min":0,"max":1}),
    );
    define(
        &mut s,
        &seq,
        "contrast",
        json!({"kind":"effect_param","clip_id":bg,"effect_id":fx,"param":"amount","min":-1,"max":1}),
    );
    let revision = s.project.editorial.sequences[&seq].revision;
    assert_eq!(revision, 5);
    bad(
        &mut s,
        "edit_sequence_source",
        json!({"sequence_id":seq,"edits":[{"tool":"set_keyframe","args":{"clip_id":title,"property":"opacity","time":0.5,"value":0.4}}]}),
        "static value",
    );
    // Genuine radial gradients accept an authored angle at creation, but
    // radial rendering does not consume it. A linear gradient's angle does.
    // Keep this acceptance fixture in an unplaced source so it cannot change
    // the independent title-reference pictures below.
    let gradient = op(
        &mut s,
        "create_sequence_source",
        json!({"name":"Gradient control profile"}),
    );
    let gradient_id = gradient["sequence_id"].as_str().unwrap().to_owned();
    let gradient_track = gradient["track_ids"][0].as_str().unwrap().to_owned();
    let radial = op(
        &mut s,
        "edit_sequence_source",
        json!({"sequence_id":gradient_id,"edits":[{"tool":"add_clip","args":{"track_id":gradient_track,"source_type":"gradient","gradient":"radial","angle":30,"color":[0.1,0.2,0.3],"color2":[0.8,0.7,0.6],"start":0,"duration":1}}]}),
    );
    let radial_id = radial["results"][0]["clip_id"].as_str().unwrap().to_owned();
    bad(
        &mut s,
        "define_sequence_control",
        json!({"sequence_id":gradient_id,"control_id":"inert","label":"Inert radial angle","target":{"kind":"property","clip_id":radial_id,"property":"gradient_angle","min":0,"max":360}}),
        "does not render",
    );
    let linear = op(
        &mut s,
        "edit_sequence_source",
        json!({"sequence_id":gradient_id,"edits":[{"tool":"add_clip","args":{"track_id":gradient_track,"source_type":"gradient","gradient":"linear","angle":45,"color":[0.1,0.2,0.3],"color2":[0.8,0.7,0.6],"start":1,"duration":1}}]}),
    );
    let linear_id = linear["results"][0]["clip_id"].as_str().unwrap().to_owned();
    let valid = op(
        &mut s,
        "define_sequence_control",
        json!({"sequence_id":gradient_id,"control_id":"angle","label":"Linear angle","target":{"kind":"property","clip_id":linear_id,"property":"gradient_angle","min":0,"max":360}}),
    );
    assert_eq!(valid["default"], 45.0);
    let defaults = pix(&mut s, 0.5);
    let display = op(
        &mut s,
        "inspect_sequence_controls",
        json!({"sequence_id":seq}),
    );
    assert!(display["controls"]
        .as_array()
        .unwrap()
        .iter()
        .all(|q| q["overridden"] == false));
    bad(
        &mut s,
        "define_sequence_control",
        json!({"sequence_id":seq,"control_id":"same_text","label":"Duplicate","target":{"kind":"text","clip_id":title}}),
        "multiple template controls",
    );
    bad(
        &mut s,
        "define_sequence_control",
        json!({"sequence_id":seq,"control_id":"bad_range","label":"Bad","target":{"kind":"property","clip_id":title,"property":"scale","min":-1,"max":1}}),
        "safe domain",
    );

    let a_values =
        json!({"title":"FIRST","background":[0.32,0.12,0.20],"opacity":0.8,"contrast":0.35});
    let b_values =
        json!({"title":"DEFAULT","background":[0.12,0.38,0.16],"opacity":0.6,"contrast":0.25});
    let a = id(
        &op(
            &mut s,
            "place_sequence_instance",
            json!({"sequence_id":seq,"track_id":v,"start":2.0,"source_in":0.25,"duration":1.0,"overrides":a_values}),
        ),
        "clip_id",
    );
    let b = id(
        &op(
            &mut s,
            "place_sequence_instance",
            json!({"sequence_id":seq,"track_id":v,"start":4.0,"source_in":0.5,"duration":0.75}),
        ),
        "clip_id",
    );
    op(
        &mut s,
        "set_sequence_instance_controls",
        json!({"clip_id":b,"values":b_values,"expected_revision":revision}),
    );
    assert_eq!(overrides(&s, &a), a_values);
    assert_eq!(overrides(&s, &b), b_values);
    let parent = op(
        &mut s,
        "create_sequence_source",
        json!({"name":"Nested parent"}),
    );
    bad(
        &mut s,
        "place_sequence_instance",
        json!({"sequence_id":seq,"parent_sequence_id":parent["sequence_id"],"track_id":parent["track_ids"][0],"start":0,"duration":1,"overrides":a_values}),
        "top-level instances only",
    );
    let ids_a = child_ids(&s, &a);
    let ids_b = child_ids(&s, &b);
    assert!(ids_a.iter().all(|x| !ids_b.contains(x)));
    // Straightforward separately authored flat references, not another linked
    // instance used as its own oracle. Same font, transforms and effects.
    let mut ref_a = session();
    authored(&mut ref_a, f, "FIRST", [0.32, 0.12, 0.20], 0.8, 0.35);
    let mut ref_b = session();
    authored(&mut ref_b, f, "DEFAULT", [0.12, 0.38, 0.16], 0.6, 0.25);
    let expected_a = pix(&mut ref_a, 0.5);
    let expected_b = pix(&mut ref_b, 0.75);
    assert_ne!(expected_a, expected_b);
    assert_eq!(pix(&mut s, 2.25), expected_a);
    assert_eq!(pix(&mut s, 4.25), expected_b);

    bad(
        &mut s,
        "set_sequence_instance_controls",
        json!({"clip_id":a,"values":{"opacity":1.1}}),
        "numeric value",
    );
    bad(
        &mut s,
        "set_sequence_instance_controls",
        json!({"clip_id":a,"values":{"title":5}}),
        "invalid value type",
    );
    bad(
        &mut s,
        "set_sequence_instance_controls",
        json!({"clip_id":a,"values":{"title":"X"},"expected_revision":1}),
        "stale",
    );
    bad(
        &mut s,
        "remove_sequence_control",
        json!({"sequence_id":seq,"control_id":"title"}),
        "unknown template control",
    );
    op(&mut s, "set_track", json!({"track_id":v,"locked":true}));
    bad(
        &mut s,
        "set_sequence_instance_controls",
        json!({"clip_id":a,"values":{"title":"Locked"}}),
        "locked",
    );
    op(&mut s, "set_track", json!({"track_id":v,"locked":false}));

    op(
        &mut s,
        "save_sequence_revision",
        json!({"sequence_id":seq,"label":"Original controls"}),
    );
    default(&mut s, &seq, "title", json!("NEW DEFAULT"));
    default(&mut s, &seq, "background", json!([0.15, 0.25, 0.4]));
    assert_ne!(pix(&mut s, 0.5), defaults);
    // Even an explicit override equal to the OLD default stays independent.
    let ins = op(&mut s, "inspect_sequence_controls", json!({"clip_id":b}));
    let label = ins["controls"]
        .as_array()
        .unwrap()
        .iter()
        .find(|v| v["control_id"] == "title")
        .unwrap();
    assert_eq!(label["default"], "NEW DEFAULT");
    assert_eq!(label["effective"], "DEFAULT");
    assert_eq!(pix(&mut s, 2.25), expected_a);
    assert_eq!(pix(&mut s, 4.25), expected_b);
    assert_eq!(child_ids(&s, &a), ids_a);
    assert_eq!(child_ids(&s, &b), ids_b);
    op(
        &mut s,
        "restore_sequence_revision",
        json!({"sequence_id":seq,"label":"Original controls"}),
    );
    assert_eq!(pix(&mut s, 0.5), defaults);
    assert_eq!(pix(&mut s, 2.25), expected_a);

    let duplicate = id(
        &op(&mut s, "duplicate_clip", json!({"clip_id":a,"start":6.0})),
        "clip_id",
    );
    assert_eq!(overrides(&s, &duplicate), a_values);
    assert!(child_ids(&s, &duplicate).iter().all(|c| !ids_a.contains(c)));
    assert_eq!(pix(&mut s, 6.25), expected_a);
    let right = id(
        &op(&mut s, "split_clip", json!({"clip_id":duplicate,"at":6.5})),
        "right_clip_id",
    );
    assert_eq!(overrides(&s, &right), a_values);
    assert_eq!(overrides(&s, &duplicate), a_values);
    assert_eq!(pix(&mut s, 6.625), expected_a);
    op(&mut s, "detach_sequence_instance", json!({"clip_id":right}));
    assert_eq!(overrides(&s, &right), json!({}));
    assert_eq!(pix(&mut s, 6.625), expected_a);
    default(&mut s, &seq, "title", json!("AFTER DETACH"));
    assert_eq!(pix(&mut s, 6.625), expected_a);
    let h = s.undo.len();
    op(
        &mut s,
        "set_sequence_instance_controls",
        json!({"clip_id":a,"values":{"opacity":null}}),
    );
    assert_eq!(s.undo.len(), h + 1);
    assert_ne!(pix(&mut s, 2.25), expected_a);
    op(&mut s, "undo", json!({}));
    assert_eq!(pix(&mut s, 2.25), expected_a);
    op(&mut s, "redo", json!({}));
    assert_ne!(pix(&mut s, 2.25), expected_a);
    op(&mut s, "undo", json!({}));

    let fork = id(
        &op(
            &mut s,
            "clone_sequence_source",
            json!({"sequence_id":seq,"name":"Independent template"}),
        ),
        "sequence_id",
    );
    let cloned = &s.project.editorial.sequences[&fork];
    assert!(cloned
        .controls
        .values()
        .all(|d| d.target.clip_id() != title && d.target.clip_id() != bg));
    // An equally ranged scalar with the same symbolic name is NOT the
    // same control if it writes a different target. Replacement must fail
    // before a live opacity slider can start-moving its title layer.
    let incompatible = id(
        &op(
            &mut s,
            "clone_sequence_source",
            json!({"sequence_id":seq,"name":"Different contract"}),
        ),
        "sequence_id",
    );
    let target = s.project.editorial.sequences[&incompatible].controls["opacity"]
        .target
        .clip_id()
        .to_owned();
    op(
        &mut s,
        "remove_sequence_control",
        json!({"sequence_id":incompatible,"control_id":"opacity"}),
    );
    define(
        &mut s,
        &incompatible,
        "opacity",
        json!({"kind":"property","clip_id":target,"property":"x","min":0,"max":1}),
    );
    bad(
        &mut s,
        "replace_sequence_instance",
        json!({"clip_id":a,"sequence_id":incompatible}),
        "changed target contract",
    );
    let fork_inst = id(
        &op(
            &mut s,
            "place_sequence_instance",
            json!({"sequence_id":fork,"track_id":v,"start":8.0,"duration":1.0,"overrides":a_values}),
        ),
        "clip_id",
    );
    assert_eq!(pix(&mut s, 8.25), expected_a);
    assert_eq!(overrides(&s, &fork_inst), a_values);

    // Save/load preserves normal source schema history, source controls and
    // materialized override proof. Tampered older declared readers fail.
    let saved = d.0.join("template.kimo");
    op(
        &mut s,
        "save_project",
        json!({"path":saved,"with_history":true}),
    );
    let file: Value = serde_json::from_slice(&fs::read(&saved).unwrap()).unwrap();
    assert_eq!(file["kimo"]["schema_version"], 11);
    let older = d.0.join("older.kimo");
    let mut wrong = file.clone();
    wrong["kimo"]["schema_version"] = json!(10);
    fs::write(&older, serde_json::to_vec(&wrong).unwrap()).unwrap();
    let mut reload = session();
    bad(
        &mut reload,
        "load_project",
        json!({"path":older}),
        "schema_version 11",
    );
    op(
        &mut reload,
        "load_project",
        json!({"path":saved,"with_history":true,"restore":true}),
    );
    assert_eq!(pix(&mut reload, 2.25), expected_a);
    assert_eq!(pix(&mut reload, 4.25), expected_b);
    assert_eq!(pix(&mut reload, 6.625), expected_a);

    // Cross-project transfer remaps canonical control targets while keeping
    // the exact font file pinned by the source-transfer dependency pipeline.
    let mut imported = session();
    let track = tr(&mut imported);
    let r = op(
        &mut imported,
        "import_sequence_source",
        json!({"path":saved,"sequence_id":seq}),
    );
    let incoming = id(&r, "sequence_id");
    assert_eq!(r["pinned_inputs"].as_array().unwrap().len(), 1);
    let instance = id(
        &op(
            &mut imported,
            "place_sequence_instance",
            json!({"sequence_id":incoming,"track_id":track,"start":0.,"duration":1.,"overrides":a_values}),
        ),
        "clip_id",
    );
    assert_eq!(overrides(&imported, &instance), a_values);
    assert_eq!(pix(&mut imported, 0.5), expected_a);
}
