//! Location-sound metadata inspection and reviewed exact native BWF trim.
//! No inferred recorder identity, relabeling, resampling or hidden lossy
//! metadata translation. Official BWF and Gallery iXML references in docs.
use super::kit::*;
use std::path::Path;
mod expand;
mod ixml;
mod wire;
fn identity(v: Option<&Value>, required: bool) -> Result<Option<&str>, String> {
    let Some(v) = v else {
        return if required {
            Err("native BWF trim requires reviewed complete source expected_sha256".into())
        } else {
            Ok(None)
        };
    };
    v.as_str()
        .filter(|s| {
            s.len() == 64
                && s.bytes()
                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        })
        .map(Some)
        .ok_or("BWF expected_sha256 must be complete lowercase hex".into())
}
fn exact(v: Option<&Value>, key: &str) -> Result<u64, String> {
    v.and_then(|v| {
        v.as_u64().or_else(|| {
            let s = v.as_str()?;
            if s.is_empty() || s.len() > 10 || !s.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            s.parse().ok()
        })
    })
    .filter(|n| *n <= wire::day(96000))
    .ok_or_else(|| format!("BWF {key} must be an exact native sample count"))
}
fn read_meta(r: &wire::Recording) -> Result<Option<ixml::Meta>, String> {
    r.ixml
        .as_ref()
        .map(|v| ixml::decode(v, &r.format, &r.bext))
        .transpose()
}
fn confirm(r: &wire::Recording, want: Option<&str>) -> Result<(), String> {
    if want.is_some_and(|h| h != r.hash) {
        return Err("production BWF source no longer matches reviewed full SHA256".into());
    }
    Ok(())
}
fn report(r: &wire::Recording, meta: Option<&ixml::Meta>) -> Value {
    let mut blocked = r.blocked.clone();
    if let Some(m) = meta {
        blocked.extend(m.blocked.iter().cloned());
    }
    let mut v = json!({"file_sha256":r.hash,"file_bytes":r.bytes,"pcm_sha256":r.pcm_hash,
        "container":if r.rf64{"RF64"}else{"WAVE"},"encoding":"pcm24","sample_rate":r.format.rate,"channels":r.format.channels,
        "declared_wave_channel_mask":r.format.mask,"sample_frames":r.frames,"bwf":r.bext.report()});
    v["ixml"] = json!(meta.map(|m| &m.report));
    v["trim_eligible"] = json!(blocked.is_empty());
    v["trim_blockers"] = json!(blocked);
    v["layout_padding_chunks"] = json!(r.padding_chunks);
    v["zero_assignment_inference"] = json!(true);
    v
}
fn inspect(ss: &mut Session, a: &Value) -> Result<Value, String> {
    let o = a
        .as_object()
        .ok_or("BWF inspect arguments must be an object")?;
    if o.keys()
        .any(|k| !matches!(k.as_str(), "path" | "expected_sha256"))
    {
        return Err("unknown BWF inspect argument".into());
    }
    let input = str_arg(a, "path")?;
    let want = identity(a.get("expected_sha256"), false)?;
    let path = ss.project.resolve(input);
    let r = wire::scan(Path::new(&path), None)?;
    confirm(&r, want)?;
    let m = read_meta(&r)?;
    wire::recheck(Path::new(&path), r.bytes, &r.hash)?;
    let mut result = report(&r, m.as_ref());
    result["path"] = json!(input);
    result["source_checked_twice"] = json!(true);
    Ok(crate::buildinfo::stamp(result))
}
fn uid(v: Option<&Value>) -> Result<Option<&str>, String> {
    v.map(|v|v.as_str().filter(|s|!s.is_empty()&&s.len()<=128&&s.bytes().all(|b|b.is_ascii_alphanumeric()||b"_.:-".contains(&b))).ok_or("output_file_uid needs a caller-provided distinct 1..128 character portable identity".into())).transpose()
}
fn origin_ref(v: Option<&Value>) -> Result<Option<&str>, String> {
    v.map(|v|v.as_str().filter(|s|!s.trim().is_empty()&&s.len()<=32&&s.bytes().all(|b|(32..=126).contains(&b))).ok_or("output_originator_reference needs a caller-provided distinct 1..32 ASCII byte reference".into())).transpose()
}
fn trim(ss: &mut Session, a: &Value) -> Result<Value, String> {
    let o = a
        .as_object()
        .ok_or("BWF trim arguments must be an object")?;
    if o.keys().any(|k| {
        !matches!(
            k.as_str(),
            "source_path"
                | "path"
                | "expected_sha256"
                | "start_sample"
                | "sample_frames"
                | "output_file_uid"
                | "output_originator_reference"
        )
    }) {
        return Err("unknown BWF trim argument; output is create-only".into());
    }
    let input = str_arg(a, "source_path")?;
    let dst = str_arg(a, "path")?;
    let target = Path::new(dst);
    if !target
        .extension()
        .is_some_and(|s| s.eq_ignore_ascii_case("wav"))
    {
        return Err("native BWF trim needs a new .wav destination".into());
    }
    let want = identity(a.get("expected_sha256"), true)?;
    let crop = wire::Crop {
        start: exact(a.get("start_sample"), "start_sample")?,
        count: exact(a.get("sample_frames"), "sample_frames")?,
    };
    let fresh_uid = uid(a.get("output_file_uid"))?;
    let fresh_origin = origin_ref(a.get("output_originator_reference"))?;
    let resolved = ss.project.resolve(input);
    let path = Path::new(&resolved);
    crate::render::staged_output::publish_new(dst, |draft| {
        let r = wire::scan(path, Some(crop))?;
        confirm(&r, want)?;
        let reference = r
            .bext
            .reference
            .checked_add(crop.start)
            .filter(|v| *v < wire::day(r.format.rate))
            .ok_or("BWF trim start crosses native time-reference day")?;
        if !r.blocked.is_empty() {
            return Err(format!(
                "unsafe BWF trim metadata: {}",
                r.blocked.join("; ")
            ));
        }
        if fresh_origin.is_some_and(|v| v.trim_end() == r.bext.originator_reference.trim_end()) {
            return Err("derived BWF originator reference must differ from source".into());
        }
        let m = read_meta(&r)?;
        let source_report = report(&r, m.as_ref());
        let new_xml = if let Some(m) = m {
            let source_name = path
                .file_name()
                .and_then(|s| s.to_str())
                .ok_or("source filename not valid UTF-8 for iXML history")?;
            let dest_name = target
                .file_name()
                .and_then(|s| s.to_str())
                .ok_or("destination filename not valid UTF-8 for iXML history")?;
            Some(m.derived(reference, source_name, dest_name, fresh_uid, fresh_origin)?)
        } else {
            if fresh_uid.is_some() {
                return Err(
                    "output_file_uid requires actual source iXML; no synthesized recorder iXML"
                        .into(),
                );
            }
            None
        };
        let new_bext = r.bext.derived(reference, fresh_origin)?;
        wire::write_crop(
            path,
            Path::new(draft),
            &r,
            crop,
            &new_bext,
            new_xml.as_deref(),
        )?;
        let out = wire::scan(Path::new(draft), None)?;
        if out.frames != crop.count
            || Some(&out.pcm_hash) != r.selected_hash.as_ref()
            || out.format.raw != r.format.raw
            || out.bext.raw != new_bext
            || out.ixml != new_xml
            || out.bext.reference != reference
            || !out.blocked.is_empty()
        {
            return Err(
                "reopened BWF trim differs from exact selected PCM or intended metadata".into(),
            );
        }
        let output_meta = read_meta(&out)?;
        if output_meta.as_ref().is_some_and(|m| !m.blocked.is_empty()) {
            return Err("reopened derived iXML is not within safe transport profile".into());
        }
        wire::recheck(Path::new(draft), out.bytes, &out.hash)?;
        wire::recheck(path, r.bytes, &r.hash)?;
        let mut result = json!({"path":dst,"source_path":input,"start_sample":crop.start,"sample_frames":crop.count,
            "source_file_sha256":r.hash,"selected_pcm_sha256":out.pcm_hash,"source":source_report,"output":report(&out,output_meta.as_ref())});
        result["metadata_policy"] = json!({"recorder_and_track_labels":"preserved_declared_values",
            "file_uid":fresh_uid,"originator_reference":fresh_origin,"source_umid":"not_reused","source_loudness":"not_reused_on_a_crop",
            "source_original_date_time":"retained_as_recording_provenance","coding_history":"retained_no_reencoding","xml_serialization":"semantic_fields_not_original_xml_bytes"});
        Ok(crate::buildinfo::stamp(result))
    })
}
pub fn commands() -> Vec<Command> {
    let sha = json!({"type":"string","pattern":"^[a-f0-9]{64}$"});
    let sample = json!({"oneOf":[{"type":"integer","minimum":0,"maximum":8294400000u64},{"type":"string","pattern":"^[0-9]{1,10}$"}]});
    let count = json!({"oneOf":[{"type":"integer","minimum":1,"maximum":8294400000u64},{"type":"string","pattern":"^[0-9]{1,10}$"}]});
    let mut i = obj(
        vec![
            ("path", s("existing native location-recording BWF .wav")),
            ("expected_sha256", sha.clone()),
        ],
        &["path"],
    );
    i["additionalProperties"] = json!(false);
    let mut t = obj(
        vec![
            ("source_path", s("existing reviewed native recorder BWF")),
            ("path", s("new BWF .wav destination; no replacement")),
            ("expected_sha256", sha),
            ("start_sample", sample),
            ("sample_frames", count),
            (
                "output_file_uid",
                json!({"type":"string","pattern":"^[A-Za-z0-9_.:-]{1,128}$","description":"optional caller-allocated distinct derived iXML file identity; old physical UID is not copied"}),
            ),
            (
                "output_originator_reference",
                json!({"type":"string","minLength":1,"maxLength":32,"description":"optional distinct caller-allocated BWF originator reference; otherwise clear the source file identity"}),
            ),
        ],
        &[
            "source_path",
            "path",
            "expected_sha256",
            "start_sample",
            "sample_frames",
        ],
    );
    t["additionalProperties"] = json!(false);
    vec![
        Command {
            name: "inspect_bwf_recording",
            description: "Inspect actual BWF recorder metadata, native PCM identity and explicit iXML channel map. Reports 1–8 native PCM24 channels at 48/96 kHz, recording name/time/recorder, exact samples and complete file SHA256, and any unsupported metadata preventing a safe trim. No guessed roles, timecode conversion or writes.",
            schema: i,
            mutates: false,
            run: inspect,
        },
        expand::command(),
        expand::matchback_command(),
        expand::bed_command(),
        expand::bed_qc_command(),
        expand::bed_reel_command(),
        expand::bed_localization_command(),
        expand::bed_adm_command(),
        expand::bed_adm_import_command(),
        expand::bed_cinema_command(),
        expand::bed_shared_master_command(),
        expand::declipping_command(),
        expand::mic_alignment_command(),
        expand::room_response_command(),
        expand::binaural_monitor_command(),
        expand::elastic_dialogue_command(),
        Command {
            name: "trim_bwf_recording",
            description: "Create a new verified sample-exact BWF recording slice while retaining reviewed recorder metadata. Advances native BWF and supported iXML time-reference words, keeps recorder/interleave/name/function values, requires original file SHA256; removes stale file identity/loudness and records actual parent. Refuses complex or contradictory metadata, existing destination and missing native handles. No resampling, channel remapping or source editing.",
            schema: t,
            mutates: false,
            run: trim,
        },
    ]
}
