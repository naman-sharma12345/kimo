//! Verified native packed RGB10 DPX printing-density plate interchange.
//! Only an explicit reviewed scene-log profile is admitted. No FFmpeg RGB8
//! conversion, automatic scanner primaries, guessed densities or display ODT.
use super::kit::*;
use crate::{
    deps::{DepRecord, Sha256},
    effects::Frame,
    media_pins,
    model::{Asset, Audio, Clip, Project, Source, TimeMode, Track},
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, File, OpenOptions},
    io::Read,
    path::{Path, PathBuf},
    sync::Arc,
};

const SCHEMA: &str = "kimo.verified-dpx-density-sequence.1";
const HEADER: usize = 1664;
const MAX_HEADER: usize = 16 << 20;
const MAX_DIM: u32 = 4096;
const MAX_FILE: u64 = 256 << 20;
const MAX_TOTAL: u64 = 16 << 30;
const MAX_JSON: usize = 1 << 20;
const MAX_ROWS: usize = 512;
const MAX_FRAME: i64 = 1_000_000;
const DENSITY_STEP: f64 = 0.002;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Endian {
    Big,
    Little,
}
impl Endian {
    fn u16(self, b: &[u8], i: usize) -> u16 {
        let v = [b[i], b[i + 1]];
        match self {
            Self::Big => u16::from_be_bytes(v),
            Self::Little => u16::from_le_bytes(v),
        }
    }
    fn u32(self, b: &[u8], i: usize) -> u32 {
        let v = [b[i], b[i + 1], b[i + 2], b[i + 3]];
        match self {
            Self::Big => u32::from_be_bytes(v),
            Self::Little => u32::from_le_bytes(v),
        }
    }
    fn put16(self, b: &mut [u8], i: usize, v: u16) {
        b[i..i + 2].copy_from_slice(&match self {
            Self::Big => v.to_be_bytes(),
            Self::Little => v.to_le_bytes(),
        })
    }
    fn put32(self, b: &mut [u8], i: usize, v: u32) {
        b[i..i + 4].copy_from_slice(&match self {
            Self::Big => v.to_be_bytes(),
            Self::Little => v.to_le_bytes(),
        })
    }
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Header {
    endian: Endian,
    version: String,
    width: u32,
    height: u32,
    data_offset: u32,
    generic_bytes: u32,
    industry_bytes: u32,
    user_bytes: u32,
    row_padding: u32,
    image_padding: u32,
    // The DPX header's data-reference range is descriptive only; no scanner
    // exposure, primaries or calibration is inferred from these fields.
    reference_low_code: u32,
    reference_high_code: u32,
}
impl Header {
    fn parse(b: &[u8], len: u64) -> Result<Self, String> {
        if b.len() < HEADER || len < HEADER as u64 || len > MAX_FILE {
            return Err("DPX missing complete bounded generic header".into());
        }
        let e = match &b[..4] {
            b"SDPX" => Endian::Big,
            b"XPDS" => Endian::Little,
            _ => return Err("DPX magic must be SDPX or XPDS".into()),
        };
        let version = match &b[8..12] {
            b"V1.0" => "V1.0",
            b"V2.0" => "V2.0",
            _ => return Err("DPX requires V1.0 or V2.0".into()),
        };
        if b[12..16].iter().any(|v| *v != 0 && *v != b' ') {
            return Err("DPX version field has unsupported bytes".into());
        }
        if u64::from(e.u32(b, 16)) != len {
            return Err("DPX declared file length differs from complete actual file".into());
        }
        let data = e.u32(b, 4);
        let (generic, industry, user) = (e.u32(b, 24), e.u32(b, 28), e.u32(b, 32));
        let header_total = generic
            .checked_add(industry)
            .and_then(|n| n.checked_add(user))
            .ok_or("DPX header offset overflow")?;
        if generic != HEADER as u32
            || !matches!(industry, 0 | 384)
            || header_total > data
            || data as usize > MAX_HEADER
            || data as u64 >= len
        {
            return Err("DPX generic/industry/user header lengths or data offset conflict".into());
        }
        let (w, h) = (e.u32(b, 772), e.u32(b, 776));
        if e.u16(b, 768) != 0
            || e.u16(b, 770) != 1
            || !(1..=MAX_DIM).contains(&w)
            || !(1..=MAX_DIM).contains(&h)
        {
            return Err("DPX requires one bounded orientation-0 full RGB image element".into());
        }
        if e.u32(b, 780) != 0
            || b[800] != 50
            || b[803] != 10
            || e.u16(b, 804) != 1
            || e.u16(b, 806) != 0
            || e.u32(b, 808) != data
        {
            return Err("DPX requires unsigned RGB descriptor 50, 10-bit method-A filled uncompressed element at exact file image offset".into());
        }
        // Explicit printing-density / printing-density tags. A log or
        // unspecified video tag is not equivalent to this reviewed profile.
        if b[801] != 1 || b[802] != 1 {
            return Err("DPX requires explicit printing-density transfer and colorimetric descriptors (1,1)".into());
        }
        let (low, high) = (e.u32(b, 784), e.u32(b, 792));
        if !matches!((low, high), (0, 0) | (0, 1023) | (u32::MAX, u32::MAX)) {
            return Err(
                "DPX reference code range conflicts with reviewed full 10-bit profile".into(),
            );
        }
        let (rp, ip) = (e.u32(b, 812), e.u32(b, 816));
        if rp > 4096 || ip > 4096 {
            return Err("DPX unsupported line or image padding bound".into());
        }
        let row = u64::from(w) * 4 + u64::from(rp);
        let end = u64::from(data)
            .checked_add(
                row.checked_mul(u64::from(h))
                    .ok_or("DPX row extent overflow")?,
            )
            .and_then(|n| n.checked_add(u64::from(ip)))
            .ok_or("DPX payload extent overflow")?;
        if end != len {
            return Err(
                "DPX exact image payload extent conflicts with file length or row padding".into(),
            );
        }
        Ok(Self {
            endian: e,
            version: version.into(),
            width: w,
            height: h,
            data_offset: data,
            generic_bytes: generic,
            industry_bytes: industry,
            user_bytes: user,
            row_padding: rp,
            image_padding: ip,
            reference_low_code: low,
            reference_high_code: high,
        })
    }

    fn validate_descriptor(&self, len: u64) -> Result<(), String> {
        // Validate persisted descriptor with the same invariants as parsed
        // source, without manufacturing an artificial file header.
        let total = self
            .generic_bytes
            .checked_add(self.industry_bytes)
            .and_then(|v| v.checked_add(self.user_bytes));
        let end = u64::from(self.data_offset)
            .checked_add(
                (u64::from(self.width) * 4 + u64::from(self.row_padding))
                    .checked_mul(u64::from(self.height))
                    .ok_or("DPX persisted image extent overflow")?,
            )
            .and_then(|n| n.checked_add(u64::from(self.image_padding)));
        if !matches!(self.version.as_str(), "V1.0" | "V2.0")
            || !(1..=MAX_DIM).contains(&self.width)
            || !(1..=MAX_DIM).contains(&self.height)
            || self.generic_bytes != HEADER as u32
            || !matches!(self.industry_bytes, 0 | 384)
            || total.is_none_or(|n| n > self.data_offset)
            || self.data_offset as usize > MAX_HEADER
            || self.row_padding > 4096
            || self.image_padding > 4096
            || len > MAX_FILE
            || end != Some(len)
            || !matches!(
                (self.reference_low_code, self.reference_high_code),
                (0, 0) | (0, 1023) | (u32::MAX, u32::MAX)
            )
        {
            return Err("invalid reviewed DPX persisted physical descriptor".into());
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct LogProfile {
    source_gamut: usize,
    black_code: u16,
    white_code: u16,
    density_gamma: f64,
}
impl LogProfile {
    fn validate(&self) -> Result<(), String> {
        if self.source_gamut > 4
            || self.black_code >= self.white_code
            || self.white_code > 1023
            || !(0.1..=4.).contains(&self.density_gamma)
        {
            return Err("DPX requires explicit source gamut 0..4, black_code < white_code <=1023 and density_gamma 0.1..4".into());
        }
        Ok(())
    }
    fn linear(&self, code: u16) -> f64 {
        // Same relative printing density definition as Kimo's Cineon
        // converter: white maps to unity; the reference black is finite
        // positive, not a made-up subtracted scanner noise floor.
        10f64.powf(
            (f64::from(code) - f64::from(self.white_code)) * DENSITY_STEP / self.density_gamma,
        )
    }
    fn code(&self, linear: f64) -> Result<u16, String> {
        if !linear.is_finite() || linear <= 0. {
            return Err("DPX density encoding requires positive finite source-gamut scene values; no clipping/synthetic black".into());
        }
        let q = f64::from(self.white_code) + linear.log10() * self.density_gamma / DENSITY_STEP;
        nearest_code(q)
    }
}
fn nearest_code(q: f64) -> Result<u16, String> {
    if !q.is_finite() {
        return Err("DPX density code coordinate is not finite".into());
    }
    // A tiny explicit refusal band around a half-code boundary avoids
    // deciding a mathematical tie from transcendental F64 rounding alone.
    // No clamping: legal nearest cells alone are representable.
    let frac = q - q.floor();
    if (frac - 0.5).abs() <= 1e-10 {
        return Err("DPX density code lies at an ambiguous half-code boundary; explicitly normalize rather than approximate tie".into());
    }
    let n = q.round_ties_even();
    if !(0. ..=1023.).contains(&n) {
        return Err(
            "DPX density value outside representable 10-bit code cells; no implicit clipping"
                .into(),
        );
    }
    Ok(n as u16)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Rate {
    num: i64,
    den: i64,
}
impl Rate {
    fn of(p: &Project) -> Result<Self, String> {
        let r = crate::ext::reel_edl::exact_rate(p.fps)?;
        if p.fps != r.num as f64 / r.den as f64 {
            return Err("DPX requires an exact canonical project record rate".into());
        }
        Ok(Self {
            num: r.num,
            den: r.den,
        })
    }
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Binding {
    header: Header,
    profile: LogProfile,
    rate: Rate,
    source_frame: i64,
    original_bytes: u64,
    original_sha256: String,
    native_rgb10_u16le_sha256: String,
}
impl Binding {
    fn validate(&self) -> Result<(), String> {
        self.header.validate_descriptor(self.original_bytes)?;
        self.profile.validate()?;
        if !(0..MAX_FRAME).contains(&self.source_frame)
            || !hash_ok(&self.original_sha256)
            || !hash_ok(&self.native_rgb10_u16le_sha256)
        {
            return Err("invalid reviewed DPX original or native RGB10 digest".into());
        }
        Ok(())
    }
}

fn hash_ok(s: &str) -> bool {
    s.len() == 64
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}
fn open_regular(path: &Path) -> Result<File, String> {
    let m = fs::symlink_metadata(path).map_err(|e| e.to_string())?;
    if !m.is_file() || m.file_type().is_symlink() {
        return Err("DPX reviewed member must be regular nonsymlink file".into());
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if m.file_attributes() & 0x400 != 0 {
            return Err("DPX reviewed member refuses reparse input".into());
        }
    }
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options.custom_flags(0x00200000);
    }
    let f = options.open(path).map_err(|e| e.to_string())?;
    if !f.metadata().map_err(|e| e.to_string())?.is_file() {
        return Err("DPX source open handle not regular".into());
    }
    Ok(f)
}
fn read_exact(
    path: &Path,
    bytes: u64,
    sha: &str,
    bound: u64,
) -> Result<(Vec<u8>, crate::proxy::Fingerprint), String> {
    if bytes == 0 || bytes > bound || !hash_ok(sha) {
        return Err("DPX reviewed file byte/hash identity invalid or beyond bound".into());
    }
    let before = crate::proxy::stamp(path)?;
    if before.bytes != bytes {
        return Err("DPX original reviewed byte count differs".into());
    }
    let mut f = open_regular(path)?;
    if f.metadata().map_err(|e| e.to_string())?.len() != bytes {
        return Err("DPX source changed during immutable open".into());
    }
    let n = usize::try_from(bytes).map_err(|_| "DPX bounded allocation overflow")?;
    crate::resource_limits::reserve(n)?;
    let mut raw = Vec::new();
    raw.try_reserve_exact(n)
        .map_err(|_| "DPX immutable allocation refused")?;
    raw.resize(n, 0);
    let mut hash = Sha256::new();
    for block in raw.chunks_mut(65536) {
        crate::guard::check();
        f.read_exact(block)
            .map_err(|e| format!("DPX bounded read: {e}"))?;
        hash.update(block);
    }
    let mut extra = [0u8; 1];
    let actual = hash.finish_hex();
    if f.read(&mut extra).map_err(|e| e.to_string())? != 0
        || crate::proxy::stamp(path)? != before
        || actual != sha
    {
        return Err("DPX original full content identity changed or mismatched".into());
    }
    Ok((
        raw,
        crate::proxy::Fingerprint {
            stamp: before,
            sha256: actual,
        },
    ))
}

/// Strict reviewed layout probe for native still metadata/verified relink.
/// Generic unreviewed DPX formats can retain the historical fallback route.
pub(crate) fn native_size(path: &Path) -> Result<(u32, u32), String> {
    let mut f = open_regular(path)?;
    let len = f.metadata().map_err(|e| e.to_string())?.len();
    let mut h = [0u8; HEADER];
    f.read_exact(&mut h).map_err(|e| e.to_string())?;
    let h = Header::parse(&h, len)?;
    Ok((h.width, h.height))
}
fn decode(
    raw: &[u8],
    profile: &LogProfile,
    working: usize,
    limit: usize,
) -> Result<(Header, String, Frame), String> {
    profile.validate()?;
    if !matches!(working, 0 | 3) {
        return Err("DPX native replay requires Rec709 or ACEScg working gamut".into());
    }
    let h = Header::parse(raw, raw.len() as u64)?;
    let (w, height) = (h.width as usize, h.height as usize);
    let values = w
        .checked_mul(height)
        .and_then(|n| n.checked_mul(4))
        .ok_or("DPX working raster overflow")?;
    let working_bytes = values
        .checked_mul(4)
        .ok_or("DPX working allocation overflow")?;
    if working_bytes
        .checked_add(raw.len())
        .is_none_or(|n| n > limit)
    {
        return Err("DPX native source and FLOAT32 record exceed decode budget".into());
    }
    crate::resource_limits::reserve(working_bytes + 65536)?;
    let mut d = Vec::new();
    d.try_reserve_exact(values)
        .map_err(|_| "DPX working frame allocation refused")?;
    let curve = (0..=1023).map(|v| profile.linear(v)).collect::<Vec<_>>();
    let mat = crate::color::managed::conversion(profile.source_gamut, working);
    let mut hash = Sha256::new();
    let mut block = Vec::with_capacity(65538);
    let start = h.data_offset as usize;
    let declared = h.generic_bytes as usize + h.industry_bytes as usize + h.user_bytes as usize;
    if raw[declared..start].iter().any(|&b| b != 0) {
        return Err("DPX undeclared alignment gap must be zero in reviewed profile".into());
    }
    let stride = w * 4 + h.row_padding as usize;
    for y in 0..height {
        crate::guard::check();
        let off = start + y * stride;
        for x in 0..w {
            let word = h.endian.u32(raw, off + x * 4);
            if word & 3 != 0 {
                return Err("DPX method-A filled low padding bits must be zero".into());
            }
            let codes = [
                (word >> 22) as u16,
                ((word >> 12) & 1023) as u16,
                ((word >> 2) & 1023) as u16,
            ];
            for c in codes {
                block.extend(c.to_le_bytes());
            }
            if block.len() >= 65536 {
                hash.update(&block);
                block.clear();
            }
            let color = crate::color::managed::mv(mat, codes.map(|c| curve[c as usize]));
            if color
                .iter()
                .any(|v| !v.is_finite() || v.abs() > f64::from(f32::MAX))
            {
                return Err("DPX decoded working scene RGB overflow".into());
            }
            d.extend([color[0] as f32, color[1] as f32, color[2] as f32, 1.]);
        }
        if raw[off + w * 4..off + stride].iter().any(|&b| b != 0) {
            return Err("DPX reviewed row padding must be zero".into());
        }
    }
    if raw[start + height * stride..].iter().any(|&b| b != 0) {
        return Err("DPX reviewed image padding must be zero".into());
    }
    hash.update(&block);
    Ok((h, hash.finish_hex(), Frame { w, h: height, d }))
}

pub(crate) fn has_project(p: &Project) -> bool {
    !p.editorial.verified_dpx.is_empty()
}
/// Editorial locator formats cannot express the reviewed density-to-scene
/// interpretation. Scope strictly to the top-level clips that the requested
/// handoff would actually contain; source logs and native rendered outputs
/// remain available, as do unrelated selected-track and sound-only handoffs.
pub(crate) fn guard_editorial_handoff(p: &Project, name: &str, args: &Value) -> Result<(), String> {
    if !has_project(p) {
        return Ok(());
    }
    let selected = match name {
        "export_edl" | "export_reel_edl" | "export_verified_otio" => {
            args.get("track_id").and_then(Value::as_str)
        }
        "export_timeline" => None,
        "export_aaf" => {
            if args.get("audio_post").and_then(Value::as_bool) == Some(true) {
                return Ok(());
            }
            let omf = args
                .get("format")
                .and_then(Value::as_str)
                .map(|f| f == "omf")
                .unwrap_or_else(|| {
                    args.get("path")
                        .and_then(Value::as_str)
                        .is_some_and(|x| x.to_ascii_lowercase().ends_with(".omf"))
                });
            if omf {
                return Ok(());
            }
            None
        }
        // Linked verified OTIO only exports explicitly named existing
        // linked-media groups; a bound zero-duration DPX still cannot be a
        // member of that strict original movie profile.
        _ => return Ok(()),
    };
    if p.tracks
        .iter()
        .filter(|t| selected.is_none_or(|id| id == t.id))
        .flat_map(|t| &t.clips)
        .any(|c| binding(p, c).is_some())
    {
        return Err("editorial handoff cannot encode the verified DPX printing-density source interpretation; render a reviewed plate or choose an unrelated supported track".into());
    }
    Ok(())
}

pub(crate) fn binding<'a>(p: &'a Project, c: &Clip) -> Option<&'a Binding> {
    if let Source::Media { asset } = &c.source {
        p.editorial.verified_dpx.get(asset)
    } else {
        None
    }
}
pub(crate) fn signature(p: &Project, c: &Clip) -> Option<String> {
    binding(p, c).map(|b| {
        format!(
            "{}:{}",
            crate::deps::sha256_hex(
                &serde_json::to_vec(b).expect("validated DPX binding serializes")
            ),
            p.color_pipeline.working_gamut
        )
    })
}
pub(crate) fn inspect_asset(p: &Project, asset: &str) -> Option<Value> {
    p.editorial.verified_dpx.get(asset).map(|b|json!({"source_gamut":b.profile.source_gamut,"source_transfer":"explicit_printing_density_log","profile":b.profile,
        "native_pixel_format":"packed_rgb10_method_a","byte_order":b.header.endian,"native_rgb10_u16le_sha256":b.native_rgb10_u16le_sha256,
        "source_domain":"declared_scene_relative","opaque":true,"display_transform_applied":false}))
}
fn admitted_project(p: &Project) -> Result<(), String> {
    let q = &p.color_pipeline;
    q.validate()?;
    if !q.enabled
        || !q.linear_resample
        || !p.v10()
        || q.is_reference_display_master()
        || !matches!(q.working_gamut, 0 | 3)
    {
        return Err("verified DPX requires current managed scene-linear native resample and Rec709/ACEScg working gamut; no display fallback".into());
    }
    Ok(())
}
pub(crate) fn validate_project(p: &Project) -> Result<(), String> {
    if !has_project(p) {
        return Ok(());
    }
    admitted_project(p)?;
    let rate = Rate::of(p)?;
    media_pins::validate(p)?;
    if p.editorial.verified_dpx.len() > 4096 {
        return Err("too many verified DPX originals".into());
    }
    for (id, b) in &p.editorial.verified_dpx {
        b.validate()?;
        let a = p.assets.get(id).ok_or("verified DPX asset missing")?;
        let pin = p
            .editorial
            .pinned_media
            .get(id)
            .ok_or("verified DPX original needs matching full media pin")?;
        if a.id != *id
            || pin.extension != "dpx"
            || pin.sha256 != b.original_sha256
            || pin.bytes != b.original_bytes
            || (a.width, a.height) != (b.header.width, b.header.height)
            || a.duration != 0.
            || a.fps != 25.
            || (p.width, p.height) != (b.header.width, b.header.height)
            || b.rate != rate
        {
            return Err("verified DPX source pin/raster or exact record clock differs".into());
        }
    }
    fn nested(p: &Project, c: &Clip) -> bool {
        binding(p, c).is_some()
            || matches!(&c.source,Source::Precomp{tracks,..} if tracks.iter().flat_map(|t|&t.clips).any(|c|nested(p,c)))
    }
    if p.editorial
        .sequences
        .values()
        .any(|s| s.tracks.iter().flat_map(|t| &t.clips).any(|c| nested(p, c)))
        || p.editorial
            .sequence_versions
            .values()
            .flat_map(|v| v.values())
            .any(|v| {
                v.sources
                    .values()
                    .any(|s| s.tracks.iter().flat_map(|t| &t.clips).any(|c| nested(p, c)))
            })
        || p.editorial
            .multicams
            .values()
            .any(|m| m.angles.iter().any(|c| nested(p, c)))
    {
        return Err(
            "verified DPX does not admit nested/canonical/multicam source consumption".into(),
        );
    }
    let ids: BTreeSet<&str> = p
        .tracks
        .iter()
        .flat_map(|t| &t.clips)
        .filter(|c| binding(p, c).is_some())
        .map(|c| c.id.as_str())
        .collect();
    if p.occluders.values().any(|o| ids.contains(o.src.as_str()))
        || p.links
            .iter()
            .any(|l| ids.contains(l.driver_clip_id.as_str()))
    {
        return Err("verified DPX cannot be a live layer source or adaptive occluder".into());
    }
    for c in p.tracks.iter().flat_map(|t| &t.clips) {
        if c.parent.as_deref().is_some_and(|id| ids.contains(id))
            || crate::model::clip_refs(c)
                .iter()
                .any(|(_, id)| ids.contains(id.as_str()))
            || c.effects
                .iter()
                .any(|e| e.strings.values().any(|id| ids.contains(id.as_str())))
        {
            return Err(
                "verified DPX cannot be an unreviewed layer-reference, matte or parent source"
                    .into(),
            );
        }
        if binding(p, c).is_some() {
            if c.props.contains_key("input_gamut")
                || c.props.contains_key("input_transfer")
                || crate::reframe::active(c)
                || crate::ext::flat_exr_aux::bound(c)
                || c.props
                    .get("audio_only")
                    .is_some_and(|v| v.base != 0. || !v.keys.is_empty() || !v.expr.is_empty())
            {
                return Err("verified DPX source interpretation is explicit; generic input-color override, reframe, registered EXR or audio-only route refused".into());
            }
        } else if nested(p, c) {
            return Err("verified DPX nested source consumption refused".into());
        }
    }
    Ok(())
}
/// An already-bound DPX member is checked by the strict native profile,
/// never the generic still whitelist. The caller supplies the actually
/// resolved original or a candidate verified relink member. Verify full
/// physical and canonical code identity before permitting this exception.
pub(crate) fn inspect_reviewed_member(
    p: &Project,
    asset: &Asset,
    path: &Path,
) -> Result<bool, String> {
    let Some(b) = p.editorial.verified_dpx.get(&asset.id) else {
        return Ok(false);
    };
    b.validate()?;
    let pin = p.editorial.pinned_media.get(&asset.id).ok_or("verified DPX original pin missing")?;
    if pin.extension != "dpx" || pin.sha256 != b.original_sha256 || pin.bytes != b.original_bytes
        || (asset.width, asset.height) != (b.header.width, b.header.height)
        || asset.duration != 0. || asset.fps != 25.
        || path.extension().and_then(|v| v.to_str()).is_none_or(|v| !v.eq_ignore_ascii_case("dpx"))
    {
        return Err("verified DPX original member metadata differs from reviewed binding".into());
    }
    let (raw, _) = read_exact(path, b.original_bytes, &b.original_sha256, MAX_FILE)?;
    let budget = usize::try_from(crate::resource_limits::current().memory_bytes).unwrap_or(usize::MAX);
    let (h, hash, _) = decode(&raw, &b.profile, p.color_pipeline.working_gamut, budget)?;
    if h != b.header || hash != b.native_rgb10_u16le_sha256 {
        return Err("verified DPX actual member header/native RGB10 words differ from reviewed identity".into());
    }
    Ok(true)
}

pub(crate) fn decode_bound(
    p: &Project,
    c: &Clip,
    path: &str,
    limit: usize,
) -> Result<Frame, String> {
    let b = binding(p, c).ok_or("missing verified DPX source binding")?;
    let Source::Media { asset } = &c.source else {
        return Err("verified DPX clip source missing".into());
    };
    let a = p.assets.get(asset).ok_or("verified DPX asset missing")?;
    if media_pins::resolved_original(p, a)?
        != Path::new(path).canonicalize().map_err(|e| e.to_string())?
    {
        return Err("verified DPX requires actual original source pathname, no proxy".into());
    }
    let (raw, _) = read_exact(
        Path::new(path),
        b.original_bytes,
        &b.original_sha256,
        MAX_FILE,
    )?;
    let (h, hash, frame) = decode(&raw, &b.profile, p.color_pipeline.working_gamut, limit)?;
    if h != b.header || hash != b.native_rgb10_u16le_sha256 {
        return Err(
            "verified DPX actual header/native RGB10 words differ from reviewed identity".into(),
        );
    }
    Ok(frame)
}
/// Fresh full source checks immediately before publishing or reusing an
/// exact prepared picture. Unplaced originals remain offline-capable.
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
            Source::Media { asset } if p.editorial.verified_dpx.contains_key(asset) => Some(asset),
            _ => None,
        })
        .collect::<BTreeSet<_>>();
    for id in ids {
        // Full uncached pin fingerprint, not the warm-cache stamp.
        media_pins::verify_asset(p, id)?;
    }
    Ok(())
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Row {
    frame: i64,
    file: String,
    bytes: u64,
    sha256: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    native_rgb10_u16le_sha256: Option<String>,
}
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    schema: String,
    width: u32,
    height: u32,
    rate: Rate,
    first_frame: i64,
    profile: LogProfile,
    frames: Vec<Row>,
}
impl Manifest {
    fn validate(&self) -> Result<(), String> {
        self.profile.validate()?;
        if self.schema != SCHEMA
            || !(1..=MAX_DIM).contains(&self.width)
            || !(1..=MAX_DIM).contains(&self.height)
            || !(1..=MAX_ROWS).contains(&self.frames.len())
            || self.first_frame < 0
            || self
                .first_frame
                .checked_add(self.frames.len() as i64)
                .is_none_or(|n| n > MAX_FRAME)
        {
            return Err("invalid verified DPX manifest schema/raster/frame inventory".into());
        }
        let mut names = BTreeSet::new();
        let mut total = 0u64;
        for (i, row) in self.frames.iter().enumerate() {
            if row.frame != self.first_frame + i as i64
                || !safe_name(&row.file)
                || !names.insert(row.file.clone())
                || row.bytes < HEADER as u64
                || row.bytes > MAX_FILE
                || !hash_ok(&row.sha256)
                || row
                    .native_rgb10_u16le_sha256
                    .as_ref()
                    .is_some_and(|s| !hash_ok(s))
            {
                return Err(
                    "verified DPX manifest missing/duplicate/malformed source frame or digest"
                        .into(),
                );
            }
            total = total
                .checked_add(row.bytes)
                .filter(|n| *n <= MAX_TOTAL)
                .ok_or("verified DPX manifest total source byte limit exceeded")?;
        }
        Ok(())
    }
}
fn safe_name(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 255
        && !s.contains(['/', '\\', '%', '\0'])
        && !s.chars().any(char::is_control)
        && s.to_ascii_lowercase().ends_with(".dpx")
}
fn directory(s: &str) -> Result<PathBuf, String> {
    let p = Path::new(s);
    if !p.is_absolute() || s.len() > 4096 {
        return Err("verified DPX requires explicit absolute local directory".into());
    }
    let m = fs::symlink_metadata(p).map_err(|e| e.to_string())?;
    if !m.is_dir() || m.file_type().is_symlink() {
        return Err("verified DPX input must be a real directory".into());
    }
    p.canonicalize().map_err(|e| e.to_string())
}
fn member(root: &Path, name: &str) -> Result<PathBuf, String> {
    let p = root.join(name);
    let m =
        fs::symlink_metadata(&p).map_err(|e| format!("missing DPX original member {name}: {e}"))?;
    if !m.is_file() || m.file_type().is_symlink() {
        return Err("verified DPX member must be regular nonsymlink".into());
    }
    let p = p.canonicalize().map_err(|e| e.to_string())?;
    if p.parent() != Some(root) {
        return Err("verified DPX member escapes sequence directory".into());
    }
    Ok(p)
}
fn register(
    p: &mut Project,
    path: &Path,
    b: Binding,
    fp: &crate::proxy::Fingerprint,
    start: i64,
) -> Result<(String, Arc<Clip>), String> {
    let name = path
        .to_str()
        .ok_or("DPX original path not UTF8")?
        .to_owned();
    if p.deps.as_ref().is_some_and(|d| d.contains_key(&name)) {
        return Err("DPX original path already has dependency evidence".into());
    }
    let aid = p.gen_id("asset");
    let cid = p.gen_id("clip");
    let a = Asset {
        id: aid.clone(),
        path: name.clone(),
        width: b.header.width,
        height: b.header.height,
        duration: 0.,
        fps: 25.,
        origin: None,
        hash: None,
        kind: None,
        bin: None,
    };
    let pin = media_pins::make_pin(&a, fp)?;
    p.deps.get_or_insert_with(Default::default).insert(
        name.clone(),
        DepRecord {
            kind: "image".into(),
            rel_path: name.clone(),
            abs_hint: name,
            size: b.original_bytes,
            sha256: b.original_sha256.clone(),
            hash_mode: "full".into(),
            status: "ok".into(),
            ..Default::default()
        },
    );
    p.editorial.pinned_media.insert(aid.clone(), pin);
    p.editorial.verified_dpx.insert(aid.clone(), b);
    p.assets.insert(aid.clone(), a);
    let mut audio = Audio::default();
    audio.mute = true;
    let c = Clip {
        id: cid,
        source: Source::Media { asset: aid.clone() },
        start: start as f64 / p.fps,
        duration: 1. / p.fps,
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
fn only(a: &Value, keys: &[&str]) -> Result<(), String> {
    if a.as_object()
        .is_none_or(|m| m.keys().any(|k| !keys.contains(&k.as_str())))
    {
        return Err("unknown verified DPX command argument".into());
    }
    Ok(())
}
fn ingest(ss: &mut Session, a: &Value) -> Result<Value, String> {
    only(
        a,
        &[
            "directory",
            "manifest_sha256",
            "track_id",
            "record_start_frame",
            "dry_run",
        ],
    )?;
    let p = &ss.project;
    admitted_project(p)?;
    media_pins::validate(p)?;
    let root = directory(str_arg(a, "directory")?)?;
    let mp = member(&root, "manifest.json")?;
    let bytes = crate::proxy::stamp(&mp)?.bytes;
    let digest = str_arg(a, "manifest_sha256")?;
    let (raw, _) = read_exact(&mp, bytes, digest, MAX_JSON as u64)?;
    let m: Manifest =
        serde_json::from_slice(&raw).map_err(|e| format!("invalid verified DPX manifest: {e}"))?;
    m.validate()?;
    let start = a["record_start_frame"]
        .as_i64()
        .filter(|n| *n >= 0 && *n + (m.frames.len() as i64) <= MAX_FRAME)
        .ok_or("verified DPX record_start_frame outside bounded clock")?;
    if Rate::of(p)? != m.rate || (p.width, p.height) != (m.width, m.height) {
        return Err("verified DPX sequence needs exact matching record rate and canvas".into());
    }
    let tid = str_arg(a, "track_id")?;
    let t = p
        .tracks
        .iter()
        .find(|t| t.id == tid)
        .ok_or("unknown DPX destination track")?;
    if t.locked
        || crate::model::effective_mute(&p.tracks, t)
        || !t.clips.is_empty()
        || p.editorial.captions.values().any(|g| g.track_id == tid)
        || p.editorial.multicams.values().any(|g| g.track_id == tid)
    {
        return Err(
            "verified DPX requires empty active unlocked ordinary picture destination track".into(),
        );
    }
    p.next_id
        .checked_add(2 * m.frames.len() as u64)
        .ok_or("DPX sequence ID counter overflow")?;
    crate::resource_limits::reserve(m.frames.len().saturating_mul(8192))?;
    let mut candidate = p.clone();
    let mut clips = Vec::new();
    let mut receipts = Vec::new();
    let mut files = Vec::new();
    let existing = p
        .assets
        .values()
        .map(|a| p.resolve(&a.path))
        .collect::<BTreeSet<_>>();
    let budget =
        usize::try_from(crate::resource_limits::current().memory_bytes).unwrap_or(usize::MAX);
    let mut paths = BTreeSet::new();
    for (i, row) in m.frames.iter().enumerate() {
        let path = member(&root, &row.file)?;
        if existing.contains(path.to_str().ok_or("DPX path not UTF8")?)
            || !paths.insert(path.clone())
        {
            return Err(
                "verified DPX original already belongs to an asset or repeats a physical member"
                    .into(),
            );
        }
        let (raw, fp) = read_exact(&path, row.bytes, &row.sha256, MAX_FILE)?;
        let (h, hash, frame) = decode(&raw, &m.profile, p.color_pipeline.working_gamut, budget)?;
        if (h.width, h.height) != (m.width, m.height)
            || row
                .native_rgb10_u16le_sha256
                .as_ref()
                .is_some_and(|v| v != &hash)
        {
            return Err(
                "verified DPX original geometry or native RGB10 code inventory differs".into(),
            );
        }
        let fhash = crate::ext::verified_exr_sequence::hash_frame(&frame);
        let b = Binding {
            header: h,
            profile: m.profile.clone(),
            rate: m.rate,
            source_frame: row.frame,
            original_bytes: row.bytes,
            original_sha256: row.sha256.clone(),
            native_rgb10_u16le_sha256: hash.clone(),
        };
        let record = start + i as i64;
        let (id, clip) = register(&mut candidate, &path, b, &fp, record)?;
        receipts.push(json!({"source_frame":row.frame,"record_frame":record,"original_file":row.file,"original_sha256":row.sha256,
            "native_rgb10_u16le_sha256":hash,"working_rgba_f32le_sha256":fhash,"asset_id":id,"clip_id":clip.id}));
        files.push(path);
        clips.push(clip);
    }
    candidate
        .tracks
        .iter_mut()
        .find(|t| t.id == tid)
        .ok_or("DPX destination track disappeared")?
        .clips
        .extend(clips);
    validate_project(&candidate)?;
    crate::guard::check_project(&candidate, crate::guard::limits())?;
    for (path, row) in files.iter().zip(&m.frames) {
        let fp = crate::proxy::fingerprint(path)?;
        if fp.sha256 != row.sha256 || fp.stamp.bytes != row.bytes {
            return Err("DPX original changed before verified transaction disposition".into());
        }
    }
    let fp = crate::proxy::fingerprint(&mp)?;
    if fp.sha256 != digest || fp.stamp.bytes != bytes {
        return Err("DPX manifest changed before verified transaction disposition".into());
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
        json!({"dry_run":dry,"no_history":dry,"verified_manifest_sha256":digest,"manifest":m,"track_id":tid,"record_start_frame":start,
        "record_out_exclusive_frame":start+receipts.len() as i64,"frames":receipts,"decoded_domain":"working_scene_linear","unsigned_rgb_intermediate":false}),
    )
}

/// Exact portable DPX method-A writer. Header fields that do not describe
/// the new raster (camera, scanner, film stock, timecode, reference density
/// quantities) remain unspecified, never synthesized from a timeline.
fn encode(
    frame: &Frame,
    working: usize,
    profile: &LogProfile,
    e: Endian,
) -> Result<(Vec<u8>, String), String> {
    profile.validate()?;
    let (w, h) = (frame.w, frame.h);
    if !(1..=MAX_DIM as usize).contains(&w)
        || !(1..=MAX_DIM as usize).contains(&h)
        || frame.d.len() != w * h * 4
    {
        return Err("DPX output requires bounded complete full record raster".into());
    }
    let len = HEADER
        .checked_add(
            w.checked_mul(h)
                .and_then(|v| v.checked_mul(4))
                .ok_or("DPX output raster size overflow")?,
        )
        .ok_or("DPX output length overflow")?;
    crate::resource_limits::reserve(len + 65536)?;
    let mut data = Vec::new();
    data.try_reserve_exact(len)
        .map_err(|_| "DPX output allocation refused")?;
    data.resize(len, 0);
    data[..4].copy_from_slice(match e {
        Endian::Big => b"SDPX",
        Endian::Little => b"XPDS",
    });
    e.put32(&mut data, 4, HEADER as u32);
    data[8..12].copy_from_slice(b"V2.0");
    e.put32(&mut data, 16, len as u32);
    e.put32(&mut data, 24, HEADER as u32);
    // generic header length, no invented industry/user metadata.
    e.put16(&mut data, 768, 0);
    e.put16(&mut data, 770, 1);
    e.put32(&mut data, 772, w as u32);
    e.put32(&mut data, 776, h as u32);
    for at in [784, 788, 792, 796] {
        e.put32(&mut data, at, u32::MAX);
    }
    data[800..804].copy_from_slice(&[50, 1, 1, 10]);
    e.put16(&mut data, 804, 1);
    e.put16(&mut data, 806, 0);
    e.put32(&mut data, 808, HEADER as u32);
    let mat = crate::color::managed::conversion(working, profile.source_gamut);
    let mut hash = Sha256::new();
    let mut block = Vec::with_capacity(65538);
    for (i, p) in frame.d.chunks_exact(4).enumerate() {
        if i % 16384 == 0 {
            crate::guard::check();
        }
        if p[3] != 1. || !p[..3].iter().all(|v| v.is_finite()) {
            return Err(
                "DPX output requires finite opaque scene-linear pixels, no alpha discard".into(),
            );
        }
        let rgb =
            crate::color::managed::mv(mat, [f64::from(p[0]), f64::from(p[1]), f64::from(p[2])]);
        let mut code = [0u16; 3];
        for k in 0..3 {
            code[k] = profile
                .code(rgb[k])
                .map_err(|err| format!("DPX output pixel {}, channel {k}: {err}", i))?;
            block.extend(code[k].to_le_bytes());
        }
        if block.len() >= 65536 {
            hash.update(&block);
            block.clear();
        }
        let word =
            (u32::from(code[0]) << 22) | (u32::from(code[1]) << 12) | (u32::from(code[2]) << 2);
        e.put32(&mut data, HEADER + i * 4, word);
    }
    hash.update(&block);
    Ok((data, hash.finish_hex()))
}

struct Stage(PathBuf);
impl Drop for Stage {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
fn stage(dest: &Path) -> Result<Stage, String> {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let parent = dest
        .parent()
        .ok_or("DPX output requires destination parent")?;
    for _ in 0..64 {
        let p = parent.join(format!(
            ".kimo-native-dpx-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let mut builder = fs::DirBuilder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        match builder.create(&p) {
            Ok(()) => return Ok(Stage(p)),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e.to_string()),
        }
    }
    Err("could not create private DPX staging directory".into())
}
fn write_bytes(path: &Path, data: &[u8]) -> Result<String, String> {
    use std::io::Write;
    let mut f = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .map_err(|e| e.to_string())?;
    f.write_all(data)
        .and_then(|_| f.sync_all())
        .map_err(|e| e.to_string())?;
    drop(f);
    let sha = crate::deps::sha256_hex(data);
    let fp = crate::proxy::fingerprint(path)?;
    if fp.sha256 != sha || fp.stamp.bytes != data.len() as u64 {
        return Err("staged DPX physical write verification failed".into());
    }
    Ok(sha)
}
fn export_sequence(ss: &mut Session, a: &Value) -> Result<Value, String> {
    use crate::ext::verified_project_package as package;
    only(
        a,
        &[
            "output_dir",
            "start_frame",
            "frame_count",
            "profile",
            "byte_order",
            "max_output_mib",
        ],
    )?;
    let p = &ss.project;
    admitted_project(p)?;
    validate_project(p)?;
    let profile: LogProfile = serde_json::from_value(
        a.get("profile")
            .cloned()
            .ok_or("DPX output requires explicit density profile")?,
    )
    .map_err(|e| format!("invalid DPX output profile: {e}"))?;
    profile.validate()?;
    let endian: Endian = serde_json::from_value(
        a.get("byte_order")
            .cloned()
            .ok_or("DPX output requires explicit byte_order")?,
    )
    .map_err(|e| format!("invalid DPX byte order: {e}"))?;
    let rate = Rate::of(p)?;
    let start = a["start_frame"]
        .as_i64()
        .filter(|n| *n >= 0 && *n < MAX_FRAME)
        .ok_or("DPX start_frame outside bounded record clock")?;
    let count = a["frame_count"]
        .as_u64()
        .filter(|n| (1..=MAX_ROWS as u64).contains(n))
        .ok_or("DPX output frame_count must be 1..512")? as usize;
    if start + count as i64 > MAX_FRAME
        || !(1..=MAX_DIM).contains(&p.width)
        || !(1..=MAX_DIM).contains(&p.height)
    {
        return Err("DPX output raster or exact record extent exceeds bound".into());
    }
    let cap = match a.get("max_output_mib") {
        None => 4096,
        Some(v) => v
            .as_u64()
            .filter(|n| (16..=16384).contains(n))
            .ok_or("DPX output max_output_mib must be 16..16384")?,
    } << 20;
    let per = u64::from(p.width) * u64::from(p.height) * 4 + HEADER as u64;
    let mut total = per
        .checked_mul(count as u64)
        .filter(|n| *n < cap && *n <= MAX_TOTAL)
        .ok_or("DPX output exact packed byte count exceeds cap")?;
    let dest = package::destination(str_arg(a, "output_dir")?)?;
    let st = stage(&dest)?;
    let budget =
        usize::try_from(crate::resource_limits::current().memory_bytes).unwrap_or(usize::MAX);
    let mut cache = crate::render::Cache::new();
    cache.export_mode = true;
    let mut rows = Vec::new();
    let mut receipts = Vec::new();
    for i in 0..count {
        crate::guard::check();
        let record = start + i as i64;
        let time = record as f64 * rate.den as f64 / rate.num as f64;
        crate::render::prepare_range(p, &mut cache, time, time)?;
        // Transparent evaluation, not an opaque black fallback on timeline gaps.
        let frame = crate::render::render_frame_opts(p, time, &cache, true)?;
        let (packed, word_hash) = encode(&frame, p.color_pipeline.working_gamut, &profile, endian)?;
        drop(frame);
        let name = format!("frame_{record:08}.dpx");
        let path = st.0.join(&name);
        let sha = write_bytes(&path, &packed)?;
        let len = packed.len() as u64;
        drop(packed);
        if len != per {
            return Err("staged DPX packed byte count disagrees with exact raster".into());
        }
        let (actual, _) = read_exact(&path, len, &sha, MAX_FILE)?;
        let (header, decoded_hash, decoded) =
            decode(&actual, &profile, p.color_pipeline.working_gamut, budget)?;
        if header.endian != endian || decoded_hash != word_hash {
            return Err("staged DPX code-word verification failed".into());
        }
        let working_sha = crate::ext::verified_exr_sequence::hash_frame(&decoded);
        rows.push(Row {
            frame: record,
            file: name.clone(),
            bytes: len,
            sha256: sha.clone(),
            native_rgb10_u16le_sha256: Some(word_hash.clone()),
        });
        receipts.push(json!({"record_frame":record,"file":name,"sha256":sha,"native_rgb10_u16le_sha256":word_hash,
            "redecoded_working_rgba_f32le_sha256":working_sha}));
    }
    let m = Manifest {
        schema: SCHEMA.into(),
        width: p.width,
        height: p.height,
        rate,
        first_frame: start,
        profile,
        frames: rows,
    };
    m.validate()?;
    let raw = serde_json::to_vec_pretty(&m).map_err(|e| e.to_string())?;
    total = total
        .checked_add(raw.len() as u64)
        .filter(|n| *n <= cap && *n <= MAX_TOTAL)
        .ok_or("DPX output manifest exceeds total byte cap")?;
    let manifest_hash = write_bytes(&st.0.join("manifest.json"), &raw)?;
    package::sync_dir(&st.0)?;
    crate::guard::check();
    crate::render::original_vfr::verify_used(p)?;
    crate::ext::flat_exr_aux::verify_crypto_project(p)?;
    package::publish(&st.0, &dest)?;
    let synced = cfg!(unix) && dest.parent().is_some_and(|p| package::sync_dir(p).is_ok());
    Ok(
        json!({"directory":dest,"manifest":dest.join("manifest.json"),"manifest_sha256":manifest_hash,
        "frames":receipts,"byte_order":endian,"bytes":total,"parent_directory_sync":synced,
        "encoded_transfer":"explicit_printing_density_log","display_transform_applied":false,"source_changed":false,"project_changed":false}),
    )
}

pub fn commands() -> Vec<Command> {
    vec![
      Command{name:"ingest_verified_dpx_sequence",mutates:true,description:"Atomically admit a reviewed native DPX RGB10 printing-density sequence. Requires an empty unlocked matching current-quality managed scene-linear track. Direct strict V1/V2 method-A filled packing, both byte orders, checked offsets/headers/zero padding, explicit printing-density tags and explicitly declared source gamut/black/white/gamma (not measured scanner calibration). Full original SHA and interleaved canonical RGB10 u16le digest per frame; direct native scene-relative working FLOAT32 source replay, no integer RGB8 intermediate, inferred primaries or display ODT. Exact source frame numbering and record rate, no original writes, dry-run supported.",
         schema:obj(vec![("directory",s("absolute local DPX sequence directory with manifest.json")),("manifest_sha256",s("externally reviewed exact manifest SHA-256")),("track_id",s("empty active unlocked ordinary picture track")),("record_start_frame",json!({"type":"integer","minimum":0,"maximum":MAX_FRAME-1})),("dry_run",json!({"type":"boolean"}))],&["directory","manifest_sha256","track_id","record_start_frame"]),run:ingest},
      Command{name:"export_verified_dpx_sequence",mutates:false,description:"Publish a bounded native 10-bit packed RGB method-A DPX V2.0 printing-density sequence from actual opaque working-scene-linear record frames. Explicit output source gamut and calibrated-relative density profile, chosen byte order, exact native code cells; reject transparent/nonpositive/signed/out-of-range values and ambiguous half-code boundaries rather than silently clamp or approximate. No display output transform, camera metadata invention, audio or overwrite. Reopen every written native physical code inventory and publish interoperable reviewed manifest for exact ingest.",
        schema:obj(vec![("output_dir",s("new absolute DPX directory")),("start_frame",json!({"type":"integer","minimum":0,"maximum":MAX_FRAME-1})),("frame_count",json!({"type":"integer","minimum":1,"maximum":MAX_ROWS})),("profile",json!({"type":"object","additionalProperties":false,"required":["source_gamut","black_code","white_code","density_gamma"],"properties":{"source_gamut":{"type":"integer","minimum":0,"maximum":4},"black_code":{"type":"integer","minimum":0,"maximum":1022},"white_code":{"type":"integer","minimum":1,"maximum":1023},"density_gamma":{"type":"number","minimum":0.1,"maximum":4}}})),("byte_order",json!({"type":"string","enum":["big","little"]})),("max_output_mib",json!({"type":"integer","minimum":16,"maximum":16384,"default":4096}))],&["output_dir","start_frame","frame_count","profile","byte_order"]),run:export_sequence}
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    fn profile() -> LogProfile {
        LogProfile {
            source_gamut: 0,
            black_code: 95,
            white_code: 685,
            density_gamma: 0.6,
        }
    }
    #[test]
    fn native_dpx_all_1024_codes_both_byte_orders_and_strict_representable_cells() {
        let profile = profile();
        let mut f = Frame::new(32, 32);
        for i in 0..1024 {
            f.d[i * 4..i * 4 + 4].copy_from_slice(&[
                profile.linear(i as u16) as f32,
                profile.linear((1023 - i) as u16) as f32,
                profile.linear((i * 17 % 1024) as u16) as f32,
                1.,
            ]);
        }
        let mut previous = None;
        for e in [Endian::Big, Endian::Little] {
            let (bytes, hash) = encode(&f, 0, &profile, e).unwrap();
            let (header, decoded_hash, d) = decode(&bytes, &profile, 0, 1 << 20).unwrap();
            assert_eq!(header.endian, e);
            assert_eq!(decoded_hash, hash);
            assert!(d
                .d
                .iter()
                .zip(&f.d)
                .all(|(a, b)| a.to_bits() == b.to_bits()));
            if let Some(old) = previous.as_ref() {
                assert_eq!(&hash, old);
            }
            previous = Some(hash);
            let mut bad = bytes.clone();
            bad[HEADER + if e == Endian::Big { 3 } else { 0 }] |= 1;
            assert!(decode(&bad, &profile, 0, 1 << 20)
                .err().unwrap()
                .contains("padding bits"));
        }
        assert_eq!(nearest_code(10.49).unwrap(), 10);
        assert_eq!(nearest_code(10.51).unwrap(), 11);
        assert!(nearest_code(10.5).is_err());
        assert!(nearest_code(-0.51).is_err());
        assert!(nearest_code(1023.51).is_err());
        assert!(profile.code(0.).is_err());
        assert!(profile.code(-1.).is_err());
    }
    #[test]
    fn reviewed_dpx_interpretation_diff_merge_and_handoff_are_fail_closed() {
        use crate::commands::dispatch;
        use std::sync::atomic::{AtomicU64, Ordering};
        static N: AtomicU64 = AtomicU64::new(0);
        let dir = std::env::temp_dir().join(format!(
            "kimo-dpx-editorial-audit-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&dir).unwrap();
        struct Cleanup(PathBuf);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                let _ = fs::remove_dir_all(&self.0);
            }
        }
        let _cleanup = Cleanup(dir.clone());
        let mut s = Session::new();
        s.project = Project::fresh(); // Match a current native MCP session, not legacy default.
        dispatch(
            &mut s,
            "project_set",
            &json!({"width":32,"height":32,"fps":25}),
        )
        .unwrap();
        dispatch(&mut s,"set_color_pipeline",&json!({"settings":{"enabled":true,"linear_resample":true,"working_gamut":0,"input_gamut":0,"input_transfer":0,"tone_map":false}})).unwrap();
        let tr = dispatch(
            &mut s,
            "add_track",
            &json!({"name":"Reviewed density picture"}),
        )
        .unwrap()["track_id"]
            .as_str()
            .unwrap()
            .to_owned();
        let other = dispatch(
            &mut s,
            "add_track",
            &json!({"name":"Unrelated picture track"}),
        )
        .unwrap()["track_id"]
            .as_str()
            .unwrap()
            .to_owned();
        let profile = profile();
        let mut f = Frame::new(32, 32);
        for px in f.d.chunks_exact_mut(4) {
            px.copy_from_slice(&[
                profile.linear(300) as f32,
                profile.linear(500) as f32,
                profile.linear(700) as f32,
                1.,
            ]);
        }
        let (bytes, hash) = encode(&f, 0, &profile, Endian::Big).unwrap();
        let digest = crate::deps::sha256_hex(&bytes);
        fs::write(dir.join("frame.dpx"), &bytes).unwrap();
        let manifest = Manifest {
            schema: SCHEMA.into(),
            width: 32,
            height: 32,
            rate: Rate::of(&s.project).unwrap(),
            first_frame: 0,
            profile,
            frames: vec![Row {
                frame: 0,
                file: "frame.dpx".into(),
                bytes: bytes.len() as u64,
                sha256: digest,
                native_rgb10_u16le_sha256: Some(hash),
            }],
        };
        let encoded = serde_json::to_vec(&manifest).unwrap();
        fs::write(dir.join("manifest.json"), &encoded).unwrap();
        let md = crate::deps::sha256_hex(&encoded);
        dispatch(
            &mut s,
            "ingest_verified_dpx_sequence",
            &json!({"directory":dir,"manifest_sha256":md,"track_id":tr,"record_start_frame":0}),
        )
        .unwrap();
        let base = s.project.clone();
        let mut changed = base.clone();
        changed
            .editorial
            .verified_dpx
            .values_mut()
            .next()
            .unwrap()
            .profile
            .black_code += 1;
        validate_project(&changed).unwrap();
        s.checkpoints.push(("density-base".into(), base.clone(), 0));
        s.checkpoints.push(("density-change".into(), changed, 0));
        let d = dispatch(
            &mut s,
            "project_diff",
            &json!({"a":"checkpoint:density-base","b":"checkpoint:density-change"}),
        )
        .unwrap();
        assert_eq!(d["identical"], false);
        assert_eq!(d["counts"]["changed"], 0);
        assert_eq!(d["editorial_changes"]["verified_dpx_interpretations"], true);
        assert_eq!(d["editorial_changes"]["managed_recorder_crossfades"], false);
        let old = serde_json::to_vec(&s.project).unwrap();
        let e=dispatch(&mut s,"project_merge",&json!({"base":"checkpoint:density-base","theirs":"checkpoint:density-change","dry_run":true})).unwrap_err();
        assert!(e.contains("differing verified DPX"), "{e}");
        assert_eq!(serde_json::to_vec(&s.project).unwrap(), old);
        assert!(
            dispatch(&mut s, "export_edl", &json!({"track_id":tr}))
                .unwrap_err()
                .contains("printing-density")
        );
        assert!(
            dispatch(
                &mut s,
                "export_timeline",
                &json!({"path":dir.join("unsupported.otio")})
            )
            .unwrap_err()
            .contains("printing-density")
        );
        assert!(!dir.join("unsupported.otio").exists());
        assert!(
            guard_editorial_handoff(&s.project, "export_edl", &json!({"track_id":other})).is_ok()
        );
        assert!(
            guard_editorial_handoff(&s.project, "export_aaf", &json!({"audio_post":true})).is_ok()
        );
        assert!(
            guard_editorial_handoff(&s.project, "export_aaf", &json!({"path":"sound.omf"})).is_ok()
        );
        assert!(guard_editorial_handoff(&s.project, "render_float_exr", &json!({})).is_ok());
        let clip = s.project.tracks.iter().find(|t| t.id == tr).unwrap().clips[0]
            .id
            .clone();
        dispatch(&mut s, "delete_clip", &json!({"clip_id":clip})).unwrap();
        assert!(has_project(&s.project));
        assert!(guard_editorial_handoff(&s.project, "export_timeline", &json!({})).is_ok());
    }
}
