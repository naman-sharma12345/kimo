//! RV-6: chunked export job with status, cancel, resume and a safe incremental reuse rule.
//! A job renders picture-only chunks (`chunk_00000.mp4`, ...) next to `manifest.json` and `index.json`, then joins them with ONE continuous audio
//! stream (render::join_export). A chunk is reused only when its dependency key (export_manifest) matches the key recorded when it was rendered AND the
//! chunk file's sha256 still matches; duration and frame count are never freshness evidence. `force: true` re-renders everything and says so.
use super::export_manifest as em;
use super::kit::*;
use crate::deps;
use crate::render::verified_job as vjob;
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

struct State {
    state: &'static str, frames_done: u64, frames_total: u64, started: std::time::Instant, current_range: Option<[u64; 2]>,
    chunks_done: u64, chunks_total: u64, chunks_reused: u64, warnings: Vec<Value>, rendered_secs: Vec<f64>, to_render: u64,
    completed: Vec<[u64; 2]>, error: Option<String>, result: Option<Value>, chunks_at: String, out: String, stage: String, frames_rendered: u64,
    audio_path: Option<crate::audio::delivery_notice::LegacyPath>,
}
struct Job { st: Mutex<State>, cancel: crate::guard::Cancel }
fn jobs() -> &'static Mutex<BTreeMap<String, Arc<Job>>> { static J: std::sync::OnceLock<Mutex<BTreeMap<String, Arc<Job>>>> = std::sync::OnceLock::new(); J.get_or_init(Default::default) }
static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

/// ETA from measured chunk render times: null until `MIN_MEASURED` chunks were rendered, never false precision.
pub const MIN_MEASURED: usize = 3;
pub fn eta(measured: &[f64], remaining: u64) -> Value {
    if measured.len() < MIN_MEASURED { return Value::Null; }
    let n = measured.len() as f64; let mean = measured.iter().sum::<f64>() / n; let var = measured.iter().map(|x| (x - mean).powi(2)).sum::<f64>() / n; let cv = if mean > 0.0 { var.sqrt() / mean } else { 1.0 };
    json!({"seconds": mean * remaining as f64, "uncertainty": if cv < 0.15 { "low" } else if cv < 0.4 { "medium" } else { "high" }})
}

/// Durable write: temp file fsynced, renamed, then the directory fsynced so the rename itself survives a power cut.
fn write_atomic(path: &std::path::Path, v: &Value) -> Result<(), String> {
    use std::io::Write;
    let tmp = path.with_extension("tmp"); let bytes = serde_json::to_vec_pretty(v).map_err(|e| e.to_string())?;
    { let mut f = std::fs::File::create(&tmp).map_err(|e| e.to_string())?; f.write_all(&bytes).map_err(|e| e.to_string())?; f.sync_all().map_err(|e| e.to_string())?; }
    std::fs::rename(&tmp, path).map_err(|e| e.to_string())?; sync_dir(path.parent().unwrap_or(std::path::Path::new(".")));
    Ok(())
}
fn sync_dir(d: &std::path::Path) { if let Ok(f) = std::fs::File::open(d) { let _ = f.sync_all(); } }
/// Flush a finished file to disk. Opened for writing (never truncated): Windows refuses FlushFileBuffers on a read-only
/// handle ("Access is denied"), which used to fail every export right after its first chunk.
fn sync_file(p: &std::path::Path) -> Result<(), String> { std::fs::OpenOptions::new().write(true).open(p).and_then(|f| f.sync_all()).map_err(|e| format!("cannot fsync {}: {e}", p.display())) }

/// RV-20 job lock: `<dir>/job.lock` created O_EXCL with {pid, host, started_at, start_ticks}. A lock is live only when its host is this host, the pid
/// exists AND the pid's start time (/proc on Linux, the process creation time on Windows) equals start_ticks (so a reused pid is not mistaken for the owner). Same-host only: a lock written by another
/// host cannot be verified and is refused. The guard releases the lock on drop (normal end, error, cancel or panic); SIGKILL leaves a stale lock that
/// the next start reclaims.
#[cfg(not(windows))]
pub fn host_name() -> String { std::fs::read_to_string("/proc/sys/kernel/hostname").map(|s| s.trim().to_string()).unwrap_or_else(|_| "unknown".into()) }
#[cfg(not(windows))]
pub fn start_ticks(pid: u32) -> Option<u64> { let s = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?; let rest = s.rsplit_once(')')?.1; rest.split_whitespace().nth(19)?.parse().ok() }
// Windows has no /proc: without these the lock never saw its owner as alive, so a second export could start in the same
// directory while the first was still writing it.
#[cfg(windows)]
pub fn host_name() -> String { std::env::var("COMPUTERNAME").ok().filter(|s| !s.is_empty()).unwrap_or_else(|| "unknown".into()) }
/// The creation time of a running process (None when it is gone), so a reused pid never passes for the lock's owner.
#[cfg(windows)]
pub fn start_ticks(pid: u32) -> Option<u64> {
    #[repr(C)] #[derive(Default)] struct FileTime { lo: u32, hi: u32 }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn OpenProcess(access: u32, inherit: i32, pid: u32) -> *mut std::ffi::c_void;
        fn GetProcessTimes(h: *mut std::ffi::c_void, c: *mut FileTime, e: *mut FileTime, k: *mut FileTime, u: *mut FileTime) -> i32;
        fn GetExitCodeProcess(h: *mut std::ffi::c_void, code: *mut u32) -> i32;
        fn CloseHandle(h: *mut std::ffi::c_void) -> i32;
    }
    const QUERY_LIMITED_INFORMATION: u32 = 0x1000; const STILL_ACTIVE: u32 = 259;
    // SAFETY: plain Win32 queries on a handle this function opens and always closes; no pointer outlives the call.
    unsafe {
        let h = OpenProcess(QUERY_LIMITED_INFORMATION, 0, pid); if h.is_null() { return None; }
        let (mut c, mut e, mut k, mut u) = (FileTime::default(), FileTime::default(), FileTime::default(), FileTime::default()); let mut code = 0u32;
        let ok = GetProcessTimes(h, &mut c, &mut e, &mut k, &mut u) != 0 && GetExitCodeProcess(h, &mut code) != 0 && code == STILL_ACTIVE;
        CloseHandle(h);
        ok.then(|| (u64::from(c.hi) << 32) | u64::from(c.lo))
    }
}
struct LockGuard { path: std::path::PathBuf, pid: u32 }
impl Drop for LockGuard { fn drop(&mut self) { if read_json(&self.path).map_or(false, |v| v["pid"] == json!(self.pid)) { let _ = std::fs::remove_file(&self.path); sync_dir(self.path.parent().unwrap_or(std::path::Path::new("."))); } } }
fn lock_live(v: &Value) -> Result<bool, String> {
    let host = v["host"].as_str().unwrap_or(""); if host != host_name() { return Err(format!("job_locked: job.lock was written on host '{host}'; this host is '{}' and a lock from another host cannot be verified (same-host lock only). Remove job.lock by hand if that job is certainly dead.", host_name())); }
    let pid = v["pid"].as_u64().unwrap_or(0) as u32; Ok(pid != 0 && start_ticks(pid).map_or(false, |t| Some(t) == v["start_ticks"].as_u64()))
}
fn acquire(dir: &std::path::Path) -> Result<LockGuard, String> {
    use std::io::Write;
    let path = dir.join("job.lock"); let pid = std::process::id();
    for _ in 0..3 {
        match std::fs::OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(mut f) => {
                let body = json!({"pid": pid, "host": host_name(), "started_at": std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0), "start_ticks": start_ticks(pid)});
                f.write_all(body.to_string().as_bytes()).map_err(|e| e.to_string())?; f.sync_all().map_err(|e| e.to_string())?; sync_dir(dir); return Ok(LockGuard { path, pid }); }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                let v = read_json(&path); match v { Some(v) => { if lock_live(&v)? { return Err(format!("job_locked: another export job (pid {}) is running in {}; wait for it, cancel it, or use a different dir", v["pid"], dir.display())); } }
                    None => { std::thread::sleep(std::time::Duration::from_millis(50)); if read_json(&path).is_none() { /* unreadable: torn write by a dead owner */ } else { continue; } } }
                let _ = std::fs::remove_file(&path); }
            Err(e) => return Err(format!("cannot create job.lock in {}: {e}", dir.display())),
        }
    }
    Err(format!("job_locked: could not take job.lock in {} (another process is racing for it)", dir.display()))
}
fn read_json(path: &std::path::Path) -> Option<Value> { serde_json::from_slice(&std::fs::read(path).ok()?).ok() }
/// A durable index must never vouch for an unreadable, unstable or short encode.
fn completed_fingerprint(p: &std::path::Path, expected_frames: u64) -> Result<crate::proxy::Fingerprint, String> {
    if packet_count(p) != Some(expected_frames) {
        return Err(format!("encoder_failed: completed chunk {} has the wrong packet count (expected {expected_frames})", p.display()));
    }
    crate::proxy::fingerprint(p).map_err(|e| format!("cannot verify completed chunk {}: {e}", p.display()))
}
fn chunk_name(i: u64) -> String { format!("chunk_{i:05}.mp4") }
/// Rename, retried for about a second: on Windows a file that was just closed can stay locked for a moment (an antivirus
/// scanning it), and that must not fail a finished chunk or leave an unfinished one looking like an encode in progress.
fn rename_retrying(from: &std::path::Path, to: &std::path::Path) -> std::io::Result<()> {
    let mut n = 1; loop { match std::fs::rename(from, to) { Ok(()) => return Ok(()), Err(e) if n >= 50 => return Err(e), Err(_) => { n += 1; std::thread::sleep(std::time::Duration::from_millis(20)); } } }
}
/// An unfinished chunk `from` becomes `<stem>.mp4.partial` beside a `.partial.marker` holding `info`, plus `rename_error` when
/// the file could not be moved even after retrying (so that failure is recorded, not silent).
fn mark_unfinished(dir: &std::path::Path, from: &std::path::Path, stem: &str, mut info: Value) {
    let pf = dir.join(format!("{stem}.mp4.partial")); let _ = std::fs::remove_file(&pf);
    if let Err(e) = rename_retrying(from, &pf) { info["rename_error"] = json!(e.to_string()); }
    let _ = write_atomic(&dir.join(format!("{stem}.mp4.partial.marker")), &info);
}

fn status_json(j: &Job) -> Value {
    let s = j.st.lock().unwrap_or_else(|e| e.into_inner()); let remaining = s.to_render.saturating_sub(s.rendered_secs.len() as u64);
    let fps_r = { let secs: f64 = s.rendered_secs.iter().sum(); let fr = s.frames_rendered; if secs > 0.0 && fr > 0 { Some((fr as f64 / secs * 10.0).round() / 10.0) } else { None } };
    let mut result = json!({"state": s.state, "frames_done": s.frames_done, "frames_total": s.frames_total, "elapsed_s": s.started.elapsed().as_secs_f64(), "current_range": s.current_range,
        "chunks": {"done": s.chunks_done, "total": s.chunks_total, "reused": s.chunks_reused}, "stage": s.stage, "render_fps": fps_r, "warnings": s.warnings, "eta": if s.state == "running" { eta(&s.rendered_secs, remaining) } else { Value::Null },
        "completed_ranges": s.completed, "dir": s.chunks_at, "path": s.out, "error": s.error, "result": s.result});
    if let Some(path) = s.audio_path {
        crate::audio::delivery_notice::annotate(path, &mut result);
        // The job may outlive changes to the live editor. Carry the
        // disclosure from the immutable start snapshot into final results.
        if let Some(value) = result.get_mut("result").filter(|v| v.is_object()) {
            crate::audio::delivery_notice::annotate(path, value);
        }
    }
    result
}
fn set<F: FnOnce(&mut State)>(j: &Job, f: F) { f(&mut j.st.lock().unwrap_or_else(|e| e.into_inner())); }

fn packet_count(p: &std::path::Path) -> Option<u64> { let o = std::process::Command::new("ffprobe").args(["-v", "error", "-count_packets", "-select_streams", "v:0", "-show_entries", "stream=nb_read_packets", "-of", "csv=p=0"]).arg(p).output().ok()?; if !o.status.success() {return None} String::from_utf8_lossy(&o.stdout).trim().parse().ok() }
/// Why a chunk must be rendered, or None when the recorded one is verified: it is indexed, key and crf match, the file exists with the recorded size,
/// its sha256 matches and ffprobe counts the recorded number of frames. Duration is never evidence.
fn reuse_check(dir: &std::path::Path, idx: u64, key: &str, range:[u64;2], crf: u32, old: &Option<Value>, force: bool, fresh: bool) -> Option<&'static str> {
    if force { return Some("forced"); }
    let Some(o) = old.as_ref().and_then(|o| o["chunks"].get(idx.to_string())) else { return Some("no_previous") };
    if o["key"] != json!(key) || o["crf"] != json!(crf) { return Some("key_changed"); }
    if range[1]<=range[0] || o["range"]!=json!(range){return Some("range_changed");}
    if o["frames"].as_u64()!=range[1].checked_sub(range[0]){return Some("frame_count_mismatch");}
    let f = dir.join(chunk_name(idx)); let Ok(md) = std::fs::metadata(&f) else { return Some("file_missing") }; if !md.is_file() { return Some("file_missing"); }
    if Some(md.len()) != o["bytes"].as_u64() { return Some("size_mismatch"); }
    let actual=if fresh { vjob::fresh_chunk(&f).ok().map(|x|x.sha256) } else { crate::proxy::fingerprint(&f).ok().filter(|x|x.stamp.bytes==md.len()).map(|x|x.sha256) };
    if actual.is_none() || actual.as_deref() != o["sha256"].as_str() { return Some("file_hash_mismatch"); }
    let actual_count=if fresh { vjob::fresh_packet_count(&f).ok() } else { packet_count(&f) };
    if actual_count != o["frames"].as_u64() { return Some("frame_count_mismatch"); }
    None
}
/// A canonical fallback must not silently reuse a chunk produced by an
/// older speculative/legacy hybrid route, even if its dependency and file
/// hashes still match. Unlabelled old indexes are re-rendered once; future
/// canonical records retain normal incremental reuse.
fn canonical_producer_check(base: Option<&'static str>, entry: Option<&Value>, canonical_only: bool) -> Option<&'static str> {
    base.or_else(|| (canonical_only && entry.and_then(|o|o["producer"].as_str())!=Some(vjob::PRODUCER)).then_some("unverified_prior_route"))
}
/// An engine-produced canonical chunk receives its actual uncached digest,
/// not the cached SHA of some earlier same-stat file at that path.
fn chunk_entry(file:&std::path::Path,idx:u64,c:&Value,range:[u64;2],crf:u32,fresh:bool,producer:&str)->Result<Value,String>{
    let (sha,bytes)=if fresh {let f=vjob::fresh_chunk(file)?;(Some(f.sha256),f.stamp.bytes)}else{let f=completed_fingerprint(file,range[1]-range[0])?;(Some(f.sha256),f.stamp.bytes)};
    Ok(json!({"file":chunk_name(idx),"frames":range[1]-range[0],"key":c["key"],"range":range,"crf":crf,"sha256":sha,"bytes":bytes,"producer":producer}))
}
/// Crash recovery: anything on disk that the index does not vouch for is untrusted. A `*.partial.mp4` (an encode that never finished) and a finished-looking
/// chunk with no index entry (written, then killed before the index was) are renamed `<chunk>.mp4.partial` with a marker {reason:"crash_or_unverified"}.
fn quarantine(dir: &std::path::Path, old: &Option<Value>) -> Vec<Value> {
    let mut out = vec![]; let Ok(rd) = std::fs::read_dir(dir) else { return out };
    let mut names: Vec<String> = rd.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect(); names.sort();
    for n in names {
        let stem = if let Some(s) = n.strip_suffix(".partial.mp4") { Some(s.to_string()) } else if let Some(s) = n.strip_suffix(".mp4").filter(|s| s.starts_with("chunk_")) {
            let i = s.trim_start_matches("chunk_").parse::<u64>().ok(); if i.map_or(false, |i| old.as_ref().map_or(false, |o| o["chunks"].get(i.to_string()).is_some())) { None } else { Some(s.to_string()) } } else { None };
        let Some(stem) = stem else { continue };
        mark_unfinished(dir, &dir.join(&n), &stem, json!({"file": n, "reason": "crash_or_unverified"}));
        out.push(json!({"file": n, "reason": "crash_or_unverified"}));
    }
    out
}


/// A probe is evidence only when the process completed successfully and did not
/// report errors. ffprobe can print partial stdout before discovering an error.
fn ffprobe(args: &[&str], p: &std::path::Path) -> Result<(String, String), String> {
    let o = std::process::Command::new("ffprobe").args(["-v", "error"]).args(args)
        .arg(p).output().map_err(|e| format!("ffprobe: {e}"))?;
    let err = String::from_utf8_lossy(&o.stderr).trim().to_string();
    if !o.status.success() || !err.is_empty() {
        return Err(format!("ffprobe {}: {}: {}", p.display(), o.status, err.lines().next().unwrap_or("no diagnostic")));
    }
    Ok((String::from_utf8_lossy(&o.stdout).into_owned(), err))
}

/// Concat scripts resolve relative media paths *against the script*, not the
/// project or process directory. Put local absolute paths in private scripts.
fn list_path(path: &str) -> Result<String, String> {
    let p = std::path::absolute(path).map_err(|e| format!("resolve concat input {path}: {e}"))?;
    let absolute = p.to_str().ok_or("concat input is not UTF-8")?;
    if absolute.contains(['\r', '\n']) { return Err("concat input contains a line break".into()); }
    Ok(absolute.to_owned())
}

/// Parse the first row of `ffprobe -show_entries frame=key_frame,pict_type -of csv=p=0` by column: (key_frame, pict_type), in the order requested.
/// ffprobe 5.x appends one empty trailing field for the frame's (empty) side-data section, so `1,I,` and `1,I` are the two documented forms;
/// that single empty trailing field is the only extra accepted. Anything else (a missing column, a non-empty or second extra field, a key_frame that is
/// not 0/1, an empty pict_type) is refused, so the caller still verifies both the key-frame flag and the picture type.
pub fn parse_first_frame(row: &str) -> Result<(bool, String), String> {
    let cols: Vec<&str> = row.split(',').collect();
    let (kf, pt) = match cols.as_slice() { [kf, pt] | [kf, pt, ""] => (*kf, *pt), _ => return Err(format!("unexpected ffprobe frame row '{row}': expected 'key_frame,pict_type' with at most one empty trailing field")) };
    let key = match kf { "1" => true, "0" => false, _ => return Err(format!("unexpected ffprobe key_frame '{kf}' in frame row '{row}'")) };
    if pt.is_empty() { return Err(format!("ffprobe frame row '{row}' has no pict_type")); }
    Ok((key, pt.to_string()))
}
/// Join contract: every chunk must start on a key frame (I) and share codec parameters; a chunk that does not cannot be stream-copied at a seam.
pub fn chunk_contract(parts: &[String]) -> Result<(), String> {
    let mut first: Option<String> = None;
    for (i, f) in parts.iter().enumerate() {
        let pth = std::path::Path::new(f);
        let (fr, _) = ffprobe(&["-select_streams", "v:0", "-read_intervals", "%+#1", "-show_entries", "frame=key_frame,pict_type", "-of", "csv=p=0"], pth)?;
        let l = fr.lines().next().unwrap_or("").trim().to_string();
        match parse_first_frame(&l) { Ok((true, pt)) if pt == "I" => {}, Ok(_) => return Err(format!("join_contract: chunk {i} ({f}) does not start with a key frame (first frame is '{l}'); it cannot be stream-copied into the join")), Err(e) => return Err(format!("join_contract: chunk {i} ({f}): {e}")) }
        let (par, _) = ffprobe(&["-show_data_hash", "sha256", "-select_streams", "v:0", "-show_entries", "stream=codec_name,profile,width,height,pix_fmt,r_frame_rate,extradata_hash", "-of", "csv=p=0"], pth)?; let par = par.trim().to_string();
        match &first { None => first = Some(par), Some(f0) if *f0 != par => return Err(format!("join_contract: chunk {i} has codec parameters '{par}' but chunk 0 has '{f0}'")), _ => {} }
    }
    Ok(())
}
/// Final verification of a joined file: decoded frame count, video and audio duration, monotonic timestamps. `verified` is true only when all hold.
pub fn verify_output(path: &std::path::Path, frames_total: u64, fps: f64, audio_secs: Option<f64>) -> Value { verify_output_opts(path, frames_total, fps, audio_secs, true) }
/// `decode: false` counts packets instead of decoding every frame: for ffmpeg's own one-pass exports (export_fast), whose
/// video is either copied untouched from sources kimo already read or freshly encoded by x264, a full decode is a second
/// export's worth of work (16 s of an otherwise 0.3 s join) for no extra assurance. Timestamps and durations are still checked.
pub fn verify_output_opts(path: &std::path::Path, frames_total: u64, fps: f64, audio_secs: Option<f64>, decode: bool) -> Value {
    let mut problems: Vec<String> = vec![];
    let count_key = if decode { "nb_read_frames" } else { "nb_read_packets" };
    let fields = format!("stream=duration,{count_key}");
    let probe = ffprobe(&[if decode { "-count_frames" } else { "-count_packets" }, "-select_streams", "v:0",
        "-show_entries", &fields, "-of", "json"], path);
    let info = match probe.and_then(|(s,_)| serde_json::from_str::<Value>(&s).map_err(|e| e.to_string())) {
        Ok(info) => info, Err(e) => { problems.push(format!("video probe: {e}")); Value::Null }
    };
    let stream = &info["streams"][0];
    let vdur = stream["duration"].as_str().and_then(|s| s.parse::<f64>().ok())
        .filter(|d| d.is_finite() && *d >= 0.0);
    let decoded = stream[count_key].as_str().and_then(|s| s.parse::<u64>().ok()).unwrap_or(0);
    if frames_total == 0 || decoded != frames_total { problems.push(format!("decoded {decoded} frames, expected {frames_total}")); }
    let want = frames_total as f64 / fps;
    match vdur {
        Some(d) if fps.is_finite() && fps > 0.0 => {
            let one = 1.0 / fps;
            if (d - want).abs() > one + 1e-9 { problems.push(format!("video duration {d:.4}s, expected {want:.4}s within one frame ({one:.4}s)")); }
        }
        _ => problems.push("missing/invalid video duration or frame rate".into()),
    }
    // PTS may reorder in decode order (B frames). In presentation order they
    // must be distinct; DTS must increase in packet order. Compare integer
    // stream ticks, not rounded decimal seconds. An empty/partial probe is not proof.
    let stamps = ffprobe(&["-select_streams","v:0","-show_entries","packet=pts,dts","-of","csv=p=0"], path)
        .and_then(|(rows,_)| check_packet_times(&rows, frames_total));
    let mono = stamps.is_ok();
    if let Err(e) = stamps { problems.push(format!("timestamps: {e}")); }
    let mut adur = None;
    if let Some(a) = audio_secs {
        let o = ffprobe(&["-select_streams","a:0","-show_entries","stream=duration","-of","csv=p=0"], path);
        match o {
            Ok((o,_)) => match o.trim().parse::<f64>().ok().filter(|d| d.is_finite() && *d >= 0.0) {
                Some(d) => {
                    adur = Some(d); let tol = 1024.0 / crate::audio::SR as f64;
                    if !a.is_finite() || (d - a).abs() > tol { problems.push(format!("audio duration {d:.4}s, expected {a:.4}s within one AAC frame ({tol:.4}s)")); }
                }
                None => problems.push("expected an audio stream and found none with a valid duration".into()),
            },
            Err(e) => problems.push(format!("audio probe: {e}")),
        }
    }
    json!({"verified": problems.is_empty(), "decoded_frames": decoded, "counted_by": if decode { "decoded_frames" } else { "video_packets" },
        "frames_total": frames_total, "video_duration": vdur, "audio_duration": adur, "pts_monotonic": mono, "problems": problems})
}

fn check_packet_times(rows: &str, expected: u64) -> Result<(), String> {
    let mut pts = std::collections::HashSet::new();
    let mut previous_dts = None;
    for row in rows.lines().filter(|l| !l.trim().is_empty()) {
        let mut c = row.split(',');
        let mut tick = || c.next().and_then(|x| x.parse::<i64>().ok()).ok_or("missing or invalid packet timestamp");
        let (p, d) = (tick()?, tick()?);
        if previous_dts.is_some_and(|last| d <= last) || !pts.insert(p) {
            return Err("timestamps are not strictly monotonic".into());
        }
        previous_dts = Some(d);
    }
    if expected == 0 || pts.len() as u64 != expected {
        return Err(format!("got timestamps for {} packets, expected {expected}", pts.len()));
    }
    Ok(())
}

/// RV-20 join: contract check, then concat demuxer -c copy (audio rendered ONCE and muxed in the same ffmpeg step) into `<out>.joining.tmp`, fsync,
/// verify, atomic rename. A failure leaves nothing at `out` (an earlier good output is not touched) and removes the temp file.
pub fn join_verified(p: &crate::model::Project, parts: &[String], out: &str) -> Result<Value, String> {
    // The public join supports arbitrary caller-provided picture spans.
    join_verified_expected(p,parts,out,None)
}
fn join_verified_expected(p: &crate::model::Project, parts: &[String], out: &str, expected: Option<u64>) -> Result<Value, String> {
    crate::media_pins::verify_used(p)?;
    let result = crate::render::staged_output::publish_completed(out, |draft| join_verified_at(p, parts, draft, expected))?;
    sync_dir(std::path::Path::new(out).parent().filter(|d| !d.as_os_str().is_empty()).unwrap_or(std::path::Path::new(".")));
    Ok(result)
}
fn join_canonical(p:&crate::model::Project,parts:&[String],index:&Value,bound:Option<&vjob::JobSources>,out:&str)->Result<Value,String>{
    if let Some(b)=bound{b.verify_current()?;}
    let receipts=vjob::JobParts::capture(parts,index,bound.is_some())?;
    let fps=if p.fps>0.0{p.fps}else{30.0};
    let expected=(em::project_end(p)*fps).ceil()as u64;
    if receipts.expected_frames!=expected{return Err("join_unverified: indexed record extent differs from authored project extent".into());}
    let actual=receipts.paths()?;
    crate::media_pins::verify_used(p)?;
    let result=crate::render::staged_output::publish_completed(out,|draft|{
        let joined=join_verified_at(p,&actual,draft,Some(expected))?;
        if joined["verify"]["decoded_frames"].as_u64()!=Some(receipts.expected_frames){return Err("join_unverified: final decoded frame count differs from exact indexed record extent".into());}
        receipts.verify_current()?;
        crate::render::original_vfr::verify_used(p)?;
        if let Some(b)=bound{b.verify_current()?;}
        crate::ext::flat_exr_aux::verify_crypto_project(p)?;
        Ok(joined)
    })?;
    sync_dir(std::path::Path::new(out).parent().filter(|d|!d.as_os_str().is_empty()).unwrap_or(std::path::Path::new(".")));
    Ok(result)
}
fn join_verified_at(p: &crate::model::Project, parts: &[String], out: &str, expected: Option<u64>) -> Result<Value, String> {
    if parts.is_empty() { return Err("parts must list at least one picture-only export".into()); }
    chunk_contract(parts)?;
    let fps = if p.fps > 0.0 { p.fps } else { 30.0 }; let mut frames = 0u64; for f in parts { frames += ffprobe(&["-count_packets", "-select_streams", "v:0", "-show_entries", "stream=nb_read_packets", "-of", "csv=p=0"], std::path::Path::new(f))?.0.trim().parse::<u64>().map_err(|_| format!("cannot count frames of {f}"))?; }
    if let Some(wanted) = expected { if frames != wanted {
        return Err(format!("join_contract: picture chunks contain {frames} frames, export job requires {wanted}"));
    } }
    let outp = std::path::Path::new(out); let tmp = std::path::PathBuf::from(format!("{out}.joining.tmp")); let wav = std::path::PathBuf::from(format!("{out}.joining.wav")); let list = std::path::PathBuf::from(format!("{out}.joining.txt"));
    let cleanup = |tmp: &std::path::Path| { let _ = std::fs::remove_file(tmp); let _ = std::fs::remove_file(&wav); let _ = std::fs::remove_file(&list); };
    cleanup(&tmp);
    let secs = frames as f64 / fps;
    let n = usize::try_from(frames).map_err(|_| "joined frame count overflows")?;
    let span = crate::render::sample_clock::frame_span(0, n, fps);
    let pcm = crate::audio::mix_for_mux(p, span)?;
    let audible = pcm.is_some();
    let mut script = String::new();
    for f in parts {
        let absolute = list_path(f)?;
        script.push_str(&format!("file '{}'\n", absolute.replace('\'', "'\\''")));
    }
    std::fs::write(&list, script).map_err(|e| e.to_string())?;
    if let Some(pcm) = pcm { crate::audio::write_wav(wav.to_str().ok_or("invalid path")?, &pcm)?; }
    let fmt = match outp.extension().and_then(|e| e.to_str()).unwrap_or("mp4") { "mov" => "mov", "mkv" => "matroska", _ => "mp4" };
    let mut cmd = std::process::Command::new("ffmpeg"); cmd.args(["-v", "error", "-y", "-f", "concat", "-safe", "0", "-i"]).arg(&list); if audible { cmd.arg("-i").arg(&wav).args(["-map", "0:v:0", "-map", "1:a:0", "-c:a", "aac", "-b:a", "192k"]); } else { cmd.arg("-an"); }
    cmd.args(["-c:v", "copy", "-f", fmt]).arg(&tmp);
    let o = cmd.output().map_err(|e| format!("ffmpeg: {e}"))?; if !o.status.success() { cleanup(&tmp); return Err(format!("join failed: {}", String::from_utf8_lossy(&o.stderr).trim())); }
    if let Err(e) = sync_file(&tmp) { cleanup(&tmp); return Err(e); }
    let v = verify_output(&tmp, frames, fps, if audible { Some(secs) } else { None });
    if v["verified"] != json!(true) { cleanup(&tmp); return Err(format!("join_unverified: the joined file failed verification and was discarded: {}", v["problems"])); }
    if let Err(e)=crate::audio::native_pcm::verify_current(p){cleanup(&tmp);return Err(e);}
    if let Err(e)=crate::ext::flat_exr_aux::verify_crypto_project(p){cleanup(&tmp);return Err(e);}
    std::fs::rename(&tmp, outp).map_err(|e| { cleanup(&tmp); format!("cannot move the verified join into place: {e}") })?; sync_dir(outp.parent().filter(|d| !d.as_os_str().is_empty()).unwrap_or(std::path::Path::new("."))); cleanup(&tmp);
    Ok(json!({"duration": secs, "verified": true, "verify": v}))
}

/// Classify a failure so the caller can act: `disk_full` (free space, then resume) or `encoder_failed` (the ffmpeg/x264 stderr tail is kept).
pub fn classify(e: &str) -> String {
    if e.starts_with("disk_full:") || e.starts_with("encoder_failed:") { return e.to_string(); }
    let l = e.to_lowercase();
    if l.contains("no space left") || l.contains("disk full") || l.contains("disk quota") || l.contains("storage full") || l.contains("enospc") { return format!("disk_full: the disk has no space left; free space and resume_job (finished chunks are kept). Detail: {}", tail(e)); }
    if l.contains("ffmpeg") || l.contains("encoder") || l.contains("libx264") || l.contains("conversion failed") || l.contains("broken pipe") || l.contains("encode") { return format!("encoder_failed: {}", tail(e)); }
    e.to_string()
}
fn tail(e: &str) -> String { let t: Vec<&str> = e.lines().rev().take(6).collect(); let mut v: Vec<&str> = t; v.reverse(); let j = v.join(" | "); if j.len() > 600 { { let mut i = j.len() - 600; while !j.is_char_boundary(i) { i += 1; } j[i..].to_string() } } else { j } }

/// The render loop owns the lifetime of its concurrent chunk writer. An
/// ordinary error or unwind must stop that writer and reap its process BEFORE
/// quarantine/index cleanup or release of the directory lock. This private
/// abort flag is separate from Job::cancel: an ordinary render error remains
/// a failure, not a user cancellation.
struct HybridTask {
    abort: crate::guard::Cancel,
    handle: Option<std::thread::JoinHandle<()>>,
}
impl HybridTask {
    fn start(run: impl FnOnce(crate::guard::Cancel) + Send + 'static) -> Self {
        let abort = crate::guard::new_token();
        let worker_abort = abort.clone();
        let handle = crate::guard::spawn_with_token(move || run(worker_abort));
        Self { abort, handle: Some(handle) }
    }
    fn finish(mut self) {
        if let Some(handle) = self.handle.take() { let _ = handle.join(); }
    }
}
impl Drop for HybridTask {
    fn drop(&mut self) {
        if let Some(handle) = self.handle.take() {
            self.abort.store(true, std::sync::atomic::Ordering::Relaxed);
            let _ = handle.join();
        }
    }
}

/// Child processes are not killed by dropping std::process::Child. Reap the
/// encoder and its stderr reader even on cancellation, I/O error or panic.
struct HybridChild {
    child: std::process::Child,
    stderr: Option<std::thread::JoinHandle<String>>,
}
impl HybridChild {
    fn new(mut child: std::process::Child) -> Self {
        let stderr = child.stderr.take();
        let mut owned = Self { child, stderr: None };
        owned.stderr = Some(crate::guard::spawn_with_token(move || {
            // Drain continuously without retaining arbitrarily large
            // decoder diagnostics. Keep the useful end of the error stream.
            let mut tail = Vec::with_capacity(32 * 1024); let mut buf = [0u8; 4096];
            if let Some(mut pipe) = stderr {
                use std::io::Read;
                loop { match pipe.read(&mut buf) {
                    Ok(0) => break,
                    Ok(n) => {
                        let excess = (tail.len()+n).saturating_sub(32 * 1024);
                        tail.drain(..excess);
                        tail.extend_from_slice(&buf[..n]);
                    }
                    Err(e) if e.kind()==std::io::ErrorKind::Interrupted => continue,
                    Err(_) => break,
                }}
            }
            String::from_utf8_lossy(&tail).into_owned()
        }));
        owned
    }
    fn errors(&mut self) -> String {
        self.stderr.take().map(|h| h.join().unwrap_or_default()).unwrap_or_default()
    }
}
impl Drop for HybridChild {
    fn drop(&mut self) {
        // try_wait() on an already reaped Child returns its cached status.
        // Never leave an encoder writing its partial path after worker exit.
        if !matches!(self.child.try_wait(), Ok(Some(_))) {
            let _ = self.child.kill();
        }
        let _ = self.child.wait();
        let _ = self.errors();
    }
}

/// Hybrid export worker (export_hybrid): encodes each run of clean chunks with one ffmpeg, in order, and reports every
/// chunk of the run as made (its `chunk_N.partial.mp4` exists) or failed. Runs beside the renderer, which takes the dirty chunks.
fn hybrid_worker(j: Arc<Job>, p: crate::model::Project, m: super::export_hybrid::PicMap, runs: Vec<super::export_hybrid::Run>, dir: std::path::PathBuf, cf: u64, crf: u32, tx: std::sync::mpsc::Sender<(u64, Result<(), String>)>, abort: crate::guard::Cancel) {
    let stop = || abort.load(std::sync::atomic::Ordering::Relaxed) || j.cancel.load(std::sync::atomic::Ordering::Relaxed);
    let enc = crate::render::chunk_encoder_args(&p, crf);
    for run in runs {
        if stop() { return; }
        let res = (|| -> Result<(), String> {
            let (enc, vf) = enc.as_ref().map_err(|e| e.clone())?;
            let argv = super::export_hybrid::run_argv(&m, run.f0, run.f1, cf, run.first, p.fps, enc, vf, &dir).ok_or("the run is not clean")?;
            let mut c = std::process::Command::new("ffmpeg"); c.args(&argv).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::piped());
            #[cfg(windows)]
            { use std::os::windows::process::CommandExt; c.creation_flags(0x0800_0000); }
            let mut encoder = HybridChild::new(c.spawn().map_err(|e| format!("cannot start ffmpeg: {e}"))?);
            let st = loop {
                if stop() { return Err("hybrid worker stopped".into()); }
                match encoder.child.try_wait() { Ok(Some(st)) => break st, Ok(None) => std::thread::sleep(std::time::Duration::from_millis(100)), Err(e) => return Err(e.to_string()) }
            };
            let err = encoder.errors();
            if !st.success() { return Err(format!("ffmpeg: {}", err.lines().rev().take(3).collect::<Vec<_>>().join(" | "))); }
            for i in run.first..=run.last { if !dir.join(format!("chunk_{i:05}.partial.mp4")).exists() { return Err(format!("ffmpeg did not write chunk {i}")); } }
            Ok(())
        })();
        if stop() { return; }
        for i in run.first..=run.last { if tx.send((i, res.clone())).is_err() { return; } }
    }
}

fn run(j: Arc<Job>, p: crate::model::Project, dir: std::path::PathBuf, out: String, cf: u64, crf: u32, force: bool, hybrid: bool, mut bound:Option<vjob::JobSources>, lock: LockGuard) {
    let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| -> Result<Value, String> {
        let fps = if p.fps > 0.0 { p.fps } else { 30.0 }; let total = (em::project_end(&p) * fps).ceil() as u64; if total == 0 { return Err("nothing to export: the timeline is empty".into()); }
        std::fs::create_dir_all(&dir).map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
        let checked=bound.as_ref().map(|b|em::build_bound(&b.project,0,total,cf,false,b.files.clone()));
        let m = match checked {Some(Ok(m))=>m, _=>{bound=None;em::build(&p,0,total,cf,false)}};
        let render_p=bound.as_ref().map(|b|&b.project).unwrap_or(&p);
        let certified=bound.is_some();
        write_atomic(&dir.join("manifest.json"), &m)?;
        let mut old = read_json(&dir.join("index.json")); let quarantined = quarantine(&dir, &old); let chunks = m["chunks"].as_array().cloned().unwrap_or_default();
        let plan: Vec<Option<&'static str>> = chunks.iter().map(|c| {
            let idx=c["index"].as_u64().unwrap_or(0);
            let entry=old.as_ref().and_then(|o|o["chunks"].get(idx.to_string()));
            if !hybrid&&!certified&&entry.is_some()&&!force{return Some("unverified_dependency_scope");}
            let range=[c["range"][0].as_u64().unwrap_or(0),c["range"][1].as_u64().unwrap_or(0)];
            let base=reuse_check(&dir,idx,c["key"].as_str().unwrap_or(""),range,crf,&old,force,!hybrid);
            canonical_producer_check(base,entry,!hybrid)
        }).collect();
        set(&j, |s| { s.state = "running"; s.frames_total = total; s.chunks_total = chunks.len() as u64; s.to_render = plan.iter().filter(|x| x.is_some()).count() as u64; });
        let mut index = json!({"project_hash": m["project_hash"], "chunk_frames": cf, "chunks": {}}); let (mut reused, mut rendered): (Vec<u64>, Vec<Value>) = (vec![], vec![]);
        // hybrid: clean chunks are encoded by ffmpeg (one process per run of them) on a worker beside the renderer
        let pmap = if hybrid { super::export_hybrid::picture_map(&p) } else { Err("off (hybrid: false)".to_string()) };
        let todo: Vec<(u64, [u64; 2], bool)> = chunks.iter().zip(plan.iter()).map(|(c, w)| (c["index"].as_u64().unwrap_or(0), [c["range"][0].as_u64().unwrap_or(0), c["range"][1].as_u64().unwrap_or(0)], w.is_some())).collect();
        let hruns = match &pmap { Ok(pm) => super::export_hybrid::runs(pm, &todo), Err(_) => vec![] };
        let clean_set: std::collections::BTreeSet<u64> = hruns.iter().flat_map(|r| r.first..=r.last).collect();
        let (htx, hrx) = std::sync::mpsc::channel::<(u64, Result<(), String>)>();
        let hworker = match (&pmap, hruns.is_empty()) { (Ok(pm), false) => { let (j3, p3, m3, d3) = (j.clone(), p.clone(), pm.clone(), dir.clone()); Some(HybridTask::start(move |abort| hybrid_worker(j3, p3, m3, hruns, d3, cf, crf, htx, abort))) } _ => { drop(htx); None } };
        let mut hgot: BTreeMap<u64, Result<(), String>> = BTreeMap::new(); let mut by_ffmpeg: Vec<u64> = vec![];
        for (c, why) in chunks.iter().zip(plan.iter()) {
            let idx = c["index"].as_u64().unwrap_or(0); let range = [c["range"][0].as_u64().unwrap_or(0), c["range"][1].as_u64().unwrap_or(0)]; let file = dir.join(chunk_name(idx));
            if j.cancel.load(std::sync::atomic::Ordering::Relaxed) { return Err("cancelled".into()); }
            let clean = why.is_some() && clean_set.contains(&idx);
            set(&j, |s| { s.current_range = Some(range); s.stage = format!("{} chunk {} of {} (frames {}-{}, {:.1}-{:.1} s)", if clean { "encoding (ffmpeg, no render needed)" } else { "rendering" }, idx + 1, s.chunks_total, range[0], range[1], range[0] as f64 / fps, range[1] as f64 / fps); });
            let entry = match why {
                None => { reused.push(idx); old.as_ref().and_then(|o| o["chunks"].get(idx.to_string()).cloned()).unwrap_or(Value::Null) }
                Some(why) => {
                    let t0 = std::time::Instant::now(); let part = dir.join(format!("chunk_{idx:05}.partial.mp4")); let _ = std::fs::remove_file(&file);
                    let made = clean && loop {
                        if let Some(r) = hgot.remove(&idx) { break match r { Ok(()) => true, Err(e) => { if e == "cancelled" { return Err(e); } set(&j, |s| s.warnings.push(json!(format!("chunk {}: the ffmpeg encode failed, rendered instead: {e}", idx + 1)))); false } }; }
                        if j.cancel.load(std::sync::atomic::Ordering::Relaxed) { return Err("cancelled".into()); }
                        match hrx.recv_timeout(std::time::Duration::from_millis(200)) { Ok((i, r)) => { hgot.insert(i, r); } Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {} Err(_) => break false }
                    };
                    let r = if made { by_ffmpeg.push(idx); Ok(0.0) } else { crate::render::render_job_chunk(render_p, &part, crf, range[0], range[1]) };
                    // Commit section: once the encode returned, the chunk is made final (rename) and recorded in index.json without a
                    // cancellation point in between (hashing the chunk calls guard::check). A cancel landing here would otherwise leave a
                    // finished chunk_N.mp4 that the index does not vouch for, which the next run quarantines and re-renders. The job's own
                    // token is restored when this block ends, and the loop checks it before the next chunk.
                    let _commit = crate::guard::install_token(&crate::guard::new_token());
                    match r { Ok(_) => { sync_file(&part)?; rename_retrying(&part, &file).map_err(|e| e.to_string())?; sync_dir(&dir); }
                        Err(e) => { let e = format!("chunk {} ({:.1}-{:.1} s): {e}", idx + 1, range[0] as f64 / fps, range[1] as f64 / fps); mark_unfinished(&dir, &part, &format!("chunk_{idx:05}"), json!({"range": range, "key": c["key"], "error": e})); return Err(e); } }
                    rendered.push(json!({"index": idx, "reason": why, "via": if made { "ffmpeg" } else { "render" }})); set(&j, |s| { s.rendered_secs.push(t0.elapsed().as_secs_f64()); s.frames_rendered += range[1] - range[0]; });
                    chunk_entry(&file,idx,c,range,crf,!hybrid,if made{"legacy_hybrid"}else if hybrid{"legacy_render"}else if certified{vjob::PRODUCER}else{"canonical_unbound"})? }
            };
            index["chunks"][idx.to_string()] = entry; write_atomic(&dir.join("index.json"), &index)?;
            set(&j, |s| { s.chunks_done += 1; s.frames_done += range[1] - range[0]; if why.is_none() { s.chunks_reused += 1; } s.completed.push(range); });
        }
        let parts: Vec<String> = (0..chunks.len() as u64).map(|i| dir.join(chunk_name(i)).to_string_lossy().into_owned()).collect();
        set(&j, |s| s.stage = "joining chunks and mixing audio".into());
        if let Some(h) = hworker { h.finish(); }
        let joined = match if hybrid{join_verified_expected(render_p,&parts,&out,Some(total))}else{join_canonical(render_p,&parts,&index,bound.as_ref(),&out)} {
            Err(e) if e.contains("join_contract") && !by_ffmpeg.is_empty() => {
                // the ffmpeg-made chunks do not match the rendered ones closely enough to stream-copy together: render them too
                set(&j, |s| { s.warnings.push(json!(format!("the join refused the ffmpeg-encoded chunks ({e}); rendering them instead"))); s.stage = "rendering the clean chunks after all".into(); });
                for &idx in &by_ffmpeg {
                    if j.cancel.load(std::sync::atomic::Ordering::Relaxed) { return Err("cancelled".into()); }
                    let c = &chunks[idx as usize]; let range = [c["range"][0].as_u64().unwrap_or(0), c["range"][1].as_u64().unwrap_or(0)]; let file = dir.join(chunk_name(idx)); let part = dir.join(format!("chunk_{idx:05}.partial.mp4"));
                    crate::render::render_job_chunk(render_p, &part, crf, range[0], range[1]).map_err(|e| format!("chunk {}: {e}", idx + 1))?;
                    let _commit = crate::guard::install_token(&crate::guard::new_token());
                    sync_file(&part)?; rename_retrying(&part, &file).map_err(|e| e.to_string())?; sync_dir(&dir);
                    index["chunks"][idx.to_string()] = chunk_entry(&file,idx,c,range,crf,false,"legacy_render")?;
                    write_atomic(&dir.join("index.json"), &index)?;
                    if let Some(r) = rendered.iter_mut().find(|r| r["index"] == json!(idx)) { r["via"] = json!("render"); }
                }
                by_ffmpeg.clear();
                join_verified_expected(render_p, &parts, &out, Some(total))?
            }
            r => r?,
        };
        let dur = joined["duration"].clone();
        let mut reasons = serde_json::Map::new(); let mut re = 0u64; for r in &rendered { let (i, why) = (r["index"].as_u64().unwrap_or(0), r["reason"].as_str().unwrap_or("")); if matches!(why, "no_previous" | "forced") || old.as_ref().map_or(true, |o| o["chunks"].get(i.to_string()).is_none()) { continue; } re += 1; let n = reasons.get(why).and_then(|v| v.as_u64()).unwrap_or(0); reasons.insert(why.to_string(), json!(n + 1)); }
        Ok(json!({"path": out, "duration": dur, "verified": joined["verified"], "verify": joined["verify"], "reverified": {"ok": reused.len(), "re_rendered": re, "reasons": reasons}, "quarantined": quarantined, "reused": reused, "rendered": rendered, "project_hash": m["project_hash"], "forced": force, "reuse_profile": if certified{"bound_originals"}else if hybrid{"legacy_explicit"}else{"fresh_unbound_dependencies"}, "hybrid": super::export_hybrid::summary(&pmap, by_ffmpeg.len(), chunks.len())}))
    }));
    let cancelled = j.cancel.load(std::sync::atomic::Ordering::Relaxed);
    if !matches!(res, Ok(Ok(_))) { if let Ok(rd) = std::fs::read_dir(&dir) { for e in rd.flatten() { let n = e.file_name().to_string_lossy().into_owned(); if let Some(stem) = n.strip_suffix(".partial.mp4") { mark_unfinished(&dir, &e.path(), stem, json!({"error": "interrupted before the chunk finished", "cancelled": cancelled})); } } } }
    // Release job.lock BEFORE publishing the terminal state: cancel_job and job_status report cancelled/done/failed only once the
    // directory is free, so a resume_job issued right after them never meets this job's own (live-pid) lock.
    drop(bound); drop(lock);
    set(&j, |s| { s.current_range = None; s.stage = "finished".into(); match res { Ok(Ok(v)) => { s.state = "done"; s.result = Some(v); }
        Ok(Err(e)) => { if cancelled || e == "cancelled" { s.state = "cancelled"; } else { s.state = "failed"; s.error = Some(classify(&e)); } }
        Err(_) => { if cancelled { s.state = "cancelled"; } else { s.state = "failed"; s.error = Some("export job panicked".into()); } } } });
}

/// Fail in seconds, not after the first chunk (or 24 minutes): the output folder takes a written, flushed file; ffmpeg runs;
/// and the first and a middle frame render. Any of these failing is reported by export_job_start itself.
fn preflight(p:&crate::model::Project, dir: &std::path::Path, render_check: bool) -> Result<(), String> {
    let probe = dir.join(".kimo-preflight");
    std::fs::write(&probe, b"ok").map_err(|e| format!("preflight: cannot write to {}: {e}", dir.display()))?;
    let flushed = sync_file(&probe);
    let _ = std::fs::remove_file(&probe);
    flushed.map_err(|e| format!("preflight: {e}"))?;
    let ff = std::process::Command::new("ffmpeg").arg("-version").stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).status();
    if !ff.map(|s| s.success()).unwrap_or(false) { return Err("preflight: ffmpeg is not installed or not on PATH; export needs it".into()); }
    let end = em::project_end(p);
    if end <= 0.0 { return Err("nothing to export: the timeline is empty".into()); }
    // a test render of two frames; skipped when ffmpeg alone exports the edit (export_fast): no frame goes through the renderer
    for t in if render_check { vec![0.0, (end / 2.0).max(0.0)] } else { vec![] } {
        let t0 = std::time::Instant::now();
        let mut cache = crate::render::Cache::new();
        crate::render::prepare_at(p, &mut cache, Some(t)).and_then(|_| crate::render::render_frame(p, t, &cache).map(|_| ()))
            .map_err(|e| format!("preflight: the frame at {t:.2} s does not render, so the export would fail there: {e}"))?;
        let ms = t0.elapsed().as_millis();
        if ms > 60_000 { return Err(format!("preflight: one frame at {t:.2} s took {:.0} s to render; the whole export would take far too long. Simplify that moment or lower the resolution.", ms as f64 / 1000.0)); }
    }
    Ok(())
}

/// Certified lossless whole-original delivery. Every native reader consumes
/// a bounded private snapshot, with complete packet + decoded picture proof
/// before the existing transactional publication boundary.
fn run_copy(j: Arc<Job>, plan: crate::render::certified_copy::CertifiedCopy, out: String, lock: LockGuard) {
    let total = plan.frames;
    set(&j, |s| { s.state = "running"; s.frames_total = total; s.chunks_total = 1; s.to_render = 1;
        s.stage = "copying and verifying the original picture stream".into(); });
    let t0 = std::time::Instant::now();
    let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        crate::render::staged_output::publish_completed(&out, |draft| {
            let verify=plan.render_and_verify(std::path::Path::new(draft))
                .map_err(|e|format!("export_unverified: certified copy discarded: {e}"))?;
            sync_file(std::path::Path::new(draft))?;
            plan.verify_current().map_err(|e|format!("export_unverified: original copy identity changed: {e}"))?;
            Ok(json!({"path":out,"duration":plan.duration,"fast_path":plan.summary(),"verified":true,"verify":verify,"seconds":t0.elapsed().as_secs_f64()}))
        })
    })).unwrap_or_else(|_| Err("export job interrupted".into()));
    if res.is_ok() { sync_dir(std::path::Path::new(&out).parent().filter(|d| !d.as_os_str().is_empty()).unwrap_or(std::path::Path::new("."))); }
    let cancelled = j.cancel.load(std::sync::atomic::Ordering::Relaxed);
    drop(plan); drop(lock);
    set(&j, |s| { s.current_range = None; s.stage = "finished".into(); match res {
        Ok(v) => { s.state = "done"; s.frames_done = total; s.chunks_done = 1; s.result = Some(v); }
        Err(e) => { if cancelled || e == "cancelled" { s.state = "cancelled"; } else { s.state = "failed"; s.error = Some(classify(&e)); } }
    } });
}

fn start(ss: &Session, a: &Value, resume: bool) -> Result<Value, String> {
    crate::media_pins::verify_used(&ss.project)?;
    crate::ext::flat_exr_aux::verify_crypto_project(&ss.project)?;
    // Legacy hybrid reuse does not bind sidecar identity even when its
    // picture mapping falls back to canonical render. Strict shot delivery
    // needs fresh canonical chunks; ordinary JobSources already refuses
    // this pinned/complex scope, so no trusted prior-chunk reuse is claimed.
    if crate::ext::flat_exr_aux::project_has_crypto_shot(&ss.project) && a.get("hybrid").and_then(|v|v.as_bool())==Some(true) {
        return Err("reviewed Cryptomatte shot requires canonical fresh chunk rendering; legacy hybrid reuse is unsupported".into());
    }
    crate::audio::validate_project_audio(&ss.project).map_err(|e|e.to_string())?;
    crate::color::pipeline::reject_reference_route(&ss.project,"background/resumable export job")?;
    crate::color::display_finish::reject_unsupported(&ss.project,"background/resumable export job")?;
    let out = str_arg(a, "path")?.to_string(); let dir = std::path::PathBuf::from(a.get("dir").and_then(|v| v.as_str()).map(String::from).unwrap_or_else(|| format!("{out}.chunks")));
    let fps = if ss.project.fps > 0.0 { ss.project.fps } else { 30.0 }; let crf = opt_num(a, "crf", 18.0); if !(0.0..=51.0).contains(&crf) { return Err("crf must be 0..51".into()); }
    let mut cs = opt_num(a, "chunk_s", 4.0); let prev = read_json(&dir.join("manifest.json"));
    if resume { let m = prev.as_ref().ok_or_else(|| format!("resume_mismatch: no manifest.json in {} (nothing to resume; use export_job_start)", dir.display()))?;
        if a.get("chunk_s").is_none() { cs = m["settings"]["chunk_frames"].as_f64().unwrap_or(0.0) / fps; }
    }
    if !cs.is_finite() || cs <= 0.0 { return Err("chunk_s must be a positive number of seconds".into()); }
    let cf = ((cs * fps).round() as u64).max(1); let force = a.get("force").and_then(|v| v.as_bool()).unwrap_or(false); let hybrid = a.get("hybrid").and_then(|v| v.as_bool()) == Some(true); let wait = a.get("wait").and_then(|v| v.as_bool()).unwrap_or(false);
    std::fs::create_dir_all(&dir).map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
    // The default copy route never guesses from average FPS or file length.
    // A failed initial admission uses canonical original render, not the
    // older unqualified direct encode or speculative hybrid cut bypass.
    let try_copy = !resume && a.get("fast").and_then(|v| v.as_bool()) != Some(false);
    let fast = if try_copy { crate::render::certified_copy::CertifiedCopy::prepare(&ss.project) } else { Err("off".to_string()) };
    let hybrid = hybrid && !try_copy && !crate::render::original_vfr::has_project(&ss.project) && !crate::ext::verified_dpx::has_project(&ss.project) && !crate::ext::verified_dng::has_project(&ss.project) && !crate::ext::verified_op1a_source::has_project(&ss.project);
    // Certified reuse is separately qualified from lossless copy. Only
    // actual bound original checkouts may seed exact dependency keys.
    let mut bound=if fast.is_err()&&!hybrid{vjob::JobSources::prepare(&ss.project).ok()}else{None};
    let total=(em::project_end(&ss.project)*fps).ceil()as u64;
    if bound.as_ref().is_some_and(|b|em::build_bound(&b.project,0,total,cf,false,b.files.clone()).is_err()){bound=None;}
    if resume {
        let m=prev.as_ref().ok_or("resume_mismatch: no saved manifest")?;
        let cur=match &bound{Some(b)=>em::build_bound(&b.project,0,total,cf,false,b.files.clone())?,None=>em::build(&ss.project,0,total,cf,false)};
        if cur["project_hash"] != m["project_hash"] || cur["settings"]["hash"] != m["settings"]["hash"] {
            let ex = em::explain(m, &cur); let first = ex["chunks"].as_array().and_then(|c| c.iter().find(|x| x["stale"] == true)).map(|c| c["reason"][0].clone()).unwrap_or(Value::Null);
            return Err(format!("resume_mismatch: the project changed since this job was started; first differing dependency: {first}. Start a new job (export_job_start) to reuse the chunks that are still valid."));
        }
    }
    preflight(bound.as_ref().map(|b|&b.project).unwrap_or(&ss.project), &dir, fast.is_err())?;
    let lock = acquire(&dir)?;
    let id = format!("job{}", NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed));
    let audio_path = ss.project.surround_mix.as_ref().map(|_| crate::audio::delivery_notice::LegacyPath::Stereo);
    let j = Arc::new(Job { st: Mutex::new(State { state: "queued", frames_done: 0, frames_total: 0, started: std::time::Instant::now(), current_range: None, chunks_done: 0, chunks_total: 0, chunks_reused: 0, warnings: vec![], rendered_secs: vec![], to_render: 0, completed: vec![], error: None, result: None, stage: "queued".into(), frames_rendered: 0, audio_path, chunks_at: dir.to_string_lossy().into_owned(), out: out.clone() }), cancel: crate::guard::new_token() });
    jobs().lock().unwrap_or_else(|e| e.into_inner()).insert(id.clone(), j.clone());
    let (p, j2, tok) = (ss.project.clone(), j.clone(), j.cancel.clone());
    let fast_note = match &fast { Ok(pl) => pl.summary(), Err(why) => json!({"mode": "render", "why_not_fast": why}) };
    let h = match fast {
        Ok(pl) => crate::guard::spawn_with_token(move || crate::guard::with_token(&tok, || run_copy(j2, pl, out, lock))),
        Err(_) => crate::guard::spawn_with_token(move || crate::guard::with_token(&tok, || run(j2, p, dir, out, cf, crf as u32, force, hybrid, bound, lock))),
    };
    if wait { let _ = h.join(); }
    Ok(json!({"job_id": id, "path_used": fast_note, "status": status_json(&j)}))
}
fn get(a: &Value) -> Result<Arc<Job>, String> { let id = str_arg(a, "job_id")?; jobs().lock().unwrap_or_else(|e| e.into_inner()).get(id).cloned().ok_or_else(|| format!("no such job '{id}'")) }

pub fn commands() -> Vec<Command> { vec![
    Command { name: "export_job_start", mutates: false,
        description: "Start a chunked export in the background and return a job_id (poll with job_status). Fast path first: one exact whole, plain, silent native-rate tagged SDR AVC original can be copied without re-encoding (mode stream_copy), only after complete content-bound packet clock and decoded-picture qualification and verification of the actual staged candidate. Unsupported copy admission uses canonical render, not approximate one-pass cut encoding; path_used reports why_not_fast. fast:false also selects render. Picture-only chunks are rendered into <path>.chunks/ with a manifest.json and index.json, then joined with ONE continuous audio stream into path. Incremental: a canonical chunk is reused only in the bounded immutable original dependency profile, with actual fresh full dependency/chunk hashes and a certified producer; older unlabelled or hybrid chunks are rendered once before new canonical reuse. Unbound dependency scopes render fresh; otherwise it is rendered, and the result lists reused/rendered chunks with the reason (no_previous, key_changed, range_changed, file_missing, file_hash_mismatch, unverified_prior_route, unverified_dependency_scope, forced). force:true re-renders everything. wait:true blocks until the job ends and returns the final status. The job renders a snapshot of the project taken at start. Durability (RV-20): the directory holds an exclusive job.lock (same host only; a second start or resume is refused with a job-locked error, a lock left by a killed process is reclaimed). Every chunk and index write is fsynced; on start/resume an unfinished or unindexed chunk is quarantined (.partial + marker) and every indexed chunk is verified (size, sha256, frame count, key) before reuse. The join is stream-copied into <path>.joining.tmp, verified (decoded frames, durations, monotonic timestamps) and renamed atomically; a failed join leaves nothing at path. Failures are classified as disk-full or encoder-failed errors (stderr tail kept) and keep finished chunks. Limits: crash safety is chunk-granular (at most the in-flight chunk is lost), the lock is same-host only, and encodes are not guaranteed bytewise identical across runs (decoded frames were equal in tests).",
        schema: obj(vec![("path", s("output .mp4 path")), ("chunk_s", n("chunk length in seconds, default 4")), ("crf", n("quality 0..51, default 18")), ("dir", s("chunk directory, default <path>.chunks")), ("force", json!({"type":"boolean"})), ("wait", json!({"type":"boolean","description":"block until done (default false)"})), ("fast", json!({"type":"boolean","description":"allow verified lossless copy of one exact whole silent AVC original (default true)"})), ("hybrid", json!({"type":"boolean","description":"explicit opt-in legacy plain-clip chunk optimization only with fast:false or resume; default fast-copy refusal uses canonical render"}))], &["path"]),
        run: |ss, a| start(ss, a, false) },
    Command { name: "job_status", mutates: false,
        description: "Status of an export job: state, progress, chunks, warnings and an ETA. Status of an export job: state (queued|running|cancelling|cancelled|failed|done), frames_done/frames_total, elapsed_s, current_range [first,last) frames, chunks {done,total,reused}, warnings, completed_ranges, and eta {seconds, uncertainty low|medium|high} which stays null until 3 chunks have been measured. The final result (path, reused/rendered chunks with reasons) is under result.",
        schema: obj(vec![("job_id", s("id returned by export_job_start"))], &["job_id"]), run: |_ss, a| { let j = get(a)?; Ok(status_json(&j)) } },
    Command { name: "cancel_job", mutates: false,
        description: "Cancel an export job. Waits up to 20 s for it to stop, then returns the status plus completed_ranges (chunks that finished and stay valid). An unfinished chunk is renamed chunk_NNNNN.mp4.partial with a .partial.marker file so it is never mistaken for a finished one.",
        schema: obj(vec![("job_id", s("job to cancel"))], &["job_id"]),
        run: |_ss, a| { let j = get(a)?; set(&j, |s| if s.state == "running" || s.state == "queued" { s.state = "cancelling"; }); j.cancel.store(true, std::sync::atomic::Ordering::Relaxed);
            for _ in 0..200 { { let s = j.st.lock().unwrap_or_else(|e| e.into_inner()); if !matches!(s.state, "cancelling" | "running" | "queued") { break; } } std::thread::sleep(std::time::Duration::from_millis(100)); } Ok(status_json(&j)) } },
    Command { name: "resume_job", mutates: false,
        description: "Continue an interrupted or cancelled export from its chunk directory. Verifies the project still matches the manifest written when the job started and refuses (error resume_mismatch) naming the first differing dependency (use export_job_start to reuse whatever is still valid instead). Finished content-bound canonical chunks whose new original dependency receipts and actual file hash verify are kept; older unlabelled or hybrid chunks are rendered once, and unsupported dependency scopes render fresh. Set hybrid:true explicitly to re-enable the legacy plain-clip chunk optimizer.",
        schema: obj(vec![("path", s("output .mp4 path")), ("dir", s("chunk directory, default <path>.chunks")), ("crf", n("quality 0..51, default 18")), ("chunk_s", n("default: the original job's")), ("hybrid", json!({"type":"boolean","description":"explicit legacy hybrid chunk optimization, default false"}))], &["path"]),
        run: |ss, a| start(ss, a, true) },
] }

#[cfg(test)]
mod first_frame_row_tests {
    use super::parse_first_frame;
    #[test]
    fn packet_validation_checks_every_row_and_allows_b_frame_reordering() {
        use super::check_packet_times;
        assert!(check_packet_times("0,-2\n2,-1\n1,0\n", 3).is_ok());
        for bad in ["", "0,0\n", "0,0\nN/A,1\n", "0,0\n1,0\n", "0,0\n0,1\n"] {
            assert!(check_packet_times(bad, 2).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn encoder_error_tail_keeps_utf8() {
        let e = format!("ffmpeg: {}Z", "界".repeat(220));
        assert!(super::classify(&e).ends_with('Z'));
    }
    #[test]
    fn both_documented_ffprobe_forms_parse_to_the_same_columns() {
        assert_eq!(parse_first_frame("1,I").unwrap(), (true, "I".to_string()));
        assert_eq!(parse_first_frame("1,I,").unwrap(), (true, "I".to_string()));
        assert_eq!(parse_first_frame("0,P").unwrap(), (false, "P".to_string()));
        assert_eq!(parse_first_frame("0,B,").unwrap(), (false, "B".to_string()));
    }
    #[test]
    fn anything_beyond_one_empty_trailing_field_is_refused() {
        for bad in ["", "1", "1,", ",I", "1,I,x", "1,I,,", "1,I,0", "I,1", "2,I", "true,I", " 1,I"] { assert!(parse_first_frame(bad).is_err(), "'{bad}' must be refused"); }
    }
}

#[cfg(test)]
mod hybrid_lifetime_tests {
    use super::*;
    use std::sync::atomic::Ordering::Relaxed;
    use std::time::{Duration, Instant};

    #[test]
    fn early_failure_and_unwind_join_writer_before_directory_cleanup() {
        for panic in [false, true] {
            // The real run() holds LockGuard outside its catch_unwind
            // closure. Simulate the same ownership ordering, with an
            // observable condition for the worker during shutdown.
            let directory_owned = crate::guard::new_token();
            directory_owned.store(true, Relaxed);
            let user_cancel = crate::guard::new_token();
            let finished = crate::guard::new_token();
            let held = directory_owned.clone();
            let done = finished.clone();
            let inherited = user_cancel.clone();
            let (started, ready) = std::sync::mpsc::channel();
            let result = crate::guard::with_token(&user_cancel, || std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| -> Result<(), &'static str> {
                let _worker = HybridTask::start(move |abort| {
                    started.send(()).unwrap();
                    let deadline = Instant::now() + Duration::from_secs(2);
                    // Failure to deliver abort must fail this test, not
                    // leave a fixture thread sitting around indefinitely.
                    while !abort.load(Relaxed) && Instant::now() < deadline {
                        std::thread::sleep(Duration::from_millis(1));
                    }
                    assert!(abort.load(Relaxed));
                    assert!(held.load(Relaxed), "writer must exit before quarantine/unlock");
                    assert!(std::sync::Arc::ptr_eq(&crate::guard::current_token().unwrap(), &inherited));
                    assert!(!inherited.load(Relaxed), "private abort must not cancel the inherited job token");
                    done.store(true, Relaxed);
                });
                ready.recv_timeout(Duration::from_secs(2)).unwrap();
                if panic { panic!("fixture: render panicked"); }
                Err("fixture: renderer failed")
            })));
            // This is where run() quarantines partials and unlocks.
            directory_owned.store(false, Relaxed);
            assert!(finished.load(Relaxed), "chunk writer was detached");
            assert!(!user_cancel.load(Relaxed), "ordinary failure must not become cancelled");
            if panic { assert!(result.is_err()); }
            else { assert_eq!(result.unwrap(), Err("fixture: renderer failed")); }
        }
    }

    #[test]
    fn hybrid_child_drop_reaps_a_running_encoder() {
        let mut command = std::process::Command::new("ffmpeg");
        command.args(["-v","error","-nostdin","-re","-f","lavfi","-i","anullsrc=sample_rate=48000",
            "-t","30","-f","null","-"])
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::piped());
        let Ok(mut child) = command.spawn() else { eprintln!("ffmpeg missing: child lifecycle fixture skipped"); return; };
        assert!(child.try_wait().unwrap().is_none(), "encoder fixture exited early");
        let pid = child.id();
        let start = Instant::now();
        drop(HybridChild::new(child));
        assert!(start.elapsed() < Duration::from_secs(10), "drop waited for a natural 30-second encode");
        #[cfg(any(windows,target_os="linux"))]
        assert!(start_ticks(pid).is_none(), "encoder PID survived its owning worker");
        #[cfg(not(any(windows,target_os="linux")))]
        let _ = pid;
    }
}

#[cfg(test)]
mod canonical_chunk_producer_tests {
    use super::*;
    #[test]
    fn canonical_job_migrates_unlabelled_and_legacy_hybrid_chunks_once() {
        let old=json!({"key":"same verified key"});let hybrid=json!({"producer":"legacy_hybrid"});let canonical=json!({"producer":vjob::PRODUCER});
        assert_eq!(canonical_producer_check(None,Some(&old),true),Some("unverified_prior_route"));
        assert_eq!(canonical_producer_check(None,Some(&hybrid),true),Some("unverified_prior_route"));
        assert_eq!(canonical_producer_check(None,Some(&canonical),true),None);
        assert_eq!(canonical_producer_check(None,Some(&old),false),None);
        assert_eq!(canonical_producer_check(Some("file_hash_mismatch"),Some(&canonical),true),Some("file_hash_mismatch"));
        // Current chunk-grid extent is part of admission, before any
        // candidate bytes are opened. Matching dependency key alone cannot
        // reuse a previously different-sized/timed chunk.
        let idx=json!({"chunks":{"0":{"key":"same","crf":18,"range":[0,25],"frames":25}}});
        assert_eq!(reuse_check(std::path::Path::new("unused"),0,"same",[0,50],18,&Some(idx.clone()),false,true),Some("range_changed"));
        let mut wrong=idx;wrong["chunks"]["0"]["frames"]=json!(24);
        assert_eq!(reuse_check(std::path::Path::new("unused"),0,"same",[0,25],18,&Some(wrong),false,true),Some("frame_count_mismatch"));
    }
    #[test]
    fn actual_valid_short_chunk_cannot_publish_shorter_canonical_master() {
        let mut ss=Session::new();let call=|s:&mut Session,n:&str,v:Value|crate::commands::dispatch(s,n,&v).unwrap();
        call(&mut ss,"project_set",json!({"width":96,"height":64,"fps":25}));let tr=call(&mut ss,"add_track",json!({}))["track_id"].clone();
        call(&mut ss,"add_shape",json!({"track_id":tr,"shape":"rect","width":20,"height":20,"start":0,"duration":1}));
        let dir=std::env::temp_dir().join(format!("kimo-short-canonical-part-{}",std::process::id()));let _=std::fs::remove_dir_all(&dir);std::fs::create_dir(&dir).unwrap();
        let part=dir.join("actual-24-frame.mp4");let master=dir.join("master.mp4");let prior=b"prior completed master";std::fs::write(&master,prior).unwrap();
        let o=std::process::Command::new("ffmpeg").args(["-v","error","-nostdin","-f","lavfi","-i","testsrc2=s=96x64:r=25:d=1","-frames:v","24","-an","-c:v","libx264","-pix_fmt","yuv420p","-threads:v","1"]).arg(&part).output().unwrap();assert!(o.status.success(),"{}",String::from_utf8_lossy(&o.stderr));
        let fp=vjob::fresh_chunk(&part).unwrap();assert_eq!(vjob::fresh_packet_count(&part).unwrap(),24);
        let index=json!({"chunks":{"0":{"bytes":fp.stamp.bytes,"sha256":fp.sha256,"range":[0,25],"frames":25,"producer":vjob::PRODUCER}}});
        let bound=vjob::JobSources::prepare(&ss.project).unwrap();
        let e=join_canonical(&bound.project,&[part.to_str().unwrap().to_owned()],&index,Some(&bound),master.to_str().unwrap()).unwrap_err();
        assert!(e.contains("actual canonical chunk 0 has 24 packets, expected 25"),"{e}");assert_eq!(std::fs::read(&master).unwrap(),prior);
        assert!(!std::fs::read_dir(&dir).unwrap().flatten().any(|e|e.file_name().to_string_lossy().starts_with(".kimo-render-")));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
