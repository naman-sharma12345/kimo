//! Explicit metadata-led, atomic source color conform. Rehearsal and commit
//! use the same current original source header + fresh source fingerprint.
use super::kit::*;
use crate::{color::source_contract::{self,Signal},keyframe::Prop,model::{Clip,Project,Source}};
use serde::Deserialize;
use std::{collections::{BTreeMap,BTreeSet},path::Path};
fn yes()->bool{true}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request{
    clip_ids:Vec<String>,
    #[serde(default="yes")]dry_run:bool,
    #[serde(default)]replace_existing:bool,
    #[serde(default)]reference_white_nits:Option<f64>,
    #[serde(default)]expect_revision:Option<String>,
    #[serde(default)]expect_plan:Option<String>,
}
#[derive(Clone)]
struct SourceReceipt{
    signal:Signal,
    stream:Value,
    fingerprint:crate::proxy::Fingerprint,
}
fn inspect_original(path:&str)->Result<SourceReceipt,String>{
    if crate::deps::seq_frame(path,0).is_some()||crate::render::is_still_path(path){return Err("declared metadata conform supports local video, not stills/sequences/RAW".into())}
    let path_buf=Path::new(path);
    let ext=path_buf.extension().and_then(|x|x.to_str()).unwrap_or("").to_ascii_lowercase();
    if !["mkv","mp4","mov"].contains(&ext.as_str()){return Err("unsupported source container for strict video color conform".into())}
    // These are explicit source-inspection operations, never playback proxies.
    let before=crate::proxy::stamp(path_buf)?;
    if before.bytes==0{return Err("empty original source".into())}
    crate::resource_limits::reserve(4 << 20)?;
    let header=crate::color::delivery::inspect_conform_video(path,&ext)?;
    let expected_demux=if ext=="mkv"{"matroska"}else{"mov"};
    if !header["container"].as_str().is_some_and(|v|v.split(',').any(|x|x==expected_demux)){
        return Err("original container does not match its supported file type".into())
    }
    let videos=header["streams"].as_array().ok_or("missing stream metadata")?.iter().filter(|v|v["codec_type"]=="video").collect::<Vec<_>>();
    if videos.len()!=1{return Err("expected exactly one declared video stream; no automatic stream selection".into())}
    let stream=videos[0];
    // A review carries bounded declarative fields; refuse pathological
    // metadata rather than replicating a huge side-data object for each clip.
    if serde_json::to_vec(stream).map_err(|e|e.to_string())?.len() > 32 * 1024 {
        return Err("source stream metadata exceeds conform review limit".into())
    }
    let signal=source_contract::classify(stream)?;
    if stream["width"].as_u64().filter(|x|*x>0).is_none()||stream["height"].as_u64().filter(|x|*x>0).is_none(){return Err("missing source dimensions".into())}
    // Full fresh streaming SHA once per unique original per explicit request.
    // This uses the proven media fingerprint helper, never a stat-cache shortcut.
    let fingerprint=crate::proxy::fingerprint(path_buf)?;
    if fingerprint.stamp!=before{return Err("source changed during header/fingerprint inspection; retry".into())}
    Ok(SourceReceipt{signal,stream:stream.clone(),fingerprint})
}
fn authored(c:&Clip,key:&str,max:usize)->Result<Option<usize>,String>{
    let Some(v)=c.props.get(key) else{return Ok(None)};
    if !v.keys.is_empty()||!v.expr.is_empty(){return Err(format!("{key} must be static; remove animation explicitly"))}
    if !v.base.is_finite()||v.base.fract()!=0.||!(0. ..=max as f64).contains(&v.base){
        return Err(format!("invalid authored {key}; correct it explicitly"))
    }
    Ok(Some(v.base as usize))
}
fn replacement(p:&Project,c:&Clip,s:&Signal,request:&Request)->Result<bool,String>{
    source_contract::validate_project_route(p,s,request.reference_white_nits)?;
    let g=authored(c,"input_gamut",7)?;let t=authored(c,"input_transfer",8)?;
    if !request.replace_existing&&(g.is_some_and(|g|g!=s.gamut)||t.is_some_and(|t|t!=s.transfer)){
        return Err("different authored input color exists; review and explicitly set replace_existing=true".into())
    }
    // Persist both static declarations even if one currently inherits the
    // same default. Later edits to project defaults cannot silently change
    // conformed footage. Exact already authored declarations are no-op.
    Ok(g!=Some(s.gamut)||t!=Some(s.transfer))
}
fn run(ss:&mut Session,a:&Value)->Result<Value,String>{
    let request:Request=serde_json::from_value(a.clone()).map_err(|e|format!("conform_input_color: {e}"))?;
    if request.clip_ids.is_empty()||request.clip_ids.len()>32{return Err("select 1..32 distinct top-level media clip IDs".into())}
    let ids=request.clip_ids.iter().collect::<BTreeSet<_>>();
    if ids.len()!=request.clip_ids.len()||request.clip_ids.iter().any(|id|id.is_empty()||id.len()>256){return Err("clip IDs must be distinct nonempty strings <=256 bytes".into())}
    if request.reference_white_nits.is_some_and(|v|!v.is_finite()||!(1. ..=10000.).contains(&v)){
        return Err("reference_white_nits requires finite 1..10000".into())
    }
    let revision=super::batch::revision(ss);
    if request.expect_revision.as_ref().is_some_and(|v|v!=&revision)||(!request.dry_run&&request.expect_revision.as_ref()!=Some(&revision)){
        return Err("project_drift: rehearse current source color conform; commit requires exact expect_revision".into())
    }
    if !request.dry_run&&request.expect_plan.as_ref().is_none_or(|v|v.len()!=64){return Err("commit requires exact expect_plan from dry_run".into())}
    let p=&ss.project;p.color_pipeline.validate()?;crate::media_pins::validate(p)?;
    let mut sources:BTreeMap<String,Result<SourceReceipt,String>>=BTreeMap::new();
    let mut rows=Vec::with_capacity(request.clip_ids.len());
    let mut edits=Vec::new();
    for cid in &request.clip_ids{
        crate::guard::check();
        let mut row=json!({"clip_id":cid,"ready":false});
        let result=(||->Result<(),String>{
            let (track,c)=p.tracks.iter().find_map(|t|t.clips.iter().find(|c|c.id==*cid).map(|c|(t,c))).ok_or("unknown or non-top-level clip; conform before grouping")?;
            let Source::Media{asset}=&c.source else{return Err("requires original media clip".into())};
            let a=p.assets.get(asset).ok_or("missing imported asset")?;
            if a.width==0||a.height==0{return Err("asset has no imported picture".into())}
            row["asset_id"]=json!(asset);
            row["declared_current"]=json!({
                "gamut":c.props.get("input_gamut").map(|x|x.base),"transfer":c.props.get("input_transfer").map(|x|x.base),
                "effective_default_gamut":p.color_pipeline.input_gamut,"effective_default_transfer":p.color_pipeline.input_transfer});
            // Reuse the verified-original path authority: no proxy, remote
            // URL, still sequence, alias with a different decoder or pathname
            // interpretation. Canonical aliases of the same file share one
            // fresh fingerprint for this explicit operation.
            let path=crate::media_pins::resolved_original(p,a)?;
            let path=path.to_str().ok_or("non-UTF8 original video path")?.to_owned();
            let source=sources.entry(path.clone()).or_insert_with(||inspect_original(&path)).as_ref().map_err(Clone::clone)?;
            row["proposed"]=serde_json::to_value(&source.signal).map_err(|e|e.to_string())?;
            row["source_fingerprint"]=serde_json::to_value(&source.fingerprint).map_err(|e|e.to_string())?;
            row["declared_header"]=source.stream.clone();
            // Honor the source identity already pinned by the editorial
            // workflow. A changed source can never be silently "accepted"
            // as a new clip color just because its current tags look valid.
            crate::media_pins::verify_fingerprint(p,asset,&source.fingerprint)?;
            row["existing_original_pin_verified"]=json!(p.editorial.pinned_media.contains_key(asset));
            if source.stream["width"].as_u64()!=Some(a.width as u64)||source.stream["height"].as_u64()!=Some(a.height as u64){
                return Err("original source grid no longer matches imported asset; reimport/relink explicitly".into())
            }
            if track.locked{return Err("clip track is locked".into())}
            let change=replacement(p,c,&source.signal,&request)?;
            row["ready"]=json!(true);row["changes"]=json!(change);
            if change{edits.push((cid.clone(),source.signal.gamut,source.signal.transfer))}
            Ok(())
        })();
        if let Err(e)=result{row["reason"]=json!(e);}
        rows.push(row);
    }
    let ready=rows.iter().all(|r|r["ready"]==true);
    let token=crate::deps::sha256_hex(&serde_json::to_vec(&(
        revision.as_str(),&request.clip_ids,request.replace_existing,request.reference_white_nits,&rows
    )).map_err(|e|e.to_string())?);
    let mut result=json!({
        "dry_run":request.dry_run,"ready":ready,"committed":false,"revision":revision,"plan":token,
        "rows":rows,"change_count":edits.len(),"unique_sources_inspected":sources.len(),
        "contract":"explicit declared video headers only; fresh full SHA on original source once per request, no locked filesystem or continuing per-render guarantee; no camera RAW, log, ICC, or dynamic HDR interpretation",
        "ordinary_defaults_changed":false,"inspection_used_proxy":false,
        "note":"Use identical ordered clip IDs/options with expect_revision + expect_plan and dry_run:false. Any unsupported clip blocks the entire batch. Pixel accuracy and camera characterization are not inferred from metadata."
    });
    if request.dry_run{result["no_history"]=json!(true);return Ok(result)}
    if request.expect_plan.as_ref()!=Some(&token){return Err("source_or_plan_drift: metadata, source bytes or reviewed options changed; rehearse again".into())}
    if !ready{return Err("conform blocked: inspect dry-run rows; nothing applied".into())}
    if edits.is_empty(){result["no_history"]=json!(true);return Ok(result)}
    let mut candidate=ss.project.clone();
    for(id,g,t)in edits{
        let c=candidate.find_clip_mut(&id).ok_or("clip disappeared during conform")?;
        c.props.insert("input_gamut".into(),Prop::new(g as f64));
        c.props.insert("input_transfer".into(),Prop::new(t as f64));
    }
    crate::color::pipeline::validate_hlg_reference_input_project(&candidate)?;
    crate::guard::check_project(&candidate,crate::guard::limits())?;
    ss.project=candidate;
    ss.cache=crate::render::Cache::new();ss.fcache.clear();
    result["committed"]=json!(true);result["history_label"]=json!("conform declared source color");
    // The command dispatcher may reconcile linked sequence/fill state
    // after an actual edit. Clients must rehearse a new plan rather than
    // trust a pre-dispatch revision as the next reviewed transaction.
    Ok(result)
}
pub fn commands()->Vec<Command>{vec![Command{
    name:"conform_input_color",mutates:true,
    description:"Rehearse or atomically conform explicit video color tags to existing managed clip input declarations. Uses original source SHA and header, verifies existing source pins, binds current project revision and exact approved plan, refuses ambiguous/unsupported tags. No automatic project defaults or display transform changes.",
    schema:{
        let mut schema=obj(vec![
        ("clip_ids",json!({"type":"array","items":{"type":"string"},"minItems":1,"maxItems":32,"uniqueItems":true})),
        ("dry_run",json!({"type":"boolean","default":true})),
        ("replace_existing",json!({"type":"boolean","default":false})),
        ("reference_white_nits",n("Explicit HDR source/project reference white, exact current value")),
        ("expect_revision",s("from approved rehearsal")),
        ("expect_plan",s("from identical approved rehearsal"))
    ],&["clip_ids"]);
        schema["additionalProperties"]=json!(false);
        schema
    },
    run
}]}
