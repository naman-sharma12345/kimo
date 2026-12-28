//! Strict Cryptomatte v1.2 inline-manifest ingest, no color operations on IDs.
//! Reference format: https://github.com/Psyop/Cryptomatte/tree/master/specification
//! Hash conversion follows the vendored MIT/Apache-2.0 craft-libs code.
use super::*;
use serde::de::{MapAccess, Visitor};
use std::collections::{BTreeMap, BTreeSet};

const MAX_RANK_SETS: usize = 8;
const MAX_MANIFEST_ENTRIES: usize = 16_384;

pub(super) fn known_attribute(t: &Text) -> bool {
    let Ok(s) = std::str::from_utf8(t.as_slice()) else {
        return false;
    };
    let Some((key, field)) = s
        .strip_prefix("cryptomatte/")
        .and_then(|s| s.split_once('/'))
    else {
        return false;
    };
    key.len() == 7
        && key
            .bytes()
            .all(|v| v.is_ascii_hexdigit() && !v.is_ascii_uppercase())
        && matches!(field, "name" | "hash" | "conversion" | "manifest")
}

struct Manifest(BTreeMap<String, u32>);
impl<'de> Deserialize<'de> for Manifest {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = Manifest;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("an inline Cryptomatte name-to-8-hex-digit-hash manifest")
            }
            fn visit_map<M: MapAccess<'de>>(
                self,
                mut map: M,
            ) -> std::result::Result<Self::Value, M::Error> {
                use serde::de::Error as _;
                let mut out = BTreeMap::new();
                let mut bits_seen = BTreeSet::new();
                while let Some((name, hex)) = map.next_entry::<String, String>()? {
                    if out.len() >= MAX_MANIFEST_ENTRIES
                        || name.is_empty()
                        || name.len() > 1024
                        || hex.len() != 8
                        || !hex.bytes().all(|v| v.is_ascii_hexdigit())
                    {
                        return Err(M::Error::custom(
                            "Cryptomatte manifest size/name/hash bound",
                        ));
                    }
                    let bits = u32::from_str_radix(&hex, 16).map_err(M::Error::custom)?;
                    if bits != kimo_ec::craft_exr::cryptomatte::hash(&name) {
                        return Err(M::Error::custom("Cryptomatte manifest name/hash mismatch"));
                    }
                    if !bits_seen.insert(bits) || out.insert(name, bits).is_some() {
                        return Err(M::Error::custom(
                            "ambiguous Cryptomatte manifest (duplicate name or ID collision)",
                        ));
                    }
                }
                if out.is_empty() {
                    return Err(M::Error::custom("empty Cryptomatte manifest"));
                }
                Ok(Manifest(out))
            }
        }
        d.deserialize_map(V)
    }
}

pub(crate) struct CryptoLayer {
    pub(crate) manifest: BTreeMap<String, u32>,
    ranks: Vec<Vec<[f32; 4]>>,
}
impl CryptoLayer {
    pub(crate) fn bytes(&self) -> usize {
        self.ranks
            .iter()
            .map(|r| r.len().saturating_mul(16))
            .sum::<usize>()
    }
    pub(crate) fn selected(&self, names: &[String]) -> Result<BTreeSet<u32>, String> {
        names
            .iter()
            .map(|name| {
                self.manifest.get(name).copied().ok_or_else(|| {
                    format!("Cryptomatte selection name absent from verified manifest: {name:?}")
                })
            })
            .collect()
    }
    pub(crate) fn coverage_at(&self, selected: &BTreeSet<u32>, i: usize) -> f32 {
        let mut sum = 0.0f64;
        for rank in &self.ranks {
            let [id0, w0, id1, w1] = rank[i];
            for (id, w) in [(id0, w0), (id1, w1)] {
                if w > 0. && selected.contains(&id.to_bits()) {
                    sum += f64::from(w);
                }
            }
        }
        sum.clamp(0., 1.) as f32
    }
}

fn manifest(h: &exr::meta::header::Header, layer: &str) -> Result<BTreeMap<String, u32>, String> {
    let key = kimo_ec::craft_exr::cryptomatte::key(layer);
    let field = |name: &str| -> Result<&str, String> {
        let lookup = format!("cryptomatte/{key}/{name}");
        let mut it = h
            .shared_attributes
            .other
            .iter()
            .chain(&h.own_attributes.other)
            .filter(|(k, _)| k.as_slice() == lookup.as_bytes());
        let Some((_, AttributeValue::Text(t))) = it.next() else {
            return Err(format!(
                "Cryptomatte missing/invalid inline metadata {lookup}"
            ));
        };
        if it.next().is_some() {
            return Err(format!("ambiguous Cryptomatte metadata {lookup}"));
        }
        std::str::from_utf8(t.as_slice())
            .map_err(|_| format!("Cryptomatte metadata {lookup} must be UTF-8"))
    };
    if field("name")? != layer
        || field("hash")? != "MurmurHash3_32"
        || field("conversion")? != "uint32_to_float32"
    {
        return Err(
            "Cryptomatte layer name/hash/conversion does not match the supported standard".into(),
        );
    }
    let out: Manifest = serde_json::from_str(field("manifest")?)
        .map_err(|e| format!("Cryptomatte manifest: {e}"))?;
    Ok(out.0)
}

fn routes(h: &exr::meta::header::Header, layer: &str) -> Result<Vec<[String; 4]>, String> {
    if layer.is_empty() || layer.len() > 200 || !layer.bytes().all(|v| v.is_ascii_graphic()) {
        return Err("Cryptomatte needs an exact nonempty ASCII layer prefix (max200 bytes)".into());
    }
    let mut sets: BTreeMap<usize, [Option<String>; 4]> = BTreeMap::new();
    for ch in &h.channels.list {
        let Ok(name) = std::str::from_utf8(ch.name.as_slice()) else {
            continue;
        };
        let Some((number, suffix)) = name.strip_prefix(layer).and_then(|r| r.split_once('.'))
        else {
            continue;
        };
        if number.is_empty() || !number.bytes().all(|c| c.is_ascii_digit()) {
            continue;
        }
        let index = number
            .parse::<usize>()
            .map_err(|_| "Cryptomatte rank index overflow")?;
        if number.len() != 2 || index >= MAX_RANK_SETS {
            return Err(
                "Cryptomatte rank sets must be contiguous 00..07 (no silently dropped ranks)"
                    .into(),
            );
        }
        let c = match suffix.to_ascii_lowercase().as_str() {
            "r" | "red" => 0,
            "g" | "green" => 1,
            "b" | "blue" => 2,
            "a" | "alpha" => 3,
            _ => return Err(format!("unknown Cryptomatte rank component {name}")),
        };
        if ch.sample_type != SampleType::F32 {
            return Err(format!(
                "Cryptomatte rank {name} must be full FLOAT, never HALF/UINT"
            ));
        }
        if sets.entry(index).or_default()[c]
            .replace(name.to_string())
            .is_some()
        {
            return Err("ambiguous Cryptomatte rank component aliases".into());
        }
    }
    if sets.is_empty() {
        return Err("Cryptomatte layer has no rank channels".into());
    }
    sets.into_iter()
        .enumerate()
        .map(|(expected, (index, rgba))| {
            if index != expected || rgba.iter().any(Option::is_none) {
                return Err("Cryptomatte rank sets must be contiguous and complete RGBA".into());
            }
            Ok(rgba.map(|v| v.unwrap()))
        })
        .collect()
}

// Bounded selected-header read from a sealed reviewed original snapshot.
fn crypto_header(src: &Path) -> Result<MetaData, String> {
    if !std::fs::metadata(src).map_err(|e| e.to_string())?.is_file() {
        return Err("Cryptomatte source must be regular EXR".into());
    }
    let f = File::open(src).map_err(|e| e.to_string())?;
    let meta = MetaData::read_from_unbuffered(f.take(1 << 20), true)
        .map_err(|e| format!("Cryptomatte EXR header: {e}"))?;
    Ok(meta)
}
/// New shot-turnover profile permits only one explicitly selected full-window
/// single-layer rank part, no unrelated color/projection/time semantics. The
/// reviewed manifest supplies exact frame pairing and rate; neither matching
/// pixels nor matching filenames imply an independently captured camera clock.
pub(crate) fn verify_crypto_shot_header(
    src: &Path,
    part: usize,
    layer: &str,
    dims: (usize, usize),
) -> Result<(), String> {
    let meta = crypto_header(src)?;
    let h = meta
        .headers
        .get(part)
        .ok_or("Cryptomatte shot part out of range")?;
    let a = &h.own_attributes;
    let s = &h.shared_attributes;
    let routes = routes(h, layer)?;
    if s.display_window.position != Vec2(0, 0)
        || h.data_window() != s.display_window
        || (h.layer_size.width(), h.layer_size.height()) != dims
        || h.channels.list.len() != routes.len() * 4
        || a.world_to_camera.is_some()
        || a.world_to_normalized_device.is_some()
        || a.near_clip_plane.is_some()
        || a.far_clip_plane.is_some()
        || a.horizontal_field_of_view.is_some()
        || a.vertical_field_of_view.is_some()
        || a.deep_image_state.is_some()
        || a.film_key_code.is_some()
        || s.chromaticities.is_some()
        || a.white_luminance.is_some()
        || a.adopted_neutral.is_some()
        || a.rendering_transform_name.is_some()
        || a.look_modification_transform_name.is_some()
    {
        return Err("Cryptomatte shot requires full zero-origin rank-only display part without camera or color semantics".into());
    }
    let key_prefix = format!(
        "cryptomatte/{}/",
        kimo_ec::craft_exr::cryptomatte::key(layer)
    );
    for (key, value) in s.other.iter().chain(a.other.iter()) {
        if key.as_slice().starts_with(key_prefix.as_bytes()) && known_attribute(key) {
            continue;
        }
        if key.eq("colorInteropID") && matches!(value, AttributeValue::Text(t) if t.eq("data")) {
            continue;
        }
        return Err(
            "Cryptomatte shot sidecar contains unsupported/contradictory extra semantic metadata"
                .into(),
        );
    }
    // The same header is subsequently checked by the actual lossless rank
    // reader for complete channels, compression, windows, alpha and inline
    // hash manifest. Explicit matching or missing custom frame metadata is
    // never guessed here: unsupported tags fail closed.
    Ok(())
}
pub(crate) fn registered_crypto(
    src: &Path,
    part: usize,
    layer: &str,
    dims: (usize, usize),
    beauty: &crate::effects::Frame,
) -> Result<(CryptoLayer, Registration), String> {
    let meta = crypto_header(src)?;
    let h = meta
        .headers
        .get(part)
        .ok_or("Cryptomatte part out of range")?;
    let routes = routes(h, layer)?;
    let manifest = manifest(h, layer)?;
    let reg = registration(h);
    let n = checked_pixels(dims.0, dims.1)?;
    if beauty.d.len() != n.checked_mul(4).ok_or("Cryptomatte beauty size overflow")? {
        return Err("Cryptomatte beauty raster mismatch".into());
    }
    crate::resource_limits::reserve(
        n.checked_mul(routes.len() * 16)
            .ok_or("Cryptomatte rank memory overflow")?,
    )?;
    let mut ranks = Vec::with_capacity(routes.len());
    // Existing bounded reader validates all part/chunk geometry and decodes
    // one compressed block at a time. The retained selected sets are bounded
    // up front; all hashed R/B bits survive FLOAT lossless byte decoding.
    for [r, g, b, a] in routes {
        let request = Request {
            source_path: String::new(),
            path: String::new(),
            part_index: part,
            channels: Channels {
                r,
                g,
                b,
                a: Some(a),
            },
            domain: Domain::Data,
            alpha_mode: Some(Alpha::Straight),
        };
        let loaded = load_registered(&request, src, Profile::Crypto(dims))?;
        if registration(&loaded.part) != reg || loaded.part != *h {
            return Err("Cryptomatte header/registration changed during checkout".into());
        }
        ranks.push(loaded.pixels);
    }
    let ids: BTreeSet<u32> = manifest.values().copied().collect();
    for (i, pixel) in beauty.d.chunks_exact(4).enumerate() {
        if i % 65536 == 0 {
            crate::guard::check();
        }
        let mut total = 0.0f64;
        for rank in &ranks {
            let [id0, w0, id1, w1] = rank[i];
            for (id, w) in [(id0, w0), (id1, w1)] {
                if !(0.0..=1.0).contains(&w) {
                    return Err(format!("Cryptomatte rank coverage outside [0,1] at {i}"));
                }
                if w > 0. && !ids.contains(&id.to_bits()) {
                    return Err(format!(
                        "Cryptomatte positive coverage has unknown ID bits at {i}"
                    ));
                }
                total += f64::from(w);
            }
        }
        // Explicit plate contract: ranks are absolute contributions to the
        // same beauty, not a normalized opaque ID map. Truncated ranks may
        // leave residual coverage. Do not derive RGB at mixed-ID samples.
        let alpha = f64::from(pixel[3]);
        // Relative rounding tolerance only: zero-alpha samples cannot have
        // positive ranked contribution, and tiny valid coverage is not
        // silently discarded by a fixed opaque-scale epsilon.
        if total > alpha * (1. + 2e-5) || total > 1. + 2e-5 {
            return Err(format!(
                "Cryptomatte rank coverage exceeds actual registered beauty alpha at sample {i}"
            ));
        }
    }
    Ok((CryptoLayer { manifest, ranks }, reg))
}
