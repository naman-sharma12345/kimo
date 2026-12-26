//! Generated, lossless, independent frame ordinals; no network or media pack.
use kimo_core::{
    commands::{dispatch, Session},
    model::{Project, Source, TimeMode},
    render::{self, Cache},
};
use serde_json::{json, Value};
use std::{
    io::Write,
    path::PathBuf,
    process::{Command, Stdio},
};

fn call(s: &mut Session, n: &str, a: Value) -> Value {
    dispatch(s, n, &a).unwrap_or_else(|e| panic!("{n}: {e}"))
}
fn session() -> Session {
    let mut s = Session::new();
    call(
        &mut s,
        "project_set",
        json!({"width":64,"height":64,"fps":24}),
    );
    s
}
fn solid(s: &mut Session, track: &Value, start: f64, color: Value) -> Value {
    call(
        s,
        "add_clip",
        json!({"track_id":track,"start":start,"duration":1.,"source_type":"solid","color":color}),
    )["clip_id"]
        .clone()
}
struct Ordinals(PathBuf);
impl Ordinals {
    fn make() -> Self {
        let p = std::env::temp_dir().join(format!(
            "kimo-nest-{}-{}.mkv",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let mut child = Command::new("ffmpeg")
            .args([
                "-v", "error", "-f", "rawvideo", "-pix_fmt", "rgb24", "-s", "64x64", "-r", "24",
                "-i", "pipe:0", "-an", "-c:v", "ffv1", "-threads", "1", "-pix_fmt", "bgr0", "-y",
            ])
            .arg(&p)
            .stdin(Stdio::piped())
            .spawn()
            .unwrap();
        let mut pipe = child.stdin.take().unwrap();
        for i in 0..48u8 {
            pipe.write_all(&vec![16 + 4 * i; 64 * 64 * 3]).unwrap();
        }
        drop(pipe);
        assert!(child.wait().unwrap().success());
        Self(p)
    }
}
impl Drop for Ordinals {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}
fn px(p: &Project, c: &Cache, f: usize) -> [u8; 4] {
    let im = render::render_frame(p, f as f64 / 24., c).unwrap();
    im.d[(32 * 64 + 32) * 4..(32 * 64 + 32) * 4 + 4]
        .iter()
        .map(|x| (x * 255.).round() as u8)
        .collect::<Vec<_>>()
        .try_into()
        .unwrap()
}

#[test]
fn lossless_cfr_ordinals_survive_trims_rates_nested_windows_and_cold_seek() {
    let file = Ordinals::make();
    let mut s = session();
    let t = call(&mut s, "add_track", json!({}))["track_id"].clone();
    let a = call(&mut s, "import_media", json!({"path":file.0}))["asset_id"].clone();
    let c = call(
        &mut s,
        "add_clip",
        json!({"track_id":t,"source_type":"media","asset_id":a,"start":0,"duration":2}),
    )["clip_id"]
        .clone();
    let mut ref_cache = Cache::new();
    render::prepare(&s.project, &mut ref_cache).unwrap();
    let reference = (0..48)
        .map(|f| px(&s.project, &ref_cache, f))
        .collect::<Vec<_>>();
    for (f, color) in reference.iter().enumerate() {
        assert!(
            (i32::from(color[0]) - (16 + f as i32 * 4)).abs() <= 2,
            "frame {f}: {color:?}"
        );
    }
    // Two levels plus three geometrically different instances sharing child IDs.
    let inner = call(&mut s, "group_clips", json!({"clip_ids":[c]}))["clip_id"].clone();
    let g = call(&mut s, "group_clips", json!({"clip_ids":[inner]}))["clip_id"].clone();
    call(&mut s, "move_clip", json!({"clip_id":g,"start":2}));
    let trim = call(&mut s, "duplicate_clip", json!({"clip_id":g,"start":5}))["clip_id"].clone();
    call(
        &mut s,
        "trim_clip",
        json!({"clip_id":trim,"in_point":0.5,"duration":1}),
    );
    let fast = call(&mut s, "duplicate_clip", json!({"clip_id":g,"start":7}))["clip_id"].clone();
    call(&mut s, "set_speed", json!({"clip_id":fast,"speed":2}));
    call(&mut s, "trim_clip", json!({"clip_id":fast,"duration":1}));
    let p: Project = serde_json::from_slice(&serde_json::to_vec(&s.project).unwrap()).unwrap();
    let mut hot = Cache::new_export();
    for (start, count, offset, rate) in [(48, 48, 0, 1), (120, 24, 12, 1), (168, 24, 0, 2)] {
        for first in (0..count).step_by(9) {
            let last = (first + 8).min(count - 1);
            render::prepare_export_range(
                &p,
                &mut hot,
                (start + first) as f64 / 24.,
                (start + last) as f64 / 24.,
            )
            .unwrap();
            for j in first..=last {
                assert_eq!(
                    px(&p, &hot, start + j),
                    reference[offset + j * rate],
                    "frame {}",
                    start + j
                );
            }
        }
        for j in [count - 1, 0, 1, count / 2] {
            let mut cold = Cache::new();
            render::prepare_original_scrub_frame(&p, &mut cold, (start + j) as f64 / 24.).unwrap();
            let want = offset + j * rate;
            assert!(
                cold.frames_of(c.as_str().unwrap())
                    .unwrap()
                    .covers(want, want),
                "cold window omitted {want}"
            );
            assert_eq!(px(&p, &cold, start + j), reference[want]);
        }
        assert_eq!(px(&p, &hot, start + count), [0, 0, 0, 255]);
    }
    // Simultaneous copies at different source positions: one clip ID needs
    // both windows. A last-writer-wins cache would silently hold the wrong ID.
    call(&mut s, "move_clip", json!({"clip_id":trim,"start":2}));
    let mut cache = Cache::new();
    render::prepare_original_scrub_frame(&s.project, &mut cache, 2.25).unwrap();
    assert!(cache.frames_of(c.as_str().unwrap()).unwrap().covers(6, 18));
    assert_eq!(px(&s.project, &cache, 54), reference[18]);
}

#[test]
fn reverse_and_freeze_sample_inside_half_open_window_and_ramp_fails_closed() {
    let mut s = session();
    let t = call(&mut s, "add_track", json!({}))["track_id"].clone();
    let a = solid(&mut s, &t, 0., json!([1, 0, 0]));
    let b = solid(&mut s, &t, 1., json!([0, 1, 0]));
    let g = call(&mut s, "group_clips", json!({"clip_ids":[a,b]}))["clip_id"].clone();
    let id = g.as_str().unwrap();
    s.project.find_clip_mut(id).unwrap().time_mode = TimeMode::Reverse;
    assert_eq!(px(&s.project, &s.cache, 0), [0, 255, 0, 255]);
    assert_eq!(px(&s.project, &s.cache, 23), [0, 255, 0, 255]);
    assert_eq!(px(&s.project, &s.cache, 24), [255, 0, 0, 255]);
    assert_eq!(px(&s.project, &s.cache, 47), [255, 0, 0, 255]);
    s.project.find_clip_mut(id).unwrap().time_mode = TimeMode::Freeze { at: 1.5 };
    for f in [0, 17, 47] {
        assert_eq!(px(&s.project, &s.cache, f), [0, 255, 0, 255]);
    }
    s.project.find_clip_mut(id).unwrap().time_mode = TimeMode::Normal;
    let undo = s.undo.len();
    let err = dispatch(
        &mut s,
        "set_speed_ramp",
        &json!({"clip_id":id,"keys":[[0,1],[1,2]]}),
    )
    .unwrap_err();
    assert!(err.contains("nonlinear"));
    assert_eq!(undo, s.undo.len());
    // Also verify an old persisted unsupported clock cannot silently render as 1x.
    s.project.find_clip_mut(id).unwrap().speed_curve = Some(kimo_core::keyframe::Prop::new(1.));
    let err = render::prepare_range(&s.project, &mut s.cache, 0., 0.).unwrap_err();
    assert!(err.contains(id) && err.contains("nonlinear"), "{err}");
    let err = render::render_frame(&s.project, 0., &s.cache)
        .err()
        .unwrap();
    assert!(err.contains(id) && err.contains("nonlinear"), "{err}");
}

#[test]
fn restores_original_tracks_and_refuses_lossy_flatten_atomically() {
    let mut s = session();
    let a = call(&mut s, "add_track", json!({}))["track_id"].clone();
    let b = call(&mut s, "add_track", json!({}))["track_id"].clone();
    let x = solid(&mut s, &a, 3., json!([1, 0, 0]));
    let y = solid(&mut s, &b, 3.5, json!([0, 1, 0]));
    let original = serde_json::to_value(&s.project.tracks).unwrap();
    let g = call(&mut s, "group_clips", json!({"clip_ids":[x,y]}))["clip_id"].clone();
    let id = g.as_str().unwrap();
    if let Source::Precomp { tracks, .. } = &s.project.find_clip(id).unwrap().source {
        for inner in tracks {
            assert!(s.project.tracks.iter().all(|t| t.id != inner.id));
        }
    } else {
        panic!()
    }
    let grouped = serde_json::to_value(&s.project.tracks).unwrap();
    call(&mut s, "trim_clip", json!({"clip_id":g,"in_point":0.25}));
    let before = serde_json::to_value(&s.project).unwrap();
    let undo = s.undo.len();
    assert!(dispatch(&mut s, "ungroup_clip", &json!({"clip_id":g}))
        .unwrap_err()
        .contains("discard"));
    assert_eq!(before, serde_json::to_value(&s.project).unwrap());
    assert_eq!(undo, s.undo.len());
    call(&mut s, "undo", json!({}));
    assert_eq!(serde_json::to_value(&s.project.tracks).unwrap(), grouped);
    call(&mut s, "ungroup_clip", json!({"clip_id":g}));
    assert_eq!(serde_json::to_value(&s.project.tracks).unwrap(), original);
    call(&mut s, "undo", json!({}));
    assert_eq!(serde_json::to_value(&s.project.tracks).unwrap(), grouped);
    call(&mut s, "redo", json!({}));
    assert_eq!(serde_json::to_value(&s.project.tracks).unwrap(), original);
    s.project.track_mix.insert(
        a.as_str().unwrap().into(),
        kimo_core::model::TrackMix {
            gain_db: -6.,
            ..Default::default()
        },
    );
    let before = serde_json::to_value(&s.project).unwrap();
    assert!(dispatch(&mut s, "group_clips", &json!({"clip_ids":[x,y]}))
        .unwrap_err()
        .contains("routing"));
    assert_eq!(serde_json::to_value(&s.project).unwrap(), before);
}

#[test]
fn rejects_cross_track_restack_and_preserves_matte_between_selected_clips() {
    let mut s = session();
    let tracks = (0..3)
        .map(|_| call(&mut s, "add_track", json!({}))["track_id"].clone())
        .collect::<Vec<_>>();
    let red = solid(&mut s, &tracks[0], 0., json!([1., 0., 0.]));
    let blue = solid(&mut s, &tracks[1], 0., json!([0., 0., 1.]));
    let green = solid(&mut s, &tracks[2], 0., json!([0., 1., 0.]));
    call(
        &mut s,
        "set_property",
        json!({"clip_id":green,"property":"opacity","value":0.25}),
    );
    let before = serde_json::to_vec(&s.project).unwrap();
    let before_pixel = px(&s.project, &s.cache, 12);
    assert!(before_pixel[2] > before_pixel[0]);
    assert!(
        dispatch(&mut s, "group_clips", &json!({"clip_ids":[red,green]}))
            .unwrap_err()
            .contains("paint order")
    );
    assert_eq!(serde_json::to_vec(&s.project).unwrap(), before);
    assert_eq!(px(&s.project, &s.cache, 12), before_pixel);
    // The driver and driven layer travel together: no false "clip removed"
    // cleanup may strip the reference while they live inside the group.
    let params = json!({"clip_id":green,"matte_clip_id":blue,"mode":"alpha"});
    call(&mut s, "set_track_matte", params);
    let expected = px(&s.project, &s.cache, 12);
    let g = call(&mut s, "group_clips", json!({"clip_ids":[blue,green]}))["clip_id"].clone();
    let Source::Precomp { tracks, .. } = &s.project.find_clip(g.as_str().unwrap()).unwrap().source
    else {
        panic!()
    };
    let reference = tracks
        .iter()
        .flat_map(|t| &t.clips)
        .find(|c| c.id == green.as_str().unwrap())
        .unwrap()
        .mask
        .as_ref()
        .unwrap()
        .matte
        .as_ref()
        .unwrap();
    assert_eq!(reference.source, blue.as_str().unwrap());
    assert_eq!(px(&s.project, &s.cache, 12), expected);
}
#[test]
fn preserves_split_edit_extent_across_group_and_ungroup_without_source_access() {
    let mut s = session();
    let t = call(&mut s, "add_track", json!({}))["track_id"].clone();
    let id = solid(&mut s, &t, 4., json!([1., 1., 1.]));
    let c = s.project.find_clip_mut(id.as_str().unwrap()).unwrap();
    c.source = Source::Media {
        asset: "offline-sound".into(),
    };
    c.in_point = 0.5;
    c.audio.lead = 0.75;
    c.audio.tail = 0.25;
    let before = serde_json::to_vec(&s.project.tracks).unwrap();
    let result = call(&mut s, "group_clips", json!({"clip_ids":[id]}));
    assert_eq!(result["start"], 3.5);
    assert_eq!(result["duration"], 1.75);
    let g = result["clip_id"].clone();
    let Source::Precomp { tracks, .. } = &s.project.find_clip(g.as_str().unwrap()).unwrap().source
    else {
        panic!()
    };
    assert_eq!(tracks[0].clips[0].start, 0.5);
    call(&mut s, "ungroup_clip", json!({"clip_id":g}));
    assert_eq!(serde_json::to_vec(&s.project.tracks).unwrap(), before);
}

#[test]
fn persisted_sibling_anchors_restore_layer_order_and_are_garbage_collected() {
    let mut s = session();
    let t = call(&mut s, "add_track", json!({}))["track_id"].clone();
    // Existing draw order deliberately differs from chronological order.
    let a = solid(&mut s, &t, 1., json!([1, 0, 0]));
    solid(&mut s, &t, 8., json!([0, 0, 1]));
    let b = solid(&mut s, &t, 2., json!([0, 1, 0]));
    solid(&mut s, &t, 7., json!([1, 1, 0]));
    let before = serde_json::to_value(&s.project.tracks).unwrap();
    let g = call(&mut s, "group_clips", json!({"clip_ids":[a,b]}))["clip_id"].clone();
    let mut restored = session();
    restored.project = serde_json::from_slice(&serde_json::to_vec(&s.project).unwrap()).unwrap();
    call(&mut restored, "ungroup_clip", json!({"clip_id":g}));
    assert_eq!(
        serde_json::to_value(&restored.project.tracks).unwrap(),
        before
    );
    assert!(restored.project.editorial.group_origins.is_empty());
    let dupe = call(&mut s, "duplicate_clip", json!({"clip_id":g,"start":9}))["clip_id"].clone();
    let err = dispatch(&mut s, "ungroup_clip", &json!({"clip_id":g})).unwrap_err();
    assert!(err.contains("duplicate clip id"), "{err}");
    call(&mut s, "delete_clip", json!({"clip_id":dupe}));
    assert!(!s.project.editorial.group_origins.is_empty());
    call(&mut s, "delete_clip", json!({"clip_id":g}));
    assert!(s.project.editorial.group_origins.is_empty());
}

#[test]
fn broad_range_never_opens_offline_media_at_the_excluded_instance_out() {
    let mut s = session();
    let t = call(&mut s, "add_track", json!({}))["track_id"].clone();
    let x = solid(&mut s, &t, 0., json!([1, 0, 0]));
    let y = solid(&mut s, &t, 1., json!([0, 1, 0]));
    let g = call(&mut s, "group_clips", json!({"clip_ids":[x,y]}))["clip_id"].clone();
    let group = s.project.find_clip_mut(g.as_str().unwrap()).unwrap();
    group.start = 2.;
    group.duration = 1.;
    let Source::Precomp { tracks, .. } = &mut group.source else {
        panic!()
    };
    std::sync::Arc::make_mut(&mut tracks[0].clips[1]).source = Source::Media {
        asset: "offline beyond the out point".into(),
    };
    render::prepare_range(&s.project, &mut s.cache, 2., 4.).unwrap();
    assert_eq!(px(&s.project, &s.cache, 71), [255, 0, 0, 255]);
    assert_eq!(px(&s.project, &s.cache, 72), [0, 0, 0, 255]);
}
