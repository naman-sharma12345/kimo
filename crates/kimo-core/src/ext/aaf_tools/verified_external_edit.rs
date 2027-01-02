//! Detached reviewed foreign AAF picture/stereo reconform. Physical MobID/slot
//! identities and strict native source clocks, no locator or path guessing.
use super::super::{kit::*,op1a_master as guarded,verified_project_package as package};
use crate::{deps::{DepRecord,sha256_hex},media_pins,model::{Asset,Audio,Clip,Project,RenderQuality,Source,TimeMode,Track}};
use craft_aaf::aaf::verified_external_edit::{self as aaf,ExternalEdit,FileSource,Kind};
use serde::Serialize;
use std::{collections::{BTreeMap,BTreeSet},fs,path::{Path,PathBuf},process::Command as ProcessCommand,sync::Arc,time::Duration};
#[path="verified_external_edit_registry.rs"]
mod registry;
pub(crate) use registry::*;
#[path="verified_edited_aaf_return.rs"]
mod return_editorial;
pub(super) fn return_command()->Command{return_editorial::command()}
const MAX_FILE:u64=256<<20;
const MAX_RECORD:u64=2_160_000;
const PCM_ROLE:&str="stereo_FL_FR";
const PIC_ROLE:&str="bt709_native_high422_10bit";
fn io(e:std::io::Error)->String{e.to_string()}
fn hex(v:&[u8])->String{v.iter().map(|x|format!("{x:02x}")).collect()}
fn hash(s:&str)->bool{s.len()==64&&s.bytes().all(|c|c.is_ascii_digit()||matches!(c,b'a'..=b'f'))}
fn fields<'a>(v:&'a Value,allowed:&[&str])->Result<&'a serde_json::Map<String,Value>,String>{
    let o=v.as_object().ok_or("expected exact AAF reviewed object")?;
    if o.keys().any(|k|!allowed.contains(&k.as_str())){return Err("unknown verified foreign AAF argument".into())}Ok(o)
}
#[derive(Clone)]
struct Mapping{original:PathBuf,sha:String,role:String}
fn mappings(a:&Value,doc:&ExternalEdit)->Result<BTreeMap<(String,u32),Mapping>,String>{
    let rr=a.get("sources").and_then(Value::as_array).filter(|v|v.len()==doc.sources.len()).ok_or("requires exactly one explicit source mapping for every physical file MobID and slot")?;
    let mut out=BTreeMap::new();let mut seen=BTreeSet::new();
    for v in rr{
        fields(v,&["file_mob_id","file_slot_id","path","sha256","role"])?;
        let id=str_arg(v,"file_mob_id")?;let sha=str_arg(v,"sha256")?;
        let slot=u32::try_from(v["file_slot_id"].as_u64().ok_or("file_slot_id needs an explicit positive integer")?).map_err(|_|"AAF file slot ID overflow")?;
        if !hash(id)||!hash(sha)||slot==0{return Err("exact reviewed lowercase 32-byte file MobID, nonzero slot and full SHA256 required".into())}
        let s=doc.sources.iter().find(|f|hex(&f.mob_id)==id&&f.slot_id==slot).ok_or("explicit MobID/slot mapping not in actual AAF graph")?;
        let role=str_arg(v,"role")?;
        if role!=if s.kind==Kind::Picture{PIC_ROLE}else{PCM_ROLE}{return Err("explicit role differs from actual AAF descriptor".into())}
        let p=guarded::absolute(str_arg(v,"path")?)?;
        if !seen.insert(p.clone())||out.insert((id.to_owned(),slot),Mapping{original:p,sha:sha.into(),role:role.into()}).is_some(){return Err("duplicate explicit MobID/slot or original path mapping".into())}
    }
    Ok(out)
}
fn source_file(p:&Path,k:Kind)->Result<&'static str,String>{
    let ext=p.extension().and_then(|v|v.to_str()).ok_or("AAF reviewed source needs native filename extension")?;
    match (k,ext.to_ascii_lowercase().as_str()){
        (Kind::Picture,"mov")=>Ok("mov"),(Kind::Picture,"mp4")=>Ok("mp4"),(Kind::Sound,"wav")=>Ok("wav"),
        _=>Err("profile admits silent native AVC MOV/MP4 or external PCM24 stereo WAV only".into()),
    }
}
fn verify_picture(p:&Path,s:&FileSource)->Result<(),String>{
    let mut cmd=ProcessCommand::new("ffprobe");
    cmd.args(["-v","error","-protocol_whitelist","file,pipe","-format_whitelist","mov","-show_entries","stream=codec_name,profile,codec_type,width,height,pix_fmt,sample_aspect_ratio,avg_frame_rate,r_frame_rate,color_range,color_primaries,color_transfer,color_space,chroma_location","-of","json"]).arg(p);
    let data=crate::color::process::capture_strict(&mut cmd,32768,Duration::from_secs(30))?;
    let v:Value=serde_json::from_slice(&data).map_err(|e|e.to_string())?;
    let streams=v["streams"].as_array().filter(|v|v.len()==1).ok_or("actual native source must have one silent picture stream")?;
    let t=&streams[0];
    for (k,want) in [
        ("codec_name","h264"),("profile","High 4:2:2"),("codec_type","video"),("pix_fmt","yuv422p10le"),("sample_aspect_ratio","1:1"),
        ("avg_frame_rate","25/1"),("r_frame_rate","25/1"),("color_range","tv"),("color_primaries","bt709"),("color_transfer","bt709"),("color_space","bt709"),("chroma_location","left")
    ]{if t[k].as_str()!=Some(want){return Err(format!("actual AVC native picture stream differs from explicit AAF {k}={want} profile"))}}
    if t["width"].as_u64()!=Some(s.width.into())||t["height"].as_u64()!=Some(s.height.into()){return Err("actual native picture raster differs from AAF CDCI descriptor".into())}
    Ok(())
}
fn register(p:&mut Project,dir:&Path,name:&str,s:&FileSource,sha:&str,bytes:u64)->Result<String,String>{
    let id=p.gen_id("asset");let a=Asset{id:id.clone(),path:name.into(),width:s.width,height:s.height,
        duration:s.native_count as f64/s.kind.rate() as f64,fps:25.,origin:None,hash:None,kind:None,bin:None};
    let stamp=crate::proxy::stamp(&dir.join(name))?;
    if stamp.bytes!=bytes{return Err("reviewed package source extent changed before registration".into())}
    let fp=crate::proxy::Fingerprint{stamp,sha256:sha.into()};
    let pin=media_pins::make_pin(&a,&fp)?;
    p.deps.get_or_insert_with(BTreeMap::new).insert(name.into(),DepRecord{kind:if s.kind==Kind::Picture{"media".into()}else{"audio".into()},rel_path:name.into(),abs_hint:String::new(),size:bytes,sha256:sha.into(),hash_mode:"full".into(),status:"ok".into(),..Default::default()});
    p.editorial.pinned_media.insert(id.clone(),pin);p.assets.insert(id.clone(),a);Ok(id)
}
fn picture_clock(p:&Project,id:&str,s:&FileSource,sha:&str,bytes:u64)->Result<Value,String>{
    let b=p.editorial.original_vfr.get(id).ok_or("native managed original picture pin missing")?;
    let data=serde_json::to_value(b).map_err(|e|e.to_string())?;
    if b.version!=2||b.original_sha256!=sha||b.original_bytes!=bytes||b.width!=s.width||b.height!=s.height||data["native_layout"]!="yuv422p10le"||data["reviewed_aaf_cfr25"]!=true||b.presentation_ticks.len()!=s.native_count as usize{return Err("actual highbit native picture binding differs from exact AAF descriptor/source identity".into())}
    let n=i128::from(b.source_time_base_num)*25;let d=i128::from(b.source_time_base_den);
    if n<=0||d<=0||b.presentation_ticks.iter().enumerate().any(|(i,t)|i128::from(*t)*n!=(i as i128)*d)||i128::from(b.exclusive_end_tick)*n!=i128::from(s.native_count)*d{
        return Err("actual native picture PTS is not the complete exact CFR 25/1 lattice declared by AAF".into())
    }Ok(data)
}
fn clip(p:&mut Project,source:Source,start:u64,count:u64,in_point:f64,name:&str,picture:bool,extent:bool)->Arc<Clip>{
    let mut audio=Audio::default();audio.mute=picture||extent;
    let mut props=crate::model::default_props();if !picture||extent{props.insert("audio_only".into(),crate::keyframe::Prop::new(1.));}
    if extent{props.insert("opacity".into(),crate::keyframe::Prop::new(0.));}
    Arc::new(Clip{id:p.gen_id("clip"),source,start:start as f64/25.,duration:count as f64/25.,in_point,speed:1.,speed_curve:None,analytic_speed_curve:None,time_remap:None,speed_blend:Default::default(),props,effects:vec![],grade_graph:None,
        blend:"normal".into(),mask:None,time_mode:TimeMode::Normal,reverse_picture:None,native_vfr_timewarp:None,corners:None,audio,motion_blur:0.,echo:None,motion_path:None,posterize_fps:0.,text_fx:None,transition_in:None,parent:None,inherit:Default::default(),name:Some(name.into()),role:None,tags:vec![]})
}
fn tracks(p:Project,doc:&ExternalEdit,ids:&[String],record:u64)->Result<(Project,Vec<Value>,Value),String>{
    let mut p=p;let pt=p.gen_id("track");let st=p.gen_id("track");let(mut pics,mut sound,mut rows)=(Vec::new(),Vec::new(),Vec::new());
    let mut pair_ids=Vec::new();let mut last=record;
    for (i,r) in doc.rows.iter().enumerate(){
        let start=record+r.record_start as u64;let count=r.frame_count as u64;
        match (&r.picture,&r.sound){
            (Some(v),Some(a))=>{
                let vv=doc.sources.get(v.source_index).ok_or("missing native picture source")?;
                let aa=doc.sources.get(a.source_index).ok_or("missing stereo PCM source")?;
                let pc=clip(&mut p,Source::Media{asset:ids[v.source_index].clone()},start,count,v.source_start as f64/25.,&vv.name,true,false);
                let ac=clip(&mut p,Source::Media{asset:ids[a.source_index].clone()},start,count,a.source_start as f64/48000.,&aa.name,false,false);
                rows.push(json!({"row":i,"record_start_frame":start,"frame_count":count,"filler":false,
                    "picture":{"clip_id":pc.id,"asset_id":ids[v.source_index],"master_mob_id":hex(&v.master_mob_id),"master_slot_id":v.master_slot_id,"file_mob_id":hex(&vv.mob_id),"file_slot_id":vv.slot_id,"source_start_frame":v.source_start,"source_timecode_start_frames":vv.source_timecode_start+v.source_start},
                    "sound":{"clip_id":ac.id,"asset_id":ids[a.source_index],"master_mob_id":hex(&a.master_mob_id),"master_slot_id":a.master_slot_id,"file_mob_id":hex(&aa.mob_id),"file_slot_id":aa.slot_id,"source_start_sample":a.source_start,"source_timecode_base_frames":aa.source_timecode_start,"source_timecode_offset_samples":a.source_start,"source_timecode_label_only":true,"sample_frames":count*1920,"roles":["FL","FR"]}}));
                pair_ids.push((rows.len()-1,pc.id.clone(),ac.id.clone()));
                pics.push(pc);sound.push(ac);last=start+count;
            }
            (None,None)=>rows.push(json!({"row":i,"record_start_frame":start,"frame_count":count,"filler":true,"picture":null,"sound":null})),
            _=>return Err("unpaired native AAF row".into()),
        }
    }
    p.tracks.push(Track{id:pt.clone(),clips:pics,locked:false,muted:false,solo:false,name:doc.picture_name.clone()});
    p.tracks.push(Track{id:st.clone(),clips:sound,locked:false,muted:false,solo:false,name:doc.sound_name.clone()});
    let end=record+doc.frame_count as u64;
    let extent=if end>last{
        let t=p.gen_id("track");let c=clip(&mut p,Source::Solid{color:[0.,0.,0.]},last,end-last,0.,"AAF record extent (transparent, silent)",false,true);
        let id=c.id.clone();p.tracks.push(Track{id:t,clips:vec![c],locked:false,muted:true,solo:false,name:"AAF record extent (transparent, silent)".into()});Some(id)
    }else{None};
    let mut ss=Session::new();ss.project=p;
    let link=crate::av_link::commands().into_iter().find(|c|c.name=="link_av_clips").ok_or("native A/V link command missing")?;
    for (i,pc,ac) in pair_ids{let g=(link.run)(&mut ss,&json!({"picture_clip_id":pc,"audio_clip_ids":[ac]}))?;rows[i]["link"]=g;}
    crate::av_link::validate(&ss.project)?;
    crate::render::original_vfr::validate_project(&ss.project)?;
    crate::guard::check_project(&ss.project,crate::guard::limits())?;
    if (ss.project.duration()*25.-end as f64).abs()>8.*f64::EPSILON*(end as f64).max(1.){return Err("actual reconstructed project record extent differs from AAF".into())}
    Ok((ss.project,rows,json!({"picture_track_id":pt,"sound_track_id":st,"terminal_filler_extent_carrier":extent,"record_start_frame":record,"record_out_exclusive_frame":end,"native_pcm_certificate_attached":false})))
}
fn verify_all(p:&Project,doc:&ExternalEdit,ids:&[String],sr:&[Value],record:u64)->Result<(),String>{
    let schema=crate::buildinfo::project_schema_version(p);
    crate::buildinfo::validate_project_schema(p,schema)?;
    crate::guard::check_project(p,crate::guard::limits())?;
    let end=record+doc.frame_count as u64;
    if p.fps!=25.||p.width!=doc.width||p.height!=doc.height||(p.duration()*25.-end as f64).abs()>8.*f64::EPSILON*(end as f64).max(1.)||p.assets.len()!=ids.len()+1{return Err("reopened native AAF project raster/source/clock differs".into())}
    for (i,id) in ids.iter().enumerate(){
        let pin=p.editorial.pinned_media.get(id).ok_or("source native pin missing after reopen")?;
        let asset=p.assets.get(id).ok_or("source asset missing after reopen")?;
        let path=crate::deps::resolve_path(p.base_dir.as_deref(),&asset.path).path;
        guarded::read_guarded(&path,None,false,Some((&pin.sha256,pin.bytes)),MAX_FILE)?;
        if pin.sha256!=sr[i]["sha256"].as_str().unwrap_or("")||pin.bytes!=sr[i]["bytes"].as_u64().unwrap_or(0){return Err("reopened AAF source pin differs from receipt".into())}
        if doc.sources[i].kind==Kind::Picture{picture_clock(p,id,&doc.sources[i],&pin.sha256,pin.bytes)?;}
        else{
            let c=crate::audio::native_pcm::inspect_source(&path,pin.bytes,&pin.sha256)?;
            if c.rate!=48000||c.channels!=2||c.bits!=24||c.float||c.frames!=doc.sources[i].native_count as u64{return Err("actual stereo PCM24 source differs after reopen".into())}
        }
    }
    let groups=p.editorial.av_links.values().collect::<Vec<_>>();
    if groups.len()!=doc.rows.iter().filter(|r|r.picture.is_some()).count(){return Err("reopened AAF exact linked pair count differs".into())}
    Ok(())
}
fn ingest(_:&mut Session,a:&Value)->Result<Value,String>{
    fields(a,&["source_aaf","source_aaf_sha256","sources","record_start_frame","dest_dir","max_work_mib"])?;
    let original=guarded::absolute(str_arg(a,"source_aaf")?)?;
    if original.extension().and_then(|v|v.to_str()).is_none_or(|s|!s.eq_ignore_ascii_case("aaf")){return Err("reviewed source must be actual AAF file".into())}
    let sha=str_arg(a,"source_aaf_sha256")?;
    if !hash(sha){return Err("externally reviewed complete AAF SHA256 required".into())}
    let cap=if a.get("max_work_mib").is_some(){guarded::count_arg(a,"max_work_mib",2048)?}else{768};
    if cap<384{return Err("max_work_mib must be 384..2048 for bounded strict CFB/native media".into())}
    let cap=cap<<20;
    let record=guarded::count_arg(a,"record_start_frame",MAX_RECORD-1)?;
    let dest=package::destination(str_arg(a,"dest_dir")?)?;let mut stage=guarded::stage(&dest)?;
    let source_aaf=stage.path.join("source.aaf");
    let (original_aaf,_,aaf_bytes)=guarded::reviewed(&original,Some(&source_aaf),true,sha,aaf::MAX_AAF_BYTES as u64)?;
    // CFB materialized stream and weak-reference allocations are bounded by
    // the existing verified parser; reserve conservative headroom before
    // opening untrusted document objects, then retain only the cut graph.
    crate::resource_limits::reserve(268<<20)?;
    let doc=aaf::read(&original_aaf).map_err(|e|e.to_string())?;drop(original_aaf);
    if record.checked_add(doc.frame_count as u64).is_none_or(|n|n>MAX_RECORD){return Err("record interval crosses admitted 25fps day".into())}
    let map=mappings(a,&doc)?;
    let media=stage.path.join("media");fs::create_dir(&media).map_err(io)?;
    let mut p=Project::default();p.name=doc.name.clone();p.width=doc.width;p.height=doc.height;p.fps=25.;p.base_dir=Some(stage.path.clone());p.render_quality=RenderQuality::Current;p.auto_motion_blur=0.;
    p.color_pipeline.enabled=true;p.color_pipeline.linear_resample=true;p.color_pipeline.input_gamut=0;p.color_pipeline.input_transfer=8;p.color_pipeline.working_gamut=0;p.color_pipeline.output_gamut=0;p.color_pipeline.output_transfer=1;p.color_pipeline.reference_white=100.;
    let(mut ids,mut sources,mut live)=(Vec::new(),Vec::new(),Vec::new());let mut total=aaf_bytes;
    let mut canonical=BTreeSet::new();
    for (i,s) in doc.sources.iter().enumerate(){
        crate::guard::check();
        let mapping=map.get(&(hex(&s.mob_id),s.slot_id)).ok_or("missing explicit physical file source mapping")?;
        let ext=source_file(&mapping.original,s.kind)?;
        let rel=format!("media/source-{i:03}.{ext}");let frozen=stage.path.join(&rel);
        let allowed=if s.kind==Kind::Sound{64<<20}else{MAX_FILE}.min(cap.saturating_sub(total).saturating_sub(320<<20));
        let (_,_,n)=guarded::reviewed(&mapping.original,Some(&frozen),false,&mapping.sha,allowed)?;
        total=total.checked_add(n).ok_or("aggregate reviewed source extent overflow")?;
        if !canonical.insert(mapping.original.canonicalize().map_err(io)?){return Err("ambiguous physical source mapping alias".into())}
        let id=register(&mut p,&stage.path,&rel,s,&mapping.sha,n)?;
        let actual=if s.kind==Kind::Picture{
            verify_picture(&frozen,s)?;
            // The source pin/registry is set before native CFR enrollment
            // below. No incomplete stage is ever published.
            Value::Null
        }else{
            let clock=crate::audio::native_pcm::inspect_source(&frozen,n,&mapping.sha)?;
            if clock.rate!=48000||clock.channels!=2||clock.bits!=24||clock.float||clock.frames!=s.native_count as u64{return Err("actual native PCM24 stereo source clock/sample count differs from AAF".into())}
            serde_json::to_value(clock).map_err(|e|e.to_string())?
        };
        guarded::read_guarded(&frozen,None,false,Some((&mapping.sha,n)),MAX_FILE)?;
        live.push((mapping.original.clone(),mapping.sha.clone(),n));
        sources.push(json!({"file_mob_id":hex(&s.mob_id),"file_slot_id":s.slot_id,"source_name":s.name,"opaque_network_locator":s.locator,"locator_resolved":false,"source_timecode_start_frames":s.source_timecode_start,"source_timecode_slot":s.timecode_slot_id,"source_timecode_label_only":true,"native_rate":s.kind.rate(),"native_extent":s.native_count,"width":s.width,"height":s.height,"asset_id":id,"relative_path":rel,"sha256":mapping.sha,"bytes":n,"explicit_role":mapping.role,"actual_native":actual}));
        ids.push(id);
    }
    let original_aaf_id=registry::register_admission(&mut p,&doc,&ids,sha,aaf_bytes,record)?;
    for (i,s) in doc.sources.iter().enumerate(){
        if s.kind!=Kind::Picture{continue}
        let mapping=map.get(&(hex(&s.mob_id),s.slot_id)).ok_or("reviewed source mapping missing")?;
        p=crate::render::original_vfr::enroll_verified_aaf_cfr25(&p,&ids[i])?;
        let n=sources[i]["bytes"].as_u64().ok_or("missing source byte extent")?;
        sources[i]["actual_native"]=picture_clock(&p,&ids[i],s,&mapping.sha,n)?;
    }
    validate_project(&p)?;
    let (p,rows,placement)=tracks(p,&doc,&ids,record)?;
    let schema=crate::buildinfo::project_schema_version(&p);
    if schema!=38{return Err("unexpected managed high-bit native project schema for external AAF profile".into())}
    #[derive(Serialize)]struct Saved<'a>{kimo:Option<Value>,#[serde(flatten)]project:&'a Project}
    let mut created=None;let kimo=crate::buildinfo::saved_block_version(&mut created,schema);
    let serialized=serde_json::to_vec_pretty(&Saved{kimo,project:&p}).map_err(|e|e.to_string())?;
    let project_hash=sha256_hex(&serialized);guarded::write_new(&stage.path.join("project.kimo"),&serialized)?;
    let mut reopened:Project=serde_json::from_slice(&serialized).map_err(|e|e.to_string())?;reopened.base_dir=Some(stage.path.clone());
    if serde_json::to_value(&reopened).map_err(|e|e.to_string())?!=serde_json::to_value(&p).map_err(|e|e.to_string())?{return Err("reopened AAF project wire state changes exact edit".into())}
    verify_all(&reopened,&doc,&ids,&sources,record)?;
    validate_project(&reopened)?;
    inspect_reviewed_member(&reopened,&reopened.assets[&original_aaf_id],&source_aaf)?;
    let receipt=json!({"schema":"kimo.verified-foreign-aaf-av-edit.1","source_aaf":"source.aaf","original_aaf_asset_id":original_aaf_id,"source_aaf_sha256":sha,"source_aaf_bytes":aaf_bytes,"project":"project.kimo","project_sha256":project_hash,"project_schema":schema,
        "composition":{"mob_id":hex(&doc.composition_mob_id),"name":doc.name,"timecode_start_frames":doc.timecode_start,"timecode_slot_id":doc.timecode_slot_id,"timecode_drop":false,"record_rate":{"num":25,"den":1},"frames":doc.frame_count,"width":doc.width,"height":doc.height,"picture_slot_id":doc.picture_slot_id,"sound_slot_id":doc.sound_slot_id,"picture_physical_track":doc.picture_track,"sound_physical_track":doc.sound_track},
        "placement":placement,"sources":sources,"rows":rows,"audio_source_role":"explicit reviewed stereo FL/FR, not invented acquisition timecode/BWF; original ordinary linked 48k stereo decoder, master processing not asserted source-bit-exact","source_policy":"full byte-identical sources and exact native decoded 10-bit YUV/PTS; no guessed source path, format, effect, gain, transition, sample/record offset or color interpretation"});
    let mb=serde_json::to_vec_pretty(&receipt).map_err(|e|e.to_string())?;let mh=sha256_hex(&mb);
    guarded::write_new(&stage.path.join("manifest.json"),&mb)?;
    guarded::read_guarded(&source_aaf,None,false,Some((sha,aaf_bytes)),aaf::MAX_AAF_BYTES as u64)?;
    guarded::read_guarded(&original,None,false,Some((sha,aaf_bytes)),aaf::MAX_AAF_BYTES as u64)?;
    for (path,sha,n) in &live{guarded::read_guarded(path,None,false,Some((sha,*n)),MAX_FILE)?;}
    stage.check()?;package::sync_dir(&media)?;package::sync_dir(&stage.path)?;crate::guard::check();package::publish(&stage.path,&dest)?;stage.published=true;
    let synced=cfg!(unix)&&dest.parent().is_some_and(|p|package::sync_dir(p).is_ok());
    Ok(json!({"directory":dest,"project":dest.join("project.kimo"),"manifest":dest.join("manifest.json"),"manifest_sha256":mh,"project_sha256":project_hash,"project_schema":schema,"source_aaf_sha256":sha,"record_start_frame":record,"record_out_exclusive_frame":record+doc.frame_count as u64,"linked_pairs":doc.rows.iter().filter(|r|r.picture.is_some()).count(),"original_sources":ids.len(),"parent_directory_synced":synced,"project_changed":false}))
}
fn inspect(_:&mut Session,a:&Value)->Result<Value,String>{
    fields(a,&["source_aaf","source_aaf_sha256"])?;
    let path=guarded::absolute(str_arg(a,"source_aaf")?)?;
    if path.extension().and_then(|v|v.to_str()).is_none_or(|s|!s.eq_ignore_ascii_case("aaf")){return Err("reviewed source must be actual AAF file".into())}
    let sha=str_arg(a,"source_aaf_sha256")?;
    if !hash(sha){return Err("externally reviewed complete AAF SHA256 required".into())}
    let (bytes,_,n)=guarded::reviewed(&path,None,true,sha,aaf::MAX_AAF_BYTES as u64)?;
    crate::resource_limits::reserve(268<<20)?;
    let doc=aaf::read(&bytes).map_err(|e|e.to_string())?;
    drop(bytes);
    let sources=doc.sources.iter().map(|s|json!({"file_mob_id":hex(&s.mob_id),"file_slot_id":s.slot_id,"name":s.name,"opaque_network_locator":s.locator,"required_role":if s.kind==Kind::Picture{PIC_ROLE}else{PCM_ROLE},"native_rate":s.kind.rate(),"native_extent":s.native_count,"width":s.width,"height":s.height,"source_timecode_start_frames":s.source_timecode_start,"source_timecode_slot_id":s.timecode_slot_id,"source_timecode_label_only":true})).collect::<Vec<_>>();
    let rows=doc.rows.iter().map(|r|{
        let show=|e:&aaf::Edit|{let s=&doc.sources[e.source_index];json!({"master_mob_id":hex(&e.master_mob_id),"master_slot_id":e.master_slot_id,"file_mob_id":hex(&s.mob_id),"file_slot_id":s.slot_id,"native_source_start":e.source_start,"native_source_rate":s.kind.rate()})};
        json!({"record_start_frame":r.record_start,"frame_count":r.frame_count,"picture":r.picture.as_ref().map(show),"sound":r.sound.as_ref().map(show),"filler":r.picture.is_none()})
    }).collect::<Vec<_>>();
    guarded::read_guarded(&path,None,false,Some((sha,n)),aaf::MAX_AAF_BYTES as u64)?;
    Ok(json!({"source_aaf_sha256":sha,"source_aaf_bytes":n,"physical_graph_sha256":registry::graph(&doc)?,
        "composition":{"mob_id":hex(&doc.composition_mob_id),"name":doc.name,"timecode_start_frames":doc.timecode_start,"timecode_slot_id":doc.timecode_slot_id,"timecode_drop":false,"record_rate":{"num":25,"den":1},"frame_count":doc.frame_count,"width":doc.width,"height":doc.height,"picture_slot_id":doc.picture_slot_id,"sound_slot_id":doc.sound_slot_id,"picture_physical_track":doc.picture_track,"sound_physical_track":doc.sound_track},
        "required_source_mappings":sources,"rows":rows,"locator_resolved":false,"source_media_probed":false,"project_changed":false}))
}
pub(super) fn inspect_command()->Command{Command{name:"inspect_verified_foreign_aaf_av_edit",mutates:false,description:"Inspect a reviewed foreign AAF picture/stereo cut graph without opening external media or locators. Strict bounded CFB, standard MobID/slot, source and record clocks, required explicit source mapping roles, exact paired SourceClip/Filler rows. The file must match its complete reviewed SHA256; no project change.",
schema:obj(vec![("source_aaf",s("absolute reviewed foreign AAF file")),("source_aaf_sha256",s("externally reviewed complete AAF SHA256"))],&["source_aaf","source_aaf_sha256"]),run:inspect}}
pub(super) fn command()->Command{Command{name:"ingest_verified_foreign_aaf_av_edit",mutates:false,description:"Create a detached portable exact standard foreign AAF 25fps flat picture + linked 48k stereo PCM24 reconform. Reviewed full AAF SHA and exact file MobID/slot full original SHA mappings only; no locator resolution, no lost effects or clock rounding. Actual silent BT709 native high10 4:2:2 AVC MOV/MP4 clocks and native WAVE checked against standard CDCI/PCM descriptors. Exact source/timecode and paired cut/filler intervals, native highbit source rendering and linked A/V edits. Fresh atomic output; does not change open project.",
    schema:obj(vec![("source_aaf",s("absolute reviewed foreign AAF file")),("source_aaf_sha256",s("externally reviewed complete SHA256")),("sources",json!({"type":"array","minItems":2,"maxItems":16,"items":{"type":"object","additionalProperties":false,"required":["file_mob_id","file_slot_id","path","sha256","role"],"properties":{"file_mob_id":{"type":"string","description":"exact lowercase 32-byte physical file MobID hex in AAF storage byte order"},"file_slot_id":{"type":"integer","minimum":1},"path":{"type":"string","description":"explicit absolute original source path, never derived from AAF locator"},"sha256":{"type":"string","description":"complete independently reviewed original SHA256"},"role":{"type":"string","enum":[PIC_ROLE,PCM_ROLE]}}}})),("record_start_frame",json!({"type":"integer","minimum":0,"maximum":MAX_RECORD-1})),("dest_dir",s("new absolute portable destination directory")),("max_work_mib",json!({"type":"integer","minimum":384,"maximum":2048,"default":768}))],&["source_aaf","source_aaf_sha256","sources","record_start_frame","dest_dir"]),run:ingest}}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn actual_foreign_sdk_aaf_exact_mob_clock_and_paired_component_inventory() {
        // Independent pyaaf2 1.7.1 generated standard CFB; no SDK at runtime,
        // no source media opened or guessed from its duplicate offline URLs.
        let bytes=include_bytes!("../../../../../tests/data/foreign_aaf_av_exact_cuts.aaf");
        let d=aaf::read(bytes).unwrap();
        assert_eq!((d.width,d.height,d.frame_count,d.timecode_start),(320,180,13,185001));
        assert_eq!((d.picture_track,d.sound_track),(4,7));
        assert_eq!(d.sources.len(),4);assert_eq!(d.rows.len(),6);
        assert!(d.rows[0].picture.is_none()&&d.rows[2].sound.is_none()&&d.rows[5].picture.is_none());
        let row=&d.rows[1];assert_eq!((row.record_start,row.frame_count),(1,3));
        assert_eq!(row.picture.as_ref().unwrap().source_start,2);
        assert_eq!(row.sound.as_ref().unwrap().source_start,3857);
        assert_eq!(d.rows[3].sound.as_ref().unwrap().source_start,7773);
        assert_eq!(d.sources.iter().filter(|s|s.kind==Kind::Picture).count(),2);
        assert!(d.sources.iter().all(|s|s.slot_id==5));
        assert!(d.sources.iter().all(|s|s.locator.contains("NONEXISTENT_WORKSTATION")));
    }
    #[test]
    fn actual_foreign_standard_dictionary_type_contradiction_and_truncated_cfb_refuse() {
        let bad=include_bytes!("../../../../../tests/data/foreign_aaf_av_contradictory_meta.aaf");
        assert!(aaf::read(bad).unwrap_err().to_string().contains("property definition"));
        let owner=include_bytes!("../../../../../tests/data/foreign_aaf_av_contradictory_owner.aaf");
        assert!(aaf::read(owner).unwrap_err().to_string().contains("property definition"));
        let good=include_bytes!("../../../../../tests/data/foreign_aaf_av_exact_cuts.aaf");
        assert!(aaf::read(&good[..4096]).is_err());
    }
}
