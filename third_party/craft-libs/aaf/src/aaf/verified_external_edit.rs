//! Strict foreign external-picture/stereo AAF reconform: flat exact standard
//! property/mob/slot graph, no locator resolution or permissive conversion.
//! Uses craft-aaf's bounded CFB and strong-set parser (MIT OR Apache-2.0).
use super::{ids::{self,cls,def,ddef,path,pid,guid},store::{self,Auid,Obj,Value}};
use crate::{Error,Result};
use std::collections::{BTreeMap,BTreeSet};
#[path="verified_external_return.rs"]
pub mod return_edit;

pub const MAX_AAF_BYTES:usize=32<<20;
pub const MAX_SOURCE_FRAMES:i64=4096;
const MAX_RECORD:i64=2_160_000;
const MAX_SOURCES:usize=16;
const MAX_PAIRS:usize=1024;
pub const SOUND_PER_FRAME:i64=1920;
pub type Mob=[u8;32];
const AVC_422:Auid=guid(0x04010202,0x0131,0x6001,[0x06,0x0e,0x2b,0x34,0x04,0x01,0x01,0x0d]);
const BT709_T:Auid=guid(0x04010101,0x0102,0,[0x06,0x0e,0x2b,0x34,0x04,0x01,0x01,0x01]);
const BT709_P:Auid=guid(0x04010101,0x0303,0,[0x06,0x0e,0x2b,0x34,0x04,0x01,0x01,0x06]);
const BT709_M:Auid=guid(0x04010101,0x0202,0,[0x06,0x0e,0x2b,0x34,0x04,0x01,0x01,0x01]);
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub enum Kind{Picture,Sound}
impl Kind{
    pub fn rate(self)->i64{if self==Self::Picture{25}else{48000}}
    fn units(self)->i64{if self==Self::Picture{1}else{SOUND_PER_FRAME}}
}
#[derive(Clone,Debug,PartialEq,Eq)]
pub struct FileSource{
    pub mob_id:Mob,pub slot_id:u32,pub name:String,pub locator:String,pub kind:Kind,
    pub native_count:i64,pub source_timecode_start:i64,pub timecode_slot_id:u32,
    pub width:u32,pub height:u32,
}
#[derive(Clone,Debug,PartialEq,Eq)]
pub struct Edit{
    pub master_mob_id:Mob,pub master_slot_id:u32,pub source_index:usize,pub source_start:i64,
}
#[derive(Clone,Debug,PartialEq,Eq)]
pub struct Row{
    pub record_start:i64,pub frame_count:i64,pub picture:Option<Edit>,pub sound:Option<Edit>,
}
#[derive(Clone,Debug,PartialEq,Eq)]
pub struct ExternalEdit{
    pub composition_mob_id:Mob,pub name:String,pub timecode_start:i64,pub timecode_slot_id:u32,
    pub picture_slot_id:u32,pub sound_slot_id:u32,pub picture_track:u32,pub sound_track:u32,
    pub picture_name:String,pub sound_name:String,pub frame_count:i64,pub width:u32,pub height:u32,
    pub sources:Vec<FileSource>,pub rows:Vec<Row>,
}
fn bad(s:impl Into<String>)->Error{Error::Parse{format:"AAF verified external picture/sound",message:s.into()}}
fn data<const N:usize>(o:&Obj,p:u16)->Result<[u8;N]>{o.data(p).and_then(|v|v.try_into().ok()).ok_or_else(||bad(format!("missing/invalid exact property {p:04x}")))}
fn i64p(o:&Obj,p:u16)->Result<i64>{Ok(i64::from_le_bytes(data(o,p)?))}
fn u32p(o:&Obj,p:u16)->Result<u32>{Ok(u32::from_le_bytes(data(o,p)?))}
fn u16p(o:&Obj,p:u16)->Result<u16>{Ok(u16::from_le_bytes(data(o,p)?))}
fn rat(o:&Obj,p:u16)->Result<(i64,i64)>{
    let b=data::<8>(o,p)?;let n=i32::from_le_bytes([b[0],b[1],b[2],b[3]]) as i64;let d=i32::from_le_bytes([b[4],b[5],b[6],b[7]]) as i64;
    if n<=0||d<=0{return Err(bad("invalid exact positive rational"))}Ok((n,d))
}
fn rate(o:&Obj,p:u16,k:i64)->Result<()>{if rat(o,p)?!=(k,1){return Err(bad("native source or record edit rate differs from exact profile"))}Ok(())}
fn strong(o:&Obj,p:u16)->Result<&Obj>{o.strong(p).ok_or_else(||bad(format!("missing strong property {p:04x}")))}
fn list(o:&Obj,p:u16)->Result<&[Obj]>{match o.get(p){Some(Value::StrongVec(v))=>Ok(v),_=>Err(bad(format!("missing exact strong vector {p:04x}")))}}
fn set(o:&Obj,p:u16,key:u16)->Result<&[Obj]>{match o.get(p){Some(Value::StrongSet(v,k)) if *k==key=>Ok(v),_=>Err(bad(format!("missing exact identity-indexed strong set {p:04x}")))}}
fn text(o:&Obj,p:u16)->Result<String>{
    let b=o.data(p).ok_or_else(||bad("missing explicit AAF name/locator"))?;
    if b.len()<4||b.len()>4098||b.len()%2!=0||!b.ends_with(&[0,0]){return Err(bad("invalid bounded UTF16 AAF text"))}
    let s=String::from_utf16(&b[..b.len()-2].chunks_exact(2).map(|v|u16::from_le_bytes([v[0],v[1]])).collect::<Vec<_>>()).map_err(|_|bad("malformed AAF UTF16"))?;
    if s.trim().is_empty()||s.chars().any(char::is_control){return Err(bad("empty/control character AAF text"))}Ok(s)
}
fn allow(o:&Obj,keys:&[u16],what:&str)->Result<()>{
    if let Some((p,_))=o.props.iter().find(|(p,_)|!keys.contains(p)){return Err(bad(format!("unsupported {what} property {p:04x}")))}Ok(())
}
fn weak(o:&Obj,p:u16,expected:&[u16],class:Auid,dict:&Obj)->Result<Auid>{
    let id:Auid=match o.get(p){
        Some(Value::Weak(t,k,b)) if t==expected&&*k==pid::IDENTIFICATION=>b.as_slice().try_into().map_err(|_|bad("invalid definition AUID"))?,
        _=>return Err(bad("invalid AAF weak definition path/key"))};
    let field=*expected.last().ok_or_else(||bad("empty definition path"))?;
    if set(dict,field,pid::IDENTIFICATION)?.iter().filter(|d|d.class==class&&d.data(pid::IDENTIFICATION)==Some(id.as_slice())).count()!=1{return Err(bad("missing/duplicate standard dictionary definition"))}
    Ok(id)
}
fn definition(o:&Obj,dict:&Obj)->Result<Auid>{weak(o,pid::DATA_DEFINITION,&path::DATA_DEFS,cls::DATA_DEFINITION,dict)}
fn kind(o:&Obj,dict:&Obj)->Result<Kind>{match definition(o,dict)?{ddef::PICTURE=>Ok(Kind::Picture),ddef::SOUND=>Ok(Kind::Sound),_=>Err(bad("unsupported standard data definition; picture/sound only"))}}
fn count(o:&Obj,p:u16,max:i64)->Result<i64>{let n=i64p(o,p)?;if !(0..=max).contains(&n){return Err(bad("negative or oversized native extent"))}Ok(n)}
fn positive(o:&Obj,p:u16,max:i64)->Result<i64>{let n=count(o,p,max)?;if n==0{return Err(bad("zero-length native editorial component"))}Ok(n)}
const MOB_FIELDS:[u16;5]=[pid::MOB_ID,pid::MOB_NAME,pid::SLOTS,pid::MOB_CREATION_TIME,pid::MOB_LAST_MODIFIED];
fn mob(o:&Obj,extra:&[u16])->Result<()>{
    let mut fields=MOB_FIELDS.to_vec();fields.extend_from_slice(extra);allow(o,&fields,"Mob")?;
    for p in [pid::MOB_CREATION_TIME,pid::MOB_LAST_MODIFIED]{if o.get(p).is_some(){data::<8>(o,p)?;}}
    text(o,pid::MOB_NAME)?;Ok(())
}
fn slot(s:&Obj)->Result<&Obj>{
    if s.class!=cls::TIMELINE_MOB_SLOT||i64p(s,pid::ORIGIN)?!=0||u32p(s,pid::SLOT_ID)?==0{return Err(bad("requires explicit zero-origin TimelineMobSlot"))}
    allow(s,&[pid::SLOT_ID,pid::SLOT_NAME,pid::SEGMENT,pid::PHYSICAL_TRACK_NUMBER,pid::EDIT_RATE,pid::ORIGIN],"TimelineMobSlot")?;
    text(s,pid::SLOT_NAME)?;strong(s,pid::SEGMENT)
}
fn timecode(s:&Obj,dict:&Obj)->Result<(i64,i64,u32)>{
    let o=slot(s)?;
    if o.class!=cls::TIMECODE||definition(o,dict)?!=ddef::TIMECODE||s.get(pid::PHYSICAL_TRACK_NUMBER).is_some()||u16p(o,pid::TC_FPS)?!=25||data::<1>(o,pid::TC_DROP)?!=[0]{return Err(bad("requires a single explicit non-drop 25fps Timecode slot"))}
    rate(s,pid::EDIT_RATE,25)?;
    allow(o,&[pid::DATA_DEFINITION,pid::LENGTH,pid::TC_START,pid::TC_FPS,pid::TC_DROP],"Timecode")?;
    let n=positive(o,pid::LENGTH,MAX_RECORD)?;let st=count(o,pid::TC_START,MAX_RECORD)?;
    if st.checked_add(n).is_none_or(|end|end>MAX_RECORD){return Err(bad("timecode crosses 24-hour admitted extent"))}
    Ok((st,n,u32p(s,pid::SLOT_ID)?))
}
fn reference(o:&Obj,dict:&Obj,k:Kind,max:i64)->Result<(Mob,u32,i64,i64)>{
    if o.class!=cls::SOURCE_CLIP||kind(o,dict)?!=k{return Err(bad("expected exact standard SourceClip (no effects, transitions, nesting or selectors)"))}
    allow(o,&[pid::DATA_DEFINITION,pid::LENGTH,pid::SOURCE_ID,pid::SOURCE_MOB_SLOT_ID,pid::START_TIME],"SourceClip")?;
    Ok((data(o,pid::SOURCE_ID)?,u32p(o,pid::SOURCE_MOB_SLOT_ID)?,count(o,pid::START_TIME,max)?,positive(o,pid::LENGTH,max)?))
}
fn equal32(o:&Obj,p:u16,n:u32)->Result<()>{if u32p(o,p)?!=n{return Err(bad(format!("physical descriptor property {p:04x} differs")))}Ok(())}
fn file(m:&Obj,id:Mob,dict:&Obj)->Result<FileSource>{
    mob(m,&[pid::ESSENCE_DESCRIPTION])?;
    let slots=list(m,pid::SLOTS)?;
    if slots.len()!=2{return Err(bad("file SourceMob requires one native essence and one source-timecode slot"))}
    let mut essence=None;let mut tc=None;
    for s in slots{
        let seg=slot(s)?;
        if seg.class==cls::TIMECODE{if tc.replace(timecode(s,dict)?).is_some(){return Err(bad("duplicate source Timecode"))}}
        else if essence.replace((s,seg)).is_some(){return Err(bad("duplicate file source essence slot"))}
    }
    let (s,seg)=essence.ok_or_else(||bad("file source essence missing"))?;
    let (source_timecode_start,tc_count,tc_slot)=tc.ok_or_else(||bad("file source timecode missing"))?;
    let sid=u32p(s,pid::SLOT_ID)?;if sid==tc_slot||s.get(pid::PHYSICAL_TRACK_NUMBER).is_some(){return Err(bad("duplicate or unexpected file source slot role"))}
    let k=kind(seg,dict)?;let max=MAX_SOURCE_FRAMES*k.units();
    rate(s,pid::EDIT_RATE,k.rate())?;
    let (mob_id,slot_id,start,n)=reference(seg,dict,k,max)?;
    if mob_id!=[0;32]||slot_id!=0||start!=0||n!=tc_count*k.units()||(k==Kind::Picture&&n<3){return Err(bad("file source needs complete terminal native SourceClip and matching source-timecode duration"))}
    let d=strong(m,pid::ESSENCE_DESCRIPTION)?;rate(d,pid::SAMPLE_RATE,k.rate())?;
    if positive(d,pid::FILE_LENGTH,max)?!=n||weak(d,pid::CONTAINER_FORMAT,&path::CONTAINER_DEFS,cls::CONTAINER_DEFINITION,dict)?!=def::CONTAINER_EXTERNAL{return Err(bad("external file descriptor length or actual external container differs"))}
    let loc=list(d,pid::LOCATOR)?;
    if loc.len()!=1||loc[0].class!=cls::NETWORK_LOCATOR{return Err(bad("requires one opaque standard NetworkLocator label; no resolver"))}
    allow(&loc[0],&[pid::URL_STRING],"NetworkLocator")?;
    let locator=text(&loc[0],pid::URL_STRING)?;
    let (w,h)=if k==Kind::Picture{
        if d.class!=cls::CDCI_DESCRIPTOR{return Err(bad("picture must be actual CDCIDescriptor"))}
        allow(d,&[pid::SAMPLE_RATE,pid::FILE_LENGTH,pid::CONTAINER_FORMAT,pid::LOCATOR,0x3201,pid::STORED_HEIGHT,pid::STORED_WIDTH,pid::FRAME_LAYOUT,pid::VIDEO_LINE_MAP,pid::IMAGE_ASPECT_RATIO,0x3210,0x3219,0x321a,pid::COMPONENT_WIDTH,pid::HORIZONTAL_SUBSAMPLING,0x3303,0x3304,0x3305,0x3306,0x3308],"CDCI descriptor")?;
        let w=u32p(d,pid::STORED_WIDTH)?;let h=u32p(d,pid::STORED_HEIGHT)?;
        let (a,b)=rat(d,pid::IMAGE_ASPECT_RATIO)?;
        if !(2..=4096).contains(&w)||!(2..=2160).contains(&h)||w%2!=0||h%2!=0||i128::from(a)*i128::from(h)!=i128::from(b)*i128::from(w){return Err(bad("native raster/aspect differs from square-pixel bounded profile"))}
        if data::<16>(d,0x3201)?!=AVC_422||data::<1>(d,pid::FRAME_LAYOUT)?!=[0]||data::<8>(d,pid::VIDEO_LINE_MAP)?!=[0;8]
           ||data::<1>(d,0x3303)?!=[0]||data::<16>(d,0x3210)?!=BT709_T||data::<16>(d,0x3219)?!=BT709_P||data::<16>(d,0x321a)?!=BT709_M{return Err(bad("CDCI AVC High422 progressive co-sited BT709 physical declaration differs"))}
        for (p,v) in [(pid::COMPONENT_WIDTH,10),(pid::HORIZONTAL_SUBSAMPLING,2),(0x3308,1),(0x3304,64),(0x3305,940),(0x3306,897)]{equal32(d,p,v)?;}
        (w,h)
    }else{
        if d.class!=cls::PCM_DESCRIPTOR{return Err(bad("sound must be actual external PCMDescriptor"))}
        allow(d,&[pid::SAMPLE_RATE,pid::FILE_LENGTH,pid::CONTAINER_FORMAT,pid::LOCATOR,pid::AUDIO_SAMPLING_RATE,pid::CHANNELS,pid::QUANTIZATION_BITS,pid::AVERAGE_BPS,pid::BLOCK_ALIGN,pid::LOCKED],"PCM descriptor")?;
        rate(d,pid::AUDIO_SAMPLING_RATE,48000)?;equal32(d,pid::CHANNELS,2)?;equal32(d,pid::QUANTIZATION_BITS,24)?;equal32(d,pid::AVERAGE_BPS,288000)?;
        if u16p(d,pid::BLOCK_ALIGN)?!=6||data::<1>(d,pid::LOCKED)?!=[1]{return Err(bad("PCM24 stereo block alignment or locked source clock differs"))}
        (0,0)
    };
    Ok(FileSource{mob_id:id,slot_id:sid,name:text(m,pid::MOB_NAME)?,locator,kind:k,native_count:n,source_timecode_start,timecode_slot_id:tc_slot,width:w,height:h})
}
struct Master{slot:u32,src:usize}
struct Lane{slot:u32,track:u32,name:String,rows:Vec<(i64,i64,Option<Edit>)>,end:i64}
fn lane(s:&Obj,dict:&Obj,k:Kind,masters:&BTreeMap<Mob,Master>,sources:&[FileSource],used:&mut BTreeSet<Mob>)->Result<Lane>{
    let seg=slot(s)?;
    if seg.class!=cls::SEQUENCE||kind(seg,dict)?!=k{return Err(bad("requires flat standard Sequence"))}
    rate(s,pid::EDIT_RATE,k.rate())?;
    allow(seg,&[pid::DATA_DEFINITION,pid::LENGTH,pid::COMPONENTS],"Sequence")?;
    let track=u32p(s,pid::PHYSICAL_TRACK_NUMBER)?;
    if track==0{return Err(bad("explicit nonzero physical lane number required"))}
    let rows=list(seg,pid::COMPONENTS)?;
    if rows.is_empty()||rows.len()>MAX_PAIRS{return Err(bad("bounded nonempty Sequence components required"))}
    let max=MAX_RECORD*k.units();
    let mut cursor=0i64;let mut out=Vec::new();
    for r in rows{
        let len=positive(r,pid::LENGTH,max)?;
        if kind(r,dict)?!=k||len%k.units()!=0{return Err(bad("picture/sound cut/filler duration must align exact 25fps record grid"))}
        let edit=if r.class==cls::FILLER{
            allow(r,&[pid::DATA_DEFINITION,pid::LENGTH],"Filler")?;None
        }else{
            let (id,slot,src,n)=reference(r,dict,k,MAX_SOURCE_FRAMES*k.units())?;
            let m=masters.get(&id).ok_or_else(||bad("dangling or non-MasterMob SourceClip reference"))?;
            let f=sources.get(m.src).ok_or_else(||bad("source index missing"))?;
            if f.kind!=k||slot!=m.slot||len!=n||src.checked_add(n).is_none_or(|end|end>f.native_count){return Err(bad("MasterMob source kind/slot/extent does not contain complete edit handles"))}
            used.insert(id);Some(Edit{master_mob_id:id,master_slot_id:slot,source_index:m.src,source_start:src})
        };
        out.push((cursor/k.units(),len/k.units(),edit));
        cursor=cursor.checked_add(len).filter(|n|*n<=max).ok_or_else(||bad("record cursor exceeds bounded extent"))?;
    }
    if positive(seg,pid::LENGTH,max)?!=cursor{return Err(bad("actual Sequence length disagrees with complete components"))}
    Ok(Lane{slot:u32p(s,pid::SLOT_ID)?,track,name:text(s,pid::SLOT_NAME)?,rows:out,end:cursor/k.units()})
}
pub fn read(bytes:&[u8])->Result<ExternalEdit>{
    if bytes.is_empty()||bytes.len()>MAX_AAF_BYTES{return Err(bad("AAF source exceeds bounded 32 MiB input"))}
    let root=store::read_verified(bytes).map_err(bad)?;
    if root.class!=ids::ROOT{return Err(bad("not actual standard AAF root"))}
    let header=strong(&root,pid::ROOT_HEADER)?;
    if header.class!=cls::HEADER||u16p(header,pid::BYTE_ORDER)?!=0x4949||data::<16>(header,pid::OPERATIONAL_PATTERN)?!=def::OP_EDIT_PROTOCOL{return Err(bad("requires little endian standard AAF Edit Protocol"))}
    let content=strong(header,pid::CONTENT)?;let dict=strong(header,pid::DICTIONARY)?;
    if content.class!=cls::CONTENT_STORAGE||dict.class!=cls::DICTIONARY{return Err(bad("invalid content/dictionary object class"))}
    allow(content,&[pid::MOBS,pid::ESSENCE_DATA],"ContentStorage")?;
    if content.get(pid::ESSENCE_DATA).is_some()&&!set(content,pid::ESSENCE_DATA,pid::ESSENCE_MOB_ID)?.is_empty(){return Err(bad("external-only profile refuses embedded/mixed essence"))}
    let ms=set(content,pid::MOBS,pid::MOB_ID)?;
    if ms.len()<5||ms.len()>2*MAX_SOURCES+1{return Err(bad("bounded composition/source/master mob count differs"))}
    let mut mobs=BTreeMap::new();let mut comp=None;let mut sources=Vec::new();let mut source_ids=BTreeMap::new();
    for m in ms{
        let id=data::<32>(m,pid::MOB_ID)?;
        if id==[0;32]||mobs.insert(id,m).is_some(){return Err(bad("duplicate/null MobID"))}
        match m.class{
            cls::COMPOSITION_MOB=>{if comp.replace((id,m)).is_some(){return Err(bad("exactly one flat composition required"))}},
            cls::MASTER_MOB=>{},
            cls::SOURCE_MOB=>{let f=file(m,id,dict)?;source_ids.insert(id,sources.len());sources.push(f)},
            _=>return Err(bad("unsupported Mob class")),
        }
    }
    if sources.len()>MAX_SOURCES{return Err(bad("too many external file sources"))}
    let mut masters=BTreeMap::new();let mut referenced=BTreeSet::new();
    for (id,m) in &mobs{
        if m.class!=cls::MASTER_MOB{continue}
        mob(m,&[])?;
        let ss=list(m,pid::SLOTS)?;
        if ss.len()!=1{return Err(bad("MasterMob must describe exactly one whole native file slot"))}
        let s=&ss[0];let seg=slot(s)?;let k=kind(seg,dict)?;rate(s,pid::EDIT_RATE,k.rate())?;
        if s.get(pid::PHYSICAL_TRACK_NUMBER).is_some(){return Err(bad("unexpected MasterMob physical track role"))}
        let (f,sid,src,n)=reference(seg,dict,k,MAX_SOURCE_FRAMES*k.units())?;
        let ix=*source_ids.get(&f).ok_or_else(||bad("MasterMob reference not terminal verified file source"))?;
        let ff=&sources[ix];
        if ff.kind!=k||sid!=ff.slot_id||src!=0||n!=ff.native_count{return Err(bad("MasterMob must cover entire declared native file slot"))}
        if !referenced.insert(ix){return Err(bad("ambiguous duplicated MasterMob for file source"))}
        masters.insert(*id,Master{slot:u32p(s,pid::SLOT_ID)?,src:ix});
    }
    if referenced.len()!=sources.len(){return Err(bad("unreferenced external source Mob"))}
    let (id,c)=comp.ok_or_else(||bad("missing explicit top-level composition"))?;
    mob(c,&[pid::USAGE_CODE])?;
    if data::<16>(c,pid::USAGE_CODE)?!=def::USAGE_TOP_LEVEL{return Err(bad("actual standard Usage_TopLevel composition required"))}
    let cs=list(c,pid::SLOTS)?;
    if cs.len()!=3{return Err(bad("requires one Timecode, one video and one stereo sound Sequence"))}
    let mut pics=None;let mut snd=None;let mut tc=None;let mut slots=BTreeSet::new();let mut used=BTreeSet::new();
    for s in cs{
        let seg=slot(s)?;if !slots.insert(u32p(s,pid::SLOT_ID)?){return Err(bad("duplicate composition SlotID"))}
        if seg.class==cls::TIMECODE{if tc.replace(timecode(s,dict)?).is_some(){return Err(bad("duplicate composition Timecode"))}continue}
        let k=kind(seg,dict)?;let l=lane(s,dict,k,&masters,&sources,&mut used)?;
        let target=if k==Kind::Picture{&mut pics}else{&mut snd};
        if target.replace(l).is_some(){return Err(bad("duplicate media lane"))}
    }
    let pi=pics.ok_or_else(||bad("picture lane missing"))?;let au=snd.ok_or_else(||bad("sound lane missing"))?;
    let (timecode_start,frame_count,timecode_slot_id)=tc.ok_or_else(||bad("composition timecode missing"))?;
    if pi.end!=frame_count||au.end!=frame_count||pi.rows.len()!=au.rows.len()||used.len()!=masters.len(){return Err(bad("unpaired composition timecode/media extent or unused MasterMob"))}
    let mut shape=None;
    for f in &sources{if f.kind==Kind::Picture&&shape.replace((f.width,f.height)).is_some_and(|old|old!=(f.width,f.height)){return Err(bad("picture source rasters differ; explicit conform needed"))}}
    let (width,height)=shape.ok_or_else(||bad("missing reviewed picture raster"))?;
    let mut rows=Vec::new();
    for ((p,n,pe),(a,m,ae)) in pi.rows.into_iter().zip(au.rows){
        if p!=a||n!=m||pe.is_some()!=ae.is_some(){return Err(bad("picture and sound components not precisely paired at 25fps / 1920-sample boundaries"))}
        rows.push(Row{record_start:p,frame_count:n,picture:pe,sound:ae});
    }
    if !rows.iter().any(|r|r.picture.is_some()){return Err(bad("empty picture/sound edit"))}
    validate_standard_meta(&root,content)?;
    Ok(ExternalEdit{composition_mob_id:id,name:text(c,pid::MOB_NAME)?,timecode_start,timecode_slot_id,picture_slot_id:pi.slot,sound_slot_id:au.slot,picture_track:pi.track,sound_track:au.track,picture_name:pi.name,sound_name:au.name,frame_count,width,height,sources,rows})
}
// Standard property AUID/type inventory from the public AAF model, cross-referenced against pyaaf2 v1.7.1 MIT SDK definitions.
const META_FIELDS:&[(u16,&str,&str,&str)]=&[
    (0x0201,"0001070400000000060e2b3401010102","0003010500000000060e2b3401040101","0101010d01010002060e2b3402060101"), // DataDefinition
    (0x0202,"0102020703010000060e2b3401010102","0220010100000000060e2b3401040101","0101010d01010002060e2b3402060101"), // Length
    (0x1001,"0401010609060000060e2b3401010102","0001060500000000060e2b3401040101","0101010d0101000f060e2b3402060101"), // Components
    (0x1101,"0301010600010000060e2b3401010102","0002030100000000060e2b3401040101","0101010d01010010060e2b3402060101"), // SourceID
    (0x1102,"0301010600020000060e2b3401010102","0003010100000000060e2b3401040101","0101010d01010010060e2b3402060101"), // SourceMobSlotID
    (0x1201,"0301020704010000060e2b3401010102","0120010100000000060e2b3401040101","0101010d01010011060e2b3402060101"), // StartTime
    (0x1501,"0301020705010000060e2b3401010102","0120010100000000060e2b3401040101","0101010d01010014060e2b3402060101"), // Start
    (0x1502,"0101040406020000060e2b3401010102","0002010100000000060e2b3401040101","0101010d01010014060e2b3402060101"), // FPS
    (0x1503,"0101040400050000060e2b3401010101","0001040100000000060e2b3401040101","0101010d01010014060e2b3402060101"), // Drop
    (0x1901,"0401010601050000060e2b3401010102","0007050500000000060e2b3401040101","0101010d01010018060e2b3402060101"), // Mobs
    (0x1902,"0401010602050000060e2b3401010102","0005050500000000060e2b3401040101","0101010d01010018060e2b3402060101"), // EssenceData
    (0x1b01,"0315010100000000060e2b3401010102","0001030100000000060e2b3401040101","0101010d0101001a060e2b3402060101"), // Identification
    (0x2605,"0401010605050000060e2b3401010102","0004050500000000060e2b3401040101","0101010d01010022060e2b3402060101"), // DataDefinitions
    (0x2608,"0401010608050000060e2b3401010102","0003050500000000060e2b3401040101","0101010d01010022060e2b3402060101"), // ContainerDefinitions
    (0x2f01,"0401010603060000060e2b3401010102","0004060500000000060e2b3401040101","0101010d01010024060e2b3402060101"), // Locator
    (0x3001,"0101060400000000060e2b3401010101","0001010300000000060e2b3401040101","0101010d01010025060e2b3402060101"), // SampleRate
    (0x3002,"0201060400000000060e2b3401010101","0220010100000000060e2b3401040101","0101010d01010025060e2b3402060101"), // Length
    (0x3004,"0401010602010000060e2b3401010102","0002010500000000060e2b3401040101","0101010d01010025060e2b3402060101"), // ContainerFormat
    (0x3201,"0106010400000000060e2b3401010102","0001030100000000060e2b3401040101","0101010d01010027060e2b3402060101"), // Compression
    (0x3202,"0205010400010000060e2b3401010101","0003010100000000060e2b3401040101","0101010d01010027060e2b3402060101"), // StoredHeight
    (0x3203,"0205010400020000060e2b3401010101","0003010100000000060e2b3401040101","0101010d01010027060e2b3402060101"), // StoredWidth
    (0x320c,"0103010400040000060e2b3401010101","0801010200000000060e2b3401040101","0101010d01010027060e2b3402060101"), // FrameLayout
    (0x320d,"0203010400050000060e2b3401010102","0003010400000000060e2b3401040101","0101010d01010027060e2b3402060101"), // VideoLineMap
    (0x320e,"0101010400010000060e2b3401010101","0001010300000000060e2b3401040101","0101010d01010027060e2b3402060101"), // ImageAspectRatio
    (0x3210,"0102010401010002060e2b3401010102","0201020200000000060e2b3401040101","0101010d01010027060e2b3402060101"), // TransferCharacteristic
    (0x3219,"0102010406010001060e2b3401010109","0501020200000000060e2b3401040101","0101010d01010027060e2b3402060101"), // ColorPrimaries
    (0x321a,"0102010403010001060e2b3401010102","0601020200000000060e2b3401040101","0101010d01010027060e2b3402060101"), // CodingEquations
    (0x3301,"03050104000a0000060e2b3401010102","0003010100000000060e2b3401040101","0101010d01010028060e2b3402060101"), // ComponentWidth
    (0x3302,"0105010400050000060e2b3401010101","0003010100000000060e2b3401040101","0101010d01010028060e2b3402060101"), // HorizontalSubsampling
    (0x3303,"0105010400060000060e2b3401010101","0501010200000000060e2b3401040101","0101010d01010028060e2b3402060101"), // ColorSiting
    (0x3304,"0305010400030000060e2b3401010101","0003010100000000060e2b3401040101","0101010d01010028060e2b3402060101"), // BlackReferenceLevel
    (0x3305,"0305010400040000060e2b3401010101","0003010100000000060e2b3401040101","0101010d01010028060e2b3402060101"), // WhiteReferenceLevel
    (0x3306,"0305010400050000060e2b3401010102","0003010100000000060e2b3401040101","0101010d01010028060e2b3402060101"), // ColorRange
    (0x3308,"0105010400100000060e2b3401010102","0003010100000000060e2b3401040101","0101010d01010028060e2b3402060101"), // VerticalSubsampling
    (0x3b01,"0102010300020000060e2b3401010101","0006010100000000060e2b3401040101","0101010d0101002f060e2b3402060101"), // ByteOrder
    (0x3b03,"0401010601020000060e2b3401010102","0001020500000000060e2b3401040101","0101010d0101002f060e2b3402060101"), // Content
    (0x3b04,"0401010602020000060e2b3401010102","0002020500000000060e2b3401040101","0101010d0101002f060e2b3402060101"), // Dictionary
    (0x3b09,"0302020100000000060e2b3401010105","0001030100000000060e2b3401040101","0101010d0101002f060e2b3402060101"), // OperationalPattern
    (0x3d01,"0303020400040000060e2b3401010104","0003010100000000060e2b3401040101","0101010d01010042060e2b3402060101"), // QuantizationBits
    (0x3d02,"0103020400040000060e2b3401010104","0001040100000000060e2b3401040101","0101010d01010042060e2b3402060101"), // Locked
    (0x3d03,"0103020401010000060e2b3401010105","0001010300000000060e2b3401040101","0101010d01010042060e2b3402060101"), // AudioSamplingRate
    (0x3d07,"0101020400040000060e2b3401010105","0003010100000000060e2b3401040101","0101010d01010042060e2b3402060101"), // Channels
    (0x3d09,"0303020400050000060e2b3401010105","0003010100000000060e2b3401040101","0101010d01010048060e2b3402060101"), // AverageBPS
    (0x3d0a,"0203020400010000060e2b3401010105","0002010100000000060e2b3401040101","0101010d01010048060e2b3402060101"), // BlockAlign
    (0x4001,"0101020100010000060e2b3401010101","0002100100000000060e2b3401040101","0101010d01010032060e2b3402060101"), // URLString
    (0x4401,"1015010100000000060e2b3401010101","0002030100000000060e2b3401040101","0101010d01010034060e2b3402060101"), // MobID
    (0x4402,"0203030100010000060e2b3401010101","0002100100000000060e2b3401040101","0101010d01010034060e2b3402060101"), // Name
    (0x4403,"0401010605060000060e2b3401010102","0005060500000000060e2b3401040101","0101010d01010034060e2b3402060101"), // Slots
    (0x4404,"1001020705020000060e2b3401010102","0007010300000000060e2b3401040101","0101010d01010034060e2b3402060101"), // LastModified
    (0x4405,"1001020703010000060e2b3401010102","0007010300000000060e2b3401040101","0101010d01010034060e2b3402060101"), // CreationTime
    (0x4408,"0801010500000000060e2b3401010107","0401020200000000060e2b3401040101","0101010d01010034060e2b3402060101"), // UsageCode
    (0x4701,"0401010603020000060e2b3401010102","0003020500000000060e2b3401040101","0101010d01010037060e2b3402060101"), // EssenceDescription
    (0x4801,"0101070100000000060e2b3401010102","0003010100000000060e2b3401040101","0101010d01010038060e2b3402060101"), // SlotID
    (0x4802,"0201070100010000060e2b3401010102","0002100100000000060e2b3401040101","0101010d01010038060e2b3402060101"), // SlotName
    (0x4803,"0401010604020000060e2b3401010102","0006020500000000060e2b3401040101","0101010d01010038060e2b3402060101"), // Segment
    (0x4804,"0301040100000000060e2b3401010102","0003010100000000060e2b3401040101","0101010d01010038060e2b3402060101"), // PhysicalTrackNumber
    (0x4b01,"0504300500000000060e2b3401010102","0001010300000000060e2b3401040101","0101010d0101003b060e2b3402060101"), // EditRate
    (0x4b02,"0301020703010000060e2b3401010102","0120010100000000060e2b3401040101","0101010d0101003b060e2b3402060101"), // Origin
];
fn hex(v:&[u8])->String{v.iter().map(|x|format!("{x:02x}")).collect()}
/// Standard local PIDs cannot be interpreted under a contradictory metadata
/// dictionary: check actual identifiers and registered type AUID for each
/// consumed property. The CFB reader already checks identity-indexed sets.
fn validate_standard_meta(root:&Obj,content:&Obj)->Result<()>{
    fn collect(o:&Obj,used:&mut BTreeSet<u16>){
        for (p,v) in &o.props{
            used.insert(*p);
            match v{Value::Strong(x)=>collect(x,used),Value::StrongSet(x,_)|Value::StrongVec(x)=>for q in x{collect(q,used)},_=>{}}
        }
    }
    let mut used=BTreeSet::from([pid::BYTE_ORDER,pid::CONTENT,pid::DICTIONARY,pid::OPERATIONAL_PATTERN,pid::DATA_DEFINITIONS,pid::CONTAINER_DEFINITIONS,pid::IDENTIFICATION]);
    collect(content,&mut used);
    let meta=strong(root,pid::ROOT_META_DICTIONARY)?;
    if meta.class!=ids::META_DICTIONARY{return Err(bad("invalid physical AAF MetaDictionary class"))}
    let classes=set(meta,pid::META_CLASS_DEFINITIONS,pid::META_IDENTIFICATION)?;
    let mut found=BTreeSet::new();
    for c in classes{
        if c.get(0x0009).is_none(){continue}
        for p in set(c,0x0009,pid::META_IDENTIFICATION)?{
            let local=u16p(p,0x000d)?;
            if !used.contains(&local){continue}
            let (_,uid,ty,owner)=META_FIELDS.iter().find(|(q,_,_,_)|*q==local).ok_or_else(||bad("unregistered interpreted standard property tag"))?;
            if hex(&data::<16>(p,pid::META_IDENTIFICATION)?)!=*uid||hex(&data::<16>(p,0x000b)?)!=*ty||hex(&data::<16>(c,pid::META_IDENTIFICATION)?)!=*owner||!found.insert(local){return Err(bad(format!("contradictory/duplicate standard property definition {local:04x}")))}
        }
    }
    if found!=used{return Err(bad("standard metadata dictionary missing consumed property definitions"))}
    Ok(())
}
