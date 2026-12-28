//! Optional fast original-only decode window. Admission is complete bounded
//! integer packet-clock evidence, a real preceding H.264 IDR, and an exact
//! matching raw RGBA/framehash side stream from the same decoded window.
//! No proof or a failed candidate is never a cache entry: the caller runs
//! its unchanged canonical in-point decode instead.
use super::*;
use serde_json::Value;
use std::{
    collections::VecDeque,
    io::{Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

const MAX_SOURCE_BYTES: u64 = 256 << 20;
const MAX_PACKETS: usize = 216_000;
const MAX_PACKET_PROBE: usize = 32 << 20;
const MAX_KEY_BYTES: usize = 8 << 20;
const MAX_KEY_CHECKS: usize = 4;
const MAX_PREROLL_FRAMES: i64 = 600;
const CACHE_ENTRIES: usize = 4;
const MAX_WINDOW_FRAMES: usize = 256;
const MAX_AUDIT_BYTES: usize = 64 << 10;

#[derive(Debug, Clone, Copy)]
struct Key {
    pts: i64,
    offset: u64,
    size: usize,
}
#[derive(Debug)]
pub(super) struct Proof {
    pub(super) width: u32,
    pub(super) height: u32,
    pub(super) tb_num: i64,
    pub(super) tb_den: i64,
    pub(super) step: i64,
    pub(super) frames: i64,
    keys: Vec<Key>,
}
struct Entry {
    canonical: PathBuf,
    fingerprint: crate::proxy::Fingerprint,
    proof: Arc<Proof>,
}
static PROOFS: std::sync::LazyLock<Mutex<VecDeque<Entry>>> =
    std::sync::LazyLock::new(|| Mutex::new(VecDeque::new()));
fn same(a: &crate::proxy::Fingerprint, b: &crate::proxy::Fingerprint) -> bool {
    a.stamp == b.stamp && a.sha256 == b.sha256
}
fn remaining(deadline: Instant) -> Result<Duration, String> {
    let r = deadline.saturating_duration_since(Instant::now());
    if r.is_zero() {
        Err("certified original seek deadline exceeded".into())
    } else {
        Ok(r)
    }
}
// The proof and actual decoder must consume exactly the same bytes. A
// regular source name can be replaced while FFprobe/FFmpeg reopen it even
// when before/after pathname digests agree. Copy one bounded regular-handle
// read into a uniquely owned private read-only snapshot; every native seek
// access then uses only that snapshot. The original is rehashed on return.
fn regular_stamp_bound(meta: &std::fs::Metadata, cap: u64) -> Result<crate::proxy::Stamp, String> {
    if !meta.is_file() || meta.file_type().is_symlink() {
        return Err("certified seek input must be a regular nonsymlink file".into());
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
        if meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return Err("certified seek refuses reparse-point inputs".into());
        }
    }
    let bytes = meta.len();
    if bytes == 0 || bytes > cap {
        return Err(if cap == MAX_SOURCE_BYTES {
            "original beyond certified seek 256 MiB source budget"
        } else {
            "original beyond bounded regular-file byte budget"
        }
        .into());
    }
    let time = meta
        .modified()
        .map_err(|e| e.to_string())?
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|e| e.to_string())?;
    Ok(crate::proxy::Stamp {
        bytes,
        modified_ns: time.as_nanos().to_string(),
    })
}
pub(super) fn open_regular(path: &Path) -> Result<std::fs::File, String> {
    open_regular_bound(path, MAX_SOURCE_BYTES)
}
fn open_regular_bound(path: &Path, cap: u64) -> Result<std::fs::File, String> {
    let before = regular_stamp_bound(
        &std::fs::symlink_metadata(path).map_err(|e| e.to_string())?,
        cap,
    )?;
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        // Open reparse object itself rather than following a replacement.
        const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x00200000;
        options.custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);
    }
    let f = options.open(path).map_err(|e| e.to_string())?;
    if regular_stamp_bound(&f.metadata().map_err(|e| e.to_string())?, cap)? != before {
        return Err("source changed while opening certified seek input".into());
    }
    Ok(f)
}
#[cfg(test)]
fn copy_hash_exact(
    input: &mut impl Read,
    output: Option<&mut dyn Write>,
    expected: u64,
    deadline: Instant,
) -> Result<String, String> {
    copy_hash_exact_bound(input, output, expected, MAX_SOURCE_BYTES, deadline)
}
fn copy_hash_exact_bound(
    input: &mut impl Read,
    mut output: Option<&mut dyn Write>,
    expected: u64,
    cap: u64,
    deadline: Instant,
) -> Result<String, String> {
    if expected == 0 || expected > cap || cap == u64::MAX {
        return Err("invalid bounded original copy extent".into());
    }
    let mut hash = crate::deps::Sha256::new();
    let mut buf = vec![0u8; 1 << 20];
    let mut copied = 0u64;
    loop {
        crate::guard::check();
        remaining(deadline)?;
        // No matter whether a file grows or returns a stream, the local
        // certified path reads at most the admitted extent plus one byte.
        let want = (expected + 1 - copied).min(buf.len() as u64) as usize;
        let n = input.read(&mut buf[..want]).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        copied += n as u64;
        if copied > expected {
            return Err("original grew during bounded certified copy".into());
        }
        hash.update(&buf[..n]);
        if let Some(w) = output.as_deref_mut() {
            w.write_all(&buf[..n]).map_err(|e| e.to_string())?;
        }
    }
    if copied != expected {
        return Err("truncated original during bounded certified copy".into());
    }
    Ok(hash.finish_hex())
}
pub(super) fn verify_original_fingerprint(
    path: &Path,
    expected: &crate::proxy::Fingerprint,
    deadline: Instant,
) -> Result<(), String> {
    if !same(expected, &bounded_fingerprint(path, None, deadline)?) {
        return Err("original source changed since continuation binding".into());
    }
    Ok(())
}
fn bounded_fingerprint(
    path: &Path,
    output: Option<&mut dyn Write>,
    deadline: Instant,
) -> Result<crate::proxy::Fingerprint, String> {
    fingerprint_bound(path, output, MAX_SOURCE_BYTES, deadline)
}
/// Full regular-handle digest, never the global path/stat hash cache. Only
/// generated canonical-job chunk receipts may use a larger explicit cap;
/// all original snapshot/certified seek operations retain their 256 MiB cap.
pub(super) fn fresh_chunk_fingerprint(
    path: &Path,
    cap: u64,
    deadline: Instant,
) -> Result<crate::proxy::Fingerprint, String> {
    fingerprint_bound(path, None, cap, deadline)
}
fn fingerprint_bound(
    path: &Path,
    output: Option<&mut dyn Write>,
    cap: u64,
    deadline: Instant,
) -> Result<crate::proxy::Fingerprint, String> {
    let mut f = open_regular_bound(path, cap)?;
    let stamp = regular_stamp_bound(&f.metadata().map_err(|e| e.to_string())?, cap)?;
    let sha256 = copy_hash_exact_bound(&mut f, output, stamp.bytes, cap, deadline)?;
    if regular_stamp_bound(&f.metadata().map_err(|e| e.to_string())?, cap)? != stamp
        || regular_stamp_bound(
            &std::fs::symlink_metadata(path).map_err(|e| e.to_string())?,
            cap,
        )? != stamp
    {
        return Err("original changed during bounded certified read".into());
    }
    Ok(crate::proxy::Fingerprint { stamp, sha256 })
}
struct SnapshotDir(PathBuf);
impl SnapshotDir {
    fn reserve(deadline: Instant) -> Result<Self, String> {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        loop {
            let path = std::env::temp_dir().join(format!(
                "kimo-private-original-seek-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
            ));
            let mut builder = std::fs::DirBuilder::new();
            #[cfg(unix)]
            {
                use std::os::unix::fs::DirBuilderExt;
                builder.mode(0o700);
            }
            match builder.create(&path) {
                Ok(()) => return Ok(Self(path)),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                    crate::guard::check();
                    remaining(deadline)?;
                }
                Err(e) => return Err(e.to_string()),
            }
        }
    }
}
impl Drop for SnapshotDir {
    fn drop(&mut self) {
        // Windows will not remove a readonly staged input until its
        // attribute is cleared. The directory and file are owned by us.
        #[cfg(windows)]
        {
            for name in ["source.mp4", "source.mkv"] {
                let member = self.0.join(name);
                if let Ok(m) = std::fs::symlink_metadata(&member) {
                    if m.is_file() && !m.file_type().is_symlink() {
                        let mut p = m.permissions();
                        p.set_readonly(false);
                        let _ = std::fs::set_permissions(&member, p);
                    }
                }
            }
        }
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
pub(super) struct Snapshot {
    root: SnapshotDir,
    member: PathBuf,
    original_fp: crate::proxy::Fingerprint,
    sealed_fp: crate::proxy::Fingerprint,
}
impl Snapshot {
    pub(super) fn capture(original: &Path, deadline: Instant) -> Result<Self, String> {
        Self::capture_named(original, deadline, "source.mp4")
    }
    /// The strict native FFV1/Matroska caller separately admits the exact
    /// codec, raster, color and source pin. Only this known fixed alternate
    /// snapshot member is exposed; no user-provided extension/path.
    pub(super) fn capture_ffv1(original: &Path, deadline: Instant) -> Result<Self, String> {
        if !original
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("mkv"))
        {
            return Err("immutable FFV1 snapshot requires a local .mkv original".into());
        }
        Self::capture_named(original, deadline, "source.mkv")
    }
    fn capture_named(
        original: &Path,
        deadline: Instant,
        name: &'static str,
    ) -> Result<Self, String> {
        let root = SnapshotDir::reserve(deadline)?;
        let member = root.0.join(name);
        let mut o = std::fs::OpenOptions::new();
        o.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            o.mode(0o600);
        }
        let mut file = o.open(&member).map_err(|e| e.to_string())?;
        let original_fp = bounded_fingerprint(original, Some(&mut file), deadline)?;
        file.flush().map_err(|e| e.to_string())?;
        let mut permissions = file.metadata().map_err(|e| e.to_string())?.permissions();
        permissions.set_readonly(true);
        file.set_permissions(permissions)
            .map_err(|e| e.to_string())?;
        drop(file);
        let sealed_fp = bounded_fingerprint(&member, None, deadline)?;
        if sealed_fp.stamp.bytes != original_fp.stamp.bytes
            || sealed_fp.sha256 != original_fp.sha256
        {
            return Err("private snapshot does not match original copied bytes".into());
        }
        Ok(Self {
            root,
            member,
            original_fp,
            sealed_fp,
        })
    }
    pub(super) fn member(&self) -> &Path {
        &self.member
    }
    pub(super) fn original_fingerprint(&self) -> &crate::proxy::Fingerprint {
        &self.original_fp
    }
    pub(super) fn verify_snapshot(&self, deadline: Instant) -> Result<(), String> {
        if !same(
            &self.sealed_fp,
            &bounded_fingerprint(&self.member, None, deadline)?,
        ) {
            return Err("private seek snapshot changed".into());
        }
        Ok(())
    }
    pub(super) fn verify_original(&self, original: &Path, deadline: Instant) -> Result<(), String> {
        if !same(
            &self.original_fp,
            &bounded_fingerprint(original, None, deadline)?,
        ) {
            return Err("original changed during candidate decode".into());
        }
        Ok(())
    }
}
fn int(v: &Value) -> Option<i64> {
    v.as_i64().or_else(|| v.as_str()?.parse().ok())
}
fn ratio(v: &Value) -> Option<(i64, i64)> {
    let (a, b) = v.as_str()?.split_once('/')?;
    let a = a.parse().ok()?;
    let b = b.parse().ok()?;
    ((1..=i64::from(i32::MAX)).contains(&a) && (1..=i64::from(i32::MAX)).contains(&b))
        .then_some((a, b))
}
pub(super) fn probe(
    path: &Path,
    args: &[&str],
    cap: usize,
    deadline: Instant,
) -> Result<Value, String> {
    crate::resource_limits::reserve(cap.saturating_mul(5))?;
    let mut cmd = Command::new("ffprobe");
    cmd.args([
        "-v",
        "error",
        "-threads",
        "1",
        "-protocol_whitelist",
        "file,pipe",
        "-format_whitelist",
        "mov",
    ])
    .args(args)
    .args(["-of", "json"])
    .arg(path);
    let b = crate::color::process::decode_capture(&mut cmd, cap, remaining(deadline)?)?;
    serde_json::from_slice(&b).map_err(|e| e.to_string())
}
pub(super) fn parse_clock(
    h: &Value,
    packets: &Value,
    rate: craft_timeline::time::FrameRate,
    file_bytes: u64,
) -> Result<Proof, String> {
    let streams = h["streams"].as_array().ok_or("missing source streams")?;
    let picture: Vec<_> = streams
        .iter()
        .filter(|s| s["codec_type"] == "video")
        .collect();
    if picture.len() != 1
        || streams
            .iter()
            .any(|s| s["codec_type"] != "video" && s["codec_type"] != "audio")
    {
        return Err("not a single original picture stream".into());
    }
    let s = picture[0];
    // The optional native optimization never guesses a codec/color/clock.
    // An original with an unsupported interpretation keeps its canonical
    // decoder, including all VFR, managed color and nonzero-origin media.
    if !h["format"]["format_name"]
        .as_str()
        .is_some_and(|f| f.split(',').any(|f| f == "mp4"))
        || h["format"]["start_time"]
            .as_str()
            .and_then(|v| v.parse::<f64>().ok())
            != Some(0.)
        || s["codec_name"] != "h264"
        || s["codec_tag_string"] != "avc1"
        || int(&s["nal_length_size"]) != Some(4)
        || s["pix_fmt"] != "yuv420p"
        || s["sample_aspect_ratio"] != "1:1"
        || s["field_order"] != "progressive"
        || int(&s["start_pts"]) != Some(0)
        || int(&s["disposition"]["attached_pic"]).unwrap_or(0) != 0
        || s["tags"].get("rotate").is_some()
        || s["side_data_list"]
            .as_array()
            .is_some_and(|a| !a.is_empty())
        || s["color_range"] != "tv"
        || !["bt709", "bt470bg", "smpte170m"].contains(&s["color_space"].as_str().unwrap_or(""))
        || !["bt709", "bt470bg", "smpte170m"].contains(&s["color_primaries"].as_str().unwrap_or(""))
        || !["bt709", "smpte170m", "iec61966-2-1"]
            .contains(&s["color_transfer"].as_str().unwrap_or(""))
        || !["left", "center"].contains(&s["chroma_location"].as_str().unwrap_or(""))
    {
        return Err("source interpretation not eligible for certified original seek".into());
    }
    for field in ["r_frame_rate", "avg_frame_rate"] {
        let (n, d) = ratio(&s[field]).ok_or("missing source rate")?;
        if i128::from(n) * i128::from(rate.den) != i128::from(d) * i128::from(rate.num) {
            return Err("native/project rates differ".into());
        }
    }
    let dim = |key: &str| {
        int(&s[key])
            .and_then(|n| u32::try_from(n).ok())
            .filter(|n| *n > 0 && *n <= 4096)
            .ok_or("unsafe original raster for certified seek")
    };
    let (width, height) = (dim("width")?, dim("height")?);
    let (tb_num, tb_den) = ratio(&s["time_base"]).ok_or("missing exact source timebase")?;
    let step_num = i128::from(tb_den) * i128::from(rate.den);
    let step_den = i128::from(tb_num) * i128::from(rate.num);
    if step_num % step_den != 0 {
        return Err("native timebase cannot represent every record frame".into());
    }
    let step = i64::try_from(step_num / step_den)
        .ok()
        .filter(|s| *s > 0)
        .ok_or("invalid packet tick step")?;
    let frames = int(&s["nb_frames"])
        .filter(|n| (1..=MAX_PACKETS as i64).contains(n))
        .ok_or("missing/bounded native frame count")?;
    if frames.checked_mul(step) != int(&s["duration_ts"]) {
        return Err("native exclusive extent differs from CFR lattice".into());
    }
    let rows = packets["packets"]
        .as_array()
        .filter(|a| a.len() == frames as usize)
        .ok_or("incomplete native packet inventory")?;
    let mut seen = vec![false; frames as usize];
    let mut keys = Vec::new();
    for p in rows {
        crate::guard::check();
        let pts = int(&p["pts"])
            .filter(|n| *n >= 0 && *n % step == 0)
            .ok_or("non-CFR packet PTS")?;
        let i = usize::try_from(pts / step)
            .ok()
            .filter(|i| *i < seen.len())
            .ok_or("packet PTS outside CFR extent")?;
        if seen[i] || int(&p["duration"]) != Some(step) {
            return Err("duplicate or irregular native packet clock".into());
        }
        seen[i] = true;
        let flags = p["flags"]
            .as_str()
            .filter(|f| !f.contains('D') && !f.contains('C'))
            .ok_or("discard/corrupt native packet")?;
        if flags.contains('K') {
            let offset = int(&p["pos"])
                .and_then(|n| u64::try_from(n).ok())
                .ok_or("missing sync packet position")?;
            let size = int(&p["size"])
                .and_then(|n| usize::try_from(n).ok())
                .filter(|n| *n > 0 && *n <= MAX_KEY_BYTES)
                .ok_or("sync packet exceeds bound")?;
            if offset
                .checked_add(size as u64)
                .is_none_or(|end| end > file_bytes)
            {
                return Err("sync packet exceeds source extent".into());
            }
            keys.push(Key { pts, offset, size });
        }
    }
    keys.sort_by_key(|k| k.pts);
    if seen.iter().any(|x| !*x) || keys.first().is_none_or(|k| k.pts != 0) {
        return Err("incomplete native CFR lattice or missing first sync packet".into());
    }
    Ok(Proof {
        width,
        height,
        tb_num,
        tb_den,
        step,
        frames,
        keys,
    })
}
fn acquire(
    original: &Path,
    snapshot: &Snapshot,
    rate: craft_timeline::time::FrameRate,
    deadline: Instant,
) -> Result<Arc<Proof>, String> {
    let fp = &snapshot.original_fp;
    {
        let mut cache = PROOFS.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(i) = cache
            .iter()
            .position(|e| e.canonical == original && same(&e.fingerprint, fp))
        {
            let e = cache.remove(i).ok_or("seek proof vanished")?;
            let proof = e.proof.clone();
            cache.push_front(e);
            // A compressed original can be reused only on its exact proven
            // native/project rate; don't reinterpret a cached integer step.
            if i128::from(proof.step) * i128::from(proof.tb_num) * i128::from(rate.num)
                != i128::from(proof.tb_den) * i128::from(rate.den)
            {
                return Err("cached original clock not record rate".into());
            }
            return Ok(proof);
        }
    }
    let h = probe(
        &snapshot.member,
        &["-show_streams", "-show_format"],
        1 << 20,
        deadline,
    )?;
    // Header-only admission before demuxing packets. Refuse unknown/large
    // counts instead of an unconstrained scan of an arbitrary original.
    let streams = h["streams"].as_array().ok_or("missing source streams")?;
    let s = streams
        .iter()
        .find(|s| s["codec_type"] == "video")
        .ok_or("no native source picture")?;
    if s["codec_name"] != "h264"
        || int(&s["nb_frames"]).is_none_or(|n| !(1..=MAX_PACKETS as i64).contains(&n))
    {
        return Err("source packet admission refused".into());
    }
    for field in ["r_frame_rate", "avg_frame_rate"] {
        let (n, d) = ratio(&s[field]).ok_or("unverified source rate")?;
        if i128::from(n) * i128::from(rate.den) != i128::from(d) * i128::from(rate.num) {
            return Err("source is not exact native project-rate CFR".into());
        }
    }
    let packet_cap = (int(&s["nb_frames"]).unwrap_or(0) as usize)
        .saturating_mul(160)
        .saturating_add(4096)
        .min(MAX_PACKET_PROBE);
    let p = probe(
        &snapshot.member,
        &[
            "-select_streams",
            "v:0",
            "-show_packets",
            "-show_entries",
            "packet=pts,duration,pos,size,flags",
        ],
        packet_cap,
        deadline,
    )?;
    let proof = Arc::new(parse_clock(&h, &p, rate, fp.stamp.bytes)?);
    snapshot.verify_snapshot(deadline)?;
    let mut cache = PROOFS.lock().unwrap_or_else(|e| e.into_inner());
    cache.retain(|e| e.canonical != original);
    cache.push_front(Entry {
        canonical: original.to_owned(),
        fingerprint: fp.clone(),
        proof: proof.clone(),
    });
    cache.truncate(CACHE_ENTRIES);
    Ok(proof)
}
pub(super) fn is_idr(bytes: &[u8]) -> bool {
    let mut i = 0;
    let mut saw = false;
    while i < bytes.len() {
        if bytes.len() - i < 4 {
            return false;
        }
        let len = u32::from_be_bytes(bytes[i..i + 4].try_into().unwrap()) as usize;
        i += 4;
        if len == 0 || len > bytes.len() - i {
            return false;
        }
        let header = bytes[i];
        if header & 0x80 != 0 {
            return false;
        }
        match header & 0x1f {
            5 => saw = true,
            6..=12 => {}
            _ => return false,
        }
        i += len;
    }
    saw
}
fn preceding_idr(path: &Path, proof: &Proof, target: i64) -> Result<i64, String> {
    let end = proof.keys.partition_point(|k| k.pts <= target);
    let mut file = open_regular(path)?;
    for key in proof.keys[..end].iter().rev().take(MAX_KEY_CHECKS) {
        if key.pts <= 0 || (target - key.pts) / proof.step > MAX_PREROLL_FRAMES {
            break;
        }
        crate::resource_limits::reserve(key.size)?;
        file.seek(SeekFrom::Start(key.offset))
            .map_err(|e| e.to_string())?;
        let mut b = vec![0; key.size];
        file.read_exact(&mut b).map_err(|e| e.to_string())?;
        if is_idr(&b) {
            return Ok(key.pts);
        }
    }
    Err("no bounded preceding actual AVC IDR; use canonical decode".into())
}
fn audit(
    text: &str,
    raw: &[u8],
    fs: usize,
    start: i64,
    n: usize,
    proof: &Proof,
) -> Result<(), String> {
    let tb = format!("#tb 0: {}/{}", proof.tb_num, proof.tb_den);
    if !text.lines().any(|l| l == tb)
        || !text.lines().any(|l| l == "#hash: SHA256")
        || raw.len() != fs.checked_mul(n).ok_or("candidate byte overflow")?
    {
        return Err("candidate framehash/byte/clock proof missing".into());
    }
    let mut count = 0usize;
    for line in text
        .lines()
        .filter(|l| !l.starts_with('#') && !l.is_empty())
    {
        let p: Vec<_> = line.split(',').map(str::trim).collect();
        if count >= n || p.len() != 6 {
            return Err("candidate audit frame count differs".into());
        }
        let pts = start
            .checked_add(
                (count as i64)
                    .checked_mul(proof.step)
                    .ok_or("candidate PTS overflow")?,
            )
            .ok_or("candidate PTS overflow")?;
        if p[0] != "0"
            || p[1].parse::<i64>().ok() != Some(pts)
            || p[2].parse::<i64>().ok() != Some(pts)
            || p[3].parse::<i64>().ok() != Some(proof.step)
            || p[4].parse::<usize>().ok() != Some(fs)
            || p[5] != crate::deps::sha256_hex(&raw[count * fs..(count + 1) * fs])
        {
            return Err("candidate native PTS or complete raw picture hash differs".into());
        }
        count += 1;
    }
    if count != n {
        return Err("candidate framehash incomplete".into());
    }
    Ok(())
}
struct AuditFile(PathBuf);
impl Drop for AuditFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}
fn audit_file(snapshot: &Snapshot) -> Result<AuditFile, String> {
    let path = snapshot.root.0.join("window.framehash");
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)
        .map_err(|e| e.to_string())?;
    Ok(AuditFile(path))
}
fn decode_snapshot_candidate(
    snapshot: &Snapshot,
    proof: &Proof,
    first: i64,
    n: usize,
    fit: &str,
    fs: usize,
    deadline: Instant,
) -> Result<Vec<u8>, String> {
    if first < 0
        || n == 0
        || n > MAX_WINDOW_FRAMES
        || first
            .checked_add(n as i64)
            .is_none_or(|end| end > proof.frames)
    {
        return Err("candidate outside certified source extent".into());
    }
    let start = first
        .checked_mul(proof.step)
        .ok_or("candidate PTS overflow")?;
    let end = (first + n as i64)
        .checked_mul(proof.step)
        .ok_or("candidate PTS overflow")?;
    let key = preceding_idr(&snapshot.member, proof, start)?;
    let us = (i128::from(key) * i128::from(proof.tb_num) * 1_000_000 / i128::from(proof.tb_den))
        .checked_sub(1)
        .filter(|u| *u >= 0)
        .ok_or("invalid IDR seek origin")?;
    let seek = format!("{}.{:06}", us / 1_000_000, us % 1_000_000);
    let rate = format!("{}:{}", proof.tb_num, proof.tb_den);
    let filter = format!(
        "[0:v:0]trim=start_pts={start}:end_pts={end},{fit},format=rgba,split=2[raw][audit]"
    );
    let audit_path = audit_file(snapshot)?;
    let mut cmd = Command::new("ffmpeg");
    cmd.args([
        "-v",
        "error",
        "-xerror",
        "-nostdin",
        "-threads",
        "1",
        "-copyts",
        "-ss",
        &seek,
        "-noautorotate",
        "-protocol_whitelist",
        "file,pipe",
        "-format_whitelist",
        "mov",
        "-err_detect",
        "explode",
        "-i",
    ])
    .arg(&snapshot.member)
    .args([
        "-filter_complex_threads",
        "1",
        "-filter_complex",
        &filter,
        "-map",
        "[raw]",
        "-c:v",
        "rawvideo",
        "-threads:v",
        "1",
        "-pix_fmt",
        "rgba",
        "-enc_time_base",
        &rate,
        "-fps_mode",
        "passthrough",
        "-frames:v",
        &n.to_string(),
        "-f",
        "rawvideo",
        "pipe:1",
        "-map",
        "[audit]",
        "-c:v",
        "rawvideo",
        "-threads:v",
        "1",
        "-pix_fmt",
        "rgba",
        "-enc_time_base",
        &rate,
        "-fps_mode",
        "passthrough",
        "-frames:v",
        &n.to_string(),
        "-hash",
        "sha256",
        "-f",
        "framehash",
        "-y",
    ])
    .arg(&audit_path.0);
    let raw = crate::color::process::decode_capture(
        &mut cmd,
        fs.checked_mul(n).ok_or("candidate byte overflow")?,
        remaining(deadline)?,
    )?;
    let mut audit_bytes = Vec::new();
    open_regular(&audit_path.0)?
        .take((MAX_AUDIT_BYTES + 1) as u64)
        .read_to_end(&mut audit_bytes)
        .map_err(|e| e.to_string())?;
    if audit_bytes.len() > MAX_AUDIT_BYTES {
        return Err("candidate framehash exceeds audit bound".into());
    }
    let text = std::str::from_utf8(&audit_bytes).map_err(|e| e.to_string())?;
    audit(text, &raw, fs, start, n, proof)?;
    snapshot.verify_snapshot(deadline)?;
    remaining(deadline)?;
    Ok(raw)
}
fn candidate(
    original: &Path,
    snapshot: &Snapshot,
    proof: &Proof,
    first: i64,
    n: usize,
    fit: &str,
    fs: usize,
    deadline: Instant,
) -> Result<Vec<u8>, String> {
    let raw = decode_snapshot_candidate(snapshot, proof, first, n, fit, fs, deadline)?;
    snapshot.verify_original(original, deadline)?;
    Ok(raw)
}

pub(super) enum Attempt {
    /// Unqualified source/window: keep all ordinary decode semantics.
    NotAdmitted,
    /// Admitted source/window whose seek candidate failed: use canonical
    /// decode, but do not silently cache a shorter-than-proven raw window.
    CanonicalRequired,
    Exact(Vec<u8>),
}

pub(super) fn try_decode(
    p: &Project,
    c: &Clip,
    path: &str,
    a: usize,
    n: usize,
    fit: &str,
    fs: usize,
    fps: f64,
) -> Attempt {
    let mut require_complete = false;
    let result = (|| -> Result<Vec<u8>, String> {
        let Source::Media { asset } = &c.source else {
            return Err("not original media".into());
        };
        let original = p.assets.get(asset).ok_or("missing original")?;
        if p.resolve(&original.path) != path
            || p.editorial.pinned_media.contains_key(asset)
            || p.color_pipeline.enabled
            || p.frame_blend_conform
            || c.speed != 1.
            || c.retimed()
            || !matches!(c.time_mode, TimeMode::Normal)
            || c.reverse_picture.is_some()
            || crate::reframe::active(c)
        {
            return Err("unsupported original seek profile".into());
        }
        let rate = crate::ext::reel_edl::exact_rate(fps)?;
        if fps != rate.num as f64 / rate.den as f64 || original.fps != fps {
            return Err("original/project native rate differs".into());
        }
        let in_frames = c.in_point * rate.num as f64 / rate.den as f64;
        let q = in_frames.round();
        if !in_frames.is_finite()
            || c.in_point < 0.
            || q < 0.
            || q > i64::from(i32::MAX) as f64
            || c.in_point
                .to_bits()
                .abs_diff((q * rate.den as f64 / rate.num as f64).to_bits())
                > 2
        {
            return Err("source in-point is not authored at a whole native frame".into());
        }
        let in_frame = q as i64;
        // The existing canonical input-seek interface is microsecond-based;
        // only a representable authored seek boundary has a proven equal
        // phase. Other trims stay on the canonical decoder.
        if i128::from(in_frame) * i128::from(rate.den) * 1_000_000 % i128::from(rate.num) != 0 {
            return Err("source in-point not exact on canonical input seek clock".into());
        }
        let candidate_first = in_frame
            .checked_add(i64::try_from(a).map_err(|_| "record offset overflow")?)
            .ok_or("source ordinal overflow")?;
        let path = Path::new(path);
        if !path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("mp4") || e.eq_ignore_ascii_case("mov"))
            || !std::fs::symlink_metadata(path)
                .map_err(|e| e.to_string())?
                .file_type()
                .is_file()
        {
            return Err("not local regular supported original".into());
        }
        let path = path.canonicalize().map_err(|e| e.to_string())?;
        let deadline = Instant::now()
            .checked_add(Duration::from_secs(
                30.min(crate::guard::limits().timeout_s),
            ))
            .ok_or("seek deadline overflow")?;
        let snapshot = Snapshot::capture(&path, deadline)?;
        let proof = acquire(&path, &snapshot, rate, deadline)?;
        if (proof.width, proof.height) != (original.width, original.height)
            || n == 0
            || n > MAX_WINDOW_FRAMES
            || candidate_first
                .checked_add(n as i64)
                .is_none_or(|end| end > proof.frames)
        {
            return Err("original raster or window does not match complete proof".into());
        }
        require_complete = true;
        candidate(
            &path,
            &snapshot,
            &proof,
            candidate_first,
            n,
            fit,
            fs,
            deadline,
        )
    })();
    match result {
        Ok(raw) => Attempt::Exact(raw),
        Err(_) if require_complete => Attempt::CanonicalRequired,
        Err(_) => Attempt::NotAdmitted,
    }
}

#[cfg(test)]
#[path = "certified_seek/tests.rs"]
mod tests;
