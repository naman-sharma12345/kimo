//! Verified static discrete speaker-to-ear headphone monitor. Actual pinned
//! causal left/right impulse responses, never scalar downmix or inferred
//! HRTF geometry. Complete linear programme and optional explicit decay.
use super::*;
use crate::{audio::delivery_meter::PHASE, ext::verified_project_package as publish};
use rustfft::{FftPlanner, num_complex::Complex};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, io::BufWriter};

const RATE: u32 = 48000;
const MAX_IR: usize = 32768;
const MAX_FFT_WORK: u64 = 128 * 1024 * 1024;
const MAX_IR_BYTES: u64 = 2 << 20;
const GUID_PCM: [u8; 16] = [1, 0, 0, 0, 0, 0, 16, 0, 128, 0, 0, 170, 0, 56, 155, 113];
const GUID_FLOAT: [u8; 16] = [3, 0, 0, 0, 0, 0, 16, 0, 128, 0, 0, 170, 0, 56, 155, 113];

#[derive(Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Layout {
    Surround51,
    Surround71,
}
impl Layout {
    fn names(self) -> &'static [&'static str] {
        match self {
            Self::Surround51 => &["FL", "FR", "FC", "LFE", "SL", "SR"],
            Self::Surround71 => &["FL", "FR", "FC", "LFE", "BL", "BR", "SL", "SR"],
        }
    }
    fn mask(self) -> u32 {
        match self {
            Self::Surround51 => 0x60f,
            Self::Surround71 => 0x63f,
        }
    }
}
#[derive(Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum LfePolicy {
    ExplicitExclude,
    ReviewedPair,
}
#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct AssetPin {
    path: String,
    expected_sha256: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Pair {
    speaker: String,
    left: AssetPin,
    right: AssetPin,
    gain_linear: f64,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    source_path: String,
    expected_sha256: String,
    dest_dir: String,
    layout: Layout,
    speaker_pairs: Vec<Pair>,
    lfe_policy: LfePolicy,
    crop_start_sample: u64,
    crop_frames: u64,
    include_tail: bool,
}
fn digest(s: &str) -> bool {
    s.len() == 64
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}
fn validate(q: &Request) -> Result<Vec<Option<&Pair>>, String> {
    if !digest(&q.expected_sha256)
        || q.crop_frames == 0
        || q.crop_frames > MAX_EXTRACT_SECONDS * RATE as u64
        || q.crop_start_sample.checked_add(q.crop_frames).is_none()
    {
        return Err("binaural monitor requires complete reviewed source digest and nonempty bounded exact crop".into());
    }
    let names = q.layout.names();
    let mut pairs = vec![None; names.len()];
    for pair in &q.speaker_pairs {
        let index = names
            .iter()
            .position(|&n| n == pair.speaker)
            .ok_or("binaural monitor pair names an absent physical bed speaker")?;
        if pairs[index].is_some()
            || !digest(&pair.left.expected_sha256)
            || !digest(&pair.right.expected_sha256)
            || !(0.0..=4.0).contains(&pair.gain_linear)
        {
            return Err("binaural monitor requires one explicit pair with reviewed full digests and finite gain 0..4 per physical speaker".into());
        }
        pairs[index] = Some(pair);
    }
    for (index, p) in pairs.iter().enumerate() {
        let need = names[index] != "LFE" || q.lfe_policy == LfePolicy::ReviewedPair;
        if p.is_some() != need {
            return Err("binaural monitor every full-range speaker needs an explicit binaural pair, and LFE must match the explicit exclusion or reviewed-pair policy".into());
        }
    }
    Ok(pairs)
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
fn basename(p: &Path) -> Result<String, String> {
    p.file_name()
        .and_then(|v| v.to_str())
        .filter(|v| !v.is_empty() && v.len() <= 1024 && !v.chars().any(char::is_control))
        .map(str::to_owned)
        .ok_or("binaural monitor invalid reviewed input basename".into())
}
#[derive(Clone, Copy, Serialize)]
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
    fn word(self, b: &[u8]) -> Result<f64, String> {
        let x = match self {
            Self::Pcm24 => {
                i32::from_le_bytes([b[0], b[1], b[2], if b[2] & 128 != 0 { 255 } else { 0 }]) as f64
                    / 8388608.
            }
            Self::Float32 => f32::from_le_bytes(b.try_into().unwrap()) as f64,
        };
        if x.is_finite() {
            Ok(x)
        } else {
            Err("binaural monitor nonfinite actual input PCM".into())
        }
    }
}
struct Source {
    bytes: u64,
    data_offset: u64,
    data_bytes: u64,
    payload_sha256: String,
    consumed_file_sha256: String,
    frames: u64,
    reference: u64,
    encoding: Encoding,
    rf64: bool,
}
fn fmt_source(f: &[u8], layout: Layout) -> Result<Encoding, String> {
    if f.len() != 40
        || u16le(f) != 0xfffe
        || u16le(&f[2..]) as usize != layout.names().len()
        || u32le(&f[4..]) != RATE
        || u16le(&f[16..]) != 22
        || u32le(&f[20..]) != layout.mask()
    {
        return Err("binaural monitor actual native WAVEFORMATEXTENSIBLE physical speaker mask or sample clock differs".into());
    }
    let enc = match (u16le(&f[14..]), &f[24..40]) {
        (24, g) if g == GUID_PCM => Encoding::Pcm24,
        (32, g) if g == GUID_FLOAT => Encoding::Float32,
        _ => return Err("binaural monitor source requires actual PCM24 or IEEE FLOAT32".into()),
    };
    let align = layout.names().len() * enc.width();
    if u16le(&f[12..]) as usize != align
        || u32le(&f[8..]) as usize != align * RATE as usize
        || u16le(&f[18..]) as usize != enc.width() * 8
    {
        return Err("binaural monitor actual input block/valid bits/rate alignment differs".into());
    }
    Ok(enc)
}
fn source_bext(v: &[u8]) -> Result<u64, String> {
    if !(602..=65536).contains(&v.len()) {
        return Err("binaural monitor requires real bounded source BWF clock metadata".into());
    }
    let version = u16le(&v[346..]);
    let first = match version {
        0 => 348,
        1 => 412,
        2 => 422,
        _ => return Err("binaural monitor unsupported BWF version".into()),
    };
    if v[first..602].iter().any(|&b| b != 0) {
        return Err("binaural monitor nonzero BWF reserved metadata".into());
    }
    let reference = u64le(&v[338..]);
    if reference >= wire::day(RATE) {
        return Err("binaural monitor BWF clock outside native day".into());
    }
    Ok(reference)
}
fn bounded_read(f: &mut File, n: usize) -> Result<Vec<u8>, String> {
    let mut b = vec![0; n];
    f.read_exact(&mut b).map_err(io)?;
    Ok(b)
}
fn read_hashed(f: &mut File, n: usize, digest: &mut Sha256) -> Result<Vec<u8>, String> {
    let b = bounded_read(f, n)?;
    digest.update(&b);
    Ok(b)
}
fn inspect_source(path: &Path, layout: Layout, expected_sha256: &str) -> Result<Source, String> {
    let (mut f, st) = guarded_input(path)?;
    // Bind the exact same actual bytes used by native header/ds64/clock
    // parsing, including every ancillary payload and pad, not merely a
    // preceding and following snapshot hash from independent opens.
    let mut whole = Sha256::new();
    let h = read_hashed(&mut f, 12, &mut whole)?;
    let rf64 = &h[..4] == b"RF64";
    if &h[8..] != b"WAVE"
        || if rf64 {
            u32le(&h[4..]) != u32::MAX
        } else {
            &h[..4] != b"RIFF" || u32le(&h[4..]) as u64 + 8 != st.0
        }
    {
        return Err("binaural monitor invalid actual RIFF/RF64 container size".into());
    }
    let mut pos = 12u64;
    let mut ds = None;
    if rf64 {
        let b = read_hashed(&mut f, 36, &mut whole)?;
        pos += 36;
        if &b[..4] != b"ds64"
            || u32le(&b[4..]) != 28
            || u64le(&b[8..]).checked_add(8) != Some(st.0)
            || u32le(&b[32..]) != 0
        {
            return Err("binaural monitor actual RF64 ds64 must be canonical exact size/extent without tables".into());
        }
        ds = Some((u64le(&b[16..]), u64le(&b[24..])));
    }
    let (mut enc, mut reference, mut fact, mut payload) = (None, None, None, None);
    let mut chunks = 0usize;
    let mut scratch = vec![0u8; BLOCK];
    while pos < st.0 {
        crate::guard::check();
        chunks += 1;
        if chunks > 128 {
            return Err("binaural monitor excessive WAVE chunks".into());
        }
        let h = read_hashed(&mut f, 8, &mut whole)?;
        pos += 8;
        let tag = &h[..4];
        let n32 = u32le(&h[4..]);
        let len = if rf64 && tag == b"data" {
            if n32 != u32::MAX {
                return Err("binaural monitor actual RF64 data sentinel absent".into());
            }
            ds.unwrap().0
        } else {
            n32 as u64
        };
        let end = pos
            .checked_add(len)
            .and_then(|v| v.checked_add(len & 1))
            .filter(|&v| v <= st.0)
            .ok_or("binaural monitor actual WAVE chunk extent exceeds file")?;
        match tag {
            b"fmt " => {
                if enc.is_some() || len != 40 {
                    return Err("binaural monitor duplicate or noncanonical source fmt".into());
                }
                enc = Some(fmt_source(&read_hashed(&mut f, 40, &mut whole)?, layout)?);
            }
            b"bext" => {
                if reference.is_some() || !(602..=65536).contains(&len) {
                    return Err("binaural monitor duplicate or malformed BWF clock".into());
                }
                reference = Some(source_bext(&read_hashed(
                    &mut f,
                    len as usize,
                    &mut whole,
                )?)?);
            }
            b"fact" => {
                if fact.is_some() || len != 4 {
                    return Err("binaural monitor duplicate or invalid fact extent".into());
                }
                fact = Some(u32le(&read_hashed(&mut f, 4, &mut whole)?) as u64);
            }
            b"data" => {
                if payload.is_some() {
                    return Err("binaural monitor duplicate actual waveform data".into());
                }
                let format = enc.ok_or("binaural monitor requires fmt before audio data")?;
                let align = layout.names().len() * format.width();
                let frames = len / (align as u64);
                if len % align as u64 != 0
                    || frames == 0
                    || frames > MAX_EXTRACT_SECONDS * RATE as u64
                    || frames * layout.names().len() as u64
                        > crate::guard::effective_limits().max_samples
                {
                    return Err("binaural monitor actual source sample frame extent exceeds bounded complete native profile".into());
                }
                let mut sha = Sha256::new();
                let mut left = len;
                while left > 0 {
                    crate::guard::check();
                    let k = left.min(BLOCK as u64) as usize;
                    f.read_exact(&mut scratch[..k]).map_err(io)?;
                    sha.update(&scratch[..k]);
                    whole.update(&scratch[..k]);
                    left -= k as u64;
                }
                payload = Some((pos, len, frames, sha.finish_hex()));
            }
            b"JUNK" | b"PAD " => {
                if len > 1 << 20 {
                    return Err("binaural monitor oversized ancillary padding".into());
                }
                let mut left = len;
                while left > 0 {
                    crate::guard::check();
                    let k = left.min(BLOCK as u64) as usize;
                    f.read_exact(&mut scratch[..k]).map_err(io)?;
                    whole.update(&scratch[..k]);
                    left -= k as u64;
                }
            }
            _ => {
                return Err(
                    "binaural monitor unsupported opaque/assignment-changing source WAVE chunk"
                        .into(),
                );
            }
        }
        if len & 1 != 0 && read_hashed(&mut f, 1, &mut whole)? != [0] {
            return Err("binaural monitor invalid WAVE pad byte".into());
        }
        pos = end;
    }
    if pos != st.0 || f.read(&mut [0]).map_err(io)? != 0 || !unchanged(&f, path, st)? {
        return Err(
            "binaural monitor source snapshot changed during actual RIFF inspection".into(),
        );
    }
    let consumed_file_sha256 = whole.finish_hex();
    if consumed_file_sha256 != expected_sha256 {
        return Err(
            "binaural monitor consumed physical source SHA256 differs from reviewed snapshot"
                .into(),
        );
    }
    let encoding = enc.ok_or("binaural monitor missing source fmt")?;
    let reference = reference.ok_or("binaural monitor missing actual BWF record clock")?;
    let (data_offset, data_bytes, frames, payload_sha256) =
        payload.ok_or("binaural monitor missing actual source PCM")?;
    if fact.is_some_and(|n| n != frames)
        || matches!(encoding, Encoding::Float32) && fact.is_none()
        || ds.is_some_and(|(n, f)| n != data_bytes || f != frames)
        || reference
            .checked_add(frames)
            .is_none_or(|v| v > wire::day(RATE))
    {
        return Err(
            "binaural monitor actual fact/ds64/frame clock differs or crosses native day".into(),
        );
    }
    Ok(Source {
        bytes: st.0,
        data_offset,
        data_bytes,
        payload_sha256,
        consumed_file_sha256,
        frames,
        reference,
        encoding,
        rf64,
    })
}
struct Reviewed {
    live: PathBuf,
    canonical: PathBuf,
    local: PathBuf,
    bytes: u64,
    sha: String,
    name: String,
}
fn snapshot(
    path: &str,
    want: &str,
    dest: &Path,
    stage: &Path,
    filename: &str,
    ir: bool,
) -> Result<Reviewed, String> {
    let live = PathBuf::from(path);
    if !live.is_absolute() {
        return Err("binaural monitor requires absolute reviewed local input paths".into());
    }
    let meta = stamp(&fs::symlink_metadata(&live).map_err(io)?)?;
    if ir && meta.0 > MAX_IR_BYTES {
        return Err("binaural monitor IR input exceeds bounded file size".into());
    }
    let canonical = fs::canonicalize(&live).map_err(io)?;
    if canonical.starts_with(dest) {
        return Err("binaural monitor destination overlaps reviewed input".into());
    }
    let name = basename(&live)?;
    let local = stage.join(filename);
    let bytes = copy_hash(&live, Some(&local), want, Some(meta.0))?;
    Ok(Reviewed {
        live,
        canonical,
        local,
        bytes,
        sha: want.to_owned(),
        name,
    })
}
fn verify_remove(r: &Reviewed) -> Result<(), String> {
    copy_hash(&r.local, None, &r.sha, Some(r.bytes))?;
    fs::remove_file(&r.local).map_err(io)?;
    copy_hash(&r.live, None, &r.sha, Some(r.bytes))
        .map_err(|e| format!("reviewed binaural monitor source/IR changed: {e}"))?;
    if fs::canonicalize(&r.live).map_err(io)? != r.canonical {
        return Err("reviewed binaural monitor source/IR path identity changed".into());
    }
    Ok(())
}
struct Impulse {
    samples: Vec<f64>,
    report: Value,
}
fn read_ir(r: &Reviewed) -> Result<Impulse, String> {
    let b = read_metadata(&r.local, r.bytes as usize)?;
    let consumed_sha256 = sha256_hex(&b);
    if consumed_sha256 != r.sha {
        return Err(
            "binaural monitor consumed actual IR SHA256 differs from reviewed snapshot".into(),
        );
    }
    if b.len() < 12
        || &b[..4] != b"RIFF"
        || &b[8..12] != b"WAVE"
        || u32le(&b[4..]) as usize + 8 != b.len()
    {
        return Err("binaural monitor requires canonical reviewed mono FLOAT32 RIFF IR".into());
    }
    let (mut format, mut fact, mut data) = (false, None, None);
    let mut pos = 12usize;
    let mut chunks = 0;
    while pos < b.len() {
        chunks += 1;
        if chunks > 128 {
            return Err("binaural monitor too many IR chunks".into());
        }
        let h = b
            .get(pos..pos + 8)
            .ok_or("binaural monitor truncated IR chunk")?;
        let len = u32le(&h[4..]) as usize;
        let start = pos + 8;
        let end = start
            .checked_add(len)
            .filter(|v| *v <= b.len())
            .ok_or("binaural monitor invalid IR extent")?;
        let v = &b[start..end];
        match &h[..4]{
            b"fmt "=>{if format||!matches!(v.len(),16|18)||u16le(v)!=3||u16le(&v[2..])!=1||u32le(&v[4..])!=RATE||u32le(&v[8..])!=RATE*4||u16le(&v[12..])!=4||u16le(&v[14..])!=32||v.len()==18&&u16le(&v[16..])!=0{return Err("binaural monitor requires actual mono 48 kHz IEEE FLOAT32 impulse response".into());}format=true;}
            b"fact"=>{if fact.is_some()||len!=4{return Err("binaural monitor duplicate or invalid IR fact".into());}fact=Some(u32le(v) as usize);}
            b"data"=>{if data.replace(v).is_some(){return Err("binaural monitor duplicate IR PCM".into());}}
            b"JUNK"|b"PAD "=>{},
            _=>return Err("binaural monitor unsupported IR ancillary metadata, use canonical relative-time impulse WAVE".into()),
        }
        pos = end + (len & 1);
        if pos > b.len() || len & 1 != 0 && b[end] != 0 {
            return Err("binaural monitor invalid IR padding".into());
        }
    }
    let data = data.ok_or("binaural monitor missing actual IR PCM")?;
    let n = data.len() / 4;
    if !format || fact != Some(n) || data.len() % 4 != 0 || !(1..=MAX_IR).contains(&n) {
        return Err(
            "binaural monitor requires exact 1..32768 complete IR FLOAT32 coefficient frames/fact"
                .into(),
        );
    }
    crate::audio::reserve_audio(n * 8).map_err(|e| e.to_string())?;
    let samples: Vec<f64> = data
        .chunks_exact(4)
        .map(|v| f32::from_le_bytes(v.try_into().unwrap()) as f64)
        .collect();
    if samples.iter().any(|v| !v.is_finite()) || !samples.iter().any(|v| *v != 0.) {
        return Err("binaural monitor nonfinite or identically silent reviewed ear IR".into());
    }
    let peak = samples.iter().copied().map(f64::abs).fold(0., f64::max);
    let first = samples.iter().position(|v| *v != 0.).unwrap();
    Ok(Impulse {
        samples,
        report: json!({"source_filename":r.name,"file_sha256":consumed_sha256,"consumed_file_sha256_verified":true,"file_bytes":r.bytes,"coefficient_sha256":sha256_hex(data),"sample_frames":n,"sample_rate":RATE,"first_nonzero_sample":first,"peak_linear":peak,"delay_trimmed":false}),
    })
}
struct Filter {
    left: Impulse,
    right: Impulse,
    gain: f64,
    speaker: String,
}
fn resolve_filter(
    p: &AssetPin,
    dest: &Path,
    stage: &Path,
    audits: &mut Vec<Reviewed>,
    seen: &mut BTreeMap<PathBuf, usize>,
) -> Result<Impulse, String> {
    let live = Path::new(&p.path);
    if !live.is_absolute() {
        return Err("binaural monitor IR path must be absolute".into());
    }
    stamp(&fs::symlink_metadata(live).map_err(io)?)?;
    let canonical = fs::canonicalize(live).map_err(io)?;
    if let Some(&i) = seen.get(&canonical) {
        // Even an alternate pathname must be rechecked at final publication.
        if audits[i].sha != p.expected_sha256 {
            return Err("binaural monitor duplicated IR has contradictory reviewed SHA".into());
        }
        if audits[i].live == live {
            return read_ir(&audits[i]);
        }
    }
    let i = audits.len();
    let f = snapshot(
        &p.path,
        &p.expected_sha256,
        dest,
        stage,
        &format!("reviewed-ir-{i:02}.wav"),
        true,
    )?;
    let ir = read_ir(&f)?;
    seen.insert(f.canonical.clone(), i);
    audits.push(f);
    Ok(ir)
}
fn filters(
    pairs: &[Option<&Pair>],
    dest: &Path,
    stage: &Path,
) -> Result<(Vec<Option<Filter>>, Vec<Reviewed>), String> {
    let mut audits = vec![];
    let mut seen = BTreeMap::new();
    let mut out = vec![];
    for pair in pairs {
        if let Some(pair) = pair {
            let left = resolve_filter(&pair.left, dest, stage, &mut audits, &mut seen)?;
            let right = resolve_filter(&pair.right, dest, stage, &mut audits, &mut seen)?;
            if left.samples.len() != right.samples.len() {
                return Err("binaural monitor measured ear pair must share the identical causal sample support length".into());
            }
            out.push(Some(Filter {
                left,
                right,
                gain: pair.gain_linear,
                speaker: pair.speaker.clone(),
            }));
        } else {
            out.push(None);
        }
    }
    Ok((out, audits))
}
#[derive(Default)]
struct Peaks {
    hist: [[f64; 24]; 2],
    pos: usize,
    sample: [f64; 2],
    true_peak: [f64; 2],
    over: [u64; 2],
}
impl Peaks {
    fn peak_frame(&mut self, x: [f64; 2]) {
        self.pos = (self.pos + 11) % 12;
        for ch in 0..2 {
            let p = self.pos;
            let h = &mut self.hist[ch];
            let v = x[ch];
            let sample = v.abs();
            self.sample[ch] = self.sample[ch].max(sample);
            h[p] = v;
            h[p + 12] = v;
            let mut peak = sample;
            for phase in PHASE {
                let p = h[p..p + 12]
                    .iter()
                    .zip(phase)
                    .map(|(s, c)| *s * c as f64)
                    .sum::<f64>()
                    / 8192.;
                peak = peak.max(p.abs());
            }
            self.true_peak[ch] = self.true_peak[ch].max(peak);
        }
    }
    fn push(&mut self, x: [f64; 2]) {
        for (n, &v) in self.over.iter_mut().zip(&x) {
            *n += u64::from(v.abs() > 1.);
        }
        self.peak_frame(x);
    }
    fn finish(mut self) -> Value {
        for _ in 0..11 {
            self.peak_frame([0.; 2]);
        }
        json!({"sample_peak_linear":self.sample,"true_peak_linear":self.true_peak,"true_peak_dbtp":self.true_peak.map(|v|if v>0.{Some(20.*v.log10())}else{None}),"samples_over_unity":self.over,"true_peak_model":"BS.1770-5 Annex 2 example 4x 12-tap phase, actual FLOAT32 samples incl finite zero-flushed edges"})
    }
}
fn stereo_header(frames: u64, reference: u64) -> Result<Vec<u8>, String> {
    let mut fmt = vec![];
    for v in [0xfffeu16, 2] {
        fmt.extend(v.to_le_bytes());
    }
    fmt.extend(RATE.to_le_bytes());
    fmt.extend((RATE * 8).to_le_bytes());
    for v in [8u16, 32, 22, 32] {
        fmt.extend(v.to_le_bytes());
    }
    fmt.extend(3u32.to_le_bytes());
    fmt.extend(GUID_FLOAT);
    let mut bext = vec![0; 602];
    let label = b"Kimo binaural headphone monitor (not discrete delivery)";
    bext[..label.len()].copy_from_slice(label);
    bext[256..260].copy_from_slice(b"Kimo");
    bext[338..346].copy_from_slice(&reference.to_le_bytes());
    let mut h = b"RIFF\0\0\0\0WAVE".to_vec();
    chunk(&mut h, b"fmt ", &fmt)?;
    chunk(&mut h, b"bext", &bext)?;
    chunk(&mut h, b"fact", &(frames as u32).to_le_bytes())?;
    let bytes = u32::try_from(frames * 8).map_err(|_| "binaural monitor output exceeds RIFF32")?;
    h.extend(b"data");
    h.extend(bytes.to_le_bytes());
    let n = (h.len() as u32 - 8)
        .checked_add(bytes)
        .ok_or("binaural monitor RIFF size overflow")?;
    h[4..8].copy_from_slice(&n.to_le_bytes());
    Ok(h)
}
struct Writer {
    name: String,
    path: PathBuf,
    frames: u64,
    reference: u64,
    header: Vec<u8>,
    f: BufWriter<File>,
    hash: Sha256,
    written: u64,
}
impl Writer {
    fn new(root: &Path, name: &str, frames: u64, reference: u64) -> Result<Self, String> {
        let path = root.join(name);
        let header = stereo_header(frames, reference)?;
        let mut f = BufWriter::with_capacity(
            BLOCK,
            OpenOptions::new()
                .create_new(true)
                .write(true)
                .open(&path)
                .map_err(io)?,
        );
        f.write_all(&header).map_err(io)?;
        Ok(Self {
            name: name.into(),
            path,
            frames,
            reference,
            header,
            f,
            hash: Sha256::new(),
            written: 0,
        })
    }
    fn push(&mut self, x: [f64; 2]) -> Result<(), String> {
        let mut b = [0; 8];
        for (word, v) in b.chunks_exact_mut(4).zip(x) {
            let v = v as f32;
            if !v.is_finite() {
                return Err("binaural monitor FLOAT32 output overflow".into());
            }
            word.copy_from_slice(&(if v == 0. { 0f32 } else { v }).to_le_bytes());
        }
        self.hash.update(&b);
        self.f.write_all(&b).map_err(io)?;
        self.written += 1;
        Ok(())
    }
    fn finish(mut self, joined: &mut Peaks) -> Result<Value, String> {
        self.f.flush().map_err(io)?;
        self.f.get_ref().sync_all().map_err(io)?;
        drop(self.f);
        if self.written != self.frames {
            return Err("binaural monitor output did not emit exact selected extent".into());
        }
        let (mut f, st) = guarded_input(&self.path)?;
        if st.0 != self.header.len() as u64 + self.frames * 8
            || bounded_read(&mut f, self.header.len())? != self.header
        {
            return Err("binaural monitor actual reopened output header/size differs".into());
        }
        let mut whole = Sha256::new();
        whole.update(&self.header);
        let mut data = Sha256::new();
        let mut peak = Peaks::default();
        let mut b = vec![0u8; BLOCK];
        let mut left = self.frames * 8;
        while left > 0 {
            crate::guard::check();
            let n = left.min(BLOCK as u64) as usize;
            f.read_exact(&mut b[..n]).map_err(io)?;
            whole.update(&b[..n]);
            data.update(&b[..n]);
            for v in b[..n].chunks_exact(8) {
                let x = [
                    f32::from_le_bytes(v[..4].try_into().unwrap()) as f64,
                    f32::from_le_bytes(v[4..].try_into().unwrap()) as f64,
                ];
                if x.iter().any(|v| !v.is_finite()) {
                    return Err("binaural monitor reopened nonfinite output word".into());
                }
                peak.push(x);
                joined.push(x);
            }
            left -= n as u64;
        }
        let sha = data.finish_hex();
        if sha != self.hash.finish_hex()
            || f.read(&mut [0]).map_err(io)? != 0
            || !unchanged(&f, &self.path, st)?
        {
            return Err(
                "binaural monitor actual reopened PCM differs from native calculated bytes".into(),
            );
        }
        Ok(
            json!({"file":self.name,"file_bytes":st.0,"file_sha256":whole.finish_hex(),"data_sha256":sha,"data_bytes":self.frames*8,"header_sha256":sha256_hex(&self.header),"sample_frames":self.frames,"sample_rate":RATE,"bwf_time_reference":self.reference,"channels":["left_ear","right_ear"],"encoding":"float32","actual_words_verified":true,"peaks":peak.finish()}),
        )
    }
}
#[derive(Serialize)]
struct SourceStats {
    sample_peaks: Vec<f64>,
    nonzero_sample_counts: Vec<u64>,
    processed_full_frames: u64,
    processed_full_tail_frames: u64,
    fft_points: usize,
    hop: usize,
}
fn render(
    src: &Reviewed,
    s: &Source,
    layout: Layout,
    filters: &[Option<Filter>],
    q: &Request,
    main: &mut Writer,
    tail: &mut Option<Writer>,
) -> Result<SourceStats, String> {
    let m = filters
        .iter()
        .flatten()
        .map(|f| f.left.samples.len())
        .max()
        .ok_or("binaural monitor has no physical ear response")?;
    let n = (m * 2).max(2048).next_power_of_two();
    let hop = n - m + 1;
    let nc = layout.names().len();
    let active = filters.iter().filter(|v| v.is_some()).count();
    let blocks = s.frames.div_ceil(hop as u64);
    let work = (n as u64)
        .checked_mul(blocks * (active as u64 + 2) + 2 * active as u64)
        .ok_or("binaural monitor FFT work overflow")?;
    if work > MAX_FFT_WORK {
        return Err("binaural monitor bounded full linear convolution FFT work exceeded".into());
    }
    crate::audio::reserve_audio(n * (256 + 16 * nc) + BLOCK).map_err(|e| e.to_string())?;
    let mut planner = FftPlanner::<f64>::new();
    let forward = planner.plan_fft_forward(n);
    let inverse = planner.plan_fft_inverse(n);
    let scratch_len = forward
        .get_inplace_scratch_len()
        .max(inverse.get_inplace_scratch_len());
    if scratch_len > 2 * n {
        return Err("binaural monitor FFT scratch exceeds admitted bound".into());
    }
    let mut scratch = vec![Complex::ZERO; scratch_len];
    let mut fft = vec![Complex::ZERO; n];
    let mut spectra = vec![];
    for f in filters {
        if let Some(f) = f {
            let mut ears = vec![];
            for h in [&f.left.samples, &f.right.samples] {
                crate::guard::check();
                fft.fill(Complex::ZERO);
                for (z, &v) in fft.iter_mut().zip(h) {
                    z.re = v * f.gain;
                }
                forward.process_with_scratch(&mut fft, &mut scratch);
                ears.push(fft[..=n / 2].to_vec());
            }
            spectra.push(Some(ears));
        } else {
            spectra.push(None);
        }
    }
    let (mut f, st) = guarded_input(&src.local)?;
    if st.0 != s.bytes {
        return Err("binaural monitor actual source snapshot extent changed".into());
    }
    f.seek(SeekFrom::Start(s.data_offset)).map_err(io)?;
    let align = nc * s.encoding.width();
    let mut input = vec![0u8; hop * align];
    let mut data = vec![[0f64; 8]; hop];
    let mut ears = [vec![Complex::ZERO; n], vec![Complex::ZERO; n]];
    let mut overlap = vec![[0f64; 2]; m - 1];
    let mut digest = Sha256::new();
    let mut source_peaks = vec![0f64; nc];
    let mut nonzero = vec![0u64; nc];
    let mut base = 0u64;
    let mut consumed = 0u64;
    let mut emitted = 0u64;
    let mut tail_emitted = 0u64;
    while base < s.frames {
        crate::guard::check();
        let take = (s.frames - base).min(hop as u64) as usize;
        let b = &mut input[..take * align];
        f.read_exact(b).map_err(io)?;
        digest.update(b);
        for (frame, d) in b.chunks_exact(align).zip(&mut data[..take]) {
            for (ch, w) in frame.chunks_exact(s.encoding.width()).enumerate() {
                let v = s.encoding.word(w)?;
                d[ch] = v;
                source_peaks[ch] = source_peaks[ch].max(v.abs());
                nonzero[ch] += u64::from(v != 0.);
            }
        }
        consumed += take as u64;
        for e in &mut ears {
            e.fill(Complex::ZERO);
        }
        // Sum in physical WAVE speaker order independent of request order;
        // one source FFT per speaker, both distinct ear filters, two inverse
        // transforms only. No per-speaker normalization or mono downmix.
        for (ch, k) in spectra.iter().enumerate() {
            let Some(h) = k else { continue };
            crate::guard::check();
            fft.fill(Complex::ZERO);
            for (z, x) in fft.iter_mut().zip(&data[..take]) {
                z.re = x[ch];
            }
            forward.process_with_scratch(&mut fft, &mut scratch);
            for ear in 0..2 {
                for (i, z) in fft.iter().enumerate() {
                    let c = if i <= n / 2 {
                        h[ear][i]
                    } else {
                        h[ear][n - i].conj()
                    };
                    ears[ear][i] += *z * c;
                }
            }
        }
        for ear in &mut ears {
            inverse.process_with_scratch(ear, &mut scratch);
        }
        let last = base + take as u64 == s.frames;
        let count = if last { take + m - 1 } else { hop };
        for i in 0..count {
            if i % 4096 == 0 {
                crate::guard::check();
            }
            let absolute = base + i as u64;
            let y = std::array::from_fn(|ear| {
                ears[ear][i].re / n as f64 + overlap.get(i).map_or(0., |v| v[ear])
            });
            if y.iter()
                .any(|&v: &f64| !v.is_finite() || !(v as f32).is_finite())
            {
                return Err("binaural monitor actual calculated PCM exceeds finite FLOAT32".into());
            }
            if absolute < s.frames {
                emitted += 1;
                if absolute >= q.crop_start_sample && absolute < q.crop_start_sample + q.crop_frames
                {
                    main.push(y)?;
                }
            } else {
                tail_emitted += 1;
                if let Some(t) = tail {
                    t.push(y)?;
                }
            }
        }
        if !last {
            for (i, v) in overlap.iter_mut().enumerate() {
                for ear in 0..2 {
                    v[ear] = ears[ear][hop + i].re / n as f64;
                }
            }
        }
        base += take as u64;
    }
    if consumed != s.frames
        || emitted != s.frames
        || tail_emitted != m as u64 - 1
        || digest.finish_hex() != s.payload_sha256
        || !unchanged(&f, &src.local, st)?
    {
        return Err("binaural monitor actual full consumed source PCM, programme or causal decay extent differs".into());
    }
    Ok(SourceStats {
        sample_peaks: source_peaks,
        nonzero_sample_counts: nonzero,
        processed_full_frames: emitted,
        processed_full_tail_frames: tail_emitted,
        fft_points: n,
        hop,
    })
}
fn run(_s: &mut Session, a: &Value) -> Result<Value, String> {
    let q: Request = serde_json::from_value(a.clone())
        .map_err(|e| format!("invalid verified binaural monitor request: {e}"))?;
    let pairs = validate(&q)?;
    let dest = publish::destination(&q.dest_dir)?;
    let mut stage = ReviewedStage::new(
        dest.parent()
            .ok_or("binaural monitor destination parent missing")?,
    )?;
    let src = snapshot(
        &q.source_path,
        &q.expected_sha256,
        &dest,
        &stage.0,
        "reviewed-discrete-master.wav",
        false,
    )?;
    let s = inspect_source(&src.local, q.layout, &src.sha)?;
    if s.bytes != src.bytes {
        return Err("binaural monitor source actual file length differs".into());
    }
    let end = q
        .crop_start_sample
        .checked_add(q.crop_frames)
        .filter(|&v| v <= s.frames)
        .ok_or("binaural monitor crop outside actual native programme extent")?;
    if q.include_tail && end != s.frames {
        return Err("binaural monitor separate physical decay tail requires selected crop to reach actual programme end".into());
    }
    let (filters, audits) = filters(&pairs, &dest, &stage.0)?;
    let m = filters
        .iter()
        .flatten()
        .map(|f| f.left.samples.len())
        .max()
        .unwrap();
    let tail_frames = m as u64 - 1;
    let tail_ref = s.reference + s.frames;
    if q.include_tail
        && tail_ref
            .checked_add(tail_frames)
            .is_none_or(|v| v > wire::day(RATE))
    {
        return Err("binaural monitor emitted decay tail would cross native BWF day".into());
    }
    let mut main = Writer::new(
        &stage.0,
        "binaural-monitor.wav",
        q.crop_frames,
        s.reference + q.crop_start_sample,
    )?;
    let mut tail = if q.include_tail && tail_frames > 0 {
        Some(Writer::new(
            &stage.0,
            "binaural-response-tail.wav",
            tail_frames,
            tail_ref,
        )?)
    } else {
        None
    };
    let stats = render(&src, &s, q.layout, &filters, &q, &mut main, &mut tail)?;
    let mut joined = Peaks::default();
    let mut outputs = vec![main.finish(&mut joined)?];
    if let Some(t) = tail {
        outputs.push(t.finish(&mut joined)?);
    }
    let source_roles:Vec<_>=q.layout.names().iter().zip(&filters).enumerate().map(|(i,(name,f))|json!({"speaker":name,"physical_channel_index":i+1,"pair":f.as_ref().map(|f|json!({"speaker":f.speaker,"left":f.left.report,"right":f.right.report,"gain_linear":f.gain})),"input_peak_linear":stats.sample_peaks[i],"input_nonzero_samples":stats.nonzero_sample_counts[i]})).collect();
    let mut manifest = json!({"schema":"kimo.verified-native-binaural-monitor.1","source_filename":src.name,"source_file_sha256":src.sha,"source_file_bytes":src.bytes,"source_consumed_file_sha256":s.consumed_file_sha256,
      "source_encoding":s.encoding,"source_container":if s.rf64{"RF64"}else{"RIFF"},"source_data_sha256":s.payload_sha256,"source_data_bytes":s.data_bytes,"source_frames":s.frames,
      "source_bwf_time_reference":s.reference,"layout":q.layout,"source_channel_mask":q.layout.mask(),"source_speakers":q.layout.names(),"source_roles":source_roles});
    manifest.as_object_mut().unwrap().extend(json!({"sample_rate":RATE,"crop_start_sample":q.crop_start_sample,"crop_frames":q.crop_frames,"crop_bwf_time_reference":s.reference+q.crop_start_sample,
      "lfe_policy":q.lfe_policy,"lfe_omitted_nonzero_samples":if q.lfe_policy==LfePolicy::ExplicitExclude{stats.nonzero_sample_counts[3]}else{0},
      "include_tail":q.include_tail,"complete_causal_tail_frames":tail_frames,"published_tail_frames":if q.include_tail{tail_frames}else{0},"full_clock_processing":stats,
      "outputs":outputs,"joined_emitted_peak_measurement":joined.finish()}).as_object().unwrap().clone());
    manifest.as_object_mut().unwrap().extend(json!({"algorithm":"static physical speaker-to-both-ears finite linear FFT overlap-add in native speaker order; exact crop, explicit decay, no circular wrap",
      "normalization_applied":false,"onset_trimmed":false,"headphone_personalization_claimed":false,"delivery_master":false,"source_unchanged":true,"actual_words_verified":true}).as_object().unwrap().clone());
    let raw = serde_json::to_vec_pretty(&manifest).map_err(|e| e.to_string())?;
    let sh = write_exact(&stage.0.join("manifest.json"), &raw)?;
    for r in &audits {
        verify_remove(r)?;
    }
    verify_remove(&src)?;
    stage.finish(&dest, &outputs, &sh, raw.len() as u64)?;
    Ok(crate::buildinfo::stamp(
        json!({"directory":dest,"manifest":dest.join("manifest.json"),"manifest_sha256":sh,"outputs":outputs,"source_file_sha256":src.sha,"actual_words_verified":true,"source_unchanged":true,"project_changed":false}),
    ))
}
pub(super) fn command() -> Command {
    let pin = json!({"type":"object","additionalProperties":false,"required":["path","expected_sha256"],"properties":{"path":{"type":"string"},"expected_sha256":{"type":"string","pattern":"^[a-f0-9]{64}$"}}});
    let pair = json!({"type":"object","additionalProperties":false,"required":["speaker","left","right","gain_linear"],"properties":{"speaker":{"enum":["FL","FR","FC","LFE","BL","BR","SL","SR"]},"left":pin.clone(),"right":pin,"gain_linear":{"type":"number","minimum":0,"maximum":4}}});
    let mut schema = obj(
        vec![
            (
                "source_path",
                s("absolute pinned native discrete 48 kHz BWF WAVE master"),
            ),
            (
                "expected_sha256",
                json!({"type":"string","pattern":"^[a-f0-9]{64}$"}),
            ),
            ("dest_dir", s("new binaural headphone monitor package")),
            ("layout", json!({"enum":["surround51","surround71"]})),
            (
                "speaker_pairs",
                json!({"type":"array","minItems":5,"maxItems":8,"items":pair}),
            ),
            (
                "lfe_policy",
                json!({"enum":["explicit_exclude","reviewed_pair"]}),
            ),
            ("crop_start_sample", json!({"type":"integer","minimum":0})),
            (
                "crop_frames",
                json!({"type":"integer","minimum":1,"maximum":MAX_EXTRACT_SECONDS*RATE as u64}),
            ),
            (
                "include_tail",
                json!({"type":"boolean","description":"publish full separate causal decay only when crop reaches actual source end; false explicitly omits it"}),
            ),
        ],
        &[
            "source_path",
            "expected_sha256",
            "dest_dir",
            "layout",
            "speaker_pairs",
            "lfe_policy",
            "crop_start_sample",
            "crop_frames",
            "include_tail",
        ],
    );
    schema["additionalProperties"] = json!(false);
    Command {
        name: "render_verified_native_binaural_monitor",
        mutates: false,
        run,
        schema,
        description: "Create verified static binaural headphone monitoring from an actual reviewed 48 kHz PCM24/FLOAT32 5.1(side) or 7.1 speaker BWF master. Explicit separately pinned canonical native mono FLOAT32 left/right measured impulse responses per physical speaker, explicit gain and LFE pair/exclusion; both ears receive independently convolved speakers in exact physical order. Complete finite linear programme history, exact original BWF crop clock, optional separate actual causal decay at programme end, actual reopened FLOAT32 words and sample/4x peak. No normalization, onset trimming, blind mapping, automatic HRTF selection, personalized/head-tracked or delivery certification. Immutable source snapshots and atomic create-only no-clobber publication.",
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn stereo_monitor_header_carries_exact_float_mask_and_clock() {
        let h = stereo_header(17, 123456).unwrap();
        assert_eq!(&h[..4], b"RIFF");
        assert_eq!(u32le(&h[4..]) as usize, h.len() + 17 * 8 - 8);
        assert_eq!(u32le(&h[40..]), 3);
        assert_eq!(u64le(&h[68 + 338..]), 123456);
        assert_eq!(u32le(&h[h.len() - 4..]), 136);
    }
    #[test]
    fn consumed_physical_source_clock_and_pad_bytes_are_full_sha_bound() {
        let stage = Stage::new(&std::env::temp_dir()).unwrap();
        let path = stage.0.join("reviewed-source.wav");
        let mut original = b"RIFF\0\0\0\0WAVE".to_vec();
        let mut bext = vec![0u8; 602];
        bext[338..346].copy_from_slice(&123u64.to_le_bytes());
        chunk(&mut original, b"bext", &bext).unwrap();
        let mut fmt = Vec::new();
        for v in [0xfffeu16, 6] {
            fmt.extend(v.to_le_bytes());
        }
        fmt.extend(RATE.to_le_bytes());
        fmt.extend((RATE * 18).to_le_bytes());
        for v in [18u16, 24, 22, 24] {
            fmt.extend(v.to_le_bytes());
        }
        fmt.extend(0x60fu32.to_le_bytes());
        fmt.extend(GUID_PCM);
        chunk(&mut original, b"fmt ", &fmt).unwrap();
        let junk_at = original.len() + 8;
        chunk(&mut original, b"JUNK", b"odd").unwrap();
        chunk(&mut original, b"data", &[0; 18]).unwrap();
        let len = (original.len() - 8) as u32;
        original[4..8].copy_from_slice(&len.to_le_bytes());
        let wanted = sha256_hex(&original);
        fs::write(&path, &original).unwrap();
        let initial = inspect_source(&path, Layout::Surround51, &wanted).unwrap();
        assert_eq!(initial.reference, 123);
        assert_eq!(initial.consumed_file_sha256, wanted);
        // A valid alternate BWF clock was consumed, but it cannot borrow
        // the original pin even though the actual native PCM is identical.
        let mut changed = original.clone();
        changed[20 + 338] ^= 1;
        fs::write(&path, &changed).unwrap();
        assert!(
            inspect_source(&path, Layout::Surround51, &wanted)
                .err()
                .unwrap()
                .contains("consumed physical source SHA256")
        );
        // Even otherwise harmless actual padding payload bytes are bound.
        let mut changed = original.clone();
        changed[junk_at] ^= 1;
        fs::write(&path, &changed).unwrap();
        assert!(
            inspect_source(&path, Layout::Surround51, &wanted)
                .err()
                .unwrap()
                .contains("consumed physical source SHA256")
        );
        fs::write(&path, &original).unwrap();
        assert_eq!(
            inspect_source(&path, Layout::Surround51, &wanted)
                .unwrap()
                .payload_sha256,
            initial.payload_sha256
        );
    }
    #[test]
    fn consumed_ir_coefficients_are_bound_before_parse() {
        let stage = Stage::new(&std::env::temp_dir()).unwrap();
        let path = stage.0.join("reviewed-ir.wav");
        let mut b = b"RIFF\0\0\0\0WAVE".to_vec();
        let mut f = vec![];
        for v in [3u16, 1] {
            f.extend(v.to_le_bytes());
        }
        f.extend(RATE.to_le_bytes());
        f.extend((RATE * 4).to_le_bytes());
        for v in [4u16, 32, 0] {
            f.extend(v.to_le_bytes());
        }
        chunk(&mut b, b"fmt ", &f).unwrap();
        chunk(&mut b, b"fact", &1u32.to_le_bytes()).unwrap();
        chunk(&mut b, b"data", &0.5f32.to_le_bytes()).unwrap();
        let n = (b.len() - 8) as u32;
        b[4..8].copy_from_slice(&n.to_le_bytes());
        fs::write(&path, &b).unwrap();
        let r = Reviewed {
            live: path.clone(),
            canonical: path.clone(),
            local: path.clone(),
            bytes: b.len() as u64,
            sha: sha256_hex(&b),
            name: "reviewed-ir.wav".into(),
        };
        assert_eq!(read_ir(&r).unwrap().samples, vec![0.5]);
        let mut changed = b.clone();
        let at = changed.len() - 4;
        changed[at..].copy_from_slice(&0.75f32.to_le_bytes());
        fs::write(&path, &changed).unwrap();
        assert!(
            read_ir(&r)
                .err()
                .unwrap()
                .contains("consumed actual IR SHA256")
        );
        fs::write(&path, &b).unwrap();
        assert_eq!(read_ir(&r).unwrap().samples, vec![0.5]);
    }
    #[test]
    fn binaural_peak_flush_and_offscale_remain_actual() {
        let mut p = Peaks::default();
        p.push([1.5, -0.25]);
        let r = p.finish();
        assert_eq!(r["sample_peak_linear"], json!([1.5, 0.25]));
        assert_eq!(r["samples_over_unity"], json!([1, 0]));
        assert!(r["true_peak_linear"][0].as_f64().unwrap() >= 1.5);
    }
}
