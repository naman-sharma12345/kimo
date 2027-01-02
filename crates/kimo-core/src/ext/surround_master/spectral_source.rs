//! Source identity specifically for the new spectral brush graph profile.
//! Render from private exact hashed copies, never the live pathname/proxy.
//! No transient source replacement can contribute a different decoded file.
use super::*;
use crate::audio::surround_graph::{MAX_SPECTRAL_ASSET_BYTES, MAX_SPECTRAL_SOURCE_BYTES};
use crate::deps::Sha256;
use crate::media_pins::Pin;
use std::fs::{self, OpenOptions};
use std::io::{Seek, SeekFrom, Write};
use std::path::PathBuf;
use std::time::SystemTime;
const STEREO: u8 = 1;
const NATIVE: u8 = 2;
const IR: u8 = 4;
const BLOCK: usize = 64 * 1024;

struct Entry {
    id: String,
    path: PathBuf,
    pin: Pin,
    use_flags: u8,
    required: Vec<(String, u64, u64)>,
}
pub(super) struct Plan {
    entries: Vec<Entry>,
}
struct SourceCopy {
    id: String,
    live: PathBuf,
    path: PathBuf,
    pin: Pin,
    format: Format,
}
pub(super) struct Snapshot {
    pub(super) project: Project,
    copies: Vec<SourceCopy>,
}
#[derive(Clone, Copy)]
struct Format {
    channels: u16,
    bits: u16,
    float: bool,
    frames: u64,
    rf64: bool,
    mask: u32,
}

fn io(e: std::io::Error) -> String {
    e.to_string()
}
fn stamp(m: &fs::Metadata) -> Result<(u64, SystemTime), String> {
    if !m.is_file()
        || m.file_type().is_symlink()
        || !(44..=MAX_SPECTRAL_ASSET_BYTES).contains(&m.len())
    {
        return Err("spectral repair source needs a bounded regular non-symlink WAVE".into());
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if m.file_attributes() & 0x400 != 0 {
            return Err("spectral repair refuses Windows reparse source".into());
        }
    }
    Ok((m.len(), m.modified().map_err(io)?))
}
fn open(path: &Path) -> Result<(File, (u64, SystemTime)), String> {
    let a = stamp(&fs::symlink_metadata(path).map_err(io)?)?;
    let mut opt = OpenOptions::new();
    opt.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opt.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        opt.custom_flags(0x00200000);
    }
    let f = opt.open(path).map_err(io)?;
    if stamp(&f.metadata().map_err(io)?)? != a {
        return Err("spectral repair source changed during guarded open".into());
    }
    Ok((f, a))
}
fn unchanged(f: &File, path: &Path, st: (u64, SystemTime)) -> Result<bool, String> {
    Ok(stamp(&f.metadata().map_err(io)?)? == st
        && stamp(&fs::symlink_metadata(path).map_err(io)?)? == st)
}
fn exact(path: &Path, out: Option<&Path>, pin: &Pin) -> Result<(), String> {
    let (mut f, st) = open(path)?;
    if st.0 != pin.bytes {
        return Err("spectral repair source size differs from reviewed pin".into());
    }
    let mut dest = out
        .map(|p| OpenOptions::new().create_new(true).write(true).open(p))
        .transpose()
        .map_err(io)?;
    crate::audio::reserve_audio(BLOCK).map_err(|e| e.to_string())?;
    let mut b = vec![0; BLOCK];
    let mut left = pin.bytes;
    let mut h = Sha256::new();
    while left > 0 {
        crate::guard::check();
        let n = left.min(BLOCK as u64) as usize;
        f.read_exact(&mut b[..n]).map_err(io)?;
        h.update(&b[..n]);
        if let Some(out) = &mut dest {
            out.write_all(&b[..n]).map_err(io)?;
        }
        left -= n as u64;
    }
    if f.read(&mut [0]).map_err(io)? != 0
        || !unchanged(&f, path, st)?
        || h.finish_hex() != pin.sha256
    {
        return Err(
            "spectral repair reviewed source full SHA256 or guarded identity differs".into(),
        );
    }
    if let Some(out) = dest {
        out.sync_all().map_err(io)?;
    }
    Ok(())
}
fn u16le(x: &[u8]) -> u16 {
    u16::from_le_bytes(x[..2].try_into().unwrap())
}
fn u32le(x: &[u8]) -> u32 {
    u32::from_le_bytes(x[..4].try_into().unwrap())
}
fn u64le(x: &[u8]) -> u64 {
    u64::from_le_bytes(x[..8].try_into().unwrap())
}
fn parse_fmt(x: &[u8]) -> Result<Format, String> {
    if !matches!(x.len(), 16 | 18 | 40) {
        return Err("spectral repair unsupported native WAVE fmt size".into());
    }
    let (tag, ch, rate, byte_rate, align, bits) = (
        u16le(x),
        u16le(&x[2..]),
        u32le(&x[4..]),
        u32le(&x[8..]),
        u16le(&x[12..]),
        u16le(&x[14..]),
    );
    if !matches!(ch, 1 | 2 | 6)
        || rate != 48000
        || !matches!(bits, 16 | 24 | 32)
        || align != ch * (bits / 8)
        || byte_rate != rate * align as u32
    {
        return Err(
            "spectral repair requires actual native 48k mono/stereo/declared 5.1 PCM WAVE".into(),
        );
    }
    let pcm = [1, 0, 0, 0, 0, 0, 16, 0, 128, 0, 0, 170, 0, 56, 155, 113];
    let float = [3, 0, 0, 0, 0, 0, 16, 0, 128, 0, 0, 170, 0, 56, 155, 113];
    let (f, mask) = match (tag, x.len()) {
        (1, 16) | (3, 16) => (tag == 3, 0),
        (1, 18) | (3, 18) if u16le(&x[16..]) == 0 => (tag == 3, 0),
        (0xfffe, 40)
            if u16le(&x[16..]) == 22
                && u16le(&x[18..]) == bits
                && (&x[24..] == pcm || &x[24..] == float) =>
        {
            (&x[24..] == float, u32le(&x[20..]))
        }
        _ => {
            return Err(
                "spectral repair needs uncompressed actual PCM16/24/32 or IEEE FLOAT32 WAVE".into(),
            );
        }
    };
    if f && bits != 32
        || ch == 6 && !matches!(mask, 0x3f | 0x60f)
        || ch == 2 && !matches!(mask, 0 | 3)
        || ch == 1 && !matches!(mask, 0 | 4)
    {
        return Err(
            "spectral repair actual WAVE FLOAT32 or declared native speaker layout differs".into(),
        );
    }
    Ok(Format {
        channels: ch,
        bits,
        float: f,
        frames: 0,
        rf64: false,
        mask,
    })
}
/// Strict actual WAVE clock and channel count. Refuse embedded ADM object,
/// alternate data streams, or opaque structures instead of using FFmpeg
/// to infer a different stream. Permit ordinary recorder metadata only.
fn inspect(path: &Path, flags: u8) -> Result<Format, String> {
    let (mut f, st) = open(path)?;
    let mut head = [0; 12];
    f.read_exact(&mut head).map_err(io)?;
    if &head[8..] != b"WAVE" {
        return Err("spectral repair input is not actual native WAVE".into());
    }
    let rf64 = &head[..4] == b"RF64";
    let mut ds = None;
    let mut pos = 12u64;
    if rf64 {
        if u32le(&head[4..]) != u32::MAX {
            return Err("spectral repair invalid RF64 sentinel".into());
        }
        let mut b = [0; 36];
        f.read_exact(&mut b).map_err(io)?;
        pos += 36;
        if &b[..4] != b"ds64"
            || u32le(&b[4..]) != 28
            || u64le(&b[8..]) != st.0 - 8
            || u32le(&b[32..]) != 0
        {
            return Err("spectral repair unsupported RF64 ds64".into());
        }
        ds = Some((u64le(&b[16..]), u64le(&b[24..])));
    } else if &head[..4] != b"RIFF" || u32le(&head[4..]) as u64 != st.0 - 8 {
        return Err("spectral repair invalid RIFF extent".into());
    }
    let mut fmt = None;
    let mut data = None;
    let mut fact = None;
    let mut chunks = 0;
    while pos < st.0 {
        crate::guard::check();
        chunks += 1;
        if chunks > 1024 || st.0 - pos < 8 {
            return Err("spectral repair invalid WAVE chunk framing".into());
        }
        let mut b = [0; 8];
        f.read_exact(&mut b).map_err(io)?;
        pos += 8;
        let raw = u32le(&b[4..]);
        let size = if &b[..4] == b"data" && rf64 {
            if raw != u32::MAX {
                return Err("spectral repair missing RF64 data sentinel".into());
            }
            ds.unwrap().0
        } else {
            raw as u64
        };
        let padded = size
            .checked_add(size & 1)
            .ok_or("spectral repair WAVE size overflow")?;
        if padded > st.0 - pos {
            return Err("spectral repair truncated WAVE chunk".into());
        }
        match &b[..4]{
            b"fmt " if fmt.is_none()&&matches!(size,16|18|40)=>{
                let mut z=vec![0;size as usize];f.read_exact(&mut z).map_err(io)?;fmt=Some(parse_fmt(&z)?);
            }
            b"data" if data.is_none()=>{
                let w=fmt.ok_or("spectral repair WAVE fmt must precede data")?;
                let align=w.channels as u64*(w.bits/8)as u64;
                if size==0||size%align!=0||ds.is_some_and(|(_,n)|n!=size/align){return Err("spectral repair actual PCM sample extent differs".into());}
                data=Some(size/align);
                if w.float{
                    let mut z=vec![0;BLOCK];let mut left=size;
                    while left>0{
                        crate::guard::check();let n=left.min(BLOCK as u64)as usize;f.read_exact(&mut z[..n]).map_err(io)?;
                        if z[..n].chunks_exact(4).any(|q|!f32::from_le_bytes(q.try_into().unwrap()).is_finite()){return Err("spectral repair refuses nonfinite actual FLOAT32 source".into());}
                        left-=n as u64;
                    }
                }
            }
            b"fact" if fact.is_none()&&size==4=>{let mut z=[0;4];f.read_exact(&mut z).map_err(io)?;fact=Some(u32le(&z)as u64);}
            b"LIST" if size>=4=>{
                let mut z=[0;4];f.read_exact(&mut z).map_err(io)?;
                if !matches!(&z,b"INFO"|b"adtl"){return Err("spectral repair unsupported alternate WAVE list".into());}
            }
            b"bext"|b"iXML"|b"JUNK"|b"PAD "|b"cue "|b"smpl"=>{}
            _=>return Err("spectral repair requires direct PCM WAVE; unsupported/duplicate metadata, object or alternate streams refused".into()),
        }
        pos += padded;
        f.seek(SeekFrom::Start(pos)).map_err(io)?;
    }
    let mut fmt = fmt.ok_or("spectral repair missing actual WAVE fmt")?;
    fmt.frames = data.ok_or("spectral repair missing actual WAVE PCM data")?;
    fmt.rf64 = rf64;
    if fact.is_some_and(|v| v != fmt.frames) || !unchanged(&f, path, st)? {
        return Err("spectral repair WAVE fact/source identity mismatch".into());
    }
    if flags & STEREO != 0 && !matches!(fmt.channels, 1 | 2)
        || flags & NATIVE != 0 && fmt.channels != 6
        || flags & IR != 0 && !matches!(fmt.channels, 1 | 6)
    {
        return Err(
            "spectral repair actual physical WAVE layout differs from explicit routed input or IR"
                .into(),
        );
    }
    Ok(fmt)
}
impl Plan {
    pub(super) fn new(p: &Project, g: &Graph) -> Result<Self, String> {
        g.validate_spectral_project(p)?;
        let mut uses = BTreeMap::<String, u8>::new();
        let mut windows = BTreeMap::<String, Vec<(String, u64, u64)>>::new();
        for r in &g.routes {
            let t = p
                .tracks
                .iter()
                .find(|t| t.id == r.track_id)
                .ok_or("spectral repair missing route")?;
            let flag = if r.source == Input::Native5_1 {
                NATIVE
            } else {
                STEREO
            };
            for c in &t.clips {
                let Source::Media { asset } = &c.source else {
                    return Err("spectral repair requires direct inputs".into());
                };
                *uses.entry(asset.clone()).or_default() |= flag;
                let (_, source, count) = crate::audio::surround_graph::spectral_clip_window(c)?;
                windows.entry(asset.clone()).or_default().push((
                    c.id.clone(),
                    source,
                    source
                        .checked_add(count)
                        .ok_or("spectral repair source window overflow")?,
                ));
            }
        }
        for c in g.convolutions() {
            *uses.entry(c.asset_id.clone()).or_default() |= IR;
        }
        let mut total = 0u64;
        let mut entries = vec![];
        for (id, flags) in uses {
            let a = p
                .assets
                .get(&id)
                .ok_or("spectral repair missing original")?;
            let pin = p
                .editorial
                .pinned_media
                .get(&id)
                .ok_or("spectral repair direct input missing original pin")?
                .clone();
            let path = crate::media_pins::resolved_original(p, a)?;
            total = total
                .checked_add(pin.bytes)
                .ok_or("spectral repair source copy budget overflow")?;
            if total > MAX_SPECTRAL_SOURCE_BYTES {
                return Err("spectral repair aggregate exact source copy budget exceeded".into());
            }
            let required = windows.remove(&id).unwrap_or_default();
            entries.push(Entry {
                id,
                path,
                pin,
                use_flags: flags,
                required,
            });
        }
        Ok(Self { entries })
    }
    pub(super) fn snapshot(&self, p: &Project, dir: &Path) -> Result<Snapshot, String> {
        let root = dir.join("spectral-originals");
        fs::create_dir(&root).map_err(io)?;
        let mut project = p.clone();
        let mut copies = vec![];
        for (i, e) in self.entries.iter().enumerate() {
            crate::guard::check();
            let path = root.join(format!("original-{i:03}.{}", e.pin.extension));
            exact(&e.path, Some(&path), &e.pin)?;
            exact(&path, None, &e.pin)?;
            let format = inspect(&path, e.use_flags)?;
            // Use physically verified source frames, not rounded asset
            // metadata duration or zero fill. All routed clips, including
            // muted/sidechain, must fit their exact half-open source span.
            for (id, first, end) in &e.required {
                if first >= end || *end > format.frames {
                    return Err(format!(
                        "spectral repair clip {id} exact source window [{first},{end}) exceeds actual pinned PCM {} frames",
                        format.frames
                    ));
                }
            }
            let path = fs::canonicalize(path).map_err(io)?;
            let new = path
                .to_str()
                .ok_or("spectral repair non-Unicode private source path")?
                .to_owned();
            let a = project
                .assets
                .get_mut(&e.id)
                .ok_or("spectral repair clone disappeared original")?;
            let old = a.path.clone();
            a.path = new.clone();
            a.origin = None;
            let deps = project
                .deps
                .as_mut()
                .ok_or("spectral repair clone missing dependency table")?;
            let mut d = deps
                .get(&old)
                .cloned()
                .ok_or("spectral repair clone missing original dependency record")?;
            d.rel_path = new.clone();
            d.abs_hint = new.clone();
            deps.insert(new, d);
            crate::media_pins::verify_asset(&project, &e.id)?;
            copies.push(SourceCopy {
                id: e.id.clone(),
                live: e.path.clone(),
                path,
                pin: e.pin.clone(),
                format,
            });
        }
        // A clone retains the project clock and source IDs/pins, with the
        // private matching dependency records and no selected proxy paths.
        Ok(Snapshot { project, copies })
    }
}
impl Snapshot {
    pub(super) fn verify(&self, live: &Project) -> Result<Value, String> {
        let mut rows = vec![];
        for c in &self.copies {
            exact(&c.path, None, &c.pin)
                .map_err(|e| format!("spectral repair private consumed source changed: {e}"))?;
            let a = live
                .assets
                .get(&c.id)
                .ok_or("spectral repair live source disappeared")?;
            if crate::media_pins::resolved_original(live, a)? != c.live {
                return Err("spectral repair reviewed live source path changed".into());
            }
            exact(&c.live, None, &c.pin)
                .map_err(|e| format!("spectral repair reviewed live source changed: {e}"))?;
            rows.push(json!({"asset_id":c.id,"sha256":c.pin.sha256,"file_bytes":c.pin.bytes,"sample_rate":48000,
                "channels":c.format.channels,"bits":c.format.bits,"float32":c.format.float,"sample_frames":c.format.frames,
                "container":if c.format.rf64{"RF64"}else{"RIFF"},"channel_mask":c.format.mask}));
        }
        Ok(json!(rows))
    }
}
