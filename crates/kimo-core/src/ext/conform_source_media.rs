//! Source-clock conform: create a new verified edit-ready, lossless all-intra
//! MOV without changing the source or timeline. Every CFR output frame is
//! matched to the native decoded presentation interval that contains it.
use super::kit::*;
#[path="conform_source_media/plate.rs"]
mod plate;
#[path="conform_source_media/returned.rs"]
mod returned;
// Stateless source-ordinal solve route; keep the reviewed MOV and member readers private.
pub(crate) use returned::native_solve::{run as solve_native_plate,schema as solve_native_plate_schema};
#[path="conform_source_media/scene_plate.rs"]
mod scene_plate;
use serde::Serialize;
use std::{
    path::{Path, PathBuf},
    process::Command as Process,
    time::{Duration, Instant},
};

const MAX_FRAMES: usize = 100_000;
const MAX_CAPTURE: usize = 32 << 20;
const AUDIO_SR: i64 = 48_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
struct Rat {
    num: i64,
    den: i64,
}
impl Rat {
    fn new(n: i64, d: i64) -> Result<Self, String> {
        if n <= 0 || d <= 0 || n > i32::MAX as i64 || d > i32::MAX as i64 {
            return Err("invalid rational clock".into());
        }
        let (mut a, mut b) = (n, d);
        while b != 0 {
            let r = a % b;
            a = b;
            b = r;
        }
        Ok(Self {
            num: n / a,
            den: d / a,
        })
    }
    fn parse(s: &str) -> Result<Self, String> {
        let (n, d) = s
            .split_once('/')
            .ok_or("rational clock missing denominator")?;
        Self::new(
            n.parse().map_err(|_| "invalid clock numerator")?,
            d.parse().map_err(|_| "invalid clock denominator")?,
        )
    }
    fn equal_ticks(self, t: i64, other: Self, u: i64) -> bool {
        t as i128 * self.num as i128 * other.den as i128
            == u as i128 * other.num as i128 * self.den as i128
    }
    fn seconds(self, t: i64) -> f64 {
        t as f64 * self.num as f64 / self.den as f64
    }
    fn text(self) -> String {
        format!("{}/{}", self.num, self.den)
    }
}
fn int(v: &Value) -> Option<i64> {
    v.as_i64().or_else(|| v.as_str()?.parse().ok())
}
fn pos(v: &Value) -> Option<i64> {
    int(v).filter(|v| *v > 0)
}
fn ceil_ratio(n: i128, d: i128) -> Result<i64, String> {
    if n < 0 || d <= 0 {
        return Err("invalid nonnegative conform extent".into());
    }
    i64::try_from(n / d + i128::from(n % d != 0)).map_err(|_| "conform count overflow".into())
}
fn remaining(deadline: Instant) -> Result<Duration, String> {
    let t = deadline.saturating_duration_since(Instant::now());
    if t.is_zero() {
        Err("source conform deadline exceeded".into())
    } else {
        Ok(t)
    }
}
fn capture_bounded(cmd: &mut Process, cap: usize, deadline: Instant) -> Result<Vec<u8>, String> {
    crate::resource_limits::reserve(cap.saturating_mul(2))?;
    crate::color::process::decode_capture(cmd, cap, remaining(deadline)?)
}
fn json_probe(path: &Path, args: &[&str], cap: usize, deadline: Instant) -> Result<Value, String> {
    let mut cmd = Process::new("ffprobe");
    cmd.args(["-v", "error", "-threads", "2"])
        .args(args)
        .args(["-of", "json"])
        .arg(path);
    // JSON tree overhead may exceed captured UTF-8 bytes.
    crate::resource_limits::reserve(cap.checked_mul(4).ok_or("probe budget overflow")?)?;
    let data = capture_bounded(&mut cmd, cap, deadline)?;
    serde_json::from_slice(&data).map_err(|e| format!("invalid source probe: {e}"))
}
fn header(path: &Path, deadline: Instant) -> Result<Value, String> {
    json_probe(path, &["-show_streams", "-show_format"], 1 << 20, deadline)
}
fn streams(v: &Value, kind: &str) -> Result<Vec<Value>, String> {
    Ok(v["streams"]
        .as_array()
        .ok_or("media stream list missing")?
        .iter()
        .filter(|s| s["codec_type"] == kind)
        .cloned()
        .collect())
}
fn clock(v: &Value) -> Result<Rat, String> {
    Rat::parse(v["time_base"].as_str().ok_or("media time base missing")?)
}
fn normalized(v: &Value) -> Option<&str> {
    v.as_str().filter(|s| {
        !matches!(
            *s,
            "unknown" | "unspecified" | "reserved" | "N/A" | "0:1" | ""
        )
    })
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
struct Raster {
    w: u32,
    h: u32,
    pix_fmt: String,
    sar: Option<String>,
    color: Vec<(String, Option<String>)>,
}
const COLOR_FIELDS: [(&str, &str); 5] = [
    ("color_range", "-color_range"),
    ("color_space", "-colorspace"),
    ("color_primaries", "-color_primaries"),
    ("color_transfer", "-color_trc"),
    ("chroma_location", "-chroma_sample_location"),
];
fn raster(s: &Value) -> Result<Raster, String> {
    let w = pos(&s["width"])
        .and_then(|x| u32::try_from(x).ok())
        .ok_or("invalid picture width")?;
    let h = pos(&s["height"])
        .and_then(|x| u32::try_from(x).ok())
        .ok_or("invalid picture height")?;
    let pixels = u64::from(w) * u64::from(h);
    if pixels
        > crate::guard::limits()
            .max_pixels
            .min(crate::resource_limits::current().max_pixels)
    {
        return Err("source raster exceeds resource limits".into());
    }
    // Lossless x264 all-intra in MOV retains raster/color samples and exact
    // rational PTS. Do not guess a lossy RGB/alpha/bit-depth conversion.
    let pix = s["pix_fmt"].as_str().ok_or("source pixel format missing")?;
    if !matches!(
        pix,
        "yuv420p"
            | "yuv422p"
            | "yuv444p"
            | "yuv420p10le"
            | "yuv422p10le"
            | "yuv444p10le"
            | "yuvj420p"
            | "yuvj422p"
            | "yuvj444p"
    ) {
        return Err(format!(
            "unsupported lossless conform pixel format {pix}; no implicit conversion"
        ));
    }
    let sar = normalized(&s["sample_aspect_ratio"]).map(str::to_owned);
    if let Some(sar) = &sar {
        let q = sar.replace(':', "/");
        Rat::parse(&q)?;
    }
    let color = COLOR_FIELDS
        .iter()
        .map(|(k, _)| (k.to_string(), normalized(&s[*k]).map(str::to_owned)))
        .collect();
    if let Some(order) = normalized(&s["field_order"]) {
        if order != "progressive" {
            return Err("interlaced picture is not supported by progressive source conform".into());
        }
    }
    if int(&s["disposition"]["attached_pic"]).unwrap_or(0) != 0 {
        return Err("source is attached cover art, not timed picture".into());
    }
    if let Some(entries) = s["side_data_list"].as_array() {
        if !entries.is_empty() {
            return Err("source has stream side data (e.g. display rotation or HDR metadata) that cannot be guaranteed in this conform".into());
        }
    }
    Ok(Raster {
        w,
        h,
        pix_fmt: pix.to_owned(),
        sar,
        color,
    })
}
impl Raster {
    fn color_args(&self, cmd: &mut Process) -> Result<(), String> {
        let mut vui = Vec::new();
        for ((k, val), (_, flag)) in self.color.iter().zip(COLOR_FIELDS) {
            let Some(v) = val else {
                continue;
            };
            if !v
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
            {
                return Err(format!("unsupported color tag {k}"));
            }
            cmd.arg(flag).arg(v);
            let option = match k.as_str() {
                "color_space" => Some("colormatrix"),
                "color_primaries" => Some("colorprim"),
                "color_transfer" => Some("transfer"),
                _ => None,
            };
            if let Some(option) = option {
                vui.push(format!("{option}={v}"));
            }
        }
        if !vui.is_empty() {
            cmd.arg("-x264opts").arg(vui.join(":"));
        }
        Ok(())
    }
}

struct Native {
    tb: Rat,
    pts: Vec<i64>,
    end: i64,
}
fn native(path: &Path, s: &Value, r: &Raster, deadline: Instant) -> Result<Native, String> {
    let tb = clock(s)?;
    let v=json_probe(path,&["-select_streams","v:0","-show_entries",
        "frame=best_effort_timestamp,duration,pkt_duration,width,height,pix_fmt,interlaced_frame,color_range,color_space,color_primaries,color_transfer,chroma_location:frame_side_data=side_data_type"],MAX_CAPTURE,deadline)?;
    let frames = v["frames"]
        .as_array()
        .ok_or("decoded picture list missing")?;
    if frames.is_empty() || frames.len() > MAX_FRAMES {
        return Err(format!(
            "conform needs 1..={MAX_FRAMES} decoded source pictures"
        ));
    }
    let mut pts = Vec::with_capacity(frames.len());
    for f in frames {
        crate::guard::check();
        let t = int(&f["best_effort_timestamp"])
            .ok_or("decoded picture presentation timestamp missing")?;
        if pts.last().is_some_and(|p| t <= *p) {
            return Err("ambiguous non-increasing native picture presentation timestamps".into());
        }
        if f["pix_fmt"] != r.pix_fmt
            || int(&f["width"]) != Some(r.w as i64)
            || int(&f["height"]) != Some(r.h as i64)
            || int(&f["interlaced_frame"]).unwrap_or(0) != 0
        {
            return Err(
                "variable raster, pixel format or interlaced pictures are unsupported".into(),
            );
        }
        for (k, expected) in &r.color {
            if let Some(v) = normalized(&f[k]) {
                if Some(v) != expected.as_deref() {
                    return Err(format!("variable picture color metadata: {k}"));
                }
            }
        }
        for side in f["side_data_list"].as_array().into_iter().flatten() {
            let ty = side["side_data_type"].as_str().unwrap_or("");
            // x264 encoder identification is not image metadata. All other
            // side data (including mastering display, rotation, captions)
            // is rejected rather than silently dropped.
            if !matches!(
                ty,
                "H.26[45] User Data Unregistered SEI message"
                    | "H.264 User Data Unregistered SEI message"
                    | "H.265 User Data Unregistered SEI message"
            ) {
                return Err(format!("unsupported decoded frame side data: {ty}"));
            }
        }
        pts.push(t);
    }
    let origin = pts[0];
    if int(&s["start_pts"]).is_some_and(|p| p != origin) {
        return Err("decoded video origin disagrees with stream start timestamp".into());
    }
    let last = *pts.last().unwrap();
    let f = frames.last().unwrap();
    let duration = pos(&f["duration"]).or_else(|| pos(&f["pkt_duration"]));
    let fe = duration.and_then(|d| last.checked_add(d));
    let se = pos(&s["duration_ts"])
        .and_then(|d| int(&s["start_pts"]).unwrap_or(origin).checked_add(d))
        .filter(|t| *t > last);
    let end = match (fe, se) {
        (Some(a), Some(b)) => a.min(b),
        (Some(a), None) | (None, Some(a)) => a,
        _ => return Err("last picture coverage is unknown".into()),
    };
    let span = end.checked_sub(origin).ok_or("source clock overflow")?;
    if span <= 0 || end <= last || tb.seconds(span) > crate::guard::limits().max_duration_s {
        return Err("source picture extent exceeds supported limits".into());
    }
    Ok(Native { tb, pts, end })
}
#[derive(Debug, Serialize)]
struct Run {
    output_in: usize,
    output_out_exclusive: usize,
    source_ordinal: usize,
}
fn map(source: &Native, rate: Rat) -> Result<(usize, Vec<Run>), String> {
    let origin = source.pts[0];
    let span = source.end - origin;
    let n = ceil_ratio(
        span as i128 * source.tb.num as i128 * rate.num as i128,
        source.tb.den as i128 * rate.den as i128,
    )?;
    if n <= 0 || n as usize > MAX_FRAMES {
        return Err(format!("output conform exceeds {MAX_FRAMES} pictures"));
    }
    let n = n as usize;
    let mut i = 0;
    let mut runs: Vec<Run> = vec![];
    for f in 0..n {
        crate::guard::check();
        let tick = f as i128 * rate.den as i128 * source.tb.den as i128;
        while i + 1 < source.pts.len()
            && (source.pts[i + 1] - origin) as i128 * source.tb.num as i128 * rate.num as i128
                <= tick
        {
            i += 1;
        }
        if let Some(last) = runs.last_mut().filter(|r| r.source_ordinal == i) {
            last.output_out_exclusive = f + 1;
        } else {
            runs.push(Run {
                output_in: f,
                output_out_exclusive: f + 1,
                source_ordinal: i,
            });
        }
    }
    Ok((n, runs))
}
#[derive(Debug)]
struct HashEntry {
    pts: i64,
    dur: i64,
    bytes: i64,
    hash: String,
}
fn ffmpeg(path: &Path) -> Process {
    let mut c = Process::new("ffmpeg");
    c.args([
        "-v",
        "error",
        "-nostdin",
        "-copyts",
        "-noautorotate",
        "-threads",
        "2",
        "-i",
    ])
    .arg(path);
    c
}
fn hashes(path: &Path, pix: &str, deadline: Instant) -> Result<(Rat, Vec<HashEntry>), String> {
    hashes_with_input(ffmpeg(path), pix, deadline)
}
fn hashes_with_input(mut input: Process, pix: &str, deadline: Instant) -> Result<(Rat, Vec<HashEntry>), String> {
    let bytes = capture_bounded(
        input.args([
            "-map",
            "0:v:0",
            "-an",
            "-sn",
            "-dn",
            "-fps_mode",
            "passthrough",
            "-enc_time_base:v",
            "demux",
            "-c:v",
            "rawvideo",
            "-threads:v",
            "1",
            "-pix_fmt",
            &format!("+{pix}"),
            "-f",
            "framehash",
            "-hash",
            "sha256",
            "-",
        ]),
        MAX_CAPTURE,
        deadline,
    )?;
    let text = std::str::from_utf8(&bytes).map_err(|_| "invalid framehash text")?;
    let tb = text
        .lines()
        .find_map(|l| l.strip_prefix("#tb 0: "))
        .ok_or("framehash time base missing")?;
    let tb = Rat::parse(tb.trim())?;
    let mut v = Vec::new();
    for row in text
        .lines()
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
    {
        crate::guard::check();
        let row: Vec<_> = row.split(',').map(str::trim).collect();
        if row.len() != 6
            || row[0] != "0"
            || row[5].len() != 64
            || !row[5].bytes().all(|b| b.is_ascii_hexdigit())
        {
            return Err("malformed picture hash row".into());
        }
        let number = |i: usize| {
            row[i]
                .parse::<i64>()
                .map_err(|_| "invalid framehash integer".to_string())
        };
        v.push(HashEntry {
            pts: number(2)?,
            dur: number(3)?,
            bytes: number(4)?,
            hash: row[5].to_ascii_lowercase(),
        });
        if v.len() > MAX_FRAMES {
            return Err("frame hash count exceeds bound".into());
        }
    }
    Ok((tb, v))
}
/// Exact short RGB16 native MOV picture clock used by host shutter. The
/// caller already verified/staged the immutable original bytes. No generic
/// source probe, proxy, seek, color conversion or FPS conform occurs here.
pub(crate) fn host_rgb16_movie(path:&Path,width:u32,height:u32,num:u32,den:u32,deadline:Instant)->Result<Vec<String>,String>{
    let meta=returned::native_plate_header(path,deadline)?;
    let streams=meta["streams"].as_array().ok_or("native host MOV streams missing")?;
    if streams.len()!=1{return Err("host shutter MOV must have exactly one picture stream, no other tracks".into())}
    let s=&streams[0];
    let allowed_tag=|key:&str,expected:&str|s.get(key).and_then(Value::as_str).is_none_or(|x|x=="unknown"||x==expected);
    if s["codec_type"]!="video"||s["codec_name"]!="png"||s["pix_fmt"]!="rgb48be"||
        int(&s["width"])!=Some(i64::from(width))||int(&s["height"])!=Some(i64::from(height))||
        s["sample_aspect_ratio"]!="1:1"||s["field_order"]!="progressive"||s["color_range"]!="pc"||
        !(s["color_space"]=="gbr"||s["color_space"]=="rgb")||
        !allowed_tag("color_primaries","bt709")||!allowed_tag("color_transfer","linear")||
        s.get("side_data_list").is_some_and(|v|v.as_array().is_none_or(|a|!a.is_empty()))||
        s.get("tags").and_then(|v|v.get("rotate")).is_some()||int(&s["start_pts"])!=Some(0){
        return Err("host shutter requires square-pixel progressive RGB48 PNG MOV, zero PTS, full-range RGB, no contradictory linear Rec709 tags or orientation".into())
    }
    let rate=Rat::new(num.into(),den.into())?;
    for key in ["avg_frame_rate","r_frame_rate"]{
        if Rat::parse(s[key].as_str().ok_or("native MOV frame rate missing")?)?!=rate{
            return Err("host shutter source rate differs from exact project grid".into())
        }
    }
    let tick=Rat::new(den.into(),num.into())?;
    let tb=Rat::parse(s["time_base"].as_str().ok_or("native MOV timebase missing")?)?;
    let duration=int(&s["duration_ts"]).filter(|x|*x>0).ok_or("exact native MOV duration required")?;
    // Require a true integer native frame count; exact cross multiplication
    // avoids rounding a terminal duration to fit an approximate label.
    let count_n=i128::from(duration)*i128::from(tb.num)*i128::from(rate.num);
    let count_d=i128::from(tb.den)*i128::from(rate.den);
    if count_n%count_d!=0{return Err("native MOV terminal tick is not on exact picture grid".into())}
    let count=usize::try_from(count_n/count_d).ok().filter(|n|(1..=4096).contains(n)).ok_or("native host MOV picture count exceeds 4096 bound")?;
    if int(&s["nb_frames"])!=Some(count as i64){return Err("native MOV declared count differs from exact duration".into())}
    let bytes=u64::from(width).checked_mul(u64::from(height)).and_then(|n|n.checked_mul(6)).ok_or("native host MOV raster overflow")?;
    if bytes.checked_mul(count as u64).is_none_or(|n|n>256<<20){
        return Err("host shutter native raw source spool exceeds 256 MiB bound; prepare shorter shot plates".into())
    }
    let mut cmd=returned::native_plate_ffmpeg(path);
    cmd.args(["-frames:v",&(count+1).to_string()]);
    let (actual,rows)=hashes_with_input(cmd,"rgb48be",deadline)?;
    if rows.len()!=count{return Err("native MOV decoded picture count differs from exact declared span".into())}
    for (i,row) in rows.iter().enumerate(){
        if !actual.equal_ticks(row.pts,tick,i as i64)||!actual.equal_ticks(row.dur,tick,1)||row.bytes!=bytes as i64{
            return Err(format!("native host MOV exact decoded ordinal {i} clock/raster mismatch"));
        }
    }
    Ok(rows.into_iter().map(|row|row.hash).collect())
}
pub(crate) fn host_rgb16_decode(path:&Path,count:usize)->Process{
    let mut cmd=returned::native_plate_ffmpeg(path);
    cmd.args(["-map","0:v:0","-an","-sn","-dn","-fps_mode","passthrough","-frames:v",&count.to_string(),
        "-c:v","rawvideo","-threads:v","1","-pix_fmt","+rgb48be","-f","rawvideo","-"]);
    cmd
}
fn verify_input(source: &Native, tb: Rat, h: &[HashEntry]) -> Result<(), String> {
    if h.len() != source.pts.len() {
        return Err("decoded picture count disagrees with source clock".into());
    }
    if h.is_empty() || h[0].bytes <= 0 {
        return Err("no source decoded samples".into());
    }
    for (i, f) in h.iter().enumerate() {
        if !tb.equal_ticks(f.pts, source.tb, source.pts[i]) || f.bytes != h[0].bytes {
            return Err(format!(
                "source decode/hash clock or raster differs at native picture {i}"
            ));
        }
    }
    Ok(())
}
fn verify_output(
    rate: Rat,
    n: usize,
    runs: &[Run],
    input: &[HashEntry],
    tb: Rat,
    output: &[HashEntry],
) -> Result<(), String> {
    if output.len() != n {
        return Err(format!(
            "conform wrote {} pictures; expected {n}",
            output.len()
        ));
    }
    let frame = Rat::new(rate.den, rate.num)?;
    for run in runs {
        let src = &input[run.source_ordinal];
        for i in run.output_in..run.output_out_exclusive {
            crate::guard::check();
            let f = &output[i];
            if !tb.equal_ticks(f.pts, frame, i as i64)
                || !tb.equal_ticks(f.dur, frame, 1)
                || f.bytes != src.bytes
                || f.hash != src.hash
            {
                return Err(format!(
                    "conform verification failed at output frame {i} (expected native picture {})",
                    run.source_ordinal
                ));
            }
        }
    }
    Ok(())
}

struct Audio {
    tb: Rat,
    first: i64,
    rate: i64,
    ch: i64,
    samples: i64,
}
fn audio_clock(path: &Path, s: &Value, deadline: Instant) -> Result<Audio, String> {
    let tb = clock(s)?;
    let rate = pos(&s["sample_rate"])
        .filter(|r| (8_000..=192_000).contains(r))
        .ok_or("unsupported native audio sample rate")?;
    let ch = pos(&s["channels"])
        .filter(|n| matches!(n, 1 | 2))
        .ok_or("only original mono/stereo sound is supported")?;
    if let Some(layout) = normalized(&s["channel_layout"]) {
        if layout != if ch == 1 { "mono" } else { "stereo" } {
            return Err("unsupported audio channel layout".into());
        }
    }
    let v = json_probe(
        path,
        &[
            "-select_streams",
            "a:0",
            "-show_entries",
            "frame=best_effort_timestamp,nb_samples,channels",
        ],
        MAX_CAPTURE,
        deadline,
    )?;
    let frames = v["frames"]
        .as_array()
        .ok_or("decoded audio clock missing")?;
    let first = frames
        .first()
        .and_then(|f| int(&f["best_effort_timestamp"]))
        .ok_or("audio decoded PTS missing")?;
    let mut samples = 0i64;
    for f in frames {
        crate::guard::check();
        let t = int(&f["best_effort_timestamp"]).ok_or("audio decoded PTS missing")?;
        let t = t.checked_sub(first).ok_or("audio timestamp overflow")?;
        let n = pos(&f["nb_samples"]).ok_or("decoded audio sample count missing")?;
        if int(&f["channels"]).is_some_and(|c| c != ch)
            || t as i128 * tb.num as i128 * rate as i128 != samples as i128 * tb.den as i128
        {
            return Err("audio timestamps are not an exact continuous sample clock; choose audio_mode=omit or conform sound separately".into());
        }
        samples = samples
            .checked_add(n)
            .ok_or("audio sample count overflow")?;
    }
    if samples <= 0 {
        return Err("audio stream contains no decoded samples".into());
    }
    Ok(Audio {
        tb,
        first,
        rate,
        ch,
        samples,
    })
}
fn audio_filter(n: i64) -> String {
    format!("asetpts=PTS-STARTPTS,aresample={AUDIO_SR}:async=0:first_pts=0,apad=whole_len={n},atrim=end_sample={n},asetpts=N/SR/TB")
}
fn audio_hash(path: &Path, filter: Option<&str>, deadline: Instant) -> Result<String, String> {
    let mut c = ffmpeg(path);
    c.args(["-map", "0:a:0", "-vn", "-sn", "-dn"]);
    if let Some(f) = filter {
        c.args(["-af", f]);
    }
    c.args(["-c:a", "pcm_f32le", "-f", "hash", "-hash", "sha256", "-"]);
    let bytes = capture_bounded(&mut c, 4096, deadline)?;
    let s = std::str::from_utf8(&bytes)
        .map_err(|_| "invalid PCM hash")?
        .trim()
        .strip_prefix("SHA256=")
        .ok_or("PCM hash missing")?;
    if s.len() != 64 || !s.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("invalid PCM SHA-256".into());
    }
    Ok(s.to_ascii_lowercase())
}

struct Stage(PathBuf);
impl Drop for Stage {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
fn stage(target: &Path) -> Result<Stage, String> {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let parent = target
        .parent()
        .ok_or("conform destination needs a parent directory")?;
    for _ in 0..64 {
        let dir = parent.join(format!(
            ".kimo-conform-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let mut b = std::fs::DirBuilder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            b.mode(0o700);
        }
        match b.create(&dir) {
            Ok(()) => return Ok(Stage(dir)),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e.to_string()),
        }
    }
    Err("could not create private conform stage".into())
}
fn requested_rate(p: &crate::model::Project, a: &Value) -> Result<Rat, String> {
    match (a.get("fps_num"), a.get("fps_den")) {
        (Some(n), Some(d)) => Rat::new(
            n.as_i64().ok_or("fps_num must be integer")?,
            d.as_i64().ok_or("fps_den must be integer")?,
        ),
        (None, None) => {
            let f = p.fps;
            if f == f.round() && f.is_finite() {
                return Rat::new(f as i64, 1);
            }
            let n = [24000i64, 30000, 48000, 60000, 120000]
                .into_iter()
                .find(|n| (f - *n as f64 / 1001.).abs() < 1e-10)
                .ok_or("project fps is not an exact supported rational; supply fps_num/fps_den")?;
            Rat::new(n, 1001)
        }
        _ => Err("supply both fps_num and fps_den".into()),
    }
}
fn run(ss: &mut Session, a: &Value) -> Result<Value, String> {
    let id = str_arg(a, "asset_id")?;
    crate::media_pins::verify_asset(&ss.project,id)?;
    let asset = ss
        .project
        .assets
        .get(id)
        .ok_or("unknown original media asset")?;
    let source = PathBuf::from(ss.project.resolve(&asset.path));
    if crate::render::is_still_path(&asset.path) || asset.path.ends_with(".kimopx") {
        return Err("conform requires timed original video".into());
    }
    let stamp = crate::proxy::stamp(&source)?;
    let source = std::fs::canonicalize(source).map_err(|e| e.to_string())?;
    let raw = Path::new(str_arg(a, "output_dir")?);
    let parent = raw
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let target = std::fs::canonicalize(parent)
        .map_err(|e| format!("conform parent directory: {e}"))?
        .join(
            raw.file_name()
                .ok_or("output_dir needs a new final directory name")?,
        );
    if std::fs::symlink_metadata(&target).is_ok() {
        return Err("output_dir already exists; choose a new directory".into());
    }
    let rate = requested_rate(&ss.project, a)?;
    if !(1. ..=120.).contains(&(rate.num as f64 / rate.den as f64))
        || rate.num > 120_000
        || rate.den > 1001
    {
        return Err(
            "supported output rate: 1..120 fps rational, numerator <=120000 and denominator <=1001"
                .into(),
        );
    }
    let mib = a
        .get("max_output_mib")
        .map(|v| v.as_u64().ok_or("max_output_mib must be integer"))
        .transpose()?
        .unwrap_or(4096);
    if !(16..=32768).contains(&mib) {
        return Err("max_output_mib must be 16..32768".into());
    }
    let max = mib << 20;
    let audio_mode = a
        .get("audio_mode")
        .map(|v| v.as_str().ok_or("audio_mode must be string"))
        .transpose()?
        .unwrap_or("keep");
    if !matches!(audio_mode, "keep" | "omit") {
        return Err("audio_mode must be keep or omit".into());
    }
    let deadline = Instant::now()
        .checked_add(Duration::from_secs(crate::guard::limits().export_timeout_s))
        .ok_or("conform deadline overflow")?;
    let meta = header(&source, deadline)?;
    let video = streams(&meta, "video")?;
    if video.len() != 1 {
        return Err("conform requires exactly one timed video stream".into());
    }
    let raster_in = raster(&video[0])?;
    let native = native(&source, &video[0], &raster_in, deadline)?;
    let (n, runs) = map(&native, rate)?;
    let evidence_budget = native
        .pts
        .len()
        .checked_mul(1024)
        .and_then(|b| n.checked_mul(512).and_then(|v| b.checked_add(v)))
        .ok_or("conform evidence budget overflow")?;
    crate::resource_limits::reserve(evidence_budget)?;

    let (htb, input) = hashes(&source, &raster_in.pix_fmt, deadline)?;
    verify_input(&native, htb, &input)?;
    let audio = streams(&meta, "audio")?;
    let (sound, filter, pcm_hash) = if audio_mode == "keep" && !audio.is_empty() {
        if audio.len() != 1 {
            return Err(
                "multiple audio streams: explicitly omit or conform them separately".into(),
            );
        }
        let ac = audio_clock(&source, &audio[0], deadline)?;
        if !ac.tb.equal_ticks(ac.first, native.tb, native.pts[0]) {
            return Err("audio and picture decoded origins differ; explicitly omit or conform sound separately".into());
        }
        let count = ceil_ratio(
            n as i128 * rate.den as i128 * AUDIO_SR as i128,
            rate.num as i128,
        )?;
        let f = audio_filter(count);
        let h = audio_hash(&source, Some(&f), deadline)?;
        (Some((ac, count)), Some(f), Some(h))
    } else {
        (None, None, None)
    };
    if crate::proxy::stamp(&source)? != stamp {
        return Err("original changed during conform preflight".into());
    }
    let st = stage(&target)?;
    let movie = st.0.join("conformed.mov");
    let manifest = st.0.join("frame-map.json");
    let mut cmd = ffmpeg(&source);
    let pad_seconds = 1; // clone-only padding guards the fps filter's final-frame duration rounding; trim bounds output.
    let vf=format!("setpts=PTS-STARTPTS,tpad=stop_mode=clone:stop_duration={pad_seconds},fps=fps={}:start_time=0:round=up:eof_action=pass,trim=end_frame={n}",rate.text());
    cmd.args([
        "-map",
        "0:v:0",
        "-sn",
        "-dn",
        "-filter_threads",
        "1",
        "-vf",
        &vf,
        "-fps_mode",
        "passthrough",
        "-enc_time_base:v",
        "filter",
        "-c:v",
        "libx264",
        "-preset",
        "medium",
        "-qp",
        "0",
        "-g",
        "1",
        "-bf",
        "0",
        "-threads:v",
        "2",
        "-pix_fmt",
        &format!("+{}", raster_in.pix_fmt),
    ]);
    raster_in.color_args(&mut cmd)?;
    if let Some(f) = &filter {
        cmd.args([
            "-map",
            "0:a:0",
            "-af",
            f,
            "-c:a",
            "pcm_f32le",
            "-ar",
            "48000",
        ]);
    } else {
        cmd.arg("-an");
    }
    // LCM for the movie header avoids a nominal millisecond edit-list clock;
    // actual video/audio media ticks are checked independently below.
    let mut x = rate.num;
    let mut y = AUDIO_SR;
    while y != 0 {
        let r = x % y;
        x = y;
        y = r;
    }
    let movie_scale = rate.num / x * AUDIO_SR;
    if movie_scale > i32::MAX as i64 {
        return Err("MOV movie clock overflows supported timescale".into());
    }
    cmd.args([
        "-map_metadata",
        "-1",
        "-map_chapters",
        "-1",
        "-movflags",
        "+write_colr",
        "-video_track_timescale",
        &rate.num.to_string(),
        "-movie_timescale",
        &movie_scale.to_string(),
        "-fs",
        &max.to_string(),
        "-f",
        "mov",
    ])
    .arg(&movie);
    capture_bounded(&mut cmd, 4096, deadline)?;
    let out_stamp = crate::proxy::stamp(&movie)?;
    if out_stamp.bytes == 0 || out_stamp.bytes > max {
        return Err("conform exceeded configured output file limit".into());
    }
    let out = header(&movie, deadline)?;
    let ov = streams(&out, "video")?;
    if ov.len() != 1 || ov[0]["codec_name"] != "h264" || raster(&ov[0])? != raster_in {
        return Err("conform changed decoded raster, color tags, or video stream structure".into());
    }
    let ot = clock(&ov[0])?;
    if let Some(duration) = pos(&ov[0]["duration_ts"]) {
        if !ot.equal_ticks(duration, Rat::new(rate.den, rate.num)?, n as i64) {
            return Err("MOV picture duration differs from exact output lattice".into());
        }
    } else {
        return Err("MOV duration timestamp missing".into());
    }
    let (otb, oh) = hashes(&movie, &raster_in.pix_fmt, deadline)?;
    verify_output(rate, n, &runs, &input, otb, &oh)?;
    let oa = streams(&out, "audio")?;
    let audio_report = if let Some((ac, count)) = sound {
        if oa.len() != 1 || oa[0]["codec_name"] != "pcm_f32le" {
            return Err("conform output PCM stream missing".into());
        }
        let oc = audio_clock(&movie, &oa[0], deadline)?;
        let hash = audio_hash(&movie, None, deadline)?;
        if oc.first != 0
            || oc.samples != count
            || oc.ch != ac.ch
            || oc.rate != AUDIO_SR
            || Some(&hash) != pcm_hash.as_ref()
        {
            return Err(
                "conform PCM sample count, channel identity or decoded hash mismatch".into(),
            );
        }
        json!({"mode":"keep","channels":ac.ch,"native_rate":ac.rate,"native_decoded_samples":ac.samples,"output_rate":AUDIO_SR,"output_samples":count,"pcm_sha256":hash,
            "contract":"source decoded from common origin, resampled to 48 kHz, silent padding or trim only at picture extent"})
    } else {
        if !oa.is_empty() {
            return Err("unexpected audio in picture-only conform".into());
        }
        json!({"mode":audio_mode,"omitted_audio_streams":audio.len()})
    };
    if crate::proxy::stamp(&source)? != stamp || crate::proxy::stamp(&movie)? != out_stamp {
        return Err("original or staged conform changed during verification".into());
    }
    let sources:Vec<_>=native.pts.iter().enumerate().map(|(i,p)|json!({"source_ordinal":i,"pts":p,"interval_end_pts":native.pts.get(i+1).copied().unwrap_or(native.end),"decoded_sha256":input[i].hash})).collect();
    let source_frames = sources.len();
    let dropped = source_frames - runs.len();
    let repeated = n - runs.len();
    let info = json!({"schema":"kimo.source-conform.1","original_asset_id":id,"original_media":source,"original_stamp":stamp,
        "source_time_base":native.tb,"source_origin_pts":native.pts[0],"source_out_exclusive_pts":native.end,
        "source_timecode_tag":video[0]["tags"]["timecode"],"source_frames":sources,"output_rate":rate,
        "output_frames":n,"output_runs":runs,"dropped_source_frames":dropped,"repeated_output_frames":repeated,
        "picture":raster_in,"audio":audio_report,"output_file":"conformed.mov","output_bytes":out_stamp.bytes,
        "verification":"all output frames matched native decoded SHA-256 and exact rational presentation ticks; audio PCM hash verified when retained",
        "policy":"half-open interval hold; first source picture is output time zero; terminal frame count covers source picture extent; no interpolated frames; no ancillary streams, camera metadata or unregistered SEI carried"});
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&manifest)
        .map_err(|e| e.to_string())?;
    serde_json::to_writer(&mut file, &info).map_err(|e| e.to_string())?;
    file.sync_all().map_err(|e| e.to_string())?;
    drop(file);
    crate::guard::check();
    if crate::proxy::stamp(&source)? != stamp || crate::proxy::stamp(&movie)? != out_stamp {
        return Err("original or staged conform changed before publication".into());
    }
    if std::fs::symlink_metadata(&target).is_ok() {
        return Err("conform destination appeared; refusing to replace it".into());
    }
    std::fs::rename(&st.0, &target)
        .map_err(|e| format!("could not publish verified source conform: {e}"))?;
    Ok(
        json!({"path":target.join("conformed.mov"),"frame_map_path":target.join("frame-map.json"),"source_asset_id":id,
        "source_frames":source_frames,"output_frames":n,"output_rate":rate,"source_out_seconds":native.tb.seconds(native.end-native.pts[0]),
        "output_duration_seconds":n as f64*rate.den as f64/rate.num as f64,"dropped_source_frames":dropped,"repeated_output_frames":repeated,
        "verified_video_frames":n,"bytes":out_stamp.bytes,"audio":audio_report,"project_changed":false,"notes":["new edit-ready MOV; import_media to add it to the project; source and timeline untouched","decoded pixel values and supported color tags verified; no ancillary camera metadata carried"]}),
    )
}
pub fn commands() -> Vec<Command> {
    vec![Command{name:"conform_source_media",mutates:false,
    description:"Create a new lossless all-intra MOV on an exact CFR clock from native source presentation intervals. Verifies every decoded picture hash and rational output timestamp, preserves supported color tags, optionally retains continuous common-origin mono/stereo sound as verified 48 kHz PCM. New output directory contains conformed.mov and frame-map.json; no project mutation or source replacement. Rejects unsupported pixels, metadata and clocks rather than guessing.",
    schema:obj(vec![("asset_id",s("original timed source video asset")),("output_dir",s("new local directory whose parent already exists")),
        ("fps_num",n("exact output rate numerator; omit both for exact project rate")),("fps_den",n("exact rate denominator")),
        ("audio_mode",json!({"type":"string","enum":["keep","omit"],"default":"keep"})),
        ("max_output_mib",json!({"type":"integer","minimum":16,"maximum":32768,"default":4096}))],
        &["asset_id","output_dir"]),run},plate::command(),returned::command(),returned::native_composite::command(),scene_plate::export_command(),scene_plate::return_command()]
}
