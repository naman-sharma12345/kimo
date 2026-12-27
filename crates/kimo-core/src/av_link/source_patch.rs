//! Transactional source-window overwrite of one existing dual-system shot.
//! Editorial identities, clocks and occupancy remain the native linked model.
use super::*;
use std::sync::Arc;
pub(super) mod native;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Picture {
    asset_id: String,
    source_in_frame: i64,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Sound {
    asset_id: String,
    source_in_sample: i64,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    group_id: String,
    record_in_frame: i64,
    record_out_frame: i64,
    picture: Picture,
    // Keyed by existing native clip ID, not array order or inferred stream index.
    sound: BTreeMap<String, Sound>,
}
fn request(a: &Value, apply: bool) -> Result<Request, String> {
    let mut raw = a.clone();
    if apply {
        raw.as_object_mut()
            .ok_or("source patch needs an object")?
            .remove("expected_plan_sha256");
    }
    let r: Request =
        serde_json::from_value(raw).map_err(|e| format!("invalid source patch: {e}"))?;
    if r.record_in_frame < 0
        || r.record_out_frame <= r.record_in_frame
        || r.picture.source_in_frame < 0
        || !(1..=16).contains(&r.sound.len())
        || r.sound.values().any(|x| x.source_in_sample < 0)
    {
        return Err("source patch needs a positive half-open frame interval and nonnegative source frame/sample coordinates".into());
    }
    Ok(r)
}
pub(super) fn static_appearance(p: &Project, c: &Clip) -> Result<(), String> {
    let controlled = |v: &crate::keyframe::Prop| !v.keys.is_empty() || !v.expr.is_empty();
    if c.props.values().any(controlled)
        || !c.effects.is_empty()
        || c.grade_graph.is_some()
        || c.mask.is_some()
        || c.echo.is_some()
        || c.motion_path.is_some()
        || c.motion_blur != 0.
        || c.posterize_fps != 0.
        || c.text_fx.is_some()
        || c.reverse_picture.is_some()
        || p.grade_scopes.clip_bindings.contains_key(&c.id)
        || p.grade_scopes
            .groups
            .iter()
            .any(|g| g.clips.contains(&c.id))
        || c.audio.fade_in != 0.
        || c.audio.fade_out != 0.
        || controlled(&c.audio.volume)
        || controlled(&c.audio.pan)
        || controlled(&c.audio.duck_gain)
        || c.audio.highpass != 0.
        || c.audio.lowpass != 0.
        || c.audio.denoise != 0.
        || c.audio.compress
        || c.audio.speech_level != 0.
        || c.audio.pitch != 0.
        || c.audio.echo != 0.
        || !c.audio.effects.is_empty()
    {
        return Err(format!("source patch on '{}' needs source-local static clip controls and unprocessed sound; bake or remove animated/shared/temporal appearance first",c.id));
    }
    Ok(())
}

pub(super) type ProofKey = (String, bool);
// Per unique file/role, verify up to the furthest source extent any member
// can consume. Two microphones may use the same recorder with distinct offsets.
pub(super) fn extend_extent(map: &mut BTreeMap<ProofKey, i64>, m: &Member, k: Clock) -> Result<(), String> {
    let (origin, len) = if m.picture {
        (m.source_in / k.frame, (m.end - m.start) / k.frame)
    } else {
        (
            k.nearest_sample(m.source_in),
            k.nearest_sample(m.end) - k.nearest_sample(m.start),
        )
    };
    let end = origin
        .checked_add(len)
        .filter(|e| origin >= 0 && len > 0 && *e > 0)
        .ok_or("invalid native patch source extent")?;
    let q = map.entry((m.asset_id.clone(), m.picture)).or_default();
    *q = (*q).max(end);
    Ok(())
}

pub(super) fn check_sources(
    p: &Project,
    extents: &BTreeMap<ProofKey, i64>,
    k: Clock,
) -> Result<BTreeMap<String, usize>, String> {
    let mut channels = BTreeMap::new();
    for ((id, picture), end) in extents {
        crate::guard::check();
        let a = p.assets.get(id).ok_or("unknown source patch asset")?;
        if !p.editorial.pinned_media.contains_key(id) {
            return Err(format!("source patch requires a reviewed full original pin for '{id}'; run pin_original_media first"));
        }
        crate::media_pins::verify_asset(p, id)?;
        let path = crate::media_pins::resolved_original(p, a)?;
        if *picture {
            if native::picture(&path, k, a.width, a.height)? < *end {
                return Err(format!(
                    "native source picture '{id}' cannot cover requested exclusive frame {end}"
                ));
            }
        } else {
            channels.insert(
                id.clone(),
                crate::editorial::ltc::verify_patch_pcm(&path, *end)?,
            );
        }
    }
    Ok(channels)
}

/// Do not trust a caller-constructed Project's next_id. An occupied avlink
/// key would otherwise replace a separate complete group in the candidate.
pub(super) fn preflight_ids(p: &Project, extra_pieces: usize, members: usize) -> Result<(), String> {
    if extra_pieces == 0 {
        return Ok(());
    }
    let mut cursor = p.next_id;
    let mut names = HashSet::new();
    for _ in 0..extra_pieces {
        let group_id = format!("avlink{cursor}");
        if p.editorial.av_links.contains_key(&group_id) {
            return Err(format!("source patch ID collision: {group_id}"));
        }
        cursor = cursor
            .checked_add(1)
            .ok_or("source patch ID counter overflow")?;
        for _ in 0..members {
            names.insert(format!("clip{cursor}"));
            cursor = cursor
                .checked_add(1)
                .ok_or("source patch ID counter overflow")?;
        }
    }
    preflight_clip_names(p, &names)
}

/// A single new ordinary clip obeys the same live/historical identity scan
/// as a split linked group. Preflight before touching the candidate counter.
pub(super) fn preflight_clip_id(p: &Project) -> Result<(), String> {
    p.next_id.checked_add(1).ok_or("linked edit ID counter overflow")?;
    preflight_clip_names(p, &HashSet::from([format!("clip{}", p.next_id)]))
}

pub(super) fn preflight_clip_names(p: &Project, names: &HashSet<String>) -> Result<(), String> {
    fn check(
        tracks: &[crate::model::Track],
        names: &HashSet<String>,
        depth: usize,
    ) -> Result<(), String> {
        if depth > 32 {
            return Err("source patch identity scan exceeds nested depth bound".into());
        }
        for clip in tracks.iter().flat_map(|t| &t.clips) {
            crate::guard::check();
            if names.contains(&clip.id) {
                return Err(format!("source patch ID collision: {}", clip.id));
            }
            if let Source::Precomp { tracks, .. } = &clip.source {
                check(tracks, names, depth + 1)?;
            }
        }
        Ok(())
    }
    check(&p.tracks, names, 0)?;
    for g in p.editorial.multicams.values() {
        if g.angles.iter().any(|c| names.contains(&c.id))
            || g.generated_ids.values().any(|id| names.contains(id)) {
            return Err("source patch ID collision with a multicam recipe or generated member".into());
        }
    }
    for seq in p.editorial.sequences.values() {
        check(&seq.tracks, names, 0)?;
    }
    for versions in p.editorial.sequence_versions.values() {
        for rev in versions.values() {
            for seq in rev.sources.values() {
                check(&seq.tracks, names, 0)?;
            }
        }
    }
    Ok(())
}

struct Built {
    project: Project,
    pieces: Vec<Value>,
    h: String,
}
fn build(p: &Project, r: &Request, k: Clock, expected: Option<&str>) -> Result<Built, String> {
    validate(p)?;
    crate::sequence::validate_snapshot(p)?;
    let h = crate::sequence::plan_state::digest(p, r, b"kimo-linked-source-window-overwrite-v1")?;
    if expected.is_some_and(|s| s != h) {
        return Err("stale source patch plan; review the current project first".into());
    }
    let g = p
        .editorial
        .av_links
        .get(&r.group_id)
        .ok_or("source patch requires one existing linked A/V group")?;
    let pic = g.picture();
    let lo = Clock::checked(k.delta(r.record_in_frame)?)?;
    let hi = Clock::checked(k.delta(r.record_out_frame)?)?;
    if lo < pic.start || hi > pic.end {
        return Err(
            "source patch cannot cross an incumbent linked shot or cover an empty destination"
                .into(),
        );
    }
    if g.members.len() != r.sound.len() + 1
        || !g.members[1..]
            .iter()
            .all(|m| r.sound.contains_key(&m.clip_id))
    {
        return Err("map every incumbent microphone exactly once by its linked clip ID".into());
    }
    let by = index(p)?;
    let mut candidate = p.clone();
    range_extract::audit_source_patch(p, g, &mut candidate)?;
    let mut extents = BTreeMap::new();
    for m in &g.members {
        lock_and_check(p, &by, m, k)?;
        let (t, c) = by[m.clip_id.as_str()];
        static_appearance(p, c)?;
        if !m.picture
            && (k.nearest_sample(m.start) != k.nearest_sample(pic.start)
                || k.nearest_sample(m.end) != k.nearest_sample(pic.end))
        {
            return Err("source patch requires aligned picture and microphone record edges; J/L-shaped incumbent shots are not inferred".into());
        }
        let occ = occupancy::Occupied::member(m, k)?;
        for other in &t.clips {
            if other.id == m.clip_id {
                continue;
            }
            let occ2 = occupancy::Occupied::clip(p, other, sound_member(p, &other.id), !m.picture)?;
            if occ.picture_overlap(occ2) || occ.sound_overlap(occ2) {
                return Err(format!(
                    "source patch track '{}' has overlapping incumbent material",
                    t.id
                ));
            }
        }
        extend_extent(&mut extents, m, k)?;
    }

    let mut slots = Vec::new();
    if lo > pic.start {
        slots.push(("left", pic.start, lo));
    }
    slots.push(("replacement", lo, hi));
    if hi < pic.end {
        slots.push(("right", hi, pic.end));
    }
    preflight_ids(p, slots.len() - 1, g.members.len())?;
    let mut pieces = Vec::new();
    let mut replacements: BTreeMap<String, Vec<Arc<Clip>>> = BTreeMap::new();
    for (i, (part, start, end)) in slots.iter().copied().enumerate() {
        let gid = if i == 0 {
            r.group_id.clone()
        } else {
            candidate.gen_id("avlink")
        };
        let mut group = g.clone();
        for (old, m) in g.members.iter().zip(&mut group.members) {
            let mut c = by[old.clip_id.as_str()].1.clone();
            if i != 0 {
                m.clip_id = candidate.gen_id("clip");
                c.name = None;
            }
            c.id = m.clip_id.clone();
            // Preserve authoritative residuals on both outside edges. A new
            // cut uses ticks, then projects *both endpoints* to the sound grid.
            m.start = if start == pic.start { old.start } else { start };
            m.end = if end == pic.end { old.end } else { end };
            if part == "replacement" {
                if m.picture {
                    m.asset_id = r.picture.asset_id.clone();
                    m.source_in = Clock::checked(k.delta(r.picture.source_in_frame)?)?;
                } else {
                    let a = &r.sound[&old.clip_id];
                    m.asset_id = a.asset_id.clone();
                    m.source_in = Clock::checked(
                        a.source_in_sample
                            .checked_mul(k.sample)
                            .ok_or("source sample overflow")?,
                    )?;
                }
            } else if part == "right" {
                let d = if old.picture {
                    m.start - old.start
                } else {
                    (k.nearest_sample(m.start) - k.nearest_sample(old.start)) * k.sample
                };
                m.source_in = Clock::add(old.source_in, d)?;
            }
            c.source = Source::Media {
                asset: m.asset_id.clone(),
            };
            (c.start, c.duration, c.in_point) = m.projected(k)?;
            media_check(p, &c, m, k)?;
            extend_extent(&mut extents, m, k)?;
            replacements
                .entry(old.clip_id.clone())
                .or_default()
                .push(Arc::new(c));
        }
        pieces.push(json!({"kind":part,"group_id":gid,"group":group,"record_in_frame":start/k.frame,"record_out_frame":end/k.frame}));
        candidate.editorial.av_links.insert(gid, group);
    }
    let channels = check_sources(p, &extents, k)?;
    for m in &g.members[1..] {
        if channels[&m.asset_id] != channels[&r.sound[&m.clip_id].asset_id] {
            return Err(
                "source patch microphone channel count changes; conform the source first".into(),
            );
        }
    }
    for t in &mut candidate.tracks {
        if !g.members.iter().any(|m| m.track_id == t.id) {
            continue;
        }
        // Preserve stacking order. Splice exactly at the old clip's slot.
        for i in (0..t.clips.len()).rev() {
            if let Some(pieces) = replacements.remove(&t.clips[i].id) {
                t.clips.splice(i..=i, pieces);
            }
        }
    }
    if !replacements.is_empty() {
        return Err("source patch lost a target track during planning".into());
    }
    validate(&candidate)?;
    crate::guard::check_project(&candidate, crate::guard::limits())?;
    for (id, _) in extents.keys() {
        crate::guard::check();
        crate::media_pins::verify_asset(p, id)?;
    }
    Ok(Built {
        project: candidate,
        pieces,
        h,
    })
}
fn run(s: &mut Session, a: &Value, apply: bool) -> Result<Value, String> {
    let r = request(a, apply)?;
    let expected = if apply {
        Some(str_arg(a, "expected_plan_sha256")?)
    } else {
        None
    };
    let k = Clock::from_fps(s.project.fps)?;
    let b = build(&s.project, &r, k, expected)?;
    if apply {
        s.project = b.project;
        s.cache = crate::render::Cache::new();
        s.fcache.clear();
        s.audio_decode_cache.clear();
    }
    Ok(
        json!({"admissible":true,"applied":apply,"plan_sha256":b.h,"pieces":b.pieces,"rate_num":k.num,"rate_den":k.den,"ticks_per_second":k.hz,"audio_sample_rate":48000}),
    )
}
pub(super) fn commands() -> Vec<Command> {
    let names = [
        "group_id",
        "record_in_frame",
        "record_out_frame",
        "picture",
        "sound",
    ];
    let fields = || {
        vec![
            (
                "group_id",
                s("one existing top-level dual-system linked shot"),
            ),
            ("record_in_frame", json!({"type":"integer","minimum":0})),
            (
                "record_out_frame",
                json!({"type":"integer","minimum":1,"description":"exclusive destination frame"}),
            ),
            (
                "picture",
                json!({"type":"object","properties":{"asset_id":{"type":"string"},"source_in_frame":{"type":"integer","minimum":0}},"required":["asset_id","source_in_frame"],"additionalProperties":false}),
            ),
            (
                "sound",
                json!({"type":"object","minProperties":1,"maxProperties":16,"additionalProperties":{"type":"object","properties":{"asset_id":{"type":"string"},"source_in_sample":{"type":"integer","minimum":0}},"required":["asset_id","source_in_sample"],"additionalProperties":false},"description":"map each existing microphone clip ID to a pinned PCM original and exact source-in sample"}),
            ),
        ]
    };
    let mut apply_fields = fields();
    apply_fields.push(("expected_plan_sha256", s("reviewed plan digest")));
    let mut apply_names = names.to_vec();
    apply_names.push("expected_plan_sha256");
    vec![
        Command{name:"plan_linked_source_patch",description:"Preview an exact source overwrite inside one linked picture-and-sound shot. Validates pinned original pictures and PCM clocks, preserves both outside pieces, and reports new group identities without editing.",mutates:false,schema:obj(fields(),&names),run:|s,a|run(s,a,false)},
        Command{name:"apply_linked_source_patch",description:"Apply a reviewed source-window overwrite to one linked A/V shot as one undo step. Keeps exact picture frames and microphone samples outside the half-open destination; requires matching pins, native clocks and plan digest.",mutates:true,schema:obj(apply_fields,&apply_names),run:|s,a|run(s,a,true)},
    ]
}
