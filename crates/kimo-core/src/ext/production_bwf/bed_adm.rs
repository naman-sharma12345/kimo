//! Native pinned mono objects -> open-standard BW64 PCM24 + ADM v1.
//! Object words stay separate; no speaker panner, invented elevation,
//! normalization, proprietary object profile or Atmos claim.
use super::*;
#[path="bed_adm_import.rs"]
mod foreign;
pub(super) fn import_command()->Command{foreign::command()}
use std::fmt::Write as _;

const MAX_BLOCKS: usize = 4096;
const MAX_ALL_BLOCKS: usize = 16384;
const MAX_NAME_BYTES: usize = 128;
const PROFILE: &str = "ITU-R_BS.2076-1";
const NS: &str = "urn:ebu:metadata-schema:ebuCore_2015";

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Block {
    /// Relative to this programme's first sample, not absolute BWF time.
    start_sample: u64,
    sample_frames: u64,
    azimuth_deg: f64,
    elevation_deg: f64,
    distance: f64,
}
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Object {
    track_id: String,
    name: String,
    blocks: Vec<Block>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AdmRequest {
    dest_dir: String,
    programme_name: String,
    #[serde(deserialize_with = "clock_sample")]
    record_start_sample: u64,
    #[serde(deserialize_with = "clock_sample")]
    record_zero_bwf_time_reference: u64,
    sample_frames: u64,
    objects: Vec<Object>,
}
fn name_ok(name: &str) -> bool {
    !name.trim().is_empty()
        && name.len() <= MAX_NAME_BYTES
        && !name
            .chars()
            .any(|c| c.is_control() || matches!(c, '\u{fffe}' | '\u{ffff}'))
}
fn escape(text: &str) -> String {
    let mut out = String::new();
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            _ => out.push(c),
        }
    }
    out
}
fn validate(req: &AdmRequest) -> Result<(u64, u64), String> {
    if !name_ok(&req.programme_name)
        || !(1..=16).contains(&req.objects.len())
        || !(48..=MAX_COUNT).contains(&req.sample_frames)
        || !req.sample_frames.is_multiple_of(48)
        || req
            .sample_frames
            .checked_mul(req.objects.len() as u64)
            .is_none_or(|n| n > crate::guard::effective_limits().max_samples)
    {
        return Err("ADM requires a bounded programme name, 1..16 native objects and 48..5760000 samples in whole milliseconds within active sample budget".into());
    }
    let mut ids = BTreeSet::new();
    let mut names = BTreeSet::new();
    let mut total = 0usize;
    for o in &req.objects {
        if !name_ok(&o.name)
            || !names.insert(&o.name)
            || !ids.insert(&o.track_id)
            || !(1..=MAX_BLOCKS).contains(&o.blocks.len())
        {
            return Err("ADM object names and tracks must be distinct with bounded explicit position blocks".into());
        }
        total += o.blocks.len();
        if total > MAX_ALL_BLOCKS {
            return Err("ADM aggregate position block budget exceeded".into());
        }
        let mut covered = 0u64;
        for b in &o.blocks {
            if b.start_sample != covered
                || b.sample_frames == 0
                || !b.sample_frames.is_multiple_of(48)
                || !(-180.0..=180.0).contains(&b.azimuth_deg)
                || !(-90.0..=90.0).contains(&b.elevation_deg)
                || !(b.distance.is_finite() && b.distance > 0. && b.distance <= 1.)
            {
                return Err("ADM needs explicit contiguous nonempty whole-millisecond point-position blocks, azimuth [-180,180], elevation [-90,90], normalized distance (0,1]".into());
            }
            covered = covered
                .checked_add(b.sample_frames)
                .ok_or("ADM block extent overflow")?;
        }
        if covered != req.sample_frames {
            return Err("ADM position blocks must exactly fill the whole programme".into());
        }
    }
    let end = req
        .record_start_sample
        .checked_add(req.sample_frames)
        .filter(|v| *v <= 86400 * RATE)
        .ok_or("ADM record range outside one day")?;
    let time = req
        .record_zero_bwf_time_reference
        .checked_add(req.record_start_sample)
        .filter(|v| {
            v.checked_add(req.sample_frames)
                .is_some_and(|end| end <= 86400 * RATE)
        })
        .ok_or("ADM record clock outside one day")?;
    Ok((end, time))
}
// Milliseconds are deliberately exact for 48kHz; no recurring decimal
// sample times or hidden timebase rounding in the standard XML.
fn timecode(samples: u64) -> String {
    debug_assert!(samples.is_multiple_of(48));
    let ms = samples / 48;
    format!(
        "{:02}:{:02}:{:02}.{:03}",
        ms / 3_600_000,
        ms / 60_000 % 60,
        ms / 1000 % 60,
        ms % 1000
    )
}
struct Ids {
    object: String,
    pack: String,
    channel: String,
    stream: String,
    track: String,
    uid: String,
}
fn ids(i: usize) -> Ids {
    let n = 0x1001 + i;
    Ids {
        object: format!("AO_{n:04X}"),
        pack: format!("AP_0003{n:04X}"),
        channel: format!("AC_0003{n:04X}"),
        stream: format!("AS_0001{n:04X}"),
        track: format!("AT_0001{n:04X}_01"),
        uid: format!("ATU_{:08X}", i + 1),
    }
}
fn block_id(i: usize, b: usize) -> String {
    format!("AB_0003{:04X}_{:08X}", 0x1001 + i, b + 1)
}
fn axml(req: &AdmRequest) -> String {
    let mut x = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?><ebuCoreMain xmlns=\"{NS}\"><coreMetadata><format><audioFormatExtended version=\"{PROFILE}\">"
    );
    let name = escape(&req.programme_name);
    let duration = timecode(req.sample_frames);
    write!(x,"<audioProgramme audioProgrammeID=\"APR_1001\" audioProgrammeName=\"{name}\" start=\"00:00:00.000\" end=\"{duration}\"><audioContentIDRef>ACO_1001</audioContentIDRef></audioProgramme><audioContent audioContentID=\"ACO_1001\" audioContentName=\"{name}\">").unwrap();
    for i in 0..req.objects.len() {
        write!(x, "<audioObjectIDRef>{}</audioObjectIDRef>", ids(i).object).unwrap();
    }
    x.push_str("</audioContent>");
    for (i, o) in req.objects.iter().enumerate() {
        let Ids {
            object,
            pack,
            channel,
            stream,
            track,
            uid,
        } = ids(i);
        let name = escape(&o.name);
        write!(x,"<audioObject audioObjectID=\"{object}\" audioObjectName=\"{name}\" start=\"00:00:00.000\" duration=\"{duration}\"><audioPackFormatIDRef>{pack}</audioPackFormatIDRef><audioTrackUIDRef>{uid}</audioTrackUIDRef></audioObject>").unwrap();
        write!(x,"<audioPackFormat audioPackFormatID=\"{pack}\" audioPackFormatName=\"{name}\" typeDefinition=\"Objects\" typeLabel=\"0003\"><audioChannelFormatIDRef>{channel}</audioChannelFormatIDRef></audioPackFormat>").unwrap();
        write!(x,"<audioChannelFormat audioChannelFormatID=\"{channel}\" audioChannelFormatName=\"{name}\" typeDefinition=\"Objects\" typeLabel=\"0003\">").unwrap();
        for (j, b) in o.blocks.iter().enumerate() {
            let bid = block_id(i, j);
            let t = timecode(b.start_sample);
            let d = timecode(b.sample_frames);
            write!(x,"<audioBlockFormat audioBlockFormatID=\"{bid}\" rtime=\"{t}\" duration=\"{d}\"><position coordinate=\"azimuth\">{}</position><position coordinate=\"elevation\">{}</position><position coordinate=\"distance\">{}</position><jumpPosition interpolationLength=\"0\">1</jumpPosition></audioBlockFormat>",b.azimuth_deg,b.elevation_deg,b.distance).unwrap();
        }
        x.push_str("</audioChannelFormat>");
        write!(x,"<audioStreamFormat audioStreamFormatID=\"{stream}\" audioStreamFormatName=\"{name}\" formatDefinition=\"PCM\" formatLabel=\"0001\"><audioChannelFormatIDRef>{channel}</audioChannelFormatIDRef><audioTrackFormatIDRef>{track}</audioTrackFormatIDRef></audioStreamFormat>").unwrap();
        write!(x,"<audioTrackFormat audioTrackFormatID=\"{track}\" audioTrackFormatName=\"{name}\" formatDefinition=\"PCM\" formatLabel=\"0001\"><audioStreamFormatIDRef>{stream}</audioStreamFormatIDRef></audioTrackFormat><audioTrackUID UID=\"{uid}\" bitDepth=\"24\" sampleRate=\"48000\"><audioTrackFormatIDRef>{track}</audioTrackFormatIDRef><audioPackFormatIDRef>{pack}</audioPackFormatIDRef></audioTrackUID>").unwrap();
    }
    x.push_str("</audioFormatExtended></format></coreMetadata></ebuCoreMain>");
    x
}
fn chna(count: usize) -> Vec<u8> {
    let mut b = Vec::with_capacity(4 + 40 * count);
    b.extend((count as u16).to_le_bytes());
    b.extend((count as u16).to_le_bytes());
    for i in 0..count {
        let q = ids(i);
        b.extend(((i + 1) as u16).to_le_bytes());
        b.extend(q.uid.as_bytes());
        b.extend(q.track.as_bytes());
        b.extend(q.pack.as_bytes());
        b.push(0);
    }
    b
}
fn fmt(count: usize) -> Vec<u8> {
    let align = count as u32 * 3;
    let mut b = vec![];
    b.extend(0xfffeu16.to_le_bytes());
    b.extend((count as u16).to_le_bytes());
    b.extend((RATE as u32).to_le_bytes());
    b.extend((RATE as u32 * align).to_le_bytes());
    b.extend((align as u16).to_le_bytes());
    b.extend(24u16.to_le_bytes());
    b.extend(22u16.to_le_bytes());
    b.extend(24u16.to_le_bytes());
    b.extend(0u32.to_le_bytes()); // object essence, no speaker mask
    b.extend([1, 0, 0, 0, 0, 0, 16, 0, 128, 0, 0, 170, 0, 56, 155, 113]);
    b
}
fn header(count: usize, frames: u64, xml: &[u8], chna: &[u8]) -> Result<(Vec<u8>, u64), String> {
    let data = frames
        .checked_mul(count as u64 * 3)
        .ok_or("ADM PCM extent overflow")?;
    let mut h = b"BW64\xff\xff\xff\xffWAVE".to_vec();
    let mut ds = vec![0; 28];
    ds[8..16].copy_from_slice(&data.to_le_bytes());
    ds[16..24].copy_from_slice(&frames.to_le_bytes());
    chunk(&mut h, b"ds64", &ds)?;
    chunk(&mut h, b"fmt ", &fmt(count))?;
    chunk(&mut h, b"chna", chna)?;
    chunk(&mut h, b"axml", xml)?;
    h.extend(b"data");
    h.extend(u32::MAX.to_le_bytes());
    let file = (h.len() as u64)
        .checked_add(data)
        .and_then(|v| v.checked_add(data % 2))
        .ok_or("ADM BW64 extent overflow")?;
    h[20..28].copy_from_slice(&(file - 8).to_le_bytes());
    Ok((h, file))
}
fn le16(b: &[u8]) -> u16 {
    u16::from_le_bytes(b[..2].try_into().unwrap())
}
fn le32(b: &[u8]) -> u32 {
    u32::from_le_bytes(b[..4].try_into().unwrap())
}
fn le64(b: &[u8]) -> u64 {
    u64::from_le_bytes(b[..8].try_into().unwrap())
}

fn child<'a, 'i>(
    node: roxmltree::Node<'a, 'i>,
    tag: &str,
) -> Result<roxmltree::Node<'a, 'i>, String> {
    let mut c = node.children().filter(|n| {
        n.is_element() && n.tag_name().name() == tag && n.tag_name().namespace() == Some(NS)
    });
    let first = c
        .next()
        .ok_or_else(|| format!("actual ADM XML lacks {tag}"))?;
    if c.next().is_some() {
        return Err(format!("actual ADM XML duplicates {tag}"));
    }
    Ok(first)
}
fn reference(node: roxmltree::Node<'_, '_>, tag: &str, id: &str) -> Result<(), String> {
    if child(node, tag)?.text() != Some(id) {
        return Err(format!("actual ADM XML {tag} reference differs"));
    }
    Ok(())
}
fn element<'a, 'i>(
    root: roxmltree::Node<'a, 'i>,
    tag: &str,
    attr: &str,
    id: &str,
) -> Result<roxmltree::Node<'a, 'i>, String> {
    let mut nodes = root.children().filter(|n| {
        n.is_element()
            && n.tag_name().name() == tag
            && n.tag_name().namespace() == Some(NS)
            && n.attribute(attr) == Some(id)
    });
    let first = nodes
        .next()
        .ok_or_else(|| format!("actual ADM XML missing {tag} {id}"))?;
    if nodes.next().is_some() {
        return Err(format!("actual ADM XML duplicate {tag} {id}"));
    }
    Ok(first)
}
/// Parse actual XML with a real XML parser and resolve the exact authoring
/// graph and block clock independently of raw header/hash comparison.
fn verify_xml(xml: &[u8], req: &AdmRequest) -> Result<(), String> {
    let text = std::str::from_utf8(xml).map_err(|_| "actual ADM AXML not UTF-8")?;
    let doc =
        roxmltree::Document::parse(text).map_err(|e| format!("actual ADM AXML invalid: {e}"))?;
    let core = doc.root_element();
    if core.tag_name().name() != "ebuCoreMain" || core.tag_name().namespace() != Some(NS) {
        return Err("actual ADM XML namespace/root differs".into());
    }
    let ext = child(
        child(child(core, "coreMetadata")?, "format")?,
        "audioFormatExtended",
    )?;
    if ext.attribute("version") != Some(PROFILE)
        || ext.children().filter(|n| n.is_element()).count() != 2 + req.objects.len() * 6
    {
        return Err("actual ADM XML profile or declared graph extent differs".into());
    }
    let programme = element(ext, "audioProgramme", "audioProgrammeID", "APR_1001")?;
    let content = element(ext, "audioContent", "audioContentID", "ACO_1001")?;
    let duration = timecode(req.sample_frames);
    if programme.attribute("audioProgrammeName") != Some(req.programme_name.as_str())
        || content.attribute("audioContentName") != Some(req.programme_name.as_str())
        || programme.attribute("start") != Some("00:00:00.000")
        || programme.attribute("end") != Some(duration.as_str())
    {
        return Err("actual ADM programme clock/name differs".into());
    }
    reference(programme, "audioContentIDRef", "ACO_1001")?;
    let refs: Vec<_> = content
        .children()
        .filter(|n| n.is_element() && n.tag_name().name() == "audioObjectIDRef")
        .map(|n| n.text())
        .collect();
    if refs.len() != req.objects.len() {
        return Err("actual ADM content object count differs".into());
    }
    for (i, o) in req.objects.iter().enumerate() {
        let Ids {
            object,
            pack,
            channel,
            stream,
            track,
            uid,
        } = ids(i);
        if refs[i] != Some(object.as_str()) {
            return Err("actual ADM content object order differs".into());
        }
        let on = element(ext, "audioObject", "audioObjectID", &object)?;
        if on.attribute("audioObjectName") != Some(o.name.as_str())
            || on.attribute("start") != Some("00:00:00.000")
            || on.attribute("duration") != Some(duration.as_str())
        {
            return Err("actual ADM object name or clock differs".into());
        }
        reference(on, "audioPackFormatIDRef", &pack)?;
        reference(on, "audioTrackUIDRef", &uid)?;
        let pn = element(ext, "audioPackFormat", "audioPackFormatID", &pack)?;
        reference(pn, "audioChannelFormatIDRef", &channel)?;
        let cn = element(ext, "audioChannelFormat", "audioChannelFormatID", &channel)?;
        for n in [pn, cn] {
            if n.attribute("typeLabel") != Some("0003")
                || n.attribute("typeDefinition") != Some("Objects")
            {
                return Err("actual ADM object type differs".into());
            }
        }
        let blocks: Vec<_> = cn
            .children()
            .filter(|n| n.is_element() && n.tag_name().name() == "audioBlockFormat")
            .collect();
        if blocks.len() != o.blocks.len() {
            return Err("actual ADM position block count differs".into());
        }
        for (j, (node, b)) in blocks.into_iter().zip(&o.blocks).enumerate() {
            let bid = block_id(i, j);
            let start = timecode(b.start_sample);
            let count = timecode(b.sample_frames);
            if node.attribute("audioBlockFormatID") != Some(bid.as_str())
                || node.attribute("rtime") != Some(start.as_str())
                || node.attribute("duration") != Some(count.as_str())
            {
                return Err("actual ADM position block ID/clock differs".into());
            }
            let p: Vec<_> = node
                .children()
                .filter(|n| n.is_element() && n.tag_name().name() == "position")
                .collect();
            if p.len() != 3
                || !p
                    .iter()
                    .zip([
                        ("azimuth", b.azimuth_deg),
                        ("elevation", b.elevation_deg),
                        ("distance", b.distance),
                    ])
                    .all(|(n, (key, value))| {
                        n.attribute("coordinate") == Some(key)
                            && n.text().and_then(|s| s.parse::<f64>().ok()) == Some(value)
                    })
            {
                return Err("actual ADM point position differs".into());
            }
            let jump = child(node, "jumpPosition")?;
            if jump.text() != Some("1") || jump.attribute("interpolationLength") != Some("0") {
                return Err("actual ADM held-block interpolation differs".into());
            }
        }
        let sn = element(ext, "audioStreamFormat", "audioStreamFormatID", &stream)?;
        let tn = element(ext, "audioTrackFormat", "audioTrackFormatID", &track)?;
        for n in [sn, tn] {
            if n.attribute("formatLabel") != Some("0001")
                || n.attribute("formatDefinition") != Some("PCM")
            {
                return Err("actual ADM PCM format differs".into());
            }
        }
        reference(sn, "audioChannelFormatIDRef", &channel)?;
        reference(sn, "audioTrackFormatIDRef", &track)?;
        reference(tn, "audioStreamFormatIDRef", &stream)?;
        let un = element(ext, "audioTrackUID", "UID", &uid)?;
        if un.attribute("bitDepth") != Some("24") || un.attribute("sampleRate") != Some("48000") {
            return Err("actual ADM UID sample format differs".into());
        }
        reference(un, "audioTrackFormatIDRef", &track)?;
        reference(un, "audioPackFormatIDRef", &pack)?;
    }
    Ok(())
}
fn verify_chna(b: &[u8], count: usize) -> Result<(), String> {
    if b.len() != 4 + 40 * count || le16(b) as usize != count || le16(&b[2..]) as usize != count {
        return Err("actual ADM CHNA count/extent differs".into());
    }
    for (i, row) in b[4..].chunks_exact(40).enumerate() {
        let q = ids(i);
        if le16(row) as usize != i + 1
            || &row[2..14] != q.uid.as_bytes()
            || &row[14..28] != q.track.as_bytes()
            || &row[28..39] != q.pack.as_bytes()
            || row[39] != 0
        {
            return Err("actual ADM CHNA physical track/UID/format mapping differs".into());
        }
    }
    Ok(())
}
fn section<'a>(h: &'a [u8], at: &mut usize, tag: &[u8; 4]) -> Result<&'a [u8], String> {
    if h.get(*at..*at + 4) != Some(tag.as_slice()) || h.len() - *at < 8 {
        return Err("actual BW64 header chunk order differs".into());
    }
    let n = le32(&h[*at + 4..]) as usize;
    let first = *at + 8;
    let b = h
        .get(first..first + n)
        .ok_or("actual BW64 header chunk truncated")?;
    if n % 2 == 1 && h.get(first + n) != Some(&0) {
        return Err("actual BW64 nonzero/missing chunk pad".into());
    }
    *at = first + n + n % 2;
    Ok(b)
}
fn verify_header(h: &[u8], file: u64, req: &AdmRequest) -> Result<(String, String), String> {
    if h.len() < 48 || &h[..4] != b"BW64" || le32(&h[4..]) != u32::MAX || &h[8..12] != b"WAVE" {
        return Err("actual BW64 outer descriptor differs".into());
    }
    let count = req.objects.len();
    let data = req.sample_frames * count as u64 * 3;
    let mut at = 12;
    let ds = section(h, &mut at, b"ds64")?;
    if ds.len() != 28
        || le64(ds) != file - 8
        || le64(&ds[8..]) != data
        || le64(&ds[16..]) != req.sample_frames
        || le32(&ds[24..]) != 0
    {
        return Err("actual BW64 ds64 RIFF/data/frame extent differs".into());
    }
    let f = section(h, &mut at, b"fmt ")?;
    if f.len() != 40
        || le16(f) != 0xfffe
        || le16(&f[2..]) as usize != count
        || le32(&f[4..]) as u64 != RATE
        || le32(&f[8..]) as usize != RATE as usize * count * 3
        || le16(&f[12..]) as usize != count * 3
        || le16(&f[14..]) != 24
        || le16(&f[16..]) != 22
        || le16(&f[18..]) != 24
        || le32(&f[20..]) != 0
        || f[24..] != [1, 0, 0, 0, 0, 0, 16, 0, 128, 0, 0, 170, 0, 56, 155, 113]
    {
        return Err("actual ADM PCM24 object-essence fmt differs".into());
    }
    let ch = section(h, &mut at, b"chna")?;
    verify_chna(ch, count)?;
    let x = section(h, &mut at, b"axml")?;
    verify_xml(x, req)?;
    if h.get(at..at + 4) != Some(b"data".as_slice())
        || at + 8 != h.len()
        || le32(&h[at + 4..]) != u32::MAX
        || h.len() as u64 + data + data % 2 != file
    {
        return Err("actual BW64 data sentinel or file extent differs".into());
    }
    Ok((sha256_hex(ch), sha256_hex(x)))
}

fn run(s: &mut Session, v: &Value) -> Result<Value, String> {
    let req: AdmRequest = serde_json::from_value(v.clone())
        .map_err(|e| format!("invalid native ADM object request: {e}"))?;
    let (end, time) = validate(&req)?;
    let count = req.objects.len();
    let xml = axml(&req);
    let channel_allocation = chna(count);
    let (h, file) = header(
        count,
        req.sample_frames,
        xml.as_bytes(),
        &channel_allocation,
    )?;
    if xml.len() > MAX_MANIFEST || file > MAX_SOURCE_BYTES {
        return Err("native ADM package exceeds bounded 256 MiB BW64 or metadata profile".into());
    }
    // The bed planner certifies source pins, discrete mono edits, neutral
    // authored clip/track state, physical FIR handles and aggregate reads.
    // No bed route gain is used; every selected lane stays its own object.
    let bed_req = Request {
        dest_dir: req.dest_dir.clone(),
        record_start_sample: req.record_start_sample,
        record_zero_bwf_time_reference: req.record_zero_bwf_time_reference,
        sample_frames: req.sample_frames,
        encoding: Encoding::Pcm24,
        clip_envelopes: EnvelopeMode::UnityOnly,
        routes: req
            .objects
            .iter()
            .map(|o| Route {
                track_id: o.track_id.clone(),
                stereo: LAYOUTS[0].1.iter().map(|&n| (n.into(), 0.)).collect(),
                surround51: LAYOUTS[1].1.iter().map(|&n| (n.into(), 0.)).collect(),
                surround71: LAYOUTS[2].1.iter().map(|&n| (n.into(), 0.)).collect(),
            })
            .collect(),
    };
    let dst = publish::destination(&req.dest_dir)?;
    let mut plan = plan(&s.project, &bed_req, end)?;
    let mut stage = Stage::new(dst.parent().ok_or("ADM destination parent missing")?)?;
    let path = stage.0.join("programme.wav");
    let mut out = OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(&path)
        .map_err(io)?;
    out.write_all(&h).map_err(io)?;
    let mut full = Sha256::new();
    full.update(&h);
    let mut pcm = Sha256::new();
    let mut peaks = vec![0i32; count];
    let block = 2048usize.min(req.sample_frames as usize);
    let align = count * 3;
    crate::audio::reserve_audio(block * align).map_err(|e| e.to_string())?;
    let mut buf = vec![0u8; block * align];
    let mut start = req.record_start_sample;
    while start < end {
        crate::guard::check();
        let stop = (start + block as u64).min(end);
        let bytes = &mut buf[..(stop - start) as usize * align];
        bytes.fill(0);
        for (i, lane) in plan.lanes.iter().enumerate() {
            for cut in &lane.edits {
                let lo = start.max(cut.start);
                let hi = stop.min(cut.end);
                if lo >= hi {
                    continue;
                }
                let src = &plan.media[&cut.asset].pcm;
                for frame in lo..hi {
                    if frame % 256 == 0 {
                        crate::guard::check();
                    }
                    let local = frame - cut.start;
                    let x = src.sample(cut.first + local * cut.step);
                    if !(-1.0..=8388607. / 8388608.).contains(&x) {
                        return Err(format!(
                            "native ADM PCM24 overload on object {} at record sample {frame}; no clipping",
                            i + 1
                        ));
                    }
                    let word = (x * 8388608.).round() as i32;
                    let offset = ((frame - start) as usize * count + i) * 3;
                    bytes[offset..offset + 3].copy_from_slice(&word.to_le_bytes()[..3]);
                    peaks[i] = peaks[i].max(word.abs());
                }
            }
        }
        out.write_all(bytes).map_err(io)?;
        full.update(bytes);
        pcm.update(bytes);
        start = stop;
    }
    let pcm_bytes = req.sample_frames * align as u64;
    if pcm_bytes % 2 == 1 {
        out.write_all(&[0]).map_err(io)?;
        full.update(&[0]);
    }
    out.sync_all().map_err(io)?;
    drop(out);
    let want_full = full.finish_hex();
    let want_pcm = pcm.finish_hex();
    let want_header = sha256_hex(&h);
    let (mut input, before) = guarded_input(&path)?;
    if before.0 != file {
        return Err("actual BW64 file extent differs".into());
    }
    let mut actual_h = vec![0; h.len()];
    input.read_exact(&mut actual_h).map_err(io)?;
    let (chna_sha, axml_sha) = verify_header(&actual_h, file, &req)?;
    if sha256_hex(&actual_h) != want_header {
        return Err("actual BW64 header SHA256 differs".into());
    }
    let mut full = Sha256::new();
    full.update(&actual_h);
    let mut pcm = Sha256::new();
    let mut left = pcm_bytes;
    let mut actual_peaks = vec![0i32; count];
    while left > 0 {
        crate::guard::check();
        let n = left.min(buf.len() as u64) as usize;
        let b = &mut buf[..n];
        input.read_exact(b).map_err(io)?;
        full.update(b);
        pcm.update(b);
        for frame in b.chunks_exact(align) {
            for (i, w) in frame.chunks_exact(3).enumerate() {
                let v =
                    i32::from_le_bytes([w[0], w[1], w[2], if w[2] & 128 != 0 { 255 } else { 0 }]);
                actual_peaks[i] = actual_peaks[i].max(v.abs());
            }
        }
        left -= n as u64;
    }
    if pcm_bytes % 2 == 1 {
        let mut pad = [0];
        input.read_exact(&mut pad).map_err(io)?;
        if pad[0] != 0 {
            return Err("actual BW64 data padding differs".into());
        }
        full.update(&pad);
    }
    if input.read(&mut [0]).map_err(io)? != 0
        || !unchanged(&input, &path, before)?
        || full.finish_hex() != want_full
        || pcm.finish_hex() != want_pcm
        || actual_peaks != peaks
    {
        return Err("actual BW64 source words/header/full identity differs".into());
    }
    drop(input);
    let objects:Vec<_>=req.objects.iter().enumerate().map(|(i,o)|{
        let id=ids(i);
        let mut source=std::mem::take(&mut plan.report[i]);
        if let Some(m)=source.as_object_mut(){m.remove("routes");}
        json!({"physical_track":i+1,"track_uid":id.uid,"object_id":id.object,"pack_format_id":id.pack,"channel_format_id":id.channel,
            "stream_format_id":id.stream,"track_format_id":id.track,"track_id":o.track_id,"name":o.name,"position_blocks":o.blocks,
            "source":source,"sample_absolute_peak":actual_peaks[i]as f64/8388608.})
    }).collect();
    let manifest = json!({"schema":"kimo.native-adm-objects.1","container":"BW64","adm_version":PROFILE,"programme_name":req.programme_name,
        "file":"programme.wav","encoding":"pcm24","sample_rate":RATE,"record_start_sample":req.record_start_sample,
        "record_end_exclusive":end,"record_zero_bwf_time_reference":req.record_zero_bwf_time_reference,"record_time_reference":time,
        "sample_frames":req.sample_frames,"object_count":count,"speaker_mask":0,"objects":objects,
        "file_bytes":file,"data_bytes":pcm_bytes,"header_sha256":want_header,"file_sha256":want_full,"data_sha256":want_pcm,
        "chna_sha256":chna_sha,"axml_sha256":axml_sha,"coordinate_profile":"ADM polar left-positive azimuth; elevation positive up; normalized distance",
        "timing_profile":"relative exact milliseconds, contiguous held point blocks, jumpPosition true interpolationLength zero",
        "source_rounding":"native 48k PCM24 words; verified 96k centered FIR then nearest signed PCM24 ties away; no clipping or gain",
        "record_clock_storage":"reviewed sidecar; AXML programme starts at zero","speaker_rendered":false,"atmos_certified":false,"adm_profile_certified":false,"loudness_certified":false});
    let bytes = serde_json::to_vec_pretty(&manifest).map_err(|e| e.to_string())?;
    if bytes.len() > MAX_MANIFEST {
        return Err("ADM provenance metadata exceeds bound".into());
    }
    let sha = write_exact(&stage.0.join("manifest.json"), &bytes)?;
    copy_hash(&path, None, &want_full, Some(file))?;
    for m in plan.media.values() {
        copy_hash(&m.original, None, &m.clock.sha256, Some(m.clock.bytes))?;
    }
    copy_hash(
        &stage.0.join("manifest.json"),
        None,
        &sha,
        Some(bytes.len() as u64),
    )?;
    publish::sync_dir(&stage.0)?;
    crate::guard::check();
    publish::publish(&stage.0, &dst)?;
    stage.1 = true;
    Ok(crate::buildinfo::stamp(
        json!({"directory":dst,"manifest":dst.join("manifest.json"),"manifest_sha256":sha,
        "file":dst.join("programme.wav"),"file_sha256":want_full,"data_sha256":want_pcm,"header_sha256":want_header,"chna_sha256":chna_sha,
        "axml_sha256":axml_sha,"sample_frames":req.sample_frames,"object_count":count,"objects":objects,"record_time_reference":time,
        "source_reverified":true,"actual_adm_graph_verified":true,"speaker_rendered":false,"atmos_certified":false,"adm_profile_certified":false,"project_changed":false}),
    ))
}

pub(super) fn command() -> Command {
    let block = json!({"type":"object","additionalProperties":false,"required":["start_sample","sample_frames","azimuth_deg","elevation_deg","distance"],"properties":{
        "start_sample":{"type":"integer","minimum":0,"multipleOf":48},"sample_frames":{"type":"integer","minimum":48,"multipleOf":48},
        "azimuth_deg":{"type":"number","minimum":-180,"maximum":180},"elevation_deg":{"type":"number","minimum":-90,"maximum":90},
        "distance":{"type":"number","exclusiveMinimum":0,"maximum":1}}});
    let o = json!({"type":"object","additionalProperties":false,"required":["track_id","name","blocks"],"properties":{
        "track_id":{"type":"string"},"name":{"type":"string","maxLength":MAX_NAME_BYTES},"blocks":{"type":"array","minItems":1,"maxItems":MAX_BLOCKS,"items":block}}});
    let clock = json!({"oneOf":[{"type":"integer","minimum":0,"maximum":4147200000u64},{"type":"string","pattern":"^[0-9]{1,10}$"}]});
    let mut schema = obj(
        vec![
            ("dest_dir", s("new absolute native ADM package directory")),
            ("programme_name", s("explicit programme name")),
            ("record_start_sample", clock.clone()),
            ("record_zero_bwf_time_reference", clock),
            (
                "sample_frames",
                json!({"type":"integer","minimum":48,"maximum":MAX_COUNT,"multipleOf":48}),
            ),
            (
                "objects",
                json!({"type":"array","minItems":1,"maxItems":16,"items":o}),
            ),
        ],
        &[
            "dest_dir",
            "programme_name",
            "record_start_sample",
            "record_zero_bwf_time_reference",
            "sample_frames",
            "objects",
        ],
    );
    schema["additionalProperties"] = json!(false);
    Command {
        name: "export_verified_native_adm_objects",
        description: "Export explicitly selected pinned native mono PCM24 timeline lanes as separate object tracks in a genuine open-standard BW64 ADM v1 package. Caller-authored contiguous whole-millisecond held polar position/elevation blocks (ADM left-positive azimuth), complete AXML graph and binary CHNA physical track binding, 64-bit ds64, native 48/96 kHz source math, actual reopened header/XML/CHNA and PCM/full hashes plus live source rehash before atomic create-only publication. No inferred object separation, speaker rendering, Atmos, loudness or generalized ADM profile certification.",
        mutates: false,
        schema,
        run,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn fixture() -> AdmRequest {
        AdmRequest {
            dest_dir: "unused".into(),
            programme_name: "A<&>\" été".into(),
            record_start_sample: 123,
            record_zero_bwf_time_reference: 0,
            sample_frames: 96,
            objects: vec![Object {
                track_id: "a".into(),
                name: "Obj <&>".into(),
                blocks: vec![
                    Block {
                        start_sample: 0,
                        sample_frames: 48,
                        azimuth_deg: 30.,
                        elevation_deg: 20.,
                        distance: 1.,
                    },
                    Block {
                        start_sample: 48,
                        sample_frames: 48,
                        azimuth_deg: -30.,
                        elevation_deg: 45.,
                        distance: 1.,
                    },
                ],
            }],
        }
    }
    #[test]
    fn genuine_bw64_adm_graph_has_exact_ids_and_timing() {
        let r = fixture();
        assert!(validate(&r).is_ok());
        let x = axml(&r);
        let c = chna(1);
        let (h, bytes) = header(1, 96, x.as_bytes(), &c).unwrap();
        assert_eq!(
            verify_header(&h, bytes, &r).unwrap(),
            (sha256_hex(&c), sha256_hex(x.as_bytes()))
        );
        assert_eq!(timecode(172_848_000), "01:00:01.000");
        let mut bad = c.clone();
        bad[4] = 2;
        assert!(verify_chna(&bad, 1).is_err());
        assert!(verify_xml(x.replace("00:00:00.001", "00:00:00.002").as_bytes(), &r).is_err());
        let (h, bytes) = header(16, 100_000_000, b"x", &chna(16)).unwrap();
        assert_eq!(le64(&h[28..]), 4_800_000_000);
        assert_eq!(le64(&h[20..]), bytes - 8);
    }
}
