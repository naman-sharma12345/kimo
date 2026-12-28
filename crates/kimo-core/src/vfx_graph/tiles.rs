//! A row-tiled backend for a proven pixel-local VFX DAG. Source and named
//! pictures are borrowed as contiguous row slices; intermediate images only
//! cover the current tile. The existing compositor kernels are shared with
//! full-frame execution, including its straight-RGBA and HDR semantics.
//! Spatial sampling, generated coordinates, exposure integration and
//! globally classified auto mattes are explicit full-frame boundaries.
use super::{alpha_composite, blend, gen_solid, inputs::Pictures, mask_apply, program::Program, Frame, GNode,
    HashMap, PictureView, MASK_CLIP, SOURCE_FRAME};

const TILE_PIXELS:usize=64*1024; // 1 MiB RGBA32F target per intermediate
const MIN_CANVAS:usize=128*1024;
const MIN_FRONTIER:usize=4;

/// Dependency contract for graph execution. Only proven pixel-local
/// kernels use cropped rows today. All other contracts materialize full
/// pictures: coordinate-aware generators need full canvas/origin; bounded
/// neighborhoods need actual halo propagation; arbitrary maps need source
/// regions; global reductions and temporal/stateful nodes need their domain.
#[derive(Debug,Clone,Copy,PartialEq,Eq)]
pub(super) enum Domain { Pixel, Canvas, Neighborhood, Mapped, Global, Temporal }
pub(super) fn domain(n:&GNode)->Domain{
    match n.kind.as_str(){
        "input"|"solid"|"mask_clip"|"blend"|"alpha_composite"=>Domain::Pixel,
        "mask_apply" if matches!(n.params.get("channel").and_then(|v|v.as_str()),
            Some("alpha"|"red"|"green"|"blue"|"luma"))=>Domain::Pixel,
        "field"|"gradient"|"shape"|"atmosphere"|"volume_scatter"=>Domain::Canvas,
        "qualifier"|"edge_extend"=>Domain::Neighborhood,
        "transform"|"affine"|"repeater"|"displace"|"projective_roto_matte"=>Domain::Mapped,
        "exposure"|"particles"|"effect"=>Domain::Temporal,
        _=>Domain::Global,
    }
}
pub(super) fn local(plan:&[GNode])->bool{plan.iter().all(|n|domain(n)==Domain::Pixel)}

pub(super) fn row_budget(w:usize,h:usize)->Option<usize>{
    if w==0||h==0||w.saturating_mul(h)<MIN_CANVAS{return None}
    let rows=(TILE_PIXELS/w).max(1).min(h);
    (rows<h).then_some(rows)
}
pub(super) fn enabled()->bool{
    !std::env::var_os("KIMO_VFX_TILES").is_some_and(|v|v=="off")
}
/// One immutable-plan eligibility and tile size decision for admission and
/// rendering. This avoids overhead on small pictures or narrow DAGs; it also
/// retains the full-frame reference for spatial/non-local operators.
/// KIMO_VFX_TILES=off is the diagnostic exact-reference path.
pub(super) fn rows_for(plan:&[GNode],frontier:usize,w:usize,h:usize)->Option<usize>{
    if !enabled(){return None}
    eligible_rows(plan,frontier,w,h)
}
fn eligible_rows(plan:&[GNode],frontier:usize,w:usize,h:usize)->Option<usize>{
    if frontier<MIN_FRONTIER||!local(plan){return None}
    row_budget(w,h)
}

fn row_view(f:&Frame,w:usize,h:usize,lo:usize,hi:usize)->PictureView<'_>{
    PictureView{w,h,d:&f.d[lo..hi]}
}
fn layout(f:&Frame,w:usize,h:usize,len:usize)->Result<(),String>{
    if (f.w,f.h)!=(w,h)||f.d.len()!=len{return Err("tile graph input size mismatch".into())}
    Ok(())
}

/// The caller admitted the exact tile frontier. If a checked parameter or
/// input fails, return the error; never surprise the admission logic by
/// retrying this graph with larger full-frame allocations.
pub(super) fn render(g:&Program,source:&Frame,mask:Option<&Frame>,external:Option<&Pictures>,t:f64,rows:usize)->Result<Frame,String>{
    if g.plan.last().is_some_and(|n|n.kind=="input"){
        let f=external.and_then(|m|m.get(&g.output)).ok_or_else(||format!("unbound graph input '{}'",g.output))?;
        layout(f,source.w,source.h,source.d.len())?;
        return Ok(f.clone_using_pool())
    }
    let mut out=render_outputs(&g.plan,g.uses.iter().map(|(k,v)|(k.as_str(),*v)).collect(),
        &[g.output.as_str()],source,mask,external,None,t,rows)?;
    out.remove(g.output.as_str()).ok_or_else(||format!("output node '{}' did not run",g.output))
}

/// Produce each full picture needed by a later segment. Prior full-frame
/// results are borrowed exactly like named inputs; all local pictures and
/// last-use reuse are confined to the current stripe.
pub(super) fn render_outputs<'a>(
    plan:&'a [GNode],uses:HashMap<&'a str,usize>,exits:&[&'a str],
    source:&Frame,mask:Option<&Frame>,external:Option<&Pictures>,
    prior:Option<&HashMap<&'a str,Frame>>,t:f64,rows:usize
)->Result<HashMap<&'a str,Frame>,String>{
    let (w,h)=(source.w,source.h);
    let stride=w.checked_mul(4).ok_or("tile row size overflow")?;
    let len=stride.checked_mul(h).ok_or("tile image size overflow")?;
    if w==0||h==0||rows==0||!local(plan)||exits.is_empty(){return Err("invalid pixel-local tile plan".into())}
    layout(source,w,h,len)?;
    if let Some(f)=mask{layout(f,w,h,len)?;}
    // All named inputs are resolved before graph execution. Check even the
    // names whose input node was in an earlier island.
    if let Some(frames)=external{
        for f in frames.values(){layout(f,w,h,len)?;}
    }
    if let Some(frames)=prior{
        for f in frames.values(){layout(f,w,h,len)?;}
    }
    for n in plan.iter().filter(|n|n.kind=="input"){
        if !external.is_some_and(|m|m.contains_key(&n.id)){
            return Err(format!("unbound graph input '{}'",n.id));
        }
    }
    let mut outputs:HashMap<_,_>=exits.iter().map(|&id|(id,Frame::new(w,h))).collect();
    let mut y=0usize;
    while y<h{
        crate::guard::check();
        let th=rows.min(h-y);
        let lo=y*stride;let hi=(y+th)*stride;
        let src=row_view(source,w,th,lo,hi);let mask_tile=mask.map(|m|row_view(m,w,th,lo,hi));
        let mut tiles=eval_local(plan,uses.clone(),src,mask_tile,external,prior,lo,hi,t)?;
        for &id in exits{
            let tile=tiles.remove(id).ok_or_else(||format!("materialized node '{id}' did not run"))?;
            outputs.get_mut(id).unwrap().d[lo..hi].copy_from_slice(&tile.d);
            crate::effects::recycle(tile.d);
        }
        // Every surviving local intermediate must have an exit consumer;
        // retaining other buffers would violate the compiled frontier.
        if !tiles.is_empty(){return Err("unexpected retained tile intermediates".into())}
        y+=th;
    }
    Ok(outputs)
}

fn eval_local<'a>(plan:&'a [GNode],mut uses:HashMap<&'a str,usize>,
    source:PictureView<'_>,mask:Option<PictureView<'_>>,external:Option<&Pictures>,
    prior:Option<&HashMap<&'a str,Frame>>,lo:usize,hi:usize,t:f64
)->Result<HashMap<&'a str,Frame>,String>{
    let mut bufs:HashMap<&str,Frame>=HashMap::new();
    let external_view=|id:&str|prior.and_then(|m|m.get(id))
        .or_else(||external.and_then(|m|m.get(id)).map(|f|f.as_ref()))
        .map(|f|PictureView{w:source.w,h:source.h,d:&f.d[lo..hi]});
    for n in plan{
        crate::guard::check();
        if n.kind=="input"{continue;}
        let target=|port:&str|n.inputs.get(port).map(String::as_str).ok_or_else(||format!("node '{}': missing input '{port}'",n.id));
        // Exactly the full executor's ownership rule: a repeated edge and a
        // later consumer both prevent destructive use. Named inputs are
        // never owned here; only a tile-length output can be borrowed/copied.
        let reusable=match n.kind.as_str(){"blend"=>Some("a"),"alpha_composite"=>Some("backdrop"),"mask_apply"=>Some("source"),_=>None}
            .and_then(|port|target(port).ok()).filter(|id|uses.get(*id)==Some(&1)).and_then(|id|bufs.remove(id));
        let input=|port:&str|->Result<PictureView<'_>,String>{
            let id=target(port)?;
            match id{
                SOURCE_FRAME=>Ok(source),
                MASK_CLIP=>mask.ok_or_else(||format!("node '{}': no mask_clip_id set",n.id)),
                _=>bufs.get(id).map(PictureView::from).or_else(||external_view(id)).ok_or_else(||format!("node '{}': input '{id}' not computed",n.id)),
            }
        };
        let out=match n.kind.as_str(){
            "solid"=>gen_solid(source.w,source.h,&n.params,t)?,
            "mask_clip"=>mask.ok_or_else(||format!("node '{}' (mask_clip): no strings.mask_clip_id set on this add_vfx_graph call",n.id))?.owned(),
            "blend"=>{
                let b=input("b")?;let a=match reusable{Some(f)=>f,None=>input("a")?.owned()};
                blend(a,b,&n.params,t)?
            },
            "alpha_composite"=>{
                let src=input("source")?;
                let dst=match reusable{Some(f)=>f,None=>input("backdrop")?.owned()};
                alpha_composite::apply_view(dst,src,&n.params,t,false)?
            },
            "mask_apply"=>{
                let m=input("mask")?;let a=match reusable{Some(f)=>f,None=>input("source")?.owned()};
                mask_apply(a,m,&n.params,t)?
            },
            _=>return Err(format!("node '{}': non-local operation in tile plan",n.id)),
        };
        for dep in n.inputs.values(){
            let remaining=uses.get_mut(dep.as_str()).ok_or("invalid compiled tile edge")?;
            *remaining-=1;
            if *remaining==0{if let Some(f)=bufs.remove(dep.as_str()){crate::effects::recycle(f.d);}}
        }
        bufs.insert(n.id.as_str(),out);
    }
    Ok(bufs)
}

#[cfg(test)]
mod tests{
    use super::*;
    use crate::vfx_graph::{parse_graph,validate,evaluate};
    use serde_json::json;
    use std::sync::Arc;
    fn picture(w:usize,h:usize,seed:u32)->Frame{
        let mut f=Frame::new(w,h);let mut k=seed;
        for (i,p) in f.d.chunks_exact_mut(4).enumerate(){
            for c in 0..4{k=k.wrapping_mul(1664525).wrapping_add(1013904223);let v=(k>>8) as f32/16777216.;
                p[c]=if c==3{match i%9{0=>0.,1=>1.,_=>v}}else{v*2.2-0.4};}
        }
        f
    }
    fn bits(f:&Frame)->Vec<u32>{f.d.iter().map(|p|p.to_bits()).collect()}
    fn plan(mode:&str,channel:&str)->Program{
        let g=parse_graph(&json!({"nodes":[
            {"id":"x","type":"input"},{"id":"y","type":"input"},
            {"id":"a","type":"solid","params":{"color":[0.6,0.2,0.8,0.37]}},
            {"id":"mc","type":"mask_clip"},
            {"id":"same","type":"blend","inputs":{"a":"a","b":"a"},"params":{"mode":mode,"opacity":0.45}},
            {"id":"m1","type":"mask_apply","inputs":{"source":"same","mask":"mc"},"params":{"channel":channel}},
            {"id":"m2","type":"mask_apply","inputs":{"source":"same","mask":"x"},"params":{"channel":channel,"invert":1}},
            {"id":"join","type":"blend","inputs":{"a":"m1","b":"m2"},"params":{"mode":mode,"opacity":{"base":0.4,"keys":[{"t":0,"v":0.3},{"t":1,"v":0.9}]}}},
            {"id":"ext","type":"blend","inputs":{"a":"x","b":"y"},"params":{"mode":mode,"opacity":0.62}},
            {"id":"s","type":"blend","inputs":{"a":"__frame__","b":"ext"},"params":{"mode":mode}},
            {"id":"out","type":"blend","inputs":{"a":"join","b":"s"},"params":{"mode":mode,"opacity":0.74}},
            // A dead spatial branch must not disqualify reachable local work.
            {"id":"dead","type":"transform","inputs":{"source":"__frame__"},"params":{"x":3}}
        ],"output":"out"})).unwrap();
        Program::compile(&g,&validate(&g).unwrap()).unwrap()
    }
    #[test]
    fn tiles_match_full_graph_bits_for_aliases_fanout_hdr_and_odd_edges(){
        for (w,h) in [(1,9),(9,1),(17,19)]{
            let source=picture(w,h,1);let mask=picture(w,h,2);let ext=Arc::new(picture(w,h,3));
            let external=Pictures::from([("x".into(),ext.clone()),("y".into(),ext.clone())]);
            let src_bits=bits(&source);let mask_bits=bits(&mask);let ext_bits=bits(&ext);
            for (current,managed) in [(false,false),(true,false),(true,true)]{
                let _q=crate::quality::enter_frame(current,h,managed,0);
                for mode in crate::render::BLEND_MODES{
                    for channel in ["alpha","red","green","blue","luma"]{
                        let g=plan(mode,channel);assert!(local(&g.plan));
                        let a=evaluate(&g.plan,g.uses.iter().map(|(k,v)|(k.as_str(),*v)).collect(),&g.output,
                            &source,Some(&mask),Some(&external),0.41,None,None,7,true).unwrap();
                        let expect=bits(&a);
                        for rows in [1,3,h]{
                            let b=render(&g,&source,Some(&mask),Some(&external),0.41,rows).unwrap();
                            assert_eq!(bits(&b),expect,"{w}x{h}, rows {rows}, mode {mode}, matte {channel}, current {current}, managed {managed}");
                        }
                    }
                }
            }
            assert_eq!(bits(&source),src_bits);assert_eq!(bits(&mask),mask_bits);assert_eq!(bits(&ext),ext_bits);
        }
    }
    #[test]
    fn porter_duff_stripes_match_every_full_operator_and_working_space(){
        for (w,h) in [(1,11),(13,17),(11,1)]{
            let source=picture(w,h,1);let ext=Arc::new(picture(w,h,2));
            let external=Pictures::from([("x".into(),ext.clone()),("y".into(),ext.clone())]);
            for (current,managed) in [(false,false),(true,false),(true,true)]{
                let _q=crate::quality::enter_frame(current,h,managed,3);
                for op in ["clear","source","destination","source_over","destination_over","source_in","destination_in",
                    "source_out","destination_out","source_atop","destination_atop","xor"]{
                    for space in ["native","linear"]{
                        let g=parse_graph(&json!({"nodes":[
                            {"id":"x","type":"input"},{"id":"y","type":"input"},
                            {"id":"a","type":"alpha_composite","inputs":{"backdrop":"x","source":"y"},"params":{"op":op,"space":space}},
                            {"id":"b","type":"alpha_composite","inputs":{"backdrop":"a","source":"a"},"params":{"op":op,"space":space,"source_opacity":0.76}},
                            {"id":"out","type":"alpha_composite","inputs":{"backdrop":"__frame__","source":"b"},"params":{"op":op,"space":space,
                               "source_opacity":{"base":0.5,"keys":[{"t":0,"v":0.2},{"t":1,"v":0.8}]}}}
                        ],"output":"out"})).unwrap();
                        let p=Program::compile(&g,&validate(&g).unwrap()).unwrap();
                        let full=evaluate(&p.plan,p.uses.iter().map(|(k,v)|(k.as_str(),*v)).collect(),&p.output,&source,None,Some(&external),0.41,None,None,7,true).unwrap();
                        let tiled=render(&p,&source,None,Some(&external),0.41,3).unwrap();
                        assert_eq!(bits(&full),bits(&tiled),"{w}x{h} {op} {space} current={current} managed={managed}");
                    }
                }
            }
        }
    }
    #[test]
    fn tile_eligibility_never_treats_global_mask_or_spatial_or_shutter_as_local(){
        let local=plan("normal","alpha");
        assert_eq!(eligible_rows(&local.plan,12,1920,1080),Some(34));
        assert_eq!(eligible_rows(&local.plan,12,384,216),None);
        assert_eq!(eligible_rows(&local.plan,3,1920,1080),None);
        assert_eq!(eligible_rows(&plan("normal","auto").plan,12,1920,1080),None);
        for (kind,inputs,params) in [("transform",json!({"source":"__frame__"}),json!({"x":3})),
                                    ("exposure",json!({"source":"__frame__"}),json!({"samples":2})),
                                    ("effect",json!({"source":"__frame__"}),json!({"effect_kind":"blur"}))]{
            let g=parse_graph(&json!({"nodes":[{"id":"out","type":kind,"inputs":inputs,"params":params}],"output":"out"})).unwrap();
            let p=Program::compile(&g,&validate(&g).unwrap()).unwrap();
            assert_eq!(eligible_rows(&p.plan,12,1920,1080),None);
        }
    }
}
