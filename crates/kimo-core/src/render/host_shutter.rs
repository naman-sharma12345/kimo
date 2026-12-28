//! Explicit whole-composition exposure on a strictly admitted high-rate shot.
//! The original project and ordinary per-layer/graph shutter paths do not
//! change. Source adapters must prove every actual independent input sample.
use super::{Cache,Frame,Project,Clip,Source};
use crate::keyframe::{Ease,Prop};
use serde::{Deserialize,Serialize};
use serde_json::{json,Value};
use std::collections::{BTreeMap,BTreeSet};

mod media;
pub(crate) use media::Media;

const MAX_INDEX:usize=1_000_000;
const MAX_EVALUATIONS:usize=4096;
const MAX_CLIPS:usize=64;
const MAX_NODES:usize=32;

#[derive(Clone,Copy,Debug,PartialEq,Eq,Serialize,Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Rate {pub(crate) num:u32,pub(crate) den:u32}
impl Rate{
    fn fps(self)->f64{f64::from(self.num)/f64::from(self.den)}
    fn canonical(self)->Result<Self,String>{
        if self.num==0||self.den==0||crate::sequence::rate::rational(self.fps())? != (self.num,self.den){
            return Err("host_shutter requires a reduced supported exact rational rate".into());
        }
        Ok(self)
    }
    fn project(p:&Project)->Result<Self,String>{
        let (num,den)=crate::sequence::rate::rational(p.fps)?;
        let rate=Self{num,den};
        if p.fps!=rate.fps(){return Err("host_shutter project fps is not the exact supported rational projection".into())}
        Ok(rate)
    }
    fn edge(self,t:f64)->Result<usize,String>{
        let raw=t*f64::from(self.num)/f64::from(self.den);
        let n=raw.round();
        let tol=(16.*f64::EPSILON*raw.abs().max(1.)).clamp(1e-9,0.00001);
        if !raw.is_finite()||n<0.||n>MAX_INDEX as f64||(raw-n).abs()>tol{
            return Err("host_shutter requires zero-origin native picture-lattice clip edges".into());
        }
        Ok(n as usize)
    }
}
#[derive(Clone,Copy,Debug,Deserialize,Serialize)]
#[serde(rename_all="snake_case")]
enum Curve {Box,Triangle}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {output_rate:Rate,open_cells:usize,length_cells:usize,curve:Curve}
#[derive(Clone,Copy,Debug)]
pub(crate) struct Sample {pub(crate) ordinal:usize,pub(crate) time:f64,n:u32,d:u32}
impl Sample {
    fn weight(self)->f64{f64::from(self.n)/f64::from(self.d)}
    fn record(self,rate:Rate)->Value{
        json!({"native_ordinal":self.ordinal,"time_seconds":self.time,
            "time_rational":{"num":(2*self.ordinal+1) as u64*u64::from(rate.den),"den":2*u64::from(rate.num)},
            "weight":{"num":self.n,"den":self.d}})
    }
}
#[derive(Debug)]
pub(crate) struct Plan {
    pub(crate) project_rate:Rate,pub(crate) output_rate:Rate,
    factor:usize,open:usize,length:usize,curve:Curve,weights:Vec<(u32,u32)>,
    first:usize,count:usize,
}
impl Plan{
    pub(crate) fn parse(p:&Project,raw:&Value,first:usize,count:usize)->Result<Self,String>{
        let r:Request=serde_json::from_value(raw.clone()).map_err(|e|format!("host_shutter: {e}"))?;
        let project_rate=Rate::project(p)?;
        let output_rate=r.output_rate.canonical()?;
        let (n,d)=(u64::from(project_rate.num)*u64::from(output_rate.den),u64::from(project_rate.den)*u64::from(output_rate.num));
        if n%d!=0||!(2..=8).contains(&(n/d)){return Err("host_shutter project rate must be an exact integer 2..8 times output rate".into())}
        let factor=(n/d) as usize;
        if r.length_cells<2||r.open_cells.checked_add(r.length_cells).is_none_or(|x|x>factor){
            return Err("host_shutter needs 2..8 cells, entirely inside each output frame".into());
        }
        if count==0||count.checked_mul(r.length_cells).is_none_or(|n|n>MAX_EVALUATIONS)||
            first.checked_add(count).and_then(|n|n.checked_mul(factor)).is_none_or(|n|n>MAX_INDEX){
            return Err("host_shutter native ordinal or evaluation bound exceeded".into());
        }
        // Integer midpoint triangle weights, normalized exactly before f64
        // projection. Box weights are equal. No silent fallback curve.
        let w:Vec<u32>=(0..r.length_cells).map(|j|{
            match r.curve{Curve::Box=>1,Curve::Triangle=>r.length_cells.min((2*j+1).min(2*r.length_cells-(2*j+1))) as u32}
        }).collect();
        let den=w.iter().sum();
        let plan=Self{project_rate,output_rate,factor,open:r.open_cells,length:r.length_cells,curve:r.curve,
            weights:w.into_iter().map(|n|(n,den)).collect(),first,count};
        validate_project(p,&plan)?;
        Ok(plan)
    }
    pub(crate) fn fps(&self)->f64{self.output_rate.fps()}
    pub(crate) fn time(&self,i:usize)->f64{i as f64*f64::from(self.output_rate.den)/f64::from(self.output_rate.num)}
    pub(crate) fn samples(&self,i:usize)->Result<Vec<Sample>,String>{
        if !(self.first..self.first+self.count).contains(&i){return Err("host_shutter output ordinal outside admitted plan".into())}
        Ok(self.weights.iter().enumerate().map(|(j,&(n,d))|{
            let ordinal=i*self.factor+self.open+j;
            let time=(2*ordinal+1) as f64*f64::from(self.project_rate.den)/(2.*f64::from(self.project_rate.num));
            Sample{ordinal,time,n,d}
        }).collect())
    }
    pub(crate) fn metadata(&self)->Value{json!({
        "version":"exact_host_grid_v1","project_rate":self.project_rate,"output_rate":self.output_rate,
        "sample_grid_factor":self.factor,"open_cells":self.open,"length_cells":self.length,
        "angle_degrees":360.*self.length as f64/self.factor as f64,"curve":self.curve,
        "source_clock":"native project-grid cell midpoints","integration":"ordered f64 sum of already-associated scene-linear RGBA; float32 once",
        "scope":"audited procedural and exact declared-linear RGB16 native MOV shot; no media reconstruction, layer/graph shutter or temporal effects"
    })}
    pub(crate) fn frame_metadata(&self,i:usize,media:Option<&Media>)->Result<Value,String>{
        let mut rows=Vec::new();
        for s in self.samples(i)? {
            let mut row=s.record(self.project_rate);
            if let Some(media)=media{row["media_inputs"]=media.sample_metadata(self.project_rate,s)?;}
            rows.push(row);
        }
        Ok(json!(rows))
    }
}
pub(crate) fn project_sha(p:&Project)->Result<String,String>{
    struct Sink(crate::deps::Sha256);
    impl std::io::Write for Sink {
        fn write(&mut self,b:&[u8])->std::io::Result<usize>{crate::guard::check();self.0.update(b);Ok(b.len())}
        fn flush(&mut self)->std::io::Result<()>{Ok(())}
    }
    let mut sink=Sink(crate::deps::Sha256::new());
    serde_json::to_writer(&mut sink,p).map_err(|e|bad(&e.to_string()))?;
    serde_json::to_writer(&mut sink,&p.base_dir).map_err(|e|bad(&e.to_string()))?;
    Ok(sink.0.finish_hex())
}
fn bad(msg:&str)->String{format!("host_shutter: {msg}")}
fn finite_prop(q:&Prop,lo:f64,hi:f64)->bool{
    let within=|x:f64|x.is_finite()&&(lo..=hi).contains(&x);
    within(q.base)&&q.expr.is_empty()&&q.keys.len()<=4096&&
        q.keys.windows(2).all(|w|w[0].t<w[1].t)&&q.keys.iter().all(|k|
            k.t.is_finite()&&within(k.v)&&matches!(k.ease,Ease::Linear|Ease::Hold)
            &&k.bez.is_none()&&k.out.is_none()&&k.inn.is_none())
}
fn ordinary_prop(key:&str,q:&Prop)->bool{
    match key{
        "opacity"|"fill_alpha"|"color_alpha"|"color2_alpha"|"reveal"=>finite_prop(q,0.,1.),
        "x"|"y"=>finite_prop(q,-100_000.,100_000.),
        "scale"=>finite_prop(q,0.0001,1000.),
        "rotation"|"gradient_angle"=>finite_prop(q,-360_000.,360_000.),
        "gradient_radial"=>q.keys.is_empty()&&q.expr.is_empty()&&[0.,1.].contains(&q.base),
        "fit"|"input_gamut"|"input_transfer"=>q.keys.is_empty()&&q.expr.is_empty()&&q.base==0.,
        _=>false
    }
}
fn color(c:&[f64;3])->bool{c.iter().all(|x|x.is_finite()&&(0. ..=1.).contains(x))}
fn source(p:&Project,c:&Clip,rate:Rate)->bool{
    match &c.source{
        Source::Media{asset}=>{
            let Some(a)=p.assets.get(asset)else{return false};
            let explicit=|key:&str|c.props.get(key).is_some_and(|q|ordinary_prop(key,q));
            asset.len()<=128&&a.width==p.width&&a.height==p.height&&a.fps==rate.fps()&&
                explicit("input_gamut")&&explicit("input_transfer")&&
                p.editorial.pinned_media.get(asset).is_some_and(|pin|pin.extension=="mov")
        },
        Source::Solid{color:v}=>color(v),
        Source::Gradient{c1,c2}=>color(c1)&&color(c2),
        Source::Shape{shape,width,height,fill,stroke_width,stroke_color,sides,corner_radius}=>{
            matches!(shape.as_str(),"rect"|"ellipse"|"polygon"|"line")&&color(fill)&&color(stroke_color)
            &&[*width,*height,*stroke_width,*corner_radius].into_iter().all(|x|x.is_finite()&&(0. ..=100_000.).contains(&x))
            &&*width>0.&&*height>0.&&*sides<=256
        },
        _=>false,
    }
}
fn only(v:&Value,keys:&[&str])->bool{
    v.as_object().is_some_and(|o|o.keys().all(|k|keys.contains(&k.as_str())))
}
// Deliberately smaller than general graph scheduling's pure-node vocabulary:
// only known picture inputs and scalar coverage masking. Named donors are
// effect-free in this first scope, eliminating recursive/fallback bindings.
fn graph<'a>(c:&Clip,clips:&BTreeMap<&str,&'a Clip>)->Result<(),String>{
    if c.effects.is_empty(){return Ok(())}
    if c.effects.len()!=1{return Err(bad("at most one audited coverage graph per clip"))}
    let e=&c.effects[0];
    if e.kind!="vfx_graph"||e.params.len()!=1||!e.params.get("mix").is_some_and(|q|finite_prop(q,0.,1.)){
        return Err(bad("unsupported effect or graph clock; use a native input/mask_apply graph"))
    }
    let raw=e.strings.get("graph").ok_or_else(||bad("graph JSON missing"))?;
    if raw.len()>256*1024{return Err(bad("graph JSON exceeds strict shot bound"))}
    let v:Value=serde_json::from_str(raw).map_err(|e|bad(&e.to_string()))?;
    if !only(&v,&["nodes","output"]){return Err(bad("unknown graph field"))}
    let nodes=v["nodes"].as_array().ok_or_else(||bad("graph nodes required"))?;
    if nodes.len()>MAX_NODES{return Err(bad("graph node count exceeds strict shot bound"))}
    let g=crate::vfx_graph::parse_graph(&v)?;
    crate::vfx_graph::validate(&g)?;
    let inputs:BTreeSet<_>=g.nodes.iter().filter(|n|n.kind=="input").map(|n|format!("input:{}",n.id)).collect();
    if !e.strings.keys().all(|k|k=="graph"||k=="hide_inputs"||inputs.contains(k))||
        (!inputs.is_empty()&&e.strings.get("hide_inputs").map(String::as_str)!=Some("1")){
        return Err(bad("unknown graph bindings or missing explicit hide_inputs"))
    }
    for n in nodes{
        if !only(n,&["id","type","inputs","params"]){return Err(bad("unknown graph node field"))}
    }
    for n in &g.nodes{
        if n.id.len()>128{return Err(bad("graph node id too long"))}
        match n.kind.as_str(){
            "input" if n.inputs.is_empty()&&only(&n.params,&[])=>{
                let id=e.strings.get(&format!("input:{}",n.id)).ok_or_else(||bad("missing graph input binding"))?;
                let donor=clips.get(id.as_str()).ok_or_else(||bad("missing graph input clip"))?;
                if id==&c.id||!donor.effects.is_empty(){return Err(bad("graph donor must be a distinct effect-free local clip"))}
            },
            "mask_apply" if n.inputs.len()==2&&n.inputs.contains_key("source")&&n.inputs.contains_key("mask")
                &&n.inputs.values().all(|s|s!=crate::vfx_graph::MASK_CLIP)&&only(&n.params,&["channel","invert"])
                &&matches!(n.params.get("channel").and_then(Value::as_str),Some("alpha"|"red"))
                &&n.params.get("invert").is_none_or(|v|v.as_f64().is_some_and(|x|[0.,1.].contains(&x)))=>{},
            _=>return Err(bad("unaudited graph node, port or parameter")),
        }
    }
    Ok(())
}
fn validate_project(p:&Project,plan:&Plan)->Result<(),String>{
    if !p.v10()||!p.color_pipeline.enabled||p.color_pipeline.is_reference_display_master()||
        p.hdr_tonemap||p.frame_blend_conform||p.auto_motion_blur!=0.{
        return Err(bad("requires current managed scene-linear project and project_set auto_motion_blur=0, no legacy tone map/frame blend"))
    }
    p.color_pipeline.validate()?;
    if !p.links.is_empty()||!p.expr_scripts.is_empty()||!p.hooks.is_empty()||!p.camera.is_empty()||
        p.comp3d.is_some()||!p.lights.is_empty()||!p.materials.is_empty()||!p.occluders.is_empty()||
        !p.grade_scopes.graphs.is_empty()||!p.grade_scopes.clip_bindings.is_empty()||!p.grade_scopes.groups.is_empty()||
        !p.grade_scopes.timeline.is_empty()||!p.editorial.sequences.is_empty()||
        !p.editorial.sequence_versions.is_empty()||!p.editorial.pinned_sequence_inputs.is_empty()||
        !p.editorial.av_links.is_empty()||!p.editorial.captions.is_empty()||!p.editorial.multicams.is_empty()||
        !p.editorial.cue_words.is_empty()||!p.editorial.group_origins.is_empty()||
        p.ocio_view_delivery.is_some()||p.display_finish.is_some() {
        return Err(bad("unsupported dynamic/graded/nested/display-delivery state in strict shot"));
    }
    let mut clips=BTreeMap::new();
    let mut tracks=BTreeSet::new();
    let mut media_count=0usize;
    let (start,end)=(plan.first*plan.factor,(plan.first+plan.count)*plan.factor);
    for t in &p.tracks{
        if t.id.is_empty()||t.id.len()>128||!tracks.insert(t.id.as_str())||t.muted||t.solo||t.id==super::ALONE_SRC_TRACK{
            return Err(bad("unsupported track visibility or duplicate ID"))
        }
        for c in &t.clips{
            crate::guard::check();
            if c.id.is_empty()||c.id.len()>128||clips.insert(c.id.as_str(),c.as_ref()).is_some()||clips.len()>MAX_CLIPS{
                return Err(bad("duplicate/oversized clip id or too many clips"))
            }
            let lo=plan.project_rate.edge(c.start)?;
            let hi=plan.project_rate.edge(c.start+c.duration)?;
            if lo>start||hi<end||hi<=lo{
                return Err(bad("all picture clips including graph donors must cover complete requested half-open shot; no cuts or missing handles"))
            }
            if matches!(&c.source,Source::Media{..}){media_count+=1;}
            if !source(p,c,plan.project_rate)||c.in_point!=0.||c.speed!=1.||c.speed_curve.is_some()||
                c.analytic_speed_curve.is_some()||c.time_remap.is_some()||!c.speed_blend.is_off()||
                !matches!(c.time_mode,crate::model::TimeMode::Normal)||c.reverse_picture.is_some()||
                c.mask.is_some()||c.grade_graph.is_some()||c.corners.is_some()||p.shutter_for(c)!=0.||
                !c.motion_blur.is_finite()||c.echo.is_some()||c.motion_path.is_some()||c.posterize_fps!=0.||
                c.text_fx.is_some()||c.transition_in.is_some()||c.parent.is_some()||c.blend!="normal"||
                !c.props.iter().all(|(k,q)|ordinary_prop(k,q)){
                return Err(bad("unsupported source/retime/temporal/transform/matte property; strict procedural or pinned exact RGB16 MOV shot"));
            }
        }
    }
    if clips.is_empty(){return Err(bad("empty shot"))}
    if media_count>16||media_count.checked_mul(plan.count).and_then(|n|n.checked_mul(plan.length)).is_none_or(|n|n>32768){
        return Err(bad("native source/sample binding count exceeds strict shot bound"));
    }
    for c in clips.values(){graph(c,&clips)?}
    Ok(())
}
/// Checked ordered associated-light integral. Never multiply source RGB
/// by its alpha twice (renderer has already associated it).
fn accumulate(acc:&mut[f64],f:&Frame,w:f64)->Result<(),String>{
    crate::color::frame::validate(f)?;
    if acc.len()!=f.d.len()||!w.is_finite()||w<0.{return Err(bad("invalid integration shape/weight"))}
    for (i,(dst,x)) in acc.iter_mut().zip(&f.d).enumerate(){
        if i%262144==0{crate::guard::check()}
        *dst+=f64::from(*x)*w;
    }
    Ok(())
}
fn finish(w:usize,h:usize,acc:Vec<f64>)->Result<Frame,String>{
    crate::resource_limits::reserve(acc.len().checked_mul(4).ok_or_else(||bad("final allocation overflow"))?)?;
    let mut f=Frame::try_new(w,h)?;
    if acc.len()!=f.d.len(){return Err(bad("integration shape mismatch"))}
    for (i,(d,x)) in f.d.iter_mut().zip(acc).enumerate(){
        if i%262144==0{crate::guard::check()}
        if !x.is_finite()||x.abs()>f64::from(f32::MAX){return Err(bad("integrated sample outside finite FLOAT32"))}
        // Only a representational rounding overshoot of an exact convex
        // coverage sum is possible; don't clamp signed/HDR color.
        *d=x as f32;
    }
    crate::color::frame::validate(&f)?;
    Ok(f)
}
pub(crate) fn render(p:&Project,plan:&Plan,index:usize,media:Option<&Media>)->Result<Frame,String>{
    let p=media.map_or(p,Media::project);
    let samples=plan.samples(index)?;
    let (w,h)=(p.width as usize,p.height as usize);
    let len=w.checked_mul(h).and_then(|x|x.checked_mul(4)).ok_or_else(||bad("canvas overflow"))?;
    let media_count=p.tracks.iter().flat_map(|t|t.clips.iter()).filter(|c|matches!(&c.source,Source::Media{..})).count();
    if media_count>0&&media.is_none(){return Err(bad("exact native media preparation missing"))}
    let plan_bytes=len.checked_mul(4).and_then(|x|x.checked_mul(super::frame_buffers(p).checked_add(3)?.checked_add(media_count)?.checked_add(usize::from(media_count>0))?))
        .ok_or_else(||bad("working-set overflow"))?;
    crate::resource_limits::reserve(plan_bytes)?;
    let mem=crate::guard::MemProfile::host();
    if mem.available.is_some_and(|m|m<plan_bytes){return Err(bad("serial exposure working set exceeds available host memory"))}
    let mut acc=vec![0f64;len];
    for s in samples{
        crate::guard::check();
        let cache=if let Some(media)=media{media.cache(plan,s)?}else{
            let mut cache=Cache::new();
            cache.temporal_scope=true;
            cache.independent_rate_scope=true;
            super::prepare_window(p,&mut cache,s.time,s.time,1,false,false)?;
            cache
        };
        let f=super::render_frame_opts(p,s.time,&cache,true)?;
        if f.w!=w||f.h!=h{return Err(bad("unexpected sample canvas"))}
        accumulate(&mut acc,&f,s.weight())?;
        // No retained sample images. Any renderer pool allocation remains
        // under the existing process budget.
        drop(f);drop(cache);
    }
    finish(w,h,acc)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::{dispatch,Session};
    #[test]
    fn associated_light_and_exact_clocks(){
        let mut a=[0f64;4];
        for d in [vec![-3.,4.,1.,0.],vec![1.,8.,2.,0.5]]{
            accumulate(&mut a,&Frame{w:1,h:1,d},0.5).unwrap();
        }
        assert_eq!(finish(1,1,a.to_vec()).unwrap().d,[-1.,6.,1.5,0.25]);
        assert!(Rate{num:96000,den:1001}.canonical().is_err());
        assert!(Rate{num:120000,den:1001}.canonical().is_ok());
        assert!(Rate{num:96,den:1}.edge(8.5/96.).is_err());
        assert_eq!(Rate{num:96,den:1}.edge(8./96.).unwrap(),8);
    }
    fn shot()->(Session,String,String){
        let mut s=Session::new();
        dispatch(&mut s,"project_set",&json!({"width":64,"height":32,"fps":96,"render_quality":"current","auto_motion_blur":0})).unwrap();
        s.project.color_pipeline.enabled=true;
        s.project.color_pipeline.working_gamut=0;
        let mut ids=vec![];
        for rgb in [[1.,1.,1.],[1.,0.,0.]]{
            let t=dispatch(&mut s,"add_track",&json!({})).unwrap()["track_id"].clone();
            ids.push(dispatch(&mut s,"add_clip",&json!({"track_id":t,"source_type":"solid","color":rgb,"start":8./96.,"duration":12./96.})).unwrap()["clip_id"].as_str().unwrap().to_owned());
        }
        let (matte,owner)=(ids[0].clone(),ids[1].clone());
        // Both coverage and owner opacity change at the actual cell midpoint.
        for (id,values) in [(&matte,[0.125,0.75]),(&owner,[0.75,0.5])]{
            let mut prop=Prop::new(values[0]);
            prop.set_key(0.,values[0],Ease::Hold);
            prop.set_key(1./96.,values[1],Ease::Hold);
            s.project.find_clip_mut(id).unwrap().props.insert("opacity".into(),prop);
        }
        dispatch(&mut s,"add_vfx_graph",&json!({"clip_id":owner,"mix":1,"fade":0,"hide_inputs":true,
            "clip_inputs":{"m":matte},"graph":{"nodes":[{"id":"m","type":"input"},
            {"id":"out","type":"mask_apply","inputs":{"source":"__frame__","mask":"m"},"params":{"channel":"alpha"}}],"output":"out"}})).unwrap();
        (s,matte,owner)
    }
    #[test]
    fn actual_host_samples_compose_before_average_and_refuse_malformed(){
        let (mut s,matte,owner)=shot();
        let raw=json!({"output_rate":{"num":24,"den":1},"open_cells":0,"length_cells":2,"curve":"box"});
        let p=&s.project;
        let plan=Plan::parse(p,&raw,2,3).unwrap();
        let ss=plan.samples(2).unwrap();
        assert_eq!([ss[0].ordinal,ss[1].ordinal],[8,9]);
        assert_eq!([ss[0].time,ss[1].time],[17./192.,19./192.]);
        let f=render(p,&plan,2,None).unwrap();
        let pixel=&f.d[(16*64+32)*4..][..4];
        // (.75*.125 + .5*.75)/2 = .234375, not frozen .09375 or independent means .2734375.
        assert!((pixel[0]-0.234375).abs()<2e-6);assert!((pixel[3]-0.234375).abs()<2e-6);
        let again=render(p,&plan,2,None).unwrap();assert_eq!(f.d,again.d);
        for wrong in [
            json!({"output_rate":{"num":25,"den":1},"open_cells":0,"length_cells":2,"curve":"box"}),
            json!({"output_rate":{"num":24,"den":1},"open_cells":3,"length_cells":2,"curve":"box"}),
            json!({"output_rate":{"num":24,"den":1},"open_cells":0,"length_cells":2,"curve":"box","typo":1}),
        ]{assert!(Plan::parse(p,&wrong,2,3).is_err())}
        assert!(Plan::parse(p,&raw,1,3).is_err());
        let c=s.project.find_clip_mut(&matte).unwrap();c.duration=1./96.;
        assert!(Plan::parse(&s.project,&raw,2,3).is_err());
        s.project.find_clip_mut(&matte).unwrap().duration=12./96.;
        s.project.find_clip_mut(&owner).unwrap().motion_blur=180.;
        assert!(Plan::parse(&s.project,&raw,2,3).is_err());
    }
}
