use super::kit::*;
use crate::color::deep::{self, Op};
pub fn commands() -> Vec<Command> {
    let one = || {
        vec![
            (
                "source_path",
                s("Input deep scanline or one-level deep tiled EXR"),
            ),
            (
                "source_part_index",
                json!({"type":"integer","minimum":0,"description":"File-order part index; required for multipart"}),
            ),
            ("path", s("Destination EXR, distinct from sources")),
        ]
    };
    let mut two = one();
    two.push(("other_path", s("Second registered scene-linear deep EXR")));
    two.push(("other_part_index",json!({"type":"integer","minimum":0,"description":"File-order part index; required for multipart"})));
    two.push(("tile_size",json!({"type":"array","minItems":2,"maxItems":2,"items":{"type":"integer","minimum":1,"maximum":1024},"description":"Optional deep tiled output [width,height]; default scanlines"})));
    let mut mask = one();
    mask.push((
        "holdout_path",
        s("Registered deep EXR providing only occluder opacity and depths"),
    ));
    mask.push(("holdout_part_index",json!({"type":"integer","minimum":0,"description":"File-order part index; required for multipart"})));
    vec![
        Command{name:"merge_deep_exr",description:"Combine deep RGBA,Z[,ZBack] EXRs in optical depth, split overlapping volumes and write a tidy float32 deep scanline or one-level tiled EXR. No flat-layer approximation.",mutates:false,schema:obj(two,&["source_path","other_path","path"]),run:|_,a|deep::run(Op::Merge,a)},
        Command{name:"flatten_deep_exr",description:"Tidy and composite the depth samples of a deep EXR to an associated float32 RGBA scanline EXR. Retains signed HDR and zero-alpha emission.",mutates:false,schema:obj(one(),&["source_path","path"]),run:|_,a|deep::run(Op::Flatten,a)},
        Command{name:"holdout_deep_exr",description:"Composite a deep beauty through a deep holdout. Matte contributes extinction, not emitted light or beauty alpha; output is flat associated float32 RGBA EXR.",mutates:false,schema:obj(mask,&["source_path","holdout_path","path"]),run:|_,a|deep::run(Op::Holdout,a)},
    ]
}
