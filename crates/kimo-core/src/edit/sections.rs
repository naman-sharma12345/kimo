//! Whole-program scene/section permutations. Input coordinates are integer
//! frames in the *unmodified* timeline. All track clocks share the same map.
use super::*;
use crate::commands::Session;
use std::{collections::HashMap, sync::Arc};

#[derive(Clone, Copy, Debug)]
struct Section { start:u64,end:u64,dest:u64 }
#[derive(Clone, Copy, Debug)]
struct Span { start:f64,end:f64,delta:f64 }

fn spans(sections:&[Section], fps:f64, a:f64, b:f64)->Vec<Span>{
    // Sections stored in source order. Binary search skips all earlier scenes.
    let i=sections.partition_point(|s|(s.end as f64/fps)<=a+EPS);
    sections[i..].iter().take_while(|s|(s.start as f64/fps)<b-EPS).map(|s|Span{
        start:a.max(s.start as f64/fps), end:b.min(s.end as f64/fps),
        delta: (s.dest as f64-s.start as f64)/fps,
    }).filter(|s|s.end>s.start+EPS).collect()
}
fn flag(a:&Value,k:&str)->Result<bool,String>{
    a.get(k).map_or(Ok(false),|v|v.as_bool().ok_or_else(||format!("{k} must be boolean")))
}
fn animated(v:&Value)->bool{
    match v {
        Value::Object(m)=>m.get("expr").and_then(Value::as_array).is_some_and(|e|!e.is_empty()) || m.values().any(animated),
        Value::Array(a)=>a.iter().any(animated), _=>false,
    }
}
fn split_supported(p:&Project,c:&Clip)->bool{
    // Head/tail slicing can preserve normal media clocks, keyframe clocks,
    // local fades and time-remap. Don't guess for procedural simulations,
    // generated text animation, external graphs, temporal filters or precomps.
    matches!(c.source,Source::Media{..}|Source::Solid{..}|Source::Gradient{..}|Source::Shape{..}|Source::Adjustment)
        && c.effects.is_empty() && c.grade_graph.is_none() && c.mask.is_none()
        && c.audio.effects.is_empty() && c.audio.lead==0. && c.audio.tail==0.
        && !c.audio.reverse && !c.audio.compress && c.audio.speech_level==0.
        && c.audio.highpass==0. && c.audio.lowpass==0. && c.audio.denoise==0.
        && c.audio.echo==0. && c.audio.pitch==0.
        && c.echo.is_none() && c.motion_blur==0. && c.posterize_fps==0.
        && c.text_fx.is_none() && c.transition_in.is_none()
        && c.motion_path.is_none() && c.parent.is_none()
        && !p.occluders.contains_key(&c.id)
        && !animated(&serde_json::to_value(c).unwrap_or(Value::Null))
        && !p.editorial.cue_words.contains_key(&c.id)
        && !p.editorial.captions.values().any(|g|g.clips.contains(&c.id))
}

pub(super) fn reorder(ss:&mut Session,a:&Value)->Result<Value,String>{
    let dry=flag(a,"dry_run")?;
    let revision=crate::ext::batch::revision(ss);
    if let Some(v)=a.get("expect_revision"){
        if v.as_str()!=Some(&revision){return Err("stale timeline revision; preview again".into())}
    }
    let p=&ss.project;
    let fps=p.fps; let duration=p.duration();
    if !fps.is_finite()||fps<=0.||!duration.is_finite()||duration<=0.{return Err("need a finite nonempty timeline".into())}
    let last=(duration*fps-EPS).ceil() as u64;
    let mut src=Vec::new(); let mut cursor=0u64;
    let ranges=a["ranges"].as_array().filter(|r|!r.is_empty()&&r.len()<=4096).ok_or("ranges must contain 1..4096 [start,end_exclusive] pairs")?;
    let mut ordered=Vec::new();
    let mut identity=true;
    for r in ranges{
        let pair=r.as_array().filter(|r|r.len()==2).ok_or("each range must be [start,end_exclusive]")?;
        let st=pair[0].as_u64().ok_or("section starts must be integer frames")?;
        let en=pair[1].as_u64().filter(|en|*en>st&&*en<=last).ok_or("section end must be > start and within the timeline")?;
        if cursor!=st{identity=false}
        let s=Section{start:st,end:en,dest:cursor};
        cursor=cursor.checked_add(en-st).ok_or("section length overflow")?;
        ordered.push(json!({"source":[st,en],"output":[s.dest,cursor]}));
        src.push(s);
    }
    src.sort_unstable_by_key(|s|s.start);
    let mut expected=0;
    for s in &src {if s.start!=expected{return Err("ranges must partition the original timeline exactly (no gaps or overlaps)".into())} expected=s.end;}
    if expected!=last||cursor!=last{return Err(format!("ranges must cover all {last} timeline frames exactly once"))}
    if identity{
        return Ok(json!({"sections":ordered,"duration_frames":last,"revision":revision,"dry_run":dry,"no_history":true,"moved_clips":0,"new_clip_pieces":0,"split_markers":0}));
    }

    // Coalesce adjacent sections that keep their original adjacency.
    // A continuous clip crossing such a boundary doesn't need a split.
    let mut sections:Vec<Section>=Vec::new();
    for s in src {
        if let Some(prev)=sections.last_mut().filter(|q|q.end==s.start&&q.dest+q.end-q.start==s.dest){
            prev.end=s.end;
        }else{sections.push(s)}
    }
    if !p.expr_scripts.is_empty()||p.camera.values().any(|q|!q.keys.is_empty()||!q.expr.is_empty())
        || p.lights.values().any(|l|!l.keys.is_empty()) {
        return Err("reordering live expression scripts or globally animated camera/light clocks is unsupported; bake into scene clips first".into())
    }
    if !p.editorial.multicams.is_empty() || !p.editorial.transcripts.is_empty() {
        return Err("reordering unresolved multicam switches or transcript takes is unsupported; commit angles / render dialogue ranges first".into())
    }

    let mut map:HashMap<String,Vec<Span>>=HashMap::new();
    let mut moved=0usize;let mut new_pieces=0usize;
    for tr in &p.tracks{
        for c in &tr.clips{
            crate::guard::check();
            if !c.start.is_finite()||!c.duration.is_finite()||c.start<0.||c.duration<=EPS{return Err(format!("invalid clock on {}",c.id))}
            let pieces=spans(&sections,fps,c.start,c.start+c.duration);
            if pieces.is_empty(){return Err(format!("no section for {}",c.id))}
            if pieces.len()>1{
                crate::render::original_vfr::refuse_relative_edit(p,c)?;
                if !split_supported(p,c){return Err(format!("clip {} crosses a section boundary with unsupported source, effects or bindings; split/precompose it first",c.id))}
                new_pieces+=pieces.len()-1;
                if new_pieces>100_000{return Err("section reorder exceeds 100000 additional clip pieces".into())}
            }
            let changes=pieces.len()>1||pieces[0].delta!=0.;
            if changes{
                if tr.locked{return Err(format!("track {} is locked; scene reorder would affect it",tr.id))}
                moved+=1;
                if (c.audio.lead!=0.||c.audio.tail!=0.) && spans(&sections,fps,(c.start-c.audio.lead.max(0.)).max(0.),c.start+c.duration+c.audio.tail.max(0.)).len()!=1 {
                    return Err(format!("split audio edit on {} crosses a changed section boundary",c.id))
                }
            }
            if map.insert(c.id.clone(),pieces).is_some(){return Err(format!("duplicate clip id {}",c.id))}
        }
    }
    // Whole live-linked layers can move together. Refuse exact known refs
    // across reordered sections or across a split target; do not invent a new
    // driver/matte/effect binding. Unknown clip-id values are treated likewise.
    let shift=|id:&str|map.get(id).filter(|s|s.len()==1).map(|s|s[0].delta);
    let pair=|a:&str,b:&str| -> Result<(),String>{
        if shift(a).zip(shift(b)).is_none_or(|(x,y)|x!=y){
            return Err(format!("dependency {a} -> {b} would cross reordered sections or a split clip"))
        } Ok(())
    };
    for tr in &p.tracks{
        let mut chronological:Vec<_>=tr.clips.iter().collect();
        chronological.sort_by(|a,b|a.start.total_cmp(&b.start));
        for (i,c) in chronological.iter().enumerate(){
            let mut refs=crate::model::clip_refs(c);
            if let Some(parent)=&c.parent{refs.push(("parent".into(),parent.clone()))}
            for e in &c.effects{
                for v in e.strings.values().filter(|v|map.contains_key(*v)){refs.push(("effect binding".into(),v.clone()))}
            }
            for (_,r) in refs {pair(&c.id,&r)?}
            if c.transition_in.is_some(){
                if i==0{return Err(format!("{} has a transition without a preceding clip",c.id))}
                // The implicit predecessor under a track transition must stay
                // the same. On overlapping/custom transition tracks require a
                // dedicated scene clip instead of guessing the predecessor.
                let prev=chronological[i-1];
                if (prev.start+prev.duration-c.start).abs()>EPS{return Err(format!("transition at {} is not between butt-joined clips",c.id))}
                pair(&c.id,&prev.id)?;
            }
        }
    }
    for link in &p.links{pair(&link.clip_id,&link.driver_clip_id)?}
    // External occlusion definitions also carry timeline clocks.
    if !p.occluders.is_empty(){return Err("reorder requires resolving timeline occluder sources into shot clips first".into())}

    let mut marker_split=0usize; let mut marker_plan=Vec::<Vec<Span>>::new();
    let end=last as f64/fps;
    for m in &p.markers{
        if !m.time.is_finite()||!m.duration.is_finite()||m.time<0.||m.duration<0.{return Err(format!("invalid marker {}",m.id))}
        if m.duration==0.{
            // End/future markers are absolute project-end notes, not tied to a scene.
            let delta=sections.iter().find(|s|m.time>=s.start as f64/fps&&m.time<s.end as f64/fps).map(|s|(s.dest as f64-s.start as f64)/fps).unwrap_or(0.);
            marker_plan.push(vec![Span{start:m.time,end:m.time,delta}]);
        }else{
            let mut parts=spans(&sections,fps,m.time,m.time+m.duration);
            if m.time+m.duration>end{parts.push(Span{start:m.time.max(end),end:m.time+m.duration,delta:0.})}
            if parts.is_empty(){return Err(format!("invalid range marker {}",m.id))}
            marker_split+=parts.len()-1; marker_plan.push(parts);
        }
    }
    let result=json!({"sections":ordered,"duration_frames":last,"revision":revision,"dry_run":dry,
        "no_history":dry,"moved_clips":moved,"new_clip_pieces":new_pieces,"split_markers":marker_split,"track_count":p.tracks.len()});
    if dry{return Ok(result)}
    // Build into a private snapshot (cheap Arc copies for unchanged clips).
    // There are no writes to the Session, including IDs, before this commits.
    let mut next=p.clone();
    for ti in 0..next.tracks.len(){
        let original=std::mem::take(&mut next.tracks[ti].clips); let mut clips=Vec::new();
        for c in original {
            crate::guard::check();
            let pieces=&map[&c.id];
            if pieces.len()==1{
                if pieces[0].delta==0.{clips.push(c)}else{let mut c=c; Arc::make_mut(&mut c).start+=pieces[0].delta; clips.push(c)}
                continue
            }
            let orig=c.id.clone();let mut suffix=(*c).clone();
            for (i,s) in pieces.iter().enumerate(){
                let mut piece=if i+1<pieces.len(){
                    let id=next.gen_id("clip");
                    let rest=super::slices::cut(&mut suffix,s.end,id);
                    let left=std::mem::replace(&mut suffix,rest);
                    left
                }else{suffix.clone()};
                if i>0 {piece.name=None;next.grade_scopes.copy_binding(&orig,&piece.id);}
                piece.start+=s.delta;
                clips.push(Arc::new(piece));
            }
        }
        // Preserve original layer/list order within overlapping clips.
        next.tracks[ti].clips=clips;
    }
    let old=std::mem::take(&mut next.markers);
    for (m,parts) in old.into_iter().zip(marker_plan){
        for (i,s) in parts.into_iter().enumerate(){
            let mut v=m.clone();
            if i>0{v.id=next.gen_id("marker")}
            v.time=s.start+s.delta;v.duration=s.end-s.start;
            next.markers.push(v);
        }
    }
    // Caption groups retain membership and updated chronological order.
    let start_map:HashMap<_,_>=next.tracks.iter().flat_map(|t|t.clips.iter()).map(|c|(c.id.clone(),c.start)).collect();
    for g in next.editorial.captions.values_mut(){g.clips.sort_by(|a,b|start_map.get(a).copied().unwrap_or(f64::INFINITY).total_cmp(&start_map.get(b).copied().unwrap_or(f64::INFINITY)))}
    ss.project=next;
    Ok(result)
}
