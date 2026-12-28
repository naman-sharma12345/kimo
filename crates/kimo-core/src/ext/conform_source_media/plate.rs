//! Native ordinal plate turnover for a conventional pinned source cut. The
//! plate's uniform frame-number clock is intentionally different from a VFR
//! source's real presentation clock; both mappings are recorded exactly.
use super::*;
use crate::model::{Project, Source, TimeMode};
const MAX_PLATE: usize = 20_000;
const MAX_HANDLE: i64 = 1000;
const FRAME_BASE: i64 = 1001;
#[derive(Debug, Serialize)]
struct PlateFrame {
    plate_index: usize,
    plate_frame: i64,
    source_ordinal: usize,
    source_pts: i64,
    source_interval_end_pts: i64,
    decoded_sha256: String,
}
#[derive(Debug, Serialize)]
struct RecordMap {
    record_frame: i64,
    source_project_frame: i64,
    source_ordinal: usize,
    plate_index: usize,
    plate_frame: i64,
}
fn project_frame(t: f64, rate: Rat) -> Result<i64, String> {
    let q = t * rate.num as f64 / rate.den as f64;
    let f = q.round();
    // Only floating-point representation noise may snap; a real off-grid
    // cut would require source clock mapping not represented by this profile.
    if !q.is_finite()
        || q < 0.
        || q > i32::MAX as f64
        || (q - f).abs() > 8. * f64::EPSILON * q.abs().max(1.)
    {
        return Err(
            "shot plate requires project-frame-aligned record and source in/out clocks".into(),
        );
    }
    Ok(f as i64)
}
/// Compare exact rational native presentation ticks with a project-frame
/// boundary. Source picture ordinal is presentation order, never packet order.
fn tick_side(n: &Native, pts: i64, rate: Rat, frame: i64) -> std::cmp::Ordering {
    let a = pts as i128 * n.tb.num as i128 * rate.num as i128;
    let b = frame as i128 * rate.den as i128 * n.tb.den as i128;
    a.cmp(&b)
}
fn at(n: &Native, rate: Rat, frame: i64) -> Result<usize, String> {
    if frame < 0 || tick_side(n, n.end, rate, frame) != std::cmp::Ordering::Greater {
        return Err("record sample lies outside original half-open picture extent".into());
    }
    n.pts
        .partition_point(|pts| tick_side(n, *pts, rate, frame) != std::cmp::Ordering::Greater)
        .checked_sub(1)
        .ok_or("record sample precedes native first picture".into())
}
struct Extent {
    shot_in: usize,
    shot_out: usize,
    plate_in: usize,
    plate_out: usize,
    record_map: Vec<RecordMap>,
}
fn extent(
    n: &Native,
    rate: Rat,
    record_start: i64,
    source_in: i64,
    count: i64,
    before: usize,
    after: usize,
) -> Result<Extent, String> {
    use std::cmp::Ordering;
    let source_out = source_in
        .checked_add(count)
        .ok_or("shot source clock overflow")?;
    if count <= 0
        || count as usize > MAX_PLATE
        || tick_side(n, n.end, rate, source_out) == Ordering::Less
    {
        return Err("selected shot exceeds original picture coverage or plate frame bound".into());
    }
    let shot_in = at(n, rate, source_in)?;
    let shot_out = n
        .pts
        .partition_point(|pts| tick_side(n, *pts, rate, source_out) == Ordering::Less);
    let plate_in = shot_in
        .checked_sub(before)
        .ok_or("insufficient whole native left handle pictures")?;
    let plate_out = shot_out
        .checked_add(after)
        .filter(|v| *v <= n.pts.len())
        .ok_or("insufficient whole native right handle pictures")?;
    if plate_out <= plate_in || plate_out - plate_in > MAX_PLATE {
        return Err("shot plate exceeds bounded native frame count".into());
    }
    let mut record_map = Vec::with_capacity(count as usize);
    for k in 0..count {
        crate::guard::check();
        let ordinal = at(n, rate, source_in + k)?;
        if ordinal < shot_in || ordinal >= shot_out {
            return Err("record frame mapping falls outside selected native shot extent".into());
        }
        record_map.push(RecordMap {
            record_frame: record_start + k,
            source_project_frame: source_in + k,
            source_ordinal: ordinal,
            plate_index: ordinal - plate_in,
            plate_frame: FRAME_BASE + ordinal as i64 - shot_in as i64,
        });
    }
    Ok(Extent {
        shot_in,
        shot_out,
        plate_in,
        plate_out,
        record_map,
    })
}
fn integer_arg(a: &Value, key: &str, min: u64, max: u64) -> Result<u64, String> {
    a.get(key)
        .and_then(Value::as_u64)
        .filter(|n| (min..=max).contains(n))
        .ok_or_else(|| format!("{key} must be an integer in {min}..{max}"))
}
fn run(s: &mut Session, a: &Value) -> Result<Value, String> {
    use crate::ext::verified_project_package as package;
    if a.get("raw_source_only").and_then(Value::as_bool) != Some(true) {
        return Err("explicit raw_source_only=true required: native source plates intentionally omit composited effects, transforms, transitions and audio".into());
    }
    let id = str_arg(a, "clip_id")?;
    let p: &Project = &s.project;
    let (track, c) = p
        .tracks
        .iter()
        .find_map(|tr| {
            tr.clips
                .iter()
                .find(|c| c.id == id)
                .map(|c| (tr, c.as_ref()))
        })
        .ok_or("native plate needs one explicit top-level media clip ID")?;
    let Source::Media { asset } = &c.source else {
        return Err(
            "native plate requires an original timed media clip, not a rendered composition".into(),
        );
    };
    if c.speed != 1.
        || c.retimed()
        || !matches!(c.time_mode, TimeMode::Normal)
        || c.posterize_fps > 0.
        || c.props.get("audio_only").is_some_and(|v| v.at(0.) >= 0.5)
    {
        return Err("native shot plate requires ordinary forward 1x picture with no retime, freeze, reverse, posterize or audio-only selection".into());
    }
    let a0 = p.assets.get(asset).ok_or("shot original asset missing")?;
    if a0.width == 0
        || a0.height == 0
        || crate::render::is_still_path(&a0.path)
        || a0.path.ends_with(".kimopx")
    {
        return Err("native shot plate requires timed original picture media".into());
    }
    let pin = p.editorial.pinned_media.get(asset).ok_or(
        "explicit original media SHA pin required before verified native shot plate turnover",
    )?;
    let source = crate::media_pins::resolved_original(p, a0)?;
    let fp = crate::proxy::fingerprint(&source)?;
    crate::media_pins::verify_fingerprint(p, asset, &fp)?;
    let rate = requested_rate(p, &json!({}))?;
    let exact_fps = rate.num as f64 / rate.den as f64;
    if !(1. ..=120.).contains(&exact_fps)
        || (p.fps - exact_fps).abs() > 4. * f64::EPSILON * exact_fps
        || rate.num > 120_000
        || rate.den > 1001
    {
        return Err("native ordinal plate requires exact supported project rate 1..120 fps".into());
    }
    let record_start = project_frame(c.start, rate)?;
    let source_in = project_frame(c.in_point, rate)?;
    let count = project_frame(c.duration, rate)?;
    let before = integer_arg(a, "handle_frames_before", 0, MAX_HANDLE as u64)? as usize;
    let after = integer_arg(a, "handle_frames_after", 0, MAX_HANDLE as u64)? as usize;
    let max = match a.get("max_output_mib") {
        None => 4096u64,
        Some(_) => integer_arg(a, "max_output_mib", 16, 32768)?,
    } << 20;
    let target = package::destination(str_arg(a, "output_dir")?)?;
    let deadline = Instant::now()
        .checked_add(Duration::from_secs(crate::guard::limits().export_timeout_s))
        .ok_or("plate deadline overflow")?;
    let meta = header(&source, deadline)?;
    let vid = streams(&meta, "video")?;
    if vid.len() != 1 {
        return Err("native plate requires exactly one timed original video stream".into());
    }
    let r = raster(&vid[0])?;
    let n = native(&source, &vid[0], &r, deadline)?;
    // Avoid an ambiguous source-in interpretation for shifted media/edit
    // list origins. Preserve the original's timecode tag separately.
    if n.pts[0] != 0
        || int(&vid[0]["start_pts"]) != Some(0)
        || meta["format"]["start_time"]
            .as_str()
            .and_then(|v| v.parse::<f64>().ok())
            != Some(0.)
    {
        return Err("shot plate requires zero native video and container start timestamp; no origin reinterpretation".into());
    }
    let x = extent(&n, rate, record_start, source_in, count, before, after)?;
    let plate_count = x.plate_out - x.plate_in;
    let evidence_bytes = n
        .pts
        .len()
        .checked_mul(1024)
        .and_then(|b| plate_count.checked_mul(768).and_then(|c| b.checked_add(c)))
        .and_then(|b| {
            x.record_map
                .len()
                .checked_mul(256)
                .and_then(|c| b.checked_add(c))
        })
        .ok_or("plate verification memory bound overflow")?;
    crate::resource_limits::reserve(evidence_bytes)?;
    let (htb, source_hashes) = hashes(&source, &r.pix_fmt, deadline)?;
    verify_input(&n, htb, &source_hashes)?;
    if crate::proxy::stamp(&source)? != fp.stamp {
        return Err("original changed during plate preflight".into());
    }
    let st = stage(&target)?;
    let movie = st.0.join("plate.mov");
    let manifest = st.0.join("plate-map.json");
    let mut cmd = ffmpeg(&source);
    // Trim native presentation ORDINALS, assign one project-rate plate tick
    // per input ordinal, then encode. The source's original VFR presentation
    // intervals remain in the sidecar, NOT interpreted as the plate clock.
    // No fps resampling, cloned padding, gap filling or interpolation:
    // original decoded ordinals pass through once with reassigned timestamps.
    // Any encoder/container that cannot preserve the exact terminal duration
    // or picture count is refused by the output framehash/clock verification.
    let vf = format!(
        "trim=start_frame={}:end_frame={},settb=expr={}/{},setpts=N",
        x.plate_in, x.plate_out, rate.den, rate.num
    );
    // The muxer must know the duration of the final encoded packet. With
    // timestamp-only passthrough x264 can emit a zero terminal packet
    // duration (observed at 24000/1001); MOV then hides that final sample
    // through its edit list. Author exactly one project-frame packet duration
    // in the encoder's packet time base, without changing PTS/DTS or pixels.
    // rate is already positive, reduced, and bounded above. The integer
    // stream-duration and per-decoded-picture PTS/duration/hash checks below
    // remain authoritative, so an unsupported muxer/BSF still fails closed.
    let packet_duration = format!("setts=duration=round({}/({}*TB))", rate.den, rate.num);
    cmd.args([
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
        &format!("+{}", r.pix_fmt),
        "-bsf:v",
        &packet_duration,
    ]);
    r.color_args(&mut cmd)?;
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
        &rate.num.to_string(),
        "-fs",
        &max.to_string(),
        "-f",
        "mov",
    ])
    .arg(&movie);
    capture_bounded(&mut cmd, 4096, deadline)?;
    let output_fp = crate::proxy::fingerprint(&movie)?;
    if output_fp.stamp.bytes == 0 || output_fp.stamp.bytes > max {
        return Err("plate output exceeded configured file size limit".into());
    }
    let out = header(&movie, deadline)?;
    let ov = streams(&out, "video")?;
    if ov.len() != 1
        || ov[0]["codec_name"] != "h264"
        || raster(&ov[0])? != r
        || out["streams"].as_array().is_none_or(|v| v.len() != 1)
    {
        return Err("verified plate changed raster/color/pixel layout or unexpectedly included another stream".into());
    }
    let ot = clock(&ov[0])?;
    if !pos(&ov[0]["duration_ts"]).is_some_and(|dur| {
        ot.equal_ticks(
            dur,
            Rat {
                num: rate.den,
                den: rate.num,
            },
            plate_count as i64,
        )
    }) {
        return Err("plate container duration differs from exact ordinal rate".into());
    }
    let (otb, output) = hashes(&movie, &r.pix_fmt, deadline)?;
    let runs: Vec<_> = (0..plate_count)
        .map(|i| Run {
            output_in: i,
            output_out_exclusive: i + 1,
            source_ordinal: x.plate_in + i,
        })
        .collect();
    verify_output(rate, plate_count, &runs, &source_hashes, otb, &output)?;
    let plates: Vec<_> = (x.plate_in..x.plate_out)
        .map(|i| PlateFrame {
            plate_index: i - x.plate_in,
            plate_frame: FRAME_BASE + i as i64 - x.shot_in as i64,
            source_ordinal: i,
            source_pts: n.pts[i],
            source_interval_end_pts: n.pts.get(i + 1).copied().unwrap_or(n.end),
            decoded_sha256: source_hashes[i].hash.clone(),
        })
        .collect();
    let original_name = source
        .file_name()
        .and_then(|s| s.to_str())
        .ok_or("original basename is not UTF8")?;
    // Build bounded groups separately: one deeply recursive json! invocation
    // can exceed rustc's macro expansion limit as the manifest evolves.
    let scope = json!({"raw_source_only":true,"clip_effects_not_applied":c.effects.len(),"clip_mask_not_applied":c.mask.is_some(),"incoming_transition_not_applied":c.transition_in.is_some(),"project_transforms_and_grade_not_applied":true,"audio_streams_omitted":streams(&meta,"audio")?.len(),"ancillary_streams_omitted":outbound_ancillary(&meta)?,"ancillary_camera_metadata_not_carried":true,"alpha_pixel_formats_unsupported":true});
    let mut manifest_value = json!({"schema":"kimo.native-shot-plate.1","clip_id":id,"track_id":track.id,"asset_id":asset,"original_basename":original_name,"original_sha256":pin.sha256,"original_bytes":pin.bytes,"source_time_base":n.tb,"source_origin_pts":0,"source_out_exclusive_pts":n.end,"native_picture_count":n.pts.len(),"source_timecode_tag":vid[0]["tags"]["timecode"],"container_timecode_tag":meta["format"]["tags"]["timecode"],"project_rate":rate});
    let record = json!({"record_start_frame":record_start,"record_out_exclusive_frame":record_start+count,"source_in_project_frame":source_in,"source_out_exclusive_project_frame":source_in+count,"shot_native_ordinal_in":x.shot_in,"shot_native_ordinal_out_exclusive":x.shot_out,"handle_frames_before":before,"handle_frames_after":after,"plate_first_frame_number":FRAME_BASE-before as i64,"shot_in_plate_frame_number":FRAME_BASE,"shot_out_exclusive_plate_frame_number":FRAME_BASE+(x.shot_out-x.shot_in)as i64,"plate_frames":plates,"record_frame_map":x.record_map});
    let delivery = json!({"plate_rate":rate,"plate_clock":"uniform native ordinal frame-number sequence at project rate, not VFR playback or CFR conform","original_clock":"each native picture preserves its rational original presentation interval in this manifest","decoded_picture":r,"output_file":"plate.mov","output_sha256":output_fp.sha256,"output_bytes":output_fp.stamp.bytes,"verification":"each selected native decoded picture exactly once; SHA-256 raw sample bytes, exact rational output PTS/duration and color tags verified","scope":scope});
    let object = manifest_value.as_object_mut().expect("literal manifest object");
    object.extend(record.as_object().expect("literal record object").clone());
    object.extend(delivery.as_object().expect("literal delivery object").clone());
    let mut f = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&manifest)
        .map_err(|e| e.to_string())?;
    serde_json::to_writer_pretty(&mut f, &manifest_value).map_err(|e| e.to_string())?;
    f.sync_all().map_err(|e| e.to_string())?;
    drop(f);
    std::fs::OpenOptions::new()
        .write(true)
        .open(&movie)
        .map_err(|e| e.to_string())?
        .sync_all()
        .map_err(|e| e.to_string())?;
    let manifest_fp = crate::proxy::fingerprint(&manifest)?;
    if manifest_fp.stamp.bytes > 32 << 20 {
        return Err("plate manifest exceeds 32 MiB bound".into());
    }
    // Reconfirm full original identity after all requested pictures were
    // decoded and verified; do not publish a stale metadata-only proof.
    let source_again = crate::proxy::fingerprint(&source)?;
    let output_again = crate::proxy::fingerprint(&movie)?;
    if source_again.stamp != fp.stamp
        || source_again.sha256 != fp.sha256
        || output_again.stamp != output_fp.stamp
        || output_again.sha256 != output_fp.sha256
    {
        return Err("source or verified staged plate changed before publication".into());
    }
    package::sync_dir(&st.0)?;
    crate::guard::check();
    package::publish(&st.0, &target)?;
    let parent_synced = cfg!(unix)
        && target
            .parent()
            .is_some_and(|parent| package::sync_dir(parent).is_ok());
    Ok(
        json!({"directory":target,"plate":target.join("plate.mov"),"manifest":target.join("plate-map.json"),"manifest_sha256":manifest_fp.sha256,"plate_sha256":output_fp.sha256,"bytes":output_fp.stamp.bytes,"verified_native_pictures":plate_count,"record_frames":count,"shot_native_pictures":x.shot_out-x.shot_in,"handle_frames_before":before,"handle_frames_after":after,"plate_first_frame_number":FRAME_BASE-before as i64,"shot_in_plate_frame_number":FRAME_BASE,"plate_rate":rate,"project_changed":false,"parent_directory_sync":parent_synced,"note":"Lossless raw original plate with native picture interval/record map in manifest. The MOV is an ordinal frame-number sequence at project rate, not source VFR playback or a conformed/rendered edit. Audio, alpha formats, transforms, effects and ancillary camera metadata are not delivered."}),
    )
}
fn outbound_ancillary(meta: &Value) -> Result<usize, String> {
    Ok(meta["streams"]
        .as_array()
        .ok_or("original stream list missing")?
        .iter()
        .filter(|v| v["codec_type"] != "video" && v["codec_type"] != "audio")
        .count())
}
pub(super) fn command() -> Command {
    Command{name:"export_native_shot_plate",mutates:false,description:"Export a pinned shot's exact native decoded picture ordinals and explicit native handles as a lossless all-intra MOV. Exact source PTS intervals and record-frame to plate-number mapping in a sidecar. Plate is an ordinal sequence at project rate, not VFR playback or the rendered edit. Raw forward 1x timed picture only, no audio/alpha/transform/effect output; unsupported input fails closed. Publishes a new verified directory without overwrite.",schema:obj(vec![("clip_id",s("explicit top-level pinned original media clip")),("output_dir",s("new absolute local output directory; existing parent")),("handle_frames_before",json!({"type":"integer","minimum":0,"maximum":1000,"description":"whole unused native picture ordinals before the selected source interval"})),("handle_frames_after",json!({"type":"integer","minimum":0,"maximum":1000,"description":"whole unused native picture ordinals after the selected source interval"})),("raw_source_only",json!({"type":"boolean","description":"must explicitly be true: only raw original picture samples; no rendered clip effects, transforms, composite or audio"})),("max_output_mib",json!({"type":"integer","minimum":16,"maximum":32768,"default":4096}))],&["clip_id","output_dir","handle_frames_before","handle_frames_after","raw_source_only"]),run}
}
