//! Opt-in project color pipeline. Legacy absent/default is unchanged.
use serde::{Serialize,Deserialize};
use crate::{effects::Frame,model::{Project,Clip}};
#[derive(Clone,Debug,Serialize,Deserialize,PartialEq)]
#[serde(default)]pub struct Pipeline {
    pub linear_resample:bool,pub mastering:Option<super::metadata::Mastering>,pub enabled:bool,pub working_gamut:usize,pub input_gamut:usize,pub input_transfer:usize,
    pub output_gamut:usize,pub output_transfer:usize,pub reference_white:f64,pub tone_map:bool,pub gamut_compress:bool,
    /// Opt-in: already graded working-linear master represents display light
    /// relative to reference_white. Absent keeps scene HLG unchanged.
    #[serde(skip_serializing_if="Option::is_none")]
    pub hlg_reference_peak_nits:Option<f64>,
    /// Explicit HLG Rec2020 source reference-display peak. Nominal scene
    /// decoding plus reference OOTF becomes display light; None keeps old
    /// transfer-7 scene-relative source handling.
    #[serde(skip_serializing_if="Option::is_none")]
    pub hlg_input_reference_peak_nits:Option<f64>,
}
impl Default for Pipeline{fn default()->Self{Self{linear_resample:false,mastering:None,enabled:false,working_gamut:3,input_gamut:0,input_transfer:1,output_gamut:0,output_transfer:1,reference_white:100.,tone_map:false,gamut_compress:false,hlg_reference_peak_nits:None,hlg_input_reference_peak_nits:None}}}
impl Pipeline{pub fn validate(&self)->Result<(),String>{if self.working_gamut>7||self.input_gamut>7||self.output_gamut>7||self.input_transfer>8||self.output_transfer>8||!self.reference_white.is_finite()||!(1. ..=10000.).contains(&self.reference_white){return Err("invalid project color pipeline".into())}if let Some(peak)=self.hlg_reference_peak_nits{super::hdr_validation::HlgTarget::new(peak)?;if !self.enabled||self.output_gamut!=1||self.output_transfer!=7{return Err("HLG reference display delivery requires enabled Rec2020 HLG output (gamut 1, transfer 7)".into())}if self.reference_white>peak||self.tone_map||self.gamut_compress{return Err("HLG reference delivery requires reference_white <= target peak, tone_map=false and gamut_compress=false; perform creative mapping before delivery".into())}self.check_reference_input(self.input_gamut,self.input_transfer)?;}
    if let Some(peak)=self.hlg_input_reference_peak_nits{super::hdr_validation::HlgTarget::new(peak)?;
        if !self.enabled||self.output_gamut!=1||!(self.output_transfer==6||(self.output_transfer==7&&self.hlg_reference_peak_nits.is_some())){return Err("HLG reference input requires enabled Rec2020 PQ or explicit reference-display HLG output; no implicit scene/SDR output mapping".into())}
        if self.reference_white>peak||self.tone_map||self.gamut_compress||!self.linear_resample{return Err("HLG reference input requires linear_resample=true, reference_white <= source peak, tone_map=false and gamut_compress=false; resample display-linear light, not encoded HLG".into())}
        self.check_reference_input(self.input_gamut,self.input_transfer)?;
    }if let Some(m)=&self.mastering{m.validate()?;if !self.enabled||self.output_gamut!=1||self.output_transfer!=6{return Err("static mastering metadata requires enabled Rec2020 PQ output".into())}}Ok(())}}
impl Pipeline {
    pub fn is_reference_display_master(&self)->bool{self.hlg_reference_peak_nits.is_some()||self.hlg_input_reference_peak_nits.is_some()}
    pub(crate) fn check_reference_input(&self,gamut:usize,transfer:usize)->Result<(),String>{
        if self.is_reference_display_master() {
            if transfer==7 && gamut==1 && self.hlg_input_reference_peak_nits.is_some(){return Ok(())}
            if ![0,1,2,6].contains(&transfer) {
                return Err("HLG reference display delivery accepts declared display-linear (0), sRGB (1), display gamma2.4 (2), PQ (6), or Rec2020 HLG (7) with explicit source reference peak; scene/log/undeclared HLG OETF input requires a display rendering transform".into());
            }
        }
        Ok(())
    }
    fn check_reference_decoder(&self,p:&Project)->Result<(),String>{
        if self.is_reference_display_master()&&p.hdr_tonemap{return Err("HLG reference display delivery requires hdr_tonemap=false (legacy decoder tone mapping would change declared light)".into())}
        if self.hlg_input_reference_peak_nits.is_some()&&(p.color_tag_sanity||p.frame_blend_conform){return Err("HLG reference input requires color_tag_sanity=false and frame_blend_conform=false; do not retag or blend encoded source light".into())}
        Ok(())
    }
    /// Header sanity for explicitly declared HLG reference inputs, not
    /// automatic input selection. PNG RGB16 and native float32 RGB(A) TIFF
    /// carry caller-declared HLG code values. Video must declare matching
    /// primaries/transfer/matrix/range and supported >=10-bit RGB or YUV.
    pub(crate) fn validate_hlg_reference_media(&self,p:&Project,c:&Clip,path:&str)->Result<(),String>{
        if self.hlg_input_reference_peak_nits.is_none(){return Ok(())}
        self.check_reference_decoder(p)?;
        let t=c.props.get("input_transfer").map(|v|v.base).unwrap_or(self.input_transfer as f64);
        if t!=7.{return Ok(())}
        let g=c.props.get("input_gamut").map(|v|v.base).unwrap_or(self.input_gamut as f64);
        if g!=1.{return Err("HLG reference source must declare Rec2020 gamut1".into())}
        let lower=path.to_ascii_lowercase();
        if lower.ends_with(".tif")||lower.ends_with(".tiff"){
            let info=super::interchange::tiff_info(path)?;
            let floats=info["sample_format"].as_array().is_some_and(|v|!v.is_empty()&&v.iter().all(|n|n.as_u64()==Some(3)));
            if !floats||!["RGB(32)","RGBA(32)"].contains(&info["color_type"].as_str().unwrap_or("")){return Err("HLG reference TIFF source requires explicit RGB/RGBA float32 encoded samples".into())}
            return Ok(())
        }
        if crate::render::is_still_path(path)&&!lower.ends_with(".png"){return Err("HLG reference still source supports declared RGB16 PNG or RGB/RGBA float32 TIFF only; working-linear assets are not HLG codes".into())}
        let info=super::delivery::inspect(path)?;
        let s=info["streams"].as_array().and_then(|a|a.iter().find(|s|s["codec_type"]=="video")).ok_or("HLG reference source requires video/RGB image")?;
        let pix=s["pix_fmt"].as_str().unwrap_or("");
        if lower.ends_with(".png"){
            if !["rgb48le","rgb48be","rgba64le","rgba64be"].contains(&pix){return Err("HLG reference PNG source requires RGB/RGBA16 encoded samples".into())}
            return Ok(())
        }
        let yuv=["yuv420p","yuv422p","yuv444p","yuva420p","yuva422p","yuva444p"].iter().any(|prefix|pix.strip_prefix(*prefix).is_some_and(|tail|["10le","10be","12le","12be","16le","16be"].contains(&tail)));
        let rgb=["gbrp","gbrap"].iter().any(|prefix|pix.strip_prefix(*prefix).is_some_and(|tail|["10le","10be","12le","12be","16le","16be"].contains(&tail)))||["rgb48le","rgb48be","rgba64le","rgba64be"].contains(&pix);
        let tags=s["color_primaries"]=="bt2020"&&s["color_transfer"]=="arib-std-b67";
        let signal=(yuv&&s["color_space"]=="bt2020nc"&&(s["color_range"]=="tv"||s["color_range"]=="pc"))||(rgb&&(s["color_space"]=="gbr"||s["color_space"]=="rgb")&&s["color_range"]=="pc");
        if !tags||!signal{return Err("HLG reference video source requires matching Rec2020/HLG tags, >=10-bit supported RGB full-range or BT2020nc YUV with explicit range; no automatic retag/matrix inference".into())}
        Ok(())
    }
    pub fn working_domain(&self)->&'static str {
        if !self.enabled{"legacy_display_referred"}else if self.is_reference_display_master(){"working_linear_for_declared_display_master"}else{"working_scene_linear"}
    }
}
/// Conditional schema3 compatibility: old readers ignore the new source
/// reference display declaration and would incorrectly interpret HLG light.
pub fn project_uses_hlg_reference_input(p:&Project)->bool{
    fn literal(v:&serde_json::Value)->bool{
        match v {
            serde_json::Value::Object(o)=>o.get("hlg_input_reference_peak_nits").is_some_and(|v|!v.is_null())||o.values().any(literal),
            serde_json::Value::Array(a)=>a.iter().any(literal),
            _=>false,
        }
    }
    p.color_pipeline.hlg_input_reference_peak_nits.is_some()||
        p.templates.iter().any(|t|t.ops.iter().any(literal)||t.params.iter().filter_map(|p|p.default.as_ref()).any(literal))||p.hooks.values().flatten().any(|h|literal(&h.args))
}
pub fn validate_hlg_reference_input_project(p:&Project)->Result<(),String>{
    if p.color_pipeline.hlg_input_reference_peak_nits.is_some(){validate_reference_declarations(p,&p.color_pipeline)?}
    Ok(())
}
/// Paths that cannot preserve the explicit reference HDR signal must not
/// silently quantize, tag as SDR, or apply another display transform.
pub(crate) fn reject_reference_route(p:&Project,route:&str)->Result<(),String>{
    if p.color_pipeline.is_reference_display_master(){
        return Err(format!("{route} does not support explicit HLG reference display delivery; use export_high_bit or render_high_bit_still, or clear the HLG reference targets"));
    }
    Ok(())
}
/// Static project declaration validation (no source file reads; safe on load).
fn validate_reference_declarations(p:&Project,q:&Pipeline)->Result<(),String>{
    q.validate()?;
    if !q.is_reference_display_master(){return Ok(())}
    q.check_reference_decoder(p)?;
    if p.display_finish.is_some(){return Err("SDR display finish must be cleared before HLG reference display delivery".into())}
    for c in crate::render::flat_clips(&p.tracks,0.){
        let crate::model::Source::Media{asset}=&c.source else{continue};
        static_input(&c)?;
        let t=c.props.get("input_transfer").map(|v|v.base).unwrap_or(q.input_transfer as f64);
        let g=c.props.get("input_gamut").map(|v|v.base).unwrap_or(q.input_gamut as f64);
        if !t.is_finite()||t.fract()!=0.||!(0. ..=8.).contains(&t)||!g.is_finite()||g.fract()!=0.||!(0. ..=7.).contains(&g){return Err(format!("invalid input color for {}",c.id))}
        q.check_reference_input(g as usize,t as usize).map_err(|e|format!("{}: {e}",c.id))?;
        if t==7.&&q.hlg_input_reference_peak_nits.is_some()&&p.assets.get(asset).is_some_and(|a|a.path.to_ascii_lowercase().ends_with(".kimopx")){return Err("HLG reference input cannot reinterpret an already working-linear Kimo pixel asset as HLG code".into())}
    }
    Ok(())
}
/// Verify source declarations and unique explicitly declared HLG source
/// headers before high-bit delivery opens a destination encoder.
pub(crate) fn validate_reference_delivery(p:&Project,q:&Pipeline)->Result<(),String>{
    validate_reference_declarations(p,q)?;
    if q.hlg_input_reference_peak_nits.is_none(){return Ok(())}
    let mut checked=std::collections::BTreeSet::new();
    for c in crate::render::flat_clips(&p.tracks,0.){
        let crate::model::Source::Media{asset}=&c.source else{continue};
        let t=c.props.get("input_transfer").map(|v|v.base).unwrap_or(q.input_transfer as f64);
        if t!=7.{continue}
        if let Some(a)=p.assets.get(asset){if a.width>0{let path=p.resolve(&a.path);if checked.insert(path.clone()){q.validate_hlg_reference_media(p,&c,&path)?;}}}
    }
    Ok(())
}
fn transform(f:&mut Frame,from:usize,to:usize,a:usize,b:usize,white:f64,tone:bool,compress:bool)->Result<(),String>{
    let mut params=crate::effects::Params::new();for(k,v)in[("from_gamut",from as f64),("to_gamut",to as f64),("from_transfer",a as f64),("to_transfer",b as f64),("reference_white",white),("tone_map",if tone{1.}else{0.}),("gamut_compress",if compress{1.}else{0.})]{params.insert(k.into(),crate::keyframe::Prop::new(v));}super::managed::apply(&params,f,0.)
}
fn static_input(c:&Clip)->Result<(),String>{for k in ["input_gamut","input_transfer"]{if let Some(v)=c.props.get(k){if !v.keys.is_empty()||!v.expr.is_empty(){return Err("input color encoding is static; remove input_gamut/input_transfer animation".into())}}}Ok(())}
/// Native synthetic radiance is already linear Rec709; adapt primaries only.
pub(crate) fn synthetic_linear_input(p:&Project,f:&mut Frame)->Result<(),String>{
    let q=&p.color_pipeline;
    if !q.enabled{return Err("native radiance requires managed working-linear color".into())}
    q.validate()?;q.check_reference_input(0,0)?;q.check_reference_decoder(p)?;
    transform(f,0,q.working_gamut,0,0,q.reference_white,false,false)
}
pub fn input(p:&Project,c:&Clip,f:&mut Frame)->Result<(),String>{let q=&p.color_pipeline;if !q.enabled{return Ok(())}q.validate()?;
    let is_media=matches!(c.source,crate::model::Source::Media{..});let (g,t)=if is_media {static_input(c)?;let g=c.props.get("input_gamut").map(|v|v.base).unwrap_or(q.input_gamut as f64);let t=c.props.get("input_transfer").map(|v|v.base).unwrap_or(q.input_transfer as f64);if g.fract()!=0.||t.fract()!=0.||!(0. ..=7.).contains(&g)||!(0. ..=8.).contains(&t){return Err("invalid clip input color".into())}(g as usize,t as usize)}else{(0,1)};
    q.check_reference_input(g,t)?;q.check_reference_decoder(p)?;
    if is_media&&t==7{if let Some(peak)=q.hlg_input_reference_peak_nits{return super::hdr_validation::HlgTarget::new(peak)?.decode_signal_frame(f,q.working_gamut,q.reference_white);}}
    transform(f,g,q.working_gamut,t,0,q.reference_white,false,false)
}
pub fn output(p:&Project,f:&mut Frame)->Result<(),String>{super::display_finish::reject_unsupported(p,"this legacy display path")?;output_unfinished(p,f)}
pub(crate) fn output_unfinished(p:&Project,f:&mut Frame)->Result<(),String>{let q=&p.color_pipeline;if !q.enabled{return Ok(())}q.validate()?;
    if let Some(peak)=q.hlg_reference_peak_nits {
        q.check_reference_decoder(p)?;
        return super::hdr_validation::HlgTarget::new(peak)?.encode_display_frame(f,q.working_gamut,q.reference_white);
    }
    if q.hlg_input_reference_peak_nits.is_some(){q.check_reference_decoder(p)?;return super::hdr_validation::encode_reference_pq_frame(f,q.working_gamut,q.reference_white);}
    transform(f,q.working_gamut,q.output_gamut,0,q.output_transfer,q.reference_white,q.tone_map,q.gamut_compress)}
pub fn rgba16(f:&Frame)->Result<Vec<u8>,String>{super::frame::validate(f)?;if f.w==0||f.h==0||f.w.checked_mul(f.h).and_then(|v|v.checked_mul(4))!=Some(f.d.len()){return Err("invalid RGBA16 frame shape".into())}crate::guard::reserve(f.d.len().checked_mul(2).ok_or("RGBA16 size overflow")?);let mut b=Vec::with_capacity(f.d.len()*2);for(i,v) in f.d.iter().enumerate(){if i%262144==0{crate::guard::check()}if !v.is_finite(){return Err("nonfinite output".into())}b.extend_from_slice(&((v.clamp(0.,1.)*65535.+0.5) as u16).to_le_bytes())}Ok(b)}

/// High-bit streaming export. PQ: Rec2020/PQ 10-bit HEVC tagged HDR10-compatible,
/// but no dynamic metadata and no implied HDR mastering certification.
pub fn export_high(p:&Project,path:&str,format:&str,crf:u32)->Result<f64,String>{
    let finish=super::display_finish::Prepared::for_project(p)?;
    if p.color_pipeline.is_reference_display_master(){
        validate_reference_delivery(p,&p.color_pipeline)?;
        super::encode_contract::high(&p.color_pipeline,format)?;
        if format=="hevc10"&&!path.to_ascii_lowercase().ends_with(".mp4"){return Err("HLG reference HEVC10 delivery requires .mp4".into())}
        if format=="ffv1_16"&&!path.to_ascii_lowercase().ends_with(".mkv"){return Err("HLG reference FFV1 delivery requires .mkv".into())}
    }
    export_high_with(p,path,format,crf,&p.color_pipeline,|f,i|super::display_finish::output(p,f,i,finish.as_ref()))
}
/// Shared encoding mechanics; caller provides an explicit delivery declaration and transform.
pub(crate) fn export_high_with(p:&Project,path:&str,format:&str,crf:u32,delivery_settings:&Pipeline,transform:impl FnMut(&mut Frame,u64)->Result<(),String>)->Result<f64,String>{
    crate::render::staged_output::publish_completed(path,|dest|encode_high_with(p,dest,format,crf,delivery_settings,None,true,transform))
}
/// Explicit post-encode verification of the staged complete master, including
/// its audio mux if present. A failed verifier does not publish the output.
#[cfg(feature="native-ocio")]
pub(crate) fn export_high_with_postverify<T>(p:&Project,path:&str,format:&str,crf:u32,delivery_settings:&Pipeline,transform:impl FnMut(&mut Frame,u64)->Result<(),String>,verify:impl FnOnce(&str)->Result<T,String>)->Result<(f64,T),String>{
    crate::render::staged_output::publish_completed(path,|dest|{
        let duration=encode_high_with(p,dest,format,crf,delivery_settings,None,true,transform)?;
        Ok((duration,verify(dest)?))
    })
}
/// The same high-bit compositor/output transform as existing masters, on
/// an exact frame interval, without the independent legacy stereo mix.
/// PNG RGB48 in MOV and FFV1 RGB16 in MKV are lossless integer display
/// pictures. This is the ordinary opaque canvas, not a transparent or
/// scene-linear floating-point VFX interchange.
pub(crate) fn export_lossless_picture_range(p:&Project,path:&str,png_mov:bool,frames:std::ops::Range<usize>)->Result<f64,String>{
    let finish=super::display_finish::Prepared::for_project(p)?;
    if p.color_pipeline.is_reference_display_master(){validate_reference_delivery(p,&p.color_pipeline)?;}
    let format=if png_mov{"png16_mov"}else{"ffv1_16"};
    crate::render::staged_output::publish_completed(path,|dest|encode_high_with(p,dest,format,18,&p.color_pipeline,Some(frames),false,|f,i|super::display_finish::output(p,f,i,finish.as_ref())))
}
fn encode_high_with(p:&Project,path:&str,format:&str,crf:u32,delivery_settings:&Pipeline,frames:Option<std::ops::Range<usize>>,legacy_audio:bool,mut transform:impl FnMut(&mut Frame,u64)->Result<(),String>)->Result<f64,String>{
    if legacy_audio{crate::audio::validate_project_audio(p).map_err(|e|e.to_string())?;}
    use std::process::Command;
    let (codec,pix)=match format{"hevc10"=>("libx265","yuv420p10le"),"ffv1_16"=>("ffv1","gbrp16le"),"png16_mov" if !legacy_audio=>("png","rgb48be"),_=>return Err("format must be hevc10 or ffv1_16".into())};
    if crf>51{return Err("crf 0..51 required".into())}p.color_pipeline.validate()?;
    let duration=p.duration();if (duration*p.fps).round()<1.{return Err("timeline rounds to zero output frames".into())}if p.width==0||p.height==0||!p.fps.is_finite()||p.fps<=0.||!duration.is_finite()||duration<=0.{return Err("high-bit export requires nonzero dimensions, positive finite fps and duration".into())}
    if format=="hevc10"&&(p.width%2!=0||p.height%2!=0){return Err("HEVC420 requires even dimensions".into())}crate::guard::check_project(p,crate::guard::limits())?;
    let hdr=delivery_settings.enabled&&delivery_settings.output_transfer==6;
    if hdr&&delivery_settings.output_gamut!=1{return Err("PQ export requires Rec2020 output gamut=1".into())}
    if delivery_settings.enabled&&delivery_settings.output_transfer==7&&delivery_settings.output_gamut!=1{return Err("HLG export requires Rec2020 output gamut=1".into())}
    let delivery=super::encode_contract::high(delivery_settings,if format=="png16_mov"{"ffv1_16"}else{format})?;
    if format=="ffv1_16"&&!path.to_lowercase().ends_with(".mkv"){return Err("ffv1_16 requires .mkv".into())}
    if format=="png16_mov"&&!path.to_lowercase().ends_with(".mov"){return Err("png16_mov requires .mov".into())}
    let mut cmd=Command::new("ffmpeg");cmd.args(["-v","error","-y","-f","rawvideo","-pix_fmt","rgba64le","-s",&format!("{}x{}",p.width,p.height),"-r",&p.fps.to_string(),"-i","-","-c:v",codec,"-pix_fmt",pix]);
    if delivery_settings.mastering.is_some()&&format!="hevc10"{return Err("static mastering metadata supported by HEVC10 only".into())}
    let mut encoder_params="pools=2:frame-threads=2:log-level=error".to_string();if let Some(m)=&delivery_settings.mastering{encoder_params.push(':');encoder_params.push_str(&m.x265()?);}
    if format=="hevc10"{cmd.args(["-crf",&crf.to_string(),"-x265-params",&encoder_params,"-tag:v","hvc1"]);}
    // Some FFmpeg builds copy frame metadata over encoder options. Declare
    // colour *after* pixel conversion on both RGB masters and YUV deliveries.
    let scale = delivery.matrix_scale.map(|m| format!("scale=in_range=pc:out_color_matrix={m}:out_range=tv,")).unwrap_or_default();
    let (range, matrix) = if delivery.matrix_scale.is_some() { ("limited", delivery.matrix) } else { ("full", "gbr") };
    let tags = format!("{scale}format={pix},setparams=range={range}:color_primaries={}:color_trc={}:colorspace={matrix}", delivery.primaries, delivery.transfer_tag);
    cmd.args(["-vf", &tags]);
    cmd.args(["-color_range",delivery.range,"-color_primaries",delivery.primaries,"-color_trc",delivery.transfer_tag,"-colorspace",delivery.matrix]);
    if format=="png16_mov"{cmd.args(["-movflags","+write_colr"]);}
    let total=(p.duration()*p.fps).round() as usize;
    let frames=frames.unwrap_or(0..total);
    if frames.start>=frames.end||frames.end>total{return Err(format!("choose a nonempty picture frame range within [0,{total}]"))}
    let count=frames.end-frames.start;let frame_bytes=(p.width as usize).checked_mul(p.height as usize).and_then(|v|v.checked_mul(8)).ok_or("encoder frame overflow")?;
    let mut encoder=super::process::EncodeStream::new_rendered(cmd.arg(path),frame_bytes,count)?;let mut cache=crate::render::Cache::new();
    for i in frames{crate::guard::check();let t=i as f64/p.fps;crate::render::prepare_export_range(p,&mut cache,t,t)?;let mut f=crate::render::render_frame(p,t,&cache)?;transform(&mut f,i as u64)?;let rgba=rgba16(&f)?;
        if !legacy_audio&&rgba.chunks_exact(8).any(|p|p[6]!=255||p[7]!=255){return Err("opaque RGB16 movie profile cannot discard non-opaque display alpha".into())}
        encoder.write(rgba)?}encoder.finish()?;
    if !legacy_audio{crate::render::original_vfr::verify_used(p)?;crate::ext::flat_exr_aux::verify_crypto_project(p)?;return Ok(count as f64/p.fps)}
    // Keep PCM audio intact in FFV1/MKV; AAC for MP4 HEVC.
    let mut pcm=crate::audio::mix_strict(p).map_err(|e|e.to_string())?;
    if format=="ffv1_16"{
        // Copied video packet durations at MKV millisecond granularity cannot
        // decide the end of a sample-accurate PCM master. Explicit frame/sample
        // clock, then mux both full streams WITHOUT packet-based -shortest.
        let n=crate::render::sample_clock::frame_span(0,count,p.fps).end.checked_mul(2).ok_or("master PCM sample overflow")?;
        crate::audio::fit_master_pcm(&mut pcm,n).map_err(|e|e.to_string())?;
    }
    if pcm.iter().any(|v|v.abs()>1e-6){super::mux::audio(path,&pcm,format,count)?}
    crate::audio::native_pcm::verify_current(p)?;
    crate::render::original_vfr::verify_used(p)?;
    crate::ext::flat_exr_aux::verify_crypto_project(p)?;
    Ok(count as f64/p.fps)
}
/// Exact integer16 transfer lookup, scoped to one native decode window.
/// Table uses the same normalized f32 input values as the general float transform.
pub struct Input16{table:Vec<f64>,matrix:super::managed::Mat,hlg_reference:Option<(super::hdr_validation::HlgTarget,f64)>}
impl Input16{
 pub fn new(p:&Project,c:&Clip)->Result<Self,String>{let q=&p.color_pipeline;q.validate()?;static_input(c)?;let g=c.props.get("input_gamut").map(|v|v.base).unwrap_or(q.input_gamut as f64);let t=c.props.get("input_transfer").map(|v|v.base).unwrap_or(q.input_transfer as f64);if g.fract()!=0.||t.fract()!=0.||!(0. ..=7.).contains(&g)||!(0. ..=8.).contains(&t){return Err("invalid clip input color".into())}q.check_reference_input(g as usize,t as usize)?;q.check_reference_decoder(p)?;crate::guard::reserve(65536*8);
 let hlg_reference=if t==7.{q.hlg_input_reference_peak_nits.map(|peak|super::hdr_validation::HlgTarget::new(peak).map(|v|(v,q.reference_white))).transpose()?}else{None};
 let table=if hlg_reference.is_some(){(0..65536).map(|v|super::hdr_validation::HlgTarget::decode_scene_signal((v as f32/65535.) as f64)).collect::<Result<Vec<_>,_>>()?}else{(0..65536).map(|v|super::managed::decode(t as usize,(v as f32/65535.) as f64,q.reference_white as f32 as f64)).collect()};
 Ok(Self{table,matrix:super::managed::conversion(g as usize,q.working_gamut),hlg_reference})}
 pub fn decode(&self,bytes:&[u8])->Result<Vec<f32>,String>{if bytes.len()%8!=0{return Err("invalid integer16 frame".into())}let mut out=Vec::with_capacity(bytes.len()/2);for px in bytes.chunks_exact(8){let word=|j:usize|u16::from_le_bytes([px[j*2],px[j*2+1]]) as usize;let scene=[self.table[word(0)],self.table[word(1)],self.table[word(2)]];
 if let Some((target,white))=self.hlg_reference{out.extend(target.scene_to_working(scene,self.matrix,white)?);}else{let c=super::managed::mv(self.matrix,scene);if c.iter().any(|v|!v.is_finite()||v.abs()>f32::MAX as f64){return Err("integer input color overflow".into())}out.extend(c.map(|v|v as f32));}out.push(word(3) as f32/65535.);}Ok(out)}
}
/// Inspect declarations and effect contracts, without media/dependency probing.
pub fn inspect(p:&Project)->Result<serde_json::Value,String>{use serde_json::json;p.color_pipeline.validate()?;let q=&p.color_pipeline;let gamuts=["Rec709 D65","Rec2020 D65","P3 D65","ACEScg AP1 D60","ACES AP0 D60","ARRI Wide Gamut3","Sony SGamut3","Sony SGamut3Cine"];let transfers=["scene linear","sRGB","gamma2.4","ACEScct","LogC3 EI800","SLog3","ST2084 PQ","scene HLG OETF","BT709 OETF"];let mut bindings=Vec::new();let mut inputs=Vec::new();for c in crate::render::flat_clips(&p.tracks,0.){if let crate::model::Source::Media{asset}=&c.source{let reviewed_hlg=crate::render::original_vfr::reviewed_hlg_asset(p,asset);let g=if reviewed_hlg{1.}else{c.props.get("input_gamut").map(|v|v.base).unwrap_or(q.input_gamut as f64)};let t=if reviewed_hlg{7.}else{c.props.get("input_transfer").map(|v|v.base).unwrap_or(q.input_transfer as f64)};let valid=(!reviewed_hlg||q.enabled&&!c.props.contains_key("input_gamut")&&!c.props.contains_key("input_transfer"))&&g.is_finite()&&t.is_finite()&&g.fract()==0.&&t.fract()==0.&&(0. ..=7.).contains(&g)&&(0. ..=8.).contains(&t);let animated=["input_gamut","input_transfer"].iter().any(|k|c.props.get(*k).map(|v|!v.keys.is_empty()||!v.expr.is_empty()).unwrap_or(false));let mut input=json!({"clip_id":c.id,"asset_id":asset,"input_gamut_id":g,"input_transfer_id":t,"valid_ids":valid,"reference_delivery_input_supported":q.check_reference_input(g as usize,t as usize).is_ok()&&valid,"unsupported_animation_present":animated,"selection":"base override or project default, never file inferred"});if reviewed_hlg{input["selection"]=json!("explicit reviewed original asset BT2020 scene HLG signal");input["native_source_color"]=json!("bt2020_hlg_scene");input["source_domain"]=json!("scene_relative");input["display_ootf_applied"]=json!(false);input["reference_white_applied_to_source"]=json!(false);input["reference_delivery_input_supported"]=json!(false);}if let Some(spec)=crate::render::original_vfr::reviewed_aperture_asset(p,asset){input["native_aperture_reformat"]=json!(spec);input["aperture_domain"]=json!("working_scene_linear");input["aperture_transparent_exterior"]=json!(true);}if let Some(map)=&c.native_vfr_timewarp{input["native_vfr_timewarp"]=json!(map);input["native_picture_selection"]=json!("exact_half_open_native_hold");}if let Some(dpx)=crate::ext::verified_dpx::inspect_asset(p,asset){input["input_gamut_id"]=dpx["source_gamut"].clone();input["input_transfer_id"]=json!(null);input["reference_delivery_input_supported"]=json!(false);input["native_dpx"]=dpx;input["selection"]=json!("explicit reviewed native DPX printing density");}if let Some(dng)=crate::ext::verified_dng::inspect_asset(p,asset){input["input_gamut_id"]=json!(null);input["input_transfer_id"]=json!(null);input["reference_delivery_input_supported"]=json!(false);input["native_dng"]=dng;input["selection"]=json!("explicit reviewed physical DNG Bayer calibration and scene-linear demosaic");}if let Some(op)=crate::ext::verified_op1a_source::inspect_asset(p,asset){input["input_gamut_id"]=json!(0);input["input_transfer_id"]=json!(null);input["reference_delivery_input_supported"]=json!(false);input["native_op1a_source"]=op;input["selection"]=json!("explicit reviewed native co-sited decoded foreign OP1a picture");}inputs.push(input);}for e in &c.effects{if e.strings.contains_key("bound_linear_gamut")||e.strings.contains_key("wrapper_working_gamut"){let bound=e.strings.get("bound_linear_gamut");let wrapper=e.strings.get("wrapper_working_gamut");let white=e.strings.get("wrapper_reference_white");let stale=!q.enabled||bound.map(|v|v.parse::<usize>().ok()!=Some(q.working_gamut)||e.params.get("gamut").map(|v|(v.base,v.keys.is_empty(),v.expr.is_empty()))!=Some((q.working_gamut as f64,true,true))).unwrap_or(false)||wrapper.map(|v|v.parse::<usize>().ok()!=Some(q.working_gamut)).unwrap_or(false)||white.map(|v|v.parse::<f64>().ok()!=Some(q.reference_white)).unwrap_or(false);bindings.push(json!({"clip_id":c.id,"effect_id":e.id,"kind":e.kind,"bound_linear_gamut":bound,"wrapper_working_gamut":wrapper,"wrapper_gamut":e.strings.get("wrapper_gamut"),"wrapper_transfer":e.strings.get("wrapper_transfer"),"stale_project_contract":stale}));}}}
 let output_tag=match q.output_transfer{0=>Some("linear"),1=>Some("iec61966-2-1"),6=>Some("smpte2084"),7=>Some("arib-std-b67"),8=>Some("bt709"),_=>None};
 Ok(json!({"enabled":q.enabled,"render_domain":q.working_domain(),"working_gamut":gamuts[q.working_gamut],"default_media_input_gamut":gamuts[q.input_gamut],"default_media_input_transfer":transfers[q.input_transfer],"synthetic_input":"legacy Rec709/sRGB declaration","configured_output_gamut":gamuts[q.output_gamut],"configured_output_transfer":transfers[q.output_transfer],"settings":q,"media_input_contracts":inputs,"effect_contracts":bindings,"reference_tool":{"optional":true,"requires":"installed python3 + opencolorio==2.5.1","dependency_availability":"not checked","needs_ap1_working":true,"video_audio":false,"view":"ACES 2.0 - SDR 100 nits (Rec.709)"},"high_bit_output":{"exact_transfer_tag_candidate":output_tag,"tagged_gamut_paths":"Strict Rec709/Rec2020 delivery contract; unsupported pairs fail before encoding","delivery_contracts":{"hevc10":super::encode_contract::high(q,"hevc10").map(|v|serde_json::to_value(v).unwrap()).unwrap_or_else(|e|json!({"error":e})),"ffv1_16":super::encode_contract::high(q,"ffv1_16").map(|v|serde_json::to_value(v).unwrap()).unwrap_or_else(|e|json!({"error":e}))},"formats":["hevc10","ffv1_16"]},"limitations":["No automatic camera IDT or file-declared color selection","Legacy effects require caller-selected encoding wrappers when used in managed projects",if q.hlg_input_reference_peak_nits.is_some(){"Explicit HLG source reference OOTF to display nits; strict PQ or reference HLG output; source header checks are not per-frame calibration"}else if q.hlg_reference_peak_nits.is_some(){"Opt-in HLG inverse BT2100 reference OOTF: display-relative graded working master only; no automatic scene rendering or calibrated display"}else{"HLG is scene OETF unless explicit reference input/output targets are set"},"Reference white and mastering metadata are caller-declared, not measured","No calibrated mastering, ACES certification or industry parity claim","Optional OCIO is reference only, never the project default"]}))
}
