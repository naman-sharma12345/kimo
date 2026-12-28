//! Keep immutable instructions across frames. Source frames, working colour,
//! seeds and temporary buffers always belong to a particular invocation.
use super::{parse_graph, validate, Frame, GNode, Graph, HashMap, Value, MASK_CLIP, SOURCE_FRAME};
use crate::model::Transition;
use std::sync::{Arc, Mutex};

pub(super) enum Clock<'a> {
    Local,
    Effect(&'a crate::effects::Params),
    Bound(&'a crate::effects::Params, &'a super::inputs::Pictures),
    Transition(&'a Transition),
}

impl Clock<'_> {
    pub(super) fn at(&self, local: f64) -> Result<f64, String> {
        let value = match self {
            Self::Local => local,
            Self::Effect(p) | Self::Bound(p, _) => match p.get("graph_time") {
                Some(map) => map.at(local),
                None => local + p.get("graph_offset").map_or(0., |offset| offset.at(local)),
            },
            Self::Transition(tr) => {
                let offset = tr.spec.as_ref().and_then(|s| s.graph_offset).unwrap_or(0.);
                crate::transitions::ease(&tr.ease, (local + offset) / tr.duration).clamp(0., 1.)
            }
        };
        if !value.is_finite() {
            return Err("graph clock must be finite".into());
        }
        Ok(value)
    }
}

pub(super) struct Program {
    pub plan: Vec<GNode>,
    pub uses: HashMap<String, usize>,
    pub output: String,
}

/// Additional whole-frame equivalent workspace already charged by the
/// native graph admission contract. The scheduler, frame planner and tile
/// planner share this single table; do not convert these nodes to pixel-local
/// tiles or silently drop their solver/geometry scratch.
pub(super) fn node_scratch_frames(kind:&str)->usize{
    match kind{"closed_form_matte"=>16,"projective_roto_matte"=>4,"multi_plane_roto_matte"=>8,"poisson_patch"=>6,_=>0}
}

/// Conservative peak of this exact order and edge counts. A result allocates
/// before last-use release, even when the real evaluator can reuse an input.
/// Excludes borrowed source/named pictures, charged separately by the caller.
fn frontier<'a>(plan:impl IntoIterator<Item=&'a GNode>,counts:&HashMap<String,usize>,output:&str,exposure:usize)->usize{
    let mut uses=counts.clone();let mut live=super::HashSet::new();let mut peak=exposure;
    for n in plan{
        if n.kind=="input"{if n.id==output{peak=peak.max(exposure+1);}continue;}
        let scratch=node_scratch_frames(&n.kind);
        peak=peak.max(live.len().saturating_add(1).saturating_add(exposure).saturating_add(scratch));
        for dep in n.inputs.values(){if let Some(rem)=uses.get_mut(dep){
            *rem=rem.saturating_sub(1);if *rem==0{live.remove(dep.as_str());}
        }}
        live.insert(n.id.as_str());
    }
    peak
}

// Prioritize independent expensive branches before lighter outputs accumulate.
// Shared DAG edges can violate the independence estimate: the whole-graph
// weighted frontier comparison, not this heuristic, decides actual selection.
#[derive(Clone,Copy,Default)]
struct Pressure{peak:usize,owned:usize}
fn real_deps<'a>(n:&'a GNode,pressure:&HashMap<&'a str,Pressure>)->Vec<&'a str>{
    let mut ds:Vec<_>=n.inputs.values().map(String::as_str).filter(|d|*d!=SOURCE_FRAME&&*d!=MASK_CLIP).collect();
    ds.sort_unstable_by(|a,b|pressure.get(b).map_or(0,|p|p.peak).cmp(&pressure.get(a).map_or(0,|p|p.peak)).then_with(||a.cmp(b)));
    ds.dedup();ds
}
fn reorderable(n:&GNode)->bool{
    // Native deterministic image kernels, including the local-input matrix
    // solves. Generic effect wrappers, TLS particle emitters and measured
    // projective-roto clock/binding routes keep the original order; unknown
    // nodes added later also fail closed until their semantics are audited.
    matches!(n.kind.as_str(),"input"|"solid"|"gradient"|"shape"|"field"|"atmosphere"|
        "qualifier"|"grade"|"mix"|"blend"|"alpha_composite"|"mask_apply"|"mask_clip"|
        "transform"|"affine"|"repeater"|"displace"|"bloom"|"depth_merge"|"edge_extend"|
        "volume_scatter"|"closed_form_matte"|"poisson_patch"|"exposure")
}
fn depth_first<'a>(baseline:&[&'a GNode],nodes:&HashMap<&'a str,&'a GNode>,output:&'a str)->Option<Vec<&'a GNode>>{
    let mut pressure:HashMap<&str,Pressure>=HashMap::with_capacity(baseline.len());
    for &n in baseline{
        crate::guard::check();
        if n.kind=="input"{pressure.insert(&n.id,Pressure::default());continue;}
        let(mut held,mut peak)=(0usize,1usize);
        for d in real_deps(n,&pressure){
            let q=*pressure.get(d)?;
            peak=peak.max(held.saturating_add(q.peak));held=held.saturating_add(q.owned);
        }
        peak=peak.max(held.saturating_add(1).saturating_add(node_scratch_frames(&n.kind)));
        pressure.insert(&n.id,Pressure{peak,owned:1});
    }
    // Iterative post-order for long/deep compositions, without duplicating
    // a shared subtree or risking recursive traversal stack overflow.
    let mut todo=vec![(output,false)];let mut entered=super::HashSet::with_capacity(baseline.len());
    let mut complete=super::HashSet::with_capacity(baseline.len());let mut result=Vec::with_capacity(baseline.len());
    while let Some((id,exit))=todo.pop(){
        crate::guard::check();let n=*nodes.get(id)?;
        if exit{
            if n.inputs.values().any(|d|d!=SOURCE_FRAME&&d!=MASK_CLIP&&!complete.contains(d.as_str())){return None;}
            complete.insert(id);result.push(n);continue;
        }
        if !entered.insert(id){continue;}
        todo.push((id,true));for d in real_deps(n,&pressure).into_iter().rev(){if !complete.contains(d){todo.push((d,false));}}
    }
    if result.len()!=baseline.len()||result.last().map(|n|n.id.as_str())!=Some(output){return None;}
    Some(result)
}

impl Program {
    pub(super) fn compile(g: &Graph, order:&[String]) -> Result<Self,String> {
        super::projective_roto::validate_graph_bindings(g)?;
        super::multi_backing::validate_graph_bindings(g)?;
        let nodes:HashMap<_,_>=g.nodes.iter().map(|n|(n.id.as_str(),n)).collect();
        if nodes.len()!=g.nodes.len(){return Err("graph compiler received duplicate node IDs".into());}
        let mut uses=HashMap::from([(g.output.clone(),1usize)]);let mut baseline=Vec::new();
        let mut seen=super::HashSet::new();
        for id in order.iter().rev(){
            crate::guard::check();
            if !uses.contains_key(id){continue;}
            let n=*nodes.get(id.as_str()).ok_or_else(||format!("node '{id}' missing"))?;
            if !seen.insert(n.id.as_str()){return Err(format!("duplicate live node '{id}' in supplied graph order"));}
            // Keep the authoritative graph wire/source-binding preflight
            // even for library callers supplying their own precomputed order.
            super::check_ec_graph_wires(n)?;
            for d in n.inputs.values(){*uses.entry(d.clone()).or_default()+=1;}
            baseline.push(n);
        }
        baseline.reverse();
        if baseline.last().map(|n|n.id.as_str())!=Some(g.output.as_str()){
            return Err("supplied graph order is missing the output or not topological".into());
        }
        seen.clear();
        for n in &baseline{
            if n.inputs.values().any(|d|d!=SOURCE_FRAME&&d!=MASK_CLIP&&!seen.contains(d.as_str())){
                return Err(format!("supplied graph order is missing or misorders an input of '{}'",n.id));
            }
            seen.insert(n.id.as_str());
        }
        let exposure=usize::from(baseline.last().is_some_and(|n|n.kind=="exposure"));
        let old_peak=frontier(baseline.iter().copied(),&uses,&g.output,exposure);
        let mut selected=baseline;
        if selected.iter().all(|n|reorderable(n)){
            if let Some(candidate)=depth_first(&selected,&nodes,&g.output){
                // The renderer may fetch arbitrary named timeline pictures
                // in plan order. Preserve their exact relative lookup order.
                let named=|plan:&[&GNode]|plan.iter().filter(|n|n.kind=="input").map(|n|n.id.clone()).collect::<Vec<_>>();
                if named(&candidate)==named(&selected)&&frontier(candidate.iter().copied(),&uses,&g.output,exposure)<old_peak{
                    selected=candidate;
                }
            }
        }
        Ok(Self{plan:selected.into_iter().cloned().collect(),uses,output:g.output.clone()})
    }

    /// Shared weighted admission estimate of the selected execution schedule.
    pub(super) fn live_frames(&self)->usize{
        let exposure=usize::from(self.plan.last().is_some_and(|n|n.kind=="exposure"));
        frontier(self.plan.iter(),&self.uses,&self.output,exposure)
    }

    /// The same exact invocation may be reused only for the audited pure
    /// graph vocabulary already eligible for dependency scheduling. Generic
    /// host effects, TLS particles, fitted roto and unknown nodes are excluded.
    pub(super) fn repeatable_at_same_clock(&self)->bool{
        self.plan.iter().all(reorderable)
    }

    pub(super) fn render(
        &self,
        source: &Frame,
        mask: Option<&Frame>,
        t: f64,
        seed: u64,
        clock: Clock<'_>,
    ) -> Result<Frame, String> {
        super::render_plan(self, source, mask, t, seed, clock)
    }
}

// One static row decision shared by the renderer and worker admission.
impl Program {
    pub(super) fn tile_rows(&self,w:usize,h:usize)->Option<usize>{
        super::tiles::rows_for(&self.plan,self.live_frames(),w,h)
    }
}

struct Entry {
    json: String,
    transition: bool,
    program: Arc<Program>,
}

pub(super) fn cached(json: &str, transition: bool) -> Result<Arc<Program>, String> {
    // Compare the actual input, including embedded strings, rather than trusting
    // a digest. Never hold the lock while parsing, validating or rendering.
    static CACHE: Mutex<Vec<Entry>> = Mutex::new(Vec::new());
    let cacheable = json.len() <= 256 * 1024;
    if cacheable {
        let mut entries = CACHE.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(i) = entries
            .iter()
            .position(|e| e.transition == transition && e.json == json)
        {
            let hit = entries.remove(i);
            let program = hit.program.clone();
            entries.push(hit);
            return Ok(program);
        }
    }
    let v = serde_json::from_str(json).map_err(|e| format!("graph is not valid JSON: {e}"))?;
    let mut g = parse_graph(&v)?;
    if transition {
        for node in &mut g.nodes {
            if matches!(node.kind.as_str(),"projective_roto_matte"|"multi_plane_roto_matte") {
                return Err("projective roto requires a clip-local graph, not a normalized transition clock".into());
            }
            if node.kind == "input" {
                return Err("timeline input nodes require add_vfx_graph or vfx_preview".into());
            }
            if matches!(node.id.as_str(), "__from__" | "__to__") {
                return Err(format!("reserved transition input '{}'", node.id));
            }
            for dep in node.inputs.values_mut() {
                match dep.as_str() {
                    "__from__" => *dep = SOURCE_FRAME.into(),
                    "__to__" => *dep = MASK_CLIP.into(),
                    _ => {}
                }
            }
        }
    }
    let program = Arc::new(Program::compile(&g, &validate(&g)?)?);
    if cacheable {
        let mut entries = CACHE.lock().unwrap_or_else(|e| e.into_inner());
        if entries.len() >= 16 {
            entries.remove(0);
        }
        entries.push(Entry {
            json: json.into(),
            transition,
            program: program.clone(),
        });
    }
    Ok(program)
}

/// Full-frame count oracle used by compiler tests.
#[cfg(test)]
pub(crate) fn graph_workspace(json: &str, transition: bool) -> Result<(usize, Vec<String>), String> {
    let p = cached(json, transition)?;
    Ok((p.live_frames(), p.plan.iter().filter(|n| n.kind == "input").map(|n| n.id.clone()).collect()))
}

/// Canvas-specific conservative peak. The mixed path includes retained
/// full-frame exits and the full scratch charges of solver boundaries.
pub(crate) fn graph_workspace_for_canvas(json:&str,transition:bool,w:usize,h:usize)->Result<(usize,Vec<String>),String>{
    let p=cached(json,transition)?;
    let frontier=p.live_frames();
    let peak=if let Some(rows)=p.tile_rows(w,h){
        1usize.saturating_add(frontier.saturating_mul(rows).div_ceil(h))
    }else if let Some(plan)=super::islands::plan(&p,w,h,frontier){
        plan.peak_frames()
    }else{frontier};
    Ok((peak,p.plan.iter().filter(|n|n.kind=="input").map(|n|n.id.clone()).collect()))
}

pub(crate) fn validate_transition(v: &Value) -> Result<(), String> {
    cached(&v.to_string(), true).map(|_| ())
}

pub(crate) fn transition(
    tr: &Transition,
    mut before: Frame,
    mut after: Frame,
    local: f64,
    seed: u64,
    transparent: bool,
) -> Result<Frame, String> {
    let graph = tr
        .spec
        .as_ref()
        .and_then(|s| s.graph.as_ref())
        .ok_or("missing transition graph")?;
    let program = cached(&graph.to_string(), true)?;
    if transparent {
        crate::render::unpremultiply(&mut before);
        crate::render::unpremultiply(&mut after);
    }
    let mut result = program.render(&before, Some(&after), local, seed, Clock::Transition(tr))?;
    crate::effects::recycle(before.d);
    crate::effects::recycle(after.d);
    // An opaque delivery composites any holes the graph creates over black.
    for p in result.d.chunks_exact_mut(4) {
        let alpha = p[3].clamp(0., 1.);
        for j in 0..3 {
            p[j] *= alpha;
        }
        p[3] = if transparent { alpha } else { 1. };
    }
    Ok(result)
}

#[cfg(test)]
mod memory_tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn frontier_tracks_actual_lifetime_and_prunes_dead_nodes() {
        let g = json!({"nodes":[
            {"id":"a","type":"solid"}, {"id":"b","type":"solid"},
            {"id":"c","type":"solid"}, {"id":"d","type":"solid"},
            {"id":"dead","type":"solid"},
            {"id":"l","type":"blend","inputs":{"a":"a","b":"b"}},
            {"id":"r","type":"blend","inputs":{"a":"c","b":"d"}},
            {"id":"m","type":"blend","inputs":{"a":"l","b":"r"}},
            {"id":"output","type":"exposure","inputs":{"source":"m"}}
        ],"output":"output"});
        let (peak,inputs)=graph_workspace(&g.to_string(),false).unwrap();
        assert_eq!(peak, 5);
        assert!(inputs.is_empty());
    }
    #[test]
    fn named_inputs_are_borrowed_and_fanout_does_not_duplicate_storage() {
        let g = json!({"nodes":[
            {"id":"input_a","type":"input"},
            {"id":"unused","type":"input"},
            {"id":"middle","type":"blend","inputs":{"a":"input_a","b":"input_a"}},
            {"id":"output","type":"blend","inputs":{"a":"middle","b":"middle"}}
        ],"output":"output"});
        let (peak,inputs)=graph_workspace(&g.to_string(),false).unwrap();
        assert_eq!(peak,2);
        assert_eq!(inputs, vec!["input_a"]);
    }
}

#[cfg(test)]
mod weighted_schedule_tests{
    use super::*;
    use serde_json::json;
    fn fifo(g:&Graph,order:&[String])->Program{
        // Independent copy of the old Kahn+DCE execution plan; no pressure
        // heuristic and no call to the new compiler.
        let by:HashMap<_,_>=g.nodes.iter().map(|n|(n.id.as_str(),n)).collect();
        let mut uses=HashMap::from([(g.output.clone(),1usize)]);let mut plan:Vec<GNode>=Vec::new();
        for id in order.iter().rev(){if uses.contains_key(id){
            let n=by[id.as_str()];for d in n.inputs.values(){*uses.entry(d.clone()).or_default()+=1;}
            plan.push((*n).clone());
        }}
        plan.reverse();Program{plan,uses,output:g.output.clone()}
    }
    fn ids(p:&Program)->Vec<&str>{p.plan.iter().map(|n|n.id.as_str()).collect()}
    fn bits(f:&Frame)->Vec<u32>{f.d.iter().map(|x|x.to_bits()).collect()}
    fn peak_oracle(p:&Program)->usize{
        let exposure=usize::from(p.plan.last().is_some_and(|n|n.kind=="exposure"));let mut peak=exposure;
        for (i,n) in p.plan.iter().enumerate(){
            if n.kind=="input"{if n.id==p.output{peak=peak.max(exposure+1);}continue;}
            // Count future use directly, not via compiler refcounts. The
            // fixed expected solver charges deliberately do not call the
            // production scratch table: a missing charge fails this oracle.
            let retained=p.plan[..i].iter().filter(|d|d.kind!="input"&&p.plan[i..].iter().any(|f|f.inputs.values().any(|id|id==&d.id))).count();
            let extra=match n.kind.as_str(){"closed_form_matte"=>16,"poisson_patch"=>6,"projective_roto_matte"=>4,_=>0};
            peak=peak.max(retained+1+exposure+extra);
        }
        peak
    }
    fn tree(n:usize)->(Vec<Value>,String){
        assert!(n.is_power_of_two());let(mut nodes,mut roots)=(Vec::new(),Vec::new());
        for i in 0..n{
            let id=format!("leaf{i:03}");
            let color=[i as f64*0.033-0.1,(i%9)as f64*0.17,(i%7)as f64*0.21,(i%13)as f64/12.];
            nodes.push(json!({"id":id,"type":"solid","params":{"color":color}}));roots.push(id);
        }
        let mut level=0;
        while roots.len()>1{
            let mut next=Vec::new();
            for (i,pair) in roots.chunks_exact(2).enumerate(){
                let id=format!("join{level:02}-{i:03}");let mode=["normal","multiply","screen"][(i+level)%3];
                nodes.push(json!({"id":id,"type":"blend","inputs":{"a":pair[0],"b":pair[1]},"params":{"mode":mode,"opacity":0.76}}));next.push(id);
            }roots=next;level+=1;
        }
        (nodes,roots.pop().unwrap())
    }
    fn pattern(w:usize,h:usize)->Frame{
        let mut f=Frame::new(w,h);
        for (i,p) in f.d.chunks_exact_mut(4).enumerate(){
            let x=(i%w)as f32/(w as f32);let y=(i/w)as f32/(h as f32);
            p.copy_from_slice(&[x*x*1.4-0.12,y*(0.4+x),0.25+0.4*(x-y).abs(),1.]);
        }f
    }
    #[test]
    fn weighted_scheduler_reduces_64_leaf_peak_and_preserves_shutter_pixels(){
        for exp in [false,true]{
            let (mut nodes,mut output)=tree(64);
            if exp{nodes.push(json!({"id":"shutter","type":"exposure","inputs":{"source":output},"params":{"samples":4,"duration":0.08}}));output="shutter".into();}
            let g=parse_graph(&json!({"nodes":nodes,"output":output})).unwrap();let order=validate(&g).unwrap();
            let old=fifo(&g,&order);let new=Program::compile(&g,&order).unwrap();
            assert_eq!(old.live_frames(),65+usize::from(exp));assert_eq!(new.live_frames(),8+usize::from(exp));
            assert_eq!(old.live_frames(),peak_oracle(&old));assert_eq!(new.live_frames(),peak_oracle(&new));assert_eq!(old.uses,new.uses);
            for (current,managed) in [(false,false),(true,false),(true,true)]{
                let _q=crate::quality::enter_frame(current,17,managed,0);let f=pattern(31,17);
                assert_eq!(bits(&old.render(&f,None,0.37,42,Clock::Local).unwrap()),bits(&new.render(&f,None,0.37,42,Clock::Local).unwrap()));
            }
            let mut shuffled=g.clone();shuffled.nodes.reverse();
            let same=Program::compile(&shuffled,&validate(&shuffled).unwrap()).unwrap();assert_eq!(ids(&new),ids(&same));
            eprintln!("64-leaf authored graph weighted frontier {} -> {} (RGBA frame equivalents; no source, external or allocator RSS claim), shutter={exp}",old.live_frames(),new.live_frames());
        }
    }
    #[test]
    fn weighted_solver_branches_run_before_retaining_unrelated_frames(){
        let(mut nodes,base)=tree(64);
        nodes.extend([
            json!({"id":"z_matte","type":"closed_form_matte","inputs":{"source":SOURCE_FRAME,"trimap":MASK_CLIP},"params":{"trimap_channel":"alpha","output":"matte","epsilon":0.0001,"tolerance":0.00001,"iterations":1024}}),
            json!({"id":"z_donor","type":"solid","params":{"color":[0.9,0.2,0.1,1.]}}),
            json!({"id":"z_poisson","type":"poisson_patch","inputs":{"source":SOURCE_FRAME,"donor":"z_donor","region":MASK_CLIP},"params":{"mask_channel":"alpha","threshold":0.75}}),
            json!({"id":"z_global","type":"blend","inputs":{"a":"z_poisson","b":"z_matte"},"params":{"opacity":0.4,"mode":"multiply"}}),
            json!({"id":"z_out","type":"alpha_composite","inputs":{"source":"z_global","backdrop":base},"params":{"op":"source_over","source_opacity":0.6}})
        ]);
        let g=parse_graph(&json!({"nodes":nodes,"output":"z_out"})).unwrap();let order=validate(&g).unwrap();
        let old=fifo(&g,&order);let new=Program::compile(&g,&order).unwrap();
        assert_eq!(old.live_frames(),peak_oracle(&old));assert_eq!(new.live_frames(),peak_oracle(&new));
        assert!(old.live_frames()>=81&&new.live_frames()<=19,"weighted frontier {} -> {}",old.live_frames(),new.live_frames());
        assert!(ids(&new).iter().position(|x|*x=="z_matte").unwrap()<ids(&new).iter().position(|x|*x=="leaf000").unwrap());
        let _q=crate::quality::enter_frame(true,25,true,0);let src=pattern(31,25);let mut trimap=Frame::new(31,25);
        for (i,p) in trimap.d.chunks_exact_mut(4).enumerate(){
            let x=(i%31)as i32-15;let y=(i/31)as i32-12;let r=x*x+y*y;
            let a=if r<=16{1.}else if r<=64{0.5}else{0.};
            p.copy_from_slice(&[a,a,a,a]);
        }
        let a=old.render(&src,Some(&trimap),0.0,19,Clock::Local).unwrap();
        let b=new.render(&src,Some(&trimap),0.0,19,Clock::Local).unwrap();
        assert_eq!(bits(&a),bits(&b));assert!(b.d.iter().all(|v|v.is_finite()));
        // Graphics need to be real, not a pair of transparent no-op outputs.
        let mut matte=super::super::closed_form_matte::apply(&src,&trimap,None,&g.nodes.iter().find(|n|n.id=="z_matte").unwrap().params).unwrap();
        assert!(matte.d.chunks_exact(4).any(|p|p[0]>0.&&p[0]<1.),"unknown band must actually resolve");
        crate::effects::recycle(std::mem::take(&mut matte.d));
        let mut donor=Frame::new(31,25);for p in donor.d.chunks_exact_mut(4){p.copy_from_slice(&[0.9,0.2,0.1,1.]);}
        let repaired=super::super::poisson_patch::apply(&src,&donor,&trimap,&g.nodes.iter().find(|n|n.id=="z_poisson").unwrap().params).unwrap();
        assert!(repaired.d.chunks_exact(4).zip(src.d.chunks_exact(4)).zip(trimap.d.chunks_exact(4))
            .any(|((a,b),m)|m[3]>=0.75&&(a[0]-b[0]).abs()>1e-5),"Poisson interior must actually solve, not be a no-op");
        assert!(repaired.d.chunks_exact(4).zip(src.d.chunks_exact(4)).zip(trimap.d.chunks_exact(4))
            .all(|((a,b),m)|m[3]>=0.75||a==b),"unselected Poisson complement changed");
        eprintln!("actual matte+Poisson+alpha compositor weighted frontier {} -> {}; bit-identical resolved pixels (charges, not allocator RSS)",old.live_frames(),new.live_frames());
    }
    #[test]
    fn weighted_scheduler_preserves_alias_fanout_seed_and_named_fetch_order(){
        let(mut nodes,base)=tree(32);
        nodes.extend([
            json!({"id":"i0","type":"input"}),json!({"id":"i1","type":"input"}),
            json!({"id":"same","type":"alpha_composite","inputs":{"source":"i0","backdrop":"i0"},"params":{"op":"source_over","source_opacity":0.65}}),
            json!({"id":"shared","type":"blend","inputs":{"a":"same","b":"i1"}}),
            json!({"id":"masked","type":"mask_apply","inputs":{"source":"shared","mask":MASK_CLIP}}),
            json!({"id":"noise","type":"field","params":{"seed":871,"kind":"vector","scale":3.,"octaves":2}}),
            json!({"id":"mix","type":"mix","inputs":{"a":"shared","b":"noise","map":"i1"},"params":{"progress":0.4}}),
            json!({"id":"join","type":"blend","inputs":{"a":"masked","b":"mix"}}),
            json!({"id":"out","type":"blend","inputs":{"a":base,"b":"join"},"params":{"opacity":0.6}})
        ]);
        let g=parse_graph(&json!({"nodes":nodes,"output":"out"})).unwrap();let order=validate(&g).unwrap();
        let old=fifo(&g,&order);let new=Program::compile(&g,&order).unwrap();
        assert_eq!(old.uses,new.uses);assert!(new.live_frames()<=old.live_frames());assert_eq!(new.live_frames(),peak_oracle(&new));
        let named=|p:&Program|p.plan.iter().filter(|n|n.kind=="input").map(|n|n.id.clone()).collect::<Vec<_>>();
        assert_eq!(named(&new),named(&old));
        let src=pattern(31,17);let mut mask=pattern(31,17);for (i,p) in mask.d.chunks_exact_mut(4).enumerate(){p[3]=(i%9)as f32/8.;}
        let ext=Arc::new(pattern(31,17));let pictures=super::super::inputs::Pictures::from([("i0".into(),ext.clone()),("i1".into(),ext.clone())]);
        let b0=bits(&src);let b1=bits(&mask);let b2=bits(&ext);let params=crate::effects::Params::new();
        for (current,managed) in [(false,false),(true,false),(true,true)]{
            let _q=crate::quality::enter_frame(current,17,managed,0);
            for t in [0.13,0.61]{
                let run=|p:&Program|p.render(&src,Some(&mask),t,199,Clock::Bound(&params,&pictures)).unwrap();
                assert_eq!(bits(&run(&old)),bits(&run(&new)));assert_eq!(bits(&src),b0);assert_eq!(bits(&mask),b1);assert_eq!(bits(&ext),b2);
            }
        }
    }
    #[test]
    fn weighted_scheduler_never_increases_arbitrary_shared_dag_charge(){
        let mut r=273u64;
        for _ in 0..32{
            let mut nodes=Vec::new();
            for i in 0..8{nodes.push(json!({"id":format!("n{i:03}"),"type":"solid","params":{"color":[i as f64/7.,0.2,0.5,0.7]}}));}
            for i in 8..60{
                r=r.wrapping_mul(6364136223846793005).wrapping_add(1);let a=(r>>33)as usize%i;
                r=r.wrapping_mul(6364136223846793005).wrapping_add(1);let b=(r>>33)as usize%i;
                nodes.push(json!({"id":format!("n{i:03}"),"type":"blend","inputs":{"a":format!("n{a:03}"),"b":format!("n{b:03}")},"params":{"opacity":0.65}}));
            }
            let g=parse_graph(&json!({"nodes":nodes,"output":"n059"})).unwrap();let order=validate(&g).unwrap();
            let old=fifo(&g,&order);let new=Program::compile(&g,&order).unwrap();let src=pattern(7,5);
            assert!(new.live_frames()<=old.live_frames());assert_eq!(new.live_frames(),peak_oracle(&new));assert_eq!(old.uses,new.uses);
            assert_eq!(bits(&old.render(&src,None,0.4,17,Clock::Local).unwrap()),bits(&new.render(&src,None,0.4,17,Clock::Local).unwrap()));
        }
    }
    #[test]
    fn weighted_scheduler_fallback_and_malformed_direct_orders_fail_closed(){
        for kind in ["effect","particles","projective_roto_matte","future_node"]{
            assert!(!reorderable(&GNode{id:"x".into(),kind:kind.into(),inputs:Default::default(),params:json!({})}));
        }
        let(mut nodes,root)=tree(16);
        nodes.push(json!({"id":"wrapped","type":"effect","inputs":{"source":root},"params":{"effect_kind":"exposure","stops":0.1}}));
        let g=parse_graph(&json!({"nodes":nodes,"output":"wrapped"})).unwrap();let order=validate(&g).unwrap();
        assert_eq!(ids(&Program::compile(&g,&order).unwrap()),ids(&fifo(&g,&order)));
        let mut absent=order.clone();absent.remove(0);
        assert!(Program::compile(&g,&absent).is_err());
        let mut duplicate=order.clone();duplicate.insert(0,order[0].clone());assert!(Program::compile(&g,&duplicate).is_err());
        let mut reverse=order.clone();reverse.reverse();assert!(Program::compile(&g,&reverse).is_err());
        let mut nodes=vec![json!({"id":"n00000","type":"solid"})];
        for i in 1..5000{nodes.push(json!({"id":format!("n{i:05}"),"type":"transform","inputs":{"source":format!("n{:05}",i-1)}}));}
        let deep=parse_graph(&json!({"nodes":nodes,"output":"n04999"})).unwrap();
        let p=Program::compile(&deep,&validate(&deep).unwrap()).unwrap();assert_eq!(p.plan.len(),5000);assert_eq!(p.live_frames(),2);
    }
}
