//! Explicit clip-local pitch-preserving tempo profile. The source sample
//! window is verified before the stateful time-stretch process receives it.
//! Legacy projects remain on their original decode paths.
use super::{AudioError, SR};
use crate::model::{Clip, Project, Source, TempoConform, TimeMode, Track};
use serde_json::{json, Value};
use std::{fs::OpenOptions, io::Write, path::PathBuf, process::Command, sync::atomic::{AtomicU64, Ordering}};

const MAX_WINDOW: usize = 120 * SR;
const MAX_SOURCE_WINDOW: usize = 2 * MAX_WINDOW;
const MAX_ORIGIN_END: usize = 2 * 3600 * SR;
const MAX_PAD: usize = 2048;
const MAX_EXCESS: usize = 4096;

#[derive(Clone, Copy, Debug)]
pub(super) struct Plan {
    start: usize,
    end: usize,
    target: usize,
    pad_limit: usize,
}
fn invalid(s: impl Into<String>) -> AudioError { AudioError::InvalidInput(s.into()) }
fn sample(s: f64) -> Result<usize, AudioError> {
    let x=super::snap_sample(s*SR as f64);
    if !x.is_finite()||x<0.||x.fract()!=0.||x>MAX_ORIGIN_END as f64 {
        return Err(invalid("clip-local tempo requires bounded exact 48 kHz sample-aligned geometry"));
    }
    Ok(x as usize)
}
fn bytes(frames:usize)->Result<usize,AudioError>{
    frames.checked_mul(8).ok_or_else(||AudioError::ResourceLimit("tempo PCM byte count overflow".into()))
}
impl Plan {
    pub(super) fn new(c:&Clip)->Result<Self,AudioError>{
        let Some(TempoConform::ClipLocalTempoV1{max_tail_pad_samples})=c.audio.tempo_conform else{return Err(invalid("clip-local tempo profile required"))};
        if !matches!(c.source,Source::Media{..})||!matches!(c.time_mode,TimeMode::Normal)
            || !(0.5..=2.).contains(&c.speed)||c.speed_curve.is_some()||c.analytic_speed_curve.is_some()
            || c.time_remap.is_some()||c.reverse_picture.is_some() {
            return Err(invalid("clip-local tempo requires constant forward 0.5..2x media without ramps, remap or reverse"));
        }
        let a=&c.audio;
        if a.native_pcm_clock.is_some(){return Err(invalid("clip-local tempo and native PCM clock cannot both own the same source window"));}
        if a.lead!=0.||a.tail!=0.||a.reverse||a.pitch!=0.||a.highpass!=0.||a.lowpass!=0.
            ||a.denoise!=0.||a.compress||a.echo!=0.||a.speech_level!=0.||!a.effects.is_empty(){
            return Err(invalid("clip-local tempo does not admit split edits, pitch or clip insert processors; print the tempo audio first"));
        }
        sample(c.start)?;
        let target=sample(c.duration)?;
        let start=sample(c.in_point)?;
        let source=sample(c.duration*c.speed)?;
        let end=start.checked_add(source).filter(|&n|n<=MAX_ORIGIN_END).ok_or_else(||invalid("tempo source interval exceeds two-hour source clock"))?;
        let pad_limit=max_tail_pad_samples as usize;
        if !(4096..=MAX_WINDOW).contains(&target)||source==0||source>MAX_SOURCE_WINDOW||pad_limit>MAX_PAD||pad_limit>=target{
            return Err(invalid("clip-local tempo supports 4096..5760000 output samples, source window <=240s, explicit tail pad <=2048 samples"));
        }
        Ok(Self{start,end,target,pad_limit})
    }
    fn source_frames(self)->usize{self.end-self.start}
    pub(super) fn working_bytes(self)->Result<usize,AudioError>{
        // Raw source, raw natural-length tempo output, decoded f32 result,
        // bounded read/copy buffers. Temporary disk material equals source.
        let a=bytes(self.source_frames())?;
        let b=bytes(self.target.checked_add(MAX_EXCESS+1).ok_or_else(||invalid("tempo output extent overflow"))?)?;
        a.checked_add(b.checked_mul(2).ok_or_else(||invalid("tempo working bytes overflow"))?)
            .and_then(|x|x.checked_add(1<<20)).ok_or_else(||AudioError::ResourceLimit("tempo working bytes overflow".into()))
    }
}
fn active(c:&Clip)->bool{c.audio.tempo_conform.is_some()}
/// Preview routing depends on actual audible clips, not a saved template's
/// literal profile request. Do not switch a legacy/muted-only mix.
pub(crate) fn has_live(p:&Project)->bool{
    p.tracks.iter().filter(|t|!crate::model::effective_mute(&p.tracks,t))
        .flat_map(|t|&t.clips).any(|c|active(c)&&!c.audio.mute)
}
fn any(tracks:&[Track])->bool{
    let mut scopes=vec![tracks];
    while let Some(ts)=scopes.pop(){
        for c in ts.iter().flat_map(|t|&t.clips){
            if active(c){return true}
            if let Source::Precomp{tracks,..}=&c.source{scopes.push(tracks)}
        }
    }
    false
}
fn canonical(p:&Project)->bool{
    p.editorial.sequences.values().any(|s|any(&s.tracks))
        ||p.editorial.sequence_versions.values().flat_map(|v|v.values()).flat_map(|v|v.sources.values()).any(|s|any(&s.tracks))
}
fn literal(v:&Value)->bool{match v{
    Value::Object(o)=>o.get("tempo_conform").is_some_and(|v|!v.is_null())||o.values().any(literal),
    Value::Array(a)=>a.iter().any(literal),Value::String(s)=>matches!(s.as_str(),"clip_local_tempo_v1"|"inspect_audio_tempo"),_=>false
}}
pub(crate) fn project_has(p:&Project)->bool{
    any(&p.tracks)||canonical(p)||p.templates.iter().any(|t|t.ops.iter().any(literal)||t.params.iter().filter_map(|p|p.default.as_ref()).any(literal))
        ||p.hooks.values().flatten().any(|h|literal(&h.args))
}
pub(crate) fn validate_project(p:&Project)->Result<(),String>{
    if canonical(p){return Err("clip-local tempo is top-level only; print it before publishing a reusable sequence".into())}
    for c in p.tracks.iter().flat_map(|t|&t.clips){
        if let Source::Precomp{tracks,..}=&c.source{if any(tracks){return Err("clip-local tempo is top-level only; print it before nesting".into())}}
        if !active(c){continue}
        Plan::new(c).map_err(|e|e.to_string())?;
        let Source::Media{asset}=&c.source else{return Err("clip-local tempo requires media".into())};
        let pin=p.editorial.pinned_media.get(asset).ok_or("clip-local tempo requires pin_original_media")?;
        if !matches!(pin.extension.as_str(),"wav"|"wave")||!p.assets.contains_key(asset){
            return Err("clip-local tempo currently requires a pinned native stereo 48 kHz PCM WAVE source".into())
        }
        if p.surround_mix.is_some()||crate::av_link::is_member(p,&c.id){
            return Err("clip-local tempo does not admit native surround routing or a persistent A/V edit link; print audio first".into())
        }
    }
    Ok(())
}
fn same_window(a:&Clip,b:&Clip)->bool{
    matches!((&a.source,&b.source),(Source::Media{asset:x},Source::Media{asset:y}) if x==y)
        &&a.in_point.to_bits()==b.in_point.to_bits()&&a.duration.to_bits()==b.duration.to_bits()&&a.speed.to_bits()==b.speed.to_bits()
}
/// A stretch is stateful over one explicit source window. A split or trim
/// cannot restart it and pretend retained samples are identical. The caller
/// may clear/reapply the profile or print audio first. Pure moves/envelopes
/// and deletion are still allowed.
pub(crate) fn validate_edit(before:&Project,after:&Project,tool:&str)->Result<(),String>{
    if matches!(tool,"new_project"|"load_project"|"open_verified_project_package"|"restore"|"undo"|"redo"|"batch"|"recipe_apply"|"template_apply")||tool.starts_with("history_"){return Ok(())}
    let old_active:Vec<_>=before.tracks.iter().flat_map(|t|&t.clips).filter(|c|active(c)).collect();
    let new_active:Vec<_>=after.tracks.iter().flat_map(|t|&t.clips).filter(|c|active(c)).collect();
    if old_active.is_empty()&&new_active.is_empty(){return Ok(())}
    let current:std::collections::HashMap<_,_>=after.tracks.iter().flat_map(|t|&t.clips).map(|c|(c.id.as_str(),c)).collect();
    for old in &old_active{
        if let Some(new)=current.get(old.id.as_str()){
            if (!same_window(old,new)||new.audio.tempo_conform!=old.audio.tempo_conform)&&tool!="set_audio"{
                return Err(format!("tool '{tool}' cannot change clip-local tempo source window '{}'; clear/reapply tempo or print audio first",old.id))
            }
        }
    }
    if tool!="set_audio"{
        let old_ids:std::collections::HashSet<_>=old_active.iter().map(|c|c.id.as_str()).collect();
        for new in new_active{
            if !old_ids.contains(new.id.as_str()){
                return Err(format!("tool '{tool}' cannot create an implicit clip-local tempo window '{}'; clear/reapply tempo or print it first",new.id))
            }
        }
    }
    Ok(())
}
fn source_frames(path:&str)->Result<usize,AudioError>{
    let raw=crate::color::process::capture(Command::new("ffprobe").args(["-v","error","-f","wav","-protocol_whitelist","file","-select_streams","a","-show_entries","stream=codec_name,sample_rate,channels,time_base,start_pts,duration_ts:format=format_name","-of","json",path]),1<<20,std::time::Duration::from_secs(30)).map_err(AudioError::DecodeFailed)?;
    let info:Value=serde_json::from_slice(&raw).map_err(|e|AudioError::DecodeFailed(e.to_string()))?;
    let streams=info["streams"].as_array().ok_or_else(||invalid("tempo source stream probe missing"))?;
    let s=streams.first().filter(|_|streams.len()==1).ok_or_else(||invalid("tempo source requires exactly one stereo PCM stream"))?;
    if info["format"]["format_name"]!="wav"||!matches!(s["codec_name"].as_str(),Some("pcm_s16le"|"pcm_s24le"|"pcm_s32le"|"pcm_f32le"))
        ||s["sample_rate"]!="48000"||s["channels"]!=2||s["time_base"]!="1/48000"
        ||(!s["start_pts"].is_null()&&s["start_pts"].as_i64()!=Some(0)){
        return Err(invalid("clip-local tempo requires native stereo 48 kHz PCM WAVE with sample timebase and zero origin"));
    }
    s["duration_ts"].as_u64().and_then(|v|usize::try_from(v).ok()).filter(|&n|n>0).ok_or_else(||invalid("tempo source has no exact positive sample duration"))
}
struct TempRaw(PathBuf);
impl Drop for TempRaw{fn drop(&mut self){let _=std::fs::remove_file(&self.0);}}
fn temp_raw(raw:&[u8])->Result<TempRaw,AudioError>{
    static NEXT:AtomicU64=AtomicU64::new(0);
    for _ in 0..64 {
        let p=std::env::temp_dir().join(format!("kimo-tempo-{}-{}.f32",std::process::id(),NEXT.fetch_add(1,Ordering::Relaxed)));
        let mut options=OpenOptions::new();options.write(true).create_new(true);
        #[cfg(unix)]{use std::os::unix::fs::OpenOptionsExt;options.mode(0o600);}
        let file=match options.open(&p){Ok(f)=>f,Err(e) if e.kind()==std::io::ErrorKind::AlreadyExists=>continue,Err(e)=>return Err(AudioError::DecodeFailed(e.to_string()))};
        let temp=TempRaw(p);
        // Bind the file after the cleanup guard so Windows closes it before
        // any unwind tries to remove the intermediate.
        let mut file=file;
        for b in raw.chunks(65536){crate::guard::check();file.write_all(b).map_err(|e|AudioError::DecodeFailed(e.to_string()))?;}
        file.flush().map_err(|e|AudioError::DecodeFailed(e.to_string()))?;
        return Ok(temp)
    }
    Err(AudioError::DecodeFailed("cannot create unique tempo input".into()))
}
fn finite(raw:&[u8])->Result<(),AudioError>{
    if raw.len()%8!=0{return Err(AudioError::DecodeFailed("tempo decode returned partial stereo frame".into()))}
    for (i,b) in raw.chunks_exact(4).enumerate(){
        if i%65536==0{crate::guard::check();}
        if !f32::from_le_bytes(b.try_into().unwrap()).is_finite(){return Err(AudioError::DecodeFailed("tempo source/output contains nonfinite PCM".into()))}
    }
    Ok(())
}
pub(super) struct Decoded{pub(super) pcm:Vec<f32>,plan:Plan,natural:usize,padded:usize,truncated:usize,source_sha256:String}
impl Decoded{
    pub(crate) fn receipt(&self)->Value{json!({
        "profile":"clip_local_tempo_v1","source_start_sample":self.plan.start,"source_end_sample":self.plan.end,
        "source_sample_frames":self.plan.source_frames(),"source_pcm_sha256":self.source_sha256,
        "target_sample_frames":self.plan.target,"natural_tempo_sample_frames":self.natural,
        "tail_padded_samples":self.padded,"tail_truncated_samples":self.truncated,"max_tail_pad_samples":self.plan.pad_limit,
        "sample_rate":SR,"algorithm":"ffmpeg_atempo_clip_local","pitch_policy":"preserve_pitch",
        "note":"Exact source/record sample endpoints. A stateful tempo transform may move interior transients; no sample-exact interior motion claim."
    })}
}
fn fit(raw:Vec<u8>,plan:Plan,source_sha256:String)->Result<Decoded,AudioError>{
    finite(&raw)?;
    let natural=raw.len()/8;
    if natural==0{return Err(AudioError::DecodeFailed("tempo emitted no samples".into()))}
    let padded=plan.target.saturating_sub(natural);let truncated=natural.saturating_sub(plan.target);
    if padded>plan.pad_limit{return Err(invalid(format!("tempo emitted {natural} of {} target samples (short by {padded}); explicit max_tail_pad_samples={} insufficient",plan.target,plan.pad_limit)))}
    if truncated>MAX_EXCESS{return Err(invalid("tempo output exceeds admitted endpoint truncation"))}
    let mut pcm=Vec::with_capacity(plan.target*2);
    for (i,b) in raw.chunks_exact(4).take(plan.target*2).enumerate(){
        if i%65536==0{crate::guard::check();}
        pcm.push(f32::from_le_bytes(b.try_into().unwrap()))
    }
    pcm.resize(plan.target*2,0.);
    Ok(Decoded{pcm,plan,natural,padded,truncated,source_sha256})
}
pub(super) fn decode(path:&str,c:&Clip)->Result<Decoded,AudioError>{
    let plan=Plan::new(c)?;
    if plan.end>source_frames(path)?{return Err(invalid("tempo source window exceeds actual source sample count"))}
    let source_bytes=bytes(plan.source_frames())?;
    let output_cap=bytes(plan.target+MAX_EXCESS+1)?;
    let cap=super::strict_audio_cap();
    if source_bytes>cap||output_cap>cap{return Err(AudioError::ResourceLimit("tempo clip window exceeds PCM cap".into()))}
    super::reserve_audio(plan.working_bytes()?)?;
    let af=format!("atrim=start_sample={}:end_sample={},asetpts=PTS-STARTPTS,aformat=sample_fmts=flt:channel_layouts=stereo",plan.start,plan.end);
    // Genuine PCM source zero, exact sample-domain crop BEFORE atempo.
    // Read one additional native source sample of scheduling margin; atrim
    // alone selects the exact half-open interval.
    let limit=((plan.end+1)as f64/SR as f64).to_string();
    let raw=crate::color::process::decode_capture(Command::new("ffmpeg").args(["-v","error","-nostdin","-threads","1","-filter_threads","1","-f","wav","-protocol_whitelist","file","-t",&limit,"-i",path,"-map","0:a:0","-vn","-af",&af,"-f","f32le","-ac","2","-ar","48000","-"]),source_bytes,crate::color::process::decode_deadline((plan.end/SR+1)*24)).map_err(AudioError::DecodeFailed)?;
    if raw.len()!=source_bytes{return Err(AudioError::DecodeFailed("tempo source crop was incomplete; missing source is not tail padding".into()))}
    finite(&raw)?;
    let source_sha=crate::deps::sha256_hex(&raw);
    if c.speed==1.{return fit(raw,plan,source_sha)}
    let input=temp_raw(&raw)?;drop(raw);
    let af=format!("atempo={},aformat=sample_fmts=flt:channel_layouts=stereo",c.speed);
    let out=crate::color::process::decode_capture(Command::new("ffmpeg").args(["-v","error","-nostdin","-threads","1","-filter_threads","1","-f","f32le","-protocol_whitelist","file","-ar","48000","-ac","2","-i"]).arg(&input.0).args(["-af",&af,"-f","f32le","-ac","2","-ar","48000","-"]),output_cap,crate::color::process::decode_deadline((plan.target/SR+1)*24)).map_err(AudioError::DecodeFailed)?;
    fit(out,plan,source_sha)
}
// Verify the exact canonical local pathname given to the input decoder,
// immediately before and after actual crop/tempo. The second full hash
// rejects persistent same-size/stat replacement during processing. This
// is not a claim of immutable file handles or race-free path resolution.
fn decode_pinned_with(p:&Project,c:&Clip,run:impl FnOnce(&str,&Clip)->Result<Decoded,AudioError>)->Result<Decoded,AudioError>{
    let Source::Media{asset}=&c.source else{return Err(invalid("tempo requires media"))};
    let pin=p.editorial.pinned_media.get(asset).ok_or_else(||invalid("clip-local tempo requires pinned native waveform"))?;
    if !matches!(pin.extension.as_str(),"wav"|"wave"){return Err(invalid("clip-local tempo requires a native WAVE pin"))}
    let a=p.assets.get(asset).ok_or_else(||invalid("tempo source asset missing"))?;
    let path=crate::media_pins::resolved_original(p,a).map_err(AudioError::InvalidInput)?;
    let verify=||->Result<(),AudioError>{
        let current=crate::proxy::fingerprint(&path).map_err(AudioError::DecodeFailed)?;
        crate::media_pins::verify_fingerprint(p,asset,&current).map_err(AudioError::InvalidInput)
    };
    verify()?;
    let d=run(path.to_str().ok_or_else(||invalid("tempo requires a UTF-8 local waveform path"))?,c)?;
    verify()?;
    Ok(d)
}
pub(super) fn decode_pinned(p:&Project,c:&Clip)->Result<Decoded,AudioError>{
    decode_pinned_with(p,c,decode)
}
/// Authoring/inspection produces an actual transform receipt, not just an
/// arithmetic prediction of variable-length atempo output.
pub(crate) fn inspect(p:&Project,id:&str)->Result<Value,String>{
    validate_project(p)?;
    let c=p.tracks.iter().flat_map(|t|&t.clips).find(|c|c.id==id).ok_or("top-level tempo clip not found")?;
    let Source::Media{asset}=&c.source else{return Err("tempo requires media".into())};
    let mut r=decode_pinned(p,c).map_err(|e|e.to_string())?.receipt();
    r["asset_id"]=json!(asset);r["clip_id"]=json!(id);r["pinned_source_sha256"]=json!(p.editorial.pinned_media[asset].sha256);
    Ok(r)
}

#[cfg(test)]
mod tests{
    use super::*;
    use crate::commands::{dispatch,Session};
    struct Temp(PathBuf);
    impl Temp{
        fn new()->Self{
            let p=std::env::temp_dir().join(format!("kimo-tempo-test-{}-{}",std::process::id(),std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
            std::fs::create_dir(&p).unwrap();Self(p)
        }
    }
    impl Drop for Temp{fn drop(&mut self){let _=std::fs::remove_dir_all(&self.0);}}
    fn call(s:&mut Session,n:&str,a:Value)->Value{dispatch(s,n,&a).unwrap_or_else(|e|panic!("{n}: {e}"))}
    fn fixture(path:&std::path::Path)->Vec<i16>{
        let mut samples=Vec::with_capacity(4*SR*2);
        for i in 0..4*SR{
            let hz=if i<2*SR{300.}else{900.};
            let sine=(2.*std::f64::consts::PI*hz*i as f64/SR as f64).sin();
            let mut l=(10000.*sine)as i16;let mut r=(9000.*sine)as i16;
            // Independent transient marker in the admitted source interval.
            if i==2*SR+6000{l=22000;r=-21000;}
            samples.extend([l,r]);
        }
        let data=samples.len()as u32*2;
        let mut b=vec![];b.extend(b"RIFF");b.extend((36+data).to_le_bytes());b.extend(b"WAVEfmt ");b.extend(16u32.to_le_bytes());
        b.extend(1u16.to_le_bytes());b.extend(2u16.to_le_bytes());b.extend((SR as u32).to_le_bytes());b.extend((SR as u32*4).to_le_bytes());
        b.extend(4u16.to_le_bytes());b.extend(16u16.to_le_bytes());b.extend(b"data");b.extend(data.to_le_bytes());
        for &v in &samples{b.extend(v.to_le_bytes());}
        std::fs::write(path,b).unwrap();samples
    }
    fn setup(s:&mut Session,path:&std::path::Path,speed:f64)->String{
        call(s,"new_project",json!({"width":32,"height":16,"fps":25}));
        let tr=call(s,"add_track",json!({"name":"diagnostic black"}))["track_id"].clone();
        call(s,"add_clip",json!({"track_id":tr,"source_type":"solid","start":0.,"duration":1.24,"color":[0.,0.,0.]}));
        let a=call(s,"import_media",json!({"path":path}))["asset_id"].clone();
        call(s,"pin_original_media",json!({"asset_ids":[a]}));
        let c=call(s,"add_audio_clip",json!({"asset_id":a,"start":0.24,"duration":1.,"in_point":2.}))["clip_id"].as_str().unwrap().to_owned();
        call(s,"set_speed",json!({"clip_id":c,"speed":speed}));c
    }
    fn exact_reference(samples:&[i16],speed:f64,dir:&Temp)->(Vec<u8>,Vec<f32>,usize){
        let start=2*SR*2;let n=(SR as f64*speed).round()as usize;
        let raw=samples[start..start+2*n].iter().flat_map(|&x|(x as f32/32768.).to_le_bytes()).collect::<Vec<_>>();
        let input=dir.0.join(format!("{speed}.f32"));std::fs::write(&input,&raw).unwrap();
        let af=format!("atempo={speed},aformat=sample_fmts=flt:channel_layouts=stereo");
        let result=if speed==1.{raw.clone()}else{
            let out=Command::new("ffmpeg").args(["-v","error","-nostdin","-threads","1","-filter_threads","1","-f","f32le","-ar","48000","-ac","2","-i"]).arg(&input).args(["-af",&af,"-f","f32le","-ac","2","-ar","48000","-"]).output().unwrap();
            assert!(out.status.success(),"{:?}",out.stderr);out.stdout
        };
        assert_eq!(result.len()%8,0);let natural=result.len()/8;
        assert!(natural>0&&SR.saturating_sub(natural)<=MAX_PAD&&natural.saturating_sub(SR)<=MAX_EXCESS);
        let mut target=result.chunks_exact(4).take(2*SR).map(|b|f32::from_le_bytes(b.try_into().unwrap())).collect::<Vec<_>>();
        target.resize(2*SR,0.);(raw,target,natural)
    }
    fn preview_hash(pcm:&[f32],n:usize)->String{
        crate::deps::sha256_hex(&(0..2).flat_map(|ch|(0..n).flat_map(move|i|pcm[2*i+ch].to_le_bytes())).collect::<Vec<_>>())
    }
    fn refuse(s:&mut Session,n:&str,a:Value){
        let before=serde_json::to_vec(&s.project).unwrap();let undo=s.undo.len();
        assert!(dispatch(s,n,&a).is_err(),"unsafe {n}: {a}");
        assert_eq!(serde_json::to_vec(&s.project).unwrap(),before);
        assert_eq!(s.undo.len(),undo);
    }
    #[test]
    fn actual_marked_pcm_tempo_preview_strict_full_and_ranges_share_exact_output(){
        if Command::new("ffmpeg").arg("-version").output().is_err(){eprintln!("ffmpeg unavailable: skipped");return}
        let d=Temp::new();let src=d.0.join("marked.wav");let samples=fixture(&src);let source_bytes=std::fs::read(&src).unwrap();
        for speed in [0.5,1.,2.]{
            let (raw,expected,natural)=exact_reference(&samples,speed,&d);
            let mut s=Session::new();let c=setup(&mut s,&src,speed);
            let old_clip=s.project.find_clip(&c).unwrap().clone();
            let old=super::super::strict_decode(src.to_str().unwrap(),&old_clip).unwrap();
            if speed==2.{assert!(old.len()<SR/2,"legacy speed2 skips almost all output");}
            if speed==0.5{
                let crossings=old.chunks_exact(2).take(SR).collect::<Vec<_>>().windows(2).filter(|w|w[0][0]<0.&&w[1][0]>=0.).count();
                assert!((280..=320).contains(&crossings),"legacy wrong tone crossings {crossings}");
            }
            if natural<SR{
                refuse(&mut s,"set_audio",json!({"clip_id":c,"tempo_conform":{"profile":"clip_local_tempo_v1"}}));
            }
            let r=call(&mut s,"set_audio",json!({"clip_id":c,"tempo_conform":{"profile":"clip_local_tempo_v1","max_tail_pad_samples":2048}}));
            let receipt=&r["tempo_conform_receipt"];assert_eq!(receipt["source_start_sample"],2*SR);assert_eq!(receipt["source_pcm_sha256"],crate::deps::sha256_hex(&raw));
            assert_eq!(receipt["source_sample_frames"],raw.len()/8);assert_eq!(receipt["target_sample_frames"],SR);
            assert_eq!(receipt["natural_tempo_sample_frames"],natural);assert_eq!(receipt["tail_padded_samples"],SR.saturating_sub(natural));
            assert_eq!(receipt["tail_truncated_samples"],natural.saturating_sub(SR));
            assert_eq!(call(&mut s,"inspect_audio_tempo",json!({"clip_id":c})),*receipt);
            let current=s.project.find_clip(&c).unwrap();assert_eq!(decode_pinned(&s.project,current).unwrap().pcm,expected);
            let p=call(&mut s,"read_samples",json!({"target":format!("clip:{c}"),"stage":"post_filter","end":0.025,"format":"json"}));
            assert_eq!(p["hash"],preview_hash(&expected,1200));
            assert_eq!(p["source_info"],json!({"native_rate":48000,"native_channels":2,"time_base":"1/48000"}));
            let p=call(&mut s,"read_samples",json!({"target":format!("clip:{c}"),"stage":"source","end":0.025,"format":"json"}));
            assert_eq!(p["hash"],preview_hash(&expected,1200));
            let strict=crate::audio::mix_strict(&s.project).unwrap();let full=crate::audio::mix_checked(&s.project).unwrap();
            let off=(0.24*SR as f64).round()as usize;assert_eq!(full.len(),(off+SR)*2);assert_eq!(strict,full);
            assert!(full[..off*2].iter().all(|&v|v==0.));assert_eq!(&full[off*2..],expected);
            let cuts=[0,off+1234,off+SR/2,off+SR];let mut joined=vec![];
            for w in cuts.windows(2){joined.extend(crate::audio::mix_for_studio(&s.project,w[0]..w[1]).unwrap().unwrap());}
            assert_eq!(joined,full);
            // Desktop audio streaming previously shortened/restarted each
            // atempo clip at a different source anchor. A live seek/window
            // now slices the shared programme clock without changing it.
            let mut preview=vec![];
            for w in cuts.windows(2){
                preview.extend(crate::preview_stream::mix_window(&s.project,w[0]as f64/SR as f64,w[1]as f64/SR as f64));
            }
            assert_eq!(preview,full);
            // NTSC frame times 8 and 13 both contain fractional samples;
            // rounding either endpoint would shift the live PCM one word.
            let f=30000./1001.;
            let span=crate::render::sample_clock::frame_span(8,13,f);
            assert_eq!(span,12812..20820);
            assert_eq!(crate::preview_stream::mix_window(&s.project,8./f,13./f),full[span.start*2..span.end*2]);
            if speed==0.5{
                // Actual draft range publishes the PCM hash before lossy AAC
                // mux. Verify against the same absolute programme slice.
                let p=d.0.join("tempo-draft-preview.mp4");
                let rr=call(&mut s,"preview_range",json!({"path":p,"start":0.64,"end":1.20,"scale":1.,"audio":true,"use_proxies":false}));
                let span=crate::render::sample_clock::frame_span(16,30,25.);
                let wanted=full[span.start*2..span.end*2].iter().flat_map(|v|v.to_le_bytes()).collect::<Vec<_>>();
                assert_eq!(rr["audio"]["samples"],span.len());
                assert_eq!(rr["audio"]["pcm_sha256"],crate::deps::sha256_hex(&wanted));
                assert!(p.exists());
            }
            let crosses=expected.chunks_exact(2).skip(2000).take(12000).collect::<Vec<_>>().windows(2).filter(|w|w[0][0]<0.&&w[1][0]>=0.).count();
            assert!((205..=245).contains(&crosses),"retimed tone should remain near 900 Hz: {crosses}");
            let current=s.project.find_clip(&c).unwrap().audio.tempo_conform;assert!(current.is_some());
            call(&mut s,"undo",json!({}));assert!(s.project.find_clip(&c).unwrap().audio.tempo_conform.is_none());
            call(&mut s,"redo",json!({}));assert_eq!(s.project.find_clip(&c).unwrap().audio.tempo_conform,current);
            refuse(&mut s,"trim_clip",json!({"clip_id":c,"duration":0.5}));
            refuse(&mut s,"split_clip",json!({"clip_id":c,"at":0.74}));
            refuse(&mut s,"set_audio",json!({"clip_id":c,"pitch":1.}));
            refuse(&mut s,"set_speed",json!({"clip_id":c,"speed":1.5}));
            refuse(&mut s,"move_clip",json!({"clip_id":c,"start":0.240001}));
            assert!(dispatch(&mut s,"export_edl",&json!({})).unwrap_err().contains("clip-local tempo"));
            let rejected=d.0.join(format!("tempo-surround-{speed}.wav"));
            assert!(dispatch(&mut s,"export_surround_master",&json!({"path":rejected,"routes":[]})).unwrap_err().contains("clip-local tempo"));
            assert!(!rejected.exists());
            call(&mut s,"move_clip",json!({"clip_id":c,"start":0.4}));
            let moved=crate::audio::mix_checked(&s.project).unwrap();assert_eq!(&moved[19200*2..],expected);
            let path=d.0.join(format!("tempo-{speed}.kimo"));call(&mut s,"save_project",json!({"path":path}));
            let saved:Value=serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
            assert_eq!(saved["kimo"]["schema_version"],20);
            let mut bad=saved.clone();bad["kimo"]["schema_version"]=json!(19);
            let bad_path=d.0.join(format!("tempo-lowered-{speed}.kimo"));std::fs::write(&bad_path,serde_json::to_vec(&bad).unwrap()).unwrap();
            let mut reopen=Session::new();assert!(dispatch(&mut reopen,"load_project",&json!({"path":bad_path})).unwrap_err().contains("requiring schema_version 20"));
            call(&mut reopen,"load_project",json!({"path":path}));assert_eq!(crate::audio::mix_checked(&reopen.project).unwrap(),moved);
            if speed==0.5{
                // Deterministic post-read mutation at the exact publication
                // boundary, without racing a subprocess on a test host.
                let c0=reopen.project.find_clip(&c).unwrap();
                let e=decode_pinned_with(&reopen.project,c0,|path,clip|{
                    let d=decode(path,clip)?;
                    let mut changed=std::fs::read(&src).unwrap();let last=changed.len()-1;changed[last]^=1;
                    std::fs::write(&src,changed).unwrap();Ok(d)
                }).err().expect("post-read pin mismatch must refuse");
                assert!(e.to_string().contains("SHA-256")||e.to_string().contains("pinned"),"{e}");
                std::fs::write(&src,&source_bytes).unwrap();
            }
            call(&mut reopen,"set_audio",json!({"clip_id":c,"tempo_conform":null}));
            assert!(!crate::audio::tempo::project_has(&reopen.project));assert_eq!(crate::buildinfo::project_schema_version(&reopen.project),11);
            let history_path=d.0.join(format!("tempo-history-{speed}.kimo"));
            call(&mut reopen,"save_project",json!({"path":history_path,"with_history":true,"history_steps":1}));
            let saved:Value=serde_json::from_slice(&std::fs::read(&history_path).unwrap()).unwrap();
            assert_eq!(saved["kimo"]["schema_version"],20);
            assert_eq!(std::fs::read(&src).unwrap(),source_bytes);
        }
    }
    #[test]
    fn native_wave_demuxer_refuses_disguised_playlist(){
        if Command::new("ffprobe").arg("-version").output().is_err(){return}
        let d=Temp::new();let native=d.0.join("marked.wav");fixture(&native);
        assert_eq!(source_frames(native.to_str().unwrap()).unwrap(),4*SR);
        let fake=d.0.join("disguised.wav");
        // Harmless local filename only. Never permit playlist autodetection
        // on an alleged pinned WAVE before interpreting the real header.
        std::fs::write(&fake,b"ffconcat version 1.0\nfile 'marked.wav'\n").unwrap();
        assert!(source_frames(fake.to_str().unwrap()).is_err());
    }
    #[test]
    fn bounded_endpoint_policy_never_pads_absent_or_missing_source(){
        let plan=Plan{start:0,end:10000,target:5000,pad_limit:0};
        let w=|n|vec![0u8;n*8];
        assert!(fit(w(4999),plan,String::new()).is_err());
        let p=Plan{pad_limit:64,..plan};
        let a=fit(w(4936),p,String::new()).unwrap();assert_eq!(a.padded,64);assert_eq!(a.pcm.len(),10000);
        assert!(fit(w(4935),p,String::new()).is_err());
        assert!(fit(w(0),p,String::new()).is_err());
        let a=fit(w(5003),p,String::new()).unwrap();assert_eq!(a.truncated,3);assert_eq!(a.pcm.len(),10000);
        assert!(fit(w(5000+MAX_EXCESS+1),p,String::new()).is_err());
        let mut nonfinite=w(5000);nonfinite[..4].copy_from_slice(&f32::NAN.to_le_bytes());assert!(fit(nonfinite,p,String::new()).is_err());
    }
}
