//! Scene-linear deep color interchange. Only homogeneous linear operators
//! commute with alpha compositing (including zero-alpha additive radiance).
//! Never unpremultiply, decode a nonlinear transfer or infer a source gamut.
use super::{err, io, math, Res};
use crate::color::managed;
use serde::Deserialize;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;

const SPACES: [&str; 5] = [
    "lin_rec709_scene",
    "lin_rec2020_scene",
    "lin_p3d65_scene",
    "lin_ap1_scene",
    "lin_ap0_scene",
];
const ID: managed::Mat = [[1., 0., 0.], [0., 1., 0.], [0., 0., 1.]];
const CHROMA_TOL: f64 = 1e-6;
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    source_path: PathBuf,
    source_part_index: Option<usize>,
    source_channels: Option<io::Route>,
    path: PathBuf,
    from_space: String,
    to_space: String,
    #[serde(default)]
    exposure_stops: f64,
    matrix: Option<managed::Mat>,
    tile_size: Option<[usize; 2]>,
    #[serde(default)]
    compression: io::OutputCompression,
}
fn space(s: &str) -> Res<usize> {
    SPACES
        .iter()
        .position(|v| *v == s)
        .ok_or_else(|| "unsupported declared scene-linear deep color space".into())
}
fn primaries(g: usize) -> [f64; 8] {
    let ([r, g, b], w) = managed::chroma(g);
    [r[0], r[1], g[0], g[1], b[0], b[1], w[0], w[1]]
}
fn same_xy(a: &[f64], b: &[f64]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(a, b)| (a - b).abs() <= CHROMA_TOL)
}
fn attr_floats(src: &io::Layout, key: &[u8]) -> Option<Vec<f64>> {
    src.meta.get(key).map(|(_, bytes)| {
        // Layout already validates numeric attribute type, size, finite values.
        bytes
            .chunks_exact(4)
            .map(|v| f64::from(f32::from_le_bytes(v.try_into().unwrap())))
            .collect()
    })
}
fn float_bytes(v: &[f64]) -> Vec<u8> {
    v.iter().flat_map(|q| (*q as f32).to_le_bytes()).collect()
}
fn known_alias(s: &[u8], g: usize) -> bool {
    s == SPACES[g].as_bytes()
        || match g {
            0 => matches!(s, b"Linear Rec.709 (sRGB)" | b"Linear Rec.709"),
            1 => s == b"Linear Rec.2020",
            2 => s == b"Linear P3-D65",
            3 => matches!(s, b"ACEScg" | b"ACES - ACEScg"),
            4 => matches!(s, b"ACES2065-1" | b"ACES - ACES2065-1"),
            _ => false,
        }
}
/// Contribution AOVs do not transform color, so arbitrary *explicitly
/// declared scene-linear* matching RGB bases remain legal. But known
/// OCIO/OIIO aliases and Color Interop IDs must not contradict one another;
/// config-dependent opaque aliases cannot establish a scene-linear transfer.
/// This stricter profile is separate from legacy flatten/merge contracts.
pub(super) fn verify_contribution_linear(
    src: &io::Layout,
    aces_container: Option<bool>,
) -> Res<()> {
    let linear_id = |v: &[u8]| {
        v.strip_prefix(b"lin_")
            .and_then(|v| v.strip_suffix(b"_scene"))
            .is_some_and(|v| !v.is_empty())
    };
    let mut declared: Option<Vec<u8>> = None;
    for key in [
        b"colorInteropID".as_slice(),
        b"ocioColorSpace",
        b"oiio:ColorSpace",
    ] {
        if let Some((_, v)) = src.meta.get(key) {
            let canonical = if key == b"colorInteropID" {
                if !linear_id(v) {
                    return err("deep contribution beauty requires scene-linear Color Interop ID, not data/display/nonlinear color");
                }
                v.as_slice()
            } else if let Some(g) = (0..SPACES.len()).find(|&g| known_alias(v, g)) {
                SPACES[g].as_bytes()
            } else if linear_id(v) {
                v.as_slice() // exact matching caller-declared arbitrary linear basis
            } else {
                return err("deep contribution OCIO/OIIO color alias is nonlinear or ambiguous; explicitly normalize scene-linear metadata first");
            };
            if declared
                .as_ref()
                .is_some_and(|old| old.as_slice() != canonical)
            {
                return err(
                    "deep contribution scene-linear color declarations contradict each other",
                );
            }
            if declared.is_none() {
                declared = Some(canonical.to_vec());
            }
        }
    }
    let known = declared
        .as_deref()
        .and_then(|v| SPACES.iter().position(|s| s.as_bytes() == v));
    let chroma = attr_floats(src, b"chromaticities");
    if let Some(g) = known {
        if chroma.as_ref().is_some_and(|v| !same_xy(v, &primaries(g))) {
            return err("deep contribution chromaticities contradict the declared known scene-linear color basis");
        }
    }
    if aces_container == Some(true) && known != Some(4) {
        if declared.is_some() || !chroma.as_ref().is_some_and(|v| same_xy(v, &primaries(4))) {
            return err("deep contribution ACES container flag requires an unambiguous AP0 scene-linear declaration");
        }
    }
    if attr_floats(src, b"whiteLuminance").is_some_and(|v| v[0] <= 0.) {
        return err("deep contribution whiteLuminance must be positive");
    }
    Ok(())
}
fn converted_layout(
    src: &io::Layout,
    aces_container: Option<bool>,
    from: usize,
    to: usize,
) -> Res<(io::Layout, Vec<String>, Vec<String>)> {
    let f = primaries(from);
    let t = primaries(to);
    let mut dst = src.clone();
    let mut checked = Vec::new();
    let mut removed = Vec::new();
    if let Some((_, v)) = src.meta.get(b"colorInteropID".as_slice()) {
        if v != SPACES[from].as_bytes() {
            return err("source colorInteropID disagrees with declared scene-linear from_space");
        }
        checked.push("colorInteropID".into());
    }
    if let Some(v) = attr_floats(src, b"chromaticities") {
        if !same_xy(&v, &f) {
            return err("source chromaticities disagree with declared from_space");
        }
        checked.push("chromaticities".into());
    }
    if aces_container == Some(true) {
        if from != 4 {
            return err("source ACES image container flag conflicts with declared from_space");
        }
        checked.push("acesImageContainerFlag".into());
    }
    if aces_container.is_some() {
        // Our deep output is not certified as a SMPTE ACES image container.
        removed.push("acesImageContainerFlag".into());
    }
    // OCIO and OIIO names are config-dependent. Accept only a small,
    // explicitly recognized standard alias set, never reinterpret "Linear"
    // or an unknown custom configuration name on the caller's behalf.
    for key in [b"ocioColorSpace".as_slice(), b"oiio:ColorSpace"] {
        if let Some((_, v)) = src.meta.get(key) {
            if !known_alias(v, from) {
                return err("source OCIO/OIIO color space alias is unrecognized or disagrees with from_space");
            }
            let key_str = String::from_utf8(key.to_vec())?;
            checked.push(key_str.clone());
            removed.push(key_str);
            dst.meta.remove(key);
        }
    }
    if let Some(v) = attr_floats(src, b"whiteLuminance") {
        if v[0] <= 0. {
            return err("source whiteLuminance must be positive");
        }
        // RGB=(1,1,1) corresponds to the same relative luminance unit in
        // both spaces. Exposure modifies image values, not the unit.
    }
    if let Some(v) = attr_floats(src, b"adoptedNeutral") {
        if v[0] <= 0. || v[1] <= 0. || v[0] + v[1] >= 1. {
            return err("source adoptedNeutral is not a physical xy chromaticity");
        }
        if same_xy(&v, &f[6..]) {
            dst.meta.insert(
                b"adoptedNeutral".to_vec(),
                (b"v2f".to_vec(), float_bytes(&t[6..])),
            );
        } else if !same_xy(&f[6..], &t[6..]) {
            return err("non-nominal source adoptedNeutral with white-point conversion requires an explicit external adaptation");
        }
        // If the white point itself is unchanged, a custom neutral xy is
        // a valid unchanged instruction independent of the RGB basis.
    }
    dst.meta.insert(
        b"chromaticities".to_vec(),
        (b"chromaticities".to_vec(), float_bytes(&t)),
    );
    dst.meta.insert(
        b"colorInteropID".to_vec(),
        (b"string".to_vec(), SPACES[to].as_bytes().to_vec()),
    );
    Ok((dst, checked, removed))
}
fn multiply(a: managed::Mat, b: managed::Mat) -> managed::Mat {
    std::array::from_fn(|i| std::array::from_fn(|j| (0..3).map(|k| a[i][k] * b[k][j]).sum()))
}
fn path_ok(p: &Path) -> Res<()> {
    if p.extension().is_some_and(|v| v.eq_ignore_ascii_case("exr")) {
        Ok(())
    } else {
        err("deep color conversion requires .exr paths")
    }
}
pub(crate) fn run(a: &Value) -> Result<Value, String> {
    inner(a).map_err(|e| format!("deep color: {e}"))
}
fn inner(a: &Value) -> Res<Value> {
    let r: Request = serde_json::from_value(a.clone())?;
    path_ok(&r.source_path)?;
    path_ok(&r.path)?;
    if Some(r.source_path.canonicalize()?) == r.path.canonicalize().ok() {
        return err("cannot overwrite the deep color source");
    }
    let from = space(&r.from_space)?;
    let to = space(&r.to_space)?;
    if !r.exposure_stops.is_finite() || r.exposure_stops.abs() > 20. {
        return err("deep exposure_stops must be finite within [-20,20]");
    }
    let creative = r.matrix.unwrap_or(ID);
    if creative
        .iter()
        .flatten()
        .any(|v| !v.is_finite() || v.abs() > 16.)
    {
        return err("deep linear matrix coefficients must be finite within [-16,16]");
    }
    let gamut = managed::conversion(from, to);
    let effective = multiply(creative, gamut).map(|row| row.map(|v| v * r.exposure_stops.exp2()));
    if effective.iter().flatten().any(|v| !v.is_finite()) {
        return err("deep color matrix is nonfinite");
    }
    let limits = crate::resource_limits::current();
    let memory = limits
        .memory_bytes
        .min(crate::guard::BUDGET.load(Ordering::Relaxed) as u64);
    let fixed = 8u64 << 20;
    let available = memory
        .checked_sub(fixed)
        .ok_or("insufficient deep color memory")?;
    if available == 0 {
        return err("insufficient deep color memory");
    }
    crate::resource_limits::reserve(fixed as usize)?;
    let cap = (available / 256).min(524_288) as usize;
    let band = (available / 192).min(4_194_304) as usize;
    let total = limits.max_samples.min(256_000_000) as usize;
    let bytes = (available / 4).min(128 << 20) as usize;
    let mut reader = io::Reader::open(
        &r.source_path,
        r.source_part_index,
        false,
        r.source_channels.as_ref(),
        limits.max_pixels,
        total,
        cap,
        band,
        bytes,
    )?;
    let (layout, checked, removed) =
        converted_layout(&reader.lay, reader.aces_container, from, to)?;
    let dst = r.path.to_str().ok_or("invalid deep color output path")?;
    let mut emitted = 0usize;
    crate::render::staged_output::publish_completed(dst, |stage| {
        let mut process = || -> Res<()> {
            let mut writer =
                io::Writer::create(stage, &layout, true, r.tile_size, band, r.compression)?;
            for y in 0..layout.h {
                crate::guard::check();
                // The source row is transformed in place and transferred to
                // the output writer, including when it is retained in a tile
                // band. No second sample vector or full-frame allocation.
                let plan = reader.retained_chunks_bytes() as u64
                    + writer.retained_bytes() as u64
                    + reader.row_plan(y) as u64;
                if plan > available {
                    return err("deep color input and output row/strip exceed memory budget");
                }
                let mut row = reader.row(y)?;
                for (i, s) in row.data.iter_mut().enumerate() {
                    if i % 65536 == 0 {
                        crate::guard::check();
                    }
                    if effective != ID {
                        let [r, g, b, a] = s.rgba.map(f64::from);
                        let [r, g, b] = managed::mv(effective, [r, g, b]);
                        s.rgba = math::checked([r, g, b, a])?;
                    }
                }
                emitted = emitted
                    .checked_add(row.data.len())
                    .ok_or("deep color sample overflow")?;
                if emitted > total {
                    return err("deep color output exceeds sample limit");
                }
                writer.deep_row(row)?;
            }
            if reader.samples as u64 != reader.declared_samples() || reader.samples != emitted {
                return err("deep color transform did not preserve every declared original sample");
            }
            reader.unchanged()?;
            writer.finish()
        };
        process().map_err(|e| e.to_string())
    })?;
    Ok(json!({
        "path":dst,"format":if r.tile_size.is_some(){"deeptile"}else{"deepscanline"},
        "tile_size":r.tile_size,"compression":r.compression.label(),"source_part_index":reader.part_index,"source_part_name":reader.part_name,
        "source_storage":if reader.is_tiled(){"deeptile"}else{"deepscanline"},
        "source_channels":reader.selected_channels,"source_ignored_channels":reader.ignored_channels,
        "source_samples":reader.samples,"output_deep_samples":emitted,
        "data_window":layout.data,"display_window":layout.display,"alpha":"associated",
        "source_space":r.from_space,"destination_space":r.to_space,
        "source_metadata_agreement":checked,"source_color_declaration_only":checked.is_empty(),
        "discarded_format_or_config_color_labels":removed,"exposure_stops":r.exposure_stops,
        "gamut_matrix":gamut,"creative_matrix":creative,"effective_matrix":effective,
        "chromatic_adaptation":"Bradford","output_color_interop_id":SPACES[to],
        "sample_type":"float32","sample_order_preserved":true,"depth_preserved":true,
        "color_transform_applied":effective!=ID,"nonlinear_transform_applied":false
    }))
}

#[cfg(test)]
mod contribution_profile_tests {
    use super::*;
    #[test]
    fn known_declared_linear_basis_and_container_cannot_conflict() {
        let mut src = io::Layout {
            data: [0, 0, 0, 0],
            display: [0, 0, 0, 0],
            w: 1,
            h: 1,
            meta: io::Attrs::new(),
        };
        src.meta.insert(
            b"colorInteropID".to_vec(),
            (b"string".to_vec(), SPACES[0].as_bytes().to_vec()),
        );
        src.meta.insert(
            b"chromaticities".to_vec(),
            (b"chromaticities".to_vec(), float_bytes(&primaries(3))),
        );
        assert!(verify_contribution_linear(&src, None)
            .unwrap_err()
            .to_string()
            .contains("chromaticities contradict"));
        src.meta.remove(b"chromaticities".as_slice());
        assert!(verify_contribution_linear(&src, Some(true))
            .unwrap_err()
            .to_string()
            .contains("ACES container"));
        src.meta.insert(
            b"colorInteropID".to_vec(),
            (b"string".to_vec(), SPACES[4].as_bytes().to_vec()),
        );
        src.meta.insert(
            b"chromaticities".to_vec(),
            (b"chromaticities".to_vec(), float_bytes(&primaries(4))),
        );
        assert!(verify_contribution_linear(&src, Some(true)).is_ok());
    }
}
