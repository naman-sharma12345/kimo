//! Full-picture editorial exchange must preserve the actual audible source
//! routes. Generated marked test material is only an engineering waveform.
use kimo_core::{audio::mix_strict, commands::{dispatch, Session}};
use serde_json::{json,Value};
use std::path::{Path,PathBuf};

fn call(s:&mut Session,n:&str,a:Value)->Value{
    dispatch(s,n,&a).unwrap_or_else(|e|panic!("{n}: {e}"))
}
fn id(v:Value,key:&str)->String{v[key].as_str().unwrap().to_owned()}
fn session()->Session{
    let mut s=Session::new();
    call(&mut s,"project_set",json!({"width":32,"height":16,"fps":25}));
    s
}
struct Temp(PathBuf);
impl Temp {
    fn new()->Self{
        let p=std::env::temp_dir().join(format!("kimo-interchange-audio-{}-{}",std::process::id(),std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
        std::fs::create_dir(&p).unwrap();
        Self(p)
    }
}
impl Drop for Temp {fn drop(&mut self){let _=std::fs::remove_dir_all(&self.0);}}
fn fixture(path:&Path,sound:bool){
    let mut ff=std::process::Command::new("ffmpeg");
    ff.args(["-v","error","-y","-f","lavfi","-i","testsrc=size=32x16:rate=25:duration=3"]);
    if sound{
        // Time-varying, independently marked stereo: fixed sinusoid alone
        // could hide a source slip by an integer number of periods.
        ff.args(["-f","lavfi","-i","aevalsrc=0.03*sin(2*PI*(137*t+31*t*t))|0.025*cos(2*PI*(271*t+13*t*t)):s=48000:d=3","-c:a","pcm_s16le","-shortest"]);
    }
    ff.args(["-c:v","ffv1","-threads","1"]).arg(path);
    assert!(ff.status().unwrap().success());
}
fn asset(s:&mut Session,p:&Path)->String{id(call(s,"import_media",json!({"path":p})),"asset_id")}
fn track(s:&mut Session)->String{id(call(s,"add_track",json!({})),"track_id")}
fn pic(s:&mut Session,t:&str,a:&str,start:f64,duration:f64,source:f64)->String{
    id(call(s,"add_clip",json!({"track_id":t,"source_type":"media","asset_id":a,"start":start,"duration":duration,"in_point":source})),"clip_id")
}
fn snd(s:&mut Session,t:&str,a:&str,start:f64,duration:f64,source:f64,volume:f64)->String{
    id(call(s,"add_audio_clip",json!({"track_id":t,"asset_id":a,"start":start,"duration":duration,"in_point":source,"volume":volume})),"clip_id")
}
fn mute(s:&mut Session,c:&str){call(s,"set_audio",json!({"clip_id":c,"mute":true}));}
fn is_audio(c:&kimo_core::model::Clip)->bool{c.props.get("audio_only").is_some_and(|v|v.base>=0.5)}
fn check_roundtrip(s:&mut Session,d:&Path,case:&str,expect_independent:usize,expect_sounding_picture:usize){
    let want=mix_strict(&s.project).unwrap();
    for (ext,export,import) in [
        ("xml","export_timeline","import_timeline"),("fcpxml","export_timeline","import_timeline"),
        ("otio","export_timeline","import_timeline"),("aaf","export_aaf","import_aaf"),("omf","export_aaf","import_aaf"),
    ] {
        let out=d.join(format!("{case}.{ext}"));
        let result=call(s,export,json!({"path":out}));
        if !s.project.editorial.av_links.is_empty(){
            assert!(result["audio_losses"].as_array().unwrap().iter().any(|v|v["kind"]=="av_edit_constraints"),"{result}");
        }
        let mut restored=session();
        let r=call(&mut restored,import,json!({"path":out}));
        let mut got=mix_strict(&restored.project).unwrap();
        // OMF is sound only, no trailing empty picture: match Kimo's
        // native master length by extending the silent tail with zero.
        if ext=="omf" {assert!(got.len()<=want.len());got.resize(want.len(),0.);}
        assert_eq!(got.len(),want.len(),"{case} {ext}: {r}");
        let err=got.iter().zip(&want).map(|(a,b)|(a-b).abs()).fold(0.0_f32,f32::max);
        assert!(err<2e-6,"{case} {ext}: actual PCM differs by {err}; {r}");
        let clips:Vec<_>=restored.project.tracks.iter().flat_map(|t|&t.clips).collect();
        let independent=clips.iter().filter(|c|is_audio(c)&&!c.audio.mute).count();
        let embedded=clips.iter().filter(|c|!is_audio(c)&&!c.audio.mute).count();
        if ext=="omf" {
            assert_eq!(independent,expect_independent+expect_sounding_picture,"{case} {ext}: {r}");
            assert_eq!(embedded,0);
        }else{
            assert_eq!(independent,expect_independent,"{case} {ext}: {r}");
            assert_eq!(embedded,expect_sounding_picture,"{case} {ext}: {r}");
        }
        println!("{case} {ext}: {} stereo frames, max PCM error {err}, {independent} independent / {embedded} compound sound clips",got.len()/2);
    }
}

#[test]
fn active_audio_route_roundtrips_actual_pcm_without_duplicate_camera_sound(){
    if std::process::Command::new("ffmpeg").arg("-version").output().is_err(){eprintln!("ffmpeg unavailable: skipped");return;}
    let d=Temp::new(); let media=d.0.join("camera.mkv"); let quiet=d.0.join("silent.mkv");
    fixture(&media,true);fixture(&quiet,false);
    let mut s=session();let a=asset(&mut s,&media);let q=asset(&mut s,&quiet);
    let v=track(&mut s);let w=track(&mut s);let ignored=track(&mut s);
    let p=pic(&mut s,&v,&a,0.,0.4,0.4);mute(&mut s,&p);
    // Same asset and exact clock: separate A/V edit, not compound sound.
    let s0=snd(&mut s,&w,&a,0.,0.4,0.4,0.5);
    call(&mut s,"link_av_clips",json!({"picture_clip_id":p,"audio_clip_ids":[s0]}));
    let p1=pic(&mut s,&v,&a,0.4,0.4,0.8);mute(&mut s,&p1);
    snd(&mut s,&w,&a,0.4,0.4,1.2,0.75);
    let c=pic(&mut s,&v,&a,0.8,0.4,1.6);
    call(&mut s,"set_audio",json!({"clip_id":c,"volume":0.5}));
    pic(&mut s,&v,&q,1.2,0.4,0.);  // actual silent camera
    snd(&mut s,&ignored,&a,0.,1.2,0.,1.);
    call(&mut s,"set_track",json!({"track_id":ignored,"muted":true}));
    check_roundtrip(&mut s,&d.0,"muted",2,1);
    // Solo overrides mute. The only sounding source is the same ignored
    // track, even though it is explicitly muted; all picture sound is off.
    call(&mut s,"set_track",json!({"track_id":ignored,"solo":true}));
    check_roundtrip(&mut s,&d.0,"solo",1,0);
}
#[test]
fn audible_nested_mix_refuses_legacy_exchange_before_overwrite(){
    if std::process::Command::new("ffmpeg").arg("-version").output().is_err(){eprintln!("ffmpeg unavailable: skipped");return;}
    let d=Temp::new();let media=d.0.join("camera.mkv");fixture(&media,true);
    let mut s=session();let a=asset(&mut s,&media);let t=track(&mut s);
    let c=pic(&mut s,&t,&a,0.,0.4,0.);
    let group=id(call(&mut s,"group_clips",json!({"clip_ids":[c]})),"clip_id");
    assert!(mix_strict(&s.project).unwrap().iter().any(|v|v.abs()>0.001));
    for (file,tool) in [("edit.otio","export_timeline"),("edit.aaf","export_aaf")]{
        let p=d.0.join(file);std::fs::write(&p,b"previous master").unwrap();
        let e=dispatch(&mut s,tool,&json!({"path":p,"overwrite":true})).unwrap_err();
        assert!(e.contains("audible nested audio"),"{e}");
        assert_eq!(std::fs::read(p).unwrap(),b"previous master");
    }
    // Muting the group makes the unsupported audio path silent; its visual
    // placeholder can still be exchanged (the ordinary visual loss notes).
    mute(&mut s,&group);
    let r=call(&mut s,"export_timeline",json!({"path":d.0.join("silent.otio")}));
    assert!(r["notes"].as_array().unwrap().iter().any(|n|n.as_str().is_some_and(|s|s.contains("placeholder"))));
}

#[test]
fn third_party_link_with_different_source_offset_imports_independent_sound(){
    use craft_timeline::{otio,fx::Standard,ImportOptions,ExportOptions,Report,time::{Tick,TICKS_PER_SECOND}};
    if std::process::Command::new("ffmpeg").arg("-version").output().is_err(){eprintln!("ffmpeg unavailable: skipped");return;}
    let d=Temp::new();let media=d.0.join("camera.mkv");fixture(&media,true);
    let mut s=session();let a=asset(&mut s,&media);let v=track(&mut s);let w=track(&mut s);
    let p=pic(&mut s,&v,&a,0.,0.4,0.);mute(&mut s,&p);
    snd(&mut s,&w,&a,0.,0.4,0.8,0.5);
    let want=mix_strict(&s.project).unwrap();
    let file=d.0.join("edit.otio");call(&mut s,"export_timeline",json!({"path":file}));
    let text=std::fs::read_to_string(&file).unwrap();
    let mut rep=Report::default();
    let mut m=otio::import(&text,&ImportOptions{base_dir:None,name:None,catalog:&Standard,namespace:"kimo"},&mut rep).unwrap();
    let sid=m.sequences[0];let link=m.project.alloc_id();
    let seq=m.project.sequence_mut(sid).unwrap();
    seq.video_tracks[0].items[0].link=Some(link);
    // The third-party edit explicitly links replacement sound with a
    // different source-in. Remove any extra sound from the fixture so this
    // independently tests the importer's old link-only collapse bug.
    let source=Tick((0.8*TICKS_PER_SECOND as f64).round() as i64);
    for tr in &mut seq.audio_tracks {
        tr.items.retain(|i|i.source_in==source);
        for it in &mut tr.items {it.link=Some(link);}
    }
    seq.audio_tracks.retain(|t|!t.items.is_empty());
    assert_eq!(seq.audio_tracks.len(),1);
    let text=otio::export(&m.project,sid,&ExportOptions{relative_to:None,name:None,catalog:&Standard,namespace:"kimo",xmeml_version:4,fcpxml_version:Default::default()},&mut rep).unwrap();
    std::fs::write(&file,text).unwrap();
    let mut other=session();call(&mut other,"import_timeline",json!({"path":file}));
    let clips:Vec<_>=other.project.tracks.iter().flat_map(|t|&t.clips).collect();
    assert_eq!(clips.len(),2);
    assert_eq!(clips.iter().filter(|c|is_audio(c)&&!c.audio.mute).count(),1);
    assert_eq!(clips.iter().filter(|c|!is_audio(c)&&c.audio.mute).count(),1);
    let actual=mix_strict(&other.project).unwrap();assert_eq!(actual.len(),want.len());
    let max=actual.iter().zip(want).map(|(a,b)|(a-b).abs()).fold(0.0_f32,f32::max);
    assert!(max<2e-6,"linked unequal source-in changed PCM by {max}");
}

#[test]
fn disabled_xml_gain_does_not_change_pcm_and_animated_db_refuses(){
    use craft_timeline::{fcp7,otio,fx::Standard,ImportOptions,ExportOptions,Report,time::Tick,model::{Keyframe,ParamValue}};
    if std::process::Command::new("ffmpeg").arg("-version").output().is_err(){eprintln!("ffmpeg unavailable: skipped");return;}
    let d=Temp::new();let media=d.0.join("camera.mkv");fixture(&media,true);
    let mut s=session();let a=asset(&mut s,&media);let v=track(&mut s);
    let c=pic(&mut s,&v,&a,0.,0.4,0.);
    let unity=mix_strict(&s.project).unwrap();
    call(&mut s,"set_audio",json!({"clip_id":c,"volume":0.5}));
    let file=d.0.join("edit.xml");call(&mut s,"export_timeline",json!({"path":file}));
    let xml=std::fs::read_to_string(&file).unwrap();
    let effect=xml.find("<effectid>audiolevels</effectid>").unwrap();
    let filter=xml[..effect].rfind("<filter>").unwrap();
    let end=xml[effect..].find("</filter>").unwrap()+effect;
    let orig=&xml[filter..end];
    let mut disabled=if orig.contains("<enabled>TRUE</enabled>"){orig.replace("<enabled>TRUE</enabled>","<enabled>FALSE</enabled>")}
        else{orig.replacen("<filter>","<filter><enabled>FALSE</enabled>",1)};
    disabled.push_str(&xml[end..]);
    std::fs::write(&file,format!("{}{}",&xml[..filter],disabled)).unwrap();
    let mut check=session();call(&mut check,"import_timeline",json!({"path":file}));
    assert_eq!(mix_strict(&check.project).unwrap(),unity);

    // External active gain automation is expressed in dB/media-local
    // keyframes; Kimo amplitude keys are not equivalent. Refuse rather
    // than accidentally round-trip the base level alone.
    let mut rep=Report::default();
    let mut m=fcp7::import(&xml,&ImportOptions{base_dir:None,name:None,catalog:&Standard,namespace:"kimo"},&mut rep).unwrap();
    let sid=m.sequences[0];let p=m.project.sequence_mut(sid).unwrap().audio_tracks[0].items[0].effect_mut("volume").unwrap().param_mut("level").unwrap();
    p.keyframes=vec![Keyframe::new(Tick::ZERO,ParamValue::Float(-3.)),Keyframe::new(Tick(10000),ParamValue::Float(-9.))];
    let text=otio::export(&m.project,sid,&ExportOptions{relative_to:None,name:None,catalog:&Standard,namespace:"kimo",xmeml_version:4,fcpxml_version:Default::default()},&mut rep).unwrap();
    let ot=d.0.join("animated.otio");std::fs::write(&ot,text).unwrap();
    let mut new=session();let before=serde_json::to_vec(&new.project).unwrap();
    let err=dispatch(&mut new,"import_timeline",&json!({"path":ot})).unwrap_err();
    assert!(err.contains("animated dB levels"),"{err}");
    assert_eq!(serde_json::to_vec(&new.project).unwrap(),before);
}
