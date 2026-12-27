//! Explicit native-resolution lossless intra preview. Never uses the
//! ordinary approximate/VFR proxy builder. Verify every decoded picture
//! timestamp and byte hash before publishing one full-content-bound file.
use super::{fingerprint, Fingerprint, Proxy};
use crate::model::Project;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    path::{Path, PathBuf},
    process::Command,
    time::{Duration, Instant},
};

const MAX_FRAMES: usize = 21600;
const MAX_SOURCE_BYTES: u64 = 1 << 30;
const MAX_PROXY_BYTES: u64 = 2 << 30;
const MAX_RAW_BYTES: u64 = 128 << 30;
const DEMUX: &str = "mov,matroska,avi,mxf,nut,mpeg,mpegts";
const PROFILE: u32 = 1;
const TAGS: [&str; 5] = [
    "color_range",
    "color_space",
    "color_primaries",
    "color_transfer",
    "chroma_location",
];
const TAG_ARGS: [&str; 5] = [
    "-color_range",
    "-colorspace",
    "-color_primaries",
    "-color_trc",
    "-chroma_sample_location",
];

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VerifiedCfr {
    pub version: u32,
    pub native_yuv420p_frame_hashes_sha256: String,
}
fn good_sha(s: &str) -> bool {
    s.len() == 64
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}
fn metadata(p: &Project, id: &str, q: &Proxy) -> Result<(), String> {
    let v = q
        .verified_cfr
        .as_ref()
        .ok_or("verified proxy profile absent")?;
    let a = p
        .assets
        .get(id)
        .ok_or("verified proxy has no native original asset")?;
    if v.version != PROFILE
        || !good_sha(&v.native_yuv420p_frame_hashes_sha256)
        || !good_sha(&q.source.sha256)
        || !good_sha(&q.proxy.sha256)
        || q.source.stamp.bytes == 0
        || q.source.stamp.bytes > MAX_SOURCE_BYTES
        || q.proxy.stamp.bytes == 0
        || q.proxy.stamp.bytes > MAX_PROXY_BYTES
        || q.fps_num == 0
        || q.fps_den == 0
        || !(1..=MAX_FRAMES).contains(&q.frames)
        || q.source_width != q.width
        || q.source_height != q.height
        || (a.width, a.height) != (q.width, q.height)
        || a.fps != q.fps_num as f64 / q.fps_den as f64
        || !Path::new(&q.path)
            .extension()
            .is_some_and(|x| x.eq_ignore_ascii_case("mp4"))
    {
        return Err("malformed or mismatched verified proxy record".into());
    }
    let count = u64::from(q.width)
        .checked_mul(u64::from(q.height))
        .and_then(|n| n.checked_mul(q.frames as u64))
        .ok_or("verified proxy dimensions overflow")?;
    if q.width == 0
        || q.height == 0
        || q.width > 4096
        || q.height > 4096
        || q.width % 2 != 0
        || q.height % 2 != 0
        || count.checked_mul(2).is_none_or(|n| n > MAX_RAW_BYTES)
    {
        return Err("verified proxy record exceeds native pixel/frame limits".into());
    }
    let rate = crate::ext::reel_edl::exact_rate(a.fps)?;
    if (rate.num, rate.den) != (i64::from(q.fps_num), i64::from(q.fps_den)) {
        return Err("verified proxy rate not canonical".into());
    }
    Ok(())
}
pub(crate) fn validate_project(p: &Project) -> Result<(), String> {
    for (id, q) in &p.proxies.entries {
        if q.verified_cfr.is_some() {
            metadata(p, id, q)?;
        }
    }
    Ok(())
}
pub(crate) fn has_verified(p: &Project) -> bool {
    p.proxies.entries.values().any(|q| q.verified_cfr.is_some())
}
pub(crate) fn has_binding(p: &Project, id: &str) -> bool {
    p.proxies
        .entries
        .get(id)
        .is_some_and(|q| q.verified_cfr.is_some())
}
fn canonical_file(p: &str) -> Result<PathBuf, String> {
    let path = Path::new(p);
    if !std::fs::symlink_metadata(path)
        .map_err(|e| e.to_string())?
        .file_type()
        .is_file()
    {
        return Err("verified proxy requires regular nonsymlink local media".into());
    }
    path.canonicalize().map_err(|e| e.to_string())
}
// An offline registered original may legitimately have no file yet. Do
// not fill that pathname with a proxy just because hard-link no-clobber
// would succeed. Resolve existing parent even for absent leaf.
fn prospective(path: &Path) -> Option<PathBuf> {
    if let Ok(c) = path.canonicalize() {
        return Some(c);
    }
    Some(path.parent()?.canonicalize().ok()?.join(path.file_name()?))
}
fn same_path(a: &Path, b: &Path) -> bool {
    if cfg!(windows) {
        a.to_string_lossy().to_lowercase() == b.to_string_lossy().to_lowercase()
    } else {
        a == b
    }
}
fn check_new_destination(p: &Project, dest: &Path) -> Result<(), String> {
    if p.assets
        .values()
        .map(|a| p.resolve(&a.path))
        .chain(p.proxies.entries.values().map(|a| p.resolve(&a.path)))
        .any(|s| prospective(Path::new(&s)).is_some_and(|p| same_path(&p, dest)))
    {
        return Err(
            "verified proxy destination aliases an existing or offline registered media pathname"
                .into(),
        );
    }
    Ok(())
}
fn identity(path: &Path, expected: &Fingerprint, label: &str) -> Result<Fingerprint, String> {
    if super::stamp(path)?.bytes != expected.stamp.bytes {
        return Err(format!("verified proxy {label} content size mismatch"));
    }
    let now = fingerprint(path)?;
    if now.sha256 != expected.sha256 || now.stamp.bytes != expected.stamp.bytes {
        return Err(format!("verified proxy {label} content identity mismatch"));
    }
    Ok(now)
}
fn paths(p: &Project, id: &str, q: &Proxy) -> Result<(PathBuf, PathBuf), String> {
    let a = p.assets.get(id).ok_or("unknown verified proxy original")?;
    let source = canonical_file(&p.resolve(&a.path))?;
    let proxy = canonical_file(&p.resolve(&q.path))?;
    if source == proxy {
        return Err(
            "verified proxy path resolves to its original; use distinct pinned media files".into(),
        );
    }
    // Refuse a proxy path that aliases *any* timeline original or a
    // different registered proxy; never search for candidate filenames.
    for a in p.assets.values() {
        if Path::new(&p.resolve(&a.path)).canonicalize().ok().as_ref() == Some(&proxy) {
            return Err("verified proxy path aliases another registered original".into());
        }
    }
    for (other, entry) in &p.proxies.entries {
        if other != id
            && Path::new(&p.resolve(&entry.path))
                .canonicalize()
                .ok()
                .as_ref()
                == Some(&proxy)
        {
            return Err("verified proxy relocation aliases another registered proxy".into());
        }
    }
    Ok((source, proxy))
}
pub(crate) fn status_qualified(p: &Project, id: &str, q: &Proxy) -> bool {
    p.fps == q.fps_num as f64 / q.fps_den as f64
        && metadata(p, id, q).is_ok()
        && paths(p, id, q).is_ok()
}
/// Explicit selected verified binding. No ordinary or automatic fallback
/// on stale identity. Export/analysis and unsupported managed/pinned inputs
/// bypass this selection and consume their normal originals.
pub(crate) fn preview(p: &Project, id: &str) -> Result<Option<String>, String> {
    let Some(q) = p
        .proxies
        .entries
        .get(id)
        .filter(|q| q.verified_cfr.is_some())
    else {
        return Ok(None);
    };
    if !p.proxies.enabled || p.color_pipeline.enabled || p.editorial.pinned_media.contains_key(id) {
        return Ok(None);
    }
    metadata(p, id, q)?;
    if p.fps != q.fps_num as f64 / q.fps_den as f64 {
        return Err("verified proxy requires exact matching project/source CFR; disable it for a different record clock".into());
    }
    let (source, proxy) = paths(p, id, q)?;
    let os = identity(&source, &q.source, "original")?;
    let ps = identity(&proxy, &q.proxy, "preview file")?;
    if os.stamp != q.source.stamp || ps.stamp != q.proxy.stamp {
        return Err("verified proxy identity is byte-identical but path stamps changed; use explicit proxy_relink".into());
    }
    // Preserve the ordinary renderer's resolver spelling for cache keys.
    Ok(Some(p.resolve(&q.path)))
}
pub(crate) fn rebind(p: &Project, id: &str, q: &mut Proxy, path: &Path) -> Result<(), String> {
    metadata(p, id, q)?;
    let c = canonical_file(path.to_str().ok_or("non-UTF8 verified proxy path")?)?;
    q.path = c.to_str().ok_or("non-UTF8 verified proxy path")?.to_owned();
    let (source, proxy) = paths(p, id, q)?;
    q.source = identity(&source, &q.source, "original")?;
    q.proxy = identity(&proxy, &q.proxy, "preview file")?;
    Ok(())
}

#[derive(Debug)]
struct Native {
    width: u32,
    height: u32,
    num: u32,
    den: u32,
    frames: usize,
    tags: [String; 5],
}
fn int(v: &Value) -> Option<i64> {
    v.as_i64().or_else(|| v.as_str()?.parse().ok())
}
fn ratio(v: &Value) -> Result<(i64, i64), String> {
    let (n, d) = v
        .as_str()
        .and_then(|s| s.split_once('/'))
        .ok_or("missing native clock")?;
    let n = n.parse::<i64>().map_err(|_| "bad native clock")?;
    let d = d.parse::<i64>().map_err(|_| "bad native clock")?;
    if n <= 0 || d <= 0 || n > i64::from(i32::MAX) || d > i64::from(i32::MAX) {
        return Err("unsupported native clock".into());
    }
    Ok((n, d))
}
fn remaining(d: Instant) -> Result<Duration, String> {
    let x = d.saturating_duration_since(Instant::now());
    if x.is_zero() {
        Err("verified proxy deadline exceeded".into())
    } else {
        Ok(x)
    }
}
fn probe(path: &Path, args: &[&str], cap: usize, d: Instant) -> Result<Value, String> {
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
        DEMUX,
    ])
    .args(args)
    .args(["-of", "json"])
    .arg(path);
    let b = crate::color::process::decode_capture(&mut cmd, cap, remaining(d)?)?;
    serde_json::from_slice(&b).map_err(|e| e.to_string())
}
fn native(path: &Path, deadline: Instant, intra: bool) -> Result<Native, String> {
    let h = probe(path, &["-show_streams", "-show_format"], 1 << 20, deadline)?;
    let ss = h["streams"]
        .as_array()
        .ok_or("native source streams missing")?;
    let pictures: Vec<_> = ss.iter().filter(|s| s["codec_type"] == "video").collect();
    if pictures.len() != 1
        || ss
            .iter()
            .any(|s| s["codec_type"] != "video" && s["codec_type"] != "audio")
        || (intra
            && (ss.len() != 1
                || h["format"]["format_name"]
                    .as_str()
                    .is_none_or(|s| !s.split(',').any(|n| n == "mp4"))))
    {
        return Err("verified proxy requires one self-contained native picture stream; proxy itself must be picture-only MP4".into());
    }
    let v = pictures[0];
    let w = int(&v["width"])
        .and_then(|x| u32::try_from(x).ok())
        .ok_or("native width missing")?;
    let he = int(&v["height"])
        .and_then(|x| u32::try_from(x).ok())
        .ok_or("native height missing")?;
    if w == 0
        || he == 0
        || w % 2 != 0
        || he % 2 != 0
        || w > 4096
        || he > 4096
        || v["pix_fmt"] != "yuv420p"
        || v["sample_aspect_ratio"] != "1:1"
        || int(&v["start_pts"]) != Some(0)
        || h["format"]["start_time"]
            .as_str()
            .and_then(|s| s.parse::<f64>().ok())
            != Some(0.)
        || int(&v["disposition"]["attached_pic"]).unwrap_or(0) != 0
        || v["tags"].get("rotate").is_some()
        || v["side_data_list"]
            .as_array()
            .is_some_and(|d| !d.is_empty())
        || (intra && (v["codec_name"] != "h264" || int(&v["has_b_frames"]) != Some(0)))
    {
        return Err("verified proxy needs zero-origin square-pixel opaque 8-bit YUV420P movie without display transforms".into());
    }
    let tags: [String; 5] =
        std::array::from_fn(|i| v[TAGS[i]].as_str().unwrap_or("unknown").into());
    if tags[0] != "tv"
        || !["bt709", "bt470bg", "smpte170m"].contains(&tags[1].as_str())
        || !["bt709", "bt470bg", "smpte170m"].contains(&tags[2].as_str())
        || !["bt709", "smpte170m", "iec61966-2-1"].contains(&tags[3].as_str())
        || !["left", "center"].contains(&tags[4].as_str())
    {
        return Err("verified proxy requires explicit supported limited-range SDR matrix/primaries/transfer/chroma tags".into());
    }
    let (n, den) = ratio(&v["r_frame_rate"])?;
    let (an, ad) = ratio(&v["avg_frame_rate"])?;
    let r = crate::ext::reel_edl::exact_rate(n as f64 / den as f64)?;
    if n * ad != an * den || n * r.den != den * r.num {
        return Err("verified proxy refuses VFR or unsupported nominal/average clock".into());
    }
    let (tn, td) = ratio(&v["time_base"])?;
    let at = |t: i64, k: i64| {
        i128::from(t) * i128::from(tn) * i128::from(r.num)
            == i128::from(k) * i128::from(td) * i128::from(r.den)
    };
    let f=probe(path,&["-select_streams","v:0","-show_entries","frame=best_effort_timestamp,duration,pkt_duration,width,height,key_frame,pict_type,interlaced_frame,pix_fmt,color_range,color_space,color_primaries,color_transfer,chroma_location"],8<<20,deadline)?;
    let frames = f["frames"]
        .as_array()
        .filter(|f| (1..=MAX_FRAMES).contains(&f.len()))
        .ok_or("native proxy frame clock evidence missing or exceeds 21600 pictures")?;
    let total = frames.len();
    if u64::from(w) * u64::from(he) * (total as u64) * 2 > MAX_RAW_BYTES {
        return Err("verified proxy raw-picture verification budget exceeded".into());
    }
    let mut last = None;
    for (i, f) in frames.iter().enumerate() {
        crate::guard::check();
        last = int(&f["duration"]).or_else(|| int(&f["pkt_duration"]));
        if int(&f["best_effort_timestamp"]).is_none_or(|t| !at(t, i as i64))
            || last.is_some_and(|n| !at(n, 1))
            || int(&f["width"]) != Some(i64::from(w))
            || int(&f["height"]) != Some(i64::from(he))
            || f["pix_fmt"] != "yuv420p"
            || int(&f["interlaced_frame"]) != Some(0)
            || TAGS
                .iter()
                .enumerate()
                .any(|(j, k)| f[*k].as_str().is_some_and(|v| v != tags[j]))
            || (intra && (int(&f["key_frame"]) != Some(1) || f["pict_type"] != "I"))
        {
            return Err(format!("verified proxy refuses VFR, variable raster/color/interlace or non-intra output at native ordinal {i}"));
        }
    }
    let extent = int(&v["duration_ts"]);
    if extent.is_some_and(|t| !at(t, total as i64)) || (extent.is_none() && last.is_none()) {
        return Err(
            "verified proxy native exclusive picture extent unknown or contradictory".into(),
        );
    }
    Ok(Native {
        width: w,
        height: he,
        num: r.num as u32,
        den: r.den as u32,
        frames: total,
        tags,
    })
}
fn native_hashes(path: &Path, v: &Native, d: Instant) -> Result<Vec<String>, String> {
    let mut cmd = Command::new("ffmpeg");
    cmd.args([
        "-v",
        "error",
        "-xerror",
        "-nostdin",
        "-threads",
        "1",
        "-noautorotate",
        "-protocol_whitelist",
        "file,pipe",
        "-format_whitelist",
        DEMUX,
        "-i",
    ])
    .arg(path)
    .args([
        "-map",
        "0:v:0",
        "-an",
        "-sn",
        "-dn",
        "-c:v",
        "rawvideo",
        "-pix_fmt",
        "yuv420p",
        "-threads:v",
        "1",
        "-enc_time_base",
        &format!("{}:{}", v.den, v.num),
        "-fps_mode",
        "passthrough",
        "-f",
        "framehash",
        "-hash",
        "sha256",
        "-",
    ]);
    let bytes = crate::color::process::decode_capture(&mut cmd, 4 << 20, remaining(d)?)?;
    let text = std::str::from_utf8(&bytes).map_err(|e| e.to_string())?;
    let base = format!("#tb 0: {}/{}", v.den, v.num);
    if !text.lines().any(|l| l == base) || !text.lines().any(|l| l == "#hash: SHA256") {
        return Err("native per-frame hash stream clock/hash type differs".into());
    }
    let mut out = vec![];
    let size = u64::from(v.width) * u64::from(v.height) * 3 / 2;
    for line in text
        .lines()
        .filter(|l| !l.starts_with('#') && !l.is_empty())
    {
        crate::guard::check();
        let f: Vec<_> = line.split(',').map(str::trim).collect();
        let i = out.len() as i64;
        if f.len() != 6
            || f[0] != "0"
            || f[1].parse::<i64>().ok() != Some(i)
            || f[2].parse::<i64>().ok() != Some(i)
            || f[3] != "1"
            || f[4].parse::<u64>().ok() != Some(size)
            || !good_sha(f[5])
            || out.len() >= v.frames
        {
            return Err(
                "decoded native per-ordinal picture hash/byte/clock evidence differs".into(),
            );
        }
        out.push(f[5].into());
    }
    if out.len() != v.frames {
        return Err("decoded native picture hash count differs".into());
    }
    Ok(out)
}
/// Never turn a known stale source into a fresh trusted certificate just
/// because the caller requests another generation. Re-import/review changed
/// footage first; a path and matching raster are not proof of continuity.
fn check_prior_source(p: &Project, id: &str, fp: &Fingerprint) -> Result<(), String> {
    let a = p.assets.get(id).ok_or("missing reviewed original asset")?;
    if p.proxies.entries.get(id).is_some_and(|old| {
        old.source.sha256 != fp.sha256 || old.source.stamp.bytes != fp.stamp.bytes
    }) {
        return Err("prior registered proxy proves different original content; re-import/review the changed original before regeneration".into());
    }
    if let Some(prior) = p.deps.as_ref().and_then(|d| d.get(&a.path)) {
        if (prior.size != 0 && prior.size != fp.stamp.bytes)
            || (prior.hash_mode == "full"
                && (prior.sha256 != fp.sha256 || prior.size != fp.stamp.bytes))
        {
            return Err("prior full dependency or size evidence differs from current original; re-import/review changed original before verified proxy generation".into());
        }
    }
    Ok(())
}
pub(crate) fn generate(
    p: &Project,
    id: &str,
    destination: &str,
    timeout: Duration,
) -> Result<Proxy, String> {
    if p.color_pipeline.enabled || p.editorial.pinned_media.contains_key(id) {
        return Err("verified proxy profile is unmanaged preview only; managed and pinned originals stay native".into());
    }
    let a = p.assets.get(id).ok_or("missing reviewed original asset")?;
    let source = canonical_file(&p.resolve(&a.path))?;
    let dest = PathBuf::from(p.resolve(destination));
    if !dest
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("mp4"))
        || std::fs::symlink_metadata(&dest).is_ok()
    {
        return Err("verified proxy needs a new .mp4 destination; no overwrite".into());
    }
    let parent = dest
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .ok_or("verified proxy needs existing destination parent")?
        .canonicalize()
        .map_err(|e| e.to_string())?;
    let dest = parent.join(
        dest.file_name()
            .ok_or("invalid verified proxy destination")?,
    );
    check_new_destination(p, &dest)?;
    if super::stamp(&source)?.bytes > MAX_SOURCE_BYTES {
        return Err("verified proxy original exceeds 1 GiB admission".into());
    }
    let deadline = Instant::now()
        .checked_add(timeout)
        .ok_or("verified proxy deadline overflow")?;
    let source_fp = fingerprint(&source)?;
    check_prior_source(p, id, &source_fp)?;
    if source_fp.stamp.bytes == 0 {
        return Err("empty verified proxy original".into());
    }
    let v = native(&source, deadline, false)?;
    if (v.width, v.height) != (a.width, a.height)
        || v.num as f64 / v.den as f64 != a.fps
        || p.fps != a.fps
    {
        return Err(
            "verified proxy requires imported native raster and exact matching source/project CFR"
                .into(),
        );
    }
    let before = native_hashes(&source, &v, deadline)?;
    let tmp = loop {
        let path = parent.join(format!(
            ".kimo-verified-proxy-{}-{}.mp4",
            std::process::id(),
            super::NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
        {
            Ok(_) => break super::Temp(path),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                crate::guard::check();
                remaining(deadline)?;
            }
            Err(e) => return Err(e.to_string()),
        }
    };
    let mut cmd = Command::new("ffmpeg");
    cmd.args([
        "-v",
        "error",
        "-xerror",
        "-nostdin",
        "-y",
        "-threads",
        "1",
        "-noautorotate",
        "-protocol_whitelist",
        "file,pipe",
        "-format_whitelist",
        DEMUX,
        "-i",
    ])
    .arg(&source)
    .args([
        "-map",
        "0:v:0",
        "-an",
        "-sn",
        "-dn",
        "-map_metadata",
        "-1",
        "-c:v",
        "libx264",
        "-qp",
        "0",
        "-preset",
        "veryfast",
        "-g",
        "1",
        "-bf",
        "0",
        "-pix_fmt",
        "yuv420p",
        "-threads:v",
        "1",
    ]);
    for i in 0..TAGS.len() {
        cmd.args([TAG_ARGS[i], &v.tags[i]]);
    }
    cmd.args([
        "-enc_time_base",
        &format!("{}:{}", v.den, v.num),
        "-video_track_timescale",
        &v.num.to_string(),
        "-fps_mode",
        "passthrough",
        "-fs",
        &MAX_PROXY_BYTES.to_string(),
        "-f",
        "mp4",
    ])
    .arg(&tmp.0);
    crate::color::process::wait_command(&mut cmd, remaining(deadline)?)?;
    if super::stamp(&tmp.0)?.bytes > MAX_PROXY_BYTES {
        return Err("verified proxy exceeds output byte limit".into());
    }
    let target = native(&tmp.0, deadline, true)?;
    if (
        target.width,
        target.height,
        target.num,
        target.den,
        target.frames,
        &target.tags,
    ) != (v.width, v.height, v.num, v.den, v.frames, &v.tags)
    {
        return Err("verified proxy differs from original raster, exact clock, frame count or color metadata".into());
    }
    let after = native_hashes(&tmp.0, &target, deadline)?;
    if before != after {
        return Err("lossless proxy decoded picture hashes differ from the original".into());
    }
    let proxy_fp = fingerprint(&tmp.0)?;
    let now = identity(&source, &source_fp, "original")?;
    if now.stamp != source_fp.stamp {
        return Err("verified original changed during encode".into());
    }
    let digest = crate::deps::sha256_hex(before.join("\n").as_bytes());
    let q = Proxy {
        path: dest.to_str().ok_or("non-UTF8 proxy destination")?.into(),
        source: source_fp,
        proxy: proxy_fp,
        source_width: v.width,
        source_height: v.height,
        width: v.width,
        height: v.height,
        fps_num: v.num,
        fps_den: v.den,
        frames: v.frames,
        verified_cfr: Some(VerifiedCfr {
            version: PROFILE,
            native_yuv420p_frame_hashes_sha256: digest,
        }),
    };
    metadata(p, id, &q)?;
    crate::guard::check();
    std::fs::hard_link(&tmp.0, &dest)
        .map_err(|e| format!("cannot publish verified proxy without overwrite: {e}"))?;
    Ok(q)
}
