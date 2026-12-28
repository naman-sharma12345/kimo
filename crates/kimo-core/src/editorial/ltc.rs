//! Strict LTC acquisition from a real selected source's native PCM clock.
//! Prove zero origin, packet continuity and physical sample counts, then read
//! a bounded channel slice from source zero without seeking or resampling.
#[path = "ltc_decode.rs"]
mod decode;
use crate::model::Project;
pub(crate) use decode::{Lock, Rate};
use serde_json::{json, Value};
use std::{path::Path, process::Command, time::Duration};
const SR: i64 = 48_000;
pub(crate) const MAX_WINDOW: i64 = 60 * SR;
const MAX_PREFIX: i64 = 3600 * SR;
const MAX_PACKETS: usize = 200_000;
const MAX_CAPTURE: usize = 16 << 20;
// Only self-contained native PCM-bearing demuxers. In particular, do not
// let a reviewed digest of a concat/playlist masquerade as original bytes.
const NATIVE_PCM_DEMUXERS: &str = "wav,aiff,mov,matroska,avi,mxf,nut,mpeg,mpegts";
fn int(v: &Value) -> Option<i64> {
    v.as_i64().or_else(|| v.as_str()?.parse().ok())
}
fn ratio(v: &Value) -> Result<(i64, i64), String> {
    let (n, d) = v
        .as_str()
        .and_then(|s| s.split_once('/'))
        .ok_or("PCM source time base missing")?;
    let n = n
        .parse::<i64>()
        .map_err(|_| "invalid PCM time-base numerator")?;
    let d = d
        .parse::<i64>()
        .map_err(|_| "invalid PCM time-base denominator")?;
    if n <= 0 || d <= 0 || n > i32::MAX as i64 || d > i32::MAX as i64 {
        return Err("unsupported PCM time base".into());
    }
    Ok((n, d))
}
fn json_probe(path: &Path, args: &[&str], cap: usize, strict: bool) -> Result<Value, String> {
    crate::resource_limits::reserve(cap.saturating_mul(5))?;
    let mut cmd = Command::new("ffprobe");
    cmd.args([
        "-v",
        "error",
        "-threads",
        "1",
        "-protocol_whitelist",
        "file,pipe",
        "-format_whitelist",
        NATIVE_PCM_DEMUXERS,
    ])
    .args(args)
    .args(["-of", "json"])
    .arg(path);
    let timeout = Duration::from_secs(120);
    let raw = if strict {
        crate::color::process::capture_strict(&mut cmd, cap, timeout)?
    } else {
        crate::color::process::decode_capture(&mut cmd, cap, timeout)?
    };
    serde_json::from_slice(&raw).map_err(|e| format!("invalid native LTC PCM probe: {e}"))
}
#[derive(Clone, Copy)]
struct Native {
    channels: usize,
    bytes_per_sample: i64,
    tb: (i64, i64),
}
fn zero_time(v: &Value) -> bool {
    v.is_null() || v.as_str().and_then(|x| x.parse::<f64>().ok()) == Some(0.)
}
fn header(path: &Path, channel: usize, strict: bool) -> Result<Native, String> {
    let h=json_probe(path,&["-show_entries","stream=codec_type,codec_name,channels,sample_rate,time_base,start_pts,start_time:format=start_time","-show_streams","-show_format"],1<<20,strict)?;
    let streams = h["streams"]
        .as_array()
        .ok_or("LTC needs native source streams")?;
    let sound: Vec<_> = streams
        .iter()
        .filter(|s| s["codec_type"] == "audio")
        .collect();
    if sound.len() != 1 {
        return Err("LTC requires exactly one native PCM audio stream; select a recorder/channel or conform upstream".into());
    }
    let s = sound[0];
    let bytes_per_sample=match s["codec_name"].as_str(){Some("pcm_s16le"|"pcm_s16be")=>2,Some("pcm_s24le"|"pcm_s24be")=>3,Some("pcm_s32le"|"pcm_s32be"|"pcm_f32le"|"pcm_f32be")=>4,_=>return Err("LTC requires native 48 kHz uncompressed PCM s16/s24/s32/f32; no lossy or resampled source".into())};
    if int(&s["sample_rate"]) != Some(SR)
        || int(&s["start_pts"]).is_some_and(|x| x != 0)
        || !zero_time(&s["start_time"])
        || !zero_time(&h["format"]["start_time"])
        || streams
            .iter()
            .filter(|s| s["codec_type"] == "video")
            .any(|s| int(&s["start_pts"]) != Some(0) || !zero_time(&s["start_time"]))
    {
        return Err("LTC requires native 48 kHz PCM and unambiguous zero media/audio/video origin; no resampling or offset inference".into());
    }
    let channels = int(&s["channels"])
        .and_then(|v| usize::try_from(v).ok())
        .filter(|v| (1..=8).contains(v))
        .ok_or("LTC supports 1..8 native PCM channels")?;
    if channel >= channels {
        return Err("explicit LTC channel index outside native PCM stream".into());
    }
    Ok(Native {
        channels,
        bytes_per_sample,
        tb: ratio(&s["time_base"])?,
    })
}
fn validate_packets(path: &Path, n: Native, end: i64, strict: bool) -> Result<(), String> {
    // Decode and prove the PCM prefix only, bounded at one hour and packet
    // capture/count. Start from source zero, never re-seek a shifted grid.
    let span = format!("%+{:.6}", end as f64 / SR as f64 + 2.);
    let h = json_probe(
        path,
        &[
            "-select_streams",
            "a:0",
            "-read_intervals",
            &span,
            "-show_entries",
            "packet=pts,duration,size,flags:packet_side_data=side_data_type",
            "-show_packets",
        ],
        MAX_CAPTURE,
        strict,
    )?;
    let packets = h["packets"]
        .as_array()
        .ok_or("native LTC packet clock unavailable")?;
    if packets.is_empty() || packets.len() > MAX_PACKETS {
        return Err(
            "native LTC prefix packet evidence unavailable or exceeds 200000 packet bound".into(),
        );
    }
    let mut next = 0i128;
    let (numerator, denom) = (n.tb.0 as i128 * SR as i128, n.tb.1 as i128);
    for packet in packets {
        crate::guard::check();
        let pts = int(&packet["pts"]).ok_or("LTC PCM packet PTS missing")? as i128;
        let dur = int(&packet["duration"])
            .filter(|n| *n > 0)
            .ok_or("LTC PCM packet duration missing")? as i128;
        let size = int(&packet["size"])
            .filter(|n| *n > 0)
            .ok_or("LTC PCM packet byte count missing")? as i128;
        let duration = dur * numerator;
        if pts * numerator != next * denom
            || duration % denom != 0
            || packet["flags"].as_str().is_some_and(|s| s.contains('D') || (strict && s.contains('C')))
            || packet["side_data_list"]
                .as_array()
                .is_some_and(|q| !q.is_empty())
        {
            return Err("native LTC PCM packet clock has a gap, overlap, discard/side data or nonintegral sample time".into());
        }
        let samples = duration / denom;
        if samples <= 0 || size != samples * n.channels as i128 * n.bytes_per_sample as i128 {
            return Err(
                "native LTC PCM packet bytes disagree with its exact sample duration".into(),
            );
        }
        next += samples;
        if next >= end as i128 {
            return Ok(());
        }
    }
    Err("native LTC PCM does not fully cover the requested exact source samples".into())
}
/// The editorial patcher uses the same physical packet/byte evidence as LTC,
/// but needs no timecode channel and must never synthesize a resampled clock.
pub(crate) fn verify_patch_pcm(path: &Path, end_sample: i64) -> Result<usize, String> {
    verify_patch_pcm_profile(path, end_sample, false)
}
/// Reviewed merge snapshot opts into the same native demux packet clock
/// with strict error-level diagnostic admission, without changing LTC or
/// legacy source-edit behavior.
pub(crate) fn verify_patch_pcm_strict(path: &Path, end_sample: i64) -> Result<usize, String> {
    verify_patch_pcm_profile(path, end_sample, true)
}
fn verify_patch_pcm_profile(path: &Path, end_sample: i64, strict: bool) -> Result<usize, String> {
    if !(1..=MAX_PREFIX).contains(&end_sample) {
        return Err("source patch PCM prefix exceeds the one-hour native packet proof bound".into());
    }
    let n = header(path, 0, strict)?;
    if n.channels > 2 {
        return Err("source patch supports mono/stereo production PCM; use discrete track stems".into());
    }
    validate_packets(path, n, end_sample, strict)?;
    Ok(n.channels)
}
/// Sound-post turnover represents a standalone original PCM WAV. Verify
/// the actual demux and sole stream before applying the native packet gate.
pub(crate) fn verify_turnover_wav(path: &Path, end_sample: i64) -> Result<usize, String> {
    let h=json_probe(path,&["-show_entries","stream=codec_type:format=format_name"],1<<20,false)?;
    if h["format"]["format_name"]!="wav" || !h["streams"].as_array().is_some_and(|s|s.len()==1&&s[0]["codec_type"]=="audio"){
        return Err("linked OTIO microphone requires one self-contained native WAV PCM stream".into());
    }
    verify_patch_pcm(path,end_sample)
}
fn read_slice(
    path: &Path,
    n: Native,
    channel: usize,
    first: i64,
    count: i64,
) -> Result<Vec<f32>, String> {
    let end = first
        .checked_add(count)
        .filter(|e| *e <= MAX_PREFIX)
        .ok_or("LTC source prefix exceeds one-hour exact packet verification bound")?;
    validate_packets(path, n, end, false)?;
    let cap = usize::try_from(count)
        .ok()
        .and_then(|n| n.checked_mul(4))
        .ok_or("LTC sample bytes overflow")?;
    crate::resource_limits::reserve(cap.saturating_mul(3))?;
    let filter = format!("atrim=start_sample={first}:end_sample={end},pan=mono|c0=c{channel}");
    let mut cmd = Command::new("ffmpeg");
    cmd.args([
        "-v",
        "error",
        "-nostdin",
        "-threads",
        "1",
        "-protocol_whitelist",
        "file,pipe",
        "-format_whitelist",
        NATIVE_PCM_DEMUXERS,
        "-i",
    ])
    .arg(path)
    .args([
        "-map",
        "0:a:0",
        "-vn",
        "-sn",
        "-dn",
        "-filter_threads",
        "1",
        "-af",
        &filter,
        "-c:a",
        "pcm_f32le",
        "-f",
        "f32le",
        "-",
    ]);
    let raw = crate::color::process::decode_capture(&mut cmd, cap, Duration::from_secs(120))?;
    if raw.len() != cap {
        return Err(format!(
            "LTC decoded PCM sample count differs from packet clock: {} vs {count}",
            raw.len() / 4
        ));
    }
    let mut pcm = Vec::with_capacity(count as usize);
    for (i, q) in raw.chunks_exact(4).enumerate() {
        if i % 65536 == 0 {
            crate::guard::check()
        }
        let x = f32::from_le_bytes(q.try_into().unwrap());
        if !x.is_finite() {
            return Err("decoded LTC channel contains nonfinite PCM".into());
        }
        pcm.push(x);
    }
    Ok(pcm)
}
pub(crate) struct Measurement {
    pub lock: Lock,
    pub asset_id: String,
    pub source_sha256: String,
    pub channels: usize,
    pub channel: usize,
    pub first_sample: i64,
}
impl Measurement {
    pub(crate) fn summary(&self, words: bool) -> Value {
        let l = &self.lock;
        let mut v = json!({"asset_id":self.asset_id,"original_sha256":self.source_sha256,"native_audio_sample_rate":SR,"native_channels":self.channels,"channel":self.channel,"first_requested_sample":self.first_sample,"measured_samples":l.measured_samples,"ltc_rate":l.rate});
        v.as_object_mut().unwrap().extend(json!({"first_codeword":l.words.first(),"last_codeword":l.words.last(),"decoded_codewords":l.words.len(),"run_coverage":l.coverage,"peak_to_peak":l.peak_to_peak,"measured_clock_drift_ppm":l.measured_clock_drift_ppm,"max_phase_residual_samples":l.max_phase_residual_samples,"sample_stable":l.sample_stable}).as_object().unwrap().clone());
        v.as_object_mut().unwrap().extend(json!({"midnight_wraps":l.midnight_wraps,"phase_sample_numerator":l.phase_sample_numerator,"phase_sample_denominator":l.phase_sample_denominator,"clock_basis":"observed forward LTC codeword start samples, not inferred camera video genlock","user_bits_interpreted":false}).as_object().unwrap().clone());
        if words {
            v["codewords"] = json!(l.words)
        }
        v
    }
}
pub(crate) fn measure(
    p: &Project,
    asset_id: &str,
    first: i64,
    count: i64,
    channel: usize,
    rate: Rate,
) -> Result<Measurement, String> {
    if first < 0
        || !(SR / 2..=MAX_WINDOW).contains(&count)
        || first.checked_add(count).is_none_or(|end| end > MAX_PREFIX)
        || channel > 7
    {
        return Err("LTC needs native sample interval 0.5..60s within one-hour verified prefix and explicit channel 0..7".into());
    }
    let asset = p
        .assets
        .get(asset_id)
        .ok_or("missing registered original LTC asset")?;
    if !p.editorial.pinned_media.contains_key(asset_id) {
        return Err("pin_original_media required for verified LTC source identity".into());
    }
    let path = crate::media_pins::resolved_original(p, asset)?;
    let before = crate::proxy::fingerprint(&path)?;
    crate::media_pins::verify_fingerprint(p, asset_id, &before)?;
    // A saved pin is a declared identity, not proof that an arbitrary
    // external project file actually pinned a single valid native file.
    crate::media_pins::inspect(asset, &path)
        .map_err(|e| format!("LTC requires a verified self-contained native original: {e}"))?;
    let n = header(&path, channel, false)?;
    let pcm = read_slice(&path, n, channel, first, count)?;
    let lock = decode::decode(&pcm, first, rate)?;
    let after = crate::proxy::fingerprint(&path)?;
    if after.stamp != before.stamp || after.sha256 != before.sha256 {
        return Err("original LTC source changed during analysis".into());
    }
    Ok(Measurement {
        lock,
        asset_id: asset_id.into(),
        source_sha256: before.sha256,
        channels: n.channels,
        channel,
        first_sample: first,
    })
}
/// Reuse the same strict BMC decoder for a caller that has already
/// independently established a contiguous native PCM file/sample lattice.
pub(crate) fn measure_contiguous_pcm(samples: &[f32], rate: Rate) -> Result<Lock, String> {
    decode::decode(samples, 0, rate)
}

pub(crate) fn parse_rate(a: &Value, num: &str, den: &str, drop: &str) -> Result<Rate, String> {
    Rate::new(
        a.get(num)
            .and_then(Value::as_i64)
            .ok_or("explicit LTC rate numerator required")?,
        a.get(den)
            .and_then(Value::as_i64)
            .ok_or("explicit LTC rate denominator required")?,
        a.get(drop)
            .and_then(Value::as_bool)
            .ok_or("explicit LTC drop_frame boolean required")?,
    )
}
pub(crate) fn exact_sample(t: f64) -> Result<i64, String> {
    let v = t * SR as f64;
    let n = v.round();
    if !v.is_finite()
        || v < 0.
        || v > MAX_PREFIX as f64
        || (v - n).abs() > 8. * f64::EPSILON * v.abs().max(1.)
    {
        return Err("LTC sync requires source in-point exactly on native 48k sample lattice within bounded prefix".into());
    }
    Ok(n as i64)
}
/// Divide a nonnegative rational sample offset once, to nearest sample; ties
/// towards later sample (also report the signed rational remainder).
pub(crate) fn rounded_offset(value: i128, den: i64) -> Result<(i64, i64), String> {
    if value < 0 || den <= 0 {
        return Err("invalid nonnegative LTC placement rational".into());
    }
    let den = den as i128;
    let round = (value + den / 2) / den;
    Ok((
        i64::try_from(round).map_err(|_| "LTC offset sample overflow")?,
        i64::try_from(value - round * den).map_err(|_| "LTC residual overflow")?,
    ))
}
