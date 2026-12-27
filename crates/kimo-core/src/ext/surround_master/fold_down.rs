//! Explicit compatibility deliverable from the exact authored six-channel
//! PCM24 master, not the independent legacy stereo mixer. ITU-R BS.775-3,
//! Table 2 (3/2 to stereo or mono), with no LFE contribution.
use crate::audio::delivery_meter::{Contract, Measurements, Meter, Mode};
use crate::{commands::Session, deps::Sha256};
use serde_json::{json, Value};
use std::{
    fs::File,
    io::{self, BufWriter, Read, Write},
    path::Path,
};

const BLOCK: usize = 4096;
const SCALE: f64 = 8388608.;
// Exact decimal Table 2 coefficients, denominator 10,000. Mixing in
// integer PCM code space avoids floating ambiguity at half-LSB ties at
// unity gain. All possible signed 24-bit sums are well within i64 / f64
// integer exactness before the final division and optional explicit gain.
const STEREO: [[i32; 6]; 2] = [
    [10000, 0, 7071, 0, 7071, 0],
    [0, 10000, 7071, 0, 0, 7071],
];
const MONO: [[i32; 6]; 1] = [[7071, 7071, 10000, 0, 5000, 5000]];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Layout {
    Stereo,
    Mono,
}
impl Layout {
    fn parse(v: Option<&Value>) -> Result<Self, String> {
        match v.and_then(Value::as_str) {
            Some("stereo") => Ok(Self::Stereo),
            Some("mono") => Ok(Self::Mono),
            _ => Err("fold-down layout must explicitly be stereo or mono".into()),
        }
    }
    fn name(self) -> &'static str {
        match self {
            Self::Stereo => "stereo",
            Self::Mono => "mono",
        }
    }
    fn channels(self) -> &'static [&'static str] {
        match self {
            Self::Stereo => &["FL", "FR"],
            Self::Mono => &["FC"],
        }
    }
    fn matrix(self) -> &'static [[i32; 6]] {
        match self {
            Self::Stereo => &STEREO,
            Self::Mono => &MONO,
        }
    }
    // All these three loudness channels have BS.1770 weight one. Padding
    // the other slots with silence does not change the sum or true peak.
    fn meter_slots(self) -> &'static [usize] {
        match self {
            Self::Stereo => &[0, 1],
            Self::Mono => &[2],
        }
    }
    fn mask(self) -> u32 {
        match self {
            Self::Stereo => 3,
            Self::Mono => 4,
        }
    }
    fn block_align(self) -> u16 {
        self.channels().len() as u16 * 3
    }
    fn coefficients(self) -> Vec<[f64; 6]> {
        self.matrix().iter().map(|&row| row.map(|w| w as f64 / 10000.)).collect()
    }
    fn map(self, input: [i32; 6], gain: f64) -> [f64; 2] {
        let mut out = [0.; 2];
        for (dst, row) in out.iter_mut().zip(self.matrix()) {
            let numerator = row.iter().zip(input).map(|(&w, x)| w as i64 * x as i64).sum::<i64>();
            *dst = (numerator as f64 / 10000.) * gain;
        }
        out
    }
}

/// PCM24 extensible RIFF or RF64, with a real channel mask. Chunk sizes do
/// not include their pad byte, but RIFF and the overall length do. Mono can
/// have an odd sample-byte count; stereo and 5.1 never do.
fn header(w: &mut impl Write, frames: u64, layout: Layout) -> io::Result<bool> {
    let align = layout.block_align();
    let data = frames.checked_mul(align as u64).ok_or(io::ErrorKind::InvalidInput)?;
    let riff = data.checked_add(data % 2 + 60).ok_or(io::ErrorKind::InvalidInput)?;
    let large = riff > u32::MAX as u64;
    w.write_all(if large { b"RF64" } else { b"RIFF" })?;
    w.write_all(&(if large { u32::MAX } else { riff as u32 }).to_le_bytes())?;
    w.write_all(b"WAVE")?;
    if large {
        w.write_all(b"ds64")?;
        w.write_all(&28u32.to_le_bytes())?;
        w.write_all(&riff.checked_add(36).ok_or(io::ErrorKind::InvalidInput)?.to_le_bytes())?;
        w.write_all(&data.to_le_bytes())?;
        w.write_all(&frames.to_le_bytes())?;
        w.write_all(&0u32.to_le_bytes())?;
    }
    w.write_all(b"fmt ")?;
    w.write_all(&40u32.to_le_bytes())?;
    w.write_all(&0xfffeu16.to_le_bytes())?;
    w.write_all(&(layout.channels().len() as u16).to_le_bytes())?;
    w.write_all(&48000u32.to_le_bytes())?;
    w.write_all(&(48000u32 * align as u32).to_le_bytes())?;
    for n in [align, 24u16, 22, 24] {
        w.write_all(&n.to_le_bytes())?;
    }
    w.write_all(&layout.mask().to_le_bytes())?;
    w.write_all(&[1, 0, 0, 0, 0, 0, 16, 0, 128, 0, 0, 170, 0, 56, 155, 113])?;
    w.write_all(b"data")?;
    w.write_all(&(if large { u32::MAX } else { data as u32 }).to_le_bytes())?;
    Ok(large)
}

fn code24(b: &[u8]) -> i32 {
    i32::from_le_bytes([b[0], b[1], b[2], if b[2] & 128 == 0 { 0 } else { 255 }])
}
fn pcm24(b: &[u8]) -> f64 { code24(b) as f64 / SCALE }
fn quantize(x: f64) -> Result<[u8; 3], String> {
    if !x.is_finite() || x.abs() > SCALE {
        return Err("fold-down exceeds full scale; lower output_gain_db (no automatic limiter)".into());
    }
    let q = x.round().clamp(-SCALE, SCALE - 1.) as i32;
    Ok(q.to_le_bytes()[..3].try_into().unwrap())
}

/// Only private, engine-created WAVs. Verify the exact file length and
/// complete serialized header before processing; never infer a layout from
/// a channel count or assume an arbitrary external WAV has this structure.
fn open_exact(path: &Path, expected: &[u8], bytes: u64) -> Result<File, String> {
    let mut f = File::open(path).map_err(|e| e.to_string())?;
    let total = bytes.checked_add(bytes % 2).and_then(|n| n.checked_add(expected.len() as u64)).ok_or("fold-down WAVE length overflow")?;
    if f.metadata().map_err(|e| e.to_string())?.len() != total {
        return Err("fold-down WAVE length disagrees with exact sample span".into());
    }
    let mut actual = vec![0u8; expected.len()];
    f.read_exact(&mut actual).map_err(|e| e.to_string())?;
    if actual != expected {
        return Err("fold-down WAVE has unexpected channel layout, format or sample count".into());
    }
    Ok(f)
}

fn print(source: &Path, dst: &Path, frames: u64, layout: Layout, gain: f64) -> Result<(String, bool), String> {
    let mut six_header = vec![];
    super::bus::header(&mut six_header, frames).map_err(|e| e.to_string())?;
    let source_bytes = frames.checked_mul(18).ok_or("fold-down source size overflow")?;
    let output_bytes = frames.checked_mul(layout.block_align() as u64).ok_or("fold-down output size overflow")?;
    let mut input = open_exact(source, &six_header, source_bytes)?;
    crate::audio::reserve_audio(BLOCK * (18 + 6)).map_err(|e| e.to_string())?;
    let mut block = vec![0u8; BLOCK * 18];
    let mut output = BufWriter::with_capacity(BLOCK * 6, File::create(dst).map_err(|e| e.to_string())?);
    let rf64 = header(&mut output, frames, layout).map_err(|e| e.to_string())?;
    let mut hash = Sha256::new();
    let mut done = 0;
    while done < frames {
        crate::guard::check();
        let n = (frames - done).min(BLOCK as u64) as usize;
        let b = &mut block[..n * 18];
        input.read_exact(b).map_err(|e| e.to_string())?;
        hash.update(b);
        for frame in b.chunks_exact(18) {
            let x = std::array::from_fn(|ch| code24(&frame[ch * 3..ch * 3 + 3]));
            let y = layout.map(x, gain);
            for &sample in &y[..layout.channels().len()] {
                output.write_all(&quantize(sample)?).map_err(|e| e.to_string())?;
            }
        }
        done += n as u64;
    }
    if output_bytes % 2 != 0 {
        output.write_all(&[0]).map_err(|e| e.to_string())?;
    }
    output.flush().map_err(|e| e.to_string())?;
    output.get_ref().sync_all().map_err(|e| e.to_string())?;
    Ok((hash.finish_hex(), rf64))
}

/// Reopen the emitted private file and meter/hash its actual integer bytes.
/// Stereo and mono use the same BS.1770-5 front-channel weighting and peak
/// interpolation as the native surround master, with unused silent slots.
fn measure(dst: &Path, frames: u64, layout: Layout) -> Result<(Measurements, String), String> {
    let mut hdr = vec![];
    header(&mut hdr, frames, layout).map_err(|e| e.to_string())?;
    let align = layout.block_align() as usize;
    let bytes = frames.checked_mul(align as u64).ok_or("fold-down measure size overflow")?;
    let mut input = open_exact(dst, &hdr, bytes)?;
    crate::audio::reserve_audio(BLOCK * align).map_err(|e| e.to_string())?;
    let mut block = vec![0u8; BLOCK * align];
    let mut meter = Meter::new(frames)?;
    let mut hash = Sha256::new();
    let mut done = 0;
    while done < frames {
        crate::guard::check();
        let n = (frames - done).min(BLOCK as u64) as usize;
        let b = &mut block[..n * align];
        input.read_exact(b).map_err(|e| e.to_string())?;
        hash.update(b);
        for f in b.chunks_exact(align) {
            let mut x = [0.; 6];
            for (&slot, word) in layout.meter_slots().iter().zip(f.chunks_exact(3)) {
                x[slot] = pcm24(word);
            }
            meter.push(x)?;
        }
        done += n as u64;
    }
    if bytes % 2 != 0 {
        let mut pad = [0u8; 1];
        input.read_exact(&mut pad).map_err(|e| e.to_string())?;
        if pad[0] != 0 { return Err("invalid nonzero mono WAVE padding".into()); }
    }
    Ok((meter.finish()?, hash.finish_hex()))
}

fn measurements(layout: Layout, m: &Measurements) -> Result<Value, String> {
    let mut report = serde_json::to_value(m).map_err(|e| e.to_string())?;
    // Expose only the real delivered speaker channels, not the four or five
    // silent meter slots. Field order follows channel_order in the response.
    report["sample_peak_dbfs_per_channel"] = json!(layout.meter_slots().iter().map(|&i| m.sample_peak_dbfs_per_channel[i]).collect::<Vec<_>>());
    report["true_peak_dbtp_per_channel"] = json!(layout.meter_slots().iter().map(|&i| m.true_peak_dbtp_per_channel[i]).collect::<Vec<_>>());
    Ok(report)
}

pub(super) fn run(ss: &mut Session, args: &Value) -> Result<Value, String> {
    let o = args.as_object().ok_or("fold-down arguments must be an object")?;
    if o.keys().any(|s| !matches!(s.as_str(), "path" | "layout" | "start_frame" | "end_frame" | "source_gain_db" | "source_delivery" | "output_gain_db" | "delivery" | "allow_unrouted" | "overwrite")) {
        return Err("unknown surround fold-down argument".into());
    }
    let dst = args.get("path").and_then(Value::as_str).ok_or("path required")?;
    if !Path::new(dst).extension().is_some_and(|e| e.eq_ignore_ascii_case("wav")) {
        return Err("surround fold-down requires .wav output".into());
    }
    let layout = Layout::parse(args.get("layout"))?;
    if ss.project.surround_mix.is_none() {
        return Err("author surround_mix before exporting its compatibility fold-down".into());
    }
    let source_gain_db = super::finite(args.get("source_gain_db"), 0., -96., 0., "source_gain_db")?;
    let gain_db = super::finite(args.get("output_gain_db"), 0., -96., 0., "output_gain_db")?;
    let rule = args.get("delivery").cloned().unwrap_or_else(|| json!({"mode":"analyze"}));
    let contract = serde_json::from_value::<Contract>(rule).map_err(|e| format!("invalid fold-down delivery contract: {e}"))?.validate()?;
    if contract.mode == Mode::PeakSafe {
        return Err("peak_safe is defined for the native six-channel master; compatibility fold-down requires explicit gain or a verified target".into());
    }
    if contract.mode == Mode::NormalizeGain {
        return Err("fold-down delivery supports analyze or verify; set explicit output_gain_db, or use source_delivery to normalize the native source master".into());
    }
    let overwrite = args.get("overwrite").map_or(Ok(false), |v| v.as_bool().ok_or("overwrite must be boolean"))?;
    let render = |draft: &str| -> Result<Value, String> {
        let private = Path::new(draft).parent().ok_or("missing private fold-down stage")?.join(".kimo-fold-work");
        std::fs::create_dir(&private).map_err(|e| format!("create private fold-down work directory: {e}"))?;
        let source = private.join("master.wav");
        let mut req = json!({"path":source.to_str().ok_or("invalid private fold-down master path")?,"output_gain_db":source_gain_db});
        for key in ["start_frame", "end_frame", "allow_unrouted"] {
            if let Some(v) = args.get(key) { req[key] = v.clone(); }
        }
        if let Some(v) = args.get("source_delivery") { req["delivery"] = v.clone(); }
        let mut master = super::run(ss, &req)?;
        let n = master["sample_frames"].as_u64().filter(|&n| n > 0).ok_or("invalid native master sample count")?;
        if master["authored_graph"] != true || master["layout"] != "5.1(side)" || master["rate"] != 48000 || master["bits"] != 24 {
            return Err("fold-down source is not the exact authored 5.1 PCM24 master".into());
        }
        let dst_path = Path::new(draft);
        let (source_hash, large) = print(&source, dst_path, n, layout, 10f64.powf(gain_db / 20.))?;
        let (m, output_hash) = measure(dst_path, n, layout)?;
        let met = contract.meets(&m);
        if contract.mode == Mode::Verify && met != Some(true) { return Err(contract.refusal(&m)); }
        master.as_object_mut().ok_or("invalid native master response")?.remove("path");
        // Keep JSON macro expansion shallow (same keys and values). The
        // native report already contains a separate nested source object.
        let mut result=json!({"path":dst,"audio_mix":"authored_surround_fold_down","reference":"ITU-R BS.775-3 Table 2",
            "layout":layout.name(),"channel_order":layout.channels(),"source_channel_order":super::NAMES});
        result.as_object_mut().ok_or("invalid fold-down result")?.extend(json!({
            "matrix":layout.coefficients(),"lfe_included":false,"bits":24,"rate":48000,
            "container":if large{"RF64"}else{"WAVE"},"start_frame":master["start_frame"],"end_frame":master["end_frame"]
        }).as_object().unwrap().clone());
        result.as_object_mut().unwrap().extend(json!({"start_sample":master["start_sample"],"sample_frames":n,
            "source_gain_db":source_gain_db,"output_gain_db":gain_db,"source_pcm24_sha256":source_hash,"pcm24_sha256":output_hash
        }).as_object().unwrap().clone());
        result["delivery"]=json!({"contract":contract,"gain_db":0.,"target_met":met,"measurements":measurements(layout,&m)?});
        result["source_master"]=master;
        Ok(crate::buildinfo::stamp(result))
    };
    if overwrite { crate::render::staged_output::publish_completed(dst, render) }
    else { crate::render::staged_output::publish_new(dst, render) }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn le32(bytes: &[u8], at: usize) -> u32 { u32::from_le_bytes(bytes[at..at+4].try_into().unwrap()) }
    fn le64(bytes: &[u8], at: usize) -> u64 { u64::from_le_bytes(bytes[at..at+8].try_into().unwrap()) }
    #[test]
    fn reference_matrix_has_exact_speaker_assignment_and_no_lfe() {
        for ch in 0..6 {
            let mut x = [0; 6]; x[ch] = 10000;
            assert_eq!(Layout::Stereo.map(x, 1.), [STEREO[0][ch] as f64, STEREO[1][ch] as f64]);
            assert_eq!(Layout::Mono.map(x, 1.), [MONO[0][ch] as f64, 0.]);
        }
        assert_eq!(Layout::Mono.map([4000,-4000,0,8000,2000,-2000],1.), [0.,0.]);
        assert!(quantize(Layout::Stereo.map([7000000,0,7000000,0,7000000,0],1.)[0]).is_err());
        assert_eq!(pcm24(&quantize(-SCALE).unwrap()),-1.);
        assert_eq!(pcm24(&quantize(SCALE).unwrap()),(SCALE-1.)/SCALE);
        assert_eq!(code24(&quantize(0.5).unwrap()),1);
        assert_eq!(code24(&quantize(-0.5).unwrap()),-1);
    }
    #[test]
    fn mono_riff_and_rf64_pad_is_outside_data_size() {
        let mut h=vec![];
        assert!(!header(&mut h,1,Layout::Mono).unwrap());
        assert_eq!((h.len(),le32(&h,4),le32(&h,64),le32(&h,40)),(68,64,3,4));
        h.clear();
        assert!(!header(&mut h,1,Layout::Stereo).unwrap());
        assert_eq!((h.len(),le32(&h,4),le32(&h,64),le32(&h,40)),(68,66,6,3));
        h.clear();
        let n=1_500_000_001; let data=n*3;
        assert!(header(&mut h,n,Layout::Mono).unwrap());
        assert_eq!((&h[..4],h.len(),le64(&h,20),le64(&h,28),le64(&h,36)),(&b"RF64"[..],104,data+1+96,data,n));
    }
}
