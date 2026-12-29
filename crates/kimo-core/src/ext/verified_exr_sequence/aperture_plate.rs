//! Calibrated coherent continuous pupil defocus on separately reviewed
//! depth-ordered parallel plates. Exact source evidence, no invented
//! disocclusions, atomic verified straight-alpha picture turnover.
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
#[path = "aperture_plate/kernel.rs"]
mod kernel;
const MAX_PIXELS: u64 = 4_194_304;
const MAX_VISITS: u64 = 160_000_000;
const MAX_INPUT_BYTES: u64 = 8 << 30;
const TOTAL_WORK: usize = 1_200_000_000;
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Source {
    directory: PathBuf,
    manifest_sha256: String,
}
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Focus {
    source_frame: i64,
    foreground_signed_defocus_px: f64,
    backing_signed_defocus_px: f64,
}
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Request {
    foreground: Source,
    foreground_validity: Source,
    backing: Source,
    backing_validity: Source,
    base: Source,
    repair_region: Source,
    pupil_vertices: Vec<[f64; 2]>,
    frames: Vec<Focus>,
    dest_dir: PathBuf,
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
    let mut at = LayerAttributes::named("verified-coherent-polygonal-aperture-plate");
    at.white_luminance = Some(sp.reference_white_nits as f32);
    at.adopted_neutral = Some(xy(w));
    at.comments=Some(Text::from("Reviewed coherent continuous polygonal aperture two-plane defocus. Straight FLOAT32 scene-linear RGBA. Correlated front-over-back visibility, no inferred hidden backing, 3D geometry or finite sensor pixel area."));
    let color = [
        "lin_rec709_scene",
        "lin_rec2020_scene",
        "lin_p3d65_scene",
        "lin_ap1_scene",
        "lin_ap0_scene",
    ]
    .get(sp.gamut)
    .ok_or("aperture unsupported working gamut")?;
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
    if a["frames"]
        .as_array()
        .is_none_or(|r| !(1..=120).contains(&r.len()))
        || a["pupil_vertices"]
            .as_array()
            .is_none_or(|r| !(3..=12).contains(&r.len()))
    {
        return Err("aperture requires 1..120 exact ordered frame calibrations and 3..12 bounded authored pupil vertices".into());
    }
    let req = Request::deserialize(a).map_err(|e| format!("aperture request: {e}"))?;
    let pupil = kernel::Pupil::new(&req.pupil_vertices)?;
    for f in &req.frames {
        kernel::validate_defocus(f.foreground_signed_defocus_px, f.backing_signed_defocus_px)?;
    }
    if !req.dest_dir.is_absolute() || req.dest_dir.to_str().is_none_or(|s| s.len() > 4096) {
        return Err("aperture requires bounded absolute UTF8 destination directory".into());
    }
    let roles = [
        ("foreground", &req.foreground),
        ("foreground_validity", &req.foreground_validity),
        ("backing", &req.backing),
        ("backing_validity", &req.backing_validity),
        ("base", &req.base),
        ("repair_region", &req.repair_region),
    ];
    let mut inputs = Vec::new();
    let mut roots = BTreeSet::new();
    let mut provenance = BTreeMap::new();
    let mut bytes = 0u64;
    for (role, src) in roles {
        if !src.directory.is_absolute() || src.directory.to_str().is_none_or(|s| s.len() > 4096) {
            return Err(format!(
                "aperture {role} requires bounded absolute UTF8 source directory"
            ));
        }
        let s = ReviewedPlateSequence::open_insert(&src.directory, &src.manifest_sha256)
            .map_err(|e| format!("aperture {role}: {e}"))?;
        let p = s.provenance();
        if p["manifest"]["alpha"].as_str() != Some("straight") {
            return Err(format!("aperture {role} requires original straight FLOAT32 scene-linear RGBA with exact physical alpha words"));
        }
        if !roots.insert(
            p["directory"]
                .as_str()
                .ok_or("aperture canonical role root missing")?
                .to_owned(),
        ) {
            return Err("aperture all six plate, independent validity, base and repair region roles require different actual canonical directories".into());
        }
        for row in p["manifest"]["frames"]
            .as_array()
            .ok_or("aperture missing reviewed manifest frames")?
        {
            bytes = bytes
                .checked_add(
                    row["bytes"]
                        .as_u64()
                        .ok_or("aperture missing source byte extent")?,
                )
                .filter(|v| *v <= MAX_INPUT_BYTES)
                .ok_or("aperture aggregate reviewed input byte limit exceeded")?;
        }
        provenance.insert(role, p);
        inputs.push(s);
    }
    let sp = inputs[4].spec();
    if req.frames.len() != sp.frame_count || inputs.iter().any(|s| !registration(s.spec(), sp)) {
        return Err("aperture all roles require exact same registered raster, frame identities/count, rational clock, gamut and white reference".into());
    }
    for (i, f) in req.frames.iter().enumerate() {
        if f.source_frame != sp.first_frame + i as i64 {
            return Err("aperture exact ordered source frame identity mismatch".into());
        }
    }
    let pixels = u64::from(sp.width) * u64::from(sp.height);
    let visits = pixels
        .checked_mul(sp.frame_count as u64)
        .and_then(|n| n.checked_mul(roles.len() as u64))
        .ok_or("aperture decoded role-pixel extent overflow")?;
    let limits = crate::resource_limits::current();
    if pixels > MAX_PIXELS.min(limits.max_pixels) || visits > MAX_VISITS.min(limits.max_samples) {
        return Err("aperture reviewed decoded role-pixel work budget exceeded".into());
    }
    crate::resource_limits::reserve(
        (pixels as usize)
            .checked_mul(16 * (roles.len() + 3))
            .ok_or("aperture retained picture raster memory overflow")?,
    )?;
    for ((role, _), s) in roles.iter().zip(&inputs) {
        s.verify_originals()
            .map_err(|e| format!("aperture {role}: {e}"))?;
    }
    let mut package = OutputSequence::new_straight_preserving_alpha(&req.dest_dir, sp)?;
    let mut rows = Vec::new();
    let mut work = 0usize;
    let mut active = 0usize;
    let (w, h) = (sp.width as usize, sp.height as usize);
    for f in &req.frames {
        crate::guard::check();
        let p = kernel::plan(
            &pupil,
            f.foreground_signed_defocus_px,
            f.backing_signed_defocus_px,
        )
        .map_err(|e| format!("aperture frame {}: {e}", f.source_frame))?;
        let mut photos = Vec::new();
        let mut hashes = BTreeMap::new();
        for ((role, _), s) in roles.iter().zip(&inputs) {
            let x = s
                .insert_checkout(f.source_frame)
                .map_err(|e| format!("aperture {role} frame {}: {e}", f.source_frame))?;
            hashes.insert(*role, hash_frame(&x));
            photos.push(x);
        }
        let (d, m) = kernel::render(
            &p,
            kernel::Plane {
                rgba: &photos[0].d,
                valid: &photos[1].d,
            },
            kernel::Plane {
                rgba: &photos[2].d,
                valid: &photos[3].d,
            },
            &photos[4].d,
            &photos[5].d,
            w,
            h,
            TOTAL_WORK - work,
        )
        .map_err(|e| format!("aperture frame {}: {e}", f.source_frame))?;
        work = work
            .checked_add(m.work)
            .filter(|x| *x <= TOTAL_WORK)
            .ok_or("aperture aggregate weighted work budget exceeded")?;
        active = active
            .checked_add(m.active_pixels)
            .ok_or("aperture active pixel count overflow")?;
        drop(photos);
        let frame = Frame { w, h, d };
        let hash = hash_frame(&frame);
        let path = package.frame_path(f.source_frame)?;
        write_picture(&path, &frame, sp, f.source_frame)?;
        drop(frame);
        package.record_frame(f.source_frame, Some(&hash))?;
        rows.push(json!({"source_frame":f.source_frame,"input_rgba_f32le_sha256":hashes,"output_rgba_f32le_sha256":hash,
            "active_pixels":m.active_pixels,"protected_exact_pixels":m.protected_pixels,
            "min_active_output_alpha":m.min_output_alpha,"max_active_output_alpha":m.max_output_alpha,
            "fully_opaque_active_pixels":m.fully_opaque_active,"zero_alpha_active_pixels":m.zero_alpha_active,
            "pupil_area":p.pupil_area,"partition_cells":p.partition_cells,"nonempty_partition_cells":p.nonempty_cells,
            "foreground_basis_weights":p.front_weights,"backing_basis_weights":p.back_weights,"correlated_joint_weights":p.joint_weights,
            "relative_independent_pupil_area_error":p.aperture_area_error,"max_relative_cell_area_error":p.max_cell_area_error,
            "independent_pupil_first_moment_error":p.first_moment_error,"max_normalized_weight_closure":p.max_weight_closure,
            "max_independent_marginal_closure":p.max_marginal_closure,"weighted_contributor_work":m.work}));
    }
    if active == 0 {
        return Err("aperture sequence contains no active reviewed region".into());
    }
    let receipt=package.finish_checked(json!({"profile":kernel::PROFILE,"sources":provenance,"raster_spec":sp,"authored":req,
        "frame_metrics":rows,"reviewed_input_bytes":bytes,"decoded_role_pixel_samples":visits,"aggregate_weighted_work":work,
        "model":"Reviewed fixed depth-ordered parallel front/back planes. At each output sample center q, common continuous uniform polygonal pupil a maps to source plane coordinates q-k_front*a and q-k_back*a. Bilinear associated source reconstruction, exact same-aperture front-over-back product integrated using positive degree-four triangle rule on relative source-cell partition; sparse front/back marginals and joint weights checked against independent area and moments. Strict actual source sample-center support and independent binary validity on both planes. Blend by declared region in associated space; output straight FLOAT32 with exact protected base words.",
        "scope":"No inferred depth, alignment, hidden backing, arbitrary 3D lens geometry, finite sensor-pixel footprint, optical flow, aperture taps, independent blur-then-over, edge extrapolation, display transform or real camera calibration authenticity claim."}),
        ||{for ((role,_),s) in roles.iter().zip(&inputs){s.verify_originals().map_err(|e|format!("aperture {role}: {e}"))?;}Ok(())})?;
    Ok(
        json!({"published":true,"profile":kernel::PROFILE,"receipt":receipt,"frame_metrics":rows,"alpha_mode":"straight",
        "reviewed_input_bytes":bytes,"decoded_role_pixel_samples":visits,"aggregate_weighted_work":work}),
    )
}
pub(super) fn command() -> Command {
    let source = json!({"type":"object","additionalProperties":false,"required":["directory","manifest_sha256"],"properties":{
        "directory":{"type":"string","description":"Absolute distinct reviewed straight FLOAT32 scene-linear EXR original package"},
        "manifest_sha256":{"type":"string","description":"Exact manifest.json full SHA256"}}});
    Command{name:"defocus_verified_aperture_plate_sequence",mutates:false,
        description:"Calibrated coherent continuous polygonal pupil defocus on two reviewed fixed depth-ordered parallel picture planes. Authored signed front/back pixel defocus and convex counterclockwise pupil, actual independent binary visibility, exact relative sample-center bilinear reconstruction. Positive degree-four optical integral of SAME-aperture foreground-over-backing product, sparse joint weights independently checked for area/marginal closure. Strict missing-support refusal, associated-space matte blend, exact protected straight FLOAT32 RGBA and pinned atomic turnover. Not independent blur-then-over, depth inference, finite pixel footprint, sampled aperture or guessed backing.",
        schema:obj(vec![("foreground",source.clone()),("foreground_validity",source.clone()),("backing",source.clone()),("backing_validity",source.clone()),
            ("base",source.clone()),("repair_region",source),("pupil_vertices",json!({"type":"array","minItems":3,"maxItems":12,"items":{"type":"array","minItems":2,"maxItems":2,"items":{"type":"number","minimum":-1,"maximum":1}}})),
            ("frames",json!({"type":"array","minItems":1,"maxItems":120,"items":{"type":"object","additionalProperties":false,"required":["source_frame","foreground_signed_defocus_px","backing_signed_defocus_px"],
                "properties":{"source_frame":{"type":"integer","minimum":0,"maximum":999999},"foreground_signed_defocus_px":{"type":"number","minimum":-24,"maximum":24},
                   "backing_signed_defocus_px":{"type":"number","minimum":-24,"maximum":24}}}})),
            ("dest_dir",s("Absolute absent output package directory"))],
            &["foreground","foreground_validity","backing","backing_validity","base","repair_region","pupil_vertices","frames","dest_dir"]),run:|_,a|run(a)}
}
