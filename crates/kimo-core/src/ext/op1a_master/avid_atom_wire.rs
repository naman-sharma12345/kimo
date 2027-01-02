//! Complete physical profile of our trusted BBC BMX 1.6.0 Avid editorial
//! clip-wrapped output. Not arbitrary foreign Avid metadata admission.
//! Pin the actual SDK-produced standard/Avid static dictionary and primer,
//! with unique object-reference identities normalized by physical ordinal.
use super::*;
use std::collections::BTreeMap;

const HEADER:&str="060e2b34020501010d01020101020400";
const BODY:&str="060e2b34020501010d01020101030400";
const FOOTER:&str="060e2b34020501010d01020101040400";
const PRIMER:&str="060e2b34020501010d01020101050100";
const FILL:&str="060e2b34010101010301021001000000";
const RIP:&str="060e2b34020501010d01020101110100";
const INDEX:&str="060e2b34025301010d01020101100100";
const ROOT:&str="8053080036210804b3b398a51c9011d4";
const DIRECTORY:&str="9613b38a87348746f10296f056e04d2a";
const OP:&str="060e2b34040101020d01020110030000";
const P_EC:&str="060e2b34040101010e04030102060101";
const A_EC:&str="060e2b34040101010d01030102060200";
const P_EE:&str="060e2b34010201010e04030115010601";
const A_EE:&str="060e2b34010201010d01030116010201";
const P_DEF:&str="060e2b34040101010103020201000000";
const A_DEF:&str="060e2b34040101010103020202000000";
const T_DEF:&str="060e2b34040101010103020101000000";
const GENERIC:&str="060e2b34010101ff4b464141000d4d4f";
const PRIMER_SHA:&str="16b1a6963e5955bc51e2dad881f17e4275872a628cf123c26eac30f8836ecbe6";
const STATIC_SHA:&str="aadd78046a5178176d46a929ed8567b326fb7c083da9d3f34fb57cb5af2a7614";
const HEADER_END:u64=262176;
const META_PREFIX:[u8;12]=[6,14,43,52,2,83,1,1,13,1,1,1];
type Id=[u8;16];
type Mob=[u8;32];

fn fail(v:impl Into<String>)->String{format!("Avid OP-Atom physical {}",v.into())}
fn b16(v:&[u8])->u16{u16::from_be_bytes(v[..2].try_into().unwrap())}
fn b32(v:&[u8])->u32{u32::from_be_bytes(v[..4].try_into().unwrap())}
fn b64(v:&[u8])->u64{u64::from_be_bytes(v[..8].try_into().unwrap())}
fn ul(v:&str)->Id{std::array::from_fn(|i|u8::from_str_radix(&v[i*2..i*2+2],16).unwrap())}
fn hx(v:&[u8])->String{v.iter().map(|x|format!("{x:02x}")).collect()}
fn is(v:&[u8],k:&str)->bool{v==ul(k)}
fn mob_ok(v:&Mob)->bool{v[..16]==[6,10,43,52,1,1,1,5,1,1,15,32,19,0,0,0]&&v[22]&0xf0==0x40&&v[24]&0xc0==0x80}
fn utext(v:&[u8])->Result<String,String>{
    if v.len()<2||v.len()>512||v.len()%2!=0{return Err(fail("bounded UTF16 extent"))}
    let a=v.chunks_exact(2).map(b16).collect::<Vec<_>>();
    if a.last()!=Some(&0)||a[..a.len()-1].contains(&0){return Err(fail("UTF16 terminator"))}
    let t=String::from_utf16(&a[..a.len()-1]).map_err(|_|fail("UTF16 data"))?;
    if t.is_empty()||t.chars().any(char::is_control){return Err(fail("invalid text"))}Ok(t)
}
#[derive(Clone,Copy)]
struct Kl {key:Id,offset:u64,value:u64,len:u64}
struct Scan{file:File,pos:u64,len:u64,hash:Sha256}
impl Scan{
    fn open(path:&Path,cap:u64)->Result<Self,String>{
        let st=stamp(&fs::symlink_metadata(path).map_err(io)?)?;
        if st.bytes<HEADER_END||st.bytes>cap{return Err(fail("file byte extent outside cap"))}
        let file=open_regular(path)?;
        if stamp(&file.metadata().map_err(io)?)?!=st{return Err(fail("file identity changed at open"))}
        Ok(Self{file,pos:0,len:st.bytes,hash:Sha256::new()})
    }
    fn read(&mut self,d:&mut[u8])->Result<(),String>{
        self.pos=self.pos.checked_add(d.len() as u64).filter(|n|*n<=self.len).ok_or_else(||fail("KLV extent exceeds file"))?;
        self.file.read_exact(d).map_err(io)?;self.hash.update(d);Ok(())
    }
    fn next(&mut self)->Result<Kl,String>{
        crate::guard::check();
        let off=self.pos;let mut bytes=[0u8;25];self.read(&mut bytes)?;
        // This trusted generated atom profile uses fixed 8-byte BER length.
        if bytes[16]!=0x88{return Err(fail("unexpected BER length form"))}
        let len=b64(&bytes[17..]);
        if self.pos.checked_add(len).is_none_or(|n|n>self.len){return Err(fail("KLV payload extent exceeds file"))}
        Ok(Kl{key:bytes[..16].try_into().unwrap(),offset:off,value:self.pos,len})
    }
    fn val(&mut self,k:Kl,max:usize)->Result<Vec<u8>,String>{
        if self.pos!=k.value||k.len>max as u64{return Err(fail("unexpected or unbounded metadata payload"))}
        let mut v=vec![0u8;k.len as usize];self.read(&mut v)?;Ok(v)
    }
    fn fill(&mut self,k:Kl)->Result<(),String>{
        if !is(&k.key,FILL)||k.len>HEADER_END{return Err(fail("unexpected filler key/extent"))}
        let mut left=k.len;let mut b=[0u8;8192];
        while left!=0{let n=left.min(b.len() as u64) as usize;self.read(&mut b[..n])?;if b[..n].iter().any(|x|*x!=0){return Err(fail("nonzero filler payload"))}left-=n as u64;}
        Ok(())
    }
}
struct Part{footer:u64,header:u64,index:u64,index_sid:u32,body_offset:u64,body_sid:u32}
fn part(s:&mut Scan,k:Kl,kind:&str,kag:u32,this:u64,previous:u64,ec:&str)->Result<Part,String>{
    if !is(&k.key,kind)||k.offset!=this||k.len!=104{return Err(fail("partition key/length/offset"))}
    let v=s.val(k,104)?;
    if b16(&v)!=1||b16(&v[2..])!=2||b32(&v[4..])!=kag||b64(&v[8..])!=this||b64(&v[16..])!=previous||!is(&v[64..80],OP)||b32(&v[80..])!=1||b32(&v[84..])!=16||!is(&v[88..],ec){return Err(fail("partition version/KAG/chain/operational pattern/container label"))}
    Ok(Part{footer:b64(&v[24..]),header:b64(&v[32..]),index:b64(&v[40..]),index_sid:b32(&v[48..]),body_offset:b64(&v[52..]),body_sid:b32(&v[60..])})
}
#[derive(Clone)]
struct Set{key:Id,offset:u64,f:BTreeMap<u16,Vec<u8>>}
impl Set{
    fn parse(k:Kl,v:&[u8])->Result<Self,String>{
        let mut f=BTreeMap::new();let mut p=0;
        while p<v.len(){
            if v.len()-p<4{return Err(fail("short local property header"))}
            let t=b16(&v[p..]);let n=b16(&v[p+2..]) as usize;p+=4;
            let e=p.checked_add(n).filter(|x|*x<=v.len()).ok_or_else(||fail("local property length overflow"))?;
            if f.insert(t,v[p..e].to_vec()).is_some()||f.len()>128{return Err(fail("duplicate or excessive local properties"))}p=e;
        }
        Ok(Self{key:k.key,offset:k.offset,f})
    }
    fn get(&self,t:u16)->Result<&[u8],String>{self.f.get(&t).map(Vec::as_slice).ok_or_else(||fail(format!("missing local property {t:04x}")))}
    fn field(&self,t:u16,n:usize)->Result<&[u8],String>{let v=self.get(t)?;if v.len()!=n{return Err(fail(format!("property {t:04x} width")))}Ok(v)}
    fn num(&self,t:u16,n:usize)->Result<u64,String>{if !(1..=8).contains(&n){return Err(fail("numeric width"))}Ok(self.field(t,n)?.iter().fold(0,|x,b|(x<<8)|u64::from(*b)))}
    fn n(&self,t:u16,w:usize,n:u64)->Result<(),String>{if self.num(t,w)?!=n{return Err(fail(format!("property {t:04x} numeric value")))}Ok(())}
    fn l(&self,t:u16,v:&str)->Result<(),String>{if !is(self.field(t,16)?,v){return Err(fail(format!("property {t:04x} universal label")))}Ok(())}
    fn uid(&self,t:u16)->Result<Id,String>{let v:Id=self.field(t,16)?.try_into().unwrap();if v==[0;16]{return Err(fail("null instance or strong reference"))}Ok(v)}
    fn mob(&self,t:u16)->Result<Mob,String>{let v:Mob=self.field(t,32)?.try_into().unwrap();if !mob_ok(&v){return Err(fail("non-fresh UUID basic package UMID"))}Ok(v)}
    fn refs(&self,t:u16,n:usize)->Result<Vec<Id>,String>{
        if n>16{return Err(fail("reference array bound"))}
        let v=self.field(t,8+n*16)?;
        if b32(v)!=n as u32||b32(&v[4..])!=16{return Err(fail("reference array count or width"))}
        let a=v[8..].chunks_exact(16).map(|q|q.try_into().unwrap()).collect::<Vec<Id>>();
        if a.iter().any(|q|*q==[0;16])||a.iter().collect::<BTreeSet<_>>().len()!=n{return Err(fail("null or duplicate array reference"))}Ok(a)
    }
    fn rate(&self,t:u16,r:u64)->Result<(),String>{self.n(t,8,(r<<32)|1)}
    fn text(&self,t:u16)->Result<String,String>{utext(self.get(t)?)}
    fn only(&self,tags:&[u16])->Result<(),String>{if self.f.len()!=tags.len()||self.f.keys().any(|k|!tags.contains(k)){return Err(fail("unsupported dynamic local property inventory"))}Ok(())}
}
fn dyn_kind(k:Id)->bool{matches!(k[14],0x2f|0x18|0x36|0x37|0x3b|0x0f|0x11|0x14|0x28|0x48|0x23|0x30|0x3f)&&k[..12]==META_PREFIX&&k[12]==1&&k[13]==1&&k[15]==0}
fn static_kind(k:Id)->bool{k[..12]==META_PREFIX&&(k[12]==2||(k[12]==1&&k[13]==1&&!dyn_kind(k)))&&k[15]==0}
fn class(k:Id,w:u8)->bool{k[..12]==META_PREFIX&&k[12]==1&&k[13]==1&&k[14]==w&&k[15]==0}
struct Meta{sets:Vec<Set>,ids:BTreeMap<Id,usize>,used:std::cell::RefCell<BTreeSet<Id>>}
impl Meta{
    fn get(&self,id:Id,k:u8)->Result<&Set,String>{let s=&self.sets[*self.ids.get(&id).ok_or_else(||fail("unresolved actual set reference"))?];if !class(s.key,k)||!self.used.borrow_mut().insert(id){return Err(fail("dynamic strong reference reused or points to wrong set class"))}Ok(s)}
    fn meta_ref(&self,id:Id,key:&str)->Result<(),String>{let s=&self.sets[*self.ids.get(&id).ok_or_else(||fail("unresolved metadata root"))?];if !is(&s.key,key){return Err(fail("wrong metadata root target"))}Ok(())}
}
fn parse_meta(s:&mut Scan,h:&Part)->Result<(Meta,u64),String>{
    let f=s.next()?;s.fill(f)?;
    let k=s.next()?;if k.offset!=256||!is(&k.key,PRIMER)||k.len!=4760||k.offset+h.header!=HEADER_END{return Err(fail("primer/header extent"))}
    let v=s.val(k,4760)?;
    if sha256_hex(&v)!=PRIMER_SHA||b32(&v)!=264||b32(&v[4..])!=18{return Err(fail("actual Avid primer differs from exact trusted generated schema"))}
    let k=s.next()?;s.fill(k)?;
    let mut sets=Vec::new();let mut ids=BTreeMap::new();let mut directory=None;let mut dir_offset=0;
    while s.pos<HEADER_END{
        let k=s.next()?;
        if k.value.checked_add(k.len).is_none_or(|e|e>HEADER_END){return Err(fail("header KLV crosses partition"))}
        if is(&k.key,FILL){s.fill(k)?;if s.pos!=HEADER_END||directory.is_none(){return Err(fail("premature header fill"))}break}
        if is(&k.key,DIRECTORY){if directory.is_some(){return Err(fail("duplicate object directory"))}dir_offset=k.offset;directory=Some(s.val(k,16000)?);continue}
        if directory.is_some()||!(is(&k.key,ROOT)||dyn_kind(k.key)||static_kind(k.key)){return Err(fail("unexpected actual Avid metadata class/order"))}
        let v=s.val(k,16384)?;let set=Set::parse(k,&v)?;let id=set.uid(0x3c0a)?;
        if ids.insert(id,sets.len()).is_some()||sets.len()>=561{return Err(fail("duplicate or unbounded metadata identity"))}sets.push(set);
    }
    if s.pos!=HEADER_END||sets.len()!=561{return Err(fail("complete metadata object inventory"))}
    let dir=directory.ok_or_else(||fail("missing Avid object directory"))?;
    if dir.len()!=9+25*sets.len()||b64(&dir)!=sets.len() as u64||dir[8]!=25{return Err(fail("bounded object directory entry allocation"))}
    let mut observed=BTreeSet::new();
    for row in dir[9..].chunks_exact(25){
        let id:Id=row[..16].try_into().unwrap();
        let set=ids.get(&id).and_then(|i|sets.get(*i)).ok_or_else(||fail("directory identity has no physical set"))?;
        if !observed.insert(id)||b64(&row[16..])!=set.offset||row[24]!=0{return Err(fail("directory offset, identity or flags"))}
    }
    // All static dictionary definitions, local property widths, array
    // allocations and complete reference graph must equal the actual SDK
    // template, independent of the randomly generated instance UUIDs.
    let mut hash=Sha256::new();let mut count=0;
    for set in sets.iter().filter(|q|static_kind(q.key)){
        count+=1;hash.update(&set.key);
        for (t,v) in &set.f{
            hash.update(&t.to_be_bytes());hash.update(&(v.len() as u16).to_be_bytes());
            let mut p=0;
            while p<v.len(){
                if v.len()-p>=16{
                    let k:Id=v[p..p+16].try_into().unwrap();
                    if let Some(idx)=ids.get(&k){hash.update(b"KimoUID!");hash.update(&(*idx as u64).to_be_bytes());p+=16;continue}
                }
                hash.update(&v[p..p+1]);p+=1;
            }
        }
    }
    if count!=536||hash.finish_hex()!=STATIC_SHA{return Err(fail("actual Avid static dictionary schema or reference topology differs"))}
    Ok((Meta{sets,ids,used:Default::default()},dir_offset))
}

#[derive(Clone,Debug,PartialEq,Eq,Serialize)]
pub(super) struct Graph{pub material_umid:String,pub file_umids:[String;3],pub material_tracks:[u32;3],pub local_file_track_id:u32,pub actual_file_umid:String,pub material_timecode_frame:u64}
fn three(meta:&Meta,p:&Set,n:usize,tc:u64)->Result<(Mob,[Mob;3]),String>{
    p.only(&[0x3c0a,0x4401,0x4405,0x4404,0x4402,0xffd8,0xffd9,0xffda,0x4403])?;
    p.n(0xffd8,1,0)?;p.n(0xffd9,4,7)?;project_tag(meta,p)?;
    p.field(0x4405,8)?;p.field(0x4404,8)?;
    let mp=p.mob(0x4401)?;let tracks=p.refs(0x4403,4)?;let mut files=[[0;32];3];
    for (i,id) in tracks.into_iter().enumerate(){
        let q=meta.get(id,0x3b)?;let (rate,dur,def,number,name)=match i{0=>(25,n as u64,P_DEF,1,"V1"),1=>(48000,n as u64*AUDIO_FRAME as u64,A_DEF,1,"A1"),2=>(48000,n as u64*AUDIO_FRAME as u64,A_DEF,2,"A2"),_=>(25,n as u64,T_DEF,1,"TC1")};
        let item=track(meta,q,(i+1) as u64,number,rate,dur,def,name,if i==3{0x14}else{0x11})?;
        if i<3{item.only(&[0x3c0a,0x0201,0x0202,0x1201,0x1101,0x1102])?;item.n(0x1201,8,0)?;item.n(0x1102,4,1)?;files[i]=item.mob(0x1101)?;}
        else{item.only(&[0x3c0a,0x0201,0x0202,0x1501,0x1502,0x1503])?;item.n(0x1501,8,tc)?;item.n(0x1502,2,25)?;item.n(0x1503,1,0)?;}
    }
    if files.iter().any(|id|*id==mp)||files.iter().collect::<BTreeSet<_>>().len()!=3{return Err(fail("actual material/file UMID identities not distinct"))}Ok((mp,files))
}
fn project_tag(meta:&Meta,s:&Set)->Result<(),String>{
    let tag=meta.get(s.refs(0xffda,1)?[0],0x3f)?;
    tag.only(&[0x3c0a,0x5001,0x5003])?;
    if tag.text(0x5001)?!="_PJ"||hx(tag.get(0x5003)?)!="420110020000000000060e2b3401040101004b0069006d006f0000"{return Err(fail("unexpected Avid project tag or indirect type"))}Ok(())
}
fn track<'a>(meta:&'a Meta,q:&Set,id:u64,number:u64,rate:u64,duration:u64,def:&str,name:&str,kind:u8)->Result<&'a Set,String>{
    q.only(&[0x3c0a,0x4801,0x4802,0x4804,0x4b01,0x4b02,0x4803])?;
    q.n(0x4801,4,id)?;q.n(0x4804,4,number)?;q.rate(0x4b01,rate)?;q.n(0x4b02,8,0)?;
    if q.text(0x4802)?!=name{return Err(fail("actual physical material/file track name"))}
    let seq=meta.get(q.uid(0x4803)?,0x0f)?;
    seq.only(&[0x3c0a,0x0201,0x0202,0x1001])?;seq.l(0x0201,def)?;seq.n(0x0202,8,duration)?;
    let item=meta.get(seq.refs(0x1001,1)?[0],kind)?;item.l(0x0201,def)?;item.n(0x0202,8,duration)?;Ok(item)
}
fn graph(meta:&Meta,dir:u64,role:usize,n:usize,tc:u64,name:&str)->Result<Graph,String>{
    let root=meta.sets.first().ok_or_else(||fail("no Avid root"))?;
    if !is(&root.key,ROOT)||root.offset!=5120{return Err(fail("actual Avid metadata root"))}
    if !meta.used.borrow_mut().insert(root.uid(0x3c0a)?){return Err(fail("metadata root reused"))}
    root.only(&[0x3c0a,0x0003,0x0004,0x0001,0x0002])?;root.n(0x0004,4,8)?;
    let o=root.field(0x0003,24)?;
    if o[..16]!=[0;16]||b64(&o[16..])!=dir{return Err(fail("root actual object directory location"))}
    meta.meta_ref(root.uid(0x0001)?,"060e2b34025301010d01010102250000")?;
    let p=meta.get(root.uid(0x0002)?,0x2f)?;
    p.only(&[0x3c0a,0x3b01,0x3b07,0x3b05,0x3b02,0x3b09,0x3b0a,0xffe1,0xffdf,0xffdd,0xffe0,0x3b0b,0x3b04,0x3b03,0x3b06])?;
    p.n(0x3b01,2,0x4949)?;p.n(0x3b07,4,1)?;p.n(0x3b05,2,0x0101)?;p.field(0x3b02,8)?;p.l(0x3b09,OP)?;
    p.rate(0xffdf,25)?;
    if p.text(0xffe1)?!="Kimo"||p.refs(0x3b0a,1)?[0]!=ul(if role==0{P_EC}else{A_EC})||p.refs(0x3b0b,1)?[0]!=ul("060e2b34040101010d01040101010100"){return Err(fail("Avid project/container/DMS metadata"))}
    meta.meta_ref(p.uid(0x3b04)?,"060e2b34025301010d01010101012200")?;
    let ident=meta.get(p.refs(0x3b06,1)?[0],0x30)?;
    ident.only(&[0x3c0a,0x3c09,0x3c06,0x3c01,0x3c02,0x3c04,0x3c05,0x3c07,0x3c08,0x3c03])?;
    ident.uid(0x3c09)?;ident.uid(0x3c05)?;ident.field(0x3c06,8)?;ident.field(0x3c07,9)?;ident.field(0x3c03,10)?;
    if ident.text(0x3c01)?!="BBC"||ident.text(0x3c02)?!="bmx"||!ident.text(0x3c04)?.starts_with("1.6.0"){return Err(fail("actual SDK author identity"))}ident.text(0x3c08)?;
    let content=meta.get(p.uid(0x3b03)?,0x18)?;content.only(&[0x3c0a,0x1901,0x1902])?;
    let ids=content.refs(0x1901,2)?;let mp=meta.get(ids[0],0x36)?;let fp=meta.get(ids[1],0x37)?;
    if mp.text(0x4402)?!=name{return Err(fail("actual requested clip label"))}
    let (material,files)=three(meta,mp,n,tc)?;
    let file=fp.mob(0x4401)?;
    if p.mob(0xffdd)?!=material||p.mob(0xffe0)?!=file||file!=files[role]{return Err(fail("Preface/material/source package cross-identity"))}
    fp.only(&[0x3c0a,0x4401,0x4405,0x4404,0xffda,0x4403,0x4701])?;
    fp.field(0x4405,8)?;fp.field(0x4404,8)?;project_tag(meta,fp)?;
    let rate=if role==0{25}else{48000};let dur=if role==0{n as u64}else{n as u64*AUDIO_FRAME as u64};
    let tr=meta.get(fp.refs(0x4403,1)?[0],0x3b)?;
    let source=track(meta,tr,1,if role==0{0x15010601}else{0x16010201},rate,dur,if role==0{P_DEF}else{A_DEF},if role==0{"V1"}else{"A1"},0x11)?;
    source.only(&[0x3c0a,0x0201,0x0202,0x1201,0x1101,0x1102])?;
    source.n(0x1201,8,0)?;source.n(0x1102,4,0)?;
    if source.field(0x1101,32)?!=[0;32]{return Err(fail("file source has unexpected external/tape dependency"))}
    let d=meta.get(fp.uid(0x4701)?,if role==0{0x28}else{0x48})?;
    d.l(0x3004,GENERIC)?;d.rate(0x3001,rate)?;d.n(0x3002,8,dur)?;d.n(0x3006,4,1)?;
    if role==0{
        d.only(&[0x3c0a,0x3004,0x3001,0x320e,0x3215,0x320c,0x3210,0x321a,0x3219,0x3303,0x3304,0x3305,0x3306,0xfff3,0xfff6,0x3201,0x3301,0x3203,0x3202,0x3209,0x3208,0x3205,0x3204,0x3206,0x3207,0x320a,0x320b,0x320d,0x3302,0x3308,0x3211,0x3006,0xfff4,0x3002])?;
        d.n(0x320e,8,(16u64<<32)|9)?;d.n(0x3215,1,4)?;d.n(0x320c,1,0)?;
        d.l(0x3210,"060e2b34040101010401010101020000")?;
        // The Avid AAF-compatible physical CodingEquations AUID uses
        // swapped SMPTE UL halves, not a different colour matrix.
        d.l(0x321a,"0401010102020000060e2b3404010101")?;d.l(0x3219,"060e2b34040101060401010103030000")?;
        d.l(0x3201,"060e2b34040101010e04020102040100")?;
        for(t,v)in [(0x3301,10),(0x3203,1920),(0x3202,1080),(0x3209,1920),(0x3208,1080),(0x3205,1920),(0x3204,1080),(0x3206,0),(0x3207,0),(0x320a,0),(0x320b,0),(0x3302,2),(0x3308,1),(0x3211,8192),(0x3304,64),(0x3305,940),(0x3306,897),(0xfff3,VC3 as u64),(0xfff6,1235),(0xfff4,n as u64*VC3 as u64)]{d.n(t,4,v)?;}
        d.n(0x3303,1,4)?;
        if hx(d.field(0x320d,16)?)!="00000002000000040000002a00000000"{return Err(fail("actual progressive video line map"))}
    }else{
        d.only(&[0x3c0a,0x3004,0x3001,0x3d03,0x3d07,0x3d01,0x3d0a,0x3d09,0x3006,0x3002])?;
        d.rate(0x3d03,48000)?;d.n(0x3d07,4,1)?;d.n(0x3d01,4,24)?;d.n(0x3d0a,2,3)?;d.n(0x3d09,4,144000)?;
    }
    let e=meta.get(content.refs(0x1902,1)?[0],0x23)?;
    e.only(&[0x3c0a,0x2701,0x3f06,0x3f07])?;if e.mob(0x2701)?!=file{return Err(fail("EssenceContainerData FilePackage reference"))}
    e.n(0x3f06,4,2)?;e.n(0x3f07,4,1)?;
    let actual=meta.sets.iter().filter(|q|!static_kind(q.key)).map(|q|q.uid(0x3c0a)).collect::<Result<BTreeSet<_>,_>>()?;
    if actual.len()!=25||*meta.used.borrow()!=actual{return Err(fail("unreachable or extra dynamic metadata graph"))}
    Ok(Graph{material_umid:hx(&material),file_umids:files.map(|v|hx(&v)),material_tracks:[1,2,3],local_file_track_id:1,actual_file_umid:hx(&file),material_timecode_frame:tc})
}

#[derive(Clone,Debug,PartialEq,Eq,Serialize)]
pub(super) struct Atom{pub sha256:String,pub bytes:u64,pub graph:Graph,pub index_edit_rate:u64,pub index_duration:u64,pub edit_unit_bytes:u64,pub essence_sha256:String,pub essence_bytes:u64,pub body_partition_offset:u64,pub footer_partition_offset:u64,pub essence_offset:u64}
pub(super) fn scan(path:&Path,role:usize,source:&wire::Foreign,cap:u64,label:&str)->Result<Atom,String>{
    if role>2||source.count==0||source.count>MAX_COUNT{return Err(fail("invalid reviewed source extent/role"))}
    let before=stamp(&fs::symlink_metadata(path).map_err(io)?)?;
    let mut s=Scan::open(path,cap)?;let n=source.count as usize;
    let ec=if role==0{P_EC}else{A_EC};let ee=if role==0{P_EE}else{A_EE};let body_kag=if role==0{131072}else{4096};
    let rate=if role==0{25}else{48000};let dur=if role==0{n as u64}else{n as u64*AUDIO_FRAME as u64};let unit=if role==0{VC3 as u64}else{3};
    let k=s.next()?;let h=part(&mut s,k,HEADER,256,0,0,ec)?;
    if h.header!=261920||h.index!=0||h.index_sid!=0||h.body_offset!=0||h.body_sid!=0||h.footer<=HEADER_END||h.footer>=s.len{return Err(fail("header partition byte/index bounds"))}
    let (meta,dir)=parse_meta(&mut s,&h)?;let g=graph(&meta,dir,role,n,source.timecode,label)?;drop(meta);
    let k=s.next()?;let bp=k.offset;let b=part(&mut s,k,BODY,body_kag,HEADER_END,0,ec)?;
    if b.footer!=h.footer||b.header!=0||b.index!=0||b.index_sid!=0||b.body_offset!=0||b.body_sid!=1{return Err(fail("body partition field chain"))}
    let f=s.next()?;s.fill(f)?;let k=s.next()?;
    if !is(&k.key,ee)||k.value%(body_kag as u64)!=0||k.len!=dur.checked_mul(unit).ok_or_else(||fail("essence size overflow"))?{return Err(fail("single clip-wrapped native essence KLV physical extent/alignment"))}
    let mut hash=Sha256::new();
    if role==0{
        let mut frame=vec![0u8;VC3];
        for row in &source.rows{
            s.read(&mut frame)?;wire::check_vc3(&frame)?;
            if sha256_hex(&frame)!=row.vc3_sha256{return Err(fail("native compressed picture coding unit changed"))}hash.update(&frame);
        }
    }else{
        let expected=if role==1{&source.left}else{&source.right};let mut block=vec![0u8;MONO];
        if expected.len()!=n*MONO{return Err(fail("reviewed source mono extent"))}
        for row in expected.chunks_exact(MONO){
            s.read(&mut block)?;if block!=row{return Err(fail("native mono PCM24 sample words changed or swapped"))}hash.update(&block);
        }
    }
    if s.pos!=k.value+k.len{return Err(fail("complete clip-wrapped payload missing bytes"))}let eh=hash.finish_hex();
    let f=s.next()?;s.fill(f)?;let foot=s.next()?;let fp=part(&mut s,foot,FOOTER,256,h.footer,bp,ec)?;
    if fp.footer!=h.footer||fp.header!=0||fp.index!=313||fp.index_sid!=2||fp.body_offset!=0||fp.body_sid!=0{return Err(fail("footer index bounds or chain"))}
    let f=s.next()?;s.fill(f)?;let i=s.next()?;
    if !is(&i.key,INDEX)||i.len!=80{return Err(fail("fixed CBE index KLV allocation"))}
    let idx=Set::parse(i,&s.val(i,80)?)?;
    idx.only(&[0x3c0a,0x3f0b,0x3f0c,0x3f0d,0x3f05,0x3f06,0x3f07])?;
    idx.uid(0x3c0a)?;idx.rate(0x3f0b,rate)?;idx.n(0x3f0c,8,0)?;idx.n(0x3f0d,8,dur)?;idx.n(0x3f05,4,unit)?;idx.n(0x3f06,4,2)?;idx.n(0x3f07,4,1)?;
    let f=s.next()?;s.fill(f)?;let rip=s.next()?;
    if rip.offset!=i.offset+fp.index||!is(&rip.key,RIP)||rip.len!=40{return Err(fail("footer index extent or RandomIndexPack"))}
    let v=s.val(rip,40)?;
    if b32(&v)!=0||b64(&v[4..])!=0||b32(&v[12..])!=1||b64(&v[16..])!=bp||b32(&v[24..])!=0||b64(&v[28..])!=h.footer||b32(&v[36..])!=65||s.pos!=s.len{return Err(fail("exact RIP partition offsets or EOF"))}
    if stamp(&s.file.metadata().map_err(io)?)?!=before||stamp(&fs::symlink_metadata(path).map_err(io)?)?!=before{return Err(fail("file changed during physical scan"))}
    let physical_sha=std::mem::replace(&mut s.hash,Sha256::new()).finish_hex();drop(s);
    let (_,sha,bytes)=read_guarded(path,None,false,Some((&physical_sha,before.bytes)),cap)?;
    if stamp(&fs::symlink_metadata(path).map_err(io)?)?!=before||bytes!=before.bytes{return Err(fail("file changed at complete physical hash"))}
    let want=if role==0{source.vc3_sha256.clone()}else if role==1{sha256_hex(&source.left)}else{sha256_hex(&source.right)};
    if eh!=want{return Err(fail("complete essence hash differs from reviewed input"))}
    Ok(Atom{sha256:sha,bytes,graph:g,index_edit_rate:rate,index_duration:dur,edit_unit_bytes:unit,essence_sha256:eh,essence_bytes:k.len,body_partition_offset:bp,footer_partition_offset:h.footer,essence_offset:k.value})
}
