//! Production sound-roll channel conform: exact native PCM words, local
//! pinned source identity and bounded streaming. No FFmpeg implicit downmix,
//! resampling, normalization, or reconstructed audio.
use super::kit::*;
use crate::deps::Sha256;
use std::{
    fs::{File,OpenOptions},
    io::{BufReader,BufWriter,Read,Write},
    path::Path,
};
const BLOCK:usize=64*1024;
const META_CAP:u64=1<<20;
const MAX_CHUNKS:usize=1024;
const SR:u32=48000;

fn u16le(b:&[u8])->u16{u16::from_le_bytes(b[..2].try_into().unwrap())}
fn u32le(b:&[u8])->u32{u32::from_le_bytes(b[..4].try_into().unwrap())}
fn u64le(b:&[u8])->u64{u64::from_le_bytes(b[..8].try_into().unwrap())}
fn add(a:u64,b:u64)->Result<u64,String>{a.checked_add(b).ok_or("WAVE size overflow".into())}
fn mul(a:u64,b:u64)->Result<u64,String>{a.checked_mul(b).ok_or("WAVE size overflow".into())}
fn padded(n:u64)->Result<u64,String>{add(n,n&1)}
fn chunk_bytes(n:u64)->Result<u64,String>{add(8,padded(n)?)}
fn fourcc(id:&[u8;4])->String{id.iter().map(|b|if b.is_ascii_graphic()||*b==b' '{char::from(*b)}else{'?'}).collect()}

#[derive(Clone,Copy,Debug)]
struct Format{channels:usize,kind:u16,bits:u16,source_mask:Option<u32>}
impl Format{
    fn sample_bytes(self)->usize{usize::from(self.bits/8)}
    fn stride(self)->usize{self.channels*self.sample_bytes()}
    fn encoding(self)->&'static str{match (self.kind,self.bits){(1,16)=>"pcm_s16le",(1,24)=>"pcm_s24le",(1,32)=>"pcm_s32le",(3,32)=>"pcm_f32le",_=>unreachable!()}}
}
fn parse_format(b:&[u8])->Result<Format,String>{
    if b.len()<16{return Err("truncated WAVE fmt".into());}
    let tag=u16le(b);let channels=usize::from(u16le(&b[2..]));let bits=u16le(&b[14..]);
    if !(1..=32).contains(&channels)||u32le(&b[4..])!=SR{
        return Err("source channel conform requires native 48 kHz, 1..32 positional PCM channels".into());
    }
    let kind=if tag==0xfffe{
        if b.len()!=40||u16le(&b[16..])!=22||u16le(&b[18..])!=bits{
            return Err("unsupported WAVEFORMATEXTENSIBLE valid bits or header length".into());
        }
        let mask=u32le(&b[20..]);
        // Zero is allowed for recorder tracks with no speaker layout.
        // A declared nonzero mask must have one bit per stored ordinal.
        if mask!=0&&mask.count_ones()as usize!=channels{return Err("WAVE channel mask/count mismatch".into());}
        match &b[24..40]{
            [1,0,0,0,0,0,16,0,128,0,0,170,0,56,155,113]=>1,
            [3,0,0,0,0,0,16,0,128,0,0,170,0,56,155,113]=>3,
            _=>return Err("WAVE extensible subtype is not supported linear PCM".into()),
        }
    }else{
        if !(b.len()==16||(b.len()==18&&u16le(&b[16..])==0)){
            return Err("unsupported classic WAVE fmt extension".into());
        }
        tag
    };
    if !matches!((kind,bits),(1,16|24|32)|(3,32)){
        return Err("supported source words are integer PCM16/24/32 or IEEE float32".into());
    }
    let f=Format{channels,kind,bits,source_mask:(tag==0xfffe).then(||u32le(&b[20..]))};
    if usize::from(u16le(&b[12..]))!=f.stride()
        || u32le(&b[8..])!=SR*f.stride()as u32{
        return Err("invalid native WAVE block alignment or byte rate".into());
    }
    Ok(f)
}

// Hash the exact bytes as they are parsed/copied. No separate header parse
// and subsequent data seek that could observe different source revisions.
struct Input{file:BufReader<File>,size:u64,pos:u64,hash:Sha256}
impl Input{
    fn new(path:&Path,expected:u64)->Result<Self,String>{
        // Callers resolve the authorized original to its canonical local
        // path. Reject a swapped final symlink/nonregular entry; on Unix
        // also enforce no-follow/nonblock at open time. The opened handle
        // must still be regular, and its actual stream must match the pin.
        // This is not a race-free walk of every parent path component.
        let initial=std::fs::symlink_metadata(path).map_err(|e|format!("inspect pinned source: {e}"))?;
        if !initial.file_type().is_file()||initial.len()!=expected{return Err("pinned waveform final path is not the expected regular file".into());}
        let mut opts=OpenOptions::new();opts.read(true);
        #[cfg(unix)] {use std::os::unix::fs::OpenOptionsExt;opts.custom_flags(libc::O_NONBLOCK|libc::O_NOFOLLOW);}
        let f=opts.open(path).map_err(|e|format!("open pinned source: {e}"))?;
        let m=f.metadata().map_err(|e|e.to_string())?;
        if !m.is_file()||m.len()!=expected{return Err("pinned waveform byte count or regular-file identity mismatch".into());}
        Ok(Self{file:BufReader::with_capacity(BLOCK,f),size:m.len(),pos:0,hash:Sha256::new()})
    }
    fn take(&mut self,b:&mut[u8])->Result<(),String>{
        let end=add(self.pos,b.len()as u64)?;
        if end>self.size{return Err("truncated WAVE chunk".into());}
        self.file.read_exact(b).map_err(|e|format!("read pinned WAVE: {e}"))?;
        self.hash.update(b);self.pos=end;Ok(())
    }
    fn discard(&mut self,mut n:u64,buf:&mut[u8])->Result<(),String>{
        while n>0{crate::guard::check();let k=n.min(buf.len()as u64)as usize;self.take(&mut buf[..k])?;n-=k as u64;}
        Ok(())
    }
}
#[derive(Clone,Copy)]
struct Ds64{data:u64,samples:u64}
fn ds64(input:&mut Input)->Result<Ds64,String>{
    let mut b=[0u8;36];input.take(&mut b)?;
    if &b[..4]!=b"ds64"||u32le(&b[4..])!=28||u64le(&b[8..])!=input.size-8||u32le(&b[32..])!=0{
        return Err("RF64 requires canonical ds64 with exact RIFF size and no extra size table".into());
    }
    Ok(Ds64{data:u64le(&b[16..]),samples:u64le(&b[24..])})
}
struct Header{bytes:Vec<u8>,total:u64,data:u64,rf64:bool}
fn out_header(f:Format,channels:usize,frames:u64,bext:Option<&[u8]>)->Result<Header,String>{
    let data=mul(frames,(channels*f.sample_bytes())as u64)?;
    let fmt_size=if f.kind==3{18}else{16};
    let mut riff=add(12,chunk_bytes(fmt_size)?)?;
    if let Some(b)=bext{riff=add(riff,chunk_bytes(b.len()as u64)?)?;}
    if f.kind==3{riff=add(riff,12)?;} // fact chunk
    riff=add(riff,chunk_bytes(data)?)?;
    let rf64=riff-8>u32::MAX as u64||data>u32::MAX as u64;
    let total=if rf64{add(riff,36)?}else{riff};
    let mut h=Vec::new();
    h.extend(if rf64{b"RF64"}else{b"RIFF"});
    h.extend((if rf64{u32::MAX}else{(total-8)as u32}).to_le_bytes());h.extend(b"WAVE");
    if rf64{
        h.extend(b"ds64");h.extend(28u32.to_le_bytes());h.extend((total-8).to_le_bytes());
        h.extend(data.to_le_bytes());h.extend(frames.to_le_bytes());h.extend(0u32.to_le_bytes());
    }
    h.extend(b"fmt ");h.extend((fmt_size as u32).to_le_bytes());h.extend(f.kind.to_le_bytes());
    h.extend((channels as u16).to_le_bytes());h.extend(SR.to_le_bytes());
    h.extend((SR*(channels*f.sample_bytes())as u32).to_le_bytes());
    h.extend(((channels*f.sample_bytes())as u16).to_le_bytes());h.extend(f.bits.to_le_bytes());
    if f.kind==3{h.extend(0u16.to_le_bytes());}
    // Preserve the recorder's original BWF origin/time reference and
    // coding history bytes. Source-only iXML/track labels are NOT copied
    // blindly to an output with newly selected channel ordinals.
    if let Some(b)=bext{
        h.extend(b"bext");h.extend((b.len()as u32).to_le_bytes());h.extend(b);
        if b.len()%2!=0{h.push(0);}
    }
    if f.kind==3{
        h.extend(b"fact");h.extend(4u32.to_le_bytes());h.extend((frames.min(u32::MAX as u64)as u32).to_le_bytes());
    }
    h.extend(b"data");h.extend((if rf64{u32::MAX}else{data as u32}).to_le_bytes());
    if add(h.len()as u64,padded(data)?)?!=total{return Err("internal WAVE length plan mismatch".into());}
    Ok(Header{bytes:h,total,data,rf64})
}
struct Written{frames:u64,format:Format,header:Header,payload_sha256:String,file_sha256:String}
fn copy_words(
    input:&mut Input,draft:&Path,f:Format,frames:u64,selected:&[usize],
    bext:Option<&[u8]>,max_bytes:u64,buf:&mut[u8]
)->Result<Written,String>{
    let h=out_header(f,selected.len(),frames,bext)?;
    if h.total>max_bytes{return Err(format!("selected PCM output needs {} bytes, above explicit output cap {max_bytes}",h.total));}
    let file=OpenOptions::new().write(true).create_new(true).open(draft).map_err(|e|format!("create staged PCM: {e}"))?;
    let mut out=BufWriter::with_capacity(BLOCK,file);let mut payload=Sha256::new();let mut all=Sha256::new();
    out.write_all(&h.bytes).map_err(|e|e.to_string())?;all.update(&h.bytes);
    let width=f.sample_bytes();let stride=f.stride();let block_frames=buf.len()/stride;
    let mut words=Vec::with_capacity(block_frames*selected.len()*width);
    let mut remain=frames;
    while remain>0{
        crate::guard::check();let n=remain.min(block_frames as u64)as usize;
        let raw=&mut buf[..n*stride];input.take(raw)?;words.clear();
        for frame in raw.chunks_exact(stride){
            for &ch in selected{
                let b=&frame[ch*width..(ch+1)*width];
                if f.kind==3&&!f32::from_le_bytes(b.try_into().unwrap()).is_finite(){
                    return Err("selected float32 PCM contains nonfinite samples".into());
                }
                words.extend(b);
            }
        }
        out.write_all(&words).map_err(|e|e.to_string())?;payload.update(&words);all.update(&words);
        remain-=n as u64;
    }
    if h.data&1!=0{out.write_all(&[0]).map_err(|e|e.to_string())?;all.update(&[0]);}
    out.flush().map_err(|e|e.to_string())?;out.get_ref().sync_all().map_err(|e|e.to_string())?;
    Ok(Written{frames,format:f,header:h,payload_sha256:payload.finish_hex(),file_sha256:all.finish_hex()})
}
/// Caller-controlled BWF v0 derivative identity. Tech 3285 permits an
/// unambiguous reference allocated by the originating organisation. We do
/// not mint fictional R099 facility/recorder codes or SMPTE UMIDs.
struct Identity<'a>{originator:&'a str,reference:&'a str}
fn parse_identity(a:&Value)->Result<Option<Identity<'_>>,String>{
    let Some(v)=a.get("derivative_identity") else{return Ok(None)};
    let o=v.as_object().ok_or("derivative_identity must be an object")?;
    if o.keys().any(|k|!matches!(k.as_str(),"originator"|"originator_reference"|"confirm_allocated_unique"|"omit_umid")){
        return Err("unknown derivative_identity field".into());
    }
    if v["confirm_allocated_unique"].as_bool()!=Some(true)||v["omit_umid"].as_bool()!=Some(true){
        return Err("derivative_identity requires confirmed external unique allocation and explicit omit_umid:true for BWF version 0".into());
    }
    let originator=v["originator"].as_str().ok_or("derivative originator must be supplied")?;
    let reference=v["originator_reference"].as_str().ok_or("derivative originator_reference must be supplied")?;
    if !(1..=32).contains(&originator.len())||originator.trim()!=originator||!originator.bytes().all(|b|(0x20..=0x7e).contains(&b)){
        return Err("derivative originator needs 1..32 printable ASCII bytes without edge spaces".into());
    }
    // This first profile deliberately takes graphic ASCII references only;
    // avoid whitespace ambiguity in asset databases.
    if !(1..=32).contains(&reference.len())||!reference.bytes().all(|b|b.is_ascii_graphic()){
        return Err("derivative originator_reference needs 1..32 non-space printable ASCII bytes".into());
    }
    Ok(Some(Identity{originator,reference}))
}
fn field_hex(b:&[u8])->String{b.iter().map(|v|format!("{v:02x}")).collect()}
struct Derivative{bext:Vec<u8>,provenance:Value}
fn derivative_bext(source:&[u8],f:Format,selected:&[usize],id:&Identity)->Result<Derivative,String>{
    if !matches!((f.kind,f.bits),(1,16|24)){
        return Err("explicit BWF derivative identity currently supports integer PCM16/24 only (R098 coding-history profile)".into());
    }
    if source.len()<602||u16le(&source[346..348])>1{return Err("BWF derivative identity requires a v0/v1 bext source".into());}
    let version=u16le(&source[346..348]);
    let src_ref=&source[288..320];
    let before_nul=src_ref.iter().position(|&b|b==0).unwrap_or(src_ref.len());
    let mut old=&src_ref[..before_nul];
    while old.last()==Some(&b' '){old=&old[..old.len()-1];}
    if old.eq_ignore_ascii_case(id.reference.as_bytes()){
        return Err("derivative OriginatorReference reuses the original source identity".into());
    }
    // v0 reserves all 254 bytes; v1 reserves the bytes after the UMID.
    // Do not clear unknown nonzero reserved extensions or manufacture
    // an updated material/instance number.
    let reserved=if version==0{348}else{412};
    if source[reserved..602].iter().any(|&b|b!=0){
        return Err("derivative identity refuses unknown nonzero BWF reserved metadata".into());
    }
    let history=&source[602..];
    // Preserve only an appendable ASCII CRLF history. No stripping or
    // replacing part of a malformed source history.
    let mut i=0;
    while i<history.len(){
        if history[i]==b'\r'&&history.get(i+1)==Some(&b'\n'){i+=2;}
        else if (0x20..=0x7e).contains(&history[i]){i+=1;}
        else{return Err("source BWF CodingHistory is not printable ASCII CRLF rows".into());}
    }
    if !history.is_empty()&&!history.ends_with(b"\r\n"){
        return Err("source BWF CodingHistory must end in CRLF to append derivative provenance".into());
    }
    let ordinals=selected.iter().map(usize::to_string).collect::<Vec<_>>().join(";");
    let mode=if selected.len()==1{"mono"}else{"stereo"};
    // R098: PCM has no B= field. Use the admitted word length and native
    // rate; free T= text contains no comma (row separator).
    let row=format!("A=PCM,F=48000,W={},M={mode},T=Kimo exact channel selection ordinals {ordinals}\r\n",f.bits);
    let total=source.len().checked_add(row.len()).ok_or("derivative bext length overflow")?;
    if total as u64>META_CAP{return Err("derivative BWF CodingHistory exceeds metadata cap".into());}
    let mut dest=source.to_vec();
    dest[256..288].fill(0);dest[256..256+id.originator.len()].copy_from_slice(id.originator.as_bytes());
    dest[288..320].fill(0);dest[288..288+id.reference.len()].copy_from_slice(id.reference.as_bytes());
    dest[346..348].copy_from_slice(&0u16.to_le_bytes());dest[348..602].fill(0);
    dest.extend(row.as_bytes());
    Ok(Derivative{bext:dest,provenance:json!({
        "policy":"externally_allocated_bwf_v0","originator":id.originator,"originator_reference":id.reference,
        "caller_confirmed_unique_allocation":true,"global_uniqueness_verified":false,"umid_omitted_by_caller":true,
        "source_originator_raw_hex":field_hex(&source[256..288]),"source_originator_reference_raw_hex":field_hex(src_ref),
        "source_umid_raw_hex":(version==1).then(||field_hex(&source[348..412])),
        "appended_coding_history":row
    })})
}

fn extract(source:&Path,pin:&crate::media_pins::Pin,draft:&Path,selected:&[usize],max_bytes:u64,identity:Option<&Identity>)->Result<Value,String>{
    if !(1..=2).contains(&selected.len()){return Err("one or two native channel ordinals required".into());}
    const WORKING_PREFLIGHT_BYTES:usize=8<<20;
    crate::guard::reserve(WORKING_PREFLIGHT_BYTES);
    let stamp=crate::proxy::stamp(source)?;
    let mut input=Input::new(source,pin.bytes)?;
    let mut h=[0u8;12];input.take(&mut h)?;
    if &h[8..]!=b"WAVE"{return Err("source is not actual RIFF/RF64 WAVE".into());}
    let ds=match &h[..4]{
        b"RIFF" if u32le(&h[4..])as u64==input.size-8=>None,
        b"RF64" if u32le(&h[4..])==u32::MAX=>Some(ds64(&mut input)?),
        _=>return Err("invalid RIFF/RF64 declared byte count".into()),
    };
    let mut fmt=None;let mut bext:Option<Vec<u8>>=None;let mut fact=None;
    let mut derivative:Option<Derivative>=None;
    let mut written:Option<Written>=None;let mut chunks=vec![];
    if ds.is_some(){chunks.push(json!({"fourcc":"ds64","offset_after_header":20,"bytes":28,"disposition":"regenerated_if_rf64"}));}let mut buf=vec![0u8;BLOCK];
    while input.pos<input.size{
        crate::guard::check();
        if chunks.len()==MAX_CHUNKS{return Err("too many WAVE chunks for bounded metadata inventory".into());}
        let mut ch=[0u8;8];input.take(&mut ch)?;let id:[u8;4]=ch[..4].try_into().unwrap();
        let n32=u32le(&ch[4..]);
        let n=if &id==b"data"&&ds.is_some(){
            if n32!=u32::MAX{return Err("RF64 data needs the size sentinel".into());}
            ds.unwrap().data
        }else{
            if n32==u32::MAX{return Err("unsupported WAVE extended chunk size".into());}
            u64::from(n32)
        };
        if add(input.pos,padded(n)?)?>input.size{return Err("declared WAVE chunk extends past actual source bytes".into());}
        let disposition=match &id{
            b"fmt "=>{
                if fmt.is_some()||written.is_some()||!(n==16||n==18||n==40){return Err("duplicate/late/unsupported WAVE fmt".into());}
                let mut b=vec![0u8;n as usize];input.take(&mut b)?;fmt=Some(parse_format(&b)?);"rewritten_for_selected_channels"
            }
            b"bext"=>{
                if bext.is_some()||written.is_some()||!(602..=META_CAP).contains(&n){return Err("duplicate, late or oversized/invalid BWF bext".into());}
                let mut b=vec![0u8;n as usize];input.take(&mut b)?;
                // EBU Tech 3285 v2 adds programme loudness fields. A raw
                // microphone subset changes that measured programme;
                // carrying the measurements verbatim would be false.
                // Preserve v0/v1 bytes exactly and leave v2+ untouched.
                let version=u16le(&b[346..348]);
                if version>1{return Err("BWF bext v2+ may contain source-programme loudness metadata; channel extraction admits v0/v1 only to avoid stale measurements".into());}
                // EBU Tech 3285 / R099: OriginatorReference identifies
                // the original sound file and v1 UMID the source material.
                // A channel-derived file is not that original. Do not
                // publish duplicate unique identities or invent a new ID.
                if identity.is_none()&&b[288..320].iter().any(|&v|v!=0&&v!=b' '){
                    return Err("BWF OriginatorReference is nonblank; derivative channel identity must be assigned explicitly before extraction".into());
                }
                if identity.is_none()&&version==1&&b[348..412].iter().any(|&v|v!=0){
                    return Err("BWF v1 UMID is nonzero; derivative channel identity must be assigned explicitly before extraction".into());
                }
                bext=Some(b);if identity.is_some(){"explicit_derivative_identity_and_history"}else{"copied_byte_exact"}
            }
            b"fact"=>{
                if fact.is_some()||n!=4{return Err("duplicate or unsupported WAVE fact chunk".into());}
                let mut b=[0u8;4];input.take(&mut b)?;fact=Some(u32le(&b));"regenerated_if_float"
            }
            b"data"=>{
                if written.is_some(){return Err("multiple WAVE data chunks unsupported".into());}
                let f=fmt.ok_or("WAVE fmt must precede data")?;
                if selected.iter().any(|&i|i>=f.channels){return Err(format!("native source channel ordinal out of range: {} channels",f.channels));}
                if n==0||n%f.stride()as u64!=0{return Err("WAVE data does not contain whole nonempty sample frames".into());}
                let frames=n/f.stride()as u64;
                if ds.is_some_and(|x|x.samples!=frames){return Err("RF64 declared sample count differs from actual PCM frames".into());}
                if let Some(id)=identity{
                    derivative=Some(derivative_bext(bext.as_deref().ok_or("explicit derivative_identity needs original BWF bext")?,f,selected,id)?);
                }
                let emitted=derivative.as_ref().map(|d|d.bext.as_slice()).or(bext.as_deref());
                written=Some(copy_words(&mut input,draft,f,frames,selected,emitted,max_bytes,&mut buf)?);
                "selected_native_words"
            }
            b"ds64"=>return Err("unexpected additional ds64 chunk".into()),
            _=>{input.discard(n,&mut buf)?;"retained_in_pinned_original_only"}
        };
        if n&1!=0{let mut pad=[0u8;1];input.take(&mut pad)?;}
        chunks.push(json!({"fourcc":fourcc(&id),"id_bytes":id,"offset_after_header":input.pos-padded(n)?,"bytes":n,"disposition":disposition}));
    }
    let w=written.ok_or("WAVE data chunk missing")?;
    if fact.is_some_and(|v| u64::from(v)!=w.frames && !(ds.is_some()&&v==u32::MAX&&w.frames>=u32::MAX as u64)){
        return Err("WAVE fact count differs from actual PCM frames".into());
    }
    let hash=input.hash.finish_hex();
    if hash!=pin.sha256||crate::proxy::stamp(source)?!=stamp||
        !std::fs::symlink_metadata(source).map_err(|e|e.to_string())?.file_type().is_file(){
        return Err("pinned original full SHA-256 or file identity changed during channel extraction".into());
    }
    // Re-read the actual staged output to verify its complete published
    // header/payload, not just the bytes we intended to write.
    let actual=crate::proxy::fingerprint(draft)?;
    if actual.sha256!=w.file_sha256||actual.stamp.bytes!=w.header.total{
        return Err("staged selected-channel WAVE failed independent byte verification".into());
    }
    let time_ref=bext.as_ref().map(|b|u64le(&b[338..346]));
    let emitted=derivative.as_ref().map(|d|d.bext.as_slice()).or(bext.as_deref());
    let identity_provenance=derivative.as_ref().map(|d|d.provenance.clone());
    Ok(json!({"source_sha256":hash,"source_bytes":pin.bytes,"source_channels":w.format.channels,
        "output_channels":selected.len(),"ordinals":selected,"sample_rate":SR,"source_channel_mask":w.format.source_mask,
        "encoding":w.format.encoding(),"bits_per_sample":w.format.bits,
        "source_container":if ds.is_some(){"rf64"}else{"riff"},"output_container":if w.header.rf64{"rf64"}else{"riff"},
        "sample_frames":w.frames,"source_start_sample":0,"source_end_sample":w.frames,
        "time_reference_samples":time_ref,"bext_version":emitted.map(|b|u16le(&b[346..348])),"bext_sha256":emitted.map(crate::deps::sha256_hex),
        "source_bext_version":bext.as_ref().map(|b|u16le(&b[346..348])),"source_bext_sha256":bext.as_ref().map(|b|crate::deps::sha256_hex(b)),
        "derivative_identity":identity_provenance,
        "payload_sha256":w.payload_sha256,"output_sha256":actual.sha256,"output_bytes":w.header.total,
        "metadata_inventory":chunks,"working_memory_preflight_bytes":WORKING_PREFLIGHT_BYTES,"original_unchanged":true,"resampled":false,"mixed":false,
        "note":if identity.is_some(){"Raw PCM words preserved; explicit externally allocated BWF v0 derivative metadata and coding-history row replace original identifiers, with no UMID and no global uniqueness claim. Original BWF metadata remains in pinned source."}else{"Preserves raw selected PCM words and complete BWF v0/v1 bext with no unique original-source IDs; copied coding history is source provenance, selection provenance is this receipt. Other source-only chunks remain in exact pinned original. Output channel positions are mono or left/right, not inferred speaker/microphone assignments. Existing float32 timeline may not retain all integer32 low bits."}}))
}


/// Read exact native ordinal windows for clock metrology. Reuse the
/// canonical RIFF/RF64 PCM input contract, but never write, interpret
/// BWF time reference as a record clock, or duplicate metadata. One
/// sequential verified byte stream hashes the full original, including
/// skipped audio/ancillary bytes, and retains only bounded windows.
pub(super) struct NativeWindows{
    pub(super) windows:Vec<Vec<f32>>,
    pub(super) channels:usize,
    pub(super) frames:u64,
    pub(super) encoding:&'static str,
    pub(super) container:&'static str,
    pub(super) sha256:String,
}
fn native_sample(f:Format,b:&[u8])->Result<f32,String>{
    let x=match(f.kind,f.bits){
        (1,16)=>i16::from_le_bytes(b.try_into().unwrap())as f32/32768.,
        (1,24)=>{
            let sign=if b[2]&0x80!=0{255}else{0};
            i32::from_le_bytes([b[0],b[1],b[2],sign])as f32/8388608.
        }
        (1,32)=>i32::from_le_bytes(b.try_into().unwrap())as f32/2147483648.,
        (3,32)=>f32::from_le_bytes(b.try_into().unwrap()),
        _=>return Err("unsupported native sample word".into()),
    };
    if !x.is_finite(){return Err("nonfinite selected source PCM word".into());}
    Ok(x)
}
// Shared one-pass exact native PCM scanner. Consumers see only selected
// ordinal words from explicit admitted ranges; all source bytes (including
// skipped words and metadata) still participate in the original pin hash.
pub(super) struct NativePcmInfo{
    pub(super) channels:usize,
    pub(super) frames:u64,
    pub(super) encoding:&'static str,
    pub(super) container:&'static str,
    pub(super) sha256:String,
    pub(super) chunks:Vec<([u8;4],u64)>,
}
fn scan_pinned_pcm_ranges<F>(source:&Path,pin:&crate::media_pins::Pin,channel:usize,ranges:&[std::ops::Range<u64>],mut consume:F)->Result<NativePcmInfo,String>
where F:FnMut(usize,u64,Format,&[u8])->Result<(),String>{
    if !(1..=8).contains(&ranges.len())||ranges.iter().any(|r|r.start>=r.end)||ranges.windows(2).any(|w|w[0].end>w[1].start){
        return Err("native PCM scan requires positive ordered nonoverlapping intervals".into());
    }
    let stamp=crate::proxy::stamp(source)?;
    let mut input=Input::new(source,pin.bytes)?;
    let mut h=[0u8;12];input.take(&mut h)?;
    if &h[8..]!=b"WAVE"{return Err("clock measurement requires actual native PCM WAVE/RF64".into());}
    let ds=match &h[..4]{
        b"RIFF" if u32le(&h[4..])as u64==input.size-8=>None,
        b"RF64" if u32le(&h[4..])==u32::MAX=>Some(ds64(&mut input)?),
        _=>return Err("invalid RIFF/RF64 declared byte count".into()),
    };
    let mut fmt=None;let mut data_frames=None;let mut fact=None;
    let mut buf=vec![0u8;BLOCK];
    let mut chunks=Vec::new();
    if ds.is_some(){chunks.push((*b"ds64",28));}
    while input.pos<input.size{
        crate::guard::check();
        if chunks.len()>=MAX_CHUNKS{return Err("too many native WAVE chunks".into());}
        let mut ch=[0u8;8];input.take(&mut ch)?;let id=&ch[..4];
        let n32=u32le(&ch[4..]);
        let n=if id==b"data"&&ds.is_some(){
            if n32!=u32::MAX{return Err("RF64 data needs the size sentinel".into());}ds.unwrap().data
        }else{
            if n32==u32::MAX{return Err("unsupported WAVE extended chunk size".into());}u64::from(n32)
        };
        if add(input.pos,padded(n)?)?>input.size{return Err("declared WAVE chunk extends beyond source".into());}
        chunks.push((id.try_into().unwrap(),n));
        match id{
            b"fmt "=>{
                if fmt.is_some()||data_frames.is_some()||!(n==16||n==18||n==40){return Err("duplicate/late/unsupported WAVE fmt".into());}
                let mut b=vec![0u8;n as usize];input.take(&mut b)?;fmt=Some(parse_format(&b)?);
            }
            b"fact"=>{
                if fact.is_some()||n!=4{return Err("duplicate or unsupported WAVE fact chunk".into());}
                let mut b=[0u8;4];input.take(&mut b)?;fact=Some(u32le(&b));
            }
            b"data"=>{
                if data_frames.is_some(){return Err("multiple WAVE data chunks unsupported".into());}
                let f=fmt.ok_or("WAVE fmt must precede data")?;
                if channel>=f.channels{return Err(format!("native source channel ordinal out of range: {} channels",f.channels));}
                let stride=f.stride();
                if n==0||n%stride as u64!=0{return Err("WAVE data does not contain whole nonempty sample frames".into());}
                let frames=n/stride as u64;
                if ds.is_some_and(|v|v.samples!=frames){return Err("RF64 declared sample count differs from actual PCM frames".into());}
                if ranges.last().is_some_and(|r|r.end>frames){return Err("native PCM interval exceeds actual source; no edge padding".into());}
                let mut at=0u64;
                for (index,r) in ranges.iter().enumerate(){
                    input.discard(mul(r.start-at,stride as u64)?,&mut buf)?;
                    let mut pos=r.start;
                    while pos<r.end{
                        crate::guard::check();
                        let take=(r.end-pos).min((buf.len()/stride)as u64)as usize;
                        let raw=&mut buf[..take*stride];
                        input.take(raw)?;
                        consume(index,pos,f,raw)?;
                        pos+=take as u64;
                    }
                    at=r.end;
                }
                input.discard(mul(frames-at,stride as u64)?,&mut buf)?;
                data_frames=Some(frames);
            }
            b"ds64"=>return Err("unexpected additional RF64 ds64 chunk".into()),
            _=>input.discard(n,&mut buf)?,
        }
        if n&1!=0{let mut pad=[0u8;1];input.take(&mut pad)?;}
    }
    let frames=data_frames.ok_or("WAVE data chunk missing")?;
    let f=fmt.ok_or("WAVE fmt missing")?;
    if fact.is_some_and(|v|u64::from(v)!=frames&&!(ds.is_some()&&v==u32::MAX&&frames>=u32::MAX as u64)){
        return Err("WAVE fact count differs from actual PCM frames".into());
    }
    let hash=input.hash.finish_hex();
    if hash!=pin.sha256||crate::proxy::stamp(source)?!=stamp||
        !std::fs::symlink_metadata(source).map_err(|e|e.to_string())?.file_type().is_file(){
        return Err("pinned original full SHA-256 or file identity changed during native window read".into());
    }
    Ok(NativePcmInfo{channels:f.channels,frames,encoding:f.encoding(),container:if ds.is_some(){"rf64"}else{"riff"},sha256:hash,chunks})
}


pub(super) fn read_pinned_pcm_windows(source:&Path,pin:&crate::media_pins::Pin,channel:usize,ranges:&[std::ops::Range<u64>])->Result<NativeWindows,String>{
    if !(1..=8).contains(&ranges.len())||ranges.windows(2).any(|w|w[0].end>w[1].start){
        return Err("clock measurement needs 1..8 ordered nonoverlapping source windows".into())
    }
    let mut total=0usize;
    for r in ranges{
        let n=r.end.checked_sub(r.start).and_then(|n|usize::try_from(n).ok()).filter(|&n|(24000..=96000).contains(&n))
            .ok_or("clock measurement window must contain 24000..96000 native samples")?;
        total=total.checked_add(n).ok_or("native window size overflow")?;
    }
    crate::audio::reserve_audio(total.checked_mul(4).and_then(|v|v.checked_add(BLOCK*3+65536)).ok_or("native window memory overflow")?).map_err(|e|e.to_string())?;
    let mut windows=ranges.iter().map(|r|Vec::with_capacity((r.end-r.start)as usize)).collect::<Vec<_>>();
    let info=scan_pinned_pcm_ranges(source,pin,channel,ranges,|index,_pos,f,raw|{
        let width=f.sample_bytes();let offset=channel*width;
        for frame in raw.chunks_exact(f.stride()){
            windows[index].push(native_sample(f,&frame[offset..offset+width])?);
        }
        Ok(())
    })?;
    if windows.iter().zip(ranges).any(|(x,r)|x.len()as u64!=r.end-r.start){return Err("native window read incomplete".into());}
    Ok(NativeWindows{windows,channels:info.channels,frames:info.frames,encoding:info.encoding,container:info.container,sha256:info.sha256})
}

// The derivative uses a fixed 97-sample ring and explicitly decoded f64
// source words (integer PCM32 does not lose its low bits before filtering).
fn native_sample_f64(f:Format,b:&[u8])->Result<f64,String>{
    let x=match(f.kind,f.bits){
        (1,16)=>i16::from_le_bytes(b.try_into().unwrap())as f64/32768.,
        (1,24)=>{
            let sign=if b[2]&0x80!=0{255}else{0};
            i32::from_le_bytes([b[0],b[1],b[2],sign])as f64/8388608.
        }
        (1,32)=>i32::from_le_bytes(b.try_into().unwrap())as f64/2147483648.,
        (3,32)=>f64::from(f32::from_le_bytes(b.try_into().unwrap())),
        _=>return Err("unsupported native sample word".into()),
    };
    if !x.is_finite(){return Err("nonfinite selected source PCM word".into());}
    Ok(x)
}
pub(super) fn visit_pinned_pcm_interval<F>(source:&Path,pin:&crate::media_pins::Pin,channel:usize,range:std::ops::Range<u64>,mut consume:F)->Result<NativePcmInfo,String>
where F:FnMut(u64,f64)->Result<(),String>{
    crate::audio::reserve_audio(BLOCK*3+65536).map_err(|e|e.to_string())?;
    scan_pinned_pcm_ranges(source,pin,channel,&[range],|_,pos,f,raw|{
        let width=f.sample_bytes();let offset=channel*width;
        for(i,frame)in raw.chunks_exact(f.stride()).enumerate(){
            consume(pos+i as u64,native_sample_f64(f,&frame[offset..offset+width])?)?;
        }
        Ok(())
    })
}
pub(super) fn mono_float_header(frames:u64)->Result<Vec<u8>,String>{
    let f=Format{channels:1,kind:3,bits:32,source_mask:None};
    Ok(out_header(f,1,frames,None)?.bytes)
}

fn run(ss:&mut Session,a:&Value)->Result<Value,String>{
    let asset=str_arg(a,"asset_id")?;
    let identity=parse_identity(a)?;
    crate::media_pins::validate(&ss.project)?;
    let pin=ss.project.editorial.pinned_media.get(asset).ok_or("pin_original_media is required before channel extraction")?;
    if !matches!(pin.extension.as_str(),"wav"|"wave"){return Err("native channel extraction currently admits actual 48 kHz PCM WAVE/BWF/RF64 only".into());}
    let original=ss.project.assets.get(asset).ok_or("pinned waveform asset missing")?;
    let source=crate::media_pins::resolved_original(&ss.project,original)?;
    let selected=a["channels"].as_array().filter(|v|(1..=2).contains(&v.len())).ok_or("select one mono ordinal or two stereo ordinals")?
        .iter().map(|v|v.as_u64().filter(|i|*i<32).map(|i|i as usize).ok_or("channels must be zero-based integer ordinals 0..31")).collect::<Result<Vec<_>,_>>()?;
    let path=str_arg(a,"path")?;
    if !Path::new(path).extension().and_then(|v|v.to_str()).is_some_and(|v|v.eq_ignore_ascii_case("wav")||v.eq_ignore_ascii_case("wave")){
        return Err("selected channel output must use a .wav or .wave path".into());
    }
    let mib=a.get("max_output_mib").map(|v|v.as_u64().filter(|n|(1..=32768).contains(n)).ok_or("max_output_mib must be integer 1..32768")).transpose()?.unwrap_or(8192);
    let mut r=crate::render::staged_output::publish_new(path,|draft|extract(&source,pin,Path::new(draft),&selected,mib<<20,identity.as_ref()))?;
    r["path"]=json!(path);r["asset_id"]=json!(asset);Ok(r)
}
pub fn commands()->Vec<Command>{vec![Command{name:"extract_audio_source_channels",mutates:false,
    description:"Print exact selected native 48 kHz microphone channels from pinned PCM WAVE/BWF/RF64 to mono or stereo WAVE. Zero-based ordinals; explicit pair or one channel. PCM16/24/32 or finite float32; BWF v0/v1 bext/time reference preserved for blank IDs, or explicit externally allocated v0 derivative identity for PCM16/24; v2+ refuses. Original retained; bounded streaming, independently hashed, no overwrite or resampling.",
    schema:obj(vec![("asset_id",s("pinned original local waveform asset")),("channels",json!({"type":"array","minItems":1,"maxItems":2,"items":{"type":"integer","minimum":0,"maximum":31},"description":"Output mono or L/R order. Duplicate an ordinal explicitly to route it to both stereo sides."})),("path",s("new local .wav path; destination must not exist")),("max_output_mib",json!({"type":"integer","minimum":1,"maximum":32768,"default":8192})),
        ("derivative_identity",json!({"type":"object","description":"Opt-in BWF v0 derivative for identified PCM16/24 v0/v1 rolls. Caller supplies actual producer and distinct externally allocated unique reference; explicitly omit UMID. No generated USID/UMID or global uniqueness claim.","properties":{
            "originator":{"type":"string","minLength":1,"maxLength":32},
            "originator_reference":{"type":"string","minLength":1,"maxLength":32},
            "confirm_allocated_unique":{"type":"boolean","const":true},
            "omit_umid":{"type":"boolean","const":true}
        },"required":["originator","originator_reference","confirm_allocated_unique","omit_umid"],"additionalProperties":false}))],&["asset_id","channels","path"]),run}]}

#[cfg(test)]
mod tests{
    use super::*;
    #[test]
    fn native_output_header_two_hour_and_rf64_size_plan(){
        let f=Format{channels:8,kind:1,bits:32,source_mask:Some(0)};
        let two=out_header(f,2,2*3600*48000,None).unwrap();
        assert!(!two.rf64);assert_eq!(two.data,2*3600*48000*8);
        assert_eq!(u64::from(u32le(&two.bytes[4..])),two.total-8);
        let four=out_header(f,2,4*3600*48000,None).unwrap();
        assert!(four.rf64);assert_eq!(&four.bytes[..4],b"RF64");
        assert_eq!(u64le(&four.bytes[20..]),four.total-8);
        assert_eq!(u64le(&four.bytes[28..]),four.data);
        assert_eq!(u64le(&four.bytes[36..]),4*3600*48000);
        // Both use constant-size headers and the same fixed source chunk
        // buffer; no benchmark claim of an actual multi-GiB transfer.
        assert!(four.bytes.len()<96&&two.bytes.len()<96);
    }
    #[test]
    fn cap_and_invalid_chunk_size_refuse_before_output(){
        let dir=std::env::temp_dir().join(format!("kimo-channel-unit-{}-{}",std::process::id(),std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
        std::fs::create_dir(&dir).unwrap();
        struct Clean(std::path::PathBuf);
        impl Drop for Clean{fn drop(&mut self){let _=std::fs::remove_dir_all(&self.0);}}
        let _clean=Clean(dir.clone());
        let f=Format{channels:8,kind:1,bits:16,source_mask:None};
        let h=out_header(f,8,4,None).unwrap();
        let mut bytes=h.bytes;bytes.extend(vec![0u8;h.data as usize]);
        let src=dir.join("src.wav");let dst=dir.join("dst.wav");
        std::fs::write(&src,&bytes).unwrap();
        let pin_for=|bytes:&[u8]|crate::media_pins::Pin{sha256:crate::deps::sha256_hex(bytes),bytes:bytes.len()as u64,extension:"wav".into(),width:0,height:0,duration:4./48000.,fps:0.};
        let e=extract(&src,&pin_for(&bytes),&dst,&[1,5],1,None).unwrap_err();
        assert!(e.contains("output cap"),"{e}");assert!(!dst.exists());
        // Maintain overall RIFF count but deliberately declare a data
        // chunk extending beyond actual source bytes.
        let data=bytes.windows(4).position(|b|b==b"data").unwrap();
        bytes[data+4..data+8].copy_from_slice(&u32::MAX.to_le_bytes());
        std::fs::write(&src,&bytes).unwrap();
        assert!(extract(&src,&pin_for(&bytes),&dst,&[1,5],1<<20,None).is_err());
        assert!(!dst.exists());
    }

    #[test]
    fn opened_source_must_be_regular_not_final_component_symlink(){
        let dir=std::env::temp_dir().join(format!("kimo-channel-path-{}-{}",std::process::id(),std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
        std::fs::create_dir(&dir).unwrap();
        struct Clean(std::path::PathBuf);
        impl Drop for Clean{fn drop(&mut self){let _=std::fs::remove_dir_all(&self.0);}}
        let _clean=Clean(dir.clone());
        let file=dir.join("regular.wav");std::fs::write(&file,b"0123456789").unwrap();
        assert!(Input::new(&file,10).is_ok());
        assert!(Input::new(&dir,10).is_err()); // nonregular input
        #[cfg(unix)]{
            let link=dir.join("swapped.wav");std::os::unix::fs::symlink(&file,&link).unwrap();
            assert!(Input::new(&link,10).is_err()); // never follows the final component
        }
    }

}
