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
    picture_profile(path, k, width, height, false, false, false).map(|(n, _)| n)
}
pub(in crate::av_link) fn silent_picture(
    path: &Path,
    k: Clock,
    width: u32,
    height: u32,
) -> Result<i64, String> {
    picture_profile(path, k, width, height, true, false, false).map(|(n, _)| n)
}
/// Private reviewed merge snapshot: refuse decoder errors even when an
/// error-concealing native decoder reports success and plausible timestamps.
pub(in crate::av_link) fn strict_picture(
    path: &Path,
    k: Clock,
    width: u32,
    height: u32,
) -> Result<i64, String> {
    picture_profile(path, k, width, height, false, true, false).map(|(n, _)| n)
}
/// Narrow online picture substitution: compare actual declared signal
/// interpretations of the private pinned byte copies. This is additional to
/// the exact decoded-frame lattice proof, never a conversion or inferred IDT.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub(in crate::av_link) struct PictureSignal {
    stream: SampleSignal,
    decoded_frames: SampleSignal,
    stream_field_order: Option<String>,
    display_aspect: Option<String>,
}
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
struct SampleSignal {
    pixel_format: String,
    sample_aspect: Option<String>,
    color_range: Option<String>,
    color_matrix: Option<String>,
    color_primaries: Option<String>,
    color_transfer: Option<String>,
    chroma_location: Option<String>,
}
fn declaration(row: &Value, key: &str) -> Result<Option<String>, String> {
    match row.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) if matches!(s.as_str(), "unknown" | "unspecified" | "N/A") => {
            Ok(None)
        }
        Some(Value::String(s))
            if !s.is_empty()
                && s.len() <= 80
                && s.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b':')) =>
        {
            Ok(Some(s.clone()))
        }
        _ => Err(format!("invalid online picture signal declaration '{key}'")),
    }
}
fn sample_signal(row: &Value) -> Result<SampleSignal, String> {
    let sar = declaration(row, "sample_aspect_ratio")?;
    if sar.as_deref().is_some_and(|x| x != "1:1") {
        return Err(
            "online picture replacement requires square or consistently undeclared pixel aspect"
                .into(),
        );
    }
    if row
        .get("side_data_list")
        .is_some_and(|v| !v.as_array().is_some_and(|a| a.is_empty()))
    {
        return Err("online picture replacement refuses unsupported display/rotation or per-frame side data".into());
    }
    if row["tags"]
        .get("rotate")
        .is_some_and(|v| v.as_str().and_then(|x| x.parse::<f64>().ok()) != Some(0.))
    {
        return Err("online picture replacement refuses rotated source aperture".into());
    }
    for edge in ["crop_top", "crop_bottom", "crop_left", "crop_right"] {
        if row.get(edge).is_some_and(|v| number(v) != Some(0)) {
            return Err("online picture replacement refuses decoded crop aperture".into());
        }
    }
    Ok(SampleSignal {
        pixel_format: declaration(row, "pix_fmt")?
            .ok_or("online picture missing decoded pixel format")?,
        sample_aspect: sar,
        color_range: declaration(row, "color_range")?,
        color_matrix: declaration(row, "color_space")?,
        color_primaries: declaration(row, "color_primaries")?,
        color_transfer: declaration(row, "color_transfer")?,
        chroma_location: declaration(row, "chroma_location")?,
    })
}
impl SampleSignal {
    fn compatible_declarations(&self, other: &Self) -> bool {
        self.pixel_format == other.pixel_format
            && [
                (&self.sample_aspect, &other.sample_aspect),
                (&self.color_range, &other.color_range),
                (&self.color_matrix, &other.color_matrix),
                (&self.color_primaries, &other.color_primaries),
                (&self.color_transfer, &other.color_transfer),
                (&self.chroma_location, &other.chroma_location),
            ]
            .iter()
            .all(|(a, b)| a.as_ref().zip(b.as_ref()).is_none_or(|(a, b)| a == b))
    }
}
pub(in crate::av_link) fn strict_picture_signal(
    path: &Path,
    k: Clock,
    width: u32,
    height: u32,
) -> Result<(i64, PictureSignal), String> {
    let (count, signal) = picture_profile(path, k, width, height, false, true, true)?;
    Ok((
        count,
        signal.ok_or("missing reviewed native picture signal")?,
    ))
}
fn picture_profile(
    path: &Path,
    k: Clock,
    width: u32,
    height: u32,
    silent: bool,
    strict: bool,
    review_signal: bool,
) -> Result<(i64, Option<PictureSignal>), String> {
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
    let stream_signal = if review_signal {
        let field = declaration(v, "field_order")?;
        if field.as_deref().is_some_and(|x| x != "progressive")
            || number(&v["coded_width"]) != Some(i64::from(width))
            || number(&v["coded_height"]) != Some(i64::from(height))
        {
            return Err("online picture replacement requires a progressive full coded raster without alternate aperture".into());
        }
        let dar = declaration(v, "display_aspect_ratio")?;
        if let Some(dar) = &dar {
            let (a, b) = dar.split_once(':').ok_or("invalid online display aspect")?;
            let a = a
                .parse::<u32>()
                .map_err(|_| "invalid online display aspect")?;
            let b = b
                .parse::<u32>()
                .map_err(|_| "invalid online display aspect")?;
            if a == 0
                || b == 0
                || u64::from(a) * u64::from(height) != u64::from(b) * u64::from(width)
            {
                return Err(
                    "online picture replacement refuses an alternate display aperture".into(),
                );
            }
        }
        Some((sample_signal(v)?, field, dar))
    } else {
        None
    };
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
            if review_signal {
                "frame=best_effort_timestamp,duration,pkt_duration,width,height,interlaced_frame,repeat_pict,pix_fmt,sample_aspect_ratio,color_range,color_space,color_primaries,color_transfer,chroma_location,crop_top,crop_bottom,crop_left,crop_right:frame_side_data=side_data_type"
            } else {
                "frame=best_effort_timestamp,duration,pkt_duration,width,height,interlaced_frame"
            },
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
    let mut decoded_signal = None;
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
        if let Some((stream, _, _)) = &stream_signal {
            if number(&f["interlaced_frame"]) != Some(0) || number(&f["repeat_pict"]) != Some(0) {
                return Err(
                    "online picture replacement requires progressive non-repeated native frames"
                        .into(),
                );
            }
            let signal = sample_signal(f)?;
            if !stream.compatible_declarations(&signal)
                || decoded_signal.as_ref().is_some_and(|old| old != &signal)
            {
                return Err("online picture replacement refuses contradictory or changing native sample/color declarations".into());
            }
            decoded_signal = Some(signal);
        }
    }
    let total = frames.len() as i64;
    let extent = number(&v["duration_ts"]);
    if extent.is_some_and(|t| !at(t, total)) || (extent.is_none() && final_duration.is_none()) {
        return Err("unknown or inconsistent native exclusive picture extent".into());
    }
    let signal = match stream_signal {
        Some((stream, stream_field_order, display_aspect)) => Some(PictureSignal {
            stream,
            stream_field_order,
            display_aspect,
            decoded_frames: decoded_signal.ok_or("missing reviewed decoded picture signal")?,
        }),
        None => None,
    };
    Ok((total, signal))
}
