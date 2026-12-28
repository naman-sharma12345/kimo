//! Immutable prepared-generation silhouette memo. No process-global images:
//! a global weak accounting ledger only bounds optional retention across
//! live generations and any frames still held by consumers.
use super::{Cache,Project,Clip,Source,Frame};
use std::{collections::{HashMap,HashSet,VecDeque},io::Write,sync::{Arc,Weak,Mutex,OnceLock,atomic::{AtomicBool,Ordering::Relaxed}}};

type Plane=crate::particles::Plane;
const MAX_ENTRIES:usize=96;
const MAX_SCOPE_CLIPS:usize=4096;
const MAX_ID_BYTES:usize=128;
const META:usize=512; // bounded key string, deque/Arc/weak-ledger metadata
type Key=(String,u64);

#[derive(Default)]
struct Ledger(Vec<(Weak<Vec<f32>>,usize)>);
impl Ledger{
    fn used(&mut self)->usize{
        self.0.retain(|(a,_)|a.strong_count()>0);
        if self.0.is_empty(){self.0=Vec::new();}
        self.0.iter().fold(0usize,|n,(_,b)|n.saturating_add(*b))
    }
    fn charge(&mut self,a:&Arc<Vec<f32>>,cap:usize)->bool{
        let used=self.used();
        if self.0.iter().any(|(w,_)|w.ptr_eq(&Arc::downgrade(a))){return true;}
        let bytes=a.capacity().saturating_mul(4).saturating_add(META);
        if used.saturating_add(bytes)>cap{return false}
        self.0.push((Arc::downgrade(a),bytes));true
    }
}
fn ledger()->&'static Mutex<Ledger>{static L:OnceLock<Mutex<Ledger>>=OnceLock::new();L.get_or_init(Default::default)}
fn cap()->usize{(super::decode_budget::effective_heap()/12).min(128<<20)}
pub(super) fn growth_remaining()->usize{
    cap().saturating_sub(ledger().lock().unwrap_or_else(|e|e.into_inner()).used())
}

pub(super) struct Memo{
    admitted:AtomicBool,
    fingerprint:String,
    // Weak allocation anchors from successful preparation. Upgrading and
    // comparing the actual Arc<Clip> proves the retained identity without
    // keeping old clip metadata alive. Arc::make_mut dissociates Weak
    // pointers when uniquely owned, or copies if another strong Arc exists.
    clips:HashMap<String,Weak<Clip>>,
    entries:Mutex<VecDeque<(Key,Plane)>>,
}
pub(super) fn needs_scope(p:&Project)->bool{
    p.tracks.iter().flat_map(|t|t.clips.iter()).any(|c|match &c.source{
        Source::Emitter(e)=>(e.shape=="layer"&&!e.emit_clip.is_empty())||e.colliders.iter().any(|x|x.kind=="layer"),
        _=>false,
    })
}
fn globals_supported(p:&Project)->bool{
    p.links.is_empty()&&p.expr_scripts.is_empty()&&p.camera.is_empty()&&p.comp3d.is_none()
        &&p.lights.is_empty()&&p.materials.is_empty()&&p.occluders.is_empty()
        &&p.grade_scopes.graphs.is_empty()&&p.grade_scopes.clip_bindings.is_empty()
        &&p.grade_scopes.groups.is_empty()&&p.grade_scopes.timeline.is_empty()
}
// Include every persisted project field and the otherwise skipped base
// directory. Streaming hash avoids a second full project allocation. It
// runs at preparation and at most once per emitter invocation, not per bin.
fn fingerprint(p:&Project)->Option<String>{
    struct Sink(crate::deps::Sha256,usize);
    impl Write for Sink{
        fn write(&mut self,b:&[u8])->std::io::Result<usize>{
            self.1=self.1.saturating_add(b.len());
            if self.1>=65536{crate::guard::check();self.1=0;}
            self.0.update(b);Ok(b.len())
        }
        fn flush(&mut self)->std::io::Result<()>{Ok(())}
    }
    let mut s=Sink(crate::deps::Sha256::new(),0);
    serde_json::to_writer(&mut s,p).ok()?;
    serde_json::to_writer(&mut s,&p.base_dir).ok()?;
    Some(s.0.finish_hex())
}
impl Memo{
    pub(super) fn prepared(p:&Project)->Option<Arc<Self>>{
        if !needs_scope(p)||!globals_supported(p){return None}
        let mut index=HashMap::new();
        for c in p.tracks.iter().flat_map(|t|t.clips.iter()){
            if index.insert(c.id.as_str(),c).is_some(){return None}
        }
        let mut pending=Vec::new();
        for c in index.values(){
            if let Source::Emitter(e)=&c.source{
                if e.shape=="layer"&&!e.emit_clip.is_empty(){pending.push(e.emit_clip.as_str());}
                pending.extend(e.colliders.iter().filter(|x|x.kind=="layer").map(|x|x.clip_id.as_str()));
            }
        }
        let roots=pending.clone();
        let mut clips=HashMap::new();
        while let Some(id)=pending.pop(){
            if id.len()>MAX_ID_BYTES||clips.contains_key(id){continue}
            let Some(&c)=index.get(id) else{continue};
            if clips.len()>=MAX_SCOPE_CLIPS{return None}
            clips.insert(id.to_owned(),Arc::downgrade(c));
            for e in &c.effects{pending.extend(crate::layerfx::named_inputs(e));}
        }
        let m=Self{admitted:AtomicBool::new(false),fingerprint:fingerprint(p)?,clips,entries:Default::default()};
        // Don't reserve optional-growth headroom for projects with no
        // eligible roots (e.g. media-only animated collision surfaces).
        roots.into_iter().any(|id|eligible(p,&m,id,&mut HashSet::new())).then(||Arc::new(m))
    }
    // Only the actual compositor batch planner, after reserving future
    // optional growth and admitting mandatory workers, can permit storage.
    // Unadmitted direct render/PNG/preview paths always compute fresh.
    pub(super) fn admit(&self){self.admitted.store(true,Relaxed);}
    fn admitted(&self)->bool{self.admitted.load(Relaxed)}
    fn matches(&self,p:&Project)->bool{globals_supported(p)&&fingerprint(p).is_some_and(|v|v==self.fingerprint)}
    fn hit(&self,id:&str,t:f64)->Option<Plane>{
        let mut entries=self.entries.lock().unwrap_or_else(|e|e.into_inner());
        let i=entries.iter().position(|(k,_)|k.0==id&&k.1==t.to_bits())?;
        let found=entries.remove(i)?;
        let plane=found.1.clone();entries.push_back(found);Some(plane)
    }
    fn retain(&self,id:&str,t:f64,plane:Plane)->Plane{
        let mut entries=self.entries.lock().unwrap_or_else(|e|e.into_inner());
        if let Some(found)=entries.iter().find(|(k,_)|k.0==id&&k.1==t.to_bits()){
            return found.1.clone()
        }
        let mut limit=ledger().lock().unwrap_or_else(|e|e.into_inner());
        while entries.len()>=MAX_ENTRIES{entries.pop_front();}
        while !limit.charge(&plane.2,cap()){
            if entries.pop_front().is_none(){return plane;}
        }
        entries.push_back(((id.to_owned(),t.to_bits()),plane.clone()));plane
    }
}

// Cross-frame reuse is deliberately narrower than rendering. This first
// tier contains generators and a strictly native graph vocabulary with
// explicit named bindings, no host effects, external files or hidden
// history. Unproven sources are rendered fresh, preserving the old route.
// The complete project digest captures global context; every participating
// Arc and reachable named source must ALSO belong to this prepared namespace.
fn eligible(p:&Project,m:&Memo,id:&str,active:&mut HashSet<String>)->bool{
    if id.len()>MAX_ID_BYTES||active.len()>=3||!active.insert(id.to_owned()){return false}
    let mut matches=p.tracks.iter().flat_map(|t|t.clips.iter()).filter(|c|c.id==id);
    let Some(c)=matches.next() else{return false};
    if matches.next().is_some()||!m.clips.get(id).and_then(Weak::upgrade).is_some_and(|before|Arc::ptr_eq(&before,c))
        ||!p.find_clip(id).is_some_and(|actual|std::ptr::eq(actual,c.as_ref())){return false}
    if !matches!(&c.source,Source::Solid{..}|Source::Gradient{..}|Source::Shape{..})
        ||c.parent.is_some()||c.mask.is_some()||c.grade_graph.is_some()||c.echo.is_some()
        ||c.transition_in.is_some()||c.motion_path.is_some()||c.corners.is_some()||c.text_fx.is_some()
        ||c.motion_blur>0.0||p.shutter_for(c)>0.0&&["x","y","scale","rotation"].iter().any(|k|
            c.props.get(*k).is_some_and(|v|!v.keys.is_empty()||!v.expr.is_empty()))
        ||c.props.keys().any(|k|matches!(k.as_str(),"rot_x"|"rot_y"|"pos_z"|"flow_blur"|crate::three_d::DIMENSION)){
        return false
    }
    for e in &c.effects{
        if e.kind!="vfx_graph"||e.strings.keys().any(|k|k!="graph"&&k!="hide_inputs"&&!k.starts_with("input:")){
            return false
        }
        let Some(raw)=e.strings.get("graph") else{return false};
        let Ok(value)=serde_json::from_str(raw) else{return false};
        let Ok(g)=crate::vfx_graph::parse_graph(&value) else{return false};
        if !g.nodes.iter().all(|n|matches!(n.kind.as_str(),"input"|"solid"|"gradient"|"shape"|
            "blend"|"alpha_composite"|"mask_apply"|"affine"|"transform"|"bloom")){return false}
        for child in crate::layerfx::named_inputs(e){
            if !eligible(p,m,child,active){return false}
        }
    }
    active.remove(id);true
}

pub(super) struct Request<'a>{
    p:&'a Project,cache:&'a Cache,memo:Option<&'a Memo>,eligible:HashSet<String>,
}
impl<'a> Request<'a>{
    pub(super) fn new(p:&'a Project,cache:&'a Cache,ids:impl IntoIterator<Item=&'a str>)->Self{
        let ids:HashSet<_>=ids.into_iter().filter(|s|!s.is_empty()).collect();
        let memo=cache.silhouettes.as_deref().filter(|m|m.admitted()&&!ids.is_empty()&&!cache.temporal_scope&&!cache.independent_rate_scope
            &&!super::independent_rate_active()&&super::MATTE_DEPTH.with(|d|d.get())==0&&m.matches(p));
        let mut cached=HashSet::new();
        if let Some(m)=memo{
            for id in ids{
                if eligible(p,m,id,&mut HashSet::new()){cached.insert(id.to_owned());}
            }
        }
        Self{p,cache,memo,eligible:cached}
    }
    /// Initial exact decoded-history route is intentionally uncached.
    /// Missing checked source is an error, not a legitimate empty plane.
    pub(super) fn alpha_checked(&self,id:&str,t:f64)->Result<Plane,String>{
        let fr=super::render_clip_alone_checked(self.p,id,t,self.cache)?;
        let len=fr.w.checked_mul(fr.h).and_then(|n|n.checked_mul(4)).ok_or("silhouette size overflow")?;
        crate::guard::reserve(len);
        Ok((fr.w,fr.h,Arc::new(fr.d.chunks_exact(4).map(|p|p[3]).collect())))
    }
    pub(super) fn alpha(&self,id:&str,t:f64)->Option<Plane>{
        let memo=self.memo.filter(|_|self.eligible.contains(id)&&t.is_finite());
        if let Some(hit)=memo.and_then(|m|m.hit(id,t)){return Some(hit)}
        let fr:Frame=super::render_clip_alone(self.p,id,t,self.cache)?;
        let len=fr.w.checked_mul(fr.h)?;
        crate::guard::reserve(len.checked_mul(4)?);
        let plane=(fr.w,fr.h,Arc::new(fr.d.chunks_exact(4).map(|p|p[3]).collect::<Vec<_>>()));
        Some(if let Some(m)=memo.filter(|_|plane.2.iter().all(|v|v.is_finite())){m.retain(id,t,plane)}else{plane})
    }
}
#[cfg(test)]
mod tests{
    use super::*;
    #[test]
    fn optional_ledger_does_not_reissue_in_flight_credit(){
        let mut q=Ledger::default();
        let a=Arc::new(vec![1.;64]);let b=Arc::new(vec![0.;64]);
        let full=(a.capacity()*4+META).max(b.capacity()*4+META);
        assert!(q.charge(&a,full));assert!(q.charge(&a,full));
        assert_eq!(q.used(),a.capacity()*4+META);let retained=a.clone();drop(a);
        assert!(!q.charge(&b,full));assert!(q.used()>0);
        drop(retained);assert_eq!(q.used(),0);assert!(q.charge(&b,full));
    }
}
