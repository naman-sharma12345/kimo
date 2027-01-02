//! Verified facility-return ingestion for the native ordinal plate profile.
//! Original plate and facility EXR bytes are retained, with a separately
//! verified working-linear record project and exact native-frame placement.
use super::*;
#[path = "returned/native_composite.rs"]
pub(super) mod native_composite;
#[path = "returned/native_solve.rs"]
pub(super) mod native_solve;
use crate::{
    deps::{DepRecord, Sha256},
    media_pins::Pin,
    model::{Asset, Audio, Clip, Project, Source, TimeMode, Track},
};
use serde::Deserialize;
use std::{
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    sync::Arc,
};
const MAX_RETURN: usize = 2048;
const MAX_RECORD: usize = 20_000;
const MAX_JSON: usize = 32 << 20;
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
struct Clock {
    num: i64,
    den: i64,
}
impl Clock {
    fn rat(self) -> Result<Rat, String> {
        let r = Rat::new(self.num, self.den)?;
        if r.num != self.num || r.den != self.den {
            return Err("packet clock must be canonical rational".into());
        }
        Ok(r)
    }
}
#[derive(Debug, Deserialize)]
struct OriginalPlate {
    schema: String,
    clip_id: String,
    track_id: String,
    asset_id: String,
    original_sha256: String,
    original_bytes: u64,
    source_time_base: Clock,
    source_origin_pts: i64,
    source_out_exclusive_pts: i64,
    native_picture_count: usize,
    project_rate: Clock,
    record_start_frame: i64,
    record_out_exclusive_frame: i64,
    source_in_project_frame: i64,
    source_out_exclusive_project_frame: i64,
    shot_native_ordinal_in: usize,
    shot_native_ordinal_out_exclusive: usize,
    handle_frames_before: usize,
    handle_frames_after: usize,
    plate_first_frame_number: i64,
    shot_in_plate_frame_number: i64,
    shot_out_exclusive_plate_frame_number: i64,
    plate_frames: Vec<PlateRow>,
    record_frame_map: Vec<RecordRow>,
    plate_rate: Clock,
    decoded_picture: Value,
    output_file: String,
    output_sha256: String,
    output_bytes: u64,
    scope: Value,
}
#[derive(Debug, Deserialize, Serialize)]
struct PlateRow {
    plate_index: usize,
    plate_frame: i64,
    source_ordinal: usize,
    source_pts: i64,
    source_interval_end_pts: i64,
    decoded_sha256: String,
}
#[derive(Debug, Deserialize, Serialize)]
struct RecordRow {
    record_frame: i64,
    source_project_frame: i64,
    source_ordinal: usize,
    plate_index: usize,
    plate_frame: i64,
}
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Facility {
    schema: String,
    plate_manifest_sha256: String,
    plate_movie_sha256: String,
    source_clip_id: String,
    source_asset_id: String,
    source_original_sha256: String,
    facility_shot_id: String,
    facility_version: String,
    width: u32,
    height: u32,
    color: Color,
    frames: Vec<FacilityRow>,
}
#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Color {
    transfer: String,
    gamut: usize,
    reference_white: f64,
    alpha: Alpha,
}
#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum Alpha {
    Straight,
    Associated,
}
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct FacilityRow {
    plate_frame: i64,
    source_ordinal: usize,
    sha256: String,
    bytes: u64,
}
#[derive(Debug, Serialize)]
struct ReturnRow {
    plate_frame: i64,
    source_ordinal: usize,
    facility_exr: String,
    facility_exr_sha256: String,
    facility_exr_bytes: u64,
    working_file: String,
    working_file_sha256: String,
    working_file_bytes: u64,
    decoded_straight_rgba_sha256: String,
    asset_id: String,
}
#[derive(Debug, Serialize)]
struct PlacedRun {
    record_start_frame: i64,
    record_out_exclusive_frame: i64,
    plate_frame: i64,
    asset_id: String,
    clip_id: String,
}
pub(super) fn sha_ok(s: &str) -> bool {
    s.len() == 64
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}
pub(super) fn label_ok(s: &str) -> bool {
    !s.is_empty() && s.len() <= 128 && !s.chars().any(char::is_control)
}
pub(super) fn input_dir(s: &str) -> Result<PathBuf, String> {
    let p = Path::new(s);
    if !p.is_absolute() || s.len() > 4096 {
        return Err("return requires explicit absolute local input directory".into());
    }
    let m = fs::symlink_metadata(p).map_err(|e| e.to_string())?;
    if !m.is_dir() || m.file_type().is_symlink() {
        return Err("return input directory must be a real directory".into());
    }
    p.canonicalize().map_err(|e| e.to_string())
}
pub(super) fn member(root: &Path, name: &str) -> Result<PathBuf, String> {
    let p = root.join(name);
    let m = fs::symlink_metadata(&p)
        .map_err(|e| format!("missing required return member '{name}': {e}"))?;
    if !m.is_file() || m.file_type().is_symlink() {
        return Err(format!(
            "return member '{name}' must be a regular nonsymlink file"
        ));
    }
    let c = p.canonicalize().map_err(|e| e.to_string())?;
    if c.parent() != Some(root) {
        return Err("return member escapes admitted local directory".into());
    }
    Ok(c)
}
pub(super) fn open_regular(path: &Path) -> Result<File, String> {
    // A malicious changed local name must not block on a FIFO after the
    // regular-member preflight, or follow a new symlink on Unix. The open
    // handle itself is checked on every supported platform.
    #[cfg(unix)]
    let file = {
        use std::os::unix::fs::OpenOptionsExt;
        OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(path)
            .map_err(|e| e.to_string())?
    };
    #[cfg(not(unix))]
    let file = File::open(path).map_err(|e| e.to_string())?;
    if !file.metadata().map_err(|e| e.to_string())?.is_file() {
        return Err("return input handle must be a regular file".into());
    }
    Ok(file)
}
pub(super) fn read_reviewed(path: &Path, expected: &str) -> Result<Vec<u8>, String> {
    if !sha_ok(expected) {
        return Err("expected reviewed manifest SHA-256 must be 64 lower-case hex digits".into());
    }
    let before = crate::proxy::stamp(path)?;
    if before.bytes == 0 || before.bytes > MAX_JSON as u64 {
        return Err("reviewed manifest is empty or exceeds 32 MiB".into());
    }
    crate::resource_limits::reserve((before.bytes as usize).saturating_mul(5))?;
    let mut bytes = Vec::new();
    open_regular(path)?
        .take(MAX_JSON as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.len() as u64 != before.bytes
        || crate::proxy::stamp(path)? != before
        || crate::deps::sha256_hex(&bytes) != expected
    {
        return Err("reviewed manifest content identity mismatch".into());
    }
    Ok(bytes)
}
pub(super) fn add_bytes(total: &mut u64, bytes: u64, cap: u64) -> Result<(), String> {
    *total = total
        .checked_add(bytes)
        .ok_or("return storage byte count overflow")?;
    if *total > cap {
        return Err("verified return exceeds declared max_output_mib storage bound".into());
    }
    Ok(())
}
pub(super) fn write_bytes(path: &Path, data: &[u8]) -> Result<String, String> {
    let mut f = OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(path)
        .map_err(|e| e.to_string())?;
    f.write_all(data).map_err(|e| e.to_string())?;
    f.sync_all().map_err(|e| e.to_string())?;
    drop(f);
    let expected = crate::deps::sha256_hex(data);
    let fp = crate::proxy::fingerprint(path)?;
    if fp.sha256 != expected || fp.stamp.bytes != data.len() as u64 {
        return Err("staged return file digest verification failed".into());
    }
    Ok(expected)
}
pub(super) fn copy_verified(
    src: &Path,
    dst: &Path,
    bytes: u64,
    digest: &str,
) -> Result<(), String> {
    if bytes == 0 || !sha_ok(digest) {
        return Err("return member needs full nonempty reviewed byte identity".into());
    }
    let before = crate::proxy::stamp(src)?;
    if before.bytes != bytes {
        return Err("return member byte count differs from reviewed identity".into());
    }
    let mut f = open_regular(src)?;
    let mut out = OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(dst)
        .map_err(|e| e.to_string())?;
    let mut sha = Sha256::new();
    let mut count = 0u64;
    let mut buf = vec![0u8; 1 << 20];
    loop {
        crate::guard::check();
        let n = f.read(&mut buf).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        count = count
            .checked_add(n as u64)
            .ok_or("return member size overflow")?;
        if count > bytes {
            return Err("return member grew beyond reviewed byte count".into());
        }
        sha.update(&buf[..n]);
        out.write_all(&buf[..n]).map_err(|e| e.to_string())?;
    }
    if count != bytes || sha.finish_hex() != digest || crate::proxy::stamp(src)? != before {
        return Err("return member content identity mismatch while copying".into());
    }
    out.sync_all().map_err(|e| e.to_string())?;
    drop(out);
    let got = crate::proxy::fingerprint(dst)?;
    if got.sha256 != digest || got.stamp.bytes != bytes {
        return Err("staged copied return member content identity mismatch".into());
    }
    Ok(())
}
fn cmp_tick(tb: Rat, native: i64, rate: Rat, project: i64) -> std::cmp::Ordering {
    (native as i128 * tb.num as i128 * rate.num as i128)
        .cmp(&(project as i128 * rate.den as i128 * tb.den as i128))
}
fn contains_tick(row: &PlateRow, tb: Rat, rate: Rat, project: i64) -> bool {
    !cmp_tick(tb, row.source_pts, rate, project).is_gt()
        && cmp_tick(tb, row.source_interval_end_pts, rate, project).is_gt()
}
fn validate_plate(p: &OriginalPlate) -> Result<(Rat, u32, u32), String> {
    if p.schema != "kimo.native-shot-plate.1"
        || p.output_file != "plate.mov"
        || p.scope["raw_source_only"] != true
        || !sha_ok(&p.original_sha256)
        || !sha_ok(&p.output_sha256)
        || p.original_bytes == 0
        || p.output_bytes == 0
        || !label_ok(&p.clip_id)
        || !label_ok(&p.asset_id)
        || !label_ok(&p.track_id)
    {
        return Err("invalid original native shot plate identity/profile".into());
    }
    let rate = p.project_rate.rat()?;
    let tb = p.source_time_base.rat()?;
    let fps = rate.num as f64 / rate.den as f64;
    if p.plate_rate != p.project_rate
        || !(1. ..=120.).contains(&fps)
        || rate.num > 120_000
        || rate.den > 1001
        || p.source_origin_pts != 0
        || p.source_out_exclusive_pts <= 0
    {
        return Err("invalid original rational plate/source clock".into());
    }
    let w = pos(&p.decoded_picture["w"])
        .and_then(|x| u32::try_from(x).ok())
        .ok_or("original plate width missing")?;
    let h = pos(&p.decoded_picture["h"])
        .and_then(|x| u32::try_from(x).ok())
        .ok_or("original plate height missing")?;
    if p.decoded_picture["sar"] != "1:1"
        || u64::from(w) * u64::from(h)
            > crate::guard::limits()
                .max_pixels
                .min(crate::resource_limits::current().max_pixels)
    {
        return Err(
            "returned VFX profile requires original explicitly square-pixel bounded raster".into(),
        );
    }
    let n = p.plate_frames.len();
    let nr = p.record_frame_map.len();
    if n == 0
        || n > MAX_RETURN
        || nr == 0
        || nr > MAX_RECORD
        || p.native_picture_count == 0
        || p.native_picture_count > MAX_FRAMES
    {
        return Err("return plate/record count outside bounded profile".into());
    }
    let si = p.shot_native_ordinal_in;
    let so = p.shot_native_ordinal_out_exclusive;
    let before = p.handle_frames_before;
    let after = p.handle_frames_after;
    let first = si
        .checked_sub(before)
        .ok_or("invalid original left handle extent")?;
    let end = so
        .checked_add(after)
        .filter(|x| *x <= p.native_picture_count)
        .ok_or("invalid original right handle extent")?;
    if si >= so
        || before > 1000
        || after > 1000
        || end.checked_sub(first) != Some(n)
        || p.plate_first_frame_number != 1001 - before as i64
        || p.shot_in_plate_frame_number != 1001
        || p.shot_out_exclusive_plate_frame_number != 1001 + (so - si) as i64
    {
        return Err("original plate native handle/frame number mapping inconsistent".into());
    }
    for (i, row) in p.plate_frames.iter().enumerate() {
        crate::guard::check();
        if row.plate_index != i
            || row.plate_frame != p.plate_first_frame_number + i as i64
            || row.source_ordinal != first + i
            || row.source_pts < 0
            || row.source_interval_end_pts <= row.source_pts
            || row.source_interval_end_pts > p.source_out_exclusive_pts
            || !sha_ok(&row.decoded_sha256)
            || p.plate_frames
                .get(i + 1)
                .is_some_and(|x| row.source_interval_end_pts != x.source_pts)
        {
            return Err(
                "original plate native ordinal/presentation interval mapping inconsistent".into(),
            );
        }
    }
    if (first == 0) != (p.plate_frames[0].source_pts == 0)
        || (end == p.native_picture_count)
            != (p.plate_frames[n - 1].source_interval_end_pts == p.source_out_exclusive_pts)
    {
        return Err("original plate source origin/terminal extent claim inconsistent".into());
    }
    if p.record_start_frame < 0
        || p.source_in_project_frame < 0
        || p.record_start_frame.checked_add(nr as i64) != Some(p.record_out_exclusive_frame)
        || p.source_in_project_frame.checked_add(nr as i64)
            != Some(p.source_out_exclusive_project_frame)
        || p.record_out_exclusive_frame as f64 / fps > crate::guard::limits().max_duration_s
    {
        return Err("original plate record/source clock range inconsistent".into());
    }
    let left = &p.plate_frames[before];
    let right = &p.plate_frames[before + so - si - 1];
    if !contains_tick(left, tb, rate, p.source_in_project_frame)
        || !cmp_tick(
            tb,
            right.source_pts,
            rate,
            p.source_out_exclusive_project_frame,
        )
        .is_lt()
        || cmp_tick(
            tb,
            right.source_interval_end_pts,
            rate,
            p.source_out_exclusive_project_frame,
        )
        .is_lt()
    {
        return Err(
            "original shot half-open source interval does not match native pictures".into(),
        );
    }
    for (i, row) in p.record_frame_map.iter().enumerate() {
        let pic = p
            .plate_frames
            .get(row.plate_index)
            .ok_or("record map plate index outside native extent")?;
        if row.record_frame != p.record_start_frame + i as i64
            || row.source_project_frame != p.source_in_project_frame + i as i64
            || row.source_ordinal != pic.source_ordinal
            || row.plate_frame != pic.plate_frame
            || row.source_ordinal < si
            || row.source_ordinal >= so
            || !contains_tick(pic, tb, rate, row.source_project_frame)
        {
            return Err(
                "original plate record sample mapping disagrees with native presentation interval"
                    .into(),
            );
        }
    }
    Ok((rate, w, h))
}
fn validate_facility(
    f: &Facility,
    p: &OriginalPlate,
    plate_digest: &str,
    w: u32,
    h: u32,
) -> Result<(), String> {
    if f.schema != "kimo.native-shot-return.1"
        || f.plate_manifest_sha256 != plate_digest
        || f.plate_movie_sha256 != p.output_sha256
        || f.source_clip_id != p.clip_id
        || f.source_asset_id != p.asset_id
        || f.source_original_sha256 != p.original_sha256
        || !label_ok(&f.facility_shot_id)
        || !label_ok(&f.facility_version)
    {
        return Err(
            "facility return references different or invalid original shot provenance".into(),
        );
    }
    if f.width != w
        || f.height != h
        || f.color.transfer != "scene_linear"
        || f.color.gamut > 4
        || !f.color.reference_white.is_finite()
        || !(1. ..=10_000.).contains(&f.color.reference_white)
    {
        return Err("facility return needs original raster and explicit supported scene-linear gamut/reference white/alpha".into());
    }
    if f.frames.len() != p.plate_frames.len() {
        return Err(
            "facility return must provide every native plate frame including handles".into(),
        );
    }
    for (r, original) in f.frames.iter().zip(&p.plate_frames) {
        if r.plate_frame != original.plate_frame
            || r.source_ordinal != original.source_ordinal
            || r.bytes == 0
            || !sha_ok(&r.sha256)
        {
            return Err(
                "facility frame identity/order differs from the original exact native ordinal map"
                    .into(),
            );
        }
    }
    Ok(())
}
// A reviewed byte digest is identity, not a safe media type. Native turnover
// owns the fixed MOV container; never auto-probe a copied input that could be
// an external-reference playlist or permit QuickTime data-reference following.
fn native_plate_input_options(cmd: &mut Process) -> &mut Process {
    cmd.args(["-protocol_whitelist", "file", "-f", "mov", "-enable_drefs", "0", "-use_absolute_path", "0"])
}
pub(super) fn native_plate_header(path: &Path, deadline: Instant) -> Result<Value, String> {
    let cap = 1 << 20;
    let mut cmd = Process::new("ffprobe");
    cmd.args(["-v", "error", "-threads", "2"]);
    native_plate_input_options(&mut cmd).args(["-show_streams", "-show_format", "-of", "json", "-i"]).arg(path);
    crate::resource_limits::reserve(cap * 4)?;
    let data = capture_bounded(&mut cmd, cap, deadline).map_err(|e| format!("native verified MOV probe refused: {e}"))?;
    serde_json::from_slice(&data).map_err(|e| format!("invalid native verified MOV probe: {e}"))
}
pub(super) fn native_plate_ffmpeg(path: &Path) -> Process {
    let mut cmd = Process::new("ffmpeg");
    cmd.args(["-v", "error", "-nostdin", "-copyts", "-noautorotate", "-threads", "2"]);
    native_plate_input_options(&mut cmd).arg("-i").arg(path);
    cmd
}
fn verify_original_movie(
    path: &Path,
    p: &OriginalPlate,
    rate: Rat,
    deadline: Instant,
) -> Result<(), String> {
    let meta = native_plate_header(path, deadline)?;
    let vid = streams(&meta, "video")?;
    if vid.len() != 1
        || meta["streams"].as_array().is_none_or(|x| x.len() != 1)
        || vid[0]["codec_name"] != "h264"
        || serde_json::to_value(raster(&vid[0])?).map_err(|e| e.to_string())? != p.decoded_picture
    {
        return Err(
            "original verified plate movie stream/raster/color differs from manifest".into(),
        );
    }
    let tick = Rat::new(rate.den, rate.num)?;
    let clock = clock(&vid[0])?;
    if !pos(&vid[0]["duration_ts"])
        .is_some_and(|d| clock.equal_ticks(d, tick, p.plate_frames.len() as i64))
    {
        return Err("original plate movie duration differs from manifest".into());
    }
    let pix = p.decoded_picture["pix_fmt"]
        .as_str()
        .ok_or("original plate pixel format missing")?;
    let (tb, got) = hashes_with_input(native_plate_ffmpeg(path), pix, deadline)?;
    if got.len() != p.plate_frames.len() {
        return Err("original plate movie decoded picture count differs from manifest".into());
    }
    for (i, (g, row)) in got.iter().zip(&p.plate_frames).enumerate() {
        if g.hash != row.decoded_sha256
            || !tb.equal_ticks(g.pts, tick, i as i64)
            || !tb.equal_ticks(g.dur, tick, 1)
        {
            return Err(format!(
                "original plate movie decoded hash/clock mismatch at ordinal {i}"
            ));
        }
    }
    Ok(())
}
pub(super) fn frame_name(number: i64, suffix: &str) -> String {
    format!("frame-{number:06}.{suffix}")
}
fn clip(p: &mut Project, asset: String, row: &RecordRow, count: usize, rate: Rat) -> Clip {
    let id = p.gen_id("clip");
    let seconds = |n: i64| n as f64 * rate.den as f64 / rate.num as f64;
    Clip {
        id,
        source: Source::Media { asset },
        start: seconds(row.record_frame),
        duration: seconds(count as i64),
        in_point: 0.,
        speed: 1.,
        speed_curve: None,
        analytic_speed_curve: None,
        time_remap: None,
        speed_blend: Default::default(),
        props: crate::model::default_props(),
        effects: vec![],
        grade_graph: None,
        blend: "normal".into(),
        mask: None,
        time_mode: TimeMode::Normal,
        reverse_picture: None,
        native_vfr_timewarp: None,
        corners: None,
        audio: Audio::default(),
        motion_blur: 0.,
        echo: None,
        motion_path: None,
        posterize_fps: 0.,
        text_fx: None,
        parent: None,
        inherit: Default::default(),
        name: Some(format!("VFX plate {}", row.plate_frame)),
        role: Some("vfx_return".into()),
        tags: vec![format!("plate_frame:{}", row.plate_frame)],
        transition_in: None,
    }
}
fn run(_s: &mut Session, a: &Value) -> Result<Value, String> {
    use crate::ext::verified_project_package as package;
    let original = input_dir(str_arg(a, "plate_directory")?)?;
    let facility = input_dir(str_arg(a, "return_directory")?)?;
    let target = package::destination(str_arg(a, "output_dir")?)?;
    if original == facility || target.starts_with(&original) || target.starts_with(&facility) {
        return Err(
            "original plate, facility return and new output must remain separate directories"
                .into(),
        );
    }
    let plate_digest = str_arg(a, "plate_manifest_sha256")?;
    let facility_digest = str_arg(a, "return_manifest_sha256")?;
    let original_manifest = member(&original, "plate-map.json")?;
    let facility_manifest = member(&facility, "return-manifest.json")?;
    let pb = read_reviewed(&original_manifest, plate_digest)?;
    let fb = read_reviewed(&facility_manifest, facility_digest)?;
    let p: OriginalPlate =
        serde_json::from_slice(&pb).map_err(|e| format!("invalid original plate manifest: {e}"))?;
    let f: Facility = serde_json::from_slice(&fb)
        .map_err(|e| format!("invalid facility return manifest: {e}"))?;
    let (rate, w, h) = validate_plate(&p)?;
    validate_facility(&f, &p, plate_digest, w, h)?;
    let max = match a.get("max_output_mib") {
        None => 4096,
        Some(x) => x
            .as_u64()
            .filter(|v| (16..=32768).contains(v))
            .ok_or("max_output_mib must be integer 16..32768")?,
    } << 20;
    let pixel_bytes = u64::from(w)
        .checked_mul(u64::from(h))
        .and_then(|n| n.checked_mul(16))
        .and_then(|n| n.checked_add(16))
        .ok_or("returned working frame byte count overflow")?;
    let mut total = 0u64;
    for n in [pb.len() as u64, fb.len() as u64, p.output_bytes] {
        add_bytes(&mut total, n, max)?
    }
    for row in &f.frames {
        add_bytes(&mut total, row.bytes, max)?;
        add_bytes(&mut total, pixel_bytes, max)?;
    }
    let admission = (f
        .frames
        .len()
        .checked_mul(4096)
        .and_then(|n| {
            p.record_frame_map
                .len()
                .checked_mul(256)
                .and_then(|x| n.checked_add(x))
        })
        .ok_or("return metadata budget overflow")?)
    .saturating_add((pixel_bytes as usize).saturating_mul(4));
    crate::resource_limits::reserve(admission)?;
    let deadline = Instant::now()
        .checked_add(Duration::from_secs(crate::guard::limits().timeout_s))
        .ok_or("return deadline overflow")?;
    let st = stage(&target)?;
    let od = st.0.join("original");
    let fd = st.0.join("facility");
    let md = st.0.join("media");
    for path in [&od, &fd, &md] {
        fs::create_dir(path).map_err(|e| e.to_string())?;
    }
    write_bytes(&od.join("plate-map.json"), &pb)?;
    write_bytes(&fd.join("return-manifest.json"), &fb)?;
    let movie = od.join("plate.mov");
    copy_verified(
        &member(&original, "plate.mov")?,
        &movie,
        p.output_bytes,
        &p.output_sha256,
    )?;
    verify_original_movie(&movie, &p, rate, deadline)?;
    if crate::proxy::fingerprint(&movie)?.sha256 != p.output_sha256 {
        return Err("staged original plate changed during verification".into());
    }
    let mut project = Project::fresh();
    project.name = format!("VFX return {} {}", f.facility_shot_id, f.facility_version);
    project.width = w;
    project.height = h;
    project.fps = rate.num as f64 / rate.den as f64;
    project.color_pipeline.enabled = true;
    project.color_pipeline.working_gamut = f.color.gamut;
    project.color_pipeline.input_gamut = f.color.gamut;
    project.color_pipeline.input_transfer = 0;
    project.color_pipeline.reference_white = f.color.reference_white;
    project.color_pipeline.validate()?;
    let mut returned = Vec::with_capacity(f.frames.len());
    for row in &f.frames {
        crate::guard::check();
        remaining(deadline)?;
        let name = frame_name(row.plate_frame, "exr");
        let dst = fd.join(&name);
        copy_verified(&member(&facility, &name)?, &dst, row.bytes, &row.sha256)?;
        let fr = crate::color::exr_channels::returned_beauty(
            &dst,
            (w as usize, h as usize),
            f.color.alpha == Alpha::Associated,
            f.color.gamut,
            f.color.reference_white,
            row.plate_frame,
            (rate.num, rate.den),
        )?;
        crate::color::frame::validate(&fr)?;
        let verified = crate::proxy::fingerprint(&dst)?;
        if verified.sha256 != row.sha256 || verified.stamp.bytes != row.bytes {
            return Err("staged facility EXR changed during native decode".into());
        }
        let bytes = crate::pixels::encode(&fr)?;
        if bytes.len() as u64 != pixel_bytes {
            return Err("normalized returned frame dimensions differ from original".into());
        }
        let straight_digest = crate::deps::sha256_hex(&bytes[16..]);
        let work = frame_name(row.plate_frame, "kimopx");
        let work_path = md.join(&work);
        let work_digest = write_bytes(&work_path, &bytes)?;
        // Independently decode staged working pixels and compare bits, not just
        // floating equality (including signed zero). Original EXR bytes remain.
        let decoded = crate::pixels::read(
            work_path
                .to_str()
                .ok_or("working return path is not UTF8")?,
        )?;
        if decoded.w != fr.w
            || decoded.h != fr.h
            || !decoded
                .d
                .iter()
                .zip(&fr.d)
                .all(|(a, b)| a.to_bits() == b.to_bits())
            || decoded.d.len() != fr.d.len()
        {
            return Err("normalized working return sample identity mismatch".into());
        }
        let asset_id = project.gen_id("asset");
        let rel = format!("media/{work}");
        let asset = Asset {
            id: asset_id.clone(),
            path: rel.clone(),
            width: w,
            height: h,
            duration: 0.,
            fps: 25.,
            origin: None,
            hash: None,
            kind: None,
            bin: None,
        };
        let pin = Pin {
            sha256: work_digest.clone(),
            bytes: pixel_bytes,
            extension: "kimopx".into(),
            width: w,
            height: h,
            duration: 0.,
            fps: 25.,
        };
        project.deps.get_or_insert_with(Default::default).insert(
            rel.clone(),
            DepRecord {
                kind: "image".into(),
                rel_path: rel.clone(),
                size: pixel_bytes,
                sha256: work_digest.clone(),
                hash_mode: "full".into(),
                status: "ok".into(),
                ..Default::default()
            },
        );
        project.editorial.pinned_media.insert(asset_id.clone(), pin);
        project.assets.insert(asset_id.clone(), asset);
        returned.push(ReturnRow {
            plate_frame: row.plate_frame,
            source_ordinal: row.source_ordinal,
            facility_exr: format!("facility/{name}"),
            facility_exr_sha256: row.sha256.clone(),
            facility_exr_bytes: row.bytes,
            working_file: rel,
            working_file_sha256: work_digest,
            working_file_bytes: pixel_bytes,
            decoded_straight_rgba_sha256: straight_digest,
            asset_id,
        });
    }
    let mut clips = Vec::new();
    let mut placed = Vec::new();
    let mut i = 0;
    while i < p.record_frame_map.len() {
        let row = &p.record_frame_map[i];
        let count = p.record_frame_map[i..]
            .iter()
            .take_while(|x| x.plate_index == row.plate_index)
            .count();
        let asset = returned[row.plate_index].asset_id.clone();
        let c = clip(&mut project, asset.clone(), row, count, rate);
        placed.push(PlacedRun {
            record_start_frame: row.record_frame,
            record_out_exclusive_frame: row.record_frame + count as i64,
            plate_frame: row.plate_frame,
            asset_id: asset,
            clip_id: c.id.clone(),
        });
        clips.push(Arc::new(c));
        i += count;
    }
    let tid = project.gen_id("track");
    project.tracks.push(Track {
        id: tid.clone(),
        clips,
        locked: false,
        muted: false,
        solo: false,
        name: "Verified facility return".into(),
    });
    crate::guard::check_project(&project, crate::guard::limits())?;
    let schema = crate::buildinfo::project_schema_version(&project);
    crate::buildinfo::validate_project_schema(&project, schema)?;
    #[derive(Serialize)]
    struct Saved<'a> {
        kimo: Option<Value>,
        #[serde(flatten)]
        project: &'a Project,
    }
    let project_bytes = serde_json::to_vec_pretty(&Saved {
        kimo: crate::buildinfo::saved_block_version(&mut None, schema),
        project: &project,
    })
    .map_err(|e| e.to_string())?;
    if project_bytes.len() > MAX_JSON {
        return Err("returned record project metadata exceeds 32 MiB".into());
    }
    add_bytes(&mut total, project_bytes.len() as u64, max)?;
    let project_digest = write_bytes(&st.0.join("record.kimo"), &project_bytes)?;
    let mut return_map = json!({"schema":"kimo.native-shot-return-package.1","plate_manifest_sha256":plate_digest,"plate_movie_sha256":p.output_sha256,"original_source_sha256":p.original_sha256,"source_asset_id":p.asset_id,"source_clip_id":p.clip_id,"source_track_id":p.track_id,"facility_manifest_sha256":facility_digest});
    return_map.as_object_mut().unwrap().extend(json!({"facility_shot_id":f.facility_shot_id,"facility_version":f.facility_version,"facility_color":f.color}).as_object().unwrap().clone());
    return_map.as_object_mut().unwrap().extend(json!({"working_color":{"domain":"scene_linear","gamut":f.color.gamut,"reference_white":f.color.reference_white,"alpha":"straight","sample_type":"float32","associated_input_unassociated":f.color.alpha==Alpha::Associated,"note":"no display view, transfer, gamut conversion, scale, interpolation or original-picture substitution; associated input unassociation is a declared float32 operation; original facility EXR bytes are retained"}}).as_object().unwrap().clone());
    return_map.as_object_mut().unwrap().extend(json!({"project_rate":rate,"record_start_frame":p.record_start_frame,"record_out_exclusive_frame":p.record_out_exclusive_frame,"record_project":"record.kimo","record_project_sha256":project_digest,"record_track_id":tid,"original_plate_manifest":"original/plate-map.json"}).as_object().unwrap().clone());
    return_map.as_object_mut().unwrap().extend(json!({"original_plate_movie":"original/plate.mov","facility_manifest":"facility/return-manifest.json","returned_frames":returned,"record_frame_map":p.record_frame_map,"placed_runs":placed,"original_visual_equivalence_claimed":false}).as_object().unwrap().clone());
    let map_bytes = serde_json::to_vec_pretty(&return_map).map_err(|e| e.to_string())?;
    if map_bytes.len() > MAX_JSON {
        return Err("return provenance map exceeds 32 MiB".into());
    }
    add_bytes(&mut total, map_bytes.len() as u64, max)?;
    let map_digest = write_bytes(&st.0.join("return-map.json"), &map_bytes)?;
    // The source manifests were explicit independently reviewed digests;
    // ensure their original local bytes still match immediately before publish.
    if crate::proxy::fingerprint(&original_manifest)?.sha256 != plate_digest
        || crate::proxy::fingerprint(&facility_manifest)?.sha256 != facility_digest
    {
        return Err("original reviewed return manifests changed before publication".into());
    }
    for path in [&od, &fd, &md, &st.0] {
        package::sync_dir(path)?;
    }
    crate::guard::check();
    remaining(deadline)?;
    package::publish(&st.0, &target)?;
    let parent_synced = cfg!(unix)
        && target
            .parent()
            .is_some_and(|p| package::sync_dir(p).is_ok());
    Ok(
        json!({"directory":target,"project":target.join("record.kimo"),"project_sha256":project_digest,"manifest":target.join("return-map.json"),"manifest_sha256":map_digest,"plate_manifest_sha256":plate_digest,"facility_manifest_sha256":facility_digest,"record_frames":p.record_frame_map.len(),"native_returned_frames":f.frames.len(),"placed_clips":project.tracks[0].clips.len(),"bytes":total,"project_changed":false,"parent_directory_sync":parent_synced,"note":"Verified original turnover and facility EXR bytes retained. Separate portable record project uses exact straight working-linear decoded returns at reviewed native/record mapping; no original project edits or asserted visual equivalence."}),
    )
}
pub(super) fn command() -> Command {
    Command{name:"ingest_native_shot_return",mutates:false,description:"Verify a facility's float EXR native shot return and publish its exact record-clock project without changing the original edit. Requires reviewed original and facility manifest SHA-256, every explicitly numbered native plate frame including handles, declared scene-linear gamut/white/alpha, exact raster and complete lossless data. Retains unchanged original/facility EXR bytes plus verified straight working-linear KIMOPX frames, project and provenance. New atomic directory; no retiming or overwrite.",schema:obj(vec![("plate_directory",s("original verified native shot plate directory")),("plate_manifest_sha256",s("reviewed exact original plate-map.json SHA-256")),("return_directory",s("facility return-manifest.json and explicitly numbered EXR frames directory")),("return_manifest_sha256",s("reviewed exact facility return-manifest.json SHA-256")),("output_dir",s("new separate absolute output directory with existing parent")),("max_output_mib",json!({"type":"integer","minimum":16,"maximum":32768,"default":4096}))],&["plate_directory","plate_manifest_sha256","return_directory","return_manifest_sha256","output_dir"]),run}
}
