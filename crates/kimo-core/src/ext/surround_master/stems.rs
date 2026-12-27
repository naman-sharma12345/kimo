//! Atomic, same-clock post-fader taps from the existing surround graph.
//! Archive members use generated safe names; only the JSON manifest carries
//! arbitrary authored bus IDs. WAVE float taps preserve every bus f32 bit.
use super::bus::Bus;
use crate::audio::surround_graph::{Graph, Submix};
use serde_json::{json, Value};
use std::{
    collections::BTreeSet,
    fs::File,
    io::{self, BufWriter, Cursor, Read, Seek, SeekFrom},
    ops::Range,
    path::Path,
};

const DAY: u64 = 48000 * 86400;
pub(super) const ORDER: [&str; 6] = ["FL", "FR", "FC", "LFE", "SL", "SR"];

pub(super) struct Request {
    buses: Vec<String>,
    pub master_input: bool,
    pub include_master: bool,
    pub time_reference: u64,
    max_archive_bytes: Option<u64>,
}
impl Request {
    pub fn parse(a: &Value, g: &Graph, first: u64) -> Result<Self, String> {
        let boolean = |name: &str, default: bool| {
            a.get(name).map_or(Ok(default), |v| {
                v.as_bool().ok_or_else(|| format!("{name} must be boolean"))
            })
        };
        let buses: Vec<String> = match a.get("buses") {
            None => vec![],
            Some(v) => serde_json::from_value(v.clone())
                .map_err(|_| "buses must be an array of named submix IDs")?,
        };
        let mut seen = BTreeSet::new();
        for id in &buses {
            if !seen.insert(id) || !g.buses.iter().any(|b| b.id == *id) {
                return Err(format!("unknown or duplicate stem bus '{id}'"));
            }
        }
        if buses.len() > 16 {
            return Err("at most 16 submix stem taps".into());
        }
        let master_input = boolean("master_input", false)?;
        let include_master = boolean("include_master", true)?;
        if buses.is_empty() && !master_input {
            return Err("choose named buses or master_input:true for a stem package".into());
        }
        if !include_master && (a.get("delivery").is_some() || a.get("output_gain_db").is_some()) {
            return Err(
                "delivery and output_gain_db apply only when include_master is true".into(),
            );
        }
        let origin = a.get("timeline_origin_samples").map_or(Ok(0), |v| {
            v.as_u64()
                .or_else(|| v.as_str().and_then(|s| s.parse::<u64>().ok()))
                .ok_or("timeline_origin_samples must be a nonnegative integer or decimal string")
        })?;
        let time_reference=origin.checked_add(first).filter(|v|*v<DAY)
            .ok_or("first BWF time-reference sample must be within one 48 kHz timeline day (no silent wrap)")?;
        let max_archive_bytes = a
            .get("max_archive_bytes")
            .map(|v| {
                v.as_u64()
                    .or_else(|| v.as_str().and_then(|s| s.parse::<u64>().ok()))
                    .filter(|n| *n > 0)
                    .ok_or("max_archive_bytes must be a positive integer or decimal string")
            })
            .transpose()?;
        Ok(Self {
            buses,
            master_input,
            include_master,
            time_reference,
            max_archive_bytes,
        })
    }
    fn check_cap(&self, need: u64) -> Result<(), String> {
        if self.max_archive_bytes.is_some_and(|cap| need > cap) {
            return Err(format!(
                "stem archive exceeds max_archive_bytes: at least {need} bytes, cap {}",
                self.max_archive_bytes.unwrap()
            ));
        }
        Ok(())
    }
    fn minimum_archive_bytes(&self, frames: u64) -> Result<u64, String> {
        let wave_bytes = |float: bool| -> Result<u64, String> {
            let (head, _) = wave_header(frames, float, self.time_reference)?;
            frames
                .checked_mul(if float { 24 } else { 18 })
                .and_then(|n| n.checked_add(head.len() as u64))
                .ok_or("stem archive size overflow".into())
        };
        let float_taps = (self.buses.len() + self.master_input as usize) as u64;
        let float_bytes = tar_member_size(wave_bytes(true)?)?
            .checked_mul(float_taps)
            .ok_or("stem archive size overflow")?;
        let master_bytes = if self.include_master {
            tar_member_size(wave_bytes(false)?)?
        } else {
            0
        };
        // At least one nonempty manifest member (512 header + 512 data)
        // and the two final TAR record blocks. Actual JSON checked at append.
        float_bytes
            .checked_add(master_bytes)
            .and_then(|n| n.checked_add(2048))
            .ok_or("stem archive size overflow".into())
    }
    fn stem_name(&self, id: &str) -> Option<String> {
        self.buses
            .iter()
            .position(|b| b == id)
            .map(|i| format!("stem-{:02}.wav", i + 1))
    }
}

fn tar_member_size(bytes: u64) -> Result<u64, String> {
    bytes
        .div_ceil(512)
        .checked_add(1)
        .and_then(|n| n.checked_mul(512))
        .ok_or("stem TAR record size overflow".into())
}

/// Current free bytes available to this caller, not total volume capacity.
/// A failure to query is not a false "disk full"; writes still fail closed.
#[cfg(unix)]
pub(super) fn available_bytes(dir: &Path) -> Option<u64> {
    use std::{ffi::CString, os::unix::ffi::OsStrExt};
    let path = CString::new(dir.as_os_str().as_bytes()).ok()?;
    let mut stat = std::mem::MaybeUninit::<libc::statvfs>::uninit();
    // SAFETY: valid NUL-terminated directory path and writable statvfs storage.
    if unsafe { libc::statvfs(path.as_ptr(), stat.as_mut_ptr()) } != 0 {
        return None;
    }
    let stat = unsafe { stat.assume_init() };
    let unit = if stat.f_frsize > 0 {
        stat.f_frsize
    } else {
        stat.f_bsize
    };
    Some((stat.f_bavail as u64).saturating_mul(unit as u64))
}
#[cfg(windows)]
pub(super) fn available_bytes(dir: &Path) -> Option<u64> {
    use std::os::windows::ffi::OsStrExt;
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetDiskFreeSpaceExW(
            directory: *const u16,
            available: *mut u64,
            total: *mut u64,
            free: *mut u64,
        ) -> i32;
    }
    let dir = std::fs::canonicalize(dir).ok()?;
    let mut wide: Vec<u16> = dir.as_os_str().encode_wide().collect();
    // A directory including UNC paths requires a trailing backslash.
    if wide.last() != Some(&(b'\\' as u16)) {
        wide.push(b'\\' as u16);
    }
    wide.push(0);
    let mut available = 0u64;
    // SAFETY: NUL-terminated UTF-16 path, valid ULARGE_INTEGER output, optional
    // unused outputs null. Caller-available bytes include per-user quota.
    let ok = unsafe {
        GetDiskFreeSpaceExW(
            wide.as_ptr(),
            &mut available,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        )
    };
    (ok != 0).then_some(available)
}
#[cfg(not(any(unix, windows)))]
pub(super) fn available_bytes(_: &Path) -> Option<u64> {
    None
}

// WAVEFORMATEXTENSIBLE, 5.1(side), optional RF64 sizes and bext version
// zero time-reference field. Float WAVE is not implied to be the integer
// BWF exchange profile; its BWF-compatible time-reference is intentional.
pub(super) fn wave_header(frames: u64, float: bool, reference: u64) -> Result<(Vec<u8>, bool), String> {
    let label = if float {
        &b"Kimo 5.1 float bus tap"[..]
    } else {
        &b"Kimo 5.1 PCM24 reference master"[..]
    };
    wave_header_label(frames, float, reference, label)
}
pub(super) fn float_master_header(frames: u64, reference: u64) -> Result<(Vec<u8>, bool), String> {
    wave_header_label(frames, true, reference, b"Kimo 5.1 float programme master")
}
fn wave_header_label(frames: u64, float: bool, reference: u64, label: &[u8]) -> Result<(Vec<u8>, bool), String> {
    let bits = if float { 32u16 } else { 24 };
    let align = 6 * bits / 8;
    let data = frames
        .checked_mul(align as u64)
        .ok_or("stem byte count overflow")?;
    // Legacy extensible 68-byte header, bext chunk (8+602), fact for float.
    let normal = 68u64 + 610 + if float { 12 } else { 0 };
    let riff = data
        .checked_add(normal - 8)
        .ok_or("stem RIFF size overflow")?;
    let large = riff > u32::MAX as u64;
    let mut out = Vec::with_capacity((normal + if large { 36 } else { 0 }) as usize);
    out.extend(if large { b"RF64" } else { b"RIFF" });
    out.extend((if large { u32::MAX } else { riff as u32 }).to_le_bytes());
    out.extend(b"WAVE");
    if large {
        out.extend(b"ds64");
        out.extend(28u32.to_le_bytes());
        out.extend(
            riff.checked_add(36)
                .ok_or("stem RF64 size overflow")?
                .to_le_bytes(),
        );
        out.extend(data.to_le_bytes());
        out.extend(frames.to_le_bytes());
        out.extend(0u32.to_le_bytes());
    }
    out.extend(b"bext");
    out.extend(602u32.to_le_bytes());
    let mut bext = [0u8; 602];
    bext[..label.len()].copy_from_slice(label);
    bext[256..260].copy_from_slice(b"Kimo");
    // Origination dates and material IDs are not invented. TimeReference
    // low/high words are a single LE u64 at byte 338, BWF version zero.
    bext[338..346].copy_from_slice(&reference.to_le_bytes());
    out.extend(bext);
    out.extend(b"fmt ");
    out.extend(40u32.to_le_bytes());
    for n in [0xfffeu16, 6] {
        out.extend(n.to_le_bytes());
    }
    out.extend(48000u32.to_le_bytes());
    out.extend((48000u32 * align as u32).to_le_bytes());
    for n in [align, bits, 22, bits] {
        out.extend(n.to_le_bytes());
    }
    out.extend(0x60fu32.to_le_bytes());
    // KSDATAFORMAT_SUBTYPE_IEEE_FLOAT (3) or PCM (1).
    out.extend([
        if float { 3 } else { 1 },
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
    ]);
    if float {
        out.extend(b"fact");
        out.extend(4u32.to_le_bytes());
        out.extend(
            (if frames > u32::MAX as u64 {
                u32::MAX
            } else {
                frames as u32
            })
            .to_le_bytes(),
        );
    }
    out.extend(b"data");
    out.extend((if large { u32::MAX } else { data as u32 }).to_le_bytes());
    debug_assert_eq!(out.len() as u64, normal + if large { 36 } else { 0 });
    Ok((out, large))
}

// tar::Builder::append requires the caller to deliver exactly header.size
// bytes. Constrain the read and reject an early EOF (archive must not silently
// publish a malformed/truncated member); check cancellation while copying.
struct Exact<R> {
    inner: R,
    left: u64,
}
impl<R: Read> Read for Exact<R> {
    fn read(&mut self, b: &mut [u8]) -> io::Result<usize> {
        crate::guard::check();
        let n = self.left.min(b.len() as u64) as usize;
        if n == 0 {
            return Ok(0);
        }
        let got = self.inner.read(&mut b[..n])?;
        if got == 0 {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "stem archive source ended early",
            ));
        }
        self.left -= got as u64;
        Ok(got)
    }
}

pub(super) struct Package<'a> {
    req: &'a Request,
    range: Range<u64>,
    frames: u64,
    tar: tar::Builder<BufWriter<File>>,
    members: Vec<Value>,
    written: u64,
}
impl<'a> Package<'a> {
    pub fn new(req: &'a Request, path: &Path, range: Range<u64>) -> Result<Self, String> {
        let frames = range
            .end
            .checked_sub(range.start)
            .filter(|n| *n > 0)
            .ok_or("empty package range")?;
        let minimum = req.minimum_archive_bytes(frames)?;
        req.check_cap(minimum)?;
        let dir = path
            .parent()
            .ok_or("missing stem archive staging directory")?;
        if let Some(free) = available_bytes(dir) {
            if free < minimum {
                return Err(format!("disk_space_low: stem archive alone needs at least {minimum} bytes but only {free} bytes are available (DSP spools need additional disk)"));
            }
        }
        crate::audio::reserve_audio(128 * 1024).map_err(|e| e.to_string())?;
        let writer =
            BufWriter::with_capacity(128 * 1024, File::create(path).map_err(|e| e.to_string())?);
        Ok(Self {
            req,
            range,
            frames,
            tar: tar::Builder::new(writer),
            members: vec![],
            written: 0,
        })
    }
    fn append(&mut self, name: &str, len: u64, r: impl Read) -> Result<(), String> {
        let after = self
            .written
            .checked_add(tar_member_size(len)?)
            .ok_or("stem archive byte count overflow")?;
        self.req.check_cap(
            after
                .checked_add(1024)
                .ok_or("stem archive byte count overflow")?,
        )?;
        let mut h = tar::Header::new_gnu();
        h.set_path(name).map_err(|e| e.to_string())?;
        h.set_size(len);
        h.set_mode(0o600);
        h.set_uid(0);
        h.set_gid(0);
        h.set_mtime(0);
        h.set_entry_type(tar::EntryType::Regular);
        h.set_cksum();
        self.tar
            .append(
                &h,
                Exact {
                    inner: r,
                    left: len,
                },
            )
            .map_err(|e| format!("append stem '{name}': {e}"))?;
        self.written = after;
        Ok(())
    }
    fn float(&mut self, name: &str, b: &Bus, meta: Value) -> Result<(), String> {
        let (head, large) = wave_header(self.frames, true, self.req.time_reference)?;
        let (size, raw) = b.float_range(self.range.clone())?;
        let len = (head.len() as u64)
            .checked_add(size)
            .ok_or("stem file length overflow")?;
        self.append(name, len, Cursor::new(head).chain(raw))?;
        let mut item = json!({"file":name,"encoding":"float32","container":if large{"RF64"}else{"WAVE"},
            "sample_frames":self.frames,"time_reference_samples":self.req.time_reference});
        item["tap"] = meta;
        self.members.push(item);
        Ok(())
    }
    pub fn submix(&mut self, b: &Submix, signal: &Bus) -> Result<(), String> {
        if let Some(name) = self.req.stem_name(&b.id) {
            // Manifest describes topology and the presence of automation;
            // never clone thousands of authoring keys per send into both
            // archive and tool response. Exact curves stay in the project.
            let sends:Vec<Value>=b.sends.iter().map(|s|json!({
                "bus":s.bus,"base_gain_db":s.gain.db,"gain_automation_keys":s.gain.keys.len()
            })).collect();
            self.float(
                &name,
                signal,
                json!({"kind":"post_fader_submix","bus_id":b.id,
                "detector_only":b.detector_only,"muted":b.stage.mute,
                "destination":if b.detector_only{None}else{Some(&b.bus)},"sends":sends}),
            )?;
        }
        Ok(())
    }
    pub fn master_input(&mut self, b: &Bus) -> Result<(), String> {
        if self.req.master_input {
            self.float("master-input.wav", b, json!({"kind":"pre_master_sum"}))?;
        }
        Ok(())
    }
    pub fn master(&mut self, path: &Path, large: bool, metadata: Value) -> Result<(), String> {
        // finish_delivery wrote the existing exact PCM24 header/bytes. Add
        // the BWF time-reference chunk as a new header, without re-encoding.
        let before = if large { 104u64 } else { 68 };
        let mut f = File::open(path).map_err(|e| e.to_string())?;
        let bytes = self.frames.checked_mul(18).ok_or("master bytes overflow")?;
        if f.metadata().map_err(|e| e.to_string())?.len()
            != before
                .checked_add(bytes)
                .ok_or("master byte length overflow")?
        {
            return Err("completed master sample count differs from stem package clock".into());
        }
        f.seek(SeekFrom::Start(before)).map_err(|e| e.to_string())?;
        let (head, rf64) = wave_header(self.frames, false, self.req.time_reference)?;
        let len = (head.len() as u64)
            .checked_add(bytes)
            .ok_or("master file length overflow")?;
        self.append("master.wav", len, Cursor::new(head).chain(f.take(bytes)))?;
        self.members.push(
            json!({"file":"master.wav","encoding":"pcm24","container":if rf64{"RF64"}else{"WAVE"},
            "sample_frames":self.frames,"time_reference_samples":self.req.time_reference,
            "tap":{"kind":"final_master"},"master_report":metadata}),
        );
        Ok(())
    }
    pub fn finish(
        mut self,
        start_frame: usize,
        end_frame: usize,
        start_sample: u64,
        unrouted: &[&str],
        native_conform: Option<Value>,
    ) -> Result<(Value, u64), String> {
        let expected = self.req.buses.len()
            + self.req.master_input as usize
            + self.req.include_master as usize;
        if self.members.len() != expected {
            return Err("stem package did not materialize every requested tap".into());
        }
        // Named members are taps, not a promise that selecting arbitrary
        // buses plus sends and keys reconstructs the master.
        self.members
            .sort_by(|a, b| a["file"].as_str().cmp(&b["file"].as_str()));
        let mut manifest = json!({"format":"kimo_surround_stems_v1","sample_rate":48000,
            "channel_order":ORDER,"start_frame":start_frame,"end_frame":end_frame,
            "start_sample":start_sample,"sample_frames":self.frames,"time_reference_samples":self.req.time_reference,
            "unrouted_media_track_ids":unrouted,"members":std::mem::take(&mut self.members),
            "semantics":"post-fader taps may overlap via routing/sends; detector-only keys are not audible; taps are before master processing/normalization and are not necessarily additive"});
        if let Some(report) = native_conform {
            manifest["native_rate_conform"] = report;
        }
        let bytes = serde_json::to_vec_pretty(&manifest).map_err(|e| e.to_string())?;
        self.append("manifest.json", bytes.len() as u64, Cursor::new(bytes))?;
        let mut writer = self
            .tar
            .into_inner()
            .map_err(|e| format!("finish stem archive: {e}"))?;
        use std::io::Write;
        writer.flush().map_err(|e| e.to_string())?;
        writer.get_ref().sync_all().map_err(|e| e.to_string())?;
        let expected = self
            .written
            .checked_add(1024)
            .ok_or("stem archive byte count overflow")?;
        let archive_bytes = writer
            .get_ref()
            .metadata()
            .map_err(|e| e.to_string())?
            .len();
        if archive_bytes != expected {
            return Err("stem archive byte count differs from checked TAR records".into());
        }
        self.req.check_cap(archive_bytes)?;
        Ok((manifest, archive_bytes))
    }
}

#[cfg(test)]
mod tests {
    use super::super::bus::IDENTITY;
    use super::*;
    fn chunk<'a>(wav: &'a [u8], name: &[u8; 4]) -> &'a [u8] {
        let mut pos = 12;
        while pos + 8 <= wav.len() {
            let n = u32::from_le_bytes(wav[pos + 4..pos + 8].try_into().unwrap()) as usize;
            if &wav[pos..pos + 4] == name {
                return &wav[pos + 8..pos + 8 + n];
            }
            pos += 8 + n + (n & 1);
        }
        panic!("missing WAVE chunk");
    }
    #[test]
    fn actual_tar_contains_exact_unclipped_float_stems_and_pcm24_reference() {
        let d = std::env::temp_dir().join(format!("kimo-real-stem-package-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let graph: Graph =
            serde_json::from_value(json!({"routes":[],"buses":[{"id":"../unsafe/voice"}]}))
                .unwrap();
        let r = Request::parse(
            &json!({"buses":["../unsafe/voice"],"master_input":true,
            "timeline_origin_samples":"172800000"}),
            &graph,
            5,
        )
        .unwrap();
        let mut b = Bus::new(&d, 12).unwrap();
        let fixture = |i: u64| [1.5, -(i as f32) / 16., 0.25, 0., -0.5, 0.125];
        b.add(0, 12, &IDENTITY, 6, |i| Ok(fixture(i))).unwrap();
        let package = d.join("proof.tar");
        let mut out = Package::new(&r, &package, 5..9).unwrap();
        out.submix(&graph.buses[0], &b).unwrap();
        out.master_input(&b).unwrap();
        let master = d.join("actual-master.wav");
        let (_, large) = b.finish_range(&master, 0.5, 5..9, None).unwrap();
        out.master(&master, large, json!({"test":true})).unwrap();
        let (m, len) = out.finish(0, 1, 5, &[], None).unwrap();
        assert_eq!(len, std::fs::metadata(&package).unwrap().len());
        assert_eq!(m["time_reference_samples"], 172800005);
        let mut archive = tar::Archive::new(File::open(&package).unwrap());
        let mut names = BTreeSet::new();
        for entry in archive.entries().unwrap() {
            let mut e = entry.unwrap();
            let name = e.path().unwrap().to_string_lossy().into_owned();
            assert!(names.insert(name.clone()));
            let mut bytes = vec![];
            e.read_to_end(&mut bytes).unwrap();
            if name == "manifest.json" {
                assert_eq!(serde_json::from_slice::<Value>(&bytes).unwrap(), m);
                continue;
            }
            assert_eq!(
                u64::from_le_bytes(chunk(&bytes, b"bext")[338..346].try_into().unwrap()),
                172800005
            );
            let data = chunk(&bytes, b"data");
            if name == "master.wav" {
                assert_eq!(data, &std::fs::read(&master).unwrap()[68..]);
            } else {
                assert_eq!(chunk(&bytes, b"fmt ")[24], 3);
                assert_eq!(chunk(&bytes, b"fact"), &4u32.to_le_bytes());
                let expected: Vec<u8> = (5..9)
                    .flat_map(|i| fixture(i).into_iter().flat_map(f32::to_le_bytes))
                    .collect();
                assert_eq!(data, expected);
            }
        }
        assert_eq!(
            names,
            BTreeSet::from([
                "manifest.json".into(),
                "master-input.wav".into(),
                "master.wav".into(),
                "stem-01.wav".into()
            ])
        );
        std::fs::remove_dir_all(d).unwrap();
    }
    #[test]
    fn exact_tar_limit_refuses_before_io_and_at_final_manifest() {
        let d = std::env::temp_dir().join(format!("kimo-stem-cap-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let graph: Graph =
            serde_json::from_value(json!({"routes":[],"buses":[{"id":"bed"},{"id":"key"}]}))
                .unwrap();
        let strict = Request::parse(
            &json!({"buses":["bed","key"],"master_input":true,"include_master":false,
            "max_archive_bytes":"1"}),
            &graph,
            0,
        )
        .unwrap();
        let path = d.join("never-created.tar");
        assert!(Package::new(&strict, &path, 0..10)
            .err()
            .unwrap()
            .contains("max_archive_bytes"));
        assert!(!path.exists());
        let mut req = Request::parse(
            &json!({"buses":["bed","key"],"master_input":true,"include_master":false}),
            &graph,
            0,
        )
        .unwrap();
        // Same slots, but gain curves can be long. Summary avoids cloning
        // Curve data; full routing automation remains in the project.
        let mut b0 = graph.buses[0].clone();
        b0.sends.push(crate::audio::surround_graph::Send {
            bus: "key".into(),
            gain: crate::audio::surround_graph::Gain {
                db: -6.,
                keys: (0..4096)
                    .map(|i| crate::audio::surround_graph::GainKey { sample: i, db: -6. })
                    .collect(),
            },
        });
        let b = Bus::new(&d, 10).unwrap();
        let bytes_min = req.minimum_archive_bytes(10).unwrap();
        req.max_archive_bytes = Some(bytes_min);
        let path = d.join("manifest-crosses-cap.tar");
        let mut p = Package::new(&req, &path, 0..10).unwrap();
        p.submix(&b0, &b).unwrap();
        p.submix(&graph.buses[1], &b).unwrap();
        p.master_input(&b).unwrap();
        let e = p.finish(0, 1, 0, &[], None).unwrap_err();
        assert!(e.contains("max_archive_bytes"), "{e}");
        req.max_archive_bytes = None;
        let path = d.join("all.tar");
        let mut p = Package::new(&req, &path, 0..10).unwrap();
        p.submix(&b0, &b).unwrap();
        p.submix(&graph.buses[1], &b).unwrap();
        p.master_input(&b).unwrap();
        let (m, bytes) = p.finish(0, 1, 0, &[], None).unwrap();
        let item = m["members"]
            .as_array()
            .unwrap()
            .iter()
            .find(|x| x["file"] == "stem-01.wav")
            .unwrap();
        assert_eq!(item["tap"]["sends"][0]["gain_automation_keys"], 4096);
        assert!(item["tap"]["sends"][0].get("gain").is_none());
        assert!(bytes < 16384);
        b.release().unwrap();
        std::fs::remove_dir_all(d).unwrap();
    }
    #[test]
    fn rf64_sizes_and_exact_read_failure() {
        // Both WAVE and TAR sizes exceed their legacy 32-bit/octal
        // ranges; GNU tar header must retain the full logical size.
        let n = 600_000_000u64;
        for float in [false, true] {
            let (h, large) = wave_header(n, float, 0x123456789).unwrap();
            assert!(large);
            assert_eq!(&h[..4], b"RF64");
            let ds = chunk(&h, b"ds64");
            let data = n * if float { 24 } else { 18 };
            assert_eq!(
                u64::from_le_bytes(ds[..8].try_into().unwrap()),
                data + h.len() as u64 - 8
            );
            assert_eq!(u64::from_le_bytes(ds[8..16].try_into().unwrap()), data);
            assert_eq!(u64::from_le_bytes(ds[16..24].try_into().unwrap()), n);
            assert_eq!(
                u64::from_le_bytes(chunk(&h, b"bext")[338..346].try_into().unwrap()),
                0x123456789
            );
            assert_eq!(&h[h.len() - 4..], &u32::MAX.to_le_bytes());
            let mut tar = tar::Header::new_gnu();
            let len = data + h.len() as u64;
            tar.set_size(len);
            assert_eq!(tar.size().unwrap(), len);
            assert_eq!(tar_member_size(len).unwrap(), 512 + len.div_ceil(512) * 512);
        }
        let mut read = Exact {
            inner: &b"abc"[..],
            left: 4,
        };
        let mut v = vec![];
        assert_eq!(
            read.read_to_end(&mut v).unwrap_err().kind(),
            io::ErrorKind::UnexpectedEof
        );
    }
}
