//! Explicit transparent scene-linear full-float image sequence delivery.
//! Uses the actual native compositor and preserves associated radiance.
//! This is not the old `export_format` RGBA8-to-EXR pipe.
use super::{kit::*, verified_project_package as publish};
use crate::{effects::Frame, model::Project, render};
use exr::prelude::*;
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    result::Result,
    sync::atomic::{AtomicU64, Ordering},
};

const MAX_FRAMES: usize = 4096;
const MAX_FRAME_INDEX: usize = 1_000_000;
const MAX_RAW_BYTES: u64 = 64 << 30;
static NEXT: AtomicU64 = AtomicU64::new(0);

#[derive(Clone, Copy, PartialEq, Eq)]
enum Alpha {
    Associated,
    Straight,
}
impl Alpha {
    fn parse(a: &Value) -> Result<Self, String> {
        match str_arg(a, "alpha_mode")? {
            "associated" => Ok(Self::Associated),
            "straight" => Ok(Self::Straight),
            _ => Err("alpha_mode must be explicitly associated or straight".into()),
        }
    }
    fn name(self) -> &'static str {
        match self {
            Self::Associated => "associated",
            Self::Straight => "straight",
        }
    }
}

struct Stage {
    path: PathBuf,
    published: bool,
}
impl Stage {
    fn new(parent: &Path) -> Result<Self, String> {
        for _ in 0..64 {
            let path = parent.join(format!(
                ".kimo-float-exr-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            match fs::create_dir(&path) {
                Ok(()) => {
                    return Ok(Self {
                        path,
                        published: false,
                    })
                }
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(format!("float sequence stage: {e}")),
            }
        }
        Err("could not reserve a unique float sequence stage".into())
    }
}
impl Drop for Stage {
    fn drop(&mut self) {
        if !self.published {
            let _ = fs::remove_dir_all(&self.path);
        }
    }
}

fn integer(a: &Value, key: &str, min: usize, max: usize) -> Result<usize, String> {
    a.get(key)
        .and_then(Value::as_u64)
        .and_then(|n| usize::try_from(n).ok())
        .filter(|n| (*n >= min) && (*n <= max))
        .ok_or_else(|| format!("{key} must be an integer in {min}..={max}"))
}
fn bounds(p: &Project, a: &Value) -> Result<(usize, usize), String> {
    if !p.color_pipeline.enabled || p.color_pipeline.is_reference_display_master() || !p.v10() {
        return Err("float EXR sequence requires current-quality managed scene-linear compositing (no display-linear master)".into());
    }
    p.color_pipeline.validate()?;
    let first = integer(a, "start_frame", 0, MAX_FRAME_INDEX - 1)?;
    let count = integer(a, "frame_count", 1, MAX_FRAMES)?;
    let end = first
        .checked_add(count)
        .filter(|n| *n <= MAX_FRAME_INDEX)
        .ok_or("float sequence frame index exceeds bound")?;
    let duration = p.duration();
    if !p.fps.is_finite()
        || p.fps <= 0.
        || !duration.is_finite()
        || ((end - 1) as f64 / p.fps) >= duration
    {
        return Err("every requested zero-based frame sample must be inside the timeline; no silent range clamp".into());
    }
    let pixels = u64::from(p.width)
        .checked_mul(u64::from(p.height))
        .filter(|n| *n > 0 && *n <= crate::resource_limits::current().max_pixels)
        .ok_or("float sequence exceeds max_pixels or empty canvas")?;
    if p.width > 8192 || p.height > 8192 {
        return Err("float EXR sequence supports at most 8192 pixels per axis".into());
    }
    let raw = pixels
        .checked_mul(16)
        .and_then(|n| n.checked_add(1 << 20))
        .and_then(|n| n.checked_mul(count as u64))
        .ok_or("float sequence byte count overflow")?;
    if raw > MAX_RAW_BYTES {
        return Err("float EXR sequence exceeds 64 GiB estimated uncompressed raster/metadata budget; export smaller ranges".into());
    }
    Ok((first, count))
}

/// The native transparent compositor's output is associated. Preserve it
/// exactly, including signed/HDR RGB and additive zero-alpha radiance. If
/// the caller requests straight, never silently drop unrepresentable light.
fn alpha_contract(frame: &mut Frame, alpha: Alpha) -> Result<(), String> {
    crate::color::frame::validate(frame)?;
    if alpha == Alpha::Associated {
        return Ok(());
    }
    for (i, px) in frame.d.chunks_exact_mut(4).enumerate() {
        if i % 65536 == 0 {
            crate::guard::check()
        }
        let a = px[3];
        if a == 0. {
            if px[..3] != [0.; 3] {
                return Err("straight EXR cannot represent nonzero associated emission at zero alpha; choose associated".into());
            }
        } else if a != 1. {
            for c in &mut px[..3] {
                let q = f64::from(*c) / f64::from(a);
                if !q.is_finite() || q.abs() > f64::from(f32::MAX) {
                    return Err(
                        "float EXR straight-alpha conversion overflow; choose associated".into(),
                    );
                }
                *c = q as f32;
            }
        }
    }
    Ok(())
}
fn write_frame(
    path: &Path,
    frame: &Frame,
    p: &Project,
    alpha: Alpha,
    index: usize,
    shutter: Option<&render::host_shutter::Plan>,
    media: Option<&render::host_shutter::Media>,
) -> Result<(), String> {
    let q = &p.color_pipeline;
    let (primaries, white) = crate::color::managed::chroma(q.working_gamut);
    let xy = |v: [f64; 2]| Vec2(v[0] as f32, v[1] as f32);
    let mut attributes = LayerAttributes::named("kimo-scene-linear-sequence");
    attributes.white_luminance = Some(q.reference_white as f32);
    attributes.adopted_neutral = Some(xy(white));
    attributes.comments=Some(Text::from(format!("Kimo native transparent working scene-linear FLOAT RGBA; {} alpha; no display/output transform; reference white is caller-declared, not measured.",alpha.name()).as_str()));
    attributes.other.insert(
        Text::from("kimoAlphaMode"),
        AttributeValue::Text(Text::from(alpha.name())),
    );
    if let Some(plan)=shutter {
        attributes.other.insert(Text::from("kimoOutputFrame"),AttributeValue::I32(index as i32));
        attributes.other.insert(Text::from("kimoOutputSeconds"),AttributeValue::F64(plan.time(index)));
        attributes.other.insert(Text::from("kimoOutputRateNumerator"),AttributeValue::I32(plan.output_rate.num as i32));
        attributes.other.insert(Text::from("kimoOutputRateDenominator"),AttributeValue::I32(plan.output_rate.den as i32));
        attributes.other.insert(Text::from("kimoHostShutterSamples"),AttributeValue::Text(Text::from(plan.frame_metadata(index,media)?.to_string().as_str())));
    } else {
        attributes.other.insert(
            Text::from("kimoTimelineFrame"),
            AttributeValue::I32(index as i32),
        );
        attributes.other.insert(
            Text::from("kimoTimelineSeconds"),
            AttributeValue::F64(index as f64 / p.fps),
        );
    }
    attributes
        .other
        .insert(Text::from("kimoProjectFps"), AttributeValue::F64(p.fps));
    // Each codec block is small and the writer runs serially, independently
    // of host Rayon defaults. Check cancellation during pixel extraction.
    let layer = Layer::new(
        (frame.w, frame.h),
        attributes,
        Encoding::SMALL_FAST_LOSSLESS,
        SpecificChannels::rgba(|pos: Vec2<usize>| {
            if pos.x() % 64 == 0 && pos.y() % 16 == 0 {
                crate::guard::check()
            }
            let i = (pos.y() * frame.w + pos.x()) * 4;
            (frame.d[i], frame.d[i + 1], frame.d[i + 2], frame.d[i + 3])
        }),
    );
    let mut image = Image::from_layer(layer);
    image.attributes.chromaticities = Some(exr::meta::attribute::Chromaticities {
        red: xy(primaries[0]),
        green: xy(primaries[1]),
        blue: xy(primaries[2]),
        white: xy(white),
    });
    // Full-float sample type is determined by the f32 tuple, PIZ is lossless.
    // Stage contains only generated outputs, never a user/master file.
    image
        .write()
        .non_parallel()
        .to_file(path)
        .map_err(|e| format!("write native float EXR: {e}"))?;
    // Windows FlushFileBuffers requires a writable handle. This only
    // reopens our own newly written staging frame, never a caller input.
    fs::OpenOptions::new()
        .write(true)
        .open(path)
        .and_then(|f| f.sync_all())
        .map_err(|e| format!("sync float EXR: {e}"))
}

fn run(s: &mut Session, a: &Value) -> Result<Value, String> {
    if !cfg!(any(target_os = "linux", windows)) {
        return Err(
            "atomic no-replace float EXR sequence publication currently supports Windows/Linux"
                .into(),
        );
    }
    let p = &s.project;
    let alpha = Alpha::parse(a)?;
    let (first, count) = bounds(p, a)?;
    let shutter=a.get("host_shutter").map(|v|render::host_shutter::Plan::parse(p,v,first,count)).transpose()?;
    let project_binding=shutter.as_ref().map(|_|render::host_shutter::project_sha(p)).transpose()?;
    let output_fps=shutter.as_ref().map_or(p.fps,|plan|plan.fps());
    let dest = publish::destination(str_arg(a, "dest_dir")?)
        .map_err(|e| format!("float EXR sequence destination: {e}"))?;
    let parent = dest
        .parent()
        .ok_or("float sequence destination parent missing")?;
    // No final directory exists until every actual frame and manifest is
    // complete, synced and hashed. Reuse established no-replace Linux and
    // Windows publisher; never silently replace an existing destination.
    let mut stage = Stage::new(parent)?;
    let media=if let Some(plan)=&shutter{render::host_shutter::Media::prepare(p,plan,&stage.path)?}else{None};
    let media_evidence=media.as_ref().map(|m|m.metadata());
    let mut cache = render::Cache::new_export();
    let mut records = Vec::with_capacity(count);
    let mut bytes = 0u64;
    for index in first..first + count {
        crate::guard::check();
        let t = shutter.as_ref().map_or(index as f64 / p.fps,|plan|plan.time(index));
        let mut frame = if let Some(plan)=&shutter {
            render::host_shutter::render(p,plan,index,media.as_ref())?
        } else {
            render::prepare_at(p, &mut cache, Some(t))?;
            render::render_frame_opts(p, t, &cache, true)?
        };
        if (frame.w, frame.h) != (p.width as usize, p.height as usize) {
            return Err("float EXR renderer returned a different canvas".into());
        }
        alpha_contract(&mut frame, alpha)?;
        let filename = format!("frame_{index:08}.exr");
        let path = stage.path.join(&filename);
        let block_scratch = 256usize * 256 * 16 * 8;
        crate::resource_limits::reserve(block_scratch)?;
        write_frame(&path, &frame, p, alpha, index, shutter.as_ref(), media.as_ref())?;
        crate::effects::recycle(std::mem::take(&mut frame.d));
        let hash = crate::proxy::fingerprint(&path)?;
        bytes = bytes
            .checked_add(hash.stamp.bytes)
            .filter(|v| *v <= MAX_RAW_BYTES)
            .ok_or("float sequence output exceeded byte cap")?;
        let mut record=json!({"frame":index,"time_seconds":t,"file":filename,"bytes":hash.stamp.bytes,"sha256":hash.sha256});
        if let Some(plan)=&shutter {record["host_samples"]=plan.frame_metadata(index,media.as_ref())?;}
        records.push(record);
    }
    // Private verified source snapshots must not become deliverables.
    if let Some(media)=media{media.remove_inputs()?;}
    let mut manifest = json!({"format":"kimo_scene_linear_exr_sequence_v1","width":p.width,"height":p.height,
        "start_frame":first,"frame_count":count,"end_frame_exclusive":first+count,"fps":p.fps,
        "frame_clock":"zero-based timeline frame / exact project fps value","working_gamut":p.color_pipeline.working_gamut,
        "reference_white_nits":p.color_pipeline.reference_white,"reference_white_measured":false,
        "working_domain":"scene_linear","sample_type":"FLOAT32","alpha_mode":alpha.name(),
        "transparent_canvas":true,"output_transform_applied":false,"audio":false,"codec":"PIZ lossless",
        "source_policy":"original export mode; existing media pins enforced by native rendering; unpinned sources not certified",
        "frames":records});
    if let Some(plan)=&shutter {
        manifest["format"]=json!("kimo_scene_linear_host_shutter_exr_sequence_v1");
        manifest["fps"]=json!(output_fps);
        manifest["frame_clock"]=json!("zero-based output frame / exact output rational rate; project grid recorded separately");
        manifest["host_shutter"]=plan.metadata();
        manifest["source_project_sha256"]=json!(project_binding);
        manifest["native_media_sources"]=media_evidence.unwrap_or_else(||json!([]));
        manifest["source_policy"]=json!("strict private verified RGB16 native ordinal snapshots or audited procedural sources; no proxy, no missing-frame clamp or frame-rate interpolation");
    }
    let manifest_path = stage.path.join("manifest.json");
    let encoded = serde_json::to_vec_pretty(&manifest).map_err(|e| e.to_string())?;
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&manifest_path)
        .map_err(|e| e.to_string())?;
    file.write_all(&encoded)
        .and_then(|_| file.sync_all())
        .map_err(|e| e.to_string())?;
    drop(file);
    let manifest_hash = crate::proxy::fingerprint(&manifest_path)?;
    crate::guard::check();
    publish::sync_dir(&stage.path)?;
    crate::render::original_vfr::verify_used(p)?;
    crate::ext::flat_exr_aux::verify_crypto_project(p)?;
    crate::guard::check();
    publish::publish(&stage.path, &dest)?;
    stage.published = true;
    // As in verified package publication, a post-commit directory sync
    // failure must not be reported as an uncommitted/retryable export.
    let parent_synced = cfg!(unix) && publish::sync_dir(parent).is_ok();
    let mut result=json!({"directory":dest,"manifest":dest.join("manifest.json"),"manifest_sha256":manifest_hash.sha256,
        "start_frame":first,"frame_count":count,"end_frame_exclusive":first+count,"fps":output_fps,
        "width":p.width,"height":p.height,"alpha_mode":alpha.name(),"sample_type":"FLOAT32",
        "working_gamut":p.color_pipeline.working_gamut,"working_domain":"scene_linear","transparent_canvas":true,
        "output_transform_applied":false,"image_bytes":bytes,"parent_directory_synced":parent_synced,"audio":false});
    if let Some(plan)=&shutter {result["host_shutter"]=plan.metadata();result["source_project_sha256"]=json!(project_binding);}
    Ok(result)
}

pub fn commands() -> Vec<Command> {
    vec![Command{
    name:"export_scene_linear_exr_sequence",
    description:"Export transparent native scene-linear FLOAT32 EXR frames with explicit alpha and an atomic hashed manifest. Optional host_shutter integrates the admitted high-rate procedural/verified RGB16 shot on a lower exact output grid; start_frame then addresses output ordinals. No view transform or 8-bit pipe; signed HDR retained. Windows/Linux, new directory only.",
    mutates:false,
    schema:obj(vec![("dest_dir",s("explicit absolute new image-sequence directory; existing parent")),
        ("start_frame",json!({"type":"integer","minimum":0,"maximum":MAX_FRAME_INDEX-1})),
        ("frame_count",json!({"type":"integer","minimum":1,"maximum":MAX_FRAMES})),
        ("alpha_mode",json!({"type":"string","enum":["associated","straight"]})),
        ("host_shutter",json!({"type":"object","additionalProperties":false,"description":"Opt-in whole-host exposure; project must be strict managed shot at exact 2..8x output cadence; native media only pinned same-rate full-range RGB16 PNG MOV, explicit linear Rec709. No nested/temporal/history or existing shutter. Output indices replace timeline indices.","properties":{"output_rate":{"type":"object","additionalProperties":false,"properties":{"num":{"type":"integer","minimum":1},"den":{"type":"integer","minimum":1}},"required":["num","den"]},"open_cells":{"type":"integer","minimum":0,"maximum":6},"length_cells":{"type":"integer","minimum":2,"maximum":8},"curve":{"type":"string","enum":["box","triangle"]}},"required":["output_rate","open_cells","length_cells","curve"]}))],
        &["dest_dir","start_frame","frame_count","alpha_mode"]),run,
}]
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn straight_conversion_does_not_discard_emission_or_clamp_hdr() {
        let mut f = Frame {
            w: 2,
            h: 1,
            d: vec![2., -0.125, 0.75, 0.25, 0., 0., 0., 0.],
        };
        alpha_contract(&mut f, Alpha::Straight).unwrap();
        assert_eq!(f.d, vec![8., -0.5, 3., 0.25, 0., 0., 0., 0.]);
        let mut f = Frame {
            w: 1,
            h: 1,
            d: vec![2., -0.125, 0., 0.],
        };
        let bits = f.d.clone();
        alpha_contract(&mut f, Alpha::Associated).unwrap();
        assert_eq!(f.d, bits);
        assert!(alpha_contract(&mut f, Alpha::Straight)
            .unwrap_err()
            .contains("emission"));
        let mut f = Frame {
            w: 1,
            h: 1,
            d: vec![f32::MAX, 0., 0., 0.5],
        };
        assert!(alpha_contract(&mut f, Alpha::Straight)
            .unwrap_err()
            .contains("overflow"));
    }
}
