//! A reviewed source-only slip of one continuous managed recorder. Native
//! sample phase is independent from the exact fixed 48 kHz record interval.
use super::*;
use std::sync::Arc;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    multicam_id: String,
    recorder_clip_id: String,
    delta_native_samples: i64,
}
fn request(a: &Value, apply: bool) -> Result<Request, String> {
    let mut v = a.clone();
    if apply {
        v.as_object_mut()
            .ok_or("recorder slip request must be object")?
            .remove("expected_plan_sha256");
    }
    let r: Request =
        serde_json::from_value(v).map_err(|e| format!("invalid native recorder slip: {e}"))?;
    if r.multicam_id.is_empty() || r.recorder_clip_id.is_empty() {
        return Err(
            "native recorder slip requires explicit stable multicam and recorder clip IDs".into(),
        );
    }
    Ok(r)
}
fn bytes(p: &Project) -> Result<Vec<u8>, String> {
    serde_json::to_vec(p).map_err(|e| e.to_string())
}
fn run(s: &mut Session, a: &Value, apply: bool) -> Result<Value, String> {
    let r = request(a, apply)?;
    let p = &s.project;
    validate(p)?;
    crate::sequence::validate_snapshot(p)?;
    crate::guard::check_project(p, crate::guard::limits())?;
    let k = Clock::from_fps(p.fps)?;
    let hash = crate::sequence::plan_state::digest(p, &r, b"kimo-managed-native-recorder-slip-v1")?;
    if apply && str_arg(a, "expected_plan_sha256")? != hash {
        return Err("stale reviewed multicam recorder slip plan; review again".into());
    }
    let g = p
        .editorial
        .multicams
        .get(&r.multicam_id)
        .ok_or("unknown multicam group")?;
    if g.native_audio_angles.is_empty() {
        return Err("recorder slip requires reviewed native multicam assembly, not legacy single-bed recipe".into());
    }
    let mut ext = multicam_range::verify_committed(p, &r.multicam_id, k)?;
    let sound_keys = multicam_range::audio_keys(g)?;
    let (key, angle) = sound_keys
        .iter()
        .find(|(key, _)| g.generated_ids.get(key) == Some(&r.recorder_clip_id))
        .ok_or(
            "recorder_clip_id must select one exact fixed recorder strip of this managed multicam",
        )?;
    let ti = p
        .tracks
        .iter()
        .position(|t| t.id == g.track_id)
        .ok_or("missing managed multicam track")?;
    let track = &p.tracks[ti];
    if track.locked {
        return Err("managed multicam recorder track is locked".into());
    }
    // A combined nonlinear track/master processor would make an otherwise
    // source-local slip affect other mic contributions at that processor.
    // This exact independent recorder profile is ordinary unprocessed
    // stereo; leave existing routing/processing intact by refusing it.
    if !p.hooks.is_empty()
        || p.track_mix.contains_key(&g.track_id)
        || p.surround_mix.is_some()
        || p.master_speech_level != 0.
        || p.tracks.iter().flat_map(|t| &t.clips).any(|c| {
            c.tags.iter().any(|t| t.starts_with("blur_fill:"))
                || c.effects
                    .iter()
                    .any(|e| e.strings.get("fill").is_some_and(|s| s == "1"))
        })
    {
        return Err("reviewed native recorder slip refuses live hooks, linked blur fills or managed track/master processing; print or flatten these explicitly".into());
    }
    let ci = track
        .clips
        .iter()
        .position(|c| c.id == r.recorder_clip_id)
        .ok_or("missing fixed recorder clip")?;
    let old = &track.clips[ci];
    let Source::Media { asset } = &old.source else {
        return Err("fixed recorder must remain original media".into());
    };
    let rate = old
        .audio
        .native_pcm_clock
        .as_ref()
        .map_or(48000, |c| c.rate);
    let first = crate::audio::native_pcm::samples(old.in_point, rate).map_err(|e| e.to_string())?;
    let count =
        crate::audio::native_pcm::samples(old.duration, 48000).map_err(|e| e.to_string())?;
    let native_count = count
        .checked_mul(u64::from(rate) / 48000)
        .ok_or("native recorder source extent overflow")?;
    let next = u64::try_from(i128::from(first) + i128::from(r.delta_native_samples)).map_err(
        |_| "native recorder slip precedes source zero or exceeds supported source coordinate",
    )?;
    let old_out = first
        .checked_add(native_count)
        .ok_or("native recorder source extent overflow")?;
    let new_out = next
        .checked_add(native_count)
        .ok_or("native recorder source extent overflow")?;
    let start = crate::audio::native_pcm::samples(old.start, 48000).map_err(|e| e.to_string())?;
    let end = start
        .checked_add(count)
        .ok_or("native recorder record extent overflow")?;
    let changed = next != first;
    let mut candidate = p.clone();
    if changed {
        // Same binding/removal auditor as the verified picture re-angle;
        // exempt exactly this committed group from its generic owner guard.
        let mut scope = p.clone();
        scope.editorial.multicams.remove(&r.multicam_id);
        let member = Member {
            clip_id: old.id.clone(),
            track_id: track.id.clone(),
            asset_id: asset.clone(),
            picture: false,
            start: k.admit(old.start, k.sample)?,
            end: k.admit(old.start + old.duration, k.sample)?,
            source_in: 0,
        };
        let untouched = bytes(&candidate)?;
        range_extract::audit_member_scope(&scope, std::iter::once(&member), &mut candidate)?;
        if bytes(&candidate)? != untouched {
            return Err("native recorder slip would modify an external binding".into());
        }
        let new_seconds = next as f64 / f64::from(rate);
        if crate::audio::native_pcm::samples(new_seconds, rate).map_err(|e| e.to_string())? != next
        {
            return Err("native recorder slip sample origin cannot be projected exactly".into());
        }
        let mut fresh = (**old).clone();
        fresh.in_point = new_seconds;
        candidate.tracks[ti].clips[ci] = Arc::new(fresh);
        let mut recipe = g.clone();
        recipe.angles[*angle].in_point = new_seconds;
        recipe.generated_digest = Some(multicam_range::digest(&candidate.tracks[ti].clips)?);
        candidate
            .editorial
            .multicams
            .insert(r.multicam_id.clone(), recipe);
        // Independently ensure the resulting complete committed source proof,
        // including both exterior source windows and all unchanged mics.
        let after = multicam_range::verify_committed(&candidate, &r.multicam_id, k)?;
        for (key, end) in after.packet {
            let e = ext.packet.entry(key).or_default();
            *e = (*e).max(end);
        }
        for (id, native) in after.native {
            revision_merge::sealed_sources::add_native(&mut ext.native, id, native)?;
        }
        validate(&candidate)?;
        let expected = bytes(&candidate)?;
        crate::sequence::reconcile(p, &mut candidate, "apply_multicam_recorder_slip")?;
        crate::sequence::revisions::check_discarded_bindings(p, &candidate)?;
        if expected != bytes(&candidate)? {
            return Err("native recorder slip would reconcile an unreviewed project change".into());
        }
        crate::sequence::validate_snapshot(&candidate)?;
        crate::guard::check_project(&candidate, crate::guard::limits())?;
        if candidate.tracks.len() != p.tracks.len()
            || p.tracks
                .iter()
                .zip(&candidate.tracks)
                .enumerate()
                .any(|(i, (before, after))| {
                    before.clips.len() != after.clips.len()
                        || before
                            .clips
                            .iter()
                            .zip(&after.clips)
                            .enumerate()
                            .any(|(j, (a, b))| (i != ti || j != ci) && !Arc::ptr_eq(a, b))
                })
        {
            return Err("native recorder slip would alter another clip or picture".into());
        }
    }
    let proof = multicam_range::prove_native_extents(p, &ext, k)?;
    proof.verify_live(p)?;
    let retained = sound_keys
        .iter()
        .filter_map(|(k, _)| {
            if k == key {
                None
            } else {
                g.generated_ids.get(k).cloned()
            }
        })
        .collect::<Vec<_>>();
    let report = json!({"applied":apply&&changed,"no_history":!apply||!changed,"plan_sha256":hash,"multicam_id":r.multicam_id,
        "track_id":g.track_id,"recorder_clip_id":old.id,"recorder_role":g.angles[*angle].name,
        "asset_id":asset,"source_rate_hz":rate,"source_clock":if old.audio.native_pcm_clock.is_some(){"native_wave"}else{"legacy_pcm48"},
        "delta_native_samples":r.delta_native_samples,"old_source_in_sample":first,"old_source_out_sample":old_out,
        "new_source_in_sample":next,"new_source_out_sample":new_out,
        "record_in_sample":start,"record_out_sample":end,"retained_other_recorder_clip_ids":retained,
        "picture_unchanged":true,"other_recorders_unchanged":true,"native_source_proof":"private_sha256_snapshot_v1"});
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
    let required = ["multicam_id", "recorder_clip_id", "delta_native_samples"];
    let fields = || {
        vec![
            ("multicam_id", s("existing reviewed native multicam group")),
            (
                "recorder_clip_id",
                s(
                    "explicit stable existing fixed sound strip ID, not a picture clip or angle alias",
                ),
            ),
            (
                "delta_native_samples",
                json!({"type":"integer","description":"signed source-only shift on actual recorder sample clock, positive advances source; 96k single sample preserves half-record-sample phase"}),
            ),
        ]
    };
    let mut preview = obj(fields(), &required);
    preview["additionalProperties"] = json!(false);
    let mut out = fields();
    out.push((
        "expected_plan_sha256",
        s("digest of exact reviewed recorder slip"),
    ));
    let mut req = required.to_vec();
    req.push("expected_plan_sha256");
    let mut confirm = obj(out, &req);
    confirm["additionalProperties"] = json!(false);
    vec![
        Command {
            name: "plan_multicam_recorder_slip",
            description: "Preview exact source-only slip of one fixed recorder inside reviewed managed multicam. Shift by signed native sample count (48 or certified 96k), preserve fixed record span and every other recorder/picture. Verify original source windows, certificate, real FIR handles, locks and bindings; no mutation.",
            mutates: false,
            schema: preview,
            run: |s, a| run(s, a, false),
        },
        Command {
            name: "apply_multicam_recorder_slip",
            description: "Apply exact confirmed native sample slip to one fixed recorder, retaining its stable generated and recipe identities and all unrelated clip objects; one undo, no inferred sync or phase rounding.",
            mutates: true,
            schema: confirm,
            run: |s, a| run(s, a, true),
        },
    ]
}
