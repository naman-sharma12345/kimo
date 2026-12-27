//! A complete reusable scene edited once through all direct and nested
//! authored usages. Compare native picture and PCM to an independent flat
//! after-edit reconstruction; no source-clock inference from the receipt.
use kimo_core::{
    commands::{Session, dispatch},
    render,
};
use serde_json::{Value, json};
use std::{
    path::{Path, PathBuf},
    process::Command,
    sync::atomic::{AtomicU64, Ordering},
};
struct Dir(PathBuf);
impl Dir {
    fn new() -> Self {
        static N: AtomicU64 = AtomicU64::new(0);
        loop {
            let p = std::env::temp_dir().join(format!(
                "kimo-canonical-scene-ripple-{}-{}",
                std::process::id(),
                N.fetch_add(1, Ordering::Relaxed)
            ));
            match std::fs::create_dir(&p) {
                Ok(()) => return Self(p),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => panic!("{e}"),
            }
        }
    }
}
impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
fn op(s: &mut Session, n: &str, a: Value) -> Value {
    dispatch(s, n, &a).unwrap_or_else(|e| panic!("{n}: {e}"))
}
fn id(s: &mut Session, n: &str, a: Value, key: &str) -> String {
    op(s, n, a)[key].as_str().unwrap().to_owned()
}
fn bad(s: &mut Session, n: &str, a: Value, reason: &str) {
    let p = serde_json::to_vec(&s.project).unwrap();
    let h = (s.undo.len(), s.redo.len(), s.project.next_id);
    let e = dispatch(s, n, &a).unwrap_err();
    assert!(e.contains(reason), "{n}: expected {reason:?}, got {e}");
    assert_eq!(serde_json::to_vec(&s.project).unwrap(), p);
    assert_eq!((s.undo.len(), s.redo.len(), s.project.next_id), h);
}
fn t(f: i64) -> f64 {
    f as f64 * 1001. / 30000.
}
fn sample(f: i64) -> i64 {
    (2 * f * 1001 * 48000 + 30000) / 60000
}
fn movie(path: &Path, seed: u8) {
    let raw = path.with_extension("rgb");
    let mut b = vec![];
    for f in 0..30u8 {
        for y in 0..32u8 {
            for x in 0..32u8 {
                b.extend([7 * f + seed, 2 * x + seed, 2 * y + f]);
            }
        }
    }
    std::fs::write(&raw, b).unwrap();
    assert!(
        Command::new("ffmpeg")
            .args([
                "-v",
                "error",
                "-nostdin",
                "-f",
                "rawvideo",
                "-pixel_format",
                "rgb24",
                "-video_size",
                "32x32",
                "-framerate",
                "30000/1001",
                "-i"
            ])
            .arg(raw)
            .args([
                "-an",
                "-c:v",
                "png",
                "-threads:v",
                "1",
                "-video_track_timescale",
                "30000"
            ])
            .arg(path)
            .status()
            .unwrap()
            .success()
    );
}
fn val(i: i64, ch: i64, seed: i64) -> i16 {
    ((i * 67 + ch * 317 + seed * 229) % 4093 - 2046) as i16
}
fn wav(path: &Path, seed: i64) {
    let size = 48000u32 * 4;
    let mut b = vec![];
    b.extend(b"RIFF");
    b.extend((size + 36).to_le_bytes());
    b.extend(b"WAVEfmt ");
    b.extend(16u32.to_le_bytes());
    b.extend(1u16.to_le_bytes());
    b.extend(2u16.to_le_bytes());
    b.extend(48000u32.to_le_bytes());
    b.extend(192000u32.to_le_bytes());
    b.extend(4u16.to_le_bytes());
    b.extend(16u16.to_le_bytes());
    b.extend(b"data");
    b.extend(size.to_le_bytes());
    for i in 0..48000 {
        for ch in 0..2 {
            b.extend(val(i, ch, seed).to_le_bytes());
        }
    }
    std::fs::write(path, b).unwrap();
}
fn fresh() -> Session {
    let mut s = Session::new();
    op(
        &mut s,
        "project_set",
        json!({"width":32,"height":32,"fps":30000./1001.}),
    );
    s
}
const CUT_IN: i64 = 5;
const CUT_OUT: i64 = 10;
const OLD_END: i64 = 15;
const ROOT_END: i64 = 80;

fn track(s: &mut Session, name: &str) -> String {
    id(s, "add_track", json!({"name":name}), "track_id")
}
fn blank(s: &mut Session, name: &str, count: usize) -> (String, Vec<String>) {
    let v = op(
        s,
        "create_sequence_source",
        json!({"name":name,"track_count":count}),
    );
    (
        v["sequence_id"].as_str().unwrap().into(),
        v["track_ids"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap().into())
            .collect(),
    )
}
fn edit(s: &mut Session, seq: &str, edits: Vec<Value>) -> Value {
    op(
        s,
        "edit_sequence_source",
        json!({"sequence_id":seq,"edits":edits}),
    )
}
fn e(tool: &str, args: Value) -> Value {
    json!({"tool":tool,"args":args})
}
fn place(
    s: &mut Session,
    seq: &str,
    tr: &str,
    record: i64,
    ip: i64,
    dur: i64,
    parent: Option<&str>,
) -> String {
    let mut q = json!({"sequence_id":seq,"track_id":tr,"start":t(record),"source_in":t(ip),"duration":t(dur)});
    if let Some(p) = parent {
        q["parent_sequence_id"] = json!(p);
    }
    id(s, "place_sequence_instance", q, "clip_id")
}
fn mark(s: &mut Session, f: i64) -> String {
    id(
        s,
        "add_marker",
        json!({"time":t(f),"name":"Record anchor"}),
        "marker_id",
    )
}
fn plan(s: &mut Session, args: &Value) -> Value {
    let p = serde_json::to_vec(&s.project).unwrap();
    let h = (s.undo.len(), s.redo.len(), s.project.next_id);
    let v = op(s, "plan_linked_range_extract", args.clone());
    assert_eq!(serde_json::to_vec(&s.project).unwrap(), p);
    assert_eq!((s.undo.len(), s.redo.len(), s.project.next_id), h);
    v
}
fn blocked(s: &mut Session, args: &Value, reason: &str) {
    let p = plan(s, args);
    assert_eq!(p["admissible"], false, "{p}");
    assert!(p["blocker"].as_str().unwrap().contains(reason), "{p}");
    let mut q = args.clone();
    q["expected_plan_sha256"] = p["plan_sha256"].clone();
    bad(s, "apply_linked_range_extract", q, reason);
}
fn snapshot(s: &Session, id: &str) -> Vec<u8> {
    serde_json::to_vec(&s.project.editorial.sequences[id]).unwrap()
}
fn scene_child<'a>(s: &'a Session, parent: &str, clip: &str) -> &'a kimo_core::model::Clip {
    s.project.editorial.sequences[parent]
        .tracks
        .iter()
        .flat_map(|t| &t.clips)
        .find(|c| c.id == clip)
        .unwrap()
}
fn clip_geometry(s: &Session, id: &str, r: i64, a: i64, b: i64) {
    let c = s.project.find_clip(id).unwrap();
    assert_eq!(c.start, t(r));
    assert_eq!(c.in_point, t(a));
    assert_eq!(c.duration, t(b - a));
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Pic {
    A(i64),
    B(i64),
    ParentSolid,
    Protected,
    Empty,
}
fn scene_picture(f: i64) -> Pic {
    if f < 7 {
        Pic::A(2 + f)
    } else {
        Pic::B(10 + f - 7)
    }
}
fn source_at(f: i64, after: bool) -> Option<f64> {
    // Independent record-to-original-source map. The six root usage windows
    // deliberately include two copies of a canonical parent and three
    // geometrically different direct trims.
    let orig = if (0..15).contains(&f) {
        if after {
            if f >= 10 {
                return None;
            }
            if f < 5 { f } else { f + 5 }
        } else {
            f
        }
    } else if (15..20).contains(&f) {
        10 + f - 15
    } else if (20..25).contains(&f) {
        f - 20
    } else if (25..35).contains(&f) {
        if after {
            if f >= 30 {
                return None;
            }
            10 + f - 25
        } else {
            5 + f - 25
        }
    } else if (35..50).contains(&f) {
        let u = f - 35;
        if after {
            if u >= 10 {
                return None;
            }
            if u < 5 { u } else { u + 5 }
        } else {
            u
        }
    } else if (55..70).contains(&f) {
        let u = f - 55;
        if after {
            if u >= 10 {
                return None;
            }
            if u < 5 { u } else { u + 5 }
        } else {
            u
        }
    } else {
        return None;
    };
    Some(orig as f64)
}
fn expected_picture(f: i64, after: bool) -> Pic {
    if (50..55).contains(&f) {
        Pic::ParentSolid
    } else if (75..80).contains(&f) {
        Pic::Protected
    } else if let Some(u) = source_at(f, after) {
        scene_picture(u as i64)
    } else {
        Pic::Empty
    }
}
fn flat_reference(paths: &[PathBuf], after: bool) -> Session {
    let mut s = fresh();
    let tr = track(&mut s, "independent flat picture");
    let cams = paths[..2]
        .iter()
        .map(|p| id(&mut s, "import_media", json!({"path":p}), "asset_id"))
        .collect::<Vec<_>>();
    // Coalesce independent record-to-source ordinal runs, never call any
    // canonical, linked, trim, split, extract or instance tool here.
    let mut lo = 0;
    while lo < ROOT_END {
        let first = expected_picture(lo, after);
        let mut hi = lo + 1;
        while hi < ROOT_END {
            let next = expected_picture(hi, after);
            let continues = match (first, next) {
                (Pic::A(a), Pic::A(b)) | (Pic::B(a), Pic::B(b)) => b == a + hi - lo,
                _ => first == next,
            };
            if !continues {
                break;
            }
            hi += 1;
        }
        match first {
            Pic::A(src) | Pic::B(src) => {
                let idx = if matches!(first, Pic::A(_)) { 0 } else { 1 };
                let c = id(
                    &mut s,
                    "add_clip",
                    json!({"track_id":tr,"source_type":"media","asset_id":cams[idx],"start":t(lo),"duration":t(hi-lo),"in_point":t(src)}),
                    "clip_id",
                );
                op(&mut s, "set_audio", json!({"clip_id":c,"mute":true}));
            }
            Pic::ParentSolid | Pic::Protected => {
                let col = if first == Pic::ParentSolid {
                    json!([0.15, 0.6, 0.22])
                } else {
                    json!([0.2, 0.3, 0.4])
                };
                op(
                    &mut s,
                    "add_clip",
                    json!({"track_id":tr,"source_type":"solid","start":t(lo),"duration":t(hi-lo),"color":col}),
                );
            }
            Pic::Empty => {}
        }
        lo = hi;
    }
    s
}
fn frames(s: &mut Session) -> Vec<Vec<f32>> {
    // Small lossless fixtures, bounded source windows, full RGBA comparison.
    render::prepare_range(&s.project, &mut s.cache, 0., t(ROOT_END - 1)).unwrap();
    (0..ROOT_END)
        .map(|f| render::render_frame(&s.project, t(f), &s.cache).unwrap().d)
        .collect()
}
fn same(a: &[Vec<f32>], b: &[Vec<f32>]) {
    assert_eq!(a.len(), b.len());
    for (f, (a, b)) in a.iter().zip(b).enumerate() {
        assert_eq!(a.len(), b.len());
        if let Some(i) = a
            .iter()
            .zip(b)
            .position(|(x, y)| x.to_bits() != y.to_bits())
        {
            panic!("record frame {f} channel {i}: {} != {}", a[i], b[i]);
        }
    }
}
fn record_spans(after: bool) -> Vec<(i64, i64, i64)> {
    // (record in, record out, original scene in), all sample integral.
    if after {
        vec![
            (0, 5, 0),
            (5, 10, 10),
            (15, 20, 10),
            (20, 25, 0),
            (25, 30, 10),
            (35, 40, 0),
            (40, 45, 10),
            (55, 60, 0),
            (60, 65, 10),
        ]
    } else {
        vec![
            (0, 15, 0),
            (15, 20, 10),
            (20, 25, 0),
            (25, 35, 5),
            (35, 50, 0),
            (55, 70, 0),
        ]
    }
}
fn pcm(s: &Session, after: bool) {
    let data = kimo_core::audio::mix_strict(&s.project).unwrap();
    assert_eq!(data.len(), 2 * sample(ROOT_END) as usize);
    let spans = record_spans(after);
    for (i, v) in data.iter().enumerate() {
        let rec = i as i64 / 2;
        let ch = i as i64 % 2;
        let scene = spans.iter().find_map(|&(a, b, ip)| {
            (sample(a)..sample(b))
                .contains(&rec)
                .then(|| sample(ip) + rec - sample(a))
        });
        let code = if let Some(u) = scene {
            let a = i32::from(val(401 + u, ch, 1));
            let b = if (17..sample(15) - 33).contains(&u) {
                i32::from(val(901 + u - 17, ch, 19))
            } else {
                0
            };
            a + b
        } else {
            0
        };
        assert_eq!(
            v.to_bits(),
            (code as f32 / 32768.).to_bits(),
            "master sample {rec}/{ch} after={after}"
        );
    }
}

#[test]
fn canonical_leaf_ripple_conforms_direct_and_reused_parent_windows_atomically() {
    let dir = Dir::new();
    let paths = vec![
        dir.0.join("cam-a.mov"),
        dir.0.join("cam-b.mov"),
        dir.0.join("boom.wav"),
        dir.0.join("lav.wav"),
    ];
    movie(&paths[0], 3);
    movie(&paths[1], 29);
    wav(&paths[2], 1);
    wav(&paths[3], 19);
    let mut s = fresh();
    let assets = paths
        .iter()
        .map(|p| id(&mut s, "import_media", json!({"path":p}), "asset_id"))
        .collect::<Vec<_>>();
    op(&mut s, "pin_original_media", json!({"asset_ids":assets}));
    let (scene, tracks) = blank(&mut s, "Scene A", 3);
    let result = edit(
        &mut s,
        &scene,
        vec![
            e(
                "add_clip",
                json!({"track_id":tracks[0],"source_type":"media","asset_id":assets[0],"start":0,"duration":t(7),"in_point":t(2)}),
            ),
            e(
                "add_clip",
                json!({"track_id":tracks[0],"source_type":"media","asset_id":assets[1],"start":t(7),"duration":t(8),"in_point":t(10)}),
            ),
            e(
                "add_audio_clip",
                json!({"track_id":tracks[1],"asset_id":assets[2],"start":0,"duration":sample(15)as f64/48000.,"in_point":401./48000.}),
            ),
            e(
                "add_audio_clip",
                json!({"track_id":tracks[2],"asset_id":assets[3],"start":17./48000.,"duration":(sample(15)-50)as f64/48000.,"in_point":901./48000.}),
            ),
        ],
    );
    let clip_ids = result["results"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v["clip_id"].as_str().unwrap().to_owned())
        .collect::<Vec<_>>();
    edit(
        &mut s,
        &scene,
        vec![
            e("set_audio", json!({"clip_id":clip_ids[0],"mute":true})),
            e("set_audio", json!({"clip_id":clip_ids[1],"mute":true})),
        ],
    );
    let (parent, pt) = blank(&mut s, "Assembly", 2);
    let inside = place(&mut s, &scene, &pt[0], 0, 0, 15, Some(&parent));
    edit(
        &mut s,
        &parent,
        vec![e(
            "add_clip",
            json!({"track_id":pt[1],"source_type":"solid","start":t(15),"duration":t(5),"color":[0.15,0.6,0.22]}),
        )],
    );
    let root = track(&mut s, "master scenes");
    let other = track(&mut s, "protected record");
    let protected = id(
        &mut s,
        "add_clip",
        json!({"track_id":other,"source_type":"solid","start":t(75),"duration":t(5),"color":[0.2,0.3,0.4]}),
        "clip_id",
    );
    op(&mut s, "set_track", json!({"track_id":other,"locked":true}));
    let full = place(&mut s, &scene, &root, 0, 0, 15, None);
    let after_only = place(&mut s, &scene, &root, 15, 10, 5, None);
    let before_only = place(&mut s, &scene, &root, 20, 0, 5, None);
    let starts_in = place(&mut s, &scene, &root, 25, 5, 10, None);
    let assembly_a = place(&mut s, &parent, &root, 35, 0, 20, None);
    let assembly_b = place(&mut s, &parent, &root, 55, 0, 15, None);
    let anchor = mark(&mut s, 33);
    let unrelated = blank(&mut s, "Independent unused source", 1).0;
    let unrelated_before = snapshot(&s, &unrelated);
    op(
        &mut s,
        "save_sequence_revision",
        json!({"sequence_id":scene,"label":"before"}),
    );
    op(
        &mut s,
        "save_sequence_revision",
        json!({"sequence_id":parent,"label":"assembly_before"}),
    );
    let versions = serde_json::to_vec(&s.project.editorial.sequence_versions).unwrap();

    let args = json!({"sequence_id":scene,"instance_policy":"conform_source_windows","start_frame":CUT_IN,"end_frame":CUT_OUT,"track_ids":tracks,"boundary_mode":"split","marker_mode":"preserve"});
    let mut invalid = args.clone();
    invalid["start_frame"] = json!(4);
    blocked(&mut s, &invalid, "sample lattice");
    let mut incomplete = args.clone();
    incomplete["track_ids"] = json!([tracks[0], tracks[1]]);
    bad(
        &mut s,
        "plan_linked_range_extract",
        incomplete,
        "every authored source track",
    );
    let aux = track(&mut s, "external driver test");
    let driven = id(
        &mut s,
        "add_clip",
        json!({"track_id":aux,"source_type":"solid","start":t(70),"duration":t(1),"color":[0.7,0.2,0.1]}),
        "clip_id",
    );
    op(
        &mut s,
        "set_parent",
        json!({"clip_id":driven,"parent_id":full,"mode":"keep_local"}),
    );
    blocked(&mut s, &args, "binding");
    op(&mut s, "undo", json!({}));
    op(&mut s, "undo", json!({}));
    op(&mut s, "undo", json!({}));

    // A direct consumer entirely inside the deletion cannot disappear silently.
    place(&mut s, &scene, &root, 70, 5, 5, None);
    blocked(&mut s, &args, "fully consumed");
    op(&mut s, "undo", json!({}));
    // An affected parent that would lose its ending has a live full-duration
    // consumer. Do not implicitly retime the parent's outer placement.
    let (short, st) = blank(&mut s, "Unpadded parent", 1);
    place(&mut s, &scene, &st[0], 0, 0, 15, Some(&short));
    place(&mut s, &short, &root, 80, 0, 15, None);
    blocked(&mut s, &args, "outlive shortened parent");
    op(&mut s, "undo", json!({}));
    op(&mut s, "undo", json!({}));
    op(
        &mut s,
        "delete_sequence_source",
        json!({"sequence_id":short}),
    );
    op(&mut s, "set_track", json!({"track_id":root,"locked":true}));
    blocked(&mut s, &args, "locked");
    op(&mut s, "set_track", json!({"track_id":root,"locked":false}));
    // Generated IDs must be globally unused, not only absent from the
    // staged leaf. Deliberately collide with a separate live record clip.
    let counter = s.project.next_id;
    s.project.next_id = protected.trim_start_matches("clip").parse().unwrap();
    blocked(&mut s, &args, "collision");
    s.project.next_id = counter;
    let p = plan(&mut s, &args);
    assert_eq!(p["admissible"], true, "{p}");
    let mut q = args.clone();
    q["expected_plan_sha256"] = p["plan_sha256"].clone();
    let tmp = mark(&mut s, 73);
    bad(&mut s, "apply_linked_range_extract", q, "stale");
    op(&mut s, "remove_marker", json!({"marker_id":tmp}));
    let p = plan(&mut s, &args);
    assert_eq!(p["admissible"], true, "{p}");
    let mut q = args.clone();
    q["expected_plan_sha256"] = p["plan_sha256"].clone();
    let raw = std::fs::read(&paths[3]).unwrap();
    let mut corrupt = raw.clone();
    let n = corrupt.len() - 1;
    corrupt[n] ^= 1;
    std::fs::write(&paths[3], corrupt).unwrap();
    bad(&mut s, "apply_linked_range_extract", q, "identity");
    std::fs::write(&paths[3], raw).unwrap();

    let reference_before = frames(&mut flat_reference(&paths, false));
    let reference_after = frames(&mut flat_reference(&paths, true));
    same(&frames(&mut s), &reference_before);
    pcm(&s, false);
    let old_scene_revision = s.project.editorial.sequences[&scene].revision;
    let old_parent_revision = s.project.editorial.sequences[&parent].revision;
    let old_protected =
        serde_json::to_vec(s.project.tracks.iter().find(|t| t.id == other).unwrap()).unwrap();
    let markers = serde_json::to_vec(&s.project.markers).unwrap();
    let prior = serde_json::to_vec(&s.project).unwrap();
    let preview = plan(&mut s, &args);
    assert_eq!(preview["admissible"], true, "{preview}");
    let mut apply = args.clone();
    apply["expected_plan_sha256"] = preview["plan_sha256"].clone();
    let h = s.undo.len();
    let out = op(&mut s, "apply_linked_range_extract", apply);
    assert_eq!(s.undo.len(), h + 1);
    assert_eq!(out["changes"], preview["changes"]);
    let report = &out["changes"];
    assert_eq!(report["old_source_duration_frames"], OLD_END);
    assert_eq!(report["new_source_duration_frames"], 10);
    assert_eq!(report["removed_native_samples"], 8008);
    assert_eq!(report["instance_windows"].as_array().unwrap().len(), 7);
    assert_eq!(report["source_changes"]["created_clips"], 2);
    assert_eq!(
        s.project.editorial.sequences[&scene].revision,
        old_scene_revision + 1
    );
    assert_eq!(
        s.project.editorial.sequences[&parent].revision,
        old_parent_revision + 1
    );
    let child = scene_child(&s, &parent, &inside);
    assert_eq!(
        (child.start, child.in_point, child.duration),
        (0., 0., t(10))
    );
    clip_geometry(&s, &full, 0, 0, 10);
    clip_geometry(&s, &after_only, 15, 5, 10);
    clip_geometry(&s, &before_only, 20, 0, 5);
    clip_geometry(&s, &starts_in, 25, 5, 10);
    clip_geometry(&s, &assembly_a, 35, 0, 20);
    clip_geometry(&s, &assembly_b, 55, 0, 15);
    let source = &s.project.editorial.sequences[&scene];
    assert_eq!(
        source.tracks[0]
            .clips
            .iter()
            .map(|c| &c.id)
            .collect::<Vec<_>>(),
        vec![&clip_ids[0], &clip_ids[1]]
    );
    assert_eq!(source.tracks[0].clips[1].in_point, t(13));
    assert_eq!(source.tracks[1].clips[0].id, clip_ids[2]);
    assert_eq!(source.tracks[2].clips[0].id, clip_ids[3]);
    assert_eq!(
        source.tracks[1].clips[1].in_point,
        (401 + sample(10)) as f64 / 48000.
    );
    assert_eq!(
        source.tracks[2].clips[1].in_point,
        (901 + sample(10) - 17) as f64 / 48000.
    );
    assert_eq!(
        serde_json::to_vec(&s.project.editorial.sequence_versions).unwrap(),
        versions
    );
    assert_eq!(snapshot(&s, &unrelated), unrelated_before);
    assert_eq!(
        serde_json::to_vec(s.project.tracks.iter().find(|t| t.id == other).unwrap()).unwrap(),
        old_protected
    );
    assert_eq!(serde_json::to_vec(&s.project.markers).unwrap(), markers);
    assert_eq!(
        s.project
            .markers
            .iter()
            .find(|m| m.id == anchor)
            .unwrap()
            .time,
        t(33)
    );
    same(&frames(&mut s), &reference_after);
    pcm(&s, true);
    op(&mut s, "undo", json!({}));
    assert_eq!(serde_json::to_vec(&s.project).unwrap(), prior);
    same(&frames(&mut s), &reference_before);
    pcm(&s, false);
    op(&mut s, "redo", json!({}));
    same(&frames(&mut s), &reference_after);
    pcm(&s, true);
    let saved = dir.0.join("canonical.scene.kimo");
    op(&mut s, "save_project", json!({"path":saved}));
    let mut reopened = Session::new();
    op(&mut reopened, "load_project", json!({"path":saved}));
    same(&frames(&mut reopened), &reference_after);
    pcm(&reopened, true);
    assert_eq!(
        serde_json::to_vec(&reopened.project.editorial.sequence_versions).unwrap(),
        versions
    );
}
