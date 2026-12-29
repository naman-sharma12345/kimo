//! Explicit original-file identity for editorial offline/online relink.
//! A pin is a full file SHA-256, not a proxy stamp, PCM sample hash or
//! filename heuristic. Structural validation permits offline projects to open;
//! actual consumption and relink verification check original bytes.
use crate::model::{Asset, Project, Source, Track};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};

const MAX_PINS: usize = 4096;
const SINGLE_EXT: &[&str] = &[
    "wav", "wave", "aif", "aiff", "flac", "mp3", "aac", "m4a", "ogg", "opus", "mp4", "m4v", "mov",
    "mxf", "mkv", "webm", "avi", "nut", "mpg", "mpeg", "mts", "m2ts", "ts", "png", "jpg", "jpeg",
    "webp", "bmp", "tif", "tiff", "exr", "dpx", "dng", "kimopx", "kimoyuv10",
];
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Pin {
    pub sha256: String,
    pub bytes: u64,
    pub extension: String,
    pub width: u32,
    pub height: u32,
    pub duration: f64,
    pub fps: f64,
}
pub type Registry = BTreeMap<String, Pin>;
fn good_hash(s: &str) -> bool {
    s.len() == 64
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}
pub(crate) fn extension(path: &str) -> Result<String, String> {
    if crate::deps::seq_frame(path, 0).is_some() {
        return Err(
            "original pin requires one self-contained local file, not a sequence pattern".into(),
        );
    }
    let ext = Path::new(path)
        .extension()
        .and_then(|v| v.to_str())
        .ok_or("original pin requires a known single-file media extension")?;
    if !SINGLE_EXT.contains(&ext.to_ascii_lowercase().as_str()) {
        return Err(format!("unsupported single-file original extension '{ext}'; playlists, remote and reference manifests are not media pins"));
    }
    // Normalise ordinary suffix case for Windows, but native .kimopx
    // dispatch is spelling-sensitive and requires its canonical spelling.
    let lower = ext.to_ascii_lowercase();
    if lower == "kimopx" && ext != "kimopx" {
        return Err("native .kimopx extension must be lower-case".into());
    }
    Ok(lower)
}
/// AAF is otherwise deliberately not a single-file playable media suffix.
/// Only the explicit schema38 inert provenance document can use this check.
pub(crate) fn reviewed_aaf_document_extension(path:&str)->Result<String,String>{
    if crate::deps::seq_frame(path,0).is_some()||Path::new(path).extension().and_then(|v|v.to_str()).is_none_or(|v|!v.eq_ignore_ascii_case("aaf")){
        return Err("reviewed inert original AAF requires exactly one .aaf file".into())
    }Ok("aaf".into())
}
fn metadata(pin: &Pin, a: &Asset) -> Result<(), String> {
    if pin.extension != if pin.extension=="aaf"{reviewed_aaf_document_extension(&a.path)?}else{extension(&a.path)?}
        || pin.width != a.width
        || pin.height != a.height
        || pin.duration != a.duration
        || pin.fps != a.fps
    {
        return Err(format!("pinned original '{}' asset metadata changed; remove its pin explicitly before changing source interpretation",a.id));
    }
    Ok(())
}
fn dep_matches(d: &crate::deps::DepRecord, pin: &Pin) -> bool {
    d.hash_mode == "full" && d.size == pin.bytes && d.sha256 == pin.sha256
}
pub(crate) fn validate(p: &Project) -> Result<(), String> {
    let pins = &p.editorial.pinned_media;
    if pins.len() > MAX_PINS {
        return Err("too many original-media pins".into());
    }
    for (id, pin) in pins {
        let a = p
            .assets
            .get(id)
            .ok_or_else(|| format!("pinned original asset '{id}' missing from media pool"))?;
        if a.id != *id
            || !good_hash(&pin.sha256)
            || pin.bytes == 0
            || !pin.duration.is_finite()
            || pin.duration < 0.
            || !pin.fps.is_finite()
            || pin.fps < 0.
        {
            return Err(format!("malformed pinned original asset '{id}'"));
        }
        metadata(pin, a)?;
        if pin.extension=="aaf"&&(!crate::ext::aaf_tools::verified_external_edit::is_document_asset(p,id)||a.width!=0||a.height!=0){return Err("AAF document pin requires its explicit inert reviewed source registry; not generic media".into())}
        if pin.extension=="kimoyuv10" && !p.editorial.verified_op1a.contains_key(id){return Err("native timed OP1a code plate pin requires reviewed source binding".into())}
        if pin.extension=="dng" && !p.editorial.verified_dng.contains_key(id){return Err("DNG media pins require explicit reviewed CFA calibration".into())}
        if !p
            .deps
            .as_ref()
            .and_then(|deps| deps.get(&a.path))
            .is_some_and(|d| dep_matches(d, pin))
        {
            return Err(format!(
                "pinned original '{id}' lacks its matching full dependency record"
            ));
        }
        if p.proxies
            .entries
            .get(id)
            .is_some_and(|q| q.source.sha256 != pin.sha256 || q.source.stamp.bytes != pin.bytes)
        {
            return Err(format!(
                "registered proxy's original identity conflicts with pinned asset '{id}'"
            ));
        }
    }
    Ok(())
}
pub(crate) fn resolved_original(p: &Project, a: &Asset) -> Result<PathBuf, String> {
    extension(&a.path)?;
    let resolved = crate::deps::resolve_path(p.base_dir.as_deref(), &a.path);
    if resolved.how == crate::deps::How::WindowsStyle {
        return Err(format!(
            "pinned original '{}' unavailable in this native path environment",
            a.id
        ));
    }
    let path = resolved.path.canonicalize().map_err(|e| {
        format!(
            "pinned original '{}' offline at '{}': {e}",
            a.id,
            resolved.path.display()
        )
    })?;
    if !path.is_file() {
        return Err(format!(
            "pinned original '{}' is not a regular local file",
            a.id
        ));
    }
    if extension(path.to_str().ok_or("non-UTF8 media path")?)? != extension(&a.path)? {
        return Err(format!(
            "pinned original '{}' resolves to a different file interpretation",
            a.id
        ));
    }
    Ok(path)
}
// An actual single-image demuxer can report a synthetic one-frame
// duration (e.g. 0.04s at 25fps), or no timed duration at all, depending
// on FFmpeg version and native/verbatim path interpretation. Neither is
// the timeline duration of a held still. Match the real media codec AND
// demuxer rather than trusting the filename when admitting that alias.
fn still_demuxer(ext: &str, format: &str, probe: &serde_json::Value) -> bool {
    let Some((pipe, codec)) = (match ext {
        "png" => Some(("png_pipe", "png")),
        "jpg" | "jpeg" => Some(("jpeg_pipe", "mjpeg")),
        "webp" => Some(("webp_pipe", "webp")),
        "bmp" => Some(("bmp_pipe", "bmp")),
        _ => None,
    }) else {
        return false;
    };
    if format != pipe && format != "image2" {
        return false;
    }
    probe["streams"].as_array().is_some_and(|s| {
        s.len() == 1 && s[0]["codec_type"] == "video" && s[0]["codec_name"] == codec
    })
}
fn untimed_still_duration_alias(still: bool, pool: f64, actual: f64, fps: f64) -> bool {
    if !still || !fps.is_finite() || fps <= 0. {
        return false;
    }
    // Only zero versus exactly one nominal frame. Do not accept arbitrary
    // changes to a nonzero duration, and separately require matching fps,
    // dimensions, extension and exact original bytes/full SHA.
    let one = 1. / fps;
    (pool == 0. && actual > 0. && (actual - one).abs() <= 1e-6)
        || (actual == 0. && pool > 0. && (pool - one).abs() <= 1e-6)
}
// Probe the exact imported geometry instead of replacing any clock fields.
// Duration metadata can carry FFprobe's microsecond formatting while a
// PCM-derived pool record uses an exact sample count. Identity is proven by
// bytes; a sub-microsecond projection tolerance does not retime the asset.
pub(crate) fn inspect(a: &Asset, path: &Path) -> Result<(), String> {
    let native = path.to_str().ok_or("non-UTF8 media path")?;
    let ext = extension(native)?;
    if ext=="kimoyuv10"{return Err("native timed OP1a code plate requires existing reviewed source binding".into())}
    if ext=="dng"{return Err("DNG requires an existing reviewed native CFA calibration binding".into())}
    if ext != extension(&a.path)? {
        return Err(
            "candidate extension changes the original's media decoding interpretation".into(),
        );
    }
    // Native single-file codecs validate their actual binary headers. EXR
    // no longer depends on an external decoder to prove file interpretation.
    let mut still = matches!(ext.as_str(), "kimopx" | "tif" | "tiff" | "exr");
    if !still {
        // Do not let a media file masquerade as a playlist/concat descriptor
        // that would make a single file digest stand in for external reads.
        let mut cmd = std::process::Command::new("ffprobe");
        cmd.args(["-v","error","-protocol_whitelist","file,pipe","-format_whitelist","wav,aiff,flac,mp3,aac,ogg,mov,matroska,avi,mxf,nut,mpeg,mpegts,image2,png_pipe,jpeg_pipe,webp_pipe,bmp_pipe,exr_pipe","-show_entries","stream=codec_type,codec_name:format=format_name","-of","json"]).arg(path);
        let bytes = crate::color::process::decode_capture(
            &mut cmd,
            1 << 20,
            std::time::Duration::from_secs(60),
        )?;
        let v: serde_json::Value = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
        let fmt = v["format"]["format_name"]
            .as_str()
            .ok_or("candidate format missing")?;
        if fmt.contains("hls") || fmt.contains("concat") || fmt.contains("dash") {
            return Err(
                "reference/playlist media cannot be pinned as a single original file".into(),
            );
        }
        still = still_demuxer(&ext, fmt, &v);
    }
    crate::render::check_importable(native)?;
    let (w, h, d, f) = crate::render::probe(native)?;
    if (w, h) != (a.width, a.height)
        || !d.is_finite()
        || !f.is_finite()
        || !a.duration.is_finite()
        || !a.fps.is_finite()
        || ((d - a.duration).abs() > 1e-6
            && !untimed_still_duration_alias(still, a.duration, d, f))
        || (f - a.fps).abs() > 1e-9
    {
        return Err(format!("original '{}' geometry or source-clock metadata disagrees: pool {}x{} duration={} fps={}, actual {}x{} duration={} fps={}",a.id,a.width,a.height,a.duration,a.fps,w,h,d,f));
    }
    Ok(())
}
pub(crate) fn make_pin(a: &Asset, fp: &crate::proxy::Fingerprint) -> Result<Pin, String> {
    if fp.stamp.bytes == 0 {
        return Err("cannot pin empty original media".into());
    }
    Ok(Pin {
        sha256: fp.sha256.clone(),
        bytes: fp.stamp.bytes,
        extension: extension(&a.path)?,
        width: a.width,
        height: a.height,
        duration: a.duration,
        fps: a.fps,
    })
}
/// Only called by verified foreign AAF document registration or its already
/// bound explicit re-pin. Generic make_pin and extension remain unchanged.
pub(crate) fn make_reviewed_aaf_document_pin(a:&Asset,fp:&crate::proxy::Fingerprint)->Result<Pin,String>{
    if fp.stamp.bytes==0||a.width!=0||a.height!=0||a.fps!=25.||!a.duration.is_finite()||a.duration<=0.||!good_hash(&fp.sha256){
        return Err("invalid inert reviewed original AAF document pin".into())
    }
    Ok(Pin{sha256:fp.sha256.clone(),bytes:fp.stamp.bytes,extension:reviewed_aaf_document_extension(&a.path)?,width:a.width,height:a.height,duration:a.duration,fps:a.fps})
}
pub(crate) fn check_fingerprint(
    pin: &Pin,
    fp: &crate::proxy::Fingerprint,
    id: &str,
) -> Result<(), String> {
    if fp.sha256 != pin.sha256 || fp.stamp.bytes != pin.bytes {
        return Err(format!(
            "pinned original '{id}' content identity mismatch: expected full SHA-256 {}, {} bytes",
            pin.sha256, pin.bytes
        ));
    }
    Ok(())
}
pub(crate) fn verify_fingerprint(
    p: &Project,
    id: &str,
    fp: &crate::proxy::Fingerprint,
) -> Result<(), String> {
    if let Some(pin) = p.editorial.pinned_media.get(id) {
        let a = p.assets.get(id).ok_or("pinned original asset is missing")?;
        metadata(pin, a)?;
        check_fingerprint(pin, fp, id)?;
    }
    Ok(())
}
/// Fresh, uncached verification. This is also the public engine-side gate
/// for direct native audio/post/conform tasks that bypass picture preparation.
pub(crate) fn verify_asset(p: &Project, id: &str) -> Result<(), String> {
    let Some(pin) = p.editorial.pinned_media.get(id) else {
        return Ok(());
    };
    let a = p.assets.get(id).ok_or("pinned original asset missing")?;
    metadata(pin, a)?;
    if let Some((_,fp))=crate::ext::verified_op1a_source::original_identity(p,id)?{return check_fingerprint(pin,&fp,id)}
    if let Some((_,fp))=crate::ext::aaf_tools::verified_external_edit::original_identity(p,id)?{return check_fingerprint(pin,&fp,id)}
    if let Some((_,fp))=crate::ext::verified_dng::original_identity(p,id)?{return check_fingerprint(pin,&fp,id)}
    let path = resolved_original(p, a)?;
    let fp = crate::proxy::fingerprint(&path)?;
    check_fingerprint(pin, &fp, id)
}
#[derive(Clone)]
pub(crate) struct Proof {
    path: PathBuf,
    stamp: crate::proxy::Stamp,
    sha256: String,
}
pub(crate) type Proofs = BTreeMap<String, Proof>;
fn checked_proof(p: &Project, id: &str, proof: &Proof) -> Result<(), String> {
    let pin = p
        .editorial
        .pinned_media
        .get(id)
        .ok_or("pinned original proof no longer has a pin")?;
    let a = p
        .assets
        .get(id)
        .ok_or("pinned original proof has no asset")?;
    metadata(pin, a)?;
    if pin.sha256 != proof.sha256
        || resolved_original(p, a)? != proof.path
        || crate::proxy::stamp(&proof.path)? != proof.stamp
    {
        return Err(format!("pinned original '{id}' changed during media preparation/export; restart from verified originals"));
    }
    Ok(())
}
/// One fresh hash per active source preparation (or once per export job
/// when that cache retains proofs), followed by cheap path/stamp verification.
/// No previously stat-cached SHA result from deps::hash_file is trusted.
pub(crate) fn prepare_asset(p: &Project, id: &str, proofs: &mut Proofs) -> Result<(), String> {
    let Some(pin) = p.editorial.pinned_media.get(id) else {
        return Ok(());
    };
    if crate::ext::verified_op1a_source::registered_asset(p,id){
        if let Some(proof)=proofs.get(id){return checked_proof(p,id,proof)}
        if let Some((path,fp))=crate::ext::verified_op1a_source::original_identity(p,id)?{return prepare_verified_snapshot_fingerprint(p,id,&path,&fp,proofs)}
    }
    if crate::ext::aaf_tools::verified_external_edit::registered_asset(p,id){
        if let Some(proof)=proofs.get(id){return checked_proof(p,id,proof)}
        if let Some((path,fp))=crate::ext::aaf_tools::verified_external_edit::original_identity(p,id)?{return prepare_verified_snapshot_fingerprint(p,id,&path,&fp,proofs)}
    }
    if let Some((path,fp))=crate::ext::verified_dng::original_identity(p,id)?{return prepare_verified_snapshot_fingerprint(p,id,&path,&fp,proofs)}
    if let Some(proof) = proofs.get(id) {
        return checked_proof(p, id, proof);
    }
    let a = p.assets.get(id).ok_or("pinned original asset missing")?;
    metadata(pin, a)?;
    let path = resolved_original(p, a)?;
    let fp = crate::proxy::fingerprint(&path)?;
    check_fingerprint(pin, &fp, id)?;
    proofs.insert(
        id.into(),
        Proof {
            path,
            stamp: fp.stamp,
            sha256: fp.sha256,
        },
    );
    Ok(())
}
/// Adopt the bounded full fingerprint produced by the private immutable
/// snapshot consumer. No second unbounded pathname hash; verify the exact
/// canonical path and live preparation stamp before sharing the ordinary
/// media-scope proof. Only the separately marked snapshot route can use this
/// for decoded-source provenance.
pub(crate) fn prepare_verified_snapshot_fingerprint(
    p: &Project,
    id: &str,
    path: &Path,
    fp: &crate::proxy::Fingerprint,
    proofs: &mut Proofs,
) -> Result<(), String> {
    let pin = p
        .editorial
        .pinned_media
        .get(id)
        .ok_or("verified snapshot requires its original pin")?;
    let a = p
        .assets
        .get(id)
        .ok_or("verified snapshot original asset missing")?;
    metadata(pin, a)?;
    check_fingerprint(pin, fp, id)?;
    let proof = Proof {
        path: path.to_owned(),
        stamp: fp.stamp.clone(),
        sha256: fp.sha256.clone(),
    };
    checked_proof(p, id, &proof)?;
    proofs.insert(id.into(), proof);
    Ok(())
}
pub(crate) fn require_prepared(p: &Project, id: &str, proofs: &Proofs) -> Result<(), String> {
    if !p.editorial.pinned_media.contains_key(id) {
        return Ok(());
    }
    let proof=proofs.get(id).ok_or_else(||format!("pinned original '{id}' has not been verified for this picture cache; prepare the original media first"))?;
    checked_proof(p, id, proof)
}
pub(crate) fn spare_or_prepared(p: &Project, id: &str, proofs: &Proofs) -> Result<(), String> {
    if !p.editorial.pinned_media.contains_key(id) {
        return Ok(());
    }
    if let Some(proof) = proofs.get(id) {
        checked_proof(p, id, proof)
    } else {
        verify_asset(p, id)
    }
}
fn used(tracks: &[Track], audio: bool, out: &mut BTreeSet<String>) {
    for t in tracks {
        if audio && crate::model::effective_mute(tracks, t) {
            continue;
        }
        for c in &t.clips {
            if audio && c.audio.mute {
                continue;
            }
            match &c.source {
                Source::Media { asset } => {
                    out.insert(asset.clone());
                }
                Source::Precomp { tracks, .. } => used(tracks, audio, out),
                _ => {}
            }
        }
    }
}
pub(crate) fn verify_used(p: &Project) -> Result<(), String> {
    if p.editorial.pinned_media.is_empty() {
        return Ok(());
    }
    let mut ids = BTreeSet::new();
    used(&p.tracks, false, &mut ids);
    for id in ids {
        crate::guard::check();
        verify_asset(p, &id)?;
    }
    Ok(())
}
pub(crate) fn verify_used_audio(p: &Project) -> Result<(), String> {
    if p.editorial.pinned_media.is_empty() {
        return Ok(());
    }
    let mut ids = BTreeSet::new();
    used(&p.tracks, true, &mut ids);
    for id in ids {
        crate::guard::check();
        if p.assets
            .get(&id)
            .is_some_and(|a| crate::render::is_still_path(&a.path) || a.path.ends_with(".kimopx"))
        {
            continue;
        }
        verify_asset(p, &id)?;
    }
    Ok(())
}
