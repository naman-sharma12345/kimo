//! Verified field-recorder channel expansion. Native BWF sample bytes and
//! declared recorder identity stay authoritative; a reviewed same-day sample
//! anchor places independent mic clips without guessing camera synchronization.
#[path = "reviewed_stage.rs"]
mod reviewed_stage;
use reviewed_stage::ReviewedStage;
#[path = "elastic_dialogue.rs"]
mod elastic_dialogue;
pub(super) fn elastic_dialogue_command()->Command{elastic_dialogue::command()}
#[path = "binaural_monitor.rs"]
mod binaural_monitor;
pub(super) fn binaural_monitor_command()->Command{binaural_monitor::command()}
#[path = "room_response.rs"]
mod room_response;
pub(super) fn room_response_command()->Command{room_response::command()}
#[path = "mic_alignment.rs"]
mod mic_alignment;
pub(super) fn mic_alignment_command()->Command{mic_alignment::command()}
#[path = "declipping.rs"]
mod declipping;
pub(super) fn declipping_command()->Command{declipping::command()}
#[path = "matchback.rs"]
mod matchback;
#[path = "bed_print.rs"]
mod bed_print;
pub(super) fn bed_command() -> Command { bed_print::command() }
pub(super) fn bed_qc_command() -> Command { bed_print::qc_command() }
pub(super) fn bed_reel_command() -> Command { bed_print::reel_command() }
pub(super) fn bed_localization_command() -> Command { bed_print::localization_command() }
pub(super) fn bed_adm_import_command() -> Command { bed_print::adm_import_command() }
pub(super) fn bed_shared_master_command()->Command{bed_print::shared_master_command()}
pub(super) fn bed_cinema_command()->Command{bed_print::cinema_command()}
pub(super) fn bed_adm_command() -> Command { bed_print::adm_command() }
pub(super) fn matchback_command() -> Command {
    matchback::command()
}

use super::{confirm, exact, identity, ixml, origin_ref, read_meta, report, uid, wire};
use crate::{
    audio::native_pcm,
    deps::{DepRecord, Sha256, sha256_hex},
    ext::kit::*,
    keyframe::Prop,
    media_pins::Pin,
    model::{Asset, Audio, Clip, Project, Source, TimeMode, Track},
};
use std::{
    collections::BTreeSet,
    fs::{self, File, OpenOptions},
    io::{Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::SystemTime,
};
const MAX_SOURCE_BYTES: u64 = 256 << 20;
const MAX_PACKAGE_BYTES: u64 = 512 << 20;
const MAX_EXTRACT_SECONDS: u64 = 120;
const MAX_PROJECT_SECONDS: u64 = 300;
const BLOCK: usize = 64 << 10;
const FRAME_BLOCK: usize = 4096;
const MAX_MANIFEST: usize = 16 << 20;
static NEXT: AtomicU64 = AtomicU64::new(0);

fn io(e: std::io::Error) -> String {
    e.to_string()
}
struct Stage(PathBuf, bool);
impl Stage {
    fn new(parent: &Path) -> Result<Self, String> {
        for _ in 0..64 {
            let path = parent.join(format!(
                ".kimo-recorder-channels-{}-{}",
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
                Ok(()) => return Ok(Self(path, false)),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(io(e)),
            }
        }
        Err("unable to reserve private production sound stage".into())
    }
}
impl Drop for Stage {
    fn drop(&mut self) {
        if !self.1 {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
}
fn stamp(m: &fs::Metadata) -> Result<(u64, SystemTime), String> {
    if !m.is_file() || m.file_type().is_symlink() || !(12..=MAX_SOURCE_BYTES).contains(&m.len()) {
        return Err("production channel expansion requires a bounded regular non-symlink BWF (256 MiB limit)".into());
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if m.file_attributes() & 0x400 != 0 {
            return Err("production channel expansion refuses Windows reparse input".into());
        }
    }
    Ok((m.len(), m.modified().map_err(io)?))
}
fn guarded_input(path: &Path) -> Result<(File, (u64, SystemTime)), String> {
    let before = stamp(&fs::symlink_metadata(path).map_err(io)?)?;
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
    if stamp(&f.metadata().map_err(io)?)? != before {
        return Err("production recording changed during regular-handle open".into());
    }
    Ok((f, before))
}
fn unchanged(f: &File, path: &Path, before: (u64, SystemTime)) -> Result<bool, String> {
    Ok(stamp(&f.metadata().map_err(io)?)? == before
        && stamp(&fs::symlink_metadata(path).map_err(io)?)? == before)
}
/// Complete exact copy/hash from the actual guarded original handle. A stage
/// snapshot is immutable input for later parsed/deinterleaved channel writes;
/// there is no reopening of an unauthenticated original source pathname.
fn copy_hash(
    path: &Path,
    target: Option<&Path>,
    expected: &str,
    expected_size: Option<u64>,
) -> Result<u64, String> {
    let (mut f, before) = guarded_input(path)?;
    if expected_size.is_some_and(|n| n != before.0) {
        return Err("production recording size changed before verification".into());
    }
    let mut dst = target
        .map(|p| OpenOptions::new().write(true).create_new(true).open(p))
        .transpose()
        .map_err(io)?;
    let mut sha = Sha256::new();
    let mut b = vec![0; BLOCK];
    let mut left = before.0;
    while left > 0 {
        crate::guard::check();
        let n = left.min(BLOCK as u64) as usize;
        f.read_exact(&mut b[..n]).map_err(io)?;
        sha.update(&b[..n]);
        if let Some(out) = &mut dst {
            out.write_all(&b[..n]).map_err(io)?;
        }
        left -= n as u64;
    }
    if f.read(&mut [0u8; 1]).map_err(io)? != 0
        || !unchanged(&f, path, before)?
        || sha.finish_hex() != expected
    {
        return Err(
            "reviewed production recording full SHA256 or native file identity changed".into(),
        );
    }
    if let Some(out) = dst {
        out.sync_all().map_err(io)?;
    }
    Ok(before.0)
}
/// Stage members are private, but still read only the known expected bounded
/// length on a guarded regular handle (including reparse rejection).
fn read_metadata(path: &Path, expected: usize) -> Result<Vec<u8>, String> {
    if expected > MAX_MANIFEST {
        return Err("production package metadata exceeds bound".into());
    }
    let (mut f, before) = guarded_input(path)?;
    if before.0 != expected as u64 {
        return Err("staged production metadata length changed".into());
    }
    crate::resource_limits::reserve(expected)?;
    let mut bytes = vec![0; expected];
    for b in bytes.chunks_mut(BLOCK) {
        crate::guard::check();
        f.read_exact(b).map_err(io)?;
    }
    if f.read(&mut [0u8; 1]).map_err(io)? != 0 || !unchanged(&f, path, before)? {
        return Err("staged production metadata changed during bounded reopen".into());
    }
    Ok(bytes)
}
fn write_exact(path: &Path, b: &[u8]) -> Result<String, String> {
    if b.len() > MAX_MANIFEST {
        return Err("production package metadata exceeds bound".into());
    }
    let mut f = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .map_err(io)?;
    for s in b.chunks(BLOCK) {
        crate::guard::check();
        f.write_all(s).map_err(io)?;
    }
    f.sync_all().map_err(io)?;
    drop(f);
    let actual = read_metadata(path, b.len())?;
    if actual != b {
        return Err("reopened production package metadata differs from intended bytes".into());
    }
    Ok(sha256_hex(&actual))
}
fn chunk(out: &mut Vec<u8>, tag: &[u8; 4], b: &[u8]) -> Result<(), String> {
    out.extend_from_slice(tag);
    out.extend_from_slice(
        &u32::try_from(b.len())
            .map_err(|_| "BWF chunk size overflow")?
            .to_le_bytes(),
    );
    out.extend_from_slice(b);
    if b.len() & 1 == 1 {
        out.push(0);
    }
    Ok(())
}
struct Row {
    physical: u32,
    recorder: u32,
    declared: Value,
    uid: Option<String>,
    origin_ref: Option<String>,
    path: String,
    label: String,
    bext: Vec<u8>,
    ixml: Vec<u8>,
    fmt: Vec<u8>,
    pcm_hash: String,
    wav_hash: String,
    wav_bytes: u64,
    clock: Option<native_pcm::Clock>,
    asset: String,
    track: String,
    clip: String,
}
fn selections(
    a: &Value,
    meta: &ixml::Meta,
    source: &wire::Recording,
    reference: u64,
    src_name: &str,
) -> Result<Vec<Row>, String> {
    let tracks = meta.report["tracks"]
        .as_array()
        .ok_or("channel expansion requires complete declared iXML TRACK_LIST")?;
    let args = a["channels"]
        .as_array()
        .filter(|v| !v.is_empty() && v.len() <= source.format.channels as usize)
        .ok_or("explicit physical channel selections required (1..native count)")?;
    let mut physicals = BTreeSet::new();
    let mut recorders = BTreeSet::new();
    let mut uids = BTreeSet::new();
    let mut origins = BTreeSet::new();
    let mut rows = Vec::new();
    for v in args {
        let p = v
            .as_object()
            .ok_or("each channel selection must declare physical and recorder indices")?;
        if p.keys().any(|k| {
            !matches!(
                k.as_str(),
                "interleave_index"
                    | "recorder_channel_index"
                    | "output_file_uid"
                    | "output_originator_reference"
            )
        }) {
            return Err("unknown field in explicit production channel selection".into());
        }
        let physical = v["interleave_index"]
            .as_u64()
            .filter(|i| (1..=u64::from(source.format.channels)).contains(i))
            .ok_or("invalid explicit physical interleave_index")? as u32;
        let recorder = v["recorder_channel_index"]
            .as_u64()
            .and_then(|n| u32::try_from(n).ok())
            .filter(|n| *n > 0)
            .ok_or("invalid explicit recorder_channel_index")?;
        if !physicals.insert(physical) || !recorders.insert(recorder) {
            return Err("duplicate selected physical or recorder channel index".into());
        }
        let declared = tracks
            .iter()
            .find(|x| x["interleave_index"] == physical)
            .ok_or("selected physical column absent in actual iXML")?;
        if declared["channel_index"] != recorder {
            return Err(
                "explicit recorder_channel_index disagrees with actual physical iXML mapping"
                    .into(),
            );
        }
        let uid = uid(v.get("output_file_uid"))?.map(str::to_owned);
        let origin_ref = origin_ref(v.get("output_originator_reference"))?.map(str::to_owned);
        if uid.as_ref().is_some_and(|x| !uids.insert(x.clone()))
            || origin_ref.as_ref().is_some_and(|x| {
                !origins.insert(x.trim_end().to_owned())
                    || x.trim_end() == source.bext.originator_reference.trim_end()
            })
        {
            return Err("derived per-channel UID/originator reference must be distinct from source and every other output".into());
        }
        // Never derive filenames from mic names, recorder index strings or
        // arbitrary iXML text. Keep physical ordinal and declared labels.
        let name = format!("channel-{physical:02}.wav");
        let path = format!("media/{name}");
        let label = match declared["name"].as_str().filter(|s| !s.trim().is_empty()) {
            Some(n) if n.len() <= 256 && !n.chars().any(char::is_control) => {
                format!("{n} [recorder {recorder}, physical {physical}]")
            }
            Some(_) => {
                return Err(
                    "declared recorder track name outside safe editable label profile".into(),
                );
            }
            None => format!("Unnamed input [recorder {recorder}, physical {physical}]"),
        };
        let bext =
            source
                .bext
                .derived_channel(reference, source.format.rate, origin_ref.as_deref())?;
        let xml = meta.clone().derived_channel(
            physical,
            reference,
            src_name,
            &name,
            uid.as_deref(),
            origin_ref.as_deref(),
        )?;
        let rate = source.format.rate;
        let mut fmt = Vec::new();
        fmt.extend_from_slice(&1u16.to_le_bytes());
        fmt.extend_from_slice(&1u16.to_le_bytes());
        fmt.extend_from_slice(&rate.to_le_bytes());
        fmt.extend_from_slice(&(rate * 3).to_le_bytes());
        fmt.extend_from_slice(&3u16.to_le_bytes());
        fmt.extend_from_slice(&24u16.to_le_bytes());
        rows.push(Row {
            physical,
            recorder,
            declared: declared.clone(),
            uid,
            origin_ref,
            path,
            label,
            bext,
            ixml: xml,
            fmt,
            pcm_hash: String::new(),
            wav_hash: String::new(),
            wav_bytes: 0,
            clock: None,
            asset: String::new(),
            track: String::new(),
            clip: String::new(),
        });
    }
    Ok(rows)
}
fn write_mono(
    snapshot: &Path,
    stage: &Path,
    src: &wire::Recording,
    crop: wire::Crop,
    rows: &mut [Row],
) -> Result<(), String> {
    let frame_bytes = src.format.align() as usize;
    let data_bytes = crop
        .count
        .checked_mul(3)
        .ok_or("mono PCM length overflow")?;
    let data32 = u32::try_from(data_bytes).map_err(|_| "derived mono exceeds RIFF32")?;
    let mut files = Vec::with_capacity(rows.len());
    let mut hashes = Vec::with_capacity(rows.len());
    for row in rows.iter() {
        let mut head = Vec::new();
        chunk(&mut head, b"bext", &row.bext)?;
        chunk(&mut head, b"fmt ", &row.fmt)?;
        if src.fact {
            chunk(
                &mut head,
                b"fact",
                &u32::try_from(crop.count)
                    .map_err(|_| "derived mono fact overflow")?
                    .to_le_bytes(),
            )?;
        }
        chunk(&mut head, b"iXML", &row.ixml)?;
        let riff = 4 + head.len() as u64 + 8 + data_bytes + (data_bytes & 1);
        let mut out = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(stage.join(&row.path))
            .map_err(io)?;
        out.write_all(b"RIFF").map_err(io)?;
        out.write_all(
            &u32::try_from(riff)
                .map_err(|_| "derived mono RIFF size overflow")?
                .to_le_bytes(),
        )
        .map_err(io)?;
        out.write_all(b"WAVE").map_err(io)?;
        out.write_all(&head).map_err(io)?;
        out.write_all(b"data").map_err(io)?;
        out.write_all(&data32.to_le_bytes()).map_err(io)?;
        files.push(out);
        hashes.push(Sha256::new());
    }
    // Internal immutable reviewed stage file. Exact sequential frames are
    // rehashed in source interleaved order while deinterleaving each column.
    let (mut input, snapshot_stamp) = guarded_input(snapshot)?;
    if snapshot_stamp.0 != src.bytes {
        return Err("reviewed production snapshot changed size".into());
    }
    let offset = src
        .data_offset
        .checked_add(
            crop.start
                .checked_mul(frame_bytes as u64)
                .ok_or("source native seek overflow")?,
        )
        .ok_or("source native seek overflow")?;
    input.seek(SeekFrom::Start(offset)).map_err(io)?;
    let mut hash = Sha256::new();
    crate::resource_limits::reserve(FRAME_BLOCK * (frame_bytes + 3) + 65536)?;
    let mut block = vec![0; FRAME_BLOCK * frame_bytes];
    let mut mono = vec![0; FRAME_BLOCK * 3];
    let mut left = crop.count;
    while left > 0 {
        crate::guard::check();
        let n = left.min(FRAME_BLOCK as u64) as usize;
        let b = &mut block[..n * frame_bytes];
        input.read_exact(b).map_err(io)?;
        hash.update(b);
        for (i, row) in rows.iter().enumerate() {
            let m = &mut mono[..n * 3];
            let at = (row.physical as usize - 1) * 3;
            for (frame, word) in b.chunks_exact(frame_bytes).zip(m.chunks_exact_mut(3)) {
                word.copy_from_slice(&frame[at..at + 3]);
            }
            hashes[i].update(m);
            files[i].write_all(m).map_err(io)?;
        }
        left -= n as u64;
    }
    if Some(hash.finish_hex()) != src.selected_hash || !unchanged(&input, snapshot, snapshot_stamp)?
    {
        return Err("reviewed interleaved native handle bytes changed during deinterleave".into());
    }
    for ((row, mut file), hash) in rows.iter_mut().zip(files).zip(hashes) {
        if data_bytes & 1 == 1 {
            file.write_all(&[0]).map_err(io)?;
        }
        file.sync_all().map_err(io)?;
        row.pcm_hash = hash.finish_hex();
    }
    Ok(())
}
fn verify_mono(
    stage: &Path,
    src: &wire::Recording,
    crop: wire::Crop,
    reference: u64,
    rows: &mut [Row],
) -> Result<(), String> {
    for row in rows.iter_mut() {
        crate::guard::check();
        let path = stage.join(&row.path);
        let out = wire::scan(&path, None)?;
        if out.format.channels != 1
            || out.format.rate != src.format.rate
            || out.format.raw != row.fmt
            || out.format.mask.is_some()
            || out.frames != crop.count
            || out.pcm_hash != row.pcm_hash
            || out.bext.reference != reference
            || out.bext.raw != row.bext
            || out.fact != src.fact
            || out.ixml.as_deref() != Some(row.ixml.as_slice())
            || !out.blocked.is_empty()
        {
            return Err(
                "reopened mono BWF differs from exact reviewed channel words or intended metadata"
                    .into(),
            );
        }
        let meta = read_meta(&out)?.ok_or("derived mono BWF lost actual iXML")?;
        let tracks = meta.report["tracks"]
            .as_array()
            .ok_or("derived mono iXML missing TRACK_LIST")?;
        if !meta.blocked.is_empty()
            || tracks.len() != 1
            || tracks[0]["channel_index"] != row.recorder
            || tracks[0]["interleave_index"] != 1
            || tracks[0]["name"] != row.declared["name"]
            || tracks[0]["function"] != row.declared["function"]
        {
            return Err("derived mono BWF recorder channel identity changed".into());
        }
        let clock = native_pcm::inspect_source(&path, out.bytes, &out.hash)?;
        if clock.rate != src.format.rate
            || clock.channels != 1
            || clock.bits != 24
            || clock.float
            || clock.frames != crop.count
        {
            return Err(
                "derived native PCM playback certificate differs from verified mono recording"
                    .into(),
            );
        }
        row.wav_hash = out.hash;
        row.wav_bytes = out.bytes;
        row.clock = Some(clock);
    }
    Ok(())
}
fn install_channel_asset(p: &mut Project, r: &Row, rate: u32, frames: u64) {
    let dur = frames as f64 / f64::from(rate);
    p.assets.insert(
        r.asset.clone(),
        Asset {
            id: r.asset.clone(),
            path: r.path.clone(),
            width: 0,
            height: 0,
            duration: dur,
            fps: 0.,
            origin: None,
            hash: None,
            kind: None,
            bin: None,
        },
    );
    p.editorial.pinned_media.insert(
        r.asset.clone(),
        Pin {
            sha256: r.wav_hash.clone(),
            bytes: r.wav_bytes,
            extension: "wav".into(),
            width: 0,
            height: 0,
            duration: dur,
            fps: 0.,
        },
    );
    p.deps.get_or_insert_with(Default::default).insert(
        r.path.clone(),
        DepRecord {
            kind: "audio".into(),
            rel_path: r.path.clone(),
            size: r.wav_bytes,
            sha256: r.wav_hash.clone(),
            hash_mode: "full".into(),
            status: "ok".into(),
            ..Default::default()
        },
    );
}
fn channel_clip(r: &Row, record: u64, record_count: u64, handle_before: u64, rate: u32) -> Clip {
    let mut props = crate::model::default_props();
    props.insert("audio_only".into(), Prop::new(1.));
    props.insert("opacity".into(), Prop::new(0.));
    let mut audio = Audio::default();
    audio.native_pcm_clock = r.clock.clone();
    Clip {
        id: r.clip.clone(),
        source: Source::Media {
            asset: r.asset.clone(),
        },
        start: record as f64 / 48000.,
        duration: record_count as f64 / 48000.,
        in_point: handle_before as f64 / f64::from(rate),
        speed: 1.,
        speed_curve: None,
        analytic_speed_curve: None,
        time_remap: None,
        speed_blend: Default::default(),
        props,
        effects: vec![],
        grade_graph: None,
        blend: "normal".into(),
        mask: None,
        time_mode: TimeMode::Normal,
        reverse_picture: None, native_vfr_timewarp: None,
        corners: None,
        audio,
        motion_blur: 0.,
        echo: None,
        motion_path: None,
        posterize_fps: 0.,
        text_fx: None,
        parent: None,
        inherit: Default::default(),
        name: Some(format!("recorder_{}_physical_{}", r.recorder, r.physical)),
        role: None,
        tags: vec![],
        transition_in: None,
    }
}
fn create_project(
    stage: &Path,
    rows: &mut [Row],
    rate: u32,
    record: u64,
    record_count: u64,
    handle_before: u64,
    frames: u64,
    fps: f64,
    w: u32,
    h: u32,
) -> Result<Project, String> {
    let mut p = Project::fresh();
    p.name = "Production sound channel expansion".into();
    p.width = w;
    p.height = h;
    p.fps = fps;
    p.base_dir = Some(stage.to_path_buf());
    for r in rows.iter_mut() {
        r.asset = p.gen_id("asset");
        r.track = p.gen_id("track");
        r.clip = p.gen_id("clip");
        install_channel_asset(&mut p, r, rate, frames);
        let clip = channel_clip(r, record, record_count, handle_before, rate);
        // Mic ISOs are not a mix recommendation. Solo wins over track mute
        // in Kimo, so selected individual channels can be auditioned safely.
        p.tracks.push(Track {
            id: r.track.clone(),
            name: r.label.clone(),
            clips: vec![Arc::new(clip)],
            locked: false,
            muted: true,
            solo: false,
        });
    }
    Ok(p)
}
fn verify_project(
    p: &Project,
    rows: &[Row],
    rate: u32,
    record: u64,
    count: u64,
    handle_before: u64,
    schema: u32,
) -> Result<(), String> {
    crate::guard::check_project(p, crate::guard::limits())?;
    crate::buildinfo::validate_project_schema(p, schema)?;
    if native_pcm::samples(p.duration(), 48000).map_err(|e| e.to_string())? != record + count
        || p.tracks.len() != rows.len()
        || p.assets.len() != rows.len()
    {
        return Err("reopened sound project extent or lane/source scope changed".into());
    }
    for (tr, r) in p.tracks.iter().zip(rows) {
        crate::media_pins::verify_asset(p, &r.asset)?;
        let c = tr.clips.first().ok_or("missing production mic clip")?;
        if tr.clips.len() != 1
            || !tr.muted
            || tr.solo
            || tr.locked
            || tr.id != r.track
            || tr.name != r.label
            || c.id != r.clip
            || !matches!(&c.source,Source::Media{asset}if asset==&r.asset)
            || p.assets[&r.asset].path != r.path
            || c.audio.mute
            || c.audio.volume.base != 1.
            || c.audio.native_pcm_clock != r.clock
            || native_pcm::samples(c.start, 48000).map_err(|e| e.to_string())? != record
            || native_pcm::samples(c.duration, 48000).map_err(|e| e.to_string())? != count
            || native_pcm::samples(c.in_point, rate).map_err(|e| e.to_string())? != handle_before
        {
            return Err(
                "reopened production sound project changed native edit/clock/mic lane mapping"
                    .into(),
            );
        }
    }
    Ok(())
}
fn date(v: &str) -> bool {
    let b = v.as_bytes();
    if b.len() != 10
        || b[4] != b'-'
        || b[7] != b'-'
        || !b
            .iter()
            .enumerate()
            .all(|(i, c)| i == 4 || i == 7 || c.is_ascii_digit())
    {
        return false;
    }
    let y = v[..4].parse::<u32>().unwrap_or(0);
    let m = v[5..7].parse::<u32>().unwrap_or(0);
    let d = v[8..].parse::<u32>().unwrap_or(0);
    let days = match m {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if y % 4 == 0 && (y % 100 != 0 || y % 400 == 0) => 29,
        2 => 28,
        _ => 0,
    };
    y > 0 && d > 0 && d <= days
}
fn dimension(a: &Value, k: &str, default: u32) -> Result<u32, String> {
    match a.get(k) {
        None => Ok(default),
        Some(v) => v
            .as_u64()
            .filter(|v| (16..=16384).contains(v))
            .map(|v| v as u32)
            .ok_or_else(|| format!("invalid blank sound canvas {k}")),
    }
}
fn expand(ss: &mut Session, a: &Value) -> Result<Value, String> {
    use crate::ext::verified_project_package as publish;
    let args = a
        .as_object()
        .ok_or("production channel expansion arguments must be object")?;
    if args.keys().any(|k| {
        !matches!(
            k.as_str(),
            "source_path"
                | "expected_sha256"
                | "dest_dir"
                | "channels"
                | "start_sample"
                | "sample_frames"
                | "handle_before"
                | "handle_after"
                | "record_day"
                | "record_zero_bwf_sample"
                | "picture_rate_num"
                | "picture_rate_den"
                | "canvas_width"
                | "canvas_height"
        )
    }) {
        return Err(
            "unknown production channel expansion argument; destination is create-only".into(),
        );
    }
    let input = str_arg(a, "source_path")?;
    let resolved = ss.project.resolve(input);
    let source = Path::new(&resolved);
    let source_name = source
        .file_name()
        .and_then(|v| v.to_str())
        .filter(|s| !s.is_empty() && s.len() <= 1024 && !s.chars().any(char::is_control))
        .ok_or("original recording filename not valid bounded UTF-8")?;
    let expected = identity(a.get("expected_sha256"), true)?
        .ok_or("reviewed full recording SHA256 required")?;
    let dest = publish::destination(str_arg(a, "dest_dir")?)?;
    let start = exact(a.get("start_sample"), "start_sample")?;
    let count = exact(a.get("sample_frames"), "sample_frames")?;
    let before = exact(a.get("handle_before"), "handle_before")?;
    let after = exact(a.get("handle_after"), "handle_after")?;
    let record_zero = exact(a.get("record_zero_bwf_sample"), "record_zero_bwf_sample")?;
    let day = str_arg(a, "record_day")?;
    if !date(day) {
        return Err("record_day must be exact valid YYYY-MM-DD".into());
    }
    let first = start
        .checked_sub(before)
        .ok_or("insufficient native source handle before selection")?;
    let last = start
        .checked_add(count)
        .and_then(|n| n.checked_add(after))
        .ok_or("production selection extent overflow")?;
    let crop = wire::Crop {
        start: first,
        count: last - first,
    };
    if count == 0 || crop.count == 0 || crop.count > MAX_EXTRACT_SECONDS * 96000 {
        return Err("empty or oversized native channel selection".into());
    }
    let n = a["picture_rate_num"]
        .as_u64()
        .filter(|v| (1..=120000).contains(v))
        .ok_or("explicit picture_rate_num required")?;
    let d = a["picture_rate_den"]
        .as_u64()
        .filter(|v| (1..=1001).contains(v))
        .ok_or("explicit picture_rate_den required")?;
    let fps = n as f64 / d as f64;
    let picture = craft_timeline::time::FrameRate::from_f64(fps);
    if picture.as_f64() != fps || !(1.0..=120.).contains(&fps) {
        return Err(
            "blank picture working rate must be exact supported rational 1..120 fps".into(),
        );
    }
    let (w, h) = (
        dimension(a, "canvas_width", 1920)?,
        dimension(a, "canvas_height", 1080)?,
    );
    let mut stage = Stage::new(dest.parent().ok_or("missing production package parent")?)?;
    let snapshot = stage.0.join("original.wav");
    let size = copy_hash(source, Some(&snapshot), expected, None)?;
    let r = wire::scan(&snapshot, Some(crop))?;
    confirm(&r, Some(expected))?;
    if !r.blocked.is_empty() {
        return Err(format!(
            "unsafe BWF channel expansion metadata: {}",
            r.blocked.join("; ")
        ));
    }
    if r.format.channels < 2 {
        return Err(
            "production channel expansion requires native polyphonic BWF (2..8 channels)".into(),
        );
    }
    if r.bext.date != day {
        return Err(
            "reviewed record_day differs from actual BWF origination date; no inferred rollover"
                .into(),
        );
    }
    if record_zero >= wire::day(r.format.rate) {
        return Err("record-zero native reference outside declared same day".into());
    }
    if last > r.frames || crop.count > MAX_EXTRACT_SECONDS * u64::from(r.format.rate) {
        return Err(
            "native channel range or handles outside actual source/120-second profile".into(),
        );
    }
    let extract_ref = r
        .bext
        .reference
        .checked_add(first)
        .filter(|v| *v < wire::day(r.format.rate))
        .ok_or("derived BWF reference crosses recorder day")?;
    if r.bext
        .reference
        .checked_add(last)
        .is_none_or(|v| v > wire::day(r.format.rate))
    {
        return Err("native selected handles cross recorder day; refuse ambiguous rollover".into());
    }
    let native_record = r
        .bext
        .reference
        .checked_add(start)
        .and_then(|v| v.checked_sub(record_zero))
        .ok_or("selected production sound precedes reviewed record zero")?;
    let ratio = u64::from(r.format.rate) / 48000;
    if native_record % ratio != 0 || count % ratio != 0 {
        return Err(
            "production source placement/duration not exact on 48000 Hz record sample lattice"
                .into(),
        );
    }
    if ratio == 2 && (before < 128 || after < 128) {
        return Err("96 kHz production expansion requires at least 128 real native FIR handles on both sides".into());
    }
    let record = native_record / ratio;
    let record_count = count / ratio;
    let end = record
        .checked_add(record_count)
        .ok_or("production record extent overflow")?;
    if end > MAX_PROJECT_SECONDS * 48000
        || end > (crate::guard::limits().max_duration_s * 48000.) as u64
        || end.saturating_mul(2) > crate::guard::effective_limits().max_samples
    {
        return Err("production channel expansion exceeds bounded 300-second editable record timeline/session sample limit".into());
    }
    let m = read_meta(&r)?
        .ok_or("production channel expansion requires actual complete iXML TRACK_LIST")?;
    if !m.blocked.is_empty() {
        return Err(format!(
            "unsafe iXML channel expansion metadata: {}",
            m.blocked.join("; ")
        ));
    }
    let mut rows = selections(a, &m, &r, extract_ref, source_name)?;
    let words = crop
        .count
        .checked_mul(rows.len() as u64)
        .ok_or("derived channel sample budget overflow")?;
    if words > crate::guard::effective_limits().max_samples
        || size
            .saturating_add(words.saturating_mul(3))
            .saturating_add(16 << 20)
            > MAX_PACKAGE_BYTES
    {
        return Err("production channel expansion exceeds package or native sample budget".into());
    }
    let media = stage.0.join("media");
    fs::create_dir(&media).map_err(io)?;
    write_mono(&snapshot, &stage.0, &r, crop, &mut rows)?;
    verify_mono(&stage.0, &r, crop, extract_ref, &mut rows)?;
    let p = create_project(
        &stage.0,
        &mut rows,
        r.format.rate,
        record,
        record_count,
        before,
        crop.count,
        fps,
        w,
        h,
    )?;
    let schema = crate::buildinfo::project_schema_version(&p);
    verify_project(
        &p,
        &rows,
        r.format.rate,
        record,
        record_count,
        before,
        schema,
    )?;
    #[derive(serde::Serialize)]
    struct Saved<'a> {
        kimo: Option<Value>,
        #[serde(flatten)]
        project: &'a Project,
    }
    let stored = serde_json::to_vec_pretty(&Saved {
        kimo: crate::buildinfo::saved_block_version(&mut None, schema),
        project: &p,
    })
    .map_err(|e| e.to_string())?;
    let path = stage.0.join("sound.kimo");
    let project_hash = write_exact(&path, &stored)?;
    let actual = read_metadata(&path, stored.len())?;
    if sha256_hex(&actual) != project_hash {
        return Err("staged production project changed before reopen".into());
    }
    let mut reopened: Project = serde_json::from_slice(&actual).map_err(|e| e.to_string())?;
    reopened.base_dir = Some(stage.0.clone());
    verify_project(
        &reopened,
        &rows,
        r.format.rate,
        record,
        record_count,
        before,
        schema,
    )?;
    let channels=rows.iter().map(|q|json!({
        "source_interleave_index":q.physical,"source_recorder_channel_index":q.recorder,"declared_source_track":q.declared,
        "derived_interleave_index":1,"derived_recorder_channel_index":q.recorder,"output_file_uid":q.uid,"output_originator_reference":q.origin_ref,
        "wav":q.path,"wav_bytes":q.wav_bytes,"wav_sha256":q.wav_hash,"native_pcm_sha256":q.pcm_hash,"sample_frames":crop.count,
        "derived_time_reference_native_samples":extract_ref,"asset_id":q.asset,"track_id":q.track,"clip_id":q.clip,
        "track_name":q.label,"initial_track_muted":true,"clip_source_in_native_sample":before,
        "clip_source_out_exclusive_native_sample":before+count,"record_start_sample":record,"record_out_exclusive_sample":end,
    })).collect::<Vec<_>>();
    let manifest = json!({
        "schema":"kimo.verified-production-sound-expansion.1","source_original_filename":source_name,
        "source_bwf":"original.wav","source_file_sha256":r.hash,"source_file_bytes":r.bytes,
        "source_native_interleaved_pcm_sha256":r.pcm_hash,"selected_interleaved_handle_pcm_sha256":r.selected_hash,
        "source_metadata":report(&r,Some(&m)),"native_rate":r.format.rate,"record_rate":48000,
        "record_day":day,"reviewed_record_zero_native_sample":record_zero,"record_start_sample":record,"record_out_exclusive_sample":end,
        "selected_source_in_native_sample":start,"selected_source_out_exclusive_native_sample":start+count,
        "extracted_source_in_native_sample":first,"extracted_source_out_exclusive_native_sample":last,
        "handle_before_native_samples":before,"handle_after_native_samples":after,"derived_bwf_time_reference":extract_ref,
        "picture_working_rate_num":picture.num,"picture_working_rate_den":picture.den,"canvas":{"width":w,"height":h,"note":"blank editorial canvas, not source picture metadata"},
        "project":"sound.kimo","project_sha256":project_hash,"project_schema_version":schema,"channels":channels,
        "identity_policy":"preserve authoritative source recorder mapping and immediate parent lineage; no original UMID/loudness or file UID reused; optional caller-allocated derived file IDs only",
        "clock_policy":"same-day caller-reviewed record-zero anchor; no inferred camera/audio sync, timecode rate conversion, pull, drift correction, or sample rounding",
        "mix_policy":"all independent mic tracks initially muted, solo or unmute explicitly; no assumed mic summation",
    });
    let manifest_bytes = serde_json::to_vec_pretty(&manifest).map_err(|e| e.to_string())?;
    let manifest_hash = write_exact(&stage.0.join("sound-map.json"), &manifest_bytes)?;
    copy_hash(source, None, expected, Some(size))?;
    copy_hash(&snapshot, None, expected, Some(size))?;
    // The pinned package paths were verified after actual project reopen.
    // Recheck every derived file using strict native bytes before publication
    // even though all tracks begin muted.
    for row in &rows {
        let clock =
            native_pcm::inspect_source(&stage.0.join(&row.path), row.wav_bytes, &row.wav_hash)?;
        if Some(&clock) != row.clock.as_ref() {
            return Err("derived mic changed before atomic publication".into());
        }
    }
    publish::sync_dir(&media)?;
    publish::sync_dir(&stage.0)?;
    crate::guard::check();
    publish::publish(&stage.0, &dest)?;
    stage.1 = true;
    Ok(crate::buildinfo::stamp(
        json!({"directory":dest,"project":dest.join("sound.kimo"),"manifest":dest.join("sound-map.json"),
        "manifest_sha256":manifest_hash,"project_sha256":project_hash,"source_file_sha256":r.hash,"native_rate":r.format.rate,"record_rate":48000,
        "record_start_sample":record,"record_out_exclusive_sample":end,"selected_source_in_native_sample":start,
        "selected_source_out_exclusive_native_sample":start+count,"extracted_source_in_native_sample":first,"extracted_source_out_exclusive_native_sample":last,
        "native_pcm_words_verified":words,"channel_count":rows.len(),"channels":channels,"all_tracks_initially_muted":true,
        "original_bwf_byte_exact":true,"project_changed":false,"source_pcm_transcoded":false,"relative_pinned_channels":true}),
    ))
}
pub(super) fn command() -> Command {
    let native_count = json!({"oneOf":[{"type":"integer","minimum":0,"maximum":8294400000u64},{"type":"string","pattern":"^[0-9]{1,10}$"}]});
    let mut schema = obj(
        vec![
            (
                "source_path",
                s("reviewed production polyphonic BWF .wav or RF64"),
            ),
            ("expected_sha256", s("complete reviewed source SHA256")),
            (
                "dest_dir",
                s("new absolute local portable package destination; no replacement"),
            ),
            (
                "channels",
                json!({"type":"array","minItems":1,"maxItems":8,"items":{"type":"object","additionalProperties":false,"required":["interleave_index","recorder_channel_index"],"properties":{"interleave_index":{"type":"integer","minimum":1,"maximum":8,"description":"one-based actual physical sample column"},"recorder_channel_index":{"type":"integer","minimum":1,"description":"expected actual iXML recorder input identity (not assumed column)"},"output_file_uid":{"type":"string"},"output_originator_reference":{"type":"string"}}}}),
            ),
            ("start_sample", native_count.clone()),
            ("sample_frames", native_count.clone()),
            ("handle_before", native_count.clone()),
            ("handle_after", native_count.clone()),
            (
                "record_day",
                s("reviewed same-day anchor YYYY-MM-DD matches actual BWF origination date"),
            ),
            ("record_zero_bwf_sample", native_count),
            (
                "picture_rate_num",
                json!({"type":"integer","minimum":1,"maximum":120000}),
            ),
            (
                "picture_rate_den",
                json!({"type":"integer","minimum":1,"maximum":1001}),
            ),
            (
                "canvas_width",
                json!({"type":"integer","minimum":16,"maximum":16384,"default":1920}),
            ),
            (
                "canvas_height",
                json!({"type":"integer","minimum":16,"maximum":16384,"default":1080}),
            ),
        ],
        &[
            "source_path",
            "expected_sha256",
            "dest_dir",
            "channels",
            "start_sample",
            "sample_frames",
            "handle_before",
            "handle_after",
            "record_day",
            "record_zero_bwf_sample",
            "picture_rate_num",
            "picture_rate_den",
        ],
    );
    schema["additionalProperties"] = json!(false);
    Command {
        name: "expand_production_bwf_channels",
        mutates: false,
        description: "Expand reviewed native production BWF microphone columns into a portable editable sound project. Uses actual complete iXML recorder/physical track map, exact selected PCM24 samples and raw native handles at 48/96 kHz, caller-reviewed same-day BWF record-zero anchor and exact 48k record placement. Separate mono BWFs preserve declared recorder labels/time-reference and lineage, relative media pins and verified native source phase. All tracks initially muted; no inferred camera sync or automatic mix. Original BWF copied byte-exact into new atomic create-only package, no live project change.",
        schema,
        run: expand,
    }
}
