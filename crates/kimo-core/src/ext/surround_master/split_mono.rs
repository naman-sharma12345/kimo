//! Assemble six explicitly assigned, content-pinned mono broadcast WAVs.
//! The scanner hashes headers and samples in the *same* pass. Every selected
//! channel slice is rehashed as it enters the interleave pass. A file replaced
//! or changed in place cannot silently substitute different samples, even if
//! its size, mtime and headers stay unchanged. No six-source scratch copies.
use super::super::kit::*;
use crate::deps::Sha256;
use std::{
    collections::BTreeSet,
    fs::{File, OpenOptions},
    io::{Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
};

const DAY: u64 = 48_000 * 86_400;
const META_LIMIT: u64 = 16 * 1024 * 1024;
const BLOCK: usize = 4096;
const MASKS: [u32; 6] = [1, 2, 4, 8, 512, 1024];
const PCM_GUID: [u8; 16] = [1, 0, 0, 0, 0, 0, 16, 0, 128, 0, 0, 170, 0, 56, 155, 113];
fn u16le(b: &[u8]) -> u16 {
    u16::from_le_bytes(b[..2].try_into().unwrap())
}
fn u32le(b: &[u8]) -> u32 {
    u32::from_le_bytes(b[..4].try_into().unwrap())
}
fn u64le(b: &[u8]) -> u64 {
    u64::from_le_bytes(b[..8].try_into().unwrap())
}
fn ioerr(e: std::io::Error) -> String {
    e.to_string()
}

#[derive(Clone, Copy)]
struct Window {
    first: u64,
    count: Option<u64>,
}
impl Window {
    fn select(self, total: u64) -> Result<std::ops::Range<u64>, String> {
        let end = match self.count {
            Some(n) => self.first.checked_add(n).ok_or("sample range overflow")?,
            None => total,
        };
        if self.first >= end || end > total {
            return Err("selected sample range is outside the mono recording".into());
        }
        Ok(self.first..end)
    }
}
struct Channel {
    input: File,
    frames: u64,
    reference: u64,
    selected_offset: u64,
    selected_hash: String,
}
/// All bytes consumed by this reader, including ancillary data and padding,
/// contribute to the full reviewed source-file digest.
struct Scan {
    input: File,
    digest: Sha256,
    pos: u64,
    size: u64,
}
impl Scan {
    fn read(&mut self, buf: &mut [u8]) -> Result<(), String> {
        let next = self
            .pos
            .checked_add(buf.len() as u64)
            .ok_or("BWF offset overflow")?;
        if next > self.size {
            return Err("truncated BWF chunk".into());
        }
        self.input.read_exact(buf).map_err(ioerr)?;
        self.digest.update(buf);
        self.pos = next;
        Ok(())
    }
    fn array<const N: usize>(&mut self) -> Result<[u8; N], String> {
        let mut b = [0; N];
        self.read(&mut b)?;
        Ok(b)
    }
    fn consume(&mut self, mut n: u64, mut use_bytes: impl FnMut(&[u8])) -> Result<(), String> {
        let mut buf = [0; 32 * 1024];
        while n > 0 {
            crate::guard::check();
            let k = n.min(buf.len() as u64) as usize;
            self.read(&mut buf[..k])?;
            use_bytes(&buf[..k]);
            n -= k as u64;
        }
        Ok(())
    }
}
fn format(f: &[u8], mask: u32) -> Result<(), String> {
    if !matches!(f.len(), 16 | 18 | 40)
        || u16le(&f[2..]) != 1
        || u32le(&f[4..]) != 48000
        || u32le(&f[8..]) != 144000
        || u16le(&f[12..]) != 3
        || u16le(&f[14..]) != 24
    {
        return Err("split mono requires native single-channel 48 kHz PCM24".into());
    }
    match (u16le(f), f.len()) {
        (1, 16) => Ok(()),
        (1, 18) if u16le(&f[16..]) == 0 => Ok(()),
        (0xfffe, 40)
            if u16le(&f[16..]) == 22
                && u16le(&f[18..]) == 24
                && (u32le(&f[20..]) == 0 || u32le(&f[20..]) == mask)
                && f[24..] == PCM_GUID =>
        {
            Ok(())
        }
        _ => Err("unsupported PCM24 format or mono speaker mask conflicts with assignment".into()),
    }
}

fn channel(path: &Path, pin: &str, mask: u32, w: Window) -> Result<Channel, String> {
    if !std::fs::metadata(path).map_err(ioerr)?.is_file() {
        return Err("mono BWF source is not a regular file".into());
    }
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NONBLOCK);
    }
    let input = options.open(path).map_err(ioerr)?;
    let m = input.metadata().map_err(ioerr)?;
    if !m.is_file() || !(12..=DAY * 3 + META_LIMIT).contains(&m.len()) {
        return Err("invalid or oversized mono BWF".into());
    }
    let mut scan = Scan {
        input,
        digest: Sha256::new(),
        pos: 0,
        size: m.len(),
    };
    let h = scan.array::<12>()?;
    if &h[8..] != b"WAVE" {
        return Err("source is not WAVE".into());
    }
    let ds = match &h[..4] {
        b"RIFF" if u32le(&h[4..]) as u64 == scan.size - 8 => None,
        b"RF64" if u32le(&h[4..]) == u32::MAX => {
            let d = scan.array::<36>()?;
            if &d[..4] != b"ds64"
                || u32le(&d[4..]) != 28
                || u64le(&d[8..]) != scan.size - 8
                || u32le(&d[32..]) != 0
            {
                return Err("invalid or extended split-mono RF64 ds64".into());
            }
            Some((u64le(&d[16..]), u64le(&d[24..])))
        }
        _ => return Err("split mono requires size-consistent RIFF/WAVE or RF64".into()),
    };
    let (mut seen_fmt, mut ref_time, mut payload) = (false, None, None);
    let mut metadata = scan.pos;
    for _ in 0..1024 {
        if scan.pos == scan.size {
            break;
        }
        let ch = scan.array::<8>()?;
        let raw_n = u32le(&ch[4..]);
        let n = match (&ch[..4], ds) {
            (b"data", Some((n, _))) if raw_n == u32::MAX => n,
            (b"data", Some(_)) => return Err("RF64 data size sentinel missing".into()),
            _ => raw_n as u64,
        };
        let padded = n.checked_add(n & 1).ok_or("mono chunk length overflow")?;
        if padded > scan.size - scan.pos {
            return Err("truncated mono BWF chunk or pad".into());
        }
        metadata = metadata
            .checked_add(8 + if &ch[..4] == b"data" { n & 1 } else { padded })
            .ok_or("metadata overflow")?;
        if metadata > META_LIMIT {
            return Err("oversized split-mono BWF metadata".into());
        }
        match &ch[..4] {
            b"fmt " if !seen_fmt && matches!(n, 16 | 18 | 40) => {
                let mut buf = [0; 40];
                scan.read(&mut buf[..n as usize])?;
                format(&buf[..n as usize], mask)?;
                seen_fmt = true;
            }
            b"bext" if ref_time.is_none() && n >= 602 => {
                let b = scan.array::<602>()?;
                let reference = u64le(&b[338..]);
                if u16le(&b[346..]) > 2 || reference >= DAY {
                    return Err("invalid BWF version or time reference".into());
                }
                ref_time = Some(reference);
                scan.consume(n - 602, |_| {})?;
            }
            b"data" if payload.is_none() && n > 0 && n % 3 == 0 && n / 3 <= DAY => {
                let frames = n / 3;
                if ds.is_some_and(|(_, f)| f != frames) {
                    return Err("RF64 sample count disagrees with data".into());
                }
                let span = w.select(frames)?;
                let offset = scan.pos + span.start * 3;
                let mut selected = Sha256::new();
                scan.consume(span.start * 3, |_| {})?;
                scan.consume((span.end - span.start) * 3, |b| selected.update(b))?;
                scan.consume((frames - span.end) * 3, |_| {})?;
                payload = Some((frames, offset, selected.finish_hex()));
            }
            b"LIST" if n >= 4 => {
                if &scan.array::<4>()? != b"INFO" {
                    return Err("unsupported non-INFO LIST in mono BWF".into());
                }
                scan.consume(n - 4, |_| {})?;
            }
            b"JUNK" | b"PAD " | b"iXML" | b"axml" | b"MD5 " => scan.consume(n, |_| {})?,
            _ => return Err("malformed, duplicate, or unsupported mono BWF chunk".into()),
        }
        if n & 1 == 1 {
            scan.array::<1>()?;
        }
    }
    if scan.pos != scan.size || !seen_fmt {
        return Err("excessive chunks or missing mono PCM format".into());
    }
    // Require EOF as well as an exact header size, including when a file grows
    // while the stream is read. The complete digest includes all padding.
    if scan.input.read(&mut [0]).map_err(ioerr)? != 0 || scan.digest.finish_hex() != pin {
        return Err("mono BWF no longer matches its reviewed file SHA256".into());
    }
    let (frames, selected_offset, selected_hash) = payload.ok_or("missing mono BWF data")?;
    Ok(Channel {
        input: scan.input,
        frames,
        reference: ref_time.ok_or("missing BWF time reference")?,
        selected_offset,
        selected_hash,
    })
}

/// Digest the independently reopened serialized PCM, not the in-memory buffer
/// just supplied to write(). No destination is published on any mismatch.
fn verify_output(path: &Path, head: &[u8], frames: u64, expected: &str) -> Result<(), String> {
    let mut f = File::open(path).map_err(ioerr)?;
    let bytes = frames
        .checked_mul(18)
        .ok_or("joined WAV byte count overflow")?;
    if f.metadata().map_err(ioerr)?.len() != head.len() as u64 + bytes {
        return Err("joined BWF length mismatch".into());
    }
    let mut h = vec![0; head.len()];
    f.read_exact(&mut h).map_err(ioerr)?;
    if h != head {
        return Err("joined BWF header mismatch".into());
    }
    let mut digest = Sha256::new();
    let mut buf = [0; 32 * 1024];
    let mut left = bytes;
    while left > 0 {
        crate::guard::check();
        let n = left.min(buf.len() as u64) as usize;
        f.read_exact(&mut buf[..n]).map_err(ioerr)?;
        digest.update(&buf[..n]);
        left -= n as u64;
    }
    if digest.finish_hex() != expected {
        return Err("joined PCM24 failed reopened byte verification".into());
    }
    Ok(())
}

fn assemble(
    channels: &mut [Channel],
    w: Window,
    draft: &Path,
) -> Result<(u64, u64, bool, String), String> {
    if channels.len() != 6 {
        return Err("exactly six split-mono channels required".into());
    }
    let first = &channels[0];
    let frames = first.frames;
    let reference = first.reference;
    if channels
        .iter()
        .any(|c| c.frames != frames || c.reference != reference)
    {
        return Err("mono recordings disagree on actual sample count or BWF time reference".into());
    }
    let span = w.select(frames)?;
    let count = span.end - span.start;
    let output_time = reference + span.start;
    if output_time >= DAY {
        return Err("output BWF start crosses the time-reference day".into());
    }
    let (head, rf64) = super::stems::wave_header(count, false, output_time)?;
    if super::stems::available_bytes(draft.parent().ok_or("missing staging directory")?)
        .is_some_and(|free| free < head.len() as u64 + count * 18)
    {
        return Err("insufficient space for joined BWF".into());
    }
    for c in channels.iter_mut() {
        c.input
            .seek(SeekFrom::Start(c.selected_offset))
            .map_err(ioerr)?;
    }
    let mut out = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(draft)
        .map_err(ioerr)?;
    out.write_all(&head).map_err(ioerr)?;
    let mut channel_hashes: [Sha256; 6] = std::array::from_fn(|_| Sha256::new());
    let mut all = Sha256::new();
    let mut mono = vec![0; BLOCK * 3];
    let mut packed = vec![0; BLOCK * 18];
    let mut left = count;
    while left > 0 {
        crate::guard::check();
        let n = left.min(BLOCK as u64) as usize;
        let words = &mut mono[..3 * n];
        let block = &mut packed[..18 * n];
        for (i, c) in channels.iter_mut().enumerate() {
            c.input.read_exact(words).map_err(ioerr)?;
            channel_hashes[i].update(words);
            for (frame, word) in block.chunks_exact_mut(18).zip(words.chunks_exact(3)) {
                frame[3 * i..3 * i + 3].copy_from_slice(word);
            }
        }
        out.write_all(block).map_err(ioerr)?;
        all.update(block);
        left -= n as u64;
    }
    for (d, c) in channel_hashes.into_iter().zip(channels.iter()) {
        if d.finish_hex() != c.selected_hash {
            return Err("pinned mono PCM changed during assembly; no output published".into());
        }
    }
    out.sync_all().map_err(ioerr)?;
    drop(out);
    let hash = all.finish_hex();
    verify_output(draft, &head, count, &hash)?;
    Ok((count, output_time, rf64, hash))
}

fn exact(v: Option<&Value>, key: &str) -> Result<Option<u64>, String> {
    let Some(v) = v else {
        return Ok(None);
    };
    let n = v
        .as_u64()
        .or_else(|| {
            let s = v.as_str()?;
            if s.is_empty() || s.len() > 10 || !s.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            s.parse().ok()
        })
        .filter(|&v| v <= DAY)
        .ok_or_else(|| {
            format!("{key} must be an exact nonnegative 48 kHz sample count within one day")
        })?;
    Ok(Some(n))
}
fn run(ss: &mut Session, a: &Value) -> Result<Value, String> {
    let o = a
        .as_object()
        .ok_or("split-mono arguments must be an object")?;
    if o.keys().any(|k| {
        !matches!(
            k.as_str(),
            "path" | "sources" | "start_sample" | "sample_frames"
        )
    }) {
        return Err("unknown split-mono argument".into());
    }
    let path = str_arg(a, "path")?;
    if !Path::new(path)
        .extension()
        .is_some_and(|s| s.eq_ignore_ascii_case("wav"))
    {
        return Err("joined BWF output requires new .wav path".into());
    }
    let w = Window {
        first: exact(a.get("start_sample"), "start_sample")?.unwrap_or(0),
        count: exact(a.get("sample_frames"), "sample_frames")?,
    };
    if w.count == Some(0) {
        return Err("sample_frames must be positive".into());
    }
    let defs = a["sources"]
        .as_object()
        .filter(|m| m.len() == 6)
        .ok_or("sources must name all six speakers exactly once")?;
    let mut sources = Vec::<(PathBuf, String)>::new();
    let mut unique = BTreeSet::new();
    for spk in super::NAMES {
        let item = defs
            .get(spk)
            .and_then(Value::as_object)
            .filter(|m| m.len() == 2)
            .ok_or_else(|| format!("{spk}: define path and sha256"))?;
        let src = item
            .get("path")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .ok_or("missing mono path")?;
        let pin = item
            .get("sha256")
            .and_then(Value::as_str)
            .filter(|s| {
                s.len() == 64
                    && s.bytes()
                        .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
            })
            .ok_or("expected complete lowercase mono file SHA256")?;
        let canon = std::fs::canonicalize(ss.project.resolve(src)).map_err(ioerr)?;
        if !unique.insert(canon.clone()) {
            return Err("split mono requires six separately named source files".into());
        }
        sources.push((canon, pin.to_owned()));
    }
    crate::audio::reserve_audio(BLOCK * 21 + 65536).map_err(|e| e.to_string())?;
    crate::render::staged_output::publish_new(path, |draft| {
        let mut channels = Vec::with_capacity(6);
        for (i, (src, pin)) in sources.iter().enumerate() {
            channels.push(
                channel(src, pin, MASKS[i], w).map_err(|e| format!("{}: {e}", super::NAMES[i]))?,
            );
        }
        let (count, reference, rf64, hash) = assemble(&mut channels, w, Path::new(draft))?;
        let mut report = json!({"path":path,"layout":"5.1(side)","rate":48000,"bits":24,"channel_order":super::NAMES,"container":if rf64{"RF64"}else{"WAVE"}});
        report["start_sample"] = json!(w.first);
        report["sample_frames"] = json!(count);
        report["source_time_reference_samples"] = json!(channels[0].reference);
        report["time_reference_samples"] = json!(reference);
        report["pcm24_sha256"] = json!(hash);
        report["source_file_sha256"] = json!(sources.iter().map(|(_, p)| p).collect::<Vec<_>>());
        Ok(crate::buildinfo::stamp(report))
    })
}
pub(super) fn command() -> Command {
    let source = json!({"type":"object","required":["path","sha256"],"additionalProperties":false,"properties":{
        "path":{"type":"string","description":"Existing mono BWF; relative paths resolve against the project."},
        "sha256":{"type":"string","pattern":"^[a-f0-9]{64}$","description":"Reviewed SHA256 of the complete source file."}
    }});
    let mut speakers = json!({});
    for spk in super::NAMES {
        speakers[spk] = source.clone();
    }
    let sample = json!({"oneOf":[{"type":"integer","minimum":0,"maximum":4147200000u64},{"type":"string","pattern":"^[0-9]{1,10}$"}]});
    let count = json!({"oneOf":[{"type":"integer","minimum":1,"maximum":4147200000u64},{"type":"string","pattern":"^[0-9]{1,10}$"}]});
    let mut schema = obj(
        vec![
            (
                "path",
                s("new .wav destination (never replace an existing file)"),
            ),
            (
                "sources",
                json!({"type":"object","additionalProperties":false,"required":super::NAMES,"properties":speakers}),
            ),
            ("start_sample", sample),
            ("sample_frames", count),
        ],
        &["path", "sources"],
    );
    schema["additionalProperties"] = json!(false);
    Command{name:"join_split_mono_bwf",description:"Join six pinned mono BWF recordings into an exact 5.1(side) PCM24 master. Requires separately assigned FL, FR, FC, LFE, SL, SR, 48 kHz, identical BWF time reference and native length. Optional sample-accurate crop updates the BWF start. Outputs fresh metadata, not a clone of source iXML or identifiers. Verifies actual bytes before atomic create-only publication.",mutates:false,schema,run}
}

#[cfg(test)]
mod tests {
    use super::*;
    /// Deliberately alter one reviewed sample *after* all six scans have
    /// accepted their file pins, on the same inode and without a length
    /// change. Checking size/mtime or a hash only before assembly is not
    /// enough. Exercise the real create-only publication boundary too.
    #[test]
    fn changed_sample_between_verified_read_and_delivery_never_publishes() {
        use std::sync::atomic::{AtomicU64, Ordering};
        static SERIAL: AtomicU64 = AtomicU64::new(0);
        let dir = loop {
            let p = std::env::temp_dir().join(format!(
                "kimo-split-bwf-after-pin-{}-{}",
                std::process::id(),
                SERIAL.fetch_add(1, Ordering::Relaxed)
            ));
            match std::fs::create_dir(&p) {
                Ok(()) => break p,
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => panic!("creating BWF regression fixture: {e}"),
            }
        };
        struct Cleanup(PathBuf);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
        let cleanup = Cleanup(dir);
        let d = &cleanup.0;
        let w = Window {
            first: 1,
            count: Some(2),
        };
        let mut sources = vec![];
        let mut channels = vec![];
        for (i, mask) in MASKS.into_iter().enumerate() {
            let p = d.join(format!("mono-{i}.wav"));
            let mut body = b"WAVE".to_vec();
            body.extend(b"fmt ");
            body.extend(16u32.to_le_bytes());
            for v in [1u16, 1] {
                body.extend(v.to_le_bytes());
            }
            for v in [48000u32, 144000] {
                body.extend(v.to_le_bytes());
            }
            for v in [3u16, 24] {
                body.extend(v.to_le_bytes());
            }
            body.extend(b"bext");
            body.extend(602u32.to_le_bytes());
            body.extend([0; 602]);
            body.extend(b"data");
            body.extend(12u32.to_le_bytes());
            body.extend([i as u8; 12]);
            let mut wav = b"RIFF".to_vec();
            wav.extend((body.len() as u32).to_le_bytes());
            wav.extend(body);
            std::fs::write(&p, &wav).unwrap();
            let h = crate::deps::sha256_hex(&wav);
            channels.push(channel(&p, &h, mask, w).unwrap());
            sources.push(p);
        }
        let mut f = OpenOptions::new().write(true).open(&sources[5]).unwrap();
        f.seek(SeekFrom::Start(channels[5].selected_offset))
            .unwrap();
        f.write_all(&[99]).unwrap();
        f.sync_all().unwrap();
        drop(f);
        let dst = d.join("must-not-exist.wav");
        let result = crate::render::staged_output::publish_new(dst.to_str().unwrap(), |draft| {
            assemble(&mut channels, w, Path::new(draft))
        });
        assert!(result.unwrap_err().contains("changed during assembly"));
        assert!(!dst.exists());
        assert_eq!(std::fs::read_dir(d).unwrap().count(), 6);
    }
}
