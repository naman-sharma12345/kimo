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
pub(super) struct Plate {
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
pub(super) fn load_plate(p: &Plate, w: usize, h: usize, gamut: usize, white: f64, joint: bool) -> Result<Frame, String> {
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
    write_composite_profile(frame,path,gamut,white,clock,calibrated_lens,false,false,false)
}
fn write_composite_profile(frame: &Frame, path: &str, gamut: usize, white: f64, clock: Option<(i64,i64,i64)>, calibrated_lens:bool, photographic_glass:bool, photographic_reflection:bool, photographic_volume:bool) -> Result<(), String> {
    write_composite_optical_profile(frame,path,gamut,white,clock,calibrated_lens,photographic_glass,photographic_reflection,photographic_volume,false)
}
fn write_composite_optical_profile(frame: &Frame, path: &str, gamut: usize, white: f64, clock: Option<(i64,i64,i64)>, calibrated_lens:bool, photographic_glass:bool, photographic_reflection:bool, photographic_volume:bool, photographic_multiscatter:bool) -> Result<(),String> {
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
        if photographic_glass {
            attributes.comments=Some(Text::from("Finished opaque scene-linear photographic glass shot. Certified closed convex Fresnel/Beer optical geometry, actual finite camera-projected original photo radiance, explicit exterior escape, immutable original during joint shutter sampling; not glass alpha or arbitrary-background overlay. Straight RGBA A=1, canonical frame clock."));
        }
        if photographic_reflection {
            attributes.comments=Some(Text::from("Finished opaque scene-linear photographic reflection shot. Actual ideal-delta geometric reflection and secondary virtual GGX, additive virtual-minus-known-reference radiance before joint resolve, original plate unchanged without optical insertion. Authored real mesh proxy geometry, no inferred hidden reflected photo. Straight RGBA A=1, canonical frame clock."));
        }
        if photographic_volume {
            attributes.comments=Some(Text::from("Finished opaque scene-linear registered heterogeneous volume shot. Exact world voxel Beer-Lambert optical depth, deterministic actual single scattering and emission, native opaque real/virtual visibility and finite light segments; author-declared frozen original radiance terminal. No inferred depth or multiple scattering. Straight RGBA A=1, canonical frame clock."));
        }
        if photographic_multiscatter {
            attributes.comments=Some(Text::from("Finished opaque scene-linear registered heterogeneous multiple-scattering medium. Conservative positive finite-volume discrete ordinates, certified represented radiance fixed point, exact piecewise-constant world voxel Beer reconstruction with known incoming boundary separate from immutable photographed camera terminal. No inferred plate lighting, embedded surface coupling or continuum error claim. Straight RGBA A=1, canonical frame clock."));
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
    description:"Render an exact reviewed opaque scene-linear FLOAT32 EXR plate shot into a new verified timeline-ingestible EXR sequence. Explicit per_frame_frozen_pinhole or per_frame_frozen_brown_conrady registration: native authored camera rails sampled at each exact rational record frame timestamp and frozen during that already-exposed plate frame. Actual native editable articulated Skin joint LBS/DQ and sparse morph tracks, node TRS and direct light animation evaluated at 1 center or 2/4/8 rational box-shutter taps; each tap deforms one shared indexed stream per unique native rig before ray tracing (rigs cannot be optical sheets); each joint subpixel chooses nearest actual CGI or finite authored planar receiver/holdout, evaluates native GGX/actual geometric shadows, accumulates raw f64 radiance across all taps then converts to FLOAT32 once. For an original still-distorted plate, supply exact-raster calibrated_lens (static authored Brown-Conrady coefficients, focal and off-axis principal point). Reuse the globally certified f64 inverse and actual inverse Jacobian once per subpixel across the shot, no whole-picture warp or inferred calibration. Plate pixels held constant within each frame exposure. Optional photographic_proxies binds authored real nonplanar mesh receivers and foreground holdouts with exact differential real-only vs real-plus-CGI direct irradiance; real geometry wins camera depth ties and blocks virtual illumination, without double-darkening existing photographic shadows. Optional real reflection_receiver role traces actual ideal-delta secondary virtual geometry and replaces only an explicitly modeled known escaped reference radiance contribution; unknown reflected real geometry refuses. Optional reviewed_textures binds exact SHA/byte-verified opaque TIFF base/packed metal-rough/AO/normal maps; immutable working-linear/data mip set prepared once per shot from private snapshots, actual ray UV derivatives and native tangent-frame shading per correlated sample; declared authored normal tangents required. Optional cutout_materials binds dedicated reviewed grayscale raw TIFF masks to instantiated double-sided materials: actual watertight barycentric UV level-zero nearest/bilinear threshold (solid iff mask >= cutoff) for primary, foreground shadow and receiver shadow intersections; rejected hits do not stop traversal or prune deeper geometry. Deterministic finite geometric contour, actual joint spatial/shutter resolve; optional thin_absorbers supplies reviewed index-matched pure RGB Beer-Lambert sheets in actual primary camera and direct-light segments. Optional reviewed_environment supplies a static hash-bound native scene-linear spherical light probe: exact solid-angle source-bin overlap, real unobstructed/blocked/optically attenuated directional samples for foreground GGX and cosine-correct receiver transfer; no source-plate sky or ambient recovery. No general alpha/translucency, coverage mipmaps/displacement, optical flow, inferred photographic depth, moving plate-camera shutter reconstruction or recursive transport. 1..16 contiguous reviewed frames, <=64 total taps, shared whole-shot ray/traversal and geometry budgets. Each source is privately copied with exact manifest SHA before decode; originals reverified at final publication. Canonically numbered opaque straight EXRs reopened and word-hashed, manifest.json and editable scene/animation/exposure provenance.json, atomic no-clobber new directory on Windows/Linux. Not a timeline mutation.",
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
        ("photographic_proxies",json!({"type":"object","description":"Explicit authored opaque real geometry in the same native scene: photographic mesh receivers (differential real-only vs real-plus-CGI shadows), holdouts (original pixels), and optional ideal-delta reflection receivers with an explicit known reference escape. Static rigid untextured double-sided real nodes; reflection profile requires untextured opaque virtual geometry and no analytic plane, cutouts or absorbing sheets.",
            "properties":{"include_planar_receiver":{"type":"boolean","description":"If false omit options.receiver; if true include it as an additional differential photographic receiver (not in reflection profile)."},
                "reflection_reference":{"type":"string","enum":["reviewed_environment_escape","explicit_black_escape"],"description":"Required only with reflection_receiver. Caller asserts matching known real-only reference radiance in the original photograph; reviewed environment presence must agree."},
                "nodes":{"type":"array","minItems":1,"maxItems":64,"items":{"type":"object","properties":{
                    "node":{"type":"integer","minimum":0},"role":{"type":"string","enum":["receiver","holdout","reflection_receiver"]},
                    "reflectance_rgb":{"type":"array","items":{"type":"number","minimum":0,"maximum":1},"minItems":3,"maxItems":3,"description":"Required only for reflection_receiver: explicit ideal-delta RGB reflectance."}},
                    "required":["node","role"],"additionalProperties":false}}},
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
},photographic_glass_command(),participating_volume_command(),geometric_displacement_command(),interactive_mesh_light_command(),cloth_sequence_command(),cloth_cache_command(),curve_sequence_command(),curve_stream_command(),radiosity_diagnostic_command(),radiosity_sequence_command(),glossy_diagnostic_command(),glossy_sequence_command(),multiscatter_diagnostic_command(),multiscatter_sequence_command()]
}

fn run_composite_sequence(_: &mut Session,a:&Value)->Result<Value,String>{
    run_registered_sequence(a,false,false,false)
}
fn run_displacement_sequence(_: &mut Session,a:&Value)->Result<Value,String>{
    run_registered_sequence(a,true,false,false)
}
fn run_cloth_sequence(_: &mut Session,a:&Value)->Result<Value,String>{
    run_registered_sequence(a,false,true,false)
}
fn run_curve_sequence(_: &mut Session,a:&Value)->Result<Value,String>{
    run_registered_sequence(a,false,false,true)
}
fn run_registered_sequence(a:&Value,displacement:bool,cloth:bool,curves:bool)->Result<Value,String>{
    use crate::ext::verified_exr_sequence::{hash_frame,input_plate::ReviewedPlateSequence,output_package::OutputSequence,shot_probe::ReviewedProbe,shot_textures::{ReviewedTexture,ReviewedTextures}};
    use crate::threed::{animate::Animation,scene_beauty::{CalibratedGrid,CalibratedLens,CutoutMaterial,ThinAbsorber,PhotographicProxies,RegisteredSequenceRunner,RegisteredShutter}};
    use crate::threed::{scene_displacement::{Binding,Plan},scene_texture::Domain};
    let base_keys=["scene","animation","options","plate_directory","manifest_sha256","registration","shutter","output_dir","calibrated_lens"];
    let ordinary_keys=["reviewed_textures","normal_tangent_contract","cutout_materials","thin_absorbers","reviewed_environment","photographic_proxies"];
    let displacement_keys=["displacements","reviewed_displacement_maps"];
    let curve_keys=["curve_sources","curve_nodes"];
    if a.as_object().is_none_or(|m|m.keys().any(|k|{
        let k=k.as_str(); !base_keys.contains(&k) && !(if cloth{k=="cloth"}else if displacement{displacement_keys.contains(&k)}else if curves{curve_keys.contains(&k)}else{ordinary_keys.contains(&k)})
    })) {
        return Err(if cloth{"unsupported_native_cloth: unknown argument or incompatible material/optical/rig/other simulation"}else if displacement{"unsupported_geometric_displacement: unknown argument or incompatible combined material/optical transport"}else if curves{"unsupported_native_curve: unknown argument or incompatible material/optical/rig/simulation"}else{"unsupported_registered_composite_sequence: unknown argument (retime, motion camera, unreviewed texture and transport are not admitted)"}.into());
    }
    let registration=str_arg(a,"registration")?;
    let lens_description=match (registration,a.get("calibrated_lens")){
        ("per_frame_frozen_pinhole",None)=>None,
        ("per_frame_frozen_brown_conrady",Some(_))=>Some(read::<CalibratedLens>(a,"calibrated_lens")?),
        ("per_frame_frozen_pinhole",Some(_))=>return Err("invalid_calibrated_lens: pinhole registration forbids calibrated_lens".into()),
        ("per_frame_frozen_brown_conrady",None)=>return Err("invalid_calibrated_lens: explicit calibrated_lens required for still-distorted registration".into()),
        _=>return Err("invalid_registered_composite_sequence: explicitly register each plate to the authored center-camera pose; no moving-camera shutter reconstruction".into())
    };
    let mut scene:Scene=read(a,"scene")?;
    let animation:Animation=read(a,"animation")?;
    // Actual finite source-space curve meshes, never screen ribbons. Count
    // aggregate source and instance topology before generation. The ordinary
    // runner consumes these exact streams and adds all per-tap budgets.
    let curve_stats=if curves{
        let sources:Vec<crate::threed::scene_curves::CurveSource>=read(a,"curve_sources")?;
        let nodes:Vec<crate::threed::scene_curves::CurveNode>=read(a,"curve_nodes")?;
        Some(crate::threed::scene_curves::append(&mut scene,&animation,&sources,&nodes)?)
    }else{None};
    let cloth_config=if cloth{
        let cfg:crate::threed::scene_cloth::Config=read(a,"cloth")?;
        validate_cloth_scene(&scene,&cfg)?;
        Some(cfg)
    }else{None};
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
    let (displacement_plan,displacement_maps)=if displacement{
        let bindings:Vec<Binding>=read(a,"displacements")?;
        let maps:Vec<ReviewedTexture>=read(a,"reviewed_displacement_maps")?;
        if maps.iter().any(|m|!matches!(m.domain,Domain::Data)||m.transform.offset!=[0.;2]
            ||m.transform.scale!=[1.;2]||m.transform.rotation_deg!=0.){
            return Err("invalid_geometric_displacement: dedicated raw scalar data maps with identity UV transform required".into());
        }
        let taps=spec.frame_count.checked_mul(shutter.samples).ok_or("limit_exceeded: displacement shutter taps")?;
        let plan=Plan::new(&scene,&bindings,maps.len(),taps)?;
        (Some(plan),Some(ReviewedTextures::new(maps)?))
    }else{(None,None)};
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
    if cloth||displacement||curves||reviewed_maps.is_some()||reviewed_probe.is_some()||lens_description.is_some()||proxies.is_some(){
        // Preflight all possible spherical directions and all material-role
        // work before reading any original EXR or TIFF.
        RegisteredSequenceRunner::preflight_reviewed_inputs(&scene,&animation,&options,spec.width as usize,
            spec.height as usize,spec.frame_count,shutter,reviewed_maps.as_ref().map(ReviewedTextures::len),probe_directions,cloth||displacement||curves||lens_description.is_some(),&cutouts,&absorbers,proxies.as_ref())?;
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
    if (reviewed_probe.is_some()||displacement)&&early_package.is_none(){
        early_package=Some(OutputSequence::new(Path::new(str_arg(a,"output_dir")?),spec)?);
    }
    let prepared_probe=match reviewed_probe{
        Some(probe)=>{
            let stage=early_package.as_ref().ok_or("missing private reviewed environment stage")?.stage();
            Some(if proxies.as_ref().is_some_and(PhotographicProxies::retains_reflected_escape){
                probe.prepare_escape(stage,spec.gamut,spec.reference_white_nits)?
            }else{probe.prepare(stage,spec.gamut,spec.reference_white_nits)?})
        },
        None=>None,
    };
    let prepared=match reviewed_maps{
        Some(maps)=>Some(maps.prepare(early_package.as_ref().ok_or("missing private texture stage")?.stage(),spec.gamut)?),
        None=>None,
    };
    // Actual source-space positions and smooth frames are generated once per
    // reviewed shot. Every subsequent native tap/instance uses these exact
    // triangles in the same ordinary geometric ray and shadow traversal.
    let mut displacement_prepared=match displacement_maps{
        Some(maps)=>Some(maps.prepare(early_package.as_ref().ok_or("missing private displacement stage")?.stage(),spec.gamut)?),
        None=>None,
    };
    let displacement_stats=match displacement_plan{
        Some(plan)=>Some(plan.apply(&mut scene,&displacement_prepared.as_ref().ok_or("missing prepared displacement maps")?.set)?),
        None=>None,
    };
    // Only the sampled mesh and original path/stamp receipts are needed
    // during rendering; release all decoded displacement texture storage.
    if let Some(maps)=&mut displacement_prepared{
        maps.set=crate::threed::scene_texture::TextureSet::prepare(&[],spec.gamut)?;
    }
    let mut runner=RegisteredSequenceRunner::prepare(
        &scene,&animation,&options,spec.width as usize,spec.height as usize,
        spec.first_frame,spec.frame_count,(spec.rate_num,spec.rate_den),shutter,
        prepared.as_ref().map(|p|&p.set),prepared_probe.as_ref().map(|p|&p.native),calibrated.as_ref(),&cutouts,&absorbers,proxies.as_ref(),
    )?;
    if let Some(cfg)=&cloth_config{
        let clocks:Vec<_>=runner.frames().iter().map(|f|(f.frame,f.tap_times_seconds.clone())).collect();
        let bake=crate::threed::scene_cloth::ShotCloth::new(&scene,&animation,cfg,(spec.rate_num,spec.rate_den),spec.first_frame,spec.frame_count,shutter,&clocks)?;
        runner.attach_cloth(bake)?;
    }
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
        write_composite_profile(&out.picture,dst.to_str().ok_or("invalid UTF-8 staged frame")?,spec.gamut,spec.reference_white_nits,Some((frame,spec.rate_num,spec.rate_den)),calibrated.is_some(),false,proxies.as_ref().is_some_and(PhotographicProxies::uses_reflection),false)?;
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
    // Do not allocate a massive transient JSON of the baked diced mesh
    // merely to replace it with its original source chart.
    let editable_scene=if displacement||curves{a["scene"].clone()}else{json!(&scene)};
    let mut provenance=json!({"schema":"kimo.registered-cg-shot.1",
        "registration":registration,"camera_model":if calibrated.is_some(){"certified Brown-Conrady inverse camera in the original distorted raster, frozen per reviewed frame across exposure taps"}else{"pinhole frozen per reviewed frame across exposure taps"},
        "source":reviewed.provenance(),"scene":editable_scene,"animation":animation,"options":options,"shutter":shutter,
        "frame_plan":runner.frames(),"time_sampling":"exact rational source frame timestamp and rational interior box-shutter midpoints, one f64 time conversion",
        "joint_before_resolve":true,"plate_sampling":"original plate pixel constant across authored frame exposure and subpixels",
        "ray_plan":planned,"actual_traversal_work":traversal,"compiled_triangle_samples":triangles,"samples_per_pixel":samples,"frame_stats":frame_stats});
    if let Some(stats)=&curve_stats{
        provenance["native_curves"]=json!({
            "profile":"native_open_c1_tapered_cubic_curve_sweep",
            "curve_sources":a["curve_sources"],"curve_nodes":a["curve_nodes"],"stats":stats,
            "geometry":"explicit C1 cubic Hermite center and radius; fixed axial/radial rings, minimal-rotation transported frames, actual FLOAT32 UV seams and hard end caps",
            "frames":"actual finite facet area-weighted normals and UV differential tangents; exact coincident side seam and split cap ring positions",
            "rendering":"actual opaque indexed triangles through ordinary native GGX, visibility, geometric receiver shadows and exact shutter taps",
            "prepared_once_per_source":true,"local_regular_source_profile":true,
            "no_global_intersection_or_pixel_error_claim":true,"hair_multiple_scattering_or_transmission":false});
    }
    if let (Some(maps),Some(stats))=(&displacement_prepared,&displacement_stats){
        // Keep the source cage, not a misleading editable already-diced
        // mesh. The exact finite resulting stream hash lives in the receipt.
        provenance["geometric_displacement"]=json!({
            "profile":"reviewed_object_space_finite_indexed_geometric_displacement",
            "bindings":a["displacements"],"reviewed_maps":maps.inputs(),"stats":stats,
            "formula":"position + unit_direction * amplitude * (raw_scalar - midlevel)",
            "sampling":"clamped bilinear raw level-zero texel centers, canonical shared vertex and edge sample indices",
            "frames":"area-weighted actual displaced facet normals and UV derivative tangents, neutral original stream unchanged",
            "actual_native_triangles":true,"prepared_once_per_source":true,
            "no_adaptive_pixel_error_or_global_self_intersection_certificate":true});
    }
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
    let mut probe_stats=prepared_probe.as_ref().map(|p|json!({
        "profile":"reviewed_scene_linear_spherical_lighting_only",
        "source_size":p.native.size,"polar_bins":p.native.polar_bins,
        "planned_max_directions":probe_directions,"active_directions":p.native.active_directions(),
        "spherical_radiance_integral_rgb":p.native.spherical_integral(),
        "integration":"exact original cell overlap solid angles, midpoint azimuth and cos(theta) directions; finite quadrature",
        "camera_background_from_probe":false,"receiver":if proxies.is_some(){"actual real-plus-virtual visible RGB irradiance over real-only visible RGB irradiance, original photograph preserved when ratio=1"}else{"actual visible RGB irradiance over total RGB irradiance, original photograph preserved when ratio=1"},
        "prepared_once_per_shot":true,"source_snapshot_sha_verified":true}));
    if proxies.as_ref().is_some_and(PhotographicProxies::retains_reflected_escape){
        if let Some(stats)=&mut probe_stats{stats["optical_reference_cells_retained"]=json!(true);}
    }
    if let (Some(p),Some(stats))=(&prepared_probe,&probe_stats){
        provenance["reviewed_environment"]=json!(p.input());
        provenance["environment_stats"]=stats.clone();
    }
    let cloth_stats=runner.cloth_stats();
    if let (Some(cfg),Some(stats))=(&cloth_config,&cloth_stats){
        provenance["native_cloth"]=json!({"profile":"deterministic_area_mass_xpbd_membrane",
            "parameters":cfg,"stats":stats,
            "constraints":"actual rest-edge distances and signed rest-dihedral hinge angular compliance, deterministic Gauss-Seidel XPBD, area-lumped masses",
            "wind":"explicit source-local relative-air triangle normal pressure, area distributed to vertices",
            "collision":"optional frictionless inelastic axis-plane halfspace, exact native FLOAT32 triangle certificate; no self-collision/tearing",
            "clock":"exact aligned rational simulation ticks at every actual shutter tap; no interpolation or image warp",
            "source":"original editable fabric/pin/solver parameters, shared cached posed native triangle stream per requested tick"});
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
        if p.uses_reflection(){
            provenance["photographic_reflection_contract"]=json!({"profile":"authored_real_geometry_ideal_delta_reflection_replacement",
                "formula":"P + rho * (L_virtual - L_reference) for actual inserted virtual hit replacing known reference escape",
                "reference_rule":"real reflected hit before/exact tie virtual preserves original; if virtual would replace unknown farther real-proxy radiance, refuse",
                "view":"actual geometric facet and robust native reflected ray; secondary ordinary GGX shaded from reflected view with actual scene visibility",
                "old_photo":"known modeled reference must be sufficient in each modified original RGB component; original words preserved when no inserted optical change",
                "no_recursion_or_hidden_photo_inference":true});
        }
    }
    let receipt=package.finish_checked(provenance,||{
        reviewed.verify_originals()?;
        if let Some(maps)=&prepared{maps.verify_originals()?;}
        if let Some(p)=&prepared_probe{p.verify_original()?;}
        if let Some(maps)=&displacement_prepared{maps.verify_originals()?;}
        Ok(())
    })?;
    let mut response=json!({"package":receipt,"size":[spec.width,spec.height],"first_frame":spec.first_frame,"frame_count":spec.frame_count,
        "rate":{"num":spec.rate_num,"den":spec.rate_den},"gamut_id":spec.gamut,"reference_white_nits":spec.reference_white_nits,
        "registration":registration,"shutter":shutter,"samples_per_pixel":samples,
        "planned_rays":planned,"actual_traversal_work":traversal,"compiled_triangle_samples":triangles,
        "joint_before_resolve":true,"source_snapshot_sha_verified":true,"output_words_reopened_verified":true,
        "output":"canonical verified straight opaque FLOAT32 EXR sequence and editable native provenance",
        "frame_stats":frame_stats,"frame_plan":runner.frames()});
    if let Some(stats)=displacement_stats{response["geometric_displacement_stats"]=json!(stats);}
    if let Some(stats)=texture_stats{response["texture_stats"]=stats;}
    if let Some(stats)=cutout_stats{response["cutout_stats"]=stats;}
    if let Some(stats)=sheet_stats{response["thin_absorber_stats"]=stats;}
    if let Some(stats)=probe_stats{response["environment_stats"]=stats;}
    if let Some(stats)=rig_stats{response["articulated_stats"]=stats;}
    if let Some(stats)=cloth_stats{response["cloth_stats"]=stats;}
    if let Some(stats)=curve_stats{response["native_curve_stats"]=json!(stats);}
    if let Some(grid)=&calibrated{response["calibrated_lens_stats"]=json!(grid.stats());}
    if let Some(p)=&proxies{response["photographic_proxies"]=json!(p);}
    Ok(response)
}

fn geometric_displacement_command()->Command{
    Command{
        name:"render_scene3d_registered_displacement_sequence",
        description:"Render actual native texture-driven geometric displacement into a reviewed registered photographic shot. Explicit open coherent indexed UV mesh chart, hash/byte-bound raw opaque equal-channel TIFF scalar data, finite triangle tessellation 1/2/4/8/16, signed object-space height and midlevel, explicit constant unit or authored vertex-normal direction. Shared vertices and edge lattice samples generated once, no implicit seam weld. Actual displaced smooth facet normals and UV tangents, true triangles in native joint CG/receiver depth, light shadow and rational shutter visibility. Neutral maps retain original exact stream. Strict unsupported seams, disconnected vertex fans, local folded/collapsed facets, nonopaque combined material transport and resource limits refuse. No adaptive screen-space error, hidden photo geometry or global self-intersection guarantee. Exact immutable original plate/map SHA verification, opaque FLOAT32 EXR verified shot, editable source cage + map + actual diced stream hashes, atomic no-clobber publication.",
        mutates:false,
        schema:obj(vec![
            ("scene",json!({"type":"object","description":"Rigid native primitive or indexed stream scene, bound displacement source must be explicit coherent indexed UV stream; opaque untextured materials."})),
            ("animation",json!({"type":"object","description":"Native node TRS, frame-centered camera and direct light animation."})),
            ("options",json!({"type":"object","description":"Native finite planar registered shadow receiver, ambient irradiance, pixel grid and direct/area/sun options."})),
            ("plate_directory",s("absolute reviewed original scene-linear EXR sequence directory")),
            ("manifest_sha256",s("exact reviewed manifest SHA256")),
            ("registration",json!({"type":"string","enum":["per_frame_frozen_pinhole","per_frame_frozen_brown_conrady"]})),
            ("calibrated_lens",json!({"type":"object","description":"Exact authored Brown-Conrady original raster calibration; required only with matching registration."})),
            ("shutter",json!({"type":"object","description":"Exact rational registered shutter offsets and 1/2/4/8 samples."})),
            ("displacements",json!({"type":"array","minItems":1,"maxItems":16,"items":{"type":"object","properties":{
                "source":{"type":"integer","minimum":0},"map":{"type":"integer","minimum":0},
                "subdivisions":{"type":"integer","enum":[1,2,4,8,16]},
                "amplitude":{"type":"number","minimum":-100000,"maximum":100000,"description":"Signed height in source object-space units"},
                "midlevel":{"type":"number","minimum":0,"maximum":1},
                "direction":{"type":"object","description":"{kind:constant,unit:[x,y,z]} explicit unit length or {kind:authored_vertex_normals}; barycentric unit normal direction"}},
                "required":["source","map","subdivisions","amplitude","midlevel","direction"],"additionalProperties":false}})),
            ("reviewed_displacement_maps",json!({"type":"array","minItems":1,"maxItems":16,"items":{"type":"object","properties":{
                "source_path":{"type":"string"},"bytes":{"type":"integer","minimum":1,"maximum":536870912},
                "sha256":{"type":"string"},"domain":{"type":"object","description":"Exactly {kind:data}; opaque equal-channel raw TIFF [0,1], no transfer"},
                "transform":{"type":"object","description":"Optional identity transform only"}},
                "required":["source_path","bytes","sha256","domain"],"additionalProperties":false}})),
            ("output_dir",s("new absolute verified opaque EXR sequence output directory; no overwrite")),
        ],&["scene","animation","options","plate_directory","manifest_sha256","registration","shutter","displacements","reviewed_displacement_maps","output_dir"]),
        run:run_displacement_sequence
    }
}
fn photographic_glass_command()->Command{
    Command{
        name:"render_scene3d_registered_glass_sequence",
        description:"Render actual closed convex photographic glass into a verified scene-linear plate sequence. Uses native Fresnel reflection, Beer-Lambert absorption and total internal reflection. Exactly one explicit outward convex glass node, one authored finite stationary diffuse photographic projection screen, and either a reviewed exact-cell HDR environment escape or explicitly black escape. Actual optical paths sample world-space screen hits through frozen camera-v2 (optional calibrated Brown-Conrady forward) into bounded original pixel-center bilinear radiance; whole-screen support is certified before input frame decoding, no invented hidden photo, no clamp or warp of outside pixels. Immutable original opaque nonnegative radiance for every spatial/shutter/optical sample, jointly resolved FLOAT32 RGBA finished picture with exact verified source clock. 1..16 frames, 1/2/4 spatial grid and 1/2/4/8 rational exposure taps, one closed convex rigid medium, no extra CG geometry, proxies, light/shadow/caustic approximation, texture, cutout or other transport. Atomic new directory with verified manifest and provenance.",
        mutates:false,
        schema:obj(vec![
            ("scene",json!({"type":"object","description":"Exactly one native primitive or explicit indexed convex outward glass stream/node/material, no lights, camera-v2."})),
            ("animation",json!({"type":"object","description":"Explicit native rigid glass node TRS and per-frame center camera pose tracks; no light tracks."})),
            ("options",json!({"type":"object","properties":{
                "photo_plane":{"type":"object","description":"Static one-sided finite rectangular diffuse photo screen: actual world center/normal/u_axis/half_size; all points visible from authored camera, strictly behind glass."},
                "pixel_grid":{"type":"integer","enum":[1,2,4]},
                "projection_contract":{"type":"string","const":"visible_static_diffuse_camera_projection"},
                "outside_screen":{"type":"string","enum":["reviewed_environment","explicit_black"],"description":"Explicit known escape for a ray missing the finite screen; reviewed environment presence must agree."}},
                "required":["photo_plane","pixel_grid","projection_contract","outside_screen"],"additionalProperties":false})),
            ("glass",json!({"type":"object","properties":{
                "ior":{"type":"number","minimum":1,"maximum":3},
                "absorption_per_scene_unit":{"type":"array","items":{"type":"number","minimum":0,"maximum":1000000},"minItems":3,"maxItems":3},
                "max_segments":{"type":"integer","minimum":1,"maximum":128},
                "max_absolute_error":{"type":"number","minimum":1e-12,"maximum":1e-2,"description":"Absolute RGB radiance bound for omitted internal optical tail, not display/interpolation error."}},
                "required":["ior","absorption_per_scene_unit","max_segments","max_absolute_error"],"additionalProperties":false})),
            ("plate_directory",s("absolute reviewed verified original scene-linear EXR sequence directory")),
            ("manifest_sha256",s("reviewed SHA256 of exact original manifest.json")),
            ("registration",json!({"type":"string","enum":["per_frame_frozen_pinhole","per_frame_frozen_brown_conrady"]})),
            ("calibrated_lens",json!({"type":"object","description":"Exact original raster Brown-Conrady OpenCV calibration and declared continuous normalized disk.","properties":{
                "width":{"type":"integer","minimum":1,"maximum":4096},"height":{"type":"integer","minimum":1,"maximum":4096},
                "focal_px":{"type":"number","minimum":1,"maximum":1000000},"cx_px":{"type":"number"},"cy_px":{"type":"number"},
                "k1":{"type":"number","minimum":-1,"maximum":1},"k2":{"type":"number","minimum":-1,"maximum":1},
                "p1":{"type":"number","minimum":-0.2,"maximum":0.2},"p2":{"type":"number","minimum":-0.2,"maximum":0.2},
                "certified_radius":{"type":"number","minimum":0.01,"maximum":8}},
                "required":["width","height","focal_px","cx_px","cy_px","k1","k2","p1","p2","certified_radius"],"additionalProperties":false})),
            ("shutter",json!({"type":"object","properties":{
                "open_offset":{"type":"integer"},"close_offset":{"type":"integer"},"denominator":{"type":"integer","minimum":1,"maximum":4096},"samples":{"type":"integer","enum":[1,2,4,8]}},
                "required":["open_offset","close_offset","denominator","samples"],"additionalProperties":false})),
            ("reviewed_environment",json!({"type":"object","description":"Reviewed scene-linear RGB EXR exact original cells, used only for exterior escape; not direct lighting or camera background.",
                "properties":{"source_path":{"type":"string"},"bytes":{"type":"integer","minimum":1,"maximum":536870912},
                "sha256":{"type":"string"},"projection":{"type":"string","const":"cell_latlong_y_up"},
                "rotation_degrees":{"type":"number","minimum":-360,"maximum":360},"polar_bins":{"type":"integer","enum":[4,8,16,32,64,128]}},
                "required":["source_path","bytes","sha256","projection","rotation_degrees","polar_bins"],"additionalProperties":false})),
            ("output_dir",s("new absolute output directory; no overwrite")),
        ],&["scene","animation","options","glass","plate_directory","manifest_sha256","registration","shutter","output_dir"]),
        run:run_photographic_glass
    }
}

fn run_photographic_glass(_: &mut Session,a:&Value)->Result<Value,String>{
    use crate::ext::verified_exr_sequence::{hash_frame,input_plate::ReviewedPlateSequence,output_package::OutputSequence,shot_probe::ReviewedProbe};
    use crate::threed::{animate::Animation,scene_beauty::{CalibratedGrid,CalibratedLens,PhotographicGlass,PhotographicGlassOptions,PhotographicGlassRunner,RegisteredShutter}};
    let keys=["scene","animation","options","glass","plate_directory","manifest_sha256","registration","calibrated_lens","shutter","reviewed_environment","output_dir"];
    if a.as_object().is_none_or(|m|m.keys().any(|k|!keys.contains(&k.as_str()))){
        return Err("unsupported_photographic_glass: unknown argument; no mixed registered geometry or other transport".into());
    }
    let registration=str_arg(a,"registration")?;
    let lens=match (registration,a.get("calibrated_lens")){
        ("per_frame_frozen_pinhole",None)=>None,
        ("per_frame_frozen_brown_conrady",Some(_))=>Some(read::<CalibratedLens>(a,"calibrated_lens")?),
        _=>return Err("invalid_photographic_glass: explicit camera registration and matching optional calibrated_lens required".into())
    };
    let scene:Scene=read(a,"scene")?;
    let animation:Animation=read(a,"animation")?;
    let options:PhotographicGlassOptions=read(a,"options")?;
    let glass:PhotographicGlass=read(a,"glass")?;
    let shutter:RegisteredShutter=read(a,"shutter")?;
    let reviewed_probe=a.get("reviewed_environment").map(|_|read::<ReviewedProbe>(a,"reviewed_environment")).transpose()?;
    if let Some(probe)=&reviewed_probe{probe.direction_bound()?;}
    let reviewed=ReviewedPlateSequence::open(Path::new(str_arg(a,"plate_directory")?),str_arg(a,"manifest_sha256")?)?;
    let spec=reviewed.spec();
    let w=spec.width as usize;let h=spec.height as usize;
    let mut runner=PhotographicGlassRunner::prepare(&scene,&animation,&options,glass,w,h,spec.first_frame,spec.frame_count,(spec.rate_num,spec.rate_den),shutter,reviewed_probe.is_some())?;
    let calibrated=lens.map(|d|CalibratedGrid::prepare(d,&scene.camera,w,h,options.pixel_grid)).transpose()?;
    runner.certify_screens(calibrated.as_ref())?;
    // All continuous screen, ray and topology bounds precede any plate payload
    // decode and any output staging or reviewed HDR escape decode.
    let mut package=OutputSequence::new(Path::new(str_arg(a,"output_dir")?),spec)?;
    let probe=reviewed_probe.map(|p|p.prepare_escape(package.stage(),spec.gamut,spec.reference_white_nits)).transpose()?;
    let scratch=package.stage().join("reviewed-inputs");
    std::fs::create_dir(&scratch).map_err(|e|e.to_string())?;
    let mut frame_stats=Vec::with_capacity(spec.frame_count);
    for i in 0..spec.frame_count{
        crate::guard::check();
        let frame=spec.first_frame+i as i64;let plate=reviewed.checkout(frame,&scratch)?;
        let (picture,stats)=runner.render_next(frame,plate,calibrated.as_ref(),probe.as_ref().map(|p|&p.native))?;
        let digest=hash_frame(&picture);let dst=package.frame_path(frame)?;
        write_composite_profile(&picture,dst.to_str().ok_or("invalid UTF-8 staged frame")?,spec.gamut,spec.reference_white_nits,Some((frame,spec.rate_num,spec.rate_den)),calibrated.is_some(),true,false,false)?;
        drop(picture);package.record_frame(frame,Some(&digest))?;
        frame_stats.push(json!({"frame":frame,"stats":stats}));
    }
    std::fs::remove_dir(&scratch).map_err(|e|format!("remove private photographic glass plate scratch: {e}"))?;
    let planned=runner.planned_rays();let traversal=runner.traversal_work();
    let mut provenance=json!({"schema":"kimo.registered-photographic-glass.1","registration":registration,
        "source":reviewed.provenance(),"scene":scene,"animation":animation,"options":options,"glass":glass,"shutter":shutter,
        "frame_plan":runner.frames(),"frame_stats":frame_stats,"planned_rays":planned,"actual_traversal_work":traversal,
        "planned_certificate_work":runner.certificate_work(),"compiled_triangle_samples":runner.compiled_triangle_samples(),
        "planned_photo_texels":runner.planned_photo_texels(),"charged_photo_texels":runner.charged_photo_texels(),
        "samples_per_pixel":runner.samples_per_pixel(),"joint_before_resolve":true,
        "transport":"actual certified convex interfaces; unpolarized Fresnel, Beer-Lambert, total internal reflection and bounded omitted absolute radiance",
        "photographic_sampling":"continuous whole-screen pixel-center support; actual world-space exterior screen intersections, calibrated forward camera projection and bilinear source radiance; exact unbent original pixel identity",
        "original_immutable_through_all_taps":true,"arbitrary_background_over":false,"inferred_photo_depth":false});
    if let Some(grid)=&calibrated{provenance["calibrated_lens"]=json!(grid.descriptor());provenance["calibrated_lens_stats"]=json!(grid.stats());}
    if let Some(p)=&probe{provenance["reviewed_environment"]=json!(p.input());provenance["environment_role"]=json!("exact reviewed original cell radiance for optical escape only, not direct illumination");}
    let receipt=package.finish_checked(provenance,||{
        reviewed.verify_originals()?;
        if let Some(p)=&probe{p.verify_original()?;}
        Ok(())
    })?;
    let mut result=json!({"package":receipt,"size":[w,h],"first_frame":spec.first_frame,"frame_count":spec.frame_count,
        "rate":{"num":spec.rate_num,"den":spec.rate_den},"registration":registration,
        "frame_plan":runner.frames(),"frame_stats":frame_stats,"planned_rays":planned,"actual_traversal_work":traversal,
        "planned_certificate_work":runner.certificate_work(),"compiled_triangle_samples":runner.compiled_triangle_samples(),
        "planned_photo_texels":runner.planned_photo_texels(),"charged_photo_texels":runner.charged_photo_texels(),
        "samples_per_pixel":runner.samples_per_pixel(),"joint_before_resolve":true,"source_snapshot_sha_verified":true,
        "output_words_reopened_verified":true,"original_immutable_through_all_taps":true,"arbitrary_background_over":false});
    if let Some(grid)=&calibrated{result["calibrated_lens_stats"]=json!(grid.stats());}
    Ok(result)
}

fn participating_volume_command()->Command{
    Command{
        name:"render_scene3d_registered_volume_sequence",
        description:"Render actual geometric heterogeneous participating media into a verified original photographic shot. One authored axis-aligned piecewise-constant density grid, exact world-length voxel Beer-Lambert optical depth, stable optical-quantile direct single scattering with normalized Henyey-Greenstein phase, exact cell emission and deterministic 2/4/8/16 Gauss-Legendre source quadrature. Actual native opaque geometry occludes camera and directional/point/area/reviewed-probe volume light segments; ordinary virtual GGX surfaces receive attenuation from the same grid; static explicit real mesh holdouts and finite camera-matched frozen photo radiance plane bound known camera depth. No inferred hidden depth, transparent blockers, secondary multiple scattering, caustics, indirect light or arbitrary fluid simulation. Explicit native center camera pose (optional Brown-Conrady original raster), actual rigid geometry/light shutter animation and correlated sample resolve; zero-density/untouched photographic words exact. Bounded whole-shot conservative optical ray/voxel/quadrature work, atomically published verified opaque FLOAT32 EXR sequence.",
        mutates:false,
        schema:obj(vec![
            ("scene",json!({"type":"object","description":"Explicit native rigid untextured opaque primitives/indexed streams, directional/point lights and camera-v2; no other transport."})),
            ("animation",json!({"type":"object","description":"Native rigid node, camera center-pose and direct light animation; real holdout node poses are static."})),
            ("options",json!({"type":"object","properties":{
                "receiver":{"type":"object","description":"Finite authored one-sided known original-photo radiance plane strictly behind entire volume."},
                "pixel_grid":{"type":"integer","enum":[1,2,4]},
                "photo_terminal_contract":{"type":"string","const":"visible_frozen_radiance_terminal"},
                "real_holdout_nodes":{"type":"array","maxItems":64,"items":{"type":"integer","minimum":0}},
                "suns":{"type":"array","items":{"type":"object"}},"area_lights":area_light_array_schema()},
                "required":["receiver","pixel_grid","photo_terminal_contract"],"additionalProperties":false})),
            ("volume",json!({"type":"object","properties":{
                "bounds_min":{"type":"array","items":{"type":"number"},"minItems":3,"maxItems":3},
                "bounds_max":{"type":"array","items":{"type":"number"},"minItems":3,"maxItems":3},
                "dimensions":{"type":"array","items":{"type":"integer","minimum":1,"maximum":32},"minItems":3,"maxItems":3},
                "density":{"type":"array","items":{"type":"number","minimum":0,"maximum":64},"minItems":1,"maxItems":32768,"description":"Complete finite piecewise-constant density grid, x fastest, then y, then z."},
                "extinction_per_density_unit":{"type":"array","items":{"type":"number","minimum":0,"maximum":10000},"minItems":3,"maxItems":3},
                "scattering_albedo_rgb":{"type":"array","items":{"type":"number","minimum":0,"maximum":1},"minItems":3,"maxItems":3},
                "emission_per_density_unit":{"type":"array","items":{"type":"number","minimum":0,"maximum":1000000},"minItems":3,"maxItems":3},
                "phase_g":{"type":"number","minimum":-0.9,"maximum":0.9},"quadrature_samples":{"type":"integer","enum":[2,4,8,16]}},
                "required":["bounds_min","bounds_max","dimensions","density","extinction_per_density_unit","scattering_albedo_rgb","emission_per_density_unit","phase_g","quadrature_samples"],"additionalProperties":false})),
            ("plate_directory",s("absolute reviewed original scene-linear EXR sequence directory")),
            ("manifest_sha256",s("exact reviewed manifest SHA256")),
            ("registration",json!({"type":"string","enum":["per_frame_frozen_pinhole","per_frame_frozen_brown_conrady"]})),
            ("calibrated_lens",json!({"type":"object","description":"Exact original raster Brown-Conrady calibration and certified normalized disk.","properties":{
                "width":{"type":"integer","minimum":1,"maximum":4096},"height":{"type":"integer","minimum":1,"maximum":4096},
                "focal_px":{"type":"number","minimum":1,"maximum":1000000},"cx_px":{"type":"number"},"cy_px":{"type":"number"},
                "k1":{"type":"number","minimum":-1,"maximum":1},"k2":{"type":"number","minimum":-1,"maximum":1},
                "p1":{"type":"number","minimum":-0.2,"maximum":0.2},"p2":{"type":"number","minimum":-0.2,"maximum":0.2},
                "certified_radius":{"type":"number","minimum":0.01,"maximum":8}},
                "required":["width","height","focal_px","cx_px","cy_px","k1","k2","p1","p2","certified_radius"],"additionalProperties":false})),
            ("shutter",json!({"type":"object","properties":{
                "open_offset":{"type":"integer"},"close_offset":{"type":"integer"},"denominator":{"type":"integer","minimum":1,"maximum":4096},"samples":{"type":"integer","enum":[1,2,4,8]}},
                "required":["open_offset","close_offset","denominator","samples"],"additionalProperties":false})),
            ("reviewed_environment",json!({"type":"object","description":"Exact reviewed scene-linear EXR spherical illumination only; no inferred scene background.",
                "properties":{"source_path":{"type":"string"},"bytes":{"type":"integer","minimum":1,"maximum":536870912},"sha256":{"type":"string"},
                "projection":{"type":"string","const":"cell_latlong_y_up"},"rotation_degrees":{"type":"number","minimum":-360,"maximum":360},
                "polar_bins":{"type":"integer","enum":[4,8,16,32,64,128]}},
                "required":["source_path","bytes","sha256","projection","rotation_degrees","polar_bins"],"additionalProperties":false})),
            ("output_dir",s("new absolute verified sequence output; no overwrite")),
        ],&["scene","animation","options","volume","plate_directory","manifest_sha256","registration","shutter","output_dir"]),
        run:run_participating_volume
    }
}

fn run_participating_volume(_: &mut Session,a:&Value)->Result<Value,String>{
    use crate::ext::verified_exr_sequence::{hash_frame,input_plate::ReviewedPlateSequence,output_package::OutputSequence,shot_probe::ReviewedProbe};
    use crate::threed::{animate::Animation,scene_beauty::{CalibratedGrid,CalibratedLens,ParticipatingVolume,VolumeSceneOptions,RegisteredVolumeRunner,RegisteredShutter}};
    let keys=["scene","animation","options","volume","plate_directory","manifest_sha256","registration","calibrated_lens","shutter","reviewed_environment","output_dir"];
    if a.as_object().is_none_or(|m|m.keys().any(|k|!keys.contains(&k.as_str()))){
        return Err("unsupported_participating_volume: unknown argument; no transparent occluders or unsupported optical transport".into());
    }
    let registration=str_arg(a,"registration")?;
    let lens=match (registration,a.get("calibrated_lens")){
        ("per_frame_frozen_pinhole",None)=>None,
        ("per_frame_frozen_brown_conrady",Some(_))=>Some(read::<CalibratedLens>(a,"calibrated_lens")?),
        _=>return Err("invalid_participating_volume: explicit matched camera registration and optional calibrated_lens agreement required".into())
    };
    let scene:Scene=read(a,"scene")?;let animation:Animation=read(a,"animation")?;
    let options:VolumeSceneOptions=read(a,"options")?;let volume:ParticipatingVolume=read(a,"volume")?;
    let shutter:RegisteredShutter=read(a,"shutter")?;
    let reviewed_probe=a.get("reviewed_environment").map(|_|read::<ReviewedProbe>(a,"reviewed_environment")).transpose()?;
    let probe_bound=reviewed_probe.as_ref().map(ReviewedProbe::direction_bound).transpose()?.unwrap_or(0);
    let reviewed=ReviewedPlateSequence::open(Path::new(str_arg(a,"plate_directory")?),str_arg(a,"manifest_sha256")?)?;
    let spec=reviewed.spec();let w=spec.width as usize;let h=spec.height as usize;
    let mut runner=RegisteredVolumeRunner::prepare(&scene,&animation,&options,&volume,w,h,spec.first_frame,spec.frame_count,(spec.rate_num,spec.rate_den),shutter,probe_bound)?;
    let calibrated=lens.map(|l|CalibratedGrid::prepare(l,&scene.camera,w,h,options.pixel_grid)).transpose()?;
    runner.admit_camera_lattice(calibrated.as_ref())?;
    // Whole-shot camera, voxel-work and optical-ray admission precede
    // original picture/probe payload checkout and any output publication.
    let mut package=OutputSequence::new(Path::new(str_arg(a,"output_dir")?),spec)?;
    let probe=reviewed_probe.map(|p|p.prepare(package.stage(),spec.gamut,spec.reference_white_nits)).transpose()?;
    let scratch=package.stage().join("reviewed-inputs");std::fs::create_dir(&scratch).map_err(|e|e.to_string())?;
    let mut frame_stats=Vec::with_capacity(spec.frame_count);
    for i in 0..spec.frame_count{
        crate::guard::check();let frame=spec.first_frame+i as i64;
        let plate=reviewed.checkout(frame,&scratch)?;
        let (picture,stats)=runner.render_next(frame,plate,calibrated.as_ref(),probe.as_ref().map(|p|&p.native))?;
        let digest=hash_frame(&picture);let dst=package.frame_path(frame)?;
        write_composite_profile(&picture,dst.to_str().ok_or("invalid UTF-8 staged frame")?,spec.gamut,spec.reference_white_nits,Some((frame,spec.rate_num,spec.rate_den)),calibrated.is_some(),false,false,true)?;
        drop(picture);package.record_frame(frame,Some(&digest))?;
        frame_stats.push(json!({"frame":frame,"stats":stats}));
    }
    std::fs::remove_dir(&scratch).map_err(|e|format!("remove private volume input scratch: {e}"))?;
    let mut provenance=json!({"schema":"kimo.registered-participating-volume.1","registration":registration,
        "source":reviewed.provenance(),"scene":scene,"animation":animation,"options":options,"volume":volume,"shutter":shutter,
        "frame_plan":runner.frames(),"frame_stats":frame_stats,"planned_rays":runner.planned_rays(),"actual_native_optical_rays":runner.actual_rays(),
        "planned_grid_work":runner.planned_grid_work(),"actual_grid_work":runner.actual_grid_work(),"preflight_grid_work":runner.preflight_grid_work(),
        "actual_traversal_work":runner.traversal_work(),"compiled_triangle_samples":runner.compiled_triangle_samples(),"samples_per_pixel":runner.samples_per_pixel(),
        "transport":"exact piecewise constant world voxel Beer optical depth and cell emission; deterministic Gauss-Legendre optical-transmittance-quantile single scattering; actual opaque geometry and finite light segments, virtual GGX attenuated through same medium",
        "photo_terminal":"author-declared frozen radiance, finite known terminal depth; no inferred photo geometry or change to existing photographed surface illumination",
        "phase":"normalized Henyey-Greenstein cosine between direction toward emitter and camera direction into scene",
        "joint_before_resolve":true,"multiple_scattering":false,"arbitrary_transparent_occluders":false});
    if let Some(grid)=&calibrated{provenance["calibrated_lens"]=json!(grid.descriptor());provenance["calibrated_lens_stats"]=json!(grid.stats());}
    if let Some(p)=&probe{provenance["reviewed_environment"]=json!(p.input());provenance["environment_role"]=json!("exact reviewed solid-angle direct source quadrature; no inferred background");}
    let receipt=package.finish_checked(provenance,||{
        reviewed.verify_originals()?;
        if let Some(p)=&probe{p.verify_original()?;}
        Ok(())
    })?;
    let mut response=json!({"package":receipt,"size":[w,h],"first_frame":spec.first_frame,"frame_count":spec.frame_count,
        "rate":{"num":spec.rate_num,"den":spec.rate_den},"registration":registration,"frame_stats":frame_stats,"frame_plan":runner.frames(),
        "planned_rays":runner.planned_rays(),"actual_native_optical_rays":runner.actual_rays(),"planned_grid_work":runner.planned_grid_work(),
        "actual_grid_work":runner.actual_grid_work(),"preflight_grid_work":runner.preflight_grid_work(),"actual_traversal_work":runner.traversal_work(),
        "compiled_triangle_samples":runner.compiled_triangle_samples(),"samples_per_pixel":runner.samples_per_pixel(),
        "joint_before_resolve":true,"source_snapshot_sha_verified":true,"output_words_reopened_verified":true,"multiple_scattering":false});
    if let Some(grid)=&calibrated{response["calibrated_lens_stats"]=json!(grid.stats());}
    Ok(response)
}

fn interactive_mesh_light_command()->Command{
    Command{
        name:"render_scene3d_registered_mesh_light_sequence",
        description:"Render true finite native virtual mesh emitters and their interactive colored lighting into a reviewed registered photographic shot. Explicit material-bound actual transformed triangle emitters, one-sided emitted radiance, opaque black single-sided backs, equal-area centroid samples, genuine geometric occlusion and finite emitter endpoints. Actual ordinary virtual CGI direct GGX receives the same mesh light. A finite authored known Lambertian photographic receiver with explicit RGB reflectance adds only rho/pi times visible virtual mesh irradiance to immutable original baseline, no guessed captured light or reflectance, no legacy multiplicative shadow ratio or screen glow. Optional static authored opaque real holdouts preserve original photo and block light. Native rigid node/camera/direct baseline light animation, exact rational shutter and matched pinhole or Brown-Conrady center camera; baseline ordinary direct lights shade CG only. Strict underresolved near-field, crossing/behind geometry, unsupported transport, invalid radiance/reflectance and conservative whole-shot sample/ray/geometry budgets refuse. Atomic canonical verified opaque FLOAT32 EXR sequence, exact original pixels outside explicit influence.",
        mutates:false,
        schema:obj(vec![
            ("scene",json!({"type":"object","description":"Explicit rigid native untextured opaque primitive/indexed stream scene, one-sided geometry/material for emitters."})),
            ("animation",json!({"type":"object","description":"Existing rigid native node TRS, frame-center camera and baseline direct light animation. Real holdout nodes static."})),
            ("options",json!({"type":"object","properties":{
                "receiver":{"type":"object","description":"Explicit finite authored one-sided photograph-matched rectangle; no inferred geometry."},
                "reflectance_rgb":{"type":"array","minItems":3,"maxItems":3,"items":{"type":"number","minimum":0,"maximum":1}},
                "photo_light_contract":{"type":"string","const":"additive_virtual_mesh_only_preserve_original_baseline"},
                "pixel_grid":{"type":"integer","enum":[1,2,4]},
                "real_holdout_nodes":{"type":"array","maxItems":64,"items":{"type":"integer","minimum":0}},
                "suns":{"type":"array","items":{"type":"object"}},
                "area_lights":area_light_array_schema()},
                "required":["receiver","reflectance_rgb","photo_light_contract","pixel_grid"],"additionalProperties":false})),
            ("mesh_emitters",json!({"type":"array","minItems":1,"maxItems":16,"items":{"type":"object","properties":{
                "material":{"type":"integer","minimum":0,"description":"Unique instantiated one-sided native material index"},
                "radiance":{"type":"array","minItems":3,"maxItems":3,"items":{"type":"number","minimum":0,"maximum":1000000000}},
                "subdivisions":{"type":"integer","enum":[1,2,4,8,16,32],"description":"n^2 equal-area interior samples per actual transformed emitting triangle"}},
                "required":["material","radiance","subdivisions"],"additionalProperties":false}})),
            ("plate_directory",s("absolute verified original scene-linear opaque nonnegative EXR sequence")),
            ("manifest_sha256",s("exact reviewed original manifest SHA256")),
            ("registration",json!({"type":"string","enum":["per_frame_frozen_pinhole","per_frame_frozen_brown_conrady"]})),
            ("calibrated_lens",json!({"type":"object","description":"Exact authored original raster Brown-Conrady calibration; required only in matching registration."})),
            ("shutter",json!({"type":"object","description":"Exact rational frame-period offsets, denominator 1..4096, 1/2/4/8 samples."})),
            ("output_dir",s("new absolute verified EXR sequence directory; no overwrite")),
        ],&["scene","animation","options","mesh_emitters","plate_directory","manifest_sha256","registration","shutter","output_dir"]),
        run:run_interactive_mesh_light
    }
}
fn run_interactive_mesh_light(_: &mut Session,a:&Value)->Result<Value,String>{
    use crate::ext::verified_exr_sequence::{hash_frame,input_plate::ReviewedPlateSequence,output_package::OutputSequence};
    use crate::threed::{animate::Animation,scene_beauty::{CalibratedGrid,CalibratedLens,InteractiveMeshEmitter,InteractiveLightOptions,RegisteredInteractiveLightRunner,RegisteredShutter}};
    let keys=["scene","animation","options","mesh_emitters","plate_directory","manifest_sha256","registration","calibrated_lens","shutter","output_dir"];
    if a.as_object().is_none_or(|m|m.keys().any(|k|!keys.contains(&k.as_str()))){
        return Err("unsupported_photographic_mesh_light: unknown argument, no arbitrary transparent/recursive/other optical transport or inferred baseline".into());
    }
    let registration=str_arg(a,"registration")?;
    let lens=match (registration,a.get("calibrated_lens")){
        ("per_frame_frozen_pinhole",None)=>None,
        ("per_frame_frozen_brown_conrady",Some(_))=>Some(read::<CalibratedLens>(a,"calibrated_lens")?),
        _=>return Err("invalid_photographic_mesh_light: explicit matched camera registration and calibrated_lens agreement required".into())
    };
    let scene:Scene=read(a,"scene")?;let animation:Animation=read(a,"animation")?;
    let options:InteractiveLightOptions=read(a,"options")?;let emitters:Vec<InteractiveMeshEmitter>=read(a,"mesh_emitters")?;
    let shutter:RegisteredShutter=read(a,"shutter")?;
    let reviewed=ReviewedPlateSequence::open(Path::new(str_arg(a,"plate_directory")?),str_arg(a,"manifest_sha256")?)?;
    let spec=reviewed.spec();let w=spec.width as usize;let h=spec.height as usize;
    let mut runner=RegisteredInteractiveLightRunner::prepare(&scene,&animation,&options,&emitters,w,h,spec.first_frame,spec.frame_count,(spec.rate_num,spec.rate_den),shutter)?;
    let calibrated=lens.map(|l|CalibratedGrid::prepare(l,&scene.camera,w,h,options.pixel_grid)).transpose()?;
    let mut package=OutputSequence::new(Path::new(str_arg(a,"output_dir")?),spec)?;
    let scratch=package.stage().join("reviewed-inputs");std::fs::create_dir(&scratch).map_err(|e|e.to_string())?;
    let mut frame_stats=Vec::with_capacity(spec.frame_count);
    for i in 0..spec.frame_count{
        crate::guard::check();let frame=spec.first_frame+i as i64;
        let plate=reviewed.checkout(frame,&scratch)?;
        let (picture,stats)=runner.render_next(frame,plate,calibrated.as_ref())?;
        let digest=hash_frame(&picture);let dst=package.frame_path(frame)?;
        write_composite_profile(&picture,dst.to_str().ok_or("invalid UTF-8 staged frame")?,spec.gamut,spec.reference_white_nits,Some((frame,spec.rate_num,spec.rate_den)),calibrated.is_some(),false,false,false)?;
        drop(picture);package.record_frame(frame,Some(&digest))?;
        frame_stats.push(json!({"frame":frame,"stats":stats}));
    }
    std::fs::remove_dir(&scratch).map_err(|e|format!("remove private active mesh light plate scratch: {e}"))?;
    let mut provenance=json!({"schema":"kimo.registered-interactive-mesh-light.1","registration":registration,
        "source":reviewed.provenance(),"scene":scene,"animation":animation,"options":options,"mesh_emitters":emitters,"shutter":shutter,
        "frame_plan":runner.frames(),"frame_stats":frame_stats,"planned_primary_subsamples":runner.planned_primary(),
        "planned_rays":runner.planned_rays(),"actual_native_rays":runner.actual_rays(),"planned_evaluation_envelope":runner.planned_evaluations(),
        "actual_traversal_work":runner.traversal_work(),"compiled_triangle_samples":runner.compiled_triangle_samples(),"samples_per_pixel":runner.samples_per_pixel(),
        "transport":"actual transformed finite mesh triangles with exact area-weighted deterministic centroid quadrature, emitted geometric cosine and finite physical visibility; native GGX ordinary virtual shading",
        "photo_contract":"immutable original captured baseline P + explicit diffuse RGB reflectance/pi times newly inserted visible mesh irradiance. Baseline direct lights for CG only; no subtraction or legacy multiplicative ratio; known opaque real holdouts preserve original photographed pixels",
        "emitter_camera_contract":"front emits authored RGB radiance, single-sided backfaces are black opaque; all actual triangles on the declared photo-facing side at each shutter tap; no glow effect",
        "joint_before_resolve":true,"inferred_photo_reflectance":false,"inferred_photo_lighting":false});
    if let Some(grid)=&calibrated{provenance["calibrated_lens"]=json!(grid.descriptor());provenance["calibrated_lens_stats"]=json!(grid.stats());}
    let receipt=package.finish_checked(provenance,||reviewed.verify_originals())?;
    let mut response=json!({"package":receipt,"size":[w,h],"first_frame":spec.first_frame,"frame_count":spec.frame_count,
        "rate":{"num":spec.rate_num,"den":spec.rate_den},"registration":registration,"frame_stats":frame_stats,"frame_plan":runner.frames(),
        "planned_primary_subsamples":runner.planned_primary(),"planned_rays":runner.planned_rays(),"actual_native_rays":runner.actual_rays(),
        "planned_evaluation_envelope":runner.planned_evaluations(),"actual_traversal_work":runner.traversal_work(),
        "compiled_triangle_samples":runner.compiled_triangle_samples(),"samples_per_pixel":runner.samples_per_pixel(),
        "joint_before_resolve":true,"source_snapshot_sha_verified":true,"output_words_reopened_verified":true,
        "photo_light_contract":"additive_virtual_mesh_only_preserve_original_baseline"});
    if let Some(grid)=&calibrated{response["calibrated_lens_stats"]=json!(grid.stats());}
    Ok(response)
}

fn validate_cloth_scene(scene:&Scene,cfg:&crate::threed::scene_cloth::Config)->Result<(),String>{
    use crate::threed::scene::Source;
    if scene.sources.len()>64||scene.materials.len()>64||scene.nodes.len()>256{
        return Err("limit_exceeded: native cloth scene descriptor count".into());
    }
    let Some(Source::Stream{stream})=scene.sources.get(cfg.source)else{return Err("invalid_native_cloth: explicit indexed cloth source required".into());};
    if stream.vertices.len()>4096||stream.indices.len()>8192{return Err("limit_exceeded: native cloth source topology".into());}
    if scene.sources.iter().any(|s|!matches!(s,Source::Stream{..}|Source::Primitive{..}))||
        scene.materials.iter().any(|m|[&m.base,&m.metal_rough,&m.occlusion,&m.normal].iter().any(|s|s.is_some())){
        return Err("unsupported_native_cloth: first profile explicit untextured rigid primitive/stream plus one coherent fabric; no combined skin/optical/mapped roles".into());
    }
    let(mut v,mut t)=(0usize,0usize);
    for src in &scene.sources{
        let(nv,nt)=match src{Source::Stream{stream}=>(stream.vertices.len(),stream.indices.len()),Source::Primitive{primitive}=>primitive.counts()?,_=>unreachable!()};
        v=v.checked_add(nv).ok_or("limit_exceeded: native cloth source vertices")?;
        t=t.checked_add(nt).ok_or("limit_exceeded: native cloth source triangles")?;
        if v>500_000||t>250_000{return Err("limit_exceeded: native cloth scene topology".into());}
    }
    crate::threed::scene::validate(scene)?;
    Ok(())
}
fn cloth_params_schema()->Value{
    json!({"type":"object","description":"One native explicit fabric source; source-local units, exact tick-zero rest pins, physical XPBD stretch/dihedral, optional exact axis plane.",
        "properties":{
            "source":{"type":"integer","minimum":0},"start_frame":{"type":"integer","minimum":0,"maximum":1000000},
            "steps_per_frame":{"type":"integer","minimum":1,"maximum":64},"iterations":{"type":"integer","minimum":1,"maximum":32},
            "surface_density":{"type":"number","minimum":0.0001,"maximum":100000},
            "stretch_compliance":{"type":"number","minimum":0,"maximum":1000},"bend_compliance":{"type":"number","minimum":0,"maximum":1000},
            "gravity":{"type":"array","minItems":3,"maxItems":3,"items":{"type":"number"}},
            "initial_velocity":{"type":"array","minItems":3,"maxItems":3,"items":{"type":"number"}},
            "velocity_damping_per_second":{"type":"number","minimum":0,"maximum":100},
            "wind_velocity":{"type":"array","minItems":3,"maxItems":3,"items":{"type":"number"}},
            "air_density":{"type":"number","minimum":0,"maximum":100},"drag_coefficient":{"type":"number","minimum":0,"maximum":10},
            "pins":{"type":"array","items":{"type":"object","description":"vertex and strictly increasing keys [{tick, position}], first exact original vertex at tick zero."}},
            "plane":{"type":["object","null"],"description":"Optional frictionless inward-velocity-canceling halfspace {axis:0/1/2,positive:bool,offset,thickness}; offset+thickness exactly FLOAT32 representable."}},
        "required":["source","start_frame","steps_per_frame","iterations","surface_density","stretch_compliance","bend_compliance","gravity","initial_velocity","velocity_damping_per_second","wind_velocity","air_density","drag_coefficient","pins","plane"],"additionalProperties":false})
}
fn cloth_sequence_command()->Command{
    Command{
        name:"render_scene3d_registered_cloth_sequence",
        description:"Simulate actual triangulated fabric and render the resulting native geometry at each shutter tap. Area masses, authored gravity, relative-air facet pressure, deterministic XPBD rest-edge stretch and rest-dihedral hinge bending, exact tick-indexed pins and optional frictionless axis-plane contact. Every exact registered shutter midpoint must align to the explicit rational simulation substep grid. Actual cached posed native indexed triangles and recomputed smooth normals/UV tangents are used before real BVH visibility, lighting and shadow resolve, not picture warps. Strict coherent indexed fabric, static proper rigid source placement, bounded fixed topology, no self-collision/tearing/arbitrary body contact or inferred photographed wind/depth. Whole-shot typed limits/refusals, exact reviewed original photograph and verified opaque FLOAT32 EXR sequence atomic publication.",
        mutates:false,
        schema:obj(vec![
            ("scene",json!({"type":"object","description":"Native explicit opaque untextured primitive/stream scene; one coherent open cloth stream."})),
            ("animation",json!({"type":"object","description":"Native camera/direct lights and noncloth rigid node rails. Cloth placements must be static proper rigid transforms."})),
            ("options",json!({"type":"object","description":"Ordinary native finite planar registered photo shadow receiver, explicit ambient/pixel grid and direct light options."})),
            ("cloth",cloth_params_schema()),
            ("plate_directory",s("absolute verified original opaque scene-linear EXR sequence directory")),
            ("manifest_sha256",s("exact reviewed manifest SHA256")),
            ("registration",json!({"type":"string","enum":["per_frame_frozen_pinhole","per_frame_frozen_brown_conrady"]})),
            ("calibrated_lens",json!({"type":"object","description":"Exact original raster authored Brown-Conrady calibration, only in matching registration."})),
            ("shutter",json!({"type":"object","description":"Exact rational frame offset shutter; all tap times must equal integer cloth simulation ticks."})),
            ("output_dir",s("new absolute verified output directory; no overwrite")),
        ],&["scene","animation","options","cloth","plate_directory","manifest_sha256","registration","shutter","output_dir"]),
        run:run_cloth_sequence
    }
}
fn cloth_cache_command()->Command{
    Command{
        name:"simulate_scene3d_cloth_cache",
        description:"Simulate deterministic native indexed fabric and return the bounded source-local tick cache. Includes positions, velocities, posed indexed streams and exact hashes. Same rational substep clock, area mass, aerodynamic pressure, XPBD stretch/rest-dihedral bending, pin and optional exact plane contact as registered cloth geometry. Explicit sampled ticks, no image mutation or inferred cloth motion/self-collision/tearing.",
        mutates:false,
        schema:obj(vec![
            ("scene",json!({"type":"object","description":"Explicit native source scene containing a coherent indexed cloth stream at static proper rigid placement."})),
            ("cloth",cloth_params_schema()),
            ("rate",json!({"type":"object","properties":{"num":{"type":"integer"},"den":{"type":"integer"}},"required":["num","den"],"additionalProperties":false})),
            ("sample_ticks",json!({"type":"array","minItems":1,"maxItems":256,"items":{"type":"integer","minimum":0,"maximum":4096}})),
        ],&["scene","cloth","rate","sample_ticks"]),
        run:run_cloth_cache
    }
}
fn run_cloth_cache(_: &mut Session,a:&Value)->Result<Value,String>{
    #[derive(Deserialize)]#[serde(deny_unknown_fields)]struct Rate{num:i64,den:i64}
    let keys=["scene","cloth","rate","sample_ticks"];
    if a.as_object().is_none_or(|m|m.keys().any(|k|!keys.contains(&k.as_str()))){return Err("unsupported_native_cloth: unknown simulation input".into());}
    let scene:Scene=read(a,"scene")?;let cfg:crate::threed::scene_cloth::Config=read(a,"cloth")?;
    validate_cloth_scene(&scene,&cfg)?;
    let rate:Rate=read(a,"rate")?;let ticks:Vec<u32>=read(a,"sample_ticks")?;
    let b=crate::threed::scene_cloth::bake(&scene,&cfg,(rate.num,rate.den),&ticks,true)?;
    let samples:Vec<Value>=b.poses.iter().zip(&b.ticks).zip(&b.receipt.samples).map(|((p,tick),r)|json!({"tick":tick,"positions":p.positions,"velocities":p.velocities,"stream":p.stream,"receipt":r})).collect();
    Ok(json!({"simulation":b.receipt,"samples":samples,"source_local":true,"no_interpolated_motion":true,"self_collision":false}))
}

fn curve_source_schema()->Value{
    let vector=json!({"type":"array","minItems":3,"maxItems":3,"items":{"type":"number"}});
    let knot=json!({"type":"object","properties":{"position":vector.clone(),"tangent":vector.clone(),
        "radius":{"type":"number","minimum":0.00001,"maximum":100},"radius_tangent":{"type":"number"}},
        "required":["position","tangent","radius","radius_tangent"],"additionalProperties":false});
    json!({"type":"object","properties":{"strands":{"type":"array","minItems":1,"maxItems":256,"items":{
        "type":"object","properties":{
            "knots":{"type":"array","minItems":2,"maxItems":33,"items":knot},"seam_reference":vector,
            "axial_steps_per_segment":{"type":"integer","minimum":2,"maximum":32},
            "radial_sides":{"type":"integer","minimum":8,"maximum":32}},
        "required":["knots","seam_reference","axial_steps_per_segment","radial_sides"],"additionalProperties":false}}},
        "required":["strands"],"additionalProperties":false})
}
fn curve_stream_command()->Command{
    Command{
        name:"generate_scene3d_curve_sweeps",
        description:"Generate actual indexed native FLOAT32 opaque tapered cubic open C1 strand/tube geometry, not screen-space lines or cards. Explicit shared center and radius derivatives at knots, positive cubic radius controls, finite derivative cone and conservative local radius-curvature admission, discrete minimal-rotation transported circular rings, exact coincident UV seam, hard planar end caps, smooth normals and longitudinal tangents from actual rounded facets/UV derivatives. Returns bounded reusable native stream and geometry/hash/regularity receipt. No closed loops, global self-intersection guarantee, hair multiple scattering or transmission.",
        mutates:false,
        schema:obj(vec![("curve_source",curve_source_schema())],&["curve_source"]),
        run:run_curve_stream
    }
}
fn run_curve_stream(_: &mut Session,a:&Value)->Result<Value,String>{
    if a.as_object().is_none_or(|m|m.keys().any(|k|k!="curve_source")){return Err("unsupported_native_curve: unknown source argument".into());}
    let s:crate::threed::scene_curves::CurveSource=read(a,"curve_source")?;
    let(stream,stats)=crate::threed::scene_curves::diagnostic(&s)?;
    Ok(json!({"stream":stream,"stats":stats,"opaque_finite_geometry":true,"source_local":true,
        "global_self_intersection_certificate":false,"hair_multiple_scattering_or_transmission":false}))
}
fn curve_sequence_command()->Command{
    Command{
        name:"render_scene3d_registered_curve_sequence",
        description:"Render true native finite tapered cubic curve/strand swept triangle sources into a reviewed photographic shot. Append bounded curve_sources and explicit rigid curve_nodes to the ordinary opaque untextured scene. Shared C1 cubic Hermite position/radius knots, locally regular derivative cone/radius-curvature envelope, actual transported round rings, exact side UV seam, hard end caps and rounded-facet smooth frames. Actual generated native triangles enter ordinary GGX, nearest BVH visibility, depth and geometric shadows at exact rational shutter taps, including rigid curve node translation/rotation animation. No cards, screen-space glow, hair transmission/multiple scattering, skin/deformation/other optical roles, self-intersection or global pixel-error claim. Strict bounded source/instance/tap work, verified original photo and atomic canonical FLOAT32 EXR sequence.",
        mutates:false,
        schema:obj(vec![
            ("scene",json!({"type":"object","description":"Ordinary explicit untextured opaque native primitive/stream scene; curve sources/nodes appended separately."})),
            ("curve_sources",json!({"type":"array","minItems":1,"maxItems":64,"items":curve_source_schema()})),
            ("curve_nodes",json!({"type":"array","minItems":1,"maxItems":256,"items":{"type":"object","properties":{
                "source":{"type":"integer","minimum":0,"description":"Relative index into curve_sources"},
                "material":{"type":"integer","minimum":0,"description":"Index into ordinary scene.materials"},
                "world":{"type":"array","minItems":4,"maxItems":4,"items":{"type":"array","minItems":4,"maxItems":4,"items":{"type":"number"}}}},
                "required":["source","material","world"],"additionalProperties":false}})),
            ("animation",json!({"type":"object","description":"Ordinary native node/camera/light rails; appended curve node index equals ordinary scene.nodes length plus relative curve_nodes index; curve nodes rigid TR only, unit scale."})),
            ("options",json!({"type":"object","description":"Ordinary native finite authored photographic planar receiver, explicit ambient, pixel grid and direct light options."})),
            ("plate_directory",s("absolute verified original opaque scene-linear EXR sequence directory")),
            ("manifest_sha256",s("exact reviewed manifest SHA256")),
            ("registration",json!({"type":"string","enum":["per_frame_frozen_pinhole","per_frame_frozen_brown_conrady"]})),
            ("calibrated_lens",json!({"type":"object","description":"Exact authored Brown-Conrady calibration for still-distorted matching registration only."})),
            ("shutter",json!({"type":"object","description":"Exact rational source shutter offsets and interior midpoint samples."})),
            ("output_dir",s("new absolute verified output directory; no overwrite")),
        ],&["scene","curve_sources","curve_nodes","animation","options","plate_directory","manifest_sha256","registration","shutter","output_dir"]),
        run:run_curve_sequence
    }
}

fn radiosity_materials_schema()->Value{
    json!({"type":"array","minItems":1,"maxItems":64,"items":{"type":"object","properties":{
        "material":{"type":"integer","minimum":0},
        "reflectance_rgb":{"type":"array","minItems":3,"maxItems":3,"items":{"type":"number","minimum":0,"maximum":0.95}},
        "emitted_radiance":{"type":"array","minItems":3,"maxItems":3,"items":{"type":"number","minimum":0,"maximum":1000000}}},
        "required":["material","reflectance_rgb","emitted_radiance"],"additionalProperties":false}})
}
fn radiosity_config_schema()->Value{
    json!({"type":"object","properties":{
        "subdivisions":{"type":"integer","enum":[1,2,4,8,16],"description":"Equal-area interior quadrature n^2 samples per actual finite triangle."},
        "max_iterations":{"type":"integer","minimum":1,"maximum":128},
        "max_absolute_error":{"type":"number","minimum":0.000000000001,"maximum":100,"description":"Required certified infinity error for exact represented symmetric discrete exchange/area solution, not continuous quadrature error."}},
        "required":["subdivisions","max_iterations","max_absolute_error"],"additionalProperties":false})
}
fn radiosity_diagnostic_command()->Command{
    Command{
        name:"solve_scene3d_diffuse_radiosity",
        description:"Solve actual finite-area multi-bounce diffuse global illumination on bounded static native opaque triangles. One-sided explicit pure Lambertian materials with known RGB reflectance <=0.95 and emitted radiance; no external direct lights or environment. Actual transformed triangle equal-area quadrature, nearest finite opaque visibility excluding exactly connection endpoints, authoritative reciprocal symmetric represented exchange matrix, strict near-field/cell separation and conservative row sums <=1 without clipping. Deterministic nonnegative Jacobi solution of L=E+rho/A*G L, directed-rounding a-posteriori contraction residual bound on the exact represented discrete equation and energy accounting. Returns native actual patch radiances, exchange/area, work and certificates. No specular/transparency, unknown photographed bounce or universal continuous transport error claim.",
        mutates:false,
        schema:obj(vec![
            ("scene",json!({"type":"object","description":"Static bounded explicit opaque primitive/stream native scene; every used material one-sided untextured metallic 0, roughness 1, albedo equals bound reflectance; lights empty."})),
            ("radiosity_materials",radiosity_materials_schema()),
            ("radiosity",radiosity_config_schema()),
        ],&["scene","radiosity_materials","radiosity"]),
        run:run_radiosity_diagnostic
    }
}
fn run_radiosity_diagnostic(_: &mut Session,a:&Value)->Result<Value,String>{
    use crate::threed::scene_beauty::{solve_diffuse_radiosity,RadiosityConfig,RadiosityMaterial};
    let keys=["scene","radiosity_materials","radiosity"];
    if a.as_object().is_none_or(|m|m.keys().any(|k|!keys.contains(&k.as_str()))){return Err("unsupported_native_radiosity: unknown input or transport role".into());}
    let scene:Scene=read(a,"scene")?;
    let materials:Vec<RadiosityMaterial>=read(a,"radiosity_materials")?;let cfg:RadiosityConfig=read(a,"radiosity")?;
    let solution=solve_diffuse_radiosity(&scene,&materials,cfg)?;
    Ok(json!({"solution":solution,"actual_native_finite_geometry":true,"multi_bounce_diffuse":true,
        "exact_represented_discrete_equation":"L=E+rho/A*G L; symmetric represented G and positive represented areas define exact discrete coefficients",
        "continuous_transport_error_certified":false,"specular_transmission":false}))
}
fn radiosity_sequence_command()->Command{
    Command{
        name:"render_scene3d_registered_radiosity_sequence",
        description:"Render true finite-area multi-bounce native diffuse color bleeding into reviewed opaque photographic frames. Static actual one-sided native triangle patches, explicit known Lambertian reflectance and nonnegative emission, reciprocal symmetric finite area exchange using opaque finite endpoint BVH visibility, strict row sums and near-field admission (never clipped). Contraction-residual certified exact represented discrete radiosity solved once; actual nearest opaque front triangle returns converged piecewise-constant diffuse radiance, back face black opaque. Known finite authored photo receiver adds only newly inserted virtual emitted/reflected light P+rho_photo/pi visible finite irradiance, never subtracts existing captured light or treats photo as inferred emitter. Static geometry and emission; authored frame-center registered camera, one exact center shutter sample, spatial grid; bounded patch/solver/rays, canonical atomic immutable-source FLOAT32 EXR sequence. No GGX/specular/transmission/environment, hidden geometry or continuous GI error claim.",
        mutates:false,
        schema:obj(vec![
            ("scene",json!({"type":"object","description":"Static explicit native primitive/indexed stream scene, one-sided untextured pure Lambertian material, no direct lights."})),
            ("animation",json!({"type":"object","description":"Optional native frame-center camera rails only; no geometry or light animation."})),
            ("radiosity_materials",radiosity_materials_schema()),("radiosity",radiosity_config_schema()),
            ("options",json!({"type":"object","properties":{
                "receiver":{"type":"object","description":"Explicit finite authored known Lambertian photographic plane, not recovered depth."},
                "reflectance_rgb":{"type":"array","minItems":3,"maxItems":3,"items":{"type":"number","minimum":0,"maximum":1}},
                "photo_light_contract":{"type":"string","const":"additive_virtual_diffuse_emission_and_reflection_preserve_original_baseline"},
                "pixel_grid":{"type":"integer","enum":[1,2,4]}},
                "required":["receiver","reflectance_rgb","photo_light_contract","pixel_grid"],"additionalProperties":false})),
            ("plate_directory",s("absolute verified original opaque nonnegative scene-linear EXR sequence directory")),
            ("manifest_sha256",s("exact reviewed original manifest SHA256")),
            ("registration",json!({"type":"string","enum":["per_frame_frozen_pinhole","per_frame_frozen_brown_conrady"]})),
            ("calibrated_lens",json!({"type":"object","description":"Exact reviewed authored original raster calibration for still-distorted registration only."})),
            ("shutter",json!({"type":"object","description":"Static diffuse scene requires one exact frame-center shutter sample, both offsets zero."})),
            ("output_dir",s("new absolute verified EXR output directory; no overwrite")),
        ],&["scene","animation","radiosity_materials","radiosity","options","plate_directory","manifest_sha256","registration","shutter","output_dir"]),
        run:run_radiosity_sequence
    }
}
fn run_radiosity_sequence(_: &mut Session,a:&Value)->Result<Value,String>{
    use crate::ext::verified_exr_sequence::{hash_frame,input_plate::ReviewedPlateSequence,output_package::OutputSequence};
    use crate::threed::{animate::Animation,scene_beauty::{CalibratedGrid,CalibratedLens,RadiosityConfig,RadiosityMaterial,RadiosityPhotoOptions,RegisteredRadiosityRunner,RegisteredShutter}};
    let keys=["scene","animation","radiosity_materials","radiosity","options","plate_directory","manifest_sha256",
        "registration","calibrated_lens","shutter","output_dir"];
    if a.as_object().is_none_or(|m|m.keys().any(|k|!keys.contains(&k.as_str()))){return Err("unsupported_photographic_radiosity: unknown material or transport/animation argument".into());}
    let registration=str_arg(a,"registration")?;
    let lens=match(registration,a.get("calibrated_lens")){
        ("per_frame_frozen_pinhole",None)=>None,
        ("per_frame_frozen_brown_conrady",Some(_))=>Some(read::<CalibratedLens>(a,"calibrated_lens")?),
        _=>return Err("invalid_photographic_radiosity: explicit matching pinhole or Brown-Conrady center registration required".into()),
    };
    let scene:Scene=read(a,"scene")?;let animation:Animation=read(a,"animation")?;
    let materials:Vec<RadiosityMaterial>=read(a,"radiosity_materials")?;let cfg:RadiosityConfig=read(a,"radiosity")?;
    let options:RadiosityPhotoOptions=read(a,"options")?;let shutter:RegisteredShutter=read(a,"shutter")?;
    let reviewed=ReviewedPlateSequence::open(Path::new(str_arg(a,"plate_directory")?),str_arg(a,"manifest_sha256")?)?;
    let spec=reviewed.spec();let(w,h)=(spec.width as usize,spec.height as usize);
    // All finite exchange and convergence, geometry/plane and work gates
    // are complete before checking out or decoding any original frame.
    let mut runner=RegisteredRadiosityRunner::prepare(&scene,&animation,&options,&materials,cfg,w,h,spec.first_frame,
        spec.frame_count,(spec.rate_num,spec.rate_den),shutter)?;
    let calibrated=lens.map(|l|CalibratedGrid::prepare(l,&scene.camera,w,h,options.pixel_grid)).transpose()?;
    let mut package=OutputSequence::new(Path::new(str_arg(a,"output_dir")?),spec)?;
    let scratch=package.stage().join("reviewed-inputs");std::fs::create_dir(&scratch).map_err(|e|e.to_string())?;
    let mut frame_stats=Vec::with_capacity(spec.frame_count);
    for i in 0..spec.frame_count{
        crate::guard::check();let frame=spec.first_frame+i as i64;
        let plate=reviewed.checkout(frame,&scratch)?;
        let (picture,stats)=runner.render_next(frame,plate,calibrated.as_ref())?;
        let digest=hash_frame(&picture);let dst=package.frame_path(frame)?;
        write_composite_profile(&picture,dst.to_str().ok_or("invalid UTF-8 staged frame")?,spec.gamut,spec.reference_white_nits,
            Some((frame,spec.rate_num,spec.rate_den)),calibrated.is_some(),false,false,false)?;
        drop(picture);package.record_frame(frame,Some(&digest))?;
        frame_stats.push(json!({"frame":frame,"stats":stats}));
    }
    std::fs::remove_dir(&scratch).map_err(|e|format!("remove private diffuse radiosity input scratch: {e}"))?;
    let mut provenance=json!({"schema":"kimo.registered-static-diffuse-radiosity.1","registration":registration,
        "source":reviewed.provenance(),"scene":scene,"animation":animation,"radiosity_materials":materials,"radiosity":cfg,
        "options":options,"shutter":shutter,"solution":runner.receipt(),"frame_plan":runner.frames(),"frame_stats":frame_stats,
        "planned_rays":runner.planned_rays(),"actual_native_rays":runner.actual_rays(),"planned_primary":runner.planned_primary(),
        "planned_photo_evaluations":runner.planned_photo_evaluations(),"actual_traversal_work":runner.traversal_work(),
        "samples_per_pixel":runner.samples_per_pixel(),"transport":"actual one-sided finite triangle equal-area reciprocal exchange, opaque finite visibility, represented discrete L=E+rho/A*G L with directed-rounding contraction residual bound",
        "photo_contract":"additive known diffuse receiver from newly inserted virtual emitted and reflected radiance; no unknown photo emission, existing baseline subtraction, GGX, specular or transmission",
        "solved_once_static_geometry":true,"continuous_transport_error_certified":false,"joint_before_resolve":true});
    if let Some(grid)=&calibrated{provenance["calibrated_lens"]=json!(grid.descriptor());provenance["calibrated_lens_stats"]=json!(grid.stats());}
    let receipt=package.finish_checked(provenance,||reviewed.verify_originals())?;
    let mut response=json!({"package":receipt,"size":[w,h],"first_frame":spec.first_frame,"frame_count":spec.frame_count,
        "rate":{"num":spec.rate_num,"den":spec.rate_den},"registration":registration,"frame_stats":frame_stats,"frame_plan":runner.frames(),
        "radiosity_solution":runner.receipt(),"planned_primary":runner.planned_primary(),"planned_rays":runner.planned_rays(),
        "actual_native_rays":runner.actual_rays(),"planned_photo_evaluations":runner.planned_photo_evaluations(),
        "actual_traversal_work":runner.traversal_work(),"samples_per_pixel":runner.samples_per_pixel(),
        "solved_once_static_geometry":true,"joint_before_resolve":true,"source_snapshot_sha_verified":true,
        "output_words_reopened_verified":true,"continuous_transport_error_certified":false});
    if let Some(grid)=&calibrated{response["calibrated_lens_stats"]=json!(grid.stats());}
    Ok(response)
}

fn glossy_emissions_schema()->Value{
    json!({"type":"array","maxItems":64,"items":{"type":"object","properties":{
        "material":{"type":"integer","minimum":0},
        "radiance":{"type":"array","minItems":3,"maxItems":3,"items":{"type":"number","minimum":0,"maximum":1000000000}}},
        "required":["material","radiance"],"additionalProperties":false}})
}
fn glossy_config_schema()->Value{
    json!({"type":"object","properties":{
        "samples":{"type":"integer","enum":[16,64,256,1024],"description":"Deterministic unconditional equal-probability visible GGX normal sample strata."},
        "escape_radiance_rgb":{"type":"array","minItems":3,"maxItems":3,"items":{"type":"number","minimum":0,"maximum":1000000000},
            "description":"Explicit constant virtual reflected escape radiance; no primary background, inferred photo or second direct environment."}},
        "required":["samples","escape_radiance_rgb"],"additionalProperties":false})
}
fn glossy_diagnostic_command()->Command{
    Command{
        name:"inspect_scene3d_glossy_quadrature",
        description:"Measure deterministic visible-GGX-normal (VNDF) isotropic metallic single-scatter quadrature for one explicit normal/view/F0/roughness. Returns all microfacet and reflection directions, unconditional acceptance/rejection, bounded F-Schlick times height-correlated Smith G2/G1 sample weights, and measured directional single-scatter albedo. Below geometric hemisphere is zero without renormalization. Not a claimed universal continuous angular error bound, anisotropic or multiple-scatter microfacet model.",
        mutates:false,
        schema:obj(vec![
            ("normal",json!({"type":"array","minItems":3,"maxItems":3,"items":{"type":"number"}})),
            ("view",json!({"type":"array","minItems":3,"maxItems":3,"items":{"type":"number"}})),
            ("f0_rgb",json!({"type":"array","minItems":3,"maxItems":3,"items":{"type":"number","minimum":0,"maximum":1}})),
            ("roughness",json!({"type":"number","minimum":0.12,"maximum":1})),
            ("samples",json!({"type":"integer","enum":[16,64,256,1024]})),
        ],&["normal","view","f0_rgb","roughness","samples"]),
        run:run_glossy_diagnostic
    }
}
fn run_glossy_diagnostic(_: &mut Session,a:&Value)->Result<Value,String>{
    use crate::threed::scene_beauty::inspect_glossy_quadrature;
    let keys=["normal","view","f0_rgb","roughness","samples"];
    if a.as_object().is_none_or(|m|m.keys().any(|k|!keys.contains(&k.as_str()))){return Err("unsupported_native_glossy: unknown quadrature argument".into());}
    let receipt=inspect_glossy_quadrature(read(a,"normal")?,read(a,"view")?,read(a,"f0_rgb")?,read(a,"roughness")?,read(a,"samples")?)?;
    Ok(json!({"quadrature":receipt,"profile":"isotropic_visible_ggx_single_scatter","below_hemisphere_zero":true,
        "pdf_cancelled_weight":"F_Schlick * G2_height_correlated / G1_view","continuous_error_certified":false}))
}
fn glossy_sequence_command()->Command{
    Command{
        name:"render_scene3d_registered_glossy_sequence",
        description:"Render ray-traced isotropic rough metallic reflections on actual native triangles in a reviewed photo shot, not a blurred mirror. Explicit selected opaque metallic=1 F0=albedo RGB and roughness .12..1 use actual facet normals and unconditional deterministic visible-GGX-normal samples, physically bounded single-scatter height-correlated Smith G2/G1 times Schlick weight. Each valid reflected ray resolves nearest actual opaque BVH face excluding only origin triangle; front explicit emission, ordinary direct GGX from reflected view through actual finite/directional shadow rays, or known constant virtual escape. Opaque backs black, secondary glossy terminates at direct-only, no recursive, anisotropic, microfacet multiple scattering, textures or mesh emitter double counting. Exact rational geometric/analytic-light shutter taps with registered frozen center camera. Explicit authored photo plane is a primary terminal only, never unknown reflected photo radiance or inferred old illumination; unmodified original exterior bit-identical. Bounded candidate/ray/topology and traversal work, canonical atomic verified FLOAT32 EXR sequence.",
        mutates:false,
        schema:obj(vec![
            ("scene",json!({"type":"object","description":"Explicit opaque one-sided untextured native primitive/stream scene with analytic direct lights only; selected glossy metallic 1, others ordinary or explicit emission termination."})),
            ("animation",json!({"type":"object","description":"Native rigid node/direct-light and frame-center camera rails evaluated at exact rational shutter taps."})),
            ("glossy_materials",json!({"type":"array","minItems":1,"maxItems":64,"items":{"type":"integer","minimum":0}})),
            ("emission_sources",glossy_emissions_schema()),
            ("glossy",glossy_config_schema()),
            ("options",json!({"type":"object","properties":{
                "receiver":{"type":"object","description":"Explicit finite authored photo plane for primary holdout only."},
                "photo_contract":{"type":"string","const":"primary_photo_terminal_only_known_virtual_reflection"},
                "pixel_grid":{"type":"integer","enum":[1,2,4]},
                "suns":{"type":"array","items":{"type":"object"}},
                "area_lights":area_light_array_schema()},
                "required":["receiver","photo_contract","pixel_grid"],"additionalProperties":false})),
            ("plate_directory",s("absolute verified original opaque scene-linear EXR sequence directory")),
            ("manifest_sha256",s("exact reviewed original manifest SHA256")),
            ("registration",json!({"type":"string","enum":["per_frame_frozen_pinhole","per_frame_frozen_brown_conrady"]})),
            ("calibrated_lens",json!({"type":"object","description":"Authored original raster calibration for matching still-distorted center registration only."})),
            ("shutter",json!({"type":"object","description":"Exact rational frame offset shutter 1/2/4/8 samples."})),
            ("output_dir",s("new absolute verified EXR output directory; no overwrite")),
        ],&["scene","animation","glossy_materials","emission_sources","glossy","options","plate_directory","manifest_sha256","registration","shutter","output_dir"]),
        run:run_glossy_sequence
    }
}
fn run_glossy_sequence(_: &mut Session,a:&Value)->Result<Value,String>{
    use crate::ext::verified_exr_sequence::{hash_frame,input_plate::ReviewedPlateSequence,output_package::OutputSequence};
    use crate::threed::{animate::Animation,scene_beauty::{CalibratedGrid,CalibratedLens,GlossyConfig,GlossyEmission,GlossyPhotoOptions,RegisteredGlossyRunner,RegisteredShutter}};
    let keys=["scene","animation","glossy_materials","emission_sources","glossy","options","plate_directory","manifest_sha256",
        "registration","calibrated_lens","shutter","output_dir"];
    if a.as_object().is_none_or(|m|m.keys().any(|k|!keys.contains(&k.as_str()))){return Err("unsupported_photographic_glossy: unknown material or transport argument".into());}
    let registration=str_arg(a,"registration")?;
    let lens=match(registration,a.get("calibrated_lens")){
        ("per_frame_frozen_pinhole",None)=>None,
        ("per_frame_frozen_brown_conrady",Some(_))=>Some(read::<CalibratedLens>(a,"calibrated_lens")?),
        _=>return Err("invalid_photographic_glossy: explicit matching pinhole or Brown-Conrady center registration required".into()),
    };
    let scene:Scene=read(a,"scene")?;let animation:Animation=read(a,"animation")?;
    let materials:Vec<usize>=read(a,"glossy_materials")?;let emissions:Vec<GlossyEmission>=read(a,"emission_sources")?;
    let cfg:GlossyConfig=read(a,"glossy")?;let options:GlossyPhotoOptions=read(a,"options")?;let shutter:RegisteredShutter=read(a,"shutter")?;
    let reviewed=ReviewedPlateSequence::open(Path::new(str_arg(a,"plate_directory")?),str_arg(a,"manifest_sha256")?)?;
    let spec=reviewed.spec();let(w,h)=(spec.width as usize,spec.height as usize);
    let mut runner=RegisteredGlossyRunner::prepare(&scene,&animation,&options,&materials,&emissions,cfg,w,h,spec.first_frame,
        spec.frame_count,(spec.rate_num,spec.rate_den),shutter)?;
    let calibrated=lens.map(|l|CalibratedGrid::prepare(l,&scene.camera,w,h,options.pixel_grid)).transpose()?;
    let mut package=OutputSequence::new(Path::new(str_arg(a,"output_dir")?),spec)?;
    let scratch=package.stage().join("reviewed-inputs");std::fs::create_dir(&scratch).map_err(|e|e.to_string())?;
    let mut frame_stats=Vec::with_capacity(spec.frame_count);
    for i in 0..spec.frame_count{
        crate::guard::check();let frame=spec.first_frame+i as i64;
        let plate=reviewed.checkout(frame,&scratch)?;
        let (picture,stats)=runner.render_next(frame,plate,calibrated.as_ref())?;
        let digest=hash_frame(&picture);let dst=package.frame_path(frame)?;
        write_composite_profile(&picture,dst.to_str().ok_or("invalid UTF-8 staged frame")?,spec.gamut,spec.reference_white_nits,
            Some((frame,spec.rate_num,spec.rate_den)),calibrated.is_some(),false,false,false)?;
        drop(picture);package.record_frame(frame,Some(&digest))?;
        frame_stats.push(json!({"frame":frame,"stats":stats}));
    }
    std::fs::remove_dir(&scratch).map_err(|e|format!("remove private glossy input scratch: {e}"))?;
    let mut provenance=json!({"schema":"kimo.registered-rough-metallic-reflection.1","registration":registration,
        "source":reviewed.provenance(),"scene":scene,"animation":animation,"glossy_materials":materials,"emission_sources":emissions,
        "glossy":cfg,"options":options,"shutter":shutter,"frame_plan":runner.frames(),"frame_stats":frame_stats,
        "planned_rays":runner.planned_rays(),"actual_native_rays":runner.actual_rays(),"planned_primary":runner.planned_primary(),
        "planned_vndf_candidates":runner.planned_vndf_candidates(),"actual_traversal_work":runner.traversal_work(),
        "compiled_triangle_samples":runner.compiled_triangle_samples(),"samples_per_pixel":runner.samples_per_pixel(),
        "transport":"unconditional isotropic visible GGX normal quadrature, actual facet normal, bounded Schlick Smith G2/G1, below hemisphere zero, nearest opaque geometric reflection, explicit emission or direct-only secondary ordinary GGX, known constant virtual escape",
        "photo_contract":"explicit authored primary-only photographic plane; no photo radiance in reflection, no inferred photo lighting or secondary environment direct double count",
        "single_bounce":true,"continuous_angular_error_certified":false,"joint_before_resolve":true});
    if let Some(grid)=&calibrated{provenance["calibrated_lens"]=json!(grid.descriptor());provenance["calibrated_lens_stats"]=json!(grid.stats());}
    let receipt=package.finish_checked(provenance,||reviewed.verify_originals())?;
    let mut response=json!({"package":receipt,"size":[w,h],"first_frame":spec.first_frame,"frame_count":spec.frame_count,
        "rate":{"num":spec.rate_num,"den":spec.rate_den},"registration":registration,"frame_stats":frame_stats,"frame_plan":runner.frames(),
        "planned_primary":runner.planned_primary(),"planned_rays":runner.planned_rays(),"actual_native_rays":runner.actual_rays(),
        "planned_vndf_candidates":runner.planned_vndf_candidates(),"actual_traversal_work":runner.traversal_work(),
        "compiled_triangle_samples":runner.compiled_triangle_samples(),"samples_per_pixel":runner.samples_per_pixel(),
        "single_bounce":true,"joint_before_resolve":true,"source_snapshot_sha_verified":true,
        "output_words_reopened_verified":true,"continuous_angular_error_certified":false});
    if let Some(grid)=&calibrated{response["calibrated_lens_stats"]=json!(grid.stats());}
    Ok(response)
}

fn multiscatter_volume_schema()->Value{
    let rgb=|cap:f64|json!({"type":"array","minItems":3,"maxItems":3,"items":{"type":"number","minimum":0,"maximum":cap}});
    json!({"type":"object","properties":{
        "bounds_min":{"type":"array","minItems":3,"maxItems":3,"items":{"type":"number"}},
        "bounds_max":{"type":"array","minItems":3,"maxItems":3,"items":{"type":"number"}},
        "dimensions":{"type":"array","minItems":3,"maxItems":3,"items":{"type":"integer","minimum":1,"maximum":32}},
        "density":{"type":"array","maxItems":4096,"items":{"type":"number","minimum":0,"maximum":64},"description":"Complete x-fast, then y, then z world-axis F32 cell densities."},
        "extinction_per_density_unit":rgb(1e4),"scattering_albedo_rgb":rgb(0.85),
        "emission_per_density_unit":{"type":"array","maxItems":4096,"items":rgb(1e6),"description":"Complete same-order per-cell per-density emitted radiance per unit world length; zero in empty cells."},
        "incoming_face_radiance":{"type":"array","minItems":6,"maxItems":6,"items":rgb(1e6),"description":"Known incoming constant radiance for each boundary face in -X,+X,-Y,+Y,-Z,+Z order, not inferred from the photo."},
        "directions":{"type":"integer","enum":[8,24,48]},"max_iterations":{"type":"integer","minimum":2,"maximum":128},
        "absolute_radiance_tolerance":{"type":"number","minimum":1e-12,"maximum":1e-3}},
        "required":["bounds_min","bounds_max","dimensions","density","extinction_per_density_unit","scattering_albedo_rgb",
            "emission_per_density_unit","incoming_face_radiance","directions","max_iterations","absolute_radiance_tolerance"],"additionalProperties":false})
}
fn multiscatter_diagnostic_command()->Command{
    Command{name:"solve_scene3d_multiscatter_volume",
        description:"Solve a native heterogeneous stationary RGB multiple-scattering medium with known six-face incoming radiance and per-cell emission. Positive conservative first-order finite-volume upwind discrete ordinates, isotropic scattering, albedo <=.85, exact rational equal weights on 8/24/48 cube-symmetric directions. Directed-rounding residual and contraction certify the represented linear system; shared face flux cancels exactly, energy bounds include absorption and escaping radiance. Return complete represented cell coefficients, unscattered and converged angular means, error and energy enclosures. Refuse nonconvergence and unsupported data, no clipping. No continuum accuracy, arbitrary boundary transport or surface coupling claim.",
        mutates:false,schema:obj(vec![("volume",multiscatter_volume_schema())],&["volume"]),run:run_multiscatter_diagnostic}
}
fn run_multiscatter_diagnostic(_: &mut Session,a:&Value)->Result<Value,String>{
    use crate::threed::scene_beauty::{MultiScatterVolume,solve_multiscatter_volume};
    if a.as_object().is_none_or(|m|m.keys().any(|k|k!="volume")){return Err("unsupported_multiscatter_volume: unknown transport argument".into());}
    let v:MultiScatterVolume=read(a,"volume")?;
    Ok(json!({"solution":solve_multiscatter_volume(&v)?,"profile":"conservative_upwind_finite_volume_isotropic_rgb_discrete_ordinates",
        "energy_solid_angle_measure":"normalized_4pi","continuous_transport_error_certified":false,"embedded_surface_coupling":false}))
}
fn multiscatter_sequence_command()->Command{
    Command{name:"render_scene3d_registered_multiscatter_volume_sequence",
        description:"Physically render repeated isotropic scattering and emission over a verified photograph. Uses one static explicitly authored heterogeneous RGB world voxel medium. Native certified positive conservative finite-volume upwind discrete ordinate stationary solve with known six-face boundary radiance, clearly separate from captured photo. Actual registered world-length voxel camera Beer-Lambert segment reconstruction from converged angular mean and authored per-cell emission; frozen frame-center camera-only rails, optional calibrated Brown-Conrady original raster, correlated spatial resolve, exact untouched original words. Entire medium before known finite photo terminal; no embedded surfaces, inferred plate illumination/depth, arbitrary anisotropy, scattering outside the volume or universal continuous transport error claim. Strict bounded solve and camera work before plate decode, atomic verified opaque FLOAT32 EXR sequence.",
        mutates:false,
        schema:obj(vec![
            ("scene",json!({"type":"object","description":"Native camera-v2; sources, nodes, materials and lights must all be empty."})),
            ("animation",json!({"type":"object","description":"Frame-center camera rails only, no geometry or light animation."})),
            ("volume",multiscatter_volume_schema()),
            ("options",json!({"type":"object","properties":{
                "receiver":{"type":"object","description":"Explicit known finite photo terminal wholly behind authored medium."},
                "pixel_grid":{"type":"integer","enum":[1,2,4]},
                "photo_terminal_contract":{"type":"string","const":"frozen_photo_terminal_separate_from_known_incoming_volume_boundary"}},
                "required":["receiver","pixel_grid","photo_terminal_contract"],"additionalProperties":false})),
            ("plate_directory",s("absolute verified opaque nonnegative scene-linear original FLOAT32 EXR sequence directory")),
            ("manifest_sha256",s("exact reviewed original manifest SHA256")),
            ("registration",json!({"type":"string","enum":["per_frame_frozen_pinhole","per_frame_frozen_brown_conrady"]})),
            ("calibrated_lens",json!({"type":"object","description":"Exact reviewed original-raster calibration for still-distorted plates."})),
            ("shutter",json!({"type":"object","description":"One exact center sample only (open and close offsets both zero)."})),
            ("output_dir",s("new absolute verified FLOAT32 EXR sequence output directory; no overwrite"))],
            &["scene","animation","volume","options","plate_directory","manifest_sha256","registration","shutter","output_dir"]),
        run:run_multiscatter_sequence}
}
fn run_multiscatter_sequence(_: &mut Session,a:&Value)->Result<Value,String>{
    use crate::ext::verified_exr_sequence::{hash_frame,input_plate::ReviewedPlateSequence,output_package::OutputSequence};
    use crate::threed::{animate::Animation,scene_beauty::{CalibratedGrid,CalibratedLens,MultiScatterVolume,MultiScatterPhotoOptions,RegisteredMultiScatterRunner,RegisteredShutter,multiscatter_grid_descriptor}};
    let keys=["scene","animation","volume","options","plate_directory","manifest_sha256","registration","calibrated_lens","shutter","output_dir"];
    if a.as_object().is_none_or(|m|m.keys().any(|k|!keys.contains(&k.as_str()))){return Err("unsupported_multiscatter_volume: unknown argument or transport role".into());}
    let registration=str_arg(a,"registration")?;
    let lens=match(registration,a.get("calibrated_lens")){
        ("per_frame_frozen_pinhole",None)=>None,
        ("per_frame_frozen_brown_conrady",Some(_))=>Some(read::<CalibratedLens>(a,"calibrated_lens")?),
        _=>return Err("invalid_multiscatter_volume: explicit matching known center-camera registration required".into())
    };
    let scene:Scene=read(a,"scene")?;let animation:Animation=read(a,"animation")?;
    let volume:MultiScatterVolume=read(a,"volume")?;let options:MultiScatterPhotoOptions=read(a,"options")?;
    let shutter:RegisteredShutter=read(a,"shutter")?;
    let desc=multiscatter_grid_descriptor(&volume)?;
    let reviewed=ReviewedPlateSequence::open(Path::new(str_arg(a,"plate_directory")?),str_arg(a,"manifest_sha256")?)?;
    let spec=reviewed.spec();let(w,h)=(spec.width as usize,spec.height as usize);
    // Complete positive transport solve, strict convergence, energy, all
    // actual camera/finite terminal support and work admission before decode.
    let mut runner=RegisteredMultiScatterRunner::prepare(&scene,&animation,&options,&volume,&desc,w,h,
        spec.first_frame,spec.frame_count,(spec.rate_num,spec.rate_den),shutter)?;
    let calibrated=lens.map(|l|CalibratedGrid::prepare(l,&scene.camera,w,h,options.pixel_grid)).transpose()?;
    runner.admit_camera_lattice(calibrated.as_ref())?;
    let mut package=OutputSequence::new(Path::new(str_arg(a,"output_dir")?),spec)?;
    let scratch=package.stage().join("reviewed-inputs");std::fs::create_dir(&scratch).map_err(|e|e.to_string())?;
    let mut frame_stats=Vec::with_capacity(spec.frame_count);
    for i in 0..spec.frame_count{
        crate::guard::check();let frame=spec.first_frame+i as i64;
        let plate=reviewed.checkout(frame,&scratch)?;
        let(picture,stats)=runner.render_next(frame,plate,calibrated.as_ref())?;
        let digest=hash_frame(&picture);let dst=package.frame_path(frame)?;
        write_composite_optical_profile(&picture,dst.to_str().ok_or("invalid UTF-8 staged frame")?,spec.gamut,spec.reference_white_nits,
            Some((frame,spec.rate_num,spec.rate_den)),calibrated.is_some(),false,false,false,true)?;
        drop(picture);package.record_frame(frame,Some(&digest))?;
        frame_stats.push(json!({"frame":frame,"stats":stats}));
    }
    std::fs::remove_dir(&scratch).map_err(|e|format!("remove private multiscatter photograph scratch: {e}"))?;
    let mut provenance=json!({"schema":"kimo.registered-multiscatter-volume.1","registration":registration,"source":reviewed.provenance(),
        "scene":scene,"animation":animation,"volume":volume,"options":options,"shutter":shutter,"solution":runner.receipt(),
        "frame_plan":runner.frames(),"frame_stats":frame_stats,"planned_camera_grid_work":runner.planned_camera_work(),
        "actual_camera_grid_work":runner.actual_camera_work(),"planned_camera_transport_channel_updates":runner.planned_transport_updates(),
        "actual_camera_transport_channel_updates":runner.actual_transport_updates(),"transport":"positive conservative first-order finite-volume upwind discrete ordinate isotropic RGB multiple scattering, represented contraction-residual and discrete energy enclosures",
        "camera_reconstruction":"actual unit world ray voxel Beer-Lambert integrals of represented piecewise constant scattering source and emission, original photo is a known frozen camera terminal only",
        "energy_solid_angle_measure":"normalized_4pi","continuous_transport_error_certified":false,"embedded_surface_coupling":false,
        "inferred_plate_illumination":false,"solved_once_static_medium":true,"joint_before_resolve":true});
    if let Some(grid)=&calibrated{provenance["calibrated_lens"]=json!(grid.descriptor());provenance["calibrated_lens_stats"]=json!(grid.stats());}
    let receipt=package.finish_checked(provenance,||reviewed.verify_originals())?;
    let mut response=json!({"package":receipt,"size":[w,h],"first_frame":spec.first_frame,"frame_count":spec.frame_count,
        "rate":{"num":spec.rate_num,"den":spec.rate_den},"registration":registration,"frame_plan":runner.frames(),"frame_stats":frame_stats,
        "solution":runner.receipt(),"planned_camera_grid_work":runner.planned_camera_work(),"actual_camera_grid_work":runner.actual_camera_work(),
        "planned_camera_transport_channel_updates":runner.planned_transport_updates(),"actual_camera_transport_channel_updates":runner.actual_transport_updates(),
        "energy_solid_angle_measure":"normalized_4pi","continuous_transport_error_certified":false,"embedded_surface_coupling":false,
        "inferred_plate_illumination":false,"solved_once_static_medium":true,"joint_before_resolve":true,
        "source_snapshot_sha_verified":true,"output_words_reopened_verified":true});
    if let Some(grid)=&calibrated{response["calibrated_lens_stats"]=json!(grid.stats());}
    Ok(response)
}
