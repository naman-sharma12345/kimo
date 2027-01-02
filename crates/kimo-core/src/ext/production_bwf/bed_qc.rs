//! Independent read-only QC of the three actual native speaker deliverables.
//! The reviewed manifest is a content binding, not a source-replay or
//! authenticity claim. Actual RIFF semantics, words and peaks are checked.
use super::*;
use crate::audio::delivery_meter::PHASE;
use std::collections::BTreeSet;
#[path = "bed_reel.rs"]
mod reel;
pub(super) fn reel_command() -> Command {
    reel::command()
}

pub(super) fn localization_command() -> Command { reel::localization_command() }

pub(super) fn cinema_command()->Command{reel::cinema_command()}
pub(super) fn shared_master_command()->Command{reel::shared_master_command()}
const DAY: u64 = 86400 * RATE;
const N: usize = 8;
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Output {
    layout: String,
    file: String,
    speakers: Vec<String>,
    channel_mask: u32,
    sample_frames: u64,
    sample_rate: u64,
    bwf_time_reference: u64,
    encoding: Encoding,
    sample_absolute_peaks: Vec<f64>,
    samples_over_unity: Vec<u64>,
    file_bytes: u64,
    file_sha256: String,
    header_sha256: String,
    data_sha256: String,
    data_bytes: u64,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    schema: String,
    record_start_sample: u64,
    record_end_exclusive: u64,
    sample_frames: u64,
    record_zero_bwf_time_reference: u64,
    bwf_time_reference: u64,
    rate: u64,
    encoding: Encoding,
    tracks: Vec<Value>,
    outputs: Vec<Output>,
    policy: String,
    pcm24_rounding: String,
    routing_inferred: bool,
    atmos: bool,
    loudness_certified: bool,
    #[serde(default)]
    clip_envelopes: Option<String>,
    #[serde(default)]
    envelope_policy: Option<String>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Rule {
    layout: String,
    #[serde(default)]
    max_true_peak_dbtp: Option<f64>,
    #[serde(default)]
    required_silent: Vec<String>,
    #[serde(default)]
    required_signal: Vec<String>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    directory: String,
    expected_manifest_sha256: String,
    #[serde(default)]
    requirements: Vec<Rule>,
}
fn digest(s: &str) -> bool {
    s.len() == 64
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}
fn directory(raw: &str) -> Result<PathBuf, String> {
    if raw.len() > 4096 || raw.contains('\0') || !Path::new(raw).is_absolute() {
        return Err("explicit absolute native bed directory path required".into());
    }
    let p = Path::new(raw);
    let m = fs::symlink_metadata(p).map_err(io)?;
    if !m.is_dir() || m.file_type().is_symlink() {
        return Err("native bed QC requires a real nonsymlink directory".into());
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if m.file_attributes() & 0x400 != 0 {
            return Err("native bed QC refuses reparse directory".into());
        }
    }
    p.canonicalize().map_err(io)
}
fn validate(m: &Manifest) -> Result<(), String> {
    if !(m.schema == "kimo.native-production-bed.1"
        && m.clip_envelopes.is_none()
        && m.envelope_policy.is_none()
        || m.schema == "kimo.native-production-bed.2"
            && m.clip_envelopes.as_deref() == Some("native_sample_v1")
            && m.envelope_policy.as_ref().is_some_and(|x| !x.is_empty()))
        || m.rate != RATE
        || m.routing_inferred
        || m.atmos
        || m.loudness_certified
        || m.policy.is_empty()
        || m.pcm24_rounding.is_empty()
        || !(1..=16).contains(&m.tracks.len())
        || !(1..=MAX_COUNT).contains(&m.sample_frames)
        || m.record_start_sample.checked_add(m.sample_frames) != Some(m.record_end_exclusive)
        || m.record_end_exclusive > DAY
        || m.record_zero_bwf_time_reference
            .checked_add(m.record_start_sample)
            != Some(m.bwf_time_reference)
        || m.bwf_time_reference
            .checked_add(m.sample_frames)
            .is_none_or(|n| n > DAY)
        || m.outputs.len() != 3
        || m.sample_frames * WIDTH as u64 > crate::guard::effective_limits().max_samples
    {
        return Err(
            "unsupported, contradictory or oversized reviewed native bed manifest/record clock"
                .into(),
        );
    }
    for (o, (layout, names, mask)) in m.outputs.iter().zip(LAYOUTS) {
        let n = names.len();
        let width = o.encoding.width();
        if o.layout != layout
            || o.file != format!("{layout}.wav")
            || !o
                .speakers
                .iter()
                .map(String::as_str)
                .eq(names.iter().copied())
            || o.channel_mask != mask
            || o.sample_frames != m.sample_frames
            || o.sample_rate != RATE
            || o.bwf_time_reference != m.bwf_time_reference
            || o.encoding != m.encoding
            || o.data_bytes != m.sample_frames * n as u64 * width as u64
            || o.file_bytes != o.data_bytes + if width == 3 { 678 } else { 690 }
            || !digest(&o.file_sha256)
            || !digest(&o.header_sha256)
            || !digest(&o.data_sha256)
            || o.sample_absolute_peaks.len() != n
            || o.sample_absolute_peaks
                .iter()
                .any(|v| !v.is_finite() || *v < 0.)
            || o.samples_over_unity.len() != n
            || o.samples_over_unity.iter().any(|v| *v > m.sample_frames)
        {
            return Err("bed output manifest contradicts canonical member/layout/speaker order, declared native sample extent or identity".into());
        }
    }
    Ok(())
}
fn rules(req: &Request) -> Result<BTreeMap<&str, &Rule>, String> {
    validate_rules(&req.requirements)
}
fn validate_rules(requirements: &[Rule]) -> Result<BTreeMap<&str, &Rule>, String> {
    let mut out = BTreeMap::new();
    for r in requirements {
        let (_, names, _) = LAYOUTS
            .iter()
            .find(|(layout, _, _)| *layout == r.layout)
            .ok_or("QC requirement names unknown bed layout")?;
        if out.insert(r.layout.as_str(), r).is_some()
            || r.max_true_peak_dbtp
                .is_some_and(|x| !x.is_finite() || !(-120. ..=24.).contains(&x))
            || r.max_true_peak_dbtp.is_none()
                && r.required_signal.is_empty()
                && r.required_silent.is_empty()
        {
            return Err("duplicate, invalid or empty QC layout requirement".into());
        }
        let mut seen = BTreeSet::new();
        for s in r.required_signal.iter().chain(&r.required_silent) {
            if !names.contains(&s.as_str()) || !seen.insert(s) {
                return Err("QC speaker must be a distinct exact named speaker for its declared layout; conflicting signal/silence requirement".into());
            }
        }
    }
    Ok(out)
}
fn u16(b: &[u8]) -> u16 {
    u16::from_le_bytes(b[..2].try_into().unwrap())
}
fn u32(b: &[u8]) -> u32 {
    u32::from_le_bytes(b[..4].try_into().unwrap())
}
fn u64(b: &[u8]) -> u64 {
    u64::from_le_bytes(b[..8].try_into().unwrap())
}
/// Independently parse the actual generated RIFF chunks, rather than using
/// bed_print's writer to manufacture a matching descriptor for comparison.
fn header(h: &[u8], o: &Output) -> Result<(), String> {
    let width = o.encoding.width();
    let nc = o.speakers.len();
    if h.len() != if width == 3 { 678 } else { 690 } {
        return Err("native bed actual header size".into());
    }
    if &h[..4] != b"RIFF"
        || u32(&h[4..]) as u64 + 8 != o.file_bytes
        || &h[8..12] != b"WAVE"
        || &h[12..16] != b"fmt "
        || u32(&h[16..]) != 40
    {
        return Err("native bed actual size/RIFF/fmt structure disagrees".into());
    }
    let f = &h[20..60];
    let guid = [
        if width == 3 { 1 } else { 3 },
        0,
        0,
        0,
        0,
        0,
        16,
        0,
        128,
        0,
        0,
        170,
        0,
        56,
        155,
        113,
    ];
    if u16(f) != 0xfffe
        || u16(&f[2..]) as usize != nc
        || u32(&f[4..]) as u64 != RATE
        || u32(&f[8..]) as u64 != RATE * nc as u64 * width as u64
        || u16(&f[12..]) as usize != nc * width
        || u16(&f[14..]) as usize != 8 * width
        || u16(&f[16..]) != 22
        || u16(&f[18..]) as usize != 8 * width
        || u32(&f[20..]) != o.channel_mask
        || f[24..40] != guid
    {
        return Err(
            "native bed actual WAVEFORMATEXTENSIBLE encoding/channel mask or alignment differs"
                .into(),
        );
    }
    if &h[60..64] != b"bext"
        || u32(&h[64..]) != 602
        || u16(&h[68 + 346..]) != 0
        || u64(&h[68 + 338..]) != o.bwf_time_reference
    {
        return Err("native bed actual BWF version or sample time reference differs".into());
    }
    let mut at = 670;
    if width == 4 {
        if &h[at..at + 4] != b"fact"
            || u32(&h[at + 4..]) != 4
            || u32(&h[at + 8..]) as u64 != o.sample_frames
        {
            return Err("native bed actual FLOAT32 fact sample count differs".into());
        }
        at += 12;
    }
    if &h[at..at + 4] != b"data" || u32(&h[at + 4..]) as u64 != o.data_bytes || at + 8 != h.len() {
        return Err("native bed actual data chunk has wrong sample extent".into());
    }
    Ok(())
}
#[derive(Default)]
struct Meter {
    n: u64,
    mean: [f64; N],
    m2: [f64; N],
    cov: [[f64; N]; N],
    peak: [f64; N],
    true_peak: [f64; N],
    zero: [u64; N],
    over: [u64; N],
    rails: [u64; N],
    ring: [[f64; 24]; N],
    pos: usize,
}
impl Meter {
    fn reconstruction(&mut self, nc: usize, x: &[f64; N]) {
        self.pos = (self.pos + 11) % 12;
        for ch in 0..nc {
            let a = &mut self.ring[ch];
            a[self.pos] = x[ch];
            a[self.pos + 12] = x[ch];
            let h = &a[self.pos..self.pos + 12];
            let mut max = x[ch].abs();
            for phase in PHASE {
                let y = h.iter().zip(phase).map(|(v, k)| v * k as f64).sum::<f64>() / 8192.;
                max = max.max(y.abs());
            }
            self.true_peak[ch] = self.true_peak[ch].max(max);
        }
    }
    fn push(&mut self, nc: usize, x: [f64; N], rails: [bool; N]) -> Result<(), String> {
        if x[..nc].iter().any(|v| !v.is_finite()) {
            return Err("nonfinite actual native bed FLOAT32 word".into());
        }
        self.n += 1;
        let delta: [f64; N] = std::array::from_fn(|i| x[i] - self.mean[i]);
        for ch in 0..nc {
            self.mean[ch] += delta[ch] / self.n as f64;
            self.m2[ch] += delta[ch] * (x[ch] - self.mean[ch]);
            self.peak[ch] = self.peak[ch].max(x[ch].abs());
            self.zero[ch] += u64::from(x[ch] == 0.);
            self.over[ch] += u64::from(x[ch].abs() > 1.);
            self.rails[ch] += u64::from(rails[ch]);
        }
        for i in 0..nc {
            for j in i + 1..nc {
                self.cov[i][j] += delta[i] * (x[j] - self.mean[j]);
            }
        }
        self.reconstruction(nc, &x);
        Ok(())
    }
    fn tail(&mut self, nc: usize) {
        for _ in 0..11 {
            self.reconstruction(nc, &[0.; N]);
        }
    }
    fn rho(&self, i: usize, j: usize) -> Option<f64> {
        if self.m2[i] <= 0. || self.m2[j] <= 0. {
            return None;
        }
        let x = self.cov[i][j] / (self.m2[i] * self.m2[j]).sqrt();
        x.is_finite().then(|| x.clamp(-1., 1.))
    }
}
fn db(v: f64) -> Option<f64> {
    (v > 0.).then(|| 20. * v.log10())
}
fn words(f: Encoding, raw: &[u8], nc: usize) -> ([f64; N], [bool; N]) {
    let mut values = [0.; N];
    let mut rails = [false; N];
    for ch in 0..nc {
        match f {
            Encoding::Float32 => {
                let at = ch * 4;
                values[ch] = f32::from_le_bytes(raw[at..at + 4].try_into().unwrap()) as f64
            }
            Encoding::Pcm24 => {
                let at = ch * 3;
                let b = &raw[at..at + 3];
                let v =
                    i32::from_le_bytes([b[0], b[1], b[2], if b[2] & 128 != 0 { 255 } else { 0 }]);
                values[ch] = v as f64 / 8388608.;
                rails[ch] = v == 8388607 || v == -8388608;
            }
        }
    }
    (values, rails)
}
fn measure(path: &Path, o: &Output, rule: Option<&Rule>) -> Result<Value, String> {
    let (mut f, before) = guarded_input(path)?;
    if before.0 != o.file_bytes {
        return Err("native bed actual file size differs from manifest".into());
    }
    let hlen = (o.file_bytes - o.data_bytes) as usize;
    let mut h = vec![0; hlen];
    f.read_exact(&mut h).map_err(io)?;
    header(&h, o)?;
    if sha256_hex(&h) != o.header_sha256 {
        return Err("native bed actual header SHA256 differs".into());
    }
    let mut full = Sha256::new();
    full.update(&h);
    let mut data = Sha256::new();
    let nc = o.speakers.len();
    let align = nc * o.encoding.width();
    let mut meter = Meter::default();
    let block = 4096;
    crate::audio::reserve_audio(block * align).map_err(|e| e.to_string())?;
    let mut buf = vec![0; block * align];
    let mut left = o.sample_frames;
    while left > 0 {
        crate::guard::check();
        let n = left.min(block as u64) as usize;
        let buf = &mut buf[..n * align];
        f.read_exact(buf).map_err(io)?;
        full.update(buf);
        data.update(buf);
        for frame in buf.chunks_exact(align) {
            let (x, r) = words(o.encoding, frame, nc);
            meter.push(nc, x, r)?;
        }
        left -= n as u64;
    }
    if f.read(&mut [0]).map_err(io)? != 0
        || !unchanged(&f, path, before)?
        || full.finish_hex() != o.file_sha256
        || data.finish_hex() != o.data_sha256
    {
        return Err(
            "native bed actual full file/payload SHA256 or identity differs from reviewed manifest"
                .into(),
        );
    }
    if meter.n != o.sample_frames
        || meter.peak[..nc] != o.sample_absolute_peaks
        || meter.over[..nc] != o.samples_over_unity
    {
        return Err(
            "native bed actual sample peaks/over-unity counts contradict reviewed manifest".into(),
        );
    }
    summarize(meter, o, rule)
}
/// The full-program report is shared by cue QC and reopened reel QC.
/// The only FIR tail is applied after the actual final program word.
fn summarize(mut meter: Meter, o: &Output, rule: Option<&Rule>) -> Result<Value, String> {
    let nc = o.speakers.len();
    meter.tail(nc);
    let peak = meter.true_peak[..nc].iter().copied().fold(0., f64::max);
    if let Some(r) = rule {
        if r.max_true_peak_dbtp
            .is_some_and(|c| db(peak).is_some_and(|v| v > c))
        {
            return Err(format!(
                "{} actual estimated true peak exceeds requested ceiling",
                o.layout
            ));
        }
        for (i, s) in o.speakers.iter().enumerate() {
            if r.required_silent.contains(s) && meter.zero[i] != meter.n
                || r.required_signal.contains(s) && meter.zero[i] == meter.n
            {
                return Err(format!(
                    "{} {s} actual digital silence/signal requirement failed",
                    o.layout
                ));
            }
        }
    }
    let speakers=(0..nc).map(|i|{
        let rms=(meter.m2[i].max(0.)/meter.n as f64+meter.mean[i].powi(2)).sqrt();
        json!({"speaker":o.speakers[i],"digital_zero_samples":meter.zero[i],"digital_silence":meter.zero[i]==meter.n,
            "mean_dc_linear":meter.mean[i],"rms_linear":rms,"sample_peak_linear":meter.peak[i],"sample_peak_dbfs":db(meter.peak[i]),
            "estimated_true_peak_linear":meter.true_peak[i],"estimated_true_peak_dbtp":db(meter.true_peak[i]),"over_unity_samples":meter.over[i],
            "pcm24_rail_samples":(o.encoding==Encoding::Pcm24).then_some(meter.rails[i])})
    }).collect::<Vec<_>>();
    let mut pairs = vec![];
    for i in 0..nc {
        for j in i + 1..nc {
            pairs.push(json!({"first":o.speakers[i],"second":o.speakers[j],"centered_correlation":meter.rho(i,j)}));
        }
    }
    Ok(
        json!({"layout":o.layout,"file":o.file,"channel_mask":o.channel_mask,"encoding":o.encoding,"sample_rate":RATE,
        "sample_frames":o.sample_frames,"bwf_time_reference":o.bwf_time_reference,"file_bytes":o.file_bytes,"file_sha256":o.file_sha256,
        "header_sha256":o.header_sha256,"data_sha256":o.data_sha256,"data_bytes":o.data_bytes,
        "estimated_true_peak_linear":peak,"estimated_true_peak_dbtp":db(peak),"speakers":speakers,"pairs":pairs,"requested_checks_passed":true}),
    )
}
fn run(_s: &mut Session, a: &Value) -> Result<Value, String> {
    let req: Request = serde_json::from_value(a.clone())
        .map_err(|e| format!("invalid native bed QC request: {e}"))?;
    if !digest(&req.expected_manifest_sha256) {
        return Err("native bed QC requires reviewed complete lowercase manifest SHA256".into());
    }
    let rules = rules(&req)?;
    let root = directory(&req.directory)?;
    let manifest = root.join("manifest.json");
    let initial = stamp(&fs::symlink_metadata(&manifest).map_err(io)?)?;
    let bytes = read_metadata(&manifest, initial.0 as usize)?;
    if sha256_hex(&bytes) != req.expected_manifest_sha256 {
        return Err("native bed reviewed manifest SHA256 mismatch".into());
    }
    let m: Manifest = serde_json::from_slice(&bytes)
        .map_err(|e| format!("invalid reviewed native bed manifest: {e}"))?;
    validate(&m)?;
    let mut outputs = vec![];
    for o in &m.outputs {
        outputs.push(measure(
            &root.join(&o.file),
            o,
            rules.get(o.layout.as_str()).copied(),
        )?);
    }
    // The checked files could change while a later layout is scanned; rehash
    // every actual member and the manifest again, with guarded regular-file
    // reads. No stat-only cache or project/source replay enters this audit.
    for o in &m.outputs {
        copy_hash(
            &root.join(&o.file),
            None,
            &o.file_sha256,
            Some(o.file_bytes),
        )?;
    }
    copy_hash(
        &manifest,
        None,
        &req.expected_manifest_sha256,
        Some(initial.0),
    )?;
    if directory(&req.directory)? != root {
        return Err("native bed QC directory changed during inspection".into());
    }
    Ok(crate::buildinfo::stamp(
        json!({"directory":root,"manifest_sha256":req.expected_manifest_sha256,"manifest_schema":m.schema,
        "sample_rate":RATE,"sample_frames":m.sample_frames,"bwf_time_reference":m.bwf_time_reference,"outputs":outputs,
        "reviewed_bytes_reverified":true,"read_only":true,"source_project_replayed":false,"loudness_certified":false,
        "peak_profile":"ITU-R BS.1770 Annex 2 example 4x 12-tap-per-phase estimator plus sample peaks; physical analogue reconstruction not certified"}),
    ))
}
pub(super) fn command() -> Command {
    let rule = json!({"type":"object","additionalProperties":false,"required":["layout"],"properties":{
        "layout":{"enum":["stereo","surround51","surround71"]},"max_true_peak_dbtp":{"type":"number","minimum":-120,"maximum":24},
        "required_silent":{"type":"array","maxItems":8,"items":{"type":"string"}},"required_signal":{"type":"array","maxItems":8,"items":{"type":"string"}}}});
    let mut schema = obj(
        vec![
            (
                "directory",
                s("absolute existing verified native bed package directory"),
            ),
            (
                "expected_manifest_sha256",
                json!({"type":"string","pattern":"^[a-f0-9]{64}$"}),
            ),
            (
                "requirements",
                json!({"type":"array","maxItems":3,"items":rule}),
            ),
        ],
        &["directory", "expected_manifest_sha256"],
    );
    schema["additionalProperties"] = json!(false);
    Command {
        name: "inspect_native_sound_bed_package",
        description: "Independently verify and meter actual named stereo, 5.1(side) and 7.1 native bed deliverables against a reviewed manifest. Recheck complete file/header/sample SHA, actual extensible layout and exact BWF clock. Per-speaker RMS, DC, digital silence, rails/over-unity and centered named pair correlations; Annex-2 example 4x FIR peak estimate including LFE and zero-padded tail. Optional per-layout explicit peak and digital signal/silence gates. Read-only, no source replay, gain changes, inferred channel assignment or loudness certification.",
        schema,
        mutates: false,
        run,
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn independent_peak_and_undefined_constant_channel() {
        let mut m = Meter::default();
        let mut q = [0.; 8];
        for i in 0..24 {
            q[0] = if i % 2 == 0 { 0.5 } else { -0.5 };
            q[1] = -q[0];
            q[3] = 0.2;
            m.push(8, q, [false; 8]).unwrap();
        }
        m.tail(8);
        assert!((m.rho(0, 1).unwrap() + 1.).abs() < 1e-14);
        assert_eq!(m.rho(0, 3), None);
        assert_eq!(m.rho(0, 7), None);
        assert_eq!(m.peak[7], 0.);
        assert!(m.true_peak[3] >= 0.2);
        assert_eq!(m.zero[7], 24);
    }
}
