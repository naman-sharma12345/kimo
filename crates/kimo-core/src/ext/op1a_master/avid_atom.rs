//! Exact verified foreign OP1a -> real Avid editorial OP-Atom clip set.
//! Rewrap the actual original VC3 coding units and PCM24 words, no encoding,
//! colour transform, floating audio conversion, guessed channel role or clock.
use super::*;
#[path = "avid_atom_wire.rs"]
mod physical;
#[path = "avid_atom_publish.rs"]
mod publication;
const MAX_MXF:u64=MAX_COUNT*(wire::EDIT as u64+1024)+(2<<20);

fn child<'a,'i>(n:roxmltree::Node<'a,'i>,name:&str)->Result<roxmltree::Node<'a,'i>,String>{
    let v=n.children().filter(|c|c.is_element()&&c.tag_name().name()==name).collect::<Vec<_>>();
    if v.len()!=1{return Err(format!("Avid BBC SDK {name} element inventory differs"))}Ok(v[0])
}
fn text(n:roxmltree::Node,name:&str)->Result<String,String>{Ok(child(n,name)?.text().ok_or("Avid SDK missing text")?.to_owned())}
fn eq(n:roxmltree::Node,name:&str,want:&str)->Result<(),String>{if text(n,name)?!=want{return Err(format!("Avid BBC SDK {name} differs"))}Ok(())}
fn attr(n:roxmltree::Node,name:&str,want:&str)->Result<(),String>{if n.attribute(name)!=Some(want){return Err(format!("Avid BBC SDK attribute {name} differs"))}Ok(())}
fn array<'a,'i>(n:roxmltree::Node<'a,'i>,name:&str,item:&str,count:usize)->Result<Vec<roxmltree::Node<'a,'i>>,String>{
    let e=child(n,name)?;attr(e,"size",&count.to_string())?;
    let v=e.children().filter(|q|q.is_element()).collect::<Vec<_>>();
    if v.len()!=count||v.iter().enumerate().any(|(i,q)|q.tag_name().name()!=item||q.attribute("index").and_then(|x|x.parse::<usize>().ok())!=Some(i)){return Err(format!("Avid BBC SDK {name} array differs"))}Ok(v)
}
fn document(xml:&[u8])->Result<roxmltree::Document<'_>,String>{
    let s=std::str::from_utf8(xml).map_err(|_|"Avid BBC SDK XML non-UTF8")?;
    let d=roxmltree::Document::parse(s).map_err(|e|format!("Avid BBC SDK XML: {e}"))?;
    let root=d.root_element();
    if root.tag_name().name()!="bmx"||root.tag_name().namespace()!=Some("http://bbc.co.uk/rd/bmx/201312")||root.descendants().any(|n|n.is_element()&&matches!(n.tag_name().name(),"warning"|"error"|"fatal")){return Err("Avid BBC SDK XML namespace or warning/error differs".into())}
    let app=child(root,"application")?;eq(app,"name","mxf2raw")?;eq(app,"lib_version",SDK)?;
    let checks=child(root,"checks")?;eq(checks,"is_complete","true")?;eq(checks,"last_frame","true")?;Ok(d)
}
fn umid(value:&str)->Result<String,String>{
    let parts=value.strip_prefix("urn:smpte:umid:").ok_or("missing physical SDK package UMID")?.split('.').collect::<Vec<_>>();
    if parts.len()!=8||parts.iter().any(|v|v.len()!=8||!v.bytes().all(|c|c.is_ascii_hexdigit())){return Err("Avid BBC SDK malformed physical UMID".into())}
    Ok(parts.concat().to_ascii_lowercase())
}
fn packages(file:roxmltree::Node)->Result<(String,String),String>{
    let mp=array(file,"material_packages","material_package",1)?[0];
    let fp=array(file,"file_source_packages","file_source_package",1)?[0];
    Ok((umid(&text(mp,"package_uid")?)?,umid(&text(fp,"package_uid")?)?))
}
fn source_sdk_ids(xml:&[u8])->Result<(String,String),String>{
    let d=document(xml)?;let file=array(d.root_element(),"files","file",1)?[0];packages(file)
}
fn sdk_atom(xml:&[u8],p:&physical::Atom,role:usize,tc:&str,label:&str)->Result<Value,String>{
    let d=document(xml)?;let root=d.root_element();let file=array(root,"files","file",1)?[0];
    eq(file,"mxf_version","1.1")?;eq(file,"frame_wrapped","false")?;
    let op=child(file,"op_label")?;
    if op.text()!=Some("OPAtom"){return Err("Avid SDK did not reopen actual OPAtom".into())}
    attr(op,"multi_source_clip","true")?;attr(op,"multi_essence_track","true")?;attr(op,"label","urn:smpte:ul:060e2b34.04010102.0d010201.10030000")?;
    let (material,file_id)=packages(file)?;
    if material!=p.graph.material_umid||file_id!=p.graph.actual_file_umid{return Err("actual Avid SDK package UID differs from physical preflight".into())}
    let clip=child(root,"clip")?;eq(clip,"name",label)?;
    let rate=format!("{}/1",p.index_edit_rate);let count=p.index_duration.to_string();
    for n in [clip,array(clip,"tracks","track",1)?[0]]{
        eq(n,"edit_rate",&rate)?;attr(child(n,"duration")?,"count",&count)?;
        if n.children().any(|q|q.is_element()&&matches!(q.tag_name().name(),"lead_filler_offset"|"precharge"|"rollout"|"max_precharge"|"max_rollout")){return Err("Avid SDK unexpected trim/precharge/offset".into())}
    }
    let tc_container=child(clip,"start_timecodes")?;let time=child(tc_container,"material")?;
    if time.text()!=Some(tc)||tc_container.children().filter(|q|q.is_element()).count()!=1{return Err("Avid material clock differs or fabricated source timecode".into())}
    if role!=0{attr(time,"rate","25")?;}
    let t=array(clip,"tracks","track",1)?[0];
    eq(t,"essence_kind",if role==0{"Picture"}else{"Sound"})?;
    eq(t,"essence_type",if role==0{"VC3_1080p_1235"}else{"WAVE_PCM"})?;
    eq(t,"ec_label",if role==0{"urn:smpte:ul:060e2b34.04010101.0e040301.02060101"}else{"urn:smpte:ul:060e2b34.04010101.0d010301.02060200"})?;
    let track_pack=array(t,"packages","package",1)?[0];let mp=child(track_pack,"material")?;let fp=child(track_pack,"file_source")?;
    if umid(&text(mp,"package_uid")?)?!=material||umid(&text(fp,"package_uid")?)?!=file_id{return Err("Avid SDK material/file track reference mismatch".into())}
    eq(mp,"track_id",&(role+1).to_string())?;eq(mp,"track_number",if role==2{"2"}else{"1"})?;
    eq(fp,"track_id","1")?;eq(fp,"track_number",if role==0{"0x15010601"}else{"0x16010201"})?;
    let avid=child(clip,"avid")?;eq(avid,"project_name","Kimo")?;
    if role==0{
        eq(avid,"resolution_id","1235")?;
        let v=child(t,"picture_descriptor")?;
        for (k,w) in [("coding_label","urn:smpte:ul:060e2b34.04010101.0e040201.02040100"),("stored_width","1920"),("stored_height","1080"),("display_width","1920"),("display_height","1080"),("display_x_offset","0"),("display_y_offset","0"),("aspect_ratio","16/9")]{eq(v,k,w)?;}
        attr(child(v,"signal_standard")?,"value","4")?;attr(child(v,"frame_layout")?,"value","0")?;
        let c=child(v,"cdci_descriptor")?;eq(c,"component_depth","10")?;eq(c,"horiz_subsamp","2")?;eq(c,"vert_subsamp","1")?;attr(child(c,"color_siting")?,"value","4")?;
    }else{
        let v=child(t,"sound_descriptor")?;for(k,w)in[("sampling_rate","48000/1"),("bits_per_sample","24"),("block_align","3"),("channel_count","1")]{eq(v,k,w)?;}
    }
    Ok(json!({"sdk":"BBC BMX 1.6.0","operational_pattern":"OPAtom","frame_wrapped":false,"material_umid":material,"file_umid":file_id,"material_track_id":role+1,"file_track_id":1,
        "actual_edit_rate":rate,"actual_duration":p.index_duration,"non_drop_material_timecode":tc,"complete_and_last_indexed_essence_checked":true,"report_sha256":sha256_hex(xml)}))
}
fn reader_report(reader:&Trusted,path:&Path,prefix:&Path,avid:bool)->Result<Vec<u8>,String>{
    let mut cmd=reader.command();
    cmd.args(["--log-level","2","--check-complete","--check-end","--read-ess"]);
    if avid{cmd.arg("--avid");}else{cmd.arg("--mca-detail");}
    cmd.args(["-i","--info-format","xml","--ess-out"]).arg(prefix).arg(path);
    reader.run(&mut cmd,1<<20,180)
}
fn picture_hash(ff:&Trusted,path:&Path,ordinal:u64)->Result<String,String>{
    let t=format!("{:.2}",ordinal as f64/25.);
    let mut cmd=ff.command();
    cmd.args(["-nostdin","-v","error","-ss",&t,"-i"]).arg(path).args(["-map","0:v:0","-an","-sn","-dn","-frames:v","1","-pix_fmt","yuv422p10le","-threads:v","2","-f","rawvideo","-"]);
    let b=ff.run(&mut cmd,FEED,90)?;
    if b.len()!=FEED||b.chunks_exact(2).any(|q|u16::from_le_bytes(q.try_into().unwrap())>1023){return Err("Avid rewrap actual decoded native YUV10 raster extent/code differs".into())}
    Ok(sha256_hex(&b))
}
fn raw_picture_hash(ff:&Trusted,raw:&Path)->Result<String,String>{
    let mut cmd=ff.command();
    cmd.args(["-nostdin","-v","error","-f","dnxhd","-i"]).arg(raw).args(["-map","0:v:0","-an","-sn","-dn","-frames:v","1","-pix_fmt","yuv422p10le","-threads:v","2","-f","rawvideo","-"]);
    let b=ff.run(&mut cmd,FEED,90)?;
    if b.len()!=FEED||b.chunks_exact(2).any(|q|u16::from_le_bytes(q.try_into().unwrap())>1023){return Err("Avid rewrap actual native VC3 decoded raster extent/code differs".into())}Ok(sha256_hex(&b))
}
fn exact_members(dir:&Path,names:&[&str])->Result<(),String>{
    if regular_dir(dir)?!=dir{return Err("Avid rewrap stage directory identity differs".into())}
    let mut seen=BTreeSet::new();
    for e in fs::read_dir(dir).map_err(io)?{
        crate::guard::check();
        let name=e.map_err(io)?.file_name().into_string().map_err(|_|"Avid staged member invalid UTF8")?;
        if !names.contains(&name.as_str())||!seen.insert(name){return Err("Avid rewrap unexpected staged member".into())}
    }
    if seen.len()!=names.len(){return Err("Avid rewrap expected staged members missing".into())}Ok(())
}
fn export(_: &mut Session,a:&Value)->Result<Value,String>{
    let allowed=["source_path","source_sha256","input_profile","audio_role","clip_name","dest_dir","max_work_mib"];
    if a.as_object().is_none_or(|v|v.keys().any(|k|!allowed.contains(&k.as_str()))){return Err("unknown verified Avid OP-Atom rewrap field".into())}
    if str_arg(a,"input_profile")?!=PROFILE||str_arg(a,"audio_role")?!=ROLE{return Err("Avid rewrap requires externally reviewed admitted OP1a intended display/explicit FL-FR role".into())}
    let label=str_arg(a,"clip_name")?;
    if label.trim().is_empty()||label.encode_utf16().count()>120||label.chars().any(char::is_control){return Err("Avid rewrap needs bounded explicit clip label".into())}
    let original=absolute(str_arg(a,"source_path")?)?;
    if original.extension().and_then(|v|v.to_str()).is_none_or(|v|!v.eq_ignore_ascii_case("mxf")){return Err("Avid rewrap source must be reviewed native OP1a MXF".into())}
    let sha=str_arg(a,"source_sha256")?;
    let cap=if a.get("max_work_mib").is_some(){count_arg(a,"max_work_mib",2048)?}else{512};
    if cap<256{return Err("Avid rewrap max_work_mib is 256..2048".into())}let cap=cap<<20;
    let dest=package::destination(str_arg(a,"dest_dir")?)?;let mut st=publication::Stage::new(&dest)?;
    let work=st.path.join("work");fs::create_dir(&work).map_err(io)?;let work_identity=publication::DirPin::new(&work)?;
    let input=work.join("original.mxf");
    let (_,_,input_bytes)=reviewed(&original,Some(&input),false,sha,MAX_MXF.min(cap.saturating_sub(208<<20)))?;
    // Original producer-independent physical preflight BEFORE the trusted
    // SDK is allowed to interpret the reviewed copy.
    let source=wire::inspect_foreign(&input,MAX_MXF,sha)?;
    if source.bytes!=input_bytes||source.count==0||source.count>MAX_COUNT||source.rows.len()!=source.count as usize{return Err("Avid rewrap reviewed source physical inventory differs".into())}
    let vc_bytes=source.count*VC3 as u64;let mono_bytes=source.count*MONO as u64;
    let picture_cap=vc_bytes+(2<<20);let mono_cap=mono_bytes+(1<<20);
    let output_cap=picture_cap+2*mono_cap;
    // Initial private source, complete extracted input, stereo WAV, actual
    // output and verified private output copies, extracted SDK result,
    // three executable snapshots and single decoded-frame work.
    let cost=input_bytes+3*vc_bytes+10*mono_bytes+2*output_cap+3*MAX_TOOL+2*FEED as u64+(8<<20);
    if cost>cap{return Err("Avid rewrap conservative complete staged work exceeds max_work_mib".into())}
    let writer=Trusted::install(&work,"KIMO_OP1A_BMX_WRITER","raw2bmx")?;let reader=Trusted::install(&work,"KIMO_OP1A_BMX_READER","mxf2raw")?;let ff=Trusted::install(&work,"KIMO_OP1A_FFMPEG","ffmpeg")?;
    let wv=writer.version("raw2bmx")?;let rv=reader.version("mxf2raw")?;
    let fv=ff.run(ff.command().arg("-version"),16384,20)?;
    let fv=std::str::from_utf8(&fv).map_err(|_|"Avid rewrap invalid FFmpeg version")?.lines().next().ok_or("missing FFmpeg version")?.to_owned();
    if !fv.starts_with("ffmpeg version "){return Err("Avid rewrap invalid trusted FFmpeg".into())}
    read_guarded(&input,None,false,Some((sha,input_bytes)),MAX_MXF)?;
    let prefix=work.join("from-op1a");
    let report=reader_report(&reader,&input,&prefix,false)?;
    let tc=tc_string(source.timecode);
    let sdk_source=wire::sdk_tracks(&report,source.count as usize,&tc,source.track_ids)?;
    let (sdk_material,sdk_file)=source_sdk_ids(&report)?;
    let hex_id=|v:&[u8]|v.iter().map(|b|format!("{b:02x}")).collect::<String>();
    let source_material=hex_id(&source.material_umid);let source_file=hex_id(&source.source_umid);
    if sdk_material!=source_material||sdk_file!=source_file{return Err("Avid rewrap SDK source package identity differs from guarded physical OP1a preflight".into())}
    let vc=work.join("from-op1a_v0.raw");let left=work.join("from-op1a_a0.raw");let right=work.join("from-op1a_a1.raw");
    let lh=sha256_hex(&source.left);let rh=sha256_hex(&source.right);
    read_guarded(&vc,None,false,Some((&source.vc3_sha256,vc_bytes)),vc_bytes)?;
    read_guarded(&left,None,false,Some((&lh,mono_bytes)),mono_bytes)?;
    read_guarded(&right,None,false,Some((&rh,mono_bytes)),mono_bytes)?;
    let mut interleaved=Vec::with_capacity((2*mono_bytes) as usize);
    for (l,r) in source.left.chunks_exact(3).zip(source.right.chunks_exact(3)){interleaved.extend_from_slice(l);interleaved.extend_from_slice(r);}
    let pcm=wire::Audio{data:interleaved,left:source.left.clone(),right:source.right.clone()};
    let wav=work.join("reviewed-native-stereo.wav");let wave=wire::canonical_wav(&pcm);let wave_sha=sha256_hex(&wave);write_new(&wav,&wave)?;
    let wave_bytes=wave.len() as u64;drop(wave);
    let output=st.path.join("avid");
    let mut cmd=writer.command();
    cmd.args(["--log-level","2","-t","avid","-o"]).arg(&output).args(["-f","25","-y",&tc,"--clip",label,"--project","Kimo","--umid-type","uuid","--dur",&source.count.to_string(),"--track-map","mono",
        "-a","16:9","--signal-std","st274","--frame-layout","fullframe","--transfer-ch","bt709","--coding-eq","bt709","--color-prim","bt709","--color-siting","cositing","--black-level","64","--white-level","940","--color-range","897","--vc3_1080p_1235"]).arg(&vc).arg("--wave").arg(&wav);
    read_guarded(&vc,None,false,Some((&source.vc3_sha256,vc_bytes)),vc_bytes)?;
    read_guarded(&wav,None,false,Some((&wave_sha,wave_bytes)),wave_bytes)?;
    writer.run(&mut cmd,1<<16,180)?;
    read_guarded(&vc,None,false,Some((&source.vc3_sha256,vc_bytes)),vc_bytes)?;
    read_guarded(&wav,None,false,Some((&wave_sha,wave_bytes)),wave_bytes)?;
    let names=["avid_v1.mxf","avid_a1.mxf","avid_a2.mxf"];let roles=["picture","FL","FR"];
    exact_members(&st.path,&["work",names[0],names[1],names[2]])?;
    let mut atoms=Vec::new();let mut snapshots=Vec::new();
    for (i,name) in names.iter().enumerate(){
        let p=st.path.join(name);let bound=if i==0{picture_cap}else{mono_cap};
        let atom=physical::scan(&p,i,&source,bound,label)?;
        // A separately captured verified copy is the only emitted Atom
        // presented to the SDK or FFmpeg, never a mutable output filename.
        let snap=work.join(format!("checked-atom-{i}.mxf"));
        read_guarded(&p,Some(&snap),false,Some((&atom.sha256,atom.bytes)),bound)?;
        snapshots.push(snap);atoms.push(atom);
    }
    let material=&atoms[0].graph.material_umid;let all=&atoms[0].graph.file_umids;
    if material==&source_material||material==&source_file||all.iter().any(|id|id==&source_material||id==&source_file)||
        atoms.iter().enumerate().any(|(i,v)|&v.graph.material_umid!=material||&v.graph.file_umids!=all||v.graph.actual_file_umid!=all[i]||v.graph.material_timecode_frame!=source.timecode){
        return Err("Avid rewrap actual shared MaterialPackage or distinct FileSourcePackage closure differs".into())
    }
    let mut reports=Vec::new();
    for i in 0..3{
        let e=work.join(format!("from-atom-{i}"));
        let q=&atoms[i];read_guarded(&snapshots[i],None,false,Some((&q.sha256,q.bytes)),q.bytes)?;
        let xml=reader_report(&reader,&snapshots[i],&e,true)?;
        let sdk=sdk_atom(&xml,q,i,&tc,label)?;
        let raw=work.join(format!("from-atom-{i}_{}0.raw",if i==0{"v"}else{"a"}));
        read_guarded(&raw,None,false,Some((&q.essence_sha256,q.essence_bytes)),q.essence_bytes)?;
        read_guarded(&snapshots[i],None,false,Some((&q.sha256,q.bytes)),q.bytes)?;
        reports.push(json!({"file":names[i],"explicit_role":roles[i],"physical":q,"independent_sdk":sdk,"file_sha256":q.sha256,"file_bytes":q.bytes}));
    }
    let mut rows=Vec::new();let mut f=open_regular(&vc)?;let mut coded=vec![0u8;VC3];let one=work.join("one.vc3");
    for(i,row)in source.rows.iter().enumerate(){
        crate::guard::check();f.read_exact(&mut coded).map_err(io)?;
        if sha256_hex(&coded)!=row.vc3_sha256{return Err("Avid raw coding unit changed before native decode".into())}
        write_new(&one,&coded)?;let raw=raw_picture_hash(&ff,&one)?;remove(&one)?;
        let input_words=picture_hash(&ff,&input,i as u64)?;
        let atom_words=picture_hash(&ff,&snapshots[0],i as u64)?;
        if raw!=input_words||raw!=atom_words{return Err(format!("Avid actual full decoded source/raw/output YUV10 differ at physical ordinal {i}"))}
        rows.push(json!({"source_ordinal":i,"timecode":tc_string(source.timecode+i as u64),"vc3_sha256":row.vc3_sha256,"decoded_yuv422p10le_sha256":raw,"FL_pcm24_sha256":row.fl_sha256,"FR_pcm24_sha256":row.fr_sha256}));
    }
    if f.read(&mut[0]).map_err(io)?!=0{return Err("Avid source raw picture trailing bytes".into())}drop(f);
    let interleaved_sha=sha256_hex(&pcm.data);drop(pcm);
    reader.finish()?;writer.finish()?;ff.finish()?;
    read_guarded(&input,None,false,Some((sha,input_bytes)),MAX_MXF)?;
    read_guarded(&original,None,false,Some((sha,input_bytes)),MAX_MXF)?;
    for (i,v) in atoms.iter().enumerate(){
        read_guarded(&snapshots[i],None,false,Some((&v.sha256,v.bytes)),v.bytes)?;
        read_guarded(&st.path.join(names[i]),None,false,Some((&v.sha256,v.bytes)),v.bytes)?;
    }
    let summary=json!({"schema":"kimo.verified-lossless-op1a-to-avid-editorial-atom.1","source_op1a_sha256":sha,"source_op1a_bytes":input_bytes,"source_physical_material_umid":source_material,"source_physical_file_umid":source_file,"source_sdk_package_ids_match_physical":true,"source_material_track_ids":source.track_ids,"source_verified_sdk":sdk_source,
        "clip_name":label,"input_profile":PROFILE,"material_umid":material,"file_source_umids":all,"material_timecode":tc,"timecode_drop":false,"edit_rate":{"num":25,"den":1},"picture_frames":source.count,"audio_sample_rate":48000,"audio_sample_frames_each":source.count*AUDIO_FRAME as u64,
        "native_picture_codec":"VC-3 CID1235 DNxHD185x 1920x1080p25 10bit co-sited BT709","picture_compressed_essence_sha256":source.vc3_sha256,
        "audio_PCM24_stereo_interleaved_sha256":interleaved_sha,"FL_complete_PCM24_sha256":lh,"FR_complete_PCM24_sha256":rh,
        "picture_reencoded":false,"color_transformed":false,"audio_resampled_or_gain_changed":false,"exact_compressed_picture_and_pcm_words":true,
        "roles_explicit_source_MCA_to_material_A1_A2":true,"atom_speaker_MCA_embedded":false,"acquisition_timecode_inferred":false,
        "files":reports,"frames":rows,"trusted_tools":{"bmx_writer":{"version":wv,"sha256":writer.sha},"bmx_reader":{"version":rv,"sha256":reader.sha},"ffmpeg":{"version":fv,"sha256":ff.sha}}});
    st.check()?;if regular_dir(&work)?!=work{return Err("Avid rewrap work directory identity differs".into())}work_identity.check(&work)?;
    fs::remove_dir_all(&work).map_err(io)?;
    let mb=serde_json::to_vec_pretty(&summary).map_err(|e|e.to_string())?;let ms=sha256_hex(&mb);let manifest=st.path.join("manifest.json");write_new(&manifest,&mb)?;
    exact_members(&st.path,&[names[0],names[1],names[2],"manifest.json"])?;
    read_guarded(&original,None,false,Some((sha,input_bytes)),MAX_MXF)?;
    let mut final_members=atoms.iter().enumerate().map(|(i,v)|(names[i],v.sha256.as_str(),v.bytes)).collect::<Vec<_>>();
    final_members.push(("manifest.json",ms.as_str(),mb.len() as u64));
    st.finish(&dest,&final_members)?;
    let synced=cfg!(unix)&&dest.parent().is_some_and(|p|package::sync_dir(p).is_ok());
    Ok(json!({"directory":dest,"manifest":dest.join("manifest.json"),"manifest_sha256":ms,"picture":dest.join(names[0]),"FL":dest.join(names[1]),"FR":dest.join(names[2]),
        "source_sha256":sha,"material_umid":material,"picture_frames":source.count,"material_timecode":tc,"PCM24_samples_each":source.count*AUDIO_FRAME as u64,
        "exact_native_essence_rewrap":true,"picture_reencoded":false,"parent_directory_synced":synced}))
}
pub(super) fn command()->Command{
    Command{name:"rewrap_verified_op1a_to_avid_atom",mutates:false,description:"Losslessly rewrap reviewed native OP1a picture and stereo PCM into three genuine Avid editorial OP-Atom MXFs. Strict 1080p25 VC-3 CID1235 and 48k PCM24 FL/FR. Exact compressed picture and PCM24 bytes, source material non-drop timecode, fresh common MaterialPackage and distinct FileSourcePackages, explicit A1/A2 role receipt (not embedded MCA). Physical complete primer/metadata graph/partition/CBE/RIP checks and independent BBC SDK + decoded YUV10; no re-encode, color conversion, proprietary app certification or overwrite.",
        schema:obj(vec![("source_path",s("absolute reviewed native 1080p25 OP1a MXF")),("source_sha256",s("complete independently reviewed source SHA256")),("input_profile",json!({"type":"string","enum":[PROFILE]})),("audio_role",json!({"type":"string","enum":[ROLE]})),("clip_name",s("explicit new Avid clip label")),("dest_dir",s("absolute NEW output clip-set directory")),("max_work_mib",json!({"type":"integer","minimum":256,"maximum":2048,"default":512}))],
            &["source_path","source_sha256","input_profile","audio_role","clip_name","dest_dir"]),run:export}
}
