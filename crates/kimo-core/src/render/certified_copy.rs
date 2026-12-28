//! Whole-original silent picture stream-copy admission and publication proof.
//! File headers/average FPS alone are not a timeline clock. Admit one exact
//! native-rate CFR AVC stream from a bounded immutable original checkout,
//! then independently inspect every source and candidate packet AND decoded
//! native picture. Unqualified sources belong to the ordinary renderer.
use super::certified_seek::{self, Snapshot};
use crate::model::{Project, Source};
use craft_timeline::time::FrameRate;
use serde_json::{json, Value};
use std::{
    io::{Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    process::Command,
    time::{Duration, Instant},
};

const MAX_PACKETS: usize = 24_000;
const MAX_DECODE_PIXELS: u64 = 2_000_000_000;
const MAX_IDR_BYTES: usize = 8 << 20;
const MAX_SOURCE_BYTES: u64 = 256 << 20;
const HEADER_CAP: usize = 1 << 20;
const WINDOW: Duration = Duration::from_secs(60);

fn deadline() -> Result<Instant, String> {
    let bound = WINDOW.min(Duration::from_secs(crate::guard::limits().export_timeout_s));
    Instant::now()
        .checked_add(bound)
        .ok_or("copy evidence deadline overflow".into())
}
fn remaining(end: Instant) -> Result<Duration, String> {
    let r = end.saturating_duration_since(Instant::now());
    if r.is_zero() {
        Err("verified copy evidence deadline exceeded".into())
    } else {
        Ok(r)
    }
}
fn int(v: &Value) -> Option<i64> {
    v.as_i64().or_else(|| v.as_str()?.parse().ok())
}
fn hash(v: &str) -> Result<String, String> {
    let hex = v.strip_prefix("SHA256:").unwrap_or(v);
    if hex.len() != 64 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("missing or malformed native SHA-256 digest".into());
    }
    Ok(hex.to_ascii_lowercase())
}
#[derive(Debug, Clone, PartialEq, Eq)]
struct Packet {
    presentation: i64,
    decode: i64,
    bytes: u64,
    sha256: String,
    key: bool,
}
#[derive(Debug, Clone, PartialEq, Eq)]
struct Inventory {
    header: Value,
    timescale: i64,
    step: i64,
    width: u32,
    height: u32,
    packets: Vec<Packet>,
    images: Vec<String>,
}

/// Strictly recognize only an opaque studio SDR AVC sample interpretation.
/// The shared original-seek lattice parser checks complete CFR picture
/// positions, duration ticks, exact native rates and first sync sample. We
/// additionally require one silent track, exact decode-order lattice, each
/// packet's bounded position/size/content hash, and complete decoded pixels.
fn packet_inventory(
    h: &Value,
    rows: &Value,
    rate: FrameRate,
    bytes: u64,
) -> Result<(Inventory, u64, usize), String> {
    let streams = h["streams"]
        .as_array()
        .filter(|s| s.len() == 1)
        .ok_or("verified copy requires exactly one silent picture stream")?;
    let v = &streams[0];
    if v["codec_type"] != "video"
        || h["chapters"].as_array().is_none_or(|x| !x.is_empty())
        || v["color_space"] != "bt709"
        || v["color_primaries"] != "bt709"
        || v["color_transfer"] != "bt709"
        || v["chroma_location"] != "left"
        || int(&v["bits_per_raw_sample"]) != Some(8)
        || v["is_avc"] != "true"
        || v["disposition"]
            .as_object()
            .is_none_or(|d| d.iter().any(|(k, v)| k != "default" && int(v) != Some(0)))
        || v["tags"].get("timecode").is_some()
    {
        return Err("unsupported stream-copy picture/color/metadata interpretation".into());
    }
    let codec_hash = hash(
        v["extradata_hash"]
            .as_str()
            .ok_or("missing AVC decoder header SHA")?,
    )?;
    let proof = certified_seek::parse_clock(h, rows, rate, bytes)?;
    let count = usize::try_from(proof.frames).map_err(|_| "copy source frame count overflow")?;
    if count == 0
        || count > MAX_PACKETS
        || proof.tb_num != 1
        || proof.width % 2 != 0
        || proof.height % 2 != 0
        || u64::from(proof.width)
            .checked_mul(u64::from(proof.height))
            .and_then(|n| n.checked_mul(count as u64))
            .is_none_or(|n| n > MAX_DECODE_PIXELS)
    {
        return Err("copy requires bounded even raster, complete exact 1/timescale clock and decoded pixel work".into());
    }
    let packets = rows["packets"]
        .as_array()
        .ok_or("missing complete packet inventory")?;
    let mut observed = Vec::with_capacity(count);
    let first_dts = int(&packets[0]["dts"]).ok_or("missing first native DTS")?;
    if first_dts > 0 || first_dts < -16 * proof.step || first_dts % proof.step != 0 {
        return Err("unsupported original decode-clock origin".into());
    }
    let mut ranges = Vec::with_capacity(count);
    for (i, p) in packets.iter().enumerate() {
        crate::guard::check();
        let pts = int(&p["pts"]).ok_or("missing native presentation tick")?;
        let dts = int(&p["dts"]).ok_or("missing native decode tick")?;
        let expected = (i as i64)
            .checked_mul(proof.step)
            .and_then(|n| n.checked_add(first_dts));
        if Some(dts) != expected || int(&p["duration"]) != Some(proof.step) {
            return Err("copy packet decode/presentation duration clock is not exact CFR".into());
        }
        let flags = p["flags"].as_str().ok_or("missing native packet flags")?;
        // FFmpeg versions append different numbers of '_' flag slots.
        let flags = flags.trim_end_matches('_');
        if !matches!(flags, "" | "K")
            || p["side_data_list"]
                .as_array()
                .is_some_and(|a| !a.is_empty())
        {
            return Err("copy packet contains unsupported flags or side data".into());
        }
        let pos = int(&p["pos"])
            .and_then(|n| u64::try_from(n).ok())
            .ok_or("missing native packet byte position")?;
        let size = int(&p["size"])
            .and_then(|n| u64::try_from(n).ok())
            .filter(|n| *n > 0)
            .ok_or("missing native packet byte extent")?;
        let end = pos
            .checked_add(size)
            .filter(|end| *end <= bytes)
            .ok_or("native packet exceeds bounded file extent")?;
        ranges.push((pos, end));
        observed.push(Packet {
            presentation: pts / proof.step,
            decode: dts / proof.step,
            bytes: size,
            sha256: hash(
                p["data_hash"]
                    .as_str()
                    .ok_or("missing native packet payload hash")?,
            )?,
            key: flags == "K",
        });
    }
    ranges.sort_unstable();
    if ranges.windows(2).any(|w| w[0].1 > w[1].0)
        || !observed[0].key
        || observed[0].presentation != 0
    {
        return Err("overlapping compressed samples or missing initial sync picture".into());
    }
    let first_pos = int(&packets[0]["pos"])
        .and_then(|n| u64::try_from(n).ok())
        .ok_or("missing first AVC sample position")?;
    let first_size = usize::try_from(observed[0].bytes)
        .ok()
        .filter(|n| *n <= MAX_IDR_BYTES)
        .ok_or("first AVC sample exceeds IDR proof bound")?;
    // Semantic header equality, not a comparison of containers' incidental
    // brand, bit rate, creation time, title or file offsets.
    let fields = [
        "codec_name",
        "codec_tag_string",
        "profile",
        "level",
        "width",
        "height",
        "coded_width",
        "coded_height",
        "pix_fmt",
        "sample_aspect_ratio",
        "display_aspect_ratio",
        "field_order",
        "color_range",
        "color_space",
        "color_transfer",
        "color_primaries",
        "chroma_location",
        "bits_per_raw_sample",
        "has_b_frames",
        "nal_length_size",
        "is_avc",
        "disposition",
    ];
    let mut header = serde_json::Map::new();
    for f in fields {
        header.insert(f.into(), v[f].clone());
    }
    header.insert("decoder_header_sha256".into(), json!(codec_hash));
    Ok((
        Inventory {
            header: Value::Object(header),
            timescale: proof.tb_den,
            step: proof.step,
            width: proof.width,
            height: proof.height,
            packets: observed,
            images: Vec::new(),
        },
        first_pos,
        first_size,
    ))
}
/// H.264 can carry a later SPS with a different image interpretation even
/// when the container's first stream header is completely correct. Require
/// every actually decoded picture to retain the same exact presentation
/// clock/raster/SAR/SDR interpretation as the admitted project.
fn validate_frame_interpretation(frames: &Value, inventory: &Inventory) -> Result<(), String> {
    let rows = frames["frames"]
        .as_array()
        .filter(|rows| rows.len() == inventory.packets.len())
        .ok_or("incomplete decoded frame interpretation inventory")?;
    for (i, f) in rows.iter().enumerate() {
        crate::guard::check();
        if int(&f["best_effort_timestamp"]) != (i as i64).checked_mul(inventory.step)
            || int(&f["width"]) != Some(i64::from(inventory.width))
            || int(&f["height"]) != Some(i64::from(inventory.height))
            || f["pix_fmt"] != "yuv420p"
            || f["sample_aspect_ratio"] != "1:1"
            || int(&f["interlaced_frame"]) != Some(0)
            || int(&f["repeat_pict"]) != Some(0)
            || f["color_range"] != "tv"
            || f["color_space"] != "bt709"
            || f["color_primaries"] != "bt709"
            || f["color_transfer"] != "bt709"
            || f["chroma_location"] != "left"
            || f["side_data_list"].as_array().is_some_and(|rows| {
                rows.iter().any(|row| {
                    row["side_data_type"] != "H.26[45] User Data Unregistered SEI message"
                })
            })
        {
            return Err(format!(
                "decoded source frame interpretation or native clock changed at frame {i}"
            ));
        }
    }
    Ok(())
}
fn parse_frames(text: &str, inventory: &Inventory) -> Result<Vec<String>, String> {
    let mut timebase = false;
    let mut raster = false;
    let mut sar = false;
    let mut codec = false;
    let mut dtype = false;
    let mut algorithm = false;
    let mut hashes = Vec::with_capacity(inventory.packets.len());
    let bytes = u64::from(inventory.width) * u64::from(inventory.height) * 3 / 2;
    for l in text.lines().map(str::trim).filter(|s| !s.is_empty()) {
        if l.starts_with('#') {
            if let Some(tb) = l.strip_prefix("#tb 0:") {
                timebase = tb.trim() == format!("1/{}", inventory.timescale);
            }
            if let Some(dim) = l.strip_prefix("#dimensions 0:") {
                raster = dim.trim() == format!("{}x{}", inventory.width, inventory.height);
            }
            if let Some(c) = l.strip_prefix("#sar 0:") {
                sar = c.trim() == "1/1";
            }
            if let Some(c) = l.strip_prefix("#codec_id 0:") {
                codec = c.trim() == "rawvideo";
            }
            if let Some(c) = l.strip_prefix("#media_type 0:") {
                dtype = c.trim() == "video";
            }
            if let Some(c) = l.strip_prefix("#hash:") {
                algorithm = c.trim().eq_ignore_ascii_case("sha256");
            }
            continue;
        }
        crate::guard::check();
        let mut c = l.split(',').map(str::trim);
        let tick = (hashes.len() as i64)
            .checked_mul(inventory.step)
            .ok_or("decoded native clock overflow")?;
        if hashes.len() >= inventory.packets.len()
            || c.next() != Some("0")
            || c.next().and_then(|s| s.parse::<i64>().ok()) != Some(tick)
            || c.next().and_then(|s| s.parse::<i64>().ok()) != Some(tick)
            || c.next().and_then(|s| s.parse::<i64>().ok()) != Some(inventory.step)
            || c.next().and_then(|s| s.parse::<u64>().ok()) != Some(bytes)
        {
            return Err(
                "decoded picture clock, frame byte count or extent differs from exact CFR source"
                    .into(),
            );
        }
        hashes.push(hash(c.next().ok_or("missing decoded native picture SHA")?)?);
        if c.next().is_some() {
            return Err("unexpected decoded picture evidence fields".into());
        }
    }
    if !timebase
        || !raster
        || !sar
        || !codec
        || !dtype
        || !algorithm
        || hashes.len() != inventory.packets.len()
    {
        return Err("incomplete native decoded picture verification".into());
    }
    Ok(hashes)
}
// The verified profile must not treat a complete-looking inventory or
// picture stream as healthy when FFprobe/FFmpeg emitted error-level decoder
// diagnostics with exit status zero. Ordinary legacy probing is unchanged.
fn strict_probe(member: &Path, args: &[&str], cap: usize, end: Instant) -> Result<Value, String> {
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
    .arg(member);
    let data = crate::color::process::capture_strict(&mut cmd, cap, remaining(end)?)?;
    serde_json::from_slice(&data).map_err(|e| e.to_string())
}
fn observe(snapshot: &Snapshot, rate: FrameRate, end: Instant) -> Result<Inventory, String> {
    snapshot.verify_snapshot(end)?;
    let h = strict_probe(
        snapshot.member(),
        &[
            "-show_streams",
            "-show_format",
            "-show_chapters",
            "-show_data_hash",
            "sha256",
        ],
        HEADER_CAP,
        end,
    )?;
    let v = h["streams"]
        .as_array()
        .filter(|s| s.len() == 1)
        .and_then(|s| s.first())
        .ok_or("copy source has more than one stream")?;
    let count = int(&v["nb_frames"])
        .and_then(|n| usize::try_from(n).ok())
        .filter(|n| (1..=MAX_PACKETS).contains(n))
        .ok_or("copy source exceeds bounded complete packet scan")?;
    if v["codec_name"] != "h264" {
        return Err("only native AVC is admitted for verified copy".into());
    }
    let rows = strict_probe(
        snapshot.member(),
        &[
            "-select_streams",
            "v:0",
            "-show_packets",
            "-show_data_hash",
            "sha256",
            "-show_entries",
            "packet=pts,dts,duration,pos,size,flags,data_hash:packet_side_data",
        ],
        count.saturating_mul(512).saturating_add(4096),
        end,
    )?;
    let (mut result, first_pos, first_size) =
        packet_inventory(&h, &rows, rate, snapshot.original_fingerprint().stamp.bytes)?;
    let mut f = certified_seek::open_regular(snapshot.member())?;
    f.seek(SeekFrom::Start(first_pos))
        .map_err(|e| e.to_string())?;
    crate::resource_limits::reserve(first_size)?;
    let mut idr = vec![0; first_size];
    f.read_exact(&mut idr).map_err(|e| e.to_string())?;
    if !certified_seek::is_idr(&idr) {
        return Err("source does not start with a true complete AVC IDR".into());
    }
    drop(f);
    drop(idr);
    let frames = strict_probe(snapshot.member(), &["-select_streams","v:0","-show_frames","-show_entries",
        "frame=best_effort_timestamp,width,height,pix_fmt,sample_aspect_ratio,interlaced_frame,repeat_pict,color_range,color_space,color_primaries,color_transfer,chroma_location:frame_side_data=side_data_type"],
        count.saturating_mul(768).saturating_add(4096),end)?;
    validate_frame_interpretation(&frames, &result)?;
    drop(frames);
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
    .arg(snapshot.member())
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
        &format!("1:{}", result.timescale),
        "-fps_mode",
        "passthrough",
        "-f",
        "framehash",
        "-hash",
        "sha256",
        "pipe:1",
    ]);
    let evidence = crate::color::process::capture_strict(
        &mut cmd,
        count.saturating_mul(192).saturating_add(4096),
        remaining(end)?,
    )?;
    result.images = parse_frames(
        std::str::from_utf8(&evidence).map_err(|_| "malformed native framehash output")?,
        &result,
    )?;
    snapshot.verify_snapshot(end)?;
    Ok(result)
}

pub(crate) struct CertifiedCopy {
    original: PathBuf,
    snapshot: Snapshot,
    inventory: Inventory,
    rate: FrameRate,
    pub(crate) duration: f64,
    pub(crate) frames: u64,
}
impl CertifiedCopy {
    pub(crate) fn prepare(p: &Project) -> Result<Self, String> {
        // Copy is an authored identity operation, not an approximate
        // substitute for color management, retimes, audio or composition.
        if p.tracks.len() != 1
            || p.tracks[0].clips.len() != 1
            || p.tracks[0].muted
            || p.tracks[0].solo
            || p.linear()
            || p.color_pipeline.enabled
            || p.color_pipeline.is_reference_display_master()
            || p.color_tag_sanity
            || p.hdr_tonemap
            || p.frame_blend_conform
            || p.display_finish.is_some()
            || p.ocio_view_delivery.is_some()
            || p.comp3d.is_some()
            || !p.editorial.pinned_media.is_empty()
            || !p.links.is_empty()
            || !p.expr_scripts.is_empty()
            || !p.hooks.is_empty()
            || !p.occluders.is_empty()
            || !p.lights.is_empty()
            || !p.materials.is_empty()
            || !p.camera.is_empty()
            || p.surround_mix.is_some()
            || !p.track_mix.is_empty()
            || p.master_speech_level != 0.
        {
            return Err(
                "verified copy requires one plain unmanaged legacy silent picture clip".into(),
            );
        }
        let c = &p.tracks[0].clips[0];
        let Source::Media { asset } = &c.source else {
            return Err("verified copy requires original media".into());
        };
        let a = p
            .assets
            .get(asset)
            .ok_or("missing verified copy original")?;
        if crate::ext::reel_edl::unsupported_picture(p, c)
            || crate::reframe::active(c)
            || crate::ext::export_fast::clip_simple(
                &serde_json::to_value(c).map_err(|e| e.to_string())?,
            )
            .is_none()
            || c.start != 0.
            || c.in_point != 0.
            || c.duration <= 0.
            || !c.duration.is_finite()
            || a.width != p.width
            || a.height != p.height
            || a.fps != p.fps
        {
            return Err("verified copy forbids trim, crop, transforms, effects and clocks differing from the original".into());
        }
        let rate = crate::ext::reel_edl::exact_rate(p.fps)?;
        if p.fps != rate.num as f64 / rate.den as f64 {
            return Err("verified copy requires exact project rational rate".into());
        }
        let path = PathBuf::from(p.resolve(&a.path));
        let original = if path.is_absolute() {
            path
        } else {
            std::env::current_dir()
                .map_err(|e| e.to_string())?
                .join(path)
        };
        if !original.is_absolute()
            || !original
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("mp4") || e.eq_ignore_ascii_case("mov"))
        {
            return Err("verified copy requires a local regular MOV/MP4 original".into());
        }
        let end = deadline()?;
        let snapshot = Snapshot::capture(&original, end)?;
        let inventory = observe(&snapshot, rate, end)?;
        let frames = inventory.packets.len() as u64;
        let duration = frames as f64 * rate.den as f64 / rate.num as f64;
        // Source duration is *measured* from the entire lattice. No frame
        // rounding silently changes an authored in/out or partial B-GOP.
        if c.duration.to_bits().abs_diff(duration.to_bits()) > 2
            || (c.duration * p.fps).ceil() != frames as f64
            || p.width != inventory.width
            || p.height != inventory.height
        {
            return Err("verified copy requires the whole exact native picture extent, not a shortened tail".into());
        }
        snapshot.verify_original(&original, end)?;
        Ok(Self {
            original,
            snapshot,
            inventory,
            rate,
            duration,
            frames,
        })
    }
    pub(crate) fn summary(&self) -> Value {
        json!({"mode":"stream_copy","video_clips":1,"audio_clips":0,"audio":"none","duration":self.duration,
            "qualification":"complete_native_avc_clock_payload_and_decoded_pixels_v1","frames":self.frames,
            "original_sha256": self.snapshot.original_fingerprint().sha256})
    }
    pub(crate) fn verify_current(&self) -> Result<(), String> {
        let end = deadline()?;
        self.snapshot.verify_snapshot(end)?;
        self.snapshot.verify_original(&self.original, end)
    }
    pub(crate) fn render_and_verify(&self, candidate: &Path) -> Result<Value, String> {
        let end = deadline()?;
        self.snapshot.verify_original(&self.original, end)?;
        self.snapshot.verify_snapshot(end)?;
        let mut cmd = Command::new("ffmpeg");
        cmd.args([
            "-v",
            "error",
            "-xerror",
            "-nostdin",
            "-threads",
            "1",
            "-protocol_whitelist",
            "file,pipe",
            "-format_whitelist",
            "mov",
            "-copyts",
            "-i",
        ])
        .arg(self.snapshot.member())
        .args([
            "-map",
            "0:v:0",
            "-an",
            "-sn",
            "-dn",
            "-c:v",
            "copy",
            "-avoid_negative_ts",
            "disabled",
            "-video_track_timescale",
            &self.inventory.timescale.to_string(),
            "-map_chapters",
            "-1",
            "-movflags",
            "+faststart",
            "-f",
            "mp4",
            "-n",
        ])
        .arg(candidate);
        crate::color::process::capture_strict(&mut cmd, 4096, remaining(end)?)?;
        // All subsequent proof readers use a single immutable candidate
        // checkout too; recheck the actual staged file before publication.
        let written = Snapshot::capture(candidate, end)?;
        if written.original_fingerprint().stamp.bytes > MAX_SOURCE_BYTES {
            return Err("verified copy output exceeds bound".into());
        }
        let observed = observe(&written, self.rate, end)?;
        if observed != self.inventory {
            return Err("export_unverified: copied packet clock, decoder metadata, payload or decoded pixels differ".into());
        }
        written.verify_original(candidate, end)?;
        self.snapshot.verify_snapshot(end)?;
        self.snapshot.verify_original(&self.original, end)?;
        Ok(
            json!({"verified":true,"counted_by":"decoded_frames","decoded_frames":self.frames,"frames_total":self.frames,"video_duration":self.duration,
            "pts_monotonic":true,"audio_duration":null,"problems":[],"exact_packet_pts_dts_duration":true,"all_packet_payload_sha256_equal":true,"complete_native_yuv420p_frame_sha256_equal":true,"decoder_interpretation_equal":true,"all_decoded_frame_interpretations_qualified":true}),
        )
    }
}

#[cfg(test)]
#[path = "certified_copy/tests.rs"]
mod tests;
