//! Author real source-handle overlaps on the existing sample-level clip
//! mixer. Analyze the exact two native PCM windows; retain picture geometry
//! and freeze the chosen per-edge correlation-power law in the project.
use super::kit::*;
use crate::audio::crossfade::{measure, Measure};
use crate::audio::wave_window::WaveFile;
use crate::model::{Audio, Clip, FadeLaw, Project, Source, TimeMode, Track};
use std::path::Path;

const SR: f64 = 48000.;
#[derive(Clone, Copy)]
struct Pair {
    track: usize,
    left: usize,
    right: usize,
}
fn locate(p: &Project, id: &str) -> Result<(usize, usize), String> {
    let mut it = p
        .tracks
        .iter()
        .enumerate()
        .flat_map(|(t, tr)| {
            tr.clips
                .iter()
                .enumerate()
                .map(move |(c, clip)| (t, c, clip))
        })
        .filter(|(_, _, c)| c.id == id);
    let (t, c, _) = it
        .next()
        .ok_or_else(|| format!("missing top-level audio clip '{id}'"))?;
    if it.next().is_some() {
        return Err("ambiguous crossfade clip identity".into());
    }
    Ok((t, c))
}
fn pair(p: &Project, a: &Value) -> Result<Pair, String> {
    let (track, left) = locate(p, str_arg(a, "left_clip_id")?)?;
    let (t, right) = locate(p, str_arg(a, "right_clip_id")?)?;
    if t != track || left == right {
        return Err("crossfade requires two distinct clips on the same track".into());
    }
    let tr = &p.tracks[track];
    if tr.locked {
        return Err("crossfade track is locked".into());
    }
    let l = &tr.clips[left];
    let r = &tr.clips[right];
    if crate::av_link::is_member(p, &l.id) || crate::av_link::is_member(p, &r.id) {
        return Err("crossfade cannot independently edit linked A/V members; unlink or print dedicated audio first".into());
    }
    if p.editorial.multicams.values().any(|m| {
        m.track_id == tr.id
            || m.generated_ids
                .values()
                .any(|id| id == &l.id || id == &r.id)
    }) {
        return Err(
            "crossfade refuses multicam-managed clips; flatten to dedicated audio first".into(),
        );
    }
    if ticks(l.start, "left timeline start")?.checked_add(ticks(l.duration, "left duration")?)
        != Some(ticks(r.start, "right timeline start")?)
    {
        return Err("crossfade clips must meet at one exact 48 kHz sample cut".into());
    }
    Ok(Pair { track, left, right })
}
fn ticks(t: f64, name: &str) -> Result<u64, String> {
    let n = t * SR;
    if !n.is_finite()
        || n < 0.
        || n > 48000. * 86400. * 30.
        // The ordinary stereo mix floors genuine fractions after its
        // own ULP snap. Admission must be precisely that same lattice,
        // even though native discrete sampling has a looser tolerance.
        || crate::audio::snap_sample(n) != n.round()
    {
        return Err(format!(
            "crossfade {name} must already be on the exact 48 kHz sample lattice"
        ));
    }
    Ok(n.round() as u64)
}
fn facing_neutral(l: &Audio, r: &Audio) -> bool {
    l.tail == 0.
        && l.fade_out == 0.
        && l.fade_out_offset == 0.
        && l.fade_out_law.is_none()
        && r.lead == 0.
        && r.fade_in == 0.
        && r.fade_in_offset == 0.
        && r.fade_in_law.is_none()
}
/// Only this recognizable pair of typed edges can be automatically replaced
/// or cleared. Do not destroy an independent fade, split edit or trimmed
/// transition which no longer describes the same overlap.
fn paired(l: &Audio, r: &Audio) -> bool {
    if l.fade_out_law.is_none()
        || l.fade_out_law != r.fade_in_law
        || l.fade_out_offset != 0.
        || r.fade_in_offset != 0.
    {
        return false;
    }
    let Ok(a) = ticks(l.tail, "tail") else {
        return false;
    };
    let Ok(b) = ticks(r.lead, "lead") else {
        return false;
    };
    let Ok(f) = ticks(l.fade_out, "fade out") else {
        return false;
    };
    f >= 2 && a.checked_add(b) == Some(f) && ticks(r.fade_in, "fade in") == Ok(f)
}
fn clear_fields(tr: &mut Track, idx: Pair) {
    let l = &mut tr.cm(idx.left).audio;
    l.tail = 0.;
    l.fade_out = 0.;
    l.fade_out_offset = 0.;
    l.fade_out_law = None;
    let r = &mut tr.cm(idx.right).audio;
    r.lead = 0.;
    r.fade_in = 0.;
    r.fade_in_offset = 0.;
    r.fade_in_law = None;
}
fn prepare_facing(p: &mut Project, idx: Pair) -> Result<bool, String> {
    let tr = &p.tracks[idx.track];
    let l = &tr.clips[idx.left].audio;
    let r = &tr.clips[idx.right].audio;
    if facing_neutral(l, r) {
        return Ok(false);
    }
    if !paired(l, r) {
        return Err("crossfade facing edges already have a different fade or split edit; clear them explicitly first".into());
    }
    clear_fields(&mut p.tracks[idx.track], idx);
    Ok(true)
}
fn count(a: &Value, key: &str) -> Result<u64, String> {
    a.get(key)
        .and_then(Value::as_u64)
        .filter(|v| *v <= 96000)
        .ok_or_else(|| format!("{key} must be an integer 0..96000"))
}
fn neutral_source(c: &Clip) -> Result<(&str, f64), String> {
    let Source::Media { asset } = &c.source else {
        return Err("crossfade requires standalone native PCM WAVE media clips".into());
    };
    if c.speed != 1. || c.retimed() || !matches!(c.time_mode, TimeMode::Normal) || c.audio.mute {
        return Err(format!(
            "clip '{}': crossfade requires unmuted normal 1x media without remapping",
            c.id
        ));
    }
    let a = &c.audio;
    for p in [&a.volume, &a.duck_gain] {
        if !p.base.is_finite()
            || !(0. ..=4.).contains(&p.base)
            || !p.keys.is_empty()
            || !p.expr.is_empty()
        {
            return Err(format!(
                "clip '{}': crossfade analysis requires static nonnegative clip volume/duck gain",
                c.id
            ));
        }
    }
    for x in [
        a.fade_in,
        a.fade_out,
        a.fade_in_offset,
        a.fade_out_offset,
        a.lead,
        a.tail,
    ] {
        if !x.is_finite() {
            return Err("nonfinite existing audio fade/split edit".into());
        }
    }
    if a.fade_in < 0. || a.fade_out < 0. {
        return Err("negative existing audio fade duration".into());
    }
    let mut actual = serde_json::to_value(a).map_err(|e| e.to_string())?;
    let mut default = serde_json::to_value(Audio::default()).map_err(|e| e.to_string())?;
    for v in [&mut actual, &mut default] {
        for k in [
            "fade_curve",
            "fade_in_law",
            "fade_out_law",
            "fade_in_offset",
            "fade_out_offset",
            "lead",
            "tail",
            "fade_in",
            "fade_out",
            "volume",
            "duck_gain",
        ] {
            v.as_object_mut().ok_or("invalid audio")?.remove(k);
        }
    }
    if actual != default {
        return Err(format!("clip '{}': crossfade requires neutral per-clip pan, pitch, filters and processors; render sound first",c.id));
    }
    Ok((asset, a.volume.base * a.duck_gain.base))
}
fn wave(p: &Project, id: &str) -> Result<WaveFile, String> {
    crate::media_pins::verify_asset(p, id)?;
    let asset = p.assets.get(id).ok_or("missing crossfade source asset")?;
    WaveFile::open(Path::new(&p.resolve(&asset.path)))
}
fn law(a: &Value, m: &Measure) -> Result<FadeLaw, String> {
    match a
        .get("law")
        .map_or(Ok("auto"), |v| v.as_str().ok_or("law must be a string"))?
    {
        "linear" => Ok(FadeLaw::Linear),
        "equal_power" => Ok(FadeLaw::EqualPower),
        "auto" => {
            if m.negative {
                return Err("strongly anti-correlated crossfade handles can cancel: inspect/fix source polarity or explicitly choose a fade law".into());
            }
            Ok(FadeLaw::CorrelationPower {
                correlation: m.correlation.unwrap_or(0.).clamp(0., 1.),
            })
        }
        _ => Err("crossfade law must be auto, linear or equal_power".into()),
    }
}
fn plan(
    p: &Project,
    idx: Pair,
    a: &Value,
    replacing: bool,
    inspection: bool,
) -> Result<(Value, Option<FadeLaw>), String> {
    let before = count(a, "before_samples")?;
    let after = count(a, "after_samples")?;
    let n = before + after;
    if !(2..=96000).contains(&n) {
        return Err("crossfade overlap must be 2..96000 samples (up to two seconds)".into());
    }
    let tr = &p.tracks[idx.track];
    let l = &tr.clips[idx.left];
    let r = &tr.clips[idx.right];
    let (la, gl) = neutral_source(l)?;
    let (ra, gr) = neutral_source(r)?;
    let ld = ticks(l.duration, "left duration")?;
    let rd = ticks(r.duration, "right duration")?;
    let cut = ticks(r.start, "cut")?;
    if ld < before || rd < after {
        return Err("crossfade overlap exceeds one of the original clip durations".into());
    }
    let begin = cut
        .checked_sub(before)
        .ok_or("crossfade starts before timeline")?;
    let end = cut
        .checked_add(after)
        .ok_or("crossfade timeline overflow")?;
    let li = ticks(l.in_point, "left source in-point")?;
    let ri = ticks(r.in_point, "right source in-point")?;
    let left_start = li
        .checked_add(ld - before)
        .ok_or("crossfade left source overflow")?;
    let right_start = ri
        .checked_sub(before)
        .ok_or("crossfade incoming source has insufficient handle before its in-point")?;
    // Predict the actual existing mixer audio_view after the overlap is
    // authored. Refuse source-origin clamps or conflicting opposite fades.
    let mut lc = (**l).clone();
    let mut rc = (**r).clone();
    lc.audio.tail = after as f64 / SR;
    rc.audio.lead = before as f64 / SR;
    let (lv, _) = crate::audio::audio_view(&lc);
    let (rv, _) = crate::audio::audio_view(&rc);
    if ticks(lv.start + lv.duration, "extended left audio end")? != end
        || ticks(rv.start, "extended right audio start")? != begin
        || ticks(rv.in_point, "extended incoming source start")? != right_start
        || ticks(lv.start, "left audio start")? > begin
        || ticks(rv.start + rv.duration, "right audio end")? < end
        || ticks(lv.in_point, "left audio source start")?
            .checked_add(begin - ticks(lv.start, "left audio start")?)
            != Some(left_start)
    {
        return Err(
            "crossfade existing split edits cannot preserve the exact overlapping audio clock"
                .into(),
        );
    }
    let b = begin as f64 / SR;
    let e = end as f64 / SR;
    if l.audio.fade_in > 0.
        && lv.start + (l.audio.fade_in - l.audio.fade_in_offset).max(0.) > b + 1e-10
        || r.audio.fade_out > 0.
            && rv.start + rv.duration - (r.audio.fade_out - r.audio.fade_out_offset).max(0.)
                < e - 1e-10
    {
        return Err("crossfade would intersect the opposite fade on one of the clips".into());
    }
    for (i, c) in tr.clips.iter().enumerate() {
        if i == idx.left
            || i == idx.right
            || c.audio.mute
            || !matches!(c.source, Source::Media { .. } | Source::Precomp { .. })
        {
            continue;
        }
        let (v, _) = crate::audio::audio_view(c);
        if v.start < e - 1e-10 && v.start + v.duration > b + 1e-10 {
            return Err("crossfade overlaps a third potential audio clip on this track".into());
        }
    }
    let mut lf = wave(p, la)?;
    let mut rf = wave(p, ra)?;
    // Original clip spans, pre-existing opposite audio split handles,
    // and newly authored overlap all belong to real source samples.
    if li.checked_add(ld).is_none_or(|x| x > lf.frames)
        || ri.checked_add(rd).is_none_or(|x| x > rf.frames)
        || ticks(lv.in_point, "left source start")?
            .checked_add(ticks(lv.duration, "left audio duration")?)
            .is_none_or(|x| x > lf.frames)
        || ticks(rv.in_point, "right source start")?
            .checked_add(ticks(rv.duration, "right audio duration")?)
            .is_none_or(|x| x > rf.frames)
    {
        return Err("crossfade has insufficient actual PCM source handle".into());
    }
    lf.window(left_start, n)?;
    rf.window(right_start, n)?;
    let channels = lf.channels;
    let m = measure(&mut lf, &mut rf, n, gl, gr)?;
    let selected_law = match law(a, &m) {
        Ok(l) => Some(l),
        Err(_)
            if inspection
                && m.negative
                && a.get("law").is_none_or(|v| v.as_str() == Some("auto")) =>
        {
            None
        }
        Err(e) => return Err(e),
    };
    let mut warnings = Vec::new();
    if m.negative {
        warnings.push("strong negative correlation may cause destructive cancellation; auto refuses authoring");
    } else if m.correlation.is_some_and(|v| v < 0.) {
        warnings.push("negative correlation is not boosted; cancellation may still occur");
    }
    if m.rms_left == 0. || m.rms_right == 0. {
        warnings.push("one handle is silent; correlation is undefined");
    } else if (20. * (m.rms_left / m.rms_right).log10()).abs() > 3. {
        warnings.push("handle levels differ by more than 3 dB; no gain matching is applied");
    }
    Ok((
        json!({"track_id":tr.id,"left_clip_id":l.id,"right_clip_id":r.id,
        "cut_sample":cut,"overlap_start_sample":begin,"overlap_end_sample":end,
        "before_samples":before,"after_samples":after,"left_source_start_sample":left_start,
        "right_source_start_sample":right_start,"channels":channels,"source_correlation":m.correlation,
        "channel_correlation":m.per_channel,"rms_left":m.rms_left,"rms_right":m.rms_right,
        "law":selected_law,"auto_refused":selected_law.is_none(),"replacing_existing":replacing,"warnings":warnings,
        "note":"Correlation measured from the actual pre-track-mix PCM handles; not a guarantee of equal loudness with unequal levels or nonstationary content."}),
        selected_law,
    ))
}
fn inspect(ss: &mut Session, a: &Value) -> Result<Value, String> {
    let mut p = ss.project.clone();
    let idx = pair(&p, a)?;
    let replacing = prepare_facing(&mut p, idx)?;
    Ok(plan(&p, idx, a, replacing, true)?.0)
}
fn apply(ss: &mut Session, a: &Value) -> Result<Value, String> {
    let mut p = ss.project.clone();
    let idx = pair(&p, a)?;
    let replacing = prepare_facing(&mut p, idx)?;
    let (mut result, law) = plan(&p, idx, a, replacing, false)?;
    let law = law.ok_or("automatic crossfade refused")?;
    let before = count(a, "before_samples")?;
    let after = count(a, "after_samples")?;
    let duration = (before + after) as f64 / SR;
    let tr = &mut p.tracks[idx.track];
    let l = &mut tr.cm(idx.left).audio;
    l.tail = after as f64 / SR;
    l.fade_out = duration;
    l.fade_out_offset = 0.;
    l.fade_out_law = Some(law.clone());
    let r = &mut tr.cm(idx.right).audio;
    r.lead = before as f64 / SR;
    r.fade_in = duration;
    r.fade_in_offset = 0.;
    r.fade_in_law = Some(law);
    crate::guard::check_project(&p, crate::guard::limits())?;
    crate::guard::check();
    ss.project = p;
    result["applied"] = json!(true);
    Ok(result)
}
fn clear(ss: &mut Session, a: &Value) -> Result<Value, String> {
    let mut p = ss.project.clone();
    let idx = pair(&p, a)?;
    let tr = &mut p.tracks[idx.track];
    if !paired(&tr.clips[idx.left].audio, &tr.clips[idx.right].audio) {
        return Err("no matching authored crossfade at these edges; independent edits must be cleared deliberately".into());
    }
    clear_fields(tr, idx);
    crate::guard::check_project(&p, crate::guard::limits())?;
    ss.project = p;
    Ok(json!({"cleared":true}))
}
fn schema() -> Value {
    obj(
        vec![
            ("left_clip_id", s("outgoing top-level audio clip")),
            ("right_clip_id", s("incoming contiguous audio clip")),
            (
                "before_samples",
                json!({"type":"integer","minimum":0,"maximum":96000,"description":"overlap samples before existing cut"}),
            ),
            (
                "after_samples",
                json!({"type":"integer","minimum":0,"maximum":96000,"description":"overlap samples after existing cut; total 2..96000"}),
            ),
            (
                "law",
                json!({"type":"string","enum":["auto","linear","equal_power"],"default":"auto"}),
            ),
        ],
        &[
            "left_clip_id",
            "right_clip_id",
            "before_samples",
            "after_samples",
        ],
    )
}
pub fn commands() -> Vec<Command> {
    vec![
        Command{name:"inspect_audio_crossfade",description:"Analyze two real, sample-exact native PCM WAVE source handles for an audio overlap without editing the timeline. Returns source correlation, levels, chosen per-edge fade law and exact source/timeline sample spans; refuses ambiguous or insufficient handles.",mutates:false,schema:schema(),run:inspect},
        Command{name:"apply_audio_crossfade",description:"Author a true correlation-aware sample-exact audio crossfade across a contiguous PCM WAVE clip cut without moving picture. Uses actual source handles, paired J/L overlap and independent edge fades; default auto chooses a correlation-normalized equal-power law and refuses strong anti-correlation. Exact matching prior pair may be replaced in one edit.",mutates:true,schema:schema(),run:apply},
        Command{name:"clear_audio_crossfade",description:"Clear one still-matching authored audio overlap and paired edge fades, leaving the original clip geometry unchanged. Refuses independent or mismatched edits.",mutates:true,
            schema:obj(vec![("left_clip_id",s("outgoing clip")),("right_clip_id",s("incoming clip"))],&["left_clip_id","right_clip_id"]),run:clear},
    ]
}

#[cfg(test)]
mod clock_tests {
    use super::*;
    #[test]
    fn authored_edges_use_exactly_the_stereo_mixer_lattice() {
        let sample = 48000.0f64;
        let near_below = (sample - 6. * f64::EPSILON * sample) / SR;
        let actual = near_below * SR;
        // Accepted by an 8-epsilon authoring approximation, but the
        // existing stereo mixer correctly preserves this as fractional.
        assert!((actual - sample).abs() <= 8. * f64::EPSILON * sample);
        assert_ne!(crate::audio::snap_sample(actual), sample);
        assert!(ticks(near_below, "test").is_err());
        assert_eq!(ticks(sample / SR, "test").unwrap(), sample as u64);
        for i in [1u64, 19201, 48000, 172800003] {
            assert_eq!(ticks(i as f64 / SR, "test").unwrap(), i);
        }
    }
}
