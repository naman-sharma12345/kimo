//! Resolve the actual pictures an effect requests, rather than the distance between
//! those pictures. A cut at frame 100,000 may read frames 17 and 99,999 without
//! keeping the span between them in RAM. Clip-local time and the renderer's own
//! source-index/fit/colour/flow rules are shared with ordinary media rendering.
use super::*;
use std::sync::Mutex;
use std::time::SystemTime;

// A strict buffer's numeric frame index is meaningful only on the exact
// grid that produced it. Reverse addresses source-zero absolute ordinals;
// an independently rated ordinary clip addresses its own trimmed grid.
#[derive(Clone, Copy, PartialEq, Eq)]
struct ExactGrid {
    fps_bits: u64,
    absolute_reverse: bool,
    source_in_bits: u64,
    speed_bits: u64,
}
impl ExactGrid {
    fn for_clip(c: &Clip, fps: f64) -> Self {
        let absolute_reverse = c.reverse_picture.is_some();
        Self {
            fps_bits: fps.to_bits(),
            absolute_reverse,
            source_in_bits: if absolute_reverse {
                0.0f64.to_bits()
            } else {
                c.in_point.to_bits()
            },
            speed_bits: c.speed.to_bits(),
        }
    }
}
#[derive(Clone)]
pub(super) struct Origin {
    pub(super) path: String,
    canonical_grid: bool,
    independent: Option<ExactGrid>,
    stamp: Option<(u64, SystemTime)>,
}

fn stamp(path: &str) -> Option<(u64, SystemTime)> {
    let m = std::fs::metadata(path).ok()?;
    Some((m.len(), m.modified().ok()?))
}

impl Origin {
    pub(super) fn is_independent(&self) -> bool {
        self.independent.is_some()
    }
    pub(super) fn matches_exact(&self, c: &Clip, fps: f64, original: &str) -> bool {
        self.canonical_grid
            && self.path == original
            && self.independent == Some(ExactGrid::for_clip(c, fps))
    }
    pub(super) fn matches_history(&self, original:&str)->bool{
        self.canonical_grid&&self.path==original&&self.stamp.is_some()
    }
    pub(super) fn verify(&self, id: &str) -> Result<(), String> {
        if self.stamp.is_some() && stamp(&self.path) != self.stamp {
            return Err(format!(
                "clip '{id}': temporal source changed since preparation"
            ));
        }
        Ok(())
    }
    /// Capture exactly the metadata used to prepare a decode signature,
    /// rather than taking a new stamp after the pixels were decoded.
    pub(super) fn from_metadata(path:&str,canonical_grid:bool,m:&std::fs::Metadata)->Self{
        Self{path:path.to_owned(),canonical_grid,independent:None,
            stamp:m.modified().ok().map(|t|(m.len(),t))}
    }
    pub(super) fn new(path: &str, canonical_grid: bool) -> Self {
        Self {
            path: path.to_owned(),
            canonical_grid,
            independent: None,
            stamp: stamp(path),
        }
    }
    pub(super) fn with_independent(mut self, independent: bool, c: &Clip, fps: f64) -> Self {
        self.independent = independent.then(|| ExactGrid::for_clip(c, fps));
        self
    }
}

#[derive(Default)]
pub(super) struct Recent(Option<(String, Option<ExactGrid>, Frames)>);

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
    if let Source::Precomp { tracks, .. } = &c.source {
        if contains_windowed_source(tracks) {
            // The source may have been trimmed/slowed. Plan children on the
            // sequence clock, never the parent's project time.
            let when = crate::nested_clock::picture_at_for_scope(p, c, lt)?;
            let sub = super::nested_project(p, c, tracks)?;
            let windows = scoped(&sub, when, cache, sub.fps != p.fps)?;
            let mut fr = render_frame_opts(&sub, when, &windows, true)?;
            if p.v10()
                || windows.independent_rate_scope && super::nested_is_premultiplied(p, tracks)
            {
                unpremultiply(&mut fr);
            }
            return Ok(fr);
        }
    }
    // Current-time layer sprites and silhouettes can be checked out at this
    // exact comp time. Birth-time textures / following emitters need a *set*
    // of historical donor windows, not just the current one. Refuse that
    // combination explicitly instead of changing the particle simulation.
    if matches!(&c.source, Source::Emitter(_) | Source::Particles3D(_))
        && contains_windowed_source(&p.tracks)
    {
        let (driven, historical) = match &c.source {
            Source::Emitter(e) => {
                let layer = e.shape == "layer" && !e.emit_clip.is_empty();
                let collider = e.colliders.iter().any(|d| d.kind == "layer");
                (
                    layer || collider,
                    (layer && e.emit_follow)
                        || e.colliders.iter().any(|d| d.kind == "layer" && d.follow),
                )
            }
            Source::Particles3D(e) => {
                let layer = e.sprite.kind == "layer" && !e.sprite.clip_id.is_empty();
                (layer, layer && e.sprite.texture_time == "birth")
            }
            _ => (false, false),
        };
        if historical {
            return Err("temporal particle-source history over windowed media is unsupported; pre-render the simulation first".into());
        }
        if driven {
            let when = c.start + c.display_time_at_fps(lt, p.fps);
            let scoped = temporal_scoped_cache(p, when, cache)?;
            return Ok(source_frame(p, c, lt, &scoped));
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
            let windows = temporal_scoped_cache(p, c.start + lt, cache)?;
            if !windows
                .code
                .get(&c.id)
                .is_some_and(|(_, _, slots)| slots.contains_key(&i))
            {
                return Err(format!(
                    "clip '{}': code frame {i} unavailable for temporal sampling",
                    c.id
                ));
            }
            return Ok(source_frame(p, c, lt, &windows));
        }
    }
    let Source::Media { asset } = &c.source else {
        return source_frame_h_checked(p, c, lt, cache).map(|(f, _)| f);
    };
    let a = p
        .assets
        .get(asset)
        .ok_or_else(|| format!("temporal source asset '{asset}' missing"))?;
    if a.width == 0 || c.props.get("audio_only").is_some_and(|pr| pr.at(0.) >= 0.5) {
        return Ok(Frame::new(p.width as usize, p.height as usize));
    }
    let current = cache.frames.get(&c.id);
    let origin = current
        .map(|(_, _, o)| o)
        .or_else(|| cache.temporal_pins.get(&c.id));
    let original = p.resolve(&a.path);
    crate::media_pins::spare_or_prepared(p, asset, &cache.media_verified)?;
    let path = origin.map(|o| o.path.as_str()).unwrap_or(&original);
    let independent = c.reverse_picture.is_some()
        || super::independent_rate_active()
        || cache.independent_rate_scope
        || (cache.size.2 > 0. && p.fps != cache.size.2)
        || origin.is_some_and(|o| o.is_independent());
    if (p.editorial.pinned_media.contains_key(asset) || independent) && path != original {
        return Err("pinned original cannot use temporal proxy media".into());
    }
    let still = is_still_path(path) || path.ends_with(".kimopx");
    let (lo, hi, total) = if still {
        (0, 0, 1)
    } else {
        request(c, lt, p.fps)?
    };
    let exact_grid = independent.then(|| ExactGrid::for_clip(c, p.fps));
    if let Some((_, f, o)) = current {
        if (f.still || o.canonical_grid)
            && f.covers(lo, hi)
            && (!independent || o.matches_exact(c, p.fps, &original))
        {
            return Ok(source_frame_with_media(p, c, lt, cache, Some(f)).0);
        }
    }
    if let Some(o) = origin {
        o.verify(&c.id)?;
    }
    let mut recent = cache.temporal.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((id, grid, f)) = &recent.0 {
        if id == &c.id && *grid == exact_grid && current.is_some() && f.covers(lo, hi) {
            return Ok(source_frame_with_media(p, c, lt, cache, Some(f)).0);
        }
    }
    recent.0 = None; // release the previous auxiliary buffer before allocating
    let _permit = DECODER.lock().unwrap_or_else(|e| e.into_inner());
    crate::guard::check();
    let canvas = (p.width as usize)
        .saturating_mul(p.height as usize)
        .saturating_mul(4);
    let per = canvas
        .saturating_mul(if p.color_pipeline.enabled { 5 } else { 1 })
        .max(1);
    let (start, need) = if still { (0, 1) } else { (lo, hi - lo + 1) };
    // Match actual native-plane admission as well as Rust heap scratch. A
    // four-frame HFR/managed lookup must not fail just because optional
    // prefetch would be too large. Defaults may expand only to the same
    // fraction of the heap allowed for ordinary/export picture windows.
    let request_bytes = decode_budget::single_decode_request(
        canvas,
        p.color_pipeline.enabled,
        p.color_pipeline.linear_resample,
        path,
        a.width,
        a.height,
    );
    let minimum = request_bytes
        .saturating_mul(need)
        .max(decode_cost(p, a, path, need).heap);
    let limit = cache.decode_budget.unwrap_or_else(|| {
        decode_budget::budget_for_need(
            decode_budget::ordinary_budget(),
            decode_budget::effective_heap(),
            cache.export_mode,
            minimum,
        )
    });
    let keep_limit = (limit / 4).min(RECENT_BYTES);
    let max_count = if still {
        1
    } else {
        (total - start).min(NEIGHBOURHOOD).min(keep_limit / per)
    };
    let mut count = need.max(max_count);
    let m = crate::guard::MemProfile::host();
    let allowed = |n| {
        let cost = decode_cost(p, a, path, n);
        cost.heap.max(request_bytes.saturating_mul(n)) <= limit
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
    let frames = decode_grid_at(
        p,
        c,
        path,
        start,
        count,
        None,
        false,
        limit,
        true,
        p.fps,
        independent,
    )
    .map_err(|e| format!("clip '{}': temporal frames {lo}..={hi}: {e}", c.id))?;
    if !frames.covers(lo, hi) {
        return Err(format!("clip '{}': temporal frames {lo}..={hi} unavailable (decoded {} starting at {}); no edge-frame substitution",c.id,frames.len(),frames.first));
    }
    if let Some(o) = origin {
        o.verify(&c.id)?;
    }
    let output = source_frame_with_media(p, c, lt, cache, Some(&frames)).0;
    if current.is_some() && per.saturating_mul(frames.len()) <= keep_limit {
        recent.0 = Some((c.id.clone(), exact_grid, frames));
    }
    Ok(output)
}

pub(super) fn contains_windowed_source(tracks: &[Track]) -> bool {
    tracks
        .iter()
        .flat_map(|t| &t.clips)
        .any(|c| match &c.source {
            Source::Media { .. } | Source::Code(_) => true,
            Source::Precomp { tracks, .. } => contains_windowed_source(tracks),
            _ => false,
        })
}

/// A native driver/matte in a prefix may render another clip (including its
/// own dependencies). Use the real sequence planner at the requested instant,
/// rather than pretending the donor's present-time buffer applies there.
pub(crate) fn temporal_scoped_cache(p: &Project, t: f64, cache: &Cache) -> Result<Cache, String> {
    scoped(p, t, cache, false)
}
fn scoped(p: &Project, t: f64, cache: &Cache, independent: bool) -> Result<Cache, String> {
    let mut windows = Cache::new();
    // Preserve the exact file selected in the caller, including a draft's
    // validated proxy, or a proxy decode that already fell back to original.
    // No asset substitution/fallback is allowed inside this checkout.
    windows.temporal_pins = cache.temporal_pins.clone();
    windows.media_verified = cache.media_verified.clone();
    windows.temporal_pins.extend(
        cache
            .frames
            .iter()
            .map(|(id, (_, _, o))| (id.clone(), o.clone())),
    );
    windows.decode_budget = cache.decode_budget;
    windows.temporal_scope = true;
    windows.independent_rate_scope = independent
        || super::independent_rate_active()
        || cache.independent_rate_scope
        || (cache.size.2 > 0. && p.fps != cache.size.2);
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
        crate::layerfx::driven(e)
            || keyer_aux_fx(e)
            || e.strings.contains_key("mask_layer")
            || (e.kind == "lens_flare" && e.strings.contains_key("occluder"))
    });
    let mask_driver = mask.is_some_and(|m| {
        m.matte.is_some()
            || m.layers
                .iter()
                .any(|l| l.enabled && l.strings.contains_key("ref_clip"))
    });
    (driven || mask_driver) && contains_windowed_source(&p.tracks)
}
