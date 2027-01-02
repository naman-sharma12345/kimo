//! Calibrated point-remap turnover from independently reviewed opaque
//! radiometric captures. Content-pinned ordinary input/output EXRs;
//! no inferred geometry and no mutable project state.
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
#[path = "refractive_plate/kernel.rs"]
mod kernel;

const MAX_VISITS: u64 = 220_000_000;
const MAX_PIXELS: u64 = 8_388_608;
const MAX_INPUT_BYTES: u64 = 8 << 30;
const ROLES: [&str; 11] = [
    "black_backing",
    "white_backing",
    "x_ramp_backing",
    "y_ramp_backing",
    "black_capture",
    "white_capture",
    "x_ramp_capture",
    "y_ramp_capture",
    "heldout_backing",
    "heldout_capture",
    "target_backing",
];

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Source {
    directory: PathBuf,
    manifest_sha256: String,
}
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Inputs {
    black_backing: Source,
    white_backing: Source,
    x_ramp_backing: Source,
    y_ramp_backing: Source,
    black_capture: Source,
    white_capture: Source,
    x_ramp_capture: Source,
    y_ramp_capture: Source,
    heldout_backing: Source,
    heldout_capture: Source,
    target_backing: Source,
}
impl Inputs {
    fn ordered(&self) -> [&Source; 11] {
        [
            &self.black_backing,
            &self.white_backing,
            &self.x_ramp_backing,
            &self.y_ramp_backing,
            &self.black_capture,
            &self.white_capture,
            &self.x_ramp_capture,
            &self.y_ramp_capture,
            &self.heldout_backing,
            &self.heldout_capture,
            &self.target_backing,
        ]
    }
}
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Request {
    inputs: Inputs,
    dest_dir: PathBuf,
    min_transmission: f64,
    max_training_residual: f64,
    max_holdout_residual: f64,
    min_holdout_separation: f64,
}
fn same_spec(a: SequencePackageSpec, b: SequencePackageSpec) -> bool {
    (
        a.width,
        a.height,
        a.first_frame,
        a.frame_count,
        a.rate_num,
        a.rate_den,
        a.gamut,
        a.reference_white_nits.to_bits(),
    ) == (
        b.width,
        b.height,
        b.first_frame,
        b.frame_count,
        b.rate_num,
        b.rate_den,
        b.gamut,
        b.reference_white_nits.to_bits(),
    )
}
fn write_picture(
    path: &Path,
    f: &Frame,
    sp: SequencePackageSpec,
    frame: i64,
) -> Result<(), String> {
    use exr::{meta::attribute::Chromaticities, prelude::*};
    let (primaries, white) = crate::color::managed::chroma(sp.gamut);
    let xy = |p: [f64; 2]| Vec2(p[0] as f32, p[1] as f32);
    let mut at = LayerAttributes::named("verified-calibrated-refractive-picture");
    at.white_luminance = Some(sp.reference_white_nits as f32);
    at.adopted_neutral = Some(xy(white));
    at.comments=Some(Text::from("Reviewed radiometric shared-point-remap picture. Straight opaque FLOAT32 scene-linear RGBA. No inferred scene geometry or display conversion."));
    let ci = [
        "lin_rec709_scene",
        "lin_rec2020_scene",
        "lin_p3d65_scene",
        "lin_ap1_scene",
        "lin_ap0_scene",
    ]
    .get(sp.gamut)
    .ok_or("unsupported refractive output gamut")?;
    for (k, v) in [("kimoAlphaMode", "straight"), ("colorInteropID", *ci)] {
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
        red: xy(primaries[0]),
        green: xy(primaries[1]),
        blue: xy(primaries[2]),
        white: xy(white),
    });
    image
        .write()
        .non_parallel()
        .to_file(path)
        .map_err(|e| e.to_string())
}
fn run(a: &Value) -> Result<Value, String> {
    let req = Request::deserialize(a).map_err(|e| format!("refractive request: {e}"))?;
    let gates = kernel::Gates {
        min_transmission: req.min_transmission,
        max_training_residual: req.max_training_residual,
        max_holdout_residual: req.max_holdout_residual,
        min_holdout_separation: req.min_holdout_separation,
    };
    gates.validate()?;
    if !req.dest_dir.is_absolute() {
        return Err("refractive requires absolute destination path".into());
    }
    let mut inputs = Vec::new();
    let mut roots = BTreeSet::new();
    let mut provenance = BTreeMap::new();
    let mut input_bytes = 0u64;
    for (role, source) in ROLES.iter().zip(req.inputs.ordered()) {
        if !source.directory.is_absolute()
            || source.directory.to_str().is_none_or(|s| s.len() > 4096)
        {
            return Err(format!(
                "refractive {role} requires bounded absolute UTF8 source directory"
            ));
        }
        let review = ReviewedPlateSequence::open(&source.directory, &source.manifest_sha256)
            .map_err(|e| format!("refractive {role}: {e}"))?;
        let p = review.provenance();
        let root = p["directory"]
            .as_str()
            .ok_or("refractive missing canonical role root")?;
        if !roots.insert(root.to_owned()) {
            return Err("refractive each calibration/heldout/target role needs a different actual canonical package directory".into());
        }
        for row in p["manifest"]["frames"]
            .as_array()
            .ok_or("refractive reviewed manifest frames missing")?
        {
            input_bytes = input_bytes
                .checked_add(
                    row["bytes"]
                        .as_u64()
                        .ok_or("refractive manifest member extent missing")?,
                )
                .filter(|v| *v <= MAX_INPUT_BYTES)
                .ok_or("refractive total reviewed original input byte limit exceeded")?;
        }
        provenance.insert(*role, p);
        inputs.push(review);
    }
    let sp = inputs[0].spec();
    if sp.width < 3 || sp.height < 3 || inputs.iter().any(|r| !same_spec(r.spec(), sp)) {
        return Err("refractive all roles require exact matching registered 3..4096 raster, working gamut/white, frame numbers and rational clock".into());
    }
    let pixels = u64::from(sp.width) * u64::from(sp.height);
    if pixels > MAX_PIXELS
        || pixels
            .checked_mul(sp.frame_count as u64)
            .and_then(|v| v.checked_mul(11))
            .is_none_or(|v| v > MAX_VISITS.min(crate::resource_limits::current().max_samples))
    {
        return Err("refractive decoded frame-role pixel budget exceeded".into());
    }
    let (w, h) = (sp.width as usize, sp.height as usize);
    // At most seven decoded input pictures and one result are resident;
    // each original decode has additional checked native decoder storage.
    crate::resource_limits::reserve(
        (pixels as usize)
            .checked_mul(16 * 9)
            .ok_or("refractive retained frame memory overflow")?,
    )?;
    for (role, source) in ROLES.iter().zip(&inputs) {
        source
            .verify_originals()
            .map_err(|e| format!("refractive {role}: {e}"))?;
    }
    let mut package = OutputSequence::new(&req.dest_dir, sp)?;
    let mut metrics = Vec::new();
    for f in sp.first_frame..sp.first_frame + sp.frame_count as i64 {
        crate::guard::check();
        let mut hashes = BTreeMap::new();
        let mut backings = BTreeSet::new();
        let mut pictures = Vec::new();
        for (n, (role, source)) in ROLES.iter().zip(&inputs).enumerate() {
            let frame = source
                .checkout(f, package.stage())
                .map_err(|e| format!("refractive frame {f} {role}: {e}"))?;
            let hash = hash_frame(&frame);
            if n < 4 || n == 8 || n == 10 {
                if !backings.insert(hash.clone()) {
                    return Err(format!("refractive frame {f} needs distinct decoded training/heldout/target backings; duplicated {role}"));
                }
            }
            hashes.insert(*role, hash);
            if n < 4 {
                kernel::validate_pattern(n, &frame.d, w, h)
                    .map_err(|e| format!("refractive frame {f}: {e}"))?;
            } else {
                pictures.push(frame);
            }
        }
        let tex = kernel::holdout_texture(&pictures[4].d, w, h, gates.min_holdout_separation)
            .map_err(|e| format!("refractive frame {f}: {e}"))?;
        let (rgba, m) = kernel::render(
            std::array::from_fn(|n| pictures[n].d.as_slice()),
            &pictures[5].d,
            &pictures[4].d,
            &pictures[6].d,
            w,
            h,
            gates,
        )
        .map_err(|e| format!("refractive frame {f}: {e}"))?;
        // No stored calibration is inferred from withheld capture or target.
        drop(pictures);
        let frame = Frame { w, h, d: rgba };
        let output_hash = hash_frame(&frame);
        let path = package.frame_path(f)?;
        write_picture(&path, &frame, sp, f)?;
        drop(frame);
        package.record_frame(f, Some(&output_hash))?;
        metrics.push(json!({"source_frame":f,"source_rgba_f32le_sha256":hashes,"output_rgba_f32le_sha256":output_hash,
            "opaque_pixels":m.opaque_pixels,"transmitting_pixels":m.transmitting_pixels,"exact_identity_pixels":m.exact_identity_pixels,
            "max_training_residual":m.max_training_residual,"max_holdout_residual":m.max_holdout_residual,
            "min_measured_holdout_separation":m.min_holdout_separation,"min_measured_local_transmitted_holdout_response":m.min_holdout_local_response,"heldout_nonaffine_axis_peak":tex,
            "max_encoded_coordinate_error_px":m.max_encoded_coordinate_error_px,"max_capture_rounding_coordinate_bound_px":m.max_capture_rounding_coordinate_bound_px,"max_measured_displacement_px":m.max_measured_displacement_px}));
    }
    let receipt=package.finish_checked(json!({"profile":kernel::PROFILE,"inputs":provenance,"reviewed_thresholds":{
            "min_transmission":gates.min_transmission,"max_training_residual":gates.max_training_residual,
            "max_holdout_residual":gates.max_holdout_residual,"min_holdout_separation":gates.min_holdout_separation},
        "raster_spec":sp,"frame_metrics":metrics,"reviewed_input_bytes":input_bytes,
        "calibration":"exact RGB black=0, white=1, x ramp=x/next_power_of_two(width), y ramp=y/next_power_of_two(height)",
        "model":"P_RGB + T_RGB * target_bilinear(common_x,common_y); fit f64 then explicit FLOAT32 coefficient and output validation",
        "scope":"Explicit registered controlled capture point-remap profile; no physical independence guarantee, reconstructed scene geometry, arbitrary scatter, chromatic coordinate offsets or generalized optical-flow inference."}),
        ||{
            for (role,source) in ROLES.iter().zip(&inputs){source.verify_originals().map_err(|e|format!("refractive {role}: {e}"))?;}
            Ok(())
        })?;
    Ok(
        json!({"published":true,"profile":kernel::PROFILE,"receipt":receipt,"frame_metrics":metrics,"alpha":"opaque","reviewed_input_bytes":input_bytes}),
    )
}
pub(super) fn command() -> Command {
    let role = json!({"type":"object","additionalProperties":false,"required":["directory","manifest_sha256"],
        "properties":{"directory":{"type":"string","description":"Absolute local reviewed exact scene-linear FLOAT32 EXR package"},
                      "manifest_sha256":{"type":"string","description":"Full SHA256 of exact manifest.json bytes"}}});
    let props = ROLES
        .iter()
        .map(|s| ((*s).into(), role.clone()))
        .collect::<serde_json::Map<String, Value>>();
    Command{name:"replace_verified_refractive_backing_sequence",mutates:false,
        description:"Calibrate and recompose a refractive plate using reviewed optical captures. Requires opaque matched-clock EXR black/white and dyadic x/y ramp backing/capture pairs plus an independent withheld textured backing/capture. Measure one common subpixel backdrop coordinate, signed additive HDR foreground and physical RGB transmission; fail on unsupported coordinates, inconsistent captures or inadequate heldout texture/residuals. Apply the validated stored FLOAT32 model to a distinct reviewed target backing, publish verified standard opaque scene-linear EXR sequence atomically. No inferred geometry, arbitrary scattering, optical flow, color transformation or project changes.",
        schema:obj(vec![("inputs",json!({"type":"object","additionalProperties":false,"properties":props,"required":ROLES})),
            ("dest_dir",s("Absolute new output directory; must not exist")),
            ("min_transmission",json!({"type":"number","minimum":1e-4,"maximum":1.,"description":"Each nonzero channel transmission must meet this review threshold"})),
            ("max_training_residual",json!({"type":"number","minimum":1e-7,"maximum":0.01})),
            ("max_holdout_residual",json!({"type":"number","minimum":1e-7,"maximum":0.01})),
            ("min_holdout_separation",json!({"type":"number","minimum":1e-5,"maximum":1.,"description":"Minimum independent transmitted heldout separation from each calibration observation; > both twice max_holdout_residual and the sum of training + heldout residual gates"}))],
            &["inputs","dest_dir","min_transmission","max_training_residual","max_holdout_residual","min_holdout_separation"]),
        run:|_,a|run(a)}
}
