//! A strict, sound-only linked-media AAF handoff. Audio edit units are 48 kHz
//! *samples*, source offsets are native WAV sample units, never picture frames.
//! It is deliberately not a finished mix or a promise of arbitrary DAW import.
use super::{ID, notes};
use crate::ext::kit::*;
use crate::keyframe::{Ease, Key, Prop};
use crate::model::{Clip, Project, Source as KSource, TimeMode};
use craft_aaf::model::{
    CClip, CItem, CKind, CMarker, CTrack, Composition, Document, Gain, MAX_TIME, Source,
};
use craft_timeline::Report;
use craft_timeline::time::{FrameRate, TICKS_PER_SECOND, Tick};
use std::{
    collections::{BTreeMap, BTreeSet},
    io::{Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
};

const CLOCK: u32 = 48_000;
const MAX_AAF_BYTES: usize = 32 << 20;
const MAX_EDITS: usize = 20_000;
const MAX_SOURCES: usize = 4_096;
const MAX_LANES: usize = 1024;
const MAX_GAIN_POINTS: usize = 200_000;

#[path = "audio_embedded.rs"]
mod embedded;
pub(super) fn export_embedded(ss: &Session, path: &str, handles: i64) -> Result<Value, String> {
    embedded::export(ss, path, handles)
}

// ULP-only conversion: reject actual off-grid edit choices rather than move
// them to a nearby sample and claim that the handoff is exact.
fn samples(seconds: f64, rate: u32, field: &str) -> Result<i64, String> {
    let s = seconds * rate as f64;
    let rounded = s.round();
    let tol = (16. * f64::EPSILON * s.abs().max(1.)).min(1e-4);
    if !s.is_finite() || s < -tol || rounded > i64::MAX as f64 / 2. || (s - rounded).abs() > tol {
        return Err(format!(
            "{field} must be on the {rate} Hz sample lattice (got {seconds:.12}s)"
        ));
    }
    Ok(rounded as i64)
}
fn tick(n: i64, rate: u32) -> Result<Tick, String> {
    if rate == 0 || TICKS_PER_SECOND % rate as i64 != 0 {
        return Err(format!("unsupported native sample rate {rate}"));
    }
    let t = n
        .checked_mul(TICKS_PER_SECOND / rate as i64)
        .ok_or("AAF tick extent overflow")?;
    if !(0..=MAX_TIME.0).contains(&t) {
        return Err("AAF time exceeds supported extent".into());
    }
    Ok(Tick(t))
}
fn units(t: Tick, rate: u32, field: &str) -> Result<i64, String> {
    if rate == 0 || TICKS_PER_SECOND % rate as i64 != 0 {
        return Err(format!("unsupported native sample rate {rate}"));
    }
    let step = TICKS_PER_SECOND / rate as i64;
    if t.0 < 0 || t.0 > MAX_TIME.0 || t.0 % step != 0 {
        return Err(format!("{field} is not an exact {rate} Hz sample position"));
    }
    Ok(t.0 / step)
}
fn secs(t: Tick) -> f64 {
    t.0 as f64 / TICKS_PER_SECOND as f64
}
fn time(s: f64, field: &str) -> Result<Tick, String> {
    tick(samples(s, CLOCK, field)?, CLOCK)
}
fn constant(p: &Prop, value: f64) -> bool {
    p.base == value && p.keys.is_empty() && p.expr.is_empty()
}

#[derive(Clone, Debug)]
struct Wave {
    path: PathBuf,
    rate: u32,
    bits: u16,
    channels: u32,
    frames: i64,
    stamp: crate::proxy::Stamp,
}
impl Wave {
    fn length(&self) -> Result<Tick, String> {
        tick(self.frames, self.rate)
    }
    fn check_stamp(&self) -> Result<(), String> {
        if crate::proxy::stamp(&self.path)? != self.stamp {
            return Err(format!(
                "source changed while preparing AAF: {}",
                self.path.display()
            ));
        }
        Ok(())
    }
    fn source(&self, rate: FrameRate) -> Result<Source, String> {
        let path = self
            .path
            .to_str()
            .ok_or("AAF source path is not UTF-8")?
            .to_owned();
        let name = self
            .path
            .file_name()
            .and_then(|p| p.to_str())
            .ok_or("invalid WAV name")?
            .to_owned();
        Ok(Source {
            key: path.clone(),
            name,
            kind: CKind::Sound,
            path: Some(path),
            channel: None,
            channels: self.channels,
            file_channels: self.channels,
            width: 0,
            height: 0,
            frame_rate: rate,
            sample_rate: self.rate,
            bits: self.bits,
            length: self.length()?,
            offset: Tick::ZERO,
            start_tc: None,
            tc_rate: rate,
            embedded: None,
            markers: vec![],
            nested: None,
        })
    }
    fn verify_descriptor(&self, s: &Source) -> Result<(), String> {
        if s.kind != CKind::Sound
            || s.channel.is_some()
            || s.nested.is_some()
            || s.embedded.is_some()
            || s.offset != Tick::ZERO
            || s.sample_rate != self.rate
            || s.channels != self.channels
            || s.file_channels != self.channels
            || s.bits != self.bits
            || s.length != self.length()?
        {
            return Err(format!(
                "AAF descriptor does not match original PCM WAV: {}",
                self.path.display()
            ));
        }
        Ok(())
    }
}

// Shared native sample geometry; embedded export rechecks this on the
// authoritative full-hash byte stream, not on an earlier probe alone.
fn parse_wave_fmt(f: &[u8]) -> Result<(u32, u32, u16, u32), String> {
    if !(16..=4096).contains(&f.len()) {
        return Err("invalid WAV fmt length".into());
    }
    let u16at = |i: usize| u16::from_le_bytes(f[i..i + 2].try_into().unwrap());
    let u32at = |i: usize| u32::from_le_bytes(f[i..i + 4].try_into().unwrap());
    let tag = u16at(0);
    let ch = u16at(2) as u32;
    let sr = u32at(4);
    let avg = u32at(8);
    let align = u16at(12) as u32;
    let bits = u16at(14);
    if tag == 0xfffe {
        const PCM_GUID: [u8; 16] = [1, 0, 0, 0, 0, 0, 16, 0, 128, 0, 0, 170, 0, 56, 155, 113];
        if f.len() < 40
            || u16at(16) < 22
            || u16at(18) != bits
            || f[24..40] != PCM_GUID
            || !matches!((ch, u32at(20)), (1, 0 | 4) | (2, 0 | 3))
        {
            return Err("unsupported WAV extensible PCM precision/channel layout".into());
        }
    } else if tag != 1 {
        return Err("sound-post AAF requires integer PCM WAV (not compressed or float WAV)".into());
    }
    if !matches!(ch, 1 | 2)
        || !matches!(bits, 16 | 24 | 32)
        || !(8_000..=192_000).contains(&sr)
        || TICKS_PER_SECOND % sr as i64 != 0
        || align != ch * (bits as u32 / 8)
        || avg != sr.checked_mul(align).ok_or("WAV byte-rate overflow")?
    {
        return Err(
            "unsupported WAV PCM sample rate, bit depth, channel count, or block geometry".into(),
        );
    }
    Ok((ch, sr, bits, align))
}

// Read the actual RIFF directory and PCM block geometry, not the container's
// decimal duration or guessed defaults. Non-audio chunks (BWF bext, iXML,
// JUNK, LIST, etc.) are skipped without allocating their bodies.
fn wave(path: &Path) -> Result<Wave, String> {
    wave_with_policy(path, false)
}
fn wave_with_policy(path: &Path, strict_embedded: bool) -> Result<Wave, String> {
    let path = if strict_embedded {
        path.to_path_buf()
    } else {
        std::fs::canonicalize(path).map_err(|e| format!("original WAV unavailable: {e}"))?
    };
    let stamp = crate::proxy::stamp(&path)?;
    let mut file = if strict_embedded {
        embedded::open_original(&path, &stamp)?
    } else {
        std::fs::File::open(&path).map_err(|e| e.to_string())?
    };
    let mut head = [0u8; 12];
    file.read_exact(&mut head)
        .map_err(|_| "truncated WAV header")?;
    if &head[..4] != b"RIFF" || &head[8..] != b"WAVE" {
        return Err("sound-post AAF requires local RIFF PCM WAV (consolidate other media first; RF64 is not supported)".into());
    }
    let riff_end = u32::from_le_bytes(head[4..8].try_into().unwrap()) as u64 + 8;
    if riff_end < 12 || riff_end > stamp.bytes {
        return Err("truncated RIFF WAV".into());
    }
    let mut pos = 12u64;
    let mut fmt = None;
    let mut data = None;
    let mut chunks = 0;
    while pos < riff_end {
        crate::guard::check();
        chunks += 1;
        if chunks > 4096 || riff_end - pos < 8 {
            return Err("invalid/beyond-limit WAV chunk directory".into());
        }
        file.seek(SeekFrom::Start(pos)).map_err(|e| e.to_string())?;
        let mut h = [0u8; 8];
        file.read_exact(&mut h).map_err(|e| e.to_string())?;
        let len = u32::from_le_bytes(h[4..8].try_into().unwrap()) as u64;
        let next = pos + 8 + len + (len & 1);
        if next > riff_end {
            return Err("truncated WAV chunk".into());
        }
        match &h[..4] {
            b"fmt " => {
                if fmt.is_some() || !(16..=4096).contains(&len) {
                    return Err("invalid/duplicate WAV fmt".into());
                }
                let mut f = vec![0; len as usize];
                file.read_exact(&mut f).map_err(|e| e.to_string())?;
                fmt = Some(parse_wave_fmt(&f)?);
            }
            b"data" => {
                if data.replace(len).is_some() {
                    return Err("multiple WAV data chunks are unsupported".into());
                }
            }
            _ => {}
        }
        pos = next;
    }
    let (channels, rate, bits, align) = fmt.ok_or("WAV fmt chunk missing")?;
    let len = data.ok_or("WAV data chunk missing")?;
    if len == 0 || len % align as u64 != 0 {
        return Err("WAV data is not complete PCM sample frames".into());
    }
    let w = Wave {
        path,
        rate,
        bits,
        channels,
        frames: (len / align as u64) as i64,
        stamp,
    };
    if strict_embedded {
        embedded::check_original_handle(&file, &w.path, &w.stamp)?;
    } else {
        w.check_stamp()?;
    }
    w.length()?;
    Ok(w)
}
fn source_wave(path: &Path, strict_embedded: bool) -> Result<Option<Wave>, String> {
    if path.extension().is_some_and(|e| {
        e.eq_ignore_ascii_case("wav")
            || e.eq_ignore_ascii_case("wave")
            || e.eq_ignore_ascii_case("bwf")
    }) {
        return wave_with_policy(path, strict_embedded).map(Some);
    }
    // Ignore real silent video; never fabricate stereo sound from it.
    let p = path.to_str().ok_or("source path is not UTF-8")?;
    match crate::audio::source_info(p) {
        Err(crate::audio::AudioError::NoAudioTrack) => Ok(None),
        Ok(_) => Err(format!(
            "{} has audio but is not linked PCM WAV; consolidate to PCM WAV for sound-post AAF",
            path.display()
        )),
        Err(e) => Err(format!(
            "cannot verify source audio {}: {e}",
            path.display()
        )),
    }
}

// Existing AAF serializer represents linear amplitude as a signed rational
// on the 1/65536 grid. Quantize *gain only* explicitly; every edit tick stays
// exact. Preserve linear or hold envelopes (not arbitrary eased curves).
fn quantized_gain(g: f64) -> Result<f64, String> {
    if !g.is_finite() || !(0. ..=i32::MAX as f64 / 65536.).contains(&g) {
        return Err("gain outside AAF rational range".into());
    }
    Ok((g * 65536.).round() / 65536.)
}
fn envelope(
    c: &Clip,
    view: &Clip,
    lead: f64,
    track_gain: f64,
    max_error: &mut f64,
) -> Result<Option<Gain>, String> {
    let a = &c.audio;
    if c.audio.tempo_conform.is_some()
        || c.speed != 1.
        || c.retimed()
        || !matches!(c.time_mode, TimeMode::Normal)
        || a.reverse
        || a.pitch != 0.
        || a.highpass != 0.
        || a.lowpass != 0.
        || a.denoise != 0.
        || a.compress
        || a.speech_level != 0.
        || a.echo != 0.
        || !a.effects.is_empty()
        || !constant(&a.pan, 0.)
        || !constant(&a.duck_gain, 1.)
        || a.fade_in != 0.
        || a.fade_out != 0.
    {
        return Err(format!(
            "clip {} uses unrepresentable audio processing/retiming/fades; bake or remove them before linked sound-post AAF",
            c.id
        ));
    }
    if !a.volume.expr.is_empty() || a.volume.keys.len() > 4096 {
        return Err("gain expressions or oversized gain curves cannot be exported".into());
    }
    let keys = &a.volume.keys;
    if keys.windows(2).any(|w| w[1].t <= w[0].t)
        || keys
            .iter()
            .any(|k| !k.t.is_finite() || k.bez.is_some() || k.out.is_some() || k.inn.is_some())
    {
        return Err("invalid or nonlinear gain keyframes".into());
    }
    let ease = keys.first().map(|k| k.ease).unwrap_or(Ease::Linear);
    if !matches!(ease, Ease::Linear | Ease::Hold)
        || keys
            .iter()
            .take(keys.len().saturating_sub(1))
            .any(|k| k.ease != ease)
    {
        return Err("AAF gain requires uniformly linear or hold keyframes".into());
    }
    let mut q = |g: f64| -> Result<f64, String> {
        let g = g * track_gain;
        let v = quantized_gain(g)?;
        *max_error = max_error.max((v - g).abs());
        Ok(v)
    };
    if keys.len() <= 1 {
        let g = q(a.volume.at(0.))?;
        return Ok((g != 1.).then_some(Gain::Constant(g)));
    }
    let mut pts = vec![(Tick::ZERO, q(a.volume.at(-lead))?)];
    let end = time(view.duration, "audio length")?;
    for k in keys {
        let t = k.t + lead;
        // Trim the original envelope to the effective J/L sound interval.
        if t > 0. && t < view.duration {
            let kt = time(t, "gain key")?;
            if kt > Tick::ZERO && kt < end {
                if kt <= pts.last().unwrap().0 {
                    return Err("gain key sample collision".into());
                }
                pts.push((kt, q(k.v)?));
            }
        }
    }
    pts.push((end, q(a.volume.at(view.duration - lead))?));
    Ok(Some(Gain::Varying {
        linear: ease == Ease::Linear,
        points: pts,
    }))
}

struct Planned {
    doc: Document,
    waves: BTreeMap<PathBuf, Wave>,
    edits: usize,
    gain_error: f64,
    max_end: Tick,
    sequence_end: Tick,
    edit_map: Vec<Value>,
    source_assets: BTreeMap<PathBuf, BTreeSet<String>>,
    edit_rows: BTreeMap<(u32, usize), usize>,
}
fn plan(p: &Project, embedded: bool) -> Result<Planned, String> {
    // Read-only tools normally skip project admission. A direct library
    // caller can supply stale linked metadata, so prove the authoritative
    // integer A/V geometry before projecting sound clips onto the AAF lattice.
    crate::av_link::validate(p)?;
    crate::audio::native_pcm::validate_project(p)?;
    if !embedded && crate::audio::native_pcm::project_has(p) {
        return Err("certified native PCM source phase requires strict embedded AAF handoff, not legacy linked interchange".into());
    }
    if p.surround_mix.is_some() || p.master_speech_level != 0. {
        return Err("sound-post AAF is not a finished bus mix; remove active surround/master processing first".into());
    }
    if !p.fps.is_finite() || p.fps <= 0. {
        return Err("invalid picture timecode rate".into());
    }
    let rate = FrameRate::from_f64(p.fps);
    if embedded {
        // This opt-in profile must not silently turn a rounded decimal
        // timecode label into a subtly different broadcast clock.
        if rate.num <= 0 || rate.den <= 0 || rate.as_f64() != p.fps {
            return Err("embedded AAF picture rate must be exactly representable, not a rounded timecode label".into());
        }
        // Validate pins' recorded asset/dependency metadata now; their full
        // content is read only after all bounded ranges are admitted, by
        // the authoritative hash+selected-byte stream in embedded::capture.
        crate::media_pins::validate(p)?;
    }
    let mut doc = Document::default();
    let mut waves = BTreeMap::new();
    let mut source_assets = BTreeMap::<PathBuf, BTreeSet<String>>::new();
    let mut edit_rows = BTreeMap::new();
    let mut indices = BTreeMap::<PathBuf, usize>::new();
    let mut silent = BTreeSet::<PathBuf>::new();
    let mut edits = 0;
    let mut gain_error = 0f64;
    let mut gain_points = 0usize;
    let mut comp = Composition {
        name: p.name.clone(),
        aaf_mob_id: None,
        rate,
        sample_rate: CLOCK,
        width: p.width,
        height: p.height,
        start_tc: 0,
        drop: false,
        tracks: vec![],
        markers: vec![],
    };
    let mut max_end = Tick::ZERO;
    let mut edit_map = Vec::new();
    for tr in &p.tracks {
        if crate::model::effective_mute(&p.tracks, tr) {
            continue;
        }
        let gain = if let Some(m) = p.track_mix.get(&tr.id) {
            if m.pan != 0. || !m.effects.is_empty() {
                return Err(format!(
                    "track {} mixer pan/inserts cannot be represented as clip gain",
                    tr.id
                ));
            }
            10f64.powf(m.gain_db / 20.)
        } else {
            1.
        };
        let mut events = Vec::new();
        for c in &tr.clips {
            crate::guard::check();
            if c.audio.mute {
                continue;
            }
            let KSource::Media { asset } = &c.source else {
                if matches!(c.source, KSource::Precomp { .. }) {
                    return Err(
                        "nested sound must be flattened before linked sound-post AAF".into(),
                    );
                }
                continue;
            };
            if !embedded {
                crate::media_pins::verify_asset(p, asset)?;
            }
            let a = p.assets.get(asset).ok_or("missing original source asset")?;
            let source = p.resolve(&a.path);
            if crate::render::is_still_path(&source) || source.ends_with(".kimopx") {
                continue;
            }
            let path = if embedded {
                embedded::canonical_original(Path::new(&source))?
            } else {
                std::fs::canonicalize(&source)
                    .map_err(|e| format!("original media unavailable {source}: {e}"))?
            };
            let index = if let Some(&i) = indices.get(&path) {
                i
            } else {
                if silent.contains(&path) {
                    continue;
                }
                let Some(w) = source_wave(&path, embedded)? else {
                    silent.insert(path);
                    continue;
                };
                if indices.len() >= MAX_SOURCES {
                    return Err("sound-post AAF source limit exceeded".into());
                }
                let i = doc.sources.len();
                doc.sources.push(w.source(rate)?);
                waves.insert(path.clone(), w);
                indices.insert(path.clone(), i);
                i
            };
            if embedded {
                if edits >= embedded::MAX_EMBEDDED_EDITS
                    || waves.len() > embedded::MAX_EMBEDDED_SOURCES
                {
                    return Err(
                        "embedded AAF original source or edit count exceeds bounded profile".into(),
                    );
                }
                let pin = p.editorial.pinned_media.get(asset)
                    .ok_or_else(|| format!("embedded sound-post AAF requires a reviewed complete original pin for asset {asset}"))?;
                if pin.bytes != waves[&path].stamp.bytes
                    || crate::media_pins::resolved_original(p, a)? != path
                {
                    return Err("embedded sound-post AAF pinned original path/size differs from planned source".into());
                }
                source_assets
                    .entry(path.clone())
                    .or_default()
                    .insert(asset.clone());
            }
            let w = &waves[&path];
            if p.links.iter().any(|l| l.clip_id == c.id)
                || p.expr_scripts.iter().any(|e| e.clip_id == c.id)
            {
                return Err(format!(
                    "clip {} has unresolved linked/expression-driven controls",
                    c.id
                ));
            }
            if !c.audio.lead.is_finite() || !c.audio.tail.is_finite() {
                return Err("nonfinite split-audio offsets".into());
            }
            let (view, lead) = crate::audio::audio_view(c);
            let start = time(view.start, "sound record in")?;
            let len = time(view.duration, "sound duration")?;
            let end = Tick(start.0.checked_add(len.0).ok_or("sound extent overflow")?);
            if len == Tick::ZERO
                || end.0 > MAX_TIME.0
                || secs(end) > crate::guard::limits().max_duration_s
            {
                return Err("sound edit extent is empty or exceeds timeline limits".into());
            }
            let src_in = tick(samples(view.in_point, w.rate, "native source in")?, w.rate)?;
            // Kimo mixes at 48 kHz; the linked source in/out must land on
            // both its actual native clock and the mixer clock.
            if let Some(native) = &view.audio.native_pcm_clock {
                if native.rate != w.rate
                    || native.channels as u32 != w.channels
                    || native.bits != w.bits
                    || native.float
                    || native.frames != w.frames as u64
                {
                    return Err("embedded AAF source format differs from certified native integer PCM clock".into());
                }
            } else {
                units(src_in, CLOCK, "source in")?;
            }
            let src_end = Tick(
                src_in
                    .0
                    .checked_add(len.0)
                    .ok_or("source extent overflow")?,
            );
            units(src_end, w.rate, "native source out")?;
            if src_end > w.length()? {
                return Err(format!("sound edit {} exceeds native PCM extent", c.id));
            }
            let g = envelope(c, &view, lead, gain, &mut gain_error)?;
            if let Some(Gain::Varying { points, .. }) = &g {
                gain_points = gain_points
                    .checked_add(points.len())
                    .ok_or("sound-post gain point count overflow")?;
                if gain_points > MAX_GAIN_POINTS {
                    return Err("sound-post gain point limit exceeded".into());
                }
            }
            edit_map.push(json!({"clip_id":c.id,"track_id":tr.id,
                "record_start_sample":units(start,CLOCK,"record in")?,
                "record_out_exclusive_sample":units(end,CLOCK,"record out")?,
                "source_in_sample":units(src_in,w.rate,"native source in")?,
                "source_out_exclusive_sample":units(src_end,w.rate,"native source out")?,
                "source_rate":w.rate,"requested_audio_lead_seconds":c.audio.lead,
                "effective_audio_lead_seconds":lead,"requested_audio_tail_seconds":c.audio.tail,
                "effective_audio_tail_seconds":view.start+view.duration-c.start-c.duration}));
            if embedded {
                edit_map.last_mut().unwrap()["source_asset_id"] = json!(asset);
            }
            events.push((
                start,
                end,
                w.channels,
                CClip {
                    len,
                    source: index,
                    start: src_in,
                    gain: g,
                    name: c.name.clone().unwrap_or_else(|| c.id.clone()),
                },
                edits,
            ));
            edits += 1;
            if edits > MAX_EDITS {
                return Err("sound-post AAF edit limit exceeded".into());
            }
            max_end = max_end.max(end);
        }
        // An AAF sequence cannot carry overlapping source clips without a
        // transition. Kimo's sound overlaps are actual simultaneous stems,
        // so put them on separate lanes, not a guessed dissolve or trim.
        events.sort_by_key(|e| e.0);
        let mut lanes: Vec<(Tick, CTrack, Vec<(usize, usize)>)> = vec![];
        for (start, end, ch, c, row) in events {
            let available = lanes
                .iter()
                .position(|(cur, t, _)| *cur <= start && t.channels == ch);
            if available.is_none() && comp.tracks.len() + lanes.len() >= MAX_LANES {
                return Err("sound-post AAF overlap/track limit exceeded".into());
            }
            let i = available.unwrap_or_else(|| {
                let name = if tr.name.is_empty() {
                    tr.id.clone()
                } else {
                    tr.name.clone()
                };
                lanes.push((
                    Tick::ZERO,
                    CTrack {
                        kind: CKind::Sound,
                        name: format!("{name} / {}", lanes.len() + 1),
                        number: 0,
                        channels: ch,
                        items: vec![],
                    },
                    vec![],
                ));
                lanes.len() - 1
            });
            let (cursor, t, rows) = &mut lanes[i];
            if start > *cursor {
                t.items.push(CItem::Filler(start - *cursor));
            }
            if embedded {
                rows.push((t.items.len(), row));
            }
            t.items.push(CItem::Clip(c));
            *cursor = end;
        }
        for (_, mut lane, rows) in lanes {
            lane.number = comp.tracks.len() as u32 + 1;
            for (item, row) in rows {
                edit_rows.insert((lane.number, item), row);
            }
            comp.tracks.push(lane);
        }
    }
    if edits == 0 {
        return Err("no audible linked PCM WAV edit to hand off".into());
    }
    // A post session must cover the full picture runtime even when the
    // last audible edit ends earlier. As in a PCM delivery, a fractional
    // terminal picture sample is covered by one final sample (ceil); no
    // actual sound edit is moved. All sound lanes have the full extent.
    let n = p.duration() * CLOCK as f64;
    let near = n.round();
    let tol = (16. * f64::EPSILON * n.abs().max(1.)).min(1e-4);
    if !n.is_finite() || n < 0. || n > crate::guard::limits().max_duration_s * CLOCK as f64 {
        return Err("invalid picture runtime for sound-post AAF".into());
    }
    let grid_end = if (n - near).abs() <= tol {
        near
    } else {
        n.ceil()
    };
    let sequence_end = max_end.max(tick(grid_end as i64, CLOCK)?);
    for tr in &mut comp.tracks {
        let end = tr.items.iter().fold(Tick::ZERO, |sum, i| sum + i.len());
        if end < sequence_end {
            tr.items.push(CItem::Filler(sequence_end - end));
        }
    }
    // Markers remain picture-rate AAF comments; don't silently round any.
    for m in &p.markers {
        let start = time(m.time, "marker start")?;
        let duration = time(m.duration, "marker duration")?;
        for t in [start, duration] {
            let (_, exact) = craft_aaf::model::ticks_to_units(t, rate.num, rate.den);
            if !exact {
                return Err("AAF marker must also be on the picture frame grid".into());
            }
        }
        comp.markers.push(CMarker {
            start,
            duration,
            name: m.name.clone(),
            comment: String::new(),
            color: Some(m.color.clone()),
        });
    }
    doc.compositions.push(comp);
    Ok(Planned {
        doc,
        waves,
        edits,
        gain_error,
        max_end,
        sequence_end,
        edit_map,
        source_assets,
        edit_rows,
    })
}

struct Temp(PathBuf);
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}
fn install(path: &Path, bytes: &[u8], overwrite: bool) -> Result<(), String> {
    use std::sync::atomic::{AtomicU64, Ordering};
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let dir = path
        .parent()
        .filter(|q| !q.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let mut opened = None;
    for _ in 0..100 {
        let q = dir.join(format!(
            ".kimo-aaf-{}-{}.tmp",
            std::process::id(),
            SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        match std::fs::OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(&q)
        {
            Ok(f) => {
                opened = Some((Temp(q), f));
                break;
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e.to_string()),
        }
    }
    let (temp, mut file) = opened.ok_or("could not create unique AAF temporary output")?;
    file.write_all(bytes).map_err(|e| e.to_string())?;
    file.sync_all().map_err(|e| e.to_string())?;
    drop(file);
    crate::guard::check();
    if overwrite {
        std::fs::rename(&temp.0, path)
    } else {
        std::fs::hard_link(&temp.0, path)
    }
    .map_err(|e| format!("could not install AAF without partial output: {e}"))
}

pub(super) fn export(ss: &Session, path: &str, overwrite: bool) -> Result<Value, String> {
    let dest = Path::new(path);
    if !dest
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("aaf"))
    {
        return Err("sound-post destination must end in .aaf".into());
    }
    if dest.exists() && !overwrite {
        return Err("AAF destination exists; pass overwrite:true".into());
    }
    let q = plan(&ss.project, false)?;
    if let Ok(existing) = std::fs::canonicalize(dest) {
        if q.waves.contains_key(&existing) {
            return Err("AAF destination aliases an original sound file".into());
        }
    }
    crate::resource_limits::reserve(
        q.edits
            .checked_mul(16_384)
            .ok_or("AAF serialization budget overflow")?,
    )?;
    let mut report = Report::default();
    let bytes = craft_aaf::aaf::write(
        &q.doc,
        &craft_aaf::aaf::WriteOptions {
            identity: ID,
            small_sectors: false,
        },
        &mut report,
    )
    .map_err(|e| format!("AAF write failed: {e}"))?;
    if bytes.len() > MAX_AAF_BYTES || report.has_warnings() {
        return Err(format!(
            "sound-post AAF is too large or writer lost information: {report}"
        ));
    }
    // Serialize then parse before publishing. Never trust a successful
    // writer alone: verify exact sound slots, offsets and gain points.
    let mut read_report = Report::default();
    let read = craft_aaf::aaf::read(&bytes, &mut read_report)
        .map_err(|e| format!("AAF verification failed: {e}"))?;
    if !read_report.is_empty() {
        return Err(format!(
            "AAF verification reported an unsupported component: {read_report}"
        ));
    }
    verify_roundtrip(&q.doc, &read)?;
    for w in q.waves.values() {
        w.check_stamp()?;
    }
    install(dest, &bytes, overwrite)?;
    let mut messages = vec![];
    notes(&report, &mut messages);
    if !ss.project.editorial.av_links.is_empty() {
        messages.push("Persistent A/V links were validated; the AAF snapshots their current projected sound sample coordinates, not their unrounded link ticks or picture-link identity.".into());
    }
    messages.push("Source locators refer to original WAV data; BWF time-reference tags are not converted to source timecode. Audio edit positions were verified exactly; the AAF picture-rate timecode slot length can round a terminal subframe sample.".into());
    Ok(
        json!({"path":path,"format":"aaf","audio_post":true,"bytes":bytes.len(),"picture_tracks":0,
        "sound_tracks":q.doc.compositions[0].tracks.len(),"sources":q.doc.sources.len(),"clips":q.edits,
        "record_rate":CLOCK,"sound_out_exclusive_sample":units(q.max_end,CLOCK,"sound end")?,
        "sequence_out_exclusive_sample":units(q.sequence_end,CLOCK,"sequence end")?,
        "edit_map":q.edit_map,"max_gain_quantization_error":q.gain_error,
        "source_ranges_verified":true,"linked_av_groups_validated":ss.project.editorial.av_links.len(),"notes":messages,
        "contract":"linked PCM WAV, exact sound edit units, source clocks, gain; not embedded media, processed/mastered mix or picture exchange"}),
    )
}
fn verify_roundtrip(expected: &Document, actual: &Document) -> Result<(), String> {
    let ec = expected
        .compositions
        .first()
        .ok_or("missing written composition")?;
    let ac = actual
        .compositions
        .first()
        .ok_or("missing verified composition")?;
    if actual.compositions.len() != 1
        || ac.sample_rate != CLOCK
        || ac.tracks.len() != ec.tracks.len()
        || ac
            .markers
            .iter()
            .map(|m| (m.start, m.duration, &m.name))
            .collect::<Vec<_>>()
            != ec
                .markers
                .iter()
                .map(|m| (m.start, m.duration, &m.name))
                .collect::<Vec<_>>()
    {
        return Err("AAF composition verification changed tracks, sample rate or markers".into());
    }
    for (a, b) in ec.tracks.iter().zip(&ac.tracks) {
        if a.kind != b.kind
            || a.channels != b.channels
            || a.items.len() != b.items.len()
            || a.name != b.name
            || a.number != b.number
        {
            return Err("AAF sound track shape changed".into());
        }
        for (i, j) in a.items.iter().zip(&b.items) {
            match (i, j) {
                (CItem::Filler(x), CItem::Filler(y)) if x == y => {}
                (CItem::Clip(x), CItem::Clip(y)) => {
                    if x.start != y.start || x.len != y.len || x.gain != y.gain || x.name != y.name
                    {
                        return Err(
                            "AAF sound edit timing or gain changed during serialization".into()
                        );
                    }
                    let s = expected
                        .sources
                        .get(x.source)
                        .ok_or("AAF expected source index")?;
                    let t = actual
                        .sources
                        .get(y.source)
                        .ok_or("AAF verified source index")?;
                    let identity = if let Some(pcm) = &s.embedded {
                        s.path.is_none()
                            && t.path.is_none()
                            && t.name == s.name
                            && t.embedded.as_ref() == Some(pcm)
                            && t.start_tc.is_none()
                    } else {
                        let a = s.path.as_ref().and_then(|p| std::fs::canonicalize(p).ok());
                        let b = t.path.as_ref().and_then(|p| std::fs::canonicalize(p).ok());
                        a.is_some() && a == b && t.embedded.is_none()
                    };
                    if !identity
                        || s.kind != t.kind
                        || s.sample_rate != t.sample_rate
                        || s.bits != t.bits
                        || s.channels != t.channels
                        || s.file_channels != t.file_channels
                        || s.length != t.length
                        || s.offset != t.offset
                        || t.channel.is_some()
                        || t.nested.is_some()
                    {
                        return Err(
                            "AAF changed a PCM descriptor, locator or embedded essence".into()
                        );
                    }
                }
                _ => return Err("AAF sound item changed during serialization".into()),
            }
        }
    }
    Ok(())
}

fn prop(g: &Option<Gain>, len: Tick) -> Result<Prop, String> {
    match g {
        None => Ok(Prop::new(1.)),
        Some(Gain::Constant(g)) => {
            quantized_gain(*g)?;
            Ok(Prop::new(*g))
        }
        Some(Gain::Varying { linear, points }) => {
            if points.is_empty()
                || points.len() > 4096
                || points.windows(2).any(|p| p[1].0 <= p[0].0)
            {
                return Err("invalid/oversized AAF gain curve".into());
            }
            let mut p = Prop::new(points[0].1);
            for (t, v) in points {
                units(*t, CLOCK, "gain control point")?;
                quantized_gain(*v)?;
                if *t > len {
                    return Err("AAF gain point is outside sound segment".into());
                }
                p.keys.push(Key {
                    t: secs(*t),
                    v: *v,
                    ease: if *linear { Ease::Linear } else { Ease::Hold },
                    bez: None,
                    out: None,
                    inn: None,
                });
            }
            Ok(p)
        }
    }
}
struct ImportClip {
    track: usize,
    source: usize,
    start: Tick,
    len: Tick,
    offset: Tick,
    gain: Prop,
    name: String,
}
pub(super) fn import(ss: &mut Session, path: &str, a: &Value) -> Result<Value, String> {
    if ss.project.tracks.iter().any(|t| t.solo) {
        return Err("disable existing track solo before importing a new sound-post AAF".into());
    }
    let offset = time(
        a.get("start")
            .map(|v| v.as_f64().ok_or("start must be a number"))
            .transpose()?
            .unwrap_or(0.),
        "composition placement",
    )?;
    let file = std::fs::File::open(path).map_err(|e| format!("cannot read AAF: {e}"))?;
    let size = file.metadata().map_err(|e| e.to_string())?.len();
    if size > MAX_AAF_BYTES as u64 {
        return Err("sound-post AAF exceeds bounded parser limit".into());
    }
    crate::resource_limits::reserve(
        (size as usize)
            .checked_mul(16)
            .ok_or("AAF parse budget overflow")?,
    )?;
    let mut bytes = vec![];
    file.take(MAX_AAF_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.len() > MAX_AAF_BYTES {
        return Err("sound-post AAF exceeds bounded parser limit".into());
    }
    let mut report = Report::default();
    let doc = craft_aaf::aaf::read(&bytes, &mut report)
        .map_err(|e| format!("cannot parse sound-post AAF: {e}"))?;
    if !report.is_empty() {
        return Err(format!(
            "strict sound-post import refuses flattened/unsupported AAF data: {report}"
        ));
    }
    if doc.compositions.len() != 1 || !doc.nested.is_empty() {
        return Err("sound-post AAF needs a single flat composition".into());
    }
    let comp = &doc.compositions[0];
    if comp.tracks.len() > MAX_LANES {
        return Err("AAF track limit exceeded".into());
    }
    if comp.sample_rate != CLOCK {
        return Err("sound-post AAF composition must use 48 kHz audio edit units".into());
    }
    let base = Path::new(path).parent().unwrap_or(Path::new("."));
    let mut waves = BTreeMap::<usize, Wave>::new();
    let mut clips = vec![];
    let mut gain_points = 0usize;
    let mut sequence_end = Tick::ZERO;
    let mut sound_end = Tick::ZERO;
    // Prevalidate every source/range/control before allocating edit IDs.
    for (ti, t) in comp
        .tracks
        .iter()
        .enumerate()
        .filter(|(_, t)| t.kind == CKind::Sound)
    {
        let mut cursor = Tick::ZERO;
        for item in &t.items {
            crate::guard::check();
            match item{
                CItem::Filler(l)=>{units(*l,CLOCK,"sound filler")?;cursor=Tick(cursor.0.checked_add(l.0).ok_or("AAF sound extent overflow")?);}
                CItem::Transition(_)=>return Err("strict sound-post import cannot reconstruct DAW transition curves; flatten them first".into()),
                CItem::Clip(c)=>{
                    let s=doc.sources.get(c.source).ok_or("invalid AAF source index")?;
                    if !waves.contains_key(&c.source){
                        if waves.len()>=MAX_SOURCES||s.nested.is_some()||s.embedded.is_some(){return Err("unsupported AAF source (linked original PCM WAV required)".into());}
                        let raw=s.path.as_ref().ok_or("missing linked AAF source path")?;
                        if raw.contains("://"){return Err("AAF source must be a local media path".into());}
                        let p=Path::new(raw);let p=if p.is_absolute(){p.to_owned()}else{base.join(p)};
                        let w=wave(&p)?;w.verify_descriptor(s)?;waves.insert(c.source,w);
                    }
                    let w=&waves[&c.source];
                    if t.channels!=w.channels{return Err("AAF track/source channel mapping is unsupported".into());}
                    units(c.start,w.rate,"native source in")?;units(c.start,CLOCK,"source in")?;
                    units(c.len,CLOCK,"sound length")?;
                    let out=Tick(c.start.0.checked_add(c.len.0).ok_or("AAF source extent overflow")?);
                    units(out,w.rate,"native source out")?;
                    if c.len==Tick::ZERO||out>w.length()?{return Err("AAF sound clip extends beyond linked PCM extent".into());}
                    let start=Tick(cursor.0.checked_add(offset.0).ok_or("AAF placement overflow")?);
                    cursor=Tick(cursor.0.checked_add(c.len.0).ok_or("AAF record extent overflow")?);
                    sound_end=sound_end.max(cursor);
                    if secs(start)+secs(c.len)>crate::guard::limits().max_duration_s{return Err("AAF sound clip exceeds timeline duration limit".into());}
                    let gain=prop(&c.gain,c.len)?;
                    gain_points=gain_points.checked_add(gain.keys.len()).ok_or("AAF gain point count overflow")?;
                    if gain_points>MAX_GAIN_POINTS{return Err("AAF gain point limit exceeded".into());}
                    clips.push(ImportClip{track:ti,source:c.source,start,len:c.len,offset:c.start,gain,name:c.name.clone()});
                    if clips.len()>MAX_EDITS{return Err("sound-post AAF edit limit exceeded".into());}
                }
            }
            units(cursor, CLOCK, "record position")?;
        }
        sequence_end = sequence_end.max(cursor);
    }
    let placed_end = Tick(
        sequence_end
            .0
            .checked_add(offset.0)
            .ok_or("AAF placement extent overflow")?,
    );
    if secs(placed_end) > crate::guard::limits().max_duration_s {
        return Err("AAF sequence exceeds timeline limits".into());
    }
    if clips.is_empty() {
        return Err("AAF contains no supported sound clips".into());
    }
    let markers: Vec<_> = comp
        .markers
        .iter()
        .map(|m| {
            units(m.start, CLOCK, "marker start")?;
            units(m.duration, CLOCK, "marker duration")?;
            Ok(json!({"time":secs(m.start)+secs(offset),"duration":secs(m.duration),"name":m.name}))
        })
        .collect::<Result<_, String>>()?;
    let mut assets = BTreeMap::<PathBuf, String>::new();
    let mut tracks = BTreeMap::<usize, String>::new();
    let mut made = vec![];
    for c in clips {
        let w = &waves[&c.source];
        let asset = if let Some(id) = assets.get(&w.path) {
            id.clone()
        } else {
            let r = crate::commands::dispatch_nested(ss, "import_media", &json!({"path":w.path}))?;
            let id = r["asset_id"]
                .as_str()
                .ok_or("import_media returned no asset")?
                .to_owned();
            assets.insert(w.path.clone(), id.clone());
            id
        };
        let tid = if let Some(id) = tracks.get(&c.track) {
            id.clone()
        } else {
            let r = crate::commands::dispatch_nested(
                ss,
                "add_track",
                &json!({"name":comp.tracks[c.track].name}),
            )?;
            let id = r["track_id"]
                .as_str()
                .ok_or("add_track returned no track")?
                .to_owned();
            tracks.insert(c.track, id.clone());
            id
        };
        let r = crate::commands::dispatch_nested(
            ss,
            "add_audio_clip",
            &json!({"asset_id":asset,"track_id":tid,
            "start":secs(c.start),"duration":secs(c.len),"in_point":secs(c.offset)}),
        )?;
        let id = r["clip_id"]
            .as_str()
            .ok_or("add_audio_clip returned no clip")?;
        ss.project
            .find_clip_mut(id)
            .ok_or("imported audio clip missing")?
            .audio
            .volume = c.gain;
        made.push(json!({"clip_id":id,"source_name":c.name,"record_start_sample":units(c.start,CLOCK,"record start")?,
            "duration_samples":units(c.len,CLOCK,"duration")?,"source_in_sample":units(c.offset,w.rate,"native source in")?,"source_rate":w.rate}));
    }
    for m in &markers {
        crate::commands::dispatch_nested(ss, "add_marker", m)?;
    }
    for w in waves.values() {
        w.check_stamp()?;
    }
    Ok(
        json!({"format":"aaf","audio_post":true,"composition":comp.name,"tracks":tracks.into_values().collect::<Vec<_>>(),
        "clips":made.len(),"edit_map":made,"sources":assets.len(),"markers":markers.len(),"record_rate":CLOCK,
        "sequence_out_exclusive_sample":units(placed_end,CLOCK,"placed sequence end")?,
        "trailing_silence_samples":units(sequence_end-sound_end,CLOCK,"trailing filler")?,
        "composition_picture_rate":comp.rate.as_f64(),"composition_timecode_start_frames":comp.start_tc,"composition_drop_frame":comp.drop,
        "picture_tracks_ignored":comp.tracks.iter().filter(|t|t.kind==CKind::Picture).count(),
        "notes":["sound tracks imported as independent PCM clips; no guessed picture/sound linkage or finished master processing","leading/internal fillers determine exact clip positions; terminal filler is reported as sequence extent, not a manufactured audio clip"]}),
    )
}
