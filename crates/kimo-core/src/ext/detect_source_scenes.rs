//! Native presentation scene detection on original timed media. Unlike the
//! project-rate visual sampling route this sees every consecutive selected
//! decoded picture, with its actual rational presentation timestamp.
use super::kit::*;
use crate::perception::native_shots::{self, Event, Image, Options, Score};
use std::{
    path::{Path, PathBuf},
    process::Command as Process,
    time::{Duration, Instant},
};

#[path = "detect_source_scenes/razor.rs"]
mod razor;

const MAX_NATIVE: usize = 216_000;
const MAX_ANALYSED: usize = 20_000;
const MAX_CAPTURE: usize = 32 << 20;
const MAX_EVENTS: usize = 4096;
fn int(v: &Value) -> Option<i64> {
    v.as_i64().or_else(|| v.as_str()?.parse().ok())
}
fn remaining(deadline: Instant) -> Result<Duration, String> {
    let t = deadline.saturating_duration_since(Instant::now());
    if t.is_zero() {
        Err("native shot analysis deadline exceeded".into())
    } else {
        Ok(t)
    }
}
fn probe(path: &Path, args: &[&str], cap: usize, deadline: Instant) -> Result<Value, String> {
    crate::resource_limits::reserve(
        cap.checked_mul(4)
            .ok_or("native picture index budget overflow")?,
    )?;
    let mut c = Process::new("ffprobe");
    c.args(["-v", "error", "-threads", "2"])
        .args(args)
        .args(["-of", "json"])
        .arg(path);
    let bytes = crate::color::process::decode_capture(&mut c, cap, remaining(deadline)?)?;
    serde_json::from_slice(&bytes).map_err(|e| format!("invalid native picture index: {e}"))
}
struct Clock {
    pts: Vec<i64>,
    num: i64,
    den: i64,
    end: Option<i64>,
    w: usize,
    h: usize,
    transfer: Option<String>,
    has_audio: bool,
    zero_origin: bool,
}
impl Clock {
    fn time(&self, pts: i64) -> f64 {
        (pts - self.pts[0]) as f64 * self.num as f64 / self.den as f64
    }
    fn frame(&self, i: usize) -> Value {
        json!({"source_ordinal":i,"source_pts":self.pts[i],"source_seconds":self.time(self.pts[i])})
    }
    fn index(path: &Path, deadline: Instant) -> Result<Self, String> {
        let v = probe(path, &["-show_streams", "-show_format"], 1 << 20, deadline)?;
        let videos: Vec<_> = v["streams"]
            .as_array()
            .ok_or("source stream list missing")?
            .iter()
            .filter(|s| s["codec_type"] == "video")
            .collect();
        if videos.len() != 1 {
            return Err(
                "native scene detection requires one unambiguous timed video stream".into(),
            );
        }
        let s = videos[0];
        if int(&s["disposition"]["attached_pic"]).unwrap_or(0) != 0 {
            return Err("attached poster is not timed source picture".into());
        }
        let w = int(&s["width"])
            .filter(|v| *v >= 8)
            .and_then(|n| usize::try_from(n).ok())
            .ok_or("invalid source width")?;
        let h = int(&s["height"])
            .filter(|v| *v >= 8)
            .and_then(|n| usize::try_from(n).ok())
            .ok_or("invalid source height")?;
        if w.checked_mul(h).is_none_or(|n| {
            n as u64
                > crate::guard::limits()
                    .max_pixels
                    .min(crate::resource_limits::current().max_pixels)
        }) {
            return Err("source picture exceeds raster limits".into());
        }
        let (a, b) = s["time_base"]
            .as_str()
            .and_then(|s| s.split_once('/'))
            .ok_or("missing native picture time base")?;
        let num: i64 = a
            .parse()
            .map_err(|_| "invalid picture time base numerator")?;
        let den: i64 = b
            .parse()
            .map_err(|_| "invalid picture time base denominator")?;
        if num <= 0 || den <= 0 || num > i32::MAX as i64 || den > i32::MAX as i64 {
            return Err("invalid native picture time base".into());
        }
        let p = probe(
            path,
            &[
                "-select_streams",
                "v:0",
                "-show_entries",
                "frame=best_effort_timestamp,duration,pkt_duration,width,height,interlaced_frame",
            ],
            MAX_CAPTURE,
            deadline,
        )?;
        let frames = p["frames"]
            .as_array()
            .ok_or("decoded picture timestamps missing")?;
        if frames.len() < 2 || frames.len() > MAX_NATIVE {
            return Err(format!(
                "native picture index requires 2..={MAX_NATIVE} decoded frames"
            ));
        }
        let mut pts = Vec::with_capacity(frames.len());
        for f in frames {
            crate::guard::check();
            let t = int(&f["best_effort_timestamp"]).ok_or("native decoded frame PTS missing")?;
            if pts.last().is_some_and(|p| t <= *p)
                || int(&f["width"]) != Some(w as i64)
                || int(&f["height"]) != Some(h as i64)
                || int(&f["interlaced_frame"]).unwrap_or(0) != 0
            {
                return Err("ambiguous native presentation clock, variable raster or interlaced field pictures".into());
            }
            pts.push(t);
        }
        let first = pts[0];
        let last = *pts.last().unwrap();
        let span = last
            .checked_sub(first)
            .ok_or("native presentation extent overflow")?;
        if span as f64 * num as f64 / den as f64 > crate::guard::limits().max_duration_s {
            return Err("native picture extent exceeds analysis duration limit".into());
        }
        let f = frames.last().unwrap();
        let tail = int(&f["duration"])
            .filter(|n| *n > 0)
            .or_else(|| int(&f["pkt_duration"]).filter(|n| *n > 0))
            .and_then(|n| last.checked_add(n));
        let total = int(&s["duration_ts"])
            .filter(|n| *n > 0)
            .and_then(|n| int(&s["start_pts"]).unwrap_or(first).checked_add(n))
            .filter(|n| *n > last);
        let end = match (tail, total) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (Some(a), None) | (None, Some(a)) => Some(a),
            _ => None,
        };
        if end.is_some_and(|e| e.checked_sub(first).is_none()) {
            return Err("native final picture extent overflow".into());
        }
        Ok(Self {
            pts,
            num,
            den,
            end,
            w,
            h,
            transfer: s["color_transfer"].as_str().map(str::to_owned),
            has_audio: v["streams"]
                .as_array()
                .unwrap()
                .iter()
                .any(|s| s["codec_type"] == "audio"),
            zero_origin: first == 0
                && int(&s["start_pts"]) == Some(0)
                && v["format"]["start_time"]
                    .as_str()
                    .and_then(|x| x.parse::<f64>().ok())
                    == Some(0.0),
        })
    }
}
fn integer(a: &Value, k: &str, default: i64, lo: i64, hi: i64) -> Result<i64, String> {
    let v = a
        .get(k)
        .map(|v| v.as_i64().ok_or_else(|| format!("{k} must be integer")))
        .transpose()?
        .unwrap_or(default);
    if !(lo..=hi).contains(&v) {
        return Err(format!("{k} must be in {lo}..={hi}"));
    }
    Ok(v)
}
fn number(a: &Value, k: &str, default: f64, lo: f64, hi: f64) -> Result<f64, String> {
    let v = a
        .get(k)
        .map(|v| v.as_f64().ok_or_else(|| format!("{k} must be numeric")))
        .transpose()?
        .unwrap_or(default);
    if !(lo..=hi).contains(&v) || !v.is_finite() {
        return Err(format!("{k} must be in {lo}..={hi}"));
    }
    Ok(v)
}
fn event(e: &Event, scores: &[Score], clock: &Clock, first: usize) -> Value {
    let i = first + e.first;
    let s = &scores[e.first];
    let mut v = json!({"kind":e.kind,"source_ordinal":i,"source_pts":clock.pts[i],"source_seconds":clock.time(clock.pts[i]),
        "before":clock.frame(i-1),"score":e.peak,"entry_raw_difference":s.raw,"entry_compensated_difference":s.compensated,
        "entry_color_difference":s.color,"entry_edge_difference":s.edge,"entry_histogram_difference":s.histogram,
        "entry_luma_delta":s.luma_delta,"matched_translation_thumbnail_px":[s.shift_x,s.shift_y],"entry_structure_correlation":s.structure_correlation});
    if let Some(out) = e.out {
        v["interval_out_exclusive"] = clock.frame(first + out);
    }
    if let Some(r) = e.return_error {
        v["return_residual"] = json!(r);
    }
    if let Some(r) = e.blend_error {
        v["crossfade_model_max_residual"] = json!(r);
    }
    if let Some(dip) = e.dip {
        v["dip_frame"] = clock.frame(first + dip);
    }

    v
}
fn run(ss: &mut Session, a: &Value) -> Result<Value, String> {
    let id = str_arg(a, "asset_id")?;
    crate::media_pins::verify_asset(&ss.project,id)?;
    let orig = ss
        .project
        .assets
        .get(id)
        .ok_or("unknown original video asset")?;
    if crate::render::is_still_path(&orig.path) || orig.path.ends_with(".kimopx") {
        return Err("scene detection requires timed video, not a still".into());
    }
    let path = PathBuf::from(ss.project.resolve(&orig.path));
    let stamp = crate::proxy::stamp(&path)?;
    let deadline = Instant::now()
        .checked_add(Duration::from_secs(crate::guard::limits().export_timeout_s))
        .ok_or("scene analysis deadline overflow")?;
    let clock = Clock::index(&path, deadline)?;
    analyse(id, &path, &stamp, &clock, a, deadline)
}

fn analyse(
    id: &str,
    path: &Path,
    stamp: &crate::proxy::Stamp,
    clock: &Clock,
    a: &Value,
    deadline: Instant,
) -> Result<Value, String> {
    let first = integer(a, "first_ordinal", 0, 0, (clock.pts.len() - 1) as i64)? as usize;
    let out = integer(
        a,
        "out_ordinal",
        clock.pts.len() as i64,
        1,
        clock.pts.len() as i64,
    )? as usize;
    if out < first + 2 || out - first > MAX_ANALYSED {
        return Err(format!("choose a native range of 2..={MAX_ANALYSED} frames (use overlapping ordinal ranges for long media)"));
    }
    let n = out - first;
    let side = integer(a, "analysis_side", 80, 32, 96)? as usize;
    let radius = integer(a, "translation_radius", 6, 0, 12)? as i32;
    let sensitivity = number(a, "sensitivity", 0.5, 0., 1.)?;
    let threshold = number(a, "threshold", 0.30 - 0.20 * sensitivity, 0.08, 0.5)?;
    let max_flash_s = number(a, "max_flash_s", 0.20, 0.03, 0.5)?;
    let max_gradual_s = number(a, "max_gradual_s", 2.0, 0.1, 4.)?;
    let return_scores = a
        .get("return_scores")
        .map(|v| v.as_bool().ok_or("return_scores must be boolean"))
        .transpose()?
        .unwrap_or(false);
    let (w, h) = native_shots::compact_dimensions(clock.w, clock.h, side);
    if w.min(h) < 8 {
        return Err("source aspect is too extreme for stable spatial scene analysis".into());
    }
    let bytes = w
        .checked_mul(h)
        .and_then(|x| x.checked_mul(3))
        .ok_or("analysis frame size overflow")?;
    if bytes.checked_mul(n + 1).is_none_or(|b| b > 256 << 20) {
        return Err("native decode range exceeds bounded process budget; shorten range or lower analysis_side".into());
    }
    let (sw, sh) = native_shots::compact_dimensions(w, h, 32);
    let memory = n
        .checked_mul(
            sw.checked_mul(sh)
                .and_then(|s| s.checked_mul(5))
                .ok_or("compact feature size overflow")?
                + 768,
        )
        .and_then(|s| s.checked_add(bytes * 8))
        .ok_or("scene evidence budget overflow")?;
    crate::resource_limits::reserve(memory)?;
    // select by decoded ordinal, from original source origin: no nominal
    // fps resampling, timestampless seek or skipped short flashes.
    let vf = format!(
        "select='between(n,{first},{})',scale={w}:{h}:flags=area,format=rgb24",
        out - 1
    );
    let count = (n + 1).to_string();
    let mut cmd = Process::new("ffmpeg");
    cmd.args([
        "-v",
        "error",
        "-nostdin",
        "-noautorotate",
        "-threads",
        "2",
        "-i",
    ])
    .arg(path)
    .args([
        "-map",
        "0:v:0",
        "-an",
        "-sn",
        "-dn",
        "-filter_threads",
        "1",
        "-vf",
        &vf,
        "-fps_mode",
        "passthrough",
        "-frames:v",
        &count,
        "-c:v",
        "rawvideo",
        "-threads:v",
        "1",
        "-pix_fmt",
        "rgb24",
        "-f",
        "rawvideo",
        "-",
    ]);
    let mut stream =
        crate::color::process::DecodeStream::new(&mut cmd, bytes, n + 1, remaining(deadline)?)?;
    let mut compact = Vec::with_capacity(n);
    let mut scores = Vec::with_capacity(n);
    let mut prev: Option<Image> = None;
    for i in 0..n {
        crate::guard::check();
        let raw = stream.next()?.ok_or_else(|| {
            format!(
                "native decoded stream ended before requested picture {}",
                first + i
            )
        })?;
        let f = Image::new(w, h, raw)?;
        scores.push(
            prev.as_ref()
                .map(|p| native_shots::compare(p, &f, radius))
                .unwrap_or_default(),
        );
        compact.push(f.compact(32)?);
        prev = Some(f);
    }
    if stream.next()?.is_some() {
        return Err("native decoded stream supplied unexpected extra picture".into());
    }
    stream.finish()?;
    if &crate::proxy::stamp(path)? != stamp {
        return Err("original media changed during native scene analysis".into());
    }
    let events = native_shots::classify(
        &compact,
        &scores,
        &clock.pts[first..out],
        clock.num as f64 / clock.den as f64,
        Options {
            threshold,
            max_flash_s,
            max_gradual_s,
        },
    );
    if events.len() > MAX_EVENTS {
        return Err("too many scene candidates; choose a shorter native ordinal range".into());
    }
    let found = events
        .iter()
        .map(|e| event(e, &scores, clock, first))
        .collect::<Vec<_>>();
    let hard = events.iter().filter(|e| e.kind == "hard_cut").count();
    let gradual = events
        .iter()
        .filter(|e| matches!(e.kind, "dissolve" | "fade_in" | "fade_out" | "dip_to_black"))
        .count();
    let flashes = events.iter().filter(|e| e.kind == "flash").count();
    let compensated = scores
        .iter()
        .skip(1)
        .filter(|s| {
            s.raw >= threshold && s.compensated < threshold && (s.shift_x != 0 || s.shift_y != 0)
        })
        .count();
    let mut r = json!({"asset_id":id,"source_frame_count":clock.pts.len(),"native_time_base":{"num":clock.num,"den":clock.den},"native_origin_pts":clock.pts[0],
        "range":{"first_ordinal":first,"out_exclusive_ordinal":out,"first_pts":clock.pts[first],"out_exclusive_pts":clock.pts.get(out).copied().or(clock.end),"analysed_pictures":n},
        "count":found.len(),"events":found,"hard_cut_count":hard,"gradual_count":gradual,"flash_count":flashes,
        "motion_explained_high_raw_pairs":compensated,"source_transfer_tag":clock.transfer,
        "parameters":{"analysis_width":w,"analysis_height":h,"translation_radius_thumbnail_px":radius,"threshold":threshold,"max_flash_s":max_flash_s,"max_flash_native_frames":12,"max_gradual_s":max_gradual_s,"max_gradual_native_edges":120},
        "advisory_only":true,"project_changed":false,
        "contract":"native decoded picture order, rational source PTS; not a composited/project frame edit decision",
        "notes":["threshold is photometric/spatial evidence, not calibrated probability","flash is an exposure-like short return to the preceding spatial picture; dissolves/fades need convex RGB endpoint evidence","bounded translation only; rotations, whip pans outside search radius, occlusion and complex moving transitions may be missed or ambiguous","RGB code-value thumbnails in encoded orientation, not mastered/HDR presentation; first/last scanned frame lacks context outside selected ordinal range"]});
    if return_scores {
        let stride = n.div_ceil(10000);
        r["score_stride_native_frames"] = json!(stride);
        r["scores"]=json!((0..n).step_by(stride).map(|i|json!({"source_ordinal":first+i,"source_pts":clock.pts[first+i],"raw":scores[i].raw,"compensated":scores[i].compensated,"translation_px":[scores[i].shift_x,scores[i].shift_y],"histogram_difference":scores[i].histogram})).collect::<Vec<_>>());
    }
    Ok(r)
}
pub fn commands() -> Vec<Command> {
    let mut tools = vec![Command{name:"detect_source_scenes",mutates:false,
    description:"Detect source-native hard cuts, short exposure-return flashes and dissolve/fade candidates with exact decoded picture PTS. Streams every selected original frame; compares spatial RGB/edges after bounded global translation, uses adjacent scene context and actual endpoint blending. Advisory, deterministic, not a project-rate seek or automatic split. Scores are evidence, not probabilities.",
    schema:obj(vec![("asset_id",s("original timed media asset")),("first_ordinal",json!({"type":"integer","minimum":0})),("out_ordinal",json!({"type":"integer","minimum":1,"description":"exclusive native picture ordinal"})),
    ("analysis_side",json!({"type":"integer","minimum":32,"maximum":96,"default":80})),("translation_radius",json!({"type":"integer","minimum":0,"maximum":12,"default":6})),
    ("sensitivity",n("0..1, threshold defaults to 0.30 - 0.20*sensitivity")),("threshold",n("normalized compensated cut threshold 0.08..0.5")),
    ("max_flash_s",n("short exposure return bound, 0.03..0.5 seconds")),("max_gradual_s",n("convex transition search duration, 0.1..4s")),("return_scores",json!({"type":"boolean"}))],&["asset_id"]),run}];
    tools.extend(razor::commands());
    tools
}
