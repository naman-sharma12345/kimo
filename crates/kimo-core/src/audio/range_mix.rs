//! Exact interval mixing for ordinary 48 kHz exports. All positions are absolute
//! stereo frames; no time-shifted project, guessed preroll or independent-chunk
//! limiter. Stateful/global processors still go through the reference mixer.
use super::{audio_view, conform, filter_chain, limiter, mix_validated, validate_project_audio, source_info, AudioError, SR};
#[cfg(test)]
use super::{mix,mix_checked};
use crate::model::{effective_mute, Clip, Project, Source};
use std::{collections::HashSet, ops::Range, process::Command};
mod islands;

fn bytes(frames: usize) -> Result<usize, String> {
    frames
        .checked_mul(2 * size_of::<f32>())
        .ok_or_else(|| "audio range size overflow".into())
}
fn clock(seconds: f64, ceil: bool) -> Result<usize, String> {
    let n = super::snap_sample(seconds * SR as f64);
    if !n.is_finite() || n < 0.0 || n >= usize::MAX as f64 / 8.0 {
        return Err("audio time outside addressable range".into());
    }
    Ok(if ceil { n.ceil() as usize } else { n as usize })
}
pub(super) fn budget() -> usize {
    let profile = crate::guard::MemProfile::host();
    let session = crate::guard::effective_limits().memory_bytes as usize;
    session
        .min(profile.budget)
        .saturating_sub(profile.live)
        .min(profile.available.unwrap_or(usize::MAX))
}
fn audible<'a>(p: &'a Project) -> impl Iterator<Item = (&'a Clip, &'a str)> + 'a {
    p.tracks
        .iter()
        .filter(|t| !effective_mute(&p.tracks, t))
        .flat_map(|t| {
            t.clips.iter().filter_map(|c| match &c.source {
                Source::Media { asset } if !c.audio.mute && !conform::picture_hold(c) => {
                    // Native KIMOPX is the engine's header + finite RGBA
                    // float words, never an FFmpeg audio-bearing container.
                    // Match the exact native picture and audio pin policy.
                    // Do not classify arbitrary FFmpeg paths/extensions as
                    // silent: an unknown or failed stream probe must still
                    // surface the normal strict sparse-decode error.
                    p.assets.get(asset).filter(|a| {
                        let native_picture=a.path.ends_with(".kimopx")
                            && !c.props.get("audio_only").is_some_and(|q|q.at(0.)>=0.5)
                            && c.audio.tempo_conform.is_none()
                            && !crate::av_link::sound_member(p,&c.id);
                        // An explicit sound-only/tempo/linked sound route
                        // must still validate/decode rather than silently
                        // accept a misdeclared native picture source.
                        !native_picture
                    }).map(|a| (&**c, a.path.as_str()))
                }
                _ => None,
            })
        })
}
fn ordinary(c: &Clip) -> bool {
    if c.audio.tempo_conform.is_some(){return super::tempo::Plan::new(c).is_ok()}
    if conform::picture_conform(c) { return conform::ReversePlan::new(c).is_ok(); }
    c.speed == 1.0
        && c.time_remap.is_none()
        && c.audio.effects.is_empty()
        && c.audio.echo == 0.0
        && !c.audio.reverse
        && c.audio.pitch == 0.0
        && c.audio.highpass == 0.0
        && c.audio.lowpass == 0.0
        && c.audio.denoise == 0.0
        && !c.audio.compress
        && c.audio.speech_level == 0.0
}
// Same input seek, duration, processing and 48 kHz conversion as legacy
// decode_clip. Do NOT substitute strict_decode's different seek policy here.
fn decode(path: &str, c: &Clip, cap: usize) -> Result<Vec<u8>, String> {
    let mut cmd = Command::new("ffmpeg");
    cmd.args([
        "-v",
        "error",
        "-ss",
        &c.in_point.to_string(),
        "-t",
        &c.duration.to_string(),
        "-i",
        path,
        "-vn",
        "-af",
        &filter_chain(c),
        "-f",
        "f32le",
        "-ac",
        "2",
        "-ar",
        &SR.to_string(),
        "-",
    ]);
    match crate::color::process::decode_capture(
        &mut cmd,
        cap,
        crate::color::process::decode_deadline(c.duration.ceil() as usize * 24),
    ) {
        Ok(raw) if raw.len() % 8 == 0 => Ok(raw),
        Ok(_) => Err("incomplete stereo PCM frame".into()),
        Err(_) if matches!(source_info(path), Err(AudioError::NoAudioTrack)) => Ok(Vec::new()),
        Err(e) => Err(format!("audio range decode failed for {path}: {e}")),
    }
}
fn trim(mut pcm: Vec<f32>, origin: usize, wanted: Range<usize>) -> Vec<f32> {
    pcm.truncate((wanted.end - origin).saturating_mul(2));
    let skip = (wanted.start - origin).saturating_mul(2).min(pcm.len());
    pcm.drain(..skip);
    pcm.resize(wanted.len() * 2, 0.0);
    pcm
}
/// Empty timelines and muted/picture-only edits do not need a zero-valued
/// movie-length PCM allocation merely to decide that there is nothing to mux.
pub(crate) fn mix_for_mux(p: &Project, range: Range<usize>) -> Result<Option<Vec<f32>>, String> {
    Ok(mix_for_studio(p, range)?.filter(|pcm| pcm.iter().any(|v| v.abs() > 1e-6)))
}
/// Studio PCM masters retain quiet signals below the legacy mux's silence
/// threshold. Only structurally silent timelines use an implicit zero track.
pub(crate) fn mix_for_studio(p: &Project, range: Range<usize>) -> Result<Option<Vec<f32>>, String> {
    let plan=validate_project_audio(p).map_err(|e|e.to_string())?;
    crate::guard::check();
    if !plan.audible() && p.track_mix.is_empty() && p.master_speech_level <= 0.0 && audible(p).next().is_none() {
        return Ok(None);
    }
    Ok(Some(mix_range_validated(p, range,&plan)?))
}
/// For a program-wide processor do not approximate its state. Retain the
/// reference path when the timeline/stems fit, otherwise fail before mixing.
fn reference(
    p: &Project,
    total: usize,
    wanted: Range<usize>,
    available: usize,
    plan: &super::nested::Plan,
) -> Result<Vec<f32>, String> {
    let copies = if p.master_speech_level > 0.0 {
        8
    } else if !p.track_mix.is_empty() {
        3
    } else {
        1
    };
    let need = bytes(total.max(wanted.len()))?
        .checked_mul(copies)
        .ok_or("audio memory estimate overflow")?;
    // The legacy decoder simultaneously owns raw bytes, stereo PCM and (for
    // some processors) temporary planes. A small timeline with one long
    // remapped source is not automatically a small reference decode.
    let mut largest_source = 0;
    for (clip, _) in audible(p) {
        let transition=crate::av_link::managed_recorder_crossfade_view(p,clip)?;
        let (v,_) = match transition.as_ref() {
            Some((v,_))=>(std::borrow::Cow::Borrowed(v),0.),
            None=>audio_view(clip),
        };
        if !v.speed.is_finite() || v.speed <= 0.0 {
            return Err("audio reference mix requires a positive finite clip speed".into());
        }
        let mut span = v.duration.max(if v.time_remap.is_some() {
            v.remap_span(0.0, v.duration).1 + 0.05
        } else {
            0.0
        });
        // FFmpeg may produce an echo/delay tail even when we mix only c.duration.
        span += v.audio.echo.max(0.0) + 1.0;
        for effect in &v.audio.effects {
            match effect {
                crate::editorial::AudioEffect::Delay { delay_ms, .. } => {
                    span += delay_ms.max(0.0) * 0.004
                }
                crate::editorial::AudioEffect::Chorus {
                    delay_ms, depth_ms, ..
                } => span += (delay_ms.abs() + depth_ms.abs()) * 0.004,
                _ => {}
            }
        }
        let reviewed_audio = matches!(&clip.source, Source::Media { asset } if crate::ext::verified_op1a_source::is_audio_member(p, asset)||crate::ext::aaf_tools::verified_external_edit::is_audio_member(p,asset));
        if crate::av_link::sound_member(p,&clip.id) || reviewed_audio { span += v.in_point+2.; }
        let mut source_need = bytes(clock(span, true)?)?.saturating_mul(4);
        if reviewed_audio { source_need = source_need.saturating_add(128*1920*6+44); }
        if let Some(native) = &v.audio.native_pcm_clock {
            let samples = clock(v.duration, true)?;
            // Original immutable byte snapshot, exact native FIR window,
            // decoded stereo buffer. No legacy seek estimate may omit these.
            source_need = (native.bytes as usize).saturating_add(samples.saturating_mul(if native.rate == 96000 { 40 } else { 8 })).saturating_add(8192);
        } else if v.audio.tempo_conform.is_some() {
            source_need=super::tempo::Plan::new(&v).and_then(|p|p.working_bytes()).map_err(|e|e.to_string())?;
        } else if conform::picture_conform(&v) {
            if let Ok(plan) = conform::ReversePlan::new(&v) {
                source_need = plan.decode_bytes().map_err(|e|e.to_string())?
                    .checked_add(bytes(clock(v.duration,true)?)?).ok_or("reverse PCM estimate overflow")?;
            }
        }
        largest_source = largest_source.max(source_need);
    }
    let need = need.saturating_add(largest_source);
    if need > available {
        return Err(format!("audio range requires a continuous reference mix (~{} MiB of timeline buffers; {} MiB available); raise the memory limit or render picture only", need >> 20, available >> 20));
    }
    crate::guard::reserve(need);
    Ok(trim(mix_validated(p,plan,false).map_err(|e|e.to_string())?, 0, wanted))
}
// Preserve all previously admitted reference paths, not just the existing
// successful contiguous range path. The initial disjoint alternative is
// attempted only when the full reference's raw output alone cannot fit.
fn reference_or_islands(p:&Project,total:usize,wanted:Range<usize>,end:usize,available:usize,
    plan:&super::nested::Plan,silent:&HashSet<&str>,ordinary_over_budget:bool)->Result<Vec<f32>,String>{
    if ordinary_over_budget&&bytes(total.max(wanted.len()))?>available{
        if let Some(pcm)=islands::try_mix(p,wanted.clone(),end,total,silent,available)?{return Ok(pcm);}
    }
    reference(p,total,wanted,available,plan)
}
#[cfg(test)]
fn mix_export_range(p: &Project, wanted: Range<usize>) -> Result<Vec<f32>, String> {
    let plan=validate_project_audio(p).map_err(|e|e.to_string())?;
    mix_range_validated(p,wanted,&plan)
}
fn mix_range_validated(p: &Project, wanted: Range<usize>,plan:&super::nested::Plan) -> Result<Vec<f32>, String> {
    crate::guard::check();
    if wanted.end < wanted.start {
        return Err("reversed audio range".into());
    }
    let total = clock(p.duration(), true)?;
    let available = budget();
    let output_bytes = bytes(wanted.len())?;
    if output_bytes > available {
        return Err("requested audio range exceeds available memory".into());
    }
    crate::guard::reserve(output_bytes);
    if wanted.is_empty() {
        return Ok(Vec::new());
    }
    if plan.audible() || !p.track_mix.is_empty()
        || super::native_pcm::project_has(p)
        // Reviewed OP1a source sound must be consumed only through its immutable
        // private snapshot, including partial range/mux requests. The existing
        // bounded reference mixer invokes the same registered exact decoder.
        || crate::ext::verified_op1a_source::uses_sound(p)
        || crate::ext::aaf_tools::verified_external_edit::uses_sound(p)
        || p.master_speech_level > 0.0
        || (wanted.start == 0 && wanted.end >= total)
    {
        return reference(p, total, wanted, available,plan);
    }
    let look = limiter::LOOKAHEAD;
    let end = wanted.end.saturating_add(look).min(total);
    // First plan with metadata already in the project. Only when a full mix
    // would otherwise be necessary, inspect relevant source streams once per
    // path. An unmuted silent movie/held still does not feed the limiter and
    // must not force a feature-length PCM allocation for a late audio cue.
    let mut silent: HashSet<&str> = HashSet::new();
    let mut probed = false;
    let (origin, reserve) = loop {
        let mut first = end;
        let mut max_decode = 0;
        let mut supported = true;
        let mut intersects = false;
        for (c, path) in audible(p) {
            crate::guard::check();
            if silent.contains(path) {
                continue;
            }
            let (v, _) = audio_view(c);
            let start = clock(v.start, false)?;
            let count = clock(v.duration, false)?;
            if count == 0 || start >= end {
                continue;
            }
            let stop = start.saturating_add(count).min(total);
            intersects |= stop > wanted.start && start < wanted.end;
            first = first.min(start);
            supported &= ordinary(&v);
            let need = if v.audio.tempo_conform.is_some(){
                super::tempo::Plan::new(&v).and_then(|p|p.working_bytes()).map_err(|e|e.to_string())?
            } else if conform::picture_conform(&v) {
                match conform::ReversePlan::new(&v) {
                    Ok(plan) => plan.decode_bytes().map_err(|e|e.to_string())?,
                    Err(_) => bytes(count.saturating_add(SR))?,
                }
            } else if crate::av_link::sound_member(p,&c.id) {
                // Exact linked audio decodes from source origin to retain
                // sample phase even in the sparse range mixer.
                bytes(clock(v.in_point+v.duration+2.,true)?)?.saturating_mul(4)
            } else { bytes(count.saturating_add(SR))? };
            max_decode = max_decode.max(need);
        }
        if !intersects {
            return Ok(vec![0.; wanted.len() * 2]);
        }
        let origin = first.saturating_sub(look).min(wanted.start);
        let reserve = output_bytes
            .max(bytes(end - origin)?)
            .saturating_add(max_decode)
            .saturating_add(65536);
        if supported
            && max_decode <= crate::color::process::decode_capture_cap()
            && reserve <= available
        {
            break (origin, reserve);
        }
        let ordinary_over_budget=supported && max_decode<=crate::color::process::decode_capture_cap() && reserve>available;
        if probed {
            return reference_or_islands(p,total,wanted,end,available,plan,&silent,ordinary_over_budget);
        }
        probed = true;
        let mut seen = HashSet::new();
        for (c, path) in audible(p) {
            crate::guard::check();
            let (v, _) = audio_view(c);
            if v.audio.tempo_conform.is_some() || clock(v.start, false)? >= end || !seen.insert(path) {
                continue;
            }
            // Retain unknown/failing probes: only a verified no-audio result
            // permits us to omit an input. Never suppress an actual decode error.
            if matches!(source_info(&p.resolve(path)), Err(AudioError::NoAudioTrack)) {
                silent.insert(path);
            }
        }
        if silent.is_empty() {
            return reference_or_islands(p,total,wanted,end,available,plan,&silent,ordinary_over_budget);
        }
    };
    crate::guard::reserve(reserve);
    let mut out = vec![0f32; (end - origin) * 2];
    for (clip, path) in audible(p) {
        crate::guard::check();
        if silent.contains(path) {
            continue;
        }
        let (v, ko) = audio_view(clip);
        let off = clock(v.start, false)?;
        let count = clock(v.duration, false)?;
        if off >= end || count == 0 || off.saturating_add(count) <= origin {
            continue;
        }
        if v.audio.tempo_conform.is_some(){
            let decoded=super::tempo::decode_pinned(p,&v).map_err(|e|e.to_string())?.pcm;
            for i in origin.saturating_sub(off)..count.min(decoded.len()/2).min(end-off){
                if i%32768==0{crate::guard::check();}
                let at=(off+i-origin)*2;
                super::add_stereo(&v,ko,i,[decoded[2*i],decoded[2*i+1]],&mut out[at..at+2]);
            }
            continue;
        }
        if conform::picture_conform(&v) {
            let reversed = match conform::ReversePcm::decode(&p.resolve(path), &v) {
                Ok(pcm) => pcm,
                Err(AudioError::NoAudioTrack) => continue,
                Err(e) => return Err(e.to_string()),
            };
            for i in origin.saturating_sub(off)..count.min(end-off) {
                if i % 32768 == 0 { crate::guard::check(); }
                let at = (off + i - origin) * 2;
                super::add_stereo(&v,ko,i,reversed.sample(i),&mut out[at..at+2]);
            }
            continue;
        }
        if crate::av_link::sound_member(p,&clip.id) {
            let decoded=match super::strict_decode(&p.resolve(path),&v){
                Ok(pcm)=>pcm, Err(AudioError::NoAudioTrack)=>continue, Err(e)=>return Err(e.to_string())
            };
            for i in origin.saturating_sub(off)..count.min(decoded.len()/2).min(end-off){
                if i%32768==0 {crate::guard::check();}
                let at=(off+i-origin)*2;
                super::add_stereo(&v,ko,i,[decoded[2*i],decoded[2*i+1]],&mut out[at..at+2]);
            }
            continue;
        }
        let raw = decode(&p.resolve(path), &v, bytes(count.saturating_add(SR))?)?;
        for i in origin.saturating_sub(off)..count.min(raw.len() / 8).min(end - off) {
            if i % 32768 == 0 {
                crate::guard::check();
            }
            let f = &raw[i * 8..i * 8 + 8];
            let src = [
                f32::from_le_bytes(f[..4].try_into().unwrap()),
                f32::from_le_bytes(f[4..].try_into().unwrap()),
            ];
            let at = (off + i - origin) * 2;
            super::add_stereo(&v, ko, i, src, &mut out[at..at + 2]);
        }
    }
    limiter::limit_with(&mut out, -1.5, crate::guard::reserve, crate::guard::check);
    Ok(trim(out, origin, wanted))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        commands::{dispatch, Session},
        keyframe::Ease,
    };
    use serde_json::json;
    use std::path::PathBuf;

    fn fixture(suffix: &str, start: f64) -> (Session, PathBuf) {
        let path =
            std::env::temp_dir().join(format!("kimo-range-{}-{suffix}.wav", std::process::id()));
        assert!(Command::new("ffmpeg")
            .args([
                "-v",
                "error",
                "-y",
                "-f",
                "lavfi",
                "-i",
                "aevalsrc=0.8*sin(2*PI*237*t)|0.7*sin(2*PI*455*t):s=44100:d=0.65",
                "-c:a",
                "pcm_s16le"
            ])
            .arg(&path)
            .status()
            .unwrap()
            .success());
        let mut s = Session::new();
        let asset =
            dispatch(&mut s, "import_media", &json!({"path":path})).unwrap()["asset_id"].clone();
        for j in 0..2 {
            let track = dispatch(&mut s, "add_track", &json!({})).unwrap()["track_id"].clone();
            let id = dispatch(
                &mut s,
                "add_clip",
                &json!({"track_id":track,"source_type":"media","asset_id":asset,
                "start":start+0.125*j as f64,"in_point":0.09,"duration":0.45}),
            )
            .unwrap()["clip_id"]
                .clone();
            let c = s.project.find_clip_mut(id.as_str().unwrap()).unwrap();
            c.audio.lead = 0.035;
            c.audio.tail = 0.015;
            c.audio.volume.set_key(0.0, 1.7, Ease::Linear);
            c.audio.volume.set_key(0.31, 1.1, Ease::Linear);
            c.audio.pan.set_key(0.0, -0.25, Ease::Linear);
            c.audio.pan.set_key(0.37, 0.4, Ease::Linear);
            c.audio.duck_gain.set_key(0.2, 0.91, Ease::Linear);
            c.audio.fade_in = 0.06;
            c.audio.fade_out = 0.04;
            c.audio.fade_curve = "smooth".into();
            c.audio.fade_out_offset = 0.004;
        }
        (s, path)
    }
    fn same(got: &[f32], want: &[f32]) {
        assert_eq!(got.len(), want.len());
        assert!(
            got.iter()
                .zip(want)
                .all(|(a, b)| a.to_bits() == b.to_bits()),
            "PCM changed at {:?}",
            got.iter()
                .zip(want)
                .position(|(a, b)| a.to_bits() != b.to_bits())
        );
    }

    #[test]
    fn ordered_44100hz_mix_keeps_limiter_history_lookahead_keys_and_jl_seams() {
        let (s, path) = fixture("seams", 0.209327);
        let p = &s.project;
        let full = mix(p);
        let split = 18317;
        for range in [
            7311..split,
            split..24119,
            9134..23779,
            0..8401,
            full.len() / 2 - 211..full.len() / 2,
        ] {
            same(
                &mix_export_range(p, range.clone()).unwrap(),
                &full[range.start * 2..range.end * 2],
            );
        }
        let range = 3949..(full.len() / 2 + 101);
        let mut tail = full[range.start * 2..].to_vec();
        tail.resize(range.len() * 2, 0.0);
        same(&mix_export_range(p, range).unwrap(), &tail);
        std::fs::remove_file(path).unwrap();
    }
    #[test]
    fn future_peak_past_the_cut_affects_the_last_quiet_samples() {
        let (mut s, path) = fixture("future-peak", 0.10);
        let first = s.project.tracks[0].cm(0);
        first.audio.lead = 0.;
        first.audio.tail = 0.;
        first.audio.fade_in = 0.;
        first.audio.fade_out = 0.;
        first.audio.volume = crate::keyframe::Prop::new(0.18);
        let second = s.project.tracks[1].cm(0);
        second.start = 0.30;
        second.in_point = 0.;
        second.audio.lead = 0.;
        second.audio.tail = 0.;
        second.audio.fade_in = 0.;
        second.audio.fade_out = 0.;
        second.audio.volume = crate::keyframe::Prop::new(5.0);
        let end = clock(0.30, false).unwrap() - 24;
        let range = end - 400..end;
        let oracle = mix(&s.project);
        let got = mix_export_range(&s.project, range.clone()).unwrap();
        same(&got, &oracle[range.start * 2..range.end * 2]);
        // The louder clip hasn't started in the requested interval. Removing it
        // must nevertheless change these samples, proving this exercises lookahead.
        s.project.tracks[1].muted = true;
        let without = mix(&s.project);
        assert!(got
            .iter()
            .zip(&without[range.start * 2..range.end * 2])
            .any(|(a, b)| (a - b).abs() > 1e-5));
        std::fs::remove_file(path).unwrap();
    }
    #[test]
    fn sparse_two_hour_audio_cost_is_independent_of_leading_silence() {
        let (s, path) = fixture("long", 7199.625);
        let start = (7199.625 * SR as f64) as usize;
        let got = mix_export_range(&s.project, start..start + 4800).unwrap();
        assert_eq!(got.len(), 9600);
        assert!(got.iter().any(|v| v.abs() > 0.1));
        assert_eq!(
            mix_export_range(&s.project, 3200 * SR..3200 * SR + 7).unwrap(),
            vec![0.; 14]
        );
        std::fs::remove_file(path).unwrap();
    }
    #[test]
    fn silent_camera_media_at_the_start_is_not_two_hours_of_limiter_history() {
        let (mut s, wav) = fixture("camera", 7199.625);
        let path = wav.with_extension("mp4");
        assert!(Command::new("ffmpeg")
            .args([
                "-v",
                "error",
                "-y",
                "-f",
                "lavfi",
                "-i",
                "color=size=64x36:rate=24",
                "-frames:v",
                "6",
                "-an",
                "-c:v",
                "libx264"
            ])
            .arg(&path)
            .status()
            .unwrap()
            .success());
        let mut l = crate::resource_limits::current();
        l.memory_bytes = 360 * 1024 * 1024;
        let _guard = crate::resource_limits::install(l);
        let a =
            dispatch(&mut s, "import_media", &json!({"path":path})).unwrap()["asset_id"].clone();
        let t = dispatch(&mut s, "add_track", &json!({})).unwrap()["track_id"].clone();
        let id = dispatch(
            &mut s,
            "add_clip",
            &json!({"track_id":t,"source_type":"media","asset_id":a,"start":0.0,"duration":0.25}),
        )
        .unwrap()["clip_id"]
            .clone();
        let start = (7199.625 * SR as f64) as usize;
        let observed = mix_export_range(&s.project, start..start + 4800).unwrap();
        s.project
            .find_clip_mut(id.as_str().unwrap())
            .unwrap()
            .audio
            .mute = true;
        let control = mix_export_range(&s.project, start..start + 4800).unwrap();
        same(&observed, &control);
        assert!(observed.iter().any(|v| v.abs() > 0.1));
        std::fs::remove_file(path).unwrap();
        std::fs::remove_file(wav).unwrap();
    }
    #[test]
    fn native_still_reel_last_four_exact_ntsc_frames_with_real_pcm_and_no_false_history() {
        // Independently author native KIMOPX and exact nonmusical PCM words.
        // These are the same actual source/read/render paths as the returned
        // native plate timeline, not synthetic successful decoder responses.
        struct Dir(PathBuf);
        impl Drop for Dir {fn drop(&mut self){let _=std::fs::remove_dir_all(&self.0);}}
        let root=std::env::temp_dir().join(format!("kimo-range-native-still-{}-{}",std::process::id(),std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
        std::fs::create_dir(&root).unwrap();let dir=Dir(root);
        let mut l=crate::resource_limits::current();l.memory_bytes=360*1024*1024;
        let _guard=crate::resource_limits::install(l);
        const N:usize=4;
        const PER:usize=2002; // 48000 * 1001 / 24000 exact stereo frames.
        let fps=24000./1001.;
        let time=|f:usize|f as f64*1001./24000.;
        let off=7200*24000/1001-N; // last four complete frame intervals.
        let mut s=Session::new();
        dispatch(&mut s,"project_set",&json!({"width":32,"height":16,"fps":fps})).unwrap();
        let track=dispatch(&mut s,"add_track",&json!({})).unwrap()["track_id"].clone();
        let mut pics=Vec::new();let mut assets=Vec::new();
        for f in 0..N {
            let path=dir.0.join(format!("frame-{f}.kimopx"));
            let frame=crate::effects::Frame{w:32,h:16,d:[0.125+0.125*f as f32,0.25,0.75,1.].repeat(32*16)};
            std::fs::write(&path,crate::pixels::encode(&frame).unwrap()).unwrap();
            let a=dispatch(&mut s,"import_media",&json!({"path":path})).unwrap()["asset_id"].clone();
            let id=dispatch(&mut s,"add_clip",&json!({"track_id":track,"source_type":"media","asset_id":a,"start":time(f),"duration":time(1)})).unwrap()["clip_id"].clone();
            assets.push(a);pics.push(id);
        }
        let wave=dir.0.join("diagnostic.wav");let n=(N*PER*4) as u32;
        let mut b=vec![];b.extend(b"RIFF");b.extend((36+n).to_le_bytes());b.extend(b"WAVEfmt ");b.extend(16u32.to_le_bytes());b.extend(1u16.to_le_bytes());b.extend(2u16.to_le_bytes());
        b.extend((SR as u32).to_le_bytes());b.extend((SR as u32*4).to_le_bytes());b.extend(4u16.to_le_bytes());b.extend(16u16.to_le_bytes());b.extend(b"data");b.extend(n.to_le_bytes());
        let mut oracle=Vec::with_capacity(N*PER*2);
        for i in 0..N*PER {for v in [((i*7919+337)%4096) as i16-2048,((i*2411+991)%4096) as i16-2048] {b.extend(v.to_le_bytes());oracle.push(v as f32/32768.);}}
        std::fs::write(&wave,b).unwrap();
        let a=dispatch(&mut s,"import_media",&json!({"path":wave})).unwrap()["asset_id"].clone();
        let sound=dispatch(&mut s,"add_audio_clip",&json!({"asset_id":a,"start":0.,"duration":time(N)})).unwrap()["clip_id"].clone();
        let mut pins=assets.clone();pins.push(a);
        dispatch(&mut s,"pin_original_media",&json!({"asset_ids":pins})).unwrap();
        let frames=|p:&Project,first:usize| {
            let mut cache=crate::render::Cache::new();
            crate::render::prepare_range(p,&mut cache,time(first),time(first+N-1)).unwrap();
            (first..first+N).map(|f|crate::render::export_frame_rgba8(p,time(f),&cache).unwrap()).collect::<Vec<_>>()
        };
        let control=frames(&s.project,0);
        assert_eq!(control.iter().collect::<HashSet<_>>().len(),N);
        same(&mix_export_range(&s.project,0..N*PER).unwrap(),&oracle);
        assert!(audible(&s.project).all(|(_,path)|!path.ends_with(".kimopx")));
        for (i,id) in pics.iter().enumerate(){dispatch(&mut s,"move_clip",&json!({"clip_id":id,"start":time(off+i)})).unwrap();}
        dispatch(&mut s,"move_clip",&json!({"clip_id":sound,"start":time(off)})).unwrap();
        let want=off*PER..(off+N)*PER;
        // The actual Plan5 red contains only short native pictures at the
        // late tail. Prove decode success before adding the long still.
        same(&mix_export_range(&s.project,want.clone()).unwrap(),&oracle);
        // A held native picture used as leading filler also cannot force two
        // hours of fictitious audio limiter history/decoder allocation.
        dispatch(&mut s,"add_clip",&json!({"track_id":track,"source_type":"media","asset_id":assets[0],"start":0.,"duration":time(off)})).unwrap();
        let save=dir.0.join("late.kimo");
        dispatch(&mut s,"save_project",&json!({"path":save})).unwrap();
        let mut reopened=Session::new();dispatch(&mut reopened,"load_project",&json!({"path":save})).unwrap();
        let p=&mut reopened.project;
        assert_eq!(frames(p,off),control);
        same(&mix_for_studio(p,want.clone()).unwrap().unwrap(),&oracle);
        // Skipping non-audio native pictures does not relax the independent
        // pinned-image verifier in the actual picture preparation route.
        let photo=dir.0.join("frame-1.kimopx");let original=std::fs::read(&photo).unwrap();
        let mut changed=original.clone();let last=changed.len()-1;changed[last]^=1;std::fs::write(&photo,changed).unwrap();
        let mut cache=crate::render::Cache::new();
        let err=crate::render::prepare_range(p,&mut cache,time(off),time(off+N-1)).unwrap_err();
        std::fs::write(&photo,original).unwrap();assert!(err.contains("SHA-256"),"{err}");
        p.find_clip_mut(sound.as_str().unwrap()).unwrap().audio.mute=true;
        assert!(mix_for_studio(p,want.clone()).unwrap().is_none(),"image-only reel requires no audio allocation");
        p.find_clip_mut(sound.as_str().unwrap()).unwrap().audio.mute=false;
        // An explicitly misdeclared native still on an audio-only route
        // retains its existing strict failure rather than becoming silence.
        let pic=p.find_clip_mut(pics[1].as_str().unwrap()).unwrap();
        let prior=pic.props.insert("audio_only".into(),crate::keyframe::Prop::new(1.));
        assert!(mix_export_range(p,want.clone()).unwrap_err().contains("audio range decode failed"));
        let pic=p.find_clip_mut(pics[1].as_str().unwrap()).unwrap();
        if let Some(q)=prior{pic.props.insert("audio_only".into(),q);}else{pic.props.remove("audio_only");}
        // Do not turn an unknown/malformed FFmpeg input into silence. The
        // same bytes with a .mkv path are not the engine-native source route.
        let id=assets[1].as_str().unwrap();let bad=dir.0.join("unreadable.mkv");std::fs::copy(&photo,&bad).unwrap();
        p.editorial.pinned_media.remove(id);
        p.assets.get_mut(id).unwrap().path=bad.to_string_lossy().into_owned();
        assert!(audible(p).any(|(_,path)|path.ends_with(".mkv")));
        assert!(mix_export_range(p,want).unwrap_err().contains("audio range decode failed"));
    }
    #[test]
    fn disjoint_ordinary_cues_near_two_hours_preserve_exact_limiter_and_sample_clock(){
        struct Dir(PathBuf);impl Drop for Dir{fn drop(&mut self){let _=std::fs::remove_dir_all(&self.0);}}
        let root=std::env::temp_dir().join(format!("kimo-island-cues-{}-{}",std::process::id(),std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
        std::fs::create_dir(&root).unwrap();let dir=Dir(root);
        let words=|path:&std::path::Path,loud:bool|{
            let frames=12000;let n=frames as u32*4;let mut b=vec![];
            b.extend(b"RIFF");b.extend((36+n).to_le_bytes());b.extend(b"WAVEfmt ");b.extend(16u32.to_le_bytes());b.extend(1u16.to_le_bytes());b.extend(2u16.to_le_bytes());
            b.extend((SR as u32).to_le_bytes());b.extend((SR as u32*4).to_le_bytes());b.extend(4u16.to_le_bytes());b.extend(16u16.to_le_bytes());b.extend(b"data");b.extend(n.to_le_bytes());
            for i in 0..frames{let vals=if loud{[if i%11==0{-16384i16}else{16384},if i%13==0{14336i16}else{-14336}]}
                else{[((i*137+777)%2001) as i16-1000,((i*173+313)%3001) as i16-1500]};for v in vals{b.extend(v.to_le_bytes());}}
            std::fs::write(path,b).unwrap();
        };
        let early=dir.0.join("early.wav");let tail=dir.0.join("tail.wav");words(&early,true);words(&tail,false);
        let mut s=Session::new();let mut ids=vec![];
        for(i,path)in [&early,&tail].into_iter().enumerate(){
            let a=dispatch(&mut s,"import_media",&json!({"path":path})).unwrap()["asset_id"].clone();
            ids.push(dispatch(&mut s,"add_audio_clip",&json!({"asset_id":a,"start":if i==0{0.125}else{2.},"duration":0.25,"volume":if i==0{4.}else{1.}})).unwrap()["clip_id"].as_str().unwrap().to_owned());
        }
        let short=s.project.clone();let full=mix_checked(&short).unwrap();let old=2*SR;
        let expected=&full[old*2..(old+12000)*2];
        // Short contiguous path keeps the exact same result as the full mix.
        same(&mix_export_range(&short,old..old+12000).unwrap(),expected);
        let mut l=crate::resource_limits::current();l.memory_bytes=360*1024*1024;let _g=crate::resource_limits::install(l);
        let late=7199*SR+30000;let p=&mut s.project;
        p.find_clip_mut(&ids[1]).unwrap().start=late as f64/SR as f64;
        let actual=mix_export_range(p,late..late+12000).unwrap();same(&actual,expected);
        // The old false unity reset is measurably wrong for this quiet tail.
        let mut reset=short.clone();reset.find_clip_mut(&ids[0]).unwrap().audio.mute=true;
        let wrong=mix_checked(&reset).unwrap();assert!(wrong[old*2..(old+12000)*2].iter().zip(&actual).any(|(a,b)|a.to_bits()!=b.to_bits()));
        let mut joined=mix_export_range(p,late..late+5999).unwrap();joined.extend(mix_export_range(p,late+5999..late+12000).unwrap());same(&joined,&actual);
        let padded=mix_export_range(p,late..late+12011).unwrap();same(&padded[..actual.len()],&actual);assert!(padded[actual.len()..].iter().all(|v|v.to_bits()==0));
        // A short J/L view with nonzero source in-point and automation uses
        // the exact same absolute sample lattice/key offset in both paths.
        let configure=|p:&mut Project|{let c=p.find_clip_mut(&ids[1]).unwrap();c.in_point=0.025;c.duration=0.2;c.audio.lead=0.01;c.audio.tail=0.01;
            c.audio.fade_in=0.02;c.audio.fade_out=0.015;c.audio.volume.set_key(0.04,0.9,Ease::Linear);c.audio.pan.set_key(0.13,0.25,Ease::Linear);};
        let mut local=short;configure(&mut local);configure(p);
        let a=old-480;let b=old+9600;let full=mix_checked(&local).unwrap();
        same(&mix_export_range(p,late-480..late+9600).unwrap(),&full[a*2..b*2]);
        // Unsupported clip processing remains reference/refusal, rather
        // than resetting its history or dropping an earlier invalid source.
        p.find_clip_mut(&ids[0]).unwrap().audio.compress=true;
        let err=mix_export_range(p,late..late+1000).unwrap_err();assert!(err.contains("continuous reference mix"),"{err}");
        p.find_clip_mut(&ids[0]).unwrap().audio.compress=false;
        std::fs::write(&early,b"bad unpinned early source").unwrap();
        let err=mix_export_range(p,late..late+1000).unwrap_err();assert!(err.contains("audio range decode failed"),"{err}");
    }
    #[test]
    fn stateful_processing_uses_full_reference_or_an_explicit_budget_error() {
        let (mut s, path) = fixture("stateful", 0.125);
        s.project.tracks[0].cm(0).audio.compress = true;
        let want = 17371..19253;
        let full = mix(&s.project);
        same(
            &mix_export_range(&s.project, want.clone()).unwrap(),
            &full[want.start * 2..want.end * 2],
        );
        s.project.master_speech_level = 1.5;
        let mut l = crate::resource_limits::current();
        l.memory_bytes = 1024 * 1024;
        let _g = crate::resource_limits::install(l);
        let err = mix_export_range(&s.project, want).unwrap_err();
        assert!(
            err.contains("reference mix") || err.contains("available memory"),
            "{err}"
        );
        std::fs::remove_file(path).unwrap();
    }
    #[test]
    fn cancelled_before_work_and_reversed_range_return_no_pcm() {
        let p = Session::new().project;
        assert!(mix_export_range(&p, Range { start: 2, end: 1 }).is_err());
        let tok = crate::guard::new_token();
        tok.store(true, std::sync::atomic::Ordering::Relaxed);
        assert!(std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            crate::guard::with_token(&tok, || mix_export_range(&p, 0..1))
        }))
        .is_err());
    }
}

#[cfg(test)]mod picture_conform_range_tests {
    use super::*;
    use crate::{commands::{dispatch,Session},model::TimeMode};
    use serde_json::json;
    #[test]fn late_reverse_is_sparse_and_matches_short_reference(){
        let path=std::env::temp_dir().join(format!("kimo-late-reverse-{}.wav",std::process::id()));
        assert!(Command::new("ffmpeg").args(["-v","error","-y","-f","lavfi","-i","aevalsrc=0.4*sin(2*PI*211*t)|0.3*sin(2*PI*503*t):s=44100:d=0.8","-c:a","pcm_s16le"]).arg(&path).status().unwrap().success());
        let mut s=Session::new();let a=dispatch(&mut s,"import_media",&json!({"path":path})).unwrap()["asset_id"].clone();
        let t=dispatch(&mut s,"add_track",&json!({})).unwrap()["track_id"].clone();
        let id=dispatch(&mut s,"add_clip",&json!({"track_id":t,"asset_id":a,"source_type":"media","start":0.125,"in_point":0.125,"duration":0.375,"speed":1.5})).unwrap()["clip_id"].as_str().unwrap().to_owned();
        s.project.find_clip_mut(&id).unwrap().time_mode=TimeMode::Reverse;
        let original=mix_checked(&s.project).unwrap();
        let reference=original[SR/2..SR].to_vec();assert!(reference.iter().any(|v|v.abs()>0.1));
        assert_eq!(mix_export_range(&s.project,SR/4..SR/2).unwrap(),reference);
        s.project.find_clip_mut(&id).unwrap().start=7199.625;
        let long=(7199.75*SR as f64)as usize;assert_eq!(mix_export_range(&s.project,long..7200*SR).unwrap(),reference);
        s.project.find_clip_mut(&id).unwrap().time_mode=TimeMode::Freeze{at:0.1};
        assert!(mix_for_mux(&s.project,long..7200*SR).unwrap().is_none());std::fs::remove_file(path).unwrap();
    }
    #[test]
    fn linked_sound_exact_sample_roundoff_and_sparse_range_match_origin_decode() {
        let path=std::env::temp_dir().join(format!("kimo-linked-range-{}.wav",std::process::id()));
        struct File(std::path::PathBuf);
        impl Drop for File{fn drop(&mut self){let _=std::fs::remove_file(&self.0);}}
        let _file=File(path.clone());
        let mut raw=vec![0f32;96000];raw[2*5003]=0.25;raw[2*5003+1]=-0.125;
        super::super::write_wav(path.to_str().unwrap(),&raw).unwrap();
        let mut s=Session::new();
        let mut op=|s:&mut Session,n:&str,a:serde_json::Value|dispatch(s,n,&a).unwrap();
        let fps=30000./1001.;
        op(&mut s,"project_set",json!({"width":64,"height":64,"fps":fps}));
        let asset=op(&mut s,"import_media",json!({"path":path}))["asset_id"].as_str().unwrap().to_string();
        s.project.assets.insert("picture".into(),crate::model::Asset{origin:None,hash:None,kind:None,id:"picture".into(),path:"offline-picture".into(),width:64,height:64,duration:2.,fps,bin:None});
        let v=op(&mut s,"add_track",json!({}))["track_id"].clone();
        let a=op(&mut s,"add_track",json!({}))["track_id"].clone();
        let pic=op(&mut s,"add_clip",json!({"track_id":v,"source_type":"media","asset_id":"picture","start":30./fps,"duration":10./fps}))["clip_id"].clone();
        op(&mut s,"set_audio",json!({"clip_id":pic,"mute":true}));
        // Find an actual binary64 conversion that used to produce sample-1.
        let sample=(48000..49000).find(|i|(*i as f64/48000.)*48000.<*i as f64).unwrap();
        let snd=op(&mut s,"add_audio_clip",json!({"track_id":a,"asset_id":asset,"start":sample as f64/48000.,"duration":16016.0/48000.,"in_point":37./48000.}))["clip_id"].clone();
        let pre=super::super::mix_strict(&s.project).unwrap();
        let first=sample+5003-37;
        assert!((pre[2*first]-0.25).abs()<0.001);
        assert_eq!(pre[2*(first-1)],0.);
        let group=op(&mut s,"link_av_clips",json!({"picture_clip_id":pic,"audio_clip_ids":[snd]}))["group_id"].clone();
        for _ in 0..5 {op(&mut s,"edit_linked_av",json!({"group_id":group,"kind":"move","delta_frames":1}));}
        let full=super::super::mix_strict(&s.project).unwrap();
        let event=first+8008;
        assert!((full[2*event]-0.25).abs()<0.001);assert_eq!(full[2*(event-1)],0.);
        assert_eq!(mix_export_range(&s.project,event-511..event+377).unwrap(),full[2*(event-511)..2*(event+377)]);
    }

}
