//! Real independently authored BMC PCM LTC in actual camera MOV and WAV
//! sources; exact channel/sample timestamps and calibrated dailies placement.
#[path = "support/ltc_wave.rs"]
mod wave;
use kimo_core::commands::{dispatch, Session};
use serde_json::{json, Value};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};
use wave::{Format, Signal};
const F: Format = Format {
    rate_num: 30_000,
    rate_den: 1001,
    nominal: 30,
    drop: true,
};
struct Temp(PathBuf);
impl Temp {
    fn new() -> Self {
        let p = std::env::temp_dir().join(format!(
            "kimo-native-ltc-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir(&p).unwrap();
        Self(p)
    }
    fn p(&self, n: &str) -> PathBuf {
        self.0.join(n)
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
fn op(s: &mut Session, n: &str, a: Value) -> Value {
    dispatch(s, n, &a).unwrap_or_else(|e| panic!("{n}: {e}"))
}
fn asset(s: &mut Session, p: &Path) -> String {
    let id = op(s, "import_media", json!({"path":p}))["asset_id"]
        .as_str()
        .unwrap()
        .to_owned();
    op(s, "pin_original_media", json!({"asset_ids":[id]}));
    id
}
fn camera(audio: &Path, out: &Path) {
    let p = Command::new("ffmpeg")
        .args([
            "-v",
            "error",
            "-nostdin",
            "-f",
            "lavfi",
            "-i",
            "color=blue:s=64x64:r=25:d=3",
            "-i",
        ])
        .arg(audio)
        .args([
            "-map",
            "0:v:0",
            "-map",
            "1:a:0",
            "-c:v",
            "libx264",
            "-threads:v",
            "1",
            "-pix_fmt",
            "yuv420p",
            "-c:a",
            "pcm_s16le",
            "-shortest",
        ])
        .arg(out)
        .output()
        .unwrap();
    assert!(p.status.success(), "{}", String::from_utf8_lossy(&p.stderr));
}
fn packet_gap(audio: &Path, out: &Path) {
    // Matroska PCM with exact 20 ms packets until a deliberate 100 ms
    // timestamp jump at native sample 48000. MOV may normalize the gap;
    // prove the actual container packet clock independently below.
    let r = Command::new("ffmpeg")
        .args(["-v", "error", "-nostdin", "-threads", "1", "-i"])
        .arg(audio)
        .args([
            "-map",
            "0:a:0",
            "-filter_threads",
            "1",
            "-af",
            "asetnsamples=n=960:p=0,asetpts=PTS+if(gte(N\\,48000)\\,4800\\,0)",
            "-c:a",
            "pcm_s16le",
        ])
        .arg(out)
        .output()
        .unwrap();
    assert!(r.status.success(), "{}", String::from_utf8_lossy(&r.stderr));
    let q = Command::new("ffprobe")
        .args([
            "-v",
            "error",
            "-select_streams",
            "a:0",
            "-show_streams",
            "-show_packets",
            "-show_entries",
            "stream=time_base:packet=pts,duration,size",
            "-of",
            "json",
        ])
        .arg(out)
        .output()
        .unwrap();
    assert!(q.status.success());
    let j: Value = serde_json::from_slice(&q.stdout).unwrap();
    assert_eq!(j["streams"][0]["time_base"], "1/1000");
    assert_eq!(j["packets"][49]["pts"], 980);
    assert_eq!(j["packets"][49]["duration"], 20);
    assert_eq!(
        j["packets"][50]["pts"], 1100,
        "actual native 100ms PTS discontinuity"
    );
}
fn inspect(id: &str, ch: usize, count: i64) -> Value {
    json!({"asset_id":id,"channel":ch,"fps_num":30000,"fps_den":1001,"drop_frame":true,"start_sample":0,"sample_count":count,"return_words":true})
}
fn verify(r: &Value, authored: &Signal) {
    assert_eq!(r["sample_stable"], true);
    let words = r["codewords"].as_array().unwrap();
    assert!(words.len() > 30);
    assert!(r["run_coverage"].as_f64().unwrap() > 0.90);
    let mut skip = false;
    for (i, w) in words.iter().enumerate() {
        let l = w["label"].as_str().unwrap();
        let expected = authored
            .words
            .iter()
            .find(|x| x.label == l)
            .unwrap_or_else(|| panic!("unexpected LTC label {l}"));
        assert_eq!(
            w["codeword_start_sample"], expected.start_sample,
            "exact actual authored transition at {l}"
        );
        if i > 0 && words[i - 1]["label"] == "00:00:59;29" {
            assert_eq!(w["label"], "00:01:00;02");
            skip = true;
        }
    }
    assert!(skip, "actual sampled drop-frame boundary must be observed");
}
fn clip(s: &mut Session, a: &str, start: f64, source_sample: i64) -> String {
    let tr = op(s, "add_track", json!({}))["track_id"].clone();
    op(s,"add_clip",json!({"track_id":tr,"source_type":"media","asset_id":a,"start":start,"duration":2.0,"in_point":source_sample as f64/48000.}))["clip_id"].as_str().unwrap().to_owned()
}
fn bad(s: &mut Session, n: &str, a: Value, needle: &str) {
    let p = serde_json::to_vec(&s.project).unwrap();
    let h = (s.undo.len(), s.redo.len());
    let e = dispatch(s, n, &a).expect_err("LTC ambiguous source must be rejected");
    assert!(e.contains(needle), "{e}");
    assert_eq!(serde_json::to_vec(&s.project).unwrap(), p);
    assert_eq!((s.undo.len(), s.redo.len()), h);
}
#[test]
fn recorded_ltc_exact_native_samples_and_calibrated_dailies_sync_refuse_other_clocks() {
    let t = Temp::new();
    let a = wave::generate(F, [0, 0, 59, 27], 75, 137, 1, false, 1, 1);
    let b = wave::generate(F, [0, 0, 59, 27], 75, 442, 0, true, 1, 1);
    let drift = wave::generate(F, [0, 0, 59, 27], 75, 117, 1, false, 10008, 10000);
    let pa = t.p("camera-a.wav");
    let pb = t.p("recorder-b.wav");
    let pd = t.p("drifting-clock.wav");
    let wrong_sr = t.p("different-pcm-rate.wav");
    wave::wav(&pa, &a, 48000);
    wave::wav(&pb, &b, 48000);
    wave::wav(&pd, &drift, 48000);
    wave::wav(&wrong_sr, &a, 44100);
    let video = t.p("camera-a.mov");
    camera(&pa, &video);
    let gap = t.p("pcm-gap.mkv");
    packet_gap(&pa, &gap);
    let mut jump = wave::generate(F, [0, 0, 59, 27], 24, 137, 1, false, 1, 1);
    let second = wave::generate(F, [0, 10, 0, 0], 60, 137, 1, true, 1, 1);
    jump.stereo.extend(second.stereo);
    let jp = t.p("two-conflicting-runs.wav");
    wave::wav(&jp, &jump, 48000);
    let mut s = Session::new();
    op(
        &mut s,
        "new_project",
        json!({"width":64,"height":64,"fps":25}),
    );
    let va = asset(&mut s, &video);
    let vb = asset(&mut s, &pb);
    let vd = asset(&mut s, &pd);
    let wr = asset(&mut s, &wrong_sr);
    let ga = asset(&mut s, &gap);
    let ja = asset(&mut s, &jp);
    let ia = op(&mut s, "inspect_ltc", inspect(&va, 1, 96000));
    let ib = op(&mut s, "inspect_ltc", inspect(&vb, 0, 96000));
    verify(&ia, &a);
    verify(&ib, &b);
    assert_eq!(ia["native_audio_sample_rate"], 48000);
    assert_eq!(ib["channel"], 0);
    let d = op(&mut s, "inspect_ltc", inspect(&vd, 1, 96000));
    assert_eq!(d["sample_stable"], false);
    assert!(d["max_phase_residual_samples"].as_f64().unwrap() > 10.0);
    bad(&mut s, "inspect_ltc", inspect(&va, 0, 96000), "LTC");
    bad(
        &mut s,
        "inspect_ltc",
        inspect(&ga, 1, 96000),
        "packet clock has a gap",
    );
    bad(&mut s, "inspect_ltc", inspect(&ja, 1, 96000), "LTC");
    bad(
        &mut s,
        "inspect_ltc",
        inspect(&wr, 1, 96000),
        "native 48 kHz",
    );
    let mut wrong = inspect(&va, 1, 96000);
    wrong["drop_frame"] = false.into();
    bad(&mut s, "inspect_ltc", wrong, "drop-frame flag differs");
    let ca = clip(&mut s, &va, 1.0, 48);
    let cb = clip(&mut s, &vb, 3.0, 240);
    let cd = clip(&mut s, &vd, 5.0, 0);
    let base = serde_json::to_vec(&s.project).unwrap();
    let h = s.undo.len();
    let mut args = json!({"clip_ids":[ca,cb],"channels":[1,0],"signal_delay_samples":[0,20],"fps_num":30000,"fps_den":1001,"drop_frame":true,"analysis_samples":96000,"anchor_sample":48000,"dry_run":true});
    let plan = op(&mut s, "sync_ltc_clips", args.clone());
    // Independent physical construction: same authored label occurs in A at
    // S=137, B at S=442; source ins I=48,240, calibrated B delay=20.
    // B-A=(-442+240+20)-(-137+48)=-93 exact samples; B first.
    assert_eq!(plan["positions"][0]["start_samples"], 48093);
    assert_eq!(plan["positions"][1]["start_samples"], 48000);
    assert_eq!(plan["positions"][0]["source_in_samples"], 48);
    assert_eq!(plan["positions"][1]["source_in_samples"], 240);
    assert_eq!(plan["camera_genlock_claimed"], false);
    assert_eq!(serde_json::to_vec(&s.project).unwrap(), base);
    assert_eq!(s.undo.len(), h);
    assert_eq!(
        plan["positions"][0]["placement_rounding_residual_numerator"],
        0
    );
    let mut unstable = args.clone();
    unstable["clip_ids"] = json!([ca, cd]);
    unstable["channels"] = json!([1, 1]);
    bad(&mut s, "sync_ltc_clips", unstable, "timing drift");
    let mut no_delay = args.clone();
    no_delay
        .as_object_mut()
        .unwrap()
        .remove("signal_delay_samples");
    bad(&mut s, "sync_ltc_clips", no_delay, "signal_delay_samples");
    args["dry_run"] = false.into();
    op(&mut s, "sync_ltc_clips", args.clone());
    assert_eq!(
        (s.project.find_clip(&ca).unwrap().start * 48000.).round() as i64,
        48093
    );
    assert_eq!(
        (s.project.find_clip(&cb).unwrap().start * 48000.).round() as i64,
        48000
    );
    assert_eq!(s.project.find_clip(&ca).unwrap().in_point, 48. / 48000.);
    assert_eq!(s.project.find_clip(&cb).unwrap().in_point, 240. / 48000.);
    assert_eq!(s.project.find_clip(&cd).unwrap().start, 5.);
    assert_eq!(s.undo.len(), h + 1);
    op(&mut s, "undo", json!({}));
    assert_eq!(serde_json::to_vec(&s.project).unwrap(), base);
    // Recreate an externally supplied pin entry whose actual bytes are a
    // concat manifest disguised as .mov. It has a valid full hash and can
    // advertise native PCM with exact PTS, but those samples are in another
    // file whose SHA is not this pin. Never read a referenced external source
    // simply because the saved project's declared pin passes structural checks.
    let alias = t.p("masquerading-original.mov");
    fs::write(&alias, b"ffconcat version 1.0\nfile 'recorder-b.wav'\n").unwrap();
    let aid = s.project.gen_id("asset");
    let mut aliased_asset = s.project.assets[&vb].clone();
    aliased_asset.id = aid.clone();
    aliased_asset.path = alias.to_string_lossy().into_owned();
    let fp = kimo_core::proxy::fingerprint(&alias).unwrap();
    let mut pin = s.project.editorial.pinned_media[&vb].clone();
    pin.extension = "mov".into();
    pin.sha256 = fp.sha256;
    pin.bytes = fp.stamp.bytes;
    s.project.deps.as_mut().unwrap().insert(
        aliased_asset.path.clone(),
        kimo_core::deps::DepRecord {
            kind: "media".into(),
            rel_path: aliased_asset.path.clone(),
            size: pin.bytes,
            sha256: pin.sha256.clone(),
            hash_mode: "full".into(),
            status: "ok".into(),
            ..Default::default()
        },
    );
    s.project.assets.insert(aid.clone(), aliased_asset);
    s.project.editorial.pinned_media.insert(aid.clone(), pin);
    bad(
        &mut s,
        "inspect_ltc",
        inspect(&aid, 0, 96000),
        "verified self-contained native original",
    );
    s.project.editorial.pinned_media.remove(&aid);
    let a = s.project.assets.remove(&aid).unwrap();
    s.project.deps.as_mut().unwrap().remove(&a.path);
    // A valid changed PCM byte with the same original file size/mtime must
    // not silently become a different locked clock or a placement.
    let stamp = kimo_core::proxy::stamp(&pb).unwrap();
    let modified = fs::metadata(&pb).unwrap().modified().unwrap();
    let mut bytes = fs::read(&pb).unwrap();
    bytes[90] ^= 1;
    fs::write(&pb, &bytes).unwrap();
    fs::OpenOptions::new()
        .write(true)
        .open(&pb)
        .unwrap()
        .set_times(fs::FileTimes::new().set_modified(modified))
        .unwrap();
    assert_eq!(kimo_core::proxy::stamp(&pb).unwrap(), stamp);
    bad(&mut s, "sync_ltc_clips", args, "content identity mismatch");
}
