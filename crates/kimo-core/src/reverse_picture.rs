//! Opt-in half-open reverse of a fixed source-zero conformed picture lattice.
//! Legacy TimeMode::Reverse retains its serialized behavior. Source geometry
//! and source rate remain explicit, with no inferred endpoint clamp.
use crate::{
    av_link::clock::Clock,
    model::{Clip, Project, ReversePictureClock, Source, TimeMode, Track},
};

pub(crate) fn profile(fps: f64) -> Result<ReversePictureClock, String> {
    let (num, den) = crate::sequence::rate::rational(fps)?;
    Ok(ReversePictureClock { num, den })
}
fn lattice(q: ReversePictureClock, fps: f64) -> Result<Clock, String> {
    if profile(fps)? != q {
        return Err(
            "half-open reverse picture clock does not match the authored project FPS".into(),
        );
    }
    Clock::from_fps(fps)
}
/// Source-zero absolute frame window. No cast/overflow or out-point clamp.
pub(crate) fn span(c: &Clip, fps: f64) -> Result<(usize, usize), String> {
    let q = c
        .reverse_picture
        .ok_or("missing half-open reverse picture clock")?;
    let k = lattice(q, fps)?;
    k.admit(c.start, k.frame)
        .map_err(|_| "half-open reverse start must be on the authored picture frame grid")?;
    let a = k
        .admit(c.in_point, k.frame)
        .map_err(|_| "half-open reverse source in must be on the authored picture frame grid")?
        / k.frame;
    let n = k
        .admit(c.duration, k.frame)
        .map_err(|_| "half-open reverse duration must be on the authored picture frame grid")?
        / k.frame;
    let e = a
        .checked_add(n)
        .filter(|x| n > 0 && *x <= i64::from(i32::MAX))
        .ok_or("half-open reverse source frame window out of range")?;
    Ok((a as usize, e as usize))
}
pub(crate) fn display_time(
    c: &Clip,
    q: ReversePictureClock,
    lt: f64,
    fps: f64,
) -> Result<f64, String> {
    let k = lattice(q, fps)?;
    let (a, e) = span(c, fps)?;
    let n = e - a;
    let x = lt * f64::from(q.num) / f64::from(q.den);
    if !x.is_finite() {
        return Err("half-open reverse display time is nonfinite".into());
    }
    let near = x.round();
    // The caller subtracts the clip's absolute record start from the
    // sample time. At hour-long positions that cancellation is far larger
    // than a local-frame ULP, even on a mathematically exact record tick.
    // Include the input operands' uncertainty, not an arbitrary frame bias.
    let origin_error =
        4. * f64::EPSILON * (c.start.abs() + (c.start + lt).abs() + 1.) * f64::from(q.num)
            / f64::from(q.den);
    let tolerance = (8. * f64::EPSILON * x.abs().max(1.) + origin_error).min(1. / 16.);
    let x = if (x - near).abs() <= tolerance {
        near
    } else {
        x
    };
    // Shutter/transition samples before/after the displayed interval can only
    // access the true boundary picture, never a decoder buffer boundary.
    let i = (x.floor().max(0.) as usize).min(n - 1);
    Ok(k.seconds(k.delta((n - 1 - i) as i64)?))
}
/// Renderer receives a previously evaluated local presentation time. Convert
/// it back to the absolute conformed source frame, not a new seek-origin grid.
pub(crate) fn source_index(c: &Clip, display: f64, fps: f64) -> Option<usize> {
    let (a, e) = span(c, fps).ok()?;
    if !display.is_finite() {
        return None;
    }
    let i = (display.max(0.) * fps).round() as usize;
    a.checked_add(i).filter(|x| *x < e)
}
/// Audible opt-in reverse uses an exact 48k interval. An NTSC fractional
/// sample seam is refused rather than slipping the picture-linked sound.
pub(crate) fn sample_span(c: &Clip) -> Result<(usize, usize, usize), String> {
    let q = c.reverse_picture.ok_or("missing reverse picture clock")?;
    let fps = f64::from(q.num) / f64::from(q.den);
    let k = lattice(q, fps)?;
    let sample = |v: f64| -> Result<usize, String> {
        let n=k.admit(v,k.sample).map_err(|_|"audible half-open reverse requires start, source in and duration on the 48k sample lattice")?/k.sample;
        usize::try_from(n).map_err(|_| "reverse sample address overflow".into())
    };
    Ok((sample(c.start)?, sample(c.in_point)?, sample(c.duration)?))
}
pub(crate) fn validate_clip(p: &Project, c: &Clip) -> Result<(), String> {
    if c.reverse_picture.is_none() {
        return Ok(());
    }
    let Source::Media { asset } = &c.source else {
        return Err("half-open reverse picture requires original video media".into());
    };
    let a = p
        .assets
        .get(asset)
        .ok_or("half-open reverse media asset missing")?;
    if a.width == 0
        || !a.fps.is_finite()
        || a.fps <= 0.
        || crate::render::is_still_path(&a.path)
        || a.path.ends_with(".kimopx")
        || !matches!(c.time_mode, TimeMode::Reverse)
        || c.speed != 1.
        || c.retimed()
        || !c.speed_blend.is_off()
        || p.frame_blend_conform
        || c.posterize_fps != 0.
        || c.echo.is_some()
        || crate::reframe::active(c)
        || crate::ext::flat_exr_aux::bound(c)
        || c.transition_in.is_some()
        || crate::sequence::rate::has_bound_roto(c)?
        || c.effects
            .iter()
            .any(|e| e.kind == crate::tracked_temporal_denoise::KIND)
        || c.props
            .get("audio_only")
            .is_some_and(|v| v.base >= 0.5 || !v.keys.is_empty() || !v.expr.is_empty())
        || ["flow_blur", "stab_fill"].iter().any(|key| {
            c.props
                .get(*key)
                .is_some_and(|v| v.base != 0. || !v.keys.is_empty() || !v.expr.is_empty())
        })
    {
        return Err(format!("clip '{}': half-open reverse picture needs original video, unity speed and no other temporal conform/registered decode contract",c.id));
    }
    let (_, end) = span(c, p.fps)?;
    // Source duration metadata can report the final timestamp rather than its
    // presentation end. Strict actual decode still verifies each requested
    // frame; this inexpensive preflight only rejects clear overruns.
    if !a.duration.is_finite()
        || a.duration <= 0.
        || end as f64 / p.fps > a.duration + 1. / p.fps + 1e-9
    {
        return Err(format!(
            "clip '{}': half-open reverse interval exceeds original source bounds",
            c.id
        ));
    }
    if !c.audio.mute {
        sample_span(c)?;
        let au = &c.audio;
        if au.reverse
            || au.lead != 0.
            || au.tail != 0.
            || au.pitch != 0.
            || au.echo != 0.
            || au.highpass != 0.
            || au.lowpass != 0.
            || au.denoise != 0.
            || au.compress
            || au.speech_level != 0.
            || !au.effects.is_empty()
        {
            return Err(format!("clip '{}': half-open reverse sound needs the same forward source interval without split/temporal audio processors",c.id));
        }
    }
    Ok(())
}
fn any(ts: &[Track]) -> bool {
    let mut scopes = vec![ts];
    while let Some(tracks) = scopes.pop() {
        for c in tracks.iter().flat_map(|tr| &tr.clips) {
            if c.reverse_picture.is_some() {
                return true;
            }
            if let Source::Precomp { tracks, .. } = &c.source {
                scopes.push(tracks);
            }
        }
    }
    false
}
fn canonical(p: &Project) -> bool {
    p.editorial.sequences.values().any(|s| any(&s.tracks))
        || p.editorial
            .sequence_versions
            .values()
            .flat_map(|v| v.values())
            .flat_map(|v| v.sources.values())
            .any(|s| any(&s.tracks))
}
pub(crate) fn project_has(p: &Project) -> bool {
    any(&p.tracks) || canonical(p)
}
pub(crate) fn validate_project(p: &Project) -> Result<(), String> {
    for c in p.tracks.iter().flat_map(|tr| &tr.clips) {
        validate_clip(p, c)?;
        if let Source::Precomp { tracks, .. } = &c.source {
            if any(tracks) {
                return Err("half-open reverse picture profile is top-level media only; print the reversed clip before nesting".into());
            }
        }
    }
    for tr in &p.tracks {
        if !tr.clips.iter().any(|c| c.reverse_picture.is_some()) {
            continue;
        }
        let mut starts: Vec<_> = tr
            .clips
            .iter()
            .filter(|c| c.transition_in.is_some())
            .map(|c| c.start)
            .collect();
        starts.sort_by(f64::total_cmp);
        for c in tr.clips.iter().filter(|c| c.reverse_picture.is_some()) {
            let end = c.start + c.duration;
            let half = 1.5 / p.fps;
            let pos = starts.partition_point(|x| *x < end - half);
            if starts.get(pos).is_some_and(|x| *x <= end + half) {
                return Err("half-open reverse picture cannot lend transition handles; print the reversed source first".into());
            }
        }
    }
    if canonical(p) {
        return Err("half-open reverse picture profile is top-level media only; print the reversed clip before publishing a source".into());
    }
    Ok(())
}
/// Extend/shorten a reverse clip's displayed tail while preserving every
/// retained picture and sample at its earlier timeline position.
pub(crate) fn tail_delta(c: &mut Clip, delta: f64) -> Result<(), String> {
    if c.reverse_picture.is_some() {
        let x = c.in_point - delta;
        if x < -1e-9 {
            return Err("half-open reverse tail needs earlier source handles".into());
        }
        c.in_point = x.max(0.);
    }
    Ok(())
}

/// The source-window edit operations below use explicit source in/out or the
/// reverse-aware slice primitives. Arbitrary automated duration changes from
/// another tool must not silently reinterpret a retained exact reverse edit.
/// Pure moves, visual edits, and deletion do not alter the source window.
pub(crate) fn validate_edit(before: &Project, after: &Project, tool: &str) -> Result<(), String> {
    if matches!(
        tool,
        "set_time_mode"
            | "trim_clip"
            | "replace_clip_media"
            | "slip_clip"
            | "split_clip"
            | "split_all_at"
            | "extract_frames"
            | "lift_range"
            | "insert_gap"
            | "reorder_timeline_sections"
            | "ripple_trim"
            | "roll_edit"
            | "slide_clip"
            | "new_project"
            | "load_project"
            | "open_verified_project_package"
            | "restore"
            | "undo"
            | "redo"
            | "batch"
            | "recipe_apply"
            | "template_apply"
    ) {
        return Ok(());
    }
    let old: Vec<_> = before
        .tracks
        .iter()
        .flat_map(|t| &t.clips)
        .filter(|c| c.reverse_picture.is_some())
        .collect();
    if old.is_empty() {
        return Ok(());
    }
    let current: std::collections::HashMap<_, _> = after
        .tracks
        .iter()
        .flat_map(|t| &t.clips)
        .map(|c| (c.id.as_str(), c))
        .collect();
    for c in old {
        if let Some(n) = current.get(c.id.as_str()) {
            if n.reverse_picture != c.reverse_picture
                || n.in_point.to_bits() != c.in_point.to_bits()
                || n.duration.to_bits() != c.duration.to_bits()
                || n.speed.to_bits() != c.speed.to_bits()
            {
                return Err(format!("tool '{tool}' cannot reinterpret half-open reverse source window '{}'; use explicit trim/split or print it first",c.id));
            }
        }
    }
    Ok(())
}
