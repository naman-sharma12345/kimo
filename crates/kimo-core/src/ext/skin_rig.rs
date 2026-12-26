//! Non-destructive descriptor-level skin baking. Rest/pose data remains in
//! the caller's original descriptor; this intentionally produces static meshes.
use super::kit::*;
use crate::threed::{scene::{self, Scene, Source}, skin::IkRequest};
use serde::Deserialize;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Args {
    scene: Scene,
    time: Option<f64>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct IkArgs { scene:Scene, source:usize, time:Option<f64>, ik:IkRequest }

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
    },Command{
        name:"solve_scene3d_two_bone_ik",
        description:"Solve an editable rigid two-bone IK pose with a source-local target and pole. Optional bend limits (0 straight, 180 folded), reject or clamp unreachable targets, and preserve tip world orientation by default. Time samples keyed source before solving. Returns new descriptor; shared instances receive same pose. No scaling, stretching, persistent constraints or UI.",
        mutates:false,
        schema:obj(vec![("scene",json!({"type":"object","description":"Native scene descriptor containing selected skin source"})),("source",json!({"type":"integer","minimum":0})),("time",n("optional finite source animation sample time")),("ik",json!({"type":"object","required":["root","middle","tip","target","pole"],"additionalProperties":false,"properties":{
          "root":{"type":"string"},"middle":{"type":"string"},"tip":{"type":"string"},
          "target":{"type":"array","minItems":3,"maxItems":3,"items":{"type":"number"}},
          "pole":{"type":"array","minItems":3,"maxItems":3,"items":{"type":"number"}},
          "bend_limits_degrees":{"type":"array","minItems":2,"maxItems":2,"items":{"type":"number","minimum":0,"maximum":180},"default":[0,180]},
          "unreachable":{"type":"string","enum":["reject","clamp"],"default":"reject"},
          "preserve_tip_world_orientation":{"type":"boolean","default":true}
        }}))],&["scene","source","ik"]),
        run:|_,v|{
            let IkArgs{mut scene,source,time,ik}=IkArgs::deserialize(v).map_err(|e|format!("invalid_argument: IK: {e}"))?;
            if time.is_some_and(|t|!t.is_finite()){return Err("invalid_argument: finite IK sample time required".into());}
            scene::validate(&scene).map_err(|e|format!("invalid_source: {e}"))?;
            let Some(Source::Skin{skin})=scene.sources.get_mut(source) else {return Err("invalid_source: IK source must be a native skin".into());};
            if let Some(t)=time{skin.sample(t).map_err(|e|format!("invalid_source: IK sample: {e}"))?;}
            let solved=skin.solve_two_bone_ik(&ik).map_err(|e|format!("invalid_source: IK: {e}"))?;
            Ok(json!({"scene":scene,"source":source,"sampled_time":time,"solution":solved,"mutated":false}))
        }
    }]
}
