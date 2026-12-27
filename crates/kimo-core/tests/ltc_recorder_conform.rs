//! Independently authored BMC LTC boundaries and analytic nonmusical PCM.
//! Native MCP dispatch publishes a canonical, verified BWF package.
#[path = "support/ltc_wave.rs"]
mod author;
use kimo_core::commands::{dispatch, Session};
use serde_json::{json, Value};
use std::{
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};
const F: author::Format = author::Format {
    rate_num: 25,
    rate_den: 1,
    nominal: 25,
    drop: false,
};
const ORIGIN: u64 = 172_800_000;
const PPM_NUM: i64 = 10008;
const PPM_DEN: i64 = 10000;

struct Temp(PathBuf);
impl Temp {
    fn new() -> Self {
        static N: AtomicU64 = AtomicU64::new(0);
        loop {
            let p = std::env::temp_dir().join(format!(
                "kimo-ltc-recorder-{}-{}",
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
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
fn op(s: &mut Session, n: &str, a: Value) -> Value {
    dispatch(s, n, &a).unwrap_or_else(|e| panic!("{n}: {e}"))
}
fn reject(s: &mut Session, n: &str, a: Value, needle: &str) {
    let p = serde_json::to_vec(&s.project).unwrap();
    let h = (s.undo.len(), s.redo.len(), s.project.next_id);
    let e = dispatch(s, n, &a).unwrap_err();
    assert!(e.contains(needle), "{n}: {e}");
    assert_eq!(serde_json::to_vec(&s.project).unwrap(), p);
    assert_eq!((s.undo.len(), s.redo.len(), s.project.next_id), h);
}
fn asset(s: &mut Session, p: &Path) -> String {
    let a = op(s, "import_media", json!({"path":p}))["asset_id"]
        .as_str()
        .unwrap()
        .to_owned();
    op(s, "pin_original_media", json!({"asset_ids":[a]}));
    a
}
fn signal(x: f64, stretch: f64) -> f64 {
    let t = x / 48000. / stretch;
    0.32 * (std::f64::consts::TAU * 997. * t).sin()
        + 0.13 * (std::f64::consts::TAU * 16300. * t).cos()
}
fn sample_code(i: usize, stretch: f64) -> i32 {
    (signal(i as f64, stretch) * 4194304.).round() as i32 * 2
}
fn write_bwf(path: &Path, ltc: &[i16], stretch: f64, origin: u64) {
    let data = ltc.len() * 9;
    let mut b = vec![];
    b.extend(b"RIFF");
    b.extend(0u32.to_le_bytes());
    b.extend(b"WAVEfmt ");
    b.extend(40u32.to_le_bytes());
    b.extend(0xfffeu16.to_le_bytes());
    b.extend(3u16.to_le_bytes());
    b.extend(48000u32.to_le_bytes());
    b.extend(432000u32.to_le_bytes());
    b.extend(9u16.to_le_bytes());
    b.extend(24u16.to_le_bytes());
    b.extend(22u16.to_le_bytes());
    b.extend(24u16.to_le_bytes());
    b.extend(0u32.to_le_bytes());
    b.extend([
        1, 0, 0, 0, 0, 0, 0x10, 0, 0x80, 0, 0, 0xaa, 0, 0x38, 0x9b, 0x71,
    ]);
    b.extend(b"bext");
    b.extend(602u32.to_le_bytes());
    let mut bext = [0u8; 602];
    bext[338..346].copy_from_slice(&origin.to_le_bytes());
    b.extend(bext);
    // Odd optional metadata and padding are included in the actual source.
    b.extend(b"iXML");
    b.extend(5u32.to_le_bytes());
    b.extend(b"<x/> ");
    b.push(0);
    b.extend(b"data");
    b.extend((data as u32).to_le_bytes());
    for (i, w) in ltc.iter().enumerate() {
        let a = sample_code(i, stretch);
        for code in [a, i32::from(*w) * 256, -a / 2] {
            b.extend(&code.to_le_bytes()[..3]);
        }
    }
    if data % 2 != 0 {
        b.push(0);
    }
    let size = (b.len() - 8) as u32;
    b[4..8].copy_from_slice(&size.to_le_bytes());
    std::fs::write(path, b).unwrap();
}
fn read(b: &[u8], name: &[u8; 4]) -> Vec<u8> {
    let mut i = 12;
    while i < b.len() {
        let l = u32::from_le_bytes(b[i + 4..i + 8].try_into().unwrap()) as usize;
        if &b[i..i + 4] == name {
            return b[i + 8..i + 8 + l].to_vec();
        }
        i += 8 + l + (l % 2);
    }
    panic!("missing chunk {}", String::from_utf8_lossy(name));
}
fn request(a: &str) -> Value {
    json!({"asset_id":a,"ltc_channel":1,"program_channels":[2,0],"fps_num":25,"fps_den":1,"drop_frame":false})
}
fn output(r: &Value, plan: &Value, path: &Path) -> Value {
    let mut v = r.clone();
    v["expected_plan_sha256"] = plan["plan_sha256"].clone();
    v["output_dir"] = json!(path);
    v
}

#[test]
fn measured_drift_prints_shared_corrected_float_bwf_and_keeps_true_origin() {
    let dir = Temp::new();
    let source = dir.0.join("recorded.wav");
    let physical = PPM_NUM as f64 / PPM_DEN as f64;
    let native = author::generate(F, [1, 0, 0, 0], 120, 137, 1, false, PPM_NUM, PPM_DEN);
    let ltc = native
        .stereo
        .chunks_exact(2)
        .map(|a| a[1])
        .collect::<Vec<_>>();
    write_bwf(&source, &ltc, physical, ORIGIN);
    let mut s = Session::new();
    let asset = asset(&mut s, &source);
    let r = request(&asset);
    let original = std::fs::read(&source).unwrap();
    let project = serde_json::to_vec(&s.project).unwrap();
    let h = s.undo.len();
    let q = op(&mut s, "plan_ltc_recorder_conform", r.clone());
    let words = q["measured_codewords"].as_array().unwrap();
    assert!(words.len() >= 116);
    for w in words {
        let label = w["label"].as_str().unwrap();
        let expected = native
            .words
            .iter()
            .find(|a| a.label == label)
            .unwrap()
            .start_sample;
        assert_eq!(w["codeword_start_sample"], expected);
    }
    let ppm = q["sample_clock"]["measured_drift_ppm"].as_f64().unwrap();
    assert!((ppm - 800.).abs() < 8., "measured {ppm}");
    assert!(q["max_affine_residual_native_samples"].as_f64().unwrap() <= 2.);
    let obs = words.last().unwrap()["codeword_start_sample"]
        .as_i64()
        .unwrap()
        - words[0]["codeword_start_sample"].as_i64().unwrap();
    let nominal = (words.len() as i64 - 1) * 1920;
    let c = (&q["sample_clock"], obs, nominal);
    let n = c.0["numerator"].as_i64().unwrap();
    let d = c.0["denominator"].as_i64().unwrap();
    assert_eq!(n * nominal, d * obs);
    let count = ((ltc.len() as i64 * nominal + obs / 2) / obs) as usize;
    assert_eq!(q["sample_clock"]["output_frames"], count);
    assert_eq!(q["bwf_time_reference_samples"], ORIGIN);
    let destination = dir.0.join("conformed");
    let args = output(&r, &q, &destination);
    let mut stale = args.clone();
    stale["program_channels"] = json!([0, 2]);
    reject(&mut s, "export_ltc_recorder_conform", stale, "stale");
    assert!(!destination.exists());
    let mut changed = original.clone();
    let end = changed.len() - 2;
    changed[end] ^= 1;
    std::fs::write(&source, changed).unwrap();
    reject(
        &mut s,
        "export_ltc_recorder_conform",
        args.clone(),
        "identity",
    );
    assert!(!destination.exists());
    std::fs::write(&source, &original).unwrap();
    let got = op(&mut s, "export_ltc_recorder_conform", args.clone());
    assert!(destination.is_dir());
    assert_eq!(got["output"]["sample_frames"], count);
    assert_eq!(serde_json::to_vec(&s.project).unwrap(), project);
    assert_eq!(s.undo.len(), h);
    assert_eq!(std::fs::read(&source).unwrap(), original);
    let wav = std::fs::read(destination.join("conformed.wav")).unwrap();
    let fmt = read(&wav, b"fmt ");
    assert_eq!(&fmt[0..2], &3u16.to_le_bytes());
    assert_eq!(&fmt[2..4], &2u16.to_le_bytes());
    assert_eq!(&fmt[4..8], &48000u32.to_le_bytes());
    let bext = read(&wav, b"bext");
    assert_eq!(&bext[338..346], &ORIGIN.to_le_bytes());
    assert_eq!(read(&wav, b"fact"), (count as u32).to_le_bytes());
    let bytes = read(&wav, b"data");
    assert_eq!(bytes.len(), 8 * count);
    let mut error = 0f64;
    for (i, f) in bytes.chunks_exact(8).enumerate() {
        let left = f32::from_le_bytes(f[0..4].try_into().unwrap());
        let right = f32::from_le_bytes(f[4..8].try_into().unwrap());
        assert_eq!(
            left,
            -right * 0.5,
            "one shared fractional sample/channel phase at {i}"
        );
        if (100..count - 100).contains(&i) {
            let expected = signal(i as f64 * obs as f64 / nominal as f64, physical);
            error = error.max((f64::from(right) - expected).abs());
        }
    }
    assert!(
        error < 4e-5,
        "independent continuous program oracle max error {error}"
    );
    let manifest: Value =
        serde_json::from_slice(&std::fs::read(destination.join("clock-report.json")).unwrap())
            .unwrap();
    assert_eq!(
        manifest["output"]["sha256"],
        kimo_core::deps::sha256_hex(&wav)
    );
    assert_eq!(manifest["measured_codewords"], q["measured_codewords"]);
    reject(&mut s, "export_ltc_recorder_conform", args, "exists");
    assert_eq!(
        std::fs::read(destination.join("conformed.wav")).unwrap(),
        wav
    );
}

#[test]
fn unity_is_native_identity_and_gapped_or_nonaffine_recorder_clocks_refuse() {
    let d = Temp::new();
    let mut s = Session::new();
    let no = author::generate(F, [1, 0, 0, 0], 120, 137, 1, false, 1, 1);
    let x = no.stereo.chunks_exact(2).map(|a| a[1]).collect::<Vec<_>>();
    let p = d.0.join("unity.wav");
    write_bwf(&p, &x, 1., ORIGIN);
    let unity = asset(&mut s, &p);
    let r = request(&unity);
    let plan = op(&mut s, "plan_ltc_recorder_conform", r.clone());
    assert_eq!(plan["sample_clock"]["numerator"], 1);
    assert_eq!(plan["sample_clock"]["denominator"], 1);
    let out = d.0.join("unity");
    op(
        &mut s,
        "export_ltc_recorder_conform",
        output(&r, &plan, &out),
    );
    let wave = std::fs::read(out.join("conformed.wav")).unwrap();
    let audio = read(&wave, b"data");
    assert_eq!(audio.len(), x.len() * 8);
    for (i, b) in audio.chunks_exact(8).enumerate() {
        let a = sample_code(i, 1.) as f32 / 8388608.;
        assert_eq!(f32::from_le_bytes(b[0..4].try_into().unwrap()), -a * 0.5);
        assert_eq!(f32::from_le_bytes(b[4..8].try_into().unwrap()), a);
    }
    let mut gap = x.clone();
    gap[48000..72000].fill(0);
    let path = d.0.join("gap.wav");
    write_bwf(&path, &gap, 1., ORIGIN);
    let gapped = asset(&mut s, &path);
    reject(&mut s, "plan_ltc_recorder_conform", request(&gapped), "LTC");
    // Perturb an actual steadily stretched BMC waveform with opposite
    // fractional changes over its two halves. Continuous words remain but
    // neither one global slope nor a single offset can describe the take.
    let drifting = author::generate(F, [1, 0, 0, 0], 120, 137, 1, false, PPM_NUM, PPM_DEN);
    let data = drifting
        .stereo
        .chunks_exact(2)
        .map(|a| a[1])
        .collect::<Vec<_>>();
    let mut bent = vec![];
    for (i, v) in data.iter().enumerate() {
        if i > data.len() / 2 && i % 2000 == 0 {
            continue;
        }
        bent.push(*v);
        if i < data.len() / 2 && i % 2000 == 0 {
            bent.push(*v);
        }
    }
    let path = d.0.join("varying-drift.wav");
    write_bwf(&path, &bent, 1., ORIGIN);
    let nonlinear = asset(&mut s, &path);
    reject(
        &mut s,
        "plan_ltc_recorder_conform",
        request(&nonlinear),
        "residual",
    );
}
