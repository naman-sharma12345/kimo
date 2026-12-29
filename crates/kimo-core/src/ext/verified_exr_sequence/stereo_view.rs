//! Reviewed rectified stereo intermediate-camera synthesis with exact
//! rational source-cell/plane visibility and free-space evidence.
//! Distinct raw coverage utility and ordinary verified view transaction.
use super::{
    hash_frame,
    input_plate::ReviewedPlateSequence,
    output_package::{OutputSequence, SequencePackageSpec},
    stereo_depth::physical,
};
use crate::{effects::Frame, ext::kit::*};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};
#[path = "stereo_view/kernel.rs"]
mod kernel;
#[path = "stereo_view/raw_package.rs"]
mod raw;
const TOTAL_WORK: usize = 640_000_000;
const MAX_VISITS: u64 = 160_000_000;
const MAX_OUTPUT_TEXELS: u64 = 32_000_000;
const MAX_INPUT_BYTES: u64 = 8 << 30;
const MAX_OUTPUT_BYTES: u64 = 4 << 30;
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
#[derive(Clone, Copy, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum SurfaceModel {
    ReviewedOpaqueFrontParallelPiecewiseConstantCameraCells,
}
#[derive(Clone, Copy, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum RadianceModel {
    ReviewedViewIndependentSceneLinearRadiance,
}
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Request {
    left: Source,
    right: Source,
    left_labels: Source,
    right_labels: Source,
    dest_dir: PathBuf,
    rectification_profile: Rectification,
    surface_model: SurfaceModel,
    radiance_model: RadianceModel,
    rate_num: i64,
    rate_den: i64,
    common_focal_px: f64,
    baseline_meters: f64,
    disparities_near_to_far: Vec<u16>,
    target_num: u32,
    target_den: u32,
    max_pair_rgb_disagreement: f64,
    min_known_fraction: f64,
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
    let mut at = LayerAttributes::named("verified-stereo-intermediate-camera-observed-view");
    at.white_luminance = Some(sp.reference_white_nits as f32);
    at.adopted_neutral = Some(xy(w));
    at.comments = Some(Text::from(
        "Reviewed conditional intermediate-camera reprojection of actual visible plane radiance. Straight FLOAT32 RGBA, A actual observed surface coverage; unknown and reviewed empty are transparent with independent non-color coverage utility. No guessed occluded detail or full geometry claim.",
    ));
    let color = [
        "lin_rec709_scene",
        "lin_rec2020_scene",
        "lin_p3d65_scene",
        "lin_ap1_scene",
        "lin_ap0_scene",
    ]
    .get(sp.gamut)
    .ok_or("stereo view unsupported working gamut")?;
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

fn verify_original_roles(
    inputs: &[ReviewedPlateSequence],
    pins: &[Vec<physical::Pin>],
    roles: &[(&str, &Source)],
) -> Result<(), String> {
    for (i, ((name, _), s)) in roles.iter().zip(inputs).enumerate() {
        for p in &pins[i] {
            p.check().map_err(|e| format!("stereo view {name}: {e}"))?;
        }
        s.verify_originals_with_handles(&|j, f| {
            pins[i]
                .get(j)
                .ok_or("stereo view missing original physical pin")?
                .check_handle(f)
        })
        .map_err(|e| format!("stereo view {name}: {e}"))?;
        for p in &pins[i] {
            p.check().map_err(|e| format!("stereo view {name}: {e}"))?;
        }
    }
    for list in pins {
        for p in list {
            p.check()?;
        }
    }
    Ok(())
}
fn run(a: &Value) -> Result<Value, String> {
    let req = Request::deserialize(a).map_err(|e| format!("stereo view request: {e}"))?;
    if req.rate_num <= 0 || req.rate_den <= 0 {
        return Err("stereo view exact reviewed positive rational clock required".into());
    }
    let p = kernel::Params {
        disparities: req.disparities_near_to_far.clone(),
        target_num: req.target_num,
        target_den: req.target_den,
        focal_px: req.common_focal_px,
        baseline_m: req.baseline_meters,
        max_pair_rgb_disagreement: req.max_pair_rgb_disagreement,
        min_known_fraction: req.min_known_fraction,
    };
    let roles = [
        ("left", &req.left),
        ("right", &req.right),
        ("left_labels", &req.left_labels),
        ("right_labels", &req.right_labels),
    ];
    let mut roots = BTreeSet::new();
    let mut physical_registry = physical::Registry::new();
    let mut pins: Vec<Vec<physical::Pin>> = Vec::new();
    let mut inputs = Vec::new();
    let mut provenance = BTreeMap::new();
    let mut bytes = 0u64;
    for (role, src) in roles {
        if !src.directory.is_absolute() || src.directory.to_str().is_none_or(|s| s.len() > 4096) {
            return Err(format!(
                "stereo view {role} requires explicit bounded absolute original source directory"
            ));
        }
        let s = ReviewedPlateSequence::open_insert(&src.directory, &src.manifest_sha256)
            .map_err(|e| format!("stereo view {role}: {e}"))?;
        let v = s.provenance();
        if v["manifest"]["alpha"].as_str() != Some("straight") {
            return Err(format!(
                "stereo view {role} must be reviewed straight FLOAT32 scene-linear RGBA original"
            ));
        }
        let root = v["directory"]
            .as_str()
            .ok_or("stereo view canonical original root missing")?;
        if !roots.insert(root.to_owned()) {
            return Err("stereo view requires distinct actual canonical role directories; original view/labels cannot alias".into());
        }
        let root = PathBuf::from(root);
        let mut role_pins = vec![
            physical_registry
                .pin(root.join("manifest.json"))
                .map_err(|e| format!("stereo view {role}: {e}"))?,
        ];
        for r in v["manifest"]["frames"]
            .as_array()
            .ok_or("stereo view missing reviewed original frame rows")?
        {
            role_pins.push(
                physical_registry
                    .pin(
                        root.join(
                            r["file"]
                                .as_str()
                                .ok_or("stereo view missing canonical original filename")?,
                        ),
                    )
                    .map_err(|e| format!("stereo view {role}: {e}"))?,
            );
            bytes = bytes
                .checked_add(
                    r["bytes"]
                        .as_u64()
                        .ok_or("stereo view missing original byte count")?,
                )
                .filter(|&n| n <= MAX_INPUT_BYTES)
                .ok_or("stereo view aggregate reviewed original bytes exceed bound")?;
        }
        pins.push(role_pins);
        provenance.insert(role, v);
        inputs.push(s);
    }
    let sp = inputs[0].spec();
    if inputs.iter().any(|s| !registration(sp, s.spec()))
        || (req.rate_num, req.rate_den) != (sp.rate_num, sp.rate_den)
    {
        return Err("stereo view exact synchronized pictures/labels raster, rational rate, frame identities/count, gamut and white reference required".into());
    }
    let (w, h) = (sp.width as usize, sp.height as usize);
    let work_per = p.work_per_frame(w, h)?;
    let total_work = work_per
        .checked_mul(sp.frame_count)
        .filter(|n| *n <= TOTAL_WORK)
        .ok_or("stereo view aggregate rational plane test budget exceeded")?;
    let names = p.channels();
    let pixels = (w * h) as u64;
    let frames = pixels
        .checked_mul(sp.frame_count as u64)
        .ok_or("stereo view output extent overflow")?;
    let visits = frames
        .checked_mul(5 + names.len() as u64)
        .ok_or("stereo view source/view/raw role extent overflow")?;
    let raw_output_bytes = frames
        .checked_mul(4 * (names.len() as u64 + 4))
        .ok_or("stereo view decoded output bytes overflow")?;
    let limits = crate::resource_limits::current();
    if pixels > limits.max_pixels
        || frames > MAX_OUTPUT_TEXELS
        || visits > MAX_VISITS.min(limits.max_samples)
        || raw_output_bytes > MAX_OUTPUT_BYTES
    {
        return Err(
            "stereo view bounded decoded source/view/raw plane work or output bytes exceeded"
                .into(),
        );
    }
    // Actual retained four F32 source rasters, two U16 label rasters,
    // straight RGBA view, declared coverage planes and codec scratch.
    let memory = (pixels as usize)
        .checked_mul(4 * 16 + 4 + 16 + 4 * names.len() + 16)
        .ok_or("stereo view retained current raster/codec extent overflow")?;
    crate::resource_limits::reserve(memory)?;
    verify_original_roles(&inputs, &pins, &roles)?;
    let stage = raw::Stage::new(&req.dest_dir)?;
    let mut view = OutputSequence::new_straight_preserving_alpha(&stage.path().join("view"), sp)?;
    let mut raw_records = Vec::new();
    let mut rows = Vec::new();
    let mut work = 0usize;
    let mut output_bytes = 0u64;
    for frame in sp.first_frame..sp.first_frame + sp.frame_count as i64 {
        crate::guard::check();
        let mut photos = Vec::new();
        let mut hashes = BTreeMap::new();
        for (i, ((role, _), s)) in roles.iter().zip(&inputs).enumerate() {
            let pin = pins[i]
                .get((frame - sp.first_frame) as usize + 1)
                .ok_or("stereo view missing actual registered physical original frame pin")?;
            pin.check()
                .map_err(|e| format!("stereo view {role} frame {frame}: {e}"))?;
            let f = s
                .insert_checkout_with_handle(frame, &|handle| pin.check_handle(handle))
                .map_err(|e| format!("stereo view {role} frame {frame}: {e}"))?;
            pin.check()
                .map_err(|e| format!("stereo view {role} frame {frame}: {e}"))?;
            hashes.insert(*role, hash_frame(&f));
            photos.push(f);
        }
        let r = kernel::synthesize(
            kernel::View {
                rgba: &photos[0].d,
                labels: &photos[2].d,
            },
            kernel::View {
                rgba: &photos[1].d,
                labels: &photos[3].d,
            },
            w,
            h,
            &p,
            TOTAL_WORK - work,
        )
        .map_err(|e| format!("stereo view frame {frame}: {e}"))?;
        drop(photos);
        let kernel::ResultFrame {
            straight,
            raw: coverage,
            metrics: m,
        } = r;
        work = work
            .checked_add(m.plane_tests)
            .filter(|n| *n <= TOTAL_WORK)
            .ok_or("stereo view exact aggregate work accounting exceeded")?;
        let f = Frame { w, h, d: straight };
        let hash = hash_frame(&f);
        write_picture(&view.frame_path(frame)?, &f, sp, frame)?;
        drop(f);
        let picture = view.record_frame(frame, Some(&hash))?;
        let raw_record = raw::record(
            &stage,
            coverage,
            &names,
            w,
            h,
            frame,
            (sp.rate_num, sp.rate_den),
        )?;
        output_bytes = output_bytes
            .checked_add(raw_record.bytes)
            .and_then(|n| n.checked_add(picture.bytes))
            .filter(|n| *n <= MAX_OUTPUT_BYTES)
            .ok_or("stereo view actual aggregate encoded output exceeds 4GiB")?;
        rows.push(json!({"source_frame":frame,"input_rgba_f32le_sha256":hashes,
            "view_straight_rgba_f32le_sha256":picture.straight_rgba_f32le_sha256,
            "raw_interleaved_f32le_sha256":raw_record.interleaved_raw_f32le_sha256,
            "plane_tests":m.plane_tests,"target_intervals":m.target_intervals,
            "coverage_denominator":p.target_den,"total_coverage_units":m.total_units,
            "surface_coverage_units":m.surface_units,"known_empty_units":m.empty_units,"unknown_units":m.unknown_units,
            "single_left_surface_units":m.single_left_surface_units,"single_right_surface_units":m.single_right_surface_units,
            "dual_visible_surface_units":m.dual_surface_units,"plane_surface_units":m.plane_units[..p.disparities.len()],
            "fully_known_pixels":m.fully_known_pixels,"fully_unknown_pixels":m.fully_unknown_pixels,
            "exact_constant_straight_pixels":m.exact_constant_straight_pixels,
            "max_observed_dual_visible_rgb_disagreement":m.max_actual_pair_rgb_disagreement,"known_fraction":m.known_fraction}));
        raw_records.push(raw_record);
    }
    if work != total_work {
        return Err("stereo view predicted/actual rational plane work accounting differs".into());
    }
    let view_receipt=view.finish(json!({"profile":kernel::PROFILE,"meaning":"Straight displayed supported actual source radiance; A exact rational observed surface coverage rounded F32. Reviewed empty and unobserved unknown both transparent; distinguish using raw sibling utility. No invented occluded view ray.",
        "source_clock":{"num":sp.rate_num,"den":sp.rate_den},"frame_metrics":rows}))?;
    let view_desc = json!({"directory":"view","manifest_sha256":view_receipt.manifest_sha256,"provenance_sha256":view_receipt.provenance_sha256,"frames":view_receipt.frames});
    let planes=p.disparities.iter().map(|d|json!({"disparity_px":d,"conditional_camera_axis_depth_meters":p.focal_px*p.baseline_m/f64::from(*d),"coverage_channel":format!("COV_D{d:03}")})).collect::<Vec<_>>();
    let target = json!({"num":p.target_num,"den":p.target_den,"meaning":"strict interior physical lateral fraction from reviewed left camera to right; parallel unchanged focal/principal point"});
    let manifest = json!({"schema":"kimo.verified_rectified_stereo_intermediate_view.1","profile":kernel::PROFILE,"index_camera":"intermediate",
        "width":sp.width,"height":sp.height,"first_frame":sp.first_frame,"rate":{"num":sp.rate_num,"den":sp.rate_den},
        "target_camera_fraction":target,"planes":planes,"storage":"float32","domain":"raw_non_color_coverage_utility","channels":names,
        "interleaved_f32le_hash_order":names,"coverage_denominator":p.target_den,"coverage_meaning":"KNOWN=EMPTY+SURFACE; KNOWN+UNKNOWN=1; each COV_Dxxx is that observed visible surface portion, sum=SURFACE. No scalar depth from mixed surface pixel. Transparent child alpha=SURFACE; UNKNOWN is not EMPTY.",
        "frames":raw_records,"view":view_desc});
    let provenance_doc = json!({"profile":kernel::PROFILE,"authored":req,"raster_spec":sp,"sources":provenance,"frame_metrics":rows,
        "reviewed_input_bytes":bytes,"actual_encoded_output_picture_and_raw_bytes":output_bytes,"decoded_role_plane_pixel_samples":visits,
        "aggregate_plane_tests":work,"target_pixel_rational_break_numerators":p.breaks(),
        "method":"Explicit reviewed piecewise-constant opaque front-parallel surface label/disparity cells. Exact rational intermediate target pixel intervals partition at all projected source-cell edges. A matching actual visible source label proves presence, a farther/reviewed-empty source ray proves free space/absence; closer/unknown/outside source is no evidence. Sweep near to far, stop at first unknown or witnessed surface, refuse any actual simultaneous presence vs absence or incompatible dual-view radiance. Integrate positive exact integer interval weights. Two actual visible colors use exact camera-fraction weights; one witnessed color remains actual, unknown and known-empty never contribute radiance. Straight RGB uses exact F32-weight expansion and nearest-even rational normalization; constant actual words preserved. Alpha actual observed surface coverage unit fraction; raw known/empty/unknown and per-plane coverage are independent of image display.",
        "scope":"Caller reviews original capture clock, camera rectification, explicit discrete surface labels, view-independent radiance and piecewise-constant cells. These assumptions are not inferred/authenticated; unmodeled geometry or non-Lambertian/partial-opacity optics unsupported. No extrapolation beyond endpoint cameras, guessed disparity, hole filling, optical flow, 3D reconstruction or unseen content. Unknown remains explicit and may prevent a farther measured surface from contributing.",
        "physical_source_identity":"Distinct independently reviewed actual physical source files; retained native physical IDs checked on every actual consumed original file handle during source checkout and full final original byte hashes, same-byte independent files permitted. Live original rehash before final staged output hash/member checks."});
    let manifest_hash = raw::write_json(&stage, "manifest.json", &manifest)?;
    let provenance_hash = raw::write_json(&stage, "provenance.json", &provenance_doc)?;
    let child =
        ReviewedPlateSequence::open_insert(&view_receipt.directory, &view_receipt.manifest_sha256)?;
    if !registration(sp, child.spec()) {
        return Err("stereo view actual staged child registration differs".into());
    }
    drop(child);
    let destination = stage.destination().to_owned();
    let child_path = destination.join("view");
    let synced = stage.finish(
        &raw_records,
        &manifest_hash,
        &provenance_hash,
        &view_receipt,
        || verify_original_roles(&inputs, &pins, &roles),
    )?;
    Ok(
        json!({"published":true,"profile":kernel::PROFILE,"directory":destination,"manifest_sha256":manifest_hash,"provenance_sha256":provenance_hash,
        "raw_channels":names,"raw_frames":raw_records,"view":{"directory":child_path,"manifest_sha256":view_receipt.manifest_sha256,"provenance_sha256":view_receipt.provenance_sha256,"frame_count":sp.frame_count},
        "frame_metrics":rows,"reviewed_input_bytes":bytes,"actual_encoded_output_picture_and_raw_bytes":output_bytes,"decoded_role_plane_pixel_samples":visits,"aggregate_plane_tests":work,"parent_directory_synced":synced}),
    )
}
pub(super) fn command() -> Command {
    let src = json!({"type":"object","additionalProperties":false,"required":["directory","manifest_sha256"],"properties":{"directory":{"type":"string","description":"Distinct absolute reviewed straight FLOAT32 EXR original directory"},"manifest_sha256":{"type":"string","description":"Exact lowercase reviewed manifest SHA256"}}});
    Command {
        name: "synthesize_verified_rectified_stereo_intermediate_view_sequence",
        mutates: false,
        description: "Synthesize an exact reviewed rectified two-camera intermediate view. Requires original synchronization, discrete front-parallel opaque piecewise-constant surface labels and view-independent known radiance. Strict interior rational target camera. Each plane requires actual original presence/free-space/visibility evidence near to far; no inferred absence behind occlusion. Refuse contradictory presence/absence or dual-view color, no optical flow or guessed unseen detail. Native exact area-weighted observed straight FLOAT32 view with explicit unknown/empty/per-plane raw coverage, no scalar mixed-depth Z. Distinct physical source roles, final checked atomic parent and view.",
        schema: obj(
            vec![
                ("left", src.clone()),
                ("right", src.clone()),
                ("left_labels", src.clone()),
                ("right_labels", src),
                (
                    "dest_dir",
                    s(
                        "Absolute absent combined raw coverage and verified observed picture directory",
                    ),
                ),
                (
                    "rectification_profile",
                    json!({"type":"string","enum":["parallel_common_focal_equal_principal_point_horizontal"]}),
                ),
                (
                    "surface_model",
                    json!({"type":"string","enum":["reviewed_opaque_front_parallel_piecewise_constant_camera_cells"]}),
                ),
                (
                    "radiance_model",
                    json!({"type":"string","enum":["reviewed_view_independent_scene_linear_radiance"]}),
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
                    "disparities_near_to_far",
                    json!({"type":"array","minItems":2,"maxItems":8,"items":{"type":"integer","minimum":1,"maximum":128},"description":"Exact strictly descending reviewed positive integer endpoint disparities; RGB label disparity, A=1 known, zero known-empty label or exact RGBA +0 unknown"}),
                ),
                (
                    "target_num",
                    json!({"type":"integer","minimum":1,"maximum":4095}),
                ),
                (
                    "target_den",
                    json!({"type":"integer","minimum":2,"maximum":4096}),
                ),
                (
                    "max_pair_rgb_disagreement",
                    json!({"type":"number","minimum":0,"maximum":0.05}),
                ),
                (
                    "min_known_fraction",
                    json!({"type":"number","minimum":0,"maximum":1}),
                ),
            ],
            &[
                "left",
                "right",
                "left_labels",
                "right_labels",
                "dest_dir",
                "rectification_profile",
                "surface_model",
                "radiance_model",
                "rate_num",
                "rate_den",
                "common_focal_px",
                "baseline_meters",
                "disparities_near_to_far",
                "target_num",
                "target_den",
                "max_pair_rgb_disagreement",
                "min_known_fraction",
            ],
        ),
        run: |_, a| run(a),
    }
}
