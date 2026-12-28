//! Reviewed online replacement of exactly one managed camera source version.
//! The anchor belongs to the camera's entire absolute availability, not to
//! the currently selected timeline piece or to the resized group's start.
use super::multicam_range as mc;
use super::*;
use std::{collections::BTreeSet, sync::Arc};

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    multicam_id: String,
    camera_recipe_clip_id: String,
    replacement_asset_id: String,
    replacement_source_in_frame: i64,
}
fn bytes<T: Serialize>(x: &T) -> Result<Vec<u8>, String> {
    serde_json::to_vec(x).map_err(|e| e.to_string())
}
fn run(s: &mut Session, args: &Value, apply: bool) -> Result<Value, String> {
    let mut input = args.clone();
    if apply {
        input
            .as_object_mut()
            .ok_or("camera replacement needs object")?
            .remove("expected_plan_sha256");
    }
    let r: Request = serde_json::from_value(input)
        .map_err(|e| format!("invalid multicam camera replacement: {e}"))?;
    if r.multicam_id.is_empty()
        || r.camera_recipe_clip_id.is_empty()
        || r.replacement_asset_id.is_empty()
        || r.replacement_source_in_frame < 0
    {
        return Err("camera replacement requires explicit group, camera recipe identity, pinned source version and nonnegative native frame anchor".into());
    }
    let p = &s.project;
    validate(p)?;
    crate::media_pins::validate(p)?;
    crate::sequence::validate_snapshot(p)?;
    crate::guard::check_project(p, crate::guard::limits())?;
    let hash =
        crate::sequence::plan_state::digest(p, &r, b"kimo-managed-multicam-camera-replace-v1")?;
    if apply && str_arg(args, "expected_plan_sha256")? != hash {
        return Err("stale reviewed multicam camera replacement plan; review again".into());
    }
    let k = Clock::from_fps(p.fps)?;
    let mc::Existing {
        g,
        index,
        old,
        mut extents,
        ..
    } = mc::inspect_committed(p, &r.multicam_id, k)?;
    if g.native_audio_angles.is_empty() {
        return Err(
            "camera replacement requires reviewed native multicam assembly, not legacy group"
                .into(),
        );
    }
    let track = &p.tracks[index];
    if track.locked {
        return Err("managed multicam camera track is locked".into());
    }
    if !p.hooks.is_empty()
        || p.tracks.iter().flat_map(|t| &t.clips).any(|c| {
            c.tags.iter().any(|x| x.starts_with("blur_fill:"))
                || c.effects
                    .iter()
                    .any(|e| e.strings.get("fill").is_some_and(|v| v == "1"))
        })
    {
        return Err(
            "camera replacement refuses live hooks or linked blur fills; resolve them first".into(),
        );
    }
    let angle=g.angles[..g.audio_angle].iter().position(|c|c.id==r.camera_recipe_clip_id)
        .ok_or("camera_recipe_clip_id must select one stable managed picture camera recipe, not a recorder or generated live clip")?;
    let camera = &g.angles[angle];
    let Source::Media { asset: old_id } = &camera.source else {
        return Err("managed camera requires original media".into());
    };
    let old_asset = p
        .assets
        .get(old_id)
        .ok_or("missing current camera original")?;
    let replacement = p
        .assets
        .get(&r.replacement_asset_id)
        .ok_or("replacement camera original has not been imported")?;
    let old_pin = p
        .editorial
        .pinned_media
        .get(old_id)
        .ok_or("current camera original needs a reviewed full pin")?;
    let new_pin = p
        .editorial
        .pinned_media
        .get(&r.replacement_asset_id)
        .ok_or("replacement camera original needs a reviewed full pin")?;
    if old_asset.width == 0
        || old_asset.height == 0
        || old_asset.width != replacement.width
        || old_asset.height != replacement.height
    {
        return Err("online camera replacement requires identical native raster dimensions".into());
    }
    // A different original asset ID has its own binding/proxy policy. Never
    // let an unrelated cached preview reinterpret this exact proof.
    if p.proxies.enabled
        && [old_id, &r.replacement_asset_id]
            .iter()
            .any(|id| p.proxies.entries.contains_key(*id))
    {
        return Err(
            "disable active camera proxies before reviewing original-only replacement".into(),
        );
    }
    let (left, right, old_origin) = (
        mc::af(k, camera.start)?,
        mc::af(k, camera.start + camera.duration)?,
        mc::af(k, camera.in_point)?,
    );
    let new_origin = r.replacement_source_in_frame;
    let source_tick = Clock::checked(k.delta(new_origin)?)?;
    let new_stop = new_origin
        .checked_add(right - left)
        .ok_or("replacement camera extent overflow")?;
    let stop_tick = Clock::checked(k.delta(new_stop)?)?;
    if !replacement.duration.is_finite()
        || replacement.duration <= 0.
        || k.seconds(stop_tick) > replacement.duration + 1e-6
    {
        return Err("replacement original cannot cover complete retained camera availability (including inactive handles)".into());
    }
    let changed = old_id != &r.replacement_asset_id || new_origin != old_origin;
    let mut candidate = p.clone();
    let mut recipe = g.clone();
    recipe.angles[angle].source = Source::Media {
        asset: r.replacement_asset_id.clone(),
    };
    recipe.angles[angle].in_point = k.seconds(source_tick);
    let affected = old
        .values()
        .filter(|o| o.angle == angle)
        .map(|o| o.c.as_ref())
        .collect::<Vec<_>>();
    if changed {
        mc::audit_clips(p, &r.multicam_id, &affected, &mut candidate)?;
    }
    let mut rows = vec![];
    for (i, o) in old.values().enumerate() {
        crate::guard::check();
        if o.angle != angle {
            continue;
        }
        // Re-use the exact existing record projection and all static
        // appearance settings; changing the source never reallocates an ID
        // or reconstructs the live switch order.
        let (mut q, _) = mc::picture_clip(p, &recipe, k, angle, &o.id, o.start, o.end)?;
        q.start = o.c.start;
        q.duration = o.c.duration;
        let mut want = (*o.c).clone();
        want.source = q.source.clone();
        want.in_point = q.in_point;
        if bytes(&want)? != bytes(&q)? {
            return Err("camera replacement would modify other live clip state".into());
        }
        rows.push(json!({"clip_id":o.id,"record_in_frame":o.start,"record_out_frame":o.end,
            "old_source_in_frame":mc::af(k,o.c.in_point)?,"new_source_in_frame":mc::af(k,q.in_point)?}));
        if changed {
            candidate.tracks[index].clips[i] = Arc::new(q);
        }
    }
    // Prove the prospective whole camera availability even if this camera
    // is completely outside a resized group's currently displayed interval.
    let (_, exclusive) = mc::picture_clip(p, &recipe, k, angle, "", left, right)?;
    if exclusive != new_stop {
        return Err("replacement source extent disagrees with retained camera anchor".into());
    }
    if changed {
        recipe.generated_digest = Some(mc::digest(&candidate.tracks[index].clips)?);
        candidate
            .editorial
            .multicams
            .insert(r.multicam_id.clone(), recipe);
        let after = mc::verify_committed(&candidate, &r.multicam_id, k)?;
        for (id, end) in after.packet {
            let e = extents.packet.entry(id).or_default();
            *e = (*e).max(end);
        }
        for (id, extent) in after.native {
            revision_merge::sealed_sources::add_native(&mut extents.native, id, extent)?;
        }
        validate(&candidate)?;
        let expected = bytes(&candidate)?;
        crate::sequence::reconcile(p, &mut candidate, "apply_multicam_camera_replace")?;
        crate::sequence::revisions::check_discarded_bindings(p, &candidate)?;
        if expected != bytes(&candidate)? {
            return Err("camera replacement would reconcile an unreviewed project change".into());
        }
        crate::sequence::validate_snapshot(&candidate)?;
        crate::guard::check_project(&candidate, crate::guard::limits())?;
        // Explicit independent audit of actual, not merely semantically
        // equal, unchanged live objects after sequence reconciliation.
        if p.tracks.len() != candidate.tracks.len()
            || p.tracks
                .iter()
                .zip(&candidate.tracks)
                .enumerate()
                .any(|(i, (a, b))| {
                    a.clips.len() != b.clips.len()
                        || a.clips.iter().zip(&b.clips).any(|(a, b)| {
                            (i != index || !affected.iter().any(|c| c.id == a.id))
                                && !Arc::ptr_eq(a, b)
                        })
                })
        {
            return Err("camera replacement would alter an unrelated clip or recorder".into());
        }
    }
    // Include both source versions in a single bounded private-copies
    // proof. Old source remains pinned and untouched in the original pool.
    let ids = extents
        .packet
        .keys()
        .map(|(id, _)| id.clone())
        .chain(extents.native.keys().cloned())
        .collect::<BTreeSet<_>>();
    let signal_ids = BTreeSet::from([old_id.clone(), r.replacement_asset_id.clone()]);
    let proof = revision_merge::sealed_sources::BoundOriginals::capture_with_picture_signals(
        p,
        &ids,
        &extents.packet,
        &extents.native,
        k,
        &signal_ids,
    )?;
    let old_signal = proof
        .picture_signals
        .get(old_id)
        .ok_or("missing old original picture signal")?;
    let new_signal = proof
        .picture_signals
        .get(&r.replacement_asset_id)
        .ok_or("missing replacement original picture signal")?;
    if old_signal != new_signal {
        return Err("online camera replacement requires matching declared native pixel format, sample/display aspect and color signal; conform the replacement explicitly".into());
    }
    proof.verify_live(p)?;
    let report = json!({"applied":apply&&changed,"no_history":!apply||!changed,"plan_sha256":hash,
        "multicam_id":r.multicam_id,"track_id":track.id,"angle":angle,"camera_role":camera.name,
        "camera_recipe_clip_id":camera.id,"availability_in_frame":left,"availability_out_frame":right,
        "old_asset_id":old_id,"old_original_sha256":old_pin.sha256,"old_source_in_frame":old_origin,
        "new_asset_id":r.replacement_asset_id,"new_original_sha256":new_pin.sha256,"new_source_in_frame":new_origin,
        "new_source_out_frame":new_stop,"native_signal":new_signal,"selected_live_cuts":rows,
        "fixed_recorder_ids":mc::audio_keys(g)?.iter().map(|(key,_)|&g.generated_ids[key]).collect::<Vec<_>>(),
        "record_extent_unchanged":true,"switch_inventory_unchanged":true,"fixed_audio_unchanged":true,"other_clips_unchanged":true,
        "native_source_proof":"private_sha256_snapshot_v1","verified_original_bytes":proof.total_bytes,
        "alignment_basis":"explicit_replacement_source_frame_at_original_camera_availability_in",
        "automatic_sync_or_color_interpretation_inferred":false});
    crate::guard::check();
    if apply && changed {
        s.project = candidate;
        s.cache = crate::render::Cache::new();
        s.fcache.clear();
        s.audio_decode_cache.clear();
    }
    Ok(report)
}
pub(super) fn commands() -> Vec<Command> {
    let required = [
        "multicam_id",
        "camera_recipe_clip_id",
        "replacement_asset_id",
        "replacement_source_in_frame",
    ];
    let fields = || {
        vec![
            ("multicam_id", s("reviewed managed multicam group")),
            (
                "camera_recipe_clip_id",
                s("stable hidden picture angle recipe clip ID (not live cut ID)"),
            ),
            (
                "replacement_asset_id",
                s("imported full-pinned native camera source version"),
            ),
            (
                "replacement_source_in_frame",
                json!({"type":"integer","minimum":0,"description":"replacement original frame at this camera's retained absolute availability-in; not group-in or first selected switch"}),
            ),
        ]
    };
    let mut preview = obj(fields(), &required);
    preview["additionalProperties"] = json!(false);
    let mut out = fields();
    out.push((
        "expected_plan_sha256",
        s("digest of reviewed camera replacement"),
    ));
    let mut req = required.to_vec();
    req.push("expected_plan_sha256");
    let mut confirm = obj(out, &req);
    confirm["additionalProperties"] = json!(false);
    vec![
        Command {
            name: "plan_multicam_camera_replace",
            description: "Preview online source replacement of one reviewed managed multicam camera. Keeps its complete retained availability, all switch identities and fixed recorder PCM; checks both pinned originals, native timing, aperture, signal and explicit source anchor.",
            mutates: false,
            schema: preview,
            run: |s, a| run(s, a, false),
        },
        Command {
            name: "apply_multicam_camera_replace",
            description: "Apply a reviewed multicam camera version replacement in one undo. Only addressed angle and its selected live cut sources and source-frame offsets change. Preserve all record spans, stable identities, other camera views and recorder clocks; no inferred sync or color conversion.",
            mutates: true,
            schema: confirm,
            run: |s, a| run(s, a, true),
        },
    ]
}
