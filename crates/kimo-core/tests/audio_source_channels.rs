//! Exact broadcast microphone-word selection, original BWF clock and actual
//! Kimo native stereo mix. Real WAVE/RF64, not a synthetic response mock.
use kimo_core::{commands::{dispatch,Session},audio,deps};
use serde_json::{json,Value};
use std::path::{Path,PathBuf};
const REF:u64=0x123456789;
const N:usize=8193;
const CH:usize=8;
fn op(s:&mut Session,n:&str,a:Value)->Value{dispatch(s,n,&a).unwrap_or_else(|e|panic!("{n}: {e}"))}
struct Temp(PathBuf);
impl Temp{fn new()->Self{
    // Concurrent tests can observe the same clock tick. Exclusively claim a
    // fresh path even if a previous run left a directory under a reused PID.
    use std::sync::atomic::{AtomicUsize, Ordering};
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    loop {
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        let p = std::env::temp_dir().join(format!("kimo-channel-conform-{}-{id}", std::process::id()));
        match std::fs::create_dir(&p) {
            Ok(()) => return Self(p),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => panic!("could not create fixture directory {}: {e}", p.display()),
        }
    }
}}
impl Drop for Temp{fn drop(&mut self){let _=std::fs::remove_dir_all(&self.0);}}
fn word(i:usize,ch:usize)->i32{((i as i64*13421 + ch as i64*17891 + 2719)%1000003)as i32-500001}
fn chunk(dst:&mut Vec<u8>,id:&[u8;4],data:&[u8]){
    dst.extend(id);dst.extend((data.len()as u32).to_le_bytes());dst.extend(data);if data.len()%2!=0{dst.push(0);}
}
fn source(path:&Path,rf64:bool,kind:u16,bits:u16,nonfinite:bool)->(Vec<u8>,Vec<u8>){
    let mut fmt=vec![];
    fmt.extend(0xfffeu16.to_le_bytes());fmt.extend((CH as u16).to_le_bytes());
    fmt.extend(48000u32.to_le_bytes());let stride=CH*usize::from(bits/8);
    fmt.extend((48000*stride as u32).to_le_bytes());fmt.extend((stride as u16).to_le_bytes());
    fmt.extend(bits.to_le_bytes());fmt.extend(22u16.to_le_bytes());fmt.extend(bits.to_le_bytes());
    fmt.extend(0u32.to_le_bytes());fmt.extend([kind as u8,0,0,0,0,0,16,0,128,0,0,170,0,56,155,113]);
    let mut bext=vec![0u8;602];bext[..17].copy_from_slice(b"Original mic roll");
    bext[338..346].copy_from_slice(&REF.to_le_bytes());bext[346..348].copy_from_slice(&1u16.to_le_bytes());
    let mut data=vec![];
    for i in 0..N{for ch in 0..CH{
        if kind==3{
            let x=if nonfinite&&i==4097&&ch==5{f32::NAN}else{word(i,ch)as f32/8388608.};
            data.extend(x.to_le_bytes());
        }else{
            let v=if bits==16{word(i,ch)/32}else{word(i,ch)};
            data.extend(&v.to_le_bytes()[..usize::from(bits/8)]);
        }
    }}
    let mut body=vec![];chunk(&mut body,b"bext",&bext);
    chunk(&mut body,b"fmt ",&fmt);
    chunk(&mut body,b"iXML",b"<TRACK_LIST>original channel labels kept only in source</TRACK_LIST>");
    if kind==3{chunk(&mut body,b"fact",&(N as u32).to_le_bytes());}
    if rf64{body.extend(b"data");body.extend(u32::MAX.to_le_bytes());body.extend(&data);}
    else{chunk(&mut body,b"data",&data);}
    let mut wav=vec![];
    if rf64{
        wav.extend(b"RF64");wav.extend(u32::MAX.to_le_bytes());wav.extend(b"WAVE");
        let mut ds=vec![];ds.extend((4+36+body.len()as u64).to_le_bytes());
        ds.extend((data.len()as u64).to_le_bytes());ds.extend((N as u64).to_le_bytes());ds.extend(0u32.to_le_bytes());
        chunk(&mut wav,b"ds64",&ds);
    }else{
        wav.extend(b"RIFF");wav.extend((4+body.len()as u32).to_le_bytes());wav.extend(b"WAVE");
    }
    wav.extend(body);
    std::fs::write(path,wav).unwrap();(bext,data)
}
fn output_chunks(path:&Path)->Vec<([u8;4],Vec<u8>)>{
    let b=std::fs::read(path).unwrap();assert_eq!(&b[..4],b"RIFF");
    assert_eq!(u32::from_le_bytes(b[4..8].try_into().unwrap())as usize,b.len()-8);
    let mut out=vec![];let mut pos=12;
    while pos<b.len(){
        let id=b[pos..pos+4].try_into().unwrap();
        let n=u32::from_le_bytes(b[pos+4..pos+8].try_into().unwrap())as usize;
        let v=b[pos+8..pos+8+n].to_vec();out.push((id,v));pos+=8+n+(n&1);
    }
    assert_eq!(pos,b.len());out
}
fn payload(chunks:&[([u8;4],Vec<u8>)])->&[u8]{&chunks.iter().find(|(id,_)|id==b"data").unwrap().1}
fn select(raw:&[u8],width:usize,ord:&[usize])->Vec<u8>{
    let mut out=vec![];
    for frame in raw.chunks_exact(CH*width){for &c in ord{out.extend(&frame[c*width..(c+1)*width]);}}
    out
}
fn asset(s:&mut Session,p:&Path)->String{op(s,"import_media",json!({"path":p}))["asset_id"].as_str().unwrap().into()}
fn pin(s:&mut Session,a:&str){op(s,"pin_original_media",json!({"asset_ids":[a]}));}

#[test]
fn eight_channel_bwf_ordinals_and_native_reimport_are_exact(){
    if std::process::Command::new("ffmpeg").arg("-version").output().is_err(){eprintln!("ffmpeg unavailable: skipped");return;}
    let d=Temp::new();let input=d.0.join("roll.wav");let (bext,raw)=source(&input,false,1,24,false);
    let original=std::fs::read(&input).unwrap();let mut s=Session::new();
    let a=asset(&mut s,&input);pin(&mut s,&a);let snapshot=serde_json::to_vec(&s.project).unwrap();
    let p=d.0.join("boom-lav.wav");
    let r=op(&mut s,"extract_audio_source_channels",json!({"asset_id":a,"channels":[5,2],"path":p}));
    assert_eq!(r["source_channels"],8);assert_eq!(r["source_channel_mask"],0);
    assert_eq!(r["time_reference_samples"],REF);assert_eq!(r["bext_version"],1);assert_eq!(r["sample_frames"],N);assert_eq!(r["encoding"],"pcm_s24le");
    assert_eq!(serde_json::to_vec(&s.project).unwrap(),snapshot);
    assert_eq!(std::fs::read(&input).unwrap(),original);
    assert_eq!(r["source_sha256"],deps::sha256_hex(&original));
    assert_eq!(r["output_sha256"],deps::sha256_hex(&std::fs::read(&p).unwrap()));
    let q=output_chunks(&p);
    assert_eq!(q.iter().find(|(id,_)|id==b"bext").unwrap().1,bext);
    assert!(!q.iter().any(|(id,_)|id==b"iXML"));
    assert!(r["metadata_inventory"].as_array().unwrap().iter().any(|v|v["fourcc"]=="iXML"&&v["disposition"]=="retained_in_pinned_original_only"));
    let expected=select(&raw,3,&[5,2]);assert_eq!(payload(&q),expected);assert_eq!(r["payload_sha256"],deps::sha256_hex(&expected));
    let aa=asset(&mut s,&p);
    op(&mut s,"add_audio_clip",json!({"asset_id":aa,"start":0.,"duration":N as f64/48000.}));
    let pcm=audio::mix_strict(&s.project).unwrap();assert_eq!(pcm.len(),2*N);
    for i in 0..N{
        assert_eq!(pcm[2*i],word(i,5)as f32/8388608.);
        assert_eq!(pcm[2*i+1],word(i,2)as f32/8388608.);
    }
    let p=d.0.join("mono.wav");op(&mut s,"extract_audio_source_channels",json!({"asset_id":a,"channels":[3],"path":p}));
    assert_eq!(payload(&output_chunks(&p)),select(&raw,3,&[3])); // odd data pad
    let p=d.0.join("double.wav");op(&mut s,"extract_audio_source_channels",json!({"asset_id":a,"channels":[7,7],"path":p}));
    assert_eq!(payload(&output_chunks(&p)),select(&raw,3,&[7,7]));
}

#[test]
fn pcm16_rf64_and_pcm32_and_finite_float_words_are_preserved(){
    if std::process::Command::new("ffmpeg").arg("-version").output().is_err(){eprintln!("ffmpeg unavailable: skipped");return;}
    let d=Temp::new();let mut s=Session::new();
    for (name,rf,kind,bits) in [("rf16",true,1,16),("int32",false,1,32),("float32",false,3,32)]{
        let input=d.0.join(format!("{name}.wav"));let (bext,raw)=source(&input,rf,kind,bits,false);
        let a=asset(&mut s,&input);pin(&mut s,&a);let output=d.0.join(format!("{name}-selected.wav"));
        let r=op(&mut s,"extract_audio_source_channels",json!({"asset_id":a,"channels":[6,1],"path":output}));
        assert_eq!(r["source_container"],if rf{"rf64"}else{"riff"});
        assert_eq!(r["output_container"],"riff");
        let chunks=output_chunks(&output);assert_eq!(payload(&chunks),select(&raw,usize::from(bits/8),&[6,1]));
        assert_eq!(chunks.iter().find(|(id,_)|id==b"bext").unwrap().1,bext);
        if kind==3{assert_eq!(chunks.iter().find(|(id,_)|id==b"fact").unwrap().1,(N as u32).to_le_bytes());}
    }
}

#[test]
fn invalid_selection_changed_pinned_source_and_nonfinite_are_atomic(){
    if std::process::Command::new("ffmpeg").arg("-version").output().is_err(){eprintln!("ffmpeg unavailable: skipped");return;}
    let d=Temp::new();let input=d.0.join("roll.wav");source(&input,false,1,24,false);
    let mut s=Session::new();let a=asset(&mut s,&input);let missing=d.0.join("no-output.wav");
    let call=|s:&mut Session,ord:Value,p:&Path|dispatch(s,"extract_audio_source_channels",&json!({"asset_id":a,"channels":ord,"path":p}));
    assert!(call(&mut s,json!([2]),&missing).unwrap_err().contains("pin_original_media"));assert!(!missing.exists());
    pin(&mut s,&a);
    assert!(call(&mut s,json!([8]),&missing).unwrap_err().contains("out of range"));assert!(!missing.exists());
    let old=d.0.join("existing.wav");std::fs::write(&old,b"completed old deliverable").unwrap();
    assert!(call(&mut s,json!([2]),&old).is_err());assert_eq!(std::fs::read(&old).unwrap(),b"completed old deliverable");
    let mut changed=std::fs::read(&input).unwrap();let last=changed.len()-1;changed[last]^=1;std::fs::write(&input,changed).unwrap();
    assert!(call(&mut s,json!([2]),&missing).unwrap_err().contains("full SHA-256"));assert!(!missing.exists());
    let p=d.0.join("float.wav");source(&p,false,3,32,true);let mut s=Session::new();let b=asset(&mut s,&p);pin(&mut s,&b);
    let e=dispatch(&mut s,"extract_audio_source_channels",&json!({"asset_id":b,"channels":[5,2],"path":missing})).unwrap_err();
    assert!(e.contains("nonfinite"),"{e}");assert!(!missing.exists());
    assert!(!std::fs::read_dir(&d.0).unwrap().any(|p|p.unwrap().file_name().to_string_lossy().starts_with(".kimo-render-")));
    // v2 contains programme loudness measurements; a channel subset cannot
    // publish those as unchanged measurements for the new output.
    let p=d.0.join("v2.wav");source(&p,false,1,24,false);
    let mut v2=std::fs::read(&p).unwrap();
    let off=v2.windows(4).position(|x|x==b"bext").unwrap()+8;
    v2[off+346..off+348].copy_from_slice(&2u16.to_le_bytes());
    std::fs::write(&p,&v2).unwrap();
    let c=asset(&mut s,&p);pin(&mut s,&c);
    let e=dispatch(&mut s,"extract_audio_source_channels",&json!({"asset_id":c,"channels":[5,2],"path":missing})).unwrap_err();
    assert!(e.contains("BWF bext v2+"),"{e}");assert!(!missing.exists());
    assert_eq!(std::fs::read(&p).unwrap(),v2);

    // Original source IDs must never be cloned onto a derivative channel
    // asset, even if the selected PCM words and time reference are exact.
    for (name,field,offset) in [("origin-id.wav","OriginatorReference",288usize),("umid.wav","UMID",348usize)]{
        let p=d.0.join(name);source(&p,false,1,24,false);
        let mut original=std::fs::read(&p).unwrap();
        let off=original.windows(4).position(|x|x==b"bext").unwrap()+8;
        original[off+offset]=1;std::fs::write(&p,&original).unwrap();
        let c=asset(&mut s,&p);pin(&mut s,&c);
        let e=dispatch(&mut s,"extract_audio_source_channels",&json!({"asset_id":c,"channels":[5,2],"path":missing})).unwrap_err();
        assert!(e.contains(field),"{e}");assert!(!missing.exists());
        assert_eq!(std::fs::read(&p).unwrap(),original);
    }

}

fn replace_source_bext(path:&Path,bext:&[u8]){
    let original=std::fs::read(path).unwrap();
    assert_eq!(&original[..4],b"RIFF");
    let pos=original.windows(4).position(|x|x==b"bext").unwrap();
    let n=u32::from_le_bytes(original[pos+4..pos+8].try_into().unwrap())as usize;
    let next=pos+8+n+(n&1);
    let mut out=original[..pos].to_vec();chunk(&mut out,b"bext",bext);out.extend(&original[next..]);
    let len=(out.len()-8)as u32;
    out[4..8].copy_from_slice(&len.to_le_bytes());
    std::fs::write(path,out).unwrap();
}
fn identity(reference:&str)->Value{json!({
    "originator":"Synthetic Test Producer",
    "originator_reference":reference,
    "confirm_allocated_unique":true,
    "omit_umid":true
})}
#[test]
fn externally_allocated_v0_derivative_preserves_source_clock_and_pcm(){
    if std::process::Command::new("ffmpeg").arg("-version").output().is_err(){eprintln!("ffmpeg unavailable: skipped");return;}
    let d=Temp::new();let p=d.0.join("identified.wav");let (mut bext,raw)=source(&p,false,1,24,false);
    bext[256..271].copy_from_slice(b"Original roll A");
    bext[288..303].copy_from_slice(b"REC-ORIGINAL-01");
    bext[320..330].copy_from_slice(b"2026-12-27");
    bext[330..338].copy_from_slice(b"06:30:00");
    // Opaque nonzero original UMID; we preserve exact source provenance
    // and do not attempt to parse/validate/generate a material identifier.
    bext[348..380].copy_from_slice(&[6,14,43,52,1,1,1,5,1,1,13,0,19,1,0,1,2,3,5,7,11,13,17,19,23,29,31,37,41,43,47,53]);
    let original_history=b"A=PCM,F=48000,W=24,T=Source multichannel roll\r\n";bext.extend(original_history);
    replace_source_bext(&p,&bext);
    let original=std::fs::read(&p).unwrap();
    let mut s=Session::new();let a=asset(&mut s,&p);pin(&mut s,&a);
    let before=serde_json::to_vec(&s.project).unwrap();let dst=d.0.join("derivative.wav");
    let failed=dispatch(&mut s,"extract_audio_source_channels",&json!({"asset_id":a,"channels":[5,2],"path":dst})).unwrap_err();
    assert!(failed.contains("OriginatorReference"));assert!(!dst.exists());

    // Invalid allocation, reuse (including case-fold alias), ambiguity and
    // accidental UMID omission never publish a derivative or edit state.
    let mut refused=vec![identity("REC-ORIGINAL-01"),identity("rec-original-01"),identity("has space"),
        identity(""),identity("abc\0def"),identity("référence"),identity(&"X".repeat(33))];
    let mut bad=identity("ALLOCATED-NEW-01");bad["confirm_allocated_unique"]=false.into();refused.push(bad);
    let mut bad=identity("ALLOCATED-NEW-01");bad["omit_umid"]=false.into();refused.push(bad);
    let mut bad=identity("ALLOCATED-NEW-01");bad["originator"]=" Leading space".into();refused.push(bad);
    let mut bad=identity("ALLOCATED-NEW-01");bad["originator"]="\u{1}invalid".into();refused.push(bad);
    let mut bad=identity("ALLOCATED-NEW-01");bad["umid"]="invented".into();refused.push(bad);
    for required in ["originator","originator_reference","confirm_allocated_unique","omit_umid"]{
        let mut bad=identity("ALLOCATED-NEW-01");bad.as_object_mut().unwrap().remove(required);refused.push(bad);
    }
    for bad in refused{
        assert!(dispatch(&mut s,"extract_audio_source_channels",&json!({"asset_id":a,"channels":[5,2],"path":dst,"derivative_identity":bad})).is_err(),"{bad}");
        assert!(!dst.exists());assert_eq!(serde_json::to_vec(&s.project).unwrap(),before);
        assert_eq!(std::fs::read(&p).unwrap(),original);
    }

    let id=identity("ALLOCATED-DERIVATIVE-0001");
    let r=op(&mut s,"extract_audio_source_channels",json!({"asset_id":a,"channels":[5,2],"path":dst,"derivative_identity":id}));
    assert_eq!(serde_json::to_vec(&s.project).unwrap(),before);
    assert_eq!(std::fs::read(&p).unwrap(),original);
    assert_eq!(r["source_sha256"],deps::sha256_hex(&original));
    assert_eq!(r["source_bext_sha256"],deps::sha256_hex(&bext));
    assert_eq!(r["source_bext_version"],1);assert_eq!(r["bext_version"],0);
    assert_eq!(r["time_reference_samples"],REF);
    assert_eq!(r["derivative_identity"]["policy"],"externally_allocated_bwf_v0");
    assert_eq!(r["derivative_identity"]["global_uniqueness_verified"],false);
    assert_eq!(r["derivative_identity"]["umid_omitted_by_caller"],true);
    assert_eq!(r["derivative_identity"]["caller_confirmed_unique_allocation"],true);
    let q=output_chunks(&dst);let b=&q.iter().find(|(id,_)|id==b"bext").unwrap().1;
    assert_eq!(&b[..256],&bext[..256]);
    let producer=b"Synthetic Test Producer";
    assert_eq!(&b[256..256+producer.len()],producer);
    assert!(b[256+producer.len()..288].iter().all(|x|*x==0));
    let expected_ref=b"ALLOCATED-DERIVATIVE-0001";
    assert_eq!(&b[288..288+expected_ref.len()],expected_ref);
    assert!(b[288+expected_ref.len()..320].iter().all(|x|*x==0));
    assert_eq!(&b[320..346],&bext[320..346]);
    assert_eq!(&b[346..348],&[0,0]);assert!(b[348..602].iter().all(|x|*x==0));
    assert_eq!(&b[602..602+original_history.len()],original_history);
    let history=b"A=PCM,F=48000,W=24,M=stereo,T=Kimo exact channel selection ordinals 5;2\r\n";
    assert_eq!(&b[602+original_history.len()..],history);
    assert_eq!(r["bext_sha256"],deps::sha256_hex(b));
    assert!(r["metadata_inventory"].as_array().unwrap().iter().any(|v|v["fourcc"]=="bext"&&v["disposition"]=="explicit_derivative_identity_and_history"));
    let expected=select(&raw,3,&[5,2]);assert_eq!(payload(&q),expected);
    assert_eq!(r["payload_sha256"],deps::sha256_hex(&expected));
    let aa=asset(&mut s,&dst);op(&mut s,"add_audio_clip",json!({"asset_id":aa,"start":0.,"duration":N as f64/48000.}));
    let pcm=audio::mix_strict(&s.project).unwrap();assert_eq!(pcm.len(),N*2);
    for i in 0..N{
        assert_eq!(pcm[2*i],word(i,5)as f32/8388608.);
        assert_eq!(pcm[2*i+1],word(i,2)as f32/8388608.);
    }
}

#[test]
fn derivative_metadata_profile_is_fail_closed(){
    if std::process::Command::new("ffmpeg").arg("-version").output().is_err(){eprintln!("ffmpeg unavailable: skipped");return;}
    let d=Temp::new();let mut s=Session::new();
    for (tag,kind,bits,version,why) in [
        ("v2",1,24,2,"v2+"),("pcm32",1,32,1,"PCM16/24"),
        ("history",1,24,1,"CodingHistory"),("reserved",1,24,1,"reserved metadata")
    ]{
        let p=d.0.join(format!("{tag}.wav"));let (mut b,_)=source(&p,false,kind,bits,false);
        b[346..348].copy_from_slice(&(version as u16).to_le_bytes());
        if tag=="history"{b.extend(b"unterminated old line");}
        if tag=="reserved"{b[412]=1;}
        replace_source_bext(&p,&b);
        let original=std::fs::read(&p).unwrap();
        let a=asset(&mut s,&p);pin(&mut s,&a);
        let dst=d.0.join(format!("{tag}-refused.wav"));
        let e=dispatch(&mut s,"extract_audio_source_channels",&json!({
            "asset_id":a,"channels":[5,2],"path":dst,"derivative_identity":identity("ALLOCATED-DERIVATIVE-0002")
        })).unwrap_err();assert!(e.contains(why),"{e}");
        assert!(!dst.exists());assert_eq!(std::fs::read(&p).unwrap(),original);
    }
}

#[test]
fn identified_v0_pcm16_supports_exact_mono_derivative(){
    if std::process::Command::new("ffmpeg").arg("-version").output().is_err(){eprintln!("ffmpeg unavailable: skipped");return;}
    let d=Temp::new();let p=d.0.join("identified-v0.wav");
    let (mut bext,raw)=source(&p,false,1,16,false);
    bext[346..348].fill(0);
    let old_ref=b"ORIGINAL-PCM16";
    bext[288..288+old_ref.len()].copy_from_slice(old_ref);
    replace_source_bext(&p,&bext);
    let original=std::fs::read(&p).unwrap();
    let mut s=Session::new();let a=asset(&mut s,&p);pin(&mut s,&a);
    let dst=d.0.join("mono-v0.wav");
    let r=op(&mut s,"extract_audio_source_channels",json!({
        "asset_id":a,"channels":[3],"path":dst,
        "derivative_identity":identity("ALLOCATED-PCM16-MONO")
    }));
    let q=output_chunks(&dst);let b=&q.iter().find(|(id,_)|id==b"bext").unwrap().1;
    assert_eq!(r["source_bext_version"],0);assert_eq!(r["bext_version"],0);
    assert_eq!(r["time_reference_samples"],REF);
    assert!(r["derivative_identity"]["source_umid_raw_hex"].is_null());
    assert!(b[348..602].iter().all(|x|*x==0));
    assert_eq!(&b[602..],b"A=PCM,F=48000,W=16,M=mono,T=Kimo exact channel selection ordinals 3\r\n");
    assert_eq!(payload(&q),select(&raw,2,&[3]));
    assert_eq!(std::fs::read(&p).unwrap(),original);
}
