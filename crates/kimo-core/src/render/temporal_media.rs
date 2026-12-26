//! Resolve the actual pictures an effect requests, rather than the distance between
//! those pictures. A cut at frame 100,000 may read frames 17 and 99,999 without
//! keeping the span between them in RAM. Clip-local time and the renderer's own
//! source-index/fit/colour/flow rules are shared with ordinary media rendering.
use super::*;
use std::sync::Mutex;
use std::time::SystemTime;

#[derive(Clone)]
pub(super) struct Origin {
    path: String,
    canonical_grid: bool,
    stamp: Option<(u64, SystemTime)>,
}

fn stamp(path: &str) -> Option<(u64, SystemTime)> {
    let m = std::fs::metadata(path).ok()?;
    Some((m.len(), m.modified().ok()?))
}

impl Origin {
    pub(super) fn new(path: &str, canonical_grid: bool) -> Self {
        Self {
            path: path.to_owned(),
            canonical_grid,
            stamp: stamp(path),
        }
    }
}

#[derive(Default)]
pub(super) struct Recent(Option<(String, Frames)>);

// One external sparse decoder at a time per engine process, independently of
// how many export frames or nested hosts are composing. Never hold during
// recursive compositing: only media decoding and conversion happen under it.
static DECODER: Mutex<()> = Mutex::new(());
const RECENT_BYTES: usize = 32 << 20;
const NEIGHBOURHOOD: usize = 8;

pub(super) fn request(c: &Clip, lt: f64, fps: f64) -> Result<(usize, usize, usize), String> {
    c.validate_analytic_picture_span(fps)?;
    let time = c.display_time_at_fps(lt, fps);
    let total = media_total(c, fps);
    let i = media_index(c, time, fps);
    // The legacy reverse clock at its first tick addresses the exclusive out
    // point. Preserve its declared last-picture hold at that one true boundary,
    // not when an arbitrary smaller buffer ends.
    let end_hold = c.analytic_speed_curve.is_none()
        && c.time_remap.is_none()
        && matches!(c.time_mode, TimeMode::Reverse)
        && lt == 0.0
        && i == total;
    if i >= total && !end_hold {
        return Err(format!(
            "clip '{}': temporal source frame {i} outside its {total}-frame span",
            c.id
        ));
    }
    let i = i.min(total - 1);
    let (mut lo, mut hi) = (i, i);
    if let Some((_, next, weight)) = c
        .remap_pos(time, fps)
        .filter(|_| c.time_remap.as_ref().is_some_and(|r| !r.blend.is_off()))
        .or_else(|| c.ramp_pos(time, fps))
    {
        if weight > 0.0 {
            hi = hi.max(next.min(total - 1));
        }
    }
    if prop(c, "flow_blur", time) > 0.0 {
        hi = hi.max(i.saturating_add(1).min(total - 1));
        if c.props
            .get("flow_mode")
            .is_some_and(|v| v.base.round() == 1.0)
        {
            lo = lo.saturating_sub(1);
        }
    }
    Ok((lo, hi, total))
}

/// Exact under Kimo's project-rate conform (not a raw/native-camera frame index).
/// All EC layer stages and temporal prefixes use the same picture resolver.
pub(crate) fn temporal_source_frame(
    p: &Project,
    c: &Clip,
    lt: f64,
    cache: &Cache,
) -> Result<Frame, String> {
    if !lt.is_finite() || !p.fps.is_finite() || p.fps <= 0.0 {
        return Err("invalid temporal source clock".into());
    }
    if let Source::Precomp { tracks } = &c.source {
        if contains_windowed_source(tracks) {
            // The source may have been trimmed/slowed. Plan children on the
            // sequence clock, never the parent's project time.
            let when = crate::nested_clock::picture_at(c, lt, p.fps)?;
            let sub = super::nested_project(p, c, tracks);
            let windows = temporal_scoped_cache(&sub, when, cache)?;
            let mut fr = render_frame_opts(&sub, when, &windows, true)?;
            if p.v10() {
                unpremultiply(&mut fr);
            }
            return Ok(fr);
        }
    }
    if let Source::Code(_) = &c.source {
        let i = crate::codeclip::slot_of(c.display_time_at_fps(lt, p.fps), p.fps)
            .min(crate::codeclip::slot_count(c, p.fps) - 1);
        if !cache
            .code
            .get(&c.id)
            .is_some_and(|(_, _, slots)| slots.contains_key(&i))
        {
            return Err(format!(
                "clip '{}': code frame {i} not prepared for temporal sampling",
                c.id
            ));
        }
    }
    let Source::Media { asset } = &c.source else {
        return Ok(source_frame(p, c, lt, cache));
    };
    let a = p
        .assets
        .get(asset)
        .ok_or_else(|| format!("temporal source asset '{asset}' missing"))?;
    if a.width == 0 || c.props.get("audio_only").is_some_and(|pr| pr.at(0.) >= 0.5) {
        return Ok(Frame::new(p.width as usize, p.height as usize));
    }
    let (lo, hi, total) = request(c, lt, p.fps)?;
    let current = cache.frames.get(&c.id);
    if let Some((_, f, origin)) = current {
        if (f.still || origin.canonical_grid) && f.covers(lo, hi) {
            return Ok(source_frame_with_media(p, c, lt, cache, Some(f)).0);
        }
    }
    let original = p.resolve(&a.path);
    let path = current
        .map(|(_, _, o)| o.path.as_str())
        .unwrap_or(&original);
    // The scoped side window is invalidated by prepare_window; never parse a
    // path from a cache signature or use the new contents of a replaced file.
    if let Some((_, _, o)) = current {
        if o.stamp.is_some() && stamp(path) != o.stamp {
            return Err(format!(
                "clip '{}': temporal source changed since preparation",
                c.id
            ));
        }
    }
    let mut recent = cache.temporal.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((id, f)) = &recent.0 {
        if id == &c.id && current.is_some() && f.covers(lo, hi) {
            return Ok(source_frame_with_media(p, c, lt, cache, Some(f)).0);
        }
    }
    recent.0 = None; // release the previous auxiliary buffer before allocating
    let _permit = DECODER.lock().unwrap_or_else(|e| e.into_inner());
    crate::guard::check();
    let limit = cache
        .decode_budget
        .unwrap_or_else(decode_budget::ordinary_budget);
    let keep_limit = (limit / 4).min(RECENT_BYTES);
    let canvas = (p.width as usize)
        .saturating_mul(p.height as usize)
        .saturating_mul(4);
    let per = canvas
        .saturating_mul(if p.color_pipeline.enabled { 5 } else { 1 })
        .max(1);
    let still = is_still_path(path) || path.ends_with(".kimopx");
    let (start, need) = if still { (0, 1) } else { (lo, hi - lo + 1) };
    let max_count = if still {
        1
    } else {
        (total - start).min(NEIGHBOURHOOD).min(keep_limit / per)
    };
    let mut count = need.max(max_count);
    let m = crate::guard::MemProfile::host();
    let allowed = |n| {
        let cost = decode_cost(p, a, path, n);
        cost.heap <= limit
            && memory_plan::decode_wave(
                &[Some(cost)],
                0,
                1,
                m.budget.saturating_sub(m.live),
                m.available.unwrap_or(usize::MAX),
            ) == 1
    };
    if !allowed(count) {
        count = need;
    }
    if !allowed(count) {
        return Err(format!(
            "clip '{}': temporal frames {lo}..={hi} exceed bounded decode admission",
            c.id
        ));
    }
    let frames = decode_grid(p, c, path, start, count, None, false, limit, true)
        .map_err(|e| format!("clip '{}': temporal frames {lo}..={hi}: {e}", c.id))?;
    if !frames.covers(lo, hi) {
        return Err(format!("clip '{}': temporal frames {lo}..={hi} unavailable (decoded {} starting at {}); no edge-frame substitution",c.id,frames.len(),frames.first));
    }
    let output = source_frame_with_media(p, c, lt, cache, Some(&frames)).0;
    if current.is_some() && per.saturating_mul(frames.len()) <= keep_limit {
        recent.0 = Some((c.id.clone(), frames));
    }
    Ok(output)
}

pub(super) fn contains_windowed_source(tracks: &[Track]) -> bool {
    tracks
        .iter()
        .flat_map(|t| &t.clips)
        .any(|c| match &c.source {
            Source::Media { .. } | Source::Code(_) => true,
            Source::Precomp { tracks } => contains_windowed_source(tracks),
            _ => false,
        })
}

fn nested_uses_proxy(p: &Project, tracks: &[Track], cache: &Cache) -> bool {
    tracks
        .iter()
        .flat_map(|t| &t.clips)
        .any(|c| match &c.source {
            Source::Media { asset } => p
                .assets
                .get(asset)
                .zip(cache.frames.get(&c.id))
                .is_some_and(|(a, (_, _, o))| o.path != p.resolve(&a.path)),
            Source::Precomp { tracks } => nested_uses_proxy(p, tracks, cache),
            _ => false,
        })
}

/// A native driver/matte in a prefix may render another clip (including its
/// own dependencies). Use the real sequence planner at the requested instant,
/// rather than pretending the donor's present-time buffer applies there.
pub(crate) fn temporal_scoped_cache(p: &Project, t: f64, cache: &Cache) -> Result<Cache, String> {
    if nested_uses_proxy(p, &p.tracks, cache) {
        return Err("temporal sequence dependencies need original-media preview or export; not mixing proxy and original pictures".into());
    }
    let mut windows = Cache::new();
    windows.decode_budget = cache.decode_budget;
    windows.temporal_scope = true;
    windows.export_mode = cache.export_mode;
    let _permit = DECODER.lock().unwrap_or_else(|e| e.into_inner());
    prepare_window(p, &mut windows, t, t, 1, false, false)?;
    Ok(windows)
}

pub(crate) fn temporal_needs_scoped_cache(
    p: &Project,
    effs: &[Effect],
    mask: Option<&Mask>,
) -> bool {
    let driven = effs.iter().any(|e| {
        crate::layerfx::driven(e) || keyer_aux_fx(e) || e.strings.contains_key("mask_layer")
    });
    let mask_driver = mask.is_some_and(|m| {
        m.matte.is_some()
            || m.layers
                .iter()
                .any(|l| l.enabled && l.strings.contains_key("ref_clip"))
    });
    (driven || mask_driver) && contains_windowed_source(&p.tracks)
}
