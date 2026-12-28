//! Explicit scene-linear shadow plate handoff. Never treat data RGB as a color image.
use super::kit::*;
use crate::{
    effects::Frame,
    threed::{
        scene::Scene,
        shadow_catcher::{self, Options},
    },
};
use serde::{Deserialize, Serialize};
use std::path::Path;

#[derive(Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Alpha {
    Straight,
    Associated,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Plate {
    path: String,
    camera_registered: bool,
    alpha_mode: Alpha,
}
fn read<T: serde::de::DeserializeOwned>(a: &Value, k: &str) -> Result<T, String> {
    T::deserialize(
        a.get(k)
            .ok_or_else(|| crate::errors::arg_err(a, k, "value"))?,
    )
    .map_err(|e| format!("{k}: {e}"))
}
fn load_plate(p: &Plate, w: usize, h: usize, gamut: usize, white: f64, joint: bool) -> Result<Frame, String> {
    if !p.camera_registered {
        return Err("invalid_registration: assert the plate is already matched to scene.camera (undistorted pinhole, centered square pixels, no reframe)".into());
    }
    if !p.path.to_ascii_lowercase().ends_with(".exr") {
        return Err("invalid_registration: full-frame float32 RGBA EXR plate required".into());
    }
    // Registration and color metadata are verified by the bounded one-part EXR
    // loader. Keep storage values raw regardless of declared association:
    // T*(A*RGB) == A*(T*RGB), so unassociation would only lose precision or
    // discard associated RGB at A=0. Output explicitly preserves the input mode.
    if joint {
        crate::color::exr_channels::registered_composite_plate(Path::new(&p.path), (w,h), gamut, white, matches!(p.alpha_mode, Alpha::Associated))
    } else {
        crate::color::exr_channels::registered_shadow_plate(Path::new(&p.path), (w, h), gamut, white, matches!(p.alpha_mode, Alpha::Associated))
    }
}
fn write_exr(
    frame: &Frame,
    path: &str,
    gamut: usize,
    white: f64,
    plate: Option<&Plate>,
) -> Result<(), String> {
    use exr::{meta::attribute::Chromaticities, prelude::*};
    crate::color::frame::validate(frame)?;
    let mut attributes = LayerAttributes::named(if plate.is_some() {
        "shadowed-plate"
    } else {
        "shadow-transfer"
    });
    let (p, w) = crate::color::managed::chroma(gamut);
    let xy = |p: [f64; 2]| Vec2(p[0] as f32, p[1] as f32);
    if let Some(plate) = plate {
        attributes.white_luminance = Some(white as f32);
        attributes.adopted_neutral = Some(xy(w));
        let alpha = match plate.alpha_mode {
            Alpha::Straight => "straight",
            Alpha::Associated => "associated",
        };
        attributes.comments=Some(Text::from(format!("Scene-linear shadowed plate, {alpha} alpha storage preserved; gamut_id={gamut}; no color or display transform").as_str()));
    } else {
        attributes.comments=Some(Text::from(format!("DATA: dimensionless RGB shadow multipliers in gamut_id={gamut}; multiply matching scene-linear plate RGB, A=1, no color transform").as_str()));
    }
    let layer = Layer::new(
        (frame.w, frame.h),
        attributes,
        Encoding::SMALL_FAST_LOSSLESS,
        SpecificChannels::rgba(|pos: Vec2<usize>| {
            let i = (pos.y() * frame.w + pos.x()) * 4;
            (frame.d[i], frame.d[i + 1], frame.d[i + 2], frame.d[i + 3])
        }),
    );
    let mut image = Image::from_layer(layer);
    if plate.is_some() {
        image.attributes.chromaticities = Some(Chromaticities {
            red: xy(p[0]),
            green: xy(p[1]),
            blue: xy(p[2]),
            white: xy(w),
        });
    }
    // The ratio channels are data, not a transformable color image, so no
    // chromaticities or white-luminance tag on the transfer-only artifact.
    image
        .write()
        .non_parallel()
        .to_file(path)
        .map_err(|e| e.to_string())
}
/// Finished opaque picture, not independently resolved foreground coverage
/// or shadow-transfer data. Ordinary still/verified EXR sequence consumers
/// can ingest this lossless scene-linear picture without a utility transform.
fn write_composite(frame: &Frame, path: &str, gamut: usize, white: f64, clock: Option<(i64,i64,i64)>, calibrated_lens:bool) -> Result<(), String> {
    use exr::{meta::attribute::Chromaticities, prelude::*};
    crate::color::frame::validate(frame)?;
    let (p,w) = crate::color::managed::chroma(gamut);
    let xy = |q: [f64;2]| Vec2(q[0] as f32,q[1] as f32);
    let mut attributes = LayerAttributes::named("registered-cg-plate-composite");
    attributes.white_luminance = Some(white as f32);
    attributes.adopted_neutral = Some(xy(w));
    attributes.comments = Some(Text::from("Finished scene-linear opaque CG/plate picture; shared pinhole pixel samples, explicit finite planar receiver/holdout and actual direct shadows, resolved jointly; original plate pixel constant per subpixel. Straight RGBA, A=1; not independent CG coverage/depth or shadow-transfer data."));
    attributes.other.insert(Text::from("kimoAlphaMode"), AttributeValue::Text(Text::from("straight")));
    if let Some((frame,rate_num,rate_den))=clock {
        attributes.comments=Some(Text::from("Finished scene-linear opaque registered CG shot picture; per-frame matched pinhole frozen across actual animated geometry/light shutter taps. Joint foreground/receiver sample resolve, plate RGB constant within the authored exposure. Straight RGBA, A=1. Exact verified sequence frame clock, no view/tone transform."));
        if calibrated_lens{
            attributes.comments=Some(Text::from("Finished scene-linear opaque registered CG shot picture; certified Brown-Conrady inverse rays in the original still-distorted plate raster, per-frame camera pose frozen across actual animated geometry/light shutter taps. Joint foreground/receiver sample resolve, original plate RGB never resampled. Straight RGBA, A=1. Exact verified sequence frame clock, no view/tone transform."));
        }
        let color_id=["lin_rec709_scene","lin_rec2020_scene","lin_p3d65_scene","lin_ap1_scene","lin_ap0_scene"].get(gamut).ok_or("registered shot requires supported canonical scene-linear ColorInteropID")?;
        attributes.other.insert(Text::from("colorInteropID"),AttributeValue::Text(Text::from(*color_id)));
        attributes.other.insert(Text::from("kimoPlateFrame"),AttributeValue::I32(i32::try_from(frame).map_err(|e|e.to_string())?));
        attributes.other.insert(Text::from("kimoPlateRateNum"),AttributeValue::I32(i32::try_from(rate_num).map_err(|e|e.to_string())?));
        attributes.other.insert(Text::from("kimoPlateRateDen"),AttributeValue::I32(i32::try_from(rate_den).map_err(|e|e.to_string())?));
    }
    let layer = Layer::new(
        (frame.w, frame.h),
        attributes,
        Encoding::SMALL_FAST_LOSSLESS,
        SpecificChannels::rgba(|pos: Vec2<usize>| {
            let i = (pos.y() * frame.w + pos.x()) * 4;
            (frame.d[i], frame.d[i+1], frame.d[i+2], frame.d[i+3])
        }),
    );
    let mut image = Image::from_layer(layer);
    image.attributes.chromaticities = Some(Chromaticities {
        red: xy(p[0]), green: xy(p[1]), blue: xy(p[2]), white: xy(w),
    });
    image.write().non_parallel().to_file(path).map_err(|e| e.to_string())
}
/// Shared typed transient area-emitter schema for native ray beauty and
/// the matched pinhole catcher; the stored scene Light enum is unchanged.
pub(super) fn area_light_array_schema() -> Value {
    let v = |description: &str| json!({"type":"array","items":{"type":"number"},"minItems":3,"maxItems":3,"description":description});
    json!({"type":"array","maxItems":16,"items":{"type":"object","properties":{
        "center":v("world-space center in scene units"),"normal":v("one-sided emitted outward world normal"),
        "u_axis":v("perpendicular rectangle width axis"),"half_size":{"type":"array","items":{"type":"number","exclusiveMinimum":0},"minItems":2,"maxItems":2},
        "radiance":v("uniform emitted working-linear RGB radiance; not point intensity"),
        "samples_per_axis":{"type":"integer","enum":[2,4,8,16,32]}},
        "required":["center","normal","u_axis","half_size","radiance","samples_per_axis"],"additionalProperties":false}})
}
pub fn commands() -> Vec<Command> {
    vec![Command{
    name:"render_scene3d_shadow_catcher",
    description:"Render a camera-registered planar shadow catcher from native opaque 3D geometry. The output is lossless float32 EXR RGB transmittance, or a matching scene-linear RGBA plate multiplied by it. Explicit finite one-sided rectangular receiver; all scene nodes are opaque two-sided casters. Weighted directional and inverse-square point irradiance, unoccluded RGB ambient, optional directional sun angular radius (8/32/128 solid-angle rays), explicit one-sided finite rectangular area emitters (source area and cosine, actual segmented occlusion, bounded sample grids), fixed 1/2/4 pixel grid per axis. No inferred tracking, GI, reflection, transparency or foreground beauty merge. Light/plate basis must match declared gamut_id; full-frame F32 EXR, explicit camera_registered assertion and alpha_mode required for optional plate. Atomic new file only.",
    mutates:false,
    schema:obj(vec![
        ("scene",json!({"type":"object"})),("options",json!({"type":"object","properties":{"receiver":{"type":"object"},"ambient_irradiance":{"type":"array","items":{"type":"number"},"minItems":3,"maxItems":3},"pixel_grid":{"type":"integer","enum":[1,2,4]},"suns":{"type":"array","items":{"type":"object"}},"area_lights":area_light_array_schema()},"required":["receiver","ambient_irradiance"],"additionalProperties":false})),
        ("width",json!({"type":"integer"})),("height",json!({"type":"integer"})),
        ("path",s("new output EXR")),("gamut_id",json!({"type":"integer"})),
        ("reference_white_nits",json!({"type":"number"})),
        ("plate",json!({"type":"object"}))
    ],&["scene","options","width","height","path","gamut_id","reference_white_nits"]),
    run:|_,a|{
        let scene:Scene=read(a,"scene")?;let options:Options=read(a,"options")?;
        let w:usize=read(a,"width")?;let h:usize=read(a,"height")?;
        let path=str_arg(a,"path")?;
        let gamut:usize=read(a,"gamut_id")?;let white:f64=read(a,"reference_white_nits")?;
        if !path.to_ascii_lowercase().ends_with(".exr")||gamut>7||!white.is_finite()||!(1. ..=10000.).contains(&white){
            return Err("new EXR output, gamut_id 0..7, reference_white_nits 1..10000 required".into());
        }
        let plate:Option<Plate>=if a.get("plate").is_some(){Some(read(a,"plate")?)}else{None};
        // Path collision check occurs before geometry/render inside staged writer.
        crate::render::staged_output::publish_new(path,|draft|{
            let result=shadow_catcher::render(&scene,w,h,&options)?;
            if let Some(p)=&plate{
                let mut frame=load_plate(p,w,h,gamut,white,false)?;
                shadow_catcher::apply(&mut frame,&result.transfer)?;
                write_exr(&frame,draft,gamut,white,Some(p))?;
            }else{write_exr(&result.transfer,draft,gamut,white,None)?;}
            Ok(json!({"path":path,"size":[w,h],"gamut_id":gamut,"reference_white_nits":white,
                "mode":if plate.is_some(){"scene_linear_plate_rgb_multiplied"}else{"dimensionless_shadow_transfer"},
                "plate_alpha_mode":plate.as_ref().map(|p|p.alpha_mode),"alpha_policy":if plate.is_some(){"input alpha storage preserved"}else{"1 everywhere"},
                "receiver":"one-sided finite plane, unoccluded ambient Lambertian irradiance ratio",
                "registration":"origin-zero square-pixel camera-v2, caller asserted matched plate; no tracking or warp",
                "foreground_beauty_merged":false,"area_light_count":options.area_lights.len(),"output":"lossless float32 EXR", "stats":result.stats}))
        })
    }
},Command{
    name:"render_scene3d_registered_composite",
    description:"Integrate native static opaque CGI onto a caller-registered full-frame opaque scene-linear FLOAT32 RGBA EXR plate. Each 1/2/4-grid pinhole subpixel chooses the nearest actual native triangle or explicit finite one-sided planar receiver (receiver wins exact depth ties); actual native GGX foreground shading or planar Lambertian RGB shadow transfer uses the same geometry BVH and declared lights, then the joint scene-linear radiance is averaged once. No independently resolved foreground OVER multiplied by shadow coverage. Plate RGB held constant within its own pixel; signed/HDR storage preserved and untouched words exact. Receiver is primary holdout and shadow target, not an illumination blocker or inferred real material. Static primitive/indexed stream, ordinary untextured materials, directional/point/angular sun/finite area lights. No automatic tracking, lens, texture, mirror/glass/indirect transport, arbitrary real depth, nonplanar receiver, reflections, or real transparency. Finished picture A=1, not independent CG coverage/AOV. New output only, atomically published.",
    mutates:false,
    schema:obj(vec![
        ("scene",json!({"type":"object","description":"Explicit static native primitive or indexed stream scene with ordinary untextured opaque GGX materials and pinhole camera-v2."})),
        ("options",json!({"type":"object","properties":{
            "receiver":{"type":"object"},
            "ambient_irradiance":{"type":"array","items":{"type":"number"},"minItems":3,"maxItems":3},
            "pixel_grid":{"type":"integer","enum":[1,2,4]},
            "suns":{"type":"array","items":{"type":"object"}},
            "area_lights":area_light_array_schema()},
            "required":["receiver","ambient_irradiance"],"additionalProperties":false})),
        ("width",json!({"type":"integer"})),("height",json!({"type":"integer"})),
        ("path",s("new finished scene-linear RGBA EXR")),
        ("gamut_id",json!({"type":"integer"})),("reference_white_nits",json!({"type":"number"})),
        ("plate",json!({"type":"object","properties":{
            "path":{"type":"string"},
            "camera_registered":{"type":"boolean","const":true},
            "alpha_mode":{"type":"string","enum":["straight","associated"]}},
            "required":["path","camera_registered","alpha_mode"],"additionalProperties":false}))
    ],&["scene","options","width","height","path","gamut_id","reference_white_nits","plate"]),
    run:|_,a|{
        // No optional ignored geometry/lighting/transport fields. These
        // would change the physical interpretation of the finished picture.
        let keys=["scene","options","width","height","path","gamut_id","reference_white_nits","plate"];
        if a.as_object().is_none_or(|m|m.keys().any(|k|!keys.contains(&k.as_str()))){
            return Err("unsupported_registered_composite: unknown argument (lens, textures, animation and transport are not admitted)".into());
        }
        let scene:Scene=read(a,"scene")?;
        let options:Options=read(a,"options")?;
        let w:usize=read(a,"width")?;
        let h:usize=read(a,"height")?;
        let path=str_arg(a,"path")?;
        let gamut:usize=read(a,"gamut_id")?;
        let white:f64=read(a,"reference_white_nits")?;
        let plate:Plate=read(a,"plate")?;
        if w==0||h==0||w>4096||h>4096||(w as u64*h as u64)>crate::resource_limits::current().max_pixels{
            return Err("limit_exceeded: registered composite target 1..4096 and session max_pixels".into());
        }
        if !path.to_ascii_lowercase().ends_with(".exr")||gamut>7||!white.is_finite()||!(1. ..=10000.).contains(&white){
            return Err("new EXR output, gamut_id 0..7, reference_white_nits 1..10000 required".into());
        }
        crate::render::staged_output::publish_new(path,|draft|{
            let input=load_plate(&plate,w,h,gamut,white,true)?;
            let out=crate::threed::scene_beauty::render_registered_composite(&scene,&options,input)?;
            write_composite(&out.picture,draft,gamut,white,None,false)?;
            Ok(json!({"path":path,"size":[w,h],"gamut_id":gamut,"reference_white_nits":white,
                "mode":"scene_linear_sample_correlated_cg_plate","alpha_mode":"straight","alpha_policy":"finished opaque picture, A=1",
                "registration":"caller-asserted origin-zero centered square-pixel static pinhole plate; no tracking or warp",
                "receiver":"one-sided finite planar shadow target and primary holdout; receiver wins depth ties; not illumination blocker",
                "plate_sampling":"same authored plate pixel RGB held constant across subpixel grid",
                "foreground_beauty_merged":true,"joint_before_resolve":true,"tone_map":false,
                "output":"lossless float32 RGBA EXR","stats":out.stats}))
        })
    }
},Command{
    name:"render_scene3d_registered_composite_sequence",
    description:"Render an exact reviewed opaque scene-linear FLOAT32 EXR plate shot into a new verified timeline-ingestible EXR sequence. Explicit per_frame_frozen_pinhole or per_frame_frozen_brown_conrady registration: native authored camera rails sampled at each exact rational record frame timestamp and frozen during that already-exposed plate frame. Actual native editable articulated Skin joint LBS/DQ and sparse morph tracks, node TRS and direct light animation evaluated at 1 center or 2/4/8 rational box-shutter taps; each tap deforms one shared indexed stream per unique native rig before ray tracing (rigs cannot be optical sheets); each joint subpixel chooses nearest actual CGI or finite authored planar receiver/holdout, evaluates native GGX/actual geometric shadows, accumulates raw f64 radiance across all taps then converts to FLOAT32 once. For an original still-distorted plate, supply exact-raster calibrated_lens (static authored Brown-Conrady coefficients, focal and off-axis principal point). Reuse the globally certified f64 inverse and actual inverse Jacobian once per subpixel across the shot, no whole-picture warp or inferred calibration. Plate pixels held constant within each frame exposure. Optional photographic_proxies binds authored real nonplanar mesh receivers and foreground holdouts with exact differential real-only vs real-plus-CGI direct irradiance; real geometry wins camera depth ties and blocks virtual illumination, without double-darkening existing photographic shadows. Optional reviewed_textures binds exact SHA/byte-verified opaque TIFF base/packed metal-rough/AO/normal maps; immutable working-linear/data mip set prepared once per shot from private snapshots, actual ray UV derivatives and native tangent-frame shading per correlated sample; declared authored normal tangents required. Optional cutout_materials binds dedicated reviewed grayscale raw TIFF masks to instantiated double-sided materials: actual watertight barycentric UV level-zero nearest/bilinear threshold (solid iff mask >= cutoff) for primary, foreground shadow and receiver shadow intersections; rejected hits do not stop traversal or prune deeper geometry. Deterministic finite geometric contour, actual joint spatial/shutter resolve; optional thin_absorbers supplies reviewed index-matched pure RGB Beer-Lambert sheets in actual primary camera and direct-light segments. Optional reviewed_environment supplies a static hash-bound native scene-linear spherical light probe: exact solid-angle source-bin overlap, real unobstructed/blocked/optically attenuated directional samples for foreground GGX and cosine-correct receiver transfer; no source-plate sky or ambient recovery. No general alpha/translucency, coverage mipmaps/displacement, optical flow, inferred photographic depth, moving plate-camera shutter reconstruction or recursive transport. 1..16 contiguous reviewed frames, <=64 total taps, shared whole-shot ray/traversal and geometry budgets. Each source is privately copied with exact manifest SHA before decode; originals reverified at final publication. Canonically numbered opaque straight EXRs reopened and word-hashed, manifest.json and editable scene/animation/exposure provenance.json, atomic no-clobber new directory on Windows/Linux. Not a timeline mutation.",
    mutates:false,
    schema:obj(vec![
        ("scene",json!({"type":"object","description":"Explicit native primitive, indexed stream or editable native Skin (joint LBS/DQ and sparse morph keys) scene; opaque GGX, optional reviewed textures, authored pinhole camera-v2."})),
        ("animation",json!({"type":"object","description":"Existing native Animation: node TRS, centered per-frame camera pose and direct light tracks. Camera held frozen within each already-exposed plate frame."})),
        ("options",json!({"type":"object","properties":{
            "receiver":{"type":"object"},
            "ambient_irradiance":{"type":"array","items":{"type":"number"},"minItems":3,"maxItems":3},
            "pixel_grid":{"type":"integer","enum":[1,2,4]},
            "suns":{"type":"array","items":{"type":"object"}},
            "area_lights":area_light_array_schema()},
            "required":["ambient_irradiance"],"description":"receiver required for legacy shots and photographic_proxies.include_planar_receiver=true; forbidden for mesh-only proxy shots.","additionalProperties":false})),
        ("plate_directory",s("absolute directory with reviewed verified EXR sequence manifest.json and exact canonical original frames")),
        ("manifest_sha256",s("reviewed SHA256 of exact input manifest bytes")),
        ("registration",json!({"enum":["per_frame_frozen_pinhole","per_frame_frozen_brown_conrady"],"type":"string","description":"Each original matches the authored center-time camera. Brown-Conrady mode keeps the original distorted raster and requires static explicit calibrated_lens; pinhole forbids calibrated_lens."})),
        ("calibrated_lens",json!({"type":"object","description":"Exact original plate raster, explicit reviewed calibration and certified normalized disk. Brown-Conrady OpenCV order, top-origin pixel principal point; no refit/reframing or image resampling.",
            "properties":{
                "width":{"type":"integer","minimum":1,"maximum":4096},"height":{"type":"integer","minimum":1,"maximum":4096},
                "focal_px":{"type":"number","minimum":1,"maximum":1000000},
                "cx_px":{"type":"number"},"cy_px":{"type":"number"},
                "k1":{"type":"number","minimum":-1,"maximum":1},"k2":{"type":"number","minimum":-1,"maximum":1},
                "p1":{"type":"number","minimum":-0.2,"maximum":0.2},"p2":{"type":"number","minimum":-0.2,"maximum":0.2},
                "certified_radius":{"type":"number","minimum":0.01,"maximum":8}},
            "required":["width","height","focal_px","cx_px","cy_px","k1","k2","p1","p2","certified_radius"],"additionalProperties":false})),
        ("photographic_proxies",json!({"type":"object","description":"Explicit authored opaque real geometry in the same native scene: photographic mesh receivers (differential real-only vs real-plus-CGI directional/point/area/probe shadows) and holdouts (original plate pixels); static rigid untextured double-sided nodes, no inferred proxy data, cutouts or thin absorbing sheets in this initial profile.",
            "properties":{"include_planar_receiver":{"type":"boolean","description":"If false omit options.receiver; if true include it as an additional differential photographic receiver."},
                "nodes":{"type":"array","minItems":1,"maxItems":64,"items":{"type":"object","properties":{"node":{"type":"integer","minimum":0},"role":{"type":"string","enum":["receiver","holdout"]}},"required":["node","role"],"additionalProperties":false}}},
            "required":["include_planar_receiver","nodes"],"additionalProperties":false})),
        ("shutter",json!({"type":"object","properties":{
            "open_offset":{"type":"integer","description":"rational numerator in exact frame periods within [-denominator,0]"},
            "close_offset":{"type":"integer","description":"rational numerator in exact frame periods within [0,denominator]"},
            "denominator":{"type":"integer","minimum":1,"maximum":4096},
            "samples":{"type":"integer","enum":[1,2,4,8]}},
            "required":["open_offset","close_offset","denominator","samples"],"additionalProperties":false})),
        ("reviewed_textures",json!({"type":"array","minItems":1,"maxItems":16,"items":{"type":"object",
            "properties":{"source_path":{"type":"string","description":"Absolute reviewed original opaque TIFF"},
                "bytes":{"type":"integer","minimum":1,"maximum":536870912},
                "sha256":{"type":"string","description":"Exact reviewed original SHA256"},
                "domain":{"type":"object","description":"Native {kind:color,gamut_id,transfer} or {kind:data}"},
                "transform":{"type":"object","description":"Existing explicit UV offset, signed scale, rotation degrees"}},
            "required":["source_path","bytes","sha256","domain"],"additionalProperties":false}})),
        ("normal_tangent_contract",json!({"type":"string","const":"authored_native_uv_tangent_frame","description":"Required only when a referenced material has a normal map; caller asserts actual tangent-space UV basis, not an arbitrary placeholder."})),
        ("cutout_materials",json!({"type":"array","minItems":1,"maxItems":64,"description":"Dedicated reviewed raw-data grayscale opaque TIFF mask; actual UV contour in every native visibility ray, not fractional alpha or post mask.","items":{"type":"object","properties":{
            "material":{"type":"integer","minimum":0,"description":"Unique instantiated double_sided native material index"},
            "slot":{"type":"object","properties":{"image":{"type":"integer","minimum":0},"wrap_s":{"type":"string","enum":["repeat","mirror","clamp"]},"wrap_t":{"type":"string","enum":["repeat","mirror","clamp"]},"linear":{"type":"boolean"}},"required":["image","wrap_s","wrap_t","linear"],"additionalProperties":false},
            "cutoff":{"type":"number","exclusiveMinimum":0,"maximum":1,"description":"Solid if sampled raw mask >= cutoff at each true ray intersection"}},
            "required":["material","slot","cutoff"],"additionalProperties":false}})),
        ("thin_absorbers",json!({"type":"array","minItems":1,"maxItems":8,"description":"Pure absorbing index-matched optical sheets, no reflection or scattering. Instantiated strictly convex planar quads; black double-sided sentinel material, metallic 0, roughness 1, no PBR slots, AO/normal scales 1.","items":{"type":"object","properties":{
            "material":{"type":"integer","minimum":0},
            "normal_optical_depth":{"type":"array","items":{"type":"number","minimum":0,"maximum":64},"minItems":3,"maxItems":3,"description":"Natural-log RGB optical thickness at normal incidence"},
            "slot":{"type":"object","properties":{"image":{"type":"integer","minimum":0},"wrap_s":{"type":"string","enum":["repeat","mirror","clamp"]},"wrap_t":{"type":"string","enum":["repeat","mirror","clamp"]},"linear":{"type":"boolean"}},"required":["image","wrap_s","wrap_t","linear"],"additionalProperties":false}
            },"required":["material","normal_optical_depth"],"additionalProperties":false}})),
        ("reviewed_environment",json!({"type":"object","description":"Reviewed opaque scene-linear RGB-only EXR spherical lighting probe, not a visible camera background. Static authored world orientation; explicit matching plate color-space, chromaticities and reference white metadata.",
            "properties":{"source_path":{"type":"string","description":"Absolute reviewed original EXR"},
                "bytes":{"type":"integer","minimum":1,"maximum":536870912},"sha256":{"type":"string"},
                "projection":{"const":"cell_latlong_y_up","type":"string"},
                "rotation_degrees":{"type":"number","minimum":-360,"maximum":360},
                "polar_bins":{"type":"integer","enum":[4,8,16,32,64,128],"description":"Spherical quadrature 2r by r; whole-shot conservative ray and material-work bound includes all bins"}},
            "required":["source_path","bytes","sha256","projection","rotation_degrees","polar_bins"],"additionalProperties":false})),
        ("output_dir",s("new absolute directory; verified EXR sequence plus provenance; no overwrite")),
    ],&["scene","animation","options","plate_directory","manifest_sha256","registration","shutter","output_dir"]),
    run:run_composite_sequence
}]
}

fn run_composite_sequence(_: &mut Session,a:&Value)->Result<Value,String>{
    use crate::ext::verified_exr_sequence::{hash_frame,input_plate::ReviewedPlateSequence,output_package::OutputSequence,shot_probe::ReviewedProbe,shot_textures::{ReviewedTexture,ReviewedTextures}};
    use crate::threed::{animate::Animation,scene_beauty::{CalibratedGrid,CalibratedLens,CutoutMaterial,ThinAbsorber,PhotographicProxies,RegisteredSequenceRunner,RegisteredShutter}};
    let keys=["scene","animation","options","plate_directory","manifest_sha256","registration","shutter","output_dir","reviewed_textures","normal_tangent_contract","cutout_materials","thin_absorbers","reviewed_environment","calibrated_lens","photographic_proxies"];
    if a.as_object().is_none_or(|m|m.keys().any(|k|!keys.contains(&k.as_str()))) {
        return Err("unsupported_registered_composite_sequence: unknown argument (retime, motion camera, unreviewed texture and transport are not admitted)".into());
    }
    let registration=str_arg(a,"registration")?;
    let lens_description=match (registration,a.get("calibrated_lens")){
        ("per_frame_frozen_pinhole",None)=>None,
        ("per_frame_frozen_brown_conrady",Some(_))=>Some(read::<CalibratedLens>(a,"calibrated_lens")?),
        ("per_frame_frozen_pinhole",Some(_))=>return Err("invalid_calibrated_lens: pinhole registration forbids calibrated_lens".into()),
        ("per_frame_frozen_brown_conrady",None)=>return Err("invalid_calibrated_lens: explicit calibrated_lens required for still-distorted registration".into()),
        _=>return Err("invalid_registered_composite_sequence: explicitly register each plate to the authored center-camera pose; no moving-camera shutter reconstruction".into())
    };
    let scene:Scene=read(a,"scene")?;
    let animation:Animation=read(a,"animation")?;
    let proxies=a.get("photographic_proxies").map(|_|read::<PhotographicProxies>(a,"photographic_proxies")).transpose()?;
    let options:Options=if proxies.as_ref().is_some_and(|p|!p.include_planar_receiver){
        // The standalone catcher options type requires one plane. Omit
        // it from the actual mesh-only descriptor and provenance; this
        // syntactic placeholder is never validated/rendered by its plan.
        let mut v=a.get("options").and_then(Value::as_object).cloned().ok_or("invalid_photographic_proxy: options must be an object")?;
        if v.contains_key("receiver"){return Err("invalid_photographic_proxy: mesh-only registration forbids options.receiver".into());}
        v.insert("receiver".into(),json!({"center":[0.,0.,1.],"normal":[0.,0.,-1.],"u_axis":[1.,0.,0.],"half_size":[1.,1.]}));
        serde_json::from_value(Value::Object(v)).map_err(|e|format!("invalid photographic options: {e}"))?
    }else{read(a,"options")?};
    let shutter:RegisteredShutter=read(a,"shutter")?;
    let reviewed=ReviewedPlateSequence::open(Path::new(str_arg(a,"plate_directory")?),str_arg(a,"manifest_sha256")?)?;
    let spec=reviewed.spec();
    let reviewed_maps=if a.get("reviewed_textures").is_some(){
        Some(ReviewedTextures::new(read::<Vec<ReviewedTexture>>(a,"reviewed_textures")?)?)
    }else{None};
    let cutouts=if a.get("cutout_materials").is_some(){
        let bindings=read::<Vec<CutoutMaterial>>(a,"cutout_materials")?;
        if bindings.is_empty(){return Err("invalid_cutout_mask: nonempty cutout_materials required".into());}
        bindings
    }else{Vec::new()};
    let absorbers=if a.get("thin_absorbers").is_some(){
        let bindings=read::<Vec<ThinAbsorber>>(a,"thin_absorbers")?;
        if bindings.is_empty(){return Err("invalid_thin_absorber: nonempty thin_absorbers required".into())}
        bindings
    }else{Vec::new()};
    let reviewed_probe=a.get("reviewed_environment").map(|_|read::<ReviewedProbe>(a,"reviewed_environment")).transpose()?;
    let probe_directions=reviewed_probe.as_ref().map(ReviewedProbe::direction_bound).transpose()?.unwrap_or(0);
    let mut early_package=None;
    if reviewed_maps.is_some()||reviewed_probe.is_some()||lens_description.is_some()||proxies.is_some(){
        // Preflight all possible spherical directions and all material-role
        // work before reading any original EXR or TIFF.
        RegisteredSequenceRunner::preflight_reviewed_inputs(&scene,&animation,&options,spec.width as usize,
            spec.height as usize,spec.frame_count,shutter,reviewed_maps.as_ref().map(ReviewedTextures::len),probe_directions,lens_description.is_some(),&cutouts,&absorbers,proxies.as_ref())?;
    }
    let calibrated=match lens_description{
        Some(desc)=>Some(CalibratedGrid::prepare(desc,&scene.camera,spec.width as usize,spec.height as usize,options.pixel_grid)?),
        None=>None,
    };
    if reviewed_maps.is_some(){
        let needs_normal_basis=scene.nodes.iter().any(|n|scene.materials[n.material].normal.is_some());
        if needs_normal_basis && a.get("normal_tangent_contract").and_then(Value::as_str)!=Some("authored_native_uv_tangent_frame"){
            return Err("reviewed registered normal maps require explicit authored_native_uv_tangent_frame contract; no inferred placeholder tangent frame".into());
        }
        if !needs_normal_basis && a.get("normal_tangent_contract").is_some(){
            return Err("normal_tangent_contract is only admitted with a referenced normal map".into());
        }
        early_package=Some(OutputSequence::new(Path::new(str_arg(a,"output_dir")?),spec)?);
    }else if a.get("normal_tangent_contract").is_some(){
        return Err("normal_tangent_contract requires reviewed_textures".into());
    }else if !cutouts.is_empty(){
        return Err("invalid_cutout_mask: reviewed_textures required".into());
    }
    if reviewed_probe.is_some()&&early_package.is_none(){
        early_package=Some(OutputSequence::new(Path::new(str_arg(a,"output_dir")?),spec)?);
    }
    let prepared_probe=match reviewed_probe{
        Some(probe)=>Some(probe.prepare(early_package.as_ref().ok_or("missing private reviewed environment stage")?.stage(),spec.gamut,spec.reference_white_nits)?),
        None=>None,
    };
    let prepared=match reviewed_maps{
        Some(maps)=>Some(maps.prepare(early_package.as_ref().ok_or("missing private texture stage")?.stage(),spec.gamut)?),
        None=>None,
    };
    let mut runner=RegisteredSequenceRunner::prepare(
        &scene,&animation,&options,spec.width as usize,spec.height as usize,
        spec.first_frame,spec.frame_count,(spec.rate_num,spec.rate_den),shutter,
        prepared.as_ref().map(|p|&p.set),prepared_probe.as_ref().map(|p|&p.native),calibrated.as_ref(),&cutouts,&absorbers,proxies.as_ref(),
    )?;
    // Preserve the old untextured admission-before-output-stage order.
    let mut package=match early_package{
        Some(p)=>p,
        None=>OutputSequence::new(Path::new(str_arg(a,"output_dir")?),spec)?,
    };
    let scratch=package.stage().join("reviewed-inputs");
    std::fs::create_dir(&scratch).map_err(|e|e.to_string())?;
    let mut frame_stats=Vec::with_capacity(spec.frame_count);
    for i in 0..spec.frame_count{
        crate::guard::check();
        let frame=spec.first_frame+i as i64;
        let plate=reviewed.checkout(frame,&scratch)?;
        let out=runner.render_next(frame,plate)?;
        let digest=hash_frame(&out.picture);
        let dst=package.frame_path(frame)?;
        write_composite(&out.picture,dst.to_str().ok_or("invalid UTF-8 staged frame")?,spec.gamut,spec.reference_white_nits,Some((frame,spec.rate_num,spec.rate_den)),calibrated.is_some())?;
        drop(out.picture);
        package.record_frame(frame,Some(&digest))?;
        frame_stats.push(json!({"frame":frame,"stats":out.stats}));
    }
    std::fs::remove_dir(&scratch).map_err(|e|format!("remove private registered plate scratch before publication: {e}"))?;
    let planned=runner.planned_rays();
    let traversal=runner.traversal_work();
    let triangles=runner.compiled_triangle_samples();
    let samples=runner.samples_per_pixel();
    // Preserve original editable descriptor/animation/options and exact clock
    // as a sidecar. Only canonical EXRs + these two JSONs are published.
    let mut provenance=json!({"schema":"kimo.registered-cg-shot.1",
        "registration":registration,"camera_model":if calibrated.is_some(){"certified Brown-Conrady inverse camera in the original distorted raster, frozen per reviewed frame across exposure taps"}else{"pinhole frozen per reviewed frame across exposure taps"},
        "source":reviewed.provenance(),"scene":scene,"animation":animation,"options":options,"shutter":shutter,
        "frame_plan":runner.frames(),"time_sampling":"exact rational source frame timestamp and rational interior box-shutter midpoints, one f64 time conversion",
        "joint_before_resolve":true,"plate_sampling":"original plate pixel constant across authored frame exposure and subpixels",
        "ray_plan":planned,"actual_traversal_work":traversal,"compiled_triangle_samples":triangles,"samples_per_pixel":samples,"frame_stats":frame_stats});
    let mut texture_stats=prepared.as_ref().map(|maps|json!({
        "profile":"reviewed_opaque_native_pbr_tiff",
        "texture_count":maps.set.len(),"texture_mip_bytes":maps.set.mip_bytes(),
        "prepared_once_per_shot":true,"source_snapshot_sha_verified":true,
        "planned_texture_fetches":runner.planned_texture_fetches(),
        "charged_texture_fetches":runner.charged_texture_fetches(),
        "normal_tangent_contract":a.get("normal_tangent_contract"),
        "normal_chart_validation":"actual transformed triangle UV derivatives, tangent cos alignment >=0.95 and correct handedness; no degenerate chart",
        "texture_alpha":"opaque_only_no_cutout_or_displacement",
        "filtering":"native ray-footprint isotropic area-correct mip sampling"}));
    let cutout_stats=if cutouts.is_empty(){None}else{
        let stats=texture_stats.as_mut().ok_or("internal: missing reviewed cutout texture metadata")?;
        stats["texture_alpha"]=json!("opaque_inputs_with_explicit_geometric_cutout_contour");
        Some(json!({"profile":"reviewed_geometric_uv_cutout",
            "mask_sampling":"level_zero_nearest_or_bilinear_raw_grayscale_at_actual_barycentric_uv",
            "solid_rule":"mask >= cutoff","visibility":"same mask test on primary, foreground and receiver shadow intersections; rejected hits do not prune deeper geometry",
            "resolve":"actual joint spatial and temporal samples, one final float32 cast",
            "no_fractional_alpha_or_minification_coverage_claim":true,
            "planned_mask_texel_fetches":runner.planned_cutout_fetches(),
            "charged_mask_texel_fetches":runner.charged_cutout_fetches()}))
    };
    let sheet_stats=if absorbers.is_empty(){None}else{
        if let Some(stats)=&mut texture_stats{stats["profile"]=json!("reviewed_native_material_maps_including_optical_sheet_role");}
        let stats=json!({"profile":"pure_absorbing_index_matched_thin_sheet","law":"exp(-sum(normal_RGB_optical_depth * raw_level0_RGB_multiplier / abs(unit_direction dot geometric_normal)))","paths":"camera to nearest CG/receiver/background and bounded direct-light segments; no scattering/reflection/refraction","planned_intersection_texel_work":runner.planned_absorber_work(),"charged_intersection_texel_work":runner.charged_absorber_work()});
        provenance["thin_absorbers"]=json!(absorbers);
        provenance["thin_absorber_stats"]=stats.clone();Some(stats)
    };
    if let Some(stats)=&cutout_stats{
        provenance["cutout_materials"]=json!(cutouts);
        provenance["cutout_stats"]=stats.clone();
    }
    if let (Some(maps),Some(stats))=(&prepared,&texture_stats){
        provenance["reviewed_textures"]=json!(maps.inputs());
        provenance["texture_stats"]=stats.clone();
    }
    let probe_stats=prepared_probe.as_ref().map(|p|json!({
        "profile":"reviewed_scene_linear_spherical_lighting_only",
        "source_size":p.native.size,"polar_bins":p.native.polar_bins,
        "planned_max_directions":probe_directions,"active_directions":p.native.active_directions(),
        "spherical_radiance_integral_rgb":p.native.spherical_integral(),
        "integration":"exact original cell overlap solid angles, midpoint azimuth and cos(theta) directions; finite quadrature",
        "camera_background_from_probe":false,"receiver":if proxies.is_some(){"actual real-plus-virtual visible RGB irradiance over real-only visible RGB irradiance, original photograph preserved when ratio=1"}else{"actual visible RGB irradiance over total RGB irradiance, original photograph preserved when ratio=1"},
        "prepared_once_per_shot":true,"source_snapshot_sha_verified":true}));
    if let (Some(p),Some(stats))=(&prepared_probe,&probe_stats){
        provenance["reviewed_environment"]=json!(p.input());
        provenance["environment_stats"]=stats.clone();
    }
    let rig_stats=runner.articulated_stats();
    if let Some(stats)=&rig_stats{provenance["articulated_stats"]=stats.clone();}
    if let Some(grid)=&calibrated{
        provenance["calibrated_lens"]=json!(grid.descriptor());
        provenance["calibrated_lens_stats"]=json!(grid.stats());
    }
    if let Some(p)=&proxies{
        provenance["photographic_proxies"]=json!(p);
        // No placeholder plane in the editable mesh-only descriptor.
        if !p.include_planar_receiver{provenance["options"].as_object_mut().ok_or("internal: registered options provenance")?.remove("receiver");}
        provenance["photographic_proxy_contract"]=json!({"profile":"authored_static_real_mesh_differential_direct_transport","receiver_ratio":"E_visible_real_plus_virtual / E_visible_real_only; zero denominator is identity","primary_tie":"real mesh before virtual and analytic plane; stable native triangle ID among real triangles","proxy_lighting":"opaque real nodes block CG rays; no painted CGI proxy material, no inferred geometry","contact":"geometric facet cosine; native barycentric outward ULP origin and triangle self-skip; actual finite emitter endpoint"});
    }
    let receipt=package.finish_checked(provenance,||{
        reviewed.verify_originals()?;
        if let Some(maps)=&prepared{maps.verify_originals()?;}
        if let Some(p)=&prepared_probe{p.verify_original()?;}
        Ok(())
    })?;
    let mut response=json!({"package":receipt,"size":[spec.width,spec.height],"first_frame":spec.first_frame,"frame_count":spec.frame_count,
        "rate":{"num":spec.rate_num,"den":spec.rate_den},"gamut_id":spec.gamut,"reference_white_nits":spec.reference_white_nits,
        "registration":registration,"shutter":shutter,"samples_per_pixel":samples,
        "planned_rays":planned,"actual_traversal_work":traversal,"compiled_triangle_samples":triangles,
        "joint_before_resolve":true,"source_snapshot_sha_verified":true,"output_words_reopened_verified":true,
        "output":"canonical verified straight opaque FLOAT32 EXR sequence and editable native provenance",
        "frame_stats":frame_stats,"frame_plan":runner.frames()});
    if let Some(stats)=texture_stats{response["texture_stats"]=stats;}
    if let Some(stats)=cutout_stats{response["cutout_stats"]=stats;}
    if let Some(stats)=sheet_stats{response["thin_absorber_stats"]=stats;}
    if let Some(stats)=probe_stats{response["environment_stats"]=stats;}
    if let Some(stats)=rig_stats{response["articulated_stats"]=stats;}
    if let Some(grid)=&calibrated{response["calibrated_lens_stats"]=json!(grid.stats());}
    if let Some(p)=&proxies{response["photographic_proxies"]=json!(p);}
    Ok(response)
}
