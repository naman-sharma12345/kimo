use kimo_core::{audio,commands::{dispatch,Session},model::TimeMode};
use serde_json::{json,Value};
fn c(s:&mut Session,t:&str,a:Value)->Value{dispatch(s,t,&a).unwrap_or_else(|e|panic!("{t}: {e}"))}
fn source(i:usize)->[i16;2]{[(i%2048)as i16-1024,((i*3)%4000)as i16-2000]}
#[test]fn actual_media_reverse_matches_independent_source_samples_and_freeze_is_silent(){
    let path=std::env::temp_dir().join(format!("kimo-picture-conform-{}.wav",std::process::id()));
    let frames=48000*2;let data=(frames*4)as u32;
    let mut raw=Vec::new();raw.extend(b"RIFF");raw.extend((36+data).to_le_bytes());raw.extend(b"WAVEfmt ");
    raw.extend(16u32.to_le_bytes());raw.extend(1u16.to_le_bytes());raw.extend(2u16.to_le_bytes());raw.extend(48000u32.to_le_bytes());
    raw.extend(192000u32.to_le_bytes());raw.extend(4u16.to_le_bytes());raw.extend(16u16.to_le_bytes());raw.extend(b"data");raw.extend(data.to_le_bytes());
    for i in 0..frames{for v in source(i){raw.extend(v.to_le_bytes())}}
    std::fs::write(&path,raw).unwrap();
    let mut s=Session::new();let tr=c(&mut s,"add_track",json!({}))["track_id"].clone();
    let a=c(&mut s,"import_media",json!({"path":path}))["asset_id"].clone();
    let clip=c(&mut s,"add_clip",json!({"track_id":tr,"asset_id":a,"source_type":"media","start":0.,"duration":0.125,"in_point":0.25}))["clip_id"].as_str().unwrap().to_owned();
    c(&mut s,"set_time_mode",json!({"clip_id":clip,"mode":"reverse"}));
    for speed in [1.,1.5,0.5]{
        c(&mut s,"set_speed",json!({"clip_id":clip,"speed":speed}));
        let full=audio::mix(&s.project);assert_eq!(full,audio::mix_strict(&s.project).unwrap());assert_eq!(full.len(),12000);
        // Preview starts from the full reversed clip clock, not a separately
        // reversed forward-time subclip.
        assert_eq!(kimo_core::preview_stream::mix_window(&s.project,0.025,0.075),full[2400..7200]);
        for i in 0..6000{let src=12000.+(5999-i)as f64*speed;let n=src.floor()as usize;let u=src-n as f64;let l=source(n);let r=source(n+1);
            for ch in 0..2{let expected=((l[ch]as f64*(1.-u)+r[ch]as f64*u)/32768.)as f32;assert_eq!(full[2*i+ch].to_bits(),expected.to_bits(),"speed {speed}, sample {i}, channel {ch}")}
        }
        c(&mut s,"set_audio",json!({"clip_id":clip,"reverse":true}));assert_eq!(audio::mix(&s.project),full);
        c(&mut s,"set_audio",json!({"clip_id":clip,"reverse":false}));
    }
    s.project.find_clip_mut(&clip).unwrap().speed_curve=Some(kimo_core::keyframe::Prop::new(1.));
    assert!(audio::mix_strict(&s.project).unwrap_err().to_string().contains("picture-linked reverse"));
    s.project.find_clip_mut(&clip).unwrap().time_mode=TimeMode::Freeze{at:0.01};std::fs::remove_file(path).unwrap();
    assert_eq!(audio::mix_strict(&s.project).unwrap(),vec![0.;12000]);assert_eq!(audio::mix(&s.project),vec![0.;12000]);
}
