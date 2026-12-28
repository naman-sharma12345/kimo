//! One immutable, source-clock-checked native FFV1 picture stream shared by
//! independent visibility-masked plane measurements. No project/path
//! rewrite, proxy, seek candidate, alias, temporal fallback or raster cache.
use super::{certified_seek::Snapshot, Frames};
use crate::{
    effects::Frame,
    model::{Clip, Project, Source},
};
use std::{
    path::{Path, PathBuf},
    process::Command,
    time::{Duration, Instant},
};

pub(crate) struct SealedShot {
    // Drop the owned child before deleting its private input, especially on
    // Windows. The rendezvous queue retains at most one upcoming raw frame.
    stream: crate::color::process::DecodeStream,
    snapshot: Snapshot,
    original: PathBuf,
    first: usize,
    count: usize,
    seen: usize,
    w: usize,
    h: usize,
    fit: f64,
    converter: Option<crate::color::pipeline::Input16>,
}
impl SealedShot {
    pub(crate) fn open(
        p: &Project,
        c: &Clip,
        expected_sha: &str,
        first: usize,
        end: usize,
    ) -> Result<Self, String> {
        let n = end
            .checked_sub(first)
            .and_then(|v| v.checked_add(1))
            .filter(|v| (2..=120).contains(v))
            .ok_or("sealed shot needs 2..120 exact consecutive frames")?;
        if end >= 512
            || !p.v10()
            || !p.color_pipeline.enabled
            || p.color_pipeline.is_reference_display_master()
            || p.hdr_tonemap
            || p.color_tag_sanity
            || p.frame_blend_conform
            || p.adaptive_denoise
            || c.in_point != 0.
            || c.speed != 1.
            || c.retimed()
            || c.reverse_picture.is_some()
            || !matches!(c.time_mode, crate::model::TimeMode::Normal)
            || crate::reframe::active(c)
        {
            return Err("sealed shot requires canonical native managed forward picture and no legacy decode controls or retime".into());
        }
        let Source::Media { asset } = &c.source else {
            return Err("sealed shot requires raw original media".into());
        };
        let a = p.assets.get(asset).ok_or("sealed source asset missing")?;
        if a.width != p.width || a.height != p.height || a.fps != p.fps {
            return Err("sealed shot native raster/rate differs from project".into());
        }
        let original = crate::media_pins::resolved_original(p, a)?;
        let deadline =
            Instant::now() + Duration::from_secs(crate::guard::limits().timeout_s.min(120));
        let snapshot = Snapshot::capture_ffv1(&original, deadline)?;
        if snapshot.original_fingerprint().sha256 != expected_sha {
            return Err("sealed shot snapshot SHA256 differs from reviewed source".into());
        }
        crate::media_pins::verify_fingerprint(p, asset, snapshot.original_fingerprint())?;
        let member = snapshot
            .member()
            .to_str()
            .ok_or("sealed shot private member path is not UTF8")?;
        crate::ext::track_diag::check_sealed_plate_clock(
            member,
            p.width as usize,
            p.height as usize,
            p.fps,
            end + 1,
        )?;
        p.color_pipeline
            .validate_hlg_reference_media(p, c, member)?;
        let (w, h) = (p.width as usize, p.height as usize);
        let frame_bytes = w
            .checked_mul(h)
            .and_then(|v| v.checked_mul(8))
            .filter(|v| *v <= 64 << 20)
            .ok_or("sealed shot RGBA16 frame exceeds 64MiB")?;
        let fit = c.props.get("fit").map(|q| q.at(0.)).unwrap_or(0.);
        let native = p.color_pipeline.linear_resample;
        // Match the canonical ordinary decoder's exact registered frame
        // transform: same setpts/fps/trim, same fit filter or managed native
        // Input16+fit, same quantization via Frames::get. No independent
        // alternate color transform. Native clock admission rules out VFR.
        let fps = super::conform_fps_filter(p, c, member, 1., false, None);
        let vf = if native {
            format!("setpts=PTS/1,{fps},trim=start_frame={first}:end_frame={},setpts=PTS-STARTPTS,format=rgba64le",end+1)
        } else {
            let f = super::clip_fit_filter(p.width, p.height, fit, p.linear());
            format!("setpts=PTS/1,{fps},trim=start_frame={first}:end_frame={},setpts=PTS-STARTPTS,{f},format=rgba64le",end+1)
        };
        let converter = if native {
            Some(crate::color::pipeline::Input16::new(p, c)?)
        } else {
            None
        };
        let mut cmd = Command::new("ffmpeg");
        cmd.args([
            "-v",
            "error",
            "-threads",
            "1",
            "-filter_threads",
            "1",
            "-protocol_whitelist",
            "file,pipe",
            "-format_whitelist",
            "matroska",
            "-ss",
            "0",
            "-i",
            member,
            "-map",
            "0:v:0",
            "-an",
            "-sn",
            "-dn",
            "-vf",
            &vf,
            "-frames:v",
            &n.to_string(),
            "-fps_mode",
            "passthrough",
            "-f",
            "rawvideo",
            "-pix_fmt",
            "rgba64le",
            "-threads",
            "1",
            "-",
        ]);
        let timeout = Duration::from_secs(crate::guard::limits().timeout_s.min(600));
        let stream = crate::color::process::DecodeStream::new_continuation_strict(
            &mut cmd,
            frame_bytes,
            n,
            timeout,
        )?;
        Ok(Self {
            stream,
            snapshot,
            original,
            first,
            count: n,
            seen: 0,
            w,
            h,
            fit,
            converter,
        })
    }
    pub(crate) fn fingerprint(&self) -> &crate::proxy::Fingerprint {
        self.snapshot.original_fingerprint()
    }
    pub(crate) fn original_path(&self) -> &Path {
        &self.original
    }
    pub(crate) fn next(&mut self) -> Result<Frames, String> {
        if self.seen >= self.count {
            return Err("sealed shot read beyond admitted source span".into());
        }
        let bytes = self
            .stream
            .next()?
            .ok_or("sealed shot exact native picture missing")?;
        let fs = self
            .w
            .checked_mul(self.h)
            .and_then(|v| v.checked_mul(4))
            .ok_or("sealed shot frame size overflow")?;
        if bytes.len() != fs * 2 {
            return Err("sealed shot truncated RGBA16 frame".into());
        }
        let values = if let Some(converter) = &self.converter {
            let d = converter.decode(&bytes)?;
            crate::color::interchange::fit(
                &Frame {
                    w: self.w,
                    h: self.h,
                    d,
                },
                self.w,
                self.h,
                self.fit,
            )?
        } else {
            bytes
                .chunks_exact(2)
                .map(|v| u16::from_le_bytes([v[0], v[1]]) as f32 / 65535.)
                .collect()
        };
        if values.len() != fs {
            return Err("sealed shot registered frame size mismatch".into());
        }
        let index = self.first + self.seen;
        self.seen += 1;
        Ok(Frames {
            still: false,
            working_linear: self.converter.is_some(),
            quantized: Default::default(),
            linear_buf: Some(values),
            buf: Vec::new(),
            fs,
            first: index,
        })
    }
    /// No track IDs may be published until the complete consumed stream,
    /// its immutable member, and the original pathname have all passed.
    pub(crate) fn finish(&mut self, p: &Project, c: &Clip) -> Result<(), String> {
        if self.seen != self.count {
            return Err("sealed shot did not consume every admitted picture".into());
        }
        if self.stream.next()?.is_some() {
            return Err("sealed shot received unexpected extra picture".into());
        }
        self.stream.finish()?;
        self.verify_identity(p, c)
    }
    /// Recheck after other bounded prepublication work (e.g. mask digests).
    pub(crate) fn verify_identity(&self, p: &Project, c: &Clip) -> Result<(), String> {
        let deadline =
            Instant::now() + Duration::from_secs(crate::guard::limits().timeout_s.min(120));
        self.snapshot.verify_snapshot(deadline)?;
        self.snapshot.verify_original(&self.original, deadline)?;
        let Source::Media { asset } = &c.source else {
            return Err("sealed shot source changed".into());
        };
        let a = p
            .assets
            .get(asset)
            .ok_or("sealed shot source asset missing")?;
        if crate::media_pins::resolved_original(p, a)? != self.original {
            return Err("sealed shot original canonical pathname changed".into());
        }
        crate::media_pins::verify_fingerprint(p, asset, self.fingerprint())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::{io::Write, process::Stdio};
    struct Temp(PathBuf);
    impl Temp {
        fn new() -> Self {
            static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
            loop {
                let p = std::env::temp_dir().join(format!(
                    "kimo-sealed-shot-{}-{}",
                    std::process::id(),
                    N.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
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
    fn encode(path: &Path, seed: u8) {
        encode_profile(path, seed, false)
    }
    fn encode_profile(path: &Path, seed: u8, crc: bool) {
        let mut command = Command::new("ffmpeg");
        command.args([
            "-v", "error", "-f", "rawvideo", "-pix_fmt", "gray", "-s", "32x32", "-r", "25", "-i",
            "pipe:0", "-an", "-c:v", "ffv1", "-threads", "1", "-n",
        ]);
        if crc {
            command.args(["-level", "3", "-slicecrc", "1"]);
        }
        let mut child = command.arg(path).stdin(Stdio::piped()).spawn().unwrap();
        let mut pipe = child.stdin.take().unwrap();
        for i in 0..4 {
            let f = (0..1024)
                .map(|j| seed.wrapping_add((j % 31) as u8).wrapping_add(i * 13))
                .collect::<Vec<_>>();
            pipe.write_all(&f).unwrap();
        }
        drop(pipe);
        assert!(child.wait().unwrap().success());
    }
    fn append_void(mut a: Vec<u8>, len: usize) -> Vec<u8> {
        let n = len - a.len() - 9;
        a.push(0xec);
        a.push(0x01);
        a.extend_from_slice(&(n as u64).to_be_bytes()[1..]);
        a.resize(len, 0);
        a
    }
    fn raw(path: &Path) -> Vec<u8> {
        let out = Command::new("ffmpeg")
            .args(["-v", "error", "-threads", "1", "-i"])
            .arg(path)
            .args(["-f", "rawvideo", "-pix_fmt", "gray", "pipe:1"])
            .output()
            .unwrap();
        assert!(out.status.success());
        out.stdout
    }
    fn fixture(path: &Path) -> (crate::commands::Session, String) {
        let mut s = crate::commands::Session::new();
        let run = |s: &mut crate::commands::Session, n: &str, a| {
            crate::commands::dispatch(s, n, &a).unwrap_or_else(|e| panic!("{n}: {e}"))
        };
        run(
            &mut s,
            "project_set",
            json!({"width":32,"height":32,"fps":25.,"render_quality":"current","hdr_tonemap":false,"color_tag_sanity":false,"frame_blend_conform":false,"adaptive_denoise":false}),
        );
        run(
            &mut s,
            "set_color_pipeline",
            json!({"settings":{"enabled":true,"input_transfer":0,"input_gamut":0,"working_gamut":0}}),
        );
        let asset = run(&mut s, "import_media", json!({"path":path}))["asset_id"].clone();
        let track = run(&mut s, "add_track", json!({}))["track_id"].clone();
        let id=run(&mut s,"add_clip",json!({"track_id":track,"asset_id":asset,"source_type":"media","start":0.,"duration":4./25.,"fit":"stretch"}))["clip_id"].as_str().unwrap().to_owned();
        (s, id)
    }
    #[test]
    fn actual_native_sealed_stream_ignores_transient_same_stat_original_swap_and_refuses_sustained_swap(
    ) {
        let t = Temp::new();
        let a = t.0.join("original.mkv");
        let b = t.0.join("decoy.mkv");
        encode(&a, 20);
        encode(&b, 150);
        let aa = std::fs::read(&a).unwrap();
        let bb = std::fs::read(&b).unwrap();
        let len = aa.len().max(bb.len()) + 32;
        let aa = append_void(aa, len);
        let bb = append_void(bb, len);
        std::fs::write(&a, &aa).unwrap();
        std::fs::write(&b, &bb).unwrap();
        let ar = raw(&a);
        let br = raw(&b);
        assert_eq!(ar.len(), 4 * 32 * 32);
        assert_eq!(ar.len(), br.len());
        assert!(
            ar.iter().zip(&br).all(|(a, b)| a != b),
            "decoy must be a genuinely different valid stream, not a metadata change"
        );
        let mtime = std::fs::metadata(&a).unwrap().modified().unwrap();
        let stamp = crate::proxy::stamp(&a).unwrap();
        let replace = |bytes: &[u8]| {
            std::fs::write(&a, bytes).unwrap();
            std::fs::OpenOptions::new()
                .write(true)
                .open(&a)
                .unwrap()
                .set_times(std::fs::FileTimes::new().set_modified(mtime))
                .unwrap();
            assert_eq!(crate::proxy::stamp(&a).unwrap(), stamp);
        };
        let (mut s, id) = fixture(&a);
        let sha = crate::deps::sha256_hex(&aa);
        // Prove the exact streamed FLOAT and quantized registered decode in
        // BOTH ordinary managed resampling modes, including nonzero prefix.
        for native in [false, true] {
            s.project.color_pipeline.linear_resample = native;
            let clip = s.project.find_clip(&id).unwrap().clone();
            let mut cache = super::super::Cache::new();
            super::super::prepare_range(&s.project, &mut cache, 0., 3. / 25.).unwrap();
            let ordinary = cache.frames_of(&id).unwrap();
            let mut shot = SealedShot::open(&s.project, &clip, &sha, 1, 3).unwrap();
            for i in 1..=3 {
                if i == 2 {
                    replace(&bb);
                }
                let f = shot.next().unwrap();
                assert_eq!(f.get(i).unwrap(), ordinary.get(i).unwrap());
                assert_eq!(f.get_float(i).unwrap(), ordinary.get_float(i).unwrap());
            }
            replace(&aa);
            shot.finish(&s.project, &clip).unwrap();
            let mut shot = SealedShot::open(&s.project, &clip, &sha, 1, 3).unwrap();
            let _ = shot.next().unwrap();
            replace(&bb);
            for i in 2..=3 {
                let f = shot.next().unwrap();
                assert_eq!(f.get_float(i).unwrap(), ordinary.get_float(i).unwrap());
            }
            assert!(shot
                .finish(&s.project, &clip)
                .unwrap_err()
                .contains("original changed"));
            replace(&aa);
        }
        assert_eq!(std::fs::read(&a).unwrap(), aa);
    }
    #[test]
    fn crc_damaged_reviewed_ffv1_is_never_a_sealed_measurement_even_with_complete_zero_exit_decode()
    {
        let t = Temp::new();
        let path = t.0.join("crc.mkv");
        encode_profile(&path, 20, true);
        let (s, id) = fixture(&path);
        let clip = s.project.find_clip(&id).unwrap().clone();
        let packets = Command::new("ffprobe")
            .args([
                "-v",
                "error",
                "-show_packets",
                "-select_streams",
                "v:0",
                "-show_entries",
                "packet=pos,size",
                "-of",
                "json",
            ])
            .arg(&path)
            .output()
            .unwrap();
        assert!(packets.status.success());
        let v: serde_json::Value = serde_json::from_slice(&packets.stdout).unwrap();
        let packet = &v["packets"][2];
        let pos = packet["pos"].as_str().unwrap().parse::<usize>().unwrap();
        let size = packet["size"].as_str().unwrap().parse::<usize>().unwrap();
        assert!(size > 13);
        let mut bytes = std::fs::read(&path).unwrap();
        bytes[pos + 12] ^= 1;
        std::fs::write(&path, &bytes).unwrap();
        // This is a corruption of the reviewed bytes themselves, not a bad
        // external hash. FFV1 commonly emits a slice checksum error and
        // still reports a full native frame count with exit status zero.
        // We explicitly audit the actual native diagnostic channel.
        let make_cmd = || {
            let mut cmd = Command::new("ffmpeg");
            cmd.args(["-v","error","-threads","1","-filter_threads","1","-protocol_whitelist","file,pipe","-format_whitelist","matroska","-ss","0","-i"]).arg(&path).args(["-map","0:v:0","-an","-sn","-dn","-vf","setpts=PTS/1,fps=25,trim=start_frame=0:end_frame=4,setpts=PTS-STARTPTS,format=rgba64le","-frames:v","4","-fps_mode","passthrough","-f","rawvideo","-pix_fmt","rgba64le","-threads","1","-"]);
            cmd
        };
        let actual = make_cmd().output().unwrap();
        let err = String::from_utf8_lossy(&actual.stderr);
        assert!(
            err.to_ascii_lowercase().contains("crc"),
            "fixture must actually produce a native CRC diagnostic: {err}"
        );
        if actual.status.success() {
            assert_eq!(
                actual.stdout.len(),
                4 * 32 * 32 * 8,
                "actual zero-exit fixture exposes concealed complete RGBA16 pixels"
            );
        }
        let sha = crate::deps::sha256_hex(&bytes);
        let refusal = SealedShot::open(&s.project, &clip, &sha, 0, 3)
            .err()
            .expect("sealed FFV1 prefix audit accepted CRC-damaged reviewed bytes");
        assert!(
            refusal.contains("strict native media error diagnostic"),
            "{refusal}"
        );
        // Independently exercise actual strict sequential decode itself, not
        // only the prefix probe. All returned frames remain tentative until
        // clean stderr EOF and exit; complete concealed pixels cannot pass.
        let mut strict = crate::color::process::DecodeStream::new_continuation_strict(
            &mut make_cmd(),
            32 * 32 * 8,
            4,
            Duration::from_secs(15),
        )
        .unwrap();
        let mut read = 0;
        let mut early_failure = false;
        loop {
            match strict.next() {
                Ok(Some(f)) => {
                    assert_eq!(f.len(), 32 * 32 * 8);
                    read += 1;
                }
                Ok(None) => break,
                Err(_) => {
                    early_failure = true;
                    break;
                }
            }
        }
        if actual.status.success() {
            assert!(!early_failure);
            assert_eq!(read, 4);
            assert!(strict
                .finish()
                .unwrap_err()
                .contains("strict native media error diagnostic"));
        } else if !early_failure {
            assert!(strict.finish().is_err());
        }
    }
}
