//! Actual delivery metadata. The native surround graph is a distinct print
//! contract from Kimo's ordinary stereo mix / legacy source-copy workflow.
//! Do not change either signal or the old responses for graph-free projects;
//! make intentional graph omission visible at the user-facing delivery.
use serde_json::{json, Value};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum LegacyPath {
    Stereo,
    SourceCopy,
    DirectMix,
    NoAudio,
}
impl LegacyPath {
    fn name(self) -> &'static str {
        match self {
            Self::Stereo => "legacy_stereo",
            Self::SourceCopy => "source_audio_copy",
            Self::DirectMix => "legacy_direct_mix",
            Self::NoAudio => "legacy_no_audio",
        }
    }
}
pub(crate) fn annotate(path: LegacyPath, result: &mut Value) {
    let Some(o) = result.as_object_mut() else {
        return;
    };
    let reason=match path {
        LegacyPath::Stereo=>"This delivery selects the independent legacy stereo audio path, not the authored discrete surround routing or processing. Export the native surround master or stems separately.",
        LegacyPath::SourceCopy=>"This delivery stream-copies original source audio instead of evaluating the authored discrete surround graph. Export the native surround master or stems separately.",
        LegacyPath::DirectMix=>"This delivery uses the direct FFmpeg clip-audio mix rather than the authored discrete surround graph. Export the native surround master or stems separately.",
        LegacyPath::NoAudio=>"This legacy delivery path carries no source audio and does not evaluate the authored discrete surround graph. Export the native surround master or stems separately.",
    };
    o.insert("audio_mix".into(), json!(path.name()));
    let losses = o.entry("audio_losses").or_insert_with(|| json!([]));
    if let Some(a) = losses.as_array_mut() {
        if !a.iter().any(|v| v["kind"] == "authored_surround_mix") {
            a.push(json!({"kind":"authored_surround_mix","omitted":true,"reason":reason}));
        }
    }
}
fn stereo_delivery(name: &str, args: &Value) -> bool {
    let audio = |default| {
        args.get("audio")
            .and_then(Value::as_bool)
            .unwrap_or(default)
    };
    match name {
        "export" | "export_variants" => audio(true),
        "join_export" | "export_audio" | "export_high_bit" | "export_with_subtitles" => true,
        "export_audio_as" => args.get("channels").and_then(Value::as_u64).unwrap_or(2) == 2,
        "export_alpha" => audio(false),
        "export_format" => args
            .get("format")
            .and_then(Value::as_str)
            .is_some_and(|f| !f.ends_with("_sequence")),
        // These two delivery presets explicitly never mux audio.
        "export_preset" => args
            .get("preset")
            .and_then(Value::as_str)
            .is_some_and(|p| !matches!(p, "alpha-prores" | "webm-vp9")),
        _ => false, // no preview, picture-only, native master/stems or interchange
    }
}
/// A spectral repair is an authored, verified graph operation. Do not
/// silently use a legacy stereo or unverified graph delivery instead.
/// Picture-only exports and nominal source inspection remain independent.
pub(crate) fn guard_spectral_delivery(
    p: &crate::model::Project, name: &str, args: &Value,
) -> Result<(), String> {
    if !p.surround_mix.as_ref().is_some_and(|g| g.uses_spectral_repair()) {
        return Ok(());
    }
    if stereo_delivery(name, args)
        || matches!(name,
            "export_audio_as" | "export_job_start" |
            "export_surround_movie" | "export_surround_fold_down" |
            "export_native_sound_bed_package" |
            "export_aaf" | "export_timeline" | "export_verified_linked_otio"
        )
    {
        return Err("authored spectral repair requires a verified native surround master or stems; this delivery cannot preserve the reviewed repair".into());
    }
    Ok(())
}

pub(crate) fn synchronous(authored: bool, name: &str, args: &Value, result: &mut Value) {
    if !authored || !stereo_delivery(name, args) {
        return;
    }
    if name == "export_variants" {
        let Some(v) = result.get_mut("variants").and_then(Value::as_array_mut) else {
            return;
        };
        let mut any = false;
        for item in v {
            if item["ok"] == true {
                annotate(LegacyPath::Stereo, item);
                any = true;
            }
        }
        if !any {
            return;
        }
    }
    annotate(LegacyPath::Stereo, result);
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn spectral_graph_metadata_and_delivery_do_not_silently_drop_repair() {
        use crate::commands::{dispatch, Session};
        use crate::model::Project;
        let graph = serde_json::from_value(json!({
            "routes": [],
            "master": {"inserts":[{"kind":"spectral_repair","fft_size":1024,
                "linked_speakers":["FL","FR"],"strokes":[{
                    "keys":[{"sample":1024,"low_hz":1000,"high_hz":1200},
                            {"sample":2048,"low_hz":1100,"high_hz":1300}],
                    "time_feather_samples":128,"frequency_feather_hz":60,"attenuation_db":18
                }]}]}
        })).unwrap();
        // Structural metadata-only fixture, not a claim it is an admitted render;
        // actual routed source and PCM validation have their own native proof.
        let old = Project::fresh();
        let mut p = old.clone();
        p.surround_mix = Some(graph);
        assert_eq!(crate::buildinfo::project_schema_version(&p),35);
        for (name,args) in [
            ("export",json!({})), ("export_audio",json!({})),
            ("export_audio_as",json!({"channels":6})),
            ("export_surround_movie",json!({})),
            ("export_surround_fold_down",json!({})),
            ("export_job_start",json!({})),
            ("export_native_sound_bed_package",json!({})),
        ] {
            assert!(guard_spectral_delivery(&p,name,&args).unwrap_err().contains("authored spectral repair"),"{name}");
            assert!(guard_spectral_delivery(&old,name,&args).is_ok());
        }
        for (name,args) in [
            ("export",json!({"audio":false})), ("render_frame",json!({})),
            ("export_surround_master",json!({})), ("export_surround_float_master",json!({})),
            ("export_surround_stems",json!({})), ("read_samples",json!({"target":"clip:x","stage":"raw"})),
        ] {
            assert!(guard_spectral_delivery(&p,name,&args).is_ok(),"{name}");
        }
        let mut s=Session::new();s.project=p.clone();
        s.checkpoints.push(("no-repair".into(),old.clone(),0));
        s.checkpoints.push(("repair".into(),p,0));
        let d=dispatch(&mut s,"project_diff",&json!({"a":"checkpoint:no-repair","b":"checkpoint:repair"})).unwrap();
        assert_eq!(d["counts"]["changed"],0);
        assert_eq!(d["audio_graph_changes"]["spectral_repair"],true);
        assert_eq!(d["identical"],false);
        let saved=serde_json::to_value(&s.project).unwrap();
        let e=dispatch(&mut s,"project_merge",&json!({"base":"checkpoint:no-repair","theirs":"checkpoint:repair","dry_run":true})).unwrap_err();
        assert!(e.contains("differing spectral repair graph"),"{e}");
        assert_eq!(serde_json::to_value(&s.project).unwrap(),saved);
    }

    #[test]
    fn explicit_delivery_selection_and_picture_only_native_or_graph_free_responses() {
        let cases = [
            ("export", json!({}), true),
            ("export", json!({"audio":false}), false),
            ("join_export", json!({}), true),
            ("export_audio", json!({}), true),
            ("export_audio_as", json!({}), true),
            ("export_audio_as", json!({"channels":6}), false),
            ("export_alpha", json!({}), false),
            ("export_alpha", json!({"audio":true}), true),
            ("export_format", json!({"format":"prores_hq"}), true),
            ("export_format", json!({"format":"png16_sequence"}), false),
            ("export_preset", json!({"preset":"master"}), true),
            ("export_preset", json!({"preset":"alpha-prores"}), false),
            ("export_preset", json!({"preset":"webm-vp9"}), false),
            ("export_high_bit", json!({}), true),
            ("export_with_subtitles", json!({}), true),
            ("export_aces2_reference_video", json!({}), false),
            ("export_surround_master", json!({}), false),
            ("export_surround_stems", json!({}), false),
        ];
        for (name, args, expected) in cases {
            let mut value = json!({"path":"result"});
            synchronous(false, name, &args, &mut value);
            assert_eq!(value, json!({"path":"result"}));
            synchronous(true, name, &args, &mut value);
            assert_eq!(
                value.get("audio_losses").is_some(),
                expected,
                "{name} {args}"
            );
            if expected {
                assert_eq!(value["audio_mix"], "legacy_stereo");
                assert_eq!(value["audio_losses"][0]["kind"], "authored_surround_mix");
            }
        }
        let mut variants = json!({"variants":[{"ok":true},{"ok":false}]});
        synchronous(true, "export_variants", &json!({}), &mut variants);
        assert_eq!(variants["variants"][0]["audio_mix"], "legacy_stereo");
        assert!(variants["variants"][1].get("audio_losses").is_none());
        let mut copy = json!({});
        annotate(LegacyPath::SourceCopy, &mut copy);
        assert_eq!(copy["audio_mix"], "source_audio_copy");
        annotate(LegacyPath::SourceCopy, &mut copy);
        assert_eq!(copy["audio_losses"].as_array().unwrap().len(), 1);
    }
}
