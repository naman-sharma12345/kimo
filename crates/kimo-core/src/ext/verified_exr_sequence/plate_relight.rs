//! Capture-calibrated diffuse plate relighting from separately reviewed,
//! registered original directional illumination. Atomic native picture
//! turnover, no guessed geometry, shadows, material or motion inference.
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
#[path = "plate_relight/kernel.rs"]
mod kernel;
const MAX_PIXELS: u64 = 8_388_608;
const MAX_VISITS: u64 = 200_000_000;
const MAX_INPUT_BYTES: u64 = 8 << 30;

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Source {
    directory: PathBuf,
    manifest_sha256: String,
}
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Capture {
    direction: [f64; 3],
    irradiance: f64,
    capture: Source,
    visibility: Source,
}
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Directional {
    direction: [f64; 3],
    irradiance: [f64; 3],
}
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Request {
    ambient: Source,
    training: Vec<Capture>,
    heldout: Capture,
    base: Source,
    repair_region: Source,
    new_lights: Vec<Directional>,
    dest_dir: PathBuf,
    min_lit_signal: f64,
    min_identifiable_albedo: f64,
    min_lit_cos: f64,
    min_view_cos: f64,
    max_condition: f64,
    max_rank_error: f64,
    max_capture_residual: f64,
    max_diffuse_residual: f64,
    max_normal_uncertainty: f64,
    max_albedo_uncertainty: f64,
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
    let mut at = LayerAttributes::named("verified-calibrated-lambertian-plate-relight");
    at.white_luminance = Some(sp.reference_white_nits as f32);
    at.adopted_neutral = Some(xy(w));
    at.comments=Some(Text::from("Reviewed calibrated diffuse photometric plate relight. Straight opaque FLOAT32 scene-linear RGBA. No inferred geometry, cast visibility, display transform or specular reconstruction."));
    let color = [
        "lin_rec709_scene",
        "lin_rec2020_scene",
        "lin_p3d65_scene",
        "lin_ap1_scene",
        "lin_ap0_scene",
    ]
    .get(sp.gamut)
    .ok_or("plate relight unsupported working gamut")?;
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
        .is_none_or(|v| !(4..=6).contains(&v.len()))
        || a["new_lights"]
            .as_array()
            .is_none_or(|v| !(1..=8).contains(&v.len()))
    {
        return Err(
            "plate relight requires 4..6 calibrated training captures and 1..8 authored new lights"
                .into(),
        );
    }
    let req = Request::deserialize(a).map_err(|e| format!("plate relight request: {e}"))?;
    let gates = kernel::Gates {
        min_lit_signal: req.min_lit_signal,
        min_identifiable_albedo: req.min_identifiable_albedo,
        min_lit_cos: req.min_lit_cos,
        min_view_cos: req.min_view_cos,
        max_condition: req.max_condition,
        max_rank_error: req.max_rank_error,
        max_capture_residual: req.max_capture_residual,
        max_diffuse_residual: req.max_diffuse_residual,
        max_normal_uncertainty: req.max_normal_uncertainty,
        max_albedo_uncertainty: req.max_albedo_uncertainty,
    };
    gates.validate()?;
    let lights = req
        .training
        .iter()
        .map(|r| kernel::Light::new(r.direction, r.irradiance))
        .collect::<Result<Vec<_>, _>>()?;
    let held = kernel::Light::new(req.heldout.direction, req.heldout.irradiance)?;
    let new = req
        .new_lights
        .iter()
        .map(|r| kernel::NewLight::new(r.direction, r.irradiance))
        .collect::<Result<Vec<_>, _>>()?;
    kernel::validate_lights(&lights, held, &new)?;
    if !req.dest_dir.is_absolute() {
        return Err("plate relight requires absolute destination directory".into());
    }
    let mut roles = vec![("ambient".to_owned(), &req.ambient)];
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
                "plate relight {role} requires bounded absolute UTF8 source directory"
            ));
        }
        let s = ReviewedPlateSequence::open(&src.directory, &src.manifest_sha256)
            .map_err(|e| format!("plate relight {role}: {e}"))?;
        let p = s.provenance();
        if !roots.insert(
            p["directory"]
                .as_str()
                .ok_or("plate relight canonical role root missing")?
                .to_owned(),
        ) {
            return Err("plate relight each ambient, capture, visibility, base and region role requires a different actual canonical package directory".into());
        }
        for row in p["manifest"]["frames"]
            .as_array()
            .ok_or("plate relight missing manifest frames")?
        {
            bytes = bytes
                .checked_add(
                    row["bytes"]
                        .as_u64()
                        .ok_or("plate relight source extent missing")?,
                )
                .filter(|v| *v <= MAX_INPUT_BYTES)
                .ok_or("plate relight aggregate reviewed input byte limit exceeded")?;
        }
        provenance.insert(role.clone(), p);
        inputs.push(s);
    }
    let held_index = 1 + 2 * lights.len();
    let base_index = held_index + 2;
    let region_index = base_index + 1;
    let sp = inputs[base_index].spec();
    if inputs.iter().any(|s| !registration(s.spec(), sp)) {
        return Err("plate relight all roles require exact same registered image raster, frame identities, rational clock, gamut and white reference".into());
    }
    let pixel = u64::from(sp.width) * u64::from(sp.height);
    let visits = pixel
        .checked_mul(sp.frame_count as u64)
        .and_then(|v| v.checked_mul(roles.len() as u64))
        .ok_or("plate relight decoded role work overflow")?;
    if pixel > MAX_PIXELS || visits > MAX_VISITS.min(crate::resource_limits::current().max_samples)
    {
        return Err("plate relight total decoded role-pixel work budget exceeded".into());
    }
    let (w, h) = (sp.width as usize, sp.height as usize);
    crate::resource_limits::reserve(
        (pixel as usize)
            .checked_mul(16 * (roles.len() + 2))
            .ok_or("plate relight retained raster memory overflow")?,
    )?;
    for ((role, _), s) in roles.iter().zip(&inputs) {
        s.verify_originals()
            .map_err(|e| format!("plate relight {role}: {e}"))?;
    }
    let mut package = OutputSequence::new(&req.dest_dir, sp)?;
    let mut rows = Vec::new();
    let mut active_total = 0usize;
    for f in sp.first_frame..sp.first_frame + sp.frame_count as i64 {
        crate::guard::check();
        let mut photos = Vec::new();
        let mut hashes = BTreeMap::new();
        let mut light_words = BTreeSet::new();
        for (i, ((role, _), s)) in roles.iter().zip(&inputs).enumerate() {
            let picture = s
                .checkout(f, package.stage())
                .map_err(|e| format!("plate relight {role} frame {f}: {e}"))?;
            let hash = hash_frame(&picture);
            if (i == 0 || (i <= held_index && i % 2 == 1)) && !light_words.insert(hash.clone()) {
                return Err(format!("plate relight frame {f} requires distinct actual ambient/illumination capture words; duplicate {role}"));
            }
            hashes.insert(role.clone(), hash);
            photos.push(picture);
        }
        let train = lights
            .iter()
            .enumerate()
            .map(|(i, &light)| kernel::Exposure {
                light,
                capture: &photos[1 + 2 * i].d,
                visibility: &photos[2 + 2 * i].d,
            })
            .collect::<Vec<_>>();
        let ho = kernel::Exposure {
            light: held,
            capture: &photos[held_index].d,
            visibility: &photos[held_index + 1].d,
        };
        let (d, m) = kernel::render(
            &train,
            ho,
            &photos[0].d,
            &photos[base_index].d,
            &photos[region_index].d,
            &new,
            w,
            h,
            gates,
        )
        .map_err(|e| format!("plate relight frame {f}: {e}"))?;
        active_total = active_total
            .checked_add(m.active_pixels)
            .ok_or("plate relight active count overflow")?;
        drop(photos);
        let frame = Frame { w, h, d };
        let hash = hash_frame(&frame);
        let path = package.frame_path(f)?;
        write_picture(&path, &frame, sp, f)?;
        drop(frame);
        package.record_frame(f, Some(&hash))?;
        rows.push(json!({"source_frame":f,"input_rgba_f32le_sha256":hashes,"output_rgba_f32le_sha256":hash,
            "active_relit_pixels":m.active_pixels,"protected_exact_pixels":m.protected_pixels,
            "positive_training_observations":m.positive_training_observations,"dark_training_observations":m.dark_training_observations,
            "excluded_training_observations":m.excluded_training_observations,"min_lit_support":m.min_lit_support,
            "max_directional_condition_bound":m.max_condition_bound,"max_rank_error":m.max_rank_error,
            "max_normal_rounding_uncertainty_chord":m.max_normal_uncertainty,"max_albedo_rounding_uncertainty":m.max_albedo_uncertainty,
            "max_training_capture_residual":m.max_training_capture_residual,"max_training_diffuse_residual":m.max_training_diffuse_residual,
            "max_holdout_capture_residual":m.max_holdout_capture_residual,"max_holdout_diffuse_residual":m.max_holdout_diffuse_residual,
            "min_heldout_lit_cos":m.min_heldout_cos,"min_facing_normal_z":m.min_view_cos,
            "max_training_observation_rounding":m.max_training_observation_rounding,"max_heldout_observation_rounding":m.max_heldout_observation_rounding,
            "zero_back_facing_new_light_evaluations":m.back_facing_new_light_pixels}));
    }
    if active_total == 0 {
        return Err("plate relight sequence contains no active relit pixels".into());
    }
    let light_profile = json!({"normalized_training":lights.iter().map(|l|json!({"direction":l.direction,"neutral_irradiance":l.irradiance})).collect::<Vec<_>>(),
        "normalized_heldout":{"direction":held.direction,"neutral_irradiance":held.irradiance},
        "normalized_new":new.iter().map(|l|json!({"direction":l.direction,"rgb_irradiance":l.irradiance})).collect::<Vec<_>>()});
    let receipt=package.finish_checked(json!({"profile":kernel::PROFILE,"sources":provenance,"raster_spec":sp,"light_profile":light_profile,
        "reviewed_gates":{"min_lit_signal":gates.min_lit_signal,"min_identifiable_albedo":gates.min_identifiable_albedo,
            "min_lit_cos":gates.min_lit_cos,"min_view_cos":gates.min_view_cos,"max_condition":gates.max_condition,"max_rank_error":gates.max_rank_error,
            "max_capture_residual":gates.max_capture_residual,"max_diffuse_residual":gates.max_diffuse_residual,
            "max_normal_uncertainty":gates.max_normal_uncertainty,"max_albedo_uncertainty":gates.max_albedo_uncertainty},
        "frame_metrics":rows,"reviewed_input_bytes":bytes,"decoded_role_pixel_samples":visits,
        "model":"actual reviewed ambient P plus bounded diffuse RGB albedo times known irradiance and max(0,n dot light). Solve per-channel gradients from positive visible training lights, strict Gram and rank admission; verify actual dark and genuinely separate lit heldout; actual encoded FLOAT32 unit-normal/albedo model applied to new colored directional lights.",
        "scope":"Controlled registered directional captured plate Lambertian profile. No reconstructed geometry, arbitrary BRDF, inferred normals from one picture, cast shadows, specular, occlusion guess, display transform or acquisition authenticity claim."}),
        ||{for ((role,_),s) in roles.iter().zip(&inputs){s.verify_originals().map_err(|e|format!("plate relight {role}: {e}"))?;}Ok(())})?;
    Ok(
        json!({"published":true,"profile":kernel::PROFILE,"receipt":receipt,"light_profile":light_profile,"frame_metrics":rows,"reviewed_input_bytes":bytes}),
    )
}
pub(super) fn command() -> Command {
    let source = json!({"type":"object","additionalProperties":false,"required":["directory","manifest_sha256"],"properties":{
        "directory":{"type":"string","description":"Absolute reviewed matching opaque scene-linear FLOAT32 EXR package"},
        "manifest_sha256":{"type":"string","description":"Exact manifest.json full SHA256"}}});
    let direction = json!({"type":"array","minItems":3,"maxItems":3,"items":{"type":"number","minimum":-1.,"maximum":1.},"description":"Unit camera-facing (+Z toward camera) light direction"});
    let capture = json!({"type":"object","additionalProperties":false,"required":["direction","irradiance","capture","visibility"],"properties":{
        "direction":direction,"irradiance":{"type":"number","minimum":1./256.,"maximum":64.,"description":"Known neutral incident directional irradiance"},
        "capture":source,"visibility":source}});
    let new = json!({"type":"object","additionalProperties":false,"required":["direction","irradiance"],"properties":{
        "direction":direction,"irradiance":{"type":"array","minItems":3,"maxItems":3,"items":{"type":"number","minimum":0.,"maximum":64.},"description":"Authored RGB incident directional irradiance"}}});
    Command{name:"relight_verified_photometric_plate_sequence",mutates:false,
        description:"Measure diffuse facing normals and bounded RGB albedo from reviewed registered light captures. Requires independent directional-illumination and actual ambient captures. Require well-conditioned positive visible training light observations, rank-one Lambertian response and independently heldout lit capture, conservative FLOAT32 precision and strict residual checks. Apply new colored directional irradiances to the measured model; signed/HDR opaque native scene-linear EXRs, exact exterior, atomic pinned source verification. No scene geometry reconstruction, cast shadows, specular or guessed material.",
        schema:obj(vec![("ambient",source.clone()),("training",json!({"type":"array","minItems":4,"maxItems":6,"items":capture})),("heldout",capture),
            ("base",source.clone()),("repair_region",source),("new_lights",json!({"type":"array","minItems":1,"maxItems":8,"items":new})),
            ("dest_dir",s("Absolute absent destination directory")),
            ("min_lit_signal",json!({"type":"number","minimum":1e-5,"maximum":1.})),
            ("min_identifiable_albedo",json!({"type":"number","minimum":1e-4,"maximum":0.5})),
            ("min_lit_cos",json!({"type":"number","minimum":0.01,"maximum":0.5})),("min_view_cos",json!({"type":"number","minimum":0.01,"maximum":0.5})),
            ("max_condition",json!({"type":"number","minimum":2.,"maximum":512.})),
            ("max_rank_error",json!({"type":"number","minimum":1e-7,"maximum":0.02})),
            ("max_capture_residual",json!({"type":"number","minimum":1e-7,"maximum":0.01})),
            ("max_diffuse_residual",json!({"type":"number","minimum":1e-7,"maximum":0.02})),
            ("max_normal_uncertainty",json!({"type":"number","minimum":1e-6,"maximum":0.05})),
            ("max_albedo_uncertainty",json!({"type":"number","minimum":1e-6,"maximum":0.05}))],
            &["ambient","training","heldout","base","repair_region","new_lights","dest_dir","min_lit_signal","min_identifiable_albedo",
                "min_lit_cos","min_view_cos","max_condition","max_rank_error","max_capture_residual","max_diffuse_residual",
                "max_normal_uncertainty","max_albedo_uncertainty"]),
        run:|_,a|run(a)}
}
