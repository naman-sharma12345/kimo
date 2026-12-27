//! Float programme master, distinct from a pre-master bus tap and from the
//! quantized delivery. Reuse the final programme's exact limiter/crop history.
//! Meter and hash reopened serialized FLOAT32, not the preceding f64 signal.
use super::super::kit::*;
use crate::audio::delivery_meter::{Contract, Meter, Mode};
use crate::deps::Sha256;
use std::{
    fs::File,
    io::{BufWriter, Read, Write},
    ops::Range,
    path::Path,
};

const DAY: u64 = 48_000 * 86_400;
const BLOCK: usize = 2048;
pub(super) fn preflight(a: &Value, first: u64, delivery: &Option<Contract>) -> Result<u64, String> {
    if delivery
        .as_ref()
        .is_some_and(|d| d.mode == Mode::NormalizeGain)
    {
        return Err(
            "float master supports actual analyze or verify, not gain normalization".into(),
        );
    }
    let origin = match a.get("timeline_origin_samples") {
        None => 0,
        Some(v) => v
            .as_u64()
            .or_else(|| {
                let s = v.as_str()?;
                if s.is_empty() || s.len() > 10 || !s.bytes().all(|b| b.is_ascii_digit()) {
                    return None;
                }
                s.parse().ok()
            })
            .ok_or("timeline_origin_samples must be an exact 48 kHz sample offset")?,
    };
    origin
        .checked_add(first)
        .filter(|&r| r < DAY)
        .ok_or("float master BWF start must be within one time-reference day".into())
}
fn run(s: &mut Session, a: &Value) -> Result<Value, String> {
    let o = a
        .as_object()
        .ok_or("float master arguments must be an object")?;
    if o.keys().any(|k| {
        !matches!(
            k.as_str(),
            "path"
                | "start_frame"
                | "end_frame"
                | "allow_unrouted"
                | "output_gain_db"
                | "delivery"
                | "timeline_origin_samples"
        )
    }) {
        return Err(
            "unknown float-master option; use a saved authored graph and a new output path".into(),
        );
    }
    if s.project.surround_mix.is_none() {
        return Err("author surround_mix before printing a float master".into());
    }
    super::run_print(s, a, super::Print::Float32)
}

pub(super) fn write(
    master: super::bus::Bus,
    path: &Path,
    range: Range<u64>,
    gain_db: f64,
    ceiling: Option<f64>,
    reference: u64,
    contract: Option<&Contract>,
) -> Result<Value, String> {
    let mut peak_safe = contract
        .filter(|c| c.mode == Mode::PeakSafe)
        .map(|c| master.peak_safe_gain(10f64.powf(gain_db / 20.), ceiling, c))
        .transpose()?;
    let post_gain = peak_safe.as_ref().map_or(1., |v| v.common_gain);
    let frames = range
        .end
        .checked_sub(range.start)
        .filter(|n| *n > 0)
        .ok_or("empty float PCM range")?;
    let (head, rf64) = super::stems::float_master_header(frames, reference)?;
    let size = frames
        .checked_mul(24)
        .and_then(|n| n.checked_add(head.len() as u64))
        .ok_or("float master output overflow")?;
    if super::stems::available_bytes(path.parent().ok_or("no float stage")?)
        .is_some_and(|free| free < size)
    {
        return Err("insufficient space for float master".into());
    }
    crate::audio::reserve_audio(BLOCK * 24 + 4096).map_err(|e| e.to_string())?;
    let ioerr = |e: std::io::Error| e.to_string();
    let mut out = BufWriter::with_capacity(
        BLOCK * 24,
        File::options()
            .create_new(true)
            .write(true)
            .open(path)
            .map_err(ioerr)?,
    );
    out.write_all(&head).map_err(ioerr)?;
    let mut pre_hash = Sha256::new();
    master.visit_final(10f64.powf(gain_db / 20.), range, ceiling, |frame| {
        let mut bytes = [0; 24];
        for (word, &s) in bytes.chunks_exact_mut(4).zip(&frame) {
            let actual = (s * post_gain) as f32;
            if !actual.is_finite() {
                return Err("float32 range exceeded in programme master".into());
            }
            word.copy_from_slice(&actual.to_le_bytes());
        }
        pre_hash.update(&bytes);
        out.write_all(&bytes).map_err(ioerr)
    })?;
    out.flush().map_err(ioerr)?;
    out.get_ref().sync_all().map_err(ioerr)?;
    drop(out);
    master.release()?;

    let mut f = File::open(path).map_err(ioerr)?;
    if f.metadata().map_err(ioerr)?.len() != size {
        return Err("float master length differs from exact output span".into());
    }
    let mut actual = vec![0; head.len()];
    f.read_exact(&mut actual).map_err(ioerr)?;
    if actual != head {
        return Err("float master reopened header mismatch".into());
    }
    let mut meter = Meter::new(frames)?;
    let mut digest = Sha256::new();
    let mut buf = vec![0; BLOCK * 24];
    let mut left = frames;
    let mut over = [0u64; 6];
    while left > 0 {
        crate::guard::check();
        let n = left.min(BLOCK as u64) as usize;
        let b = &mut buf[..n * 24];
        f.read_exact(b).map_err(ioerr)?;
        digest.update(b);
        for frame in b.chunks_exact(24) {
            let x = std::array::from_fn(|i| {
                f32::from_le_bytes(frame[i * 4..i * 4 + 4].try_into().unwrap()) as f64
            });
            for (k, &v) in x.iter().enumerate() {
                if v.abs() > 1. {
                    over[k] += 1;
                }
            }
            meter.push(x)?;
        }
        left -= n as u64;
    }
    let hash = digest.finish_hex();
    if hash != pre_hash.finish_hex() {
        return Err("float master reopened sample digest mismatch".into());
    }
    let measurements = meter.finish()?;
    let met = contract.and_then(|c| c.meets(&measurements));
    if let Some(c) = contract {
        if matches!(c.mode, Mode::Verify | Mode::PeakSafe) && met != Some(true) {
            return Err(c.refusal(&measurements));
        }
    }
    let mut result = json!({"encoding":"float32","bits":32,"rate":48000,"container":if rf64{"RF64"}else{"WAVE"},
        "layout":"5.1(side)","channel_order":super::NAMES,"sample_frames":frames,"authored_graph":true});
    result["time_reference_samples"] = json!(reference);
    result["pcm_f32le_sha256"] = json!(hash);
    result["over_unity_samples_per_channel"] = json!(over);
    result["output_gain_db"] = json!(gain_db);
    result["limiter_ceiling_db"] = json!(ceiling);
    result["delivery"] = json!({"contract":contract,"measurements":measurements,"target_met":met});
    if let Some(safe) = &mut peak_safe {
        safe.pcm_sha256 = Some(hash);
        result["delivery"]["gain_db"] = json!(safe.gain_db);
        result["delivery"]["peak_safe"] = json!(safe);
    }
    Ok(result)
}
pub(super) fn command() -> Command {
    let mut delivery = super::delivery_schema();
    delivery["properties"]["mode"] = json!({"enum":["analyze","verify","peak_safe"]});
    let mut schema=obj(vec![
        ("path",s("new float32 5.1(side) WAV/RF64 programme master; existing files are never replaced")),
        ("start_frame",json!({"type":"integer","minimum":0})),("end_frame",json!({"type":"integer","minimum":1})),
        ("output_gain_db",json!({"type":"number","minimum":-96,"maximum":0,"description":"Common trim ahead of the authored linked limiter; default 0 dB."})),
        ("delivery",delivery),("allow_unrouted",json!({"type":"boolean"})),
        ("timeline_origin_samples",json!({"oneOf":[{"type":"integer","minimum":0,"maximum":4147199999u64},{"type":"string","pattern":"^[0-9]{1,10}$"}]})),
    ],&["path"]);
    schema["additionalProperties"] = json!(false);
    Command{name:"export_surround_float_master",description:"Export the authored final 5.1 programme as unclipped float32 WAV or RF64. Runs the actual master processing and optional linked limiter, preserves finite headroom above 0 dBFS otherwise, and verifies reopened sample bytes, loudness and true peak. Creates a new BWF-timestamped master; no integer quantization or automatic gain.",schema,mutates:false,run}
}
