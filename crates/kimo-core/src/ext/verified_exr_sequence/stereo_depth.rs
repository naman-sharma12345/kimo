//! Reviewed calibrated rectified stereo integer disparity with explicit
//! unknowns, raw non-color numerical utility and verified known-band
//! matte in one atomic parent package. No inferred missing depth.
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
#[path = "stereo_depth/kernel.rs"]
mod kernel;
#[path = "stereo_depth/physical.rs"]
pub(super) mod physical;
#[path = "stereo_depth/raw_package.rs"]
mod raw;
const TOTAL_WORK: usize = 640_000_000;
const MAX_VISITS: u64 = 160_000_000;
const MAX_OUTPUT_TEXELS: u64 = 32_000_000;
const MAX_INPUT_BYTES: u64 = 8 << 30;
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Source {
    directory: PathBuf,
    manifest_sha256: String,
}
#[derive(Clone, Copy, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum Rectification {
    ParallelCommonFocalEqualPrincipalPointHorizontal,
}
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Request {
    left: Source,
    right: Source,
    left_validity: Source,
    right_validity: Source,
    dest_dir: PathBuf,
    rectification_profile: Rectification,
    rate_num: i64,
    rate_den: i64,
    common_focal_px: f64,
    baseline_meters: f64,
    disparity_min_px: usize,
    disparity_max_px: usize,
    window_radius: usize,
    max_mean_abs_error: f64,
    min_horizontal_texture: f64,
    min_center_horizontal_texture: f64,
    min_uniqueness_margin: f64,
    uniqueness_ratio: f64,
    min_valid_fraction: f64,
    band_near_m: f64,
    band_far_m: f64,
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
    let mut at = LayerAttributes::named("verified-known-stereo-depth-band-matte");
    at.white_luminance = Some(sp.reference_white_nits as f32);
    at.adopted_neutral = Some(xy(w));
    at.comments = Some(Text::from(
        "Verified known-valid rectified stereo integer disparity depth-band matte. Straight FLOAT32 RGBA: neutral RGB conditional band, A measured validity, unknown transparent. No complete geometry/depth claim.",
    ));
    let color = [
        "lin_rec709_scene",
        "lin_rec2020_scene",
        "lin_p3d65_scene",
        "lin_ap1_scene",
        "lin_ap0_scene",
    ]
    .get(sp.gamut)
    .ok_or("stereo matte unsupported working gamut")?;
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
    let req = Request::deserialize(a).map_err(|e| format!("stereo request: {e}"))?;
    if req.rate_num <= 0 || req.rate_den <= 0 {
        return Err("stereo exact reviewed positive rational source clock required".into());
    }
    let p = kernel::Params {
        focal_px: req.common_focal_px,
        baseline_m: req.baseline_meters,
        disparity_min: req.disparity_min_px,
        disparity_max: req.disparity_max_px,
        radius: req.window_radius,
        max_mean_abs_error: req.max_mean_abs_error,
        min_horizontal_texture: req.min_horizontal_texture,
        min_center_horizontal_texture: req.min_center_horizontal_texture,
        min_uniqueness_margin: req.min_uniqueness_margin,
        uniqueness_ratio: req.uniqueness_ratio,
        min_valid_fraction: req.min_valid_fraction,
        band_near_m: req.band_near_m,
        band_far_m: req.band_far_m,
    };
    let roles = [
        ("left", &req.left),
        ("right", &req.right),
        ("left_validity", &req.left_validity),
        ("right_validity", &req.right_validity),
    ];
    let mut inputs = Vec::new();
    let mut roots = BTreeSet::new();
    let mut physical_registry = physical::Registry::new();
    let mut physical_pins: Vec<Vec<physical::Pin>> = Vec::new();
    let mut provenance = BTreeMap::new();
    let mut bytes = 0u64;
    for (role, src) in roles {
        if !src.directory.is_absolute() || src.directory.to_str().is_none_or(|s| s.len() > 4096) {
            return Err(format!(
                "stereo {role} requires bounded absolute UTF8 reviewed original directory"
            ));
        }
        let s = ReviewedPlateSequence::open_insert(&src.directory, &src.manifest_sha256)
            .map_err(|e| format!("stereo {role}: {e}"))?;
        let v = s.provenance();
        if v["manifest"]["alpha"].as_str() != Some("straight") {
            return Err(format!(
                "stereo {role} must be original reviewed straight FLOAT32 scene-linear RGBA"
            ));
        }
        if !roots.insert(
            v["directory"]
                .as_str()
                .ok_or("stereo canonical original role root missing")?
                .to_owned(),
        ) {
            return Err("stereo left/right pictures and independent per-view validity require distinct actual canonical source directories".into());
        }
        let root = PathBuf::from(
            v["directory"]
                .as_str()
                .ok_or("stereo canonical original role root missing")?,
        );
        let mut role_pins = vec![
            physical_registry
                .pin(root.join("manifest.json"))
                .map_err(|e| format!("stereo {role}: {e}"))?,
        ];
        for r in v["manifest"]["frames"]
            .as_array()
            .ok_or("stereo missing reviewed manifest frames")?
        {
            let file = r["file"]
                .as_str()
                .ok_or("stereo missing original role filename")?;
            role_pins.push(
                physical_registry
                    .pin(root.join(file))
                    .map_err(|e| format!("stereo {role}: {e}"))?,
            );
            bytes = bytes
                .checked_add(
                    r["bytes"]
                        .as_u64()
                        .ok_or("stereo missing original byte extent")?,
                )
                .filter(|n| *n <= MAX_INPUT_BYTES)
                .ok_or("stereo aggregate reviewed original byte limit exceeded")?;
        }
        provenance.insert(role, v);
        physical_pins.push(role_pins);
        inputs.push(s);
    }
    let sp = inputs[0].spec();
    if inputs.iter().any(|s| !registration(s.spec(), sp))
        || (req.rate_num, req.rate_den) != (sp.rate_num, sp.rate_den)
    {
        return Err("stereo requires exact synchronized left/right and validity raster, rational clock, frame identities/count, gamut and white reference".into());
    }
    let (w, h) = (sp.width as usize, sp.height as usize);
    p.validate(w, h)?;
    let pixels = (w * h) as u64;
    let out_texels = pixels
        .checked_mul(sp.frame_count as u64)
        .ok_or("stereo output texel-frame extent overflow")?;
    let visits = out_texels
        .checked_mul(6)
        .ok_or("stereo registered source and raw/matte role extent overflow")?;
    let limits = crate::resource_limits::current();
    if pixels > limits.max_pixels
        || out_texels > MAX_OUTPUT_TEXELS
        || visits > MAX_VISITS.min(limits.max_samples)
    {
        return Err("stereo source/raw/matte decoded role-pixel budget exceeded".into());
    }
    let work_per = (pixels as usize)
        .checked_mul(p.disparity_max - p.disparity_min + 5)
        .ok_or("stereo candidate work extent overflow")?;
    let total_work = work_per
        .checked_mul(sp.frame_count)
        .filter(|v| *v <= TOTAL_WORK)
        .ok_or("stereo aggregate streamed candidate work budget exceeded")?;
    if work_per > kernel::MAX_WORK {
        return Err("stereo bounded per-frame streamed candidate work budget exceeded".into());
    }
    crate::resource_limits::reserve(
        (pixels as usize)
            .checked_mul(16 * 5 + 24)
            .ok_or("stereo retained current source/raw/matte rasters overflow")?,
    )?;
    for (i, ((role, _), s)) in roles.iter().zip(&inputs).enumerate() {
        for p in &physical_pins[i] {
            p.check().map_err(|e| format!("stereo {role}: {e}"))?;
        }
        s.verify_originals_with_handles(&|j, f| {
            physical_pins[i]
                .get(j)
                .ok_or("stereo missing original physical pin")?
                .check_handle(f)
        })
        .map_err(|e| format!("stereo {role}: {e}"))?;
        for p in &physical_pins[i] {
            p.check().map_err(|e| format!("stereo {role}: {e}"))?;
        }
    }
    let stage = raw::Stage::new(&req.dest_dir)?;
    // Entire child utility matte remains private until the parent
    // raw+matte transaction publishes. It is ordinary verified
    // straight picture data with explicit measured validity as alpha.
    let mut matte =
        OutputSequence::new_straight_preserving_alpha(&stage.path().join("band_matte"), sp)?;
    let mut raw_records = Vec::new();
    let mut rows = Vec::new();
    let mut work = 0usize;
    for f in sp.first_frame..sp.first_frame + sp.frame_count as i64 {
        crate::guard::check();
        let mut photos = Vec::new();
        let mut hashes = BTreeMap::new();
        for (i, ((role, _), s)) in roles.iter().zip(&inputs).enumerate() {
            let pin = physical_pins[i]
                .get((f - sp.first_frame) as usize + 1)
                .ok_or("stereo missing registered original physical frame pin")?;
            pin.check()
                .map_err(|e| format!("stereo {role} frame {f}: {e}"))?;
            let frame = s
                .insert_checkout_with_handle(f, &|handle| pin.check_handle(handle))
                .map_err(|e| format!("stereo {role} frame {f}: {e}"))?;
            pin.check()
                .map_err(|e| format!("stereo {role} frame {f}: {e}"))?;
            hashes.insert(*role, hash_frame(&frame));
            photos.push(frame);
        }
        let r = kernel::measure(
            kernel::View {
                rgba: &photos[0].d,
                validity: &photos[2].d,
            },
            kernel::View {
                rgba: &photos[1].d,
                validity: &photos[3].d,
            },
            w,
            h,
            p,
            TOTAL_WORK - work,
        )
        .map_err(|e| format!("stereo frame {f}: {e}"))?;
        drop(photos);
        work = work
            .checked_add(r.metrics.candidate_pixel_work)
            .filter(|v| *v <= TOTAL_WORK)
            .ok_or("stereo aggregate candidate work accounting exceeded")?;
        let record = raw::record(&stage, &r.data, w, h, f, (sp.rate_num, sp.rate_den))?;
        let mut d = Vec::new();
        d.try_reserve_exact(w * h * 4).map_err(|e| e.to_string())?;
        for (i, q) in r.data.iter().enumerate() {
            if i % 65536 == 0 {
                crate::guard::check();
            }
            d.extend([q[5], q[5], q[5], q[2]]);
        }
        let frame = Frame { w, h, d };
        let hash = hash_frame(&frame);
        write_picture(&matte.frame_path(f)?, &frame, sp, f)?;
        drop(frame);
        let mr = matte.record_frame(f, Some(&hash))?;
        let m = r.metrics;
        rows.push(json!({"source_frame":f,"input_rgba_f32le_sha256":hashes,"raw_interleaved_f32le_sha256":record.interleaved_raw_f32le_sha256,
            "band_matte_straight_rgba_f32le_sha256":mr.straight_rgba_f32le_sha256,"candidate_pixel_work":m.candidate_pixel_work,
            "valid_pixels":m.valid_pixels,"unknown_pixels":m.unknown_pixels,"unknown_candidate_support":m.unknown_candidate_support,
            "unknown_texture":m.unknown_texture,"unknown_center_texture":m.unknown_center_texture,"unknown_residual":m.unknown_residual,"unknown_uniqueness":m.unknown_uniqueness,
            "unknown_reciprocal":m.unknown_reciprocal,"right_qualified_pixels":m.right_qualified_pixels,
            "selected_band_pixels":m.selected_band_pixels,"min_accepted_disparity_px":m.min_accepted_disparity,
            "max_accepted_disparity_px":m.max_accepted_disparity,"max_accepted_mean_rgb_sad":m.max_accepted_cost,
            "min_certified_uniqueness_margin":m.min_certified_margin,"min_certified_horizontal_texture":m.min_certified_texture,"min_certified_center_horizontal_texture":m.min_certified_center_texture,
            "max_integral_cost_uncertainty":m.max_integral_cost_uncertainty,"valid_fraction":m.valid_fraction}));
        raw_records.push(record);
    }
    if work != total_work {
        return Err(
            "stereo predicted/actual bounded candidate work accounting disagreement".into(),
        );
    }
    let matte_receipt=matte.finish(json!({"profile":"known_valid_rectified_stereo_depth_band_matte_v1",
        "meaning":"RGB conditional accepted integer-depth band, A actual reciprocal validity; unknown 0/transparent, valid outside band opaque black, valid inside band opaque white. Not original beauty or complete camera depth.",
        "source_clock":{"num":sp.rate_num,"den":sp.rate_den},"raw_profile":kernel::PROFILE,"frame_metrics":rows}))?;
    let matte_desc = json!({"directory":"band_matte","manifest_sha256":matte_receipt.manifest_sha256,
        "provenance_sha256":matte_receipt.provenance_sha256,"frames":matte_receipt.frames});
    let manifest = json!({"schema":"kimo.verified_rectified_stereo_utility.1","profile":kernel::PROFILE,"index_camera":"left",
        "width":sp.width,"height":sp.height,"first_frame":sp.first_frame,"rate":{"num":sp.rate_num,"den":sp.rate_den},
        "storage":"float32","domain":"raw_non_color_utility","channels":kernel::CHANNELS,
        "interleaved_f32le_hash_order":kernel::CHANNELS,"unknown_payload":"all six exact +0 words; VALID=0 is UNKNOWN, not physical depth zero",
        "depth_units":"camera-axis meters from accepted discrete patch hypothesis f*baseline/d, not measured subpixel or scene-geometry guarantee",
        "band_classification":"MATTE compares unrounded binary64 f*baseline/d to inclusive reviewed endpoints before separately storing rounded FLOAT32 Z; rounded Z at an endpoint does not imply membership.",
        "scope":"Photometric integer correspondence, not geometry certification. Even exact reciprocal unique patches may have false matches at discontinuities or repeated texture. Review source validity around mixed-surface/occlusion boundaries.",
        "frames":raw_records,"band_matte":matte_desc});
    let provenance_doc = json!({"profile":kernel::PROFILE,"sources":provenance,"authored":req,"raster_spec":sp,
        "frame_metrics":rows,"reviewed_input_bytes":bytes,"decoded_role_pixel_samples":visits,"aggregate_candidate_pixel_work":work,
        "method":"Reviewed synchronized pre-rectified parallel common focal/equal principal point horizontal stereo. Positive integer disparity d matches left x to right x-d. Stream one per-disparity aligned nonnegative RGB SAD+validity integral, separately choose and certify best against lower bound of all other candidates at left/right centers, complete actual candidate support, patch horizontal texture and independently gated both immediate center-to-neighbor horizontal contrasts in both views, residual/unique margin+ratio with conservative numerical envelope, exact reciprocal d. No arbitrary subpixel or false full depth. Derive binary64 Z=f*baseline/d and classify the inclusive depth band before separately rounding Z to FLOAT32; only when accepted.",
        "physical_source_identity":"Distinct actual native original manifest/frame files across all roles; physical IDs checked at admission, checkout and final source gates. Equal bytes from separately supplied physical files are allowed. Unix device/inode; Windows full native 128-bit FILE_ID_INFO, fail closed if unavailable. Actual consumed original handles checked against retained physical IDs before and after hash streaming.",
        "scope":"Rectification/calibration are explicit reviewed assumptions, not inferred or authenticated; matching evidence conditional on actual bounded opaque RGB data, not real scene geometry guarantee; mixed-surface patches can support wrong correspondence even with reciprocity and unique costs. Review per-view discontinuity/occlusion support. Center texture prevents a flat center borrowing adjacent edge detail but does not prove geometry. No occlusion recovery, optical flow, disocclusion/hole filling, unknown depth as zero, confidence probability or complete beauty Z AOV."});
    let manifest_hash = raw::write_json(&stage, "manifest.json", &manifest)?;
    let provenance_hash = raw::write_json(&stage, "provenance.json", &provenance_doc)?;
    let raw_dest = stage.destination().to_owned();
    let matte_final = raw_dest.join("band_matte");
    // Reopen the exact reviewed child manifest and registration before the
    // last live-source and full staged-output identity gates. The child
    // remains private, and its exact manifest/provenance/frame digests
    // are subsequently verified against the actual producer receipt.
    let child = ReviewedPlateSequence::open_insert(
        &matte_receipt.directory,
        &matte_receipt.manifest_sha256,
    )?;
    if !registration(child.spec(), sp) {
        return Err("stereo staged verified band matte registration changed".into());
    }
    drop(child);
    let parent_synced = stage.finish(
        &raw_records,
        &manifest_hash,
        &provenance_hash,
        &matte_receipt,
        || {
            for (i, ((role, _), s)) in roles.iter().zip(&inputs).enumerate() {
                for p in &physical_pins[i] {
                    p.check().map_err(|e| format!("stereo {role}: {e}"))?;
                }
                s.verify_originals_with_handles(&|j, f| {
                    physical_pins[i]
                        .get(j)
                        .ok_or("stereo missing original physical pin")?
                        .check_handle(f)
                })
                .map_err(|e| format!("stereo {role}: {e}"))?;
                for p in &physical_pins[i] {
                    p.check().map_err(|e| format!("stereo {role}: {e}"))?;
                }
            }
            // Recheck the identities of earlier roles after all live hashes.
            for pins in &physical_pins {
                for p in pins {
                    p.check()?;
                }
            }
            Ok(())
        },
    )?;
    Ok(
        json!({"published":true,"profile":kernel::PROFILE,"directory":raw_dest,"manifest_sha256":manifest_hash,"provenance_sha256":provenance_hash,
        "raw_channels":kernel::CHANNELS,"band_matte":{"directory":matte_final,"manifest_sha256":matte_receipt.manifest_sha256,
            "provenance_sha256":matte_receipt.provenance_sha256,"frame_count":sp.frame_count},
        "frame_metrics":rows,"raw_frames":raw_records,"reviewed_input_bytes":bytes,"decoded_role_pixel_samples":visits,
        "aggregate_candidate_pixel_work":work,"parent_directory_synced":parent_synced}),
    )
}
pub(super) fn command() -> Command {
    let source = json!({"type":"object","additionalProperties":false,"required":["directory","manifest_sha256"],"properties":{
        "directory":{"type":"string","description":"Absolute distinct reviewed straight FLOAT32 scene-linear EXR original package"},
        "manifest_sha256":{"type":"string","description":"Exact manifest.json full SHA256"}}});
    Command {
        name: "measure_verified_rectified_stereo_depth_sequence",
        mutates: false,
        description: "Measure calibrated integer stereo depth from reviewed rectified parallel-camera plates with independent validity. Requires synchronized common-focal equal-principal-point horizontal left and right pictures. Bounded streamed actual RGB patch SAD, complete candidate support, patch horizontal and both immediate center-neighbor texture, conservative best/other uniqueness/ratio and actual exact reciprocal integer disparity. Unknown remains explicitly invalid without inferred depth/hole fill. Publish raw non-color Z/D/VALID/COST/MARGIN/MATTE EXRs and ordinary verified known-valid band matte atomically, explicit positive calibrated focal px/baseline meters; discrete hypothesis only, not a complete beauty Z or guessed rectification.",
        schema: obj(
            vec![
                ("left", source.clone()),
                ("right", source.clone()),
                ("left_validity", source.clone()),
                ("right_validity", source),
                (
                    "dest_dir",
                    s("Absolute absent combined raw utility and known depth-band matte directory"),
                ),
                (
                    "rectification_profile",
                    json!({"type":"string","enum":["parallel_common_focal_equal_principal_point_horizontal"]}),
                ),
                ("rate_num", json!({"type":"integer","minimum":1})),
                ("rate_den", json!({"type":"integer","minimum":1})),
                (
                    "common_focal_px",
                    json!({"type":"number","minimum":1,"maximum":100000}),
                ),
                (
                    "baseline_meters",
                    json!({"type":"number","minimum":1e-5,"maximum":1000}),
                ),
                (
                    "disparity_min_px",
                    json!({"type":"integer","minimum":1,"maximum":128}),
                ),
                (
                    "disparity_max_px",
                    json!({"type":"integer","minimum":1,"maximum":128}),
                ),
                (
                    "window_radius",
                    json!({"type":"integer","minimum":1,"maximum":5}),
                ),
                (
                    "max_mean_abs_error",
                    json!({"type":"number","minimum":1e-6,"maximum":0.05}),
                ),
                (
                    "min_horizontal_texture",
                    json!({"type":"number","minimum":1e-5,"maximum":1}),
                ),
                (
                    "min_center_horizontal_texture",
                    json!({"type":"number","minimum":1e-5,"maximum":1,"description":"Minimum of both immediate center-to-neighbor mean absolute RGB horizontal differences; independently required in each view."}),
                ),
                (
                    "min_uniqueness_margin",
                    json!({"type":"number","minimum":1e-6,"maximum":0.1}),
                ),
                (
                    "uniqueness_ratio",
                    json!({"type":"number","minimum":0.05,"maximum":0.9}),
                ),
                (
                    "min_valid_fraction",
                    json!({"type":"number","minimum":0,"maximum":1}),
                ),
                (
                    "band_near_m",
                    json!({"type":"number","minimum":0,"maximum":1e8}),
                ),
                (
                    "band_far_m",
                    json!({"type":"number","minimum":0,"maximum":1e8}),
                ),
            ],
            &[
                "left",
                "right",
                "left_validity",
                "right_validity",
                "dest_dir",
                "rectification_profile",
                "rate_num",
                "rate_den",
                "common_focal_px",
                "baseline_meters",
                "disparity_min_px",
                "disparity_max_px",
                "window_radius",
                "max_mean_abs_error",
                "min_horizontal_texture",
                "min_center_horizontal_texture",
                "min_uniqueness_margin",
                "uniqueness_ratio",
                "min_valid_fraction",
                "band_near_m",
                "band_far_m",
            ],
        ),
        run: |_, a| run(a),
    }
}
