//! Audio: per-clip decode through ffmpeg filters, keyframed volume, mix to 48k stereo f32, beat detection.
use crate::model::*;
use std::io::Read;
use std::process::{Command, Stdio};

pub(crate) mod crossfade;
pub(crate) mod delivery_notice;
pub(crate) mod wave_window;
pub mod native_pcm;
pub(crate) mod tempo;
pub const SR: usize = 48000;

pub fn filter_chain(c: &Clip) -> String {
    let a = &c.audio; let mut f: Vec<String> = vec![];
    // speed (atempo supports 0.5..2 per stage)
    let mut sp = c.speed; while sp > 2.0 { f.push("atempo=2.0".into()); sp /= 2.0; } while sp < 0.5 { f.push("atempo=0.5".into()); sp /= 0.5; } if (sp - 1.0).abs() > 1e-6 { f.push(format!("atempo={sp}")); }
    if a.pitch.abs() > 1e-6 { let r = 2f64.powf(a.pitch / 12.0); f.push(format!("asetrate={}", (SR as f64 * r) as i64)); f.push(format!("aresample={SR}")); f.push(format!("atempo={}", 1.0 / r)); }
    if a.highpass > 0.0 { f.push(format!("highpass=f={}", a.highpass)); }
    if a.lowpass > 0.0 { f.push(format!("lowpass=f={}", a.lowpass)); }
    if a.denoise > 0.0 { f.push(format!("afftdn=nr={}", a.denoise)); }
    // Placed BEFORE the hard-knee compressor below: speechnorm is a slow leveler (raise/fall time constants), so it narrows
    // the loudness swing WITHIN this clip first; acompressor (when also on) then only has to catch whatever peaks remain.
    if a.speech_level > 0.0 { let lvl = a.speech_level.clamp(1.0, 4.0); f.push(format!("speechnorm=e={lvl:.3}:c={lvl:.3}:p=0.95:t=0.0:r=0.002:f=0.002")); }
    // V7.9Q: compress_amount scales the ratio (default/unset 1.0 = legacy fixed 3.0, exactly as before this had
    // a knob; 0.0 = no compression, filter skipped entirely).
    if a.compress { let ratio = 1.0 + 2.0 * a.compress_amount.clamp(0.0, 1.0);
        if ratio > 1.001 { f.push(format!("acompressor=threshold=-18dB:ratio={ratio:.3}:attack=10:release=200")); } }
    if a.echo > 0.0 { f.push(format!("aecho=0.8:0.8:{}:0.4", (a.echo * 1000.0) as i64)); }
    if a.reverse { f.push("areverse".into()); }
    for effect in &a.effects { f.push(effect.filter()); }
    f.push(format!("aresample={SR}")); f.push("aformat=sample_fmts=flt:channel_layouts=stereo".into());
    f.join(",")
}

/// Time-remapped clips decode the source at 1x (speed ignored) for this many seconds, then `remap_pcm` resamples it along the curve.
fn remap_decode(c: &Clip) -> Option<(Clip, f64)> { c.time_remap.as_ref()?; let mut one = c.clone(); one.speed = 1.0; Some((one, c.remap_span(0.0, c.duration).1 + 0.05)) }
/// Varispeed playback of 1x source PCM along the clip's time remap (tape style: pitch follows speed, reverse plays backwards); silent where the remap holds.
fn remap_pcm(c: &Clip, src: &[f32]) -> Vec<f32> {
    let n = (c.duration * SR as f64).ceil().max(0.0) as usize; let m = src.len() / 2; let mut out = vec![0f32; n * 2]; let sr = SR as f64;
    let at = |i: isize, ch: usize| -> f64 { if i < 0 || i as usize >= m { 0.0 } else { src[i as usize * 2 + ch] as f64 } };
    for i in 0..n { let lt = i as f64 / sr; let (Some(s), Some(s1)) = (c.remap_source(lt), c.remap_source(lt + 1.0 / sr)) else { break };
        if (s1 - s).abs() * sr < 1e-3 { continue; }
        let x = s * sr; let i0 = x.floor(); let fr = x - i0; let i0 = i0 as isize;
        for ch in 0..2 { out[i * 2 + ch] = (at(i0, ch) * (1.0 - fr) + at(i0 + 1, ch) * fr) as f32; } }
    out
}

fn decode_clip_legacy(path: &str, c: &Clip) -> Vec<f32> {
    let remap = remap_decode(c); let t = match &remap { Some((_, span)) => format!("{span}"), None => format!("{}", c.duration * c.speed) };
    let mut ch = match Command::new("ffmpeg").args(["-v","error","-ss",&format!("{}", c.in_point),"-t",&t,"-i",path,"-vn","-af",&filter_chain(remap.as_ref().map_or(c, |(o, _)| o)),"-f","f32le","-ac","2","-ar",&SR.to_string(),"-"])
        .stdout(Stdio::piped()).stderr(Stdio::null()).spawn() { Ok(c) => c, Err(_) => return vec![] };
    let mut b = Vec::new(); ch.stdout.take().unwrap().read_to_end(&mut b).ok(); let _ = ch.wait();
    { let mut pcm = b.chunks_exact(4).map(|x| f32::from_le_bytes([x[0], x[1], x[2], x[3]])).collect::<Vec<f32>>(); crate::editorial::process_pcm(&mut pcm, &c.audio.effects); if remap.is_some() { return remap_pcm(c, &pcm); } pcm }
}

/// Decode picture-linked holds/reversals through the new source clock.
pub(crate) fn decode_clip_checked(path: &str, c: &Clip) -> Result<Vec<f32>,AudioError> {
    if c.audio.tempo_conform.is_some(){return Err(AudioError::InvalidInput("clip-local tempo needs the pinned project decoder".into()))}
    if c.audio.native_pcm_clock.is_some() { return native_pcm::decode(path,c); }
    if conform::picture_hold(c) { return Ok(Vec::new()); }
    if conform::picture_conform(c) { return conform::ReversePcm::decode(path,c)?.collect(); }
    Ok(decode_clip_legacy(path,c))
}
pub fn decode_clip(path: &str, c: &Clip) -> Vec<f32> {
    decode_clip_checked(path,c).unwrap_or_default()
}

/// Split edit (J/L cut): the clip whose audio is decoded — its span is [start - lead, start + duration + tail] from source
/// in_point - lead*speed, so it stays in sync with the video — and the key offset (effective lead) for the video-local
/// volume/duck keyframes. A straight cut borrows `c` unchanged.
pub(crate) fn audio_view(c: &Clip) -> (std::borrow::Cow<'_, Clip>, f64) {
    let (lead, tail) = (c.audio.lead, c.audio.tail);
    if lead == 0.0 && tail == 0.0 { return (std::borrow::Cow::Borrowed(c), 0.0); }
    let (mut lead, tail) = (if lead.is_finite() { lead } else { 0.0 }, if tail.is_finite() { tail } else { 0.0 });
    lead = lead.min(c.start.max(0.0)); if c.speed.is_finite() && c.speed > 0.0 { lead = lead.min(c.in_point.max(0.0) / c.speed); }
    let mut v = c.clone(); v.start = (c.start - lead).max(0.0); v.in_point = (c.in_point - lead * c.speed).max(0.0);
    v.duration = (c.duration + lead + tail).max(1.0 / SR as f64);
    (std::borrow::Cow::Owned(v), lead)
}

/// RV-28: gentle master-bus speech leveling (ffmpeg `speechnorm`), applied ONCE over the whole continuous mixed
/// buffer -- see Project::master_speech_level's doc for why this runs here and not per clip. Round-trips through
/// a WAV + ffmpeg subprocess, matching how every other audio analysis/transform in this file already shells out
/// (decode_clip, analyze); no new dependency. Returns the input unchanged (with a one-line stderr note swallowed,
/// same silent-degrade style `decode_clip` uses) if ffmpeg can't be run or the round-trip doesn't come back clean --
/// a master bus effect must never be the reason an export fails.
fn level_master(pcm: &[f32], strength: f64) -> Vec<f32> {
    let lvl = strength.clamp(1.0, 4.0);
    let dir = std::env::temp_dir();
    static NEXT_LVL: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let stem = format!("kimo-master-level-{}-{}", std::process::id(), NEXT_LVL.fetch_add(1, std::sync::atomic::Ordering::Relaxed));
    let (inp, outp) = (dir.join(format!("{stem}-in.wav")), dir.join(format!("{stem}-out.wav")));
    let Ok(()) = write_wav(inp.to_str().unwrap_or_default(), pcm) else { return pcm.to_vec() };
    let af = format!("speechnorm=e={lvl:.3}:c={lvl:.3}:p=0.95:t=0.0:r=0.002:f=0.002");
    let ok = Command::new("ffmpeg").args(["-v", "error", "-y", "-i", inp.to_str().unwrap_or_default(), "-af", &af, outp.to_str().unwrap_or_default()])
        .stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status().map(|s| s.success()).unwrap_or(false);
    let result = if ok {
        Command::new("ffmpeg").args(["-v", "error", "-i", outp.to_str().unwrap_or_default(), "-f", "f32le", "-ac", "2", "-ar", &SR.to_string(), "-"])
            .stdin(Stdio::null()).stderr(Stdio::null()).output().ok()
            .filter(|o| o.status.success())
            .map(|o| o.stdout.chunks_exact(4).map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]])).collect::<Vec<f32>>())
    } else { None };
    let _ = std::fs::remove_file(&inp); let _ = std::fs::remove_file(&outp);
    match result {
        Some(v) if v.len() == pcm.len() => v,
        _ => pcm.to_vec(),
    }
}
/// `level_master` changes the SHAPE of the loudness over time (what narrows loudness range); it also shifts the
/// overall integrated level somewhat as a side effect of how speechnorm's peak-based expansion/compression works.
/// Wrapping it to hold integrated loudness constant (measure before, measure after, apply one uniform makeup gain
/// to land back where it started) is what keeps this a pure "narrow the swing" effect rather than a second,
/// uncoordinated loudness-target fight against finish_audio's own convergence loop, which measures the SAME mix
/// through this same function on every iteration: letting the leveler also drift the integrated level fed finish_audio
/// a moving target that its gain-matching loop then chased, round after round, undoing most of the leveler's own
/// effect by the time it converged (measured: identical loudness_range on vs off before this wrapper existed).
fn level_neutral(pcm: &[f32], strength: f64) -> Vec<f32> {
    let before = crate::editorial::loudness(pcm);
    let leveled = level_master(pcm, strength);
    match (before, crate::editorial::loudness(&leveled)) {
        (Some(b), Some(a)) if a.is_finite() && b.is_finite() => {
            let gain = 10f32.powf(((b - a) / 20.0) as f32);
            if gain.is_finite() { leveled.iter().map(|v| v * gain).collect() } else { leveled }
        }
        _ => leveled,
    }
}
/// V8.1Q: apply `master_speech_level` scoped to `master_speech_level_scope_end` (see its doc on Project) rather
/// than to the whole buffer. Shared by `mix` and `mix_strict` so finish_audio's own internal loudness
/// measurement (which goes through mix_strict via measure_loudness) and the real export (mix) always see the
/// same thing -- a mismatch there would mean finish_audio converges the mix to a target the export doesn't
/// actually hit. A 50ms crossfade at the scope boundary keeps the handoff from the leveled dialogue to the
/// untouched tail from being an audible seam.
fn apply_master_speech_level(p: &Project, out: Vec<f32>) -> Vec<f32> {
    if p.master_speech_level <= 0.0 { return out; }
    let scope_end = p.master_speech_level_scope_end;
    if scope_end <= 0.0 { return level_neutral(&out, p.master_speech_level); }
    let n_scope = (((scope_end * SR as f64).round() as usize) * 2).min(out.len());
    if n_scope == 0 { return out; }
    let leveled = level_neutral(&out[..n_scope], p.master_speech_level);
    let mut result = leveled;
    if n_scope < out.len() {
        let xfade_frames = ((SR as f64 * 0.05) as usize).min(n_scope / 2);
        let fade_start = n_scope - xfade_frames * 2;
        for k in 0..xfade_frames {
            let t = (k as f32 + 1.0) / xfade_frames.max(1) as f32;
            let idx = fade_start + k * 2;
            result[idx] = result[idx] * (1.0 - t) + out[idx] * t;
            result[idx + 1] = result[idx + 1] * (1.0 - t) + out[idx + 1] * t;
        }
        result.extend_from_slice(&out[n_scope..]);
    }
    result
}
impl crate::model::Audio {
    /// The same sample envelope for playback, offline mixes and strict export.
    #[inline]
    pub fn fade_gain(&self, local: f64, duration: f64) -> f32 {
        let shape = |x: f64, law: Option<&crate::model::FadeLaw>| {
            let u = x.clamp(0., 1.);
            if let Some(law) = law { return crossfade::gain(law,u) as f32; }
            match self.fade_curve.as_str() {
                "equal_power" => (u * std::f64::consts::FRAC_PI_2).sin() as f32,
                "smooth" => (u * u * (3. - 2. * u)) as f32,
                _ => u as f32,
            }
        };
        let mut gain = 1.;
        let elapsed = local + self.fade_in_offset;
        let remaining = duration - local + self.fade_out_offset;
        if self.fade_in > 0. && elapsed < self.fade_in { gain *= shape(elapsed / self.fade_in,self.fade_in_law.as_ref()); }
        if self.fade_out > 0. && remaining < self.fade_out { gain *= shape(remaining / self.fade_out,self.fade_out_law.as_ref()); }
        gain
    }
}

/// Mix every media clip's audio (and audio-only assets) into one interleaved stereo buffer.
pub fn mix(p: &Project) -> Vec<f32> {
    mix_checked(p).unwrap_or_default()
}
/// Propagate errors from picture-linked reverse audio; normal legacy decoding is unchanged.
pub(crate) fn validate_project_audio(p:&Project)->Result<nested::Plan,AudioError>{
    native_pcm::validate_project(p).map_err(AudioError::InvalidInput)?;
    crate::av_link::validate_recorder_crossfades(p).map_err(AudioError::InvalidInput)?;
    crate::reverse_picture::validate_project(p).map_err(AudioError::InvalidInput)?;
    crate::media_pins::verify_used_audio(p)?;
    crate::ext::verified_op1a_source::verify_used_sound(p)?;
    crate::ext::aaf_tools::verified_external_edit::verify_used_sound(p)?;
    let plan=nested::Plan::build(p,&p.tracks,false)?;
    for t in &p.tracks{for clip in &t.clips{
        if clip.analytic_speed_curve.is_none()||!conform::picture_conform(clip)||clip.audio.mute||effective_mute(&p.tracks,t){continue}
        let (v,_)=audio_view(clip);
        if let Err(e)=conform::ReversePlan::new(&v){
            let Source::Media{asset}=&clip.source else{return Err(e)};
            let a=p.assets.get(asset).ok_or_else(||AudioError::InvalidInput("missing analytic_v2 audio asset".into()))?;
            match source_info(&p.resolve(&a.path)){Err(AudioError::NoAudioTrack)=>continue,Err(probe)=>return Err(probe),Ok(_)=>return Err(e)}
        }
    }}Ok(plan)
}
pub(crate) fn mix_checked(p: &Project) -> Result<Vec<f32>,AudioError> {
    let plan=validate_project_audio(p)?;
    mix_validated(p,&plan,false)
}
pub(crate) fn mix_validated(p:&Project,plan:&nested::Plan,strict:bool)->Result<Vec<f32>, AudioError>{
    let frames=strict_samples(p.duration())?/2;
    let out=nested::tracks(p,&p.tracks,0..frames,plan,strict,0)?;
    let mut out=apply_master_speech_level(p,out);
    strict_limit(&mut out,-1.5);
    crate::ext::verified_op1a_source::verify_used_sound(p)?;
    crate::ext::aaf_tools::verified_external_edit::verify_used_sound(p)?;
    Ok(out)
}
/// Raw pre-master track/submix rendering for authored surround routing.
pub(crate) fn mix_unmastered(p:&Project,range:std::ops::Range<usize>)->Result<Vec<f32>, AudioError>{
    let plan=validate_project_audio(p)?;
    // Unlike the legacy stereo mix, a route must not quietly ignore failed
    // top-level sources. The strict PCM path shares nested track accumulation.
    let out=nested::tracks(p,&p.tracks,range,&plan,true,0)?;
    crate::ext::verified_op1a_source::verify_used_sound(p)?;
    crate::ext::aaf_tools::verified_external_edit::verify_used_sound(p)?;
    Ok(out)
}
/// Dedicated admitted direct PCM path for spectral graph snapshot rendering.
pub(crate) fn mix_unmastered_spectral(p:&Project,range:std::ops::Range<usize>)->Result<Vec<f32>,AudioError>{
    let plan=validate_project_audio(p)?;
    let out=nested::tracks_spectral(p,&p.tracks,range,&plan)?;
    crate::ext::verified_op1a_source::verify_used_sound(p)?;
    crate::ext::aaf_tools::verified_external_edit::verify_used_sound(p)?;
    Ok(out)
}
/// Shared accumulation rule for full and ranged legacy exports. Source-local
/// sample and split-edit key clocks are independent of the output interval.
#[inline]
fn add_stereo(c: &Clip, key_offset: f64, frame: usize, src: [f32; 2], dst: &mut [f32]) {
    add_stereo_at(c,key_offset,frame as f64/SR as f64,src,dst);
}
#[inline]
fn add_stereo_at(c:&Clip,key_offset:f64,lt:f64,src:[f32;2],dst:&mut [f32]){
    add_stereo_at_weighted(c,key_offset,lt,src,dst,1.);
}
#[inline]
fn add_stereo_at_weighted(c:&Clip,key_offset:f64,lt:f64,src:[f32;2],dst:&mut [f32],weight:f32){
    let kt = if key_offset == 0.0 { lt } else { lt - key_offset };
    let mut g = (crate::keyframe::clamp_prop("volume", c.audio.volume.at(kt)) * c.audio.duck_gain.at(kt)) as f32;
    g *= c.audio.fade_gain(lt, c.duration);
    g *= weight;
    let pv = crate::keyframe::clamp_prop("pan", c.audio.pan.at(kt));
    dst[0] += src[0] * g * (1.0 - pv.max(0.0)) as f32;
    dst[1] += src[1] * g * (1.0 + pv.min(0.0)) as f32;
}
struct WavTemp{path:std::path::PathBuf}
impl Drop for WavTemp{fn drop(&mut self){let _=std::fs::remove_file(&self.path);}}
fn wav_size(samples:usize)->Result<u32,String>{let bytes=samples.checked_mul(2).ok_or("WAV size overflow")?;if bytes>u32::MAX as usize-36{return Err("WAV exceeds RIFF32 size limit".into())}Ok(bytes as u32)}
pub fn write_wav(path: &str, pcm: &[f32]) -> Result<(), String> {
    use std::io::Write;
    let data=wav_size(pcm.len())?;for(i,v)in pcm.iter().enumerate(){if i%32768==0{crate::guard::check()}if !v.is_finite(){return Err("WAV requires finite PCM".into())}}
    crate::guard::reserve(65536+44);
    let target=std::path::Path::new(path);let parent=target.parent().filter(|p|!p.as_os_str().is_empty()).unwrap_or(std::path::Path::new("."));
    static NEXT:std::sync::atomic::AtomicU64=std::sync::atomic::AtomicU64::new(0);
    let mut temp=None;for _ in 0..100{let n=NEXT.fetch_add(1,std::sync::atomic::Ordering::Relaxed);let q=parent.join(format!(".kimo-wav-{}-{n}.tmp",std::process::id()));match std::fs::OpenOptions::new().write(true).create_new(true).open(&q){Ok(file)=>{temp=Some((WavTemp{path:q},file));break},Err(e)if e.kind()==std::io::ErrorKind::AlreadyExists=>continue,Err(e)=>return Err(e.to_string())}}
    let (temp,mut file)=temp.ok_or("cannot create unique WAV temporary file")?;
    let mut header=Vec::with_capacity(44);header.extend(b"RIFF");header.extend((36+data).to_le_bytes());header.extend(b"WAVEfmt ");header.extend(16u32.to_le_bytes());header.extend(1u16.to_le_bytes());header.extend(2u16.to_le_bytes());header.extend((SR as u32).to_le_bytes());header.extend((SR as u32*4).to_le_bytes());header.extend(4u16.to_le_bytes());header.extend(16u16.to_le_bytes());header.extend(b"data");header.extend(data.to_le_bytes());file.write_all(&header).map_err(|e|e.to_string())?;
    let mut bytes=Vec::with_capacity(65536);for chunk in pcm.chunks(32768){crate::guard::check();bytes.clear();for v in chunk{bytes.extend(((v*32767.) as i16).to_le_bytes());}file.write_all(&bytes).map_err(|e|e.to_string())?;}file.flush().map_err(|e|e.to_string())?;drop(file);crate::guard::check();std::fs::rename(&temp.path,target).map_err(|e|e.to_string())
}

/// Onset detector on a short-window RMS envelope. Returns (beat times in seconds, bpm).
/// Onsets are stamped at the centre of the window where the energy rises; min_gap suppression keeps the strongest hit in each gap.
pub fn analyze(path: &str, min_gap: f64) -> (Vec<f64>, f64) {
    let Ok(o) = Command::new("ffmpeg").args(["-v","error","-i",path,"-vn","-f","f32le","-ac","1","-ar","22050","-"]).output() else { return (vec![], 0.0) };
    let s: Vec<f32> = o.stdout.chunks_exact(4).map(|x| f32::from_le_bytes([x[0], x[1], x[2], x[3]])).collect();
    let (hop, win, sr) = (256usize, 512usize, 22050.0f64); let mut env = vec![];
    let mut i = 0; while i + win < s.len() { env.push((s[i..i + win].iter().map(|v| v * v).sum::<f32>() / win as f32).sqrt()); i += hop; }
    let flux: Vec<f32> = env.windows(2).map(|w| (w[1] - w[0]).max(0.0)).collect();
    let mut cand: Vec<(f64, f32)> = vec![]; let r = 16usize;
    for i in r..flux.len().saturating_sub(r) {
        let local = flux[i - r..i + r].iter().sum::<f32>() / (2 * r) as f32;
        if flux[i] > local * 1.8 + 0.01 && flux[i] >= flux[i - 1] && flux[i] >= flux[i + 1] { cand.push((((i + 1) * hop + win / 2) as f64 / sr - win as f64 / 2.0 / sr * 0.0, flux[i])); } }
    // strongest-wins suppression
    let mut order: Vec<usize> = (0..cand.len()).collect(); order.sort_by(|&x, &y| cand[y].1.partial_cmp(&cand[x].1).unwrap());
    let mut keep: Vec<f64> = vec![]; for &ix in &order { let t = cand[ix].0; if keep.iter().all(|&k| (k - t).abs() >= min_gap) { keep.push(t); } } keep.sort_by(|a, b| a.partial_cmp(b).unwrap());
    // tempo from autocorrelation of the onset strength (80..180 BPM)
    let fps = sr / hop as f64; let n = flux.len(); let mut best = (0.0f64, 0usize);
    let (lo, hi) = ((fps * 60.0 / 180.0) as usize, (fps * 60.0 / 80.0) as usize);
    let mut ac = vec![0f64; hi + 2]; for lag in lo.max(1)..=hi { if lag >= n { break; } let mut sum = 0.0f64; for j in 0..n - lag { sum += flux[j] as f64 * flux[j + lag] as f64; } ac[lag] = sum / (n - lag) as f64; if ac[lag] > best.0 { best = (ac[lag], lag); } }
    let bpm = if best.1 > 1 && best.1 < hi { let l = best.1; let (a0, a1, a2) = (ac[l - 1], ac[l], ac[l + 1]); let d = a0 - 2.0 * a1 + a2; let off = if d.abs() > 1e-12 { 0.5 * (a0 - a2) / d } else { 0.0 }; 60.0 * fps / (l as f64 + off) } else { 0.0 };
    (keep, bpm)
}
pub fn detect_beats(path: &str, min_gap: f64) -> Vec<f64> { analyze(path, min_gap).0 }

// Bounded, sample-accurate lookahead for the shared master limiter.
mod limiter;
mod conform;
pub mod surround_graph;
pub(crate) mod delivery_meter;
pub(crate) mod nested;
pub(crate) use nested::snap as snap_sample;
mod range_mix;
pub(crate) use range_mix::{mix_for_mux, mix_for_studio};
pub use limiter::limit;
#[cfg(test)]mod wav_tests{use super::*;
fn prior(pcm:&[f32])->Vec<u8>{let data=(pcm.len()*2) as u32;let mut b=Vec::new();b.extend(b"RIFF");b.extend((36+data).to_le_bytes());b.extend(b"WAVEfmt ");b.extend(16u32.to_le_bytes());b.extend(1u16.to_le_bytes());b.extend(2u16.to_le_bytes());b.extend((SR as u32).to_le_bytes());b.extend((SR as u32*4).to_le_bytes());b.extend(4u16.to_le_bytes());b.extend(16u16.to_le_bytes());b.extend(b"data");b.extend(data.to_le_bytes());for v in pcm{b.extend(((v*32767.) as i16).to_le_bytes());}b}
#[test]fn wav_byte_identity_empty_single_and_chunks(){let path=std::env::temp_dir().join(format!("kimo-wav-proof-{}.wav",std::process::id()));for pcm in [vec![],vec![0.25],(0..70001).map(|i|i as f32/17000.-2.).collect()]{write_wav(path.to_str().unwrap(),&pcm).unwrap();assert_eq!(std::fs::read(&path).unwrap(),prior(&pcm));}std::fs::remove_file(path).unwrap();}
#[test]fn invalid_wav_leaves_target_untouched(){let path=std::env::temp_dir().join(format!("kimo-wav-invalid-{}.wav",std::process::id()));std::fs::write(&path,b"keep").unwrap();for v in [f32::NAN,f32::INFINITY]{assert!(write_wav(path.to_str().unwrap(),&[v]).is_err());assert_eq!(std::fs::read(&path).unwrap(),b"keep");}std::fs::remove_file(&path).unwrap();assert!(write_wav(path.to_str().unwrap(),&[f32::NAN]).is_err());assert!(!path.exists());assert!(wav_size(usize::MAX).is_err());assert!(wav_size((u32::MAX as usize-36)/2+1).is_err());}
}

/// Strict audio errors preserve track absence separately from failed decode.
#[derive(Debug,PartialEq)]pub enum AudioError{NoAudioTrack,DecodeFailed(String),InvalidInput(String),ResourceLimit(String)}
impl std::fmt::Display for AudioError{fn fmt(&self,f:&mut std::fmt::Formatter<'_>)->std::fmt::Result{match self{Self::NoAudioTrack=>write!(f,"no audio track"),Self::DecodeFailed(e)=>write!(f,"audio decode failed: {e}"),Self::InvalidInput(e)=>write!(f,"invalid audio input: {e}"),Self::ResourceLimit(e)=>write!(f,"audio resource limit: {e}")}}}
/// One continuous PCM buffer may use up to a quarter of the active memory
/// ceiling. A legacy fixed 64 MiB maximum prevented normal long-form editing;
/// a fixed MINIMUM would conversely defeat small per-session budgets. Respect
/// all three ceilings: the configured fallback (including cgroup detection),
/// the process budget, and any lower session limit.
fn strict_audio_cap()->usize{
    let active=crate::guard::effective_limits().memory_bytes;
    let ceiling=usize::try_from(active).unwrap_or(usize::MAX)
        .min(crate::guard::limits().mem_bytes);
    ceiling/4
}
/// The individual PCM cap leaves headroom, but multiple concurrent buffers
/// (source bytes + decoded samples, parent and child submix) must also fit
/// the actual remaining memory. Return a typed error before allocating.
pub(crate) fn reserve_audio(bytes:usize)->Result<(),AudioError>{
    let available=range_mix::budget();
    if bytes>available{
        return Err(AudioError::ResourceLimit(format!("audio requires {bytes} bytes, only {available} bytes currently available")));
    }
    crate::guard::reserve(bytes);
    Ok(())
}
/// Fit a master to its exact picture-addressed stereo sample count. A
/// fractional final picture frame may require padding beyond the initial mix;
/// that reallocation is subject to the same audio/session ceiling.
pub(crate) fn fit_master_pcm(pcm:&mut Vec<f32>,samples:usize)->Result<(),AudioError>{
    if samples%2!=0{return Err(AudioError::InvalidInput("master PCM must contain complete stereo frames".into()))}
    let bytes=samples.checked_mul(size_of::<f32>()).ok_or_else(||AudioError::ResourceLimit("master PCM byte count overflow".into()))?;
    if bytes>strict_audio_cap(){return Err(AudioError::ResourceLimit(format!("master PCM needs {bytes} bytes, exceeds {} byte cap",strict_audio_cap())))}
    if samples>pcm.capacity(){
        // Conservatively charge the complete new allocation; realloc may
        // temporarily retain both old and new buffers. Avoid geometric growth.
        reserve_audio(bytes)?;
        pcm.try_reserve_exact(samples-pcm.len()).map_err(|e|AudioError::ResourceLimit(format!("master PCM allocation: {e}")))?;
    }
    pcm.resize(samples,0.);
    Ok(())
}
fn strict_samples(seconds:f64)->Result<usize,AudioError>{
    if !seconds.is_finite()||seconds<0.{return Err(AudioError::InvalidInput("finite nonnegative duration required".into()))}
    // Do not manufacture a terminal sample from a one-ULP representation
    // error at an exact 48-kHz endpoint. Genuine fractions still ceil.
    let frames=snap_sample(seconds*SR as f64).ceil();
    // Reject before a saturating float cast, and guarantee stereo alignment.
    if !frames.is_finite()||frames>=usize::MAX as f64/2.{return Err(AudioError::ResourceLimit("sample count overflow".into()))}
    (frames as usize).checked_mul(2).ok_or_else(||AudioError::ResourceLimit("sample count overflow".into()))
}
pub(crate) fn source_info(path:&str)->Result<serde_json::Value,AudioError>{let raw=crate::color::process::capture(Command::new("ffprobe").args(["-v","error","-select_streams","a:0","-show_entries","stream=sample_rate,channels,time_base","-of","json",path]),1024*1024,std::time::Duration::from_secs(30)).map_err(AudioError::DecodeFailed)?;let v:serde_json::Value=serde_json::from_slice(&raw).map_err(|e|AudioError::DecodeFailed(e.to_string()))?;let streams=v["streams"].as_array().ok_or_else(||AudioError::DecodeFailed("ffprobe returned no stream list".into()))?;let stream=streams.first().ok_or(AudioError::NoAudioTrack)?;Ok(serde_json::json!({"native_rate":stream["sample_rate"].as_str().and_then(|v|v.parse::<u32>().ok()),"native_channels":stream["channels"],"time_base":stream["time_base"]}))}
// Project-aware clip inspection. Legacy clips keep their original path.
pub(crate) fn strict_decode_asset(p:&Project,path:&str,c:&Clip)->Result<Vec<f32>,AudioError>{
 if c.audio.tempo_conform.is_some(){return Ok(tempo::decode_pinned(p,c)?.pcm)}
 strict_decode(path,c)
}

/// Native spectral-only direct PCM stereo ingress. Physical WAVE extent
/// and file hash were checked on private snapshots. Exact sample atrim
/// avoids legacy time-based seek/cache rounding and forbids short output.
pub(crate) fn strict_decode_spectral(path:&str,c:&Clip)->Result<Vec<f32>,AudioError>{
    let (_,first,count)=surround_graph::spectral_clip_window(c).map_err(AudioError::InvalidInput)?;
    let end=first.checked_add(count).ok_or_else(||AudioError::InvalidInput("spectral PCM source interval overflow".into()))?;
    let bytes=usize::try_from(count).ok().and_then(|n|n.checked_mul(8)).ok_or_else(||AudioError::ResourceLimit("spectral PCM decode extent overflow".into()))?;
    if bytes>strict_audio_cap(){return Err(AudioError::ResourceLimit("spectral direct PCM decode exceeds audio buffer cap".into()));}
    reserve_audio(bytes.checked_mul(2).ok_or_else(||AudioError::ResourceLimit("spectral PCM decode allocation overflow".into()))?)?;
    let filter=format!("atrim=start_sample={first}:end_sample={end},asetpts=PTS-STARTPTS,aformat=sample_fmts=flt:channel_layouts=stereo");
    let raw=crate::color::process::decode_capture(Command::new("ffmpeg").args(["-v","error","-nostdin","-i",path,"-map","0:a:0","-vn","-af",&filter,"-c:a","pcm_f32le","-f","f32le","-ac","2","-ar","48000","-"]),bytes,crate::color::process::encode_deadline((end as f64/48000.*25.).ceil()as usize)).map_err(AudioError::DecodeFailed)?;
    if raw.len()!=bytes{return Err(AudioError::DecodeFailed(format!("spectral exact PCM decoded count differs: expected {} frames, got {} bytes",count,raw.len())));}
    let mut result=Vec::with_capacity(bytes/4);
    for b in raw.chunks_exact(4){let v=f32::from_le_bytes(b.try_into().unwrap());if !v.is_finite(){return Err(AudioError::DecodeFailed("spectral nonfinite decoded source word".into()));}result.push(v);}
    Ok(result)
}
pub(crate) fn strict_decode(path:&str,c:&Clip)->Result<Vec<f32>,AudioError>{
 if c.audio.tempo_conform.is_some(){return Err(AudioError::InvalidInput("clip-local tempo needs the pinned project decoder".into()))}
 if c.audio.native_pcm_clock.is_some(){return native_pcm::decode(path,c)}
 if conform::picture_hold(c){return Ok(Vec::new())}if conform::picture_conform(c){return conform::ReversePcm::decode(path,c)?.collect()}
 if !c.speed.is_finite()||c.speed<=0.||!c.in_point.is_finite()||c.in_point<0.||!c.duration.is_finite()||c.duration<0.||[c.audio.pitch,c.audio.highpass,c.audio.lowpass,c.audio.denoise,c.audio.echo].iter().any(|v|!v.is_finite()){return Err(AudioError::InvalidInput("finite clip/audio controls required".into()))}
 let probe=crate::color::process::capture(Command::new("ffprobe").args(["-v","error","-select_streams","a:0","-show_entries","stream=index","-of","json",path]),1024*1024,std::time::Duration::from_secs(30)).map_err(AudioError::DecodeFailed)?;
 let header:serde_json::Value=serde_json::from_slice(&probe).map_err(|e|AudioError::DecodeFailed(e.to_string()))?;let streams=header["streams"].as_array().ok_or_else(||AudioError::DecodeFailed("invalid stream probe".into()))?;if streams.is_empty(){return Err(AudioError::NoAudioTrack)}
 let remap=remap_decode(c);if remap.as_ref().is_some_and(|(_,s)|!s.is_finite()){return Err(AudioError::InvalidInput("finite time remap required".into()))}
 // ffmpeg's `-ss` seek before/after `-i` lands within a handful of samples of the
 // mathematically exact point for a nonzero seek target on some containers/codecs
 // (measured: a fixed small sample offset even with accurate_seek on, growing the
 // longer the seek). Seeking is only ever exact at the true start of the stream, so
 // we always decode from source time 0 and drop the unwanted lead-in ourselves;
 // this is what keeps ripple-deleted pieces of the same source sample-aligned with
 // each other and with an unedited decode of the same material.
 let span=remap.as_ref().map_or(c.duration*c.speed,|(_,s)|*s);
 let total=c.in_point+span;
 let samples=strict_samples(remap.as_ref().map_or(c.duration,|(_,s)|c.duration.max(*s))+c.in_point+c.audio.echo.max(0.)+2.)?;let bytes=samples.checked_mul(4).ok_or_else(||AudioError::ResourceLimit("decode bytes overflow".into()))?;if bytes>strict_audio_cap(){return Err(AudioError::ResourceLimit(format!("audio decode exceeds{}byte cap",strict_audio_cap())))}reserve_audio(bytes.checked_mul(2).ok_or_else(||AudioError::ResourceLimit("audio allocation overflow".into()))?)?;
 let raw=crate::color::process::decode_capture(Command::new("ffmpeg").args(["-v","error","-ss","0","-t",&total.to_string(),"-i",path,"-vn","-af",&filter_chain(remap.as_ref().map_or(c,|(o,_)|o)),"-f","f32le","-ac","2","-ar",&SR.to_string(),"-"]),bytes,crate::color::process::encode_deadline((total*25.).ceil() as usize)).map_err(AudioError::DecodeFailed)?;
 if raw.len()%8!=0{return Err(AudioError::DecodeFailed("partial stereo float sample".into()))}let mut out=Vec::with_capacity(raw.len()/4);for(i,b)in raw.chunks_exact(4).enumerate(){if i%32768==0{crate::guard::check()}let v=f32::from_le_bytes(b.try_into().unwrap());if !v.is_finite(){return Err(AudioError::DecodeFailed("nonfinite decoded sample".into()))}out.push(v)}
 let skip=((c.in_point*SR as f64).round() as usize).saturating_mul(2);
 if skip>=out.len(){out.clear()}else if skip>0{out.drain(0..skip);}
 crate::editorial::process_pcm_checked(&mut out,&c.audio.effects).map_err(AudioError::InvalidInput)?;if remap.is_some(){return Ok(remap_pcm(c,&out))}Ok(out)
}
/// New strict path for high-bit export only. The legacy mix/decode API is unchanged.
pub fn mix_strict(p:&Project)->Result<Vec<f32>,AudioError>{
 let plan=validate_project_audio(p)?;
 mix_validated(p,&plan,true)
}
impl From<String> for AudioError{fn from(s:String)->Self{AudioError::InvalidInput(s)}}

fn strict_limit(pcm: &mut [f32], ceiling_db: f64) {
    limiter::limit_with(pcm, ceiling_db, crate::guard::reserve, crate::guard::check);
}
#[cfg(test)]mod strict_tests{use super::*;
fn session(path:&std::path::Path)->crate::commands::Session{use crate::commands::{dispatch,Session};use serde_json::json;let mut s=Session::new();let a=dispatch(&mut s,"import_media",&json!({"path":path})).unwrap()["asset_id"].clone();let tr=dispatch(&mut s,"add_track",&json!({})).unwrap()["track_id"].clone();dispatch(&mut s,"add_clip",&json!({"track_id":tr,"source_type":"media","asset_id":a,"start":0.00001,"duration":0.2})).unwrap();s}
#[test]fn strict_mix_matches_legacy_pcm_and_limiter(){let path=std::env::temp_dir().join(format!("kimo-strict-audio-{}.wav",std::process::id()));assert!(Command::new("ffmpeg").args(["-v","error","-y","-f","lavfi","-i","sine=frequency=440:sample_rate=48000:duration=0.3","-ac","2",path.to_str().unwrap()]).status().unwrap().success());let s=session(&path);assert_eq!(mix_strict(&s.project).unwrap(),mix(&s.project));let mut a:Vec<f32>=(0..20000).map(|i|(i as f32/30.).sin()*2.).collect();let mut b=a.clone();limit(&mut a,-1.5);strict_limit(&mut b,-1.5);assert_eq!(a,b);std::fs::remove_file(path).unwrap();}
#[test]fn absent_audio_and_decode_failure_are_typed(){let path=std::env::temp_dir().join(format!("kimo-strict-video-{}.mp4",std::process::id()));assert!(Command::new("ffmpeg").args(["-v","error","-y","-f","lavfi","-i","color=s=16x16:r=25:d=0.2","-c:v","libx264",path.to_str().unwrap()]).status().unwrap().success());let s=session(&path);let c=&s.project.tracks[0].clips[0];assert_eq!(strict_decode(path.to_str().unwrap(),c).unwrap_err(),AudioError::NoAudioTrack);assert!(mix_strict(&s.project).unwrap().iter().all(|v|*v==0.));std::fs::remove_file(&path).unwrap();assert!(matches!(strict_decode(path.to_str().unwrap(),c),Err(AudioError::DecodeFailed(_))));let mut c=(**c).clone();c.speed=0.;assert!(matches!(strict_decode("unused",&c),Err(AudioError::InvalidInput(_))));}
#[test]fn oversized_timeline_rejected_before_allocation(){
    use crate::commands::{Session,dispatch};
    use serde_json::json;
    // The limit belongs to this call, not a global process environment or
    // the RAM installed on a particular CI runner.
    let normal=usize::try_from(crate::guard::effective_limits().memory_bytes).unwrap_or(usize::MAX)
        .min(crate::guard::limits().mem_bytes)/4;
    // Under a large-budget session this guards against reintroducing the old
    // 64 MiB maximum (long-form PCM is a supported workflow).
    assert_eq!(strict_audio_cap(),normal);
    let mut l=crate::resource_limits::current();
    l.memory_bytes=8*1024*1024;
    let _session_limit=crate::resource_limits::install(l);
    let cap=strict_audio_cap();
    let expected=(usize::try_from(crate::guard::effective_limits().memory_bytes).unwrap_or(usize::MAX)
        .min(crate::guard::limits().mem_bytes))/4;
    assert_eq!(cap,expected);
    assert!(cap<=2*1024*1024);
    let mut master=vec![0.25,-0.25];
    fit_master_pcm(&mut master,4).unwrap();
    assert_eq!(master,vec![0.25,-0.25,0.,0.]);
    assert!(matches!(fit_master_pcm(&mut master,cap/8*2+2),Err(AudioError::ResourceLimit(_))));
    assert_eq!(master,vec![0.25,-0.25,0.,0.]);
    fit_master_pcm(&mut master,2).unwrap();
    assert_eq!(master,vec![0.25,-0.25]);
    assert!(matches!(reserve_audio(8*1024*1024+1),Err(AudioError::ResourceLimit(_))));
    assert!(strict_samples(f64::INFINITY).is_err());
    assert!(strict_samples(-1.).is_err());
    assert!(strict_samples(usize::MAX as f64/SR as f64).is_err());

    let mut s=Session::new();
    let tr=dispatch(&mut s,"add_track",&json!({})).unwrap()["track_id"].clone();
    let cid=dispatch(&mut s,"add_clip",&json!({"track_id":tr,"source_type":"solid","color":[0,0,0],"start":0.,"duration":0.01})).unwrap()["clip_id"].as_str().unwrap().to_owned();
    // Positive control: genuine finite, small timeline receives precisely
    // 480 stereo frames, not a blanket failure in the checked mixer.
    let small=mix_strict(&s.project).unwrap();
    assert_eq!(small,vec![0.;960]);drop(small);
    // Only the clip geometry changes. There is no FFmpeg input and no large
    // allocation needed to prove that the oversized timeline is rejected.
    s.project.find_clip_mut(&cid).unwrap().duration=(cap/8+1+1024) as f64 / SR as f64;
    assert!(matches!(mix_strict(&s.project),Err(AudioError::ResourceLimit(_))));
}

}
