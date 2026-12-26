//! Exact external flat EXR geometry-channel checkout against an SHA-256
//! pinned, native-decoded registered RGBA picture. This is not inferred
//! depth/normal estimation, deep compositing or a temporal correspondence.
use super::kit::*;
use crate::{
    effects::{Frame, Params},
    model::{Clip, Project, Source, Track},
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    io::Read,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, OnceLock},
};

#[path = "flat_exr_aux/motion.rs"]
mod motion;

pub(crate) const KIND: &str = "flat_exr_aux";
pub(crate) const CRYPTO_EFFECT: &str = "cryptomatte_select";
const CACHE_CAP: usize = 128 * 1024 * 1024;
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum Alpha {
    Straight,
    Associated,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum Axes {
    CameraRightDownAway,
    CameraRightUpToward,
}
#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Spec {
    part_index: usize,
    depth: String,
    coverage: String,
    normals: Option<[String; 3]>,
    normal_axes: Option<Axes>,
    beauty_alpha: Alpha,
    depth_convention: String,
    depth_units: String,
    beauty_sha256: String,
    aux_sha256: String,
    beauty_gamut: usize,
    beauty_white_bits: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    crypto_layer: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    motion: Option<motion::MotionSpec>,
}
impl Spec {
    fn check(&self) -> Result<(), String> {
        if self.part_index > 255
            || (self.crypto_layer.is_none()
                && self.motion.is_none()
                && (self.depth_convention != "camera_axis_positive"
                    || self.depth_units.trim().is_empty()
                    || self.depth_units.len() > 64))
            || self.beauty_gamut > 7
            || !(1. ..=10000.).contains(&f64::from_bits(self.beauty_white_bits))
            || self.normals.is_some() != self.normal_axes.is_some()
            || (self.crypto_layer.is_some() && self.motion.is_some())
        {
            return Err("flat EXR auxiliary binding requires explicit camera_axis_positive depth units, part_index 0..255, and a normal convention iff XYZ are present".into());
        }
        if let Some(layer) = &self.crypto_layer {
            if layer.is_empty()
                || layer.len() > 200
                || !layer.bytes().all(|v| v.is_ascii_graphic())
                || !self.depth.is_empty()
                || !self.coverage.is_empty()
                || !self.depth_convention.is_empty()
                || !self.depth_units.is_empty()
                || self.normals.is_some()
                || self.normal_axes.is_some()
            {
                return Err("Cryptomatte attachment needs an exact single layer prefix and no depth/normal route".into());
            }
        } else if let Some(m) = &self.motion {
            if !self.depth.is_empty()
                || !self.depth_convention.is_empty()
                || !self.depth_units.is_empty()
                || self.normals.is_some()
                || self.normal_axes.is_some()
            {
                return Err("external motion attachment is one exact motion/coverage route, not a depth/normal interpretation".into());
            }
            m.check(&self.coverage)?;
        } else {
            let mut seen = BTreeSet::new();
            for ch in [&self.depth, &self.coverage]
                .into_iter()
                .chain(self.normals.iter().flatten())
            {
                if ch.is_empty() || ch.len() > 255 || !seen.insert(ch.as_str()) {
                    return Err(
                        "flat EXR auxiliary routes must have distinct nonempty channel names"
                            .into(),
                    );
                }
            }
        }
        for h in [&self.beauty_sha256, &self.aux_sha256] {
            if h.len() != 64
                || !h
                    .bytes()
                    .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
            {
                return Err("flat EXR auxiliary binding requires lowercase SHA-256 of the original picture and map".into());
            }
        }
        Ok(())
    }
}
fn spec<'a>(
    params: &Params,
    strings: &'a BTreeMap<String, String>,
) -> Result<(Spec, &'a str), String> {
    if !params.is_empty()
        || strings
            .keys()
            .any(|k| !matches!(k.as_str(), "aux_path" | "profile"))
    {
        return Err(
            "flat EXR auxiliary binding is static, cannot animate, wrap or mask the registration"
                .into(),
        );
    }
    let path = strings
        .get("aux_path")
        .filter(|v| !v.trim().is_empty())
        .ok_or("missing registered auxiliary EXR path")?;
    let s: Spec = serde_json::from_str(
        strings
            .get("profile")
            .ok_or("missing registered auxiliary profile (use attach_flat_exr_aux)")?,
    )
    .map_err(|e| format!("bad registered EXR auxiliary profile: {e}"))?;
    s.check()?;
    Ok((s, path.as_str()))
}

pub(crate) fn bound(c: &Clip) -> bool {
    c.effects.first().is_some_and(|e| e.kind == KIND)
}
fn binding(c: &Clip) -> Result<(Spec, &str), String> {
    let e = c
        .effects
        .first()
        .filter(|e| e.kind == KIND)
        .ok_or("registered EXR auxiliary binding must be first in source effect stack")?;
    spec(&e.params, &e.strings)
}
fn source_path(p: &Project, c: &Clip) -> Result<PathBuf, String> {
    let Source::Media { asset } = &c.source else {
        return Err("flat EXR auxiliary binding needs a registered full-float still EXR picture, not RGB-estimated geometry".into());
    };
    let a = p
        .assets
        .get(asset)
        .ok_or("registered EXR picture asset missing")?;
    let path = PathBuf::from(p.resolve(&a.path));
    if !path
        .extension()
        .is_some_and(|v| v.eq_ignore_ascii_case("exr"))
        || (a.width, a.height) != (p.width, p.height)
    {
        return Err(
            "registered EXR picture must be a static float32 EXR at exact project dimensions"
                .into(),
        );
    }
    let transfer = c.props.get("input_transfer");
    if !p.color_pipeline.enabled
        || p.color_pipeline.is_reference_display_master()
        || !p.v10()
        || transfer.is_some_and(|t| !t.keys.is_empty() || !t.expr.is_empty())
        || transfer.map_or(p.color_pipeline.input_transfer as f64, |t| t.base) != 0.
    {
        return Err("registered external EXR picture requires current managed scene-linear project and explicit linear input transfer (0)".into());
    }
    check_source_clock(c)?;
    Ok(path)
}
fn check_source_clock(c: &Clip) -> Result<(), String> {
    if c.in_point != 0.
        || c.speed != 1.
        || c.speed_curve.is_some()
        || c.analytic_speed_curve.is_some()
        || c.time_remap.is_some()
        || !matches!(c.time_mode, crate::model::TimeMode::Normal)
        || c.posterize_fps != 0.
        || crate::reframe::active(c)
        || c.props
            .get("flow_blur")
            .is_some_and(|v| v.base != 0. || !v.keys.is_empty() || !v.expr.is_empty())
    {
        return Err("registered EXR auxiliary picture forbids source reframe, media-time remap, flow blur and posterize".into());
    }
    Ok(())
}
fn input_gamut(p: &Project, c: &Clip) -> Result<usize, String> {
    let prop = c.props.get("input_gamut");
    let g = prop.map_or(p.color_pipeline.input_gamut as f64, |v| v.base);
    if prop.is_some_and(|q| !q.keys.is_empty() || !q.expr.is_empty())
        || !g.is_finite()
        || g.fract() != 0.
        || !(0. ..=7.).contains(&g)
    {
        return Err("registered EXR beauty input gamut must be static and declared".into());
    }
    Ok(g as usize)
}
fn check_input_binding(p: &Project, c: &Clip, s: &Spec) -> Result<(), String> {
    if input_gamut(p, c)? != s.beauty_gamut
        || p.color_pipeline.reference_white.to_bits() != s.beauty_white_bits
    {
        return Err("registered EXR beauty input gamut/reference white changed; explicitly reattach with declared color interpretation".into());
    }
    Ok(())
}
fn canonical_file(path: &Path) -> Result<(PathBuf, crate::deps::FileStat), String> {
    let path = path
        .canonicalize()
        .map_err(|e| format!("registered EXR source: {e}"))?;
    if !path
        .extension()
        .is_some_and(|v| v.eq_ignore_ascii_case("exr"))
    {
        return Err("registered flat EXR source must have .exr extension".into());
    }
    let st = crate::deps::stat(&path).ok_or("registered auxiliary path must be a regular file")?;
    // Explicit bound on full-file SHA verification for still sources.
    if st.size == 0 || st.size > (4u64 << 30) {
        return Err("registered EXR must have 1 byte..4 GiB".into());
    }
    Ok((path, st))
}
fn hash(path: &Path, stamp: &crate::deps::FileStat) -> Result<String, String> {
    crate::resource_limits::reserve(1 << 20)?;
    let mut f = std::fs::File::open(path).map_err(|e| format!("registered EXR hash: {e}"))?;
    let mut h = crate::deps::Sha256::new();
    let mut buf = vec![0u8; 1 << 20];
    let mut count = 0u64;
    loop {
        crate::guard::check();
        let n = f.read(&mut buf).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        count = count
            .checked_add(n as u64)
            .ok_or("registered EXR hash byte overflow")?;
        if count > stamp.size {
            return Err("registered EXR changed during hash".into());
        }
        h.update(&buf[..n]);
    }
    if count != stamp.size || crate::deps::stat(path).as_ref() != Some(stamp) {
        return Err("registered EXR changed during hash".into());
    }
    Ok(h.finish_hex())
}
#[derive(PartialEq, Eq, Clone)]
struct Key {
    beauty: PathBuf,
    beauty_stamp: crate::deps::FileStat,
    aux: PathBuf,
    aux_stamp: crate::deps::FileStat,
    spec: Spec,
    dims: (usize, usize),
}
impl Key {
    fn new(p: &Project, c: &Clip, s: Spec, aux: &str) -> Result<Self, String> {
        check_input_binding(p, c, &s)?;
        if let Some(m) = &s.motion {
            m.required_offset(p.fps)?;
        }
        let (beauty, beauty_stamp) = canonical_file(&source_path(p, c)?)?;
        let (aux, aux_stamp) = canonical_file(Path::new(&p.resolve(aux)))?;
        Ok(Self {
            beauty,
            beauty_stamp,
            aux,
            aux_stamp,
            spec: s,
            dims: (p.width as usize, p.height as usize),
        })
    }
    fn verify(&self) -> Result<(), String> {
        if hash(&self.beauty, &self.beauty_stamp)? != self.spec.beauty_sha256
            || hash(&self.aux, &self.aux_stamp)? != self.spec.aux_sha256
        {
            return Err("registered picture or auxiliary original bytes changed; explicitly reattach the matched pair".into());
        }
        Ok(())
    }
    fn unchanged(&self) -> Result<(), String> {
        if crate::deps::stat(&self.beauty).as_ref() != Some(&self.beauty_stamp)
            || crate::deps::stat(&self.aux).as_ref() != Some(&self.aux_stamp)
        {
            return Err("registered EXR pair changed during sample checkout".into());
        }
        Ok(())
    }
}
struct Pair {
    planes: Arc<kimo_ec::AuxChannels>,
    crypto: Option<crate::color::exr_channels::CryptoLayer>,
}
static CACHE: OnceLock<Mutex<Option<(Key, Arc<Pair>)>>> = OnceLock::new();
static DECODE: Mutex<()> = Mutex::new(());
fn cache() -> &'static Mutex<Option<(Key, Arc<Pair>)>> {
    CACHE.get_or_init(|| Mutex::new(None))
}
fn alpha_match(f: &Frame, coverage: &[f32]) -> Result<(), String> {
    if f.d.len()
        != coverage
            .len()
            .checked_mul(4)
            .ok_or("external coverage size overflow")?
    {
        return Err("registered EXR coverage does not match picture samples".into());
    }
    for (i, (p, a)) in f.d.chunks_exact(4).zip(coverage).enumerate() {
        if i % 65536 == 0 {
            crate::guard::check()
        }
        if !p[3].is_finite() || (p[3] - a).abs() > 2e-5 {
            return Err(format!("registered EXR coverage differs from actual picture alpha at ({},{}): {} vs {}; use matching beauty/coverage",i%f.w,i/f.w,p[3],a));
        }
    }
    Ok(())
}

fn load_pair(k: Key) -> Result<Arc<Pair>, String> {
    if let Some((old, pair)) = &*cache().lock().unwrap_or_else(|e| e.into_inner()) {
        if old == &k {
            crate::resource_limits::reserve(0)?;
            return Ok(pair.clone());
        }
    }
    let _decoder = loop {
        match DECODE.try_lock() {
            Ok(g) => break g,
            Err(std::sync::TryLockError::Poisoned(e)) => break e.into_inner(),
            Err(std::sync::TryLockError::WouldBlock) => {
                crate::guard::check();
                std::thread::sleep(std::time::Duration::from_millis(5))
            }
        }
    };
    {
        let mut c = cache().lock().unwrap_or_else(|e| e.into_inner());
        if let Some((old, pair)) = &*c {
            if old == &k {
                crate::resource_limits::reserve(0)?;
                return Ok(pair.clone());
            }
        }
        *c = None;
    }
    k.verify()?;
    let (beauty, beauty_reg) = crate::color::exr_channels::registered_beauty(
        &k.beauty,
        k.dims,
        k.spec.beauty_alpha == Alpha::Associated,
        k.spec.beauty_gamut,
        f64::from_bits(k.spec.beauty_white_bits),
        k.spec.crypto_layer.is_some(),
    )?;
    if let Some(layer) = &k.spec.crypto_layer {
        let (crypto, reg) = crate::color::exr_channels::registered_crypto(
            &k.aux,
            k.spec.part_index,
            layer,
            k.dims,
            &beauty,
        )?;
        if reg != beauty_reg {
            return Err(
                "Cryptomatte display windows or camera/world-to-NDC matrices disagree".into(),
            );
        }
        let n = k
            .dims
            .0
            .checked_mul(k.dims.1)
            .ok_or("Cryptomatte canvas overflow")?;
        crate::resource_limits::reserve(
            n.checked_mul(4)
                .ok_or("Cryptomatte alpha memory overflow")?,
        )?;
        let mut a = kimo_ec::AuxChannels::new(
            k.dims.0 as u32,
            k.dims.1 as u32,
            (k.dims.1 as f32 / 1080.) as f64,
        );
        a.channels.push((
            "Coverage".into(),
            beauty.d.chunks_exact(4).map(|p| p[3]).collect(),
        ));
        k.unchanged()?;
        let bytes = crypto.bytes().saturating_add(n.saturating_mul(4));
        let pair = Arc::new(Pair {
            planes: Arc::new(a),
            crypto: Some(crypto),
        });
        if bytes
            <= CACHE_CAP.min(
                (crate::resource_limits::current().memory_bytes / 8).min(usize::MAX as u64)
                    as usize,
            )
        {
            *cache().lock().unwrap_or_else(|e| e.into_inner()) = Some((k, pair.clone()));
        }
        return Ok(pair);
    }
    if let Some(m) = &k.spec.motion {
        let (planes, bytes) = m.planes(&k, &beauty, &beauty_reg)?;
        k.unchanged()?;
        let pair = Arc::new(Pair {
            planes: Arc::new(planes),
            crypto: None,
        });
        if bytes
            <= CACHE_CAP.min(
                (crate::resource_limits::current().memory_bytes / 8).min(usize::MAX as u64)
                    as usize,
            )
        {
            *cache().lock().unwrap_or_else(|e| e.into_inner()) = Some((k, pair.clone()));
        }
        return Ok(pair);
    }
    let names = k
        .spec
        .normals
        .as_ref()
        .map(|n| [n[0].as_str(), n[1].as_str(), n[2].as_str()]);
    let (z, n, aux_reg) = crate::color::exr_channels::registered_aux(
        &k.aux,
        k.spec.part_index,
        &k.spec.depth,
        &k.spec.coverage,
        names,
        k.dims,
    )?;
    if beauty_reg != aux_reg {
        return Err(
            "registered EXR display windows or declared camera/world-to-NDC matrices disagree"
                .into(),
        );
    }
    let len = z.len();
    let channels = if n.is_some() { 5 } else { 2 };
    crate::resource_limits::reserve(
        len.checked_mul(channels * 4)
            .ok_or("auxiliary plane allocation overflow")?,
    )?;
    let (mut depth, mut coverage) = (Vec::with_capacity(len), Vec::with_capacity(len));
    for (i, v) in z.into_iter().enumerate() {
        if i % 65536 == 0 {
            crate::guard::check()
        }
        let cov = v[3];
        if cov > 0. && (!v[0].is_finite() || v[0] <= 0.) {
            return Err(format!(
                "covered external camera-axis Z must be finite and positive at sample {i}"
            ));
        }
        // Positive infinity is a conventional no-surface sentinel *only*
        // when declared coverage is zero; no-hit depth becomes zero.
        if cov == 0. && v[0].is_nan() {
            return Err("invalid uncovered NaN depth".into());
        }
        depth.push(if cov > 0. { v[0] } else { 0. });
        coverage.push(cov);
    }
    alpha_match(&beauty, &coverage)?;
    drop(beauty);
    let mut normals_out = n.as_ref().map(|_| {
        [
            Vec::with_capacity(len),
            Vec::with_capacity(len),
            Vec::with_capacity(len),
        ]
    });
    if let (Some(normal), Some(planes)) = (n, normals_out.as_mut()) {
        if normal.len() != len {
            return Err("normal/depth channel raster size mismatch".into());
        }
        for (i, v) in normal.into_iter().enumerate() {
            if i % 65536 == 0 {
                crate::guard::check()
            }
            if v[3] != coverage[i] {
                return Err("normal/depth coverage differs".into());
            }
            if coverage[i] == 0. {
                for plane in planes.iter_mut() {
                    plane.push(0.);
                }
                continue;
            }
            let m = (v[..3].iter().map(|x| f64::from(*x).powi(2)).sum::<f64>()).sqrt();
            if !m.is_finite() || (m - 1.).abs() > 2e-5 {
                return Err(format!("covered flat EXR normal must be signed unit vector, not an averaged/encoded color, sample {i}"));
            }
            let sign = if k.spec.normal_axes == Some(Axes::CameraRightUpToward) {
                [1., -1., -1.]
            } else {
                [1., 1., 1.]
            };
            for j in 0..3 {
                planes[j].push(v[j] * sign[j]);
            }
        }
    }
    k.unchanged()?;
    // Current-mode source buffer uses layer nominal 1080 units; one raw
    // registered pixel per output pixel (not an invented subpixel grid).
    let scale = (k.dims.1 as f32 / 1080.) as f64;
    let mut a = kimo_ec::AuxChannels::new(k.dims.0 as u32, k.dims.1 as u32, scale);
    a.channels
        .extend([("Z".into(), depth), ("Coverage".into(), coverage)]);
    if let Some([x, y, z]) = normals_out {
        a.channels
            .extend([("N.X".into(), x), ("N.Y".into(), y), ("N.Z".into(), z)]);
    }
    let pair = Arc::new(Pair {
        planes: Arc::new(a),
        crypto: None,
    });
    if len.saturating_mul(channels * 4)
        <= CACHE_CAP.min(
            (crate::resource_limits::current().memory_bytes / 8).min(usize::MAX as u64) as usize,
        )
    {
        *cache().lock().unwrap_or_else(|e| e.into_inner()) = Some((k, pair.clone()));
    }
    Ok(pair)
}

// Direct native beauty decode is part of registration, not a generic
// FFmpeg EXR fallback that may silently crop or lose float tiles/alpha.
pub(crate) fn beauty_frame(
    p: &Project,
    c: &Clip,
    path: &str,
    limit: usize,
) -> Result<Frame, String> {
    let (s, aux) = binding(c)?;
    let k = Key::new(p, c, s, aux)?;
    let actual = Path::new(path).canonicalize().map_err(|e| e.to_string())?;
    if actual != k.beauty {
        return Err("registered EXR beauty cannot use a proxy or other source".into());
    }
    let bytes = k
        .dims
        .0
        .checked_mul(k.dims.1)
        .and_then(|n| n.checked_mul(16))
        .ok_or("registered beauty size overflow")?;
    if bytes > limit {
        return Err("registered RGBA beauty exceeds the decoder cache budget".into());
    }
    let _pair = load_pair(k.clone())?;
    let (mut f, _) = crate::color::exr_channels::registered_beauty(
        &k.beauty,
        k.dims,
        k.spec.beauty_alpha == Alpha::Associated,
        k.spec.beauty_gamut,
        f64::from_bits(k.spec.beauty_white_bits),
        k.spec.crypto_layer.is_some(),
    )?;
    k.unchanged()?;
    crate::color::pipeline::input(p, c, &mut f)?;
    Ok(f)
}

pub(crate) fn checkout(
    p: &Project,
    c: &Clip,
    index: Option<usize>,
    effect: &str,
    params: &kimo_ec::Params,
    scale: f64,
    f: &Frame,
) -> Result<Option<crate::scene3d::aux::Pass>, String> {
    if !bound(c) {
        return Err("no registered auxiliary passes: use native Scene3D or attach_flat_exr_aux on an exact registered EXR picture".into());
    }
    let i = index.ok_or(
        "external EXR auxiliary checkout requires an actual ordered timeline effect instance",
    )?;
    if i == 0
        || c.effects[1..i].iter().any(|e| {
            !matches!(
                e.kind.as_str(),
                "grade" | "color_wheels" | "hsl" | "color_managed"
            )
        })
    {
        return Err("external EXR auxiliary pass must be consumed before geometry/temporal or alpha-changing effects".into());
    }
    let (s, aux) = binding(c)?;
    if s.crypto_layer.is_some() {
        return Err("Cryptomatte attachment supplies only named object/material selection; use cryptomatte_select".into());
    }
    if let Some(m) = &s.motion {
        m.validate_runtime(effect, params, p.fps)?;
    } else {
        match effect{
        "ec.3d.depthmatte"=>{},
        "ec.3d.channelextract" if matches!(params.e("channel"),0|4)=>{},
        "ec.3d.channelextract" if params.e("channel")==3&&s.normals.is_some()=>{},
        "kimo.3d.normal_direction_matte" if s.normals.is_some()=>{
            for (name,lo,hi) in [("polar",0.,180.),("azimuth",-1e6,1e6),("coneAngle",0.,180.),("angularFeather",0.,180.)]{
                let v=params.f(name);if !v.is_finite()||!(lo..=hi).contains(&v){return Err(format!("normal direction matte: invalid {name}"))}
            }
        }
        _=>return Err("flat EXR attachment supplies explicit Z/coverage and optionally unit camera normals for matte/extract only; unsupported pass/effect".into())
    }
    }
    if (f.w, f.h) != (p.width as usize, p.height as usize) {
        return Err("registered EXR checkout requires exact pre-transform full canvas".into());
    }
    let external_motion = s.motion.is_some();
    let k = Key::new(p, c, s, aux)?;
    let pair = load_pair(k)?;
    if pair.planes.scale != scale {
        return Err("registered EXR plane scale no longer matches layer sampling".into());
    }
    let coverage = pair.planes.coverage().ok_or("external coverage absent")?;
    if external_motion {
        motion::validate_alpha(f, coverage)?;
    } else {
        alpha_match(f, coverage)?;
    }
    Ok(Some(crate::scene3d::aux::Pass {
        data: pair.planes.clone(),
        ss: 1,
    }))
}

// The matte is absolute selected coverage. The Frame carries straight
// RGB in managed working primaries, so cutout replaces alpha (not multiplies
// it again); blended object colours cannot be unmixed from a resolved plate.
fn crypto_selection(
    params: &Params,
    strings: &BTreeMap<String, String>,
) -> Result<(Vec<String>, bool), String> {
    if !params.is_empty()
        || strings
            .keys()
            .any(|k| !matches!(k.as_str(), "selection" | "mode"))
    {
        return Err(
            "cryptomatte_select accepts only strings.selection JSON name array and strings.mode"
                .into(),
        );
    }
    let raw = strings
        .get("selection")
        .ok_or("Cryptomatte selection requires exact manifest names")?;
    if raw.len() > 65536 {
        return Err("Cryptomatte selection exceeds 64KiB".into());
    }
    let names: Vec<String> =
        serde_json::from_str(raw).map_err(|e| format!("Cryptomatte selection: {e}"))?;
    if names.is_empty()
        || names.len() > 256
        || names.iter().any(|n| n.is_empty() || n.len() > 1024)
        || names.iter().collect::<BTreeSet<_>>().len() != names.len()
    {
        return Err("Cryptomatte requires 1..256 unique exact nonempty manifest names".into());
    }
    let matte = match strings.get("mode").map(String::as_str).unwrap_or("matte") {
        "matte" => true,
        "cutout" => false,
        _ => return Err("Cryptomatte mode must be matte or cutout".into()),
    };
    Ok((names, matte))
}
fn crypto_prefix(c: &Clip, index: Option<usize>) -> Result<(), String> {
    let i = index.ok_or("Cryptomatte requires an actual ordered source effect instance")?;
    if !bound(c)
        || i == 0
        || i >= c.effects.len()
        || c.effects[1..i].iter().any(|e| {
            !matches!(
                e.kind.as_str(),
                "grade" | "color_wheels" | "hsl" | "color_managed"
            )
        })
    {
        return Err("Cryptomatte selection requires an attached exact source, before geometry/temporal or alpha-changing effects".into());
    }
    Ok(())
}
pub(crate) fn validate_crypto_attach(
    p: &Project,
    c: &Clip,
    params: &Params,
    strings: &BTreeMap<String, String>,
) -> Result<(), String> {
    let (names, _) = crypto_selection(params, strings)?;
    let (s, aux) = binding(c)?;
    if s.crypto_layer.is_none() {
        return Err("Cryptomatte selection requires attach_flat_exr_cryptomatte".into());
    }
    if c.effects[1..].iter().any(|e| {
        !matches!(
            e.kind.as_str(),
            "grade" | "color_wheels" | "hsl" | "color_managed"
        )
    }) {
        return Err(
            "Cryptomatte selection must precede geometry/temporal or alpha-changing effects".into(),
        );
    }
    let pair = load_pair(Key::new(p, c, s, aux)?)?;
    pair.crypto
        .as_ref()
        .ok_or("Cryptomatte planes absent")?
        .selected(&names)?;
    Ok(())
}
pub(crate) fn apply_crypto(
    p: &Project,
    c: &Clip,
    index: Option<usize>,
    params: &Params,
    strings: &BTreeMap<String, String>,
    f: &mut Frame,
) -> Result<(), String> {
    crypto_prefix(c, index)?;
    let (names, matte) = crypto_selection(params, strings)?;
    let (s, aux) = binding(c)?;
    if s.crypto_layer.is_none() {
        return Err("Cryptomatte selection requires attach_flat_exr_cryptomatte".into());
    }
    if (f.w, f.h) != (p.width as usize, p.height as usize) {
        return Err("Cryptomatte requires exact pre-transform source canvas".into());
    }
    let pair = load_pair(Key::new(p, c, s, aux)?)?;
    let crypto = pair.crypto.as_ref().ok_or("Cryptomatte planes absent")?;
    let selection = crypto.selected(&names)?;
    alpha_match(
        f,
        pair.planes
            .coverage()
            .ok_or("Cryptomatte source coverage absent")?,
    )?;
    for (i, px) in f.d.chunks_exact_mut(4).enumerate() {
        if i % 65536 == 0 {
            crate::guard::check();
        }
        let m = crypto.coverage_at(&selection, i).min(px[3]);
        if matte {
            px.copy_from_slice(&[m, m, m, 1.]);
        } else if m == 0. {
            px.fill(0.);
        } else {
            px[3] = m;
        }
    }
    Ok(())
}

pub(crate) fn apply_binding(
    params: &Params,
    strings: &BTreeMap<String, String>,
) -> Result<(), String> {
    spec(params, strings).map(|_| ())
}

pub(crate) fn validate_attach(
    p: &Project,
    c: &Clip,
    params: &Params,
    strings: &BTreeMap<String, String>,
) -> Result<(), String> {
    if !c.effects.is_empty() {
        return Err(
            "attach_flat_exr_aux must precede other clip effects; attach before building the stack"
                .into(),
        );
    }
    let (s, path) = spec(params, strings)?;
    let k = Key::new(p, c, s, path)?;
    load_pair(k)?;
    Ok(())
}
pub(crate) fn validate_project(p: &Project) -> Result<(), String> {
    fn walk(p: &Project, tracks: &[Track], historical: bool) -> Result<(), String> {
        for c in tracks.iter().flat_map(|tr| &tr.clips) {
            for (i, e) in c.effects.iter().enumerate() {
                if e.kind == KIND {
                    if i != 0 {
                        return Err(
                            "registered flat EXR binding must be first in source stack".into()
                        );
                    }
                    let (s, _) = spec(&e.params, &e.strings)?;
                    if let Some(m) = &s.motion {
                        m.required_offset(p.fps)?;
                    }
                    if historical {
                        // Frozen revision may be offline or have been authored
                        // under a different current working pipeline. Verify
                        // its original declared structure now; restore and
                        // checkout validate current interpretation and bytes.
                        let Source::Media { asset } = &c.source else {
                            return Err(
                                "historical registered EXR binding requires a media source".into(),
                            );
                        };
                        let asset = p
                            .assets
                            .get(asset)
                            .ok_or("historical registered EXR beauty asset missing")?;
                        if !Path::new(&asset.path)
                            .extension()
                            .is_some_and(|v| v.eq_ignore_ascii_case("exr"))
                        {
                            return Err(
                                "historical registered EXR beauty requires EXR asset".into()
                            );
                        }
                        check_source_clock(c)?;
                    } else {
                        source_path(p, c)?;
                        check_input_binding(p, c, &s)?;
                    }
                    if !historical
                        && (p.links.iter().any(|l| {
                            l.clip_id == c.id && l.effect_id.as_deref() == Some(e.id.as_str())
                        }) || p.expr_scripts.iter().any(|l| {
                            l.clip_id == c.id && l.effect_id.as_deref() == Some(e.id.as_str())
                        }))
                    {
                        return Err("registered flat EXR binding cannot be linked or driven".into());
                    }
                }
            }
            if c.effects.iter().any(|e| e.kind == CRYPTO_EFFECT) && !bound(c) {
                return Err(
                    "Cryptomatte selection needs an explicit registered source attachment".into(),
                );
            }
            if bound(c) {
                let (s, _) = binding(c)?;
                for (i, e) in c.effects.iter().enumerate().skip(1) {
                    if !crate::ec_bridge::reads_aux(&e.kind) {
                        continue;
                    }
                    if c.effects[1..i].iter().any(|before| {
                        !matches!(
                            before.kind.as_str(),
                            "grade" | "color_wheels" | "hsl" | "color_managed"
                        )
                    }) {
                        return Err("external EXR auxiliary pass must be consumed before geometry/temporal or alpha-changing effects".into());
                    }
                    if let Some(m) = &s.motion {
                        m.validate_consumer(p, c, e, historical)?;
                        continue;
                    }
                    if e.kind == CRYPTO_EFFECT {
                        if s.crypto_layer.is_none() {
                            return Err(
                                "Cryptomatte selection requires attach_flat_exr_cryptomatte".into(),
                            );
                        }
                        crypto_selection(&e.params, &e.strings)?;
                        if !historical
                            && (p.links.iter().any(|l| {
                                l.clip_id == c.id && l.effect_id.as_deref() == Some(e.id.as_str())
                            }) || p.expr_scripts.iter().any(|l| {
                                l.clip_id == c.id && l.effect_id.as_deref() == Some(e.id.as_str())
                            }))
                        {
                            return Err("Cryptomatte selection is explicit/static and cannot be linked or driven".into());
                        }
                        continue;
                    }
                    if s.crypto_layer.is_some() {
                        return Err("Cryptomatte attachment supplies only cryptomatte_select, not other native passes".into());
                    }
                    let supported = match e.kind.as_str() {
                        "depth_matte" => true,
                        "normal_direction_matte" => s.normals.is_some(),
                        "3d_channel_extract" => {
                            let q = e.params.get("channel");
                            let ch = q.map_or(0., |v| v.base).round();
                            q.is_none_or(|v| v.keys.is_empty() && v.expr.is_empty())
                                && (ch == 0. || ch == 4. || (ch == 3. && s.normals.is_some()))
                        }
                        _ => false,
                    };
                    if !supported {
                        return Err("flat EXR attachment supplies Z/coverage and optional camera normals for matte/extract only".into());
                    }
                }
            }
            if let Source::Precomp { tracks, .. } = &c.source {
                walk(p, tracks, historical)?
            }
        }
        Ok(())
    }
    walk(p, &p.tracks, false)?;
    for seq in p.editorial.sequences.values() {
        walk(p, &seq.tracks, false)?
    }
    for saved in p
        .editorial
        .sequence_versions
        .values()
        .flat_map(|v| v.values())
    {
        crate::guard::check();
        for seq in saved.sources.values() {
            walk(p, &seq.tracks, true)?;
        }
    }
    Ok(())
}
pub(crate) fn project_has_binding(p: &Project) -> bool {
    fn tracks(t: &[Track]) -> bool {
        t.iter().flat_map(|t| &t.clips).any(|c| {
            c.effects.iter().any(|e| e.kind == KIND)
                || matches!(&c.source,Source::Precomp{tracks:n,..} if tracks(n))
        })
    }
    fn declared(v: &Value) -> bool {
        match v {
            Value::String(s) => matches!(s.as_str(), KIND | "attach_flat_exr_aux"),
            Value::Array(a) => a.iter().any(declared),
            Value::Object(m) => m.values().any(declared),
            _ => false,
        }
    }
    tracks(&p.tracks)
        || p.editorial.sequences.values().any(|s| tracks(&s.tracks))
        || p.templates.iter().any(|t| {
            t.ops.iter().any(declared)
                || t.params
                    .iter()
                    .filter_map(|p| p.default.as_ref())
                    .any(declared)
        })
        || p.hooks.values().flatten().any(|h| declared(&h.args))
}

pub(crate) fn project_has_crypto(p: &Project) -> bool {
    fn tracks(t: &[Track]) -> bool {
        t.iter().flat_map(|t| &t.clips).any(|c| {
            c.effects.iter().any(|e| {
                e.kind == CRYPTO_EFFECT
                    || (e.kind == KIND
                        && e.strings
                            .get("profile")
                            .and_then(|v| serde_json::from_str::<Spec>(v).ok())
                            .is_some_and(|s| s.crypto_layer.is_some()))
            }) || matches!(&c.source,Source::Precomp{tracks:n,..} if tracks(n))
        })
    }
    fn declared(v: &Value) -> bool {
        match v {
            Value::String(s) => {
                s == CRYPTO_EFFECT
                    || s == "attach_flat_exr_cryptomatte"
                    || (s.contains("\"crypto_layer\"")
                        && serde_json::from_str::<Spec>(s)
                            .ok()
                            .is_some_and(|s| s.crypto_layer.is_some()))
            }
            Value::Array(a) => a.iter().any(declared),
            Value::Object(m) => m.values().any(declared),
            _ => false,
        }
    }
    tracks(&p.tracks)
        || p.editorial.sequences.values().any(|s| tracks(&s.tracks))
        || p.editorial
            .sequence_versions
            .values()
            .flat_map(|v| v.values())
            .flat_map(|v| v.sources.values())
            .any(|s| tracks(&s.tracks))
        || p.templates.iter().any(|t| {
            t.ops.iter().any(declared)
                || t.params
                    .iter()
                    .filter_map(|p| p.default.as_ref())
                    .any(declared)
        })
        || p.hooks.values().flatten().any(|h| declared(&h.args))
}

/// External motion is a new persisted profile under the existing marker;
/// native Scene3D motion effects retain their previously supported schema7.
pub(crate) fn project_has_motion(p: &Project) -> bool {
    fn tracks(t: &[Track]) -> bool {
        t.iter().flat_map(|t| &t.clips).any(|c| {
            c.effects.iter().any(|e| {
                e.kind == KIND
                    && e.strings
                        .get("profile")
                        .and_then(|v| serde_json::from_str::<Spec>(v).ok())
                        .is_some_and(|s| s.motion.is_some())
            }) || matches!(&c.source,Source::Precomp{tracks:n,..} if tracks(n))
        })
    }
    fn declared(v: &Value) -> bool {
        match v {
            Value::String(s) => {
                s == "attach_flat_exr_motion"
                    || (s.contains("\"motion\"")
                        && serde_json::from_str::<Spec>(s)
                            .ok()
                            .is_some_and(|s| s.motion.is_some()))
            }
            Value::Array(a) => a.iter().any(declared),
            Value::Object(m) => m.values().any(declared),
            _ => false,
        }
    }
    tracks(&p.tracks)
        || p.editorial.sequences.values().any(|s| tracks(&s.tracks))
        || p.editorial
            .sequence_versions
            .values()
            .flat_map(|v| v.values())
            .flat_map(|v| v.sources.values())
            .any(|s| tracks(&s.tracks))
        || p.templates.iter().any(|t| {
            t.ops.iter().any(declared)
                || t.params
                    .iter()
                    .filter_map(|p| p.default.as_ref())
                    .any(declared)
        })
        || p.hooks.values().flatten().any(|h| declared(&h.args))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    clip_id: String,
    path: String,
    part_index: Option<usize>,
    depth_channel: String,
    coverage_channel: String,
    normal_channels: Option<[String; 3]>,
    normal_axes: Option<Axes>,
    beauty_alpha: Alpha,
    depth_convention: String,
    depth_units: String,
}
fn attach(ss: &mut Session, a: &Value) -> Result<Value, String> {
    let r: Request =
        serde_json::from_value(a.clone()).map_err(|e| format!("attach_flat_exr_aux: {e}"))?;
    let c = ss.project.find_clip(&r.clip_id).ok_or("no picture clip")?;
    let (beauty, bs) = canonical_file(&source_path(&ss.project, c)?)?;
    let (aux, as_) = canonical_file(Path::new(&ss.project.resolve(&r.path)))?;
    let s = Spec {
        part_index: r.part_index.unwrap_or(0),
        depth: r.depth_channel,
        coverage: r.coverage_channel,
        normals: r.normal_channels,
        normal_axes: r.normal_axes,
        beauty_alpha: r.beauty_alpha,
        depth_convention: r.depth_convention,
        depth_units: r.depth_units,
        beauty_sha256: hash(&beauty, &bs)?,
        aux_sha256: hash(&aux, &as_)?,
        beauty_gamut: input_gamut(&ss.project, c)?,
        beauty_white_bits: ss.project.color_pipeline.reference_white.to_bits(),
        crypto_layer: None,
        motion: None,
    };
    s.check()?;
    crate::commands::dispatch_nested(
        ss,
        "add_effect",
        &json!({"clip_id":r.clip_id,"kind":KIND,"params":{},"strings":{"aux_path":r.path,"profile":serde_json::to_string(&s).map_err(|e|e.to_string())?}}),
    )
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CryptoRequest {
    clip_id: String,
    path: String,
    part_index: Option<usize>,
    layer: String,
    beauty_alpha: Alpha,
}
fn attach_crypto(ss: &mut Session, a: &Value) -> Result<Value, String> {
    let r: CryptoRequest = serde_json::from_value(a.clone())
        .map_err(|e| format!("attach_flat_exr_cryptomatte: {e}"))?;
    let c = ss.project.find_clip(&r.clip_id).ok_or("no picture clip")?;
    if !c.effects.is_empty() {
        return Err("attach_flat_exr_cryptomatte must precede all source effects".into());
    }
    if r.part_index.unwrap_or(0) > 255
        || r.layer.is_empty()
        || r.layer.len() > 200
        || !r.layer.bytes().all(|v| v.is_ascii_graphic())
    {
        return Err(
            "Cryptomatte requires exact nonempty ASCII layer prefix and part_index 0..255".into(),
        );
    }
    let (beauty, bs) = canonical_file(&source_path(&ss.project, c)?)?;
    let (aux, as_) = canonical_file(Path::new(&ss.project.resolve(&r.path)))?;
    let names = crate::color::exr_channels::crypto_manifest_names(
        &aux,
        r.part_index.unwrap_or(0),
        &r.layer,
    )?;
    let s = Spec {
        part_index: r.part_index.unwrap_or(0),
        depth: String::new(),
        coverage: String::new(),
        normals: None,
        normal_axes: None,
        beauty_alpha: r.beauty_alpha,
        depth_convention: String::new(),
        depth_units: String::new(),
        beauty_sha256: hash(&beauty, &bs)?,
        aux_sha256: hash(&aux, &as_)?,
        beauty_gamut: input_gamut(&ss.project, c)?,
        beauty_white_bits: ss.project.color_pipeline.reference_white.to_bits(),
        crypto_layer: Some(r.layer),
        motion: None,
    };
    s.check()?;
    let profile = serde_json::to_string(&s).map_err(|e| e.to_string())?;
    // Nested add_effect validates the complete exact registered pair once,
    // with normal rollback and memory admission. No retained first raster.
    let mut reply = crate::commands::dispatch_nested(
        ss,
        "add_effect",
        &json!({"clip_id":r.clip_id,"kind":KIND,"params":{},"strings":{"aux_path":r.path,"profile":profile}}),
    )?;
    reply["manifest_names"] = json!(names);
    Ok(reply)
}
pub fn commands() -> Vec<Command> {
    vec![Command{name:"attach_flat_exr_aux",description:"Register a still EXR picture with explicit flat Z, coverage and optional signed camera-normal channels. Picture must be current managed linear input, exact project display canvas and explicitly declared straight/associated source alpha. Matching full display windows, square pixels and any camera matrices; exact original SHA-256 pair pinned. Camera-axis positive depth in caller's declared units (infinity only for no-hit). Coverage must equal actual picture alpha; optional signed unit normals require declared camera_right_down_away or camera_right_up_toward axes. Bind before other source effects, then actual depth_matte, 3d_channel_extract Z/Coverage/Normals or normal_direction_matte; no ID/deep/flow/temporal or hidden graph support. Crop data windows registered to identical display window. Schema10.",
        schema:obj(vec![("clip_id",s("full-float RGBA EXR clip")),("path",s("raw auxiliary EXR")),("part_index",n("selected part, default0")),
            ("depth_channel",s("explicit F32 Z channel")),("coverage_channel",s("explicit F32 coverage channel")),
            ("normal_channels",json!({"type":"array","items":{"type":"string"},"minItems":3,"maxItems":3})),
            ("normal_axes",json!({"type":"string","enum":["camera_right_down_away","camera_right_up_toward"]})),
            ("beauty_alpha",json!({"type":"string","enum":["straight","associated"]})),("depth_convention",json!({"type":"string","enum":["camera_axis_positive"]})),("depth_units",s("caller-declared scene depth units"))],&["clip_id","path","depth_channel","coverage_channel","beauty_alpha","depth_convention","depth_units"]),
        mutates:true,run:attach},
        Command{name:"attach_flat_exr_cryptomatte",description:"Register a still EXR picture with a standard named Cryptomatte layer and inline hash manifest. Full FLOAT lossless rank pairs, embedded MurmurHash3_32/uint32_to_float32 manifest, contiguous 00..07, exact matched display window and camera metadata; no sidecars, missing IDs, hash collisions, lossy compression, deep or animated plates. Beauty must be managed linear RGBA; declared straight/associated, exact SHA-256 pins. Rank coverage must not exceed actual beauty alpha. Returns exact manifest_names. Use cryptomatte_select with strings.selection JSON name array and mode matte (opaque absolute coverage) or cutout (replace alpha; mixed RGB is not unmixed). Attach before all source effects; schema11.",
        schema:obj(vec![("clip_id",s("full-float RGBA EXR clip")),("path",s("registered raw Cryptomatte EXR, may be same single-part beauty file")),("part_index",n("exact flat part, default0")),("layer",s("exact case-sensitive Cryptomatte layer prefix")),("beauty_alpha",json!({"type":"string","enum":["straight","associated"]}))],&["clip_id","path","layer","beauty_alpha"]),mutates:true,run:attach_crypto},motion::command()]
}
