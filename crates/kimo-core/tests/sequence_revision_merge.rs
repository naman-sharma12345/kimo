//! Actual independent picture/audio department edits from a named common
//! base, historical fork correspondence and conservative conflict rejection.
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
    let q = op(s, "create_sequence_source", json!({"name":name}));
    (
        id(&q, "sequence_id"),
        q["track_ids"][0].as_str().unwrap().to_owned(),
    )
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
            "kimo-revision-merge-{}-{}",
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
fn save(s: &mut Session, seq: &str, label: &str) {
    op(
        s,
        "save_sequence_revision",
        json!({"sequence_id":seq,"label":label}),
    );
}
fn restore(s: &mut Session, seq: &str, label: &str) {
    op(
        s,
        "restore_sequence_revision",
        json!({"sequence_id":seq,"label":label}),
    );
}
fn edit(s: &mut Session, seq: &str, ops: Value) -> Value {
    op(
        s,
        "edit_sequence_source",
        json!({"sequence_id":seq,"edits":ops}),
    )
}
fn plan(s: &mut Session, r: Value) -> Value {
    let before = serde_json::to_vec(&s.project).unwrap();
    let h = (s.undo.len(), s.redo.len(), s.project.next_id);
    let p = op(s, "plan_sequence_revision_merge", r);
    assert_eq!(serde_json::to_vec(&s.project).unwrap(), before);
    assert_eq!((s.undo.len(), s.redo.len(), s.project.next_id), h);
    p
}
fn apply_args(mut r: Value, p: &Value) -> Value {
    r["expected_plan_sha256"] = p["plan_sha256"].clone();
    r
}
fn child(s: &Session, root: &str) -> String {
    let c = &s.project.editorial.sequences[root].tracks[0].clips[0];
    kimo_core::sequence::link(c).unwrap().into()
}
fn all_ids(s: &Session, inst: &str) -> Vec<String> {
    fn visit(c: &kimo_core::model::Clip, ids: &mut Vec<String>) {
        ids.push(c.id.clone());
        if let Source::Precomp { tracks, .. } = &c.source {
            for c in tracks.iter().flat_map(|t| &t.clips) {
                visit(c, ids)
            }
        }
    }
    let mut ids = vec![];
    visit(s.project.find_clip(inst).unwrap(), &mut ids);
    ids
}
/// Independent native PCM16 reference rather than deriving the answer from
/// either engine mix. Source frames and outer timeline placements are explicit
/// integers here; .5 gain operates on the real signed quantized source codes.
fn exact_merge_pcm(path: &std::path::Path, gains: [f32; 4]) -> Vec<f32> {
    let raw = fs::read(path).unwrap();
    assert_eq!(&raw[0..4], b"RIFF");
    assert_eq!(&raw[8..16], b"WAVEfmt ");
    assert_eq!(u32::from_le_bytes(raw[16..20].try_into().unwrap()), 16);
    assert_eq!(u16::from_le_bytes(raw[20..22].try_into().unwrap()), 1);
    assert_eq!(u16::from_le_bytes(raw[22..24].try_into().unwrap()), 2);
    assert_eq!(u32::from_le_bytes(raw[24..28].try_into().unwrap()), 48000);
    assert_eq!(u16::from_le_bytes(raw[34..36].try_into().unwrap()), 16);
    assert_eq!(&raw[36..40], b"data");
    assert_eq!(
        u32::from_le_bytes(raw[40..44].try_into().unwrap()),
        48000 * 4
    );
    assert_eq!(raw.len(), 44 + 48000 * 4);
    let input = raw[44..]
        .chunks_exact(2)
        .map(|x| i16::from_le_bytes([x[0], x[1]]) as f32 / 32768.)
        .collect::<Vec<_>>();
    let mut out = vec![0f32; 2 * 336000];
    for (n, (dst, src, len)) in [
        (0usize, 0usize, 48000usize),
        (96000, 0, 48000),
        (192000, 24000, 24000),
        (288000, 0, 48000),
    ]
    .into_iter()
    .enumerate()
    {
        for (want, sample) in out[2 * dst..2 * (dst + len)]
            .iter_mut()
            .zip(&input[2 * src..2 * (src + len)])
        {
            *want = *sample * gains[n];
        }
    }
    out
}
fn check_pcm_bits(pcm: &[f32], expected: &[f32], stage: &str) {
    assert_eq!(pcm.len(), expected.len(), "{stage} length");
    for (i, (actual, want)) in pcm.iter().zip(expected).enumerate() {
        assert_eq!(
            actual.to_bits(),
            want.to_bits(),
            "{stage} PCM {i}: expected {want}, actual {actual}"
        );
    }
}
#[test]
fn merge_combines_disjoint_nested_picture_and_audio_edits_across_historical_forks() {
    let d = Temp::new();
    let wav = d.0.join("original.wav");
    let mut tone = vec![0f32; 96000];
    for i in [12000usize, 30000] {
        tone[2 * i] = 0.125;
        tone[2 * i + 1] = -0.0625;
    }
    kimo_core::audio::write_wav(wav.to_str().unwrap(), &tone).unwrap();
    let mut s = session();
    let v = track(&mut s);
    let a = track(&mut s);
    let pic = id(
        &op(
            &mut s,
            "add_clip",
            json!({"track_id":v,"source_type":"solid","start":0,"duration":1,"color":[1,0,0]}),
        ),
        "clip_id",
    );
    let asset = id(&op(&mut s, "import_media", json!({"path":wav})), "asset_id");
    let pcm = id(
        &op(
            &mut s,
            "add_audio_clip",
            json!({"asset_id":asset,"track_id":a,"start":0,"duration":1}),
        ),
        "clip_id",
    );
    let grp = id(
        &op(&mut s, "group_clips", json!({"clip_ids":[pic,pcm]})),
        "clip_id",
    );
    let original = id(
        &op(
            &mut s,
            "publish_sequence_source",
            json!({"clip_id":grp,"name":"Shared shot"}),
        ),
        "sequence_id",
    );
    let (root, local) = blank(&mut s, "Editor branch");
    let local_child = id(
        &op(
            &mut s,
            "place_sequence_instance",
            json!({"sequence_id":original,"parent_sequence_id":root,"track_id":local,"start":0,"duration":1}),
        ),
        "clip_id",
    );
    let r1 = id(
        &op(
            &mut s,
            "place_sequence_instance",
            json!({"sequence_id":root,"track_id":a,"start":2,"duration":1}),
        ),
        "clip_id",
    );
    let r2 = id(
        &op(
            &mut s,
            "place_sequence_instance",
            json!({"sequence_id":root,"track_id":a,"start":4,"source_in":0.5,"duration":0.5}),
        ),
        "clip_id",
    );
    save(&mut s, &root, "Common base");

    // Incoming sound editor updates one shared child. Save full DAG.
    edit(
        &mut s,
        &original,
        json!([{"tool":"set_audio","args":{"clip_id":pcm,"volume":0.5}}]),
    );
    save(&mut s, &root, "Sound department");
    // Restore base for this root without rewriting the original shared child.
    restore(&mut s, &root, "Common base");
    let fork = child(&s, &root);
    assert_ne!(fork, original);
    edit(
        &mut s,
        &fork,
        json!([{"tool":"set_property","args":{"clip_id":pic,"property":"opacity","value":0.75}}]),
    );
    edit(
        &mut s,
        &root,
        json!([{"tool":"set_property","args":{"clip_id":local_child,"property":"x","value":5}}]),
    );
    let outsider = id(
        &op(
            &mut s,
            "place_sequence_instance",
            json!({"sequence_id":fork,"track_id":a,"start":6,"duration":1}),
        ),
        "clip_id",
    );
    let ids1 = all_ids(&s, &r1);
    let ids2 = all_ids(&s, &r2);
    let times = [0.25, 2.25, 4.125, 6.25];
    let before_pic: Vec<_> = times.into_iter().map(|t| pix(&mut s, t)).collect();
    assert_ne!(before_pic[0], before_pic[1]);
    let before = kimo_core::audio::mix_strict(&s.project).unwrap();
    check_pcm_bits(
        &before,
        &exact_merge_pcm(&wav, [0.5, 1., 1., 1.]),
        "before merge",
    );
    let req =
        json!({"sequence_id":root,"base_label":"Common base","incoming_label":"Sound department"});
    let preview = plan(&mut s, req.clone());
    assert_eq!(preview["admissible"], true);
    assert_eq!(preview["conflict_count"], 0);
    assert_eq!(preview["changed_logical_source_ids"], json!([original]));
    op(&mut s, "set_track", json!({"track_id":a,"locked":true}));
    let lock = plan(&mut s, req.clone());
    assert_eq!(lock["admissible"], false);
    bad(
        &mut s,
        "apply_sequence_revision_merge",
        apply_args(req.clone(), &lock),
        "locked destination",
    );
    op(&mut s, "set_track", json!({"track_id":a,"locked":false}));
    let preview = plan(&mut s, req.clone());
    op(
        &mut s,
        "set_property",
        json!({"clip_id":outsider,"property":"opacity","value":0.9}),
    );
    bad(
        &mut s,
        "apply_sequence_revision_merge",
        apply_args(req.clone(), &preview),
        "stale",
    );
    op(&mut s, "undo", json!({}));
    let preview = plan(&mut s, req.clone());
    let revision = s.project.editorial.sequences[&root].revision;
    let undo = s.undo.len();
    let applied = op(
        &mut s,
        "apply_sequence_revision_merge",
        apply_args(req.clone(), &preview),
    );
    assert_eq!(applied["revision"], revision + 1);
    assert_eq!(s.undo.len(), undo + 1);
    let combined = child(&s, &root);
    assert_ne!(combined, original);
    assert_ne!(combined, fork);
    assert_eq!(all_ids(&s, &r1), ids1);
    assert_eq!(all_ids(&s, &r2), ids2);
    for (t, b) in times.into_iter().zip(&before_pic) {
        assert_eq!(pix(&mut s, t), *b, "picture at {t}");
    }
    let after = kimo_core::audio::mix_strict(&s.project).unwrap();
    check_pcm_bits(
        &after,
        &exact_merge_pcm(&wav, [0.5, 0.5, 0.5, 1.]),
        "after merge",
    );
    let Source::Precomp {
        sequence_id: Some(other),
        ..
    } = &s.project.find_clip(&outsider).unwrap().source
    else {
        panic!()
    };
    assert_eq!(other, &fork);
    let n = s.project.editorial.sequences.len();
    let h = s.undo.len();
    let same = plan(&mut s, req.clone());
    let repeated = op(
        &mut s,
        "apply_sequence_revision_merge",
        apply_args(req, &same),
    );
    assert_eq!(repeated["unchanged"], true);
    assert_eq!(s.undo.len(), h);
    assert_eq!(s.project.editorial.sequences.len(), n);
    op(&mut s, "undo", json!({}));
    assert_eq!(kimo_core::audio::mix_strict(&s.project).unwrap(), before);
    op(&mut s, "redo", json!({}));
    assert_eq!(kimo_core::audio::mix_strict(&s.project).unwrap(), after);
    let saved = d.0.join("merged.kimo");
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
    for (t, b) in times.into_iter().zip(&before_pic) {
        assert_eq!(pix(&mut reopened, t), *b);
    }
}
#[test]
fn conflict_report_refuses_same_property_new_overlap_order_media_and_link_topology() {
    let d = Temp::new();
    let mut s = session();
    let (root, tr) = blank(&mut s, "Property conflicts");
    let added = edit(
        &mut s,
        &root,
        json!([
            {"tool":"add_clip","args":{"track_id":tr,"source_type":"solid","start":0,"duration":1,"color":[1,0,0]}},
            {"tool":"add_clip","args":{"track_id":tr,"source_type":"solid","start":2,"duration":1,"color":[0,1,0]}}
        ]),
    );
    let first = added["results"][0]["clip_id"].as_str().unwrap().to_owned();
    let second = added["results"][1]["clip_id"].as_str().unwrap().to_owned();
    save(&mut s, &root, "Base");
    edit(
        &mut s,
        &root,
        json!([{"tool":"set_property","args":{"clip_id":first,"property":"opacity","value":0.3}}]),
    );
    save(&mut s, &root, "Other opacity");
    restore(&mut s, &root, "Base");
    edit(
        &mut s,
        &root,
        json!([{"tool":"set_property","args":{"clip_id":first,"property":"opacity","value":0.7}}]),
    );
    let req = json!({"sequence_id":root,"base_label":"Base","incoming_label":"Other opacity"});
    let p = plan(&mut s, req.clone());
    assert_eq!(p["admissible"], false);
    assert!(p["conflicts"]
        .as_array()
        .unwrap()
        .iter()
        .any(|v| v["path"].as_str().unwrap().ends_with("/props/opacity/base")));
    bad(
        &mut s,
        "apply_sequence_revision_merge",
        apply_args(req, &p),
        "same authored value",
    );
    restore(&mut s, &root, "Base");
    edit(
        &mut s,
        &root,
        json!([{"tool":"set_keyframe","args":{"clip_id":first,"property":"opacity","time":0.5,"value":0.5}}]),
    );
    let req = json!({"sequence_id":root,"base_label":"Base","incoming_label":"Other opacity"});
    let p = plan(&mut s, req.clone());
    assert_eq!(p["admissible"], false);
    bad(
        &mut s,
        "apply_sequence_revision_merge",
        apply_args(req, &p),
        "coupled animation property",
    );

    restore(&mut s, &root, "Base");
    edit(
        &mut s,
        &root,
        json!([{"tool":"move_clip","args":{"clip_id":second,"start":1.2}}]),
    );
    save(&mut s, &root, "Other move");
    restore(&mut s, &root, "Base");
    edit(
        &mut s,
        &root,
        json!([{"tool":"move_clip","args":{"clip_id":first,"start":0.4}}]),
    );
    let req = json!({"sequence_id":root,"base_label":"Base","incoming_label":"Other move"});
    let p = plan(&mut s, req.clone());
    assert_eq!(p["admissible"], false);
    bad(
        &mut s,
        "apply_sequence_revision_merge",
        apply_args(req, &p),
        "same-track overlap",
    );

    restore(&mut s, &root, "Base");
    edit(
        &mut s,
        &root,
        json!([{"tool":"add_clip","args":{"track_id":tr,"source_type":"solid","start":4,"duration":1,"color":[0,0,1]}}]),
    );
    save(&mut s, &root, "Other ordering");
    restore(&mut s, &root, "Base");
    edit(
        &mut s,
        &root,
        json!([{"tool":"add_clip","args":{"track_id":tr,"source_type":"solid","start":6,"duration":1,"color":[1,1,1]}}]),
    );
    let req = json!({"sequence_id":root,"base_label":"Base","incoming_label":"Other ordering"});
    let p = plan(&mut s, req.clone());
    assert_eq!(p["admissible"], false);
    bad(
        &mut s,
        "apply_sequence_revision_merge",
        apply_args(req, &p),
        "ordered stable-ID collection",
    );

    let (med, mt) = blank(&mut s, "Media conflicts");
    let mut assets = vec![];
    for name in ["old", "new"] {
        let wav = d.0.join(format!("{name}.wav"));
        let mut waveform = vec![0.; 192000];
        if name == "new" {
            for sample in waveform.chunks_exact_mut(2) {
                sample[0] = 0.25;
                sample[1] = -0.125;
            }
        }
        kimo_core::audio::write_wav(wav.to_str().unwrap(), &waveform).unwrap();
        assets.push(id(
            &op(&mut s, "import_media", json!({"path":wav})),
            "asset_id",
        ));
    }
    let m = edit(
        &mut s,
        &med,
        json!([{"tool":"add_clip","args":{"track_id":mt,"source_type":"media","asset_id":assets[0],"start":0,"duration":1}}]),
    );
    let clip = m["results"][0]["clip_id"].as_str().unwrap().to_owned();
    save(&mut s, &med, "Media base");
    edit(
        &mut s,
        &med,
        json!([{"tool":"replace_clip_media","args":{"clip_id":clip,"asset_id":assets[1]}}]),
    );
    save(&mut s, &med, "Replacement");
    restore(&mut s, &med, "Media base");
    edit(
        &mut s,
        &med,
        json!([{"tool":"trim_clip","args":{"clip_id":clip,"in_point":0.25,"duration":0.5}}]),
    );
    let req = json!({"sequence_id":med,"base_label":"Media base","incoming_label":"Replacement"});
    let p = plan(&mut s, req.clone());
    assert_eq!(p["admissible"], false);
    bad(
        &mut s,
        "apply_sequence_revision_merge",
        apply_args(req, &p),
        "media replacement conflicts",
    );

    // Each split edit is individually legal and preserves a continuous
    // non-overlapping PCM cut. Combining the complementary displaced edges
    // independently would erase the middle clip's sound and double-mix the
    // first/third clip over [1.4,1.6), although picture intervals never overlap.
    let (aud, atr) = blank(&mut s, "Split sound conflict");
    let added = edit(
        &mut s,
        &aud,
        json!([
            {"tool":"add_clip","args":{"track_id":atr,"source_type":"media","asset_id":assets[1],"start":0,"duration":1,"in_point":0}},
            {"tool":"add_clip","args":{"track_id":atr,"source_type":"media","asset_id":assets[1],"start":1,"duration":1,"in_point":0.5}},
            {"tool":"add_clip","args":{"track_id":atr,"source_type":"media","asset_id":assets[1],"start":2,"duration":1,"in_point":0.75}}
        ]),
    );
    let middle = id(&added["results"][1], "clip_id");
    let last = id(&added["results"][2], "clip_id");
    let tr_live = track(&mut s);
    op(
        &mut s,
        "place_sequence_instance",
        json!({"sequence_id":aud,"track_id":tr_live,"start":0,"duration":3}),
    );
    save(&mut s, &aud, "Sound base");
    edit(
        &mut s,
        &aud,
        json!([{"tool":"set_split_edit","args":{"clip_id":last,"kind":"j","seconds":0.6}}]),
    );
    save(&mut s, &aud, "Incoming J");
    let incoming_audio = kimo_core::audio::mix_strict(&s.project).unwrap();
    restore(&mut s, &aud, "Sound base");
    edit(
        &mut s,
        &aud,
        json!([{"tool":"set_split_edit","args":{"clip_id":middle,"kind":"l","seconds":0.6}}]),
    );
    let current_audio = kimo_core::audio::mix_strict(&s.project).unwrap();
    let raw = fs::read(d.0.join("new.wav")).unwrap();
    assert_eq!(&raw[36..40], b"data");
    assert_eq!(u16::from_le_bytes(raw[34..36].try_into().unwrap()), 16);
    // Normalize actual signed PCM16 codes independently; the engine never
    // receives the ideal .25/-.125 floats after the source WAV is written.
    let exact = [
        i16::from_le_bytes([raw[44], raw[45]]) as f32 / 32768.,
        i16::from_le_bytes([raw[46], raw[47]]) as f32 / 32768.,
    ];
    for y in [&incoming_audio, &current_audio] {
        let sample = 2 * 72000;
        assert_eq!(y[sample].to_bits(), exact[0].to_bits());
        assert_eq!(y[sample + 1].to_bits(), exact[1].to_bits());
    }
    let req = json!({"sequence_id":aud,"base_label":"Sound base","incoming_label":"Incoming J"});
    let p = plan(&mut s, req.clone());
    assert_eq!(p["admissible"], false);
    bad(
        &mut s,
        "apply_sequence_revision_merge",
        apply_args(req, &p),
        "potential same-track audible overlap",
    );
    assert_eq!(
        kimo_core::audio::mix_strict(&s.project).unwrap(),
        current_audio
    );

    // Two independently moved native PCM clips are individually disjoint.
    // The merged edges straddle sample 57600 by less than one nanosecond;
    // the picture tolerance is intentionally larger than this continuous gap,
    // but the actual nested audio placement duplicates one 48 kHz sample.
    let (micro, microtr) = blank(&mut s, "Single PCM sample conflict");
    let delta = 1e-10;
    let added = edit(
        &mut s,
        &micro,
        json!([
            {"tool":"add_clip","args":{"track_id":microtr,"source_type":"media","asset_id":assets[1],"start":0,"duration":1}},
            {"tool":"add_clip","args":{"track_id":microtr,"source_type":"media","asset_id":assets[1],"start":1.2+2.*delta,"duration":1}}
        ]),
    );
    let a = id(&added["results"][0], "clip_id");
    let b = id(&added["results"][1], "clip_id");
    save(&mut s, &micro, "Micro base");
    edit(
        &mut s,
        &micro,
        json!([{"tool":"move_clip","args":{"clip_id":b,"start":1.2-delta}}]),
    );
    save(&mut s, &micro, "Incoming sample edge");
    restore(&mut s, &micro, "Micro base");
    edit(
        &mut s,
        &micro,
        json!([{"tool":"move_clip","args":{"clip_id":a,"start":0.2+delta}}]),
    );
    assert_eq!(((1.2 + delta) * 48000f64).ceil(), 57601.);
    assert_eq!(((1.2 + 2. * delta) * 48000f64).ceil(), 57601.);
    assert_eq!(((1.2 - delta) * 48000f64).ceil(), 57600.);
    let req = json!({"sequence_id":micro,"base_label":"Micro base","incoming_label":"Incoming sample edge"});
    let p = plan(&mut s, req.clone());
    assert_eq!(p["admissible"], false);
    bad(
        &mut s,
        "apply_sequence_revision_merge",
        apply_args(req, &p),
        "potential same-track audible overlap",
    );

    let (outer, ot) = blank(&mut s, "Linked topology");
    let (ch, ct) = blank(&mut s, "Child");
    edit(
        &mut s,
        &ch,
        json!([{"tool":"add_clip","args":{"track_id":ct,"source_type":"solid","start":0,"duration":1,"color":[1,0,0]}}]),
    );
    op(
        &mut s,
        "place_sequence_instance",
        json!({"sequence_id":ch,"parent_sequence_id":outer,"track_id":ot,"start":0,"duration":1}),
    );
    save(&mut s, &outer, "Topology base");
    op(
        &mut s,
        "place_sequence_instance",
        json!({"sequence_id":ch,"parent_sequence_id":outer,"track_id":ot,"start":2,"duration":1}),
    );
    save(&mut s, &outer, "Extra link");
    restore(&mut s, &outer, "Topology base");
    let req =
        json!({"sequence_id":outer,"base_label":"Topology base","incoming_label":"Extra link"});
    let p = plan(&mut s, req.clone());
    assert_eq!(p["admissible"], false);
    bad(
        &mut s,
        "apply_sequence_revision_merge",
        apply_args(req, &p),
        "linked reference topology changed",
    );
}
