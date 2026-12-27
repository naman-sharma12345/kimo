//! Real local PCM dailies, no fabricated stream descriptors or timing model.
use craft_aaf::model::{CItem, Gain};
use craft_timeline::{time::TICKS_PER_SECOND, Report};
use kimo_core::{
    audio,
    commands::{dispatch, Session},
    keyframe::{Ease, Key},
};
use serde_json::{json, Value};
use std::{
    path::{Path, PathBuf},
    process::Command,
};

struct Fixture(PathBuf);
impl Fixture {
    fn new() -> Self {
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT: AtomicU64 = AtomicU64::new(0);
        // Three test bodies can start within one Windows wall-clock tick.
        // Reserve an owned directory atomically, including stale PID reuse.
        for _ in 0..1024 {
            let n = NEXT.fetch_add(1, Ordering::Relaxed);
            let p = std::env::temp_dir().join(format!("kimo-aaf-post-{}-{n}", std::process::id()));
            match std::fs::create_dir(&p) {
                Ok(()) => return Self(p),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => panic!("reserve AAF audio post fixture {}: {e}", p.display()),
            }
        }
        panic!("allocate unique AAF audio post fixture directory")
    }
    fn path(&self, s: &str) -> PathBuf {
        self.0.join(s)
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
fn ff(path: &Path, rate: u32, ch: u32, codec: &str) {
    let r = Command::new("ffmpeg")
        .args([
            "-v",
            "error",
            "-nostdin",
            "-f",
            "lavfi",
            "-i",
            &format!("sine=frequency=693:sample_rate={rate}:duration=2"),
            "-ac",
            &ch.to_string(),
            "-c:a",
            codec,
            "-write_bext",
            "1",
            "-metadata",
            "description=Test recorder",
        ])
        .arg(path)
        .output()
        .unwrap();
    assert!(r.status.success(), "{}", String::from_utf8_lossy(&r.stderr));
}
fn call(s: &mut Session, n: &str, a: Value) -> Value {
    dispatch(s, n, &a).unwrap_or_else(|e| panic!("{n}: {e}"))
}
fn t(sample: i64) -> f64 {
    sample as f64 / 48000.
}
fn clip(s: &mut Session, path: &Path, tr: &Value, start: i64, len: i64, si: i64) -> String {
    let a = call(s, "import_media", json!({"path":path}))["asset_id"].clone();
    call(
        s,
        "add_audio_clip",
        json!({"track_id":tr,"asset_id":a,"start":t(start),"duration":t(len),"in_point":t(si)}),
    )["clip_id"]
        .as_str()
        .unwrap()
        .into()
}
fn key(sample: i64, v: f64, ease: Ease) -> Key {
    Key {
        t: t(sample),
        v,
        ease,
        bez: None,
        out: None,
        inn: None,
    }
}
fn sample(t: craft_timeline::time::Tick, rate: i64) -> i64 {
    assert_eq!(t.0 % (TICKS_PER_SECOND / rate), 0);
    t.0 / (TICKS_PER_SECOND / rate)
}

#[test]
fn exact_native_pcm_aaf_sound_edits_overlap_j_l_and_gain() {
    let f = Fixture::new();
    let stereo = f.path("room tone 48.wav");
    let mono = f.path("boom 96 24-bit.wav");
    ff(&stereo, 48_000, 2, "pcm_s16le");
    ff(&mono, 96_000, 1, "pcm_s24le");
    let mut s = Session::new();
    call(
        &mut s,
        "project_set",
        json!({"fps":25,"width":64,"height":48}),
    );
    let tr = call(&mut s, "add_track", json!({"name":"Production sound"}))["track_id"].clone();
    let a = clip(&mut s, &stereo, &tr, 4801, 24000, 9601);
    let b = clip(&mut s, &mono, &tr, 20000, 9600, 4800);
    {
        let c = s.project.find_clip_mut(&a).unwrap();
        c.audio.lead = t(1);
        c.audio.tail = t(101);
        c.audio.volume.keys = vec![
            key(0, 0.25, Ease::Linear),
            key(12000, 0.75, Ease::Linear),
            key(24000, 0.5, Ease::Linear),
        ];
    }
    {
        let c = s.project.find_clip_mut(&b).unwrap();
        c.audio.volume.keys = vec![key(0, 0.5, Ease::Hold), key(4800, 0.25, Ease::Hold)];
    }
    // Muted source and silent picture must never acquire audible AAF tracks.
    let mute = clip(&mut s, &stereo, &tr, 0, 4800, 0);
    s.project.find_clip_mut(&mute).unwrap().audio.mute = true;
    let silent = f.path("silent plate.mp4");
    let ff = Command::new("ffmpeg")
        .args([
            "-v",
            "error",
            "-nostdin",
            "-f",
            "lavfi",
            "-i",
            "color=red:s=32x18:r=25:d=0.4",
            "-c:v",
            "libx264",
            "-threads",
            "1",
            "-pix_fmt",
            "yuv420p",
            "-an",
        ])
        .arg(&silent)
        .output()
        .unwrap();
    assert!(
        ff.status.success(),
        "{}",
        String::from_utf8_lossy(&ff.stderr)
    );
    let pic = call(&mut s, "import_media", json!({"path":silent}))["asset_id"].clone();
    let pic_track = call(&mut s, "add_track", json!({"name":"Picture"}))["track_id"].clone();
    call(
        &mut s,
        "add_clip",
        json!({"track_id":pic_track,"source_type":"media","asset_id":pic,"start":0.,"duration":0.4}),
    );
    call(
        &mut s,
        "add_marker",
        json!({"time":0.4,"duration":0.04,"name":"Dialog cue"}),
    );
    let expected = audio::mix_strict(&s.project).unwrap();
    let saved = serde_json::to_vec(&s.project).unwrap();
    let path = f.path("handoff.aaf");
    let r = call(&mut s, "export_aaf", json!({"path":path,"audio_post":true}));
    assert_eq!(r["sound_tracks"], 2);
    assert_eq!(r["sources"], 2);
    assert_eq!(r["clips"], 2);
    assert_eq!(r["record_rate"], 48000);
    assert_eq!(r["sequence_out_exclusive_sample"], 29600);
    assert_eq!(r["sound_out_exclusive_sample"], 29600);
    assert_eq!(r["max_gain_quantization_error"], 0.);
    assert_eq!(saved, serde_json::to_vec(&s.project).unwrap());
    let mut report = Report::default();
    let doc = craft_aaf::aaf::read(&std::fs::read(&path).unwrap(), &mut report).unwrap();
    assert!(report.is_empty(), "{report}");
    let comp = &doc.compositions[0];
    assert_eq!(comp.sample_rate, 48000);
    assert_eq!(comp.tracks.len(), 2);
    let mut found = vec![];
    for tr in &comp.tracks {
        let mut pos = 0;
        for item in &tr.items {
            match item {
                CItem::Filler(l) => pos += sample(*l, 48000),
                CItem::Clip(c) => {
                    let w = &doc.sources[c.source];
                    found.push((
                        pos,
                        sample(c.len, 48000),
                        sample(c.start, w.sample_rate as i64),
                        w.sample_rate,
                        w.bits,
                        w.channels,
                        sample(w.length, w.sample_rate as i64),
                    ));
                    let Gain::Varying { linear, points } = c.gain.as_ref().unwrap() else {
                        panic!("lost gain automation")
                    };
                    if w.sample_rate == 48000 {
                        assert!(*linear);
                        assert_eq!(
                            points
                                .iter()
                                .map(|(t, g)| (sample(*t, 48000), *g))
                                .collect::<Vec<_>>(),
                            vec![
                                (0, 0.25),
                                (1, 0.25),
                                (12001, 0.75),
                                (24001, 0.5),
                                (24102, 0.5)
                            ]
                        );
                    } else {
                        assert!(!linear);
                        assert_eq!(
                            points
                                .iter()
                                .map(|(t, g)| (sample(*t, 48000), *g))
                                .collect::<Vec<_>>(),
                            vec![(0, 0.5), (4800, 0.25), (9600, 0.25)]
                        );
                    }
                    pos += sample(c.len, 48000);
                }
                _ => panic!("overlap was transformed into a fake transition"),
            }
        }
    }
    found.sort();
    assert_eq!(
        found,
        vec![
            (4800, 24102, 9600, 48000, 16, 2, 96000),
            (20000, 9600, 9600, 96000, 24, 1, 192000)
        ]
    );
    let mut dst = Session::new();
    let i = call(
        &mut dst,
        "import_aaf",
        json!({"path":path,"audio_post":true}),
    );
    assert_eq!(i["clips"], 2);
    assert_eq!(i["markers"], 1);
    assert_eq!(dst.undo.len(), 1, "one atomic import history entry");
    let actual = audio::mix_strict(&dst.project).unwrap();
    assert_eq!(actual.len(), expected.len());
    let err = actual
        .iter()
        .zip(&expected)
        .map(|(a, b)| (a - b).abs())
        .fold(0f32, f32::max);
    assert!(err <= 2e-6, "AAF roundtrip changed actual PCM: {err}");
    // The imported subframe clip timing and independent gain survive reload.
    dst.project = serde_json::from_slice(&serde_json::to_vec(&dst.project).unwrap()).unwrap();
    let i2 = call(
        &mut Session::new(),
        "import_aaf",
        json!({"path":path,"audio_post":true,"start":t(17)}),
    );
    let edit = i2["edit_map"].as_array().unwrap();
    assert_eq!(edit[0]["record_start_sample"], 4817);
    assert_eq!(edit[1]["record_start_sample"], 20017);
    assert_eq!(edit[1]["source_in_sample"], 9600);
    // Export covers the picture's silent tail; import reports it without
    // manufacturing an audio clip.
    call(
        &mut s,
        "add_clip",
        json!({"track_id":pic_track,"source_type":"solid","color":[0.,0.,0.],
        "start":0.8,"duration":0.2}),
    );
    let longer = f.path("handoff with silent tail.aaf");
    let ext = call(
        &mut s,
        "export_aaf",
        json!({"path":longer,"audio_post":true}),
    );
    assert_eq!(ext["sequence_out_exclusive_sample"], 48000);
    let mut extended = Session::new();
    let e = call(
        &mut extended,
        "import_aaf",
        json!({"path":longer,"audio_post":true}),
    );
    assert_eq!(e["trailing_silence_samples"], 18400);
    assert_eq!(e["clips"], 2);
    // Original files remain editable linked media, not embedded or transcoded.
    std::fs::remove_file(&mono).unwrap();
    let before = serde_json::to_vec(&dst.project).unwrap();
    let undo = dst.undo.len();
    assert!(dispatch(
        &mut dst,
        "import_aaf",
        &json!({"path":path,"audio_post":true})
    )
    .is_err());
    assert_eq!(before, serde_json::to_vec(&dst.project).unwrap());
    assert_eq!(undo, dst.undo.len());
}

#[test]
fn strict_audio_post_refuses_rounding_and_unsupported_processing_before_overwrite() {
    let f = Fixture::new();
    let wav = f.path("take.wav");
    ff(&wav, 48_000, 2, "pcm_s16le");
    let mut s = Session::new();
    let tr = call(&mut s, "add_track", json!({}))["track_id"].clone();
    let a = clip(&mut s, &wav, &tr, 0, 4800, 1);
    let target = f.path("existing.aaf");
    std::fs::write(&target, b"keep existing file").unwrap();
    let p = json!({"path":target,"audio_post":true,"overwrite":true});
    s.project.find_clip_mut(&a).unwrap().in_point = t(1) + 0.25 / 48000.;
    let err = dispatch(&mut s, "export_aaf", &p).unwrap_err();
    assert!(err.contains("sample lattice"), "{err}");
    assert_eq!(std::fs::read(&target).unwrap(), b"keep existing file");
    s.project.find_clip_mut(&a).unwrap().in_point = t(1);
    s.project.find_clip_mut(&a).unwrap().audio.fade_in = t(48);
    let err = dispatch(&mut s, "export_aaf", &p).unwrap_err();
    assert!(err.contains("fades"), "{err}");
    assert_eq!(std::fs::read(&target).unwrap(), b"keep existing file");
}

#[test]
fn ntsc_linked_trim_handoff_uses_authoritative_projected_samples() {
    let f = Fixture::new();
    let video = f.path("NTSC muted picture.mkv");
    let wav = f.path("dual-system 48k.wav");
    let r = Command::new("ffmpeg")
        .args([
            "-v",
            "error",
            "-nostdin",
            "-f",
            "lavfi",
            "-i",
            "color=blue:s=32x18:r=30000/1001:d=3",
            "-an",
            "-c:v",
            "ffv1",
            "-threads",
            "1",
        ])
        .arg(&video)
        .output()
        .unwrap();
    assert!(r.status.success(), "{}", String::from_utf8_lossy(&r.stderr));
    let mut pcm = vec![0f32; 48000 * 6];
    for n in [8100usize, 35641] {
        pcm[n * 2] = 0.125;
        pcm[n * 2 + 1] = -0.0625;
    }
    audio::write_wav(wav.to_str().unwrap(), &pcm).unwrap();
    let mut s = Session::new();
    let fps = 30000. / 1001.;
    call(
        &mut s,
        "project_set",
        json!({"fps":fps,"width":64,"height":48}),
    );
    let pic_track = call(&mut s, "add_track", json!({"name":"Picture"}))["track_id"].clone();
    let sound_track = call(&mut s, "add_track", json!({"name":"Boom"}))["track_id"].clone();
    let pic = call(&mut s, "import_media", json!({"path":video}))["asset_id"].clone();
    let c = call(
        &mut s,
        "add_clip",
        json!({"track_id":pic_track,"source_type":"media","asset_id":pic,
        "start":10./fps,"duration":30./fps,"in_point":4./fps}),
    )["clip_id"]
        .as_str()
        .unwrap()
        .to_owned();
    call(&mut s, "set_audio", json!({"clip_id":c,"mute":true}));
    let snd = clip(&mut s, &wav, &sound_track, 16000, 48048, 1200);
    let group = call(
        &mut s,
        "link_av_clips",
        json!({"picture_clip_id":c,"audio_clip_ids":[snd]}),
    )["group_id"]
        .clone();
    // 5 successive 1601.6-sample frame moves must add 8008, not 5*1602.
    for _ in 0..5 {
        call(
            &mut s,
            "edit_linked_av",
            json!({"group_id":group,"kind":"move","delta_frames":1}),
        );
    }
    call(
        &mut s,
        "edit_linked_av",
        json!({"group_id":group,"kind":"trim_head","delta_frames":1}),
    );
    let info = call(&mut s, "inspect_av_links", json!({"group_id":group}));
    let sm = &info["groups"][0]["members"][1];
    assert_eq!(sm["start_sample"], 25610);
    assert_eq!(sm["end_sample"], 72056);
    assert_eq!(sm["source_in_sample"], 2802);
    // Export is a read-only sound snapshot, not a destructive unlink.
    let before = serde_json::to_vec(&s.project).unwrap();
    let path = f.path("linked conform.aaf");
    let r = call(&mut s, "export_aaf", json!({"path":path,"audio_post":true}));
    assert_eq!(r["linked_av_groups_validated"], 1);
    assert_eq!(r["clips"], 1);
    let e = &r["edit_map"][0];
    assert_eq!(e["record_start_sample"], sm["start_sample"]);
    assert_eq!(e["record_out_exclusive_sample"], sm["end_sample"]);
    assert_eq!(e["source_in_sample"], sm["source_in_sample"]);
    assert_eq!(r["sequence_out_exclusive_sample"], 72072);
    assert_eq!(before, serde_json::to_vec(&s.project).unwrap());
    let source = audio::mix_strict(&s.project).unwrap();
    assert_eq!(
        audio::mix(&s.project),
        source,
        "linked playback and strict mix use the same source clock"
    );
    let mut restored = Session::new();
    let i = call(
        &mut restored,
        "import_aaf",
        json!({"path":path,"audio_post":true}),
    );
    assert_eq!(i["trailing_silence_samples"], 16);
    assert_eq!(i["edit_map"][0]["record_start_sample"], 25610);
    assert_eq!(i["edit_map"][0]["source_in_sample"], 2802);
    assert_eq!(i["edit_map"][0]["duration_samples"], 72056 - 25610);
    assert!(
        restored.project.editorial.av_links.is_empty(),
        "sound AAF does not reconstruct picture links"
    );
    let mut result = audio::mix_strict(&restored.project).unwrap();
    assert_eq!(
        audio::mix(&restored.project),
        result,
        "native 48k WAV playback remains sample aligned after AAF import"
    );
    result.resize(source.len(), 0.);
    assert_eq!(
        result, source,
        "same actual dual-system PCM after AAF sound snapshot, terminal filler silent"
    );
    for src in [8100usize, 35641] {
        let dst = 25610 + src - 2802;
        assert!((result[dst * 2] - 0.125).abs() < 0.001);
        assert_eq!(result[(dst - 1) * 2], 0.);
    }
    // Direct library callers can bypass dispatch and damage one linked
    // member. A read-only export must validate before writing or replacing.
    s.project.find_clip_mut(&snd).unwrap().in_point += t(1);
    let unchanged = std::fs::read(&path).unwrap();
    let e = dispatch(
        &mut s,
        "export_aaf",
        &json!({"path":path,"audio_post":true,"overwrite":true}),
    )
    .unwrap_err();
    assert!(e.contains("geometry changed independently"), "{e}");
    assert_eq!(std::fs::read(&path).unwrap(), unchanged);
}

#[test]
fn embedded_essence_stream_marker_retains_legacy_read_and_rejects_invalid() {
    // An actual new self-contained AAF, not a mock of the writer. The old
    // L stream marker and the interoperable U marker describe the same
    // opaque PCM payload. Incorrect marker framing must not be accepted.
    let f = Fixture::new();
    let source = f.path("original boom.wav");
    ff(&source, 48_000, 1, "pcm_s24le");
    let mut s = Session::new();
    call(
        &mut s,
        "project_set",
        json!({"fps":25,"width":64,"height":48}),
    );
    let track = call(&mut s, "add_track", json!({"name":"Boom"}))["track_id"].clone();
    let aid = call(&mut s, "import_media", json!({"path":source}))["asset_id"].clone();
    call(
        &mut s,
        "add_audio_clip",
        json!({"asset_id":aid,"track_id":track,"start":t(4801),"duration":t(9601),"in_point":t(6001)}),
    );
    call(&mut s, "pin_original_media", json!({"asset_ids":[aid]}));
    let before = serde_json::to_vec(&s.project).unwrap();
    let dest = f.path("self contained.aaf");
    call(
        &mut s,
        "export_aaf",
        json!({"path":dest,"audio_post":true,"embedded_handles":401}),
    );
    let mut bytes = std::fs::read(dest).unwrap();
    let mut pattern = vec![b'U'];
    pattern.extend("Data-2702\0".encode_utf16().flat_map(u16::to_le_bytes));
    let found: Vec<_> = bytes
        .windows(pattern.len())
        .enumerate()
        .filter_map(|(i, v)| (v == pattern).then_some(i))
        .collect();
    assert_eq!(found.len(), 1, "one real EssenceData StreamProperty");
    let mut report = Report::default();
    let correct = craft_aaf::aaf::read(&bytes, &mut report).unwrap();
    assert!(report.is_empty());
    assert_eq!(correct.sources.len(), 1);
    assert_eq!(
        correct.sources[0].embedded.as_ref().unwrap().len(),
        10403 * 3
    );
    assert!(correct.sources[0].path.is_none());
    bytes[found[0]] = b'L';
    let mut report = Report::default();
    assert_eq!(craft_aaf::aaf::read(&bytes, &mut report).unwrap(), correct);
    assert!(report.is_empty());
    bytes[found[0]] = b'X';
    assert!(craft_aaf::aaf::read(&bytes, &mut Report::default())
        .unwrap_err()
        .to_string()
        .contains("invalid data stream byte order"));
    assert_eq!(before, serde_json::to_vec(&s.project).unwrap());
}
