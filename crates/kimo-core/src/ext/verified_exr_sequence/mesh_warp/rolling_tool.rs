//! Verified calibrated rolling scan correction and matching inverse. Reuse
//! the actual native associated picture package reader and exact SHA check,
//! not an inferred motion tracker or arbitrary raster effect.
use super::{
    decoded_digest, hash_frame,
    kernel::{self, rolling_scan as roll},
    OutputSequence, ReviewedPlateSequence, SequencePackageSpec,
};
use crate::ext::kit::*;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
const TOTAL_TEXELS: usize = 32_000_000;
const TOTAL_WORK: usize = 1_800_000_000;

#[derive(Clone, Copy, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Rational {
    num: u64,
    den: u64,
}
impl Rational {
    fn ratio(self) -> roll::Ratio {
        roll::Ratio {
            num: self.num,
            den: self.den,
        }
    }
}
#[derive(Clone, Copy, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum Scan {
    TopToBottom,
    BottomToTop,
}
impl Scan {
    fn native(self) -> roll::Scan {
        match self {
            Self::TopToBottom => roll::Scan::TopToBottom,
            Self::BottomToTop => roll::Scan::BottomToTop,
        }
    }
}
#[derive(Clone, Copy, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum Operation {
    Rectify,
    Matchback,
}
impl Operation {
    fn native(self) -> roll::Operation {
        match self {
            Self::Rectify => roll::Operation::Rectify,
            Self::Matchback => roll::Operation::Matchback,
        }
    }
}
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct FrameMotion {
    source_frame: i64,
    velocity_px_per_second: [f64; 2],
    acceleration_px_per_second2: [f64; 2],
}
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Request {
    directory: PathBuf,
    manifest_sha256: String,
    dest_dir: PathBuf,
    rate_num: i64,
    rate_den: i64,
    readout_seconds: Rational,
    reference_fraction: Rational,
    scan_direction: Scan,
    operation: Operation,
    require_full_coverage: bool,
    frames: Vec<FrameMotion>,
}
fn write_associated(
    path: &Path,
    r: &kernel::ResultFrame,
    sp: SequencePackageSpec,
    frame: i64,
) -> Result<(), String> {
    use exr::{meta::attribute::Chromaticities, prelude::*};
    let (p, w) = crate::color::managed::chroma(sp.gamut);
    let xy = |v: [f64; 2]| Vec2(v[0] as f32, v[1] as f32);
    let mut at = LayerAttributes::named("verified-calibrated-rolling-scan-picture");
    at.white_luminance = Some(sp.reference_white_nits as f32);
    at.adopted_neutral = Some(xy(w));
    at.comments=Some(Text::from("Reviewed calibrated rolling line-center piecewise-affine area reconstruction. Associated FLOAT32 scene-linear RGBA. No inferred motion, within-line exposure recovery or display transform."));
    let ci = [
        "lin_rec709_scene",
        "lin_rec2020_scene",
        "lin_p3d65_scene",
        "lin_ap1_scene",
        "lin_ap0_scene",
    ]
    .get(sp.gamut)
    .ok_or("rolling scan unsupported working gamut")?;
    for (k, v) in [("kimoAlphaMode", "associated"), ("colorInteropID", *ci)] {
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
    let (width, height) = (sp.width as usize, sp.height as usize);
    let layer = Layer::new(
        (width, height),
        at,
        Encoding::SMALL_FAST_LOSSLESS,
        SpecificChannels::rgba(|q: Vec2<usize>| {
            if q.x() % 64 == 0 && q.y() % 16 == 0 {
                crate::guard::check();
            }
            let v = &r.associated[4 * (q.y() * width + q.x())..][..4];
            (v[0], v[1], v[2], v[3])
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
        .is_none_or(|v| !(1..=120).contains(&v.len()))
    {
        return Err("rolling scan requires 1..120 exact ordered authored frame motions".into());
    }
    let req = Request::deserialize(a).map_err(|e| format!("rolling scan request: {e}"))?;
    if !req.directory.is_absolute() || !req.dest_dir.is_absolute() {
        return Err("rolling scan requires absolute source and new destination paths".into());
    }
    let source = ReviewedPlateSequence::open_insert(&req.directory, &req.manifest_sha256)?;
    let sp = source.spec();
    if (req.rate_num, req.rate_den) != (sp.rate_num, sp.rate_den)
        || req.frames.len() != sp.frame_count
    {
        return Err(
            "rolling scan exact authored frame count or rational source clock mismatch".into(),
        );
    }
    let timing = roll::Timing::new(
        req.rate_num,
        req.rate_den,
        req.readout_seconds.ratio(),
        req.reference_fraction.ratio(),
        req.scan_direction.native(),
    )?;
    let (w, h) = (sp.width as usize, sp.height as usize);
    if w.checked_mul(h)
        .filter(|n| *n <= roll::MAX_ROLLING_PIXELS)
        .and_then(|n| n.checked_mul(sp.frame_count))
        .is_none_or(|n| {
            n > TOTAL_TEXELS || n as u64 > crate::resource_limits::current().max_samples
        })
    {
        return Err("rolling scan reviewed source texel-frame budget exceeded".into());
    }
    // Verify the entire requested row topology before any output staging;
    // linear per-frame plan count does not enter a general mesh-pair search.
    crate::resource_limits::reserve(
        (h + 2)
            .checked_mul(sp.frame_count)
            .and_then(|n| n.checked_mul(192))
            .ok_or("rolling scan plan memory overflow")?,
    )?;
    let mut plans = Vec::with_capacity(sp.frame_count);
    let mut preflight = 0usize;
    for (i, m) in req.frames.iter().enumerate() {
        crate::guard::check();
        if m.source_frame != sp.first_frame + i as i64 {
            return Err("rolling scan exact ordered source frame identity mismatch".into());
        }
        let p = roll::plan(
            w,
            h,
            timing,
            roll::Motion {
                velocity: m.velocity_px_per_second,
                acceleration: m.acceleration_px_per_second2,
            },
            req.operation.native(),
        )
        .map_err(|e| format!("rolling scan frame {}: {e}", m.source_frame))?;
        preflight = preflight
            .checked_add(p.topology_work())
            .filter(|n| *n <= TOTAL_WORK)
            .ok_or("rolling scan aggregate topology work exceeded")?;
        plans.push(p);
    }
    source.verify_originals()?;
    let mut package = OutputSequence::new_associated(&req.dest_dir, sp)?;
    let mut rows = Vec::new();
    let mut work = 0usize;
    for (m, p) in req.frames.iter().zip(&plans) {
        crate::guard::check();
        let f = source.insert_checkout(m.source_frame)?;
        let sha = hash_frame(&f);
        let r = roll::raster_rolling(p, w, h, &f.d, req.require_full_coverage, TOTAL_WORK - work)
            .map_err(|e| format!("rolling scan frame {}: {e}", m.source_frame))?;
        drop(f);
        work = work
            .checked_add(r.work)
            .filter(|n| *n <= TOTAL_WORK)
            .ok_or("rolling scan aggregate analytic work exceeded")?;
        let expected = decoded_digest(&r.associated)?;
        let path = package.frame_path(m.source_frame)?;
        write_associated(&path, &r, sp, m.source_frame)?;
        let marks=p.landmarks.iter().map(|v|json!({"observed_row_y":v.observed_row_y,"relative_time_seconds":v.relative_time_seconds,
            "ideal_row_y":v.ideal_row_y,"ideal_x_offset":v.ideal_x_offset})).collect::<Vec<_>>();
        rows.push(json!({"source_frame":m.source_frame,"source_straight_rgba_f32le_sha256":sha,"output_straight_rgba_f32le_sha256":expected,
            "original_line_knots":p.knots,"rendered_strip_count":p.strip_count(),"min_rectification_vertical_scale":p.min_vertical_scale,
            "max_rectification_vertical_scale":p.max_vertical_scale,"max_rectification_horizontal_shear":p.max_horizontal_shear,
            "max_forward_inverse_roundtrip_px":p.max_inverse_roundtrip_error_px,"calibrated_line_landmarks":marks,
            "integrated_geometric_area":r.visible_area,"max_independent_boundary_area_error":r.max_closure,
            "full_geometry_pixels":r.full,"partial_geometry_pixels":r.partial,"unsupported_geometry_pixels":w*h-r.full-r.partial,
            "analytic_work":r.work}));
        drop(r);
        package.record_frame(m.source_frame, Some(&expected))?;
    }
    let receipt=package.finish_checked(json!({"profile":"reviewed_rational_rolling_scanline_area_map_v1","source":source.provenance(),
        "authored":req,"raster_spec":sp,"frame_metrics":rows,"aggregate_analytic_work":work,
        "timing":"exact rational source readout and reference; instantaneous line-center projected quadratic displacement with explicit affine extension between observed line-center knots and raster edges",
        "sampling":"exact associated bilinear area reconstruction in clipped affine strips, independent directed exterior Green integral per pixel. Neutral still uses area reconstruction, not point-sample identity.",
        "scope":"Explicit authored projected planar translation and line timing only. No guessed flow, source motion estimation, within-line exposure restoration, unseen content, arbitrary 3D/parallax or display transform."}),
        ||source.verify_originals())?;
    Ok(
        json!({"published":true,"profile":"reviewed_rational_rolling_scanline_area_map_v1","receipt":receipt,"frame_metrics":rows,
        "aggregate_analytic_work":work,"alpha_mode":"associated"}),
    )
}
pub(super) fn command() -> Command {
    let ratio = json!({"type":"object","additionalProperties":false,"required":["num","den"],"properties":{
        "num":{"type":"integer","minimum":0,"maximum":100000000},"den":{"type":"integer","minimum":1,"maximum":100000000}}});
    let vec2 = json!({"type":"array","minItems":2,"maxItems":2,"items":{"type":"number","minimum":-1e8,"maximum":1e8}});
    Command{name:"warp_verified_rolling_scan_sequence",mutates:false,
        description:"Rectify a reviewed rolling-scan plate or match its calibrated skew on global-shutter inserts. Explicit rational readout/reference and authored per-frame projected velocity/acceleration; monotone every-line piecewise-affine mapping and inverse, exact associated bilinear area integration with independent geometric support audit and optional full-coverage refusal. Verified ordinary FLOAT32 EXR turnover, no inferred motion, within-line deblur, parallax or invented detail.",
        schema:obj(vec![("directory",s("Absolute reviewed scene-linear source EXR package")),("manifest_sha256",s("Full SHA256 of exact manifest.json")),
            ("dest_dir",s("Absolute new output package directory")),("rate_num",json!({"type":"integer","minimum":1})),("rate_den",json!({"type":"integer","minimum":1})),
            ("readout_seconds",ratio.clone()),("reference_fraction",ratio),
            ("scan_direction",json!({"type":"string","enum":["top_to_bottom","bottom_to_top"]})),
            ("operation",json!({"type":"string","enum":["rectify","matchback"]})),("require_full_coverage",json!({"type":"boolean"})),
            ("frames",json!({"type":"array","minItems":1,"maxItems":120,"items":{"type":"object","additionalProperties":false,
                "required":["source_frame","velocity_px_per_second","acceleration_px_per_second2"],
                "properties":{"source_frame":{"type":"integer","minimum":0,"maximum":999999},
                    "velocity_px_per_second":vec2,"acceleration_px_per_second2":vec2}}}))],
            &["directory","manifest_sha256","dest_dir","rate_num","rate_den","readout_seconds","reference_fraction","scan_direction",
              "operation","require_full_coverage","frames"]),
        run:|_,a|run(a)}
}
