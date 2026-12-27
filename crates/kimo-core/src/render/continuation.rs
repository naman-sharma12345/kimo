//! Opt-in, exclusive original-media canonical decode continuation. The
//! ordinary in-point seek and fps/fit filter are run once; a stable producer
//! consumes bounded contiguous record-grid windows from the same private
//! original snapshot. No new timestamp conform, proxy selection, or prefetch
//! sharing. A failed or unsupported continuation is discarded before the
//! caller retries its unchanged canonical window.
use super::*;
use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};

const MAX_WINDOW: usize = 256;
const MAX_TOTAL: usize = 216_000;
const MAX_SKIP: usize = 24;
const MAX_LIFETIME: Duration = Duration::from_secs(600);
const MAX_IDLE: Duration = Duration::from_secs(15);
const WINDOW_DEADLINE: Duration = Duration::from_secs(30);

#[derive(Clone)]
struct Spec {
    original: PathBuf,
    key: String,
    fit: String,
    total: usize,
    frame_bytes: usize,
}
struct Cursor {
    // Drop the contained process and join its reader BEFORE removing the
    // source snapshot (including Windows's open-file semantics).
    stream: crate::color::process::DecodeStream,
    snapshot: certified_seek::Snapshot,
    original: PathBuf,
    clip_id: String,
    key: String,
    next: usize,
    end: usize,
    frame_bytes: usize,
    previous: Option<Arc<Frames>>,
    expires: Instant,
    used: Instant,
}
impl Cursor {
    fn expired(&self) -> bool {
        let now = Instant::now();
        now >= self.expires || now.saturating_duration_since(self.used) >= MAX_IDLE
    }
    fn check_source(&self, deadline: Instant) -> Result<(), String> {
        self.snapshot.verify_snapshot(deadline)?;
        self.snapshot.verify_original(&self.original, deadline)
    }
    fn read_one(&mut self, deadline: Instant) -> Result<Vec<u8>, String> {
        if self.next >= self.end {
            return Err("continuation reached exclusive canonical frame extent".into());
        }
        let raw = self
            .stream
            .next_until(deadline)?
            .ok_or("short canonical continuation before admitted frame extent")?;
        if raw.len() != self.frame_bytes {
            return Err("partial canonical continuation frame".into());
        }
        self.next += 1;
        Ok(raw)
    }
    fn window(
        &mut self,
        start: usize,
        n: usize,
        limit: usize,
        deadline: Instant,
    ) -> Result<Arc<Frames>, String> {
        let end = start
            .checked_add(n)
            .filter(|e| *e <= self.end)
            .ok_or("continuation requested window outside canonical extent")?;
        if n == 0 || n > MAX_WINDOW {
            return Err("continuation window bound exceeded".into());
        }
        let bytes = n
            .checked_mul(self.frame_bytes)
            .filter(|v| *v <= limit)
            .ok_or("continuation window exceeds decode budget")?;
        // Copy only the necessary preceding tail, then release our old
        // buffer before allocating the whole new window. No unbounded
        // prefix raster is ever retained or written to disk.
        let mut output = Vec::new();
        if start < self.next {
            let overlap_end = end.min(self.next);
            let old = self
                .previous
                .take()
                .ok_or("continuation backward seek outside retained window")?;
            if !old.covers(start, overlap_end - 1) || old.first + old.len() != self.next {
                return Err("continuation backward seek outside retained window".into());
            }
            let begin = (start - old.first) * self.frame_bytes;
            let finish = (overlap_end - old.first) * self.frame_bytes;
            let overlap = finish - begin;
            if old.buf.len().saturating_add(overlap) > limit {
                return Err("continuation overlap memory exceeds decode budget".into());
            }
            crate::resource_limits::reserve(overlap)?;
            output.extend_from_slice(
                old.buf
                    .get(begin..finish)
                    .ok_or("missing canonical retained tail")?,
            );
            drop(old);
            if end < self.next {
                return Err("continuation request would move backward behind cursor".into());
            }
        } else {
            self.previous = None;
            let skip = start - self.next;
            if skip > MAX_SKIP {
                return Err("continuation noncontiguous seek requires canonical restart".into());
            }
            for _ in 0..skip {
                let _ = self.read_one(deadline)?;
            }
        }
        crate::resource_limits::reserve(
            bytes
                .saturating_sub(output.len())
                .saturating_add(self.frame_bytes.saturating_mul(2)),
        )?;
        output
            .try_reserve_exact(bytes.saturating_sub(output.len()))
            .map_err(|_| "continuation window allocation refused")?;
        while self.next < end {
            output.extend_from_slice(&self.read_one(deadline)?);
        }
        if output.len() != bytes {
            return Err("incomplete canonical continuation window".into());
        }
        if self.next == self.end {
            if self.stream.next_until(deadline)?.is_some() {
                return Err("unexpected continuation frame beyond admitted extent".into());
            }
            self.stream.finish_until(deadline)?;
        }
        // The source identity is fixed for this cursor; reject any changed
        // bytes or stamp before publishing the next complete window.
        self.check_source(deadline)?;
        self.used = Instant::now();
        let frame = Arc::new(Frames {
            still: false,
            working_linear: false,
            quantized: Default::default(),
            linear_buf: None,
            buf: output,
            fs: self.frame_bytes,
            first: start,
        });
        self.previous = Some(frame.clone());
        Ok(frame)
    }
}

#[derive(Default)]
pub(super) struct State {
    pub(super) enabled: bool,
    current: Option<Cursor>,
    // Sequential delivery records only actual accepted cursor sources;
    // retain their small full identity receipts until final publication.
    delivery: Vec<(PathBuf, crate::proxy::Fingerprint)>,
}
impl State {
    pub(super) fn has_delivery_evidence(&self) -> bool {
        !self.delivery.is_empty()
    }
    pub(super) fn id(&self) -> Option<&str> {
        self.current.as_ref().map(|c| c.clip_id.as_str())
    }
    pub(super) fn expired(&self) -> bool {
        self.current.as_ref().is_some_and(Cursor::expired)
    }
    pub(super) fn clear(&mut self) -> Option<String> {
        self.current.take().map(|c| c.clip_id.clone())
    }
    pub(super) fn refresh(&mut self) -> Result<(), String> {
        if let Some(c) = &mut self.current {
            let deadline = Instant::now()
                .checked_add(
                    WINDOW_DEADLINE.min(Duration::from_secs(crate::guard::limits().timeout_s)),
                )
                .ok_or("continuation source validation deadline overflow")?;
            c.check_source(deadline)?;
            c.used = Instant::now();
        }
        Ok(())
    }
    fn remember_delivery(&mut self) -> Result<bool, String> {
        let c = self
            .current
            .as_ref()
            .ok_or("missing delivered continuation")?;
        let fp = c.snapshot.original_fingerprint();
        if let Some((_, prior)) = self.delivery.iter().find(|(p, _)| *p == c.original) {
            if prior.stamp != fp.stamp || prior.sha256 != fp.sha256 {
                return Err("original changed between sequential delivery windows".into());
            }
            return Ok(true);
        }
        // Current alpha delivery scope admits one immutable original.
        // A changed path origin is not permission to bind a second version.
        if !self.delivery.is_empty() {
            return Err("original path changed during sequential delivery".into());
        }
        self.delivery.push((c.original.clone(), fp.clone()));
        Ok(true)
    }
    pub(super) fn finish_delivery(&mut self) -> Result<(), String> {
        self.clear();
        let deadline = Instant::now()
            .checked_add(Duration::from_secs(
                60.min(crate::guard::limits().export_timeout_s),
            ))
            .ok_or("continuation final identity deadline overflow")?;
        for (path, fp) in &self.delivery {
            certified_seek::verify_original_fingerprint(path, fp, deadline)?;
        }
        self.delivery.clear();
        Ok(())
    }
    // Once a delivery has accepted immutable original content, any
    // replay for that source must itself read the same privately checked
    // bytes, never reopen its mutable pathname for an unbound decode.
    fn replay_delivery(
        &mut self,
        p: &Project,
        j: &DecodeJob<'_>,
        spec: Spec,
        limit: usize,
    ) -> Result<Option<Arc<Frames>>, String> {
        let expected = self
            .delivery
            .iter()
            .find(|(path, _)| *path == spec.original)
            .map(|(_, fp)| fp.clone())
            .ok_or("sequential delivery source receipt missing for canonical replay")?;
        let deadline = Instant::now()
            .checked_add(
                WINDOW_DEADLINE.min(Duration::from_secs(crate::guard::limits().export_timeout_s)),
            )
            .ok_or("delivery replay deadline overflow")?;
        let snapshot = if let Some(c) = self.current.take() {
            let Cursor {
                stream,
                snapshot,
                original,
                previous,
                ..
            } = c;
            drop(stream);
            drop(previous);
            if original == spec.original {
                snapshot
            } else {
                drop(snapshot);
                certified_seek::Snapshot::capture(&spec.original, deadline)?
            }
        } else {
            certified_seek::Snapshot::capture(&spec.original, deadline)?
        };
        let fp = snapshot.original_fingerprint();
        if fp.stamp != expected.stamp || fp.sha256 != expected.sha256 {
            return Err("original changed before canonical delivery replay".into());
        }
        snapshot.verify_original(&spec.original, deadline)?;
        snapshot.verify_snapshot(deadline)?;
        let bytes = spec
            .frame_bytes
            .checked_mul(j.count)
            .filter(|v| *v <= limit)
            .ok_or("canonical delivery replay exceeds cache budget")?;
        let fps = conform_fps_filter(p, j.c, &j.apath, 1., false, None);
        let end = j
            .start
            .checked_add(j.count)
            .ok_or("canonical delivery replay frame overflow")?;
        let filter=format!("setpts=PTS/1,{fps},trim=start_frame={}:end_frame={end},setpts=PTS-STARTPTS,{},format=rgba",j.start,spec.fit);
        let mut cmd = Command::new("ffmpeg");
        cmd.args([
            "-v",
            "error",
            "-xerror",
            "-nostdin",
            "-threads",
            "1",
            "-noautorotate",
            "-protocol_whitelist",
            "file,pipe",
            "-format_whitelist",
            "mov",
            "-ss",
            &format!("{}", j.c.in_point),
            "-i",
        ])
        .arg(snapshot.member())
        .args([
            "-vf",
            &filter,
            "-filter_threads",
            "1",
            "-frames:v",
            &j.count.to_string(),
            "-fps_mode",
            "passthrough",
            "-f",
            "rawvideo",
            "-pix_fmt",
            "rgba",
            "pipe:1",
        ]);
        let raw = crate::color::process::decode_capture(
            &mut cmd,
            bytes,
            deadline.saturating_duration_since(Instant::now()),
        )?;
        if raw.len() != bytes {
            return Err("canonical delivery replay did not cover complete original window".into());
        }
        snapshot.verify_snapshot(deadline)?;
        snapshot.verify_original(&spec.original, deadline)?;
        Ok(Some(Arc::new(Frames {
            still: false,
            working_linear: false,
            quantized: Default::default(),
            linear_buf: None,
            buf: raw,
            fs: spec.frame_bytes,
            first: j.start,
        })))
    }
    pub(super) fn window(
        &mut self,
        p: &Project,
        j: &DecodeJob<'_>,
        limit: usize,
        delivery: bool,
    ) -> Result<Option<Arc<Frames>>, String> {
        if !self.enabled {
            return Ok(None);
        }
        let spec = match spec(p, j) {
            Ok(s) => s,
            Err(e) => {
                self.clear();
                if delivery && self.has_delivery_evidence() {
                    return Err(format!(
                        "cannot safely replay accepted original delivery: {e}"
                    ));
                }
                return Ok(None);
            }
        };
        if delivery && self.delivery.iter().any(|(path, _)| *path != spec.original) {
            self.clear();
            return Err("original path changed during sequential delivery".into());
        }
        if self
            .current
            .as_ref()
            .is_some_and(|c| c.expired() || c.key != spec.key)
        {
            if delivery && self.has_delivery_evidence() {
                return self.replay_delivery(p, j, spec, limit);
            }
            self.clear();
            return Ok(None);
        }
        if self.current.is_none() {
            // The initial trim is after the SAME canonical fps phase as the
            // normal decoder. Hence a new deep window only discards the
            // canonical prefix before static spatial fit, not through a
            // guessed timestamp seek.
            match start(p, j, spec.clone(), limit) {
                Ok(c) => self.current = Some(c),
                Err(_) if delivery && self.has_delivery_evidence() => {
                    return self.replay_delivery(p, j, spec, limit)
                }
                Err(_) => return Ok(None),
            }
        }
        let bound_delivery = delivery && self.has_delivery_evidence();
        let expected = bound_delivery.then(|| self.delivery[0].1.clone());
        let c = self
            .current
            .as_mut()
            .ok_or("missing original continuation")?;
        let deadline = match window_deadline(c.expires) {
            Ok(d) => d,
            Err(_) => {
                if bound_delivery {
                    return self.replay_delivery(p, j, spec, limit);
                }
                self.clear();
                return Ok(None);
            }
        };
        if let Some(expected) = expected {
            // Warm in-memory delivery frames need no repeated content read.
            // This branch is only reached to decode a new native window;
            // compare its private checkout against the accepted receipt
            // and verify snapshot + authored original BEFORE any more read.
            let fp = c.snapshot.original_fingerprint();
            let check = if fp.stamp != expected.stamp || fp.sha256 != expected.sha256 {
                Err("original changed between sequential delivery windows".into())
            } else {
                c.check_source(deadline)
            };
            if let Err(e) = check {
                self.clear();
                return Err(format!(
                    "original sequential delivery identity changed: {e}"
                ));
            }
        }
        match c.window(j.start, j.count, limit, deadline) {
            Ok(fr) => {
                if delivery && !self.remember_delivery()? {
                    self.clear();
                    return Ok(None);
                }
                Ok(Some(fr))
            }
            Err(e) => {
                if bound_delivery {
                    return self.replay_delivery(p, j, spec, limit);
                }
                // Any partial window is discarded. A changed original
                // must not splice two content versions into a delivery.
                // Otherwise the caller may replay the entire canonical
                // requested window; no candidate byte survives failure.
                let check_deadline = Instant::now()
                    .checked_add(WINDOW_DEADLINE)
                    .ok_or("continuation source recheck deadline overflow")?;
                let changed = c
                    .snapshot
                    .verify_original(&c.original, check_deadline)
                    .is_err();
                self.clear();
                if changed && delivery {
                    Err(format!("original changed during sequential delivery: {e}"))
                } else {
                    Ok(None)
                }
            }
        }
    }
}
fn window_deadline(expires: Instant) -> Result<Instant, String> {
    let d = Instant::now()
        .checked_add(WINDOW_DEADLINE.min(Duration::from_secs(crate::guard::limits().timeout_s)))
        .ok_or("continuation deadline overflow")?
        .min(expires);
    if d <= Instant::now() {
        return Err("continuation window deadline exceeded".into());
    }
    Ok(d)
}
fn spec(p: &Project, j: &DecodeJob<'_>) -> Result<Spec, String> {
    let c = j.c;
    let Source::Media { asset } = &c.source else {
        return Err("continuation requires original media".into());
    };
    let a = p.assets.get(asset).ok_or("missing original asset")?;
    if j.joint_snapshot.is_some()
        || j.selected
        || j.independent
        || j.seek_base.is_some()
        || j.alias.is_some()
        || j.apath != j.orig
        || p.resolve(&a.path) != j.apath
        || p.editorial.pinned_media.contains_key(asset)
        || p.color_pipeline.enabled
        || p.hdr_tonemap
        || p.color_tag_sanity
        || p.frame_blend_conform
        || j.fps != p.fps
        || crate::hw::nvdec_for(&j.apath)
        || std::env::var("KIMO_DECODER").ok().as_deref() == Some("libav")
        || crate::ext::reel_edl::unsupported_picture(p, c)
        || c.reverse_picture.is_some()
        || !c.speed_blend.is_off()
        || !p
            .tracks
            .iter()
            .flat_map(|t| t.clips.iter())
            .any(|x| x.id == c.id)
    {
        return Err("unsupported original continuation profile".into());
    }
    if !p.fps.is_finite()
        || p.fps <= 0.
        || !c.in_point.is_finite()
        || c.in_point < 0.
        || a.width == 0
        || a.height == 0
        || a.width > 4096
        || a.height > 4096
    {
        return Err("original continuation clock/raster unsupported".into());
    }
    let source = Path::new(&j.apath);
    if !source
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("mp4") || e.eq_ignore_ascii_case("mov"))
        || !std::fs::symlink_metadata(source)
            .map_err(|e| e.to_string())?
            .file_type()
            .is_file()
    {
        return Err("continuation requires local regular MOV/MP4 original".into());
    }
    // Keep the absolute authored pathname, not just the canonical target
    // reached today. A changed parent symlink/junction must be observed by
    // each bounded full-content recheck, including the final delivery.
    let original = if source.is_absolute() {
        source.to_owned()
    } else {
        std::env::current_dir()
            .map_err(|e| e.to_string())?
            .join(source)
    };
    if !original.is_absolute() {
        return Err("continuation requires unambiguous absolute original route".into());
    }
    let total = media_total(c, p.fps);
    if total == 0
        || total > MAX_TOTAL
        || j.count == 0
        || j.count > MAX_WINDOW
        || j.start.checked_add(j.count).is_none_or(|end| end > total)
    {
        return Err("continuation clip/window extent unsupported".into());
    }
    let frame_bytes = (p.width as usize)
        .checked_mul(p.height as usize)
        .and_then(|n| n.checked_mul(4))
        .filter(|n| *n > 0 && *n <= 64 << 20)
        .ok_or("continuation output raster bound")?;
    let fit = clip_fit_filter(
        p.width,
        p.height,
        c.props.get("fit").map(|v| v.at(0.)).unwrap_or(0.),
        p.linear(),
    );
    let key = format!(
        "{}|{}|{}|{}|{}|{}|{}",
        c.id,
        j.sig,
        c.start.to_bits(),
        p.width,
        p.height,
        p.fps.to_bits(),
        fit
    );
    Ok(Spec {
        original,
        key,
        fit,
        total,
        frame_bytes,
    })
}
fn start(p: &Project, j: &DecodeJob<'_>, spec: Spec, limit: usize) -> Result<Cursor, String> {
    let now = Instant::now();
    let expires = now
        .checked_add(MAX_LIFETIME.min(Duration::from_secs(crate::guard::limits().export_timeout_s)))
        .ok_or("continuation lifetime overflow")?;
    let deadline = window_deadline(expires)?;
    // Existing outer memory planner charges one active decode job and child.
    // Also explicitly reserve the bounded rendezvous and requested window.
    let window = spec
        .frame_bytes
        .checked_mul(j.count)
        .filter(|n| *n <= limit)
        .ok_or("continuation decode budget exceeded")?;
    crate::resource_limits::reserve(window.saturating_add(spec.frame_bytes.saturating_mul(2)))?;
    let snapshot = certified_seek::Snapshot::capture(&spec.original, deadline)?;
    let h = certified_seek::probe(
        snapshot.member(),
        &["-show_streams", "-show_format"],
        1 << 20,
        deadline,
    )?;
    let streams = h["streams"]
        .as_array()
        .ok_or("continuation missing native source streams")?;
    let pics: Vec<_> = streams
        .iter()
        .filter(|s| s["codec_type"] == "video")
        .collect();
    if pics.len() != 1
        || streams
            .iter()
            .any(|s| s["codec_type"] != "video" && s["codec_type"] != "audio")
    {
        return Err("continuation requires one self-contained picture stream".into());
    }
    let v = pics[0];
    let int = |v: &serde_json::Value| v.as_i64().or_else(|| v.as_str()?.parse().ok());
    let Source::Media { asset } = &j.c.source else {
        return Err("continuation media missing".into());
    };
    let a = p.assets.get(asset).ok_or("continuation asset missing")?;
    if !["h264", "hevc"].contains(&v["codec_name"].as_str().unwrap_or(""))
        || v["pix_fmt"] != "yuv420p"
        || v["field_order"] != "progressive"
        || v["sample_aspect_ratio"] != "1:1"
        || int(&v["width"]) != Some(i64::from(a.width))
        || int(&v["height"]) != Some(i64::from(a.height))
        || int(&v["start_pts"]) != Some(0)
        || h["format"]["start_time"]
            .as_str()
            .and_then(|s| s.parse::<f64>().ok())
            != Some(0.)
        || int(&v["disposition"]["attached_pic"]).unwrap_or(0) != 0
        || v["tags"].get("rotate").is_some()
        || v["side_data_list"]
            .as_array()
            .is_some_and(|s| !s.is_empty())
        || v["color_range"] != "tv"
        || !["bt709", "bt470bg", "smpte170m"].contains(&v["color_space"].as_str().unwrap_or(""))
        || !["bt709", "bt470bg", "smpte170m"].contains(&v["color_primaries"].as_str().unwrap_or(""))
        || !["bt709", "smpte170m", "iec61966-2-1"]
            .contains(&v["color_transfer"].as_str().unwrap_or(""))
        || !["left", "center"].contains(&v["chroma_location"].as_str().unwrap_or(""))
    {
        return Err("unsupported continuation original picture interpretation".into());
    }
    // No native rate or PTS cadence is inferred. This reproduces the
    // original canonical FFmpeg fps filter and trim, including genuine VFR
    // and mixed-rate source semantics; only its exclusive end is extended.
    let fps = conform_fps_filter(p, j.c, &j.apath, 1., false, None);
    let filter = format!(
        "setpts=PTS/1,{fps},trim=start_frame={},setpts=PTS-STARTPTS,{},format=rgba",
        j.start, spec.fit
    );
    let mut cmd = Command::new("ffmpeg");
    cmd.args([
        "-v",
        "error",
        "-xerror",
        "-nostdin",
        "-threads",
        "1",
        "-noautorotate",
        "-protocol_whitelist",
        "file,pipe",
        "-format_whitelist",
        "mov",
        "-ss",
        &format!("{}", j.c.in_point),
        "-i",
    ])
    .arg(snapshot.member())
    .args([
        "-vf",
        &filter,
        "-filter_threads",
        "1",
        "-frames:v",
        &(spec.total - j.start).to_string(),
        "-fps_mode",
        "passthrough",
        "-f",
        "rawvideo",
        "-pix_fmt",
        "rgba",
        "pipe:1",
    ]);
    snapshot.verify_original(&spec.original, deadline)?;
    let timeout = expires.saturating_duration_since(Instant::now());
    let stream = crate::color::process::DecodeStream::new_continuation(
        &mut cmd,
        spec.frame_bytes,
        spec.total - j.start,
        timeout,
    )?;
    Ok(Cursor {
        stream,
        snapshot,
        original: spec.original,
        clip_id: j.c.id.clone(),
        key: spec.key,
        next: j.start,
        end: spec.total,
        frame_bytes: spec.frame_bytes,
        previous: None,
        expires,
        used: Instant::now(),
    })
}

#[cfg(test)]
#[path = "continuation/tests.rs"]
mod tests;
