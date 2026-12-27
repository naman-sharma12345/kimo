//! Conservative mapping of explicit stream-declared color metadata to the
//! existing Kimo managed input transform. No pixel-statistical camera guess.
use serde::Serialize;
use serde_json::Value;

#[derive(Clone,Debug,PartialEq,Eq,Serialize)]
pub struct Signal {
    pub gamut:usize,
    pub transfer:usize,
    pub bit_depth:u8,
    pub sampling:&'static str,
    pub domain:&'static str,
}

fn depth(pix:&str)->Option<(&'static str,u8)>{
    if ["rgb24","bgr24","rgba","bgra","argb","abgr","gbrp","gbrap"].contains(&pix){return Some(("rgb",8))}
    if ["rgb48le","rgb48be","bgr48le","bgr48be","rgba64le","rgba64be","bgra64le","bgra64be"].contains(&pix){return Some(("rgb",16))}
    for prefix in ["gbrp","gbrap","yuv420p","yuv422p","yuv444p","yuva420p","yuva422p","yuva444p"]{
        if let Some(tail)=pix.strip_prefix(prefix){
            let sampling=if prefix.starts_with("gbr"){"rgb"}else{"yuv"};
            let n=match tail{""=>8,"10le"|"10be"=>10,"12le"|"12be"=>12,"16le"|"16be"=>16,_=>continue};
            return Some((sampling,n))
        }
    }
    None
}
/// Exact, deliberately narrow supported mapping. Reject conflicting/missing
/// declarations rather than equating container tags with calibrated camera data.
pub fn classify(stream:&Value)->Result<Signal,String>{
    if stream["codec_type"]!="video"{return Err("requires video signal".into())}
    let codec=stream["codec_name"].as_str().unwrap_or("");
    if !["ffv1","h264","hevc","prores"].contains(&codec){return Err("unsupported declared source codec; no RAW or camera-log inference".into())}
    let pix=stream["pix_fmt"].as_str().unwrap_or("");
    let(sampling,container_depth)=depth(pix).ok_or("unsupported RGB/YUV pixel format; no Bayer, palette, or unknown packing inference")?;
    let raw_bits=match stream.get("bits_per_raw_sample"){
        None|Some(Value::Null)=>None,
        Some(v)=>{let b=v.as_u64().or_else(||v.as_str().and_then(|s|s.parse().ok()));
            if b.is_none()&&!matches!(v.as_str(),Some("N/A"|"unknown"|"unspecified")){return Err("unrecognized declared raw sample depth".into())}
            b.filter(|n|*n!=0)}
    };
    if raw_bits.is_some_and(|b|b>container_depth as u64){return Err("inconsistent declared source sample depth".into())}
    let bit_depth=raw_bits.map(|b|b as u8).unwrap_or(container_depth);
    if bit_depth<8 {return Err("unsupported source sample precision".into())}
    if stream["side_data_list"].as_array().is_some_and(|a|a.iter().any(|v|{
        let kind=v["side_data_type"].as_str().unwrap_or("").to_ascii_lowercase();
        ["dolby","dovi","dynamic hdr","hdr dynamic","icc profile"].iter().any(|k|kind.contains(*k))
    })){return Err("dynamic HDR or ICC interpretation requires a separate supported source contract".into())}
    let gamut=match stream["color_primaries"].as_str(){Some("bt709")=>0,Some("bt2020")=>1,Some("smpte432")=>2,_=>return Err("missing or unsupported declared color primaries; no camera brand inference".into())};
    let matrix=stream["color_space"].as_str().unwrap_or("");
    let range=stream["color_range"].as_str().unwrap_or("");
    if sampling=="rgb"{
        if !["gbr","rgb"].contains(&matrix)||range!="pc"{return Err("RGB source requires explicit identity matrix and full range".into())}
    }else if !["tv","pc"].contains(&range)||gamut==2||matrix!=(if gamut==0{"bt709"}else{"bt2020nc"}){
        return Err("YUV source requires explicit limited/full range and matching BT.709 or nonconstant-luminance BT.2020 matrix; P3 RGB only".into())
    }
    let(transfer,domain)=match stream["color_transfer"].as_str(){
        Some("bt709") if gamut==0=>(8,"relative linear via declared BT709 OETF inverse"),
        Some("iec61966-2-1") if gamut==0||gamut==2=>(1,"relative linear via declared sRGB inverse"),
        Some("linear") if sampling=="rgb"&&bit_depth>=16=>(0,"normalized linear RGB samples; not RAW or extended float light"),
        Some("smpte2084") if gamut==1&&bit_depth>=10=>(6,"PQ absolute display light relative to declared reference white"),
        Some("arib-std-b67") if gamut==1&&bit_depth>=10=>(7,"HLG requires caller-declared reference OOTF target"),
        _=>return Err("unsupported or ambiguous transfer/gamut/depth combination; no log or HDR inference".into()),
    };
    Ok(Signal{gamut,transfer,bit_depth,sampling,domain})
}
/// Same managed decode route as explicitly declared inputs. This does not
/// configure a project, pick an HDR target, or apply display mapping.
pub fn validate_project_route(p:&crate::model::Project,s:&Signal,white:Option<f64>)->Result<(),String>{
    let q=&p.color_pipeline;q.validate()?;
    if !q.enabled||!q.linear_resample{return Err("configure managed color with linear_resample=true before conform; no project defaults changed".into())}
    if p.hdr_tonemap||p.color_tag_sanity||p.frame_blend_conform{return Err("disable legacy decoder tone mapping, retagging and encoded-domain FPS blending before conform".into())}
    q.check_reference_input(s.gamut,s.transfer)?;
    if [6,7].contains(&s.transfer){
        if white.is_none_or(|v|!v.is_finite()||v.to_bits()!=q.reference_white.to_bits()){
            return Err("explicit reference_white_nits must exactly match the managed HDR project".into())
        }
        if q.output_gamut!=1||(q.output_transfer!=6&&!(q.output_transfer==7&&q.hlg_reference_peak_nits.is_some()))||q.tone_map||q.gamut_compress{
            return Err("HDR source conform requires explicit Rec2020 PQ or reference HLG delivery, no implicit tone/gamut mapping".into())
        }
        if s.transfer==7&&q.hlg_input_reference_peak_nits.is_none(){return Err("configure explicit HLG source reference peak; header cannot determine reference monitor light".into())}
    }
    Ok(())
}
