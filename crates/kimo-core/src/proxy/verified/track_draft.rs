//! Explicit cut-only VFR track draft: a short silent, exact record-rate
//! lossless movie from verified native PTS intervals, not the compositor's
//! ordinary render cache. No output or fallback on any missing/stale source.
use super::*;
use std::collections::{BTreeMap, BTreeSet};

pub(crate) const MAX_DRAFT_FRAMES: i64 = 240;
const MAX_ASSETS: usize = 8;
const MAX_TRACK_CLIPS: usize = 4096;
const MAX_INPUT_BYTES: u64 = 2 << 30;
const MAX_SELECTED_BYTES: usize = 128 << 20;
const MAX_RECORD_BYTES: usize = 256 << 20;
const MAX_FILE_BYTES: u64 = 512 << 20;

struct Input<'a> {
    q: &'a Proxy,
    v: &'a VerifiedVfr,
    ordinals: BTreeSet<usize>,
    source: PathBuf,
    proxy: PathBuf,
    raw: Vec<u8>,
    offsets: BTreeMap<usize, usize>,
}
impl Input<'_> {
    fn check_files(&self) -> Result<(), String> {
        let source = identity(&self.source, &self.q.source, "original")?;
        let proxy = identity(&self.proxy, &self.q.proxy, "preview file")?;
        if source.stamp != self.q.source.stamp || proxy.stamp != self.q.proxy.stamp {
            return Err(
                "verified VFR draft file stamp changed; explicitly relink identical media".into(),
            );
        }
        Ok(())
    }
    fn read_native(&mut self, frame_bytes: usize, deadline: Instant) -> Result<(), String> {
        let want = self
            .ordinals
            .len()
            .checked_mul(frame_bytes)
            .ok_or("draft selected byte count overflow")?;
        let filter = self
            .ordinals
            .iter()
            .map(|i| format!("eq(n\\,{i})"))
            .collect::<Vec<_>>()
            .join("+");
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
            "-i",
        ])
        .arg(&self.proxy)
        .args([
            "-map",
            "0:v:0",
            "-an",
            "-sn",
            "-dn",
            "-vf",
            &format!("select={filter}"),
            "-filter_threads",
            "1",
            "-threads:v",
            "1",
            "-frames:v",
            &self.ordinals.len().to_string(),
            "-fps_mode",
            "passthrough",
            "-pix_fmt",
            "yuv420p",
            "-c:v",
            "rawvideo",
            "-f",
            "rawvideo",
            "-",
        ]);
        let raw = crate::color::process::decode_capture(&mut cmd, want, remaining(deadline)?)?;
        if raw.len() != want {
            return Err("VFR draft decoded an incomplete native selected-picture set".into());
        }
        // The select filter outputs in native presentation order. Verify
        // complete selected words by each independently certified ordinal,
        // rather than assuming a proxy timestamp seek delivered that frame.
        for (idx, &ordinal) in self.ordinals.iter().enumerate() {
            let offset = idx * frame_bytes;
            if crate::deps::sha256_hex(&raw[offset..offset + frame_bytes])
                != self.v.native_yuv420p_frame_sha256[ordinal]
            {
                return Err(format!(
                    "verified VFR draft native picture differs at ordinal {ordinal}"
                ));
            }
            self.offsets.insert(ordinal, offset);
        }
        self.raw = raw;
        Ok(())
    }
    fn words(&self, ordinal: usize, frame_bytes: usize) -> Result<&[u8], String> {
        let start = *self
            .offsets
            .get(&ordinal)
            .ok_or("missing verified draft ordinal")?;
        self.raw
            .get(start..start + frame_bytes)
            .ok_or_else(|| "incomplete verified draft picture".into())
    }
}
fn checked_output(p: &Project, destination: &str) -> Result<PathBuf, String> {
    let path = PathBuf::from(p.resolve(destination));
    if !path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("mp4"))
        || std::fs::symlink_metadata(&path).is_ok()
    {
        return Err("verified VFR draft requires a new .mp4 destination; no overwrite".into());
    }
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .ok_or("VFR draft requires existing output directory")?
        .canonicalize()
        .map_err(|e| e.to_string())?;
    for ancestor in parent.ancestors() {
        if ancestor
            .file_name()
            .is_some_and(|n| n.to_string_lossy().ends_with(".chunks"))
            || ancestor.join("job.lock").exists()
            || ancestor.join("manifest.json").exists() && ancestor.join("index.json").exists()
        {
            return Err(
                "verified VFR draft cannot be written into an export job chunk directory".into(),
            );
        }
    }
    let dest = parent.join(path.file_name().ok_or("invalid VFR draft output name")?);
    check_new_destination(p, &dest)?;
    Ok(dest)
}

pub(crate) fn preview_vfr_track(
    p: &Project,
    track_id: &str,
    first: i64,
    end: i64,
    destination: &str,
) -> Result<Value, String> {
    if first < 0 || end <= first || end > i64::from(i32::MAX) || end - first > MAX_DRAFT_FRAMES {
        return Err(
            "verified VFR draft needs a positive half-open record range of 1..240 frames".into(),
        );
    }
    check_monitor_project(p)?;
    let rate = monitor_rate(p)?;
    let mut tracks = p.tracks.iter().filter(|tr| tr.id == track_id);
    let tr = tracks.next().ok_or("unknown VFR draft picture track")?;
    if tracks.next().is_some()
        || crate::model::effective_mute(&p.tracks, tr)
        || tr.clips.is_empty()
        || tr.clips.len() > MAX_TRACK_CLIPS
    {
        return Err("select one unambiguous active picture track with 1..4096 clips".into());
    }
    let dest = checked_output(p, destination)?;
    let mut unique = BTreeSet::new();
    let mut spans = Vec::with_capacity(tr.clips.len());
    for c in &tr.clips {
        if !unique.insert(c.id.as_str()) {
            return Err("ambiguous duplicate clip ID on VFR draft track".into());
        }
        let (a, b) = clip_record_bounds(c, rate)?;
        spans.push((a, b, c));
    }
    spans.sort_by_key(|(a, b, _)| (*a, *b));
    if spans.windows(2).any(|w| w[0].1 > w[1].0) {
        return Err(
            "verified VFR draft refuses overlapping picture cuts on the selected track".into(),
        );
    }
    let mut inputs = BTreeMap::<&str, Input<'_>>::new();
    let mut plans = Vec::with_capacity((end - first) as usize);
    let mut records = Vec::with_capacity((end - first) as usize);
    let mut position = first;
    for (a, b, c) in spans {
        if b <= first || a >= end {
            continue;
        }
        let lo = a.max(first);
        let hi = b.min(end);
        if lo != position {
            return Err("verified VFR draft refuses uncovered record-frame gaps".into());
        }
        let clock = plan_clip(p, tr, c)?;
        if !inputs.contains_key(clock.asset) {
            if inputs.len() >= MAX_ASSETS {
                return Err(
                    "verified VFR draft admits at most eight distinct reviewed assets".into(),
                );
            }
            let (source, proxy) = paths(p, clock.asset, clock.q)?;
            inputs.insert(
                clock.asset,
                Input {
                    q: clock.q,
                    v: clock.v,
                    ordinals: BTreeSet::new(),
                    source,
                    proxy,
                    raw: vec![],
                    offsets: BTreeMap::new(),
                },
            );
        }
        let input = inputs
            .get_mut(clock.asset)
            .ok_or("missing verified draft source")?;
        for record in lo..hi {
            let s = clock.at(record)?;
            input.ordinals.insert(s.ordinal);
            plans.push((clock.asset, s.ordinal));
            let mut r = clock.receipt(record, &s);
            r["output_frame"] = serde_json::json!(record - first);
            records.push(r);
        }
        position = hi;
    }
    if position != end || plans.len() != (end - first) as usize {
        return Err("verified VFR draft refuses uncovered record-frame gaps".into());
    }
    let raster = inputs
        .values()
        .next()
        .map(|i| (i.q.width, i.q.height))
        .ok_or("empty verified VFR draft")?;
    if inputs.values().any(|i| (i.q.width, i.q.height) != raster) {
        return Err(
            "verified VFR draft requires a common native picture raster; no implicit scaling"
                .into(),
        );
    }
    let frame_bytes = (raster.0 as usize)
        .checked_mul(raster.1 as usize)
        .and_then(|n| n.checked_mul(3))
        .map(|n| n / 2)
        .ok_or("VFR draft raster byte overflow")?;
    let selected_count = inputs.values().map(|i| i.ordinals.len()).sum::<usize>();
    let selected_bytes = selected_count
        .checked_mul(frame_bytes)
        .ok_or("VFR draft selected byte overflow")?;
    let record_bytes = plans
        .len()
        .checked_mul(frame_bytes)
        .ok_or("VFR draft output byte overflow")?;
    let input_bytes = inputs
        .values()
        .try_fold(0u64, |sum, i| {
            sum.checked_add(i.q.source.stamp.bytes)?
                .checked_add(i.q.proxy.stamp.bytes)
        })
        .ok_or("VFR draft source byte overflow")?;
    if selected_bytes > MAX_SELECTED_BYTES
        || record_bytes > MAX_RECORD_BYTES
        || input_bytes > MAX_INPUT_BYTES
    {
        return Err("verified VFR draft exceeds bounded native decode/record/input byte budgets; shorten the range".into());
    }
    crate::resource_limits::reserve(
        selected_bytes
            .checked_add(
                frame_bytes
                    .checked_mul(8)
                    .ok_or("draft working set overflow")?,
            )
            .ok_or("draft working set overflow")?,
    )?;
    let deadline = Instant::now()
        .checked_add(Duration::from_secs(crate::guard::limits().export_timeout_s))
        .ok_or("VFR draft deadline overflow")?;
    let mut tags: Option<[String; 5]> = None;
    // Verify *all* touched original/proxy identities and actual native
    // clocks before any selected payload extraction or staged destination.
    for input in inputs.values() {
        input.check_files()?;
        verify_vfr_packet_clock(&input.proxy, input.v, deadline)?;
        let native = native_mode(&input.proxy, deadline, true, true)?;
        if (
            native.width,
            native.height,
            native.num,
            native.den,
            native.frames,
        ) != (
            input.q.width,
            input.q.height,
            input.q.fps_num,
            input.q.fps_den,
            input.q.frames,
        ) {
            return Err(
                "verified VFR draft proxy native metadata differs from certified record".into(),
            );
        }
        if tags.as_ref().is_some_and(|t| t != &native.tags) {
            return Err("verified VFR draft requires identical explicit SDR color/chroma tags; no implicit color conversion".into());
        }
        if tags.is_none() {
            tags = Some(native.tags);
        }
    }
    let tags = tags.ok_or("missing VFR draft color metadata")?;
    for input in inputs.values_mut() {
        input.read_native(frame_bytes, deadline)?;
    }
    let tmp = loop {
        let path = dest
            .parent()
            .ok_or("missing VFR draft destination parent")?
            .join(format!(
                ".kimo-vfr-track-draft-{}-{}.mp4",
                std::process::id(),
                super::super::NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
            ));
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
        {
            Ok(_) => break super::super::Temp(path),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                crate::guard::check();
                remaining(deadline)?;
            }
            Err(e) => return Err(e.to_string()),
        }
    };
    let mut cmd = Command::new("ffmpeg");
    cmd.args([
        "-v",
        "error",
        "-xerror",
        "-nostdin",
        "-y",
        "-threads",
        "1",
        "-protocol_whitelist",
        "file,pipe",
        "-format_whitelist",
        "rawvideo",
        "-f",
        "rawvideo",
        "-pix_fmt",
        "yuv420p",
        "-s",
        &format!("{}x{}", raster.0, raster.1),
        "-framerate",
        &format!("{}/{}", rate.num, rate.den),
    ]);
    // The raw pipe has no embedded color metadata. Declare the *input*
    // explicitly as well as output; otherwise FFmpeg may remap native YUV
    // limited-range codes and x264 may omit the primaries/transfer VUI.
    for (i, tag) in tags.iter().enumerate() {
        cmd.args([TAG_ARGS[i], tag]);
    }
    cmd.args([
        "-i",
        "pipe:0",
        "-map",
        "0:v:0",
        "-an",
        "-sn",
        "-dn",
        "-map_metadata",
        "-1",
        // Native admission already requires 1:1 sample aspect. The raw
        // pipe has no SAR header, so attach the identical metadata without
        // a rescale or any modification to the selected picture words.
        "-vf",
        "setsar=1",
        "-filter_threads",
        "1",
        "-c:v",
        "libx264",
        "-qp",
        "0",
        "-preset",
        "veryfast",
        "-g",
        "1",
        "-bf",
        "0",
        "-pix_fmt",
        "yuv420p",
        "-threads:v",
        "1",
    ]);
    for (i, tag) in tags.iter().enumerate() {
        cmd.args([TAG_ARGS[i], tag]);
    }
    cmd.args([
        "-x264-params",
        &format!(
            "colorprim={}:transfer={}:colormatrix={}",
            tags[2], tags[3], tags[1]
        ),
        "-enc_time_base",
        &format!("{}:{}", rate.den, rate.num),
        "-video_track_timescale",
        &rate.num.to_string(),
        "-fps_mode",
        "passthrough",
        "-fs",
        &MAX_FILE_BYTES.to_string(),
        "-f",
        "mp4",
    ])
    .arg(&tmp.0);
    let mut encoder =
        crate::color::process::EncodeStream::new(&mut cmd, frame_bytes, remaining(deadline)?)?;
    let mut expected = Vec::with_capacity(plans.len());
    for (asset, ordinal) in &plans {
        let i = &inputs[asset];
        encoder.write(i.words(*ordinal, frame_bytes)?.to_vec())?;
        expected.push(i.v.native_yuv420p_frame_sha256[*ordinal].clone());
    }
    encoder.finish()?;
    drop(encoder);
    if super::super::stamp(&tmp.0)?.bytes > MAX_FILE_BYTES {
        return Err("verified VFR draft exceeds output file budget".into());
    }
    let output = native_mode(&tmp.0, deadline, true, false)?;
    if (
        output.width,
        output.height,
        output.num,
        output.den,
        output.frames,
        &output.tags,
    ) != (
        raster.0,
        raster.1,
        rate.num as u32,
        rate.den as u32,
        plans.len(),
        &tags,
    ) {
        return Err(
            "verified VFR draft output differs in exact record clock, raster, color or count"
                .into(),
        );
    }
    if native_hashes(&tmp.0, &output, deadline)? != expected {
        return Err(
            "verified VFR draft output did not preserve every selected native picture hash".into(),
        );
    }
    let output_fp = fingerprint(&tmp.0)?;
    let mut sources = Vec::with_capacity(inputs.len());
    for (id, input) in &inputs {
        input.check_files()?;
        sources.push(serde_json::json!({"asset_id":id,"original_sha256":input.q.source.sha256,"proxy_sha256":input.q.proxy.sha256,"native_ordinals_decoded":input.ordinals.len()}));
    }
    remaining(deadline)?;
    crate::guard::check();
    let path = dest.to_str().ok_or("non-UTF8 VFR draft output path")?;
    let result = serde_json::json!({"path":path,"track_id":track_id,"record_in_frame":first,"record_out_exclusive_frame":end,
        "record_rate_num":rate.num,"record_rate_den":rate.den,"width":raster.0,"height":raster.1,"frames":plans.len(),
        "source_monitor_only":true,"timeline_proxy_substitution":false,"draft_only":true,"audio":false,"native_lossless":true,
        "all_intra":true,"pixel_format":"yuv420p","color_tags":tags,"output_sha256":output_fp.sha256,"file_bytes":output_fp.stamp.bytes,
        "native_selected_unique_picture_bytes":selected_bytes,"native_output_picture_bytes":record_bytes,"source_assets":sources,"record_frames":records});
    std::fs::hard_link(&tmp.0, &dest)
        .map_err(|e| format!("cannot publish verified VFR draft without overwrite: {e}"))?;
    Ok(result)
}
