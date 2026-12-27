//! Native authored 5.1 picture + sound master. No legacy stereo mix,
//! lossy audio codec, packet-based shortest cut, or unverified publication.
//! FFV1/MKV and PNG/MOV carry lossless 16-bit opaque RGB display pictures.
use crate::{commands::Session, model::Project};
use serde_json::{json, Value};
use std::{fs::File, io::Read, path::Path, process::Command, time::Duration};

const SR: u64 = 48_000;
const BLOCK: usize = 64 * 1024;
const ROW_CAP: usize = 16 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Profile {
    Ffv1FlacMkv,
    PngPcmMov,
}
impl Profile {
    fn parse(v: Option<&Value>) -> Result<Self, String> {
        match v.and_then(Value::as_str) {
            Some("ffv1_flac_mkv") => Ok(Self::Ffv1FlacMkv),
            Some("png_pcm_mov") => Ok(Self::PngPcmMov),
            _ => Err("profile must be ffv1_flac_mkv or png_pcm_mov".into()),
        }
    }
    fn mov(self) -> bool { self == Self::PngPcmMov }
    fn extension(self) -> &'static str { if self.mov() { "mov" } else { "mkv" } }
    fn video(self) -> &'static str { if self.mov() { "png" } else { "ffv1" } }
    fn pixels(self) -> &'static str { if self.mov() { "rgb48be" } else { "gbrp16le" } }
    fn audio(self) -> &'static str { if self.mov() { "pcm_s24le" } else { "flac" } }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Ratio { n: u64, d: u64 }
impl Ratio {
    fn parse(v: &Value, field: &str) -> Result<Self, String> {
        let (n,d)=v.as_str().and_then(|s|s.split_once('/')).ok_or_else(||format!("missing {field} rational"))?;
        let n=n.parse::<u64>().map_err(|_|format!("invalid {field} numerator"))?;
        let d=d.parse::<u64>().map_err(|_|format!("invalid {field} denominator"))?;
        if n==0||d==0{return Err(format!("zero {field} rational"))}
        Ok(Self{n,d})
    }
    fn value(self)->f64{self.n as f64/self.d as f64}
}
/// Compare a timestamp to the exact rational frame/sample clock, in ticks.
/// MOV must be exact. Matroska has a coarser clock, so nearest-tick rounding
/// (at most half one container tick) is admissible and is reported as such.
fn check_tick(tick:u64,index:u64,rate:Ratio,tb:Ratio,rounded:bool)->Result<(),String>{
    let numerator=(index as u128).checked_mul(rate.d as u128).and_then(|v|v.checked_mul(tb.d as u128)).ok_or("movie clock numerator overflow")?;
    let denominator=(rate.n as u128).checked_mul(tb.n as u128).ok_or("movie clock denominator overflow")?;
    let actual=(tick as u128).checked_mul(denominator).ok_or("movie timestamp overflow")?;
    let error=actual.abs_diff(numerator);
    if if rounded { error<=denominator/2 } else { error==0 } { Ok(()) } else {
        Err(format!("movie timestamp {tick} disagrees with program index {index} on declared clock"))
    }
}
fn capture(cmd:&mut Command,max:usize,deadline:Duration)->Result<Vec<u8>,String>{
    crate::audio::reserve_audio(max.saturating_add(BLOCK)).map_err(|e|e.to_string())?;
    crate::color::process::capture(cmd,max,deadline)
}
fn rows_cap(expected_rows:u64)->usize{
    usize::try_from(expected_rows).unwrap_or(usize::MAX).saturating_mul(40).clamp(BLOCK,ROW_CAP)
}
fn rows(path:&Path,selector:&str,fields:&str,cap:usize,deadline:Duration)->Result<Vec<u8>,String>{
    capture(Command::new("ffprobe").args(["-v","error","-threads","2","-select_streams",selector,"-show_entries",fields,"-of","csv=p=0"]).arg(path),cap,deadline)
}
fn check_picture_clock(raw:&[u8],frames:u64,rate:Ratio,tb:Ratio,rounded:bool)->Result<(),String>{
    let text=std::str::from_utf8(raw).map_err(|_|"invalid video PTS probe")?;
    let mut n=0u64;let mut previous=None;
    for line in text.lines().filter(|s|!s.trim().is_empty()){
        if n%4096==0{crate::guard::check();}
        let pts=line.trim().parse::<u64>().map_err(|_|"invalid decoded video PTS")?;
        if previous.is_some_and(|v|v>=pts)||n>=frames{return Err("movie decoded video PTS are not strictly increasing or frame count exceeds requested range".into())}
        check_tick(pts,n,rate,tb,rounded)?;previous=Some(pts);n+=1;
    }
    if n!=frames{return Err(format!("movie decoded {n} video frames, expected {frames}"))}
    Ok(())
}
fn check_audio_clock(raw:&[u8],samples:u64,tb:Ratio,rounded:bool)->Result<(),String>{
    let text=std::str::from_utf8(raw).map_err(|_|"invalid audio frame probe")?;
    let mut n=0u64;let mut previous=None;
    for (i,line) in text.lines().filter(|s|!s.trim().is_empty()).enumerate(){
        if i%4096==0{crate::guard::check();}
        let (t,c)=line.trim().split_once(',').ok_or("missing decoded audio PTS or sample count")?;
        let pts=t.parse::<u64>().map_err(|_|"invalid decoded audio PTS")?;
        let count=c.parse::<u64>().map_err(|_|"invalid decoded audio sample count")?;
        if count==0||previous.is_some_and(|v|v>=pts){return Err("empty or nonmonotone decoded audio frame".into())}
        check_tick(pts,n,Ratio{n:SR,d:1},tb,rounded)?;
        previous=Some(pts);n=n.checked_add(count).ok_or("decoded audio sample count overflow")?;
        if n>samples{return Err("decoded audio exceeds the exact requested sample extent".into())}
    }
    if n!=samples{return Err(format!("movie decoded {n} PCM sample frames, expected {samples}"))}
    Ok(())
}
/// Verify the private WAV exactly matches the master writer's own PCM24
/// extensible RIFF/RF64 header, then hash only the sample bytes. This is a
/// bounded streaming hash, independent of the FFmpeg decoder and muxer.
fn wave_pcm_hash(path:&Path,n:u64)->Result<String,String>{
    let mut header=vec![];super::bus::header(&mut header,n).map_err(|e|e.to_string())?;
    let bytes=n.checked_mul(18).ok_or("movie PCM byte count overflow")?;
    let mut file=File::open(path).map_err(|e|e.to_string())?;
    let len=bytes.checked_add(header.len() as u64).ok_or("movie WAVE size overflow")?;
    if file.metadata().map_err(|e|e.to_string())?.len()!=len{return Err("native PCM master file length disagrees with its sample span".into())}
    let mut actual=vec![0u8;header.len()];file.read_exact(&mut actual).map_err(|e|e.to_string())?;
    if actual!=header{return Err("native PCM master header is not exact 5.1(side) 24-bit WAVE/RF64".into())}
    crate::audio::reserve_audio(BLOCK).map_err(|e|e.to_string())?;
    let mut hash=crate::deps::Sha256::new();let mut block=vec![0u8;BLOCK];let mut left=bytes;
    while left>0{crate::guard::check();let take=left.min(BLOCK as u64) as usize;file.read_exact(&mut block[..take]).map_err(|e|e.to_string())?;hash.update(&block[..take]);left-=take as u64;}
    Ok(hash.finish_hex())
}
/// Picture stream copy packet hash, or independently decoded PCM24 hash.
/// The actual decoded sample count and clock are separately checked above.
fn stream_hash(path:&Path,audio:bool,deadline:Duration)->Result<String,String>{
    let mut cmd=Command::new("ffmpeg");
    cmd.args(["-v","error","-xerror","-nostdin","-threads","2","-i"]).arg(path);
    if audio{cmd.args(["-map","0:a:0","-c:a","pcm_s24le"]);}else{cmd.args(["-map","0:v:0","-c:v","copy"]);}
    let raw=capture(cmd.args(["-f","hash","-hash","sha256","-"]),4096,deadline)?;
    let text=std::str::from_utf8(&raw).map_err(|_|"invalid FFmpeg hash response")?;
    let hash=text.trim().strip_prefix("SHA256=").ok_or("missing FFmpeg SHA256 response")?;
    if hash.len()!=64||!hash.bytes().all(|b|b.is_ascii_hexdigit()){return Err("invalid FFmpeg SHA256 digest".into())}
    Ok(hash.to_ascii_lowercase())
}
fn stream_metadata(path:&Path,deadline:Duration)->Result<Value,String>{
    let raw=capture(Command::new("ffprobe").args(["-v","error","-show_entries","stream=codec_type,codec_name,width,height,pix_fmt,color_range,color_primaries,color_transfer,color_space,avg_frame_rate,time_base,start_time,duration_ts,channels,channel_layout,sample_rate,bits_per_sample,bits_per_raw_sample","-of","json"]).arg(path),BLOCK,deadline)?;
    serde_json::from_slice(&raw).map_err(|e|format!("movie stream probe: {e}"))
}
fn u64_field(v:&Value)->Option<u64>{v.as_u64().or_else(||v.as_str().and_then(|s|s.parse().ok()))}
fn verify_movie(p:&Project,profile:Profile,picture:&Path,wave:&Path,draft:&Path,frames:u64,samples:u64)->Result<Value,String>{
    let deadline=crate::color::process::encode_deadline(usize::try_from(frames).map_err(|_|"movie frame count overflow")?);
    let meta=stream_metadata(draft,deadline)?;let streams=meta["streams"].as_array().ok_or("movie stream list missing")?;
    if streams.len()!=2{return Err("movie must contain exactly one picture and one discrete audio stream".into())}
    let video=streams.iter().find(|s|s["codec_type"]=="video").ok_or("movie picture stream missing")?;
    let audio=streams.iter().find(|s|s["codec_type"]=="audio").ok_or("movie surround audio stream missing")?;
    let contract=crate::color::encode_contract::high(&p.color_pipeline,"ffv1_16")?;
    if video["codec_name"]!=profile.video()||video["pix_fmt"]!=profile.pixels()||u64_field(&video["width"])!=Some(p.width as u64)||u64_field(&video["height"])!=Some(p.height as u64)
        ||video["color_range"]!=contract.range||video["color_primaries"]!=contract.primaries||video["color_transfer"]!=contract.transfer_tag||!matches!(video["color_space"].as_str(),Some("gbr"|"rgb")){
        return Err(format!("movie picture codec, 16-bit RGB geometry or color signal tags differ from the requested lossless master: {video}"))
    }
    let bits=u64_field(&audio["bits_per_raw_sample"]).filter(|v|*v!=0).or_else(||u64_field(&audio["bits_per_sample"]));
    if audio["codec_name"]!=profile.audio()||u64_field(&audio["sample_rate"])!=Some(SR)||audio["channels"]!=6||audio["channel_layout"]!="5.1(side)"||bits!=Some(24){
        return Err(format!("movie audio did not preserve recognized 48 kHz 24-bit 5.1(side) signal: {audio}"))
    }
    let rate=Ratio::parse(&video["avg_frame_rate"],"video rate")?;
    if (rate.value()-p.fps).abs()>1e-9*p.fps.max(1.){return Err("movie video frame rate differs from project clock".into())}
    let vtb=Ratio::parse(&video["time_base"],"video timebase")?;let atb=Ratio::parse(&audio["time_base"],"audio timebase")?;
    if profile.mov(){
        if (atb.n as u128)*SR as u128!=atb.d as u128||u64_field(&audio["duration_ts"])!=Some(samples){return Err("MOV does not carry the exact 48 kHz PCM sample clock and sample duration".into())}
    }else if vtb.value()>0.001||atb.value()>0.001{return Err("Matroska movie timebase is coarser than 1 ms".into())}
    for s in [video,audio]{if s["start_time"].as_str().and_then(|x|x.parse::<f64>().ok())!=Some(0.){return Err("movie streams must both begin at program origin".into())}}
    // Require the decoded frame's actual PTS field. A container with
    // missing timestamps must not pass using FFmpeg best-effort inference.
    let vrows=rows(draft,"v:0","frame=pts",rows_cap(frames.saturating_add(1)),deadline)?;
    check_picture_clock(&vrows,frames,rate,vtb,!profile.mov())?;drop(vrows);
    // PCM/MOV usually has 1024 samples per packet, FLAC 4608. Reserve
    // generously, but cap probe text. If a backend emits unexpectedly many
    // rows, fail closed rather than omit timestamp verification.
    let arows=rows(draft,"a:0","frame=pts,nb_samples",rows_cap(samples/256+1),deadline)?;
    check_audio_clock(&arows,samples,atb,!profile.mov())?;drop(arows);
    let source_picture=stream_hash(picture,false,deadline)?;let mux_picture=stream_hash(draft,false,deadline)?;
    if source_picture!=mux_picture{return Err("movie mux changed lossless picture packet bytes".into())}
    let source_pcm=wave_pcm_hash(wave,samples)?;let mux_pcm=stream_hash(draft,true,deadline)?;
    if source_pcm!=mux_pcm{return Err("movie mux changed native discrete PCM24 payload".into())}
    let mut color_contract=serde_json::to_value(contract).map_err(|e|e.to_string())?;
    color_contract["output_pixel_format"]=json!(profile.pixels());
    Ok(json!({"decoded_picture_frames":frames,"decoded_audio_sample_frames":samples,"picture_packet_sha256":source_picture,"pcm24_sha256":source_pcm,"video_time_base":video["time_base"],"audio_time_base":audio["time_base"],"timestamp_rounding":if profile.mov(){"exact"}else{"nearest container tick (<=0.5ms); PCM sample lattice verified separately"},"color_contract":color_contract,"recognized_audio_layout":"5.1(side)"}))
}

pub(super) fn run(ss:&mut Session,a:&Value)->Result<Value,String>{
    let dst=a.get("path").and_then(Value::as_str).ok_or("path required")?;
    let profile=Profile::parse(a.get("profile"))?;
    if !Path::new(dst).extension().is_some_and(|e|e.eq_ignore_ascii_case(profile.extension())){return Err(format!("selected surround movie profile requires .{}",profile.extension()))}
    let p=&ss.project;
    if p.surround_mix.is_none(){return Err("author surround_mix before exporting its movie master".into())}
    if !p.fps.is_finite()||p.fps<=0.||!p.duration().is_finite(){return Err("invalid program clock".into())}
    crate::color::encode_contract::high(&p.color_pipeline,"ffv1_16")?;
    if p.color_pipeline.mastering.is_some(){return Err("static mastering metadata requires supported HEVC delivery; opaque RGB16 surround movie cannot carry it".into())}
    let total=(p.duration()*p.fps).round() as usize;
    let tick=|name:&str,default:usize| ->Result<usize,String>{match a.get(name){None=>Ok(default),Some(v)=>v.as_u64().and_then(|i|usize::try_from(i).ok()).ok_or_else(||format!("{name} must be a nonnegative integer"))}};
    let f0=tick("start_frame",0)?;let f1=tick("end_frame",total)?;
    if f0>=f1||f1>total{return Err(format!("choose a nonempty frame range within [0,{total}]"))}
    let frames=(f1-f0) as u64;let sample_span=crate::render::sample_clock::frame_span(f0,f1,p.fps);let samples=(sample_span.end-sample_span.start) as u64;
    if samples==0{return Err("selected movie frame range rounds to zero audio samples".into())}
    let overwrite=a.get("overwrite").map_or(Ok(false),|v|v.as_bool().ok_or("overwrite must be boolean"))?;
    let render=|draft:&str| ->Result<Value,String>{
        let private=Path::new(draft).parent().ok_or("missing private movie stage")?.join(".kimo-av-work");
        std::fs::create_dir(&private).map_err(|e|format!("create private native movie work directory: {e}"))?;
        let picture=private.join(format!("picture.{}",profile.extension()));let wave=private.join("master.wav");
        let mut request=json!({"path":wave.to_str().ok_or("invalid native master path")?,"start_frame":f0,"end_frame":f1});
        for key in ["allow_unrouted","output_gain_db","delivery"]{if let Some(v)=a.get(key){request[key]=v.clone();}}
        let mut master=super::run(ss,&request)?;
        if u64_field(&master["sample_frames"])!=Some(samples)||u64_field(&master["start_sample"])!=Some(sample_span.start as u64)||master["authored_graph"]!=true{return Err("native audio master does not match requested movie sample clock".into())}
        // The audio graph is already printed and verified by its regular
        // mastering route. Render picture-only through the SAME high-bit
        // compositor; never evaluate or attach legacy stereo processing.
        let duration=crate::color::pipeline::export_lossless_picture_range(&ss.project,picture.to_str().ok_or("invalid native picture path")?,profile.mov(),f0..f1)?;
        let mut mux=Command::new("ffmpeg");mux.args(["-v","error","-xerror","-nostdin","-i"]).arg(&picture).arg("-i").arg(&wave).args(["-map","0:v:0","-map","1:a:0","-c:v","copy"]);
        if profile.mov(){mux.args(["-c:a","copy","-movflags","+faststart+write_colr","-f","mov"]);}else{
            // MKV raw PCM may lose the recognized side-surround declaration.
            // FLAC preserves all 24 integer PCM bits and the 5.1(side) mask.
            mux.args(["-c:a","flac","-sample_fmt","s32","-bits_per_raw_sample","24","-threads:a","1","-f","matroska"]);
        }
        // No -shortest: both complete exact independently framed streams.
        crate::color::process::wait_command(mux.arg(draft),crate::color::process::encode_deadline(frames as usize))?;
        let verification=verify_movie(&ss.project,profile,&picture,&wave,Path::new(draft),frames,samples)?;
        master.as_object_mut().ok_or("invalid master response")?.remove("path");
        let bytes=std::fs::metadata(draft).map_err(|e|e.to_string())?.len();
        Ok(crate::buildinfo::stamp(json!({"path":dst,"profile":a["profile"],"duration":duration,"bytes":bytes,"start_frame":f0,"end_frame":f1,"start_sample":sample_span.start,"sample_frames":samples,"audio_mix":"native_surround_graph","audio_codec":profile.audio(),"video_codec":profile.video(),"picture_profile":"opaque integer RGB16 display master","audio_master":master,"verified":true,"verification":verification})))
    };
    if overwrite{crate::render::staged_output::publish_completed(dst,render)}else{crate::render::staged_output::publish_new(dst,render)}
}

#[cfg(test)]
mod tests{
    use super::*;
    #[test]
    fn precise_native_clock_and_container_quantization_are_distinct(){
        let rate=Ratio{n:30000,d:1001};let mov=Ratio{n:1,d:30000};let mkv=Ratio{n:1,d:1000};
        assert!(check_picture_clock(b"0\n1001\n2002\n3003\n",4,rate,mov,false).is_ok());
        assert!(check_picture_clock(b"0\n33\n67\n100\n",4,rate,mkv,true).is_ok());
        assert!(check_picture_clock(b"0\n33\n68\n100\n",4,rate,mkv,true).is_err());
        assert!(check_picture_clock(b"0\n1001\n2002\n",4,rate,mov,false).is_err());
        assert!(check_picture_clock(b"0\n1001\n1001\n3003\n",4,rate,mov,false).is_err());
        assert!(check_picture_clock(b"0\nN/A\n2002\n3003\n",4,rate,mov,false).is_err());
        assert!(check_audio_clock(b"0,1024\n1024,1024\n2048,7\n",2055,Ratio{n:1,d:48000},false).is_ok());
        assert!(check_audio_clock(b"0,1024\n1025,1024\n2049,7\n",2055,Ratio{n:1,d:48000},false).is_err());
        assert!(check_audio_clock(b"0,1024\nN/A,1024\n2048,7\n",2055,Ratio{n:1,d:48000},false).is_err());
        assert!(check_audio_clock(b"0,4608\n96,4608\n192,785\n",10001,mkv,true).is_ok());
        assert!(check_audio_clock(b"0,4608\n97,4608\n192,785\n",10001,mkv,true).is_err());
        assert!(check_audio_clock(b"0,4608\n96,4608\n192,784\n",10001,mkv,true).is_err());
    }
}
