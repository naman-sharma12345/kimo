//! Read-only, measured planar multiframe clean-plate assembly. A deliberately
//! narrow, reviewable lossless source/mask contract. No invented image content.
use super::*;
use crate::{effects::Frame, model::Source};
use std::{
    collections::BTreeSet,
    fs,
    io::Read,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};
#[path = "donor_plate/kernel.rs"]
mod kernel;
use kernel::Donor;

const MAX_PREFIX: usize = 512;
const MAX_SPAN: usize = 120;
const MAX_RETAINED: usize = 1024 * 1024 * 1024;

#[derive(Clone, serde::Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct MaskRef {
    pub(super) path: String,
    pub(super) sha256: String,
}
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct DonorRef {
    frame: usize,
    visibility: MaskRef,
}
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    fit_id: String,
    expect_source_sha256: String,
    target_frame: usize,
    region: MaskRef,
    donors: Vec<DonorRef>,
    min_visible_donors: usize,
    max_disagreement: f64,
    min_heldout: usize,
    max_heldout_p95_px: f64,
    path: String,
}
fn sha_ok(s: &str) -> bool {
    s.len() == 64
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}
pub(super) fn mask_schema() -> Value {
    json!({"type":"object","additionalProperties":false,"required":["path","sha256"],"properties":{"path":{"type":"string"},"sha256":{"type":"string","description":"Lowercase full SHA256 of exact KIMOPX01 mask bytes"}}})
}
pub(super) fn command() -> Command {
    let mut schema = obj(
        vec![
            (
                "fit_id",
                s("explicit fit ID bound to unchanged raw picture clip"),
            ),
            (
                "expect_source_sha256",
                s("full original file hash from track_features source_binding"),
            ),
            (
                "target_frame",
                json!({"type":"integer","minimum":0,"maximum":511,"description":"clip-local zero-based frame"}),
            ),
            ("region", mask_schema()),
            (
                "donors",
                json!({"type":"array","minItems":2,"maxItems":8,"items":{"type":"object","additionalProperties":false,"required":["frame","visibility"],"properties":{"frame":{"type":"integer","minimum":0,"maximum":511},"visibility":mask_schema()}}}),
            ),
            (
                "min_visible_donors",
                json!({"type":"integer","minimum":2,"maximum":8}),
            ),
            (
                "max_disagreement",
                json!({"type":"number","exclusiveMinimum":0,"maximum":16,"description":"absolute maximum channel difference in declared working linear RGB, also donor-vs-target collar"}),
            ),
            (
                "min_heldout",
                json!({"type":"integer","minimum":4,"maximum":1000}),
            ),
            (
                "max_heldout_p95_px",
                json!({"type":"number","minimum":0.01,"maximum":2.0}),
            ),
            (
                "path",
                s("new .exr destination; never overwrites an existing file"),
            ),
        ],
        &[
            "fit_id",
            "expect_source_sha256",
            "target_frame",
            "region",
            "donors",
            "min_visible_donors",
            "max_disagreement",
            "min_heldout",
            "max_heldout_p95_px",
            "path",
        ],
    );
    schema["additionalProperties"] = json!(false);
    Command{name:"assemble_planar_donor_plate",description:"Assemble a registered clean plate using only explicitly visible real donor pixels. Same SHA-bound forward native-size CFR FFV1 Matroska shot and reviewed measured plane; explicit binary KIMOPX01 region and donor visibility masks, with original SHA256 for each. Each nonzero bilinear tap must be visible; at least two distinct donors agree per pixel plus untouched target collar. Deterministic whole-RGB medoid, no synthesis or automatic occlusion inference. Writes verified lossless FLOAT RGBA EXR without clobber; no project edits. Held-out residuals and donor agreement are not physical truth.",mutates:false,schema,run}
}
/// One exact local reviewed mask. Symlink/reparse/FIFO replacement must
/// never lead to a blocking open or a different file interpretation after
/// the initial extent check. Track actual bytes from the regular handle;
/// compare both handle and current path after the bounded read.
#[derive(Debug, PartialEq, Eq)]
struct MaskStamp {
    bytes: u64,
    modified: std::time::SystemTime,
    #[cfg(unix)]
    device: u64,
    #[cfg(unix)]
    inode: u64,
    #[cfg(unix)]
    change: (i64, i64),
    #[cfg(windows)]
    created: u64,
}
fn mask_stamp(meta: &fs::Metadata, expected: u64) -> Result<MaskStamp, String> {
    if !meta.is_file() || meta.file_type().is_symlink() {
        return Err("donor mask must be a regular nonsymlink file".into());
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if meta.file_attributes() & 0x400 != 0 {
            return Err("donor mask refuses Windows reparse-point files".into());
        }
    }
    if meta.len() != expected {
        return Err("donor mask byte count differs from exact registered KIMOPX canvas".into());
    }
    #[cfg(unix)]
    use std::os::unix::fs::MetadataExt;
    #[cfg(windows)]
    use std::os::windows::fs::MetadataExt;
    Ok(MaskStamp {
        bytes: meta.len(),
        modified: meta
            .modified()
            .map_err(|e| format!("donor mask modified time: {e}"))?,
        #[cfg(unix)]
        device: meta.dev(),
        #[cfg(unix)]
        inode: meta.ino(),
        #[cfg(unix)]
        change: (meta.ctime(), meta.ctime_nsec()),
        #[cfg(windows)]
        created: meta.creation_time(),
    })
}
fn mask_path_stamp(path: &Path, expected: u64) -> Result<MaskStamp, String> {
    mask_stamp(
        &fs::symlink_metadata(path).map_err(|e| format!("inspect donor mask: {e}"))?,
        expected,
    )
}
fn open_mask_checked(path: &Path, before: &MaskStamp) -> Result<fs::File, String> {
    let mut opts = fs::OpenOptions::new();
    opts.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x00200000;
        const FILE_SHARE_READ: u32 = 1;
        opts.custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
            .share_mode(FILE_SHARE_READ);
    }
    let f = opts
        .open(path)
        .map_err(|e| format!("open donor mask regular handle: {e}"))?;
    if mask_stamp(&f.metadata().map_err(|e| e.to_string())?, before.bytes)? != *before
        || mask_path_stamp(path, before.bytes)? != *before
    {
        return Err("donor mask changed while opening reviewed regular handle".into());
    }
    Ok(f)
}
pub(super) fn read_reviewed_pixel_bytes(
    r: &MaskRef,
    w: usize,
    h: usize,
) -> Result<Vec<u8>, String> {
    if !sha_ok(&r.sha256) || !r.path.to_ascii_lowercase().ends_with(".kimopx") {
        return Err("donor plate masks require .kimopx and lowercase full SHA256".into());
    }
    let path = Path::new(&r.path);
    let n = w.checked_mul(h).ok_or("donor mask size overflow")?;
    let len = n
        .checked_mul(16)
        .and_then(|n| n.checked_add(16))
        .ok_or("donor mask size overflow")?;
    let before = mask_path_stamp(path, len as u64)?;
    let mut f = open_mask_checked(path, &before)?;
    crate::resource_limits::reserve(len)?;
    let mut bytes = Vec::new();
    bytes.try_reserve_exact(len).map_err(|e| e.to_string())?;
    bytes.resize(len, 0);
    let mut hash = crate::deps::Sha256::new();
    for chunk in bytes.chunks_mut(1 << 20) {
        crate::guard::check();
        f.read_exact(chunk)
            .map_err(|e| format!("read exact donor mask: {e}"))?;
        hash.update(chunk);
    }
    // One extra byte is sufficient to detect growth, never request an
    // unbounded read; recheck the actual open handle and live path without
    // following a replacement symlink/reparse object.
    crate::guard::check();
    if f.read(&mut [0u8; 1])
        .map_err(|e| format!("read donor mask extent: {e}"))?
        != 0
        || mask_stamp(&f.metadata().map_err(|e| e.to_string())?, len as u64)? != before
        || mask_path_stamp(path, len as u64)? != before
        || hash.finish_hex() != r.sha256
    {
        return Err("donor mask original bytes differ from reviewed SHA256".into());
    }
    drop(f);
    if &bytes[..8] != b"KIMOPX01"
        || u32::from_le_bytes(bytes[8..12].try_into().unwrap()) as usize != w
        || u32::from_le_bytes(bytes[12..16].try_into().unwrap()) as usize != h
    {
        return Err("donor mask requires exact KIMOPX01 dimensions".into());
    }
    Ok(bytes)
}
pub(super) fn read_mask(r: &MaskRef, w: usize, h: usize) -> Result<Vec<u8>, String> {
    let n = w.checked_mul(h).ok_or("donor mask size overflow")?;
    let bytes = read_reviewed_pixel_bytes(r, w, h)?;
    crate::resource_limits::reserve(n)?;
    let mut out = Vec::new();
    out.try_reserve_exact(n).map_err(|e| e.to_string())?;
    let zero = [0, 0, 0, 0];
    let one = 1f32.to_le_bytes();
    for (i, p) in bytes[16..].chunks_exact(16).enumerate() {
        if i % 65536 == 0 {
            crate::guard::check()
        }
        if p[..4] != p[4..8]
            || p[..4] != p[8..12]
            || p[12..16] != one
            || (p[..4] != one && p[..4] != zero)
        {
            return Err(format!("donor mask pixel {i}: require exact binary scalar RGB=(0,0,0) or (1,1,1) and alpha=1"));
        }
        out.push(u8::from(p[..4] == one));
    }
    Ok(out)
}
fn fraction(v: &Value) -> Option<f64> {
    let (a, b) = v.as_str()?.split_once('/')?;
    let a = a.parse::<i64>().ok()?;
    let b = b.parse::<i64>().ok()?;
    (a > 0 && b > 0).then(|| a as f64 / b as f64)
}
pub(super) fn check_native_clock(
    path: &str,
    w: usize,
    h: usize,
    fps: f64,
    count: usize,
) -> Result<(), String> {
    check_native_clock_inner(path, w, h, fps, count, false)
}
pub(super) fn check_native_clock_strict(
    path: &str,
    w: usize,
    h: usize,
    fps: f64,
    count: usize,
) -> Result<(), String> {
    check_native_clock_inner(path, w, h, fps, count, true)
}
fn check_native_clock_inner(
    path: &str,
    w: usize,
    h: usize,
    fps: f64,
    count: usize,
    strict: bool,
) -> Result<(), String> {
    // Actual container/demux, not a .mkv suffix that could hide a playlist.
    // Single all-intra FFV1 video stream permits a bounded decoded-prefix
    // frame-clock audit without audio packet ambiguity or predicted pictures.
    let mut cmd = std::process::Command::new("ffprobe");
    cmd.args(["-v","error","-protocol_whitelist","file,pipe","-format_whitelist","matroska",
        "-read_intervals",&format!("%+#{count}"),"-show_frames","-show_streams","-show_format",
        "-show_entries","stream=codec_type,codec_name,width,height,time_base,avg_frame_rate:frame=media_type,best_effort_timestamp:format=format_name","-of","json"]).arg(path);
    let bytes = if strict {
        crate::color::process::capture_strict(
            &mut cmd,
            1 << 20,
            std::time::Duration::from_secs(60),
        )?
    } else {
        crate::color::process::decode_capture(
            &mut cmd,
            1 << 20,
            std::time::Duration::from_secs(60),
        )?
    };
    let v: Value =
        serde_json::from_slice(&bytes).map_err(|e| format!("donor native clock JSON: {e}"))?;
    let streams = v["streams"]
        .as_array()
        .filter(|s| s.len() == 1)
        .ok_or("donor plate requires one self-contained video-only stream")?;
    let s = &streams[0];
    if v["format"]["format_name"] != "matroska,webm"
        || s["codec_name"] != "ffv1"
        || s["codec_type"] != "video"
        || s["width"].as_u64() != Some(w as u64)
        || s["height"].as_u64() != Some(h as u64)
        || fraction(&s["avg_frame_rate"]).is_none_or(|f| (f - fps).abs() > 1e-9 * fps)
    {
        return Err("donor plate requires an exact native-size lossless FFV1 Matroska plate at project rate".into());
    }
    let tb = fraction(&s["time_base"])
        .filter(|x| *x * fps < 0.25)
        .ok_or("donor source needs an unambiguous native clock finer than quarter frame")?;
    let frames = v["frames"]
        .as_array()
        .filter(|f| f.len() == count)
        .ok_or("donor plate exact decoded prefix frame count mismatch")?;
    let mut previous = -1;
    for (i, f) in frames.iter().enumerate() {
        let pts = f["best_effort_timestamp"]
            .as_i64()
            .ok_or("donor picture lacks integer native timestamp")?;
        if f["media_type"] != "video"
            || pts <= previous
            || pts < 0
            || (pts as f64 * tb - i as f64 / fps).abs() > tb * 0.5 + 1e-8
        {
            return Err(format!(
                "donor plate frame {i} is not on the contiguous zero-origin native CFR lattice"
            ));
        }
        previous = pts;
    }
    Ok(())
}
fn digest(frame: &Frame) -> String {
    let mut h = crate::deps::Sha256::new();
    for (i, p) in frame.d.iter().enumerate() {
        if i % 65536 == 0 {
            crate::guard::check()
        }
        h.update(&p.to_bits().to_le_bytes())
    }
    h.finish_hex()
}
fn checkout(
    p: &crate::model::Project,
    c: &crate::model::Clip,
    cache: &crate::render::Cache,
    index: usize,
) -> Result<Frame, String> {
    let w = p.width as usize;
    let h = p.height as usize;
    let f = cache
        .frames_of(&c.id)
        .filter(|f| !f.still && f.covers(index, index))
        .ok_or("donor source lacks exact prepared frame; no clamped fallback")?;
    let mut out = Frame::try_new(w, h)?;
    if let Some(v) = f.get_float(index) {
        if v.len() != out.d.len() {
            return Err("donor decoded float raster shape mismatch".into());
        }
        out.d.copy_from_slice(v);
    } else {
        let v = f
            .get(index)
            .filter(|v| v.len() == out.d.len())
            .ok_or("donor decoded picture missing")?;
        for (i, &b) in v.iter().enumerate() {
            out.d[i] = b as f32 / 255.
        }
    }
    if !f.working_linear {
        crate::color::pipeline::input(p, c, &mut out)?;
    }
    Ok(out)
}
fn verify_path(path: &str) -> Result<PathBuf, String> {
    let path = PathBuf::from(path);
    if !path
        .extension()
        .and_then(|s| s.to_str())
        .is_some_and(|s| s.eq_ignore_ascii_case("exr"))
    {
        return Err("donor plate destination must be a new .exr file".into());
    }
    if fs::symlink_metadata(&path).is_ok() {
        return Err("donor plate destination already exists; never overwrite".into());
    }
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    if !parent.is_dir() {
        return Err("donor plate destination parent directory must already exist".into());
    }
    Ok(path)
}
struct Stage(PathBuf);
impl Drop for Stage {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
impl Stage {
    fn new(parent: &Path) -> Result<Self, String> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        for _ in 0..64 {
            let p = parent.join(format!(
                ".kimo-donor-plate-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            match fs::create_dir(&p) {
                Ok(()) => return Ok(Self(p)),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(e.to_string()),
            }
        }
        Err("could not reserve fresh donor staging directory".into())
    }
}
fn run(ss: &mut Session, a: &Value) -> Result<Value, String> {
    // A matching source-state hash cannot certify linear radiometry if
    // the legacy decoder was allowed to tone-map or retag the encoded
    // source first. Refuse these controls before fit or media checkout.
    if ss.project.hdr_tonemap {
        return Err("donor plate scene-linear radiometry requires hdr_tonemap=false; use the explicitly declared managed input gamut and transfer, not legacy decoder HDR tone mapping".into());
    }
    if ss.project.color_tag_sanity {
        return Err("donor plate scene-linear radiometry requires color_tag_sanity=false; declare the actual managed input gamut and transfer, not legacy decoder BT.709 retagging".into());
    }
    if a.get("donors")
        .and_then(Value::as_array)
        .is_none_or(|v| !(2..=8).contains(&v.len()))
    {
        return Err("donor plate requires 2..8 explicit distinct donor frames".into());
    }
    let r: Request =
        serde_json::from_value(a.clone()).map_err(|e| format!("donor plate request: {e}"))?;
    if r.fit_id.is_empty()
        || !sha_ok(&r.expect_source_sha256)
        || !(2..=r.donors.len()).contains(&r.min_visible_donors)
        || !(4..=1000).contains(&r.min_heldout)
        || !(0.01..=2.).contains(&r.max_heldout_p95_px)
        || !r.max_disagreement.is_finite()
        || r.max_disagreement <= 0.
        || r.max_disagreement > 16.
    {
        return Err("invalid explicit donor plate fit/quorum/disagreement thresholds".into());
    }
    let mut indices = BTreeSet::new();
    indices.insert(r.target_frame);
    if r.donors.iter().any(|v| !indices.insert(v.frame)) {
        return Err("donor indices must be distinct and exclude target frame".into());
    }
    let last = *indices.last().unwrap();
    if last >= MAX_PREFIX {
        return Err("donor frame exceeds bounded 512-frame source prefix".into());
    }
    let path = verify_path(&r.path)?;
    // Copy only needed tiny fit data, drop diagnostics locks before source I/O.
    let fm = lock_f();
    let f = fm.get(&r.fit_id).ok_or("unknown explicit donor fit")?;
    let tm = lock_t();
    let ts = tm
        .get(&f.track_id)
        .ok_or("donor fit track set no longer exists")?;
    let p = &ss.project;
    let (w, h) = (p.width as usize, p.height as usize);
    if !p.v10()
        || !p.color_pipeline.enabled
        || p.color_pipeline.is_reference_display_master()
        || p.frame_blend_conform
        || !p.fps.is_finite()
        || p.fps <= 0.
        || ts.fps != p.fps
        || ts.w != w
        || ts.h != h
        || w < 3
        || h < 3
        || w > 8192
        || h > 8192
    {
        return Err(
            "donor plate needs unchanged managed linear raster/clock and disabled frame blending"
                .into(),
        );
    }
    p.color_pipeline.validate()?;
    let n = w.checked_mul(h).ok_or("donor plate pixels overflow")?;
    let budget = n
        .checked_mul(17 * (r.donors.len() + 1) + 52)
        .ok_or("donor retained memory overflow")?;
    if n as u64 > crate::resource_limits::current().max_pixels || budget > MAX_RETAINED {
        return Err("donor plate exceeds bounded raster/aggregate retained allocation; use fewer donor frames or smaller registered canvas".into());
    }
    crate::resource_limits::reserve(budget)?;
    if indices.first().is_none_or(|i| *i < ts.first)
        || last - ts.first >= MAX_SPAN
        || f.h.len() != ts.tr.len()
        || f.h.len() != ts.alive.len()
        || last - ts.first >= f.h.len()
    {
        return Err("donor frame set must be inside a complete measured fit and at most 120 decoded positions from its first frame".into());
    }
    let binding = ts
        .binding
        .as_ref()
        .map_err(|e| format!("unbound fit: {e}"))?
        .clone();
    let binding_report = apply_fit::SourceBinding::summary(&Ok(binding.clone()));
    if binding_report["file_sha256"].as_str() != Some(r.expect_source_sha256.as_str()) {
        return Err("donor source SHA256 differs from reviewed fit".into());
    }
    let c = media_clip(ss, &ts.clip_id)?;
    source_geometry(p, &c)?;
    if c.in_point != 0.
        || c.speed != 1.
        || c.reverse_picture.is_some()
        || c.grade_graph.is_some()
        || c.motion_blur != 0.
        || p.expr_scripts.iter().any(|s| s.clip_id == c.id)
        || c.props
            .get("audio_only")
            .is_some_and(|q| q.base != 0. || !q.keys.is_empty() || !q.expr.is_empty())
        || !c.start.is_finite()
        || ((c.start * p.fps).round() - c.start * p.fps).abs() > 1e-6
        || !c.duration.is_finite()
        || last as f64 / p.fps + 1e-4 >= c.duration
    {
        return Err("donor plate requires an untrimmed, unit-speed, forward source with exact frame-aligned start and no effect/time drivers".into());
    }
    let Source::Media { asset } = &c.source else {
        return Err("donor source must be media".into());
    };
    let asset = p.assets.get(asset).ok_or("donor asset missing")?;
    let original = p.resolve(&asset.path);
    if asset.width as usize != w
        || asset.height as usize != h
        || asset.fps != p.fps
        || !original.to_ascii_lowercase().ends_with(".mkv")
    {
        return Err(
            "donor source must be native-size/rate FFV1 Matroska; conform explicitly first".into(),
        );
    }
    if let Some(v) = &ts.masked {
        v.verify_masks(w, h)?;
    }
    let q = ts.roi;
    // Fit selected target and donor frame positions only; no carried rows
    // and no pole/flip anywhere on the measured plane.
    let orientation = (q[1].0 - q[0].0) * (q[2].1 - q[1].1) - (q[1].1 - q[0].1) * (q[2].0 - q[1].0);
    if orientation <= 0. {
        return Err("donor track ROI must be positively oriented TL/TR/BR/BL".into());
    }
    let mut hs = BTreeMap::new();
    let mut rows = Vec::new();
    let track_id = f.track_id.clone();
    let first = ts.first;
    for &i in &indices {
        let j = i - first;
        let rr = heldout_res(ts, &f.h[j], j);
        if f.carried.contains(&i)
            || rr.n < r.min_heldout
            || !rr.p95.is_finite()
            || rr.p95 > r.max_heldout_p95_px
        {
            return Err(format!(
                "donor fit frame {i} lacks admitted held-out evidence or was carried: n={}, p95={}",
                rr.n, rr.p95
            ));
        }
        apply_fit::safe_quad(&f.h[j], &q, w, h)
            .map_err(|why| format!("donor fit frame {i}: {why}"))?;
        hs.insert(i, f.h[j]);
        rows.push(json!({"frame":i,"heldout":rr.n,"heldout_p95":rr.p95,"H_px":f.h[j]}));
    }
    let back = inv3(&hs[&r.target_frame])
        .filter(|m| m.iter().flatten().all(|v| v.is_finite()))
        .ok_or("donor target map is singular")?;
    drop(tm);
    drop(fm);
    binding.verify(p, &c)?;
    check_native_clock(&original, w, h, p.fps, last + 1)?;
    let region = read_mask(&r.region, w, h)?;
    let mut visibility = BTreeMap::new();
    for d in &r.donors {
        visibility.insert(d.frame, read_mask(&d.visibility, w, h)?);
    }
    // Fresh original-only cache; match the tracker’s sequential prepare
    // cadence from its first frame, not a different seek-phase checkout.
    let mut cache = crate::render::Cache::new();
    let mut target = None;
    let mut donors = Vec::new();
    let mut frame_hashes = BTreeMap::new();
    let mut seen = BTreeSet::new();
    for i in first..=last {
        crate::guard::check();
        let time = c.start + i as f64 / p.fps + 1e-4;
        crate::render::prepare_range(p, &mut cache, time, time)?;
        if !indices.contains(&i) {
            continue;
        }
        let image = checkout(p, &c, &cache, i)?;
        let hash = digest(&image);
        if !seen.insert(hash.clone()) {
            return Err("donor frames include byte-identical decoded working rasters; distinct source evidence is required".into());
        }
        frame_hashes.insert(i, hash);
        if i == r.target_frame {
            target = Some(image)
        } else {
            donors.push(Donor {
                frame: i,
                image,
                visible: visibility.remove(&i).ok_or("missing donor visibility")?,
                target_to_donor: mul(&hs[&i], &back),
                donor_to_reference: inv3(&hs[&i])
                    .filter(|m| m.iter().flatten().all(|v| v.is_finite()))
                    .ok_or("donor map singular")?,
            });
        }
    }
    drop(cache);
    let (out, stats) = kernel::assemble(
        target.ok_or("missing target picture")?,
        &region,
        &donors,
        &q,
        &back,
        r.min_visible_donors,
        r.max_disagreement,
    )?;
    drop(donors);
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let stage = Stage::new(parent)?;
    let tmp = stage.0.join("plate.exr");
    let pc = &p.color_pipeline;
    crate::color::interchange::write_exr(
        &out,
        tmp.to_str().ok_or("non-Unicode donor temp path")?,
        pc.working_gamut,
        pc.reference_white,
    )?;
    let reopened =
        crate::color::exr_channels::native_still_frame(tmp.to_str().unwrap(), MAX_RETAINED)?;
    if reopened.w != w
        || reopened.h != h
        || reopened.d.len() != out.d.len()
        || reopened
            .d
            .iter()
            .zip(&out.d)
            .any(|(a, b)| a.to_bits() != b.to_bits())
    {
        return Err("donor EXR reopen changed original FLOAT samples".into());
    }
    let file_sha = crate::deps::hash_file(&tmp, true)?.0;
    fs::OpenOptions::new()
        .write(true)
        .open(&tmp)
        .and_then(|f| f.sync_all())
        .map_err(|e| format!("donor EXR sync: {e}"))?;
    binding.verify(p, &c)?;
    read_mask(&r.region, w, h)?;
    for d in &r.donors {
        read_mask(&d.visibility, w, h)?;
    }
    let selected = indices
        .iter()
        .copied()
        .filter(|i| *i != r.target_frame)
        .zip(stats.chosen)
        .map(|(frame, pixels)| json!({"frame":frame,"pixels":pixels}))
        .collect::<Vec<_>>();
    let mut reply = json!({"path":path,"sha256":file_sha,"fit_id":r.fit_id,"track_id":track_id,"source_sha256":r.expect_source_sha256,"target_frame":r.target_frame,"width":w,"height":h});
    reply.as_object_mut().unwrap().extend(json!({"fit_rows":rows,"source_raster_sha256":frame_hashes,"selected_pixels":stats.selected,"collar_pixels":stats.collar,"outside_pixels_exact":n-stats.selected,"min_visible_seen":stats.min_visible,"selected_by_donor":selected}).as_object().unwrap().clone());
    reply.as_object_mut().unwrap().extend(json!({"max_pair_disagreement":stats.max_pair_disagreement,"max_collar_disagreement":stats.max_collar_disagreement,"max_allowed_disagreement":r.max_disagreement,"mask_region_sha256":r.region.sha256,"visibility_sha256":r.donors.iter().map(|d|json!({"frame":d.frame,"sha256":d.visibility.sha256})).collect::<Vec<_>>(),"output_transform_applied":false,"alpha_mode":"opaque","no_history":true,"caveat":"Measured fit and agreement are not ground truth; manual visibility is reviewed input, not inferred."}).as_object().unwrap().clone());
    crate::guard::check();
    fs::hard_link(&tmp, &path).map_err(|e| format!("publish donor EXR without clobber: {e}"))?;
    Ok(reply)
}

#[cfg(test)]
mod mask_input_tests {
    use super::*;
    struct Temp(PathBuf);
    impl Temp {
        fn new() -> Self {
            static N: AtomicU64 = AtomicU64::new(0);
            loop {
                let p = std::env::temp_dir().join(format!(
                    "kimo-exact-mask-{}-{}",
                    std::process::id(),
                    N.fetch_add(1, Ordering::Relaxed)
                ));
                match fs::create_dir(&p) {
                    Ok(()) => return Self(p),
                    Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                    Err(e) => panic!("{e}"),
                }
            }
        }
    }
    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    fn write_mask(path: &Path) -> MaskRef {
        let mut bytes = b"KIMOPX01".to_vec();
        bytes.extend(2u32.to_le_bytes());
        bytes.extend(2u32.to_le_bytes());
        for x in [0., 1., 1., 0.] {
            for c in [x, x, x, 1.0f32] {
                bytes.extend(c.to_le_bytes());
            }
        }
        fs::write(path, &bytes).unwrap();
        MaskRef {
            path: path.to_string_lossy().into_owned(),
            sha256: crate::deps::sha256_hex(&bytes),
        }
    }
    #[test]
    fn exact_mask_regular_handle_keeps_binary_words_and_rechecks_same_stat_content() {
        let d = Temp::new();
        let p = d.0.join("mask.kimopx");
        let r = write_mask(&p);
        assert_eq!(read_mask(&r, 2, 2).unwrap(), [0, 1, 1, 0]);
        let original = fs::read(&p).unwrap();
        let mut bad = original.clone();
        bad[16] ^= 1;
        let stamp = crate::proxy::stamp(&p).unwrap();
        let modified = fs::metadata(&p).unwrap().modified().unwrap();
        fs::write(&p, bad).unwrap();
        fs::OpenOptions::new()
            .write(true)
            .open(&p)
            .unwrap()
            .set_times(fs::FileTimes::new().set_modified(modified))
            .unwrap();
        assert_eq!(crate::proxy::stamp(&p).unwrap(), stamp);
        assert!(read_mask(&r, 2, 2).unwrap_err().contains("reviewed SHA256"));
        fs::write(&p, original).unwrap();
        assert_eq!(read_mask(&r, 2, 2).unwrap(), [0, 1, 1, 0]);
    }
    #[cfg(unix)]
    #[test]
    fn actual_symlink_and_fifo_never_open_as_reviewed_mask_even_after_regular_preflight() {
        use std::os::unix::{ffi::OsStrExt, fs::symlink};
        let d = Temp::new();
        let p = d.0.join("mask.kimopx");
        let r = write_mask(&p);
        let original = d.0.join("original.kimopx");
        fs::copy(&p, &original).unwrap();
        let before = mask_path_stamp(&p, 80).unwrap();
        fs::remove_file(&p).unwrap();
        symlink(&original, &p).unwrap();
        assert!(read_mask(&r, 2, 2).unwrap_err().contains("nonsymlink"));
        assert!(open_mask_checked(&p, &before).is_err());
        fs::remove_file(&p).unwrap();
        let cp = std::ffi::CString::new(p.as_os_str().as_bytes()).unwrap();
        assert_eq!(unsafe { libc::mkfifo(cp.as_ptr(), 0o600) }, 0);
        assert!(read_mask(&r, 2, 2).unwrap_err().contains("regular"));
        // This is the exact open race's second half, after a REAL regular
        // preflight. FIFO has no writer; O_NONBLOCK is essential here.
        let started = std::time::Instant::now();
        assert!(open_mask_checked(&p, &before).is_err());
        assert!(started.elapsed() < std::time::Duration::from_secs(2));
    }
}
