//! Strict CMX3600 cut-only picture turnover. The reel map is explicit; native
//! decoded frame timestamps and recorded SMPTE origin are verified before an
//! event can refer to the file. All arithmetic below is integer frame units.
use super::kit::*;
use crate::model::{Clip, Project, Source, TimeMode};
use craft_timeline::time::{fields_to_frames, frames_to_fields, FrameRate};
use std::{
    collections::{BTreeMap, BTreeSet},
    io::{Read, Write},
    path::{Path, PathBuf},
    process::Command as Process,
    time::{Duration, Instant},
};

const MAX_EVENTS: usize = 999;
const MAX_REELS: usize = 128;
const MAX_FRAMES_PER_REEL: usize = 216_000;
const MAX_TOTAL_FRAMES: usize = 2_000_000;
const MAX_EDL_BYTES: usize = 1 << 20;

fn integer(v: &Value) -> Option<i64> {
    v.as_i64().or_else(|| v.as_str()?.parse().ok())
}
pub(crate) fn exact_rate(fps: f64) -> Result<FrameRate, String> {
    for (n, d) in [
        (24000, 1001),
        (24, 1),
        (25, 1),
        (30000, 1001),
        (30, 1),
        (50, 1),
        (60000, 1001),
        (60, 1),
    ] {
        if (fps - n as f64 / d as f64).abs() <= 1e-10 {
            return Ok(FrameRate::new(n, d));
        }
    }
    Err("strict reel EDL requires exact 24000/1001, 24, 25, 30000/1001, 30, 50, 60000/1001 or 60 fps; rounded decimal labels are not clocks".into())
}
fn parse_rate(v: &Value) -> Result<FrameRate, String> {
    let (s, d) = v
        .as_str()
        .and_then(|s| s.split_once('/'))
        .ok_or("missing rational stream rate")?;
    let n: i64 = s.parse().map_err(|_| "invalid stream clock")?;
    let d: i64 = d.parse().map_err(|_| "invalid stream clock")?;
    if n <= 0 || d <= 0 || n > i32::MAX as i64 || d > i32::MAX as i64 {
        return Err("invalid stream clock".into());
    }
    Ok(FrameRate::new(n, d))
}
fn timebase(s: &Value) -> Result<FrameRate, String> {
    parse_rate(&s["time_base"])
}
fn is_frame(t: i64, tb: FrameRate, n: i64, rate: FrameRate) -> bool {
    t as i128 * tb.num as i128 * rate.num as i128 == n as i128 * rate.den as i128 * tb.den as i128
}
pub(super) fn frame(t: f64, rate: FrameRate, what: &str) -> Result<i64, String> {
    let n = t * rate.num as f64 / rate.den as f64;
    let q = n.round();
    let eps = (16. * f64::EPSILON * n.abs().max(1.)).min(1e-5);
    if !n.is_finite() || n < -eps || q > i32::MAX as f64 || (n - q).abs() > eps {
        return Err(format!("{what} is not on the exact picture frame lattice"));
    }
    Ok(q as i64)
}
pub(super) fn sec(n: i64, rate: FrameRate) -> f64 {
    n as f64 * rate.den as f64 / rate.num as f64
}
fn check_drop(rate: FrameRate, drop: bool) -> Result<(), String> {
    if drop && !rate.supports_drop_frame() {
        return Err("drop-frame EDL requires 30000/1001 or 60000/1001 fps".into());
    }
    Ok(())
}
fn day(rate: FrameRate, drop: bool) -> i64 {
    fields_to_frames(24, 0, 0, 0, rate, drop)
}
fn tc(s: &str, rate: FrameRate, drop: bool) -> Result<i64, String> {
    check_drop(rate, drop)?;
    let b = s.as_bytes();
    if b.len() != 11
        || ![2, 5, 8]
            .iter()
            .all(|&i| b[i] == b':' || (drop && b[i] == b';'))
        || (0..11)
            .filter(|i| ![2, 5, 8].contains(i))
            .any(|i| !b[i].is_ascii_digit())
    {
        return Err(format!("invalid SMPTE timecode '{s}'"));
    }
    let field = |i: usize| i64::from(b[i] - b'0') * 10 + i64::from(b[i + 1] - b'0');
    let (h, m, ss, f) = (field(0), field(3), field(6), field(9));
    if h >= 24 || m >= 60 || ss >= 60 || f >= rate.timecode_base() {
        return Err(format!("timecode fields out of range '{s}'"));
    }
    if drop && m % 10 != 0 && ss == 0 && f < rate.timecode_base() / 15 {
        return Err(format!("skipped drop-frame label '{s}' does not exist"));
    }
    Ok(fields_to_frames(h, m, ss, f, rate, drop))
}
fn label(n: i64, r: FrameRate, drop: bool) -> Result<String, String> {
    if !(0..day(r, drop)).contains(&n) {
        return Err("timecode wraps past midnight; split the reel/EDL explicitly".into());
    }
    let (_, h, m, s, f) = frames_to_fields(n, r, drop);
    // CMX3600 uses FCM to determine label arithmetic; colon-delimited
    // columns maximize interchange with traditional EDL readers.
    Ok(format!("{h:02}:{m:02}:{s:02}:{f:02}"))
}
fn reel_name(s: &str) -> Result<String, String> {
    if !(1..=8).contains(&s.len())
        || !s
            .bytes()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_' || b == b'-')
        || s == "BL"
    {
        return Err(format!("invalid or reserved reel ID '{s}': use 1..8 uppercase ASCII letters/digits/_/- (not BL)"));
    }
    Ok(s.to_owned())
}
fn safe_comment(s: &str) -> String {
    s.chars()
        .take(240)
        .map(|c| {
            if c.is_ascii_graphic() || c == ' ' {
                c
            } else {
                '?'
            }
        })
        .collect()
}
fn bool_arg(a: &Value, k: &str, default: bool) -> Result<bool, String> {
    a.get(k)
        .map(|v| v.as_bool().ok_or_else(|| format!("{k} must be boolean")))
        .transpose()
        .map(|v| v.unwrap_or(default))
}
fn remaining(deadline: Instant) -> Result<Duration, String> {
    let rem = deadline.saturating_duration_since(Instant::now());
    if rem.is_zero() {
        Err("reel conformance deadline exceeded".into())
    } else {
        Ok(rem)
    }
}
fn probe(path: &Path, args: &[&str], cap: usize, deadline: Instant) -> Result<Value, String> {
    probe_mode(path,args,cap,deadline,false)
}
fn probe_mode(path: &Path, args: &[&str], cap: usize, deadline: Instant, strict_movie: bool) -> Result<Value, String> {
    crate::resource_limits::reserve(cap.checked_mul(4).ok_or("reel evidence memory overflow")?)?;
    let mut cmd = Process::new("ffprobe");
    cmd.args(["-v", "error", "-threads", "2"]);
    if strict_movie { cmd.args(["-protocol_whitelist", "file,pipe", "-format_whitelist", "mov,matroska,avi,mxf,nut,mpeg,mpegts"]); }
    cmd.args(args)
        .args(["-of", "json"])
        .arg(path);
    let bytes = crate::color::process::decode_capture(&mut cmd, cap, remaining(deadline)?)?;
    serde_json::from_slice(&bytes).map_err(|e| format!("invalid reel probe: {e}"))
}

#[derive(Clone)]
struct ReelSpec {
    asset: Option<String>,
    local: PathBuf,
    explicit_tc: Option<String>,
}
fn specs(
    p: &Project,
    a: &Value,
    base: Option<&Path>,
    export: bool,
) -> Result<BTreeMap<String, ReelSpec>, String> {
    let supplied = a["reels"]
        .as_object()
        .filter(|v| !v.is_empty() && v.len() <= MAX_REELS)
        .ok_or("reels must be a nonempty object with <=128 explicit reel mappings")?;
    let mut out = BTreeMap::new();
    let mut ids = BTreeSet::new();
    for (name, v) in supplied {
        let name = reel_name(name)?;
        let o = v.as_object().ok_or("each reel mapping must be an object")?;
        if o.keys()
            .any(|k| !matches!(k.as_str(), "asset_id" | "path" | "source_start_timecode"))
        {
            return Err(format!("unknown reel mapping field for {name}"));
        }
        let asset = o
            .get("asset_id")
            .map(|a| a.as_str().ok_or("reel asset_id must be a string"))
            .transpose()?
            .map(str::to_owned);
        let path = o
            .get("path")
            .map(|a| a.as_str().ok_or("reel path must be a string"))
            .transpose()?;
        let explicit_tc = o
            .get("source_start_timecode")
            .map(|a| a.as_str().ok_or("source_start_timecode must be a string"))
            .transpose()?
            .map(str::to_owned);
        let local = match (&asset, path) {
            (Some(id), None) => {
                crate::media_pins::verify_asset(p,id)?;
                if !ids.insert(id.clone()) {
                    return Err("one asset must not be assigned multiple reel IDs".into());
                }
                let asset = p
                    .assets
                    .get(id)
                    .ok_or_else(|| format!("unknown asset {id} for reel {name}"))?;
                PathBuf::from(p.resolve(&asset.path))
            }
            (None, Some(path)) if !export => {
                if path.contains("://") {
                    return Err("reel conform requires local original media files".into());
                }
                let path = Path::new(path);
                if path.is_absolute() {
                    path.to_owned()
                } else {
                    base.ok_or("relative reel path needs EDL document folder")?
                        .join(path)
                }
            }
            _ => {
                return Err(
                    "each reel needs exactly one asset_id (or local path for import only)".into(),
                )
            }
        };
        out.insert(
            name,
            ReelSpec {
                asset,
                local,
                explicit_tc,
            },
        );
    }
    Ok(out)
}
#[derive(Clone)]
struct Reel {
    name: String,
    asset: Option<String>,
    media: PathBuf,
    stamp: crate::proxy::Stamp,
    frames: i64,
    start_tc: i64,
    evidence: &'static str,
}
impl Reel {
    fn out_tc(&self, frame: i64, rate: FrameRate, drop: bool) -> Result<String, String> {
        if !(0..=self.frames).contains(&frame) {
            return Err(format!(
                "reel {} source range outside decoded picture extent",
                self.name
            ));
        }
        label(
            self.start_tc
                .checked_add(frame)
                .ok_or("source TC overflow")?,
            rate,
            drop,
        )
    }
    fn check_stamp(&self) -> Result<(), String> {
        if crate::proxy::stamp(&self.media)? != self.stamp {
            return Err(format!(
                "reel {} original changed during conformance",
                self.name
            ));
        }
        Ok(())
    }
}
/// Shared exact native picture clock, not an average-rate or container-duration guess.
fn decoded_frames(media: &Path, v: &Value, tb: FrameRate, rate: FrameRate, name: &str, deadline: Instant, strict_movie: bool) -> Result<i64,String> {
    // Decode the actual presentation timestamps, not just nominal rate tags
    // or packet counts. An equal average rate is not proof of CFR.
    let f = probe_mode(
        media,
        &[
            "-select_streams",
            "v:0",
            "-show_entries",
            "frame=best_effort_timestamp,duration,pkt_duration,width,height",
        ],
        32 << 20,
        deadline, strict_movie,
    )?;
    let frames = f["frames"]
        .as_array()
        .ok_or("decoded reel frame timestamps missing")?;
    if frames.is_empty() || frames.len() > MAX_FRAMES_PER_REEL {
        return Err(format!(
            "reel {name}: decoded frame count outside 1..={MAX_FRAMES_PER_REEL}"
        ));
    }
    for (i, f) in frames.iter().enumerate() {
        crate::guard::check();
        let pts = integer(&f["best_effort_timestamp"]).ok_or("decoded native frame PTS missing")?;
        if !is_frame(pts, tb, i as i64, rate)
            || integer(&f["width"]) != integer(&v["width"])
            || integer(&f["height"]) != integer(&v["height"])
        {
            return Err(format!("reel {name}: native picture {i} is not on the declared constant frame lattice (VFR/variable raster)"));
        }
        if let Some(d) = integer(&f["duration"])
            .or_else(|| integer(&f["pkt_duration"]))
            .filter(|n| *n > 0)
        {
            if !is_frame(d, tb, 1, rate) {
                return Err(format!(
                    "reel {name}: variable decoded picture interval at {i}"
                ));
            }
        }
    }
    let n = frames.len() as i64;
    let last = &frames[frames.len() - 1];
    let last_duration = integer(&last["duration"])
        .or_else(|| integer(&last["pkt_duration"]))
        .filter(|n| *n > 0);
    let duration = integer(&v["duration_ts"]).filter(|n| *n > 0);
    if (last_duration.is_none() && duration.is_none())
        || duration.is_some_and(|d| !is_frame(d, tb, n, rate))
    {
        return Err(format!(
            "reel {name}: unknown or inconsistent exclusive source picture extent"
        ));
    }
    Ok(n)
}

/// Verified OTIO carries relative native source time, not reel timecode. A
/// file identity cannot safely represent external streams or playlists; only
/// admit a single silent video stream in the bounded native movie profile.
pub(super) fn silent_movie_clock(media: &Path, rate: FrameRate, deadline: Instant) -> Result<i64,String> {
    let h = probe_mode(media, &["-show_streams","-show_format"], 1 << 20, deadline, true)?;
    let streams = h["streams"].as_array().ok_or("missing OTIO original streams")?;
    if streams.len() != 1 || streams[0]["codec_type"] != "video" {
        return Err("verified picture OTIO needs a single silent video stream; split sound before turnover".into());
    }
    let v = &streams[0];
    if integer(&v["disposition"]["attached_pic"]).unwrap_or(0) != 0 ||
        integer(&v["width"]).unwrap_or(0) <= 0 || integer(&v["height"]).unwrap_or(0) <= 0 ||
        integer(&v["start_pts"]) != Some(0) ||
        h["format"]["start_time"].as_str().and_then(|s| s.parse::<f64>().ok()) != Some(0.) ||
        parse_rate(&v["avg_frame_rate"])? != rate || parse_rate(&v["r_frame_rate"])? != rate {
        return Err("verified picture OTIO needs zero-origin native CFR, not a retimed/VFR/still source".into());
    }
    decoded_frames(media, v, timebase(v)?, rate, "OTIO", deadline, true)
}

fn inspect_reel(
    name: &str,
    spec: &ReelSpec,
    rate: FrameRate,
    drop: bool,
    deadline: Instant,
) -> Result<Reel, String> {
    let media = std::fs::canonicalize(&spec.local)
        .map_err(|e| format!("reel {name}: original unavailable ({e})"))?;
    let stamp = crate::proxy::stamp(&media)?;
    let h = probe(
        &media,
        &["-show_streams", "-show_format"],
        1 << 20,
        deadline,
    )?;
    let streams = h["streams"].as_array().ok_or("missing reel streams")?;
    let video: Vec<_> = streams
        .iter()
        .filter(|s| s["codec_type"] == "video")
        .collect();
    if video.len() != 1 {
        return Err(format!(
            "reel {name}: require exactly one timed picture stream"
        ));
    }
    let v = video[0];
    if integer(&v["disposition"]["attached_pic"]).unwrap_or(0) != 0
        || integer(&v["width"]).unwrap_or(0) <= 0
        || integer(&v["height"]).unwrap_or(0) <= 0
    {
        return Err(format!("reel {name}: not a timed picture source"));
    }
    if parse_rate(&v["r_frame_rate"])? != rate || parse_rate(&v["avg_frame_rate"])? != rate {
        return Err(format!("reel {name}: native frame rate must exactly match sequence rate (conform mixed-rate/VFR media first)"));
    }
    let tb = timebase(v)?;
    if integer(&v["start_pts"]) != Some(0)
        || h["format"]["start_time"]
            .as_str()
            .and_then(|x| x.parse::<f64>().ok())
            != Some(0.)
    {
        return Err(format!("reel {name}: source clock origin is not zero; normalize camera media before reel conform"));
    }
    let mut tc_labels = BTreeSet::new();
    if let Some(t) = v["tags"]["timecode"].as_str() {
        tc_labels.insert(t.to_owned());
    }
    if let Some(t) = h["format"]["tags"]["timecode"].as_str() {
        tc_labels.insert(t.to_owned());
    }
    let mut tmcd_stream: Option<&Value> = None;
    for d in streams
        .iter()
        .filter(|s| s["codec_type"] == "data" && s["codec_tag_string"] == "tmcd")
    {
        if parse_rate(&d["avg_frame_rate"])? != rate || integer(&d["start_pts"]) != Some(0) {
            return Err(format!(
                "reel {name}: embedded timecode track rate/origin differs from picture"
            ));
        }
        if tmcd_stream.replace(d).is_some() {
            return Err(format!("reel {name}: multiple timecode tracks unsupported"));
        }
        let t = d["tags"]["timecode"]
            .as_str()
            .ok_or("timecode track has no readable SMPTE label")?;
        tc_labels.insert(t.to_owned());
    }
    let mut labels = BTreeSet::new();
    for t in &tc_labels {
        // Embedded tag's punctuation is evidence; unlike a CMX event it
        // does not have an FCM header to establish the counting convention.
        if t.contains(';') != drop {
            return Err(format!(
                "reel {name}: embedded source timecode drop/non-drop disagrees with EDL FCM"
            ));
        }
        labels.insert(tc(t, rate, drop)?);
    }
    if labels.len() > 1 {
        return Err(format!(
            "reel {name}: conflicting embedded source timecodes"
        ));
    }
    let explicit = spec
        .explicit_tc
        .as_ref()
        .map(|t| tc(t, rate, drop))
        .transpose()?;
    let embedded = labels.first().copied();
    if let (Some(e), Some(u)) = (embedded, explicit) {
        if e != u {
            return Err(format!(
                "reel {name}: explicit source origin contradicts embedded timecode"
            ));
        }
    }
    let start_tc = embedded.or(explicit).ok_or_else(|| {
        format!("reel {name}: no recorded source timecode; provide explicit source_start_timecode")
    })?;
    let n = decoded_frames(&media, v, tb, rate, name, deadline, false)?;
    let evidence = if let Some(d) = tmcd_stream {
        // QuickTime timecode media carries signed 32-bit frame-count
        // samples. Admit one continuous, zero-origin sample covering this
        // reel, and verify its actual start count against the SMPTE tag.
        let index = integer(&d["index"]).ok_or("tmcd stream index missing")?;
        let pts = timebase(d)?;
        let packets = probe(
            &media,
            &[
                "-select_streams",
                &index.to_string(),
                "-show_packets",
                "-show_data",
                "-show_entries",
                "packet=pts,duration,size,data",
            ],
            1 << 20,
            deadline,
        )?;
        let rows = packets["packets"]
            .as_array()
            .filter(|v| v.len() == 1)
            .ok_or("timecode track is not one continuous reel sample")?;
        let row = &rows[0];
        if integer(&row["pts"]) != Some(0)
            || integer(&row["size"]) != Some(4)
            || !integer(&row["duration"]).is_some_and(|t| is_frame(t, pts, n, rate))
        {
            return Err(format!("reel {name}: timecode sample extent disagrees with actual decoded picture duration"));
        }
        let data = row["data"]
            .as_str()
            .and_then(|s| s.lines().find_map(|l| l.trim().strip_prefix("00000000:")))
            .ok_or("unreadable MOV timecode sample")?;
        let digits = data.split_whitespace().take(2).collect::<String>();
        if digits.len() != 8
            || i64::from(
                u32::from_str_radix(&digits, 16).map_err(|_| "invalid timecode sample bytes")?,
            ) != start_tc
        {
            return Err(format!(
                "reel {name}: actual timecode sample contradicts source label"
            ));
        }
        "tmcd_packet_verified"
    } else if embedded.is_some() {
        "container_tag_only"
    } else {
        "caller-provided"
    };
    if start_tc.checked_add(n).is_none_or(|x| x >= day(rate, drop)) {
        return Err(format!(
            "reel {name}: source timecode crosses midnight; split explicitly"
        ));
    }
    let r = Reel {
        name: name.into(),
        asset: spec.asset.clone(),
        media,
        stamp,
        frames: n,
        start_tc,
        evidence,
    };
    r.check_stamp()?;
    Ok(r)
}
fn checked_reels(
    used: &BTreeSet<String>,
    specs: &BTreeMap<String, ReelSpec>,
    rate: FrameRate,
    drop: bool,
    deadline: Instant,
) -> Result<BTreeMap<String, Reel>, String> {
    let mut reels = BTreeMap::new();
    let mut files = BTreeSet::new();
    let mut total = 0usize;
    for name in used {
        let spec = specs.get(name).ok_or_else(|| {
            format!("unmapped reel {name}; no filename/reel guessing is permitted")
        })?;
        let r = inspect_reel(name, spec, rate, drop, deadline)?;
        if !files.insert(r.media.clone()) {
            return Err("the same local source was mapped to more than one reel".into());
        }
        total = total
            .checked_add(r.frames as usize)
            .ok_or("total decoded frame count overflow")?;
        if total > MAX_TOTAL_FRAMES {
            return Err("total reel frame validation limit exceeded".into());
        }
        reels.insert(name.clone(), r);
    }
    Ok(reels)
}

#[derive(Debug, Clone)]
struct Event {
    ordinal: i64,
    reel: String,
    src_in: i64,
    src_out: i64,
    rec_in: i64,
    rec_out: i64,
}
fn verify_events(events: &[Event]) -> Result<(), String> {
    if events.is_empty() || events.len() > MAX_EVENTS {
        return Err("strict EDL needs 1..999 cuts".into());
    }
    let mut prev_ord = 0;
    let mut prev_out = 0;
    for e in events {
        if e.ordinal <= prev_ord || !(1..=999).contains(&e.ordinal) {
            return Err("event IDs must be increasing 001..999".into());
        }
        let s = e.src_out - e.src_in;
        let r = e.rec_out - e.rec_in;
        if r <= 0 || s != r || e.rec_in < prev_out || e.src_in < 0 {
            return Err("overlapping cuts, nonpositive range, or unequal source/record duration are not representable".into());
        }
        prev_ord = e.ordinal;
        prev_out = e.rec_out;
    }
    Ok(())
}
pub(super) fn unsupported_picture(p: &Project, c: &Clip) -> bool {
    if c.speed != 1.
        || c.retimed()
        || !matches!(c.time_mode, TimeMode::Normal)
        || c.posterize_fps != 0.
        || c.transition_in.is_some()
        || !c.effects.is_empty()
        || c.mask.is_some()
        || c.corners.is_some()
        || c.echo.is_some()
        || c.motion_path.is_some()
        || c.motion_blur != 0.
        || c.parent.is_some()
        || c.grade_graph.is_some()
        || c.text_fx.is_some()
        || c.blend != "normal"
        || p.grade_scopes.clip_has_grade(&c.id)
        || !p.grade_scopes.timeline.is_empty()
        || p.links.iter().any(|l| l.clip_id == c.id)
        || p.expr_scripts.iter().any(|e| e.clip_id == c.id)
    {
        return true;
    }
    let defaults = crate::model::default_props();
    c.props.iter().any(|(k, v)| {
        let known = defaults
            .get(k)
            .map(|p| p.base)
            .or_else(|| matches!(k.as_str(), "fit" | "audio_only").then_some(0.));
        known != Some(v.base) || !v.keys.is_empty() || !v.expr.is_empty()
    })
}
fn map_events_doc(
    events: &[Event],
    reels: &BTreeMap<String, Reel>,
    rate: FrameRate,
    drop: bool,
    record_base: i64,
) -> Result<Vec<Value>, String> {
    events.iter().map(|e|{
        let r=&reels[&e.reel];
        Ok(json!({"event":e.ordinal,"reel":e.reel,"source_in_frame":e.src_in,"source_out_exclusive_frame":e.src_out,
            "record_in_frame":e.rec_in,"record_out_exclusive_frame":e.rec_out,
            "source_in_tc":r.out_tc(e.src_in,rate,drop)?,"source_out_tc":r.out_tc(e.src_out,rate,drop)?,
            "record_in_tc":label(record_base.checked_add(e.rec_in).ok_or("record TC overflow")?,rate,drop)?,
            "record_out_tc":label(record_base.checked_add(e.rec_out).ok_or("record TC overflow")?,rate,drop)?}))
    }).collect()
}
fn reel_report(
    reels: &BTreeMap<String, Reel>,
    rate: FrameRate,
    drop: bool,
) -> Result<Vec<Value>, String> {
    reels.values().map(|r|Ok(json!({"reel":r.name,"asset_id":r.asset,"original_path":r.media,"native_frames":r.frames,
        "source_start_timecode":label(r.start_tc,rate,drop)?,"source_timecode_evidence":r.evidence,
        "rate_num":rate.num,"rate_den":rate.den,"stamp":r.stamp}))).collect()
}
fn format_edl(
    title: &str,
    events: &[Event],
    reels: &BTreeMap<String, Reel>,
    rate: FrameRate,
    drop: bool,
    record_base: i64,
) -> Result<String, String> {
    let mut out = format!(
        "TITLE: {}\nFCM: {} FRAME\n* KIMO RECORD START: {}\n\n",
        safe_comment(title),
        if drop { "DROP" } else { "NON-DROP" },
        label(record_base, rate, drop)?
    );
    for e in events {
        let r = &reels[&e.reel];
        out += &format!(
            "{:03}  {:8} V     C        {} {} {} {}\n",
            e.ordinal,
            e.reel,
            r.out_tc(e.src_in, rate, drop)?,
            r.out_tc(e.src_out, rate, drop)?,
            label(record_base + e.rec_in, rate, drop)?,
            label(record_base + e.rec_out, rate, drop)?
        );
        let filename = r
            .media
            .file_name()
            .and_then(|p| p.to_str())
            .unwrap_or(&e.reel);
        out += &format!("* FROM CLIP NAME: {}\n\n", safe_comment(filename));
    }
    Ok(out)
}
struct Parsed {
    title: String,
    drop: bool,
    base: Option<String>,
    events: Vec<(i64, String, [i64; 4])>,
    ignored_comments: usize,
}
fn parse_edl(text: &str, rate: FrameRate) -> Result<Parsed, String> {
    let mut title = "Picture conform".to_owned();
    let mut title_seen = false;
    let mut drop = None;
    let mut base = None;
    let mut pending = vec![];
    let mut ignored = 0;
    for (i, line) in text.trim_start_matches('\u{feff}').lines().enumerate() {
        let l = line.trim();
        if l.is_empty() {
            continue;
        }
        if let Some(v) = l.strip_prefix("TITLE:") {
            if title_seen || !pending.is_empty() {
                return Err("duplicate or late EDL TITLE".into());
            }
            title = safe_comment(v.trim());
            title_seen = true;
            continue;
        }
        if let Some(v) = l.strip_prefix("FCM:") {
            if drop.is_some() || !pending.is_empty() {
                return Err("duplicate or late EDL FCM".into());
            }
            drop = Some(match v.trim() {
                "DROP FRAME" => true,
                "NON-DROP FRAME" => false,
                _ => return Err("unsupported FCM; require DROP FRAME or NON-DROP FRAME".into()),
            });
            continue;
        }
        if let Some(v) = l.strip_prefix("* KIMO RECORD START:") {
            if base.replace(v.trim().to_owned()).is_some() {
                return Err("duplicate record-start metadata".into());
            }
            continue;
        }
        if l.starts_with('*') {
            // Ordinary human labels/comments don't alter cut geometry. But
            // recognized CDL/retime/transition annotations carry edits we
            // cannot restore in this cut-only workflow.
            let upper = l.to_ascii_uppercase();
            if [
                "ASC_SOP",
                "ASC_SAT",
                "MOTION EFFECT",
                "SPEED CHANGE",
                "TIME REMAP",
                "DISSOLVE",
                "WIPE",
            ]
            .iter()
            .any(|prefix| {
                upper
                    .trim_start_matches('*')
                    .trim_start()
                    .starts_with(prefix)
            }) {
                return Err(format!(
                    "unsupported semantic EDL comment at line {} (strict cut-only conform)",
                    i + 1
                ));
            }
            ignored += 1;
            continue;
        }
        let df = drop.ok_or("CMX EDL requires explicit FCM before events")?;
        let x: Vec<_> = l.split_whitespace().collect();
        if x.len() != 8
            || x[0].len() != 3
            || !x[0].bytes().all(|b| b.is_ascii_digit())
            || x[2] != "V"
            || x[3] != "C"
        {
            return Err(format!(
                "unsupported event/directive at line {} (strict picture V C cuts only)",
                i + 1
            ));
        }
        let ordinal = x[0].parse::<i64>().map_err(|_| "bad event number")?;
        let reel = reel_name(x[1])?;
        let times = [
            tc(x[4], rate, df)?,
            tc(x[5], rate, df)?,
            tc(x[6], rate, df)?,
            tc(x[7], rate, df)?,
        ];
        pending.push((ordinal, reel, times));
        if pending.len() > MAX_EVENTS {
            return Err("CMX EDL event limit exceeded".into());
        }
    }
    let drop = drop.ok_or("EDL missing FCM")?;
    check_drop(rate, drop)?;
    Ok(Parsed {
        title,
        drop,
        base,
        events: pending,
        ignored_comments: ignored,
    })
}
fn relative_events(
    parsed: &Parsed,
    reels: &BTreeMap<String, Reel>,
    record_base: i64,
) -> Result<Vec<Event>, String> {
    let e:Vec<_>=parsed.events.iter().map(|(ordinal,reel,t)|{
        let r=&reels[reel];
        let si=t[0]-r.start_tc;let so=t[1]-r.start_tc;let ri=t[2]-record_base;let ro=t[3]-record_base;
        if si<0||so>r.frames{return Err(format!("event {ordinal:03}, reel {reel}: source timecode outside original decoded frame extent"));}
        if ri<0||ro<=ri{return Err(format!("event {ordinal:03}: record timecode before origin or invalid exclusive out"));}
        Ok(Event{ordinal:*ordinal,reel:reel.clone(),src_in:si,src_out:so,rec_in:ri,rec_out:ro})
    }).collect::<Result<_,String>>()?;
    verify_events(&e)?;
    Ok(e)
}

fn export(ss: &mut Session, a: &Value) -> Result<Value, String> {
    let p = &ss.project;
    crate::av_link::validate(p)?;
    let rate = exact_rate(p.fps)?;
    let drop = bool_arg(a, "drop_frame", false)?;
    check_drop(rate, drop)?;
    let record_base = a
        .get("record_start_timecode")
        .map(|v| {
            v.as_str()
                .ok_or_else(|| "record_start_timecode must be a string".to_owned())
                .and_then(|s| tc(s, rate, drop))
        })
        .transpose()?
        .unwrap_or(0);
    let tid = str_arg(a, "track_id")?;
    let tr = p
        .tracks
        .iter()
        .find(|t| t.id == tid)
        .ok_or("unknown picture track")?;
    if crate::model::effective_mute(&p.tracks, tr) {
        return Err("selected picture track is muted/inactive".into());
    }
    let specs = specs(p, a, None, true)?;
    let by_asset: BTreeMap<_, _> = specs
        .iter()
        .map(|(n, s)| (s.asset.as_ref().unwrap().as_str(), n.clone()))
        .collect();
    let mut events = vec![];
    let mut used = BTreeSet::new();
    let mut audio_ignored = 0usize;
    for c in &tr.clips {
        let Source::Media { asset } = &c.source else {
            return Err(format!(
                "clip {} is not original media; flatten procedural/nested layers before strict EDL",
                c.id
            ));
        };
        let media = p.assets.get(asset).ok_or("missing asset")?;
        let ao = c.props.get("audio_only");
        if ao.is_some_and(|v| !v.keys.is_empty() || !v.expr.is_empty()) {
            return Err("animated audio_only cannot define a picture edit".into());
        }
        if media.width == 0 || media.height == 0 || ao.is_some_and(|v| v.base >= 0.5) {
            audio_ignored += 1;
            continue;
        }
        if crate::render::is_still_path(&media.path) || unsupported_picture(p, c) {
            return Err(format!("clip {} has unsupported still, retime, transition, transform, grade, or effect; strict EDL represents clean 1x picture cuts only",c.id));
        }
        let reel = by_asset
            .get(asset.as_str())
            .ok_or_else(|| format!("clip {} has no explicit reel mapping", c.id))?
            .clone();
        let ri = frame(c.start, rate, "record in")?;
        let ro = frame(c.start + c.duration, rate, "record out")?;
        let si = frame(c.in_point, rate, "source in")?;
        let so = si.checked_add(ro - ri).ok_or("source out overflow")?;
        used.insert(reel.clone()); // one preflight per original reel
        events.push(Event {
            ordinal: 0,
            reel,
            src_in: si,
            src_out: so,
            rec_in: ri,
            rec_out: ro,
        });
        if events.len() > MAX_EVENTS {
            return Err("CMX EDL event limit exceeded".into());
        }
    }
    events.sort_by_key(|e| e.rec_in);
    for (i, e) in events.iter_mut().enumerate() {
        e.ordinal = i as i64 + 1;
    }
    verify_events(&events)?;
    let deadline = Instant::now()
        .checked_add(Duration::from_secs(crate::guard::limits().export_timeout_s))
        .ok_or("reel deadline overflow")?;
    let reels = checked_reels(&used, &specs, rate, drop, deadline)?;
    let edit_map = map_events_doc(&events, &reels, rate, drop, record_base)?;
    let title = a
        .get("title")
        .map(|v| v.as_str().ok_or("title must be a string"))
        .transpose()?
        .unwrap_or(&p.name);
    let content = format_edl(title, &events, &reels, rate, drop, record_base)?;
    // Verify the actual CMX text before publishing (including FCM, native
    // label and record origin); do not merely trust the formatter.
    let parsed = parse_edl(&content, rate)?;
    let read = relative_events(&parsed, &reels, record_base)?;
    if map_events_doc(&read, &reels, rate, drop, record_base)? != edit_map {
        return Err("CMX self-verification changed a cut".into());
    }
    for r in reels.values() {
        r.check_stamp()?;
    }
    let mut result = json!({"format":"cmx3600","strict_picture":true,"event_count":events.len(),"edit_map":edit_map,
        "reels":reel_report(&reels,rate,drop)?,"track_id":tid,"rate_num":rate.num,"rate_den":rate.den,"drop_frame":drop,
        "record_start_timecode":label(record_base,rate,drop)?,"audio_only_clips_excluded":audio_ignored,
        "other_tracks_excluded":p.tracks.iter().filter(|t|t.id!=tid&&!t.clips.is_empty()).count(),
        "content":content,"contract":"one clean picture track; exact native source and record frames; explicit reel identity/timecode, not a pixel/content match or a full timeline export"});
    if let Some(path) = a.get("path") {
        let path = path.as_str().ok_or("path must be a string")?;
        if !Path::new(path)
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("edl"))
        {
            return Err("destination must end in .edl".into());
        }
        let write = |stage: &str| {
            let mut f = std::fs::OpenOptions::new()
                .create_new(true)
                .write(true)
                .open(stage)
                .map_err(|e| e.to_string())?;
            f.write_all(content.as_bytes()).map_err(|e| e.to_string())?;
            f.sync_all().map_err(|e| e.to_string())?;
            for r in reels.values() {
                r.check_stamp()?;
            }
            Ok(())
        };
        if bool_arg(a, "overwrite", false)? {
            crate::render::staged_output::publish_completed(path, write)?;
        } else {
            crate::render::staged_output::publish_new(path, write)?;
        }
        result["path"] = json!(path);
        result["content"] = Value::Null;
        result["content_bytes"] = json!(content.len());
    }
    Ok(result)
}

fn import(ss: &mut Session, a: &Value) -> Result<Value, String> {
    crate::av_link::validate(&ss.project)?;
    let rate = exact_rate(ss.project.fps)?;
    let path = PathBuf::from(str_arg(a, "path")?);
    // Check the supplied document is regular before opening (a FIFO must
    // not block a bounded import) and pin its identity across preflight.
    let edl_stamp = crate::proxy::stamp(&path)?;
    if edl_stamp.bytes > MAX_EDL_BYTES as u64 {
        return Err("EDL exceeds 1 MiB".into());
    }
    let file = std::fs::File::open(&path).map_err(|e| format!("cannot read EDL: {e}"))?;
    if !file.metadata().map_err(|e| e.to_string())?.is_file() {
        return Err("EDL must be a regular file".into());
    }
    let mut bytes = vec![];
    file.take(MAX_EDL_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.len() > MAX_EDL_BYTES {
        return Err("EDL exceeds 1 MiB".into());
    }
    let parsed = parse_edl(
        std::str::from_utf8(&bytes).map_err(|_| "EDL must be ASCII/UTF-8")?,
        rate,
    )?;
    if let Some(v) = a.get("drop_frame") {
        if v.as_bool() != Some(parsed.drop) {
            return Err("requested drop_frame disagrees with FCM".into());
        }
    }
    let supplied = a
        .get("record_start_timecode")
        .map(|v| {
            v.as_str()
                .ok_or_else(|| "record_start_timecode must be string".to_owned())
                .and_then(|s| tc(s, rate, parsed.drop))
        })
        .transpose()?;
    let written = parsed
        .base
        .as_ref()
        .map(|s| tc(s, rate, parsed.drop))
        .transpose()?;
    if let (Some(x), Some(y)) = (supplied, written) {
        if x != y {
            return Err("record origin contradicts EDL metadata".into());
        }
    }
    let base = supplied.or(written).ok_or(
        "explicit record_start_timecode is required for external EDL without record-start metadata",
    )?;
    let folder = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let plans = specs(&ss.project, a, Some(folder), false)?;
    let used = parsed.events.iter().map(|e| e.1.clone()).collect();
    let deadline = Instant::now()
        .checked_add(Duration::from_secs(crate::guard::limits().export_timeout_s))
        .ok_or("reel deadline overflow")?;
    let mut reels = checked_reels(&used, &plans, rate, parsed.drop, deadline)?;
    let events = relative_events(&parsed, &reels, base)?;
    let start = a
        .get("start_frame")
        .map(|v| {
            v.as_i64()
                .filter(|x| *x >= 0)
                .ok_or("start_frame must be nonnegative integer")
        })
        .transpose()?
        .unwrap_or(0);
    if events.iter().any(|e| {
        e.rec_out
            .checked_add(start)
            .is_none_or(|n| sec(n, rate) > crate::guard::limits().max_duration_s)
    }) {
        return Err("conformed EDL exceeds project duration limits".into());
    }
    let mut result = json!({"format":"cmx3600","strict_picture":true,"title":parsed.title,"event_count":events.len(),
        "rate_num":rate.num,"rate_den":rate.den,"drop_frame":parsed.drop,"record_start_timecode":label(base,rate,parsed.drop)?,
        "project_start_frame":start,"edit_map":map_events_doc(&events,&reels,rate,parsed.drop,base)?,"reels":reel_report(&reels,rate,parsed.drop)?,
        "informational_comments_ignored":parsed.ignored_comments,"contract":"explicit reel mapping plus verified native CFR and source timecode; imported clips are picture-only, no claim that different online media bytes match offline pixels"});
    for r in reels.values() {
        r.check_stamp()?;
    }
    if crate::proxy::stamp(&path)? != edl_stamp {
        return Err("EDL changed during reel preflight; retry".into());
    }
    if bool_arg(a, "dry_run", false)? {
        result["dry_run"] = json!(true);
        result["no_history"] = json!(true);
        return Ok(result);
    }
    if ss.project.tracks.iter().any(|t| t.solo) {
        return Err("disable existing solo tracks before adding conformed picture".into());
    }
    let tr = crate::commands::dispatch_nested(
        ss,
        "add_track",
        &json!({"name":a.get("track_name").and_then(Value::as_str).unwrap_or(&parsed.title)}),
    )?;
    let tid = tr["track_id"]
        .as_str()
        .ok_or("add_track returned no ID")?
        .to_owned();
    for r in reels.values_mut() {
        if r.asset.is_none() {
            let imp =
                crate::commands::dispatch_nested(ss, "import_media", &json!({"path":r.media}))?;
            r.asset = Some(
                imp["asset_id"]
                    .as_str()
                    .ok_or("import_media returned no ID")?
                    .to_owned(),
            );
        }
    }
    let mut created = vec![];
    for e in events {
        crate::guard::check();
        let r = &reels[&e.reel];
        let out = crate::commands::dispatch_nested(
            ss,
            "add_clip",
            &json!({"track_id":tid,"asset_id":r.asset.as_ref().unwrap(),
            "source_type":"media","start":sec(start+e.rec_in,rate),"duration":sec(e.rec_out-e.rec_in,rate),"in_point":sec(e.src_in,rate)}),
        )?;
        let id = out["clip_id"].as_str().ok_or("add_clip returned no ID")?;
        ss.project
            .find_clip_mut(id)
            .ok_or("new conformed clip missing")?
            .audio
            .mute = true;
        created.push(json!({"event":e.ordinal,"clip_id":id,"reel":e.reel,"record_in_project_frame":start+e.rec_in,"record_out_project_frame":start+e.rec_out}));
    }
    for r in reels.values() {
        r.check_stamp()?;
    }
    if crate::proxy::stamp(&path)? != edl_stamp {
        return Err("EDL changed before final conform disposition; retry".into());
    }
    result["track_id"] = json!(tid);
    result["clips"] = json!(created);
    result["reels"] = json!(reel_report(&reels, rate, parsed.drop)?);
    result["dry_run"] = json!(false);
    Ok(result)
}

fn reel_schema() -> Value {
    json!({"type":"object","description":"Explicit unique 1..8-character uppercase reel IDs mapped to {asset_id or local path (import only), optional source_start_timecode if untagged}. Never guessed from filenames.","additionalProperties":{"type":"object","properties":{"asset_id":{"type":"string"},"path":{"type":"string"},"source_start_timecode":{"type":"string"}}}})
}
pub fn commands() -> Vec<Command> {
    vec![
    Command{name:"export_reel_edl",mutates:false,
        description:"Export a frame-exact cut-only CMX3600 picture EDL using explicit reel IDs and validated source timecodes. Checks every native decoded picture's CFR timestamps, source handles, exact record lattice and FCM; no guessed reels, transitions, retimes or effects. Selected picture track only; audio not carried.",
        schema:obj(vec![("track_id",s("explicit selected picture track")),("reels",reel_schema()),("record_start_timecode",s("sequence SMPTE origin, default zero")),
            ("drop_frame",json!({"type":"boolean","default":false})),("title",s("optional sequence title")),("path",s("optional local .edl output")),("overwrite",json!({"type":"boolean","default":false}))],&["track_id","reels"]),run:export},
    Command{name:"import_reel_edl",mutates:true,
        description:"Reconform a strict CMX3600 picture EDL to explicit original reels and native decoded frame/timecode evidence. Only V C events, matching source/record rates and exact source ranges. Dry run changes nothing, apply adds one muted-audio picture track atomically; refuses missing reels or unsupported edits.",
        schema:obj(vec![("path",s("UTF-8 or ASCII CMX3600 .edl")),("reels",reel_schema()),("record_start_timecode",s("explicit origin unless Kimo EDL supplies it")),
            ("drop_frame",json!({"type":"boolean"})),("start_frame",json!({"type":"integer","minimum":0})),("track_name",s("optional imported picture track name")),
            ("dry_run",json!({"type":"boolean","default":false}))],&["path","reels"]),run:import},
]
}
