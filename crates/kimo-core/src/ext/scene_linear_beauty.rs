//! Full-float scene-linear associated native CGI beauty handoff. Deliberately
//! never enters the display-referred CPU renderer or straight-alpha Frame path.
use super::kit::*;
use crate::threed::{
    scene::Scene,
    scene_beauty::{self, Options, Output},
    scene_texture::{TextureInput, TextureSet},
};
fn read<T: serde::de::DeserializeOwned>(a: &Value, k: &str) -> Result<T, String> {
    T::deserialize(
        a.get(k)
            .ok_or_else(|| crate::errors::arg_err(a, k, "value"))?,
    )
    .map_err(|e| format!("{k}: {e}"))
}
fn write(out: &Output, path: &str, gamut: usize, white: f64) -> Result<(), String> {
    use exr::{meta::attribute::Chromaticities, prelude::*};
    let (p, w) = crate::color::managed::chroma(gamut);
    let xy = |q: [f64; 2]| Vec2(q[0] as f32, q[1] as f32);
    let mut attr = LayerAttributes::named("scene-linear-beauty");
    attr.white_luminance = Some(white as f32);
    attr.adopted_neutral = Some(xy(w));
    attr.comments=Some(Text::from("Native opaque scene-linear GGX direct-light beauty; associated (premultiplied) RGBA; no view or tone transform; alpha is pixel-sample geometric coverage."));
    let layer = Layer::new(
        (out.width, out.height),
        attr,
        Encoding::SMALL_FAST_LOSSLESS,
        SpecificChannels::rgba(|pos: Vec2<usize>| {
            let i = (pos.y() * out.width + pos.x()) * 4;
            (
                out.associated_rgba[i],
                out.associated_rgba[i + 1],
                out.associated_rgba[i + 2],
                out.associated_rgba[i + 3],
            )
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
pub fn commands() -> Vec<Command> {
    vec![Command{
    name:"render_scene3d_linear_beauty",
    description:"Render native opaque CGI to scene-linear associated float32 EXR. Uses the matching planar-catcher camera and directional/point/sun lighting profile, nearest exact triangle visibility, smooth world normals, GGX direct radiance with geometric ray shadows, and fixed 1/2/4 pixel sample grid. Explicit unoccluded diffuse RGB ambient, 8/32/128 samples for angular sun. Optional typed opaque TIFF/inline material maps: working-linear base color, raw rough/metal/AO/normal, explicit UV transforms, area-correct mip pyramid and projected-UV footprint filtering. No translucency, GI, environment reflection, tone map or foreground compositing. One-sided/double-sided native materials govern camera visibility; opaque casters are two-sided. A is geometric coverage; RGB is already associated. New output only, atomically published.",
    mutates:false,
    schema:obj(vec![("scene",json!({"type":"object"})),("options",json!({"type":"object"})),
        ("width",json!({"type":"integer"})),("height",json!({"type":"integer"})),("path",s("new scene-linear beauty EXR")),
        ("gamut_id",json!({"type":"integer"})),("reference_white_nits",json!({"type":"number"})),("textures",json!({"type":"array"}))],
        &["scene","options","width","height","path","gamut_id","reference_white_nits"]),
    run:|_,a|{
        let scene:Scene=read(a,"scene")?;let options:Options=read(a,"options")?;
        let w:usize=read(a,"width")?;let h:usize=read(a,"height")?;let path=str_arg(a,"path")?;
        let gamut:usize=read(a,"gamut_id")?;let white:f64=read(a,"reference_white_nits")?;
        if w==0||h==0||w>4096||h>4096||(w as u64*h as u64)>crate::resource_limits::current().max_pixels{
            return Err("limit_exceeded: native scene beauty target 1..4096 and session max_pixels".into());
        }
        if !path.to_ascii_lowercase().ends_with(".exr")||gamut>7||!white.is_finite()||!(1. ..=10000.).contains(&white){
            return Err("new EXR output, gamut_id 0..7, reference_white_nits 1..10000 required".into());
        }
        crate::render::staged_output::publish_new(path,|draft|{
            let inputs:Vec<TextureInput>=if a.get("textures").is_some(){read(a,"textures")?}else{Vec::new()};
            let textures=TextureSet::prepare(&inputs,gamut)?;
            let out=scene_beauty::render_textured(&scene,w,h,&options,&textures)?;
            write(&out,draft,gamut,white)?;
            Ok(json!({"path":path,"size":[w,h],"gamut_id":gamut,"reference_white_nits":white,
                "alpha_mode":"associated","alpha_policy":"geometric pixel-sample coverage",
                "domain":"scene_linear","output":"lossless float32 RGBA EXR","tone_map":false,
                "backend":"cpu_bvh_opaque_direct_ggx","texture_count":textures.len(),"texture_mip_bytes":textures.mip_bytes(), "stats":out.stats}))
        })
    }
}]
}
