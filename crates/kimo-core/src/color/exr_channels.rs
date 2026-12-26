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
fn load_registered(
    r: &Request,
    src: &Path,
    st_dims: Option<(usize, usize)>,
) -> Result<Loaded, String> {
    let st_map = st_dims.is_some();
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
    if st_map {
        validate_st_header(part, &r.channels)?;
    }
    let data_window = part.data_window();
    let (w, h) = (display.size.width(), display.size.height());
    if let Some(expected) = st_dims {
        if expected != (w, h) {
            return Err(format!(
                "STMap display window {w}x{h} must match source canvas {}x{}",
                expected.0, expected.1
            ));
        }
    }
    let n = checked_pixels(w, h)?;
    // Output and coverage bits, plus bounded block decompression/work tables.
    let bytes = n
        .checked_mul(32)
        .and_then(|v| v.checked_add(raw.saturating_mul(6)))
        .and_then(|v| v.checked_add(chunks * 24))
        .ok_or("EXR extraction memory overflow")?;
    crate::resource_limits::reserve(bytes)?;

    let names = [
        Some(r.channels.r.as_str()),
        Some(r.channels.g.as_str()),
        Some(r.channels.b.as_str()),
        r.channels.a.as_deref(),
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
                if !st_map && (y < 0 || y >= h as i64) {
                    continue;
                }
                let x0 = dx + line.location.position.x() as i64;
                let mut insert = |i: usize, v: f32| -> exr::error::UnitResult {
                    let x = x0 + i as i64;
                    if st_map && (!v.is_finite() || (mask & 8 != 0 && !(0. ..=1.).contains(&v))) {
                        return Err(invalid(
                            "STMap has nonfinite coordinates or invalid validity",
                        ));
                    }
                    if y < 0 || y >= h as i64 || x < 0 || x >= w as i64 {
                        return Ok(());
                    }
                    if !v.is_finite() {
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
        if r.channels.a.is_none() {
            p[3] = 1.
        }
        let a = p[3];
        if !(0.0..=1.0).contains(&a) {
            return Err("mapped EXR alpha lies outside 0..1".into());
        }
        if r.alpha_mode == Some(Alpha::Associated) {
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
    if mapped == 0 && !st_map {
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
    let loaded = load_registered(&r, src, Some(expected))?;
    let display = loaded.part.shared_attributes.display_window;
    Ok((display.size.width(), display.size.height(), loaded.pixels))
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
    } = load_registered(&r, &src, None)?;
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
