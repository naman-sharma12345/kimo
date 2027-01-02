//! Strict importer for the engine's uncompressed kimo_surround_stems_v1
//! TAR. No general archive extraction: fixed regular member names, bounded
//! manifest and headers, checked record sizes, actual BWF time-reference
//! parsing and streaming exact native data to durable private assets.
use super::super::kit::*;
use crate::keyframe::Prop;
use crate::model::{default_props, Asset, Audio, Clip, Source, TimeMode, Track};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{File, OpenOptions},
    io::{Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc,
    },
};
const DAY: u64 = 48000 * 86400;
const MAX_MANIFEST: u64 = 1024 * 1024;
const BLOCK: usize = 4096 * 24;
const ORDER: [&str; 6] = ["FL", "FR", "FC", "LFE", "SL", "SR"];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum Encoding {
    Float32,
    Pcm24,
}
impl Encoding {
    fn align(self) -> u64 {
        if self == Self::Float32 {
            24
        } else {
            18
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
enum Container {
    WAVE,
    RF64,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum TapKind {
    PostFaderSubmix,
    PreMasterSum,
    FinalMaster,
}
#[derive(Clone, Debug, Deserialize, Serialize)]
struct Tap {
    kind: TapKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    bus_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    detector_only: Option<bool>,
}
#[derive(Clone, Debug, Deserialize, Serialize)]
struct Member {
    file: String,
    encoding: Encoding,
    container: Container,
    sample_frames: u64,
    time_reference_samples: u64,
    tap: Tap,
}
#[derive(Debug, Deserialize)]
struct Manifest {
    format: String,
    sample_rate: u32,
    channel_order: [String; 6],
    start_frame: u64,
    end_frame: u64,
    start_sample: u64,
    sample_frames: u64,
    time_reference_samples: u64,
    members: Vec<Member>,
}
#[derive(Clone, Copy, Debug)]
struct Entry {
    offset: u64,
    bytes: u64,
}
#[derive(Debug)]
struct Wave {
    header: Vec<u8>,
    data_bytes: u64,
    sample_frames: u64,
    reference: u64,
    encoding: Encoding,
    container: Container,
}
#[derive(Debug)]
struct Item {
    decl: Member,
    entry: Entry,
    wave: Wave,
}
struct Package {
    file: File,
    size: u64,
    modified: Option<std::time::SystemTime>,
    manifest: Manifest,
    items: BTreeMap<String, Item>,
}

fn stem_number(name: &str) -> Option<u8> {
    let stem = name.strip_prefix("stem-")?.strip_suffix(".wav")?;
    if stem.len() != 2 || !stem.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    stem.parse::<u8>().ok().filter(|v| (1..=16).contains(v))
}
fn allowed_name(name: &str) -> bool {
    matches!(name, "manifest.json" | "master-input.wav" | "master.wav")
        || stem_number(name).is_some()
}
fn pad_records(n: u64) -> Result<u64, String> {
    n.div_ceil(512)
        .checked_mul(512)
        .ok_or("stem TAR record size overflow".into())
}

/// Inventory only ordinary GNU members emitted by our writer. The tar crate
/// parses record sizes (including GNU large base-256 fields); no PAX, sparse,
/// link or extended-name entry is materialized, interpreted or extracted.
fn inventory(file: &mut File, total: u64) -> Result<BTreeMap<String, Entry>, String> {
    if total < 1024 || total % 512 != 0 {
        return Err("invalid stem TAR length".into());
    }
    let mut pos = 0u64;
    let mut entries = BTreeMap::new();
    loop {
        crate::guard::check();
        if pos > total - 1024 {
            return Err("stem TAR is missing its two final records".into());
        }
        file.seek(SeekFrom::Start(pos)).map_err(|e| e.to_string())?;
        let mut h = tar::Header::new_gnu();
        file.read_exact(h.as_mut_bytes())
            .map_err(|e| format!("read stem TAR header: {e}"))?;
        let raw = h.as_bytes();
        if raw.iter().all(|v| *v == 0) {
            let mut tail = [0u8; 512];
            file.read_exact(&mut tail).map_err(|e| e.to_string())?;
            if pos + 1024 != total || tail.iter().any(|v| *v != 0) {
                return Err("stem TAR has extra data or an invalid end record".into());
            }
            break;
        }
        // No extended types, including GNU sparse, are accepted. A fixed
        // record scan avoids untrusted extended-header allocations.
        if h.as_gnu().is_none() || !h.entry_type().is_file() {
            return Err(
                "stem TAR requires regular GNU members, no links or extended entries".into(),
            );
        }
        let want = h.cksum().map_err(|e| e.to_string())?;
        let got: u32 = raw
            .iter()
            .enumerate()
            .map(|(i, b)| {
                if (148..156).contains(&i) {
                    32
                } else {
                    *b as u32
                }
            })
            .sum();
        if got != want {
            return Err("stem TAR header checksum mismatch".into());
        }
        let path = h.path_bytes();
        let name = std::str::from_utf8(&path).map_err(|_| "non-ASCII stem TAR member name")?;
        // Exact allowlist, not path sanitization or flattening a malicious
        // name. It is the ONLY namespace ever used for extraction.
        if !allowed_name(name) {
            return Err(format!("disallowed stem TAR member '{name}'"));
        }
        if entries.len() >= 19 || entries.contains_key(name) {
            return Err("duplicate or excessive stem TAR members".into());
        }
        let bytes = h.entry_size().map_err(|e| e.to_string())?;
        let offset = pos.checked_add(512).ok_or("stem TAR position overflow")?;
        let next = offset
            .checked_add(pad_records(bytes)?)
            .ok_or("stem TAR entry extent overflow")?;
        if bytes == 0 || next > total - 1024 {
            return Err("invalid or truncated stem TAR member extent".into());
        }
        entries.insert(name.to_owned(), Entry { offset, bytes });
        pos = next;
    }
    Ok(entries)
}

fn le16(b: &[u8]) -> u16 {
    u16::from_le_bytes(b[..2].try_into().unwrap())
}
fn le32(b: &[u8]) -> u32 {
    u32::from_le_bytes(b[..4].try_into().unwrap())
}
fn le64(b: &[u8]) -> u64 {
    u64::from_le_bytes(b[..8].try_into().unwrap())
}
fn chunk<'a>(b: &'a [u8], pos: &mut usize, id: &[u8; 4], len: usize) -> Result<&'a [u8], String> {
    let end = pos.checked_add(8 + len).ok_or("WAVE header overflow")?;
    let v = b.get(*pos..end).ok_or("truncated stem WAVE header")?;
    if &v[..4] != id || le32(&v[4..8]) != len as u32 {
        return Err(format!(
            "unexpected stem WAVE chunk (expected {})",
            String::from_utf8_lossy(id)
        ));
    }
    *pos = end;
    Ok(&v[8..])
}
/// Independent strict WAVE/RF64 parser of the exact bounded header layout
/// emitted by the package writer. Does not reconstruct it from the manifest
/// or trust sizes/clock asserted by JSON. Data bytes are streamed later.
fn parse_wave(b: &[u8], bytes: u64) -> Result<Wave, String> {
    if b.len() < 12 || &b[8..12] != b"WAVE" {
        return Err("invalid stem WAVE header".into());
    }
    let mut pos = 12;
    let (container, ds) = match &b[..4] {
        b"RIFF" => {
            if bytes < 8 || bytes - 8 != le32(&b[4..8]) as u64 {
                return Err("stem RIFF byte count mismatch".into());
            }
            (Container::WAVE, None)
        }
        b"RF64" => {
            if le32(&b[4..8]) != u32::MAX {
                return Err("invalid RF64 size sentinel".into());
            }
            let d = chunk(b, &mut pos, b"ds64", 28)?;
            if bytes < 8 || le64(d) != bytes - 8 || le32(&d[24..28]) != 0 {
                return Err("invalid stem RF64 ds64".into());
            }
            (Container::RF64, Some((le64(&d[8..16]), le64(&d[16..24]))))
        }
        _ => return Err("stem must be WAVE or RF64".into()),
    };
    let bext = chunk(b, &mut pos, b"bext", 602)?;
    if le16(&bext[346..348]) != 0 {
        return Err("stem requires the canonical BWF-compatible time-reference header".into());
    }
    let reference = le64(&bext[338..346]);
    if reference >= DAY {
        return Err("stem BWF time reference must lie within one programme day".into());
    }
    let f = chunk(b, &mut pos, b"fmt ", 40)?;
    if le16(f) != 0xfffe
        || le16(&f[2..4]) != 6
        || le32(&f[4..8]) != 48000
        || le16(&f[16..18]) != 22
        || le32(&f[20..24]) != 0x60f
    {
        return Err("stem requires declared 48k 5.1(side) WAVEFORMATEXTENSIBLE".into());
    }
    let encoding = match &f[24..40] {
        [3, 0, 0, 0, 0, 0, 16, 0, 128, 0, 0, 170, 0, 56, 155, 113] => Encoding::Float32,
        [1, 0, 0, 0, 0, 0, 16, 0, 128, 0, 0, 170, 0, 56, 155, 113] => Encoding::Pcm24,
        _ => return Err("unsupported stem WAVE subtype".into()),
    };
    let align = encoding.align();
    let bits = if encoding == Encoding::Float32 {
        32
    } else {
        24
    };
    if le16(&f[12..14]) as u64 != align
        || le32(&f[8..12]) as u64 != 48000 * align
        || le16(&f[14..16]) != bits
        || le16(&f[18..20]) != bits
    {
        return Err("inconsistent stem WAVE sample representation".into());
    }
    let fact = if encoding == Encoding::Float32 {
        Some(le32(chunk(b, &mut pos, b"fact", 4)?))
    } else {
        None
    };
    let data = b.get(pos..pos + 8).ok_or("missing stem WAVE data header")?;
    if &data[..4] != b"data" {
        return Err("missing stem WAVE data chunk".into());
    }
    let size32 = le32(&data[4..8]);
    let data_bytes = if let Some((n, _)) = ds {
        if size32 != u32::MAX {
            return Err("invalid RF64 data size sentinel".into());
        }
        n
    } else {
        size32 as u64
    };
    pos += 8;
    if data_bytes == 0
        || data_bytes % align != 0
        || (pos as u64).checked_add(data_bytes) != Some(bytes)
    {
        return Err("stem WAVE data size/sample count mismatch".into());
    }
    let sample_frames = data_bytes / align;
    if ds.is_some_and(|(_, n)| n != sample_frames)
        || fact.is_some_and(|n| n != sample_frames.min(u32::MAX as u64) as u32)
    {
        return Err("stem WAVE fact/ds64 sample count mismatch".into());
    }
    Ok(Wave {
        header: b[..pos].to_vec(),
        data_bytes,
        sample_frames,
        reference,
        encoding,
        container,
    })
}
fn read_wave(file: &mut File, e: Entry) -> Result<Wave, String> {
    // Canonical header is <1 KiB even for RF64; do not allocate by file size.
    let mut raw = [0u8; 1024];
    let n = e.bytes.min(raw.len() as u64) as usize;
    file.seek(SeekFrom::Start(e.offset))
        .map_err(|e| e.to_string())?;
    file.read_exact(&mut raw[..n]).map_err(|e| e.to_string())?;
    parse_wave(&raw[..n], e.bytes)
}
impl Package {
    fn read(path: &Path) -> Result<Self, String> {
        // Refuse a FIFO/device before opening it. On Unix, nonblocking
        // open also protects against a path being replaced with a FIFO
        // between the preflight stat and the actual file-handle check.
        if !std::fs::metadata(path)
            .map_err(|e| format!("inspect stem package: {e}"))?
            .is_file()
        {
            return Err("stem package must be a regular file".into());
        }
        let mut options = OpenOptions::new();
        options.read(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.custom_flags(libc::O_NONBLOCK);
        }
        let mut file = options
            .open(path)
            .map_err(|e| format!("open stem package: {e}"))?;
        let meta = file.metadata().map_err(|e| e.to_string())?;
        if !meta.is_file() {
            return Err("stem package must be a regular file".into());
        }
        let size = meta.len();
        let modified = meta.modified().ok();
        let mut entries = inventory(&mut file, size)?;
        let entry = entries
            .remove("manifest.json")
            .ok_or("stem TAR missing manifest.json")?;
        if entry.bytes > MAX_MANIFEST {
            return Err("stem manifest exceeds 1 MiB safety cap".into());
        }
        // Allow parse/serde overhead only for the bounded manifest, never
        // duration-sized PCM. All WAV headers use fixed-sized reads.
        crate::audio::reserve_audio((entry.bytes as usize).saturating_mul(8))
            .map_err(|e| e.to_string())?;
        let mut raw = vec![0u8; entry.bytes as usize];
        file.seek(SeekFrom::Start(entry.offset))
            .map_err(|e| e.to_string())?;
        file.read_exact(&mut raw).map_err(|e| e.to_string())?;
        let manifest: Manifest =
            serde_json::from_slice(&raw).map_err(|e| format!("invalid stem manifest: {e}"))?;
        if manifest.format != "kimo_surround_stems_v1"
            || manifest.sample_rate != 48000
            || manifest.channel_order.iter().map(String::as_str).ne(ORDER)
            || manifest.sample_frames == 0
            || manifest.time_reference_samples >= DAY
            || manifest.start_sample > manifest.time_reference_samples
            || manifest.end_frame <= manifest.start_frame
            || manifest.members.is_empty()
            || manifest.members.len() != entries.len()
        {
            return Err("invalid stem manifest format, clock, layout or member count".into());
        }
        let mut items = BTreeMap::new();
        let mut bus_ids = BTreeSet::new();
        let mut stem_numbers = BTreeSet::new();
        for m in &manifest.members {
            crate::guard::check();
            let e = entries
                .remove(&m.file)
                .ok_or("stem manifest references missing or duplicate file")?;
            let valid = match m.tap.kind {
                TapKind::PostFaderSubmix => {
                    stem_number(&m.file).is_some()
                        && m.encoding == Encoding::Float32
                        && m.tap
                            .bus_id
                            .as_ref()
                            .is_some_and(|id| !id.is_empty() && id.len() <= 80)
                        && m.tap.detector_only.is_some()
                        && stem_numbers.insert(stem_number(&m.file).unwrap())
                        && bus_ids.insert(m.tap.bus_id.as_deref().unwrap())
                }
                TapKind::PreMasterSum => {
                    m.file == "master-input.wav"
                        && m.encoding == Encoding::Float32
                        && m.tap.bus_id.is_none()
                        && m.tap.detector_only.is_none()
                }
                TapKind::FinalMaster => {
                    m.file == "master.wav"
                        && m.encoding == Encoding::Pcm24
                        && m.tap.bus_id.is_none()
                        && m.tap.detector_only.is_none()
                }
            };
            if !valid {
                return Err(format!("invalid stem manifest tap '{}'", m.file));
            }
            let w = read_wave(&mut file, e)?;
            if w.encoding != m.encoding
                || w.container != m.container
                || w.sample_frames != m.sample_frames
                || w.reference != m.time_reference_samples
                || w.sample_frames != manifest.sample_frames
                || w.reference != manifest.time_reference_samples
            {
                return Err(format!(
                    "actual WAVE header/BWF clock differs from manifest for '{}'",
                    m.file
                ));
            }
            items.insert(
                m.file.clone(),
                Item {
                    decl: m.clone(),
                    entry: e,
                    wave: w,
                },
            );
        }
        if !entries.is_empty()
            || stem_numbers
                .iter()
                .copied()
                .ne(1..=stem_numbers.len() as u8)
        {
            return Err("unlisted stem TAR member or noncanonical stem numbering".into());
        }
        drop(bus_ids);
        let p = Self {
            file,
            size,
            modified,
            manifest,
            items,
        };
        p.unchanged()?;
        Ok(p)
    }
    fn unchanged(&self) -> Result<(), String> {
        let meta = self.file.metadata().map_err(|e| e.to_string())?;
        if meta.len() != self.size || meta.modified().ok() != self.modified {
            return Err("stem archive changed while being read".into());
        }
        Ok(())
    }
    fn original_origin(&self) -> u64 {
        self.manifest.time_reference_samples - self.manifest.start_sample
    }
    fn start(&self, origin: u64) -> Result<u64, String> {
        self.manifest
            .time_reference_samples
            .checked_sub(origin)
            .ok_or("BWF time reference is before the destination programme origin".into())
    }
    fn info(&self) -> Value {
        let members:Vec<_>=self.items.values().map(|i|json!({"file":i.decl.file,"encoding":i.wave.encoding,
            "container":i.wave.container,"sample_frames":i.wave.sample_frames,"time_reference_samples":i.wave.reference,
            "bytes":i.entry.bytes,"tap":i.decl.tap})).collect();
        json!({"archive_bytes":self.size,"sample_rate":48000,"channel_order":ORDER,"source_start_frame":self.manifest.start_frame,
            "source_end_frame":self.manifest.end_frame,"source_start_sample":self.manifest.start_sample,
            "sample_frames":self.manifest.sample_frames,"time_reference_samples":self.manifest.time_reference_samples,
            "original_project_origin_samples":self.original_origin(),"members":members,
            "payload_validated":false,"note":"Taps may overlap or be detector-only; do not sum them blindly."})
    }
    /// Stream a selected WAV exactly, checking actual header consistency and
    /// finite float data. Never invoke general TAR extraction or trust paths
    /// from the manifest. Full SHA256 identifies the extracted file bytes.
    fn copy(&mut self, name: &str, path: &Path) -> Result<String, String> {
        self.unchanged()?;
        let i = self.items.get(name).ok_or("unknown selected stem")?;
        let mut header = vec![0u8; i.wave.header.len()];
        self.file
            .seek(SeekFrom::Start(i.entry.offset))
            .map_err(|e| e.to_string())?;
        self.file
            .read_exact(&mut header)
            .map_err(|e| e.to_string())?;
        if header != i.wave.header {
            return Err("stem WAVE header changed during import".into());
        }
        if i.entry.bytes > u64::MAX / 8 {
            return Err("stem file exceeds supported hash length".into());
        }
        let mut hash = crate::deps::Sha256::new();
        let mut output = OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(path)
            .map_err(|e| e.to_string())?;
        output.write_all(&header).map_err(|e| e.to_string())?;
        hash.update(&header);
        let mut left = i.wave.data_bytes;
        let mut block = vec![0u8; BLOCK];
        while left > 0 {
            crate::guard::check();
            let n = left.min(BLOCK as u64) as usize;
            let b = &mut block[..n];
            self.file
                .read_exact(b)
                .map_err(|e| format!("truncated stem PCM: {e}"))?;
            if i.wave.encoding == Encoding::Float32
                && b.chunks_exact(4)
                    .any(|x| !f32::from_le_bytes(x.try_into().unwrap()).is_finite())
            {
                return Err(format!("nonfinite float PCM in selected stem '{name}'"));
            }
            output.write_all(b).map_err(|e| e.to_string())?;
            hash.update(b);
            left -= n as u64;
        }
        output.sync_all().map_err(|e| e.to_string())?;
        drop(output);
        self.unchanged()?;
        Ok(hash.finish_hex())
    }
}

struct Bundle {
    dir: PathBuf,
    retain: bool,
}
impl Drop for Bundle {
    fn drop(&mut self) {
        if !self.retain {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }
}
impl Bundle {
    fn new(root: &Path) -> Result<Self, String> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        for _ in 0..64 {
            let d = root.join(format!(
                "stem-bundle-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            let mut b = std::fs::DirBuilder::new();
            #[cfg(unix)]
            {
                use std::os::unix::fs::DirBuilderExt;
                b.mode(0o700);
            }
            match b.create(&d) {
                Ok(()) => {
                    return Ok(Self {
                        dir: d,
                        retain: false,
                    })
                }
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(format!("create private stem bundle: {e}")),
            }
        }
        Err("cannot allocate unique stem asset bundle".into())
    }
}
fn number(a: &Value, key: &str) -> Result<Option<u64>, String> {
    a.get(key)
        .map(|v| {
            v.as_u64()
                .or_else(|| v.as_str().and_then(|s| s.parse().ok()))
                .ok_or_else(|| format!("{key} must be an integer or decimal string"))
        })
        .transpose()
}
pub(super) fn inspect(_: &mut Session, a: &Value) -> Result<Value, String> {
    Ok(Package::read(Path::new(str_arg(a, "path")?))?.info())
}
pub(super) fn import(ss: &mut Session, a: &Value) -> Result<Value, String> {
    let mut pkg = Package::read(Path::new(str_arg(a, "path")?))?;
    let names: Vec<String> = serde_json::from_value(
        a.get("members")
            .cloned()
            .ok_or("explicit stem member selection required")?,
    )
    .map_err(|_| "members must be an array of exact stem filenames")?;
    let mut seen = BTreeSet::new();
    let mut total = 0u64;
    if names.is_empty() || names.len() > 18 {
        return Err("select 1..18 stem files".into());
    }
    for name in &names {
        if !seen.insert(name) {
            return Err("duplicate selected stem".into());
        }
        let i = pkg
            .items
            .get(name)
            .ok_or_else(|| format!("unknown selected stem '{name}'"))?;
        total = total
            .checked_add(i.entry.bytes)
            .ok_or("selected stem bytes overflow")?;
    }
    if let Some(cap) = number(a, "max_import_bytes")? {
        if cap == 0 || total > cap {
            return Err(format!(
                "selected stems require {total} bytes, max_import_bytes {cap}"
            ));
        }
    }
    let place = a.get("place_tracks").map_or(Ok(true), |v| {
        v.as_bool().ok_or("place_tracks must be boolean")
    })?;
    let origin = number(a, "project_origin_samples")?.unwrap_or_else(|| pkg.original_origin());
    if origin >= DAY {
        return Err("project_origin_samples must be within one timecode day".into());
    }
    let start = pkg.start(origin)?;
    let frames = pkg.manifest.sample_frames;
    let end = start
        .checked_add(frames)
        .ok_or("stem timeline extent overflow")?;
    let start_seconds = start as f64 / 48000.;
    let duration = frames as f64 / 48000.;
    if place {
        if end as f64 / 48000. > crate::guard::limits().max_duration_s {
            return Err("aligned stem exceeds timeline duration limit; use place_tracks:false or choose a valid destination origin".into());
        }
        if super::samples(start_seconds)? != start
            || super::samples(start_seconds + duration)? != end
        {
            return Err(
                "stem timeline coordinates cannot preserve the exact 48k sample lattice".into(),
            );
        }
    }
    // Asset store is durable and engine-owned. Never use an archive member
    // path as directory selection or allow replacing existing media.
    let root = crate::assets::store_dir(&ss.project, "surround-stems")?
        .canonicalize()
        .map_err(|e| e.to_string())?;
    if let Some(free) = super::stems::available_bytes(&root) {
        if free < total {
            return Err(format!(
                "disk_space_low: selected stems need {total} bytes, only {free} available"
            ));
        }
    }
    crate::audio::reserve_audio(BLOCK * 2).map_err(|e| e.to_string())?;
    let mut bundle = Bundle::new(&root)?;
    let mut proposed = ss.project.clone();
    let mut imported = Vec::with_capacity(names.len());
    // Plan and validate all project geometry before long copies, then
    // publish one project edit only after all selected files are complete.
    for name in &names {
        let i = &pkg.items[name];
        let path = bundle
            .dir
            .join(name)
            .to_str()
            .ok_or("stem asset path is not UTF-8")?
            .to_owned();
        let aid = proposed.gen_id("asset");
        proposed.assets.insert(
            aid.clone(),
            Asset {
                origin: Some("surround_stem_package_v1".into()),
                hash: None,
                kind: Some("audio".into()),
                id: aid.clone(),
                path: path.clone(),
                width: 0,
                height: 0,
                duration,
                fps: 0.,
                bin: None,
            },
        );
        let mut result = json!({"file":name,"asset_id":aid,"path":path,"sample_frames":frames,
            "time_reference_samples":i.wave.reference,"encoding":i.wave.encoding,"tap":i.decl.tap});
        if place {
            let tid = proposed.gen_id("track");
            let cid = proposed.gen_id("clip");
            let mut props = default_props();
            props.insert("audio_only".into(), Prop::new(1.));
            props.insert("opacity".into(), Prop::new(0.));
            let clip = Clip {
                id: cid.clone(),
                source: Source::Media { asset: aid.clone() },
                start: start_seconds,
                duration,
                in_point: 0.,
                speed: 1.,
                speed_curve: None,
                analytic_speed_curve: None,
                time_remap: None,
                speed_blend: Default::default(),
                props,
                grade_graph: None,
                effects: vec![],
                blend: "normal".into(),
                mask: None,
                time_mode: TimeMode::Normal, reverse_picture: None, native_vfr_timewarp: None,
                corners: None,
                audio: Audio::default(),
                motion_blur: 0.,
                echo: None,
                motion_path: None,
                posterize_fps: 0.,
                text_fx: None,
                parent: None,
                inherit: Default::default(),
                name: None,
                role: None,
                tags: vec![],
                transition_in: None,
            };
            let label = i
                .decl
                .tap
                .bus_id
                .as_deref()
                .unwrap_or(name)
                .chars()
                .map(|c| if c.is_control() { ' ' } else { c })
                .collect::<String>();
            let label = if i.decl.tap.detector_only == Some(true) {
                format!("Imported key: {label}")
            } else {
                format!("Imported stem: {label}")
            };
            proposed.tracks.push(Track {
                id: tid.clone(),
                clips: vec![Arc::new(clip)],
                locked: false,
                muted: true,
                solo: false,
                name: label,
            });
            result["track_id"] = json!(tid);
            result["clip_id"] = json!(cid);
            result["muted"] = json!(true);
            result["suggested_native_route"] = json!({"track_id":tid,"source":"native_5_1"});
        }
        imported.push(result);
    }
    crate::guard::check_project(&proposed, crate::guard::limits())?;
    for (name, result) in names.iter().zip(&mut imported) {
        let hash = pkg.copy(name, &bundle.dir.join(name))?;
        let id = result["asset_id"]
            .as_str()
            .ok_or("missing planned asset id")?;
        proposed
            .assets
            .get_mut(id)
            .ok_or("planned stem asset disappeared")?
            .hash = Some(hash.clone());
        result["sha256"] = json!(hash);
    }
    crate::guard::check_project(&proposed, crate::guard::limits())?;
    crate::guard::check();
    let result = json!({"imported":imported,"sample_rate":48000,"channel_order":ORDER,
        "time_reference_samples":pkg.manifest.time_reference_samples,"project_origin_samples":origin,
        "timeline_start_sample":start,"timeline_end_sample":end,"sample_frames":frames,
        "placed_on_muted_tracks":place,"selected_payloads_validated":true,
        "copied_bytes":total,"bundle":bundle.dir,
        "note":"Saved surround graph unchanged. Select explicit native 5.1 routes and unmute desired tracks only; overlapping taps, detector-only keys and reference master are not additive."});
    ss.project = proposed;
    bundle.retain = true;
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn wave(frames: u64, reference: u64, rf64: bool) -> (Vec<u8>, u64) {
        // Independently construct the canonical float WAVE headers, including
        // an RF64 fixture well beyond 4GiB without allocating PCM.
        let data = frames * 24;
        let head = 690u64 + if rf64 { 36 } else { 0 };
        let total = head + data;
        let mut b = Vec::new();
        b.extend(if rf64 { b"RF64" } else { b"RIFF" });
        b.extend((if rf64 { u32::MAX } else { (total - 8) as u32 }).to_le_bytes());
        b.extend(b"WAVE");
        if rf64 {
            b.extend(b"ds64");
            b.extend(28u32.to_le_bytes());
            b.extend((total - 8).to_le_bytes());
            b.extend(data.to_le_bytes());
            b.extend(frames.to_le_bytes());
            b.extend(0u32.to_le_bytes());
        }
        b.extend(b"bext");
        b.extend(602u32.to_le_bytes());
        let mut bext = [0u8; 602];
        bext[338..346].copy_from_slice(&reference.to_le_bytes());
        b.extend(bext);
        b.extend(b"fmt ");
        b.extend(40u32.to_le_bytes());
        b.extend(0xfffeu16.to_le_bytes());
        b.extend(6u16.to_le_bytes());
        b.extend(48000u32.to_le_bytes());
        b.extend((48000u32 * 24).to_le_bytes());
        for n in [24u16, 32, 22, 32] {
            b.extend(n.to_le_bytes());
        }
        b.extend(0x60fu32.to_le_bytes());
        b.extend([3, 0, 0, 0, 0, 0, 16, 0, 128, 0, 0, 170, 0, 56, 155, 113]);
        b.extend(b"fact");
        b.extend(4u32.to_le_bytes());
        b.extend((frames.min(u32::MAX as u64) as u32).to_le_bytes());
        b.extend(b"data");
        b.extend((if rf64 { u32::MAX } else { data as u32 }).to_le_bytes());
        assert_eq!(b.len() as u64, head);
        (b, total)
    }
    fn sample_wav(bad: bool) -> Vec<u8> {
        let (mut w, _) = wave(10, 172800123, false);
        for i in 0..10 {
            for v in [
                1.5f32,
                -0.75,
                if bad && i == 5 { f32::NAN } else { 0.125 },
                0.,
                0.5,
                -1.25,
            ] {
                w.extend(v.to_le_bytes());
            }
        }
        w
    }
    fn manifest(reference: u64) -> Value {
        json!({"format":"kimo_surround_stems_v1","sample_rate":48000,"channel_order":ORDER,
            "start_frame":1,"end_frame":2,"start_sample":123,"sample_frames":10,"time_reference_samples":reference,
            "members":[{"file":"stem-01.wav","encoding":"float32","container":"WAVE","sample_frames":10,"time_reference_samples":reference,
                "tap":{"kind":"post_fader_submix","bus_id":"../unsafe/id","detector_only":true}}]})
    }
    fn add(t: &mut tar::Builder<File>, name: &str, data: &[u8], kind: tar::EntryType) {
        let mut h = tar::Header::new_gnu();
        h.set_size(data.len() as u64);
        h.set_entry_type(kind);
        // The archive writer intentionally makes an adversarial name
        // without letting tar's path creation helper reject it first.
        let raw = h.as_mut_bytes();
        raw[..100].fill(0);
        raw[..name.len()].copy_from_slice(name.as_bytes());
        h.set_cksum();
        t.append(&h, data).unwrap();
    }
    fn write_package(path: &Path, name: &str, data: &[u8], reference: u64, kind: tar::EntryType) {
        let mut t = tar::Builder::new(File::create(path).unwrap());
        add(&mut t, name, data, kind);
        add(
            &mut t,
            "manifest.json",
            &serde_json::to_vec(&manifest(reference)).unwrap(),
            tar::EntryType::Regular,
        );
        t.finish().unwrap();
    }
    #[test]
    fn actual_headers_reference_and_unclipped_float_copy_exact() {
        let d =
            std::env::temp_dir().join(format!("kimo-stem-import-roundtrip-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let path = d.join("source.tar");
        let data = sample_wav(false);
        write_package(
            &path,
            "stem-01.wav",
            &data,
            172800123,
            tar::EntryType::Regular,
        );
        let mut p = Package::read(&path).unwrap();
        assert_eq!(p.original_origin(), 172800000);
        assert_eq!(p.start(172800000).unwrap(), 123);
        assert_eq!(p.start(172800100).unwrap(), 23);
        assert!(p.start(172800124).is_err());
        assert_eq!(p.info()["members"][0]["encoding"], "float32");
        let extracted = d.join("actual.wav");
        let hash = p.copy("stem-01.wav", &extracted).unwrap();
        assert_eq!(std::fs::read(&extracted).unwrap(), data);
        assert_eq!(hash, crate::deps::sha256_hex(&data));
        assert_eq!(f32::from_le_bytes(data[690..694].try_into().unwrap()), 1.5);
        std::fs::remove_dir_all(d).unwrap();
    }
    #[test]
    fn malicious_or_clock_forged_tar_and_nonfinite_selected_payload_refuse() {
        let d =
            std::env::temp_dir().join(format!("kimo-stem-import-malformed-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let path = d.join("bad.tar");
        let data = sample_wav(false);
        write_package(
            &path,
            "../escape.wav",
            &data,
            172800123,
            tar::EntryType::Regular,
        );
        assert!(Package::read(&path).err().unwrap().contains("disallowed"));
        write_package(
            &path,
            "stem-01.wav",
            &data,
            172800123,
            tar::EntryType::Symlink,
        );
        assert!(Package::read(&path).err().unwrap().contains("regular GNU"));
        write_package(
            &path,
            "stem-01.wav",
            &data,
            172800124,
            tar::EntryType::Regular,
        );
        assert!(Package::read(&path)
            .err()
            .unwrap()
            .contains("BWF clock differs"));
        write_package(
            &path,
            "stem-01.wav",
            &sample_wav(true),
            172800123,
            tar::EntryType::Regular,
        );
        let mut p = Package::read(&path).unwrap();
        let bundle = Bundle::new(&d).unwrap();
        let dir = bundle.dir.clone();
        let x = bundle.dir.join("stem-01.wav");
        assert!(p.copy("stem-01.wav", &x).unwrap_err().contains("nonfinite"));
        drop(bundle);
        assert!(!dir.exists());
        assert!(!d.join("escape.wav").exists());
        drop(p);
        let f = OpenOptions::new().write(true).open(&path).unwrap();
        f.set_len(f.metadata().unwrap().len() - 512).unwrap();
        drop(f);
        assert!(Package::read(&path).is_err());
        std::fs::remove_dir_all(d).unwrap();
    }
    #[test]
    fn rf64_size_and_time_reference_are_read_without_pcm_allocation() {
        let frames = 600_000_000u64;
        let reference = 172800123;
        let (header, total) = wave(frames, reference, true);
        let w = parse_wave(&header, total).unwrap();
        assert_eq!(w.container, Container::RF64);
        assert_eq!(w.sample_frames, frames);
        assert_eq!(w.data_bytes, frames * 24);
        assert_eq!(w.reference, reference);
        let mut wrong = header.clone();
        wrong[28] ^= 1;
        assert!(parse_wave(&wrong, total).is_err());
        assert!(parse_wave(&header, total - 4).is_err());
    }
}
