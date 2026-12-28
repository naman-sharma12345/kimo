//! Explicit flat EXR AOV extraction. Channel names, parts and data windows
//! are independent. Never infer a color space, alpha convention or utility
//! channel's units from its name.
use exr::{block::reader::ChunksReader, error::Error, meta::attribute::SampleType, prelude::*};
use serde::Deserialize;
use serde_json::{json, Value};
use std::result::Result;
use std::{
    cell::Cell,
    fs::File,
    io::{self, BufReader, Read, Seek, SeekFrom},
    path::Path,
};

mod crypto;
pub(crate) use crypto::{registered_crypto, verify_crypto_shot_header, CryptoLayer};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    source_path: String,
    path: String,
    part_index: usize,
    channels: Channels,
    domain: Domain,
    alpha_mode: Option<Alpha>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Channels {
    r: String,
    g: String,
    b: String,
    a: Option<String>,
}

#[derive(Clone, Copy, PartialEq, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Domain {
    Color,
    Data,
}

#[derive(Clone, Copy, PartialEq, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Alpha {
    Straight,
    Associated,
}

fn invalid(message: &'static str) -> Error {
    Error::Invalid(message.into())
}
// The block reader parses its own header. Apply the same physical read cap
// during that second parse, then allow bounded pixel chunks and offset tables.
struct HeaderRead<'a> {
    file: &'a mut File,
    remaining: &'a Cell<Option<usize>>,
}
impl Read for HeaderRead<'_> {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        if let Some(left) = self.remaining.get() {
            let n = out.len().min(left);
            let got = self.file.read(&mut out[..n])?;
            self.remaining.set(Some(left - got));
            Ok(got)
        } else {
            self.file.read(out)
        }
    }
}
impl Seek for HeaderRead<'_> {
    fn seek(&mut self, position: SeekFrom) -> io::Result<u64> {
        self.file.seek(position)
    }
}
fn checked_pixels(w: usize, h: usize) -> Result<usize, String> {
    let n = w.checked_mul(h).ok_or("EXR pixel count overflow")?;
    if w == 0
        || h == 0
        || w > 16384
        || h > 16384
        || n as u64 > crate::resource_limits::current().max_pixels
    {
        return Err("EXR window exceeds supported dimensions or max_pixels".into());
    }
    Ok(n)
}

struct Loaded {
    pixels: Vec<[f32; 4]>,
    part: exr::meta::header::Header,
    mapped: usize,
    decoded_blocks: usize,
}
#[derive(Clone, Copy)]
enum Profile {
    Extraction,
    NativeStill(usize),
    Environment { gamut: usize, white: f64, reviewed: bool },
    StMap((usize, usize)),
    AuxDepth((usize, usize)),
    HoldoutDepth { dims: (usize, usize), concurrent_bytes: usize },
    AuxNormal((usize, usize)),
    AuxMotion((usize, usize)),
    AuxBeauty((usize, usize), bool, Alpha),
    CompositePlate {
        dims: (usize, usize),
        declared_alpha: Alpha,
        gamut: usize,
        white: f64,
    },
    ReturnBeauty {
        dims: (usize, usize),
        associated: bool,
        gamut: usize,
        white: f64,
        plate_frame: i64,
        rate: (i64, i64),
    },
    Crypto((usize, usize)),
}
impl Profile {
    fn dims(self) -> Option<(usize, usize)> {
        match self {
            Self::Extraction | Self::NativeStill(_) | Self::Environment { .. } => None,
            Self::StMap(d) | Self::AuxDepth(d) | Self::AuxNormal(d) | Self::AuxMotion(d) | Self::AuxBeauty(d, _, _) | Self::Crypto(d) => Some(d),
            Self::ReturnBeauty { dims, .. } | Self::CompositePlate { dims, .. } | Self::HoldoutDepth { dims, .. } => Some(dims),
        }
    }
    fn depth_inf(self, mask: u8, v: f32) -> bool {
        matches!(self, Self::AuxDepth(_)) && mask & 8 == 0 && v == f32::INFINITY
    }
}
/// Exact arithmetic used by the registered EXR decoder's workspace
/// admission. Native producers can preflight the same bound from their
/// known writer encoding before retaining optional scene caches.
pub(crate) fn registered_workspace_bytes(pixels: usize, raw_block: usize, chunks: usize) -> Result<usize, String> {
    pixels.checked_mul(32)
        .and_then(|v| raw_block.checked_mul(6).and_then(|b| v.checked_add(b)))
        .and_then(|v| chunks.checked_mul(24).and_then(|b| v.checked_add(b)))
        .ok_or_else(|| "EXR extraction memory overflow".into())
}
fn load_registered(r: &Request, src: &Path, profile: Profile) -> Result<Loaded, String> {
    let native = matches!(profile, Profile::NativeStill(_) | Profile::Environment { .. });
    let registered = native || profile.dims().is_some();
    // Check before open as well as after: opening a named pipe can block.
    if !std::fs::metadata(&src)
        .map_err(|e| e.to_string())?
        .is_file()
    {
        return Err("EXR source must be a regular file".into());
    }
    let mut file = File::open(&src).map_err(|e| format!("EXR source: {e}"))?;
    let stamp = file.metadata().map_err(|e| e.to_string())?;
    if !stamp.is_file() {
        return Err("EXR source must be a regular file".into());
    }

    // Bound metadata and offset tables before opening the block reader, and
    // then decode only selected part/level blocks, one at a time.
    let meta = MetaData::read_from_unbuffered((&mut file).take(1 << 20), true)
        .map_err(|e| format!("EXR header (max 1 MiB): {e}"))?;
    let alpha_mode = if native { Some(validate_native_still(&meta)?) } else { r.alpha_mode };
    if meta.headers.is_empty() || meta.headers.len() > 256 {
        return Err("EXR needs 1..256 parts".into());
    }
    let mut chunks = 0usize;
    let mut raw = 0usize;
    // A corrupt offset table can point into a different part, whose chunk
    // header is read before the selected part index is available to us.
    // Bound EVERY part before any chunk is loaded, not just the chosen one.
    for h in &meta.headers {
        checked_pixels(h.layer_size.width(), h.layer_size.height())?;
        if h.deep {
            return Err("deep EXR extraction is not supported; flatten deep samples in a deep-aware compositor first".into());
        }
        if h.channels.list.is_empty()
            || h.channels.list.len() > 256
            || h.channels.list.iter().any(|c| c.sampling != Vec2(1, 1))
        {
            return Err("EXR parts must contain 1..256 unit-sampled channels".into());
        }
        let block_pixels = h.max_block_pixel_size();
        let bytes = block_pixels
            .width()
            .checked_mul(block_pixels.height())
            .and_then(|n| n.checked_mul(h.channels.bytes_per_pixel))
            .ok_or("EXR block size overflow")?;
        if bytes > 128 * 1024 * 1024 || bytes == 0 {
            return Err("EXR block exceeds 128 MiB decode limit or is empty".into());
        }
        raw = raw.max(bytes);
        chunks = chunks
            .checked_add(h.chunk_count)
            .ok_or("EXR chunk count overflow")?;
    }
    if chunks > 1_000_000 {
        return Err("EXR offset table exceeds 1000000 chunks".into());
    }
    MetaData::validate(&meta.headers, true).map_err(|e| format!("EXR metadata: {e}"))?;
    let part = meta
        .headers
        .get(r.part_index)
        .ok_or("EXR part_index is out of range")?;
    if part.shared_attributes.pixel_aspect != 1.0 {
        return Err("EXR extraction requires square pixels".into());
    }
    let display = part.shared_attributes.display_window;
    match profile {
        Profile::Environment { gamut, white, reviewed } => {
            let a = &part.own_attributes;
            let h = &part.shared_attributes;
            if part.layer_size.width() != 2 * part.layer_size.height()
                || part.layer_size.width() > 8192 || part.layer_size.height() > 4096
                || a.layer_name.as_ref().is_some_and(|v| !v.eq("environment-radiance"))
                || a.near_clip_plane.is_some() || a.far_clip_plane.is_some()
                || a.horizontal_field_of_view.is_some() || a.vertical_field_of_view.is_some()
                || a.deep_image_state.is_some() || a.film_key_code.is_some()
                || a.environment_map.is_some() || a.world_to_camera.is_some()
                || a.world_to_normalized_device.is_some() || a.original_data_window.is_some()
                || a.frames_per_second.is_some() || h.time_code.is_some()
                || a.multi_view_names.is_some() || a.view_name.is_some() || a.wrap_mode_name.is_some()
                || a.screen_window_center != Vec2(0.,0.) || a.screen_window_width != 1.
                || h.other.keys().chain(a.other.keys()).any(|k|
                    !["colorInteropID", "ocioColorSpace", "oiio:ColorSpace"].iter().any(|s| k.eq(*s)))
            {
                return Err("invalid_environment: expected 2:1 cell-centered latlong static radiance EXR, at most 8192x4096; normalize projection, camera, utility, timing and custom tags first".into());
            }
            if reviewed && (h.chromaticities.is_none() || a.white_luminance.is_none()
                || part.channels.list.len() != 3
                || !h.other.keys().chain(a.other.keys()).any(|k| ["colorInteropID","ocioColorSpace","oiio:ColorSpace"].iter().any(|n|k.eq(*n)))) {
                return Err("invalid_reviewed_environment: explicit matching scene-linear color-space tag, chromaticities, reference white and exactly RGB (no alpha) required".into());
            }
            verify_beauty_color(part, gamut, white)?;
        }
        Profile::StMap(_) => validate_st_header(part, &r.channels)?,
        Profile::AuxDepth(_) | Profile::AuxNormal(_) | Profile::AuxMotion(_) => {
            validate_aux_header(part, &r.channels, false, false)?
        }
        Profile::HoldoutDepth { .. } => {
            // This native profile is a complete two-channel raw data raster,
            // not a beauty image, an inferred crop or a lens transform.
            if meta.headers.len()!=1 || part.channels.list.len()!=2
                || part.data_window()!=display || display.position!=Vec2(0,0)
                || part.own_attributes.world_to_camera.is_some()
                || part.own_attributes.world_to_normalized_device.is_some()
                || explicit_kimo_alpha(part)?.is_some() {
                return Err("registered foreground holdout requires one full origin-zero Z/M FLOAT32 raster with no embedded camera matrices or alpha association".into());
            }
            validate_aux_header(part,&r.channels,true,false)?;
        }
        Profile::Crypto(_) => validate_aux_header(part, &r.channels, false, true)?,
        Profile::AuxBeauty(_, crypto, declared_alpha) => {
            if meta.headers.len() != 1 {
                return Err("registered beauty must be one flat RGBA EXR part".into());
            }
            validate_aux_header(part, &r.channels, true, crypto)?;
            // Enforce the declaration for exact R/G/B/A beauty (including
            // raw shadow-plate multiplication). Arbitrary named extraction
            // can intentionally route disjoint channels and keeps its own
            // caller-selected data/color/association contract.
            if explicit_kimo_alpha(part)?.is_some_and(|marked| marked != declared_alpha) {
                return Err("registered beauty caller alpha declaration conflicts with explicit Kimo EXR alpha metadata".into());
            }
        }
        Profile::CompositePlate { declared_alpha, gamut, white, .. } => {
            // Keep raw input RGB association. Ordinary still and registered
            // AuxBeauty validation establish the exact single-part full
            // origin-zero FLOAT RGBA raster; then refuse semantic conflicts
            // which cannot be reconciled to the caller's authored camera.
            let _ = validate_native_still(&meta)?;
            validate_aux_header(part, &r.channels, true, false)?;
            let a = &part.own_attributes;
            if a.near_clip_plane.is_some() || a.far_clip_plane.is_some()
                || a.horizontal_field_of_view.is_some() || a.vertical_field_of_view.is_some()
                || a.world_to_camera.is_some() || a.world_to_normalized_device.is_some()
                || a.deep_image_state.is_some() || a.film_key_code.is_some()
            {
                return Err("invalid_registered_composite: plate has unsupported embedded projection, depth or film timing metadata; normalize to the authored static pinhole plate first".into());
            }
            // These are known Kimo utilities/masters with non-picture
            // semantics. Explicit user registration cannot turn an authored
            // shadow ratio or coordinate field into scene-linear radiance.
            if a.layer_name.as_ref().is_some_and(|name|
                ["display-linear-master","data-aov","shadow-transfer","STMap","environment-radiance"]
                    .iter().any(|label|name.eq(*label))) {
                return Err("invalid_registered_composite: known utility or display-master layer is not a scene-linear plate picture".into());
            }
            if part.channels.list.len()!=4 {
                return Err("invalid_registered_composite: exactly R,G,B,A required".into());
            }
            if explicit_kimo_alpha(part)?.is_some_and(|marked| marked != declared_alpha) {
                return Err("registered beauty caller alpha declaration conflicts with explicit Kimo EXR alpha metadata".into());
            }
            verify_beauty_color(part, gamut, white)?;
        }
        Profile::ReturnBeauty {
            associated,
            gamut,
            white,
            plate_frame,
            rate,
            ..
        } => {
            if meta.headers.len() != 1 {
                return Err("returned VFX frame must have exactly one flat RGBA EXR part".into());
            }
            validate_return_header(
                part,
                &r.channels,
                associated,
                gamut,
                white,
                plate_frame,
                rate,
            )?;
        }
        Profile::Extraction => {
            if r.domain == Domain::Color {
                let marker = part.own_attributes.other.keys().chain(part.shared_attributes.other.keys()).any(|key|key.eq("kimoDeepChromatic"));
                // This reader returns ordinary straight scalar RGBA. A
                // component-alpha color sample cannot in general be converted
                // to one opacity. Explicit data routing remains possible.
                let exists = |name: &[u8]|part.channels.list.iter().any(|c|c.name.as_slice()==name);
                let standard_components = [&r.channels.r,&r.channels.g,&r.channels.b].into_iter().any(|name| {
                    part.channels.list.iter().find(|c|c.name.eq(name.as_str())).is_some_and(|c|
                        super::deep::has_component_alpha(c.name.as_slice(),exists))
                });
                let explicit_component = r.channels.a.as_ref().is_some_and(|name|{
                    part.channels.list.iter().find(|c|c.name.eq(name.as_str())).is_some_and(|c|
                        super::deep::scalar_opacity_has_components(c.name.as_slice(),exists))
                });
                if marker || standard_components || explicit_component {
                    return Err("component-alpha EXR cannot be extracted as ordinary scalar RGBA color; explicitly extract named data without a color compositing claim".into());
                }
            }
        }
        Profile::NativeStill(_) => {}
    }
    let data_window = part.data_window();
    let (w, h) = (display.size.width(), display.size.height());
    if let Some(expected) = profile.dims() {
        if expected != (w, h) {
            return Err(format!(
                "registered display window {w}x{h} must match source canvas {}x{}",
                expected.0, expected.1
            ));
        }
    }
    let n = checked_pixels(w, h)?;
    // Output and coverage bits, plus bounded block decompression/work tables.
    let bytes = registered_workspace_bytes(n, raw, chunks)?;
    if let Profile::NativeStill(budget) = profile {
        if bytes > budget {
            return Err(format!("ordinary EXR needs {bytes} bytes for bounded native decoding; cache budget is {budget}"));
        }
    }
    let margin=match profile { Profile::HoldoutDepth{concurrent_bytes,..}=>concurrent_bytes,_=>0 };
    crate::resource_limits::reserve(bytes.checked_add(margin).ok_or("registered holdout decode workspace overflow")?)?;

    let alpha_name = if native {
        part.channels.list.iter().any(|c| c.name.eq("A")).then_some("A")
    } else {
        r.channels.a.as_deref()
    };
    let names = [
        Some(r.channels.r.as_str()),
        Some(r.channels.g.as_str()),
        Some(r.channels.b.as_str()),
        alpha_name,
    ];
    let mut routes = vec![0u8; part.channels.list.len()];
    let mut required = 0u8;
    for (component, name) in names.iter().enumerate() {
        let Some(name) = name else { continue };
        let index = part
            .channels
            .list
            .iter()
            .position(|c| !name.is_empty() && c.name.eq(*name))
            .ok_or_else(|| format!("EXR part {} has no channel '{name}'", r.part_index))?;
        routes[index] |= 1 << component;
        required |= 1 << component;
    }

    let now = file.metadata().map_err(|e| e.to_string())?;
    if stamp.len() != now.len() || stamp.modified().ok() != now.modified().ok() {
        return Err("EXR source changed before extraction".into());
    }
    file.seek(SeekFrom::Start(0)).map_err(|e| e.to_string())?;
    let header_limit = Cell::new(Some(1 << 20));
    let reader = exr::block::read(
        BufReader::new(HeaderRead {
            file: &mut file,
            remaining: &header_limit,
        }),
        true,
    )
    .map_err(|e| e.to_string())?;
    if reader.headers() != meta.headers.as_slice() {
        return Err("EXR headers changed during extraction".into());
    }
    header_limit.set(None);
    let mut pixels = Vec::<[f32; 4]>::new();
    let mut seen = Vec::<u8>::new();
    pixels.try_reserve_exact(n).map_err(|e| e.to_string())?;
    seen.try_reserve_exact(n).map_err(|e| e.to_string())?;
    pixels.resize(n, [0.; 4]);
    seen.resize(n, 0);
    let dx = i64::from(data_window.position.x()) - i64::from(display.position.x());
    let dy = i64::from(data_window.position.y()) - i64::from(display.position.y());
    let mut decoded_blocks = 0usize;
    let mut consume =
        |metadata: &MetaData, block: exr::block::UncompressedBlock| -> exr::error::UnitResult {
            crate::guard::check();
            if block.index.layer != r.part_index || block.index.level != Vec2(0, 0) {
                return Err(invalid("unexpected EXR part/level block"));
            }
            decoded_blocks += 1;
            for line in block.lines(&metadata.headers[r.part_index].channels) {
                let mask = routes[line.location.channel];
                if mask == 0 {
                    continue;
                }
                let y = dy + line.location.position.y() as i64;
                if !registered && (y < 0 || y >= h as i64) {
                    continue;
                }
                let x0 = dx + line.location.position.x() as i64;
                let mut insert = |i: usize, v: f32| -> exr::error::UnitResult {
                    let x = x0 + i as i64;
                    if registered
                        && ((!v.is_finite() && !profile.depth_inf(mask, v))
                            || (mask & 8 != 0 && !(0. ..=1.).contains(&v)))
                    {
                        return Err(invalid(
                            "registered EXR has nonfinite channels or invalid validity/alpha",
                        ));
                    }
                    if y < 0 || y >= h as i64 || x < 0 || x >= w as i64 {
                        return Ok(());
                    }
                    if !v.is_finite() && !profile.depth_inf(mask, v) {
                        return Err(invalid("selected EXR channel has a nonfinite sample"));
                    }
                    let p = y as usize * w + x as usize;
                    if seen[p] & mask != 0 {
                        return Err(invalid("overlapping EXR blocks"));
                    }
                    seen[p] |= mask;
                    for c in 0..4 {
                        if mask & (1 << c) != 0 {
                            pixels[p][c] = v
                        }
                    }
                    Ok(())
                };
                match part.channels.list[line.location.channel].sample_type {
                    SampleType::F16 => {
                        for (i, v) in line.read_samples::<f16>().enumerate() {
                            insert(i, v?.to_f32())?
                        }
                    }
                    SampleType::F32 => {
                        for (i, v) in line.read_samples::<f32>().enumerate() {
                            insert(i, v?)?
                        }
                    }
                    SampleType::U32 => {
                        for (i, v) in line.read_samples::<u32>().enumerate() {
                            let v = v?;
                            let f = v as f32;
                            if f64::from(f) != f64::from(v) {
                                return Err(invalid(
                                    "UINT channel is not exactly representable as float32",
                                ));
                            }
                            insert(i, f)?
                        }
                    }
                }
            }
            Ok(())
        };
    let mut filtered = reader
        .filter_chunks(true, |_, tile, block| {
            block.layer == r.part_index && tile.is_largest_resolution_level()
        })
        .map_err(|e| e.to_string())?;
    while let Some(chunk) = filtered.next() {
        crate::guard::check();
        let chunk = chunk.map_err(|e| e.to_string())?;
        if chunk.layer_index != r.part_index {
            return Err("EXR selected chunk points to a different part".into());
        }
        let block =
            exr::block::UncompressedBlock::decompress_chunk(chunk, filtered.meta_data(), true)
                .map_err(|e| format!("EXR decompress: {e}"))?;
        consume(filtered.meta_data(), block).map_err(|e| format!("EXR decode: {e}"))?;
    }
    drop(filtered); // release file borrow before the final source stamp check

    let mut mapped = 0usize;
    for (i, p) in pixels.iter_mut().enumerate() {
        if i % 65536 == 0 {
            crate::guard::check()
        }
        let sx = i as i64 % w as i64 - dx;
        let sy = i as i64 / w as i64 - dy;
        let inside = sx >= 0
            && sy >= 0
            && sx < data_window.size.width() as i64
            && sy < data_window.size.height() as i64;
        if !inside {
            continue;
        }
        if seen[i] != required {
            return Err("EXR decoded region is missing channel samples".into());
        }
        mapped += 1;
        if alpha_name.is_none() {
            p[3] = 1.
        }
        let a = p[3];
        if !(0.0..=1.0).contains(&a) {
            return Err("mapped EXR alpha lies outside 0..1".into());
        }
        if alpha_mode == Some(Alpha::Associated) {
            if a == 0. {
                if p[..3] != [0.; 3] {
                    return Err("associated EXR has nonzero RGB at zero alpha; cannot represent as straight RGBA without losing emission".into());
                }
            } else {
                for c in &mut p[..3] {
                    *c /= a;
                    if !c.is_finite() {
                        return Err("EXR unassociation overflow".into());
                    }
                }
            }
        }
    }
    if native && mapped != n {
        return Err("ordinary EXR did not decode every display pixel".into());
    }
    if mapped == 0 && !registered {
        return Err("selected EXR part does not intersect the display window".into());
    }
    let now = file.metadata().map_err(|e| e.to_string())?;
    if stamp.len() != now.len() || stamp.modified().ok() != now.modified().ok() {
        return Err("EXR source changed during extraction".into());
    }
    Ok(Loaded {
        pixels,
        part: part.clone(),
        mapped,
        decoded_blocks,
    })
}

/// Parse only explicit Kimo alpha provenance. Unknown ordinary/external
/// files remain caller-declared; never infer convention from RGB values or a
/// generic comment. The same check protects native ordinary and registered
/// full-RGBA handoffs, independently from the conversion mode.
fn explicit_kimo_alpha(h: &exr::meta::header::Header) -> Result<Option<Alpha>, String> {
    let name = h
        .own_attributes
        .layer_name
        .as_ref()
        .map(ToString::to_string)
        .unwrap_or_default();
    let comment = h
        .own_attributes
        .comments
        .as_ref()
        .map(ToString::to_string)
        .unwrap_or_default();
    let mut alpha = if name == "scene-linear-beauty"
        && comment.starts_with(
            "Native opaque scene-linear GGX direct-light beauty; associated (premultiplied) RGBA",
        ) {
        Some(Alpha::Associated)
    } else if name == "shadowed-plate"
        && comment.starts_with("Scene-linear shadowed plate, associated alpha storage preserved")
    {
        Some(Alpha::Associated)
    } else if name == "shadowed-plate"
        && comment.starts_with("Scene-linear shadowed plate, straight alpha storage preserved")
    {
        Some(Alpha::Straight)
    } else {
        None
    };
    for (key, value) in h
        .own_attributes
        .other
        .iter()
        .chain(h.shared_attributes.other.iter())
    {
        if key.eq("kimoAlphaMode") {
            let explicit = match value {
                AttributeValue::Text(v) if v.eq("associated") => Alpha::Associated,
                AttributeValue::Text(v) if v.eq("straight") => Alpha::Straight,
                _ => return Err("kimoAlphaMode must be straight or associated".into()),
            };
            if alpha.is_some_and(|prior| prior != explicit) {
                return Err("conflicting explicit alpha declarations".into());
            }
            alpha = Some(explicit);
        }
    }
    Ok(alpha)
}

/// Ordinary picture import has an explicit straight-alpha contract. The
/// standard EXR convention may be associated; arbitrary external files do
/// not have a reliable alpha-convention tag. Unmarked ordinary files retain
/// the historical straight contract instead of guessing from pixels.
fn validate_native_still(meta: &MetaData) -> Result<Alpha, String> {
    let unsupported = |why: &str| {
        format!("unsupported ordinary EXR profile: {why}; normalize flat RGB(A) with extract_exr_channels or use an explicitly registered EXR workflow")
    };
    if meta.headers.len() != 1 {
        return Err(unsupported("requires one flat part"));
    }
    let h = &meta.headers[0];
    if h.deep {
        return Err("unsupported ordinary EXR profile: deep samples must be flattened in a deep-aware workflow first".into());
    }
    if h.data_window() != h.shared_attributes.display_window
        || h.data_window().position != Vec2(0, 0)
        || h.shared_attributes.pixel_aspect != 1.
    {
        return Err(unsupported(
            "requires equal, origin-zero data/display windows and square pixels",
        ));
    }
    if let exr::meta::BlockDescription::Tiles(t) = h.blocks {
        if t.level_mode != exr::meta::attribute::LevelMode::Singular {
            return Err(unsupported(
                "mip/rip multi-resolution tiles require explicit level normalization",
            ));
        }
    }
    if !matches!(
        h.compression,
        Compression::Uncompressed
            | Compression::RLE
            | Compression::ZIP1
            | Compression::ZIP16
            | Compression::PIZ
    ) {
        return Err(unsupported(
            "requires lossless NONE/RLE/ZIP/ZIPS/PIZ compression",
        ));
    }
    let list = &h.channels.list;
    if !(3..=4).contains(&list.len())
        || ["R", "G", "B"]
            .iter()
            .any(|name| list.iter().filter(|c| c.name.eq(*name)).count() != 1)
        || list.iter().any(|c| {
            !["R", "G", "B", "A"].iter().any(|name| c.name.eq(*name))
                || c.sampling != Vec2(1, 1)
                || !matches!(c.sample_type, SampleType::F16 | SampleType::F32)
        })
        || list.iter().filter(|c| c.name.eq("A")).count() > 1
    {
        return Err(unsupported(
            "requires exactly unit-sampled HALF/FLOAT R,G,B and optional A",
        ));
    }
    let alpha = explicit_kimo_alpha(h)
        .map_err(|e| format!("unsupported ordinary EXR profile: {e}"))?
        .unwrap_or(Alpha::Straight);
    if alpha == Alpha::Associated && !list.iter().any(|c| c.name.eq("A")) {
        return Err(unsupported(
            "associated alpha declaration requires an A channel",
        ));
    }
    checked_pixels(h.layer_size.width(), h.layer_size.height())?;
    Ok(alpha)
}

/// Header probe is deliberately broader than ordinary decoding, so clips
/// may be imported before binding a registered AOV/beauty workflow. It is
/// not evidence of successful pixel decode. The native reader checks every
/// selected pixel and never falls back to a partial external-decoder frame.
pub(crate) fn native_still_size(path: &str, ordinary: bool) -> Result<(u32, u32), String> {
    if !std::fs::metadata(path)
        .map_err(|e| format!("EXR source: {e}"))?
        .is_file()
    {
        return Err("EXR source must be a regular file".into());
    }
    let mut file = File::open(path).map_err(|e| format!("EXR source: {e}"))?;
    let stamp = file.metadata().map_err(|e| e.to_string())?;
    if !stamp.is_file() {
        return Err("EXR source must be a regular file".into());
    }
    let meta = MetaData::read_from_unbuffered((&mut file).take(1 << 20), true)
        .map_err(|e| format!("EXR header (max 1 MiB): {e}"))?;
    if meta.headers.is_empty() || meta.headers.len() > 256 {
        return Err("EXR needs 1..256 parts".into());
    }
    if ordinary {
        validate_native_still(&meta)?;
    }
    MetaData::validate(&meta.headers, true).map_err(|e| format!("EXR metadata: {e}"))?;
    let first = &meta.headers[0];
    let display = first.shared_attributes.display_window.size;
    checked_pixels(display.width(), display.height())?;
    let now = file.metadata().map_err(|e| e.to_string())?;
    if stamp.len() != now.len() || stamp.modified().ok() != now.modified().ok() {
        return Err("EXR source changed during header probe".into());
    }
    Ok((display.width() as u32, display.height() as u32))
}

/// Exact straight float samples of a full ordinary still. Missing A is 1.
/// Explicitly marked associated RGB is converted to straight without clipping.
/// No implicit gamma, gamut conversion or 8-bit conversion.
pub(crate) fn native_still_frame(
    path: &str,
    budget: usize,
) -> Result<crate::effects::Frame, String> {
    let r = Request {
        source_path: String::new(),
        path: String::new(),
        part_index: 0,
        channels: Channels {
            r: "R".into(),
            g: "G".into(),
            b: "B".into(),
            a: None,
        },
        domain: Domain::Color,
        alpha_mode: Some(Alpha::Straight),
    };
    let loaded = load_registered(&r, Path::new(path), Profile::NativeStill(budget))?;
    Ok(crate::effects::Frame {
        w: loaded.part.layer_size.width(),
        h: loaded.part.layer_size.height(),
        d: loaded.pixels.into_flattened(),
    })
}
/// Explicit cell-centered spherical radiance; never read camera beauty or raw
/// utility maps as a dome based only on the presence of three named channels.
pub(crate) fn environment_cells(src: &Path, gamut: usize, white: f64, reviewed: bool)
    -> Result<(usize, usize, Vec<[f32; 4]>), String> {
    let r = Request { source_path: String::new(), path: String::new(), part_index: 0,
        channels: Channels { r:"R".into(), g:"G".into(), b:"B".into(), a:None },
        domain: Domain::Color, alpha_mode: None };
    let x = load_registered(&r, src, Profile::Environment { gamut, white, reviewed })?;
    Ok((x.part.layer_size.width(), x.part.layer_size.height(), x.pixels))
}

/// Explicit reviewed sequence contract layered on the exact ordinary native
/// decoder. This returns the same straight float codes the ordinary timeline
/// will consume; no proxy, output transfer, gamut conversion or derivative.
pub(crate) struct SequenceFrameSpec {
    pub dims: (usize, usize),
    pub gamut: usize,
    pub white: f64,
    pub sample: SampleType,
    /// "opaque" is an RGB file (missing A); otherwise exact RGBA storage.
    pub alpha: &'static str,
    pub source_frame: i64,
    pub rate: (i64,i64),
}
pub(crate) fn verified_sequence_frame(
    path: &Path, spec: &SequenceFrameSpec, budget: usize,
) -> Result<crate::effects::Frame,String> {
    verified_sequence_registered_frame(path, spec, budget).map(|(frame, _)| frame)
}

/// Same verified ordinary reader, retaining its exact registration for an
/// explicitly paired auxiliary on the sealed original. This avoids applying
/// the unrelated static-beauty timing profile to a reviewed sequence frame.
pub(crate) fn verified_sequence_registered_frame(
    path: &Path, spec: &SequenceFrameSpec, budget: usize,
) -> Result<(crate::effects::Frame, Registration),String> {
    let r=Request{source_path:String::new(),path:String::new(),part_index:0,
        channels:Channels{r:"R".into(),g:"G".into(),b:"B".into(),a:None},domain:Domain::Color,
        alpha_mode:Some(Alpha::Straight)};
    let loaded=load_registered(&r,path,Profile::NativeStill(budget))?;
    let h=&loaded.part;let a=&h.own_attributes;let sh=&h.shared_attributes;
    let dims=(h.layer_size.width(),h.layer_size.height());
    if dims!=spec.dims || h.channels.list.iter().any(|c|c.sample_type!=spec.sample) {
        return Err("sequence raster or uniform HALF/FLOAT storage differs from manifest".into());
    }
    let tagged=explicit_kimo_alpha(h)?;
    let has_alpha=h.channels.list.iter().any(|c|c.name.eq("A"));
    match spec.alpha {
        "opaque" if !has_alpha && tagged.is_none()=>{},
        "straight" if has_alpha && tagged!=Some(Alpha::Associated)=>{},
        // The ordinary reader cannot infer unmarked premultiplication.
        "associated" if has_alpha && tagged==Some(Alpha::Associated)=>{},
        _=>return Err("EXR alpha convention or channel set conflicts with reviewed manifest; associated requires explicit Kimo alpha tag".into()),
    }
    if sh.chromaticities.is_none() || a.white_luminance.is_none() ||
        a.screen_window_center!=Vec2(0.,0.) || a.screen_window_width!=1. ||
        sh.time_code.is_some() || a.frames_per_second.is_some_and(|(n,d)| n<=0 || d==0 || i64::from(n)*spec.rate.1 != i64::from(d)*spec.rate.0) ||
        a.view_name.is_some() || a.multi_view_names.is_some() ||
        a.environment_map.is_some() || a.wrap_mode_name.is_some() ||
        a.original_data_window.is_some() || a.world_to_camera.is_some() ||
        a.world_to_normalized_device.is_some() ||
        a.near_clip_plane.is_some() || a.far_clip_plane.is_some() ||
        a.horizontal_field_of_view.is_some() || a.vertical_field_of_view.is_some() ||
        a.deep_image_state.is_some() || a.film_key_code.is_some() {
        return Err("sequence requires explicit scene-linear chromaticities, white and unambiguous flat single-view registration".into());
    }
    // These are authored semantic Kimo utility names, not arbitrary artist
    // labels. Matching channel count and a pasted color tag cannot convert
    // these products into scene-linear pictures.
    if a.layer_name.as_ref().is_some_and(|name|
        ["display-linear-master","data-aov","shadow-transfer","STMap","environment-radiance"]
            .iter().any(|label|name.eq(*label))) {
        return Err("sequence cannot import a known non-beauty utility or display-master part as a scene-linear picture".into());
    }
    verify_beauty_color(h,spec.gamut,spec.white)?;
    let fps=spec.rate.0 as f64/spec.rate.1 as f64;
    for (k,v) in sh.other.iter().chain(a.other.iter()) {
        if ["kimoAlphaMode","colorInteropID","ocioColorSpace","oiio:ColorSpace"].iter().any(|n|k.eq(*n)) {
            continue
        }
        let accepted=if k.eq("kimoTimelineFrame"){matches!(v,AttributeValue::I32(n) if i64::from(*n)==spec.source_frame)}
            else if k.eq("kimoTimelineSeconds"){matches!(v,AttributeValue::F64(n) if *n==spec.source_frame as f64/fps)}
            else if k.eq("kimoProjectFps"){matches!(v,AttributeValue::F64(n) if *n==fps)}
            else if k.eq("kimoPlateFrame"){matches!(v,AttributeValue::I32(n) if i64::from(*n)==spec.source_frame)}
            else if k.eq("kimoPlateRateNum"){matches!(v,AttributeValue::I32(n) if i64::from(*n)==spec.rate.0)}
            else if k.eq("kimoPlateRateDen"){matches!(v,AttributeValue::I32(n) if i64::from(*n)==spec.rate.1)}
            else {false};
        if !accepted{return Err("EXR sequence has unknown custom metadata or a contradicting frame/clock marker".into());}
    }
    let reg = registration(h);
    Ok((crate::effects::Frame{w:dims.0,h:dims.1,d:loaded.pixels.into_flattened()}, reg))
}

/// Raw ST maps intentionally do not accept a color encoding or ambiguous
/// projection/view/timing metadata. Non-semantic standard text fields are
/// fine; unknown custom attributes must be normalized explicitly upstream.
fn validate_st_header(part: &exr::meta::header::Header, c: &Channels) -> Result<(), String> {
    if let exr::meta::BlockDescription::Tiles(t) = part.blocks {
        if t.level_mode != exr::meta::attribute::LevelMode::Singular {
            return Err("STMap does not accept mip/rip levels".into());
        }
    }
    let h = &part.shared_attributes;
    let a = &part.own_attributes;
    if h.pixel_aspect != 1.
        || a.screen_window_center != Vec2(0., 0.)
        || a.screen_window_width != 1.
        || h.chromaticities.is_some()
        || h.time_code.is_some()
        || !h.other.is_empty()
        || a.white_luminance.is_some()
        || a.adopted_neutral.is_some()
        || a.rendering_transform_name.is_some()
        || a.look_modification_transform_name.is_some()
        || a.multi_view_names.is_some()
        || a.view_name.is_some()
        || a.environment_map.is_some()
        || a.frames_per_second.is_some()
        || a.world_to_camera.is_some()
        || a.world_to_normalized_device.is_some()
        || a.original_data_window.is_some()
        || a.wrap_mode_name.is_some()
        || !a.other.is_empty()
    {
        return Err("STMap requires a static square-pixel raw map with no color, view, timing, projection, wrap or unknown custom metadata".into());
    }
    if !matches!(
        part.compression,
        Compression::Uncompressed
            | Compression::RLE
            | Compression::ZIP1
            | Compression::ZIP16
            | Compression::PIZ
    ) {
        return Err("STMap requires lossless EXR compression".into());
    }
    for name in [Some(c.r.as_str()), Some(c.g.as_str()), c.a.as_deref()]
        .into_iter()
        .flatten()
    {
        if !part
            .channels
            .list
            .iter()
            .any(|ch| ch.name.eq(name) && ch.sample_type == SampleType::F32)
        {
            return Err(format!(
                "STMap requires explicitly routed float32 channel '{name}'"
            ));
        }
    }
    Ok(())
}

/// Decode a registered raw STMap without writing a temporary file or going
/// through any image/color transfer. Missing data pixels have validity 0;
/// explicit optional validity is independent of the raw coordinate values.
pub(crate) fn load_st_map(
    src: &Path,
    part_index: usize,
    s: &str,
    t: &str,
    valid: Option<&str>,
    expected: (usize, usize),
) -> Result<(usize, usize, Vec<[f32; 4]>), String> {
    if !src
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("exr"))
    {
        return Err("STMap requires a float32 .exr source".into());
    }
    if s.is_empty()
        || t.is_empty()
        || s == t
        || valid.is_some_and(|v| v.is_empty() || v == s || v == t)
    {
        return Err("STMap requires distinct nonempty S/T/optional validity channel names".into());
    }
    let r = Request {
        source_path: src.to_string_lossy().into_owned(),
        path: String::new(),
        part_index,
        channels: Channels {
            r: s.into(),
            g: t.into(),
            b: s.into(),
            a: valid.map(str::to_string),
        },
        domain: Domain::Data,
        alpha_mode: valid.map(|_| Alpha::Straight),
    };
    let loaded = load_registered(&r, src, Profile::StMap(expected))?;
    let display = loaded.part.shared_attributes.display_window;
    Ok((display.size.width(), display.size.height(), loaded.pixels))
}

/// Verified lens bundle variant of the ordinary raw ST reader. Route
/// every actual R/G/B/A word, including the reserved B=0 lane; the profile
/// and its raw metadata/registration/sample guards remain identical.
pub(crate) fn load_verified_lens_st_map(
    src:&Path, expected:(usize,usize)
)->Result<(usize,usize,Vec<[f32;4]>),String>{
    let r=Request{
        source_path:src.to_string_lossy().into_owned(),path:String::new(),part_index:0,
        channels:Channels{r:"R".into(),g:"G".into(),b:"B".into(),a:Some("A".into())},
        domain:Domain::Data,alpha_mode:Some(Alpha::Straight),
    };
    let loaded=load_registered(&r,src,Profile::StMap(expected))?;
    let display=loaded.part.shared_attributes.display_window;
    Ok((display.size.width(),display.size.height(),loaded.pixels))
}

/// A registered external plate and auxiliaries use the same explicitly
/// matched display projection and camera metadata. Color tags on the
/// auxiliary EXR are never evaluated as color transforms; the channels
/// are typed by the caller's routes.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Registration {
    display: IntegerBounds,
    world_to_camera: Option<exr::meta::attribute::Matrix4x4>,
    world_to_ndc: Option<exr::meta::attribute::Matrix4x4>,
}
fn registration(h: &exr::meta::header::Header) -> Registration {
    Registration {
        display: h.shared_attributes.display_window,
        world_to_camera: h.own_attributes.world_to_camera,
        world_to_ndc: h.own_attributes.world_to_normalized_device,
    }
}
/// Recognize the native camera-model declaration only for the registered
/// pinhole workflows. A resolved finite-aperture image is a perfectly valid
/// ordinary picture, but its pixel footprints/visibility cannot be paired
/// with a single pinhole depth/ID/normal/motion ray or planar shadow map.
fn validate_registered_camera_marker(h: &exr::meta::header::Header) -> Result<(), String> {
    // Classify an explicitly aperture-resolved producer before checking its
    // dependent lens fields. EXR attributes are hash maps: otherwise a radius
    // or sample count could be visited before the camera model, leading to
    // inconsistent, less actionable diagnostics for the same valid image.
    if h.own_attributes.other.iter().chain(h.shared_attributes.other.iter()).any(
        |(key, value)| key.eq("kimoCameraModel")
            && matches!(value, AttributeValue::Text(t) if t.eq("thin_lens_uniform_disk")),
    ) {
        return Err("registered EXR requires pinhole projection; an explicitly finite-aperture resolved image cannot be paired with pinhole geometry or shadow registration".into());
    }
    let mut pinhole = false;
    let mut focus = None;
    let mut radius = None;
    let mut samples = None;
    let attributes = || h.own_attributes.other.iter().chain(h.shared_attributes.other.iter());
    // EXR attributes are an unordered map. Explicitly resolved finite-aperture
    // images must always report the same incompatibility, regardless of which
    // of their individually incompatible radius/sample declarations is seen
    // first. Then validate the remaining fields in a fixed semantic order.
    if attributes().any(|(key, value)| key.eq("kimoCameraModel")
        && matches!(value, AttributeValue::Text(t) if t.eq("thin_lens_uniform_disk"))) {
        return Err("registered EXR requires pinhole projection; an explicitly finite-aperture resolved image cannot be paired with pinhole geometry or shadow registration".into());
    }
    for (key, value) in ["kimoCameraModel", "kimoFocusDistanceSceneUnits",
                         "kimoApertureRadiusSceneUnits", "kimoLensSamples"]
        .into_iter()
        .flat_map(|field| attributes().filter(move |(key, _)| (*key).eq(field)))
    {
        if key.eq("kimoCameraModel") {
            match value {
                AttributeValue::Text(t) if t.eq("pinhole") => pinhole = true,
                _ => return Err("registered EXR kimoCameraModel must be the recognized pinhole declaration".into()),
            }
        } else if key.eq("kimoFocusDistanceSceneUnits") {
            let v = match value {
                AttributeValue::F64(v) if v.is_finite() && *v > 0. && *v <= 1e9 => *v,
                _ => {
                    return Err(
                        "registered EXR has invalid explicit focus-distance metadata".into(),
                    )
                }
            };
            if focus.replace(v).is_some_and(|old| old != v) {
                return Err("registered EXR has conflicting focus metadata".into());
            }
        } else if key.eq("kimoApertureRadiusSceneUnits") {
            let v = match value {
                AttributeValue::F64(v) if v.is_finite() && *v == 0. => *v,
                _ => return Err("registered EXR requires pinhole projection; nonzero or invalid explicit aperture radius".into()),
            };
            if radius.replace(v).is_some_and(|old| old != v) {
                return Err("registered EXR has conflicting aperture metadata".into());
            }
        } else if key.eq("kimoLensSamples") {
            let v = match value {
                AttributeValue::I32(v) if *v == 1 => *v,
                _ => return Err("registered EXR requires one pinhole aperture sample".into()),
            };
            if samples.replace(v).is_some_and(|old| old != v) {
                return Err("registered EXR has conflicting lens sample metadata".into());
            }
        }
    }
    // Backwards compatibility for the original W16 producer's explicit
    // zero-radius lens tuple. Never erase partial/conflicting optics fields
    // or infer a pinhole purely from a zero-valued radius.
    if (focus.is_some() || radius.is_some() || samples.is_some())
        && !(pinhole && focus.is_some() && radius == Some(0.) && samples == Some(1))
    {
        return Err("registered EXR requires complete coherent zero-aperture pinhole metadata or no lens fields".into());
    }
    Ok(())
}
fn validate_aux_header(
    h: &exr::meta::header::Header,
    c: &Channels,
    beauty: bool,
    crypto: bool,
) -> Result<(), String> {
    let a = &h.own_attributes;
    let s = &h.shared_attributes;
    if s.pixel_aspect != 1.
        || a.screen_window_center != Vec2(0., 0.)
        || a.screen_window_width != 1.
        || s.time_code.is_some()
        || a.frames_per_second.is_some()
        || a.view_name.is_some()
        || a.multi_view_names.is_some()
        || a.environment_map.is_some()
        || a.wrap_mode_name.is_some()
        || a.original_data_window.is_some()
    {
        return Err("registered external plate requires static, square-pixel, centered, single-view display registration".into());
    }
    validate_registered_camera_marker(h)?;
    // Recognized color/alpha and coherent pinhole convention metadata is
    // harmless to typed raw auxiliary channels. Full RGBA callers check
    // explicit alpha separately.
    // Unknown timing/projection/warp fields require normalization upstream.
    let known = |key: &Text| {
        ["colorInteropID", "ocioColorSpace", "oiio:ColorSpace", "kimoAlphaMode", "kimoCameraModel",
         "kimoFocusDistanceSceneUnits", "kimoApertureRadiusSceneUnits", "kimoLensSamples"]
            .iter()
            .any(|k| key.eq(*k))
    };
    if s.other.keys().chain(a.other.keys()).any(|k| !known(k) && !(crypto && self::crypto::known_attribute(k))) {
        return Err("registered external plate has unsupported custom metadata".into());
    }
    if let exr::meta::BlockDescription::Tiles(t) = h.blocks {
        if t.level_mode != exr::meta::attribute::LevelMode::Singular {
            return Err("registered plate cannot use mip/rip levels".into());
        }
    }
    if !matches!(
        h.compression,
        Compression::Uncompressed
            | Compression::RLE
            | Compression::ZIP1
            | Compression::ZIP16
            | Compression::PIZ
    ) {
        return Err("registered external plate requires lossless EXR compression".into());
    }
    if beauty && h.data_window() != s.display_window {
        return Err("registered beauty must contain the entire display window; normalize cropped beauty to RGBA first".into());
    }
    for name in [
        Some(c.r.as_str()),
        Some(c.g.as_str()),
        Some(c.b.as_str()),
        c.a.as_deref(),
    ]
    .into_iter()
    .flatten()
    {
        if !h
            .channels
            .list
            .iter()
            .any(|ch| ch.name.eq(name) && ch.sample_type == SampleType::F32)
        {
            return Err(format!(
                "registered plate requires explicitly routed float32 channel '{name}'"
            ));
        }
    }
    // Matrices are exact registration assertions, not inferred conventions.
    for matrix in [a.world_to_camera, a.world_to_normalized_device]
        .into_iter()
        .flatten()
    {
        if matrix.iter().any(|v| !v.is_finite()) {
            return Err("registered plate camera matrices must be finite".into());
        }
    }
    Ok(())
}

fn verify_beauty_color(
    h: &exr::meta::header::Header,
    gamut: usize,
    white: f64,
) -> Result<(), String> {
    let (p, w) = super::managed::chroma(gamut);
    let same = |a: Vec2<f32>, b: [f64; 2]| {
        (f64::from(a.x()) - b[0]).abs() <= 1e-6 && (f64::from(a.y()) - b[1]).abs() <= 1e-6
    };
    if let Some(c) = h.shared_attributes.chromaticities {
        if !same(c.red, p[0]) || !same(c.green, p[1]) || !same(c.blue, p[2]) || !same(c.white, w) {
            return Err(
                "beauty EXR chromaticities conflict with declared linear input gamut".into(),
            );
        }
    }
    let a = &h.own_attributes;
    if a.white_luminance
        .is_some_and(|v| !v.is_finite() || v <= 0. || (f64::from(v) - white).abs() > white * 1e-6)
        || a.adopted_neutral.is_some_and(|v| !same(v, w))
        || a.rendering_transform_name.is_some()
        || a.look_modification_transform_name.is_some()
    {
        return Err("beauty EXR white/neutral or rendering-transform metadata conflicts with explicit scene-linear input".into());
    }
    let ids = [
        "lin_rec709_scene",
        "lin_rec2020_scene",
        "lin_p3d65_scene",
        "lin_ap1_scene",
        "lin_ap0_scene",
    ];
    let known = |v: &Text| {
        let id = ids.get(gamut).is_some_and(|id| v.eq(*id));
        id || match gamut {
            0 => ["Linear Rec.709 (sRGB)", "Linear Rec.709"]
                .iter()
                .any(|s| v.eq(*s)),
            1 => v.eq("Linear Rec.2020"),
            2 => v.eq("Linear P3-D65"),
            3 => v.eq("ACEScg") || v.eq("ACES - ACEScg"),
            4 => v.eq("ACES2065-1") || v.eq("ACES - ACES2065-1"),
            _ => false,
        }
    };
    for (k, v) in h.shared_attributes.other.iter().chain(a.other.iter()) {
        if k.eq("colorInteropID") {
            if !matches!(v,AttributeValue::Text(t) if ids.get(gamut).is_some_and(|id|t.eq(*id))) {
                return Err(
                    "beauty EXR colorInteropID conflicts with declared linear input gamut".into(),
                );
            }
        } else if k.eq("ocioColorSpace") || k.eq("oiio:ColorSpace") {
            if !matches!(v,AttributeValue::Text(t) if known(t)) {
                return Err("beauty EXR color-space alias is unrecognized or conflicts with declared linear input gamut".into());
            }
        }
    }
    Ok(())
}

pub(crate) fn registered_beauty(
    src: &Path,
    dims: (usize, usize),
    associated: bool,
    gamut: usize,
    white: f64,
    crypto: bool,
) -> Result<(crate::effects::Frame, Registration), String> {
    let r = Request {
        source_path: String::new(),
        path: String::new(),
        part_index: 0,
        channels: Channels {
            r: "R".into(),
            g: "G".into(),
            b: "B".into(),
            a: Some("A".into()),
        },
        domain: Domain::Color,
        alpha_mode: Some(if associated {
            Alpha::Associated
        } else {
            Alpha::Straight
        }),
    };
    let declared = if associated { Alpha::Associated } else { Alpha::Straight };
    let x = load_registered(&r, src, Profile::AuxBeauty(dims, crypto, declared))?;
    verify_beauty_color(&x.part, gamut, white)?;
    let reg = registration(&x.part);
    // Preserve original precision and alpha exactly; host input pipeline
    // converts this straight source to working primaries only afterwards.
    Ok((
        crate::effects::Frame {
            w: dims.0,
            h: dims.1,
            d: x.pixels.into_flattened(),
        },
        reg,
    ))
}

/// Facility-return profile: explicit scene-linear FLOAT RGBA with a full,
/// zero-origin, square-pixel frame. Recognized producer alpha/frame metadata
/// must agree with the reviewed return manifest; missing optional marker does
/// not replace the manifest's explicit alpha/transfer declaration.
fn validate_return_header(
    h: &exr::meta::header::Header,
    c: &Channels,
    associated: bool,
    gamut: usize,
    white: f64,
    plate_frame: i64,
    rate: (i64, i64),
) -> Result<(), String> {
    let a = &h.own_attributes;
    let shared = &h.shared_attributes;
    if shared.display_window.position != Vec2(0, 0)
        || h.data_window() != shared.display_window
        || h.channels.list.len() != 4
        || h.channels.list.iter().any(|x| {
            x.sample_type != SampleType::F32
                || !["R", "G", "B", "A"].iter().any(|name| x.name.eq(*name))
        })
        || ["R", "G", "B", "A"]
            .iter()
            .any(|name| h.channels.list.iter().filter(|x| x.name.eq(*name)).count() != 1)
    {
        return Err("returned VFX frame requires exactly unlayered FLOAT32 RGBA and full zero-origin display/data window".into());
    }
    if shared.chromaticities.is_none()
        || a.white_luminance.is_none()
        || a.world_to_camera.is_some()
        || a.world_to_normalized_device.is_some()
        || a.layer_name
            .as_ref()
            .is_some_and(|name| name.eq("display-linear-master"))
    {
        return Err("returned VFX frame needs declared matching scene-linear chromaticities and white; no conflicting display-master/projection metadata".into());
    }
    // Older Kimo flat producers used explicit associated/straight named
    // comments rather than a custom alpha tag. Reject contradictions too.
    let name=a.layer_name.as_ref().map(ToString::to_string).unwrap_or_default();
    let comment=a.comments.as_ref().map(ToString::to_string).unwrap_or_default();
    let marked=if name=="scene-linear-beauty" && comment.starts_with("Native opaque scene-linear GGX direct-light beauty; associated (premultiplied) RGBA") {Some(true)} else if name=="shadowed-plate" && comment.starts_with("Scene-linear shadowed plate, associated alpha storage preserved") {Some(true)} else if name=="shadowed-plate" && comment.starts_with("Scene-linear shadowed plate, straight alpha storage preserved") {Some(false)} else {None};
    if marked.is_some_and(|x|x!=associated){return Err("returned EXR legacy producer alpha metadata conflicts with facility declaration".into());}
    // The existing aux profile refuses arbitrary attrs. Remove only known
    // producer marker keys from a validation clone after checking their values;
    // no relaxation of registered AOV/beauty semantics.
    let mut clean = h.clone();
    for (key, val) in shared.other.iter().chain(a.other.iter()) {
        if key.eq("kimoAlphaMode") {
            let mode = if associated { "associated" } else { "straight" };
            if !matches!(val,AttributeValue::Text(t) if t.eq(mode)) {
                return Err(
                    "returned EXR alpha metadata conflicts with facility declaration".into(),
                );
            }
        } else if key.eq("kimoPlateFrame") {
            if !matches!(val,AttributeValue::I32(v) if i64::from(*v)==plate_frame) {
                return Err(
                    "returned EXR plate frame marker conflicts with facility mapping".into(),
                );
            }
        } else if key.eq("kimoPlateRateNum") {
            if !matches!(val,AttributeValue::I32(v) if i64::from(*v)==rate.0) {
                return Err(
                    "returned EXR plate rate marker conflicts with facility mapping".into(),
                );
            }
        } else if key.eq("kimoPlateRateDen") {
            if !matches!(val,AttributeValue::I32(v) if i64::from(*v)==rate.1) {
                return Err(
                    "returned EXR plate rate marker conflicts with facility mapping".into(),
                );
            }
        }
    }
    let marker = |key: &Text| {
        [
            "kimoAlphaMode",
            "kimoPlateFrame",
            "kimoPlateRateNum",
            "kimoPlateRateDen",
        ]
        .iter()
        .any(|k| key.eq(*k))
    };
    clean.shared_attributes.other.retain(|key, _| !marker(key));
    clean.own_attributes.other.retain(|key, _| !marker(key));
    validate_aux_header(&clean, c, true, false)?;
    verify_beauty_color(h, gamut, white)
}

pub(crate) fn returned_beauty(
    src: &Path,
    dims: (usize, usize),
    associated: bool,
    gamut: usize,
    white: f64,
    plate_frame: i64,
    rate: (i64, i64),
) -> Result<crate::effects::Frame, String> {
    let r = Request {
        source_path: String::new(),
        path: String::new(),
        part_index: 0,
        channels: Channels {
            r: "R".into(),
            g: "G".into(),
            b: "B".into(),
            a: Some("A".into()),
        },
        domain: Domain::Color,
        alpha_mode: Some(if associated {
            Alpha::Associated
        } else {
            Alpha::Straight
        }),
    };
    let x = load_registered(
        &r,
        src,
        Profile::ReturnBeauty {
            dims,
            associated,
            gamut,
            white,
            plate_frame,
            rate,
        },
    )?;
    Ok(crate::effects::Frame {
        w: dims.0,
        h: dims.1,
        d: x.pixels.into_flattened(),
    })
}

/// Explicit raw motion XY, binary validity and absolute coverage, with
/// exact pixel/display registration. No transfer, normalization or color
/// conversion occurs during this native EXR decoding stage.
pub(crate) fn registered_motion(src:&Path,part:usize,xy:[&str;2],validity:&str,coverage:&str,dims:(usize,usize))
    -> Result<(Vec<[f32;4]>,Registration),String>{
    let r=Request{source_path:String::new(),path:String::new(),part_index:part,
        channels:Channels{r:xy[0].into(),g:xy[1].into(),b:validity.into(),a:Some(coverage.into())},
        domain:Domain::Data,alpha_mode:Some(Alpha::Straight)};
    let x=load_registered(&r,src,Profile::AuxMotion(dims))?;
    let reg=registration(&x.part);
    Ok((x.pixels,reg))
}

/// Read only the explicit shadow-catcher plate subset. No data/color channels
/// may disappear into the RGBA result, and source association remains raw:
/// multiplying storage RGB commutes with alpha association (including emission
/// at zero alpha), so unassociating before multiplication is unnecessary.
pub(crate) fn registered_shadow_plate(
    src: &Path, dims: (usize, usize), gamut: usize, white: f64, associated: bool,
) -> Result<crate::effects::Frame, String> {
    let r = Request {
        source_path: String::new(), path: String::new(), part_index: 0,
        channels: Channels { r:"R".into(), g:"G".into(), b:"B".into(), a:Some("A".into()) },
        domain: Domain::Color, alpha_mode: Some(Alpha::Straight),
    };
    let declared = if associated { Alpha::Associated } else { Alpha::Straight };
    let x = load_registered(&r, src, Profile::AuxBeauty(dims, false, declared))?;
    verify_beauty_color(&x.part, gamut, white)?;
    let reg = registration(&x.part);
    if reg.display.position != Vec2(0,0)
        || reg.world_to_camera.is_some() || reg.world_to_ndc.is_some()
    {
        return Err("shadow plate requires origin-zero display and no unsupported embedded camera matrices; normalize to the authored pinhole camera first".into());
    }
    if x.part.channels.list.len()!=4 {
        return Err("shadow plate must contain exactly R,G,B,A: extract other data passes separately".into());
    }
    Ok(crate::effects::Frame { w:dims.0, h:dims.1, d:x.pixels.into_flattened() })
}

/// Stronger static photographic plate registration for the new *joint* CG
/// picture workflow. Incompatible standard utility/projection fields are
/// rejected at the header gate before decoding, without changing legacy
/// independent shadow-transfer or auxiliary beauty admission.
pub(crate) fn registered_composite_plate(
    src: &Path, dims: (usize, usize), gamut: usize, white: f64, associated: bool,
) -> Result<crate::effects::Frame, String> {
    let r = Request {
        source_path: String::new(), path: String::new(), part_index: 0,
        channels: Channels { r:"R".into(), g:"G".into(), b:"B".into(), a:Some("A".into()) },
        domain: Domain::Color, alpha_mode: Some(Alpha::Straight),
    };
    let declared_alpha=if associated {Alpha::Associated} else {Alpha::Straight};
    let x=load_registered(&r,src,Profile::CompositePlate {dims,declared_alpha,gamut,white})?;
    Ok(crate::effects::Frame {w:dims.0,h:dims.1,d:x.pixels.into_flattened()})
}

/// Strict raw native foreground holdout from a private verified stage member.
/// Exactly Z/M channels, full display/data raster, no transfer, color matrix,
/// alpha association, crop fill, guessed registration or channel normalization.
/// The caller verifies byte identity and explicitly validates coverage/depth.
pub(crate) fn registered_holdout(
    src:&Path,dims:(usize,usize),concurrent_bytes:usize
)->Result<Vec<[f32;4]>,String>{
    let r=Request{source_path:String::new(),path:String::new(),part_index:0,
        channels:Channels{r:"Z".into(),g:"Z".into(),b:"Z".into(),a:Some("M".into())},
        domain:Domain::Data,alpha_mode:Some(Alpha::Straight)};
    let loaded=load_registered(&r,src,Profile::HoldoutDepth{dims,concurrent_bytes})?;
    if loaded.mapped!=dims.0.checked_mul(dims.1).ok_or("registered holdout raster size overflow")?{
        return Err("registered foreground holdout must decode every Z/M sample".into());
    }
    Ok(loaded.pixels)
}

pub(crate) fn registered_aux(
    src: &Path,
    part: usize,
    depth: &str,
    coverage: &str,
    normals: Option<[&str; 3]>,
    dims: (usize, usize),
) -> Result<(Vec<[f32; 4]>, Option<Vec<[f32; 4]>>, Registration), String> {
    let channels = Channels {
        r: depth.into(),
        g: depth.into(),
        b: depth.into(),
        a: Some(coverage.into()),
    };
    let r = Request {
        source_path: String::new(),
        path: String::new(),
        part_index: part,
        channels,
        domain: Domain::Data,
        alpha_mode: Some(Alpha::Straight),
    };
    let z = load_registered(&r, src, Profile::AuxDepth(dims))?;
    let reg = registration(&z.part);
    let normals = if let Some([x, y, nz]) = normals {
        let r = Request {
            channels: Channels {
                r: x.into(),
                g: y.into(),
                b: nz.into(),
                a: Some(coverage.into()),
            },
            ..r
        };
        let n = load_registered(&r, src, Profile::AuxNormal(dims))?;
        if registration(&n.part) != reg {
            return Err("normal/depth registration changed during checkout".into());
        }
        Some(n.pixels)
    } else {
        None
    };
    Ok((z.pixels, normals, reg))
}

pub(crate) fn extract(args: &Value) -> Result<Value, String> {
    let r: Request =
        serde_json::from_value(args.clone()).map_err(|e| format!("extract_exr_channels: {e}"))?;
    let (source, dest) = (Path::new(&r.source_path), Path::new(&r.path));
    let is_exr = |p: &Path| {
        p.extension()
            .and_then(|x| x.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("exr"))
    };
    if !is_exr(source) || !is_exr(dest) {
        return Err("extract_exr_channels requires .exr source and destination".into());
    }
    let src = source
        .canonicalize()
        .map_err(|e| format!("EXR source: {e}"))?;
    if dest.canonicalize().ok().as_ref() == Some(&src) {
        return Err("EXR extraction must not overwrite its input".into());
    }
    if (r.channels.a.is_some() && r.alpha_mode.is_none())
        || (r.channels.a.is_none() && r.alpha_mode == Some(Alpha::Associated))
    {
        return Err("choose alpha_mode straight or associated when mapping an alpha channel; associated requires alpha".into());
    }
    if r.domain == Domain::Data && r.alpha_mode == Some(Alpha::Associated) {
        return Err("data channels must not be divided by alpha; use straight".into());
    }
    let Loaded {
        pixels,
        part,
        mapped,
        decoded_blocks,
    } = load_registered(&r, &src, Profile::Extraction)?;
    let display = part.shared_attributes.display_window;
    let data_window = part.data_window();
    let (w, h) = (display.size.width(), display.size.height());
    let names = [
        Some(r.channels.r.as_str()),
        Some(r.channels.g.as_str()),
        Some(r.channels.b.as_str()),
        r.channels.a.as_deref(),
    ];
    // Kimo expects one zero-origin flat RGBA layer. No color transformation
    // has been performed; declare domain explicitly and preserve only color
    // metadata appropriate to the selected channel interpretation.
    let mut attr = LayerAttributes::named(if r.domain == Domain::Color {
        "color-aov"
    } else {
        "data-aov"
    });
    attr.comments=Some(Text::from("Kimo extracted named channels; straight RGBA, display-window normalized; no color transform"));
    if r.domain == Domain::Color {
        attr.white_luminance = part.own_attributes.white_luminance;
        attr.adopted_neutral = part.own_attributes.adopted_neutral;
    }
    let layer = Layer::new(
        (w, h),
        attr,
        Encoding::SMALL_FAST_LOSSLESS,
        SpecificChannels::rgba(|pos: Vec2<usize>| {
            let [r, g, b, a] = pixels[pos.y() * w + pos.x()];
            (r, g, b, a)
        }),
    );
    let mut image = Image::from_layer(layer);
    if r.domain == Domain::Color {
        image.attributes.chromaticities = part.shared_attributes.chromaticities.clone();
    }
    crate::render::staged_output::publish_completed(&r.path, |stage| {
        image
            .write()
            .non_parallel()
            .on_progress(|_| crate::guard::check())
            .to_file(stage)
            .map_err(|e| e.to_string())
    })?;
    Ok(
        json!({"path":r.path,"part_index":r.part_index,"part_name":part.own_attributes.layer_name.as_ref().map(ToString::to_string),
        "channels":names,"width":w,"height":h,"source_data_origin":[data_window.position.x(),data_window.position.y()],
        "source_data_size":[data_window.size.width(),data_window.size.height()],"source_display_origin":[display.position.x(),display.position.y()],
        "output_origin":[0,0],"mapped_pixels":mapped,"decoded_blocks":decoded_blocks,"alpha":"straight",
        "domain":if r.domain==Domain::Color {"color"}else{"raw_data"},"sample_type":"float32","color_transform_applied":false,
        "chromaticities_embedded":r.domain==Domain::Color && image.attributes.chromaticities.is_some()}),
    )
}

#[cfg(test)]
mod registered_camera_marker_order {
    use super::*;
    use exr::meta::header::Header;

    #[test]
    fn finite_aperture_refusal_is_invariant_of_attribute_insertion_and_scope() {
        let attributes = [
            ("kimoCameraModel", AttributeValue::Text(Text::from("thin_lens_uniform_disk"))),
            ("kimoFocusDistanceSceneUnits", AttributeValue::F64(4.0)),
            ("kimoApertureRadiusSceneUnits", AttributeValue::F64(0.8)),
            ("kimoLensSamples", AttributeValue::I32(16)),
        ];
        let mut checked = 0;
        // Every insertion permutation and every own/shared scope assignment.
        for a in 0..4 {
            for b in 0..4 {
                if b == a { continue; }
                for c in 0..4 {
                    if c == a || c == b { continue; }
                    let d = (0..4).find(|i| *i != a && *i != b && *i != c).unwrap();
                    for scope in 0..16 {
                        let mut h = Header::new(Text::from("fixture"), (8, 8), Default::default());
                        for i in [a,b,c,d] {
                            let (name, value) = &attributes[i];
                            let map = if scope & (1 << i) == 0 {
                                &mut h.own_attributes.other
                            } else {
                                &mut h.shared_attributes.other
                            };
                            map.insert(Text::from(*name), value.clone());
                        }
                        let err = validate_registered_camera_marker(&h).unwrap_err();
                        assert!(err.contains("finite-aperture") && err.contains("pinhole"), "{err}");
                        checked += 1;
                    }
                }
            }
        }
        assert_eq!(checked, 384);
        let mut h = Header::new(Text::from("fixture"), (8, 8), Default::default());
        assert!(validate_registered_camera_marker(&h).is_ok());
        for (name, value) in [
            ("kimoCameraModel", AttributeValue::Text(Text::from("pinhole"))),
            ("kimoFocusDistanceSceneUnits", AttributeValue::F64(4.0)),
            ("kimoApertureRadiusSceneUnits", AttributeValue::F64(0.0)),
            ("kimoLensSamples", AttributeValue::I32(1)),
        ] {
            h.own_attributes.other.insert(Text::from(name), value);
        }
        assert!(validate_registered_camera_marker(&h).is_ok());
        h.shared_attributes.other.insert(Text::from("kimoLensSamples"), AttributeValue::I32(16));
        assert!(validate_registered_camera_marker(&h).is_err());
    }
}
