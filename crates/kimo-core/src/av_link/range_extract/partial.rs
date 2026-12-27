//! Boundary partitioning for the explicit split-mode range extract. Construct
//! only retained exterior pieces (no temporary deleted clips or IDs). The
//! original slot is audited by the parent before replacements become live.
use super::*;
use std::sync::Arc;

const MAX_VERIFIED_ASSETS: usize = 64;

pub(super) fn crosses(a: i64, b: i64, lo: i64, hi: i64) -> bool {
    (a < lo && lo < b) || (a < hi && hi < b)
}

/// Compare the actual occupied half-open lattice on each member, rather than
/// classifying a fractional tick roundoff as an orphan audible sample. Keep the
/// authority itself in original ticks; only the cut-through predicate projects.
pub(super) fn member_range(m: &Member, k: Clock, lo: i64, hi: i64) -> (i64, i64, i64, i64) {
    if m.picture {
        (m.start, m.end, lo, hi)
    } else {
        (
            k.nearest_sample(m.start),
            k.nearest_sample(m.end),
            k.nearest_sample(lo),
            k.nearest_sample(hi),
        )
    }
}
pub(super) fn member_crosses(m: &Member, k: Clock, lo: i64, hi: i64) -> bool {
    let (a, b, l, r) = member_range(m, k, lo, hi);
    crosses(a, b, l, r)
}

pub(super) fn preflight(p: &Project, k: Clock, lo: i64, hi: i64) -> Result<(), String> {
    // A nonintegral displacement can move a downstream microphone by a
    // different native sample count from its picture. Never interpolate or
    // arbitrarily drop a sample to make such a request look successful.
    if (hi - lo) % k.sample != 0 {
        return Err("split extract requires an integral 48 kHz sample displacement; choose a sample-integral frame interval".into());
    }
    if !p.hooks.is_empty()
        || p.tracks.iter().flat_map(|t| &t.clips).any(|c| {
            c.tags.iter().any(|t| t.starts_with("blur_fill:"))
                || c.effects
                    .iter()
                    .any(|e| e.strings.get("fill").is_some_and(|v| v == "1"))
        })
    {
        return Err(
            "split extract cannot infer opaque hook or automatic blur-fill dependencies".into(),
        );
    }
    Ok(())
}

pub(super) fn static_cut(p: &Project, c: &Clip) -> Result<(), String> {
    source_patch::static_appearance(p, c)?;
    // The new identity may represent only part of the old clip, so a manual
    // caption or stored ungroup anchor cannot simply retain its old ID.
    if c.speed != 1.
        || c.retimed()
        || !matches!(c.time_mode, TimeMode::Normal)
        || c.audio.reverse
        || c.audio.lead != 0.
        || c.audio.tail != 0.
        || c.audio.fade_in_offset != 0.
        || c.audio.fade_out_offset != 0.
        || c.transition_in.is_some()
        || c.parent.is_some()
        || !crate::model::clip_refs(c).is_empty()
        || p.editorial
            .captions
            .values()
            .any(|g| g.clips.contains(&c.id))
        || p.editorial
            .group_origins
            .iter()
            .any(|(id, g)| id == &c.id || g.before.iter().any(|(a, b)| a == &c.id || b == &c.id))
    {
        return Err(format!(
            "split extract needs a source-local static unity-rate clip '{}'; remove live bindings, caption/ungroup anchors or temporal processing first",
            c.id
        ));
    }
    Ok(())
}

fn geometry(m: &Member, k: Clock) -> Result<Move, String> {
    let (start, duration, source_in) = m.projected(k)?;
    Ok(Move {
        start,
        duration: Some(duration),
        source_in: Some(source_in),
    })
}

fn row(old: &Member, new: &Member, k: Clock, gid: Option<&str>, side: &str) -> Value {
    json!({
        "clip_id":new.clip_id, "original_clip_id":old.clip_id, "track_id":old.track_id,
        "group_id":gid, "action":if side == "left" {"retain_left"} else {"retain_right_shift"},
        "picture":old.picture, "old_start_tick":old.start, "old_end_tick":old.end,
        "source_in_tick":old.source_in,
        "new_start_tick":new.start,"new_end_tick":new.end,"new_source_in_tick":new.source_in,
        "old_start_sample":(!old.picture).then(||k.nearest_sample(old.start)),
        "old_end_sample":(!old.picture).then(||k.nearest_sample(old.end)),
        "new_start_sample":(!old.picture).then(||k.nearest_sample(new.start)),
        "new_end_sample":(!old.picture).then(||k.nearest_sample(new.end)),
        "new_source_in_sample":(!old.picture).then(||k.nearest_sample(new.source_in)),
    })
}

fn retained(old: &Member, k: Clock, lo: i64, hi: i64, left: bool) -> Result<Member, String> {
    let mut next = old.clone();
    if left {
        next.end = lo;
    } else {
        next.change("trim_head", hi - old.start, k)?;
        next.change("move", lo - hi, k)?;
    }
    next.projected(k)?;
    if !next.picture {
        let (a, b, origin) = (
            k.nearest_sample(old.start),
            k.nearest_sample(old.end),
            k.nearest_sample(old.source_in),
        );
        let (start, end, source) = (
            k.nearest_sample(next.start),
            k.nearest_sample(next.end),
            k.nearest_sample(next.source_in),
        );
        let (l, r) = (k.nearest_sample(lo), k.nearest_sample(hi));
        let expected = if left {
            (a, l, origin)
        } else {
            (l, b - (r - l), origin + (r - a))
        };
        if (start, end, source) != expected {
            return Err(format!(
                "split extract would change retained native sound on '{}'",
                old.clip_id
            ));
        }
    }
    Ok(next)
}

fn extra(
    changes: &mut Changes,
    c: &Clip,
    old: &Member,
    new: &Member,
    k: Clock,
    gid: Option<&str>,
) -> Result<(), String> {
    if changes.rows.len() + changes.extra.len() >= MAX_CHANGES {
        return Err("range extract exceeds bounded affected/created clip count".into());
    }
    let mut right = c.clone();
    // Keep the original selector on its surviving old identity. An actual
    // second piece receives a distinct native ID, not an ambiguous @name.
    right.id = new.clip_id.clone();
    right.name = None;
    (right.start, right.duration, right.in_point) = new.projected(k)?;
    if changes
        .extra
        .insert(old.clip_id.clone(), Arc::new(right))
        .is_some()
    {
        return Err("split extract attempted to duplicate an incumbent slot".into());
    }
    changes.split_rows.push(row(old, new, k, gid, "right"));
    Ok(())
}

fn push_retained(
    changes: &mut Changes,
    old: &Member,
    next: &Member,
    k: Clock,
    gid: Option<&str>,
    left: bool,
) -> Result<(), String> {
    let record = row(old, next, k, gid, if left { "left" } else { "right" });
    changes.push(&old.clip_id, Some(geometry(next, k)?), record.clone())?;
    changes.split_rows.push(record);
    Ok(())
}

fn media_extent(
    p: &Project,
    c: &Clip,
    m: &Member,
    k: Clock,
    changes: &mut Changes,
) -> Result<(), String> {
    media_check(p, c, m, k)?;
    changes.verified_assets.insert(m.asset_id.clone());
    source_patch::extend_extent(&mut changes.verified_extents, m, k)
}

pub(super) fn linked(
    p: &Project,
    id: &str,
    g: &Group,
    by: &Index<'_>,
    k: Clock,
    lo: i64,
    hi: i64,
    candidate: &mut Project,
    changes: &mut Changes,
) -> Result<(), String> {
    let pic = g.picture();
    let left = pic.start < lo && lo < pic.end;
    let right = pic.start < hi && hi < pic.end;
    if !(left || right)
        || g.members.iter().any(|m| {
            let (a, b, l, r) = member_range(m, k, lo, hi);
            (a < l && l < b) != left
                || (a < r && r < b) != right
                || (left && !right && b > r)
                || (right && !left && a < l)
        })
    {
        return Err(format!(
            "split extract crosses linked group '{id}' with mismatched J/L boundaries; both cut edges must cross the same complete member scope"
        ));
    }

    // Existing helper guards the exact generated group + member ID sequence,
    // including nested and historical identities and counter overflow.
    if left && right {
        source_patch::preflight_ids(candidate, 1, g.members.len())?;
    }
    let fresh = (left && right).then(|| candidate.gen_id("avlink"));
    let mut kept = g.clone();
    let mut created = fresh.as_ref().map(|_| g.clone());
    for (i, old) in g.members.iter().enumerate() {
        crate::guard::check();
        lock_and_check(p, by, old, k)?;
        let (_, c) = by[old.clip_id.as_str()];
        static_cut(p, c)?;
        media_extent(p, c, old, k, changes)?;
        let next = retained(old, k, lo, hi, left)?;
        media_extent(p, c, &next, k, changes)?;
        push_retained(changes, old, &next, k, Some(id), left)?;
        kept.members[i] = next;
        if let (Some(new_gid), Some(new_group)) = (&fresh, &mut created) {
            let mut next = retained(old, k, lo, hi, false)?;
            media_extent(p, c, &next, k, changes)?;
            next.clip_id = candidate.gen_id("clip");
            extra(changes, c, old, &next, k, Some(new_gid))?;
            new_group.members[i] = next;
        }
    }
    candidate.editorial.av_links.insert(id.to_owned(), kept);
    changes.modified_groups.push(id.to_owned());
    if let (Some(fresh), Some(created)) = (fresh, created) {
        candidate.editorial.av_links.insert(fresh.clone(), created);
        changes.created_groups.push(fresh);
    }
    Ok(())
}

pub(super) fn ordinary(
    p: &Project,
    t: &crate::model::Track,
    c: &Clip,
    picture: bool,
    k: Clock,
    a: i64,
    b: i64,
    lo: i64,
    hi: i64,
    candidate: &mut Project,
    changes: &mut Changes,
) -> Result<(), String> {
    static_cut(p, c)?;
    let media = match &c.source {
        Source::Media { asset } => Some(asset.as_str()),
        Source::Solid { .. } | Source::Gradient { .. } | Source::Shape { .. } if picture => None,
        _ => {
            return Err(format!(
                "split extract cannot cut source '{}' with nonlocal or unverifiable appearance; print native media first",
                c.id
            ));
        }
    };
    if picture && media.is_some() && !c.audio.mute {
        return Err(format!(
            "split extract requires explicitly muted picture '{}'; separate native sound to its own track",
            c.id
        ));
    }
    if !picture
        && occupancy::audio(p, c, false)?
            .is_some_and(|actual| actual != (a / k.sample, b / k.sample))
    {
        return Err(format!(
            "ordinary '{}' native audible sample extent disagrees with its declared cut range",
            c.id
        ));
    }
    let ip = k.admit(c.in_point, if picture { k.frame } else { k.sample })?;
    let old = Member {
        clip_id: c.id.clone(),
        track_id: t.id.clone(),
        asset_id: media.unwrap_or("").to_owned(),
        picture,
        start: a,
        end: b,
        source_in: ip,
    };
    let left = a < lo && lo < b;
    let right = a < hi && hi < b;
    if !(left || right) {
        return Err("invalid ordinary split scope".into());
    }
    if media.is_some() {
        media_extent(p, c, &old, k, changes)?;
    }
    let next = retained(&old, k, lo, hi, left)?;
    if media.is_some() {
        media_extent(p, c, &next, k, changes)?;
    }
    push_retained(changes, &old, &next, k, None, left)?;
    if left && right {
        source_patch::preflight_clip_id(candidate)?;
        let mut next = retained(&old, k, lo, hi, false)?;
        if media.is_some() {
            media_extent(p, c, &next, k, changes)?;
        }
        next.clip_id = candidate.gen_id("clip");
        extra(changes, c, &old, &next, k, None)?;
    }
    Ok(())
}

pub(super) fn verify_sources(p: &Project, k: Clock, changes: &Changes) -> Result<(), String> {
    if changes.verified_assets.len() > MAX_VERIFIED_ASSETS
        || changes.verified_extents.len() > MAX_VERIFIED_ASSETS
    {
        return Err(
            "split extract exceeds 64 verified original/role inputs; divide the edit".into(),
        );
    }
    for id in &changes.verified_assets {
        crate::guard::check();
        if !p.editorial.pinned_media.contains_key(id) {
            return Err(format!(
                "split extract requires a reviewed full original pin for '{id}'; run pin_original_media first"
            ));
        }
        crate::media_pins::verify_asset(p, id)?;
    }
    // Native decoded frame/sample handles for the cut-through material,
    // then a fresh full verification of every affected original.
    source_patch::check_sources(p, &changes.verified_extents, k)?;
    for id in &changes.verified_assets {
        crate::guard::check();
        crate::media_pins::verify_asset(p, id)?;
    }
    Ok(())
}
