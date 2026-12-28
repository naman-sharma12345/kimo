//! Exact reviewed native cue sequence -> three whole-reel PCM/BWF masters.
//! Stream actual words and verify actual headers with no re-encoding or
//! invented clock fill. Only the reopened complete reel is FIR-metered.
use super::*;
pub(super) fn shared_master_command()->Command{localization::shared_master_command()}
#[path = "bed_cinema.rs"]
mod cinema;
pub(super) fn cinema_command()->Command{cinema::command()}
#[path = "bed_localization.rs"]
mod localization;
pub(super) fn localization_command() -> Command { localization::command() }
use std::time::SystemTime;
const MAX_CUES: usize = 64;
const MAX_OUTPUT_MIB: u64 = 32768;
const METADATA_RESERVE: u64 = 1 << 20;
#[derive(Clone, Copy, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum Container {
    #[default]
    Auto,
    Riff,
    Rf64,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CueSpec {
    directory: String,
    expected_manifest_sha256: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    dest_dir: String,
    cues: Vec<CueSpec>,
    #[serde(default)]
    container: Container,
    #[serde(default = "default_mib")]
    max_output_mib: u64,
    #[serde(default)]
    requirements: Vec<Rule>,
}
fn default_mib() -> u64 {
    1024
}
struct Cue {
    root: PathBuf,
    digest: String,
    manifest_bytes: u64,
    schema: String,
    record_start: u64,
    count: u64,
    reference: u64,
    zero: u64,
    encoding: Encoding,
    outputs: Vec<Output>,
}
fn cues(req: &Request, dst: &Path) -> Result<Vec<Cue>, String> {
    let mut result = Vec::<Cue>::with_capacity(req.cues.len());
    let mut seen = BTreeSet::new();
    for spec in &req.cues {
        crate::guard::check();
        if !digest(&spec.expected_manifest_sha256) {
            return Err("reel requires complete reviewed lowercase cue manifest SHA256".into());
        }
        let root = directory(&spec.directory)?;
        if !seen.insert(root.clone()) || dst.starts_with(&root) || root.starts_with(dst) {
            return Err(
                "duplicate cue directory or reel destination overlaps a reviewed input package"
                    .into(),
            );
        }
        let p = root.join("manifest.json");
        let stat = stamp(&fs::symlink_metadata(&p).map_err(io)?)?;
        let raw = read_metadata(&p, stat.0 as usize)?;
        if sha256_hex(&raw) != spec.expected_manifest_sha256 {
            return Err("reel reviewed cue manifest SHA256 mismatch".into());
        }
        let m: Manifest = serde_json::from_slice(&raw)
            .map_err(|e| format!("invalid reviewed reel cue manifest: {e}"))?;
        validate(&m)?;
        if let Some(last) = result.last() {
            if last.encoding != m.encoding {
                return Err("reel cues require the identical encoding in all layouts".into());
            }
            if last.zero != m.record_zero_bwf_time_reference
                || last.record_start.checked_add(last.count) != Some(m.record_start_sample)
                || last.reference.checked_add(last.count) != Some(m.bwf_time_reference)
            {
                return Err("reel cues must be contiguous in supplied order on the same exact record and BWF origin; no gaps, overlaps or inferred offsets".into());
            }
        }
        result.push(Cue {
            root,
            digest: spec.expected_manifest_sha256.clone(),
            manifest_bytes: stat.0,
            schema: m.schema,
            record_start: m.record_start_sample,
            count: m.sample_frames,
            reference: m.bwf_time_reference,
            zero: m.record_zero_bwf_time_reference,
            encoding: m.encoding,
            outputs: m.outputs,
        });
    }
    Ok(result)
}
fn data_size(frames: u64, n: usize, enc: Encoding) -> Result<u64, String> {
    frames
        .checked_mul(n as u64 * enc.width() as u64)
        .ok_or("reel PCM data size overflow".into())
}
fn head_len(enc: Encoding, rf64: bool) -> u64 {
    (if enc.width() == 3 { 678 } else { 690 }) + if rf64 { 36 } else { 0 }
}
fn choose_container(frames: u64, enc: Encoding, requested: Container) -> Result<bool, String> {
    let max = data_size(frames, N, enc)?
        .checked_add(head_len(enc, false) - 8)
        .ok_or("reel RIFF size overflow")?;
    if requested == Container::Riff && max > u32::MAX as u64 {
        return Err("whole reel exceeds RIFF32; use auto or rf64".into());
    }
    Ok(requested == Container::Rf64 || max > u32::MAX as u64)
}
/// Reuse the same actual sample-format/clock descriptor as a native cue,
/// but author the *whole* count and 64-bit sizes. No truncated cue sizes.
fn reel_header(
    idx: usize,
    frames: u64,
    time: u64,
    enc: Encoding,
    rf64: bool,
) -> Result<Vec<u8>, String> {
    let (_, names, mask) = LAYOUTS[idx];
    let bytes = data_size(frames, names.len(), enc)?;
    let riff64 = bytes
        .checked_add(head_len(enc, rf64) - 8)
        .ok_or("reel whole size overflow")?;
    let mut h = super::super::header(names, mask, enc, 1, time)?;
    if enc.width() == 4 {
        let fact = u32::try_from(frames).map_err(|_| "reel FLOAT32 fact sample count overflow")?;
        h[678..682].copy_from_slice(&fact.to_le_bytes());
    }
    let at = h.len() - 4;
    if rf64 {
        h[..4].copy_from_slice(b"RF64");
        h[4..8].copy_from_slice(&u32::MAX.to_le_bytes());
        h[at..].copy_from_slice(&u32::MAX.to_le_bytes());
        let mut ds = Vec::with_capacity(36);
        ds.extend(b"ds64");
        ds.extend(28u32.to_le_bytes());
        ds.extend(riff64.to_le_bytes());
        ds.extend(bytes.to_le_bytes());
        ds.extend(frames.to_le_bytes());
        ds.extend(0u32.to_le_bytes());
        h.splice(12..12, ds);
    } else {
        let size = u32::try_from(riff64).map_err(|_| "reel RIFF size exceeds 32 bits")?;
        let data = u32::try_from(bytes).map_err(|_| "reel RIFF data exceeds 32 bits")?;
        h[4..8].copy_from_slice(&size.to_le_bytes());
        h[at..].copy_from_slice(&data.to_le_bytes());
    }
    Ok(h)
}
/// Independent whole-file header parser checking actual ds64 and actual
/// format/clock words. RIFF and RF64 share the same canonical WAVE chunks.
fn check_header(
    h: &[u8],
    idx: usize,
    frames: u64,
    time: u64,
    enc: Encoding,
    rf64: bool,
) -> Result<(), String> {
    let (_, names, mask) = LAYOUTS[idx];
    let nc = names.len();
    let w = enc.width();
    let bytes = data_size(frames, nc, enc)?;
    let len = head_len(enc, rf64);
    let size = bytes + len - 8;
    if h.len() as u64 != len || &h[8..12] != b"WAVE" {
        return Err("actual reel WAVE header extent invalid".into());
    }
    let start = if rf64 {
        if &h[..4] != b"RF64"
            || u32(&h[4..]) != u32::MAX
            || &h[12..16] != b"ds64"
            || u32(&h[16..]) != 28
            || u64(&h[20..]) != size
            || u64(&h[28..]) != bytes
            || u64(&h[36..]) != frames
            || u32(&h[44..]) != 0
        {
            return Err("actual RF64 ds64 RIFF/data/sample extent or empty table disagrees".into());
        }
        48
    } else {
        if &h[..4] != b"RIFF" || u32(&h[4..]) as u64 != size {
            return Err("actual reel RIFF size disagrees".into());
        }
        12
    };
    if &h[start..start + 4] != b"fmt " || u32(&h[start + 4..]) != 40 {
        return Err("actual reel fmt extent disagrees".into());
    }
    let f = &h[start + 8..start + 48];
    let guid = [
        if w == 3 { 1 } else { 3 },
        0,
        0,
        0,
        0,
        0,
        16,
        0,
        128,
        0,
        0,
        170,
        0,
        56,
        155,
        113,
    ];
    if u16(f) != 0xfffe
        || u16(&f[2..]) as usize != nc
        || u32(&f[4..]) as u64 != RATE
        || u32(&f[8..]) as u64 != RATE * nc as u64 * w as u64
        || u16(&f[12..]) as usize != nc * w
        || u16(&f[14..]) as usize != 8 * w
        || u16(&f[16..]) != 22
        || u16(&f[18..]) as usize != 8 * w
        || u32(&f[20..]) != mask
        || f[24..40] != guid
    {
        return Err("actual reel native representation or named channel mask disagrees".into());
    }
    let mut at = start + 48;
    if &h[at..at + 4] != b"bext"
        || u32(&h[at + 4..]) != 602
        || u64(&h[at + 8 + 338..]) != time
        || u16(&h[at + 8 + 346..]) != 0
    {
        return Err("actual reel BWF time reference/version disagrees".into());
    }
    at += 610;
    if w == 4 {
        if &h[at..at + 4] != b"fact" || u32(&h[at + 4..]) != 4 || u32(&h[at + 8..]) as u64 != frames
        {
            return Err("actual reel FLOAT32 fact count disagrees".into());
        }
        at += 12;
    }
    if &h[at..at + 4] != b"data"
        || at + 8 != h.len()
        || (if rf64 {
            u32(&h[at + 4..]) != u32::MAX
        } else {
            u32(&h[at + 4..]) as u64 != bytes
        })
    {
        return Err("actual reel data size/sentinel disagrees".into());
    }
    Ok(())
}
/// Stream exactly the actual reviewed cue words from a bounded guarded
/// handle; verify its header and raw file/payload before admitting the next
/// cue. Count local sample peaks/over independently during the same read.
fn copy_cue(path: &Path, o: &Output, out: &mut File, reel: &mut Sha256) -> Result<(), String> {
    let (mut f, before) = guarded_input(path)?;
    if before.0 != o.file_bytes {
        return Err("reviewed reel cue actual file extent changed".into());
    }
    let mut h = vec![0; (o.file_bytes - o.data_bytes) as usize];
    f.read_exact(&mut h).map_err(io)?;
    header(&h, o)?;
    if sha256_hex(&h) != o.header_sha256 {
        return Err("reviewed reel cue actual header SHA256 differs".into());
    }
    let mut full = Sha256::new();
    full.update(&h);
    let mut data = Sha256::new();
    let nc = o.speakers.len();
    let align = nc * o.encoding.width();
    let mut peak = [0f64; N];
    let mut over = [0u64; N];
    let block = 4096;
    crate::audio::reserve_audio(block * align).map_err(|e| e.to_string())?;
    let mut buf = vec![0; block * align];
    let mut left = o.sample_frames;
    while left > 0 {
        crate::guard::check();
        let n = left.min(block as u64) as usize;
        let block = &mut buf[..n * align];
        f.read_exact(block).map_err(io)?;
        full.update(block);
        data.update(block);
        reel.update(block);
        for raw in block.chunks_exact(align) {
            let (x, _) = words(o.encoding, raw, nc);
            for ch in 0..nc {
                if !x[ch].is_finite() {
                    return Err("nonfinite actual reel cue FLOAT32 sample".into());
                }
                peak[ch] = peak[ch].max(x[ch].abs());
                over[ch] += u64::from(x[ch].abs() > 1.);
            }
        }
        out.write_all(block).map_err(io)?;
        left -= n as u64;
    }
    if f.read(&mut [0]).map_err(io)? != 0
        || !unchanged(&f, path, before)?
        || full.finish_hex() != o.file_sha256
        || data.finish_hex() != o.data_sha256
    {
        return Err("reviewed reel cue actual full/payload SHA256 or identity differs".into());
    }
    if peak[..nc] != o.sample_absolute_peaks || over[..nc] != o.samples_over_unity {
        return Err("reviewed reel cue actual stored sample metrics disagree".into());
    }
    Ok(())
}
/// Reel members may be genuinely larger than 4GiB. The exact preflight
/// admitted length is the only permissible size (no generic unbounded
/// external read); use regular no-follow handles on both supported OSes.
fn reel_stamp(m: &fs::Metadata, bytes: u64) -> Result<(u64, SystemTime), String> {
    if !m.is_file() || m.file_type().is_symlink() || m.len() != bytes {
        return Err("staged reel member requires exact bounded regular non-symlink extent".into());
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if m.file_attributes() & 0x400 != 0 {
            return Err("staged reel member refuses Windows reparse input".into());
        }
    }
    Ok((bytes, m.modified().map_err(io)?))
}
fn open_reel(path: &Path, bytes: u64) -> Result<(File, (u64, SystemTime)), String> {
    let before = reel_stamp(&fs::symlink_metadata(path).map_err(io)?, bytes)?;
    let mut o = OpenOptions::new();
    o.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        o.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        o.custom_flags(0x00200000);
    }
    let f = o.open(path).map_err(io)?;
    if reel_stamp(&f.metadata().map_err(io)?, bytes)? != before {
        return Err("staged reel changed on guarded open".into());
    }
    Ok((f, before))
}
fn reel_unchanged(f: &File, path: &Path, stamp: (u64, SystemTime)) -> Result<bool, String> {
    Ok(reel_stamp(&f.metadata().map_err(io)?, stamp.0)? == stamp
        && reel_stamp(&fs::symlink_metadata(path).map_err(io)?, stamp.0)? == stamp)
}
fn hash_reel(path: &Path, bytes: u64, want: &str) -> Result<(), String> {
    let (mut f, before) = open_reel(path, bytes)?;
    let mut h = Sha256::new();
    let mut left = bytes;
    let mut buf = [0; 65536];
    while left > 0 {
        crate::guard::check();
        let n = left.min(buf.len() as u64) as usize;
        f.read_exact(&mut buf[..n]).map_err(io)?;
        h.update(&buf[..n]);
        left -= n as u64;
    }
    if f.read(&mut [0]).map_err(io)? != 0
        || !reel_unchanged(&f, path, before)?
        || h.finish_hex() != want
    {
        return Err("staged reel full file identity changed before publication".into());
    }
    Ok(())
}
struct Actual {
    meta: Output,
    report: Value,
}
fn reopen(
    path: &Path,
    idx: usize,
    frames: u64,
    time: u64,
    enc: Encoding,
    rf64: bool,
    expected_data: &str,
    expected_header: &str,
    rule: Option<&Rule>,
) -> Result<Actual, String> {
    let (layout, names, mask) = LAYOUTS[idx];
    let nc = names.len();
    let align = nc * enc.width();
    let data_bytes = data_size(frames, nc, enc)?;
    let hlen = head_len(enc, rf64);
    let bytes = hlen + data_bytes;
    let (mut f, before) = open_reel(path, bytes)?;
    let mut h = vec![0; hlen as usize];
    f.read_exact(&mut h).map_err(io)?;
    check_header(&h, idx, frames, time, enc, rf64)?;
    if sha256_hex(&h) != expected_header {
        return Err("reopened actual reel header SHA256 differs from intended header".into());
    }
    let mut full = Sha256::new();
    full.update(&h);
    let mut data = Sha256::new();
    let mut meter = Meter::default();
    let block = 4096;
    crate::audio::reserve_audio(block * align).map_err(|e| e.to_string())?;
    let mut buf = vec![0; block * align];
    let mut left = frames;
    // One continuous raw-sample history over the ENTIRE reopened reel.
    // No cue-boundary reset, injected zero or separate-cue max estimate.
    while left > 0 {
        crate::guard::check();
        let n = left.min(block as u64) as usize;
        let block = &mut buf[..n * align];
        f.read_exact(block).map_err(io)?;
        full.update(block);
        data.update(block);
        for raw in block.chunks_exact(align) {
            let (x, r) = words(enc, raw, nc);
            meter.push(nc, x, r)?;
        }
        left -= n as u64;
    }
    let data_sha = data.finish_hex();
    if f.read(&mut [0]).map_err(io)? != 0
        || !reel_unchanged(&f, path, before)?
        || data_sha != expected_data
        || meter.n != frames
    {
        return Err(
            "reopened actual reel PCM words differ from exact reviewed concatenation".into(),
        );
    }
    let o = Output {
        layout: layout.into(),
        file: format!("{layout}.wav"),
        speakers: names.iter().map(|x| x.to_string()).collect(),
        channel_mask: mask,
        sample_frames: frames,
        sample_rate: RATE,
        bwf_time_reference: time,
        encoding: enc,
        sample_absolute_peaks: meter.peak[..nc].to_vec(),
        samples_over_unity: meter.over[..nc].to_vec(),
        file_bytes: bytes,
        file_sha256: full.finish_hex(),
        header_sha256: expected_header.into(),
        data_sha256: data_sha,
        data_bytes,
    };
    let mut report = summarize(meter, &o, rule)?;
    report["container"] = json!(if rf64 { "RF64" } else { "RIFF" });
    Ok(Actual { meta: o, report })
}
fn run(_s: &mut Session, a: &Value) -> Result<Value, String> {
    let req: Request = serde_json::from_value(a.clone())
        .map_err(|e| format!("invalid native bed reel request: {e}"))?;
    if !(2..=MAX_CUES).contains(&req.cues.len())
        || !(16..=MAX_OUTPUT_MIB).contains(&req.max_output_mib)
    {
        return Err(
            "reel requires 2..64 explicit reviewed cues and max_output_mib 16..32768".into(),
        );
    }
    let rules = validate_rules(&req.requirements)?;
    let dst = publish::destination(&req.dest_dir)?;
    let list = cues(&req, &dst)?;
    let first = &list[0];
    let last = list.last().unwrap();
    let frames = list.iter().try_fold(0u64, |n, c| {
        n.checked_add(c.count).ok_or("reel sample extent overflow")
    })?;
    let end = last.record_start + last.count;
    if first.record_start.checked_add(frames) != Some(end)
        || first.reference.checked_add(frames).is_none_or(|n| n > DAY)
        || frames
            .checked_mul(WIDTH as u64)
            .is_none_or(|n| n > crate::guard::effective_limits().max_samples)
    {
        return Err("whole reel exceeds exact contiguous same-day record or active aggregate sample budget; adjust set_limits max_samples deliberately".into());
    }
    let enc = first.encoding;
    let rf64 = choose_container(frames, enc, req.container)?;
    let file_total = frames
        .checked_mul(WIDTH as u64 * enc.width() as u64)
        .and_then(|v| v.checked_add(3 * head_len(enc, rf64)))
        .ok_or("reel total output bytes overflow")?;
    let output_limit = req.max_output_mib * 1024 * 1024;
    if file_total + METADATA_RESERVE > output_limit {
        return Err("whole reel output exceeds explicit max_output_mib bound".into());
    }
    let mut stage = Stage::new(dst.parent().ok_or("reel destination parent missing")?)?;
    let mut actuals = vec![];
    for idx in 0..3 {
        crate::guard::check();
        let (name, _, _) = LAYOUTS[idx];
        let path = stage.0.join(format!("{name}.wav"));
        let h = reel_header(idx, frames, first.reference, enc, rf64)?;
        let hsha = sha256_hex(&h);
        let mut out = OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(&path)
            .map_err(io)?;
        out.write_all(&h).map_err(io)?;
        let mut raw = Sha256::new();
        for c in &list {
            let o = &c.outputs[idx];
            copy_cue(&c.root.join(&o.file), o, &mut out, &mut raw)?;
        }
        out.sync_all().map_err(io)?;
        drop(out);
        actuals.push(reopen(
            &path,
            idx,
            frames,
            first.reference,
            enc,
            rf64,
            &raw.finish_hex(),
            &hsha,
            rules.get(name).copied(),
        )?);
    }
    let source_map=list.iter().enumerate().map(|(i,c)|json!({"cue_index":i,"manifest_schema":c.schema,"expected_manifest_sha256":c.digest,
        "record_start_sample":c.record_start,"record_end_exclusive":c.record_start+c.count,"reel_start_sample":c.record_start-first.record_start,
        "bwf_time_reference":c.reference,"sample_frames":c.count,"outputs":c.outputs.iter().map(|o|json!({"layout":o.layout,"file_sha256":o.file_sha256,"data_sha256":o.data_sha256})).collect::<Vec<_>>() })).collect::<Vec<_>>();
    let reports = actuals.iter().map(|x| &x.report).collect::<Vec<_>>();
    let manifest = json!({"schema":"kimo.native-production-bed-reel.1","container":if rf64{"RF64"}else{"RIFF"},"encoding":enc,"sample_rate":RATE,
        "record_zero_bwf_time_reference":first.zero,"record_start_sample":first.record_start,"record_end_exclusive":end,"bwf_time_reference":first.reference,
        "sample_frames":frames,"cues":source_map,"outputs":reports,"peak_profile":"ITU-R BS.1770 Annex 2 example 4x FIR estimator plus sample peaks; continuous across all cue joins, trailing zero support only at actual whole-reel end",
        "policy":"reviewed exact ordered native PCM words concatenated without recoding or gap filling; measured actual reopened whole reel; no source edit replay",
        "loudness_certified":false,"source_project_replayed":false,"routing_inferred":false});
    let bytes = serde_json::to_vec_pretty(&manifest).map_err(|e| e.to_string())?;
    if file_total + bytes.len() as u64 > output_limit {
        return Err("whole reel with manifest exceeds explicit max_output_mib bound".into());
    }
    let mh = write_exact(&stage.0.join("manifest.json"), &bytes)?;
    for actual in &actuals {
        let o = &actual.meta;
        hash_reel(&stage.0.join(&o.file), o.file_bytes, &o.file_sha256)?;
    }
    for (spec, c) in req.cues.iter().zip(&list) {
        for o in &c.outputs {
            copy_hash(
                &c.root.join(&o.file),
                None,
                &o.file_sha256,
                Some(o.file_bytes),
            )?;
        }
        copy_hash(
            &c.root.join("manifest.json"),
            None,
            &c.digest,
            Some(c.manifest_bytes),
        )?;
        if directory(&spec.directory)? != c.root {
            return Err("reviewed reel cue directory changed before publication".into());
        }
    }
    copy_hash(
        &stage.0.join("manifest.json"),
        None,
        &mh,
        Some(bytes.len() as u64),
    )?;
    publish::sync_dir(&stage.0)?;
    crate::guard::check();
    publish::publish(&stage.0, &dst)?;
    stage.1 = true;
    Ok(crate::buildinfo::stamp(
        json!({"directory":dst,"manifest":dst.join("manifest.json"),"manifest_sha256":mh,"sample_frames":frames,
        "bwf_time_reference":first.reference,"container":if rf64{"RF64"}else{"RIFF"},"cue_count":list.len(),"outputs":reports,
        "exact_concatenation_verified":true,"continuous_whole_reel_estimator":true,"all_cues_reverified":true,"project_changed":false,"loudness_certified":false}),
    ))
}
pub(super) fn command() -> Command {
    let cue = json!({"type":"object","additionalProperties":false,"required":["directory","expected_manifest_sha256"],"properties":{
        "directory":{"type":"string"},"expected_manifest_sha256":{"type":"string","pattern":"^[a-f0-9]{64}$"}}});
    let rules = json!({"type":"object","additionalProperties":false,"required":["layout"],"properties":{
        "layout":{"enum":["stereo","surround51","surround71"]},"max_true_peak_dbtp":{"type":"number","minimum":-120,"maximum":24},
        "required_silent":{"type":"array","maxItems":8,"items":{"type":"string"}},"required_signal":{"type":"array","maxItems":8,"items":{"type":"string"}}}});
    let mut schema = obj(
        vec![
            ("dest_dir", s("new absolute whole-reel package directory")),
            (
                "cues",
                json!({"type":"array","minItems":2,"maxItems":MAX_CUES,"items":cue}),
            ),
            (
                "container",
                json!({"enum":["auto","riff","rf64"],"default":"auto"}),
            ),
            (
                "max_output_mib",
                json!({"type":"integer","minimum":16,"maximum":MAX_OUTPUT_MIB,"default":1024}),
            ),
            (
                "requirements",
                json!({"type":"array","maxItems":3,"items":rules}),
            ),
        ],
        &["dest_dir", "cues"],
    );
    schema["additionalProperties"] = json!(false);
    Command {
        name: "assemble_verified_native_sound_bed_reel",
        description: "Concatenate explicitly reviewed contiguous native speaker cue packages into three sample-exact whole-reel BWF masters. Same record and BWF origin, encoding and named stereo/5.1(side)/7.1 masks; caller order without gaps or recoding. RIFF or genuine RF64 ds64 64-bit sizes, proper fact counts. Actual reopened continuous whole-reel 4x peak estimate across all joins including LFE; optional explicit peak/silence gates. Complete cue and output rehash before atomic create-only publication. Bounded streaming, no source edit replay, loudness certification, normalization or project mutation.",
        schema,
        mutates: false,
        run,
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn large_rf64_header_retains_u64_sizes_and_native_fact() {
        let frames = 200_000_000;
        let time = 172800000;
        assert!(choose_container(frames, Encoding::Float32, Container::Auto).unwrap());
        assert!(choose_container(frames, Encoding::Float32, Container::Riff).is_err());
        let h = reel_header(2, frames, time, Encoding::Float32, true).unwrap();
        assert_eq!(u64(&h[28..]), 6_400_000_000);
        assert_eq!(u64(&h[20..]), 6_400_000_000 + 726 - 8);
        assert_eq!(u64(&h[36..]), frames);
        assert_eq!(u32(&h[h.len() - 12..]), frames as u32);
        check_header(&h, 2, frames, time, Encoding::Float32, true).unwrap();
        let mut bad = h;
        bad[29] ^= 1;
        assert!(check_header(&bad, 2, frames, time, Encoding::Float32, true).is_err());
    }
}
