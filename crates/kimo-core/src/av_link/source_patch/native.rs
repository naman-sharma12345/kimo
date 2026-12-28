//! Match native decoded picture timestamps to the requested project lattice.
//! Rate tags alone cannot distinguish a dropped frame followed by a duplicate.
use super::Clock;
use serde_json::Value;
use std::{
    path::Path,
    process::Command,
    time::{Duration, Instant},
};

fn number(v: &Value) -> Option<i64> {
    v.as_i64().or_else(|| v.as_str()?.parse().ok())
}
fn ratio(v: &Value) -> Result<(i128, i128), String> {
    let (n, d) = v
        .as_str()
        .and_then(|s| s.split_once('/'))
        .ok_or("missing native rate")?;
    let pos = |s: &str| {
        s.parse::<u32>()
            .ok()
            .filter(|n| *n > 0)
            .map(i128::from)
            .ok_or("invalid native rate")
    };
    Ok((pos(n)?, pos(d)?))
}
fn probe(
    path: &Path,
    args: &[&str],
    cap: usize,
    deadline: Instant,
    strict: bool,
) -> Result<Value, String> {
    // The verified merge uses the opt-in error-diagnostic capture. It is
    // deliberately capped at the strict reader's 16MiB JSON bound.
    let cap = if strict { cap.min(16 << 20) } else { cap };
    crate::resource_limits::reserve(cap * 5)?;
    let mut cmd = Command::new("ffprobe");
    cmd.args([
        "-v",
        "error",
        "-threads",
        "1",
        "-protocol_whitelist",
        "file,pipe",
        "-format_whitelist",
        "mov,matroska,avi,mxf,nut,mpeg,mpegts",
    ])
    .args(args)
    .args(["-of", "json"])
    .arg(path);
    let remaining = deadline
        .checked_duration_since(Instant::now())
        .ok_or("source patch clock deadline exceeded")?;
    let bytes = if strict {
        crate::color::process::capture_strict(&mut cmd, cap, remaining)?
    } else {
        crate::color::process::decode_capture(&mut cmd, cap, remaining)?
    };
    serde_json::from_slice(&bytes).map_err(|e| format!("invalid source picture clock: {e}"))
}

pub(in crate::av_link) fn picture(
    path: &Path,
    k: Clock,
    width: u32,
    height: u32,
) -> Result<i64, String> {
    picture_profile(path, k, width, height, false, false)
}
pub(in crate::av_link) fn silent_picture(
    path: &Path,
    k: Clock,
    width: u32,
    height: u32,
) -> Result<i64, String> {
    picture_profile(path, k, width, height, true, false)
}
/// Private reviewed merge snapshot: refuse decoder errors even when an
/// error-concealing native decoder reports success and plausible timestamps.
pub(in crate::av_link) fn strict_picture(
    path: &Path,
    k: Clock,
    width: u32,
    height: u32,
) -> Result<i64, String> {
    picture_profile(path, k, width, height, false, true)
}
fn picture_profile(
    path: &Path,
    k: Clock,
    width: u32,
    height: u32,
    silent: bool,
    strict: bool,
) -> Result<i64, String> {
    let deadline = Instant::now() + Duration::from_secs(120);
    let h = probe(
        path,
        &["-show_streams", "-show_format"],
        1 << 20,
        deadline,
        strict,
    )?;
    let rows = h["streams"]
        .as_array()
        .ok_or("missing source picture streams")?;
    if silent && (rows.len() != 1 || rows[0]["codec_type"] != "video") {
        return Err(
            "linked OTIO picture original must contain exactly one silent native video stream"
                .into(),
        );
    }
    let mut videos = rows.iter().filter(|s| s["codec_type"] == "video");
    let v = videos.next().ok_or("source patch needs a timed movie")?;
    if videos.next().is_some()
        || number(&v["disposition"]["attached_pic"]).unwrap_or(0) != 0
        || number(&v["start_pts"]) != Some(0)
        || h["format"]["start_time"]
            .as_str()
            .and_then(|x| x.parse::<f64>().ok())
            != Some(0.)
        || width == 0
        || height == 0
        || number(&v["width"]) != Some(i64::from(width))
        || number(&v["height"]) != Some(i64::from(height))
    {
        return Err(
            "source patch requires one zero-origin native movie stream with its pinned raster"
                .into(),
        );
    }
    for tag in ["avg_frame_rate", "r_frame_rate"] {
        let (n, d) = ratio(&v[tag])?;
        if n * i128::from(k.den) != d * i128::from(k.num) {
            return Err("source patch requires a true matching constant picture rate; conform mixed-rate sources first".into());
        }
    }
    let (n, d) = ratio(&v["time_base"])?;
    let at = |t: i64, ordinal: i64| {
        i128::from(t) * n * i128::from(k.num) == i128::from(ordinal) * d * i128::from(k.den)
    };
    let f = probe(
        path,
        &[
            "-select_streams",
            "v:0",
            "-show_entries",
            "frame=best_effort_timestamp,duration,pkt_duration,width,height,interlaced_frame",
        ],
        32 << 20,
        deadline,
        strict,
    )?;
    let frames = f["frames"]
        .as_array()
        .filter(|x| !x.is_empty() && x.len() <= 100_000)
        .ok_or("source patch supports 1..100000 decoded native pictures")?;
    let mut final_duration = None;
    for (i, f) in frames.iter().enumerate() {
        crate::guard::check();
        let t = number(&f["best_effort_timestamp"]).ok_or("native picture timestamp missing")?;
        final_duration = number(&f["duration"]).or_else(|| number(&f["pkt_duration"]));
        if !at(t, i as i64)
            || final_duration.is_some_and(|x| !at(x, 1))
            || number(&f["width"]) != Some(i64::from(width))
            || number(&f["height"]) != Some(i64::from(height))
            || number(&f["interlaced_frame"]).unwrap_or(0) != 0
        {
            return Err(format!(
                "native picture {i} is not on the progressive constant-raster project frame lattice"
            ));
        }
    }
    let total = frames.len() as i64;
    let extent = number(&v["duration_ts"]);
    if extent.is_some_and(|t| !at(t, total)) || (extent.is_none() && final_duration.is_none()) {
        return Err("unknown or inconsistent native exclusive picture extent".into());
    }
    Ok(total)
}
