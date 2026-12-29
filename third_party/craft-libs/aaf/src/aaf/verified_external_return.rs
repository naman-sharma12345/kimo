//! Exact cut-only standard external AAF editorial return. A previously
//! admitted genuine physical source graph supplies Master/File SourceMob
//! identities, typed descriptors and native source timecodes. No permissive
//! composition flattening, rate projection, or source re-authoring.
use super::*;
use super::super::store::utf16z;
use crate::Identity;
pub const MAX_RETURN_TEMPLATE_BYTES:usize=8<<20;

#[derive(Clone,Debug)]
pub struct ReturnSpec {
    pub composition_mob_id:Mob,
    pub generation_auid:[u8;16],
    pub timestamp:[u8;8],
    pub composition_name:String,
    pub picture_name:String,
    pub sound_name:String,
    pub timecode_start:i64,
    pub frame_count:i64,
    /// Exact sequence-relative record rows in picture frames, with original
    /// graph source index, MasterMob/slot, and native file source start.
    pub rows:Vec<Row>,
    /// Used original source index -> deterministic relative media URI.
    pub locators:BTreeMap<usize,String>,
}
#[derive(Debug)]
pub struct Returned {
    pub bytes:Vec<u8>,
    pub observed:ExternalEdit,
}
fn property_mut(o:&mut Obj,p:u16)->Result<&mut Value>{
    o.props.iter_mut().find(|(tag,_)|*tag==p).map(|(_,v)|v).ok_or_else(||bad(format!("missing retained standard property {p:04x}")))
}
fn strong_mut(o:&mut Obj,p:u16)->Result<&mut Obj>{
    match property_mut(o,p)?{Value::Strong(q)=>Ok(q.as_mut()),_=>Err(bad("expected retained standard strong reference"))}
}
fn vec_mut(o:&mut Obj,p:u16)->Result<&mut Vec<Obj>>{
    match property_mut(o,p)?{Value::StrongVec(v)=>Ok(v),_=>Err(bad("expected retained standard strong vector"))}
}
fn set_mut(o:&mut Obj,p:u16,key:u16)->Result<&mut Vec<Obj>>{
    match property_mut(o,p)?{Value::StrongSet(v,k) if *k==key=>Ok(v),_=>Err(bad("expected retained standard identity-indexed set"))}
}
fn validate_name(s:&str)->Result<()>{
    if s.trim().is_empty()||s.encode_utf16().count()>2048||s.chars().any(char::is_control){return Err(bad("invalid explicit AAF return composition/track/author name"))}Ok(())
}
fn validate_id(spec:&ReturnSpec)->Result<()>{
    let id=spec.composition_mob_id;
    if id[..12]!=[0x06,0x0a,0x2b,0x34,0x01,0x01,0x01,0x05,0x01,0x01,0x0f,0x20]||id[12..16]!=[0x13,0,0,0]||id[23]&0xf0!=0x40||id[24]&0xc0!=0x80
        ||spec.generation_auid==[0;16]||spec.generation_auid[7]&0xf0!=0x40||spec.generation_auid[8]&0xc0!=0x80{return Err(bad("fresh standard composition UMID and generation UUID required"))}
    let t=spec.timestamp;let year=i16::from_le_bytes([t[0],t[1]]);
    let leap=year%4==0&&(year%100!=0||year%400==0);
    let days=match t[2]{1|3|5|7|8|10|12=>31,4|6|9|11=>30,2 if leap=>29,2=>28,_=>0};
    if !(1970..=9999).contains(&year)||t[3]==0||t[3]>days||t[4]>23||t[5]>59||t[6]>59||t[7]>249{return Err(bad("invalid standard explicit author timestamp"))}
    for n in [&spec.composition_name,&spec.picture_name,&spec.sound_name]{validate_name(n)?;}
    if spec.frame_count<=0||spec.frame_count>MAX_RECORD||spec.timecode_start<0||spec.timecode_start.checked_add(spec.frame_count).is_none_or(|v|v>MAX_RECORD){return Err(bad("return composition timecode or record duration outside exact day"))}Ok(())
}
fn relative_uri(uri:&str,k:Kind,mob:&Mob)->Result<()>{
    let tail=uri.strip_prefix("media/").ok_or_else(||bad("return locator must be deterministic relative media URI"))?;
    let (identity,ext)=tail.split_once('.').ok_or_else(||bad("return locator missing exact suffix"))?;
    let (sha,mob_hex)=identity.split_once('-').ok_or_else(||bad("return locator must separate full content and physical file MobID"))?;
    let expected_mob=mob.iter().map(|v|format!("{v:02x}")).collect::<String>();
    if sha.len()!=64||!sha.bytes().all(|c|c.is_ascii_digit()||matches!(c,b'a'..=b'f'))||mob_hex!=expected_mob||match k{Kind::Picture=>!matches!(ext,"mov"|"mp4"),Kind::Sound=>ext!="wav"}{
        return Err(bad("relative source locator must be full lowercase content identity, exact file MobID and native extension"))
    }Ok(())
}
fn masters(doc:&ExternalEdit)->Result<BTreeMap<usize,(Mob,u32)>>{
    let mut known=BTreeMap::new();
    for r in &doc.rows{
        for e in [&r.picture,&r.sound].into_iter().flatten(){
            let key=(e.master_mob_id,e.master_slot_id);
            if known.insert(e.source_index,key).is_some_and(|old|old!=key){return Err(bad("original physical source has ambiguous MasterMob/slot identity"))}
        }
    }
    if known.len()!=doc.sources.len(){return Err(bad("original source graph closure incomplete"))}
    Ok(known)
}
fn validate_rows(doc:&ExternalEdit,spec:&ReturnSpec,known:&BTreeMap<usize,(Mob,u32)>)->Result<BTreeSet<usize>>{
    if spec.rows.is_empty()||spec.rows.len()>MAX_PAIRS{return Err(bad("return exact paired component count outside bound"))}
    let mut used=BTreeSet::new();let mut at=0i64;
    for r in &spec.rows{
        if r.record_start!=at||r.frame_count<=0||r.picture.is_some()!=r.sound.is_some(){return Err(bad("return rows require complete consecutive paired cut/filler boundaries"))}
        at=at.checked_add(r.frame_count).filter(|v|*v<=spec.frame_count).ok_or_else(||bad("return paired components exceed explicit record extent"))?;
        for (k,e) in [(Kind::Picture,&r.picture),(Kind::Sound,&r.sound)]{
            if let Some(e)=e{
                let f=doc.sources.get(e.source_index).ok_or_else(||bad("return source index not in reviewed original graph"))?;
                let master=known.get(&e.source_index).ok_or_else(||bad("return source MasterMob missing"))?;
                let n=r.frame_count.checked_mul(k.units()).ok_or_else(||bad("return native source length overflow"))?;
                if f.kind!=k||*master!=(e.master_mob_id,e.master_slot_id)||e.source_start<0||e.source_start.checked_add(n).is_none_or(|end|end>f.native_count){
                    return Err(bad("return edit changes physical MasterMob/source slot or exceeds original native handles"))
                }
                used.insert(e.source_index);
            }
        }
    }
    if at!=spec.frame_count||used.is_empty()||used.len()!=spec.locators.len(){return Err(bad("return sequence extent/source locator mapping incomplete"))}
    for i in &used{relative_uri(spec.locators.get(i).ok_or_else(||bad("used return source lacks relative locator"))?,doc.sources[*i].kind,&doc.sources[*i].mob_id)?;}
    Ok(used)
}
fn component(k:Kind,len:i64,e:&Option<Edit>)->Obj{
    let kind=if k==Kind::Picture{ddef::PICTURE}else{ddef::SOUND};
    let z=Obj::new(if e.is_some(){cls::SOURCE_CLIP}else{cls::FILLER})
        .with(pid::DATA_DEFINITION,Value::Weak(path::DATA_DEFS.to_vec(),pid::IDENTIFICATION,kind.to_vec()))
        .data_prop(pid::LENGTH,len.to_le_bytes().to_vec());
    if let Some(e)=e{z.data_prop(pid::SOURCE_ID,e.master_mob_id.to_vec()).data_prop(pid::SOURCE_MOB_SLOT_ID,e.master_slot_id.to_le_bytes().to_vec()).data_prop(pid::START_TIME,e.source_start.to_le_bytes().to_vec())}
    else{z}
}
fn locator(m:&mut Obj,uri:&str)->Result<()>{
    let d=strong_mut(m,pid::ESSENCE_DESCRIPTION)?;let l=vec_mut(d,pid::LOCATOR)?;
    if l.len()!=1||l[0].class!=cls::NETWORK_LOCATOR{return Err(bad("retained original file locator shape differs"))}
    l[0].set(pid::URL_STRING,Value::Data(utf16z(uri)));Ok(())
}
fn edit_composition(c:&mut Obj,doc:&ExternalEdit,spec:&ReturnSpec)->Result<()>{
    c.set(pid::MOB_ID,Value::Data(spec.composition_mob_id.to_vec()));
    c.set(pid::MOB_NAME,Value::Data(utf16z(&spec.composition_name)));
    c.set(pid::MOB_CREATION_TIME,Value::Data(spec.timestamp.to_vec()));
    c.set(pid::MOB_LAST_MODIFIED,Value::Data(spec.timestamp.to_vec()));
    let slots=vec_mut(c,pid::SLOTS)?;
    for s in slots{
        let id=u32p(s,pid::SLOT_ID)?;
        if id==doc.timecode_slot_id{
            let q=strong_mut(s,pid::SEGMENT)?;
            q.set(pid::TC_START,Value::Data(spec.timecode_start.to_le_bytes().to_vec()));
            q.set(pid::LENGTH,Value::Data(spec.frame_count.to_le_bytes().to_vec()));
        }else{
            let (k,label)=if id==doc.picture_slot_id{(Kind::Picture,&spec.picture_name)}
                else if id==doc.sound_slot_id{(Kind::Sound,&spec.sound_name)}
                else{return Err(bad("unexpected retained original composition slot"))};
            s.set(pid::SLOT_NAME,Value::Data(utf16z(label)));
            let q=strong_mut(s,pid::SEGMENT)?;
            q.set(pid::LENGTH,Value::Data((spec.frame_count*k.units()).to_le_bytes().to_vec()));
            let rows=spec.rows.iter().map(|r|component(k,r.frame_count*k.units(),if k==Kind::Picture{&r.picture}else{&r.sound})).collect();
            q.set(pid::COMPONENTS,Value::StrongVec(rows));
        }
    }Ok(())
}
fn ident(i:&Identity<'_>,s:&ReturnSpec)->Result<Obj>{
    for v in [i.company,i.product,i.version,i.platform]{validate_name(v)?;}
    if i.product_id==[0;16]{return Err(bad("actual Kimo author product identity missing"))}
    Ok(Obj::new(cls::IDENTIFICATION)
        .data_prop(pid::COMPANY_NAME,utf16z(i.company))
        .data_prop(pid::PRODUCT_NAME,utf16z(i.product))
        .data_prop(pid::PRODUCT_VERSION_STRING,utf16z(i.version))
        .data_prop(pid::PRODUCT_ID,i.product_id.to_vec())
        .data_prop(pid::DATE,s.timestamp.to_vec())
        .data_prop(pid::PLATFORM,utf16z(i.platform))
        .data_prop(pid::GENERATION_AUID,s.generation_auid.to_vec()))
}
fn physical_mobs(root:&Obj)->Result<&[Obj]>{
    set(strong(strong(root,pid::ROOT_HEADER)?,pid::CONTENT)?,pid::MOBS,pid::MOB_ID)
}
/// Return a real standard AAF with the original verified metadata dictionary,
/// exact used whole File/MasterMob graph and source descriptors/timecodes. The
/// only edited non-composition source property is each NetworkLocator URL.
/// The caller must separately verify and copy all original pinned bytes.
pub fn write_return(original:&[u8],spec:&ReturnSpec,identity:&Identity<'_>)->Result<Returned>{
    if original.len()>MAX_RETURN_TEMPLATE_BYTES{return Err(bad("verified external AAF return template exceeds bounded 8 MiB"))}
    validate_id(spec)?;
    let doc=super::read(original)?;
    let known=masters(&doc)?;
    let used=validate_rows(&doc,spec,&known)?;
    let mut root=store::read_verified_return_template(original).map_err(bad)?;
    let meta=strong(&root,pid::ROOT_META_DICTIONARY)?.clone();
    let dictionary=strong(strong(&root,pid::ROOT_HEADER)?,pid::DICTIONARY)?.clone();
    let file_ids=used.iter().map(|i|(doc.sources[*i].mob_id,*i)).collect::<BTreeMap<_,_>>();
    let master_ids=used.iter().map(|i|known.get(i).map(|(m,_)|*m).ok_or_else(||bad("missing used MasterMob"))).collect::<Result<BTreeSet<_>>>()?;
    let mut expected_source_graph=BTreeMap::new();
    let header=strong_mut(&mut root,pid::ROOT_HEADER)?;
    header.set(pid::LAST_MODIFIED,Value::Data(spec.timestamp.to_vec()));
    let authors=vec_mut(header,pid::IDENTIFICATION_LIST)?;
    if authors.is_empty()||authors.len()>64||authors.iter().any(|i|i.class!=cls::IDENTIFICATION||i.data(pid::GENERATION_AUID)==Some(spec.generation_auid.as_slice())){
        return Err(bad("source header lacks bounded original author identities or fresh generation UUID collision"))
    }
    authors.push(ident(identity,spec)?);
    let authors_expected=authors.clone();
    let content=strong_mut(header,pid::CONTENT)?;
    let mobs=set_mut(content,pid::MOBS,pid::MOB_ID)?;
    let mut new_mobs=Vec::new();
    let mut found_comp=false;
    for mut m in std::mem::take(mobs){
        let id=data::<32>(&m,pid::MOB_ID)?;
        if id==spec.composition_mob_id{return Err(bad("fresh composition MobID collides with original graph"))}
        if m.class==cls::COMPOSITION_MOB{
            if id!=doc.composition_mob_id||found_comp{return Err(bad("wrong retained original composition"))}
            edit_composition(&mut m,&doc,spec)?;found_comp=true;new_mobs.push(m);
        }else if let Some(i)=file_ids.get(&id){
            locator(&mut m,spec.locators.get(i).ok_or_else(||bad("used file source missing URI"))?)?;
            expected_source_graph.insert(id,m.clone());new_mobs.push(m);
        }else if master_ids.contains(&id){
            expected_source_graph.insert(id,m.clone());new_mobs.push(m);
        }
    }
    if !found_comp||expected_source_graph.len()!=used.len()*2{return Err(bad("incomplete used source/master graph in return"))}
    *mobs=new_mobs;
    // CFB small sectors keep a bounded metadata template bounded in actual
    // serialized size; standard pyaaf/AAF consumers can read this profile.
    let bytes=store::write(&root,craft_cfb::Version::V3).map_err(bad)?;
    drop(root);
    if bytes.is_empty()||bytes.len()>MAX_AAF_BYTES{return Err(bad("actual emitted AAF exceeds bounded native document cap"))}
    let physical=store::read_verified_return_template(&bytes).map_err(bad)?;
    if *strong(&physical,pid::ROOT_META_DICTIONARY)?!=meta||
       *strong(strong(&physical,pid::ROOT_HEADER)?,pid::DICTIONARY)?!=dictionary||
       list(strong(&physical,pid::ROOT_HEADER)?,pid::IDENTIFICATION_LIST)?!=authors_expected.as_slice(){
        return Err(bad("reopened standard metadata dictionary, definitions or author history changed"))
    }
    for m in physical_mobs(&physical)?{
        if m.class==cls::COMPOSITION_MOB{continue}
        let id=data::<32>(m,pid::MOB_ID)?;
        if expected_source_graph.remove(&id).as_ref()!=Some(m){return Err(bad("reopened immutable standard source graph changed beyond reviewed locator"))}
    }
    if !expected_source_graph.is_empty(){return Err(bad("reopened standard source/master closure missing"))}
    drop(physical);
    let observed=super::read(&bytes)?;
    if observed.composition_mob_id!=spec.composition_mob_id||observed.name!=spec.composition_name||observed.picture_name!=spec.picture_name||observed.sound_name!=spec.sound_name||observed.timecode_start!=spec.timecode_start||observed.frame_count!=spec.frame_count||
        observed.timecode_slot_id!=doc.timecode_slot_id||observed.picture_slot_id!=doc.picture_slot_id||observed.sound_slot_id!=doc.sound_slot_id||observed.picture_track!=doc.picture_track||observed.sound_track!=doc.sound_track||observed.width!=doc.width||observed.height!=doc.height||observed.sources.len()!=used.len()||observed.rows.len()!=spec.rows.len(){
        return Err(bad("reopened standard composition/record/source descriptor differs"))
    }
    for s in &observed.sources{
        let i=*file_ids.get(&s.mob_id).ok_or_else(||bad("reopened unexpected native source MobID"))?;
        let mut expected=doc.sources[i].clone();expected.locator=spec.locators.get(&i).ok_or_else(||bad("expected URI missing"))?.clone();
        if *s!=expected{return Err(bad("reopened file SourceMob descriptor/native clock differs"))}
    }
    for (want,got) in spec.rows.iter().zip(&observed.rows){
        if (want.record_start,want.frame_count)!=(got.record_start,got.frame_count){return Err(bad("reopened actual paired record interval changed"))}
        for (a,b) in [(&want.picture,&got.picture),(&want.sound,&got.sound)]{
            match (a,b){
                (Some(a),Some(b)) if a.master_mob_id==b.master_mob_id&&a.master_slot_id==b.master_slot_id&&a.source_start==b.source_start
                    && doc.sources.get(a.source_index).map(|s|s.mob_id)==observed.sources.get(b.source_index).map(|s|s.mob_id)=>{},
                (None,None)=>{},
                _=>return Err(bad("reopened physical SourceClip native handle or filler differs")),
            }
        }
    }
    Ok(Returned{bytes,observed})
}
