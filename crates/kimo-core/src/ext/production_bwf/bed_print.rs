//! Explicit nonpersistent native mono ISO-to-speaker matrices, evaluated once per
//! record sample across three simultaneous bed prints. No automatic down/upmix.
use super::*;
use crate::ext::verified_project_package as publish;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
#[path = "bed_envelope.rs"]
mod envelope;
#[path = "bed_adm.rs"]
mod adm;
pub(super) fn adm_import_command() -> Command { adm::import_command() }
pub(super) fn adm_command() -> Command { adm::command() }
#[path = "bed_qc.rs"]
mod qc;
pub(super) fn qc_command() -> Command {
    qc::command()
}
pub(super) fn reel_command() -> Command {
    qc::reel_command()
}

const LAYOUTS: [(&str, &[&str], u32); 3] = [
    ("stereo", &["FL", "FR"], 0x3),
    ("surround51", &["FL", "FR", "FC", "LFE", "SL", "SR"], 0x60f),
    (
        "surround71",
        &["FL", "FR", "FC", "LFE", "BL", "BR", "SL", "SR"],
        0x63f,
    ),
];
pub(super) fn localization_command() -> Command { qc::localization_command() }

pub(super) fn cinema_command()->Command{qc::cinema_command()}
pub(super) fn shared_master_command()->Command{qc::shared_master_command()}
const WIDTH: usize = 16; // 2 + 6 + 8
const RATE: u64 = 48000;
const MAX_COUNT: u64 = 120 * RATE;
const MAX_WORDS: u64 = 320_000_000;
type Gains = BTreeMap<String, f64>;
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Route {
    track_id: String,
    stereo: Gains,
    surround51: Gains,
    surround71: Gains,
}
impl Route {
    fn gains(&self) -> Result<[f64; WIDTH], String> {
        let mut out = [0.; WIDTH];
        let mut i = 0;
        for ((layout, names, _), g) in
            LAYOUTS
                .iter()
                .zip([&self.stereo, &self.surround51, &self.surround71])
        {
            if g.len() != names.len() {
                return Err(format!(
                    "{layout} requires every named speaker exactly once, including explicit silent (0) assignments"
                ));
            }
            for &name in *names {
                let a = *g
                    .get(name)
                    .ok_or_else(|| format!("missing explicit {layout} gain for {name}"))?;
                if !a.is_finite() || a.abs() > 16. {
                    return Err(
                        "speaker gains must be finite signed linear coefficients in [-16,16]"
                            .into(),
                    );
                }
                out[i] = a;
                i += 1;
            }
        }
        Ok(out)
    }
}
#[derive(Deserialize, Serialize, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum Encoding {
    Pcm24,
    Float32,
}
impl Encoding {
    fn width(self) -> usize {
        match self {
            Self::Pcm24 => 3,
            Self::Float32 => 4,
        }
    }
}
/// A full 48 kHz BWF day exceeds the ordinary numeric argument envelope.
/// Preserve the exact integer via strict decimal text on that transport;
/// never cast a float or accept signs, exponents, or whitespace.
fn clock_sample<'de, D: serde::Deserializer<'de>>(d: D) -> Result<u64, D::Error> {
    let v = Value::deserialize(d)?;
    let n = v.as_u64().or_else(|| {
        let s = v.as_str()?;
        if s.is_empty() || s.len() > 10 || !s.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        s.parse::<u64>().ok()
    });
    n.filter(|n| *n <= 86400 * RATE).ok_or_else(|| {
        serde::de::Error::custom("bed clock must be an exact native 48k sample count in one day")
    })
}
#[derive(Clone, Copy, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum EnvelopeMode {
    #[default]
    UnityOnly,
    NativeSampleV1,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    dest_dir: String,
    #[serde(deserialize_with = "clock_sample")]
    record_start_sample: u64,
    sample_frames: u64,
    #[serde(deserialize_with = "clock_sample")]
    record_zero_bwf_time_reference: u64,
    encoding: Encoding,
    #[serde(default)]
    clip_envelopes: EnvelopeMode,
    routes: Vec<Route>,
}
struct Media {
    pcm: native_pcm::MonoBedSource,
    original: PathBuf,
    clock: native_pcm::Clock,
}
struct Edit {
    asset: String,
    start: u64,
    end: u64,
    first: u64,
    step: u64,
    envelope: Option<envelope::Envelope>,
}
struct Lane {
    gains: [f64; WIDTH],
    edits: Vec<Edit>,
}
struct Plan {
    media: BTreeMap<String, Media>,
    lanes: Vec<Lane>,
    report: Vec<Value>,
}
fn exact(t: f64, r: u32) -> Result<u64, String> {
    native_pcm::samples(t, r).map_err(|e| e.to_string())
}
fn plan(p: &Project, req: &Request, end: u64) -> Result<Plan, String> {
    if p.master_speech_level != 0. || p.surround_mix.is_some() || p.tracks.iter().any(|t| t.solo) {
        return Err(
            "native bed requires no master processor, saved surround graph or active solo state"
                .into(),
        );
    }
    crate::media_pins::validate(p)?;
    native_pcm::validate_project(p)?;
    let mut media = BTreeMap::<String, Media>::new();
    let mut lanes = vec![];
    let mut report = vec![];
    let mut seen = BTreeSet::new();
    let mut source_bytes = 0u64;
    let mut tap_reads = 0u64;
    for route in &req.routes {
        crate::guard::check();
        let t = p
            .tracks
            .iter()
            .find(|t| t.id == route.track_id)
            .ok_or("bed route names unknown top-level track")?;
        if t.muted
            || t.clips.is_empty()
            || t.clips.len() > 64
            || p.editorial.multicams.values().any(|m| {
                m.track_id == t.id
                    || t.clips
                        .iter()
                        .any(|c| m.generated_ids.values().any(|v| v == &c.id))
            })
            || p.track_mix
                .get(&t.id)
                .is_some_and(|m| m.gain_db != 0. || m.pan != 0. || !m.effects.is_empty())
        {
            return Err("selected bed track must be unmuted, ordinary, with 1..64 native edits and neutral strip".into());
        }
        let gains = route.gains()?;
        let mut rows = vec![];
        let mut cuts = vec![];
        for c in &t.clips {
            let Source::Media { asset } = &c.source else {
                return Err("bed requires ordinary audio media, not nested clips".into());
            };
            let mut audio = c.audio.clone();
            let clock = audio
                .native_pcm_clock
                .take()
                .ok_or("bed requires set_native_pcm_clock on every selected source clip")?;
            let envelope = if req.clip_envelopes == EnvelopeMode::NativeSampleV1 {
                Some(envelope::Envelope::take(&mut audio)?)
            } else {
                None
            };
            if clock.channels != 1
                || clock.bits != 24
                || clock.float
                || c.parent.is_some()
                || !c.speed_blend.is_off()
                || crate::av_link::is_member(p, &c.id)
                || p.links.iter().any(|l| l.clip_id == c.id)
                || p.expr_scripts.iter().any(|e| e.clip_id == c.id)
                || serde_json::to_value(&audio).map_err(|e| e.to_string())?
                    != serde_json::to_value(Audio::default()).map_err(|e| e.to_string())?
                || !seen.insert(c.id.clone())
            {
                return Err("selected bed clips need unique straight pinned unity mono PCM24 edits without processing, mute, links, automation or split offsets".into());
            }
            let m = p.assets.get(asset).ok_or("missing native bed asset")?;
            if let Some(old) = media.get(asset) {
                if old.clock != clock {
                    return Err("conflicting native bed source certificates".into());
                }
            } else {
                source_bytes = source_bytes
                    .checked_add(clock.bytes)
                    .filter(|n| *n <= 192 << 20)
                    .ok_or("bed aggregate source byte cap is 192 MiB")?;
                let original = PathBuf::from(p.resolve(&m.path));
                let pcm = native_pcm::MonoBedSource::load(&original, &clock)?;
                media.insert(
                    asset.clone(),
                    Media {
                        original,
                        pcm,
                        clock: clock.clone(),
                    },
                );
            }
            let start = exact(c.start, 48000)?;
            let count = exact(c.duration, 48000)?;
            let clip_end = start
                .checked_add(count)
                .ok_or("bed record extent overflow")?;
            let native = exact(c.in_point, clock.rate)?;
            let step = u64::from(clock.rate) / RATE;
            let lo = start.max(req.record_start_sample);
            let hi = clip_end.min(end);
            let window = if lo < hi {
                let first = native + (lo - start) * step;
                let (support_first, support_end) =
                    native_pcm::MonoBedSource::support(&clock, first, hi - lo)?;
                tap_reads = tap_reads
                    .checked_add((hi - lo) * if step == 2 { 257 } else { 1 })
                    .filter(|n| *n <= MAX_WORDS)
                    .ok_or("bed aggregate source FIR/read budget exceeded")?;
                Some(
                    json!({"record_start_sample":lo,"record_end_exclusive":hi,"source_first_center":first,
                    "source_support_start":support_first,"source_support_end_exclusive":support_end}),
                )
            } else {
                None
            };
            let mut row = json!({"clip_id":c.id,"asset_id":asset,"source_sha256":clock.sha256,"source_bytes":clock.bytes,"source_rate":clock.rate,
                "source_frames":clock.frames,"source_in_sample":native,"source_out_exclusive":native+count*step,
                "record_start_sample":start,"record_end_exclusive":clip_end,"evaluated":window});
            if let Some(e) = &envelope {
                row["clip_envelope"] = serde_json::to_value(e).map_err(|e| e.to_string())?;
            }
            rows.push(row);
            cuts.push(Edit {
                asset: asset.clone(),
                start,
                end: clip_end,
                first: native,
                step,
                envelope,
            });
        }
        cuts.sort_by_key(|c| c.start);
        if cuts.windows(2).any(|w| w[0].end > w[1].start) {
            return Err(
                "overlapping edits on a single ISO lane are ambiguous; separate or trim them"
                    .into(),
            );
        }
        rows.sort_by_key(|v| v["record_start_sample"].as_u64());
        report.push(json!({"track_id":t.id,"name":t.name,"routes":route,"edits":rows}));
        lanes.push(Lane { gains, edits: cuts });
    }
    Ok(Plan {
        media,
        lanes,
        report,
    })
}
fn header(
    names: &[&str],
    mask: u32,
    encoding: Encoding,
    count: u64,
    time: u64,
) -> Result<Vec<u8>, String> {
    let width = encoding.width();
    let n = names.len();
    let bytes = u32::try_from(count * n as u64 * width as u64)
        .map_err(|_| "RIFF data exceeds 32-bit size")?;
    let mut fmt = vec![];
    fmt.extend(0xfffeu16.to_le_bytes());
    fmt.extend((n as u16).to_le_bytes());
    fmt.extend((RATE as u32).to_le_bytes());
    fmt.extend((RATE as u32 * (n * width) as u32).to_le_bytes());
    fmt.extend(((n * width) as u16).to_le_bytes());
    fmt.extend(((width * 8) as u16).to_le_bytes());
    fmt.extend(22u16.to_le_bytes());
    fmt.extend(((width * 8) as u16).to_le_bytes());
    fmt.extend(mask.to_le_bytes());
    fmt.extend((if width == 3 { 1u32 } else { 3u32 }).to_le_bytes());
    fmt.extend([0, 0, 16, 0, 128, 0, 0, 170, 0, 56, 155, 113]);
    let mut bext = vec![0u8; 602];
    let desc = b"Kimo discrete production sound bed";
    bext[..desc.len()].copy_from_slice(desc);
    bext[256..260].copy_from_slice(b"Kimo");
    bext[338..346].copy_from_slice(&time.to_le_bytes());
    let mut h = b"RIFF\0\0\0\0WAVE".to_vec();
    chunk(&mut h, b"fmt ", &fmt)?;
    chunk(&mut h, b"bext", &bext)?;
    if width == 4 {
        chunk(&mut h, b"fact", &(count as u32).to_le_bytes())?;
    }
    h.extend(b"data");
    h.extend(bytes.to_le_bytes());
    let riff = (h.len() as u32 - 8)
        .checked_add(bytes)
        .ok_or("RIFF size overflow")?;
    h[4..8].copy_from_slice(&riff.to_le_bytes());
    Ok(h)
}
struct Writer {
    f: File,
    header: Vec<u8>,
    hash: Sha256,
    peaks: Vec<f64>,
    sample_over_unity: Vec<u64>,
    name: &'static str,
}
impl Writer {
    fn new(stage: &Path, idx: usize, req: &Request, time: u64) -> Result<Self, String> {
        let (name, spk, mask) = LAYOUTS[idx];
        let header = header(spk, mask, req.encoding, req.sample_frames, time)?;
        let mut f = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(stage.join(format!("{name}.wav")))
            .map_err(io)?;
        f.write_all(&header).map_err(io)?;
        Ok(Self {
            f,
            header,
            hash: Sha256::new(),
            peaks: vec![0.; spk.len()],
            sample_over_unity: vec![0; spk.len()],
            name,
        })
    }
    fn block(
        &mut self,
        block: &[[f64; WIDTH]],
        off: usize,
        format: Encoding,
        first: u64,
    ) -> Result<(), String> {
        let n = self.peaks.len();
        let mut out = Vec::with_capacity(block.len() * n * format.width());
        for (i, row) in block.iter().enumerate() {
            for ch in 0..n {
                let x = row[off + ch];
                let published = match format {
                    Encoding::Float32 => {
                        let v = x as f32;
                        if !v.is_finite() {
                            return Err("bed exceeds FLOAT32 range".into());
                        }
                        out.extend(v.to_le_bytes());
                        v as f64
                    }
                    Encoding::Pcm24 => {
                        // Refuse actual out-of-range signal rather than round an
                        // overloaded sample onto a rail or silently clamp it.
                        if !(-1.0..=8388607. / 8388608.).contains(&x) {
                            return Err(format!(
                                "PCM24 overload at {} channel {} record sample {}; no package published",
                                self.name,
                                ch,
                                first + i as u64
                            ));
                        }
                        let v = (x * 8388608.).round() as i32;
                        out.extend(&v.to_le_bytes()[..3]);
                        v as f64 / 8388608.
                    }
                };
                self.peaks[ch] = self.peaks[ch].max(published.abs());
                if published.abs() > 1. {
                    self.sample_over_unity[ch] += 1;
                }
            }
        }
        self.hash.update(&out);
        self.f.write_all(&out).map_err(io)
    }
    fn finish(self, stage: &Path, req: &Request, idx: usize, time: u64) -> Result<Value, String> {
        self.f.sync_all().map_err(io)?;
        drop(self.f);
        let name = format!("{}.wav", self.name);
        let path = stage.join(&name);
        let mut whole = Sha256::new();
        let mut data = Sha256::new();
        let (mut f, before) = guarded_input(&path)?;
        let expected = req.sample_frames * self.peaks.len() as u64 * req.encoding.width() as u64;
        if before.0 != expected + self.header.len() as u64 {
            return Err("bed reopened file size differs from authored extent".into());
        }
        let mut header = vec![0; self.header.len()];
        f.read_exact(&mut header).map_err(io)?;
        if header != self.header {
            return Err("bed reopened BWF descriptor differs from intended layout, encoding or record clock".into());
        }
        whole.update(&header);
        let mut left = expected;
        let mut buf = [0; 65536];
        while left > 0 {
            crate::guard::check();
            let n = left.min(buf.len() as u64) as usize;
            f.read_exact(&mut buf[..n]).map_err(io)?;
            whole.update(&buf[..n]);
            data.update(&buf[..n]);
            left -= n as u64;
        }
        let actual = data.finish_hex();
        if actual != self.hash.finish_hex()
            || f.read(&mut [0]).map_err(io)? != 0
            || !unchanged(&f, &path, before)?
        {
            return Err("bed reopened audio differs from rendered sample bytes".into());
        }
        Ok(
            json!({"layout":self.name,"file":name,"speakers":LAYOUTS[idx].1,"channel_mask":LAYOUTS[idx].2,"sample_frames":req.sample_frames,"sample_rate":RATE,
            "bwf_time_reference":time,"encoding":req.encoding,"sample_absolute_peaks":self.peaks,"samples_over_unity":self.sample_over_unity,
            "file_bytes":before.0,"file_sha256":whole.finish_hex(),"header_sha256":sha256_hex(&header),"data_sha256":actual,"data_bytes":expected}),
        )
    }
}
fn run(s: &mut Session, args: &Value) -> Result<Value, String> {
    let mut req: Request = serde_json::from_value(args.clone())
        .map_err(|e| format!("invalid production bed request: {e}"))?;
    if !(1..=MAX_COUNT).contains(&req.sample_frames)
        || !(1..=16).contains(&req.routes.len())
        || req.sample_frames * WIDTH as u64 > crate::guard::effective_limits().max_samples
    {
        return Err("bed requires 1..16 routes and 1..5760000 record samples, within the aggregate session sample budget".into());
    }
    let end = req
        .record_start_sample
        .checked_add(req.sample_frames)
        .filter(|v| *v <= 86400 * RATE)
        .ok_or("bed record range outside one day")?;
    let time = req
        .record_zero_bwf_time_reference
        .checked_add(req.record_start_sample)
        .filter(|v| {
            v.checked_add(req.sample_frames)
                .is_some_and(|end| end <= 86400 * RATE)
        })
        .ok_or("BWF time reference or print crosses record day")?;
    req.routes.sort_by(|a, b| a.track_id.cmp(&b.track_id));
    if req
        .routes
        .windows(2)
        .any(|w| w[0].track_id == w[1].track_id)
    {
        return Err("duplicate bed track route".into());
    }
    let dst = publish::destination(&req.dest_dir)?;
    let parent = dst.parent().ok_or("missing bed destination parent")?;
    let plan = plan(&s.project, &req, end)?;
    let mut stage = Stage::new(parent)?;
    let mut writers = (0..3)
        .map(|i| Writer::new(&stage.0, i, &req, time))
        .collect::<Result<Vec<_>, _>>()?;
    let block_frames = 2048usize.min(req.sample_frames as usize);
    crate::audio::reserve_audio(block_frames * (WIDTH * 8 + 8 * 4)).map_err(|e| e.to_string())?;
    let mut buf = vec![[0.; WIDTH]; block_frames];
    let mut start = req.record_start_sample;
    while start < end {
        crate::guard::check();
        let stop = (start + block_frames as u64).min(end);
        let block = &mut buf[..(stop - start) as usize];
        block.fill([0.; WIDTH]);
        // Full source FIR is evaluated exactly once per track-sample. Every
        // destination consumes the same scalar and exact record phase.
        for lane in &plan.lanes {
            for cut in &lane.edits {
                let lo = start.max(cut.start);
                let hi = stop.min(cut.end);
                if lo >= hi {
                    continue;
                }
                let src = &plan.media[&cut.asset].pcm;
                for frame in lo..hi {
                    if frame % 256 == 0 {
                        crate::guard::check();
                    }
                    let local = frame - cut.start;
                    let mut x = src.sample(cut.first + local * cut.step);
                    if let Some(e) = &cut.envelope {
                        x *= e.gain(local, cut.end - cut.start);
                    }
                    let dest = &mut block[(frame - start) as usize];
                    for (y, g) in dest.iter_mut().zip(lane.gains) {
                        *y += x * g;
                    }
                }
            }
        }
        let mut off = 0;
        for (i, writer) in writers.iter_mut().enumerate() {
            writer.block(block, off, req.encoding, start)?;
            off += LAYOUTS[i].1.len();
        }
        start = stop;
    }
    let mut outs = vec![];
    for (i, w) in writers.into_iter().enumerate() {
        outs.push(w.finish(&stage.0, &req, i, time)?)
    }
    let mut manifest = json!({"schema":"kimo.native-production-bed.1","record_start_sample":req.record_start_sample,"record_end_exclusive":end,"sample_frames":req.sample_frames,
        "record_zero_bwf_time_reference":req.record_zero_bwf_time_reference,"bwf_time_reference":time,"rate":RATE,"encoding":req.encoding,"tracks":plan.report,"outputs":outs,
        "policy":"Explicit signed linear matrices by speaker; canonical track-id order f64 sum, no normalization or limiting; 48k unity / 96k centered Kaiser257 full physical handles.",
        "pcm24_rounding":"nearest, ties away from zero, no dither; outside [-1,8388607/8388608] refuses","routing_inferred":false,"atmos":false,"loudness_certified":false});
    if req.clip_envelopes == EnvelopeMode::NativeSampleV1 {
        manifest["schema"] = json!("kimo.native-production-bed.2");
        manifest["clip_envelopes"] = json!("native_sample_v1");
        manifest["envelope_policy"] = json!(
            "Authored clip-local integer 48k volume and fades; linear/hold keys, linear/equal_power/smooth edges, exact retained offsets. Native mono scalar times f64 envelope before explicit speaker gain; separate ISO lanes may overlap, no inferred correlation or loudness."
        );
    }
    let mh = write_exact(
        &stage.0.join("manifest.json"),
        &serde_json::to_vec_pretty(&manifest).map_err(|e| e.to_string())?,
    )?;
    for m in plan.media.values() {
        copy_hash(&m.original, None, &m.clock.sha256, Some(m.clock.bytes))?;
    }
    publish::sync_dir(&stage.0)?;
    crate::guard::check();
    publish::publish(&stage.0, &dst)?;
    stage.1 = true;
    Ok(crate::buildinfo::stamp(
        json!({"directory":dst,"manifest":dst.join("manifest.json"),"manifest_sha256":mh,"sample_frames":req.sample_frames,
        "bwf_time_reference":time,"track_count":req.routes.len(),"outputs":outs,"project_changed":false,"source_reverified":true}),
    ))
}
pub(super) fn command() -> Command {
    let mut route = json!({"type":"object","additionalProperties":false,"required":["track_id","stereo","surround51","surround71"],"properties":{"track_id":{"type":"string","minLength":1}}});
    for (name, speakers, _) in LAYOUTS {
        let properties = speakers
            .iter()
            .map(|s| {
                (
                    s.to_string(),
                    json!({"type":"number","minimum":-16,"maximum":16}),
                )
            })
            .collect::<serde_json::Map<_, _>>();
        route["properties"][name] = json!({"type":"object","additionalProperties":false,"required":speakers,"properties":properties});
    }
    let clock = json!({"oneOf":[{"type":"integer","minimum":0,"maximum":4147200000u64},{"type":"string","pattern":"^[0-9]{1,10}$"}],"description":"exact 48k sample count in one day; use decimal text when above the session numeric ceiling"});
    let mut schema = obj(
        vec![
            ("dest_dir", s("new absolute bed package directory")),
            ("record_start_sample", clock.clone()),
            (
                "sample_frames",
                json!({"type":"integer","minimum":1,"maximum":MAX_COUNT}),
            ),
            ("record_zero_bwf_time_reference", clock),
            ("encoding", json!({"enum":["pcm24","float32"]})),
            (
                "clip_envelopes",
                json!({"enum":["unity_only","native_sample_v1"],"default":"unity_only","description":"Opt-in exact 48k sample-local 0..4 clip gain, linear/hold keys and independent edge fades; complementary handoff across distinct ISO lanes. No split audio offsets, typed overlap laws, pan or other automation."}),
            ),
            (
                "routes",
                json!({"type":"array","minItems":1,"maxItems":16,"items":route}),
            ),
        ],
        &[
            "dest_dir",
            "record_start_sample",
            "sample_frames",
            "record_zero_bwf_time_reference",
            "encoding",
            "routes",
        ],
    );
    schema["additionalProperties"] = json!(false);
    Command {
        name: "export_native_sound_bed_package",
        description: "Print verified stereo, 5.1(side) and 7.1 speaker beds directly from certified mono production sound edits. Explicit per-track signed linear gains for every named speaker, same exact 48 kHz record range and BWF time reference. Straight native PCM24 inputs at 48/96 kHz; real centered FIR handles, no stereo downmix coefficient. Optional native_sample_v1 evaluates authored exact sample-volume keys and independent fades before speaker routing; default unity-only unchanged. FLOAT32 or overload-refusing PCM24, sample peaks not true peak or loudness certification. Reopened layout, bytes and full source SHA before atomic create-only publication. No inferred routing, normalization, Atmos, project mutation or existing mix graph changes.",
        schema,
        mutates: false,
        run,
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn masks_and_float_fact_are_real_descriptors() {
        for (_, speakers, mask) in LAYOUTS {
            let h = header(speakers, mask, Encoding::Float32, 123, 791337).unwrap();
            assert_eq!(&h[12..16], b"fmt ");
            assert_eq!(u32::from_le_bytes(h[40..44].try_into().unwrap()), mask);
            assert_eq!(
                u16::from_le_bytes(h[22..24].try_into().unwrap()) as usize,
                speakers.len()
            );
            assert_eq!(&h[h.len() - 20..h.len() - 16], b"fact");
            assert_eq!(&h[h.len() - 12..h.len() - 8], &123u32.to_le_bytes());
            assert_eq!(&h[68 + 338..68 + 346], &791337u64.to_le_bytes());
        }
    }
}
