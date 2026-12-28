//! Mixed graph execution: pointwise runs work in bounded row stripes,
//! while global/spatial kernels retain their original domain and order.
//! No ROI approximation, no new shader arithmetic, no recomputing fanout.
use super::{evaluate_node,inputs::Pictures,program::{Program,node_scratch_frames},tiles,Frame,GNode,HashMap,HashSet};
use std::ops::Range;

enum Step<'a>{
    Full(usize),
    Tile{range:Range<usize>,exits:Vec<&'a str>,uses:HashMap<&'a str,usize>},
}
pub(super) struct Plan<'a>{
    steps:Vec<Step<'a>>,
    rows:usize,
    peak:usize,
}
impl Plan<'_>{
    pub(super) fn peak_frames(&self)->usize{self.peak}
}

fn counts(g:&Program)->HashMap<&str,usize>{
    g.uses.iter().map(|(id,n)|(id.as_str(),*n)).collect()
}

/// Advance an allocation-before-release frontier; no credit for in-place
/// reuse. Named inputs and external reserved pictures are borrowed.
fn advance<'a>(n:&'a GNode,uses:&mut HashMap<&'a str,usize>,live:&mut HashSet<&'a str>)->Option<usize>{
    if n.kind=="input"{return Some(live.len())}
    let peak=live.len().saturating_add(1).saturating_add(node_scratch_frames(&n.kind));
    for dep in n.inputs.values(){
        let left=uses.get_mut(dep.as_str())?;
        *left=left.checked_sub(1)?;
        if *left==0{live.remove(dep.as_str());}
    }
    live.insert(n.id.as_str());
    Some(peak)
}

/// The exact same selected immutable schedule and integer row budget are
/// used for export worker admission and rendering. Decisions are static in
/// the graph/canvas; animated spatial support is never assumed at t=0.
pub(super) fn plan(g:&Program,w:usize,h:usize,full_frontier:usize)->Option<Plan<'_>>{
    if !tiles::enabled(){return None}
    let rows=tiles::row_budget(w,h)?;
    plan_rows(g,h,rows,full_frontier)
}

fn plan_rows(g:&Program,h:usize,rows:usize,full_frontier:usize)->Option<Plan<'_>>{
    if rows==0||rows>=h||tiles::local(&g.plan){return None}
    // Stateful or shutter-bearing graphs retain the existing whole-frame
    // execution contract until temporal region/admission proofs exist.
    if g.plan.iter().any(|n|tiles::domain(n)==tiles::Domain::Temporal){return None}
    let mut live=HashSet::new();
    let mut remaining=counts(g);
    let mut steps=Vec::new();
    let mut peak=0;
    let mut any_tiles=false;
    let mut start=0;
    while start<g.plan.len(){
        let n=&g.plan[start];
        if tiles::domain(n)!=tiles::Domain::Pixel{
            peak=peak.max(advance(n,&mut remaining,&mut live)?);
            steps.push(Step::Full(start));
            start+=1;
            continue
        }
        let end=start+g.plan[start..].iter().take_while(|n|tiles::domain(n)==tiles::Domain::Pixel).count();
        let nodes=&g.plan[start..end];
        let before=live.len();
        let mut local_uses:HashMap<&str,usize>=HashMap::new();
        for n in nodes{
            for d in n.inputs.values(){*local_uses.entry(d.as_str()).or_default()+=1;}
        }
        // Output's implicit consumer is already in the full program counts.
        // Any remaining edge outside this contiguous segment requires a
        // materialized full picture; named input nodes are already borrowed.
        let mut exits=Vec::new();
        for n in nodes.iter().filter(|n|n.kind!="input"){
            let id=n.id.as_str();
            if remaining.get(id).copied().unwrap_or(0)>local_uses.get(id).copied().unwrap_or(0){
                exits.push(id);
                *local_uses.entry(id).or_default()+=1; // tile exit consumer
            }
        }

        // Derive both peaks from the same simulated schedule. The post-run
        // full-frame live set is exactly the old live set after those
        // instructions: preexisting frames still used later + exits.
        let mut tile_live=HashSet::new();
        let mut tile_remaining=local_uses.clone();
        let mut local_peak=0;
        let mut full_peak=before;
        for n in nodes{
            local_peak=local_peak.max(advance(n,&mut tile_remaining,&mut tile_live)?);
            full_peak=full_peak.max(advance(n,&mut remaining,&mut live)?);
        }
        if tile_live.len()!=exits.len()||exits.iter().any(|id|!tile_live.contains(id)||!live.contains(id)){
            return None; // never admit a plan with inconsistent boundaries
        }
        // All incoming full frames remain alive during the entire island;
        // all outgoing full pictures are allocated up front. Add a complete
        // stripe frontier and round UP in full-frame equivalents. Existing
        // kernel scratch / recycle pool / external inputs remain charged by
        // the surrounding render planner.
        let bounded=before.saturating_add(exits.len())
            .saturating_add(local_peak.saturating_mul(rows).div_ceil(h));
        if !exits.is_empty()&&bounded<full_peak{
            steps.push(Step::Tile{range:start..end,exits,uses:local_uses});
            peak=peak.max(bounded);
            any_tiles=true;
        }else{
            steps.extend((start..end).map(Step::Full));
            peak=peak.max(full_peak);
        }
        start=end;
    }
    if !any_tiles||peak>=full_frontier{return None}
    Some(Plan{steps,rows,peak})
}

pub(super) fn render<'a>(g:&'a Program,plan:&Plan<'a>,source:&Frame,mask:Option<&Frame>,
    external:Option<&Pictures>,t:f64,fitted_sample:Option<f64>,insert_texture:Option<&Frame>,seed:u64)->Result<Frame,String>{
    let mut remaining=counts(g);
    let mut full=HashMap::new();
    for step in &plan.steps{
        crate::guard::check();
        match step{
            Step::Full(i)=>{
                if let Some(f)=evaluate_node(&g.plan[*i],&mut remaining,&mut full,&g.output,
                    source,mask,external,t,fitted_sample,insert_texture,seed,true)?{return Ok(f)}
            }
            Step::Tile{range,exits,uses}=>{
                let nodes=&g.plan[range.clone()];
                let out=tiles::render_outputs(nodes,uses.clone(),exits,source,mask,external,
                    Some(&full),t,plan.rows)?;
                // Apply full-graph edge counts ONLY once, after all rows.
                // External boundary pictures were borrowed during each row,
                // and now can return to the normal bounded recycle pool.
                for n in nodes{
                    for d in n.inputs.values(){
                        let left=remaining.get_mut(d.as_str()).ok_or("missing island edge")?;
                        *left=left.checked_sub(1).ok_or("invalid island edge lifetime")?;
                        if *left==0{if let Some(f)=full.remove(d.as_str()){crate::effects::recycle(f.d);}}
                    }
                }
                full.extend(out);
            }
        }
    }
    full.remove(g.output.as_str()).ok_or_else(||format!("output node '{}' did not run",g.output))
}

#[cfg(test)]
mod tests{
    use super::*;
    use crate::vfx_graph::{parse_graph,validate,evaluate};
    use serde_json::{json,Value};
    use std::sync::Arc;
    fn fanout(nodes:&mut Vec<Value>,prefix:&str,count:usize)->(String,String){
        let leaves:Vec<_>=(0..count).map(|i|{
            let id=format!("{prefix}_p{i}");
            nodes.push(json!({"id":id,"type":"solid","params":{"color":[i as f32/5.-0.3,0.5,1.3,0.2+i as f32/20.]}}));
            id
        }).collect();
        let mut reduce=|branch:&str,mode:&str|{
            let mut current=leaves.clone();let mut n=0;
            while current.len()>1{
                let mut next=Vec::new();
                for pair in current.chunks(2){
                    let id=format!("{prefix}_{branch}_{n}");n+=1;
                    nodes.push(json!({"id":id,"type":"blend","inputs":{"a":pair[0],"b":pair[1]},"params":{"mode":mode,"opacity":0.7}}));
                    next.push(id);
                }
                current=next;
            }
            current.pop().unwrap()
        };
        (reduce("a","normal"),reduce("b","screen"))
    }
    fn graph()->Value{
        let mut n=vec![json!({"id":"x","type":"input"}),json!({"id":"y","type":"input"})];
        let (a,b)=fanout(&mut n,"front",8);
        n.extend([
            json!({"id":"m","type":"mask_apply","inputs":{"source":a,"mask":b},"params":{"channel":"alpha"}}),
            json!({"id":"glow","type":"bloom","inputs":{"source":"m"},"params":{"levels":3,"threshold":0.15}}),
        ]);
        let (c,d)=fanout(&mut n,"back",8);
        n.extend([
            json!({"id":"c","type":"blend","inputs":{"a":c,"b":"glow"},"params":{"mode":"normal","opacity":0.6}}),
            json!({"id":"d","type":"mask_apply","inputs":{"source":"c","mask":d},"params":{"channel":"luma"}}),
            json!({"id":"e","type":"blend","inputs":{"a":"d","b":a},"params":{"mode":"normal","opacity":0.4}}),
            json!({"id":"f","type":"alpha_composite","inputs":{"backdrop":"e","source":"x"},"params":{"op":"source_atop","source_opacity":0.2}}),
            json!({"id":"g","type":"mask_apply","inputs":{"source":"f","mask":"y"},"params":{"channel":"red"}}),
            // Global alpha-only decision must see all rows, including an
            // isolated nonzero RGB texel in the named input at the bottom.
            json!({"id":"out","type":"mask_apply","inputs":{"source":"g","mask":"x"},"params":{"channel":"auto"}}),
        ]);
        json!({"nodes":n,"output":"out"})
    }
    fn picture(w:usize,h:usize)->Frame{
        let mut f=Frame::new(w,h);
        for (i,p) in f.d.chunks_exact_mut(4).enumerate(){
            p[3]=((i%11) as f32)/10.;
        }
        f.d[4*(w*h-1)]=1.4;
        f.d[4*(w*h-1)+3]=0.8;
        f
    }
    fn bits(f:&Frame)->Vec<u32>{f.d.iter().map(|p|p.to_bits()).collect()}
    #[test]
    fn mixed_islands_preserve_fanout_multi_exit_full_barriers_and_named_aliases(){
        let parsed=parse_graph(&graph()).unwrap();
        let _=validate(&parsed).unwrap();
        // Authored topological order deliberately exposes two separate
        // islands with a prior branch retained across a spatial operator.
        let mut uses=HashMap::from([(parsed.output.clone(),1usize)]);
        for n in &parsed.nodes{for d in n.inputs.values(){*uses.entry(d.clone()).or_default()+=1;}}
        let authored=Program{plan:parsed.nodes.clone(),uses,output:parsed.output.clone()};
        let optimized=Program::compile(&parsed,&validate(&parsed).unwrap()).unwrap();
        for (w,h) in [(9,19),(17,23),(1,19)]{
            let source=picture(w,h);let ext=Arc::new(picture(w,h));
            let external=Pictures::from([("x".into(),ext.clone()),("y".into(),ext.clone())]);
            for g in [&authored,&optimized]{
                let p=plan_rows(g,h,2,g.live_frames()).expect("broad mixed graph");
                assert!(p.peak_frames()<g.live_frames());
                if std::ptr::eq(g,&authored){
                    let exits:Vec<_>=p.steps.iter().filter_map(|s|match s{Step::Tile{exits,..}=>Some(exits.len()),_=>None}).collect();
                    assert!(exits.len()>=2&&exits.iter().any(|n|*n>=2),"{exits:?}");
                }
                for (current,managed) in [(false,false),(true,false),(true,true)]{
                    let _q=crate::quality::enter_frame(current,h,managed,0);
                    let a=evaluate(&g.plan,counts(g),&g.output,&source,None,Some(&external),0.51,None,None,7,true).unwrap();
                    let b=render(g,&p,&source,None,Some(&external),0.51,None,None,7).unwrap();
                    assert_eq!(bits(&a),bits(&b),"mixed graph {w}x{h}, current={current}, managed={managed}");
                }
            }
            assert_eq!(bits(&source),bits(&picture(w,h)));
            assert_eq!(bits(&ext),bits(&picture(w,h)));
        }
    }
    #[test]
    fn solver_barriers_keep_their_entire_weighted_scratch_after_tiling(){
        let mut nodes=Vec::new();
        let (a,b)=fanout(&mut nodes,"solver",64);
        nodes.push(json!({"id":"out","type":"closed_form_matte","inputs":{"source":a,"trimap":b}}));
        let parsed=parse_graph(&json!({"nodes":nodes,"output":"out"})).unwrap();
        validate(&parsed).unwrap();
        let mut uses=HashMap::from([(parsed.output.clone(),1usize)]);
        for n in &parsed.nodes{for d in n.inputs.values(){*uses.entry(d.clone()).or_default()+=1;}}
        let g=Program{plan:parsed.nodes.clone(),uses,output:parsed.output.clone()};
        let p=plan_rows(&g,2160,17,g.live_frames()).expect("tile broad branch with a full solver boundary");
        // Two materialized solver inputs, output and all sixteen explicitly
        // charged solver workspace images. No fractional solver allocation.
        assert_eq!(p.peak_frames(),2+1+node_scratch_frames("closed_form_matte"));
        assert!(matches!(p.steps.last(),Some(Step::Full(_))));
    }
    #[test]
    fn no_smaller_admission_for_temporal_or_unhelpful_plan(){
        let mut graph=graph();
        graph["nodes"].as_array_mut().unwrap().push(json!({"id":"shutter","type":"exposure","inputs":{"source":"out"},"params":{"samples":2}}));
        graph["output"]=json!("shutter");
        let p=parse_graph(&graph).unwrap();
        let g=Program::compile(&p,&validate(&p).unwrap()).unwrap();
        assert!(plan_rows(&g,1080,34,g.live_frames()).is_none());
        let v=json!({"nodes":[
            {"id":"a","type":"solid"},{"id":"b","type":"transform","inputs":{"source":"a"}},
            {"id":"out","type":"blend","inputs":{"a":"b","b":"__frame__"}}
        ],"output":"out"});
        let p=parse_graph(&v).unwrap();let g=Program::compile(&p,&validate(&p).unwrap()).unwrap();
        assert!(plan_rows(&g,1080,34,g.live_frames()).is_none());
    }
}
