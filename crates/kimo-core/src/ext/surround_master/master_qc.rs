//! Read-only independent QC of the actual serialized native surround master.
//! No ffprobe duration estimates, decoder remap, source/path metadata guesses,
//! gain/limiting or synthesis. Hash every file byte as its samples are
//! measured, then independently reopen and rehash the current source.
use super::super::kit::*;
use crate::{
    audio::delivery_meter::{Contract, Measurements, Meter, Mode},
    deps::Sha256,
};
use std::{
    collections::BTreeSet,
    fs::{File, OpenOptions},
    io::Read,
    path::Path,
};
const DAY: u64 = 48_000 * 86_400;
const META_LIMIT: u64 = 16 * 1024 * 1024;
const BLOCK: usize = 4096;
const GUID_PCM: [u8; 16] = [1, 0, 0, 0, 0, 0, 16, 0, 128, 0, 0, 170, 0, 56, 155, 113];
const GUID_FLOAT: [u8; 16] = [3, 0, 0, 0, 0, 0, 16, 0, 128, 0, 0, 170, 0, 56, 155, 113];
fn err(e: std::io::Error) -> String {
    e.to_string()
}
fn u16le(b: &[u8]) -> u16 {
    u16::from_le_bytes(b[..2].try_into().unwrap())
}
fn u32le(b: &[u8]) -> u32 {
    u32::from_le_bytes(b[..4].try_into().unwrap())
}
fn u64le(b: &[u8]) -> u64 {
    u64::from_le_bytes(b[..8].try_into().unwrap())
}
fn regular(path: &Path) -> Result<(File, u64), String> {
    if !std::fs::metadata(path).map_err(err)?.is_file() {
        return Err("master QC source must be a regular local file".into());
    }
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NONBLOCK);
    }
    let f = options.open(path).map_err(err)?;
    let m = f.metadata().map_err(err)?;
    if !m.is_file() || !(12..=DAY * 24 + META_LIMIT).contains(&m.len()) {
        return Err(
            "master QC requires a regular WAVE bounded to one programme day plus header metadata"
                .into(),
        );
    }
    Ok((f, m.len()))
}
struct Scan {
    file: File,
    size: u64,
    pos: u64,
    hash: Sha256,
}
impl Scan {
    fn new(path: &Path) -> Result<Self, String> {
        let (file, size) = regular(path)?;
        Ok(Self {
            file,
            size,
            pos: 0,
            hash: Sha256::new(),
        })
    }
    fn read(&mut self, b: &mut [u8]) -> Result<(), String> {
        let pos = self
            .pos
            .checked_add(b.len() as u64)
            .filter(|p| *p <= self.size)
            .ok_or("truncated master QC WAVE")?;
        self.file.read_exact(b).map_err(err)?;
        self.pos = pos;
        self.hash.update(b);
        Ok(())
    }
    fn array<const N: usize>(&mut self) -> Result<[u8; N], String> {
        let mut b = [0; N];
        self.read(&mut b)?;
        Ok(b)
    }
    fn skip(&mut self, mut n: u64) -> Result<(), String> {
        let mut b = [0; 32768];
        while n > 0 {
            crate::guard::check();
            let k = n.min(b.len() as u64) as usize;
            self.read(&mut b[..k])?;
            n -= k as u64;
        }
        Ok(())
    }
    fn finish(mut self) -> Result<String, String> {
        if self.pos != self.size
            || self.file.metadata().map_err(err)?.len() != self.size
            || self.file.read(&mut [0]).map_err(err)? != 0
        {
            return Err("master QC source changed or was not read completely".into());
        }
        Ok(self.hash.finish_hex())
    }
}
#[derive(Clone, Copy)]
enum Format {
    Pcm24,
    Float32,
}
impl Format {
    fn parse(b: &[u8; 40]) -> Result<Self, String> {
        if u16le(b) != 0xfffe
            || u16le(&b[2..]) != 6
            || u32le(&b[4..]) != 48000
            || u16le(&b[16..]) != 22
            || u32le(&b[20..]) != 0x60f
        {
            return Err("master QC requires native 48 kHz WAVEFORMATEXTENSIBLE 5.1(side) declared speaker mask".into());
        }
        let (f, bits) = if b[24..] == GUID_PCM {
            (Self::Pcm24, 24)
        } else if b[24..] == GUID_FLOAT {
            (Self::Float32, 32)
        } else {
            return Err("master QC supports PCM24 or IEEE FLOAT32 subtype only".into());
        };
        if u16le(&b[14..]) != bits
            || u16le(&b[18..]) != bits
            || u16le(&b[12..]) != 6 * bits / 8
            || u32le(&b[8..]) != 48000 * u32::from(bits) * 6 / 8
        {
            return Err("master QC sample alignment, representation or byte rate mismatch".into());
        }
        Ok(f)
    }
    fn align(self) -> usize {
        match self {
            Self::Pcm24 => 18,
            Self::Float32 => 24,
        }
    }
    fn name(self) -> &'static str {
        match self {
            Self::Pcm24 => "pcm24",
            Self::Float32 => "float32",
        }
    }
    fn frame(self, raw: &[u8]) -> ([f64; 6], [bool; 6]) {
        match self {
            Self::Float32 => (
                std::array::from_fn(|k| {
                    f32::from_le_bytes(raw[k * 4..k * 4 + 4].try_into().unwrap()) as f64
                }),
                [false; 6],
            ),
            Self::Pcm24 => {
                let q: [i32; 6] = std::array::from_fn(|k| {
                    let w = &raw[k * 3..k * 3 + 3];
                    i32::from_le_bytes([w[0], w[1], w[2], if w[2] & 128 != 0 { 255 } else { 0 }])
                });
                (
                    q.map(|v| v as f64 / 8388608.),
                    q.map(|v| v == -8388608 || v == 8388607),
                )
            }
        }
    }
}
/// Centered covariance uses the stable Welford/Youngs-Cramer update, not
/// subtracting two huge DC-dominated moments. Constant and silent channels
/// have undefined centered correlation, not a fabricated zero/polarity.
#[derive(Default)]
struct Stats {
    n: u64,
    mean: [f64; 6],
    m2: [f64; 6],
    cov: [[f64; 6]; 6],
    peak: [f64; 6],
    zero: [u64; 6],
    rails: [u64; 6],
    over: [u64; 6],
}
impl Stats {
    fn push(&mut self, x: [f64; 6], rail: [bool; 6]) {
        self.n += 1;
        let d: [f64; 6] = std::array::from_fn(|i| x[i] - self.mean[i]);
        for i in 0..6 {
            self.mean[i] += d[i] / self.n as f64;
            self.m2[i] += d[i] * (x[i] - self.mean[i]);
            self.peak[i] = self.peak[i].max(x[i].abs());
            self.zero[i] += u64::from(x[i] == 0.);
            self.rails[i] += u64::from(rail[i]);
            self.over[i] += u64::from(x[i].abs() > 1.);
        }
        for i in 0..6 {
            for j in i + 1..6 {
                self.cov[i][j] += d[i] * (x[j] - self.mean[j]);
            }
        }
    }
    fn correlation(&self, i: usize, j: usize) -> Option<f64> {
        let (i, j) = (i.min(j), i.max(j));
        if i == j || self.m2[i] <= 0. || self.m2[j] <= 0. {
            return None;
        }
        let r = self.cov[i][j] / (self.m2[i] * self.m2[j]).sqrt();
        r.is_finite().then(|| r.clamp(-1., 1.))
    }
    fn speakers(&self, f: Format) -> Vec<Value> {
        (0..6).map(|i|{
            let rms=(self.m2[i].max(0.)/self.n as f64+self.mean[i].powi(2)).sqrt();
            json!({"speaker":super::NAMES[i],"digital_zero_samples":self.zero[i],"digital_silence":self.zero[i]==self.n,
                "mean_dc_linear":self.mean[i],"rms_linear":rms,"sample_peak_linear":self.peak[i],
                "over_unity_samples":self.over[i],"pcm24_rail_samples":if matches!(f,Format::Pcm24){Some(self.rails[i])}else{None}})
        }).collect()
    }
    fn pairs(&self) -> Vec<Value> {
        (0..6).flat_map(|i|(i+1..6).map(move|j|json!({"first":super::NAMES[i],"second":super::NAMES[j],"centered_correlation":self.correlation(i,j)}))).collect()
    }
}
struct Measured {
    frames: u64,
    format: Format,
    pcm_hash: String,
    stats: Stats,
    meter: Measurements,
}
fn measure_data(scan: &mut Scan, f: Format, bytes: u64) -> Result<Measured, String> {
    let align = f.align();
    if bytes == 0 || bytes % align as u64 != 0 || bytes / align as u64 > DAY {
        return Err("master QC invalid complete native PCM extent".into());
    }
    let frames = bytes / align as u64;
    let mut meter = Meter::new(frames)?;
    let mut stats = Stats::default();
    let mut hash = Sha256::new();
    crate::audio::reserve_audio(BLOCK * align + 4096).map_err(|e| e.to_string())?;
    let mut buf = vec![0; BLOCK * align];
    let mut left = frames;
    while left != 0 {
        crate::guard::check();
        let n = left.min(BLOCK as u64) as usize;
        let block = &mut buf[..n * align];
        scan.read(block)?;
        hash.update(block);
        for raw in block.chunks_exact(align) {
            let (x, rail) = f.frame(raw);
            meter.push(x)?;
            stats.push(x, rail);
        }
        left -= n as u64;
    }
    Ok(Measured {
        frames,
        format: f,
        pcm_hash: hash.finish_hex(),
        stats,
        meter: meter.finish()?,
    })
}
struct Master {
    rf64: bool,
    bytes: u64,
    hash: String,
    bext: Option<(u16, u64)>,
    measured: Measured,
}
fn inspect(path: &Path) -> Result<Master, String> {
    let mut s = Scan::new(path)?;
    let bytes = s.size;
    let h = s.array::<12>()?;
    if &h[8..] != b"WAVE" {
        return Err("master QC source is not actual WAVE".into());
    }
    let ds = match &h[..4] {
        b"RIFF" if u32le(&h[4..]) as u64 == bytes - 8 => None,
        b"RF64" if u32le(&h[4..]) == u32::MAX => {
            let d = s.array::<36>()?;
            if &d[..4] != b"ds64"
                || u32le(&d[4..]) != 28
                || u64le(&d[8..]) != bytes - 8
                || u32le(&d[32..]) != 0
            {
                return Err("master QC invalid or extended RF64 ds64".into());
            }
            Some((u64le(&d[16..]), u64le(&d[24..])))
        }
        _ => return Err("master QC requires size-consistent RIFF/WAVE or RF64".into()),
    };
    let mut format = None;
    let mut measured = None;
    let mut bext = None;
    let mut fact = None;
    let mut metadata = s.pos;
    for _ in 0..1024 {
        crate::guard::check();
        if s.pos == bytes {
            break;
        }
        let h = s.array::<8>()?;
        let n32 = u32le(&h[4..]);
        let n = match (&h[..4], ds) {
            (b"data", Some((n, _))) if n32 == u32::MAX => n,
            (b"data", Some(_)) => return Err("master QC RF64 data sentinel missing".into()),
            _ => n32 as u64,
        };
        let padded = n
            .checked_add(n & 1)
            .ok_or("master QC chunk length overflow")?;
        if padded > bytes - s.pos {
            return Err("master QC truncated WAVE chunk or pad".into());
        }
        metadata = metadata
            .checked_add(8 + if &h[..4] == b"data" { n & 1 } else { padded })
            .ok_or("master QC metadata overflow")?;
        if metadata > META_LIMIT {
            return Err("master QC excessive ancillary metadata".into());
        }
        match &h[..4] {
            b"fmt " if format.is_none() && n == 40 => {
                format = Some(Format::parse(&s.array::<40>()?)?)
            }
            b"data" if measured.is_none() => {
                let f = format.ok_or("master QC fmt must precede native data")?;
                if n == 0
                    || n % f.align() as u64 != 0
                    || ds.is_some_and(|(_, samples)| samples != n / f.align() as u64)
                {
                    return Err("master QC actual data extent disagrees with native sample count or RF64 ds64".into());
                }
                measured = Some(measure_data(&mut s, f, n)?);
            }
            b"bext" if bext.is_none() && n >= 602 => {
                let b = s.array::<602>()?;
                let version = u16le(&b[346..]);
                let reference = u64le(&b[338..]);
                if version > 2 || reference >= DAY {
                    return Err("master QC invalid BWF version/time reference".into());
                }
                bext = Some((version, reference));
                s.skip(n - 602)?;
            }
            b"fact" if fact.is_none() && n == 4 => fact = Some(u32le(&s.array::<4>()?) as u64),
            b"LIST" if n >= 4 => {
                if &s.array::<4>()? != b"INFO" {
                    return Err("master QC unsupported non-INFO LIST chunk".into());
                }
                s.skip(n - 4)?;
            }
            b"JUNK" | b"PAD " | b"iXML" | b"axml" | b"MD5 " => s.skip(n)?,
            _ => return Err("master QC malformed, duplicate, or unsupported WAVE chunk".into()),
        }
        if n & 1 == 1 {
            s.array::<1>()?;
        }
    }
    let m = measured.ok_or("master QC missing native PCM data")?;
    if matches!(m.format, Format::Float32) && fact.is_none() || fact.is_some_and(|n| n != m.frames)
    {
        return Err("master QC float fact missing or actual sample count mismatch".into());
    }
    let hash = s.finish()?;
    // Same-stat path replacements or mutations cannot masquerade as a
    // stable QC result. The second digest covers all bytes on re-open, not
    // just the media payload or metadata timestamps.
    let mut reread = Scan::new(path)?;
    if reread.size != bytes {
        return Err("master QC source changed before independent recheck".into());
    }
    reread.skip(bytes)?;
    if reread.finish()? != hash {
        return Err("master QC source changed before independent recheck".into());
    }
    Ok(Master {
        rf64: ds.is_some(),
        bytes,
        hash,
        bext,
        measured: m,
    })
}

#[derive(Default)]
struct Rules {
    hash: Option<String>,
    frames: Option<u64>,
    reference: Option<u64>,
    bwf: bool,
    required: Vec<usize>,
    dc: Option<f64>,
    no_over: bool,
    pairs: Vec<Pair>,
    delivery: Option<Contract>,
}
struct Pair {
    a: usize,
    b: usize,
    min: Option<f64>,
    max: Option<f64>,
}
fn speaker(v: &Value) -> Result<usize, String> {
    super::NAMES
        .iter()
        .position(|s| v.as_str() == Some(*s))
        .ok_or("master QC speaker must be FL FR FC LFE SL SR".into())
}
fn exact(v: Option<&Value>, key: &str, lo: u64, hi: u64) -> Result<Option<u64>, String> {
    v.map(|v| {
        v.as_u64()
            .or_else(|| {
                let s = v.as_str()?;
                if s.is_empty() || s.len() > 10 || !s.bytes().all(|b| b.is_ascii_digit()) {
                    return None;
                }
                s.parse().ok()
            })
            .filter(|n| (lo..=hi).contains(n))
            .ok_or_else(|| format!("master QC {key} must be an exact in-range sample count"))
    })
    .transpose()
}
fn finite(v: Option<&Value>, key: &str, lo: f64, hi: f64) -> Result<Option<f64>, String> {
    v.map(|v| {
        v.as_f64()
            .filter(|n| n.is_finite() && (lo..=hi).contains(n))
            .ok_or_else(|| format!("master QC {key} must be in {lo}..{hi}"))
    })
    .transpose()
}
fn boolean(v: Option<&Value>, key: &str) -> Result<bool, String> {
    v.map(|v| {
        v.as_bool()
            .ok_or_else(|| format!("master QC {key} must be boolean"))
    })
    .transpose()
    .map(|b| b.unwrap_or(false))
}
impl Rules {
    fn parse(a: &Value) -> Result<Self, String> {
        let o = a
            .as_object()
            .ok_or("master QC arguments must be an object")?;
        if o.keys().any(|k| {
            !matches!(
                k.as_str(),
                "path"
                    | "expected_sha256"
                    | "expected_sample_frames"
                    | "expected_time_reference_samples"
                    | "require_bwf"
                    | "required_signal_channels"
                    | "max_abs_dc"
                    | "no_over_unity"
                    | "pair_checks"
                    | "delivery"
            )
        }) {
            return Err("unknown master QC option".into());
        }
        let hash = a
            .get("expected_sha256")
            .map(|v| {
                v.as_str()
                    .filter(|s| {
                        s.len() == 64
                            && s.bytes()
                                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
                    })
                    .map(str::to_owned)
                    .ok_or("master QC expected_sha256 needs complete lowercase hex")
            })
            .transpose()?;
        let frames = exact(
            a.get("expected_sample_frames"),
            "expected_sample_frames",
            1,
            DAY,
        )?;
        let reference = exact(
            a.get("expected_time_reference_samples"),
            "expected_time_reference_samples",
            0,
            DAY - 1,
        )?;
        let bwf = boolean(a.get("require_bwf"), "require_bwf")?;
        let dc = finite(a.get("max_abs_dc"), "max_abs_dc", 0., 1.)?;
        let no_over = boolean(a.get("no_over_unity"), "no_over_unity")?;
        let mut required = Vec::new();
        if let Some(v) = a.get("required_signal_channels") {
            let rows = v
                .as_array()
                .filter(|q| !q.is_empty() && q.len() <= 6)
                .ok_or("master QC needs 1..6 required signal speakers")?;
            for v in rows {
                let i = speaker(v)?;
                if required.contains(&i) {
                    return Err("master QC duplicate required signal speaker".into());
                }
                required.push(i);
            }
        }
        let mut pairs = Vec::new();
        let mut seen = BTreeSet::new();
        if let Some(v) = a.get("pair_checks") {
            let rows = v
                .as_array()
                .filter(|q| !q.is_empty() && q.len() <= 15)
                .ok_or("master QC pair_checks needs 1..15 speaker pairs")?;
            for row in rows {
                let q = row.as_object().ok_or("invalid master QC pair check")?;
                if q.keys()
                    .any(|k| !matches!(k.as_str(), "first" | "second" | "min" | "max"))
                {
                    return Err("unknown master QC pair option".into());
                }
                let i = speaker(&row["first"])?;
                let j = speaker(&row["second"])?;
                if i == j || !seen.insert((i.min(j), i.max(j))) {
                    return Err("master QC requires distinct nonduplicate speaker pairs".into());
                }
                let min = finite(row.get("min"), "pair min", -1., 1.)?;
                let max = finite(row.get("max"), "pair max", -1., 1.)?;
                if min.is_none() && max.is_none() || min.zip(max).is_some_and(|(a, b)| a > b) {
                    return Err(
                        "master QC pair needs ordered min/max correlation thresholds".into(),
                    );
                }
                pairs.push(Pair {
                    a: i,
                    b: j,
                    min,
                    max,
                });
            }
        }
        let delivery = a
            .get("delivery")
            .map(|v| {
                serde_json::from_value::<Contract>(v.clone())
                    .map_err(|e| format!("invalid master QC delivery contract: {e}"))
                    .and_then(Contract::validate)
            })
            .transpose()?;
        if delivery
            .as_ref()
            .is_some_and(|d| !matches!(d.mode, Mode::Analyze | Mode::Verify))
        {
            return Err("read-only master QC supports analyze or verify, no gain modes".into());
        }
        Ok(Self {
            hash,
            frames,
            reference,
            bwf,
            required,
            dc,
            no_over,
            pairs,
            delivery,
        })
    }
    fn report(self, path: &str, master: Master) -> Result<Value, String> {
        let m = &master.measured;
        let mut checks = Vec::new();
        let mut failed = Vec::new();
        let mut check = |name: &str, pass: bool, actual: Value, expected: Value| {
            checks.push(json!({"check":name,"passed":pass,"actual":actual,"expected":expected}));
            if !pass {
                failed.push(format!("{name}: actual {actual}, expected {expected}"));
            }
        };
        if let Some(h) = self.hash {
            check(
                "full_file_sha256",
                master.hash == h,
                json!(master.hash),
                json!(h),
            );
        }
        if let Some(n) = self.frames {
            check("sample_frames", m.frames == n, json!(m.frames), json!(n));
        }
        if self.bwf {
            check(
                "require_bwf",
                master.bext.is_some(),
                json!(master.bext.is_some()),
                json!(true),
            );
        }
        let reference = master.bext.map(|b| b.1);
        if let Some(r) = self.reference {
            check(
                "bwf_time_reference_samples",
                reference == Some(r),
                json!(reference),
                json!(r),
            );
        }
        for i in self.required {
            check(
                &format!("{} required signal", super::NAMES[i]),
                m.stats.zero[i] != m.frames,
                json!(m.frames - m.stats.zero[i]),
                json!("at least one nonzero native sample"),
            );
        }
        if let Some(dc) = self.dc {
            for i in 0..6 {
                check(
                    &format!("{} max_abs_dc", super::NAMES[i]),
                    m.stats.mean[i].abs() <= dc,
                    json!(m.stats.mean[i].abs()),
                    json!(dc),
                );
            }
        }
        if self.no_over {
            for i in 0..6 {
                check(
                    &format!("{} no_over_unity", super::NAMES[i]),
                    m.stats.over[i] == 0,
                    json!(m.stats.over[i]),
                    json!(0),
                );
            }
        }
        for p in self.pairs {
            let q = m.stats.correlation(p.a, p.b);
            let pass =
                q.is_some_and(|r| p.min.is_none_or(|l| r >= l) && p.max.is_none_or(|h| r <= h));
            check(
                &format!(
                    "{}-{} centered correlation",
                    super::NAMES[p.a],
                    super::NAMES[p.b]
                ),
                pass,
                json!(q),
                json!({"min":p.min,"max":p.max}),
            );
        }
        let met = self.delivery.as_ref().and_then(|d| d.meets(&m.meter));
        if let Some(d) = &self.delivery {
            if d.mode == Mode::Verify {
                check(
                    "delivery loudness/true peak",
                    met == Some(true),
                    json!({"integrated_lufs":m.meter.integrated_lufs,"true_peak_dbtp":m.meter.true_peak_dbtp}),
                    json!(d),
                );
            }
        }
        if !failed.is_empty() {
            return Err(format!(
                "master QC failed requested checks: {}",
                failed.join("; ")
            ));
        }
        let status = if checks.is_empty() {
            "measured"
        } else {
            "verified_requested_checks"
        };
        let mut out = json!({"qc_status":status,"path":path,"file_sha256":master.hash,"file_bytes":master.bytes,"source_checked_twice":true,
            "pcm_sha256":m.pcm_hash,"container":if master.rf64{"RF64"}else{"WAVE"},"encoding":m.format.name(),"sample_rate":48000});
        out["sample_frames"] = json!(m.frames);
        out["channel_order"] = json!(super::NAMES);
        out["layout"] = json!("5.1(side)");
        out["bwf"] = json!(master.bext.map(
            |(version, reference)| json!({"version":version,"time_reference_samples":reference})
        ));
        out["speakers"] = json!(m.stats.speakers(m.format));
        out["centered_correlations"] = json!(m.stats.pairs());
        out["delivery"] = json!({"contract":self.delivery,"target_met":met,"measurements":m.meter,
            "meter_profile":"ITU-R BS.1770 Annex 2 example oversampling; 48 kHz gated programme meter"});
        out["checks"] = json!(checks);
        Ok(crate::buildinfo::stamp(out))
    }
}
fn run(ss: &mut Session, a: &Value) -> Result<Value, String> {
    let path = str_arg(a, "path")?;
    let rules = Rules::parse(a)?;
    let resolved = ss.project.resolve(path);
    rules.report(path, inspect(Path::new(&resolved))?)
}
pub(super) fn command() -> Command {
    let speaker = json!({"enum":super::NAMES});
    let sample = json!({"oneOf":[{"type":"integer","minimum":1,"maximum":4147200000u64},{"type":"string","pattern":"^[0-9]{1,10}$"}]});
    let reference = json!({"oneOf":[{"type":"integer","minimum":0,"maximum":4147199999u64},{"type":"string","pattern":"^[0-9]{1,10}$"}]});
    let mut delivery = super::delivery_schema();
    delivery["properties"]["mode"] = json!({"enum":["analyze","verify"]});
    delivery["description"]=json!("Measure actual reopened samples or strictly verify explicit loudness/true-peak targets; read-only.");
    let mut schema = obj(
        vec![
            (
                "path",
                s("Existing native PCM24/FLOAT32 48 kHz 5.1(side) WAVE/RF64 file"),
            ),
            (
                "expected_sha256",
                json!({"type":"string","pattern":"^[a-f0-9]{64}$"}),
            ),
            ("expected_sample_frames", sample),
            ("expected_time_reference_samples", reference),
            ("require_bwf", json!({"type":"boolean","default":false})),
            (
                "required_signal_channels",
                json!({"type":"array","minItems":1,"maxItems":6,"uniqueItems":true,"items":speaker.clone()}),
            ),
            (
                "max_abs_dc",
                json!({"type":"number","minimum":0,"maximum":1}),
            ),
            ("no_over_unity", json!({"type":"boolean","default":false})),
            (
                "pair_checks",
                json!({"type":"array","minItems":1,"maxItems":15,"items":{"type":"object","additionalProperties":false,"required":["first","second"],"properties":{"first":speaker.clone(),"second":speaker,"min":{"type":"number","minimum":-1,"maximum":1},"max":{"type":"number","minimum":-1,"maximum":1}}}}),
            ),
            ("delivery", delivery),
        ],
        &["path"],
    );
    schema["additionalProperties"] = json!(false);
    Command{name:"inspect_surround_master_qc",description:"Independently inspect a finished native 5.1(side) WAVE/RF64 master and optionally verify explicit delivery requirements. Hashes actual PCM24/FLOAT32 file and payload, reopens/rechecks identity, validates sample count, layout and optional BWF clock, measures gated loudness, true peak, speaker silence/RMS/DC/rail counts and all 15 centered pair correlations. Refuses any unmet requested check; no clipping, gain change, remapping, or writes.",schema,mutates:false,run}
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn centered_covariance_does_not_confuse_dc_or_silence_with_phase() {
        let mut s = Stats::default();
        for i in 0..10001 {
            let a = if i % 2 == 0 { 8. } else { -8. };
            s.push([1e8 + a, 1e8 - a, -2e8 + 2. * a, 1e8, 0., a], [false; 6]);
        }
        assert!((s.correlation(0, 1).unwrap() + 1.).abs() < 1e-8);
        assert!((s.correlation(0, 2).unwrap() - 1.).abs() < 1e-8);
        assert!((s.correlation(0, 5).unwrap() - 1.).abs() < 1e-8);
        assert_eq!(s.correlation(0, 3), None);
        assert_eq!(s.correlation(0, 4), None);
        assert_eq!(s.zero[4], s.n);
        assert!((s.mean[0] - (1e8 + 8. / 10001.)).abs() < 1e-5);
        assert!(s.mean[3] == 1e8);
    }
}
