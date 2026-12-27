//! Standalone, measured drift correction of a contiguous BWF recorder take.
//! The dedicated LTC channel is evidence, never carried into program sound.
//! This profile maps whole takes with preserved source-zero BWF TimeReference.
use super::{kit::*, verified_project_package as publish};
use crate::{
    editorial::ltc::{self, Lock, Rate},
    model::Project,
};
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, File},
    io::{BufWriter, Read, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};
#[path = "ltc_recorder_conform/clock.rs"]
mod clock;
#[path = "ltc_recorder_conform/wave.rs"]
mod wave;
use clock::{Clock, Kernel};
use wave::Bwf;
static NEXT: AtomicU64 = AtomicU64::new(0);

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    asset_id: String,
    ltc_channel: usize,
    program_channels: Vec<usize>,
    fps_num: i64,
    fps_den: i64,
    drop_frame: bool,
}
fn request(a: &Value, export: bool) -> Result<Request, String> {
    let mut v = a.clone();
    if export {
        let o = v.as_object_mut().ok_or("LTC conform needs an object")?;
        o.remove("output_dir");
        o.remove("expected_plan_sha256");
    }
    let r: Request =
        serde_json::from_value(v).map_err(|e| format!("invalid LTC conform request: {e}"))?;
    if r.asset_id.is_empty()
        || r.ltc_channel >= 8
        || !(1..=2).contains(&r.program_channels.len())
        || r.program_channels
            .iter()
            .any(|c| *c >= 8 || *c == r.ltc_channel)
        || (r.program_channels.len() == 2 && r.program_channels[0] == r.program_channels[1])
    {
        return Err("choose one dedicated LTC channel and one or two distinct explicit program channel indices, in destination order".into());
    }
    Ok(r)
}
fn read_bounded(path: &Path, expected: usize) -> Result<(Vec<u8>, String), String> {
    // Source path is already resolved through the original-pin gate. Hash
    // the actual consumed byte snapshot, not a prior stat cache.
    let mut f = File::open(path)
        .map_err(|e| e.to_string())?
        .take(expected as u64 + 1);
    let mut raw = Vec::with_capacity(expected);
    let mut hash = crate::deps::Sha256::new();
    let mut chunk = vec![0u8; 1 << 20];
    loop {
        crate::guard::check();
        let n = f.read(&mut chunk).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        if raw.len() + n > expected {
            return Err("BWF original exceeds reviewed pin byte count".into());
        }
        raw.extend_from_slice(&chunk[..n]);
        hash.update(&chunk[..n]);
    }
    if raw.len() != expected {
        return Err("BWF original byte count changed".into());
    }
    Ok((raw, hash.finish_hex()))
}
struct Prepared {
    r: Request,
    raw: Vec<u8>,
    source_sha: String,
    bwf: Bwf,
    lock: Lock,
    clock: Clock,
    plan_sha: String,
}
fn prepare(p: &Project, r: Request) -> Result<Prepared, String> {
    crate::media_pins::validate(p)?;
    let rate = Rate::new(r.fps_num, r.fps_den, r.drop_frame)?;
    let a = p
        .assets
        .get(&r.asset_id)
        .ok_or("unknown original recorder asset")?;
    let pin = p
        .editorial
        .pinned_media
        .get(&r.asset_id)
        .ok_or("LTC recorder conform requires full original pin")?;
    let n = usize::try_from(pin.bytes)
        .ok()
        .filter(|n| *n <= wave::MAX_FILE)
        .ok_or("BWF original exceeds bounded recorder take size")?;
    let bpf = r.program_channels.len() + 1;
    crate::resource_limits::reserve(n + wave::MAX_FRAMES * bpf * 4 + (32 << 20))?;
    let path = crate::media_pins::resolved_original(p, a)?;
    if !matches!(
        crate::media_pins::extension(&a.path)?.as_str(),
        "wav" | "wave"
    ) {
        return Err(
            "LTC recorder conform accepts native RIFF BWF files, not container or playlist clocks"
                .into(),
        );
    }
    let (raw, source_sha) = read_bounded(&path, n)?;
    if source_sha != pin.sha256 {
        return Err("pinned original BWF content identity mismatch".into());
    }
    let bwf = wave::parse(&raw)?;
    if a.width != 0
        || a.height != 0
        || a.fps != 0.
        || !a.duration.is_finite()
        || (a.duration - bwf.frames as f64 / 48000.).abs() > 1e-6
    {
        return Err("pinned media-pool clock/geometry disagrees with exact native BWF data".into());
    }
    if r.ltc_channel >= bwf.channels || r.program_channels.iter().any(|i| *i >= bwf.channels) {
        return Err("explicit LTC or program channel index out of range".into());
    }
    if bwf.frames as u64 * bwf.channels as u64 > crate::resource_limits::current().max_samples {
        return Err("native BWF input exceeds session sample limit".into());
    }
    let mut pcm = Vec::with_capacity(bwf.frames);
    for i in 0..bwf.frames {
        if i % 32768 == 0 {
            crate::guard::check();
        }
        pcm.push(bwf.sample(&raw, i, r.ltc_channel));
    }
    let lock = ltc::measure_contiguous_pcm(&pcm, rate)?;
    drop(pcm);
    let clock = Clock::fit(&lock, bwf.frames)?;
    if bwf
        .reference
        .checked_add(clock.output_frames as u64)
        .is_none_or(|x| x > wave::DAY)
        || clock.output_frames as u64 * r.program_channels.len() as u64
            > crate::resource_limits::current().max_samples
    {
        return Err("corrected BWF extent crosses programme day or session sample bound".into());
    }
    // Digest binds the exact immutable input, channel selection, declared
    // rational LTC clock and every observed codeword/fit, not an unrelated edit.
    let mut h = crate::deps::Sha256::new();
    h.update(b"kimo-ltc-recorder-conform-v1\0");
    let row =
        serde_json::to_vec(&(&r, &source_sha, &clock, &lock.words)).map_err(|e| e.to_string())?;
    h.update(&row);
    let plan_sha = h.finish_hex();
    crate::media_pins::verify_asset(p, &r.asset_id)?;
    Ok(Prepared {
        r,
        raw,
        source_sha,
        bwf,
        lock,
        clock,
        plan_sha,
    })
}
fn report(a: &Prepared) -> Value {
    let c = &a.clock;
    let words = a
        .lock
        .words
        .iter()
        .map(|w| {
            let mut q = serde_json::to_value(w).expect("LTC word integral serialization");
            // Decimal strings maintain exact large numerators for foreign JSON clients.
            q["corrected_start_sample_numerator"] =
                json!((w.codeword_start_sample as i128 * c.denominator as i128).to_string());
            q["corrected_end_sample_numerator"] = json!((w.codeword_end_sample_exclusive as i128
                * c.denominator as i128)
                .to_string());
            q["corrected_sample_denominator"] = json!(c.numerator);
            q
        })
        .collect::<Vec<_>>();
    json!({
        "profile":"kimo_ltc_recorder_conform_v1","plan_sha256":a.plan_sha,"asset_id":a.r.asset_id,
        "source_sha256":a.source_sha,"native_sample_rate":wave::SR,"native_bits":a.bwf.bits,"native_channels":a.bwf.channels,
        "ltc_channel":a.r.ltc_channel,"program_channels_in_output_order":a.r.program_channels,
        "ltc_rate":a.lock.rate,"measured_codewords":words,"measured_run_coverage":a.lock.coverage,
        "sample_clock":c,"max_affine_residual_native_samples":c.max_residual_numerator as f64/c.max_residual_denominator as f64,
        "bwf_time_reference_samples":a.bwf.reference,
        "origin_policy":"output sample zero retains exact original BWF TimeReference; constant physical LTC delay and camera genlock are not inferred",
        "clock_basis":"measured first/last complete LTC word starts, all starts and exclusive word ends checked against affine model; <=2 codeword edge extrapolation",
        "resampling":"unity native identity, otherwise shared rational phase zero-phase 96-tap Blackman-Harris windowed sinc, 2048 interpolated phase intervals; endpoint-held FIR support",
        "metadata_policy":"new canonical float32 BWF carries original TimeReference; original recorder-specific metadata and dedicated LTC channel are not copied",
        "duration_rounding":"nearest output sample count (ties later); exact numerator residual in sample_clock, denominator numerator of input/output mapping"
    })
}
struct Stage {
    path: PathBuf,
    published: bool,
}
impl Drop for Stage {
    fn drop(&mut self) {
        if !self.published {
            let _ = fs::remove_dir_all(&self.path);
        }
    }
}
fn target(raw: &str) -> Result<PathBuf, String> {
    if !cfg!(any(target_os = "linux", windows)) {
        return Err("atomic new LTC conform package currently supports Windows/Linux".into());
    }
    let v = Path::new(raw);
    let leaf = v
        .file_name()
        .ok_or("LTC conform output_dir needs a new named directory")?;
    let parent = v
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."))
        .canonicalize()
        .map_err(|e| format!("LTC conform output parent unavailable: {e}"))?;
    let d = parent.join(leaf);
    match fs::symlink_metadata(&d) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(d),
        Ok(_) => Err("LTC conform output directory exists; no replacement".into()),
        Err(e) => Err(e.to_string()),
    }
}
fn stage(parent: &Path) -> Result<Stage, String> {
    for _ in 0..64 {
        let path = parent.join(format!(
            ".kimo-ltc-conform-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let mut b = fs::DirBuilder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            b.mode(0o700);
        }
        match b.create(&path) {
            Ok(()) => {
                return Ok(Stage {
                    path,
                    published: false,
                })
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e.to_string()),
        }
    }
    Err("could not reserve LTC conform staging directory".into())
}
fn write_synced(
    f: &mut BufWriter<File>,
    b: &[u8],
    h: &mut crate::deps::Sha256,
) -> Result<(), String> {
    f.write_all(b).map_err(|e| e.to_string())?;
    h.update(b);
    Ok(())
}
fn export_file(a: &Prepared, draft: &Path) -> Result<Value, String> {
    let ch = a.r.program_channels.len();
    let mut pcm = Vec::with_capacity(a.bwf.frames * ch);
    for i in 0..a.bwf.frames {
        if i % 32768 == 0 {
            crate::guard::check();
        }
        for j in &a.r.program_channels {
            pcm.push(a.bwf.sample(&a.raw, i, *j));
        }
    }
    let k = Kernel::new(&a.clock)?;
    let header = wave::header(a.clock.output_frames, ch, a.bwf.reference)?;
    let file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(draft)
        .map_err(|e| e.to_string())?;
    let mut f = BufWriter::new(file);
    let mut hash = crate::deps::Sha256::new();
    write_synced(&mut f, &header, &mut hash)?;
    let mut work = Vec::with_capacity(32768 * ch * 4);
    let mut peak = 0f32;
    for idx in 0..a.clock.output_frames {
        if idx % 32768 == 0 {
            crate::guard::check();
        }
        let values = k.sample(&a.clock, &pcm, ch, idx);
        for sample in &values[..ch] {
            if !sample.is_finite() {
                return Err("nonfinite corrected audio sample; no output published".into());
            }
            peak = peak.max(sample.abs());
            work.extend(sample.to_le_bytes());
        }
        if work.len() >= 32768 * ch * 4 {
            write_synced(&mut f, &work, &mut hash)?;
            work.clear();
        }
    }
    if !work.is_empty() {
        write_synced(&mut f, &work, &mut hash)?;
    }
    f.flush().map_err(|e| e.to_string())?;
    f.get_ref().sync_all().map_err(|e| e.to_string())?;
    drop(f);
    let on_disk = crate::proxy::fingerprint(draft)?;
    let expected = header.len() + a.clock.output_frames * ch * 4;
    if on_disk.stamp.bytes != expected as u64 || on_disk.sha256 != hash.finish_hex() {
        return Err("completed float BWF byte verification failed; no output published".into());
    }
    Ok(
        json!({"file":"conformed.wav","encoding":"ieee_float32_le","channels":ch,"sample_frames":a.clock.output_frames,
        "bwf_time_reference_samples":a.bwf.reference,"bytes":expected,"sha256":on_disk.sha256,"absolute_sample_peak":peak,"clipping_applied":false}),
    )
}
fn run(s: &mut Session, a: &Value, export: bool) -> Result<Value, String> {
    let r = request(a, export)?;
    let dst = if export {
        Some(target(str_arg(a, "output_dir")?)?)
    } else {
        None
    };
    let measured = prepare(&s.project, r)?;
    if export && str_arg(a, "expected_plan_sha256")? != measured.plan_sha {
        return Err("stale LTC recorder conform plan; review the measured original again".into());
    }
    let mut evidence = report(&measured);
    if let Some(dst) = dst {
        let parent = dst.parent().ok_or("LTC output directory missing parent")?;
        let mut stage = stage(parent)?;
        evidence["output"] = export_file(&measured, &stage.path.join("conformed.wav"))?;
        let mut bytes = serde_json::to_vec_pretty(&evidence).map_err(|e| e.to_string())?;
        bytes.push(b'\n');
        let mut f = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(stage.path.join("clock-report.json"))
            .map_err(|e| e.to_string())?;
        f.write_all(&bytes).map_err(|e| e.to_string())?;
        f.sync_all().map_err(|e| e.to_string())?;
        drop(f);
        publish::sync_dir(&stage.path)?;
        crate::media_pins::verify_asset(&s.project, &measured.r.asset_id)?;
        crate::guard::check();
        publish::publish(&stage.path, &dst)?;
        stage.published = true;
        evidence["output_directory"] = json!(dst);
        evidence["directory_synced"] = json!(cfg!(unix) && publish::sync_dir(parent).is_ok());
        evidence["published"] = json!(true);
    } else {
        evidence["published"] = json!(false);
    }
    Ok(evidence)
}
pub fn commands() -> Vec<Command> {
    let fields = || {
        vec![
            (
                "asset_id",
                s("full-hash-pinned recorder BWF, 4..60 seconds native 48 kHz PCM16/24"),
            ),
            (
                "ltc_channel",
                json!({"type":"integer","minimum":0,"maximum":7}),
            ),
            (
                "program_channels",
                json!({"type":"array","minItems":1,"maxItems":2,"items":{"type":"integer","minimum":0,"maximum":7},"description":"distinct native program channel indices in desired output order; excludes LTC channel"}),
            ),
            ("fps_num", json!({"type":"integer"})),
            ("fps_den", json!({"type":"integer"})),
            ("drop_frame", json!({"type":"boolean"})),
        ]
    };
    let required = [
        "asset_id",
        "ltc_channel",
        "program_channels",
        "fps_num",
        "fps_den",
        "drop_frame",
    ];
    let mut output = fields();
    output.push(("output_dir", s("new package directory, existing parent")));
    output.push(("expected_plan_sha256", s("exact measured plan digest")));
    let mut req = required.to_vec();
    req.extend(["output_dir", "expected_plan_sha256"]);
    vec![
        Command{name:"plan_ltc_recorder_conform",description:"Measure a pinned BWF recorder's drift from its actual native LTC channel. Validates full native sample extent and bounded affine residual, previews exact rational correction and selected program channels.",mutates:false,schema:obj(fields(),&required),run:|s,a|run(s,a,false)},
        Command{name:"export_ltc_recorder_conform",description:"Print a new drift-corrected BWF from reviewed measured recorder LTC. Preserves BWF source-zero time reference, uses shared bandlimited native-to-reference sample mapping, excludes LTC, and publishes a verified float32 WAV and evidence JSON atomically.",mutates:false,schema:obj(output,&req),run:|s,a|run(s,a,true)},
    ]
}
