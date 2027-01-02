//! Conditional schema38 for explicit reviewed AAF admission only. Pins
//! original AAF graph as an inert original; native source copies stay portable.
use super::*;
use serde::{Deserialize,Serialize};
const MAX_AUDIO_BYTES:u64=64<<20;
#[derive(Clone,Debug,PartialEq,Eq,Serialize,Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Member{
    asset_id:String,mob_id:String,slot:u32,kind:String,name:String,source_tc:i64,tc_slot:u32,native_count:i64,width:u32,height:u32,sha256:String,bytes:u64,
}
#[derive(Clone,Debug,PartialEq,Eq,Serialize,Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Binding{
    aaf_sha256:String,aaf_bytes:u64,graph_sha256:String,composition_mob_id:String,composition_frames:i64,composition_name:String,source_tc:i64,composition_tc_slot:u32,
    record_start:u64,source_members:Vec<Member>,
}
pub(super) fn graph(doc:&ExternalEdit)->Result<String,String>{
    let sources=doc.sources.iter().map(|s|json!({"mob":hex(&s.mob_id),"slot":s.slot_id,"name":s.name,"locator":s.locator,"kind":if s.kind==Kind::Picture{"picture"}else{"sound"},"count":s.native_count,"tc":s.source_timecode_start,"tc_slot":s.timecode_slot_id,"w":s.width,"h":s.height})).collect::<Vec<_>>();
    let rows=doc.rows.iter().map(|r|{
        let e=|v:&aaf::Edit|json!({"master":hex(&v.master_mob_id),"slot":v.master_slot_id,"source":v.source_index,"start":v.source_start});
        json!({"record":r.record_start,"count":r.frame_count,"picture":r.picture.as_ref().map(e),"audio":r.sound.as_ref().map(e)})
    }).collect::<Vec<_>>();
    let v=json!({"composition":hex(&doc.composition_mob_id),"name":doc.name,"timecode":doc.timecode_start,"tc_slot":doc.timecode_slot_id,"picture_slot":doc.picture_slot_id,"sound_slot":doc.sound_slot_id,
        "picture_track":doc.picture_track,"sound_track":doc.sound_track,"picture_label":doc.picture_name,"sound_label":doc.sound_name,"frame_count":doc.frame_count,"width":doc.width,"height":doc.height,"sources":sources,"rows":rows});
    Ok(sha256_hex(&serde_json::to_vec(&v).map_err(|e|e.to_string())?))
}
pub(super) fn register_admission(p:&mut Project,doc:&ExternalEdit,ids:&[String],sha:&str,aaf_bytes:u64,record:u64)->Result<String,String>{
    let id=p.gen_id("asset");let rel="source.aaf";
    let a=Asset{id:id.clone(),path:rel.into(),width:0,height:0,duration:doc.frame_count as f64/25.,fps:25.,origin:None,hash:None,kind:None,bin:None};
    let dir=p.base_dir.as_ref().ok_or("missing detached source directory")?;
    let fp=crate::proxy::Fingerprint{stamp:crate::proxy::stamp(&dir.join(rel))?,sha256:sha.to_owned()};
    if fp.stamp.bytes!=aaf_bytes{return Err("reviewed AAF snapshot extent changed".into())}
    p.editorial.pinned_media.insert(id.clone(),media_pins::make_reviewed_aaf_document_pin(&a,&fp)?);
    p.deps.get_or_insert_with(BTreeMap::new).insert(rel.into(),DepRecord{kind:"media".into(),rel_path:rel.into(),abs_hint:String::new(),size:aaf_bytes,sha256:sha.into(),hash_mode:"full".into(),status:"ok".into(),..Default::default()});
    p.assets.insert(id.clone(),a);
    let mut source_members=Vec::new();
    for (s,asset_id) in doc.sources.iter().zip(ids){
        let pin=p.editorial.pinned_media.get(asset_id).ok_or("missing reviewed AAF member pin")?;
        source_members.push(Member{asset_id:asset_id.clone(),mob_id:hex(&s.mob_id),slot:s.slot_id,kind:if s.kind==Kind::Picture{"picture".into()}else{"sound".into()},name:s.name.clone(),source_tc:s.source_timecode_start,tc_slot:s.timecode_slot_id,native_count:s.native_count,width:s.width,height:s.height,sha256:pin.sha256.clone(),bytes:pin.bytes});
    }
    p.editorial.verified_external_aaf.insert(id.clone(),Binding{aaf_sha256:sha.into(),aaf_bytes,graph_sha256:graph(doc)?,composition_mob_id:hex(&doc.composition_mob_id),composition_frames:doc.frame_count,composition_name:doc.name.clone(),source_tc:doc.timecode_start,composition_tc_slot:doc.timecode_slot_id,record_start:record,source_members});
    // This is a private detached candidate; the caller enrolls all exact
    // native picture evidence immediately, then validates the complete graph.
    Ok(id)
}
pub(crate) fn has_project(p:&Project)->bool{!p.editorial.verified_external_aaf.is_empty()}
fn member<'a>(p:&'a Project,id:&str)->Option<(&'a str,&'a Binding,Option<&'a Member>)>{
    for (original,b) in &p.editorial.verified_external_aaf{
        if original==id{return Some((original,b,None))}
        if let Some(s)=b.source_members.iter().find(|s|s.asset_id==id){return Some((original,b,Some(s)))}
    }None
}
pub(crate) fn registered_asset(p:&Project,id:&str)->bool{member(p,id).is_some()}
pub(crate) fn is_document_asset(p:&Project,id:&str)->bool{p.editorial.verified_external_aaf.contains_key(id)}
pub(crate) fn is_picture_member(p:&Project,id:&str)->bool{member(p,id).is_some_and(|(_,_,m)|m.is_some_and(|r|r.kind=="picture"))}
pub(crate) fn is_audio_member(p:&Project,id:&str)->bool{member(p,id).is_some_and(|(_,_,m)|m.is_some_and(|r|r.kind=="sound"))}
fn pin_asset<'a>(p:&'a Project,id:&str)->Result<(&'a media_pins::Pin,&'a Asset),String>{
    let (_,b,m)=member(p,id).ok_or("reviewed AAF source binding missing")?;
    let pin=p.editorial.pinned_media.get(id).ok_or("reviewed AAF complete source pin missing")?;
    let a=p.assets.get(id).ok_or("reviewed AAF source asset missing")?;
    let (sha,n,w,h,dur,ext)=if let Some(s)=m{
        let picture=s.kind=="picture";
        (&s.sha256,s.bytes,s.width,s.height,s.native_count as f64/if picture{25.}else{48000.},if picture{matches!(pin.extension.as_str(),"mov"|"mp4")}else{pin.extension=="wav"})
    }else{(&b.aaf_sha256,b.aaf_bytes,0,0,b.composition_frames as f64/25.,pin.extension=="aaf")};
    if !ext||a.id!=id||pin.sha256!=*sha||pin.bytes!=n||a.width!=w||a.height!=h||a.duration!=dur||a.fps!=25.||p.proxies.entries.contains_key(id){return Err("reviewed AAF source pin/raster/clock/original role differs".into())}
    Ok((pin,a))
}
fn file_from_member(m:&Member)->Result<FileSource,String>{
    if !hash(&m.mob_id){return Err("invalid stored AAF physical MobID".into())}
    let mut mob_id=[0u8;32];for (i,v) in mob_id.iter_mut().enumerate(){*v=u8::from_str_radix(&m.mob_id[i*2..i*2+2],16).map_err(|_|"invalid MobID")?;}
    Ok(FileSource{mob_id,slot_id:m.slot,name:m.name.clone(),locator:String::new(),kind:if m.kind=="picture"{Kind::Picture}else{Kind::Sound},native_count:m.native_count,source_timecode_start:m.source_tc,timecode_slot_id:m.tc_slot,width:m.width,height:m.height})
}
pub(crate) fn validate_project(p:&Project)->Result<(),String>{
    if !has_project(p){return Ok(())}
    if p.editorial.verified_external_aaf.len()>16||p.fps!=25.||!p.color_pipeline.enabled||!p.color_pipeline.linear_resample||p.color_pipeline.working_gamut!=0||p.color_pipeline.input_gamut!=0||p.color_pipeline.input_transfer!=8||p.render_quality!=RenderQuality::Current{
        return Err("reviewed external AAF requires exact original native highbit 25fps managed source policy".into())
    }
    media_pins::validate(p)?;
    let mut all=BTreeSet::new();let mut orig=BTreeSet::new();
    for (id,b) in &p.editorial.verified_external_aaf{
        if !all.insert(id.as_str())||!hash(&b.aaf_sha256)||!hash(&b.graph_sha256)||!hash(&b.composition_mob_id)||b.aaf_bytes==0||b.aaf_bytes>aaf::MAX_AAF_BYTES as u64||
            !(1..=MAX_RECORD as i64).contains(&b.composition_frames)||b.source_tc<0||b.source_tc.checked_add(b.composition_frames).is_none_or(|v|v>MAX_RECORD as i64)||b.record_start.checked_add(b.composition_frames as u64).is_none_or(|v|v>MAX_RECORD)||b.composition_tc_slot==0||b.composition_name.is_empty()||!(2..=16).contains(&b.source_members.len()){
            return Err("invalid reviewed AAF immutable document/clock binding".into())
        }
        orig.insert(id.as_str());pin_asset(p,id)?;
        let mut source_ids=BTreeSet::new();let(mut pictures,mut sounds)=(0,0);
        for m in &b.source_members{
            let picture=m.kind=="picture";
            let unit=if picture{1}else{1920};
            if !matches!(m.kind.as_str(),"picture"|"sound")||!hash(&m.mob_id)||!source_ids.insert((&m.mob_id,m.slot))||!all.insert(m.asset_id.as_str())||m.slot==0||m.tc_slot==0||m.tc_slot==m.slot||m.name.is_empty()||m.native_count<=0||m.native_count>aaf::MAX_SOURCE_FRAMES*unit||m.native_count%unit!=0||m.source_tc<0||m.source_tc.checked_add(m.native_count/unit).is_none_or(|v|v>MAX_RECORD as i64)||!hash(&m.sha256)||m.bytes==0||m.bytes>MAX_FILE||
                (picture&&(m.width!=p.width||m.height!=p.height))||(!picture&&(m.width!=0||m.height!=0||m.bytes>MAX_AUDIO_BYTES)){
                return Err("invalid reviewed AAF native physical file member or role".into())
            }
            pin_asset(p,&m.asset_id)?;
            if picture{pictures+=1;picture_clock(p,&m.asset_id,&file_from_member(m)?,&m.sha256,m.bytes)?;}
            else{sounds+=1;}
        }
        if pictures==0||sounds==0{return Err("reviewed AAF source needs picture and stereo native sound".into())}
    }
    fn used(p:&Project,c:&Clip)->bool{
        matches!(&c.source,Source::Media{asset} if registered_asset(p,asset))||matches!(&c.source,Source::Precomp{tracks,..} if tracks.iter().flat_map(|t|&t.clips).any(|c|used(p,c)))
    }
    if p.editorial.sequences.values().any(|s|s.tracks.iter().flat_map(|t|&t.clips).any(|c|used(p,c)))||
       p.editorial.sequence_versions.values().flat_map(|v|v.values()).any(|v|v.sources.values().any(|s|s.tracks.iter().flat_map(|t|&t.clips).any(|c|used(p,c))))||
       p.editorial.multicams.values().any(|g|g.angles.iter().any(|c|used(p,c))){
        return Err("reviewed AAF source may not detach into nested/canonical/multicam paths".into())
    }
    for c in p.tracks.iter().flat_map(|t|&t.clips){
        if let Source::Media{asset}=&c.source{
            if orig.contains(asset.as_str()){return Err("reviewed original AAF is an inert immutable provenance document, not playable media".into())}
            if is_audio_member(p,asset)&&c.props.get("audio_only").is_none_or(|v|v.base!=1.||!v.keys.is_empty()||!v.expr.is_empty()){
                return Err("reviewed external AAF PCM source requires an explicit sound-only clip".into())
            }
        }else if used(p,c){return Err("reviewed AAF source must stay in explicit top-level media clips".into())}
    }
    Ok(())
}
fn source_path(p:&Project,a:&Asset)->Result<PathBuf,String>{
    let path=crate::deps::resolve_path(p.base_dir.as_deref(),&a.path);
    if path.how==crate::deps::How::WindowsStyle{return Err("reviewed AAF member unavailable in this native path environment".into())}Ok(path.path)
}
fn max_bytes(m:Option<&Member>)->u64{
    match m{None=>aaf::MAX_AAF_BYTES as u64,Some(v) if v.kind=="sound"=>MAX_AUDIO_BYTES,_=>MAX_FILE}
}
pub(crate) fn fingerprint_path(p:&Project,a:&Asset,path:&Path)->Result<Option<crate::proxy::Fingerprint>,String>{
    let Some((_,_,m))=member(p,&a.id)else{return Ok(None)};
    let (pin,_)=pin_asset(p,&a.id)?;
    let before=guarded::stamp(&fs::symlink_metadata(path).map_err(io)?)?;
    let (_,sha,bytes)=guarded::read_guarded(path,None,false,None,pin.bytes.min(max_bytes(m)))?;
    if guarded::stamp(&fs::symlink_metadata(path).map_err(io)?)?!=before{return Err("reviewed AAF member changed after guarded fingerprint".into())}
    let modified_ns=before.modified.duration_since(std::time::UNIX_EPOCH).map_err(|e|e.to_string())?.as_nanos().to_string();
    Ok(Some(crate::proxy::Fingerprint{stamp:crate::proxy::Stamp{bytes,modified_ns},sha256:sha}))
}
pub(crate) fn original_identity(p:&Project,id:&str)->Result<Option<(PathBuf,crate::proxy::Fingerprint)>,String>{
    if !registered_asset(p,id){return Ok(None)}
    let (_,a)=pin_asset(p,id)?;let path=source_path(p,a)?;
    let fp=fingerprint_path(p,a,&path)?.ok_or("reviewed AAF member identity missing")?;
    Ok(Some((path,fp)))
}
pub(crate) fn package_copy(p:&Project,a:&Asset,src:&Path,dst:&Path)->Result<(),String>{
    let (pin,_)=pin_asset(p,&a.id)?;
    guarded::read_guarded(src,Some(dst),false,Some((&pin.sha256,pin.bytes)),pin.bytes)?;Ok(())
}
fn verify_graph(b:&Binding,bytes:&[u8])->Result<(),String>{
    crate::resource_limits::reserve(268<<20)?;
    let doc=aaf::read(bytes).map_err(|e|e.to_string())?;
    if graph(&doc)?!=b.graph_sha256||hex(&doc.composition_mob_id)!=b.composition_mob_id||doc.frame_count!=b.composition_frames||doc.name!=b.composition_name||doc.timecode_start!=b.source_tc||doc.timecode_slot_id!=b.composition_tc_slot||doc.sources.len()!=b.source_members.len(){
        return Err("persisted AAF provenance differs from actual reviewed physical graph".into())
    }
    for (s,m) in doc.sources.iter().zip(&b.source_members){
        let mut stored=file_from_member(m)?;stored.locator=s.locator.clone();
        if *s!=stored{return Err("persisted AAF physical member association differs from original graph".into())}
    }Ok(())
}
pub(crate) fn inspect_reviewed_member(p:&Project,a:&Asset,path:&Path)->Result<bool,String>{
    let Some((_,b,m))=member(p,&a.id)else{return Ok(false)};
    let (pin,_)=pin_asset(p,&a.id)?;
    if m.is_none(){
        let (bytes,_,_)=guarded::read_guarded(path,None,true,Some((&pin.sha256,pin.bytes)),aaf::MAX_AAF_BYTES as u64)?;
        verify_graph(b,&bytes)?;
    }else{
        guarded::read_guarded(path,None,false,Some((&pin.sha256,pin.bytes)),max_bytes(m))?;
        if let Some(m)=m{
            if m.kind=="picture"{picture_clock(p,&a.id,&file_from_member(m)?,&m.sha256,m.bytes)?;}
            else{
                // This is only a pinned private or explicitly reviewed source,
                // inspect metadata from a private copy, never probe mutable live path.
                let root=fs::canonicalize(std::env::temp_dir()).map_err(io)?;
                let scratch=guarded::stage(&root.join(format!(".kimo-verified-aaf-clock-unused-{}",std::process::id())))?;
                let frozen=scratch.path.join("source.wav");
                guarded::read_guarded(path,Some(&frozen),false,Some((&pin.sha256,pin.bytes)),MAX_AUDIO_BYTES)?;
                let c=crate::audio::native_pcm::inspect_source(&frozen,pin.bytes,&pin.sha256)?;
                if c.rate!=48000||c.channels!=2||c.bits!=24||c.float||c.frames!=m.native_count as u64{return Err("actual reviewed AAF stereo PCM source clock differs".into())}
                scratch.check()?;
            }
        }
    }Ok(true)
}
fn full(p:&Project,id:&str)->Result<(),String>{
    let (pin,a)=pin_asset(p,id)?;
    let path=source_path(p,a)?;
    guarded::read_guarded(&path,None,false,Some((&pin.sha256,pin.bytes)),pin.bytes)?;Ok(())
}
pub(crate) fn verify_audio_member(p:&Project,id:&str)->Result<bool,String>{
    if let Some((orig,_,Some(m)))=member(p,id){
        if m.kind=="sound"{full(p,orig)?;full(p,id)?;return Ok(true)}
    }Ok(false)
}
pub(crate) fn uses_sound(p:&Project)->bool{
    has_project(p)&&p.tracks.iter().filter(|t|!crate::model::effective_mute(&p.tracks,t)).flat_map(|t|&t.clips).any(|c|!c.audio.mute&&matches!(&c.source,Source::Media{asset}if is_audio_member(p,asset)))
}
pub(crate) fn verify_used_sound(p:&Project)->Result<(),String>{
    if !has_project(p){return Ok(())}
    let ids=p.tracks.iter().filter(|t|!crate::model::effective_mute(&p.tracks,t)).flat_map(|t|&t.clips).filter(|c|!c.audio.mute).filter_map(|c|match &c.source{Source::Media{asset}if is_audio_member(p,asset)=>Some(asset.as_str()),_=>None}).collect::<BTreeSet<_>>();
    for id in ids{verify_audio_member(p,id)?;}
    Ok(())
}
pub(crate) fn verify_used(p:&Project)->Result<(),String>{
    if !has_project(p){return Ok(())}
    // Track mute controls audio, not the visibility of a picture. Conservatively
    // pin all registered source members, including those on muted tracks.
    let ids=p.tracks.iter().flat_map(|t|&t.clips).filter_map(|c|match &c.source{Source::Media{asset}if registered_asset(p,asset)=>Some(asset.as_str()),_=>None}).collect::<BTreeSet<_>>();
    let mut parents=BTreeSet::new();
    for id in ids{if let Some((original,_,_))=member(p,id){if parents.insert(original){full(p,original)?;}full(p,id)?;}}
    Ok(())
}
pub(crate) fn decode_reviewed_audio(p:&Project,id:&str,c:&Clip)->Result<Vec<f32>,crate::audio::AudioError>{
    use crate::audio::AudioError;
    if !verify_audio_member(p,id)?{return Err(AudioError::InvalidInput("explicit reviewed AAF stereo source missing".into()))}
    let(pin,a)=pin_asset(p,id)?;let live=source_path(p,a)?;
    let root=fs::canonicalize(std::env::temp_dir()).map_err(io)?;
    let scratch=guarded::stage(&root.join(format!(".kimo-reviewed-aaf-audio-unused-{}",std::process::id())))?;
    let frozen=scratch.path.join("source.wav");
    guarded::read_guarded(&live,Some(&frozen),false,Some((&pin.sha256,pin.bytes)),MAX_AUDIO_BYTES)?;
    scratch.check()?;
    guarded::read_guarded(&frozen,None,false,Some((&pin.sha256,pin.bytes)),MAX_AUDIO_BYTES)?;
    let pcm=crate::audio::strict_decode(frozen.to_str().ok_or_else(||"reviewed AAF snapshot path invalid UTF8".to_string())?,c)?;
    scratch.check()?;
    guarded::read_guarded(&frozen,None,false,Some((&pin.sha256,pin.bytes)),MAX_AUDIO_BYTES)?;
    verify_audio_member(p,id)?;
    Ok(pcm)
}
pub(crate) fn guard_editorial_handoff(p:&Project,name:&str,args:&Value)->Result<(),String>{
    if !has_project(p){return Ok(())}
    if name=="export_template_package"{return Err("generic template cannot detach reviewed AAF original provenance".into())}
    if matches!(name,"export_edl"|"export_reel_edl"|"export_verified_otio"|"export_verified_linked_otio"|"export_timeline"|"export_aaf"){
        if name=="export_aaf"&&args.get("audio_post").and_then(Value::as_bool)==Some(true){return Ok(())}
        // Only tools whose actual implementation selects a track may narrow
        // the guard by track_id. Unknown extra fields must never bypass a
        // whole-timeline or group-selected export's provenance restriction.
        let relevant=if name=="export_verified_linked_otio" {
            args.get("group_ids").and_then(Value::as_array).is_none_or(|groups|groups.iter().any(|v|v.as_str().and_then(|id|p.editorial.av_links.get(id)).is_some_and(|g|serde_json::to_value(g).ok().and_then(|q|q.get("members").and_then(Value::as_array).cloned()).is_none_or(|members|members.iter().any(|m|m.get("asset_id").and_then(Value::as_str).is_none_or(|id|registered_asset(p,id)))))))
        }else{
            let track=if matches!(name,"export_edl"|"export_reel_edl"|"export_verified_otio"){args.get("track_id").and_then(Value::as_str)}else{None};
            p.tracks.iter().filter(|t|track.is_none_or(|s|s==t.id)).flat_map(|t|&t.clips).any(|c|matches!(&c.source,Source::Media{asset}if registered_asset(p,asset)))
        };
        if relevant{return Err("generic locator handoff cannot preserve reviewed foreign AAF MobID/slot provenance; keep original verified project/package".into())}
    }Ok(())
}

/// Actual admitted picture source identity for a native transition. Never
/// authorize an arbitrary regular decoder, a different source role or proxy.
pub(crate) fn picture_transition_identity(p:&Project,id:&str)->Result<(u64,String),String>{
    let (original,b,Some(m))=member(p,id).ok_or("reviewed AAF transition picture binding missing")? else{return Err("reviewed AAF transition requires a native picture member".into())};
    if m.kind!="picture"||m.native_count<=0{return Err("reviewed AAF transition source is not native picture".into())}
    pin_asset(p,original)?;pin_asset(p,id)?;
    Ok((m.native_count as u64,sha256_hex(&serde_json::to_vec(&(original,b,m)).map_err(|e|e.to_string())?)))
}
pub(crate) fn verify_picture_transition_source(p:&Project,id:&str)->Result<(),String>{
    picture_transition_identity(p,id)?;
    let (orig,_,_)=member(p,id).ok_or("reviewed AAF transition source missing")?;
    full(p,orig)?;full(p,id)?;Ok(())
}

/// Exact role/count and original parent for explicit linked slide admission.
/// The proof verifies actual sealed source bytes and independently admitted
/// native clock, not a duration inferred from a decoder or clip.
pub(crate) fn slide_source_extent(p:&Project,id:&str,picture:bool)->Result<(String,i64),String>{
    let (original,_,Some(m))=member(p,id).ok_or("reviewed AAF slide source binding missing")? else{return Err("slide requires physical AAF picture/sound source".into())};
    if (m.kind=="picture")!=picture || m.native_count<=0 || !matches!(m.kind.as_str(),"picture"|"sound"){return Err("reviewed AAF slide source role differs".into())}
    pin_asset(p,original)?;
    let(_,a)=pin_asset(p,id)?;
    if !inspect_reviewed_member(p,a,&source_path(p,a)?)?{return Err("missing reviewed native AAF slide source clock".into())}
    if picture {
        if crate::render::original_vfr::aaf_dissolve_identity(p,id)?.0!=m.native_count as u64{return Err("reviewed AAF slide physical picture inventory differs".into())}
        crate::render::original_vfr::verify_aaf_cfr25_physical_map(p,id)?;
    }
    Ok((original.to_owned(),m.native_count))
}
pub(crate) fn slide_verify_parent(p:&Project,id:&str)->Result<(),String>{
    if !is_document_asset(p,id){return Err("reviewed AAF slide has no physical parent document".into())}
    let(_,a)=pin_asset(p,id)?;
    if !inspect_reviewed_member(p,a,&source_path(p,a)?)?{return Err("reviewed AAF slide original graph is unavailable".into())}Ok(())
}
pub(crate) fn slide_verify_live(p:&Project,id:&str)->Result<(),String>{full(p,id)}
