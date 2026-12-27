//! Reviewed multi-group linked shot overwrite. Exterior clip/group IDs and
//! source windows survive on their existing tracks and stacking positions.
use super::*;
use std::{
    collections::{BTreeMap, HashSet},
    sync::Arc,
};
const MAX_GROUPS: usize = 64;
const MAX_ORIGINAL_ROLES: usize = 64;
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Picture {
    asset_id: String,
    source_in_frame: i64,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Sound {
    asset_id: String,
    source_in_sample: i64,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    group_ids: Vec<String>,
    template_group_id: String,
    record_in_frame: i64,
    record_out_frame: i64,
    picture: Picture,
    // A recorder assignment belongs to its destination track; clip IDs differ
    // between successive incumbent shots, even on the same microphone track.
    sound_by_track: BTreeMap<String, Sound>,
}
fn request(a: &Value, apply: bool) -> Result<Request, String> {
    let mut v = a.clone();
    if apply {
        v.as_object_mut()
            .ok_or("source range overwrite requires an object")?
            .remove("expected_plan_sha256");
    }
    let r: Request = serde_json::from_value(v)
        .map_err(|e| format!("invalid linked source range overwrite: {e}"))?;
    if !(2..=MAX_GROUPS).contains(&r.group_ids.len())
        || r.group_ids.iter().collect::<HashSet<_>>().len() != r.group_ids.len()
        || !r.group_ids.contains(&r.template_group_id)
        || r.record_in_frame < 0
        || r.record_out_frame <= r.record_in_frame
        || r.picture.source_in_frame < 0
        || !(1..=16).contains(&r.sound_by_track.len())
        || r.sound_by_track.values().any(|m| m.source_in_sample < 0)
    {
        return Err("choose 2..64 distinct ordered groups, an explicit template group, a nonempty half-open record range and exact nonnegative source coordinates for every track".into());
    }
    Ok(r)
}
fn by_track<'a>(g: &'a Group, track: &str) -> Result<&'a Member, String> {
    g.members
        .iter()
        .find(|m| m.track_id == track)
        .ok_or("incomplete linked recorder track scope".into())
}
fn static_scope(
    p: &Project,
    old: &[&Group],
    by: &Index<'_>,
    k: Clock,
    ext: &mut BTreeMap<source_patch::ProofKey, i64>,
) -> Result<(), String> {
    let ids = old
        .iter()
        .flat_map(|g| &g.members)
        .map(|m| m.clip_id.as_str())
        .collect::<HashSet<_>>();
    if !p.hooks.is_empty()
        || p.editorial.group_origins.iter().any(|(id, g)| {
            ids.contains(id.as_str())
                || g.before
                    .iter()
                    .any(|(a, b)| ids.contains(a.as_str()) || ids.contains(b.as_str()))
        })
        || p.tracks.iter().flat_map(|t| &t.clips).any(|c| {
            c.tags.iter().any(|t| t.starts_with("blur_fill:"))
                || c.effects
                    .iter()
                    .any(|e| e.strings.get("fill").is_some_and(|s| s == "1"))
        })
    {
        return Err("source range overwrite refuses opaque hook, saved ungroup anchor or linked blur-fill state".into());
    }
    for g in old {
        for m in &g.members {
            crate::guard::check();
            lock_and_check(p, by, m, k)?;
            let (t, c) = by[m.clip_id.as_str()];
            source_patch::static_appearance(p, c)?;
            if !m.picture {
                // Fractional frame roll can carry up to one native sample of
                // projected edge residue. Accept that exact residue, not an
                // arbitrary J/L lead/tail or a guessed sound gap.
                if (k.nearest_sample(m.start) - k.nearest_sample(g.picture().start)).abs() > 1
                    || (k.nearest_sample(m.end) - k.nearest_sample(g.picture().end)).abs() > 1
                {
                    return Err("source range overwrite requires aligned microphone/picture edges (only one-sample fractional frame residue permitted)".into());
                }
            }
            let oc = occupancy::Occupied::member(m, k)?;
            for other in &t.clips {
                if ids.contains(other.id.as_str()) {
                    continue;
                }
                let o =
                    occupancy::Occupied::clip(p, other, sound_member(p, &other.id), !m.picture)?;
                if oc.picture_overlap(o) || oc.sound_overlap(o) {
                    return Err(format!("source range overwrite on '{}' overlaps unselected picture or audible material",t.id));
                }
            }
            source_patch::extend_extent(ext, m, k)?;
        }
    }
    Ok(())
}
fn assign(
    p: &Project,
    mut c: Clip,
    m: &Member,
    k: Clock,
    ext: &mut BTreeMap<source_patch::ProofKey, i64>,
) -> Result<Arc<Clip>, String> {
    c.id = m.clip_id.clone();
    c.source = Source::Media {
        asset: m.asset_id.clone(),
    };
    (c.start, c.duration, c.in_point) = m.projected(k)?;
    media_check(p, &c, m, k)?;
    source_patch::extend_extent(ext, m, k)?;
    Ok(Arc::new(c))
}
fn run(s: &mut Session, a: &Value, apply: bool) -> Result<Value, String> {
    let r = request(a, apply)?;
    let p = &s.project;
    validate(p)?;
    crate::sequence::validate_snapshot(p)?;
    crate::guard::check_project(p, crate::guard::limits())?;
    let h = crate::sequence::plan_state::digest(p, &r, b"kimo-linked-source-range-overwrite-v1")?;
    if apply && str_arg(a, "expected_plan_sha256")? != h {
        return Err("stale linked source range overwrite plan; preview again".into());
    }
    let k = Clock::from_fps(p.fps)?;
    let old = r
        .group_ids
        .iter()
        .map(|id| {
            p.editorial
                .av_links
                .get(id)
                .ok_or_else(|| format!("unknown linked group '{id}'"))
        })
        .collect::<Result<Vec<_>, _>>()?;
    let first = old[0];
    let last = old[old.len() - 1];
    let lo = Clock::checked(k.delta(r.record_in_frame)?)?;
    let hi = Clock::checked(k.delta(r.record_out_frame)?)?;
    if lo < first.picture().start
        || lo >= first.picture().end
        || hi <= last.picture().start
        || hi > last.picture().end
    {
        return Err("overwrite must cross every addressed group, with edges inside or at the exterior of the first and last shots".into());
    }
    let template = p
        .editorial
        .av_links
        .get(&r.template_group_id)
        .ok_or("missing overwrite template group")?;
    for pair in old.windows(2) {
        if !same_tracks(pair[0], pair[1]) || pair[0].picture().end != pair[1].picture().start {
            return Err("source range overwrite requires explicitly ordered contiguous picture cuts on identical picture/microphone track sets".into());
        }
        for m in &pair[0].members[1..] {
            if k.nearest_sample(m.end) != k.nearest_sample(by_track(pair[1], &m.track_id)?.start) {
                return Err("source range overwrite requires contiguous matching microphone sample cuts across every old shot boundary".into());
            }
        }
    }
    if r.sound_by_track.len() != template.members.len() - 1
        || template.members[1..]
            .iter()
            .any(|m| !r.sound_by_track.contains_key(&m.track_id))
    {
        return Err("source range overwrite requires exactly one reviewed sound assignment per microphone track".into());
    }
    let by = index(p)?;
    source_patch::preflight_ids(p, 1, template.members.len())?;
    let mut candidate = p.clone();
    range_extract::audit_member_scope(p, old.iter().flat_map(|g| &g.members), &mut candidate)?;
    let mut ext = BTreeMap::new();
    static_scope(p, &old, &by, k, &mut ext)?;
    let mut slots = old
        .iter()
        .flat_map(|g| &g.members)
        .map(|m| (m.clip_id.clone(), Vec::<Arc<Clip>>::new()))
        .collect::<BTreeMap<_, _>>();
    let mut retained = Vec::new();
    let mut survivors = Bin::new();
    // Original exterior IDs stay with their own original pieces, not with
    // the replacement or with another incumbent shot's controls.
    if lo > first.picture().start {
        let mut left = first.clone();
        for m in &mut left.members {
            m.end = lo;
            let c = by[m.clip_id.as_str()].1;
            slots
                .get_mut(&m.clip_id)
                .unwrap()
                .push(assign(p, c.clone(), m, k, &mut ext)?);
        }
        retained.push(json!({"side":"left","group_id":r.group_ids[0],"group":left}));
        survivors.insert(r.group_ids[0].clone(), left);
    }
    if hi < last.picture().end {
        let mut right = last.clone();
        for m in &mut right.members {
            m.change("trim_head", hi - m.start, k)?;
            let c = by[m.clip_id.as_str()].1;
            slots
                .get_mut(&m.clip_id)
                .unwrap()
                .push(assign(p, c.clone(), m, k, &mut ext)?);
        }
        let id = r.group_ids.last().unwrap();
        retained.push(json!({"side":"right","group_id":id,"group":right}));
        survivors.insert(id.clone(), right);
    }
    let new_id = candidate.gen_id("avlink");
    let mut replacement = template.clone();
    for (prior, m) in template.members.iter().zip(&mut replacement.members) {
        let mut c = by[prior.clip_id.as_str()].1.clone();
        c.name = None;
        m.clip_id = candidate.gen_id("clip");
        let f = by_track(first, &m.track_id)?;
        let l = by_track(last, &m.track_id)?;
        // If an outer edge is exactly at an incumbent boundary, preserve
        // that actual sound residue instead of resetting it to picture time.
        m.start = if lo == first.picture().start {
            f.start
        } else {
            lo
        };
        m.end = if hi == last.picture().end { l.end } else { hi };
        if m.picture {
            m.asset_id = r.picture.asset_id.clone();
            m.source_in = Clock::checked(k.delta(r.picture.source_in_frame)?)?;
        } else {
            let sound = &r.sound_by_track[&m.track_id];
            m.asset_id = sound.asset_id.clone();
            m.source_in = Clock::checked(
                sound
                    .source_in_sample
                    .checked_mul(k.sample)
                    .ok_or("source range sound sample overflow")?,
            )?;
        }
        // Insert the new piece at the first original cut slot on each track,
        // immediately after its left remainder if one exists. Right exterior
        // stays in its own original stacking slot even on non-time-sorted tracks.
        slots
            .get_mut(&f.clip_id)
            .unwrap()
            .push(assign(p, c, m, k, &mut ext)?);
    }
    if ext.len() > MAX_ORIGINAL_ROLES {
        return Err("source range overwrite exceeds 64 verified original/role inputs; divide the edit into bounded shots".into());
    }
    let channels = source_patch::check_sources(p, &ext, k)?;
    for g in &old {
        for m in &g.members[1..] {
            let new = by_track(&replacement, &m.track_id)?;
            if channels[&m.asset_id] != channels[&new.asset_id] {
                return Err(
                    "source range microphone channel count changes; conform recorder sources first"
                        .into(),
                );
            }
        }
    }
    let removed_ids = r
        .group_ids
        .iter()
        .filter(|id| !survivors.contains_key(*id))
        .cloned()
        .collect::<Vec<_>>();
    for id in &r.group_ids {
        candidate.editorial.av_links.remove(id);
    }
    for (id, g) in survivors {
        candidate.editorial.av_links.insert(id, g);
    }
    candidate
        .editorial
        .av_links
        .insert(new_id.clone(), replacement.clone());
    for t in &mut candidate.tracks {
        for i in (0..t.clips.len()).rev() {
            if let Some(new) = slots.remove(&t.clips[i].id) {
                t.clips.splice(i..=i, new);
            }
        }
    }
    if !slots.is_empty() {
        return Err("source range overwrite lost an incumbent track slot".into());
    }
    let gone = old
        .iter()
        .flat_map(|g| &g.members)
        .filter(|m| candidate.find_clip(&m.clip_id).is_none())
        .map(|m| m.clip_id.as_str())
        .collect::<HashSet<_>>();
    if candidate
        .dangling_refs()
        .iter()
        .any(|r| gone.contains(r.removed_id.as_str()))
    {
        return Err("source range overwrite would discard an external clip binding".into());
    }
    crate::sequence::reconcile(p, &mut candidate, "apply_linked_source_range_overwrite")?;
    crate::sequence::revisions::check_discarded_bindings(p, &candidate)?;
    let changed_tracks = template
        .members
        .iter()
        .map(|m| m.track_id.as_str())
        .collect::<HashSet<_>>();
    if p.tracks.len() != candidate.tracks.len()
        || p.tracks.iter().zip(&candidate.tracks).any(|(a, b)| {
            !changed_tracks.contains(a.id.as_str())
                && serde_json::to_vec(a).ok() != serde_json::to_vec(b).ok()
        })
    {
        return Err("source range overwrite would silently change an external track".into());
    }
    validate(&candidate)?;
    crate::guard::check_project(&candidate, crate::guard::limits())?;
    for (id, _) in ext.keys() {
        crate::guard::check();
        crate::media_pins::verify_asset(p, id)?;
    }
    let response = json!({"admissible":true,"applied":apply,"plan_sha256":h,"record_in_frame":r.record_in_frame,"record_out_frame":r.record_out_frame,
        "rate_num":k.num,"rate_den":k.den,"ticks_per_second":k.hz,"audio_sample_rate":48000,
        "template_group_id":r.template_group_id,"removed_group_ids":removed_ids,"retained_exterior_groups":retained,
        "replacement_group_id":new_id,"replacement":replacement,
        "other_tracks_unchanged":true,"marker_policy":"preserve","exterior_ids_preserved":true});
    if apply {
        s.project = candidate;
        s.cache = crate::render::Cache::new();
        s.fcache.clear();
        s.audio_decode_cache.clear();
    }
    Ok(response)
}
pub(super) fn commands() -> Vec<Command> {
    let names = [
        "group_ids",
        "template_group_id",
        "record_in_frame",
        "record_out_frame",
        "picture",
        "sound_by_track",
    ];
    let fields = || {
        vec![
        ("group_ids",json!({"type":"array","minItems":2,"maxItems":64,"items":{"type":"string"},"description":"explicit complete groups in chronological order"})),
        ("template_group_id",s("one addressed group whose static appearance and audio controls are copied to the new shot")),
        ("record_in_frame",json!({"type":"integer","minimum":0})),
        ("record_out_frame",json!({"type":"integer","minimum":1,"description":"exclusive end"})),
        ("picture",json!({"type":"object","properties":{"asset_id":{"type":"string"},"source_in_frame":{"type":"integer","minimum":0}},"required":["asset_id","source_in_frame"],"additionalProperties":false})),
        ("sound_by_track",json!({"type":"object","minProperties":1,"maxProperties":16,"additionalProperties":{"type":"object","properties":{"asset_id":{"type":"string"},"source_in_sample":{"type":"integer","minimum":0}},"required":["asset_id","source_in_sample"],"additionalProperties":false}})),
    ]
    };
    let mut args = fields();
    args.push((
        "expected_plan_sha256",
        s("reviewed complete overwrite digest"),
    ));
    let mut req = names.to_vec();
    req.push("expected_plan_sha256");
    vec![
        Command{name:"plan_linked_source_range_overwrite",description:"Preview an exact picture and microphone overwrite across contiguous linked shots. Checks complete pinned native source clocks and previews retained exterior groups and new replacement identities.",mutates:false,schema:obj(fields(),&names),run:|s,a|run(s,a,false)},
        Command{name:"apply_linked_source_range_overwrite",description:"Apply a reviewed multi-shot linked overwrite as one atomic edit. Preserves exterior source windows and identities, fixed downstream edits and other tracks; every replacement picture and microphone source is explicit.",mutates:true,schema:obj(args,&req),run:|s,a|run(s,a,true)},
    ]
}
