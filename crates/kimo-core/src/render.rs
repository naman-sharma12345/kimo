use crate::effects::{self, Frame};
use crate::model::*;
use std::collections::HashMap;
use std::io::{Read, Write};
use std::process::{Command, Stdio};

/// Decoded frames for media clips, keyed by clip id. Frames are RGBA8 at project size, project fps,
/// Constant speed is applied during decode; ramps use source-time indices.
/// A decoded window of consecutive frames, contiguous in memory. `first` is the global frame index of buf[0].
pub struct Frames { pub still:bool,pub working_linear:bool, pub quantized: std::sync::OnceLock<Vec<u8>>, pub linear_buf: Option<Vec<f32>>, pub buf: Vec<u8>, pub fs: usize, pub first: usize }
impl Frames {
    pub fn get_float(&self,g:usize)->Option<&[f32]>{let b=self.linear_buf.as_ref()?;let n=self.len();if n==0{return None}let i=g.saturating_sub(self.first).min(n-1);Some(&b[i*self.fs..(i+1)*self.fs])}
    pub fn len(&self) -> usize { if self.fs == 0 { 0 } else { self.linear_buf.as_ref().map(|b|b.len()).unwrap_or(self.buf.len()) / self.fs } }
    pub fn covers(&self, a: usize, b: usize) -> bool { self.len() > 0 && ((a >= self.first && b < self.first + self.len()) || (self.still && self.len() == 1 && self.first == 0)) }
    /// Global-index lookup, clamped into the window.
    pub fn get(&self, g: usize) -> Option<&[u8]> { let n = self.len(); if n == 0 { return None; } let i = g.saturating_sub(self.first).min(n - 1); let buf=if let Some(f)=&self.linear_buf{self.quantized.get_or_init(||f.iter().map(|v|(v.clamp(0.,1.)*255.+0.5) as u8).collect())}else{&self.buf};Some(&buf[i * self.fs..(i + 1) * self.fs]) }
}
impl std::ops::Index<usize> for Frames { type Output = [u8]; fn index(&self, i: usize) -> &[u8] { self.get(self.first+i).expect("no decoded frame") } }
mod silhouette_memo;
mod particle_history;

pub struct Cache { silhouettes:Option<std::sync::Arc<silhouette_memo::Memo>>, frames: HashMap<String, (String, std::sync::Arc<Frames>, temporal_media::Origin)>, /// Code clip frames per clip id: (signature, last slot asked for, slot -> canvas-size RGBA8). See codeclip.rs.
    code: HashMap<String, CodeSlots>, pub size: (u32, u32, f64), /// Export-only static layer cache (project is immutable for the cache's lifetime).
    pub export_mode: bool, proxy_clips: std::collections::BTreeMap<String,String>, /// Decode cache byte budget for this cache (None = the default `decode_cache_limit`); the real-time preview raises it so playback decodes in full windows.
    pub decode_budget: Option<usize>, decode_window_misses:u64, continuation:std::sync::Mutex<continuation::State>, temporal: std::sync::Mutex<temporal_media::Recent>, temporal_scope: bool, independent_rate_scope: bool, temporal_pins: HashMap<String,temporal_media::Origin>, static_insert_enabled: bool, sequence_inputs: std::sync::Arc<crate::sequence::pins::Prepared>, media_verified: crate::media_pins::Proofs, original_vfr_proofs: std::collections::BTreeMap<String,String>, picture_dissolve: Option<crate::ext::verified_op1a_source::PreparedPictureDissolve>, media_scope: bool, statics: std::sync::RwLock<HashMap<String, std::sync::Arc<StaticCrop>>> }
/// Rendered frames of one code clip: (signature, last slot prepared, slot -> canvas-size straight-alpha RGBA8).
type CodeSlots = (String, usize, std::collections::BTreeMap<usize, std::sync::Arc<Vec<u8>>>);
pub struct StaticCrop { x0: usize, y0: usize, x1: usize, y1: usize, d: Vec<f32> }
impl Cache { pub fn new() -> Self { Cache { silhouettes:None, frames: HashMap::new(), code: HashMap::new(), size: (0, 0, 0.0), export_mode: false, proxy_clips: Default::default(), decode_budget: None, decode_window_misses:0, continuation:Default::default(), temporal: Default::default(), temporal_scope: false, independent_rate_scope: false, temporal_pins: Default::default(), static_insert_enabled: true, sequence_inputs: Default::default(), media_verified: Default::default(), original_vfr_proofs: Default::default(), picture_dissolve: None, media_scope: false, statics: std::sync::RwLock::new(HashMap::new()) } } pub fn new_export() -> Self { let mut c = Cache::new(); c.export_mode = true; c } pub fn frames_of(&self, id: &str) -> Option<&Frames> { self.frames.get(id).map(|x| x.1.as_ref()) }
    pub(crate) fn multi_plane_snapshot_verified(&self,id:&str,sha:&str,index:usize)->bool{
        let marker=format!("|multi_plane_immutable_sha256={sha}");
        self.frames.get(id).is_some_and(|(sig,fr,_)|sig.ends_with(&marker)&&fr.covers(index,index))
    }
    /// Real uncached decode-window jobs admitted by this Cache. Alias reuse
    /// is free; each actual alias fallback is counted. Unlike elapsed time,
    /// this exposes a scan's algorithmic decode work under concurrent CI load.
    pub fn decode_window_miss_count(&self)->u64{self.decode_window_misses}
    /// A preview playback generation hashes each pinned original once;
    /// seeks/edits/restarts create new proof scopes, all windows recheck stamps.
    pub(crate) fn begin_media_preview_scope(&mut self){self.silhouettes=None;self.clear_original_continuation();self.media_verified.clear();self.media_scope=true;}
    /// Exclusive originals producer only. Cache snapshots never inherit a
    /// live continuation or its opt-in state.
    pub(crate) fn enable_original_continuation(&mut self){self.continuation.get_mut().unwrap_or_else(|e|e.into_inner()).enabled=std::env::var("KIMO_ORIGINAL_CONTINUATION").ok().as_deref()==Some("on");}
    fn clear_original_continuation(&mut self){if let Some(id)=self.continuation.get_mut().unwrap_or_else(|e|e.into_inner()).clear(){self.frames.remove(&id);}}
    pub(crate) fn original_continuation_expired(&mut self)->bool{self.continuation.get_mut().unwrap_or_else(|e|e.into_inner()).expired()}
    pub(crate) fn expire_original_continuation(&mut self){if self.original_continuation_expired(){self.clear_original_continuation();}}
    fn finish_original_continuation_delivery(&mut self)->Result<(),String>{self.continuation.get_mut().unwrap_or_else(|e|e.into_inner()).finish_delivery()}

    /// A cheap point-in-time copy for overlapping export: shares every decoded frame/code-slot buffer by
    /// Arc (no pixel data is duplicated), so a prefetch thread can decode the next window into its own
    /// `Cache` instance without aliasing the one the current batch's compose threads are reading.
    pub fn snapshot(&self) -> Cache { Cache { silhouettes:self.silhouettes.clone(), frames: self.frames.clone(), code: self.code.clone(), size: self.size, export_mode: self.export_mode, proxy_clips: self.proxy_clips.clone(), decode_budget: self.decode_budget, decode_window_misses:self.decode_window_misses, continuation:Default::default(), temporal: Default::default(), temporal_scope: self.temporal_scope, independent_rate_scope: self.independent_rate_scope, temporal_pins: self.temporal_pins.clone(), static_insert_enabled:self.static_insert_enabled, sequence_inputs:self.sequence_inputs.clone(), media_verified:self.media_verified.clone(), original_vfr_proofs:self.original_vfr_proofs.clone(), picture_dissolve:self.picture_dissolve.clone(), media_scope:self.media_scope, statics: std::sync::RwLock::new(self.statics.read().map(|g| g.clone()).unwrap_or_default()) } }
}

/// Still-image extensions the decoder holds as one looped frame (ffmpeg `-loop 1`). One list, read by
/// `decode` and by `import_media`'s check, so the two cannot drift apart.
pub const STILL_EXT: &[&str] = &["png", "jpg", "jpeg", "webp", "bmp", "exr", "tif", "tiff", "pfm"];

/// True when `path` ends with one of `STILL_EXT` (case-insensitive; the same test `decode` has always used).
pub fn is_still_path(path: &str) -> bool { let l = path.to_lowercase(); STILL_EXT.iter().any(|e| l.ends_with(e)) }

/// Refuse a single still image whose extension the decoder does not hold (e.g. .ppm, .tga, .heic). Before this
/// check such a file probed fine, imported, and then rendered flat with no error (v5.1 debt, 2026-10-18).
/// A still is what ffprobe reads with an image demuxer ("image2" or "*_pipe"); a numbered sequence (a %d path)
/// is read the same way and judged by its extension. Video, audio, animated GIF and .kimopx are not refused here.
pub fn check_importable(path: &str) -> Result<(), String> {
    if path.to_ascii_lowercase().ends_with(".kimoyuv10"){return Err("native .kimoyuv10 requires explicit reviewed foreign OP1a source binding; generic import refused".into())}
    if path.to_ascii_lowercase().ends_with(".dng"){return Err("DNG requires ingest_verified_dng_sequence and reviewed explicit native CFA calibration; generic import is refused".into())}
    // A numbered still sequence ("f_%04d.png") probed and imported, then failed only at render ("media stat: No such
    // file"), because an asset is one file. Refuse it here, at import / project load, with the way out (Naman m:48b79971).
    if is_still_path(path) && crate::deps::seq_frame(path, 0).is_some() {
        return Err(format!("image sequences are not supported: {path} is a numbered frame pattern, and a kimo asset is one file. Join the frames into a video first (e.g. ffmpeg -framerate 25 -i '{path}' -c:v libx264 -pix_fmt yuv420p frames.mp4) and import that, or import a single frame."));
    }
    if is_still_path(path) || path.ends_with(".kimopx") { return Ok(()); }
    let Ok(out) = Command::new("ffprobe").args(["-v", "error", "-show_entries", "format=format_name", "-of", "default=nw=1:nk=1", path]).output() else { return Ok(()) };
    if !out.status.success() { return Ok(()); }
    let format = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if format == "image2" || format.ends_with("_pipe") {
        let ext = std::path::Path::new(path).extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_else(|| "(no extension)".into());
        return Err(format!("unsupported image extension {ext}: {path} is a still image kimo cannot draw (read as {format}). kimo draws stills only from {}; convert it (e.g. to .png) and import again.", STILL_EXT.iter().map(|e| format!(".{e}")).collect::<Vec<_>>().join(", ")));
    }
    Ok(())
}

/// `check_importable`, remembered per path for the life of the process, for the decoder: a project that reached the
/// renderer without import_media (an older project file, a hand-edited path) gets the same error instead of a flat frame.
fn check_decodable(path: &str) -> Result<(), String> {
    if is_still_path(path) || path.ends_with(".kimopx") { return Ok(()); }
    static SEEN: std::sync::OnceLock<std::sync::Mutex<HashMap<String, Result<(), String>>>> = std::sync::OnceLock::new();
    let m = SEEN.get_or_init(|| std::sync::Mutex::new(HashMap::new()));
    if let Some(r) = m.lock().unwrap().get(path) { return r.clone(); }
    let r = check_importable(path);
    m.lock().unwrap().insert(path.to_string(), r.clone());
    r
}

pub fn probe(path: &str) -> Result<(u32, u32, f64, f64), String> {
    if path.to_ascii_lowercase().ends_with(".kimoyuv10"){return Err("native .kimoyuv10 requires reviewed foreign OP1a source admission".into())}
    if path.to_ascii_lowercase().ends_with(".dng"){return Err("DNG requires explicit reviewed native CFA source admission".into())}
    if path.ends_with(".kimopx") { let f=crate::pixels::read(path)?; return Ok((f.w as u32,f.h as u32,0.,25.)); }
    if [".tif",".tiff"].iter().any(|e|path.to_lowercase().ends_with(e)){let(w,h)=crate::color::interchange::tiff_size(path)?;return Ok((w,h,0.,25.))}
    if path.to_ascii_lowercase().ends_with(".exr"){let(w,h)=crate::color::exr_channels::native_still_size(path,false)?;return Ok((w,h,0.,25.))}
    if path.to_ascii_lowercase().ends_with(".dpx"){if let Ok((w,h))=crate::ext::verified_dpx::native_size(std::path::Path::new(path)){return Ok((w,h,0.,25.))}}
    let out = Command::new("ffprobe").args(["-v", "error", "-select_streams", "v:0", "-show_entries",
        "stream=width,height,r_frame_rate,duration:format=duration", "-of", "json", path])
        .output().map_err(|e| format!("ffprobe: {e}"))?;
    if !out.status.success() {
        return Err(format!("cannot probe {path}: {}", String::from_utf8_lossy(&out.stderr).trim()));
    }
    let metadata: serde_json::Value = serde_json::from_slice(&out.stdout)
        .map_err(|e| format!("invalid ffprobe metadata for {path}: {e}"))?;
    parse_probe_metadata(&metadata).map_err(|e| format!("cannot probe {path}: {e}"))
}

// WebM/Matroska commonly omit stream.duration while format.duration is known.
// Parse named fields, never treat N/A as a known zero duration.
fn parse_probe_metadata(v: &serde_json::Value) -> Result<(u32, u32, f64, f64), String> {
    fn finite_nonnegative(v: &serde_json::Value) -> Option<f64> {
        let n = v.as_f64().or_else(|| v.as_str()?.parse().ok())?;
        (n.is_finite() && n >= 0.).then_some(n)
    }
    let container_duration = finite_nonnegative(&v["format"]["duration"]);
    let stream = v["streams"].as_array().and_then(|streams| streams.first());
    let Some(s) = stream else {
        return container_duration
            .map(|d| (0, 0, d, 0.))
            .ok_or_else(|| "no video stream or finite container duration".into());
    };
    let dimension = |key: &str| {
        s[key]
            .as_u64()
            .and_then(|n| u32::try_from(n).ok())
            .filter(|n| *n > 0)
            .ok_or_else(|| format!("missing/invalid video {key}"))
    };
    let (w, h) = (dimension("width")?, dimension("height")?);
    let fps = s["r_frame_rate"]
        .as_str()
        .and_then(|r| {
            let (a, b) = r.split_once('/')?;
            let (a, b) = (a.parse::<f64>().ok()?, b.parse::<f64>().ok()?);
            let rate = a / b;
            (a.is_finite() && b.is_finite() && a > 0. && b > 0. && rate.is_finite()).then_some(rate)
        })
        .unwrap_or(30.);
    let stream_duration = finite_nonnegative(&s["duration"]);
    let duration = stream_duration
        .filter(|d| *d > 0.)
        .or(container_duration.filter(|d| *d > 0.))
        .or(stream_duration)
        .or(container_duration)
        .unwrap_or(0.);
    // Undated still images keep duration=0, matching existing import semantics.
    Ok((w, h, duration, fps))
}

#[cfg(test)]
mod probe_metadata_tests {
    use super::parse_probe_metadata;
    use serde_json::json;
    #[test]
    fn named_duration_fallbacks() {
        for d in [
            json!("N/A"),
            json!("NaN"),
            json!("inf"),
            json!(-1),
            json!(0),
            serde_json::Value::Null,
        ] {
            let v = json!({"streams":[{"width":320,"height":240,"r_frame_rate":"25/1","duration":d}],"format":{"duration":"32.480000"}});
            assert_eq!(parse_probe_metadata(&v).unwrap(), (320, 240, 32.48, 25.));
        }
        assert_eq!(parse_probe_metadata(&json!({"streams":[{"width":320,"height":240,"r_frame_rate":"30000/1001","duration":"2.5"}],"format":{"duration":"3.5"}})).unwrap(),(320,240,2.5,30000./1001.));
    }
    #[test]
    fn still_audio_and_invalid_metadata() {
        assert_eq!(
            parse_probe_metadata(
                &json!({"streams":[{"width":16,"height":16,"r_frame_rate":"0/0"}]})
            )
            .unwrap(),
            (16, 16, 0., 30.)
        );
        assert_eq!(
            parse_probe_metadata(&json!({"streams":[],"format":{"duration":"1.25"}})).unwrap(),
            (0, 0, 1.25, 0.)
        );
        assert!(parse_probe_metadata(&json!({})).is_err());
        assert!(parse_probe_metadata(&json!({"streams":[{"width":0,"height":16}]})).is_err());
    }
}

struct DecodeProcess(std::process::Child);
impl Drop for DecodeProcess{fn drop(&mut self){let _=self.0.kill();let _=self.0.wait();}}
const WINDOW: usize = 24;

/// The main source-to-project-canvas scale/fit ffmpeg filter string for a clip not using the subject-aware
/// reframe crop (which pins its own bicubic, see reframe.rs:ffmpeg_fit). `fit`: >=1.5 stretch to fill
/// exactly, >=0.5 cover (crop after an aspect-preserving upscale), else contain (letterbox/pillarbox pad).
/// V8.7.0: `lanczos` (audit #4) requests ffmpeg's `flags=lanczos` on the scale step instead of its
/// undecorated default (bicubic) -- gated by the caller on the same color_pipeline.enabled switch that
/// turns on linear-light compositing and TPDF dither, so pipeline-off (the default) keeps byte-identical
/// bicubic output. Pulled out of decode() as its own pure function so it's unit-testable without a decode.
pub fn clip_fit_filter(w: u32, h: u32, fit: f64, lanczos: bool) -> String {
    let flags = if lanczos { ":flags=lanczos" } else { "" };
    if fit >= 1.5 { format!("scale={w}:{h}{flags}") }
    else if fit >= 0.5 { format!("scale={w}:{h}:force_original_aspect_ratio=increase{flags},crop={w}:{h}") }
    else { format!("scale={w}:{h}:force_original_aspect_ratio=decrease{flags},pad={w}:{h}:(ow-iw)/2:(oh-ih)/2:color=black@0") }
}

/// V8.8.1 (quality audit #2): ffprobe's reported color tags for one source, cached per path for the life
/// of the process (same pattern as `check_decodable`'s SEEN cache -- decode() calls this once per window
/// and ffprobe is not free). None on any probe failure (missing ffprobe, no video stream, etc).
fn probe_color_tags(path: &str) -> Option<(u32, String, String, String)> {
    let out = Command::new("ffprobe").args(["-v","error","-select_streams","v:0","-show_entries","stream=height,color_space,color_transfer,color_primaries","-of","json",path]).output().ok()?;
    if !out.status.success() { return None; }
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).ok()?;
    let st = v.get("streams")?.as_array()?.first()?;
    let get = |k: &str| st.get(k).and_then(|x| x.as_str()).unwrap_or("unknown").to_string();
    Some((st.get("height")?.as_u64()? as u32, get("color_space"), get("color_transfer"), get("color_primaries")))
}

/// V8.8.1 (quality audit #2): HD (>=720 lines) content tagged with an SD matrix (bt470bg, smpte170m, or no
/// tag at all) and no primaries/transfer tag either is a strong signal of a bad upstream tag -- common on
/// real phone exports and re-encoded social media footage (the audit's own measured case:
/// talkinghead_real_final.mp4, 1280x720, color_space=bt470bg, color_transfer/color_primaries both absent).
/// ffmpeg's own decode already honours whatever IS tagged (measured correct, not a Kimo bug) -- this is
/// Kimo's own sanity layer on top, the convention most NLEs use for untagged/inconsistently-tagged HD
/// media: treat it as bt709 rather than trust a lone incomplete SD tag. Cached per path (see
/// `probe_color_tags`); logs one warning per path the first time it overrides.
pub(crate) fn mistagged_hd_source(path: &str) -> bool {
    static SEEN: std::sync::OnceLock<std::sync::Mutex<HashMap<String, bool>>> = std::sync::OnceLock::new();
    let m = SEEN.get_or_init(|| std::sync::Mutex::new(HashMap::new()));
    if let Some(r) = m.lock().unwrap().get(path) { return *r; }
    let r = probe_color_tags(path).map(|(h, space, transfer, primaries)| {
        let sd_or_untagged_matrix = !matches!(space.as_str(), "bt709" | "bt2020nc" | "bt2020c" | "smpte2085");
        let untagged = matches!(transfer.as_str(), "unknown" | "") && matches!(primaries.as_str(), "unknown" | "");
        let mistagged = h >= 720 && sd_or_untagged_matrix && untagged;
        if mistagged {
            eprintln!("color_tag_sanity: {path} is {h}p but tagged color_space={space} with no primaries/transfer -- decoding as bt709 instead of trusting the incomplete tag.");
        }
        mistagged
    }).unwrap_or(false);
    m.lock().unwrap().insert(path.to_string(), r);
    r
}

/// V8.11.0 (quality audit #7): detect an HDR-tagged media clip -- HLG (arib-std-b67) or PQ (smpte2084)
/// transfer, or bt2020 primaries with no recognizable SDR transfer tag (the common phone-camera case when
/// the transfer itself is missing; HLG is assumed there, the usual default for an untagged bt2020 phone
/// export). Returns the transfer name to decode with ("arib-std-b67" or "smpte2084"), or None for an
/// ordinary SDR clip. Cached per path (same pattern as mistagged_hd_source).
pub(crate) fn hdr_source(path: &str) -> Option<String> {
    static SEEN: std::sync::OnceLock<std::sync::Mutex<HashMap<String, Option<String>>>> = std::sync::OnceLock::new();
    let m = SEEN.get_or_init(|| std::sync::Mutex::new(HashMap::new()));
    if let Some(r) = m.lock().unwrap().get(path) { return r.clone(); }
    let r = probe_color_tags(path).and_then(|(_h, _space, transfer, primaries)| {
        if matches!(transfer.as_str(), "arib-std-b67" | "smpte2084") { return Some(transfer); }
        if primaries.starts_with("bt2020") && !matches!(transfer.as_str(), "bt709" | "iec61966-2-1" | "smpte170m") {
            return Some("arib-std-b67".to_string());
        }
        None
    });
    m.lock().unwrap().insert(path.to_string(), r.clone());
    r
}

/// V8.11.0 (quality audit #7): the zscale filter chain that decodes one HDR-tagged source to scene-linear
/// bt709-primaries light (the shared first half of both the measurement pass below and the real decode-time
/// tonemap in `decode()`). `npl=100` is the nominal-peak-luminance ffmpeg/zimg use to interpret HLG's
/// relative scene-referred signal (PQ ignores it, already absolute); kept fixed rather than measured, since
/// what actually needs to vary per clip is the *tonemap* knee (`estimate_hdr_peak` below), not this decode
/// step.
fn hdr_linear_filter(transfer: &str) -> String {
    format!("zscale=t=linear:npl=100:tin={transfer}:min=bt2020nc:pin=bt2020,format=gbrpf32le,zscale=p=bt709:t=linear:m=bt709:tin=linear:min=bt709:pin=bt2020,format=gbrpf32le")
}

/// V8.11.0 (quality audit #7): measure one HDR clip's actual highlight peak (relative to SDR reference
/// white = 1.0 in scene-linear bt709), so the tonemap filter's `peak=` parameter reflects what the clip
/// actually contains instead of ffmpeg's own per-frame auto-detect. Measured directly (CHANGELOG.md
/// v8.11.0): auto-detected peak on a synthetic HLG clip with no real extended-range content read as high as
/// 3.0 (saturated near-primary colours overshoot 1.0 in linear light even with no scene highlight involved)
/// and a tonemap curve parameterized on that reading visibly darkened and flattened footage that needed no
/// compression at all -- the opposite of the fix this version exists to ship. Samples 2 frames (10%/50% of
/// duration), decodes each through `hdr_linear_filter`, and returns the 99.9th percentile of all sampled
/// linear RGB channel values (a high percentile rather than the true max, so one outlier specular pixel
/// does not set the whole clip's tonemap knee) -- floored at 1.0 (never report a peak below reference
/// white, which would ask tonemap to compress non-existent headroom). Falls back to 1.0 (tonemap behaves as
/// a near-identity pass -- the safe default) on any probe/decode failure. Cached per (path, transfer).
fn estimate_hdr_peak(path: &str, transfer: &str) -> f64 {
    static SEEN: std::sync::OnceLock<std::sync::Mutex<HashMap<(String, String), f64>>> = std::sync::OnceLock::new();
    let m = SEEN.get_or_init(|| std::sync::Mutex::new(HashMap::new()));
    let key = (path.to_string(), transfer.to_string());
    if let Some(r) = m.lock().unwrap().get(&key) { return *r; }
    let peak = (|| -> Option<f64> {
        let (w, h, dur, _fps) = probe(path).ok()?;
        let (w, h) = (w as usize, h as usize);
        if w == 0 || h == 0 { return None; }
        let vf = hdr_linear_filter(transfer);
        let n = w.checked_mul(h)?.checked_mul(3)?;
        let mut vals: Vec<f32> = Vec::new();
        for frac in [0.1_f64, 0.5] {
            let t = (dur * frac).max(0.0);
            let out = Command::new("ffmpeg").args(["-v","error","-ss",&format!("{t}"),"-i",path,"-vf",&vf,"-frames:v","1","-f","rawvideo","-pix_fmt","gbrpf32le","-"]).output().ok()?;
            if !out.status.success() { continue; }
            let bytes = out.stdout;
            if bytes.len() < n.checked_mul(4)? { continue; }
            vals.extend(bytes[..n * 4].chunks_exact(4).map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]])));
        }
        if vals.is_empty() { return None; }
        vals.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        let idx = ((vals.len() as f64) * 0.999) as usize;
        Some((vals[idx.min(vals.len() - 1)] as f64).max(1.0))
    })().unwrap_or(1.0);
    m.lock().unwrap().insert(key, peak);
    peak
}

/// V8.9.3 (quality audit #5): native media fps, cached per path (same pattern as mistagged_hd_source) so
/// a clip decoded across many windowed calls only ever probes its own file once per process.
fn native_media_fps(path: &str) -> Option<f64> {
    static SEEN: std::sync::OnceLock<std::sync::Mutex<HashMap<String, Option<f64>>>> = std::sync::OnceLock::new();
    let m = SEEN.get_or_init(|| std::sync::Mutex::new(HashMap::new()));
    if let Some(r) = m.lock().unwrap().get(path) { return *r; }
    let r = probe(path).ok().map(|(_, _, _, fps)| fps).filter(|f| f.is_finite() && *f > 1.0);
    m.lock().unwrap().insert(path.to_string(), r);
    r
}

/// V8.9.3 (quality audit #5): when `frame_blend_conform` is on and this clip's native fps is measurably
/// below the project fps (plain unretimed playback, speed 1.0 -- a speed ramp or retime already has its
/// own deliberate frame math and is left alone), ffmpeg's `fps=` filter -- which just duplicates/drops
/// whole frames to hit the target rate -- is swapped for `minterpolate=mi_mode=blend`: a cheap cross-
/// dissolve of the two nearest source frames (no motion search, unlike `mi_mode=mci`), so a 24fps source
/// conformed to a 30fps project no longer shows a quarter of its frames as exact byte-for-byte repeats.
pub(crate) fn conform_fps_filter(p: &Project, c: &Clip, path: &str, speed: f64, is_img0: bool, seek_base: Option<(f64, i64)>) -> String {
    let eligible = p.frame_blend_conform && !is_img0 && seek_base.is_none() && !c.retimed() && (speed - 1.0).abs() < 1e-9;
    if eligible {
        if let Some(native) = native_media_fps(path) {
            if native < p.fps - 0.05 { return format!("minterpolate=fps={}:mi_mode=blend", p.fps); }
        }
    }
    format!("fps={}", p.fps)
}

/// Clips that are drawn only through another clip (a track matte's hidden source, a keyer's clean plate, a displacement
/// map's or set matte's driving clip, a gradient wipe's luma clip, a 3D particle sprite's layer): never composited
/// themselves. Shared with the hybrid export, which must not show them either.
pub(crate) fn hidden_ids(p: &Project) -> std::collections::HashSet<&str> {
    p.tracks.iter().flat_map(|tr| tr.clips.iter()).filter_map(|c| c.mask.as_ref().and_then(|m| m.matte.as_ref()).filter(|m| m.hide_source).map(|m| m.source.as_str()))
        .chain(p.tracks.iter().flat_map(|tr| tr.clips.iter()).filter_map(|c| match &c.source { Source::Particles3D(e) if e.sprite.kind == "layer" && e.sprite.hide_source && !e.sprite.clip_id.is_empty() => Some(e.sprite.clip_id.as_str()), _ => None })) // a Particles3D layer sprite's source is drawn only as the sprite
        // a keyer's clean-plate clip (strings.ref_clip) is hidden from the composite like a hidden track-matte source
        .chain(p.tracks.iter().flat_map(|tr| tr.clips.iter()).flat_map(|c| c.effects.iter()).filter(|e| e.kind == "keyer").filter_map(|e| e.strings.get("ref_clip").map(|s| s.as_str())))
        // a displacement map's / set matte's driving clip, unless it was asked to show (layerfx.rs)
        .chain(p.tracks.iter().flat_map(|tr| tr.clips.iter()).flat_map(|c| c.effects.iter()).filter(|e| crate::layerfx::KINDS.contains(&e.kind.as_str()) && e.strings.get("hide").map_or(true, |h| h == "1")).filter_map(|e| crate::layerfx::source_key(&e.kind).and_then(|k| e.strings.get(k)).map(|s| s.as_str())))
        .chain(p.tracks.iter().flat_map(|tr|tr.clips.iter()).flat_map(|c|c.effects.iter())
            .filter(|e|e.strings.get("hide_inputs").is_some_and(|s|s=="1")).flat_map(crate::layerfx::named_inputs))
        // a gradient wipe's luma clip drives the reveal only (pushwipe.rs)
        .chain(p.tracks.iter().flat_map(|tr| tr.clips.iter()).filter_map(|c| c.transition_in.as_ref().and_then(|t| t.spec.as_ref()).and_then(|s| s.luma_clip.as_deref()))).collect()
}

/// Decode `n` frames starting at global clip frame `a` (windowed: memory stays bounded for any clip length).
/// The real-time preview's decode transport: ffmpeg writes the window to a temp file that is read back whole. Several 1080p
/// layers at playback rate are hundreds of MB/s, which an OS pipe (a few KB per transfer on Windows) cannot carry; the
/// file goes through the OS cache. The command's last argument (`-`, stdout) is replaced by the file.
fn decode_via_file(cmd: &mut Command, max: usize, deadline: std::time::Duration) -> Result<Vec<u8>, String> {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    struct Tmp(std::path::PathBuf);
    impl Drop for Tmp { fn drop(&mut self) { let _ = std::fs::remove_file(&self.0); } }
    let tmp = Tmp(std::env::temp_dir().join(format!("kimo-decode-{}-{}.rgba", std::process::id(), NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed))));
    let args: Vec<std::ffi::OsString> = cmd.get_args().map(|a| a.to_os_string()).collect();
    let mut c = Command::new(cmd.get_program());
    c.args(&args[..args.len().saturating_sub(1)]).arg("-y").arg(&tmp.0);
    crate::guard::reserve(max + 1);
    crate::color::process::wait_command(&mut c, deadline)?;
    let len = std::fs::metadata(&tmp.0).map_err(|e| format!("decode output: {e}"))?.len() as usize;
    if len > max { return Err("decode output larger than requested".into()); }
    std::fs::read(&tmp.0).map_err(|e| format!("decode output: {e}"))
}

fn decode(p: &Project, c: &Clip, path: &str, a: usize, n: usize, seek_base: Option<(f64, i64)>, via_file: bool, limit: usize) -> Result<Frames, String> {
    decode_grid(p,c,path,a,n,seek_base,via_file,limit,false)
}
fn decode_grid(p: &Project, c: &Clip, path: &str, a: usize, n: usize, seek_base: Option<(f64, i64)>, via_file: bool, limit: usize, strict: bool) -> Result<Frames, String> {
    decode_grid_at(p,c,path,a,n,seek_base,via_file,limit,strict,p.fps,false)
}
fn decode_grid_at(p: &Project,c: &Clip,path:&str,a:usize,n:usize,seek_base:Option<(f64,i64)>,via_file:bool,limit:usize,strict:bool,fps:f64,independent:bool)->Result<Frames,String>{
    if c.native_vfr_timewarp.is_some()||matches!(&c.source,Source::Media{asset} if original_vfr::has_binding(p,asset)){return Err("bound original-native VFR requires exact presentation record-grid preparation; legacy FPS decoder refused".into())}
    let (w, h) = (p.width, p.height);
    if crate::ext::verified_op1a_source::binding(p,c).is_some(){
        if fps!=25.||independent{return Err("verified OP1a picture requires exact top-level 25fps native record clock".into())}
        let d=crate::ext::verified_op1a_source::decode_bound(p,c,path,a,n,limit)?;
        return Ok(Frames{still:false,working_linear:true,quantized:Default::default(),linear_buf:Some(d),buf:vec![],fs:w as usize*h as usize*4,first:a});
    }
    if crate::ext::verified_dng::binding(p,c).is_some(){
        let f=crate::ext::verified_dng::decode_bound(p,c,path,limit)?;
        return Ok(Frames{still:true,working_linear:true,quantized:Default::default(),linear_buf:Some(f.d),buf:vec![],fs:w as usize*h as usize*4,first:0});
    }
    if crate::ext::verified_dpx::binding(p,c).is_some(){
        let f=crate::ext::verified_dpx::decode_bound(p,c,path,limit)?;
        return Ok(Frames{still:true,working_linear:true,quantized:Default::default(),linear_buf:Some(f.d),buf:vec![],fs:w as usize*h as usize*4,first:0});
    }
    if crate::ext::flat_exr_aux::bound(c) {
        let f=crate::ext::flat_exr_aux::beauty_frame(p,c,path,limit)?;
        return Ok(Frames{still:true,working_linear:true,quantized:Default::default(),linear_buf:Some(f.d),buf:vec![],fs:w as usize*h as usize*4,first:0});
    }
    check_decodable(path)?;
    if path.ends_with(".kimopx") {
      let src=crate::pixels::read(path)?;
      let src=if crate::reframe::active(c){let(rx,ry)=crate::reframe::pos(c,0,fps);crate::reframe::crop_frame(&src,w as usize,h as usize,rx,ry)}else{src};
      let d=if src.w==w as usize && src.h==h as usize {src.d} else {crate::color::interchange::fit(&src,w as usize,h as usize,c.props.get("fit").map(|q|q.at(0.)).unwrap_or(0.))?};
      return Ok(Frames{still:true,working_linear:true,quantized:Default::default(),linear_buf:Some(d),buf:vec![],fs:w as usize*h as usize*4,first:0});
    }
    // Native flat EXR decoding is mandatory, rather than allowing a codec
    // subprocess to report success with missing PIZ tiles rendered black.
    // Registered AOV beauty was handled above; ordinary sources declare
    // straight alpha and use the same explicit project/clip input transform.
    if path.to_ascii_lowercase().ends_with(".exr") {
        let fs=(w as usize).checked_mul(h as usize).and_then(|n|n.checked_mul(4)).ok_or("EXR canvas size overflow")?;
        let fitting=fs.checked_mul(5).ok_or("EXR canvas memory overflow")?;
        let budget=limit.checked_sub(fitting).ok_or("EXR fit exceeds decoder cache budget")?;
        let mut src=crate::color::exr_channels::native_still_frame(path,budget)?;
        crate::resource_limits::reserve(fitting)?;
        crate::color::pipeline::input(p,c,&mut src)?;
        let src=if crate::reframe::active(c){let(rx,ry)=crate::reframe::pos(c,0,p.fps);crate::reframe::crop_frame(&src,w as usize,h as usize,rx,ry)}else{src};
        let d=if src.w==w as usize&&src.h==h as usize {src.d} else {crate::color::interchange::fit(&src,w as usize,h as usize,c.props.get("fit").map(|q|q.at(0.)).unwrap_or(0.))?};
        if p.color_pipeline.enabled {
            return Ok(Frames{still:true,working_linear:true,quantized:Default::default(),linear_buf:Some(d),buf:vec![],fs,first:0});
        }
        let buf=to_rgba8(&Frame{w:w as usize,h:h as usize,d});
        return Ok(Frames{still:true,working_linear:false,quantized:Default::default(),linear_buf:None,buf,fs,first:0});
    }
    if p.color_pipeline.enabled&&[".tif",".tiff"].iter().any(|e|path.to_lowercase().ends_with(e)){
      let mut src=crate::color::interchange::tiff_frame(path,limit)?;
      let fit=c.props.get("fit").map(|q|q.at(0.)).unwrap_or(0.);
      crate::color::pipeline::input(p,c,&mut src)?;
      let src=if crate::reframe::active(c){let(rx,ry)=crate::reframe::pos(c,0,fps);crate::reframe::crop_frame(&src,w as usize,h as usize,rx,ry)}else{src};
      let d=crate::color::interchange::fit(&src,w as usize,h as usize,fit)?;
      return Ok(Frames{still:true,working_linear:true,quantized:Default::default(),linear_buf:Some(d),buf:vec![],fs:w as usize*h as usize*4,first:0})
    } let is_img0 = is_still_path(path); let (a, n) = if is_img0 { (0, 1) } else { (a, n) };
    let (in_pt, speed, span, a_rel) = if c.reverse_picture.is_some(){(0.0,1.0,(a+n) as f64/fps,a)}else if let Some((st, fbase)) = seek_base { let rel = (a as i64 - fbase).max(0) as usize; (st, 1.0, (rel+n) as f64 / fps, rel) } else if c.retimed() { (c.picture_decode_in(fps), 1.0, (a+n) as f64 / fps, a) } else { (c.in_point, c.speed, (a+n) as f64 / fps * c.speed, a) };
    let fit = c.props.get("fit").map(|q| q.at(0.0)).unwrap_or(0.0);
    let fitf = if crate::reframe::active(c) { crate::reframe::ffmpeg_fit(c, w, h, fps, a, n) } else { clip_fit_filter(w, h, fit, p.linear()) };
    // V8.6.1/8.6.2: in-process libav decode, opt-in via KIMO_DECODER=libav AND the "libav" cargo feature
    // (default stays the ffmpeg pipe below until proven; the feature is also off by default as of 8.6.2,
    // so a default build needs no libav*-dev headers or clang). Only attempted for the scope
    // libav_decode::supported() states (ordinary 8-bit video, constant speed 1.0, no
    // retime/reframe/seek_base/color-management/stills); anything outside that, or any libav error, falls
    // straight through to the existing pipe path -- this can never make an export fail that would
    // otherwise have succeeded.
    #[cfg(feature = "libav")]
    if !strict && seek_base.is_none() && std::env::var("KIMO_DECODER").ok().as_deref() == Some("libav") {
        let is_native_fit_ext = p.color_pipeline.enabled && path.to_ascii_lowercase().ends_with(".pfm");
        if crate::libav_decode::supported(p.color_pipeline.enabled, c.retimed(), speed, crate::reframe::active(c), is_img0, false, is_native_fit_ext) {
            let fs = (w as usize).checked_mul(h as usize).and_then(|v| v.checked_mul(4));
            if let Some(fs) = fs {
                crate::guard::reserve(fs.saturating_mul(n.max(1)));
                if let Ok(buf) = crate::libav_decode::decode_window(path, w, h, fit, in_pt, fps, a, n) {
                    return Ok(Frames { still: is_img0, working_linear: false, quantized: Default::default(), linear_buf: None, buf, fs, first: a });
                }
            }
        }
    }
    // V8.6.2: this build has no "libav" feature compiled in. KIMO_DECODER=libav is a no-op here (one
    // warning, logged once per process) and every decode falls through to the pipe path below.
    #[cfg(not(feature = "libav"))]
    if std::env::var("KIMO_DECODER").ok().as_deref() == Some("libav") {
        static WARNED: std::sync::OnceLock<()> = std::sync::OnceLock::new();
        WARNED.get_or_init(|| {
            eprintln!("KIMO_DECODER=libav requested, but this build was compiled without the \"libav\" cargo feature -- falling back to the ffmpeg pipe decoder for every clip.");
        });
    }
    let float_source=p.color_pipeline.enabled&&path.to_ascii_lowercase().ends_with(".pfm");
    let native_fit=float_source||(p.color_pipeline.enabled&&p.color_pipeline.linear_resample);
    let pix=if float_source{"gbrapf32le"}else if p.color_pipeline.enabled{"rgba64le"}else{"rgba"};
    // V8.8.1: when color_tag_sanity is on and this source is a mistagged/untagged HD clip, force bt709
    // interpretation via `setparams` BEFORE any scale/format conversion reads the (wrong) tag -- ffmpeg's
    // automatic YUV->RGB matrix selection (inside `scale`/`format`) reads frame-tagged metadata, so
    // overriding the tag here, first in the filter chain, is what actually changes the decoded colour.
    // V8.11.0 (quality audit #7): HDR (HLG/PQ) source footage takes priority over the color_tag_sanity
    // mistag check above -- a clip hdr_source() identifies is never also "mistagged SD" (its color_space is
    // bt2020nc/bt2020c, excluded from mistagged_hd_source's sd_or_untagged_matrix test), so the two never
    // actually compete for the same clip.
    // V8.11.1: the HDR branch must only win for a clip hdr_source() actually identifies as HDR -- the
    // V8.11.0 version keyed this purely on the project-level `p.hdr_tonemap` flag, so once auto_edit turned
    // that on (default true) EVERY clip took this branch, and a non-HDR clip (hdr_source() -> None) fell
    // straight to an empty override instead of ever reaching the color_tag_sanity mistag check below --
    // silently dropping the bt709 retag a mistagged/untagged SD clip (e.g. a bt470bg phone export with no
    // transfer/primaries tag) depends on. Fixed: only take the HDR path when this specific clip IS HDR.
    let color_override = if let Some(transfer) = if p.hdr_tonemap && !is_img0 { hdr_source(path) } else { None } {
        let peak = estimate_hdr_peak(path, &transfer);
        format!("zscale=t=linear:npl=100:tin={transfer}:min=bt2020nc:pin=bt2020,format=gbrpf32le,zscale=p=bt709:t=linear:m=bt709:tin=linear:min=bt709:pin=bt2020,tonemap=tonemap=mobius:desat=0:peak={peak},zscale=t=bt709:m=bt709:p=bt709:r=tv:tin=linear:min=bt709:pin=bt709,format=gbrp,")
    } else if p.color_tag_sanity && !is_img0 && mistagged_hd_source(path) {
        "setparams=colorspace=bt709:color_primaries=bt709:color_trc=bt709,".to_string()
    } else {
        String::new()
    };
    let fps_filter = if independent {let (num,den)=crate::sequence::rate::rational(fps)?;format!("fps={num}/{den}")} else {conform_fps_filter(p,c,path,speed,is_img0,seek_base)};
    let vf = format!("{color_override}setpts=PTS/{},{},trim=start_frame={a_rel}:end_frame={},setpts=PTS-STARTPTS,{},format={pix}",speed.max(0.01),fps_filter,a_rel+n,fitf);
    let is_img = is_still_path(path);
    let loop_args: Vec<&str> = if is_img { vec!["-loop", "1"] } else { vec![] };
    let fs = (w * h * 4) as usize;


    let (dw,dh)=if native_fit{let(q,r,_,_)=probe(path)?;(q as usize,r as usize)}else{(w as usize,h as usize)};
    let raw_fs=dw.checked_mul(dh).and_then(|v|v.checked_mul(4)).ok_or("source dimensions overflow")?;
    let estimate=raw_fs.max(fs).checked_mul(if p.color_pipeline.enabled{8}else{1}).ok_or("decode allocation overflow")?.checked_mul(n.max(1)).ok_or("decode allocation overflow")?;
    if estimate>limit{return Err("decode request exceeds bounded cache; reduce size/duration or use windowed timing".into())}
    crate::guard::reserve(estimate);
    let vf=if native_fit{format!("setpts=PTS/{},{},trim=start_frame={a_rel}:end_frame={},setpts=PTS-STARTPTS,format={pix}",speed.max(0.01),fps_filter,a_rel+n)}else{vf};
    // Keep hardware/software decoder identity: a CPU candidate never
    // replaces a route whose canonical decoder is configured for NVDEC.
    let hwaccel: &[&str] = if crate::hw::nvdec_for(path) { &["-hwaccel", "cuda"] } else { &[] };
    // Use the explicit verified original seek only on a narrowly admitted
    // exact native grid. Unqualified VFR/mixed clocks or a failed raw/PTS
    // proof retain the canonical decode from the clip's authored in-point.
    let mut require_complete=false;
    if hwaccel.is_empty() && !strict && !independent && !native_fit && !is_img && !p.color_pipeline.enabled && seek_base.is_none()
        && color_override.is_empty() && a_rel as f64 >= 2.0 * fps
        && std::env::var("KIMO_DECODE_SEEK").ok().as_deref()==Some("on") {
        match certified_seek::try_decode(p,c,path,a_rel,n,&fitf,fs,fps){
            certified_seek::Attempt::Exact(buf)=>return Ok(Frames{still:false,working_linear:false,quantized:Default::default(),linear_buf:None,buf,fs,first:a}),
            certified_seek::Attempt::CanonicalRequired=>require_complete=true,
            certified_seek::Attempt::NotAdmitted=>{},
        }
    }
    let mut command=Command::new("ffmpeg");
    command.args(["-v","error"]).args(&loop_args).args(hwaccel).args(["-ss",&format!("{in_pt}")]);
    // A VFR picture may be held until a much later PTS. Do not synthesize
    // EOF at the end of a temporal request. trim + -frames:v bound output.
    if is_img { command.args(["-t",&format!("{span}")]); }
    command.args(["-i",path,"-vf",&vf,"-frames:v",&n.max(1).to_string(),"-fps_mode","passthrough","-f","rawvideo","-pix_fmt",pix,"-"]);
    // -fps_mode passthrough: the filter chain already conforms the rate (fps=) and the buffer is indexed frame by frame,
    // so each filtered frame must be written exactly once. Since FFmpeg 7, setpts no longer carries the frame rate to the
    // rawvideo muxer, which then assumes 25 fps and duplicates frames to fill it (wrong frames for retimes, holds, reverse).
    // EXR: no -apply_trc (FFmpeg 9 removed the option and refuses the whole command; its default is already linear).
    let mut buf=Vec::new();
    let linear_buf=if native_fit{
        let bytes_per_frame=raw_fs.checked_mul(if float_source{4}else{2}).ok_or("native frame size overflow")?;
        let converter=if float_source{None}else{Some(crate::color::pipeline::Input16::new(p,c)?)};
        let peak=bytes_per_frame.checked_mul(2).and_then(|v|v.checked_add(raw_fs.checked_mul(4)?)).and_then(|v|v.checked_add(fs.checked_mul(4)?.checked_mul(n.max(1).checked_add(1)?)?)).ok_or("native streaming allocation overflow")?;
        crate::guard::reserve(peak);
        let mut stream=crate::color::process::DecodeStream::new(&mut command,bytes_per_frame,n.max(1),crate::color::process::decode_deadline(n.max(1)))?;
        let mut values:Vec<f32>=Vec::new();values.try_reserve_exact(fs.checked_mul(n.max(1)).ok_or("decode buffer size overflow")?).map_err(|e|format!("cannot allocate the decode buffer for {n} frames ({} MB): {e}",fs.saturating_mul(n.max(1)).saturating_mul(4)>>20))?;
        let mut fi=0usize;
        while let Some(frame)=stream.next()?{
         let d=if float_source{crate::color::interchange::unpack(&frame,dw,dh)}else{converter.as_ref().ok_or("missing integer input converter")?.decode(&frame)};
         let fitted=d.and_then(|d|{let mut source=Frame{w:dw,h:dh,d};if float_source{crate::color::pipeline::input(p,c,&mut source)?;}
          if crate::reframe::active(c){let(rx,ry)=crate::reframe::pos(c,a+fi,fps);source=crate::reframe::crop_frame(&source,w as usize,h as usize,rx,ry);}
          crate::color::interchange::fit(&source,w as usize,h as usize,fit)});values.extend(fitted?);fi+=1;
        }
        stream.finish()?;Some(values)
    }else{
        let bytes_per_frame=fs.checked_mul(if p.color_pipeline.enabled{2}else{1}).ok_or("decode frame size overflow")?;
        let max=bytes_per_frame.checked_mul(n.max(1)).ok_or("decode output size overflow")?;
        let tq=std::time::Instant::now(); buf=if via_file{decode_via_file(&mut command,max,crate::color::process::decode_deadline(n.max(1)))?}else{crate::color::process::decode_capture(&mut command,max,crate::color::process::decode_deadline(n.max(1)))?}; stage(9,tq);
        if buf.len()%bytes_per_frame!=0{return Err("truncated project-sized decode output".into())}
        if p.color_pipeline.enabled{let values=buf.chunks_exact(2).map(|v|u16::from_le_bytes([v[0],v[1]]) as f32/65535.).collect();buf=Vec::new();Some(values)}else{None}
    };
    if require_complete && buf.len()!=fs.checked_mul(n).ok_or("canonical seek fallback byte overflow")? { return Err("canonical seek fallback did not cover the complete certified original window".into()); }
    let k = buf.len() / fs; buf.truncate(k * fs);
    Ok(Frames { still:is_img,working_linear:native_fit,quantized:Default::default(),linear_buf, buf, fs, first: a })
}

pub(crate) fn media_index(c:&Clip,lt:f64,fps:f64)->usize{if c.reverse_picture.is_some(){return crate::reverse_picture::source_index(c,lt,fps).unwrap_or(usize::MAX)}if let Some((a,_,_))=c.remap_pos(lt.max(0.),fps){return a}if c.has_speed_ramp(){return c.source_index(lt,fps)}(lt.max(0.)*fps+1e-6).floor() as usize}
pub(crate) fn media_total(c:&Clip,fps:f64)->usize{
    if c.reverse_picture.is_some(){return crate::reverse_picture::span(c,fps).map(|(_,end)|end).unwrap_or(1);}
    if c.time_remap.is_none(){if let Some(clock)=&c.analytic_speed_curve{
        let (local,held)=match c.time_mode{TimeMode::Freeze{at}=>(at.max(0.),true),_=>(c.duration,clock.rate_at((c.duration-1e-9).max(0.))==0.)};
        let x=(c.source_time(local)+c.picture_source_phase(fps))*fps;
        let x=if (x-x.round()).abs()<1e-6{x.round()}else{x};
        // Non-held pictures obey the existing half-open out-point. A true
        // plateau/freeze can display an exact endpoint frame after slicing.
        return (if held{(x.floor() as usize).saturating_add(1)}else{x.ceil() as usize}).max(1);
    }}
    let span=if c.time_remap.is_some(){c.remap_span(0.,c.duration).1+1./fps}else if c.has_speed_ramp(){c.source_time(c.duration)}else{c.duration};((span*fps).ceil() as usize).max(1)
}
mod certified_seek;
pub(crate) mod certified_copy;
pub(crate) mod sealed_shot;
pub(crate) mod verified_job;
pub(crate) mod original_vfr;
mod continuation;
mod decode_budget;
mod nested_inputs;
mod temporal_media;
pub(crate) mod host_shutter;
pub(crate) use temporal_media::{temporal_scoped_cache,temporal_source_frame,temporal_needs_scoped_cache};
mod memory_plan;

pub fn prepare(p: &Project, cache: &mut Cache) -> Result<(), String> { prepare_at(p, cache, None) }

/// Decode media clips (only those active at `t` when given). Re-decodes when clip timing/speed/project size changed.
pub fn prepare_at(p: &Project, cache: &mut Cache, t: Option<f64>) -> Result<(), String> { match t { Some(t) => prepare_range(p, cache, t, t), None => prepare_range(p, cache, f64::MIN, f64::MAX) } }

/// Decode clips overlapping [t0, t1] and evict decoded clips outside it (bounds memory).
pub fn prepare_range(p: &Project, cache: &mut Cache, t0: f64, t1: f64) -> Result<(), String> {prepare_window(p,cache,t0,t1,WINDOW,false,false)}
/// Export-only bounded lookahead amortizes stable prefix decode without changing fps phase.
pub fn prepare_export_range(p:&Project,cache:&mut Cache,t0:f64,t1:f64)->Result<(),String>{prepare_window(p,cache,t0,t1,256,false,false)}
/// Explicit editing preview. Ordinary preparation and export always select originals.
pub fn prepare_preview_range(p:&Project,cache:&mut Cache,t0:f64,t1:f64)->Result<(),String>{prepare_window(p,cache,t0,t1,WINDOW,true,false)}
/// Random-access analysis (get_scopes/lint_edit's picture scan and friends): a big (export-sized)
/// lookahead window, same as prepare_export_range, plus permission to use a cached short-GOP
/// analysis proxy (analysis_proxy.rs) with a near-keyframe seek when one is available and the clip
/// is a plain, non-retimed, speed==1 clip in an SDR (non-color-managed) project. Falls back to the
/// original at the first sign of trouble, exactly like the preview proxy does. Export never calls
/// this; it always calls prepare_export_range, which never touches a proxy.
/// KR2: counted PER-THREAD without a new thread-local static (the task bars adding one; this engine has
/// a real history of thread-local render-state bugs - see tests/render_state_leak.rs). Keyed by
/// `std::thread::current().id()` in a shared, lazily-built `Mutex<HashMap<..>>` instead: Rust's
/// default test harness gives every `#[test]` fn its own OS thread, so this is just as immune to
/// unrelated tests calling lint_edit / get_scopes concurrently in the same binary as a real
/// thread-local would be, with no new thread-local storage anywhere in the engine. Pins how many
/// times real preparation work for an analysis sample actually runs - see director_tools.rs's
/// picture scan, which used to call this itself AND rely on get_scopes calling it again for the
/// exact same instant.
pub static ANALYSIS_PREPARE_CALLS: std::sync::LazyLock<std::sync::Mutex<std::collections::HashMap<std::thread::ThreadId, usize>>> = std::sync::LazyLock::new(|| std::sync::Mutex::new(std::collections::HashMap::new()));
pub fn analysis_prepare_call_count() -> usize { *ANALYSIS_PREPARE_CALLS.lock().unwrap().get(&std::thread::current().id()).unwrap_or(&0) }
/// One frame for a draft look (observe, expect): the analysis path (short-GOP proxy when there is one) with a tiny
/// decode window, so a single frame costs a seek and a few frames of decode instead of a 256-frame window.
pub fn prepare_draft_at(p:&Project,cache:&mut Cache,t:f64)->Result<(),String>{prepare_window(p,cache,t,t,4,false,true)}
/// Real-time preview (preview_stream.rs): the playback window ahead of the playhead with the usual sequential lookahead, preview
/// proxies when enabled, else the short-GOP analysis proxies (never waited for: callers hold an `analysis_proxy::NonBlocking`).
/// Decodes the usual 24-frame windows (capped by the cache's budget).
pub fn prepare_stream_range(p:&Project,cache:&mut Cache,t0:f64,t1:f64)->Result<(),String>{prepare_window(p,cache,t0,t1,WINDOW,true,true)}
/// One real-time-preview frame now (a scrub): the same proxies and direct seek, a one-frame window.
pub fn prepare_stream_frame(p:&Project,cache:&mut Cache,t:f64)->Result<(),String>{prepare_window(p,cache,t,t,1,true,true)}
/// Source-accurate single-frame review: original media and export-conform timing with no lookahead.
pub fn prepare_original_scrub_frame(p:&Project,cache:&mut Cache,t:f64)->Result<(),String>{prepare_window(p,cache,t,t,1,false,false)}
pub fn prepare_analysis_range(p:&Project,cache:&mut Cache,t0:f64,t1:f64)->Result<(),String>{*ANALYSIS_PREPARE_CALLS.lock().unwrap().entry(std::thread::current().id()).or_insert(0)+=1;prepare_window(p,cache,t0,t1,256,false,true)}
/// A sequential QC scan is an original-media check, not an interactive
/// proxy workflow. Never transcode a whole shot simply to inspect it, or
/// change the selected picture source when a background proxy finishes.
pub(crate) fn prepare_lint_range(p:&Project,cache:&mut Cache,t:f64)->Result<(),String>{
    *ANALYSIS_PREPARE_CALLS.lock().unwrap().entry(std::thread::current().id()).or_insert(0)+=1;
    prepare_window(p,cache,t,t,256,false,false)
}

impl Cache {
    pub fn proxy_assets(&self)->Vec<String>{self.proxy_clips.values().cloned().collect::<std::collections::BTreeSet<_>>().into_iter().collect()}
    pub(crate) fn proxy_variant(&self)->u128 {
        if self.proxy_clips.is_empty(){return 0}
        use std::hash::{Hash,Hasher};
        let mut h=std::collections::hash_map::DefaultHasher::new();self.proxy_clips.hash(&mut h);
        ((h.finish() as u128)<<64)|0x70726f78795f7631
    }
}
fn decode_cost(p:&Project, a:&Asset, path:&str, count:usize)->memory_plan::DecodeCost {
        if let Some(heap)=crate::ext::verified_op1a_source::decode_heap(p,&a.id,count){return memory_plan::DecodeCost{heap,child:0}}
        if let Some(heap)=crate::ext::verified_dng::decode_heap(p,&a.id){return memory_plan::DecodeCost{heap,child:0}}
        let canvas = (p.width as usize).saturating_mul(p.height as usize).saturating_mul(4);
        let source = (a.width as usize).saturating_mul(a.height as usize).saturating_mul(4).max(canvas);
        let lower = path.to_ascii_lowercase();
        let native_tiff = p.color_pipeline.enabled && [".tif", ".tiff"].iter().any(|ext| lower.ends_with(ext));
        let pixels = lower.ends_with(".kimopx");
        let native_exr = lower.ends_with(".exr");
        let float_source = p.color_pipeline.enabled && lower.ends_with(".pfm");
        let native = float_source || p.color_pipeline.enabled && p.color_pipeline.linear_resample;
        let count = count.max(1);
        let heap = if native_exr { source.saturating_mul(8).saturating_add(canvas.saturating_mul(5)).saturating_add(16usize<<20) }
            else if native_tiff { source.saturating_mul(8).saturating_add(canvas.saturating_mul(4)) }
            else if pixels { source.saturating_mul(4).saturating_add(canvas.saturating_mul(4)) }
            else if native {
                // Same streaming bound as decode(), using original source
                // metadata (at least the canvas) for selected proxies too.
                source.saturating_mul(if float_source { 12 } else { 8 })
                    .saturating_add(canvas.saturating_mul(4).saturating_mul(count.saturating_add(1)))
            } else { canvas.saturating_mul(count).saturating_mul(if p.color_pipeline.enabled { 8 } else { 1 }) };
        let child = if native_exr || native_tiff || pixels { 0 } else {
            // Conservative process/codec/filter-frame estimate, not a hard
            // upper bound on every possible external decoder's allocation.
            (64usize << 20).saturating_add(source.saturating_mul(12))
        };
        memory_plan::DecodeCost { heap, child }
}
/// One clip's decode window, collected by `prepare_window` and decoded after its loop (`alias`: same window as an earlier job).
struct DecodeJob<'a> { c: &'a Clip, apath: String, orig: String, start: usize, count: usize, seek_base: Option<(f64, i64)>, sig: String, ia: usize, ib: usize, selected: bool, using_preview_proxy: bool, alias: Option<usize>, via_file: bool, fps:f64, independent:bool, history:bool, history_origin:Option<temporal_media::Origin>, joint_snapshot:Option<(std::path::PathBuf,crate::proxy::Fingerprint)>, original_vfr:Option<original_vfr::Window<'a>> }
fn prepare_window(p: &Project, cache: &mut Cache, t0: f64, t1: f64, window:usize, preview:bool, analysis:bool) -> Result<(), String> {
    cache.silhouettes=None;
    crate::sequence::validate_snapshot(p)?;
    crate::reverse_picture::validate_project(p)?;
    original_vfr::validate_project(p)?;
    crate::ext::verified_dpx::validate_project(p)?;
    crate::ext::verified_dng::validate_project(p)?;
    crate::ext::verified_op1a_source::validate_project(p)?;
    crate::ext::verified_op1a_source::validate_picture_dissolves(p)?;
    crate::ext::aaf_tools::verified_external_edit::validate_project(p)?;
    cache.sequence_inputs=crate::sequence::pins::prepare(p,&cache.sequence_inputs,cache.export_mode)?;
    if !cache.export_mode&&!cache.temporal_scope&&!cache.media_scope {cache.media_verified.clear();}
    crate::color::pipeline::validate_hlg_reference_input_project(p)?;
    cache.proxy_clips.clear();
    *cache.temporal.get_mut().unwrap_or_else(|e| e.into_inner()) = Default::default();
    if !t0.is_finite()||!t1.is_finite()||t1<t0{return Err("decode range requires finite ordered times".into())}
    if cache.size != (p.width, p.height, p.fps) {
        cache.clear_original_continuation();
        cache.frames.clear(); cache.code.clear();
        cache.statics.write().unwrap_or_else(|e| e.into_inner()).clear();
        cache.size = (p.width, p.height, p.fps);
    }
    let all = t0 == f64::MIN;
    let plan=if cache.temporal_scope{
        nested_inputs::Plan::build_with_history(p,t0,t1,all,cache.independent_rate_scope,false)?
    }else{
        nested_inputs::Plan::build(p,t0,t1,all,cache.independent_rate_scope)?
    };
    let flat = plan.clips;
    let times = plan.times;
    let owners=plan.owners;
    let history_media=plan.history_media;
    let active: std::collections::HashSet<String> = times.keys().cloned().collect();
    if !all {
        cache.frames.retain(|k, _| active.contains(k)); cache.code.retain(|k, _| active.contains(k));
        cache.statics.write().unwrap_or_else(|e| e.into_inner()).retain(|k, _| active.contains(k));
    }
    let (adapted_limit, media_count) = decode_budget::active_budget(p, &flat, &active, cache.export_mode);
    let joint_active=flat.iter().any(|c| active.contains(&c.id)&&crate::vfx_graph::projective_roto::joint::clip_has(c));
    let native_vfr_active=flat.iter().any(|c|active.contains(&c.id)&&matches!(&c.source,Source::Media{asset}if original_vfr::has_binding(p,asset)));
    let mut continuation_allowed=!native_vfr_active&&!joint_active&&!all&&!preview&&!analysis&&!cache.temporal_scope&&!cache.independent_rate_scope&&media_count==1&&cache.continuation.get_mut().unwrap_or_else(|e|e.into_inner()).enabled;
    let stale_cursor=cache.continuation.get_mut().unwrap_or_else(|e|e.into_inner()).id().is_some_and(|id|!active.contains(id));
    if !continuation_allowed||stale_cursor||cache.original_continuation_expired(){
        cache.clear_original_continuation();
        if stale_cursor {continuation_allowed=false;}
    }
    else {
        // A one-source sequential delivery's already accepted in-memory
        // pixels cannot change when the pathname changes. Do not rehash a
        // complete original on every tiny compose batch that reuses them.
        // Actual new native decode/replay windows verify full source identity
        // before and after reading; final movie publication checks it again.
        let bound_delivery=cache.export_mode&&cache.continuation.get_mut().unwrap_or_else(|e|e.into_inner()).has_delivery_evidence();
        if !bound_delivery {
            if let Err(e)=cache.continuation.get_mut().unwrap_or_else(|e|e.into_inner()).refresh(){
                cache.clear_original_continuation();continuation_allowed=false;
                if cache.export_mode{return Err(format!("original sequential delivery identity changed: {e}"));}
            }
        }
    }

    // Explicit preview/stream callers retain control of their decode budget.
    let mut limit = cache.decode_budget.unwrap_or(adapted_limit);
    // Explicit reviewed AAF transition windows reserve their peak separately
    // and share the immutable prepared blend across render-worker snapshots.
    if let Some(range)=crate::ext::verified_op1a_source::aaf_dissolve_intersection(p,t0,t1,all) {
        let (single_resident,single_peak,_)=crate::ext::verified_op1a_source::aaf_dissolve_prepare_cost(p,1)?;
        if cache.decode_budget.is_none(){
            limit=decode_budget::budget_for_need(limit,decode_budget::effective_heap(),cache.export_mode,single_peak.max(adapted_limit.saturating_add(single_resident)));
        }
        let reuse=cache.picture_dissolve.as_ref().is_some_and(|v|v.reusable(p,range,limit));
        if !reuse {
            cache.frames.clear(); cache.picture_dissolve=None;
            let count=usize::try_from(range.1-range.0+1).map_err(|_|"AAF dissolve decode count overflow")?;
            let (_,peak,child)=crate::ext::verified_op1a_source::aaf_dissolve_prepare_cost(p,count)?;
            let mem=crate::guard::MemProfile::host();
            if memory_plan::decode_wave(&[Some(memory_plan::DecodeCost{heap:peak,child})],0,1,mem.budget.saturating_sub(mem.live),mem.available.unwrap_or(usize::MAX))==0 {
                return Err("reviewed AAF dissolve exceeds cache budget or sequential decoder host headroom".into());
            }
        }
        let prepared=crate::ext::verified_op1a_source::prepare_aaf_picture_dissolve(p,range,cache.picture_dissolve.take(),&mut cache.original_vfr_proofs,limit)?;
        limit=limit.checked_sub(prepared.bytes()).ok_or("reviewed AAF dissolve uses all decoder cache budget")?;
        cache.picture_dissolve=Some(prepared);
    }else{cache.picture_dissolve=None;}

    if !all{let budget=limit/media_count;cache.frames.retain(|_,(_,fr,_)|fr.buf.len()+fr.linear_buf.as_ref().map(|b|b.len()*5).unwrap_or(0)<=budget);}
    // The windows to decode are collected first and decoded after the loop: one at a time as before, or in parallel (each its
    // own ffmpeg) when several clips need one; results go into the cache in clip order, so the cache ends up exactly as before.
    let mut jobs: Vec<DecodeJob> = Vec::new();
    for c in &flat {
        let Source::Media { asset } = &c.source else { continue };
        if !active.contains(&c.id) || c.props.get("audio_only").map(|q| q.at(0.0)).unwrap_or(0.0) >= 0.5 { continue; }
        let owner=owners[&c.id];let fps=owner.fps;let exact_reverse=c.reverse_picture.is_some();let independent=owner.independent||exact_reverse;let history=history_media.contains(&c.id);
        if let Some(binding)=p.editorial.original_vfr.get(asset){
            // Exclusive original-native half-open conform: before any
            // ordinary preview/analysis proxy, decoder mode, speculative
            // seek or fps filter can reinterpret the authored source.
            let clock=original_vfr::clock_for(p,c,binding,fps,independent)?;let profile=original_vfr::decode_profile(p)?;
            if cache.temporal_scope||cache.independent_rate_scope{return Err("bound original-native VFR currently requires ordinary top-level record-grid preparation".into())}
            let (t0,t1)=times[&c.id];let total=clock.len;
            let (ia,ib)=if all{(0,total-1)}else{(original_vfr::record_index(p,c,t0).min(total-1),if original_vfr::has_retimed_clip(p,c){original_vfr::record_index(p,c,t1).min(total-1)}else{(((t1-c.start).max(0.)*fps).ceil()as usize).min(total-1)})};
            let fs=(p.width as usize).checked_mul(p.height as usize).and_then(|n|n.checked_mul(profile.cache_bytes_per_pixel())).ok_or("native VFR canvas overflow")?;
            let room=(limit/media_count/fs.max(1)).min(256);
            let count=if all{total}else{(ib-ia+1).max(window.min(256)).min(total-ia).min(room)};
            if count==0||count>room||count<ib-ia+1{return Err("original-native VFR requested exact range exceeds bounded cache budget".into())}
            let checked=original_vfr::prepare_identity(p,asset,binding,&mut cache.original_vfr_proofs);
            let (original,fp,map_key)=match checked{Ok(v)=>v,Err(e)=>{cache.frames.remove(&c.id);return Err(e)}};
            let a=p.assets.get(asset).ok_or("missing original VFR asset")?;
            let canonical=crate::media_pins::resolved_original(p,a)?;
            crate::media_pins::prepare_verified_snapshot_fingerprint(p,asset,&canonical,&fp,&mut cache.media_verified)?;
            let path=original.to_str().ok_or("non-UTF8 original VFR source")?.to_owned();
            let sig=original_vfr::cache_signature(asset,c,fps,&clock,&path,profile,&map_key,binding);
            if let Some((old,fr,_))=cache.frames.get(&c.id){if old==&sig&&fr.covers(ia,ib){continue}}
            cache.frames.remove(&c.id);
            jobs.push(DecodeJob{c,apath:path.clone(),orig:path,start:ia,count,seek_base:None,sig,ia,ib,selected:false,using_preview_proxy:false,alias:None,via_file:false,fps,independent:false,history:false,history_origin:None,joint_snapshot:None,original_vfr:Some(original_vfr::Window{binding,original,fingerprint:fp,clock,profile})});
            continue;
        }
        c.validate_analytic_picture_span(fps)?;
        let joint=crate::vfx_graph::projective_roto::joint::clip_has(c);
        let total = if crate::ext::verified_op1a_source::binding(p,c).is_some(){crate::ext::verified_op1a_source::clip_span(c)?.1}else if joint { let frames=c.duration*fps;let rounded=frames.round();if (frames-rounded).abs()<1e-6{(rounded as usize).max(1)}else{media_total(c,fps)} }else{media_total(c,fps)};
        let (t0,t1) = times[&c.id];
        let temporal_instant = (cache.temporal_scope && !all && t0==t1).then(||clip_local_time(c,t0));
        let (ta, tb) = match c.time_mode { _ if c.time_remap.is_some() => (t0, t1), TimeMode::Normal => (t0, t1), TimeMode::Reverse if exact_reverse => (t0,t1), TimeMode::Reverse if c.analytic_speed_curve.is_some() => (c.start+c.display_time_at_fps(t1-c.start,fps),c.start+c.display_time_at_fps(t0-c.start,fps)), TimeMode::Reverse => (c.start + c.duration - (t1 - c.start), c.start + c.duration - (t0 - c.start)), TimeMode::Freeze { at } => (c.start + at, c.start + at) };
        let (t0, t1) = (ta, tb);
        let (ia, mut ib) = if exact_reverse {
            let (first,end)=crate::reverse_picture::span(c,fps)?;
            if all{(first,end-1)}else{
                let x=media_index(c,c.display_time_at_fps((tb-c.start).max(0.),fps),fps);
                let y=media_index(c,c.display_time_at_fps((ta-c.start).max(0.),fps),fps);
                (x.min(y),x.max(y))
            }
        } else if all {
            let first=if c.analytic_speed_curve.is_some()&&c.time_remap.is_none(){let local=if let TimeMode::Freeze{at}=c.time_mode{at.max(0.)}else{0.};c.source_index(local,fps).min(total-1)}else{0};
            (first,total-1)
        } else if let Some(r)=&c.time_remap{let (lo,hi)=c.remap_span((t0-c.start).clamp(0.,c.duration),(t1-c.start).clamp(0.,c.duration));(((lo*fps).floor() as usize).min(total-1),((hi*fps).ceil() as usize+usize::from(r.blend!=crate::model::FrameBlend::Off)).min(total-1))} else if c.has_speed_ramp(){let clock_end=if c.analytic_speed_curve.is_some(){match c.time_mode{TimeMode::Freeze{at}=>c.duration.max(at),_=>c.duration}}else{c.duration};(media_index(c,(t0-c.start).min(clock_end),fps).min(total-1),(media_index(c,(t1-c.start).min(clock_end),fps)+usize::from(!c.speed_blend.is_off())).min(total-1))}else { (media_index(c, (t0-c.start).max(0.), fps).min(total-1), (((t1 - c.start).max(0.0) * fps).ceil() as usize).min(total - 1)) };
        // Instant normal playback samples floor(index), except flow needs the next frame.
        if !all&&c.time_remap.is_none()&&matches!(c.time_mode,TimeMode::Normal)&&t0==t1{let flow=c.props.get("flow_blur").map(|v|v.at((t0-c.start).max(0.))>0.).unwrap_or(false)||c.ramp_pos((t0-c.start).max(0.),fps).is_some_and(|q|q.2>0.);ib=if flow{(ia+1).min(total-1)}else{ia};}
        // Vector flow blur also needs the previous frame.
        let mut ia=if !all&&c.props.get("flow_mode").map(|v|v.base.round()==1.).unwrap_or(false){ia.saturating_sub(1)}else{ia};
        if let Some(lt)=temporal_instant {
            let still=crate::ext::verified_dng::binding(p,c).is_some()||p.assets.get(asset).is_some_and(|a|is_still_path(&a.path)||a.path.ends_with(".kimopx"));
            if still {ia=0;ib=0;} else {let (lo,hi,_)=temporal_media::request(c,lt,fps)?;ia=lo;ib=hi;}
        }
        // Stabilize, Synthesize Edges (stab_fill, see synth_edges) reads up to stab_fill frames before and after; other clips decode as before.
        if !all { let nf = c.props.get("stab_fill").map(|q| q.at(0.0)).unwrap_or(0.0); if nf >= 1.0 { let nf = nf.min(30.0) as usize; ia = ia.saturating_sub(nf); ib = (ib + nf).min(total - 1); } }
        let a = p.assets.get(asset).ok_or(format!("asset {asset} missing"))?;
        let original_path=p.resolve(&a.path);
        // Registered Cryptomatte sidecars are not ordinary media assets.
        // Check exact original bytes even before a warm decoded picture hit.
        if let Err(e)=crate::ext::flat_exr_aux::verify_crypto_clip(p,c){cache.frames.remove(&c.id);return Err(e);}
        let original_pin=p.editorial.pinned_media.get(asset);
        // An ordinary pin caches its full hash over an export scope. The
        // joint fit instead demands fresh bounded identity at every window
        // preparation (including warm frame hits), and a private sealed
        // source copy whenever actual decoder work is needed.
        let joint_snapshot=if joint {
            let checked=(||->Result<_,String>{
                let q=original_pin.filter(|q|q.extension=="mkv"&&q.bytes<=(256u64<<20)).ok_or("multi-plane roto requires bounded pinned FFV1 Matroska original")?;
                let path=crate::media_pins::resolved_original(p,a)?;
                let stamp=crate::proxy::stamp(&path)?;
                if stamp.bytes!=q.bytes{return Err("multi-plane roto original snapshot byte count changed".into())}
                let fp=crate::proxy::Fingerprint{stamp,sha256:q.sha256.clone()};
                let deadline=std::time::Instant::now()+std::time::Duration::from_secs(120);
                certified_seek::verify_original_fingerprint(&path,&fp,deadline).map_err(|e|format!("multi-plane roto original SHA256 verification: {e}"))?;
                crate::media_pins::prepare_verified_snapshot_fingerprint(p,asset,&path,&fp,&mut cache.media_verified)?;
                Ok((path,fp))
            })();
            match checked{Ok(q)=>Some(q),Err(e)=>{cache.frames.remove(&c.id);return Err(e)}}
        }else{crate::media_pins::prepare_asset(p,asset,&mut cache.media_verified)?;None};
        let pin=cache.temporal_pins.get(&c.id);
        if (original_pin.is_some()||independent||history)&&pin.is_some_and(|o|o.path!=original_path){return Err("pinned original cannot use a prior proxy temporal path".into())}
        if let Some(origin) = pin { origin.verify(&c.id)?; }
        let verified_binding=crate::proxy::verified::has_binding(p,asset);
        let preview_path=if verified_binding {
            let selected=if !cache.export_mode&&!independent && !history&&original_pin.is_none()&&preview&&c.analytic_speed_curve.is_none() {
                crate::proxy::verified::preview(p,asset)?
            }else{None};
            if pin.is_some_and(|o|o.path!=selected.as_deref().unwrap_or(&original_path)){
                return Err("verified preview media identity changed from a prior temporal preparation; restart from the selected original/verified proxy".into())
            }
            selected
        }else if let Some(origin)=pin { (origin.path!=original_path).then(||origin.path.clone()) }
            else if !independent && !history&&original_pin.is_none()&&preview&&c.analytic_speed_curve.is_none() {crate::proxy::preview_path(p,asset)}else{None};
        let analysis_eligible = !verified_binding && !independent && !history && original_pin.is_none() && pin.is_none() && analysis && preview_path.is_none() && !p.color_pipeline.enabled && c.speed==1.0 && !c.retimed();
        let analysis_proxy = if analysis_eligible { crate::analysis_proxy::ensure(p, asset, &original_path) } else { None };
        let mut selected = preview_path.or_else(|| analysis_proxy.as_ref().map(|ap| ap.path.clone()));
        let mut apath=selected.clone().unwrap_or_else(||original_path.clone());
        let stat=match std::fs::metadata(&apath) {
            Ok(stat)=>stat,
            Err(_) if !verified_binding && pin.is_none() && selected.is_some()=>{selected=None;apath=original_path.clone();std::fs::metadata(&apath).map_err(|e|format!("media stat: {e}"))?},
            Err(e)=>return Err(format!("media stat: {e}")),
        };
        if history&&!stat.is_file(){return Err(format!("particle history donor '{}' must be a regular local file",c.id));}
        let using_preview_proxy = selected.is_some() && preview;
        let using_analysis_proxy = selected.is_some() && !using_preview_proxy;
        if using_preview_proxy{cache.proxy_clips.insert(c.id.clone(),asset.clone());}
        let sig = format!("{asset}|{}|{}|{}|{:?}|{:?}|{:?}|{:?}|{:?}|{}|{}|{:?}", c.in_point, c.duration, c.speed, c.speed_curve.as_ref().map(|p| serde_json::to_string(p).unwrap_or_default()), p.color_pipeline,c.props.get("input_gamut"),c.props.get("input_transfer"),c.props.get("fit"),apath,stat.len(),stat.modified().ok());
        let sig=format!("{sig}|rate={:016x}|independent={independent}|reverse={:?}",fps.to_bits(),c.reverse_picture);
        let sig=if verified_binding&&using_preview_proxy{
            let q=&p.proxies.entries[asset];format!("{sig}|verified_cfr|{}|{}",q.source.sha256,q.proxy.sha256)
        }else{sig};
        // These effective source-decoder controls change FFmpeg filter/fit pixels
        // without changing asset, clip, canvas, or managed pipeline identity.
        // project_set can edit them while the old decoded window remains resident.
        // Keep same-policy alias/window reuse, but never reuse pre-edit pixels.
        let sig=format!("{sig}|source-decode-v1|linear_fit={}|frame_blend={}|tag_sanity={}|legacy_hdr={}",
            p.linear(),p.frame_blend_conform,p.color_tag_sanity,p.hdr_tonemap);
        let sig=if crate::ext::flat_exr_aux::bound(c){format!("{sig}|registered-exr|{:?}",c.effects[0].strings)}else{sig};
        let sig = if let Some(media_pin)=original_pin {format!("{sig}|pinned_original|{}",media_pin.sha256)} else {sig};
        let sig=if let Some(op)=crate::ext::verified_op1a_source::signature(p,c){format!("{sig}|native_op1a_verified|{op}|")}else{sig};
        let sig=if let Some(dng)=crate::ext::verified_dng::signature(p,c){format!("{sig}|native_dng_verified|{dng}|")}else{sig};
        let sig=if let Some(dpx)=crate::ext::verified_dpx::signature(p,c){format!("{sig}|native_dpx_verified|{dpx}|")}else{sig};
        let sig = if let Some(clock)=&c.analytic_speed_curve{format!("{sig}|analytic_v2|{}",clock.signature())}else{sig};
        let sig = if crate::reframe::active(c) { format!("{sig}|reframe|{}", crate::reframe::sig(c)) } else { sig };
        let sig = match &c.time_remap { Some(r) => format!("{sig}|remap|{}|{}", serde_json::to_string(&r.curve).unwrap_or_default(), r.offset), None => sig };
        let sig=if history{format!("{sig}{}",particle_history::marker(p,c)?)}else{sig};
        let sig=if let Some((_,fp))=&joint_snapshot{format!("{sig}|multi_plane_immutable_sha256={}",fp.sha256)}else{sig};
        if !joint && a.width>0 && p.color_pipeline.hlg_input_reference_peak_nits.is_some() && !cache.frames.values().any(|(s,_,_)|*s==sig) { p.color_pipeline.validate_hlg_reference_media(p,c,&apath)?; }
        if let Some((s, fr, origin)) = cache.frames.get(&c.id) { if *s == sig && fr.covers(ia, ib)&&(!history||origin.matches_history(&original_path)) { if history{origin.verify(&c.id)?;} continue; } }
        let shared=cache.frames.values().find(|(s,fr,o)|*s==sig&&fr.covers(ia,ib)&&(!history||o.matches_history(&original_path))).cloned();
        if let Some(fr)=shared{if history{fr.2.verify(&c.id)?;} cache.frames.insert(c.id.clone(),fr);continue}
        if a.width == 0 { cache.frames.insert(c.id.clone(), (sig, std::sync::Arc::new(Frames { still:false,working_linear:false,quantized:Default::default(),linear_buf: None, buf: vec![], fs: 0, first: 0 }), temporal_media::Origin::new(&apath, false)) ); continue; }
        // Ramps cache source-frame windows; constant-speed clips cache output-frame windows.
        // Still images are decoded once regardless of the requested timeline
        // span; do not reject a multi-frame range against a video-window cap.
        let still = crate::ext::verified_dng::binding(p,c).is_some() || is_still_path(&apath) || apath.ends_with(".kimopx");
        let (start, count) = if still { (0, 1) } else if all { (ia, ib-ia+1) } else { (ia, (ib - ia + 1).max(window).min(total - ia)) };
        let mut count=count;
        if !all && !still{let native=p.color_pipeline.enabled&&p.color_pipeline.linear_resample;let pixels=if native{let(dw,dh)=if joint||crate::ext::verified_op1a_source::binding(p,c).is_some(){(a.width,a.height)}else{let(dw,dh,_,_)=probe(&apath)?;(dw,dh)};(dw as usize*dh as usize).max(p.width as usize*p.height as usize)}else{p.width as usize*p.height as usize};let per=pixels*4*if p.color_pipeline.enabled{8}else{1};count=count.min((limit/media_count/per.max(1)).max(1));if count<ib-ia+1{return Err("active decode range exceeds cache budget".into())}}
        cache.frames.remove(&c.id);
        // Real-time preview only (prepare_stream_range asks for both proxy kinds): a plain clip seeks straight to its window
        // (1 ms early, so the seek lands on the window's first frame) instead of decoding from its in point and trimming, so a
        // window deep into a clip costs its own frames, not everything before them. Every other caller decodes exactly as before.
        let stream_seek = !joint && !independent && !history && preview && analysis && !all && c.speed == 1.0 && !c.retimed() && matches!(c.time_mode, TimeMode::Normal) && !p.color_pipeline.enabled && !is_still_path(&apath);
        let seek_base = if using_analysis_proxy { analysis_proxy.as_ref().and_then(|ap| crate::analysis_proxy::seek_base_for(ap, c, start)) }
            else if stream_seek { Some(((c.in_point + start as f64 / fps - 0.001).max(0.0), start as i64)) } else { None };
        // a clip with the very same window as one already queued shares its frames (what the cache lookup above did when decoding was in line)
        // A still holds frame zero across the whole clip, so different local
        // timeline windows with the same decode signature may share it too.
        let alias = jobs.iter().position(|j| j.sig == sig && j.start == start && j.count == count && (still || (j.ia == ia && j.ib == ib)) && j.apath == apath);
        // Reuse the exact stat that gave this job its decode signature. A
        // strict original may not be replaced during decoding and then
        // stamped as though the new file had supplied all of its pixels.
        let history_origin=if history{
            let o=temporal_media::Origin::from_metadata(&original_path,true,&stat);
            if !o.matches_history(&original_path){return Err(format!("particle history donor '{}' lacks a verifiable original stamp",c.id));}
            Some(o)
        }else{None};
        jobs.push(DecodeJob { c, apath, orig: original_path, start, count, seek_base, sig, ia, ib, selected: selected.is_some(), using_preview_proxy, alias, via_file: !joint && !history && !independent && preview && analysis, fps, independent, history, history_origin, joint_snapshot, original_vfr:None });
    }
    let strict_scope = cache.temporal_scope;
    let run = |j: &DecodeJob| -> Result<(Frames, String, bool), String> {
        if let Some(native)=&j.original_vfr {
            let fr=native.decode(j.start,j.count,limit/media_count)?;
            if fr.still||fr.first!=j.start||fr.len()!=j.count||!fr.covers(j.ia,j.ib){return Err("native VFR original did not reproduce complete authored record buffer".into())}
            return Ok((fr,j.sig.clone(),false));
        }
        if let Some((original,expected))=&j.joint_snapshot {
            if j.selected||j.seek_base.is_some()||j.via_file||j.independent{return Err("multi-plane roto snapshot requires canonical native original decode only".into())}
            let deadline=std::time::Instant::now()+crate::color::process::decode_deadline(j.count.max(1)).max(std::time::Duration::from_secs(120));
            let snapshot=certified_seek::Snapshot::capture_ffv1(original,deadline)?;
            let actual=snapshot.original_fingerprint();
            if actual.sha256!=expected.sha256||actual.stamp!=expected.stamp{return Err("multi-plane roto immutable source snapshot SHA256 differs from reviewed original".into())}
            let member=snapshot.member().to_str().ok_or("multi-plane roto snapshot path is not UTF8")?;
            let frames=j.c.duration*j.fps;let rounded=frames.round();let total=if (frames-rounded).abs()<1e-6{(rounded as usize).max(1)}else{media_total(j.c,j.fps)};
            if !(1..=120).contains(&total){return Err("multi-plane roto immutable native profile exceeds 120 source frames".into())}
            // Decode admission re-probes the immutable bytes (one native
            // FFV1 video, full RGB/gray, zero-origin exact CFR), not the
            // live pathname or a codec trusted merely from its suffix.
            crate::ext::track_diag::check_sealed_plate_clock(member,p.width as usize,p.height as usize,j.fps,total)?;
            p.color_pipeline.validate_hlg_reference_media(p,j.c,member)?;
            let fr=decode_grid_at(p,j.c,member,j.start,j.count,None,false,limit,true,j.fps,false)?;
            if fr.still||fr.first!=j.start||fr.len()!=j.count||!fr.covers(j.ia,j.ib){return Err("multi-plane roto immutable snapshot did not decode exact requested window".into())}
            snapshot.verify_snapshot(deadline)?;
            snapshot.verify_original(original,deadline)?;
            return Ok((fr,j.sig.clone(),false));
        }
        if let Some(o)=&j.history_origin{o.verify(&j.c.id)?;}
        let decoded=match decode_grid_at(p,j.c,&j.apath,j.start,j.count,j.seek_base,j.via_file,limit,strict_scope||j.independent||j.history,j.fps,j.independent) {
            Ok(fr) if j.selected && !strict_scope && !fr.covers(j.ia, j.ib) => Ok((decode(p, j.c, &j.orig, j.start, j.count, None, j.via_file, limit)?, format!("{}|original-fallback", j.sig), j.using_preview_proxy)),
            Ok(fr) => Ok((fr, j.sig.clone(), false)),
            Err(_) if j.selected && !strict_scope => Ok((decode(p, j.c, &j.orig, j.start, j.count, None, j.via_file, limit)?, format!("{}|original-fallback", j.sig), j.using_preview_proxy)),
            Err(e) => Err(e),
        };
        if let Some(o)=&j.history_origin{o.verify(&j.c.id)?;}
        decoded
    };
    // Bound independent decoders even when many clips start simultaneously.
    // Each real decode may transiently hold a native-size image plus converted
    // data; FFmpeg's process RSS is not counted by the Rust allocator.
    // Commit results in source order per wave, instead of launching every clip
    // before discovering the aggregate cache cannot hold them.
    let estimate = |j: &DecodeJob<'_>| {
        let Source::Media { asset } = &j.c.source else { unreachable!() };
        decode_cost(p, &p.assets[asset], &j.apath, j.count)
    };
    let costs: Vec<_> = jobs.iter().map(|j| j.alias.is_none().then(|| estimate(j))).collect();
    let mut first = 0;
    while first < jobs.len() {
        crate::guard::check();
        let m = crate::guard::MemProfile::host();
        // Actual EXR raw tile work is independently bounded by its header,
        // and can exceed the ordinary planner's typical block estimate.
        // Isolate it (including an original fallback) from other decode
        // allocations in this wave; unrelated video jobs still run in parallel.
        let wave_limit=jobs[first..].iter().position(|j|j.alias.is_none() &&
            [j.apath.as_str(),j.orig.as_str()].iter().any(|p|p.to_ascii_lowercase().ends_with(".exr")))
            .map_or(jobs.len(),|offset|first+offset.max(1));
        let mut end = memory_plan::decode_wave(&costs[..wave_limit], first, export_cpu_cap(),
            m.budget.saturating_sub(m.live), m.available.unwrap_or(usize::MAX));
        if end==first && cache.continuation.get_mut().unwrap_or_else(|e|e.into_inner()).id().is_some(){
            // A retained old canonical tail or live child must never make a
            // window fail if the ordinary decoder could fit after release.
            cache.clear_original_continuation();continuation_allowed=cache.export_mode&&cache.continuation.get_mut().unwrap_or_else(|e|e.into_inner()).has_delivery_evidence();
            let available=crate::guard::MemProfile::host();end=memory_plan::decode_wave(&costs[..wave_limit],first,export_cpu_cap(),available.budget.saturating_sub(available.live),available.available.unwrap_or(usize::MAX));
        }
        if end == first {
            return Err("decode working set exceeds bounded cache admission; reduce resolution or memory pressure".into());
        }
        let wave = &jobs[first..end];
        let own = wave.iter().filter(|j| j.alias.is_none()).count();
        cache.decode_window_misses=cache.decode_window_misses.saturating_add(own as u64);
        if continuation_allowed&&jobs.len()==1&&first==0&&end==1&&own==1 {
            let j=&jobs[0];
            let continued=cache.continuation.get_mut().unwrap_or_else(|e|e.into_inner()).window(p,j,limit,cache.export_mode)?;
            if let Some(fr)=continued {
                if !fr.covers(j.ia,j.ib){cache.clear_original_continuation();return Err("canonical continuation did not cover admitted decode window".into());}
                // One exclusive admitted original job; no selected proxy,
                // nested host, aliases or other live media decode workers.
                cache.frames.insert(j.c.id.clone(),(j.sig.clone(),fr,temporal_media::Origin::new(&j.apath,true)));
                first=end;continue;
            }
        }

        if cache.export_mode&&own>0&&cache.continuation.get_mut().unwrap_or_else(|e|e.into_inner()).enabled {
            // Never switch an already ordinary delivery to a newly bound
            // source version mid-output. Conversely a bound delivery must
            // never reopen an unverified source in the ordinary job runner.
            let cont=cache.continuation.get_mut().unwrap_or_else(|e|e.into_inner());
            if cont.has_delivery_evidence(){return Err("cannot safely replay accepted original delivery".into());}
            cont.enabled=false;
        }
        let mut results: Vec<Option<Result<(Frames, String, bool), String>>> = if own < 2 {
            wave.iter().map(|j| if j.alias.is_some() { None } else { Some(run(j)) }).collect()
        } else {
            let slots: Vec<std::sync::Mutex<Option<Result<(Frames, String, bool), String>>>> = wave.iter().map(|_| std::sync::Mutex::new(None)).collect();
            std::thread::scope(|sc| { for (j, slot) in wave.iter().zip(&slots) { if j.alias.is_some() { continue; } let run = &run; crate::guard::scope_spawn(sc, move || { let r = run(j); *slot.lock().unwrap_or_else(|e| e.into_inner()) = Some(r); }); } });
            slots.into_iter().map(|s| s.into_inner().unwrap_or_else(|e| e.into_inner())).collect()
        };
        for k in first..end {
            let j = &jobs[k]; let (c, ia, ib) = (j.c, j.ia, j.ib);
            if let Some(a) = j.alias { if let Some(x) = cache.frames.get(&jobs[a].c.id).cloned() { if x.1.covers(ia, ib)&&(!j.history||x.2.matches_history(&j.orig)) {
                        if let Some(o)=&j.history_origin{o.verify(&c.id)?;x.2.verify(&c.id)?;}
                        cache.frames.insert(c.id.clone(), x); continue; } } let m = crate::guard::MemProfile::host();
                    if memory_plan::decode_wave(&[Some(estimate(j))], 0, 1,
                      m.budget.saturating_sub(m.live), m.available.unwrap_or(usize::MAX)) == 0 {
                        return Err("alias decode working set exceeds bounded cache admission".into());
                    }
                    cache.decode_window_misses=cache.decode_window_misses.saturating_add(1);
                    results[k-first] = Some(run(j)); }
            let (fr, sig, dropped) = results[k-first].take().unwrap_or_else(|| Err("decode job lost".into()))?;
            if let Some(pin)=cache.temporal_pins.get(&c.id){pin.verify(&c.id)?;}
            if dropped { cache.proxy_clips.remove(&c.id); }
            if (strict_scope||j.independent) && !fr.covers(ia,ib) { return Err(format!("clip '{}': nested temporal frames {ia}..={ib} unavailable",c.id)); }
            if j.history&&!fr.covers(ia,ib){return Err(format!("particle history donor '{}' missing exact decoded range {ia}..={ib}",c.id));}
            if c.retimed()&&!fr.covers(ia,ib){return Err(format!("{} overrun for clip '{}': requested source frames {ia}..={ib}, decoded {} frame(s) starting at {}; shorten the ramp/clip or choose media with enough source duration",if c.time_remap.is_some(){"time remap"}else{"speed ramp"},c.id,fr.len(),fr.first))}
            let bytes=|fr:&Frames|fr.buf.len()+fr.linear_buf.as_ref().map(|b|b.len()*5).unwrap_or(0);
            let mut seen=std::collections::HashSet::new();
            if cache.frames.values().filter(|(_,f,_)|seen.insert(std::sync::Arc::as_ptr(f))).map(|(_,f,_)|bytes(f)).sum::<usize>().saturating_add(bytes(&fr))>limit{return Err("active media cache exceeds memory cap; reduce resolution or active clips".into())}
            // A proxy miss falls back to the original. A draft direct seek and a deep
            // seek are not proof of the canonical VFR grid for later temporal reads.
            let fallback = j.selected && sig != j.sig;
            let path = if fallback { &j.orig } else { &j.apath };
            let strict = j.original_vfr.is_some() || j.joint_snapshot.is_some() || j.history || strict_scope || j.independent || (fallback || j.seek_base.is_none()) && (j.start as f64) < 2.0*j.fps
                && std::env::var("KIMO_DECODER").ok().as_deref()!=Some("libav");
            let origin=if let Some(o)=&j.history_origin{o.verify(&c.id)?;o.clone()}
                else{temporal_media::Origin::new(path,strict)};
            cache.frames.insert(c.id.clone(),(sig,std::sync::Arc::new(fr),origin.with_independent(j.independent,c,j.fps)));
        }
        first = end;
    }
    for id in cache.media_verified.keys(){crate::media_pins::require_prepared(p,id,&cache.media_verified)?;}
    // Code clips (codeclip.rs): the frame slots this range shows come from RAM, the disk cache or ONE headless-browser batch.
    // Sequential access (playback, export, frame loops) renders ahead in play order; random access renders exactly what is asked.
    for c in &flat {
        let Source::Code(cc) = &c.source else { continue };
        if !active.contains(&c.id) { continue; }
        if owners[&c.id].independent{return Err("independently rated source code clips require an explicit rendered source".into())}
        let (t0,t1) = times[&c.id];
        let n = crate::codeclip::slot_count(c, p.fps);
        let (ka, kb) = if all { (0, n - 1) } else {
            let (a, b) = (c.display_time((t0 - c.start).clamp(0.0, c.duration)), c.display_time((t1 - c.start).clamp(0.0, c.duration)));
            (crate::codeclip::slot_of(a.min(b), p.fps).min(n - 1), crate::codeclip::slot_of(a.max(b), p.fps).min(n - 1)) };
        let cap = (limit / 2 / (p.width as usize * p.height as usize * 4).max(1)).max(1);
        if kb - ka + 1 > cap { return Err(format!("limit_exceeded: code clip '{}' needs {} frames at once for this range, over its {cap}-frame memory budget; render a shorter range", c.id, kb - ka + 1)); }
        let dir = crate::codeclip::resolve_dir(p, cc);
        let tree = crate::codeclip::tree_hash(&dir)?;
        let sig = format!("{tree:032x}|{}|{}|{}|{}|{:?}|{:?}|{:?}", serde_json::to_string(cc).unwrap_or_default(), c.in_point, c.duration, c.speed,
            c.speed_curve.as_ref().map(|q| serde_json::to_string(q).unwrap_or_default()), c.time_remap.as_ref().map(|r| (serde_json::to_string(&r.curve).unwrap_or_default(), r.offset)), c.time_mode);
        let (last, mut have) = match cache.code.remove(&c.id) { Some((s, l, m)) if s == sig => (Some(l), m), _ => (None, Default::default()) };
        let forward = matches!(c.time_mode, TimeMode::Normal) && c.time_remap.is_none();
        let sequential = window > WINDOW || last.map(|l| ka == l + 1).unwrap_or(false);
        let kb2 = if !all && forward && sequential { (ka + window.min(cap) - 1).max(kb).min(n - 1) } else { kb };
        have.retain(|k, _| all || (*k >= ka && *k <= kb2));
        // Refill only when the range itself is not held, and then fill the whole window in one run: topping the window up by
        // one slot per frame would start a browser for every frame.
        let held = (ka..=kb).all(|k| have.contains_key(&k));
        let want: Vec<usize> = if held { vec![] } else { (ka..=kb2).filter(|k| !have.contains_key(k)).collect() };
        if !want.is_empty() { let (got, _) = crate::codeclip::frames_for(p, c, cc, &want)?; for (k, f) in got { have.insert(k, std::sync::Arc::new(f)); } }
        cache.code.insert(c.id.clone(), (sig, kb, have));
    }
    if cache.static_insert_enabled&&!cache.temporal_scope&&!cache.independent_rate_scope {cache.silhouettes=silhouette_memo::Memo::prepared(p);}
    Ok(())
}

/// All clips including those inside precomps, with starts shifted onto the project clock (precomps nest recursively).
pub fn flat_clips(tracks: &[Track], off: f64) -> Vec<Clip> { let mut v = vec![]; for tr in tracks { for c in &tr.clips { let mut cc = Clip::clone(c); cc.start += off; if let Source::Precomp { tracks: inner, .. } = &c.source { let sub = flat_clips(inner, cc.start); cc.source = Source::Adjustment; v.push(cc); v.extend(sub); } else { v.push(cc); } } } v }

/// New groups composite a transparent subcanvas into a straight-alpha
/// source slot. Preserve the historical legacy look for old embedded groups
/// that predate authored origin metadata.
pub(crate) fn nested_is_premultiplied(p: &Project, tracks: &[Track]) -> bool {
    p.v10() || tracks.iter().any(|t| p.editorial.group_origins.contains_key(&t.id) || t.id.starts_with("seqscope@"))
}

// thread-local-ok: same-thread nested picture ancestry only; IndependentRateScope retains parent strictness, restores the prior flag on Drop (including errors/unwind), and its unit test verifies nested restoration and independent threads.
thread_local! { static INDEPENDENT_SOURCE_RATE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) }; }
// Keep the RAII token on the installing thread, even if a future caller
// refactors nested rendering across worker boundaries.
struct IndependentRateScope(bool, std::marker::PhantomData<std::rc::Rc<()>>);
impl IndependentRateScope {
    fn enter(changed:bool)->Self {
        let old=independent_rate_active();
        INDEPENDENT_SOURCE_RATE.with(|v|v.set(old||changed));
        Self(old,std::marker::PhantomData)
    }
}
impl Drop for IndependentRateScope {fn drop(&mut self){INDEPENDENT_SOURCE_RATE.with(|v|v.set(self.0));}}
fn independent_rate_active()->bool{INDEPENDENT_SOURCE_RATE.with(|v|v.get())}
fn independent_grid(c:&Clip,cache:&Cache)->bool{
    independent_rate_active()||cache.independent_rate_scope||cache.frames.get(&c.id).is_some_and(|(_,_,o)|o.is_independent())
}
// A caller-owned Cache can outlive an edit. Numeric coverage alone does
// not prove that a retained relative/absolute buffer belongs to this clock.
fn exact_cache_origin(p:&Project,c:&Clip,cache:&Cache)->bool{
    let Source::Media{asset}=&c.source else{return false;};
    let Some(a)=p.assets.get(asset) else{return false;};
    (cache.size.0,cache.size.1)==(p.width,p.height)&&cache.frames.get(&c.id).is_some_and(|(_,_,o)|o.matches_exact(c,p.fps,&p.resolve(&a.path)))
}
fn require_exact_picture_window(p:&Project,c:&Clip,lt:f64,cache:&Cache)->Result<(),String>{
    let idx=media_index(c,c.display_time_at_fps(lt,p.fps),p.fps);
    let kind=if c.reverse_picture.is_some(){"half-open reverse"}else{"independently rated"};
    if !cache.frames_of(&c.id).is_some_and(|fr|fr.covers(idx,idx)){
        return Err(format!("clip '{}': {kind} source frame {idx} unavailable; prepare this exact original window",c.id));
    }
    if !exact_cache_origin(p,c,cache){
        return Err(format!("clip '{}': {kind} source frame {idx} cache origin does not match this exact picture grid; prepare this exact original window",c.id));
    }
    Ok(())
}
fn actual_picture(p:&Project,c:&Clip)->bool{
    matches!(&c.source,Source::Media{asset} if p.assets.get(asset).is_some_and(|a|a.width>0))
        &&!c.props.get("audio_only").is_some_and(|q|q.at(0.)>=0.5)
}
pub(crate) fn nested_project(p: &Project,c:&Clip,tracks:&[Track]) -> Result<Project,String> {
    Ok(Project { surround_mix:None, track_mix: Default::default(), links: vec![], proxies: p.proxies.clone(), grade_scopes: p.grade_scopes.subset(tracks), lights: p.lights.clone(), materials: p.materials.clone(), editorial: crate::ext::verified_op1a_source::isolated_editorial(p), ocio_view_delivery: None, display_finish: None, occluders: p.occluders.clone(), color_pipeline: p.color_pipeline.clone(), linear_blend: p.linear_blend, render_quality: p.render_quality, auto_motion_blur: p.auto_motion_blur, x264_preset: p.x264_preset.clone(), color_tag_sanity: p.color_tag_sanity, frame_blend_conform: p.frame_blend_conform, adaptive_denoise: p.adaptive_denoise, hdr_tonemap: p.hdr_tonemap, hooks: Default::default(), expr_scripts: Default::default(), tracks: tracks.to_vec(), assets: p.assets.clone(), bins: p.bins.clone(), subclips: p.subclips.clone(), camera: p.camera.clone(), comp3d: p.comp3d.clone(), markers: vec![], name: c.id.clone(), width: p.width, height: p.height, fps: crate::sequence::rate::instance_fps(p,c)?, next_id: 0, deps: p.deps.clone(), templates: vec![], base_dir: p.base_dir.clone(), master_speech_level: 0.0, master_speech_level_scope_end: 0.0 })
}

// Share the exact nested-clock and straight-alpha source conversion on both
// the legacy and the strict paths. In a mixed-rate session, return the child
// error itself before a blend/opacity/mask can discard its NaN sentinel.
fn nested_source_frame(p:&Project,c:&Clip,lt:f64,tracks:&[Track],cache:&Cache)->Result<Frame,String>{
    let time=crate::nested_clock::picture_at_for_scope(p,c,lt)?;
    let sub=nested_project(p,c,tracks)?;
    let _rate=IndependentRateScope::enter(sub.fps!=p.fps);
    let mut f=render_frame_opts(&sub,time,cache,true)?;
    if nested_is_premultiplied(p,tracks){unpremultiply(&mut f);}
    Ok(f)
}
fn source_frame_h_checked(p:&Project,c:&Clip,lt:f64,cache:&Cache)->Result<(Frame,Option<(usize,usize,usize,usize)>),String>{
    if let Source::Precomp{tracks,..}=&c.source {
        // Same-rate wrappers can contain an independently rated child. Do
        // not swallow its Result merely because the wrapper shares our FPS.
        if independent_rate_active()||cache.independent_rate_scope||cache.temporal_scope||p.editorial.sequences.values().any(|s|s.fps!=p.fps){
            return nested_source_frame(p,c,lt,tracks,cache).map(|f|(f,None));
        }
    }
    if c.reverse_picture.is_some()||independent_grid(c,cache)&&actual_picture(p,c){
        require_exact_picture_window(p,c,lt,cache)?;
    }
    if let Source::Emitter(e)=&c.source{
        let mut f=Frame::new(p.width as usize,p.height as usize);
        render_emitter_checked(p,c,e,c.display_time_at_fps(lt,p.fps),cache,&mut f)?;
        if p.color_pipeline.enabled{crate::color::pipeline::input(p,c,&mut f)?;}
        return Ok((f,None))
    }
    Ok(source_frame_h(p,c,lt,cache))
}

fn render_emitter_checked(p:&Project,c:&Clip,e:&crate::particles::Emitter,lt:f64,cache:&Cache,f:&mut Frame)->Result<(),String>{
    let _particle_scope=crate::particles::MaskScope::enter();
    let emit=e.shape=="layer"&&!e.emit_clip.is_empty();
    let has=e.colliders.iter().any(|x|x.kind=="layer");
    let request=silhouette_memo::Request::new(p,cache,
        std::iter::once(e.emit_clip.as_str()).filter(|_|emit).chain(e.colliders.iter().filter(|x|x.kind=="layer").map(|x|x.clip_id.as_str())));
    let history=particle_history::Request::new(p,c,e,cache)?;
    let alpha=|id:&str,t:f64|->Result<Option<crate::particles::Plane>,String>{
        if history.check(id,t)?{Ok(Some(request.alpha_checked(id,t)?))}
        else{Ok(request.alpha(id,t))}
    };
    let alpha_of=|id:&str|alpha(id,c.start+lt);
    let follows=emit&&e.emit_follow||e.colliders.iter().any(|x|x.kind=="layer"&&x.follow);
    let (b0,b1)=if follows{particle_history::bins(e,lt,lt)?}else{(0,-1)};
    if emit||has{
        let count=if follows{usize::try_from(b1.checked_sub(b0).and_then(|n|n.checked_add(1)).ok_or("silhouette history bin count overflow")?)
            .map_err(|_|"silhouette history bin count overflow")?}else{0};
        crate::guard::reserve(crate::particles::silhouette_workspace(e,f.w,f.h,count));
    }
    if emit{
        crate::particles::set_emit_mask(alpha_of(&e.emit_clip)?,e.emit_edge);
        if e.emit_follow{
            crate::particles::set_emit_bins_checked((b0..=b1).map(|b|Ok((b,alpha(&e.emit_clip,particle_history::bin_time(c.start,b))?))),e.emit_edge)?;
        }
    }
    if has{
        crate::particles::set_layer_masks_checked(e.colliders.iter().map(|x|if x.kind=="layer"{alpha_of(&x.clip_id)}else{Ok(None)}))?;
        crate::particles::set_layer_bins_checked(e.colliders.iter().enumerate().filter(|(_,x)|x.kind=="layer"&&x.follow)
            .flat_map(|(ci,x)|(b0..=b1).map(move|b|(ci,x,b)))
            .map(|(ci,x,b)|Ok((ci,b,alpha(&x.clip_id,particle_history::bin_time(c.start,b))?))))?;
    }
    crate::particles::render_fps(e,f,lt,p.fps);Ok(())
}

fn source_frame(p: &Project, c: &Clip, lt_in: f64, cache: &Cache) -> Frame { source_frame_h(p, c, lt_in, cache).0 }
/// also returns the pixel region (x0,y0,x1,y1 exclusive) outside which the frame is exactly zero, when the source knows it (bounded plain rect)
fn source_frame_h(p: &Project, c: &Clip, lt_in: f64, cache: &Cache) -> (Frame, Option<(usize, usize, usize, usize)>) {
    source_frame_with_media(p,c,lt_in,cache,None)
}
fn source_frame_with_media(p: &Project, c: &Clip, lt_in: f64, cache: &Cache, media: Option<&Frames>) -> (Frame, Option<(usize, usize, usize, usize)>) {
    let lt = c.display_time_at_fps(lt_in,p.fps); let mut hint: Option<(usize, usize, usize, usize)> = None;
    let (w, h) = (p.width as usize, p.height as usize);
    let mut f = Frame::new(w, h);
    let mut source_linear=false;
    match &c.source {
        Source::Solid { color } => { let fa = prop_or(c, "fill_alpha", lt, 1.0).clamp(0.0, 1.0) as f32; for i in 0..w*h { f.d[i*4]=color[0] as f32; f.d[i*4+1]=color[1] as f32; f.d[i*4+2]=color[2] as f32; f.d[i*4+3]=fa; } }, // fill_alpha: the colour's alpha (add_clip) or set_property; layer opacity composes with it
        Source::Gradient { c1, c2 } => { // end alphas from the colours (add_clip color/color2 alpha), interpolated premultiplied; x fill_alpha; layer opacity composes in blend
            let (a1, a2, fa) = (prop_or(c, "color_alpha", lt, 1.0).clamp(0.0, 1.0), prop_or(c, "color2_alpha", lt, 1.0).clamp(0.0, 1.0), prop_or(c, "fill_alpha", lt, 1.0).clamp(0.0, 1.0));
            // k = position from color (0) to color2 (1): vertical by default (unchanged), at gradient_angle (0 top->bottom, 90 left->right; the
            // corners reach 0 and 1), or radial (gradient_radial: centre 0, corners 1). Pixel centres for the new shapes.
            let radial = prop_or(c, "gradient_radial", lt, 0.0) >= 0.5; let ang = if c.props.contains_key("gradient_angle") { Some(prop_or(c, "gradient_angle", lt, 0.0).to_radians()) } else { None };
            let (wf, hf) = (w as f64, h as f64); let (sx, cy) = ang.map_or((0.0, 1.0), |r| (r.sin(), r.cos())); let span = (wf * sx).abs() + (hf * cy).abs(); let rmax = (wf * wf + hf * hf).sqrt() / 2.0;
            let pos = |x: usize, y: usize| -> f64 { if radial { let (dx, dy) = (x as f64 + 0.5 - wf / 2.0, y as f64 + 0.5 - hf / 2.0); ((dx * dx + dy * dy).sqrt() / rmax).clamp(0.0, 1.0) }
                else if ang.is_some() { (((x as f64 + 0.5 - wf / 2.0) * sx + (y as f64 + 0.5 - hf / 2.0) * cy) / span + 0.5).clamp(0.0, 1.0) } else { y as f64 / hf } };
            for y in 0..h { for x in 0..w { let k = pos(x, y); let i=(y*w+x)*4;
                if a1 == 1.0 && a2 == 1.0 { for j in 0..3 { f.d[i+j] = (c1[j]*(1.0-k)+c2[j]*k) as f32; } f.d[i+3]=fa as f32; continue; }
                let al = if a1 == a2 { a1 } else { a1*(1.0-k)+a2*k };
                for j in 0..3 { f.d[i+j] = if al > 0.0 { ((c1[j]*a1*(1.0-k)+c2[j]*a2*k)/al) as f32 } else { (c1[j]*(1.0-k)+c2[j]*k) as f32 }; } f.d[i+3]=(al*fa) as f32; } } },
        Source::Adjustment => {}
        Source::Precomp { tracks, .. } => {
            match nested_source_frame(p,c,lt_in,tracks,cache) {
                Ok(fr) => f=fr,
                Err(_) => f.d.fill(f32::NAN),
            }
        }
        Source::Shape { shape, width, height, fill, stroke_width, stroke_color, sides, corner_radius } => {
            let (cx, cy) = (w as f64 / 2.0, h as f64 / 2.0); let (hw, hh) = (width / 2.0, height / 2.0);
            // signed distance (negative inside), then shape modifiers (offset/repeater/merge) from shapemods.rs
            let pth = if shape == "path" { crate::shapemods::path_of(&c.effects, lt) } else { None };
            // Round Corners (add_path_operator) acts on the geometry: rect corner radius, exact rounded polygon
            let rc = c.effects.iter().find(|e| e.kind == "shape_op_round_corners").map_or(0.0, |e| e.params.get("radius").map_or(10.0, |p| p.at(lt)).max(0.0));
            let corner_radius = &if rc > 0.0 && shape.as_str() == "rect" { (corner_radius + rc).min(hw.min(hh)) } else { *corner_radius };
            let base = |x: f64, y: f64| -> f64 { let (px, py) = (x - cx, y - cy); if rc > 0.0 && shape.as_str() == "polygon" { return crate::pathops::sd_polygon_rounded(*sides, hw.min(hh), rc, px, py); } match shape.as_str() {
                "path" => match &pth { Some(p) => p.sd(px, py), None => 1e9 },
                "ellipse" | "polygon" | "line" => crate::shapemods::sd(shape, *sides, hw, hh, *corner_radius, px, py),
                _ => { let (qx, qy) = (px.abs() - hw + corner_radius, py.abs() - hh + corner_radius); (qx.max(0.0).powi(2) + qy.max(0.0).powi(2)).sqrt() + qx.max(qy).min(0.0) - corner_radius } } };
            let stack = crate::shapemods::build(&c.effects, base, cx, cy, lt); let sd = |x: f64, y: f64| (stack.dist)(x, y);
            // plain rect (exact SDF; the ellipse SDF is approximate and leaks past its box at extreme aspect ratios, found by shape_bound_equiv; no shape modifiers): every pixel farther than margin from the shape's bounding box has d >= 0.5 + stroke/2 and writes nothing, so skip it (bit-identical)
            let (mut bx0, mut bx1, mut by0, mut by1) = (0usize, w, 0usize, h);
            if SHAPE_BOUND.load(std::sync::atomic::Ordering::Relaxed) && !c.effects.iter().any(|e| e.kind.starts_with("shape_")) && shape.as_str() == "rect" { let m = 0.5 + stroke_width.max(0.0) / 2.0 + 4.0; bx0 = ((cx - hw - m).floor().max(0.0)) as usize; bx1 = (((cx + hw + m).ceil()).max(0.0) as usize).min(w); by0 = ((cy - hh - m).floor().max(0.0)) as usize; by1 = (((cy + hh + m).ceil()).max(0.0) as usize).min(h); hint = Some((bx0, by0, bx1, by1)); }
            // a Bezier path whose modifiers do not move geometry (trim, gradients) writes nothing farther than half its stroke (+AA) from its own bbox: rasterize only that box
            else if SHAPE_BOUND.load(std::sync::atomic::Ordering::Relaxed) && shape.as_str() == "path" && c.effects.iter().all(|e| matches!(e.kind.as_str(), "shape_path" | "shape_trim" | "shape_gradient_stroke" | "shape_gradient_fill")) { if let Some(p) = &pth { let m = 0.5 + stroke_width.max(0.0) / 2.0 + 4.0; let b = p.bbox;
                bx0 = ((cx + b[0] - m).floor().max(0.0) as usize).min(w); bx1 = (((cx + b[2] + m).ceil()).max(0.0) as usize).min(w); by0 = ((cy + b[1] - m).floor().max(0.0) as usize).min(h); by1 = (((cy + b[3] + m).ceil()).max(0.0) as usize).min(h); if bx1 < bx0 { bx1 = bx0; } if by1 < by0 { by1 = by0; } } }
            let (fa, sa) = (prop_or(c, "fill_alpha", lt, 1.0).clamp(0.0, 1.0), prop_or(c, "stroke_alpha", lt, 1.0).clamp(0.0, 1.0)); // fill alpha, stroke alpha and layer opacity are three separate properties
            for y in by0..by1 { for x in bx0..bx1 { let d = sd(x as f64 + 0.5, y as f64 + 0.5); let inside = (0.5 - d).clamp(0.0, 1.0); if inside <= 0.0 && *stroke_width <= 0.0 { continue; }
                let sk = if *stroke_width > 0.0 { (0.5 - (d.abs() - stroke_width / 2.0)).clamp(0.0, 1.0) * stack.trim_gate(x as f64 + 0.5 - cx, y as f64 + 0.5 - cy) } else { 0.0 }; let stroke_color = &stack.stroke_color(x as f64 + 0.5 - cx, y as f64 + 0.5 - cy, *width, *height, *stroke_color); let fill_color = &stack.fill_color(x as f64 + 0.5 - cx, y as f64 + 0.5 - cy, *width, *height, [fill[0], fill[1], fill[2]]); let fl = if fill[0] < 0.0 { 0.0 } else if *stroke_width > 0.0 { (0.5 - (d + stroke_width / 2.0)).clamp(0.0, 1.0) } else { inside };
                let (fl, sk) = (fl * fa, sk * sa);
                let i = (y * w + x) * 4; let a = (fl + sk * (1.0 - fl)).clamp(0.0, 1.0); if a <= 0.0 { continue; }
                for j in 0..3 { f.d[i + j] = ((fill_color[j] * fl + stroke_color[j] * sk * (1.0 - fl)) / a) as f32; } f.d[i + 3] = a as f32; } }
        }
        Source::Emitter(e)=>{
            // Normal rendering enters the checked wrapper below. Legacy
            // internal non-Result callers must not turn missing history
            // into apparently valid particles either.
            if render_emitter_checked(p,c,e,lt,cache,&mut f).is_err(){f.d.fill(f32::NAN);}
        }
        Source::SpeedLines(s) => crate::speedlines::render(s, &mut f, lt),
        Source::GlitchConfetti(s) => crate::confetti::render(s, &mut f, lt),
        Source::Particles3D(e) => crate::particles3d::render_layer(p, c, e, lt, &mut f, cache),
        Source::Scene3D(e) if e.physical_shutter.is_some() => {
            match crate::scene3d::physical_shutter::render_timeline(p,c,e,&mut f,lt_in) {
                Ok(true) => {source_linear=true;if let Err(e)=crate::color::pipeline::synthetic_linear_input(p,&mut f){panic!("{e}");}},
                Ok(false) => {},
                Err(e) => panic!("{e}"),
            }
        },
        Source::Scene3D(e) => { let t0 = c.start + lt; crate::scene3d::render_blur(e, &mut f, lt, p.fps, &|off| crate::three_d::Camera::from_props(&p.camera, t0 + off)) }
        Source::ShardBurst(e) => { if let Some(tid) = e.plane.as_ref().and_then(|pl| pl.occlusion_target.as_ref()) { if let Some(occ) = target_screen_occ(p, tid, c.start + lt) { crate::shards::EXT_OCC.with(|cell| *cell.borrow_mut() = Some(occ)); } } let ctx = crate::shards::RenderCtx { work_linear: p.color_pipeline.enabled && p.color_pipeline.linear_resample }; crate::shards::render_ctx(&ctx, e, &mut f, lt, &crate::three_d::Camera::from_props(&p.camera, c.start + lt), p.fps, c.duration) }
        Source::Particles { kind, count, color, size, seed } if crate::quality::v10() =>
            crate::particles::optics::simple(&mut f, lt, kind, *count, *color, *size, *seed),
        Source::Particles { kind, count, color, size, seed } => {
            let rnd = |i: u64, k: u64| { let mut x = (seed ^ i.wrapping_mul(0x9E3779B97F4A7C15) ^ k.wrapping_mul(0xBF58476D1CE4E5B9)).wrapping_mul(0x94D049BB133111EB); x ^= x >> 29; (x >> 11) as f64 / (1u64 << 53) as f64 };
            let (wf, hf) = (w as f64, h as f64);
            for i in 0..*count as u64 {
                let (r0, r1, r2, r3) = (rnd(i, 1), rnd(i, 2), rnd(i, 3), rnd(i, 4));
                let life = 1.0 + r3 * 2.0; let ph = (lt / life + r0).fract();
                let (x, y, s, a) = match kind.as_str() {
                    "snow" => (((r1 + 0.05 * (lt * 2.0 + r2 * 6.0).sin()) * wf), ph * hf, size * (0.5 + r2), 0.8),
                    "rain" => (r1 * wf, ph * hf * 1.2 - 0.1 * hf, size * 0.4, 0.5),
                    "embers" | "sparks" => { let sp = if kind == "sparks" { 2.5 } else { 1.0 }; (r1 * wf + (r2 - 0.5) * wf * 0.3 * ph * sp, hf - ph * hf * (0.5 + r2 * 0.6) * sp, size * (1.0 - ph) * (0.5 + r3), (1.0 - ph).powf(1.5)) }
                    _ => ((r1 + 0.03 * (lt + r2 * 9.0).sin()) * wf, ((r2 + 0.02 * lt * (0.5 + r3)).fract()) * hf, size * (0.5 + r3), 0.35 * (0.5 + 0.5 * (lt * 2.0 + r0 * 6.28).sin())),
                };
                let rad = s.max(0.5); let (x0, x1, y0, y1) = ((x - rad * 2.5).max(0.0) as usize, ((x + rad * 2.5) as usize).min(w - 1), (y - rad * 2.5).max(0.0) as usize, ((y + rad * 2.5) as usize).min(h - 1));
                for yy in y0..=y1 { for xx in x0..=x1 { let d = (((xx as f64 - x).powi(2) + (yy as f64 - y).powi(2)).sqrt()) / rad; let k = (a * (1.0 - d / 2.5).max(0.0).powi(2)) as f32; if k <= 0.0 { continue; }
                    let o = (yy * w + xx) * 4; for j in 0..3 { f.d[o + j] = (f.d[o + j] * f.d[o + 3] * (1.0 - k) + color[j] as f32 * k) / (f.d[o + 3] + k * (1.0 - f.d[o + 3])).max(1e-6); } f.d[o + 3] += k * (1.0 - f.d[o + 3]); } }
            }
        }
        Source::Text { text, font, size, color, letter_spacing, stroke_width, stroke_color, shadow, align } => {
            let text = &dyn_text(text_at(c, text, lt), c.start + lt, p.fps);
            let rendered=crate::text::render_text(&mut f, text, font, *size, *color, *letter_spacing, *stroke_width, *stroke_color, *shadow, align, prop(c, "reveal", lt), c.text_fx.as_ref(), lt);
            if rendered.is_err() && crate::sequence::pins::font(&p.resolve(font)).is_some(){f.d.fill(f32::NAN);}
        }
        Source::Code(_) => if let Some((_, _, m)) = cache.code.get(&c.id) { // straight-alpha sRGB RGBA8 at canvas size, like decoded media
            let k = crate::codeclip::slot_of(lt, p.fps).min(crate::codeclip::slot_count(c, p.fps) - 1);
            if let Some(b) = m.get(&k) { for (i, v) in b.iter().enumerate() { f.d[i] = *v as f32 / 255.0; } }
        },
        Source::Media { .. } => if let Some(fr) = media.or_else(||cache.frames_of(&c.id)) {
            source_linear=fr.working_linear;
            let idx = if original_vfr::has_retimed_clip(p,c) { original_vfr::record_index(p,c,c.start+lt) } else { media_index(c,lt,p.fps) };
            if (c.reverse_picture.is_some()||independent_grid(c,cache)&&actual_picture(p,c))&&(!fr.covers(idx,idx)||media.is_none()&&!exact_cache_origin(p,c,cache)){f.d.fill(f32::NAN);return (f,None)}
            if let Some(b)=fr.get_float(idx){f.d.copy_from_slice(b)}else if let Some(b) = fr.get(idx) { let l = u8f(); for (d, v) in f.d.iter_mut().zip(b) { *d = l[*v as usize]; } }
            // Time remap between two source frames: frame mix or optical-flow interpolation, in linear light.
            // A speed ramp with Time Interpolation (speed_blend) blends the same way between the two source frames around its source time.
            let tween = match (&c.time_remap, c.remap_pos(lt, p.fps)) { (Some(r), Some((_, nb, wb))) => Some((nb, wb, r.blend)), _ => c.ramp_pos(lt, p.fps).map(|(_, nb, wb)| (nb, wb, c.speed_blend)) };
            if let Some((nb, wb, blend)) = tween { if wb > 0.0 && blend != crate::model::FrameBlend::Off && fr.len() > 0 && nb < fr.first + fr.len() { let mut g2 = Frame::new(w, h);
                if let Some(b)=fr.get_float(nb){g2.d.copy_from_slice(b)}else if let Some(b)=fr.get(nb){for (i,v) in b.iter().enumerate(){g2.d[i]=*v as f32/255.;}}
                if p.color_pipeline.enabled && !fr.working_linear {let a=if source_linear { Ok(()) } else { crate::color::pipeline::input(p,c,&mut f) };let b=crate::color::pipeline::input(p,c,&mut g2);source_linear=true;if a.is_err()||b.is_err(){f.d.fill(f32::NAN);}}
                let srgb = !p.color_pipeline.enabled && !source_linear;
                if blend == crate::model::FrameBlend::OpticalFlow { f = crate::flow::flow_interpolate(&f, &g2, wb as f32, srgb, 3); }
                else if p.v10() {
                    for (a,b) in f.d.chunks_exact(4).zip(g2.d.chunks_exact_mut(4)) { composite::mix(b,a,wb as f32,srgb); }
                    f = g2;
                } else { let a = f.d.clone(); crate::flow::mix_linear(&a, &g2.d, wb, srgb, &mut f.d); } } }
            let fb = prop(c, "flow_blur", lt) as f32;
            if fb > 0.0 && c.props.get("flow_mode").map(|v|v.base.round()==1.).unwrap_or(false) {
                let load=|i:usize|->Option<Frame>{if !fr.covers(i,i){return None}let mut g=Frame::new(w,h);if let Some(b)=fr.get_float(i){g.d.copy_from_slice(b)}else if let Some(nb)=fr.get(i){for (k,v) in nb.iter().enumerate(){g.d[k]=*v as f32/255.;}}else{return None}Some(g)};
                let (mut pv,mut nx)=(if idx>0{load(idx-1)}else{None},load(idx+1));
                if p.color_pipeline.enabled && !fr.working_linear {let mut bad=!source_linear && crate::color::pipeline::input(p,c,&mut f).is_err();for g in [&mut pv,&mut nx].into_iter().flatten(){bad|=crate::color::pipeline::input(p,c,g).is_err();}source_linear=true;if bad{f.d.fill(f32::NAN);}}
                let q = (prop(c, "flow_quality", lt) as usize).clamp(3,6); let amt=fb.clamp(0.,2.); let ph=c.props.get("flow_phase").map(|v|(v.at(lt)/360.) as f32).unwrap_or(-amt/2.);
                let cv=crate::shutter::curve_from_props(c.props.get("flow_curve").map(|v|v.base),c.props.get("flow_curve_pts"));
                let src = Frame { w, h, d: f.d.clone() }; f = crate::flow::vector_blur(pv.as_ref(), &src, nx.as_ref(), amt, ph, q, &cv); }
            else if fb > 0.0 { let nxt=if fr.len()>0 {Some(idx+1)}else{None};
                if let Some(next_idx) = nxt { let mut g2 = Frame::new(w, h);
                    if let Some(b)=fr.get_float(next_idx){g2.d.copy_from_slice(b)}else if let Some(nb)=fr.get(next_idx){for (i,v) in nb.iter().enumerate(){g2.d[i]=*v as f32/255.;}}
                    if p.color_pipeline.enabled && !fr.working_linear {let a=if source_linear { Ok(()) } else { crate::color::pipeline::input(p,c,&mut f) };let b=crate::color::pipeline::input(p,c,&mut g2);source_linear=true;if a.is_err()||b.is_err(){f.d.fill(f32::NAN);}}
                    let q = (prop(c, "flow_quality", lt) as usize).clamp(3,6);
                    let src = Frame { w, h, d: f.d.clone() }; f = crate::flow::flow_blur(&src, &g2, fb.clamp(0.,2.), q); } }
        } else if c.reverse_picture.is_some()||independent_grid(c,cache)&&actual_picture(p,c){f.d.fill(f32::NAN);},
    }
    if p.color_pipeline.enabled && !source_linear && !matches!(c.source, Source::Precomp{..}|Source::Adjustment) {
        if crate::color::pipeline::input(p,c,&mut f).is_err(){f.d.fill(f32::NAN);}
    }
     (f, hint)
}

/// The whole 2D transform of a clip at clip-local time `lt`, the ONE place the renderer reads x, y, scale, rotation and opacity (A5: parenting composes here).
#[derive(Clone, Copy, Debug, PartialEq)] pub struct Xform { pub x: f64, pub y: f64, pub scale: f64, pub rotation: f64, pub opacity: f64 }
/// Clip-local time at timeline time `t`, exactly as the renderer derives it (posterize-aware, never negative).
pub fn clip_local_time(c: &Clip, t: f64) -> f64 { if c.posterize_fps > 0.0 { (((t - c.start) * c.posterize_fps + 1e-6).floor() / c.posterize_fps).max(0.0) } else { (t - c.start).max(0.0) } }
/// The clip's own (local) transform at clip-local time `lt`, ignoring any parent.
pub fn local_xform(c: &Clip, lt: f64) -> Xform { /* xform-lint: ok */ Xform { x: prop(c, "x", lt), y: prop(c, "y", lt), scale: prop(c, "scale", lt), rotation: prop(c, "rotation", lt), opacity: prop(c, "opacity", lt) } }
/// parent o child, in the renderer's convention (transform_bb: f = c + d + R(rot) S (q - c), y down): d_w = d_P + R_P S_P d_c, scales multiply, rotations add, opacities multiply. `inh` switches each part off.
pub fn compose_xform(pw: &Xform, c: &Xform, inh: &crate::model::Inherit) -> Xform {
    let (mut ox, mut oy) = (c.x, c.y); if inh.scale { ox *= pw.scale; oy *= pw.scale; } if inh.rotation { let r = pw.rotation.to_radians(); let (sn, co) = (r.sin(), r.cos()); let (rx, ry) = (ox * co - oy * sn, ox * sn + oy * co); ox = rx; oy = ry; }
    Xform { x: if inh.position { pw.x + ox } else { c.x }, y: if inh.position { pw.y + oy } else { c.y }, scale: if inh.scale { pw.scale * c.scale } else { c.scale }, rotation: if inh.rotation { pw.rotation + c.rotation } else { c.rotation }, opacity: if inh.opacity { pw.opacity * c.opacity } else { c.opacity } }
}
pub fn resolve_xform(p: &Project, c: &Clip, lt: f64) -> Xform {
    let me = local_xform(c, lt); if c.parent.is_none() { return me; }
    let t = c.start + lt; let mut chain: Vec<&Clip> = vec![]; let mut cur = c;
    for _ in 0..64 { match cur.parent.as_deref().and_then(|id| p.find_clip(id)) { Some(pc) if pc.id != c.id && !chain.iter().any(|x| x.id == pc.id) => { chain.push(pc); cur = pc; } _ => break } }
    if chain.is_empty() { return me; }
    let root = chain[chain.len() - 1]; let mut w = local_xform(root, clip_local_time(root, t));
    for node in chain[..chain.len() - 1].iter().rev() { w = compose_xform(&w, &local_xform(node, clip_local_time(node, t)), &node.inherit); }
    compose_xform(&w, &me, &c.inherit)
}
// thread-local-ok: frame-scoped parented-pose memo; MemoScope clears it at frame entry and restores the previous value on drop (also on error/panic), so nothing survives a render
thread_local! { static XMEMO: std::cell::RefCell<Option<std::collections::HashMap<(usize, u64, u64), (String, Xform)>>> = const { std::cell::RefCell::new(None) }; }
/// Frame-scoped memo for parented clips: the project cannot change inside one render_frame call, so (project, clip id, lt) fixes the resolved transform. Active only between `MemoScope::enter` and drop on this thread; outside a frame every call resolves afresh.
pub struct MemoScope(Option<std::collections::HashMap<(usize, u64, u64), (String, Xform)>>);
impl MemoScope { pub fn enter() -> MemoScope { MemoScope(XMEMO.with(|m| m.borrow_mut().replace(Default::default()))) } }
impl Drop for MemoScope { fn drop(&mut self) { let prev = self.0.take(); XMEMO.with(|m| *m.borrow_mut() = prev); } }
fn id_hash(s: &str) -> u64 { let mut h: u64 = 0xcbf29ce484222325; for b in s.bytes() { h ^= b as u64; h = h.wrapping_mul(0x100000001b3); } h }
fn resolve_memo(p: &Project, c: &Clip, lt: f64) -> Xform {
    let key = (p as *const Project as usize, id_hash(&c.id), lt.to_bits());
    if let Some(x) = XMEMO.with(|m| m.borrow().as_ref().and_then(|h| h.get(&key).filter(|(id, _)| *id == c.id).map(|(_, x)| *x))) { return x; }
    let x = resolve_xform(p, c, lt); XMEMO.with(|m| if let Some(h) = m.borrow_mut().as_mut() { h.insert(key, (c.id.clone(), x)); }); x
}
/// One field of `resolve_xform`. Without a parent it evaluates only the requested field (same cost and values as the old direct prop read).
pub(crate) fn xprop(p: &Project, c: &Clip, k: &str, lt: f64) -> f64 {
    if c.parent.is_some() { let t = resolve_memo(p, c, lt); return match k { "x" => t.x, "y" => t.y, "scale" => t.scale, "rotation" => t.rotation, _ => t.opacity }; }
    /* xform-lint: ok */ match k { "x" => prop(c, "x", lt), "y" => prop(c, "y", lt), "scale" => prop(c, "scale", lt), "rotation" => prop(c, "rotation", lt), _ => prop(c, "opacity", lt) } }
fn prop(c: &Clip, k: &str, lt: f64) -> f64 { c.props.get(k).map(|x| x.at(lt)).unwrap_or(0.0) }
/// like prop, but a missing property is `d` (fill_alpha / stroke_alpha default to 1 so old projects render as before)
fn prop_or(c: &Clip, k: &str, lt: f64, d: f64) -> f64 { c.props.get(k).map(|x| x.at(lt)).unwrap_or(d) }

/// Inverse-mapped transform (scale/rotate/translate around centre) with alpha-correct bilinear sampling and
/// supersampling (2x2 for any resample, up to 4x4 when minifying) so downscaled and rotated layers are antialiased.
/// Alpha bounding box (x0,y0,x1,y1) of a frame, None if fully transparent.
/// Kill switch for the bounded shape raster (default on); tests prove on/off output is bit-identical.
static SHAPE_BOUND: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);
pub fn set_shape_bound(on: bool) { SHAPE_BOUND.store(on, std::sync::atomic::Ordering::Relaxed); }
static SHAPE_HINT: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);
pub fn set_shape_hint(on: bool) { SHAPE_HINT.store(on, std::sync::atomic::Ordering::Relaxed); }
/// tight alpha bbox when every pixel outside region (x0,y0,x1,y1 exclusive) is known to be zero: same result as alpha_bbox, scans only the region
fn alpha_bbox_in(src: &Frame, r: (usize, usize, usize, usize)) -> Option<(usize, usize, usize, usize)> { let w = src.w; let (rx0, ry0, rx1, ry1) = (r.0.min(src.w), r.1.min(src.h), r.2.min(src.w), r.3.min(src.h)); let (mut x0, mut y0, mut x1, mut y1) = (w, src.h, 0usize, 0usize); let mut any = false;
    for y in ry0..ry1 { let row = &src.d[y * w * 4..(y + 1) * w * 4]; let mut first = None; let mut last = 0; for x in rx0..rx1 { if row[x * 4 + 3] > 0.0 { if first.is_none() { first = Some(x); } last = x; } } if let Some(f0) = first { any = true; x0 = x0.min(f0); x1 = x1.max(last); y0 = y0.min(y); y1 = y1.max(y); } }
    if any { Some((x0, y0, x1, y1)) } else { None } }
pub(crate) fn alpha_bbox(src: &Frame) -> Option<(usize, usize, usize, usize)> { let (w, h) = (src.w, src.h); let (mut x0, mut y0, mut x1, mut y1) = (w, h, 0usize, 0usize); let mut any = false;
    for y in 0..h { let row = &src.d[y * w * 4..(y + 1) * w * 4]; let mut first = None; let mut last = 0; for x in 0..w { if row[x * 4 + 3] > 0.0 { if first.is_none() { first = Some(x); } last = x; } } if let Some(f0) = first { any = true; x0 = x0.min(f0); x1 = x1.max(last); y0 = y0.min(y); y1 = y1.max(y); } }
    if any { Some((x0, y0, x1, y1)) } else { None } }
/// Scale (about the centre), rotate and move a layer the way the compositor does (bicubic magnification in v10).
pub fn transform(src: &Frame, scale: f64, rot_deg: f64, dx: f64, dy: f64) -> Frame { transform_bb(src, alpha_bbox(src), scale, rot_deg, dx, dy) }
thread_local! { static BACKDROP: std::cell::RefCell<Option<std::rc::Rc<Frame>>> = Default::default(); }
/// Composite of all layers below the clip currently being rendered. Only set while an effect that declares `needs_backdrop` runs; None otherwise.
pub fn backdrop() -> Option<std::rc::Rc<Frame>> { BACKDROP.with(|b| b.borrow().clone()) }
// thread-local-ok: Reusable transform scratch only. Each checkout clears its dirty rectangle and checks the row stride.
thread_local! { static POOL: std::cell::RefCell<Vec<(Vec<f32>, usize, (usize, usize, usize, usize))>> = Default::default(); }
/// Reusable layer buffers: a returned buffer is zero except inside its dirty rect, which is cleared on reuse (avoids a fresh 14 MB page-faulted allocation per layer).
fn pool_take(w: usize, h: usize) -> Frame { let n = w * h * 4; let hit = POOL.with(|p| { let mut p = p.borrow_mut(); p.iter().position(|(v, stride, _)| *stride == w && v.len() == n).map(|i| p.swap_remove(i)) });
    match hit { Some((mut v, _, (x0, y0, x1, y1))) => { for y in y0..=y1.min(h - 1) { v[(y * w + x0) * 4..(y * w + x1.min(w - 1) + 1) * 4].fill(0.0); } Frame { w, h, d: v } }, None => Frame::new(w, h) } }
fn pool_give(f: Frame, rect: (usize, usize, usize, usize)) { POOL.with(|p| { let mut p = p.borrow_mut(); if p.len() < 3 { p.push((f.d, f.w, rect)); } }); }
thread_local! { static LAST_RECT: std::cell::Cell<Option<(usize, usize, usize, usize)>> = Default::default(); }
/// v10 transition motion blur: when the clip's transition moves it (slide, zoom, spin, barn doors...), the transition's
/// (dscale, drot, ddx, ddy) at sample times across a 180-degree shutter, relative to this frame's own plan. None when the
/// transition does not move it by a pixel this frame, or carries its own streak (whip, zoom_blur).
fn transition_shutter(c: &Clip, lt: f64, fps: f64, w: usize, h: usize, bb: Option<(usize, usize, usize, usize)>) -> Option<Vec<(f64, f64, f64, f64)>> {
    let tr = c.transition_in.as_ref()?;
    if tr.kind.starts_with("whip") || tr.kind == "zoom_blur" || tr.duration <= 0.0 { return None; }
    let at = |t: f64| { let pl = crate::transitions::plan(tr, t.clamp(0.0, tr.duration), w, h); (pl.scale, pl.rot, pl.dx, pl.dy) };
    let p0 = at(lt); let sh = 0.5 / fps.max(1.0);
    let (a, b) = (at(lt - sh * 0.5), at(lt + sh * 0.5));
    let hd = crate::shutter::pivot_radius(bb, w, h);
    let travel = (b.2 - a.2).hypot(b.3 - a.3) + (b.0 - a.0).abs() * hd + (b.1 - a.1).to_radians().abs() * hd;
    if travel < 1.0 { return None; }
    let n = ((travel / 1.5).ceil() as usize).clamp(3, 48);
    Some((0..n).map(|k| { let t = lt - sh * 0.5 + sh * (k as f64 + 0.5) / n as f64; let q = at(t); (q.0 / p0.0.max(1e-6), q.1 - p0.1, q.2 - p0.2, q.3 - p0.3) }).collect())
}
/// Average of the layer drawn at each transition sample, premultiplied and in linear light (a streak, not stacked copies).
fn transition_blur(f: &Frame, bb: Option<(usize, usize, usize, usize)>, samples: &[(f64, f64, f64, f64)], base: (f64, f64, f64, f64)) -> Frame {
    let encoded = crate::quality::encoded();
    let (w, h) = (f.w, f.h); let mut acc = Frame::new(w, h); let n = samples.len().max(1) as f32;
    for &(ds, dr, ddx, ddy) in samples {
        let tf = transform_bb(f, bb, base.0 * ds, base.1 + dr, base.2 + ddx, base.3 + ddy);
        for (o, q) in acc.d.chunks_exact_mut(4).zip(tf.d.chunks_exact(4)) { let a = q[3]; if a <= 0.0 { continue; } for j in 0..3 { o[j] += composite::decode(q[j], encoded) * a; } o[3] += a; }
    }
    for o in acc.d.chunks_exact_mut(4) { let a = o[3]; if a > 1e-6 { for j in 0..3 { o[j] = composite::encode(o[j] / a, encoded); } o[3] = a / n; } }
    acc
}

/// Catmull-Rom weights for a fractional offset (v10 magnification: sharper than bilinear, no ringing worth noticing).
#[inline] fn catmull_rom(t: f32) -> [f32; 4] { let (t2, t3) = (t * t, t * t * t); [(-t3 + 2.0 * t2 - t) * 0.5, (3.0 * t3 - 5.0 * t2 + 2.0) * 0.5, (-3.0 * t3 + 4.0 * t2 + t) * 0.5, (t3 - t2) * 0.5] }

fn transform_bb(src: &Frame, bb: Option<(usize, usize, usize, usize)>, scale: f64, rot_deg: f64, dx: f64, dy: f64) -> Frame {
    transform_sample(src, bb, scale, rot_deg, dx, dy, false)
}

fn transform_sample(src: &Frame, bb: Option<(usize, usize, usize, usize)>, scale: f64, rot_deg: f64, dx: f64, dy: f64, fast: bool) -> Frame {
    if (scale - 1.0).abs() < 1e-9 && rot_deg == 0.0 && dx == 0.0 && dy == 0.0 {
        // The identity pose can be a real shutter sample.
        // An identity clone may have hidden RGB outside the alpha bounds.
        LAST_RECT.with(|l| l.set(bb.map(|_| (0, 0, src.w - 1, src.h - 1))));
        return Frame { w: src.w, h: src.h, d: src.d.clone() };
    }
    LAST_RECT.with(|l| l.set(None)); let tp0 = std::time::Instant::now(); let (w, h) = (src.w, src.h); let mut o = pool_take(w, h); prof("tb_alloc", tp0);
    // Here integer coordinates denote texel centres, unlike edge-based layer coordinates.
    let offset = if crate::quality::v10() { 0.5 } else { 0.0 };
    let (cx, cy) = (w as f64/2.0 - offset, h as f64/2.0 - offset); let r = rot_deg.to_radians(); let (s, co) = (r.sin(), r.cos());
    let inv = 1.0 / scale.max(1e-6);
    let pure_shift = (scale - 1.0).abs() < 1e-9 && rot_deg == 0.0 && dx.fract() == 0.0 && dy.fract() == 0.0;
    let v10 = crate::quality::v10();
    let area = v10 && !pure_shift && (scale < 1.0 || fast);
    let encoded = crate::quality::encoded();
    let cubic = v10 && !pure_shift && !area;
    let ns = if pure_shift || fast || cubic || area { 1 } else { ((inv.ceil() as usize).max(2)).min(4) };
    let nsf = ns as f64; let wgt = 1.0 / (ns * ns) as f32;
    // only visit output pixels that can receive content: forward-map the source's opaque bounding box
    let (bx0, by0, bx1, by1) = match bb { Some(b) => b, None => return o };
    let (mut ox0, mut oy0, mut ox1, mut oy1) = (f64::MAX, f64::MAX, f64::MIN, f64::MIN);
    for (qx, qy) in [(bx0 as f64 - 1.0, by0 as f64 - 1.0), (bx1 as f64 + 2.0, by0 as f64 - 1.0), (bx0 as f64 - 1.0, by1 as f64 + 2.0), (bx1 as f64 + 2.0, by1 as f64 + 2.0)] {
        let (ux, uy) = ((qx - cx) * scale, (qy - cy) * scale); let fx = ux * co - uy * s + cx + dx; let fy = ux * s + uy * co + cy + dy; ox0 = ox0.min(fx); oy0 = oy0.min(fy); ox1 = ox1.max(fx); oy1 = oy1.max(fy); }
    let (rx0, ry0) = ((ox0.floor() - 2.0).max(0.0) as usize, (oy0.floor() - 2.0).max(0.0) as usize); let (rx1, ry1) = (((ox1.ceil() + 2.0).min(w as f64 - 1.0)).max(0.0) as usize, ((oy1.ceil() + 2.0).min(h as f64 - 1.0)).max(0.0) as usize);
    // A tiny downscaled layer may lie wholly left/above the first texel
    // centre and still contribute to that texel's half-pixel footprint.
    let lower_edge = if area { -0.5 } else { 0.0 };
    if ox1 < lower_edge || oy1 < lower_edge || ox0 > w as f64 || oy0 > h as f64 { return o; }
    LAST_RECT.with(|l| l.set(Some((rx0, ry0, rx1, ry1))));
    // rot==0: sx depends only on (x, sub-x) and sy only on (y, sub-y); precompute (exactly the same f64 expressions, since px*1.0+py*0.0 == px)
    let axis_aligned = rot_deg == 0.0;
    let xt: Vec<f64> = if axis_aligned { (0..w * ns).map(|k| { let (x, sx_) = (k / ns, k % ns); let px = x as f64 + (sx_ as f64 + 0.5) / nsf - 0.5 - cx - dx; (px * co + 0.0 * s) * inv + cx }).collect() } else { vec![] };
    let yt: Vec<f64> = if axis_aligned { (0..h * ns).map(|k| { let (y, sy_) = (k / ns, k % ns); let py = y as f64 + (sy_ as f64 + 0.5) / nsf - 0.5 - cy - dy; (-0.0 * s + py * co) * inv + cy }).collect() } else { vec![] };
    // Full-quality minification: the projection of one output texel rotates
    // with the inverse map. Quarter-turn squares remain axis aligned. Fast
    // shutter taps deliberately keep their cheaper reference approximation.
    let rotated = (area && !fast && rot_deg.rem_euclid(90.) != 0.)
        .then(|| rotated_area::Footprint::new(inv, co, s));
    let yy_row = |y: usize, _r0: usize| y;
    let tpl = std::time::Instant::now();
    if area && axis_aligned && resample::axis_area(src, &mut o, (rx0, ry0, rx1, ry1), &xt, &yt, inv.max(1.0), encoded) {
        prof("tb_loop", tpl);
        return o;
    }
    crate::par::rows_mut(&mut o.d[ry0 * w * 4..(ry1 + 1) * w * 4], w * 4, |yy, orow| { let y = ry0 + yy; for x in rx0..=rx1 {
        let mut acc = [0f32; 4];
        let mut edge = 1.0;
        for sy_ in 0..ns { for sx_ in 0..ns {
            let (sx, sy) = if axis_aligned { (xt[x * ns + sx_], yt[yy_row(y, ry0) * ns + sy_]) } else {
            let px = x as f64 + (sx_ as f64 + 0.5) / nsf - 0.5 - cx - dx; let py = y as f64 + (sy_ as f64 + 0.5) / nsf - 0.5 - cy - dy;
            ((px*co + py*s)*inv + cx, (-px*s + py*co)*inv + cy) };
            if area {
                let p = if let Some(shape) = &rotated { shape.sample(src, sx, sy, encoded) }
                    else { resample::area(src, sx, sy, inv.max(1.0), encoded) };
                orow[x*4..x*4+4].copy_from_slice(&p);
                continue;
            }
            if cubic {
                edge = resample::edge_alpha(sx, w, scale) * resample::edge_alpha(sy, h, scale);
                if edge <= 0.0 { continue; }
                let (fx0, fy0) = (sx.floor(), sy.floor()); let (wx, wy) = (catmull_rom((sx - fx0) as f32), catmull_rom((sy - fy0) as f32));
                for (j, wyj) in wy.iter().enumerate() { let yy = (fy0 as isize + j as isize - 1).clamp(0, h as isize - 1) as usize;
                    for (i, wxi) in wx.iter().enumerate() { let xx = (fx0 as isize + i as isize - 1).clamp(0, w as isize - 1) as usize;
                        let q = (yy*w+xx)*4; let a = src.d[q+3]; let ka = wxi * wyj * a; acc[0] += src.d[q]*ka; acc[1] += src.d[q+1]*ka; acc[2] += src.d[q+2]*ka; acc[3] += wxi * wyj * a; } }
                continue;
            }
            if sx < -0.5 || sy < -0.5 || sx > w as f64 - 0.5 || sy > h as f64 - 0.5 { continue; }
            let (sx, sy) = (sx.clamp(0.0, (w-1) as f64), sy.clamp(0.0, (h-1) as f64));
            let (x0, y0) = (sx.floor() as usize, sy.floor() as usize); let (x1, y1) = ((x0+1).min(w-1), (y0+1).min(h-1));
            let (fx, fy) = ((sx - x0 as f64) as f32, (sy - y0 as f64) as f32);
            let wts = [(x0, y0, (1.0-fx)*(1.0-fy)), (x1, y0, fx*(1.0-fy)), (x0, y1, (1.0-fx)*fy), (x1, y1, fx*fy)];
            for (qx, qy, k) in wts { let i = (qy*w+qx)*4; let a = src.d[i+3]; let ka = k * a; acc[0] += src.d[i]*ka; acc[1] += src.d[i+1]*ka; acc[2] += src.d[i+2]*ka; acc[3] += ka; }
        }}
        let a = acc[3]; let oi = x*4; if a > 1e-6 { orow[oi] = acc[0]/a; orow[oi+1] = acc[1]/a; orow[oi+2] = acc[2]/a; orow[oi+3] = a * wgt; if cubic { orow[oi+3] = orow[oi+3].min(1.0) * edge; if encoded { for k in 0..3 { orow[oi+k] = orow[oi+k].max(0.0); } } } }
    } });
    prof("tb_loop", tpl); o
}

/// Stabilize, Synthesize Edges (stabilize.rs Framing::SynthesizeEdges, AE "Stabilize, Synthesize Edges"). Pixels of the transformed
/// frame `f` with alpha < 1 are filled by compositing UNDER them (premultiplied: out = cur + (1 - cur.a) nb) the clip's neighbouring
/// source frames k = +1, -1, +2, -2, ... up to +-stab_fill, each warped into this output by W_k = A_t B_t^-1 S_t S_u^-1 B_u at
/// u = lt + k / fps: B_u is the clip's own x/y/scale/rotation at u, S_u the smooth path rebuilt from stab_ss/sr/sx/sy the same way,
/// A_t = (scale, rotation, dx, dy) the transform drawn now (== B_t unless a parent, motion path or transition adds to it).
/// The neighbour is this clip's decoded media frame at u (`source_frame`: time mode, speed, fit, flow blur, colour input stage)
/// WITHOUT the clip's effects and masks. Neighbours outside the clip or the decoded window (prepare_window widens it by stab_fill)
/// are skipped; stops once every pixel is opaque. `f` holds straight colour (transform_bb's convention), and so does the result.
fn synth_edges(p: &Project, c: &Clip, f: &mut Frame, lt: f64, a_t: (f64, f64, f64, f64), cache: &Cache) {
    const OPAQUE: f32 = 1.0 - 1e-6;
    let n = prop(c, "stab_fill", lt).min(30.0) as i64; if n < 1 { return; }
    let open = |g: &Frame| g.d.chunks_exact(4).any(|px| px[3] < OPAQUE); if !open(&*f) { return; }
    let offset = if p.v10() { 0.5 } else { 0.0 };
    let (cx, cy) = (f.w as f64 / 2.0 - offset, f.h as f64 / 2.0 - offset);
    // similarity p -> [a -b; b a] p + (tx, ty) as [a, b, tx, ty], from transform_bb's (scale, rotation deg, x, y) about the centre
    let sim = |s: f64, r: f64, x: f64, y: f64| -> [f64; 4] { let (a, b) = (s * r.to_radians().cos(), s * r.to_radians().sin()); [a, b, cx + x - (a * cx - b * cy), cy + y - (b * cx + a * cy)] };
    let mul = |m: [f64; 4], q: [f64; 4]| -> [f64; 4] { [m[0] * q[0] - m[1] * q[1], m[1] * q[0] + m[0] * q[1], m[0] * q[2] - m[1] * q[3] + m[2], m[1] * q[2] + m[0] * q[3] + m[3]] };
    let inv = |m: [f64; 4]| -> [f64; 4] { let d = (m[0] * m[0] + m[1] * m[1]).max(1e-300); let (a, b) = (m[0] / d, -m[1] / d); [a, b, -(a * m[2] - b * m[3]), -(b * m[2] + a * m[3])] };
    // the stabilizer keyed B_u in the clip's LOCAL props (parenting enters through A_t), so they are read directly here
    let b_at = |u: f64| /* xform-lint: ok */ sim(prop(c, "scale", u), prop(c, "rotation", u), prop(c, "x", u), prop(c, "y", u));
    let s_at = |u: f64| sim(prop(c, "stab_ss", u), prop(c, "stab_sr", u), prop(c, "stab_sx", u), prop(c, "stab_sy", u));
    let pre = mul(sim(a_t.0, a_t.1, a_t.2, a_t.3), mul(inv(b_at(lt)), s_at(lt)));
    let fr = cache.frames_of(&c.id);
    for j in 0..2 * n { let k = if j % 2 == 0 { j / 2 + 1 } else { -(j / 2 + 1) };
        let u = lt + k as f64 / p.fps; if u < 0.0 || u >= c.duration { continue; }
        // only frames inside the decoded window: Frames::get clamps, which would composite the wrong frame
        let idx = media_index(c, c.display_time_at_fps(u,p.fps), p.fps); if !fr.is_some_and(|fr| fr.covers(idx, idx)) { continue; }
        let wk = mul(pre, mul(inv(s_at(u)), b_at(u)));
        let (sc, rot) = (wk[0].hypot(wk[1]), wk[1].atan2(wk[0]).to_degrees()); let (dx, dy) = (wk[0] * cx - wk[1] * cy + wk[2] - cx, wk[1] * cx + wk[0] * cy + wk[3] - cy);
        let src = source_frame(p, c, u, cache); let nb = transform_bb(&src, alpha_bbox(&src), sc, rot, dx, dy);
        for (px, q) in f.d.chunks_exact_mut(4).zip(nb.d.chunks_exact(4)) { let (ca, na) = (px[3], q[3]); if ca >= OPAQUE || na <= 0.0 { continue; }
            let kb = (1.0 - ca) * na; let oa = ca + kb; for i in 0..3 { px[i] = (px[i] * ca + q[i] * kb) / oa; } px[3] = oa; }
        if !open(&*f) { break; }
    }
}

/// Blend modes the compositor knows, in set_blend's schema order. The first five keep their original arithmetic; the rest
/// follow W3C Compositing and Blending Level 1: B(cb, cs) on unpremultiplied colour clamped to 0..1, cs' = (1 - ab) cs + ab B,
/// then source-over with the layer's alpha (the canvas holds premultiplied colour, sources are straight).
pub const BLEND_MODES: &[&str] = &["normal", "add", "multiply", "screen", "overlay", "darken", "lighten", "difference", "exclusion", "soft_light", "hard_light", "color_dodge", "color_burn", "linear_burn", "linear_dodge", "vivid_light", "linear_light", "pin_light", "hue", "saturation", "color", "luminosity"];

pub(crate) mod composite;
pub(crate) mod resample;
mod rotated_area;

/// V8.7.0: sRGB EOTF/OETF via a small interpolated LUT -- no powf() in the per-pixel hot path. 1024 entries
/// linearly interpolated is well under 1/4096 of an 8-bit step of error, far smaller than anything visible.
const SRGB_LUT_N: usize = 1024;
fn srgb_eotf_scalar(c: f32) -> f32 { let c = c.max(0.0); if c <= 0.040449936 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) } }
fn srgb_oetf_scalar(c: f32) -> f32 { let c = c.max(0.0); if c <= 0.0031308 { c * 12.92 } else { 1.055 * c.powf(1.0 / 2.4) - 0.055 } }
fn srgb_eotf_lut() -> &'static [f32; SRGB_LUT_N] { static LUT: std::sync::OnceLock<[f32; SRGB_LUT_N]> = std::sync::OnceLock::new(); LUT.get_or_init(|| { let mut t = [0f32; SRGB_LUT_N]; for (i, v) in t.iter_mut().enumerate() { *v = srgb_eotf_scalar(i as f32 / (SRGB_LUT_N - 1) as f32); } t }) }
fn srgb_oetf_lut() -> &'static [f32; SRGB_LUT_N] { static LUT: std::sync::OnceLock<[f32; SRGB_LUT_N]> = std::sync::OnceLock::new(); LUT.get_or_init(|| { let mut t = [0f32; SRGB_LUT_N]; for (i, v) in t.iter_mut().enumerate() { *v = srgb_oetf_scalar(i as f32 / (SRGB_LUT_N - 1) as f32); } t }) }
#[inline] fn srgb_to_linear(v: f32) -> f32 { let lut = srgb_eotf_lut(); let x = v.clamp(0.0, 1.0) * (SRGB_LUT_N - 1) as f32; let i = x as usize; let f = x - i as f32; let i1 = (i + 1).min(SRGB_LUT_N - 1); lut[i] * (1.0 - f) + lut[i1] * f }
#[inline] fn linear_to_srgb(v: f32) -> f32 { let lut = srgb_oetf_lut(); let x = v.clamp(0.0, 1.0) * (SRGB_LUT_N - 1) as f32; let i = x as usize; let f = x - i as f32; let i1 = (i + 1).min(SRGB_LUT_N - 1); lut[i] * (1.0 - f) + lut[i1] * f }

/// V8.7.1: the layer-kind rule -- linear-light is physically right for footage/image layers and for the
/// transition/crossfade math between clips (both are genuinely a mix of light), but WRONG for graphic/
/// title layers: designers author caption-box, pill and lower-third opacity in display (sRGB) space, the
/// way Photoshop and Premiere composite by default, so linearizing those blends made a semi-transparent
/// black caption plate visibly lighter and more see-through (measured: mean crop delta 14.45/255 at the
/// ~10s caption-over-footage frame, core_v02 vs real_v62). So the scope check is per TOP-layer source kind,
/// not one project-wide switch: `Source::Text` and `Source::Shape` (captions, caption plates, subscribe
/// pills, lower-thirds and any other graphic/title clip) always blend in gamma space regardless of
/// `linear_blend`.
///
/// V8.9.0 (quality audit #7): `Source::Solid`/`Source::Gradient` get the same gamma-space treatment, but
/// ONLY when the clip is not actively transitioning: a fixed-opacity Solid/Gradient clip is, in practice,
/// almost always a designer-authored scrim or dim (the audit's own example: the end-card backdrop's
/// vignette, fixed in 8.7.1 as a Shape -- a plain-color version of the same thing is a Solid), authored in
/// display space exactly like a caption plate, so it gets the same rule. A clip's own crossfade/transition
/// fade is different: `add_transition` on a Solid or Media clip is a genuine physical mix of two pictures
/// (the thing `crossfade_midpoint_is_188_with_the_option_on` measures), so it keeps honoring `linear_blend`
/// regardless of source kind -- `transitioning` is true exactly while `tplan` (the active transition plan)
/// is `Some` at the call site, so this one function covers both cases without the caller needing its own
/// copy of the rule.
fn wants_linear_blend(src: &Source, linear_blend: bool, transitioning: bool) -> bool {
    linear_blend && (transitioning || !matches!(src, Source::Text { .. } | Source::Shape { .. } | Source::Solid { .. } | Source::Gradient { .. }))
}

/// V8.7.0: `blend`/`blend_region` composite in gamma space (today's default, unchanged above). When
/// `linear` is true (Project.linear_blend), this instead linearizes RGB (not alpha -- alpha is a coverage
/// fraction, not a light value) for the row range the blend actually touches, runs the existing blend math
/// in linear light, then converts the result back -- the audit's #1 finding (a black->white crossfade
/// midpoint of 128/255 by default, 188/255 the correct linear value). Deliberately NOT routed through the
/// full color_pipeline (ACEScg working space, 16-bit decode, HDR): that measured ~3.4x slower on a real
/// auto_edit export (144.7s vs 42.4s at 720p, see CHANGELOG v8.7.0) because it reroutes decode/effects/
/// output through 16-bit float end to end. This touches only the actual composite step -- decode, grading
/// effects (auto_grade, match_shot_look) and encode are completely unaffected, gamma space throughout.
fn blend_opt(dst: &mut Frame, src: &Frame, opacity: f32, mode: &str, mask: Option<&dyn Fn(usize, usize) -> f32>, linear: bool) { blend_region_opt(dst, src, opacity, mode, mask, None, linear) }

thread_local! {
    /// Per-thread scratch for blend_region_opt's linearized src copy -- reused across the many blend calls
    /// one worker thread makes within an export batch (std::thread::scope respawns threads per BATCH, not
    /// per frame, so this still saves most of the repeated 720p/1080p-sized allocations within a batch).
    static LINEAR_SRC_SCRATCH: std::cell::RefCell<Vec<f32>> = std::cell::RefCell::new(Vec::new());
}

/// Tight row AND column bounds of src's non-transparent pixels within [ry0,ry1) -- the same margin-skip
/// blend_region already does per row, computed once up front so blend_region_opt only linearizes/delinearizes
/// the pixels actually blended, not a layer's full (often mostly-transparent) bounding box.
fn opaque_bounds(src: &Frame, w: usize, ry0: usize, ry1: usize, rx0: usize, rx1: usize) -> Option<(usize, usize, usize, usize)> {
    let (mut top, mut bot, mut left, mut right) = (ry1, ry0, rx1, rx0);
    for y in ry0..ry1 {
        let srow = &src.d[y * w * 4..(y + 1) * w * 4];
        let (mut x0, mut x1) = (rx0, rx1);
        while x0 < rx1 && srow[x0 * 4 + 3] <= 0.0 { x0 += 1; }
        if x0 == rx1 { continue; }
        while x1 > x0 && srow[(x1 - 1) * 4 + 3] <= 0.0 { x1 -= 1; }
        top = top.min(y); bot = y + 1; left = left.min(x0); right = right.max(x1);
    }
    if bot <= top || right <= left { None } else { Some((top, bot, left, right)) }
}

fn blend_region_opt(dst: &mut Frame, src: &Frame, opacity: f32, mode: &str, mask: Option<&dyn Fn(usize, usize) -> f32>, region: Option<(usize, usize, usize, usize)>, linear: bool) {
    if crate::quality::v10() {
        composite::region(dst, src, opacity, mode, mask, region, linear && crate::quality::encoded());
        return;
    }
    if !linear { blend_region(dst, src, opacity, mode, mask, region); return; }
    let w = dst.w;
    let (ry0, ry1, rx0, rx1) = match region { Some((a, b, c, d)) => (b.min(dst.h), (d + 1).min(dst.h), a.min(w), (c + 1).min(w)), None => (0, dst.h, 0, w) };
    if ry0 >= ry1 || w == 0 { blend_region(dst, src, opacity, mode, mask, region); return; }
    let Some((top, bot, left, right)) = opaque_bounds(src, w, ry0, ry1, rx0, rx1) else { return; }; // fully transparent in this region: nothing to blend, nothing to linearize
    // V8.7.0 perf (root's 2026-11-02 steer, after the first cut measured ~29% over the ~15% budget): skip
    // the sRGB<->linear round trip pixel-by-pixel, not just by bounding box. `m_id==0` ("normal", and
    // anything not one of the 4 simple named ops or the >=5 W3C table) is a plain alpha-over whose blended
    // color is the source verbatim -- blend_region's own `_ => s` arm -- so at full per-pixel coverage
    // (layer alpha * opacity * mask == 1) `out = s` regardless of which color space `s` is read in, and at
    // zero coverage dst is untouched either way. Only genuinely fractional-coverage pixels (AA glyph edges,
    // an active crossfade's mid-range opacity, a soft mask) actually need the conversion; most of a typical
    // frame (an opaque full-bleed clip, the interior of a caption's background box) does not, and this also
    // avoids the LUT's small round-trip quantization noise on pixels a copy or a no-op would've left exact.
    let m_id = match mode { "add" => 1, "multiply" => 2, "screen" => 3, "overlay" => 4, m => BLEND_MODES.iter().position(|x| *x == m).filter(|&k| k >= 5).unwrap_or(0) };
    let normal_copy = m_id == 0;
    LINEAR_SRC_SCRATCH.with(|cell| {
        let mut buf = cell.borrow_mut();
        if buf.len() != src.d.len() { buf.clear(); buf.resize(src.d.len(), 0.0); }
        for y in top..bot { let row = y * w * 4; buf[row + left * 4..row + right * 4].copy_from_slice(&src.d[row + left * 4..row + right * 4]); }
        for y in top..bot {
            let row = y * w * 4;
            for x in left..right {
                let i = row + x * 4;
                let a = buf[i + 3] * opacity * if let Some(m) = mask { m(x, y) } else { 1.0 };
                if a <= 0.0 || (normal_copy && a >= 1.0) { continue; }
                buf[i] = srgb_to_linear(buf[i]); buf[i + 1] = srgb_to_linear(buf[i + 1]); buf[i + 2] = srgb_to_linear(buf[i + 2]);
                let d = &mut dst.d[i..i + 4]; d[0] = srgb_to_linear(d[0]); d[1] = srgb_to_linear(d[1]); d[2] = srgb_to_linear(d[2]);
            }
        }
        // Swap the scratch buffer into a throwaway Frame for blend_region's &Frame signature, then take the
        // Vec back out so the next call on this thread reuses the same allocation instead of a fresh one.
        let src_lin = Frame { w: src.w, h: src.h, d: std::mem::take(&mut *buf) };
        blend_region(dst, &src_lin, opacity, mode, mask, Some((left, top, right.saturating_sub(1), bot.saturating_sub(1))));
        *buf = src_lin.d;
        for y in top..bot {
            let row = y * w * 4;
            for x in left..right {
                let i = row + x * 4;
                let a = buf[i + 3] * opacity * if let Some(m) = mask { m(x, y) } else { 1.0 };
                if a <= 0.0 || (normal_copy && a >= 1.0) { continue; }
                let d = &mut dst.d[i..i + 4]; d[0] = linear_to_srgb(d[0]); d[1] = linear_to_srgb(d[1]); d[2] = linear_to_srgb(d[2]);
            }
        }
    });
}
/// `region` (x0,y0,x1,y1 inclusive) must contain every pixel of `src` with alpha > 0; pixels outside are skipped without scanning (bit-identical to a full scan).
fn blend_region(dst: &mut Frame, src: &Frame, opacity: f32, mode: &str, mask: Option<&dyn Fn(usize, usize) -> f32>, region: Option<(usize, usize, usize, usize)>) {
    let w = dst.w; let m_id = match mode { "add" => 1, "multiply" => 2, "screen" => 3, "overlay" => 4, m => BLEND_MODES.iter().position(|x| *x == m).filter(|&k| k >= 5).unwrap_or(0) };
    let (ry0, ry1, rx0, rx1) = match region { Some((a, b, c, d)) => (b.min(dst.h), (d + 1).min(dst.h), a.min(w), (c + 1).min(w)), None => (0, dst.h, 0, w) };
    if mask.is_none() && m_id == 0 {
        // normal mode, no mask (most layers): the loop below with the mode match and mask call taken out
        for y in ry0..ry1 {
            let srow = &src.d[y * w * 4..(y + 1) * w * 4]; let drow = &mut dst.d[y * w * 4..(y + 1) * w * 4];
            let (mut x0, mut x1) = (rx0, rx1); while x0 < rx1 && srow[x0 * 4 + 3] <= 0.0 { x0 += 1; } if x0 == rx1 { continue; } while x1 > x0 && srow[(x1 - 1) * 4 + 3] <= 0.0 { x1 -= 1; }
            for (d, s) in drow[x0 * 4..x1 * 4].chunks_exact_mut(4).zip(srow[x0 * 4..x1 * 4].chunks_exact(4)) {
                let a = s[3] * opacity * 1.0; if a <= 0.0 { continue; }
                for j in 0..3 { let (b, sv) = (d[j], s[j]); d[j] = b * (1.0 - a) + sv * a; }
                d[3] = d[3] + a * (1.0 - d[3]);
            }
        }
        return;
    }
    for y in ry0..ry1 {
        let srow = &src.d[y * w * 4..(y + 1) * w * 4];
        // skip the transparent margins of the row (most layers are small)
        let (mut x0, mut x1) = (rx0, rx1); while x0 < rx1 && srow[x0 * 4 + 3] <= 0.0 { x0 += 1; } if x0 == rx1 { continue; } while x1 > x0 && srow[(x1 - 1) * 4 + 3] <= 0.0 { x1 -= 1; }
        for x in x0..x1 { let i = (y * w + x) * 4;
            let a = srow[x * 4 + 3] * opacity * if let Some(m) = mask { m(x, y) } else { 1.0 }; if a <= 0.0 { continue; }
            if m_id >= 5 { w3c_px(&mut dst.d[i..i + 4], [srow[x * 4], srow[x * 4 + 1], srow[x * 4 + 2]], a, m_id); continue; }
            for j in 0..3 {
                let (b, s) = (dst.d[i + j], srow[x * 4 + j]);
                let r = match m_id { 1 => b + s, 2 => b * s, 3 => 1.0 - (1.0 - b) * (1.0 - s), 4 => if b < 0.5 { 2.0 * b * s } else { 1.0 - 2.0 * (1.0 - b) * (1.0 - s) }, _ => s };
                dst.d[i + j] = b * (1.0 - a) + r * a;
            }
            dst.d[i + 3] = dst.d[i + 3] + a * (1.0 - dst.d[i + 3]);
        }
    }
}

/// One W3C blend-mode pixel: `d` is the premultiplied canvas pixel, `cs` the straight source colour, `a` the layer's effective alpha.
fn w3c_px(d: &mut [f32], cs: [f32; 3], a: f32, m: usize) {
    let ab = d[3]; let cbp = [d[0], d[1], d[2]];
    let cb = if ab > 0.0 { cbp.map(|v| (v / ab).clamp(0.0, 1.0)) } else { [0.0; 3] };
    let bm = w3c_blend(m, cb, cs.map(|v| v.clamp(0.0, 1.0)));
    for j in 0..3 { d[j] = a * ((1.0 - ab) * cs[j] + ab * bm[j]) + (1.0 - a) * cbp[j]; }
    d[3] = ab + a * (1.0 - ab);
}

fn w3c_dodge(b: f32, s: f32) -> f32 { if b <= 0.0 { 0.0 } else if s >= 1.0 { 1.0 } else { (b / (1.0 - s)).min(1.0) } }
fn w3c_burn(b: f32, s: f32) -> f32 { if b >= 1.0 { 1.0 } else if s <= 0.0 { 0.0 } else { 1.0 - ((1.0 - b) / s).min(1.0) } }
fn w3c_lum(c: [f32; 3]) -> f32 { 0.3 * c[0] + 0.59 * c[1] + 0.11 * c[2] }
fn w3c_sat(c: [f32; 3]) -> f32 { c[0].max(c[1]).max(c[2]) - c[0].min(c[1]).min(c[2]) }
fn w3c_clip(mut c: [f32; 3]) -> [f32; 3] {
    let l = w3c_lum(c); let n = c[0].min(c[1]).min(c[2]); let x = c[0].max(c[1]).max(c[2]);
    if n < 0.0 { c = c.map(|v| l + (v - l) * l / (l - n)); }
    if x > 1.0 { c = c.map(|v| l + (v - l) * (1.0 - l) / (x - l)); }
    c
}
fn w3c_set_lum(c: [f32; 3], l: f32) -> [f32; 3] { let d = l - w3c_lum(c); w3c_clip(c.map(|v| v + d)) }
fn w3c_set_sat(c: [f32; 3], s: f32) -> [f32; 3] {
    // sort_by is stable: tied channels keep index order
    let mut k = [0usize, 1, 2]; k.sort_by(|&p, &q| c[p].total_cmp(&c[q]));
    let (lo, mid, hi) = (k[0], k[1], k[2]); let mut o = [0.0f32; 3];
    if c[hi] > c[lo] { o[mid] = (c[mid] - c[lo]) * s / (c[hi] - c[lo]); o[hi] = s; }
    o
}
/// W3C B(cb, cs) for the BLEND_MODES index `m` (5..=21); `b` and `s` are unpremultiplied and in 0..1.
fn w3c_blend(m: usize, b: [f32; 3], s: [f32; 3]) -> [f32; 3] {
    let sep = |f: fn(f32, f32) -> f32| [f(b[0], s[0]), f(b[1], s[1]), f(b[2], s[2])];
    match m {
        5 => sep(|b, s| b.min(s)),
        6 => sep(|b, s| b.max(s)),
        7 => sep(|b, s| (b - s).abs()),
        8 => sep(|b, s| b + s - 2.0 * b * s),
        9 => sep(|b, s| if s <= 0.5 { b - (1.0 - 2.0 * s) * b * (1.0 - b) } else { let d = if b <= 0.25 { ((16.0 * b - 12.0) * b + 4.0) * b } else { b.sqrt() }; b + (2.0 * s - 1.0) * (d - b) }),
        10 => sep(|b, s| if s <= 0.5 { b * 2.0 * s } else { let t = 2.0 * s - 1.0; b + t - b * t }),
        11 => sep(w3c_dodge),
        12 => sep(w3c_burn),
        13 => sep(|b, s| (b + s - 1.0).clamp(0.0, 1.0)),
        14 => sep(|b, s| (b + s).clamp(0.0, 1.0)),
        15 => sep(|b, s| if s <= 0.5 { w3c_burn(b, 2.0 * s) } else { w3c_dodge(b, 2.0 * (s - 0.5)) }),
        16 => sep(|b, s| (b + 2.0 * s - 1.0).clamp(0.0, 1.0)),
        17 => sep(|b, s| if s <= 0.5 { b.min(2.0 * s) } else { b.max(2.0 * s - 1.0) }),
        18 => w3c_set_lum(w3c_set_sat(s, w3c_sat(b)), w3c_lum(b)),
        19 => w3c_set_lum(w3c_set_sat(b, w3c_sat(s)), w3c_lum(b)),
        20 => w3c_set_lum(s, w3c_lum(b)),
        21 => w3c_set_lum(b, w3c_lum(s)),
        _ => s,
    }
}

pub fn render_frame(p: &Project, t: f64, cache: &Cache) -> Result<Frame, String> { render_frame_opts(p, t, cache, false) }

/// `transparent`: start from a clear canvas (used for precomps) instead of opaque black.
/// Live links (link_property) are resolved fresh here, against the project as given, before anything else reads a
/// clip property -- an edit to a link's driver after link_property ran is picked up on the very next render, with
/// no need to call link_property again. Zero cost when the project has no links (the overwhelmingly common case):
/// `resolve_links` returns the same reference, no clone.
pub fn render_frame_opts(p_in: &Project, t: f64, cache: &Cache, transparent: bool) -> Result<Frame, String> {
    let tsetup = std::time::Instant::now();
    let resolved_owner; let p: &Project = if p_in.links.is_empty() && p_in.expr_scripts.is_empty() { p_in } else { resolved_owner = crate::ext::expr_interp_v7::resolve_live(p_in); resolved_owner.as_ref() };
    if !t.is_finite(){return Err("render time must be finite".into())}
    let _quality = crate::quality::enter_frame(p.v10(), p.height as usize, p.color_pipeline.enabled,p.color_pipeline.working_gamut);
    let _memo = MemoScope::enter();
    let _pinned_inputs=crate::sequence::pins::enter(p,&cache.sequence_inputs)?;
    p.color_pipeline.validate()?;p.grade_scopes.validate(p)?;
    original_vfr::validate_render_cache(p,t,cache)?;
    crate::ext::verified_dpx::validate_project(p)?;
    crate::ext::verified_dng::validate_project(p)?;
    crate::ext::verified_op1a_source::validate_project(p)?;
    crate::ext::verified_op1a_source::validate_picture_dissolves(p)?;
    crate::ext::aaf_tools::verified_external_edit::validate_project(p)?;
    crate::sequence::validate_snapshot(p)?;
    crate::scene3d::validate_holdout_project(p)?;
    crate::ext::st_map::validate_project(p)?;
    crate::ext::flat_exr_aux::validate_project(p)?;
    crate::tracked_temporal_denoise::validate_project(p)?;
    crate::vfx_graph::validate_closed_form_matte_render_project(p)?;
    crate::vfx_graph::validate_projective_roto_render_project(p)?;
    crate::vfx_graph::validate_poisson_patch_render_project(p)?;
    crate::vfx_graph::validate_multi_backing_render_project(p)?;
    for c in flat_clips(&p.tracks,0.) {if let Some(g)=&c.grade_graph{g.validate_project(p)?;}for e in c.effects {if let Some(w)=e.strings.get("bound_linear_gamut"){let g=w.parse::<usize>().map_err(|_|"bad bound linear gamut")?;if !p.color_pipeline.enabled||g!=p.color_pipeline.working_gamut||e.params.get("gamut").map(|v|(v.base,v.keys.is_empty(),v.expr.is_empty()))!=Some((g as f64,true,true)){return Err("managed linear effect no longer matches working gamut; re-add it".into())}}if let Some(white)=e.strings.get("wrapper_reference_white"){if white.parse::<f64>().ok()!=Some(p.color_pipeline.reference_white){return Err("effect wrapper reference white changed; reconfigure wrapper".into())}}if let Some(w)=e.strings.get("wrapper_working_gamut"){if !p.color_pipeline.enabled||w.parse::<usize>().ok()!=Some(p.color_pipeline.working_gamut){return Err("effect encoding wrapper no longer matches project working gamut; reconfigure or clear it".into())}}}}
    let (w, h) = (p.width as usize, p.height as usize);
    let mut out = Frame::new(w, h);
    if !transparent { for px in out.d.chunks_exact_mut(4) { px[3] = 1.0; } } // opaque black canvas
    let mut drew_any = false;
    let seed = (t * p.fps).round() as u64;
    let hidden = hidden_ids(p);
    // 3D compositor (comp3d.rs, opt-in): consecutive 3D layers wait here and are depth-composited when a 2D draw or the end flushes them
    let c3 = crate::comp3d::active(p); let mut g3: Vec<crate::comp3d::Layer> = Vec::new();
    prof("frame_setup", tsetup);
    for tr in &p.tracks { for c in &tr.clips {
        if !crate::editorial::caption_visible(p, &c.id) { continue; }
        if t < c.start - 1e-9 || t >= c.start + c.duration - 1e-9 || (hidden.contains(c.id.as_str()) && MATTE_DEPTH.with(|d| d.get()) == 0) || tr.id == ALONE_SRC_TRACK { continue; }
        crate::guard::check();
        crate::reverse_picture::validate_clip(p,c)?;
        // An artist may remove the Cryptomatte consumer but keep its binding.
        // Direct warm-cache frame composition still verifies that pair.
        if crate::ext::flat_exr_aux::bound(c)&&!c.effects.iter().any(|e|e.kind==crate::ext::flat_exr_aux::CRYPTO_EFFECT){crate::ext::flat_exr_aux::verify_crypto_clip(p,c)?;}
        if c.reverse_picture.is_some(){require_exact_picture_window(p,c,clip_local_time(c,t),cache)?;}
        if let Source::Media{asset}=&c.source {
            if actual_picture(p,c){
                crate::media_pins::require_prepared(p,asset,&cache.media_verified)?;
                if let Some(op)=crate::ext::verified_op1a_source::signature(p,c){
                    let idx=media_index(c,clip_local_time(c,t),p.fps);
                    crate::ext::verified_op1a_source::verify_warm(p,c,idx)?;
                    let marker=format!("|native_op1a_verified|{op}|");
                    if !cache.frames.get(&c.id).is_some_and(|(sig,fr,_)|sig.contains(&marker)&&!fr.still&&fr.working_linear&&fr.covers(idx,idx)){return Err("verified OP1a prepared native working record raster unavailable or stale; no fallback".into())}
                }
                if let Some(dng)=crate::ext::verified_dng::signature(p,c){
                    crate::media_pins::verify_asset(p,asset)?;
                    let marker=format!("|native_dng_verified|{dng}|");
                    if !cache.frames.get(&c.id).is_some_and(|(sig,fr,_)|sig.contains(&marker)&&fr.still&&fr.working_linear){return Err("verified DNG prepared native working raster unavailable or stale; no fallback".into())}
                }
                if let Some(dpx)=crate::ext::verified_dpx::signature(p,c){
                    crate::media_pins::verify_asset(p,asset)?;
                    let marker=format!("|native_dpx_verified|{dpx}|");
                    if !cache.frames.get(&c.id).is_some_and(|(sig,fr,_)|sig.contains(&marker)&&fr.still&&fr.working_linear){return Err("verified DPX prepared native working raster unavailable or stale; no fallback".into())}
                }
                if c.reverse_picture.is_none()&&independent_grid(c,cache){require_exact_picture_window(p,c,clip_local_time(c,t),cache)?;}
            }
        }
        if matches!(&c.source, Source::Precomp {..}) {crate::nested_clock::picture_at_for_scope(p,c,0.)?;}
        let first = !drew_any; drew_any = true;
        if let Some(rgb)=crate::ext::verified_op1a_source::render_picture_dissolve(p,c,t,cache.picture_dissolve.as_ref())? {
            crate::comp3d::flush(&mut out,&mut g3,p,t); out.d=rgb; continue;
        }
        // Capture the actual underlay once, outside the echo loop. Each side
        // includes its own grading, motion, blend modes, mattes and coverage.
        // Current two-picture transitions receive the finished canvases, including
        // opacity, blend, 3D placement and echoes, once per output frame.
        let pair = c.transition_in.as_ref().filter(|tr| p.v10() && t - c.start < tr.duration)
            .and_then(|tr| crate::transitions::plan(tr, t - c.start, w, h).compose);
        let ab = if let Some(tr) = c.transition_in.as_ref().filter(|tr|
            pair.is_some() || (tr.kind == "vfx_graph" && t - c.start + tr.spec.as_ref().and_then(|s| s.graph_offset).unwrap_or(0.) < tr.duration)) {
            crate::comp3d::flush(&mut out, &mut g3, p, t);
            Some((tr, Frame { w, h, d: out.d.clone() }))
        } else { None };
        if first && !transparent && ab.is_none() { let lt = (t - c.start).max(0.0); if let Some(b) = base_bytes(p_in, p, c, lt, cache) {
            let tq = std::time::Instant::now(); base_layer(&mut out, b, crate::keyframe::clamp_prop("opacity", xprop(p, c, "opacity", lt)) as f32, wants_linear_blend(&c.source, p.linear(), false)); prof("base_layer", tq); continue; } }
        let lt0 = if c.posterize_fps > 0.0 { (((t - c.start) * c.posterize_fps + 1e-6).floor() / c.posterize_fps).max(0.0) } else { (t - c.start).max(0.0) };
        let (ne, esp) = match &c.echo { Some(e) if !matches!(c.source, Source::Adjustment) => (e.count.min(64) as usize, e.spacing), _ => (0, 0.0) };
        let trail = c.echo.as_ref().filter(|e| e.mode == "trail");
        let total = trail.map_or((ne + 1) as f32, |e| (0..=ne)
            .filter(|&i| (0.0..c.duration).contains(&(lt0 - i as f64 * esp)))
            .map(|i| e.decay.clamp(0., 1.).powi(i as i32) as f32).sum::<f32>().max(1.));
        let avg = ne > 0 && (trail.is_some() || matches!(c.echo.as_ref().map(|e| e.mode.as_str()), Some("average"))); let mut eacc: Option<Frame> = if avg { Some(Frame::new(w, h)) } else { None };
        for ek in (0..=ne).rev() {
        let lt = lt0 - ek as f64 * esp; if lt < 0.0 || lt >= c.duration { continue; }
        if let Source::Adjustment = c.source {
            crate::comp3d::flush(&mut out, &mut g3, p, t); let tpa = std::time::Instant::now(); let mut adj = Frame { w, h, d: out.d.clone() };
            if transparent && p.v10() { unpremultiply(&mut adj); }
            let fl = resolve_flares(p, &c.effects, t, lt, cache)?;
            let resolved;
            let target = match fl { Some(effects) => { resolved = Clip { effects, ..(**c).clone() }; &resolved }, None => &**c };
            crate::ec_bridge::with_host(p, target, t, cache, || -> Result<(), String> {
                for e in &target.effects {
                    let tq = std::time::Instant::now();
                    if e.kind == "vfx_graph" && crate::layerfx::driven(e) {
                        crate::vfx_graph::apply_timeline(e, &mut adj, lt, seed, |id| render_clip_alone(p, id, t, cache))?;
                    } else {
                        effects::apply(&e.kind, &e.params, &e.strings, &mut adj, lt, seed)?;
                    }
                    if std::env::var("KIMO_PROF").is_ok() { eprintln!("ADJ {} {:.3}", e.kind, tq.elapsed().as_secs_f64()); }
                }
                Ok(())
            })?;
            if let Some(g)=&c.grade_graph{g.apply(&mut adj,lt,seed,p.fps)?;}
            p.grade_scopes.apply_clip(p,&c.id,&mut adj,lt,seed)?;
            if transparent && p.v10() {
                for (d,s) in adj.d.chunks_exact_mut(4).zip(out.d.chunks_exact(4)) {
                    for j in 0..3 { d[j] *= s[3]; }
                }
            }
            prof("adjust", tpa);
            let op = crate::keyframe::clamp_prop("opacity", xprop(p, c, "opacity", lt)) as f32; let mk: Option<Frame> = c.mask.as_ref().map(|m| { let mut mf = Frame::new(w, h); for i in 0..w*h { mf.d[i*4] = out.d[i*4]; mf.d[i*4+1] = out.d[i*4+1]; mf.d[i*4+2] = out.d[i*4+2]; mf.d[i*4+3] = 1.0; } apply_mask(&mut mf, m, lt); { let refs = |id: &str| render_clip_alone(p, id, t, cache); let ctx = crate::masks::Ctx { refs: &refs, fps: p.fps }; crate::masks::apply_stack(&mut mf, &m.layers, lt, &ctx); } mf });
            for i in 0..w*h { let k = op * mk.as_ref().map(|m| m.d[i*4+3]).unwrap_or(1.0); for j in 0..3 { out.d[i*4+j] = out.d[i*4+j] * (1.0 - k) + adj.d[i*4+j] * k; } }
            continue;
        }
        let mut src_hint: Option<(usize, usize, usize, usize)> = None;
        let mut f = if let Some(fr) = static_layer(p, c, lt, seed, t, cache)? { fr } else {
        let tp=std::time::Instant::now(); let (mut f, sh_) = source_frame_h_checked(p, c, lt, cache)?; src_hint = sh_; prof("source", tp);
        // set only now: nested precomp children render inside source_frame and would otherwise clear it
        if c.effects.iter().any(|e| crate::effects2::needs_backdrop(&e.kind)) { crate::comp3d::flush(&mut out, &mut g3, p, t); BACKDROP.with(|b| *b.borrow_mut() = Some(std::rc::Rc::new(Frame { w, h, d: out.d.clone() }))); }
        if c.effects.iter().any(|e| e.kind == "relight" || e.kind == "fracture_glass") { crate::lighting::set_scene(Some(std::rc::Rc::new(crate::lighting::build_scene(&p.lights, &p.materials, t)))); }
        let fc; let ce: &Clip = match resolve_flares(p, &c.effects, t, lt, cache)? { Some(e) => { fc = Clip { effects: e, ..(**c).clone() }; &fc } None => &**c };
        let tp=std::time::Instant::now(); let r = apply_effects_masked(p, ce, &mut f, lt, seed, t, cache, false); crate::lighting::set_scene(None); BACKDROP.with(|b| *b.borrow_mut() = None); r?; prof("effects", tp); f };
        if let Some(m) = &c.mask { apply_mask(&mut f, m, lt); if !m.layers.is_empty() { let refs = |id: &str| render_clip_alone(p, id, t, cache); let ctx = crate::masks::Ctx { refs: &refs, fps: p.fps }; crate::masks::apply_stack(&mut f, &m.layers, lt, &ctx); } }
        let mut op = crate::keyframe::clamp_prop("opacity", xprop(p, c, "opacity", lt)) as f32; // the composed (parent x local) opacity is clamped at draw: an elastic/back overshoot never draws past 0..1, while a keep_world local opacity above 1 still composes
        let mut c_blend = c.blend.as_str();
        if let (Some(e), true) = (&c.echo, ek > 0) { match e.mode.as_str() { "average" => {} m => { op *= e.decay.clamp(0.0, 1.0).powi(ek as i32) as f32; if m == "add" { c_blend = "add"; } else if m == "screen" { c_blend = "screen"; } } } }
                let (mut dx, mut dy) = (xprop(p, c, "x", lt), xprop(p, c, "y", lt));
        let mut mask: Option<Box<dyn Fn(usize, usize) -> f32>> = None;
        let (mut sc, mut rot_extra) = (xprop(p, c, "scale", lt), 0.0);
        let mp_at = |l2: f64| -> (f64, f64, f64) { match &c.motion_path { Some(mp) => { let (x, y, a) = crate::motion::sample(mp, prop(c, "path", l2), w, h); (x, y, if mp.auto_orient { a + mp.orient_offset } else { 0.0 }) } None => (0.0, 0.0, 0.0) } };
        let (mp0x, mp0y, mp0a) = mp_at(lt); dx += mp0x; dy += mp0y; rot_extra += mp0a; let mut tplan: Option<crate::transitions::Plan> = None;
        if let Some(tr_in) = &c.transition_in { if pair.is_none() && lt < tr_in.duration {
            let mut pl = crate::transitions::plan(tr_in, lt, w, h); op *= pl.op; dx += pl.dx; dy += pl.dy; sc *= pl.scale; rot_extra += pl.rot;
            if let Some(m) = crate::pushwipe::luma_mask(p, tr_in, lt, t, w, cache) { pl.mask = Some(m); } // gradient_wipe driven by a clip's luma
            if let Some(u) = pl.under.as_ref() { crate::comp3d::flush(&mut out, &mut g3, p, t); let prev = crate::pushwipe::outgoing(p, c, t, cache); u(&mut out, prev.as_ref()); if !transparent { for i in 0..w * h { out.d[i*4+3] = 1.0; } } } // push / gradient_wipe: the outgoing picture
            if let Some((col, a)) = pl.dip { crate::comp3d::flush(&mut out, &mut g3, p, t); let lin = crate::quality::encoded();
                if p.v10() {
                    for dst in out.d.chunks_exact_mut(4) { composite::over(dst, &col, a, 0, lin); }
                } else { for i in 0..w * h { for j in 0..3 { out.d[i*4+j] = if lin { linear_to_srgb(srgb_to_linear(out.d[i*4+j]) * (1.0 - a) + srgb_to_linear(col[j]) * a) } else { out.d[i*4+j] * (1.0 - a) + col[j] * a }; } out.d[i*4+3] = out.d[i*4+3] + a * (1.0 - out.d[i*4+3]); } } }
            mask = None; tplan = Some(pl);
        }}
        let mut f = f; if let Some(pl) = tplan.as_mut() { mask = pl.mask.take(); if let Some(po) = &pl.post { po(&mut f); } }
        let f = if let Some(mut pf) = crate::planar::pin_render(c, &f, lt, p.fps) { let adaptive = p.occluders.get(&c.id).map(|s| s.adaptive).unwrap_or(false); if adaptive { if let Some(sp) = p.occluders.get(&c.id) { if let Some(m) = crate::planar::adaptive_matte(c, sp, p.fps, t, w, h) { for i in 0..w * h { pf.d[i * 4 + 3] *= m[i]; } } } } if !adaptive && crate::planar::anchor_src(&c.id).is_none() { if let Some(sp) = p.occluders.get(&c.id) { crate::planar::rebuild_anchor(&c.id, sp, w, h); } } if let Some((sid, sstart)) = crate::planar::anchor_src(&c.id).filter(|_| !adaptive) { if let (Some(fr), Some(q)) = (cache.frames_of(&sid), crate::planar::pin_quad(c, lt)) { if let Some(cur) = fr.get(((t - sstart).max(0.0) * p.fps) as usize) { let g = prop(c, "pin_gain", lt) as f32; if let Some(m) = crate::planar::occluder_matte(&c.id, cur, &q, if g > 0.0 { g } else { 1.0 }) { for i in 0..w * h { pf.d[i * 4 + 3] *= m[i]; } } } } } pf } else if let Some(cs) = &c.corners { corner_pin(&f, cs) } else { f };
        let (rxv, ryv, pzv) = (prop(c, "rot_x", lt), prop(c, "rot_y", lt), prop(c, "pos_z", lt));
        if crate::three_d::uses_camera(c, rxv, ryv, pzv) {
            let cam = crate::three_d::Camera::from_props(&p.camera, t); let pose = crate::three_d::Pose { pos: [dx, dy, pzv], rot: [rxv, ryv, xprop(p, c, "rotation", lt) + rot_extra], scale: sc };
            if c3 && !c.effects.iter().any(|e| crate::effects2::is_post(&e.kind)) && tplan.as_ref().map_or(true, |pl| pl.overlay.is_none()) {
                let img = crate::three_d::render_layer(&f, &cam, &pose, prop(c, "backface", lt) != 0.0); let pj = crate::three_d::Projector::new(w, h, &cam, &pose);
                g3.push(crate::comp3d::Layer::new(p, img, f, pj, op, c_blend, mask.as_deref(), prop(c, "casts_shadows", lt) != 0.0, prop_or(c, "accepts_shadows", lt, 1.0) != 0.0)); continue;
            }
            crate::comp3d::flush(&mut out, &mut g3, p, t);
            let mut f3 = crate::three_d::render_layer(&f, &cam, &pose, prop(c, "backface", lt) != 0.0);
            // frosted_glass on a tilted layer: the pane is the projected silhouette, and it frosts what is really under it
            if c.effects.iter().any(|e| crate::effects2::is_post(&e.kind)) { BACKDROP.with(|b| *b.borrow_mut() = Some(std::rc::Rc::new(Frame { w, h, d: out.d.clone() }))); crate::frosted::set_post(true); crate::frosted::set_tilt((ryv.to_radians().sin()) as f32, (-rxv.to_radians().sin()) as f32); crate::frosted::set_slab(Some(crate::three_d::Projector::new(w, h, &cam, &pose)));
                let r: Result<(), String> = (|| { for e in c.effects.iter().filter(|e| crate::effects2::is_post(&e.kind)) { effects::apply(&e.kind, &e.params, &e.strings, &mut f3, lt, seed)?; } Ok(()) })();
                crate::frosted::set_post(false); crate::frosted::set_tilt(0.0, 0.0); crate::frosted::set_slab(None); BACKDROP.with(|b| *b.borrow_mut() = None); r?; }
            blend_opt(&mut out, &f3, op, c_blend, mask.as_deref(), wants_linear_blend(&c.source, p.linear(), tplan.is_some())); if let Some(pl) = &tplan { if let Some(ov) = &pl.overlay { ov(&mut out); } } continue;
        }
        crate::comp3d::flush(&mut out, &mut g3, p, t);
        // opt-in exact shutter (set_motion_blur samples / shutter_phase / shutter_curve); None keeps the legacy centred fixed-count sampler unchanged
        // the shutter this layer renders with: its own set_motion_blur, else the project's automatic one (current projects)
        let mbs = p.shutter_for(c);
        let ls = crate::shutter::layer_shutter(c, p.fps, lt); let lsw = ls.as_ref().map(|s| [lt + s.open, lt + s.open + s.len * 0.5, lt + s.open + s.len]);
        let motion_window = lsw.or_else(|| {
            if !p.v10() || mbs <= 0.0 { return None; }
            let half = mbs / 720.0 / p.fps;
            Some([lt - half, lt, lt + half])
        });
        let moving = if let Some(ws) = motion_window { ek == 0 && ws.iter().any(|&t2| ["x", "y", "scale", "rotation"].iter().any(|k| (xprop(p, c, k, t2) - xprop(p, c, k, lt)).abs() > 1e-9) || { let (a, b, r) = mp_at(t2); (a - mp0x).abs() > 1e-9 || (b - mp0y).abs() > 1e-9 || (r - mp0a).abs() > 1e-9 }) } else { mbs > 0.0 && ek == 0 && { let sh0 = mbs / 360.0 / p.fps; ["x", "y", "scale", "rotation"].iter().any(|k| (xprop(p, c, k, lt - sh0 * 0.5) - xprop(p, c, k, lt)).abs() > 1e-9 || (xprop(p, c, k, lt + sh0 * 0.5) - xprop(p, c, k, lt)).abs() > 1e-9) } };
        let mut from_tb = false; let tp=std::time::Instant::now(); let hint_ok = SHAPE_HINT.load(std::sync::atomic::Ordering::Relaxed) && src_hint.is_some() && c.effects.is_empty() && c.mask.is_none() && tplan.is_none() && !p.color_pipeline.enabled && !c.props.keys().any(|k| k.starts_with("pin_") || k.starts_with("mesh_")); let still_layer = !moving && (sc - 1.0).abs() < 1e-9 && xprop(p, c, "rotation", lt) + rot_extra == 0.0 && dx == 0.0 && dy == 0.0; // drawn where it is: no bounding box needed
        let bbf = if still_layer { None } else if hint_ok { alpha_bbox_in(&f, src_hint.unwrap()) } else { alpha_bbox(&f) }; prof("bbox", tp); let tp=std::time::Instant::now(); let mb_lin = crate::quality::encoded(); let f = if moving { let lts: Vec<f64> = match (&ls, lsw) { (Some(s), Some(ws)) => { let n = if s.samples > 0 { s.samples.clamp(2, 256) } else {
                // travel (px) of the fastest point per half-shutter: x/y + motion path, scale and rotation swing the bbox half-diagonal; x2 like the mask auto
                let hd = crate::shutter::pivot_radius(bbf, w, h);
                let st = |t2: f64| { let m = mp_at(t2); (xprop(p, c, "x", t2) + m.0, xprop(p, c, "y", t2) + m.1, xprop(p, c, "scale", t2), (xprop(p, c, "rotation", t2) + m.2).to_radians()) };
                let s3 = ws.map(st); let seg = |a: (f64, f64, f64, f64), b: (f64, f64, f64, f64)| (b.0 - a.0).hypot(b.1 - a.1) + (b.2 - a.2).abs() * hd + (b.3 - a.3).abs() * hd * a.2.abs().max(b.2.abs());
                crate::shutter::auto_samples(2.0 * seg(s3[0], s3[1]).max(seg(s3[1], s3[2]))) };
                crate::shutter::midpoints(s.open, s.len, n).into_iter().map(|o| lt + o).collect() }
            _ => { let n = ((mbs / 22.5).ceil() as usize).clamp(4, 16); let sh = mbs / 360.0 / p.fps; (0..n).map(|k| { let o = (k as f64 + 0.5) / n as f64 - 0.5; lt + o * sh }).collect() } }; let n = lts.len();
            // shutter_curve weights (exact sampler, non-box only): rgb = sum(w*rgb*a)/sum(w*a), alpha = sum(w*a); box (None) keeps the plain sums and alpha / n
            let cw: Option<Vec<f32>> = ls.as_ref().filter(|s| s.curve != crate::shutter::Curve::Box).map(|s| crate::shutter::weighted_midpoints(s.open, s.len, n, &s.curve).into_iter().map(|x| x.1 as f32).collect());
            let mut acc = Frame::new(w, h); let mut u: Option<(usize, usize, usize, usize)> = None;
            for (ki, &lt2) in lts.iter().enumerate() { let cwk = cw.as_ref().map(|v| v[ki]); let (mut dx2, mut dy2) = (xprop(p, c, "x", lt2), xprop(p, c, "y", lt2)); dx2 += dx - xprop(p, c, "x", lt) - mp0x; dy2 += dy - xprop(p, c, "y", lt) - mp0y; let (mp2x, mp2y, mp2a) = mp_at(lt2); dx2 += mp2x; dy2 += mp2y;
                let mut sc2 = xprop(p, c, "scale", lt2); if sc != xprop(p, c, "scale", lt) { sc2 *= sc / xprop(p, c, "scale", lt).max(1e-9); } let tf = transform_sample(&f, bbf, sc2, xprop(p, c, "rotation", lt2) + rot_extra - mp0a + mp2a, dx2, dy2, true);
                if let Some((rx0, ry0, rx1, ry1)) = LAST_RECT.with(|l| l.get()) { u = Some(match u { Some((a, b, c2, d)) => (a.min(rx0), b.min(ry0), c2.max(rx1), d.max(ry1)), None => (rx0, ry0, rx1, ry1) });
                for y in ry0..=ry1 { for x in rx0..=rx1 { let i = y * w + x; let a = tf.d[i * 4 + 3]; if a > 0.0 { let lv = |v: f32| composite::decode(v, mb_lin); if let Some(wk) = cwk { let wa = wk * a; for j in 0..3 { acc.d[i * 4 + j] += lv(tf.d[i * 4 + j]) * wa; } acc.d[i * 4 + 3] += wa; } else { for j in 0..3 { acc.d[i * 4 + j] += lv(tf.d[i * 4 + j]) * a; } acc.d[i * 4 + 3] += a; } } } }
                pool_give(tf, (rx0, ry0, rx1, ry1));
                }
            }
            if let Some((rx0, ry0, rx1, ry1)) = u { for y in ry0..=ry1 { for x in rx0..=rx1 { let i = y * w + x; let weight = acc.d[i * 4 + 3]; if weight > 0.0 { for j in 0..3 { acc.d[i * 4 + j] /= weight; if mb_lin { acc.d[i * 4 + j] = composite::encode(acc.d[i * 4 + j], true); } } } if cw.is_none() { acc.d[i * 4 + 3] /= n as f32; } else { acc.d[i * 4 + 3] = weight.min(1.0); } } } } acc }
            else if (sc - 1.0).abs() < 1e-9 && xprop(p, c, "rotation", lt) + rot_extra == 0.0 && dx == 0.0 && dy == 0.0 { f }
            else if let Some(samples) = (p.v10() && tplan.is_some()).then(|| transition_shutter(c, lt, p.fps, w, h, bbf)).flatten() {
                // drawn at each sample of the transition's motion and averaged (premultiplied, in linear light); the union of the samples can
                // reach outside one transform's rect, so the blend scans the whole frame (from_tb stays false)
                let rot0 = xprop(p, c, "rotation", lt) + rot_extra;
                transition_blur(&f, bbf, &samples, (sc, rot0, dx, dy))
            }
            else { from_tb = true; let rot=xprop(p, c, "rotation", lt) + rot_extra; original_vfr::place_native_grid(p,c,&f,dx,dy,sc,rot).unwrap_or_else(||transform_bb(&f, bbf, sc, rot, dx, dy)) };
        prof("transform", tp);
        // Stabilize, Synthesize Edges: opt-in, only media clips the stabilizer gave stab_fill and the stab_s* path; the fill can write outside
        // transform_bb's rect, so the blend scans the whole frame and the buffer is not handed back to the pool
        let mut f = f; if !moving && matches!(c.source, Source::Media { .. }) && prop(c, "stab_fill", lt) >= 1.0 && ["stab_ss", "stab_sr", "stab_sx", "stab_sy"].iter().all(|k| c.props.contains_key(*k)) {
            synth_edges(p, c, &mut f, lt, (sc, xprop(p, c, "rotation", lt) + rot_extra, dx, dy), cache); from_tb = false; }
        let transform_rect = if from_tb { LAST_RECT.with(|l| l.get()) } else { None };
        let mut f = f; if let Some(mt) = c.mask.as_ref().and_then(|m| m.matte.as_ref()) { if let Some(src) = render_clip_alone(p, &mt.source, t, cache) { let cov = crate::masks::matte_coverage(mt, &src, &p.color_pipeline); for i in 0..w * h { f.d[i * 4 + 3] *= cov[i]; } } }
        // frosted_glass runs here, after the layer transform, so it frosts what is really under the pane
        if c.effects.iter().any(|e| crate::effects2::is_post(&e.kind)) { BACKDROP.with(|b| *b.borrow_mut() = Some(std::rc::Rc::new(Frame { w, h, d: out.d.clone() }))); crate::frosted::set_post(true);
            let r: Result<(), String> = (|| { for e in c.effects.iter().filter(|e| crate::effects2::is_post(&e.kind)) { effects::apply(&e.kind, &e.params, &e.strings, &mut f, lt, seed)?; } Ok(()) })();
            crate::frosted::set_post(false); BACKDROP.with(|b| *b.borrow_mut() = None); r?; }
        // morph_cut: dense optical flow from the outgoing clip's last frame into this frame (both directions, linear-light mix)
        let mut f = f; if let Some(k) = tplan.as_ref().and_then(|pl| pl.morph) { if let Some(a) = crate::transitions::morph_prev(p, c) { if let Some(mut af) = render_clip_alone(p, &a.id, a.start + a.duration - 0.5 / p.fps, cache) { if p.v10() { unpremultiply(&mut af); } f = crate::flow::flow_interpolate(&af, &f, k, !p.color_pipeline.enabled, 2); from_tb = false; } } }
        if let Some(cf) = tplan.as_ref().and_then(|pl| pl.compose.as_ref()) { out = cf(&out, &f); continue; }
        if let Source::ShardBurst(sb) = &c.source { if let Some(d) = crate::shards::take_disp() { crate::shards::refract_canvas(&mut out, &d, &f, sb.refract_dispersion.clamp(0.0, 1.0)); } }
        if let Some(acc) = eacc.as_mut() { let wgt = op / total; for i in 0..w * h { let a = f.d[i * 4 + 3] * wgt; if a > 0.0 { for j in 0..3 { acc.d[i * 4 + j] += f.d[i * 4 + j] * a; } acc.d[i * 4 + 3] += a; } } continue; }
        let tp=std::time::Instant::now(); let rect = if from_tb { transform_rect } else { None }; blend_region_opt(&mut out, &f, op, c_blend, mask.as_deref(), rect, wants_linear_blend(&c.source, p.linear(), tplan.is_some())); prof("blend", tp);
        if let Some(r) = rect { pool_give(f, r); } else { crate::effects::recycle(f.d); }
        if let Some(pl) = &tplan { if let Some(ov) = &pl.overlay { ov(&mut out); } }
        }
        if let Some(mut acc) = eacc { crate::comp3d::flush(&mut out, &mut g3, p, t); for i in 0..w * h { let a = acc.d[i * 4 + 3]; if a > 1e-6 { for j in 0..3 { acc.d[i * 4 + j] /= a; } } } blend_opt(&mut out, &acc, 1.0, &c.blend, None, wants_linear_blend(&c.source, p.linear(), false)); }
        if let Some((tr, before)) = ab {
            crate::comp3d::flush(&mut out, &mut g3, p, t);
            out = if let Some(compose) = pair {
                compose(&before, &out)
            } else {
                crate::vfx_graph::transition(tr, before, out, (t - c.start).max(0.), seed, transparent)
                    .map_err(|e| format!("transition on '{}': {e}", c.id))?
            };
        }
    }}
    crate::comp3d::flush(&mut out, &mut g3, p, t);
    prof_dump();
    let straight_grade = transparent && p.v10() && !p.grade_scopes.timeline.is_empty();
    if straight_grade { unpremultiply(&mut out); }
    p.grade_scopes.apply_list(p,&p.grade_scopes.timeline,&mut out,t,seed)?;
    if straight_grade {
        for px in out.d.chunks_exact_mut(4) { for j in 0..3 { px[j] *= px[3]; } }
    }
    if out.d.iter().any(|v|!v.is_finite()){return Err("render produced nonfinite pixels or invalid input color settings".into())}
    Ok(out)
}

/// The compositor keeps premultiplied color on a transparent canvas (rgb = sum of src*a over below); alpha deliveries need straight alpha.
pub(crate) fn unpremultiply(f: &mut Frame) { for px in f.d.chunks_exact_mut(4) { let a = px[3]; if a > 0.0 && a < 1.0 { for j in 0..3 { px[j] /= a; } } } }
/// Opaque, display-ready pixels. The streaming and export routes share
/// the same color transform, even when preview quantization is fused.
pub(crate) fn display_frame(p: &Project, t: f64, cache: &Cache) -> Result<Frame, String> {
    crate::color::pipeline::reject_reference_route(p, "8-bit RGBA preview")?;
    let mut frame = render_frame_opts(p, t, cache, false)?;
    crate::color::pipeline::output(p, &mut frame)?;
    Ok(frame)
}

pub fn export_frame_rgba8(p: &Project, t: f64, cache: &Cache) -> Result<Vec<u8>, String> {
    display_frame(p, t, cache).map(|f| to_rgba8(&f))
}

pub(crate) fn display_frame_prepared(p: &Project, t: f64, cache: &Cache,
    finish: Option<&crate::color::display_finish::Prepared>) -> Result<Frame, String> {
    let mut frame = render_frame_opts(p, t, cache, false)?;
    crate::color::display_finish::output(p, &mut frame, (t * p.fps).round() as u64, finish)?;
    Ok(frame)
}
pub fn to_rgba8(f: &Frame) -> Vec<u8> { f.d.iter().map(|v| (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8).collect() }

/// Deterministic TPDF dither (sum of two uniforms, +/-1 LSB triangular PDF) applied in
/// display-referred [0,1] before 8-bit rounding. Fixed splitmix64 seed keyed on channel
/// index: same frame in, same bytes out. Kills mid-gradient quantization terraces.
/// V8.7.0: wired into legacy video export's per-frame quantization (export_range_cmd), gated on
/// p.color_pipeline.enabled alongside linear-light compositing and the lanczos fit above -- previously
/// only write_image_tpdf (stills) called this.
fn tpdf_lsb(i: usize) -> f64 { fn sm(mut x: u64) -> u64 { x = x.wrapping_add(0x9E3779B97F4A7C15); x = (x ^ (x >> 30)).wrapping_mul(0xBF58476D1CE4E5B9); x = (x ^ (x >> 27)).wrapping_mul(0x94D049BB133111EB); x ^ (x >> 31) } let u1 = (sm(0xD1B54A32D192ED03 ^ (i as u64).wrapping_mul(2)) >> 11) as f64 * (1.0 / 9007199254740992.0); let u2 = (sm(0xD1B54A32D192ED03 ^ (i as u64).wrapping_mul(2).wrapping_add(1)) >> 11) as f64 * (1.0 / 9007199254740992.0); u1 + u2 - 1.0 }
/// v10 export dither: TPDF noise on the colour channels only (alpha is rounded), seeded per frame so the pattern does not
/// sit still on screen frame after frame.
pub fn to_rgba8_dither(f: &Frame, frame: u64) -> Vec<u8> {
    let base = (frame as usize).wrapping_mul(0x9E37_79B1);
    f.d.iter().enumerate().map(|(i, v)| { let v = v.clamp(0.0, 1.0); if i % 4 == 3 { (v * 255.0 + 0.5) as u8 } else { ((v + (tpdf_lsb(i ^ base) * (1.0 / 255.0)) as f32) * 255.0 + 0.5).clamp(0.0, 255.0) as u8 } }).collect()
}
pub fn to_rgba8_tpdf(f: &Frame) -> Vec<u8> { f.d.iter().enumerate().map(|(i, v)| (((v.clamp(0.0, 1.0) + (tpdf_lsb(i) * (1.0 / 255.0)) as f32) * 255.0 + 0.5).clamp(0.0, 255.0)) as u8).collect() }

fn image_encoder_command(w:usize,h:usize,path:&str)->Command{let mut cmd=Command::new("ffmpeg");cmd.args(["-v","error","-y","-f","rawvideo","-pix_fmt","rgba","-s",&format!("{w}x{h}"),"-i","-","-frames:v","1",path]);cmd}
fn write_image_command(f:&Frame,cmd:&mut Command,deadline:std::time::Duration)->Result<(),String>{let size=f.w.checked_mul(f.h).and_then(|n|n.checked_mul(4)).filter(|n|*n>0&&*n==f.d.len()).ok_or("invalid image frame shape")?;crate::guard::reserve(size);let mut encoder=crate::color::process::EncodeStream::new(cmd,size,deadline)?;encoder.write(to_rgba8(f))?;encoder.finish()}
pub(crate) fn write_image(f:&Frame,path:&str)->Result<(),String>{check_still_path(path,false)?;write_image_command(f,&mut image_encoder_command(f.w,f.h,path),crate::color::process::encode_deadline(1))}
/// A still-image writer must never replace a video: two models in the director eval called contact_sheet with path = their
/// finished export, and the mp4 became a 1-frame video. `image_only` also refuses any extension that is not an image.
pub(crate) fn check_still_path(path:&str,image_only:bool)->Result<(),String>{
 let ext=std::path::Path::new(path).extension().and_then(|e|e.to_str()).map(|e|e.to_ascii_lowercase()).unwrap_or_default();
 let image=matches!(ext.as_str(),"png"|"jpg"|"jpeg"|"webp"|"bmp"|"tif"|"tiff"|"exr"|"ppm"|"tga");
 let media=matches!(ext.as_str(),"mp4"|"mov"|"m4v"|"mkv"|"webm"|"avi"|"gif"|"wav"|"mp3"|"m4a"|"aac"|"flac"|"ogg"|"opus");
 let mut head=[0u8;12];let existing_media=std::fs::File::open(path).and_then(|mut f|{use std::io::Read;f.read_exact(&mut head)}).is_ok()&&(&head[4..8]==b"ftyp"||head[..4]==[0x1A,0x45,0xDF,0xA3]||(&head[..4]==b"RIFF"&&(&head[8..12]==b"AVI "||&head[8..12]==b"WAVE"))||&head[..3]==b"ID3"||&head[..4]==b"OggS");
 if existing_media{return Err(format!("{path} is an existing video or audio file; a still image will not overwrite it. Nothing was written. Use a .png path; to look at a video file (an export or a source clip) use review_export {{path}}"))}
 if media||(image_only&&!image){return Err(format!("{path}: this writes a still image, so the path must end in .png (or .jpg). Nothing was written. To look at a video file (an export or a source clip) use review_export {{path}}"))}
 Ok(())
}
fn write_image_tpdf_command(f:&Frame,cmd:&mut Command,deadline:std::time::Duration)->Result<(),String>{let size=f.w.checked_mul(f.h).and_then(|n|n.checked_mul(4)).filter(|n|*n>0&&*n==f.d.len()).ok_or("invalid image frame shape")?;crate::guard::reserve(size);let mut encoder=crate::color::process::EncodeStream::new(cmd,size,deadline)?;encoder.write(to_rgba8_tpdf(f))?;encoder.finish()}
pub(crate) fn write_image_tpdf(f:&Frame,path:&str)->Result<(),String>{write_image_tpdf_command(f,&mut image_encoder_command(f.w,f.h,path),crate::color::process::encode_deadline(1))}

pub fn render_png(p: &Project, t: f64, path: &str, cache: &mut Cache) -> Result<(), String> { render_png_with(p, t, path, cache, None) }
pub fn render_png_with(p: &Project, t: f64, path: &str, cache: &mut Cache, fc: Option<&mut crate::framecache::FrameCache>) -> Result<(), String> {
    if p.color_pipeline.enabled && [6,7].contains(&p.color_pipeline.output_transfer) {return Err("HDR output cannot be shown as an SDR PNG; select an SDR preview output or render_high_bit_still".into())}
    prepare_preview_range(p, cache, t, t)?;
    let mut f = match fc { Some(fc) => crate::framecache::render_cached(fc, p, t, cache)?, None => render_frame(p, t, cache)? };
    let finish=crate::color::display_finish::Prepared::for_project(p)?;
    crate::color::display_finish::output(p,&mut f,(t*p.fps).round() as u64,finish.as_ref())?;
    if (original_vfr::has_project(p)||crate::ext::verified_dpx::has_project(p)||crate::ext::verified_dng::has_project(p)||crate::ext::verified_op1a_source::has_project(p))||crate::ext::flat_exr_aux::project_has_crypto(p){return staged_output::publish_completed(path,|draft|{write_image(&f,draft)?;original_vfr::verify_used(p)?;crate::ext::flat_exr_aux::verify_crypto_project(p)})}
    write_image(&f,path)
}

/// Ordinary video delivery is explicit Rec709 RGB -> limited BT709 YUV.
/// Disabled projects keep their display-sRGB render samples; only delivery changes.
pub(crate) fn legacy_encoder_command(p:&Project,path:&str,crf:u32)->Result<Command,String>{legacy_encoder_command_opts(p,path,crf,false)}
/// `low_memory` adds x264 settings that cut the encoder's RSS (shorter lookahead, fewer refs and b-frames) at a small size/quality cost. Default output bytes are unchanged.
pub(crate) fn legacy_encoder_command_opts(p:&Project,path:&str,crf:u32,low_memory:bool)->Result<Command,String>{
    let q=&p.color_pipeline;
    // V8.9.1 (audit "output transfer tag"): the fallback (no color_pipeline enabled -- the common
    // auto_edit/legacy path) used to tag every export's -color_trc as "iec61966-2-1" (the sRGB OETF curve)
    // even though legacy_encoder_command never actually applies the sRGB transfer function anywhere in its
    // pipeline -- it's gamma-space-neutral end to end. HD delivery (what every real-world player assumes
    // absent other signals) expects bt709, and the mismatch was a mistagged, not a miscoded, export: pixel
    // bytes unaffected, only the metadata was wrong. The color_pipeline-enabled explicit branch is untouched
    // (a caller who explicitly asked for output_transfer=1 still gets the literal sRGB tag they requested).
    let transfer=if q.enabled{q.validate()?;if q.output_gamut!=0{return Err("ordinary video export requires Rec709 output gamut=0; select a supported delivery output or export_high_bit".into())}match q.output_transfer{0=>"linear",1=>"iec61966-2-1",8=>"bt709",_=>return Err("ordinary video export requires exactly taggable linear/sRGB/BT709 output transfer; select a supported delivery output or export_high_bit".into())}}else{"bt709"};
    // KIMO_ENCODER (default: unset = software libx264, byte-identical argv to before): "nvenc" encodes
    // the video stream with h264_nvenc on the machine's NVIDIA GPU when one answers a real encode
    // probe (hw.rs). Same color tags, same scale; only the encoder block changes. An unavailable GPU
    // falls back to the software path with a one-line note (an export never fails over hardware).
    let requested_nvenc=matches!(std::env::var("KIMO_ENCODER").unwrap_or_default().to_ascii_lowercase().as_str(),"nvenc"|"gpu"|"hw");
    let nvenc=requested_nvenc&&crate::hw::nvenc_available();
    if requested_nvenc&&!nvenc{static W:std::sync::OnceLock<()>=std::sync::OnceLock::new();W.get_or_init(||{eprintln!("KIMO_ENCODER=nvenc requested, but no usable NVENC encoder answered the probe (KIMO_HWACCEL or driver state) -- using libx264.");});}
    let mut cmd=Command::new("ffmpeg");cmd.args(["-v","error","-y","-f","rawvideo","-pix_fmt","rgba","-s",&format!("{}x{}",p.width,p.height),"-r",&p.fps.to_string(),"-i","-"]);
    if nvenc{
        // x264 preset names do not exist on nvenc; the documented ones map to the closest p-rate.
        let preset=p.effective_x264_preset();let pnum=match preset.as_deref(){Some("ultrafast")=>1,Some("superfast")|Some("veryfast")=>2,Some("faster")|Some("fast")=>3,Some("slow")=>5,Some("slower")|Some("veryslow")=>6,_=>4};
        cmd.args(["-c:v","h264_nvenc","-preset",&format!("p{pnum}"),"-tune","hq","-rc","vbr","-cq",&crf.to_string(),"-b:v","0"]);
    }else{
        cmd.args(["-c:v","libx264"]);
        // V8.8.0 (audit #1): an explicit x264 preset. Measured at crf 18 on real footage: "slow" is both
        // smaller AND higher-SSIM than ffmpeg's own unset default ("medium"); see CHANGELOG.md v8.8.0 for the
        // numbers. None (every project before this version, and any caller that never sets it) adds no
        // `-preset` flag at all, so ffmpeg picks its own default and the argv is byte-identical to before.
        // "current" projects default to "slow" (Project::effective_x264_preset); legacy ones keep ffmpeg's default
        if let Some(preset)=p.effective_x264_preset(){cmd.args(["-preset",&preset]);}
    }
    // The frame tags are set in the filter chain too: FFmpeg 7+ can otherwise carry the input's unspecified colour metadata
    // past the encoder options, and the file plays with a guessed matrix and range.
    let tag_vf=format!("scale=out_color_matrix=bt709:out_range=tv,setparams=range=limited:color_primaries=bt709:color_trc={transfer}:colorspace=bt709");
    cmd.args(["-vf",&tag_vf,"-pix_fmt","yuv420p","-color_range","tv","-color_primaries","bt709","-color_trc",transfer,"-colorspace","bt709"]);
    if !nvenc{cmd.arg("-crf").arg(crf.to_string());}
    // current projects: aq-mode=3 (variance AQ biased to dark scenes) spends bits where 8-bit H.264 bands first: night skies,
    // vignettes, shadows and soft gradients. +faststart puts the index first so a shared file plays before it has fully downloaded.
    let mut x264p:Vec<&str>=vec![];if p.v10()&&!nvenc{x264p.push("aq-mode=3");}if low_memory&&!nvenc{x264p.push("rc-lookahead=10:ref=2:bframes=2:sync-lookahead=0");}
    if !x264p.is_empty(){cmd.args(["-x264-params",&x264p.join(":")]);}
    if p.v10()&&[".mp4",".mov",".m4v"].iter().any(|e|path.to_ascii_lowercase().ends_with(e)){cmd.args(["-movflags","+faststart"]);}
    cmd.arg(path);Ok(cmd)
}


/// Straight-alpha delivery. ProRes 4444 and PNG16 receive 16-bit RGBA
/// straight from the float renderer. Managed output must target sRGB.
pub fn export_alpha(p: &Project, path: &str, format: &str, t_in: f64, t_out: f64) -> Result<f64, String> {
    export_alpha_opts(p, path, format, t_in, t_out, false)
}
mod alpha_audio;
/// Movie outputs are transactional. PNG image sequences retain their existing
/// numbering and write semantics; an image sequence cannot embed audio.
pub fn export_alpha_opts(p: &Project, path: &str, format: &str, t_in: f64, t_out: f64, audio: bool) -> Result<f64, String> {
    match format {
        "prores4444" | "webm" => staged_output::publish_completed(path,
            |draft| export_alpha_at(p, draft, format, t_in, t_out, audio)),
        "png" | "png16" if original_vfr::has_project(p)||crate::ext::verified_dpx::has_project(p)||crate::ext::verified_dng::has_project(p)||crate::ext::verified_op1a_source::has_project(p) => Err("original-native VFR requires transactional delivery; legacy PNG sequences are not atomic; use staged render_high_bit_still or lossless movie".into()),
        "png" | "png16" if crate::ext::flat_exr_aux::project_has_crypto_shot(p) => Err("reviewed Cryptomatte shot requires transactional delivery; legacy PNG sequences are not atomic; use native EXR sequence or staged movie".into()),
        "png" | "png16" if audio => Err("PNG sequences cannot carry audio; use prores4444 or webm, or export audio separately".into()),
        _ => export_alpha_at(p, path, format, t_in, t_out, false),
    }
}
fn export_alpha_at(p: &Project, path: &str, format: &str, t_in: f64, t_out: f64, audio: bool) -> Result<f64, String> {
    crate::color::display_finish::reject_unsupported(p,"alpha export")?;
    if !t_in.is_finite() || !t_out.is_finite() || t_in < 0.0 || t_out <= t_in { return Err("range must satisfy 0 <= start < end".into()); }
    let pipeline = &p.color_pipeline;
    pipeline.validate()?;
    if pipeline.enabled && (pipeline.output_gamut != 0 || pipeline.output_transfer != 1) {
        return Err("managed alpha export requires sRGB output (gamut 0, transfer 1)".into());
    }
    let high = matches!(format, "png16" | "prores4444");
    let input = if high { "rgba64le" } else { "rgba" };
    let t_out = t_out.min(p.duration()); if t_in >= t_out { return Err("range starts after the end of the timeline".into()); }
    let f0 = (t_in * p.fps).round() as usize; let f1 = ((t_out * p.fps).round() as usize).max(f0 + 1); let n = f1 - f0;
    let mut cmd = Command::new("ffmpeg"); cmd.args(["-v", "error", "-y", "-f", "rawvideo", "-pix_fmt", input, "-s", &format!("{}x{}", p.width, p.height), "-r", &p.fps.to_string(), "-i", "-"]);
    if audio {
        crate::audio::validate_project_audio(p).map_err(|e| e.to_string())?;
        alpha_audio::attach(&mut cmd, p, path, format, sample_clock::frame_span(f0, f1, p.fps))?;
    }
    match format {
        "prores4444" => { if !path.ends_with(".mov") { return Err("prores4444 path must end in .mov".into()); } cmd.args(["-vf", "scale=in_range=pc:out_color_matrix=bt709:out_range=tv,format=yuva444p10le", "-c:v", "prores_ks", "-profile:v", "4444", "-pix_fmt", "yuva444p10le", "-alpha_bits", "16", "-vendor", "apl0", "-color_range", "tv", "-color_primaries", "bt709", "-color_trc", "iec61966-2-1", "-colorspace", "bt709", "-bsf:v", "prores_metadata=color_primaries=bt709:color_trc=13:colorspace=bt709", "-movflags", "+write_colr", path]); }
        "webm" => { if !path.ends_with(".webm") { return Err("webm path must end in .webm".into()); } cmd.args(["-c:v", "libvpx-vp9", "-pix_fmt", "yuva420p", "-auto-alt-ref", "0", "-crf", "18", "-b:v", "0", path]); }
        "png" | "png16" => { if !path.contains('%') { return Err("png path must be a pattern such as /dir/frame_%05d.png".into()); } cmd.args(["-c:v", "png", "-pix_fmt", if high { "rgba64be" } else { "rgba" }, path]); }
        _ => return Err("format must be prores4444, webm, png or png16".into()),
    }
    let frame_bytes = (p.width as usize).checked_mul(p.height as usize).and_then(|v| v.checked_mul(if high { 8 } else { 4 })).ok_or("frame overflow")?;
    let mut encoder = crate::color::process::EncodeStream::new_rendered(&mut cmd, frame_bytes, n)?;
    let mut cache = Cache::new_export();
    // The initial continuation delivery profile is one active original
    // picture clip throughout the immutable project: every replay after
    // accepting a source receipt can remain bound to that same snapshot.
    if p.tracks.len()==1&&p.tracks[0].clips.len()==1&&!crate::model::effective_mute(&p.tracks,&p.tracks[0])&&matches!(&p.tracks[0].clips[0].source,Source::Media{..}){cache.enable_original_continuation();}
    let buffers=frame_buffers(p); let has_static=has_static_sources(p);
    let nt = crate::guard::export_threads_n(p.width,p.height,export_cpu_cap(),buffers.saturating_add(if high{2}else{1})); let mut i=0;
    while i<n {
        crate::guard::check(); let mut end=(i+nt*4).min(n);
        loop { let last = (f0 + end - 1) as f64 / p.fps; match prepare_export_range(p, &mut cache, (f0 + i) as f64 / p.fps, last) { Ok(()) => break, Err(e) if end - i > 1 && (e.contains("cache budget") || e.contains("memory cap") || e.contains("bounded cache")) => { end = i + (end - i).div_ceil(2); let mut delivery_evidence=std::mem::take(cache.continuation.get_mut().unwrap_or_else(|e|e.into_inner()));delivery_evidence.clear();delivery_evidence.enabled=delivery_evidence.has_delivery_evidence();cache = Cache::new_export();*cache.continuation.get_mut().unwrap_or_else(|e|e.into_inner())=delivery_evidence; }, Err(e) => return Err(e) } }
        let bpp=if high{8}else{4};
        let mut admitted=compose_plan(p,&cache,has_static,buffers,bpp,end-i,nt);
        if admitted.1==0 {
            disable_optional_static(&mut cache); crate::effects::pool_clear();
            admitted=compose_plan(p,&cache,has_static,buffers,bpp,end-i,nt);
        }
        if admitted.1==0 { return Err(compose_admission_error(p)); }
        let (slot_count,batch_workers)=admitted; end=i+slot_count;
        let next = std::sync::atomic::AtomicUsize::new(i); let slots: Vec<std::sync::Mutex<Option<Result<Vec<u8>, String>>>> = (i..end).map(|_| std::sync::Mutex::new(None)).collect();
        std::thread::scope(|sc| { for _ in 0..batch_workers.min(end - i) { let (cache, next, slots) = (&cache, &next, &slots); crate::guard::scope_spawn(sc, move || loop { let k = next.fetch_add(1, std::sync::atomic::Ordering::SeqCst); if k >= end { break; }
            let res = render_frame_opts(p, (f0 + k) as f64 / p.fps, cache, true).and_then(|mut f| {
                unpremultiply(&mut f);
                crate::color::pipeline::output(p, &mut f)?;
                if high { crate::color::pipeline::rgba16(&f) } else { Ok(to_rgba8(&f)) }
            }); *slots[k - i].lock().unwrap() = Some(res); }); } });
        for m in slots { encoder.write(m.into_inner().unwrap().unwrap()?)?; }
        i = end;
    }
    encoder.finish()?; cache.finish_original_continuation_delivery()?; original_vfr::verify_used(p)?; crate::ext::flat_exr_aux::verify_crypto_project(p)?; if audio { crate::audio::native_pcm::verify_current(p)?; } Ok(n as f64 / p.fps)
}

/// Join picture-only range exports (`export` with `audio:false`) in order with a stream copy, then mux ONE continuous audio stream for the same
/// timeline span, so no AAC priming gap appears at the seams. `start` is the timeline time of the first part's first frame.
pub fn join_export(p: &Project, parts: &[String], path: &str, start: f64) -> Result<f64, String> {
    if original_vfr::has_project(p)||crate::ext::verified_dpx::has_project(p)||crate::ext::verified_dng::has_project(p)||crate::ext::verified_op1a_source::has_project(p) { return Err("direct picture-part join has no original-native VFR source-frame evidence; use export or export_job_start".into()); }
    crate::color::pipeline::reject_reference_route(p,"ordinary picture-part join")?;
    staged_output::publish_completed(path, |dst| join_export_at(p, parts, dst, start))
}
pub(crate) mod staged_output;
pub(crate) mod sample_clock;
fn join_export_at(p: &Project, parts: &[String], path: &str, start: f64) -> Result<f64, String> {
    if crate::ext::flat_exr_aux::project_has_crypto_shot(p){return Err("direct joining arbitrary picture parts cannot certify the reviewed Cryptomatte shot; use native project export".into());}
    if parts.is_empty() { return Err("parts must list at least one picture-only export".into()); }
    if !start.is_finite() || start < 0.0 { return Err("start must be >= 0".into()); }
    let mut total = 0.0; let mut fps0 = 0.0;
    for (i, f) in parts.iter().enumerate() { let (_, _, dur, fps) = probe(f)?; if i == 0 { fps0 = fps; } else if (fps - fps0).abs() > 1e-6 { return Err(format!("part {i} runs at {fps} fps but part 0 runs at {fps0}")); } total += dur; }
    let frames = (total * fps0).round() as usize; if frames == 0 { return Err("parts contain no frames".into()); }
    let list = std::env::temp_dir().join({ static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0); format!("kimo-join-{}-{}-{}.txt", std::process::id(), frames, N.fetch_add(1, std::sync::atomic::Ordering::Relaxed)) });
    std::fs::write(&list, parts.iter().map(|f| format!("file '{}'\n", f.replace('\'', "'\\''"))).collect::<String>()).map_err(|e| e.to_string())?;
    let out = Command::new("ffmpeg").args(["-v", "error", "-y", "-f", "concat", "-safe", "0", "-i"]).arg(&list).args(["-c", "copy", "-an", path]).output().map_err(|e| format!("ffmpeg: {e}"))?;
    let _ = std::fs::remove_file(&list);
    if !out.status.success() { return Err(format!("join failed: {}", String::from_utf8_lossy(&out.stderr).trim())); }
    let span = sample_clock::joined_span(p.fps, fps0, start, frames)?;
    if let Some(pcm) = crate::audio::mix_for_mux(p, span)? { crate::color::mux::legacy_audio(path, &pcm, frames)?; }
    crate::audio::native_pcm::verify_current(p)?;
    crate::ext::flat_exr_aux::verify_crypto_project(p)?;
    Ok(frames as f64 / fps0)
}

/// Full-frame f32 buffers one in-flight frame needs, for sizing export workers. Measured on 1080p (tests/frame_live_peak.rs): plain generators 2.0,
/// glass shards + glow/blur/bloom adjustment stacks up to 5.5, precomp depth 3 = 8, motion blur 4.25, 3D 3.0. Only scenes fully inside the measured
/// set get a lower figure (ceil(1.5 x measured), floor 4): 4 for bare generators, 9 for the measured effect/mask/shard/adjustment set.
/// Anything else (media, precomps, motion blur, 3D, other effects, grade graphs, echo, transitions) keeps the safe 12,
/// plus the reachable graph frontier or Scene3D-specific scratch (supersampling, geometry and shadow maps).
pub fn frame_buffers(p: &Project) -> usize {
    use crate::model::Source;
    // Count distinct bound images plus the live output frontier of the
    // actual compiled graph. Nested input rendering retains some already
    // acquired ancestor pictures while its child compositor runs.
    fn clip_graph_workspace(scope:&[Track], clip:&Clip, depth:usize, w:usize,h:usize,
        memo: &mut HashMap<(String, usize), usize>) -> usize {
        let key = (clip.id.clone(), depth);
        if let Some(&known) = memo.get(&key) { return known; }
        // Mark in progress to guard malformed loaded project cycles; valid
        // graph wiring rejects them. Render-alone limits nesting to 3.
        memo.insert(key.clone(), 0);
        // Scene3D uses supersampled depth and float colour planes, geometry,
        // shadow maps and optionally shutter/postprocess accumulators. The
        // default 12-frame estimate alone cannot cover SSAA4. Charge the
        // exact shared scene scratch estimator, rounded up to a full frame;
        // keep the base allowance for the surrounding clip/compositor.
        let mut peak = if let Source::Scene3D(sc)=&clip.source {
            let fb=w.saturating_mul(h).saturating_mul(16).max(1);
            let workspace=if clip.effects.iter().any(|e| crate::ec_bridge::reads_aux(&e.kind)) {
                let normals=clip.effects.iter().any(crate::scene3d::aux::may_request_normals);
                let motion=clip.effects.iter().any(crate::scene3d::aux::may_request_motion);
                crate::scene3d::aux::workspace_bytes(sc,w,h,true,normals,motion)
            } else { crate::scene3d::workspace_bytes(sc,w,h) };
            workspace.div_ceil(fb)
        } else {0};
        if clip.effects.iter().any(|e|e.kind=="st_map"){peak=peak.max(4);}
        if crate::ext::flat_exr_aux::bound(clip){peak=peak.max(8);}
        if clip.effects.iter().any(|e|e.kind==crate::tracked_temporal_denoise::KIND){peak=peak.max(10);}
        for e in clip.effects.iter().filter(|e| e.kind == "vfx_graph") {
            let parsed = e.strings.get("graph")
                .and_then(|json| crate::vfx_graph::graph_workspace_for_canvas(json, false,w,h).ok());
            let (frontier, ids) = if let Some((frontier, names)) = parsed {
                let ids: std::collections::HashSet<_> = names.iter()
                    .filter_map(|name| e.strings.get(&format!("input:{name}")))
                    .chain(e.strings.get("mask_clip_id")).map(String::as_str).collect();
                (frontier, ids)
            } else {
                let mut ids: std::collections::HashSet<_> = crate::layerfx::named_inputs(e).collect();
                if let Some(mask) = e.strings.get("mask_clip_id") { ids.insert(mask.as_str()); }
                (crate::guard::FRAME_BUFFERS_SAFE, ids)
            };
            let own = ids.len().saturating_add(frontier);
            peak = peak.max(own);
            if depth < 3 {
                for id in &ids {
                    if let Some(child) = scope.iter().flat_map(|t|t.clips.iter()).find(|c|c.id.as_str()==*id) {
                        let nested = clip_graph_workspace(scope,child,depth+1,w,h,memo);
                        if nested > 0 {
                            peak = peak.max(ids.len().saturating_add(4).saturating_add(nested));
                        }
                    }
                }
            }
        }
        // An ordinary driven layer can be a graph's external input and
        // itself read another graph through a matte/displacement/other
        // documented layer reference. Retain those ancestors' scratch too.
        // Don't traverse dead named graph inputs a second time: the compiled
        // live plan above is the authority for a graph's named bindings.
        if depth<3 {
            let graph_prefixes:Vec<_>=clip.effects.iter().filter(|e|e.kind=="vfx_graph")
                .map(|e|format!("effects.{}.strings.",e.id)).collect();
            let mut refs:std::collections::HashSet<String>=crate::model::clip_refs(clip).into_iter()
                .filter(|(field,_)|!graph_prefixes.iter().any(|prefix|field.starts_with(prefix)))
                .map(|(_,id)|id).collect();
            // These two existing render-alone call sites are not represented
            // by model::clip_refs: a keyer's clean plate and a flare occluder.
            for e in &clip.effects {
                let key=match e.kind.as_str() {"keyer"=>Some("ref_clip"),"lens_flare"=>Some("occluder"),_=>None};
                if let Some(id)=key.and_then(|k|e.strings.get(k)){refs.insert(id.clone());}
            }
            for id in refs {
                if let Some(child)=scope.iter().flat_map(|t|t.clips.iter()).find(|c|c.id==id) {
                    let nested=clip_graph_workspace(scope,child,depth+1,w,h,memo);
                    if nested>0 {peak=peak.max(nested.saturating_add(4));}
                }
            }
        }
        if let Some(graph) = clip.transition_in.as_ref().filter(|t| t.kind == "vfx_graph")
            .and_then(|t| t.spec.as_ref()).and_then(|s| s.graph.as_ref()) {
            let frontier = crate::vfx_graph::graph_workspace_for_canvas(&graph.to_string(), true,w,h)
                .map(|(n, _)| n).unwrap_or(crate::guard::FRAME_BUFFERS_SAFE);
            peak = peak.max(frontier.saturating_add(2));
        }
        if let Source::Precomp { tracks, .. } = &clip.source {
            // Precomps render against their own track namespace. A bound
            // sibling cannot be found in the outer project's top-level map.
            let mut inner_memo=HashMap::new();
            for inner in tracks.iter().flat_map(|tr| tr.clips.iter()) {
                let nested=clip_graph_workspace(tracks,inner,depth,w,h,&mut inner_memo);
                if nested > 0 { peak = peak.max(nested.saturating_add(2)); }
            }
        }
        if let Source::Emitter(e)=&clip.source{
            let history=((e.life+e.life_var.abs())/crate::particles::EMIT_BIN).ceil();
            let bins=if history.is_finite()&&history>=0.{(history as usize).saturating_add(2)}else{usize::MAX};
            let fb=w.saturating_mul(h).saturating_mul(16).max(1);
            peak=peak.saturating_add(crate::particles::silhouette_workspace(e,w,h,bins).div_ceil(fb));
        }
        memo.insert(key, peak);
        peak
    }
    let mut memo = HashMap::new();
    let graph = p.tracks.iter().flat_map(|t| t.clips.iter())
        .map(|c| clip_graph_workspace(&p.tracks,c,0,p.width as usize,p.height as usize,&mut memo)).max().unwrap_or(0);
    let safe = crate::guard::FRAME_BUFFERS_SAFE.saturating_add(graph);
    if !p.camera.is_empty() { return safe; }
    let mut rich = p.display_finish.is_some(); // Post-output film finish can hold full-frame scatter and grain scratch.
    for t in &p.tracks { for c in &t.clips {
        match &c.source { Source::Solid { .. } | Source::Gradient { .. } | Source::Shape { .. } => {}, Source::Adjustment | Source::ShardBurst(_) => rich = true, _ => return safe }
        if c.motion_blur != 0.0 || (p.shutter_for(c) > 0.0 && ["x", "y", "scale", "rotation"].iter().any(|k| c.props.get(*k).is_some_and(|pr| !pr.keys.is_empty() || !pr.expr.is_empty()))) || c.corners.is_some() || c.grade_graph.is_some() || c.echo.is_some() || c.motion_path.is_some() || c.transition_in.is_some() || c.text_fx.is_some() || c.time_remap.is_some() { return safe; }
        if c.props.keys().any(|k| ["rot_x", "rot_y", "pos_z", "flow_blur", crate::three_d::DIMENSION].contains(&k.as_str())) { return safe; }
        if c.mask.is_some() { rich = true; }
        for e in &c.effects { if !["glow", "blur", "bloom", "exposure"].contains(&e.kind.as_str()) { return safe; } rich = true; }
    } }
    if rich { 9 } else { 4 }
}

// KIMO_THREADS also bounds frame workers; otherwise an explicit one-worker
// request still spawned all hardware cores (each with its own full VFX graph).
fn export_cpu_cap() -> usize {
    std::thread::available_parallelism().map(|v| v.get()).unwrap_or(1)
        .min(crate::par::threads()).max(1)
}

fn static_cache_limit()->usize { (decode_budget::effective_heap()/12).min(128usize<<20) }
fn has_static_sources(p:&Project)->bool {
    flat_clips(&p.tracks,0.).iter().any(is_static_text)
}
fn static_growth_remaining(cache:&Cache,has_static:bool)->usize {
    if !has_static || !cache.static_insert_enabled {return 0;}
    let g=cache.statics.read().unwrap_or_else(|e|e.into_inner());
    let used=g.values().fold(0usize,|n,f|n.saturating_add(f.d.capacity().saturating_mul(4)));
    memory_plan::static_growth(static_cache_limit(),used,g.len(),true)
}
fn render_headroom(cache:&Cache,has_static:bool)->usize {
    let m=crate::guard::MemProfile::host();
    let growth=crate::effects::pool_growth_remaining().saturating_add(static_growth_remaining(cache,has_static))
        .saturating_add(if cache.silhouettes.is_some(){silhouette_memo::growth_remaining()}else{0});
    m.budget.saturating_sub(m.live).min(m.available.unwrap_or(usize::MAX)).saturating_sub(growth)
}
fn compose_plan(p:&Project,cache:&Cache,has_static:bool,buffers:usize,output_bpp:usize,slots:usize,workers:usize)->(usize,usize) {
    let plan=memory_plan::compose_plan(p.width,p.height,buffers,output_bpp,slots,workers,render_headroom(cache,has_static));
    if plan.0>0&&plan.1>0{if let Some(memo)=&cache.silhouettes{memo.admit();}}
    plan
}
fn disable_optional_static(cache:&mut Cache) {
    cache.static_insert_enabled=false;
    cache.silhouettes=None;
    // These crops are an optimization only. If even one frame cannot fit,
    // release them rather than letting optional storage prevent delivery.
    cache.statics.write().unwrap_or_else(|e|e.into_inner()).clear();
}
fn compose_admission_error(p:&Project) -> String {
    format!("render working set for {}x{} exceeds available memory for one frame after decoded cache; reduce resolution or free memory",p.width,p.height)
}

/// Only overlap an inexpensive ordinary video decode if its full estimated
/// next-window + decoder-child memory fits alongside all admitted composition
/// workers and completed slots. Managed/native, code clips and complex VFX
/// use sequential decode under memory pressure, not a racing second window.
fn prefetch_charge(p:&Project,buffers:usize,workers:usize,decoder_cap:usize)->Option<usize> {
    if p.color_pipeline.enabled || buffers>crate::guard::FRAME_BUFFERS_SAFE || workers<2 { return None; }
    let clips=flat_clips(&p.tracks,0.);
    if clips.iter().any(|c| matches!(c.source,Source::Code(_))) { return None; }
    let assets:Vec<_>=clips.iter().filter_map(|c| {
        let Source::Media{asset}=&c.source else{return None;};
        if c.props.get("audio_only").is_some_and(|q|q.at(0.)>=0.5){return None;}
        p.assets.get(asset).filter(|a|a.width>0&&a.height>0)
    }).collect();
    if assets.is_empty() || assets.iter().any(|a| a.path.to_ascii_lowercase().ends_with(".kimopx")) {return None;}
    let canvas=(p.width as usize).saturating_mul(p.height as usize).saturating_mul(4);
    let largest=assets.iter().map(|a| {
        (a.width as usize).saturating_mul(a.height as usize).saturating_mul(4).max(canvas)
    }).max().unwrap_or(canvas);
    let child=(64usize<<20).saturating_add(largest.saturating_mul(12));
    let window=decode_budget::ordinary_budget().max(decode_budget::effective_heap()/6);
    // prepare_window admits decoder waves up to export_cpu_cap(), which can
    // be larger than the memory-limited compose worker count.
    Some(memory_plan::prefetch_bytes(window,canvas,child,assets.len(),decoder_cap))
}

fn wait_written(rx:&std::sync::mpsc::Receiver<()>,pending:&mut usize)->Result<(),String>{
    use std::sync::mpsc::RecvTimeoutError;
    while *pending>0 {
        crate::guard::check();
        match rx.recv_timeout(std::time::Duration::from_millis(100)){
            Ok(())=>{*pending-=1;return Ok(())}
            Err(RecvTimeoutError::Timeout)=>continue,
            Err(RecvTimeoutError::Disconnected)=>return Err("encoder closed before draining output frames".into()),
        }
    }
    Ok(())
}

pub fn export(p: &Project, path: &str, crf: u32) -> Result<f64, String> { export_range(p, path, crf, 0.0, p.duration()) }
pub fn export_opts(p: &Project, path: &str, crf: u32, low_memory: bool) -> Result<f64, String> { export_range_opts(p, path, crf, 0.0, p.duration(), low_memory, true) }
/// Export [t_in, t_out) seconds. Frame k renders at t_in + k/fps (absolute time, so frames equal the same frames of a full export).
pub fn export_range(p: &Project, path: &str, crf: u32, t_in: f64, t_out: f64) -> Result<f64, String> { export_range_opts(p, path, crf, t_in, t_out, false, true) }
pub fn export_range_opts(p: &Project, path: &str, crf: u32, t_in: f64, t_out: f64, low_memory: bool, with_audio: bool) -> Result<f64, String> {
    if !t_in.is_finite() || !t_out.is_finite() || t_in < 0.0 || t_out <= t_in { return Err("range must satisfy 0 <= start < end".into()); }
    let t_out = t_out.min(p.duration()); if t_in >= t_out { return Err("range starts after the end of the timeline".into()); }
    let f0 = (t_in * p.fps).round() as usize; let f1 = ((t_out * p.fps).round() as usize).max(f0 + 1);
    if p.color_pipeline.enabled && [6,7].contains(&p.color_pipeline.output_transfer) { return Err("HDR delivery requires export_high_bit; legacy export is 8-bit SDR".into()); }
    let (workers, low_memory) = crate::guard::export_plan_n(p.width, p.height, export_cpu_cap(), low_memory, frame_buffers(p).saturating_add(1))?;
    staged_output::publish_completed(path, |dst| {
        legacy_frames_to(p, dst, f0, f1, crf, low_memory, with_audio, workers)
    })
}

fn legacy_frames_to(p: &Project, path: &str, f0: usize, f1: usize, crf: u32, low_memory: bool, with_audio: bool, workers: usize) -> Result<f64,String> {
    let command=legacy_encoder_command_opts(p,path,crf,low_memory)?;
    export_range_cmd_planned(p, path, f0, f1, command, false, with_audio, Some(workers))
}

/// An export job has already acquired the chunk-directory lock. Its partial is
/// deliberately visible DURING rendering and is never a deliverable: on cancel
/// or crash the job quarantines it; only the job commits completed chunks.
pub(crate) fn render_job_chunk(p:&Project, partial:&std::path::Path, crf:u32, f0:u64, f1:u64)->Result<f64,String> {
    let path=partial.to_str().ok_or("invalid chunk path")?;
    if !partial.file_name().and_then(|s|s.to_str()).is_some_and(|s|s.starts_with("chunk_") && s.ends_with(".partial.mp4")) {return Err("expected an owned partial chunk path".into());}
    let first=usize::try_from(f0).map_err(|_|"chunk start overflows")?;
    let end=usize::try_from(f1).map_err(|_|"chunk end overflows")?;
    if end<=first {return Err("chunk must contain at least one frame".into());}
    if p.color_pipeline.enabled && [6,7].contains(&p.color_pipeline.output_transfer) {return Err("HDR delivery requires export_high_bit; legacy export is 8-bit SDR".into());}
    let (workers,low_memory)=crate::guard::export_plan_n(p.width,p.height,export_cpu_cap(),true,frame_buffers(p).saturating_add(1))?;
    // A failed speculative hybrid encode can leave a partial in this exact
    // slot. Never follow a symlink or truncate a nonregular destination.
    match std::fs::symlink_metadata(partial) {
        Ok(meta) if meta.file_type().is_file()=>std::fs::remove_file(partial).map_err(|e|e.to_string())?,
        Ok(_)=>return Err("refusing non-regular partial chunk destination".into()),
        Err(e) if e.kind()==std::io::ErrorKind::NotFound=>(),
        Err(e)=>return Err(format!("inspect chunk partial: {e}"))
    }
    std::fs::OpenOptions::new().create_new(true).write(true).open(partial).map_err(|e|format!("create chunk partial: {e}"))?;
    legacy_frames_to(p,path,first,end,crf,low_memory,false,workers)
}

/// The exact encoder arguments a chunk rendered by `export_range_opts(.., low_memory: true, ..)` gets, minus its rawvideo
/// stdin input and output path: (args after the input, the `-vf` colour conversion it applies). The hybrid export
/// (ext::export_hybrid) encodes clean chunks with ffmpeg using these, so its chunks share the rendered chunks' codec
/// headers and can be stream-copied into one file with them.
pub(crate) fn chunk_encoder_args(p: &Project, crf: u32) -> Result<(Vec<String>, String), String> {
    let (_workers, low_memory) = crate::guard::export_plan_n(p.width, p.height, export_cpu_cap(), true, frame_buffers(p).saturating_add(1))?;
    let cmd = legacy_encoder_command_opts(p, "x.mp4", crf, low_memory)?;
    let mut a: Vec<String> = cmd.get_args().map(|v| v.to_string_lossy().into_owned()).collect();
    let i = a.windows(2).position(|w| w[0] == "-i" && w[1] == "-").ok_or("encoder command without a stdin input")?;
    a.drain(..i + 2); a.pop();
    let v = a.iter().position(|x| x == "-vf").ok_or("encoder command without -vf")?;
    let vf = a.remove(v + 1); a.remove(v);
    Ok((a, vf))
}

/// Decode the batch starting at local index `i` into `cache`, exactly as the old single-threaded export
/// loop did: start at a batch of `batch` frames and halve it on a cache-budget error (resetting `cache`,
/// which only ever happens on that rare fallback path). Returns the batch's actual end (exclusive).
fn decode_batch(p: &Project, cache: &mut Cache, f0: usize, i: usize, n: usize, batch: usize) -> Result<usize, String> {
    let mut end = (i + batch).min(n);
    loop {
        let last = (f0 + end - 1) as f64 / p.fps;
        let tp = std::time::Instant::now(); let pr = prepare_export_range(p, cache, (f0 + i) as f64 / p.fps, last); stage(11, tp);
        match pr {
            Ok(()) => return Ok(end),
            Err(e) if end - i > 1 && (e.contains("cache budget") || e.contains("memory cap") || e.contains("bounded cache")) => { end = i + (end - i).div_ceil(2); *cache = Cache::new_export(); }
            Err(e) => return Err(e),
        }
    }
}

/// Shared export loop: render frames f0..f1 into `command`'s stdin (RGBA8), then mux audio when `audio`.
/// `transparent` renders on a transparent canvas (alpha delivery); the ordinary export passes false.
///
/// V8.6.0 overlap: three stages run concurrently instead of the old decode-then-compose-then-write-and-block
/// sequence. While batch i composes (the existing nt-worker queue below, unchanged), a prefetch thread
/// decodes batch i+1 into a cheap Arc-sharing `snapshot()` of the cache (so it can't alias the frames compose
/// is reading), and the encoder runs on its own thread fed by a bounded channel, so the main loop never
/// blocks on the encoder's pipe — it hands off a composed batch and moves straight to the next one. Output
/// bytes are unchanged: same frames, same order, same encoder command; see tests/overlap_pipeline.rs
/// (framemd5-identical to the old sequential path) for the proof.
/// v / 255 for every byte, computed exactly as the per-pixel conversion did (`v as f32 / 255.0`).
fn u8f() -> &'static [f32; 256] { static T: std::sync::OnceLock<[f32; 256]> = std::sync::OnceLock::new(); T.get_or_init(|| std::array::from_fn(|v| v as f32 / 255.0)) }

thread_local! {
    /// Export only: (the project being exported, its plain clips from export_hybrid). Lets render_frame_opts draw a plain
    /// bottom layer straight from its decoded bytes (base_layer).
    static BASE_SIMPLE: std::cell::RefCell<Option<(usize, std::sync::Arc<std::collections::HashSet<String>>)>> = Default::default();
}
/// The decoded bytes of a plain clip that is the first layer drawn on the opaque canvas, or None to draw it normally.
fn base_bytes<'a>(p_in: &Project, p: &Project, c: &Clip, lt: f64, cache: &'a Cache) -> Option<&'a [u8]> {
    if !BASE_SIMPLE.with(|b| b.borrow().as_ref().is_some_and(|(ptr, set)| *ptr == p_in as *const Project as usize && set.contains(&c.id))) { return None; }
    if !matches!(c.source, Source::Media { .. }) { return None; }
    let fr = cache.frames_of(&c.id)?;
    if fr.linear_buf.is_some() { return None; }
    let b = fr.get(media_index(c, c.display_time_at_fps(lt,p.fps), p.fps))?;
    (b.len() == p.width as usize * p.height as usize * 4).then_some(b)
}
/// Draw a plain clip's bytes onto the canvas with blend_region's own arithmetic (normal mode, no mask, the clip's
/// opacity), reading each byte as v/255: the very values the clip's float frame would have held, without building it.
fn base_layer(out: &mut Frame, b: &[u8], op: f32, linear: bool) {
    let l = u8f();
    for (d, s) in out.d.chunks_exact_mut(4).zip(b.chunks_exact(4)) {
        let a = l[s[3] as usize] * op * 1.0; if a <= 0.0 { continue; }
        if linear && a < 1.0 { for j in 0..3 { d[j] = linear_to_srgb(srgb_to_linear(d[j]) * (1.0 - a) + srgb_to_linear(l[s[j] as usize]) * a); } d[3] = d[3] + a * (1.0 - d[3]); continue; }
        for j in 0..3 { let (bb, ss) = (d[j], l[s[j] as usize]); d[j] = bb * (1.0 - a) + ss * a; }
        d[3] = d[3] + a * (1.0 - d[3]);
    }
}

/// A frame where exactly one plain media clip is on screen (export_hybrid's clean frames) composites to that clip's
/// decoded pixels: an opaque source pixel (alpha 255) blends over the black canvas as itself (a = 1, so b*(1-a)+s*a = s
/// exactly, and v/255*255 rounds back to v), a transparent one (alpha 0, the fit's letterbox) leaves the opaque black
/// canvas. So the RGBA8 output is the decoded bytes with alpha forced to 255 and transparent pixels black -- the same
/// bytes render_frame_opts + to_rgba8 produce, without four frame-sized float buffers. None (use the full path) when
/// the frame is not clean, the clip's frames are not plain 8-bit, or any pixel is partly transparent.
fn plain_frame(p: &Project, m: &crate::ext::export_hybrid::PicMap, frame: u64, cache: &Cache) -> Option<Vec<u8>> {
    let segs = crate::ext::export_hybrid::segments(m, frame, frame + 1)?;
    let pc = &m.clean[segs.first()?.0];
    let c = p.tracks.iter().flat_map(|tr| tr.clips.iter()).find(|c| c.id == pc.id)?;
    let fr = cache.frames_of(&c.id)?;
    if fr.linear_buf.is_some() { return None; }
    let lt = c.display_time_at_fps(frame as f64 / p.fps - c.start,p.fps);
    let b = fr.get(media_index(c, lt, p.fps))?;
    if b.len() != p.width as usize * p.height as usize * 4 { return None; }
    let mut out = b.to_vec();
    for px in out.chunks_exact_mut(4) { match px[3] { 255 => {} 0 => { px[0] = 0; px[1] = 0; px[2] = 0; px[3] = 255; } _ => return None } }
    Some(out)
}

/// Export stage timings (KIMO_STAGES=1): nanoseconds summed over one export_range_cmd call, printed to stderr at its end.
/// `*_cpu` stages add up across worker threads; the others are wall time on the export's own thread.
static STAGES: [std::sync::atomic::AtomicU64; 12] = [const { std::sync::atomic::AtomicU64::new(0) }; 12];
const STAGE_NAMES: [&str; 12] = ["decode_first", "decode_wait", "compose_wall", "frame_cpu", "output_cpu", "send_wait", "encoder_write", "encoder_finish", "audio", "ffmpeg_run", "decode_call", "prepare_call"];
fn stage(i: usize, t: std::time::Instant) { STAGES[i].fetch_add(t.elapsed().as_nanos() as u64, std::sync::atomic::Ordering::Relaxed); }

pub(crate) fn export_range_cmd(p: &Project, path: &str, f0: usize, f1: usize, command: Command, transparent: bool, audio: bool) -> Result<f64, String> {
    export_range_cmd_planned(p, path, f0, f1, command, transparent, audio, None)
}
fn export_range_cmd_planned(p: &Project, path: &str, f0: usize, f1: usize, command: Command, transparent: bool, audio: bool, admitted_workers: Option<usize>) -> Result<f64, String> {
    let on = std::env::var("KIMO_STAGES").is_ok();
    if on { for s in &STAGES { s.store(0, std::sync::atomic::Ordering::Relaxed); } if let Ok(mut m) = PROF_ALL.lock() { m.clear(); } }
    let t0 = std::time::Instant::now();
    let r = export_range_cmd_inner(p, path, f0, f1, command, transparent, audio, admitted_workers);
    crate::effects::pool_clear();
    if on {
        let ms: Vec<String> = STAGES.iter().zip(STAGE_NAMES).map(|(s, n)| format!("{n}={:.0}", s.load(std::sync::atomic::Ordering::Relaxed) as f64 / 1e6)).collect();
        eprintln!("KIMO_STAGES frames={} wall_ms={:.0} {}", f1 - f0, t0.elapsed().as_secs_f64() * 1000.0, ms.join(" "));
        if let Ok(m) = PROF_ALL.lock() { eprintln!("KIMO_COMPOSE {}", m.iter().map(|(k, (s, n))| format!("{k}={:.0}ms/{n}", s * 1000.0)).collect::<Vec<_>>().join(" ")); }
    }
    r
}
fn export_range_cmd_inner(p: &Project, path: &str, f0: usize, f1: usize, mut command: Command, transparent: bool, audio: bool, admitted_workers: Option<usize>) -> Result<f64, String> {
    if audio{crate::audio::validate_project_audio(p).map_err(|e|e.to_string())?;}
    if transparent {crate::color::display_finish::reject_unsupported(p,"transparent export")?;}
    let finish=crate::color::display_finish::Prepared::for_project(p)?;let finish=finish.as_ref();
    let mut cache = Cache::new_export();
    let n = f1 - f0;
    let frame_bytes=(p.width as usize).checked_mul(p.height as usize).and_then(|v|v.checked_mul(4)).ok_or("legacy encoder frame overflow")?;
    let encoder=crate::color::process::EncodeStream::new_rendered(&mut command,frame_bytes,n)?;
    // The initial plan has already reserved the encoder's working set. Do
    // not replace its admitted count with the larger heap-only estimate.
    let buffers = frame_buffers(p);
    let nt=crate::guard::export_threads_n(p.width,p.height,export_cpu_cap(),buffers.saturating_add(1))
        .min(admitted_workers.unwrap_or(usize::MAX)).max(1);
    let batch=nt*4;
    let prefetch_decoder_cap=export_cpu_cap();
    let prefetch_bytes=prefetch_charge(p,buffers,nt,prefetch_decoder_cap);
    let has_decode_work=flat_clips(&p.tracks,0.).iter().any(|c|matches!(c.source,Source::Media{..}|Source::Code(_)));
    let has_static=has_static_sources(p);
    // plain frames skip the compositor (plain_frame); KIMO_FAST_COMPOSE=off turns this off for comparisons
    let plain_map = if finish.is_none() && !transparent && std::env::var("KIMO_FAST_COMPOSE").ok().as_deref() != Some("off") { crate::ext::export_hybrid::picture_map(p).ok() } else { None };
    let base_simple = plain_map.as_ref().map(|m| std::sync::Arc::new(m.simple.clone()));
    let plain_map = &plain_map; let base_simple = &base_simple;

    // Encoder-writer thread: owns `encoder`, drains a bounded channel. EncodeStream::write() already
    // waits on its own internal writer's ack per call (unchanged, see color/process.rs), but that wait now
    // happens off this function's critical path instead of stalling the compose/decode of the next batch.
    // At most two old output frames wait in the channel (the writer has
    // one in-flight frame). The live heap sees those old pixels; the batch
    // planner separately reserves every new output slot before composition.
    let (frame_tx,frame_rx)=std::sync::mpsc::sync_channel::<Vec<u8>>(nt.min(2));
    let (written_tx,written_rx)=std::sync::mpsc::channel::<()>();
    let writer=crate::guard::spawn_with_token(move||->Result<(),String>{
        let mut encoder=encoder;
        for frame in frame_rx { let t=std::time::Instant::now(); encoder.write(frame)?; stage(6,t); let _=written_tx.send(()); }
        let t = std::time::Instant::now(); let r = encoder.finish(); stage(7, t); r
    });

    crate::telemetry::progress_frames(0, n, "frames");
    let loop_result: Result<(), String> = (|| {
        let mut i = 0usize;
        let td = std::time::Instant::now(); let mut end = decode_batch(p, &mut cache, f0, i, n, batch)?; stage(0, td);
        let mut pending=0usize;
        while i<n {
            crate::guard::check();
            while written_rx.try_recv().is_ok(){pending=pending.saturating_sub(1);}
            let (slot_count,batch_workers)=loop {
                let admitted=compose_plan(p,&cache,has_static,buffers,4,end-i,nt);
                if admitted.1>0 {break admitted;}
                if pending>0 {wait_written(&written_rx,&mut pending)?;continue;}
                disable_optional_static(&mut cache);crate::effects::pool_clear();
                let admitted=compose_plan(p,&cache,has_static,buffers,4,end-i,nt);
                if admitted.1==0 {return Err(compose_admission_error(p));}
                break admitted;
            };
            end=i+slot_count;
            let allow_prefetch=end<n&&prefetch_bytes.is_some_and(|bytes|{
                let (slots,workers)=memory_plan::compose_plan(p.width,p.height,buffers,4,slot_count,batch_workers,
                    render_headroom(&cache,has_static).saturating_sub(bytes));
                slots==slot_count&&workers==batch_workers
            });
            let mut carried: Option<(Cache, usize)> = None;
            std::thread::scope(|osc| -> Result<(), String> {
                // Only overlap the next decode after reserving its estimated
                // bytes in addition to the admitted current batch working set.
                let prefetch = allow_prefetch.then(|| {
                    let mut snap = cache.snapshot();
                    let next_i = end;
                    crate::guard::scope_spawn(osc,move||{
                        // A fresh dedicated prefetch thread inherits the
                        // exact wave cap charged before it was started.
                        crate::par::set_thread_cap(prefetch_decoder_cap);
                        decode_batch(p,&mut snap,f0,next_i,n,batch).map(|e|(snap,e))
                    })
                });
                // work queue: nt workers pull frame indices, so one slow frame (shards) no longer idles the other cores
                let next = std::sync::atomic::AtomicUsize::new(i); let slots: Vec<std::sync::Mutex<Option<Result<Vec<u8>, String>>>> = (i..end).map(|_| std::sync::Mutex::new(None)).collect();
                let tc = std::time::Instant::now();
                std::thread::scope(|sc| { for _ in 0..batch_workers.min(end - i) { let (cache, next, slots) = (&cache, &next, &slots); crate::guard::scope_spawn(sc, move || { BASE_SIMPLE.with(|b| *b.borrow_mut() = base_simple.as_ref().map(|s| (p as *const Project as usize, s.clone()))); loop { let k = next.fetch_add(1, std::sync::atomic::Ordering::SeqCst); if k >= end { break; }
                    if let Some(r) = plain_map.as_ref().and_then(|m| { let tq = std::time::Instant::now(); let r = plain_frame(p, m, (f0 + k) as u64, cache); if r.is_some() { prof("plain_frame", tq); } r }) { *slots[k - i].lock().unwrap() = Some(Ok(r)); continue; }
                    let tf0 = std::time::Instant::now(); let res = render_frame_opts(p, (f0 + k) as f64 / p.fps, cache, transparent).and_then(|mut f| {if transparent { unpremultiply(&mut f); } prof("frame_total", tf0); stage(3, tf0); let tq = std::time::Instant::now(); crate::color::display_finish::output(p,&mut f,(f0+k) as u64,finish)?; prof("pipe_out", tq); let tr = std::time::Instant::now(); let r = if p.v10() { to_rgba8_dither(&f, (f0 + k) as u64) } else if p.linear_blend { to_rgba8_tpdf(&f) } else { to_rgba8(&f) }; prof("to_rgba8", tr); stage(4, tq); crate::effects::recycle(std::mem::take(&mut f.d)); Ok(r)}); *slots[k - i].lock().unwrap() = Some(res); } }); } });
                stage(2, tc);
                let frames: Vec<Result<Vec<u8>, String>> = slots.into_iter().map(|m| m.into_inner().unwrap().unwrap()).collect();
                let ts = std::time::Instant::now();
                for f in frames { if frame_tx.send(f?).is_err() { return Err("encoder closed early".into()); } pending+=1; }
                stage(5, ts);
                if let Some(handle) = prefetch {
                    let tw = std::time::Instant::now();
                    let joined: Result<(Cache, usize), String> = handle.join().map_err(|_| "prefetch decode thread panicked".to_string())?;
                    stage(1, tw);
                    match joined {
                        Ok((new_cache,new_end))=>{carried=Some((new_cache,new_end));}
                        // The host can change under a speculative decode. If
                        // only its admission failed, retry sequentially once.
                        Err(e) if e.contains("bounded cache")||e.contains("cache budget")||e.contains("memory cap")=>{},
                        Err(e)=>return Err(e),
                    }
                }
                Ok(())
            })?;
            i=end;
            if let Some((new_cache,new_end))=carried { cache=new_cache; end=new_end; }
            else if i<n {
                // No safely prefetched window: wait for old output pixels
                // to leave the queue, then decode with full remaining heap.
                if has_decode_work {while pending>0 {wait_written(&written_rx,&mut pending)?;}}
                let td=std::time::Instant::now();
                end=decode_batch(p,&mut cache,f0,i,n,batch)?;stage(0,td);
            }
            crate::telemetry::progress_frames(i, n, "frames");
        }
        Ok(())
    })();
    drop(frame_tx);
    let writer_result: Result<(), String> = writer.join().map_err(|_| "encoder writer thread panicked".to_string())?;
    // A closed producer channel is often just the secondary symptom of an
    // encoder failure. Preserve both errors, including the joined writer's
    // stderr (e.g. ENOSPC), for job classification and operator diagnostics.
    if let Err(producer) = loop_result {
        return Err(match writer_result { Err(encoder) => format!("{producer}; {encoder}"), Ok(()) => producer });
    }
    writer_result?;
    // Chunked exports render many picture-only ranges, then mix the soundtrack
    // once at join. Don't decode audio or allocate a movie-length PCM buffer
    // for each picture-only chunk.
    if audio {
        let ta = std::time::Instant::now();
        if let Some(pcm) = crate::audio::mix_for_mux(p, sample_clock::frame_span(f0, f1, p.fps))? {
            crate::color::mux::legacy_audio(path, &pcm, n)?;
        }
        crate::audio::native_pcm::verify_current(p)?;
        stage(8, ta);
    }
    original_vfr::verify_used(p)?;
    crate::ext::flat_exr_aux::verify_crypto_project(p)?;
    Ok(n as f64 / p.fps)
}


thread_local! { static MATTE_DEPTH: std::cell::Cell<u32> = std::cell::Cell::new(0); }
/// Render one clip alone (full transforms/effects) on a transparent canvas: matte sources and difference references.

// Tests use the same generation-bound request as timeline emitters.
#[cfg(test)]
fn silhouette_alpha(p:&Project,id:&str,tt:f64,cache:&Cache)->Option<crate::particles::Plane>{
    silhouette_memo::Request::new(p,cache,std::iter::once(id)).alpha(id,tt)
}
pub fn render_clip_alone(p_in: &Project, id: &str, t: f64, cache: &Cache) -> Option<Frame> {
    render_clip_alone_checked(p_in,id,t,cache).ok()
}
fn render_clip_alone_checked(p_in:&Project,id:&str,t:f64,cache:&Cache)->Result<Frame,String>{
    let resolved_owner; let p: &Project = if p_in.links.is_empty() && p_in.expr_scripts.is_empty() { p_in } else { resolved_owner = crate::ext::expr_interp_v7::resolve_live(p_in); resolved_owner.as_ref() };
    let c=p.tracks.iter().flat_map(|tr|tr.clips.iter()).find(|c|c.id==id).ok_or_else(||format!("layer '{id}' is not in owning scope"))?;
    render_clip_alone_as_checked(p,c,t,cache)
}
/// The track of a clip rendered alone that carries the clips its effects read (render_clip_alone_as); never drawn.
const ALONE_SRC_TRACK: &str = "\u{1}alone_src";
/// render_clip_alone for a clip given by value (e.g. one lengthened past its out point, pushwipe::outgoing_clip).
pub fn render_clip_alone_as(p:&Project,c:&Clip,t:f64,cache:&Cache)->Option<Frame>{
    render_clip_alone_as_checked(p,c,t,cache).ok()
}
fn render_clip_alone_as_checked(p:&Project,c:&Clip,t:f64,cache:&Cache)->Result<Frame,String>{
    if MATTE_DEPTH.with(|d|d.get())>=3{return Err("layer silhouette nesting exceeds exact depth".into())}
    let c=c.clone();
    if t<c.start-1e-9||t>=c.start+c.duration-1e-9{return Ok(Frame::new(p.width as usize,p.height as usize));}
    let mut c = c; if let Some(m) = c.mask.as_mut() { m.matte = None; }
    // the clips its displacement map / set matte read come along on a hidden track, so those effects run here too (the outgoing
    // picture of a push, a matte source); each is read at t held to its own span, as a gradient wipe's luma clip is, so a map laid
    // over the outgoing shot stays on it while a push carries the shot on past its out point
    let mut srcs: Vec<std::sync::Arc<Clip>> = vec![];
    let mut seen = std::collections::HashSet::from([c.id.clone()]);
    let mut pending = vec![&c];
    while let Some(layer) = pending.pop() {
        for e in &layer.effects {
            let hold = crate::layerfx::source_key(&e.kind).and_then(|key|e.strings.get(key));
            let ec = crate::ec_bridge::bound_inputs(e).map(|(_, id)| id);
            for id in crate::layerfx::named_inputs(e).chain(hold.map(String::as_str)).chain(ec) {
                if id.is_empty() || !seen.insert(id.to_owned()) { continue; }
                let Some(original)=p.find_clip(id) else { continue; };
                pending.push(original);
                let mut m=original.clone();
                if hold.is_some_and(|key|key==id) { m.start += t - crate::pushwipe::luma_time(p,&m,t); }
                srcs.push(std::sync::Arc::new(m));
            }
        }
    }
    let mut graded=srcs.clone();
    graded.push(std::sync::Arc::new(c.clone()));
    let sub = Project { surround_mix:None, track_mix: Default::default(), links: vec![], proxies: p.proxies.clone(), grade_scopes: p.grade_scopes.subset(&[crate::model::Track{id:"matte".into(),clips:graded,locked:false,muted:false,solo:false,name:String::new()}]), lights: p.lights.clone(), materials: p.materials.clone(), editorial: crate::ext::verified_op1a_source::isolated_editorial(p), ocio_view_delivery: None, display_finish: None, occluders: p.occluders.clone(), color_pipeline: p.color_pipeline.clone(), linear_blend: p.linear_blend, render_quality: p.render_quality, auto_motion_blur: p.auto_motion_blur, x264_preset: p.x264_preset.clone(), color_tag_sanity: p.color_tag_sanity, frame_blend_conform: p.frame_blend_conform, adaptive_denoise: p.adaptive_denoise, hdr_tonemap: p.hdr_tonemap, hooks: Default::default(), expr_scripts: Default::default(), tracks: std::iter::once(crate::model::Track { id: "matte".into(), clips: vec![std::sync::Arc::new(c)], locked: false, muted: false, solo: false, name: String::new() }).chain((!srcs.is_empty()).then(|| crate::model::Track { id: ALONE_SRC_TRACK.into(), clips: srcs, locked: false, muted: false, solo: false, name: String::new() })).collect(), assets: p.assets.clone(), bins: p.bins.clone(), subclips: p.subclips.clone(), camera: p.camera.clone(), comp3d: p.comp3d.clone(), markers: vec![], name: String::new(), width: p.width, height: p.height, fps: p.fps, next_id: 0, deps: p.deps.clone(), templates: vec![], base_dir: p.base_dir.clone(), master_speech_level: 0.0, master_speech_level_scope_end: 0.0 };
    struct RestoreDepth;
    impl Drop for RestoreDepth { fn drop(&mut self) { MATTE_DEPTH.with(|d| d.set(d.get() - 1)); } }
    MATTE_DEPTH.with(|d| d.set(d.get() + 1)); let _guard = RestoreDepth;
    render_frame_opts(&sub,t,cache,true)
}

/// lens_flare mode 1: the source position (strings.source_clip / source_light, else x/y) and the occluder visibility (strings.occluder, rendered alone
/// at t) are resolved here, where the project is known, and injected as params _src_x/_src_y/_visible on a copy of the effect (no render statics).
/// None when no effect needs it, so every other clip keeps its own effect list untouched.
pub fn resolve_flares(p: &Project, effs: &[crate::model::Effect], t: f64, lt: f64, cache: &Cache) -> Result<Option<Vec<crate::model::Effect>>, String> {
    let need = |e: &crate::model::Effect| e.kind == "lens_flare" && e.params.get("mode").map(|q| q.at(lt)).unwrap_or(0.0) >= 0.5 && ["source_clip", "source_light", "occluder"].iter().any(|k| e.strings.contains_key(*k));
    let vneed = |e: &crate::model::Effect| e.kind == "vignette" && crate::vignette::needs_source(&e.strings);
    if !effs.iter().any(|e| need(e) || vneed(e)) { return Ok(None); }
    let mut out = effs.to_vec();
    for e in out.iter_mut().filter(|e| vneed(&**e)) { let (sx, sy) = crate::vignette::source_px(p, &e.params, &e.strings, t, lt)?;
        e.params.insert("_src_x".into(), crate::keyframe::Prop::new(sx)); e.params.insert("_src_y".into(), crate::keyframe::Prop::new(sy)); }
    for e in out.iter_mut().filter(|e| need(&**e)) {
        let (sx, sy) = crate::flare::source_px(p, &e.params, &e.strings, t, lt)?; let mut vis = 1.0f32;
        if let Some(id) = e.strings.get("occluder") { if !p.tracks.iter().any(|tr| tr.clips.iter().any(|c| &c.id == id)) { return Err(format!("lens_flare: no clip '{id}' for occluder")); }
            if let Some(fr) = render_clip_alone(p, id, t, cache) { let a: Vec<f32> = (0..fr.w * fr.h).map(|i| fr.d[i * 4 + 3]).collect(); vis = crate::flare::flare_visibility(&a, fr.w, fr.h, sx, sy, e.params.get("source_r").map(|q| q.at(lt)).unwrap_or(8.0)); } }
        e.params.insert("_src_x".into(), crate::keyframe::Prop::new(sx)); e.params.insert("_src_y".into(), crate::keyframe::Prop::new(sy)); e.params.insert("_visible".into(), crate::keyframe::Prop::new(vis as f64));
    }
    Ok(Some(out))
}

/// Effects with a per-effect mask (strings.mask_layer = id of a layer in the clip's mask stack) only apply where that layer covers.
/// A keyer with strings.ref_clip / aux_path (clean plate) or garbage_mask / core_mask (mask layer ids, mode none) also runs per effect.
fn keyer_aux_fx(e: &crate::model::Effect) -> bool { e.kind == "keyer" && ["ref_clip", "aux_path", "garbage_mask", "core_mask"].iter().any(|k| e.strings.contains_key(*k)) }
fn keyer_aux(p: &Project, c: &Clip, e: &crate::model::Effect, before: &Frame, lt: f64, t: f64, cache: &Cache, ctx: &crate::masks::Ctx) -> Result<crate::keying::KeyerAuxOwned, String> {
    let clean_plate = if let Some(id) = e.strings.get("ref_clip") { Some(render_clip_alone(p, id, t, cache).ok_or_else(|| format!("keyer: strings.ref_clip '{id}' is not a clip (or could not be rendered)"))?) }
        else if let Some(path) = e.strings.get("aux_path") { Some(crate::pixels::read(&crate::deps::resolve_str(path)).map_err(|err| format!("keyer: strings.aux_path '{path}' unreadable: {err}"))?) } else { None };
    let layer = |key: &str, id: Option<&String>| -> Result<Option<Vec<f32>>, String> { let Some(id) = id else { return Ok(None) };
        let l = c.mask.as_ref().and_then(|m| m.layers.iter().find(|l| &l.id == id)).ok_or_else(|| format!("keyer: strings.{key} '{id}' is not a mask layer of clip {}", c.id))?;
        Ok(Some(crate::masks::layer_coverage(l, before, lt, ctx))) };
    Ok(crate::keying::KeyerAuxOwned { clean_plate, garbage: layer("garbage_mask", e.strings.get("garbage_mask"))?, core: layer("core_mask", e.strings.get("core_mask"))? })
}
/// Where clip `c` lands on the canvas at `lt` (its composed x/y/scale/rotation, its motion path and the move, zoom or turn of
/// its own transition in, e.g. a push or slide), for effects that read another clip in screen space (layerfx.rs Displacement Map).
fn layer_place(p: &Project, c: &Clip, lt: f64, w: usize, h: usize) -> crate::layerfx::Place {
    let (mx, my, ma) = match &c.motion_path { Some(mp) => { let (x, y, a) = crate::motion::sample(mp, prop(c, "path", lt), w, h); (x, y, if mp.auto_orient { a + mp.orient_offset } else { 0.0 }) } None => (0.0, 0.0, 0.0) };
    let mut pl = crate::layerfx::Place { scale: xprop(p, c, "scale", lt), rot_deg: xprop(p, c, "rotation", lt) + ma, dx: xprop(p, c, "x", lt) + mx, dy: xprop(p, c, "y", lt) + my };
    if let Some(tr) = c.transition_in.as_ref().filter(|tr| lt < tr.duration) { let tp = crate::transitions::plan(tr, lt, w, h); pl.dx += tp.dx; pl.dy += tp.dy; pl.scale *= tp.scale; pl.rot_deg += tp.rot; } // as the draw composes it
    // the outgoing picture of a push is moved out after it is drawn alone (pushwipe::outgoing puts that move on its copy)
    if let Some(q) = c.props.get(crate::pushwipe::OUT_DX) { pl.dx += q.base; } if let Some(q) = c.props.get(crate::pushwipe::OUT_DY) { pl.dy += q.base; }
    pl
}
fn apply_effects_masked(p: &Project, c: &Clip, f: &mut Frame, lt: f64, seed: u64, t: f64, cache: &Cache, exact_source: bool) -> Result<(), String> {
    crate::ec_bridge::with_host_source(p, c, t, cache, exact_source, || {
        apply_effect_stack(p, c, &c.effects, f, lt, seed, t, cache)?;
        if let Some(g)=&c.grade_graph{g.apply(f,lt,seed,p.fps)?;}
        p.grade_scopes.apply_clip(p,&c.id,f,lt,seed)?;
        Ok(())
    })
}
// thread-local-ok: active same-thread call path only; the RAII scope is unwound on every exit.
thread_local! { static EC_LAYER_PATH: std::cell::RefCell<Vec<(String, crate::ec_bridge::LayerStage, u64)>> = const { std::cell::RefCell::new(Vec::new()) }; }

/// EC layer inputs are in *layer space*. Rendering a clip on a clear timeline here would
/// incorrectly bake in placement, opacity, track mattes and (in v10) return premultiplied
/// RGB to a caller that premultiplies it again. All three stages return straight float.
pub(crate) fn render_ec_layer_sample(p: &Project, c: &Clip, t: f64, stage: crate::ec_bridge::LayerStage, cache: &Cache) -> Result<Frame, String> {
    use crate::ec_bridge::LayerStage;
    crate::guard::check();
    if !t.is_finite() { return Err("non-finite layer sample time".into()); }
    if t < c.start || t >= c.start + c.duration {
        return Ok(Frame::new(p.width as usize, p.height as usize));
    }
    if matches!(c.source, Source::Adjustment) {
        return Err("adjustment layers do not have independent layer pixels; precompose the backdrop first".into());
    }
    let key = (c.id.clone(), stage, t.to_bits());
    EC_LAYER_PATH.with(|path| {
        let mut path = path.borrow_mut();
        if path.len() >= 8 || path.contains(&key) { return Err("recursive layer dependency or layer read depth exceeds 8"); }
        path.push(key); Ok(())
    })?;
    struct Scope(Option<std::rc::Rc<Frame>>, Option<std::rc::Rc<crate::lighting::Scene>>);
    impl Drop for Scope {
        fn drop(&mut self) {
            EC_LAYER_PATH.with(|p| { p.borrow_mut().pop(); });
            BACKDROP.with(|b| *b.borrow_mut() = self.0.take());
            crate::lighting::set_scene(self.1.take());
        }
    }
    let _scope = Scope(BACKDROP.with(|b| b.borrow_mut().take()), crate::lighting::scene());
    crate::lighting::set_scene(None);
    let mut lt = t - c.start;
    if c.posterize_fps > 0.0 { lt = ((lt * c.posterize_fps + 1e-6).floor() / c.posterize_fps).max(0.0); }
    let mut f = render_effect_prefix(p, c, lt, 0, cache)?;
    // The donor can itself have native driven effects or a difference-mask reference.
    // Their checkout path uses a project cache, not the EC sparse source callback.
    // Admit exact auxiliary windows on the sampled composition clock, never reuse
    // neighbouring frames clamped to the parent render's current-time cache.
    let effects = if stage == LayerStage::EffectsMasks { c.effects.as_slice() } else { &[] };
    let mask = if stage == LayerStage::Source { None } else { c.mask.as_ref() };
    let scoped = if temporal_needs_scoped_cache(p, effects, mask) {
        Some(temporal_scoped_cache(p, t, cache)?)
    } else { None };
    let cache = scoped.as_ref().unwrap_or(cache);
    if stage == LayerStage::EffectsMasks {
        if c.effects.iter().any(|e| crate::effects2::needs_backdrop(&e.kind) || crate::effects2::is_post(&e.kind)) {
            return Err("this layer stack needs the composition backdrop; precompose it before binding Effects & Masks".into());
        }
        if c.effects.iter().any(|e| e.kind == "relight") {
            crate::lighting::set_scene(Some(std::rc::Rc::new(crate::lighting::build_scene(&p.lights, &p.materials, t))));
        }
        let resolved;
        let target = match resolve_flares(p, &c.effects, t, lt, cache)? {
            Some(effects) => { resolved = Clip { effects, ..c.clone() }; &resolved }
            None => c
        };
        apply_effects_masked(p, target, &mut f, lt, (t * p.fps).round() as u64, t, cache, true)?;
    }
    if stage != LayerStage::Source {
        if let Some(m) = &c.mask {
            apply_mask(&mut f, m, lt);
            if !m.layers.is_empty() {
                let missing = std::cell::RefCell::new(None);
                let refs = |id: &str| {
                    let px = render_clip_alone(p, id, t, cache);
                    if px.is_none() { *missing.borrow_mut() = Some(format!("cannot render mask reference '{id}'")); }
                    px
                };
                crate::masks::apply_stack(&mut f, &m.layers, lt, &crate::masks::Ctx { refs: &refs, fps: p.fps });
                if let Some(err) = missing.into_inner() { return Err(err); }
            }
        }
    }
    if !f.d.iter().all(|v| v.is_finite()) { return Err("sample contains non-finite pixels (source, color transform or effect failed)".into()); }
    Ok(f)
}
/// Sample the same prefix of the real layer effect stack at another layer time. Per-effect
/// masks and driven inputs are respected; clip-level masks and grading follow the stack at
/// composition time, as in the main renderer. Do not grade or render later effects twice.
pub(crate) fn render_effect_prefix(p: &Project, c: &Clip, lt: f64, count: usize, cache: &Cache) -> Result<Frame, String> {
    let t = c.start + lt;
    let seed = (t * p.fps).round() as u64;
    let effs = &c.effects[..count.min(c.effects.len())];
    let scoped=if temporal_needs_scoped_cache(p,effs,None) {
        Some(temporal_scoped_cache(p,t,cache)?)
    } else {None};
    let cache=scoped.as_ref().unwrap_or(cache);
    if effs.is_empty() {return temporal_source_frame(p,c,lt,cache)}
    // Resolve only the requested prefix, at its sampled time. Put resolved
    // parameters on their owning clip so nested EC instance identity survives.
    let resolved;
    let target=if let Some(effects)=resolve_flares(p,effs,t,lt,cache)? {
        resolved=Clip{effects,..c.clone()}; &resolved
    } else {c};
    crate::ec_bridge::with_host(p, target, t, cache, || {
        let mut f = temporal_source_frame(p, c, lt, cache)?;
        crate::ec_bridge::with_exact_host_source(||apply_effect_stack(p, target, &target.effects[..effs.len()], &mut f, lt, seed, t, cache))?;
        Ok(f)
    })
}
fn apply_effect_stack(p: &Project, c: &Clip, effs: &[crate::model::Effect], f: &mut Frame, lt: f64, seed: u64, t: f64, cache: &Cache) -> Result<(), String> {
    let special = |e: &crate::model::Effect| e.strings.contains_key("mask_layer") || keyer_aux_fx(e) || crate::layerfx::driven(e) || e.kind == "set_channels" || e.kind=="st_map";
    if !effs.iter().any(special) { return apply_effects_local(effs, f, lt, seed); }
    let mut i = 0;
    while i < effs.len() {
        let e = &effs[i];
        if e.kind=="st_map" {
            crate::ext::st_map::apply_project(p,&e.params,&e.strings,f)?;
            i+=1;
            continue;
        }
        if special(e) {
            let before = Frame { w: f.w, h: f.h, d: f.d.clone() };
            let refs = |id: &str| render_clip_alone(p, id, t, cache); let ctx = crate::masks::Ctx { refs: &refs, fps: p.fps };
            if keyer_aux_fx(e) { if e.strings.contains_key("ocio_domain") || e.strings.contains_key("wrapper_working_gamut") { return Err("keyer: a clean plate or garbage/core matte cannot be combined with a colour-domain wrapper (ocio_domain / wrapper_working_gamut)".into()); }
                // the keyer's per-pixel inputs go straight to keying::apply_keyer (effects::apply carries params and strings only)
                let aux = keyer_aux(p, c, e, &before, lt, t, cache, &ctx)?; crate::keying::apply_keyer(&e.params, f, lt, &aux.view())?; }
            else if crate::layerfx::named_inputs(e).next().is_some() {
                crate::vfx_graph::apply_timeline(e,f,lt,seed,refs)?;
            }
            else if e.kind == "vfx_graph" && crate::layerfx::driven(e) {
                let id = e.strings.get("mask_clip_id").ok_or("missing graph mask_clip_id")?;
                let src = render_clip_alone(p, id, t, cache).ok_or_else(|| format!("cannot render graph mask clip '{id}'"))?;
                crate::vfx_graph::try_apply_driven(e, f, &src, lt, seed)?;
            }
            else if e.kind == "set_channels" { // may run with no ref_clip at all (pure this/on/off sources): layerfx::set_channels tolerates an empty reference frame
                let src = e.strings.get("ref_clip").and_then(|id| render_clip_alone(p, id, t, cache)).unwrap_or_else(|| Frame::new(0, 0));
                crate::layerfx::apply(e, f, &src, lt, None, seed);
            }
            else if let Some(k) = crate::layerfx::source_key(&e.kind).filter(|_| crate::layerfx::driven(e)) { if let Some(src) = e.strings.get(k).and_then(|id| render_clip_alone(p, id, t, cache)) { let place = (e.kind == "displacement_map").then(|| layer_place(p, c, lt, f.w, f.h)); crate::layerfx::apply(e, f, &src, lt, place, seed); } } // displacement_map / set_matte: the driving clip rendered alone; the map is read where the clip lands (layer_place)
            else { apply_effects_local(std::slice::from_ref(e), f, lt, seed)?; }
            if let Some(l) = e.strings.get("mask_layer").and_then(|mid| c.mask.as_ref().and_then(|m| m.layers.iter().find(|l| &l.id == mid))) {
                let cov = crate::masks::layer_coverage(l, &before, lt, &ctx);
                for k in 0..f.w * f.h { let a = cov[k]; if a < 1.0 {
                    if p.v10() { composite::mix(&mut f.d[k*4..k*4+4], &before.d[k*4..k*4+4], a, !p.color_pipeline.enabled); }
                    else { for j in 0..4 { f.d[k * 4 + j] = before.d[k * 4 + j] * (1.0 - a) + f.d[k * 4 + j] * a; } }
                } }
            }
            i += 1;
        } else { let j = (i..effs.len()).find(|&j| special(&effs[j])).unwrap_or(effs.len()); apply_effects_local(&effs[i..j], f, lt, seed)?; i = j; }
    }
    Ok(())
}

fn apply_mask(f: &mut Frame, m: &Mask, t: f64) {
    if m.shape == "stack" { return; }
    let g = |k: &str, d: f64| m.props.get(k).map(|p| p.at(t)).unwrap_or(d) as f32;
    let (cx, cy, mw, mh, feather, rot) = (g("cx",0.5), g("cy",0.5), g("w",0.5), g("h",0.5), g("feather",0.02).max(0.0005), g("rotation",0.0).to_radians());
    let (w, h) = (f.w as f32, f.h as f32); let (s, c) = (rot.sin(), rot.cos());
    for y in 0..f.h { for x in 0..f.w {
        let (nx, ny) = (x as f32 / w - cx, y as f32 / h - cy);
        let (ux, uy) = ((nx*c + ny*s) * (w / h), (-nx*s + ny*c));
        let (ux, uy) = (ux / (w / h), uy);
        let d = match m.shape.as_str() {
            "ellipse" => { let e = ((ux/(mw/2.0)).powi(2) + (uy/(mh/2.0)).powi(2)).sqrt(); (1.0 - e) * (mw.min(mh)/2.0) }
            "linear" => -ux,
            _ => (mw/2.0 - ux.abs()).min(mh/2.0 - uy.abs()),
        };
        let mut a = (d / feather + 0.5).clamp(0.0, 1.0); if m.invert { a = 1.0 - a; }
        f.d[(y*f.w+x)*4+3] *= a;
    }}
}

/// Perspective warp of the whole frame by moving its 4 corners (TL,TR,BR,BL) by pixel offsets.
fn corner_pin(src: &Frame, off: &[[f64; 2]; 4]) -> Frame {
    let (w, h) = (src.w as f64, src.h as f64);
    let from = [[0.0, 0.0], [w, 0.0], [w, h], [0.0, h]]; let to: Vec<[f64; 2]> = (0..4).map(|i| [from[i][0] + off[i][0], from[i][1] + off[i][1]]).collect();
    // homography mapping `to` (dest) -> `from` (source): solve 8x8
    let mut a = [[0f64; 9]; 8];
    for i in 0..4 { let (x, y) = (to[i][0], to[i][1]); let (u, v) = (from[i][0], from[i][1]);
        a[i*2] = [x, y, 1.0, 0.0, 0.0, 0.0, -u * x, -u * y, u]; a[i*2+1] = [0.0, 0.0, 0.0, x, y, 1.0, -v * x, -v * y, v]; }
    for c in 0..8 { let mut m = c; for r in c + 1..8 { if a[r][c].abs() > a[m][c].abs() { m = r; } } a.swap(c, m); let d = a[c][c]; if d.abs() < 1e-12 { return Frame { w: src.w, h: src.h, d: src.d.clone() }; }
        for k in c..9 { a[c][k] /= d; } for r in 0..8 { if r != c { let f = a[r][c]; for k in c..9 { a[r][k] -= f * a[c][k]; } } } }
    let hm: Vec<f64> = (0..8).map(|i| a[i][8]).collect();
    let mut o = Frame::new(src.w, src.h);
    for y in 0..src.h { for x in 0..src.w { let (xf, yf) = (x as f64 + 0.5, y as f64 + 0.5); let dnm = hm[6] * xf + hm[7] * yf + 1.0; let sx = (hm[0] * xf + hm[1] * yf + hm[2]) / dnm; let sy = (hm[3] * xf + hm[4] * yf + hm[5]) / dnm;
        if sx < 0.0 || sy < 0.0 || sx > w - 1.0 || sy > h - 1.0 { continue; } let (x0, y0) = (sx.floor() as usize, sy.floor() as usize); let (x1, y1) = ((x0 + 1).min(src.w - 1), (y0 + 1).min(src.h - 1)); let (fx, fy) = ((sx - x0 as f64) as f32, (sy - y0 as f64) as f32);
        for j in 0..4 { let p00 = src.d[(y0 * src.w + x0) * 4 + j]; let p10 = src.d[(y0 * src.w + x1) * 4 + j]; let p01 = src.d[(y1 * src.w + x0) * 4 + j]; let p11 = src.d[(y1 * src.w + x1) * 4 + j]; o.d[(y * src.w + x) * 4 + j] = (p00 * (1.0 - fx) + p10 * fx) * (1.0 - fy) + (p01 * (1.0 - fx) + p11 * fx) * fy; } } }
    o
}

/// Dynamic text tokens, resolved per frame at render time: `{tc:S}` timecode HH:MM:SS:FF offset by S seconds,
/// `{bar:BPM:S}` musical position "BAR bb.b.s" at BPM offset by S seconds, `{t:S}` seconds with 2 decimals, `{pct:A:B}` percent 0..100 from timeline time A to B,
/// `{num:DEC:GROUPING:EASE:t0=v0,t1=v1,...[:deva]}` a live number eased between keyed values (times in the containing composition's clock; see numfmt.rs),
/// `{tcd:S}` real SMPTE drop-frame timecode (29.97/59.94 only; falls back to a dashed placeholder at any other fps rather than a wrong label) via timecode::label.
/// The text a text clip shows at clip-local time `lt`: the latest source-text keyframe at or before it, else its own text.
pub fn text_at<'a>(c: &'a Clip, own: &'a str, lt: f64) -> &'a str {
    c.text_fx.as_ref().and_then(|fx| fx.text_keys.iter().filter(|k| k.t <= lt + 1e-9).max_by(|a, b| a.t.partial_cmp(&b.t).unwrap_or(std::cmp::Ordering::Equal))).map_or(own, |k| k.text.as_str())
}
pub fn dyn_text(text: &str, gt: f64, fps: f64) -> String {
    if !text.contains('{') { return text.to_string(); }
    let mut out = String::new(); let mut rest = text;
    while let Some(i) = rest.find('{') {
        out.push_str(&rest[..i]); let tail = &rest[i + 1..];
        if let Some(j) = tail.find('}') {
            let parts: Vec<&str> = tail[..j].split(':').collect(); let f = |k: usize| parts.get(k).and_then(|s| s.parse::<f64>().ok()).unwrap_or(0.0);
            match parts[0] {
                "tc" => { let g = gt + f(1); out.push_str(&format!("{:02}:{:02}:{:02}:{:02}", (g / 3600.0) as u32, ((g / 60.0) as u32) % 60, (g as u32) % 60, (g.fract() * fps) as u32)); }
                "bar" => { let g = gt + f(2); let bars = g / (60.0 / f(1).max(1.0)); out.push_str(&format!("{:02}.{}.{}", (bars / 4.0) as u32 + 1, (bars as u32) % 4 + 1, (bars.fract() * 4.0) as u32 + 1)); }
                "t" => out.push_str(&format!("{:.2}", gt + f(1))),
                "pct" => { let (a, b) = (f(1), f(2)); out.push_str(&format!("{}", (((gt - a) / (b - a).max(1e-6)).clamp(0.0, 1.0) * 100.0).round() as u32)); }
                "tcd" => { let g = (gt + f(1)).max(0.0); out.push_str(&crate::timecode::label(g, fps, true).unwrap_or_else(|_| "--:--:--;--".into())); }
                "num" if crate::numfmt::resolve(&tail[..j], gt).is_some() => out.push_str(&crate::numfmt::resolve(&tail[..j], gt).unwrap()),
                _ => { out.push('{'); out.push_str(&tail[..=j]); rest = &tail[j + 1..]; continue; }
            }
            rest = &tail[j + 1..];
        } else { out.push('{'); rest = tail; }
    }
    out.push_str(rest); out
}

/// Local (spatially invariant) effects run on the layer's alpha bounding box plus a margin instead of the full canvas.
/// Big win for small shapes with glow/blur/shadow (echo ghosts, particles, UI plates).
fn apply_effects_local(effs: &[crate::model::Effect], f: &mut Frame, lt: f64, seed: u64) -> Result<(), String> {
    const LOCAL: [&str; 7] = ["blur", "outer_glow", "drop_shadow", "glow", "choker", "feather_alpha", "outline"];
    if effs.is_empty() { return Ok(()); }
    let (w, h) = (f.w, f.h);
    let mut bb: Option<(usize, usize, usize, usize)> = None; // x0,y0,x1,y1
    let mut need = effs.iter().any(|e| LOCAL.contains(&e.kind.as_str()));
    if need { let (mut x0, mut y0, mut x1, mut y1) = (w, h, 0usize, 0usize); for y in 0..h { let row = &f.d[y * w * 4..(y + 1) * w * 4]; let mut first = None; let mut last = 0; for x in 0..w { if row[x * 4 + 3] > 0.0 { if first.is_none() { first = Some(x); } last = x; } } if let Some(fx) = first { x0 = x0.min(fx); x1 = x1.max(last); y0 = y0.min(y); y1 = y1.max(y); } }
        if x1 < x0 { need = false; } else { bb = Some((x0, y0, x1, y1)); } }
    let mut i = 0;
    while i < effs.len() {
        let e = &effs[i];
        if need && LOCAL.contains(&e.kind.as_str()) {
            // run the whole consecutive run of local effects on one crop
            let mut j = i; let mut mg = 0.0f64; while j < effs.len() && LOCAL.contains(&effs[j].kind.as_str()) { let rad = effs[j].params.get("radius").map(|p| p.at(lt)).unwrap_or(16.0).abs(); mg += if effs[j].kind == "glow" && crate::glow::mode(&effs[j].params, lt) { crate::glow::support_of(&effs[j].params, lt) as f64 + 12.0 } else { rad * 3.0 + 12.0 }; j += 1; }
            let (x0, y0, x1, y1) = bb.unwrap(); let m = mg.ceil() as usize;
            let (cx0, cy0, cx1, cy1) = (x0.saturating_sub(m), y0.saturating_sub(m), (x1 + m).min(w - 1), (y1 + m).min(h - 1)); let (cw, ch) = (cx1 - cx0 + 1, cy1 - cy0 + 1);
            let mut cf = Frame::new(cw, ch); for y in 0..ch { cf.d[y * cw * 4..(y + 1) * cw * 4].copy_from_slice(&f.d[((y + cy0) * w + cx0) * 4..((y + cy0) * w + cx0 + cw) * 4]); }
            for e2 in &effs[i..j] { effects::apply(&e2.kind, &e2.params, &e2.strings, &mut cf, lt, seed)?; }
            for y in 0..ch { f.d[((y + cy0) * w + cx0) * 4..((y + cy0) * w + cx0 + cw) * 4].copy_from_slice(&cf.d[y * cw * 4..(y + 1) * cw * 4]); }
            i = j; continue;
        }
        effects::apply(&e.kind, &e.params, &e.strings, f, lt, seed)?; i += 1;
    }
    Ok(())
}

thread_local! { static PROF: std::cell::RefCell<std::collections::BTreeMap<&'static str, f64>> = Default::default(); }
fn prof_on() -> (bool, bool) { static ON: std::sync::OnceLock<(bool, bool)> = std::sync::OnceLock::new(); *ON.get_or_init(|| (std::env::var("KIMO_PROF").is_ok(), std::env::var("KIMO_STAGES").is_ok())) }
/// KIMO_STAGES: compositor step totals across every worker thread, printed with the export stage report.
static PROF_ALL: std::sync::Mutex<std::collections::BTreeMap<&'static str, (f64, u64)>> = std::sync::Mutex::new(std::collections::BTreeMap::new());
fn prof(k: &'static str, t: std::time::Instant) { let (local, all) = prof_on(); if local { PROF.with(|p| *p.borrow_mut().entry(k).or_insert(0.0) += t.elapsed().as_secs_f64()); } if all { if let Ok(mut m) = PROF_ALL.lock() { let e = m.entry(k).or_insert((0.0, 0)); e.0 += t.elapsed().as_secs_f64(); e.1 += 1; } } }
pub fn prof_dump() { PROF.with(|p| { let mut p = p.borrow_mut(); if !p.is_empty() { eprintln!("PROF {:?}", *p); p.clear(); } }); }

/// Inspect a mask: renders the clip's source (after effects, before its own mask) and shows the coverage of one layer or the whole stack.
pub fn render_mask_png(p: &Project, clip_id: &str, mask_id: Option<&str>, t: f64, view: &str, path: &str, cache: &mut Cache) -> Result<(), String> {
    prepare_at(p, cache, Some(t))?;
    let c = p.tracks.iter().flat_map(|tr| tr.clips.iter()).find(|c| c.id == clip_id).ok_or("no such clip")?; let lt = t - c.start; let seed = (t * p.fps).round() as u64;
    let (w, h) = (p.width as usize, p.height as usize);
    let (mut f,_) = source_frame_h_checked(p,c,lt,cache)?; apply_effects_masked(p, c, &mut f, lt, seed, t, cache, false)?;
    if let Some(m) = &c.mask { let mut tmp = Frame { w, h, d: f.d.clone() }; apply_mask(&mut tmp, m, lt); if m.shape != "stack" { for i in 0..w * h { f.d[i * 4 + 3] = tmp.d[i * 4 + 3]; } } }
    let cache_ref: &Cache = cache; let refs = |id: &str| render_clip_alone(p, id, t, cache_ref); let ctx = crate::masks::Ctx { refs: &refs, fps: p.fps };
    let layers = c.mask.as_ref().map(|m| m.layers.clone()).unwrap_or_default();
    let cov: Vec<f32> = match mask_id { Some(id) => { let l = layers.iter().find(|l| l.id == id).ok_or("no such mask")?; crate::masks::layer_coverage(l, &f, lt, &ctx) } None => crate::masks::stack_coverage(&layers, &f, lt, &ctx).unwrap_or_else(|| vec![1.0; w * h]) };
    let mut o = Frame::new(w, h);
    for i in 0..w * h { let k = cov[i]; match view {
        "overlay" => { let g = 0.35 + 0.0; for j in 0..3 { o.d[i * 4 + j] = f.d[i * 4 + j] * (1.0 - k * g) + if j == 0 { 1.0 } else { 0.0 } * k * g; } }
        "cutout" => { for j in 0..3 { o.d[i * 4 + j] = f.d[i * 4 + j]; } } // straight colour; alpha carries the matte so the PNG is a real transparent cutout
        _ => { for j in 0..3 { o.d[i * 4 + j] = k; } } } o.d[i * 4 + 3] = if view == "cutout" { k * f.d[i * 4 + 3] } else { 1.0 }; }
    write_image(&o,path)
}

/// Write a colour-wheel visualisation of the optical flow between a media clip's frame at `t` and the next one.
pub fn render_flow_png(p: &Project, clip_id: &str, t: f64, path: &str, cache: &mut Cache) -> Result<f64, String> { render_flow_field(p, clip_id, t, path, cache).map(|r| r.0) }
/// render_flow_png that also hands back the flow field it drew: (seconds, u, v, field width, field height); v6 render_flow stats.
pub fn render_flow_field(p: &Project, clip_id: &str, t: f64, path: &str, cache: &mut Cache) -> Result<(f64, Vec<f32>, Vec<f32>, usize, usize), String> {
    let c = p.tracks.iter().flat_map(|tr| tr.clips.iter()).find(|c| c.id == clip_id).ok_or("no such clip")?; let (w, h) = (p.width as usize, p.height as usize);
    if !t.is_finite()||t<c.start||t>=c.start+c.duration{return Err("flow time must be within clip".into())}
    let lt0=t-c.start;let last=media_total(c,p.fps).saturating_sub(1);let fidx=|lt:f64|->usize{let d=c.display_time_at_fps(lt.max(0.),p.fps);media_index(c,d,p.fps).min(last)};
    let(i0,mut i1)=(fidx(lt0),fidx(lt0+1./p.fps));let mut lt1=lt0+1./p.fps;let mut swapped=false;
    if i1==i0{lt1=lt0-1./p.fps;i1=fidx(lt1);swapped=i1!=i0;}
    if i1==i0{return Err("no motion between displayed frames here (freeze or window end)".into())}
    prepare_range(p,cache,t.min(c.start+lt1),t.max(c.start+lt1))?;
    let fr=cache.frames_of(&c.id).ok_or("not a media clip")?;
    let(a,b)=flow_pair(fr,if swapped{i1}else{i0},if swapped{i0}else{i1},w,h)?;
    let t0=std::time::Instant::now();let(u,v,fw,fh)=crate::flow::flow(&a,&b,5);let secs=t0.elapsed().as_secs_f64();
    let mm = u.iter().zip(&v).map(|(a, b)| (a * a + b * b).sqrt()).fold(0.0f32, f32::max).max(1.0); let viz = crate::flow::flow_viz(&u, &v, fw, fh, mm * 0.8);
    write_image(&viz,path)?;Ok((secs,u,v,fw,fh))
}

fn flow_pair(fr:&Frames,a:usize,b:usize,w:usize,h:usize)->Result<(Frame,Frame),String>{
 if !fr.covers(a.min(b),a.max(b)){return Err("active flow frame pair exceeds cache coverage".into())}
 let n=w.checked_mul(h).and_then(|n|n.checked_mul(4)).ok_or("flow dimensions overflow")?;if fr.fs!=n{return Err("flow cache shape mismatch".into())}
 crate::guard::reserve(n.checked_mul(8).ok_or("flow pair allocation overflow")?);
 let mk=|i:usize|->Result<Frame,String>{let d=if let Some(v)=fr.get_float(i){v.to_vec()}else{fr.get(i).ok_or("no flow frame")?.iter().map(|v|*v as f32/255.).collect()};Ok(Frame{w,h,d})};Ok((mk(a)?,mk(b)?))
}
#[cfg(test)]mod flow_pair_tests{use super::*;
#[test]fn flow_pair_keeps_float_and_rejects_clamped_video(){let d=vec![-0.25,4.,0.18,0.5,1.,2.,3.,1.];let f=Frames{still:false,working_linear:true,quantized:Default::default(),linear_buf:Some(d.clone()),buf:vec![],fs:4,first:10};let(a,b)=flow_pair(&f,10,11,1,1).unwrap();assert_eq!(a.d,&d[..4]);assert_eq!(b.d,&d[4..]);assert!(f.quantized.get().is_none());assert!(flow_pair(&f,10,12,1,1).is_err());}
}

#[cfg(test)]mod decode_lifecycle_test{use super::*;
#[test]fn decoder_reaped_on_unwind(){let mut id=0;let r=std::panic::catch_unwind(std::panic::AssertUnwindSafe(||{let child=crate::color::process::test_child::command("sleep").spawn().unwrap();id=child.id();let _decoder=DecodeProcess(child);panic!("test cancelled decode");}));assert!(r.is_err());crate::color::process::test_child::assert_reaped(id);}
}
// The tests below read process-global state (KIMO_ENCODER, hw.rs probe overrides, KIMO_HWACCEL),
// so they serialize on one mutex: a parallel golden never observes another test's flip mid-assert.
#[cfg(test)]
pub(crate) static ENCODER_STATE: std::sync::Mutex<()> = std::sync::Mutex::new(());
#[cfg(test)]
pub(crate) fn encoder_state() -> std::sync::MutexGuard<'static, ()> {
    ENCODER_STATE.lock().unwrap_or_else(|e| e.into_inner())
}
#[cfg(test)]mod legacy_encoder_tests{use super::*;
#[test]fn current_projects_encode_slow_with_dark_aq_and_faststart(){let _g=encoder_state();let mut p=Project::fresh();p.width=320;p.height=180;p.fps=25.;let a:Vec<String>=legacy_encoder_command(&p,"proof.mp4",18).unwrap().get_args().map(|v|v.to_string_lossy().into_owned()).collect();
 if a.iter().any(|x|x=="h264_nvenc"){return}
 assert!(a.windows(2).any(|w|w==["-preset","slow"]),"{a:?}");assert!(a.windows(2).any(|w|w==["-x264-params","aq-mode=3"]),"{a:?}");assert!(a.windows(2).any(|w|w==["-movflags","+faststart"]),"{a:?}");assert_eq!(a.last().unwrap(),"proof.mp4");
 let b:Vec<String>=legacy_encoder_command_opts(&p,"proof.mkv",18,true).unwrap().get_args().map(|v|v.to_string_lossy().into_owned()).collect();assert!(b.windows(2).any(|w|w==["-x264-params","aq-mode=3:rc-lookahead=10:ref=2:bframes=2:sync-lookahead=0"]),"one merged -x264-params: {b:?}");assert!(!b.iter().any(|x|x=="-movflags"),"faststart only for mp4/mov: {b:?}");
 p.x264_preset=Some("veryfast".into());let c:Vec<String>=legacy_encoder_command(&p,"proof.mp4",18).unwrap().get_args().map(|v|v.to_string_lossy().into_owned()).collect();assert!(c.windows(2).any(|w|w==["-preset","veryfast"]),"an explicit preset wins: {c:?}");}
#[test]fn ordinary_video_argv_declares_matching_conversion_and_tags(){let _g=encoder_state();for(w,h)in[(320,180),(1280,720)]{let mut p=Project::default();p.width=w;p.height=h;p.fps=25.;let cmd=legacy_encoder_command(&p,"proof.mp4",23).unwrap();let logged:Vec<_>=cmd.get_args().map(|v|v.to_string_lossy().to_string()).collect();assert_eq!(logged,vec!["-v","error","-y","-f","rawvideo","-pix_fmt","rgba","-s",&format!("{w}x{h}"),"-r","25","-i","-","-c:v","libx264","-vf","scale=out_color_matrix=bt709:out_range=tv,setparams=range=limited:color_primaries=bt709:color_trc=bt709:colorspace=bt709","-pix_fmt","yuv420p","-color_range","tv","-color_primaries","bt709","-color_trc","bt709","-colorspace","bt709","-crf","23","proof.mp4"]);}}
#[test]fn x264_preset_appears_in_argv_when_set(){let _g=encoder_state();let mut p=Project::default();p.width=320;p.height=180;p.fps=25.;p.x264_preset=Some("slow".into());let cmd=legacy_encoder_command(&p,"proof.mp4",23).unwrap();let args:Vec<_>=cmd.get_args().map(|v|v.to_string_lossy().to_string()).collect();assert!(args.windows(2).any(|w|w==["-preset","slow"]),"expected -preset slow: {args:?}");}
#[test]fn x264_preset_none_is_byte_identical_to_before(){let _g=encoder_state();let mut p=Project::default();p.width=320;p.height=180;p.fps=25.;let cmd=legacy_encoder_command(&p,"proof.mp4",23).unwrap();let args:Vec<_>=cmd.get_args().map(|v|v.to_string_lossy().to_string()).collect();assert!(!args.iter().any(|a|a=="-preset"));assert_eq!(args,vec!["-v","error","-y","-f","rawvideo","-pix_fmt","rgba","-s","320x180","-r","25","-i","-","-c:v","libx264","-vf","scale=out_color_matrix=bt709:out_range=tv,setparams=range=limited:color_primaries=bt709:color_trc=bt709:colorspace=bt709","-pix_fmt","yuv420p","-color_range","tv","-color_primaries","bt709","-color_trc","bt709","-colorspace","bt709","-crf","23","proof.mp4"]);}
#[test]fn ordinary_video_rejects_untaggable_output_before_spawn(){let _g=encoder_state();let mut p=Project::default();p.color_pipeline.enabled=true;for g in 1..=7{p.color_pipeline.output_gamut=g;assert!(legacy_encoder_command(&p,"unused.mp4",18).is_err())}p.color_pipeline.output_gamut=0;for t in[2,3,4,5,6,7]{p.color_pipeline.output_transfer=t;assert!(legacy_encoder_command(&p,"unused.mp4",18).is_err())}for(t,name)in[(0,"linear"),(1,"iec61966-2-1"),(8,"bt709")]{p.color_pipeline.output_transfer=t;let cmd=legacy_encoder_command(&p,"unused.mp4",18).unwrap();let args:Vec<_>=cmd.get_args().map(|v|v.to_string_lossy().to_string()).collect();assert!(args.windows(2).any(|v|v==["-color_trc",name]));}}
// KIMO_ENCODER drives only the encoder block; one sequential test (env vars are process-global, so
// parallel cases would race) covers unset/nvenc-available/nvenc-unavailable/explicit-x264. The
// historical argv asserts use the hardware override so the result never depends on this machine.
#[test]fn kimo_encoder_switches_only_the_encoder_block(){let _g=encoder_state();fn args(p:&Project)->Vec<String>{legacy_encoder_command(p,"proof.mp4",23).unwrap().get_args().map(|v|v.to_string_lossy().to_string()).collect()}
    let historical=vec!["-v","error","-y","-f","rawvideo","-pix_fmt","rgba","-s","320x180","-r","25","-i","-","-c:v","libx264","-vf","scale=out_color_matrix=bt709:out_range=tv,setparams=range=limited:color_primaries=bt709:color_trc=bt709:colorspace=bt709","-pix_fmt","yuv420p","-color_range","tv","-color_primaries","bt709","-color_trc","bt709","-colorspace","bt709","-crf","23","proof.mp4"];
    let mut p=Project::default();p.width=320;p.height=180;p.fps=25.;
    std::env::remove_var("KIMO_ENCODER");
    crate::hw::set_probe_override(Some((true,true)));
    assert_eq!(args(&p),historical,"unset KIMO_ENCODER stays byte-identical even when NVENC exists");
    std::env::set_var("KIMO_ENCODER","nvenc");
    let a=args(&p);assert!(a.windows(2).any(|w|w==["-c:v","h264_nvenc"]),"{a:?}");assert!(a.windows(2).any(|w|w==["-rc","vbr"]),"{a:?}");assert!(a.windows(2).any(|w|w==["-cq","23"]),"{a:?}");assert!(a.windows(2).any(|w|w==["-b:v","0"]),"{a:?}");assert!(!a.iter().any(|x|x=="-crf"),"-crf is an x264 option: {a:?}");assert!(a.windows(2).any(|w|w==["-color_trc","bt709"])&&a.windows(2).any(|w|w==["-colorspace","bt709"]),"color tags unchanged: {a:?}");
    let mut preset=p.clone();preset.x264_preset=Some("slow".into());let a=args(&preset);assert!(a.windows(2).any(|w|w==["-preset","p5"]),"x264 preset names map to nvenc p-rates: {a:?}");
    crate::hw::set_probe_override(Some((false,false)));
    assert_eq!(args(&p),historical,"nvenc requested but unavailable falls back to the exact software argv");
    std::env::set_var("KIMO_ENCODER","x264");
    crate::hw::set_probe_override(Some((true,true)));
    assert_eq!(args(&p),historical,"KIMO_ENCODER=x264 is the explicit software path");
    std::env::remove_var("KIMO_ENCODER");
    crate::hw::set_probe_override(None);
}
#[cfg(test)]
mod transfer_tag_tests {
    use super::*;
    use crate::commands::{dispatch, Session};
    use serde_json::json;
    // V8.9.1: the ordinary export path's ffprobe-visible tags, on an actual encoded file (not just the
    // argv string): before this version color_transfer read "iec61966-2-1" (sRGB) on every export even
    // though legacy_encoder_command never applies the sRGB OETF -- a mistagged, not miscoded, HD delivery.
    #[test]
    fn exported_mp4_is_ffprobe_tagged_bt709_transfer_primaries_colorspace_tv_range() {
        let _g = encoder_state();
        let mut ss = Session::new();
        dispatch(&mut ss, "project_set", &json!({"width":64,"height":64,"fps":25})).unwrap();
        let track = dispatch(&mut ss, "add_track", &json!({})).unwrap()["track_id"].as_str().unwrap().to_string();
        dispatch(&mut ss, "add_clip", &json!({"track_id":track,"source_type":"solid","color":[0.5,0.5,0.5],"start":0,"duration":0.08})).unwrap();
        let path = std::env::temp_dir().join(format!("kimo-transfer-tag-{}.mp4", std::process::id()));
        export(&ss.project, path.to_str().unwrap(), 23).unwrap();
        let probe = Command::new("ffprobe").args(["-v","error","-select_streams","v:0","-show_entries","stream=color_range,color_space,color_transfer,color_primaries","-of","json",path.to_str().unwrap()]).output().unwrap();
        assert!(probe.status.success());
        let v: serde_json::Value = serde_json::from_slice(&probe.stdout).unwrap();
        let st = &v["streams"][0];
        assert_eq!(st["color_transfer"], "bt709", "before V8.9.1 this read iec61966-2-1 (sRGB) even though the pipe never applies the sRGB curve");
        assert_eq!(st["color_primaries"], "bt709");
        assert_eq!(st["color_space"], "bt709");
        assert_eq!(st["color_range"], "tv");
        std::fs::remove_file(path).ok();
    }
}
#[test]fn parallel_out_of_order_arrival_preserves_writer_order(){let path=std::env::temp_dir().join(format!("kimo-ordered-{}.bin",std::process::id()));let mut cmd=crate::color::process::test_child::command("copy");cmd.arg(&path);let mut encoder=crate::color::process::EncodeStream::new(&mut cmd,4,std::time::Duration::from_secs(2)).unwrap();let slots:Vec<_>=(0..4).map(|_|std::sync::Mutex::new(None)).collect();std::thread::scope(|sc|{for k in 0..4{let slots=&slots;sc.spawn(move||{std::thread::sleep(std::time::Duration::from_millis((3-k)*10));*slots[k as usize].lock().unwrap()=Some(vec![k as u8;4]);});}});for slot in slots{encoder.write(slot.into_inner().unwrap().unwrap()).unwrap();}encoder.finish().unwrap();assert_eq!(std::fs::read(&path).unwrap(),vec![0,0,0,0,1,1,1,1,2,2,2,2,3,3,3,3]);std::fs::remove_file(path).unwrap();}
}
#[cfg(test)]mod legacy_unwind_test{use super::*;
#[test]fn render_worker_panic_reaps_encoder(){use crate::color::process::test_child as child;let pidpath=std::env::temp_dir().join(format!("kimo-legacy-unwind-pid-{}",std::process::id()));let mut cmd=child::command("sleep");cmd.arg(&pidpath);let result=std::panic::catch_unwind(std::panic::AssertUnwindSafe(||{let _encoder=crate::color::process::EncodeStream::new(&mut cmd,4,std::time::Duration::from_secs(2)).unwrap();let until=std::time::Instant::now()+std::time::Duration::from_secs(1);while !std::fs::read_to_string(&pidpath).is_ok_and(|s|s.trim().parse::<u32>().is_ok()){assert!(std::time::Instant::now()<until);std::thread::sleep(std::time::Duration::from_millis(5));}std::thread::scope(|sc|{sc.spawn(||panic!("injected render worker failure"));});}));assert!(result.is_err());child::assert_marker_reaped(&pidpath);}
}
#[cfg(test)]mod image_writer_tests{use super::*;
#[test]fn alpha_png_exact_bytes_and_decoded_hash(){use std::hash::{Hash,Hasher};let base=std::env::temp_dir().join(format!("kimo-image-base-{}.png",std::process::id()));let after=std::env::temp_dir().join(format!("kimo-image-after-{}.png",std::process::id()));let f=Frame{w:32,h:16,d:(0..512).flat_map(|i|[i as f32/511.,0.25,0.75,(i%32) as f32/31.]).collect()};let mut old=image_encoder_command(32,16,base.to_str().unwrap()).stdin(Stdio::piped()).spawn().unwrap();old.stdin.take().unwrap().write_all(&to_rgba8(&f)).unwrap();assert!(old.wait().unwrap().success());write_image(&f,after.to_str().unwrap()).unwrap();assert_eq!(std::fs::read(&base).unwrap(),std::fs::read(&after).unwrap());let decode=|path:&std::path::Path|Command::new("ffmpeg").args(["-v","error","-i"]).arg(path).args(["-f","rawvideo","-pix_fmt","rgba","-"]).output().unwrap().stdout;let a=decode(&base);let b=decode(&after);let hash=|v:&[u8]|{let mut h=std::collections::hash_map::DefaultHasher::new();v.hash(&mut h);h.finish()};assert_eq!(hash(&a),hash(&b));assert_eq!(a,b);assert!(b.chunks_exact(4).any(|p|p[3]>0&&p[3]<255));std::fs::remove_file(base).unwrap();std::fs::remove_file(after).unwrap();}
#[test]fn stuck_image_child_deadline_reaps(){use crate::color::process::test_child as child;let pid=std::env::temp_dir().join(format!("kimo-image-stuck-pid-{}",std::process::id()));let mut cmd=child::command("sleep");cmd.arg(&pid);let f=Frame{w:512,h:512,d:vec![0.25;512*512*4]};let start=std::time::Instant::now();assert!(write_image_command(&f,&mut cmd,child::STALL_DEADLINE).unwrap_err().contains("deadline"));assert!(start.elapsed()<child::MAX_REAP);child::assert_marker_reaped(&pid);}
#[test]fn image_argv_is_unchanged(){let cmd=image_encoder_command(32,16,"alpha.png");let argv:Vec<_>=cmd.get_args().map(|v|v.to_string_lossy().to_string()).collect();assert_eq!(argv,vec!["-v","error","-y","-f","rawvideo","-pix_fmt","rgba","-s","32x16","-i","-","-frames:v","1","alpha.png"]);}
}
#[cfg(test)]mod color_tool_image_argv{use super::*;
#[test]fn each_migrated_color_writer_uses_original_argv(){for writer in ["render_aces2_reference","render_gamut_excursions","render_exposure_false_color"]{let path=format!("{writer}.png");let cmd=image_encoder_command(320,180,&path);let args:Vec<_>=cmd.get_args().map(|v|v.to_string_lossy().to_string()).collect();assert_eq!(args,vec!["-v","error","-y","-f","rawvideo","-pix_fmt","rgba","-s","320x180","-i","-","-frames:v","1",&path],"writer{writer}");}}
}

/// Final-screen occluder matte (1 = occluder) of an adaptive-occluder pinned clip at project time t, in the same space the clip's own layer lands in (scale, pos, rotation, motion path, transition_in, 3D pose and project camera). Evaluated on demand, independent of track order and of the target clip's opacity or visibility. Cached per (clip, time).
pub fn target_screen_occ(p: &Project, id: &str, t: f64) -> Option<std::sync::Arc<Vec<f32>>> {
    let hit = crate::shards::TARGET_MATTE.with(|m| m.borrow().get(id).filter(|(tt, _)| (*tt - t).abs() < 1e-9).map(|(_, o)| o.clone())); if hit.is_some() { return hit; }
    let c = flat_clips(&p.tracks, 0.0).into_iter().find(|x| x.id == id)?; let sp = p.occluders.get(id).filter(|s| s.adaptive)?;
    if t < c.start - 1e-9 || t >= c.start + c.duration - 1e-9 { return None; }
    let (w, h) = (p.width as usize, p.height as usize);
    let lt = if c.posterize_fps > 0.0 { (((t - c.start) * c.posterize_fps + 1e-6).floor() / c.posterize_fps).max(0.0) } else { (t - c.start).max(0.0) };
    let vis = crate::planar::adaptive_matte(&c, sp, p.fps, t, w, h)?;
    let (mut dx, mut dy, mut sc, mut rot_extra) = (xprop(p, &c, "x", lt), xprop(p, &c, "y", lt), xprop(p, &c, "scale", lt), 0.0);
    if let Some(mp) = &c.motion_path { let (x, y, a) = crate::motion::sample(mp, prop(&c, "path", lt), w, h); dx += x; dy += y; if mp.auto_orient { rot_extra += a + mp.orient_offset; } }
    if let Some(tr_in) = &c.transition_in { if lt < tr_in.duration { let pl = crate::transitions::plan(tr_in, lt, w, h); dx += pl.dx; dy += pl.dy; sc *= pl.scale; rot_extra += pl.rot; } }
    let (rxv, ryv, pzv) = (prop(&c, "rot_x", lt), prop(&c, "rot_y", lt), prop(&c, "pos_z", lt));
    let mut mf = Frame::new(w, h); for i in 0..w * h { mf.d[i * 4] = vis[i]; mf.d[i * 4 + 1] = vis[i]; mf.d[i * 4 + 2] = vis[i]; mf.d[i * 4 + 3] = 1.0; }
    let tm = if crate::three_d::uses_camera(&c, rxv, ryv, pzv) { let cam = crate::three_d::Camera::from_props(&p.camera, t); let pose = crate::three_d::Pose { pos: [dx, dy, pzv], rot: [rxv, ryv, xprop(p, &c, "rotation", lt) + rot_extra], scale: sc }; crate::three_d::render_layer(&mf, &cam, &pose, prop(&c, "backface", lt) != 0.0) } else { transform_bb(&mf, Some((0, 0, w - 1, h - 1)), sc, xprop(p, &c, "rotation", lt) + rot_extra, dx, dy) };
    let occ: Vec<f32> = (0..w * h).map(|i| { let a = tm.d[i * 4 + 3].clamp(0.0, 1.0); 1.0 - (tm.d[i * 4] * a + (1.0 - a)) }).collect();
    let arc = std::sync::Arc::new(occ); crate::shards::TARGET_MATTE.with(|m| { m.borrow_mut().insert(id.to_string(), (t, arc.clone())); }); Some(arc)
}

/// Effects that depend only on their (constant) parameters and the pixels: no time, seed or randomness.
const STATIC_EFFECTS: &[&str] = &["exposure", "contrast", "saturation", "temperature", "tint", "color_wheels", "curves", "teal_orange", "vignette", "blur", "glow", "bloom", "invert", "sharpen", "posterize", "sepia", "outline", "outer_glow", "long_shadow", "choker", "feather_alpha", "silhouette_fill"];
fn is_static_text(c: &Clip) -> bool {
    let plain = match &c.source { Source::Text { text, .. } => !text.contains('{'), Source::Shape { .. } => true, _ => false }; if !plain { return false; }
    let constant = |pr: &crate::keyframe::Prop| pr.keys.is_empty() && pr.expr.is_empty();
    c.text_fx.is_none() && c.mask.is_none() && c.echo.is_none() && c.posterize_fps == 0.0
        && c.props.get("reveal").map_or(true, constant)
        && c.grade_graph.is_none()
        && c.effects.iter().all(|e| STATIC_EFFECTS.contains(&e.kind.as_str()) && e.strings.is_empty() && e.params.values().all(constant))
}
/// Optional optimization, never a required allocation. Bound total stored
/// pixels and metadata, including across many simultaneous static layers.
fn remember_static_crop(cache: &Cache, id: &str, f: &Frame, (x0,y0,x1,y1): (usize,usize,usize,usize), budget: usize) {
    let (cw,ch) = (x1-x0,y1-y0);
    let Some(count) = cw.checked_mul(ch).and_then(|n| n.checked_mul(4)) else { return; };
    let Some(bytes) = count.checked_mul(4) else { return; };
    if bytes > (64usize << 20) || bytes > budget { return; }
    // A single writer checks the aggregate cap before allocating. Parallel
    // workers that already rendered the same static crop don't duplicate it.
    let mut entries = cache.statics.write().unwrap_or_else(|e| e.into_inner());
    if entries.contains_key(id) || entries.len() >= 512 { return; }
    let used = entries.values().fold(0usize, |n,f| n.saturating_add(f.d.capacity().saturating_mul(4)));
    if used.saturating_add(bytes) > budget { return; }
    let m = crate::guard::MemProfile::host();
    if bytes > m.budget.saturating_sub(m.live).min(m.available.unwrap_or(usize::MAX)) { return; }
    let mut d = Vec::new();
    if d.try_reserve_exact(count).is_err() { return; }
    for y in y0..y1 { d.extend_from_slice(&f.d[(y*f.w+x0)*4..(y*f.w+x1)*4]); }
    entries.insert(id.to_owned(), std::sync::Arc::new(StaticCrop { x0,y0,x1,y1,d }));
}

/// Static text layers (constant text, params, effects) render identically every frame: render once per export, keep only the non-zero crop, rebuild by pasting.
/// Only active for export caches; a bit-exact crop (any non-zero channel) so the rebuilt frame equals the full render.
fn static_layer(p: &Project, c: &Clip, lt: f64, seed: u64, t: f64, cache: &Cache) -> Result<Option<Frame>, String> {
    if !cache.export_mode || !cache.static_insert_enabled || p.grade_scopes.clip_has_grade(&c.id) || !is_static_text(c) || c.effects.iter().any(|e| e.kind == "relight") { return Ok(None); }
    let (w, h) = (p.width as usize, p.height as usize);
    if let Some(cr) = cache.statics.read().unwrap_or_else(|e| e.into_inner()).get(&c.id).cloned() {
        let mut f = Frame::new(w, h); let cw = cr.x1 - cr.x0;
        for (k, y) in (cr.y0..cr.y1).enumerate() { f.d[(y * w + cr.x0) * 4..(y * w + cr.x1) * 4].copy_from_slice(&cr.d[k * cw * 4..(k + 1) * cw * 4]); }
        return Ok(Some(f));
    }
    let mut f = source_frame(p, c, lt, cache); apply_effects_masked(p, c, &mut f, lt, seed, t, cache, false)?;
    let (mut x0, mut y0, mut x1, mut y1) = (w, h, 0usize, 0usize);
    for y in 0..h { let row = &f.d[y * w * 4..(y + 1) * w * 4]; if let Some(a) = (0..w).find(|&x| (0..4).any(|j| row[x * 4 + j].to_bits() != 0)) { let b = (0..w).rev().find(|&x| (0..4).any(|j| row[x * 4 + j].to_bits() != 0)).unwrap(); x0 = x0.min(a); x1 = x1.max(b + 1); y0 = y0.min(y); y1 = y1.max(y + 1); } }
    if x1 <= x0 { x0 = 0; y0 = 0; x1 = 0; y1 = 0; }
    // One cache window can occupy at most 1/12 of configured heap;
    // even with an overlapping export snapshot the two caches stay bounded.
    // The 128 MiB ceiling prevents a huge project from growing this optional
    // optimization indefinitely, independently of movie length.
    if cache.static_insert_enabled {
        remember_static_crop(cache,&c.id,&f,(x0,y0,x1,y1),static_cache_limit());
    }
    Ok(Some(f))
}
#[cfg(test)]
mod static_crop_memory_tests {
    use super::*;
    use serde_json::json;
    use crate::commands::{dispatch, Session};
    #[test]
    fn crop_cache_caps_aggregate_and_evicts_ended_clips_without_changing_pixels() {
        let mut s = Session::new();
        dispatch(&mut s,"project_set",&json!({"width":16,"height":16,"fps":24})).unwrap();
        let track = dispatch(&mut s,"add_track",&json!({})).unwrap()["track_id"].clone();
        let ids: Vec<_> = (0..3).map(|i| dispatch(&mut s,"add_clip",&json!({
            "track_id":track,"source_type":"solid","start":i,"duration":1,"color":[0.1,0.2,0.3]
        })).unwrap()["clip_id"].as_str().unwrap().to_owned()).collect();
        let mut cache=Cache::new_export();
        prepare_at(&s.project,&mut cache,Some(0.)).unwrap();
        let mut f=Frame::new(16,16);
        for (i,v) in f.d.iter_mut().enumerate() { *v=i as f32/1024.; }
        let rect=(0,0,16,16); let one=f.d.len()*4;
        remember_static_crop(&cache,&ids[0],&f,rect,one*2);
        remember_static_crop(&cache,&ids[1],&f,rect,one*2);
        remember_static_crop(&cache,&ids[2],&f,rect,one*2);
        { let g=cache.statics.read().unwrap(); assert_eq!(g.len(),2); assert_eq!(g[&ids[0]].d,f.d); }
        let mut next=cache.snapshot();
        prepare_at(&s.project,&mut next,Some(2.)).unwrap();
        assert!(next.statics.read().unwrap().is_empty());
        assert_eq!(cache.statics.read().unwrap().len(),2);
        remember_static_crop(&next,&ids[2],&f,rect,one*2);
        assert_eq!(next.statics.read().unwrap()[&ids[2]].d,f.d);
    }

    #[test]
    fn native_static_shape_pixels_match_uncached_across_timeline_evictions() {
        let mut s=Session::new();
        dispatch(&mut s,"project_set",&json!({"width":64,"height":36,"fps":24})).unwrap();
        let track=dispatch(&mut s,"add_track",&json!({})).unwrap()["track_id"].clone();
        let ids:Vec<_>=(0..4).map(|i|dispatch(&mut s,"add_shape",&json!({
            "track_id":track,"shape":"rect","start":i,"duration":1,
            "width":16+i*4,"height":20,"corner_radius":2,"fill":[0.4,0.7,0.2,0.65]
        })).unwrap()["clip_id"].as_str().unwrap().to_owned()).collect();
        let mut cache=Cache::new_export();
        for (i,id) in ids.iter().enumerate() {
            let t=i as f64+0.125;
            prepare_at(&s.project,&mut cache,Some(t)).unwrap();
            assert!(cache.statics.read().unwrap().is_empty(),"the previous shot's crop survived");
            let reference=render_frame(&s.project,t,&Cache::new()).unwrap();
            let fresh=render_frame(&s.project,t,&cache).unwrap();
            assert!(cache.statics.read().unwrap().contains_key(id));
            let held=render_frame(&s.project,t,&cache).unwrap();
            assert!(reference.d.iter().zip(&fresh.d).all(|(a,b)|a.to_bits()==b.to_bits()));
            assert!(reference.d.iter().zip(&held.d).all(|(a,b)|a.to_bits()==b.to_bits()));
        }
        // Pressure must turn off only the optimization, not the picture.
        disable_optional_static(&mut cache);
        let t=3.125;
        let reference=render_frame(&s.project,t,&Cache::new()).unwrap();
        let disabled=render_frame(&s.project,t,&cache).unwrap();
        assert!(cache.statics.read().unwrap().is_empty());
        assert!(reference.d.iter().zip(&disabled.d).all(|(a,b)|a.to_bits()==b.to_bits()));
    }
}
#[test] fn low_memory_changes_only_the_x264_params() {
    let _g = encoder_state();
    let mut p = Project::default(); p.width = 1280; p.height = 720; p.fps = 25.;
    let args = |c: &Command| -> Vec<String> { c.get_args().map(|v| v.to_string_lossy().to_string()).collect() };
    let (d, d2) = (legacy_encoder_command(&p, "o.mp4", 23).unwrap(), legacy_encoder_command_opts(&p, "o.mp4", 23, false).unwrap());
    assert_eq!(args(&d), args(&d2), "default argv must be unchanged");
    let l = args(&legacy_encoder_command_opts(&p, "o.mp4", 23, true).unwrap());
    assert!(l.windows(2).any(|w| w[0] == "-x264-params" && w[1].contains("rc-lookahead=10")) && l.last().unwrap() == "o.mp4");
    let base = args(&d); assert_eq!(l.iter().filter(|a| !base.contains(a)).count(), 2, "only -x264-params and its value are added");
}

#[cfg(test)]
mod prng_overflow_tests {
    use super::*;
    use crate::commands::{dispatch, Session};
    use serde_json::json;

    // count=3 visits i=2; k=2 already overflows the historical product.
    // Keep this runnable in the default debug profile with overflow checks on.
    #[test]
    fn particle_path_overflowing_indices_are_deterministic() {
        let mut ss = Session::new();
        dispatch(&mut ss, "project_set", &json!({"width":32,"height":24,"fps":25})).unwrap();
        let track = dispatch(&mut ss, "add_track", &json!({})).unwrap()["track_id"].as_str().unwrap().to_string();
        dispatch(&mut ss, "add_particles", &json!({"track_id":track,"kind":"sparks","start":0,"duration":1,"count":3,"seed":5})).unwrap();
        let a = render_frame(&ss.project, 0.5, &Cache::new()).unwrap();
        let b = render_frame(&ss.project, 0.5, &Cache::new()).unwrap();
        assert_eq!(a.d, b.d);
        assert!(a.d.iter().all(|v| v.is_finite()));
        assert!(a.d.chunks_exact(4).any(|p| p[3] > 0.0));
    }
}

#[cfg(test)]
mod plain_frame_tests {
    use super::*;
    /// plain_frame's rule (opaque bytes as they are, transparent ones black, alpha 255) equals the compositor's own result:
    /// the decoded frame over the opaque black canvas, blended and quantised, for every byte value.
    #[test]
    fn the_shortcut_matches_blend_and_quantise_for_every_byte() {
        let w = 256 * 2; let mut src8 = vec![0u8; w * 4];
        for v in 0..256usize { for (k, a) in [(0usize, 255u8), (1, 0u8)] { let i = (v * 2 + k) * 4; src8[i] = v as u8; src8[i + 1] = (255 - v) as u8; src8[i + 2] = (v * 7 % 256) as u8; src8[i + 3] = a; } }
        let mut src = Frame::new(w, 1); for (i, b) in src8.iter().enumerate() { src.d[i] = *b as f32 / 255.0; }
        let mut out = Frame::new(w, 1); for i in 0..w { out.d[i * 4 + 3] = 1.0; }
        blend_region_opt(&mut out, &src, 1.0, "normal", None, None, false);
        let full = to_rgba8(&out);
        let mut fast = src8.clone(); for px in fast.chunks_exact_mut(4) { if px[3] == 0 { px[0] = 0; px[1] = 0; px[2] = 0; } px[3] = 255; }
        assert_eq!(full, fast);
    }
}

#[cfg(test)]
mod analytic_held_index_guard_tests{
    #[test]fn analytic_held_count_saturates_defensively(){
        use crate::{commands::{dispatch,Session},keyframe::Prop,model::TimeMode};
        use serde_json::json;
        let mut s=Session::new();
        let t=dispatch(&mut s,"add_track",&json!({})).unwrap()["track_id"].clone();
        let id=dispatch(&mut s,"add_clip",&json!({"track_id":t,"source_type":"solid","color":[0,0,0],"start":0,"duration":1})).unwrap()["clip_id"].as_str().unwrap().to_string();
        let c=s.project.find_clip_mut(&id).unwrap();
        c.analytic_speed_curve=Some(crate::analytic_speed::AnalyticSpeedCurve::new(Prop::new(1.)).unwrap());
        c.in_point=1e308;c.time_mode=TimeMode::Freeze{at:1.};
        assert_eq!(super::media_total(c,24.),usize::MAX);
    }
}

#[cfg(test)]
mod independent_rate_scope_tests {
    use super::{independent_rate_active,IndependentRateScope};
    #[test]
    fn nested_same_rate_inherits_independent_scope_and_unwind_restores_it() {
        assert!(!independent_rate_active());
        {
            let _base=IndependentRateScope::enter(false);
            assert!(!independent_rate_active());
            let _mixed=IndependentRateScope::enter(true);
            assert!(independent_rate_active());
            {
                // A child returning to the outer record rate is still
                // within an independently authored branch.
                let _same=IndependentRateScope::enter(false);
                assert!(independent_rate_active());
                std::thread::scope(|s|s.spawn(||assert!(!independent_rate_active())).join().unwrap());
            }
            assert!(independent_rate_active());
        }
        assert!(!independent_rate_active());
        let err=std::panic::catch_unwind(||{
            let _mixed=IndependentRateScope::enter(true);
            assert!(independent_rate_active());
            panic!("test scope unwind");
        });
        assert!(err.is_err());
        assert!(!independent_rate_active());
    }
}

#[cfg(test)]
#[path="render/silhouette_snapshot_regression.rs"]
mod silhouette_snapshot_regression;
