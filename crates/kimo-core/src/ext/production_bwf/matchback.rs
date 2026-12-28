//! Reviewed editorial guide -> original field-recorder channel matchback.
//! Exact original native words are the match oracle, never names alone or a
//! guessed record-time/timecode offset. One immutable, straight guide lane;
//! the result is a separate editable sound-post project, not a mixed bounce.
use super::*;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

const MAX_TAKES: usize = 8;
const MAX_CUTS: usize = 64;
const MAX_LANES: usize = 8;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    guide_track_id: String,
    dest_dir: String,
    takes: Vec<Take>,
    handle_before: u64,
    handle_after: u64,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Take {
    guide_asset_id: String,
    expected_guide_sha256: String,
    source_path: String,
    expected_source_sha256: String,
    guide_source_start_native_sample: u64,
    guide_interleave_index: u32,
    guide_recorder_channel_index: u32,
    channels: Vec<Selection>,
}
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Selection {
    lane: String,
    interleave_index: u32,
    recorder_channel_index: u32,
}
struct Cut {
    clip: Arc<Clip>,
    record: u64,
    count: u64,
}
struct Paths {
    guide: PathBuf,
    source: PathBuf,
    guide_bytes: u64,
    source_bytes: u64,
    source_name: String,
}
struct Audit {
    live: PathBuf,
    local: PathBuf,
    bytes: u64,
    hash: String,
}
fn sha(s: &str) -> bool {
    s.len() == 64
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}
fn lane_name(s: &str) -> bool {
    !s.trim().is_empty() && s.trim() == s && s.len() <= 128 && !s.chars().any(char::is_control)
}
fn plain_audio(c: &Clip) -> Result<bool, String> {
    let mut audio = c.audio.clone();
    audio.native_pcm_clock = None;
    Ok(serde_json::to_value(&audio).map_err(|e| e.to_string())?
        == serde_json::to_value(Audio::default()).map_err(|e| e.to_string())?)
}
fn exact_seconds(value: f64, rate: u32) -> Result<u64, String> {
    native_pcm::samples(value, rate).map_err(|e| e.to_string())
}
fn track_cuts(p: &Project, req: &Request) -> Result<(Vec<Vec<Cut>>, u64, String), String> {
    let track = p
        .tracks
        .iter()
        .find(|t| t.id == req.guide_track_id)
        .ok_or("explicit top-level dialogue guide track not found")?;
    if track.clips.is_empty()
        || track.clips.len() > MAX_CUTS
        || p.editorial
            .multicams
            .values()
            .any(|m| m.track_id == track.id)
        || p.surround_mix.is_some()
        || p.master_speech_level != 0.
        || p.track_mix
            .get(&track.id)
            .is_some_and(|m| m.gain_db != 0. || m.pan != 0. || !m.effects.is_empty())
    {
        return Err("matchback requires one ordinary guide lane with 1..64 straight edits and no guide/master processing or managed multicam".into());
    }
    let mut sorted = Vec::new();
    let mut ids = BTreeSet::new();
    for c in &track.clips {
        crate::guard::check();
        let Source::Media { asset } = &c.source else {
            return Err("matchback guide needs original top-level audio media".into());
        };
        let idx = req
            .takes
            .iter()
            .position(|t| &t.guide_asset_id == asset)
            .ok_or("guide edit has no explicit reviewed source binding")?;
        if !ids.insert(&c.id)
            || !c
                .props
                .get("audio_only")
                .is_some_and(|q| q.base == 1. && q.keys.is_empty() && q.expr.is_empty())
            || c.speed != 1.
            || c.speed_curve.is_some()
            || c.analytic_speed_curve.is_some()
            || c.time_remap.is_some()
            || c.reverse_picture.is_some()
            || !matches!(c.time_mode, TimeMode::Normal)
            || !c.speed_blend.is_off()
            || c.transition_in.is_some()
            || c.parent.is_some()
            || !plain_audio(c)?
            || crate::av_link::is_member(p, &c.id)
            || p.links.iter().any(|l| l.clip_id == c.id)
            || p.expr_scripts.iter().any(|e| e.clip_id == c.id)
        {
            return Err(format!(
                "guide clip {} must be a straight enabled unity audio-only edit without retime, fades, processing, linked control or split offset",
                c.id
            ));
        }
        let record = exact_seconds(c.start, 48000)?;
        let count = exact_seconds(c.duration, 48000)?;
        let end = record
            .checked_add(count)
            .filter(|n| count > 0 && *n <= MAX_PROJECT_SECONDS * 48000)
            .ok_or("guide edit outside nonempty 300-second bounded record extent")?;
        sorted.push((record, end, idx, c.clone()));
    }
    sorted.sort_by(|a, b| (a.0, a.1, &a.3.id).cmp(&(b.0, b.1, &b.3.id)));
    let mut last = 0;
    let mut per_take = (0..req.takes.len()).map(|_| vec![]).collect::<Vec<_>>();
    for (record, end, idx, c) in sorted {
        if record < last {
            return Err(
                "overlapping guide record cuts are not an exact straight dialogue turnover".into(),
            );
        }
        last = end;
        per_take[idx].push(Cut {
            clip: c,
            record,
            count: end - record,
        });
    }
    if per_take.iter().any(Vec::is_empty) {
        return Err(
            "every reviewed take binding must be used by a selected actual guide cut".into(),
        );
    }
    if last > (crate::guard::limits().max_duration_s * 48000.) as u64
        || last.saturating_mul(2) > crate::guard::effective_limits().max_samples
    {
        return Err("guide record exceeds session time/sample limit".into());
    }
    let cut_hash = sha256_hex(&serde_json::to_vec(track).map_err(|e| e.to_string())?);
    Ok((per_take, last, cut_hash))
}
/// Refuse unbounded, ambiguous, or unused inputs before copying or hashing.
fn bindings(p: &Project, req: &Request) -> Result<(Vec<Paths>, Vec<String>, u64), String> {
    if req.takes.is_empty()
        || req.takes.len() > MAX_TAKES
        || req.handle_before > 120 * 96000
        || req.handle_after > 120 * 96000
    {
        return Err("matchback take count/explicit native handle bound exceeded".into());
    }
    let lanes = req.takes[0]
        .channels
        .iter()
        .map(|q| q.lane.clone())
        .collect::<Vec<_>>();
    if lanes.is_empty()
        || lanes.len() > MAX_LANES
        || lanes.iter().any(|n| !lane_name(n))
        || lanes.iter().collect::<BTreeSet<_>>().len() != lanes.len()
    {
        return Err("matchback needs 1..8 distinct explicit nonempty editable lane labels".into());
    }
    let mut asset_ids = BTreeSet::new();
    let mut digests = BTreeSet::new();
    let mut files = Vec::new();
    // Reserve the complete maximum project AND manifest bytes before inputs.
    let mut total = 2 * MAX_MANIFEST as u64;
    for t in &req.takes {
        if !sha(&t.expected_guide_sha256)
            || !sha(&t.expected_source_sha256)
            || !asset_ids.insert(&t.guide_asset_id)
            || !digests.insert(&t.expected_guide_sha256)
            || !digests.insert(&t.expected_source_sha256)
        {
            return Err("matchback requires distinct reviewed guide and original full SHA256 identities per take".into());
        }
        if t.channels.iter().map(|q| &q.lane).ne(lanes.iter())
            || t.guide_interleave_index == 0
            || t.guide_recorder_channel_index == 0
            || t.channels.iter().any(|q| {
                q.interleave_index == t.guide_interleave_index
                    || q.recorder_channel_index == t.guide_recorder_channel_index
            })
        {
            return Err("every take must explicitly map the same ordered alternate lanes, not the guide channel".into());
        }
        let a = p
            .assets
            .get(&t.guide_asset_id)
            .ok_or("guide binding asset missing")?;
        let pin = p
            .editorial
            .pinned_media
            .get(&t.guide_asset_id)
            .ok_or("matchback guide requires a reviewed full original pin")?;
        if a.width != 0
            || a.height != 0
            || pin.width != 0
            || pin.height != 0
            || !matches!(pin.extension.as_str(), "wav" | "wave")
            || pin.sha256 != t.expected_guide_sha256
            || pin.bytes > (64 << 20)
        {
            return Err(
                "reviewed guide WAV pin/asset must match the explicit native mono source identity"
                    .into(),
            );
        }
        let guide = PathBuf::from(p.resolve(&a.path));
        let source = PathBuf::from(p.resolve(&t.source_path));
        let (guide_bytes, _) = stamp(&fs::symlink_metadata(&guide).map_err(io)?)?;
        let (source_bytes, _) = stamp(&fs::symlink_metadata(&source).map_err(io)?)?;
        if guide_bytes != pin.bytes {
            return Err("reviewed guide original byte length changed".into());
        }
        let source_name = source
            .file_name()
            .and_then(|n| n.to_str())
            .filter(|n| !n.is_empty() && n.len() <= 1024 && !n.chars().any(char::is_control))
            .ok_or("reviewed original filename outside bounded UTF-8 profile")?
            .to_owned();
        total = total
            .checked_add(guide_bytes)
            .and_then(|n| n.checked_add(source_bytes))
            .filter(|n| *n <= MAX_PACKAGE_BYTES)
            .ok_or("matchback input snapshots exceed 512 MiB aggregate package bound")?;
        files.push(Paths {
            guide,
            source,
            guide_bytes,
            source_bytes,
            source_name,
        });
    }
    Ok((files, lanes, total))
}
fn metadata(r: &wire::Recording, label: &str) -> Result<ixml::Meta, String> {
    if !r.blocked.is_empty() {
        return Err(format!(
            "unsafe {label} BWF metadata: {}",
            r.blocked.join("; ")
        ));
    }
    let m = read_meta(r)?
        .ok_or_else(|| format!("{label} BWF requires actual complete iXML TRACK_LIST"))?;
    if !m.blocked.is_empty() {
        return Err(format!(
            "unsafe {label} iXML metadata: {}",
            m.blocked.join("; ")
        ));
    }
    Ok(m)
}
fn check_mapping(
    t: &Take,
    src: &wire::Recording,
    sm: &ixml::Meta,
    g: &wire::Recording,
    gm: &ixml::Meta,
) -> Result<(), String> {
    let last = t
        .guide_source_start_native_sample
        .checked_add(g.frames)
        .filter(|n| *n <= src.frames)
        .ok_or("guide native source mapping exceeds actual polyphonic recording")?;
    if src.format.channels < 2
        || g.format.channels != 1
        || src.format.rate != g.format.rate
        || src.bext.date != g.bext.date
        || !date(&src.bext.date)
        || src
            .bext
            .reference
            .checked_add(t.guide_source_start_native_sample)
            != Some(g.bext.reference)
        || src
            .bext
            .reference
            .checked_add(last)
            .is_none_or(|n| n > wire::day(src.format.rate))
    {
        return Err("guide/original must agree on actual native rate, mono/poly layout, BWF date and exact declared sample-reference offset (no clock inference)".into());
    }
    let tracks = sm.report["tracks"]
        .as_array()
        .ok_or("original actual iXML track map missing")?;
    let source = tracks
        .iter()
        .find(|q| q["interleave_index"] == t.guide_interleave_index)
        .ok_or("guide physical column missing in original iXML")?;
    let guide = gm.report["tracks"]
        .as_array()
        .filter(|tr| tr.len() == 1)
        .and_then(|tr| tr.first())
        .ok_or("guide actual mono iXML track map missing")?;
    if source["channel_index"] != t.guide_recorder_channel_index
        || guide["channel_index"] != t.guide_recorder_channel_index
        || guide["interleave_index"] != 1
        || guide["name"] != source["name"]
        || guide["function"] != source["function"]
    {
        return Err("guide recorder/physical identity, declared name or function differs from original iXML".into());
    }
    let original_uid = sm.report["FILE_UID"].as_str();
    let parent_uid = gm.report["history"]["PARENT_UID"].as_str();
    if parent_uid.is_some_and(|x| Some(x) != original_uid)
        || gm.report["FILE_UID"]
            .as_str()
            .is_some_and(|x| Some(x) == original_uid)
    {
        return Err(
            "guide iXML file/parent UID contradicts actual original recorder lineage".into(),
        );
    }
    Ok(())
}
/// Full guide-native word comparison from the two already SHA-verified
/// immutable private snapshots. Similar-looking PCM or matching timestamps
/// alone do not qualify; a one-bit difference anywhere in the guide refuses.
fn guide_words(
    poly: &Path,
    src: &wire::Recording,
    mono: &Path,
    g: &wire::Recording,
    t: &Take,
) -> Result<(), String> {
    let (mut a, astamp) = guarded_input(poly)?;
    let (mut b, bstamp) = guarded_input(mono)?;
    if astamp.0 != src.bytes || bstamp.0 != g.bytes {
        return Err("reviewed guide/original snapshot size changed".into());
    }
    let align = src.format.align();
    let at = (t.guide_interleave_index as usize - 1) * 3;
    let offset = src
        .data_offset
        .checked_add(
            t.guide_source_start_native_sample
                .checked_mul(align)
                .ok_or("guide origin seek overflow")?,
        )
        .ok_or("guide origin seek overflow")?;
    a.seek(SeekFrom::Start(offset)).map_err(io)?;
    b.seek(SeekFrom::Start(g.data_offset)).map_err(io)?;
    let frame_bytes = align as usize;
    crate::resource_limits::reserve(FRAME_BLOCK * (frame_bytes + 3) + 65536)?;
    let mut pb = vec![0u8; FRAME_BLOCK * frame_bytes];
    let mut mb = vec![0u8; FRAME_BLOCK * 3];
    let mut hash = Sha256::new();
    let mut left = g.frames;
    while left > 0 {
        crate::guard::check();
        let n = left.min(FRAME_BLOCK as u64) as usize;
        a.read_exact(&mut pb[..n * frame_bytes]).map_err(io)?;
        b.read_exact(&mut mb[..n * 3]).map_err(io)?;
        for (x, y) in pb[..n * frame_bytes]
            .chunks_exact(frame_bytes)
            .zip(mb[..n * 3].chunks_exact(3))
        {
            if &x[at..at + 3] != y {
                return Err(
                    "guide raw native PCM differs from reviewed original physical column".into(),
                );
            }
        }
        hash.update(&mb[..n * 3]);
        left -= n as u64;
    }
    if hash.finish_hex() != g.pcm_hash
        || !unchanged(&a, poly, astamp)?
        || !unchanged(&b, mono, bstamp)?
    {
        return Err(
            "guide raw PCM or reviewed snapshot identity changed during exact word comparison"
                .into(),
        );
    }
    Ok(())
}
struct Mapped<'a> {
    cut: &'a Cut,
    guide_in: u64,
    original_in: u64,
    original_out: u64,
}
fn mapped<'a>(
    cuts: &'a [Cut],
    t: &Take,
    clock: &native_pcm::Clock,
    src: &wire::Recording,
    before: u64,
    after: u64,
) -> Result<(Vec<Mapped<'a>>, wire::Crop, u64), String> {
    let rate = clock.rate;
    if rate == 96000 && (before < 128 || after < 128) {
        return Err(
            "96 kHz matchback requires at least 128 real native FIR handles on both sides".into(),
        );
    }
    let ratio = u64::from(rate) / 48000;
    let mut list = Vec::with_capacity(cuts.len());
    let mut first = u64::MAX;
    let mut last = 0;
    for cut in cuts {
        if cut
            .clip
            .audio
            .native_pcm_clock
            .as_ref()
            .is_some_and(|x| x != clock)
            || (rate == 96000 && cut.clip.audio.native_pcm_clock.is_none())
        {
            return Err("96 kHz guide edits require the actual pinned native PCM phase certificate; stale certificates refuse".into());
        }
        let guide_in = exact_seconds(cut.clip.in_point, rate)?;
        let count = cut
            .count
            .checked_mul(ratio)
            .ok_or("guide native cut length overflow")?;
        let guide_out = guide_in
            .checked_add(count)
            .filter(|n| *n <= clock.frames)
            .ok_or("actual guide edit exceeds its native PCM source")?;
        if rate == 96000
            && (guide_in < 128 || guide_out.checked_add(128).is_none_or(|n| n > clock.frames))
        {
            return Err(
                "96 kHz actual guide cut lacks real source FIR radius; no padded guide matchback"
                    .into(),
            );
        }
        let original_in = t
            .guide_source_start_native_sample
            .checked_add(guide_in)
            .ok_or("original guide mapping overflow")?;
        let original_out = original_in
            .checked_add(count)
            .ok_or("original guide extent overflow")?;
        first = first.min(
            original_in
                .checked_sub(before)
                .ok_or("insufficient original native handle before matched cut")?,
        );
        last = last.max(
            original_out
                .checked_add(after)
                .filter(|n| *n <= src.frames)
                .ok_or("insufficient original native handle after matched cut")?,
        );
        list.push(Mapped {
            cut,
            guide_in,
            original_in,
            original_out,
        });
    }
    let count = last
        .checked_sub(first)
        .filter(|n| *n > 0 && *n <= MAX_EXTRACT_SECONDS * u64::from(rate))
        .ok_or("matched per-take native handle union exceeds 120-second profile")?;
    let reference = src
        .bext
        .reference
        .checked_add(first)
        .filter(|n| *n < wire::day(rate))
        .ok_or("matched original reference crosses recorder day")?;
    if src
        .bext
        .reference
        .checked_add(last)
        .is_none_or(|n| n > wire::day(rate))
    {
        return Err("matched native handles cross recorder day".into());
    }
    Ok((
        list,
        wire::Crop {
            start: first,
            count,
        },
        reference,
    ))
}
fn verify_project(
    p: &Project,
    want: &Project,
    lanes: &[String],
    cuts: usize,
    end: u64,
    schema: u32,
) -> Result<(), String> {
    crate::buildinfo::validate_project_schema(p, schema)?;
    crate::guard::check_project(p, crate::guard::limits())?;
    native_pcm::validate_project(p)?;
    crate::media_pins::validate(p)?;
    if p.tracks.len() != lanes.len()
        || exact_seconds(p.duration(), 48000)? != end
        || p.tracks.iter().zip(lanes).any(|(t, name)| {
            t.name != *name || t.clips.len() != cuts || !t.muted || t.solo || t.locked
        })
        || p.assets.len() != want.assets.len()
        || p.fps != want.fps
        || p.width != want.width
        || p.height != want.height
    {
        return Err(
            "reopened matchback project differs from intended complete editable cut/lane geometry"
                .into(),
        );
    }
    for (track, expected) in p.tracks.iter().zip(&want.tracks) {
        if track.id != expected.id {
            return Err("reopened matchback track ID changed".into());
        }
        for (c, w) in track.clips.iter().zip(&expected.clips) {
            let clock = w
                .audio
                .native_pcm_clock
                .as_ref()
                .ok_or("intended matchback source lacks native clock")?;
            let Source::Media { asset } = &w.source else {
                return Err("intended matchback media missing".into());
            };
            if c.id != w.id
                || c.name != w.name
                || !matches!(&c.source,Source::Media{asset:a} if a==asset)
                || c.audio.native_pcm_clock.as_ref() != Some(clock)
                || !plain_audio(c)?
                || exact_seconds(c.start, 48000)? != exact_seconds(w.start, 48000)?
                || exact_seconds(c.duration, 48000)? != exact_seconds(w.duration, 48000)?
                || exact_seconds(c.in_point, clock.rate)? != exact_seconds(w.in_point, clock.rate)?
                || p.assets.get(asset).map(|a| &a.path) != want.assets.get(asset).map(|a| &a.path)
            {
                return Err(
                    "reopened matchback cut identity or native source address changed".into(),
                );
            }
        }
    }
    for id in p.assets.keys() {
        let expected = want
            .editorial
            .pinned_media
            .get(id)
            .ok_or("intended matchback pin missing")?;
        let actual = p
            .editorial
            .pinned_media
            .get(id)
            .ok_or("reopened matchback pin missing")?;
        if actual.sha256 != expected.sha256
            || actual.bytes != expected.bytes
            || actual.extension != expected.extension
        {
            return Err("reopened matchback original pin identity changed".into());
        }
        crate::media_pins::verify_asset(p, id)?;
    }
    Ok(())
}
fn run(ss: &mut Session, args: &Value) -> Result<Value, String> {
    use crate::ext::verified_project_package as publish;
    let req: Request = serde_json::from_value(args.clone())
        .map_err(|e| format!("invalid explicit matchback request: {e}"))?;
    let p = &ss.project;
    crate::guard::check_project(p, crate::guard::limits())?;
    crate::media_pins::validate(p)?;
    let dst = publish::destination(&req.dest_dir)?;
    let (paths, lane_names, mut total) = bindings(p, &req)?;
    let (per_take, end, guide_cut_hash) = track_cuts(p, &req)?;
    let cuts = per_take.iter().map(Vec::len).sum::<usize>();
    let rate = craft_timeline::time::FrameRate::from_f64(p.fps);
    if rate.as_f64() != p.fps || !(1.0..=120.).contains(&p.fps) {
        return Err("guide picture rate not an exact supported rational".into());
    }
    let mut stage = Stage::new(dst.parent().ok_or("missing matchback package parent")?)?;
    fs::create_dir(stage.0.join("takes")).map_err(io)?;
    let mut out = Project::fresh();
    out.name = "Original production sound guide matchback".into();
    out.width = p.width;
    out.height = p.height;
    out.fps = p.fps;
    out.base_dir = Some(stage.0.clone());
    for name in &lane_names {
        let id = out.gen_id("track");
        out.tracks.push(Track {
            id,
            name: name.clone(),
            clips: vec![],
            locked: false,
            muted: true,
            solo: false,
        });
    }
    let mut audits = Vec::new();
    let mut checks = Vec::new();
    let mut report_takes = Vec::new();
    let mut guide_total = 0u64;
    let mut native_total = 0u64;
    let mut source_uids = BTreeSet::new();
    for (i, ((t, paths), cuts)) in req.takes.iter().zip(paths).zip(per_take.iter()).enumerate() {
        crate::guard::check();
        let prefix = format!("takes/take-{:02}", i + 1);
        let folder = stage.0.join(&prefix);
        fs::create_dir(&folder).map_err(io)?;
        fs::create_dir(folder.join("media")).map_err(io)?;
        let original = folder.join("original.wav");
        let guide = folder.join("guide.wav");
        copy_hash(
            &paths.source,
            Some(&original),
            &t.expected_source_sha256,
            Some(paths.source_bytes),
        )?;
        copy_hash(
            &paths.guide,
            Some(&guide),
            &t.expected_guide_sha256,
            Some(paths.guide_bytes),
        )?;
        let src = wire::scan(&original, None)?;
        confirm(&src, Some(&t.expected_source_sha256))?;
        let sm = metadata(&src, "original")?;
        let g = wire::scan(&guide, None)?;
        confirm(&g, Some(&t.expected_guide_sha256))?;
        let gm = metadata(&g, "guide")?;
        check_mapping(t, &src, &sm, &g, &gm)?;
        for m in [&sm, &gm] {
            if let Some(uid) = m.report["FILE_UID"].as_str() {
                if !uid.is_empty() && !source_uids.insert(uid.to_owned()) {
                    return Err("duplicate declared guide/original iXML file UID across distinct reviewed takes".into());
                }
            }
        }
        let clock = native_pcm::inspect_source(&guide, g.bytes, &g.hash)?;
        if clock.channels != 1
            || clock.bits != 24
            || clock.float
            || clock.rate != g.format.rate
            || clock.frames != g.frames
        {
            return Err("guide native source certificate differs from actual BWF PCM".into());
        }
        guide_words(&original, &src, &guide, &g, t)?;
        guide_total = guide_total
            .checked_add(g.frames)
            .ok_or("guide verified word count overflow")?;
        let (mapping, crop, reference) =
            mapped(cuts, t, &clock, &src, req.handle_before, req.handle_after)?;
        let n = crop
            .count
            .checked_mul(t.channels.len() as u64)
            .ok_or("alternate native word budget overflow")?;
        native_total = native_total
            .checked_add(n)
            .ok_or("alternate aggregate native word budget overflow")?;
        if native_total.saturating_add(guide_total) > crate::guard::effective_limits().max_samples {
            return Err("matchback aggregate native sample budget exceeded".into());
        }
        let src = wire::scan(&original, Some(crop))?;
        confirm(&src, Some(&t.expected_source_sha256))?;
        let selection = json!({"channels":t.channels.iter().map(|q|json!({"interleave_index":q.interleave_index,"recorder_channel_index":q.recorder_channel_index})).collect::<Vec<_>>()});
        let mut rows = selections(&selection, &sm, &src, reference, &paths.source_name)?;
        // Exact upper/binary size of every RIFF member including metadata,
        // headers, fact count and alignment pad, before allocating/writing it.
        let chunk_size = |n: u64| 8 + n + (n & 1);
        let mut predicted = Vec::with_capacity(rows.len());
        for row in &rows {
            let wav = 12
                + chunk_size(row.bext.len() as u64)
                + chunk_size(row.fmt.len() as u64)
                + chunk_size(row.ixml.len() as u64)
                + chunk_size(crop.count * 3)
                + if src.fact { 12 } else { 0 };
            total=total.checked_add(wav).filter(|n|*n<=MAX_PACKAGE_BYTES)
                .ok_or("matchback combined source and exact derived RIFF metadata/PCM exceed 512 MiB package bound")?;
            predicted.push(wav);
        }
        write_mono(&original, &folder, &src, crop, &mut rows)?;
        verify_mono(&folder, &src, crop, reference, &mut rows)?;
        if rows
            .iter()
            .zip(predicted)
            .any(|(r, bytes)| r.wav_bytes != bytes)
        {
            return Err("derived RIFF size differs from admitted native package budget".into());
        }
        let mut row_report = Vec::new();
        let ratio = u64::from(clock.rate) / 48000;
        for (lane, row) in rows.iter_mut().enumerate() {
            row.path = format!("{prefix}/{}", row.path);
            row.asset = out.gen_id("asset");
            row.track = out.tracks[lane].id.clone();
            install_channel_asset(&mut out, row, clock.rate, crop.count);
            let mut edits = Vec::new();
            for m in &mapping {
                row.clip = out.gen_id("clip");
                let derived = m.original_in - crop.start;
                let mut c = channel_clip(row, m.cut.record, m.cut.count, derived, clock.rate);
                // The caller's lane label is not inferred from the actual recorder
                // role. Keep both identities, even if recorder numbers differ by take.
                c.name = Some(format!(
                    "{} / take {:02} / {} [{}]",
                    lane_names[lane],
                    i + 1,
                    row.label,
                    row.clip
                ));
                out.tracks[lane].clips.push(Arc::new(c));
                edits.push(json!({"guide_clip_id":m.cut.clip.id,"clip_id":row.clip,"track_id":row.track,"record_start_sample":m.cut.record,
                    "record_out_exclusive_sample":m.cut.record+m.cut.count,"guide_source_in_native_sample":m.guide_in,"guide_source_out_exclusive_native_sample":m.guide_in+m.cut.count*ratio,
                    "original_source_in_native_sample":m.original_in,"original_source_out_exclusive_native_sample":m.original_out,
                    "derived_source_in_native_sample":derived,"derived_source_out_exclusive_native_sample":derived+m.cut.count*ratio}));
            }
            checks.push((
                row.path.clone(),
                row.wav_bytes,
                row.clock
                    .clone()
                    .ok_or("missing verified native derived clock")?,
            ));
            row_report.push(json!({"lane":lane_names[lane],"track_id":row.track,"asset_id":row.asset,"source_interleave_index":row.physical,"source_recorder_channel_index":row.recorder,
                "declared_source_track":row.declared,"derived_interleave_index":1,"derived_recorder_channel_index":row.recorder,"wav":row.path,"wav_bytes":row.wav_bytes,"wav_sha256":row.wav_hash,
                "native_pcm_sha256":row.pcm_hash,"sample_frames":crop.count,"derived_time_reference_native_samples":reference,"edits":edits}));
        }
        audits.push(Audit {
            live: paths.source,
            local: original,
            bytes: src.bytes,
            hash: src.hash.clone(),
        });
        audits.push(Audit {
            live: paths.guide,
            local: guide,
            bytes: g.bytes,
            hash: g.hash.clone(),
        });
        report_takes.push(json!({"guide_asset_id":t.guide_asset_id,"guide_wav":format!("{prefix}/guide.wav"),"guide_file_sha256":g.hash,"guide_metadata":report(&g,Some(&gm)),
            "guide_source_start_native_sample":t.guide_source_start_native_sample,"guide_interleave_index":t.guide_interleave_index,"guide_recorder_channel_index":t.guide_recorder_channel_index,
            "whole_guide_words_exact":g.frames,"original_wav":format!("{prefix}/original.wav"),"original_filename":paths.source_name,"original_file_sha256":src.hash,"original_metadata":report(&src,Some(&sm)),
            "source_native_rate":clock.rate,"extracted_source_in_native_sample":crop.start,"extracted_source_out_exclusive_native_sample":crop.start+crop.count,"selected_interleaved_native_pcm_sha256":src.selected_hash,
            "handle_before_native_samples":req.handle_before,"handle_after_native_samples":req.handle_after,"channels":row_report}));
        publish::sync_dir(&folder.join("media"))?;
        publish::sync_dir(&folder)?;
    }
    for tr in &mut out.tracks {
        tr.clips.sort_by(|a, b| a.start.total_cmp(&b.start));
    }
    let schema = crate::buildinfo::project_schema_version(&out);
    verify_project(&out, &out, &lane_names, cuts, end, schema)?;
    #[derive(Serialize)]
    struct Saved<'a> {
        kimo: Option<Value>,
        #[serde(flatten)]
        project: &'a Project,
    }
    let bytes = serde_json::to_vec_pretty(&Saved {
        kimo: crate::buildinfo::saved_block_version(&mut None, schema),
        project: &out,
    })
    .map_err(|e| e.to_string())?;
    let path = stage.0.join("sound.kimo");
    let project_hash = write_exact(&path, &bytes)?;
    let stored = read_metadata(&path, bytes.len())?;
    if sha256_hex(&stored) != project_hash {
        return Err("matchback saved sound project changed during reopen".into());
    }
    let mut reopened: Project = serde_json::from_slice(&stored).map_err(|e| e.to_string())?;
    reopened.base_dir = Some(stage.0.clone());
    verify_project(&reopened, &out, &lane_names, cuts, end, schema)?;
    let manifest = json!({"schema":"kimo.verified-production-guide-matchback.1","guide_track_id":req.guide_track_id,"guide_track_sha256":guide_cut_hash,"guide_cut_count":cuts,"record_rate":48000,
        "guide_record_out_exclusive_sample":end,"record_policy":"actual guide clip edit lattice and gaps, not BWF time-of-day placement; no inferred sync or processing",
        "source_policy":"complete reviewed guide PCM word correspondence to explicitly declared original physical column; preserve actual BWF/iXML and alternate native source handles",
        "lane_policy":"explicit caller labels, all independent alternate tracks initially muted; no summed mic recommendation",
        "lanes":lane_names,"takes":report_takes,"native_alternate_words_verified":native_total,"native_guide_words_matched":guide_total,
        "picture_rate_num":rate.num,"picture_rate_den":rate.den,"project":"sound.kimo","project_sha256":project_hash,"project_schema_version":schema});
    let manifest_bytes = serde_json::to_vec_pretty(&manifest).map_err(|e| e.to_string())?;
    let mh = write_exact(&stage.0.join("matchback-map.json"), &manifest_bytes)?;
    for a in audits {
        copy_hash(&a.live, None, &a.hash, Some(a.bytes))?;
        copy_hash(&a.local, None, &a.hash, Some(a.bytes))?;
    }
    for (path, bytes, clock) in checks {
        if native_pcm::inspect_source(&stage.0.join(path), bytes, &clock.sha256)? != clock {
            return Err("derived alternate source changed before publication".into());
        }
    }
    publish::sync_dir(&stage.0.join("takes"))?;
    publish::sync_dir(&stage.0)?;
    crate::guard::check();
    publish::publish(&stage.0, &dst)?;
    stage.1 = true;
    Ok(crate::buildinfo::stamp(
        json!({"directory":dst,"project":dst.join("sound.kimo"),"manifest":dst.join("matchback-map.json"),"manifest_sha256":mh,"project_sha256":project_hash,
        "guide_cut_count":cuts,"alternate_edit_count":cuts*lane_names.len(),"native_alternate_words_verified":native_total,"native_guide_words_matched":guide_total,
        "lane_count":lane_names.len(),"record_out_exclusive_sample":end,"all_tracks_initially_muted":true,"guide_originals_byte_exact":true,"field_originals_byte_exact":true,"source_pcm_transcoded":false,"project_changed":false,"guide_sync_inferred":false}),
    ))
}
pub(super) fn command() -> Command {
    let sha = json!({"type":"string","pattern":"^[0-9a-f]{64}$"});
    let handle = json!({"type":"integer","minimum":0,"maximum":11520000});
    let channel = json!({"type":"object","additionalProperties":false,"required":["lane","interleave_index","recorder_channel_index"],"properties":{
        "lane":{"type":"string","minLength":1,"maxLength":128},"interleave_index":{"type":"integer","minimum":1,"maximum":8},"recorder_channel_index":{"type":"integer","minimum":1,"maximum":4294967295u64}}});
    let take = json!({"type":"object","additionalProperties":false,"required":["guide_asset_id","expected_guide_sha256","source_path","expected_source_sha256","guide_source_start_native_sample","guide_interleave_index","guide_recorder_channel_index","channels"],"properties":{
        "guide_asset_id":{"type":"string"},"expected_guide_sha256":sha.clone(),"source_path":{"type":"string"},"expected_source_sha256":sha,
        "guide_source_start_native_sample":{"type":"integer","minimum":0,"maximum":8294400000u64},"guide_interleave_index":{"type":"integer","minimum":1,"maximum":8},"guide_recorder_channel_index":{"type":"integer","minimum":1,"maximum":4294967295u64},"channels":{"type":"array","minItems":1,"maxItems":MAX_LANES,"items":channel}}});
    let mut schema = obj(
        vec![
            (
                "guide_track_id",
                s("explicit top-level straight dialogue guide lane"),
            ),
            (
                "dest_dir",
                s("new absolute portable sound turnover directory, create-only"),
            ),
            (
                "takes",
                json!({"type":"array","minItems":1,"maxItems":MAX_TAKES,"items":take}),
            ),
            ("handle_before", handle.clone()),
            ("handle_after", handle),
        ],
        &[
            "guide_track_id",
            "dest_dir",
            "takes",
            "handle_before",
            "handle_after",
        ],
    );
    schema["additionalProperties"] = json!(false);
    Command {
        name: "conform_production_sound_guide",
        mutates: false,
        description: "Verified editorial dialogue guide matchback: conform every straight native PCM24 mono guide cut to its explicitly reviewed original polyphonic production BWF alternate channels. Complete guide words must equal the actual declared source column with exact native BWF time offset and recorder identity. Preserves reordered/repeated cuts, gaps, exact 48k record positions and native 48/96k source phase, real source handles, actual recorder labels and metadata. New atomic portable pinned editable sound project, independent muted lanes, full guide and field originals, auditable manifest. No live project changes, inferred sync, retimes or mixed bounce.",
        schema,
        run,
    }
}
