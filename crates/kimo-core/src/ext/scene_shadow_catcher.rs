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
pub(super) fn load_plate(p: &Plate, w: usize, h: usize, gamut: usize, white: f64) -> Result<Frame, String> {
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
    crate::color::exr_channels::registered_shadow_plate(Path::new(&p.path), (w, h), gamut, white, matches!(p.alpha_mode, Alpha::Associated))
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
                let mut frame=load_plate(p,w,h,gamut,white)?;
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
}]
}
