//! Reviewed native scene-linear still sequence import.
//! No decoded intermediates, media search, generated assets or sequence glob:
//! every original is an ordinary individually pinned native still.
use super::{kit::*, reel_edl};
use crate::{
    deps::{DepRecord, Sha256},
    model::{Asset, Audio, Clip, Project, Source, TimeMode},
    proxy::Fingerprint,
};
use exr::meta::attribute::SampleType;
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::Read,
    path::{Path, PathBuf},
    sync::Arc,
};

#[path = "verified_exr_sequence/output_package.rs"]
pub(crate) mod output_package;
#[path = "verified_exr_sequence/input_plate.rs"]
pub(crate) mod input_plate;
#[path = "verified_exr_sequence/crypto_shot.rs"]
mod crypto_shot;
#[path = "verified_exr_sequence/shot_textures.rs"]
pub(crate) mod shot_textures;
#[path = "verified_exr_sequence/shot_probe.rs"]
pub(crate) mod shot_probe;
#[path = "verified_exr_sequence/mesh_warp.rs"]
mod mesh_warp;
#[path = "verified_exr_sequence/refractive_plate.rs"]
mod refractive_plate;
#[path = "verified_exr_sequence/camera_grain.rs"]
mod camera_grain;
#[path = "verified_exr_sequence/hdr_reconstruct.rs"]
mod hdr_reconstruct;
#[path = "verified_exr_sequence/plate_relight.rs"]
mod plate_relight;
#[path = "verified_exr_sequence/polarization.rs"]
mod polarization;
#[path = "verified_exr_sequence/aperture_plate.rs"]
mod aperture_plate;
#[path = "verified_exr_sequence/lens_response.rs"]
mod lens_response;
#[path = "verified_exr_sequence/stereo_depth.rs"]
mod stereo_depth;
#[path = "verified_exr_sequence/stereo_view.rs"]
mod stereo_view;

const MAX_ROWS: usize = 512;
const MAX_JSON: usize = 1 << 20;
const MAX_TOTAL: u64 = 16 << 30;
const MAX_FRAME: i64 = 1_000_000;
#[derive(Clone, Copy, Deserialize, Serialize, PartialEq, Debug)]
#[serde(rename_all = "snake_case")]
enum Alpha {
    Opaque,
    Straight,
    Associated,
}
impl Alpha {
    fn name(self) -> &'static str {
        match self {
            Self::Opaque => "opaque",
            Self::Straight => "straight",
            Self::Associated => "associated",
        }
    }
}
#[derive(Clone, Copy, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum Storage {
    Half,
    Float32,
}
impl Storage {
    fn sample(self) -> SampleType {
        match self {
            Self::Half => SampleType::F16,
            Self::Float32 => SampleType::F32,
        }
    }
}
#[derive(Clone, Copy, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Rate {
    num: i64,
    den: i64,
}
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Row {
    frame: i64,
    file: String,
    bytes: u64,
    sha256: String,
}
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    schema: String,
    width: u32,
    height: u32,
    first_frame: i64,
    rate: Rate,
    transfer: String,
    gamut: usize,
    reference_white_nits: f64,
    alpha: Alpha,
    storage: Storage,
    frames: Vec<Row>,
}
// The existing native sequence writer already emits a complete reviewed
// manifest. Preserve its exact bytes/digest and normalize only the validated
// wire shape; the internal geometry below remains canonical.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct NativeRow {
    frame: i64,
    time_seconds: f64,
    file: String,
    bytes: u64,
    sha256: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct NativeManifest {
    format: String,
    width: u32,
    height: u32,
    start_frame: i64,
    frame_count: usize,
    end_frame_exclusive: i64,
    fps: f64,
    frame_clock: String,
    working_gamut: usize,
    reference_white_nits: f64,
    reference_white_measured: bool,
    working_domain: String,
    sample_type: String,
    alpha_mode: Alpha,
    transparent_canvas: bool,
    output_transform_applied: bool,
    audio: bool,
    codec: String,
    source_policy: String,
    frames: Vec<NativeRow>,
}
fn parse_manifest(bytes: &[u8]) -> Result<Manifest, String> {
    // The shape probe chooses a typed parser only. The real deserializer
    // re-reads original bytes and rejects duplicate fields / unknown keys.
    let probe: Value =
        serde_json::from_slice(bytes).map_err(|e| format!("invalid EXR sequence manifest: {e}"))?;
    if probe.get("format").is_none() {
        return serde_json::from_slice(bytes)
            .map_err(|e| format!("invalid EXR sequence manifest: {e}"));
    }
    let n: NativeManifest = serde_json::from_slice(bytes)
        .map_err(|e| format!("invalid native EXR export manifest: {e}"))?;
    let r = reel_edl::exact_rate(n.fps)?;
    if n.format!="kimo_scene_linear_exr_sequence_v1"||n.frame_clock!="zero-based timeline frame / exact project fps value"||
        n.fps!=r.num as f64/r.den as f64||n.working_domain!="scene_linear"||n.reference_white_measured||
        n.sample_type!="FLOAT32"||n.alpha_mode==Alpha::Opaque||!n.transparent_canvas||n.output_transform_applied||n.audio||
        n.codec!="PIZ lossless"||n.source_policy!="original export mode; existing media pins enforced by native rendering; unpinned sources not certified"||
        n.frame_count!=n.frames.len()||n.start_frame.checked_add(n.frame_count as i64)!=Some(n.end_frame_exclusive)||
        n.frames.iter().any(|row|row.time_seconds!=row.frame as f64/n.fps) {
        return Err("native EXR export manifest contains contradictory or unsupported scope/clock fields".into());
    }
    Ok(Manifest {
        schema: "kimo.verified-exr-sequence.1".into(),
        width: n.width,
        height: n.height,
        first_frame: n.start_frame,
        rate: Rate {
            num: r.num,
            den: r.den,
        },
        transfer: "scene_linear".into(),
        gamut: n.working_gamut,
        reference_white_nits: n.reference_white_nits,
        alpha: n.alpha_mode,
        storage: Storage::Float32,
        frames: n
            .frames
            .into_iter()
            .map(|row| Row {
                frame: row.frame,
                file: row.file,
                bytes: row.bytes,
                sha256: row.sha256,
            })
            .collect(),
    })
}
fn hash_ok(h: &str) -> bool {
    h.len() == 64
        && h.bytes()
            .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
}
fn canonical_dir(s: &str) -> Result<PathBuf, String> {
    let p = Path::new(s);
    if !p.is_absolute() || s.len() > 4096 {
        return Err("EXR sequence requires an explicit absolute local directory".into());
    }
    if !fs::symlink_metadata(p)
        .map_err(|e| e.to_string())?
        .file_type()
        .is_dir()
    {
        return Err("EXR sequence directory must be a real directory".into());
    }
    p.canonicalize().map_err(|e| e.to_string())
}
fn member(root: &Path, name: &str) -> Result<PathBuf, String> {
    let p = root.join(name);
    if !fs::symlink_metadata(&p)
        .map_err(|e| format!("sequence member {name}: {e}"))?
        .file_type()
        .is_file()
    {
        return Err(format!(
            "sequence member {name} is not a regular nonsymlink file"
        ));
    }
    let c = p.canonicalize().map_err(|e| e.to_string())?;
    if c.parent() != Some(root) {
        return Err("sequence file escaped its reviewed directory".into());
    }
    Ok(c)
}
fn reviewed_manifest(root: &Path, digest: &str) -> Result<(PathBuf, Vec<u8>, Manifest), String> {
    if !hash_ok(digest) {
        return Err("manifest_sha256 requires 64 lowercase hex digits".into());
    }
    let p = member(root, "manifest.json")?;
    let stamp = crate::proxy::stamp(&p)?;
    if stamp.bytes == 0 || stamp.bytes > MAX_JSON as u64 {
        return Err("manifest must have 1 byte..1 MiB".into());
    }
    crate::resource_limits::reserve((stamp.bytes as usize) * 6)?;
    // Check opened file handle as well as preceding path type. Unix opens
    // nofollow/nonblocking to avoid FIFO/symlink substitution after stat.
    #[cfg(unix)]
    let f = {
        use std::os::unix::fs::OpenOptionsExt;
        fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(&p)
            .map_err(|e| e.to_string())?
    };
    #[cfg(not(unix))]
    let f = fs::File::open(&p).map_err(|e| e.to_string())?;
    if !f.metadata().map_err(|e| e.to_string())?.is_file() {
        return Err("manifest input handle is not regular".into());
    }
    let mut bytes = vec![];
    f.take(MAX_JSON as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.len() as u64 != stamp.bytes
        || crate::proxy::stamp(&p)? != stamp
        || crate::deps::sha256_hex(&bytes) != digest
    {
        return Err("reviewed manifest digest mismatch".into());
    }
    // Every struct rejects unknown and duplicate fields; numbers are
    // explicit integer/rational fields, not overloaded human timecode.
    let m = parse_manifest(&bytes)?;
    Ok((p, bytes, m))
}
fn admit(p: &Project, m: &Manifest, start: i64, tid: &str) -> Result<(), String> {
    if m.schema != "kimo.verified-exr-sequence.1"
        || m.transfer != "scene_linear"
        || !(1..=MAX_ROWS).contains(&m.frames.len())
        || m.first_frame < 0
        || m.first_frame
            .checked_add(m.frames.len() as i64)
            .is_none_or(|n| n > MAX_FRAME)
        || start < 0
        || start
            .checked_add(m.frames.len() as i64)
            .is_none_or(|n| n > MAX_FRAME)
    {
        return Err(
            "unsupported sequence schema, transfer, numbering or frame count (maximum 512)".into(),
        );
    }
    let q = &p.color_pipeline;
    q.validate()?;
    if !q.enabled
        || !p.v10()
        || q.is_reference_display_master()
        || m.gamut > 4
        || m.gamut != q.working_gamut
        || m.reference_white_nits != q.reference_white
        || (m.width, m.height) != (p.width, p.height)
        || m.width > 8192
        || m.height > 8192
        || m.width == 0
        || m.height == 0
    {
        return Err("sequence requires current managed scene-linear project with matching canvas, gamut and reference white".into());
    }
    let r = reel_edl::exact_rate(p.fps)?;
    if r.num != m.rate.num || r.den != m.rate.den || p.fps != r.num as f64 / r.den as f64 {
        return Err("manifest needs exact canonical frame rate equal to project (no frame-clock approximation)".into());
    }
    let t = p
        .tracks
        .iter()
        .find(|t| t.id == tid)
        .ok_or("unknown destination sequence track")?;
    if t.locked || crate::model::effective_mute(&p.tracks, t) || !t.clips.is_empty() {
        return Err("verified EXR sequence destination must be empty, active and unlocked".into());
    }
    if p.editorial.captions.values().any(|g| g.track_id == tid)
        || p.editorial.multicams.values().any(|g| g.track_id == tid)
    {
        return Err("sequence destination cannot be a managed caption or multicamera track".into());
    }
    let duration = (start + m.frames.len() as i64) as f64 / p.fps;
    if duration > crate::guard::limits().max_duration_s
        || p.tracks
            .iter()
            .map(|t| t.clips.len())
            .sum::<usize>()
            .saturating_add(m.frames.len())
            > crate::guard::limits().max_clips
    {
        return Err("sequence would exceed allowed timeline duration or clip count".into());
    }
    if p.editorial
        .pinned_media
        .len()
        .saturating_add(m.frames.len())
        > 4096
    {
        return Err("sequence would exceed original media pin limit".into());
    }
    let mut total = 0u64;
    let mut raw_total = 0u64;
    let raw_per_frame = u64::from(m.width) * u64::from(m.height) * 16;
    for (i, row) in m.frames.iter().enumerate() {
        let n = m.first_frame + i as i64;
        if row.frame != n
            || row.file != format!("frame_{n:08}.exr")
            || row.bytes == 0
            || !hash_ok(&row.sha256)
        {
            return Err("sequence manifest requires contiguous unique ordered frame numbers and exact canonical member names/digests".into());
        }
        total = total
            .checked_add(row.bytes)
            .filter(|n| *n <= MAX_TOTAL)
            .ok_or("EXR original byte budget exceeded")?;
        raw_total = raw_total
            .checked_add(raw_per_frame)
            .filter(|n| *n <= MAX_TOTAL)
            .ok_or("EXR decoded byte budget exceeded")?;
    }
    Ok(())
}
pub(crate) fn hash_frame(frame: &crate::effects::Frame) -> String {
    let mut h = Sha256::new();
    let mut b = Vec::with_capacity(1 << 16);
    for block in frame.d.chunks(16384) {
        crate::guard::check();
        b.clear();
        for v in block {
            b.extend_from_slice(&v.to_le_bytes());
        }
        h.update(&b);
    }
    h.finish_hex()
}
fn check_identity(path: &Path, row: &Row) -> Result<Fingerprint, String> {
    let f = crate::proxy::fingerprint(path)?;
    if f.sha256 != row.sha256 || f.stamp.bytes != row.bytes {
        return Err(format!(
            "original frame {} content identity mismatch",
            row.frame
        ));
    }
    Ok(f)
}
fn register(
    p: &mut Project,
    path: &Path,
    row: &Row,
    stamp: &Fingerprint,
    m: &Manifest,
    tframe: i64,
) -> Result<(String, Arc<Clip>), String> {
    let name = path.to_str().ok_or("non-UTF8 EXR path")?.to_owned();
    if p.deps.as_ref().and_then(|d| d.get(&name)).is_some() {
        return Err("sequence original path already has dependency evidence; use a fresh reviewed path to avoid replacing existing identity".into());
    }
    let aid = p.gen_id("asset");
    let cid = p.gen_id("clip");
    if p.assets.contains_key(&aid) || p.find_clip(&cid).is_some() {
        return Err("sequence allocated ID conflicts with existing native project".into());
    }
    let a = Asset {
        origin: None,
        hash: None,
        kind: None,
        id: aid.clone(),
        path: name.clone(),
        width: m.width,
        height: m.height,
        duration: 0.,
        fps: 25.,
        bin: None,
    };
    let pin = crate::media_pins::make_pin(&a, stamp)?;
    p.deps.get_or_insert_with(BTreeMap::new).insert(
        name.clone(),
        DepRecord {
            kind: "image".into(),
            rel_path: name.clone(),
            abs_hint: name,
            size: row.bytes,
            sha256: row.sha256.clone(),
            hash_mode: "full".into(),
            mtime: 0,
            status: "ok".into(),
        },
    );
    p.editorial.pinned_media.insert(aid.clone(), pin);
    p.assets.insert(aid.clone(), a);
    let mut props = crate::model::default_props();
    props.insert(
        "input_gamut".into(),
        crate::keyframe::Prop::new(m.gamut as f64),
    );
    props.insert("input_transfer".into(), crate::keyframe::Prop::new(0.));
    let mut audio = Audio::default();
    audio.mute = true;
    let c = Clip {
        id: cid,
        source: Source::Media { asset: aid.clone() },
        start: tframe as f64 / p.fps,
        duration: 1. / p.fps,
        in_point: 0.,
        speed: 1.,
        speed_curve: None,
        analytic_speed_curve: None,
        time_remap: None,
        speed_blend: Default::default(),
        props,
        grade_graph: None,
        effects: vec![],
        blend: "normal".into(),
        mask: None,
        time_mode: TimeMode::Normal,
        reverse_picture: None, native_vfr_timewarp: None,
        corners: None,
        audio,
        motion_blur: 0.,
        echo: None,
        motion_path: None,
        posterize_fps: 0.,
        text_fx: None,
        transition_in: None,
        parent: None,
        inherit: Default::default(),
        name: None,
        role: None,
        tags: vec![],
    };
    Ok((aid, Arc::new(c)))
}
fn run(ss: &mut Session, a: &Value) -> Result<Value, String> {
    let p = &ss.project;
    crate::media_pins::validate(p)?;
    crate::sequence::validate_snapshot(p)?;
    let tid = str_arg(a, "track_id")?;
    let start = a["record_start_frame"]
        .as_i64()
        .ok_or("record_start_frame must be an integer")?;
    let root = canonical_dir(str_arg(a, "directory")?)?;
    let digest = str_arg(a, "manifest_sha256")?;
    let (manifest_path, manifest_bytes, m) = reviewed_manifest(&root, digest)?;
    admit(p, &m, start, tid)?;
    let next = p.next_id;
    next.checked_add(2 * m.frames.len() as u64)
        .ok_or("EXR sequence ID counter overflow")?;
    // Reserve metadata and one decoded frame at a time. Existing native
    // decoder independently verifies its own raster/chunk/offset budget.
    crate::resource_limits::reserve(m.frames.len().saturating_mul(8192))?;
    let mut candidate = p.clone();
    let existing: BTreeSet<_> = p.assets.values().map(|a| p.resolve(&a.path)).collect();
    let mut checked = vec![];
    let mut receipts = vec![];
    let mut clips = vec![];
    let mut used_paths = BTreeSet::new();
    for (i, row) in m.frames.iter().enumerate() {
        crate::guard::check();
        let path = member(&root, &row.file)?;
        if !used_paths.insert(path.clone())
            || existing.contains(path.to_str().ok_or("non-UTF8 EXR path")?)
        {
            return Err(
                "EXR original path already belongs to an asset or repeats a sequence member".into(),
            );
        }
        let before = check_identity(&path, row)?;
        let spec = crate::color::exr_channels::SequenceFrameSpec {
            dims: (m.width as usize, m.height as usize),
            gamut: m.gamut,
            white: m.reference_white_nits,
            sample: m.storage.sample(),
            alpha: m.alpha.name(),
            source_frame: row.frame,
            rate: (m.rate.num, m.rate.den),
        };
        let rgba = crate::color::exr_channels::verified_sequence_frame(
            &path,
            &spec,
            usize::try_from(crate::resource_limits::current().memory_bytes).unwrap_or(usize::MAX),
        )?;
        let raw = hash_frame(&rgba);
        drop(rgba);
        let after = check_identity(&path, row)?;
        if before.stamp != after.stamp {
            return Err("EXR original changed during native decode".into());
        }
        let tf = start + i as i64;
        let (id, clip) = register(&mut candidate, &path, row, &before, &m, tf)?;
        receipts.push(json!({"source_frame":row.frame,"record_frame":tf,"original_file":row.file,"original_sha256":row.sha256,
            "original_bytes":row.bytes,"decoded_straight_rgba_f32le_sha256":raw,"asset_id":id,"clip_id":clip.id}));
        clips.push(clip);
        checked.push(path);
    }
    candidate
        .tracks
        .iter_mut()
        .find(|t| t.id == tid)
        .ok_or("destination track vanished")?
        .clips
        .extend(clips);
    crate::media_pins::validate(&candidate)?;
    crate::guard::check_project(&candidate, crate::guard::limits())?;
    for (path, row) in checked.iter().zip(&m.frames) {
        crate::guard::check();
        check_identity(path, row)?;
    }
    let again = crate::proxy::fingerprint(&manifest_path)?;
    if again.stamp.bytes != manifest_bytes.len() as u64 || again.sha256 != digest {
        return Err("manifest changed before transaction disposition".into());
    }
    let dry = a
        .get("dry_run")
        .map(|v| v.as_bool().ok_or("dry_run must be boolean"))
        .transpose()?
        .unwrap_or(false);
    if !dry {
        ss.project = candidate;
        ss.cache = crate::render::Cache::new();
        ss.fcache.clear();
        ss.audio_decode_cache.clear();
    }
    Ok(
        json!({"dry_run":dry,"no_history":dry,"track_id":tid,"record_start_frame":start,"record_out_exclusive_frame":start+m.frames.len() as i64,
        "verified_manifest_sha256":digest,"manifest":m,"original_manifest_utf8":std::str::from_utf8(&manifest_bytes).map_err(|e|e.to_string())?,"frames":receipts,"decoded_storage":"straight_rgba_f32le",
        "note":"original EXRs are individually pinned ordinary native still assets; no source writes, transforms or decoded derivatives"}),
    )
}
pub fn commands() -> Vec<Command> {
    vec![Command{name:"ingest_verified_exr_sequence",mutates:true,
    description:"Ingest an exact reviewed scene-linear EXR sequence as native pinned picture frames. Checks manifest and every original digest, strict HALF/FLOAT channels, color/alpha, complete frame numbering and exact rational rate; places one still per frame on an empty unlocked track. Dry run verifies without editing.",
    schema:obj(vec![("directory",s("absolute local directory with manifest.json and exact numbered EXRs")),
        ("manifest_sha256",s("reviewed SHA-256 of exact manifest.json bytes")),("track_id",s("existing empty active unlocked destination track")),
        ("record_start_frame",json!({"type":"integer","minimum":0,"maximum":MAX_FRAME-1})),
        ("dry_run",json!({"type":"boolean","description":"verify and return planned IDs without mutating the project"}))],&["directory","manifest_sha256","track_id","record_start_frame"]),run},crypto_shot::command(),mesh_warp::command(),mesh_warp::shutter_command(),refractive_plate::command(),camera_grain::command(),hdr_reconstruct::command(),plate_relight::command(),mesh_warp::rolling_command(),polarization::command(),aperture_plate::command(),mesh_warp::retime_command(),lens_response::command(),stereo_depth::command(),stereo_view::command()]
}
