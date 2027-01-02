//! Explicit reviewed detached native Kimo FLOAT32 picture print plus exact
//! stereo PCM24 print -> bounded SMPTE OP1a VC-3 CID1235 picture master.
//! The source picture is caller-approved intended relative-display-linear;
//! no scene ODT, guessed grade or audio/timeline transfer.
use super::{kit::*, verified_project_package as package};
use crate::{
    deps::{sha256_hex, Sha256},
    effects::Frame,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeSet,
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    path::{Path, PathBuf},
    process::{Command as Process, Stdio},
    sync::atomic::{AtomicU64, Ordering},
    time::Duration,
};
#[path = "op1a_master/wire.rs"]
pub(crate) mod wire;
#[path = "op1a_master/avid_atom.rs"]
mod avid_atom;

const W: usize = 1920;
const H: usize = 1080;
const PIX: usize = W * H;
const FEED: usize = PIX * 4;
const VC3: usize = 917_504;
const AUDIO_FRAME: usize = 1920;
const MONO: usize = AUDIO_FRAME * 3;
const MAX_COUNT: u64 = 128;
const MAX_RECORD: u64 = 2_160_000;
const MAX_EXR: u64 = 64 << 20;
const MAX_TOOL: u64 = 64 << 20;
const MAX_JSON: u64 = 1 << 20;
const PROFILE: &str = "reviewed_rec709_100nit_ideal_black_bt1886";
const ROLE: &str = "stereo_FL_FR";
const SDK: &str = "1.6.0";

fn io(e: std::io::Error) -> String {
    e.to_string()
}
fn digest(s: &str) -> bool {
    s.len() == 64
        && s.bytes()
            .all(|x| x.is_ascii_digit() || (b'a'..=b'f').contains(&x))
}
pub(super) fn absolute(path: &str) -> Result<PathBuf, String> {
    let p = Path::new(path);
    if path.len() > 4096 || !p.is_absolute() {
        return Err("OP1a requires explicit absolute native paths".into());
    }
    Ok(p.to_owned())
}
pub(super) fn open_regular(path: &Path) -> Result<File, String> {
    let m = fs::symlink_metadata(path).map_err(io)?;
    stamp(&m)?;
    let mut o = OpenOptions::new();
    o.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        o.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        o.custom_flags(0x00200000);
    }
    let f = o.open(path).map_err(io)?;
    stamp(&f.metadata().map_err(io)?)?;
    Ok(f)
}
#[derive(PartialEq, Eq)]
pub(super) struct Stamp {
    pub(super) bytes: u64,
    pub(super) modified: std::time::SystemTime,
    #[cfg(unix)]
    identity: (u64, u64, i64, i64),
    #[cfg(windows)]
    creation: u64,
}
pub(super) fn stamp(m: &fs::Metadata) -> Result<Stamp, String> {
    if !m.is_file() || m.file_type().is_symlink() {
        return Err("OP1a reviewed source must be a regular nonsymlink file".into());
    }
    #[cfg(unix)]
    use std::os::unix::fs::MetadataExt;
    #[cfg(windows)]
    use std::os::windows::fs::MetadataExt;
    #[cfg(windows)]
    if m.file_attributes() & 0x400 != 0 {
        return Err("OP1a reviewed source refuses reparse point".into());
    }
    Ok(Stamp {
        bytes: m.len(),
        modified: m.modified().map_err(io)?,
        #[cfg(unix)]
        identity: (m.dev(), m.ino(), m.ctime(), m.ctime_nsec()),
        #[cfg(windows)]
        creation: m.creation_time(),
    })
}
pub(super) fn read_guarded(
    path: &Path,
    dest: Option<&Path>,
    capture: bool,
    expect: Option<(&str, u64)>,
    max: u64,
) -> Result<(Vec<u8>, String, u64), String> {
    let st = stamp(&fs::symlink_metadata(path).map_err(io)?)?;
    if st.bytes == 0
        || st.bytes > max
        || expect.is_some_and(|(sha, bytes)| !digest(sha) || st.bytes != bytes)
    {
        return Err("OP1a reviewed source byte extent or SHA outside bound/differs".into());
    }
    let mut f = open_regular(path)?;
    if stamp(&f.metadata().map_err(io)?)? != st {
        return Err("OP1a source changed during guarded open".into());
    }
    let mut out = dest
        .map(|p| {
            OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(p)
                .map_err(io)
        })
        .transpose()?;
    let mut data = Vec::new();
    if capture {
        let n = usize::try_from(st.bytes).map_err(|_| "OP1a bounded source allocation overflow")?;
        crate::resource_limits::reserve(n)?;
        data.try_reserve_exact(n)
            .map_err(|_| "OP1a captured source allocation refused")?;
    }
    let mut hash = Sha256::new();
    let mut left = st.bytes;
    let mut b = [0u8; 65536];
    while left > 0 {
        crate::guard::check();
        let n = left.min(b.len() as u64) as usize;
        f.read_exact(&mut b[..n]).map_err(io)?;
        hash.update(&b[..n]);
        if let Some(w) = out.as_mut() {
            w.write_all(&b[..n]).map_err(io)?
        }
        if capture {
            data.extend_from_slice(&b[..n])
        }
        left -= n as u64;
    }
    let sha = hash.finish_hex();
    if f.read(&mut [0]).map_err(io)? != 0
        || stamp(&f.metadata().map_err(io)?)? != st
        || stamp(&fs::symlink_metadata(path).map_err(io)?)? != st
        || expect.is_some_and(|(x, _)| x != sha)
    {
        return Err("OP1a reviewed source full content identity changed or mismatched".into());
    }
    if let Some(w) = out {
        w.sync_all().map_err(io)?
    }
    Ok((data, sha, st.bytes))
}
pub(super) fn reviewed(
    path: &Path,
    dest: Option<&Path>,
    capture: bool,
    sha: &str,
    max: u64,
) -> Result<(Vec<u8>, String, u64), String> {
    let bytes = stamp(&fs::symlink_metadata(path).map_err(io)?)?.bytes;
    read_guarded(path, dest, capture, Some((sha, bytes)), max)
}
pub(super) fn write_new(path: &Path, b: &[u8]) -> Result<(), String> {
    let mut f = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .map_err(io)?;
    f.write_all(b).and_then(|_| f.sync_all()).map_err(io)
}
pub(super) fn remove(path: &Path) -> Result<(), String> {
    fs::remove_file(path).map_err(io)
}
pub(super) fn regular_dir(p: &Path) -> Result<PathBuf, String> {
    let m = fs::symlink_metadata(p).map_err(io)?;
    if !m.is_dir() || m.file_type().is_symlink() {
        return Err("OP1a requires real nonsymlink source/destination parent directory".into());
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if m.file_attributes() & 0x400 != 0 {
            return Err("OP1a directory refuses reparse point".into());
        }
    }
    p.canonicalize().map_err(io)
}
fn member(root: &Path, name: &str) -> Result<PathBuf, String> {
    if name.is_empty()
        || name.len() > 64
        || name.contains(['/', '\\', ':', '%', '\0'])
        || name.chars().any(char::is_control)
    {
        return Err("OP1a unsafe reviewed picture member".into());
    }
    let p = root.join(name);
    stamp(&fs::symlink_metadata(&p).map_err(io)?)?;
    Ok(p)
}
#[derive(PartialEq, Eq)]
struct DirIdentity {
    #[cfg(unix)]
    native: (u64, u64),
    #[cfg(windows)]
    creation: u64,
    #[cfg(not(any(unix, windows)))]
    created: std::time::SystemTime,
}
fn dir_identity(path: &Path) -> Result<DirIdentity, String> {
    let m = fs::symlink_metadata(path).map_err(io)?;
    if !m.is_dir() || m.file_type().is_symlink() {
        return Err("OP1a private staging directory identity differs".into());
    }
    #[cfg(unix)]
    use std::os::unix::fs::MetadataExt;
    #[cfg(windows)]
    use std::os::windows::fs::MetadataExt;
    #[cfg(windows)]
    if m.file_attributes() & 0x400 != 0 {
        return Err("OP1a private staging directory became a reparse point".into());
    }
    Ok(DirIdentity {
        #[cfg(unix)]
        native: (m.dev(), m.ino()),
        #[cfg(windows)]
        creation: m.creation_time(),
        #[cfg(not(any(unix, windows)))]
        created: m.created().map_err(io)?,
    })
}
pub(super) struct Stage {
    pub(super) path: PathBuf,
    identity: DirIdentity,
    pub(super) published: bool,
}
impl Stage {
    pub(super) fn check(&self) -> Result<(), String> {
        if dir_identity(&self.path)? != self.identity {
            return Err("OP1a private staging directory was replaced".into());
        }
        Ok(())
    }
}
impl Drop for Stage {
    fn drop(&mut self) {
        // Never remove a newly recreated old name after successful rename,
        // nor a different directory that replaced our staging pathname.
        if !self.published && self.check().is_ok() {
            let _ = fs::remove_dir_all(&self.path);
        }
    }
}
pub(super) fn stage(dest: &Path) -> Result<Stage, String> {
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let parent = dest.parent().ok_or("OP1a output parent missing")?;
    if regular_dir(parent)? != parent {
        return Err("OP1a generated destination parent is not the canonical real directory".into());
    }
    if fs::symlink_metadata(dest).is_ok() {
        return Err("OP1a output directory already exists; no overwrite".into());
    }
    for _ in 0..64 {
        let p = parent.join(format!(
            ".kimo-op1a-{}-{}",
            std::process::id(),
            SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        let mut b = fs::DirBuilder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            b.mode(0o700);
        }
        match b.create(&p) {
            Ok(()) => {
                let identity = dir_identity(&p)?;
                return Ok(Stage {
                    path: p,
                    identity,
                    published: false,
                });
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(io(e)),
        }
    }
    Err("OP1a private staging directory could not be reserved".into())
}
pub(super) struct Trusted {
    original: PathBuf,
    private: PathBuf,
    pub(super) sha: String,
    bytes: u64,
}
impl Trusted {
    pub(super) fn install(dir: &Path, var: &str, name: &str) -> Result<Self, String> {
        let original =
            PathBuf::from(std::env::var_os(var).ok_or_else(|| {
                format!("optional trusted OP1a executable not configured ({var})")
            })?);
        let sha = std::env::var(format!("{var}_SHA256"))
            .map_err(|_| format!("trusted OP1a executable digest not configured ({var}_SHA256)"))?;
        if !original.is_absolute() {
            return Err("OP1a trusted tools require absolute configured paths".into());
        }
        let private = dir.join(if cfg!(windows) {
            format!("{name}.exe")
        } else {
            name.into()
        });
        let (_, _, bytes) = reviewed(&original, Some(&private), false, &sha, MAX_TOOL)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&private, fs::Permissions::from_mode(0o700)).map_err(io)?
        }
        Ok(Self {
            original,
            private,
            sha,
            bytes,
        })
    }
    fn check(&self) -> Result<(), String> {
        read_guarded(
            &self.private,
            None,
            false,
            Some((&self.sha, self.bytes)),
            self.bytes,
        )
        .map(|_| ())
    }
    pub(super) fn finish(&self) -> Result<(), String> {
        self.check()?;
        read_guarded(
            &self.original,
            None,
            false,
            Some((&self.sha, self.bytes)),
            self.bytes,
        )?;
        remove(&self.private)
    }
    pub(super) fn command(&self) -> Process {
        let mut c = Process::new(&self.private);
        c.stdin(Stdio::null()).env_clear();
        #[cfg(windows)]
        if let Some(v) = std::env::var_os("SystemRoot") {
            c.env("SystemRoot", v);
        }
        c
    }
    pub(super) fn run(&self, c: &mut Process, max: usize, seconds: u64) -> Result<Vec<u8>, String> {
        self.check()?;
        let r = crate::color::process::capture_strict(c, max, Duration::from_secs(seconds))?;
        self.check()?;
        Ok(r)
    }
    pub(super) fn version(&self, name: &str) -> Result<String, String> {
        let b = self.run(self.command().arg("--version"), 4096, 20)?;
        let s = std::str::from_utf8(&b)
            .map_err(|_| "OP1a SDK version invalid UTF8")?
            .trim();
        if !s.starts_with(&format!("{name}, bmx v{SDK},")) {
            return Err("OP1a requires actual trusted BBC BMX 1.6.0 executable".into());
        }
        Ok(s.to_owned())
    }
}
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Row {
    frame: u64,
    time_seconds: f64,
    file: String,
    bytes: u64,
    sha256: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    format: String,
    width: u32,
    height: u32,
    start_frame: u64,
    frame_count: u64,
    end_frame_exclusive: u64,
    fps: f64,
    frame_clock: String,
    working_gamut: usize,
    reference_white_nits: f64,
    reference_white_measured: bool,
    working_domain: String,
    sample_type: String,
    alpha_mode: String,
    transparent_canvas: bool,
    output_transform_applied: bool,
    audio: bool,
    codec: String,
    source_policy: String,
    frames: Vec<Row>,
}
impl Manifest {
    fn validate(&self) -> Result<(), String> {
        if self.format!="kimo_scene_linear_exr_sequence_v1"||self.width!=W as u32||self.height!=H as u32||self.fps!=25.||self.frame_clock!="zero-based timeline frame / exact project fps value"||self.working_gamut!=0||self.reference_white_nits!=100.||self.reference_white_measured||self.working_domain!="scene_linear"||self.sample_type!="FLOAT32"||self.alpha_mode!="straight"||!self.transparent_canvas||self.output_transform_applied||self.audio||self.codec!="PIZ lossless"||self.source_policy!="original export mode; existing media pins enforced by native rendering; unpinned sources not certified"{
        return Err("OP1a requires exact native Kimo FLOAT32 Rec709 100-nit scene-print manifest, 1920x1080/25 straight alpha; explicit intended display review is separate".into())}
        if self.frame_count == 0
            || self.frame_count > MAX_COUNT
            || self.frames.len() != self.frame_count as usize
            || self.start_frame.checked_add(self.frame_count) != Some(self.end_frame_exclusive)
            || self.end_frame_exclusive > MAX_RECORD
        {
            return Err("OP1a invalid bounded exact picture record frame inventory".into());
        }
        for (i, r) in self.frames.iter().enumerate() {
            let f = self.start_frame + i as u64;
            if r.frame != f
                || r.file != format!("frame_{f:08}.exr")
                || r.time_seconds != f as f64 / 25.
                || r.bytes == 0
                || r.bytes > MAX_EXR
                || !digest(&r.sha256)
            {
                return Err(
                    "OP1a picture manifest frame clock, name, bounded bytes or full SHA differs"
                        .into(),
                );
            }
        }
        Ok(())
    }
}
pub(super) fn timecode(s: &str) -> Result<u64, String> {
    let b = s.as_bytes();
    if b.len() != 11
        || b[2] != b':'
        || b[5] != b':'
        || b[8] != b':'
        || [0, 1, 3, 4, 6, 7, 9, 10]
            .iter()
            .any(|i| !b[*i].is_ascii_digit())
    {
        return Err("OP1a requires explicit HH:MM:SS:FF non-drop 25fps timecode".into());
    }
    let n = |i: usize| u64::from((b[i] - b'0') * 10 + b[i + 1] - b'0');
    let (h, m, s, f) = (n(0), n(3), n(6), n(9));
    if h >= 24 || m >= 60 || s >= 60 || f >= 25 {
        return Err("OP1a timecode component outside 25fps non-drop day".into());
    }
    Ok(((h * 60 + m) * 60 + s) * 25 + f)
}
pub(super) fn tc_string(f: u64) -> String {
    format!(
        "{:02}:{:02}:{:02}:{:02}",
        f / 90000,
        f / 1500 % 60,
        f / 25 % 60,
        f % 25
    )
}
pub(super) fn count_arg(a: &Value, key: &str, max: u64) -> Result<u64, String> {
    a.get(key)
        .and_then(Value::as_u64)
        .filter(|v| *v <= max)
        .ok_or_else(|| format!("OP1a {key} needs bounded nonnegative integer"))
}
fn quality_arg(a: &Value, key: &str, default: f64, lo: f64, hi: f64) -> Result<f64, String> {
    match a.get(key) {
        None => Ok(default),
        Some(v) => v
            .as_f64()
            .filter(|n| n.is_finite() && (lo..=hi).contains(n))
            .ok_or_else(|| format!("OP1a {key} outside fixed high-quality gates")),
    }
}

fn verified_frame(path: &Path, row: &Row) -> Result<Frame, String> {
    use exr::meta::{
        attribute::{AttributeValue, SampleType},
        MetaData,
    };
    let mut f = open_regular(path)?;
    let meta = MetaData::read_from_unbuffered((&mut f).take(1 << 20), true)
        .map_err(|e| format!("OP1a native EXR header: {e}"))?;
    let h = meta
        .headers
        .first()
        .ok_or("OP1a missing native EXR header")?;
    let a = &h.own_attributes;
    let attrs = &a.other;
    let get = |name: &str| attrs.iter().find(|(k, _)| (*k).eq(name)).map(|(_, v)| v);
    if meta.headers.len() != 1
        || a.layer_name
            .as_ref()
            .is_none_or(|n| !n.eq("kimo-scene-linear-sequence"))
        || h.compression != exr::meta::attribute::Compression::PIZ
        || h.channels.list.len() != 4
        || !matches!(get("kimoAlphaMode"),Some(AttributeValue::Text(t)) if t.eq("straight"))
        || !matches!(get("kimoTimelineFrame"),Some(AttributeValue::I32(v)) if i64::from(*v)==row.frame as i64)
        || !matches!(get("kimoTimelineSeconds"),Some(AttributeValue::F64(v)) if *v==row.time_seconds)
        || !matches!(get("kimoProjectFps"),Some(AttributeValue::F64(v)) if *v==25.)
    {
        return Err("OP1a native print EXR requires exact authored Kimo frame/seconds/FPS and straight FLOAT32 picture tags".into());
    }
    let spec = crate::color::exr_channels::SequenceFrameSpec {
        dims: (W, H),
        gamut: 0,
        white: 100.,
        sample: SampleType::F32,
        alpha: "straight",
        source_frame: row.frame as i64,
        rate: (25, 1),
    };
    crate::color::exr_channels::verified_sequence_frame(
        path,
        &spec,
        usize::try_from(crate::resource_limits::current().memory_bytes).unwrap_or(usize::MAX),
    )
}
fn code(v: f64, lo: u16, hi: u16) -> Result<u16, String> {
    let q = v.round_ties_even();
    if !q.is_finite() || q < lo as f64 || q > hi as f64 {
        return Err(
            "OP1a native picture code outside reviewed nominal legal range; no clamp".into(),
        );
    }
    Ok(q as u16)
}
fn feed(f: &Frame) -> Result<Vec<u8>, String> {
    if (f.w, f.h) != (W, H) || f.d.len() != PIX * 4 {
        return Err("OP1a complete native working picture raster differs".into());
    }
    crate::resource_limits::reserve(FEED + W * 24)?;
    let mut b = vec![0u8; FEED];
    let mut yuv = vec![[0f64; 3]; W];
    let set =
        |b: &mut [u8], i: usize, v: u16| b[2 * i..2 * i + 2].copy_from_slice(&v.to_le_bytes());
    for y in 0..H {
        crate::guard::check();
        for x in 0..W {
            let p = &f.d[(y * W + x) * 4..][..4];
            if p[3] != 1.
                || p[..3]
                    .iter()
                    .any(|v| !v.is_finite() || !(0. ..=1.).contains(v))
            {
                return Err("OP1a reviewed intended display-linear RGB requires finite 0..1 and opaque alpha; no hidden HDR clipping or fill".into());
            }
            let rgb = [p[0] as f64, p[1] as f64, p[2] as f64].map(|v| v.powf(1. / 2.4));
            let l = 0.2126 * rgb[0] + 0.7152 * rgb[1] + 0.0722 * rgb[2];
            yuv[x] = [
                l,
                (rgb[2] - l) / (2. * (1. - 0.0722)),
                (rgb[0] - l) / (2. * (1. - 0.2126)),
            ];
            set(&mut b, y * W + x, code(64. + 876. * l, 64, 940)?);
        }
        for j in 0..W / 2 {
            let x = 2 * j;
            let l = x.saturating_sub(1);
            let r = (x + 1).min(W - 1);
            for c in 1..=2 {
                let v = (yuv[l][c] + 2. * yuv[x][c] + yuv[r][c]) / 4.;
                let i = PIX + (c - 1) * PIX / 2 + y * (W / 2) + j;
                set(&mut b, i, code(512. + 896. * v, 64, 960)?);
            }
        }
    }
    Ok(b)
}
#[derive(Serialize)]
struct Plane {
    component: &'static str,
    words: u64,
    min_code: u16,
    max_code: u16,
    rmse_codes: f64,
    max_abs_codes: u16,
}
fn quality(
    reference: &[u8],
    decoded: &[u8],
    rmse_max: f64,
    err_max: f64,
) -> Result<Vec<Plane>, String> {
    if reference.len() != FEED || decoded.len() != FEED {
        return Err("OP1a actual decoded native 10-bit 4:2:2 plane extent differs".into());
    }
    let mut rows = Vec::new();
    for (name, begin, end, hi) in [
        ("Y", 0, PIX, 940),
        ("Cb", PIX, PIX + PIX / 2, 960),
        ("Cr", PIX + PIX / 2, PIX * 2, 960),
    ] {
        let (mut min, mut max, mut peak, mut sq) = (u16::MAX, 0u16, 0u16, 0u64);
        for (i, (a, b)) in reference[2 * begin..2 * end]
            .chunks_exact(2)
            .zip(decoded[2 * begin..2 * end].chunks_exact(2))
            .enumerate()
        {
            if i % 65536 == 0 {
                crate::guard::check()
            }
            let a = u16::from_le_bytes([a[0], a[1]]);
            let b = u16::from_le_bytes([b[0], b[1]]);
            if !(64..=hi).contains(&b) {
                return Err(format!("OP1a lossy decoded {name} exceeds nominal legal codes; no clamp or hidden correction"));
            }
            let d = a.abs_diff(b);
            min = min.min(b);
            max = max.max(b);
            peak = peak.max(d);
            sq += u64::from(d) * u64::from(d);
        }
        let cells = (end - begin) as u64;
        let err = (sq as f64 / cells as f64).sqrt();
        if err > rmse_max || f64::from(peak) > err_max {
            return Err(format!(
                "OP1a decoded VC-3 {name} quality gate exceeded: RMSE {err:.6}, peak {peak} codes"
            ));
        }
        rows.push(Plane {
            component: name,
            words: cells,
            min_code: min,
            max_code: max,
            rmse_codes: err,
            max_abs_codes: peak,
        });
    }
    Ok(rows)
}
#[derive(Serialize)]
struct FrameReceipt {
    source_frame: u64,
    timecode: String,
    source_exr_sha256: String,
    working_rgba_f32le_sha256: String,
    feed_yuv422p10le_sha256: String,
    vc3_sha256: String,
    decoded_yuv422p10le_sha256: String,
    quality: Vec<Plane>,
}
fn encode_frame(
    ff: &Trusted,
    dir: &Path,
    frame: &Frame,
    row: &Row,
    tc: u64,
    rmse: f64,
    peak: f64,
    out: &mut File,
) -> Result<FrameReceipt, String> {
    let raw = feed(frame)?;
    let input = dir.join("feed.yuv");
    let coded = dir.join("frame.vc3");
    write_new(&input, &raw)?;
    let mut cmd = ff.command();
    cmd.args([
        "-nostdin",
        "-v",
        "error",
        "-f",
        "rawvideo",
        "-pixel_format",
        "yuv422p10le",
        "-video_size",
        "1920x1080",
        "-framerate",
        "25",
        "-i",
    ])
    .arg(&input)
    .args([
        "-map",
        "0:v:0",
        "-an",
        "-sn",
        "-dn",
        "-frames:v",
        "1",
        "-c:v",
        "dnxhd",
        "-b:v",
        "185M",
        "-pix_fmt",
        "yuv422p10le",
        "-threads:v",
        "2",
        "-f",
        "dnxhd",
        "-n",
    ])
    .arg(&coded);
    ff.run(&mut cmd, 65536, 90)?;
    let (native, vc3_sha, bytes) = read_guarded(&coded, None, true, None, VC3 as u64)?;
    wire::check_vc3(&native)?;
    if bytes != VC3 as u64 {
        return Err("OP1a VC-3 fixed coding unit extent differs".into());
    }
    let mut cmd = ff.command();
    cmd.args(["-nostdin", "-v", "error", "-f", "dnxhd", "-i"])
        .arg(&coded)
        .args([
            "-map",
            "0:v:0",
            "-an",
            "-sn",
            "-dn",
            "-frames:v",
            "1",
            "-pix_fmt",
            "yuv422p10le",
            "-threads:v",
            "2",
            "-f",
            "rawvideo",
            "-",
        ]);
    let decoded = ff.run(&mut cmd, FEED, 90)?;
    let measured = quality(&raw, &decoded, rmse, peak)?;
    out.write_all(&native).map_err(io)?;
    remove(&coded)?;
    remove(&input)?;
    Ok(FrameReceipt {
        source_frame: row.frame,
        timecode: tc_string(tc),
        source_exr_sha256: row.sha256.clone(),
        working_rgba_f32le_sha256: crate::ext::verified_exr_sequence::hash_frame(frame),
        feed_yuv422p10le_sha256: sha256_hex(&raw),
        vc3_sha256: vc3_sha,
        decoded_yuv422p10le_sha256: sha256_hex(&decoded),
        quality: measured,
    })
}
fn export(_: &mut Session, a: &Value) -> Result<Value, String> {
    let allowed = [
        "picture_directory",
        "picture_manifest_sha256",
        "audio_path",
        "audio_sha256",
        "audio_record_start_frame",
        "input_profile",
        "audio_role",
        "record_zero_timecode",
        "dest_dir",
        "max_work_mib",
        "max_component_rmse_codes",
        "max_error_codes",
    ];
    if a.as_object()
        .is_none_or(|v| v.keys().any(|k| !allowed.contains(&k.as_str())))
    {
        return Err("unknown OP1a command field".into());
    }
    if str_arg(a, "input_profile")? != PROFILE || str_arg(a, "audio_role")? != ROLE {
        return Err(
            "OP1a requires explicit reviewed intended display/FL-FR detached print contract".into(),
        );
    }
    let root = regular_dir(&absolute(str_arg(a, "picture_directory")?)?)?;
    let manifest_path = member(&root, "manifest.json")?;
    let md = str_arg(a, "picture_manifest_sha256")?;
    let (raw, _, manifest_bytes) = reviewed(&manifest_path, None, true, md, MAX_JSON)?;
    let m: Manifest = serde_json::from_slice(&raw)
        .map_err(|e| format!("OP1a invalid native picture manifest: {e}"))?;
    m.validate()?;
    if count_arg(a, "audio_record_start_frame", MAX_RECORD)? != m.start_frame {
        return Err("OP1a explicit reviewed audio record start must equal picture print first frame; detached clocks not inferred".into());
    }
    let zero = timecode(str_arg(a, "record_zero_timecode")?)?;
    let tc = zero
        .checked_add(m.start_frame)
        .filter(|n| *n < MAX_RECORD)
        .ok_or("OP1a timecode start crosses 24h day")?;
    if tc.checked_add(m.frame_count).is_none_or(|n| n > MAX_RECORD) {
        return Err("OP1a timecode range crosses 24h day; no wrap or drop-frame".into());
    }
    let tc_text = tc_string(tc);
    let rmse = quality_arg(a, "max_component_rmse_codes", 4., 0.01, 4.)?;
    let peak = quality_arg(a, "max_error_codes", 64., 1., 64.)?;
    if peak.fract() != 0. {
        return Err("OP1a max_error_codes requires an integer".into());
    }
    let cap = if a.get("max_work_mib").is_some() {
        count_arg(a, "max_work_mib", 1024)?
    } else {
        512
    };
    if cap < 128 {
        return Err("OP1a max_work_mib must be 128..1024".into());
    }
    let cap = cap << 20;
    let mxfcap = m.frame_count * (wire::EDIT as u64 + 1024) + (2 << 20);
    // Only one source-frame EXR, feeder and decoded frame at a time.
    // Reserve for three executable snapshots, complete compressed author
    // input, final MXF and extracted replica, PCM and all temporary files.
    let work = 3 * MAX_TOOL
        + MAX_EXR
        + (FEED as u64) * 2
        + m.frame_count * (VC3 as u64 * 2 + MONO as u64 * 8)
        + mxfcap
        + (8 << 20);
    if work > cap {
        return Err("OP1a conservative complete staged work exceeds explicit max_work_mib".into());
    }
    let audio_path = absolute(str_arg(a, "audio_path")?)?;
    if audio_path
        .extension()
        .and_then(|v| v.to_str())
        .is_none_or(|v| !v.eq_ignore_ascii_case("wav"))
    {
        return Err("OP1a reviewed detached PCM print must be .wav".into());
    }
    let ad = str_arg(a, "audio_sha256")?;
    let audio_bound = m.frame_count * AUDIO_FRAME as u64 * 6 + (64 << 10);
    let (ab, _, audio_bytes) = reviewed(&audio_path, None, true, ad, audio_bound)?;
    let pcm = wire::audio(&ab, m.frame_count)?;
    drop(ab);
    let dest = package::destination(str_arg(a, "dest_dir")?)?;
    let mut st = stage(&dest)?;
    let workdir = st.path.join("work");
    fs::create_dir(&workdir).map_err(io)?;
    let writer = Trusted::install(&workdir, "KIMO_OP1A_BMX_WRITER", "raw2bmx")?;
    let reader = Trusted::install(&workdir, "KIMO_OP1A_BMX_READER", "mxf2raw")?;
    let ff = Trusted::install(&workdir, "KIMO_OP1A_FFMPEG", "ffmpeg")?;
    let writer_version = writer.version("raw2bmx")?;
    let reader_version = reader.version("mxf2raw")?;
    let fv = ff.run(ff.command().arg("-version"), 16384, 20)?;
    let fv = std::str::from_utf8(&fv)
        .map_err(|_| "OP1a FFmpeg version invalid UTF8")?
        .lines()
        .next()
        .ok_or("OP1a missing FFmpeg version")?
        .to_owned();
    if !fv.starts_with("ffmpeg version ") {
        return Err("OP1a trusted FFmpeg executable version differs".into());
    }
    let wav = workdir.join("stereo.wav");
    write_new(&wav, &wire::canonical_wav(&pcm))?;
    let labels = workdir.join("mca.txt");
    write_new(
        &labels,
        b"0\nchL\nsgST, id=stereo1\n\n1\nchR\nsgST, id=stereo1, repeat=false\n",
    )?;
    let essence = workdir.join("picture.vc3");
    let mut out = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&essence)
        .map_err(io)?;
    let mut rows = Vec::new();
    for (i, row) in m.frames.iter().enumerate() {
        let p = member(&root, &row.file)?;
        let snap = workdir.join("source.exr");
        read_guarded(
            &p,
            Some(&snap),
            false,
            Some((&row.sha256, row.bytes)),
            MAX_EXR,
        )?;
        let f = verified_frame(&snap, row)?;
        rows.push(encode_frame(
            &ff,
            &workdir,
            &f,
            row,
            tc + i as u64,
            rmse,
            peak,
            &mut out,
        )?);
        read_guarded(&snap, None, false, Some((&row.sha256, row.bytes)), MAX_EXR)?;
        remove(&snap)?;
    }
    out.sync_all().map_err(io)?;
    drop(out);
    let (_, esh, elen) = read_guarded(&essence, None, false, None, m.frame_count * VC3 as u64)?;
    if elen != m.frame_count * VC3 as u64 {
        return Err("OP1a complete authored compressed picture extent differs".into());
    }
    let master = st.path.join("master.mxf");
    let mut cmd = writer.command();
    cmd.args(["--log-level", "2", "-t", "op1a", "-o"])
        .arg(&master)
        .args([
            "-f",
            "25",
            "-y",
            &tc_text,
            "--clip",
            "Kimo reviewed master",
            "--dur",
            &m.frame_count.to_string(),
            "--track-map",
            "mono",
            "--track-mca-labels",
            "smpte",
        ])
        .arg(&labels)
        .args([
            "--part",
            "1",
            "-a",
            "16:9",
            "--signal-std",
            "st274",
            "--frame-layout",
            "fullframe",
            "--transfer-ch",
            "bt709",
            "--coding-eq",
            "bt709",
            "--color-prim",
            "bt709",
            "--color-siting",
            "cositing",
            "--black-level",
            "64",
            "--white-level",
            "940",
            "--color-range",
            "897",
            "--vc3_1080p_1235",
        ])
        .arg(&essence)
        .arg("--wave")
        .arg(&wav);
    writer.run(&mut cmd, 1 << 16, 180)?;
    // Physical, complete codestream/index/PCM/metadata preflight BEFORE
    // asking the SDK reader to interpret any generated MXF bytes.
    let physical = wire::scan(&master, &rows, &pcm, tc, mxfcap)?;
    let prefix = workdir.join("extracted");
    let mut cmd = reader.command();
    cmd.args([
        "--log-level",
        "2",
        "--check-complete",
        "--check-end",
        "--read-ess",
        "--mca-detail",
        "-i",
        "--info-format",
        "xml",
        "--ess-out",
    ])
    .arg(&prefix)
    .arg(&master);
    let xml = reader.run(&mut cmd, 1 << 20, 180)?;
    let sdk = wire::sdk(&xml, rows.len(), &tc_text)?;
    let v = workdir.join("extracted_v0.raw");
    let l = workdir.join("extracted_a0.raw");
    let r = workdir.join("extracted_a1.raw");
    let lh = sha256_hex(&pcm.left);
    let rh = sha256_hex(&pcm.right);
    read_guarded(&v, None, false, Some((&esh, elen)), elen)?;
    read_guarded(
        &l,
        None,
        false,
        Some((&lh, pcm.left.len() as u64)),
        pcm.left.len() as u64,
    )?;
    read_guarded(
        &r,
        None,
        false,
        Some((&rh, pcm.right.len() as u64)),
        pcm.right.len() as u64,
    )?;
    // Verify exact emitted container picture by independently decoding every
    // actual indexed edit unit. Capture a single full native raster at a
    // time; never ask an external process to allocate a complete movie.
    for (i, row) in rows.iter().enumerate() {
        let frame_index = i.to_string();
        let seconds = format!("{:.2}", i as f64 / 25.);
        let mut cmd = ff.command();
        cmd.args(["-nostdin", "-v", "error", "-ss", &seconds, "-i"])
            .arg(&master)
            .args([
                "-map",
                "0:v:0",
                "-an",
                "-sn",
                "-dn",
                "-frames:v",
                "1",
                "-pix_fmt",
                "yuv422p10le",
                "-threads:v",
                "2",
                "-f",
                "rawvideo",
                "-",
            ]);
        let native = ff.run(&mut cmd, FEED, 90)?;
        if native.len() != FEED || sha256_hex(&native) != row.decoded_yuv422p10le_sha256 {
            return Err(format!(
                "OP1a actual indexed MXF decoded picture differs at edit unit {frame_index}"
            ));
        }
    }
    let tools = json!({"bmx_writer":{"version":writer_version,"sha256":writer.sha},"bmx_reader":{"version":reader_version,"sha256":reader.sha},"ffmpeg":{"version":fv,"sha256":ff.sha}});
    writer.finish()?;
    reader.finish()?;
    ff.finish()?;
    // Originals, including a separately reviewed source manifest, stay
    // fully content-bound through disposition. The final MXF is reopened
    // and independently hashed after every actual native decode.
    read_guarded(
        &master,
        None,
        false,
        Some((&physical.sha256, physical.bytes)),
        mxfcap,
    )?;
    read_guarded(
        &manifest_path,
        None,
        false,
        Some((md, manifest_bytes)),
        MAX_JSON,
    )?;
    for row in &m.frames {
        read_guarded(
            &member(&root, &row.file)?,
            None,
            false,
            Some((&row.sha256, row.bytes)),
            MAX_EXR,
        )?;
    }
    read_guarded(
        &audio_path,
        None,
        false,
        Some((ad, audio_bytes)),
        audio_bound,
    )?;
    let summary = json!({"schema":"kimo.verified-op1a-dnxhd185x-master.1","file":"master.mxf","file_sha256":physical.sha256,"file_bytes":physical.bytes,
        "input_profile":PROFILE,"picture_source_manifest_sha256":md,"picture_source_manifest_bytes":manifest_bytes,"audio_source_file_sha256":ad,"audio_source_file_bytes":audio_bytes,
        "record_rate":{"num":25,"den":1},"picture_record_start_frame":m.start_frame,"record_out_exclusive_frame":m.end_frame_exclusive,"edit_units":m.frame_count,"record_zero_timecode":tc_string(zero),
        "material_start_timecode":tc_text,"material_end_exclusive_frames_of_day":tc+m.frame_count,"drop_frame":false,
        "picture_contract":{"width":W,"height":H,"progressive":true,"pixel_aspect":1,"aspect_ratio":"16/9","codec":"VC-3 CID1235 DNxHD185x","component_bits":10,"frame_wrapped":true,
          "explicit_source_interpretation":"caller reviewed intended display-linear Rec709 D65 100-nit","signal_encoding":"ideal-black BT.1886 inverse power 1/2.4; Rec709 matrix, legal Y64..940 CbCr64..960, ties-even quantization","chroma_reconstruction":"2:1 co-sited 1/4,1/2,1/4 horizontal antialias at left luma; edge replication; legacy VC-3 Rec601 descriptor value 4","color_range_descriptor":897,"output_transfer_tag":"BT709 conventional SDR signal","implicit_scene_odt":false,"hidden_clipping":false,"lossy":true,"max_component_rmse_gate_codes":rmse,"max_component_abs_gate_codes":peak},
        "audio_contract":{"source_record_start_frame":m.start_frame,"record_binding":"explicit detached caller review, not inferred capture or RTC time","sample_rate":48000,"channels":2,"bits":24,"sample_frames":m.frame_count*AUDIO_FRAME as u64,"samples_per_edit_unit":AUDIO_FRAME,"roles":["FL","FR"],"mxf_sound_tracks":[2001,2002],"source_pcm24_interleaved_sha256":sha256_hex(&pcm.data),"FL_pcm24_sha256":lh,"FR_pcm24_sha256":rh,"source_bwf_time_reference":null,"exact_pcm_no_gain_or_resample":true},
        "physical":physical,"sdk":sdk,"trusted_tools":tools,"encoded_vc3_sha256":esh,"encoded_vc3_bytes":elen,"frames":rows});
    st.check()?;
    fs::remove_dir_all(&workdir).map_err(io)?;
    let mb = serde_json::to_vec_pretty(&summary).map_err(|e| e.to_string())?;
    let ms = sha256_hex(&mb);
    write_new(&st.path.join("manifest.json"), &mb)?;
    // Do one final source seal immediately before no-replace publication.
    read_guarded(
        &manifest_path,
        None,
        false,
        Some((md, manifest_bytes)),
        MAX_JSON,
    )?;
    for row in &m.frames {
        read_guarded(
            &member(&root, &row.file)?,
            None,
            false,
            Some((&row.sha256, row.bytes)),
            MAX_EXR,
        )?;
    }
    read_guarded(
        &audio_path,
        None,
        false,
        Some((ad, audio_bytes)),
        audio_bound,
    )?;
    read_guarded(
        &master,
        None,
        false,
        Some((&physical.sha256, physical.bytes)),
        mxfcap,
    )?;
    st.check()?;
    package::sync_dir(&st.path)?;
    crate::guard::check();
    package::publish(&st.path, &dest)?;
    st.published = true;
    let synced = cfg!(unix)
        && package::sync_dir(dest.parent().ok_or("OP1a destination parent missing")?).is_ok();
    Ok(
        json!({"directory":dest,"master":dest.join("master.mxf"),"manifest":dest.join("manifest.json"),"manifest_sha256":ms,"master_sha256":physical.sha256,"master_bytes":physical.bytes,"edit_units":m.frame_count,"material_start_timecode":tc_text,"record_rate":"25/1","audio_samples_per_unit":AUDIO_FRAME,"pcm_sample_frames":m.frame_count*AUDIO_FRAME as u64,"verified":true,"parent_directory_synced":synced,"profile":"bounded detached reviewed 1080p25 VC-3 185x OP1a plus exact PCM24 stereo; not generic OP1a, AS-11 or DPP certification"}),
    )
}
pub fn commands() -> Vec<Command> {
    vec![Command{name:"export_verified_op1a_master",mutates:false,description:"Publish a verified reviewed 1080p25 VC-3 DNxHD185x OP1a master with exact 48k PCM24 FL/FR. Detached native Kimo FLOAT32 Rec709 100-nit picture print plus explicitly reviewed audio print (exact 1920 samples/frame and caller record start) with non-drop timecode. Native legal 10-bit co-sited YCbCr, no RGB8 or hidden grade/clamp; BBC BMX physical partition/index/CDCI and stereo MCA labels, all actual decoded YUV10 rasters quality-checked and exact PCM24 bytes, private SHA-pinned tools and source snapshots. Strict single profile, no overwrite, no generic timeline transfer/AS-11 certification.",
schema:obj(vec![("picture_directory",s("absolute native Kimo picture print directory")),("picture_manifest_sha256",s("externally reviewed exact SHA256 of manifest.json")),("audio_path",s("absolute detached 48k stereo PCM24 .wav with no BWF acquisition timing")),("audio_sha256",s("externally reviewed full exact audio print SHA256")),("audio_record_start_frame",json!({"type":"integer","minimum":0,"maximum":MAX_RECORD-1})),("input_profile",json!({"type":"string","enum":[PROFILE]})),("audio_role",json!({"type":"string","enum":[ROLE]})),("record_zero_timecode",s("explicit 25fps non-drop timeline-zero HH:MM:SS:FF")),("dest_dir",s("new absolute verified OP1a output directory")),("max_work_mib",json!({"type":"integer","minimum":128,"maximum":1024,"default":512})),("max_component_rmse_codes",json!({"type":"number","minimum":0.01,"maximum":4,"default":4})),("max_error_codes",json!({"type":"integer","minimum":1,"maximum":64,"default":64}))],&["picture_directory","picture_manifest_sha256","audio_path","audio_sha256","audio_record_start_frame","input_profile","audio_role","record_zero_timecode","dest_dir"]),run:export},avid_atom::command()]
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn op1a_stage_never_removes_competing_recreated_directory() {
        static S: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "kimo-op1a-stage-test-{}-{}",
            std::process::id(),
            S.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&root).unwrap();
        let root = root.canonicalize().unwrap();
        let d = root.join("delivery");
        let mut st = stage(&d).unwrap();
        let old = st.path.clone();
        fs::rename(&st.path, &d).unwrap();
        st.published = true;
        fs::create_dir(&old).unwrap();
        fs::write(old.join("competitor"), b"unchanged").unwrap();
        drop(st);
        assert_eq!(fs::read(old.join("competitor")).unwrap(), b"unchanged");
        let fail = root.join("failed");
        let st = stage(&fail).unwrap();
        let old = st.path.clone();
        let moved = root.join("moved");
        fs::rename(&old, &moved).unwrap();
        fs::create_dir(&old).unwrap();
        fs::write(old.join("competitor"), b"safe").unwrap();
        #[cfg(unix)]
        {
            assert!(st.check().is_err());
            drop(st);
            assert_eq!(fs::read(old.join("competitor")).unwrap(), b"safe");
        }
        #[cfg(not(unix))]
        {
            let mut st = st;
            st.published = true;
            drop(st);
        }
        fs::remove_dir_all(root).unwrap();
    }
}
