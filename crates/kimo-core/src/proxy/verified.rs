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
const MAX_VFR_FRAMES: usize = 4096;
const MAX_VFR_SECONDS: i128 = 3600;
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
/// Native source clock, not project-grid media indices. An input tick
/// refers to the half-open interval from one original PTS to the next.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VerifiedVfr {
    pub version: u32,
    pub source_time_base_num: u32,
    pub source_time_base_den: u32,
    pub presentation_ticks: Vec<i64>,
    pub exclusive_end_tick: i64,
    pub native_yuv420p_frame_sha256: Vec<String>,
}
impl VerifiedVfr {
    fn validate(&self, frames: usize) -> Result<(), String> {
        let n = i128::from(self.source_time_base_num);
        let d = i128::from(self.source_time_base_den);
        if self.version != PROFILE
            || n == 0
            || d == 0
            || n > i128::from(i32::MAX)
            || d > i128::from(i32::MAX)
            || !(3..=MAX_VFR_FRAMES).contains(&frames)
            || self.presentation_ticks.len() != frames
            || self.presentation_ticks.first() != Some(&0)
            || self.native_yuv420p_frame_sha256.len() != frames
            || self
                .native_yuv420p_frame_sha256
                .iter()
                .any(|h| !good_sha(h))
            || self.exclusive_end_tick
                <= *self
                    .presentation_ticks
                    .last()
                    .ok_or("missing VFR final PTS")?
            || i128::from(self.exclusive_end_tick) * n > MAX_VFR_SECONDS * d
        {
            return Err("malformed verified native VFR map or pixel evidence".into());
        }
        // All intervals positive and bounded; at least two materially
        // different adjacent native gaps, not one-tick container rounding.
        let mut lo = i128::MAX;
        let mut hi = 0i128;
        for w in self.presentation_ticks.windows(2) {
            let gap = i128::from(w[1]) - i128::from(w[0]);
            if gap <= 0 || gap * n > d {
                return Err("invalid verified VFR presentation interval".into());
            }
            lo = lo.min(gap);
            hi = hi.max(gap);
        }
        let tail = (i128::from(self.exclusive_end_tick)
            - i128::from(*self.presentation_ticks.last().unwrap()))
            * n;
        if hi - lo <= 1 || tail > d {
            return Err("native VFR proof needs genuine irregular interior PTS gaps and bounded final extent".into());
        }
        Ok(())
    }
    fn choose(&self, tick: Option<i64>, ordinal: Option<usize>) -> Result<usize, String> {
        match (tick,ordinal){
            (Some(t),None) if (0..self.exclusive_end_tick).contains(&t)=>Ok(self.presentation_ticks.partition_point(|p|*p<=t)-1),
            (None,Some(i)) if i<self.presentation_ticks.len()=>Ok(i),
            _=>Err("specify exactly one in-range source_tick or native ordinal (exclusive source end refused)".into())
        }
    }
}
fn good_sha(s: &str) -> bool {
    s.len() == 64
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}
fn metadata(p: &Project, id: &str, q: &Proxy) -> Result<(), String> {
    match (&q.verified_cfr, &q.verified_vfr) {
        (Some(v), None)
            if v.version == PROFILE && good_sha(&v.native_yuv420p_frame_hashes_sha256) => {}
        (None, Some(v)) => v.validate(q.frames)?,
        _ => return Err("missing, malformed or conflicting verified proxy profiles".into()),
    }
    let a = p
        .assets
        .get(id)
        .ok_or("verified proxy has no native original asset")?;
    if !good_sha(&q.source.sha256)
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
        if q.verified_cfr.is_some() || q.verified_vfr.is_some() {
            metadata(p, id, q)?;
        }
    }
    Ok(())
}
pub(crate) fn has_verified(p: &Project) -> bool {
    p.proxies.entries.values().any(|q| q.verified_cfr.is_some())
}
pub(crate) fn has_vfr(p: &Project) -> bool {
    p.proxies.entries.values().any(|q| q.verified_vfr.is_some())
}
pub(crate) fn has_binding(p: &Project, id: &str) -> bool {
    p.proxies
        .entries
        .get(id)
        .is_some_and(|q| q.verified_cfr.is_some() || q.verified_vfr.is_some())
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
    q.verified_cfr.is_some()
        && q.verified_vfr.is_none()
        && p.fps == q.fps_num as f64 / q.fps_den as f64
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
    vfr: bool,
    time_base: (i64, i64),
    ticks: Vec<i64>,
    exclusive_end: i64,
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
fn native_mode(path: &Path, deadline: Instant, intra: bool, vfr: bool) -> Result<Native, String> {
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
    if (!vfr && n * ad != an * den) || n * r.den != den * r.num {
        return Err("verified proxy refuses VFR or unsupported nominal/average clock".into());
    }
    let (tn, td) = ratio(&v["time_base"])?;
    if vfr && td > 1_000_000_000 {
        return Err("native VFR time base too fine for exact supported MP4 track clock".into());
    }
    let at = |t: i64, k: i64| {
        i128::from(t) * i128::from(tn) * i128::from(r.num)
            == i128::from(k) * i128::from(td) * i128::from(r.den)
    };
    let f=probe(path,&["-select_streams","v:0","-show_entries","frame=best_effort_timestamp,duration,pkt_duration,width,height,key_frame,pict_type,interlaced_frame,pix_fmt,color_range,color_space,color_primaries,color_transfer,chroma_location"],8<<20,deadline)?;
    let frames = f["frames"]
        .as_array()
        .filter(|f| {
            if vfr {
                (3..=MAX_VFR_FRAMES).contains(&f.len())
            } else {
                (1..=MAX_FRAMES).contains(&f.len())
            }
        })
        .ok_or("native proxy frame clock evidence missing or exceeds 21600 pictures")?;
    let total = frames.len();
    if u64::from(w) * u64::from(he) * (total as u64) * 2 > MAX_RAW_BYTES {
        return Err("verified proxy raw-picture verification budget exceeded".into());
    }
    let mut last = None;
    let mut ticks = Vec::with_capacity(total);
    let mut prior_duration: Option<i64> = None;
    let mut lo = i128::MAX;
    let mut hi = 0i128;
    for (i, f) in frames.iter().enumerate() {
        crate::guard::check();
        last = int(&f["duration"]).or_else(|| int(&f["pkt_duration"]));
        let pts =
            int(&f["best_effort_timestamp"]).ok_or("native presentation timestamp missing")?;
        if vfr {
            if i == 0 && pts != 0 || pts < 0 || last.is_some_and(|n| n <= 0) {
                return Err("invalid VFR picture origin or duration".into());
            }
            if let Some(previous) = ticks.last() {
                let gap = i128::from(pts) - i128::from(*previous);
                if gap <= 0
                    || gap * i128::from(tn) > i128::from(td)
                    || prior_duration.is_some_and(|n| i128::from(n) > gap)
                {
                    return Err(format!("VFR original PTS overlap/stall or overlapping declared previous frame duration at ordinal {i}"));
                }
                lo = lo.min(gap);
                hi = hi.max(gap);
            }
            prior_duration = last;
        }
        ticks.push(pts);
        if (!vfr && (!at(pts, i as i64) || last.is_some_and(|n| !at(n, 1))))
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
    let exclusive_end = if vfr {
        let last_pts = *ticks.last().ok_or("missing final VFR PTS")?;
        let from_last = last
            .map(|d| last_pts.checked_add(d).ok_or("VFR final extent overflow"))
            .transpose()?;
        if extent.zip(from_last).is_some_and(|(a, b)| a != b) {
            return Err("VFR exclusive native extent contradicts last decoded frame".into());
        }
        let end = extent
            .or(from_last)
            .ok_or("VFR exclusive native extent is unknown")?;
        let tail = i128::from(end) - i128::from(last_pts);
        if tail <= 0
            || tail * i128::from(tn) > i128::from(td)
            || i128::from(end) * i128::from(tn) > MAX_VFR_SECONDS * i128::from(td)
            || hi - lo <= 1
        {
            return Err("native VFR needs genuine irregular interior PTS gaps and known bounded final extent".into());
        }
        end
    } else {
        if extent.is_some_and(|t| !at(t, total as i64)) || (extent.is_none() && last.is_none()) {
            return Err(
                "verified proxy native exclusive picture extent unknown or contradictory".into(),
            );
        }
        // CFR source clock total is exact by the checks above.
        extent
            .or_else(|| last.and_then(|d| ticks.last()?.checked_add(d)))
            .ok_or("missing CFR native extent")?
    };
    Ok(Native {
        width: w,
        height: he,
        num: r.num as u32,
        den: r.den as u32,
        frames: total,
        tags,
        vfr,
        time_base: (tn, td),
        ticks,
        exclusive_end,
    })
}
fn native_hashes(path: &Path, v: &Native, d: Instant) -> Result<Vec<String>, String> {
    let clock = if v.vfr {
        v.time_base
    } else {
        (i64::from(v.den), i64::from(v.num))
    };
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
        &format!("{}:{}", clock.0, clock.1),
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
    let base = format!("#tb 0: {}/{}", clock.0, clock.1);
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
        let expected = if v.vfr {
            v.ticks
                .get(i as usize)
                .copied()
                .ok_or("excess VFR decoded frame hashes")?
        } else {
            i
        };
        if f.len() != 6
            || f[0] != "0"
            || f[1].parse::<i64>().ok() != Some(expected)
            || f[2].parse::<i64>().ok() != Some(expected)
            || if v.vfr {
                f[3].parse::<i64>().ok().is_none_or(|n| n <= 0)
            } else {
                f[3] != "1"
            }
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
    generate_mode(p, id, destination, timeout, false)
}
pub(crate) fn generate_vfr(
    p: &Project,
    id: &str,
    destination: &str,
    timeout: Duration,
) -> Result<Proxy, String> {
    generate_mode(p, id, destination, timeout, true)
}
fn generate_mode(
    p: &Project,
    id: &str,
    destination: &str,
    timeout: Duration,
    vfr: bool,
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
    let v = native_mode(&source, deadline, false, vfr)?;
    if (v.width, v.height) != (a.width, a.height)
        || v.num as f64 / v.den as f64 != a.fps
        || (!vfr && p.fps != a.fps)
    {
        return Err(
            "verified proxy requires imported native raster and clock; CFR mode requires matching project rate"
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
    let encoder_clock = if vfr {
        (1, v.time_base.1)
    } else {
        (i64::from(v.den), i64::from(v.num))
    };
    cmd.args([
        "-enc_time_base",
        &format!("{}:{}", encoder_clock.0, encoder_clock.1),
        "-video_track_timescale",
        &encoder_clock.1.to_string(),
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
    let target = native_mode(&tmp.0, deadline, true, vfr)?;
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
    if vfr {
        let equal = |a: i64, b: i64| {
            i128::from(a) * i128::from(v.time_base.0) * i128::from(target.time_base.1)
                == i128::from(b) * i128::from(target.time_base.0) * i128::from(v.time_base.1)
        };
        if v.ticks
            .iter()
            .zip(&target.ticks)
            .any(|(a, b)| !equal(*a, *b))
            || !equal(v.exclusive_end, target.exclusive_end)
        {
            return Err(
                "lossless VFR proxy changed native presentation PTS or exclusive final extent"
                    .into(),
            );
        }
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
        verified_cfr: (!vfr).then_some(VerifiedCfr {
            version: PROFILE,
            native_yuv420p_frame_hashes_sha256: digest,
        }),
        verified_vfr: vfr.then(|| VerifiedVfr {
            version: PROFILE,
            source_time_base_num: v.time_base.0 as u32,
            source_time_base_den: v.time_base.1 as u32,
            presentation_ticks: v.ticks,
            exclusive_end_tick: v.exclusive_end,
            native_yuv420p_frame_sha256: before,
        }),
    };
    metadata(p, id, &q)?;
    if let Some(v) = &q.verified_vfr {
        verify_vfr_packet_clock(&tmp.0, v, deadline)?;
    }
    crate::guard::check();
    std::fs::hard_link(&tmp.0, &dest)
        .map_err(|e| format!("cannot publish verified proxy without overwrite: {e}"))?;
    Ok(q)
}

/// The persisted map is not itself an access proof. Recheck the actual
/// immutable all-intra proxy's packet map on every explicit request. Its
/// packets are presentation ordered and pair one-to-one with decoded
/// source pictures verified during generation.
fn verify_vfr_packet_clock(path: &Path, v: &VerifiedVfr, deadline: Instant) -> Result<(), String> {
    let doc = probe(
        path,
        &[
            "-select_streams",
            "v:0",
            "-show_entries",
            "stream=time_base,duration_ts:packet=pts,dts,duration,flags",
            "-show_packets",
        ],
        4 << 20,
        deadline,
    )?;
    let stream = doc["streams"]
        .as_array()
        .filter(|a| a.len() == 1)
        .and_then(|a| a.first())
        .ok_or("verified VFR proxy packet stream missing")?;
    let rate = ratio(&stream["time_base"])?;
    let equal = |a: i64, b: i64| {
        i128::from(a) * i128::from(v.source_time_base_num) * i128::from(rate.1)
            == i128::from(b) * i128::from(rate.0) * i128::from(v.source_time_base_den)
    };
    let packets = doc["packets"]
        .as_array()
        .filter(|a| a.len() == v.presentation_ticks.len())
        .ok_or("verified VFR proxy packet count differs from persisted original PTS map")?;
    for (i, p) in packets.iter().enumerate() {
        crate::guard::check();
        let start = int(&p["pts"]).ok_or("VFR proxy packet PTS missing")?;
        let end = start
            .checked_add(
                int(&p["duration"])
                    .filter(|n| *n > 0)
                    .ok_or("VFR proxy packet duration missing")?,
            )
            .ok_or("VFR proxy packet extent overflow")?;
        let out = v
            .presentation_ticks
            .get(i + 1)
            .copied()
            .unwrap_or(v.exclusive_end_tick);
        if int(&p["dts"]) != Some(start)
            || !p["flags"]
                .as_str()
                .is_some_and(|s| s.contains('K') && !s.contains('D'))
            || !equal(v.presentation_ticks[i], start)
            || !equal(out, end)
        {
            return Err(format!("verified VFR proxy native packet clock differs from persisted original PTS map at ordinal {i}"));
        }
    }
    if int(&stream["duration_ts"]).is_none_or(|end| !equal(v.exclusive_end_tick, end)) {
        return Err(
            "verified VFR proxy exclusive packet extent differs from persisted original map".into(),
        );
    }
    Ok(())
}
/// Explicit native viewer. This never prepares or inserts a project-rate
/// timeline cache. The native ordinal is selected from the proved PTS map,
/// decoded without fps/seek interpolation and independently rehashed.
pub(crate) fn preview_vfr(
    p: &Project,
    id: &str,
    tick: Option<i64>,
    ordinal: Option<usize>,
    destination: &str,
) -> Result<serde_json::Value, String> {
    if p.color_pipeline.enabled || p.editorial.pinned_media.contains_key(id) {
        return Err("explicit VFR preview uses unmanaged native SDR pictures; managed/pinned originals remain native".into());
    }
    let q = p.proxies.entries.get(id).ok_or("no verified VFR binding")?;
    metadata(p, id, q)?;
    let v = q
        .verified_vfr
        .as_ref()
        .ok_or("asset has no verified native VFR proxy")?;
    let i = v.choose(tick, ordinal)?;
    let (source, proxy) = paths(p, id, q)?;
    let check = || -> Result<(), String> {
        let orig = identity(&source, &q.source, "original")?;
        let prev = identity(&proxy, &q.proxy, "preview file")?;
        if orig.stamp != q.source.stamp || prev.stamp != q.proxy.stamp {
            return Err(
                "verified VFR file stamp changed; explicitly relink reviewed identical files"
                    .into(),
            );
        }
        Ok(())
    };
    check()?;
    let mut dest = PathBuf::from(p.resolve(destination));
    if !dest
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("png"))
        || std::fs::symlink_metadata(&dest).is_ok()
    {
        return Err("explicit native VFR preview requires a new .png path (no overwrite)".into());
    }
    let parent = dest
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .ok_or("VFR preview requires existing output parent")?
        .canonicalize()
        .map_err(|e| e.to_string())?;
    dest = parent.join(dest.file_name().ok_or("invalid preview output name")?);
    check_new_destination(p, &dest)?;
    let deadline = Instant::now()
        .checked_add(Duration::from_secs(crate::guard::limits().timeout_s))
        .ok_or("VFR preview deadline overflow")?;
    verify_vfr_packet_clock(&proxy, v, deadline)?;
    let n = (q.width as usize)
        .checked_mul(q.height as usize)
        .ok_or("VFR preview pixel overflow")?;
    let yuv_size = n.checked_mul(3).ok_or("VFR preview YUV size overflow")? / 2;
    let rgba_size = n.checked_mul(4).ok_or("VFR preview RGBA size overflow")?;
    crate::resource_limits::reserve(n.checked_mul(24).ok_or("VFR preview allocation overflow")?)?;
    let decode = |pixel: &str, size: usize| -> Result<Vec<u8>, String> {
        let filter = format!("select=eq(n\\,{i})");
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
            "mov",
            "-i",
        ])
        .arg(&proxy)
        .args([
            "-map",
            "0:v:0",
            "-an",
            "-sn",
            "-dn",
            "-vf",
            &filter,
            "-filter_threads",
            "1",
            "-frames:v",
            "1",
            "-threads:v",
            "1",
            "-fps_mode",
            "passthrough",
            "-pix_fmt",
            pixel,
            "-c:v",
            "rawvideo",
            "-f",
            "rawvideo",
            "-",
        ]);
        let b = crate::color::process::decode_capture(&mut cmd, size, remaining(deadline)?)?;
        if b.len() != size {
            return Err("native VFR preview decoded wrong complete picture byte count".into());
        }
        Ok(b)
    };
    let raw = decode("yuv420p", yuv_size)?;
    let digest = crate::deps::sha256_hex(&raw);
    drop(raw);
    if digest != v.native_yuv420p_frame_sha256[i] {
        return Err(
            "native VFR requested ordinal did not reproduce its verified original picture".into(),
        );
    }
    // The same certified immutable all-intra file and identical ordinal
    // filter produce a normal SDR display decode. No project fps, time
    // quantization, effects, grade, audio or rescale is applied.
    let raw = decode("rgba", rgba_size)?;
    let rgba: Vec<f32> = raw.iter().map(|b| f32::from(*b) / 255.).collect();
    let display_sha = crate::deps::sha256_hex(&raw);
    drop(raw);
    let tmp = loop {
        let path = parent.join(format!(
            ".kimo-native-vfr-preview-{}-{}.png",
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
    crate::render::write_image(
        &crate::effects::Frame {
            w: q.width as usize,
            h: q.height as usize,
            d: rgba,
        },
        tmp.0.to_str().ok_or("non-UTF8 VFR preview stage path")?,
    )?;
    check()?;
    crate::guard::check();
    let path = dest.to_str().ok_or("non-UTF8 VFR preview output path")?;
    std::fs::hard_link(&tmp.0, &dest)
        .map_err(|e| format!("cannot publish native VFR preview without overwrite: {e}"))?;
    Ok(
        serde_json::json!({"path":path,"width":q.width,"height":q.height,"asset_id":id,"source_ordinal":i,
        "source_pts":v.presentation_ticks[i],"source_interval_end_exclusive_pts":v.presentation_ticks.get(i+1).copied().unwrap_or(v.exclusive_end_tick),
        "source_time_base_num":v.source_time_base_num,"source_time_base_den":v.source_time_base_den,
        "original_picture_yuv420p_sha256":digest,"display_rgba8_sha256":display_sha,
        "native_source_clock":true,"timeline_proxy_substitution":false}),
    )
}

/// Recover a unique authored integer coordinate from the model's f64 seconds.
/// Only the canonical rounded representation (or two adjacent binary64 ULPs
/// of ordinary trim arithmetic) is admitted. All accepted lattice spacings are much
/// larger than that tolerance; no arbitrary nearest-frame or tick rounding.
fn authored_lattice(seconds: f64, n: i64, d: i64, max: i64, label: &str) -> Result<i64, String> {
    let coordinate = seconds * n as f64 / d as f64;
    let nearest = coordinate.round();
    if !seconds.is_finite() || seconds < 0. || !coordinate.is_finite() || nearest > max as f64 {
        return Err(format!("{label} outside exact authored clock bounds"));
    }
    let k = nearest as i64;
    let canonical = k as f64 * d as f64 / n as f64;
    if (k == 0 && seconds != 0.) || seconds.to_bits().abs_diff(canonical.to_bits()) > 2 {
        return Err(format!(
            "{label} must be authored on its exact clock lattice"
        ));
    }
    Ok(k)
}
fn gcd_positive(mut a: i128, mut b: i128) -> i128 {
    while b != 0 {
        (a, b) = (b, a % b);
    }
    a
}

// Shared immutable W22/W23 native clip projection. The ordinary renderer
// deliberately never consumes this record-to-PTS clock.
struct ClipClock<'a> {
    clip_id: &'a str,
    track_id: &'a str,
    asset: &'a str,
    q: &'a Proxy,
    v: &'a VerifiedVfr,
    rate: craft_timeline::time::FrameRate,
    begin: i64,
    end: i64,
    in_tick: i64,
    base: i128,
    den: i128,
    step: i128,
    out: i128,
}
struct ClipSample {
    ordinal: usize,
    floor: i64,
    at: i128,
    den: i128,
}
impl<'a> ClipClock<'a> {
    fn at(&self, record_frame: i64) -> Result<ClipSample, String> {
        if !(self.begin..self.end).contains(&record_frame) {
            return Err("record frame outside the selected clip's half-open record extent".into());
        }
        let at = self.base + i128::from(record_frame - self.begin) * self.step;
        let floor = i64::try_from(at / self.den).map_err(|_| "source tick coordinate overflow")?;
        let ordinal = self.v.choose(Some(floor), None)?;
        Ok(ClipSample {
            ordinal,
            floor,
            at,
            den: self.den,
        })
    }
    fn receipt(&self, record_frame: i64, sample: &ClipSample) -> Value {
        let g = gcd_positive(sample.at, sample.den);
        let out_g = gcd_positive(self.out, self.den);
        serde_json::json!({
            "clip_id":self.clip_id,"track_id":self.track_id,"asset_id":self.asset,
            "record_frame":record_frame,"record_rate_num":self.rate.num,"record_rate_den":self.rate.den,
            "clip_record_in_frame":self.begin,"clip_record_out_exclusive_frame":self.end,
            "clip_source_in_tick":self.in_tick,"source_query_tick_floor":sample.floor,
            "source_query_tick_num":(sample.at/g).to_string(),"source_query_tick_den":(sample.den/g).to_string(),
            "clip_source_out_tick_num":(self.out/out_g).to_string(),"clip_source_out_tick_den":(self.den/out_g).to_string(),
            "source_ordinal":sample.ordinal,"source_pts":self.v.presentation_ticks[sample.ordinal],
            "source_interval_end_exclusive_pts":self.v.presentation_ticks.get(sample.ordinal+1).copied().unwrap_or(self.v.exclusive_end_tick),
            "source_time_base_num":self.v.source_time_base_num,"source_time_base_den":self.v.source_time_base_den,
            "original_picture_yuv420p_sha256":self.v.native_yuv420p_frame_sha256[sample.ordinal],
            "source_monitor_only":true,"timeline_proxy_substitution":false
        })
    }
}
fn check_monitor_project(p: &Project) -> Result<(), String> {
    if p.color_pipeline.enabled
        || p.ocio_view_delivery.is_some()
        || p.display_finish.is_some()
        || p.frame_blend_conform
        || p.comp3d.as_ref().is_some_and(|c| c.enabled)
    {
        return Err("VFR clip source monitor refuses managed color, display transforms, frame interpolation or 3D compositing".into());
    }
    Ok(())
}
fn monitor_rate(p: &Project) -> Result<craft_timeline::time::FrameRate, String> {
    let rate = crate::ext::reel_edl::exact_rate(p.fps)?;
    if p.fps != rate.num as f64 / rate.den as f64 {
        return Err("VFR clip source monitor requires an exact supported record rate; rounded decimal labels are not clocks".into());
    }
    Ok(rate)
}
fn clip_record_bounds(
    c: &crate::model::Clip,
    rate: craft_timeline::time::FrameRate,
) -> Result<(i64, i64), String> {
    let max = i64::from(i32::MAX);
    let begin = authored_lattice(c.start, rate.num, rate.den, max, "clip record start")?;
    let length = authored_lattice(c.duration, rate.num, rate.den, max, "clip record duration")?;
    let end = begin
        .checked_add(length)
        .filter(|n| *n <= max)
        .ok_or("clip record extent overflow")?;
    if begin == end {
        return Err("clip record duration must be positive".into());
    }
    Ok((begin, end))
}
fn plan_clip<'a>(
    p: &'a Project,
    tr: &'a crate::model::Track,
    c: &'a crate::model::Clip,
) -> Result<ClipClock<'a>, String> {
    let crate::model::Source::Media { asset } = &c.source else {
        return Err("VFR clip source monitor requires a native media clip".into());
    };
    if crate::ext::reel_edl::unsupported_picture(p, c)
        || c.reverse_picture.is_some()
        || !c.speed_blend.is_off()
        || p.editorial
            .multicams
            .values()
            .any(|m| m.track_id == tr.id || m.generated_ids.values().any(|id| id == &c.id))
    {
        return Err("VFR clip source monitor requires a plain forward unity-speed picture cut; no retime, transition, effect, transform, matte, interpolation or unflattened multicam".into());
    }
    let q = p
        .proxies
        .entries
        .get(asset)
        .ok_or("clip original has no verified VFR binding")?;
    metadata(p, asset, q)?;
    let v = q
        .verified_vfr
        .as_ref()
        .ok_or("clip original has no verified native VFR proxy")?;
    if p.editorial.pinned_media.contains_key(asset) {
        return Err(
            "explicit VFR source monitor does not substitute externally pinned originals".into(),
        );
    }
    check_prior_source(p, asset, &q.source)?;
    let rate = monitor_rate(p)?;
    let (begin, end) = clip_record_bounds(c, rate)?;
    let length = end - begin;
    let in_tick = authored_lattice(
        c.in_point,
        i64::from(v.source_time_base_den),
        i64::from(v.source_time_base_num),
        v.exclusive_end_tick,
        "clip source in",
    )?;
    // The validated native profile bounds PTS to <= 3600 seconds, positive
    // <=i32::MAX timebase components, and record coordinates to <=i32::MAX.
    // All products below are <2^100; i128 preserves the complete rational
    // quantity without a record-rate float or nominal-source-rate conversion.
    let den = i128::from(rate.num) * i128::from(v.source_time_base_num);
    let step = i128::from(rate.den) * i128::from(v.source_time_base_den);
    let base = i128::from(in_tick) * den;
    let out = base + i128::from(length) * step;
    if out > i128::from(v.exclusive_end_tick) * den {
        return Err(
            "selected clip's complete source trim exceeds verified native exclusive extent".into(),
        );
    }
    Ok(ClipClock {
        clip_id: &c.id,
        track_id: &tr.id,
        asset,
        q,
        v,
        rate,
        begin,
        end,
        in_tick,
        base,
        den,
        step,
        out,
    })
}

/// Explicit source monitor addressed by a selected top-level clip and an
/// exact project record-frame index. Never a composite, time-stretched or
/// project-rate decode. Intersect the rational source time with the true
/// native PTS intervals; flooring a positive tick fraction is exact for this
/// comparison because all native interval boundaries are integers.
pub(crate) fn preview_vfr_clip(
    p: &Project,
    clip_id: &str,
    record_frame: i64,
    destination: &str,
) -> Result<Value, String> {
    check_monitor_project(p)?;
    let mut matches = p.tracks.iter().flat_map(|t| {
        t.clips
            .iter()
            .filter(move |c| c.id == clip_id)
            .map(move |c| (t, c))
    });
    let (tr, c) = matches
        .next()
        .ok_or("select one top-level native media clip by stable ID")?;
    if matches.next().is_some() || crate::model::effective_mute(&p.tracks, tr) {
        return Err("ambiguous or inactive VFR picture clip selector".into());
    }
    let clock = plan_clip(p, tr, c)?;
    let sample = clock.at(record_frame)?;
    let mut result = preview_vfr(p, clock.asset, Some(sample.floor), None, destination)?;
    let rec = clock.receipt(record_frame, &sample);
    result
        .as_object_mut()
        .expect("native preview receipt is an object")
        .extend(
            rec.as_object()
                .expect("clip clock receipt is an object")
                .clone(),
        );
    Ok(result)
}

#[path = "verified/track_draft.rs"]
mod track_draft;
pub(crate) use track_draft::preview_vfr_track;
