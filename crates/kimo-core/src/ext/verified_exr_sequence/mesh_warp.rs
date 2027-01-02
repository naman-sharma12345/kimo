//! Verified independent artist-authored deforming plate reprojection.
//! No project changes or optical motion inference. Consume a content-pinned
//! source sequence one frame at a time; publish only a fully checked ordinary
//! scene-linear associated RGBA EXR package.
use super::{
    hash_frame,
    input_plate::ReviewedPlateSequence,
    output_package::{OutputSequence, SequencePackageSpec},
};
use crate::ext::kit::*;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
#[path = "mesh_warp/kernel.rs"]
mod kernel;
#[path = "mesh_warp/rolling_tool.rs"]
mod rolling_tool;
#[path = "mesh_warp/retime_tool.rs"]
mod retime_tool;
pub(super) fn retime_command() -> Command { retime_tool::command() }
pub(super) fn rolling_command() -> Command {
    rolling_tool::command()
}

const TOTAL_TEXELS: usize = 32_000_000;
const TOTAL_WORK: usize = 1_000_000_000;
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Key {
    source_frame: i64,
    vertices: Vec<kernel::P>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    shutter_displacement: Option<kernel::P>,
}
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Request {
    directory: PathBuf,
    manifest_sha256: String,
    dest_dir: PathBuf,
    output_width: u32,
    output_height: u32,
    rate_num: i64,
    rate_den: i64,
    columns: usize,
    rows: usize,
    frames: Vec<Key>,
}
fn decoded_digest(a: &[f32]) -> Result<String, String> {
    use crate::deps::Sha256;
    let mut h = Sha256::new();
    let mut bytes = Vec::with_capacity(65536);
    for block in a.chunks(16384) {
        crate::guard::check();
        bytes.clear();
        for p in block.chunks_exact(4) {
            for &v in &p[..3] {
                let x = if p[3] > 0. {
                    v / p[3]
                } else {
                    if v != 0. {
                        return Err("mesh warp nonrepresentable zero alpha emission".into());
                    }
                    0.
                };
                if !x.is_finite() {
                    return Err("mesh warp decoded RGB overflow".into());
                }
                bytes.extend_from_slice(&x.to_le_bytes());
            }
            bytes.extend_from_slice(&p[3].to_le_bytes());
        }
        h.update(&bytes);
    }
    Ok(h.finish_hex())
}
fn write_associated(
    path: &Path,
    r: &kernel::ResultFrame,
    spec: SequencePackageSpec,
    frame: i64,
) -> Result<(), String> {
    use exr::{meta::attribute::Chromaticities, prelude::*};
    let (p, w) = crate::color::managed::chroma(spec.gamut);
    let xy = |p: [f64; 2]| Vec2(p[0] as f32, p[1] as f32);
    let mut at = LayerAttributes::named("verified-deforming-mesh-picture");
    at.white_luminance = Some(spec.reference_white_nits as f32);
    at.adopted_neutral = Some(xy(w));
    at.comments=Some(Text::from("Reviewed piecewise-affine mesh plate picture. FLOAT32 associated scene-linear RGBA, exact authored frame clock. No inferred geometry or display transform."));
    let ci = [
        "lin_rec709_scene",
        "lin_rec2020_scene",
        "lin_p3d65_scene",
        "lin_ap1_scene",
        "lin_ap0_scene",
    ]
    .get(spec.gamut)
    .ok_or("mesh warp unsupported scene-linear gamut")?;
    for (k, v) in [("kimoAlphaMode", "associated"), ("colorInteropID", *ci)] {
        at.other
            .insert(Text::from(k), AttributeValue::Text(Text::from(v)));
    }
    for (k, v) in [
        ("kimoPlateFrame", frame),
        ("kimoPlateRateNum", spec.rate_num),
        ("kimoPlateRateDen", spec.rate_den),
    ] {
        at.other.insert(
            Text::from(k),
            AttributeValue::I32(i32::try_from(v).map_err(|e| e.to_string())?),
        );
    }
    let width = spec.width as usize;
    let height = spec.height as usize;
    let layer = Layer::new(
        (width, height),
        at,
        Encoding::SMALL_FAST_LOSSLESS,
        SpecificChannels::rgba(|v: Vec2<usize>| {
            if v.x() % 64 == 0 && v.y() % 16 == 0 {
                crate::guard::check();
            }
            let p = &r.associated[4 * (v.y() * width + v.x())..][..4];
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
fn run(a: &Value, shutter: bool) -> Result<Value, String> {
    // Check shape before constructing any extra deserialized vertex arrays.
    let entries = a["frames"]
        .as_array()
        .filter(|r| (1..=120).contains(&r.len()))
        .ok_or("mesh warp requires 1..120 exact frame vertex arrays")?;
    if entries.iter().any(|v| {
        v["vertices"]
            .as_array()
            .is_none_or(|v| !(4..=289).contains(&v.len()))
    }) {
        return Err(
            "mesh warp requires 4..289 explicit shared destination vertices per exact frame".into(),
        );
    }
    for row in entries {
        if shutter {
            if !row.get("shutter_displacement").is_some_and(|d| {
                d.as_array()
                    .is_some_and(|v| v.len() == 2 && v.iter().all(Value::is_number))
            }) {
                return Err("mesh shutter requires an explicit finite full-exposure shutter_displacement [dx,dy] for every open grid".into());
            }
        } else if row.get("shutter_displacement").is_some() {
            return Err("static mesh warp does not accept shutter_displacement".into());
        }
    }
    let req = Request::deserialize(a).map_err(|e| format!("mesh warp request: {e}"))?;
    if !(2..=17).contains(&req.columns)
        || !(2..=17).contains(&req.rows)
        || !(1..=4096).contains(&req.output_width)
        || !(1..=4096).contains(&req.output_height)
        || !req.directory.is_absolute()
        || !req.dest_dir.is_absolute()
    {
        return Err("mesh warp requires absolute package paths, 2..17 vertex grid axes and 1..4096 output axes".into());
    }
    let input = ReviewedPlateSequence::open_insert(&req.directory, &req.manifest_sha256)?;
    let sp = input.spec();
    if (sp.rate_num, sp.rate_den) != (req.rate_num, req.rate_den)
        || sp.frame_count != req.frames.len()
    {
        return Err(
            "mesh warp exact authored frame count or rational source clock mismatch".into(),
        );
    }
    let (tw, th, w, h) = (
        sp.width as usize,
        sp.height as usize,
        req.output_width as usize,
        req.output_height as usize,
    );
    if tw
        .checked_mul(th)
        .filter(|n| *n <= 1_048_576)
        .and_then(|n| n.checked_mul(sp.frame_count))
        .is_none_or(|n| n > TOTAL_TEXELS)
    {
        return Err("mesh warp reviewed source texture/texel-frame budget exceeded".into());
    }
    let spec = SequencePackageSpec {
        width: req.output_width,
        height: req.output_height,
        ..sp
    };
    spec.validate()?;
    // Entire indexed topology is admitted before any destination staging.
    // Accumulate preflight work separately so a huge malformed sequence
    // cannot hide graph-walk cost in the render-only budget.
    let mut meshes = Vec::with_capacity(sp.frame_count);
    let mut preflight = 0usize;
    for (i, k) in req.frames.iter().enumerate() {
        crate::guard::check();
        if k.source_frame != sp.first_frame + i as i64 {
            return Err("mesh warp exact ordered source frame identity mismatch".into());
        }
        let m = kernel::validate(req.columns, req.rows, &k.vertices, tw, th, w, h)
            .map_err(|e| format!("mesh warp source frame {}: {e}", k.source_frame))?;
        if let Some(d) = k.shutter_displacement {
            kernel::validate_motion(&m, d, w, h)
                .map_err(|e| format!("mesh shutter source frame {}: {e}", k.source_frame))?;
        }
        preflight = preflight
            .checked_add(m.topology_work())
            .filter(|v| *v <= TOTAL_WORK)
            .ok_or("mesh warp aggregate topology work budget exceeded")?;
        meshes.push(m);
    }
    input.verify_originals()?;
    let mut package = OutputSequence::new_associated(&req.dest_dir, spec)?;
    let mut metrics = Vec::new();
    let mut work = 0usize;
    for (k, mesh) in req.frames.iter().zip(&meshes) {
        crate::guard::check();
        let frame = input.insert_checkout(k.source_frame)?;
        let source_digest = hash_frame(&frame);
        let r = if let Some(d) = k.shutter_displacement {
            kernel::raster_shutter(mesh, d, tw, th, &frame.d, w, h, TOTAL_WORK - work)
        } else {
            kernel::raster(mesh, tw, th, &frame.d, w, h, TOTAL_WORK - work)
        }
        .map_err(|e| format!("mesh warp source frame {}: {e}", k.source_frame))?;
        drop(frame);
        work = work
            .checked_add(r.work)
            .filter(|x| *x <= TOTAL_WORK)
            .ok_or("mesh warp aggregate analytic work budget exceeded")?;
        let expected = decoded_digest(&r.associated)?;
        let out = package.frame_path(k.source_frame)?;
        write_associated(&out, &r, spec, k.source_frame)?;
        let row = json!({"source_frame":k.source_frame,"source_straight_rgba_f32le_sha256":source_digest,
            "integrated_geometric_area":r.visible_area,"max_independent_boundary_area_error":r.max_closure,
            "full_geometry_pixels":r.full,"partial_geometry_pixels":r.partial,"analytic_work":r.work,
            "output_straight_rgba_f32le_sha256":expected});
        drop(r);
        package.record_frame(k.source_frame, Some(&expected))?;
        metrics.push(row);
    }
    let profile = if shutter {
        "reviewed_regular_uv_mesh_translational_box_shutter_v1"
    } else {
        "reviewed_regular_uv_piecewise_affine_mesh_v1"
    };
    let provenance = json!({"profile":profile,"source":input.provenance(),
        "authored":req,"raster_spec":spec,"frame_metrics":metrics,"aggregate_analytic_work":work,
        "sampling":if shutter {"continuous uniform translation during normalized box exposure; sample-center clamp; nonnegative associated bilinear weights integrated with exact cubic triangle moments over disjoint entry/exit time-dominance regions"} else {"sample-center edge clamp; exact positive associated bilinear triangle moments over clipped patch/pixel intersection"},
        "seam_audit":if shutter {"independent swept directed boundary Green integral in edge/exposure coordinates per destination pixel"} else {"independent directed exterior boundary Green integral per destination pixel"},
        "scope":"Explicit artist-authored exact frame vertices. No automatic motion inference, extrapolation, holes, temporal interpolation, working color conversion, or recovered scene geometry."});
    let receipt = package.finish_checked(provenance, || input.verify_originals())?;
    Ok(json!({"published":true,"receipt":receipt,"profile":profile,
        "frame_metrics":metrics,"aggregate_analytic_work":work,"alpha_mode":"associated"}))
}

pub(super) fn command() -> Command {
    Command{name:"warp_verified_mesh_sequence",mutates:false,
        description:"Warp a reviewed scene-linear EXR sequence through explicitly authored deforming mesh frames. Regular shared UV grid (2..17 vertices per axis), fixed diagonal, exact source frame vertex arrays in destination pixels. Reject folds, overlaps, nonindexed contacts and unresolved seam coverage. Clip actual sample-center bilinear patches/triangles/pixels, integrate associated RGB/alpha using exact polynomial moments; transparent exterior, signed HDR, original full SHA snapshots and independently reopened atomic associated FLOAT32 EXR package. No inferred motion, temporal interpolation, texture resampling fallback or project editing.",
        schema:obj(vec![("directory",s("absolute local reviewed source EXR package directory")),("manifest_sha256",s("reviewed SHA256 of exact source manifest.json bytes")),
            ("dest_dir",s("absolute new destination package directory; existing destinations refuse")),
            ("output_width",json!({"type":"integer","minimum":1,"maximum":4096})),("output_height",json!({"type":"integer","minimum":1,"maximum":4096})),
            ("columns",json!({"type":"integer","minimum":2,"maximum":17})),("rows",json!({"type":"integer","minimum":2,"maximum":17})),
            ("rate_num",json!({"type":"integer","minimum":1})),("rate_den",json!({"type":"integer","minimum":1})),
            ("frames",json!({"type":"array","minItems":1,"maxItems":120,"items":{"type":"object","additionalProperties":false,"required":["source_frame","vertices"],
                "properties":{"source_frame":{"type":"integer","minimum":0,"maximum":999999},"vertices":{"type":"array","minItems":4,"maxItems":289,"description":"Complete row-major destination pixel vertex positions; one position per shared source-grid vertex. No inferred/missing keys.","items":{"type":"array","minItems":2,"maxItems":2,"items":{"type":"number"}}}}}}))],
            &["directory","manifest_sha256","dest_dir","output_width","output_height","columns","rows","rate_num","rate_den","frames"]),
        run:|_,a|run(a, false)
    }
}

/// The new command intentionally requires *every* frame to declare its
/// displacement (including zero). W31's original API remains static.
pub(super) fn shutter_command() -> Command {
    let mut cmd = command();
    cmd.name = "warp_verified_mesh_shutter_sequence";
    cmd.description = "Integrate continuous full-exposure rigid translation of a reviewed per-frame mesh and its held EXR texture. Vertices describe the OPEN grid; each frame must declare shutter_displacement in output pixels over one normalized box exposure. No shutter taps, rotation, changing topology, changing texture, temporal interpolation or inferred optical flow. Produces a content-verified ordinary associated FLOAT32 EXR package with exact rational frame clock. Reject invalid/folded topology, unresolved seam closure, ambiguous inputs and work/extent overruns.";
    let frame = &mut cmd.schema["properties"]["frames"]["items"];
    frame["required"] = json!(["source_frame", "vertices", "shutter_displacement"]);
    frame["properties"]["shutter_displacement"] = json!({"type":"array","minItems":2,"maxItems":2,"items":{"type":"number"},"description":"Full OPEN-to-CLOSE translation [dx,dy] in destination pixels. Each component is either exactly zero or at least 1/4096 pixel in magnitude. Swept bounds must fit the admitted raster extent."});
    cmd.run = |_, a| run(a, true);
    cmd
}
