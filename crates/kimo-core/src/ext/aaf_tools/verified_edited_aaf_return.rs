//! Exact standard AAF cut-only return from the actual reviewed native AAF
//! project. No implicit correction, retime, effects, locator guessing, or
//! loss of the original immutable reviewed file graph.
use super::*;
use aaf::return_edit::{self as writer,ReturnSpec};
use serde::Deserialize;
use std::sync::atomic::{AtomicU64,Ordering};
use std::time::{SystemTime,UNIX_EPOCH};
const STEP:i64=1920;
const MAX_ROWS:usize=1024;
const EXTENT_NAME:&str="AAF record extent (transparent, silent)";
#[derive(Deserialize)]
struct MemberRecord{
    asset_id:String,mob_id:String,slot:u32,kind:String,name:String,source_tc:i64,tc_slot:u32,native_count:i64,width:u32,height:u32,sha256:String,bytes:u64,
}
#[derive(Deserialize)]
struct Admission{
    aaf_sha256:String,aaf_bytes:u64,graph_sha256:String,composition_mob_id:String,composition_frames:i64,
    composition_name:String,source_tc:i64,composition_tc_slot:u32,source_members:Vec<MemberRecord>,
}
#[derive(Deserialize)]
struct LinkMember{
    clip_id:String,track_id:String,asset_id:String,picture:bool,start:i64,end:i64,source_in:i64,
}
#[derive(Deserialize)]
struct LinkGroup{
    rate_num:u32,rate_den:u32,ticks_per_second:i64,members:Vec<LinkMember>,
}
struct Cut{
    start:i64,end:i64,picture:aaf::Edit,sound:aaf::Edit,picture_clip:String,sound_clip:String,group_id:String,
}
struct Plan{
    rows:Vec<aaf::Row>,project_rows:Vec<Value>,
    picture_name:String,sound_name:String,
}
fn checked_frame(t:f64)->Result<u64,String>{
    let x=t*25.;let n=x.round();
    if !t.is_finite()||x<0.||n>MAX_RECORD as f64||(x-n).abs()>8.*f64::EPSILON*x.abs().max(1.){
        return Err("AAF return record extent not on exact 25fps frame grid".into())
    }Ok(n as u64)
}
fn neutral_project(p:&Project,pt:&Track,st:&Track)->Result<(),String>{
    validate_project(p)?;
    crate::av_link::validate(p)?;
    crate::render::original_vfr::validate_project(p)?;
    if crate::ext::verified_op1a_source::has_picture_dissolves(p)
        ||crate::av_link::managed_recorder_crossfade_has(p){
        return Err("exact standard AAF cut return cannot omit active native source-handle picture dissolves or managed recorder crossfades; print/review or remove transitions first".into())
    }
    if p.tracks.iter().any(|t|t.solo)||pt.muted||st.muted{
        return Err("return requires the complete audible/visible selected picture and stereo tracks alone; no muted selected or solo scope".into())
    }
    let mut color=crate::color::pipeline::Pipeline::default();
    color.enabled=true;color.linear_resample=true;color.input_gamut=0;color.input_transfer=8;color.working_gamut=0;color.output_gamut=0;color.output_transfer=1;color.reference_white=100.;
    if p.color_pipeline!=color||p.ocio_view_delivery.is_some()||p.display_finish.is_some()||p.hdr_tonemap||p.frame_blend_conform||p.color_tag_sanity||p.auto_motion_blur!=0.
        ||p.comp3d.as_ref().is_some_and(|v|v.enabled)||!p.links.is_empty()||!p.expr_scripts.is_empty()||!p.occluders.is_empty()||!p.track_mix.is_empty()||p.surround_mix.is_some()
        ||p.master_speech_level!=0.||p.master_speech_level_scope_end!=0.||p.linear_blend {
        return Err("exact cut-only AAF return refuses authored global color/compositing, transition, mixer or mastering processing instead of dropping it".into())
    }
    if !p.grade_scopes.timeline.is_empty()||pt.clips.iter().chain(&st.clips).any(|c|p.grade_scopes.clip_has_grade(&c.id)){
        return Err("exact cut-only AAF return refuses authored clip/group/timeline grade scopes instead of dropping them".into())
    }
    let hidden=crate::render::hidden_ids(p);
    if pt.clips.iter().any(|c|hidden.contains(c.id.as_str())||!crate::editorial::caption_visible(p,&c.id)){
        return Err("exact cut-only AAF return refuses hidden picture sources or suppressed caption scope instead of changing visibility".into())
    }
    // Track mute suppresses audio only: a muted video/solid/effect layer is
    // still composited. Do not assume muted extras are visually inert. Only
    // the actual W41-shaped transparent/silent record-extent carrier or empty
    // tracks are allowed outside the explicitly reviewed linked cut.
    for t in p.tracks.iter().filter(|t|t.id!=pt.id&&t.id!=st.id&&!t.clips.is_empty()){
        if !t.muted||t.clips.len()!=1||plain_clip(&t.clips[0],false,EXTENT_NAME,true).is_err()||p.grade_scopes.clip_has_grade(&t.clips[0].id){
            return Err("exact cut-only AAF return refuses extra picture/sound layers, including visually active muted tracks; only neutral transparent silent record extent is allowed".into())
        }
    }
    if !p.markers.is_empty(){return Err("exact cut-only AAF return does not silently omit project markers".into())}
    Ok(())
}
fn plain_clip(c:&Clip,picture:bool,name:&str,extent:bool)->Result<(),String>{
    let mut props=crate::model::default_props();
    if !picture{props.insert("audio_only".into(),crate::keyframe::Prop::new(1.));}
    if extent{props.insert("opacity".into(),crate::keyframe::Prop::new(0.));}
    let mut audio=Audio::default();audio.mute=picture||extent;
    let source_ok=if extent{matches!(&c.source,Source::Solid{color} if *color==[0.,0.,0.])}else{matches!(c.source,Source::Media{..})};
    if c.speed!=1.||c.retimed()||!c.speed_blend.is_off()||!matches!(c.time_mode,TimeMode::Normal)
        ||c.reverse_picture.is_some()||c.native_vfr_timewarp.is_some()||c.corners.is_some()
        ||!source_ok||!c.effects.is_empty()||c.grade_graph.is_some()||c.blend!="normal"||c.mask.is_some()
        ||c.motion_blur!=0.||c.echo.is_some()||c.motion_path.is_some()||c.posterize_fps!=0.||c.text_fx.is_some()||c.transition_in.is_some()
        ||c.parent.is_some()||!c.inherit.is_default()||c.role.is_some()||!c.tags.is_empty()||c.name.as_deref()!=Some(name)
        ||serde_json::to_value(&c.props).map_err(|e|e.to_string())?!=serde_json::to_value(&props).map_err(|e|e.to_string())?
        ||serde_json::to_value(&c.audio).map_err(|e|e.to_string())?!=serde_json::to_value(&audio).map_err(|e|e.to_string())?{
        return Err(format!("clip {} has unsupported transform, grade, effect, retime, transition, audio gain/processor or editorial annotation; exact AAF return will not discard it",c.id))
    }Ok(())
}
fn admission(p:&Project,id:&str)->Result<Admission,String>{
    let b=p.editorial.verified_external_aaf.get(id).ok_or("select actual reviewed original inert AAF asset ID")?;
    serde_json::from_value(serde_json::to_value(b).map_err(|e|e.to_string())?).map_err(|e|e.to_string())
}
fn source_indices(doc:&ExternalEdit,ad:&Admission)->Result<BTreeMap<String,usize>,String>{
    if registry::graph(doc)?!=ad.graph_sha256||hex(&doc.composition_mob_id)!=ad.composition_mob_id||doc.frame_count!=ad.composition_frames||doc.name!=ad.composition_name||doc.timecode_start!=ad.source_tc||doc.timecode_slot_id!=ad.composition_tc_slot||doc.sources.len()!=ad.source_members.len(){
        return Err("actual pinned original AAF graph differs from reviewed admission".into())
    }
    let mut ids=BTreeMap::new();
    for (i,(s,m)) in doc.sources.iter().zip(&ad.source_members).enumerate(){
        let kind=if s.kind==Kind::Picture{"picture"}else{"sound"};
        if hex(&s.mob_id)!=m.mob_id||s.slot_id!=m.slot||kind!=m.kind||s.name!=m.name||s.source_timecode_start!=m.source_tc||s.timecode_slot_id!=m.tc_slot||s.native_count!=m.native_count||s.width!=m.width||s.height!=m.height||!hash(&m.sha256)||m.bytes==0||ids.insert(m.asset_id.clone(),i).is_some(){
            return Err("actual original AAF file MobID/slot/clock/role cannot match reviewed source registry".into())
        }
    }Ok(ids)
}
fn exact_masters(doc:&ExternalEdit)->Result<BTreeMap<usize,(aaf::Mob,u32)>,String>{
    let mut map=BTreeMap::new();
    for r in &doc.rows{
        for e in [&r.picture,&r.sound].into_iter().flatten(){
            let key=(e.master_mob_id,e.master_slot_id);
            if map.insert(e.source_index,key).is_some_and(|v|v!=key){return Err("original AAF source master association ambiguous".into())}
        }
    }
    if map.len()!=doc.sources.len(){return Err("reviewed original AAF master mapping incomplete".into())}
    Ok(map)
}
fn actual_member(p:&Project,track:&Track,m:&LinkMember,doc:&ExternalEdit,indices:&BTreeMap<String,usize>,masters:&BTreeMap<usize,(aaf::Mob,u32)>,picture:bool)->Result<aaf::Edit,String>{
    let c=track.clips.iter().find(|c|c.id==m.clip_id).ok_or("actual linked clip missing from selected track")?;
    if m.picture!=picture||m.track_id!=track.id||!matches!(&c.source,Source::Media{asset} if asset==&m.asset_id){
        return Err("actual linked role/selected track/source asset differs".into())
    }
    let i=*indices.get(&m.asset_id).ok_or("selected linked source is not a reviewed member of this original AAF graph")?;
    let s=doc.sources.get(i).ok_or("missing original source index")?;
    if (s.kind==Kind::Picture)!=picture{return Err("actual selected source kind differs from original AAF physical slot".into())}
    plain_clip(c,picture,&s.name,false)?;
    if m.start<0||m.end<=m.start||m.start%STEP!=0||m.end%STEP!=0||m.source_in<0||(picture&&m.source_in%STEP!=0){
        return Err("actual linked record clock not complete exact paired 25fps frame and 48k sample lattice".into())
    }
    let start=if picture{m.source_in/STEP}else{m.source_in};
    let n=if picture{(m.end-m.start)/STEP}else{m.end-m.start};
    if start.checked_add(n).is_none_or(|x|x>s.native_count){return Err("actual linked edit exceeds its reviewed native source file handle".into())}
    let(master,slot)=*masters.get(&i).ok_or("missing original MasterMob mapping")?;
    let _=p; // Project exact model/AV-link validation already establishes serialized clip projection.
    Ok(aaf::Edit{master_mob_id:master,master_slot_id:slot,source_index:i,source_start:start})
}
fn plan(p:&Project,a:&Value,doc:&ExternalEdit,indices:&BTreeMap<String,usize>,start:u64,count:u64)->Result<Plan,String>{
    let ptid=str_arg(a,"picture_track_id")?;let stid=str_arg(a,"sound_track_id")?;
    if ptid==stid{return Err("select distinct authoritative picture and stereo sound tracks".into())}
    let pt=p.tracks.iter().find(|t|t.id==ptid).ok_or("selected picture track missing")?;
    let st=p.tracks.iter().find(|t|t.id==stid).ok_or("selected stereo sound track missing")?;
    neutral_project(p,pt,st)?;
    let end=start.checked_add(count).filter(|v|*v<=MAX_RECORD).ok_or("explicit return record extent overflow")?;
    if count==0||end>checked_frame(p.duration())?{return Err("explicit return range exceeds actual current project record extent".into())}
    let first=(start as i64)*STEP;let last=(end as i64)*STEP;
    let masters=exact_masters(doc)?;
    let mut seen=BTreeSet::new();let mut cuts=Vec::new();
    for (gid,g) in &p.editorial.av_links{
        let g:LinkGroup=serde_json::from_value(serde_json::to_value(g).map_err(|e|e.to_string())?).map_err(|e|e.to_string())?;
        if !g.members.iter().any(|m|m.track_id==ptid||m.track_id==stid){continue}
        if (g.rate_num,g.rate_den,g.ticks_per_second)!=(25,1,48000)||g.members.len()!=2{return Err("exact standard AAF return requires one complete picture/stereo native linked group".into())}
        let v=g.members.iter().find(|m|m.picture).ok_or("linked group picture missing")?;
        let au=g.members.iter().find(|m|!m.picture).ok_or("linked group stereo sound missing")?;
        if !seen.insert(v.clip_id.clone())||!seen.insert(au.clip_id.clone())||v.start!=au.start||v.end!=au.end{return Err("return refuses duplicate or unpaired picture/recorder intervals (no J/L rounding or discarded sound)".into())}
        let pe=actual_member(p,pt,v,doc,indices,&masters,true)?;
        let ae=actual_member(p,st,au,doc,indices,&masters,false)?;
        cuts.push(Cut{start:v.start,end:v.end,picture:pe,sound:ae,picture_clip:v.clip_id.clone(),sound_clip:au.clip_id.clone(),group_id:gid.clone()});
    }
    if seen.len()!=pt.clips.len()+st.clips.len()||pt.clips.iter().chain(&st.clips).any(|c|!seen.contains(&c.id)){
        return Err("selected picture/sound tracks contain unlinked or nonstandard material; return refuses to omit any selected clip".into())
    }
    cuts.sort_by_key(|c|(c.start,c.end));
    if cuts.windows(2).any(|w|w[0].end>w[1].start){return Err("selected exact linked cuts overlap; no implicit transition".into())}
    let mut rows=Vec::new();let mut project_rows=Vec::new();let mut cursor=first;
    let filler=|from:i64,to:i64|aaf::Row{record_start:(from-first)/STEP,frame_count:(to-from)/STEP,picture:None,sound:None};
    for c in cuts{
        let a=c.start.max(first);let b=c.end.min(last);
        if b<=a{continue}
        if a>cursor{
            let r=filler(cursor,a);
            project_rows.push(json!({"filler":true,"record_start_frame":r.record_start,"frame_count":r.frame_count}));
            rows.push(r)
        }
        let span=a-c.start;
        let mut pe=c.picture;let mut ae=c.sound;
        pe.source_start=pe.source_start.checked_add(span/STEP).ok_or("picture source handle overflow")?;
        ae.source_start=ae.source_start.checked_add(span).ok_or("sound source handle overflow")?;
        let r=aaf::Row{record_start:(a-first)/STEP,frame_count:(b-a)/STEP,picture:Some(pe.clone()),sound:Some(ae.clone())};
        let v=&doc.sources[pe.source_index];let au=&doc.sources[ae.source_index];
        project_rows.push(json!({"filler":false,"record_start_frame":r.record_start,"frame_count":r.frame_count,"actual_project_start_frame":a/STEP,
            "group_id":c.group_id,"picture_clip_id":c.picture_clip,"sound_clip_id":c.sound_clip,
            "picture":{"file_mob_id":hex(&v.mob_id),"file_slot_id":v.slot_id,"master_mob_id":hex(&pe.master_mob_id),"master_slot_id":pe.master_slot_id,"source_start_frame":pe.source_start,"source_timecode_start_frames":v.source_timecode_start+pe.source_start},
            "sound":{"file_mob_id":hex(&au.mob_id),"file_slot_id":au.slot_id,"master_mob_id":hex(&ae.master_mob_id),"master_slot_id":ae.master_slot_id,"source_start_sample":ae.source_start,"source_timecode_start_frames":au.source_timecode_start,"source_timecode_offset_samples":ae.source_start,"roles":["FL","FR"]}}));
        rows.push(r);cursor=b;
    }
    if cursor<last{
        let r=filler(cursor,last);project_rows.push(json!({"filler":true,"record_start_frame":r.record_start,"frame_count":r.frame_count}));rows.push(r)
    }
    if rows.len()>MAX_ROWS||!rows.iter().any(|r|r.picture.is_some()){return Err("exact AAF return range contains no complete linked source edit or exceeds row bound".into())}
    Ok(Plan{rows,project_rows,picture_name:pt.name.clone(),sound_name:st.name.clone()})
}
fn utc_timestamp(now:SystemTime)->Result<[u8;8],String>{
    let secs=now.duration_since(UNIX_EPOCH).map_err(|e|e.to_string())?.as_secs();
    let days=i64::try_from(secs/86400).map_err(|_|"author UTC day count overflow")?;
    // Gregorian civil-from-days, Unix epoch; no local-time or timezone guess.
    let z=days.checked_add(719468).ok_or("author date overflow")?;
    let era=z.div_euclid(146097);let doe=z-era*146097;
    let yoe=(doe-doe/1460+doe/36524-doe/146096)/365;
    let mut y=yoe+era*400;let doy=doe-(365*yoe+yoe/4-yoe/100);let mp=(5*doy+2)/153;
    let d=doy-(153*mp+2)/5+1;let m=mp+if mp<10{3}else{-9};if m<=2{y+=1;}
    if !(1970..=9999).contains(&y){return Err("author UTC date outside AAF bound".into())}
    let yr=(y as i16).to_le_bytes();Ok([yr[0],yr[1],m as u8,d as u8,(secs/3600%24) as u8,(secs/60%60) as u8,(secs%60) as u8,0])
}
fn fresh(project_sha:&str,source_sha:&str)->Result<(aaf::Mob,[u8;16],[u8;8]),String>{
    static NEXT:AtomicU64=AtomicU64::new(0);
    let now=SystemTime::now();
    let ns=now.duration_since(UNIX_EPOCH).map_err(|e|e.to_string())?.as_nanos();
    let salt=format!("{project_sha}:{source_sha}:{ns}:{}:{}",std::process::id(),NEXT.fetch_add(1,Ordering::Relaxed));
    let h=sha256_hex(salt.as_bytes());let mut random=[0u8;32];
    for (i,v) in random.iter_mut().enumerate(){*v=u8::from_str_radix(&h[i*2..i*2+2],16).map_err(|_|"author identity generation failed")?;}
    let mut id=[0u8;32];id[..12].copy_from_slice(&[0x06,0x0a,0x2b,0x34,0x01,0x01,0x01,0x05,0x01,0x01,0x0f,0x20]);id[12]=0x13;
    id[16..32].copy_from_slice(&random[..16]);id[23]=(id[23]&0x0f)|0x40;id[24]=(id[24]&0x3f)|0x80;
    let mut g=[0u8;16];g.copy_from_slice(&random[16..]);g[7]=(g[7]&0x0f)|0x40;g[8]=(g[8]&0x3f)|0x80;
    Ok((id,g,utc_timestamp(now)?))
}
fn exact_members(dir:&Path,expected:&BTreeSet<String>)->Result<(),String>{
    if guarded::regular_dir(dir)?!=dir{return Err("verified AAF staged member directory is not the expected real directory".into())}
    let mut seen=BTreeSet::new();
    for member in fs::read_dir(dir).map_err(io)?{
        crate::guard::check();
        let name=member.map_err(io)?.file_name().into_string().map_err(|_|"verified AAF staged member without UTF8 name")?;
        if !expected.contains(&name)||!seen.insert(name){return Err("verified AAF staged package contains an unexpected member".into())}
    }
    if &seen!=expected{return Err("verified AAF staged package member inventory incomplete".into())}
    Ok(())
}
fn export(ss:&mut Session,a:&Value)->Result<Value,String>{
    fields(a,&["original_aaf_asset_id","picture_track_id","sound_track_id","record_start_frame","frame_count","composition_timecode_start_frames","composition_name","dest_dir","max_work_mib"])?;
    let p=&ss.project;let id=str_arg(a,"original_aaf_asset_id")?;
    let ad=admission(p,id)?;
    let start=guarded::count_arg(a,"record_start_frame",MAX_RECORD-1)?;
    let count=guarded::count_arg(a,"frame_count",MAX_RECORD)?;
    let tc=guarded::count_arg(a,"composition_timecode_start_frames",MAX_RECORD-1)?;
    let name=str_arg(a,"composition_name")?;
    if count==0||tc.checked_add(count).is_none_or(|n|n>MAX_RECORD){return Err("return composition timecode duration outside exact non-drop day".into())}
    let cap=if a.get("max_work_mib").is_some(){guarded::count_arg(a,"max_work_mib",2048)?}else{768};
    if cap<512{return Err("verified AAF return max_work_mib must be 512..2048".into())}
    let cap=cap<<20;
    let dest=package::destination(str_arg(a,"dest_dir")?)?;
    let mut stage=guarded::stage(&dest)?;
    let (original,fp)=original_identity(p,id)?.ok_or("reviewed inert source AAF not available")?;
    let pin=p.editorial.pinned_media.get(id).ok_or("reviewed original AAF full pin missing")?;
    if ad.aaf_sha256!=pin.sha256||ad.aaf_bytes!=pin.bytes||ad.aaf_bytes>writer::MAX_RETURN_TEMPLATE_BYTES as u64{return Err("reviewed original AAF template identity or 8 MiB return bound differs".into())}
    media_pins::check_fingerprint(pin,&fp,id)?;
    let input=stage.path.join("original-review.aaf");
    let (bytes,_,n)=guarded::reviewed(&original,Some(&input),true,&ad.aaf_sha256,writer::MAX_RETURN_TEMPLATE_BYTES as u64)?;
    if n!=pin.bytes{return Err("reviewed original AAF changed before return".into())}
    crate::resource_limits::reserve(400<<20)?;
    let doc=aaf::read(&bytes).map_err(|e|e.to_string())?;
    let indices=source_indices(&doc,&ad)?;
    let plan=plan(p,a,&doc,&indices,start,count)?;
    let project_sha=sha256_hex(&serde_json::to_vec(p).map_err(|e|e.to_string())?);
    let (composition_mob_id,generation_auid,timestamp)=fresh(&project_sha,&ad.aaf_sha256)?;
    let mut used=BTreeSet::new();for r in &plan.rows{for e in [&r.picture,&r.sound].into_iter().flatten(){used.insert(e.source_index);}}
    let media=stage.path.join("media");fs::create_dir(&media).map_err(io)?;
    let(mut locators,mut live,mut sources)=(BTreeMap::new(),Vec::new(),Vec::new());
    let mut total=n;
    for (i,(s,r)) in doc.sources.iter().zip(&ad.source_members).enumerate(){
        crate::guard::check();
        let (path,fp)=original_identity(p,&r.asset_id)?.ok_or("reviewed original mapped media missing")?;
        let pin=p.editorial.pinned_media.get(&r.asset_id).ok_or("reviewed original media pin missing")?;
        media_pins::check_fingerprint(pin,&fp,&r.asset_id)?;
        if r.sha256!=pin.sha256||r.bytes!=pin.bytes{return Err("actual reviewed AAF source pin differs from original graph binding".into())}
        let ext=source_file(&path,s.kind)?;
        let relative=format!("media/{}-{}.{}",pin.sha256,hex(&s.mob_id),ext);let frozen=stage.path.join(&relative);
        let allowed=MAX_FILE.min(cap.saturating_sub(total).saturating_sub(420<<20));
        // Equal bytes may belong to different independently reviewed physical
        // file Mobs. Each gets a distinct deterministic filename and actual
        // copied bytes so strict re-admission never aliases source identities.
        guarded::read_guarded(&path,Some(&frozen),false,Some((&pin.sha256,pin.bytes)),allowed)?;
        total=total.checked_add(pin.bytes).ok_or("verified AAF return complete source byte extent overflow")?;
        guarded::read_guarded(&frozen,None,false,Some((&pin.sha256,pin.bytes)),MAX_FILE)?;
        if s.kind==Kind::Picture{picture_clock(p,&r.asset_id,s,&pin.sha256,pin.bytes)?;verify_picture(&frozen,s)?;}
        else{
            let c=crate::audio::native_pcm::inspect_source(&frozen,pin.bytes,&pin.sha256)?;
            if c.rate!=48000||c.channels!=2||c.bits!=24||c.float||c.frames!=s.native_count as u64{return Err("actual portable return stereo PCM native source differs from reviewed AAF physical descriptor/clock".into())}
        }
        if used.contains(&i){locators.insert(i,relative.clone());}
        live.push((path,pin.sha256.clone(),pin.bytes,relative.clone()));
        sources.push(json!({"file_mob_id":hex(&s.mob_id),"file_slot_id":s.slot_id,"original_asset_id":r.asset_id,"original_opaque_locator":s.locator,"source_timecode_start_frames":s.source_timecode_start,
            "source_timecode_slot_id":s.timecode_slot_id,"native_rate":s.kind.rate(),"native_extent":s.native_count,"role":if s.kind==Kind::Picture{PIC_ROLE}else{PCM_ROLE},"sha256":pin.sha256,"bytes":pin.bytes,"relative_path":relative,"used_in_return":used.contains(&i)}));
    }
    let spec=ReturnSpec{composition_mob_id,generation_auid,timestamp,composition_name:name.into(),picture_name:plan.picture_name,sound_name:plan.sound_name,
        timecode_start:tc as i64,frame_count:count as i64,rows:plan.rows,locators};
    let returned=writer::write_return(&bytes,&spec,&super::super::ID).map_err(|e|e.to_string())?;
    drop(bytes);
    let output=stage.path.join("edited-return.aaf");let output_sha=sha256_hex(&returned.bytes);let output_bytes=returned.bytes.len() as u64;
    guarded::write_new(&output,&returned.bytes)?;
    drop(returned.bytes);
    let observed=&returned.observed;
    let receipt=json!({"schema":"kimo.verified-edited-external-aaf-return.1","input_original_aaf":"original-review.aaf","input_original_aaf_asset_id":id,"input_original_aaf_sha256":ad.aaf_sha256,"input_original_aaf_bytes":ad.aaf_bytes,"input_original_graph_sha256":ad.graph_sha256,
        "input_original_composition_mob_id":ad.composition_mob_id,"input_project_sha256":project_sha,"returned_aaf":"edited-return.aaf","returned_aaf_sha256":output_sha,"returned_aaf_bytes":output_bytes,
        "returned_standard_graph_sha256":registry::graph(observed)?,"returned_composition_mob_id":hex(&composition_mob_id),"returned_composition_name":name,"new_identification_generation_auid":hex(&generation_auid),"new_author_timestamp_le":hex(&timestamp),
        "composition_timecode_start_frames":tc,"composition_timecode_drop":false,"record_rate":{"num":25,"den":1},"record_start_frame":start,"record_out_exclusive_frame":start+count,"composition_frame_count":count,"picture_track_id":str_arg(a,"picture_track_id")?,"sound_track_id":str_arg(a,"sound_track_id")?,"picture_physical_track":observed.picture_track,"sound_physical_track":observed.sound_track,
        "native_source_sample_rate":48000,"samples_per_picture_frame":1920,"original_opaque_locators_resolved":false,"returned_locators_are_relative_content_paths":true,"all_reviewed_originals_copied_including_unused":true,"rows":plan.project_rows,"sources":sources,"verified_linked_native_cuts":spec.rows.iter().filter(|r|r.picture.is_some()).count(),"unsupported_effects_omitted":false,"project_changed":false});
    let mb=serde_json::to_vec_pretty(&receipt).map_err(|e|e.to_string())?;let manifest_sha=sha256_hex(&mb);let manifest=stage.path.join("manifest.json");guarded::write_new(&manifest,&mb)?;
    let root_names=["edited-return.aaf","original-review.aaf","manifest.json","media"].into_iter().map(str::to_owned).collect::<BTreeSet<_>>();
    let media_names=live.iter().map(|(_,_,_,r)|r.strip_prefix("media/").map(str::to_owned).ok_or("invalid expected AAF media member")).collect::<Result<BTreeSet<_>,_>>()?;
    stage.check()?;exact_members(&stage.path,&root_names)?;exact_members(&media,&media_names)?;
    // Verify actually written CFB and all copied/live source filenames; no
    // previously observed stat-only identity authorizes a changed source.
    let (actual,_,_)=guarded::read_guarded(&output,None,true,Some((&output_sha,output_bytes)),aaf::MAX_AAF_BYTES as u64)?;
    let actual_doc=aaf::read(&actual).map_err(|e|e.to_string())?;
    if actual_doc!=*observed{return Err("actual on-disk standard return differs from verified writer reread".into())}
    drop(actual);
    guarded::read_guarded(&input,None,false,Some((&ad.aaf_sha256,ad.aaf_bytes)),writer::MAX_RETURN_TEMPLATE_BYTES as u64)?;
    guarded::read_guarded(&original,None,false,Some((&ad.aaf_sha256,ad.aaf_bytes)),writer::MAX_RETURN_TEMPLATE_BYTES as u64)?;
    for (path,sha,n,relative) in &live{
        guarded::read_guarded(path,None,false,Some((sha,*n)),MAX_FILE)?;
        guarded::read_guarded(&stage.path.join(relative),None,false,Some((sha,*n)),MAX_FILE)?;
    }
    guarded::read_guarded(&manifest,None,false,Some((&manifest_sha,mb.len() as u64)),mb.len() as u64)?;
    if sha256_hex(&serde_json::to_vec(p).map_err(|e|e.to_string())?)!=project_sha{return Err("current project changed during native AAF return".into())}
    stage.check()?;exact_members(&stage.path,&root_names)?;exact_members(&media,&media_names)?;
    package::sync_dir(&media)?;package::sync_dir(&stage.path)?;crate::guard::check();package::publish(&stage.path,&dest)?;stage.published=true;
    let synced=cfg!(unix)&&dest.parent().is_some_and(|p|package::sync_dir(p).is_ok());
    Ok(json!({"directory":dest,"aaf":dest.join("edited-return.aaf"),"aaf_sha256":output_sha,"aaf_bytes":output_bytes,"manifest":dest.join("manifest.json"),"manifest_sha256":manifest_sha,"original_review":dest.join("original-review.aaf"),"composition_mob_id":hex(&composition_mob_id),"composition_timecode_start_frames":tc,"record_start_frame":start,"record_out_exclusive_frame":start+count,"linked_cuts":spec.rows.iter().filter(|r|r.picture.is_some()).count(),"used_sources":used.len(),"original_sources":ad.source_members.len(),"parent_directory_synced":synced,"project_changed":false}))
}
pub(super) fn command()->Command{
    Command{name:"export_verified_edited_aaf_av",mutates:false,description:"Return an exact edited standard AAF picture/stereo cut sequence from a reviewed foreign AAF project. Explicit original document, selected linked tracks, 25fps record range and new non-drop timecode. Preserves actual source/master MobID, source timecodes, native picture and PCM24 sample handles and full byte-identical portable source copies. Paired filler/gaps preserved. Fresh standard composition and Kimo author; strict unsupported transitions, grades/effects, retimes, audio processing and incomplete links refused. No original modification or project change.",
        schema:obj(vec![("original_aaf_asset_id",s("original inert reviewed AAF document asset ID")),("picture_track_id",s("actual selected linked picture track")),("sound_track_id",s("actual selected linked stereo sound track")),("record_start_frame",json!({"type":"integer","minimum":0,"maximum":MAX_RECORD-1})),("frame_count",json!({"type":"integer","minimum":1,"maximum":MAX_RECORD})),("composition_timecode_start_frames",json!({"type":"integer","minimum":0,"maximum":MAX_RECORD-1,"description":"explicit non-drop 25fps output composition Timecode, independent of source and project record positions"})),("composition_name",s("explicit new standard composition label")),("dest_dir",s("new absolute portable return bundle directory")),("max_work_mib",json!({"type":"integer","minimum":512,"maximum":2048,"default":768}))],&["original_aaf_asset_id","picture_track_id","sound_track_id","record_start_frame","frame_count","composition_timecode_start_frames","composition_name","dest_dir"]),run:export}
}

#[cfg(test)]
mod tests {
    use super::*;
    const SOURCE:&[u8]=include_bytes!("../../../../../tests/data/foreign_aaf_av_exact_cuts.aaf");
    fn spec(doc:&ExternalEdit)->ReturnSpec{
        let mut group=doc.rows.iter().find(|r|r.picture.is_some()&&r.frame_count>=3).unwrap().clone();
        group.record_start=1;group.frame_count=2;
        group.picture.as_mut().unwrap().source_start+=1;
        group.sound.as_mut().unwrap().source_start+=STEP;
        let mut id=[0u8;32];
        id[..12].copy_from_slice(&[0x06,0x0a,0x2b,0x34,0x01,0x01,0x01,0x05,0x01,0x01,0x0f,0x20]);
        id[12]=0x13;id[23]=0x40;id[24]=0x80;id[31]=0x72;
        let mut generation=[0u8;16];generation[7]=0x40;generation[8]=0x80;
        let locators=[group.picture.as_ref().unwrap().source_index,group.sound.as_ref().unwrap().source_index].into_iter().map(|i|{
            (i,format!("media/{}-{}.{}",if doc.sources[i].kind==Kind::Picture{"12".repeat(32)}else{"34".repeat(32)},hex(&doc.sources[i].mob_id),if doc.sources[i].kind==Kind::Picture{"mp4"}else{"wav"}))
        }).collect();
        ReturnSpec{composition_mob_id:id,generation_auid:generation,timestamp:[0xea,0x07,12,28,1,2,3,0],
            composition_name:"Reviewed native revised cut".into(),picture_name:doc.picture_name.clone(),sound_name:doc.sound_name.clone(),
            timecode_start:254327,frame_count:4,rows:vec![aaf::Row{record_start:0,frame_count:1,picture:None,sound:None},group,
                aaf::Row{record_start:3,frame_count:1,picture:None,sound:None}],locators}
    }
    #[test]
    fn standard_external_return_exact_paired_filler_and_source_identity() {
        let doc=aaf::read(SOURCE).unwrap();let spec=spec(&doc);
        let returned=writer::write_return(SOURCE,&spec,&super::super::super::ID).unwrap();
        let parsed=aaf::read(&returned.bytes).unwrap();
        assert_eq!(parsed,returned.observed);
        assert_eq!(parsed.sources.len(),2);
        assert_eq!(parsed.composition_mob_id,spec.composition_mob_id);
        assert_ne!(parsed.composition_mob_id,doc.composition_mob_id);
        assert_eq!(parsed.timecode_start,254327);assert_eq!(parsed.frame_count,4);
        assert_eq!(parsed.rows[0],spec.rows[0]);assert_eq!(parsed.rows[2],spec.rows[2]);
        for (a,b) in [(&spec.rows[1].picture,&parsed.rows[1].picture),(&spec.rows[1].sound,&parsed.rows[1].sound)] {
            let a=a.as_ref().unwrap();let b=b.as_ref().unwrap();
            assert_eq!((a.master_mob_id,a.master_slot_id,a.source_start),(b.master_mob_id,b.master_slot_id,b.source_start));
            let mut expected=doc.sources[a.source_index].clone();
            expected.locator=spec.locators[&a.source_index].clone();
            assert_eq!(parsed.sources[b.source_index],expected);
        }
    }
    #[test]
    fn standard_external_return_refuses_unrepresented_reference_table_framing() {
        // Exact independently authored fixture's physical referenced-properties
        // stream (four complete paths, fourteen PIDs including terminators).
        let table:[u8;35]=[0x4c,4,0,14,0,0,0,1,0,3,0,0,0,1,0,4,0,0,0,2,0,4,0x3b,5,0x26,0,0,2,0,4,0x3b,8,0x26,0,0];
        let offsets=SOURCE.windows(table.len()).enumerate().filter_map(|(i,b)|(b==table.as_slice()).then_some(i)).collect::<Vec<_>>();
        assert_eq!(offsets.len(),1);
        let mut malformed=SOURCE.to_vec();
        malformed[offsets[0]+3]=15; // Claimed PID inventory contradicts actual stream.
        // The legacy W41 reader's consumed graph is unchanged. The return
        // writer must not normalize and certify the contradictory metadata.
        let doc=aaf::read(SOURCE).unwrap();
        assert_eq!(aaf::read(&malformed).unwrap(),doc);
        let err=writer::write_return(&malformed,&spec(&doc),&super::super::super::ID).unwrap_err().to_string();
        assert!(err.contains("referenced-properties PID extent mismatch"),"{err}");
    }
    #[test]
    fn standard_external_return_refuses_changed_master_ranges_and_unbound_paths() {
        let doc=aaf::read(SOURCE).unwrap();let valid=spec(&doc);
        let mut bad=valid.clone();bad.rows[1].sound=None;
        assert!(writer::write_return(SOURCE,&bad,&super::super::super::ID).is_err());
        let mut bad=valid.clone();bad.rows[1].picture.as_mut().unwrap().master_slot_id+=1;
        assert!(writer::write_return(SOURCE,&bad,&super::super::super::ID).is_err());
        let mut bad=valid.clone();bad.rows[1].sound.as_mut().unwrap().source_start=i64::MAX;
        assert!(writer::write_return(SOURCE,&bad,&super::super::super::ID).is_err());
        let mut bad=valid.clone();*bad.locators.values_mut().next().unwrap()="../outside.wav".into();
        assert!(writer::write_return(SOURCE,&bad,&super::super::super::ID).is_err());
        let mut bad=valid;bad.composition_mob_id=doc.composition_mob_id;
        assert!(writer::write_return(SOURCE,&bad,&super::super::super::ID).is_err());
    }
}
