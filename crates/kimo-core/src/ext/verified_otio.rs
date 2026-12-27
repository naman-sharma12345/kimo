//! A clean single-picture-track OpenTimelineIO turnover. Document locators
//! are opaque labels: no path, URL, or search directory from OTIO is opened.
//! The caller binds each literal target_url to an existing, content-pinned
//! asset. Source and record clocks remain distinct integer frame lattices.
use super::{kit::*, reel_edl};
use crate::model::{Project, Source};
use craft_timeline::time::FrameRate;
use std::{
    collections::{BTreeMap, BTreeSet},
    time::{Duration, Instant},
};
#[path = "verified_otio/json.rs"]
mod document_json;

/// Shared bounded duplicate-key-rejecting standard OTIO JSON reader.
pub(crate) fn parse_document(text: &str) -> Result<Value, String> {
    document_json::parse(text)
}

const MAX_CUTS: usize = 4096;
#[derive(Clone)]
struct Original {
    id: String,
    rate: FrameRate,
    frames: i64,
    sha: String,
    bytes: u64,
}
#[derive(Debug, Clone, PartialEq, Eq)]
struct Cut {
    label: String,
    url: String,
    start: i64,
    length: i64,
    source: i64,
}

fn clock(f: f64) -> Result<FrameRate, String> {
    let r = reel_edl::exact_rate(f)?;
    if f != r.num as f64 / r.den as f64 {
        return Err(
            "OTIO rate must be an exact supported broadcast clock, not a rounded label".into(),
        );
    }
    Ok(r)
}
pub(crate) fn object<'a>(
    v: &'a Value,
    fields: &[&str],
    at: &str,
) -> Result<&'a serde_json::Map<String, Value>, String> {
    let m = v
        .as_object()
        .ok_or_else(|| format!("expected {at} object"))?;
    if let Some(k) = m.keys().find(|k| !fields.contains(&k.as_str())) {
        return Err(format!("unsupported {at} field {k}"));
    }
    Ok(m)
}
pub(crate) fn name(v: &Value) -> Result<&str, String> {
    match v.get("name") {
        None => Ok(""),
        Some(n) => n
            .as_str()
            .filter(|s| s.len() <= 2048 && !s.chars().any(char::is_control))
            .ok_or_else(|| "invalid OTIO name".into()),
    }
}
pub(crate) fn schema(v: &Value, k: &str) -> Result<(), String> {
    if v["OTIO_SCHEMA"] != k {
        return Err(format!("expected {k}"));
    }
    Ok(())
}
/// Empty/missing ordinary SDK defaults only. In particular, never silently
/// strip transforms, a disabled item, markers, effects, or editorial metadata.
fn item(v: &Value, k: &str, extra: &[&str]) -> Result<(), String> {
    let mut f = vec![
        "OTIO_SCHEMA",
        "name",
        "metadata",
        "effects",
        "markers",
        "enabled",
        "color",
        "source_range",
    ];
    f.extend_from_slice(extra);
    object(v, &f, k)?;
    schema(v, k)?;
    name(v)?;
    for field in ["effects", "markers"] {
        if v.get(field)
            .is_some_and(|a| !a.as_array().is_some_and(Vec::is_empty))
        {
            return Err(format!("{k} {field} not representable"));
        }
    }
    if v.get("metadata")
        .is_some_and(|m| !m.as_object().is_some_and(|x| x.is_empty()))
        || v.get("enabled").is_some_and(|b| b.as_bool() != Some(true))
        || !v["color"].is_null()
    {
        return Err(format!("unsupported {k} metadata, color or disabled item"));
    }
    Ok(())
}
fn rt(frames: i64, rate: FrameRate) -> Value {
    json!({"OTIO_SCHEMA":"RationalTime.1","value":frames,"rate":rate.num as f64/rate.den as f64})
}
fn range(start: Value, duration: Value) -> Value {
    json!({"OTIO_SCHEMA":"TimeRange.1","start_time":start,"duration":duration})
}
fn parse_rt(v: &Value, to: FrameRate) -> Result<i64, String> {
    object(v, &["OTIO_SCHEMA", "value", "rate"], "RationalTime")?;
    schema(v, "RationalTime.1")?;
    let r = clock(v["rate"].as_f64().ok_or("OTIO rate missing")?)?;
    let n = v["value"]
        .as_f64()
        .filter(|n| n.is_finite() && *n >= 0. && n.fract() == 0. && *n <= i32::MAX as f64)
        .ok_or("OTIO time requires a nonnegative bounded integer frame count")? as i64;
    let num = n as i128 * r.den as i128 * to.num as i128;
    let den = r.num as i128 * to.den as i128;
    if num % den != 0 || num / den > i32::MAX as i128 {
        return Err("OTIO boundary falls off the required frame lattice".into());
    }
    Ok((num / den) as i64)
}
fn parse_range(
    v: &Value,
    start_rate: FrameRate,
    duration_rate: FrameRate,
) -> Result<(i64, i64), String> {
    object(v, &["OTIO_SCHEMA", "start_time", "duration"], "TimeRange")?;
    schema(v, "TimeRange.1")?;
    Ok((
        parse_rt(&v["start_time"], start_rate)?,
        parse_rt(&v["duration"], duration_rate)?,
    ))
}
fn source_bounds(si: i64, n: i64, p: &Original, rec: FrameRate) -> Result<(), String> {
    // Exact: (source_in / source_fps + duration / record_fps) <= native extent.
    if n <= 0
        || si < 0
        || si > p.frames
        || n as i128 * rec.den as i128 * p.rate.num as i128
            > (p.frames - si) as i128 * p.rate.den as i128 * rec.num as i128
    {
        return Err("OTIO cut outside decoded native picture extent".into());
    }
    Ok(())
}
fn bindings(p: &Project, a: &Value) -> Result<BTreeMap<String, Original>, String> {
    crate::media_pins::validate(p)?;
    let rows = a["bindings"]
        .as_object()
        .filter(|m| !m.is_empty() && m.len() <= 32)
        .ok_or("bindings needs 1..32 exact target URLs")?;
    let mut out = BTreeMap::new();
    let mut ids = BTreeSet::new();
    let end = Instant::now()
        .checked_add(Duration::from_secs(crate::guard::limits().export_timeout_s))
        .ok_or("OTIO deadline overflow")?;
    let mut count = 0i64;
    for (url, row) in rows {
        crate::guard::check();
        if url.is_empty() || url.len() > 4096 || url.chars().any(char::is_control) {
            return Err("invalid target URL label".into());
        }
        object(row, &["asset_id", "sha256"], "binding")?;
        let id = row["asset_id"].as_str().ok_or("binding missing asset_id")?;
        if !ids.insert(id) {
            return Err("duplicate asset binding".into());
        }
        let pin = p.editorial.pinned_media.get(id).ok_or(
            "OTIO binding requires an existing pinned original; pin the reviewed original first",
        )?;
        if row["sha256"].as_str() != Some(pin.sha256.as_str()) {
            return Err("binding SHA-256 disagrees with reviewed original".into());
        }
        let a = p.assets.get(id).ok_or("original asset missing")?;
        let path = crate::media_pins::resolved_original(p, a)?;
        crate::media_pins::verify_asset(p, id)?;
        let r = clock(a.fps)?;
        let frames = reel_edl::silent_movie_clock(&path, r, end)?;
        count += frames;
        if count > 2_000_000 {
            return Err("total OTIO decoded-frame limit exceeded".into());
        }
        out.insert(
            url.clone(),
            Original {
                id: id.into(),
                rate: r,
                frames,
                sha: pin.sha256.clone(),
                bytes: pin.bytes,
            },
        );
    }
    Ok(out)
}
fn recheck(p: &Project, sources: &BTreeMap<String, Original>) -> Result<(), String> {
    for s in sources.values() {
        crate::guard::check();
        crate::media_pins::verify_asset(p, &s.id)?;
    }
    Ok(())
}
fn parse_doc(
    doc: &Value,
    rec: FrameRate,
    sources: &BTreeMap<String, Original>,
) -> Result<(String, Vec<Cut>), String> {
    object(
        doc,
        &[
            "OTIO_SCHEMA",
            "name",
            "metadata",
            "global_start_time",
            "tracks",
        ],
        "Timeline",
    )?;
    schema(doc, "Timeline.1")?;
    name(doc)?;
    if doc
        .get("metadata")
        .is_some_and(|m| !m.as_object().is_some_and(|v| v.is_empty()))
        || (!doc["global_start_time"].is_null() && parse_rt(&doc["global_start_time"], rec)? != 0)
    {
        return Err("OTIO nonzero timeline origin or metadata unsupported".into());
    }
    let stack = &doc["tracks"];
    item(stack, "Stack.1", &["children"])?;
    let tracks = stack["children"]
        .as_array()
        .filter(|v| v.len() == 1)
        .ok_or("verified OTIO needs exactly one picture track")?;
    let track = &tracks[0];
    item(track, "Track.1", &["kind", "children"])?;
    if !stack["source_range"].is_null()
        || !track["source_range"].is_null()
        || track["kind"] != "Video"
    {
        return Err("expected untrimmed OTIO video track and stack".into());
    }
    let items = track["children"]
        .as_array()
        .filter(|x| !x.is_empty() && x.len() <= 2 * MAX_CUTS)
        .ok_or("invalid OTIO children")?;
    let mut pos = 0i64;
    let mut cuts = vec![];
    let mut used = BTreeSet::new();
    for node in items {
        let len = match node["OTIO_SCHEMA"].as_str() {
            Some("Gap.1") => {
                item(node, "Gap.1", &[])?;
                let (s, n) = parse_range(&node["source_range"], rec, rec)?;
                if s != 0 || n <= 0 {
                    return Err("OTIO gap requires zero start and positive duration".into());
                }
                n
            }
            Some("Clip.2") => {
                item(
                    node,
                    "Clip.2",
                    &["media_references", "active_media_reference_key"],
                )?;
                let refs = node["media_references"]
                    .as_object()
                    .filter(|v| v.len() == 1)
                    .ok_or(
                        "expected one OTIO active media reference; alternatives are not carried",
                    )?;
                let key = node["active_media_reference_key"]
                    .as_str()
                    .filter(|s| !s.is_empty())
                    .ok_or("missing active media reference key")?;
                let m = refs.get(key).ok_or("active OTIO media reference missing")?;
                object(
                    m,
                    &[
                        "OTIO_SCHEMA",
                        "metadata",
                        "name",
                        "available_range",
                        "available_image_bounds",
                        "target_url",
                    ],
                    "ExternalReference",
                )?;
                schema(m, "ExternalReference.1")?;
                name(m)?;
                let url = m["target_url"].as_str().ok_or("missing OTIO target URL")?;
                let src = sources
                    .get(url)
                    .ok_or("OTIO target URL has no exact reviewed binding")?;
                if !m["available_image_bounds"].is_null() {
                    return Err("OTIO custom image bounds unsupported".into());
                }
                if let Some(md) = m.get("metadata") {
                    object(md, &["kimo_original_v1"], "media metadata")?;
                    if let Some(pin) = md.get("kimo_original_v1") {
                        object(pin, &["sha256", "bytes"], "original pin")?;
                        if pin["sha256"].as_str() != Some(&src.sha)
                            || pin["bytes"].as_u64() != Some(src.bytes)
                        {
                            return Err("OTIO original pin differs from reviewed source".into());
                        }
                    }
                }
                if !m["available_range"].is_null()
                    && parse_range(&m["available_range"], src.rate, src.rate)? != (0, src.frames)
                {
                    return Err("OTIO available range contradicts decoded native original".into());
                }
                let (si, n) = parse_range(&node["source_range"], src.rate, rec)?;
                source_bounds(si, n, src, rec)?;
                used.insert(url);
                cuts.push(Cut {
                    label: name(node)?.into(),
                    url: url.into(),
                    start: pos,
                    length: n,
                    source: si,
                });
                if cuts.len() > MAX_CUTS {
                    return Err("too many OTIO cuts".into());
                }
                n
            }
            _ => {
                return Err(
                    "unsupported OTIO child: only straight cuts and gaps are representable".into(),
                )
            }
        };
        pos = pos.checked_add(len).ok_or("OTIO record overflow")?;
        if pos > i32::MAX as i64 || reel_edl::sec(pos, rec) > crate::guard::limits().max_duration_s
        {
            return Err("OTIO record duration exceeds engine limit".into());
        }
    }
    if cuts.is_empty() || cuts.last().is_none_or(|c| c.start + c.length != pos) {
        return Err("cannot preserve empty or trailing-gap-only record extent".into());
    }
    if used.len() != sources.len() {
        return Err("unused OTIO source binding".into());
    }
    Ok((name(track)?.into(), cuts))
}
fn export(ss: &mut Session, a: &Value) -> Result<Value, String> {
    let p = &ss.project;
    let rec = clock(p.fps)?;
    let tid = str_arg(a, "track_id")?;
    let tr = p
        .tracks
        .iter()
        .find(|t| t.id == tid)
        .ok_or("unknown picture track")?;
    if tr.clips.is_empty()
        || tr.clips.len() > MAX_CUTS
        || crate::model::effective_mute(&p.tracks, tr)
    {
        return Err("select one active picture track with 1..4096 cuts".into());
    }
    let sources = bindings(p, a)?;
    let by_id: BTreeMap<_, _> = sources
        .iter()
        .map(|(u, s)| (s.id.as_str(), (u, s)))
        .collect();
    let mut cuts = Vec::new();
    for c in &tr.clips {
        let Source::Media { asset } = &c.source else {
            return Err("nonmedia clip on selected picture track".into());
        };
        if reel_edl::unsupported_picture(p, c)
            || c.reverse_picture.is_some()
            || !c.speed_blend.is_off()
            || c.analytic_speed_curve.is_some()
            || crate::av_link::is_member(p, &c.id)
            || c.role.is_some()
            || !c.tags.is_empty()
        {
            return Err("verified OTIO carries only plain unlinked picture cuts, without effects, retimes or semantic tags".into());
        }
        let (url, src) = by_id
            .get(asset.as_str())
            .ok_or("selected media has no reviewed binding")?;
        let start = reel_edl::frame(c.start, rec, "OTIO record in")?;
        let length = reel_edl::frame(c.duration, rec, "OTIO record duration")?;
        let source = reel_edl::frame(c.in_point, src.rate, "OTIO native source in")?;
        source_bounds(source, length, src, rec)?;
        cuts.push(Cut {
            label: c.name.clone().unwrap_or_default(),
            url: (*url).clone(),
            start,
            length,
            source,
        });
    }
    cuts.sort_by_key(|c| c.start);
    let mut children = vec![];
    let mut pos = 0;
    for c in &cuts {
        if c.start < pos {
            return Err("overlapping selected picture cuts not representable".into());
        }
        if c.start > pos {
            children.push(
                json!({"OTIO_SCHEMA":"Gap.1","source_range":range(rt(0,rec),rt(c.start-pos,rec))}),
            );
        }
        let src = &sources[&c.url];
        children.push(json!({"OTIO_SCHEMA":"Clip.2","name":c.label,
            "source_range":range(rt(c.source,src.rate),rt(c.length,rec)),
            "active_media_reference_key":"DEFAULT_MEDIA",
            "media_references":{"DEFAULT_MEDIA":{"OTIO_SCHEMA":"ExternalReference.1","target_url":c.url,
                "available_range":range(rt(0,src.rate),rt(src.frames,src.rate)),
                "metadata":{"kimo_original_v1":{"sha256":src.sha,"bytes":src.bytes}}}}}));
        pos = c.start + c.length;
    }
    let doc = json!({"OTIO_SCHEMA":"Timeline.1","name":p.name,"global_start_time":rt(0,rec),"tracks":{"OTIO_SCHEMA":"Stack.1",
        "children":[{"OTIO_SCHEMA":"Track.1","kind":"Video","name":tr.name,"children":children}]}});
    let text = serde_json::to_string(&doc).map_err(|e| e.to_string())?;
    if parse_doc(&document_json::parse(&text)?, rec, &sources)?.1 != cuts {
        return Err("serialized picture turnover failed exact edit verification".into());
    }
    recheck(p, &sources)?;
    Ok(
        json!({"content":text,"cuts":cuts.len(),"track_id":tid,"scope":"one clean silent picture track; not a full project or sound turnover"}),
    )
}
fn import(ss: &mut Session, a: &Value) -> Result<Value, String> {
    let p = &ss.project;
    let rec = clock(p.fps)?;
    let doc = document_json::parse(str_arg(a, "content")?)?;
    let dry = a
        .get("dry_run")
        .map(|v| v.as_bool().ok_or("dry_run must be boolean"))
        .transpose()?
        .unwrap_or(false);
    let sources = bindings(p, a)?;
    let (label, cuts) = parse_doc(&doc, rec, &sources)?;
    // Planned fresh IDs and exclusive count checked even for dry-run.
    let first = p.next_id;
    let after = first
        .checked_add(1 + cuts.len() as u64)
        .ok_or("OTIO ID counter overflow")?;
    let new_track = format!("track{first}");
    let new_clips: Vec<_> = (first + 1..after).map(|n| format!("clip{n}")).collect();
    let allocated: BTreeSet<_> = new_clips.iter().map(String::as_str).collect();
    if p.tracks.iter().any(|t| {
        t.solo || t.id == new_track || t.clips.iter().any(|c| allocated.contains(c.id.as_str()))
    }) {
        return Err("OTIO destination has solo tracks or a conflicting ID counter".into());
    }
    if p.tracks
        .iter()
        .map(|t| t.clips.len())
        .sum::<usize>()
        .saturating_add(cuts.len())
        > crate::guard::limits().max_clips
    {
        return Err("OTIO destination clip limit exceeded".into());
    }
    let edit_map:Vec<_>=cuts.iter().zip(&new_clips).map(|(c,id)|{
        let s=&sources[&c.url];json!({"clip_id":id,"otio_label":c.label,"target_url":c.url,"asset_id":s.id,"sha256":s.sha,"source_in_frame":c.source,
            "source_rate_num":s.rate.num,"source_rate_den":s.rate.den,"record_in_frame":c.start,"record_out_exclusive_frame":c.start+c.length})
    }).collect();
    recheck(p, &sources)?;
    let mut result = json!({"dry_run":dry,"track_id":new_track,"otio_track_label":label,"label_policy":"report_only_not_native_handles","cuts":cuts.len(),"record_rate_num":rec.num,"record_rate_den":rec.den,"edit_map":edit_map});
    if dry {
        result["no_history"] = json!(true);
        return Ok(result);
    }
    // The outer mutating dispatch owns the project transaction: no partial edits, ID advances,
    // track additions, or undo-related side effects can escape on refusal.
    // Arbitrary OTIO display labels need not be unique or valid @handles.
    // Keep them in the ID-keyed result; never introduce ambiguous selectors.
    let tid = crate::commands::dispatch_nested(ss, "add_track", &json!({}))?["track_id"]
        .as_str()
        .ok_or("track creation failed")?
        .to_owned();
    if tid != new_track {
        return Err("OTIO track allocation changed".into());
    }
    for (c, expected_id) in cuts.iter().zip(&new_clips) {
        crate::guard::check();
        let s = &sources[&c.url];
        let r = crate::commands::dispatch_nested(
            ss,
            "add_clip",
            &json!({"source_type":"media","asset_id":s.id,"track_id":tid,
            "start":reel_edl::sec(c.start,rec),"duration":reel_edl::sec(c.length,rec),"in_point":reel_edl::sec(c.source,s.rate)}),
        )?;
        let got = r["clip_id"].as_str().ok_or("clip creation failed")?;
        if got != expected_id {
            return Err("OTIO clip allocation changed".into());
        }
        let cl = ss
            .project
            .find_clip_mut(got)
            .ok_or("new OTIO clip missing")?;
        cl.audio.mute = true;
    }
    recheck(&ss.project, &sources)?;
    result["track_id"] = json!(tid);
    Ok(result)
}
pub fn commands() -> Vec<Command> {
    let binds = || json!({"type":"object","description":"Exact OTIO target_url labels -> {asset_id,sha256}; each maps to a unique existing full-hash-pinned local silent CFR movie. No path lookup from the document."});
    vec![
        Command{name:"export_verified_otio",mutates:false,description:"Export one clean silent picture track as verified OpenTimelineIO cuts. Returns the standard document as content with distinct native-source and record frame clocks, full original-media pins and explicit gaps. Effects, audio and overlapping cuts are not carried.",
            schema:obj(vec![("track_id",s("active picture track")),("bindings",binds())],&["track_id","bindings"]),run:export},
        Command{name:"import_verified_otio",mutates:true,description:"Conform a reviewed OpenTimelineIO picture cut to pinned originals. Reads standard Clip.2, gaps and external references from one silent video track; checks every source clock and digest before adding a new track. Returns incoming display labels by new ID without changing native @name handles.",
            schema:obj(vec![("content",s("UTF-8 OTIO JSON (up to 1 MiB), including compatible third-party documents")),("bindings",binds()),("dry_run",json!({"type":"boolean","description":"verify and return the exact edit map without editing"}))],&["content","bindings"]),run:import}
    ]
}
