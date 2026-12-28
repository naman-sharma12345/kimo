//! Explicit, content-bound native PCM sample clock. The legacy FFmpeg seek
//! and 48k-grid rounding paths remain unchanged for unmarked clips. On this
//! profile each record sample evaluates an integer native source coordinate;
//! the same centred reconstruction is used at every edit and window edge.
use super::{AudioError, SR};
use crate::model::{Clip, Project, Source, TimeMode, Track};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    fs::{File, OpenOptions},
    io::Read,
    path::Path,
    sync::OnceLock,
    time::SystemTime,
};

const MAX_SOURCE_BYTES: u64 = 64 << 20;
const MAX_SOURCE_SECONDS: u64 = 120;
const KERNEL: &str = "native_pcm_48_96_kaiser257_v1";
const RADIUS: usize = 128;
const PCM_GUID: [u8; 16] = [1, 0, 0, 0, 0, 0, 16, 0, 128, 0, 0, 170, 0, 56, 155, 113];
const FLOAT_GUID: [u8; 16] = [3, 0, 0, 0, 0, 0, 16, 0, 128, 0, 0, 170, 0, 56, 155, 113];

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Clock {
    pub rate: u32,
    pub channels: u16,
    pub bits: u16,
    pub float: bool,
    pub frames: u64,
    pub bytes: u64,
    pub sha256: String,
    pub kernel: String,
}
fn err(s: impl Into<String>) -> AudioError {
    AudioError::InvalidInput(s.into())
}
fn io_err(e: std::io::Error) -> AudioError {
    AudioError::DecodeFailed(e.to_string())
}
fn u16le(b: &[u8]) -> u16 {
    u16::from_le_bytes(b[..2].try_into().unwrap())
}
fn u32le(b: &[u8]) -> u32 {
    u32::from_le_bytes(b[..4].try_into().unwrap())
}

fn stamp(m: &std::fs::Metadata) -> Result<(u64, SystemTime), AudioError> {
    if !m.is_file() || m.file_type().is_symlink() || !(44..=MAX_SOURCE_BYTES).contains(&m.len()) {
        return Err(err(
            "native PCM clock requires a bounded regular WAVE (44 bytes..64 MiB)",
        ));
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if m.file_attributes() & 0x400 != 0 {
            return Err(err("native PCM clock refuses Windows reparse input"));
        }
    }
    Ok((m.len(), m.modified().map_err(io_err)?))
}
fn open(path: &Path) -> Result<(File, (u64, SystemTime)), AudioError> {
    let before = stamp(&std::fs::symlink_metadata(path).map_err(io_err)?)?;
    let mut opts = OpenOptions::new();
    opts.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        opts.custom_flags(0x00200000); // FILE_FLAG_OPEN_REPARSE_POINT
    }
    let f = opts.open(path).map_err(io_err)?;
    if stamp(&f.metadata().map_err(io_err)?)? != before {
        return Err(err("native PCM source changed during regular-file open"));
    }
    Ok((f, before))
}
struct Wave {
    bytes: Vec<u8>,
    data_at: usize,
    clock: Clock,
}
impl Wave {
    fn read(path: &Path, bytes: u64, digest: &str) -> Result<Self, AudioError> {
        let (mut f, before) = open(path)?;
        if before.0 != bytes {
            return Err(err("native PCM source size differs from original pin"));
        }
        super::reserve_audio(bytes as usize)?;
        let mut raw = vec![0; bytes as usize];
        let mut sha = crate::deps::Sha256::new();
        for block in raw.chunks_mut(65536) {
            crate::guard::check();
            f.read_exact(block).map_err(io_err)?;
            sha.update(block);
        }
        let mut extra = [0u8; 1];
        if f.read(&mut extra).map_err(io_err)? != 0
            || stamp(&f.metadata().map_err(io_err)?)? != before
            || stamp(&std::fs::symlink_metadata(path).map_err(io_err)?)? != before
        {
            return Err(err("native PCM source changed during bounded read"));
        }
        if sha.finish_hex() != digest {
            return Err(err("native PCM content identity mismatch (source SHA256)"));
        }
        Self::parse(raw, digest.to_owned())
    }
    fn parse(raw: Vec<u8>, sha256: String) -> Result<Self, AudioError> {
        if raw.len() < 44
            || &raw[..4] != b"RIFF"
            || &raw[8..12] != b"WAVE"
            || u32le(&raw[4..]) as u64 + 8 != raw.len() as u64
        {
            return Err(err("native PCM clock requires a size-consistent RIFF WAVE"));
        }
        let mut pos = 12usize;
        let mut fmt = None;
        let mut data = None;
        let mut fact = None;
        let mut chunks = 0;
        while pos < raw.len() {
            crate::guard::check();
            chunks += 1;
            if chunks > 1024 || raw.len() - pos < 8 {
                return Err(err("native PCM WAVE chunk framing"));
            }
            let tag = &raw[pos..pos + 4];
            let n = u32le(&raw[pos + 4..]) as usize;
            let at = pos + 8;
            pos = at
                .checked_add(n)
                .and_then(|x| x.checked_add(n & 1))
                .filter(|x| *x <= raw.len())
                .ok_or_else(|| err("native PCM WAVE chunk exceeds file"))?;
            let v = &raw[at..at + n];
            match tag {
                b"fmt " if fmt.is_none() && matches!(n, 16 | 18 | 40) => fmt = Some(v),
                b"data" if data.is_none() && fmt.is_some() && n > 0 => data = Some((at, n)),
                b"fact" if fact.is_none() && n == 4 => fact = Some(u32le(v) as u64),
                b"fmt " | b"data" | b"fact" => {
                    return Err(err(
                        "duplicate or malformed native PCM format/data/fact chunk",
                    ));
                }
                b"bext" | b"iXML" | b"JUNK" | b"PAD " | b"axml" | b"cue " => {}
                b"LIST" if n >= 4 && matches!(&v[..4], b"INFO" | b"adtl") => {}
                _ => {
                    return Err(err(
                        "unsupported structural WAVE chunk in certified native PCM clock",
                    ));
                }
            }
        }
        let fmt = fmt.ok_or_else(|| err("native PCM WAVE missing fmt"))?;
        let (at, n) = data.ok_or_else(|| err("native PCM WAVE missing data"))?;
        let channels = u16le(&fmt[2..]);
        let rate = u32le(&fmt[4..]);
        let bits = u16le(&fmt[14..]);
        let tag = u16le(fmt);
        let float = if tag == 0xfffe {
            if fmt.len() != 40
                || u16le(&fmt[16..]) != 22
                || u16le(&fmt[18..]) != bits
                || !matches!((channels, u32le(&fmt[20..])), (1, 0 | 4) | (2, 3))
            {
                return Err(err("unsupported native PCM WAVEFORMATEXTENSIBLE layout"));
            }
            match &fmt[24..40] {
                s if s == PCM_GUID => false,
                s if s == FLOAT_GUID => true,
                _ => return Err(err("unsupported native PCM WAVE subtype")),
            }
        } else {
            if !(fmt.len() == 16 || fmt.len() == 18 && u16le(&fmt[16..]) == 0)
                || !matches!(tag, 1 | 3)
            {
                return Err(err("native PCM clock requires integer PCM or float32 WAVE"));
            }
            tag == 3
        };
        if !matches!(rate, 48000 | 96000)
            || !matches!(channels, 1 | 2)
            || (float && bits != 32)
            || (!float && !matches!(bits, 16 | 24 | 32))
        {
            return Err(err(
                "native PCM clock supports 48/96 kHz mono/stereo PCM16/24/32 or float32",
            ));
        }
        let align = channels as usize * (bits as usize / 8);
        let frames = (n / align) as u64;
        if u16le(&fmt[12..]) as usize != align
            || u32le(&fmt[8..]) as usize != rate as usize * align
            || n % align != 0
            || frames == 0
            || frames > MAX_SOURCE_SECONDS * u64::from(rate)
            || fact.is_some_and(|v| v != frames)
        {
            return Err(err(
                "native PCM WAVE exact alignment/frame count invalid or exceeds 120 seconds",
            ));
        }
        if float {
            for block in raw[at..at + n].chunks(65536) {
                crate::guard::check();
                if block
                    .chunks_exact(4)
                    .any(|w| !f32::from_le_bytes(w.try_into().unwrap()).is_finite())
                {
                    return Err(err("nonfinite native float PCM"));
                }
            }
        }
        let clock = Clock {
            rate,
            channels,
            bits,
            float,
            frames,
            bytes: raw.len() as u64,
            sha256,
            kernel: KERNEL.into(),
        };
        Ok(Self {
            bytes: raw,
            data_at: at,
            clock,
        })
    }
    fn frame(&self, frame: usize) -> [f64; 2] {
        let width = self.clock.bits as usize / 8;
        let at = self.data_at + frame * self.clock.channels as usize * width;
        let word = |p: usize| {
            let b = &self.bytes[p..p + width];
            match (self.clock.float, width) {
                (true, 4) => f32::from_le_bytes(b.try_into().unwrap()) as f64,
                (false, 2) => i16::from_le_bytes(b.try_into().unwrap()) as f64 / 32768.,
                (false, 3) => {
                    i32::from_le_bytes([b[0], b[1], b[2], if b[2] & 128 != 0 { 255 } else { 0 }])
                        as f64
                        / 8388608.
                }
                (false, 4) => i32::from_le_bytes(b.try_into().unwrap()) as f64 / 2147483648.,
                _ => unreachable!(),
            }
        };
        let l = word(at);
        if self.clock.channels == 2 {
            [l, word(at + width)]
        } else {
            [l * std::f64::consts::FRAC_1_SQRT_2; 2]
        }
    }
}

/// Admit only representational roundoff on the named exact integer lattice.
/// A genuine sub-sample edit is never rounded to the nearest mixer frame.
pub(crate) fn samples(seconds: f64, rate: u32) -> Result<u64, AudioError> {
    let n = super::snap_sample(seconds * f64::from(rate));
    if !n.is_finite() || n < 0. || n > 86400. * f64::from(rate) || n != n.round() {
        return Err(err(format!(
            "native PCM clip requires an exact {rate} Hz sample lattice"
        )));
    }
    Ok(n as u64)
}
fn valid_clock(c: &Clock) -> bool {
    c.kernel == KERNEL
        && matches!(c.rate, 48000 | 96000)
        && matches!(c.channels, 1 | 2)
        && (if c.float {
            c.bits == 32
        } else {
            matches!(c.bits, 16 | 24 | 32)
        })
        && c.frames > 0
        && c.frames <= MAX_SOURCE_SECONDS * u64::from(c.rate)
        && (44..=MAX_SOURCE_BYTES).contains(&c.bytes)
        && c.frames
            .checked_mul(u64::from(c.bits / 8 * c.channels))
            .is_some_and(|n| n <= c.bytes - 44)
        && c.sha256.len() == 64
        && c.sha256
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}
fn bounds(c: &Clip, clock: &Clock) -> Result<(usize, usize), AudioError> {
    let a = &c.audio;
    if !valid_clock(clock)
        || a.tempo_conform.is_some()
        || !matches!(c.source, Source::Media { .. })
        || c.speed != 1.
        || c.speed_curve.is_some()
        || c.analytic_speed_curve.is_some()
        || c.time_remap.is_some()
        || c.reverse_picture.is_some()
        || !matches!(c.time_mode, TimeMode::Normal)
        || c.transition_in.is_some()
        || a.lead != 0.
        || a.tail != 0.
        || a.reverse
        || a.pitch != 0.
        || a.highpass != 0.
        || a.lowpass != 0.
        || a.denoise != 0.
        || a.compress
        || a.echo != 0.
        || a.speech_level != 0.
        || !a.effects.is_empty()
    {
        return Err(err(
            "native PCM clock requires forward, straight audio-only edit without temporal audio processing, split offsets or transitions",
        ));
    }
    let _ = samples(c.start, SR as u32)?;
    let count = samples(c.duration, SR as u32)?;
    let first = samples(c.in_point, clock.rate)?;
    let step = u64::from(clock.rate) / SR as u64;
    if count == 0
        || count
            .checked_mul(step)
            .and_then(|n| first.checked_add(n))
            .is_none_or(|end| end > clock.frames)
    {
        return Err(err(
            "native PCM source edit exceeds exact native sample extent",
        ));
    }
    Ok((first as usize, count as usize))
}
fn i0(x: f64) -> f64 {
    let mut term = 1.;
    let mut sum = 1.;
    for k in 1..=80 {
        term *= x * x / (4. * (k * k) as f64);
        sum += term;
        if term < 1e-18 * sum {
            break;
        }
    }
    sum
}
/// 257 taps, 22.5 kHz cutoff at 96 kHz, Kaiser beta 10.5.
/// Coefficients are symmetric f64, normalized for unity DC. The kernel
/// is centred on each exact integer native address, no FIR group delay.
fn kernel() -> &'static [f64; RADIUS + 1] {
    static COEFFICIENTS: OnceLock<[f64; RADIUS + 1]> = OnceLock::new();
    COEFFICIENTS.get_or_init(|| {
        let fc = 22500. / 96000.;
        let beta = 10.5;
        let denominator = i0(beta);
        let mut h = [0.; RADIUS + 1];
        for (i, v) in h.iter_mut().enumerate() {
            let t = i as f64;
            let sinc = if i == 0 {
                2. * fc
            } else {
                (2. * std::f64::consts::PI * fc * t).sin() / (std::f64::consts::PI * t)
            };
            *v = sinc * i0(beta * (1. - (t / RADIUS as f64).powi(2)).max(0.).sqrt()) / denominator;
        }
        let dc = h[0] + 2. * h[1..].iter().sum::<f64>();
        for v in &mut h {
            *v /= dc;
        }
        h
    })
}
/// Scalar source for an explicitly mapped discrete speaker bed. Never use the
/// legacy mono-to-stereo -3 dB coefficient, or round source audio to f32 before
/// summing separate microphones. Samples are decoded from the same verified
/// guarded immutable byte image as the legacy path.
pub(crate) struct MonoBedSource(Wave);
impl MonoBedSource {
    pub(crate) fn load(path: &Path, clock: &Clock) -> Result<Self, String> {
        let wave = Wave::read(path, clock.bytes, &clock.sha256).map_err(|e| e.to_string())?;
        if &wave.clock != clock || clock.channels != 1 || clock.bits != 24 || clock.float {
            return Err("production bed needs a certified native mono PCM24 source".into());
        }
        Ok(Self(wave))
    }
    #[inline]
    fn word(&self, i: usize) -> f64 {
        let p = self.0.data_at + i * 3;
        let b = &self.0.bytes[p..p + 3];
        i32::from_le_bytes([b[0], b[1], b[2], if b[2] & 128 != 0 { 255 } else { 0 }]) as f64
            / 8388608.
    }
    /// Verify the *physical* inclusive tap envelope. This delivery profile
    /// refuses missing 96k handles instead of guessing what lay outside a take.
    pub(crate) fn support(clock: &Clock, first: u64, count: u64) -> Result<(u64, u64), String> {
        if count == 0
            || !valid_clock(clock)
            || clock.channels != 1
            || clock.bits != 24
            || clock.float
        {
            return Err("invalid production bed source or empty source window".into());
        }
        let step = u64::from(clock.rate / 48000);
        let radius = if step == 2 { RADIUS as u64 } else { 0 };
        let lo = first
            .checked_sub(radius)
            .ok_or("96k source lacks required leading FIR handles")?;
        let hi = (count - 1)
            .checked_mul(step)
            .and_then(|x| first.checked_add(x))
            .and_then(|x| x.checked_add(radius + 1))
            .filter(|x| *x <= clock.frames)
            .ok_or("source lacks required trailing physical samples/FIR handles")?;
        Ok((lo, hi))
    }
    pub(crate) fn sample(&self, native_center: u64) -> f64 {
        let i = native_center as usize;
        if self.0.clock.rate == 48000 {
            return self.word(i);
        }
        // Clients prove the entire tap range once through support() before evaluating.
        let h = kernel();
        let center = self.word(i);
        // Unity-DC identity: h0 + 2*sum(hj) = 1. Source words are exact
        // dyadic fractions, so the symmetric difference is exact in f64.
        // A constant or antisymmetric neighborhood must reproduce the center
        // *exactly*, including when a subsequent gain puts PCM24 on a tie.
        let mut correction = 0.;
        for (j, w) in h.iter().enumerate().skip(1) {
            correction += (self.word(i - j) + self.word(i + j) - 2. * center) * w;
        }
        center + correction
    }
}
pub(crate) fn decode(path: &str, c: &Clip) -> Result<Vec<f32>, AudioError> {
    let clock = c
        .audio
        .native_pcm_clock
        .as_ref()
        .ok_or_else(|| err("missing native PCM source clock"))?;
    let (first, count) = bounds(c, clock)?;
    let wave = Wave::read(Path::new(path), clock.bytes, &clock.sha256)?;
    if &wave.clock != clock {
        return Err(err(
            "actual native PCM clock differs from persisted source identity",
        ));
    }
    let output_bytes = count
        .checked_mul(8)
        .ok_or_else(|| err("native PCM output overflow"))?;
    if output_bytes > super::strict_audio_cap()
        || count as u64 * 2 > crate::guard::effective_limits().max_samples
    {
        return Err(AudioError::ResourceLimit(
            "native PCM output exceeds session limit".into(),
        ));
    }
    super::reserve_audio(output_bytes)?;
    let mut out = Vec::with_capacity(count * 2);
    if clock.rate == 48000 {
        for i in first..first + count {
            if i % 16384 == 0 {
                crate::guard::check();
            }
            out.extend(wave.frame(i).map(|v| v as f32));
        }
        return Ok(out);
    }
    // Gather only actual native frames touched by this cut, including FIR
    // handles on both sides. The only zero-extension is the physical file
    // edge; two adjacent clips and a cropped decode share identical taps.
    let lo = first.saturating_sub(RADIUS);
    let last = first + 2 * (count - 1);
    let hi = (last + RADIUS + 1).min(clock.frames as usize);
    let gather_bytes = (hi - lo)
        .checked_mul(16)
        .ok_or_else(|| err("native PCM FIR window overflow"))?;
    super::reserve_audio(gather_bytes)?;
    let mut src = Vec::with_capacity(hi - lo);
    for i in lo..hi {
        if i % 16384 == 0 {
            crate::guard::check();
        }
        src.push(wave.frame(i));
    }
    let at = |pos: isize| -> [f64; 2] {
        if pos < lo as isize || pos >= hi as isize {
            [0.; 2]
        } else {
            src[pos as usize - lo]
        }
    };
    let h = kernel();
    for i in 0..count {
        if i % 1024 == 0 {
            crate::guard::check();
        }
        let center = (first + 2 * i) as isize;
        let x = at(center);
        let mut y = [x[0] * h[0], x[1] * h[0]];
        for (j, w) in h.iter().enumerate().skip(1) {
            let l = at(center - j as isize);
            let r = at(center + j as isize);
            y[0] += (l[0] + r[0]) * w;
            y[1] += (l[1] + r[1]) * w;
        }
        let y = y.map(|v| v as f32);
        if y.iter().any(|v| !v.is_finite()) {
            return Err(err("native PCM FIR produced nonfinite output"));
        }
        out.extend(y);
    }
    Ok(out)
}
fn any(tracks: &[Track]) -> bool {
    let mut stack = vec![tracks];
    while let Some(ts) = stack.pop() {
        for c in ts.iter().flat_map(|t| &t.clips) {
            if c.audio.native_pcm_clock.is_some() {
                return true;
            }
            if let Source::Precomp { tracks, .. } = &c.source {
                stack.push(tracks);
            }
        }
    }
    false
}
fn canonical(p: &Project) -> bool {
    p.editorial.sequences.values().any(|s| any(&s.tracks))
        || p.editorial
            .sequence_versions
            .values()
            .flat_map(|v| v.values())
            .flat_map(|v| v.sources.values())
            .any(|s| any(&s.tracks))
}
pub(crate) fn project_has(p: &Project) -> bool {
    any(&p.tracks) || canonical(p)
}
/// Templates author operations rather than live clips. Still require a reader
/// that recognizes an explicit native-clock operation when saving them.
pub(crate) fn template_has_clock(t: &crate::ext::templates::Template) -> bool {
    fn contains(v: &Value) -> bool {
        match v {
            Value::Object(o) => {
                o.get("tool").and_then(Value::as_str) == Some("set_native_pcm_clock")
                    || o.values().any(contains)
            }
            Value::Array(a) => a.iter().any(contains),
            _ => false,
        }
    }
    t.ops.iter().any(contains)
}
pub(crate) fn schema_has(p: &Project) -> bool {
    project_has(p) || p.templates.iter().any(template_has_clock)
}

/// Confirm the current original pathname still holds every used certified
/// source after a long encode, before replacing a deliverable. Same regular
/// bounded handle, full SHA, and actual native header; no cached stat proof.
pub(crate) fn verify_current(p: &Project) -> Result<(), String> {
    if !project_has(p) {
        return Ok(());
    }
    validate_project(p)?;
    let mut seen = std::collections::BTreeSet::new();
    for t in &p.tracks {
        if crate::model::effective_mute(&p.tracks, t) {
            continue;
        }
        for c in &t.clips {
            if c.audio.mute {
                continue;
            }
            let Some(clock) = &c.audio.native_pcm_clock else {
                continue;
            };
            let Source::Media { asset } = &c.source else {
                return Err("native PCM source missing".into());
            };
            if !seen.insert(asset) {
                continue;
            }
            let path = p.resolve(
                &p.assets
                    .get(asset)
                    .ok_or("native PCM source asset missing")?
                    .path,
            );
            let wave = Wave::read(Path::new(&path), clock.bytes, &clock.sha256)
                .map_err(|e| e.to_string())?;
            if &wave.clock != clock {
                return Err("native PCM source changed before publication".into());
            }
        }
    }
    Ok(())
}
pub(crate) fn inspect_source(path: &Path, bytes: u64, sha: &str) -> Result<Clock, String> {
    Ok(Wave::read(path, bytes, sha)
        .map_err(|e| e.to_string())?
        .clock)
}
fn check_clip(p: &Project, c: &Clip, clock: &Clock) -> Result<(), AudioError> {
    bounds(c, clock)?;
    let Source::Media { asset } = &c.source else {
        return Err(err("native PCM media clip required"));
    };
    let a = p
        .assets
        .get(asset)
        .ok_or_else(|| err("native PCM source asset missing"))?;
    let pin = p
        .editorial
        .pinned_media
        .get(asset)
        .ok_or_else(|| err("native PCM clock requires original full media pin"))?;
    if a.width != 0
        || a.height != 0
        || !matches!(pin.extension.as_str(), "wav" | "wave")
        || pin.sha256 != clock.sha256
        || pin.bytes != clock.bytes
        || !c
            .props
            .get("audio_only")
            .is_some_and(|pr| pr.base == 1. && pr.keys.is_empty() && pr.expr.is_empty())
        || crate::av_link::sound_member(p, &c.id)
    {
        return Err(err(
            "native PCM clock requires pinned original audio-only WAVE, matching content identity and no split A/V link",
        ));
    }
    Ok(())
}
pub(crate) fn validate_project(p: &Project) -> Result<(), String> {
    if !project_has(p) {
        return Ok(());
    }
    if p.surround_mix.is_some() || canonical(p) {
        return Err("native PCM clock is top-level stereo editing only; surround/mastering routes and canonical nests are unsupported".into());
    }
    for c in p.tracks.iter().flat_map(|t| &t.clips) {
        if let Some(clock) = &c.audio.native_pcm_clock {
            check_clip(p, c, clock).map_err(|e| e.to_string())?;
        }
        if let Source::Precomp { tracks, .. } = &c.source {
            if any(tracks) {
                return Err(
                    "native PCM clock cannot be nested; retain exact top-level sound edits".into(),
                );
            }
        }
    }
    Ok(())
}
pub(crate) fn configure(ss: &mut crate::commands::Session, args: &Value) -> Result<Value, String> {
    let obj = args
        .as_object()
        .ok_or("native PCM clock arguments must be an object")?;
    if obj
        .keys()
        .any(|k| !matches!(k.as_str(), "clip_id" | "enabled"))
    {
        return Err("unknown native PCM clock argument".into());
    }
    let id = args["clip_id"].as_str().ok_or("clip_id required")?;
    let enabled = match args.get("enabled") {
        None => true,
        Some(v) => v.as_bool().ok_or("enabled must be boolean")?,
    };
    if !enabled {
        ss.project
            .find_clip_mut(id)
            .ok_or("clip not found")?
            .audio
            .native_pcm_clock = None;
        return Ok(json!({"clip_id":id,"enabled":false}));
    }
    let p = &ss.project;
    let c = p
        .tracks
        .iter()
        .flat_map(|t| &t.clips)
        .find(|c| c.id == id)
        .ok_or("native PCM clock requires top-level clip")?;
    let Source::Media { asset } = &c.source else {
        return Err("native PCM media clip required".into());
    };
    let a = p
        .assets
        .get(asset)
        .ok_or("native PCM source asset missing")?;
    let pin = p
        .editorial
        .pinned_media
        .get(asset)
        .ok_or("pin_original_media must first certify the original WAVE")?;
    if !matches!(pin.extension.as_str(), "wav" | "wave") {
        return Err("native PCM clock requires WAVE".into());
    }
    let path = p.resolve(&a.path);
    let wave = Wave::read(Path::new(&path), pin.bytes, &pin.sha256).map_err(|e| e.to_string())?;
    check_clip(p, c, &wave.clock).map_err(|e| e.to_string())?;
    let (first, count) = bounds(c, &wave.clock).map_err(|e| e.to_string())?;
    let clock = wave.clock;
    ss.project
        .find_clip_mut(id)
        .ok_or("clip not found")?
        .audio
        .native_pcm_clock = Some(clock.clone());
    validate_project(&ss.project)?;
    Ok(
        json!({"clip_id":id,"enabled":true,"clock":clock,"native_source_in_sample":first,"native_source_out_exclusive_sample":first+count*(clock.rate as usize/SR),"record_samples":count,"record_rate":SR,"source_bytes_changed":false,"source_pcm_transcoded":false}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn discrete_mono_symmetric_handles_preserve_pcm24_quantization_tie() {
        let center = -2689i32;
        let mut v = vec![center; 257];
        for j in 1..=128 {
            let d = ((j * 73117) % 523079) as i32;
            v[128 - j] -= d;
            v[128 + j] += d;
        }
        let bytes = v
            .iter()
            .flat_map(|v| v.to_le_bytes()[..3].to_vec())
            .collect::<Vec<_>>();
        let clock = Clock {
            rate: 96000,
            channels: 1,
            bits: 24,
            float: false,
            frames: 257,
            bytes: 816,
            sha256: "0".repeat(64),
            kernel: KERNEL.into(),
        };
        assert_eq!(MonoBedSource::support(&clock, 128, 1).unwrap(), (0, 257));
        assert!(MonoBedSource::support(&clock, 127, 1).is_err());
        assert!(MonoBedSource::support(&clock, 129, 1).is_err());
        let source = MonoBedSource(Wave {
            bytes,
            data_at: 0,
            clock,
        });
        assert_eq!(source.sample(128), center as f64 / 8388608.);
        assert_eq!(
            (source.sample(128) * (-0.5) * 8388608.).round() as i32,
            1345
        );
    }
    #[test]
    fn measured_fir_passband_stopband_and_exact_record_lattice() {
        let h = kernel();
        let response = |freq: f64| {
            h[0] + 2.
                * h.iter()
                    .enumerate()
                    .skip(1)
                    .map(|(i, w)| w * (2. * std::f64::consts::PI * freq * i as f64 / 96000.).cos())
                    .sum::<f64>()
        };
        assert!((response(0.) - 1.).abs() < 1e-14);
        for f in (0..=21000).step_by(50) {
            assert!((20. * response(f as f64).abs().log10()).abs() < 0.0001);
        }
        for f in (24000..=48000).step_by(50) {
            assert!(response(f as f64).abs() < 6e-6);
        }
        assert_eq!(samples(401. / 96000., 96000).unwrap(), 401);
        assert!(samples(401. / 96000., 48000).is_err());
    }
}
