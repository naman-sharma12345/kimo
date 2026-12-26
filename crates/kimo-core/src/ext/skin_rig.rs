//! Non-destructive descriptor-level skin baking. Rest/pose data remains in
//! the caller's original descriptor; this intentionally produces static meshes.
use super::kit::*;
use crate::threed::scene::{self, Scene, Source};
use serde::Deserialize;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Args {
    scene: Scene,
    time: Option<f64>,
}

pub fn commands() -> Vec<Command> {
    vec![Command{
        name:"bake_scene3d_skins",
        description:"Bake native skeletal and blendshape rigs to ordinary posed streams for interchange/export. Optional finite time evaluates embedded joint and morph keys; if omitted uses current local joint poses (bind local when absent) and morph weights. Preserves source indices, node worlds, materials and shared instance assignments. Original scene/rig is not mutated. Does not export live skeletons, constraints or motion samples.",
        mutates:false,
        schema:obj(vec![("scene",json!({"type":"object","description":"Native scene with one or more sources of kind skin"})),("time",n("optional animation sample time in seconds"))],&["scene"]),
        run:|_,v|{
            let Args{mut scene,time}=Args::deserialize(v).map_err(|e|format!("invalid_argument: skin bake: {e}"))?;
            if time.is_some_and(|t|!t.is_finite()){return Err("invalid_argument: finite skin bake time required".into());}
            scene::validate(&scene).map_err(|e|format!("invalid_source: {e}"))?;
            let (mut baked,mut vertices)=(0,0usize);
            for src in &mut scene.sources{
                if let Source::Skin{skin}=src{
                    if let Some(t)=time{skin.sample(t).map_err(|e|format!("invalid_source: {e}"))?;}
                    let stream=skin.deform().map_err(|e|format!("invalid_source: {e}"))?;
                    baked+=1;vertices=vertices.checked_add(stream.vertices.len()).ok_or("skin vertex overflow")?;
                    *src=Source::Stream{stream};
                }
            }
            Ok(json!({"scene":scene,"baked_skin_sources":baked,"deformed_vertices":vertices,
                "baked_animation_time":time,"mutated":false}))
        }
    }]
}
