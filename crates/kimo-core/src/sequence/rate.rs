//! Native authored cadence for reusable same-canvas sequences. Existing
//! same-rate sources retain their continuous-time evaluation. A differing
//! explicit source rate holds its own presentation frames, never its PCM.
use super::{link, Bin};
use crate::model::{Clip, Project, Source, TimeMode, Track};

pub(crate) fn rational(fps: f64) -> Result<(u32, u32), String> {
    let k = crate::av_link::clock::Clock::from_fps(fps).map_err(|_| {
        "mixed sequence rates require exact integer or NTSC rational FPS".to_owned()
    })?;
    if fps > crate::guard::limits().max_fps {
        return Err("sequence FPS is over the project rate limit".into());
    }
    Ok((k.num, k.den))
}
/// An admitted rational cadence's canonical-bin validity is independent of
/// any other admitted rational owning rate. Keep snapshot proof hits across
/// independently rated nested render scopes; legacy arbitrary rates still
/// use their exact format key and require matching sources.
pub(crate) fn proof_rate_key(fps: f64, bin: &Bin) -> u64 {
    if bin.values().any(|s| s.fps != fps) && rational(fps).is_ok() {
        0
    } else {
        fps.to_bits()
    }
}

pub(crate) fn instance_fps(p: &Project, c: &Clip) -> Result<f64, String> {
    let Some(id) = link(c) else { return Ok(p.fps) };
    let rate = p
        .editorial
        .sequences
        .get(id)
        .ok_or_else(|| format!("missing canonical sequence '{id}' for instance '{}'", c.id))?
        .fps;
    if !rate.is_finite() || rate <= 0. {
        return Err("invalid canonical sequence rate".into());
    }
    if rate != p.fps {
        rational(p.fps)?;
        rational(rate)?;
    }
    Ok(rate)
}
/// Deliberately floor to the physical presentation frame of the authored
/// source, removing only binary64 arithmetic ULPs at exact rational edges.
/// Negative historical/echo sample times remain negative (transparent).
pub(crate) fn held_time(t: f64, fps: f64, input_error_seconds: f64) -> Result<f64, String> {
    let (n, d) = rational(fps)?;
    let raw = t * f64::from(n) / f64::from(d);
    if !raw.is_finite() || raw.abs() >= 9007199254740992. {
        return Err("source presentation time outside exact frame address range".into());
    }
    if !input_error_seconds.is_finite() || input_error_seconds < 0. {
        return Err("invalid source presentation clock uncertainty".into());
    }
    let nearest = raw.round();
    // The previously computed local time may be a cancellation of two
    // large record times. Include their propagated arithmetic ULP bound
    // instead of measuring ULPs only on the much smaller child time.
    let tolerance = (4. * f64::EPSILON * raw.abs().max(1.)
        + input_error_seconds * f64::from(n) / f64::from(d))
    .min(1. / 16.);
    let raw = if (raw - nearest).abs() <= tolerance {
        nearest
    } else {
        raw
    };
    Ok(raw.floor() * f64::from(d) / f64::from(n))
}

/// Check settings outside the weak source proof: project settings can change
/// without invalidating any Arc-backed canonical definition.
pub(crate) fn settings(p: &Project, bin: &Bin) -> Result<(), String> {
    if p.frame_blend_conform && bin.values().any(|s| s.fps != p.fps) {
        return Err("mixed sequence rates require frame_blend_conform disabled; explicitly print blended footage first".into());
    }
    Ok(())
}
/// Only a persisted non-null measured target binds a projective matte to an
/// external picture clock. Pure authored/unbound contours remain admissible.
pub(crate) fn has_bound_roto(c: &Clip) -> Result<bool, String> {
    for e in c.effects.iter().filter(|e| e.kind == "vfx_graph") {
        let Some(raw) = e
            .strings
            .get("graph")
            .filter(|v| (v.contains("projective_roto_matte")||v.contains("multi_plane_roto_matte")) && v.contains("bound_target"))
        else {
            continue;
        };
        let graph: serde_json::Value =
            serde_json::from_str(raw).map_err(|e| format!("invalid projective roto graph: {e}"))?;
        if graph
            .get("nodes")
            .and_then(|v| v.as_array())
            .into_iter()
            .flatten()
            .any(|n| {
                matches!(n.get("type").and_then(|v| v.as_str()),Some("projective_roto_matte"|"multi_plane_roto_matte"))
                    && n.pointer("/params/bound_target")
                        .is_some_and(|v| !v.is_null())
            })
        {
            return Ok(true);
        }
    }
    Ok(false)
}
pub(crate) fn validate_definitions(p: &Project, bin: &Bin) -> Result<(), String> {
    let mixed = bin.values().any(|s| s.fps != p.fps);
    if !mixed {
        return Ok(());
    }
    rational(p.fps)?;
    settings(p, bin)?;
    if bin.len() > 256 {
        return Err("mixed sequence bin exceeds bounded source count".into());
    }
    // Initial cross-rate profile deliberately excludes source-specific retime
    // and registered external clock contracts which have not yet been proved
    // on a different nested cadence. This does not alter same-rate projects.
    fn check(ts: &[Track], depth: usize, budget: &mut usize) -> Result<(), String> {
        if depth > super::DEPTH {
            return Err("mixed sequence source nesting exceeds bound".into());
        }
        super::charge(ts.len(), budget)?;
        for tr in ts {
            super::charge(tr.clips.len(), budget)?;
            for c in &tr.clips {
                crate::guard::check();
                if c.retimed()
                    || !c.speed_blend.is_off()
                    || !matches!(c.time_mode, TimeMode::Normal)
                    || (matches!(c.source, Source::Media { .. }) && c.speed != 1.)
                    || crate::reframe::active(c)
                    || crate::ext::flat_exr_aux::bound(c)
                    || has_bound_roto(c)?
                    || c.effects
                        .iter()
                        .any(|e| e.kind == crate::tracked_temporal_denoise::KIND)
                {
                    return Err(format!("mixed-rate sequence clip '{}' has a source-clock-specific retime/reframe/registered temporal contract; print a local source first",c.id));
                }
                if let Source::Precomp {
                    sequence_id: None,
                    tracks,
                    ..
                } = &c.source
                {
                    check(tracks, depth + 1, budget)?;
                }
            }
        }
        Ok(())
    }
    let mut budget = super::MAX_NODES;
    for (id, s) in bin {
        rational(s.fps).map_err(|e| format!("source '{id}': {e}"))?;
        check(&s.tracks, 0, &mut budget)?;
    }
    Ok(())
}

/// Detaching recursively erases canonical identity; preserve authored rates
/// by refusing any different-rate linked child that would become ordinary.
pub(crate) fn detach_safe(p: &Project, c: &Clip) -> Result<(), String> {
    fn walk(p: &Project, c: &Clip, root: f64, depth: usize) -> Result<(), String> {
        if depth > super::DEPTH {
            return Err("detached source depth exceeds bound".into());
        }
        if let Source::Precomp { tracks, .. } = &c.source {
            if link(c).is_some() && instance_fps(p, c)? != root {
                return Err("cannot detach an independently rated sequence; print its authored cadence first".into());
            }
            for x in tracks.iter().flat_map(|t| &t.clips) {
                walk(p, x, root, depth + 1)?;
            }
        }
        Ok(())
    }
    walk(p, c, p.fps, 0)
}
