//! Full-float scene-linear associated native CGI beauty handoff. Deliberately
//! never enters the display-referred CPU renderer or straight-alpha Frame path.
use super::kit::*;
use crate::threed::{
    scene::Scene,
    scene_beauty::{self, Lens, Options, Output},
    scene_texture::{TextureInput, TextureSet},
};
fn read<T: serde::de::DeserializeOwned>(a: &Value, k: &str) -> Result<T, String> {
    T::deserialize(
        a.get(k)
            .ok_or_else(|| crate::errors::arg_err(a, k, "value"))?,
    )
    .map_err(|e| format!("{k}: {e}"))
}
fn write(
    out: &Output,
    path: &str,
    gamut: usize,
    white: f64,
    lens: Option<&Lens>,
) -> Result<(), String> {
    write_picture((out.width, out.height), &out.associated_rgba, path, gamut, white, lens, false, None)
}
// Keep the preflight tied to the exact one-part float writer used below;
// exr 1.74.2 PIZ tiles are 256x256 even for a clipped tiny image. The
// decoder charges the nominal block, not just covered image pixels.
const BEAUTY_ENCODING: exr::image::Encoding = exr::image::Encoding::SMALL_FAST_LOSSLESS;
pub(in crate::ext) fn stamped_composite_workspace(width: usize, height: usize) -> Result<(usize, usize), String> {
    use exr::image::Blocks;
    let Blocks::Tiles(tile) = BEAUTY_ENCODING.blocks else {
        return Err("native stamped composite requires known tiled EXR workspace".into());
    };
    let (tw, th) = (tile.width(), tile.height());
    if width == 0 || height == 0 || tw == 0 || th == 0 {
        return Err("invalid stamped composite EXR dimensions".into());
    }
    let pixels = width.checked_mul(height).ok_or("native EXR pixel overflow")?;
    let raw = tw.checked_mul(th).and_then(|v| v.checked_mul(4 * std::mem::size_of::<f32>())).ok_or("native EXR block overflow")?;
    let chunks = width.div_ceil(tw).checked_mul(height.div_ceil(th)).ok_or("native EXR chunk overflow")?;
    let readback = crate::color::exr_channels::registered_workspace_bytes(pixels, raw, chunks)?;
    // Writer scratch is not concurrent with strict readback. Allow ample
    // single PIZ tile / Huffman and metadata/table storage. Legacy profiles
    // use this estimate only for eviction. Explicit integrated Plan7 also
    // conservatively admits it as disjoint writer workspace, not an exact
    // allocator measurement or a quality fallback.
    let writer_headroom = raw.saturating_mul(8)
        .saturating_add(4 << 20)
        .saturating_add(chunks.saturating_mul(128));
    Ok((readback, writer_headroom))
}

fn write_picture(
    (width, height): (usize, usize), rgba: &[f32], path: &str,
    gamut: usize, white: f64, lens: Option<&Lens>, composite: bool,
    plate_stamp: Option<(i32, i32, i32)>,
) -> Result<(), String> {
    use exr::{meta::attribute::Chromaticities, prelude::*};
    let (p, w) = crate::color::managed::chroma(gamut);
    let xy = |q: [f64; 2]| Vec2(q[0] as f32, q[1] as f32);
    let mut attr = LayerAttributes::named(if composite { "scene-linear-composite" } else { "scene-linear-beauty" });
    attr.white_luminance = Some(white as f32);
    attr.adopted_neutral = Some(xy(w));
    attr.comments=Some(Text::from(if composite {
        "Native scene-linear camera-registered opaque plate and GGX direct-light CGI, joint subpixel visibility and planar shadow transfer before integration; associated RGBA, A=1; no view or tone transform."
    } else {
        "Native opaque scene-linear GGX direct-light beauty; associated (premultiplied) RGBA; no view or tone transform; alpha is pixel-sample geometric coverage."
    }));
    attr.other.insert(
        Text::from("kimoAlphaMode"),
        AttributeValue::Text(Text::from("associated")),
    );
    let model = if lens.is_some_and(|l| l.aperture_radius > 0.) {
        "thin_lens_uniform_disk"
    } else {
        "pinhole"
    };
    attr.other.insert(
        Text::from("kimoCameraModel"),
        AttributeValue::Text(Text::from(model)),
    );
    // Zero aperture is exactly the pinhole path. Do not attach unused
    // focus/aperture metadata that would suggest a defocused registration.
    if let Some(lens) = lens.filter(|l| l.aperture_radius > 0.) {
        attr.other.insert(
            Text::from("kimoFocusDistanceSceneUnits"),
            AttributeValue::F64(lens.focus_distance),
        );
        attr.other.insert(
            Text::from("kimoApertureRadiusSceneUnits"),
            AttributeValue::F64(lens.aperture_radius),
        );
        attr.other.insert(
            Text::from("kimoLensSamples"),
            AttributeValue::I32(lens.samples as i32),
        );
    }
    if let Some((frame, numerator, denominator)) = plate_stamp {
        for (name, value) in [("kimoPlateFrame", frame), ("kimoPlateRateNum", numerator), ("kimoPlateRateDen", denominator)] {
            attr.other.insert(Text::from(name), AttributeValue::I32(value));
        }
    }
    let layer = Layer::new(
        (width, height),
        attr,
        BEAUTY_ENCODING,
        SpecificChannels::rgba(|pos: Vec2<usize>| {
            let i = (pos.y() * width + pos.x()) * 4;
            (rgba[i], rgba[i + 1], rgba[i + 2], rgba[i + 3])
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
/// Native facility return producer. Ordinal and rate stamps come only from the
/// verified original plate manifest. Existing single-frame outputs are unchanged.
pub(in crate::ext) fn write_stamped_composite(
    frame: &crate::effects::Frame, path: &str, white: f64,
    plate_frame: i64, rate: (i64, i64),
) -> Result<(), String> {
    let stamp = (i32::try_from(plate_frame).map_err(|_| "plate frame marker overflow")?,
        i32::try_from(rate.0).map_err(|_| "plate rate numerator overflow")?,
        i32::try_from(rate.1).map_err(|_| "plate rate denominator overflow")?);
    write_picture((frame.w, frame.h), &frame.d, path, 0, white, None, true, Some(stamp))
}
pub fn commands() -> Vec<Command> {
    vec![Command{
    name:"render_scene3d_linear_beauty",
    description:"Render native opaque CGI to scene-linear associated float32 EXR. Default pinhole matches the planar catcher camera; optional geometric circular thin-lens aperture uses actual per-ray visibility/radiance, scene-unit focus/radius and bounded 4/16/64/256 samples; no defocused catcher registration claim. Uses directional/point/sun and explicit finite rectangular area emitters, projected emitter area/cosine and exact finite segment shadows, nearest exact triangle visibility, smooth world normals, GGX direct radiance with geometric ray shadows, and fixed 1/2/4 pixel sample grid. Explicit unoccluded diffuse RGB ambient, 8/32/128 samples for angular sun. Optional typed opaque TIFF/inline material maps: working-linear base color, raw rough/metal/AO/normal, explicit UV transforms, area-correct mip pyramid and projected-UV footprint filtering. No translucency, GI, environment reflection, tone map or foreground compositing. One-sided/double-sided native materials govern camera visibility; opaque casters are two-sided. A is geometric coverage; RGB is already associated. New output only, atomically published.",
    mutates:false,
    schema:obj(vec![("scene",json!({"type":"object"})),("options",json!({"type":"object","properties":{"ambient_irradiance":{"type":"array","items":{"type":"number"},"minItems":3,"maxItems":3},"pixel_grid":{"type":"integer","enum":[1,2,4]},"suns":{"type":"array","items":{"type":"object"}},"area_lights":super::scene_shadow_catcher::area_light_array_schema(),"lens":{"type":"object","properties":{"focus_distance":{"type":"number","description":"positive camera-axis Z in scene units, beyond near"},"aperture_radius":{"type":"number","minimum":0,"description":"scene-unit aperture radius, <=focus/4; not lens millimeters or exposure"},"samples":{"type":"integer","enum":[1,4,16,64,256]}},"required":["focus_distance","aperture_radius","samples"],"additionalProperties":false}},"required":["ambient_irradiance"],"additionalProperties":false})),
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
            write(&out,draft,gamut,white,options.lens.as_ref())?;
            Ok(json!({"path":path,"size":[w,h],"gamut_id":gamut,"reference_white_nits":white,
                "alpha_mode":"associated","alpha_policy":if options.lens.as_ref().is_some_and(|l|l.aperture_radius>0.){"joint geometric pixel/aperture sample coverage"}else{"geometric pixel-sample coverage"},"camera_model":if options.lens.as_ref().is_some_and(|l|l.aperture_radius>0.){"thin_lens_uniform_disk"}else{"pinhole"},"lens":options.lens,
                "domain":"scene_linear","output":"lossless float32 RGBA EXR","tone_map":false,
                "backend":"cpu_bvh_opaque_direct_ggx","area_light_count":options.area_lights.len(),"texture_count":textures.len(),"texture_mip_bytes":textures.mip_bytes(), "stats":out.stats}))
        })
    }
}, composite_command()]
}

fn composite_command() -> Command {
    use super::scene_shadow_catcher::{area_light_array_schema, load_plate, Plate};
    use crate::threed::{scene_beauty::composite, shadow_catcher};
    Command {
        name: "render_scene3d_linear_composite",
        description: "Render one camera-registered scene-linear CG/plate composite with joint subpixel depth, beauty and planar shadow integration. Opaque F32 RGBA EXR plate (alpha 1 everywhere), explicit pinhole registration and gamut/white/alpha declaration; typed opaque CGI materials and native GGX directional/point/sun/area light paths. For each shared 1/2/4 grid sample the nearer CG or finite one-sided plate receiver wins (receiver wins a depth tie); transfer applies only to visible receiver plate samples, not averaged beauty edges. Signed HDR plate retained, opaque associated FLOAT EXR output without display transform. Receiver does not cast shadows onto CG; no translucent geometry, aperture blur, inferred tracking, GI or reflections. Atomic new file only.",
        mutates: false,
        schema: obj(vec![
            ("scene",json!({"type":"object"})),
            ("options",json!({"type":"object","properties":{
                "receiver":{"type":"object","description":"finite one-sided camera-opaque plane; center, normal, u_axis, half_size in scene units"},
                "ambient_irradiance":{"type":"array","items":{"type":"number"},"minItems":3,"maxItems":3},
                "pixel_grid":{"type":"integer","enum":[1,2,4]},"suns":{"type":"array","items":{"type":"object"}},"area_lights":area_light_array_schema()},
                "required":["receiver","ambient_irradiance"],"additionalProperties":false})),
            ("width",json!({"type":"integer","minimum":1,"maximum":4096})),
            ("height",json!({"type":"integer","minimum":1,"maximum":4096})),
            ("path",s("new opaque scene-linear composite EXR")),
            ("gamut_id",json!({"type":"integer","minimum":0,"maximum":7})),
            ("reference_white_nits",json!({"type":"number","minimum":1,"maximum":10000})),
            ("plate",json!({"type":"object","properties":{"path":{"type":"string"},"camera_registered":{"type":"boolean","const":true},"alpha_mode":{"type":"string","enum":["straight","associated"]}},"required":["path","camera_registered","alpha_mode"],"additionalProperties":false})),
            ("textures",json!({"type":"array"})),
        ], &["scene","options","width","height","path","gamut_id","reference_white_nits","plate"]),
        run: |_, a| {
            let scene: Scene = read(a, "scene")?;
            let options: shadow_catcher::Options = read(a, "options")?;
            let w: usize = read(a, "width")?;
            let h: usize = read(a, "height")?;
            let path = str_arg(a, "path")?;
            let gamut: usize = read(a, "gamut_id")?;
            let white: f64 = read(a, "reference_white_nits")?;
            let plate: Plate = read(a, "plate")?;
            if w == 0 || h == 0 || w > 4096 || h > 4096 || (w as u64 * h as u64) > crate::resource_limits::current().max_pixels {
                return Err("limit_exceeded: joint scene composite target 1..4096 and session max_pixels".into());
            }
            if !path.to_ascii_lowercase().ends_with(".exr") || gamut > 7 || !white.is_finite() || !(1. ..=10000.).contains(&white) {
                return Err("new EXR output, gamut_id 0..7, reference_white_nits 1..10000 required".into());
            }
            crate::render::staged_output::publish_new(path, |draft| {
                // Native registered loader validates raster, scene-linear color/header,
                // pinhole and explicit stored alpha before geometry/ray work begins.
                let frame = load_plate(&plate, w, h, gamut, white)?;
                let inputs: Vec<TextureInput> = if a.get("textures").is_some() { read(a, "textures")? } else { Vec::new() };
                let textures = TextureSet::prepare(&inputs, gamut)?;
                let out = composite::render_textured(&scene, frame, &options, &textures)?;
                write_picture((w, h), &out.frame.d, draft, gamut, white, None, true, None)?;
                Ok(json!({"path":path,"size":[w,h],"gamut_id":gamut,"reference_white_nits":white,
                    "domain":"scene_linear","alpha_mode":"associated","alpha_policy":"opaque A=1 everywhere",
                    "camera_model":"pinhole","registration":"caller asserted matching origin-zero square-pixel undistorted plate; no warp/tracking",
                    "integration":"joint per-subpixel nearest depth and visible receiver shadow ratio; receiver wins exact depth tie",
                    "receiver":"camera-opaque finite one-sided planar holdout; does not shade or cast onto CGI",
                    "backend":"cpu_bvh_shared_visibility_ggx_catcher","tone_map":false,"output":"lossless float32 RGBA EXR",
                    "texture_count":textures.len(),"texture_mip_bytes":textures.mip_bytes(),"stats":out.stats}))
            })
        }
    }
}
