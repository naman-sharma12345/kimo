//! Explicit native view delivery, never selected by ordinary export.
use serde::{Serialize,Deserialize};
use crate::model::Project;
use serde_json::Value;
pub const PINNED_OCIO_VERSION:&str="2.5.2";
#[derive(Clone,Debug,Serialize,Deserialize,PartialEq)]
#[serde(deny_unknown_fields)]
pub struct ReferenceBinding {
    pub config_sha256:String,
    pub reference_white_nits:f64,
    pub ocio_version:String,
}
#[derive(Clone,Debug,Serialize,Deserialize,PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Selection {pub config_path:String,pub source:String,pub display:String,pub view:String,pub input_gamut:usize,pub output_gamut:usize,pub output_transfer:usize,
    /// Absent retains the old explicit, unpinned 2.5.1 video route.
    #[serde(default,skip_serializing_if="Option::is_none")]
    pub pinned_reference_binding:Option<ReferenceBinding>,
}
impl Selection {
    pub fn is_pinned(&self)->bool{self.pinned_reference_binding.is_some()}
    fn validate_binding_shape(&self)->Result<(),String>{
        let Some(b)=&self.pinned_reference_binding else{return Ok(())};
        if b.ocio_version!=PINNED_OCIO_VERSION||b.config_sha256.len()!=64||!b.config_sha256.bytes().all(|x|x.is_ascii_digit()||(b'a'..=b'f').contains(&x)){
            return Err("pinned OCIO requires exact 2.5.2 version and lowercase SHA256 digest".into())
        }
        if !b.reference_white_nits.is_finite()||!(1. ..=10000.).contains(&b.reference_white_nits)||self.input_gamut>7||self.output_gamut!=0||self.output_transfer!=1{
            return Err("pinned OCIO requires finite reference white 1..10000 nits, explicit Rec709 gamut0/sRGB transfer1 output, valid source gamut".into())
        }
        if self.config_path.is_empty()||self.config_path.len()>4096||self.config_path.contains('\0')||self.config_path.contains("://")||self.config_path.starts_with('-')||!self.config_path.to_ascii_lowercase().ends_with(".ocio"){
            return Err("pinned OCIO requires local regular .ocio UTF8 config".into())
        }
        for name in [&self.source,&self.display,&self.view]{
            if name.is_empty()||name.len()>4096||name.contains('\0')||name.contains('$')||name.contains('%'){return Err("pinned OCIO requires literal source/display/view names".into())}
        }
        Ok(())
    }
    #[cfg(feature="native-ocio")]
    pub fn pin(mut self,p:&Project,reference_white_nits:f64)->Result<Self,String>{
        if self.is_pinned(){return Err("pin is generated from current config bytes; do not supply a saved binding".into())}
        // Shape and current project declarations before any file access.
        self.pinned_reference_binding=Some(ReferenceBinding{config_sha256:"0".repeat(64),reference_white_nits,ocio_version:PINNED_OCIO_VERSION.into()});
        self.delivery(p)?;
        if super::ocio_config::version()!=PINNED_OCIO_VERSION{return Err("pinned view requires exact patched OCIO 2.5.2".into())}
        let(bytes,digest)=read_config(p,&self.config_path)?;
        let text=std::str::from_utf8(&bytes).map_err(|_|"pinned OCIO config must be UTF8")?;
        super::ocio_config::Config::from_pinned_text(text)?.display_processor(&self.source,&self.display,&self.view)?;
        self.pinned_reference_binding.as_mut().unwrap().config_sha256=digest;
        Ok(self)
    }
 pub fn delivery(&self,p:&crate::model::Project)->Result<super::pipeline::Pipeline,String>{
 let q=&p.color_pipeline;q.validate()?;self.validate_binding_shape()?;if q.is_reference_display_master(){return Err("clear HLG reference display delivery before using a separate native OCIO view; the view bypasses the configured inverse OOTF".into())}if !q.enabled||self.input_gamut!=q.working_gamut{return Err("view delivery requires enabled scene-linear project and input_gamut matching working_gamut; source space must represent that gamut/white".into())}
 if let Some(b)=&self.pinned_reference_binding{
    if q.reference_white.to_bits()!=b.reference_white_nits.to_bits(){return Err("pinned OCIO view reference white stale; bind the new scene-linear declaration explicitly".into())}
    if p.hdr_tonemap||p.color_tag_sanity||p.frame_blend_conform||!q.linear_resample{return Err("pinned OCIO view requires linear_resample=true and legacy decoder tone map, retag and encoded FPS blend disabled".into())}
    // PQ input decodes to declared display-linear light, not a scene
    // exposure. Do not silently send it to another scene-to-display view.
    fn check_scene_sources(tracks:&[crate::model::Track],default:usize,depth:usize)->Result<(),String>{
        if depth>64{return Err("pinned OCIO scene input nesting exceeds limit".into())}
        for c in tracks.iter().flat_map(|t|t.clips.iter()){
            crate::guard::check();
            match &c.source{
                crate::model::Source::Media{..}=>{
                    let transfer=c.props.get("input_transfer").map_or(default as f64,|v|v.base);
                    if transfer==6.{return Err("pinned OCIO scene view cannot reinterpret a declared PQ display-light source as scene exposure".into())}
                },
                crate::model::Source::Precomp{tracks,..}=>check_scene_sources(tracks,default,depth+1)?,
                _=>{}
            }
        }
        Ok(())
    }
    check_scene_sources(&p.tracks,q.input_transfer,0)?;
    if p.display_finish.is_some(){return Err("clear configured SDR display finish before using separate pinned OCIO view".into())}
 }
 let mut d=q.clone();d.output_gamut=self.output_gamut;d.output_transfer=self.output_transfer;d.mastering=None;
 if self.is_pinned(){d.tone_map=false;d.gamut_compress=false;}d.validate()?;super::encode_contract::high(&d,"hevc10")?;Ok(d)
 }
 #[cfg(feature="native-ocio")]
 pub fn processor(&self,p:&Project)->Result<super::ocio_config::Processor,String>{
    self.delivery(p)?;
    if let Some(binding)=&self.pinned_reference_binding{
        if super::ocio_config::version()!=PINNED_OCIO_VERSION{return Err("pinned view requires exact patched OCIO 2.5.2".into())}
        let(bytes,digest)=read_config(p,&self.config_path)?;
        if digest!=binding.config_sha256{return Err("pinned OCIO config bytes changed; rebind explicitly after reviewing the config".into())}
        let text=std::str::from_utf8(&bytes).map_err(|_|"pinned OCIO config must be UTF8")?;
        return super::ocio_config::Config::from_pinned_text(text)?.display_processor(&self.source,&self.display,&self.view);
    }
    if super::ocio_config::version()!="2.5.1"{return Err("legacy unpinned view video requires native OCIO 2.5.1; use explicit pinned view with patched 2.5.2".into())}
    super::ocio_config::Config::from_file(&crate::deps::resolve_str(&self.config_path))?.display_processor(&self.source,&self.display,&self.view)
 }
}
/// A project containing a new pinned view or persisted template/hook for it
/// must advertise schema18. Legacy selections retain the old semantics.
pub fn project_uses_pinned_ocio(p:&Project)->bool{
    fn pinned_tool(v:&str)->bool{matches!(v,"set_pinned_ocio_view_delivery"|"render_pinned_ocio_view_still"|"inspect_pinned_ocio_view_delivery")}
    fn literal(v:&Value)->bool{match v{
        Value::Object(o)=>o.get("pinned_reference_binding").is_some_and(|v|!v.is_null())||
            o.get("tool").and_then(Value::as_str).is_some_and(pinned_tool)||
            o.values().any(literal),
        Value::Array(a)=>a.iter().any(literal),Value::String(s)=>pinned_tool(s),_=>false
    }}
    p.ocio_view_delivery.as_ref().is_some_and(Selection::is_pinned)||
        p.templates.iter().any(|t|t.ops.iter().any(literal)||t.params.iter().filter_map(|p|p.default.as_ref()).any(literal))||
        p.hooks.values().flatten().any(|h|literal(&h.args))
}
/// Validate the serialized shape without filesystem or optional OCIO access.
/// An otherwise valid project may later change working settings; explicit
/// pinned render/inspect then rejects stale binding, ordinary export unaffected.
pub fn validate_pinned_ocio_project(p:&Project)->Result<(),String>{
    if let Some(s)=&p.ocio_view_delivery{s.validate_binding_shape()?}
    Ok(())
}
#[cfg(feature="native-ocio")]
fn read_config(p:&Project,stored:&str)->Result<(Vec<u8>,String),String>{
    use std::io::Read;
    const LIMIT:usize=4*1024*1024;
    crate::resource_limits::reserve((LIMIT+1)*3)?;
    let path=p.resolve(stored);
    if !std::fs::metadata(&path).map_err(|e|format!("pinned OCIO config: {e}"))?.is_file(){return Err("pinned OCIO requires regular config file".into())}
    let file=std::fs::File::open(path).map_err(|e|e.to_string())?;
    if !file.metadata().map_err(|e|e.to_string())?.is_file(){return Err("pinned OCIO requires regular config file".into())}
    let mut bytes=Vec::new();file.take((LIMIT+1) as u64).read_to_end(&mut bytes).map_err(|e|e.to_string())?;
    if bytes.is_empty()||bytes.len()>LIMIT{return Err("pinned OCIO config size requires 1..4MiB".into())}
    let digest=crate::deps::sha256_hex(&bytes);
    Ok((bytes,digest))
}
#[cfg(any(feature="native-ocio",test))]
fn validate_pinned_canvas_codes(f:&crate::effects::Frame)->Result<(),String>{
    // The same RGBA16 sample quantization is used by still and master, but
    // RGB16/HEVC movie encoding discards alpha. Refuse any actual non-opaque
    // 16-bit coverage rather than silently returning mismatched deliveries.
    for(i,px)in f.d.chunks_exact(4).enumerate(){
        if i%65536==0{crate::guard::check()}
        if px[..3].iter().any(|v|*v< -1e-6||*v>1.+1e-6){return Err(format!("pinned OCIO view output outside declared nominal Rec709/sRGB 0..1 (pixel {i}); map/grade explicitly before delivery"))}
        if (px[3]*65535.+0.5) as u16!=u16::MAX{return Err(format!("pinned OCIO RGB-only view requires opaque 16-bit alpha (pixel {i}); composite over an explicit background first"))}
    }
    Ok(())
}
#[cfg(feature="native-ocio")]
fn apply_pinned(processor:&super::ocio_config::Processor,f:&mut crate::effects::Frame)->Result<(),String>{
    // Processor handles finite RGBA/alpha and transactionally applies RGB.
    processor.apply(f)?;validate_pinned_canvas_codes(f)
}
#[cfg(test)]
mod pinned_canvas_tests {
    use super::*;
    #[test]
    fn pinned_rgb16_never_discards_nonopaque_alpha(){
        let mut f=crate::effects::Frame{w:2,h:1,d:vec![0.25,0.5,0.75,1.,0.3,0.4,0.5,1.-1e-6]};
        assert!(validate_pinned_canvas_codes(&f).is_ok());
        f.d[7]=1.-1./65535.;
        assert!(validate_pinned_canvas_codes(&f).unwrap_err().contains("opaque 16-bit alpha (pixel 1)"));
        f.d[7]=0.5;
        assert!(validate_pinned_canvas_codes(&f).is_err());
        f.d[7]=1.;f.d[4]=1.001;
        assert!(validate_pinned_canvas_codes(&f).unwrap_err().contains("outside declared nominal"));
    }
}
#[cfg(feature="native-ocio")]
pub fn render_pinned_still(p:&Project,path:&str,time:f64)->Result<Value,String>{
    let duration=p.duration();
    if !path.to_ascii_lowercase().ends_with(".png")||!time.is_finite()||time<0.||!p.fps.is_finite()||p.fps<=0.||!duration.is_finite()||duration<=0.{return Err("pinned still requires .png and finite timeline frame time".into())}
    let sample=time*p.fps;let frame=sample.round();
    if !sample.is_finite()||(sample-frame).abs()>1e-7||frame>= (duration*p.fps).round(){return Err("pinned still time must select an exact delivered frame inside the timeline".into())}
    let time=frame/p.fps;
    let s=p.ocio_view_delivery.as_ref().filter(|s|s.is_pinned()).ok_or("set pinned OCIO view delivery first")?;
    let delivery=s.delivery(p)?;
    let processor=s.processor(p)?;
    crate::guard::check_project(p,crate::guard::limits())?;
    let mut cache=crate::render::Cache::new();crate::render::prepare_at(p,&mut cache,Some(time))?;
    let mut f=crate::render::render_frame(p,time,&cache)?;
    apply_pinned(&processor,&mut f)?;
    crate::render::staged_output::publish_completed(path,|dst|crate::colortools::write_rgba16_png(&f,dst))?;
    Ok(serde_json::json!({"path":path,"bits":16,"frame_index":frame as u64,"time":time,"selection":s,"delivery":super::encode_contract::high(&delivery,"ffv1_16")?,"configured_project_output_applied":false,"looks_bypassed":false,"note":"Rec709/sRGB declared encoded RGB samples; not calibrated display evidence. Ordinary output unchanged."}))
}
#[cfg(feature="native-ocio")]
pub fn export(p:&crate::model::Project,path:&str,format:&str,crf:u32)->Result<serde_json::Value,String>{
 super::display_finish::reject_unsupported(p,"native OCIO view delivery")?;let s=p.ocio_view_delivery.as_ref().ok_or("set explicit OCIO view delivery first")?;let d=s.delivery(p)?;let processor=s.processor(p)?;let mut excursions=0usize;
 let duration=if s.is_pinned(){
    if !matches!(format,"ffv1_16"|"hevc10")||!(if format=="ffv1_16"{path.to_ascii_lowercase().ends_with(".mkv")}else{path.to_ascii_lowercase().ends_with(".mp4")}){return Err("pinned OCIO view requires FFV1 RGB16 .mkv or HEVC10 .mp4".into())}
    if p.surround_mix.is_some(){return Err("pinned OCIO video currently supports the existing stereo master only; export surround separately, no silent fold-down".into())}
    // The allin high-bit encoder already owns the staged destination.
    // Do not nest another publish transaction around it.
    super::pipeline::export_high_with(p,path,format,crf,&d,|f,_|apply_pinned(&processor,f))?
 }else{super::pipeline::export_high_with(p,path,format,crf,&d,|f,_|{processor.apply(f)?;excursions+=f.d.chunks_exact(4).filter(|v|v[..3].iter().any(|v|*v<0.||*v>1.)).count();Ok(())})?};
 Ok(serde_json::json!({"path":path,"duration":duration,"selection":s,"delivery":super::encode_contract::high(&d,format)?,"ocio_version":super::ocio_config::version(),"configured_project_output_applied":false,"looks_bypassed":false,"out_of_range_pixels":excursions,"note":if s.is_pinned(){"Pinned config bytes and source reference white verified at start; strict nominal encoded output, immutable native processor, no implicit gamut/transfer/output transform. Caller declaration, not calibrated display evidence."}else{"Caller declares source gamut/white and actual view output encoding. Tags do not verify that declaration. Integer encoding clips0..1; no display/mastering certification. Stored view does not affect ordinary export. Existing project mastering metadata not inherited."}}))
}
