//! Picture-linked audio for constant-rate footage. Start decoding at sample zero,
//! trim after resampling inside FFmpeg, then reverse the retained sample clock.
//! Large source in-points do not allocate a lead-in in the editor process.
use super::{AudioError, SR};
use crate::model::{Clip, TimeMode};
use std::process::Command;

pub(super) fn picture_hold(c: &Clip) -> bool {
    c.time_remap.is_none() && matches!(c.time_mode, TimeMode::Freeze { .. })
}
pub(super) fn picture_reverse(c: &Clip) -> bool {
    c.time_remap.is_none() && matches!(c.time_mode, TimeMode::Reverse)
}
pub(super) fn picture_conform(c:&Clip)->bool{
    picture_reverse(c)||(c.time_remap.is_none()&&!picture_hold(c)&&c.analytic_speed_curve.is_some())
}

#[derive(Debug)]
pub(super) struct ReversePlan {
    count: usize,
    source_start: f64,
    speed: f64,
    analytic: Option<crate::analytic_speed::AnalyticSpeedCurve>,
    reverse: bool,
    first_sample: usize,
    end_sample: usize,
}
fn sample_index(x: f64) -> Result<usize, AudioError> {
    if !x.is_finite() || x < 0.0 || x >= usize::MAX as f64 / 8.0 {
        return Err(AudioError::ResourceLimit("reverse source clock exceeds addressable samples".into()));
    }
    Ok(x as usize)
}
impl ReversePlan {
    pub(super) fn new(c:&Clip)->Result<Self,AudioError>{
        if !picture_conform(c)||!c.speed.is_finite()||c.speed<=0.||!c.duration.is_finite()||c.duration<0.||!c.in_point.is_finite()||c.in_point<0. {
            return Err(AudioError::InvalidInput("invalid picture reverse clock".into()))
        }
        // Don't claim a synced ramp, split-edit extension or filter's temporal
        // processing when this deterministic tape clock cannot remap it.
        let a=&c.audio;
        if c.speed_curve.is_some()||a.lead!=0.||a.tail!=0.||!a.effects.is_empty()||a.pitch!=0.||a.echo!=0.
            ||a.highpass!=0.||a.lowpass!=0.||a.denoise!=0.||a.compress||a.speech_level!=0.{
            return Err(AudioError::InvalidInput("picture-linked reverse / analytic_v2 audio needs a supported clock without split edits or temporal audio effects; bake or unlink/mute the audio first (gain, pan and fades remain editable)".into()))
        }
        let analytic=c.analytic_speed_curve.clone();
        if let Some(clock)=&analytic{
            clock.validate().map_err(AudioError::InvalidInput)?;
            if clock.max_rate()>1.{return Err(AudioError::InvalidInput("analytic_v2 audio supports rates 0..1x only (faster variable-rate anti-aliasing is not implemented); mute or unlink this clip audio".into()))}
            // Existing mixer is clip-local floor based. A fractional boundary
            // needs an absolute-global sample lattice, not a silently shifted
            // sample at a cut. Admit only exactly aligned (or safely rounded
            // above) boundaries to this first shared-clock implementation.
            let aligned=|x:f64|{let n=x*SR as f64;n.is_finite()&&n>=0.&&(n-n.round()).abs()<1e-5&&n.floor()==n.round()};
            if !aligned(c.start)||!aligned(c.duration){return Err(AudioError::InvalidInput("analytic_v2 audible clips require sample-aligned start and duration; fractional-sample edit seams are not implemented (mute/unlink the clip or align at 48 kHz)".into()))}

        }
        let exact=c.reverse_picture.is_some();
        let (count,source_start,first_sample)=if exact {
            let (_,a,n)=crate::reverse_picture::sample_span(c).map_err(AudioError::InvalidInput)?;
            (n,a as f64,a)
        }else{let start=c.in_point*SR as f64;(sample_index(c.duration*SR as f64)?,start,sample_index(start)?)};
        let end_sample=if exact{first_sample.checked_add(count).ok_or_else(||AudioError::ResourceLimit("half-open reverse sample end overflow".into()))?}else if count==0{first_sample}else{
            let relative=if let Some(clock)=&analytic{clock.source_time((count-1)as f64/SR as f64)*SR as f64}else{(count-1)as f64*c.speed};
            sample_index(source_start+relative)?.checked_add(if analytic.is_some(){3}else{2}).ok_or_else(||AudioError::ResourceLimit("reverse source clock overflow".into()))?
        };
        Ok(Self{count,source_start,speed:c.speed,analytic,reverse:picture_reverse(c),first_sample,end_sample})
    }
    pub(super) fn decode_bytes(&self)->Result<usize,AudioError>{
        (self.end_sample-self.first_sample).checked_mul(8).ok_or_else(||AudioError::ResourceLimit("reverse source buffer overflow".into()))
    }
    fn local_frame(&self,frame:usize)->usize{if self.reverse{self.count-1-frame}else{frame}}
    fn position(&self,frame:usize)->f64{
        let j=self.local_frame(frame);
        self.source_start+if let Some(clock)=&self.analytic{clock.source_time(j as f64/SR as f64)*SR as f64}else{j as f64*self.speed}
    }
    fn silent_hold(&self,frame:usize)->bool{self.analytic.as_ref().is_some_and(|clock|clock.rate_at(self.local_frame(frame)as f64/SR as f64)==0.)}
}
/// Explicit exact half-open picture reverse uses the real media-relative
/// source sample lattice, not the decoded packet arrival sequence. A coarse
/// timebase cannot distinguish one-sample gaps/overlaps, so fail closed for
/// this profile rather than silently slide subsequent sound relative to
/// picture. Keep historical reverse/analytic decode behavior unchanged.
fn exact_reverse_filter(info:&serde_json::Value,first:usize,end:usize)->Result<String,AudioError>{
    let invalid=||AudioError::InvalidInput("half-open reverse sound requires a sample-accurate native audio timebase and supported exact source rate; conform or mute the sound first".into());
    let rate=info["native_rate"].as_u64().filter(|r|(8000..=384000).contains(r)).ok_or_else(invalid)?;
    let (n,d)=info["time_base"].as_str().and_then(|s|s.split_once('/')).ok_or_else(invalid)?;
    let ticks=n.parse::<u64>().ok().and_then(|n|n.checked_mul(rate)).filter(|n|*n>0).ok_or_else(invalid)?;
    let denominator=d.parse::<u64>().ok().filter(|d|*d>=ticks&&*d%ticks==0).ok_or_else(invalid)?;
    let _=denominator;
    let mut a=rate;let mut b=SR as u64;while b!=0{let r=a%b;a=b;b=r;}
    if SR as u64/a>4096{return Err(invalid())}
    // Align/drop/fill native discontinuities BEFORE any rate conversion.
    // Quarter-native-sample hard tolerance also detects a one-sample gap
    // at high acquisition rates. async=1 performs timebase repair, not a
    // variable-rate time stretch. Work from source origin before trimming.
    let epsilon=0.25/rate as f64;
    let align=format!("aresample={rate}:async=1:min_comp={epsilon:.12}:min_hard_comp={epsilon:.12}:first_pts=0");
    let conform=if rate==SR as u64{align}else{format!("{align}:osf=dblp,aresample={SR}:resampler=swr:filter_size=128:phase_shift=12:exact_rational=1:linear_interp=0:cutoff=0.95:filter_type=kaiser:kaiser_beta=10:tsf=dblp:osf=flt:dither_method=none")};
    Ok(format!("{conform},aformat=sample_fmts=flt:channel_layouts=stereo,atrim=start_sample={first}:end_sample={end}"))
}
pub(super) struct ReversePcm {plan:ReversePlan,bytes:Vec<u8>}
impl ReversePcm{
    pub(super) fn decode(path:&str,c:&Clip)->Result<Self,AudioError>{
        // Silent source camera clips do not become audio errors.
        // Anchor the resampler to media-relative PTS zero, including a delayed
        // audio stream's leading silence. Sample trimming then uses the same clock.
        let info=super::source_info(path)?;
        let plan=ReversePlan::new(c)?;
        let cap=plan.decode_bytes()?;
        if cap==0{return Ok(Self{plan,bytes:Vec::new()})}
        if cap>super::strict_audio_cap(){return Err(AudioError::ResourceLimit(format!("reverse source PCM exceeds {} byte cap",super::strict_audio_cap())))}
        super::reserve_audio(cap)?;
        let filter=if c.reverse_picture.is_some(){exact_reverse_filter(&info,plan.first_sample,plan.end_sample)?}else{format!("aresample={SR}:first_pts=0,aformat=sample_fmts=flt:channel_layouts=stereo,atrim=start_sample={}:end_sample={}",plan.first_sample,plan.end_sample)};
        let end=plan.end_sample as f64 / SR as f64+0.1;
        let raw=crate::color::process::decode_capture(Command::new("ffmpeg").args(["-v","error","-nostdin","-t",&end.to_string(),"-i",path,"-vn","-af",&filter,
            "-f","f32le","-ac","2","-ar",&SR.to_string(),"-"]),cap,crate::color::process::decode_deadline((end*24.).ceil()as usize)).map_err(AudioError::DecodeFailed)?;
        if raw.len()%8!=0{return Err(AudioError::DecodeFailed("partial reverse PCM stereo frame".into()))}
        if c.reverse_picture.is_some()&&raw.len()!=cap{return Err(AudioError::DecodeFailed("half-open reverse source PCM interval is incomplete".into()))}
        for(i,b)in raw.chunks_exact(4).enumerate(){
            if i%65536==0{crate::guard::check()}
            if !f32::from_le_bytes(b.try_into().unwrap()).is_finite(){return Err(AudioError::DecodeFailed("nonfinite reverse PCM".into()))}
        }
        Ok(Self{plan,bytes:raw})
    }
    fn at(&self,source:usize,ch:usize)->f64{
        let Some(index)=source.checked_sub(self.plan.first_sample)else{return 0.};
        let i=index*8+ch*4;
        self.bytes.get(i..i+4).map(|b|f32::from_le_bytes(b.try_into().unwrap())as f64).unwrap_or(0.)
    }
    pub(super) fn sample(&self,frame:usize)->[f32;2]{
        if frame>=self.plan.count||self.plan.silent_hold(frame){return[0.,0.]}
        let x=self.plan.position(frame);let i=x.floor()as usize;let u=x-i as f64;
        [0,1].map(|ch|(self.at(i,ch)*(1.-u)+self.at(i+1,ch)*u)as f32)
    }
    pub(super) fn collect(&self)->Result<Vec<f32>,AudioError>{
        let n=self.plan.count.checked_mul(2).ok_or_else(||AudioError::ResourceLimit("reverse output length overflow".into()))?;
        let bytes=n.checked_mul(4).ok_or_else(||AudioError::ResourceLimit("reverse output bytes overflow".into()))?;
        if bytes>super::strict_audio_cap(){return Err(AudioError::ResourceLimit("reverse output exceeds audio cap".into()))}
        super::reserve_audio(bytes)?;let mut out=Vec::with_capacity(n);
        for i in 0..self.plan.count{if i%32768==0{crate::guard::check()}out.extend_from_slice(&self.sample(i))}
        Ok(out)
    }
}
#[cfg(test)]mod tests{
    use super::*;
    use crate::{commands::{dispatch,Session},model::{FrameBlend,TimeRemap}};
    use serde_json::json;
    fn clip()->Clip{
        let mut s=Session::new();
        let tr=dispatch(&mut s,"add_track",&json!({})).unwrap()["track_id"].clone();
        let id=dispatch(&mut s,"add_clip",&json!({"track_id":tr,"source_type":"solid","color":[0,0,0],"start":0,"duration":1})).unwrap()["clip_id"].as_str().unwrap().to_owned();
        s.project.find_clip(&id).unwrap().clone()
    }
    #[test]fn exact_reverse_alignment_precedes_rational_conversion_and_refuses_ambiguous_clocks(){
        let a=exact_reverse_filter(&json!({"native_rate":48000,"time_base":"1/48000"}),900,1234).unwrap();
        assert!(a.starts_with("aresample=48000:async=1:"));assert!(a.ends_with("atrim=start_sample=900:end_sample=1234"));
        let b=exact_reverse_filter(&json!({"native_rate":96000,"time_base":"1/96000"}),1000,2000).unwrap();
        assert!(b.find("aresample=96000:async=1").unwrap()<b.find("aresample=48000:resampler=swr").unwrap());
        assert!(b.contains("exact_rational=1:linear_interp=0"));
        for (rate,tb) in [(48000,"1/1000"),(96000,"1/48000"),(47999,"1/47999"),(0,"1/48000")]{assert!(exact_reverse_filter(&json!({"native_rate":rate,"time_base":tb}),0,10).is_err());}
    }
    #[test]fn exact_stereo_reverse_and_fractional_tape_speed(){
        let mut c=clip();c.time_mode=TimeMode::Reverse;c.in_point=10./SR as f64;c.duration=5./SR as f64;
        let plan=ReversePlan::new(&c).unwrap();assert_eq!(plan.count,5);
        let bytes=(10..16).flat_map(|v|[v as f32,-(v as f32)]).flat_map(f32::to_le_bytes).collect();
        assert_eq!(ReversePcm{plan,bytes}.collect().unwrap(),vec![14.,-14.,13.,-13.,12.,-12.,11.,-11.,10.,-10.]);
        c.in_point=0.5/SR as f64;c.duration=4./SR as f64;c.speed=1.5;
        let plan=ReversePlan::new(&c).unwrap();
        let bytes=(0..7).flat_map(|v|[v as f32,-(v as f32)]).flat_map(f32::to_le_bytes).collect();
        assert_eq!(ReversePcm{plan,bytes}.collect().unwrap(),vec![5.,-5.,3.5,-3.5,2.,-2.,0.5,-0.5]);
    }
    #[test]fn bounded_source_prefix_and_explicit_refusals(){
        let mut c=clip();c.time_mode=TimeMode::Reverse;c.in_point=7200.;c.duration=0.25;
        let plan=ReversePlan::new(&c).unwrap();assert_eq!(plan.first_sample,7200*SR);assert_eq!(plan.decode_bytes().unwrap(),(SR/4+1)*8);
        c.audio.lead=0.1;assert!(ReversePlan::new(&c).is_err());c.audio.lead=0.;
        c.audio.compress=true;assert!(ReversePlan::new(&c).is_err());c.audio.compress=false;
        c.speed_curve=Some(crate::keyframe::Prop::new(1.));assert!(ReversePlan::new(&c).is_err());c.speed_curve=None;
        c.time_mode=TimeMode::Freeze{at:0.};assert!(picture_hold(&c));
        c.time_remap=Some(TimeRemap{curve:crate::keyframe::Prop::new(0.),offset:0.,blend:FrameBlend::Off});assert!(!picture_hold(&c)&&!picture_reverse(&c));
    }
}
