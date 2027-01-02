//! RV-7: `Project::external_refs` is the single source of truth for file paths held by a project.
//! 1 fixture using every path-bearing feature -> exact expected table; 2 reflection guard: every "/refs/..." string in the serialized project is reported;
//! 3 set_ref round-trips every locator; 4 source-scan guard: a new path-ish serde field / effect string key that is not registered fails this test;
//! 5 resolve_path rules.
use kimo_core::deps::{asset_kind, resolve_path, How, RefKind};
use kimo_core::model::Project;
use serde_json::{json, Value};
use std::collections::BTreeSet;

fn fixture() -> Project {
    let mut p = Project::default();
    let clip = |id: &str, source: Value| json!({"id": id, "source": source, "start": 0.0, "duration": 1.0, "in_point": 0.0, "speed": 1.0, "props": {}, "effects": [], "blend": "normal"});
    let mut v = serde_json::to_value(&p).unwrap();
    v["assets"] = json!({
        "v1": {"id": "v1", "path": "/refs/media/v1.mp4", "width": 64, "height": 36, "duration": 1.0, "fps": 25.0},
        "v2": {"id": "v2", "path": "/refs/media/sub dir/v2 \u{00e9}.mov", "width": 64, "height": 36, "duration": 1.0, "fps": 25.0},
        "i1": {"id": "i1", "path": "/refs/img/i1.png", "width": 64, "height": 36, "duration": 0.0, "fps": 0.0},
        "i2": {"id": "i2", "path": "refs_rel/i2.JPG", "width": 64, "height": 36, "duration": 0.0, "fps": 0.0},
        "a1": {"id": "a1", "path": "/refs/audio/a1.wav", "width": 0, "height": 0, "duration": 2.0, "fps": 0.0}});
    let mut shape = clip("shape1", json!({"type": "shape", "shape": "rect", "width": 10.0, "height": 10.0, "fill": [1.0, 1.0, 1.0], "stroke_width": 0.0, "stroke_color": [0.0, 0.0, 0.0], "sides": 4, "corner_radius": 0.0}));
    shape["effects"] = json!([
        {"id": "e1", "kind": "lut", "params": {}, "strings": {"path": "/refs/luts/look.cube"}},
        {"id": "e2", "kind": "lut", "params": {}, "strings": {"cube_text": "TITLE x"}},
        {"id": "e3", "kind": "ocio_transform", "params": {}, "strings": {"config_path": "/refs/ocio/config.ocio"}},
        {"id": "e4", "kind": "blur", "params": {}, "strings": {"path": "/not/a/ref/because/not/lut"}},
        {"id": "e5", "kind": "displace", "params": {}, "strings": {"aux_path": "/refs/img/displacement.kimopx"}}]);
    shape["mask"] = json!({"shape": "stack", "props": {}, "invert": false, "layers": [{"id": "m1", "kind": "matte", "strings": {"dir": "/refs/matte/shot1"}}]});
    shape["grade_graph"] = json!({"nodes": {"n1": {"id": "n1", "kind": "effect", "effect": {"id": "ge", "kind": "lut", "params": {}, "strings": {"path": "/refs/luts/node.cube"}}, "mask": {"id": "nm", "kind": "matte", "strings": {"dir": "/refs/matte/node"}}}, "n2": {"id": "n2", "kind": "effect", "effect": {"id": "ge2", "kind": "displace", "params": {}, "strings": {"aux_path": "/refs/img/node_input.kimopx"}}}}, "output": "n1"});
    let text_file = clip("text1", json!({"type": "text", "text": "hi", "font": "/refs/fonts/Custom.ttf", "size": 40.0, "color": [1.0, 1.0, 1.0], "letter_spacing": 0.0, "stroke_width": 0.0, "stroke_color": [0.0, 0.0, 0.0], "shadow": 0.0, "align": "center"}));
    let text_family = clip("text2", json!({"type": "text", "text": "hi", "font": "Inter", "size": 40.0, "color": [1.0, 1.0, 1.0], "letter_spacing": 0.0, "stroke_width": 0.0, "stroke_color": [0.0, 0.0, 0.0], "shadow": 0.0, "align": "center"}));
    let nested_text = clip("text3", json!({"type": "text", "text": "in", "font": "/refs/fonts/Nested.otf", "size": 40.0, "color": [1.0, 1.0, 1.0], "letter_spacing": 0.0, "stroke_width": 0.0, "stroke_color": [0.0, 0.0, 0.0], "shadow": 0.0, "align": "center"}));
    let precomp = clip("pre1", json!({"type": "precomp", "tracks": [{"id": "ptrack", "clips": [nested_text]}]}));
    let shards = clip("shards1", json!({"type": "shard_burst", "plane": {"occlusion": "/refs/occ/occ_%04d.png", "texture": "/refs/img/tex.png"}}));
    let code = clip("code1", json!({"type": "code", "dir": "/refs/code/orbit", "entry": "index.html", "width": 64, "height": 36}));
    v["tracks"] = json!([{"id": "t1", "clips": [shape, text_file, text_family, precomp, shards, code]}]);
    v["occluders"] = json!({"occ1": {"src": "shape1", "src_start": 0.0, "path": "/refs/media/v1.mp4", "src_time": 0.0, "q0": [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]], "soft": 0.0, "chroma": 0.0, "w": 4, "h": 4}});
    v["ocio_view_delivery"] = json!({"config_path": "/refs/ocio/delivery.ocio", "source": "a", "display": "b", "view": "c", "input_gamut": 0, "output_gamut": 0, "output_transfer": 0});
    v["display_finish"] = json!({"binding":{"working_gamut":3,"output_gamut":0,"output_transfer":1,"reference_white":100.0,"tone_map":false,"gamut_compress":false},"steps":[{"kind":"lut","path":"/refs/luts/delivery.cube","sha256":"fixture","intensity":1.0}]});
    p = serde_json::from_value(v).unwrap_or_else(|e| panic!("fixture does not deserialize: {e}"));
    p
}

#[test]
fn table_is_exact() {
    let p = fixture(); let got: Vec<(String, String, String)> = p.external_refs().into_iter().map(|r| (format!("{:?}", r.kind), r.field, r.path)).collect();
    let want: Vec<(&str, &str, &str)> = vec![
        ("Audio", "assets[a1].path", "/refs/audio/a1.wav"), ("Image", "assets[i1].path", "/refs/img/i1.png"), ("Image", "assets[i2].path", "refs_rel/i2.JPG"),
        ("Media", "assets[v1].path", "/refs/media/v1.mp4"), ("Media", "assets[v2].path", "/refs/media/sub dir/v2 \u{00e9}.mov"),
        ("Media", "occluders[occ1].path", "/refs/media/v1.mp4"), ("Other", "ocio_view_delivery.config_path", "/refs/ocio/delivery.ocio"),
        ("Lut", "display_finish.steps[0].path", "/refs/luts/delivery.cube"),
        ("Lut", "clip[shape1].effects[0].strings.path", "/refs/luts/look.cube"), ("Other", "clip[shape1].effects[2].strings.config_path", "/refs/ocio/config.ocio"),
        ("Image", "clip[shape1].effects[4].strings.aux_path", "/refs/img/displacement.kimopx"),
        ("Other", "clip[shape1].mask.layers[0].strings.dir", "/refs/matte/shot1"),
        ("Lut", "clip[shape1].grade_graph.nodes[n1].effect.strings.path", "/refs/luts/node.cube"), ("Other", "clip[shape1].grade_graph.nodes[n1].mask.strings.dir", "/refs/matte/node"), ("Image", "clip[shape1].grade_graph.nodes[n2].effect.strings.aux_path", "/refs/img/node_input.kimopx"),
        ("Font", "clip[text1].source.font", "/refs/fonts/Custom.ttf"), ("Font", "clip[text2].source.font", "Inter"), ("Font", "clip[text3].source.font", "/refs/fonts/Nested.otf"),
        ("Occlusion", "clip[shards1].source.plane.occlusion", "/refs/occ/occ_%04d.png"), ("Image", "clip[shards1].source.plane.texture", "/refs/img/tex.png"),
        ("Other", "clip[code1].source.dir", "/refs/code/orbit")];
    let want: Vec<(String, String, String)> = want.into_iter().map(|(a, b, c)| (a.into(), b.into(), c.into())).collect();
    assert_eq!(got, want);
    let fam: Vec<_> = p.external_refs().into_iter().filter(|r| r.family).map(|r| r.path).collect(); assert_eq!(fam, vec!["Inter"]);
}

#[test]
fn reflection_every_ref_string_is_reported() {
    let p = fixture(); let v = serde_json::to_value(&p).unwrap();
    fn walk(v: &Value, out: &mut BTreeSet<String>) { match v { Value::String(s) if s.starts_with("/refs/") || s.starts_with("refs_rel/") => { out.insert(s.clone()); } Value::Array(a) => a.iter().for_each(|x| walk(x, out)), Value::Object(o) => o.values().for_each(|x| walk(x, out)), _ => {} } }
    let mut in_json = BTreeSet::new(); walk(&v, &mut in_json);
    let reported: BTreeSet<String> = p.external_refs().into_iter().filter(|r| !r.family).map(|r| r.path).collect();
    // the only path-looking string that is deliberately NOT a reference is the `path` key of a non-lut effect
    in_json.remove("/not/a/ref/because/not/lut");
    assert_eq!(in_json, reported, "a path-bearing field is serialized but not reported by external_refs (register it in deps.rs)");
}

#[test]
fn set_ref_round_trips_every_locator_and_rejects_unknown() {
    let mut p = fixture(); let refs = p.external_refs();
    for (i, r) in refs.iter().enumerate() {
        let np = format!("/moved/{i}/{}", r.path.rsplit('/').next().unwrap()); p.set_ref(&r.field, &np).unwrap_or_else(|e| panic!("{}: {e}", r.field));
        assert_eq!(p.external_refs()[i].path, np, "{}", r.field); assert_eq!(p.external_refs()[i].field, r.field);
        p.set_ref(&r.field, &r.path).unwrap();
    }
    assert_eq!(p.external_refs(), refs);
    for bad in ["", "assets[nope].path", "assets[v1].width", "clip[ghost].source.font", "clip[shape1].effects[3].strings.path", "clip[shape1].effects[1].strings.path", "clip[shape1].source.font", "a..b", "x[unclosed"] { assert!(p.set_ref(bad, "/x").is_err(), "{bad} should be rejected"); }
}

#[test]
fn resolve_path_rules() {
    use std::path::Path;
    #[cfg(windows)]
    let (d,abs)=(Path::new(r"C:\proj\dir"),Path::new(r"D:\abs\a.mp4"));
    #[cfg(not(windows))]
    let (d,abs)=(Path::new("/proj/dir"),Path::new("/abs/a.mp4"));
    let r=resolve_path(Some(d),abs.to_str().unwrap());
    assert_eq!((r.path.as_path(),r.how),(abs,How::Abs));
    for rel in ["media/a.mp4","../x/a.mp4"] {
        let r=resolve_path(Some(d),rel);
        assert_eq!((r.path,r.how),(d.join(rel),How::Rel));
    }
    let r=resolve_path(None,"a.mp4");
    assert_eq!((r.path.as_path(),r.how),(Path::new("a.mp4"),How::Rel));
    #[cfg(windows)]
    {
        // A Windows-authored relative path is project-relative, not a foreign
        // literal. Absolute drive/UNC paths remain absolute. A rooted path
        // without a drive uses the project's drive.
        for rel in [r"media\a.mp4",r"..\x\a.mp4",r"\abs\a.mp4"] {
            let r=resolve_path(Some(d),rel);
            assert_eq!((r.path,r.how),(d.join(rel),How::Rel));
        }
        for abs in [r"C:\Users\me\a.mp4","D:/x/a.mp4",r"\\server\share\x.mov",r"\\?\D:\x\a.mp4"] {
            let r=resolve_path(Some(d),abs);
            assert_eq!((r.path.as_path(),r.how),(Path::new(abs),How::Abs));
        }
        let r=resolve_path(Some(d),r"D:x\a.mp4");
        assert_eq!((r.path.as_path(),r.how),(Path::new(r"D:x\a.mp4"),How::WindowsStyle));
        let r=resolve_path(None,r"\x\a.mp4");
        assert_eq!((r.path.as_path(),r.how),(Path::new(r"\x\a.mp4"),How::WindowsStyle));
    }
    #[cfg(not(windows))]
    for w in [r"C:\Users\me\a.mp4",r"media\a.mp4","D:/x/a.mp4",r"D:x\a.mp4",r"\\server\share\x.mov"] {
        let r=resolve_path(Some(d),w);
        assert_eq!((r.path.as_path(),r.how),(Path::new(w),How::WindowsStyle));
    }
    assert_eq!(asset_kind("x.WAV"), RefKind::Audio); assert_eq!(asset_kind("x.exr"), RefKind::Image); assert_eq!(asset_kind("x.mkv"), RefKind::Media);
}

/// Source-scan guard. Any struct field or effect-string key whose NAME looks like a file reference must be listed here, either as a reference
/// (handled by deps.rs) or as a documented non-reference. A new `path`/`file`/`src`/`lut`/`font`/`texture`/`occlusion`/`*_path`/`*_file`/`*_dir` field fails this test
/// until it is registered, which forces it through external_refs / set_ref / collect / relink.
#[test]
fn unregistered_path_fields_fail() {
    // (file, field) -> why
    let registered: &[(&str, &str, &str)] = &[
        ("ext/verified_exr_sequence.rs", "file", "verified sequence manifest member is a canonical numbered filename within explicitly admitted source directory; not a persisted project path"),
        ("ext/verified_exr_sequence/output_package.rs", "file", "fixed canonical numbered output member inside engine-owned staged sequence, not a persisted Project path"),
        ("ext/verified_exr_sequence/crypto_shot.rs", "file", "reviewed canonical numbered rank companion manifest member; persistent companion is normal resolved auxiliary effect path"),
        ("ext/verified_exr_sequence/shot_probe.rs","source_path","one-shot caller-reviewed original EXR, SHA-bound bounded snapshot; no persisted Project path"),
        ("ext/verified_exr_sequence/shot_textures.rs", "source_path", "transient caller-reviewed exact TIFF path; bounded original fingerprint and private immutable mip input; not persisted in Project"),
        ("ext/production_bwf/matchback.rs", "source_path", "transient explicitly reviewed polyphonic BWF source, resolved and guarded full-SHA snapshots; only relative pinned mono Asset.path persists in the new project"),
        ("ext/production_bwf/bed_reel.rs", "dest_dir", "transient explicit create-only native reel package directory; never persisted in project"),
        ("ext/production_bwf/bed_localization.rs", "dest_dir", "transient create-only reviewed localized native reel package; never persisted in Project"),
        ("ext/production_bwf/bed_adm.rs", "dest_dir", "transient create-only reviewed native BW64 ADM output package; never persisted in Project"),
        ("ext/production_bwf/bed_shared_master.rs", "dest_dir", "explicit transient new shared mastered localization delivery directory, not a Project field"),
        ("color/deep/io/raw/chromatic_affine.rs", "file", "reviewed sealed utility sequence fixed original member relative to explicit package directory, not persisted in Project"),
        ("ext/op1a_master.rs", "file", "transient exact reviewed picture print manifest member within explicit pinned original package; not in Project"),
        ("ext/verified_dng.rs", "file", "transient reviewed original DNG sequence manifest member; actual Asset.path and content pin retain project path identity"),
        ("ext/production_bwf/binaural_monitor.rs", "path", "one-shot explicit reviewed mono measured ear IR, pinned private snapshot; not Project"),
        ("ext/production_bwf/binaural_monitor.rs", "source_path", "one-shot reviewed exact native discrete BWF bed, pinned private capture; not Project"),
        ("ext/production_bwf/binaural_monitor.rs", "dest_dir", "transient explicit create-only binaural monitor package destination, not Project"),
        ("ext/production_bwf/elastic_dialogue.rs", "source_path", "one-shot explicit reviewed physical PCM24 BWF input bound to actual full source digest; not Project"),
        ("ext/production_bwf/elastic_dialogue.rs", "dest_dir", "explicit create-only native elastic performance output package; not Project"),
        ("ext/verified_exr_sequence/stereo_view/raw_package.rs", "file", "fixed generated native intermediate-view package member, not Project"),
        ("ext/verified_exr_sequence/stereo_depth/raw_package.rs", "file", "output-only fixed raw depth utility manifest member inside atomic generated package, not Project"),
        ("ext/production_bwf/room_response.rs", "source_path", "one-shot reviewed exact physical PCM24/iXML acquisition; fully pinned private measurement input, not Project"),
        ("ext/production_bwf/room_response.rs", "dest_dir", "transient create-only reviewed impulse-response package, not Project"),
        ("ext/production_bwf/mic_alignment.rs", "source_path", "one-shot explicit reviewed physical PCM24/iXML original, fully pinned and privately snapshotted; no project path"),
        ("ext/production_bwf/mic_alignment.rs", "dest_dir", "transient explicit create-only microphone alignment native package; not persisted in Project"),
        ("ext/production_bwf/declipping.rs", "source_path", "explicit reviewed PCM24 BWF original bounded and pinned for one restoration call"),
        ("ext/production_bwf/declipping.rs", "dest_dir", "transient explicit new verified hard clipping restoration package output, not persisted in Project"),
        ("ext/verified_dpx.rs", "file", "transient reviewed manifest member; exact bound canonical original uses registered Asset.path"),
        ("ext/production_bwf/bed_cinema.rs", "dest_dir", "transient explicit new verified cinema sound-track package output, not in Project"),
        ("ext/production_bwf/bed_cinema.rs", "file", "reviewed reel manifest fixed selected original member checked under explicit input directory; not in Project"),
        ("ext/production_bwf/bed_adm_import.rs", "path", "explicit one-shot reviewed foreign BW64 source path, fully hash-pinned and staged; never persisted in Project"),
        ("ext/production_bwf/bed_adm_import.rs", "dest_dir", "transient create-only verified portable native object sound project package"),
        ("ext/conform_source_media/scene_plate.rs", "file", "canonical numbered reviewed original/facility EXR member within explicit package directory; never persisted in Project"),
        ("ext/production_bwf/bed_localization.rs", "file", "fixed canonical layout member of reviewed input/output reel manifest; never persisted in Project"),
        ("ext/production_bwf/bed_qc.rs", "file", "reviewed fixed canonical bed output member validated against exact layout; not a persisted Project path"),
        ("ext/production_bwf/bed_print.rs", "dest_dir", "one-shot create-only verified native speaker bed package directory, never persisted in Project"),
        ("ext/production_bwf/matchback.rs", "dest_dir", "transient explicit new create-only portable sound project directory, not a Project file reference"),
        ("ext/production_bwf/expand.rs", "path", "fixed generated mono BWF member name in private package stage; persistent reference is normal pinned relative Asset.path"),
        ("ext/verified_project_package/resources.rs", "path", "verified package manifest relative license notice member; validated within package, never persisted in Project"),
        ("ext/verified_project_package/resources.rs", "license_path", "transient caller-supplied redistribution notice path bound to exact font SHA; not a project field"),
        ("sequence/merge.rs", "path", "merge conflict logical JSON property locator, never a filesystem path"),
        ("ext/scene_usda/mod.rs", "path", "caller scene USDA output in transient Args; embedded scene/geometry not a project path"),
        ("ext/surround_master/stem_import.rs", "file", "transient bounded TAR manifest member name, mapped to verified internal archive entry; never a persisted project path"),
        ("ext/flat_exr_aux/motion.rs", "path", "transient raw motion AOV attachment request; persisted project companion is existing Effect.strings.aux_path, original beauty Asset.path"),
        ("ext/camera_tracker/verified_lens.rs", "dest_dir", "explicit caller destination for new verified lens pair, no persisted project path"),
        ("ext/camera_tracker/verified_lens.rs", "file", "manifest member fixed map filename verified within selected pair directory, never a project path"),
        ("ext/track_diag/donor_plate.rs", "path", "transient caller-selected SHA-bound binary mask or new staged plate output; no project field"),
        ("threed/scene_environment.rs", "source_path", "explicit caller-supplied transient one-shot HDR environment map; bounded flat EXR reader; not persisted in Project"),
        ("threed/scene_texture.rs", "path", "explicit caller-supplied transient texture for one-shot native scene-linear beauty; not persisted in project"),
        ("ext/scene_shadow_catcher.rs", "path", "explicit caller-supplied one-shot shadow plate registration; not persisted in Project"),
        ("ext/flat_exr_aux.rs", "path", "transient raw AOV attachment request; persisted external path is registered Effect.strings.aux_path and beauty Asset.path"),
        ("ext/st_map.rs", "path", "transient raw map request/routing/cache identity; persisted map uses registered Effect.strings.aux_path and host Project::resolve"),
        ("color/exr_channels.rs", "source_path", "per-call EXR extraction input; request struct is never persisted in Project"),
        ("color/exr_channels.rs", "path", "per-call EXR extraction output; request struct is never persisted in Project"),
        ("color/exr_channels/crypto.rs", "source_path", "empty transient shared decoder Request field (actual canonical pinned companion path passed explicitly)"),
        ("color/exr_channels/crypto.rs", "path", "empty transient shared decoder Request field, no output file is opened"),
        ("ext/add_keyword_pops.rs", "font", "temporary TypeOpts from caller; resulting text clips use registered Source::Text.font"),
        ("ext/caption_engine.rs", "path", "VisibleMedia analysis record, already resolved with Project::resolve"),
        ("ext/caption_engine.rs", "font", "per-call caption Style; emitted text clips use registered Source::Text.font"),
        ("ext/chart_tools.rs", "font", "per-call chart Style; font choice copied to registered Source::Text.font or used in immediate layout"),
        ("ext/export_fast.rs", "path", "Seg/Aud transient export plan; original asset paths resolved with Project::resolve while building it"),
        ("ext/export_hybrid.rs", "path", "PicClip transient export plan; original asset path resolved with Project::resolve while building it"),
        ("ext/lottie.rs", "font", "temporary imported Lottie text node; stored text clip uses registered Source::Text.font"),
        ("render/temporal_media.rs", "path", "runtime Origin for resolved media/proxy checkout; not serialized in Project"),
        ("vision/models.rs", "file", "fixed pinned model registry filename under model cache, or error diagnostic; not project input"),
        ("ext/track_diag/apply_fit.rs", "path", "runtime-only resolved SourceBinding path; never persisted in project or returned as external reference"),
        ("model.rs", "path", "REF Asset.path and OccSpec.path"), ("model.rs", "font", "REF Source::Text.font"),
        ("shards.rs", "occlusion", "REF Plane.occlusion"), ("shards.rs", "texture", "REF Plane.texture"),
        ("color/view_video.rs", "config_path", "REF Project.ocio_view_delivery.config_path"),
        ("color/display_finish.rs", "path", "REF Project.display_finish.steps[].path, or transient request step"),
        ("proxy.rs", "path", "REF Project.proxies.entries[].path; optional preview dependency"), ("deps.rs", "path", "OUTPUT: ExtRef.path / Resolved.path"), ("ext/auto_captions.rs", "path", "OUTPUT: Src.path, a clip's media path already resolved through deps, held for one call"), ("deps.rs", "rel_path", "OUTPUT: DepRecord.rel_path, informational"), ("text.rs", "font_file", "OUTPUT: TextMetrics.font_file, the font file a measurement resolved to, informational"), ("model.rs", "src", "NOT A FILE: OccSpec.src is a clip id"), ("codeclip.rs", "dir", "REF Source::Code dir (code clip project folder, a directory)"), ("planar.rs", "src", "NOT A FILE: Anchor.src is a clip id (runtime, not serialized in the project)"),
        ("color/bake.rs", "path", "NOT A PROJECT FIELD: bake step input, per call"), ("color/bake.rs", "config_path", "NOT A PROJECT FIELD: bake step input, per call"),
        ("color/mux.rs", "dir", "NOT A PROJECT FIELD: temp transaction dir"), ("audio.rs", "path", "NOT A PROJECT FIELD: temp wav"), ("commands.rs", "path", "OUTPUT: Media.path, an image a tool call produced (cleared every dispatch), not stored in the project"),
        ("auto_proxy.rs", "path", "OUTPUT: Job.path / Task.path, a source path already resolved through Project::resolve, held in the background proxy queue's memory and reported in events; never stored in the project"),
        ("analysis_proxy.rs", "path", "OUTPUT: AnalysisProxy.path, a cached short-GOP analysis proxy file path (keyed by source path+size+mtime+fps), not stored in the project; analysis decode only, never export"),
        ("ext/conform_source_media/returned/native_composite.rs", "file", "transient native shot plan.2 verified direct TIFF basename, bounded portable member SHA and no-follow staged copy; never persisted in Project"),
        ("ext/conform_source_media/returned/native_composite/holdout_plan.rs", "file", "transient plan.5 raw foreground-map direct ordinal member basename: exact reviewed bytes/SHA, no-follow staged copy and verification; never persisted in Project"),
        ("ext/conform_source_media/returned/native_composite/probe_plan.rs", "file", "transient plan.6 reviewed direct KIMOPX radiance probe member: exact byte/SHA and explicit linear color basis, no-follow staged copy and same-pass bounded snapshot; not persisted in Project"),
        ("ext/conform_source_media/returned.rs", "output_file", "not Project field: verified original plate manifest member, fixed plate.mov"),
        ("ext/conform_source_media/returned.rs", "working_file", "not Project field: generated relative working frame member in verified return provenance"),
        ("ext/export_edl.rs", "path", "NOT A PROJECT FIELD: ExEvent.path, a clip's media path already resolved through deps, held for one export call, never stored"),
    ];
    let reg_keys: &[(&str, &str)] = &[("aux_path", "REF pixel_expr/displace map resolved through deps"), ("path", "REF lut effect"), ("config_path", "REF OCIO config on any effect"), ("dir", "REF matte store on mask layers"), ("cube_text", "inline, not a file"), ("d", "SVG path data, not a file"), ("profile", "inline table"), ("mask_layer", "layer id")];
    let looks = |n: &str| { n == "path" || n == "file" || n == "src" || n == "lut" || n == "font" || n == "texture" || n == "occlusion" || n == "font_file" || n.ends_with("_path") || n.ends_with("_file") || n.ends_with("_dir") || n == "dir" };
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    fn files(d: &std::path::Path, out: &mut Vec<std::path::PathBuf>) { for e in std::fs::read_dir(d).unwrap().flatten() { let p = e.path(); if p.is_dir() { files(&p, out) } else if p.extension().map_or(false, |x| x == "rs") { out.push(p) } } }
    let mut fs = vec![]; files(&root, &mut fs); let mut bad = vec![];
    for f in fs {
        let rel = f.strip_prefix(&root).unwrap().to_str().unwrap().replace('\\', "/"); let txt = std::fs::read_to_string(&f).unwrap();
        // field declarations: `name: String` / `name: Option<String>` (struct fields and enum variant fields)
        let b = txt.as_bytes(); let mut i = 0;
        while i + 1 < b.len() {
            if b[i] == b':' && b[i + 1] != b':' && (i == 0 || b[i - 1] != b':') {
                let mut s = i; while s > 0 && (b[s - 1].is_ascii_alphanumeric() || b[s - 1] == b'_') { s -= 1; } let name = &txt[s..i];
                let rest = txt[i + 1..].trim_start(); let ty_ok = rest.starts_with("String") && !rest[6..].starts_with(|c: char| c.is_alphanumeric()) || rest.starts_with("Option<String>");
                let before_ok = s == 0 || !(b[s - 1] == b'.' || b[s - 1] == b'\"');
                if ty_ok && before_ok && !name.is_empty() && looks(name) && !registered.iter().any(|(rf, rn, _)| *rf == rel && *rn == name) {
                    let line = txt[..i].matches('\n').count() + 1; let ln = txt.lines().nth(line - 1).unwrap_or("");
                    if !ln.trim_start().starts_with("fn ") && !ln.contains("let ") && !ln.contains("fn ") && !ln.trim_start().starts_with("//") { bad.push(format!("{rel}:{line} field '{name}'")); }
                }
            }
            i += 1;
        }
        // effect/mask string keys: strings.get("key") / strings.contains_key("key") / strings.insert("key"
        for pat in ["strings.get(\"", "strings.contains_key(\"", "strings.insert(\"", "strings[\""] { for (pos, _) in txt.match_indices(pat) { let k: String = txt[pos + pat.len()..].chars().take_while(|c| *c != '"').collect(); if looks(&k) && !reg_keys.iter().any(|(rk, _)| *rk == k) { bad.push(format!("{rel} strings key '{k}'")); } } }
    }
    bad.sort(); bad.dedup();
    assert!(bad.is_empty(), "path-looking fields not registered in deps.rs / tests/external_refs.rs: {bad:#?}");
}

/// Open-site gate. Every file that opens a file (ffmpeg `-i`, File::open, fs::read, read_to_string, fs::metadata, image::open, Config::from_file) is listed with its
/// number of sites and whether those sites read PROJECT-DERIVED strings (then they must go through deps::resolve / resolve_str) or caller-supplied
/// paths. A new or removed site changes the count and fails this test until the new site is classified here: add the resolve call or a reason.
#[test]
fn open_sites_are_classified() {
    const SITES: &[(&str, usize, &str)] = &[
        ("ext/float_exr_sequence.rs", 0, "OpenOptions reopens engine-owned generated EXR output for writable fsync and creates the manifest inside isolated caller-destination stage; source reads only through original export renderer, existing pin verification and normal resolver"),
        ("threed/scene_texture.rs", 2, "explicit caller transient TIFF texture; checked regular/size before bounded native decoder, no persisted project paths"),
        ("ext/verified_exr_sequence/shot_probe.rs",3,"two test-only source/decoy reads and one fixture stat; original reads via shared bounded nofollow fingerprint, private EXR consumed by existing strict reader"),
        ("ext/verified_exr_sequence/shot_textures.rs", 7, "reviewed original uses shared bounded nofollow fingerprint; create_new writes only private fixed snapshot; seven test-only source/decoy fixture reads and stamps verify same-stat replacement including scalar displacement snapshot"),
        ("ext/verified_project_package.rs", 3, "PROJECT-DERIVED canonical verified original read during streaming copy; bounded caller package manifest/project read; sync of engine-owned staging and parent directories"),
        ("ext/verified_media.rs", 1, "PROJECT-DERIVED prior partial hash comparison uses media_pins::resolved_original native canonical original; full candidate hashes use explicit canonical caller paths and proxy::fingerprint"),
        ("ext/autosave.rs", 2, "engine-owned recovery directory sync and caller-selected or enumerated journal generation read; original media paths are stored as base-directory metadata, never opened at these sites"),
        ("hw.rs", 3, "two fixed synthetic lavfi capability probes and one decode of the temporary fixture its probe just encoded; no project paths"),
        ("vision/tests.rs", 3, "test-only generated cache payload read, annotated fixture PNG stat and installed pinned model stat"),
        ("vision/models.rs", 1, "hash verification of downloaded/cached pinned model filename under configured model directory; no project path"),
        ("render/alpha_audio.rs", 2, "encoder inputs: generated raw mixed-PCM spool and a fixed lavfi silent stereo source"),
        ("render/host_shutter/media.rs", 1, "engine-owned private raw ordinal spool; originals exclusively canonical verified pinned media through stage_pinned_original, exact native MOV adapter and per-sample SHA verification; no persisted path field"),
        ("render/temporal_media.rs", 1, "PROJECT-DERIVED Origin stamps the same resolved media/proxy path provided by renderer preparation"),
        ("render/certified_seek.rs", 1, "native FFmpeg reads only the engine-owned bounded hash-verified private original snapshot; original and audit reads use regular-file OpenOptions helper"),
        ("render/continuation.rs", 2, "exclusive canonical continuation and canonical delivery replay FFmpeg read only the W24 bounded private hash-verified original snapshots, never mutable project path"),
        ("render/original_vfr/tests.rs", 21, "test-only independent authored native VFR source, including explicit 10-bit planar input via test FFmpeg stdin pipe, source-native YUV/raw decode, generated project/aperture/timewarp schema tampering, staged float still/sequence and same-stat mutation/transactional preservation fixtures"),
        ("render/original_vfr.rs", 1, "PROJECT-DERIVED original path resolved through project media locator and inspected via shared bounded immutable snapshot, strict native decode reads only that reviewed private regular member; current source identity reverified before publication"),
        ("render/certified_copy.rs", 2, "certified original and candidate full-framehash verification and actual lossless stream-copy read only bounded private immutable snapshots"),
        ("render/verified_job/tests.rs", 11, "test-only authored valid native AVC source/decoy and actual immutable snapshot byte/hash checks; both fixtures match original size/mtime"),
        ("render/certified_copy/tests.rs", 8, "test-only native tagged AVC originals, actual decoded raw comparison, same-stat legal padding mutation and midstream SPS fixtures"),
        ("render/continuation/tests.rs", 11, "test-only authored AVC CFR/VFR originals, exact fixture copies, same-stat padding replacements and parent-path retarget probes"),
        ("render/certified_seek/tests.rs", 7, "test-only authored lavfi H.264/FFV1 originals, fixture-owned same-stat mutations and immutable snapshot verification"),
        ("render/sealed_shot.rs", 9, "native FFmpeg reads one private reviewed FFV1 shot snapshot; eight test-only codec/CRC damage and actual source substitution verification sites"),
        ("av_link/revision_merge/sealed_sources.rs", 3, "test-only actual source stamp and private immutable proof-member byte checks; reviewed originals use bounded regular nofollow handles"),
        ("render/particle_history.rs", 1, "one test-only metadata read of the generated local cache-budget and missing-history sentinel; production donor origin uses existing resolved media stamp and verified canonical decode"),
        ("audio/wave_window.rs", 7, "PROJECT-DERIVED one bounded regular-file stat/open after audio_crossfade resolves the registered source via Project::resolve; six test-only WaveFile::open calls on generated WAVE/RF64 fixtures"),
        ("audio/crossfade.rs", 3, "three test-only WaveFile::open calls on generated coherent/inverted native PCM fixtures"),
        ("ext/audio_crossfade.rs", 1, "PROJECT-DERIVED WaveFile::open receives asset path from Project::resolve before bounded native sample-window analysis"),
        ("audio/nested.rs", 1, "PROJECT-DERIVED decode_child receives path from Project::resolve before nested PCM preflight and decode"),
        ("ext/flat_exr_aux.rs", 0, "PROJECT-DERIVED beauty/aux originals resolved with Project::resolve; shared bounded exact SHA, nofollow regular handles and sealed pair checkout replace prior canonical stat site"),
        ("ext/st_map.rs", 1, "PROJECT-DERIVED raw map stamp receives Project::resolve in actual host and authoring, or deps::resolve_str for direct effect API"),
        ("color/exr_channels/crypto.rs", 2, "PROJECT-DERIVED Cryptomatte companion path canonicalized via Project::resolve and verified by pinned original pair; metadata inspection checks regular file and uses 1MiB header cap, rank blocks use shared bounded EXR reader"),
        ("color/deep/io/raw/manifest.rs", 1, "explicit caller-selected regular deep EXR, bounded header-only manifest resolver without sample reads or persisted project path"),
        ("color/deep/io/raw/chromatic_contribution_sequence.rs", 1, "reopens only the engine-authored named FLOAT AOV in its private shot stage after sync and digest, checking exact header and native words before rehash and publication; no Project path"),
        ("color/deep/io/raw/chromatic_finish.rs", 1, "header inspection reads engine-owned bounded SHA-verified private backdrop snapshot; not a mutable original or Project path"),
        ("color/deep/io/raw/chromatic_object_grade.rs", 1, "header inspection reads the engine-owned exact reviewed private opaque backdrop snapshot, not a mutable original or Project path"),
        ("color/deep/io/raw/deep_delivery.rs", 1, "reopens engine-authored bounded JSON in its private delivery staging directory after exact digest/byte-length verification, no persisted project path"),
        ("color/exr_channels.rs", 4, "caller extraction or header-probe path, or PROJECT-DERIVED native EXR media path supplied by project resolver and original media pin preflight (registered AOV/STMap through exact host resolver); bounded regular-file header and block reads; extraction destination is staged caller output"),
        ("color/deep/io.rs", 1, "deep EXR reader receives explicit caller source, other or holdout path; checked regular and parsed with bounded row/offset tables (multipart selects a part, not another path); no persisted project path"),
        ("ext/roto_subject.rs", 1, "PROJECT-DERIVED scene-cut detector resolves selected clip asset via Project::resolve before FFmpeg"),
        ("ext/look_tools.rs", 2, "font helper reads resolve_font families or fixed system font fallback paths; file_frame reads explicit ref_path argument rather than persistent project media"),
        ("ext/sfx.rs", 1, "synthesis uses a built-in lavfi recipe selected from known kinds, not a file input; generated WAV becomes a normal registered Asset.path when imported"),
        ("ext/surround_master/mod.rs", 2, "PROJECT-DERIVED multichannel source resolved via Project::resolve, then a read of its own private decoded native-surround PCM"),
        ("ext/production_bwf/wire.rs", 1, "explicit caller-selected recorder BWF input native path resolved in inspect/trim; exact full hash and selected-sample verification; engine-owned staged output reopened for check, no persisted path"),
        ("ext/production_bwf/matchback.rs", 0, "explicit reviewed recorder and pinned guide paths resolved through Project::resolve; shared guarded bounded regular source snapshot and verify helpers; private stage generated relative pinned audio assets only"),
        ("ext/production_bwf/expand.rs", 0, "explicit caller-reviewed recorder path resolved through Project::resolve, bounded regular OpenOptions nofollow/nonblocking/reparse-point handle and exact complete SHA snapshot/recheck; guarded private stage reads only, new mono WAV assets persist solely as relative full-pinned Asset.path"),
        ("ext/surround_master/master_qc.rs", 1, "explicit caller-selected finished WAVE source resolved through Project::resolve; same bounded regular-file read helper used again to verify full current file identity, no project reference persisted"),
        ("ext/interchange_tools.rs", 1, "explicit caller interchange XML/OTIO import file; any imported media becomes normal registered Asset.path"),
        ("ext/captions_io.rs", 1, "explicit caller captions SRT/ASS/etc import file; cue data is copied, not a project input path"),
        ("ext/caption_engine.rs", 2, "both detector-frame and voice prescan FFmpeg reads use VisibleMedia whose path is resolved via Project::resolve"),
        ("ext/lottie.rs", 3, "PROJECT-DERIVED ordinary still embed resolves asset.path; pinned embedded still reads fully verified native canonical file with a bounded read and checks actual bytes; imported Lottie JSON is explicit caller input"),
        ("ext/verified_exr_sequence.rs", 1, "explicit manifest.json within caller-admitted sequence directory; regular open with exact reviewed SHA, each numbered original is registered as normal pinned Asset.path"),
        ("ext/conform_source_media/returned.rs", 3, "explicit reviewed caller input directories; single regular input opener (Unix nofollow/nonblocking), fixed member names, full SHA verification before private staging; two forced MOV file-only probe/decode inputs use only the privately verified plate, external data references disabled"),
        ("ext/conform_source_media/returned/native_composite.rs", 1, "one test-only metadata read of an owned reviewed texture mutation fixture; production native texture asset reads reuse verified regular-file copy and bounded no-follow recheck, decoded only from private staging"),
        ("ext/conform_source_media.rs", 1, "PROJECT-DERIVED original asset resolved through Project::resolve; decoder/hash/encode all share that input helper, verification uses its own private staged MOV"),
        ("ext/reel_edl.rs", 1, "explicit caller CMX EDL document checked regular and bounded; reel video evidence resolves Project::resolve or an explicit document-relative original before probing/import"),
        ("ext/detect_source_scenes.rs", 1, "PROJECT-DERIVED original asset resolved via Project::resolve; native source timestamp probe and ordinal decoder share that original path, no persistent analysis path"),
        ("ext/trim_monitor.rs", 1, "PROJECT-DERIVED raw source monitor gets original asset path from Project::resolve and verifies stamps before and after decode"),
        ("ext/separate_stems.rs", 1, "PROJECT-DERIVED selected clip/asset path resolved via Project::resolve, or explicit caller path used unchanged"),
        ("ext/aaf_tools.rs", 1, "explicit caller AAF import document; imported source media becomes a normal registered Asset.path"),
        ("ext/aaf_tools/audio_post.rs", 2, "explicit caller AAF document and original WAV metadata: project sources resolved via Project::resolve on export, linked locators resolved against caller AAF parent on import and registered as assets"),
        ("ext/aaf_tools/audio_embedded.rs", 1, "PROJECT-DERIVED pinned original WAV via Project::resolve; checked regular entered pathname and canonical path plus shared bounded OpenOptions nofollow/nonblocking/reparse-point handle and full SHA256 on exact PCM capture/reverification. The remaining File::open is its own private staged AAF verification, not an external path reference"),
        ("ext/aaf_tools/audio_ingest.rs", 0, "explicit caller-reviewed AAF path with bounded OpenOptions nofollow/nonblocking/reparse-point regular-handle check and full SHA; private staged outputs reopened by same helper, only exact package-relative generated WAV assets persist"),
        ("ext/export_fast.rs", 2, "resolved Pic/Aud paths in temporary plan assembled through Project::resolve (or generated concat list); second site is test-only argv inspection literal"),
        ("ext/chart_tools.rs", 1, "explicit caller CSV input path; chart data and generated text/shape clips are copied into project"),
        ("ext/export_formats.rs", 3, "raw frame stdin input, then completed private-stage picture and bounded generated raw PCM of the timeline mix for mux; no unresolved project path"),
        ("ext/music_structure.rs", 1, "PROJECT-DERIVED asset resolved through Project::resolve, or explicit caller input path stays caller-relative"),
        ("ext/camera_tracker/verified_lens.rs", 2, "bounded verified raw map header and caller-reviewed exact manifest bytes; members validated within pair directory and full hashes rechecked"),
        ("ext/camera_tracker.rs", 5, "five fixture-only reads/stats for same-mtime source mutation, saved JSON and map preservation during camera tracker tests"),
        ("ext/camera_solve/scene_packet.rs", 2, "two test-only fs::metadata checks on generated camera-packet source fixture for same-size/same-mtime byte-drift refusal; production source identity uses existing verified SourceBinding"),
        ("ext/audio_pro.rs", 1, "generated temporary audio intermediate encoded to requested output; not raw persisted media"),
        ("ext/svg_tools.rs", 2, "metadata size check and read of explicit caller SVG file; stored vector geometry is inline, not a file path"),
        ("ext/export_hybrid.rs", 1, "PROJECT-DERIVED original paths resolved with Project::resolve when building the temporary PicMap"),
        ("proxy/verified.rs", 3, "PROJECT-DERIVED verified original resolved through Project::resolve and canonical regular path; native encoding and framehash decoder and explicit ordinal viewer read only engine-owned staged or explicitly re-bound hashed media"),
        ("proxy/verified/track_draft.rs", 2, "PROJECT-DERIVED one selected ordinal decode from canonical explicitly content-verified proxy through shared resolver; one raw native stdin pipe fed by only rehashed selected pictures for isolated staged draft encoding"),
        ("proxy.rs", 4, "PROJECT-DERIVED: stamp metadata and fingerprint open receive resolved original/proxy paths from Project::resolve; hardware and software FFmpeg attempts both receive the resolved source"),
        ("auto_proxy.rs", 3, "PROJECT-DERIVED: the source asset path resolved by Project::resolve at enqueue time, then ffmpeg -i for the edit proxy encode; 2 read_to_string: the cache-local edit proxy sidecar (never stored in the project) and the encoder's own stderr pipe (not a file)"),
        ("analysis_proxy.rs", 3, "PROJECT-DERIVED: the source asset path resolved by Project::resolve before ffprobe keyframe-gap check / ffmpeg transcode / cache-sidecar read; output proxy path is cache-local, never stored in the project"),
        ("audio.rs", 10, "7 PROJECT-DERIVED, resolved through deps (resolve / resolve_str) at the call site; 2 temp: level_master's mixed PCM round-trip; 1 spectral repair only, exact integer sample trim reads a private immutable pinned WAVE original snapshot"),
        ("codeclip.rs", 7, "3 PROJECT-DERIVED, under resolve_dir (Source::Code.dir resolved through deps): kimo.json, the folder walk and hash; 4 temp: the frame cache, the renderer's output frames and logs"),
        ("color/adjust_v2_proof.rs", 2, "caller path (tool argument / output / temp file / test), not stored in the project"),
        ("color/bake.rs", 2, "caller path (tool argument / output / temp file / test), not stored in the project"),
        ("color/cct_grade.rs", 1, "PROJECT-DERIVED, resolved through deps (resolve / resolve_str) at the call site"),
        ("color/cdl_file.rs", 1, "caller path (tool argument / output / temp file / test), not stored in the project"),
        ("color/cdl_xml.rs", 2, "caller path (tool argument / output / temp file / test), not stored in the project"),
        ("color/delivery.rs", 1, "caller path (tool argument / output / temp file / test), not stored in the project"),
        ("color/metadata.rs", 1, "test-only private staged HDR10 destination: verifies prior bytes when actual SEI comparison refuses"),
        ("color/effect_domain.rs", 1, "caller path (tool argument / output / temp file / test), not stored in the project"),
        ("color/film_fast_proof.rs", 1, "caller path (tool argument / output / temp file / test), not stored in the project"),
        ("color/interchange.rs", 4, "caller path (tool argument / output / temp file / test), not stored in the project"),
        ("color/lut.rs", 3, "PROJECT-DERIVED: the bounded reader handles both effect LUTs resolved with deps::resolve_str and pinned delivery LUTs resolved against the project base by display_finish::lut_path"),
        ("color/display_finish.rs", 1, "test-only read of its own temporary LUT to verify a same-size replacement invalidates the content pin"),
        ("audio/range_mix.rs", 5, "one project-derived FFmpeg input resolved with Project::resolve before decoding; three lavfi inputs create synthetic unit-test fixtures; one test-only original KIMOPX read for a pinned content-mutation witness"),
        ("audio/conform.rs", 1, "project-derived audio source path already resolved by the caller before the bounded reverse PCM decoder"),
        ("audio/tempo.rs", 8, "PROJECT-DERIVED forced WAV decoder reads the canonical original verified by project media pin before/after; second decode reads engine-owned bounded raw PCM temp; six test-only generated raw PCM, WAVE and saved local fixture reads"),
        ("ext/track_diag/apply_fit.rs", 2, "source binding hashes a project media path already resolved via Project::resolve; test-only fixture metadata read"),
        ("render/staged_output.rs", 8, "eight test-only reads/metadata of the temporary draft, original master and recovery file; cancellation, mode and no-clobber tests"),
        ("color/mux.rs", 9, "caller path (tool argument / output / temp file / test), not stored in the project"),
        ("color/ocio.rs", 1, "caller path (tool argument / output / temp file / test), not stored in the project"),
        ("color/ocio_config.rs", 3, "caller path (tool argument / output / temp file / test), not stored in the project"),
        ("color/pipeline.rs", 1, "caller path (tool argument / output / temp file / test), not stored in the project"),
        ("color/process.rs", 6, "test-only generated FFmpeg inputs and reads of owned fixture outputs"),
        ("color/process/test_child.rs", 3, "test-only PID marker files created by the owned fixture processes"),
        ("color/process/fixture_child.rs", 1, "test-only owned child PID marker"),
        ("color/process/owned_child.rs", 1, "test-only Linux /proc PID state check for owned children"),
        ("color/view_video.rs", 3, "PROJECT-DERIVED: legacy config resolved with resolve_str; pinned regular config stat/open through Project::resolve, hashed before parsing"),
        ("colortools.rs", 4, "caller path (tool argument / output / temp file / test), not stored in the project"),
        ("commands/tools_0.rs", 1, "caller path (tool argument / output / temp file / test), not stored in the project"),
        ("commands/tools_1.rs", 1, "caller path (tool argument / output / temp file / test), not stored in the project"),
        ("commands/tools_4.rs", 4, "3 PROJECT-DERIVED, resolved through deps (resolve / resolve_str) at the call site; 1 caller path: export reads the size of the output file it just wrote"),
        ("deps.rs", 3, "PROJECT-DERIVED, resolved through deps (resolve / resolve_str) at the call site"),
        ("editorial/ltc.rs", 1, "pinned registered original resolved and full SHA checked before exact native PCM channel read; no proxy or resampling"),
        ("editorial/dailies.rs", 1, "project-derived original media input already resolved by editorial_tools::source_path / Project::resolve"),
        ("ext/surround_master/fold_down.rs", 1, "exact header/PCM read of only the engine-created private native and folded WAVs; no additional original source or project path"),
        ("ext/surround_master/movie.rs", 5, "one private native WAVE PCM header/hash read, three FFmpeg input sites reading only engine-generated staged picture/master/movie, one final staged movie size"),
        ("ext/surround_master/bus.rs", 7, "two private engine-generated PCM spool reads and a staged peak-safe PCM24 master verification reopen plus four test-only emitted WAVE inspections"),
        ("ext/surround_master/stems.rs", 4, "private staged PCM24 master read before packaging; three test-only reads/stats of generated TAR/WAV fixtures"),
        ("ext/surround_master/convolution.rs", 1, "PROJECT-DERIVED registered impulse-response asset resolved through Project::resolve before bounded regular WAVE stat/open and exact content pin"),
        ("ext/surround_master/native_pitch/source.rs", 4, "PROJECT-DERIVED pinned original via resolver, private immutable native float spool, FFmpeg reads only that verified spool for explicit SRC, reopened converted spool"),
        ("ext/track_diag/donor_plate.rs", 2, "two test-only generated mask file reads/stats; caller-selected exact SHA KIMOPX actual read uses bounded regular nofollow OpenOptions, no persisted path"),
        ("ext/surround_master/float_master.rs", 1, "reopens only the privately staged engine-authored FLOAT32 master to validate header, digest and actual delivered samples"),
        ("ext/surround_master/split_mono.rs", 2, "explicit caller-selected regular mono BWF original opened with exact content pin; verification reopens only the engine-owned staged BWF output"),
        ("ext/surround_master/stem_import.rs", 2, "explicit caller Kimo stem TAR regular-file stat before bounded open; one test-only inspection of the private extracted WAV fixture"),
        ("editorial.rs", 1, "caller path (tool argument / output / temp file / test), not stored in the project"),
        ("ext/auto_captions.rs", 3, "2 PROJECT-DERIVED: a clip's media for its audio and sample frames, resolved through deps (Project::resolve); 1 temp: the recognizer's JSON output"),
        ("ext/add_keyword_pops.rs", 1, "no project path: synth_pop_sfx's own fixed temp WAV path for the synthesized pop sound (same bytes every call, reused, never stored in the project -- media is never committed, and this is not read from a file that was)"),
        ("ext/cdl_files.rs", 1, "caller path (tool argument / output / temp file / test), not stored in the project"),
        ("ext/data_driven_v7.rs", 2, "caller path (csv_path / json_path arguments of animate_from_data), not stored in the project"),
        ("ext/delivery.rs", 5, "PROJECT-DERIVED, resolved through deps (resolve / resolve_str) at the call site"),
        ("ext/delivery_extras.rs", 2, "caller path (an already-exported file argument of mux_chapters, plus its own temp ffmetadata file), not stored in the project"),
        ("ext/check_environment.rs", 1, "no project path: the size of the whisper binary / model files check_environment reports (KIMO_WHISPER_BIN, KIMO_WHISPER_MODEL or the models dir); nothing is stored in the project"),
        ("ext/director_tools.rs", 5, "2 PROJECT-DERIVED (asset paths: the shot look of auto_rough_cut, the frame auto_grade measures), resolved through deps::resolve_str at the call site; 2 caller path (review_export's path argument: frame sheet and loudness), not stored in the project; 1 no project path (V7.9Q): synth_whoosh_sfx's own fixed temp WAV path for the synthesized whoosh (same bytes every call, reused, never stored in the project -- media is never committed, same pattern as add_keyword_pops.rs's synth_pop_sfx)"),
        ("ext/editorial_tools.rs", 3, "PROJECT-DERIVED, resolved through deps (resolve / resolve_str) at the call site"),
        ("ext/export_job.rs", 10, "one sync_dir open of the generated job directory; two fixed /proc lock-owner probes; one job JSON read; one generated chunk size check (completed legacy chunks use proxy::fingerprint); two FFmpeg inputs are its private chunk concat list and rendered WAV; two test lavfi literals and one read of prior test master. Certified canonical receipts use bounded original and chunk snapshots in render/verified_job.rs."),
        ("ext/export_presets.rs", 11, "caller path (tool argument / output / temp file / test), not stored in the project: each preset's own rawvideo stdin pipe (-i -), plus remux_faststart's stream-copy remux (-i <output path>)"),
        ("ext/ocio_tools.rs", 2, "caller path (tool argument / output / temp file / test), not stored in the project"),
        ("ext/ocio_view.rs", 2, "caller path (tool argument / output / temp file / test), not stored in the project"),
        ("ext/refine_matte.rs", 1, "caller path (tool argument / output / temp file / test), not stored in the project"),
        ("ext/subtitle_export.rs", 5, "caller path (tool argument / output / temp file / test), not stored in the project"),
        ("ext/templates.rs", 2, "caller path, not stored in the project: library_path argument of template_define (the library is copied into the project); v7 import_template_package reads its own package path the same way"),
        ("ext/transcript_tools.rs", 1, "caller path (tool argument / output / temp file / test), not stored in the project"),
        ("ext/undistort.rs", 1, "caller path (tool argument / output / temp file / test), not stored in the project"),
        ("pixels.rs", 2, "PROJECT-DERIVED, resolved by pixel media/decode callers; caller file reads by tools"),
        ("resource_limits.rs", 1, "fixed /proc/meminfo physical RAM source"),
        ("ext/preview_range.rs", 2, "no project path: an ffmpeg stdin pipe (-i -) fed with rendered frames, and a size read of the output file this tool just wrote (caller output path)"),
        ("sequence/pins.rs", 2, "absolute content-pinned sequence font/LUT originals; bounded immutable byte read with exact SHA validation; one cfg(test) read of bundled OFL fixture"),
        ("ext/sequence_transfer.rs", 2, "explicit caller source project path; transferred original media is resolved against the source project, verified and stored as an absolute original path"),
        ("ext/project_diff.rs", 1, "caller path (file:<path.kimo> revision argument), not stored in the project"),
        ("ext/export_manifest.rs", 1, "caller path (previous manifest .json), resolved through deps::resolve_str; asset hashing goes through deps::hash_file"),
        ("ext/export_variants.rs", 1, "caller path: a size read of each variant's output file it just wrote (bytes in the per-variant result), same shape as commands/tools_4.rs's export; not stored in the project"),
        ("ext/audio_samples.rs", 3, "caller raw path resolved with project.resolve; engine-owned hash asset verification and output"),
        ("ext/pixel_tools.rs", 3, "caller input path or private hash-addressed asset verification"),
        ("framecache.rs", 1, "PROJECT-DERIVED, resolved through deps (resolve / resolve_str) at the call site"),
        ("guard.rs", 5, "fixed /proc and cgroup memory sources; no project path"),
        ("matte.rs", 1, "PROJECT-DERIVED, resolved through deps (resolve / resolve_str) at the call site"),
        ("motion.rs", 1, "caller path (tool argument / output / temp file / test), not stored in the project"),
        ("planar.rs", 2, "PROJECT-DERIVED, resolved through deps (resolve / resolve_str) at the call site"),
        ("reframe.rs", 1, "PROJECT-DERIVED, resolved through deps (Project::resolve -> deps::resolve_path) at the call site: the clip's media decoded by auto_reframe's subject analysis"),
        ("render.rs", 22, "four PROJECT-DERIVED sites (poster decode, canonical FFmpeg decode, two media stamps) receive resolved original/proxy paths; two generated decode-temp reads; one caller output header check; three raw-frame stdin pipes; one generated concat list input; one argv inspection literal, five test expected-argv literals and five test-only reads/decodes of files those tests create"),
        ("shards.rs", 3, "PROJECT-DERIVED, resolved through deps (resolve / resolve_str) at the call site"),
        ("text.rs", 1, "font_ax reads the resolved project/checked font file; glyph_paths and contours consume the exact cached face bytes"),
        ("threed/csm.rs", 1, "no project path: an ffmpeg stdin pipe (-i -) fed with raw RGBA frames inside a #[cfg(test)] #[ignore] frame-dump harness; output goes to a test-supplied directory (KIMO_*_FRAMES env), nothing is read from or stored in the project (here: KIMO_CSM_FRAMES)"),
        ("threed/ingest.rs", 1, "no project path: an ffmpeg stdin pipe (-i -) fed with raw RGBA frames inside a #[cfg(test)] #[ignore] frame-dump harness; output goes to a test-supplied directory (KIMO_*_FRAMES env), nothing is read from or stored in the project (here: KIMO_PBR_FRAMES)"),
        ("threed/lit_raster.rs", 6, "no project path: an ffmpeg stdin pipe (-i -) fed with raw RGBA frames inside a #[cfg(test)] #[ignore] frame-dump harness; output goes to a test-supplied directory (KIMO_*_FRAMES env), nothing is read from or stored in the project (here: KIMO_PBR_FRAMES)"),
        ("threed/perspective.rs", 1, "no project path: an ffmpeg stdin pipe (-i -) fed with raw RGBA frames inside a #[cfg(test)] #[ignore] frame-dump harness; output goes to a test-supplied directory (KIMO_*_FRAMES env), nothing is read from or stored in the project (here: KIMO_PRIMITIVE_FRAMES)"),
        ("threed/textured_fixture.rs", 1, "no project path: an ffmpeg stdin pipe (-i -) fed with raw RGBA frames inside a #[cfg(test)] #[ignore] frame-dump harness; output goes to a test-supplied directory (KIMO_*_FRAMES env), nothing is read from or stored in the project (here: KIMO_TEXTURE_FRAMES)"),
        ("preview_stream.rs", 1, "no project path: the lavfi test tone (-i sine=...) its windowed-mix unit test generates; the stream itself decodes through audio::decode_clip and writes only into the caller's dir"),
        ("ext/ltc_recorder_conform.rs", 1, "PROJECT-DERIVED original BWF path only through media_pins::resolved_original; consumed byte snapshot fully checked against the original pin"),
        ("ext/import_edl.rs", 1, "caller path (the EDL/OTIO file named by import_edl's own `path` argument), not resolved through Project::resolve and not stored in the project"),
        ("ext/cinema_picture_track.rs", 2, "trusted FFmpeg encode inputs are private engine-authored XYZ12 intermediates; decode inputs are private staged or exact checked reviewed codestreams"),
        ("color/deep/io/raw/chromatic_spatial.rs", 1, "reviewed high-resolution spatial backing opened only as fully pinned private original snapshot"),
        ("ext/verified_exr_sequence/stereo_depth/physical.rs", 2, "test-only actual physical handle identity checks on two separately generated same-byte local fixtures"),
        ("ext/verified_exr_sequence/stereo_view/raw_package.rs", 2, "generated exact private stereo-view native raw/header reopen and associated verified output, never mutable project input"),
        ("ext/op1a_master/avid_atom.rs", 3, "trusted BBC extraction and native FFmpeg frame decodes only actual pinned private OP1a/Atom snapshots and verified elementary VC-3 words"),
        ("ext/op1a_master/avid_atom_publish.rs", 1, "test-only competing stage owner sentinel read; no project input"),
        ("ext/verified_exr_sequence/stereo_depth/raw_package.rs", 2, "native generated raw utility reopens exact privately staged header and pixel payload for verification, not mutable project inputs"),
        ("color/deep/io/raw/diffuse_texture.rs", 1, "reviewed static FLOAT material reflectance texture opened only from exact SHA-bound private snapshot"),
        ("color/deep/io/raw/chromatic_affine.rs", 1, "native affine utility read opens only privately copied exact SHA-bound reviewed EXR snapshot"),
        ("ext/verified_op1a_source.rs", 3, "trusted BBC read and FFmpeg MXF decode use private guarded full-SHA original snapshot; FFmpeg elementary decode uses exact physically checked private VC-3 unit; project replay consumes native pin-resolved reviewed rows, not external input"),
        ("ext/op1a_master.rs", 6, "four trusted FFmpeg operations encode/decode private staged VC-3/YUV10 and reviewed PCM24/MXF snapshots; two test-only competing-stage sentinel reads"),
    ];
    let pat = ["\"-i\"", "File::open", "fs::read(", "read_to_string", "fs::metadata", "image::open", "from_file("];
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    fn files(d: &std::path::Path, out: &mut Vec<std::path::PathBuf>) { for e in std::fs::read_dir(d).unwrap().flatten() { let p = e.path(); if p.is_dir() { files(&p, out) } else if p.extension().map_or(false, |x| x == "rs") { out.push(p) } } }
    let mut fs = vec![]; files(&root, &mut fs); let mut bad = vec![];
    for f in fs { let rel = f.strip_prefix(&root).unwrap().to_str().unwrap().replace('\\', "/"); let txt = std::fs::read_to_string(&f).unwrap(); let n: usize = pat.iter().map(|p| txt.matches(p).count()).sum();
        let want = SITES.iter().find(|s| s.0 == rel).map(|s| s.1).unwrap_or(0); if n != want { bad.push(format!("{rel}: {n} sites, classified {want}")); } }
    assert!(bad.is_empty(), "file-open sites changed; classify them in tests/external_refs.rs (resolve project-derived paths):\n{}", bad.join("\n"));
}
