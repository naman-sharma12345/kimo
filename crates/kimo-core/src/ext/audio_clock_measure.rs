//! Read-only relative recorder clock metrology. Same-pass pinned native PCM
//! windows and independently verified waveform lags; no inferred absolute
//! clock, timecode, camera genlock or automatic retiming.
use super::kit::*;
use super::audio_source_channels::{read_pinned_pcm_windows,NativeWindows};
use crate::{audio::SR,editorial::dailies,model::Project};
use std::ops::Range;
const MAX_CLOCK_SAMPLE:u64=12*3600*SR as u64;
const MIN_SPAN:u64=10*SR as u64;
const MIN_GAP:u64=2*SR as u64;

#[derive(Clone,Copy,Debug)]
struct Anchor{reference:u64,candidate:u64}
#[derive(Clone,Copy,Debug)]
struct Fit{num:u64,den:u64,max_num:i128}
fn gcd(mut x:u64,mut y:u64)->u64{while y!=0{let r=x%y;x=y;y=r;}x}
fn fit_anchors(a:&[Anchor],max_ppm:u64,max_residual:u64)->Result<Fit,String>{
    if !(3..=8).contains(&a.len())||a.iter().any(|v|v.reference>MAX_CLOCK_SAMPLE||v.candidate>MAX_CLOCK_SAMPLE){
        return Err("recorder clock fit requires 3..8 bounded observed anchor pairs".into())
    }
    if a.windows(2).any(|w|w[1].reference<=w[0].reference||w[1].candidate<=w[0].candidate||w[1].reference-w[0].reference<MIN_GAP){
        return Err("recorder clock anchors must increase on both sources and be separated by at least two seconds".into())
    }
    let first=a[0];let last=a[a.len()-1];
    let den0=last.reference-first.reference;let num0=last.candidate-first.candidate;
    if den0<MIN_SPAN||!a[1..a.len()-1].iter().any(|v|{
        let t=v.reference-first.reference;
        u128::from(t)*5>=u128::from(den0)&&u128::from(t)*5<=u128::from(den0)*4
    }){
        return Err("recorder clock fit needs at least ten seconds and an independent anchor in the central 20..80%".into())
    }
    if u128::from(num0.abs_diff(den0))*1_000_000>u128::from(den0)*u128::from(max_ppm){
        return Err(format!("observed recorder clock slope exceeds admitted {max_ppm} ppm; no affine correction inferred"))
    }
    let g=gcd(num0,den0);let num=num0/g;let den=den0/g;
    let mut max_num=0;
    for (i,&v) in a.iter().enumerate(){
        let r=residual(v,first,num,den);
        if r.abs()>i128::from(max_residual)*i128::from(den){
            return Err(format!("recorder clock anchor {i} disagrees with single affine rate by {:.3} samples (limit {max_residual}); no affine correction inferred",r as f64/den as f64))
        }
        max_num=max_num.max(r.abs());
    }
    Ok(Fit{num,den,max_num})
}
fn residual(a:Anchor,first:Anchor,num:u64,den:u64)->i128{
    (i128::from(a.candidate)-i128::from(first.candidate))*i128::from(den)
      -(i128::from(a.reference)-i128::from(first.reference))*i128::from(num)
}
fn integer(a:&Value,k:&str,default:Option<u64>,lo:u64,hi:u64)->Result<u64,String>{
    match a.get(k){
        None=>default.filter(|v|(lo..=hi).contains(v)),
        Some(v)=>v.as_u64().filter(|v|(lo..=hi).contains(v)),
    }.ok_or_else(||format!("{k} must be integer {lo}..{hi}"))
}
fn windows(a:&Value,len:u64)->Result<Vec<Anchor>,String>{
    let a=a.as_array().filter(|v|(3..=8).contains(&v.len())).ok_or("anchors needs 3..8 explicit paired native window starts")?;
    let mut out=Vec::with_capacity(a.len());
    for q in a{
        let o=q.as_object().ok_or("each recorder anchor must be an object")?;
        if o.len()!=2||o.keys().any(|k|!matches!(k.as_str(),"reference_start_sample"|"candidate_start_sample")){
            return Err("recorder anchors require exactly reference_start_sample and candidate_start_sample".into());
        }
        let reference=integer(q,"reference_start_sample",None,0,MAX_CLOCK_SAMPLE-len)?;
        let candidate=integer(q,"candidate_start_sample",None,0,MAX_CLOCK_SAMPLE-len)?;
        out.push(Anchor{reference,candidate});
    }
    if out.windows(2).any(|w|w[1].reference<w[0].reference+MIN_GAP||w[1].candidate<w[0].candidate+len){
        return Err("paired native windows must be ordered and nonoverlapping; reference starts separated by at least two seconds".into())
    }
    if out.last().unwrap().reference-out[0].reference<MIN_SPAN{
        return Err("recorder measurement windows must span at least ten seconds".into())
    }
    Ok(out)
}
fn read(p:&Project,id:&str,channel:usize,ranges:&[Range<u64>])->Result<NativeWindows,String>{
    let a=p.assets.get(id).ok_or("recorder clock source asset missing")?;
    let pin=p.editorial.pinned_media.get(id).ok_or("pin_original_media required for both recorder clock sources")?;
    if !matches!(pin.extension.as_str(),"wav"|"wave"){return Err("recorder clock measurement admits pinned native 48 kHz PCM WAVE/RF64 only".into());}
    let original=crate::media_pins::resolved_original(p,a)?;
    read_pinned_pcm_windows(&original,pin,channel,ranges)
}
// Kimo's compact JSON receipt digest: recursively sorted UTF-8 object
// keys, array order and numeric values preserved, excludes only its own
// top-level digest field. Clients use the engine-returned digest rather
// than reconstructing floating-point JSON in a different runtime.
pub(super) fn receipt_digest(v:&Value)->Result<String,String>{
    fn canonical(v:&Value)->Value{
        match v{
            Value::Object(m)=>{
                let mut keys=m.keys().collect::<Vec<_>>();keys.sort();
                Value::Object(keys.into_iter().map(|k|(k.clone(),canonical(m.get(k.as_str()).unwrap()))).collect())
            }
            Value::Array(a)=>Value::Array(a.iter().map(canonical).collect()),
            x=>x.clone(),
        }
    }
    let mut body=v.clone();
    body.as_object_mut().ok_or("recorder receipt must be an object")?.remove("receipt_sha256");
    let bytes=serde_json::to_vec(&canonical(&body)).map_err(|e|e.to_string())?;
    Ok(crate::deps::sha256_hex(&bytes))
}
pub(super) fn run(ss:&mut Session,a:&Value)->Result<Value,String>{
    let reference=str_arg(a,"reference_asset_id")?;let candidate=str_arg(a,"candidate_asset_id")?;
    if reference==candidate{return Err("recorder clock requires two distinct original recording assets".into())}
    let rc=integer(a,"reference_channel",None,0,31)? as usize;
    let cc=integer(a,"candidate_channel",None,0,31)? as usize;
    let n=integer(a,"window_samples",Some(48000),36000,96000)?;
    let lag=integer(a,"max_lag_samples",Some(2400),1,(n/4).min(12000))? as i64;
    let max_ppm=integer(a,"max_drift_ppm",Some(250),1,1000)?;
    let max_residual=integer(a,"max_residual_samples",Some(2),0,8)?;
    let threshold=a.get("min_correlation").map(|v|v.as_f64().filter(|v|v.is_finite()&&(0.6..=1.).contains(v)).ok_or("min_correlation must be finite 0.6..1")).transpose()?.unwrap_or(0.75);
    let guess=windows(&a["anchors"],n)?;
    crate::media_pins::validate(&ss.project)?;
    let ar=guess.iter().map(|a|a.reference..a.reference+n).collect::<Vec<_>>();
    let ac=guess.iter().map(|a|a.candidate..a.candidate+n).collect::<Vec<_>>();
    let ref_pin=ss.project.editorial.pinned_media.get(reference).ok_or("pin reference recorder first")?;
    let cand_pin=ss.project.editorial.pinned_media.get(candidate).ok_or("pin candidate recorder first")?;
    if ref_pin.sha256==cand_pin.sha256{return Err("identical pinned original bytes are not independent recorder-clock evidence".into())}
    let r=read(&ss.project,reference,rc,&ar)?;
    let c=read(&ss.project,candidate,cc,&ac)?;
    let mut observed=Vec::with_capacity(guess.len());let mut rows=Vec::with_capacity(guess.len());
    let mut polarity=None;
    for (i,g) in guess.iter().enumerate(){
        crate::guard::check();
        let m=dailies::correlate(&r.windows[i],&c.windows[i],lag,threshold)
            .map_err(|e|format!("recorder anchor {i}: {e}"))?;
        if m.offset.abs()>=lag{return Err(format!("recorder anchor {i} best lag hits search boundary; provide a closer candidate start or wider admitted lag"))}
        if polarity.is_some_and(|v|v!=m.polarity){
            return Err(format!("recorder anchor {i} correlation polarity changed; no single stable recording relationship inferred"))
        }
        polarity=Some(m.polarity);
        // dailies offset means candidate sample zero happens AFTER
        // reference zero. At the fixed reference center, matching index in
        // candidate is center - offset (always in window at <=1/4 lag).
        let center=n/2;
        let matched=(center as i64).checked_sub(m.offset).filter(|&v|v>=0&&(v as u64)<n).ok_or("recorder matched anchor outside candidate window")? as u64;
        let x=Anchor{reference:g.reference+center,candidate:g.candidate+matched};
        observed.push(x);
        rows.push(json!({"reference_window_start":g.reference,"candidate_window_start":g.candidate,
            "window_sample_count":n,"reference_sample":x.reference,"candidate_sample":x.candidate,
            "candidate_minus_reference_samples":x.candidate as i64-x.reference as i64,
            "candidate_zero_after_reference_zero_samples":m.offset,"peak":m.score,"competing_peak":m.second,
            "overlap_samples":m.overlap,"polarity":m.polarity,"local_offsets_samples":m.anchors
        }));
    }
    let fit=fit_anchors(&observed,max_ppm,max_residual)?;
    let first=observed[0];let last=*observed.last().unwrap();
    for (row,&x) in rows.iter_mut().zip(&observed){
        let v=residual(x,first,fit.num,fit.den);
        row["fit_residual_samples"]=json!(v as f64/fit.den as f64);
        row["fit_residual_numerator"]=json!(v.to_string());
    }
    let drift=(last.candidate as i64-last.reference as i64)-(first.candidate as i64-first.reference as i64);
    let mut receipt=json!({
        "clock_model":"candidate sample = anchor candidate + (reference sample - anchor reference) * rate_num / rate_den",
        "reference_asset_id":reference,"candidate_asset_id":candidate,"nominal_sample_rate":SR,
        "reference_source": {"sha256":r.sha256,"native_channels":r.channels,"sample_frames":r.frames,"encoding":r.encoding,"container":r.container,"channel":rc},
        "candidate_source": {"sha256":c.sha256,"native_channels":c.channels,"sample_frames":c.frames,"encoding":c.encoding,"container":c.container,"channel":cc},
        "anchor_reference_sample":first.reference,"anchor_candidate_sample":first.candidate,
        "rate_num":fit.num,"rate_den":fit.den,"relative_candidate_rate_ppm":(fit.num as f64/fit.den as f64-1.)*1_000_000.,
        "maximum_observed_residual_samples":fit.max_num as f64/fit.den as f64,
        "max_residual_samples":max_residual,"max_drift_ppm":max_ppm,"min_correlation":threshold,"max_lag_samples":lag,
        "reference_anchor_span":[first.reference,last.reference],"candidate_anchor_span":[first.candidate,last.candidate],
        "observed_constant_offset_error_samples_at_last_anchor":drift,"observed_constant_offset_error_ms_at_last_anchor":drift as f64*1000./SR as f64,
        "measurement_resolution_samples":1,"fit_residual_denominator":fit.den,"anchors":rows,
        "polarity":polarity,"automatic_edit":false,"genlock_claimed":false,
        "note":"Relative waveform alignment observed only in these measured source windows. A single affine fit is not evidence of nonlinear drift between anchors, absolute hardware rate, jam-sync, timecode or acoustic propagation differences. Source bytes were hashed in the same native read stream; no downmix, resampling, retime or project mutation."
    });
    let sha=receipt_digest(&receipt)?;
    receipt["receipt_sha256"]=json!(sha);
    Ok(receipt)
}
pub fn commands()->Vec<Command>{vec![Command{
    name:"measure_audio_recorder_clock",mutates:false,
    description:"Measure relative affine recorder-clock drift from 3..8 explicit paired windows of pinned native 48 kHz PCM WAVE/RF64, original channel ordinals. Reports measured waveform peaks, ambiguous/polarity refusals, exact rational rate, integer sample anchor pairs and residual evidence only. No editing or assumed timecode.",
    schema:obj(vec![
        ("reference_asset_id",s("pinned reference native waveform recording")),
        ("candidate_asset_id",s("distinct pinned candidate native waveform recording")),
        ("reference_channel",json!({"type":"integer","minimum":0,"maximum":31,"description":"Native zero-based recording channel ordinal"})),
        ("candidate_channel",json!({"type":"integer","minimum":0,"maximum":31,"description":"Native zero-based recording channel ordinal"})),
        ("anchors",json!({"type":"array","minItems":3,"maxItems":8,"items":{"type":"object","properties":{
            "reference_start_sample":{"type":"integer","minimum":0},"candidate_start_sample":{"type":"integer","minimum":0}},"required":["reference_start_sample","candidate_start_sample"],"additionalProperties":false},"description":"Ordered approximate corresponding native sample starts, >=10s span, separated reference windows and central independent anchor."})),
        ("window_samples",json!({"type":"integer","minimum":36000,"maximum":96000,"default":48000})),
        ("max_lag_samples",json!({"type":"integer","minimum":1,"maximum":12000,"default":2400,"description":"Candidate local search within one quarter window; boundary peaks refuse."})),
        ("min_correlation",json!({"type":"number","minimum":0.6,"maximum":1,"default":0.75})),
        ("max_drift_ppm",json!({"type":"integer","minimum":1,"maximum":1000,"default":250})),
        ("max_residual_samples",json!({"type":"integer","minimum":0,"maximum":8,"default":2}))
    ],&["reference_asset_id","candidate_asset_id","reference_channel","candidate_channel","anchors"]),run
}]}

#[cfg(test)]
mod tests{
    use super::*;
    #[test]
    fn exact_rational_fit_refuses_inconsistent_or_ambiguous_anchor_geometry(){
        let rows=[Anchor{reference:24000,candidate:24138},Anchor{reference:28824000,candidate:28825578},Anchor{reference:57624000,candidate:57627018}];
        let f=fit_anchors(&rows,250,2).unwrap();assert_eq!((f.num,f.den,f.max_num),(20001,20000,0));
        assert_eq!(residual(rows[1],rows[0],f.num,f.den),0);
        let mut bad=rows;bad[1].candidate+=20;assert!(fit_anchors(&bad,250,2).is_err());
        assert!(fit_anchors(&rows,49,2).is_err());
        let bad=[Anchor{reference:0,candidate:0},Anchor{reference:100000,candidate:100001},Anchor{reference:960000,candidate:960048}];
        assert!(fit_anchors(&bad,250,2).is_err(),"no central anchor");
        assert!(fit_anchors(&rows[..2],250,2).is_err());
    }
}
