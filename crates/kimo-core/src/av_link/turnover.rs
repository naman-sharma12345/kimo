//! Standard OTIO tracks carry real picture frame and independent 48 kHz
//! sound ranges. Namespaced linkage metadata preserves authoritative ticks;
//! it must agree with the standard edit and never overrides it.
use super::*;
use crate::ext::verified_otio as otio;
use crate::model::{Audio, FrameBlend, Track};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};
const PROFILE: &str = "kimo_linked_av_v1";
const PIN: &str = "kimo_original_v1";
const MAX_GROUPS: usize = 64;
const MAX_ASSETS: usize = 64;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
struct Cut {
    group: usize,
    label: String,
    url: String,
    start: i64,
    end: i64,
    source_in: i64,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
struct Lane {
    label: String,
    picture: bool,
    cuts: Vec<Cut>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
struct Document {
    name: String,
    width: u32,
    height: u32,
    lanes: Vec<Lane>,
}
#[derive(Clone, Serialize)]
struct Bound {
    id: String,
    sha: String,
    bytes: u64,
}
type Bindings = BTreeMap<String, Bound>;

fn bindings(p: &Project, a: &Value) -> Result<Bindings, String> {
    crate::media_pins::validate(p)?;
    let input = a["bindings"]
        .as_object()
        .filter(|x| !x.is_empty() && x.len() <= MAX_ASSETS)
        .ok_or("linked OTIO requires 1..64 exact reviewed target_url bindings")?;
    let mut out = Bindings::new();
    let mut ids = HashSet::new();
    for (url, row) in input {
        if url.is_empty() || url.len() > 4096 || url.chars().any(char::is_control) {
            return Err("invalid opaque OTIO target_url label".into());
        }
        otio::object(row, &["asset_id", "sha256"], "linked original binding")?;
        let id = row["asset_id"]
            .as_str()
            .ok_or("linked OTIO binding asset_id missing")?;
        if !ids.insert(id) {
            return Err("linked OTIO requires unique local asset binding per target_url".into());
        }
        let pin = p
            .editorial
            .pinned_media
            .get(id)
            .ok_or("linked OTIO binding needs full original pin")?;
        if row["sha256"].as_str() != Some(pin.sha256.as_str()) {
            return Err("linked OTIO binding SHA-256 differs from reviewed original pin".into());
        }
        out.insert(
            url.clone(),
            Bound {
                id: id.into(),
                sha: pin.sha256.clone(),
                bytes: pin.bytes,
            },
        );
    }
    Ok(out)
}
fn rate(k: Clock, picture: bool) -> f64 {
    if picture {
        k.num as f64 / k.den as f64
    } else {
        48000.
    }
}
fn ticks(k: Clock, picture: bool, c: &Cut) -> Result<(i64, i64, i64), String> {
    for n in [c.start, c.end, c.source_in] {
        Clock::checked(n)?;
    }
    if c.end <= c.start {
        return Err("nonpositive linked OTIO clip extent".into());
    }
    let v = if picture {
        if [c.start, c.end, c.source_in]
            .into_iter()
            .any(|n| n % k.frame != 0)
        {
            return Err("linked OTIO picture tick off exact frame lattice".into());
        }
        (c.start / k.frame, c.end / k.frame, c.source_in / k.frame)
    } else {
        (
            k.nearest_sample(c.start),
            k.nearest_sample(c.end),
            k.nearest_sample(c.source_in),
        )
    };
    if v.1 <= v.0 {
        return Err("linked OTIO sound projection has zero samples".into());
    }
    Ok(v)
}
fn rt(n: i64, r: f64) -> Value {
    json!({"OTIO_SCHEMA":"RationalTime.1","value":n,"rate":r})
}
fn range(start: i64, len: i64, r: f64) -> Value {
    json!({"OTIO_SCHEMA":"TimeRange.1","start_time":rt(start,r),"duration":rt(len,r)})
}
fn unit(v: &Value, r: f64) -> Result<i64, String> {
    otio::object(v, &["OTIO_SCHEMA", "value", "rate"], "RationalTime")?;
    otio::schema(v, "RationalTime.1")?;
    if v["rate"].as_f64() != Some(r) {
        return Err(
            "linked OTIO time must use its exact native picture or 48000 sample rate".into(),
        );
    }
    let n = v["value"]
        .as_f64()
        .filter(|n| n.is_finite() && *n >= 0. && n.fract() == 0. && *n < (1u64 << 50) as f64)
        .ok_or("linked OTIO time requires exact nonnegative integer units")?;
    Ok(n as i64)
}
fn parse_range(v: &Value, r: f64) -> Result<(i64, i64), String> {
    otio::object(v, &["OTIO_SCHEMA", "start_time", "duration"], "TimeRange")?;
    otio::schema(v, "TimeRange.1")?;
    Ok((unit(&v["start_time"], r)?, unit(&v["duration"], r)?))
}
fn decimal(v: &Value) -> Result<i64, String> {
    let text = v
        .as_str()
        .ok_or("linked OTIO authoritative ticks must be decimal strings")?;
    let n = text
        .parse::<i64>()
        .map_err(|_| "invalid linked OTIO tick")?;
    if n.to_string() != text {
        return Err("noncanonical linked OTIO tick decimal".into());
    }
    Clock::checked(n)
}
fn item(v: &Value, kind: &str, extra: &[&str], linked: bool) -> Result<(), String> {
    let mut fields = vec![
        "OTIO_SCHEMA",
        "name",
        "metadata",
        "effects",
        "markers",
        "enabled",
        "color",
        "source_range",
    ];
    fields.extend_from_slice(extra);
    otio::object(v, &fields, kind)?;
    otio::schema(v, kind)?;
    otio::name(v)?;
    for f in ["effects", "markers"] {
        if v.get(f)
            .is_some_and(|x| !x.as_array().is_some_and(Vec::is_empty))
        {
            return Err(format!("unsupported linked OTIO {kind} {f}"));
        }
    }
    if v.get("enabled").is_some_and(|v| v.as_bool() != Some(true)) || !v["color"].is_null() {
        return Err(format!(
            "disabled or custom-color linked OTIO {kind} unsupported"
        ));
    }
    if linked {
        otio::object(&v["metadata"], &[PROFILE], "linked clip metadata")?;
    } else if v
        .get("metadata")
        .is_some_and(|v| !v.as_object().is_some_and(|m| m.is_empty()))
    {
        return Err(format!("unsupported linked OTIO {kind} metadata"));
    }
    Ok(())
}
fn external(v: &Value, b: &Bindings) -> Result<String, String> {
    let refs = v["media_references"]
        .as_object()
        .filter(|m| m.len() == 1)
        .ok_or("linked OTIO requires one original media reference")?;
    let key = v["active_media_reference_key"]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or("missing linked OTIO active reference")?;
    let m = refs
        .get(key)
        .ok_or("missing linked OTIO referenced original")?;
    otio::object(
        m,
        &[
            "OTIO_SCHEMA",
            "name",
            "metadata",
            "available_range",
            "available_image_bounds",
            "target_url",
        ],
        "ExternalReference",
    )?;
    otio::schema(m, "ExternalReference.1")?;
    otio::name(m)?;
    if !m["available_range"].is_null() || !m["available_image_bounds"].is_null() {
        return Err("linked OTIO available-range/image-bounds claims are outside this exact used-window profile".into());
    }
    let url = m["target_url"]
        .as_str()
        .ok_or("missing original target_url")?;
    let source = b
        .get(url)
        .ok_or("linked OTIO locator lacks exact reviewed binding")?;
    otio::object(&m["metadata"], &[PIN], "linked original reference metadata")?;
    let pin = &m["metadata"][PIN];
    otio::object(pin, &["sha256", "bytes"], "original full pin")?;
    if pin["sha256"].as_str() != Some(source.sha.as_str())
        || pin["bytes"].as_str() != Some(source.bytes.to_string().as_str())
    {
        return Err("linked OTIO original full pin differs from reviewed local source".into());
    }
    Ok(url.into())
}
fn parse(v: &Value, p: &Project, k: Clock, b: &Bindings) -> Result<Document, String> {
    otio::object(
        v,
        &[
            "OTIO_SCHEMA",
            "name",
            "metadata",
            "global_start_time",
            "tracks",
        ],
        "Timeline",
    )?;
    otio::schema(v, "Timeline.1")?;
    let name = otio::name(v)?.to_owned();
    otio::object(&v["metadata"], &[PROFILE], "linked timeline metadata")?;
    let meta = &v["metadata"][PROFILE];
    otio::object(
        meta,
        &[
            "rate_num",
            "rate_den",
            "ticks_per_second",
            "group_count",
            "width",
            "height",
        ],
        "linked timeline clock",
    )?;
    if meta["rate_num"].as_u64() != Some(k.num as u64)
        || meta["rate_den"].as_u64() != Some(k.den as u64)
        || meta["ticks_per_second"].as_i64() != Some(k.hz)
        || meta["width"].as_u64() != Some(p.width as u64)
        || meta["height"].as_u64() != Some(p.height as u64)
    {
        return Err(
            "linked OTIO destination project rate/raster or authoritative tick lattice disagrees"
                .into(),
        );
    }
    let count = meta["group_count"]
        .as_u64()
        .filter(|x| (1..=MAX_GROUPS as u64).contains(x))
        .ok_or("invalid linked OTIO group count")? as usize;
    if !v["global_start_time"].is_null() && unit(&v["global_start_time"], rate(k, true))? != 0 {
        return Err("linked OTIO requires zero record origin".into());
    }
    let stack = &v["tracks"];
    item(stack, "Stack.1", &["children"], false)?;
    if !stack["source_range"].is_null() {
        return Err("trimmed linked OTIO stack unsupported".into());
    }
    let tracks = stack["children"]
        .as_array()
        .filter(|t| (2..=17).contains(&t.len()))
        .ok_or("linked OTIO needs one picture and 1..16 microphone tracks")?;
    let mut lanes = Vec::new();
    for (i, track) in tracks.iter().enumerate() {
        crate::guard::check();
        let picture = i == 0;
        let r = rate(k, picture);
        item(track, "Track.1", &["kind", "children"], false)?;
        if track["kind"] != (if picture { "Video" } else { "Audio" })
            || !track["source_range"].is_null()
        {
            return Err(
                "linked OTIO requires first Video then Audio tracks with no parent trims".into(),
            );
        }
        let children = track["children"]
            .as_array()
            .filter(|x| !x.is_empty() && x.len() <= 2 * MAX_GROUPS)
            .ok_or("linked OTIO track child count outside bound")?;
        let mut cursor = 0i64;
        let mut cuts = Vec::new();
        for node in children {
            crate::guard::check();
            let len = match node["OTIO_SCHEMA"].as_str() {
                Some("Gap.1") => {
                    item(node, "Gap.1", &[], false)?;
                    let (start, len) = parse_range(&node["source_range"], r)?;
                    if start != 0 || len <= 0 {
                        return Err(
                            "linked OTIO gap requires zero source start and positive duration"
                                .into(),
                        );
                    }
                    len
                }
                Some("Clip.2") => {
                    item(
                        node,
                        "Clip.2",
                        &["media_references", "active_media_reference_key"],
                        true,
                    )?;
                    let m = &node["metadata"][PROFILE];
                    otio::object(
                        m,
                        &["group", "start_tick", "end_tick", "source_in_tick"],
                        "linked clip authoritative ticks",
                    )?;
                    let g = m["group"]
                        .as_u64()
                        .filter(|x| *x < count as u64)
                        .ok_or("missing or out-of-range linked OTIO group ordinal")?
                        as usize;
                    if g != cuts.len() {
                        return Err("linked OTIO requires each complete group once on every track, in picture order".into());
                    }
                    let c = Cut {
                        group: g,
                        label: otio::name(node)?.to_owned(),
                        url: external(node, b)?,
                        start: decimal(&m["start_tick"])?,
                        end: decimal(&m["end_tick"])?,
                        source_in: decimal(&m["source_in_tick"])?,
                    };
                    let (a, z, ip) = ticks(k, picture, &c)?;
                    let (start, len) = parse_range(&node["source_range"], r)?;
                    if a != cursor || ip != start || len != z - a {
                        return Err("linked OTIO authoritative ticks disagree with standard gap/clip record or source ranges".into());
                    }
                    cuts.push(c);
                    len
                }
                _ => {
                    return Err(
                        "unsupported linked OTIO child (only straight Clip.2 and Gap.1)".into(),
                    )
                }
            };
            cursor = cursor
                .checked_add(len)
                .ok_or("linked OTIO record overflow")?;
            if cursor as f64 / r > crate::guard::limits().max_duration_s {
                return Err("linked OTIO project duration exceeds supported extent".into());
            }
        }
        if cuts.len() != count
            || ticks(k, picture, cuts.last().ok_or("empty linked OTIO")?)?.1 != cursor
        {
            return Err(
                "linked OTIO incomplete group scope or unrepresentable trailing gap".into(),
            );
        }
        lanes.push(Lane {
            label: otio::name(track)?.into(),
            picture,
            cuts,
        });
    }
    Ok(Document {
        name,
        width: p.width,
        height: p.height,
        lanes,
    })
}
fn encode(d: &Document, k: Clock, b: &Bindings) -> Result<String, String> {
    let mut track_items = Vec::new();
    for lane in &d.lanes {
        let r = rate(k, lane.picture);
        let mut cursor = 0;
        let mut children = vec![];
        for c in &lane.cuts {
            let (a, z, ip) = ticks(k, lane.picture, c)?;
            if a < cursor {
                return Err(
                    "overlapping picture or projected microphone cuts cannot be linked OTIO tracks"
                        .into(),
                );
            }
            if a > cursor {
                children.push(json!({"OTIO_SCHEMA":"Gap.1","source_range":range(0,a-cursor,r)}));
            }
            let pin = &b[&c.url];
            children.push(json!({"OTIO_SCHEMA":"Clip.2","name":c.label,
                "metadata":{(PROFILE):{"group":c.group,"start_tick":c.start.to_string(),"end_tick":c.end.to_string(),"source_in_tick":c.source_in.to_string()}},
                "source_range":range(ip,z-a,r),"active_media_reference_key":"DEFAULT_MEDIA",
                "media_references":{"DEFAULT_MEDIA":{"OTIO_SCHEMA":"ExternalReference.1","target_url":c.url,
                    "available_range":Value::Null,"metadata":{(PIN):{"sha256":pin.sha,"bytes":pin.bytes.to_string()}}}}}));
            cursor = z;
        }
        track_items.push(json!({"OTIO_SCHEMA":"Track.1","name":lane.label,"kind":if lane.picture{"Video"}else{"Audio"},"children":children}));
    }
    let v = json!({"OTIO_SCHEMA":"Timeline.1","name":d.name,"metadata":{(PROFILE):{"rate_num":k.num,"rate_den":k.den,"ticks_per_second":k.hz,"group_count":d.lanes[0].cuts.len(),"width":d.width,"height":d.height}},
        "global_start_time":rt(0,rate(k,true)),"tracks":{"OTIO_SCHEMA":"Stack.1","children":track_items}});
    serde_json::to_string(&v).map_err(|e| e.to_string())
}
fn verify_sources(p: &Project, d: &Document, k: Clock, b: &Bindings) -> Result<(), String> {
    let mut uses = BTreeMap::<(&str, bool), i64>::new();
    for lane in &d.lanes {
        for c in &lane.cuts {
            let (a, z, ip) = ticks(k, lane.picture, c)?;
            let end = ip
                .checked_add(z - a)
                .ok_or("linked OTIO source extent overflow")?;
            let q = uses.entry((c.url.as_str(), lane.picture)).or_default();
            *q = (*q).max(end);
        }
    }
    let used = uses.keys().map(|(url, _)| *url).collect::<BTreeSet<_>>();
    if used.len() != b.len() {
        return Err("unused or duplicate-role linked OTIO original binding".into());
    }
    for ((url, picture), end) in uses {
        crate::guard::check();
        let asset = &b[url].id;
        let a = p
            .assets
            .get(asset)
            .ok_or("linked OTIO bound asset missing")?;
        let path = crate::media_pins::resolved_original(p, a)?;
        crate::media_pins::verify_asset(p, asset)?;
        crate::media_pins::inspect(a, &path)?;
        if picture {
            if a.width == 0
                || a.height == 0
                || a.fps != p.fps
                || source_patch::native::silent_picture(&path, k, a.width, a.height)? < end
            {
                return Err(
                    "linked OTIO silent native picture source cannot cover reviewed frame extent"
                        .into(),
                );
            }
        } else {
            if a.width != 0 || a.height != 0 || a.fps != 0. {
                return Err(
                    "linked OTIO microphone must be a separate native PCM sound original".into(),
                );
            }
            if !matches!(
                crate::media_pins::extension(&a.path)?.as_str(),
                "wav" | "wave"
            ) {
                return Err(
                    "linked OTIO microphone requires a standalone native WAV/BWF original".into(),
                );
            }
            crate::editorial::ltc::verify_turnover_wav(&path, end)?;
        }
    }
    Ok(())
}
fn recheck(p: &Project, b: &Bindings) -> Result<(), String> {
    for x in b.values() {
        crate::guard::check();
        crate::media_pins::verify_asset(p, &x.id)?;
    }
    Ok(())
}
fn neutral(p: &Project, c: &Clip, m: &Member) -> Result<(), String> {
    source_patch::static_appearance(p, c)?;
    let mut want = Audio::default();
    want.mute = m.picture;
    if serde_json::to_vec(&c.audio).map_err(|e| e.to_string())?
        != serde_json::to_vec(&want).map_err(|e| e.to_string())?
        || c.role.is_some()
        || !c.tags.is_empty()
        || c.blend != "normal"
        || c.corners.is_some()
        || c.inherit != Default::default()
        || !matches!(c.speed_blend, FrameBlend::Off)
    {
        return Err("linked OTIO requires neutral cut-only appearance and sound; print effects, clip gain, tags or routing first".into());
    }
    let mut defaults = crate::model::default_props();
    if !m.picture {
        defaults.insert("opacity".into(), crate::keyframe::Prop::new(0.));
        defaults.insert("audio_only".into(), crate::keyframe::Prop::new(1.));
    }
    let same =
        |v: &crate::keyframe::Prop, n: f64| v.base == n && v.keys.is_empty() && v.expr.is_empty();
    if defaults
        .iter()
        .any(|(key, v)| c.props.get(key).is_none_or(|q| !same(q, v.base)))
        || c.props.iter().any(|(key, v)| {
            defaults.get(key).is_none()
                && (!matches!(key.as_str(), "fit" | "audio_only") || !same(v, 0.))
        })
    {
        return Err("linked OTIO clip has unsupported non-neutral picture/source controls".into());
    }
    Ok(())
}
fn export(ss: &mut Session, a: &Value) -> Result<Value, String> {
    let p = &ss.project;
    validate(p)?;
    crate::sequence::validate_snapshot(p)?;
    crate::guard::check_project(p, crate::guard::limits())?;
    let k = Clock::from_fps(p.fps)?;
    let b = bindings(p, a)?;
    let ids = a["group_ids"]
        .as_array()
        .filter(|x| (1..=MAX_GROUPS).contains(&x.len()))
        .ok_or("explicit 1..64 ordered linked group IDs required")?;
    let mut seen = HashSet::new();
    let mut groups = Vec::new();
    for id in ids {
        let id = id.as_str().ok_or("linked group ID must be a string")?;
        if !seen.insert(id) {
            return Err("duplicate linked group".into());
        }
        groups.push(p.editorial.av_links.get(id).ok_or("unknown linked group")?);
    }
    let first = groups[0];
    if groups.iter().any(|g| !same_tracks(first, g))
        || groups
            .windows(2)
            .any(|g| g[0].picture().end > g[1].picture().start)
    {
        return Err("linked OTIO requires one common ordered picture/microphone track scope with nonoverlapping picture cuts".into());
    }
    if !p.markers.is_empty()
        || !p.grade_scopes.timeline.is_empty()
        || !p.hooks.is_empty()
        || p.surround_mix.is_some()
        || p.master_speech_level != 0.
    {
        return Err("linked OTIO profile does not silently strip global markers, shared grade, hooks or master processing".into());
    }
    let by = index(p)?;
    let mut audit = p.clone();
    range_extract::audit_member_scope(p, groups.iter().flat_map(|g| &g.members), &mut audit)?;
    let mut lanes = Vec::new();
    let all = groups
        .iter()
        .flat_map(|g| &g.members)
        .map(|m| m.clip_id.as_str())
        .collect::<HashSet<_>>();
    if p.editorial.group_origins.iter().any(|(id, g)| {
        all.contains(id.as_str())
            || g.before
                .iter()
                .any(|(a, b)| all.contains(a.as_str()) || all.contains(b.as_str()))
    }) {
        return Err(
            "linked OTIO scope has saved ungroup-order metadata outside this turnover profile"
                .into(),
        );
    }
    let by_asset = b
        .iter()
        .map(|(u, v)| (v.id.as_str(), u.as_str()))
        .collect::<BTreeMap<_, _>>();
    for m in &first.members {
        let t = by[m.clip_id.as_str()].0;
        if t.locked
            || t.muted
            || t.solo
            || p.track_mix.contains_key(&t.id)
            || t.clips.iter().any(|c| !all.contains(c.id.as_str()))
        {
            return Err("linked OTIO requires all material on each selected clean, unlocked and unmuted track; no partial tracks or routing".into());
        }
        if p.tracks.iter().any(|x| x.solo) {
            return Err("linked OTIO cannot silently discard active solo routing".into());
        }
        let mut cuts = Vec::new();
        for (ordinal, g) in groups.iter().enumerate() {
            let m = g
                .members
                .iter()
                .find(|x| x.track_id == t.id)
                .ok_or("missing complete microphone scope")?;
            lock_and_check(p, &by, m, k)?;
            let c = by[m.clip_id.as_str()].1;
            neutral(p, c, m)?;
            let url = by_asset
                .get(m.asset_id.as_str())
                .ok_or("linked OTIO original asset missing reviewed target_url binding")?;
            cuts.push(Cut {
                group: ordinal,
                label: c.name.clone().unwrap_or_default(),
                url: (*url).into(),
                start: m.start,
                end: m.end,
                source_in: m.source_in,
            });
        }
        lanes.push(Lane {
            label: t.name.clone(),
            picture: m.picture,
            cuts,
        });
    }
    let d = Document {
        name: p.name.clone(),
        width: p.width,
        height: p.height,
        lanes,
    };
    let content = encode(&d, k, &b)?;
    if parse(&otio::parse_document(&content)?, p, k, &b)? != d {
        return Err("serialized linked OTIO failed exact standard/authoritative round-trip".into());
    }
    verify_sources(p, &d, k, &b)?;
    recheck(p, &b)?;
    Ok(
        json!({"content":content,"groups":groups.len(),"tracks":d.lanes.len(),"record_rate_num":k.num,"record_rate_den":k.den,
        "audio_rate":48000,"scope":"one complete linked picture/microphone cut-only scope; standard track ranges plus explicit group/tick metadata, not full project"}),
    )
}
fn existing_ids(p: &Project) -> Result<HashSet<String>, String> {
    fn walk(t: &[Track], seen: &mut HashSet<String>, d: usize) -> Result<(), String> {
        if d > 32 {
            return Err("linked OTIO destination identity nesting exceeds bound".into());
        }
        for t in t {
            crate::guard::check();
            seen.insert(t.id.clone());
            for c in &t.clips {
                seen.insert(c.id.clone());
                if let Source::Precomp { tracks, .. } = &c.source {
                    walk(tracks, seen, d + 1)?;
                }
            }
        }
        Ok(())
    }
    let mut ids = HashSet::new();
    walk(&p.tracks, &mut ids, 0)?;
    for s in p.editorial.sequences.values() {
        walk(&s.tracks, &mut ids, 0)?;
    }
    for vs in p.editorial.sequence_versions.values() {
        for v in vs.values() {
            for s in v.sources.values() {
                walk(&s.tracks, &mut ids, 0)?;
            }
        }
    }
    for (id, g) in &p.editorial.multicams {
        ids.insert(id.clone());
        ids.insert(g.track_id.clone());
        ids.extend(g.angles.iter().map(|c| c.id.clone()));
        ids.extend(g.generated_ids.values().cloned());
    }
    ids.extend(p.editorial.av_links.keys().cloned());
    Ok(ids)
}
fn allocate(p: &mut Project, ids: &mut HashSet<String>, prefix: &str) -> Result<String, String> {
    let id = format!("{prefix}{}", p.next_id);
    if !ids.insert(id.clone()) {
        return Err(format!("linked OTIO destination ID collision: {id}"));
    }
    p.next_id = p
        .next_id
        .checked_add(1)
        .ok_or("linked OTIO destination ID overflow")?;
    Ok(id)
}
fn clip(m: &Member, k: Clock) -> Result<Clip, String> {
    let (start, duration, in_point) = m.projected(k)?;
    let mut props = crate::model::default_props();
    let mut audio = Audio::default();
    audio.mute = m.picture;
    if !m.picture {
        props.insert("audio_only".into(), crate::keyframe::Prop::new(1.));
        props.insert("opacity".into(), crate::keyframe::Prop::new(0.));
    }
    Ok(Clip {
        id: m.clip_id.clone(),
        source: Source::Media {
            asset: m.asset_id.clone(),
        },
        start,
        duration,
        in_point,
        speed: 1.,
        speed_curve: None,
        analytic_speed_curve: None,
        time_remap: None,
        speed_blend: FrameBlend::Off,
        props,
        effects: vec![],
        grade_graph: None,
        blend: "normal".into(),
        mask: None,
        time_mode: TimeMode::Normal,
        reverse_picture: None, native_vfr_timewarp: None,
        corners: None,
        audio,
        motion_blur: 0.,
        echo: None,
        motion_path: None,
        posterize_fps: 0.,
        text_fx: None,
        parent: None,
        inherit: Default::default(),
        name: None,
        role: None,
        tags: vec![],
        transition_in: None,
    })
}
fn import(ss: &mut Session, a: &Value, apply: bool) -> Result<Value, String> {
    let p = &ss.project;
    validate(p)?;
    crate::sequence::validate_snapshot(p)?;
    if p.tracks.iter().any(|t| !t.clips.is_empty() || t.solo)
        || p.master_speech_level != 0.
        || p.surround_mix.is_some()
        || !p.grade_scopes.timeline.is_empty()
        || !p.hooks.is_empty()
    {
        return Err("linked OTIO import requires an empty editorial destination (existing empty tracks and pinned pool permitted), without master processing or solo".into());
    }
    let k = Clock::from_fps(p.fps)?;
    let b = bindings(p, a)?;
    let text = str_arg(a, "content")?;
    let d = parse(&otio::parse_document(text)?, p, k, &b)?;
    let review = crate::sequence::plan_state::digest(
        p,
        &(crate::deps::sha256_hex(text.as_bytes()), &b),
        b"kimo-verified-linked-otio-import-v1",
    )?;
    if apply && str_arg(a, "expected_plan_sha256")? != review {
        return Err(
            "stale linked OTIO review; inspect exact document and destination again".into(),
        );
    }
    let mut candidate = p.clone();
    let mut seen = existing_ids(p)?;
    let count = d.lanes[0].cuts.len();
    let mut groups = Vec::with_capacity(count);
    let mut group_ids = Vec::with_capacity(count);
    for _ in 0..count {
        group_ids.push(allocate(&mut candidate, &mut seen, "avlink")?);
        groups.push(Group {
            rate_num: k.num,
            rate_den: k.den,
            ticks_per_second: k.hz,
            members: Vec::new(),
        });
    }
    let mut rows = Vec::new();
    for lane in &d.lanes {
        let track_id = allocate(&mut candidate, &mut seen, "track")?;
        let mut track = Track {
            id: track_id.clone(),
            clips: vec![],
            locked: false,
            muted: false,
            solo: false,
            name: String::new(),
        };
        let mut cuts = Vec::new();
        for c in &lane.cuts {
            crate::guard::check();
            let id = allocate(&mut candidate, &mut seen, "clip")?;
            let m = Member {
                clip_id: id.clone(),
                track_id: track_id.clone(),
                asset_id: b[&c.url].id.clone(),
                picture: lane.picture,
                start: c.start,
                end: c.end,
                source_in: c.source_in,
            };
            let clip = clip(&m, k)?;
            media_check(p, &clip, &m, k)?;
            track.clips.push(Arc::new(clip));
            cuts.push(json!({"clip_id":id,"otio_label":c.label,"group_id":group_ids[c.group],"member":m,"target_url":c.url}));
            groups[c.group].members.push(m);
        }
        rows.push(json!({"track_id":track_id,"otio_label":lane.label,"picture":lane.picture,"clips":cuts}));
        candidate.tracks.push(track);
    }
    for (id, g) in group_ids.iter().zip(groups) {
        candidate.editorial.av_links.insert(id.clone(), g);
    }
    validate(&candidate)?;
    crate::guard::check_project(&candidate, crate::guard::limits())?;
    verify_sources(p, &d, k, &b)?;
    recheck(p, &b)?;
    let report = json!({"applied":apply,"no_history":!apply,"plan_sha256":review,"group_ids":group_ids,"tracks":rows,
        "record_rate_num":k.num,"record_rate_den":k.den,"ticks_per_second":k.hz,"audio_rate":48000,
        "otio_timeline_label":d.name,"label_policy":"report_only_not_native_handles","scope":"new exact editable dual-system cut groups; no inference from stripped linkage metadata"});
    if apply {
        ss.project = candidate;
        ss.cache = crate::render::Cache::new();
        ss.fcache.clear();
        ss.audio_decode_cache.clear();
    }
    Ok(report)
}
pub(super) fn commands() -> Vec<Command> {
    let b = || json!({"type":"object","description":"exact target_url labels -> {asset_id,sha256} existing full original pins; no locator opened"});
    let base = || {
        vec![
            (
                "content",
                s("standard OTIO JSON with exact linked group metadata, up to 1 MiB"),
            ),
            ("bindings", b()),
        ]
    };
    let mut fields = base();
    fields.push((
        "expected_plan_sha256",
        s("review digest from plan_verified_linked_otio"),
    ));
    vec![
        Command{name:"export_verified_linked_otio",description:"Export complete linked A/V cut groups to standard OTIO picture and independent sample-rate microphone tracks. Verifies native originals and records exact retained clock/link metadata.",mutates:false,schema:obj(vec![("group_ids",json!({"type":"array","minItems":1,"maxItems":64,"items":{"type":"string"}})),("bindings",b())],&["group_ids","bindings"]),run:export},
        Command{name:"plan_verified_linked_otio",description:"Preview a pinned, reviewed linked-sound OTIO import. Checks standard track and source ranges against exact authoritative frame and sample ticks before planning editable groups.",mutates:false,schema:obj(base(),&["content","bindings"]),run:|s,a|import(s,a,false)},
        Command{name:"import_verified_linked_otio",description:"Import reviewed linked picture and microphone OTIO into an empty editorial destination atomically. Rechecks native original pins, exact standard ranges and explicit linkage metadata; no timing guesses.",mutates:true,schema:obj(fields,&["content","bindings","expected_plan_sha256"]),run:|s,a|import(s,a,true)},
    ]
}
