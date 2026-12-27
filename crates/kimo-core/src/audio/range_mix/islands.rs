//! Exact disjoint limiter history for a budget-refused ordinary sparse range.
//! The ordinary contiguous and all admitted reference paths remain unchanged.
use super::{audible,audio_view,budget,bytes,clock,conform,decode,limiter,ordinary,Clip,Project,Range,HashSet,SR};

#[derive(Clone,Copy)]
struct Span<'a> {
    clip:&'a Clip,
    path:&'a str,
    order:usize,
    begin:usize, // actual left lookahead pre-roll, not a source seek
    stop:usize,  // exclusive source support on absolute mixer clock
    off:usize,
    count:usize,
}
// Capture allocates cap+1 bytes and bounded reader/stderr scratch; charge its
// existing cap plus additional conservative metadata/queue margin. This is
// a heap admission bound, not a claim about external FFmpeg RSS.
const SCRATCH:usize=128*1024;
fn eligible(p:&Project,c:&Clip,v:&Clip)->bool{
    c.start.is_finite()&&c.start>=0.&&c.duration.is_finite()&&c.duration>0.
        &&c.in_point.is_finite()&&c.in_point>=0.&&v.in_point.is_finite()&&v.in_point>=0.
        &&c.audio.lead.is_finite()&&c.audio.tail.is_finite()&&!c.retimed()
        && c.audio.tempo_conform.is_none() && !conform::picture_conform(c)
        && c.reverse_picture.is_none() && matches!(c.time_mode,crate::model::TimeMode::Normal)
        && !crate::av_link::sound_member(p,&c.id) && ordinary(v)
}
fn span<'a>(p:&Project,clip:&'a Clip,path:&'a str,order:usize,end:usize,total:usize)->Result<Option<Result<Span<'a>,()>>,String>{
    let(v,_)=audio_view(clip);
    let off=clock(v.start,false)?;let count=clock(v.duration,false)?;
    let stop=off.saturating_add(count).min(total).min(end);
    if count==0||off>=stop{return Ok(None);}
    if !eligible(p,clip,&v){return Ok(Some(Err(())));}
    Ok(Some(Ok(Span{clip,path,order,begin:off.saturating_sub(limiter::LOOKAHEAD),stop,off,count})))
}
// Input sorted by (begin, original order). Each interval is expanded left
// by LOOKAHEAD; touching intervals must merge. If next.begin > stop, all
// remaining samples in the removed gap have *both* a silent input and a
// silent inclusive lookahead. Every source is a member of exactly one island.
fn island(s:&[Span<'_>],i:usize)->(usize,usize,usize){
    let start=s[i].begin;let mut stop=s[i].stop;let mut j=i+1;
    while j<s.len()&&s[j].begin<=stop{stop=stop.max(s[j].stop);j+=1;}
    (j,start,stop)
}
fn required(output:usize,history:usize,decode:usize)->Result<usize,String>{
    output.checked_add(history).and_then(|v|v.checked_add(decode)).and_then(|v|v.checked_add(SCRATCH))
        .ok_or_else(||"sparse audio island working size overflow".into())
}
fn decoder_bytes(count:usize)->Result<usize,String>{bytes(count.saturating_add(SR))}
fn check_live(need:usize)->Result<(),String>{
    if need>budget(){return Err("ordinary sparse audio island exceeded available memory before completion; no partial mix".into());}
    crate::guard::reserve(need);Ok(())
}

/// Some(output) is a completed exact mix. None means not admitted and the
/// caller should retain the existing reference/refusal behavior. Once any
/// source is decoded, every subsequent error is propagated; never retry a
/// partially processed island via a different path or suppress a bad source.
pub(super) fn try_mix(p:&Project,wanted:Range<usize>,end:usize,total:usize,silent:&HashSet<&str>,available:usize)->Result<Option<Vec<f32>>,String>{
    let output=bytes(wanted.len())?;
    // Observe the count and strict eligibility before allocating the
    // planner. No retained Cow<Clip> or per-clip decoded data in this plan.
    let mut n=0usize;let mut max_decode=0usize;
    for(order,(clip,path))in audible(p).enumerate(){
        crate::guard::check();if silent.contains(path){continue;}
        match span(p,clip,path,order,end,total)?{
            Some(Ok(s))=>{n=n.checked_add(1).ok_or("sparse island interval count overflow")?;max_decode=max_decode.max(decoder_bytes(s.count)?);}
            Some(Err(()))=>return Ok(None),None=>{}
        }
    }
    if n==0||max_decode>crate::color::process::decode_capture_cap(){return Ok(None);}
    // sort_unstable is in-place; one flat span vector and no separately
    // allocated per-island membership tables. Guard metadata before reserve.
    let metadata=n.checked_mul(size_of::<Span<'_>>()).ok_or("sparse island planner size overflow")?;
    let available=available.min(budget());
    if required(output,metadata,max_decode)?>available{return Ok(None);}
    crate::guard::reserve(metadata);
    let mut spans=Vec::with_capacity(n);
    for(order,(clip,path))in audible(p).enumerate(){
        crate::guard::check();if silent.contains(path){continue;}
        match span(p,clip,path,order,end,total)?{Some(Ok(s))=>spans.push(s),Some(Err(()))=>return Ok(None),None=>{}}
    }
    if spans.len()!=n{return Err("sparse audio support changed during planning".into());}
    spans.sort_unstable_by_key(|s|(s.begin,s.order));
    let mut i=0;let mut peak=0;
    while i<spans.len(){crate::guard::check();let(j,start,stop)=island(&spans,i);peak=peak.max(bytes(stop-start)?);i=j;}
    let work=required(output,peak,max_decode)?;
    // Planner metadata is already live; do not double charge it against
    // fresh budget(). Include it against the initial admission amount.
    if work.checked_add(metadata).ok_or("sparse island total size overflow")?>available||work>budget(){return Ok(None);}
    crate::guard::reserve(work);
    let mut result=vec![0f32;wanted.len()*2];let law=limiter::Law::new(-1.5);let mut gain=1.0f32;let mut cursor=0;
    let mut i=0;
    while i<spans.len(){
        crate::guard::check();let(j,start,stop)=island(&spans,i);
        // The expanded intervals proved no future peak throughout this gap.
        law.silent(&mut gain,start-cursor,crate::guard::check)?;
        check_live(required(0,bytes(stop-start)?,max_decode)?)?;
        let mut pcm=vec![0f32;(stop-start)*2];
        // Source overlaps require the same floating accumulation order as
        // the existing contiguous mixer. Sorting within this already-built
        // island does not disturb any following island's sorted boundaries.
        spans[i..j].sort_unstable_by_key(|s|s.order);
        for s in &spans[i..j]{
            crate::guard::check();
            let(v,ko)=audio_view(s.clip);
            if clock(v.start,false)?!=s.off||clock(v.duration,false)?!=s.count{return Err("sparse audio source clock changed during planning".into());}
            let cap=decoder_bytes(s.count)?;check_live(required(0,0,cap)?)?;
            let raw=decode(&p.resolve(s.path),&v,cap)?;
            for k in 0..s.count.min(raw.len()/8).min(s.stop-s.off){
                if k%32768==0{crate::guard::check();}
                let at=(s.off+k-start)*2;let f=&raw[k*8..k*8+8];
                let src=[f32::from_le_bytes(f[..4].try_into().unwrap()),f32::from_le_bytes(f[4..].try_into().unwrap())];
                if src.iter().any(|x|!x.is_finite()){return Err("nonfinite source sample in ordinary sparse audio island".into());}
                super::super::add_stereo(&v,ko,k,src,&mut pcm[at..at+2]);
                if pcm[at..at+2].iter().any(|x|!x.is_finite()){return Err("nonfinite mixed sample in ordinary sparse audio island".into());}
            }
        }
        limiter::limit_chunk_with(&mut pcm,law,&mut gain,crate::guard::reserve,crate::guard::check);
        if !gain.is_finite()||!(0.0..=1.0).contains(&gain){return Err("sparse limiter produced a nonfinite/out-of-range gain state".into());}
        let lo=start.max(wanted.start);let hi=stop.min(wanted.end);
        if lo<hi {result[(lo-wanted.start)*2..(hi-wanted.start)*2].copy_from_slice(&pcm[(lo-start)*2..(hi-start)*2]);}
        cursor=stop;i=j;
    }
    Ok(Some(result))
}

#[cfg(test)]
mod tests{
    use super::*;use crate::commands::{Session,dispatch};use serde_json::json;
    #[test]
    fn expanded_touching_edges_merge_but_a_true_gap_does_not(){
        let mut p=Session::new();let t=dispatch(&mut p,"add_track",&json!({})).unwrap()["track_id"].clone();
        let id=dispatch(&mut p,"add_clip",&json!({"track_id":t,"source_type":"solid","color":[0,0,0],"start":0,"duration":1})).unwrap()["clip_id"].clone();
        let clip=p.project.find_clip(id.as_str().unwrap()).unwrap();
        let make=|off:usize,count:usize,order:usize|Span{clip,path:"fixture",order,off,count,begin:off.saturating_sub(limiter::LOOKAHEAD),stop:off+count};
        let a=make(40,500,2);
        for gap in [limiter::LOOKAHEAD-1,limiter::LOOKAHEAD,limiter::LOOKAHEAD+1]{
            let b=make(a.stop+gap,600,0);let mut rows=[b,a];rows.sort_unstable_by_key(|s|(s.begin,s.order));
            let(j,start,stop)=island(&rows,0);assert_eq!(start,0);
            if gap<=limiter::LOOKAHEAD{assert_eq!((j,stop),(2,b.stop));rows.sort_unstable_by_key(|s|s.order);assert_eq!(rows.map(|s|s.order),[0,2]);}
            else{assert_eq!((j,stop),(1,a.stop));assert_eq!(island(&rows,1),(2,b.begin,b.stop));}
        }
        assert!(required(usize::MAX,1,1).is_err());
        assert_eq!(required(100,200,300).unwrap(),600+SCRATCH);
    }
}
