//! Measured camera-noise matching for ordinary pinned scene-linear picture
//! packages. Calibrate solely from reviewed training flats, audit an
//! independent withheld level, publish a wholly verified new picture shot.
use super::{
    hash_frame,
    input_plate::ReviewedPlateSequence,
    output_package::{OutputSequence, SequencePackageSpec},
};
use crate::{effects::Frame, ext::kit::*};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};
#[path = "camera_grain/kernel.rs"]
mod kernel;
const ROLES: [&str; 5] = [
    "low_flat",
    "high_flat",
    "heldout_flat",
    "target",
    "amplitude_mask",
];
const MAX_PIXELS: u64 = 8_388_608;
const MAX_CALIBRATION_PIXELS: u64 = 6_000_000;
const MAX_INPUT_BYTES: u64 = 8 << 30;

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Source {
    directory: PathBuf,
    manifest_sha256: String,
}
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Inputs {
    low_flat: Source,
    high_flat: Source,
    heldout_flat: Source,
    target: Source,
    amplitude_mask: Source,
}
impl Inputs {
    fn ordered(&self) -> [&Source; 5] {
        [
            &self.low_flat,
            &self.high_flat,
            &self.heldout_flat,
            &self.target,
            &self.amplitude_mask,
        ]
    }
}
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Request {
    inputs: Inputs,
    dest_dir: PathBuf,
    low_level: f64,
    high_level: f64,
    heldout_level: f64,
    seed: String,
    max_frame_mean: f64,
    max_covariance_error: f64,
    max_spatial_error: f64,
    max_temporal_error: f64,
    max_fixed_pattern_error: f64,
    max_stationarity_error: f64,
    max_kurtosis_error: f64,
}
fn parse_seed(seed: &str) -> Result<u64, String> {
    if seed.len() != 16
        || !seed
            .bytes()
            .all(|v| v.is_ascii_digit() || (b'a'..=b'f').contains(&v))
    {
        return Err("camera grain seed requires exactly 16 lowercase hexadecimal digits".into());
    }
    u64::from_str_radix(seed, 16).map_err(|e| e.to_string())
}
fn registration(a: SequencePackageSpec, b: SequencePackageSpec) -> bool {
    (
        a.width,
        a.height,
        a.rate_num,
        a.rate_den,
        a.gamut,
        a.reference_white_nits.to_bits(),
    ) == (
        b.width,
        b.height,
        b.rate_num,
        b.rate_den,
        b.gamut,
        b.reference_white_nits.to_bits(),
    )
}
fn stats_json(s: &kernel::Stats) -> Value {
    json!({"frames":s.frames,"pixel_samples":s.samples,"mean_rgb":s.mean,"max_frame_mean":s.max_frame_mean,
        "covariance":s.covariance,"spatial_lag_covariances":s.spatial,"temporal_lag_covariances":s.temporal,
        "frame_count_scaled_per_pixel_mean_covariance":s.static_scaled_covariance,"marginal_kurtosis":s.kurtosis,"frame_means_rgb":s.frame_mean_rgb,"frame_covariances":s.frame_covariances,"quadrant_covariances":s.quadrant_covariances})
}
fn write_picture(
    path: &Path,
    f: &Frame,
    sp: SequencePackageSpec,
    frame: i64,
) -> Result<(), String> {
    use exr::{meta::attribute::Chromaticities, prelude::*};
    let (p, w) = crate::color::managed::chroma(sp.gamut);
    let xy = |v: [f64; 2]| Vec2(v[0] as f32, v[1] as f32);
    let mut at = LayerAttributes::named("verified-measured-camera-grain-picture");
    at.white_luminance = Some(sp.reference_white_nits as f32);
    at.adopted_neutral = Some(xy(w));
    at.comments=Some(Text::from("Reviewed flat-calibrated stochastic grain picture. Straight opaque FLOAT32 scene-linear Rec.709 RGB; no display conversion."));
    for (k, v) in [
        ("kimoAlphaMode", "straight"),
        ("colorInteropID", "lin_rec709_scene"),
    ] {
        at.other
            .insert(Text::from(k), AttributeValue::Text(Text::from(v)));
    }
    for (k, v) in [
        ("kimoPlateFrame", frame),
        ("kimoPlateRateNum", sp.rate_num),
        ("kimoPlateRateDen", sp.rate_den),
    ] {
        at.other.insert(
            Text::from(k),
            AttributeValue::I32(i32::try_from(v).map_err(|e| e.to_string())?),
        );
    }
    let layer = Layer::new(
        (f.w, f.h),
        at,
        Encoding::SMALL_FAST_LOSSLESS,
        SpecificChannels::rgba(|q: Vec2<usize>| {
            if q.x() % 64 == 0 && q.y() % 16 == 0 {
                crate::guard::check();
            }
            let p = &f.d[4 * (q.y() * f.w + q.x())..][..4];
            (p[0], p[1], p[2], p[3])
        }),
    );
    let mut image = Image::from_layer(layer);
    image.attributes.chromaticities = Some(Chromaticities {
        red: xy(p[0]),
        green: xy(p[1]),
        blue: xy(p[2]),
        white: xy(w),
    });
    image
        .write()
        .non_parallel()
        .to_file(path)
        .map_err(|e| e.to_string())
}
fn run(a: &Value) -> Result<Value, String> {
    let req = Request::deserialize(a).map_err(|e| format!("camera grain request: {e}"))?;
    let g = kernel::Gates {
        max_frame_mean: req.max_frame_mean,
        max_covariance_error: req.max_covariance_error,
        max_spatial_error: req.max_spatial_error,
        max_temporal_error: req.max_temporal_error,
        max_fixed_pattern_error: req.max_fixed_pattern_error,
        max_stationarity_error: req.max_stationarity_error,
        max_kurtosis_error: req.max_kurtosis_error,
    };
    let levels = kernel::Levels {
        low: req.low_level,
        high: req.high_level,
        heldout: req.heldout_level,
    };
    g.validate()?;
    levels.validate()?;
    let seed = parse_seed(&req.seed)?;
    if !req.dest_dir.is_absolute() {
        return Err("camera grain requires absolute destination".into());
    }
    let mut inputs = Vec::new();
    let mut roots = BTreeSet::new();
    let mut provenance = BTreeMap::new();
    let mut bytes = 0u64;
    for (role, src) in ROLES.iter().zip(req.inputs.ordered()) {
        if !src.directory.is_absolute() || src.directory.to_str().is_none_or(|s| s.len() > 4096) {
            return Err(format!(
                "camera grain {role} requires bounded absolute UTF8 directory"
            ));
        }
        let s = ReviewedPlateSequence::open(&src.directory, &src.manifest_sha256)
            .map_err(|e| format!("camera grain {role}: {e}"))?;
        let p = s.provenance();
        if !roots.insert(
            p["directory"]
                .as_str()
                .ok_or("camera grain missing canonical directory")?
                .to_owned(),
        ) {
            return Err(
                "camera grain each role must name a different actual canonical package directory"
                    .into(),
            );
        }
        for row in p["manifest"]["frames"]
            .as_array()
            .ok_or("camera grain missing manifest rows")?
        {
            bytes = bytes
                .checked_add(
                    row["bytes"]
                        .as_u64()
                        .ok_or("camera grain missing member size")?,
                )
                .filter(|v| *v <= MAX_INPUT_BYTES)
                .ok_or("camera grain input byte budget exceeded")?;
        }
        provenance.insert(*role, p);
        inputs.push(s);
    }
    let sp = inputs[3].spec();
    if sp.gamut != 0
        || sp.width < 16
        || sp.height < 16
        || inputs.iter().any(|s| !registration(s.spec(), sp))
    {
        return Err("camera grain all roles require same registered 16..4096 Rec.709 scene-linear raster, white and exact rational rate".into());
    }
    let ms = inputs[4].spec();
    if (sp.first_frame, sp.frame_count) != (ms.first_frame, ms.frame_count) {
        return Err(
            "camera grain mask and target require exact matching source frame identities".into(),
        );
    }
    let pixel = u64::from(sp.width) * u64::from(sp.height);
    let mut cal = 0u64;
    let mut visits = 0u64;
    for (i, r) in inputs.iter().enumerate() {
        let n = r.spec().frame_count as u64;
        let count = pixel
            .checked_mul(n)
            .ok_or("camera grain sample count overflow")?;
        if i < 3 {
            if n < 8 || count < 32768 {
                return Err("camera grain calibration requires 8..16 independent flat frames and 32768 samples per role".into());
            }
            cal = cal
                .checked_add(count)
                .ok_or("camera grain calibration count overflow")?;
        }
        visits = visits
            .checked_add(count)
            .ok_or("camera grain input count overflow")?;
    }
    if pixel > MAX_PIXELS
        || cal > MAX_CALIBRATION_PIXELS
        || visits > crate::resource_limits::current().max_samples
    {
        return Err(
            "camera grain decoded role-pixel or bounded calibration lag-work limit exceeded".into(),
        );
    }
    let (w, h) = (sp.width as usize, sp.height as usize);
    crate::resource_limits::reserve(
        (pixel as usize)
            .checked_mul(24 * 4 + 16 * 3)
            .ok_or("camera grain working allocation overflow")?,
    )?;
    for (role, s) in ROLES.iter().zip(&inputs) {
        s.verify_originals()
            .map_err(|e| format!("camera grain {role}: {e}"))?;
    }
    let mut package = OutputSequence::new(&req.dest_dir, sp)?;
    let mut all_capture_words = BTreeSet::new();
    let mut role_metrics = Vec::new();
    let mut calibration = Vec::new();
    for (i, level) in [levels.low, levels.high, levels.heldout]
        .into_iter()
        .enumerate()
    {
        let source = &inputs[i];
        let spec = source.spec();
        let role = ROLES[i];
        let mut acc = kernel::Accumulator::new(w, h, level)?;
        let mut hashes = Vec::new();
        for f in spec.first_frame..spec.first_frame + spec.frame_count as i64 {
            crate::guard::check();
            let picture = source
                .checkout(f, package.stage())
                .map_err(|e| format!("camera grain {role} frame {f}: {e}"))?;
            let hash = hash_frame(&picture);
            if !all_capture_words.insert(hash.clone()) {
                return Err(format!(
                    "camera grain {role} repeats decoded calibration capture at frame {f}"
                ));
            }
            hashes.push(json!({"source_frame":f,"rgba_f32le_sha256":hash}));
            acc.add(&picture.d)
                .map_err(|e| format!("camera grain {role} frame {f}: {e}"))?;
        }
        let s = acc
            .finish()
            .map_err(|e| format!("camera grain {role}: {e}"))?;
        role_metrics.push(json!({"role":role,"known_neutral_level":level,"captures":hashes,"measurement":stats_json(&s)}));
        calibration.push(s);
    }
    let model = kernel::calibrate(&calibration[0], &calibration[1], &calibration[2], levels, g)?;
    let model_json = json!({"read_covariance":model.read_covariance,"shot_covariance_per_unit":model.shot_covariance_per_unit,
        "rho_horizontal_vertical":model.rho,"heldout_covariance_error":model.heldout_covariance_error,"max_verified_spatial_error":model.max_verified_spatial_error,
        "spatial_lags":kernel::LAGS,"temporal_lags":[1,2],"innovation":"sum of twelve independently keyed 24-bit midpoint uniforms, centered/standardized; bounded Gaussian-like distribution"});
    let mut rows = Vec::new();
    for f in sp.first_frame..sp.first_frame + sp.frame_count as i64 {
        crate::guard::check();
        let target = inputs[3]
            .checkout(f, package.stage())
            .map_err(|e| format!("camera grain target frame {f}: {e}"))?;
        let mask = inputs[4]
            .checkout(f, package.stage())
            .map_err(|e| format!("camera grain amplitude mask frame {f}: {e}"))?;
        let th = hash_frame(&target);
        let mh = hash_frame(&mask);
        let (d, m) = kernel::render(&target.d, &mask.d, w, h, seed, f, levels, model)
            .map_err(|e| format!("camera grain frame {f}: {e}"))?;
        drop(target);
        drop(mask);
        let frame = Frame { w, h, d };
        let output_hash = hash_frame(&frame);
        let path = package.frame_path(f)?;
        write_picture(&path, &frame, sp, f)?;
        drop(frame);
        package.record_frame(f, Some(&output_hash))?;
        rows.push(json!({"source_frame":f,"target_rgba_f32le_sha256":th,"amplitude_mask_rgba_f32le_sha256":mh,
            "output_rgba_f32le_sha256":output_hash,"exact_protected_pixels":m.unchanged_pixels,"active_pixels":m.active_pixels,
            "max_abs_added_noise":m.max_abs_added_noise,"sum_added_noise_rgb":m.sum_added_noise}));
    }
    let receipt=package.finish_checked(json!({"profile":kernel::PROFILE,"inputs":provenance,"raster_spec":sp,
        "levels":{"low":levels.low,"high":levels.high,"heldout":levels.heldout},"seed":req.seed,
        "reviewed_gates":{"max_frame_mean":g.max_frame_mean,"max_covariance_error":g.max_covariance_error,"max_spatial_error":g.max_spatial_error,
            "max_temporal_error":g.max_temporal_error,"max_fixed_pattern_error":g.max_fixed_pattern_error,"max_stationarity_error":g.max_stationarity_error,"max_kurtosis_error":g.max_kurtosis_error},
        "calibration":role_metrics,"model":model_json,"frame_metrics":rows,"reviewed_input_bytes":bytes,"calibration_pixel_samples":cal,"decoded_role_pixel_samples":visits,
        "scope":"Reviewed controlled neutral flat sample statistics, affine RGB covariance and separable finite-lag matching. No acquired camera identity, inferred arbitrary grain, long-range/temporal reconstruction or guaranteed physical noise distribution."}),
        ||{for (role,s) in ROLES.iter().zip(&inputs){s.verify_originals().map_err(|e|format!("camera grain {role}: {e}"))?;}Ok(())})?;
    Ok(
        json!({"published":true,"profile":kernel::PROFILE,"receipt":receipt,"calibration":role_metrics,"model":model_json,
        "frame_metrics":rows,"calibration_pixel_samples":cal,"reviewed_input_bytes":bytes}),
    )
}
pub(super) fn command() -> Command {
    let role = json!({"type":"object","additionalProperties":false,"required":["directory","manifest_sha256"],"properties":{
        "directory":{"type":"string","description":"Absolute reviewed scene-linear opaque FLOAT32 sequence directory"},
        "manifest_sha256":{"type":"string","description":"Exact manifest.json full SHA256"}}});
    let props = ROLES
        .iter()
        .map(|s| ((*s).into(), role.clone()))
        .collect::<serde_json::Map<String, Value>>();
    Command{name:"match_verified_camera_grain_sequence",mutates:false,
        description:"Calibrate and apply measured Gaussian-like signal-dependent RGB camera noise. Uses two reviewed neutral flat exposure stacks and a separate held-out intermediate stack. Strict full covariance PSD/read-shot model, spatial/temporal and fixed-pattern gates, deterministic seeded pixel/frame synthesis through reviewed grayscale amplitude mask, signed scene-linear Rec.709 FLOAT32 output with exact protected exterior. All original EXR bytes verified and new ordinary EXR package atomically published. No arbitrary acquired grain reconstruction, extrapolation, display transform or project edit.",
        schema:obj(vec![("inputs",json!({"type":"object","additionalProperties":false,"properties":props,"required":ROLES})),
            ("dest_dir",s("Absolute new destination package directory")),
            ("low_level",json!({"type":"number","minimum":0.,"maximum":16.})),("high_level",json!({"type":"number","minimum":0.,"maximum":16.})),
            ("heldout_level",json!({"type":"number","minimum":0.,"maximum":16.})),
            ("seed",s("Exact unsigned 64-bit seed encoded as 16 lowercase hexadecimal digits (including leading zeros)")),
            ("max_frame_mean",json!({"type":"number","minimum":1e-6,"maximum":0.1})),
            ("max_covariance_error",json!({"type":"number","minimum":0.005,"maximum":0.25})),
            ("max_spatial_error",json!({"type":"number","minimum":0.005,"maximum":0.25})),
            ("max_temporal_error",json!({"type":"number","minimum":0.005,"maximum":0.25})),
            ("max_fixed_pattern_error",json!({"type":"number","minimum":0.02,"maximum":0.5})),
            ("max_stationarity_error",json!({"type":"number","minimum":0.025,"maximum":0.4})),
            ("max_kurtosis_error",json!({"type":"number","minimum":0.05,"maximum":1.}))],
            &["inputs","dest_dir","low_level","high_level","heldout_level","seed","max_frame_mean","max_covariance_error",
                "max_spatial_error","max_temporal_error","max_fixed_pattern_error","max_stationarity_error","max_kurtosis_error"]),
        run:|_,a|run(a)}
}

#[cfg(test)]
mod tests {
    use super::parse_seed;
    #[test]
    fn exact_hex_seed_accepts_full_u64_without_numeric_wire_rounding() {
        assert_eq!(parse_seed("ffffffffffffffff").unwrap(), u64::MAX);
        assert_eq!(parse_seed("000000005734abc9").unwrap(), 0x5734abc9);
        assert!(parse_seed("0x5734abc9").is_err());
        assert!(parse_seed("FFFFFFFFFFFFFFFF").is_err());
        assert!(parse_seed("00000000000000000").is_err());
    }
}
