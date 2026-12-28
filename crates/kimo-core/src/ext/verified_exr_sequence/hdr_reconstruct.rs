//! Reviewed calibrated multi-exposure HDR plate turnover. Actual captured
//! words, separate eligibility masks and independent heldout exposures are
//! pinned before the fit and reverified before atomic output publication.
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
#[path = "hdr_reconstruct/kernel.rs"]
mod kernel;
const MAX_PIXELS: u64 = 8_388_608;
const MAX_VISITS: u64 = 192_000_000;
const MAX_INPUT_BYTES: u64 = 8 << 30;

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Source {
    directory: PathBuf,
    manifest_sha256: String,
}
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Bracket {
    gain: f64,
    capture: Source,
    visibility: Source,
}
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Request {
    training: Vec<Bracket>,
    heldout: Bracket,
    base: Source,
    repair_region: Source,
    dest_dir: PathBuf,
    black: [f64; 3],
    floor: [f64; 3],
    ceiling: [f64; 3],
    min_interior_margin: f64,
    max_capture_residual: f64,
    max_radiance_residual: f64,
    max_rounding_radiance_bound: f64,
    max_collar_residual: f64,
}
fn encode_response(v: [f64; 3]) -> Result<[f32; 3], String> {
    let a = v.map(|x| x as f32);
    if (0..3).any(|j| !v[j].is_finite() || f64::from(a[j]) != v[j]) {
        return Err("HDR reconstruction black/floor/ceiling must declare exact representable FLOAT32 values".into());
    }
    Ok(a)
}
fn registration(a: SequencePackageSpec, b: SequencePackageSpec) -> bool {
    (
        a.width,
        a.height,
        a.rate_num,
        a.rate_den,
        a.first_frame,
        a.frame_count,
        a.gamut,
        a.reference_white_nits.to_bits(),
    ) == (
        b.width,
        b.height,
        b.rate_num,
        b.rate_den,
        b.first_frame,
        b.frame_count,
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
    let (p, w) = crate::color::managed::chroma(sp.gamut);
    let xy = |v: [f64; 2]| Vec2(v[0] as f32, v[1] as f32);
    let mut at = LayerAttributes::named("verified-calibrated-bracket-hdr-picture");
    at.white_luminance = Some(sp.reference_white_nits as f32);
    at.adopted_neutral = Some(xy(w));
    at.comments=Some(Text::from("Reviewed calibrated linear bracket radiance reconstruction. Straight opaque FLOAT32 scene-linear RGBA. No display conversion or invented highlight detail."));
    let color = [
        "lin_rec709_scene",
        "lin_rec2020_scene",
        "lin_p3d65_scene",
        "lin_ap1_scene",
        "lin_ap0_scene",
    ]
    .get(sp.gamut)
    .ok_or("HDR reconstruction unsupported working gamut")?;
    for (k, v) in [("kimoAlphaMode", "straight"), ("colorInteropID", *color)] {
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
    if a["training"]
        .as_array()
        .is_none_or(|v| !(3..=4).contains(&v.len()))
    {
        return Err(
            "HDR reconstruction requires three or four explicitly reviewed exposure roles".into(),
        );
    }
    let req = Request::deserialize(a).map_err(|e| format!("HDR reconstruction request: {e}"))?;
    let gates = kernel::Gates {
        min_interior_margin: req.min_interior_margin,
        max_capture_residual: req.max_capture_residual,
        max_radiance_residual: req.max_radiance_residual,
        max_rounding_radiance_bound: req.max_rounding_radiance_bound,
        max_collar_residual: req.max_collar_residual,
    };
    let resp = kernel::Response {
        black: encode_response(req.black)?,
        floor: encode_response(req.floor)?,
        ceiling: encode_response(req.ceiling)?,
    };
    gates.validate()?;
    resp.validate(gates)?;
    let gains = req.training.iter().map(|b| b.gain).collect::<Vec<_>>();
    kernel::validate_gains(&gains, req.heldout.gain)?;
    if !req.dest_dir.is_absolute() {
        return Err("HDR reconstruction requires absolute output directory".into());
    }
    let mut roles = Vec::new();
    for (i, b) in req.training.iter().enumerate() {
        roles.push((format!("training_{i}_capture"), &b.capture));
        roles.push((format!("training_{i}_visibility"), &b.visibility));
    }
    roles.extend([
        ("heldout_capture".into(), &req.heldout.capture),
        ("heldout_visibility".into(), &req.heldout.visibility),
        ("base".into(), &req.base),
        ("repair_region".into(), &req.repair_region),
    ]);
    let mut inputs = Vec::new();
    let mut roots = BTreeSet::new();
    let mut provenance = BTreeMap::new();
    let mut bytes = 0u64;
    for (role, src) in &roles {
        if !src.directory.is_absolute() || src.directory.to_str().is_none_or(|s| s.len() > 4096) {
            return Err(format!(
                "HDR reconstruction {role} requires bounded absolute UTF8 source directory"
            ));
        }
        let s = ReviewedPlateSequence::open(&src.directory, &src.manifest_sha256)
            .map_err(|e| format!("HDR reconstruction {role}: {e}"))?;
        let p = s.provenance();
        if !roots.insert(
            p["directory"]
                .as_str()
                .ok_or("HDR reconstruction missing canonical role root")?
                .to_owned(),
        ) {
            return Err("HDR reconstruction each capture, visibility, base and region role requires a different actual canonical package directory".into());
        }
        for row in p["manifest"]["frames"]
            .as_array()
            .ok_or("HDR reconstruction missing manifest frames")?
        {
            bytes = bytes
                .checked_add(
                    row["bytes"]
                        .as_u64()
                        .ok_or("HDR reconstruction missing source extent")?,
                )
                .filter(|n| *n <= MAX_INPUT_BYTES)
                .ok_or("HDR reconstruction total reviewed input byte limit exceeded")?;
        }
        provenance.insert(role.clone(), p);
        inputs.push(s);
    }
    let heldout_index = 2 * req.training.len();
    let base_index = heldout_index + 2;
    let region_index = base_index + 1;
    let sp = inputs[base_index].spec();
    if inputs.iter().any(|s| !registration(s.spec(), sp)) {
        return Err("HDR reconstruction all roles require exact matching registered raster, frame identities, rational clock, gamut and white reference".into());
    }
    let pixel = u64::from(sp.width) * u64::from(sp.height);
    let visits = pixel
        .checked_mul(sp.frame_count as u64)
        .and_then(|v| v.checked_mul(roles.len() as u64))
        .ok_or("HDR reconstruction decoded sample visits overflow")?;
    if pixel > MAX_PIXELS || visits > MAX_VISITS.min(crate::resource_limits::current().max_samples)
    {
        return Err("HDR reconstruction total decoded frame-role pixel budget exceeded".into());
    }
    let (w, h) = (sp.width as usize, sp.height as usize);
    crate::resource_limits::reserve(
        (pixel as usize)
            .checked_mul(16 * (roles.len() + 2))
            .ok_or("HDR reconstruction retained raster storage overflow")?,
    )?;
    for ((role, _), s) in roles.iter().zip(&inputs) {
        s.verify_originals()
            .map_err(|e| format!("HDR reconstruction {role}: {e}"))?;
    }
    let mut package = OutputSequence::new(&req.dest_dir, sp)?;
    let mut rows = Vec::new();
    let mut active_total = 0usize;
    for f in sp.first_frame..sp.first_frame + sp.frame_count as i64 {
        crate::guard::check();
        let mut pictures = Vec::new();
        let mut hashes = BTreeMap::new();
        let mut capture_hashes = BTreeSet::new();
        for (i, ((role, _), s)) in roles.iter().zip(&inputs).enumerate() {
            let picture = s
                .checkout(f, package.stage())
                .map_err(|e| format!("HDR reconstruction {role} frame {f}: {e}"))?;
            let hash = hash_frame(&picture);
            if i <= heldout_index && i % 2 == 0 && !capture_hashes.insert(hash.clone()) {
                return Err(format!("HDR reconstruction frame {f} distinct exposure captures required; {role} repeats exact decoded words"));
            }
            hashes.insert(role.clone(), hash);
            pictures.push(picture);
        }
        let train = gains
            .iter()
            .enumerate()
            .map(|(i, &gain)| kernel::Exposure {
                gain,
                capture: &pictures[2 * i].d,
                visibility: &pictures[2 * i + 1].d,
            })
            .collect::<Vec<_>>();
        let heldout = kernel::Exposure {
            gain: req.heldout.gain,
            capture: &pictures[heldout_index].d,
            visibility: &pictures[heldout_index + 1].d,
        };
        let (d, m) = kernel::render(
            &train,
            heldout,
            &pictures[base_index].d,
            &pictures[region_index].d,
            w,
            h,
            resp,
            gates,
        )
        .map_err(|e| format!("HDR reconstruction frame {f}: {e}"))?;
        drop(pictures);
        active_total = active_total
            .checked_add(m.active_pixels)
            .ok_or("HDR reconstruction active count overflow")?;
        let frame = Frame { w, h, d };
        let output_hash = hash_frame(&frame);
        let path = package.frame_path(f)?;
        write_picture(&path, &frame, sp, f)?;
        drop(frame);
        package.record_frame(f, Some(&output_hash))?;
        let counts = m
            .exposure_counts
            .iter()
            .take(gains.len())
            .zip(&gains)
            .map(|(c, gain)| {
                json!({"gain":gain,
            "lower_censored_channels":c.lower_censored,"upper_censored_channels":c.upper_censored,
            "unsaturated_training_channels":c.unsaturated,"excluded_channels":c.excluded})
            })
            .collect::<Vec<_>>();
        rows.push(json!({"source_frame":f,"input_rgba_f32le_sha256":hashes,"output_rgba_f32le_sha256":output_hash,
            "active_reconstructed_pixels":m.active_pixels,"protected_exact_pixels":m.protected_pixels,"checked_collar_pixels":m.collar_pixels,
            "recovered_lower_censored_channels":m.recovered_lower_censored_channels,"recovered_upper_censored_channels":m.recovered_upper_censored_channels,
            "visible_training_counts":counts,"min_unsaturated_training_support":m.min_support,"min_unsaturated_gain_span":m.min_gain_span,
            "max_training_capture_residual":m.max_training_capture_residual,"max_training_radiance_residual":m.max_training_radiance_residual,
            "max_holdout_capture_residual":m.max_holdout_capture_residual,"max_holdout_radiance_residual":m.max_holdout_radiance_residual,
            "max_rounding_radiance_bound":m.max_rounding_radiance_bound,
            "max_training_observation_rounding_bound":m.max_training_observation_rounding_bound,
            "max_heldout_observation_rounding_bound":m.max_heldout_observation_rounding_bound,"max_collar_residual":m.max_collar_residual}));
    }
    if active_total == 0 {
        return Err(
            "HDR reconstruction repair sequence contains no active recovered pixels".into(),
        );
    }
    let response_json = json!({"black":resp.black,"floor":resp.floor,"ceiling":resp.ceiling,"training_gains":gains,"heldout_gain":req.heldout.gain});
    let receipt=package.finish_checked(json!({"profile":kernel::PROFILE,"sources":provenance,"raster_spec":sp,"response":response_json,
        "reviewed_gates":{"min_interior_margin":gates.min_interior_margin,"max_capture_residual":gates.max_capture_residual,
            "max_radiance_residual":gates.max_radiance_residual,"max_rounding_radiance_bound":gates.max_rounding_radiance_bound,
            "max_collar_residual":gates.max_collar_residual},
        "frame_metrics":rows,"reviewed_input_bytes":bytes,"decoded_role_pixel_samples":visits,
        "model":"shared declared linear exposure response, exact censored endpoints verified only, at least two separated visible unsaturated training observations per RGB channel, withheld visible/interior evidence, FLOAT32 output and protected collar validation",
        "scope":"Controlled registered bracket captures and declared calibration, no inferred camera response/alignment, missing-detail synthesis, motion deghost hallucination, tone map or display conversion."}),
        ||{for ((role,_),s) in roles.iter().zip(&inputs){s.verify_originals().map_err(|e|format!("HDR reconstruction {role}: {e}"))?;}Ok(())})?;
    Ok(
        json!({"published":true,"profile":kernel::PROFILE,"receipt":receipt,"response":response_json,"frame_metrics":rows,"reviewed_input_bytes":bytes}),
    )
}
pub(super) fn command() -> Command {
    let role = json!({"type":"object","additionalProperties":false,"required":["directory","manifest_sha256"],"properties":{
        "directory":{"type":"string","description":"Absolute reviewed matching opaque scene-linear FLOAT32 EXR package"},
        "manifest_sha256":{"type":"string","description":"Full SHA256 of exact manifest.json"}}});
    let bracket = json!({"type":"object","additionalProperties":false,"required":["gain","capture","visibility"],"properties":{
        "gain":{"type":"number","minimum":1./256.,"maximum":64.,"description":"Explicit linear scene-to-sensor exposure gain; independent, separated from other roles"},
        "capture":role,"visibility":role}});
    let rgb = json!({"type":"array","minItems":3,"maxItems":3,"items":{"type":"number","minimum":-16.,"maximum":16.},
        "description":"Exactly FLOAT32-representable calibrated RGB response values"});
    Command{name:"reconstruct_verified_hdr_bracket_sequence",mutates:false,
        description:"Recover observed signed/HDR scene-linear RGB from reviewed registered linear exposure brackets. Requires explicit calibrated black/clip endpoints and binary per-exposure visibility. Fit only separated visible unsaturated training measurements, independently verify actual withheld visible interior exposure and censored inequalities, reject ambiguous clipping, underresolved precision and protected collar mismatch. Preserve base outside exact, fully hash/reopen and atomically publish opaque FLOAT32 EXRs. No inferred motion/alignment, invented highlights, camera response fitting or display transform.",
        schema:obj(vec![("training",json!({"type":"array","minItems":3,"maxItems":4,"items":bracket})),("heldout",bracket),
            ("base",role.clone()),("repair_region",role),("dest_dir",s("Absolute new destination directory")),
            ("black",rgb.clone()),("floor",rgb.clone()),("ceiling",rgb),
            ("min_interior_margin",json!({"type":"number","minimum":1e-6,"maximum":0.1})),
            ("max_capture_residual",json!({"type":"number","minimum":1e-7,"maximum":0.02})),
            ("max_radiance_residual",json!({"type":"number","minimum":1e-6,"maximum":0.2})),
            ("max_rounding_radiance_bound",json!({"type":"number","minimum":1e-8,"maximum":0.01})),
            ("max_collar_residual",json!({"type":"number","minimum":0.,"maximum":0.1}))],
            &["training","heldout","base","repair_region","dest_dir","black","floor","ceiling","min_interior_margin",
                "max_capture_residual","max_radiance_residual","max_rounding_radiance_bound","max_collar_residual"]),
        run:|_,a|run(a)}
}
#[cfg(test)]
mod tests {
    use super::encode_response;
    #[test]
    fn declared_calibration_values_must_resolve_exact_stored_float_words() {
        assert_eq!(
            encode_response([0.125, -0.0625, 1.125]).unwrap(),
            [0.125, -0.0625, 1.125]
        );
        assert!(encode_response([0.1, 0., 1.]).is_err());
    }
}
