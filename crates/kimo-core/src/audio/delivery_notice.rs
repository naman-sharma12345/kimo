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
