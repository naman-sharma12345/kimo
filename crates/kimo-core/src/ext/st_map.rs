//! Registered raw STMap inverse warp. Coordinates are data, not RGB color.
//! No implicit rescale, transfer, gamut conversion, alpha division or edge
//! clamping is performed on the map itself.
use super::kit::*;
use crate::{
    effects::{Frame, Params},
    model::{Project, Source, Track},
};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, OnceLock},
    time::SystemTime,
};

pub(crate) const KIND: &str = "st_map";
const CACHE_BYTES: usize = 128 * 1024 * 1024;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Filter {
    Nearest,
    Bilinear,
}
#[derive(Clone, Debug, PartialEq, Eq)]
struct Route {
    path: String,
    part: usize,
    s: String,
    t: String,
    validity: Option<String>,
    filter: Filter,
}
impl Route {
    fn from_effect(params: &Params, strings: &BTreeMap<String, String>) -> Result<Self, String> {
        for name in strings.keys() {
            if !matches!(name.as_str(), "aux_path" | "r" | "g" | "a" | "mode") {
                return Err(format!(
                    "STMap unknown/unsupported string '{name}' (including effect-domain wrappers)"
                ));
            }
        }
        for (name, p) in params {
            if name != "part_index"
                || !p.keys.is_empty()
                || !p.expr.is_empty()
                || !p.base.is_finite()
                || p.base.fract() != 0.
                || !(0. ..=255.).contains(&p.base)
            {
                return Err("STMap accepts only static integer part_index 0..255".into());
            }
        }
        let path = strings
            .get("aux_path")
            .filter(|v| !v.trim().is_empty())
            .ok_or("STMap requires strings.aux_path (raw EXR path); use attach_st_map")?
            .clone();
        let part = params.get("part_index").map_or(0, |v| v.base as usize);
        let s = strings.get("r").cloned().unwrap_or_else(|| "R".into());
        let t = strings.get("g").cloned().unwrap_or_else(|| "G".into());
        let validity = strings.get("a").cloned();
        if s.is_empty()
            || t.is_empty()
            || s == t
            || s.len() > 255
            || t.len() > 255
            || validity
                .as_ref()
                .is_some_and(|v| v.is_empty() || v == &s || v == &t || v.len() > 255)
        {
            return Err(
                "STMap requires distinct nonempty S/T/validity names, max 255 bytes".into(),
            );
        }
        let filter = match strings
            .get("mode")
            .map(String::as_str)
            .unwrap_or("bilinear")
        {
            "nearest" => Filter::Nearest,
            "bilinear" => Filter::Bilinear,
            _ => return Err("STMap mode must be nearest or bilinear".into()),
        };
        Ok(Self {
            path,
            part,
            s,
            t,
            validity,
            filter,
        })
    }
}

// Retain at most one bounded immutable map process-wide, not one copy per
// render worker. Cache identity includes canonical path, route, dimensions
// and file stamp; changes invalidate it. Never hold a mutex while decoding
// or warping. A missing/unreadable file fails even if a previous map existed.
#[derive(Clone, PartialEq, Eq)]
struct Key {
    path: PathBuf,
    length: u64,
    modified: SystemTime,
    #[cfg(unix)]
    file_identity: (u64, u64),
    part: usize,
    s: String,
    t: String,
    validity: Option<String>,
    dims: (usize, usize),
}
impl Key {
    fn new(path: &Path, r: &Route, dims: (usize, usize)) -> Result<Self, String> {
        let path = path
            .canonicalize()
            .map_err(|e| format!("STMap source: {e}"))?;
        let m = std::fs::metadata(&path).map_err(|e| format!("STMap metadata: {e}"))?;
        if !m.is_file() {
            return Err("STMap source must be a regular file".into());
        }
        #[cfg(unix)]
        use std::os::unix::fs::MetadataExt;
        Ok(Self {
            path,
            length: m.len(),
            modified: m
                .modified()
                .map_err(|e| format!("STMap source timestamp: {e}"))?,
            #[cfg(unix)]
            file_identity: (m.dev(), m.ino()),
            part: r.part,
            s: r.s.clone(),
            t: r.t.clone(),
            validity: r.validity.clone(),
            dims,
        })
    }
}
struct RawMap {
    w: usize,
    h: usize,
    px: Vec<[f32; 4]>,
}
static CACHE: OnceLock<Mutex<Option<(Key, Arc<RawMap>)>>> = OnceLock::new();
static DECODE: Mutex<()> = Mutex::new(());
fn cache() -> &'static Mutex<Option<(Key, Arc<RawMap>)>> {
    CACHE.get_or_init(|| Mutex::new(None))
}
fn load(route: &Route, path: &Path, dims: (usize, usize)) -> Result<Arc<RawMap>, String> {
    crate::guard::check();
    if dims.0 == 0
        || dims.1 == 0
        || dims.0 > 16384
        || dims.1 > 16384
        || dims
            .0
            .checked_mul(dims.1)
            .is_none_or(|n| n as u64 > crate::resource_limits::current().max_pixels)
    {
        return Err("STMap canvas exceeds pixel limits".into());
    }
    let key = Key::new(path, route, dims)?;
    if let Some((old, map)) = &*cache().lock().unwrap_or_else(|e| e.into_inner()) {
        if old == &key {
            crate::resource_limits::reserve(0)?;
            return Ok(map.clone());
        }
    }
    // Serialize cold-map decoding; otherwise export workers could allocate
    // many identical EXR rasters and exhaust a laptop. Cancellation remains
    // responsive while another worker reads its map.
    let _decoder = loop {
        match DECODE.try_lock() {
            Ok(lock) => break lock,
            Err(std::sync::TryLockError::Poisoned(e)) => break e.into_inner(),
            Err(std::sync::TryLockError::WouldBlock) => {
                crate::guard::check();
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
        }
    };
    let key = Key::new(path, route, dims)?;
    {
        let mut c = cache().lock().unwrap_or_else(|e| e.into_inner());
        if let Some((old, map)) = &*c {
            if old == &key {
                crate::resource_limits::reserve(0)?;
                return Ok(map.clone());
            }
        }
        // Don't retain a different obsolete map during admission.
        *c = None;
    }
    let (w, h, px) = crate::color::exr_channels::load_st_map(
        &key.path,
        route.part,
        &route.s,
        &route.t,
        route.validity.as_deref(),
        dims,
    )?;
    if Key::new(path, route, dims)? != key {
        return Err("STMap changed during decode".into());
    }
    let map = Arc::new(RawMap { w, h, px });
    if map
        .px
        .capacity()
        .saturating_mul(std::mem::size_of::<[f32; 4]>())
        <= CACHE_BYTES.min(
            (crate::resource_limits::current().memory_bytes / 8).min(usize::MAX as u64) as usize,
        )
    {
        let mut c = cache().lock().unwrap_or_else(|e| e.into_inner());
        // A concurrent reader may have completed the same exact decode.
        if let Some((old, found)) = &*c {
            if old == &key {
                return Ok(found.clone());
            }
        }
        *c = Some((key, map.clone()));
    }
    Ok(map)
}

pub(super) fn center(u: f32, n: usize, vertical: bool) -> f64 {
    let xy = if vertical {
        (1. - f64::from(u)) * n as f64 - 0.5
    } else {
        f64::from(u) * n as f64 - 0.5
    };
    let i = xy.round();
    let exact = (i + 0.5) / n as f64;
    // Exact authored integer-center maps, including non-power-of-two
    // canvases, are a bit-identical copy rather than a tiny float32 blur.
    let encoded = if vertical {
        (1. - exact) as f32
    } else {
        exact as f32
    };
    if encoded == u {
        i
    } else {
        xy
    }
}

fn sample(f: &Frame, uv: [f32; 4], filter: Filter, encoded: bool) -> [f32; 4] {
    let (s, t, v) = (uv[0], uv[1], uv[3]);
    if v <= 0. || !(0. ..=1.).contains(&s) || !(0. ..=1.).contains(&t) {
        return [0.; 4];
    }
    let (x, y) = (center(s, f.w, false), center(t, f.h, true));
    let direct = |x: i64, y: i64| {
        if x < 0 || x >= f.w as i64 || y < 0 || y >= f.h as i64 {
            return [0.; 4];
        }
        let i = (y as usize * f.w + x as usize) * 4;
        let mut q: [f32; 4] = f.d[i..i + 4].try_into().unwrap();
        q[3] *= v;
        if q[3] <= 0. {
            [0.; 4]
        } else {
            q
        }
    };
    if filter == Filter::Nearest || x.fract() == 0. && y.fract() == 0. {
        return direct(x.round() as i64, y.round() as i64);
    }
    let (x0, y0) = (x.floor() as i64, y.floor() as i64);
    let (u, w) = (x - x0 as f64, y - y0 as f64);
    let mut out = [0f64; 4];
    for (i, wx) in [(x0, 1. - u), (x0 + 1, u)] {
        for (j, wy) in [(y0, 1. - w), (y0 + 1, w)] {
            if i < 0 || i >= f.w as i64 || j < 0 || j >= f.h as i64 {
                continue;
            }
            let p = (j as usize * f.w + i as usize) * 4;
            let alpha = f.d[p + 3] as f64;
            let weight = wx * wy * alpha;
            if weight <= 0. {
                continue;
            }
            for c in 0..3 {
                let val = f.d[p + c];
                out[c] += weight
                    * f64::from(if encoded {
                        crate::quality::to_linear(val)
                    } else {
                        val
                    });
            }
            out[3] += weight;
        }
    }
    if out[3] <= 0. {
        return [0.; 4];
    }
    let mut q = [0f32; 4];
    for c in 0..3 {
        let linear = (out[c] / out[3]) as f32;
        q[c] = if encoded {
            crate::quality::to_srgb(linear)
        } else {
            linear
        };
    }
    q[3] = (out[3] * f64::from(v)).min(1.) as f32;
    if q[3] <= 0. {
        [0.; 4]
    } else {
        q
    }
}

pub(crate) fn apply(
    params: &Params,
    strings: &BTreeMap<String, String>,
    f: &mut Frame,
) -> Result<(), String> {
    let r = Route::from_effect(params, strings)?;
    let path = crate::deps::resolve_str(&r.path);
    warp(&r, Path::new(&path), f)
}
pub(crate) fn apply_project(
    p: &Project,
    params: &Params,
    strings: &BTreeMap<String, String>,
    f: &mut Frame,
) -> Result<(), String> {
    let r = Route::from_effect(params, strings)?;
    let path = p.resolve(&r.path);
    warp(&r, Path::new(&path), f)
}
fn warp(r: &Route, path: &Path, f: &mut Frame) -> Result<(), String> {
    crate::color::frame::validate(f)?;
    let map = load(r, path, (f.w, f.h))?;
    if (map.w, map.h) != (f.w, f.h) || map.px.len().checked_mul(4) != Some(f.d.len()) {
        return Err("STMap must match the actual source canvas without scaling".into());
    }
    crate::resource_limits::reserve(
        f.d.len()
            .checked_mul(4)
            .ok_or("STMap frame scratch overflow")?,
    )?;
    let mut out = vec![0f32; f.d.len()];
    let encoded = crate::quality::managed_gamut().is_none();
    for (i, (q, uv)) in out.chunks_exact_mut(4).zip(&map.px).enumerate() {
        if i % 4096 == 0 {
            crate::guard::check()
        }
        let result = sample(f, *uv, r.filter, encoded);
        if result.iter().any(|v| !v.is_finite()) {
            return Err("STMap warp produced nonfinite pixels".into());
        }
        q.copy_from_slice(&result);
    }
    f.d = out;
    Ok(())
}

/// Author-time decode/registration admission for both generic add_effect and
/// the named tool. Later project checks verify typed static bindings; render
/// rechecks the actual stamp and map before applying.
pub(crate) fn validate_attach(
    p: &Project,
    params: &Params,
    strings: &BTreeMap<String, String>,
) -> Result<(), String> {
    let r = Route::from_effect(params, strings)?;
    let path = p.resolve(&r.path);
    load(&r, Path::new(&path), (p.width as usize, p.height as usize))?;
    Ok(())
}

pub(crate) fn validate_project(p: &Project) -> Result<(), String> {
    walk_nested(p, &p.tracks)?;
    for seq in p.editorial.sequences.values() {
        walk_nested(p, &seq.tracks)?
    }
    Ok(())
}
fn walk_nested(p: &Project, tracks: &[Track]) -> Result<(), String> {
    for c in tracks.iter().flat_map(|tr| &tr.clips) {
        for e in &c.effects {
            if e.kind == KIND {
                if matches!(c.source, Source::Adjustment) {
                    return Err(
                        "STMap requires an independent layer source, not an adjustment backdrop"
                            .into(),
                    );
                }
                Route::from_effect(&e.params, &e.strings)?;
                if p.links
                    .iter()
                    .any(|l| l.clip_id == c.id && l.effect_id.as_deref() == Some(e.id.as_str()))
                    || p.expr_scripts
                        .iter()
                        .any(|l| l.clip_id == c.id && l.effect_id.as_deref() == Some(e.id.as_str()))
                {
                    return Err("STMap route is static; live parameter links or expressions are unsupported".into());
                }
            }
        }
        if let Source::Precomp { tracks, .. } = &c.source {
            walk_nested(p, tracks)?;
        }
    }
    Ok(())
}

pub(crate) fn project_has_st_map(p: &Project) -> bool {
    fn tracks(ts: &[Track]) -> bool {
        ts.iter().flat_map(|tr| &tr.clips).any(|c| {
            c.effects.iter().any(|e| e.kind == KIND)
                || matches!(&c.source,Source::Precomp{tracks:nested,..} if tracks(nested))
        })
    }
    fn declared(v: &Value) -> bool {
        match v {
            Value::String(s) => matches!(s.as_str(), KIND | "attach_st_map"),
            Value::Object(m) => m.values().any(declared),
            Value::Array(a) => a.iter().any(declared),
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

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    clip_id: String,
    path: String,
    part_index: Option<usize>,
    s_channel: Option<String>,
    t_channel: Option<String>,
    validity_channel: Option<String>,
    filter: Option<String>,
}

fn attach(ss: &mut Session, a: &Value) -> Result<Value, String> {
    let r: Request =
        serde_json::from_value(a.clone()).map_err(|e| format!("attach_st_map: {e}"))?;
    let mut strings: BTreeMap<String, String> = BTreeMap::new();
    strings.insert("aux_path".into(), r.path);
    strings.insert("r".into(), r.s_channel.unwrap_or_else(|| "R".into()));
    strings.insert("g".into(), r.t_channel.unwrap_or_else(|| "G".into()));
    if let Some(v) = r.validity_channel {
        strings.insert("a".into(), v);
    }
    strings.insert("mode".into(), r.filter.unwrap_or_else(|| "bilinear".into()));
    let params = json!({"part_index":r.part_index.unwrap_or(0)});
    crate::commands::dispatch_nested(
        ss,
        "add_effect",
        &json!({"clip_id":r.clip_id,"kind":KIND,"params":params,"strings":strings}),
    )
}

pub fn commands() -> Vec<Command> {
    vec![Command{name:"attach_st_map",description:"Attach a registered static raw float32 OpenEXR STMap to an independent layer effect stack. S/T channels (default R/G) map output pixel centers to input normalized coordinates: x=S*width, y=(1-T)*height; half-pixel centers, bottom-origin T. EXR display window must exactly match the source canvas; signed data origin/coverage respected and no resize. Optional explicit validity channel 0..1; missing map pixels, out-of-range S/T and out-of-source samples transparent. Lossless scanline/tiled flat EXR, no color/interchange, timing, multiview or unknown metadata. Nearest or alpha-associated linear-light bilinear sampling, signed managed HDR preserved. Static map only; not optical flow or adaptive anisotropic filtering. Uses ordinary effect path references and saved project schema 8.",
        schema:obj(vec![("clip_id",s("independent source clip")),("path",s("raw float32 .exr")),("part_index",n("0..255 default0")),("s_channel",s("default R")),("t_channel",s("default G")),("validity_channel",s("optional raw validity channel 0..1")),("filter",json!({"type":"string","enum":["nearest","bilinear"]}))],&["clip_id","path"]),
        mutates:true,run:attach}]
}

/// Lossless STMap export for the existing analytic camera-lens tool.
pub(crate) fn write_exr(path: &str, w: usize, h: usize, st: &[[f64; 2]]) -> Result<(), String> {
    use exr::prelude::*;
    if w.checked_mul(h) != Some(st.len()) {
        return Err("STMap coordinate array does not match its raster".into());
    }
    for (i, st) in st.iter().enumerate() {
        if i % 65536 == 0 {
            crate::guard::check();
        }
        if st
            .iter()
            .any(|v| !v.is_finite() || !(*v as f32).is_finite())
        {
            return Err("STMap coordinates exceed finite float32 range".into());
        }
    }
    let mut attributes = LayerAttributes::named("STMap");
    attributes.comments = Some("Kimo raw ST map: R=S, G=T, B=0, A=1; no color profile".into());
    let layer = Layer::new(
        (w, h),
        attributes,
        Encoding::SMALL_FAST_LOSSLESS,
        SpecificChannels::rgba(|p: Vec2<usize>| {
            let [s, t] = st[p.y() * w + p.x()];
            (s as f32, t as f32, 0f32, 1f32)
        }),
    );
    let image = Image::from_layer(layer);
    crate::render::staged_output::publish_completed(path, |stage| {
        image
            .write()
            .non_parallel()
            .on_progress(|_| crate::guard::check())
            .to_file(stage)
            .map_err(|e| e.to_string())
    })
}
