//! Measured static lens-emitter additive field response. Independent
//! RGB primary, mixed-color and simultaneous-pair calibration, then
//! authored visible-light increments on an explicitly response-free base.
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
#[path = "lens_response/kernel.rs"]
mod kernel;
const MAX_PIXELS: u64 = 2_097_152;
const MAX_VISITS: u64 = 160_000_000;
const MAX_INPUT_BYTES: u64 = 8 << 30;
const TOTAL_TERMS: usize = 1_200_000_000;
const STATIC_ROLES: usize = 16;
const BASE: usize = 16;
const REGION: usize = 17;
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Source {
    directory: PathBuf,
    manifest_sha256: String,
}
#[derive(Clone, Copy, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Emitter {
    position: [f64; 2],
    energy_rgb: [f64; 3],
}
impl Emitter {
    fn native(self) -> kernel::Emitter {
        kernel::Emitter {
            position: self.position,
            energy: self.energy_rgb,
        }
    }
}
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Corner {
    position: [f64; 2],
    primary_strength_rgb: [f64; 3],
    primary_captures: [Source; 3],
}
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Holdout {
    emitter: Emitter,
    capture: Source,
}
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Key {
    source_frame: i64,
    emitters: Vec<Emitter>,
}
#[derive(Clone, Copy, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum ResponseScope {
    CompleteMeasuredEmitterIncrement,
    ReviewedFlareOnlyIncrement,
}
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Request {
    dark: Source,
    field_min_xy: [f64; 2],
    field_max_xy: [f64; 2],
    corners: [Corner; 4],
    heldout: [Holdout; 2],
    simultaneous_pair_capture: Source,
    saturation_rgb: [f64; 3],
    base: Source,
    repair_region: Source,
    response_scope: ResponseScope,
    base_excludes_calibrated_response: bool,
    frames: Vec<Key>,
    dest_dir: PathBuf,
    max_heldout_abs_error: f64,
    max_pair_superposition_abs_error: f64,
    max_residual_relative: f64,
    max_uncertainty_abs: f64,
    max_uncertainty_relative: f64,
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
    let mut at = LayerAttributes::named("verified-measured-lens-emitter-response");
    at.white_luminance = Some(sp.reference_white_nits as f32);
    at.adopted_neutral = Some(xy(w));
    at.comments=Some(Text::from("Reviewed measured additive lens-emitter field response. Straight FLOAT32 scene-linear RGBA. Declared calibrated optical increment only; no inferred glare/direct separation or hidden light visibility."));
    let color = [
        "lin_rec709_scene",
        "lin_rec2020_scene",
        "lin_p3d65_scene",
        "lin_ap1_scene",
        "lin_ap0_scene",
    ]
    .get(sp.gamut)
    .ok_or("lens response unsupported working gamut")?;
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
fn raster_registration(a: SequencePackageSpec, b: SequencePackageSpec) -> bool {
    (a.width, a.height, a.gamut, a.reference_white_nits.to_bits())
        == (b.width, b.height, b.gamut, b.reference_white_nits.to_bits())
}
fn atlas(photos: &[Frame], saturation: [f64; 3]) -> kernel::Atlas<'_> {
    kernel::Atlas {
        dark: &photos[0].d,
        captures: std::array::from_fn(|i| photos[1 + i].d.as_slice()),
        saturation,
    }
}
fn run(a: &Value) -> Result<Value, String> {
    if a["corners"].as_array().is_none_or(|r| r.len() != 4)
        || a["heldout"].as_array().is_none_or(|r| r.len() != 2)
        || a["frames"].as_array().is_none_or(|r| {
            !(1..=120).contains(&r.len())
                || r.iter()
                    .any(|k| k["emitters"].as_array().is_none_or(|v| v.len() > 8))
        })
    {
        return Err("lens response requires four exact RGB field corners, two independent mixed heldouts, their separate pair capture and 1..120 ordered target frames (up to eight emitters each)".into());
    }
    let req = Request::deserialize(a).map_err(|e| format!("lens response request: {e}"))?;
    if !req.base_excludes_calibrated_response {
        return Err("lens response requires explicit reviewed declaration that base excludes the entire calibrated additive response; no direct-core double add".into());
    }
    let gates = kernel::Gates {
        heldout_abs: req.max_heldout_abs_error,
        pair_abs: req.max_pair_superposition_abs_error,
        residual_relative: req.max_residual_relative,
        precision_abs: req.max_uncertainty_abs,
        precision_relative: req.max_uncertainty_relative,
    };
    gates.validate()?;
    if !req.dest_dir.is_absolute() || req.dest_dir.to_str().is_none_or(|s| s.len() > 4096) {
        return Err(
            "lens response requires bounded absolute UTF8 absent destination directory".into(),
        );
    }
    let mut roles = vec![("dark".to_owned(), &req.dark)];
    for (i, c) in req.corners.iter().enumerate() {
        for (j, p) in c.primary_captures.iter().enumerate() {
            roles.push((format!("corner_{i}_primary_{j}"), p));
        }
    }
    roles.extend([
        ("heldout_a".to_owned(), &req.heldout[0].capture),
        ("heldout_b".to_owned(), &req.heldout[1].capture),
        (
            "simultaneous_pair".to_owned(),
            &req.simultaneous_pair_capture,
        ),
        ("base".to_owned(), &req.base),
        ("repair_region".to_owned(), &req.repair_region),
    ]);
    let mut inputs = Vec::new();
    let mut roots = BTreeSet::new();
    let mut provenance = BTreeMap::new();
    let mut bytes = 0u64;
    for (role, src) in &roles {
        if !src.directory.is_absolute() || src.directory.to_str().is_none_or(|s| s.len() > 4096) {
            return Err(format!(
                "lens response {role} requires bounded absolute UTF8 original source directory"
            ));
        }
        let p = ReviewedPlateSequence::open_insert(&src.directory, &src.manifest_sha256)
            .map_err(|e| format!("lens response {role}: {e}"))?;
        let v = p.provenance();
        if v["manifest"]["alpha"].as_str() != Some("straight") {
            return Err(format!(
                "lens response {role} requires original straight FLOAT32 scene-linear RGBA"
            ));
        }
        if !roots.insert(
            v["directory"]
                .as_str()
                .ok_or("lens response canonical role root missing")?
                .to_owned(),
        ) {
            return Err("lens response every calibration/heldout/pair/base/region role requires distinct actual canonical source directory".into());
        }
        for row in v["manifest"]["frames"]
            .as_array()
            .ok_or("lens response missing reviewed manifest frames")?
        {
            bytes = bytes
                .checked_add(
                    row["bytes"]
                        .as_u64()
                        .ok_or("lens response missing source extent")?,
                )
                .filter(|v| *v <= MAX_INPUT_BYTES)
                .ok_or("lens response aggregate reviewed input byte budget exceeded")?;
        }
        provenance.insert(role.clone(), v);
        inputs.push(p);
    }
    let calibration = inputs[0].spec();
    let sp = inputs[BASE].spec();
    if calibration.frame_count != 1
        || inputs[..STATIC_ROLES]
            .iter()
            .any(|s| !registration(s.spec(), calibration))
    {
        return Err("lens response all sixteen static calibration roles require one exact same registered frame, clock, raster, gamut and white".into());
    }
    if !raster_registration(calibration, sp)
        || !registration(sp, inputs[REGION].spec())
        || sp.frame_count != req.frames.len()
    {
        return Err("lens response target base/region exact shot clock and frame count, calibration raster/gamut/white registration mismatch".into());
    }
    let (w, h) = (sp.width as usize, sp.height as usize);
    let field = kernel::Field::new(
        req.field_min_xy,
        req.field_max_xy,
        w,
        h,
        std::array::from_fn(|i| req.corners[i].primary_strength_rgb),
    )?;
    if field.corners() != req.corners.each_ref().map(|c| c.position) {
        return Err(
            "lens response requires exact ordered declared rectangular emitter field corners"
                .into(),
        );
    }
    let e = [
        req.heldout[0].emitter.native(),
        req.heldout[1].emitter.native(),
    ];
    let aggregate = field.holdout_range(e[0], e[1])?;
    let held = [
        field.mix(&e[..1], aggregate)?,
        field.mix(&e[1..], aggregate)?,
        field.mix(&e, aggregate)?,
    ];
    let mut mixes = Vec::new();
    for (i, f) in req.frames.iter().enumerate() {
        if f.source_frame != sp.first_frame + i as i64 {
            return Err("lens response exact ordered target source frame identity mismatch".into());
        }
        let em = f.emitters.iter().map(|e| e.native()).collect::<Vec<_>>();
        mixes.push(
            field
                .mix(&em, aggregate)
                .map_err(|e| format!("lens response target frame {}: {e}", f.source_frame))?,
        );
    }
    let pixels = u64::from(sp.width) * u64::from(sp.height);
    let visits = pixels
        .checked_mul(sp.frame_count as u64)
        .and_then(|n| n.checked_mul(2))
        .and_then(|n| {
            pixels
                .checked_mul(STATIC_ROLES as u64)
                .and_then(|x| n.checked_add(x))
        })
        .ok_or("lens response calibration/target decoded role-pixel extent overflow")?;
    let limits = crate::resource_limits::current();
    if pixels > MAX_PIXELS.min(limits.max_pixels) || visits > MAX_VISITS.min(limits.max_samples) {
        return Err(
            "lens response decoded calibration/target role-pixel work budget exceeded".into(),
        );
    }
    // At most all sixteen static raw F32 role rasters, then thirteen
    // atlas rasters + current base, region and output. No 12 full f64
    // response/uncertainty image atlas and no whole-shot buffering.
    crate::resource_limits::reserve(
        (pixels as usize)
            .checked_mul(16 * (STATIC_ROLES + 2))
            .ok_or("lens response retained static calibration raster memory overflow")?,
    )?;
    for ((role, _), s) in roles.iter().zip(&inputs) {
        s.verify_originals()
            .map_err(|e| format!("lens response {role}: {e}"))?;
    }
    let mut photos = Vec::new();
    let mut calibration_hashes = BTreeMap::new();
    for i in 0..STATIC_ROLES {
        crate::guard::check();
        let p = inputs[i]
            .insert_checkout(calibration.first_frame)
            .map_err(|e| format!("lens response calibration {}: {e}", roles[i].0))?;
        calibration_hashes.insert(roles[i].0.clone(), hash_frame(&p));
        photos.push(p);
    }
    let cm = kernel::validate_calibration(
        field,
        atlas(&photos, req.saturation_rgb),
        &photos[13].d,
        &photos[14].d,
        &photos[15].d,
        held,
        w,
        h,
        gates,
    )?;
    let mut work = cm.calibration_terms;
    if work > TOTAL_TERMS {
        return Err("lens response aggregate calibration work budget exceeded".into());
    }
    // Heldout actual captures were used only to independently validate;
    // they never participate in synthesis, and their rasters are retired.
    photos.truncate(13);
    let model = atlas(&photos, req.saturation_rgb);
    let calibration_metrics = json!({"calibration_frame":calibration.first_frame,"input_rgba_f32le_sha256":calibration_hashes,
        "max_normalized_response":cm.max_normalized_response,"max_normalized_response_uncertainty":cm.max_normalized_uncertainty,
        "max_actual_heldout_residual":cm.max_heldout_residual,"max_actual_heldout_residual_bound":cm.max_heldout_bound,
        "max_actual_pair_superposition_residual":cm.max_pair_superposition_residual,
        "max_actual_pair_superposition_bound":cm.max_pair_superposition_bound,"max_model_prediction_uncertainty":cm.max_model_prediction_uncertainty,
        "validated_primary_rgb_channels":cm.validated_primary_channels,"exact_zero_recorded_response_channels":cm.exact_zero_response_channels,
        "calibration_terms":cm.calibration_terms,"admitted_pair_aggregate_energy_rgb":aggregate});
    let mut package = OutputSequence::new_straight_preserving_alpha(&req.dest_dir, sp)?;
    let mut rows = Vec::new();
    let mut active = 0usize;
    for (f, mix) in req.frames.iter().zip(mixes) {
        crate::guard::check();
        let b = inputs[BASE]
            .insert_checkout(f.source_frame)
            .map_err(|e| format!("lens response base frame {}: {e}", f.source_frame))?;
        let r = inputs[REGION]
            .insert_checkout(f.source_frame)
            .map_err(|e| format!("lens response region frame {}: {e}", f.source_frame))?;
        let bh = hash_frame(&b);
        let rh = hash_frame(&r);
        let (d, m) = kernel::render(model, mix, &b.d, &r.d, w, h, gates, TOTAL_TERMS - work)
            .map_err(|e| format!("lens response frame {}: {e}", f.source_frame))?;
        work = work
            .checked_add(m.weighted_terms)
            .filter(|v| *v <= TOTAL_TERMS)
            .ok_or("lens response aggregate weighted term budget exceeded")?;
        active = active
            .checked_add(m.active_pixels)
            .ok_or("lens response active pixel count overflow")?;
        drop(b);
        drop(r);
        let frame = Frame { w, h, d };
        let hash = hash_frame(&frame);
        write_picture(
            &package.frame_path(f.source_frame)?,
            &frame,
            sp,
            f.source_frame,
        )?;
        drop(frame);
        package.record_frame(f.source_frame, Some(&hash))?;
        rows.push(json!({"source_frame":f.source_frame,"base_rgba_f32le_sha256":bh,"region_rgba_f32le_sha256":rh,
            "output_rgba_f32le_sha256":hash,"authored_emitters":mix.emitter_count,"active_pixels":m.active_pixels,
            "protected_exact_pixels":m.protected_pixels,"changed_rgb_pixels":m.changed_rgb_pixels,
            "exact_zero_increment_pixels":m.exact_zero_increment_pixels,"max_measured_added_response":m.max_increment,
            "max_model_uncertainty":m.max_model_uncertainty,"max_output_uncertainty":m.max_output_uncertainty,
            "weighted_terms":m.weighted_terms}));
    }
    if active == 0 {
        return Err("lens response sequence contains no active reviewed repair region".into());
    }
    drop(photos);
    let receipt=package.finish_checked(json!({"profile":kernel::PROFILE,"sources":provenance,"static_calibration_spec":calibration,"target_spec":sp,
        "authored":req,"calibration_metrics":calibration_metrics,"frame_metrics":rows,"reviewed_input_bytes":bytes,
        "decoded_role_pixel_samples":visits,"aggregate_weighted_terms":work,
        "model":"Twelve actual single-primary field-corner RGB captures, independently recorded black baseline, nonnegative linear optical increment. Convex bilinear interpolation of actual field response images, positive authored visible emitter RGB strengths. Two separate off-grid mixed-color recordings and separately recorded simultaneous A+B exposure independently verify actual model and actual observed superposition; neither heldout fits the atlas. Retain raw atlas words and aggregate 12 coefficients per shot frame; f64 response, bounded precision/unsaturated calibration domain, additive straight RGB on opaque selected base, exact unchanged alpha and protected exterior.",
        "scope":"Base explicitly excludes the entire declared measured increment. Complete optical emitter increment may include direct core; flare-only increment must already be separately reviewed/isolated by the acquisition workflow. No native guessed direct/glare separation, source visibility, nonlinear optics, unknown calibration extrapolation, recovery of clipped/hidden detail, or guarantee actual lens response at every unobserved field position. Static calibrated model conditional on exact reviewed data; no authenticity claim."}),
        ||{for ((role,_),s) in roles.iter().zip(&inputs){s.verify_originals().map_err(|e|format!("lens response {role}: {e}"))?;}Ok(())})?;
    Ok(
        json!({"published":true,"profile":kernel::PROFILE,"receipt":receipt,"calibration_metrics":calibration_metrics,
        "frame_metrics":rows,"response_scope":req.response_scope,"alpha_mode":"straight","reviewed_input_bytes":bytes,
        "decoded_role_pixel_samples":visits,"aggregate_weighted_terms":work}),
    )
}
pub(super) fn command() -> Command {
    let source = json!({"type":"object","additionalProperties":false,"required":["directory","manifest_sha256"],"properties":{
        "directory":{"type":"string","description":"Absolute distinct reviewed straight FLOAT32 scene-linear EXR original package"},
        "manifest_sha256":{"type":"string","description":"Exact manifest.json full SHA256"}}});
    let pos = json!({"type":"array","minItems":2,"maxItems":2,"items":{"type":"number"}});
    let rgb = |lo: f64, hi: f64| json!({"type":"array","minItems":3,"maxItems":3,"items":{"type":"number","minimum":lo,"maximum":hi}});
    let em = json!({"type":"object","additionalProperties":false,"required":["position","energy_rgb"],"properties":{"position":pos,"energy_rgb":rgb(0.,64.)}});
    let corner = json!({"type":"object","additionalProperties":false,"required":["position","primary_strength_rgb","primary_captures"],"properties":{
        "position":pos,"primary_strength_rgb":rgb(1./256.,64.),"primary_captures":{"type":"array","minItems":3,"maxItems":3,"items":source}}});
    let held = json!({"type":"object","additionalProperties":false,"required":["emitter","capture"],"properties":{"emitter":em,"capture":source}});
    Command{name:"match_verified_lens_emitter_response_sequence",mutates:false,
        description:"Measured static field-dependent additive RGB lens emitter-response matching. Actual dark + four field corners each with three separate primary calibration captures; validate two genuine off-grid mixed-color heldout recordings and separate simultaneous pair prediction and measured superposition. Convex field interpolation of reviewed optical increment only, explicit per-frame visible emitter positions and calibrated amplitudes, no extrapolation or guessed source visibility. Base must exclude complete calibrated response (including direct core if measured); flare-only requires separately reviewed residual acquisition. Strict actual nonnegative unsaturated response/precision, signed HDR straight additive, exact protected RGB/alpha, verified atomic EXR package. No inferred optics, unknown clipped glare or hidden content recovery.",
        schema:obj(vec![("dark",source.clone()),("field_min_xy",pos.clone()),("field_max_xy",pos),("corners",json!({"type":"array","minItems":4,"maxItems":4,"items":corner})),
            ("heldout",json!({"type":"array","minItems":2,"maxItems":2,"items":held})),("simultaneous_pair_capture",source.clone()),("saturation_rgb",rgb(0.,1e6)),
            ("base",source.clone()),("repair_region",source),
            ("response_scope",json!({"type":"string","enum":["complete_measured_emitter_increment","reviewed_flare_only_increment"]})),
            ("base_excludes_calibrated_response",json!({"type":"boolean","description":"Explicit reviewed assertion that base omits entire measured increment; must be true."})),
            ("frames",json!({"type":"array","minItems":1,"maxItems":120,"items":{"type":"object","additionalProperties":false,"required":["source_frame","emitters"],
                "properties":{"source_frame":{"type":"integer","minimum":0,"maximum":999999},"emitters":{"type":"array","minItems":0,"maxItems":8,"items":em}}}})),
            ("dest_dir",s("Absolute absent output directory")),
            ("max_heldout_abs_error",json!({"type":"number","minimum":1e-8,"maximum":0.02})),
            ("max_pair_superposition_abs_error",json!({"type":"number","minimum":1e-8,"maximum":0.02})),
            ("max_residual_relative",json!({"type":"number","minimum":0,"maximum":0.005})),
            ("max_uncertainty_abs",json!({"type":"number","minimum":1e-9,"maximum":0.001})),
            ("max_uncertainty_relative",json!({"type":"number","minimum":0,"maximum":0.001}))],
            &["dark","field_min_xy","field_max_xy","corners","heldout","simultaneous_pair_capture","saturation_rgb","base","repair_region","response_scope",
                "base_excludes_calibrated_response","frames","dest_dir","max_heldout_abs_error","max_pair_superposition_abs_error","max_residual_relative","max_uncertainty_abs","max_uncertainty_relative"]),
        run:|_,a|run(a)}
}
