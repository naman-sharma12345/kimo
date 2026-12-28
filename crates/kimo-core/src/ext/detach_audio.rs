//! Non-destructive soundtrack separation. One command/undo entry, no media
//! transcode, and no independent approximation of the editor's source clock.
use super::kit::*;
use crate::model::{Audio, Clip, Source, TimeMode, Track};

fn audio_range(c:&Clip)->(f64,f64){
    let (c,_)=crate::audio::audio_view(c);
    (c.start,c.start+c.duration)
}
fn overlaps(a:(f64,f64),b:(f64,f64))->bool{
    a.0<b.1 && b.0<a.1
}
fn detach(ss:&mut Session,a:&Value)->Result<Value,String>{
    let id=str_arg(a,"clip_id")?.to_owned();
    let linked=a.get("linked").map(|v|v.as_bool().ok_or("linked must be boolean")).transpose()?.unwrap_or(false);
    let (ti,ci)=ss.project.tracks.iter().enumerate().find_map(|(ti,t)|
        t.clips.iter().position(|c|c.id==id).map(|ci|(ti,ci)))
        .ok_or("detach_audio requires a top-level picture clip")?;
    let track=&ss.project.tracks[ti];
    let original=track.clips[ci].clone();
    let c=&*original;
    if track.locked {return Err("source track is locked".into());}
    if crate::av_link::is_member(&ss.project,&id) {
        return Err("clip already belongs to a linked A/V group; unlink first".into());
    }
    if c.audio.mute {return Err("picture audio is already muted; detach would introduce an unintended new soundtrack".into());}
    let Source::Media{asset}= &c.source else{
        return Err("detach_audio requires file-backed picture and sound".into());
    };
    let media=ss.project.assets.get(asset).ok_or("source media asset is missing")?;
    if media.width==0||media.height==0||crate::render::is_still_path(&media.path)
        || c.props.get("audio_only").is_some_and(|p|p.base>=0.5||!p.keys.is_empty()||!p.expr.is_empty()){
        return Err("detach_audio requires a picture clip, not already separate audio or a still".into());
    }
    if c.retimed() || matches!(c.time_mode,TimeMode::Freeze{..}) {
        return Err("detach_audio supports constant-rate playing media; print a speed ramp, time-remap or held frame first".into());
    }
    if !c.start.is_finite()||c.start<0. || !c.duration.is_finite()||c.duration<=0.
        || !c.in_point.is_finite()||c.in_point<0. || !c.speed.is_finite()||!(0.1..=100.).contains(&c.speed)
        || !c.audio.lead.is_finite()||!c.audio.tail.is_finite() {
        return Err("invalid source clock or split-edit timing".into());
    }
    if c.reverse_picture.is_some() {
        // The explicit picture profile uses timestamp-repaired PCM. A
        // normal audio-only clip cannot carry this picture-only persisted
        // profile; silently clearing it would shift gap/discontinuity media.
        return Err("detach_audio cannot preserve the exact half-open reverse audio source clock on an audio-only layer; print it first".into());
    }
    if matches!(c.time_mode,TimeMode::Reverse) {
        // Preserve the existing picture-linked reverse audio's supported
        // subset; the separate audio clip retains its original
        // direction/clock and envelope.
        let x=&c.audio;
        if x.lead!=0.||x.tail!=0.||!x.effects.is_empty()||x.pitch!=0.||x.echo!=0.
            || x.highpass!=0.||x.lowpass!=0.||x.denoise!=0.||x.compress||x.speech_level!=0. {
            return Err("reverse audio with a split edit or temporal processor must be printed before detaching".into());
        }
    }
    if ss.project.surround_mix.is_some() {
        return Err("detach_audio cannot change an authored surround routing graph; print or clear the route first".into());
    }
    if ss.project.track_mix.get(&track.id).is_some_and(|s|s.gain_db!=0.||s.pan!=0.||!s.effects.is_empty()) {
        return Err("source track has a non-neutral mixer strip; print its sound before changing track routing".into());
    }
    // Moving one contribution to the adjacent track preserves the native
    // accumulation order only while no other sound on its old track
    // overlaps its effective (including J/L) interval.
    if track.clips.iter().any(|x|x.id!=id && !x.audio.mute && x.duration>0.
        && matches!(x.source,Source::Media{..}|Source::Precomp{..})
        && !(x.time_remap.is_none()&&matches!(x.time_mode,TimeMode::Freeze{..}))
        && overlaps(audio_range(c),audio_range(x))) {
        return Err("overlapping source-track sound may change the mixed sum; isolate/print that overlap before detach_audio".into());
    }
    if ss.project.editorial.multicams.values().any(|m|m.track_id==track.id)
        || ss.project.links.iter().any(|l|l.clip_id==id||l.driver_clip_id==id)
        || !ss.project.expr_scripts.is_empty() {
        return Err("detach_audio cannot infer a new route for live multicam/property/expression bindings; print or clear them first".into());
    }
    // Existing linked sound uses strict zero-origin PCM in normal previews.
    // An ordinary unlinked trim instead seeks directly to its source-in.
    // Require source zero here, so opt-in linking cannot silently change the
    // legacy sample clock. Independent detach works at nonzero in-points.
    if linked && (c.speed!=1. || !matches!(c.time_mode,TimeMode::Normal) || c.in_point!=0.
        || c.audio.lead!=0. || c.audio.tail!=0.) {
        return Err("linked detach requires a forward 1x cut at source-in zero without J/L extensions; detach independently, then explicitly link_av_clips if you want to adopt its exact source clock".into());
    }
    crate::media_pins::verify_asset(&ss.project,asset)?;
    match crate::audio::source_info(&ss.project.resolve(&media.path)) {
        Ok(_)=>{},
        Err(crate::audio::AudioError::NoAudioTrack)=>return Err("picture source has no audio stream".into()),
        Err(e)=>return Err(format!("cannot verify picture soundtrack: {e}")),
    }
    let (muted,solo)=(track.muted,track.solo);
    let label=a.get("track_name").map(|v|v.as_str().ok_or("track_name must be a string")).transpose()?
        .map(str::to_owned).unwrap_or_else(||if track.name.is_empty(){"Detached audio".into()}else{format!("{} audio",track.name)});
    if label.trim().is_empty(){return Err("track_name must not be empty".into());}
    let tid=ss.project.gen_id("track");
    // This is the only route change. Keep the same effective mute/solo, and
    // preserve picture z-order relative to every existing visible track.
    ss.project.tracks.insert(ti+1,Track{id:tid.clone(),clips:vec![],locked:false,muted,solo,name:label});
    let r=crate::commands::dispatch_nested(ss,"add_audio_clip",&json!({
        "asset_id":asset,"track_id":tid,"start":c.start,"duration":c.duration,"in_point":c.in_point
    }))?;
    let sound=r["clip_id"].as_str().ok_or("add_audio_clip returned no clip id")?.to_owned();
    let next=ss.project.find_clip_mut(&sound).ok_or("detached clip missing")?;
    next.speed=c.speed;
    next.time_mode=c.time_mode.clone();
    next.audio=c.audio.clone();
    // Do not duplicate the picture clock profile, grade, transforms, mask,
    // visual effects, transition, or editorial identity on a sound layer.
    // Transfer the audio controls, with the original picture explicitly
    // muted. Undo restores that complete original Audio state.
    ss.project.find_clip_mut(&id).ok_or("picture clip missing")?.audio=Audio{mute:true,..Default::default()};
    let group=if linked {
        Some(crate::commands::dispatch_nested(ss,"link_av_clips",&json!({"picture_clip_id":id,"audio_clip_ids":[sound]}))?["group_id"].clone())
    } else {None};
    // Check ordinary project invariants in the outer mutating transaction;
    // nested calls record no history. Any failure rolls back also new IDs.
    Ok(json!({"picture_clip_id":id,"audio_clip_id":sound,"audio_track_id":tid,"group_id":group,
        "source_asset_id":asset,"start":c.start,"duration":c.duration,"source_in":c.in_point,
        "lead":c.audio.lead,"tail":c.audio.tail,"linked":linked,"transcoded":false}))
}

pub fn commands()->Vec<Command>{vec![Command{
    name:"detach_audio",mutates:true,
    description:"Detach a video's embedded sound to a dedicated track without changing its timing, audio controls or picture. Optional linked:true adopts native exact A/V link for supported forward 1x source-zero sample-aligned cuts. No transcode; one undo. Refuses unsafe routing, overlapping audio and unsupported clocks.",
    schema:obj(vec![("clip_id",s("top-level picture media clip with audible source")),("linked",json!({"type":"boolean","description":"default false; true uses existing exact linked-A/V edit contract"})),("track_name",s("optional name for dedicated audio track"))],&["clip_id"]),
    run:detach,
}]}
