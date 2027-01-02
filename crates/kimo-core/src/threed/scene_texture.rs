//! Explicit opaque material textures for the native scene-linear beauty pass.
//! Reuse the mature Rust TIFF decoder and native managed transfer/primaries,
//! then build area-correct linear mip levels. Data and color are never confused.
use super::{
    pbr::Material,
    shadow_catcher::{cross, dot, sub, V3},
    texture_material::{Slot, Surface, Wrap},
    vertex_stream::unit,
};
use crate::color::managed;
use serde::{Deserialize, Serialize};

const MAX_TEXTURES: usize = 64;
const MAX_MIP_BYTES: usize = 256 * 1024 * 1024;
const MAX_FILE_BYTES: u64 = 512 * 1024 * 1024;
#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Transfer {
    Linear,
    Srgb,
}
#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Domain {
    Color { gamut_id: usize, transfer: Transfer },
    Data,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Source {
    Tiff {
        path: String,
    },
    Rgba8 {
        width: usize,
        height: usize,
        rgba8: Vec<u8>,
    },
}
fn identity_scale() -> [f64; 2] {
    [1.; 2]
}
#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Transform {
    #[serde(default)]
    pub offset: [f64; 2],
    #[serde(default = "identity_scale")]
    pub scale: [f64; 2],
    #[serde(default)]
    pub rotation_deg: f64,
}
impl Default for Transform {
    fn default() -> Self {
        Self {
            offset: [0.; 2],
            scale: [1.; 2],
            rotation_deg: 0.,
        }
    }
}
impl Transform {
    pub(crate) fn validate(&self) -> Result<(), String> {
        if self.offset.iter().any(|v| !v.is_finite() || v.abs() > 1e9)
            || self
                .scale
                .iter()
                .any(|v| !v.is_finite() || !(1e-6..=1e6).contains(&v.abs()))
            || !self.rotation_deg.is_finite()
            || self.rotation_deg.abs() > 3600.
        {
            return Err("invalid_texture_transform: finite bounded offset, nonzero signed scale 1e-6..1e6 and rotation abs<=3600 required".into());
        }
        Ok(())
    }
    pub(crate) fn normal_compatible(&self) -> bool {
        (self.scale[0].abs() - self.scale[1].abs()).abs()
            <= 1e-12 * self.scale[0].abs().max(self.scale[1].abs())
    }
}
/// One immutable transform per prepared image. Reuse only the exact original
/// sin_cos result, not a fused matrix or approximate identity shortcut: the
/// multiplication/addition order below deliberately matches the old sampler,
/// including signed zero and non-finite UV derivative fallback at silhouettes.
#[derive(Clone, Copy)]
struct PreparedTransform {
    authored: Transform,
    sin: f64,
    cos: f64,
}
impl PreparedTransform {
    fn new(authored: Transform) -> Self {
        let (sin, cos) = authored.rotation_deg.to_radians().sin_cos();
        Self { authored, sin, cos }
    }
    fn derivative(&self, uv: [f64; 2]) -> [f64; 2] {
        let (s, c) = (self.sin, self.cos);
        let (x, y) = (uv[0] * self.authored.scale[0], uv[1] * self.authored.scale[1]);
        [c * x - s * y, s * x + c * y]
    }
    fn uv(&self, p: [f64; 2]) -> Result<[f64; 2], String> {
        let q = self.derivative(p);
        let q = [q[0] + self.authored.offset[0], q[1] + self.authored.offset[1]];
        if q.iter().any(|v| !v.is_finite() || v.abs() > 1e9) {
            return Err("invalid_texture_uv: transformed UV outside finite abs<=1e9".into());
        }
        Ok(q)
    }
    fn normal_orthogonal(&self, p: [f64; 2]) -> [f64; 2] {
        let (s, c) = (self.sin, self.cos);
        // Direction data uses orthogonal UV pullback, not fictional height scale.
        [
            (c * p[0] + s * p[1]) * self.authored.scale[0].signum(),
            (-s * p[0] + c * p[1]) * self.authored.scale[1].signum(),
        ]
    }
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TextureInput {
    pub source: Source,
    pub domain: Domain,
    #[serde(default)]
    pub transform: Transform,
}
#[derive(Clone)]
struct Level {
    w: usize,
    h: usize,
    texels: Vec<[f32; 3]>,
}
struct Texture {
    domain: Domain,
    transform: PreparedTransform,
    levels: Vec<Level>,
    normal_ok: bool,
}
/// Prepared images have only linear working color or raw data channels.
/// Opacity is preflighted once; no texture decodes or allocations per hit.
pub struct TextureSet {
    textures: Vec<Texture>,
    mip_bytes: usize,
    working_gamut: usize,
}
#[derive(Clone, Copy)]
pub(super) struct Footprint {
    pub uv: [f64; 2],
    pub dx: [f64; 2],
    pub dy: [f64; 2],
}
#[derive(Clone, Copy)]
enum Role {
    Base,
    MetalRough,
    Occlusion,
    Normal,
}

fn pixel_count(w: usize, h: usize) -> Result<usize, String> {
    let n = w
        .checked_mul(h)
        .ok_or("limit_exceeded: texture dimensions")?;
    if w == 0
        || h == 0
        || w > 4096
        || h > 4096
        || n as u64 > crate::resource_limits::current().max_pixels
    {
        return Err("limit_exceeded: texture dimensions 1..4096 and session max_pixels".into());
    }
    Ok(n)
}
fn mip_cost(mut w: usize, mut h: usize) -> Result<usize, String> {
    let mut bytes = 0usize;
    loop {
        bytes = bytes
            .checked_add(pixel_count(w, h)? * 12)
            .ok_or("limit_exceeded: texture mip bytes")?;
        if w == 1 && h == 1 {
            break;
        }
        w = (w / 2).max(1);
        h = (h / 2).max(1);
    }
    Ok(bytes)
}
fn allocate(n: usize) -> Result<Vec<[f32; 3]>, String> {
    let mut v = Vec::new();
    v.try_reserve_exact(n)
        .map_err(|e| format!("texture allocation: {e}"))?;
    Ok(v)
}
struct Convert {
    matrix: managed::Mat,
    transfer: usize,
    color: bool,
}
impl Convert {
    fn new(domain: Domain, working: usize) -> Result<Self, String> {
        if working > 7 {
            return Err("invalid_texture_color: working gamut_id 0..7 required".into());
        }
        let (matrix, transfer, color) = match domain {
            Domain::Data => (managed::conversion(working, working), 0, false),
            Domain::Color { gamut_id, transfer } => {
                if gamut_id > 7 {
                    return Err("invalid_texture_color: source gamut_id 0..7 required".into());
                }
                (
                    managed::conversion(gamut_id, working),
                    match transfer {
                        Transfer::Linear => 0,
                        Transfer::Srgb => 1,
                    },
                    true,
                )
            }
        };
        Ok(Self {
            matrix,
            transfer,
            color,
        })
    }
    fn sample(&self, rgb: [f64; 3], alpha: f64) -> Result<[f32; 3], String> {
        // This is a material reflectance/data path, not an HDR beauty texture.
        // Opacity is not modeled by this renderer. Check every original texel.
        if alpha != 1.
            || rgb
                .iter()
                .any(|v| !v.is_finite() || !(0. ..=1.).contains(v))
        {
            return Err(
                "invalid_texture_texel: opaque alpha=1 and finite RGB/data channels 0..1 required"
                    .into(),
            );
        }
        let c = if self.color {
            managed::mv(
                self.matrix,
                rgb.map(|v| managed::decode(self.transfer, v, 100.)),
            )
        } else {
            rgb
        };
        if c.iter()
            .any(|v| !v.is_finite() || *v < -1e-8 || *v > 1. + 1e-8)
        {
            return Err("invalid_texture_reflectance: color conversion outside bounded native PBR albedo; gamut-map explicitly upstream".into());
        }
        Ok(c.map(|v| v.clamp(0., 1.) as f32))
    }
}
fn charge_mips(w: usize, h: usize, used: &mut usize, scratch: usize) -> Result<(), String> {
    let bytes = mip_cost(w, h)?;
    let total = used
        .checked_add(bytes)
        .ok_or("limit_exceeded: texture mip byte count")?;
    if total > MAX_MIP_BYTES {
        return Err("limit_exceeded: total prepared texture mip storage exceeds 256 MiB".into());
    }
    // Mandatory prepared storage from previous textures remains resident.
    // Check aggregate storage plus the current decode scratch even when a
    // direct Rust caller has not installed the counting allocator; the
    // separate incremental reservation checks the actual live process.
    let mandatory = total.checked_add(scratch).ok_or("texture scratch overflow")?;
    let effective = crate::resource_limits::current().memory_bytes.min(
        crate::guard::BUDGET.load(std::sync::atomic::Ordering::Relaxed) as u64,
    );
    if mandatory as u64 > effective {
        return Err("limit_exceeded: mandatory material texture mips plus decode scratch exceed session memory budget".into());
    }
    crate::resource_limits::reserve(
        bytes.checked_add(scratch).ok_or("texture scratch overflow")?,
    )?;
    *used = total;
    Ok(())
}
fn decode_inline(
    w: usize,
    h: usize,
    bytes: &[u8],
    conv: &Convert,
    used: &mut usize,
) -> Result<Level, String> {
    let n = pixel_count(w, h)?;
    if bytes.len() != n * 4 {
        return Err("invalid_texture_source: exact inline RGBA8 buffer required".into());
    }
    charge_mips(w, h, used, 0)?;
    let mut texels = allocate(n)?;
    for (i, p) in bytes.chunks_exact(4).enumerate() {
        if i % 65536 == 0 {
            crate::guard::check();
        }
        texels.push(conv.sample(
            [p[0] as f64 / 255., p[1] as f64 / 255., p[2] as f64 / 255.],
            p[3] as f64 / 255.,
        )?);
    }
    Ok(Level { w, h, texels })
}
fn tiff_tags<R: std::io::Read + std::io::Seek>(
    d: &mut tiff::decoder::Decoder<R>,
    domain: Domain,
    channels: usize,
) -> Result<(), String> {
    use tiff::{decoder::ifd::Value, tags::Tag};
    let err = |e: tiff::TiffError| e.to_string();
    if d.more_images()
        || d.find_tag(Tag::SubIfd).map_err(err)?.is_some()
        || d.find_tag_unsigned::<u16>(Tag::Orientation)
            .map_err(err)?
            .unwrap_or(1)
            != 1
        || d.find_tag_unsigned::<u16>(Tag::PhotometricInterpretation)
            .map_err(err)?
            != Some(2)
        || d.find_tag_unsigned::<u16>(Tag::PlanarConfiguration)
            .map_err(err)?
            .unwrap_or(1)
            != 1
        || !matches!(
            d.find_tag_unsigned::<u16>(Tag::Compression)
                .map_err(err)?
                .unwrap_or(1),
            1 | 5 | 8 | 32946 | 32773
        )
    {
        return Err("unsupported_texture_tiff: one top-left chunky RGB(A) losslessly compressed TIFF required".into());
    }
    if d.find_tag(Tag::IccProfile).map_err(err)?.is_some()
        || d.find_tag(Tag::Unknown(301)).map_err(err)?.is_some()
    {
        return Err("unsupported_texture_tiff: normalize ICC/transfer-function metadata before explicit ingestion".into());
    }
    let extra = d
        .find_tag_unsigned_vec::<u16>(Tag::ExtraSamples)
        .map_err(err)?
        .unwrap_or_default();
    if (channels == 4 && extra.as_slice() != [1] && extra.as_slice() != [2])
        || (channels == 3 && !extra.is_empty())
    {
        return Err("unsupported_texture_tiff: exactly one explicitly declared alpha sample for RGBA; no extra RGB channels".into());
    }
    let rational = |v: Value| -> Option<f64> {
        match v {
            Value::Rational(n, d) if d != 0 => Some(n as f64 / d as f64),
            Value::SRational(n, d) if d != 0 => Some(n as f64 / d as f64),
            _ => None,
        }
    };
    let expected = if let Domain::Color { gamut_id, .. } = domain {
        let (p, w) = managed::chroma(gamut_id);
        Some((p.into_iter().flatten().collect::<Vec<_>>(), w.to_vec()))
    } else {
        None
    };
    for (tag, is_white) in [(Tag::Unknown(318), true), (Tag::Unknown(319), false)] {
        if let Some(v) = d.find_tag(tag).map_err(err)? {
            let Some((p, w)) = &expected else {
                return Err("invalid_texture_color: data TIFF has color chromaticity tags".into());
            };
            let want = if is_white { w } else { p };
            let Value::List(values) = v else {
                return Err("invalid_texture_color: TIFF chromaticity metadata malformed".into());
            };
            if values.len() != want.len()
                || values
                    .into_iter()
                    .zip(want)
                    .any(|(v, w)| rational(v).is_none_or(|g| (g - *w).abs() > 1e-5))
            {
                return Err("invalid_texture_color: TIFF chromaticities conflict with declared source gamut".into());
            }
        }
    }
    Ok(())
}
fn decode_tiff(
    path: &str,
    domain: Domain,
    conv: &Convert,
    used: &mut usize,
) -> Result<Level, String> {
    use tiff::decoder::{Decoder, DecodingResult, Limits};
    if !path.to_ascii_lowercase().ends_with(".tif") && !path.to_ascii_lowercase().ends_with(".tiff")
    {
        return Err("unsupported_texture_source: .tif/.tiff required".into());
    }
    let m = std::fs::metadata(path).map_err(|e| e.to_string())?;
    if !m.is_file() || m.len() == 0 || m.len() > MAX_FILE_BYTES {
        return Err("invalid_texture_source: regular nonempty TIFF max 512 MiB required".into());
    }
    let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let stamp = file.metadata().map_err(|e| e.to_string())?;
    if !stamp.is_file() || stamp.len() != m.len() || stamp.modified().ok() != m.modified().ok() {
        return Err("texture source changed before decode".into());
    }
    let mut limits = Limits::default();
    limits.decoding_buffer_size = 256 * 1024 * 1024;
    limits.intermediate_buffer_size = 64 * 1024 * 1024;
    let mut d = Decoder::new(std::io::BufReader::new(file))
        .map_err(|e| e.to_string())?
        .with_limits(limits);
    let (w, h) = d.dimensions().map_err(|e| e.to_string())?;
    let (w, h) = (w as usize, h as usize);
    let n = pixel_count(w, h)?;
    let (channels, bits) = match d.colortype().map_err(|e| e.to_string())? {
        tiff::ColorType::RGB(b) => (3, b),
        tiff::ColorType::RGBA(b) => (4, b),
        _ => return Err("unsupported_texture_tiff: RGB or RGBA only".into()),
    };
    if !matches!(bits, 8 | 16 | 32) {
        return Err("unsupported_texture_tiff: 8/16-bit unsigned or 16/32-bit float only".into());
    }
    tiff_tags(&mut d, domain, channels)?;
    let scratch = n * channels * (bits as usize / 8);
    // Tighten the intermediate/strip limit for small textures: don't require a
    // 64 MiB scratch reservation merely to decode a one-texel TIFF.
    let scratch_intermediate = scratch.max(1024 * 1024).min(64 * 1024 * 1024);
    let mut limits = Limits::default();
    limits.decoding_buffer_size = scratch;
    limits.intermediate_buffer_size = scratch_intermediate;
    d = d.with_limits(limits);
    charge_mips(w, h, used, scratch + scratch_intermediate)?;
    let raw = d.read_image().map_err(|e| e.to_string())?;
    let now = d.inner().get_ref().metadata().map_err(|e| e.to_string())?;
    if stamp.len() != now.len() || stamp.modified().ok() != now.modified().ok() {
        return Err("texture source changed during decode".into());
    }
    let mut texels = allocate(n)?;
    macro_rules! decode {
        ($values:expr,$norm:expr) => {{
            let values = $values;
            if values.len() != n * channels {
                return Err("texture TIFF decoded shape mismatch".into());
            }
            let norm = $norm;
            for (i, p) in values.chunks_exact(channels).enumerate() {
                if i % 65536 == 0 {
                    crate::guard::check();
                }
                texels.push(conv.sample(
                    [norm(p[0]), norm(p[1]), norm(p[2])],
                    if channels == 4 { norm(p[3]) } else { 1. },
                )?);
            }
        }};
    }
    match raw {
        DecodingResult::U8(v) if bits == 8 => decode!(v, |v: u8| f64::from(v) / 255.),
        DecodingResult::U16(v) if bits == 16 => decode!(v, |v: u16| f64::from(v) / 65535.),
        DecodingResult::F16(v) if bits == 16 => {
            if v.len() != n * channels {
                return Err("texture TIFF decoded shape mismatch".into());
            }
            for (i, p) in v.chunks_exact(channels).enumerate() {
                if i % 65536 == 0 {
                    crate::guard::check();
                }
                texels.push(conv.sample(
                    [p[0], p[1], p[2]].map(|q| f64::from(q.to_f32())),
                    if channels == 4 {
                        f64::from(p[3].to_f32())
                    } else {
                        1.
                    },
                )?);
            }
        }
        DecodingResult::F32(v) if bits == 32 => decode!(v, |v: f32| f64::from(v)),
        _ => {
            return Err(
                "unsupported_texture_tiff: exact unsigned 8/16 or FLOAT 16/32 sample type required"
                    .into(),
            )
        }
    }
    Ok(Level { w, h, texels })
}

/// Each new texel covers an equal-area footprint, including odd source
/// dimensions. No last-row/column drop and no odd-sized averaging bias.
fn downsample(src: &Level) -> Result<Level, String> {
    let (w, h) = ((src.w / 2).max(1), (src.h / 2).max(1));
    let mut texels = allocate(w * h)?;
    let sx = src.w as f64 / w as f64;
    let sy = src.h as f64 / h as f64;
    for y in 0..h {
        crate::guard::check();
        for x in 0..w {
            let lo = [x as f64 * sx, y as f64 * sy];
            let hi = [(x + 1) as f64 * sx, (y + 1) as f64 * sy];
            let mut sum = [0.; 3];
            for yy in lo[1].floor() as usize..(hi[1].ceil() as usize).min(src.h) {
                for xx in lo[0].floor() as usize..(hi[0].ceil() as usize).min(src.w) {
                    let wx = (hi[0].min(xx as f64 + 1.) - lo[0].max(xx as f64)).max(0.);
                    let wy = (hi[1].min(yy as f64 + 1.) - lo[1].max(yy as f64)).max(0.);
                    let q = src.texels[yy * src.w + xx];
                    for j in 0..3 {
                        sum[j] += f64::from(q[j]) * wx * wy;
                    }
                }
            }
            texels.push(sum.map(|v| (v / (sx * sy)).clamp(0., 1.) as f32));
        }
    }
    Ok(Level { w, h, texels })
}
fn wrapped(i: i64, n: usize, w: Wrap) -> (usize, bool) {
    let n = n as i64;
    match w {
        Wrap::Repeat => (i.rem_euclid(n) as usize, false),
        Wrap::Clamp => (i.clamp(0, n - 1) as usize, false),
        Wrap::Mirror => {
            let j = i.rem_euclid(n * 2);
            if j < n {
                (j as usize, false)
            } else {
                ((2 * n - 1 - j) as usize, true)
            }
        }
    }
}
/// Box-mean of the alternating direction sign (+ on even unit tiles, - on
/// odd). A collapsed 1-texel mip retains the tile's average vector; accounting
/// for the actual projected footprint over multiple reflected copies prevents
/// a persistent tilt/shimmer instead of the physically symmetric limit.
fn reflected_box_mean(center: f64, extent: f64) -> f64 {
    // Bounded absolute antiderivative means residual is <= 1/extent; at huge
    // or indeterminate footprints it is smaller than stored texture precision.
    if !extent.is_finite() || extent > 1e12 {
        return 0.;
    }
    // Reduce the center before endpoint arithmetic to retain fractional phase
    // even on a large authored UV offset.
    let center = center.rem_euclid(2.);
    let integral = |x: f64| 1. - (1. - x.rem_euclid(2.)).abs();
    ((integral(center + extent / 2.) - integral(center - extent / 2.)) / extent).clamp(-1., 1.)
}
fn sample_level(
    level: &Level,
    slot: &Slot,
    uv: [f64; 2],
    normal: bool,
    extent: [f64; 2],
) -> [f64; 3] {
    // Apply only at an axis that has collapsed to one texel and whose projected
    // box covers at least one texture tile. Width 1 matches ordinary linear
    // mirrored filtering for a one-texel axis; multiple full periods cancel.
    // This is the signed axis-aligned footprint approximation, not 2D EWA.
    let axis_mean = |n, wrap, axis: usize| {
        if normal
            && n == 1
            && matches!(wrap, Wrap::Mirror)
            && (!extent[axis].is_finite() || extent[axis] >= 1.)
        {
            Some(reflected_box_mean(uv[axis], extent[axis]))
        } else {
            None
        }
    };
    let mean_x = axis_mean(level.w, slot.wrap_s, 0);
    let mean_y = axis_mean(level.h, slot.wrap_t, 1);
    let texel = |x, y| {
        let (ix, mx) = wrapped(x, level.w, slot.wrap_s);
        let (iy, my) = wrapped(y, level.h, slot.wrap_t);
        let mut q = level.texels[iy * level.w + ix].map(f64::from);
        // Mirrored-repeat normal maps reflect tangent directions before filtering,
        // with the signed broad-footprint mean when the mip axis has collapsed.
        if let Some(mean) = mean_x {
            q[0] = 0.5 + (q[0] - 0.5) * mean;
        } else if normal && mx {
            q[0] = 1. - q[0];
        }
        if let Some(mean) = mean_y {
            q[1] = 0.5 + (q[1] - 0.5) * mean;
        } else if normal && my {
            q[1] = 1. - q[1];
        }
        q
    };
    let (x, y) = (uv[0] * level.w as f64 - 0.5, uv[1] * level.h as f64 - 0.5);
    if !slot.linear {
        return texel((x + 0.5).floor() as i64, (y + 0.5).floor() as i64);
    }
    let (ix, iy) = (x.floor() as i64, y.floor() as i64);
    let (tx, ty) = (x - x.floor(), y - y.floor());
    let (a, b, c, d) = (
        texel(ix, iy),
        texel(ix + 1, iy),
        texel(ix, iy + 1),
        texel(ix + 1, iy + 1),
    );
    std::array::from_fn(|j| {
        (a[j] * (1. - tx) + b[j] * tx) * (1. - ty) + (c[j] * (1. - tx) + d[j] * tx) * ty
    })
}
impl Texture {
    fn sample(&self, slot: &Slot, f: Footprint, normal: bool) -> Result<[f64; 3], String> {
        let uv = self.transform.uv(f.uv)?;
        let (dx, dy) = (
            self.transform.derivative(f.dx),
            self.transform.derivative(f.dy),
        );
        let (w, h) = (self.levels[0].w as f64, self.levels[0].h as f64);
        let rho = (dx[0] * w)
            .hypot(dx[1] * h)
            .max((dy[0] * w).hypot(dy[1] * h));
        // Projected subpixel parallelogram's axis-aligned bounding box widths
        // in transformed texture UV. Used only for collapsed mirror-normal axes.
        let extent = std::array::from_fn(|j| dx[j].abs() + dy[j].abs());
        let max = (self.levels.len() - 1) as f64;
        // A zero/invalid footprint at numerical silhouette tangency is treated
        // conservatively only when non-finite: highest mip, never a sharp alias.
        let lod = if dx.iter().chain(&dy).all(|v| v.is_finite()) && rho.is_finite() {
            rho.max(1.).log2().clamp(0., max)
        } else {
            max
        };
        if !slot.linear {
            return Ok(sample_level(
                &self.levels[lod.round() as usize],
                slot,
                uv,
                normal,
                extent,
            ));
        }
        let lo = lod.floor() as usize;
        let hi = (lo + 1).min(self.levels.len() - 1);
        let t = lod - lo as f64;
        let a = sample_level(&self.levels[lo], slot, uv, normal, extent);
        if hi == lo || t == 0. {
            return Ok(a);
        }
        let b = sample_level(&self.levels[hi], slot, uv, normal, extent);
        Ok(std::array::from_fn(|j| a[j] * (1. - t) + b[j] * t))
    }
}
// Slot identity must include both wrap axes and filtering choice; equal file
// content under different slots is not sufficient. Image index already names
// one immutable typed image/transform, and these two callers use raw data.
fn same_raw_sampler(a: &Slot, b: &Slot) -> bool {
    let wrap_eq = |x, y| std::mem::discriminant(&x) == std::mem::discriminant(&y);
    a.image == b.image && a.linear == b.linear && wrap_eq(a.wrap_s, b.wrap_s) && wrap_eq(a.wrap_t, b.wrap_t)
}
impl TextureSet {
    pub fn prepare(inputs: &[TextureInput], working_gamut: usize) -> Result<Self, String> {
        if inputs.len() > MAX_TEXTURES || working_gamut > 7 {
            return Err("limit_exceeded: max64 material textures and working gamut_id 0..7".into());
        }
        let mut textures = Vec::with_capacity(inputs.len());
        let mut mip_bytes = 0;
        for input in inputs {
            crate::guard::check();
            input.transform.validate()?;
            let conv = Convert::new(input.domain, working_gamut)?;
            let base = match &input.source {
                Source::Tiff { path } => decode_tiff(path, input.domain, &conv, &mut mip_bytes)?,
                Source::Rgba8 {
                    width,
                    height,
                    rgba8,
                } => decode_inline(*width, *height, rgba8, &conv, &mut mip_bytes)?,
            };
            let normal_ok = base.texels.iter().all(|q| q[2] >= 0.5 && *q != [0.5; 3]);
            let mut levels = vec![base];
            while levels.last().unwrap().w != 1 || levels.last().unwrap().h != 1 {
                levels.push(downsample(levels.last().unwrap())?);
            }
            textures.push(Texture {
                domain: input.domain,
                transform: PreparedTransform::new(input.transform),
                levels,
                normal_ok,
            });
        }
        Ok(Self {
            textures,
            mip_bytes,
            working_gamut,
        })
    }
    pub fn len(&self) -> usize {
        self.textures.len()
    }
    pub fn is_empty(&self) -> bool {
        self.textures.is_empty()
    }
    pub fn mip_bytes(&self) -> usize {
        self.mip_bytes
    }
    /// The explicit color basis in which any Color-domain material pixels
    /// were prepared. Raw data-domain channels are never color-transformed.
    pub fn working_gamut(&self) -> usize {
        self.working_gamut
    }
    pub(super) fn validate_surface(&self, s: &Surface) -> Result<(), String> {
        let mut scalar = s.clone();
        scalar.base = None;
        scalar.metal_rough = None;
        scalar.occlusion = None;
        scalar.normal = None;
        scalar.validate(&[])?;
        for (slot, role) in [
            (&s.base, Role::Base),
            (&s.metal_rough, Role::MetalRough),
            (&s.occlusion, Role::Occlusion),
            (&s.normal, Role::Normal),
        ] {
            if let Some(slot) = slot {
                let image = self
                    .textures
                    .get(slot.image)
                    .ok_or("invalid_texture_binding: texture image index missing")?;
                if matches!(role, Role::Base) != matches!(image.domain, Domain::Color { .. }) {
                    return Err("invalid_texture_binding: color only for base; rough/metal/AO/normal are raw data".into());
                }
                if matches!(role, Role::Normal) && !image.normal_ok {
                    return Err("invalid_normal_map: every source texel must encode a nonzero outward tangent vector".into());
                }
                if matches!(role, Role::Normal) && !image.transform.authored.normal_compatible() {
                    return Err("unsupported_normal_transform: normal UV signed scales must have equal magnitude; rederive/bake nonuniform transformed tangent frames".into());
                }
            }
        }
        Ok(())
    }
    /// All opaque integer TIFF data texels have already been normalized to [0,1].
    pub(super) fn validate_absorber_map(&self, slot:&Slot)->Result<(),String>{
        let image=self.textures.get(slot.image).ok_or("invalid_thin_absorber: map index missing")?;
        if !matches!(image.domain,Domain::Data){return Err("invalid_thin_absorber: map must be dedicated raw data".into())}
        Ok(())
    }
    pub(super) fn absorber_map(&self,slot:&Slot,uv:[f64;2])->Result<V3,String>{
        let image=self.textures.get(slot.image).ok_or("invalid_thin_absorber: map index missing")?;
        let uv=image.transform.uv(uv)?;
        let value=sample_level(&image.levels[0],slot,uv,false,[0.;2]);
        Ok([value[0],value[1],value[2]])
    }
    /// Exact decoded level-zero scalar validation work for reviewed
    /// displacement; never count only the sampled lattice or scan a reused
    /// map repeatedly per bound source.
    pub(super) fn displacement_scalar_texels(&self, index:usize)->Result<usize,String>{
        let image=self.textures.get(index).ok_or("invalid_geometric_displacement: map index missing")?;
        if !matches!(image.domain,Domain::Data){return Err("invalid_geometric_displacement: raw scalar data map required".into());}
        Ok(image.levels[0].texels.len())
    }
    /// Dedicated raw grayscale mask, not a packed material/data/color slot.
    /// Alpha=1 on every original texel was already checked at preparation.
    pub(super) fn validate_cutout(&self, slot: &Slot) -> Result<(), String> {
        let image = self.textures.get(slot.image).ok_or("invalid_cutout_mask: image index missing")?;
        if !matches!(image.domain, Domain::Data) {
            return Err("invalid_cutout_mask: dedicated raw-data grayscale TIFF required".into());
        }
        for (i, p) in image.levels[0].texels.iter().enumerate() {
            if i % 65536 == 0 { crate::guard::check(); }
            if p[0] != p[1] || p[0] != p[2] {
                return Err("invalid_cutout_mask: all original RGB mask channels must be equal".into());
            }
        }
        Ok(())
    }
    /// A deterministic geometric contour in UV space, independent of camera
    /// and shadow footprints. The caller integrates actual spatial and
    /// temporal samples. Never threshold an averaged alpha mip: that changes
    /// the shape and can erase arbitrarily thin solid features.
    pub(super) fn cutout_mask(&self, slot: &Slot, uv: [f64; 2]) -> Result<f64, String> {
        let image = self.textures.get(slot.image).ok_or("invalid_cutout_mask: image index missing")?;
        let uv = image.transform.uv(uv)?;
        Ok(sample_level(&image.levels[0], slot, uv, false, [0.;2])[0])
    }
    pub(super) fn validate_cutout_uv(&self, slot: &Slot, uv: [f64;2]) -> Result<(), String> {
        let image = self.textures.get(slot.image).ok_or("invalid_cutout_mask: image index missing")?;
        image.transform.uv(uv).map(|_| ())
    }
    pub(super) fn evaluate(
        &self,
        s: &Surface,
        f: Footprint,
        n: V3,
        t: [f64; 4],
    ) -> Result<(Material, V3, f64), String> {
        self.evaluate_with_sampler(s, n, t, |slot, normal| {
            self.textures[slot.image].sample(slot, f, normal)
        })
    }
    fn evaluate_with_sampler(
        &self,
        s: &Surface,
        n: V3,
        t: [f64; 4],
        mut sample: impl FnMut(&Slot, bool) -> Result<[f64; 3], String>,
    ) -> Result<(Material, V3, f64), String> {
        let base = if let Some(slot) = &s.base {
            sample(slot, false)?
        } else {
            [1.; 3]
        };
        let mr = if let Some(slot) = &s.metal_rough {
            sample(slot, false)?
        } else {
            [1.; 3]
        };
        let ao = if let Some(slot) = &s.occlusion {
            // Packed AO/roughness/metal often share the exact data image and
            // sampling state. At this single hit the UV, derivative and mip
            // selection are identical. Reuse only exact identical raw slots;
            // never share a normal-map sample with its mirrored-sign rules.
            let q = if s.metal_rough.as_ref().is_some_and(|m| same_raw_sampler(m, slot)) {
                mr
            } else {
                sample(slot, false)?
            };
            1. + s.ao_strength * (q[0] - 1.)
        } else {
            1.
        };
        let map_n = if let Some(slot) = &s.normal {
            let q = sample(slot, true)?;
            // A tangent-space map must remain on the UV surface hemisphere.
            if q[2] < 0.5 {
                return Err("invalid_normal_map: tangent-space Z must be nonnegative".into());
            }
            let xy = self.textures[slot.image].transform.normal_orthogonal([
                (2. * q[0] - 1.) * s.normal_scale,
                (2. * q[1] - 1.) * s.normal_scale,
            ]);
            let local = unit([xy[0], xy[1], 2. * q[2] - 1.])?;
            let txyz = [t[0], t[1], t[2]];
            let tangent = unit(sub(txyz, n.map(|v| v * dot(n, txyz))))?;
            let bitangent = cross(n, tangent).map(|v| v * t[3]);
            unit(std::array::from_fn(|j| {
                local[0] * tangent[j] + local[1] * bitangent[j] + local[2] * n[j]
            }))?
        } else {
            n
        };
        Ok((
            Material {
                albedo: std::array::from_fn(|j| s.albedo[j] * base[j]),
                metallic: s.metallic * mr[2],
                roughness: (s.roughness * mr[1]).max(0.001),
            },
            map_n,
            ao,
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn input(w: usize, h: usize, p: Vec<u8>, domain: Domain) -> TextureInput {
        TextureInput {
            source: Source::Rgba8 {
                width: w,
                height: h,
                rgba8: p,
            },
            domain,
            transform: Transform::default(),
        }
    }
    fn slot(linear: bool, wrap: Wrap) -> Slot {
        Slot {
            image: 0,
            wrap_s: wrap,
            wrap_t: wrap,
            linear,
        }
    }
    fn f(uv: [f64; 2]) -> Footprint {
        Footprint {
            uv,
            dx: [0.; 2],
            dy: [0.; 2],
        }
    }
    fn close(a: f64, b: f64) {
        assert!((a - b).abs() < 2e-7, "{a} vs {b}");
    }
    #[test]
    fn color_decoded_before_filter_and_independent_rec709_ap1_reference() {
        let input_a = input(
            2,
            1,
            vec![0, 0, 0, 255, 255, 255, 255, 255],
            Domain::Color {
                gamut_id: 0,
                transfer: Transfer::Srgb,
            },
        );
        let set = TextureSet::prepare(&[input_a], 0).unwrap();
        let got = set.textures[0]
            .sample(&slot(true, Wrap::Clamp), f([0.5, 0.5]), false)
            .unwrap();
        assert_eq!(got, [0.5; 3]);
        let red = input(
            1,
            1,
            vec![128, 0, 0, 255],
            Domain::Color {
                gamut_id: 0,
                transfer: Transfer::Srgb,
            },
        );
        let set = TextureSet::prepare(&[red], 3).unwrap();
        let got = set.textures[0]
            .sample(&slot(true, Wrap::Clamp), f([0.5; 2]), false)
            .unwrap();
        // Independent RGB XYZ/chromatic adaptation matrix: Rec709/D65 -> AP1/D60.
        let linear = ((128. / 255. + 0.055_f64) / 1.055).powf(2.4);
        for (g, e) in got
            .into_iter()
            .zip([0.6130974, 0.07019372, 0.02061559].map(|v| v * linear))
        {
            close(g, e);
        }
    }
    #[test]
    fn npot_mip_keeps_global_area_mean_and_minification_takes_coarsest_level() {
        let p: Vec<u8> = (0..15).flat_map(|i| [i * 17, 0, 255, 255]).collect();
        let set = TextureSet::prepare(&[input(3, 5, p, Domain::Data)], 0).unwrap();
        let image = &set.textures[0];
        assert_eq!(
            image.levels.iter().map(|l| (l.w, l.h)).collect::<Vec<_>>(),
            vec![(3, 5), (1, 2), (1, 1)]
        );
        let expected = (0..15).map(|i| f64::from(i * 17) / 255.).sum::<f64>() / 15.;
        close(
            f64::from(image.levels.last().unwrap().texels[0][0]),
            expected,
        );
        for uv in [[0.01, 0.99], [100.2, -10.4]] {
            let q = image
                .sample(
                    &slot(true, Wrap::Repeat),
                    Footprint {
                        uv,
                        dx: [100., 0.],
                        dy: [0., 100.],
                    },
                    false,
                )
                .unwrap();
            close(q[0], expected);
            assert_eq!(q[1], 0.);
            assert_eq!(q[2], 1.);
        }
        let q = image
            .sample(
                &slot(true, Wrap::Repeat),
                Footprint {
                    uv: [0.2, 0.4],
                    dx: [f64::NAN, 0.],
                    dy: [0., 1.],
                },
                false,
            )
            .unwrap();
        close(q[0], expected);
    }
    #[test]
    fn transformed_uv_and_signed_wrap_address_exact() {
        let mut a = input(
            2,
            2,
            vec![
                255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255, 255, 255, 255, 255,
            ],
            Domain::Data,
        );
        a.transform = Transform {
            scale: [2., 1.],
            rotation_deg: 90.,
            offset: [1., 0.],
        };
        let set = TextureSet::prepare(&[a], 0).unwrap();
        let image = &set.textures[0];
        let q = |uv, wrap| image.sample(&slot(false, wrap), f(uv), false).unwrap();
        // uv'=(1-v,2u) with top-left image origin.
        assert_eq!(q([0.125, 0.75], Wrap::Clamp), [1., 0., 0.]);
        assert_eq!(q([0.125, 0.25], Wrap::Clamp), [0., 1., 0.]);
        assert_eq!(q([0.375, 0.75], Wrap::Clamp), [0., 0., 1.]);
        assert_eq!(q([-0.125, 0.75], Wrap::Repeat), [0., 0., 1.]);
        assert_eq!(q([-0.125, 0.75], Wrap::Mirror), [1., 0., 0.]);
    }
    fn surface() -> Surface {
        Surface {
            albedo: [1.; 3],
            metallic: 0.,
            roughness: 0.5,
            base: None,
            metal_rough: None,
            occlusion: None,
            normal: None,
            ao_strength: 1.,
            normal_scale: 1.,
            double_sided: false,
        }
    }
    #[test]
    fn normal_uv_rotation_and_mirrored_repeat_reflect_direction_before_filtering() {
        let mut a = input(1, 1, vec![255, 128, 255, 255], Domain::Data);
        let local = unit([1., 1. / 255., 1.]).unwrap();
        let mut s = surface();
        s.normal = Some(slot(true, Wrap::Mirror));
        let set = TextureSet::prepare(&[a.clone()], 0).unwrap();
        set.validate_surface(&s).unwrap();
        let n = [0., 0., 1.];
        let t = [1., 0., 0., 1.];
        let get = |uv| set.evaluate(&s, f(uv), n, t).unwrap().1;
        for (g, e) in get([0.5; 2]).into_iter().zip(local) {
            close(g, e);
        }
        for (g, e) in get([1.5, 0.5])
            .into_iter()
            .zip([-local[0], local[1], local[2]])
        {
            close(g, e);
        }
        close(get([1., 0.5])[0], 0.); // mirrored tangent sign flips across seam before blending
        a.transform.rotation_deg = 90.;
        a.transform.offset = [1., 0.];
        let set = TextureSet::prepare(&[a.clone()], 0).unwrap();
        s.normal = Some(slot(true, Wrap::Repeat));
        let got = set.evaluate(&s, f([0.5; 2]), n, t).unwrap().1;
        for (g, e) in got.into_iter().zip([local[1], -local[0], local[2]]) {
            close(g, e);
        }
        a.transform.scale = [1., 2.];
        let set = TextureSet::prepare(&[a], 0).unwrap();
        assert!(set.validate_surface(&s).is_err());
    }
    #[test]
    fn collapsed_mirror_normal_axes_cancel_complete_periods_not_tile_parity() {
        let a = input(1, 4, [255u8, 255, 255, 255].repeat(4), Domain::Data);
        let set = TextureSet::prepare(&[a], 0).unwrap();
        let image = &set.textures[0];
        for linear in [false, true] {
            let slot = slot(linear, Wrap::Mirror);
            for uv in [[0.1, 0.7], [1.5, -2.3], [-0.7, 1.1], [0.99, 0.01]] {
                // Two full reflected periods in U, one period in V.
                let q = image
                    .sample(
                        &slot,
                        Footprint {
                            uv,
                            dx: [4., 0.],
                            dy: [0., 2.],
                        },
                        true,
                    )
                    .unwrap();
                assert!((q[0] - 0.5).abs() < 1e-12 && (q[1] - 0.5).abs() < 1e-12);
                assert_eq!(q[2], 1.);
                // Data/color channels are not direction signs and remain unchanged.
                assert_eq!(
                    image
                        .sample(
                            &slot,
                            Footprint {
                                uv,
                                dx: [4., 0.],
                                dy: [0., 2.]
                            },
                            false
                        )
                        .unwrap(),
                    [1.; 3]
                );
            }
            // Even when V has not collapsed to one texel, a broad U footprint
            // cancels the sign on its already-1-texel mip axis.
            let q = image
                .sample(
                    &slot,
                    Footprint {
                        uv: [0.37, 0.5],
                        dx: [2., 0.],
                        dy: [0., 0.01],
                    },
                    true,
                )
                .unwrap();
            assert!((q[0] - 0.5).abs() < 1e-12);
            // Independent numerical box integral of unit alternating tile signs.
            for (center, extent) in [(-0.38, 1.25), (0.25, 2.6), (1.17, 3.2), (-3.4, 1.9)] {
                let count = 65536;
                let mut sum = 0.;
                for k in 0..count {
                    let x = center - extent / 2. + extent * (k as f64 + 0.5) / count as f64;
                    sum += if (x.floor() as i64).rem_euclid(2) == 0 {
                        1.
                    } else {
                        -1.
                    };
                }
                let expect = 0.5 + 0.5 * sum / count as f64;
                let q = image
                    .sample(
                        &slot,
                        Footprint {
                            uv: [center, 0.5],
                            dx: [extent, 0.],
                            dy: [0., 0.001],
                        },
                        true,
                    )
                    .unwrap();
                assert!(
                    (q[0] - expect).abs() < 4e-5,
                    "{} vs {}, center {}, extent {}",
                    q[0],
                    expect,
                    center,
                    extent
                );
            }
        }
    }
    #[test]
    fn mandatory_aggregate_mips_respect_session_limit_without_counting_allocator() {
        let p=vec![128u8;64*64*4];
        let mut p=p;for a in p.chunks_exact_mut(4){a[3]=255;}
        let inputs=[input(64,64,p.clone(),Domain::Data),input(64,64,p,Domain::Data)];
        let one=mip_cost(64,64).unwrap();
        let mut limit=crate::resource_limits::current();
        limit.memory_bytes=(one+2048) as u64;
        let _scope=crate::resource_limits::install(limit);
        let err=TextureSet::prepare(&inputs,0).err().expect("aggregate mandatory mips must refuse");
        assert!(err.contains("mandatory material texture mips"),"{err}");
    }

    // Previous sampler arithmetic, independent of the new PreparedTransform
    // or packed-slot coalescing. Pin all returned finite bits rather than
    // comparing two call sites through the same optimized transform.
    fn legacy_derivative(t: &Transform, uv: [f64; 2]) -> [f64; 2] {
        let (s,c)=t.rotation_deg.to_radians().sin_cos();
        let (x,y)=(uv[0]*t.scale[0],uv[1]*t.scale[1]);
        [c*x-s*y,s*x+c*y]
    }
    fn legacy_uv(t:&Transform, p:[f64;2])->Result<[f64;2],String>{
        let q=legacy_derivative(t,p);
        let q=[q[0]+t.offset[0],q[1]+t.offset[1]];
        if q.iter().any(|v|!v.is_finite()||v.abs()>1e9){return Err("invalid_texture_uv: transformed UV outside finite abs<=1e9".into());}
        Ok(q)
    }
    fn legacy_pullback(t:&Transform,p:[f64;2])->[f64;2]{
        let(s,c)=t.rotation_deg.to_radians().sin_cos();
        [(c*p[0]+s*p[1])*t.scale[0].signum(),(-s*p[0]+c*p[1])*t.scale[1].signum()]
    }
    fn legacy_sample(image:&Texture,slot:&Slot,f:Footprint,normal:bool)->Result<[f64;3],String>{
        let t=&image.transform.authored;
        let uv=legacy_uv(t,f.uv)?;
        let(dx,dy)=(legacy_derivative(t,f.dx),legacy_derivative(t,f.dy));
        let(w,h)=(image.levels[0].w as f64,image.levels[0].h as f64);
        let rho=(dx[0]*w).hypot(dx[1]*h).max((dy[0]*w).hypot(dy[1]*h));
        let extent=std::array::from_fn(|j|dx[j].abs()+dy[j].abs());
        let max=(image.levels.len()-1) as f64;
        let lod=if dx.iter().chain(&dy).all(|v|v.is_finite())&&rho.is_finite(){rho.max(1.).log2().clamp(0.,max)}else{max};
        if !slot.linear{return Ok(sample_level(&image.levels[lod.round() as usize],slot,uv,normal,extent));}
        let lo=lod.floor() as usize;let hi=(lo+1).min(image.levels.len()-1);let t=lod-lo as f64;
        let a=sample_level(&image.levels[lo],slot,uv,normal,extent);
        if hi==lo||t==0.{return Ok(a);}
        let b=sample_level(&image.levels[hi],slot,uv,normal,extent);
        Ok(std::array::from_fn(|j|a[j]*(1.-t)+b[j]*t))
    }
    #[test]
    fn prepared_texture_transform_and_filter_match_previous_sampler_bits(){
        let pixels:Vec<u8>=(0..15u8).flat_map(|i|[i*17,255-i*13,190+i*3,255]).collect();
        let footprints=[
            Footprint{uv:[-0.,0.],dx:[-0.,0.],dy:[0.,-0.]},
            Footprint{uv:[-0.37,1.22],dx:[0.31,-0.04],dy:[-0.16,0.71]},
            Footprint{uv:[3.4,-2.38],dx:[14.,-9.],dy:[3.,11.]},
            Footprint{uv:[0.19,0.87],dx:[f64::INFINITY,0.],dy:[0.,1.]},
            Footprint{uv:[0.19,0.87],dx:[f64::NAN,0.],dy:[0.,-1.]},
            Footprint{uv:[0.19,0.87],dx:[1e300,-1e300],dy:[2e300,3e300]},
            Footprint{uv:[f64::INFINITY,0.],dx:[0.;2],dy:[0.;2]},
            Footprint{uv:[1.1e12,-3.],dx:[0.;2],dy:[0.;2]},
        ];
        let mut compared=0usize;
        for rotation in [-0.,0.,-90.,27.3,179.999,3600.] {
            for scale in [[1.,1.],[-1.,1.],[1.,-1.],[-2.,-2.],[2.,0.7]] {
                let tr=Transform{offset:[-0.,0.23],scale,rotation_deg:rotation};
                let mut source=input(3,5,pixels.clone(),Domain::Data);source.transform=tr;
                let set=TextureSet::prepare(&[source],0).unwrap();let image=&set.textures[0];
                for vec in [[-0.,0.],[0.,-0.],[-0.31,0.63],[0.8,-0.2]] {
                    assert_eq!(image.transform.derivative(vec).map(f64::to_bits),legacy_derivative(&tr,vec).map(f64::to_bits));
                    assert_eq!(image.transform.normal_orthogonal(vec).map(f64::to_bits),legacy_pullback(&tr,vec).map(f64::to_bits));
                }
                for f in footprints {for ws in [Wrap::Clamp,Wrap::Repeat,Wrap::Mirror]{for wt in [Wrap::Clamp,Wrap::Repeat,Wrap::Mirror]{for linear in [false,true]{for norm in [false,true]{
                    let slot=Slot{image:0,wrap_s:ws,wrap_t:wt,linear};
                    let a=image.sample(&slot,f,norm).map(|v|v.map(f64::to_bits));
                    let b=legacy_sample(image,&slot,f,norm).map(|v|v.map(f64::to_bits));
                    assert_eq!(a,b,"rotation {rotation}; scale {scale:?}; linear {linear}; normal {norm}");compared+=1;
                }}}}}
            }
        }
        assert_eq!(compared,8640);
    }
    fn legacy_evaluate(set:&TextureSet,s:&Surface,f:Footprint,n:V3,t:[f64;4])->Result<(Material,V3,f64),String>{
        let sample=|slot:&Slot,normal:bool|legacy_sample(&set.textures[slot.image],slot,f,normal);
        let base=if let Some(slot)=&s.base{sample(slot,false)?}else{[1.;3]};
        let mr=if let Some(slot)=&s.metal_rough{sample(slot,false)?}else{[1.;3]};
        let ao=if let Some(slot)=&s.occlusion{1.+s.ao_strength*(sample(slot,false)?[0]-1.)}else{1.};
        let map_n=if let Some(slot)=&s.normal{
            let q=sample(slot,true)?;
            if q[2]<0.5{return Err("invalid_normal_map: tangent-space Z must be nonnegative".into());}
            let xy=legacy_pullback(&set.textures[slot.image].transform.authored,[(2.*q[0]-1.)*s.normal_scale,(2.*q[1]-1.)*s.normal_scale]);
            let local=unit([xy[0],xy[1],2.*q[2]-1.])?;
            let txyz=[t[0],t[1],t[2]];
            let tangent=unit(sub(txyz,n.map(|v|v*dot(n,txyz))))?;
            let bitangent=cross(n,tangent).map(|v|v*t[3]);
            unit(std::array::from_fn(|j|local[0]*tangent[j]+local[1]*bitangent[j]+local[2]*n[j]))?
        }else{n};
        Ok((Material{albedo:std::array::from_fn(|j|s.albedo[j]*base[j]),metallic:s.metallic*mr[2],roughness:(s.roughness*mr[1]).max(0.001)},map_n,ao))
    }
    fn material_bits(q:(Material,V3,f64))->[u64;9]{
        let(m,n,ao)=q;[m.albedo[0],m.albedo[1],m.albedo[2],m.metallic,m.roughness,n[0],n[1],n[2],ao].map(f64::to_bits)
    }
    #[test]
    fn packed_arm_exact_raw_sampler_reduces_one_filter_call_not_normal_or_differing_slots(){
        let base=vec![128,64,192,255,200,50,20,255,30,220,90,255,220,200,60,255];
        let data=vec![5,64,160,255,255,192,210,255,80,64,255,255,220,140,191,255];
        let mut color=input(2,2,base,Domain::Color{gamut_id:0,transfer:Transfer::Srgb});color.transform.rotation_deg=-27.3;
        let mut arm=input(2,2,data.clone(),Domain::Data);arm.transform=Transform{offset:[-0.,1.23],scale:[-2.,2.],rotation_deg:90.};
        // Same raw image deliberately used as a normal also: where both
        // channels satisfy normal role, mirror-sign sampling must remain separate.
        let norm=input(2,2,data,Domain::Data);
        let set=TextureSet::prepare(&[color,arm,norm],0).unwrap();
        let mut s=surface();s.albedo=[0.82,0.6,0.9];s.metallic=0.73;s.roughness=0.652;s.ao_strength=0.77;s.normal_scale=0.81;
        let arm_slot=Slot{image:1,wrap_s:Wrap::Mirror,wrap_t:Wrap::Repeat,linear:true};
        s.base=Some(Slot{image:0,wrap_s:Wrap::Clamp,wrap_t:Wrap::Repeat,linear:true});s.metal_rough=Some(arm_slot.clone());
        let footprints=[Footprint{uv:[-0.57,1.29],dx:[0.093,0.07],dy:[0.19,-0.07]},Footprint{uv:[-0.,0.],dx:[0.,-0.],dy:[-0.,0.]},Footprint{uv:[0.32,-1.6],dx:[3.19,-4.8],dy:[-1.3,6.3]}];
        let variants=[arm_slot.clone(),Slot{wrap_s:Wrap::Clamp,..arm_slot.clone()},Slot{wrap_t:Wrap::Mirror,..arm_slot.clone()},Slot{linear:false,..arm_slot.clone()},Slot{image:2,..arm_slot.clone()}];
        for (variant,occ) in variants.into_iter().enumerate(){for normal_image in [1,2]{
            s.occlusion=Some(occ.clone());s.normal=Some(Slot{image:normal_image,..arm_slot.clone()});set.validate_surface(&s).unwrap();
            for f in footprints {for t in [[1.,0.,0.,-1.],[1.,0.,0.,1.]]{
                let n=[0.,0.,1.];let mut calls=Vec::new();
                let got=set.evaluate_with_sampler(&s,n,t,|slot,is_normal|{calls.push((slot.image,is_normal));set.textures[slot.image].sample(slot,f,is_normal)}).unwrap();
                let expected=legacy_evaluate(&set,&s,f,n,t).unwrap();
                assert_eq!(material_bits(got),material_bits(expected));
                assert_eq!(material_bits(set.evaluate(&s,f,n,t).unwrap()),material_bits(legacy_evaluate(&set,&s,f,n,t).unwrap()));
                assert_eq!(calls.len(),if variant==0{3}else{4});
                assert_eq!(calls.iter().filter(|(_,is_normal)|*is_normal).count(),1);
                assert_eq!(*calls.last().unwrap(),(normal_image,true),"normal role cannot reuse raw MR or AO sample");
            }}
        }}
        // No metallic-roughness slot: AO must still read its data image.
        s.metal_rough=None;s.occlusion=Some(arm_slot);s.normal=None;let f=footprints[0];let n=[0.,0.,1.];let t=[1.,0.,0.,1.];let mut reads=0;
        let a=set.evaluate_with_sampler(&s,n,t,|slot,is_normal|{reads+=1;set.textures[slot.image].sample(slot,f,is_normal)}).unwrap();
        assert_eq!(material_bits(a),material_bits(legacy_evaluate(&set,&s,f,n,t).unwrap()));assert_eq!(reads,2);
    }

}
