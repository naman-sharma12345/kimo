//! Full-float scene-linear associated native CGI beauty handoff. Deliberately
//! never enters the display-referred CPU renderer or straight-alpha Frame path.
use super::kit::*;
use crate::threed::{
    animate::Animation,
    scene::Scene,
    scene_beauty::{self, Indirect, Lens, Options, Output, Shutter, Transport},
    scene_environment::{Environment, Prepared},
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
    transport: bool,
    glass: bool,
    mesh_emitters: bool,
    indirect: bool,
    shutter: Option<&Shutter>,
) -> Result<(), String> {
    use exr::{meta::attribute::Chromaticities, prelude::*};
    let (p, w) = crate::color::managed::chroma(gamut);
    let xy = |q: [f64; 2]| Vec2(q[0] as f32, q[1] as f32);
    let mut attr = LayerAttributes::named("scene-linear-beauty");
    attr.white_luminance = Some(white as f32);
    attr.adopted_neutral = Some(xy(w));
    attr.comments=Some(Text::from("Native opaque scene-linear GGX direct-light beauty; associated (premultiplied) RGBA; no view or tone transform; alpha is pixel-sample geometric coverage."));
    if transport {
        // Keep the recognized associated-alpha provenance prefix for
        // registered beauty; document deliberate bounded one-bounce scope.
        attr.comments=Some(Text::from("Native opaque scene-linear GGX direct-light beauty; associated (premultiplied) RGBA; optional explicit ideal mirror single-bounce and emissive termination; no view/tone transform or recursive transport; alpha is primary geometric coverage."));
    }
    if mesh_emitters {
        attr.comments=Some(Text::from("Native opaque scene-linear GGX direct-light beauty; associated (premultiplied) RGBA; explicitly emitting native mesh triangles with finite area/cosine/visibility integration; no general GI; alpha is primary geometric coverage."));
    }
    if indirect {
        attr.comments=Some(Text::from("Native opaque scene-linear GGX direct-light beauty; associated (premultiplied) RGBA; explicit one diffuse interreflection through actual nearest geometry and secondary direct visibility; no general GI; alpha is primary geometric coverage."));
    }
    if glass {
        attr.comments=Some(Text::from("Native opaque scene-linear GGX direct-light beauty; associated (premultiplied) RGBA; bounded closed convex homogeneous dielectric radiance includes modeled exterior; alpha is primary geometric coverage, not optical transmittance or arbitrary background OVER."));
        attr.other.insert(
            Text::from("kimoDielectricTransport"),
            AttributeValue::Text(Text::from("closed_convex_fresnel_beer_bounded")),
        );
    }
    attr.other.insert(
        Text::from("kimoAlphaMode"),
        AttributeValue::Text(Text::from("associated")),
    );
    // Deliberately do NOT mark a temporally resolved plate as pinhole,
    // even though every individual camera ray is pinhole projected.
    if let Some(s) = shutter {
        attr.comments=Some(Text::from("Native opaque scene-linear GGX direct-light beauty; associated (premultiplied) RGBA; actual uniformly sampled geometric box shutter, not registered scalar pinhole AOV; alpha is joint time/pixel coverage."));
        attr.other.insert(
            Text::from("kimoShutterOpenSeconds"),
            AttributeValue::F64(s.open_seconds),
        );
        attr.other.insert(
            Text::from("kimoShutterCloseSeconds"),
            AttributeValue::F64(s.close_seconds),
        );
        attr.other.insert(
            Text::from("kimoShutterSamples"),
            AttributeValue::I32(s.samples as i32),
        );
    }
    let model = if shutter.is_some() {
        "geometric_box_shutter"
    } else if lens.is_some_and(|l| l.aperture_radius > 0.) {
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
    description:"Render native CGI to scene-linear associated float32 EXR. Default pinhole matches the planar catcher camera; optional geometric circular thin-lens aperture uses actual per-ray visibility/radiance, scene-unit focus/radius and bounded 4/16/64/256 samples; no defocused catcher registration claim. Uses directional/point/sun and explicit finite rectangular area emitters, projected emitter area/cosine and exact finite segment shadows, nearest exact triangle visibility, smooth world normals, GGX direct radiance with geometric ray shadows, and fixed 1/2/4 pixel sample grid. Explicit unoccluded diffuse RGB ambient, 8/32/128 samples for angular sun. Optional typed opaque TIFF/inline material maps: working-linear base color, raw rough/metal/AO/normal, explicit UV transforms, area-correct mip pyramid and projected-UV footprint filtering. Optional cell-centered latlong scene-linear EXR illuminates direct GGX through actual geometry; rotation is right-handed about +Y, map center faces -Z, upper edge +Y. Optional explicit ideal mirror RGB reflectance traces one real geometric bounce to nearest ordinary direct-lit or emissive opaque hit, or original rotated HDRI cell on escape; Optional explicitly emitting one-sided primitive/stream material integrates actual transformed triangle area, projected emitter cosine and inverse-square distance with exact finite geometry visibility; deterministic n² centroid samples, strict near-field/budget refusal, no diffuse bounce. Optional one explicitly closed convex homogeneous dielectric uses real certified facet geometry, Snell refraction, unpolarized Fresnel, Beer absorption and bounded internal reflections including TIR; untextured pinhole with emissive-only exterior or original HDRI, strict absolute residual refusal. Glass A is geometric coverage, not transmittance or arbitrary-background OVER. Optional single diffuse interreflection integrates actual nearest opaque secondary geometry using deterministic cosine-weighted hemisphere samples and native secondary direct radiance. No direct-dome/emitter double count, no rough specular/diffuse recursive path, ambient-fill, texture, ideal mirror or dielectric combinations. No combined mesh emitter with mirror, dielectric or shutter; no other recursive/texture paths, emissive area-light inference, general GI, tone map or foreground compositing. One-sided/double-sided native materials govern camera visibility; opaque casters are two-sided. A is geometric coverage; RGB is already associated. New output only, atomically published.",
    mutates:false,
    schema:obj(vec![("scene",json!({"type":"object"})),("options",json!({"type":"object","properties":{"ambient_irradiance":{"type":"array","items":{"type":"number"},"minItems":3,"maxItems":3},"pixel_grid":{"type":"integer","enum":[1,2,4]},"suns":{"type":"array","items":{"type":"object"}},"area_lights":super::scene_shadow_catcher::area_light_array_schema(),"lens":{"type":"object","properties":{"focus_distance":{"type":"number","description":"positive camera-axis Z in scene units, beyond near"},"aperture_radius":{"type":"number","minimum":0,"description":"scene-unit aperture radius, <=focus/4; not lens millimeters or exposure"},"samples":{"type":"integer","enum":[1,4,16,64,256]}},"required":["focus_distance","aperture_radius","samples"],"additionalProperties":false}},"required":["ambient_irradiance"],"additionalProperties":false})),
        ("width",json!({"type":"integer"})),("height",json!({"type":"integer"})),("path",s("new scene-linear beauty EXR")),
        ("gamut_id",json!({"type":"integer"})),("reference_white_nits",json!({"type":"number"})),("textures",json!({"type":"array"})),
        ("environment",json!({"type":"object","additionalProperties":false,
            "properties":{"source_path":{"type":"string","description":"Single static lossless 2:1 cell-centered EXR, RGB(A) HALF/FLOAT, opaque nonnegative radiance in declared working gamut and white. No edge-duplicated envmap or camera/utility metadata."},
                          "projection":{"enum":["cell_latlong_y_up"]},
                          "rotation_degrees":{"type":"number","minimum":-360,"maximum":360},
                          "polar_bins":{"type":"integer","enum":[4,8,16,32,64,128],"description":"2r by r spherical quadrature; energy-preserving angular integration, midpoint visibility/BRDF."}},
            "required":["source_path","projection","rotation_degrees","polar_bins"]})),
        ("transport",json!({"type":"object","additionalProperties":false,
            "properties":{"surfaces":{"type":"array","minItems":1,"items":{"oneOf":[
                {"type":"object","additionalProperties":false,"properties":{"kind":{"const":"ideal_mirror"},"material":{"type":"integer","minimum":0},"reflectance":{"type":"array","minItems":3,"maxItems":3,"items":{"type":"number","minimum":0,"maximum":1}}},"required":["kind","material","reflectance"]},
                {"type":"object","additionalProperties":false,"properties":{"kind":{"const":"emission"},"material":{"type":"integer","minimum":0},"radiance":{"type":"array","minItems":3,"maxItems":3,"items":{"type":"number","minimum":0}}},"required":["kind","material","radiance"]},
                {"type":"object","additionalProperties":false,"properties":{"kind":{"const":"mesh_emitter"},"material":{"type":"integer","minimum":0},"radiance":{"type":"array","minItems":3,"maxItems":3,"items":{"type":"number","minimum":0,"maximum":1000000000}},"subdivisions":{"type":"integer","enum":[1,2,4,8,16,32],"description":"n² equal-area centroid samples per real world triangle"}},"required":["kind","material","radiance","subdivisions"]},
                {"type":"object","additionalProperties":false,"properties":{"kind":{"const":"closed_convex_dielectric"},"material":{"type":"integer","minimum":0},"ior":{"type":"number","minimum":1,"maximum":3},"absorption_per_scene_unit":{"type":"array","minItems":3,"maxItems":3,"items":{"type":"number","minimum":0,"maximum":1000000}},"max_segments":{"type":"integer","minimum":1,"maximum":128},"max_absolute_error":{"type":"number","minimum":1e-12,"maximum":1e-2}},"required":["kind","material","ior","absorption_per_scene_unit","max_segments","max_absolute_error"]}]}}},
            "required":["surfaces"]})),
        ("indirect",json!({"type":"object","additionalProperties":false,"properties":{"kind":{"const":"single_diffuse_interreflection"},"samples":{"type":"integer","enum":[16,64,256,1024]}},"required":["kind","samples"]}))],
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
            let transport:Option<Transport>=if a.get("transport").is_some(){Some(read(a,"transport")?)}else{None};
            let indirect:Option<Indirect>=if a.get("indirect").is_some(){Some(read(a,"indirect")?)}else{None};
            if indirect.is_some()&&!inputs.is_empty(){return Err("unsupported_indirect: no textured secondary geometry".into());}
            if transport.is_some() && !inputs.is_empty(){
                return Err("unsupported_transport: mirror/emission/mesh/dielectric profile requires untextured geometry".into());
            }
            let textures=TextureSet::prepare(&inputs,gamut)?;
            let environment=if a.get("environment").is_some() {
                let input:Environment=read(a,"environment")?;
                Some(Prepared::load_for_mirror(&input,gamut,white,transport.as_ref().is_some_and(Transport::retains_escape))?)
            } else { None };
            let out=scene_beauty::render_indirect_transport(&scene,w,h,&options,&textures,environment.as_ref(),transport.as_ref(),indirect.as_ref())?;
            let glass=transport.as_ref().is_some_and(Transport::has_dielectric);
            let mesh=transport.as_ref().is_some_and(Transport::has_mesh_emitter);
            write(&out,draft,gamut,white,options.lens.as_ref(),transport.is_some(),glass,mesh,indirect.is_some(),None)?;
            Ok(json!({"path":path,"size":[w,h],"gamut_id":gamut,"reference_white_nits":white,
                "alpha_mode":"associated","alpha_policy":if glass{"primary geometric coverage, not optical transmittance or arbitrary-background OVER"}else if options.lens.as_ref().is_some_and(|l|l.aperture_radius>0.){"joint geometric pixel/aperture sample coverage"}else{"geometric pixel-sample coverage"},"camera_model":if options.lens.as_ref().is_some_and(|l|l.aperture_radius>0.){"thin_lens_uniform_disk"}else{"pinhole"},"lens":options.lens,
                "domain":"scene_linear","output":"lossless float32 RGBA EXR","tone_map":false,
                "backend":if indirect.is_some(){"cpu_bvh_single_diffuse_interreflection"}else if glass{"cpu_bvh_closed_convex_dielectric"}else if mesh{"cpu_bvh_opaque_mesh_direct_ggx"}else if transport.is_some(){"cpu_bvh_opaque_one_bounce_mirror"}else{"cpu_bvh_opaque_direct_ggx"},"transport":transport.as_ref().map(|t|json!({"mirror_max_bounces":u64::from(t.has_mirror()),"emission_casts_light":false,"explicit_mesh_emitters_cast_light":mesh,"primary_coverage":true,"closed_convex_dielectric":glass,"arbitrary_background_over":!glass})),"indirect":indirect.as_ref().map(|i|json!({"kind":"single_diffuse_interreflection","samples":i.samples,"max_indirect_bounces":1,"direct_environment_or_emitter_escape":false})),"environment":environment.as_ref().map(|e|json!({"source_size":e.size,"grid":[e.polar_bins*2,e.polar_bins],"projection":"cell_latlong_y_up","visibility":"opaque_geometry","background":"transparent"})),"area_light_count":options.area_lights.len(),"texture_count":textures.len(),"texture_mip_bytes":textures.mip_bytes(), "stats":out.stats}))
        })
    }
},Command{
    name:"render_scene3d_shutter_beauty",
    description:"Render native animated geometry through a real sampled box shutter to associated scene-linear FLOAT32 EXR. Evaluates existing node TRS quaternion rails, camera pose and directional/point light animation at 2/4/8/16/32/64 uniformly spaced interior shutter midpoints in seconds; each temporal sample traces exact primary and geometric shadow visibility. Integrates raw f64 radiance and integer primary coverage before a single final FLOAT32 cast. Explicit pinhole rays, static-topology primitive/stream geometry, ordinary untextured GGX and bounded explicit emission termination, optional static area lights and cell-centered HDRI. No textured/skinned/implicit/glTF geometry, lens tuple, mirror paths, optical-flow or screen blur. Marks geometric box-shutter camera model and time interval: resolved output cannot register with scalar pinhole auxiliary channels. New output only, atomically published.",
    mutates:false,
    schema:obj(vec![
        ("scene",json!({"type":"object"})),
        ("animation",json!({"type":"object","description":"Existing native Animation descriptor: node TRS (full replacement, missing track defaults), camera pose, directional or point light rails, times in seconds"})),
        ("shutter",json!({"type":"object","additionalProperties":false,"properties":{"open_seconds":{"type":"number"},"close_seconds":{"type":"number"},"samples":{"type":"integer","enum":[2,4,8,16,32,64]}},"required":["open_seconds","close_seconds","samples"]})),
        ("options",json!({"type":"object","properties":{"ambient_irradiance":{"type":"array","items":{"type":"number"},"minItems":3,"maxItems":3},"pixel_grid":{"type":"integer","enum":[1,2,4]},"suns":{"type":"array","items":{"type":"object"}},"area_lights":super::scene_shadow_catcher::area_light_array_schema()},"required":["ambient_irradiance"],"additionalProperties":false})),
        ("width",json!({"type":"integer"})),("height",json!({"type":"integer"})),("path",s("new geometric shutter EXR")),
        ("gamut_id",json!({"type":"integer"})),("reference_white_nits",json!({"type":"number"})),
        ("environment",json!({"type":"object","additionalProperties":false,"properties":{
            "source_path":{"type":"string","description":"Static scene-linear lossless cell-centered latlong RGB(A) EXR"},
            "projection":{"enum":["cell_latlong_y_up"]},"rotation_degrees":{"type":"number","minimum":-360,"maximum":360},
            "polar_bins":{"type":"integer","enum":[4,8,16,32,64,128]}},"required":["source_path","projection","rotation_degrees","polar_bins"]})),
        ("transport",json!({"type":"object","additionalProperties":false,"properties":{"surfaces":{"type":"array","minItems":1,"items":{"type":"object","additionalProperties":false,"properties":{"kind":{"const":"emission"},"material":{"type":"integer","minimum":0},"radiance":{"type":"array","minItems":3,"maxItems":3,"items":{"type":"number","minimum":0}}},"required":["kind","material","radiance"]}}},"required":["surfaces"]}))],
        &["scene","animation","shutter","options","width","height","path","gamut_id","reference_white_nits"]),
    run:|_,a|{
        if a.as_object().is_none_or(|o|o.keys().any(|k|!["scene","animation","shutter","options","width","height","path","gamut_id","reference_white_nits","environment","transport"].contains(&k.as_str()))){
            return Err("unsupported_shutter: unknown top-level argument; textured or other unsupported workflows are not silently ignored".into());
        }
        let scene:Scene=read(a,"scene")?;let animation:Animation=read(a,"animation")?;
        let options:Options=read(a,"options")?;let shutter:Shutter=read(a,"shutter")?;
        shutter.taps()?;
        let transport:Option<Transport>=if a.get("transport").is_some(){Some(read(a,"transport")?)}else{None};
        if options.lens.is_some()||transport.as_ref().is_some_and(|t|t.retains_escape()||t.has_mesh_emitter()){
            return Err("unsupported_shutter: explicit pinhole shutter requires no lens, mirror, dielectric or mesh emitter transport".into());
        }
        let w:usize=read(a,"width")?;let h:usize=read(a,"height")?;let path=str_arg(a,"path")?;
        let gamut:usize=read(a,"gamut_id")?;let white:f64=read(a,"reference_white_nits")?;
        if w==0||h==0||w>4096||h>4096||(w as u64*h as u64)>crate::resource_limits::current().max_pixels{
            return Err("limit_exceeded: native scene beauty target 1..4096 and session max_pixels".into());
        }
        if !path.to_ascii_lowercase().ends_with(".exr")||gamut>7||!white.is_finite()||!(1. ..=10000.).contains(&white){
            return Err("new EXR output, gamut_id 0..7, reference_white_nits 1..10000 required".into());
        }
        crate::render::staged_output::publish_new(path,|draft|{
            let environment=if a.get("environment").is_some(){
                let input:Environment=read(a,"environment")?;
                Some(Prepared::load(&input,gamut,white)?)
            }else{None};
            let out=scene_beauty::render_shutter(&scene,&animation,w,h,&options,environment.as_ref(),transport.as_ref(),&shutter)?;
            write(&out.output,draft,gamut,white,None,transport.is_some(),false,false,false,Some(&shutter))?;
            Ok(json!({"path":path,"size":[w,h],"gamut_id":gamut,"reference_white_nits":white,
                "alpha_mode":"associated","alpha_policy":"joint geometric pixel/time coverage","camera_model":"geometric_box_shutter",
                "shutter":{"open_seconds":shutter.open_seconds,"close_seconds":shutter.close_seconds,"samples":shutter.samples,"weighting":"uniform_box_midpoints"},
                "tap_times_seconds":out.tap_times_seconds,"samples_per_pixel":out.samples_per_pixel,
                "planned_rays":out.planned_rays,"compiled_triangle_samples":out.compiled_triangle_samples,
                "domain":"scene_linear","output":"lossless float32 RGBA EXR","tone_map":false,
                "backend":"cpu_bvh_animated_box_shutter","scalar_pinhole_registration":false,"stats":out.output.stats}))
        })
    }
}]
}
