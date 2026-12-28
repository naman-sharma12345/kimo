//! Bind a reviewed fit to an unchanged media plate and bake editable pin keys.
//! Residuals describe measured feature disagreement, not physical accuracy.
use super::*;
use crate::keyframe::{Ease, Prop};
use crate::model::{Clip, Project, Source, TimeMode};
use std::{io::Read, path::Path};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::ext) struct SourceBinding {
    state_sha: String, file_sha: String, path: String, stat: crate::deps::FileStat,
}
impl SourceBinding {
    fn state(p:&Project,c:&Clip)->Result<(String,String),String>{
        let Source::Media { asset } = &c.source else { return Err("only a media clip can be bound".into()); };
        let a=p.assets.get(asset).ok_or("tracking asset is missing")?;
        let path=p.resolve(&a.path);
        let state=serde_json::to_vec(&json!({"clip":c,"asset":a,"resolved_path":path,
            "width":p.width,"height":p.height,"fps":p.fps,"render_quality":p.render_quality,
            "linear_blend":p.linear_blend,"color_pipeline":p.color_pipeline,
            "frame_blend_conform":p.frame_blend_conform,"hdr_tonemap":p.hdr_tonemap,"color_tag_sanity":p.color_tag_sanity}))
            .map_err(|e|format!("cannot bind source state: {e}"))?;
        Ok((path,crate::deps::sha256_hex(&state)))
    }
    pub(in crate::ext) fn capture(p: &Project, c: &Clip) -> Result<Self, String> {
        let (path,state_sha)=Self::state(p,c)?;
        let stat=crate::deps::stat(Path::new(&path)).ok_or("source is not an accessible regular file; sequence/remote media is not bindable")?;
        // Uncached full-file hash, unlike a metadata-only freshness check.
        let mut f=std::fs::File::open(&path).map_err(|e|format!("cannot bind media bytes: {e}"))?;
        let mut sha=crate::deps::Sha256::new();crate::guard::reserve(1<<20);let mut b=vec![0u8;1<<20];
        loop { crate::guard::check();let n=f.read(&mut b).map_err(|e|format!("cannot hash source media: {e}"))?;
            if n==0{break;}sha.update(&b[..n]); }
        if crate::deps::stat(Path::new(&path)).as_ref()!=Some(&stat){return Err("source changed while hashing; re-track the shot".into());}
        Ok(Self{state_sha,file_sha:sha.finish_hex(),path,stat})
    }
    /// The sealed reader already cryptographically checked its actual
    /// consumed snapshot and the original after measurement. Bind the same
    /// source state as legacy measurements without a second unbounded read.
    pub(super) fn capture_from_sealed(p:&Project,c:&Clip,canonical:&Path,fp:&crate::proxy::Fingerprint)->Result<Self,String>{
        let (path,state_sha)=Self::state(p,c)?;
        let live=Path::new(&path).canonicalize().map_err(|e|format!("sealed measurement source unavailable: {e}"))?;
        let stat=crate::deps::stat(Path::new(&path)).ok_or("sealed measurement source missing")?;
        if live!=canonical||stat.size!=fp.stamp.bytes||stat.mtime_ns.to_string()!=fp.stamp.modified_ns||crate::proxy::stamp(canonical)?!=fp.stamp{return Err("sealed measurement original path/stamp changed".into());}
        Ok(Self{state_sha,file_sha:fp.sha256.clone(),path,stat})
    }
    pub(super) fn stat_unchanged(&self)->Result<(),String>{
        if crate::deps::stat(Path::new(&self.path)).as_ref()!=Some(&self.stat){return Err("tracked source file changed during analysis; re-run track_features".into());}Ok(())
    }
    pub(in crate::ext) fn verify(&self,p:&Project,c:&Clip)->Result<(),String>{
        self.stat_unchanged()?;
        if self!=&Self::capture(p,c)?{return Err("track_source_drift: source clip, media bytes, project geometry or decode controls changed since tracking; re-run track_features".into());}Ok(())
    }
    pub(in crate::ext) fn summary(binding:&Result<Self,String>)->Value{
        match binding{Ok(b)=>json!({"status":"bound","file_sha256":b.file_sha,"clip_state_sha256":b.state_sha,"hash_mode":"full_uncached"}),
            Err(reason)=>json!({"status":"unbound","reason":reason,"apply_available":false})}
    }
}
const GEOMETRY:&[(&str,f64)]=&[("x",0.),("y",0.),("scale",1.),("rotation",0.),("rot_x",0.),("rot_y",0.),("pos_z",0.)];
const PIN_PROPS:&[&str]=&["pin_on","pin_light","pin_gain","pin0x","pin0y","pin1x","pin1y","pin2x","pin2y","pin3x","pin3y"];
/// Raw authoring invariant for a known implicit default: an omitted property
/// is admitted, but a present property must have the exact requested base and
/// contain no authored animation (even keys/expressions evaluating identically).
/// This is not an effective/rendered transform sample.
pub(in crate::ext) fn authored_static_property(c:&Clip,n:&str,v:f64)->bool{
    c.props.get(n).map_or(true,|p|p.base==v&&p.keys.is_empty()&&p.expr.is_empty())
}
fn existing_pin(c:&Clip)->bool{PIN_PROPS.iter().any(|n|c.props.contains_key(*n))}
fn canvas_geometry(p:&Project,c:&Clip,role:&str)->Result<(),String>{
    // The renderer applies these layer transforms AFTER pin_render.
    for &(n,v) in GEOMETRY {if !authored_static_property(c,n,v){return Err(format!("{role} clip has non-identity or animated {n}; put content transforms inside a canvas-aligned precomp"));}}
    if c.parent.is_some()||c.motion_path.is_some()||c.transition_in.is_some()||c.echo.is_some()||c.posterize_fps!=0.
        ||c.corners.is_some()||c.props.contains_key("mesh_nx")||c.props.contains_key("mesh_ny")
        ||p.occluders.contains_key(&c.id)||crate::planar::anchor_src(&c.id).is_some(){
        return Err(format!("{role} uses a parent, motion path, transition, echo, posterize, static corner/mesh pin or occluder; use an ordinary aligned layer"));
    }
    if p.links.iter().any(|l|l.clip_id==c.id&&l.effect_id.is_none()&&(GEOMETRY.iter().any(|(n,_)|*n==l.property.as_str())||PIN_PROPS.contains(&l.property.as_str()))){
        return Err(format!("{role} has live geometry/pin links; remove those first"));
    }Ok(())
}
pub(in crate::ext) fn source_geometry(p:&Project,c:&Clip)->Result<(),String>{
    canvas_geometry(p,c,"source")?;
    // Decoded fitted canvas is what track_features sees, before effects.
    if existing_pin(c)||!c.effects.is_empty()||c.mask.is_some()||crate::reframe::active(c)
        ||!authored_static_property(c,"flow_blur",0.)||!matches!(c.time_mode,TimeMode::Normal)||c.retimed()||!c.speed.is_finite()||c.speed<=0.
        ||p.links.iter().any(|l|l.clip_id==c.id)||c.props.get("fit").is_some_and(|p|!p.keys.is_empty()||!p.expr.is_empty()){
        return Err("source must be an unwarped, unmasked, constant-speed decoded plate; bake geometric/temporal effects or track an isolated raw plate first".into());
    }
    let t=p.tracks.iter().find(|t|t.clips.iter().any(|cl|cl.id==c.id)).ok_or("source track missing")?;
    if crate::model::effective_mute(&p.tracks,t){return Err("source clip is hidden; enable the plate first".into());}Ok(())
}
fn aligned_frame(seconds:f64,fps:f64,what:&str)->Result<usize,String>{
    let n=seconds*fps;
    if !n.is_finite()||n<0.||n>=(1u64<<52)as f64||n>usize::MAX as f64||(n-n.round()).abs()>1e-6{
        return Err(format!("{what} must be on the project frame grid (got {seconds} s at {fps} fps)"));
    }Ok(n.round()as usize)
}
fn cross(a:P,b:P,c:P)->f64{(b.0-a.0)*(c.1-b.1)-(b.1-a.1)*(c.0-b.0)}
fn mix(a:P,b:P,t:f64)->P{(a.0+(b.0-a.0)*t,a.1+(b.1-a.1)*t)}
fn winding_ok(q:&[P;4])->bool{q.iter().all(|(x,y)|x.is_finite()&&y.is_finite())
    &&(0..4).all(|k|cross(q[k],q[(k+1)%4],q[(k+2)%4])>1e-4)&&convex_area(q).is_some_and(|a|a>=1.)}
pub(super) fn safe_quad(h:&H3,q:&[P;4],w:usize,height:usize)->Result<[P;4],&'static str>{
    if !h.iter().flatten().all(|v|v.is_finite())||!winding_ok(q){return Err("invalid reference quad or homography (expected TL,TR,BR,BL)");}
    let d=q.map(|p|h[2][0]*p.0+h[2][1]*p.1+h[2][2]);
    if d.iter().any(|v|!v.is_finite()||v.abs()<1e-10||v.signum()!=d[0].signum()){return Err("homography crosses a projective pole inside the quad");}
    let out=corners_at(h,q).ok_or("non-finite mapped corner")?;
    if !winding_ok(&out){return Err("mapped quad folds, flips or degenerates");}
    if out.iter().any(|(x,y)|*x< -4.*w as f64||*x>5.*w as f64||*y< -4.*height as f64||*y>5.*height as f64){return Err("mapped quad exceeds supported offscreen bounds");}
    let dst=out.map(|(x,y)|[x,y]);let src=[[0.,0.],[w as f64,0.],[w as f64,height as f64],[0.,height as f64]];
    if crate::planar::pin_inverse(&dst,&src).is_none(){return Err("native inverse mapping does not reproject its four corners");}Ok(out)
}
// Each cross product of linearly moving edges is quadratic. Inspect its
// true minimum so endpoint quads cannot hide an in-between fold (including
// shutter subsamples during pin motion blur).
fn interpolation_ok(a:&[P;4],b:&[P;4])->bool{
    (0..4).all(|i|{let j=(i+1)%4;let l=(i+2)%4;
        let y0=cross(a[i],a[j],a[l]);let y1=cross(b[i],b[j],b[l]);
        let ym=cross(mix(a[i],b[i],0.5),mix(a[j],b[j],0.5),mix(a[l],b[l],0.5));
        let qa=2.*(y0+y1-2.*ym);let qb=y1-y0-qa;let mut min=y0.min(y1);
        if qa>0.{let t=-qb/(2.*qa);if t>0.&&t<1.{min=min.min(qa*t*t+qb*t+y0);}}min.is_finite()&&min>1e-4})
}
fn boolean(a:&Value,k:&str,d:bool)->Result<bool,String>{match a.get(k){None=>Ok(d),Some(v)=>v.as_bool().ok_or_else(||format!("{k} must be a boolean"))}}
fn finite_num(a:&Value,k:&str,d:f64,lo:f64,hi:f64)->Result<f64,String>{
    if a.get(k).is_some_and(Value::is_null){return Err(format!("{k} must be a finite number"));}num(a,k,d,lo,hi)
}
fn required_id<'a>(a:&'a Value,k:&str)->Result<&'a str,String>{let id=str_arg(a,k)?;if id.trim().is_empty(){Err(format!("{k} must not be empty"))}else{Ok(id)}}

pub(super) fn command()->Command{
    let mut schema=obj(vec![
        ("fit_id",s("explicit robust fit ID; no implicit newest")),("target_clip_id",s("canvas-aligned 2D layer; complete frame-aligned span must be inside fit")),
        ("dry_run",json!({"type":"boolean","default":true,"description":"rehearse without changing project/history; false applies atomically"})),
        ("expect_revision",s("required for dry_run:false; use revision from successful rehearsal")),
        ("replace_existing",json!({"type":"boolean","default":false,"description":"replace ordinary planar-pin keys only; do not remove mesh, static corner pins, live links or occluders"})),
        ("allow_carried",json!({"type":"boolean","default":false,"description":"explicitly permit carried fit frames only if the held-out gate passes"})),
        ("min_heldout",json!({"type":"integer","minimum":1,"maximum":1000,"default":2,"description":"minimum held-out measurements per applied frame"})),
        ("max_heldout_p95_px",json!({"type":"number","minimum":0.01,"maximum":1000,"default":3,"description":"maximum per-frame held-out p95 disagreement in project pixels, not truth or a rating"})),
        ("include_rows",json!({"type":"boolean","default":false,"description":"include per-frame measurements and fitted destination quads; default compact summary and first failing rows"})),
    ],&["fit_id","target_clip_id"]);schema["additionalProperties"]=json!(false);
    Command{name:"apply_track_fit",description:"Bake a stored robust homography or ECC fit into editable planar corner-pin keyframes. Dry-run by default: exact half-open timeline frame span, held-out residuals, carried/invalid frames and revision. Apply with dry_run:false + expect_revision using a hash-bound unchanged decoded plate and canvas-aligned target; no extrapolation, silent partial bake or destructive replacement. Residuals are measurement disagreement, not ground-truth accuracy. Use track_features and fit_track_homography or ecc_refine_track, then review before applying.",mutates:true,schema,run}
}
pub(super) fn matte_command()->Command{
    let point=json!({"type":"object","properties":{"x":{"type":"number"},"y":{"type":"number"},"ix":{"type":"number"},"iy":{"type":"number"},"ox":{"type":"number"},"oy":{"type":"number"}},"required":["x","y"],"additionalProperties":false});
    let contour=json!({"type":"object","properties":{"role":{"type":"string","enum":["island","hole"]},"points":{"type":"array","minItems":3,"maxItems":256,"items":point.clone()}},"required":["role","points"],"additionalProperties":false});
    let mut schema=obj(vec![
        ("fit_id",s("explicit measured robust/ECC fit ID")),
        ("target_clip_id",s("canvas-aligned layer; its entire frame span is inside the measured fit")),
        ("points",json!({"type":"array","minItems":3,"maxItems":256,"items":point.clone(),"description":"One closed simple outer reference-canvas path. x,y normalized anchors; ix,iy,ox,oy normalized in/out offsets. All anchors and controls inside the fitted reference ROI."})),
        ("contours",json!({"type":"array","minItems":1,"maxItems":31,"items":contour.clone(),"description":"Optional additional disjoint outer islands or holes strictly inside one island. No touch, intersection or nested holes/islands; total authored vertices including base <=1024."})),
        ("shape_keys",json!({"type":"array","minItems":1,"maxItems":32,"items":{"type":"object","required":["t","points"],"additionalProperties":false,"properties":{"t":{"type":"number","exclusiveMinimum":0},"points":{"type":"array","minItems":3,"maxItems":256,"items":point},"contours":{"type":"array","minItems":1,"maxItems":31,"items":contour}}},"description":"Complete shape refinements in sorted clip-local seconds after the t=0 base. Fixed ordered vertex counts/contour roles; interpolate reference anchors and tangents before projection. Max 4096 additional authored vertices total."})),
        ("feather",json!({"type":"object","additionalProperties":false,"required":["inner_px","outer_px"],"properties":{"inner_px":{"type":"number","minimum":0,"maximum":256},"outer_px":{"type":"number","minimum":0,"maximum":256},"samples_per_axis":{"type":"integer","enum":[4,8,16,32],"default":8}},"description":"Optional compact-support signed-distance smoothstep. Inward and outward widths in destination pixels; total >=1. Deterministic pixel-area quadrature."})),
        ("output",json!({"type":"string","enum":["matte","cutout"],"default":"matte"})),
        ("tolerance_px",n("adaptive rational-curve geometric tolerance in destination pixels 0.0001..0.05; default 0.001")),
        ("dry_run",json!({"type":"boolean","default":true})),
        ("expect_revision",s("required for apply, from successful dry run")),
        ("expect_plan_sha256",s("required for apply, exact editable graph hash from successful dry run")),
        ("allow_carried",json!({"type":"boolean","default":false})),
        ("min_heldout",json!({"type":"integer","minimum":1,"maximum":1000,"default":2})),
        ("max_heldout_p95_px",json!({"type":"number","minimum":0.01,"maximum":1000,"default":3})),
        ("include_rows",json!({"type":"boolean","default":false,"description":"include per-frame measurements and complete editable graph"})),
    ],&["fit_id","target_clip_id","points"]);schema["additionalProperties"]=json!(false);
    Command{name:"apply_track_fit_matte",description:"Bake a reviewed planar fit and editable reference Bézier shape into a perspective-exact roto matte. Uses the unchanged hash-bound decoded plate, half-open measured span, held-out residual gate and dry-run revision plus graph hash. Real rational-projective curves, analytic antialiasing; disjoint island and hole areas compose before raster clamp. Destination quad keys interpolate, final sampled frame holds to the explicit out-point. Matte or coverage-multiplying cutout; appends a native graph, does not replace effects or certify tracker accuracy. Requires current managed scene-linear project.",mutates:true,schema,run:run_matte}
}
fn run(ss:&mut Session,a:&Value)->Result<Value,String>{run_mode(ss,a,false)}
fn run_matte(ss:&mut Session,a:&Value)->Result<Value,String>{run_mode(ss,a,true)}
fn run_mode(ss:&mut Session,a:&Value,matte:bool)->Result<Value,String>{
    if matte{
        keys(a,&["fit_id","target_clip_id","points","contours","feather","shape_keys","output","tolerance_px","dry_run","expect_revision","expect_plan_sha256","allow_carried","min_heldout","max_heldout_p95_px","include_rows"])?;
    }else{
        keys(a,&["fit_id","target_clip_id","dry_run","expect_revision","replace_existing","allow_carried","min_heldout","max_heldout_p95_px","include_rows"])?;
    }
    // Validate the declared output enum and geometric precision before any
    // fit lookup or source file hashing, including on malformed requests.
    let matte_output=if matte{Some(choice(a,"output","matte",&["matte","cutout"])?)}else{None};
    let matte_tolerance=if matte{Some(finite_num(a,"tolerance_px",0.001,0.0001,0.05)?)}else{None};
    if matte{crate::vfx_graph::projective_roto::validate_author_paths(a.get("points"),a.get("contours"))?;crate::vfx_graph::projective_roto::validate_author_feather(a.get("feather"))?;crate::vfx_graph::projective_roto::validate_author_shape_keys(a)?;}
    let fid=required_id(a,"fit_id")?;let target_id=required_id(a,"target_clip_id")?;
    let dry=boolean(a,"dry_run",true)?;let replace=boolean(a,"replace_existing",false)?;
    let allow_carried=boolean(a,"allow_carried",false)?;let include_rows=boolean(a,"include_rows",false)?;
    let minimum=finite_num(a,"min_heldout",2.,1.,1000.)?;
    if minimum.fract()!=0.{return Err("min_heldout must be an integer".into());}let minimum=minimum as usize;
    let max_p95=finite_num(a,"max_heldout_p95_px",3.,0.01,1000.)?;
    let rev=crate::ext::batch::revision(ss);
    let expected=match a.get("expect_revision"){Some(v)=>Some(v.as_str().ok_or("expect_revision must be a string")?),None=>None};
    if !dry&&expected.is_none(){return Err("dry_run:false requires expect_revision from successful rehearsal".into());}
    if expected.is_some_and(|r|r!=rev.as_str()){return Err("project_drift: changed since rehearsal; dry-run apply_track_fit again".into());}
    let fm=lock_f();let f=fm.get(fid).ok_or("unknown fit_id; run fit_track_homography first")?;
    let tm=lock_t();let ts=tm.get(&f.track_id).ok_or("fit's track set no longer exists")?;
    if ts.clip_id==target_id&&!matte{return Err("target must differ from tracked plate".into());}
    let p=&ss.project;let fps=p.fps;
    if matte&&(!p.v10()||!p.color_pipeline.enabled||p.color_pipeline.is_reference_display_master()){return Err("projective roto requires current managed scene-linear project".into());}
    if !fps.is_finite()||fps<=0.||fps!=ts.fps||p.width as usize!=ts.w||p.height as usize!=ts.h{return Err("project size or fps changed since tracking; re-run track_features".into());}
    let source=media_clip(ss,&ts.clip_id)?;source_geometry(p,&source)?;
    let binding=ts.binding.as_ref().map_err(|why|format!("fit not bound to source media: {why}; re-run track_features with bind_for_apply:true"))?;
    binding.verify(p,&source)?;
    if let Some(v)=&ts.masked {v.verify_masks(ts.w,ts.h)?;}
    let target=p.find_clip(target_id).ok_or("target clip not found")?;
    if matches!(target.source,Source::Adjustment){return Err("adjustment layers do not support a planar canvas pin".into());}
    canvas_geometry(p,target,"target")?;
    if matte&&existing_pin(target){return Err("projective roto target has existing planar pin; use an aligned raw target".into());}
    if existing_pin(target)&&!replace{return Err("target has existing planar-pin curves; rehearse with replace_existing:true to replace explicitly".into());}
    let tt=p.tracks.iter().find(|t|t.clips.iter().any(|c|c.id==target_id)).ok_or("target track missing")?;
    if tt.locked{return Err("target track is locked; unlock before applying".into());}
    let target_hidden=crate::model::effective_mute(&p.tracks,tt);
    let source_start=aligned_frame(source.start,fps,"source start")?;
    let target_start=aligned_frame(target.start,fps,"target start")?;
    let target_end=aligned_frame(target.start+target.duration,fps,"target end")?;
    if f.h.is_empty()||f.h.len()!=ts.tr.len()||f.h.len()!=ts.alive.len(){return Err("stored fit incomplete; recompute it".into());}
    let fit_start=source_start.checked_add(ts.first).ok_or("fit span overflow")?;
    let fit_end=fit_start.checked_add(f.h.len()).ok_or("fit span overflow")?;
    if target_start<fit_start||target_end>fit_end||target_end<=target_start{return Err(format!("target span [{target_start},{target_end}) is not entirely inside measured fit [{fit_start},{fit_end}); trim target or extend track, no extrapolation"));}
    let n=target_end-target_start;let begin=target_start-fit_start;
    let mut quads:Vec<Option<[P;4]>>=Vec::with_capacity(n);let mut rows=Vec::new();
    let mut failures=Vec::new();let mut failed_ranges:Vec<[usize;2]>=Vec::new();let mut fail_count=0;let mut carried_frames=Vec::new();
    let mut min_seen=usize::MAX;let mut max_seen:Option<f64>=None;
    for i in 0..n{
        crate::guard::check();let j=begin+i;let clip_frame=ts.first+j;let r=heldout_res(ts,&f.h[j],j);
        min_seen=min_seen.min(r.n);if r.p95.is_finite(){max_seen=Some(max_seen.map_or(r.p95,|v|v.max(r.p95)));}
        let mut reasons:Vec<&str>=Vec::new();let carried=f.carried.contains(&clip_frame);
        if carried{carried_frames.push(clip_frame);if !allow_carried{reasons.push("fit frame carried from earlier measurements");}}
        if r.n<minimum{reasons.push("insufficient held-out measurements");}
        if !r.p95.is_finite(){reasons.push("no finite held-out residual");}
        else if r.p95>max_p95{reasons.push("held-out p95 exceeds caller's pixel tolerance");}
        let q=match safe_quad(&f.h[j],&f.corners0,ts.w,ts.h){
            Ok(q)=>{if let Some(Some(prev))=quads.last(){if !interpolation_ok(prev,&q){reasons.push("interpolated pin folds/degenerates between adjacent frames");}}Some(q)},
            Err(e)=>{reasons.push(e);None}};
        if !reasons.is_empty()||include_rows{
            let row=json!({"source_frame":clip_frame,"fit_rel_frame":j,"timeline_frame":target_start+i,"target_local_s":i as f64/fps,
                "heldout":r.n,"heldout_p95_px":r.p95,"carried":carried,"quad_px":q.as_ref().map(qpx),"reasons":reasons});
            if !reasons.is_empty(){fail_count+=1;let k=target_start+i;
                if let Some(last)=failed_ranges.last_mut().filter(|last|last[1]==k){last[1]=k+1;}else{failed_ranges.push([k,k+1]);}
                if include_rows||failures.len()<20{failures.push(row.clone());}}
            if include_rows{rows.push(row);}
        }quads.push(q);
    }
    let reference=f.corners0;let source_id=ts.clip_id.clone();let track_id=f.track_id.clone();let source_sha=binding.file_sha.clone();let kind=f.kind.clone();
    drop(tm);drop(fm);
    let ready=fail_count==0;
    let mut report=json!({"ready":ready,"dry_run":dry,"applied":false,"fit_id":fid,"fit_kind":kind,"track_id":track_id,
        "source_clip_id":source_id,"target_clip_id":target_id,"source_media_sha256":source_sha,"source_hash_mode":"full_uncached",
        "revision":rev,"fps":fps,"timeline_frame_range":[target_start,target_end],"fit_relative_frame_range":[begin,begin+n],
        "source_clip_frame_range":[target_start-source_start,target_end-source_start],"frames":n,"destination_canvas_px":[p.width,p.height],
        "first_quad_px":quads.first().and_then(|q|q.as_ref()).map(qpx),"last_quad_px":quads.last().and_then(|q|q.as_ref()).map(qpx),
        "min_heldout_seen":min_seen,"max_heldout_p95_px":max_seen,"thresholds":{"min_heldout":minimum,"max_heldout_p95_px":max_p95},
        "carried_source_frames":carried_frames,"failed_frames":fail_count,"failed_timeline_ranges":failed_ranges,"failures":failures,
        "failures_truncated":fail_count>20&&!include_rows,"replace_existing":replace,"target_track_hidden":target_hidden,"visibility_note":"A valid pin is not a visibility guarantee: higher layers, opacity and hidden matte/graph inputs may still occlude it.",
        "caveats":[CAVEAT_HELDOUT,CAVEAT_FB,"Coordinates are the decoded media canvas. A pass does not certify point identity; inspect the plate and fit. Fit is session-only; baked keys persist. Source content checked at analysis and application, not locked against concurrent modification."]});
    if include_rows{report["rows"]=json!(rows);}
    let mut matte_graph=None;
    if matte{
        report["apply_kind"]=json!("projective_roto_matte");
        report["binding_note"]=json!(if target_id==source_id {
            "Same-source fit pins registered source clock/asset identity and fit resampling mode, holds the measured frame with the decoded plate, and refuses stale slips/retimes/fit changes or compressed-media head shifts that could reset conform phase. Existing original-media pin additionally enforces future byte identity."
        }else{
            "Detached clip-local bake, not a live tracking dependency. Moving/replacing this target does not recompute alignment to the source plate."
        });
        if ready{
            let points=a.get("points").filter(|v|v.is_array()).ok_or("projective roto points must be an array")?;
            let output=matte_output.ok_or("missing validated projective roto output")?;
            let tolerance=matte_tolerance.ok_or("missing validated projective roto tolerance")?;
            let norm=|q:[P;4]|q.map(|(x,y)|[x/p.width as f64,y/p.height as f64]);
            let keyframes=quads.iter().enumerate().map(|(i,q)|q.map(|q|json!({"t":i as f64/fps,"quad":norm(q)}))).collect::<Option<Vec<_>>>().ok_or("incomplete projective roto plan")?;
            let mut graph=json!({"nodes":[{"id":"tracked-roto","type":"projective_roto_matte",
                "inputs":{"source":crate::vfx_graph::SOURCE_FRAME},"params":{"width":p.width,"height":p.height,
                "reference_quad":norm(reference),"points":points,"keys":keyframes,"end":target.duration,"tolerance_px":tolerance,"output":output}}],
                "output":"tracked-roto"});
            if let Some(keys)=a.get("shape_keys"){graph["nodes"][0]["params"]["shape_keys"]=keys.clone();}
            if let Some(f)=a.get("feather"){graph["nodes"][0]["params"]["feather"]=f.clone();}
            if let Some(contours)=a.get("contours"){graph["nodes"][0]["params"]["contours"]=contours.clone();}
            if target_id==source_id{
                let Source::Media{asset}=&target.source else{return Err("tracked plate must be media".into());};
                graph["nodes"][0]["params"]["bound_target"]=json!({"asset_id":asset,"in_point":target.in_point,
                    "speed":target.speed,"fps":fps,"fit":target.props.get("fit").map_or(0.,|p|p.base),
                    "frame_blend":p.frame_blend_conform,"linear_resample":p.color_pipeline.linear_resample});
            }
            let parsed=crate::vfx_graph::parse_graph(&graph)?;crate::vfx_graph::validate(&parsed)?;
            let sha=crate::deps::sha256_hex(graph.to_string().as_bytes());
            report["plan_sha256"]=json!(sha);
            if include_rows{report["graph"]=graph.clone();}
            if !dry{
                let expected=required_id(a,"expect_plan_sha256")?;
                if expected!=sha{return Err("projective roto plan_drift: authored graph differs from successful rehearsal".into());}
            }
            matte_graph=Some(graph);
        }
    }
    if dry{report["no_history"]=json!(true);return Ok(report);}
    if !ready{return Err(format!("track fit rejected: {fail_count} frame(s) failed; first failure {}. Use dry_run:true for all failed ranges; no keys were written.",report["failures"][0]));}
    if matte{
        let graph=matte_graph.ok_or("incomplete projective roto graph")?;
        // Append, never replace the user's existing graph. The entire fit,
        // contour and exact registered graph have been validated without
        // mutation; command transaction records one undo and its post-guard.
        let applied=crate::ext::vfx_graph_tools::attach(ss,&json!({"clip_id":target_id,"graph":graph,"fade":0}),true)?;
        report["applied"]=json!(true);report["effect_id"]=applied["effect_id"].clone();
        report["keys_written"]=json!(n);report["history_label"]=json!(format!("apply_track_fit_matte {fid} to {target_id}"));return Ok(report);
    }
    // Construct replacement before touching the project; no fallible edit
    // remains after the single swap. Dispatcher records exactly one undo.
    let mut props=target.props.clone();for name in PIN_PROPS{props.remove(*name);}props.insert("pin_on".into(),Prop::new(1.));
    let q:Vec<[P;4]>=quads.into_iter().collect::<Option<Vec<_>>>().ok_or("incomplete pin plan")?;
    for k in 0..4{for (axis,suffix)in[(0,"x"),(1,"y")]{
        let coord=|p:P|if axis==0{p.0}else{p.1};let mut prop=Prop::new(coord(q[0][k]));
        for(i,quad)in q.iter().enumerate(){prop.set_key(i as f64/fps,coord(quad[k]),Ease::Linear);}props.insert(format!("pin{k}{suffix}"),prop);
    }}
    ss.project.find_clip_mut(target_id).ok_or("target vanished")?.props=props;
    report["applied"]=json!(true);report["keys_written"]=json!(n*8);report["history_label"]=json!(format!("apply_track_fit {fid} to {target_id}"));Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::dispatch;
    use std::sync::atomic::{AtomicUsize, Ordering};
    static NEXT: AtomicUsize=AtomicUsize::new(0);
    fn call(s:&mut Session,n:&str,a:Value)->Value{dispatch(s,n,&a).unwrap_or_else(|e|panic!("{n}: {e}"))}
    struct TestFile(std::path::PathBuf,String,String);
    impl Drop for TestFile{fn drop(&mut self){
        lock_f().remove(&self.2);lock_t().remove(&self.1);
        let _=std::fs::remove_file(&self.0);
    }}
    fn fixture()->(Session,String,String,String,TestFile){
        let id=NEXT.fetch_add(1,Ordering::Relaxed);
        let path=std::env::temp_dir().join(format!("kimo-track-fit-test-{}-{id}.bin",std::process::id()));
        let tid=format!("_unit-tracks-{id}");let fid=format!("_unit-fit-{id}");
        std::fs::write(&path,b"original media fingerprint").unwrap();let file=TestFile(path,tid.clone(),fid.clone());
        let mut s=Session::new();let fps=24_000./1001.;
        call(&mut s,"project_set",json!({"width":160,"height":100,"fps":fps}));
        let asset:crate::model::Asset=serde_json::from_value(json!({"id":"asset-fixture","path":file.0,"width":160,"height":100,"duration":10.,"fps":fps})).unwrap();
        s.project.assets.insert(asset.id.clone(),asset);
        let t=call(&mut s,"add_track",json!({}))["track_id"].clone();
        let cid=call(&mut s,"add_clip",json!({"track_id":t,"source_type":"media","asset_id":"asset-fixture","start":100./fps,"duration":20./fps,"in_point":0.25,"fit":"stretch"}))["clip_id"].as_str().unwrap().to_string();
        let t=call(&mut s,"add_track",json!({}))["track_id"].clone();
        let target=call(&mut s,"add_clip",json!({"track_id":t,"source_type":"solid","color":[1,0,0],"start":104./fps,"duration":3./fps}))["clip_id"].as_str().unwrap().to_string();
        let source=s.project.find_clip(&cid).unwrap();
        let binding=SourceBinding::capture(&s.project,source).unwrap();
        let q=[(20.,20.),(100.,20.),(100.,75.),(20.,75.)];
        let p0=vec![(25.,25.),(42.,35.),(55.,28.),(65.,48.),(90.,50.),(30.,70.),(80.,70.),(90.,28.)];
        let hs:Vec<H3>=(0..5).map(|i|[[1.,0.,2.*i as f64],[0.,1.,i as f64],[0.,0.,1.]]).collect();
        let tr=hs.iter().map(|h|p0.iter().map(|p|apply(h,*p).unwrap()).collect()).collect();
        lock_t().insert(tid.clone(),TrackSet{binding:Ok(binding),clip_id:cid.clone(),first:3,fps,w:160,h:100,roi:q,
            p0,tr,alive:vec![vec![true;8];5],hold_every:2,seconds:0.,masked:None});
        lock_f().insert(fid.clone(),Fit{track_id:tid,kind:"unit-known-translation".into(),parent:None,h:hs,corners0:q,
            native_h:None,native_quads:None,lambda:0.,f_scale:0.6,carried:vec![],ecc:None});
        (s,cid,target,fid,file)
    }
    fn bytes(s:&Session)->Vec<u8>{serde_json::to_vec(&s.project).unwrap()}
    #[test]
    fn refuses_projective_poles_reflection_and_between_key_collapse(){
        let q=[(10.,10.),(80.,10.),(80.,60.),(10.,60.)];
        assert!(safe_quad(&IDENT,&q,100,100).is_ok());
        assert!(safe_quad(&IDENT,&[(50.,0.),(100.,0.),(100.,100.),(50.,50.)],128,128).is_ok());
        assert!(safe_quad(&[[1.,0.,0.],[0.,1.,0.],[0.02,0.,-0.9]],&q,100,100).is_err());
        assert!(safe_quad(&[[-1.,0.,100.],[0.,1.,0.],[0.,0.,1.]],&q,100,100).is_err());
        let rotated=[q[2],q[3],q[0],q[1]];
        assert!(winding_ok(&rotated));assert!(!interpolation_ok(&q,&rotated));
        // Endpoints AND midpoint are all convex, but the true quadratic
        // minimum is negative near t=.625.
        let a=[(30.,30.),(90.,30.),(90.,90.),(30.,90.)];
        let b=[(97.,83.),(84.,94.),(47.,113.),(84.,24.)];
        let mid=std::array::from_fn(|i|mix(a[i],b[i],0.5));
        assert!(winding_ok(&a)&&winding_ok(&b)&&winding_ok(&mid));
        assert!(!interpolation_ok(&a,&b));
        assert!(interpolation_ok(&q,&q.map(|(x,y)|(x+20.,y-3.))));
        assert!(aligned_frame(100.5/24.,24.,"start").is_err());
        assert_eq!(aligned_frame(1001.*100./24000.,24000./1001.,"start").unwrap(),100);
    }
    #[test]
    fn fractional_rate_nonzero_start_atomic_undo_and_stale_guards(){
        let (mut s,src,tar,fid,file)=fixture();
        let before=bytes(&s);let undo=s.undo.len();let fps=s.project.fps;
        let mut a=json!({"fit_id":fid,"target_clip_id":tar,"include_rows":true});
        let plan=call(&mut s,"apply_track_fit",a.clone());
        assert_eq!(plan["ready"],true);assert_eq!(plan["frames"],3);
        assert_eq!(plan["timeline_frame_range"],json!([104,107]));assert_eq!(plan["fit_relative_frame_range"],json!([1,4]));
        assert_eq!(plan["source_clip_frame_range"],json!([4,7]));assert_eq!(bytes(&s),before);assert_eq!(s.undo.len(),undo);
        a["dry_run"]=json!(false);
        assert!(dispatch(&mut s,"apply_track_fit",&a).unwrap_err().contains("expect_revision"));
        a["expect_revision"]=json!("stale");assert!(dispatch(&mut s,"apply_track_fit",&a).unwrap_err().contains("project_drift"));
        a["expect_revision"]=plan["revision"].clone();
        let applied=call(&mut s,"apply_track_fit",a.clone());assert_eq!(applied["keys_written"],24);assert_eq!(s.undo.len(),undo+1);
        let c=s.project.find_clip(&tar).unwrap();assert_eq!(c.props["pin0x"].keys.len(),3);
        for i in 0..3{let q=crate::planar::pin_quad(c,i as f64/fps).unwrap();assert!((q[0][0]-(22.+2.*i as f64)).abs()<1e-9);assert!((q[0][1]-(21.+i as f64)).abs()<1e-9);}
        // Curves survive project serialization even though the fit's registry is transient.
        let round:Project=serde_json::from_slice(&bytes(&s)).unwrap();
        assert_eq!(crate::planar::pin_quad(round.find_clip(&tar).unwrap(),2./fps),crate::planar::pin_quad(c,2./fps));
        assert!(dispatch(&mut s,"apply_track_fit",&json!({"fit_id":fid,"target_clip_id":tar})).unwrap_err().contains("existing planar-pin"));
        call(&mut s,"undo",json!({}));assert_eq!(bytes(&s),before);
        // A project-level HD tag override changes decoded measurements even
        // with identical media bytes and unchanged layer geometry.
        s.project.color_tag_sanity=true;
        let changed=bytes(&s);let history=s.undo.len();
        assert!(dispatch(&mut s,"apply_track_fit",&json!({"fit_id":fid,"target_clip_id":tar})).unwrap_err().contains("track_source_drift"));
        assert_eq!(bytes(&s),changed);assert_eq!(s.undo.len(),history);
        s.project.color_tag_sanity=false;assert_eq!(bytes(&s),before);
        let rev=crate::ext::batch::revision(&s);a["expect_revision"]=json!(rev);
        let bad=json!({"fit_id":fid,"target_clip_id":tar,"dry_run":"false"});
        assert!(dispatch(&mut s,"apply_track_fit",&bad).is_err());
        // Same-size same-mtime byte corruption is caught by uncached content hash.
        let mtime=std::fs::metadata(&file.0).unwrap().modified().unwrap();
        let mut f=std::fs::OpenOptions::new().write(true).open(&file.0).unwrap();
        use std::io::Write;f.write_all(b"X").unwrap();f.set_times(std::fs::FileTimes::new().set_modified(mtime)).unwrap();drop(f);
        assert!(dispatch(&mut s,"apply_track_fit",&a).unwrap_err().contains("track_source_drift"));
        assert_eq!(bytes(&s),before);
        // Geometric clips cannot silently receive absolute-canvas coordinates.
        s.project.find_clip_mut(&src).unwrap().props.insert("x".into(),Prop::new(1.));
        assert!(dispatch(&mut s,"apply_track_fit",&json!({"fit_id":fid,"target_clip_id":tar})).unwrap_err().contains("non-identity"));
    }
    #[test]
    fn carried_frame_failure_is_atomic_and_reports_exact_range(){
        let (mut s,_src,tar,fid,_file)=fixture();
        lock_f().get_mut(&fid).unwrap().carried.push(5);
        let before=bytes(&s);let n=s.undo.len();
        let a=json!({"fit_id":fid,"target_clip_id":tar});
        let r=call(&mut s,"apply_track_fit",a.clone());
        assert_eq!(r["ready"],false);assert_eq!(r["failed_frames"],1);
        assert_eq!(r["failed_timeline_ranges"],json!([[105,106]]));assert_eq!(r["carried_source_frames"],json!([5]));
        let mut a=a;a["dry_run"]=json!(false);a["expect_revision"]=r["revision"].clone();
        assert!(dispatch(&mut s,"apply_track_fit",&a).unwrap_err().contains("no keys were written"));
        assert_eq!(bytes(&s),before);assert_eq!(s.undo.len(),n);
        // Explicit carry opt-in still needs nonzero held-out evidence.
        let t=lock_f().get(&fid).unwrap().track_id.clone();
        lock_t().get_mut(&t).unwrap().alive[2].fill(false);
        a["dry_run"]=json!(true);a["allow_carried"]=json!(true);
        let r=call(&mut s,"apply_track_fit",a);assert_eq!(r["ready"],false);assert_eq!(r["failed_frames"],1);
        assert_eq!(bytes(&s),before);assert_eq!(s.undo.len(),n);
    }
}

/// One transaction, one editable joint Boolean node. Reuse the existing
/// exact per-plane matte rehearsal and its source/shape/span verification,
/// but admit only distinct visibility-masked measured planes of the same
/// pinned original shot. No post-raster alpha algebra or carried fit rows.
pub(super) fn roto_set_command()->Command{
    let point=json!({"type":"object","additionalProperties":false,"required":["x","y"],"properties":{"x":{"type":"number"},"y":{"type":"number"},"ix":{"type":"number"},"iy":{"type":"number"},"ox":{"type":"number"},"oy":{"type":"number"}}});
    let contour=json!({"type":"object","additionalProperties":false,"required":["role","points"],"properties":{"role":{"type":"string","enum":["island","hole"]},"points":{"type":"array","minItems":3,"maxItems":256,"items":point.clone()}}});
    let shape_key=json!({"type":"object","additionalProperties":false,"required":["t","points"],"properties":{"t":{"type":"number","exclusiveMinimum":0},"points":{"type":"array","minItems":3,"maxItems":256,"items":point.clone()},"contours":{"type":"array","minItems":1,"maxItems":31,"items":contour.clone()}}});
    let plane=json!({"type":"object","additionalProperties":false,"required":["id","fit_id","points"],"properties":{"id":{"type":"string"},"fit_id":{"type":"string"},"points":{"type":"array","minItems":3,"maxItems":256,"items":point},"contours":{"type":"array","minItems":1,"maxItems":31,"items":contour},"shape_keys":{"type":"array","minItems":1,"maxItems":32,"items":shape_key},"tolerance_px":{"type":"number","minimum":0.0001,"maximum":0.05}}});
    let mut schema=obj(vec![("target_clip_id",s("same original raw picture clip used by every visibility-masked fit (must already have original-media SHA pin)")),("expect_source_sha256",s("reviewed original full SHA256, must match pin and every fit binding")),
        ("planes",json!({"type":"array","minItems":2,"maxItems":4,"items":plane})),("expression",json!({"description":"Boolean tree: plane id string or {op:union|intersect|subtract|xor,args:[left,right]}, use each plane", "oneOf":[{"type":"string"},{"type":"object"}]})),
        ("output",json!({"type":"string","enum":["matte","cutout"]})),("min_heldout",json!({"type":"integer","minimum":6,"maximum":1000})),("max_heldout_p95_px",json!({"type":"number","minimum":0.01,"maximum":1.0})),("dry_run",json!({"type":"boolean","default":true})),("expect_revision",s("required for applying dry-run plan")),("expect_plan_sha256",s("required for applying exact measured Boolean graph plan")),("include_rows",json!({"type":"boolean","default":false})),("require_sealed_measurement",json!({"type":"boolean","default":false,"description":"admit only same immutable shared acquisition and matching authored role IDs from track_features_masked_set; prior track sets not upgraded"}))],&["target_clip_id","expect_source_sha256","planes","expression","output","min_heldout","max_heldout_p95_px"]);
    schema["additionalProperties"]=json!(false);
    Command{name:"apply_track_fit_roto_set",description:"Bake 2..4 independently visibility-masked robust planar fits of the SAME pinned original shot into one editable hard Boolean vector roto set. Exact rational-projective paths per plane, union/intersect/subtract/xor jointly before analytic pixel coverage, optional editable compound holes and shape keys. Explicit heldout gates, distinct track/fit/ROI roles, unchanged source SHA and visibility masks; no carried/failed frame, detached host, feather, extrapolation or raster-alpha approximation. Dry-run checks every measured common-pixel geometry frame and returns revision+exact graph hash; explicit apply appends one undoable native graph. Existing original-media pin rechecked by actual source rendering; no inferred geometry or physical tracker accuracy guarantee.",mutates:true,schema,run:run_roto_set}
}
fn run_roto_set(ss:&mut Session,a:&Value)->Result<Value,String>{
    keys(a,&["target_clip_id","expect_source_sha256","planes","expression","output","min_heldout","max_heldout_p95_px","dry_run","expect_revision","expect_plan_sha256","include_rows","require_sealed_measurement"])?;
    let target_id=required_id(a,"target_clip_id")?.to_owned();let requested_sha=required_id(a,"expect_source_sha256")?.to_owned();
    if requested_sha.len()!=64||!requested_sha.bytes().all(|b|b.is_ascii_digit()||(b'a'..=b'f').contains(&b)){return Err("multi-plane roto requires reviewed lowercase full source SHA256".into());}
    let output=required_id(a,"output")?;if !matches!(output,"matte"|"cutout"){return Err("multi-plane roto output must be matte or cutout".into());}
    let minimum=a.get("min_heldout").and_then(Value::as_u64).filter(|n|(6..=1000).contains(n)).ok_or("multi-plane roto requires explicit min_heldout6..1000")?;
    let max_p95=a.get("max_heldout_p95_px").and_then(Value::as_f64).filter(|x|(0.01..=1.).contains(x)).ok_or("multi-plane roto requires explicit max_heldout_p95_px .01..1")?;
    let expression=a.get("expression").ok_or("multi-plane roto requires explicit Boolean expression")?.clone();
    let dry=boolean(a,"dry_run",true)?;let include_rows=boolean(a,"include_rows",false)?;let sealed_required=boolean(a,"require_sealed_measurement",false)?;
    let rev=crate::ext::batch::revision(ss);
    if !dry&&a.get("expect_revision").and_then(Value::as_str).is_none(){return Err("multi-plane roto apply requires successful dry-run expect_revision".into());}
    if let Some(x)=a.get("expect_revision"){if x.as_str()!=Some(rev.as_str()){return Err("multi-plane roto project_drift since reviewed rehearsal".into());}}
    let planes=a.get("planes").and_then(Value::as_array).filter(|p|(2..=4).contains(&p.len())).ok_or("multi-plane roto requires 2..4 measured plane authorings")?;
    let p=&ss.project;
    if !p.v10()||!p.color_pipeline.enabled||p.color_pipeline.is_reference_display_master()||p.frame_blend_conform||p.hdr_tonemap||p.color_tag_sanity||p.adaptive_denoise{return Err("multi-plane roto requires current scene-linear native source and disabled legacy decoder blending/tone controls".into());}
    let target=media_clip(ss,&target_id)?;source_geometry(p,&target)?;
    let Source::Media{asset}=&target.source else{return Err("multi-plane roto source is not raw media".into());};
    if target.in_point!=0.||target.speed!=1.||target.reverse_picture.is_some()||target.grade_graph.is_some()||target.motion_blur!=0.||p.expr_scripts.iter().any(|s|s.clip_id==target_id)||!target.duration.is_finite()||p.grade_scopes.clip_has_grade(&target_id){return Err("multi-plane roto requires same untrimmed unwarped independently reviewed raw pinned source clip".into());}
    let n=aligned_frame(target.duration,p.fps,"multi-plane roto measured duration")?;
    if !(2..=120).contains(&n)||(p.width as usize).checked_mul(p.height as usize).and_then(|v|v.checked_mul(n)).is_none_or(|n|n>256_000_000){return Err("multi-plane roto requires 2..120 measured source frames within 256 million pixel-frame rehearsal budget".into());}
    let pin=p.editorial.pinned_media.get(asset).filter(|q|q.sha256==requested_sha&&q.width==p.width&&q.height==p.height&&q.fps==p.fps).ok_or("multi-plane roto requires matching original SHA256 pin (pin_original_media) on native registered source")?;
    if pin.extension!="mkv"||pin.bytes>(256u64<<20){return Err("multi-plane roto requires bounded <=256MiB immutable FFV1 Matroska original".into());}
    let pin_hash=pin.sha256.clone();let w=p.width;let h=p.height;let fps=p.fps;let duration=target.duration;
    let mut ids=std::collections::BTreeSet::new();let mut tracks=std::collections::BTreeSet::new();let mut fits=std::collections::BTreeSet::new();let mut rois=Vec::new();let mut specs=Vec::new();let mut reports=Vec::new();let mut bound:Option<Value>=None;let mut sealed_batch:Option<(String,String)>=None;
    for plane in planes{
        crate::guard::check();keys(plane,&["id","fit_id","points","contours","shape_keys","tolerance_px"])?;
        let id=required_id(plane,"id")?;let fid=required_id(plane,"fit_id")?;
        if !ids.insert(id)||!fits.insert(fid){return Err("multi-plane roto plane and measured fit IDs must be distinct".into());}
        let (tid,mask_sha,roi)={
            let fm=lock_f();let fit=fm.get(fid).ok_or("multi-plane roto unknown measured fit ID")?;
            let tm=lock_t();let ts=tm.get(&fit.track_id).ok_or("multi-plane roto measured track set missing")?;
            let visible=ts.masked.as_ref().ok_or("multi-plane roto requires actual visibility-masked planar track sets")?;
            if sealed_required {
                let e=visible.sealed_measurement().ok_or("multi-plane roto sealed measurement required; legacy tracks cannot be upgraded")?;
                if e.plane_id!=id||e.source_sha256!=pin_hash||e.profile!="immutable_ffv1_sha256_shared_v1"{return Err("multi-plane roto sealed role/source/profile mismatch".into());}
                let b=(e.batch_id.clone(),e.acquisition_sha256.clone());
                if sealed_batch.as_ref().is_some_and(|q|q!=&b){return Err("multi-plane roto sealed measurement requires one common acquisition batch".into());}
                sealed_batch=Some(b);
            }
            if fit.kind!="robust_soft_l1_masked"||fit.parent.is_some()||!fit.carried.is_empty()||ts.clip_id!=target_id||ts.first!=0||ts.tr.len()!=n||fit.h.len()!=n||ts.fps!=fps||ts.w!=w as usize||ts.h!=h as usize||ts.binding.as_ref().ok().map(|b|b.file_sha.as_str())!=Some(pin_hash.as_str()) {return Err("multi-plane roto each independent measured fit must share exact pinned source, complete native clock and no carried/refined or unmasked rows".into());}
            let info=visible.info();let sha=info["mask_binding_sha256"].as_str().ok_or("multi-plane roto mask evidence digest unavailable")?.to_owned();
            (fit.track_id.clone(),sha,ts.roi)
        };
        if !tracks.insert(tid.clone())||rois.contains(&roi){return Err("multi-plane roto distinct independently tracked plane IDs and reference ROIs required".into());}rois.push(roi);
        // Existing fitted matte command performs full uncached source hash
        // freshness, actual per-frame mask-byte verification, heldout and
        // measured quad checks, shape/chart validation, without any history.
        let mut args=json!({"fit_id":fid,"target_clip_id":target_id,"points":plane.get("points").ok_or("multi-plane roto missing plane points")?,"output":"matte","dry_run":true,"include_rows":true,"allow_carried":false,"min_heldout":minimum,"max_heldout_p95_px":max_p95});
        for key in ["contours","shape_keys","tolerance_px"]{if let Some(v)=plane.get(key){args[key]=v.clone();}}
        let report=run_matte(ss,&args)?;
        if report["ready"]!=true||report["source_media_sha256"].as_str()!=Some(pin_hash.as_str())||report["source_clip_frame_range"]!=json!([0,n]){return Err(format!("multi-plane roto plane '{id}' failed measured fitting admission: {}",report["failures"]));}
        let mut shape=report.pointer("/graph/nodes/0/params").ok_or("multi-plane roto missing rehearsed measured plane graph")?.clone();
        let b=shape.as_object_mut().and_then(|m|m.remove("bound_target")).ok_or("multi-plane roto plane missing exact same-source clock binding")?;
        if let Some(v)=&bound{if v!=&b{return Err("multi-plane roto independently measured fits have conflicting bound source clocks".into());}}else{bound=Some(b);}
        let sha=crate::vfx_graph::projective_roto::joint::measured_keys_sha(&shape)?;
        specs.push(json!({"id":id,"fit_id":fid,"track_id":tid,"mask_binding_sha256":mask_sha,"measured_keys_sha256":sha,"min_heldout_seen":report["min_heldout_seen"],"max_heldout_p95_px":report["max_heldout_p95_px"],"shape":shape}));
        reports.push(if include_rows{report}else{json!({"id":id,"fit_id":fid,"track_id":tid,"min_heldout_seen":report["min_heldout_seen"],"max_heldout_p95_px":report["max_heldout_p95_px"],"mask_binding_sha256":mask_sha,"measured_keys_sha256":sha})});
    }
    let params=json!({"width":w,"height":h,"end":duration,"output":output,"bound_target":bound.ok_or("multi-plane roto missing common exact source clock")?,"source_sha256":pin_hash,"source_frame_range":[0,n],"planes":specs,"expression":expression});
    let graph=json!({"nodes":[{"id":"joint-roto","type":"multi_plane_roto_matte","inputs":{"source":crate::vfx_graph::SOURCE_FRAME},"params":params}],"output":"joint-roto"});
    let parsed=crate::vfx_graph::parse_graph(&graph)?;crate::vfx_graph::validate(&parsed)?;
    let coverage=crate::vfx_graph::projective_roto::joint::rehearse(&graph["nodes"][0]["params"])?;
    let sha=if let Some((batch,acquisition))=&sealed_batch{crate::deps::sha256_hex(json!({"graph":graph,"require_sealed_measurement":true,"batch_id":batch,"acquisition_sha256":acquisition}).to_string().as_bytes())}else{crate::deps::sha256_hex(graph.to_string().as_bytes())};
    let mut report=json!({"ready":true,"dry_run":dry,"applied":false,"revision":rev,"plan_sha256":sha,"source_media_sha256":pin_hash,"source_clip_id":target_id,"source_frame_range":[0,n],"planes":reports,"measured_geometry_frames":n,"coverage_rows":coverage,"caveat":"Each fit uses independently measured visible features of the same raw source; held-out agreement is not physical ground truth. The native original pin is enforced on consumption; visibility-mask evidence checked during the bake, saved exact projected quad keys and editable reference paths persist thereafter."});
    if let Some((batch,acquisition))=&sealed_batch{report["measurement_source"]=json!({"profile":"immutable_ffv1_sha256_shared_v1","batch_id":batch,"acquisition_sha256":acquisition,"authoring_receipt_only":true});}
    if include_rows{report["graph"]=graph.clone();}
    if dry{report["no_history"]=json!(true);return Ok(report);}
    if a.get("expect_plan_sha256").and_then(Value::as_str)!=Some(sha.as_str()){return Err("multi-plane roto plan_drift: exact Boolean graph differs from successful rehearsal".into());}
    let applied=crate::ext::vfx_graph_tools::attach(ss,&json!({"clip_id":target_id,"graph":graph,"fade":0}),true)?;
    report["applied"]=json!(true);report["effect_id"]=applied["effect_id"].clone();Ok(report)
}

/// One editable studio insert, using the SAME sealed acquisition role and
/// measured source-clock checks as the strict joint Boolean authoring tool.
/// Persist the exact external texture dependency and reviewed bytes/gamut.
pub(super) fn plate_insert_command()->Command {
    let mut schema=roto_set_command().schema;
    let props=schema["properties"].as_object_mut().unwrap();for k in ["expression","output","require_sealed_measurement"]{props.remove(k);}
    props.insert("screen_id".into(),s("role ID of measured four-corner screen; all other planes are independent convex holdouts"));
    props.insert("texture_path".into(),s("explicit local FLOAT straight RGBA KIMOPX texture path, or reviewed manifest.json for texture_sequence; registered relocatable dependencies"));
    props.insert("texture_sequence".into(),json!({"type":"object","additionalProperties":false,"required":["first_frame","rate_num","rate_den"],"properties":{"first_frame":{"type":"integer","minimum":0,"maximum":999999},"rate_num":{"type":"integer","minimum":1},"rate_den":{"type":"integer","minimum":1}},"description":"Opt-in reviewed matched-rate moving FLOAT32 EXR sequence. Host frame zero maps exactly to first_frame; each subsequent prepared host frame maps to the next manifest member. No retime/interpolation/loop."}));
    props.insert("expect_texture_sha256".into(),s("reviewed lowercase SHA256 of exact original KIMOPX bytes or exact texture_sequence manifest.json bytes"));
    props.insert("texture_width".into(),json!({"type":"integer","minimum":1,"maximum":4096}));props.insert("texture_height".into(),json!({"type":"integer","minimum":1,"maximum":4096}));props.insert("texture_working_gamut".into(),json!({"type":"integer","minimum":0,"maximum":7,"description":"explicit scene-linear texture gamut must equal actual project working gamut"}));
    props.insert("texture_filter".into(),json!({"type":"string","enum":["projected_texel_area_minify","projected_bilinear_integral"],"description":"default unchanged exact projected piecewise-constant texel area minification; opt-in perspective-correct associated sample-center bilinear reconstruction integrated over exact visible pixels, supports mixed minification/magnification"}));
    props.insert("soft_holdouts".into(),json!({"type":"array","minItems":1,"maxItems":3,"description":"Bilinear opt-in. Each named convex occluder has one positive width pair in projected pixels per ordered polygon edge. Other roles remain hard; transmissions multiply.","items":{"type":"object","additionalProperties":false,"required":["role_id","edges"],"properties":{"role_id":{"type":"string"},"edges":{"type":"array","minItems":3,"maxItems":16,"items":{"type":"object","additionalProperties":false,"required":["inner_px","outer_px"],"properties":{"inner_px":{"type":"number","minimum":0.00390625,"maximum":4096},"outer_px":{"type":"number","minimum":0.00390625,"maximum":4096}}}}}}}));
    if let Some(plane)=props.get_mut("planes").and_then(|v|v.pointer_mut("/items/properties")).and_then(Value::as_object_mut){plane.remove("contours");plane.remove("shape_keys");}
    let required=schema["required"].as_array_mut().unwrap();required.retain(|v|!matches!(v.as_str(),Some("expression")|Some("output")));for k in ["screen_id","texture_path","expect_texture_sha256","texture_width","texture_height","texture_working_gamut"]{required.push(json!(k));}
    Command{name:"apply_track_fit_plate_insert",description:"Author a tracked plate or screen replacement with independently tracked convex occluders from one sealed measured batch. Use track_features_masked_set for that batch. Existing verified immutable native host pin and exact source frame clock; explicit reviewed SHA native FLOAT straight RGBA KIMOPX texture in project working gamut, no auto relight or retime. Default exact projected texel-cell area minification or opt-in bounded inverse-projective bilinear integral supports mixed scaling; both integrate joint visible geometry and associated alpha/color before source-over, preserve untouched host words. Four straight screen corners, 1..3 convex straight occluder paths. Full measured rehearsal+revision+exact plan SHA; append one editable graph transaction. Optional authored convex smooth holdout widths per projected edge with bilinear reconstruction. Optional reviewed matched-clock moving FLOAT32 EXR insert binds every member SHA and exact native host frame index. No captured alpha inference or detached host.",mutates:true,schema,run:run_plate_insert}
}
fn run_plate_insert(ss:&mut Session,a:&Value)->Result<Value,String>{
    keys(a,&["target_clip_id","expect_source_sha256","planes","screen_id","texture_path","expect_texture_sha256","texture_width","texture_height","texture_working_gamut","texture_filter","texture_sequence","soft_holdouts","min_heldout","max_heldout_p95_px","dry_run","expect_revision","expect_plan_sha256","include_rows"])?;
    use crate::vfx_graph::projective_roto::joint::insert::{MINIFY,BILINEAR};
    let filter=match a.get("texture_filter"){None=>MINIFY,Some(v)=>v.as_str().filter(|s|matches!(*s,MINIFY|BILINEAR)).ok_or("plate insert unknown texture_filter profile")?};
    let screen=required_id(a,"screen_id")?;let path=required_id(a,"texture_path")?;let cid=required_id(a,"target_clip_id")?;let dry=boolean(a,"dry_run",true)?;let include_rows=boolean(a,"include_rows",false)?;
    let revision=crate::ext::batch::revision(ss);if !dry&&a.get("expect_revision").and_then(Value::as_str)!=Some(revision.as_str()){return Err("plate insert project_drift since reviewed rehearsal".into());}
    if a.get("expect_revision").is_some_and(|v|v.as_str()!=Some(revision.as_str())){return Err("plate insert project_drift since reviewed rehearsal".into());}
    let roles=a["planes"].as_array().filter(|v|(2..=4).contains(&v.len())).ok_or("plate insert requires 2..4 measured screen/holdout roles")?.iter().map(|p|required_id(p,"id")).collect::<Result<Vec<_>,_>>()?;
    if !roles.contains(&screen){return Err("plate insert screen role missing".into());}
    let expression=crate::vfx_graph::projective_roto::joint::insert::expression_for(screen,&roles)?;
    let request=json!({"target_clip_id":cid,"expect_source_sha256":a["expect_source_sha256"],"planes":a["planes"],"expression":expression,"output":"matte","min_heldout":a["min_heldout"],"max_heldout_p95_px":a["max_heldout_p95_px"],"dry_run":true,"include_rows":true,"require_sealed_measurement":true});
    let base=run_roto_set(ss,&request)?;let mut graph=base["graph"].clone();let receipt=&base["measurement_source"];
    let gamut=a["texture_working_gamut"].as_u64().filter(|n|*n==ss.project.color_pipeline.working_gamut as u64).ok_or("plate insert texture working gamut must equal project working gamut")?;
    graph["output"]=json!("plate-insert");let node=&mut graph["nodes"][0];node["id"]=json!("plate-insert");node["type"]=json!("tracked_plate_insert");node["params"]["insert"]=json!({"screen_id":screen,"texture_width":a["texture_width"],"texture_height":a["texture_height"],"texture_sha256":a["expect_texture_sha256"],"working_gamut":gamut,"alpha_mode":"straight","filter":filter,"sealed_batch_id":receipt["batch_id"],"acquisition_sha256":receipt["acquisition_sha256"]});
    if let Some(v)=a.get("soft_holdouts"){node["params"]["insert"]["soft_holdouts"]=v.clone();}
    use crate::vfx_graph::projective_roto::joint::insert;
    if let Some(v)=a.get("texture_sequence"){
        let n=base["measured_geometry_frames"].as_u64().ok_or("moving plate insert missing exact measured count")? as usize;
        node["params"]["insert"]["texture_sequence"]=insert::sequence_binding(v,n,ss.project.color_pipeline.reference_white)?;
    }
    let parsed=crate::vfx_graph::parse_graph(&graph)?;crate::vfx_graph::validate(&parsed)?;
    let resolved=ss.project.resolve(path);
    let params=&graph["nodes"][0]["params"];
    let (rows,member_paths,sequence_receipt,sequence)=if a.get("texture_sequence").is_some(){
        let (rows,paths,receipt,seq)=insert::review_sequence(&resolved,path,params)?;
        (rows,Some(paths),Some(receipt),Some(seq))
    }else{
        let tex=insert::read_texture(&resolved,params)?;
        (insert::rehearse(params,&tex)?,None,None,None)
    };
    let plan_value=if let Some(paths)=&member_paths{
        json!({"graph":graph,"texture_path":path,"measurement_source":receipt,"insert_member_paths":paths})
    }else{json!({"graph":graph,"texture_path":path,"measurement_source":receipt})};
    let plan=crate::deps::sha256_hex(plan_value.to_string().as_bytes());
    let mut report=json!({"ready":true,"applied":false,"dry_run":dry,"revision":revision,"plan_sha256":plan,"source_media_sha256":a["expect_source_sha256"],"texture_sha256":a["expect_texture_sha256"],"measurement_source":receipt,"measured_geometry_frames":base["measured_geometry_frames"],"area_rows":rows,"caveat":if filter==MINIFY{"Screen texture uses exact projected piecewise-constant texel area minification over authored convex holdouts; source host is pixel-constant backdrop, not reconstructed latent subpixel scene. Sealed byte provenance and measured held-out agreement do not prove physical captured geometry."}else{"Screen texture uses perspective-correct associated bilinear reconstruction integrated over authored visible subpixel geometry with bounded analytic quadrature error plus checked f64 closure. Explicit edge clamp, no inferred resolution or hidden imagery. Source host remains pixel-constant, not reconstructed subpixel scene; sealed measured agreement does not prove physical captured geometry."}});
    if let Some(receipt)=sequence_receipt{
        report["texture_manifest_sha256"]=a["expect_texture_sha256"].clone();
        report.as_object_mut().unwrap().remove("texture_sha256");
        report["texture_sequence"]=receipt;
        report["insert_member_paths"]=json!(member_paths);
        report["temporal_profile"]=json!("exact_reviewed_host_frame_to_insert_frame_1to1");
    }
    if a.get("soft_holdouts").is_some(){report["caveat"]=json!("Authored per-edge projected-pixel miter smoothstep holdouts multiply transmission inside the same inverse-projective associated reconstruction integral. No recovered captured alpha, hidden host color, rounded distance field, temporal blur or subpixel host reconstruction.");}
    if include_rows{report["graph"]=graph.clone();}
    if dry{report["no_history"]=json!(true);return Ok(report);}
    if a.get("expect_plan_sha256").and_then(Value::as_str)!=Some(plan.as_str()){return Err("plate insert plan_drift: reviewed texture/geometry/measurement plan changed".into());}
    // Actual verified source recheck after full rehearsal before appending.
    let mut attach=json!({"clip_id":cid,"graph":graph,"fade":0,"insert_aux_path":path});
    if let Some(seq)=sequence{
        seq.verify_originals()?;
        attach["insert_aux_member_paths"]=member_paths.ok_or("moving plate insert missing registered member paths")?;
    }else{
        insert::read_texture(&resolved,&graph["nodes"][0]["params"])?;
    }
    let applied=crate::ext::vfx_graph_tools::attach(ss,&attach,true)?;
    report["applied"]=json!(true);report["effect_id"]=applied["effect_id"].clone();Ok(report)
}
