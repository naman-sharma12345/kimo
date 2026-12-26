use super::kit::*;
use crate::color::display_finish::{Profile, RequestStep, Prepared};

pub fn commands() -> Vec<Command> {
    vec![
        Command {
            name: "set_display_finish",
            description: "Set a pinned ordered finishing stack after ONE configured Rec709/sRGB output transform in an enabled working-linear project. Steps: {kind:'lut',path,intensity?}, {kind:'cdl',params}, {kind:'film_finish',params}. Static explicitly display-encoded controls only. Max eight steps/two LUTs. LUT bytes/hash pinned at set, rechecked pre-render. Clear before changing delivery transform; no inverse OCIO, native-view or PQ/HLG look. Working float interchange unchanged.",
            mutates: true,
            schema: json!({"type":"object","additionalProperties":false,"properties":{
                "clear":{"type":"boolean"},
                "observe":{"oneOf":[{"type":"boolean"},{"type":"string","enum":["off","numbers","fast","full"]}]},
                "expect":{"oneOf":[{"type":"object"},{"type":"array","items":{"type":"object"}}]},
                "on_fail":{"type":"string","enum":["keep","undo"]},
                "steps":{"type":"array","minItems":1,"maxItems":8,"items":{"oneOf":[
                    {"type":"object","additionalProperties":false,"required":["kind","path"],"properties":{"kind":{"const":"lut"},"path":{"type":"string"},"intensity":{"type":"number","minimum":0,"maximum":1}}},
                    {"type":"object","additionalProperties":false,"required":["kind"],"properties":{"kind":{"const":"cdl"},"params":{"type":"object","additionalProperties":{"type":"number"}}}},
                    {"type":"object","additionalProperties":false,"required":["kind"],"properties":{"kind":{"const":"film_finish"},"params":{"type":"object","additionalProperties":{"type":"number"}}}}
                ]}}
            }}),
            run: |ss,a| {
                let args=a.as_object().ok_or("display finish arguments must be an object")?;
                if args.keys().any(|k|k!="clear" && k!="steps"){return Err("unknown display finish argument".into());}
                let clear=match args.get("clear"){None=>false,Some(x)=>x.as_bool().ok_or("clear must be boolean")?};
                if clear {
                    if a.get("steps").is_some() { return Err("clear and steps are mutually exclusive".into()); }
                    ss.project.display_finish=None;
                    return Ok(json!({"cleared":true}));
                }
                let steps: Vec<RequestStep> = serde_json::from_value(a.get("steps").ok_or("steps required")?.clone()).map_err(|e|e.to_string())?;
                let profile = Profile::from_request(&ss.project, steps)?;
                ss.project.display_finish=Some(profile);
                Ok(json!({"profile":ss.project.display_finish, "route":"configured_rec709_srgb", "working_float_unchanged":true}))
            }
        },
        Command {
            name: "inspect_display_finish",
            description: "Inspect configured delivery finishing binding and check all pinned file bytes and parameter contracts. Does not apply a look or change the project.",
            mutates:false,
            schema:obj(vec![],&[]),
            run:|ss,_| {
                let validation=Prepared::for_project(&ss.project);
                Ok(json!({"profile":ss.project.display_finish,"ready":validation.is_ok(),"error":validation.err(),
                    "supported":["render_frame","preview_range","contact_sheet","look","watch","observe","expect","render_high_bit_still","export","export_high_bit"],"route":"configured_rec709_srgb"}))
            }
        },
        Command {
            name:"audit_display_finish",
            description:"Compare actual float pixel ranges after configured display transform and after the pinned display finish, before quantization. Not a quality score, HDR certification or broadcast-range audit.",
            mutates:false,
            schema:obj(vec![("time",n("timeline seconds"))],&["time"]),
            run:|ss,a|{
                let t=num_arg(a,"time")?;
                let q=Prepared::for_project(&ss.project)?.ok_or("set_display_finish first")?;
                crate::render::prepare_at(&ss.project,&mut ss.cache,Some(t))?;
                let mut f=crate::render::render_frame(&ss.project,t,&ss.cache)?;
                let working=crate::color::output_audit::range(&f);
                crate::color::pipeline::output_unfinished(&ss.project,&mut f)?;
                let before=crate::color::output_audit::range(&f);
                q.apply(&mut f,(t*ss.project.fps).round() as u64)?;
                Ok(json!({"time":t,"working":working,"configured_encoded_before_finish":before,"display_finished_before_quantization":crate::color::output_audit::range(&f),
                    "quantization":"integer exports subsequently clamp 0..1; no clipped-input detail recovery"}))
            }
        },
    ]
}
