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
    /// Absent is the original schema18 Rec709/sRGB pinned path.
    #[serde(default,skip_serializing_if="Option::is_none")]
    pub pq_display_linear:Option<PqViewBinding>,
    /// Separate schema21 nominal BT.2100 reference HLG profile; never PQ.
    #[serde(default,skip_serializing_if="Option::is_none")]
    pub hlg_display_linear:Option<HlgViewBinding>,
}
/// Physical units of the explicitly declared Rec2020 display-linear result
/// of the pinned view, NOT inferred from a colorspace name or source white.
#[derive(Clone,Debug,Serialize,Deserialize,PartialEq)]
#[serde(deny_unknown_fields)]
pub struct PqViewBinding {
    pub output_space:String,
    pub display_linear_unit_nits:f64,
    pub target_peak_nits:f64,
}
impl PqViewBinding {
    fn validate(&self)->Result<(),String>{
        if !literal_name(&self.output_space){return Err("pinned PQ requires exact literal display-linear output space".into())}
        if !self.target_peak_nits.is_finite()||!(100. ..=10000.).contains(&self.target_peak_nits)||
           !self.display_linear_unit_nits.is_finite()||!(1. ..=self.target_peak_nits).contains(&self.display_linear_unit_nits){
            return Err("pinned PQ requires explicit display-linear unit 1..target peak nits and target peak100..10000 nits".into())
        }
        Ok(())
    }
}
/// Caller-declared physical Rec2020 display-linear view output, using a
/// nominal zero-black BT.2100 reference target (no surround/black-lift model).
#[derive(Clone,Debug,Serialize,Deserialize,PartialEq)]
#[serde(deny_unknown_fields)]
pub struct HlgViewBinding {
    pub output_space:String,
    pub display_linear_unit_nits:f64,
    pub target_peak_nits:f64,
}
impl HlgViewBinding {
    fn target(&self)->Result<super::hdr_validation::HlgTarget,String>{
        if !literal_name(&self.output_space){return Err("pinned HLG requires exact literal display-linear output space".into())}
        let target=super::hdr_validation::HlgTarget::new(self.target_peak_nits)?;
        if !self.display_linear_unit_nits.is_finite()||!(1. ..=self.target_peak_nits).contains(&self.display_linear_unit_nits){
            return Err("pinned HLG requires explicit display-linear unit1..target peak nits".into())
        }
        Ok(target)
    }
}
fn literal_name(name:&str)->bool{!name.is_empty()&&name.len()<=4096&&!name.contains('\0')&&!name.contains('$')&&!name.contains('%')}
#[derive(Clone,Debug,Serialize,Deserialize,PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Selection {pub config_path:String,pub source:String,pub display:String,pub view:String,pub input_gamut:usize,pub output_gamut:usize,pub output_transfer:usize,
    /// Absent retains the old explicit, unpinned 2.5.1 video route.
    #[serde(default,skip_serializing_if="Option::is_none")]
    pub pinned_reference_binding:Option<ReferenceBinding>,
}
impl Selection {
    pub fn is_pinned(&self)->bool{self.pinned_reference_binding.is_some()}
    pub fn pinned_pq(&self)->Option<&PqViewBinding>{self.pinned_reference_binding.as_ref()?.pq_display_linear.as_ref()}
    pub fn is_pinned_pq(&self)->bool{self.pinned_pq().is_some()}
    pub fn pinned_hlg(&self)->Option<&HlgViewBinding>{self.pinned_reference_binding.as_ref()?.hlg_display_linear.as_ref()}
    pub fn is_pinned_hlg(&self)->bool{self.pinned_hlg().is_some()}
    fn validate_binding_shape(&self)->Result<(),String>{
        let Some(b)=&self.pinned_reference_binding else{return Ok(())};
        if b.ocio_version!=PINNED_OCIO_VERSION||b.config_sha256.len()!=64||!b.config_sha256.bytes().all(|x|x.is_ascii_digit()||(b'a'..=b'f').contains(&x)){
            return Err("pinned OCIO requires exact 2.5.2 version and lowercase SHA256 digest".into())
        }
        if !b.reference_white_nits.is_finite()||!(1. ..=10000.).contains(&b.reference_white_nits)||self.input_gamut>7{
            return Err("pinned OCIO requires finite source reference white 1..10000 nits and valid source gamut".into())
        }
        if b.pq_display_linear.is_some()&&b.hlg_display_linear.is_some(){return Err("pinned OCIO HDR delivery must choose exactly one PQ or reference HLG binding".into())}
        if let Some(pq)=&b.pq_display_linear{
            pq.validate()?;
            if self.output_gamut!=1||self.output_transfer!=6{return Err("pinned PQ requires Rec2020 gamut1/ST2084 transfer6 signal".into())}
        }else if let Some(hlg)=&b.hlg_display_linear{
            hlg.target()?;
            if self.output_gamut!=1||self.output_transfer!=7{return Err("pinned reference HLG requires Rec2020 gamut1/HLG transfer7 signal".into())}
        }else if self.output_gamut!=0||self.output_transfer!=1{
            return Err("pinned SDR OCIO requires explicit Rec709 gamut0/sRGB transfer1 output".into())
        }
        if self.config_path.is_empty()||self.config_path.len()>4096||self.config_path.contains('\0')||self.config_path.contains("://")||self.config_path.starts_with('-')||!self.config_path.to_ascii_lowercase().ends_with(".ocio"){
            return Err("pinned OCIO requires local regular .ocio UTF8 config".into())
        }
        for name in [&self.source,&self.display,&self.view]{
            if !literal_name(name){return Err("pinned OCIO requires literal source/display/view names".into())}
        }
        Ok(())
    }
    #[cfg(feature="native-ocio")]
    pub fn pin(self,p:&Project,reference_white_nits:f64)->Result<Self,String>{self.pin_with(p,reference_white_nits,None,None)}
    #[cfg(feature="native-ocio")]
    pub fn pin_pq(self,p:&Project,reference_white_nits:f64,pq:PqViewBinding)->Result<Self,String>{self.pin_with(p,reference_white_nits,Some(pq),None)}
    #[cfg(feature="native-ocio")]
    pub fn pin_hlg(self,p:&Project,reference_white_nits:f64,hlg:HlgViewBinding)->Result<Self,String>{self.pin_with(p,reference_white_nits,None,Some(hlg))}
    #[cfg(feature="native-ocio")]
    fn pin_with(mut self,p:&Project,reference_white_nits:f64,pq_display_linear:Option<PqViewBinding>,hlg_display_linear:Option<HlgViewBinding>)->Result<Self,String>{
        if self.is_pinned(){return Err("pin is generated from current config bytes; do not supply a saved binding".into())}
        // Shape and current project declarations before any file access.
        self.pinned_reference_binding=Some(ReferenceBinding{config_sha256:"0".repeat(64),reference_white_nits,ocio_version:PINNED_OCIO_VERSION.into(),pq_display_linear,hlg_display_linear});
        self.delivery(p)?;
        if super::ocio_config::version()!=PINNED_OCIO_VERSION{return Err("pinned view requires exact patched OCIO 2.5.2".into())}
        let(bytes,digest)=read_config(p,&self.config_path)?;
        let text=std::str::from_utf8(&bytes).map_err(|_|"pinned OCIO config must be UTF8")?;
        self.pinned_processor_from_text(text)?;
        self.pinned_reference_binding.as_mut().unwrap().config_sha256=digest;
        Ok(self)
    }
    #[cfg(feature="native-ocio")]
    fn pinned_processor_from_text(&self,text:&str)->Result<super::ocio_config::Processor,String>{
        let config=super::ocio_config::Config::from_pinned_text(text)?;
        if let Some(pq)=self.pinned_pq(){config.pinned_linear_display_processor(&self.source,&self.display,&self.view,&pq.output_space)}
        else if let Some(hlg)=self.pinned_hlg(){
            // The same structural validator has the historical PQ diagnostic
            // prefix. Keep that unchanged on the existing PQ19 path.
            config.pinned_linear_display_processor(&self.source,&self.display,&self.view,&hlg.output_space)
                .map_err(|e|e.replace("pinned PQ","pinned HLG"))
        }else{config.display_processor(&self.source,&self.display,&self.view)}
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
 if self.is_pinned(){d.tone_map=false;d.gamut_compress=false;}
 // Encoder-only settings describe the actual post-view display-linear signal,
 // not the pre-view editable scene/source encoding, which remains untouched.
 if let Some(pq)=self.pinned_pq(){d.working_gamut=1;d.input_gamut=1;d.input_transfer=0;d.reference_white=pq.display_linear_unit_nits;}
 if let Some(hlg)=self.pinned_hlg(){
    d.working_gamut=1;d.input_gamut=1;d.input_transfer=0;d.reference_white=hlg.display_linear_unit_nits;
    d.hlg_reference_peak_nits=Some(hlg.target_peak_nits);d.hlg_input_reference_peak_nits=None;
 }
 d.validate()?;super::encode_contract::high(&d,"hevc10")?;Ok(d)
 }
 #[cfg(feature="native-ocio")]
 pub fn processor(&self,p:&Project)->Result<super::ocio_config::Processor,String>{
    self.delivery(p)?;
    if let Some(binding)=&self.pinned_reference_binding{
        if super::ocio_config::version()!=PINNED_OCIO_VERSION{return Err("pinned view requires exact patched OCIO 2.5.2".into())}
        let(bytes,digest)=read_config(p,&self.config_path)?;
        if digest!=binding.config_sha256{return Err("pinned OCIO config bytes changed; rebind explicitly after reviewing the config".into())}
        let text=std::str::from_utf8(&bytes).map_err(|_|"pinned OCIO config must be UTF8")?;
        return self.pinned_processor_from_text(text);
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
/// Explicit post-view display-linear PQ parameters need a schema19 reader;
/// schema18 engines reject this new persisted field rather than misrender it.
pub fn project_uses_pinned_ocio_pq(p:&Project)->bool{
    fn literal(v:&Value)->bool{match v{
        Value::Object(o)=>o.get("pq_display_linear").is_some_and(|v|!v.is_null())||o.values().any(literal),
        Value::Array(a)=>a.iter().any(literal),Value::String(s)=>s=="set_pinned_ocio_pq_view_delivery",_=>false
    }}
    p.ocio_view_delivery.as_ref().is_some_and(Selection::is_pinned_pq)||
        p.templates.iter().any(|t|t.ops.iter().any(literal)||t.params.iter().filter_map(|p|p.default.as_ref()).any(literal))||
        p.hooks.values().flatten().any(|h|literal(&h.args))
}
/// Nominal pinned reference HLG is its own reader feature, schema21.
/// Integrate only after the published schema20 tempo support (no reader gap).
pub fn project_uses_pinned_ocio_hlg(p:&Project)->bool{
    fn literal(v:&Value)->bool{match v{
        Value::Object(o)=>o.get("hlg_display_linear").is_some_and(|v|!v.is_null())||o.values().any(literal),
        Value::Array(a)=>a.iter().any(literal),Value::String(s)=>s=="set_pinned_ocio_hlg_view_delivery",_=>false
    }}
    p.ocio_view_delivery.as_ref().is_some_and(Selection::is_pinned_hlg)||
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
fn validate_pinned_canvas_codes(f:&crate::effects::Frame, signal:&str)->Result<(),String>{
    // The same RGBA16 sample quantization is used by still and master, but
    // RGB16/HEVC movie encoding discards alpha. Refuse any actual non-opaque
    // 16-bit coverage rather than silently returning mismatched deliveries.
    for(i,px)in f.d.chunks_exact(4).enumerate(){
        if i%65536==0{crate::guard::check()}
        if px[..3].iter().any(|v|*v< -1e-6||*v>1.+1e-6){return Err(format!("pinned OCIO view output outside declared nominal {signal} 0..1 (pixel {i}); map/grade explicitly before delivery"))}
        if (px[3]*65535.+0.5) as u16!=u16::MAX{return Err(format!("pinned OCIO RGB-only view requires opaque 16-bit alpha (pixel {i}); composite over an explicit background first"))}
    }
    Ok(())
}
#[cfg(any(feature="native-ocio",test))]
fn encode_pinned_pq(pq:&PqViewBinding,f:&mut crate::effects::Frame)->Result<(),String>{
    pq.validate()?;super::frame::validate(f)?;
    // View result represents display light in declared Rec2020 primaries.
    // Reject any physical excursion before writing; tolerate only f32
    // roundoff at the nominal endpoints, then encode absolute ST2084 once.
    const EPS:f64=1e-7;
    let max=pq.target_peak_nits/pq.display_linear_unit_nits;
    for(i,p)in f.d.chunks_exact(4).enumerate(){
        if i%65536==0{crate::guard::check()}
        if p[..3].iter().any(|v|{let n=*v as f64/max;n< -EPS||n>1.+EPS}){return Err(format!("pinned PQ view display-linear RGB outside declared peak0..{} nits (pixel {i}); map explicitly",pq.target_peak_nits))}
        if (p[3]*65535.+0.5) as u16!=u16::MAX{return Err(format!("pinned OCIO RGB-only view requires opaque 16-bit alpha (pixel {i}); composite over an explicit background first"))}
    }
    for(i,p)in f.d.chunks_exact_mut(4).enumerate(){
        if i%65536==0{crate::guard::check()}
        // Clamp only the accepted arithmetic epsilon. Source/reference white
        // has already been used by the view; its value is not reused here.
        for v in &mut p[..3]{*v=super::managed::encode(6,(*v as f64).clamp(0.,max),pq.display_linear_unit_nits) as f32;}
    }
    Ok(())
}
#[cfg(any(feature="native-ocio",test))]
fn encode_pinned_hlg(hlg:&HlgViewBinding,f:&mut crate::effects::Frame)->Result<(),String>{
    let target=hlg.target()?;super::frame::validate(f)?;
    // RGB-only output cannot discard coverage. Check before any transform.
    for(i,p)in f.d.chunks_exact(4).enumerate(){
        if i%65536==0{crate::guard::check()}
        if (p[3]*65535.+0.5) as u16!=u16::MAX{return Err(format!("pinned OCIO RGB-only view requires opaque 16-bit alpha (pixel {i}); composite over an explicit background first"))}
    }
    // Existing strict nominal BT.2100 inverse reference OOTF and OETF.
    // The pinned view has already supplied declared Rec2020 display light;
    // gamut1 is identity and the view's unit replaces the source white.
    // HlgTarget checks physical peak AND saturated inverse scene capacity
    // for the whole frame before any writes. Do not apply another OOTF.
    target.encode_display_frame(f,1,hlg.display_linear_unit_nits)
}
#[cfg(feature="native-ocio")]
fn apply_pinned(selection:&Selection,processor:&super::ocio_config::Processor,f:&mut crate::effects::Frame)->Result<(),String>{
    // Processor handles finite RGBA/alpha and transactionally applies RGB.
    processor.apply(f)?;
    if let Some(pq)=selection.pinned_pq(){encode_pinned_pq(pq,f)?;}
    else if let Some(hlg)=selection.pinned_hlg(){encode_pinned_hlg(hlg,f)?;}
    validate_pinned_canvas_codes(f,if selection.is_pinned_pq(){"Rec2020/PQ"}else if selection.is_pinned_hlg(){"Rec2020/HLG"}else{"Rec709/sRGB"})
}
#[cfg(test)]
mod pinned_canvas_tests {
    use super::*;
    // Independent ITU-R BT.2100-3 Table 5, Notes 5f/5i; use display
    // luminance coupling, not a per-channel power or scene OETF alone.
    fn hlg_oracle(nits:[f64;3],peak:f64)->[f64;3]{
        let gamma=1.2+0.42*(peak/1000.).log10();let d=nits.map(|v|v/peak);
        let y=d[0]*0.2627+d[1]*0.6780+d[2]*0.0593;
        let a:f64=0.17883277;let b=1.-4.*a;let c=0.5-a*(4.*a).ln();
        if y==0.{return [0.;3]}
        d.map(|v|{let e=v*y.powf((1.-gamma)/gamma);if e<=1./12.{(3.*e).sqrt()}else{a*(12.*e-b).ln()+c}})
    }
    #[test]
    fn pinned_hlg_units_multipeak_luma_and_atomic_saturation_refusal(){
        for peak in [400.,600.,1000.,2000.]{
            let hlg=HlgViewBinding{output_space:"DisplayLinearRec2020".into(),display_linear_unit_nits:300.,target_peak_nits:peak};
            let mut f=crate::effects::Frame{w:4,h:1,d:Vec::new()};
            for nits in [[0.;3],[203.;3],[peak*0.36,peak*0.26,peak*0.14],[peak;3]]{
                f.d.extend(nits.map(|v|(v/300.) as f32));f.d.push(1.);
            }
            let original=f.d.clone();encode_pinned_hlg(&hlg,&mut f).unwrap();
            for (before,after) in original.chunks_exact(4).zip(f.d.chunks_exact(4)){
                let want=hlg_oracle([before[0] as f64*300.,before[1] as f64*300.,before[2] as f64*300.],peak);
                for j in 0..3{assert!((after[j] as f64-want[j]).abs()<2e-7,"{peak}: {} vs {}",after[j],want[j]);}assert_eq!(after[3],1.);
            }
        }
        let hlg=HlgViewBinding{output_space:"DisplayLinearRec2020".into(),display_linear_unit_nits:400.,target_peak_nits:1000.};
        // All components are <= peak but inverse scene red >1 (luma coupling).
        let mut f=crate::effects::Frame{w:2,h:1,d:vec![0.25,0.25,0.25,1.,2.5,0.41666667,0.20833333,1.]};
        let original=f.d.clone();assert!(encode_pinned_hlg(&hlg,&mut f).unwrap_err().contains("inverse OOTF exceeds nominal scene"));assert_eq!(f.d,original);
        f.d[4]=2.51;let original=f.d.clone();assert!(encode_pinned_hlg(&hlg,&mut f).unwrap_err().contains("within target peak"));assert_eq!(f.d,original);
        f.d[4]=0.1;f.d[7]=0.5;let original=f.d.clone();assert!(encode_pinned_hlg(&hlg,&mut f).unwrap_err().contains("opaque 16-bit alpha"));assert_eq!(f.d,original);
    }
    #[test]
    fn pinned_pq_units_peak_and_preflight_are_absolute(){
        let pq=PqViewBinding{output_space:"DisplayLinearRec2020".into(),display_linear_unit_nits:400.,target_peak_nits:1000.};
        let mut f=crate::effects::Frame{w:2,h:1,d:vec![0.25,0.5075,2.5,1.,0.,0.5,1.5,1.]};
        let before=f.d.clone();encode_pinned_pq(&pq,&mut f).unwrap();
        for(i,(&v,&out))in before.iter().zip(&f.d).enumerate(){
            if i%4==3{assert_eq!(v.to_bits(),out.to_bits());continue}
            let l=(v as f64*400./10000.).powf(2610./16384.);
            let want=((3424./4096.+2413./128.*l)/(1.+2392./128.*l)).powf(2523./32.);
            assert!((out as f64-want).abs()<1e-7,"absolute PQ {v}: {out} vs {want}");
        }
        let mut bad=crate::effects::Frame{w:2,h:1,d:before};bad.d[4]=2.51;
        let unchanged=bad.d.clone();assert!(encode_pinned_pq(&pq,&mut bad).unwrap_err().contains("outside declared peak"));assert_eq!(bad.d,unchanged);
        bad.d[4]=-0.001;let unchanged=bad.d.clone();assert!(encode_pinned_pq(&pq,&mut bad).is_err());assert_eq!(bad.d,unchanged);
        bad.d[4]=0.;bad.d[7]=0.5;let unchanged=bad.d.clone();assert!(encode_pinned_pq(&pq,&mut bad).unwrap_err().contains("opaque 16-bit alpha"));assert_eq!(bad.d,unchanged);
    }
    #[test]
    fn pinned_rgb16_never_discards_nonopaque_alpha(){
        let mut f=crate::effects::Frame{w:2,h:1,d:vec![0.25,0.5,0.75,1.,0.3,0.4,0.5,1.-1e-6]};
        assert!(validate_pinned_canvas_codes(&f,"Rec709/sRGB").is_ok());
        f.d[7]=1.-1./65535.;
        assert!(validate_pinned_canvas_codes(&f,"Rec709/sRGB").unwrap_err().contains("opaque 16-bit alpha (pixel 1)"));
        f.d[7]=0.5;
        assert!(validate_pinned_canvas_codes(&f,"Rec709/sRGB").is_err());
        f.d[7]=1.;f.d[4]=1.001;
        assert!(validate_pinned_canvas_codes(&f,"Rec709/sRGB").unwrap_err().contains("outside declared nominal"));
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
    apply_pinned(s,&processor,&mut f)?;
    crate::render::staged_output::publish_completed(path,|dst|crate::colortools::write_rgba16_png(&f,dst))?;
    Ok(serde_json::json!({"path":path,"bits":16,"frame_index":frame as u64,"time":time,"selection":s,"delivery":super::encode_contract::high(&delivery,"ffv1_16")?,"configured_project_output_applied":false,"looks_bypassed":false,"note":if s.is_pinned_pq(){"Rec2020/PQ encoded RGB16 signal samples; PNG is not an HDR playback or mastering metadata container. Caller-declared physical view units; ordinary output unchanged."}else if s.is_pinned_hlg(){"Rec2020 reference HLG encoded RGB16 signal samples; declared zero-black target and view units, PNG is not an HDR playback container. Ordinary output unchanged."}else{"Rec709/sRGB declared encoded RGB samples; not calibrated display evidence. Ordinary output unchanged."}}))
}
#[cfg(feature="native-ocio")]
pub fn export(p:&crate::model::Project,path:&str,format:&str,crf:u32)->Result<serde_json::Value,String>{
 super::display_finish::reject_unsupported(p,"native OCIO view delivery")?;let s=p.ocio_view_delivery.as_ref().ok_or("set explicit OCIO view delivery first")?;let d=s.delivery(p)?;let processor=s.processor(p)?;let mut excursions=0usize;
 let duration=if s.is_pinned(){
    if !matches!(format,"ffv1_16"|"hevc10")||!(if format=="ffv1_16"{path.to_ascii_lowercase().ends_with(".mkv")}else{path.to_ascii_lowercase().ends_with(".mp4")}){return Err("pinned OCIO view requires FFV1 RGB16 .mkv or HEVC10 .mp4".into())}
    if p.surround_mix.is_some(){return Err("pinned OCIO video currently supports the existing stereo master only; export surround separately, no silent fold-down".into())}
    // The allin high-bit encoder already owns the staged destination.
    // Do not nest another publish transaction around it.
    super::pipeline::export_high_with(p,path,format,crf,&d,|f,_|apply_pinned(s,&processor,f))?
 }else{super::pipeline::export_high_with(p,path,format,crf,&d,|f,_|{processor.apply(f)?;excursions+=f.d.chunks_exact(4).filter(|v|v[..3].iter().any(|v|*v<0.||*v>1.)).count();Ok(())})?};
 Ok(serde_json::json!({"path":path,"duration":duration,"selection":s,"delivery":super::encode_contract::high(&d,format)?,"ocio_version":super::ocio_config::version(),"configured_project_output_applied":false,"looks_bypassed":false,"out_of_range_pixels":excursions,"note":if s.is_pinned_pq(){"Pinned scene-to-display-linear Rec2020 view, caller-declared physical output units/peak; strict peak preflight and exactly one native ST2084 encode. No ordinary output transform, inherited mastering metadata, HLG, or display certification."}else if s.is_pinned_hlg(){"Pinned Rec2020 display-linear view; caller-declared physical units and zero-black reference target, strict nominal inverse BT.2100 OOTF then OETF once. No ordinary output transform, inherited mastering metadata, extended range or calibrated display claim."}else if s.is_pinned(){"Pinned config bytes and source reference white verified at start; strict nominal encoded output, immutable native processor, no implicit gamut/transfer/output transform. Caller declaration, not calibrated display evidence."}else{"Caller declares source gamut/white and actual view output encoding. Tags do not verify that declaration. Integer encoding clips0..1; no display/mastering certification. Stored view does not affect ordinary export. Existing project mastering metadata not inherited."}}))
}

/// The caller explicitly declares actual mastering-display and content
/// metadata for this one pinned PQ HEVC export. No persistent settings or
/// ordinary export behavior change; validate the real staged mux before
/// publishing, not merely the x265 command-line arguments.
#[cfg(feature="native-ocio")]
pub fn export_pinned_pq_hdr10(p:&Project,path:&str,crf:u32,mastering:&super::metadata::Mastering)->Result<Value,String>{
    super::display_finish::reject_unsupported(p,"pinned PQ HDR10 metadata export")?;
    let selection=p.ocio_view_delivery.as_ref().ok_or("bind pinned PQ view before explicit HDR10 export")?;
    let pq=selection.pinned_pq().ok_or("explicit HDR10 metadata requires pinned PQ delivery (not SDR, HLG or legacy view)")?;
    if !path.to_ascii_lowercase().ends_with(".mp4")||crf>51{return Err("explicit HDR10 metadata export requires HEVC10 .mp4 and integer crf0..51".into())}
    if p.surround_mix.is_some(){return Err("pinned PQ HDR10 currently supports stereo master only; export surround separately".into())}
    let expected=super::metadata::SignaledMastering::for_pinned_pq(mastering,pq.target_peak_nits)?;
    let mut delivery=selection.delivery(p)?;
    delivery.mastering=Some(mastering.clone());delivery.validate()?;
    let processor=selection.processor(p)?;
    let (duration,verified)=super::pipeline::export_high_with_postverify(p,path,"hevc10",crf,&delivery,
        |f,_|apply_pinned(selection,&processor,f),|stage|expected.verify_staged(stage,p.width,p.height))?;
    Ok(serde_json::json!({"path":path,"duration":duration,"selection":selection,"delivery":super::encode_contract::high(&delivery,"hevc10")?,
        "mastering_declaration":mastering,"verified_signaling":verified,"mastering_metadata_inherited":false,
        "configured_project_output_applied":false,"ordinary_export_unchanged":true,"ocio_version":super::ocio_config::version(),
        "note":"Caller-declared static mastering display and content metadata verified in staged HEVC output; no measured content values, calibration, whole-stream conformance or HDR10 certification."}))
}
