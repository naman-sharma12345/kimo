use super::kit::*;
pub fn commands()->Vec<Command>{vec![
Command{name:"set_ocio_view_delivery",description:"Store an explicit native OCIO view video selection. Caller declares input scene-linear gamut and actual view output gamut/transfer independently of view names. Validates config/pair; ordinary export remains unchanged.",mutates:true,schema:obj(vec![("selection",json!({"type":"object","properties":{"config_path":{"type":"string"},"source":{"type":"string"},"display":{"type":"string"},"view":{"type":"string"},"input_gamut":{"type":"integer","minimum":0,"maximum":7},"output_gamut":{"type":"integer","minimum":0,"maximum":1},"output_transfer":{"type":"integer","enum":[0,1,6,7,8]}},"required":["config_path","source","display","view","input_gamut","output_gamut","output_transfer"],"additionalProperties":false}))],&["selection"]),run:|ss,a|{
#[cfg(not(feature="native-ocio"))]{let _=(ss,a);Err("requires native-ocio feature and OCIO2.5.1".into())}
#[cfg(feature="native-ocio")]{if ss.project.ocio_view_delivery.as_ref().is_some_and(|s|s.is_pinned()){return Err("clear the pinned view explicitly before selecting legacy unpinned delivery".into())}let s:crate::color::view_video::Selection=serde_json::from_value(a.get("selection").ok_or("selection required")?.clone()).map_err(|e|e.to_string())?;if s.is_pinned(){return Err("use set_pinned_ocio_view_delivery; stored bindings cannot be supplied directly".into())}s.processor(&ss.project)?;ss.project.ocio_view_delivery=Some(s);Ok(json!({"selection":ss.project.ocio_view_delivery,"ordinary_export_unchanged":true}))}
}},
Command{name:"export_ocio_view_video",description:"Encode through stored explicit OCIO display/view including looks. Legacy unpinned native OCIO2.5.1 or pinned patched OCIO2.5.2 Rec709/sRGB or explicit display-linear Rec2020-to-PQ/reference-HLG view. Pinned route verifies exact config bytes and source reference white, stages output and rejects excursions. Bypasses configured project output, audio retained. Ordinary export unchanged.",mutates:false,schema:obj(vec![("path",s("video output")),("format",json!({"type":"string","enum":["hevc10","ffv1_16"]})),("crf",json!({"type":"integer","minimum":0,"maximum":51}))],&["path","format"]),run:|ss,a|{
#[cfg(not(feature="native-ocio"))]{let _=a;if ss.project.ocio_view_delivery.as_ref().is_some_and(|s|s.is_pinned()){Err("pinned view requires native-ocio feature and exact patched OCIO2.5.2".into())}else{Err("requires native-ocio feature and OCIO2.5.1".into())}}
#[cfg(feature="native-ocio")]{let crf=match a.get("crf"){None=>20,Some(v)=>v.as_u64().filter(|v|*v<=51).ok_or("integer crf0..51 required")? as u32};crate::color::view_video::export(&ss.project,str_arg(a,"path")?,str_arg(a,"format")?,crf)}
}},
Command{name:"export_pinned_ocio_pq_hdr10",description:"Export pinned PQ HEVC10 MP4 with explicit caller mastering and content declarations, verified in actual staged file before publish. Exact 0.00002 xy and 0.0001nit quantization, peak must match pin. No inherited metadata or measured light/calibration claim. No project mutation.",mutates:false,
schema:obj(vec![("path",s("HEVC10 .mp4 output")),("crf",json!({"type":"integer","minimum":0,"maximum":51})),("metadata",json!({"type":"object","properties":{"red":{"type":"array","items":{"type":"number"},"minItems":2,"maxItems":2},"green":{"type":"array","items":{"type":"number"},"minItems":2,"maxItems":2},"blue":{"type":"array","items":{"type":"number"},"minItems":2,"maxItems":2},"white":{"type":"array","items":{"type":"number"},"minItems":2,"maxItems":2},"min_nits":{"type":"number","minimum":0},"max_nits":{"type":"number","minimum":100,"maximum":10000},"max_cll":{"type":"integer","minimum":1,"maximum":10000},"max_fall":{"type":"integer","minimum":1,"maximum":10000}},"required":["red","green","blue","white","min_nits","max_nits","max_cll","max_fall"],"additionalProperties":false}))],&["path","metadata"]),
run:|ss,a|{
    if a.as_object().is_none_or(|o|o.keys().any(|k|!["path","metadata","crf"].contains(&k.as_str()))){return Err("unknown explicit pinned PQ HDR10 argument".into())}
    #[cfg(not(feature="native-ocio"))]{let _=ss;Err("explicit pinned PQ HDR10 requires native-ocio feature and exact patched OCIO2.5.2".into())}
    #[cfg(feature="native-ocio")]{
        let crf=match a.get("crf"){None=>20,Some(v)=>v.as_u64().filter(|v|*v<=51).ok_or("integer crf0..51 required")? as u32};
        let mastering:crate::color::metadata::Mastering=serde_json::from_value(a.get("metadata").ok_or("explicit mastering metadata required")?.clone()).map_err(|e|e.to_string())?;
        crate::color::view_video::export_pinned_pq_hdr10(&ss.project,str_arg(a,"path")?,crf,&mastering)
    }
}},
Command{name:"set_pinned_ocio_view_delivery",description:"Store explicit forward Rec709/sRGB (gamut0 transfer1) native OCIO2.5.2 display/view with looks. Binds exact self-contained UTF8 config SHA256, declared current working gamut and reference_white_nits; no context variables/external files, no output transform layering. clear:true removes only the pinned selection. Ordinary export unchanged.",mutates:true,
schema:obj(vec![("selection",json!({"type":"object","properties":{"config_path":{"type":"string"},"source":{"type":"string"},"display":{"type":"string"},"view":{"type":"string"},"input_gamut":{"type":"integer","minimum":0,"maximum":7},"output_gamut":{"type":"integer","const":0},"output_transfer":{"type":"integer","const":1}},"required":["config_path","source","display","view","input_gamut","output_gamut","output_transfer"],"additionalProperties":false})),("reference_white_nits",n("Explicit source reference white identical to project")),("clear",json!({"type":"boolean"}))],&[]),
run:|ss,a|{
    let clear=match a.get("clear"){None=>false,Some(v)=>v.as_bool().ok_or("clear must be boolean")?};
    if a.as_object().is_none_or(|o|o.keys().any(|k|!["selection","reference_white_nits","clear"].contains(&k.as_str()))){return Err("unknown pinned selection argument".into())}
    if clear {
        if a.get("selection").is_some()||a.get("reference_white_nits").is_some(){return Err("clear cannot include selection/reference white".into())}
        if ss.project.ocio_view_delivery.as_ref().is_some_and(|s|!s.is_pinned()){return Err("refusing to clear legacy unpinned view using pinned route".into())}
        if ss.project.ocio_view_delivery.is_none(){return Ok(json!({"cleared":false,"no_history":true,"ordinary_export_unchanged":true}))}
        ss.project.ocio_view_delivery=None;return Ok(json!({"cleared":true,"ordinary_export_unchanged":true}))
    }
    #[cfg(not(feature="native-ocio"))]{let _=ss;Err("pinned view requires native-ocio feature and exact patched OCIO2.5.2".into())}
    #[cfg(feature="native-ocio")]{
        let s:crate::color::view_video::Selection=serde_json::from_value(a.get("selection").ok_or("selection required")?.clone()).map_err(|e|e.to_string())?;
        let s=s.pin(&ss.project,num_arg(a,"reference_white_nits")?)?;
        if ss.project.ocio_view_delivery.as_ref()==Some(&s){return Ok(json!({"selection":s,"no_history":true,"ordinary_export_unchanged":true,"configured_project_output_applied":false}))}
        ss.project.ocio_view_delivery=Some(s);
        Ok(json!({"selection":ss.project.ocio_view_delivery,"ordinary_export_unchanged":true,"configured_project_output_applied":false}))
    }
}},
Command{name:"set_pinned_ocio_pq_view_delivery",description:"Bind explicit scene-to-display-linear Rec2020 OCIO2.5.2 view and native PQ signal encoding. Pin exact config SHA256, source white, caller-declared display-linear unit nits and target peak; no inherited mastering metadata, HLG or calibrated display claim. Ordinary export unchanged; clear with set_pinned_ocio_view_delivery.",mutates:true,
schema:obj(vec![("selection",json!({"type":"object","properties":{"config_path":{"type":"string"},"source":{"type":"string"},"display":{"type":"string"},"view":{"type":"string"},"input_gamut":{"type":"integer","minimum":0,"maximum":7},"output_gamut":{"type":"integer","const":1},"output_transfer":{"type":"integer","const":6}},"required":["config_path","source","display","view","input_gamut","output_gamut","output_transfer"],"additionalProperties":false})),("reference_white_nits",n("Explicit source reference white identical to project")),("pq_display_linear",json!({"type":"object","properties":{"output_space":{"type":"string"},"display_linear_unit_nits":{"type":"number","minimum":1,"maximum":10000},"target_peak_nits":{"type":"number","minimum":100,"maximum":10000}},"required":["output_space","display_linear_unit_nits","target_peak_nits"],"additionalProperties":false}))],&["selection","reference_white_nits","pq_display_linear"]),run:|ss,a|{
    if a.as_object().is_none_or(|o|o.keys().any(|k|!["selection","reference_white_nits","pq_display_linear"].contains(&k.as_str()))){return Err("unknown pinned PQ argument".into())}
    #[cfg(not(feature="native-ocio"))]{let _=ss;Err("pinned PQ view requires native-ocio feature and exact patched OCIO2.5.2".into())}
    #[cfg(feature="native-ocio")]{
        let s:crate::color::view_video::Selection=serde_json::from_value(a.get("selection").ok_or("selection required")?.clone()).map_err(|e|e.to_string())?;
        let pq:crate::color::view_video::PqViewBinding=serde_json::from_value(a.get("pq_display_linear").ok_or("pq_display_linear declaration required")?.clone()).map_err(|e|e.to_string())?;
        let s=s.pin_pq(&ss.project,num_arg(a,"reference_white_nits")?,pq)?;
        if ss.project.ocio_view_delivery.as_ref()==Some(&s){return Ok(json!({"selection":s,"no_history":true,"ordinary_export_unchanged":true,"configured_project_output_applied":false,"mastering_metadata_inherited":false}))}
        ss.project.ocio_view_delivery=Some(s);
        Ok(json!({"selection":ss.project.ocio_view_delivery,"ordinary_export_unchanged":true,"configured_project_output_applied":false,"mastering_metadata_inherited":false}))
    }
}},
Command{name:"set_pinned_ocio_hlg_view_delivery",description:"Bind explicit scene-to-display-linear Rec2020 OCIO2.5.2 view and native reference HLG encoding. Pins exact config, source white, caller-declared view display unit and 400..2000 nit zero-black reference peak. Strict nominal inverse OOTF then HLG OETF once; no inherited mastering or calibrated display claim. Ordinary export unchanged; clear with set_pinned_ocio_view_delivery.",mutates:true,
schema:obj(vec![("selection",json!({"type":"object","properties":{"config_path":{"type":"string"},"source":{"type":"string"},"display":{"type":"string"},"view":{"type":"string"},"input_gamut":{"type":"integer","minimum":0,"maximum":7},"output_gamut":{"type":"integer","const":1},"output_transfer":{"type":"integer","const":7}},"required":["config_path","source","display","view","input_gamut","output_gamut","output_transfer"],"additionalProperties":false})),("reference_white_nits",n("Explicit source reference white identical to project")),("hlg_display_linear",json!({"type":"object","properties":{"output_space":{"type":"string"},"display_linear_unit_nits":{"type":"number","minimum":1,"maximum":2000},"target_peak_nits":{"type":"number","minimum":400,"maximum":2000}},"required":["output_space","display_linear_unit_nits","target_peak_nits"],"additionalProperties":false}))],&["selection","reference_white_nits","hlg_display_linear"]),run:|ss,a|{
    if a.as_object().is_none_or(|o|o.keys().any(|k|!["selection","reference_white_nits","hlg_display_linear"].contains(&k.as_str()))){return Err("unknown pinned HLG argument".into())}
    #[cfg(not(feature="native-ocio"))]{let _=ss;Err("pinned HLG view requires native-ocio feature and exact patched OCIO2.5.2".into())}
    #[cfg(feature="native-ocio")]{
        let s:crate::color::view_video::Selection=serde_json::from_value(a.get("selection").ok_or("selection required")?.clone()).map_err(|e|e.to_string())?;
        let hlg:crate::color::view_video::HlgViewBinding=serde_json::from_value(a.get("hlg_display_linear").ok_or("hlg_display_linear declaration required")?.clone()).map_err(|e|e.to_string())?;
        let s=s.pin_hlg(&ss.project,num_arg(a,"reference_white_nits")?,hlg)?;
        if ss.project.ocio_view_delivery.as_ref()==Some(&s){return Ok(json!({"selection":s,"no_history":true,"ordinary_export_unchanged":true,"configured_project_output_applied":false,"mastering_metadata_inherited":false}))}
        ss.project.ocio_view_delivery=Some(s);
        Ok(json!({"selection":ss.project.ocio_view_delivery,"ordinary_export_unchanged":true,"configured_project_output_applied":false,"mastering_metadata_inherited":false}))
    }
}},
Command{name:"inspect_pinned_ocio_view_delivery",description:"Inspect pinned selection readiness, exact source binding and native processor availability. No rendering or mutation; stale config/reference white/version reported. Legacy selection is not a pinned view.",mutates:false,schema:obj(vec![],&[]),run:|ss,_|{
    let Some(s)=ss.project.ocio_view_delivery.as_ref().filter(|s|s.is_pinned())else{return Ok(json!({"pinned":false,"ready":false}))};
    #[cfg(not(feature="native-ocio"))]{Ok(json!({"pinned":true,"selection":s,"ready":false,"error":"requires native-ocio feature and exact patched OCIO2.5.2"}))}
    #[cfg(feature="native-ocio")]{let e=s.processor(&ss.project).err();Ok(json!({"pinned":true,"selection":s,"ready":e.is_none(),"error":e,"ocio_version":crate::color::ocio_config::version()}))}
}},
Command{name:"render_pinned_ocio_view_still",description:"Render native 16-bit signal PNG through same pinned forward OCIO2.5.2 Rec709/sRGB or Rec2020/PQ/HLG view as explicit export. Looks included, no configured output transform, transactional destination, strict nominal RGB. NOT calibrated display preview.",mutates:false,schema:obj(vec![("path",s("16-bit encoded .png")),("time",n("exact delivered timeline frame time in seconds"))],&["path","time"]),run:|ss,a|{
    #[cfg(not(feature="native-ocio"))]{let _=(ss,a);Err("pinned view requires native-ocio feature and exact patched OCIO2.5.2".into())}
    #[cfg(feature="native-ocio")]{crate::color::view_video::render_pinned_still(&ss.project,str_arg(a,"path")?,num_arg(a,"time")?)}
}}
]}
