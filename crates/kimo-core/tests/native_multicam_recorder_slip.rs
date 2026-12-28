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
    let cuts = if after {
        [(0, 1, 4, 3), (1, 4, 9, 5), (2, 9, 13, 8)]
    } else {
        [(0, 1, 5, 3), (1, 5, 9, 6), (2, 9, 13, 8)]
    };
    direct_cuts(paths, &cuts)
}
fn direct_cuts(paths: &[PathBuf], cuts: &[(usize, i64, i64, i64)]) -> Session {
    let mut s = fresh();
    protected(&mut s);
    let tr = id(
        &mut s,
        "add_track",
        json!({"name":"Independent flat cuts"}),
        "track_id",
    );
    let count = cuts.iter().map(|(angle, _, _, _)| angle + 1).max().unwrap();
    let assets = paths[..count]
        .iter()
        .map(|p| id(&mut s, "import_media", json!({"path":p}), "asset_id"))
        .collect::<Vec<_>>();
    for &(a, b, c, src) in cuts {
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
fn oracle_range(in48: u64, in96: u64, first: i64, end: i64) -> Vec<f32> {
    let mut out = vec![0f32; PROJECT_SAMPLES * 2];
    let weights = weights();
    for i in sample(first)..sample(end) {
        let n = i - sample(first);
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
    exact_mix_range(s, in48, in96, 1, 13)
}
fn exact_mix_range(s: &Session, in48: u64, in96: u64, lo: i64, hi: i64) -> Vec<f32> {
    let actual = kimo_core::audio::mix_strict(&s.project).unwrap();
    let expect = oracle_range(in48, in96, lo, hi);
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

#[test]
fn resized_multicam_keeps_full_inventory_stable_cuts_and_independently_rounded_native_phase() {
    let dir = Dir::new();
    let paths = ["a.mov", "b.mov", "c.mov", "boom.wav", "radio.wav"].map(|f| dir.0.join(f));
    for (i, seed) in [3, 29, 43].into_iter().enumerate() {
        movie(&paths[i], seed);
    }
    bwf(&paths[3], 48000, 1, 7);
    bwf(&paths[4], 96000, 2, 19);
    let mut s = fresh();
    let exterior = protected(&mut s);
    let ids = paths
        .iter()
        .map(|p| id(&mut s, "import_media", json!({"path":p}), "asset_id"))
        .collect::<Vec<_>>();
    op(&mut s, "pin_original_media", json!({"asset_ids":ids}));
    const A: u64 = 4701;
    const B: u64 = 9403; // odd 96 kHz phase, including across an NTSC head extension.
    let req = json!({"record_in_frame":1,"record_out_frame":13,
        "cameras":[
            {"role":"wide","asset_id":ids[0],"record_in_frame":0,"record_out_frame":7,"source_in_frame":2},
            {"role":"side","asset_id":ids[1],"record_in_frame":4,"record_out_frame":10,"source_in_frame":5},
            {"role":"reverse","asset_id":ids[2],"record_in_frame":8,"record_out_frame":15,"source_in_frame":7}],
        "sound":[{"role":"boom","asset_id":ids[3],"source_in_sample":A,"source_clock":"native_wave","source_rate_hz":48000},
                 {"role":"radio","asset_id":ids[4],"source_in_sample":B,"source_clock":"native_wave","source_rate_hz":96000}],
        "picture_segments":[{"angle":0,"record_in_frame":1,"record_out_frame":5},{"angle":1,"record_in_frame":5,"record_out_frame":9},{"angle":2,"record_in_frame":9,"record_out_frame":13}]});
    let reviewed = plan(&mut s, "plan_native_multicam_assembly", &req);
    let built = op(
        &mut s,
        "apply_native_multicam_assembly",
        apply_args(&req, &reviewed),
    );
    let gid = built["multicam_id"].as_str().unwrap();
    let tid = built["track_id"].as_str().unwrap();
    let g0 = s.project.editorial.multicams[gid].clone();
    let exterior_state = serde_json::to_vec(
        s.project
            .tracks
            .iter()
            .find(|tr| tr.id == exterior)
            .unwrap(),
    )
    .unwrap();
    let seg = |angle: usize, a: i64, b: i64| json!({"angle":angle,"record_in_frame":a,"record_out_frame":b});
    let ask = |lo: i64, hi: i64, head: Vec<Value>, tail: Vec<Value>| json!({"multicam_id":gid,"record_in_frame":lo,"record_out_frame":hi,"head_segments":head,"tail_segments":tail});
    let do_resize = |s: &mut Session, q: &Value| {
        let a = plan(s, "plan_multicam_record_resize", q);
        op(s, "apply_multicam_record_resize", apply_args(q, &a))
    };
    let base = dir.0.join("base.kimo");
    op(&mut s, "save_project", json!({"path":base}));
    let base_pcm = exact_mix(&s, A, B);
    let flat = frames(&mut direct(&paths, false));
    exact_frames(&mut s, &flat);
    let noop = ask(1, 13, vec![], vec![]);
    let depth = s.undo.len();
    let reply = do_resize(&mut s, &noop);
    assert_eq!(reply["no_history"], true);
    assert_eq!(s.undo.len(), depth);
    assert!(!s.project.editorial.multicams[gid].retained_camera_availability);
    let middle = s
        .project
        .tracks
        .iter()
        .find(|tr| tr.id == tid)
        .unwrap()
        .clips[1]
        .clone();
    let initial_ids = built["picture_segments"]
        .as_array()
        .unwrap()
        .iter()
        .map(|q| q["clip_id"].as_str().unwrap().to_owned())
        .collect::<Vec<_>>();
    // Interior segment is the *same* Arc (not merely equal JSON); both trimmed boundaries preserve their original IDs.
    let q = do_resize(&mut s, &ask(2, 12, vec![], vec![]));
    assert_eq!(q["picture_segments"][1]["unchanged"], true);
    let tr = s.project.tracks.iter().find(|tr| tr.id == tid).unwrap();
    assert!(std::sync::Arc::ptr_eq(&middle, &tr.clips[1]));
    assert_eq!(
        tr.clips[..3].iter().map(|c| &c.id).collect::<Vec<_>>(),
        initial_ids.iter().collect::<Vec<_>>()
    );
    op(&mut s, "undo", json!({}));
    let trim = ask(8, 12, vec![], vec![]);
    bad(
        &mut s,
        "plan_multicam_record_resize",
        ask(13, 14, vec![], vec![]),
        "overlap",
    );
    bad(
        &mut s,
        "plan_multicam_record_resize",
        ask(8, 12, vec![seg(1, 8, 9)], vec![]),
        "contiguous",
    );
    op(&mut s, "set_track", json!({"track_id":tid,"locked":true}));
    bad(
        &mut s,
        "plan_multicam_record_resize",
        trim.clone(),
        "locked",
    );
    op(&mut s, "set_track", json!({"track_id":tid,"locked":false}));
    let q = plan(&mut s, "plan_multicam_record_resize", &trim);
    let mut stale = apply_args(&trim, &q);
    stale["record_in_frame"] = json!(7);
    bad(&mut s, "apply_multicam_record_resize", stale, "stale");
    let history = s.undo.len();
    let r = op(
        &mut s,
        "apply_multicam_record_resize",
        apply_args(&trim, &q),
    );
    assert_eq!(s.undo.len(), history + 1);
    assert_eq!(r["camera_availability"][0]["overlaps_new_group"], false);
    let g = &s.project.editorial.multicams[gid];
    assert!(g.retained_camera_availability);
    assert_eq!(
        serde_json::to_vec(&g.angles[..3]).unwrap(),
        serde_json::to_vec(&g0.angles[..3]).unwrap()
    );
    assert_eq!(r["picture_segments"][0]["clip_id"], initial_ids[1]);
    assert_eq!(r["picture_segments"][1]["clip_id"], initial_ids[2]);
    let delta = (sample(8) - sample(1)) as u64;
    assert_eq!(r["record_in_sample"], sample(8));
    assert_eq!(r["record_out_sample"], sample(12));
    for (i, (origin, rate)) in [(A + delta, 48000), (B + 2 * delta, 96000)]
        .into_iter()
        .enumerate()
    {
        assert_eq!(r["fixed_audio_clips"][i]["source_in_sample"], origin);
        let ar = &g.angles[3 + i];
        assert_eq!(
            ar.audio.native_pcm_clock,
            g0.angles[3 + i].audio.native_pcm_clock
        );
        assert_eq!(ar.id, g0.angles[3 + i].id);
        assert_eq!(ar.name, g0.angles[3 + i].name);
        assert_eq!((ar.in_point * rate as f64).round() as u64, origin);
        assert_eq!(
            r["fixed_audio_clips"][i]["clip_id"],
            built["fixed_audio_clips"][i]["clip_id"]
        );
    }
    let cropped = frames(&mut direct_cuts(&paths, &[(1, 8, 9, 9), (2, 9, 12, 8)]));
    exact_frames(&mut s, &cropped);
    let trim_pcm = exact_mix_range(&s, A + delta, B + 2 * delta, 8, 12);
    let keep = 2 * sample(8) as usize..2 * sample(12) as usize;
    assert_eq!(&base_pcm[keep.clone()], &trim_pcm[keep]);
    op(&mut s, "undo", json!({}));
    exact_frames(&mut s, &flat);
    assert_eq!(exact_mix(&s, A, B), base_pcm);
    op(&mut s, "redo", json!({}));
    exact_frames(&mut s, &cropped);
    let saved = dir.0.join("trimmed.kimo");
    op(&mut s, "save_project", json!({"path":saved}));
    let doc: Value = serde_json::from_slice(&std::fs::read(&saved).unwrap()).unwrap();
    assert_eq!(doc["kimo"]["schema_version"], 27);
    let mut low = doc.clone();
    low["kimo"]["schema_version"] = json!(26);
    let broken = dir.0.join("low.kimo");
    std::fs::write(&broken, serde_json::to_vec(&low).unwrap()).unwrap();
    bad(
        &mut Session::new(),
        "load_project",
        json!({"path":broken}),
        "schema_version 27",
    );
    let mut no_profile = doc.clone();
    no_profile["editorial"]["multicams"][gid]
        .as_object_mut()
        .unwrap()
        .remove("retained_camera_availability");
    std::fs::write(&broken, serde_json::to_vec(&no_profile).unwrap()).unwrap();
    bad(
        &mut Session::new(),
        "load_project",
        json!({"path":broken}),
        "availability does not overlap",
    );
    let mut open = branch(&saved);
    exact_frames(&mut open, &cropped);
    assert_eq!(
        exact_mix_range(&open, A + delta, B + 2 * delta, 8, 12),
        trim_pcm
    );
    let reangle = json!({"multicam_id":gid,"record_in_frame":8,"record_out_frame":9,"angle":2});
    let p = plan(&mut open, "plan_multicam_picture_range", &reangle);
    op(
        &mut open,
        "apply_multicam_picture_range",
        apply_args(&reangle, &p),
    );
    exact_mix_range(&open, A + delta, B + 2 * delta, 8, 12);
    op(&mut open, "undo", json!({}));
    let mut base_session = branch(&base);
    let merge = json!({"base":format!("file:{}",base.display()),"theirs":format!("file:{}",saved.display()),"merge_profile":"verified_editorial","on_conflict":"fail","dry_run":true});
    let denied = plan(&mut base_session, "project_merge", &merge);
    assert_eq!(denied["admissible"], false);
    assert!(
        denied["blocker"]
            .as_str()
            .unwrap()
            .contains("fixed audio recipe")
    );
    bad(
        &mut open,
        "plan_multicam_record_resize",
        ask(1, 13, vec![], vec![seg(2, 12, 13)]),
        "missing explicit",
    );
    bad(
        &mut open,
        "plan_multicam_record_resize",
        ask(1, 13, vec![seg(0, 1, 8)], vec![seg(2, 12, 13)]),
        "picture angle handles",
    );
    let untrim = ask(
        1,
        13,
        vec![seg(0, 1, 5), seg(1, 5, 8)],
        vec![seg(2, 12, 13)],
    );
    let review = plan(&mut open, "plan_multicam_record_resize", &untrim);
    // The entirely off-reel camera is still pinned. A same-size same-mtime
    // replacement cannot cause a partially applied extension.
    let original = std::fs::read(&paths[0]).unwrap();
    let stamp = std::fs::metadata(&paths[0]).unwrap().modified().unwrap();
    let swap = |b: &[u8]| {
        std::fs::write(&paths[0], b).unwrap();
        std::fs::OpenOptions::new()
            .write(true)
            .open(&paths[0])
            .unwrap()
            .set_times(std::fs::FileTimes::new().set_modified(stamp))
            .unwrap();
    };
    let mut impostor = original.clone();
    *impostor.last_mut().unwrap() ^= 1;
    swap(&impostor);
    bad(
        &mut open,
        "apply_multicam_record_resize",
        apply_args(&untrim, &review),
        "identity",
    );
    swap(&original);
    let back = do_resize(&mut open, &untrim);
    assert_eq!(back["picture_segments"][1]["clip_id"], initial_ids[1]);
    assert_eq!(back["picture_segments"][2]["clip_id"], initial_ids[2]);
    assert_eq!(back["fixed_audio_clips"][1]["source_in_sample"], B);
    exact_frames(&mut open, &flat);
    assert_eq!(exact_mix(&open, A, B), base_pcm);
    assert!(open.project.editorial.multicams[gid].retained_camera_availability);
    let ext = ask(0, 14, vec![seg(0, 0, 1)], vec![seg(2, 13, 14)]);
    let bigger = do_resize(&mut open, &ext);
    // R(14)=22422 even though R(13)+R(1)=22423.
    assert_ne!(sample(14), sample(13) + sample(1));
    let ab = A - sample(1) as u64;
    let bb = B - 2 * sample(1) as u64;
    assert_eq!(bigger["fixed_audio_clips"][1]["source_in_sample"], bb);
    assert_eq!(
        bigger["fixed_audio_clips"][1]["source_out_sample"],
        bb + 2 * sample(14) as u64
    );
    let longer = frames(&mut direct_cuts(
        &paths,
        &[(0, 0, 5, 2), (1, 5, 9, 6), (2, 9, 14, 8)],
    ));
    exact_frames(&mut open, &longer);
    let extended = exact_mix_range(&open, ab, bb, 0, 14);
    let keep = 2 * sample(1) as usize..2 * sample(13) as usize;
    assert_eq!(&extended[keep.clone()], &base_pcm[keep]);
    assert_eq!(
        serde_json::to_vec(
            open.project
                .tracks
                .iter()
                .find(|tr| tr.id == exterior)
                .unwrap()
        )
        .unwrap(),
        exterior_state
    );
    // Make the left-hand 96k filter just one sample short; the checked
    // center is well inside the WAVE, but a real symmetric FIR halo is not.
    let mut thin = branch(&base);
    let shift = 2 * sample(1) + 127 - B as i64;
    let mic = built["fixed_audio_clips"][1]["clip_id"].clone();
    let slip = json!({"multicam_id":gid,"recorder_clip_id":mic,"delta_native_samples":shift});
    let q = plan(&mut thin, "plan_multicam_recorder_slip", &slip);
    op(
        &mut thin,
        "apply_multicam_recorder_slip",
        apply_args(&slip, &q),
    );
    bad(&mut thin, "plan_multicam_record_resize", ext, "FIR handles");
}

#[test]
fn managed_camera_online_replace_reaches_all_live_cuts_and_retained_off_reel_handles() {
    let dir = Dir::new();
    let paths = [
        "a.mov",
        "b.mov",
        "c.mov",
        "online.mov",
        "alpha.mov",
        "aspect.mov",
        "unpinned.mov",
        "boom.wav",
        "radio.wav",
    ]
    .map(|f| dir.0.join(f));
    for (i, seed) in [3, 29, 43, 11, 17, 21, 25].into_iter().enumerate() {
        movie(&paths[i], seed);
    }
    // Independently alter source types without changing record timing/raster.
    let alter = |from: &Path, to: &Path, args: &[&str]| {
        assert!(
            Command::new("ffmpeg")
                .args(["-nostdin", "-v", "error", "-y", "-i"])
                .arg(from)
                .args(args)
                .arg(to)
                .status()
                .unwrap()
                .success()
        );
    };
    alter(
        &paths[3],
        &paths[4],
        &[
            "-an",
            "-c:v",
            "png",
            "-pix_fmt",
            "rgba",
            "-threads:v",
            "1",
            "-video_track_timescale",
            "30000",
        ],
    );
    alter(
        &paths[3],
        &paths[5],
        &[
            "-an",
            "-c:v",
            "copy",
            "-aspect",
            "2:1",
            "-video_track_timescale",
            "30000",
        ],
    );
    bwf(&paths[7], 48000, 1, 7);
    bwf(&paths[8], 96000, 2, 19);
    let mut s = fresh();
    protected(&mut s);
    let ids = paths
        .iter()
        .map(|p| id(&mut s, "import_media", json!({"path":p}), "asset_id"))
        .collect::<Vec<_>>();
    op(
        &mut s,
        "pin_original_media",
        json!({"asset_ids":ids.iter().enumerate().filter(|(i,_)|*i!=6).map(|(_,id)|id).collect::<Vec<_>>() }),
    );
    const A: u64 = 4701;
    const B: u64 = 9403;
    let req = json!({"record_in_frame":1,"record_out_frame":13,
        "cameras":[{"role":"wide","asset_id":ids[0],"record_in_frame":0,"record_out_frame":9,"source_in_frame":2},
            {"role":"side","asset_id":ids[1],"record_in_frame":2,"record_out_frame":8,"source_in_frame":5},
            {"role":"reverse","asset_id":ids[2],"record_in_frame":8,"record_out_frame":15,"source_in_frame":7}],
        "sound":[{"role":"boom","asset_id":ids[7],"source_in_sample":A,"source_clock":"native_wave","source_rate_hz":48000},
                 {"role":"radio","asset_id":ids[8],"source_in_sample":B,"source_clock":"native_wave","source_rate_hz":96000}],
        "picture_segments":[{"angle":0,"record_in_frame":1,"record_out_frame":3},{"angle":1,"record_in_frame":3,"record_out_frame":6},
            {"angle":0,"record_in_frame":6,"record_out_frame":8},{"angle":2,"record_in_frame":8,"record_out_frame":13}]});
    let pq = plan(&mut s, "plan_native_multicam_assembly", &req);
    let assembled = op(
        &mut s,
        "apply_native_multicam_assembly",
        apply_args(&req, &pq),
    );
    let gid = assembled["multicam_id"].as_str().unwrap();
    let tid = assembled["track_id"].as_str().unwrap();
    let g0 = s.project.editorial.multicams[gid].clone();
    let original_tracks = s.project.tracks.clone();
    let current_cut = |s: &Session, i: usize| {
        s.project.tracks.iter().find(|t| t.id == tid).unwrap().clips[i].clone()
    };
    let shot_ids = (0..4)
        .map(|i| current_cut(&s, i).id.clone())
        .collect::<Vec<_>>();
    let base = dir.0.join("base.kimo");
    op(&mut s, "save_project", json!({"path":base}));
    let baseline = frames(&mut direct_cuts(
        &paths,
        &[(0, 1, 3, 3), (1, 3, 6, 6), (0, 6, 8, 8), (2, 8, 13, 7)],
    ));
    let expected = frames(&mut direct_cuts(
        &paths,
        &[(3, 1, 3, 12), (1, 3, 6, 6), (3, 6, 8, 17), (2, 8, 13, 7)],
    ));
    exact_frames(&mut s, &baseline);
    let pcm = exact_mix(&s, A, B);
    for f in 0..END as usize {
        assert_eq!(baseline[f] == expected[f], !matches!(f, 1 | 2 | 6 | 7));
    }
    let q = json!({"multicam_id":gid,"camera_recipe_clip_id":g0.angles[0].id,"replacement_asset_id":ids[3],"replacement_source_in_frame":11});
    let tool = "plan_multicam_camera_replace";
    let apply = "apply_multicam_camera_replace";
    let different = |asset: &str| {
        let mut p = q.clone();
        p["replacement_asset_id"] = json!(asset);
        p
    };
    bad(&mut s, tool, different(&ids[6]), "reviewed full pin");
    bad(&mut s, tool, different(&ids[4]), "matching declared native");
    bad(
        &mut s,
        tool,
        different(&ids[5]),
        "online picture replacement",
    );
    let mut wrong = q.clone();
    wrong["camera_recipe_clip_id"] = json!(g0.angles[3].id);
    bad(&mut s, tool, wrong, "stable managed picture camera recipe");
    let mut wrong = q.clone();
    wrong["camera_recipe_clip_id"] = json!(shot_ids[0]);
    bad(&mut s, tool, wrong, "stable managed picture camera recipe");
    let mut short = q.clone();
    short["replacement_source_in_frame"] = json!(22);
    bad(&mut s, tool, short, "complete retained camera availability");
    let mut nop = different(&ids[0]);
    nop["replacement_source_in_frame"] = json!(2);
    let h = s.undo.len();
    let p = plan(&mut s, tool, &nop);
    let r = op(&mut s, apply, apply_args(&nop, &p));
    assert_eq!(r["no_history"], true);
    assert_eq!(s.undo.len(), h);
    op(&mut s, "set_track", json!({"track_id":tid,"locked":true}));
    bad(&mut s, tool, q.clone(), "locked");
    op(&mut s, "set_track", json!({"track_id":tid,"locked":false}));
    let review = plan(&mut s, tool, &q);
    assert_eq!(review["selected_live_cuts"].as_array().unwrap().len(), 2);
    assert_eq!(review["availability_in_frame"], 0);
    assert_eq!(review["availability_out_frame"], 9);
    assert_eq!(review["selected_live_cuts"][1]["new_source_in_frame"], 17);
    let mut stale = apply_args(&q, &review);
    stale["replacement_source_in_frame"] = json!(10);
    bad(&mut s, apply, stale, "stale");
    for file in [&paths[0], &paths[3]] {
        let data = std::fs::read(file).unwrap();
        let stamp = std::fs::metadata(file).unwrap().modified().unwrap();
        let swap = |b: &[u8]| {
            std::fs::write(file, b).unwrap();
            std::fs::OpenOptions::new()
                .write(true)
                .open(file)
                .unwrap()
                .set_times(std::fs::FileTimes::new().set_modified(stamp))
                .unwrap();
        };
        let mut decoy = data.clone();
        *decoy.last_mut().unwrap() ^= 1;
        swap(&decoy);
        bad(&mut s, apply, apply_args(&q, &review), "identity");
        swap(&data);
    }
    let before = (0..6).map(|i| current_cut(&s, i)).collect::<Vec<_>>();
    let h = s.undo.len();
    let answer = op(&mut s, apply, apply_args(&q, &review));
    assert_eq!(s.undo.len(), h + 1);
    assert_eq!(answer["old_asset_id"], ids[0]);
    assert_eq!(answer["new_asset_id"], ids[3]);
    for i in 0..6 {
        let c = current_cut(&s, i);
        assert_eq!(c.id, before[i].id);
        assert_eq!(c.start.to_bits(), before[i].start.to_bits());
        assert_eq!(c.duration.to_bits(), before[i].duration.to_bits());
        assert_eq!(std::sync::Arc::ptr_eq(&before[i], &c), i != 0 && i != 2);
    }
    let g = &s.project.editorial.multicams[gid];
    assert_eq!(g.switches, g0.switches);
    assert_eq!(g.generated_ids, g0.generated_ids);
    assert_eq!(
        serde_json::to_vec(&g.angles[1..]).unwrap(),
        serde_json::to_vec(&g0.angles[1..]).unwrap()
    );
    assert_eq!(g.angles[0].id, g0.angles[0].id);
    assert_eq!(g.angles[0].name, g0.angles[0].name);
    assert_eq!(
        g.angles[0].duration.to_bits(),
        g0.angles[0].duration.to_bits()
    );
    assert_eq!(
        serde_json::to_vec(&s.project.tracks[0]).unwrap(),
        serde_json::to_vec(&original_tracks[0]).unwrap()
    );
    assert_eq!(exact_mix(&s, A, B), pcm);
    exact_frames(&mut s, &expected);
    op(&mut s, "undo", json!({}));
    exact_frames(&mut s, &baseline);
    assert_eq!(exact_mix(&s, A, B), pcm);
    op(&mut s, "redo", json!({}));
    exact_frames(&mut s, &expected);
    let online = dir.0.join("online.kimo");
    op(&mut s, "save_project", json!({"path":online}));
    let mut open = branch(&online);
    exact_frames(&mut open, &expected);
    assert_eq!(exact_mix(&open, A, B), pcm);
    let mut base_session = branch(&base);
    let merge = json!({"base":format!("file:{}",base.display()),"theirs":format!("file:{}",online.display()),"merge_profile":"verified_editorial","on_conflict":"fail","dry_run":true});
    let blocked = plan(&mut base_session, "project_merge", &merge);
    assert_eq!(blocked["admissible"], false);
    assert!(
        blocked["blocker"]
            .as_str()
            .unwrap()
            .contains("fixed audio recipe")
    );
    // The absolute camera anchor is neither resized group-in nor first
    // selected cut. Replace an entirely inactive camera first, then restore
    // both old shots explicitly against the *new* original version.
    let trim = json!({"multicam_id":gid,"record_in_frame":9,"record_out_frame":12,"head_segments":[],"tail_segments":[]});
    let p = plan(&mut base_session, "plan_multicam_record_resize", &trim);
    op(
        &mut base_session,
        "apply_multicam_record_resize",
        apply_args(&trim, &p),
    );
    let p = plan(&mut base_session, tool, &q);
    assert_eq!(p["selected_live_cuts"].as_array().unwrap().len(), 0);
    let track_before = base_session
        .project
        .tracks
        .iter()
        .find(|t| t.id == tid)
        .unwrap()
        .clips
        .clone();
    op(&mut base_session, apply, apply_args(&q, &p));
    let tr = base_session
        .project
        .tracks
        .iter()
        .find(|t| t.id == tid)
        .unwrap();
    assert!(
        track_before
            .iter()
            .zip(&tr.clips)
            .all(|(a, b)| std::sync::Arc::ptr_eq(a, b))
    );
    let restore = json!({"multicam_id":gid,"record_in_frame":1,"record_out_frame":13,
        "head_segments":[{"angle":0,"record_in_frame":1,"record_out_frame":3},{"angle":1,"record_in_frame":3,"record_out_frame":6},{"angle":0,"record_in_frame":6,"record_out_frame":8},{"angle":2,"record_in_frame":8,"record_out_frame":9}],
        "tail_segments":[{"angle":2,"record_in_frame":12,"record_out_frame":13}]});
    let inactive = dir.0.join("inactive.kimo");
    op(&mut base_session, "save_project", json!({"path":inactive}));
    let mut reopened = branch(&inactive);
    let p = plan(&mut reopened, "plan_multicam_record_resize", &restore);
    op(
        &mut reopened,
        "apply_multicam_record_resize",
        apply_args(&restore, &p),
    );
    exact_frames(&mut reopened, &expected);
    assert_eq!(exact_mix(&reopened, A, B), pcm);
    let reangle = json!({"multicam_id":gid,"record_in_frame":3,"record_out_frame":4,"angle":0});
    let p = plan(&mut reopened, "plan_multicam_picture_range", &reangle);
    op(
        &mut reopened,
        "apply_multicam_picture_range",
        apply_args(&reangle, &p),
    );
    let reference = frames(&mut direct_cuts(
        &paths,
        &[(3, 1, 4, 12), (1, 4, 6, 7), (3, 6, 8, 17), (2, 8, 13, 7)],
    ));
    exact_frames(&mut reopened, &reference);
    assert_eq!(exact_mix(&reopened, A, B), pcm);
}

fn exterior_audio(s: &mut Session, asset: &str, track: &str, first: u64) -> String {
    let cid = id(
        s,
        "add_audio_clip",
        json!({"track_id":track,"asset_id":asset,"start":0.,"duration":sample(END) as f64/48000.,"in_point":first as f64/48000.,"volume":0.5}),
        "clip_id",
    );
    op(s, "set_native_pcm_clock", json!({"clip_id":cid}));
    cid
}
fn editorial_overlay(s: &mut Session, track: &str) -> String {
    let cid = id(
        s,
        "add_clip",
        json!({"track_id":track,"source_type":"solid","start":0.,"duration":t(END),"color":[0.2,0.05,0.15]}),
        "clip_id",
    );
    op(
        s,
        "set_property",
        json!({"clip_id":cid,"property":"opacity","value":0.23}),
    );
    op(
        s,
        "set_property",
        json!({"clip_id":cid,"property":"scale","value":0.67}),
    );
    cid
}
fn split_flat_reference(paths: &[PathBuf], pieces: &[(usize, i64, i64, i64)]) -> Vec<Vec<f32>> {
    let mut s = direct_cuts(paths, pieces);
    let top = id(
        &mut s,
        "add_track",
        json!({"name":"Unrelated translucent overlay"}),
        "track_id",
    );
    editorial_overlay(&mut s, &top);
    frames(&mut s)
}
fn stacked_oracle(in48: u64, in96: u64) -> Vec<f32> {
    let mut out = vec![0f32; PROJECT_SAMPLES * 2];
    let h = weights();
    for i in 0..sample(END) {
        let below = (f24(117 + i, 0, 37) * std::f64::consts::FRAC_1_SQRT_2) as f32 * 0.5;
        let above = (f24(319 + i, 0, 43) * std::f64::consts::FRAC_1_SQRT_2) as f32 * 0.5;
        for ch in 0..2 {
            let mut mixed = below;
            if (sample(1)..sample(13)).contains(&i) {
                let n = i - sample(1);
                mixed += (f24(in48 as i64 + n, 0, 7) * std::f64::consts::FRAC_1_SQRT_2) as f32;
                mixed += h
                    .iter()
                    .enumerate()
                    .map(|(j, w)| f24(in96 as i64 + 2 * n + j as i64 - 128, ch, 19) * w)
                    .sum::<f64>() as f32;
            }
            mixed += above;
            out[2 * i as usize + ch] = mixed;
        }
    }
    out
}

#[test]
fn managed_razor_split_keeps_exact_native_seam_track_stack_and_independently_editable_reels() {
    let dir = Dir::new();
    let paths = [
        "a.mov",
        "b.mov",
        "c.mov",
        "boom.wav",
        "radio.wav",
        "below.wav",
        "above.wav",
    ]
    .map(|p| dir.0.join(p))
    .to_vec();
    for (i, seed) in [3, 29, 43].into_iter().enumerate() {
        movie(&paths[i], seed);
    }
    bwf(&paths[3], 48000, 1, 7);
    bwf(&paths[4], 96000, 2, 19);
    bwf(&paths[5], 48000, 1, 37);
    bwf(&paths[6], 48000, 1, 43);
    let mut s = fresh();
    protected(&mut s);
    let ids = paths
        .iter()
        .map(|p| id(&mut s, "import_media", json!({"path":p}), "asset_id"))
        .collect::<Vec<_>>();
    op(&mut s, "pin_original_media", json!({"asset_ids":ids}));
    let lower = id(
        &mut s,
        "add_track",
        json!({"name":"Unrelated lower PCM"}),
        "track_id",
    );
    exterior_audio(&mut s, &ids[5], &lower, 117);
    op(&mut s, "set_track", json!({"track_id":lower,"locked":true}));
    const A: u64 = 4701;
    const B: u64 = 9403;
    let req = json!({"record_in_frame":1,"record_out_frame":13,
        "cameras":[{"role":"wide","asset_id":ids[0],"record_in_frame":0,"record_out_frame":7,"source_in_frame":2},
            {"role":"side","asset_id":ids[1],"record_in_frame":4,"record_out_frame":10,"source_in_frame":5},
            {"role":"reverse","asset_id":ids[2],"record_in_frame":8,"record_out_frame":15,"source_in_frame":7}],
        "sound":[{"role":"boom","asset_id":ids[3],"source_in_sample":A,"source_clock":"native_wave","source_rate_hz":48000},
                 {"role":"radio","asset_id":ids[4],"source_in_sample":B,"source_clock":"native_wave","source_rate_hz":96000}],
        "picture_segments":[{"angle":0,"record_in_frame":1,"record_out_frame":5},{"angle":1,"record_in_frame":5,"record_out_frame":9},
            {"angle":2,"record_in_frame":9,"record_out_frame":13}]});
    let pq = plan(&mut s, "plan_native_multicam_assembly", &req);
    let assembly = op(
        &mut s,
        "apply_native_multicam_assembly",
        apply_args(&req, &pq),
    );
    let gid = assembly["multicam_id"].as_str().unwrap();
    let tid = assembly["track_id"].as_str().unwrap();
    let upper = id(
        &mut s,
        "add_track",
        json!({"name":"Unrelated upper overlay + PCM"}),
        "track_id",
    );
    let overlay = editorial_overlay(&mut s, &upper);
    exterior_audio(&mut s, &ids[6], &upper, 319);
    op(&mut s, "set_track", json!({"track_id":upper,"locked":true}));
    let baseline = split_flat_reference(&paths, &[(0, 1, 5, 3), (1, 5, 9, 6), (2, 9, 13, 8)]);
    exact_frames(&mut s, &baseline);
    let pcm = kimo_core::audio::mix_strict(&s.project).unwrap();
    let independent = stacked_oracle(A, B);
    assert_eq!(pcm.len(), independent.len());
    for (i, (a, b)) in pcm.iter().zip(&independent).enumerate() {
        assert!((a - b).abs() <= 1e-7, "independent stacked sample {i}");
        assert_eq!(code(*a), code(*b), "independent stacked PCM {i}");
    }
    let base = dir.0.join("base.kimo");
    op(&mut s, "save_project", json!({"path":base}));
    let g0 = s.project.editorial.multicams[gid].clone();
    let original_tracks = s.project.tracks.clone();
    let old = &original_tracks[2];
    assert_eq!(old.id, tid);
    let ask = json!({"multicam_id":gid,"split_record_frame":7});
    let tool = "plan_multicam_split";
    let apply = "apply_multicam_split";
    for f in [0, 1, 13, 14] {
        bad(
            &mut s,
            tool,
            json!({"multicam_id":gid,"split_record_frame":f}),
            "strictly interior",
        );
    }
    op(&mut s, "set_track", json!({"track_id":tid,"locked":true}));
    bad(&mut s, tool, ask.clone(), "locked");
    op(&mut s, "set_track", json!({"track_id":tid,"locked":false}));
    op(
        &mut s,
        "set_track_mix",
        json!({"track_id":tid,"gain_db":-2.}),
    );
    bad(&mut s, tool, ask.clone(), "managed mixer");
    op(
        &mut s,
        "set_track_mix",
        json!({"track_id":tid,"gain_db":0.}),
    );
    // A property driver's right clip would move ownership. No implicit
    // external link reinterpretation or clipping track changes are permitted.
    let saved = s.project.clone();
    s.project.links.push(kimo_core::ext::link_property::Link {
        clip_id: overlay,
        property: "opacity".into(),
        effect_id: None,
        driver_clip_id: old.clips[2].id.clone(),
        driver_property: "opacity".into(),
        driver_effect_id: None,
        multiplier: 1.,
        offset: 0.,
        delay: 0.,
        fps: 30.,
    });
    bad(&mut s, tool, ask.clone(), "property links");
    s.project = saved;
    let q = plan(&mut s, tool, &ask);
    assert_eq!(q["split_record_sample"], sample(7));
    assert_ne!(sample(7) - sample(1), sample(6));
    let mut stale = apply_args(&ask, &q);
    stale["split_record_frame"] = json!(8);
    bad(&mut s, apply, stale, "stale");
    let original = std::fs::read(&paths[4]).unwrap();
    let stamp = std::fs::metadata(&paths[4]).unwrap().modified().unwrap();
    let swap = |b: &[u8]| {
        std::fs::write(&paths[4], b).unwrap();
        std::fs::OpenOptions::new()
            .write(true)
            .open(&paths[4])
            .unwrap()
            .set_times(std::fs::FileTimes::new().set_modified(stamp))
            .unwrap();
    };
    let mut decoy = original.clone();
    *decoy.last_mut().unwrap() ^= 1;
    swap(&decoy);
    bad(&mut s, apply, apply_args(&ask, &q), "identity");
    swap(&original);
    let h = s.undo.len();
    let answer = op(&mut s, apply, apply_args(&ask, &q));
    assert_eq!(s.undo.len(), h + 1);
    let rg = answer["right"]["multicam_id"].as_str().unwrap();
    let rt = answer["right"]["track_id"].as_str().unwrap();
    assert_eq!(s.project.tracks[2].id, tid);
    assert_eq!(s.project.tracks[3].id, rt);
    assert_eq!(s.project.tracks[4].id, upper);
    for (i, j) in [(0, 0), (1, 1), (3, 4)] {
        let t0 = &original_tracks[i];
        let t1 = &s.project.tracks[j];
        assert_eq!(
            serde_json::to_vec(t0).unwrap(),
            serde_json::to_vec(t1).unwrap()
        );
        assert!(
            t0.clips
                .iter()
                .zip(&t1.clips)
                .all(|(a, b)| std::sync::Arc::ptr_eq(a, b))
        );
    }
    let l = &s.project.tracks[2].clips;
    let r = &s.project.tracks[3].clips;
    assert!(std::sync::Arc::ptr_eq(&l[0], &old.clips[0]));
    assert_eq!(l[1].id, old.clips[1].id);
    assert_ne!(r[0].id, l[1].id);
    assert!(std::sync::Arc::ptr_eq(&r[1], &old.clips[2]));
    for i in 0..2 {
        assert_eq!(l[2 + i].id, old.clips[3 + i].id);
        assert_ne!(r[2 + i].id, l[2 + i].id);
        let original_clock = &old.clips[3 + i].audio.native_pcm_clock;
        assert_eq!(&l[2 + i].audio.native_pcm_clock, original_clock);
        assert_eq!(&r[2 + i].audio.native_pcm_clock, original_clock);
        let old_src = [A, B][i];
        let delta = (sample(7) - sample(1)) as u64 * (i as u64 + 1);
        assert_eq!(
            answer["left"]["fixed_audio_clips"][i]["native_source_out_sample"],
            old_src + delta
        );
        assert_eq!(
            answer["right"]["fixed_audio_clips"][i]["native_source_in_sample"],
            old_src + delta
        );
    }
    let a = &s.project.editorial.multicams[gid];
    let b = &s.project.editorial.multicams[rg];
    assert!(a.retained_camera_availability && b.retained_camera_availability);
    for i in 0..3 {
        assert_eq!(
            serde_json::to_vec(&a.angles[i]).unwrap(),
            serde_json::to_vec(&g0.angles[i]).unwrap()
        );
        let mut want = g0.angles[i].clone();
        want.id = b.angles[i].id.clone();
        assert_ne!(want.id, a.angles[i].id);
        assert_eq!(
            serde_json::to_vec(&want).unwrap(),
            serde_json::to_vec(&b.angles[i]).unwrap()
        );
    }
    exact_frames(&mut s, &baseline);
    assert_eq!(kimo_core::audio::mix_strict(&s.project).unwrap(), pcm);
    op(&mut s, "undo", json!({}));
    exact_frames(&mut s, &baseline);
    assert_eq!(kimo_core::audio::mix_strict(&s.project).unwrap(), pcm);
    assert_eq!(s.project.editorial.multicams.len(), 1);
    op(&mut s, "redo", json!({}));
    assert_eq!(kimo_core::audio::mix_strict(&s.project).unwrap(), pcm);
    let saved = dir.0.join("split.kimo");
    op(&mut s, "save_project", json!({"path":saved}));
    let json: Value = serde_json::from_slice(&std::fs::read(&saved).unwrap()).unwrap();
    assert_eq!(json["kimo"]["schema_version"], 27);
    let mut open = branch(&saved);
    exact_frames(&mut open, &baseline);
    assert_eq!(kimo_core::audio::mix_strict(&open.project).unwrap(), pcm);
    let mut base_session = branch(&base);
    let merge = json!({"base":format!("file:{}",base.display()),"theirs":format!("file:{}",saved.display()),"merge_profile":"verified_editorial","on_conflict":"fail","dry_run":true});
    let denied = plan(&mut base_session, "project_merge", &merge);
    assert_eq!(denied["admissible"], false);
    assert!(
        denied["blocker"]
            .as_str()
            .unwrap()
            .contains("identical root track IDs")
    );
    let left_angle = json!({"multicam_id":gid,"record_in_frame":4,"record_out_frame":5,"angle":1});
    let right_angle = json!({"multicam_id":rg,"record_in_frame":8,"record_out_frame":9,"angle":2});
    let right_track_before = serde_json::to_vec(&open.project.tracks[3]).unwrap();
    let p = plan(&mut open, "plan_multicam_picture_range", &left_angle);
    op(
        &mut open,
        "apply_multicam_picture_range",
        apply_args(&left_angle, &p),
    );
    assert_eq!(
        serde_json::to_vec(&open.project.tracks[3]).unwrap(),
        right_track_before
    );
    let left_track_before = serde_json::to_vec(&open.project.tracks[2]).unwrap();
    let p = plan(&mut open, "plan_multicam_picture_range", &right_angle);
    op(
        &mut open,
        "apply_multicam_picture_range",
        apply_args(&right_angle, &p),
    );
    assert_eq!(
        serde_json::to_vec(&open.project.tracks[2]).unwrap(),
        left_track_before
    );
    let reference = split_flat_reference(&paths, &[(0, 1, 4, 3), (1, 4, 8, 5), (2, 8, 13, 7)]);
    exact_frames(&mut open, &reference);
    assert_eq!(kimo_core::audio::mix_strict(&open.project).unwrap(), pcm);
    // Razor exactly at an existing switch must not create another picture
    // ID, and has the same native sample/track-continuity guarantee.
    let exact = json!({"multicam_id":gid,"split_record_frame":9});
    let p = plan(&mut base_session, tool, &exact);
    let answer = op(&mut base_session, apply, apply_args(&exact, &p));
    assert_eq!(
        answer["right"]["picture_segments"][0]["clip_id"],
        old.clips[2].id
    );
    exact_frames(&mut base_session, &baseline);
    assert_eq!(
        kimo_core::audio::mix_strict(&base_session.project).unwrap(),
        pcm
    );
}

const MOVE_END: i64 = 21;
fn relocation_exterior(s: &mut Session) {
    let tr = id(
        s,
        "add_track",
        json!({"name":"Protected exterior"}),
        "track_id",
    );
    for (a, b, col) in [(0, 1, [0.2, 0.1, 0.3]), (20, 21, [0.4, 0.3, 0.1])] {
        op(
            s,
            "add_clip",
            json!({"track_id":tr,"source_type":"solid","start":t(a),"duration":t(b-a),"color":col}),
        );
    }
    op(s, "set_track", json!({"track_id":tr,"locked":true}));
}
fn relocation_overlay(s: &mut Session, track: &str) -> String {
    let c = id(
        s,
        "add_clip",
        json!({"track_id":track,"source_type":"solid","start":0.,"duration":t(MOVE_END),"color":[0.2,0.05,0.15]}),
        "clip_id",
    );
    op(
        s,
        "set_property",
        json!({"clip_id":c,"property":"opacity","value":0.23}),
    );
    op(
        s,
        "set_property",
        json!({"clip_id":c,"property":"scale","value":0.67}),
    );
    c
}
fn relocation_outside_audio(s: &mut Session, asset: &str, track: &str, first: u64) {
    let c = id(
        s,
        "add_audio_clip",
        json!({"track_id":track,"asset_id":asset,"start":0.,"duration":sample(MOVE_END)as f64/48000.,"in_point":first as f64/48000.,"volume":0.5}),
        "clip_id",
    );
    op(s, "set_native_pcm_clock", json!({"clip_id":c}));
}
fn relocation_frames(s: &mut Session) -> Vec<Vec<f32>> {
    render::prepare_range(&s.project, &mut s.cache, 0., t(MOVE_END - 1)).unwrap();
    (0..MOVE_END)
        .map(|f| render::render_frame(&s.project, t(f), &s.cache).unwrap().d)
        .collect()
}
fn relocation_ref(paths: &[PathBuf], cuts: &[(usize, i64, i64, i64)]) -> Vec<Vec<f32>> {
    let mut s = fresh();
    relocation_exterior(&mut s);
    let tr = id(
        &mut s,
        "add_track",
        json!({"name":"Independent flat edit"}),
        "track_id",
    );
    let assets = paths[..3]
        .iter()
        .map(|p| id(&mut s, "import_media", json!({"path":p}), "asset_id"))
        .collect::<Vec<_>>();
    for &(angle, a, b, src) in cuts {
        let c = id(
            &mut s,
            "add_clip",
            json!({"track_id":tr,"source_type":"media","asset_id":assets[angle],"start":t(a),"duration":t(b-a),"in_point":t(src)}),
            "clip_id",
        );
        op(&mut s, "set_audio", json!({"clip_id":c,"mute":true}));
    }
    let top = id(
        &mut s,
        "add_track",
        json!({"name":"Independent translucent overlay"}),
        "track_id",
    );
    relocation_overlay(&mut s, &top);
    relocation_frames(&mut s)
}
fn relocation_exact(s: &mut Session, want: &[Vec<f32>]) {
    let got = relocation_frames(s);
    assert_eq!(got.len(), want.len());
    for (i, (a, b)) in got.iter().zip(want).enumerate() {
        assert!(
            a.iter().zip(b).all(|(x, y)| x.to_bits() == y.to_bits()),
            "independent relocated picture frame {i}"
        );
    }
}
fn relocation_oracle(a: u64, b: u64, moved: bool) -> Vec<f32> {
    let nframes = ((MOVE_END * 1001 * 48000 + 30000 - 1) / 30000) as usize;
    let mut out = vec![0f32; nframes * 2];
    let h = weights();
    for i in 0..sample(MOVE_END) {
        let below = (f24(117 + i, 0, 37) * std::f64::consts::FRAC_1_SQRT_2) as f32 * 0.5;
        let above = (f24(319 + i, 0, 43) * std::f64::consts::FRAC_1_SQRT_2) as f32 * 0.5;
        let local = if (sample(1)..sample(7)).contains(&i) {
            Some(i - sample(1))
        } else if moved && (sample(12)..sample(18)).contains(&i) {
            Some(i - sample(12) + sample(7) - sample(1))
        } else if !moved && (sample(7)..sample(13)).contains(&i) {
            Some(i - sample(1))
        } else {
            None
        };
        for ch in 0..2 {
            let mut x = below;
            if let Some(n) = local {
                x += (f24(a as i64 + n, 0, 7) * std::f64::consts::FRAC_1_SQRT_2) as f32;
                x += h
                    .iter()
                    .enumerate()
                    .map(|(j, w)| f24(b as i64 + 2 * n + j as i64 - 128, ch, 19) * w)
                    .sum::<f64>() as f32;
            }
            x += above;
            out[2 * i as usize + ch] = x;
        }
    }
    out
}
fn relocation_sound(s: &Session, a: u64, b: u64, moved: bool) -> Vec<f32> {
    let got = kimo_core::audio::mix_strict(&s.project).unwrap();
    let want = relocation_oracle(a, b, moved);
    assert_eq!(got.len(), want.len());
    for (i, (x, y)) in got.iter().zip(want).enumerate() {
        assert!(
            (x - y).abs() <= 1e-7,
            "independent relocated mixer sample {i}"
        );
        assert_eq!(code(*x), code(y), "independent relocated PCM16 {i}");
    }
    got
}
#[test]
fn managed_multicam_relocation_preserves_common_lattice_and_independent_reel_source_mapping() {
    let dir = Dir::new();
    let paths = [
        "a.mov",
        "b.mov",
        "c.mov",
        "boom.wav",
        "radio.wav",
        "below.wav",
        "above.wav",
    ]
    .map(|x| dir.0.join(x))
    .to_vec();
    for (i, seed) in [3, 29, 43].into_iter().enumerate() {
        movie(&paths[i], seed);
    }
    bwf(&paths[3], 48000, 1, 7);
    bwf(&paths[4], 96000, 2, 19);
    bwf(&paths[5], 48000, 1, 37);
    bwf(&paths[6], 48000, 1, 43);
    let mut s = fresh();
    relocation_exterior(&mut s);
    let assets = paths
        .iter()
        .map(|p| id(&mut s, "import_media", json!({"path":p}), "asset_id"))
        .collect::<Vec<_>>();
    op(&mut s, "pin_original_media", json!({"asset_ids":assets}));
    let before = id(
        &mut s,
        "add_track",
        json!({"name":"Unrelated lower native PCM"}),
        "track_id",
    );
    relocation_outside_audio(&mut s, &assets[5], &before, 117);
    op(
        &mut s,
        "set_track",
        json!({"track_id":before,"locked":true}),
    );
    const A: u64 = 4701;
    const B: u64 = 9403;
    let req = json!({"record_in_frame":1,"record_out_frame":13,
        "cameras":[{"role":"wide","asset_id":assets[0],"record_in_frame":0,"record_out_frame":7,"source_in_frame":2},
            {"role":"side","asset_id":assets[1],"record_in_frame":4,"record_out_frame":10,"source_in_frame":5},
            {"role":"reverse","asset_id":assets[2],"record_in_frame":8,"record_out_frame":15,"source_in_frame":7}],
        "sound":[{"role":"boom","asset_id":assets[3],"source_in_sample":A,"source_clock":"native_wave","source_rate_hz":48000},
                 {"role":"radio","asset_id":assets[4],"source_in_sample":B,"source_clock":"native_wave","source_rate_hz":96000}],
        "picture_segments":[{"angle":0,"record_in_frame":1,"record_out_frame":5},{"angle":1,"record_in_frame":5,"record_out_frame":9},{"angle":2,"record_in_frame":9,"record_out_frame":13}]});
    let p = plan(&mut s, "plan_native_multicam_assembly", &req);
    let assembly = op(
        &mut s,
        "apply_native_multicam_assembly",
        apply_args(&req, &p),
    );
    let left = assembly["multicam_id"].as_str().unwrap();
    let upper = id(
        &mut s,
        "add_track",
        json!({"name":"Unrelated upper native PCM and translucent overlay"}),
        "track_id",
    );
    let overlay = relocation_overlay(&mut s, &upper);
    relocation_outside_audio(&mut s, &assets[6], &upper, 319);
    op(&mut s, "set_track", json!({"track_id":upper,"locked":true}));
    let seam = json!({"multicam_id":left,"split_record_frame":7});
    let p = plan(&mut s, "plan_multicam_split", &seam);
    let split = op(&mut s, "apply_multicam_split", apply_args(&seam, &p));
    let g = split["right"]["multicam_id"].as_str().unwrap();
    let tr = split["right"]["track_id"].as_str().unwrap();
    let old_recipe = s.project.editorial.multicams[g].clone();
    let original = s.project.tracks.clone();
    let old = &original[3];
    assert_eq!(old.id, tr);
    let ask = |f: i64| json!({"multicam_id":g,"destination_record_in_frame":f,"allowed_overlap_track_ids":[before,upper]});
    let tool = "plan_multicam_relocate";
    let apply = "apply_multicam_relocate";
    let original_ref = relocation_ref(&paths, &[(0, 1, 5, 3), (1, 5, 9, 6), (2, 9, 13, 8)]);
    let moved_ref = relocation_ref(
        &paths,
        &[(0, 1, 5, 3), (1, 5, 7, 6), (1, 12, 14, 8), (2, 14, 18, 8)],
    );
    relocation_exact(&mut s, &original_ref);
    let original_pcm = relocation_sound(&s, A, B, false);
    let saved = dir.0.join("base.kimo");
    op(&mut s, "save_project", json!({"path":saved}));
    let h = s.undo.len();
    let noop = ask(7);
    let p = plan(&mut s, tool, &noop);
    let r = op(&mut s, apply, apply_args(&noop, &p));
    assert_eq!(r["no_history"], true);
    assert_eq!(s.undo.len(), h);
    // Even though BOTH endpoint-rounded sample deltas agree at a +2
    // frame move, its exact fractional sample phase is not common-grid.
    assert_eq!(sample(9) - sample(7), sample(15) - sample(13));
    bad(&mut s, tool, ask(9), "common picture/48 kHz sample lattice");
    bad(&mut s, tool, ask(8), "common picture/48 kHz sample lattice");
    bad(&mut s, tool, ask(2), "collides with another managed reel");
    let mut unreviewed = ask(12);
    unreviewed["allowed_overlap_track_ids"] = json!([upper]);
    bad(&mut s, tool, unreviewed, "ordinary overlap authorization");
    let mut extra = ask(12);
    extra["allowed_overlap_track_ids"] = json!([before, upper, original[0].id]);
    bad(&mut s, tool, extra, "ordinary overlap authorization");
    op(&mut s, "set_track", json!({"track_id":tr,"locked":true}));
    bad(&mut s, tool, ask(12), "locked");
    op(&mut s, "set_track", json!({"track_id":tr,"locked":false}));
    op(
        &mut s,
        "set_track_mix",
        json!({"track_id":tr,"gain_db":-2.}),
    );
    bad(&mut s, tool, ask(12), "managed mixer");
    op(&mut s, "set_track_mix", json!({"track_id":tr,"gain_db":0.}));
    let state = s.project.clone();
    s.project.links.push(kimo_core::ext::link_property::Link {
        clip_id: overlay,
        property: "opacity".into(),
        effect_id: None,
        driver_clip_id: old.clips[0].id.clone(),
        driver_property: "opacity".into(),
        driver_effect_id: None,
        multiplier: 1.,
        offset: 0.,
        delay: 0.,
        fps: 30.,
    });
    bad(&mut s, tool, ask(12), "property links");
    s.project = state;
    let q = ask(12);
    let p = plan(&mut s, tool, &q);
    assert_eq!(p["delta_record_samples"], 8008);
    assert_eq!(p["old_record_in_sample"], sample(7));
    assert_eq!(p["record_in_sample"], sample(12));
    assert_eq!(p["record_out_sample"], sample(18));
    assert_eq!(p["camera_availability"][0]["record_in_frame"], 5);
    assert_eq!(p["camera_availability"][0]["record_out_frame"], 12);
    bad(&mut s, apply, apply_args(&ask(17), &p), "stale");
    // A no-longer-selected camera is still part of the exact source proof.
    let oldbytes = std::fs::read(&paths[0]).unwrap();
    let stamp = std::fs::metadata(&paths[0]).unwrap().modified().unwrap();
    let swap = |b: &[u8]| {
        std::fs::write(&paths[0], b).unwrap();
        std::fs::OpenOptions::new()
            .write(true)
            .open(&paths[0])
            .unwrap()
            .set_times(std::fs::FileTimes::new().set_modified(stamp))
            .unwrap();
    };
    let mut decoy = oldbytes.clone();
    *decoy.last_mut().unwrap() ^= 1;
    swap(&decoy);
    bad(&mut s, apply, apply_args(&q, &p), "identity");
    swap(&oldbytes);
    let h = s.undo.len();
    let result = op(&mut s, apply, apply_args(&q, &p));
    assert_eq!(s.undo.len(), h + 1);
    assert_eq!(
        result["fixed_audio_clips"][1]["native_source_in_sample"],
        B + 2 * (sample(7) - sample(1)) as u64
    );
    let recipe = &s.project.editorial.multicams[g];
    assert_eq!(recipe.generated_ids, old_recipe.generated_ids);
    assert_eq!(recipe.switches, old_recipe.switches);
    assert_eq!(
        recipe.retained_camera_availability,
        old_recipe.retained_camera_availability
    );
    for (i, c) in recipe.angles.iter().enumerate() {
        let prev = &old_recipe.angles[i];
        assert_eq!(c.id, prev.id);
        assert_eq!(c.duration.to_bits(), prev.duration.to_bits());
        assert_eq!(c.in_point.to_bits(), prev.in_point.to_bits());
        assert_eq!(c.audio.native_pcm_clock, prev.audio.native_pcm_clock);
        assert!((c.start - prev.start - t(5)).abs() < 1e-12);
    }
    for (i, (a, b)) in original.iter().zip(&s.project.tracks).enumerate() {
        if i == 3 {
            for (x, y) in a.clips.iter().zip(&b.clips) {
                let mut want = (**x).clone();
                want.start = y.start;
                assert_eq!(
                    serde_json::to_vec(&want).unwrap(),
                    serde_json::to_vec(y).unwrap()
                );
                assert!((y.start - x.start - t(5)).abs() < 1e-12);
            }
        } else {
            assert_eq!(
                serde_json::to_vec(a).unwrap(),
                serde_json::to_vec(b).unwrap()
            );
            assert!(
                a.clips
                    .iter()
                    .zip(&b.clips)
                    .all(|(x, y)| std::sync::Arc::ptr_eq(x, y))
            );
        }
    }
    relocation_exact(&mut s, &moved_ref);
    let moved_pcm = relocation_sound(&s, A, B, true);
    // The first (unmoved) managed reel and all ordinary PCM remain at their
    // original exact locations. The moved reel's original source contribution
    // is checked independently against the translated sample interval above.
    assert_eq!(
        &original_pcm[..2 * sample(7) as usize],
        &moved_pcm[..2 * sample(7) as usize]
    );
    op(&mut s, "undo", json!({}));
    relocation_exact(&mut s, &original_ref);
    assert_eq!(relocation_sound(&s, A, B, false), original_pcm);
    op(&mut s, "redo", json!({}));
    relocation_exact(&mut s, &moved_ref);
    assert_eq!(relocation_sound(&s, A, B, true), moved_pcm);
    let relocated = dir.0.join("relocated.kimo");
    op(&mut s, "save_project", json!({"path":relocated}));
    let mut open = branch(&relocated);
    relocation_exact(&mut open, &moved_ref);
    assert_eq!(relocation_sound(&open, A, B, true), moved_pcm);
    let mut base = branch(&saved);
    let merge = json!({"base":format!("file:{}",saved.display()),"theirs":format!("file:{}",relocated.display()),"merge_profile":"verified_editorial","on_conflict":"fail","dry_run":true});
    let conflict = plan(&mut base, "project_merge", &merge);
    assert_eq!(conflict["admissible"], false);
    assert!(
        conflict["blocker"]
            .as_str()
            .unwrap()
            .contains("fixed audio recipe")
    );
    // A moved group remains re-angle-able at its translated original camera
    // availability; neither a stale old record origin nor inferred resync.
    let reangle = json!({"multicam_id":g,"record_in_frame":13,"record_out_frame":14,"angle":2});
    let p = plan(&mut open, "plan_multicam_picture_range", &reangle);
    op(
        &mut open,
        "apply_multicam_picture_range",
        apply_args(&reangle, &p),
    );
    let ref2 = relocation_ref(
        &paths,
        &[(0, 1, 5, 3), (1, 5, 7, 6), (1, 12, 13, 8), (2, 13, 18, 7)],
    );
    relocation_exact(&mut open, &ref2);
    assert_eq!(relocation_sound(&open, A, B, true), moved_pcm);
    op(&mut open, "undo", json!({}));
    let q = ask(7);
    let p = plan(&mut open, tool, &q);
    op(&mut open, apply, apply_args(&q, &p));
    relocation_exact(&mut open, &original_ref);
    assert_eq!(relocation_sound(&open, A, B, false), original_pcm);
}

#[test]
fn joint_sequence_extract_preserves_live_reels_and_linked_jl_on_final_lattice() {
    let dir = Dir::new();
    let paths = [
        "wide.mov",
        "side.mov",
        "reverse.mov",
        "boom.wav",
        "radio.wav",
        "j.wav",
        "l.wav",
    ]
    .map(|x| dir.0.join(x));
    for (i, seed) in [3, 29, 43].into_iter().enumerate() {
        movie(&paths[i], seed);
    }
    for (i, rate, ch, seed) in [
        (3, 48000, 1, 7),
        (4, 96000, 2, 19),
        (5, 48000, 2, 37),
        (6, 48000, 2, 43),
    ] {
        bwf(&paths[i], rate, ch, seed);
    }
    let mut s = fresh();
    let ids = paths
        .iter()
        .map(|p| id(&mut s, "import_media", json!({"path":p}), "asset_id"))
        .collect::<Vec<_>>();
    op(&mut s, "pin_original_media", json!({"asset_ids":ids}));
    let protected = id(
        &mut s,
        "add_track",
        json!({"name":"Protected record slate"}),
        "track_id",
    );
    op(
        &mut s,
        "add_clip",
        json!({"track_id":protected,"source_type":"solid","start":t(26),"duration":t(1),"color":[0.3,0.4,0.5]}),
    );
    op(
        &mut s,
        "set_track",
        json!({"track_id":protected,"locked":true}),
    );
    let mut reels = vec![];
    for (lo, hi, avail, cuts, bo, ra) in [
        (
            6,
            18,
            [(5, 11, 2), (8, 16, 5), (13, 21, 7)],
            [(0, 6, 10), (1, 10, 15), (2, 15, 18)],
            4701,
            9403,
        ),
        (
            18,
            23,
            [(17, 24, 2), (18, 25, 4), (21, 26, 7)],
            [(0, 18, 20), (1, 20, 21), (2, 21, 23)],
            2101,
            5401,
        ),
    ] {
        let q = json!({"record_in_frame":lo,"record_out_frame":hi,
            "cameras":avail.iter().enumerate().map(|(i,(a,b,src))|json!({"role":(["wide","side","reverse"][i]),"asset_id":ids[i],"record_in_frame":a,"record_out_frame":b,"source_in_frame":src})).collect::<Vec<_>>(),
            "sound":[{"role":"boom","asset_id":ids[3],"source_in_sample":bo,"source_clock":"native_wave","source_rate_hz":48000},
                {"role":"radio","asset_id":ids[4],"source_in_sample":ra,"source_clock":"native_wave","source_rate_hz":96000}],
            "picture_segments":cuts.iter().map(|(i,a,b)|json!({"angle":i,"record_in_frame":a,"record_out_frame":b})).collect::<Vec<_>>()});
        let p = plan(&mut s, "plan_native_multicam_assembly", &q);
        reels.push(op(
            &mut s,
            "apply_native_multicam_assembly",
            apply_args(&q, &p),
        ));
    }
    let first = reels[0]["multicam_id"].as_str().unwrap();
    let first_track = reels[0]["track_id"].as_str().unwrap();
    let second = reels[1]["multicam_id"].as_str().unwrap();
    let second_track = reels[1]["track_id"].as_str().unwrap();
    let v = id(
        &mut s,
        "add_track",
        json!({"name":"Linked superimposed B-camera"}),
        "track_id",
    );
    let c = id(
        &mut s,
        "add_clip",
        json!({"track_id":v,"asset_id":ids[2],"source_type":"media","start":t(7),"duration":t(13),"in_point":t(2)}),
        "clip_id",
    );
    op(&mut s, "set_audio", json!({"clip_id":c,"mute":true}));
    op(
        &mut s,
        "set_property",
        json!({"clip_id":c,"property":"opacity","value":0.18}),
    );
    let mut microphones = vec![];
    let mut mic_tracks = vec![];
    for (i, lead, tail, origin) in [(5, 31, 0, 7001), (6, 0, 47, 7601)] {
        let a = sample(7) - lead;
        let b = sample(20) + tail;
        let tr = id(
            &mut s,
            "add_track",
            json!({"name":format!("Independent linked recorder {i}")}),
            "track_id",
        );
        microphones.push(id(&mut s,"add_audio_clip",json!({"track_id":tr,"asset_id":ids[i],"start":a as f64/48000.,"duration":(b-a)as f64/48000.,"in_point":origin as f64/48000.}),"clip_id"));
        mic_tracks.push(tr);
    }
    op(
        &mut s,
        "link_av_clips",
        json!({"picture_clip_id":c,"audio_clip_ids":microphones}),
    );
    let graphic = id(
        &mut s,
        "add_track",
        json!({"name":"Selected lower-third"}),
        "track_id",
    );
    let g = id(
        &mut s,
        "add_clip",
        json!({"track_id":graphic,"source_type":"solid","start":t(7),"duration":t(12),"color":[0.2,0.1,0.3]}),
        "clip_id",
    );
    op(
        &mut s,
        "set_property",
        json!({"clip_id":g,"property":"opacity","value":0.15}),
    );
    let locked = id(
        &mut s,
        "add_track",
        json!({"name":"Protected ordinary translucent foreground"}),
        "track_id",
    );
    let z = id(
        &mut s,
        "add_clip",
        json!({"track_id":locked,"source_type":"solid","start":0.,"duration":t(27),"color":[0.1,0.3,0.2]}),
        "clip_id",
    );
    op(
        &mut s,
        "set_property",
        json!({"clip_id":z,"property":"opacity","value":0.1}),
    );
    op(
        &mut s,
        "set_track",
        json!({"track_id":locked,"locked":true}),
    );
    let req = json!({"start_frame":8,"end_frame":13,"boundary_mode":"split","marker_mode":"preserve",
        "track_ids":[first_track,second_track,v,mic_tracks[0],mic_tracks[1],graphic],
        "managed_multicam_overlap_track_ids":[v,mic_tracks[0],mic_tracks[1],graphic,locked]});
    let plan_tool = "plan_linked_range_extract";
    let apply_tool = "apply_linked_range_extract";
    let reject = |s: &mut Session, q: &Value, why: &str| {
        let p = plan(s, plan_tool, q);
        assert_eq!(p["admissible"], false, "{p}");
        assert!(p["blocker"].as_str().unwrap().contains(why), "{p}");
        bad(s, apply_tool, apply_args(q, &p), why);
    };
    let mut q = req.clone();
    q["end_frame"] = json!(12);
    reject(&mut s, &q, "integral 48 kHz sample displacement");
    q = req.clone();
    q["track_ids"] = json!([first_track, second_track, v, mic_tracks[0], graphic]);
    reject(&mut s, &q, "crosses the explicit sync track scope");
    q = req.clone();
    q["track_ids"] = json!([second_track]);
    reject(&mut s, &q, "collides with another managed reel");
    q = req.clone();
    q["managed_multicam_overlap_track_ids"] = json!([]);
    reject(&mut s, &q, "ordinary overlap authorization");
    q = req.clone();
    q.as_object_mut()
        .unwrap()
        .remove("managed_multicam_overlap_track_ids");
    reject(&mut s, &q, "flatten first");
    // Exercise the other shape cases in isolated snapshots, including a
    // right-only survivor whose retained camera availability would cross zero.
    let mut single = fresh();
    single.project = s.project.clone();
    let mut one = req.clone();
    one["track_ids"] = json!([first_track]);
    one["start_frame"] = json!(2);
    one["end_frame"] = json!(12);
    reject(&mut single, &one, "retained camera/recorder availability");
    for (cut_a, cut_b, expected_start, expected_end, right_only) in
        [(13, 18, 6, 13, false), (5, 10, 5, 13, true)]
    {
        let mut one_session = fresh();
        one_session.project = s.project.clone();
        one["start_frame"] = json!(cut_a);
        one["end_frame"] = json!(cut_b);
        let review = plan(&mut one_session, plan_tool, &one);
        assert_eq!(review["admissible"], true, "{review}");
        let r = op(&mut one_session, apply_tool, apply_args(&one, &review));
        let only = &r["changes"]["managed_multicam_reels"][0]["surviving_reels"][0];
        assert_eq!(only["multicam_id"], first);
        assert_eq!(only["track_id"], first_track);
        assert_eq!(only["record_in_frame"], expected_start);
        assert_eq!(only["record_out_frame"], expected_end);
        assert_eq!(
            only["fixed_audio_clips"][1]["native_source_in_sample"],
            9403 + if right_only {
                2 * (sample(10) - sample(6))
            } else {
                0
            }
        );
        assert_eq!(one_session.project.tracks.len(), s.project.tracks.len());
    }
    let mut empty = fresh();
    empty.project = s.project.clone();
    one["start_frame"] = json!(3);
    one["end_frame"] = json!(18);
    one["managed_multicam_overlap_track_ids"] = json!([]);
    let review = plan(&mut empty, plan_tool, &one);
    assert_eq!(review["admissible"], true, "{review}");
    op(&mut empty, apply_tool, apply_args(&one, &review));
    assert!(!empty.project.editorial.multicams.contains_key(first));
    assert!(
        empty
            .project
            .tracks
            .iter()
            .find(|t| t.id == first_track)
            .unwrap()
            .clips
            .is_empty()
    );
    assert_eq!(empty.project.tracks.len(), s.project.tracks.len());
    let old = s.project.tracks.clone();
    let old_reels = s.project.editorial.multicams.clone();
    let all_frames = |s: &mut Session| {
        render::prepare_range(&s.project, &mut s.cache, 0., t(26)).unwrap();
        (0..27)
            .map(|f| render::render_frame(&s.project, t(f), &s.cache).unwrap().d)
            .collect::<Vec<_>>()
    };
    let before = all_frames(&mut s);
    let pcm = kimo_core::audio::mix_strict(&s.project).unwrap();
    let p = plan(&mut s, plan_tool, &req);
    assert_eq!(p["admissible"], true, "{p}");
    assert_eq!(p["removed_samples"], 8008);
    q = req.clone();
    q["marker_mode"] = json!("ripple");
    bad(&mut s, apply_tool, apply_args(&q, &p), "stale");
    let src = &paths[0];
    let original = std::fs::read(src).unwrap();
    let stamp = std::fs::metadata(src).unwrap().modified().unwrap();
    let save = |data: &[u8]| {
        std::fs::write(src, data).unwrap();
        std::fs::OpenOptions::new()
            .write(true)
            .open(src)
            .unwrap()
            .set_times(std::fs::FileTimes::new().set_modified(stamp))
            .unwrap();
    };
    let mut altered = original.clone();
    *altered.last_mut().unwrap() ^= 1;
    save(&altered);
    bad(&mut s, apply_tool, apply_args(&req, &p), "identity");
    save(&original);
    let h = s.undo.len();
    let out = op(&mut s, apply_tool, apply_args(&req, &p));
    assert_eq!(s.undo.len(), h + 1);
    assert_eq!(out["changes"], p["changes"]);
    let rows = out["changes"]["managed_multicam_reels"].as_array().unwrap();
    assert_eq!(rows.len(), 2);
    let new = &rows[0]["surviving_reels"][1];
    let right = new["multicam_id"].as_str().unwrap();
    assert_eq!(new["record_in_frame"], 8);
    assert_eq!(new["record_out_frame"], 13);
    assert_eq!(
        new["fixed_audio_clips"][1]["native_source_in_sample"],
        9403 + 2 * (sample(13) - sample(6))
    );
    assert_eq!(new["camera_availability"][0]["record_in_frame"], 0);
    assert_eq!(new["camera_availability"][0]["source_in_frame"], 2);
    assert_eq!(s.project.editorial.multicams[first].start, t(6));
    assert_eq!(s.project.editorial.multicams[second].start, t(13));
    assert_eq!(
        s.project.editorial.multicams[second].generated_ids,
        old_reels[second].generated_ids
    );
    assert_eq!(s.project.editorial.av_links.len(), 2);
    for i in [0, old.len() - 1] {
        let c = s.project.tracks.iter().find(|x| x.id == old[i].id).unwrap();
        assert_eq!(
            serde_json::to_vec(c).unwrap(),
            serde_json::to_vec(&old[i]).unwrap()
        );
        assert!(
            c.clips
                .iter()
                .zip(&old[i].clips)
                .all(|(x, y)| std::sync::Arc::ptr_eq(x, y))
        );
    }
    let after = all_frames(&mut s);
    for f in 0..27 {
        let reference = if f < 8 {
            f
        } else if f < 21 {
            f + 5
        } else if f == 26 {
            26
        } else {
            24
        };
        assert_eq!(
            after[f], before[reference],
            "independent splice record frame {f}"
        );
    }
    let newpcm = kimo_core::audio::mix_strict(&s.project).unwrap();
    let mut oracle = pcm.clone();
    oracle[2 * sample(8) as usize..2 * sample(21) as usize]
        .copy_from_slice(&pcm[2 * sample(13) as usize..2 * sample(26) as usize]);
    oracle[2 * sample(21) as usize..].fill(0.);
    assert_eq!(newpcm, oracle);
    op(&mut s, "undo", json!({}));
    assert_eq!(all_frames(&mut s), before);
    assert_eq!(kimo_core::audio::mix_strict(&s.project).unwrap(), pcm);
    op(&mut s, "redo", json!({}));
    assert_eq!(all_frames(&mut s), after);
    let path = dir.0.join("extract.kimo");
    op(&mut s, "save_project", json!({"path":path}));
    let mut reopened = branch(&path);
    assert_eq!(all_frames(&mut reopened), after);
    assert_eq!(
        kimo_core::audio::mix_strict(&reopened.project).unwrap(),
        oracle
    );
    let reangle = json!({"multicam_id":right,"record_in_frame":8,"record_out_frame":9,"angle":2});
    let p = plan(&mut reopened, "plan_multicam_picture_range", &reangle);
    op(
        &mut reopened,
        "apply_multicam_picture_range",
        apply_args(&reangle, &p),
    );
    let edited = all_frames(&mut reopened);
    assert_eq!(
        (0..27)
            .filter(|i| edited[*i] != after[*i])
            .collect::<Vec<_>>(),
        vec![8]
    );
    assert_eq!(
        kimo_core::audio::mix_strict(&reopened.project).unwrap(),
        oracle
    );
}

#[test]
fn permute_whole_scenes_with_live_reels_and_linked_recorders_exactly() {
    let dir = Dir::new();
    let files = [
        "wide.mov",
        "side.mov",
        "reverse.mov",
        "boom.wav",
        "radio.wav",
        "J.wav",
        "L.wav",
    ]
    .map(|x| dir.0.join(x));
    for (i, seed) in [3, 29, 43].into_iter().enumerate() {
        movie(&files[i], seed);
    }
    for (i, rate, ch, seed) in [
        (3, 48000, 1, 7),
        (4, 96000, 2, 19),
        (5, 48000, 2, 37),
        (6, 48000, 2, 43),
    ] {
        bwf(&files[i], rate, ch, seed);
    }
    let mut s = fresh();
    let ids = files
        .iter()
        .map(|f| id(&mut s, "import_media", json!({"path":f}), "asset_id"))
        .collect::<Vec<_>>();
    op(&mut s, "pin_original_media", json!({"asset_ids":ids}));
    let slate = id(
        &mut s,
        "add_track",
        json!({"name":"Protected slate"}),
        "track_id",
    );
    op(
        &mut s,
        "add_clip",
        json!({"track_id":slate,"source_type":"solid","start":t(29),"duration":t(1),"color":[0.2,0.3,0.4]}),
    );
    op(&mut s, "set_track", json!({"track_id":slate,"locked":true}));
    let mut reels = vec![];
    for (lo, hi, avail, cuts, bo, ra) in [
        (
            12,
            23,
            [(11, 17, 2), (15, 22, 5), (20, 26, 7)],
            vec![(0, 12, 16), (1, 16, 21), (2, 21, 23)],
            4701,
            9403,
        ),
        (
            23,
            25,
            [(21, 28, 2), (22, 28, 4), (23, 29, 7)],
            vec![(0, 23, 24), (2, 24, 25)],
            2101,
            5401,
        ),
    ] {
        let q = json!({"record_in_frame":lo,"record_out_frame":hi,
            "cameras":avail.iter().enumerate().map(|(i,(a,b,src))|json!({"role":(["wide","side","reverse"][i]),"asset_id":ids[i],"record_in_frame":a,"record_out_frame":b,"source_in_frame":src})).collect::<Vec<_>>(),
            "sound":[{"role":"boom","asset_id":ids[3],"source_in_sample":bo,"source_clock":"native_wave","source_rate_hz":48000},{"role":"radio","asset_id":ids[4],"source_in_sample":ra,"source_clock":"native_wave","source_rate_hz":96000}],
            "picture_segments":cuts.iter().map(|(i,a,b)|json!({"angle":i,"record_in_frame":a,"record_out_frame":b})).collect::<Vec<_>>()});
        let p = plan(&mut s, "plan_native_multicam_assembly", &q);
        reels.push(op(
            &mut s,
            "apply_native_multicam_assembly",
            apply_args(&q, &p),
        ));
    }
    let track_a = reels[0]["track_id"].as_str().unwrap();
    let track_b = reels[1]["track_id"].as_str().unwrap();
    let v = id(
        &mut s,
        "add_track",
        json!({"name":"Linked superimposed picture"}),
        "track_id",
    );
    let c = id(
        &mut s,
        "add_clip",
        json!({"track_id":v,"asset_id":ids[2],"source_type":"media","start":t(11),"duration":t(13),"in_point":t(2)}),
        "clip_id",
    );
    op(&mut s, "set_audio", json!({"clip_id":c,"mute":true}));
    op(
        &mut s,
        "set_property",
        json!({"clip_id":c,"property":"opacity","value":0.18}),
    );
    let mut mtracks = vec![];
    let mut microphones = vec![];
    for (i, lead, tail, origin) in [(5, 31, 0, 7001), (6, 0, 47, 7601)] {
        let a = sample(11) - lead;
        let b = sample(24) + tail;
        let tr = id(
            &mut s,
            "add_track",
            json!({"name":format!("Recorder {i}")}),
            "track_id",
        );
        microphones.push(id(&mut s,"add_audio_clip",json!({"track_id":tr,"asset_id":ids[i],"start":a as f64/48000.,"duration":(b-a)as f64/48000.,"in_point":origin as f64/48000.}),"clip_id"));
        mtracks.push(tr);
    }
    op(
        &mut s,
        "link_av_clips",
        json!({"picture_clip_id":c,"audio_clip_ids":microphones}),
    );
    let graphic = id(
        &mut s,
        "add_track",
        json!({"name":"Ordinary selected foreground"}),
        "track_id",
    );
    let g = id(
        &mut s,
        "add_clip",
        json!({"track_id":graphic,"source_type":"solid","start":t(11),"duration":t(13),"color":[0.2,0.1,0.3]}),
        "clip_id",
    );
    op(
        &mut s,
        "set_property",
        json!({"clip_id":g,"property":"opacity","value":0.15}),
    );
    let locked = id(
        &mut s,
        "add_track",
        json!({"name":"Protected translucent foreground"}),
        "track_id",
    );
    let z = id(
        &mut s,
        "add_clip",
        json!({"track_id":locked,"source_type":"solid","start":0.,"duration":t(30),"color":[0.1,0.3,0.2]}),
        "clip_id",
    );
    op(
        &mut s,
        "set_property",
        json!({"clip_id":z,"property":"opacity","value":0.1}),
    );
    op(
        &mut s,
        "set_track",
        json!({"track_id":locked,"locked":true}),
    );
    op(
        &mut s,
        "add_marker",
        json!({"time":t(12),"duration":t(2),"name":"Contained scene note"}),
    );
    op(&mut s, "add_marker", json!({"time":t(22),"name":"Action"}));
    let req = json!({"ranges":[[0,10],[20,25],[10,20],[25,30]],"track_ids":[track_a,track_b,v,mtracks[0],mtracks[1],graphic],"marker_mode":"permute","managed_multicam_overlap_track_ids":[v,mtracks[0],mtracks[1],graphic,locked]});
    let pt = "plan_sync_section_permutation";
    let at = "apply_sync_section_permutation";
    let reject = |s: &mut Session, q: &Value, why: &str| {
        let p = plan(s, pt, q);
        assert_eq!(p["admissible"], false, "{p}");
        assert!(p["blocker"].as_str().unwrap().contains(why), "{p}");
        bad(s, at, apply_args(q, &p), why);
    };
    let mut q = req.clone();
    q["ranges"] = json!([[0, 10], [21, 25], [10, 21], [25, 30]]);
    reject(&mut s, &q, "common picture/48 kHz sample lattice");
    q = req.clone();
    q["ranges"] = json!([[0, 10], [20, 25], [10, 15], [25, 30]]);
    reject(&mut s, &q, "partition");
    q = req.clone();
    q["ranges"] = json!([[0, 11], [21, 26], [11, 21], [26, 30]]);
    reject(&mut s, &q, "orphan linked J/L");
    q = req.clone();
    q["ranges"] = json!([[0, 5], [20, 25], [5, 20], [25, 30]]);
    reject(&mut s, &q, "retained camera/recorder availability");
    q = req.clone();
    q["track_ids"] = json!([track_a, track_b, v, mtracks[0], graphic]);
    reject(&mut s, &q, "explicit sync track scope");
    q = req.clone();
    q["track_ids"] = json!([track_a, v, mtracks[0], mtracks[1], graphic]);
    reject(&mut s, &q, "unselected managed reel");
    q = req.clone();
    q["managed_multicam_overlap_track_ids"] = json!([]);
    reject(&mut s, &q, "ordinary overlap authorization");
    // Equal-delta adjacent sections coalesce, so a nominal identity
    // partition creates no new generated owners, clips or history.
    let mut identity = req.clone();
    identity["ranges"] = json!([[0, 10], [10, 20], [20, 30]]);
    identity["managed_multicam_overlap_track_ids"] = json!([]);
    let review = plan(&mut s, pt, &identity);
    assert_eq!(review["admissible"], true, "{review}");
    let h = s.undo.len();
    let no = op(&mut s, at, apply_args(&identity, &review));
    assert_eq!(no["no_history"], true);
    assert_eq!(s.undo.len(), h);
    let mut crossed = fresh();
    crossed.project = s.project.clone();
    op(
        &mut crossed,
        "add_marker",
        json!({"time":t(19),"duration":t(3),"name":"Spans changed section edge"}),
    );
    reject(&mut crossed, &req, "marker");
    let frames = |s: &mut Session| {
        render::prepare_range(&s.project, &mut s.cache, 0., t(29)).unwrap();
        (0..30)
            .map(|f| render::render_frame(&s.project, t(f), &s.cache).unwrap().d)
            .collect::<Vec<_>>()
    };
    let before = frames(&mut s);
    let pcm = kimo_core::audio::mix_strict(&s.project).unwrap();
    let old = s.project.tracks.clone();
    let p = plan(&mut s, pt, &req);
    assert_eq!(p["admissible"], true, "{p}");
    q = req.clone();
    q["marker_mode"] = json!("preserve");
    bad(&mut s, at, apply_args(&q, &p), "stale");
    let path = &files[0];
    let data = std::fs::read(path).unwrap();
    let stamp = std::fs::metadata(path).unwrap().modified().unwrap();
    let swap = |b: &[u8]| {
        std::fs::write(path, b).unwrap();
        std::fs::OpenOptions::new()
            .write(true)
            .open(path)
            .unwrap()
            .set_times(std::fs::FileTimes::new().set_modified(stamp))
            .unwrap();
    };
    let mut altered = data.clone();
    *altered.last_mut().unwrap() ^= 1;
    swap(&altered);
    bad(&mut s, at, apply_args(&req, &p), "identity");
    swap(&data);
    let h = s.undo.len();
    let out = op(&mut s, at, apply_args(&req, &p));
    assert_eq!(s.undo.len(), h + 1);
    assert_eq!(out["changes"], p["changes"]);
    let rendered = frames(&mut s);
    let order: Vec<usize> = (0..10).chain(20..25).chain(10..20).chain(25..30).collect();
    for i in 0..30 {
        assert_eq!(rendered[i], before[order[i]], "permutation frame {i}");
    }
    let mut expected_pcm = vec![];
    for (a, b) in [(0, 10), (20, 25), (10, 20), (25, 30)] {
        expected_pcm.extend_from_slice(&pcm[2 * sample(a) as usize..2 * sample(b) as usize]);
    }
    expected_pcm.extend_from_slice(&pcm[2 * sample(30) as usize..]);
    assert_eq!(
        kimo_core::audio::mix_strict(&s.project).unwrap(),
        expected_pcm
    );
    let result = out["changes"]["managed_reels"].as_array().unwrap();
    assert_eq!(result.len(), 2);
    assert_eq!(result[0]["surviving_reels"].as_array().unwrap().len(), 2);
    let right = &result[0]["surviving_reels"][1];
    assert_eq!(right["record_in_frame"], 10);
    assert_eq!(right["record_out_frame"], 13);
    assert_eq!(right["camera_availability"][0]["record_in_frame"], 1);
    assert_eq!(
        right["fixed_audio_clips"][1]["native_source_in_sample"],
        9403 + 2 * (sample(20) - sample(12))
    );
    assert_eq!(s.project.editorial.multicams.len(), 3);
    assert_eq!(s.project.editorial.av_links.len(), 2);
    for tr in [&old[0], old.last().unwrap()] {
        let next = s.project.tracks.iter().find(|x| x.id == tr.id).unwrap();
        assert_eq!(
            serde_json::to_vec(next).unwrap(),
            serde_json::to_vec(tr).unwrap()
        );
        assert!(
            next.clips
                .iter()
                .zip(&tr.clips)
                .all(|(a, b)| std::sync::Arc::ptr_eq(a, b))
        );
    }
    let markers = out["changes"]["markers"].as_array().unwrap();
    assert_eq!(markers.len(), 2);
    assert_eq!(markers[0]["new_record_in"], 17);
    assert_eq!(markers[1]["new_record_in"], 12);
    op(&mut s, "undo", json!({}));
    assert_eq!(frames(&mut s), before);
    assert_eq!(kimo_core::audio::mix_strict(&s.project).unwrap(), pcm);
    op(&mut s, "redo", json!({}));
    assert_eq!(frames(&mut s), rendered);
    let saved = dir.0.join("permuted.kimo");
    op(&mut s, "save_project", json!({"path":saved}));
    let mut open = branch(&saved);
    assert_eq!(frames(&mut open), rendered);
    assert_eq!(
        kimo_core::audio::mix_strict(&open.project).unwrap(),
        expected_pcm
    );
    let req = json!({"multicam_id":right["multicam_id"],"record_in_frame":10,"record_out_frame":11,"angle":2});
    let p = plan(&mut open, "plan_multicam_picture_range", &req);
    op(
        &mut open,
        "apply_multicam_picture_range",
        apply_args(&req, &p),
    );
    let after = frames(&mut open);
    assert_eq!(
        (0..30)
            .filter(|i| after[*i] != rendered[*i])
            .collect::<Vec<_>>(),
        vec![10]
    );
    assert_eq!(
        kimo_core::audio::mix_strict(&open.project).unwrap(),
        expected_pcm
    );
}

#[test]
fn immutable_donor_scene_copy_inserts_live_reels_and_ripples_originals() {
    let dir = Dir::new();
    let files = [
        "wide.mov",
        "side.mov",
        "reverse.mov",
        "boom.wav",
        "radio.wav",
        "J.wav",
        "L.wav",
    ]
    .map(|x| dir.0.join(x));
    for (i, seed) in [3, 29, 43].into_iter().enumerate() {
        movie(&files[i], seed);
    }
    for (i, rate, ch, seed) in [
        (3, 48000, 1, 7),
        (4, 96000, 2, 19),
        (5, 48000, 2, 37),
        (6, 48000, 2, 43),
    ] {
        bwf(&files[i], rate, ch, seed);
    }
    let mut s = fresh();
    let ids = files
        .iter()
        .map(|f| id(&mut s, "import_media", json!({"path":f}), "asset_id"))
        .collect::<Vec<_>>();
    op(&mut s, "pin_original_media", json!({"asset_ids":ids}));
    let slate = id(
        &mut s,
        "add_track",
        json!({"name":"Selected program endpoint"}),
        "track_id",
    );
    op(
        &mut s,
        "add_clip",
        json!({"track_id":slate,"source_type":"solid","start":t(29),"duration":t(1),"color":[0.2,0.3,0.4]}),
    );
    let mut reels = vec![];
    for (lo, hi, avail, cuts, bo, ra) in [
        (
            12,
            23,
            [(11, 17, 2), (15, 22, 5), (20, 26, 7)],
            vec![(0, 12, 16), (1, 16, 21), (2, 21, 23)],
            4701,
            9403,
        ),
        (
            23,
            25,
            [(21, 28, 2), (22, 28, 4), (23, 29, 7)],
            vec![(0, 23, 24), (2, 24, 25)],
            2101,
            5401,
        ),
    ] {
        let q = json!({"record_in_frame":lo,"record_out_frame":hi,
            "cameras":avail.iter().enumerate().map(|(i,(a,b,src))|json!({"role":(["wide","side","reverse"][i]),"asset_id":ids[i],"record_in_frame":a,"record_out_frame":b,"source_in_frame":src})).collect::<Vec<_>>(),
            "sound":[{"role":"boom","asset_id":ids[3],"source_in_sample":bo,"source_clock":"native_wave","source_rate_hz":48000},{"role":"radio","asset_id":ids[4],"source_in_sample":ra,"source_clock":"native_wave","source_rate_hz":96000}],
            "picture_segments":cuts.iter().map(|(i,a,b)|json!({"angle":i,"record_in_frame":a,"record_out_frame":b})).collect::<Vec<_>>()});
        let p = plan(&mut s, "plan_native_multicam_assembly", &q);
        reels.push(op(
            &mut s,
            "apply_native_multicam_assembly",
            apply_args(&q, &p),
        ));
    }
    let track_a = reels[0]["track_id"].as_str().unwrap();
    let track_b = reels[1]["track_id"].as_str().unwrap();
    let v = id(
        &mut s,
        "add_track",
        json!({"name":"Linked superimposed picture"}),
        "track_id",
    );
    let c = id(
        &mut s,
        "add_clip",
        json!({"track_id":v,"asset_id":ids[2],"source_type":"media","start":t(11),"duration":t(13),"in_point":t(2)}),
        "clip_id",
    );
    op(&mut s, "set_audio", json!({"clip_id":c,"mute":true}));
    op(
        &mut s,
        "set_property",
        json!({"clip_id":c,"property":"opacity","value":0.18}),
    );
    let mut mtracks = vec![];
    let mut microphones = vec![];
    for (i, lead, tail, origin) in [(5, 31, 0, 7001), (6, 0, 47, 7601)] {
        let a = sample(11) - lead;
        let b = sample(24) + tail;
        let tr = id(
            &mut s,
            "add_track",
            json!({"name":format!("Recorder {i}")}),
            "track_id",
        );
        microphones.push(id(&mut s,"add_audio_clip",json!({"track_id":tr,"asset_id":ids[i],"start":a as f64/48000.,"duration":(b-a)as f64/48000.,"in_point":origin as f64/48000.}),"clip_id"));
        mtracks.push(tr);
    }
    op(
        &mut s,
        "link_av_clips",
        json!({"picture_clip_id":c,"audio_clip_ids":microphones}),
    );
    let graphic = id(
        &mut s,
        "add_track",
        json!({"name":"Selected static foreground"}),
        "track_id",
    );
    let g = id(
        &mut s,
        "add_clip",
        json!({"track_id":graphic,"source_type":"solid","start":t(11),"duration":t(13),"color":[0.2,0.1,0.3]}),
        "clip_id",
    );
    op(
        &mut s,
        "set_property",
        json!({"clip_id":g,"property":"opacity","value":0.15}),
    );
    let locked = id(
        &mut s,
        "add_track",
        json!({"name":"Protected translucent foreground"}),
        "track_id",
    );
    let z = id(
        &mut s,
        "add_clip",
        json!({"track_id":locked,"source_type":"solid","start":0.,"duration":t(30),"color":[0.1,0.3,0.2]}),
        "clip_id",
    );
    op(
        &mut s,
        "set_property",
        json!({"clip_id":z,"property":"opacity","value":0.1}),
    );
    op(
        &mut s,
        "set_track",
        json!({"track_id":locked,"locked":true}),
    );
    op(
        &mut s,
        "add_marker",
        json!({"time":t(12),"duration":t(2),"name":"Original note"}),
    );
    op(
        &mut s,
        "add_marker",
        json!({"time":t(22),"name":"Donor action"}),
    );
    let req = json!({"source_in_frame":20,"source_out_frame":25,"destination_record_frame":15,"sync_track_ids":[slate,track_a,track_b,v,mtracks[0],mtracks[1],graphic],"marker_mode":"ripple_copy","managed_multicam_overlap_track_ids":[v,mtracks[0],mtracks[1],graphic,locked]});
    let pt = "plan_live_scene_insert";
    let at = "apply_live_scene_insert";
    let reject = |s: &mut Session, q: &Value, why: &str| {
        let p = plan(s, pt, q);
        assert_eq!(p["admissible"], false, "{p}");
        assert!(p["blocker"].as_str().unwrap().contains(why), "{p}");
        bad(s, at, apply_args(q, &p), why);
    };
    let mut q = req.clone();
    q["destination_record_frame"] = json!(16);
    reject(&mut s, &q, "common picture/48 kHz sample lattice");
    q = req.clone();
    q["source_out_frame"] = json!(24);
    reject(&mut s, &q, "common picture/48 kHz sample lattice");
    q = req.clone();
    q["source_in_frame"] = json!(6);
    q["source_out_frame"] = json!(11);
    q["destination_record_frame"] = json!(16);
    reject(&mut s, &q, "orphan linked J/L");
    q = req.clone();
    q["destination_record_frame"] = json!(0);
    reject(&mut s, &q, "retained camera/recorder availability");
    q = req.clone();
    q["sync_track_ids"] = json!([slate, track_a, track_b, v, mtracks[0], graphic]);
    reject(&mut s, &q, "explicit sync track scope");
    q = req.clone();
    q["sync_track_ids"] = json!([slate, track_a, v, mtracks[0], mtracks[1], graphic]);
    reject(&mut s, &q, "unselected managed reel");
    q = req.clone();
    q["managed_multicam_overlap_track_ids"] = json!([]);
    reject(&mut s, &q, "ordinary overlap authorization");
    q = req.clone();
    q["sync_track_ids"] = json!([track_a, track_b, v, mtracks[0], mtracks[1], graphic]);
    // The now-unselected endpoint slate overlaps the shifted downstream
    // reel; acknowledge that final overlap to exercise the duration gate.
    q["managed_multicam_overlap_track_ids"] =
        json!([slate, v, mtracks[0], mtracks[1], graphic, locked]);
    reject(&mut s, &q, "program duration");
    // Donor can also be intersected by the destination itself: copy from
    // the immutable original scene, not from a freshly rippled suffix.
    let mut self_insert = fresh();
    self_insert.project = s.project.clone();
    let mut inside = req.clone();
    inside["source_in_frame"] = json!(12);
    inside["source_out_frame"] = json!(22);
    inside["destination_record_frame"] = json!(17);
    inside["marker_mode"] = json!("preserve");
    let preview = plan(&mut self_insert, pt, &inside);
    assert_eq!(preview["admissible"], true, "{preview}");
    let edited = op(&mut self_insert, at, apply_args(&inside, &preview));
    assert_eq!(edited["changes"]["new_program_frames"], 40);
    let copied = edited["changes"]["managed_reels"][0]["surviving_reels"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["donor_copy"] == true)
        .unwrap();
    assert_eq!(copied["old_retained_record_in_frame"], 12);
    assert_eq!(copied["old_retained_record_out_frame"], 22);
    assert_eq!(copied["record_in_frame"], 17);
    assert_eq!(copied["record_out_frame"], 27);
    assert_eq!(
        copied["fixed_audio_clips"][1]["native_source_in_sample"],
        9403
    );
    let mut crossing = fresh();
    crossing.project = s.project.clone();
    op(
        &mut crossing,
        "add_marker",
        json!({"time":t(14),"duration":t(3),"name":"Crosses insertion"}),
    );
    reject(&mut crossing, &req, "marker crosses insertion boundary");
    let frames = |s: &mut Session, end: i64| {
        render::prepare_range(&s.project, &mut s.cache, 0., t(end - 1)).unwrap();
        (0..end)
            .map(|f| render::render_frame(&s.project, t(f), &s.cache).unwrap().d)
            .collect::<Vec<_>>()
    };
    let before = frames(&mut s, 30);
    let pcm = kimo_core::audio::mix_strict(&s.project).unwrap();
    let mut no_overlay = fresh();
    no_overlay.project = s.project.clone();
    no_overlay.project.tracks.retain(|x| x.id != locked);
    let bare = frames(&mut no_overlay, 30);
    let old = s.project.tracks.last().unwrap().clone();
    let old_recipes = s.project.editorial.multicams.clone();
    let review = plan(&mut s, pt, &req);
    assert_eq!(review["admissible"], true, "{review}");
    q = req.clone();
    q["marker_mode"] = json!("preserve");
    bad(&mut s, at, apply_args(&q, &review), "stale");
    let path = &files[0];
    let data = std::fs::read(path).unwrap();
    let stamp = std::fs::metadata(path).unwrap().modified().unwrap();
    let swap = |b: &[u8]| {
        std::fs::write(path, b).unwrap();
        std::fs::OpenOptions::new()
            .write(true)
            .open(path)
            .unwrap()
            .set_times(std::fs::FileTimes::new().set_modified(stamp))
            .unwrap();
    };
    let mut changed = data.clone();
    *changed.last_mut().unwrap() ^= 1;
    swap(&changed);
    bad(&mut s, at, apply_args(&req, &review), "identity");
    swap(&data);
    let h = s.undo.len();
    let result = op(&mut s, at, apply_args(&req, &review));
    assert_eq!(s.undo.len(), h + 1);
    assert_eq!(result["changes"], review["changes"]);
    let report = &result["changes"];
    assert_eq!(report["new_program_frames"], 35);
    assert_eq!(report["ripple_record_samples"], 8008);
    assert_eq!(report["donor_record_sample_delta"], -8008);
    assert_eq!(report["copied_managed_reels"], 2);
    let after = frames(&mut s, 35);
    let order: Vec<usize> = (0..15).chain(20..25).chain(15..30).collect();
    for f in 0..35 {
        assert_eq!(
            after[f],
            if f < 30 {
                &before[order[f]]
            } else {
                &bare[order[f]]
            }
            .clone(),
            "copy-insert frame {f}"
        );
    }
    let mut expected = vec![];
    for (a, b) in [(0, 15), (20, 25), (15, 30)] {
        expected.extend_from_slice(&pcm[2 * sample(a) as usize..2 * sample(b) as usize]);
    }
    expected.extend_from_slice(&pcm[2 * sample(30) as usize..]);
    assert_eq!(kimo_core::audio::mix_strict(&s.project).unwrap(), expected);
    let managed = report["managed_reels"].as_array().unwrap();
    let copy = managed[0]["surviving_reels"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["donor_copy"] == true)
        .unwrap();
    let gid = copy["multicam_id"].as_str().unwrap();
    assert_eq!(copy["record_in_frame"], 15);
    assert_eq!(copy["record_out_frame"], 18);
    assert_eq!(
        copy["fixed_audio_clips"][1]["native_source_in_sample"],
        9403 + 2 * (sample(20) - sample(12))
    );
    assert_eq!(copy["camera_availability"][0]["record_in_frame"], 6);
    let whole = managed[1]["surviving_reels"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["donor_copy"] == true)
        .unwrap();
    let original_id = reels[1]["multicam_id"].as_str().unwrap();
    let original = &s.project.editorial.multicams[original_id];
    let duplicate = &s.project.editorial.multicams[whole["multicam_id"].as_str().unwrap()];
    assert_eq!(
        original.generated_ids,
        old_recipes[original_id].generated_ids
    );
    assert!(
        duplicate
            .angles
            .iter()
            .zip(&original.angles)
            .all(|(a, b)| a.id != b.id)
    );
    assert!(
        duplicate
            .generated_ids
            .values()
            .all(|a| !original.generated_ids.values().any(|b| a == b))
    );
    assert_eq!(s.project.editorial.multicams.len(), 5);
    assert_eq!(s.project.editorial.av_links.len(), 3);
    assert_eq!(
        serde_json::to_vec(&old).unwrap(),
        serde_json::to_vec(s.project.tracks.last().unwrap()).unwrap()
    );
    assert!(
        old.clips
            .iter()
            .zip(&s.project.tracks.last().unwrap().clips)
            .all(|(a, b)| std::sync::Arc::ptr_eq(a, b))
    );
    assert_eq!(report["markers"].as_array().unwrap().len(), 2);
    op(&mut s, "undo", json!({}));
    assert_eq!(frames(&mut s, 30), before);
    assert_eq!(kimo_core::audio::mix_strict(&s.project).unwrap(), pcm);
    op(&mut s, "redo", json!({}));
    assert_eq!(frames(&mut s, 35), after);
    let saved = dir.0.join("inserted.kimo");
    op(&mut s, "save_project", json!({"path":saved}));
    let mut open = branch(&saved);
    assert_eq!(frames(&mut open, 35), after);
    let q = json!({"multicam_id":gid,"record_in_frame":15,"record_out_frame":16,"angle":2});
    let p = plan(&mut open, "plan_multicam_picture_range", &q);
    op(
        &mut open,
        "apply_multicam_picture_range",
        apply_args(&q, &p),
    );
    let edit = frames(&mut open, 35);
    assert_eq!(
        (0..35)
            .filter(|i| edit[*i] != after[*i])
            .collect::<Vec<_>>(),
        vec![15]
    );
    assert_eq!(
        kimo_core::audio::mix_strict(&open.project).unwrap(),
        expected
    );
}

#[test]
fn native_managed_recorder_crossfade_uses_actual_odd_phase_handles_without_picture_changes() {
    let dir = Dir::new();
    let files = [
        "left.mov",
        "right.mov",
        "L48.wav",
        "L96.wav",
        "R48.wav",
        "R96.wav",
        "below.wav",
        "above.wav",
    ]
    .map(|x| dir.0.join(x));
    for (i, seed) in [3, 29].into_iter().enumerate() {
        movie(&files[i], seed);
    }
    for (i, rate, ch, seed) in [
        (2, 48000, 1, 7),
        (3, 96000, 2, 19),
        (4, 48000, 1, 31),
        (5, 96000, 2, 37),
        (6, 48000, 1, 53),
        (7, 48000, 1, 59),
    ] {
        bwf(&files[i], rate, ch, seed);
    }
    let mut s = fresh();
    protected(&mut s);
    let ids = files
        .iter()
        .map(|f| id(&mut s, "import_media", json!({"path":f}), "asset_id"))
        .collect::<Vec<_>>();
    op(&mut s, "pin_original_media", json!({"asset_ids":ids}));
    let lower = id(
        &mut s,
        "add_track",
        json!({"name":"Protected lower PCM"}),
        "track_id",
    );
    let fixed = |s: &mut Session, tr: &str, asset: &str, first: i64| {
        let c = id(
            s,
            "add_audio_clip",
            json!({"track_id":tr,"asset_id":asset,"start":0.,"duration":sample(14)as f64/48000.,"in_point":first as f64/48000.,"volume":0.5}),
            "clip_id",
        );
        op(s, "set_native_pcm_clock", json!({"clip_id":c}));
    };
    fixed(&mut s, &lower, &ids[6], 117);
    op(&mut s, "set_track", json!({"track_id":lower,"locked":true}));
    let mut reels = vec![];
    for (lo, hi, angle, bo, ra, i) in [(1, 7, 0, 4701, 9403, 2), (7, 13, 1, 9001, 12031, 4)] {
        let req = json!({"record_in_frame":lo,"record_out_frame":hi,
            "cameras":[{"role":"wide","asset_id":ids[0],"record_in_frame":0,"record_out_frame":14,"source_in_frame":2},{"role":"reverse","asset_id":ids[1],"record_in_frame":0,"record_out_frame":14,"source_in_frame":5}],
            "sound":[{"role":"boom","asset_id":ids[i],"source_in_sample":bo,"source_clock":"native_wave","source_rate_hz":48000},{"role":"radio","asset_id":ids[i+1],"source_in_sample":ra,"source_clock":"native_wave","source_rate_hz":96000}],
            "picture_segments":[{"angle":angle,"record_in_frame":lo,"record_out_frame":hi}]});
        let p = plan(&mut s, "plan_native_multicam_assembly", &req);
        reels.push(op(
            &mut s,
            "apply_native_multicam_assembly",
            apply_args(&req, &p),
        ));
    }
    let top = id(
        &mut s,
        "add_track",
        json!({"name":"Protected upper PCM and picture"}),
        "track_id",
    );
    fixed(&mut s, &top, &ids[7], 319);
    let overlay = id(
        &mut s,
        "add_clip",
        json!({"track_id":top,"source_type":"solid","start":0.,"duration":t(14),"color":[0.2,0.1,0.3]}),
        "clip_id",
    );
    op(
        &mut s,
        "set_property",
        json!({"clip_id":overlay,"property":"opacity","value":0.2}),
    );
    op(&mut s, "set_track", json!({"track_id":top,"locked":true}));
    let left = reels[0]["multicam_id"].as_str().unwrap();
    let right = reels[1]["multicam_id"].as_str().unwrap();
    let req = json!({"left_multicam_id":left,"right_multicam_id":right,"before_samples":480,"after_samples":720,
        "law":"linear","role_pairs":[{"left_role":"boom","right_role":"boom"},{"left_role":"radio","right_role":"radio"}]});
    let pt = "plan_managed_recorder_crossfade";
    let at = "apply_managed_recorder_crossfade";
    let mut q = req.clone();
    q["before_samples"] = json!(5952);
    bad(&mut s, pt, q, "128 real native FIR handles");
    q = req.clone();
    q["before_samples"] = json!(7000);
    bad(&mut s, pt, q, "leading native source handle");
    q = req.clone();
    q["role_pairs"] =
        json!([{"left_role":"boom","right_role":"boom"},{"left_role":"boom","right_role":"radio"}]);
    bad(&mut s, pt, q, "duplicate role pairing");
    q = req.clone();
    q["role_pairs"] = json!([{"left_role":"boom","right_role":"boom"}]);
    bad(&mut s, pt, q, "every recorder role");
    let tr = reels[0]["track_id"].as_str().unwrap();
    op(&mut s, "set_track", json!({"track_id":tr,"locked":true}));
    bad(&mut s, pt, req.clone(), "unlocked");
    op(&mut s, "set_track", json!({"track_id":tr,"locked":false}));
    let frames = |s: &mut Session| {
        render::prepare_range(&s.project, &mut s.cache, 0., t(13)).unwrap();
        (0..14)
            .map(|f| render::render_frame(&s.project, t(f), &s.cache).unwrap().d)
            .collect::<Vec<_>>()
    };
    let before = frames(&mut s);
    let orig = kimo_core::audio::mix_strict(&s.project).unwrap();
    let tracks = s.project.tracks.clone();
    let recipes = serde_json::to_vec(&s.project.editorial.multicams).unwrap();
    let h = weights();
    let oracle = |fade: Option<&str>| {
        let cut = sample(7);
        let lo = cut - 480;
        let hi = cut + 720;
        let mut result = vec![0f32; orig.len()];
        for i in 0..sample(14) {
            let a = (f24(i + 117, 0, 53) * std::f64::consts::FRAC_1_SQRT_2) as f32 * 0.5;
            let b = (f24(i + 319, 0, 59) * std::f64::consts::FRAC_1_SQRT_2) as f32 * 0.5;
            for ch in 0..2 {
                let mut mix = a;
                for (start, end, source48, source96, seed48, seed96, incoming) in [
                    (sample(1), cut, 4701, 9403, 7, 19, false),
                    (cut, sample(13), 9001, 12031, 31, 37, true),
                ] {
                    let active = if fade.is_some() {
                        if incoming {
                            (lo..end).contains(&i)
                        } else {
                            (start..hi).contains(&i)
                        }
                    } else {
                        (start..end).contains(&i)
                    };
                    if !active {
                        continue;
                    }
                    let gain = if fade.is_some() && (lo..hi).contains(&i) {
                        let u = (i - lo) as f64 / 1200.;
                        match (fade.unwrap(), incoming) {
                            ("equal_power", true) => (std::f64::consts::FRAC_PI_2 * u).sin() as f32,
                            ("equal_power", false) => {
                                (std::f64::consts::FRAC_PI_2 * u).cos() as f32
                            }
                            (_, true) => u as f32,
                            (_, false) => (1. - u) as f32,
                        }
                    } else {
                        1.
                    };
                    let n = i - start;
                    let v48 =
                        (f24(source48 + n, 0, seed48) * std::f64::consts::FRAC_1_SQRT_2) as f32;
                    let v96 = h
                        .iter()
                        .enumerate()
                        .map(|(j, w)| f24(source96 + 2 * n + j as i64 - 128, ch, seed96) * w)
                        .sum::<f64>() as f32;
                    mix += v48 * gain;
                    mix += v96 * gain;
                }
                result[i as usize * 2 + ch] = mix + b;
            }
        }
        result
    };
    let check = |actual: &[f32], want: &[f32]| {
        assert_eq!(actual.len(), want.len());
        for (i, (&a, &b)) in actual.iter().zip(want).enumerate() {
            assert!((a - b).abs() <= 1e-7, "crossfade sample {i}: {a} vs {b}");
            assert_eq!(code(a), code(b), "PCM16 code {i}");
        }
    };
    check(&orig, &oracle(None));
    let p = plan(&mut s, pt, &req);
    assert_eq!(p["cut_sample"], sample(7));
    assert_eq!(p["record_in_sample"], sample(7) - 480);
    assert_eq!(p["record_out_sample"], sample(7) + 720);
    q = req.clone();
    q["after_samples"] = json!(721);
    bad(&mut s, at, apply_args(&q, &p), "stale");
    let path = &files[5];
    let data = std::fs::read(path).unwrap();
    let stamp = std::fs::metadata(path).unwrap().modified().unwrap();
    let swap = |b: &[u8]| {
        std::fs::write(path, b).unwrap();
        std::fs::OpenOptions::new()
            .write(true)
            .open(path)
            .unwrap()
            .set_times(std::fs::FileTimes::new().set_modified(stamp))
            .unwrap();
    };
    let mut decoy = data.clone();
    *decoy.last_mut().unwrap() ^= 1;
    swap(&decoy);
    bad(&mut s, at, apply_args(&req, &p), "identity");
    swap(&data);
    let n = s.undo.len();
    let result = op(&mut s, at, apply_args(&req, &p));
    assert_eq!(s.undo.len(), n + 1);
    let fid = result["crossfade_id"].as_str().unwrap();
    let diff = op(&mut s, "project_diff", json!({"a":"undo:1","b":"current"}));
    assert_eq!(diff["identical"], false);
    assert_eq!(diff["counts"]["changed"], 0);
    assert_eq!(
        diff["editorial_changes"]["managed_recorder_crossfades"],
        true
    );
    assert_eq!(
        diff["editorial_changes"]["verified_dpx_interpretations"],
        false
    );
    assert_eq!(
        serde_json::to_vec(&s.project.editorial.multicams).unwrap(),
        recipes
    );
    for (old, new) in tracks.iter().zip(&s.project.tracks) {
        assert_eq!(
            serde_json::to_vec(old).unwrap(),
            serde_json::to_vec(new).unwrap()
        );
        assert!(
            old.clips
                .iter()
                .zip(&new.clips)
                .all(|(a, b)| std::sync::Arc::ptr_eq(a, b))
        );
    }
    assert_eq!(frames(&mut s), before);
    let linear = kimo_core::audio::mix_strict(&s.project).unwrap();
    check(&linear, &oracle(Some("linear")));
    let a = 2 * (sample(7) - 480) as usize;
    let b = 2 * (sample(7) + 720) as usize;
    assert_eq!(&linear[..a], &orig[..a]);
    assert_eq!(&linear[b..], &orig[b..]);
    assert_ne!(&linear[a..b], &orig[a..b]);
    bad(&mut s, pt, req.clone(), "disjoint reel owners");
    bad(
        &mut s,
        "plan_multicam_split",
        json!({"multicam_id":right,"split_record_frame":10}),
        "managed recorder crossfade",
    );
    bad(
        &mut s,
        "export_aaf",
        json!({"path":dir.0.join("unsupported.aaf")}),
        "crossfade",
    );
    op(&mut s, "undo", json!({}));
    assert_eq!(kimo_core::audio::mix_strict(&s.project).unwrap(), orig);
    op(&mut s, "redo", json!({}));
    assert_eq!(kimo_core::audio::mix_strict(&s.project).unwrap(), linear);
    let path = dir.0.join("fade.kimo");
    op(&mut s, "save_project", json!({"path":path}));
    let json: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    assert_eq!(json["kimo"]["schema_version"], 33);
    let mut open = branch(&path);
    assert_eq!(frames(&mut open), before);
    assert_eq!(kimo_core::audio::mix_strict(&open.project).unwrap(), linear);
    op(
        &mut open,
        "clear_managed_recorder_crossfade",
        json!({"crossfade_id":fid}),
    );
    assert_eq!(kimo_core::audio::mix_strict(&open.project).unwrap(), orig);
    op(&mut open, "undo", json!({}));
    assert_eq!(kimo_core::audio::mix_strict(&open.project).unwrap(), linear);
    op(&mut open, "redo", json!({}));
    assert_eq!(kimo_core::audio::mix_strict(&open.project).unwrap(), orig);
    let mut eq = req.clone();
    eq["law"] = json!("equal_power");
    let p = plan(&mut open, pt, &eq);
    op(&mut open, at, apply_args(&eq, &p));
    let power = kimo_core::audio::mix_strict(&open.project).unwrap();
    check(&power, &oracle(Some("equal_power")));
    assert_eq!(&power[..a], &orig[..a]);
    assert_eq!(&power[b..], &orig[b..]);
    assert_ne!(&power[a..b], &linear[a..b]);
}
