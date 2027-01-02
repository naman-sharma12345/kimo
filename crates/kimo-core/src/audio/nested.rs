//! A composition is a stereo submix, not a second master. Render its tracks
//! on their local sample clock, then apply the instance clock and envelope
//! before feeding its destination strip. No nested speech leveller or limiter.
use super::{audio_view, conform, source_info, AudioError, SR};
use crate::model::{effective_mute, Clip, Project, Source, Track};
use std::{collections::HashMap, ops::Range};

type Result<T> = std::result::Result<T, AudioError>;

/// Bound recursion even for a project supplied directly by a library caller.
const MAX_DEPTH: usize = 32;
fn depth_ok(depth: usize) -> Result<()> {
    if depth > MAX_DEPTH {
        return Err(AudioError::InvalidInput(
            "nested audio exceeds 32 composition levels".into(),
        ));
    }
    Ok(())
}

fn group_clock(c: &Clip) -> Result<crate::nested_clock::ForwardClock> {
    let clock = crate::nested_clock::ForwardClock::from_clip(c)
        .map_err(|e| AudioError::InvalidInput(format!("nested audio {}: {e}", c.id)))?;
    let a = &c.audio;
    if !(1. / 16. ..=8.).contains(&c.speed)
        || !a.effects.is_empty()
        || a.pitch != 0.
        || a.echo != 0.
        || a.reverse
        || a.highpass != 0.
        || a.lowpass != 0.
        || a.denoise != 0.
        || a.compress
        || a.speech_level != 0.
    {
        return Err(AudioError::InvalidInput(format!("nested audio {}: use a 1/16..8x forward instance without clip inserts, pitch, reverse or temporal processors; print the submix first (volume, pan, duck and fades are supported)",c.id)));
    }
    Ok(clock)
}

fn media_clock(c: &Clip) -> Result<()> {
    if !c.speed.is_finite()
        || c.speed <= 0.
        || !c.in_point.is_finite()
        || c.in_point < 0.
        || !c.start.is_finite()
        || c.start < 0.
        || !c.duration.is_finite()
        || c.duration < 0.
    {
        return Err(AudioError::InvalidInput(format!(
            "invalid nested media clock: {}",
            c.id
        )));
    }
    if c.speed_curve.is_some()
        || c.time_remap.is_some()
        || (!conform::picture_conform(c) && (c.speed != 1. || c.audio.reverse))
    {
        return Err(AudioError::InvalidInput(format!("nested audio {}: this child footage retime requires a printed stem; constant-speed retime belongs on the composition instance",c.id)));
    }
    if conform::picture_conform(c) {
        conform::ReversePlan::new(c)?;
    }
    Ok(())
}

/// Preflight actual streams before a writer can publish a picture-only file.
/// Visual-only branches need no audio clock or sample buffer. Unknown sources
/// are not silence. All strip IDs in legacy groups used to alias outer IDs:
/// such groups cannot safely consume an active strip twice.
#[derive(Default)]
pub(crate) struct Plan {
    streams: HashMap<String, Option<f64>>,
    groups: std::collections::HashSet<usize>,
}
/// Return globally unique mixer identities, including embedded sequence tracks.
fn count_strips<'a>(
    tracks: &'a [Track],
    counts: &mut HashMap<&'a str, usize>,
    depth: usize,
) -> Result<()> {
    depth_ok(depth)?;
    for t in tracks {
        *counts.entry(t.id.as_str()).or_default() += 1;
        for c in &t.clips {
            if let Source::Precomp { tracks, .. } = &c.source {
                count_strips(tracks, counts, depth + 1)?;
            }
        }
    }
    Ok(())
}
pub(crate) fn check_strip_target(p: &Project, id: &str) -> std::result::Result<(), String> {
    let mut counts = HashMap::new();
    count_strips(&p.tracks, &mut counts, 0).map_err(|e| e.to_string())?;
    match counts.get(id){
        None=>Err(format!("no track '{id}'")),Some(1)=>Ok(()),_=>Err(format!("ambiguous nested mixer strip '{id}'; old groups with shared track IDs must be regrouped before changing this strip"))
    }
}
impl Plan {
    pub(super) fn build<'a>(
        p: &Project,
        selected: impl IntoIterator<Item = &'a Track>,
        native: bool,
    ) -> Result<Self> {
        crate::sequence::validate_snapshot(p).map_err(AudioError::InvalidInput)?;
        super::tempo::validate_project(p).map_err(AudioError::InvalidInput)?;
        if native&&p.tracks.iter().flat_map(|t|&t.clips).any(|c|c.audio.tempo_conform.is_some()){
            return Err(AudioError::InvalidInput("clip-local tempo must be printed before native discrete-channel routing".into()));
        }
        fn visit(
            plan: &mut Plan,
            p: &Project,
            c: &Clip,
            depth: usize,
            native: bool,
            counts: &HashMap<&str, usize>,
        ) -> Result<bool> {
            depth_ok(depth)?;
            crate::guard::check();
            if c.audio.mute || c.duration == 0. || conform::picture_hold(c) {
                return Ok(false);
            }
            match &c.source {
                Source::Precomp { tracks, .. } => {
                    let mut heard = false;
                    for t in tracks.iter().filter(|t| !effective_mute(tracks, t)) {
                        let mut feeds = false;
                        for leaf in &t.clips {
                            feeds |= visit(plan, p, leaf, depth + 1, native, counts)?;
                        }
                        if feeds
                            && counts.get(t.id.as_str()).copied().unwrap_or(0) > 1
                            && p.track_mix.get(&t.id).is_some_and(|s| {
                                s.gain_db != 0. || s.pan != 0. || !s.effects.is_empty()
                            })
                        {
                            return Err(AudioError::InvalidInput(format!("nested audio {}: ambiguous legacy mixer strip {} has multiple track owners; assign distinct track IDs or print it first",c.id,t.id)));
                        }
                        heard |= feeds;
                    }
                    if heard {
                        if native {
                            return Err(AudioError::InvalidInput(format!("nested audio {} is stereo; native discrete 5.1 requires a printed multichannel stem or explicit stereo_mix route",c.id)));
                        }
                        group_clock(c)?;
                        plan.groups.insert(c as *const Clip as usize);
                    }
                    Ok(heard)
                }
                Source::Media { asset } if depth > 0 => {
                    // Native discrete preflight runs outside the ordinary
                    // stereo verify_used_audio path. A changed pinned child
                    // might now have no audio; verify before classifying it
                    // as silence, never silently omit its original sound.
                    if native {
                        crate::media_pins::verify_asset(p, asset)?;
                    }
                    let a = p.assets.get(asset).ok_or_else(|| {
                        AudioError::InvalidInput(format!(
                            "nested audio clip {} has missing asset {asset}",
                            c.id
                        ))
                    })?;
                    let path = p.resolve(&a.path);
                    let heard = if let Some(&v) = plan.streams.get(&path) {
                        v
                    } else {
                        let v = match source_info(&path) {
                            Ok(info) => {
                                let tick = info["time_base"]
                                    .as_str()
                                    .and_then(|s| s.split_once('/'))
                                    .and_then(|(a, b)| {
                                        Some(a.parse::<f64>().ok()? / b.parse::<f64>().ok()?)
                                    })
                                    .filter(|v| v.is_finite() && *v > 0.)
                                    .ok_or_else(|| {
                                        AudioError::InvalidInput(format!(
                                            "nested audio clip {} has no usable stream time base",
                                            c.id
                                        ))
                                    })?;
                                // Coarse container timestamp rounding is not evidence of
                                // a discontinuity. Fine time bases identify individual samples.
                                Some(if tick * SR as f64 <= 1.000001 {
                                    0.5 / SR as f64
                                } else {
                                    tick + 0.5 / SR as f64
                                })
                            }
                            Err(AudioError::NoAudioTrack) => None,
                            Err(e) => {
                                return Err(AudioError::DecodeFailed(format!(
                                    "nested audio clip {}: {e}",
                                    c.id
                                )))
                            }
                        };
                        plan.streams.insert(path, v);
                        v
                    };
                    if heard.is_some() {
                        media_clock(c)?;
                    }
                    Ok(heard.is_some())
                }
                _ => Ok(false),
            }
        }
        let mut plan = Self::default();
        let mut counts = HashMap::new();
        if !p.track_mix.is_empty() {
            count_strips(&p.tracks, &mut counts, 0)?;
        }
        for t in selected
            .into_iter()
            .filter(|t| !effective_mute(&p.tracks, t))
        {
            for c in &t.clips {
                if matches!(&c.source, Source::Precomp { .. }) {
                    visit(&mut plan, p, c, 0, native, &counts)?;
                }
            }
        }
        Ok(plan)
    }
    pub(crate) fn audible(&self) -> bool {
        !self.groups.is_empty()
    }
}

pub(crate) fn check_native<'a>(
    p: &Project,
    tracks: impl IntoIterator<Item = &'a Track>,
) -> Result<()> {
    Plan::build(p, tracks, true).map(drop)
}

// Match the historical clip placement lattice (integer stereo frames). Bounds
// are checked before multiplication/allocation, not via a saturating cast.
fn frame(n: f64) -> Result<usize> {
    if !n.is_finite() || n < 0. || n >= usize::MAX as f64 / 16. {
        return Err(AudioError::InvalidInput(
            "audio clock is outside the addressable sample range".into(),
        ));
    }
    Ok(n as usize)
}
// Remove only floating roundoff introduced by converting seconds to samples,
// not a genuine sub-sample edit (e.g. at 30000/1001 fps).
pub(crate) fn snap(x: f64) -> f64 {
    if (x - x.round()).abs() <= 4. * f64::EPSILON * x.abs().max(1.) {
        x.round()
    } else {
        x
    }
}
fn zeros(frames: usize) -> Result<Vec<f32>> {
    let bytes = frames
        .checked_mul(8)
        .ok_or_else(|| AudioError::ResourceLimit("stereo submix size overflow".into()))?;
    let cap = super::strict_audio_cap();
    if bytes > cap {
        return Err(AudioError::ResourceLimit(format!("continuous stereo submix needs {bytes} bytes, exceeds {cap} byte cap; shorten the interval or raise the memory budget")));
    }
    super::reserve_audio(bytes)?;
    Ok(vec![0.; bytes / 4])
}

// Integer unity sampling is a memcpy-equivalent path; other rates are
// zero-phase windowed-sinc tape varispeed (pitch follows speed). Downsampling
// scales cutoff and support together to suppress aliasing. The 512 fractional
// phases share immutable normalized coefficients across the entire instance.
struct Kernel {
    radius: isize,
    phases: Vec<f64>,
}
impl Kernel {
    const PHASES: usize = 512;
    fn new(speed: f64, integral_unity: bool) -> Result<Self> {
        if integral_unity {
            return Ok(Self {
                radius: 0,
                phases: vec![],
            });
        }
        let width = speed.max(1.);
        let radius = (24. * width).ceil() as isize;
        let count = 2 * radius as usize * Self::PHASES;
        super::reserve_audio(count * size_of::<f64>())?;
        let mut phases = Vec::with_capacity(count);
        for ph in 0..Self::PHASES {
            let start = phases.len();
            let u = ph as f64 / Self::PHASES as f64;
            for tap in 1 - radius..=radius {
                let x = tap as f64 - u;
                let theta = std::f64::consts::PI * x / width;
                let w = std::f64::consts::PI * x / radius as f64;
                let win = 0.42 + 0.5 * w.cos() + 0.08 * (2. * w).cos();
                phases.push(if theta == 0. {
                    win
                } else {
                    win * theta.sin() / theta
                });
            }
            let sum: f64 = phases[start..].iter().sum();
            for v in &mut phases[start..] {
                *v /= sum;
            }
        }
        Ok(Self { radius, phases })
    }
    fn read(&self, pcm: &[f32], origin: usize, x: f64) -> [f32; 2] {
        let at = |frame: i64| -> [f32; 2] {
            let Some(i) = usize::try_from(frame)
                .ok()
                .and_then(|i| i.checked_sub(origin))
                .and_then(|i| i.checked_mul(2))
            else {
                return [0.; 2];
            };
            pcm.get(i..i + 2).map(|v| [v[0], v[1]]).unwrap_or([0.; 2])
        };
        if self.radius == 0 {
            return at(x.round() as i64);
        }
        let phase = ((x.fract() * Self::PHASES as f64).round()) as usize;
        let base = x.floor() as i64 + i64::from(phase == Self::PHASES);
        let taps = self.radius as usize * 2;
        let weights = &self.phases[(phase % Self::PHASES) * taps..][..taps];
        let mut out = [0.; 2];
        for (j, w) in weights.iter().enumerate() {
            let v = at(base + 1 - self.radius as i64 + j as i64);
            out[0] += *w * v[0] as f64;
            out[1] += *w * v[1] as f64;
        }
        [out[0] as f32, out[1] as f32]
    }
}

/// Render pre-master tracks in the sequence-local interval. This is the one
/// accumulation path for both checked and strict full mixes, flat or nested.
pub(super) fn tracks(
    p: &Project,
    tracks: &[Track],
    span: Range<usize>,
    plan: &Plan,
    strict: bool,
    depth: usize,
) -> Result<Vec<f32>> {
    tracks_inner(p,tracks,span,plan,strict,depth,false)
}
pub(super) fn tracks_spectral(p:&Project,tracks:&[Track],span:Range<usize>,plan:&Plan)->Result<Vec<f32>>{
    tracks_inner(p,tracks,span,plan,true,0,true)
}
fn tracks_inner(
    p:&Project,tracks:&[Track],span:Range<usize>,plan:&Plan,strict:bool,depth:usize,spectral_exact:bool
)->Result<Vec<f32>>{
    depth_ok(depth)?;
    let mut out = zeros(span.len())?;
    for t in tracks.iter().filter(|t| !effective_mute(tracks, t)) {
        let strip = p
            .track_mix
            .get(&t.id)
            .filter(|s| s.gain_db != 0. || s.pan != 0. || !s.effects.is_empty());
        // Inserts may have memory or lookahead. Compute the whole sequence
        // stem, then crop, rather than resetting an insert at a source trim.
        let whole = if strip.is_some_and(|s| !s.effects.is_empty()) {
            let end = tracks
                .iter()
                .flat_map(|t| &t.clips)
                .map(|c| {
                    if depth == 0 || c.audio.mute {
                        c.start + c.duration
                    } else {
                        let (v, _) = audio_view(c);
                        (c.start + c.duration).max(v.start + v.duration)
                    }
                })
                .fold(0., f64::max);
            0..frame((end * SR as f64).ceil())?
        } else {
            span.clone()
        };
        let mut stem = if strip.is_some() {
            zeros(whole.len())?
        } else {
            Vec::new()
        };
        let dst = if strip.is_some() { &mut stem } else { &mut out };
        for original in &t.clips {
            crate::guard::check();
            if original.audio.mute || conform::picture_hold(original) || original.duration == 0. {
                continue;
            }
            if !matches!(
                &original.source,
                Source::Media { .. } | Source::Precomp { .. }
            ) {
                continue;
            }
            // Look up by original borrowed clip identity, before audio_view
            // optionally clones it for a split edit.
            let is_group = matches!(&original.source, Source::Precomp { .. });
            if is_group
                && !plan
                    .groups
                    .contains(&(original.as_ref() as *const Clip as usize))
            {
                continue;
            }
            let transition = if depth==0 {
                crate::av_link::managed_recorder_crossfade_view(p,original).map_err(AudioError::InvalidInput)?
            } else {None};
            if spectral_exact&&(transition.is_some()||is_group||original.audio.lead!=0.||original.audio.tail!=0.){
                return Err(AudioError::InvalidInput("spectral direct PCM refuses managed/nested/J/L clock at render".into()));
            }
            let (v,ko) = match transition.as_ref() {
                Some((v,_)) => (std::borrow::Cow::Borrowed(v),0.),
                None => audio_view(original),
            };
            let c = &*v;
            let linked_sound = depth == 0 && crate::av_link::sound_member(p,&c.id);
            let exact = is_group || depth > 0 || linked_sound;
            // Preserve the legacy floor for genuinely fractional times, but
            // not an erroneous sample-1 at an exactly authored sample edge.
            let start = snap(c.start * SR as f64);
            let off = frame(start)?;
            let phase = if exact { start - off as f64 } else { 0. };
            let (first, last) = if exact {
                (
                    frame(start.ceil())?,
                    frame(snap(start + c.duration * SR as f64).ceil())?,
                )
            } else {
                (off, off + frame(snap(c.duration * SR as f64))?)
            };
            let begin = whole.start.max(first);
            let end = whole.end.min(last);
            if begin >= end {
                continue;
            }
            let mut put = |absolute: usize, src: [f32; 2]| -> Result<()> {
                if absolute % 32768 == 0 {
                    crate::guard::check();
                }
                let i = (absolute - whole.start) * 2;
                super::add_stereo_at_weighted(
                    c,ko,((absolute-off) as f64-phase)/SR as f64,src,&mut dst[i..i+2],
                    transition.as_ref().map_or(1.,|(_,e)|e.gain(absolute)),
                );
                if !dst[i].is_finite() || !dst[i + 1].is_finite() {
                    return Err(AudioError::InvalidInput(format!(
                        "clip {} produced non-finite audio",
                        c.id
                    )));
                }
                Ok(())
            };
            match &original.source {
                Source::Media { asset } => {
                    let Some(a) = p.assets.get(asset) else {
                        if !strict && depth == 0 {
                            continue;
                        }
                        return Err(AudioError::InvalidInput(format!(
                            "clip {} has missing asset {asset}",
                            c.id
                        )));
                    };
                    let path = p.resolve(&a.path);
                    let reviewed_audio = crate::ext::verified_op1a_source::is_audio_member(p, asset);
                    let reviewed_aaf = crate::ext::aaf_tools::verified_external_edit::is_audio_member(p,asset);
                    if !reviewed_audio && !reviewed_aaf && plan.streams.get(&path) == Some(&None) {
                        if spectral_exact{return Err(AudioError::DecodeFailed("spectral verified direct PCM unexpectedly lacks audio".into()));}
                        continue;
                    }
                    let s = if reviewed_aaf {
                        if depth > 0 || spectral_exact {
                            return Err(AudioError::InvalidInput("reviewed AAF sound requires top-level ordinary linked stereo source".into()));
                        }
                        crate::ext::aaf_tools::verified_external_edit::decode_reviewed_audio(p, asset, c)
                    } else if reviewed_audio {
                        if depth > 0 || spectral_exact {
                            return Err(AudioError::InvalidInput("OP1a reviewed linked sound requires top-level ordinary stereo decode".into()));
                        }
                        crate::ext::verified_op1a_source::decode_reviewed_audio(p, asset, c)
                    } else if spectral_exact {
                        super::strict_decode_spectral(&path,c)
                    } else if depth > 0 {
                        let timebase =
                            plan.streams.get(&path).copied().flatten().ok_or_else(|| {
                                AudioError::InvalidInput(format!(
                                    "missing nested audio preflight for {}",
                                    c.id
                                ))
                            })?;
                        decode_child(&path, c, timebase)
                    } else if c.audio.tempo_conform.is_some(){
                        super::tempo::decode_pinned(p,c).map(|d|d.pcm)
                    } else if strict || linked_sound {
                        super::strict_decode(&path, c)
                    } else {
                        super::decode_clip_checked(&path, c)
                    };
                    let s = match s {
                        Ok(s) => s,
                        Err(AudioError::NoAudioTrack) if !spectral_exact => continue,
                        Err(e) => return Err(e),
                    };
                    let source_phase = if depth > 0 && !conform::picture_conform(c) {
                        snap(c.in_point * SR as f64).fract()
                    } else {
                        0.
                    };
                    if phase == source_phase {
                        for i in begin..end.min(off + s.len() / 2) {
                            let k = (i - off) * 2;
                            put(i, [s[k], s[k + 1]])?;
                        }
                    } else {
                        let kernel = Kernel::new(1., false)?;
                        for i in begin..end {
                            put(
                                i,
                                kernel.read(&s, 0, (i - off) as f64 - phase + source_phase),
                            )?;
                        }
                    }
                }
                Source::Precomp {
                    tracks: children, ..
                } => {
                    let clock = group_clock(c)?;
                    let x = |i: usize| {
                        snap(clock.source_sample_at(i - off, SR as u32) - phase * c.speed)
                    };
                    let source0 = x(begin);
                    let unit = c.speed == 1. && (source0 - source0.round()).abs() < 1e-8;
                    let kernel = Kernel::new(c.speed, unit)?;
                    let pad = kernel.radius as usize + 1;
                    // Convolution is zero-extended at the instance's actual
                    // source edit, not at a requested playback-window boundary.
                    let source_in = snap(c.in_point * SR as f64);
                    let source_out = snap(source_in + c.duration * SR as f64 * c.speed);
                    let lo = frame(source0)?
                        .saturating_sub(pad)
                        .max(frame(source_in.floor())?);
                    let hi = (frame(x(end - 1))? + pad + 1).min(frame(source_out.ceil())?);
                    let src = self::tracks(p, children, lo..hi, plan, strict, depth + 1)?;
                    for i in begin..end {
                        put(i, kernel.read(&src, lo, x(i)))?;
                    }
                }
                _ => unreachable!(),
            }
        }
        if let Some(m) = strip {
            crate::editorial::process_pcm_checked(&mut stem, &m.effects)
                .map_err(|e| AudioError::InvalidInput(format!("track {} strip: {e}", t.id)))?;
            let gain = 10f64.powf(m.gain_db / 20.) as f32;
            let pan = m.pan.clamp(-1., 1.);
            let gl = gain * (1. - pan.max(0.)) as f32;
            let gr = gain * (1. + pan.min(0.)) as f32;
            let first = span.start.max(whole.start);
            let last = span.end.min(whole.end);
            for f in first..last {
                if f % 32768 == 0 {
                    crate::guard::check();
                }
                let k = (f - whole.start) * 2;
                let d = (f - span.start) * 2;
                out[d] += stem[k] * gl;
                out[d + 1] += stem[k + 1] * gr;
                if !out[d].is_finite() || !out[d + 1].is_finite() {
                    return Err(AudioError::InvalidInput(format!(
                        "non-finite audio from track {}",
                        t.id
                    )));
                }
            }
        }
    }
    Ok(out)
}

// Clip-domain effects start at the trimmed media sample, not on the untrimmed
// file. Normalizing timestamps before sample-domain trimming preserves delayed
// starts and repairs actual discontinuities in the source clock. A real
// decode failure must never be interpreted as an empty nested track.
fn decode_child(path: &str, c: &Clip, pts_tolerance: f64) -> Result<Vec<f32>> {
    if conform::picture_conform(c) {
        return super::strict_decode(path, c);
    }
    let source_in = snap(c.in_point * SR as f64);
    let start = frame(source_in)?;
    let end = frame(snap(source_in + c.duration * SR as f64).ceil())?;
    let n = end - start;
    if n == 0 {
        return Ok(Vec::new());
    }
    let bytes = n
        .checked_mul(8)
        .ok_or_else(|| AudioError::ResourceLimit("nested source bytes overflow".into()))?;
    if bytes > super::strict_audio_cap() {
        return Err(AudioError::ResourceLimit(
            "nested source exceeds PCM budget".into(),
        ));
    }
    super::reserve_audio(
        bytes
            .checked_mul(2)
            .ok_or_else(|| AudioError::ResourceLimit("nested decode memory overflow".into()))?,
    )?;
    let af=format!("aresample={SR}:async=1:first_pts=0:min_comp={pts_tolerance}:min_hard_comp={pts_tolerance},atrim=start_sample={start}:end_sample={end},asetpts=PTS-STARTPTS,{},atrim=end_sample={n}",super::filter_chain(c));
    let raw = crate::color::process::decode_capture(
        std::process::Command::new("ffmpeg").args([
            "-nostdin",
            "-v",
            "error",
            "-t",
            &(end as f64 / SR as f64 + 1.).to_string(),
            "-i",
            path,
            "-map",
            "0:a:0",
            "-vn",
            "-af",
            &af,
            "-f",
            "f32le",
            "-ac",
            "2",
            "-ar",
            &SR.to_string(),
            "-",
        ]),
        bytes,
        crate::color::process::decode_deadline((end as f64 / SR as f64 * 24.).ceil() as usize),
    )
    .map_err(AudioError::DecodeFailed)?;
    if raw.len() % 8 != 0 {
        return Err(AudioError::DecodeFailed(
            "incomplete nested stereo sample".into(),
        ));
    }
    let mut pcm = Vec::with_capacity(raw.len() / 4);
    for (i, b) in raw.chunks_exact(4).enumerate() {
        if i % 65536 == 0 {
            crate::guard::check();
        }
        let x = f32::from_le_bytes(b.try_into().unwrap());
        if !x.is_finite() {
            return Err(AudioError::DecodeFailed(
                "nonfinite nested source PCM".into(),
            ));
        }
        pcm.push(x);
    }
    crate::editorial::process_pcm_checked(&mut pcm, &c.audio.effects)
        .map_err(AudioError::InvalidInput)?;
    Ok(pcm)
}
