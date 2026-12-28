//! Strict recorder poly-WAVE structure and sample-byte identity. EBU Tech
//! 3285 / Tech 3306 fields, no decoder, DSP or inferred channel layout.
use crate::deps::Sha256;
use serde_json::{Value, json};
use std::{
    fs::{File, OpenOptions},
    io::{Read, Seek, SeekFrom, Write},
    path::Path,
};
const MAX_META: u64 = 16 * 1024 * 1024;
const MAX_IXML: u64 = 1024 * 1024;
const BLOCK: usize = 96 * 1024;
const PCM: [u8; 16] = [1, 0, 0, 0, 0, 0, 16, 0, 128, 0, 0, 170, 0, 56, 155, 113];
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
pub(super) fn day(rate: u32) -> u64 {
    u64::from(rate) * 86400
}
pub(super) fn open(path: &Path) -> Result<(File, u64), String> {
    if !std::fs::metadata(path).map_err(err)?.is_file() {
        return Err("production BWF must be a regular local file".into());
    }
    let mut o = OpenOptions::new();
    o.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        o.custom_flags(libc::O_NONBLOCK);
    }
    let f = o.open(path).map_err(err)?;
    let m = f.metadata().map_err(err)?;
    if !m.is_file() || !(12..=day(96000) * 24 + MAX_META).contains(&m.len()) {
        return Err("production BWF size outside supported one-day native audio bound".into());
    }
    Ok((f, m.len()))
}
struct Scan {
    f: File,
    n: u64,
    pos: u64,
    hash: Sha256,
}
impl Scan {
    fn open(path: &Path) -> Result<Self, String> {
        let (f, n) = open(path)?;
        Ok(Self {
            f,
            n,
            pos: 0,
            hash: Sha256::new(),
        })
    }
    fn read(&mut self, b: &mut [u8]) -> Result<(), String> {
        let pos = self
            .pos
            .checked_add(b.len() as u64)
            .filter(|n| *n <= self.n)
            .ok_or("truncated BWF chunk")?;
        self.f.read_exact(b).map_err(err)?;
        self.hash.update(b);
        self.pos = pos;
        Ok(())
    }
    fn fixed<const N: usize>(&mut self) -> Result<[u8; N], String> {
        let mut b = [0; N];
        self.read(&mut b)?;
        Ok(b)
    }
    fn bytes(&mut self, n: u64) -> Result<Vec<u8>, String> {
        crate::audio::reserve_audio(n as usize).map_err(|e| e.to_string())?;
        let mut b = vec![0; n as usize];
        self.read(&mut b)?;
        Ok(b)
    }
    fn consume(&mut self, mut n: u64, mut observe: impl FnMut(&[u8])) -> Result<(), String> {
        let mut b = vec![0; BLOCK];
        while n > 0 {
            crate::guard::check();
            let k = n.min(BLOCK as u64) as usize;
            self.read(&mut b[..k])?;
            observe(&b[..k]);
            n -= k as u64;
        }
        Ok(())
    }
    fn finish(mut self) -> Result<String, String> {
        if self.pos != self.n
            || self.f.metadata().map_err(err)?.len() != self.n
            || self.f.read(&mut [0]).map_err(err)? != 0
        {
            return Err("production BWF changed or was not read completely".into());
        }
        Ok(self.hash.finish_hex())
    }
}
pub(super) fn recheck(path: &Path, n: u64, sha: &str) -> Result<(), String> {
    let mut s = Scan::open(path)?;
    if s.n != n {
        return Err("BWF source length changed since inspection".into());
    }
    s.consume(n, |_| {})?;
    if s.finish()? != sha {
        return Err("BWF source identity changed since inspection".into());
    }
    Ok(())
}
#[derive(Clone)]
pub(super) struct Format {
    pub raw: Vec<u8>,
    pub channels: u16,
    pub rate: u32,
    pub mask: Option<u32>,
}
impl Format {
    pub fn align(&self) -> u64 {
        u64::from(self.channels) * 3
    }
    fn parse(b: Vec<u8>) -> Result<Self, String> {
        if !matches!(b.len(), 16 | 18 | 40) {
            return Err("unsupported production BWF PCM fmt size".into());
        }
        let c = u16le(&b[2..]);
        let rate = u32le(&b[4..]);
        let align = c.checked_mul(3).ok_or("BWF sample alignment overflow")?;
        if !(1..=8).contains(&c)
            || !matches!(rate, 48000 | 96000)
            || u16le(&b[14..]) != 24
            || u16le(&b[12..]) != align
            || u32le(&b[8..]) != rate * align as u32
        {
            return Err(
                "production BWF requires 1..8 native interleaved PCM24 channels at 48/96 kHz"
                    .into(),
            );
        }
        let mask = match (u16le(&b), b.len()) {
            (1, 16) => None,
            (1, 18) if u16le(&b[16..]) == 0 => None,
            (0xfffe, 40) if u16le(&b[16..]) == 22 && u16le(&b[18..]) == 24 && b[24..] == PCM => {
                let m = u32le(&b[20..]);
                if m != 0 && m.count_ones() != u32::from(c) {
                    return Err("BWF explicit WAVE channel mask count mismatch".into());
                }
                Some(m)
            }
            _ => return Err("unsupported native BWF PCM representation".into()),
        };
        Ok(Self {
            raw: b,
            channels: c,
            rate,
            mask,
        })
    }
}
pub(super) fn text(b: &[u8]) -> Result<String, String> {
    let n = b.iter().position(|&v| v == 0).unwrap_or(b.len());
    if b[n..].iter().any(|&v| v != 0) || b[..n].iter().any(|&v| !(32..=126).contains(&v)) {
        return Err("unsupported non-ASCII or embedded-NUL BWF text".into());
    }
    Ok(String::from_utf8(b[..n].to_vec()).unwrap())
}
pub(super) struct Bext {
    pub raw: Vec<u8>,
    pub version: u16,
    pub reference: u64,
    pub description: String,
    pub originator: String,
    pub originator_reference: String,
    pub date: String,
    pub time: String,
    pub coding: String,
}
impl Bext {
    fn parse(raw: Vec<u8>, rate: u32) -> Result<Self, String> {
        if raw.len() < 602 {
            return Err("truncated BWF bext".into());
        }
        let version = u16le(&raw[346..]);
        let reference = u64le(&raw[338..]);
        if version > 2 || reference >= day(rate) {
            return Err("BWF version or native time reference outside supported day".into());
        }
        let reserved = match version {
            0 => 348,
            1 => 412,
            _ => 422,
        };
        if raw[reserved..602].iter().any(|v| *v != 0) {
            return Err("nonzero BWF reserved fields cannot be safely transported".into());
        }
        let description = text(&raw[..256])?;
        let originator = text(&raw[256..288])?;
        let originator_reference = text(&raw[288..320])?;
        let date = text(&raw[320..330])?;
        let time = text(&raw[330..338])?;
        let history = raw[602..]
            .iter()
            .copied()
            .take_while(|v| *v != 0)
            .collect::<Vec<_>>();
        if raw[602 + history.len()..].iter().any(|&v| v != 0)
            || history
                .iter()
                .any(|&v| !(32..=126).contains(&v) && v != b'\r' && v != b'\n')
        {
            return Err("unsupported non-ASCII BWF coding history".into());
        }
        let coding = String::from_utf8(history).unwrap();
        Ok(Self {
            raw,
            version,
            reference,
            description,
            originator,
            originator_reference,
            date,
            time,
            coding,
        })
    }
    pub fn report(&self) -> Value {
        let hex = (self.version >= 1 && self.raw[348..412].iter().any(|v| *v != 0)).then(|| {
            self.raw[348..412]
                .iter()
                .map(|v| format!("{v:02x}"))
                .collect::<String>()
        });
        let loud = (self.version == 2).then(|| {
            (0..5)
                .map(|i| {
                    let k = 412 + i * 2;
                    let v = i16::from_le_bytes(self.raw[k..k + 2].try_into().unwrap());
                    let valid = if i == 1 {
                        (0..=9999).contains(&v)
                    } else {
                        (-9999..=9999).contains(&v)
                    };
                    valid.then_some(v as f64 / 100.)
                })
                .collect::<Vec<_>>()
        });
        json!({"version":self.version,"time_reference_samples":self.reference,"description":self.description,
            "originator":self.originator,"originator_reference":self.originator_reference,"origination_date":self.date,
            "origination_time":self.time,"umid_hex":hex,"loudness_metadata_lufs_lu_dbtp_momentary_short_term":loud,
            "coding_history":self.coding})
    }
    /// Deinterleave changes the declared output geometry, not the PCM words.
    /// Keep original coding history as history and append the actual mono
    /// extraction step (no invented recorder, time or material identity).
    pub fn derived_channel(
        &self,
        reference: u64,
        rate: u32,
        new_originator_reference: Option<&str>,
    ) -> Result<Vec<u8>, String> {
        let mut out = self.derived(reference, new_originator_reference)?;
        out.truncate(602);
        let mut history = self.coding.clone();
        if !history.is_empty() && !history.ends_with("\r\n") {
            history.push_str("\r\n");
        }
        history.push_str(&format!(
            "A=PCM,F={rate},W=24,M=mono,T=Kimo native channel extraction\r\n"
        ));
        if 602 + history.len() > 65536 {
            return Err("derived mono BWF coding history exceeds metadata bound".into());
        }
        out.extend(history.as_bytes());
        Ok(out)
    }
    pub fn derived(
        &self,
        reference: u64,
        new_originator_reference: Option<&str>,
    ) -> Result<Vec<u8>, String> {
        let mut b = self.raw.clone();
        b[338..346].copy_from_slice(&reference.to_le_bytes());
        b[288..320].fill(0);
        if let Some(s) = new_originator_reference {
            if s.len() > 32 {
                return Err("new BWF originator reference too long".into());
            }
            b[288..288 + s.len()].copy_from_slice(s.as_bytes());
        }
        // Do not reuse a recorder's unique material identifier or stale
        // loudness measurements for a different, shortened file.
        if self.version >= 1 {
            b[348..412].fill(0);
        }
        if self.version == 2 {
            for k in (412..422).step_by(2) {
                b[k..k + 2].copy_from_slice(&0x7fffu16.to_le_bytes());
            }
        }
        Ok(b)
    }
}
#[derive(Clone, Copy)]
pub(super) struct Crop {
    pub start: u64,
    pub count: u64,
}
impl Crop {
    fn end(self, total: u64) -> Result<u64, String> {
        self.start
            .checked_add(self.count)
            .filter(|end| self.count > 0 && *end <= total)
            .ok_or_else(|| "BWF half-open sample trim outside source".into())
    }
}
pub(super) struct Recording {
    pub bytes: u64,
    pub hash: String,
    pub rf64: bool,
    pub format: Format,
    pub bext: Bext,
    pub ixml: Option<Vec<u8>>,
    pub data_offset: u64,
    pub frames: u64,
    pub pcm_hash: String,
    pub selected_hash: Option<String>,
    pub fact: bool,
    pub blocked: Vec<String>,
    pub padding_chunks: u32,
}
pub(super) fn scan(path: &Path, crop: Option<Crop>) -> Result<Recording, String> {
    crate::audio::reserve_audio(BLOCK * 2 + 65536).map_err(|e| e.to_string())?;
    let mut s = Scan::open(path)?;
    let bytes = s.n;
    let h = s.fixed::<12>()?;
    if &h[8..] != b"WAVE" {
        return Err("not an actual native BWF WAVE file".into());
    }
    let ds = match &h[..4] {
        b"RIFF" if u32le(&h[4..]) as u64 == bytes - 8 => None,
        b"RF64" if u32le(&h[4..]) == u32::MAX => {
            let d = s.fixed::<36>()?;
            if &d[..4] != b"ds64"
                || u32le(&d[4..]) != 28
                || u64le(&d[8..]) != bytes - 8
                || u32le(&d[32..]) != 0
            {
                return Err("invalid BWF RF64 ds64 or unsupported size table".into());
            }
            Some((u64le(&d[16..]), u64le(&d[24..])))
        }
        _ => return Err("BWF requires size-consistent RIFF or RF64".into()),
    };
    let mut fmt = None::<Format>;
    let mut bext = None;
    let mut ixml = None;
    let mut data = None;
    let mut fact = None;
    let mut meta = s.pos;
    let mut blocked = vec![];
    let mut pads = 0;
    for _ in 0..1024 {
        if s.pos == bytes {
            break;
        }
        crate::guard::check();
        let h = s.fixed::<8>()?;
        let raw = u32le(&h[4..]);
        let id = &h[..4];
        let n = match (id, ds) {
            (b"data", Some((n, _))) if raw == u32::MAX => n,
            (b"data", Some(_)) => return Err("missing RF64 data sentinel".into()),
            _ => raw as u64,
        };
        let padded = n.checked_add(n & 1).ok_or("BWF chunk overflow")?;
        if padded > bytes - s.pos {
            return Err("BWF truncated native chunk or pad".into());
        }
        meta = meta
            .checked_add(8 + if id == b"data" { n & 1 } else { padded })
            .ok_or("BWF metadata overflow")?;
        if meta > MAX_META {
            return Err("BWF metadata exceeds bound".into());
        }
        match id {
            b"fmt " if fmt.is_none() && matches!(n, 16 | 18 | 40) => {
                fmt = Some(Format::parse(s.bytes(n)?)?)
            }
            b"bext" if bext.is_none() && (602..=65536).contains(&n) => bext = Some(s.bytes(n)?),
            b"iXML" if ixml.is_none() && (1..=MAX_IXML).contains(&n) => ixml = Some(s.bytes(n)?),
            b"fact" if fact.is_none() && n == 4 => fact = Some(u32le(&s.fixed::<4>()?) as u64),
            b"JUNK" | b"PAD " => {
                pads += 1;
                s.consume(n, |_| {})?;
            }
            b"data" if data.is_none() => {
                let f = fmt.as_ref().ok_or("BWF fmt must precede data")?;
                let align = f.align();
                if n == 0
                    || n % align != 0
                    || n / align > day(f.rate)
                    || ds.is_some_and(|(_, frames)| frames != n / align)
                {
                    return Err("BWF native data/sample count/clock bound mismatch".into());
                }
                let offset = s.pos;
                let frames = n / align;
                let mut hash = Sha256::new();
                let selected = if let Some(c) = crop {
                    let end = c.end(frames)?;
                    let mut selected = Sha256::new();
                    s.consume(c.start * align, |b| hash.update(b))?;
                    s.consume(c.count * align, |b| {
                        hash.update(b);
                        selected.update(b);
                    })?;
                    s.consume((frames - end) * align, |b| hash.update(b))?;
                    Some(selected.finish_hex())
                } else {
                    s.consume(n, |b| hash.update(b))?;
                    None
                };
                data = Some((offset, frames, hash.finish_hex(), selected));
            }
            b"fmt " | b"bext" | b"iXML" | b"fact" | b"data" => {
                return Err("malformed or duplicate BWF structural chunk".into());
            }
            _ => {
                blocked.push(format!("opaque RIFF chunk {}", String::from_utf8_lossy(id)));
                s.consume(n, |_| {})?;
            }
        }
        if n & 1 != 0 {
            s.fixed::<1>()?;
        }
    }
    let f = fmt.ok_or("missing native BWF fmt")?;
    let b = Bext::parse(bext.ok_or("missing mandatory BWF bext")?, f.rate)?;
    let (offset, frames, pcm_hash, selected_hash) = data.ok_or("missing native BWF PCM data")?;
    if fact.is_some_and(|n| n != frames) {
        return Err("BWF fact count inconsistent with actual native PCM".into());
    }
    Ok(Recording {
        bytes,
        hash: s.finish()?,
        rf64: ds.is_some(),
        format: f,
        bext: b,
        ixml,
        data_offset: offset,
        frames,
        pcm_hash,
        selected_hash,
        fact: fact.is_some(),
        blocked,
        padding_chunks: pads,
    })
}
fn chunk(out: &mut Vec<u8>, tag: &[u8; 4], bytes: &[u8]) -> Result<(), String> {
    let n = u32::try_from(bytes.len()).map_err(|_| "BWF metadata size overflow")?;
    out.extend(tag);
    out.extend(n.to_le_bytes());
    out.extend(bytes);
    if n & 1 != 0 {
        out.push(0);
    }
    Ok(())
}
pub(super) fn write_crop(
    source: &Path,
    dst: &Path,
    r: &Recording,
    c: Crop,
    bext: &[u8],
    ixml: Option<&[u8]>,
) -> Result<(), String> {
    c.end(r.frames)?;
    let align = r.format.align();
    let n = c.count * align;
    let mut pre = Vec::new();
    chunk(&mut pre, b"bext", bext)?;
    chunk(&mut pre, b"fmt ", &r.format.raw)?;
    if r.fact {
        let frames =
            u32::try_from(c.count).map_err(|_| "trimmed BWF fact field exceeds 32-bit count")?;
        chunk(&mut pre, b"fact", &frames.to_le_bytes())?;
    }
    let mut post = Vec::new();
    if let Some(x) = ixml {
        chunk(&mut post, b"iXML", x)?;
    }
    let riff = 4 + pre.len() as u64 + 8 + n + (n & 1) + post.len() as u64;
    let large = riff > u32::MAX as u64;
    let mut head = Vec::new();
    head.extend(if large { b"RF64" } else { b"RIFF" });
    head.extend((if large { u32::MAX } else { riff as u32 }).to_le_bytes());
    head.extend(b"WAVE");
    if large {
        head.extend(b"ds64");
        head.extend(28u32.to_le_bytes());
        head.extend((riff + 36).to_le_bytes());
        head.extend(n.to_le_bytes());
        head.extend(c.count.to_le_bytes());
        head.extend(0u32.to_le_bytes());
    }
    head.extend(pre);
    head.extend(b"data");
    head.extend((if large { u32::MAX } else { n as u32 }).to_le_bytes());
    let (mut input, size) = open(source)?;
    if size != r.bytes {
        return Err("BWF source size changed before trim".into());
    }
    input
        .seek(SeekFrom::Start(r.data_offset + c.start * align))
        .map_err(err)?;
    let mut f = File::options()
        .create_new(true)
        .write(true)
        .open(dst)
        .map_err(err)?;
    f.write_all(&head).map_err(err)?;
    let mut hash = Sha256::new();
    let mut left = n;
    let mut buf = vec![0; BLOCK];
    while left != 0 {
        crate::guard::check();
        let k = left.min(buf.len() as u64) as usize;
        let b = &mut buf[..k];
        input.read_exact(b).map_err(err)?;
        hash.update(b);
        f.write_all(b).map_err(err)?;
        left -= k as u64;
    }
    if Some(hash.finish_hex()) != r.selected_hash {
        return Err("reviewed BWF selected PCM changed before trim".into());
    }
    if n & 1 != 0 {
        f.write_all(&[0]).map_err(err)?;
    }
    f.write_all(&post).map_err(err)?;
    f.sync_all().map_err(err)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn selected_pcm_mutation_after_review_cannot_publish() {
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let dir = loop {
            let p = std::env::temp_dir().join(format!(
                "kimo-bwf-mutated-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            match std::fs::create_dir(&p) {
                Ok(()) => break p,
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => panic!("reserve BWF proof directory: {e}"),
            }
        };
        struct Cleanup(std::path::PathBuf);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
        let _owned = Cleanup(dir.clone());
        let source = dir.join("reviewed.wav");
        let mut fmt = Vec::new();
        for v in [1u16, 1] {
            fmt.extend(v.to_le_bytes());
        }
        for v in [48000u32, 144000] {
            fmt.extend(v.to_le_bytes());
        }
        for v in [3u16, 24] {
            fmt.extend(v.to_le_bytes());
        }
        let mut body = b"WAVE".to_vec();
        chunk(&mut body, b"bext", &[0; 602]).unwrap();
        chunk(&mut body, b"fmt ", &fmt).unwrap();
        chunk(&mut body, b"data", &[1, 2, 3, 4, 5, 6, 7, 8, 9]).unwrap();
        let mut h = b"RIFF".to_vec();
        h.extend((body.len() as u32).to_le_bytes());
        h.extend(body);
        std::fs::write(&source, h).unwrap();
        let window = Crop { start: 1, count: 1 };
        let reviewed = scan(&source, Some(window)).unwrap();
        let mut f = OpenOptions::new().write(true).open(&source).unwrap();
        f.seek(SeekFrom::Start(reviewed.data_offset + 3)).unwrap();
        f.write_all(&[99]).unwrap();
        f.sync_all().unwrap();
        drop(f);
        let output = dir.join("no-publish.wav");
        let new_bext = reviewed.bext.derived(1, None).unwrap();
        let result = crate::render::staged_output::publish_new(output.to_str().unwrap(), |stage| {
            write_crop(
                &source,
                Path::new(stage),
                &reviewed,
                window,
                &new_bext,
                None,
            )
        });
        assert!(result.unwrap_err().contains("selected PCM changed"));
        assert!(!output.exists());
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
    }
}
