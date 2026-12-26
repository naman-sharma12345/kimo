//! Stable 2D/3D layer membership, independent of momentary keyframe values.
use super::kit::*;
use crate::keyframe::Prop;
use crate::three_d::DIMENSION;

fn run(ss: &mut Session, a: &Value) -> Result<Value, String> {
    let id = str_arg(a, "clip_id")?;
    let mode = str_arg(a, "mode")?;
    let c = ss
        .project
        .find_clip_mut(id)
        .ok_or_else(|| format!("no clip '{id}'"))?;
    match mode {
        "auto" => {
            c.props.remove(DIMENSION);
        }
        "3d" => crate::three_d::force_3d(c),
        "2d" => {
            c.props.insert(DIMENSION.into(), Prop::new(-1.0));
        }
        _ => return Err("mode must be auto, 2d or 3d".into()),
    }
    Ok(json!({"clip_id":id,"mode":mode}))
}

pub fn commands() -> Vec<Command> {
    vec![Command {
        name:"set_layer_dimension",
        description:"Explicitly classify a clip's composited layer as a camera-projected 3D plane or a flat 2D layer, regardless of its animated tilt/depth. 3d remains projected even when all three tilt/depth values are exactly zero. 2d preserves 3D keys but suppresses their projection. auto restores the legacy instantaneous nonzero rot_x/rot_y/pos_z behavior (default for older projects). Does not change the rendering of scene objects inside a source. Undoable.",
        schema:obj(vec![("clip_id",s("layer")),("mode",json!({"type":"string","enum":["auto","2d","3d"]}))],&["clip_id","mode"]),
        mutates:true,run,
    }]
}
