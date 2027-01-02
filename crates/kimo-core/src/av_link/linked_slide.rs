//! Three-shot slide: move the intact middle shot and its native soundtrack,
//! absorbing the displacement in adjacent shot handles. No new timeline clock.
use super::*;
use crate::ext::aaf_tools::verified_external_edit as aaf;
const MAX_DELTA:i64=1500;
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Request{left_group_id:String,middle_group_id:String,right_group_id:String,delta_frames:i64}
fn request(a:&Value,apply:bool)->Result<Request,String>{
    let mut v=a.clone();
    if apply{v.as_object_mut().ok_or("slide request must be an object")?.remove("expected_plan_sha256");}
    let r:Request=serde_json::from_value(v).map_err(|e|format!("invalid reviewed linked slide: {e}"))?;
    if r.left_group_id==r.middle_group_id||r.left_group_id==r.right_group_id||r.middle_group_id==r.right_group_id||r.delta_frames==0||r.delta_frames.unsigned_abs()>MAX_DELTA as u64{return Err("slide needs three distinct linked groups and a nonzero signed frame delta within 60 seconds".into())}
    Ok(r)
}
fn paired(l:&Group,r:&Group)->Result<(),String>{
    if !same_tracks(l,r)||l.members.iter().any(|m|r.members.iter().find(|v|v.track_id==m.track_id).is_none_or(|v|v.start!=m.end)){
        return Err("linked slide requires consecutive butt-joined corresponding picture and sound rails".into())
    }Ok(())
}
fn extent(m:&Member,k:Clock,n:i64)->Result<(),String>{
    let unit=if m.picture{k.frame}else{k.sample};
    m.projected(k)?;
    if [m.start,m.end,m.source_in].into_iter().any(|v|v%unit!=0){return Err("reviewed slide member is not on its physical native lattice".into())}
    let first=m.source_in/unit;
    let count=(m.end-m.start)/unit;
    if first<0||count<=0||first.checked_add(count).is_none_or(|end|end>n){return Err(format!("reviewed AAF slide has insufficient physical source handles on '{}'",m.clip_id))}
    Ok(())
}
fn run(s:&mut Session,a:&Value,apply:bool)->Result<Value,String>{
    let r=request(a,apply)?;let p=&s.project;
    validate(p)?;crate::sequence::validate_snapshot(p)?;aaf::validate_project(p)?;
    crate::render::original_vfr::validate_project(p)?;
    let k=Clock::from_fps(p.fps)?;
    if (k.num,k.den,k.hz)!=(25,1,48000)||!aaf::has_project(p){return Err("first reviewed linked slide profile requires native reviewed CFR25 AAF picture and 48 kHz PCM".into())}
    let h=crate::sequence::plan_state::digest(p,&r,b"kimo-verified-aaf-linked-slide-v1")?;
    if apply && str_arg(a,"expected_plan_sha256")?!=h{return Err("stale reviewed linked slide plan; preview again".into())}
    let groups=&p.editorial.av_links;
    let l=groups.get(&r.left_group_id).ok_or("unknown left linked group")?;
    let m=groups.get(&r.middle_group_id).ok_or("unknown middle linked group")?;
    let q=groups.get(&r.right_group_id).ok_or("unknown right linked group")?;
    paired(l,m)?;paired(m,q)?;
    let all=l.members.iter().chain(&m.members).chain(&q.members);
    let affected=all.clone().map(|v|v.clip_id.as_str()).collect::<HashSet<_>>();
    if p.editorial.reviewed_picture_dissolves.values().any(|d|affected.contains(d.left_clip_id.as_str())||affected.contains(d.right_clip_id.as_str())){return Err("clear affected reviewed picture dissolve before linked slide".into())}
    if !p.track_mix.is_empty()||p.surround_mix.is_some()||p.master_speech_level!=0.||p.master_speech_level_scope_end!=0.||p.tracks.iter().any(|t|t.solo)||managed_recorder_crossfade_has(p){
        return Err("reviewed linked slide first profile requires unprocessed native sound without active recorder crossfades or solo scope".into())
    }
    let hidden=crate::render::hidden_ids(p);
    let by=index(p)?;
    let mut candidate=p.clone();
    range_extract::audit_member_scope(p,all.clone(),&mut candidate)?;
    let mut counts=BTreeMap::<(String,bool),i64>::new();
    let mut parent=None;
    for v in all.clone(){
        crate::guard::check();lock_and_check(p,&by,v,k)?;
        let(t,c)=by[v.clip_id.as_str()];source_patch::static_appearance(p,c)?;
        let mut audio=crate::model::Audio::default();audio.mute=v.picture;
        if t.muted||hidden.contains(c.id.as_str())||serde_json::to_value(&c.audio).map_err(|e|e.to_string())?!=serde_json::to_value(&audio).map_err(|e|e.to_string())?{
            return Err("reviewed linked slide requires visible native picture and neutral native microphone controls".into())
        }
        let key=(v.asset_id.clone(),v.picture);
        let n=if let Some(n)=counts.get(&key){*n}else{
            let (id,n)=aaf::slide_source_extent(p,&v.asset_id,v.picture)?;
            if parent.as_ref().is_some_and(|old|old!=&id){return Err("all three groups must use one reviewed original AAF graph".into())}
            if parent.is_none(){aaf::slide_verify_parent(p,&id)?;parent=Some(id);}
            counts.insert(key,n);n
        };extent(v,k,n)?;
    }
    let d=k.delta(r.delta_frames)?;
    let mut left=l.clone();let mut mid=m.clone();let mut right=q.clone();
    for v in &mut left.members{v.change("trim_tail",d,k)?}
    for v in &mut mid.members{v.change("move",d,k)?}
    for v in &mut right.members{v.change("trim_head",d,k)?}
    paired(&left,&mid)?;paired(&mid,&right)?;
    for (old,new) in l.members.iter().zip(&left.members){
        if new.start!=old.start||new.source_in!=old.source_in{return Err("left slide anchor invariant failed".into())}
    }
    for (old,new) in m.members.iter().zip(&mid.members){
        if new.source_in!=old.source_in||new.end-new.start!=old.end-old.start{return Err("middle slide source window invariant failed".into())}
    }
    for (old,new) in q.members.iter().zip(&right.members){
        if new.end!=old.end||new.source_in-old.source_in!=d{return Err("right slide anchor/source lattice invariant failed".into())}
    }
    for v in left.members.iter().chain(&mid.members).chain(&right.members){
        crate::guard::check();extent(v,k,counts[&(v.asset_id.clone(),v.picture)])?;
        lock_and_check(p,&by,v,k)?;
        let(t,_)=by[v.clip_id.as_str()];
        let occ=occupancy::Occupied::member(v,k)?;
        // Check both original and new scope against every other track member.
        let old=all.clone().find(|o|o.clip_id==v.clip_id).ok_or("missing original slide member")?;
        let before=occupancy::Occupied::member(old,k)?;
        for other in &t.clips{
            if affected.contains(other.id.as_str()){continue}
            let used=occupancy::Occupied::clip(p,other,sound_member(p,&other.id),true)?;
            if occ.picture_overlap(used)||occ.sound_overlap(used)||before.picture_overlap(used)||before.sound_overlap(used){return Err(format!("reviewed slide on '{}' overlaps outside scope",t.id))}
        }
        let c=candidate.find_clip_mut(&v.clip_id).ok_or("missing candidate slide clip")?;
        (c.start,c.duration,c.in_point)=v.projected(k)?;
    }
    candidate.editorial.av_links.insert(r.left_group_id.clone(),left.clone());
    candidate.editorial.av_links.insert(r.middle_group_id.clone(),mid.clone());
    candidate.editorial.av_links.insert(r.right_group_id.clone(),right.clone());
    validate(&candidate)?;crate::sequence::validate_snapshot(&candidate)?;aaf::validate_project(&candidate)?;
    crate::render::original_vfr::validate_project(&candidate)?;
    crate::guard::check_project(&candidate,crate::guard::limits())?;
    // Complete final rehash of original graph and every native physical input.
    let parent=parent.ok_or("missing reviewed AAF slide original")?;
    aaf::slide_verify_live(p,&parent)?;
    for (id,_) in counts.keys(){crate::guard::check();aaf::slide_verify_live(p,id)?;}
    let out=json!({"admissible":true,"applied":apply,"plan_sha256":h,"source_parent_asset_id":parent,
        "delta_frames":r.delta_frames,"ticks_per_second":k.hz,"old_groups":[l,m,q],"new_groups":[left,mid,right]});
    if apply{s.project=candidate;s.cache=crate::render::Cache::new();s.fcache.clear();s.audio_decode_cache.clear();}
    Ok(out)
}
pub(super) fn commands()->Vec<Command>{
    let fields=||vec![("left_group_id",s("preceding linked AAF shot")),("middle_group_id",s("intact middle linked AAF shot")),("right_group_id",s("following linked AAF shot")),("delta_frames",json!({"type":"integer","minimum":-MAX_DELTA,"maximum":MAX_DELTA,"description":"signed picture-frame translation; preserves middle picture and sound source windows"}))];
    let mut write=fields();write.push(("expected_plan_sha256",s("digest returned by exact reviewed slide plan")));
    let base=["left_group_id","middle_group_id","right_group_id","delta_frames"];let mut req=base.to_vec();req.push("expected_plan_sha256");
    vec![
        Command{name:"plan_verified_aaf_linked_slide",description:"Preview an exact three-shot linked slide on reviewed native AAF CFR25 picture and PCM. Middle source windows, split-cut offsets and outer bounds remain unchanged.",mutates:false,schema:obj(fields(),&base),run:|s,a|run(s,a,false)},
        Command{name:"apply_verified_aaf_linked_slide",description:"Apply the reviewed exact AAF three-shot slide in one undo step. Rechecks actual original and native source handles, locks, complete rails and stale plan.",mutates:true,schema:obj(write,&req),run:|s,a|run(s,a,true)}
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    fn member(id:&str,picture:bool,start:i64,end:i64,source_in:i64)->Member{
        Member{clip_id:id.into(),track_id:if picture{"picture".into()}else{"sound".into()},asset_id:id.into(),picture,start,end,source_in}
    }
    fn group(members:Vec<Member>)->Group{Group{rate_num:25,rate_den:1,ticks_per_second:48000,members}}
    #[test]
    fn slide_preserves_middle_native_source_and_two_distinct_sample_offsets(){
        let k=Clock::from_fps(25.).unwrap();
        let mut l=group(vec![member("lp",true,6*1920,10*1920,2*1920),member("ls",false,6*1920,10*1920+113,3857)]);
        let mut m=group(vec![member("mp",true,10*1920,14*1920,5*1920),member("ms",false,10*1920+113,14*1920-71,7886)]);
        let mut r=group(vec![member("rp",true,14*1920,16*1920,10*1920),member("rs",false,14*1920-71,16*1920,15296)]);
        paired(&l,&m).unwrap();paired(&m,&r).unwrap();
        let original_middle=m.clone();
        let d=k.delta(1).unwrap();
        for v in &mut l.members{v.change("trim_tail",d,k).unwrap()}
        for v in &mut m.members{v.change("move",d,k).unwrap()}
        for v in &mut r.members{v.change("trim_head",d,k).unwrap()}
        paired(&l,&m).unwrap();paired(&m,&r).unwrap();
        assert_eq!(l.members[1].end-l.picture().end,113);
        assert_eq!(m.members[1].end-m.picture().end,-71);
        assert_eq!(m.members[1].end-m.members[1].start,original_middle.members[1].end-original_middle.members[1].start);
        assert_eq!(m.members[1].source_in,7886);
        assert_eq!(r.members[1].source_in,17216);
        for v in l.members.iter().chain(&m.members).chain(&r.members){extent(v,k,if v.picture{12}else{23040}).unwrap()}
        let exhausted=member("lp",true,6*1920,12*1920,7*1920);
        assert!(extent(&exhausted,k,12).unwrap_err().contains("physical source handles"));
    }
}
