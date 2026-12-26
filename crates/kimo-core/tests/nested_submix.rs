//! Compare a real stereo submix, not marker positions or routing metadata.
use kimo_core::{
    audio,
    commands::{dispatch, Session},
    model::{Audio, Source, TrackMix},
};
use serde_json::{json, Value};
use std::{path::PathBuf, sync::Arc};

struct Temp(PathBuf);
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}
fn call(s: &mut Session, cmd: &str, a: Value) -> Value {
    dispatch(s, cmd, &a).unwrap()
}
fn fixture(tag: &str, planes: &[[f32; 2]]) -> (Session, String, Temp) {
    let f = Temp(
        std::env::temp_dir().join(format!("kimo-nested-stem-{tag}-{}.wav", std::process::id())),
    );
    let pcm: Vec<f32> = planes.iter().flatten().copied().collect();
    audio::write_wav(f.0.to_str().unwrap(), &pcm).unwrap();
    let mut s = Session::new();
    let t = call(&mut s, "add_track", json!({}))["track_id"].clone();
    let a = call(&mut s, "import_media", json!({"path":f.0}))["asset_id"].clone();
    let c = call(
        &mut s,
        "add_audio_clip",
        json!({"track_id":t,"asset_id":a,"start":0.,"duration":planes.len() as f64/48000.}),
    )["clip_id"]
        .clone();
    let g = call(&mut s, "group_clips", json!({"clip_ids":[c]}))["clip_id"]
        .as_str()
        .unwrap()
        .to_owned();
    (s, g, f)
}
#[test]
fn raw_child_bus_solo_mute_and_envelope_apply_before_the_only_master() {
    let mut pcm = vec![[0.; 2]; 12000];
    pcm[6000] = [0.8, -0.4];
    let (mut s, g, _temp) = fixture("strip", &pcm);
    let outer = s.project.tracks[0].id.clone();
    let group = s.project.find_clip_mut(&g).unwrap();
    group.audio.volume.base = 0.25;
    let Source::Precomp { tracks, .. } = &mut group.source else {
        panic!()
    };
    tracks[0].id = "dialogue unique strip".into();
    tracks[0].solo = true;
    // Peak > 1 *inside* the group; attenuation afterwards should recover it.
    // If a child/master limiter pre-clips it, the output will be too quiet.
    Arc::make_mut(&mut tracks[0].clips[0]).audio.volume.base = 4.;
    let mut decoy = tracks[0].clone();
    decoy.id = "excluded sibling".into();
    decoy.solo = false;
    tracks.push(decoy);
    let atten = TrackMix {
        gain_db: 20. * 0.5f64.log10(),
        ..Default::default()
    };
    s.project
        .track_mix
        .insert("dialogue unique strip".into(), atten.clone());
    s.project.track_mix.insert(outer, atten);
    let mix = audio::mix_strict(&s.project).unwrap();
    assert_eq!(audio::mix(&s.project), mix);
    assert!((mix[12000] - 0.2).abs() < 0.00005 && (mix[12001] + 0.1).abs() < 0.00005);
    assert!(mix[..12000].iter().chain(&mix[12002..]).all(|&v| v == 0.));
    let Source::Precomp { tracks, .. } = &mut s.project.find_clip_mut(&g).unwrap().source else {
        unreachable!()
    };
    tracks[0].solo = false;
    tracks[0].muted = true;
    tracks[1].muted = true;
    assert!(audio::mix_strict(&s.project)
        .unwrap()
        .iter()
        .all(|&v| v == 0.));
    let gc = s.project.find_clip_mut(&g).unwrap();
    gc.audio.mute = true;
    let Source::Precomp { tracks, .. } = &mut gc.source else {
        unreachable!()
    };
    tracks[0].muted = false;
    assert!(audio::mix_strict(&s.project)
        .unwrap()
        .iter()
        .all(|&v| v == 0.));
}
#[test]
fn rational_speed_has_a_passband_removes_foldover_and_respects_fractional_start() {
    use std::f64::consts::TAU;
    let tone = |hz: f64, i: usize| (0.5 * (TAU * hz * i as f64 / 48000.).sin()) as f32;
    let pcm = (0..24000)
        .map(|i| [tone(1000., i), tone(20000., i)])
        .collect::<Vec<_>>();
    let (mut s, g, _temp) = fixture("rate", &pcm);
    let c = s.project.find_clip_mut(&g).unwrap();
    c.speed = 1.5;
    c.duration = 0.25;
    c.start = 0.5 / 48000.;
    c.in_point = 0.125;
    let mix = audio::mix_strict(&s.project).unwrap();
    assert_eq!(mix.len(), 24002);
    assert_eq!(&mix[..2], &[0., 0.]); // first absolute sample is OUTSIDE the half-open instance
    let mut err = 0f32;
    let mut alias = 0f32;
    for i in 100..11900 {
        let src = 6000. + (i as f64 - 0.5) * 1.5;
        let expected = (0.5 * (TAU * 1000. * src / 48000.).sin()) as f32;
        err = err.max((mix[2 * i] - expected).abs());
        alias = alias.max(mix[2 * i + 1].abs());
    }
    assert!(err < 0.0002, "1.5x phase/amplitude error {err}");
    assert!(alias < 0.0002, "20 kHz falsely folded to 18 kHz: {alias}");
    s.project.find_clip_mut(&g).unwrap().audio = Audio {
        pitch: 3.,
        ..Default::default()
    };
    assert!(audio::mix_strict(&s.project)
        .unwrap_err()
        .to_string()
        .contains("nested audio"));
}
