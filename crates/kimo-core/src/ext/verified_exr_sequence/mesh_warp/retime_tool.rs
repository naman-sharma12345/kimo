//! Reviewed authored-correspondence 2x picture retime with strict full
//! actual support and both transported endpoint agreement. Original
//! anchors are exact straight words, midpoint is a single f64 blend.
use super::kernel::{self, retime as rt};
use super::{hash_frame, OutputSequence, ReviewedPlateSequence, SequencePackageSpec};
use crate::{effects::Frame, ext::kit::*};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
const TOTAL_WORK: usize = 1_800_000_000;
const MAX_VISITS: u64 = 64_000_000;
const MAX_OUTPUT_TEXELS: u64 = 32_000_000;
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Source {
    directory: PathBuf,
    manifest_sha256: String,
}
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Key {
    source_frame: i64,
    vertices: Vec<kernel::P>,
}
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Request {
    source: Source,
    validity: Source,
    dest_dir: PathBuf,
    rate_num: i64,
    rate_den: i64,
    output_rate_num: i64,
    output_rate_den: i64,
    columns: usize,
    rows: usize,
    frames: Vec<Key>,
    max_associated_rgb_abs_error: f64,
    max_associated_rgb_relative_error: f64,
    max_alpha_abs_error: f64,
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
    let mut at = LayerAttributes::named("verified-correspondence-double-rate-plate");
    at.white_luminance = Some(sp.reference_white_nits as f32);
    at.adopted_neutral = Some(xy(w));
    at.comments=Some(Text::from("Reviewed exact original anchors and authored-correspondence midpoint area retime. Straight FLOAT32 scene-linear RGBA. No guessed optical flow, unknown disocclusion, shutter or trailing extrapolation."));
    let color = [
        "lin_rec709_scene",
        "lin_rec2020_scene",
        "lin_p3d65_scene",
        "lin_ap1_scene",
        "lin_ap0_scene",
    ]
    .get(sp.gamut)
    .ok_or("retime unsupported working gamut")?;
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
fn open(role: &str, s: &Source) -> Result<ReviewedPlateSequence, String> {
    if !s.directory.is_absolute() || s.directory.to_str().is_none_or(|s| s.len() > 4096) {
        return Err(format!(
            "retime {role} requires bounded absolute UTF8 original directory"
        ));
    }
    let p = ReviewedPlateSequence::open_insert(&s.directory, &s.manifest_sha256)
        .map_err(|e| format!("retime {role}: {e}"))?;
    if p.provenance()["manifest"]["alpha"].as_str() != Some("straight") {
        return Err(format!(
            "retime {role} requires original straight FLOAT32 scene-linear RGBA exact words"
        ));
    }
    Ok(p)
}
fn anchor(
    source: &ReviewedPlateSequence,
    validity: &ReviewedPlateSequence,
    f: i64,
    w: usize,
    h: usize,
) -> Result<(Frame, String, String), String> {
    let valid = validity
        .insert_checkout(f)
        .map_err(|e| format!("retime validity frame {f}: {e}"))?;
    rt::validate_support(&valid.d, w, h).map_err(|e| format!("retime frame {f}: {e}"))?;
    let vh = hash_frame(&valid);
    drop(valid);
    let p = source
        .insert_checkout(f)
        .map_err(|e| format!("retime source frame {f}: {e}"))?;
    let sh = hash_frame(&p);
    Ok((p, sh, vh))
}
fn anchor_output(
    package: &mut OutputSequence,
    p: &Frame,
    sp: SequencePackageSpec,
    source_frame: i64,
    h: &str,
    vh: &str,
) -> Result<Value, String> {
    let output_frame = source_frame
        .checked_mul(2)
        .ok_or("retime original anchor output index overflow")?;
    write_picture(&package.frame_path(output_frame)?, p, sp, output_frame)?;
    let r = package.record_frame(output_frame, Some(h))?;
    Ok(
        json!({"kind":"original_anchor","source_frame":source_frame,"output_frame":output_frame,
        "source_rgba_f32le_sha256":h,"source_validity_rgba_f32le_sha256":vh,"output_rgba_f32le_sha256":r.straight_rgba_f32le_sha256}),
    )
}
fn run(a: &Value) -> Result<Value, String> {
    if a["frames"].as_array().is_none_or(|r| {
        !(2..=120).contains(&r.len())
            || r.iter().any(|k| {
                k["vertices"]
                    .as_array()
                    .is_none_or(|v| !(4..=289).contains(&v.len()))
            })
    }) {
        return Err("retime requires 2..120 exactly ordered original-frame meshes with 4..289 authored shared vertices".into());
    }
    let req = Request::deserialize(a).map_err(|e| format!("retime request: {e}"))?;
    let gates = rt::Gates {
        absolute_rgb: req.max_associated_rgb_abs_error,
        relative_rgb: req.max_associated_rgb_relative_error,
        absolute_alpha: req.max_alpha_abs_error,
    };
    gates.validate()?;
    if !(2..=17).contains(&req.columns)
        || !(2..=17).contains(&req.rows)
        || req
            .frames
            .iter()
            .any(|f| f.vertices.len() != req.columns * req.rows)
    {
        return Err("retime requires exact bounded shared 2..17 grid dimensions".into());
    }
    if req.rate_num <= 0
        || req.rate_den <= 0
        || req.output_rate_num <= 0
        || req.rate_num.checked_mul(2) != Some(req.output_rate_num)
        || req.output_rate_den != req.rate_den
    {
        return Err("retime requires exact rational doubled output clock without rounding".into());
    }
    if !req.dest_dir.is_absolute() || req.dest_dir.to_str().is_none_or(|s| s.len() > 4096) {
        return Err("retime requires bounded absolute UTF8 absent destination directory".into());
    }
    let source = open("source", &req.source)?;
    let validity = open("validity", &req.validity)?;
    let src_prov = source.provenance();
    let valid_prov = validity.provenance();
    if src_prov["directory"] == valid_prov["directory"] {
        return Err("retime picture and independent validity require distinct actual canonical source packages".into());
    }
    let sp = source.spec();
    if !registration(sp, validity.spec())
        || req.frames.len() != sp.frame_count
        || (sp.rate_num, sp.rate_den) != (req.rate_num, req.rate_den)
    {
        return Err("retime exact registered source/validity raster, rational clock, frame identities/count, gamut or white mismatch".into());
    }
    for (i, f) in req.frames.iter().enumerate() {
        if f.source_frame != sp.first_frame + i as i64 {
            return Err("retime exact ordered original source frame identity mismatch".into());
        }
    }
    let out_count = sp
        .frame_count
        .checked_mul(2)
        .and_then(|n| n.checked_sub(1))
        .ok_or("retime output frame count overflow")?;
    let output = SequencePackageSpec {
        first_frame: sp
            .first_frame
            .checked_mul(2)
            .ok_or("retime absolute output frame clock overflow")?,
        frame_count: out_count,
        rate_num: req.output_rate_num,
        rate_den: req.output_rate_den,
        ..sp
    };
    output
        .validate()
        .map_err(|e| format!("retime unsupported exact doubled output clock or extent: {e}"))?;
    let (w, h) = (sp.width as usize, sp.height as usize);
    let pixels = w.checked_mul(h).ok_or("retime source raster overflow")?;
    let output_texels = (pixels as u64)
        .checked_mul(out_count as u64)
        .ok_or("retime output texel-frame overflow")?;
    let visits = (pixels as u64)
        .checked_mul(sp.frame_count as u64)
        .and_then(|n| n.checked_mul(2))
        .and_then(|n| n.checked_add(output_texels))
        .ok_or("retime source/validity/output role-pixel extent overflow")?;
    let limits = crate::resource_limits::current();
    if pixels > rt::MAX_PIXELS
        || pixels as u64 > limits.max_pixels
        || output_texels > MAX_OUTPUT_TEXELS
        || visits > MAX_VISITS.min(limits.max_samples)
    {
        return Err(
            "retime bounded source/validity/output decoded role-pixel work budget exceeded".into(),
        );
    }
    // Both endpoint pictures, one validity frame, f64 transports and
    // result; per-transport shared accumulator checked separately.
    crate::resource_limits::reserve(
        pixels
            .checked_mul(16 * 4 + 32 * 2)
            .ok_or("retime held raster memory overflow")?,
    )?;
    let tri = 2 * (req.columns - 1) * (req.rows - 1);
    crate::resource_limits::reserve(
        (sp.frame_count - 1)
            .checked_mul(tri * 2 * 256 + 4096)
            .ok_or("retime retained correspondence plan memory overflow")?,
    )?;
    let mut plans = Vec::new();
    plans
        .try_reserve_exact(sp.frame_count - 1)
        .map_err(|e| e.to_string())?;
    let mut work = 0usize;
    // Certify every authored continuous inter-anchor topology before
    // any output stage. Charge full anchor/midpoint checks and bounded
    // Bernstein certificates; keep only the small indexed plans.
    for pair in req.frames.windows(2) {
        crate::guard::check();
        let p = rt::pair_plan(
            req.columns,
            req.rows,
            &pair[0].vertices,
            &pair[1].vertices,
            w,
            h,
        )
        .map_err(|e| {
            format!(
                "retime interval {}..{}: {e}",
                pair[0].source_frame, pair[1].source_frame
            )
        })?;
        work = work
            .checked_add(p.topology_work)
            .filter(|n| *n <= TOTAL_WORK)
            .ok_or("retime aggregate certified topology work exceeded")?;
        plans.push(p);
    }
    source.verify_originals()?;
    validity.verify_originals()?;
    let mut package = OutputSequence::new_straight_preserving_alpha(&req.dest_dir, output)?;
    let mut results = Vec::new();
    let (mut previous, mut prev_hash, mut prev_valid) =
        anchor(&source, &validity, sp.first_frame, w, h)?;
    results.push(anchor_output(
        &mut package,
        &previous,
        output,
        sp.first_frame,
        &prev_hash,
        &prev_valid,
    )?);
    for (i, p) in plans.iter().enumerate() {
        crate::guard::check();
        let left = sp.first_frame + i as i64;
        let right = left + 1;
        let (current, cur_hash, cur_valid) = anchor(&source, &validity, right, w, h)?;
        let (d, m) = rt::render_pair(p, w, h, &previous.d, &current.d, gates, TOTAL_WORK - work)
            .map_err(|e| format!("retime actual midpoint {left}..{right}: {e}"))?;
        work = work
            .checked_add(m.open_work)
            .and_then(|n| n.checked_add(m.close_work))
            .and_then(|n| n.checked_add(m.blend_work))
            .filter(|n| *n <= TOTAL_WORK)
            .ok_or("retime aggregate analytic source transport work exceeded")?;
        let middle = Frame { w, h, d };
        let hash = hash_frame(&middle);
        let output_frame = left
            .checked_mul(2)
            .and_then(|n| n.checked_add(1))
            .ok_or("retime midpoint index overflow")?;
        write_picture(
            &package.frame_path(output_frame)?,
            &middle,
            output,
            output_frame,
        )?;
        drop(middle);
        package.record_frame(output_frame, Some(&hash))?;
        results.push(json!({"kind":"motion_midpoint","source_open_frame":left,"source_close_frame":right,"output_frame":output_frame,
            "phase":{"num":1,"den":2},"open_source_rgba_f32le_sha256":prev_hash,"close_source_rgba_f32le_sha256":cur_hash,
            "open_validity_rgba_f32le_sha256":prev_valid,"close_validity_rgba_f32le_sha256":cur_valid,"output_rgba_f32le_sha256":hash,
            "continuous_min_certified_determinant":p.min_certified_determinant,"actual_midpoint_min_determinant":p.min_midpoint_determinant,
            "bernstein_certificate_nodes":p.bernstein_nodes,"topology_work":p.topology_work,
            "open_analytic_work":m.open_work,"close_analytic_work":m.close_work,"blend_work":m.blend_work,
            "open_integrated_geometric_area":m.open_integrated_area,"close_integrated_geometric_area":m.close_integrated_area,
            "max_independent_boundary_seam":m.max_seam,"max_independent_full_coverage_error":m.max_full_coverage_error,
            "max_transported_associated_rgb_disagreement":m.max_rgb_disagreement,"max_transported_alpha_disagreement":m.max_alpha_disagreement,
            "max_rgb_gate_fraction":m.max_rgb_gate_fraction,"zero_alpha_midpoint_pixels":m.zero_alpha_pixels}));
        results.push(anchor_output(
            &mut package,
            &current,
            output,
            right,
            &cur_hash,
            &cur_valid,
        )?);
        previous = current;
        prev_hash = cur_hash;
        prev_valid = cur_valid;
    }
    let receipt=package.finish_checked(json!({"profile":rt::PROFILE,"source":src_prov,"validity":valid_prov,
        "source_spec":sp,"output_spec":output,"authored":req,"frame_metrics":results,"decoded_role_pixel_samples":visits,"aggregate_analytic_work":work,
        "clock":"Output clock is exact 2x source rational clock; absolute original frame i occurs at output 2*i, midpoint at 2*i+1; N originals give 2N-1 frames ending at last original anchor, no extrapolated trailing exposure.",
        "model":"Fixed regular outer perimeter shared indexed grid, continuously positive signed determinant by bounded Bernstein certificate of linear vertex trajectory, actual endpoint and midpoint global topology checked. From both actual endpoint source triangles integrate associated sample-center bilinear reconstruction through common midpoint into each output pixel by positive area moments; require independent complete geometric support and transported color/alpha agreement; average the two f64 associated integrals then encode straight FLOAT32 once. Exact original anchor RGBA words; no inferred flow, unknown occlusion fill, arbitrary time trajectories or real scene-motion authenticity claim."}),
        ||{source.verify_originals()?;validity.verify_originals()})?;
    Ok(
        json!({"published":true,"profile":rt::PROFILE,"receipt":receipt,"frame_metrics":results,"source_rate":{"num":sp.rate_num,"den":sp.rate_den},
        "output_rate":{"num":output.rate_num,"den":output.rate_den},"original_frames":sp.frame_count,"output_frames":out_count,"alpha_mode":"straight",
        "decoded_role_pixel_samples":visits,"aggregate_analytic_work":work}),
    )
}
pub(super) fn command() -> Command {
    let source = json!({"type":"object","additionalProperties":false,"required":["directory","manifest_sha256"],"properties":{
        "directory":{"type":"string","description":"Absolute distinct reviewed straight FLOAT32 scene-linear EXR original package"},
        "manifest_sha256":{"type":"string","description":"Exact manifest.json full SHA256"}}});
    let rate = json!({"type":"integer","minimum":1});
    Command{name:"retime_verified_correspondence_plate_sequence",mutates:false,
        description:"Exact authored-correspondence double-rate plate retime. Reviewed actual endpoint originals and full independent binary source validity, fixed-perimeter shared mesh and positive continuous linear-interval determinant, both endpoint transports to the same rational midpoint by analytic associated bilinear area integration. Strict independent full coverage and transported actual associated RGB/alpha disagreement gates. Single f64 midpoint blend and straight FLOAT32 encode; exact original decoded anchors at output 2*i, N→2N−1 with canonical doubled clock, no trailing extrapolation, inferred flow, arbitrary occlusion or invented detail. Verified atomic straight-alpha EXR turnover.",
        schema:obj(vec![("source",source.clone()),("validity",source),("dest_dir",s("Absolute absent output directory")),
            ("rate_num",rate.clone()),("rate_den",rate.clone()),("output_rate_num",rate.clone()),("output_rate_den",rate),
            ("columns",json!({"type":"integer","minimum":2,"maximum":17})),("rows",json!({"type":"integer","minimum":2,"maximum":17})),
            ("frames",json!({"type":"array","minItems":2,"maxItems":120,"items":{"type":"object","additionalProperties":false,
                "required":["source_frame","vertices"],"properties":{"source_frame":{"type":"integer","minimum":0,"maximum":999999},
                    "vertices":{"type":"array","minItems":4,"maxItems":289,"items":{"type":"array","minItems":2,"maxItems":2,"items":{"type":"number"}}}}}})),
            ("max_associated_rgb_abs_error",json!({"type":"number","minimum":1e-7,"maximum":0.05})),
            ("max_associated_rgb_relative_error",json!({"type":"number","minimum":0,"maximum":0.05})),
            ("max_alpha_abs_error",json!({"type":"number","minimum":1e-7,"maximum":0.025}))],
            &["source","validity","dest_dir","rate_num","rate_den","output_rate_num","output_rate_den","columns","rows","frames",
              "max_associated_rgb_abs_error","max_associated_rgb_relative_error","max_alpha_abs_error"]),run:|_,a|run(a)}
}
