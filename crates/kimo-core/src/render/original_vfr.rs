//! Explicit original-native VFR presentation interpretation. The asset owns
//! this policy (every instance, split or duplicate referencing it must use
//! the reviewed native half-open intervals). Never a proxy or guessed FPS
//! conform. All native observations/render reads consume immutable originals.
use super::{
    certified_seek::{self, Snapshot},
    Frames,
};
use crate::{
    model::{Clip, Project, Source, Track},
    proxy::Fingerprint,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    process::Command,
    time::{Duration, Instant},
};

#[path = "original_vfr/creative.rs"]
mod creative;
pub(crate) use creative::has_creative_project;

#[path = "original_vfr/retime.rs"]
mod retime;
pub(crate) use retime::{
    has_retimed_clip, has_retimed_project, refuse_relative_edit, split as exact_retime_split,
};

#[path = "original_vfr/layout.rs"]
mod layout;
use layout::Layout;

#[path = "original_vfr/source_color.rs"]
mod source_color;
pub(crate) use source_color::SourceColor;

#[path = "original_vfr/managed.rs"]
mod managed;

#[path = "original_vfr/aperture.rs"]
mod aperture;
pub(crate) use aperture::Reformat;

#[path = "original_vfr/timewarp.rs"]
mod timewarp;
pub use timewarp::NativeTimewarp;
pub(crate) use timewarp::{configure as configure_timewarp, trim as exact_timewarp_trim};

#[path = "original_vfr/turnover.rs"]
pub(crate) mod turnover;

const MAX_BYTES: u64 = 256 << 20;
const MAX_NATIVE: usize = 4096;
const MAX_PIXELS: u64 = 2_000_000_000;
const MAX_RECORD: i64 = i32::MAX as i64;
const MAX_BINDINGS: usize = 16;
const MAX_WINDOW: usize = 256;
const SOURCE_SECONDS: i128 = 3600;
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Binding {
    pub version: u32,
    pub original_sha256: String,
    pub original_bytes: u64,
    pub width: u32,
    pub height: u32,
    pub source_time_base_num: i64,
    pub source_time_base_den: i64,
    pub presentation_ticks: Vec<i64>,
    pub exclusive_end_tick: i64,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub native_yuv420p_frame_sha256: Vec<String>,
    /// Explicit v2 high-bit layout (the v1 layout is implicit and immutable).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    native_layout: Option<Layout>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    native_10bit_yuv_frame_sha256: Vec<String>,
    /// V3 explicitly reviewed, scene-relative HLG asset signal; older
    /// bindings have implicit, immutable BT709 SDR and identical wire bytes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    source_color: Option<SourceColor>,
    /// W33 editorial aperture; distinct from the measured native color,
    /// original bytes and presentation evidence. Absent legacy wire is exact.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    reformat: Option<Reformat>,
    /// Explicitly registered verified external AAF CFR25 native source only.
    /// Absence is the exact existing legacy VFR wire and admission behavior.
    #[serde(default, skip_serializing_if = "false_value")]
    reviewed_aaf_cfr25: bool,
}
fn false_value(v:&bool)->bool{!*v}
pub(crate) fn has_project(p: &Project) -> bool {
    !p.editorial.original_vfr.is_empty()
}
/// Old readers must refuse v2 native high-bit bindings, including unused assets.
pub(crate) fn has_highbit_project(p: &Project) -> bool {
    p.editorial
        .original_vfr
        .values()
        .any(|b| matches!(b.version, 2 | 3))
}
/// Explicit source scene-HLG binding remains a schema gate while unused.
pub(crate) fn has_hlg_project(p: &Project) -> bool {
    p.editorial.original_vfr.values().any(|b| b.version == 3)
}
/// Reformat remains an old-reader schema gate even if currently unused.
pub(crate) fn has_aperture_project(p: &Project) -> bool {
    p.editorial
        .original_vfr
        .values()
        .any(|b| b.reformat.is_some())
}
pub(crate) fn reviewed_aperture_asset(p: &Project, asset: &str) -> Option<Reformat> {
    p.editorial.original_vfr.get(asset).and_then(|b| b.reformat)
}
/// Old readers must not ignore clip-local exact native source maps, even in
/// unused canonical/frozen definitions. Such nesting is also refused.
pub(crate) fn has_timewarp_project(p: &Project) -> bool {
    timewarp::tracks_have(&p.tracks)
        || p.editorial
            .sequences
            .values()
            .any(|s| timewarp::tracks_have(&s.tracks))
        || p.editorial
            .multicams
            .values()
            .any(|m| m.angles.iter().any(timewarp::contains))
        || p.editorial
            .sequence_versions
            .values()
            .flat_map(|v| v.values())
            .any(|rev| {
                rev.sources
                    .values()
                    .any(|s| timewarp::tracks_have(&s.tracks))
            })
}
/// Public-to-color-inspection evidence, never inferred from a media name.
pub(crate) fn reviewed_hlg_asset(p: &Project, asset: &str) -> bool {
    p.editorial
        .original_vfr
        .get(asset)
        .is_some_and(|b| b.version == 3 && b.source_color == Some(SourceColor::Bt2020HlgScene))
}
/// Managed native VFR requires the W28 project-schema gate even if the
/// enrolled asset is temporarily unused. Old readers must not reinterpret it.
pub(crate) fn has_managed_project(p: &Project) -> bool {
    has_project(p) && p.color_pipeline.enabled
}

#[derive(Clone, Copy, Debug)]
pub(super) enum DecodeProfile {
    Unmanaged,
    Managed { working_gamut: usize },
}
impl DecodeProfile {
    pub(super) fn cache_tag(self) -> &'static str {
        match self {
            Self::Unmanaged => "original_vfr_color_rgba8_v1",
            Self::Managed { working_gamut: 0 } => "original_vfr_bt709_signed_lanczos3_rec709_v1",
            Self::Managed { working_gamut: 3 } => "original_vfr_bt709_signed_lanczos3_acescg_v1",
            // The constructor admits no other working gamut.
            Self::Managed { .. } => unreachable!("unadmitted native VFR working gamut"),
        }
    }
    pub(super) fn cache_bytes_per_pixel(self) -> usize {
        match self {
            Self::Unmanaged => 4,
            // Count the possible derivative 8-bit quantized cache too, as
            // ordinary managed decode-cache accounting does.
            Self::Managed { .. } => 20,
        }
    }
    fn is_managed(self) -> bool {
        matches!(self, Self::Managed { .. })
    }
    fn matches_frames(self, f: &Frames) -> bool {
        match self {
            Self::Unmanaged => !f.working_linear && f.linear_buf.is_none(),
            Self::Managed { .. } => f.working_linear && f.linear_buf.is_some() && f.buf.is_empty(),
        }
    }
}
pub(super) fn decode_profile(p: &Project) -> Result<DecodeProfile, String> {
    let q = &p.color_pipeline;
    if !q.enabled {
        return Ok(DecodeProfile::Unmanaged);
    }
    q.validate()?;
    if !p.v10()
        || !q.linear_resample
        || q.input_gamut != 0
        || q.input_transfer != 8
        || ![0, 3].contains(&q.working_gamut)
        || q.output_gamut != 0
        || q.output_transfer != 1
        || q.tone_map
        || q.gamut_compress
        || q.mastering.is_some()
        || q.is_reference_display_master()
        || p.ocio_view_delivery.is_some()
        || p.display_finish.is_some()
        || p.frame_blend_conform
        || p.hdr_tonemap
        || p.color_tag_sanity
        || p.comp3d.as_ref().is_some_and(|v| v.enabled)
    {
        return Err("managed original-native VFR requires current-quality explicit native linear resample, BT709 input gamut=0/transfer=8, working Rec709(0) or ACEScg(3), SDR sRGB delivery declaration, no implicit retag/interpolation/tone mapping/OCIO/reference display".into());
    }
    Ok(DecodeProfile::Managed {
        working_gamut: q.working_gamut,
    })
}
fn good_hash(v: &str) -> bool {
    v.len() == 64
        && v.bytes()
            .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
}
fn int(v: &Value) -> Option<i64> {
    v.as_i64().or_else(|| v.as_str()?.parse().ok())
}
fn ratio(v: &Value) -> Result<(i64, i64), String> {
    let (n, d) = v
        .as_str()
        .and_then(|s| s.split_once('/'))
        .ok_or("missing native VFR timebase")?;
    let n = n.parse::<i64>().map_err(|_| "invalid VFR timebase")?;
    let d = d.parse::<i64>().map_err(|_| "invalid VFR timebase")?;
    if !(1..=i64::from(i32::MAX)).contains(&n) || !(1..=1_000_000_000).contains(&d) {
        return Err("unsupported native VFR timebase".into());
    }
    Ok((n, d))
}
impl Binding {
    fn layout(&self) -> Result<Layout, String> {
        match (self.version, self.native_layout, self.source_color) {
            (1, None, None) if self.native_10bit_yuv_frame_sha256.is_empty() => Ok(Layout::Yuv420p),
            (2, Some(layout), None) | (3, Some(layout), Some(SourceColor::Bt2020HlgScene))
                if layout.highbit() && self.native_yuv420p_frame_sha256.is_empty() =>
            {
                Ok(layout)
            }
            _ => Err("original VFR binding version/layout/native hash inventories conflict".into()),
        }
    }
    fn color(&self) -> Result<SourceColor, String> {
        self.layout()?;
        Ok(self.source_color.unwrap_or(SourceColor::Bt709Sdr))
    }
    fn hashes(&self) -> &[String] {
        if self.version == 1 {
            &self.native_yuv420p_frame_sha256
        } else {
            &self.native_10bit_yuv_frame_sha256
        }
    }
    fn validate(&self) -> Result<(), String> {
        let n = i128::from(self.source_time_base_num);
        let d = i128::from(self.source_time_base_den);
        let count = self.presentation_ticks.len();
        self.layout()?;
        if let Some(spec) = self.reformat {
            spec.validate(self.width, self.height)?;
        }
        if !good_hash(&self.original_sha256)
            || self.original_bytes == 0
            || self.original_bytes > MAX_BYTES
            || self.width == 0
            || self.height == 0
            || self.width > 4096
            || self.height > 4096
            || self.width % 2 != 0
            || self.height % 2 != 0
            || u64::from(self.width)
                .checked_mul(u64::from(self.height))
                .and_then(|v| v.checked_mul(count as u64))
                .is_none_or(|v| v > MAX_PIXELS)
            || !(1..=i128::from(i32::MAX)).contains(&n)
            || !(1..=1_000_000_000).contains(&d)
            || !(3..=MAX_NATIVE).contains(&count)
            || self.hashes().len() != count
            || self.hashes().iter().any(|h| !good_hash(h))
            || self.presentation_ticks.first() != Some(&0)
            || self.exclusive_end_tick
                <= *self
                    .presentation_ticks
                    .last()
                    .ok_or("missing VFR source PTS")?
            || i128::from(self.exclusive_end_tick) * n > SOURCE_SECONDS * d
        {
            return Err("malformed original-native VFR source evidence".into());
        }
        let mut lo = i128::MAX;
        let mut hi = 0;
        for w in self.presentation_ticks.windows(2) {
            let gap = i128::from(w[1]) - i128::from(w[0]);
            if gap <= 0 || gap * n > d {
                return Err(
                    "native VFR original presentation interval outside bounded half-open profile"
                        .into(),
                );
            }
            lo = lo.min(gap);
            hi = hi.max(gap);
        }
        if self.reviewed_aaf_cfr25 {
            // An explicitly registered foreign AAF can only admit this
            // whole native exact CFR lattice. Never accept a regular source
            // in the ordinary VFR enrollment path.
            if self.version!=2||self.layout()?!=Layout::Yuv422p10le||self.source_color.is_some()||self.reformat.is_some()
                || self.presentation_ticks.iter().enumerate().any(|(i,t)| i128::from(*t)*n*25 != i as i128*d)
                || i128::from(self.exclusive_end_tick)*n*25 != count as i128*d {
                return Err("reviewed AAF native CFR25 requires exact complete BT709 high10 4:2:2 presentation lattice".into())
            }
        } else if hi - lo <= 1
            || (i128::from(self.exclusive_end_tick)
                - i128::from(*self.presentation_ticks.last().unwrap()))
                * n
                > d
        {
            return Err(
                "native original requires genuinely irregular PTS and bounded final interval"
                    .into(),
            );
        }
        Ok(())
    }
    fn digest(&self) -> Result<String, String> {
        Ok(crate::deps::sha256_hex(
            &serde_json::to_vec(self).map_err(|e| e.to_string())?,
        ))
    }
    fn matches(&self, fp: &Fingerprint) -> Result<(), String> {
        if fp.sha256 != self.original_sha256 || fp.stamp.bytes != self.original_bytes {
            return Err("reviewed original-native VFR source content identity changed; no legacy/proxy fallback".into());
        }
        Ok(())
    }
}
fn deadline() -> Result<Instant, String> {
    Instant::now()
        .checked_add(Duration::from_secs(
            90.min(crate::guard::limits().export_timeout_s),
        ))
        .ok_or("VFR original proof deadline overflow".into())
}
fn remaining(d: Instant) -> Result<Duration, String> {
    let x = d.saturating_duration_since(Instant::now());
    if x.is_zero() {
        Err("VFR original proof deadline exceeded".into())
    } else {
        Ok(x)
    }
}
fn probe(path: &Path, args: &[&str], cap: usize, d: Instant) -> Result<Value, String> {
    let cap = cap.min(16 << 20);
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
    let data = crate::color::process::capture_strict(&mut cmd, cap, remaining(d)?)?;
    serde_json::from_slice(&data).map_err(|e| e.to_string())
}
fn absolute_source(p: &Project, id: &str) -> Result<PathBuf, String> {
    let a = p
        .assets
        .get(id)
        .ok_or("missing bound original-native VFR asset")?;
    let path = PathBuf::from(p.resolve(&a.path));
    let path = if path.is_absolute() {
        path
    } else {
        std::env::current_dir()
            .map_err(|e| e.to_string())?
            .join(path)
    };
    if !path.is_absolute()
        || !path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("mov") || e.eq_ignore_ascii_case("mp4"))
    {
        return Err("native original VFR requires local regular MOV/MP4 media".into());
    }
    Ok(path)
}
fn ffmpeg(path: &Path) -> Command {
    let mut cmd = Command::new("ffmpeg");
    cmd.args([
        "-v",
        "error",
        "-xerror",
        "-err_detect",
        "explode",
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
    .arg(path);
    cmd
}
fn strict_interpretation(v: &Value, w: u32, h: u32, layout: Layout, color: SourceColor) -> bool {
    let (matrix, primaries, transfer) = color.tags();
    int(&v["width"]) == Some(i64::from(w))
        && int(&v["height"]) == Some(i64::from(h))
        && v["pix_fmt"] == layout.name()
        && v["sample_aspect_ratio"] == "1:1"
        && v["color_range"] == "tv"
        && v["color_space"] == matrix
        && v["color_primaries"] == primaries
        && v["color_transfer"] == transfer
        && v["chroma_location"] == "left"
}
// FFmpeg best-effort timestamps may be reconstructed when a malformed source
// lacks actual presentation times. This profile admits only explicit native
// frame PTS with identical decoded presentation coordinates.
fn explicit_native_pts(frame: &Value) -> Result<i64, String> {
    let pts = int(&frame["pts"]).ok_or("missing explicit native original VFR PTS")?;
    if int(&frame["best_effort_timestamp"]) != Some(pts) {
        return Err(
            "explicit native original VFR PTS differs from best-effort decoded presentation time"
                .into(),
        );
    }
    Ok(pts)
}
/// Measure the actual source PTS and every decoded native YUV word from the
/// private content-bound original. No previously stored proxy map is used.
fn observe(snapshot: &Snapshot, d: Instant, color: SourceColor, reviewed_aaf_cfr25:bool) -> Result<Binding, String> {
    snapshot.verify_snapshot(d)?;
    let hdr = probe(
        snapshot.member(),
        &["-show_streams", "-show_format", "-show_chapters"],
        1 << 20,
        d,
    )?;
    let v = hdr["streams"]
        .as_array()
        .filter(|s| s.len() == 1)
        .and_then(|s| s.first())
        .ok_or("native VFR conform initially admits one silent original picture stream")?;
    let w = int(&v["width"])
        .and_then(|x| u32::try_from(x).ok())
        .filter(|x| *x > 0 && *x <= 4096 && *x % 2 == 0)
        .ok_or("invalid original VFR width")?;
    let h = int(&v["height"])
        .and_then(|x| u32::try_from(x).ok())
        .filter(|x| *x > 0 && *x <= 4096 && *x % 2 == 0)
        .ok_or("invalid original VFR height")?;
    let layout = Layout::parse(v["pix_fmt"].as_str().unwrap_or(""))?;
    if color.hlg() && !layout.highbit() {
        return Err(
            "explicit native BT2020 scene HLG requires 10-bit planar 4:2:0 or 4:2:2".into(),
        );
    }
    if layout.highbit()
        && v.get("bits_per_raw_sample")
            .is_some_and(|v| !v.is_null() && v.as_str() != Some("N/A") && int(v) != Some(10))
    {
        return Err("native 10-bit layout conflicts with declared raw sample depth".into());
    }
    if v["codec_type"] != "video"
        || v["field_order"] != "progressive"
        || !strict_interpretation(v, w, h, layout, color)
        || int(&v["start_pts"]) != Some(0)
        || hdr["format"]["start_time"]
            .as_str()
            .and_then(|v| v.parse::<f64>().ok())
            != Some(0.)
        || hdr["chapters"].as_array().is_none_or(|x| !x.is_empty())
        || int(&v["disposition"]["attached_pic"]).unwrap_or(0) != 0
        || v["tags"].get("rotate").is_some()
        || v["side_data_list"]
            .as_array()
            .is_some_and(|x| !x.is_empty())
    {
        return Err(if color.hlg(){
            "explicit native scene HLG requires zero-origin progressive square-pixel limited-range left-sited BT2020nc matrix, BT2020 primaries, arib-std-b67 transfer; no display transforms or mastering metadata"
        }else{
            "native original VFR requires zero-origin progressive square-pixel explicitly limited-range left-sited tagged BT.709 silent SDR without display transforms"
        }.into());
    }
    let count = int(&v["nb_frames"])
        .and_then(|n| usize::try_from(n).ok())
        .filter(|n| (3..=MAX_NATIVE).contains(n))
        .ok_or("missing or overbound complete original VFR native frame count")?;
    if u64::from(w) * u64::from(h) * count as u64 > MAX_PIXELS {
        return Err("native VFR original decoded pixel work exceeds evidence bounds".into());
    }
    let (tn, td) = ratio(&v["time_base"])?;
    let frames=probe(snapshot.member(),&["-select_streams","v:0","-show_frames","-show_entries","frame=pts,best_effort_timestamp,duration,pkt_duration,width,height,pix_fmt,sample_aspect_ratio,interlaced_frame,repeat_pict,color_range,color_space,color_primaries,color_transfer,chroma_location:frame_side_data=side_data_type"],count*768+4096,d)?;
    let rows = frames["frames"]
        .as_array()
        .filter(|f| f.len() == count)
        .ok_or("incomplete original VFR native PTS inventory")?;
    let mut ticks = Vec::with_capacity(count);
    let mut prior_duration = None;
    for (i, f) in rows.iter().enumerate() {
        crate::guard::check();
        if !strict_interpretation(f, w, h, layout, color)
            || int(&f["interlaced_frame"]) != Some(0)
            || int(&f["repeat_pict"]) != Some(0)
            || f["side_data_list"].as_array().is_some_and(|r| {
                r.iter()
                    .any(|x| x["side_data_type"] != "H.26[45] User Data Unregistered SEI message")
            })
        {
            return Err(format!(
                "unsupported native original VFR per-picture interpretation at ordinal {i}"
            ));
        }
        let pts = explicit_native_pts(f)?;
        let dur = int(&f["duration"]).or_else(|| int(&f["pkt_duration"]));
        if pts < 0 || (i == 0 && pts != 0) || dur.is_some_and(|n| n <= 0) {
            return Err("invalid native original presentation origin or duration".into());
        }
        if let Some(last) = ticks.last() {
            let gap = pts
                .checked_sub(*last)
                .filter(|n| *n > 0)
                .ok_or("overlapping original native VFR PTS")?;
            if prior_duration.is_some_and(|x| x > gap) {
                return Err("original native decoded duration overlaps next PTS".into());
            }
        }
        ticks.push(pts);
        prior_duration = dur;
    }
    let declared = int(&v["duration_ts"]);
    let last = ticks.last().copied().ok_or("missing last VFR PTS")?;
    let tail = prior_duration
        .map(|n| last.checked_add(n).ok_or("VFR source out overflow"))
        .transpose()?;
    if declared.zip(tail).is_some_and(|(a, b)| a != b) {
        return Err("native VFR source exclusive extent contradicts last frame duration".into());
    }
    let end = declared
        .or(tail)
        .ok_or("original native VFR exclusive extent unknown")?;
    let mut cmd = ffmpeg(snapshot.member());
    cmd.args([
        "-map",
        "0:v:0",
        "-an",
        "-sn",
        "-dn",
        "-c:v",
        "rawvideo",
        "-pix_fmt",
        layout.ffmpeg_exact(),
        "-threads:v",
        "1",
        "-enc_time_base",
        &format!("{tn}:{td}"),
        "-fps_mode",
        "passthrough",
        "-f",
        "framehash",
        "-hash",
        "sha256",
        "-",
    ]);
    let data = crate::color::process::capture_strict(
        &mut cmd,
        count.saturating_mul(192) + 4096,
        remaining(d)?,
    )?;
    let hashes = read_hashes(&data, (tn, td), w, h, &ticks, layout)?;
    let fp = snapshot.original_fingerprint();
    let (legacy_hashes, highbit_hashes) = if layout.highbit() {
        (Vec::new(), hashes)
    } else {
        (hashes, Vec::new())
    };
    let binding = Binding {
        version: if color.hlg() {
            3
        } else if layout.highbit() {
            2
        } else {
            1
        },
        original_sha256: fp.sha256.clone(),
        original_bytes: fp.stamp.bytes,
        width: w,
        height: h,
        source_time_base_num: tn,
        source_time_base_den: td,
        presentation_ticks: ticks,
        exclusive_end_tick: end,
        native_yuv420p_frame_sha256: legacy_hashes,
        native_layout: layout.highbit().then_some(layout),
        native_10bit_yuv_frame_sha256: highbit_hashes,
        source_color: color.hlg().then_some(color),
        reformat: None,
        reviewed_aaf_cfr25,
    };
    binding.validate()?;
    snapshot.verify_snapshot(d)?;
    Ok(binding)
}
fn read_hashes(
    data: &[u8],
    tb: (i64, i64),
    w: u32,
    h: u32,
    ticks: &[i64],
    layout: Layout,
) -> Result<Vec<String>, String> {
    let text = std::str::from_utf8(data).map_err(|_| "invalid native VFR framehash encoding")?;
    let expected = [
        format!("#tb 0: {}/{}", tb.0, tb.1),
        format!("#dimensions 0: {w}x{h}"),
        "#sar 0: 1/1".into(),
        "#hash: SHA256".into(),
        "#codec_id 0: rawvideo".into(),
        "#media_type 0: video".into(),
    ];
    if expected
        .iter()
        .any(|e| !text.lines().any(|l| l.trim() == e))
    {
        return Err("native VFR framehash metadata differs".into());
    }
    let bytes = layout.frame_bytes(w as usize, h as usize)? as u64;
    let mut out = Vec::with_capacity(ticks.len());
    for row in text
        .lines()
        .filter(|l| !l.starts_with('#') && !l.trim().is_empty())
    {
        crate::guard::check();
        let v: Vec<_> = row.split(',').map(str::trim).collect();
        let i = out.len();
        if v.len() != 6
            || i >= ticks.len()
            || v[0] != "0"
            || v[1].parse::<i64>().ok() != Some(ticks[i])
            || v[2].parse::<i64>().ok() != Some(ticks[i])
            || v[3].parse::<i64>().ok().is_none_or(|n| n <= 0)
            || v[4].parse::<u64>().ok() != Some(bytes)
            || !good_hash(v[5])
        {
            return Err(format!(
                "original decoded native frame PTS/bytes/hash differs at ordinal {i}"
            ));
        }
        out.push(v[5].to_owned());
    }
    if out.len() != ticks.len() {
        return Err("incomplete original decoded VFR frame hashes".into());
    }
    Ok(out)
}

pub(crate) fn has_binding(p: &Project, asset: &str) -> bool {
    p.editorial.original_vfr.contains_key(asset)
}
fn gcd(mut a: i128, mut b: i128) -> i128 {
    while b != 0 {
        (a, b) = (b, a % b);
    }
    a
}
// Positive, sufficiently coarse joint lattice. The nearest integer is a
// candidate ONLY; demand the canonical binary64 representation (up to two
// ordinary arithmetic ULPs) and enough spacing to distinguish neighbors.
fn authored(seconds: f64, num: i128, den: i128, max: i128, label: &str) -> Result<i128, String> {
    let x = seconds * den as f64 / num as f64;
    let r = x.round();
    if !seconds.is_finite()
        || seconds < 0.
        || !x.is_finite()
        || r < 0.
        || r > max.min(1i128 << 50) as f64
    {
        return Err(format!(
            "{label} outside exact original VFR authored clock bound"
        ));
    }
    let k = r as i128;
    let f = |i: i128| i as f64 * num as f64 / den as f64;
    let canonical = f(k);
    if (k == 0 && seconds != 0.)
        || seconds.to_bits().abs_diff(canonical.to_bits()) > 2
        || f(k + 1).to_bits().abs_diff(canonical.to_bits()) <= 4
    {
        return Err(format!(
            "{label} must lie on the exact authored original VFR clock lattice"
        ));
    }
    Ok(k)
}
#[derive(Clone, Debug)]
pub(super) struct Clock {
    pub(super) begin: i64,
    pub(super) len: usize,
    base: i128,
    step: i128,
    den: i128,
    timewarp: Option<NativeTimewarp>,
    timewarp_digest: Option<String>,
}
impl Clock {
    pub(super) fn ordinal(&self, b: &Binding, local: usize) -> Result<usize, String> {
        if local >= self.len {
            return Err("original VFR record index outside authored half-open clip".into());
        }
        let tick = if let Some(map) = &self.timewarp {
            map.tick(local, b.exclusive_end_tick)?
        } else {
            let at = self.base + (local as i128) * self.step;
            i64::try_from(at / self.den).map_err(|_| "original VFR exact source tick overflow")?
        };
        if tick < 0 || tick >= b.exclusive_end_tick {
            return Err("original VFR exact source tick outside native interval".into());
        }
        let i = b.presentation_ticks.partition_point(|x| *x <= tick);
        i.checked_sub(1)
            .ok_or("original VFR native interval missing".into())
    }
}
fn plan(p: &Project, c: &Clip, b: &Binding) -> Result<Clock, String> {
    decode_profile(p)?;
    if p.ocio_view_delivery.is_some()
        || p.display_finish.is_some()
        || p.frame_blend_conform
        || p.hdr_tonemap
        || p.color_tag_sanity
        || p.comp3d.as_ref().is_some_and(|v| v.enabled)
        || (b.reformat.is_none() && (p.width != b.width || p.height != b.height))
    {
        return Err("explicit original-native VFR requires native-size tagged SDR source on an admitted unmanaged or explicit scene-linear record project without interpolation or display transforms".into());
    }
    if b.reformat.is_some() {
        if p.auto_motion_blur != 0.
            || c.props
                .get("fit")
                .is_some_and(|v| v.base != 0. || !v.keys.is_empty() || !v.expr.is_empty())
        {
            return Err("native aperture requires project auto_motion_blur=0 and no generic clip fit; use the explicit reviewed aperture".into());
        }
    }
    let mut view = creative::admission_view(p, c)?;
    if c.native_vfr_timewarp.is_some() {
        if !has_managed_project(p)
            || p.auto_motion_blur != 0.
            || c.speed != 1.
            || c.in_point.to_bits() != 0f64.to_bits()
            || crate::av_link::is_member(p, &c.id)
            || p.occluders.contains_key(&c.id)
        {
            return Err("reviewed native timewarp requires neutral legacy clock, managed scene-linear project, auto_motion_blur=0, and no A/V link or occluder".into());
        }
        // Validate every ordinary picture control exactly as before after
        // neutralizing only the explicitly admitted native timewarp field.
        view.to_mut().native_vfr_timewarp = None;
    }
    let (speed_num, speed_den) = if c.speed == 1. {
        (1, 1)
    } else if has_managed_project(p) {
        let ratio = retime::rate(c.speed)?;
        // Verify the rest of the strict plain/creative picture contract
        // unchanged, with only this reviewed constant rate neutralized.
        if p.occluders.contains_key(&c.id) {
            return Err("verified rational VFR cannot consume an occluder source".into());
        }
        view.to_mut().speed = 1.;
        ratio
    } else {
        return Err(
            "original-native VFR requires plain forward unity-speed unmanaged picture clip".into(),
        );
    };
    if crate::ext::reel_edl::unsupported_picture(p, &view)
        || crate::reframe::active(c)
        || c.reverse_picture.is_some()
        || !c.speed_blend.is_off()
        || crate::ext::export_fast::clip_simple(
            &serde_json::to_value(view.as_ref()).map_err(|e| e.to_string())?,
        )
        .is_none()
    {
        return Err("original-native VFR requires plain forward unity-speed picture clip; clear conform before transforms/retimes/effects".into());
    }
    let rate = crate::ext::reel_edl::exact_rate(p.fps)?;
    if p.fps != rate.num as f64 / rate.den as f64 {
        return Err("original-native VFR record rate must be exact".into());
    }
    let begin = authored(
        c.start,
        rate.den as i128,
        rate.num as i128,
        MAX_RECORD as i128,
        "record start",
    )?;
    let len = authored(
        c.duration,
        rate.den as i128,
        rate.num as i128,
        MAX_RECORD as i128,
        "record duration",
    )?;
    if len <= 0
        || begin
            .checked_add(len)
            .is_none_or(|n| n > MAX_RECORD as i128)
    {
        return Err("original-native VFR record extent invalid".into());
    }
    if (c.speed != 1. || c.native_vfr_timewarp.is_some()) && begin + len > retime::MAX_RETIME_RECORD
    {
        return Err("verified rational VFR retime exceeds the million-frame record bound".into());
    }
    if let Some(map) = &c.native_vfr_timewarp {
        let Source::Media { asset } = &c.source else {
            return Err("native timewarp requires original media picture".into());
        };
        map.validate(b, asset, rate.num, rate.den)?;
        if i128::from(map.window_count) != len {
            return Err("native timewarp retained record window conflicts with clip duration; use exact split or absolute trim".into());
        }
        return Ok(Clock {
            begin: begin as i64,
            len: len as usize,
            base: 0,
            step: 0,
            den: 1,
            timewarp: Some(map.clone()),
            timewarp_digest: Some(map.digest()?),
        });
    }
    // Sum of native tick lattice and record-frame lattice, not a rounded
    // source tick. A split at an exact record frame can produce a rational
    // fractional native tick while preserving the original source clock.
    let den = i128::from(b.source_time_base_num) * i128::from(rate.num) * speed_den;
    let step = i128::from(b.source_time_base_den) * i128::from(rate.den) * speed_num;
    let g = gcd(den, step);
    let joint_den = i128::from(b.source_time_base_den) * i128::from(rate.num) * speed_den;
    let source = authored(c.in_point, g, joint_den, 1i128 << 50, "source in")?;
    let base = source
        .checked_mul(g)
        .ok_or("source in coordinate overflow")?;
    let out = base + len * step;
    if out > i128::from(b.exclusive_end_tick) * den {
        return Err(
            "original-native VFR authored source out exceeds exclusive native extent".into(),
        );
    }
    Ok(Clock {
        begin: begin as i64,
        len: len as usize,
        base,
        step,
        den,
        timewarp: None,
        timewarp_digest: None,
    })
}
fn nested_has(p: &Project, tracks: &[Track]) -> bool {
    tracks
        .iter()
        .flat_map(|t| t.clips.iter())
        .any(|c| clip_has_nested(p, c))
}
fn clip_has_nested(p: &Project, c: &Clip) -> bool {
    if c.native_vfr_timewarp.is_some() {
        return true;
    }
    match &c.source {
        Source::Media { asset } => has_binding(p, asset),
        Source::Precomp { tracks, .. } => nested_has(p, tracks),
        _ => false,
    }
}
pub(crate) fn validate_project(p: &Project) -> Result<(), String> {
    if !has_project(p) {
        if has_timewarp_project(p) {
            return Err("native timewarp requires reviewed original-native VFR binding; no implicit fallback".into());
        }
        return Ok(());
    }
    let profile = decode_profile(p)?;
    if has_highbit_project(p) && !profile.is_managed() {
        return Err("native 10-bit VFR requires an explicit managed scene-linear project; no unsigned fallback".into());
    }
    if has_timewarp_project(p) && (!profile.is_managed() || p.auto_motion_blur != 0.) {
        return Err(
            "native timewarp requires managed scene-linear project and auto_motion_blur=0".into(),
        );
    }
    if has_aperture_project(p) && (!profile.is_managed() || p.auto_motion_blur != 0.) {
        return Err("native aperture reformat requires an explicit managed scene-linear project and auto_motion_blur=0; no unsigned fallback".into());
    }
    creative::validate_consumers(p)?;
    if p.editorial.original_vfr.len() > MAX_BINDINGS {
        return Err("too many original-native VFR source bindings".into());
    }
    crate::media_pins::validate(p)?;
    for (id, b) in &p.editorial.original_vfr {
        b.validate()?;
        if b.reviewed_aaf_cfr25 && !crate::ext::aaf_tools::verified_external_edit::is_picture_member(p,id) {
            return Err("reviewed AAF native CFR25 flag requires the explicit foreign AAF source registry".into());
        }
        if let Some(spec) = b.reformat {
            if spec.canvas != [p.width, p.height] {
                return Err("reviewed native aperture canvas conflicts with the record raster; explicitly clear/review before changing dimensions".into());
            }
        }
        let a = p
            .assets
            .get(id)
            .ok_or("bound original-native VFR asset missing")?;
        let pin = p
            .editorial
            .pinned_media
            .get(id)
            .ok_or("original-native VFR requires its reviewed full original media pin")?;
        if a.id != *id
            || a.width != b.width
            || a.height != b.height
            || pin.sha256 != b.original_sha256
            || pin.bytes != b.original_bytes
            || !matches!(pin.extension.as_str(), "mp4" | "mov")
        {
            return Err(
                "original-native VFR evidence conflicts with asset/pinned source identity".into(),
            );
        }
    }
    if p.editorial
        .sequences
        .values()
        .any(|s| nested_has(p, &s.tracks))
        || p.editorial
            .multicams
            .values()
            .any(|m| m.angles.iter().any(|c| clip_has_nested(p, c)))
        || p.editorial
            .sequence_versions
            .values()
            .flat_map(|v| v.values())
            .any(|rev| {
                rev.sources
                    .values()
                    .any(|s| timewarp::tracks_have(&s.tracks))
            })
    {
        return Err("original-native VFR conform does not support nested/shared sequence or unflattened multicam use".into());
    }
    for tr in &p.tracks {
        for c in &tr.clips {
            if c.native_vfr_timewarp.is_some()
                && !matches!(&c.source,Source::Media{asset} if has_binding(p,asset))
            {
                return Err("native timewarp requires its reviewed original-native media binding; no replacement/fallback".into());
            }
            match &c.source {
                Source::Media { asset } => {
                    if let Some(b) = p.editorial.original_vfr.get(asset) {
                        if p.editorial.multicams.values().any(|m| {
                            m.track_id == tr.id || m.generated_ids.values().any(|id| id == &c.id)
                        }) {
                            return Err(
                                "original-native VFR refuses unflattened multicam track".into()
                            );
                        }
                        plan(p, c, b)?;
                    }
                }
                Source::Precomp { tracks, .. } => {
                    if nested_has(p, tracks) {
                        return Err("original-native VFR refuses nested clip consumption".into());
                    }
                }
                _ => {}
            }
        }
    }
    Ok(())
}
fn current(p: &Project, id: &str, b: &Binding) -> Result<(PathBuf, Fingerprint), String> {
    let path = absolute_source(p, id)?;
    let fp = certified_seek::fresh_chunk_fingerprint(&path, MAX_BYTES, deadline()?)?;
    b.matches(&fp)?;
    crate::media_pins::verify_fingerprint(p, id, &fp)?;
    Ok((path, fp))
}
pub(crate) fn verify_used(p: &Project) -> Result<(), String> {
    crate::ext::verified_dpx::verify_used(p)?;
    crate::ext::verified_dng::verify_used(p)?;
    crate::ext::verified_op1a_source::verify_used(p)?;
    crate::ext::aaf_tools::verified_external_edit::verify_used(p)?;
    if !has_project(p) && !has_timewarp_project(p) {
        return Ok(());
    }
    validate_project(p)?;
    let ids: std::collections::BTreeSet<&str> = p
        .tracks
        .iter()
        .flat_map(|t| t.clips.iter())
        .filter_map(|c| match &c.source {
            Source::Media { asset } if has_binding(p, asset) => Some(asset.as_str()),
            _ => None,
        })
        .collect();
    for id in ids {
        current(p, id, &p.editorial.original_vfr[id])?;
    }
    Ok(())
}
fn same_fp(a: &Fingerprint, b: &Fingerprint) -> bool {
    a.sha256 == b.sha256 && a.stamp == b.stamp
}
/// A bounded cache may store only immutable full-map evidence, not a stale
/// pathname authorization. Every prepare (including warm hits) freshly
/// checks actual original bytes. Re-observe native PTS and ALL frame hashes
/// when the actual cache has never proved this precise source map.
pub(super) fn prepare_identity(
    p: &Project,
    id: &str,
    b: &Binding,
    proofs: &mut BTreeMap<String, String>,
) -> Result<(PathBuf, Fingerprint, String), String> {
    let (path, fp) = current(p, id, b)?;
    let key = b.digest()?;
    if proofs.get(id) != Some(&key) {
        let d = deadline()?;
        let s = Snapshot::capture(&path, d)?;
        if !same_fp(s.original_fingerprint(), &fp) {
            return Err("original-native VFR changed during native map admission".into());
        }
        let mut observed = observe(&s, d, b.color()?, b.reviewed_aaf_cfr25)?;
        // This is editorial geometry, not a claim observed in the source
        // container. Retain it in the digest/cache key but compare every
        // independently measured native evidence field unchanged.
        observed.reformat = b.reformat;
        if observed != *b {
            return Err("persisted original-native VFR map differs from actual original decoded PTS or ordinal pixels".into());
        }
        s.verify_original(&path, d)?;
        proofs.insert(id.to_owned(), key.clone());
    }
    Ok((path, fp, key))
}
pub(super) fn clock_for(
    p: &Project,
    c: &Clip,
    b: &Binding,
    fps: f64,
    independent: bool,
) -> Result<Clock, String> {
    if independent
        || fps != p.fps
        || !p
            .tracks
            .iter()
            .flat_map(|t| t.clips.iter())
            .any(|x| x.id == c.id)
    {
        return Err("original-native VFR requires top-level native record-grid consumption".into());
    }
    plan(p, c, b)
}
/// The admitted prepared record-grid source has at most an
/// alpha-preserving grade (and can carry explicit aperture transparency). Integer translation is an exact row copy, not
/// a four-tap filter: accumulating zero-weight neighbors can erase the sign
/// of an original -0. Leave generic samplers and all other clips unchanged.
pub(super) fn place_native_grid(
    p: &Project,
    c: &Clip,
    src: &super::Frame,
    dx: f64,
    dy: f64,
    scale: f64,
    rotation: f64,
) -> Option<super::Frame> {
    if !p.color_pipeline.enabled
        || !matches!(&c.source, Source::Media{asset} if has_binding(p,asset))
        || scale != 1.
        || rotation != 0.
        || (dx == 0. && dy == 0.)
        || dx.fract() != 0.
        || dy.fract() != 0.
        || dx.abs() > f64::from(p.width)
        || dy.abs() > f64::from(p.height)
        || src.w != p.width as usize
        || src.h != p.height as usize
    {
        return None;
    }
    let (w, h) = (src.w, src.h);
    let (sx, sy) = ((-dx).max(0.) as usize, (-dy).max(0.) as usize);
    let (tx, ty) = (dx.max(0.) as usize, dy.max(0.) as usize);
    let (nw, nh) = (w - sx - tx, h - sy - ty);
    let mut out = super::pool_take(w, h);
    super::LAST_RECT.with(|r| r.set(None));
    if nw != 0 && nh != 0 {
        for y in 0..nh {
            if y % 64 == 0 {
                crate::guard::check();
            }
            let from = ((sy + y) * w + sx) * 4;
            let to = ((ty + y) * w + tx) * 4;
            out.d[to..to + nw * 4].copy_from_slice(&src.d[from..from + nw * 4]);
        }
        super::LAST_RECT.with(|r| r.set(Some((tx, ty, tx + nw - 1, ty + nh - 1))));
    }
    Some(out)
}
pub(super) fn record_index(p: &Project, c: &Clip, time: f64) -> usize {
    if has_retimed_clip(p, c) {
        retime::record_index(c, p.fps, time)
    } else {
        super::media_index(c, (time - c.start).max(0.), p.fps)
    }
}
/// Shared identity for the actual raw record window. Creative fields do
/// not change the source selection. Source trims, path, project clock,
/// native evidence or working gamut invalidate even a caller's warm cache.
pub(super) fn cache_signature(
    asset: &str,
    c: &Clip,
    fps: f64,
    clock: &Clock,
    path: &str,
    profile: DecodeProfile,
    map_key: &str,
    binding: &Binding,
) -> String {
    let mut signature = format!(
        "original_vfr|{asset}|{}|{}|{}|{}|{}|{}|{}|{path}|{}|{map_key}",
        c.id,
        c.start.to_bits(),
        c.in_point.to_bits(),
        c.duration.to_bits(),
        c.speed.to_bits(),
        fps.to_bits(),
        clock.begin,
        if binding.version == 3 {
            match profile {
                DecodeProfile::Managed { working_gamut: 0 } => {
                    "original_vfr_bt2020_hlg_scene_rec709_v3"
                }
                DecodeProfile::Managed { working_gamut: 3 } => {
                    "original_vfr_bt2020_hlg_scene_acescg_v3"
                }
                _ => "unadmitted_native_hlg",
            }
        } else {
            profile.cache_tag()
        }
    );
    if let Some(hash) = &clock.timewarp_digest {
        signature.push_str("|native_timewarp_v1|");
        signature.push_str(hash);
    }
    signature
}
pub(super) struct Window<'a> {
    pub(super) binding: &'a Binding,
    pub(super) original: PathBuf,
    pub(super) fingerprint: Fingerprint,
    pub(super) clock: Clock,
    pub(super) profile: DecodeProfile,
}
fn select_expr(unique: &[usize]) -> String {
    let mut groups = vec![];
    let mut first = unique[0];
    let mut last = first;
    for &i in &unique[1..] {
        if i == last + 1 {
            last = i;
        } else {
            groups.push(if first == last {
                format!("eq(n\\,{first})")
            } else {
                format!("between(n\\,{first}\\,{last})")
            });
            first = i;
            last = i;
        }
    }
    groups.push(if first == last {
        format!("eq(n\\,{first})")
    } else {
        format!("between(n\\,{first}\\,{last})")
    });
    format!("select={}", groups.join("+"))
}
fn decode_selected(
    path: &Path,
    filter: &str,
    count: usize,
    frame_bytes: usize,
    pixel: &str,
    d: Instant,
) -> Result<crate::color::process::DecodeStream, String> {
    let mut cmd = ffmpeg(path);
    cmd.args([
        "-map",
        "0:v:0",
        "-an",
        "-sn",
        "-dn",
        "-vf",
        filter,
        "-filter_threads",
        "1",
        "-frames:v",
        &count.to_string(),
        "-threads:v",
        "1",
        "-c:v",
        "rawvideo",
        "-pix_fmt",
        pixel,
        "-fps_mode",
        "passthrough",
        "-f",
        "rawvideo",
        "-",
    ]);
    crate::color::process::DecodeStream::new_continuation_strict(
        &mut cmd,
        frame_bytes,
        count,
        remaining(d)?,
    )
}
impl Window<'_> {
    pub(super) fn decode(
        &self,
        start: usize,
        count: usize,
        limit: usize,
    ) -> Result<Frames, String> {
        if count == 0
            || count > MAX_WINDOW
            || start.checked_add(count).is_none_or(|v| v > self.clock.len)
        {
            return Err(
                "original-native VFR requested record window exceeds exact bounded clip extent"
                    .into(),
            );
        }
        let b = self.binding;
        let layout = b.layout()?;
        if layout.highbit() && !self.profile.is_managed() {
            return Err("native 10-bit VFR requires managed direct FLOAT32 decode".into());
        }
        let source_n = (b.width as usize)
            .checked_mul(b.height as usize)
            .ok_or("original VFR native source frame overflow")?;
        let source_fs = source_n
            .checked_mul(4)
            .ok_or("original VFR native source values overflow")?;
        let [cw, ch] = b.reformat.map(|v| v.canvas).unwrap_or([b.width, b.height]);
        let n = (cw as usize)
            .checked_mul(ch as usize)
            .ok_or("original VFR record frame overflow")?;
        let fs = n
            .checked_mul(4)
            .ok_or("original VFR output frame overflow")?;
        let cached_bytes = count
            .checked_mul(n)
            .and_then(|v| v.checked_mul(self.profile.cache_bytes_per_pixel()))
            .filter(|in_use| *in_use <= limit)
            .ok_or("original-native VFR exceeds bounded cache budget")?;
        let values = count
            .checked_mul(fs)
            .ok_or("original-native VFR record values overflow")?;
        if b.reformat.is_some() && !self.profile.is_managed() {
            return Err("native aperture requires managed direct FLOAT32 decode".into());
        }
        let mut scratch = if self.profile.is_managed() {
            managed::scratch_bytes(b.width as usize, b.height as usize, layout)?
        } else {
            fs.checked_mul(3)
                .ok_or("original-native VFR scratch overflow")?
        };
        if let Some(spec) = b.reformat {
            scratch = scratch
                .checked_add(spec.scratch_bytes(b.width, b.height)?)
                .ok_or("native aperture converter and reformat scratch overflow")?;
        }
        crate::resource_limits::reserve(
            cached_bytes
                .checked_add(scratch)
                .ok_or("original-native VFR bounded working set overflow")?,
        )?;
        let ord = (start..start + count)
            .map(|k| self.clock.ordinal(b, k))
            .collect::<Result<Vec<_>, _>>()?;
        let nonmonotonic = self.clock.timewarp.is_some();
        let mut unique = ord.clone();
        if nonmonotonic {
            // Native decoder selection is an ascending physical-frame
            // inventory even when the authored record curve is not.
            unique.sort_unstable();
        }
        unique.dedup();
        let filter = select_expr(&unique);
        let d = deadline()?;
        let snapshot = Snapshot::capture(&self.original, d)?;
        if !same_fp(snapshot.original_fingerprint(), &self.fingerprint) {
            return Err("original-native VFR changed before immutable native window".into());
        }
        b.matches(snapshot.original_fingerprint())?;
        // Independently verify selected native luma/chroma words at each
        // exact original ordinal. The managed route consumes those exact
        // signed-source code words directly, never unsigned RGB or a proxy.
        let mut converter = match self.profile {
            DecodeProfile::Unmanaged => None,
            DecodeProfile::Managed { working_gamut } => Some(managed::Converter::new_profile(
                b.width as usize,
                b.height as usize,
                working_gamut,
                layout,
                b.color()?,
            )?),
        };
        let mut mapper = b
            .reformat
            .map(|spec| aperture::Mapper::new(spec, b.width, b.height))
            .transpose()?;
        let mut linear = Vec::<f32>::new();
        if converter.is_some() {
            linear
                .try_reserve_exact(values)
                .map_err(|_| "managed native VFR working record allocation refused")?;
        }
        if nonmonotonic {
            if converter.is_none() {
                return Err("native timewarp requires managed working-linear decode".into());
            }
            // Exactly the same already-budgeted record-window allocation,
            // scatter each unique original into each of its authored slots.
            linear.resize(values, 0.);
        }
        let mut used_linear = 0usize;
        let mut yuv = decode_selected(
            snapshot.member(),
            &filter,
            unique.len(),
            layout.frame_bytes(b.width as usize, b.height as usize)?,
            layout.ffmpeg_exact(),
            d,
        )?;
        for &i in &unique {
            let raw = yuv
                .next()?
                .ok_or("short original-native VFR decoded ordinal evidence")?;
            if crate::deps::sha256_hex(&raw) != b.hashes()[i] {
                return Err(format!("actual original-native VFR ordinal {i} did not match reviewed original pixel hash"));
            }
            if let Some(c) = converter.as_mut() {
                let working = c.decode(&raw)?;
                if working.len() != source_fs {
                    return Err(
                        "managed native VFR returned incomplete native working frame".into(),
                    );
                }
                let working = match &mut mapper {
                    Some(mapper) => mapper.apply(&working)?,
                    None => working,
                };
                if working.len() != fs {
                    return Err(
                        "managed native VFR returned incomplete record-grid working frame".into(),
                    );
                }
                if nonmonotonic {
                    for (slot, &wanted) in ord.iter().enumerate() {
                        if wanted == i {
                            let at = slot * fs;
                            linear[at..at + fs].copy_from_slice(&working);
                            used_linear += 1;
                        }
                    }
                } else {
                    while ord.get(used_linear) == Some(&i) {
                        linear.extend_from_slice(&working);
                        used_linear += 1;
                    }
                }
            }
        }
        if yuv.next()?.is_some() {
            return Err("excess original VFR ordinal evidence".into());
        }
        yuv.finish()?;
        drop(yuv);
        if converter.is_some() {
            if used_linear != count || linear.len() != values {
                return Err("incomplete managed original-native VFR record window".into());
            }
            snapshot.verify_snapshot(d)?;
            snapshot.verify_original(&self.original, d)?;
            return Ok(Frames {
                still: false,
                working_linear: true,
                quantized: Default::default(),
                linear_buf: Some(linear),
                buf: Vec::new(),
                fs,
                first: start,
            });
        }
        let mut native = decode_selected(snapshot.member(), &filter, unique.len(), fs, "rgba", d)?;
        let mut result = Vec::new();
        result
            .try_reserve_exact(values)
            .map_err(|_| "original-native VFR bounded record allocation refused")?;
        let mut used = 0usize;
        for &i in &unique {
            let raw = native
                .next()?
                .ok_or("short original-native VFR display decode")?;
            while ord.get(used) == Some(&i) {
                result.extend_from_slice(&raw);
                used += 1;
            }
        }
        if native.next()?.is_some() || used != count || result.len() != values {
            return Err("incomplete exact original-native VFR record window".into());
        }
        native.finish()?;
        drop(native);
        snapshot.verify_snapshot(d)?;
        snapshot.verify_original(&self.original, d)?;
        Ok(Frames {
            still: false,
            working_linear: false,
            quantized: Default::default(),
            linear_buf: None,
            buf: result,
            fs,
            first: start,
        })
    }
}
/// An ordinary compositor may only consume a complete cache window that
/// was actually prepared against this persisted interpretation. Never let
/// Frames::get's ordinary clamping turn an unavailable record frame into a
/// silently held legacy neighbor.
pub(super) fn validate_render_cache(
    p: &Project,
    t: f64,
    cache: &super::Cache,
) -> Result<(), String> {
    if !has_project(p) {
        if timewarp::tracks_have(&p.tracks) {
            return Err("native timewarp has no reviewed original VFR binding".into());
        }
        return Ok(());
    }
    validate_project(p)?;
    let profile = decode_profile(p)?;
    // A track mute is audio-only; its visible native picture still needs
    // actual prepared source evidence. Match nominal render/prep half-open
    // boundaries, including f64 addition at exact picture-frame cuts.
    for tr in &p.tracks {
        for c in &tr.clips {
            let Source::Media { asset } = &c.source else {
                continue;
            };
            let Some(b) = p.editorial.original_vfr.get(asset) else {
                continue;
            };
            if if has_retimed_clip(p, c) {
                !retime::contains(c, p.fps, t)
            } else {
                t < c.start - 1e-9 || t >= c.start + c.duration - 1e-9
            } {
                continue;
            }
            let clock = plan(p, c, b)?;
            let i = record_index(p, c, t);
            let marker = b.digest()?;
            let path = absolute_source(p, asset)?;
            let path = path.to_str().ok_or("non-UTF8 original VFR source")?;
            let expected = cache_signature(asset, c, p.fps, &clock, path, profile, &marker, b);
            if i >= clock.len
                || cache.original_vfr_proofs.get(asset) != Some(&marker)
                || !cache.frames.get(&c.id).is_some_and(|(sig, fr, _)| {
                    sig == &expected && profile.matches_frames(fr) && fr.covers(i, i)
                })
            {
                return Err("original-native VFR exact authored record frame has not been prepared; no implicit hold/proxy fallback".into());
            }
        }
    }
    Ok(())
}
/// Private verified foreign-Aaf source enrollment. Only the actual admitted
/// physical member may use the exact regular 25fps profile; the public VFR
/// control still refuses regular PTS and cannot create this binding.
pub(crate) fn enroll_verified_aaf_cfr25(p:&Project,id:&str)->Result<Project,String>{
    if !crate::ext::aaf_tools::verified_external_edit::is_picture_member(p,id)||!decode_profile(p)?.is_managed()||p.editorial.original_vfr.contains_key(id){
        return Err("explicit reviewed AAF CFR25 original source binding required".into());
    }
    let path=absolute_source(p,id)?;
    let d=deadline()?;
    let snapshot=Snapshot::capture(&path,d)?;
    let b=observe(&snapshot,d,SourceColor::Bt709Sdr,true)?;
    let mut candidate=p.clone();
    // The source already carries its externally reviewed full pin from the
    // private detached AAF stage, so installing native evidence first makes
    // the registry-specific physical source inspection exact.
    candidate.editorial.original_vfr.insert(id.to_owned(),b);
    crate::ext::verified_media::pin_reviewed_snapshot(&mut candidate,id,&path,snapshot.member(),snapshot.original_fingerprint())?;
    validate_project(&candidate)?;
    snapshot.verify_snapshot(d)?;
    snapshot.verify_original(&path,d)?;
    Ok(candidate)
}

pub(crate) fn set_conform(
    p: &Project,
    id: &str,
    enable: bool,
    source_color: Option<SourceColor>,
    reformat: Option<Reformat>,
) -> Result<(Project, Value), String> {
    if p.editorial.original_vfr.get(id).is_some_and(|b|b.reviewed_aaf_cfr25){
        return Err("ordinary VFR conform cannot change a reviewed external AAF exact-CFR source binding".into());
    }
    if p.tracks.iter().any(|t| {
        t.locked
            && t.clips
                .iter()
                .any(|c| matches!(&c.source,Source::Media{asset}if asset==id))
    }) {
        return Err(
            "cannot change original-native VFR interpretation of a locked track's clip".into(),
        );
    }
    let mut candidate = p.clone();
    if !enable {
        if source_color.is_some() || reformat.is_some() {
            return Err(
                "clearing original-native VFR must not supply source_color or reformat".into(),
            );
        }
        if candidate.editorial.original_vfr.remove(id).is_none() {
            return Err("asset has no original-native VFR conform to clear".into());
        }
        validate_project(&candidate)?;
        return Ok((
            candidate,
            json!({"asset_id":id,"original_native_vfr":false,"original_media_pin_retained":true}),
        ));
    }
    let color = source_color.unwrap_or(SourceColor::Bt709Sdr);
    if color.hlg() && !decode_profile(p)?.is_managed() {
        return Err("explicit native scene HLG requires an admitted managed scene-linear project; no unsigned/display fallback".into());
    }
    if let Some(spec) = reformat {
        if !decode_profile(p)?.is_managed() || p.auto_motion_blur != 0. {
            return Err("explicit native aperture requires managed scene-linear project and auto_motion_blur=0".into());
        }
        if spec.canvas != [p.width, p.height] {
            return Err("native aperture canvas conflicts with project record raster".into());
        }
        let a = p.assets.get(id).ok_or("missing native aperture asset")?;
        spec.validate(a.width, a.height)?;
    }
    let path = absolute_source(p, id)?;
    let d = deadline()?;
    let snapshot = Snapshot::capture(&path, d)?;
    if let Some(old) = p.editorial.original_vfr.get(id) {
        old.matches(snapshot.original_fingerprint())?;
    }
    let mut b = observe(&snapshot, d, color, false)?;
    let fp = snapshot.original_fingerprint();
    if let Some(old) = p.editorial.original_vfr.get(id) {
        // Explicit new geometry may be reviewed atomically against identical
        // native evidence. Omitting geometry may not silently revoke it.
        b.reformat = old.reformat;
        if old != &b {
            return Err("existing original-native VFR evidence differs; clear interpretation explicitly before reviewing".into());
        }
        if old.reformat.is_some() && reformat.is_none() {
            return Err("existing native aperture review requires explicitly supplied reformat; clear interpretation explicitly before reverting to native-size legacy geometry".into());
        }
    }
    b.reformat = reformat;
    crate::ext::verified_media::pin_reviewed_snapshot(
        &mut candidate,
        id,
        &path,
        snapshot.member(),
        fp,
    )?;
    candidate
        .editorial
        .original_vfr
        .insert(id.to_owned(), b.clone());
    validate_project(&candidate)?;
    snapshot.verify_snapshot(d)?;
    snapshot.verify_original(&path, d)?;
    let profile = decode_profile(&candidate)?;
    let mut report = json!({"asset_id":id,"original_native_vfr":true,"original_sha256":b.original_sha256,"native_frames":b.presentation_ticks.len(),"source_time_base_num":b.source_time_base_num,"source_time_base_den":b.source_time_base_den,"exclusive_end_tick":b.exclusive_end_tick,"presentation_policy":"half_open_native_hold","scope":"all clips using this original asset","proxy_substitution":false});
    if let DecodeProfile::Managed { working_gamut } = profile {
        report["working_color"] = json!({"profile":profile.cache_tag(),"native_color":"BT709 limited-range left-sited progressive 8-bit YUV420P","chroma_reconstruction":"normalized Lanczos3, explicit left sample centers, edge replication","working_gamut":working_gamut,"sample_type":"FLOAT32","unsigned_rgb_intermediate":false,"source_excursions_clamped":false,"reference_white_measured":false});
        let layout = b.layout()?;
        if layout.highbit() {
            report["working_color"]["profile"] = json!(format!(
                "original_vfr_bt709_signed_{}_gamut{}_v2",
                layout.name(),
                working_gamut
            ));
            report["working_color"]["native_color"] = json!(format!(
                "BT709 limited-range left-sited progressive 10-bit {}",
                layout.name()
            ));
            report["working_color"]["chroma_reconstruction"] = if layout.is_422() {
                json!("normalized horizontal Lanczos3, exact source vertical chroma rows, edge replication")
            } else {
                json!(
                    "normalized separable Lanczos3, explicit left sample centers, edge replication"
                )
            };
            report["working_color"]["native_code_bits"] = json!(10);
            report["working_color"]["native_word_endian"] = json!("little");
            report["working_color"]["native_pixel_format"] = json!(layout.name());
            report["working_color"]["binding_version"] = json!(b.version);
            if b.color()?.hlg() {
                report["working_color"]["profile"] = json!(format!(
                    "original_vfr_bt2020_hlg_scene_signed_{}_gamut{}_v3",
                    layout.name(),
                    working_gamut
                ));
                report["working_color"]["native_color"]=json!(format!("BT2020 nonconstant-luminance HLG scene OETF, limited-range left-sited progressive 10-bit {}",layout.name()));
                report["working_color"]["source_color"] = json!("bt2020_hlg_scene");
                report["working_color"]["source_gamut"] = json!(1);
                report["working_color"]["source_transfer"] = json!(7);
                report["working_color"]["source_domain"] = json!("scene_relative");
                report["working_color"]["display_ootf_applied"] = json!(false);
                report["working_color"]["reference_white_applied_to_source"] = json!(false);
                report["working_color"]["signed_extension"]=json!("odd extension of positive inverse scene OETF for reconstructed RGB undershoot; same exponential above nominal signal");
            }
        }
    }
    if let Some(spec) = b.reformat {
        report["aperture_reformat"] = json!({
            "profile":spec,
            "domain":"working_scene_linear",
            "source_native_size":[b.width,b.height],
            "coordinate_convention":"integer_pixel_edges",
            "source_word_hashes_preserved":true,
            "transparent_exterior":true,
            "source_aperture_isolation":"after original full-raster chroma reconstruction",
            "implicit_fit":false
        });
    }
    Ok((candidate, report))
}
#[cfg(test)]
#[path = "original_vfr/tests.rs"]
mod tests;

/// Exact physical AAF CFR ordinals for a prepared picture transition. This
/// is not exposed as generic native VFR enrollment or a synthetic clip.
pub(crate) fn aaf_dissolve_identity(p:&Project,id:&str)->Result<(u64,String),String>{
    let b=p.editorial.original_vfr.get(id).ok_or("reviewed AAF native picture evidence missing")?;
    b.validate()?;
    let (count,parent)=crate::ext::aaf_tools::verified_external_edit::picture_transition_identity(p,id)?;
    if !b.reviewed_aaf_cfr25||b.layout()?!=Layout::Yuv422p10le||b.reformat.is_some()||b.source_color.is_some()
        || p.fps!=25.||p.width!=b.width||p.height!=b.height||!matches!(decode_profile(p)?,DecodeProfile::Managed{working_gamut:0})
        || count!=b.presentation_ticks.len() as u64 {
        return Err("reviewed AAF dissolve requires exact native-size 25fps BT709 10bit CFR source membership".into())
    }
    Ok((count,crate::deps::sha256_hex(format!("{}:{}",b.digest()?,parent).as_bytes())))
}
/// Force fresh complete native source-map evidence for a reviewed editorial
/// plan, rather than trusting previously persisted ordinal metadata.
pub(crate) fn verify_aaf_cfr25_physical_map(p:&Project,id:&str)->Result<(),String>{
    aaf_dissolve_identity(p,id)?;
    let b=p.editorial.original_vfr.get(id).ok_or("missing reviewed AAF map")?;
    prepare_identity(p,id,b,&mut BTreeMap::new())?;Ok(())
}
pub(crate) fn decode_aaf_dissolve_ordinals(p:&Project,id:&str,first:usize,count:usize,limit:usize,proofs:&mut BTreeMap<String,String>)->Result<Vec<f32>,String>{
    let (n,_)=aaf_dissolve_identity(p,id)?;
    if count==0||first.checked_add(count).is_none_or(|v|v as u64>n){return Err("reviewed AAF dissolve actual hidden-source ordinal range outside native evidence".into())}
    let b=&p.editorial.original_vfr[id];
    let (path,fp,_)=prepare_identity(p,id,b,proofs)?;
    let clock=Clock{begin:0,len:count,base:i128::from(b.presentation_ticks[first]),step:i128::from(b.presentation_ticks[1]),den:1,timewarp:None,timewarp_digest:None};
    for i in 0..count{if clock.ordinal(b,i)?!=first+i{return Err("reviewed AAF dissolve physical source ordinal selection differs".into())}}
    let window=Window{binding:b,original:path,fingerprint:fp,clock,profile:decode_profile(p)?};
    let f=window.decode(0,count,limit)?;
    if f.still||!f.working_linear||f.first!=0||!f.covers(0,count-1)||f.len()!=count{return Err("reviewed AAF dissolve immutable native record window incomplete".into())}
    f.linear_buf.ok_or("reviewed AAF dissolve missing actual native working FLOAT32 words".into())
}
/// The complete output resident bytes and single native decoder heap estimate
/// use the same managed converter scratch and quantized cache accounting.
pub(crate) fn aaf_dissolve_window_cost(p:&Project,id:&str,count:usize)->Result<(usize,usize),String>{
    aaf_dissolve_identity(p,id)?;
    let b=&p.editorial.original_vfr[id];let px=(b.width as usize).checked_mul(b.height as usize).ok_or("AAF dissolve pixel count overflow")?;
    let resident=px.checked_mul(count).and_then(|n|n.checked_mul(16)).ok_or("AAF dissolve resident bytes overflow")?;
    let cached=px.checked_mul(count).and_then(|n|n.checked_mul(20)).ok_or("AAF dissolve decode bytes overflow")?;
    let scratch=managed::scratch_bytes(b.width as usize,b.height as usize,b.layout()?)?;
    Ok((resident,cached.checked_add(scratch).ok_or("AAF dissolve decode scratch overflow")?))
}

#[cfg(test)]
mod aaf_dissolve_budget_tests {
    use super::*;
    #[test]
    fn one_standard_hd_native_transition_fits_reasonable_default_or_bounded_expansion(){
        let px=1920usize*1080;let scratch=managed::scratch_bytes(1920,1080,Layout::Yuv422p10le).unwrap();
        let resident=16*px;let peak=resident+20*px+scratch;
        let ordinary=256usize<<20;let heap=2usize<<30;
        let cap=super::super::decode_budget::budget_for_need(ordinary,heap,false,peak.max(ordinary+resident));
        assert!(peak>ordinary/2);assert!(peak<=cap);assert!(cap<=heap/3);
        let four_peak=4*resident+4*20*px+scratch;assert!(four_peak>cap);
    }
}
