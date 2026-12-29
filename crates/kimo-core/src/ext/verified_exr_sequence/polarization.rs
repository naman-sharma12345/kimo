//! Calibrated linear-polarization plate turnover with separate reviewed
//! training and held-out analyzer captures. No inferred glare or geometry.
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
#[path = "polarization/kernel.rs"]
mod kernel;
const MAX_PIXELS: u64 = 2_097_152;
const MAX_VISITS: u64 = 160_000_000;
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
    angle_degrees: f64,
    dark_rgb: [f64; 3],
    throughput_rgb: [f64; 3],
    saturation_rgb: [f64; 3],
    capture: Source,
    visibility: Source,
}
impl Capture {
    fn calibration(&self) -> kernel::Calibration {
        kernel::Calibration {
            dark: self.dark_rgb,
            throughput: self.throughput_rgb,
            saturation: self.saturation_rgb,
        }
    }
}
#[derive(Clone, Copy, Deserialize, Serialize)]
#[serde(tag = "mode", rename_all = "snake_case", deny_unknown_fields)]
enum Target {
    RemoveMeasuredLinearComponent { strength: f64 },
    VirtualLinearAnalyzer { angle_degrees: f64 },
}
impl Target {
    fn native(self) -> kernel::Target {
        match self {
            Self::RemoveMeasuredLinearComponent { strength } => kernel::Target::Remove { strength },
            Self::VirtualLinearAnalyzer { angle_degrees } => {
                kernel::Target::Analyzer { angle_degrees }
            }
        }
    }
}
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Request {
    training: [Capture; 4],
    heldout: [Capture; 2],
    base: Source,
    repair_region: Source,
    target: Target,
    dest_dir: PathBuf,
    max_pair_abs_error: f64,
    max_heldout_abs_error: f64,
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
    let mut at = LayerAttributes::named("verified-calibrated-linear-polarization-plate");
    at.white_luminance = Some(sp.reference_white_nits as f32);
    at.adopted_neutral = Some(xy(w));
    at.comments=Some(Text::from("Reviewed calibrated linear polarization plate. Straight FLOAT32 scene-linear RGBA. No guessed glare/diffuse/specular decomposition, circular polarization or hidden detail."));
    let color = [
        "lin_rec709_scene",
        "lin_rec2020_scene",
        "lin_p3d65_scene",
        "lin_ap1_scene",
        "lin_ap0_scene",
    ]
    .get(sp.gamut)
    .ok_or("polarization unsupported working gamut")?;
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
    if a["training"].as_array().is_none_or(|r| r.len() != 4)
        || a["heldout"].as_array().is_none_or(|r| r.len() != 2)
    {
        return Err("polarization requires exactly four calibrated training and two independent heldout analyzer captures".into());
    }
    let req = Request::deserialize(a).map_err(|e| format!("polarization request: {e}"))?;
    let gates = kernel::Gates {
        pair_abs_error: req.max_pair_abs_error,
        heldout_abs_error: req.max_heldout_abs_error,
        residual_relative: req.max_residual_relative,
        uncertainty_abs: req.max_uncertainty_abs,
        uncertainty_relative: req.max_uncertainty_relative,
    };
    gates.validate()?;
    req.target.native().validate()?;
    let captures = req.training.iter().chain(&req.heldout).collect::<Vec<_>>();
    let mut calibrations = Vec::new();
    for (i, c) in captures.iter().enumerate() {
        if c.angle_degrees != kernel::ANGLES[i] {
            return Err("polarization requires exact ordered analyzer angles (training 0,45,90,135; separate heldout 22.5,67.5 degrees)".into());
        }
        let k = c.calibration();
        k.validate()?;
        calibrations.push(k);
    }
    if !req.dest_dir.is_absolute() || req.dest_dir.to_str().is_none_or(|s| s.len() > 4096) {
        return Err("polarization requires bounded absolute UTF8 destination directory".into());
    }
    let mut roles = Vec::new();
    for (i, c) in captures.iter().enumerate() {
        let scope = if i < 4 {
            format!("training_{i}")
        } else {
            format!("heldout_{}", i - 4)
        };
        roles.push((format!("{scope}_capture"), &c.capture));
        roles.push((format!("{scope}_visibility"), &c.visibility));
    }
    roles.extend([
        ("base".to_owned(), &req.base),
        ("repair_region".to_owned(), &req.repair_region),
    ]);
    const BASE: usize = 12;
    const REGION: usize = 13;
    let mut inputs = Vec::new();
    let mut roots = BTreeSet::new();
    let mut provenance = BTreeMap::new();
    let mut bytes = 0u64;
    for (role, src) in &roles {
        if !src.directory.is_absolute() || src.directory.to_str().is_none_or(|s| s.len() > 4096) {
            return Err(format!(
                "polarization {role} requires bounded absolute UTF8 source directory"
            ));
        }
        let s = ReviewedPlateSequence::open_insert(&src.directory, &src.manifest_sha256)
            .map_err(|e| format!("polarization {role}: {e}"))?;
        let p = s.provenance();
        if p["manifest"]["alpha"].as_str() != Some("straight") {
            return Err(format!("polarization {role} requires original straight FLOAT32 RGBA to preserve explicit raw calibrated and exterior words"));
        }
        if !roots.insert(
            p["directory"]
                .as_str()
                .ok_or("polarization canonical role root missing")?
                .to_owned(),
        ) {
            return Err("polarization each capture, independent visibility, base and region role requires distinct actual canonical package directory".into());
        }
        for row in p["manifest"]["frames"]
            .as_array()
            .ok_or("polarization missing manifest frames")?
        {
            bytes = bytes
                .checked_add(
                    row["bytes"]
                        .as_u64()
                        .ok_or("polarization source extent missing")?,
                )
                .filter(|v| *v <= MAX_INPUT_BYTES)
                .ok_or("polarization aggregate reviewed input byte limit exceeded")?;
        }
        provenance.insert(role.clone(), p);
        inputs.push(s);
    }
    let sp = inputs[BASE].spec();
    if inputs.iter().any(|s| !registration(s.spec(), sp)) {
        return Err("polarization all roles require exact same registered raster, frame identities, rational clock, gamut and white reference".into());
    }
    let pixels = u64::from(sp.width) * u64::from(sp.height);
    let visits = pixels
        .checked_mul(sp.frame_count as u64)
        .and_then(|n| n.checked_mul(roles.len() as u64))
        .ok_or("polarization total decoded role-pixel work overflow")?;
    let limits = crate::resource_limits::current();
    if pixels > MAX_PIXELS.min(limits.max_pixels) || visits > MAX_VISITS.min(limits.max_samples) {
        return Err("polarization total decoded role-pixel work budget exceeded".into());
    }
    crate::resource_limits::reserve(
        (pixels as usize)
            .checked_mul(16 * (roles.len() + 2))
            .ok_or("polarization retained role raster memory overflow")?,
    )?;
    for ((role, _), s) in roles.iter().zip(&inputs) {
        s.verify_originals()
            .map_err(|e| format!("polarization {role}: {e}"))?;
    }
    let mut package = OutputSequence::new_straight_preserving_alpha(&req.dest_dir, sp)?;
    let mut rows = Vec::new();
    let mut active_total = 0usize;
    let (w, h) = (sp.width as usize, sp.height as usize);
    for f in sp.first_frame..sp.first_frame + sp.frame_count as i64 {
        crate::guard::check();
        let mut photos = Vec::new();
        let mut hashes = BTreeMap::new();
        for ((role, _), s) in roles.iter().zip(&inputs) {
            let p = s
                .insert_checkout(f)
                .map_err(|e| format!("polarization {role} frame {f}: {e}"))?;
            let hash = hash_frame(&p);
            // Equal picture words can be valid independent evidence
            // (e.g. an unpolarized region with identical calibration).
            // Canonical role identity and reviewed source pins are
            // checked separately; equality is not acquisition identity.
            hashes.insert(role.clone(), hash);
            photos.push(p);
        }
        let caps = std::array::from_fn(|i| kernel::Capture {
            calibration: calibrations[i],
            capture: &photos[2 * i].d,
            visibility: &photos[2 * i + 1].d,
        });
        let (d, m) = kernel::render(
            caps,
            &photos[BASE].d,
            &photos[REGION].d,
            w,
            h,
            gates,
            req.target.native(),
        )
        .map_err(|e| format!("polarization frame {f}: {e}"))?;
        active_total = active_total
            .checked_add(m.active_pixels)
            .ok_or("polarization active pixel count overflow")?;
        drop(photos);
        let frame = Frame { w, h, d };
        let hash = hash_frame(&frame);
        let path = package.frame_path(f)?;
        write_picture(&path, &frame, sp, f)?;
        drop(frame);
        package.record_frame(f, Some(&hash))?;
        rows.push(json!({"source_frame":f,"input_rgba_f32le_sha256":hashes,"output_rgba_f32le_sha256":hash,
            "active_pixels":m.active_pixels,"protected_exact_pixels":m.protected_pixels,
            "exact_all_recorded_dark_channels":m.exact_dark_channels,"measured_rgb_channels":m.measured_channels,
            "max_measured_intensity":m.max_intensity,"max_measured_linear_polarization":m.max_polarization,
            "max_degree_of_linear_polarization":m.max_degree,"min_certified_physical_margin":m.min_physical_margin,
            "max_opposing_pair_residual":m.max_pair_residual,"max_opposing_pair_residual_bound":m.max_pair_residual_bound,
            "max_heldout_residual":m.max_heldout_residual,"max_heldout_residual_bound":m.max_heldout_residual_bound,
            "max_calibrated_observation_uncertainty":m.max_observation_uncertainty,"max_model_uncertainty":m.max_model_uncertainty,
            "max_output_uncertainty":m.max_output_uncertainty}));
    }
    if active_total == 0 {
        return Err("polarization sequence contains no active reviewed pixels".into());
    }
    let receipt=package.finish_checked(json!({"profile":kernel::PROFILE,"sources":provenance,"raster_spec":sp,
        "authored":req,"frame_metrics":rows,"reviewed_input_bytes":bytes,"decoded_role_pixel_samples":visits,
        "model":"Calibrated raw response dark + throughput * 0.5*(I + Q*cos(2*theta) + U*sin(2*theta)); opposing training pair sums and differences determine I,Q,U. Require P=hypot(Q,U)<=I with certified measurement precision margin (all six exactly black observations encode zero); both heldout angles independently tested. Apply I-strength*P or ideal virtual analyzer response, blend by reviewed matte. No estimated orientation at black.",
        "scope":"Conditional ideal linear-analyzer calibration of reviewed registered captures in the declared channel basis; no circular Stokes V, unknown calibration, alignment, guessed diffuse/specular/glare separation, hidden unpolarized/occluded detail, scene reconstruction, display transform or real capture authenticity claim."}),
        ||{for ((role,_),s) in roles.iter().zip(&inputs) {s.verify_originals().map_err(|e|format!("polarization {role}: {e}"))?;}Ok(())})?;
    Ok(
        json!({"published":true,"profile":kernel::PROFILE,"receipt":receipt,"frame_metrics":rows,
        "reviewed_input_bytes":bytes,"decoded_role_pixel_samples":visits,"alpha_mode":"straight"}),
    )
}
pub(super) fn command() -> Command {
    let source = json!({"type":"object","additionalProperties":false,"required":["directory","manifest_sha256"],"properties":{
        "directory":{"type":"string","description":"Absolute distinct reviewed straight FLOAT32 scene-linear EXR original package"},
        "manifest_sha256":{"type":"string","description":"Exact manifest.json full SHA256"}}});
    let rgb = |min: f64, max: f64| json!({"type":"array","minItems":3,"maxItems":3,"items":{"type":"number","minimum":min,"maximum":max}});
    let capture = json!({"type":"object","additionalProperties":false,"required":["angle_degrees","dark_rgb","throughput_rgb","saturation_rgb","capture","visibility"],"properties":{
        "angle_degrees":{"type":"number","enum":[0,45,90,135,22.5,67.5]},
        "dark_rgb":rgb(-64.,64.),"throughput_rgb":rgb(1./256.,64.),"saturation_rgb":rgb(-64.,1e6),
        "capture":source,"visibility":source}});
    let target = json!({"type":"object","oneOf":[
        {"type":"object","additionalProperties":false,"required":["mode","strength"],"properties":{"mode":{"const":"remove_measured_linear_component"},"strength":{"type":"number","minimum":0,"maximum":1}}},
        {"type":"object","additionalProperties":false,"required":["mode","angle_degrees"],"properties":{"mode":{"const":"virtual_linear_analyzer"},"angle_degrees":{"type":"number","minimum":0,"exclusiveMaximum":180}}}
    ],"description":"I-strength*hypot(Q,U) measured linearly polarized contribution removal, or normalized ideal virtual linear analyzer response; no estimated diffuse or glare-free image"});
    Command{name:"separate_verified_polarization_plate_sequence",mutates:false,
        description:"Measure physical linear polarization from reviewed registered calibrated analyzer captures. Four 0/45/90/135-degree training exposures, two separate 22.5/67.5-degree heldouts and independent binary visibility. Require certified physical and precision margin, unsaturated calibrated raw response and strict opposing-pair plus both heldout residuals. Remove measured linear polarization amplitude or synthesize authored ideal analyzer angle, preserving all protected straight FLOAT32 scene-linear RGBA and alpha. No guessed diffuse/specular, circular polarization, hidden imagery or registration. Atomic reviewed-source EXR turnover.",
        schema:obj(vec![("training",json!({"type":"array","minItems":4,"maxItems":4,"items":capture})),
            ("heldout",json!({"type":"array","minItems":2,"maxItems":2,"items":capture})),
            ("base",source.clone()),("repair_region",source),("target",target),("dest_dir",s("Absolute absent output directory")),
            ("max_pair_abs_error",json!({"type":"number","minimum":1e-8,"maximum":0.01})),
            ("max_heldout_abs_error",json!({"type":"number","minimum":1e-8,"maximum":0.01})),
            ("max_residual_relative",json!({"type":"number","minimum":0,"maximum":0.005})),
            ("max_uncertainty_abs",json!({"type":"number","minimum":1e-9,"maximum":0.001})),
            ("max_uncertainty_relative",json!({"type":"number","minimum":0,"maximum":0.001}))],
            &["training","heldout","base","repair_region","target","dest_dir","max_pair_abs_error","max_heldout_abs_error","max_residual_relative","max_uncertainty_abs","max_uncertainty_relative"]),
        run:|_,a|run(a)}
}
