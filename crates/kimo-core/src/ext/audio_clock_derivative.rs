//! A caller-reviewed affine recorder-clock measurement turned into a new,
//! independently usable native WAVE derivative. No project edit, guessed
//! timecode, or copied BWF identity. Exact input sample positions; finite
//! bounded band-limited reconstruction, one verified source byte stream.
use super::{audio_clock_measure, audio_source_channels, kit::*, verified_project_package as publish};
use crate::deps::Sha256;
use std::{
    collections::VecDeque,
    fs::{self, File, OpenOptions},
    io::{BufWriter, Write},
    ops::Range,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};
const SR: u64 = 48000;
const MAX_CLOCK_SAMPLE: u64 = 12 * 3600 * SR;
const MAX_OUTPUT_SAMPLES: u64 = 20 * 60 * SR;
const MAX_OUTPUT_MIB: u64 = 512;
const RADIUS: usize = 48;
const TAPS: usize = 2 * RADIUS + 1;
const PHASES: usize = 2048;
const BETA: f64 = 10.0;
const CUTOFF_HZ: f64 = 22000.;
const WRITE_BLOCK: usize = 64 * 1024;
static NEXT: AtomicU64 = AtomicU64::new(0);

#[derive(Clone, Debug)]
struct Plan {
    reference_anchor: u64,
    candidate_anchor: u64,
    num: u64,
    den: u64,
    reference: Range<u64>,
    source: Range<u64>,
}
fn uint(a: &Value, k: &str) -> Result<u64, String> {
    a.get(k).and_then(Value::as_u64).ok_or_else(|| format!("{k} must be an integer native sample/count"))
}
impl Plan {
    fn new(m: &Value, reference: Range<u64>) -> Result<Self, String> {
        let num = uint(m, "rate_num")?;
        let den = uint(m, "rate_den")?;
        let reference_anchor = uint(m, "anchor_reference_sample")?;
        let candidate_anchor = uint(m, "anchor_candidate_sample")?;
        let last = m["reference_anchor_span"].get(1).and_then(Value::as_u64)
            .ok_or("replayed measurement anchor span missing")?;
        if num == 0 || den == 0 || num > MAX_CLOCK_SAMPLE || den > MAX_CLOCK_SAMPLE
            || num == den || u128::from(num.abs_diff(den)) * 1_000_000 > u128::from(den) * 1000 {
            return Err("recorder derivative requires a nonzero measured affine drift of at most +/-1000 ppm".into());
        }
        if reference_anchor > last || last > MAX_CLOCK_SAMPLE || candidate_anchor > MAX_CLOCK_SAMPLE
            || m["reference_anchor_span"].get(0).and_then(Value::as_u64) != Some(reference_anchor)
            || m["candidate_anchor_span"].get(0).and_then(Value::as_u64) != Some(candidate_anchor)
            || reference.start < reference_anchor || reference.end > last + 1
            || reference.start >= reference.end || reference.end - reference.start > MAX_OUTPUT_SAMPLES {
            return Err("recorder derivative output must be a positive half-open native reference sample interval within observed anchors, <=20 minutes; no extrapolation".into());
        }
        let mut p = Self { reference_anchor, candidate_anchor, num, den, reference, source: 0..0 };
        let (first, _) = p.position(p.reference.start)?;
        let (last, _) = p.position(p.reference.end - 1)?;
        p.source = first.checked_sub(RADIUS as u64).ok_or("recorder derivative needs actual left filter neighbors; no edge padding")?..
            last.checked_add(RADIUS as u64 + 1).ok_or("recorder derivative source interval overflow")?;
        let frames = uint(&m["candidate_source"], "sample_frames")?;
        if p.source.end > frames {
            return Err("recorder derivative needs actual right filter neighbors; no edge padding".into());
        }
        Ok(p)
    }
    fn count(&self) -> u64 { self.reference.end - self.reference.start }
    fn position(&self, r: u64) -> Result<(u64, u64), String> {
        // Integer clock, not incremental floating time. One source coordinate
        // per reference sample even after an arbitrary output interval split.
        let x = i128::from(self.candidate_anchor) * i128::from(self.den)
            + (i128::from(r) - i128::from(self.reference_anchor)) * i128::from(self.num);
        let d = i128::from(self.den);
        let q = u64::try_from(x.div_euclid(d)).map_err(|_| "negative or unrepresentable candidate clock")?;
        let r = u64::try_from(x.rem_euclid(d)).map_err(|_| "candidate clock remainder overflow")?;
        Ok((q, r))
    }
}

// I0 power series, x in [0,10]. Fixed order, finite terms and no platform
// audio resampler or phase-denominator approximation. Floating kernel math
// is an approximation (versioned algorithm), source clock is exact rational.
fn i0(x: f64) -> f64 {
    let y = x * x / 4.;
    let (mut s, mut t) = (1., 1.);
    for k in 1..=48 {
        t *= y / (k * k) as f64;
        s += t;
        if t <= f64::EPSILON * s { break; }
    }
    s
}
struct Kernel {
    rows: Vec<[f64; TAPS]>,
    cutoff: f64,
}
impl Kernel {
    fn new(num: u64, den: u64) -> Result<Self, String> {
        if num == 0 || den == 0 { return Err("invalid recorder filter ratio".into()); }
        crate::audio::reserve_audio((PHASES + 1) * TAPS * 8 + WRITE_BLOCK * 3 + 65536)
            .map_err(|e| e.to_string())?;
        // A 22 kHz input low pass; reduce cutoff at rates >1 to avoid
        // aliasing into the 48 kHz reference output. No time-stretch/pitch
        // compensation: this is an acquisition sample-clock derivative.
        let cutoff = (CUTOFF_HZ / SR as f64) * (den as f64 / num as f64).min(1.);
        let i0norm = i0(BETA) - 1.;
        let mut rows = Vec::with_capacity(PHASES + 1);
        for p in 0..=PHASES {
            if p % 32 == 0 { crate::guard::check(); }
            let phase = p as f64 / PHASES as f64;
            let mut h = [0.; TAPS];
            for (j, v) in h.iter_mut().enumerate() {
                let t = j as f64 - RADIUS as f64 - phase;
                if t.abs() >= RADIUS as f64 { continue; }
                let win = (i0(BETA * (1. - (t / RADIUS as f64).powi(2)).max(0.).sqrt()) - 1.) / i0norm;
                let arg = std::f64::consts::PI * (2. * cutoff) * t;
                let sinc = if arg == 0. { 1. } else { arg.sin() / arg };
                *v = 2. * cutoff * sinc * win;
            }
            let dc: f64 = h.iter().sum();
            if !dc.is_finite() || dc.abs() < 0.5 { return Err("invalid recorder filter kernel DC response".into()); }
            for v in &mut h { *v /= dc; }
            rows.push(h);
        }
        Ok(Self { rows, cutoff })
    }
    fn phase(&self, rem: u64, den: u64) -> (usize, f64) {
        let x = u128::from(rem) * PHASES as u128;
        let p = (x / u128::from(den)) as usize;
        let f = (x % u128::from(den)) as f64 / den as f64;
        (p, f)
    }
    fn sample(&self, samples: &VecDeque<f64>, rem: u64, den: u64) -> Result<f32, String> {
        let (p, f) = self.phase(rem, den);
        if samples.len() != TAPS || p >= PHASES { return Err("incomplete recorder filter support".into()); }
        let left = &self.rows[p]; let right = &self.rows[p + 1];
        let mut value = 0.;
        for (i, &x) in samples.iter().enumerate() {
            value += x * ((1. - f) * left[i] + f * right[i]);
        }
        let y = value as f32;
        if !y.is_finite() { return Err("recorder derivative produced nonfinite float32; no clipping or normalization".into()); }
        Ok(y)
    }
}
struct Filter<'a> {
    plan: &'a Plan,
    kernel: &'a Kernel,
    ring: VecDeque<f64>,
    next_source: u64,
    next_reference: u64,
    next_position: Option<(u64, u64)>,
}
impl<'a> Filter<'a> {
    fn new(plan: &'a Plan, kernel: &'a Kernel) -> Result<Self, String> {
        Ok(Self { plan, kernel, ring: VecDeque::with_capacity(TAPS),
            next_source: plan.source.start, next_reference: plan.reference.start,
            next_position: Some(plan.position(plan.reference.start)?) })
    }
    fn push<F>(&mut self, source: u64, sample: f64, mut output: F) -> Result<(), String>
    where F: FnMut(f32) -> Result<(), String> {
        if source != self.next_source || source >= self.plan.source.end || !sample.is_finite() {
            return Err("discontinuous or nonfinite recorder source stream".into());
        }
        self.next_source += 1;
        if self.ring.len() == TAPS { self.ring.pop_front(); }
        self.ring.push_back(sample);
        // Monotone source coordinate: consume each actual source word at
        // most once; two outputs can use the same ring at rates below 1.
        while let Some((q, rem)) = self.next_position {
            let need = q + RADIUS as u64;
            if source < need { break; }
            if source != need { return Err("missing exact recorder filter neighbor".into()); }
            if (self.next_reference - self.plan.reference.start) % 4096 == 0 { crate::guard::check(); }
            output(self.kernel.sample(&self.ring, rem, self.plan.den)?)?;
            self.next_reference += 1;
            self.next_position = if self.next_reference == self.plan.reference.end {
                None
            } else { Some(self.plan.position(self.next_reference)?) };
        }
        Ok(())
    }
    fn finish(&self) -> Result<(), String> {
        if self.next_source != self.plan.source.end || self.next_reference != self.plan.reference.end || self.next_position.is_some() {
            return Err("recorder output incomplete; never pad or truncate altered source".into());
        }
        Ok(())
    }
}
struct Stage { path: PathBuf, published: bool }
impl Stage {
    fn new(parent: &Path) -> Result<Self, String> {
        for _ in 0..64 {
            let path = parent.join(format!(".kimo-recorder-derivative-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
            match fs::create_dir(&path) {
                Ok(()) => return Ok(Self { path, published: false }),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(e.to_string()),
            }
        }
        Err("could not reserve private recorder derivative stage".into())
    }
}
impl Drop for Stage {
    fn drop(&mut self) { if !self.published { let _ = fs::remove_dir_all(&self.path); } }
}
struct WaveWriter {
    out: BufWriter<File>,
    all: Sha256,
    pcm: Sha256,
    block: Vec<u8>,
    count: u64,
    expected: u64,
    peak: f32,
}
impl WaveWriter {
    fn new(path: &Path, count: u64, cap: u64) -> Result<Self, String> {
        let header = audio_source_channels::mono_float_header(count)?;
        let total = (header.len() as u64).checked_add(count.checked_mul(4).ok_or("PCM output overflow")?).ok_or("WAVE output overflow")?;
        if total > cap { return Err(format!("recorder derivative needs {total} bytes, above explicit output cap {cap}")); }
        let f = OpenOptions::new().write(true).create_new(true).open(path).map_err(|e| e.to_string())?;
        let mut out = BufWriter::with_capacity(WRITE_BLOCK, f);
        out.write_all(&header).map_err(|e| e.to_string())?;
        let mut all = Sha256::new(); all.update(&header);
        Ok(Self {out, all, pcm: Sha256::new(), block: Vec::with_capacity(WRITE_BLOCK), count: 0, expected: count, peak: 0.})
    }
    fn flush_block(&mut self) -> Result<(), String> {
        self.out.write_all(&self.block).map_err(|e| e.to_string())?;
        self.pcm.update(&self.block); self.all.update(&self.block);
        self.block.clear(); Ok(())
    }
    fn sample(&mut self, y: f32) -> Result<(), String> {
        if self.count >= self.expected { return Err("recorder output would exceed exact sample count".into()); }
        self.block.extend(y.to_le_bytes()); self.count += 1; self.peak = self.peak.max(y.abs());
        if self.block.len() == WRITE_BLOCK { self.flush_block()?; }
        Ok(())
    }
    fn finish(mut self, path: &Path) -> Result<(String, String, u64, f32), String> {
        if self.count != self.expected { return Err("recorder output sample count incomplete".into()); }
        self.flush_block()?;
        self.out.flush().map_err(|e| e.to_string())?;
        self.out.get_ref().sync_all().map_err(|e| e.to_string())?;
        drop(self.out);
        let hash = self.all.finish_hex(); let pcm = self.pcm.finish_hex();
        let expected = audio_source_channels::mono_float_header(self.count)?.len() as u64 + self.count * 4;
        let actual = crate::proxy::fingerprint(path)?;
        if actual.sha256 != hash || actual.stamp.bytes != expected {
            return Err("staged derivative WAVE failed independent byte verification".into());
        }
        Ok((hash, pcm, expected, self.peak))
    }
}
enum Review<'a> {
    Full(&'a Value),
    Digest(&'a str),
}
impl<'a> Review<'a> {
    fn parse(a: &'a Value) -> Result<Self,String> {
        match (a.get("measurement_receipt"),a.get("measurement_receipt_sha256")) {
            (Some(v),None) if v.is_object() => Ok(Self::Full(v)),
            (None,Some(v)) => {
                let s=v.as_str().filter(|s|s.len()==64&&s.bytes().all(|b|b.is_ascii_digit()||(b'a'..=b'f').contains(&b)))
                    .ok_or("reviewed measurement_receipt_sha256 must be 64 lowercase hexadecimal digits")?;
                Ok(Self::Digest(s))
            }
            _ => Err("exactly one reviewed measurement_receipt object or measurement_receipt_sha256 digest is required".into()),
        }
    }
    fn verify(&self, actual:&Value) -> Result<(),String> {
        let expected=actual["receipt_sha256"].as_str().ok_or("replayed measurement digest missing")?;
        if audio_clock_measure::receipt_digest(actual)?!=expected{return Err("invalid replayed recorder measurement digest".into());}
        let matched=match self{
            Self::Full(v) if v.get("receipt_sha256").is_none()=>{
                // Compatibility with a reviewed pre-digest measurement.
                // Remove ONLY the two newly additive fields; every original
                // field must still compare exactly, not a caller-chosen subset.
                let mut legacy=actual.clone();
                let o=legacy.as_object_mut().unwrap();o.remove("receipt_sha256");o.remove("max_lag_samples");
                *v==&legacy
            }
            Self::Full(v)=>*v==actual,
            Self::Digest(s)=>*s==expected,
        };
        if !matched{return Err("replayed recorder measurement differs from reviewed receipt; re-measure and review current original sources".into());}
        Ok(())
    }
}
fn artifact_total(wave_bytes:u64,manifest_bytes:u64,cap:u64)->Result<u64,String>{
    let total=wave_bytes.checked_add(manifest_bytes).ok_or("recorder derivative total artifact byte count overflow")?;
    if total>cap{return Err(format!("recorder derivative complete WAVE + manifest needs {total} bytes, above explicit total output cap {cap}"));}
    Ok(total)
}
fn run(ss: &mut Session, a: &Value) -> Result<Value, String> {
    let request = a.get("measurement_args").filter(|x| x.is_object()).ok_or("explicit measurement_args required")?;
    if request.as_object().unwrap().keys().any(|k|!matches!(k.as_str(),"reference_asset_id"|"candidate_asset_id"|
        "reference_channel"|"candidate_channel"|"anchors"|"window_samples"|"max_lag_samples"|"min_correlation"|
        "max_drift_ppm"|"max_residual_samples")) {
        return Err("unknown recorder measurement_args key; replay only the supported reviewed measurement request".into());
    }
    let reviewed = Review::parse(a)?;
    // Output length/options and destination refusal before source analysis.
    let first = uint(a, "reference_start_sample")?;
    let end = uint(a, "reference_end_sample_exclusive")?;
    if end > MAX_CLOCK_SAMPLE + 1 || end <= first || end - first > MAX_OUTPUT_SAMPLES {
        return Err("reference output must be a positive native interval <=20 minutes".into());
    }
    let cap = match a.get("max_output_mib") {
        None => 256,
        Some(v) => v.as_u64().filter(|n| (1..=MAX_OUTPUT_MIB).contains(n)).ok_or("max_output_mib must be 1..512")?,
    } << 20;
    let head = audio_source_channels::mono_float_header(end-first)?;
    if head.len() as u64 + (end-first)*4 > cap { return Err("recorder derivative exceeds explicit output cap".into()); }
    let dest = publish::destination(str_arg(a, "output_dir")?)?;
    let parent = dest.parent().ok_or("recorder derivative output parent missing")?;
    if !cfg!(any(target_os = "linux", windows)) { return Err("atomic recorder derivative publication supports Windows/Linux only".into()); }
    // Re-run the exact native read-only measurement against current pinned
    // originals. Never accept a caller-authored or manually changed slope,
    // anchors, polarity, channel/source hashes, or fabricated receipt.
    let measured = audio_clock_measure::run(ss, request)?;
    reviewed.verify(&measured)?;
    let plan = Plan::new(&measured, first..end)?;
    let candidate = measured["candidate_asset_id"].as_str().ok_or("replayed candidate asset missing")?;
    let channel = usize::try_from(uint(&measured["candidate_source"], "channel")?).map_err(|_| "invalid candidate ordinal")?;
    let pin = ss.project.editorial.pinned_media.get(candidate).ok_or("candidate source pin missing")?;
    let asset = ss.project.assets.get(candidate).ok_or("candidate source asset missing")?;
    let source = crate::media_pins::resolved_original(&ss.project, asset)?;
    let kernel = Kernel::new(plan.num, plan.den)?;
    let mut filter = Filter::new(&plan, &kernel)?;
    let mut stage = Stage::new(parent)?;
    let waveform = stage.path.join("conformed.wav");
    let mut writer = WaveWriter::new(&waveform, plan.count(), cap)?;
    // Selected native PCM is streamed in order from a second actual opened
    // source handle. The scanner hashes *every* source byte in that same
    // stream, including unselected PCM/metadata. Staging never publishes on
    // pin drift, trailing corrupt chunks, cancellation or sample error.
    let source_info = audio_source_channels::visit_pinned_pcm_interval(&source,pin,channel,plan.source.clone(),|i,x|filter.push(i,x,|s|writer.sample(s)))?;
    filter.finish()?;
    if measured["candidate_source"]["sha256"].as_str() != Some(source_info.sha256.as_str())
        || measured["candidate_source"]["sample_frames"].as_u64() != Some(source_info.frames)
        || measured["candidate_source"]["native_channels"].as_u64() != Some(source_info.channels as u64)
        || measured["candidate_source"]["encoding"].as_str() != Some(source_info.encoding)
        || measured["candidate_source"]["container"].as_str() != Some(source_info.container) {
        return Err("candidate native source changed between measured clock and decoded derivative".into());
    }
    let (wave_sha, pcm_sha, bytes, peak) = writer.finish(&waveform)?;
    let chunks = source_info.chunks.iter().map(|(id,n)|json!({
        "fourcc":id.iter().map(|b|if b.is_ascii_graphic()||*b==b' '{char::from(*b)}else{'?'}).collect::<String>(),
        "id_bytes":id,"bytes":n,"disposition":if matches!(id,b"fmt "|b"fact"|b"data"){ "new_float_mono_WAVE_structure_or_transformed_PCM" }else{ "retained_in_pinned_original_only_not_copied" }
    })).collect::<Vec<_>>();
    let (first_q,first_rem) = plan.position(plan.reference.start)?;
    let (last_q,last_rem) = plan.position(plan.reference.end-1)?;
    let manifest = json!({
        "format":"kimo_recorder_clock_derivative_v1","measurement_args":request,"replayed_measurement":measured,
        "reference_output_sample_interval":[first,end],"sample_rate":SR,"output_samples":plan.count(),"output_channels":1,
        "source_filter_interval":[plan.source.start,plan.source.end],"source_first_floor_remainder":[first_q,first_rem],
        "source_last_floor_remainder":[last_q,last_rem],"source_phase_denominator":plan.den,
        "filter":{"profile":"kaiser_minus_one_dc_normalized_97tap_polyphase2048_linear_phase_interp_v1",
            "taps":TAPS,"radius":RADIUS,"table_intervals":PHASES,"beta":BETA,"base_cutoff_hz":CUTOFF_HZ,
            "candidate_input_cutoff_hz":kernel.cutoff*SR as f64,"accumulator":"f64","output":"f32le","edge_padding":false,
            "clock":"exact integer affine coordinates; normalized finite sinc approximation; fixed accumulation order",
            "sampled_response_note":"Measured design probes, not a universal all-frequency or cross-platform bit-identical guarantee."},
        "source_chunk_inventory":chunks,"source_candidate_file_bytes":pin.bytes,
        "output":{"file":"conformed.wav","container":"RIFF","encoding":"pcm_f32le","bytes":bytes,
            "sha256":wave_sha,"pcm_sha256":pcm_sha,"absolute_sample_peak":peak},
        "metadata_policy":"Ordinary mono WAVE only. No source BWF bext, time_reference, originator/UMID, loudness, iXML or ancillary metadata copied or invented. Original hashed and retained unchanged; explicit source reference mapping is in this manifest.",
        "source_identity_policy":"Reference and candidate bytes verified from replayed native measurement handles; transformed candidate bytes verified again in exact source scan. No claim that originals cannot change after these reads.",
        "automatic_edit":false,"polarity_inverted":false,"gain_normalized":false,"pitch_preserved":false,"genlock_claimed":false
    });
    let manifest_path = stage.path.join("manifest.json");
    let encoded = serde_json::to_vec_pretty(&manifest).map_err(|e|e.to_string())?;
    // The explicit budget covers the entire published artifact, not just
    // its waveform. Exact serialized manifest length is known before any
    // final publication; failure also removes the staged complete WAVE.
    let total_bytes=artifact_total(bytes,encoded.len()as u64,cap)?;
    let mut f = OpenOptions::new().write(true).create_new(true).open(&manifest_path).map_err(|e|e.to_string())?;
    f.write_all(&encoded).and_then(|_|f.sync_all()).map_err(|e|e.to_string())?;
    drop(f);
    let mh = crate::proxy::fingerprint(&manifest_path)?;
    if mh.sha256 != crate::deps::sha256_hex(&encoded) || mh.stamp.bytes != encoded.len() as u64 { return Err("staged recorder receipt failed byte verification".into()); }
    crate::guard::check();
    publish::sync_dir(&stage.path)?;
    crate::guard::check();
    publish::publish(&stage.path,&dest)?;
    stage.published = true;
    let parent_synced = cfg!(unix) && publish::sync_dir(parent).is_ok();
    Ok(json!({"directory":dest,"path":dest.join("conformed.wav"),"manifest":dest.join("manifest.json"),
        "manifest_sha256":mh.sha256,"sha256":manifest["output"]["sha256"],"pcm_sha256":manifest["output"]["pcm_sha256"],
"artifact_bytes":total_bytes,"waveform_bytes":bytes,"manifest_bytes":encoded.len(),
        "sample_rate":SR,"sample_count":plan.count(),"channels":1,"reference_start_sample":first,
        "reference_end_sample_exclusive":end,"parent_directory_synced":parent_synced,"automatic_edit":false}))
}
pub fn commands() -> Vec<Command> {
    let measurement_schema = audio_clock_measure::commands().into_iter().next().unwrap().schema;
    vec![Command{name:"render_audio_recorder_clock_derivative",mutates:false,
        description:"Render a new mono native float32 WAVE derivative from a reviewed measured affine recorder clock without editing the project. Replays the original exact measurement request/receipt, pinned RIFF/RF64 source, nonzero drift <=1000 ppm. Exact half-open reference samples inside observed anchors, <=20 minutes, bounded 97-tap polyphase filter and actual source neighbors; no padding/extrapolation, no pitch preservation, BWF identity copying or automatic sync. Atomic new verified directory.",
        schema:{
            let mut schema=obj(vec![("measurement_args",measurement_schema),
                ("measurement_receipt",json!({"type":"object","description":"Exact previously reviewed full measure_audio_recorder_clock result. Use either this or the returned digest, not both."})),
                ("measurement_receipt_sha256",json!({"type":"string","pattern":"^[0-9a-f]{64}$","description":"Exact digest returned by a previously reviewed measurement. Useful for large source receipts; native analysis is still replayed."})),
                ("reference_start_sample",json!({"type":"integer","minimum":0})),("reference_end_sample_exclusive",json!({"type":"integer","minimum":1})),
                ("output_dir",s("new separate explicit absolute directory, existing parent")),("max_output_mib",json!({"type":"integer","minimum":1,"maximum":512,"default":256,"description":"Total published WAVE + JSON manifest byte budget, not waveform only."}))],
                &["measurement_args","reference_start_sample","reference_end_sample_exclusive","output_dir"]);
            schema["oneOf"]=json!([{"required":["measurement_receipt"],"not":{"required":["measurement_receipt_sha256"]}},
                {"required":["measurement_receipt_sha256"],"not":{"required":["measurement_receipt"]}}]);schema
        },run}]
}

#[cfg(test)]
mod tests {
    use super::*;
    const A:u64=24000;
    const C:u64=24138;
    const LAST:u64=A+1200*SR;
    fn measurement(num:u64,den:u64)->Value{
        json!({"rate_num":num,"rate_den":den,"anchor_reference_sample":A,"anchor_candidate_sample":C,
            "reference_anchor_span":[A,LAST],"candidate_anchor_span":[C,C+((LAST-A)*num)/den],
            "candidate_source":{"sample_frames":LAST+SR*5}})
    }
    fn render<F:Fn(u64)->f64>(p:&Plan,k:&Kernel,source:F)->Vec<f32>{
        let mut filter=Filter::new(p,k).unwrap();
        let mut out=Vec::new();
        for i in p.source.clone(){filter.push(i,source(i),|s|{out.push(s);Ok(())}).unwrap();}
        filter.finish().unwrap();
        out
    }
    fn tone(q:u64,rem:u64,den:u64)->f64{
        let mut y=0.015625;
        for(f,g)in [(503u64,0.30),(8000,0.20),(19003,0.15)]{
            let n=((u128::from(q)*u128::from(den)+u128::from(rem))*u128::from(f))%(u128::from(den)*u128::from(SR));
            y+=g*(std::f64::consts::TAU*n as f64/(den*SR)as f64).sin();
        }
        y
    }
    #[test]
    fn total_artifact_budget_includes_receipt_and_never_wraps(){
        let mib=1<<20;
        assert_eq!(artifact_total(mib-118,118,mib).unwrap(),mib);
        assert!(artifact_total(mib-118,119,mib).unwrap_err().contains("complete WAVE + manifest"));
        assert!(artifact_total(u64::MAX,1,u64::MAX).is_err());
    }
    #[test]
    fn exact_replayed_receipt_and_digest_require_all_fields_and_unaltered_identity(){
        let mut actual=measurement(20001,20000);
        actual["reference_source"]=json!({"sample_frames":17_280_000_000u64,"sha256":"source"});
        actual["anchors"]=json!([{"peak":0.968769829531975,"polarity":-1}]);
        actual["max_lag_samples"]=json!(2400);
        actual["receipt_sha256"]=json!(audio_clock_measure::receipt_digest(&actual).unwrap());
        let digest=actual["receipt_sha256"].as_str().unwrap();
        assert!(Review::Digest(digest).verify(&actual).is_ok());
        assert!(Review::Digest(&"0".repeat(64)).verify(&actual).is_err());
        assert!(Review::Full(&actual).verify(&actual).is_ok());
        let mut legacy=actual.clone();let o=legacy.as_object_mut().unwrap();o.remove("receipt_sha256");o.remove("max_lag_samples");
        assert!(Review::Full(&legacy).verify(&actual).is_ok());
        let mut bound=actual.clone();bound["max_lag_samples"]=json!(2401);
        bound["receipt_sha256"]=json!(audio_clock_measure::receipt_digest(&bound).unwrap());
        assert!(Review::Digest(digest).verify(&bound).is_err());
        assert!(Review::Full(&actual).verify(&bound).is_err());
        legacy["anchors"][0].as_object_mut().unwrap().remove("polarity");
        assert!(Review::Full(&legacy).verify(&actual).is_err());
        let mut forged=actual.clone();forged["rate_num"]=json!(20002);
        assert!(Review::Full(&forged).verify(&actual).is_err());
        let mut stale=actual.clone();stale["candidate_source"]["sample_frames"]=json!(43);
        let other=audio_clock_measure::receipt_digest(&stale).unwrap();
        assert_ne!(other,digest);assert!(Review::Digest(&other).verify(&actual).is_err());
        assert!(Review::parse(&json!({})).is_err());
        assert!(Review::parse(&json!({"measurement_receipt":actual,"measurement_receipt_sha256":digest})).is_err());
    }
    #[test]
    fn late_sparse_exact_clock_split_and_impulse_oracle(){
        let start=LAST-10000;
        for(num,den)in [(20001,20000),(19999,20000),(4001,4000),(3999,4000),(1001,1000),(999,1000)]{
            let m=measurement(num,den);
            let p=Plan::new(&m,start..start+4096).unwrap();
            let k=Kernel::new(num,den).unwrap();
            let source=|i|f64::from(tone(i,0,1)as f32);
            let full=render(&p,&k,source);
            assert_eq!(full.len(),4096);
            for(i,&v)in full.iter().enumerate(){
                let r=start+i as u64;
                let exact=u128::from(C)*u128::from(den)+u128::from(r-A)*u128::from(num);
                let q=(exact/u128::from(den))as u64;let rem=(exact%u128::from(den))as u64;
                assert_eq!(p.position(r).unwrap(),(q,rem));
                assert!((f64::from(v)-tone(q,rem,den)).abs()<5e-5);
            }
            let first=render(&Plan::new(&m,start..start+777).unwrap(),&k,source);
            let last=render(&Plan::new(&m,start+777..start+4096).unwrap(),&k,source);
            assert_eq!(full.iter().map(|x|x.to_bits()).collect::<Vec<_>>(),first.iter().chain(&last).map(|x|x.to_bits()).collect::<Vec<_>>());
            let part=render(&Plan::new(&m,start+499..start+1776).unwrap(),&k,source);
            assert_eq!(part.iter().map(|x|x.to_bits()).collect::<Vec<_>>(),full[499..1776].iter().map(|x|x.to_bits()).collect::<Vec<_>>());
            let(q,rem)=p.position(start+2000).unwrap();let marker=q+if rem*2>=den{1}else{0};
            let inverse=A+(((marker-C)*den+num/2)/num);
            let mark=render(&Plan::new(&m,inverse-96..inverse+97).unwrap(),&k,|i|if i==marker{1.}else{0.});
            let peak=inverse-96+mark.iter().enumerate().max_by(|(_,a),(_,b)|a.abs().total_cmp(&b.abs())).unwrap().0 as u64;
            assert!(peak.abs_diff(inverse)<=1);
        }
    }
    #[test]
    fn normalized_phase_table_passband_and_true_near_nyquist_alias_probes(){
        for(num,den)in [(20001,20000),(19999,20000),(1001,1000)]{
            let k=Kernel::new(num,den).unwrap();
            let rate=num as f64/den as f64;
            for j in 0..TAPS-1{assert!((k.rows[PHASES][j+1]-k.rows[0][j]).abs()<2e-14);}
            for rem in [0,1,den/7,den/3,den/2,den*7/8,den-1]{
                let(p,u)=k.phase(rem,den);
                let h:Vec<_>=(0..TAPS).map(|j|(1.-u)*k.rows[p][j]+u*k.rows[p+1][j]).collect();
                assert!((h.iter().sum::<f64>()-1.).abs()<2e-14);
                let response=|f:f64|{
                    let mut re=0.;let mut im=0.;
                    for(j,&v)in h.iter().enumerate(){
                        let a=std::f64::consts::TAU*f*(j as f64-RADIUS as f64-rem as f64/den as f64);
                        re+=v*a.cos();im+=v*a.sin();
                    }
                    (re.hypot(im),im.atan2(re))
                };
                for j in 0..=128{
                    let f=(20000./SR as f64)/rate.max(1.)*j as f64/128.;
                    let (mag,phase)=response(f);
                    assert!((20.*mag.log10()).abs()<0.001 && phase.abs()<2e-5,"{num}/{den}, rem={rem}, f={f}, mag={mag}, phase={phase}");
                }
                // Real input frequencies that would fold above the output
                // Nyquist in a faster-rate derivative, not just lowpass DC.
                if rate>1. {
                    for j in 0..=32{
                        let f=0.5/rate+(0.5-0.5/rate)*j as f64/32.;
                        assert!(20.*response(f).0.log10() < -80.);
                    }
                }
                for j in 0..=32{
                    let lo=23900./SR as f64/rate.max(1.);
                    assert!(20.*response(lo+(0.5-lo)*j as f64/32.).0.log10() < -80.);
                }
            }
        }
    }
    #[test]
    fn plan_refuses_no_drift_extrapolation_missing_actual_support_and_incomplete_stream(){
        let m=measurement(20001,20000);
        assert!(Plan::new(&measurement(1,1),A..A+20).is_err());
        assert!(Plan::new(&measurement(1002,1000),A..A+20).is_err());
        assert!(Plan::new(&m,A-1..A+1).is_err());
        assert!(Plan::new(&m,LAST..LAST+2).is_err());
        let mut left=m.clone();left["anchor_candidate_sample"]=json!(0);left["candidate_anchor_span"][0]=json!(0);
        assert!(Plan::new(&left,A..A+1).unwrap_err().contains("left filter neighbors"));
        let mut right=m.clone();right["candidate_source"]["sample_frames"]=json!(C+RADIUS as u64);
        assert!(Plan::new(&right,A..A+1).unwrap_err().contains("right filter neighbors"));
        let p=Plan::new(&m,A..A+100).unwrap();let k=Kernel::new(20001,20000).unwrap();
        let mut f=Filter::new(&p,&k).unwrap();assert!(f.finish().is_err());
        assert!(f.push(p.source.start+1,1.,|_|Ok(())).is_err());
        assert!(f.push(p.source.start,f64::NAN,|_|Ok(())).is_err());
    }
}
