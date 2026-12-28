//! Joint, offline managed reel surgery for the mixed-track range extract.
//! Build the final composition in a private candidate. Do not dispatch razor,
//! move or delete commands (those would see a transient and unsafe layout).
use super::multicam_range as mc;
use super::multicam_relocate as reloc;
use super::multicam_split::{Projection, side};
use super::*;
use crate::model::Track;
use std::{collections::BTreeSet, sync::Arc};

const MAX_ROWS: usize = 8192;

#[derive(Default)]
pub(super) struct ResultParts {
    pub(super) rows: Vec<Value>,
    pub(super) overlaps: Vec<Value>,
    pub(super) added_tracks: BTreeSet<String>,
    pub(super) removed_clips: Vec<String>,
    extents: mc::VerifiedExtents,
}
impl ResultParts {
    pub(super) fn verify_originals(
        &self,
        p: &Project,
        k: Clock,
        ordinary_assets: &BTreeSet<String>,
        ordinary_extents: &BTreeMap<source_patch::ProofKey, i64>,
    ) -> Result<(), String> {
        // One bounded private proof for the complete mixed selected source
        // inventory, not independently captured managed vs ordinary proofs
        // that could observe different content at an overlapping source.
        if ordinary_assets.len() > 64 || ordinary_extents.len() > 64 {
            return Err("managed extract exceeds 64 verified ordinary original/role inputs".into());
        }
        let mut packet = self.extents.packet.clone();
        for (key, end) in ordinary_extents {
            let e = packet.entry(key.clone()).or_default();
            *e = (*e).max(*end);
        }
        let ids = ordinary_assets
            .iter()
            .cloned()
            .chain(packet.keys().map(|(id, _)| id.clone()))
            .chain(self.extents.native.keys().cloned())
            .collect::<BTreeSet<_>>();
        if ids.len() > 128 || packet.len() + self.extents.native.len() > 256 {
            return Err(
                "managed extract exceeds bounded combined verified source inventory".into(),
            );
        }
        revision_merge::sealed_sources::BoundOriginals::capture_with_native(
            p,
            &ids,
            &packet,
            &self.extents.native,
            k,
        )?
        .verify_live(p)
    }
}
fn union(to: &mut mc::VerifiedExtents, from: mc::VerifiedExtents) -> Result<(), String> {
    for (key, end) in from.packet {
        let e = to.packet.entry(key).or_default();
        *e = (*e).max(end);
    }
    for (asset, e) in from.native {
        revision_merge::sealed_sources::add_native(&mut to.native, asset, e)?;
    }
    Ok(())
}

fn moved_projection(q: &mut Projection, k: Clock, delta: i64) -> Result<(), String> {
    if delta == 0 {
        return Ok(());
    }
    q.recipe.start = reloc::checked_shift(k, q.recipe.start, k.frame, delta)?;
    for (i, a) in q.recipe.angles.iter_mut().enumerate() {
        *a = reloc::translate(
            k,
            a,
            if i < q.recipe.audio_angle {
                k.frame
            } else {
                k.sample
            },
            delta,
        )
        .map_err(|e| format!("managed extract retained camera/recorder availability: {e}"))?;
    }
    let np = q.clips.len() - mc::audio_keys(&q.recipe)?.len();
    for (i, c) in q.clips.iter_mut().enumerate() {
        *c = Arc::new(reloc::translate(
            k,
            c,
            if i < np { k.frame } else { k.sample },
            delta,
        )?);
    }
    q.seal()
}

fn track_slot(p: &Project, id: &str) -> Result<usize, String> {
    p.tracks
        .iter()
        .position(|t| t.id == id)
        .ok_or_else(|| format!("missing managed track '{id}'"))
}

fn report(
    p: &Project,
    gid: &str,
    k: Clock,
    original_frames: (i64, i64),
    delta_frames: i64,
) -> Result<Value, String> {
    let mc::Existing {
        g,
        start,
        end,
        index,
        old,
        audio,
        ..
    } = mc::inspect_committed(p, gid, k)?;
    let mut cameras = vec![];
    for (angle, c) in g.angles[..g.audio_angle].iter().enumerate() {
        cameras.push(json!({"angle":angle,"recipe_clip_id":c.id,"record_in_frame":mc::af(k,c.start)?,
            "record_out_frame":mc::af(k,c.start+c.duration)?,"source_in_frame":mc::af(k,c.in_point)?}));
    }
    let mut pictures = vec![];
    for o in old.values() {
        pictures.push(
            json!({"angle":o.angle,"clip_id":o.id,"record_in_frame":o.start,
            "record_out_frame":o.end,"source_in_frame":mc::af(k,o.c.in_point)?}),
        );
    }
    let mut sound = vec![];
    for (key, c) in &audio {
        let cert = c
            .audio
            .native_pcm_clock
            .as_ref()
            .ok_or("managed extract lost recorder certificate")?;
        let first =
            crate::audio::native_pcm::samples(c.in_point, cert.rate).map_err(|e| e.to_string())?;
        let count =
            crate::audio::native_pcm::samples(c.duration, cert.rate).map_err(|e| e.to_string())?;
        sound.push(json!({"key":key,"clip_id":c.id,"source_rate_hz":cert.rate,
            "record_in_sample":k.admit(c.start,k.sample)?/k.sample,
            "record_out_sample":k.admit(c.start+c.duration,k.sample)?/k.sample,
            "native_source_in_sample":first,"native_source_out_sample":first.checked_add(count).ok_or("managed extract native source overflow")?}));
    }
    Ok(
        json!({"multicam_id":gid,"track_id":p.tracks[index].id,"old_retained_record_in_frame":original_frames.0,
        "old_retained_record_out_frame":original_frames.1,"record_in_frame":start,"record_out_frame":end,
        "delta_frames":delta_frames,"camera_availability":cameras,"picture_segments":pictures,"fixed_audio_clips":sound}),
    )
}

pub(super) fn splice(
    p: &Project,
    candidate: &mut Project,
    k: Clock,
    lo: i64,
    hi: i64,
    selected: &BTreeSet<String>,
    allowed: &BTreeSet<String>,
) -> Result<ResultParts, String> {
    let delta_frames = lo - hi;
    let delta = k.delta(delta_frames)?;
    if delta % k.sample != 0 {
        return Err("managed extract requires the exact common frame/sample lattice".into());
    }
    transform(p, candidate, k, selected, allowed, |start, end| {
        let mut pieces = vec![];
        if start < lo {
            pieces.push((start, end.min(lo), 0));
        }
        if end > hi {
            pieces.push((start.max(hi), end, delta));
        }
        Ok(pieces)
    })
}

/// Shared exact managed interval projection. The mapping is in original
/// source frame order and never observes transient placements.
pub(super) fn transform(
    p: &Project,
    candidate: &mut Project,
    k: Clock,
    selected: &BTreeSet<String>,
    allowed: &BTreeSet<String>,
    map: impl Fn(i64, i64) -> Result<Vec<(i64, i64, i64)>, String>,
) -> Result<ResultParts, String> {
    transform_with_copies(p, candidate, k, selected, allowed, map, |_, _| Ok(vec![]))
}

/// The existing-owner mapping remains disjoint. Donor intersections are
/// explicitly separate and always receive a fresh owner and every fresh
/// hidden/live identity, even when they precisely cover a whole reel.
pub(super) fn transform_with_copies(
    p: &Project,
    candidate: &mut Project,
    k: Clock,
    selected: &BTreeSet<String>,
    allowed: &BTreeSet<String>,
    map: impl Fn(i64, i64) -> Result<Vec<(i64, i64, i64)>, String>,
    copies: impl Fn(i64, i64) -> Result<Vec<(i64, i64, i64)>, String>,
) -> Result<ResultParts, String> {
    if !p.hooks.is_empty() || p.surround_mix.is_some() || p.master_speech_level != 0. {
        return Err("managed extract refuses live hooks and master/surround processing".into());
    }
    crate::media_pins::validate(p)?;
    let mut result = ResultParts::default();
    let mut used = mc::reserve_ids(p)?;
    used.extend(mc::reserve_ids(candidate)?);
    let mut affected_reels = vec![];
    let mut material_count = 0usize;
    let mut discovered = BTreeSet::new();
    let mut projected_count = 0usize;
    // Iterate in original track order, not heap/ID order. New right groups
    // always occupy the immediately adjacent layer slot of their old owner.
    for track in &p.tracks {
        crate::guard::check();
        if !selected.contains(&track.id) {
            continue;
        }
        let Some((gid, g)) = p
            .editorial
            .multicams
            .iter()
            .find(|(_, x)| x.track_id == track.id)
        else {
            continue;
        };
        let a = mc::af(k, g.start)?;
        let b = mc::af(k, g.start + g.duration)?;
        let pieces = map(a, b)?;
        let donor = copies(a, b)?;
        if pieces == [(a, b, 0)] && donor.is_empty() {
            continue;
        }
        if pieces.is_empty() && !donor.is_empty() {
            return Err("managed copy must retain the original owner".into());
        }
        for spans in [&pieces, &donor] {
            let mut prior = a;
            for &(start, end, delta) in spans {
                if start < prior
                    || end <= start
                    || end > b
                    || delta % k.frame != 0
                    || delta % k.sample != 0
                {
                    return Err("managed transformation needs ordered disjoint source pieces and common-lattice shifts".into());
                }
                prior = end;
            }
        }
        let retained_count = pieces.len();
        let mc::Existing {
            g,
            start,
            end,
            index: _,
            old,
            audio,
            extents,
        } = mc::inspect_committed(p, gid, k)?;
        if track.locked
            || g.native_audio_angles.is_empty()
            || audio
                .iter()
                .any(|(_, c)| c.audio.native_pcm_clock.is_none())
        {
            return Err("managed extract needs unlocked reviewed native WAVE reels".into());
        }
        material_count = material_count
            .checked_add(track.clips.len() + g.angles.len())
            .ok_or("managed extract material count overflow")?;
        if material_count > MAX_ROWS
            || p.track_mix.contains_key(&track.id)
            || p.editorial
                .captions
                .values()
                .any(|c| c.track_id == track.id)
            || p.editorial
                .group_origins
                .values()
                .any(|o| o.track_id == track.id)
        {
            return Err(
                "managed extract refuses managed track mixer/caption/ungroup state or excess clips"
                    .into(),
            );
        }
        mc::audit_clips(
            p,
            gid,
            &track.clips.iter().map(Arc::as_ref).collect::<Vec<_>>(),
            candidate,
        )?;
        union(&mut result.extents, extents)?;
        let ix = track_slot(candidate, &track.id)?;
        // Cases: wholly removed; one retained edge; or two independently
        // editable halves. Keep group/track identity with the sole survivor
        // or the left one. A wholly removed group leaves an empty track.
        let mut rows = vec![];
        let mut survivors = BTreeSet::new();
        candidate.editorial.multicams.remove(gid);
        if pieces.is_empty() {
            candidate.tracks[ix].clips.clear();
        }
        for (n, (a, b, shift)) in pieces.into_iter().chain(donor).enumerate() {
            crate::guard::check();
            let is_copy = n >= retained_count;
            if a >= b {
                return Err("managed extract retained empty reel".into());
            }
            let (ng, nt) = if n == 0 {
                (gid.clone(), track.id.clone())
            } else {
                let x = multicam_assembly::id(candidate, &mut used, "multicam")?;
                let y = multicam_assembly::id(candidate, &mut used, "track")?;
                if p.track_mix.contains_key(&y)
                    || p.editorial.captions.values().any(|c| c.track_id == y)
                    || p.editorial.group_origins.values().any(|o| o.track_id == y)
                {
                    return Err(
                        "managed extract new track identity collides with track-level state".into(),
                    );
                }
                result.added_tracks.insert(y.clone());
                (x, y)
            };
            let mut proj = if (a, b) == (start, end) && !is_copy {
                // Pure downstream translation preserves the exact stored
                // source settings, switch offsets, durations and IDs.
                let mut q = Projection::new(g.clone(), a);
                q.clips = track.clips.clone();
                q
            } else {
                let mut recipe = side(g, k, a, b)?;
                recipe.track_id = nt.clone();
                if n != 0 {
                    for c in &mut recipe.angles {
                        c.id = mc::allocate(candidate, &mut used)?;
                    }
                }
                let mut q = Projection::new(recipe, a);
                for o in old.values().filter(|x| x.start < b && x.end > a) {
                    let id = if is_copy || survivors.contains(&o.id) {
                        mc::allocate(candidate, &mut used)?
                    } else {
                        o.id.clone()
                    };
                    q.picture_with_copy(
                        p,
                        k,
                        o,
                        o.start.max(a),
                        o.end.min(b),
                        id,
                        n == 0 && a == start,
                        is_copy,
                    )?;
                }
                let (orig_a, _) = mc::audio_bounds(k, start, end)?;
                let (aa, bb) = mc::audio_bounds(k, a, b)?;
                for ((key, c), (_, angle)) in audio.iter().zip(mc::audio_keys(g)?) {
                    let rate = c
                        .audio
                        .native_pcm_clock
                        .as_ref()
                        .ok_or("missing recorder clock")?
                        .rate;
                    let origin = crate::audio::native_pcm::samples(c.in_point, rate)
                        .map_err(|e| e.to_string())?;
                    let advance = u64::try_from((aa - orig_a) / k.sample)
                        .map_err(|_| "negative recorder advance")?
                        .checked_mul(u64::from(rate) / 48000)
                        .ok_or("managed recorder advance overflow")?;
                    let source = origin
                        .checked_add(advance)
                        .ok_or("managed recorder source overflow")?;
                    let id = if n == 0 {
                        c.id.clone()
                    } else {
                        mc::allocate(candidate, &mut used)?
                    };
                    q.recorder(k, c, angle, key, id, aa, bb, source, rate)?;
                }
                q.seal()?;
                q
            };
            projected_count = projected_count
                .checked_add(proj.clips.len() + proj.recipe.angles.len())
                .ok_or("managed projection count overflow")?;
            if projected_count > MAX_ROWS {
                return Err("managed projection exceeds bounded piece count".into());
            }
            moved_projection(&mut proj, k, shift)?;
            let (fa, fb) = (a + shift / k.frame, b + shift / k.frame);
            let (aa, bb) = mc::audio_bounds(k, a, b)?;
            let (na, nb) = mc::audio_bounds(k, fa, fb)?;
            if (na - aa, nb - bb) != (shift, shift) {
                return Err("managed extract exact record sample phase disagreement".into());
            }
            for c in &proj.clips {
                if !survivors.insert(c.id.clone()) {
                    return Err("managed extract duplicate surviving clip identity".into());
                }
            }
            if n == 0 {
                candidate.tracks[ix].clips = proj.clips;
            } else {
                let mut t: Track = track.clone();
                t.id = nt.clone();
                t.name = ng.clone();
                t.clips = proj.clips;
                candidate.tracks.insert(ix + n, t);
            }
            candidate
                .editorial
                .multicams
                .insert(ng.clone(), proj.recipe);
            let checked = mc::inspect_committed(candidate, &ng, k)?;
            if (checked.start, checked.end) != (fa, fb) {
                return Err("managed extract produced incorrect final reel record geometry".into());
            }
            for (i, cam) in checked.g.angles[..g.audio_angle].iter().enumerate() {
                let original = &g.angles[i];
                if mc::af(k, cam.start)? != mc::af(k, original.start)? + shift / k.frame
                    || mc::af(k, cam.start + cam.duration)?
                        != mc::af(k, original.start + original.duration)? + shift / k.frame
                    || cam.in_point.to_bits() != original.in_point.to_bits()
                    || cam.duration.to_bits() != original.duration.to_bits()
                {
                    return Err(
                        "managed extract would truncate or alter retained camera availability"
                            .into(),
                    );
                }
            }
            let mut piece_report = report(candidate, &ng, k, (a, b), shift / k.frame)?;
            if is_copy {
                piece_report["donor_copy"] = json!(true);
            }
            rows.push(piece_report);
            affected_reels.push(ng);
        }
        result.removed_clips.extend(
            track
                .clips
                .iter()
                .filter(|c| !survivors.contains(&c.id))
                .map(|c| c.id.clone()),
        );
        result.rows.push(
            json!({"old_multicam_id":gid,"track_id":track.id,"old_record_in_frame":start,
            "old_record_out_frame":end,"surviving_reels":rows}),
        );
        if result.rows.len() > 128 {
            return Err("managed extract reel limit exceeded".into());
        }
    }
    // The FINAL arrangement alone determines review. All simultaneous
    // selected reel translations now have their real final clock intervals.
    for gid in affected_reels {
        crate::guard::check();
        let g = &candidate.editorial.multicams[&gid];
        let (a, b) = (mc::af(k, g.start)?, mc::af(k, g.start + g.duration)?);
        let (aa, bb) = mc::audio_bounds(k, a, b)?;
        let (rows, tracks) = reloc::inspect_collision_inventory(
            candidate,
            track_slot(candidate, &g.track_id)?,
            k,
            a,
            b,
            aa / k.sample,
            bb / k.sample,
        )?;
        discovered.extend(tracks);
        for row in rows {
            if result.overlaps.len() >= MAX_ROWS {
                return Err("managed extract overlap review bound exceeded".into());
            }
            result
                .overlaps
                .push(json!({"multicam_id":gid,"overlap":row}));
        }
    }
    if &discovered != allowed {
        return Err(format!(
            "managed extract ordinary overlap authorization must exactly match final track IDs {:?}",
            discovered
        ));
    }
    Ok(result)
}
