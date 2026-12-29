//! Exact native source-handle picture transitions. No nominal timeline/audio
//! overlap, clip retime, sampling fallback, or inferred missing frames.
use super::*;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(crate) struct Dissolve {
    #[serde(default,skip_serializing_if="Option::is_none")]
    pub backend: Option<String>,
    pub track_id: String,
    pub left_clip_id: String,
    pub right_clip_id: String,
    pub record_cut: u64,
    pub before: u64,
    pub after: u64,
    pub left_source_cut: u64,
    pub right_source_cut: u64,
    pub left_clip_sha256: String,
    pub right_clip_sha256: String,
    pub left_source_sha256: String,
    pub right_source_sha256: String,
    pub working_gamut: usize,
}
impl Dissolve {
    fn lo(&self) -> u64 { self.record_cut - self.before }
    fn hi(&self) -> u64 { self.record_cut + self.after }
    fn digest(&self) -> Result<String, String> { digest(self) }
}
fn digest<T: Serialize + ?Sized>(v: &T) -> Result<String, String> {
    Ok(sha256_hex(&serde_json::to_vec(v).map_err(|e| e.to_string())?))
}
pub(crate) fn has(p: &Project) -> bool { !p.editorial.reviewed_picture_dissolves.is_empty() }
pub(crate) fn has_aaf(p:&Project)->bool {p.editorial.reviewed_picture_dissolves.values().any(|d|d.backend.as_deref()==Some("aaf_cfr25"))}
fn source_info(p:&Project,c:&Clip)->Result<(bool,u64,String),String>{
    if let Some(b)=super::binding(p,c){return Ok((false,b.frame_count,digest(b)?))}
    let Source::Media{asset}=&c.source else{return Err("reviewed dissolve requires actual native source media".into())};
    let (n,d)=crate::render::original_vfr::aaf_dissolve_identity(p,asset)?;Ok((true,n,d))
}
fn neutral(p: &Project, c: &Clip) -> Result<(), String> {
    source_info(p,c)?;
    if c.speed != 1. || c.retimed() || !c.speed_blend.is_off()
        || !matches!(c.time_mode, TimeMode::Normal) || c.reverse_picture.is_some()
        || c.posterize_fps != 0. || c.motion_blur != 0. || c.echo.is_some() || c.motion_path.is_some()
        || c.transition_in.is_some() || c.parent.is_some() || !c.inherit.is_default()
        || c.mask.is_some() || c.corners.is_some() || c.text_fx.is_some() || c.grade_graph.is_some()
        || !c.effects.is_empty() || c.blend != "normal" || !c.audio.mute
        || p.grade_scopes.clip_has_grade(&c.id) || !crate::editorial::caption_visible(p,&c.id) || crate::render::hidden_ids(p).contains(c.id.as_str())
        || digest(&c.props)? != digest(&crate::model::default_props())? {
        return Err("reviewed picture dissolve requires unmodified opaque full-canvas native source clips; clear other picture effects/transforms/grades first".into());
    }
    Ok(())
}
fn base_profile(p: &Project,aaf:bool) -> Result<(),String> {
    super::validate_project(p)?;
    if aaf {crate::ext::aaf_tools::verified_external_edit::validate_project(p)?;crate::render::original_vfr::validate_project(p)?;}
    if (!aaf&&(!has_project(p)||p.width!=W as u32||p.height!=H as u32)) || p.fps != 25.
        || p.auto_motion_blur != 0. || crate::comp3d::active(p) || !p.links.is_empty()
        || !p.expr_scripts.is_empty() || !p.editorial.multicams.is_empty()
        || !p.editorial.sequences.is_empty() || !p.editorial.sequence_versions.is_empty()
        || p.tracks.iter().flat_map(|t|&t.clips).any(|c| matches!(c.source,Source::Precomp{..})) {
        return Err("reviewed picture dissolve requires top-level exact 25fps managed native picture (OP1a 1080p; AAF native raster); no nested/3D/live-linked/subframe project scope".into());
    }
    Ok(())
}
fn find_pair<'a>(p:&'a Project,left:&str,right:&str)->Result<(&'a Track,&'a Clip,&'a Clip),String>{
    for t in &p.tracks {
        if let Some(i)=t.clips.iter().position(|c|c.id==left) {
            let l=t.clips[i].as_ref();
            let r=t.clips.get(i+1).filter(|c|c.id==right).ok_or("reviewed picture dissolve needs consecutive same-track picture slots")?;
            return Ok((t,l,r.as_ref()));
        }
    }
    Err("reviewed picture dissolve outgoing clip not found".into())
}
fn make(p:&Project,left:&str,right:&str,before:u64,after:u64)->Result<Dissolve,String>{
    if left==right || before==0 || after==0 || before>64 || after>64 {return Err("reviewed picture dissolve needs distinct adjacent slots and 1..64 frames on each side".into());}
    let (t,l,r)=find_pair(p,left,right)?;
    let (aaf,ln,ldigest)=source_info(p,l)?;let (raaf,rn,rdigest)=source_info(p,r)?;
    if aaf!=raaf{return Err("reviewed picture dissolve cannot mix AAF scene-input and OP1a display-relative native source backends".into())}
    base_profile(p,aaf)?;
    if crate::model::effective_mute(&p.tracks,t){return Err("reviewed picture dissolve track must remain visible; clear before muting or changing solo state".into())}
    neutral(p,l)?;neutral(p,r)?;
    let bound=|id:&str|id==left||id==right;
    if p.occluders.iter().any(|(id,v)|bound(id)||bound(&v.src))||p.tracks.iter().flat_map(|t|&t.clips).any(|c|
        c.parent.as_deref().is_some_and(bound)||crate::model::clip_refs(c).iter().any(|(_,id)|bound(id))||
        c.effects.iter().any(|e|e.strings.values().any(|id|bound(id)))) {
        return Err("reviewed source-handle dissolve cannot be a layer/matte/parent/occluder reference; retain unrelated overlays separately".into());
    }
    let ls=frame_int(l.start)?;let ld=frame_int(l.duration)?;let rs=frame_int(r.start)?;let rd=frame_int(r.duration)?;
    if ld<before || rd<after || ls.checked_add(ld)!=Some(rs) {return Err("reviewed picture dissolve must straddle exact butt cut within both nominal clips".into());}
    let cut=rs;let lo=cut-before;let hi=cut.checked_add(after).ok_or("reviewed picture dissolve record range overflow")?;
    for c in &t.clips {
        if c.id==l.id || c.id==r.id {continue}
        // Refuse any third picture or sound record intersecting the same layer slot.
        if c.start < hi as f64/25. && c.start+c.duration>lo as f64/25. {return Err("reviewed picture dissolve intersects third record in same track slot".into());}
    }
    let la=frame_int(l.in_point)?.checked_add(ld).ok_or("left source cut overflow")?;
    let ra=frame_int(r.in_point)?;
    // These are actual physical source ranges, NOT nominal visible clip bounds.
    for (sc,fc) in [(la,ln),(ra,rn)] {
        if sc<before || sc.checked_add(after).is_none_or(|e|e>fc) {return Err("reviewed picture dissolve lacks complete original source handles (no freeze or clamp)".into());}
    }
    Ok(Dissolve{backend:aaf.then(||"aaf_cfr25".into()),track_id:t.id.clone(),left_clip_id:left.into(),right_clip_id:right.into(),record_cut:cut,before,after,left_source_cut:la,right_source_cut:ra,left_clip_sha256:digest(l)?,right_clip_sha256:digest(r)?,left_source_sha256:ldigest,right_source_sha256:rdigest,working_gamut:p.color_pipeline.working_gamut})
}
pub(crate) fn validate(p:&Project)->Result<(),String>{
    if !has(p){return Ok(())}
    if has_aaf(p)&&p.editorial.reviewed_picture_dissolves.len()!=1{return Err("first bounded AAF native dissolve profile supports one prepared transition per project".into())}
    if p.editorial.reviewed_picture_dissolves.len()>64{return Err("reviewed picture dissolve count exceeds profile".into())}
    let mut used=BTreeSet::new();
    for (key,d) in &p.editorial.reviewed_picture_dissolves {
        if key!=&d.right_clip_id || !used.insert(d.left_clip_id.as_str()) || !used.insert(d.right_clip_id.as_str()) {
            return Err("reviewed picture dissolve clip slot reused or key invalid".into())
        }
        if make(p,&d.left_clip_id,&d.right_clip_id,d.before,d.after)?!=*d {return Err("reviewed picture dissolve plan is stale; clear before changing bound picture edits".into())}
    }
    Ok(())
}
fn verify_sources(p:&Project,l:&Clip,r:&Clip)->Result<(),String>{
    let mut ids=BTreeSet::new();
    for c in [l,r]{if let Some(b)=super::binding(p,c){if ids.insert(&b.audio_asset){super::verify_audio_member(p,&b.audio_asset)?;}}else{
        let Source::Media{asset}=&c.source else{return Err("reviewed AAF dissolve picture source missing".into())};if ids.insert(asset){crate::ext::aaf_tools::verified_external_edit::verify_picture_transition_source(p,asset)?;}
    }}
    Ok(())
}
// Every consumed native code row is independently compared against its
// admitted row SHA by decode_bound (including hidden handles). The immutable
// acquisition MXF is also checked, as in ordinary OP1a warm replay. Full
// derived plate/PCM pins are already verified at planning and preparation;
// do not rehash every unrelated picture/audio byte twice for every frame.
fn verify_render_originals(p:&Project,l:&Clip,r:&Clip)->Result<(),String>{
    let mut originals=BTreeSet::new();
    for c in [l,r] {let b=super::binding(p,c).ok_or("reviewed picture dissolve missing source binding")?;if originals.insert(&b.original_asset){super::full_verify(p,&b.original_asset)?;}}
    Ok(())
}
fn arg<'a>(a:&'a Value,k:&str)->Result<&'a str,String>{a.get(k).and_then(Value::as_str).filter(|s|!s.is_empty()).ok_or_else(||format!("missing {k}"))}
fn plan_from_args(p:&Project,a:&Value)->Result<Dissolve,String>{
    let d=make(p,arg(a,"left_clip_id")?,arg(a,"right_clip_id")?,a.get("before_frames").and_then(Value::as_u64).ok_or("missing before_frames")?,a.get("after_frames").and_then(Value::as_u64).ok_or("missing after_frames")?)?;
    let (t,l,r)=find_pair(p,&d.left_clip_id,&d.right_clip_id)?;
    if t.locked || crate::model::effective_mute(&p.tracks,t){return Err("reviewed picture dissolve destination track locked or inactive".into())}
    if p.editorial.reviewed_picture_dissolves.values().any(|v|v.left_clip_id==d.left_clip_id||v.left_clip_id==d.right_clip_id||v.right_clip_id==d.left_clip_id||v.right_clip_id==d.right_clip_id){return Err("reviewed picture dissolve slot already occupied; clear existing transition first".into())}
    if (d.backend.is_some()||has_aaf(p))&&!p.editorial.reviewed_picture_dissolves.is_empty(){return Err("first bounded AAF native dissolve profile supports one prepared transition per project".into())}
    verify_sources(p,l,r)?;
    Ok(d)
}
fn report(d:&Dissolve)->Result<Value,String>{Ok(json!({"plan":d,"plan_sha256":d.digest()?,"record_range_half_open":[d.lo(),d.hi()],"left_source_range_half_open":[d.left_source_cut-d.before,d.left_source_cut+d.after],"right_source_range_half_open":[d.right_source_cut-d.before,d.right_source_cut+d.after],"nominal_picture_unchanged":true,"linked_sound_unchanged":true,"profile":if d.backend.is_some(){"reviewed_aaf_native_cfr25_source_handle_dissolve_v1"}else{"reviewed_native_op1a_linear_source_handle_dissolve_v1"}}))}
fn plan(s:&mut crate::commands::Session,a:&Value)->Result<Value,String>{let d=plan_from_args(&s.project,a)?;report(&d)}
fn apply(s:&mut crate::commands::Session,a:&Value)->Result<Value,String>{
    let d=plan_from_args(&s.project,a)?;
    if d.digest()?!=arg(a,"expected_plan_sha256")? {return Err("reviewed picture dissolve plan digest changed".into())}
    let out=report(&d)?;s.project.editorial.reviewed_picture_dissolves.insert(d.right_clip_id.clone(),d);validate(&s.project)?;Ok(out)
}
fn clear(s:&mut crate::commands::Session,a:&Value)->Result<Value,String>{
    let id=arg(a,"right_clip_id")?;
    let d=s.project.editorial.reviewed_picture_dissolves.get(id).ok_or("reviewed picture dissolve not found")?;
    if s.project.tracks.iter().find(|t|t.id==d.track_id).is_some_and(|t|t.locked){return Err("reviewed picture dissolve track is locked; unlock before clearing".into())}
    s.project.editorial.reviewed_picture_dissolves.remove(id);
    Ok(json!({"cleared":id,"picture_and_audio_geometry_unchanged":true}))
}
fn decode_one(p:&Project,c:&Clip,ordinal:u64)->Result<Vec<f32>,String>{
    let Source::Media{asset}=&c.source else{return Err("reviewed dissolve source identity missing".into())};
    let (_,a)=super::pin_fields(p,asset)?;let path=super::source_path(p,a)?;
    let mut private=(*c).clone();private.start=0.;private.in_point=ordinal as f64/25.;private.duration=1./25.;
    super::decode_bound(p,&private,path.to_str().ok_or("reviewed dissolve source path not UTF8")?,0,1,128<<20)
}
/// Cache-owned exact prepared native AAF transition window. Arc-sharing in
/// render worker snapshots does not duplicate the decoded source windows.
#[derive(Clone)]
pub(crate) struct Prepared { digest:String,first:u64,count:u64,frame_values:usize,words:Arc<Vec<f32>> }
impl Prepared {
    fn covers(&self,a:u64,b:u64)->bool{a>=self.first&&b>=a&&self.first.checked_add(self.count).is_some_and(|e|b<e)}
    pub(crate) fn bytes(&self)->usize{self.words.len().saturating_mul(4)}
    pub(crate) fn reusable(&self,p:&Project,range:(u64,u64),limit:usize)->bool{
        self.bytes()<=limit&&self.covers(range.0,range.1)&&p.editorial.reviewed_picture_dissolves.values().find(|d|d.backend.is_some()).and_then(|d|d.digest().ok()).is_some_and(|h|h==self.digest)
    }
}
pub(crate) fn aaf_intersection(p:&Project,t0:f64,t1:f64,all:bool)->Option<(u64,u64)>{
    let d=p.editorial.reviewed_picture_dissolves.values().find(|d|d.backend.is_some())?;
    let (a,b)=if all {(d.lo(),d.hi()-1)}else{
        let a=(t0*25.+1e-7).floor().max(0.) as u64;let b=(t1*25.+1e-7).floor().max(0.) as u64;
        (a.max(d.lo()),b.min(d.hi()-1))
    };
    (a<=b).then_some((a,b))
}
pub(crate) fn aaf_prepare_cost(p:&Project,count:usize)->Result<(usize,usize,usize),String>{
    let d=p.editorial.reviewed_picture_dissolves.values().find(|d|d.backend.is_some()).ok_or("reviewed AAF transition cost missing")?;
    let (_,l,r)=find_pair(p,&d.left_clip_id,&d.right_clip_id)?;
    let Source::Media{asset:la}=&l.source else{return Err("AAF dissolve outgoing asset missing".into())};
    let Source::Media{asset:ra}=&r.source else{return Err("AAF dissolve incoming asset missing".into())};
    let (resident,lp)=crate::render::original_vfr::aaf_dissolve_window_cost(p,la,count)?;
    let (_,rp)=crate::render::original_vfr::aaf_dissolve_window_cost(p,ra,count)?;
    let peak=lp.max(resident.checked_add(rp).ok_or("AAF dissolve combined native decode cost overflow")?);
    // Same conservative external-codec estimate as ordinary native decode.
    let px=(p.width as usize).checked_mul(p.height as usize).ok_or("AAF dissolve pixel extent overflow")?;
    let child=(64usize<<20).saturating_add(px.saturating_mul(4).saturating_mul(12));
    Ok((resident,peak,child))
}
pub(crate) fn prepare_aaf(p:&Project,range:(u64,u64),old:Option<Prepared>,proofs:&mut BTreeMap<String,String>,budget:usize)->Result<Prepared,String>{
    let d=p.editorial.reviewed_picture_dissolves.values().find(|d|d.backend.is_some()).ok_or("reviewed AAF prepared dissolve missing")?;
    let (a,b)=range;let k=d.digest()?;let (_,l,r)=find_pair(p,&d.left_clip_id,&d.right_clip_id)?;
    verify_sources(p,l,r)?;
    if let Some(v)=old.filter(|v|v.digest==k&&v.covers(a,b)&&v.bytes()<=budget){return Ok(v)}
    let count=usize::try_from(b-a+1).map_err(|_|"AAF dissolve prepared count overflow")?;
    let Source::Media{asset:la}=&l.source else{return Err("AAF dissolve outgoing asset missing".into())};
    let Source::Media{asset:ra}=&r.source else{return Err("AAF dissolve incoming asset missing".into())};
    let (resident,left_peak)=crate::render::original_vfr::aaf_dissolve_window_cost(p,la,count)?;
    let (_,right_peak)=crate::render::original_vfr::aaf_dissolve_window_cost(p,ra,count)?;
    let peak=left_peak.max(resident.checked_add(right_peak).ok_or("AAF dissolve combined decode peak overflow")?);
    if peak>budget{return Err("reviewed AAF dissolve requested native window exceeds cache budget (bounded transition window); smaller range required".into())}
    crate::resource_limits::reserve(peak)?;
    let advance=a-d.lo();
    let lo=usize::try_from(d.left_source_cut-d.before+advance).map_err(|_|"AAF dissolve outgoing ordinal overflow")?;
    let ro=usize::try_from(d.right_source_cut-d.before+advance).map_err(|_|"AAF dissolve incoming ordinal overflow")?;
    let mut left=crate::render::original_vfr::decode_aaf_dissolve_ordinals(p,la,lo,count,budget,proofs)?;
    let right=crate::render::original_vfr::decode_aaf_dissolve_ordinals(p,ra,ro,count,budget,proofs)?;
    let fsize=(p.width as usize).checked_mul(p.height as usize).and_then(|n|n.checked_mul(4)).ok_or("AAF dissolve prepared frame overflow")?;
    if left.len()!=fsize.checked_mul(count).ok_or("AAF dissolve prepared raster overflow")?||right.len()!=left.len(){return Err("reviewed AAF prepared actual source raster extent differs".into())}
    for (i,(l,r)) in left.chunks_exact_mut(fsize).zip(right.chunks_exact(fsize)).enumerate(){blend_words(l,r,advance+i as u64,d.before+d.after)?;}
    verify_sources(p,l,r)?;
    Ok(Prepared{digest:k,first:a,count:count as u64,frame_values:fsize,words:Arc::new(left)})
}
/// Called only at the actual visible nominal picture slot in the top-level renderer.
/// Always consume both actual original source-frame words, including hidden handles.
/// F64 convex associated RGB blend with one F32 cast; source opacity is exactly 1.
pub(crate) fn render_active(p:&Project,c:&Clip,t:f64,prepared:Option<&Prepared>)->Result<Option<Vec<f32>>,String>{
    if !has(p){return Ok(None)}
    let Some(d)=p.editorial.reviewed_picture_dissolves.values().find(|d|c.id==d.left_clip_id||c.id==d.right_clip_id) else{return Ok(None)};
    if t<d.lo() as f64/25.-1e-9 || t>=d.hi() as f64/25.-1e-9{return Ok(None)}
    let f=frame_int(t)?;
    if f<d.lo()||f>=d.hi(){return Err("reviewed picture dissolve off record-frame lattice".into())}
    let offset=f-d.lo();let (_,l,r)=find_pair(p,&d.left_clip_id,&d.right_clip_id)?;
    if d.backend.is_some(){
        let k=d.digest()?;let v=prepared.filter(|v|v.digest==k&&v.covers(f,f)).ok_or("reviewed AAF native dissolve prepared working-linear source window missing or stale; no fallback")?;
        let size=(p.width as usize).checked_mul(p.height as usize).and_then(|n|n.checked_mul(4)).ok_or("AAF native dissolve frame overflow")?;
        if v.frame_values!=size{return Err("reviewed AAF native dissolve prepared raster extent changed".into())}
        let at=usize::try_from(f-v.first).map_err(|_|"AAF dissolve prepared index overflow")?.checked_mul(size).ok_or("AAF dissolve offset overflow")?;
        return Ok(Some(v.words.get(at..at+size).ok_or("reviewed AAF native dissolve prepared record absent")?.to_vec()));
    }
    verify_render_originals(p,l,r)?;
    let mut left=decode_one(p,l,d.left_source_cut-d.before+offset)?;
    let right=decode_one(p,r,d.right_source_cut-d.before+offset)?;
    if left.len()!=PIX*4||right.len()!=PIX*4{return Err("reviewed dissolve raster extent changed".into())}
    blend_words(&mut left,&right,offset,d.before+d.after)?;
    verify_render_originals(p,l,r)?;
    Ok(Some(left))
}
fn blend_words(left:&mut[f32],right:&[f32],offset:u64,total:u64)->Result<(),String>{
    if total==0||offset>=total||left.len()!=right.len()||left.len()%4!=0 {return Err("reviewed dissolve blend extent or phase invalid".into())}
    let w=offset as f64/total as f64;
    for (a,b) in left.chunks_exact_mut(4).zip(right.chunks_exact(4)) {
        if a[3]!=1.||b[3]!=1.||!a.iter().chain(b.iter()).all(|x|x.is_finite()){return Err("reviewed dissolve expected finite opaque original source".into())}
        if offset!=0 {for ch in 0..3 {a[ch]=((1.-w)*a[ch] as f64+w*b[ch] as f64) as f32;}}
    }
    Ok(())
}
pub(crate) fn isolated_editorial(p:&Project)->crate::editorial::Editorial {let mut e=p.editorial.clone();e.reviewed_picture_dissolves.clear();e}
pub(crate) fn tools()->Vec<Command>{
    let common=||vec![("left_clip_id",s("outgoing top-level reviewed native OP1a picture clip")),("right_clip_id",s("incoming adjacent same-track reviewed native OP1a picture clip")),("before_frames",json!({"type":"integer","minimum":1,"maximum":64})),("after_frames",json!({"type":"integer","minimum":1,"maximum":64}))];
    let required=["left_clip_id","right_clip_id","before_frames","after_frames"];
    let mut apply_fields=common();apply_fields.push(("expected_plan_sha256",s("exact reviewed plan digest from plan_verified_picture_dissolve")));
    let mut apply_required=required.to_vec();apply_required.push("expected_plan_sha256");
    vec![Command{name:"plan_verified_picture_dissolve",description:"Plan a real linear source-handle dissolve at an exact butt cut between two reviewed native OP1a or AAF CFR25 picture clips. Verify actual source ordinals and immutable IDs, no nominal clip, linked sound, or layer geometry mutation. Refuse absent source handles, transformed/nested/graded picture or occupied slots.",schema:obj(common(),&required),mutates:false,run:plan},Command{name:"apply_verified_picture_dissolve",description:"Apply a reviewed exact source-handle picture dissolve plan without changing nominal picture timing or linked dialogue audio. Render actual left and right original working-linear frames through the existing admitted native source decoder and prepared AAF windows, no extrapolated handles or frame duplication.",schema:obj(apply_fields,&apply_required),mutates:true,run:apply},Command{name:"clear_verified_picture_dissolve",description:"Clear the reviewed native picture dissolve at the incoming clip slot, preserving the underlying nominal picture and linked dialogue edit.",schema:obj(vec![("right_clip_id",s("incoming clip with committed dissolve"))],&["right_clip_id"]),mutates:true,run:clear}]
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn source_handle_blend_exact_signed_linear_words() {
        let l=[-0.0,2.,-4.,1.,8.,0.5,-1.,1.]; let r=[0.0,-2.,8.,1.,-2.,1.5,3.,1.];
        let mut out=l; blend_words(&mut out,&r,0,5).unwrap();
        assert_eq!(out.map(f32::to_bits),l.map(f32::to_bits));
        blend_words(&mut out,&r,2,5).unwrap();
        let want=[0.,0.4,0.8,1.,4.,0.9,0.6,1.];
        assert_eq!(out.map(f32::to_bits),want.map(f32::to_bits));
        assert!(blend_words(&mut out,&r,5,5).is_err());
        let mut bad=r;bad[7]=0.5;assert!(blend_words(&mut out,&bad,1,5).is_err());
    }
}
