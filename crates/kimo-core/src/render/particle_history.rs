//! Ordinary layer-follow emitters must decode their birth/collision-time
//! donor windows, not clamp every historical lookup to the current frame.
//! Initial exact route: normal-rate media (and stills), with audited pure
//! named graph inputs in the owning sequence. Other media history routes
//! fail explicitly rather than silently substituting an edge picture.
use super::{Cache,Clip,Project,Source,TimeMode,clip_local_time};
use crate::particles::{Emitter,EMIT_BIN};
use std::collections::{HashMap,HashSet};

pub(super) type Span=(f64,f64);

pub(super) fn bins(e:&Emitter,lo:f64,hi:f64)->Result<(i64,i64),String>{
    let lmax=e.life+e.life_var.abs();
    if !lo.is_finite()||!hi.is_finite()||lo>hi||!lmax.is_finite()||lmax<0.{
        return Err("invalid silhouette history bin interval".into())
    }
    let a=if e.prewarm{lo-lmax}else{(lo-lmax).max(0.)};
    let first=(a/EMIT_BIN).floor();
    let last=(hi/EMIT_BIN).floor();
    if !first.is_finite()||!last.is_finite()||first<i64::MIN as f64||last>=i64::MAX as f64{
        return Err("silhouette history bin index outside range".into())
    }
    let (first,last)=(first as i64,last as i64);
    if last.checked_sub(first).and_then(|n|n.checked_add(1)).and_then(|n|usize::try_from(n).ok()).is_none(){
        return Err("silhouette history bin count overflow".into())
    }
    Ok((first,last))
}
pub(super) fn bin_time(start:f64,b:i64)->f64{start+((b as f64+0.5)*EMIT_BIN).max(0.)}
fn follow_ids(e:&Emitter)->impl Iterator<Item=&str>{
    std::iter::once(e.emit_clip.as_str()).filter(|_|e.shape=="layer"&&e.emit_follow&&!e.emit_clip.is_empty())
        .chain(e.colliders.iter().filter(|x|x.kind=="layer"&&x.follow).map(|x|x.clip_id.as_str()))
}
fn normal(c:&Clip)->bool{
    matches!(c.time_mode,TimeMode::Normal)&&c.reverse_picture.is_none()&&c.time_remap.is_none()
        &&c.analytic_speed_curve.is_none()&&c.speed_curve.is_none()&&c.speed==1.
        &&c.speed_blend.is_off()&&c.posterize_fps==0.&&c.echo.is_none()
}
fn picture_media(p:&Project,c:&Clip)->bool{
    matches!(&c.source,Source::Media{asset} if p.assets.get(asset).is_some_and(|a|a.width>0))
        &&!c.props.get("audio_only").is_some_and(|v|v.at(0.)>=0.5)
}
fn layer_windowed(p:&Project,id:&str)->bool{
    let mut seen=HashSet::new();
    let mut pending=vec![id.to_owned()];
    while let Some(id)=pending.pop(){
        if !seen.insert(id.clone()){continue}
        // Treat exhausted traversal as unproven windowed history.
        if seen.len()>4096{return true}
        let Some(c)=p.find_clip(&id) else{continue};
        if picture_media(p,c)||matches!(c.source,Source::Code(_))
            ||matches!(&c.source,Source::Media{asset} if !p.assets.contains_key(asset)){return true}
        if let Source::Precomp{tracks,..}=&c.source{
            if super::temporal_media::contains_windowed_source(tracks){return true}
        }
        pending.extend(crate::model::clip_refs(c).into_iter().map(|(_,id)|id));
        pending.extend(c.effects.iter().filter_map(|e|{
            let k=match e.kind.as_str(){"keyer"=>Some("ref_clip"),"lens_flare"=>Some("occluder"),_=>None};
            k.and_then(|k|e.strings.get(k)).cloned()
        }));
        pending.extend(c.parent.clone());
        if pending.len()>4096{return true}
    }
    false
}
fn visibility(c:&Clip,span:Span)->Option<Span>{
    let end=c.start+c.duration-1e-9;
    if end<=c.start||span.1<c.start-1e-9||span.0>=end{return None}
    let last=end.next_down();
    Some((span.0.max(c.start).min(last),span.1.max(c.start).min(last)))
}
fn active(c:&Clip,t:f64)->bool{t>=c.start-1e-9&&t<c.start+c.duration-1e-9}
fn unsupported(detail:impl std::fmt::Display)->String{
    format!("particle history media coverage unsupported: {detail}; use a normal-rate direct/named native donor or pre-render the simulation")
}

#[derive(Clone)]
struct Donor<'a>{clip:&'a Clip,chain:Vec<&'a Clip>}
struct Target<'a>{id:&'a str,donors:Vec<Donor<'a>>}
fn collect<'a>(p:&'a Project,id:&str,chain:&mut Vec<&'a Clip>,out:&mut Vec<Donor<'a>>,remaining:&mut usize)->Result<(),String>{
    *remaining=remaining.checked_sub(1).ok_or_else(||unsupported("too many donor dependency paths"))?;
    if chain.len()>=3||chain.iter().any(|c|c.id==id){return Err(unsupported("nested/cyclic history donor"))}
    let mut list=p.tracks.iter().flat_map(|tr|tr.clips.iter()).filter(|c|c.id==id);
    let c=list.next().ok_or_else(||unsupported(format!("donor '{id}' outside its owning sequence")))?;
    if list.next().is_some()||!p.find_clip(id).is_some_and(|actual|std::ptr::eq(actual,c.as_ref())){
        return Err(unsupported(format!("ambiguous donor '{id}'")))
    }
    if !normal(c)||c.parent.is_some()||c.mask.is_some()||c.grade_graph.is_some()||p.grade_scopes.clip_has_grade(id)||c.transition_in.is_some()
        ||c.motion_path.is_some()||c.corners.is_some()||c.text_fx.is_some()||c.motion_blur>0.
        ||p.shutter_for(c)>0.&&["x","y","scale","rotation"].iter().any(|k|
            c.props.get(*k).is_some_and(|q|!q.keys.is_empty()||!q.expr.is_empty()))
        ||c.props.keys().any(|k|matches!(k.as_str(),"flow_blur"|"flow_mode"|"stab_fill"|"rot_x"|"rot_y"|"pos_z"|crate::three_d::DIMENSION))
        ||crate::reframe::active(c){
        return Err(unsupported(format!("donor '{id}' needs temporal, parent, matte, grade or mapped-frame checkout")))
    }
    if !matches!(c.source,Source::Media{..}|Source::Solid{..}|Source::Gradient{..}|Source::Shape{..}){
        return Err(unsupported(format!("donor '{id}' has non-audited source")))
    }
    if let Source::Media{asset}=&c.source{
        if !p.assets.contains_key(asset){return Err(unsupported(format!("donor '{id}' media asset is missing")))}
    }
    chain.push(c);
    if picture_media(p,c){out.push(Donor{clip:c,chain:chain.clone()});}
    for e in &c.effects{
        if e.kind!="vfx_graph"||e.strings.keys().any(|k|k!="graph"&&k!="hide_inputs"&&!k.starts_with("input:")){
            return Err(unsupported(format!("donor '{id}' effect '{}' needs an unaudited host or held input",e.kind)))
        }
        let raw=e.strings.get("graph").ok_or_else(||unsupported("missing donor graph"))?;
        let value=serde_json::from_str(raw).map_err(|e|unsupported(e))?;
        let graph=crate::vfx_graph::parse_graph(&value).map_err(unsupported)?;
        let _=crate::vfx_graph::validate(&graph).map_err(unsupported)?;
        if !graph.nodes.iter().all(|n|matches!(n.kind.as_str(),"input"|"solid"|"gradient"|"shape"|"blend"|
            "alpha_composite"|"mask_apply"|"affine"|"transform"|"bloom")){
            return Err(unsupported(format!("donor '{id}' contains temporal or external graph instructions")))
        }
        for child in crate::layerfx::named_inputs(e){collect(p,child,chain,out,remaining)?;}
    }
    chain.pop();Ok(())
}
fn targets<'a>(p:&'a Project,c:&'a Clip,e:&'a Emitter,independent:bool)->Result<Vec<Target<'a>>,String>{
    let mut out=Vec::new();let mut seen=HashSet::new();
    for id in follow_ids(e){
        if !seen.insert(id){continue}
        if p.find_clip(id).is_none(){return Err(unsupported(format!("history donor '{id}' absent from owning scope")))}
        if !layer_windowed(p,id){continue}
        if independent||!normal(c)||e.shutter_deg!=0.||!p.links.is_empty()||!p.expr_scripts.is_empty()||!p.camera.is_empty()||p.comp3d.is_some(){
            return Err(unsupported("noncanonical emitter clock/internal shutter, temporal checkout/nested scope or rate/auxiliary scope, live or 3D project scope"))
        }
        let mut donors=Vec::new();
        let mut remaining=4096usize;collect(p,id,&mut Vec::new(),&mut donors,&mut remaining)?;
        if donors.is_empty(){return Err(unsupported(format!("unable to prove media dependencies of '{id}'")))}
        out.push(Target{id,donors});
    }
    Ok(out)
}

// Clip-alone consumers include legacy optional matte/driver paths. They
// cannot propagate every nested emitter failure, so this first exact tier
// is a directly composited emitter, not an emitter used as auxiliary input.
// Include explicit known refs even outside the requested frame interval:
// a held input or transition may sample past a layer's authored span.
fn auxiliary_ids(p:&Project,wanted:&HashSet<&str>)->HashSet<String>{
    let mut ids=HashSet::new();
    let mut scopes=vec![p.tracks.as_slice()];
    while let Some(tracks)=scopes.pop(){
        for c in tracks.iter().flat_map(|tr|tr.clips.iter()){
            ids.extend(crate::model::clip_refs(c).into_iter().filter_map(|(_,id)|wanted.contains(id.as_str()).then_some(id)));
            ids.extend(c.effects.iter().filter_map(|e|{
                let k=match e.kind.as_str(){"keyer"=>Some("ref_clip"),"lens_flare"=>Some("occluder"),_=>None};
                k.and_then(|k|e.strings.get(k)).filter(|id|wanted.contains(id.as_str())).cloned()
            }));
            if let Source::Precomp{tracks,..}=&c.source{scopes.push(tracks);}
        }
    }
    // The root emitter may also be the implicit outgoing picture of a
    // neighboring transition (no persisted explicit reference ID).
    for c in p.tracks.iter().flat_map(|tr|tr.clips.iter()){
        let Some(t)=&c.transition_in else{continue};
        if t.kind=="morph_cut"{
            if let Some(a)=crate::transitions::morph_prev(p,c).filter(|a|wanted.contains(a.id.as_str())){ids.insert(a.id.clone());}
        }else if crate::pushwipe::KINDS.contains(&t.kind.as_str()){
            if let Some(a)=crate::pushwipe::outgoing_clip(p,c).filter(|a|wanted.contains(a.id.as_str())){ids.insert(a.id.clone());}
        }
    }
    ids
}

/// Add precisely the bounded history interval of active emitters to this
/// owning sequence's dependency spans. Existing media/window admission then
/// counts these frames before launching external decoders.
pub(super) fn extend(p:&Project,spans:&mut HashMap<String,Span>,independent:bool)->Result<HashSet<String>,String>{
    let mut history=HashSet::new();
    let mut additional=Vec::new();
    let wanted=p.tracks.iter().flat_map(|tr|tr.clips.iter()).filter_map(|c|{
        if let Source::Emitter(e)=&c.source{follow_ids(e).next().map(|_|c.id.as_str())}else{None}
    }).collect::<HashSet<_>>();
    if wanted.is_empty(){return Ok(history)}
    let aux=auxiliary_ids(p,&wanted);
    for c in p.tracks.iter().flat_map(|tr|tr.clips.iter()){
        let Source::Emitter(e)=&c.source else{continue};
        let span=spans.get(&c.id).copied();
        if span.is_none()&&!aux.contains(&c.id){continue}
        let targets=targets(p,c,e,independent)?;
        if targets.is_empty(){continue}
        if aux.contains(&c.id){return Err(unsupported(format!("emitter '{}' is an auxiliary input; render directly or pre-render",c.id)))}
        let Some((lo,hi))=span.and_then(|s|visibility(c,s)) else{continue};
        let (a,z)=(clip_local_time(c,lo),clip_local_time(c,hi));
        let (first,last)=bins(e,a,z)?;
        let span=((c.start+a).min(bin_time(c.start,first)),(c.start+z).max(bin_time(c.start,last)));
        for t in targets{
            for d in t.donors{
                let relevant=d.chain.iter().try_fold(span,|s,c|visibility(c,s));
                if let Some(s)=relevant{
                    history.insert(d.clip.id.clone());additional.push((d.clip.id.clone(),s));
                }
            }
        }
    }
    for (id,(lo,hi)) in additional{
        spans.entry(id).and_modify(|s|{s.0=s.0.min(lo);s.1=s.1.max(hi);}).or_insert((lo,hi));
    }
    Ok(history)
}

/// Include the actual source/clock/settings in the strict donor decode
/// signature. No ordinary proxy/direct/deep-seek window can alias this
/// contract merely because its numeric indexes overlap.
pub(super) fn marker(p:&Project,c:&Clip)->Result<String,String>{
    let asset=match &c.source{Source::Media{asset}=>p.assets.get(asset),_=>None};
    let data=serde_json::to_vec(&(c,asset,p.width,p.height,p.fps.to_bits(),&p.color_pipeline,
        p.hdr_tonemap,p.color_tag_sanity,p.frame_blend_conform,p.linear_blend,p.render_quality,&p.base_dir))
        .map_err(|e|unsupported(e))?;
    Ok(format!("|particle-history-exact:{}",crate::deps::sha256_hex(&data)))
}

struct Checked<'a>{id:&'a str,donors:Vec<(Donor<'a>,String)>}
pub(super) struct Request<'a>{p:&'a Project,cache:&'a Cache,targets:Vec<Checked<'a>>}
impl<'a> Request<'a>{
    pub(super) fn new(p:&'a Project,c:&'a Clip,e:&'a Emitter,cache:&'a Cache)->Result<Self,String>{
        let targets=targets(p,c,e,cache.independent_rate_scope||super::independent_rate_active()||cache.temporal_scope
            ||super::MATTE_DEPTH.with(|d|d.get()!=0))?;
        let targets=targets.into_iter().map(|t|{
            let donors=t.donors.into_iter().map(|d|{let key=marker(p,d.clip)?;Ok((d,key))}).collect::<Result<_,String>>()?;
            Ok(Checked{id:t.id,donors})
        }).collect::<Result<_,String>>()?;
        Ok(Self{p,cache,targets})
    }
    /// True if this exact sample requires the strict media history route.
    /// Off-span donor samples are intentionally transparent, but an in-span
    /// missing window is an error, never a boundary-frame/center fallback.
    pub(super) fn check(&self,id:&str,t:f64)->Result<bool,String>{
        let Some(target)=self.targets.iter().find(|r|r.id==id) else{return Ok(false)};
        for (d,key) in &target.donors{
            if !d.chain.iter().all(|c|active(c,t)){continue}
            let c=d.clip;
            let Source::Media{asset}=&c.source else{unreachable!()};
            let a=self.p.assets.get(asset).ok_or_else(||unsupported(format!("asset '{asset}' missing")))?;
            let path=self.p.resolve(&a.path);
            let (sig,fr,origin)=self.cache.frames.get(&c.id).ok_or_else(||format!("particle history donor '{}' missing prepared window",c.id))?;
            if self.cache.size!=(self.p.width,self.p.height,self.p.fps)||!sig.ends_with(key)||!origin.matches_history(&path){
                return Err(format!("particle history donor '{}' not prepared on its exact original grid",c.id))
            }
            origin.verify(&c.id)?;
            let (lo,hi,_)=if fr.still{(0,0,1)}else{super::temporal_media::request(c,clip_local_time(c,t),self.p.fps)?};
            if !fr.covers(lo,hi){
                return Err(format!("particle history donor '{}' missing exact source frames {lo}..={hi}; prepare history or reduce history/range",c.id))
            }
        }
        Ok(true)
    }
}

#[cfg(test)]
mod tests{
    use super::*;
    use crate::commands::{dispatch,Session};
    use serde_json::json;
    use std::sync::Arc;
    fn make(path:&str,named:bool)->(Session,String,String){
        let mut s=Session::new();
        dispatch(&mut s,"project_set",&json!({"width":64,"height":36,"fps":24})).unwrap();
        let asset="history-asset".to_owned();
        s.project.assets.insert(asset.clone(),crate::model::Asset{
            origin:None,hash:None,kind:None,id:asset.clone(),path:path.to_owned(),
            width:64,height:36,duration:2.,fps:24.,bin:None,
        });
        let tr=dispatch(&mut s,"add_track",&json!({})).unwrap()["track_id"].clone();
        let donor=dispatch(&mut s,"add_clip",&json!({"track_id":tr,"source_type":"media","asset_id":asset,
            "start":if named{0.25}else{0.},"duration":1.5})).unwrap()["clip_id"].as_str().unwrap().to_owned();
        let root=if named{
            let tr=dispatch(&mut s,"add_track",&json!({})).unwrap()["track_id"].clone();
            let root=dispatch(&mut s,"add_clip",&json!({"track_id":tr,"source_type":"solid",
                "color":[0.7,0.2,0.1],"start":0.1,"duration":1.5})).unwrap()["clip_id"].as_str().unwrap().to_owned();
            dispatch(&mut s,"add_vfx_graph",&json!({"clip_id":root,"fade":0,"mix":1,
                "graph":{"nodes":[{"id":"m","type":"input"},{"id":"out","type":"mask_apply","inputs":{"source":"__frame__","mask":"m"},"params":{"channel":"alpha"}}],"output":"out"},
                "clip_inputs":{"m":donor}})).unwrap();
            root
        }else{donor.clone()};
        let tr=dispatch(&mut s,"add_track",&json!({})).unwrap()["track_id"].clone();
        let emitter=dispatch(&mut s,"add_emitter",&json!({"track_id":tr,"start":0,"duration":2,
            "config":{"shape":"layer","emit_clip":root,"emit_follow":true,"life":0.8,"rate":30}})).unwrap()["clip_id"].as_str().unwrap().to_owned();
        (s,donor,emitter)
    }
    #[test]
    fn owning_sequence_plan_includes_actual_history_bin_extents_and_named_visibility(){
        let (s,donor,_)=make("history-test.mkv",false);
        let plan=super::super::nested_inputs::Plan::build(&s.project,0.5,0.5,false,false).unwrap();
        assert!(plan.history_media.contains(&donor));let span=plan.times[&donor];
        assert!((span.0-0.05).abs()<1e-9&&(span.1-0.55).abs()<1e-9,"{span:?}");
        let (s,donor,_)=make("history-test.mkv",true);
        let plan=super::super::nested_inputs::Plan::build(&s.project,0.5,0.5,false,false).unwrap();
        let span=plan.times[&donor];
        assert!(plan.history_media.contains(&donor));assert!((span.0-0.25).abs()<1e-9&&(span.1-0.55).abs()<1e-9,"{span:?}");
        // Unsupported retimed donors must not quietly simulate the wrong
        // history; unrelated pure procedural histories remain unaffected.
        let (mut s,donor,_)=make("history-test.mkv",false);
        s.project.find_clip_mut(&donor).unwrap().speed=2.;
        let error=super::super::nested_inputs::Plan::build(&s.project,0.5,0.5,false,false).err().unwrap();
        assert!(error.contains("particle history media coverage unsupported"),"{error}");
        // The legacy internal particle shutter integrates sub-times outside
        // center-frame bins. Do not claim exact historical media for those
        // sub-times until they have their own coverage and collider clocks.
        let (mut s,_,emitter)=make("history-test.mkv",false);
        let Source::Emitter(e)=&mut s.project.find_clip_mut(&emitter).unwrap().source else{unreachable!()};
        e.shutter_deg=180.;
        let error=super::super::nested_inputs::Plan::build(&s.project,0.5,0.5,false,false).err().unwrap();
        assert!(error.contains("internal shutter"),"{error}");
    }

    #[test]
    fn same_rate_nested_media_history_refuses_before_decode_but_procedural_remains_valid(){
        let (mut s,donor,emitter)=make("history-test.mkv",false);
        let g=dispatch(&mut s,"group_clips",&json!({"clip_ids":[donor,emitter]})).unwrap()["clip_id"].clone();
        dispatch(&mut s,"set_property",&json!({"clip_id":g,"property":"opacity","value":0.})).unwrap();
        // Same project FPS and even zero-opacity wrapper must never
        // turn an unproved child history into a successful transparent frame.
        let error=super::super::nested_inputs::Plan::build(&s.project,0.5,0.5,false,false).err().unwrap();
        assert!(error.contains("nested scope"),"{error}");

        // Sparse temporal checkout doesn't implicitly expand ordinary
        // histories. If the same-rate child is actually sampled there,
        // propagate its Result instead of an erasable NaN image.
        let mut cache=Cache::new();cache.temporal_scope=true;
        let grouped=s.project.tracks.iter().flat_map(|tr|tr.clips.iter())
            .find(|c|matches!(c.source,Source::Precomp{..})).unwrap();
        let error=super::super::source_frame_h_checked(&s.project,grouped,0.5,&cache).err().unwrap();
        assert!(error.contains("temporal checkout"),"{error}");

        let (mut s,donor,emitter)=make("history-test.mkv",false);
        s.project.find_clip_mut(&donor).unwrap().source=Source::Solid{color:[0.1,0.2,0.3]};
        dispatch(&mut s,"group_clips",&json!({"clip_ids":[donor,emitter]})).unwrap();
        let plan=super::super::nested_inputs::Plan::build(&s.project,0.5,0.5,false,false).unwrap();
        assert!(plan.history_media.is_empty());
    }

    #[test]
    fn strict_history_emitter_cannot_be_an_auxiliary_or_held_matte(){
        for procedural in [false,true]{
            let (mut s,donor,emitter)=make("history-test.mkv",false);
            // The held/matte consumer can be active even when its authored
            // emitter has no ordinary overlap with the requested time.
            s.project.find_clip_mut(&emitter).unwrap().start=4.;
            if procedural{s.project.find_clip_mut(&donor).unwrap().source=Source::Solid{color:[0.1,0.2,0.3]};}
            let tr=dispatch(&mut s,"add_track",&json!({})).unwrap()["track_id"].clone();
            let layer=dispatch(&mut s,"add_clip",&json!({"track_id":tr,"source_type":"solid","start":0.,"duration":2.})).unwrap()["clip_id"].clone();
            dispatch(&mut s,"set_track_matte",&json!({"clip_id":layer,"matte_clip_id":emitter,"mode":"alpha"})).unwrap();
            let plan=super::super::nested_inputs::Plan::build(&s.project,0.5,0.5,false,false);
            if procedural{assert!(plan.unwrap().history_media.is_empty())}
            else{let error=plan.err().unwrap();assert!(error.contains("auxiliary input"),"{error}");}
        }
    }

    #[test]
    fn actual_checked_range_refuses_edge_clamp_and_small_budget_before_decoder(){
        let dir=std::env::temp_dir().join(format!("kimo-history-window-{}",std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        // Nonregular inputs must be refused before launching the decoder.
        let (directory,_,_)=make(dir.to_str().unwrap(),false);
        let mut bounded=Cache::new();bounded.decode_budget=Some(1<<20);
        let error=super::super::prepare_at(&directory.project,&mut bounded,Some(0.5)).unwrap_err();
        assert!(error.contains("regular local file"),"{error}");
        assert_eq!(bounded.decode_window_miss_count(),0);

        let path=dir.join("not-decoded.mkv");
        // No need to decode this file: the narrow configured budget must
        // refuse the required span before launching even one FFmpeg.
        std::fs::write(&path,b"budget-only sentinel").unwrap();
        let (s,donor,emitter)=make(path.to_str().unwrap(),false);
        let mut constrained=Cache::new();
        constrained.decode_budget=Some(64*36*4*2);
        let error=super::super::prepare_at(&s.project,&mut constrained,Some(0.5)).unwrap_err();
        assert!(error.contains("cache budget"),"{error}");
        assert_eq!(constrained.decode_window_miss_count(),0);

        let d=s.project.find_clip(&donor).unwrap();
        let c=s.project.find_clip(&emitter).unwrap();
        let Source::Emitter(e)=&c.source else{unreachable!()};
        let mut cache=Cache::new();cache.size=(64,36,24.);
        let key=marker(&s.project,d).unwrap();
        let fake=|first:usize,n:usize|super::super::Frames{still:false,working_linear:false,quantized:Default::default(),
            linear_buf:None,fs:64*36*4,buf:vec![0;64*36*4*n],first};
        let stat=std::fs::metadata(&path).unwrap();
        let origin=super::super::temporal_media::Origin::from_metadata(path.to_str().unwrap(),true,&stat);
        assert!(origin.matches_history(path.to_str().unwrap()));
        origin.verify(&donor).unwrap();
        cache.frames.insert(donor.clone(),(key.clone(),Arc::new(fake(12,2)),origin.clone()));
        let r=Request::new(&s.project,c,e,&cache).unwrap();
        let error=r.check(&donor,0.05).unwrap_err();
        assert!(error.contains("missing exact source frames"),"{error}");
        // A nominally covered but unproven ordinary/seek buffer is also
        // insufficient; only the dedicated original canonical signature.
        cache.frames.insert(donor.clone(),("ordinary".into(),Arc::new(fake(0,16)),origin.clone()));
        let r=Request::new(&s.project,c,e,&cache).unwrap();
        assert!(r.check(&donor,0.05).unwrap_err().contains("exact original grid"));
        cache.frames.insert(donor.clone(),(key,Arc::new(fake(0,16)),origin));
        let r=Request::new(&s.project,c,e,&cache).unwrap();
        assert!(r.check(&donor,0.05).unwrap());
        assert!(r.check(&donor,0.55).unwrap());
        // A parent job's before-decode stamp must survive through install;
        // a replacement after the check must be rejected by the same stamp.
        std::fs::write(&path,b"changed-length source before cache publication").unwrap();
        assert!(r.check(&donor,0.05).unwrap_err().contains("source changed since preparation"));
        std::fs::remove_dir_all(dir).unwrap();
    }
}
