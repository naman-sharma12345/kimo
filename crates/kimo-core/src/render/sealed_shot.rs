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
        crate::ext::track_diag::check_survey_plate_clock(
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
        let stream = crate::color::process::DecodeStream::new_continuation(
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
