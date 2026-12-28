//! Separate exact native 48/96 kHz recorder source clocks in one reviewed
//! multicam reel, and single-recorder odd-phase sample slip. Independent
//! source-word and symmetric f64 FIR reference; no engine kernel invocation.
use kimo_core::{
    commands::{Session, dispatch},
    render,
};
use serde_json::{Value, json};
use std::{
    path::{Path, PathBuf},
    process::Command,
    sync::atomic::{AtomicU64, Ordering},
};
struct Dir(PathBuf);
impl Dir {
    fn new() -> Self {
        static N: AtomicU64 = AtomicU64::new(0);
        loop {
            let p = std::env::temp_dir().join(format!(
                "kimo-multicam-range-{}-{}",
                std::process::id(),
                N.fetch_add(1, Ordering::Relaxed)
            ));
            match std::fs::create_dir(&p) {
                Ok(()) => return Self(p),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => panic!("{e}"),
            }
        }
    }
}
impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
fn op(s: &mut Session, n: &str, a: Value) -> Value {
    dispatch(s, n, &a).unwrap_or_else(|e| panic!("{n}: {e}"))
}
fn id(s: &mut Session, n: &str, a: Value, key: &str) -> String {
    op(s, n, a)[key].as_str().unwrap().to_owned()
}
fn bad(s: &mut Session, n: &str, a: Value, reason: &str) {
    let p = serde_json::to_vec(&s.project).unwrap();
    let h = (s.undo.len(), s.redo.len(), s.project.next_id);
    let e = dispatch(s, n, &a).unwrap_err();
    assert!(e.contains(reason), "{n}: {e}");
    assert_eq!(serde_json::to_vec(&s.project).unwrap(), p);
    assert_eq!((s.undo.len(), s.redo.len(), s.project.next_id), h);
}
fn t(f: i64) -> f64 {
    f as f64 * 1001. / 30000.
}
fn movie(path: &Path, seed: u8) {
    let raw = path.with_extension("rgb");
    let mut b = vec![];
    for f in 0..30u8 {
        for y in 0..32u8 {
            for x in 0..32u8 {
                b.extend([7 * f + seed, 2 * x + seed, 2 * y + f]);
            }
        }
    }
    std::fs::write(&raw, b).unwrap();
    assert!(
        Command::new("ffmpeg")
            .args([
                "-v",
                "error",
                "-nostdin",
                "-f",
                "rawvideo",
                "-pixel_format",
                "rgb24",
                "-video_size",
                "32x32",
                "-framerate",
                "30000/1001",
                "-i"
            ])
            .arg(raw)
            .args([
                "-an",
                "-c:v",
                "png",
                "-threads:v",
                "1",
                "-video_track_timescale",
                "30000"
            ])
            .arg(path)
            .status()
            .unwrap()
            .success()
    );
}
fn fresh() -> Session {
    let mut s = Session::new();
    op(
        &mut s,
        "project_set",
        json!({"width":32,"height":32,"fps":30000./1001.}),
    );
    s
}
fn sample(f: i64) -> i64 {
    (2 * f * 1001 * 48000 + 30000) / 60000
}
const END: i64 = 14;
// The existing full-project audio export covers the complete duration with
// ceil, distinct from each independently rounded fixed recorder boundary.
const PROJECT_SAMPLES: usize = ((END * 1001 * 48000 + 30000 - 1) / 30000) as usize;
fn protected(s: &mut Session) -> String {
    let tr = id(
        s,
        "add_track",
        json!({"name":"Protected exterior picture"}),
        "track_id",
    );
    for (a, b, col) in [
        (0, 1, json!([0.2, 0.1, 0.3])),
        (13, 14, json!([0.4, 0.3, 0.1])),
    ] {
        op(
            s,
            "add_clip",
            json!({"track_id":tr,"source_type":"solid","start":t(a),"duration":t(b-a),"color":col}),
        );
    }
    op(s, "set_track", json!({"track_id":tr,"locked":true}));
    tr
}
fn direct(paths: &[PathBuf], after: bool) -> Session {
    let mut s = fresh();
    protected(&mut s);
    let tr = id(
        &mut s,
        "add_track",
        json!({"name":"Independent flat cuts"}),
        "track_id",
    );
    let assets = paths[..3]
        .iter()
        .map(|p| id(&mut s, "import_media", json!({"path":p}), "asset_id"))
        .collect::<Vec<_>>();
    let cuts = if after {
        [(0, 1, 4, 3), (1, 4, 9, 5), (2, 9, 13, 8)]
    } else {
        [(0, 1, 5, 3), (1, 5, 9, 6), (2, 9, 13, 8)]
    };
    for (a, b, c, src) in cuts {
        let id = id(
            &mut s,
            "add_clip",
            json!({"track_id":tr,"asset_id":assets[a],"source_type":"media","start":t(b),"duration":t(c-b),"in_point":t(src)}),
            "clip_id",
        );
        op(&mut s, "set_audio", json!({"clip_id":id,"mute":true}));
    }
    s
}
fn frames(s: &mut Session) -> Vec<Vec<f32>> {
    render::prepare_range(&s.project, &mut s.cache, 0., t(END - 1)).unwrap();
    (0..END)
        .map(|f| render::render_frame(&s.project, t(f), &s.cache).unwrap().d)
        .collect()
}
fn exact_frames(s: &mut Session, expect: &[Vec<f32>]) {
    for (f, (actual, want)) in frames(s).iter().zip(expect).enumerate() {
        assert!(
            actual
                .iter()
                .zip(want)
                .all(|(a, b)| a.to_bits() == b.to_bits()),
            "exact independent picture {f}"
        );
    }
}
fn plan(s: &mut Session, tool: &str, req: &Value) -> Value {
    let before = serde_json::to_vec(&s.project).unwrap();
    let h = (s.undo.len(), s.redo.len(), s.project.next_id);
    let q = op(s, tool, req.clone());
    assert_eq!(serde_json::to_vec(&s.project).unwrap(), before);
    assert_eq!((s.undo.len(), s.redo.len(), s.project.next_id), h);
    q
}
fn apply_args(req: &Value, p: &Value) -> Value {
    let mut q = req.clone();
    q["expected_plan_sha256"] = p["plan_sha256"].clone();
    q
}
fn branch(path: &Path) -> Session {
    let mut s = Session::new();
    op(&mut s, "load_project", json!({"path":path}));
    s
}
const SRC48: u64 = 321;
const SRC96: u64 = 641;
fn word(i: i64, ch: usize, seed: i64) -> i32 {
    ((i * 7981 + ((i * i) % 7919) * 31 + ch as i64 * 183791 + seed * 22271) % 1900001 - 950000)
        as i32
}
fn chunk(out: &mut Vec<u8>, tag: &[u8; 4], v: &[u8]) {
    out.extend_from_slice(tag);
    out.extend_from_slice(&(v.len() as u32).to_le_bytes());
    out.extend_from_slice(v);
    if v.len() % 2 != 0 {
        out.push(0);
    }
}
/// Independent classic PCM24 BWF generator, matching production expansion's
/// explicit mono/stereo WAVE, fact count and BEXT reference.
fn bwf(path: &Path, rate: u32, channels: u16, seed: i64) {
    let n = rate as usize + 1;
    let mut v = b"WAVE".to_vec();
    let mut bext = vec![0u8; 602];
    bext[0..13].copy_from_slice(b"Test recorder");
    bext[320..330].copy_from_slice(b"2026-12-28");
    bext[330..338].copy_from_slice(b"01:02:03");
    bext[338..346].copy_from_slice(
        &u64::from(rate)
            .wrapping_mul(371)
            .wrapping_add(97)
            .to_le_bytes(),
    );
    bext[346..348].copy_from_slice(&1u16.to_le_bytes());
    chunk(&mut v, b"bext", &bext);
    let mut fmt = vec![];
    fmt.extend_from_slice(&1u16.to_le_bytes());
    fmt.extend_from_slice(&channels.to_le_bytes());
    fmt.extend_from_slice(&rate.to_le_bytes());
    fmt.extend_from_slice(&(rate * u32::from(channels) * 3).to_le_bytes());
    fmt.extend_from_slice(&(channels * 3).to_le_bytes());
    fmt.extend_from_slice(&24u16.to_le_bytes());
    chunk(&mut v, b"fmt ", &fmt);
    chunk(&mut v, b"fact", &(n as u32).to_le_bytes());
    let xml = b"<BWFXML><PROJECT>Independent test</PROJECT></BWFXML>";
    chunk(&mut v, b"iXML", xml);
    let mut raw = Vec::with_capacity(n * channels as usize * 3);
    for i in 0..n {
        for ch in 0..usize::from(channels) {
            raw.extend_from_slice(&word(i as i64, ch, seed).to_le_bytes()[..3]);
        }
    }
    chunk(&mut v, b"data", &raw);
    let mut bytes = b"RIFF".to_vec();
    bytes.extend_from_slice(&(v.len() as u32).to_le_bytes());
    bytes.extend(v);
    std::fs::write(path, bytes).unwrap();
}
fn f24(i: i64, ch: usize, seed: i64) -> f64 {
    f64::from(word(i, ch, seed)) / 8388608.
}
fn bessel(x: f64) -> f64 {
    let mut s = 1.;
    let mut power = 1.;
    let mut factorial = 1.;
    for n in 1..=64 {
        power *= x * x / 4.;
        factorial *= n as f64;
        s += power / factorial.powi(2);
    }
    s
}
fn weights() -> Vec<f64> {
    let mut v = vec![];
    for j in -128i32..=128 {
        let x = j as f64;
        let t = x / 128.;
        let f = 22500. / 96000.;
        let sinc = if j == 0 {
            2. * f
        } else {
            (2. * std::f64::consts::PI * f * x).sin() / (std::f64::consts::PI * x)
        };
        v.push(sinc * bessel(10.5 * (1. - t * t).max(0.).sqrt()) / bessel(10.5));
    }
    let sum = v.iter().sum::<f64>();
    v.iter_mut().for_each(|x| *x /= sum);
    v
}
fn oracle(in48: u64, in96: u64) -> Vec<f32> {
    let mut out = vec![0f32; PROJECT_SAMPLES * 2];
    let weights = weights();
    for i in sample(1)..sample(13) {
        let n = i - sample(1);
        let l = (f24(in48 as i64 + n, 0, 7) * std::f64::consts::FRAC_1_SQRT_2) as f32;
        let center = in96 as i64 + 2 * n;
        for ch in 0..2 {
            let y = weights
                .iter()
                .enumerate()
                .map(|(j, w)| f24(center + j as i64 - 128, ch, 19) * w)
                .sum::<f64>() as f32;
            out[(2 * i + ch as i64) as usize] = l + y;
        }
    }
    out
}
fn code(v: f32) -> i16 {
    (v.clamp(-1., 1.) * 32767.) as i16
}
fn exact_mix(s: &Session, in48: u64, in96: u64) -> Vec<f32> {
    let actual = kimo_core::audio::mix_strict(&s.project).unwrap();
    let expect = oracle(in48, in96);
    assert_eq!(actual.len(), expect.len());
    for (i, (a, b)) in actual.iter().zip(&expect).enumerate() {
        assert!(
            (a - b).abs() <= 1e-7,
            "independent native FIR {i}: {a} vs {b}"
        );
        assert_eq!(code(*a), code(*b), "independent PCM16 {i}");
    }
    actual
}
fn clip_bytes(s: &Session, id: &str) -> Vec<u8> {
    serde_json::to_vec(s.project.find_clip(id).unwrap()).unwrap()
}

#[test]
fn certified_native_48_and_96_recorders_slip_one_native_sample_without_touching_other_strips() {
    let dir = Dir::new();
    let paths = ["a.mov", "b.mov", "c.mov", "boom-48.wav", "radio-96.wav"]
        .map(|f| dir.0.join(f))
        .to_vec();
    for (i, seed) in [3, 29, 43].into_iter().enumerate() {
        movie(&paths[i], seed);
    }
    bwf(&paths[3], 48000, 1, 7);
    bwf(&paths[4], 96000, 2, 19);
    let mut s = fresh();
    protected(&mut s);
    let assets = paths
        .iter()
        .map(|p| id(&mut s, "import_media", json!({"path":p}), "asset_id"))
        .collect::<Vec<_>>();
    op(&mut s, "pin_original_media", json!({"asset_ids":assets}));
    let req = json!({"record_in_frame":1,"record_out_frame":13,
        "cameras":[
            {"role":"wide","asset_id":assets[0],"record_in_frame":0,"record_out_frame":7,"source_in_frame":2},
            {"role":"side","asset_id":assets[1],"record_in_frame":4,"record_out_frame":10,"source_in_frame":5},
            {"role":"reverse","asset_id":assets[2],"record_in_frame":8,"record_out_frame":15,"source_in_frame":7}],
        "sound":[{"role":"boom","asset_id":assets[3],"source_in_sample":SRC48,"source_clock":"native_wave","source_rate_hz":48000},
            {"role":"radio","asset_id":assets[4],"source_in_sample":SRC96,"source_clock":"native_wave","source_rate_hz":96000}],
        "picture_segments":[{"angle":0,"record_in_frame":1,"record_out_frame":5},{"angle":1,"record_in_frame":5,"record_out_frame":9},{"angle":2,"record_in_frame":9,"record_out_frame":13}]});
    let mut wrong = req.clone();
    wrong["sound"][1]["source_rate_hz"] = json!(48000);
    bad(&mut s, "plan_native_multicam_assembly", wrong, "clock/rate");
    let mut short = req.clone();
    short["sound"][1]["source_in_sample"] = json!(127);
    bad(
        &mut s,
        "plan_native_multicam_assembly",
        short,
        "FIR handles",
    );
    let q = plan(&mut s, "plan_native_multicam_assembly", &req);
    assert_eq!(q["record_in_sample"], 1602);
    assert_eq!(q["record_out_sample"], 20821);
    assert_eq!(q["fixed_audio_clips"][0]["native_pcm_clock"]["channels"], 1);
    assert_eq!(q["fixed_audio_clips"][1]["native_pcm_clock"]["rate"], 96000);
    assert_eq!(q["fixed_audio_clips"][1]["source_out_sample"], 39079);
    let a = op(
        &mut s,
        "apply_native_multicam_assembly",
        apply_args(&req, &q),
    );
    let g = a["multicam_id"].as_str().unwrap().to_owned();
    let track = a["track_id"].as_str().unwrap().to_owned();
    let mic48 = a["fixed_audio_clips"][0]["clip_id"]
        .as_str()
        .unwrap()
        .to_owned();
    let mic96 = a["fixed_audio_clips"][1]["clip_id"]
        .as_str()
        .unwrap()
        .to_owned();
    let fixed48 = clip_bytes(&s, &mic48);
    let cert = s
        .project
        .find_clip(&mic96)
        .unwrap()
        .audio
        .native_pcm_clock
        .clone();
    assert!(cert.is_some());
    let base_ref = frames(&mut direct(&paths, false));
    let changed_ref = frames(&mut direct(&paths, true));
    exact_frames(&mut s, &base_ref);
    let old_pcm = exact_mix(&s, SRC48, SRC96);
    let source48 = kimo_core::audio::decode_clip(
        paths[3].to_str().unwrap(),
        s.project.find_clip(&mic48).unwrap(),
    );
    for (i, pair) in source48.chunks_exact(2).enumerate() {
        let exact = (f24(SRC48 as i64 + i as i64, 0, 7) * std::f64::consts::FRAC_1_SQRT_2) as f32;
        assert_eq!(pair[0].to_bits(), exact.to_bits());
        assert_eq!(pair[1].to_bits(), exact.to_bits());
    }
    let base = dir.0.join("base.kimo");
    op(&mut s, "save_project", json!({"path":base}));
    let doc: Value = serde_json::from_slice(&std::fs::read(&base).unwrap()).unwrap();
    assert_eq!(doc["kimo"]["schema_version"], 26);
    let mut low = doc.clone();
    low["kimo"]["schema_version"] = json!(25);
    let downgraded = dir.0.join("schema25.kimo");
    std::fs::write(&downgraded, serde_json::to_vec(&low).unwrap()).unwrap();
    bad(
        &mut Session::new(),
        "load_project",
        json!({"path":downgraded}),
        "schema_version 26",
    );
    let slip = json!({"multicam_id":g,"recorder_clip_id":mic96,"delta_native_samples":1});
    let mut wrong = slip.clone();
    wrong["recorder_clip_id"] = a["picture_segments"][0]["clip_id"].clone();
    bad(
        &mut s,
        "plan_multicam_recorder_slip",
        wrong,
        "fixed recorder strip",
    );
    let mut short = slip.clone();
    short["delta_native_samples"] = json!(-514);
    bad(&mut s, "plan_multicam_recorder_slip", short, "FIR handles");
    let mut short = slip.clone();
    short["delta_native_samples"] = json!(100000);
    bad(
        &mut s,
        "plan_multicam_recorder_slip",
        short,
        "source window",
    );
    op(&mut s, "set_track", json!({"track_id":track,"locked":true}));
    bad(
        &mut s,
        "plan_multicam_recorder_slip",
        slip.clone(),
        "locked",
    );
    op(
        &mut s,
        "set_track",
        json!({"track_id":track,"locked":false}),
    );
    let p = plan(&mut s, "plan_multicam_recorder_slip", &slip);
    assert_eq!(p["old_source_in_sample"], 641);
    assert_eq!(p["new_source_in_sample"], 642);
    assert_eq!(p["new_source_out_sample"], 39080);
    assert_eq!(p["record_in_sample"], 1602);
    let apply = apply_args(&slip, &p);
    let mut stale = apply.clone();
    stale["delta_native_samples"] = json!(2);
    bad(&mut s, "apply_multicam_recorder_slip", stale, "stale");
    let orig = std::fs::read(&paths[4]).unwrap();
    let mut decoy = orig.clone();
    *decoy.last_mut().unwrap() ^= 1;
    let stamp = std::fs::metadata(&paths[4]).unwrap().modified().unwrap();
    let write = |v: &[u8]| {
        std::fs::write(&paths[4], v).unwrap();
        std::fs::OpenOptions::new()
            .write(true)
            .open(&paths[4])
            .unwrap()
            .set_times(std::fs::FileTimes::new().set_modified(stamp))
            .unwrap();
    };
    write(&decoy);
    bad(
        &mut s,
        "apply_multicam_recorder_slip",
        apply.clone(),
        "identity",
    );
    write(&orig);
    let history = s.undo.len();
    let refs = s
        .project
        .tracks
        .iter()
        .flat_map(|t| &t.clips)
        .filter(|c| c.id != mic96)
        .cloned()
        .collect::<Vec<_>>();
    let answer = op(&mut s, "apply_multicam_recorder_slip", apply);
    assert_eq!(s.undo.len(), history + 1);
    assert_eq!(answer["source_rate_hz"], 96000);
    assert_eq!(
        s.project.find_clip(&mic96).unwrap().audio.native_pcm_clock,
        cert
    );
    assert_eq!(clip_bytes(&s, &mic48), fixed48);
    for ref_clip in &refs {
        assert!(
            s.project
                .tracks
                .iter()
                .flat_map(|t| &t.clips)
                .any(|c| std::sync::Arc::ptr_eq(c, ref_clip))
        );
    }
    exact_frames(&mut s, &base_ref);
    let new_pcm = exact_mix(&s, SRC48, SRC96 + 1);
    assert!(
        old_pcm
            .iter()
            .zip(&new_pcm)
            .filter(|(a, b)| a.to_bits() != b.to_bits())
            .count()
            > 1000
    );
    op(&mut s, "undo", json!({}));
    exact_frames(&mut s, &base_ref);
    assert_eq!(exact_mix(&s, SRC48, SRC96), old_pcm);
    op(&mut s, "redo", json!({}));
    assert_eq!(exact_mix(&s, SRC48, SRC96 + 1), new_pcm);
    let slipped = dir.0.join("slipped.kimo");
    op(&mut s, "save_project", json!({"path":slipped}));
    let mut open = branch(&slipped);
    exact_frames(&mut open, &base_ref);
    assert_eq!(exact_mix(&open, SRC48, SRC96 + 1), new_pcm);
    // A differing fixed recorder recipe is explicitly outside the W26
    // revision merge contract, even if all other picture/source IDs agree.
    let mut current = branch(&base);
    let args = json!({"base":format!("file:{}",base.display()),"theirs":format!("file:{}",slipped.display()),"merge_profile":"verified_editorial","on_conflict":"fail","dry_run":true});
    let blocked = plan(&mut current, "project_merge", &args);
    assert_eq!(blocked["admissible"], false);
    assert!(
        blocked["blocker"]
            .as_str()
            .unwrap()
            .contains("fixed audio recipe")
    );
    // W21 re-angle with both native phase certificates carries both fixed
    // strips, and a separately saved picture-only merge stays supported.
    let fixed96 = clip_bytes(&open, &mic96);
    let reangle = json!({"multicam_id":g,"record_in_frame":4,"record_out_frame":6,"angle":1});
    let p = plan(&mut open, "plan_multicam_picture_range", &reangle);
    op(
        &mut open,
        "apply_multicam_picture_range",
        apply_args(&reangle, &p),
    );
    exact_frames(&mut open, &changed_ref);
    assert_eq!(exact_mix(&open, SRC48, SRC96 + 1), new_pcm);
    assert_eq!(clip_bytes(&open, &mic48), fixed48);
    assert_eq!(clip_bytes(&open, &mic96), fixed96);
    let reangled = dir.0.join("reangled.kimo");
    op(&mut open, "save_project", json!({"path":reangled}));
    let mut current = branch(&slipped);
    op(
        &mut current,
        "add_marker",
        json!({"time":t(10),"name":"independent editor"}),
    );
    let args = json!({"base":format!("file:{}",slipped.display()),"theirs":format!("file:{}",reangled.display()),"merge_profile":"verified_editorial","on_conflict":"fail","dry_run":true});
    let p = plan(&mut current, "project_merge", &args);
    assert_eq!(p["admissible"], true, "{p}");
    let mut apply = apply_args(&args, &p);
    apply["dry_run"] = json!(false);
    op(&mut current, "project_merge", apply);
    exact_frames(&mut current, &changed_ref);
    assert_eq!(exact_mix(&current, SRC48, SRC96 + 1), new_pcm);
    assert_eq!(clip_bytes(&current, &mic48), fixed48);
    assert_eq!(clip_bytes(&current, &mic96), fixed96);
    // A separate single 48k recorder slip changes precisely that source
    // word and does not move the previously reviewed odd/even 96k phase.
    let slip48 = json!({"multicam_id":g,"recorder_clip_id":mic48,"delta_native_samples":-1});
    let p = plan(&mut current, "plan_multicam_recorder_slip", &slip48);
    op(
        &mut current,
        "apply_multicam_recorder_slip",
        apply_args(&slip48, &p),
    );
    exact_frames(&mut current, &changed_ref);
    exact_mix(&current, SRC48 - 1, SRC96 + 1);
    assert_eq!(clip_bytes(&current, &mic96), fixed96);
}
