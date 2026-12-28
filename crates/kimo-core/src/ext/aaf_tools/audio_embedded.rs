//! Strict consolidated, self-contained AAF sound editorial transfer. The
//! original planning contract is shared with linked AAF. The only difference
//! is a bounded exact PCM copy and an explicit rebase of each source address.
use super::*;
use crate::deps::{Sha256, sha256_hex};

const MAX_ESSENCE: usize = 16 << 20;
pub(super) const MAX_EMBEDDED_EDITS: usize = 2048;
pub(super) const MAX_EMBEDDED_SOURCES: usize = 256;
const MAX_ORIGINAL_BYTES: u64 = 4 << 30;
const IO_BLOCK: usize = 64 << 10;

fn original_cap() -> usize {
    usize::try_from(MAX_ORIGINAL_BYTES).unwrap_or(usize::MAX)
}
fn regular_stamp(path: &Path) -> Result<(u64, std::time::SystemTime), String> {
    super::super::audio_ingest::regular_stamp(
        &std::fs::symlink_metadata(path).map_err(|e| e.to_string())?,
        original_cap(),
    )
}
/// Refuse symlink/reparse/special inputs before canonicalization would erase
/// the evidence. Recheck the entered name and the canonical name afterwards.
pub(super) fn canonical_original(path: &Path) -> Result<PathBuf, String> {
    let before = regular_stamp(path)?;
    let canonical =
        std::fs::canonicalize(path).map_err(|e| format!("embedded original unavailable: {e}"))?;
    if regular_stamp(path)? != before || regular_stamp(&canonical)? != before {
        return Err("embedded original regular pathname changed during resolution".into());
    }
    Ok(canonical)
}
fn matches_stamp(
    s: (u64, std::time::SystemTime),
    want: &crate::proxy::Stamp,
) -> Result<bool, String> {
    let modified =
        s.1.duration_since(std::time::UNIX_EPOCH)
            .map_err(|e| e.to_string())?
            .as_nanos()
            .to_string();
    Ok(s.0 == want.bytes && modified == want.modified_ns)
}
pub(super) fn open_original(
    path: &Path,
    want: &crate::proxy::Stamp,
) -> Result<std::fs::File, String> {
    let (file, stamp) = super::super::audio_ingest::input(path, original_cap())?;
    if !matches_stamp(stamp, want)? {
        return Err("embedded original regular handle differs from planned source stamp".into());
    }
    Ok(file)
}
pub(super) fn check_original_handle(
    file: &std::fs::File,
    path: &Path,
    want: &crate::proxy::Stamp,
) -> Result<(), String> {
    let handle = super::super::audio_ingest::regular_stamp(
        &file.metadata().map_err(|e| e.to_string())?,
        original_cap(),
    )?;
    if !matches_stamp(handle, want)? || !matches_stamp(regular_stamp(path)?, want)? {
        return Err("embedded original regular handle/path changed during read".into());
    }
    Ok(())
}
fn hash_original(path: &Path, want: &crate::proxy::Stamp) -> Result<String, String> {
    let mut file = open_original(path, want)?;
    let mut hash = Sha256::new();
    let mut buf = vec![0; IO_BLOCK];
    let mut remaining = want.bytes;
    while remaining > 0 {
        crate::guard::check();
        let n = remaining.min(buf.len() as u64) as usize;
        file.read_exact(&mut buf[..n]).map_err(|e| e.to_string())?;
        hash.update(&buf[..n]);
        remaining -= n as u64;
    }
    if file.read(&mut [0u8; 1]).map_err(|e| e.to_string())? != 0 {
        return Err("embedded original grew during bounded final SHA verification".into());
    }
    check_original_handle(&file, path, want)?;
    Ok(hash.finish_hex())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Span {
    start: i64,
    end: i64,
}
impl Span {
    fn with_handles(start: i64, len: i64, handles: i64, source_len: i64) -> Result<Self, String> {
        let first = start.checked_sub(handles).filter(|n| *n >= 0);
        let last = start
            .checked_add(len)
            .and_then(|n| n.checked_add(handles))
            .filter(|n| *n <= source_len);
        match (first, last) {
            (Some(start), Some(end)) if len > 0 && handles >= 0 && end > start => {
                Ok(Self { start, end })
            }
            _ => Err(
                "insufficient original native PCM for every explicitly requested AAF handle".into(),
            ),
        }
    }
    fn count(self) -> i64 {
        self.end - self.start
    }
    fn bytes(self, align: u64) -> Result<usize, String> {
        u64::try_from(self.count())
            .ok()
            .and_then(|n| n.checked_mul(align))
            .and_then(|n| usize::try_from(n).ok())
            .ok_or("embedded PCM extent overflow".into())
    }
}
fn union(mut spans: Vec<Span>) -> Vec<Span> {
    spans.sort_unstable();
    let mut merged: Vec<Span> = Vec::new();
    for s in spans {
        if let Some(last) = merged.last_mut() {
            if s.start <= last.end {
                last.end = last.end.max(s.end);
                continue;
            }
        }
        merged.push(s);
    }
    merged
}
fn align(w: &Wave) -> u64 {
    u64::from(w.channels) * u64::from(w.bits / 8)
}

struct Stream<R> {
    input: R,
    hash: Sha256,
    pos: u64,
}
impl<R: Read> Stream<R> {
    fn take(&mut self, b: &mut [u8]) -> Result<(), String> {
        for chunk in b.chunks_mut(IO_BLOCK) {
            crate::guard::check();
            self.input
                .read_exact(chunk)
                .map_err(|_| "truncated original WAV during pinned capture")?;
            self.hash.update(chunk);
            self.pos = self
                .pos
                .checked_add(chunk.len() as u64)
                .ok_or("WAV stream extent overflow")?;
        }
        Ok(())
    }
    fn skip(&mut self, mut bytes: u64, scratch: &mut [u8]) -> Result<(), String> {
        while bytes > 0 {
            let n = bytes.min(scratch.len() as u64) as usize;
            self.take(&mut scratch[..n])?;
            bytes -= n as u64;
        }
        Ok(())
    }
}

// The bytes copied into the AAF AND the RIFF headers used to interpret them
// pass through the same streaming SHA256. A stale same-size/mtime data read or
// a header/geometry race cannot pass against the reviewed whole-file pin.
fn capture(w: &Wave, spans: &[Span], expected_sha: &str) -> Result<Vec<Vec<u8>>, String> {
    let input = open_original(&w.path, &w.stamp)?;
    let mut s = Stream {
        input,
        hash: Sha256::new(),
        pos: 0,
    };
    let mut head = [0u8; 12];
    s.take(&mut head)?;
    let size = u64::from(u32::from_le_bytes(head[4..8].try_into().unwrap())) + 8;
    if &head[..4] != b"RIFF" || &head[8..] != b"WAVE" || size != w.stamp.bytes || size < 12 {
        return Err(
            "embedded AAF requires one complete RIFF/WAVE file with no trailing data".into(),
        );
    }
    let mut scratch = vec![0; IO_BLOCK];
    let mut fmt = false;
    let mut fact = false;
    let mut captured = None;
    let expected_align = align(w);
    let expected_data = u64::try_from(w.frames)
        .ok()
        .and_then(|n| n.checked_mul(expected_align))
        .ok_or("original PCM extent overflow")?;
    let mut chunks = 0;
    while s.pos < size {
        chunks += 1;
        if chunks > 4096 || size - s.pos < 8 {
            return Err("invalid embedded original RIFF chunk directory".into());
        }
        let mut h = [0; 8];
        s.take(&mut h)?;
        let len = u64::from(u32::from_le_bytes(h[4..8].try_into().unwrap()));
        let next = s
            .pos
            .checked_add(len)
            .and_then(|n| n.checked_add(len & 1))
            .ok_or("RIFF chunk extent overflow")?;
        if next > size {
            return Err("truncated embedded original RIFF chunk".into());
        }
        match &h[..4] {
            b"fmt " => {
                if fmt || captured.is_some() || !(16..=4096).contains(&len) {
                    return Err("invalid embedded original fmt ordering or size".into());
                }
                let mut b = vec![0; len as usize];
                s.take(&mut b)?;
                let (ch, rate, bits, block) = parse_wave_fmt(&b)?;
                let tag = u16::from_le_bytes(b[..2].try_into().unwrap());
                // Only explicitly interpreted ordinary PCM or extensible PCM.
                let canonical = (tag == 1
                    && (b.len() == 16 || (b.len() == 18 && b[16..18] == [0, 0])))
                    || (tag == 0xfffe && b.len() == 40 && b[16..18] == [22, 0]);
                if !canonical
                    || (ch, rate, bits, u64::from(block))
                        != (w.channels, w.rate, w.bits, expected_align)
                {
                    return Err(
                        "embedded original PCM fmt changed or has unsupported extension".into(),
                    );
                }
                fmt = true;
            }
            b"data" => {
                if !fmt || captured.is_some() || len != expected_data {
                    return Err("embedded original PCM data length/order changed".into());
                }
                let mut parts = Vec::with_capacity(spans.len());
                let mut cursor = 0;
                for &span in spans {
                    if span.start < cursor || span.end > w.frames || span.end <= span.start {
                        return Err("invalid embedded native PCM selection".into());
                    }
                    s.skip((span.start - cursor) as u64 * expected_align, &mut scratch)?;
                    let mut pcm = vec![0; span.bytes(expected_align)?];
                    s.take(&mut pcm)?;
                    parts.push(pcm);
                    cursor = span.end;
                }
                s.skip((w.frames - cursor) as u64 * expected_align, &mut scratch)?;
                captured = Some(parts);
            }
            // Some production PCM WAV/BWF recorders write an explicit
            // native fact sample count. It is harmless only when the actual
            // single 32-bit count agrees with our reviewed PCM geometry.
            b"fact" => {
                if fact || len != 4 {
                    return Err("malformed or duplicate embedded original fact chunk".into());
                }
                let mut b = [0u8; 4];
                s.take(&mut b)?;
                if u64::from(u32::from_le_bytes(b)) != w.frames as u64 {
                    return Err(
                        "embedded original fact sample count differs from actual native PCM".into(),
                    );
                }
                fact = true;
            }
            // Metadata-only RIFF chunks remain in the original. Refuse
            // playlists, wavl, loops and unclassified chunks instead of
            // assuming that they cannot change sample interpretation.
            b"bext" | b"iXML" | b"JUNK" | b"PAD " | b"axml" | b"cue " => {
                s.skip(len, &mut scratch)?
            }
            b"LIST" => {
                if len < 4 {
                    return Err("invalid embedded original LIST chunk".into());
                }
                let mut kind = [0; 4];
                s.take(&mut kind)?;
                if !matches!(&kind, b"INFO" | b"adtl") {
                    return Err("embedded AAF refuses non-metadata RIFF LIST".into());
                }
                s.skip(len - 4, &mut scratch)?;
            }
            _ => {
                return Err(format!(
                    "embedded AAF refuses unsupported original RIFF chunk {:?}",
                    String::from_utf8_lossy(&h[..4])
                ));
            }
        }
        if len & 1 != 0 {
            s.take(&mut [0u8; 1])?;
        }
        if s.pos != next {
            return Err("embedded original RIFF accounting mismatch".into());
        }
    }
    let mut tail = [0; 1];
    if s.input.read(&mut tail).map_err(|e| e.to_string())? != 0
        || s.hash.finish_hex() != expected_sha
    {
        return Err("embedded original full SHA256 differs from reviewed pin".into());
    }
    check_original_handle(&s.input, &w.path, &w.stamp)?;
    captured.ok_or("embedded original PCM data missing".into())
}

struct PlannedSource {
    path: PathBuf,
    spans: Vec<Span>,
    ids: Vec<usize>,
    pin: String,
    assets: Vec<String>,
}
fn selected(q: &Planned, p: &Project, handles: i64) -> Result<(Vec<PlannedSource>, usize), String> {
    if !(0..=384_000).contains(&handles) || q.edits > MAX_EMBEDDED_EDITS {
        return Err("embedded AAF handles or edit count exceeds bounded profile".into());
    }
    let mut per = vec![Vec::<Span>::new(); q.doc.sources.len()];
    for track in &q.doc.compositions[0].tracks {
        for item in &track.items {
            if let CItem::Clip(c) = item {
                let source = q
                    .doc
                    .sources
                    .get(c.source)
                    .ok_or("embedded plan source index")?;
                let n = units(c.len, source.sample_rate, "native sound length")?;
                let start = units(c.start, source.sample_rate, "native sound in")?;
                per[c.source].push(Span::with_handles(
                    start,
                    n,
                    handles,
                    units(source.length, source.sample_rate, "native sound extent")?,
                )?);
            }
        }
    }
    let mut sources = Vec::with_capacity(per.len());
    let mut bytes = 0usize;
    let mut input_bytes = 0u64;
    let mut next_id = 0usize;
    for (src, spans) in q.doc.sources.iter().zip(per) {
        let path = PathBuf::from(
            src.path
                .as_deref()
                .ok_or("embedded original source path missing")?,
        );
        let w = q.waves.get(&path).ok_or("embedded original WAV missing")?;
        let asset_ids = q
            .source_assets
            .get(&path)
            .ok_or("embedded original pin scope missing")?;
        let mut identity = None;
        for id in asset_ids {
            let pin = p
                .editorial
                .pinned_media
                .get(id)
                .ok_or("embedded original source pin missing")?;
            if pin.bytes != w.stamp.bytes || identity.is_some_and(|v: &str| v != pin.sha256) {
                return Err("embedded original aliases have conflicting source pins".into());
            }
            identity = Some(pin.sha256.as_str());
        }
        let pin = identity
            .ok_or("embedded original source pin missing")?
            .to_owned();
        input_bytes = input_bytes
            .checked_add(w.stamp.bytes)
            .filter(|b| *b <= MAX_ORIGINAL_BYTES)
            .ok_or("embedded AAF original file byte budget exceeds 4 GiB")?;
        let spans = union(spans);
        if spans.is_empty() {
            return Err("embedded AAF source has no represented sound edits".into());
        }
        let end_id = next_id
            .checked_add(spans.len())
            .filter(|n| *n <= MAX_EMBEDDED_SOURCES)
            .ok_or("embedded AAF consolidated source limit exceeds 256")?;
        let ids = (next_id..end_id).collect();
        next_id = end_id;
        for &span in &spans {
            bytes = bytes
                .checked_add(span.bytes(align(w))?)
                .filter(|b| *b <= MAX_ESSENCE)
                .ok_or("embedded AAF exact PCM essence exceeds 16 MiB")?;
        }
        sources.push(PlannedSource {
            path,
            spans,
            ids,
            pin,
            assets: asset_ids.iter().cloned().collect(),
        });
    }
    Ok((sources, bytes))
}

fn consolidate(
    q: &mut Planned,
    sources: &[PlannedSource],
    handles: i64,
) -> Result<Vec<Value>, String> {
    let mut new = Vec::new();
    let mut manifest = Vec::new();
    for (src, sel) in q.doc.sources.iter().zip(sources) {
        let w = &q.waves[&sel.path];
        let pcm = capture(w, &sel.spans, &sel.pin)?;
        for ((span, id), data) in sel.spans.iter().zip(&sel.ids).zip(pcm) {
            if *id != new.len() || data.len() != span.bytes(align(w))? {
                return Err("embedded PCM consolidation accounting mismatch".into());
            }
            let mut dst = src.clone();
            dst.key = format!("kimo-embedded-pcm-{id}");
            dst.name = format!(
                "{} [Kimo PCM {}:{}..{}]",
                src.name,
                id + 1,
                span.start,
                span.end
            );
            dst.path = None;
            dst.offset = Tick::ZERO;
            dst.start_tc = None;
            dst.length = tick(span.count(), w.rate)?;
            manifest.push(json!({"embedded_source":id,"name":dst.name,"original_asset_ids":sel.assets,
                "original_file_sha256":sel.pin,"original_start_native_sample":span.start,"original_out_exclusive_native_sample":span.end,
                "sample_frames":span.count(),"sample_rate":w.rate,"channels":w.channels,"bits":w.bits,
                "pcm_bytes":data.len(),"pcm_sha256":sha256_hex(&data)}));
            dst.embedded = Some(data);
            new.push(dst);
        }
    }
    for track in &mut q.doc.compositions[0].tracks {
        for (i, item) in track.items.iter_mut().enumerate() {
            if let CItem::Clip(c) = item {
                let orig = &q.doc.sources[c.source];
                let sel = &sources[c.source];
                let start = units(c.start, orig.sample_rate, "original sound start")?;
                let len = units(c.len, orig.sample_rate, "original sound length")?;
                let need = Span::with_handles(
                    start,
                    len,
                    handles,
                    units(orig.length, orig.sample_rate, "original length")?,
                )?;
                let index = sel.spans.partition_point(|s| s.end <= need.start);
                let span = *sel
                    .spans
                    .get(index)
                    .filter(|s| s.start <= need.start && s.end >= need.end)
                    .ok_or("embedded handle union lost a sound edit")?;
                let id = sel.ids[index];
                let rebase = start - span.start;
                let row = *q
                    .edit_rows
                    .get(&(track.number, i))
                    .ok_or("embedded edit provenance missing")?;
                let edit = q.edit_map.get_mut(row).ok_or("embedded edit map index")?;
                edit["aaf_track_number"] = json!(track.number);
                edit["aaf_item_index"] = json!(i);
                edit["embedded_source"] = json!(id);
                edit["embedded_source_name"] = json!(new[id].name);
                edit["embedded_source_in_native_sample"] = json!(rebase);
                edit["embedded_source_out_exclusive_native_sample"] = json!(rebase + len);
                edit["available_before_native_samples"] = json!(rebase);
                edit["available_after_native_samples"] = json!(span.end - start - len);
                c.source = id;
                c.start = tick(rebase, orig.sample_rate)?;
            }
        }
    }
    q.doc.sources = new;
    Ok(manifest)
}
fn fresh_sources(p: &Project, q: &Planned, sources: &[PlannedSource]) -> Result<(), String> {
    for sel in sources {
        let w = &q.waves[&sel.path];
        let aliases = || -> Result<(), String> {
            for id in &sel.assets {
                let a = p
                    .assets
                    .get(id)
                    .ok_or("embedded original asset disappeared")?;
                if canonical_original(Path::new(&p.resolve(&a.path)))? != sel.path {
                    return Err("embedded original path changed before publication".into());
                }
            }
            Ok(())
        };
        aliases()?;
        if hash_original(&sel.path, &w.stamp)? != sel.pin {
            return Err("embedded original full SHA256 changed before publication".into());
        }
        aliases()?;
    }
    Ok(())
}

pub(super) fn export(ss: &Session, path: &str, handles: i64) -> Result<Value, String> {
    let dest = Path::new(path);
    if !dest
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("aaf"))
    {
        return Err("embedded sound-post destination must end in .aaf".into());
    }
    // Reserve a private staging directory and refuse existing destination at
    // admission, then again atomically at final publication.
    crate::render::staged_output::publish_new(path, |draft| {
        let mut q = plan(&ss.project, true)?;
        if handles < 128
            && ss.project.tracks.iter().flat_map(|t| &t.clips).any(|c| {
                c.audio
                    .native_pcm_clock
                    .as_ref()
                    .is_some_and(|clock| clock.rate == 96000)
            })
        {
            return Err("certified 96k native PCM AAF requires at least 128 native samples of FIR handles on both sides".into());
        }
        let (sources, total) = selected(&q, &ss.project, handles)?;
        let reserve = total
            .checked_mul(8)
            .and_then(|n| n.checked_add(MAX_AAF_BYTES * 3))
            .and_then(|n| n.checked_add(q.edits * 16_384))
            .ok_or("embedded AAF memory budget overflow")?;
        crate::resource_limits::reserve(reserve)?;
        let manifest = consolidate(&mut q, &sources, handles)?;
        let mut write_report = Report::default();
        let bytes = craft_aaf::aaf::write(
            &q.doc,
            &craft_aaf::aaf::WriteOptions {
                identity: ID,
                small_sectors: false,
            },
            &mut write_report,
        )
        .map_err(|e| format!("embedded AAF write failed: {e}"))?;
        if bytes.len() > MAX_AAF_BYTES || write_report.has_warnings() {
            return Err(format!(
                "embedded AAF exceeds 32 MiB or writer lost information: {write_report}"
            ));
        }
        // Verify ACTUAL staged file bytes and deserialize its essence and
        // every source reference, rather than merely trusting serializer.
        let mut file = std::fs::OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(draft)
            .map_err(|e| e.to_string())?;
        file.write_all(&bytes).map_err(|e| e.to_string())?;
        file.sync_all().map_err(|e| e.to_string())?;
        drop(file);
        let mut actual = Vec::with_capacity(bytes.len());
        std::fs::File::open(draft)
            .map_err(|e| e.to_string())?
            .take(MAX_AAF_BYTES as u64 + 1)
            .read_to_end(&mut actual)
            .map_err(|e| e.to_string())?;
        if actual != bytes {
            return Err("embedded AAF staged file differs from complete serialized data".into());
        }
        let mut read_report = Report::default();
        let read = craft_aaf::aaf::read(&actual, &mut read_report)
            .map_err(|e| format!("embedded AAF verify failed: {e}"))?;
        if !read_report.is_empty()
            || read.sources.len() != q.doc.sources.len()
            || !read.nested.is_empty()
        {
            return Err(format!(
                "embedded AAF changed source count or contains unsupported data: {read_report}"
            ));
        }
        verify_roundtrip(&q.doc, &read)?;
        let e = &q.doc.compositions[0];
        let a = &read.compositions[0];
        if e.rate != a.rate
            || e.start_tc != a.start_tc
            || e.drop != a.drop
            || e.name != a.name
            || e.width != a.width
            || e.height != a.height
        {
            return Err(
                "embedded AAF reopened picture timecode or composition metadata changed".into(),
            );
        }
        fresh_sources(&ss.project, &q, &sources)?;
        Ok(crate::buildinfo::stamp(
            json!({"path":path,"format":"aaf","audio_post":true,"embedded":true,
            "bytes":actual.len(),"file_sha256":sha256_hex(&actual),"embedded_pcm_bytes":total,
            "original_sources":sources.len(),"sources":manifest.len(),"sound_tracks":q.doc.compositions[0].tracks.len(),"picture_tracks":0,
            "clips":q.edits,"record_rate":CLOCK,"picture_rate_num":e.rate.num,"picture_rate_den":e.rate.den,"composition_start_timecode_frames":e.start_tc,"composition_drop_frame":e.drop,"sound_out_exclusive_sample":units(q.max_end,CLOCK,"sound end")?,
            "sequence_out_exclusive_sample":units(q.sequence_end,CLOCK,"sequence end")?,"max_gain_quantization_error":q.gain_error,
            "requested_handles_native_samples_each_side":handles,"edit_map":q.edit_map,"embedded_sources":manifest,
            "verified_embedded_essence":true,"source_pins_verified":true,"external_media_locators":false,"project_changed":false,
            "contract":"Exact embedded native integer PCM and sample-addressed sound edits, not a processed mix or BWF/iXML metadata or physical source-timecode translation. Legacy linked import remains linked-only. No DAW certification claim."}),
        ))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn captured_native_frames_are_from_the_same_full_hash_stream() {
        let root =
            std::env::temp_dir().join(format!("kimo-embedded-pcm-capture-{}", std::process::id()));
        let dir = (0..128)
            .find_map(|n| {
                let p = root.with_extension(n.to_string());
                std::fs::create_dir(&p).ok().map(|_| p)
            })
            .unwrap();
        struct Cleanup(PathBuf);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
        let _cleanup = Cleanup(dir.clone());
        let path = dir.join("known.wav");
        let mut pcm = Vec::new();
        for i in 0..31i32 {
            pcm.extend_from_slice(&(i * 190371 - 3_000_001).to_le_bytes()[..3]);
        }
        let mut f = vec![];
        for n in [1u16, 1] {
            f.extend_from_slice(&n.to_le_bytes());
        }
        f.extend_from_slice(&96000u32.to_le_bytes());
        f.extend_from_slice(&288000u32.to_le_bytes());
        for n in [3u16, 24] {
            f.extend_from_slice(&n.to_le_bytes());
        }
        fn chunk(dst: &mut Vec<u8>, id: &[u8; 4], v: &[u8]) {
            dst.extend_from_slice(id);
            dst.extend_from_slice(&(v.len() as u32).to_le_bytes());
            dst.extend_from_slice(v);
            if v.len() % 2 == 1 {
                dst.push(0);
            }
        }
        let mut body = b"WAVE".to_vec();
        chunk(&mut body, b"fmt ", &f);
        chunk(&mut body, b"JUNK", b"odd");
        chunk(&mut body, b"data", &pcm);
        chunk(&mut body, b"LIST", b"INFO");
        let mut bytes = b"RIFF".to_vec();
        bytes.extend_from_slice(&(body.len() as u32).to_le_bytes());
        bytes.extend_from_slice(&body);
        std::fs::write(&path, &bytes).unwrap();
        let original = sha256_hex(&bytes);
        let w = wave(&path).unwrap();
        let spans = [Span { start: 2, end: 7 }, Span { start: 12, end: 31 }];
        assert_eq!(
            capture(&w, &spans, &original).unwrap(),
            [pcm[6..21].to_vec(), pcm[36..].to_vec()]
        );
        // Mutate selected material after planning and refresh the stamp to
        // simulate an adversary preserving metadata. Even if the header
        // and size still agree, the full stream cannot match the reviewed SHA.
        let i = bytes.windows(4).position(|v| v == b"data").unwrap() + 8 + 9;
        bytes[i] ^= 8;
        std::fs::write(&path, &bytes).unwrap();
        let decoy = wave(&path).unwrap();
        assert_eq!(w.frames, decoy.frames);
        assert!(
            capture(&decoy, &spans, &original)
                .unwrap_err()
                .contains("SHA256")
        );
    }

    #[test]
    fn exact_handle_union_and_endpoint_refusal() {
        let a = Span::with_handles(11, 3, 2, 100).unwrap();
        let b = Span::with_handles(15, 6, 2, 100).unwrap();
        let c = Span::with_handles(25, 3, 1, 100).unwrap();
        let d = Span::with_handles(60, 8, 2, 100).unwrap();
        assert_eq!(
            union(vec![d, b, c, a, a]),
            vec![
                Span { start: 9, end: 23 },
                Span { start: 24, end: 29 },
                Span { start: 58, end: 70 }
            ]
        );
        assert_eq!(
            union(vec![
                Span { start: 9, end: 23 },
                Span { start: 23, end: 25 }
            ]),
            vec![Span { start: 9, end: 25 }]
        );
        assert!(Span::with_handles(1, 8, 2, 100).is_err());
        assert!(Span::with_handles(80, 19, 2, 100).is_err());
        assert!(Span::with_handles(1, 0, 0, 100).is_err());
        assert!(Span::with_handles(i64::MAX, 1, 1, i64::MAX).is_err());
        assert_eq!(
            Span::with_handles(0, 100, 0, 100)
                .unwrap()
                .bytes(6)
                .unwrap(),
            600
        );
    }
}
