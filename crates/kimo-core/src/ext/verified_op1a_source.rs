//! Foreign reviewed VC-3 OP1a -> detached portable native timed picture
//! code plate and exact linked stereo PCM WAVE. Native playback never uses
//! an optional SDK, external decoder, RGB8 intermediary or guessed IDT.
use super::{kit::*, op1a_master as op, verified_project_package as package};
use crate::{
    deps::{sha256_hex, DepRecord, Sha256},
    effects::Frame,
    media_pins,
    model::{Asset, Audio, Clip, Project, RenderQuality, Source, TimeMode, Track},
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, File, OpenOptions},
    io::{Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    sync::Arc,
};

#[path="verified_op1a_source/dissolve.rs"] mod dissolve;
pub(crate) use dissolve::{Dissolve,Prepared as PreparedPictureDissolve,has as has_picture_dissolves,has_aaf as has_aaf_picture_dissolves,aaf_intersection as aaf_dissolve_intersection,aaf_prepare_cost as aaf_dissolve_prepare_cost,prepare_aaf as prepare_aaf_picture_dissolve,validate as validate_picture_dissolves,render_active as render_picture_dissolve,isolated_editorial};

const W: usize = 1920;
const H: usize = 1080;
const PIX: usize = W * H;
const FRAME: usize = PIX * 4;
const VC3: usize = 917504;
const AUDIO_FRAME: usize = 1920;
const HEADER: usize = 80;
const MAX_COUNT: u64 = 128;
const MAX_RECORD: u64 = 2_160_000;
const MAX_MXF: u64 = MAX_COUNT * (op::wire::EDIT as u64 + 1024) + (2 << 20);
const MAX_PLATE: u64 = HEADER as u64 + MAX_COUNT * FRAME as u64;
const PROFILE: &str = "reviewed_rec709_100nit_ideal_black_bt1886";
const MAGIC: &[u8; 8] = b"KIMOVC10";
const EXT: &str = "kimoyuv10";
const ROLE: &str = "stereo_FL_FR";
fn io(e: std::io::Error) -> String {
    e.to_string()
}
fn good_sha(s: &str) -> bool {
    s.len() == 64
        && s.bytes()
            .all(|x| x.is_ascii_digit() || (b'a'..=b'f').contains(&x))
}
fn sha_bytes(s: &str) -> Result<[u8; 32], String> {
    if !good_sha(s) {
        return Err("OP1a native reviewed SHA invalid".into());
    }
    Ok(std::array::from_fn(|i| {
        u8::from_str_radix(&s[i * 2..i * 2 + 2], 16).unwrap()
    }))
}
fn frame_int(t: f64) -> Result<u64, String> {
    if !t.is_finite() || t < 0. {
        return Err("OP1a native frame coordinate invalid".into());
    }
    let x = t * 25.;
    let i = x.round();
    if (x - i).abs() > 8. * f64::EPSILON * x.abs().max(1.) || i > MAX_RECORD as f64 {
        return Err(
            "OP1a native picture requires exact 25fps frame-aligned source/record edits".into(),
        );
    }
    Ok(i as u64)
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Unit {
    source_ordinal: u64,
    vc3_sha256: String,
    native_yuv10_sha256: String,
    fl_pcm24_sha256: String,
    fr_pcm24_sha256: String,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Binding {
    original_asset: String,
    audio_asset: String,
    profile: String,
    role: String,
    frame_count: u64,
    source_timecode_start_frame: u64,
    source_track_ids: [u32; 3],
    original_mxf_sha256: String,
    original_mxf_bytes: u64,
    picture_sha256: String,
    picture_bytes: u64,
    audio_sha256: String,
    audio_bytes: u64,
    pcm24_interleaved_sha256: String,
    encoded_vc3_sha256: String,
    rows: Vec<Unit>,
}
impl Binding {
    fn validate(&self) -> Result<(), String> {
        if self.original_asset.is_empty()
            || self.audio_asset.is_empty()
            || self.original_asset == self.audio_asset
            || self.profile != PROFILE
            || self.role != ROLE
            || self.frame_count == 0
            || self.frame_count > MAX_COUNT
            || self
                .source_timecode_start_frame
                .checked_add(self.frame_count)
                .is_none_or(|n| n > MAX_RECORD)
            || self.source_track_ids.contains(&0)
            || self
                .source_track_ids
                .into_iter()
                .collect::<BTreeSet<_>>()
                .len()
                != 3
            || self.original_mxf_bytes == 0
            || self.original_mxf_bytes > MAX_MXF
            || self.picture_bytes != HEADER as u64 + self.frame_count * FRAME as u64
            || self.audio_bytes != 44 + self.frame_count * AUDIO_FRAME as u64 * 6
            || [
                &self.original_mxf_sha256,
                &self.picture_sha256,
                &self.audio_sha256,
                &self.pcm24_interleaved_sha256,
                &self.encoded_vc3_sha256,
            ]
            .iter()
            .any(|s| !good_sha(s))
            || self.rows.len() != self.frame_count as usize
            || self.rows.iter().enumerate().any(|(i, r)| {
                r.source_ordinal != i as u64
                    || [
                        &r.vc3_sha256,
                        &r.native_yuv10_sha256,
                        &r.fl_pcm24_sha256,
                        &r.fr_pcm24_sha256,
                    ]
                    .into_iter()
                    .any(|h| !good_sha(h))
            })
        {
            return Err("OP1a native source binding has incorrect reviewed frame, code, PCM, source-timecode or complete byte identity".into());
        }
        Ok(())
    }
}
pub(crate) fn has_project(p: &Project) -> bool {
    !p.editorial.verified_op1a.is_empty()
}
pub(crate) fn binding<'a>(p: &'a Project, c: &Clip) -> Option<&'a Binding> {
    match &c.source {
        Source::Media { asset } => p.editorial.verified_op1a.get(asset),
        _ => None,
    }
}
pub(crate) fn registered_asset(p: &Project, id: &str) -> bool {
    p.editorial.verified_op1a.contains_key(id)
        || p.editorial
            .verified_op1a
            .values()
            .any(|b| b.original_asset == id || b.audio_asset == id)
}
fn member<'a>(p: &'a Project, id: &str) -> Option<(&'a Binding, &'static str)> {
    if let Some(b) = p.editorial.verified_op1a.get(id) {
        return Some((b, "picture"));
    }
    p.editorial.verified_op1a.values().find_map(|b| {
        if b.original_asset == id {
            Some((b, "original"))
        } else if b.audio_asset == id {
            Some((b, "audio"))
        } else {
            None
        }
    })
}
pub(crate) fn signature(p: &Project, c: &Clip) -> Option<String> {
    binding(p, c).map(|b| {
        format!(
            "{}:{}",
            sha256_hex(&serde_json::to_vec(b).expect("validated source registry serializes")),
            p.color_pipeline.working_gamut
        )
    })
}
pub(crate) fn inspect_asset(p: &Project, id: &str) -> Option<Value> {
    p.editorial.verified_op1a.get(id).map(|b|json!({"source_domain":"reviewed_display_relative","source_profile":PROFILE,"native_signal":"BT709 legal10-bit co-sited 4:2:2 exact decoded VC-3","source_timecode_start":op::tc_string(b.source_timecode_start_frame),"source_record_rate":"25/1","source_frame_count":b.frame_count,"original_mxf_sha256":b.original_mxf_sha256,"decoded_plate_sha256":b.picture_sha256,"source_track_ids":b.source_track_ids,"audio_roles":["FL","FR"],"signed_gamut_excursions_preserved":true,"display_transform_applied":false}))
}
pub(crate) fn clip_span(c: &Clip) -> Result<(usize, usize), String> {
    let start = frame_int(c.in_point)?;
    let count = frame_int(c.duration)?;
    if count == 0 {
        return Err("OP1a native picture clip needs a positive source span".into());
    }
    Ok((start as usize, count as usize))
}
fn pin_fields<'a>(p: &'a Project, id: &str) -> Result<(&'a media_pins::Pin, &'a Asset), String> {
    let (b, kind) = member(p, id).ok_or("OP1a reviewed member binding missing")?;
    b.validate()?;
    let a = p
        .assets
        .get(id)
        .ok_or("OP1a reviewed source member asset missing")?;
    let pin = p
        .editorial
        .pinned_media
        .get(id)
        .ok_or("OP1a complete original/derived media pin missing")?;
    let (extension, sha, bytes, w, h) = match kind {
        "picture" => (EXT, &b.picture_sha256, b.picture_bytes, W as u32, H as u32),
        "original" => (
            "mxf",
            &b.original_mxf_sha256,
            b.original_mxf_bytes,
            W as u32,
            H as u32,
        ),
        _ => ("wav", &b.audio_sha256, b.audio_bytes, 0, 0),
    };
    if a.id != id
        || pin.extension != extension
        || pin.sha256 != *sha
        || pin.bytes != bytes
        || (a.width, a.height) != (w, h)
        || a.duration != b.frame_count as f64 / 25.
        || a.fps != 25.
        || p.proxies.entries.contains_key(id)
    {
        return Err(
            "OP1a reviewed source member pin, native raster, exact clock or proxy state differs"
                .into(),
        );
    }
    Ok((pin, a))
}
pub(crate) fn validate_project(p: &Project) -> Result<(), String> {
    if p.assets.iter().any(|(id, a)| {
        a.path.to_ascii_lowercase().ends_with(".kimoyuv10")
            && !p.editorial.verified_op1a.contains_key(id)
    }) {
        return Err("native .kimoyuv10 requires reviewed foreign OP1a source binding".into());
    }
    if !has_project(p) {
        return Ok(());
    }
    let q = &p.color_pipeline;
    q.validate()?;
    if !p.v10()
        || !q.enabled
        || !q.linear_resample
        || q.is_reference_display_master()
        || !matches!(q.working_gamut, 0 | 3)
        || p.fps != 25.
        || p.width != W as u32
        || p.height != H as u32
    {
        return Err("OP1a exact native source replay requires current managed linear 1920x1080/25 Rec709/ACEScg working, no reference display retag".into());
    }
    if p.editorial.verified_op1a.len() > 128 {
        return Err("too many verified OP1a native source bindings".into());
    }
    media_pins::validate(p)?;
    let mut members = BTreeSet::new();
    let mut originals = BTreeSet::new();
    for (id, b) in &p.editorial.verified_op1a {
        b.validate()?;
        for s in [id, &b.original_asset, &b.audio_asset] {
            if !members.insert(s.as_str()) {
                return Err("OP1a native source registry reuses a member identity".into());
            }
            pin_fields(p, s)?;
        }
        originals.insert(b.original_asset.as_str());
    }
    fn uses(p: &Project, c: &Clip) -> bool {
        matches!(&c.source,Source::Media{asset} if registered_asset(p,asset))
            || matches!(&c.source,Source::Precomp{tracks,..} if tracks.iter().flat_map(|t|&t.clips).any(|c|uses(p,c)))
    }
    if p.editorial
        .sequences
        .values()
        .any(|s| s.tracks.iter().flat_map(|t| &t.clips).any(|c| uses(p, c)))
        || p.editorial
            .sequence_versions
            .values()
            .flat_map(|v| v.values())
            .any(|v| {
                v.sources
                    .values()
                    .any(|s| s.tracks.iter().flat_map(|t| &t.clips).any(|c| uses(p, c)))
            })
        || p.editorial
            .multicams
            .values()
            .any(|m| m.angles.iter().any(|c| uses(p, c)))
    {
        return Err("OP1a native source members cannot be nested/canonical/multicam; keep explicit top-level picture/sound edit".into());
    }
    let pics: BTreeSet<_> = p
        .tracks
        .iter()
        .flat_map(|t| &t.clips)
        .filter(|c| binding(p, c).is_some())
        .map(|c| c.id.as_str())
        .collect();
    if p.occluders.values().any(|v| pics.contains(v.src.as_str()))
        || p.links
            .iter()
            .any(|v| pics.contains(v.driver_clip_id.as_str()))
    {
        return Err("OP1a native source cannot be an unreviewed adaptive layer/occluder".into());
    }
    for c in p.tracks.iter().flat_map(|t| &t.clips) {
        if c.parent.as_deref().is_some_and(|x| pics.contains(x))
            || crate::model::clip_refs(c)
                .iter()
                .any(|(_, id)| pics.contains(id.as_str()))
            || c.effects
                .iter()
                .any(|e| e.strings.values().any(|id| pics.contains(id.as_str())))
        {
            return Err("OP1a native source cannot be an unreviewed layer/matte reference".into());
        }
        if let Source::Media { asset } = &c.source {
            if originals.contains(asset.as_str()) {
                return Err("OP1a reviewed original MXF is an inert immutable snapshot, not unreviewed direct playback; use its native timed decoded-code asset".into());
            }
            if let Some(b) = p.editorial.verified_op1a.get(asset) {
                let (start, count) = clip_span(c)?;
                frame_int(c.start)?;
                if start
                    .checked_add(count)
                    .is_none_or(|v| v > b.frame_count as usize)
                    || c.speed != 1.
                    || c.retimed()
                    || c.reverse_picture.is_some()
                    || c.native_vfr_timewarp.is_some()
                    || !matches!(c.time_mode, TimeMode::Normal)
                    || c.posterize_fps != 0.
                    || c.props.contains_key("input_gamut")
                    || c.props.contains_key("input_transfer")
                    || crate::reframe::active(c)
                    || crate::ext::flat_exr_aux::bound(c)
                    || !c.audio.mute
                    || c.props
                        .get("audio_only")
                        .is_some_and(|v| v.base != 0. || !v.keys.is_empty() || !v.expr.is_empty())
                {
                    return Err("OP1a native picture requires exact forward frame-aligned native source window, muted source audio, no implicit input-color/reframe/retime or alternate source interpretation".into());
                }
            }
        } else if uses(p, c) {
            return Err("OP1a reviewed source requires top-level native linked media clips".into());
        }
    }
    Ok(())
}
pub(crate) fn guard_editorial_handoff(p: &Project, name: &str, args: &Value) -> Result<(), String> {
    if !has_project(p) {
        return Ok(());
    }
    if matches!(name, "export_template_package") {
        return Err("generic template cannot detach reviewed OP1a source registry".into());
    }
    if matches!(
        name,
        "export_edl"
            | "export_reel_edl"
            | "export_verified_otio"
            | "export_verified_linked_otio"
            | "export_timeline"
            | "export_aaf"
    ) {
        if name == "export_aaf"
            && (args.get("audio_post").and_then(Value::as_bool) == Some(true)
                || args.get("format").and_then(Value::as_str) == Some("omf"))
        {
            return Ok(());
        }
        // Only these three exporters actually scope by track ID. Whole-project
        // and group-scoped exporters must not be bypassed with an ignored key.
        let selected = matches!(name,"export_edl"|"export_reel_edl"|"export_verified_otio").then(||args.get("track_id").and_then(Value::as_str)).flatten();
        if p.tracks
            .iter()
            .filter(|t| selected.is_none_or(|id| id == t.id))
            .flat_map(|t| &t.clips)
            .any(|c| binding(p, c).is_some())
        {
            return Err("editorial locator handoff cannot encode reviewed foreign OP1a native decoded-code source; deliver a rendered reviewed plate or unrelated track".into());
        }
    }
    Ok(())
}
fn plate_header(count: u64, tc: u64, sha: &str) -> Result<Vec<u8>, String> {
    if count == 0 || count > MAX_COUNT || tc.checked_add(count).is_none_or(|n| n > MAX_RECORD) {
        return Err("OP1a native plate header invalid".into());
    }
    let mut v = vec![0u8; HEADER];
    v[..8].copy_from_slice(MAGIC);
    for (i, n) in [1u32, W as u32, H as u32, count as u32, 25, 1, tc as u32, 1]
        .into_iter()
        .enumerate()
    {
        v[8 + i * 4..12 + i * 4].copy_from_slice(&n.to_le_bytes());
    }
    v[40..72].copy_from_slice(&sha_bytes(sha)?);
    Ok(v)
}
fn header(b: &Binding) -> Result<Vec<u8>, String> {
    b.validate()?;
    plate_header(
        b.frame_count,
        b.source_timecode_start_frame,
        &b.original_mxf_sha256,
    )
}
fn read_header(f: &mut File, b: &Binding) -> Result<(), String> {
    let mut v = [0u8; HEADER];
    f.read_exact(&mut v).map_err(io)?;
    if v.as_slice() != header(b)?.as_slice() {
        return Err(
            "OP1a actual native timed plate header/original source/timecode binding differs".into(),
        );
    }
    Ok(())
}
fn source_path(p: &Project, a: &Asset) -> Result<PathBuf, String> {
    let r = crate::deps::resolve_path(p.base_dir.as_deref(), &a.path);
    if r.how == crate::deps::How::WindowsStyle {
        return Err(
            "OP1a reviewed original member unavailable on this native path environment".into(),
        );
    }
    Ok(r.path)
}
pub(crate) fn fingerprint_path(
    p: &Project,
    a: &Asset,
    path: &Path,
) -> Result<Option<crate::proxy::Fingerprint>, String> {
    if !registered_asset(p, &a.id) {
        return Ok(None);
    }
    let (pin, _) = pin_fields(p, &a.id)?;
    let before = op::stamp(&fs::symlink_metadata(path).map_err(io)?)?;
    let (_, sha, bytes) = op::read_guarded(path, None, false, None, pin.bytes)?;
    if op::stamp(&fs::symlink_metadata(path).map_err(io)?)? != before {
        return Err("OP1a reviewed member changed after bounded fingerprint".into());
    }
    let modified_ns = before
        .modified
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|e| e.to_string())?
        .as_nanos()
        .to_string();
    Ok(Some(crate::proxy::Fingerprint {
        stamp: crate::proxy::Stamp { bytes, modified_ns },
        sha256: sha,
    }))
}
pub(crate) fn original_identity(
    p: &Project,
    id: &str,
) -> Result<Option<(PathBuf, crate::proxy::Fingerprint)>, String> {
    if !registered_asset(p, id) {
        return Ok(None);
    }
    let (_, a) = pin_fields(p, id)?;
    let path = source_path(p, a)?;
    let fp = fingerprint_path(p, a, &path)?.ok_or("OP1a reviewed member binding missing")?;
    Ok(Some((path.canonicalize().map_err(io)?, fp)))
}
pub(crate) fn package_copy(p: &Project, a: &Asset, src: &Path, dst: &Path) -> Result<(), String> {
    let (pin, _) = pin_fields(p, &a.id)?;
    op::read_guarded(
        src,
        Some(dst),
        false,
        Some((&pin.sha256, pin.bytes)),
        pin.bytes,
    )?;
    Ok(())
}
pub(crate) fn raw_path(p: &Project, a: &Asset) -> Result<PathBuf, String> {
    source_path(p, a)
}
pub(crate) fn inspect_reviewed_member(p: &Project, a: &Asset, path: &Path) -> Result<bool, String> {
    let Some((b, kind)) = member(p, &a.id) else {
        return Ok(false);
    };
    let (pin, _) = pin_fields(p, &a.id)?;
    let fp = fingerprint_path(p, a, path)?.ok_or("OP1a member fingerprint missing")?;
    media_pins::check_fingerprint(pin, &fp, &a.id)?;
    match kind {
        "picture" => {
            let mut f = op::open_regular(path)?;
            read_header(&mut f, b)?;
        }
        "original" => {
            let f = op::wire::inspect_foreign(path, MAX_MXF, &b.original_mxf_sha256)?;
            if f.count != b.frame_count
                || f.timecode != b.source_timecode_start_frame
                || f.track_ids != b.source_track_ids
                || f.vc3_sha256 != b.encoded_vc3_sha256
                || f.rows.iter().zip(&b.rows).any(|(a, z)| {
                    a.source_ordinal != z.source_ordinal
                        || a.vc3_sha256 != z.vc3_sha256
                        || a.fl_sha256 != z.fl_pcm24_sha256
                        || a.fr_sha256 != z.fr_pcm24_sha256
                })
            {
                return Err(
                    "OP1a actual foreign source physical descriptor/clock/essence differs".into(),
                );
            }
        }
        _ => {
            let c = crate::audio::native_pcm::inspect_source(path, pin.bytes, &pin.sha256)?;
            if c.rate != 48000
                || c.channels != 2
                || c.bits != 24
                || c.float
                || c.frames != b.frame_count * AUDIO_FRAME as u64
            {
                return Err("OP1a exact linked PCM24 source format/sample extent differs".into());
            }
        }
    }
    Ok(true)
}
fn full_verify(p: &Project, id: &str) -> Result<(), String> {
    let (pin, a) = pin_fields(p, id)?;
    let path = source_path(p, a)?;
    op::read_guarded(
        &path,
        None,
        false,
        Some((&pin.sha256, pin.bytes)),
        pin.bytes,
    )?;
    Ok(())
}
/// The ordinary linked 48k PCM decoder remains unchanged, but its reviewed
/// source identity is the original MXF and BOTH derived members, not just WAV.
pub(crate) fn verify_audio_member(p: &Project, id: &str) -> Result<bool, String> {
    if let Some((pic, b)) = p.editorial.verified_op1a.iter().find(|(_, b)| b.audio_asset == id) {
        for key in [pic, &b.original_asset, &b.audio_asset] {
            full_verify(p, key)?;
        }
        return Ok(true);
    }
    Ok(false)
}
/// Resolve source identity by the project's registered AUDIO member, not an
/// arbitrary file suffix or caller path. A decoder only consumes a private
/// complete pin-matched canonical WAV snapshot; live path swaps cannot change
/// decoded samples between the provenance checks.
pub(crate) fn is_audio_member(p: &Project, id: &str) -> bool {
    p.editorial.verified_op1a.values().any(|b| b.audio_asset == id)
}
pub(crate) fn uses_sound(p: &Project) -> bool {
    has_project(p) && p.tracks.iter()
        .filter(|t| !crate::model::effective_mute(&p.tracks, t))
        .flat_map(|t| &t.clips)
        .any(|c| !c.audio.mute && matches!(&c.source, Source::Media { asset } if is_audio_member(p, asset)))
}
pub(crate) fn decode_reviewed_audio(
    p: &Project,
    id: &str,
    c: &Clip,
) -> Result<Vec<f32>, crate::audio::AudioError> {
    use crate::audio::AudioError;
    if !verify_audio_member(p, id)? {
        return Err(AudioError::InvalidInput("OP1a reviewed audio binding missing".into()));
    }
    let (pin, a) = pin_fields(p, id)?;
    let live = source_path(p, a)?;
    // At most 128*1920 stereo PCM24 samples (1,474,604 byte WAV).
    let (bytes, _, _) = op::read_guarded(&live, None, true, Some((&pin.sha256, pin.bytes)), pin.bytes)?;
    let root = fs::canonicalize(std::env::temp_dir()).map_err(io)?;
    let scratch = op::stage(&root.join(format!(".kimo-op1a-private-audio-unused-{}", std::process::id())))?;
    let frozen = scratch.path.join("source.wav");
    op::write_new(&frozen, &bytes)?;
    drop(bytes);
    scratch.check()?;
    op::read_guarded(&frozen, None, false, Some((&pin.sha256, pin.bytes)), pin.bytes)?;
    // Retain the ordinary exact linked 48k decoder, source handle semantics,
    // creative audio filters and DSP. This is NOT a native_pcm_clock certificate.
    let pcm = crate::audio::strict_decode(
        frozen.to_str().ok_or_else(|| "OP1a private PCM snapshot path not valid UTF8".to_string())?, c
    )?;
    scratch.check()?;
    op::read_guarded(&frozen, None, false, Some((&pin.sha256, pin.bytes)), pin.bytes)?;
    verify_audio_member(p, id)?;
    Ok(pcm)
}
pub(crate) fn verify_used_sound(p: &Project) -> Result<(), String> {
    if !has_project(p) {
        return Ok(());
    }
    let ids = p.tracks.iter()
        .filter(|t| !crate::model::effective_mute(&p.tracks, t))
        .flat_map(|t| &t.clips)
        .filter(|c| !c.audio.mute)
        .filter_map(|c| match &c.source { Source::Media { asset } => Some(asset.as_str()), _ => None })
        .collect::<BTreeSet<_>>();
    for id in ids {
        verify_audio_member(p, id)?;
    }
    Ok(())
}
pub(crate) fn verify_used(p: &Project) -> Result<(), String> {
    if !has_project(p) {
        return Ok(());
    }
    let ids = p
        .tracks
        .iter()
        .filter(|t| !crate::model::effective_mute(&p.tracks, t))
        .flat_map(|t| &t.clips)
        .filter_map(|c| match &c.source {
            Source::Media { asset } => member(p, asset).map(|(b, _)| b),
            _ => None,
        })
        .map(|b| b.original_asset.as_str())
        .collect::<BTreeSet<_>>();
    for (id, b) in &p.editorial.verified_op1a {
        if ids.contains(b.original_asset.as_str()) {
            for key in [id, &b.original_asset, &b.audio_asset] {
                full_verify(p, key)?;
            }
        }
    }
    Ok(())
}
fn native_words(bytes: &[u8]) -> Result<(), String> {
    if bytes.len() != FRAME {
        return Err("OP1a native source exact planar YUV10 code extent differs".into());
    }
    for (i, v) in bytes.chunks_exact(2).enumerate() {
        if i % 65536 == 0 {
            crate::guard::check()
        }
        let n = u16::from_le_bytes([v[0], v[1]]);
        let hi = if i < PIX { 940 } else { 960 };
        if !(64..=hi).contains(&n) {
            return Err("OP1a original decoded nominal legal native YUV10 code outside strict profile; no hidden clamp".into());
        }
    }
    Ok(())
}
fn signed_power(e: f64) -> f64 {
    e.signum() * e.abs().powf(2.4)
}
fn develop(raw: &[u8], gamut: usize, out: &mut Vec<f32>) -> Result<(), String> {
    native_words(raw)?;
    let m = if gamut == 3 {
        Some(crate::color::managed::conversion(0, 3))
    } else if gamut == 0 {
        None
    } else {
        return Err("OP1a native working gamut outside review".into());
    };
    let word = |i: usize| f64::from(u16::from_le_bytes([raw[2 * i], raw[2 * i + 1]]));
    for y in 0..H {
        crate::guard::check();
        for x in 0..W {
            let l = (word(y * W + x) - 64.) / 876.;
            let j = x / 2;
            let j1 = (j + 1).min(W / 2 - 1);
            let base = PIX + y * W / 2;
            // Physical chroma sample is co-sited with even luma, linear
            // reconstruction only at intervening odd luma; replicate right edge.
            let c = |plane: usize| {
                let a = word(base + plane * PIX / 2 + j);
                let v = if x % 2 == 0 {
                    a
                } else {
                    (a + word(base + plane * PIX / 2 + j1)) / 2.
                };
                (v - 512.) / 896.
            };
            let r = l + 2. * (1. - 0.2126) * c(1);
            let b = l + 2. * (1. - 0.0722) * c(0);
            let g = (l - 0.2126 * r - 0.0722 * b) / 0.7152;
            let mut rgb = [r, g, b].map(signed_power);
            if let Some(m) = m {
                rgb = crate::color::managed::mv(m, rgb)
            }
            if rgb
                .iter()
                .any(|v| !v.is_finite() || v.abs() > f32::MAX as f64)
            {
                return Err(
                    "OP1a native display-relative color reconstruction outside finite Float32"
                        .into(),
                );
            }
            out.extend(rgb.map(|v| v as f32));
            out.push(1.);
        }
    }
    Ok(())
}
fn read_frame(f: &mut File, b: &Binding, ordinal: usize, raw: &mut [u8]) -> Result<(), String> {
    let r = b
        .rows
        .get(ordinal)
        .ok_or("OP1a native picture source ordinal outside verified original")?;
    f.seek(SeekFrom::Start(
        HEADER as u64 + ordinal as u64 * FRAME as u64,
    ))
    .map_err(io)?;
    f.read_exact(raw).map_err(io)?;
    if sha256_hex(raw) != r.native_yuv10_sha256 {
        return Err(
            "OP1a consumed native YUV10 frame full code identity changed or mismatched".into(),
        );
    }
    Ok(())
}
pub(crate) fn decode_heap(p: &Project, id: &str, count: usize) -> Option<usize> {
    p.editorial
        .verified_op1a
        .get(id)
        .map(|_| FRAME.saturating_add(PIX.saturating_mul(16).saturating_mul(count.max(1))))
}
pub(crate) fn decode_bound(
    p: &Project,
    c: &Clip,
    path: &str,
    a: usize,
    n: usize,
    limit: usize,
) -> Result<Vec<f32>, String> {
    let b = binding(p, c).ok_or("OP1a native source binding missing")?;
    let Source::Media { asset } = &c.source else {
        return Err("OP1a source media missing".into());
    };
    let (pin, src) = pin_fields(p, asset)?;
    let orig = source_path(p, src)?;
    if orig != Path::new(path)
        && orig.canonicalize().map_err(io)? != Path::new(path).canonicalize().map_err(io)?
    {
        return Err(
            "OP1a native picture only uses verified local decoded-code original; no proxy".into(),
        );
    }
    let (start, count) = clip_span(c)?;
    if n == 0
        || a.checked_add(n).is_none_or(|v| v > count)
        || start + a + n > b.frame_count as usize
    {
        return Err("OP1a requested native source window outside exact admitted frame span".into());
    }
    let need = decode_heap(p, asset, n).ok_or("OP1a native working decode budget missing")?;
    if need > limit {
        return Err("OP1a native picture window exceeds working cache budget".into());
    }
    crate::resource_limits::reserve(need)?;
    let before = op::stamp(&fs::symlink_metadata(&orig).map_err(io)?)?;
    if before.bytes != pin.bytes {
        return Err("OP1a actual native plate byte extent differs".into());
    }
    let mut f = op::open_regular(&orig)?;
    if op::stamp(&f.metadata().map_err(io)?)? != before {
        return Err("OP1a native plate identity changed during decode open".into());
    }
    read_header(&mut f, b)?;
    let mut out = Vec::with_capacity(n * PIX * 4);
    let mut raw = vec![0u8; FRAME];
    for i in a..a + n {
        crate::guard::check();
        read_frame(&mut f, b, start + i, &mut raw)?;
        develop(&raw, p.color_pipeline.working_gamut, &mut out)?
    }
    if op::stamp(&f.metadata().map_err(io)?)? != before
        || op::stamp(&fs::symlink_metadata(&orig).map_err(io)?)? != before
    {
        return Err("OP1a native plate changed during bounded decoder window".into());
    }
    Ok(out)
}
pub(crate) fn verify_warm(p: &Project, c: &Clip, local: usize) -> Result<(), String> {
    let b = binding(p, c).ok_or("OP1a native binding missing")?;
    let Source::Media { asset } = &c.source else {
        return Err("OP1a native source missing".into());
    };
    let (pin, a) = pin_fields(p, asset)?;
    // The original MXF is a separate immutable acquisition snapshot. Verify
    // its reviewed full bytes before returning a warm reviewed source frame.
    full_verify(p, &b.original_asset)?;
    let (start, count) = clip_span(c)?;
    if local >= count {
        return Err("OP1a warm requested source frame outside exact clip span".into());
    }
    let path = source_path(p, a)?;
    let before = op::stamp(&fs::symlink_metadata(&path).map_err(io)?)?;
    if before.bytes != pin.bytes {
        return Err("OP1a native plate byte extent differs".into());
    }
    let mut f = op::open_regular(&path)?;
    if op::stamp(&f.metadata().map_err(io)?)? != before {
        return Err("OP1a warm plate identity changed".into());
    }
    read_header(&mut f, b)?;
    crate::resource_limits::reserve(FRAME)?;
    let mut raw = vec![0; FRAME];
    read_frame(&mut f, b, start + local, &mut raw)?;
    if op::stamp(&f.metadata().map_err(io)?)? != before
        || op::stamp(&fs::symlink_metadata(&path).map_err(io)?)? != before
    {
        return Err("OP1a warm plate source changed during exact native code read".into());
    }
    Ok(())
}
fn wav(left: &[u8], right: &[u8]) -> Result<(Vec<u8>, String), String> {
    if left.len() != right.len() || left.len() % 3 != 0 {
        return Err("OP1a exact FL/FR PCM24 source shape differs".into());
    }
    let n = u32::try_from(
        left.len()
            .checked_mul(2)
            .ok_or("OP1a WAV extent overflow")?,
    )
    .map_err(|_| "OP1a PCM print too large")?;
    let mut b = Vec::with_capacity(n as usize + 44);
    b.extend_from_slice(b"RIFF");
    b.extend_from_slice(&(n + 36).to_le_bytes());
    b.extend_from_slice(b"WAVEfmt ");
    b.extend_from_slice(&16u32.to_le_bytes());
    for v in [1u16, 2] {
        b.extend_from_slice(&v.to_le_bytes())
    }
    for v in [48000u32, 288000] {
        b.extend_from_slice(&v.to_le_bytes())
    }
    for v in [6u16, 24] {
        b.extend_from_slice(&v.to_le_bytes())
    }
    b.extend_from_slice(b"data");
    b.extend_from_slice(&n.to_le_bytes());
    for (l, r) in left.chunks_exact(3).zip(right.chunks_exact(3)) {
        b.extend_from_slice(l);
        b.extend_from_slice(r);
    }
    let hash = sha256_hex(&b[44..]);
    Ok((b, hash))
}
fn register(
    p: &mut Project,
    dir: &Path,
    name: &str,
    sha: &str,
    bytes: u64,
    w: u32,
    h: u32,
    count: u64,
) -> Result<String, String> {
    let id = p.gen_id("asset");
    let a = Asset {
        id: id.clone(),
        path: name.into(),
        width: w,
        height: h,
        duration: count as f64 / 25.,
        fps: 25.,
        origin: None,
        hash: None,
        kind: None,
        bin: None,
    };
    let fp = crate::proxy::Fingerprint {
        stamp: crate::proxy::stamp(&dir.join(name))?,
        sha256: sha.into(),
    };
    if fp.stamp.bytes != bytes {
        return Err("OP1a detached asset byte extent differs before registration".into());
    }
    let pin = media_pins::make_pin(&a, &fp)?;
    p.deps.get_or_insert_with(BTreeMap::new).insert(
        name.into(),
        DepRecord {
            kind: if w == 0 {
                "audio".into()
            } else {
                "media".into()
            },
            rel_path: name.into(),
            abs_hint: String::new(),
            size: bytes,
            sha256: sha.into(),
            hash_mode: "full".into(),
            status: "ok".into(),
            ..Default::default()
        },
    );
    p.editorial.pinned_media.insert(id.clone(), pin);
    p.assets.insert(id.clone(), a);
    Ok(id)
}
fn clip(p: &mut Project, aid: String, start: u64, count: u64, picture: bool) -> Arc<Clip> {
    let id = p.gen_id("clip");
    let mut audio = Audio::default();
    audio.mute = picture;
    let mut props = crate::model::default_props();
    if !picture {
        props.insert("audio_only".into(), crate::keyframe::Prop::new(1.));
    }
    Arc::new(Clip {
        id,
        source: Source::Media { asset: aid },
        start: start as f64 / 25.,
        duration: count as f64 / 25.,
        in_point: 0.,
        speed: 1.,
        speed_curve: None,
        analytic_speed_curve: None,
        time_remap: None,
        speed_blend: Default::default(),
        props,
        effects: vec![],
        grade_graph: None,
        blend: "normal".into(),
        mask: None,
        time_mode: TimeMode::Normal,
        reverse_picture: None,
        native_vfr_timewarp: None,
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
        name: Some(if picture {
            "Verified native picture".into()
        } else {
            "Verified PCM24 stereo FL/FR".into()
        }),
        role: None,
        tags: vec![],
    })
}
fn new_project(dir: &Path, record_start: u64, mut b: Binding) -> Result<(Project, Value), String> {
    let mut p = Project::default();
    p.name = "Verified foreign OP1a editable source".into();
    p.width = W as u32;
    p.height = H as u32;
    p.fps = 25.;
    p.render_quality = RenderQuality::Current;
    p.base_dir = Some(dir.to_owned());
    p.color_pipeline.enabled = true;
    p.color_pipeline.linear_resample = true;
    p.color_pipeline.input_gamut = 0;
    p.color_pipeline.input_transfer = 0;
    p.color_pipeline.working_gamut = 0;
    p.color_pipeline.output_gamut = 0;
    p.color_pipeline.output_transfer = 1;
    p.color_pipeline.reference_white = 100.;
    let orig = register(
        &mut p,
        dir,
        "original.mxf",
        &b.original_mxf_sha256,
        b.original_mxf_bytes,
        W as u32,
        H as u32,
        b.frame_count,
    )?;
    let pic = register(
        &mut p,
        dir,
        "picture.kimoyuv10",
        &b.picture_sha256,
        b.picture_bytes,
        W as u32,
        H as u32,
        b.frame_count,
    )?;
    let snd = register(
        &mut p,
        dir,
        "audio.wav",
        &b.audio_sha256,
        b.audio_bytes,
        0,
        0,
        b.frame_count,
    )?;
    b.original_asset = orig.clone();
    b.audio_asset = snd.clone();
    b.validate()?;
    let picture = clip(&mut p, pic.clone(), record_start, b.frame_count, true);
    let sound = clip(&mut p, snd.clone(), record_start, b.frame_count, false);
    let pc = picture.id.clone();
    let ac = sound.id.clone();
    let pt = p.gen_id("track");
    let at = p.gen_id("track");
    p.tracks.push(Track {
        id: pt.clone(),
        clips: vec![picture],
        locked: false,
        muted: false,
        solo: false,
        name: "Verified picture".into(),
    });
    p.tracks.push(Track {
        id: at.clone(),
        clips: vec![sound],
        locked: false,
        muted: false,
        solo: false,
        name: "Verified stereo FL/FR".into(),
    });
    p.editorial.verified_op1a.insert(pic.clone(), b);
    validate_project(&p)?;
    // Existing native PCM certificate deliberately excludes linked sound
    // members. Verify actual source clock without attaching incompatible
    // certificate or weakening its admission.
    let pin = &p.editorial.pinned_media[&snd];
    let c =
        crate::audio::native_pcm::inspect_source(&dir.join("audio.wav"), pin.bytes, &pin.sha256)?;
    if c.rate != 48000
        || c.channels != 2
        || c.bits != 24
        || c.float
        || c.frames != p.editorial.verified_op1a[&pic].frame_count * AUDIO_FRAME as u64
    {
        return Err(
            "OP1a actual canonical PCM24 48k stereo source failed exact sample clock inspection"
                .into(),
        );
    }
    let mut ss = Session::new();
    ss.project = p;
    let link = crate::av_link::commands()
        .into_iter()
        .find(|q| q.name == "link_av_clips")
        .ok_or("OP1a native A/V link command missing")?;
    let group = (link.run)(
        &mut ss,
        &json!({"picture_clip_id":pc,"audio_clip_ids":[ac]}),
    )?;
    validate_project(&ss.project)?;
    crate::guard::check_project(&ss.project, crate::guard::limits())?;
    Ok((
        ss.project,
        json!({"picture_asset_id":pic,"audio_asset_id":snd,"original_snapshot_asset_id":orig,"picture_clip_id":pc,"audio_clip_id":ac,"picture_track_id":pt,"audio_track_id":at,"link":group,"actual_48k_pcm24_source_clock":c,"native_pcm_certificate_attached":false,"audio_note":"ordinary exact linked 48k stereo source/pre-filter samples; ordinary creative mastering gain and limiter are not asserted bit-identical"}),
    ))
}
fn ingest(_: &mut Session, a: &Value) -> Result<Value, String> {
    let allowed = [
        "source_path",
        "source_sha256",
        "input_profile",
        "audio_role",
        "record_start_frame",
        "dest_dir",
        "max_work_mib",
    ];
    if a.as_object()
        .is_none_or(|v| v.keys().any(|k| !allowed.contains(&k.as_str())))
    {
        return Err("unknown verified foreign OP1a source argument".into());
    }
    if str_arg(a, "input_profile")? != PROFILE || str_arg(a, "audio_role")? != ROLE {
        return Err("foreign OP1a source requires explicit reviewed intended display/FL-FR source interpretation".into());
    }
    let record = op::count_arg(a, "record_start_frame", MAX_RECORD - 1)?;
    let source = op::absolute(str_arg(a, "source_path")?)?;
    if source
        .extension()
        .and_then(|v| v.to_str())
        .is_none_or(|s| !s.eq_ignore_ascii_case("mxf"))
    {
        return Err("foreign OP1a reviewed source must be native MXF".into());
    }
    let sha = str_arg(a, "source_sha256")?;
    if !good_sha(sha) {
        return Err("foreign OP1a requires externally reviewed complete source SHA256".into());
    }
    let cap = if a.get("max_work_mib").is_some() {
        op::count_arg(a, "max_work_mib", 2048)?
    } else {
        512
    };
    if cap < 192 {
        return Err("foreign OP1a max_work_mib must be 192..2048".into());
    }
    let cap = cap << 20;
    let dest = package::destination(str_arg(a, "dest_dir")?)?;
    let mut st = op::stage(&dest)?;
    let source_snapshot = st.path.join("original.mxf");
    let (_, _, original_bytes) = op::reviewed(
        &source,
        Some(&source_snapshot),
        false,
        sha,
        MAX_MXF.min(cap.saturating_sub(144 << 20)),
    )?;
    // Hostile source has not been opened by any external SDK yet.
    let foreign = op::wire::inspect_foreign(&source_snapshot, MAX_MXF, sha)?;
    if foreign.bytes != original_bytes
        || record
            .checked_add(foreign.count)
            .is_none_or(|n| n > MAX_RECORD)
    {
        return Err("foreign OP1a output record interval or source extent outside bound".into());
    }
    let plate_bytes = HEADER as u64 + foreign.count * FRAME as u64;
    let cost = original_bytes
        + plate_bytes
        + foreign.count * (VC3 as u64 + 6 * AUDIO_FRAME as u64)
        + (144 << 20);
    if cost > cap {
        return Err(
            "foreign OP1a conservative complete native decoded-code work exceeds max_work_mib"
                .into(),
        );
    }
    let work = st.path.join("work");
    fs::create_dir(&work).map_err(io)?;
    let reader = op::Trusted::install(&work, "KIMO_OP1A_BMX_READER", "mxf2raw")?;
    let ff = op::Trusted::install(&work, "KIMO_OP1A_FFMPEG", "ffmpeg")?;
    let version = reader.version("mxf2raw")?;
    op::read_guarded(
        &source_snapshot,
        None,
        false,
        Some((sha, original_bytes)),
        MAX_MXF,
    )?;
    let fv = ff.run(ff.command().arg("-version"), 16384, 20)?;
    let fv = std::str::from_utf8(&fv)
        .map_err(|_| "foreign OP1a FFmpeg version invalid UTF8")?
        .lines()
        .next()
        .ok_or("foreign OP1a missing FFmpeg version")?
        .to_owned();
    if !fv.starts_with("ffmpeg version ") {
        return Err("foreign OP1a trusted FFmpeg version differs".into());
    }
    let prefix = work.join("extracted");
    let mut cmd = reader.command();
    cmd.args([
        "--log-level",
        "2",
        "--check-complete",
        "--check-end",
        "--read-ess",
        "--mca-detail",
        "-i",
        "--info-format",
        "xml",
        "--ess-out",
    ])
    .arg(&prefix)
    .arg(&source_snapshot);
    let xml = reader.run(&mut cmd, 1 << 20, 180)?;
    let tc = op::tc_string(foreign.timecode);
    let sdk = op::wire::sdk_tracks(&xml, foreign.count as usize, &tc, foreign.track_ids)?;
    let v = work.join("extracted_v0.raw");
    let l = work.join("extracted_a0.raw");
    let r = work.join("extracted_a1.raw");
    let vb = foreign.count * VC3 as u64;
    op::read_guarded(&v, None, false, Some((&foreign.vc3_sha256, vb)), vb)?;
    let lh = sha256_hex(&foreign.left);
    let rh = sha256_hex(&foreign.right);
    op::read_guarded(
        &l,
        None,
        false,
        Some((&lh, foreign.left.len() as u64)),
        foreign.left.len() as u64,
    )?;
    op::read_guarded(
        &r,
        None,
        false,
        Some((&rh, foreign.right.len() as u64)),
        foreign.right.len() as u64,
    )?;
    let mut vc = op::open_regular(&v)?;
    let mut coded = vec![0u8; VC3];
    let picture = st.path.join("picture.kimoyuv10");
    let mut plate = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&picture)
        .map_err(io)?;
    plate
        .write_all(&plate_header(foreign.count, foreign.timecode, sha)?)
        .map_err(io)?;
    let mut rows = Vec::new();
    for (i, row) in foreign.rows.iter().enumerate() {
        crate::guard::check();
        vc.read_exact(&mut coded).map_err(io)?;
        if sha256_hex(&coded) != row.vc3_sha256 {
            return Err("foreign OP1a SDK extracted coding unit differs before decode".into());
        }
        let one = work.join("frame.vc3");
        op::write_new(&one, &coded)?;
        let mut cmd = ff.command();
        cmd.args(["-nostdin", "-v", "error", "-f", "dnxhd", "-i"])
            .arg(&one)
            .args([
                "-map",
                "0:v:0",
                "-an",
                "-sn",
                "-dn",
                "-frames:v",
                "1",
                "-pix_fmt",
                "yuv422p10le",
                "-threads:v",
                "2",
                "-f",
                "rawvideo",
                "-",
            ]);
        let decoded = ff.run(&mut cmd, FRAME, 90)?;
        native_words(&decoded)?;
        let native_yuv10_sha256 = sha256_hex(&decoded);
        let mut cmd = ff.command();
        let t = format!("{:.2}", i as f64 / 25.);
        cmd.args(["-nostdin", "-v", "error", "-ss", &t, "-i"])
            .arg(&source_snapshot)
            .args([
                "-map",
                "0:v:0",
                "-an",
                "-sn",
                "-dn",
                "-frames:v",
                "1",
                "-pix_fmt",
                "yuv422p10le",
                "-threads:v",
                "2",
                "-f",
                "rawvideo",
                "-",
            ]);
        let indexed = ff.run(&mut cmd, FRAME, 90)?;
        if indexed != decoded {
            return Err("foreign OP1a actual container indexed decoded code raster differs from independently extracted original VC-3 unit".into());
        }
        plate.write_all(&decoded).map_err(io)?;
        op::remove(&one)?;
        rows.push(Unit {
            source_ordinal: i as u64,
            vc3_sha256: row.vc3_sha256.clone(),
            native_yuv10_sha256,
            fl_pcm24_sha256: row.fl_sha256.clone(),
            fr_pcm24_sha256: row.fr_sha256.clone(),
        });
    }
    if vc.read(&mut [0]).map_err(io)? != 0 {
        return Err("foreign OP1a extracted native coding unit count differs".into());
    }
    drop(vc);
    plate.sync_all().map_err(io)?;
    drop(plate);
    let (_, picture_sha256, actual) = op::read_guarded(&picture, None, false, None, MAX_PLATE)?;
    if actual != plate_bytes {
        return Err("foreign OP1a native decoded-code complete timed plate extent differs".into());
    }
    let (audio, pcm24_interleaved_sha256) = wav(&foreign.left, &foreign.right)?;
    let audio_sha256 = sha256_hex(&audio);
    let audio_bytes = audio.len() as u64;
    let audio_path = st.path.join("audio.wav");
    op::write_new(&audio_path, &audio)?;
    drop(audio);
    let binding = Binding {
        original_asset: String::new(),
        audio_asset: String::new(),
        profile: PROFILE.into(),
        role: ROLE.into(),
        frame_count: foreign.count,
        source_timecode_start_frame: foreign.timecode,
        source_track_ids: foreign.track_ids,
        original_mxf_sha256: foreign.sha256.clone(),
        original_mxf_bytes: foreign.bytes,
        picture_sha256,
        picture_bytes: plate_bytes,
        audio_sha256,
        audio_bytes,
        pcm24_interleaved_sha256,
        encoded_vc3_sha256: foreign.vc3_sha256.clone(),
        rows,
    };
    let (p, editable) = new_project(&st.path, record, binding)?;
    let binding = p
        .editorial
        .verified_op1a
        .values()
        .next()
        .ok_or("foreign OP1a editable native binding missing")?;
    let schema = crate::buildinfo::project_schema_version(&p);
    crate::buildinfo::validate_project_schema(&p, schema)?;
    #[derive(Serialize)]
    struct Saved<'a> {
        kimo: Option<Value>,
        #[serde(flatten)]
        project: &'a Project,
    }
    let mut created = None;
    let kimo = crate::buildinfo::saved_block_version(&mut created, schema);
    let doc = serde_json::to_vec_pretty(&Saved { kimo, project: &p }).map_err(|e| e.to_string())?;
    let project_sha = sha256_hex(&doc);
    op::write_new(&st.path.join("project.kimo"), &doc)?;
    let tools = json!({"bmx_reader":{"version":version,"sha256":reader.sha},"ffmpeg":{"version":fv,"sha256":ff.sha}});
    reader.finish()?;
    ff.finish()?;
    st.check()?;
    fs::remove_dir_all(&work).map_err(io)?;
    let receipt = json!({"schema":"kimo.verified-foreign-op1a-editable-source.1","original":"original.mxf","original_sha256":foreign.sha256,"original_bytes":foreign.bytes,
        "source_picture":{"profile":PROFILE,"material_and_file_source_timecode":tc,"timecode_frames_of_day":foreign.timecode,"drop_frame":false,"native_picture_track_id":foreign.track_ids[0],"rate":{"num":25,"den":1},"source_frame_count":foreign.count,"codec":"VC3 CID1235 DNxHD185x","physical_code_layout":"native planar yuv422p10le, legal co-sited","transfer":"explicit reviewed BT.1886 ideal-black signed power extension; no guessed scene ODT","source_domain":"reviewed display relative","chroma_reconstruction":"exact even co-sited samples and linear odd reconstruction, right edge replicate","rgba8_or_16_intermediate":false,"hidden_clipping":false},
        "source_audio":{"roles":["FL","FR"],"track_ids":[foreign.track_ids[1],foreign.track_ids[2]],"source_timecode_label_only":true,"invented_bwf_recording_reference":false,"sample_rate":48000,"sample_frames":foreign.count*AUDIO_FRAME as u64,"samples_per_picture_unit":AUDIO_FRAME,"FL_pcm24_sha256":lh,"FR_pcm24_sha256":rh,"source_pcm24_exact":true},
        "native_plate":"picture.kimoyuv10","picture_sha256":binding.picture_sha256,"picture_bytes":binding.picture_bytes,"audio":"audio.wav","audio_sha256":binding.audio_sha256,"audio_bytes":binding.audio_bytes,
        "record_start_frame":record,"record_out_exclusive_frame":record+foreign.count,"project":"project.kimo","project_sha256":project_sha,"project_schema":schema,"editable":editable,
        "physical":{"picture_klv_offsets":foreign.picture_klv_offsets,"body_partition_offsets":foreign.body_partition_offsets,"constant_edit_unit_bytes":op::wire::EDIT,"bounded_complete_metadata_graph_checked_before_sdk":true},"sdk":sdk,"trusted_tools":tools,"native_rows":binding.rows});
    let bytes = serde_json::to_vec_pretty(&receipt).map_err(|e| e.to_string())?;
    let manifest_sha = sha256_hex(&bytes);
    op::write_new(&st.path.join("manifest.json"), &bytes)?;
    op::read_guarded(&source, None, false, Some((sha, original_bytes)), MAX_MXF)?;
    for id in p.editorial.pinned_media.keys() {
        full_verify(&p, id)?;
    }
    st.check()?;
    package::sync_dir(&st.path)?;
    crate::guard::check();
    package::publish(&st.path, &dest)?;
    st.published = true;
    let synced = cfg!(unix)
        && package::sync_dir(
            dest.parent()
                .ok_or("OP1a source destination has no parent")?,
        )
        .is_ok();
    Ok(
        json!({"directory":dest,"project":dest.join("project.kimo"),"manifest":dest.join("manifest.json"),"manifest_sha256":manifest_sha,"project_sha256":project_sha,"project_schema":schema,"original":dest.join("original.mxf"),"native_plate":dest.join("picture.kimoyuv10"),"audio":dest.join("audio.wav"),"source_edit_units":foreign.count,"record_start_frame":record,"source_timecode":tc,"original_sha256":sha,"linked":true,"parent_directory_synced":synced,"project_changed":false}),
    )
}
pub fn commands() -> Vec<Command> {
    let mut cmds=vec![Command{name:"ingest_verified_foreign_op1a_source",mutates:false,description:"Admit a reviewed foreign 1080p25 VC-3 OP1a source into an editable linked picture/PCM project. Strict physical bounded KLV, primer, complete package graph, CBE index/RIP, exact VC3 CID1235, 10-bit legal co-sited BT709 and two physical mono PCM24 FL/FR shared-stereo MCA tracks before optional trusted BBC/FFmpeg decoding. Preserve immutable original full SHA, exact timecode label and complete native YUV10/PCM code inventory; native portable timed .kimoyuv10 plus exact 48k stereo PCM24 WAV, reviewed display-relative signed BT.1886 extension (no RGB8, inferred ODT or clamp), explicit record start, linked native editing, no overwrite.",
schema:obj(vec![("source_path",s("absolute reviewed foreign MXF source file")),("source_sha256",s("externally reviewed full original SHA-256")),("input_profile",json!({"type":"string","enum":[PROFILE]})),("audio_role",json!({"type":"string","enum":[ROLE]})),("record_start_frame",json!({"type":"integer","minimum":0,"maximum":MAX_RECORD-1})),("dest_dir",s("new absolute portable editable project directory")),("max_work_mib",json!({"type":"integer","minimum":192,"maximum":2048,"default":512}))],&["source_path","source_sha256","input_profile","audio_role","record_start_frame","dest_dir"]),run:ingest}];
    cmds.extend(dissolve::tools()); cmds
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(y: u16, cb: u16, cr: u16) -> Vec<u8> {
        let mut raw = Vec::with_capacity(FRAME);
        for (v, n) in [(y, PIX), (cb, PIX/2), (cr, PIX/2)] {
            for _ in 0..n { raw.extend_from_slice(&v.to_le_bytes()); }
        }
        raw
    }

    #[test]
    fn native_signed_yuv10_legal_words_preserve_rgb_excursions_and_cositing() {
        let mut raw = words(400, 128, 896);
        assert!(native_words(&raw).is_ok());
        // Next horizontal Cb sample is distinct; even luma is exact and the
        // odd luma interpolates those *physical* neighboring chroma samples.
        raw[2*(PIX+1)..2*(PIX+2)].copy_from_slice(&256u16.to_le_bytes());
        let mut out = Vec::with_capacity(PIX*4);
        develop(&raw, 0, &mut out).unwrap();
        assert_eq!(out.len(), PIX*4);
        let l = 336.0f64 / 876.;
        let r = l + 1.5748 * (384. / 896.);
        let blue = |cb: f64| { let b = l + 1.8556 * ((cb-512.)/896.); -(-b).powf(2.4) };
        assert_eq!(out[0], r.powf(2.4) as f32);
        assert_eq!(out[2], blue(128.) as f32);
        assert_eq!(out[6], blue(192.) as f32);
        assert_eq!(out[10], blue(256.) as f32);
        assert_eq!(out[(W-1)*4+2], blue(128.) as f32);
        assert!(out[0] > 1. && out[2] < 0.);
        assert!(out.chunks_exact(4).all(|p| p[3] == 1.));
        raw[..2].copy_from_slice(&63u16.to_le_bytes());
        assert!(native_words(&raw).is_err());
        assert!(native_words(&raw[..FRAME-1]).is_err());
    }

    #[test]
    fn native_exact_source_clock_header_and_row_identity_refuse_incomplete() {
        let hash = "12".repeat(32);
        let row = Unit { source_ordinal:0, vc3_sha256:hash.clone(), native_yuv10_sha256:hash.clone(), fl_pcm24_sha256:hash.clone(), fr_pcm24_sha256:hash.clone() };
        let mut b = Binding { original_asset:"orig".into(), audio_asset:"sound".into(), profile:PROFILE.into(), role:ROLE.into(), frame_count:1,
            source_timecode_start_frame:12345, source_track_ids:[1001,2001,2002], original_mxf_sha256:hash.clone(), original_mxf_bytes:1024,
            picture_sha256:hash.clone(), picture_bytes:HEADER as u64+FRAME as u64, audio_sha256:hash.clone(),
            audio_bytes:44+AUDIO_FRAME as u64*6, pcm24_interleaved_sha256:hash.clone(), encoded_vc3_sha256:hash.clone(), rows:vec![row] };
        assert!(b.validate().is_ok());
        let h = header(&b).unwrap(); assert_eq!(&h[..8], MAGIC); assert_eq!(&h[40..72], &[0x12;32]); assert_eq!(&h[72..], &[0;8]);
        assert_eq!(frame_int(7./25.).unwrap(),7); assert!(frame_int(7.5/25.).is_err());
        assert!(frame_int(f64::NAN).is_err()); assert!(plate_header(1,MAX_RECORD,&hash).is_err());
        b.rows[0].source_ordinal=1; assert!(b.validate().is_err()); b.rows[0].source_ordinal=0;
        b.audio_bytes-=1; assert!(b.validate().is_err()); b.audio_bytes+=1;
        b.source_track_ids=[1,2,2]; assert!(b.validate().is_err());
        b.source_track_ids=[1,2,3]; b.picture_sha256="unknown".into(); assert!(b.validate().is_err());
    }
}
